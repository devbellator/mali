use super::*;
use std::time::{Duration, Instant};

fn open(root: &Path) -> Hub {
    let model = "model".to_owned();
    let hub = Hub::open(root.to_owned(), model.clone(), 11434).unwrap();
    if hub.snapshot().is_empty() {
        hub.add("First", "Maintain owned files.", &model).unwrap();
        hub.add("Second", "Maintain owned files.", &model).unwrap();
    }
    hub
}

#[test]
fn new_workspace_is_empty_and_only_restores_teammates_that_were_added() {
    let dir = tempfile::tempdir().unwrap();
    let model = "model".to_owned();
    let hub = Hub::open(dir.path().into(), model.clone(), 11434).unwrap();
    assert!(hub.snapshot().is_empty());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    let id = hub
        .add("Writer", "Maintain project notes.", &model)
        .unwrap();
    assert_eq!(id, 1);
    assert!(hub.snapshot()[0].entries.is_empty());
    drop(hub);
    let restored = Hub::open(dir.path().into(), model, 11434).unwrap();
    let agents = restored.snapshot();
    assert_eq!(agents.len(), 1);
    assert_eq!(agents[0].name, "Writer");
    assert!(agents[0].entries.is_empty());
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
    assert_eq!(hub.snapshot()[0].name, "First");
    assert_eq!(fs::read(dir.path().join("team.json")).unwrap(), before);

    fs::remove_file(dir.path().join("team.json")).unwrap();
    fs::create_dir(dir.path().join("team.json")).unwrap();
    assert!(hub.update(1, "Uncommitted", "role", "model").is_err());
    assert_eq!(hub.snapshot()[0].name, "First");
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
    hub.create_file(1, "draft.md", "First draft").unwrap();
    hub.create_file(2, "draft.md", "Second draft").unwrap();
    assert!(hub.create_file(1, "draft.md", "Replacement").is_err());
    assert_eq!(hub.read_file(1, "draft.md").unwrap(), "First draft");
    assert_eq!(hub.read_file(2, "draft.md").unwrap(), "Second draft");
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
    hub.create_file(2, "private.md", "Second only").unwrap();
    std::os::unix::fs::symlink(
        hub.folder(2).join("private.md"),
        hub.folder(1).join("linked.md"),
    )
    .unwrap();
    assert!(hub.read_file(1, "linked.md").is_err());
    assert!(hub.files(1).unwrap().is_empty());
    assert!(hub.create_file(1, "linked.md", "Replacement").is_err());
    assert_eq!(hub.read_file(2, "private.md").unwrap(), "Second only");
}

#[test]
fn existing_workspace_defaults_to_local_and_saves_only_valid_connection_settings() {
    use crate::providers::Backend;
    let dir = tempfile::tempdir().unwrap();
    let hub = open(dir.path());
    assert!(matches!(hub.connection().backend, Backend::Local));
    let cloud = Connection {
        backend: Backend::OllamaAccount,
        model: "account-model".into(),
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
    assert_eq!(restored.connection().model, "account-model");
    assert_eq!(restored.snapshot()[0].model, "model");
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
        assert!(description.contains("Second") && description.contains("Open document"));
        hub.answer_permission(id, false);
        hub.answer_permission(id, true);
        assert!(!worker.join().unwrap());
        assert!(hub.pending_permission().is_none());
    });
}
