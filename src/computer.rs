use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

pub const WIDTH: u32 = 960;
pub const HEIGHT: u32 = 600;
const IMAGE: &str = "mali-linux:0.5.0";
static IMAGE_BUILD: Mutex<()> = Mutex::new(());
type Result<T> = std::result::Result<T, String>;

#[derive(Debug)]
pub enum Input {
    Open(String),
    Click { x: u32, y: u32 },
    Text(String),
    Key(String),
}

#[derive(Clone)]
pub struct Computer(Arc<Inner>, u64);

#[derive(Default)]
struct Control {
    view: u64,
    human: bool,
}

struct Inner {
    path: PathBuf,
    operation: Mutex<()>,
    enabled: AtomicBool,
    control: Mutex<Control>,
}

#[derive(Serialize, Deserialize)]
struct Record {
    id: String,
    enabled: bool,
    #[serde(default)]
    namespace: DesktopNamespace,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum DesktopNamespace {
    #[default]
    Quipshell,
    Mali,
}

impl Record {
    fn load(path: &Path) -> Result<Option<Self>> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.to_string()),
        };
        let record: Self = serde_json::from_slice(&bytes)
            .map_err(|e| format!("Cannot read desktop identity: {e}"))?;
        if record.id.len() != 32 || !record.id.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err("Invalid saved desktop identity.".into());
        }
        Ok(Some(record))
    }

    fn create() -> Result<Self> {
        let mut bytes = [0; 16];
        getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
        Ok(Self {
            id: bytes.iter().map(|b| format!("{b:02x}")).collect(),
            enabled: false,
            namespace: DesktopNamespace::Mali,
        })
    }

    fn name(&self) -> String {
        let prefix = match self.namespace {
            DesktopNamespace::Mali => "mali",
            DesktopNamespace::Quipshell => "quipshell",
        };
        format!("{prefix}-{}", self.id)
    }

    fn save(&self, path: &Path) -> Result<()> {
        let file =
            tempfile::NamedTempFile::new_in(path.parent().ok_or("Missing workspace directory.")?)
                .map_err(|e| e.to_string())?;
        serde_json::to_writer(&file, self).map_err(|e| e.to_string())?;
        file.as_file().sync_all().map_err(|e| e.to_string())?;
        file.persist(path).map_err(|e| e.to_string())?;
        Ok(())
    }
}

fn docker() -> Result<Command> {
    let home = directories::BaseDirs::new();
    let user_cli = home
        .as_ref()
        .map(|base| base.home_dir().join(".docker/bin/docker"));
    let binary = [
        "/usr/local/bin/docker",
        "/opt/homebrew/bin/docker",
        "/Applications/Docker.app/Contents/Resources/bin/docker",
        "/usr/bin/docker",
    ]
    .iter()
    .map(PathBuf::from)
    .chain(user_cli)
    .find(|p| p.is_file())
    .ok_or("Install and open Docker Desktop to start a teammate’s computer.")?;
    let socket = home
        .map(|base| base.home_dir().join(".docker/run/docker.sock"))
        .filter(|s| s.exists())
        .unwrap_or_else(|| PathBuf::from("/var/run/docker.sock"));
    let mut command = Command::new(&binary);
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    let path = binary
        .parent()
        .map(Path::to_owned)
        .into_iter()
        .chain(std::iter::once(PathBuf::from(
            "/Applications/Docker.app/Contents/Resources/bin",
        )))
        .chain(std::env::split_paths(&inherited));
    command.env(
        "PATH",
        std::env::join_paths(path).map_err(|e| e.to_string())?,
    );
    command
        .env_remove("DOCKER_CONTEXT")
        .env_remove("DOCKER_HOST")
        .env_remove("BUILDX_BUILDER")
        .args(["--host", &format!("unix://{}", socket.display())]);
    Ok(command)
}

fn output(args: &[&str]) -> Result<Output> {
    docker()?
        .args(args)
        .output()
        .map_err(|e| format!("Cannot run Docker: {e}"))
}

fn run(args: &[&str]) -> Result<Vec<u8>> {
    checked(output(args)?)
}

fn checked(result: Output) -> Result<Vec<u8>> {
    if !result.status.success() {
        let message = String::from_utf8_lossy(&result.stderr);
        let tail = message
            .lines()
            .rev()
            .take(3)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join(" ");
        return Err(if tail.is_empty() {
            format!("Docker operation failed ({}).", result.status)
        } else {
            tail.chars().take(800).collect()
        });
    }
    Ok(result.stdout)
}

fn ensure_image() -> Result<()> {
    let _build = IMAGE_BUILD.lock().unwrap();
    if output(&["image", "inspect", IMAGE])?.status.success() {
        return Ok(());
    }
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    for (name, data) in [
        (
            "Dockerfile",
            include_bytes!("../guest/Dockerfile").as_slice(),
        ),
        ("session", include_bytes!("../guest/session").as_slice()),
        ("desktop", include_bytes!("../guest/desktop").as_slice()),
    ] {
        fs::write(dir.path().join(name), data).map_err(|e| e.to_string())?;
    }
    run(&[
        "build",
        "-t",
        IMAGE,
        dir.path().to_str().ok_or("Invalid temporary path.")?,
    ])?;
    Ok(())
}

impl Computer {
    pub fn new(path: PathBuf) -> Self {
        let enabled = Record::load(&path)
            .ok()
            .flatten()
            .is_some_and(|r| r.enabled);
        Self(
            Arc::new(Inner {
                path,
                operation: Mutex::new(()),
                enabled: AtomicBool::new(enabled),
                control: Mutex::default(),
            }),
            0,
        )
    }

    fn record(&self) -> Result<Record> {
        Record::load(&self.0.path)?.ok_or_else(|| "Start this teammate’s computer first.".into())
    }

    pub fn enabled(&self) -> bool {
        self.0.enabled.load(Ordering::Acquire)
    }
    pub fn new_view(&self) -> Self {
        let mut control = self.0.control.lock().unwrap();
        control.view += 1;
        control.human = false;
        Self(self.0.clone(), control.view)
    }

    pub fn close_view(&self) {
        let mut control = self.0.control.lock().unwrap();
        if self.1 == control.view {
            control.human = false;
            control.view += 1;
        }
    }

    pub fn user_controls(&self) -> bool {
        let control = self.0.control.lock().unwrap();
        control.human && self.1 == control.view
    }

    pub fn start(&self) -> Result<()> {
        let _operation = self.0.operation.lock().unwrap();
        run(&["info", "--format", "{{.OSType}}"])
            .map_err(|e| format!("Open Docker Desktop and retry. {e}"))?;
        let mut record = match Record::load(&self.0.path)? {
            Some(record) => record,
            None => {
                let record = Record::create()?;
                record.save(&self.0.path)?;
                record
            }
        };
        let name = record.name();
        let containers = run(&[
            "ps",
            "-a",
            "--filter",
            &format!("name=^{name}$"),
            "--format",
            "{{.Names}}",
        ])?;
        if String::from_utf8_lossy(&containers)
            .lines()
            .any(|line| line == name)
        {
            run(&["start", &name])?;
        } else {
            ensure_image()?;
            run(&[
                "run",
                "-d",
                "--name",
                &name,
                "--label",
                "org.mali.desktop=1",
                "--user",
                "1000:1000",
                "--cap-drop",
                "ALL",
                "--security-opt",
                "no-new-privileges",
                "--pids-limit",
                "192",
                "--memory",
                "768m",
                "--shm-size",
                "128m",
                "--init",
                "--mount",
                &format!("type=volume,source={name}-home,target=/home/agent"),
                IMAGE,
            ])?;
        }
        let ready = run(&["exec", &name, "qs-desktop", "ready"])
            .map_err(|e| format!("The Linux screen did not become ready. Retry Start. {e}"));
        let was_enabled = record.enabled;
        record.enabled = true;
        if let Err(error) = ready.and_then(|_| record.save(&self.0.path)) {
            if !was_enabled {
                let _ = run(&["stop", "-t", "3", &name]);
            }
            return Err(error);
        }
        self.0.enabled.store(true, Ordering::Release);
        Ok(())
    }

    pub fn stop(&self) -> Result<()> {
        let _operation = self.0.operation.lock().unwrap();
        let mut record = self.record()?;
        let name = record.name();
        let present = run(&["ps", "-aq", "--filter", &format!("name=^{name}$")])?;
        if !present.is_empty() {
            run(&["stop", "-t", "3", &name])?;
        }
        record.enabled = false;
        record.save(&self.0.path)?;
        self.0.enabled.store(false, Ordering::Release);
        self.0.control.lock().unwrap().human = false;
        Ok(())
    }

    pub fn take_control(&self) -> Result<()> {
        let _operation = self.0.operation.lock().unwrap();
        self.active()?;
        let mut control = self.0.control.lock().unwrap();
        if self.1 != control.view {
            return Err("This computer view has closed.".into());
        }
        control.human = true;
        Ok(())
    }

    pub fn release(&self) {
        let mut control = self.0.control.lock().unwrap();
        if self.1 == control.view {
            control.human = false;
        }
    }

    fn active(&self) -> Result<String> {
        if !self.enabled() {
            return Err("Start this teammate’s computer first.".into());
        }
        Ok(self.record()?.name())
    }

    pub fn screenshot(&self) -> Result<Vec<u8>> {
        let name = self.active()?;
        screen(&name)
    }

    pub fn user_input(&self, input: Input) -> Result<()> {
        let _operation = self.0.operation.lock().unwrap();
        if !self.user_controls() {
            return Err("Take control before sending input.".into());
        }
        send_input(&self.active()?, input)
    }

    pub fn agent_action<T>(&self, action: impl FnOnce(&Guest) -> Result<T>) -> Result<T> {
        let _operation = self.0.operation.lock().unwrap();
        if self.0.control.lock().unwrap().human {
            return Err(
                "The user has taken control. Wait for them to hand back the desktop.".into(),
            );
        }
        action(&Guest(self.active()?))
    }
}

pub struct Guest(String);

impl Guest {
    pub fn screen(&self) -> Result<Vec<u8>> {
        screen(&self.0)
    }
    pub fn title(&self) -> Result<String> {
        let bytes = run(&["exec", &self.0, "qs-desktop", "title"])?;
        Ok(String::from_utf8_lossy(&bytes)
            .trim()
            .chars()
            .take(400)
            .collect())
    }
    pub fn open(&self, app: &str) -> Result<()> {
        if !matches!(app, "editor" | "browser") {
            return Err("Choose editor or browser.".into());
        }
        run(&["exec", "-d", &self.0, "qs-desktop", app])?;
        Ok(())
    }
    pub fn input(&self, input: Input) -> Result<()> {
        send_input(&self.0, input)
    }
}

fn screen(name: &str) -> Result<Vec<u8>> {
    let bytes = run(&["exec", name, "qs-desktop", "screen"])?;
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err("The desktop did not return a PNG frame.".into());
    }
    Ok(bytes)
}

fn send_input(name: &str, input: Input) -> Result<()> {
    match input {
        Input::Open(app) => return Guest(name.to_owned()).open(&app),
        Input::Click { x, y } if x < WIDTH && y < HEIGHT => {
            run(&[
                "exec",
                name,
                "xdotool",
                "mousemove",
                &x.to_string(),
                &y.to_string(),
                "click",
                "1",
            ])?;
        }
        Input::Click { .. } => {
            return Err(format!(
                "Choose a point inside the {WIDTH} × {HEIGHT} screen."
            ));
        }
        Input::Text(text) => {
            if text.len() > 4096 || text.contains('\0') {
                return Err("Send up to 4096 bytes of text at once.".into());
            }
            let mut child = docker()?
                .args([
                    "exec",
                    "-i",
                    name,
                    "xdotool",
                    "type",
                    "--clearmodifiers",
                    "--delay",
                    "1",
                    "--file",
                    "-",
                ])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|e| e.to_string())?;
            let written = child
                .stdin
                .take()
                .ok_or("Cannot open desktop input.")?
                .write_all(text.as_bytes());
            checked(child.wait_with_output().map_err(|e| e.to_string())?)?;
            written.map_err(|e| e.to_string())?;
        }
        Input::Key(key) => {
            if !matches!(
                key.as_str(),
                "Return"
                    | "BackSpace"
                    | "Tab"
                    | "Escape"
                    | "Up"
                    | "Down"
                    | "Left"
                    | "Right"
                    | "Delete"
                    | "ctrl+s"
                    | "ctrl+a"
                    | "ctrl+c"
                    | "ctrl+v"
                    | "ctrl+z"
                    | "ctrl+l"
            ) {
                return Err("Unsupported desktop key.".into());
            }
            run(&["exec", name, "xdotool", "key", "--clearmodifiers", &key])?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn existing_desktops_reattach_to_the_same_container_and_home_after_rename() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("desktop-1.json");
        let id = "0123456789abcdef0123456789abcdef";
        fs::write(&path, format!(r#"{{"id":"{id}","enabled":true}}"#)).unwrap();
        let legacy = Record::load(&path).unwrap().unwrap();
        assert_eq!(legacy.name(), format!("quipshell-{id}"));
        legacy.save(&path).unwrap();
        assert_eq!(Record::load(&path).unwrap().unwrap().name(), legacy.name());
        let fresh = Record::create().unwrap();
        assert_eq!(fresh.name(), format!("mali-{}", fresh.id));
    }
}
