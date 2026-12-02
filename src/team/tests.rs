use super::*;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

fn open(root: &Path) -> Hub {
    Hub::open(root.to_owned(), "fixture-model".into(), 11434).unwrap()
}

#[test]
fn rejected_changes_preserve_memory_and_persisted_state() {
    let dir = tempfile::tempdir().unwrap();
    let hub = open(dir.path());
    let before = fs::read(dir.path().join("team.json")).unwrap();
    let result: Result<()> = hub.change(|agents| {
        agents[0].name = "Uncommitted".into();
        Err("rejected".into())
    });
    assert_eq!(result.unwrap_err(), "rejected");
    assert_eq!(hub.snapshot()[0].name, "Robin");
    assert_eq!(fs::read(dir.path().join("team.json")).unwrap(), before);

    fs::remove_file(dir.path().join("team.json")).unwrap();
    fs::create_dir(dir.path().join("team.json")).unwrap();
    assert!(
        hub.update(1, "Uncommitted", "role", "fixture-model")
            .is_err()
    );
    assert_eq!(hub.snapshot()[0].name, "Robin");
    assert!(dir.path().join("team.json").is_dir());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 4);
}

#[test]
fn interrupted_tasks_recover_once_and_keep_owned_artifacts() {
    let dir = tempfile::tempdir().unwrap();
    let hub = open(dir.path());
    hub.create_file(1, "draft.md", "Saved before interruption")
        .unwrap();
    hub.begin(1, "Finish this draft", None).unwrap();
    assert!(hub.snapshot()[0].busy);
    drop(hub);

    for _ in 0..2 {
        let hub = open(dir.path());
        let agent = &hub.snapshot()[0];
        assert!(!agent.busy);
        assert_eq!(
            agent
                .entries
                .iter()
                .filter(|e| e.kind == EntryKind::Error)
                .count(),
            1
        );
        assert!(
            agent
                .entries
                .iter()
                .any(|e| e.kind == EntryKind::User && e.text == "Finish this draft")
        );
        assert_eq!(
            hub.read_file(1, "draft.md").unwrap(),
            "Saved before interruption"
        );
        assert!(hub.read_file(2, "draft.md").is_err());
    }
}

#[test]
fn files_are_isolated_and_existing_contents_cannot_be_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let hub = open(dir.path());
    hub.create_file(1, "draft.md", "Robin draft").unwrap();
    hub.create_file(2, "draft.md", "Finch draft").unwrap();
    assert!(hub.create_file(1, "draft.md", "Replacement").is_err());
    assert_eq!(hub.read_file(1, "draft.md").unwrap(), "Robin draft");
    assert_eq!(hub.read_file(2, "draft.md").unwrap(), "Finch draft");
    assert!(hub.create_file(1, "../escape.md", "escape").is_err());
    assert!(hub.read_file(1, "../agent-2/draft.md").is_err());
    assert!(
        hub.create_file(1, "large.md", &"x".repeat(FILE_LIMIT + 1))
            .is_err()
    );
    assert_eq!(hub.files(1).unwrap(), vec!["draft.md"]);
    assert!(!dir.path().join("escape.md").exists());
}

#[cfg(unix)]
#[test]
fn symbolic_links_do_not_expose_another_agents_file() {
    let dir = tempfile::tempdir().unwrap();
    let hub = open(dir.path());
    hub.create_file(2, "private.md", "Finch only").unwrap();
    std::os::unix::fs::symlink(
        hub.folder(2).join("private.md"),
        hub.folder(1).join("linked.md"),
    )
    .unwrap();
    assert!(hub.read_file(1, "linked.md").is_err());
    assert!(hub.files(1).unwrap().is_empty());
    assert!(hub.create_file(1, "linked.md", "Replacement").is_err());
    assert_eq!(hub.read_file(2, "private.md").unwrap(), "Finch only");
}

fn accept_before(listener: &TcpListener, deadline: Instant) -> TcpStream {
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                stream.set_nonblocking(false).unwrap();
                return stream;
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                assert!(
                    Instant::now() < deadline,
                    "Timed out waiting for a model request."
                );
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) => panic!("Fixture accept failed: {e}"),
        }
    }
}

fn read_request(stream: &mut TcpStream) -> Value {
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    assert_eq!(line.trim(), "POST /api/chat HTTP/1.1");
    let mut length = 0;
    let mut chunked = false;
    loop {
        line.clear();
        assert_ne!(reader.read_line(&mut line).unwrap(), 0);
        if line == "\r\n" {
            break;
        }
        let (key, value) = line.split_once(':').unwrap();
        if key.eq_ignore_ascii_case("content-length") {
            length = value.trim().parse().unwrap();
        }
        if key.eq_ignore_ascii_case("transfer-encoding") {
            chunked = value.trim().eq_ignore_ascii_case("chunked");
        }
    }
    let mut body = Vec::new();
    if chunked {
        loop {
            line.clear();
            reader.read_line(&mut line).unwrap();
            let size = usize::from_str_radix(line.trim().split(';').next().unwrap(), 16).unwrap();
            if size == 0 {
                break;
            }
            let start = body.len();
            body.resize(start + size, 0);
            reader.read_exact(&mut body[start..]).unwrap();
            let mut end = [0; 2];
            reader.read_exact(&mut end).unwrap();
            assert_eq!(end, *b"\r\n");
        }
    } else {
        body.resize(length, 0);
        reader.read_exact(&mut body).unwrap();
    }
    serde_json::from_slice(&body).unwrap()
}

fn call(name: &str, arguments: Value) -> Value {
    json!({"done":true,"message":{"role":"assistant","content":"","tool_calls":[{"function":{"name":name,"arguments":arguments}}]}})
}

fn has_tool_result(request: &Value, name: &str, content: &str) -> bool {
    request["messages"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m["role"] == "tool" && m["tool_name"] == name && m["content"] == content)
}

#[test]
#[ignore = "binds a loopback Ollama fixture; run explicitly where localhost binding is permitted"]
fn model_driven_consultation_returns_tool_results_and_persists_owned_artifacts() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    listener.set_nonblocking(true).unwrap();
    let fixture = std::thread::spawn(move || {
        let responses = [
            call(
                "ask_teammate",
                json!({"name":"Finch","task":"Write peer.md with an editorial note"}),
            ),
            call(
                "create_file",
                json!({"filename":"peer.md","content":"Editorial note"}),
            ),
            json!({"done":true,"message":{"role":"assistant","content":"Peer wrote peer.md"}}),
            call(
                "create_file",
                json!({"filename":"summary.md","content":"Summary using Finch's editorial note"}),
            ),
            json!({"done":true,"message":{"role":"assistant","content":"Saved summary.md after consulting Finch"}}),
        ];
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut requests = Vec::new();
        for response in responses {
            let mut stream = accept_before(&listener, deadline);
            requests.push(read_request(&mut stream));
            let body = response.to_string();
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
            stream.flush().unwrap();
        }
        requests
    });
    let dir = tempfile::tempdir().unwrap();
    let hub = Hub::open(dir.path().to_owned(), "fixture-model".into(), port).unwrap();
    hub.send(1, "Consult Finch and save a summary").unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    while hub.snapshot().iter().any(|a| a.busy) || Arc::strong_count(&hub.shared) != 1 {
        assert!(Instant::now() < deadline, "agent task did not finish");
        std::thread::sleep(Duration::from_millis(10));
    }
    let requests = fixture.join().unwrap();
    assert_eq!(requests.len(), 5);
    for (request, name) in requests
        .iter()
        .zip(["Robin", "Finch", "Finch", "Robin", "Robin"])
    {
        assert_eq!(request["model"], "fixture-model");
        assert_eq!(request["stream"], false);
        assert!(
            request["messages"][0]["content"]
                .as_str()
                .unwrap()
                .starts_with(&format!("You are {name},"))
        );
        let consult_available = request["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["function"]["name"] == "ask_teammate");
        assert_eq!(consult_available, name == "Robin");
    }
    assert!(has_tool_result(
        &requests[2],
        "create_file",
        "Created peer.md"
    ));
    assert!(has_tool_result(
        &requests[3],
        "ask_teammate",
        "Peer wrote peer.md"
    ));
    assert!(has_tool_result(
        &requests[4],
        "create_file",
        "Created summary.md"
    ));
    assert_eq!(
        requests[3]["messages"][2]["tool_calls"][0]["function"]["name"],
        "ask_teammate"
    );
    let snapshot = hub.snapshot();
    assert!(
        snapshot
            .iter()
            .all(|a| !a.busy && !a.entries.iter().any(|e| e.kind == EntryKind::Error))
    );
    assert!(
        snapshot[0]
            .entries
            .iter()
            .any(|e| e.kind == EntryKind::Reply
                && e.text == "Saved summary.md after consulting Finch")
    );
    assert!(
        snapshot[1]
            .entries
            .iter()
            .any(|e| e.kind == EntryKind::Reply && e.text == "Peer wrote peer.md")
    );
    assert!(
        snapshot[1]
            .entries
            .iter()
            .any(|e| e.kind == EntryKind::Activity && e.text == "Task from Robin")
    );
    assert_eq!(hub.files(1).unwrap(), vec!["summary.md"]);
    assert_eq!(hub.files(2).unwrap(), vec!["peer.md"]);
    drop(hub);
    let hub = open(dir.path());
    assert_eq!(
        hub.read_file(1, "summary.md").unwrap(),
        "Summary using Finch's editorial note"
    );
    assert_eq!(hub.read_file(2, "peer.md").unwrap(), "Editorial note");
    assert!(
        hub.snapshot()[0]
            .entries
            .iter()
            .any(|e| e.kind == EntryKind::Reply
                && e.text == "Saved summary.md after consulting Finch")
    );
}

#[test]
fn existing_workspace_defaults_to_local_and_saves_only_valid_connection_settings() {
    use crate::providers::Backend;
    let dir = tempfile::tempdir().unwrap();
    let hub = open(dir.path());
    assert!(matches!(hub.connection().backend, Backend::Local));
    let cloud = Connection {
        backend: Backend::OllamaAccount,
        model: "gemma4:cloud".into(),
        ..Connection::default()
    };
    assert!(
        hub.save_connection(cloud.clone(), || Err("Access denied".into()))
            .is_err()
    );
    assert!(!dir.path().join("connection.json").exists());
    hub.save_connection(cloud, || Ok(())).unwrap();
    hub.begin(1, "active task", None).unwrap();
    assert!(
        hub.save_connection(Connection::default(), || panic!(
            "Busy task must preserve its connection"
        ))
        .is_err()
    );
    drop(hub);
    let restored = open(dir.path());
    assert!(matches!(
        restored.connection().backend,
        Backend::OllamaAccount
    ));
    assert_eq!(restored.connection().model, "gemma4:cloud");
    assert_eq!(restored.snapshot()[0].model, "fixture-model");
}

mod computers;

#[test]
fn shared_snapshots_remain_stable_after_a_new_entry() {
    let dir = tempfile::tempdir().unwrap();
    let hub = open(dir.path());
    let before = hub.snapshot();
    assert!(Arc::ptr_eq(&before, &hub.snapshot()));
    hub.activity(1, "Saved a file".into()).unwrap();
    let after = hub.snapshot();
    assert!(!Arc::ptr_eq(&before, &after));
    assert_ne!(before[0].entries.len(), after[0].entries.len());
}

#[test]
fn provider_permission_is_single_use_and_addressed_to_the_requesting_agent() {
    let dir = tempfile::tempdir().unwrap();
    let hub = open(dir.path());
    std::thread::scope(|scope| {
        let worker = scope.spawn(|| hub.request_permission(&hub.snapshot()[1], "Open document"));
        let start = Instant::now();
        let (id, description) = loop {
            if let Some(request) = hub.pending_permission() {
                break request;
            }
            assert!(start.elapsed() < std::time::Duration::from_secs(2));
            std::thread::yield_now();
        };
        assert!(description.contains("Finch") && description.contains("Open document"));
        hub.answer_permission(id, false);
        hub.answer_permission(id, true);
        assert!(!worker.join().unwrap());
        assert!(hub.pending_permission().is_none());
    });
}
