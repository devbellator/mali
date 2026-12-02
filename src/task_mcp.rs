use serde_json::Value;
#[cfg(unix)]
use serde_json::json;
use std::io;
#[cfg(unix)]
use std::io::{BufRead, Write};
use std::path::Path;

type ToolAnswer = Result<(String, bool), String>;

#[cfg(unix)]
fn dispatch(
    msg: &Value,
    schemas: &[Value],
    call: &mut impl FnMut(&str, &Value, &mut Option<String>) -> ToolAnswer,
) -> Option<Value> {
    let id = msg.get("id")?;
    let error =
        |code, message| json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}});
    let result = match msg["method"].as_str() {
        Some("initialize") => {
            let version = msg["params"]["protocolVersion"]
                .as_str()
                .filter(|v| matches!(*v, "2024-11-05" | "2025-03-26" | "2025-06-18"))
                .unwrap_or("2025-11-25");
            json!({"protocolVersion":version,"capabilities":{"tools":{}},"serverInfo":{"name":"mali","version":env!("CARGO_PKG_VERSION")}})
        }
        Some("ping") => json!({}),
        Some("tools/list") => json!({"tools": schemas}),
        Some("tools/call") => {
            let params = &msg["params"];
            let Some(name) = params["name"]
                .as_str()
                .filter(|n| schemas.iter().any(|s| s["name"] == *n))
            else {
                return Some(error(-32602, "Unknown Mali tool."));
            };
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            if !args.is_object() {
                return Some(error(-32602, "Expected an arguments object."));
            }
            let mut frame = None;
            let (text, failed) = call(name, &args, &mut frame).unwrap_or_else(|e| (e, true));
            let mut content = vec![json!({"type":"text","text":text})];
            if let Some(data) = frame {
                content.push(json!({"type":"image","mimeType":"image/png","data":data}));
            }
            json!({"content":content,"isError":failed})
        }
        _ => return Some(error(-32601, "Unknown method.")),
    };
    Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
}

#[cfg(unix)]
fn serve(
    mut socket: std::os::unix::net::UnixStream,
    schemas: &[Value],
    call: &mut impl FnMut(&str, &Value, &mut Option<String>) -> ToolAnswer,
) -> io::Result<()> {
    use std::io::{BufReader, Read};
    let mut reader = BufReader::new(socket.try_clone()?);
    let mut line = Vec::new();
    const MAX: u64 = 1024 * 1024;
    loop {
        line.clear();
        let size = reader.by_ref().take(MAX + 1).read_until(b'\n', &mut line)?;
        if size == 0 || size as u64 > MAX {
            return Ok(());
        }
        let reply = match serde_json::from_slice(&line) {
            Ok(msg) => dispatch(&msg, schemas, call),
            Err(_) => Some(
                json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Invalid JSON."}}),
            ),
        };
        if let Some(reply) = reply {
            serde_json::to_writer(&mut socket, &reply)?;
            socket.write_all(b"\n")?;
        }
    }
}

#[cfg(unix)]
pub fn with_server<T>(
    tools: &[Value],
    mut call: impl FnMut(&str, &Value, &mut Option<String>) -> ToolAnswer + Send,
    run: impl FnOnce(&Path, &Value) -> Result<T, String>,
) -> Result<T, String> {
    use std::net::Shutdown;
    use std::os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    };
    use std::sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    };
    let err = |e: io::Error| format!("Cannot open the Mali task workspace: {e}");
    let private = tempfile::Builder::new()
        .prefix("mali-")
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir_in("/tmp")
        .map_err(err)?;
    let cwd = private.path().join("work");
    std::fs::create_dir(&cwd).map_err(err)?;
    let path = private.path().join("mcp");
    let listener = UnixListener::bind(&path).map_err(err)?;
    let schemas: Vec<_> = tools
        .iter()
        .map(|t| {
            let f = &t["function"];
            json!({"name":f["name"],"description":f["description"],"inputSchema":f["parameters"]})
        })
        .collect();
    let spec = json!({"name":"mali","command":std::env::current_exe().map_err(err)?,"args":["--mali-mcp",path],"env":[]});
    let done = AtomicBool::new(false);
    let active = Mutex::new(None::<UnixStream>);
    std::thread::scope(|scope| {
        let server = scope.spawn(|| {
            for socket in listener.incoming() {
                let Ok(socket) = socket else { break };
                {
                    let mut current = active.lock().unwrap();
                    if done.load(Ordering::Acquire) {
                        break;
                    }
                    let Ok(copy) = socket.try_clone() else { break };
                    *current = Some(copy);
                }
                let _ = serve(socket, &schemas, &mut call);
                active.lock().unwrap().take();
            }
        });
        let result = run(&cwd, &spec);
        done.store(true, Ordering::Release);
        if let Some(socket) = active.lock().unwrap().as_ref() {
            let _ = socket.shutdown(Shutdown::Both);
        }
        let _ = UnixStream::connect(&path);
        server.join().map_err(|_| "The Mali task bridge stopped.")?;
        result
    })
}

#[cfg(unix)]
pub fn stdio(path: &Path) -> io::Result<()> {
    use std::net::Shutdown;
    let mut socket = std::os::unix::net::UnixStream::connect(path)?;
    let mut input = socket.try_clone()?;
    std::thread::spawn(move || {
        let _ = io::copy(&mut io::stdin().lock(), &mut input);
        let _ = input.shutdown(Shutdown::Write);
    });
    let mut stdout = io::stdout().lock();
    let mut line = Vec::new();
    let mut reader = io::BufReader::new(&mut socket);
    while reader.read_until(b'\n', &mut line)? > 0 {
        stdout.write_all(&line)?;
        stdout.flush()?;
        line.clear();
    }
    Ok(())
}

#[cfg(not(unix))]
pub fn stdio(_: &Path) -> io::Result<()> {
    Err(io::Error::other(
        "Native provider connections require a Unix task socket.",
    ))
}

#[cfg(not(unix))]
pub fn with_server<T>(
    _: &[Value],
    _: impl FnMut(&str, &Value, &mut Option<String>) -> ToolAnswer + Send,
    _: impl FnOnce(&Path, &Value) -> Result<T, String>,
) -> Result<T, String> {
    Err("Native provider connections require a Unix task socket.".into())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::net::UnixStream;

    #[test]
    fn one_task_serves_only_advertised_tools_and_preserves_errors_and_images() {
        let schemas = [
            json!({"function":{"name":"read_file","description":"Read work","parameters":{"type":"object"}}}),
        ];
        let mut calls = vec![];
        with_server(&schemas, |name, args, image| {
            calls.push(name.to_string());
            if args["filename"] == "screen" {
                *image = Some("pixel".into());
                Ok(("Seen".into(), false))
            } else { Err("File unavailable.".into()) }
        }, |dir, spec| {
            assert!(dir.is_dir());
            assert!(dir.read_dir().unwrap().next().is_none());
            let mut socket = UnixStream::connect(spec["args"][1].as_str().unwrap()).unwrap();
            let mut reader = std::io::BufReader::new(socket.try_clone().unwrap());
            let mut rpc = |id, method, params| {
                writeln!(socket, "{}", json!({"jsonrpc":"2.0","id":id,"method":method,"params":params})).unwrap();
                let mut reply = String::new();
                reader.read_line(&mut reply).unwrap();
                serde_json::from_str::<Value>(&reply).unwrap()
            };
            assert_eq!(rpc(1, "initialize", json!({"protocolVersion":"2025-03-26"}))["result"]["protocolVersion"], "2025-03-26");
            assert_eq!(rpc(2, "tools/list", json!({}))["result"]["tools"].as_array().unwrap().len(), 1);
            assert_eq!(rpc(3, "tools/call", json!({"name":"desktop_click"}))["error"]["code"], -32602);
            let image = rpc(4, "tools/call", json!({"name":"read_file","arguments":{"filename":"screen"}}));
            assert_eq!(image["result"]["content"][1]["type"], "image");
            assert_eq!(rpc(5, "tools/call", json!({"name":"read_file","arguments":{}}))["result"]["isError"], true);
            Ok(())
        }).unwrap();
        assert_eq!(calls, ["read_file", "read_file"]);
    }
}
