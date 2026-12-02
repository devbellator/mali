use super::*;
use std::time::{Duration, Instant};

fn open(root: &Path) -> Hub {
    let model = "model".to_owned();
    let hub = Hub::open(root.to_owned(), model.clone(), 11434).unwrap();
    if hub.snapshot().is_empty() {
        hub.add("First", "Maintain owned files.", &model, &hub.connection())
            .unwrap();
        hub.add("Second", "Maintain owned files.", &model, &hub.connection())
            .unwrap();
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
    let id = hub.add("Writer", "", &model, &hub.connection()).unwrap();
    assert_eq!(id, 1);
    assert!(hub.snapshot()[0].entries.is_empty());
    drop(hub);
    let restored = Hub::open(dir.path().into(), model, 11434).unwrap();
    let agents = restored.snapshot();
    assert_eq!(agents.len(), 1);
    assert_eq!(agents[0].name, "Writer");
    assert!(agents[0].role.is_empty());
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
    assert!(
        hub.update(1, "Uncommitted", "role", "model", &hub.connection())
            .is_err()
    );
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

#[cfg(target_os = "macos")]
#[test]
fn chat_subscription_keeps_the_account_and_selected_model_across_restarts() {
    let dir = tempfile::tempdir().unwrap();
    let hub = open(dir.path());
    let account = Connection {
        account: "test-account".into(),
        account_name: "Work".into(),
        model: "shared-model".into(),
        ..Connection::for_backend(Backend::ChatGpt)
    };
    hub.connect_subscription(1, account.clone()).unwrap();
    let custom = Connection {
        model: "my-model".into(),
        ..account.clone()
    };
    hub.connect_subscription(2, custom).unwrap();
    let third = hub.add("Third", "", "model", &account).unwrap();
    drop(hub);
    let hub = open(dir.path());
    let team = hub.snapshot();
    for agent in team.iter() {
        assert!(hub.agent_connection(agent) == account);
    }
    assert_eq!(team[0].model_for(&account), "shared-model");
    assert_eq!(team[1].model_for(&account), "my-model");
    assert_eq!(
        team.iter()
            .find(|a| a.id == third)
            .unwrap()
            .model_for(&account),
        "shared-model"
    );
    assert_eq!(hub.connections().len(), 2);
    assert!(hub.connection().backend == Backend::Local);
}

#[test]
fn failed_chat_binding_can_retry_without_duplicating_or_changing_the_default() {
    let dir = tempfile::tempdir().unwrap();
    let hub = open(dir.path());
    let subscription = Connection::for_backend(Backend::OllamaAccount);
    hub.begin(2, "active task", None).unwrap();
    assert!(hub.connect_subscription(2, subscription.clone()).is_err());
    assert_eq!(hub.connections().len(), 1);
    let team = dir.path().join("team.json");
    let original = dir.path().join("previous-team.json");
    fs::rename(&team, &original).unwrap();
    fs::create_dir(&team).unwrap();
    assert!(hub.connect_subscription(1, subscription.clone()).is_err());
    assert!(hub.agent_connection(&hub.snapshot()[0]).backend == Backend::Local);
    fs::remove_dir(&team).unwrap();
    fs::rename(&original, &team).unwrap();
    hub.connect_subscription(1, subscription.clone()).unwrap();
    assert_eq!(hub.connections().len(), 2);
    assert!(hub.agent_connection(&hub.snapshot()[0]) == subscription);
    assert!(hub.connection().backend == Backend::Local);
}

#[test]
fn chat_models_follow_the_agent_and_account_across_restarts() {
    let dir = tempfile::tempdir().unwrap();
    let hub = open(dir.path());
    let local = hub.connection();
    hub.set_model(1, &local, Some("local-choice")).unwrap();
    let account = Connection {
        backend: crate::providers::Backend::ChatGpt,
        account: "first-account".into(),
        model: "team-default".into(),
        ..Connection::default()
    };
    hub.save_connection(account.clone(), || Ok(())).unwrap();
    assert!(
        hub.agent_connection(&hub.snapshot()[0])
            .same_provider(&local)
    );
    hub.update(1, "First", "", "local-choice", &account)
        .unwrap();
    assert!(hub.set_model(1, &local, Some("stale")).is_err());
    hub.set_model(1, &account, Some("agent-choice")).unwrap();
    let other = Connection {
        account: "second-account".into(),
        ..account.clone()
    };
    assert!(hub.set_agent_connection(1, &other).is_err());
    hub.save_connection(other.clone(), || Ok(())).unwrap();
    assert_eq!(hub.snapshot()[0].model_for(&other), "team-default");
    assert!(hub.set_model(1, &other, Some("wrong-account")).is_err());
    assert!(
        hub.agent_connection(&hub.snapshot()[0])
            .same_provider(&account)
    );
    let id = hub.add("Third", "", "model", &other).unwrap();
    assert!(
        hub.agent_connection(&hub.snapshot()[(id - 1) as usize])
            .same_provider(&other)
    );
    let changed = Connection {
        model: "new-default".into(),
        ..account
    };
    hub.save_connection(changed.clone(), || Ok(())).unwrap();
    drop(hub);
    let hub = open(dir.path());
    let agents = hub.snapshot();
    assert!(hub.agent_connection(&agents[0]).same_provider(&changed));
    assert!(hub.agent_connection(&agents[1]).same_provider(&local));
    assert!(hub.agent_connection(&agents[2]).same_provider(&other));
    assert_eq!(hub.connections().len(), 3);
    assert_eq!(agents[0].model_for(&changed), "agent-choice");
    assert_eq!(agents[1].model_for(&changed), "new-default");
    assert_eq!(agents[0].model_for(&local), "local-choice");
    assert!(hub.set_model(1, &changed, Some("invalid model")).is_err());
    assert_eq!(hub.snapshot()[0].model_for(&changed), "agent-choice");
    hub.set_model(1, &changed, None).unwrap();
    assert_eq!(hub.snapshot()[0].model_for(&changed), "new-default");
    hub.save_connection(local.clone(), || Ok(())).unwrap();
    hub.set_agent_connection(1, &local).unwrap();
    hub.set_model(1, &local, None).unwrap();
    assert_eq!(hub.snapshot()[0].model_for(&local), hub.default_model);
    hub.begin(1, "active task", None).unwrap();
    assert!(hub.set_model(1, &local, Some("new-model")).is_err());
    assert!(hub.set_agent_connection(1, &other).is_err());
    assert!(
        hub.agent_connection(&hub.snapshot()[0])
            .same_provider(&local)
    );
}

#[test]
fn legacy_agents_keep_the_connection_used_before_upgrading() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    fs::write(
        root.join("connection.json"),
        r#"{"backend":"chat_gpt","account":"original","model":"plan-model"}"#,
    )
    .unwrap();
    fs::write(
        root.join("team.json"),
        r#"[{"id":1,"name":"Existing","role":"","model":"local","busy":false,"entries":[]}]"#,
    )
    .unwrap();
    let hub = Hub::open(root.into(), "local".into(), 11434).unwrap();
    hub.save_connection(Connection::default(), || Ok(()))
        .unwrap();
    drop(hub);
    let hub = Hub::open(root.into(), "local".into(), 11434).unwrap();
    assert_eq!(hub.agent_connection(&hub.snapshot()[0]).account, "original");
    assert!(hub.connection().backend == Backend::Local);
}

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
