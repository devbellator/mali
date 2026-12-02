use super::*;
use std::process::{Command, Output};

struct TestDesktops {
    dir: tempfile::TempDir,
    endpoint: String,
}

impl TestDesktops {
    fn new() -> Self {
        let home = directories::BaseDirs::new().unwrap();
        let desktop = home.home_dir().join(".docker/run/docker.sock");
        let socket = if desktop.exists() {
            desktop
        } else {
            PathBuf::from("/var/run/docker.sock")
        };
        Self {
            dir: tempfile::tempdir().unwrap(),
            endpoint: format!("unix://{}", socket.display()),
        }
    }
    fn docker(&self, args: &[&str]) -> Output {
        Command::new("docker")
            .args(["--host", &self.endpoint])
            .args(args)
            .output()
            .unwrap()
    }
    fn name(&self, id: u64) -> String {
        let record: Value = serde_json::from_slice(
            &fs::read(self.dir.path().join(format!("desktop-{id}.json"))).unwrap(),
        )
        .unwrap();
        format!("mali-{}", record["id"].as_str().unwrap())
    }
    fn note(&self, id: u64) -> String {
        let result = self.docker(&[
            "exec",
            &self.name(id),
            "cat",
            "/home/agent/Documents/Notebook.txt",
        ]);
        assert!(result.status.success());
        String::from_utf8(result.stdout).unwrap()
    }
}

impl Drop for TestDesktops {
    fn drop(&mut self) {
        for id in 1..=2 {
            if self.dir.path().join(format!("desktop-{id}.json")).is_file() {
                let name = self.name(id);
                self.docker(&["rm", "-f", &name]);
                self.docker(&["volume", "rm", &format!("{name}-home")]);
            }
        }
    }
}
#[test]
#[ignore = "starts two local Docker desktops and binds a loopback model fixture"]
fn desktop_task_controls_a_real_editor_and_persists_in_an_isolated_home() {
    use crate::computer::Input;
    let desktops = TestDesktops::new();
    let dir = &desktops.dir;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let hub = Hub::open(dir.path().into(), "fixture-model".into(), port).unwrap();
    let robin = hub.computer(1);
    let finch = hub.computer(2);
    assert!(!robin.enabled());
    assert!(robin.agent_action(|g| g.title()).is_err());
    robin.start().unwrap();
    finch.start().unwrap();
    assert_ne!(desktops.name(1), desktops.name(2));
    let frame = image::load_from_memory(&robin.screenshot().unwrap()).unwrap();
    assert_eq!((frame.width(), frame.height()), (960, 600));

    let fixture = std::thread::spawn(move || {
        let mut observe_then_type = call("desktop_look", json!({}));
        observe_then_type["message"]["tool_calls"]
            .as_array_mut()
            .unwrap()
            .push(json!({"function":{"name":"desktop_type","arguments":{"text":"Robin saved this note."}}}));
        let replies = [
            call("desktop_title", json!({})),
            observe_then_type,
            call("desktop_key", json!({"key":"ctrl+s"})),
            call("desktop_look", json!({})),
            json!({"done":true,"message":{"role":"assistant","content":"Saved the note on my desktop."}}),
        ];
        let deadline = Instant::now() + Duration::from_secs(30);
        for (i, reply) in replies.into_iter().enumerate() {
            let mut stream = accept_before(&listener, deadline);
            let request = read_request(&mut stream);
            if i == 1 {
                assert!(
                    request["messages"].as_array().unwrap().last().unwrap()["content"]
                        .as_str()
                        .unwrap()
                        .contains("Mousepad")
                );
            }
            if i == 2 {
                assert!(
                    request["messages"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .all(|m| m.get("images").is_none())
                );
            }
            if i == 4 {
                assert!(
                    request["messages"].as_array().unwrap().last().unwrap()["images"][0]
                        .as_str()
                        .unwrap()
                        .starts_with("iVBOR")
                );
            }
            let bytes = serde_json::to_vec(&reply).unwrap();
            write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",bytes.len()).unwrap();
            stream.write_all(&bytes).unwrap();
        }
    });
    hub.send(
        1,
        "Save a note in your desktop editor and check the screen.",
    )
    .unwrap();
    hub.wait_for_tasks();
    fixture.join().unwrap();
    assert_eq!(
        hub.snapshot()[0].entries.last().unwrap().kind,
        EntryKind::Reply
    );
    assert_eq!(desktops.note(1).trim_end(), "Robin saved this note.");
    assert_eq!(desktops.note(2), "");

    let first = finch.new_view();
    first.take_control().unwrap();
    assert!(finch.agent_action(|g| g.title()).is_err());
    assert!(
        finch
            .agent_action(|g| g.input(Input::Text("blocked".into())))
            .is_err()
    );
    first
        .user_input(Input::Text("Finch manual input".into()))
        .unwrap();
    first.user_input(Input::Key("ctrl+s".into())).unwrap();
    let next = finch.new_view();
    next.take_control().unwrap();
    first.close_view();
    assert!(!first.user_controls());
    assert!(next.user_controls());
    next.release();
    assert!(finch.agent_action(|g| g.title()).is_ok());
    robin.stop().unwrap();
    finch.stop().unwrap();
    assert!(!robin.enabled());
    assert!(robin.screenshot().is_err());
    // Recreate Robin's container from the saved named volume after reopening the workspace.
    assert!(desktops.docker(&["rm", &desktops.name(1)]).status.success());
    drop(hub);
    let hub = open(dir.path());
    let robin = hub.computer(1);
    robin.start().unwrap();
    hub.computer(2).start().unwrap();
    assert_eq!(desktops.note(1).trim_end(), "Robin saved this note.");
    assert_eq!(desktops.note(2).trim_end(), "Finch manual input");
    robin.agent_action(|g| g.open("browser")).unwrap();
    let until = Instant::now() + Duration::from_secs(8);
    loop {
        if robin
            .agent_action(|g| g.title())
            .unwrap_or_default()
            .to_lowercase()
            .contains("netsurf")
        {
            break;
        }
        assert!(Instant::now() < until, "Browser failed to open");
        std::thread::sleep(Duration::from_millis(150));
    }
}

#[test]
#[ignore = "starts a Docker desktop and uses an installed local Ollama model"]
fn live_agent_saves_its_desktop_notebook() {
    let desktops = TestDesktops::new();
    let model = std::env::var("MALI_MODEL").unwrap_or_else(|_| "qwen3:4b".into());
    let port = std::env::var("MALI_PORT")
        .unwrap_or_else(|_| "11434".into())
        .parse()
        .unwrap();
    let hub = Hub::open(desktops.dir.path().into(), model, port).unwrap();
    hub.computer(1).start().unwrap();
    hub.send(1,"On your Linux desktop, put the text 'Meeting at noon' into the open Notebook.txt and save it. Use the window title to check the editor.").unwrap();
    hub.wait_for_tasks();
    let entries = &hub.snapshot()[0].entries;
    for entry in entries {
        println!("{:?}: {}", entry.kind, entry.text);
    }
    assert_eq!(entries.last().unwrap().kind, EntryKind::Reply);
    assert_eq!(desktops.note(1).trim_end(), "Meeting at noon");
}
