use crate::computer::Computer;
use crate::providers::{Backend, Connection, validate_model};
use crate::runtime;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use tempfile::NamedTempFile;

const FILE_LIMIT: usize = 64 * 1024;

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub enum EntryKind {
    User,
    Reply,
    Activity,
    Error,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Entry {
    pub kind: EntryKind,
    pub text: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Agent {
    pub id: u64,
    pub name: String,
    pub role: String,
    pub model: String,
    #[serde(default)]
    connection: Option<Connection>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    model_overrides: Vec<Connection>,
    pub busy: bool,
    pub entries: Vec<Entry>,
}

impl Agent {
    fn new(id: u64, name: &str, role: &str, model: &str, connection: Connection) -> Self {
        Self {
            id,
            name: name.into(),
            role: role.into(),
            model: model.into(),
            connection: Some(connection),
            model_overrides: Vec::new(),
            busy: false,
            entries: vec![],
        }
    }

    pub fn model_for<'a>(&'a self, connection: &'a Connection) -> &'a str {
        if connection.backend == Backend::Local {
            return &self.model;
        }
        self.model_overrides
            .iter()
            .find(|entry| entry.same_provider(connection))
            .unwrap_or(connection)
            .model
            .as_str()
    }

    fn record(&mut self, kind: EntryKind, text: impl Into<String>) {
        self.entries.push(Entry {
            kind,
            text: text.into(),
        });
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Connections {
    #[serde(flatten)]
    current: Connection,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    others: Vec<Connection>,
}

impl Connections {
    fn all(&self) -> impl Iterator<Item = &Connection> {
        std::iter::once(&self.current).chain(&self.others)
    }

    fn find(&self, selected: &Connection) -> Option<&Connection> {
        self.all().find(|saved| saved.same_provider(selected))
    }
}

struct Workspace {
    root: PathBuf,
    connection: Mutex<Connections>,
    agents: Mutex<Arc<Vec<Agent>>>,
    computers: Mutex<HashMap<u64, Computer>>,
    workers: Mutex<Vec<std::thread::JoinHandle<()>>>,
    permissions: Mutex<Vec<Permission>>,
    next_permission: AtomicU64,
    _lock: File,
}

struct Permission {
    id: u64,
    title: String,
    reply: mpsc::Sender<bool>,
}

#[derive(Clone)]
pub struct Hub {
    shared: Arc<Workspace>,
    pub default_model: String,
    pub port: u16,
}

type Result<T> = std::result::Result<T, String>;

impl Hub {
    pub fn open(root: PathBuf, default_model: String, port: u16) -> Result<Self> {
        fs::create_dir_all(&root).map_err(err)?;
        let lock = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(root.join("workspace.lock"))
            .map_err(err)?;
        lock.try_lock().map_err(|e| {
            format!("Cannot lock the workspace. Close any other Mali window using this folder. {e}")
        })?;
        let path = root.join("team.json");
        let (mut agents, mut changed): (Vec<Agent>, bool) = match File::open(path) {
            Ok(file) => (
                serde_json::from_reader(BufReader::new(file))
                    .map_err(|e| format!("Cannot load team.json: {e}"))?,
                false,
            ),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Vec::new(), true),
            Err(e) => return Err(err(e)),
        };
        for agent in &mut agents {
            if agent.busy {
                agent.busy = false;
                agent.record(
                    EntryKind::Error,
                    "The app closed during this task. Check the work files before resubmitting it.",
                );
                changed = true;
            }
        }
        let connection: Connections = match File::open(root.join("connection.json")) {
            Ok(file) => serde_json::from_reader(file)
                .map_err(|e| format!("Cannot load connection.json: {e}"))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Connections::default(),
            Err(e) => return Err(err(e)),
        };
        for saved in connection.all() {
            saved.validate()?;
        }
        for agent in &mut agents {
            if let Some(binding) = &agent.connection {
                binding.validate()?;
            } else {
                agent.connection = Some(connection.current.clone());
                changed = true;
            }
        }
        let hub = Self {
            shared: Arc::new(Workspace {
                root,
                connection: Mutex::new(connection),
                agents: Mutex::new(Arc::new(agents)),
                workers: Mutex::new(Vec::new()),
                permissions: Mutex::new(Vec::new()),
                next_permission: AtomicU64::new(1),
                computers: Mutex::new(HashMap::new()),
                _lock: lock,
            }),
            default_model,
            port,
        };
        for agent in hub.snapshot().iter() {
            hub.ensure_folder(agent.id)?;
        }
        if changed {
            hub.change(|_| Ok(()))?;
        }
        Ok(hub)
    }

    pub(crate) fn request_permission(&self, agent: &Agent, action: &str) -> bool {
        let id = self.shared.next_permission.fetch_add(1, Ordering::Relaxed);
        let (reply, response) = mpsc::channel();
        let title = format!(
            "{} requests permission to perform this action:\n{}",
            agent.name,
            action.chars().take(2000).collect::<String>()
        );
        self.shared
            .permissions
            .lock()
            .unwrap()
            .push(Permission { id, title, reply });
        let allowed = response
            .recv_timeout(std::time::Duration::from_secs(60))
            .unwrap_or(false);
        self.shared
            .permissions
            .lock()
            .unwrap()
            .retain(|p| p.id != id);
        allowed
    }

    pub fn pending_permission(&self) -> Option<(u64, String)> {
        self.shared
            .permissions
            .lock()
            .unwrap()
            .first()
            .map(|p| (p.id, p.title.clone()))
    }

    pub fn answer_permission(&self, id: u64, allow: bool) {
        let mut pending = self.shared.permissions.lock().unwrap();
        if let Some(i) = pending.iter().position(|p| p.id == id) {
            let _ = pending.remove(i).reply.send(allow);
        }
    }

    pub fn connection(&self) -> Connection {
        self.shared.connection.lock().unwrap().current.clone()
    }

    pub fn connections(&self) -> Vec<Connection> {
        self.shared
            .connection
            .lock()
            .unwrap()
            .all()
            .cloned()
            .collect()
    }

    pub fn agent_connection(&self, agent: &Agent) -> Connection {
        let binding = agent
            .connection
            .as_ref()
            .expect("agents are bound on creation or load");
        self.shared
            .connection
            .lock()
            .unwrap()
            .find(binding)
            .unwrap_or(binding)
            .clone()
    }

    fn saved_connection(&self, selected: &Connection) -> Result<Connection> {
        self.shared
            .connection
            .lock()
            .unwrap()
            .find(selected)
            .cloned()
            .ok_or_else(|| "Save this connection in Settings first.".into())
    }

    pub fn save_connection(
        &self,
        connection: Connection,
        prepare: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        connection.validate()?;
        let agents = self.shared.agents.lock().unwrap();
        if agents.iter().any(|a| a.busy) {
            return Err("Wait for active tasks to finish before changing connections.".into());
        }
        let mut stored = self.shared.connection.lock().unwrap();
        let next = Connections {
            others: stored
                .all()
                .filter(|old| !old.same_provider(&connection))
                .cloned()
                .collect(),
            current: connection,
        };
        self.write_connections(&mut stored, next, prepare)
    }

    fn write_connections(
        &self,
        stored: &mut Connections,
        next: Connections,
        prepare: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let mut file = NamedTempFile::new_in(&self.shared.root).map_err(err)?;
        serde_json::to_writer(&mut file, &next).map_err(err)?;
        file.as_file().sync_all().map_err(err)?;
        prepare()?;
        file.persist(self.shared.root.join("connection.json"))
            .map_err(err)?;
        *stored = next;
        Ok(())
    }

    pub fn snapshot(&self) -> Arc<Vec<Agent>> {
        self.shared.agents.lock().unwrap().clone()
    }

    fn change<T>(&self, update: impl FnOnce(&mut Vec<Agent>) -> Result<T>) -> Result<T> {
        let mut stored = self.shared.agents.lock().unwrap();
        let mut next = stored.as_ref().clone();
        let result = update(&mut next)?;
        let mut file = NamedTempFile::new_in(&self.shared.root).map_err(err)?;
        {
            let mut writer = BufWriter::new(&mut file);
            serde_json::to_writer(&mut writer, &next).map_err(err)?;
            writer.flush().map_err(err)?;
        }
        file.as_file().sync_all().map_err(err)?;
        file.persist(self.shared.root.join("team.json"))
            .map_err(err)?;
        *stored = Arc::new(next);
        Ok(result)
    }

    pub fn add(&self, name: &str, role: &str, model: &str, connection: &Connection) -> Result<u64> {
        self.change(|agents| {
            validate_profile(agents, None, name, role, model)?;
            let connection = self.saved_connection(connection)?;
            let id = agents
                .iter()
                .map(|a| a.id)
                .max()
                .unwrap_or(0)
                .checked_add(1)
                .ok_or("Agent ID limit reached")?;
            self.ensure_folder(id)?;
            agents.push(Agent::new(
                id,
                name.trim(),
                role.trim(),
                model.trim(),
                connection,
            ));
            Ok(id)
        })
    }

    pub fn update(
        &self,
        id: u64,
        name: &str,
        role: &str,
        model: &str,
        connection: &Connection,
    ) -> Result<()> {
        self.change(|agents| {
            validate_profile(agents, Some(id), name, role, model)?;
            let a = find_mut(agents, id)?;
            if a.busy {
                return Err("Wait for this task to finish before changing the profile.".into());
            }
            a.connection = Some(self.saved_connection(connection)?);
            a.name = name.trim().into();
            a.role = role.trim().into();
            a.model = model.trim().into();
            Ok(())
        })
    }

    pub fn set_agent_connection(&self, id: u64, connection: &Connection) -> Result<()> {
        self.change(|agents| {
            let agent = find_mut(agents, id)?;
            if agent.busy {
                return Err("Wait for this task to finish before changing its connection.".into());
            }
            agent.connection = Some(self.saved_connection(connection)?);
            Ok(())
        })
    }

    pub fn connect_subscription(&self, id: u64, connection: Connection) -> Result<()> {
        connection.validate()?;
        if !Backend::SUBSCRIPTIONS.contains(&connection.backend) {
            return Err("Choose a subscription for this chat.".into());
        }
        self.change(|agents| {
            let agent = find_mut(agents, id)?;
            if agent.busy {
                return Err("Wait for this task to finish before changing its connection.".into());
            }
            let mut stored = self.shared.connection.lock().unwrap();
            if let Some(saved) = stored.find(&connection) {
                agent
                    .model_overrides
                    .retain(|entry| !entry.same_provider(saved));
                if saved.model != connection.model {
                    agent.model_overrides.push(connection.clone());
                }
                agent.connection = Some(saved.clone());
            } else {
                let mut others = stored.others.clone();
                others.push(connection.clone());
                let next = Connections {
                    current: stored.current.clone(),
                    others,
                };
                self.write_connections(&mut stored, next, || Ok(()))?;
                agent.connection = Some(connection);
            }
            Ok(())
        })
    }

    pub fn set_model(&self, id: u64, connection: &Connection, model: Option<&str>) -> Result<()> {
        if let Some(model) = model {
            validate_model(model)?;
        }
        self.change(|agents| {
            let agent = find_mut(agents, id)?;
            if !self.agent_connection(agent).same_provider(connection) {
                return Err("The connection changed. Open the model picker again.".into());
            }
            if agent.busy {
                return Err("Wait for this task to finish before changing its model.".into());
            }
            if connection.backend == Backend::Local {
                let model = model.unwrap_or(&self.default_model);
                validate_model(model)?;
                agent.model = model.into();
            } else {
                agent
                    .model_overrides
                    .retain(|entry| !entry.same_provider(connection));
                if let Some(model) = model {
                    agent.model_overrides.push(Connection {
                        model: model.into(),
                        ..connection.clone()
                    });
                }
            }
            Ok(())
        })
    }

    fn begin(&self, id: u64, task: &str, sender: Option<&str>) -> Result<Agent> {
        if task.trim().is_empty() || task.len() > FILE_LIMIT {
            return Err("Enter a task of up to 64 KiB.".into());
        }
        self.change(|agents| {
            let a = find_mut(agents, id)?;
            if a.busy {
                return Err(format!("{} is already working on a task.", a.name));
            }
            a.busy = true;
            if let Some(name) = sender {
                a.record(EntryKind::Activity, format!("Task from {name}"));
            }
            a.record(EntryKind::User, task.trim());
            Ok(a.clone())
        })
    }

    pub fn send(&self, id: u64, task: &str) -> Result<()> {
        self.send_then(id, task, |reply| {
            if let Ok(text) = reply {
                Self::speak_other_reply(&text);
            }
        })
    }

    pub fn send_then(
        &self,
        id: u64,
        task: &str,
        completion: impl FnOnce(Result<String>) + Send + 'static,
    ) -> Result<()> {
        let agent = self.begin(id, task, None)?;
        let hub = self.clone();
        let worker = std::thread::Builder::new()
            .name(format!("agent-{id}"))
            .spawn(move || {
                completion(hub.execute(agent, true));
            });
        match worker {
            Ok(worker) => {
                let mut workers = self.shared.workers.lock().unwrap();
                workers.retain(|job| !job.is_finished());
                workers.push(worker);
                Ok(())
            }
            Err(error) => {
                let message = format!("Could not start worker: {error}");
                self.finish(id, &Err(message.clone()))?;
                Err(message)
            }
        }
    }

    pub fn wait_for_tasks(&self) {
        let workers = std::mem::take(&mut *self.shared.workers.lock().unwrap());
        for worker in workers {
            let _ = worker.join();
        }
    }

    pub(crate) fn consult(&self, from: &Agent, name: &str, task: &str) -> Result<String> {
        let peers = self.snapshot();
        let peer = peers
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case(name))
            .ok_or_else(|| format!("Unknown teammate {name}"))?;
        if peer.id == from.id {
            return Err("Choose a different teammate.".into());
        }
        let peer = self.begin(peer.id, task, Some(&from.name))?;
        let reply = self.execute(peer, false)?;
        Self::speak_other_reply(&reply);
        Ok(reply)
    }

    fn speak_other_reply(_text: &str) {
        #[cfg(target_os = "macos")]
        crate::mac::other_reply(_text);
    }

    fn execute(&self, agent: Agent, can_consult: bool) -> Result<String> {
        let reply = runtime::run(self, &agent, can_consult);
        self.finish(agent.id, &reply)?;
        reply
    }

    fn finish(&self, id: u64, result: &Result<String>) -> Result<()> {
        let saved = self.change(|agents| {
            let a = find_mut(agents, id)?;
            a.busy = false;
            match result {
                Ok(text) => a.record(EntryKind::Reply, text),
                Err(text) => a.record(EntryKind::Error, text),
            }
            Ok(())
        });
        if let Err(e) = &saved {
            let mut agents = self.shared.agents.lock().unwrap();
            if let Ok(a) = find_mut(Arc::make_mut(&mut agents).as_mut_slice(), id) {
                a.busy = false;
                a.record(
                    EntryKind::Error,
                    format!("Could not save this task result: {e}"),
                );
            }
        }
        saved
    }

    pub(crate) fn activity(&self, id: u64, text: String) -> Result<()> {
        self.change(|agents| {
            find_mut(agents, id)?.record(EntryKind::Activity, text);
            Ok(())
        })
    }

    pub fn computer(&self, id: u64) -> Computer {
        self.shared
            .computers
            .lock()
            .unwrap()
            .entry(id)
            .or_insert_with(|| Computer::new(self.shared.root.join(format!("desktop-{id}.json"))))
            .clone()
    }

    pub fn folder(&self, id: u64) -> PathBuf {
        self.shared.root.join(format!("agent-{id}"))
    }

    fn ensure_folder(&self, id: u64) -> Result<PathBuf> {
        let path = self.folder(id);
        match fs::create_dir(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(err(e)),
        }
        if !fs::symlink_metadata(&path).map_err(err)?.is_dir() {
            return Err("The agent workspace must be an ordinary directory.".into());
        }
        Ok(path)
    }

    pub fn files(&self, id: u64) -> Result<Vec<String>> {
        let mut names = vec![];
        for entry in fs::read_dir(self.ensure_folder(id)?).map_err(err)? {
            let entry = entry.map_err(err)?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if entry.file_type().map_err(err)?.is_file() && valid_name(&name) {
                names.push(name);
            }
        }
        names.sort();
        Ok(names)
    }

    pub fn read_file(&self, id: u64, name: &str) -> Result<String> {
        if !valid_name(name) {
            return Err(filename_help().into());
        }
        let path = self.ensure_folder(id)?.join(name);
        if !fs::symlink_metadata(&path).map_err(err)?.is_file() {
            return Err("Choose an ordinary text file.".into());
        }
        read_text(&path)
    }

    pub fn import_file(&self, id: u64, path: &Path) -> Result<()> {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(filename_help)?;
        if !valid_name(name) {
            return Err(filename_help().into());
        }
        self.create_file(id, name, &read_text(path)?)?;
        self.activity(id, format!("Imported {name}"))
    }

    pub(crate) fn create_file(&self, id: u64, name: &str, text: &str) -> Result<()> {
        if !valid_name(name) {
            return Err(filename_help().into());
        }
        if text.len() > FILE_LIMIT {
            return Err("File exceeds 64 KiB.".into());
        }
        let folder = self.ensure_folder(id)?;
        let mut file = NamedTempFile::new_in(&folder).map_err(err)?;
        file.write_all(text.as_bytes()).map_err(err)?;
        file.as_file().sync_all().map_err(err)?;
        file.persist_noclobber(folder.join(name)).map_err(|e| {
            if e.error.kind() == std::io::ErrorKind::AlreadyExists {
                format!("{name} already exists. Choose a new filename for the revision.")
            } else {
                err(e)
            }
        })?;
        Ok(())
    }
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn find_mut(agents: &mut [Agent], id: u64) -> Result<&mut Agent> {
    agents
        .iter_mut()
        .find(|a| a.id == id)
        .ok_or_else(|| "Teammate no longer exists.".into())
}

fn validate_profile(
    agents: &[Agent],
    except: Option<u64>,
    name: &str,
    role: &str,
    model: &str,
) -> Result<()> {
    if name.trim().is_empty() || name.len() > 80 {
        return Err("Name must have 1–80 bytes.".into());
    }
    if role.len() > 8192 {
        return Err("Instructions can use up to 8192 bytes.".into());
    }
    validate_model(model.trim())?;
    if agents
        .iter()
        .any(|a| Some(a.id) != except && a.name.eq_ignore_ascii_case(name.trim()))
    {
        return Err("A teammate already has that name.".into());
    }
    Ok(())
}

fn filename_help() -> &'static str {
    "Use a simple filename ending in .txt, .md, .csv, .log or .json."
}

fn valid_name(name: &str) -> bool {
    name.len() <= 120
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b" ._-".contains(&c))
        && name.rsplit_once('.').is_some_and(|(_, ext)| {
            ["txt", "md", "csv", "log", "json"]
                .iter()
                .any(|e| ext.eq_ignore_ascii_case(e))
        })
}

fn read_text(path: &Path) -> Result<String> {
    let file = File::open(path).map_err(err)?;
    if !file.metadata().map_err(err)?.is_file() {
        return Err("Choose a regular file.".into());
    }
    let mut bytes = vec![];
    file.take(FILE_LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(err)?;
    if bytes.len() > FILE_LIMIT {
        return Err("File exceeds 64 KiB.".into());
    }
    String::from_utf8(bytes).map_err(|_| "File must contain UTF-8 text.".into())
}

#[cfg(test)]
mod tests;
