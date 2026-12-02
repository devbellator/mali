use super::*;
use serde_json::Value;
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
#[ignore = "starts two local Docker desktops and operates their real editors"]
fn desktop_controls_and_persists_in_an_isolated_home() {
    use crate::computer::Input;
    let desktops = TestDesktops::new();
    let dir = &desktops.dir;
    let hub = open(dir.path());
    let first_computer = hub.computer(1);
    let second_computer = hub.computer(2);
    assert!(!first_computer.enabled());
    assert!(first_computer.agent_action(|g| g.title()).is_err());
    first_computer.start().unwrap();
    second_computer.start().unwrap();
    assert_ne!(desktops.name(1), desktops.name(2));
    let frame = image::load_from_memory(&first_computer.screenshot().unwrap()).unwrap();
    assert_eq!((frame.width(), frame.height()), (960, 600));
    first_computer
        .agent_action(|g| g.input(Input::Text("Owned by first computer".into())))
        .unwrap();
    first_computer
        .agent_action(|g| g.input(Input::Key("ctrl+s".into())))
        .unwrap();
    assert_eq!(desktops.note(1).trim_end(), "Owned by first computer");
    assert_eq!(desktops.note(2), "");

    let first = second_computer.new_view();
    first.take_control().unwrap();
    assert!(second_computer.agent_action(|g| g.title()).is_err());
    assert!(
        second_computer
            .agent_action(|g| g.input(Input::Text("blocked".into())))
            .is_err()
    );
    first
        .user_input(Input::Text("Owned by second computer".into()))
        .unwrap();
    first.user_input(Input::Key("ctrl+s".into())).unwrap();
    let next = second_computer.new_view();
    next.take_control().unwrap();
    first.close_view();
    assert!(!first.user_controls());
    assert!(next.user_controls());
    next.release();
    assert!(second_computer.agent_action(|g| g.title()).is_ok());
    first_computer.stop().unwrap();
    second_computer.stop().unwrap();
    assert!(!first_computer.enabled());
    assert!(first_computer.screenshot().is_err());
    assert!(desktops.docker(&["rm", &desktops.name(1)]).status.success());
    drop(hub);
    let hub = open(dir.path());
    let first_computer = hub.computer(1);
    first_computer.start().unwrap();
    hub.computer(2).start().unwrap();
    assert_eq!(desktops.note(1).trim_end(), "Owned by first computer");
    assert_eq!(desktops.note(2).trim_end(), "Owned by second computer");
    first_computer.agent_action(|g| g.open("browser")).unwrap();
    let until = Instant::now() + Duration::from_secs(8);
    loop {
        if first_computer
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
    let hub = Hub::open(desktops.dir.path().into(), model.clone(), port).unwrap();
    hub.add(
        "Writer",
        "Maintain project notes on your desktop.",
        &model,
        &hub.connection(),
    )
    .unwrap();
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
