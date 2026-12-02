use super::*;
use crate::providers::Backend;
use egui::accesskit::{Action, ActionRequest, NodeId, Role, TreeUpdate};

fn frame(app: &mut Desktop, ctx: &egui::Context, events: Vec<egui::Event>) -> TreeUpdate {
    frame_at(app, ctx, egui::vec2(1000.0, 700.0), events)
}

fn frame_at(
    app: &mut Desktop,
    ctx: &egui::Context,
    size: egui::Vec2,
    events: Vec<egui::Event>,
) -> TreeUpdate {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
        events,
        ..Default::default()
    };
    ctx.run(input, |ctx| {
        let agents = app.hub.snapshot();
        let mut open_settings = app.roster(ctx, &agents);
        open_settings |= app.settings.as_ref().is_some_and(|s| s.show_status(ctx));
        if let Some(agent) = agents.iter().find(|a| Some(a.id) == app.selected) {
            if app.show_files {
                app.files_panel(ctx, agent);
            }
            open_settings |= app.conversation(ctx, agent);
        }
        app.dialogs(ctx);
        app.show_settings(ctx, open_settings);
    })
    .platform_output
    .accesskit_update
    .unwrap()
}

fn click(id: NodeId) -> egui::Event {
    egui::Event::AccessKitActionRequest(ActionRequest {
        action: Action::Click,
        target: id,
        data: None,
    })
}

fn button(tree: &TreeUpdate, label: &str) -> NodeId {
    tree.nodes
        .iter()
        .find(|(_, n)| n.role() == Role::Button && n.label() == Some(label))
        .unwrap_or_else(|| panic!("Missing accessible button {label}"))
        .0
}

#[test]
fn connect_a_subscription_from_a_local_only_chat() {
    let directory = tempfile::tempdir().unwrap();
    let hub = Hub::open(directory.path().into(), "local".into(), 11434).unwrap();
    let local = hub.connection();
    let writer = hub.add("Writer", "", "local", &local).unwrap();
    hub.add("Editor", "", "local", &local).unwrap();
    let mut app = Desktop::new(hub);
    app.selected = Some(writer);
    app.drafts.insert(writer, "Unsent draft".into());
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    app.style(&ctx);
    let chat = frame(&mut app, &ctx, vec![]);
    let picker = chat
        .nodes
        .iter()
        .find(|(_, n)| n.label() == Some("Chat subscription or connection"))
        .unwrap()
        .0;
    frame(&mut app, &ctx, vec![click(picker)]);
    let choices = frame(&mut app, &ctx, vec![]);
    #[cfg(target_os = "macos")]
    button(&choices, "Connect ChatGPT…");
    #[cfg(unix)]
    for label in [
        "Connect Claude Code…",
        "Connect Grok…",
        "Connect Google Antigravity…",
    ] {
        button(&choices, label);
    }
    frame(
        &mut app,
        &ctx,
        vec![click(button(&choices, "Connect Ollama account…"))],
    );
    let setup = frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![click(button(&setup, "Cancel"))]);
    frame(&mut app, &ctx, vec![]);
    assert_eq!(app.hub.connections().len(), 1);
    assert!(app.hub.agent_connection(&app.hub.snapshot()[0]) == local);
    frame(&mut app, &ctx, vec![click(picker)]);
    let choices = frame(&mut app, &ctx, vec![]);
    frame(
        &mut app,
        &ctx,
        vec![click(button(&choices, "Connect Ollama account…"))],
    );
    let setup = frame(&mut app, &ctx, vec![]);
    frame(
        &mut app,
        &ctx,
        vec![click(button(&setup, "Use in this chat"))],
    );
    let chat = frame(&mut app, &ctx, vec![]);
    assert!(
        chat.nodes
            .iter()
            .any(|(id, n)| *id == picker && n.value() == Some("Ollama account"))
    );
    assert_eq!(app.drafts[&writer], "Unsent draft");
    drop(app);
    let reopened = Hub::open(directory.path().into(), "local".into(), 11434).unwrap();
    assert_eq!(reopened.connections().len(), 2);
    let agents = reopened.snapshot();
    assert!(reopened.agent_connection(&agents[0]).backend == Backend::OllamaAccount);
    assert!(reopened.agent_connection(&agents[1]) == local);
    assert!(reopened.connection() == local);
}

#[test]
fn create_from_a_saved_subscription_and_change_its_model_with_accessible_controls() {
    let directory = tempfile::tempdir().unwrap();
    let hub = Hub::open(directory.path().into(), "local".into(), 11434).unwrap();
    let claude = Connection {
        backend: Backend::Claude,
        ..Default::default()
    };
    hub.save_connection(claude.clone(), || Ok(())).unwrap();
    hub.save_connection(Connection::default(), || Ok(()))
        .unwrap();
    let mut app = Desktop::new(hub);
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    app.style(&ctx);
    let home = frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![click(button(&home, "New agent"))]);
    let profile = frame(&mut app, &ctx, vec![]);
    let (name, field) = profile
        .nodes
        .iter()
        .find(|(_, n)| n.role() == Role::TextInput)
        .unwrap();
    assert_eq!(profile.focus, *name);
    assert!(!field.labelled_by().is_empty());
    frame(&mut app, &ctx, vec![egui::Event::Text("Writer".into())]);
    let picker = profile
        .nodes
        .iter()
        .find(|(_, n)| n.role() == Role::ComboBox)
        .unwrap();
    assert!(!picker.1.labelled_by().is_empty());
    assert_eq!(picker.1.value(), Some("Ollama on this device"));
    frame(&mut app, &ctx, vec![click(picker.0)]);
    let choices = frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![click(button(&choices, "Claude Code"))]);
    let profile = frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![click(button(&profile, "Start chat"))]);
    let chat = frame(&mut app, &ctx, vec![]);
    assert!(
        app.hub
            .agent_connection(&app.hub.snapshot()[0])
            .same_provider(&claude)
    );
    let composer = chat
        .nodes
        .iter()
        .find(|(_, n)| n.label() == Some("Message Writer"))
        .unwrap();
    assert_eq!(composer.1.role(), Role::MultilineTextInput);
    assert_eq!(chat.focus, composer.0);
    button(&chat, "Writer, Ready");
    frame(
        &mut app,
        &ctx,
        vec![click(button(&chat, "Model · Provider default"))],
    );
    frame(&mut app, &ctx, vec![]);
    let model = frame(&mut app, &ctx, vec![egui::Event::Text("sonnet".into())]);
    frame(&mut app, &ctx, vec![click(button(&model, "Apply"))]);
    let chat = frame(&mut app, &ctx, vec![]);
    button(&chat, "Model · sonnet");
    let composer = chat
        .nodes
        .iter()
        .find(|(_, n)| n.label() == Some("Message Writer"))
        .unwrap();
    assert_eq!(chat.focus, composer.0);
    assert_eq!(app.hub.snapshot()[0].model_for(&claude), "sonnet");
    frame(&mut app, &ctx, vec![click(button(&chat, "Model · sonnet"))]);
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![egui::Event::Text("-draft".into())]);
    frame(
        &mut app,
        &ctx,
        vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    let chat = frame(&mut app, &ctx, vec![]);
    assert!(app.model_picker.is_none());
    assert_eq!(app.hub.snapshot()[0].model_for(&claude), "sonnet");
    assert_eq!(chat.focus, composer.0);
}

#[test]
fn switch_the_chat_subscription_from_the_composer_and_keep_the_draft() {
    let directory = tempfile::tempdir().unwrap();
    let hub = Hub::open(directory.path().into(), "local".into(), 11434).unwrap();
    let work = Connection {
        backend: Backend::ChatGpt,
        account: "work-account".into(),
        account_name: "Work".into(),
        model: "work-model".into(),
    };
    let personal = Connection {
        account: "personal-account".into(),
        account_name: "Personal".into(),
        model: "personal-model".into(),
        ..work.clone()
    };
    for saved in [&work, &personal, &Connection::default()] {
        hub.save_connection(saved.clone(), || Ok(())).unwrap();
    }
    let writer = hub.add("Writer", "", "local", &personal).unwrap();
    let editor = hub.add("Editor", "", "local", &personal).unwrap();
    let mut app = Desktop::new(hub);
    app.selected = Some(writer);
    app.focus_composer = true;
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    app.style(&ctx);
    frame(&mut app, &ctx, vec![]);
    let chat = frame(&mut app, &ctx, vec![egui::Event::Text("My draft".into())]);
    let (picker, node) = chat
        .nodes
        .iter()
        .find(|(_, n)| {
            n.role() == Role::ComboBox && n.label() == Some("Chat subscription or connection")
        })
        .expect("the composer must offer a subscription picker");
    assert_eq!(node.value(), Some("ChatGPT · Personal"));
    app.show_files = true;
    for width in [720.0, 940.0] {
        let small = frame_at(&mut app, &ctx, egui::vec2(width, 490.0), vec![]);
        let bounds = |id| {
            small
                .nodes
                .iter()
                .find(|(n, _)| *n == id)
                .unwrap()
                .1
                .bounds()
                .unwrap()
        };
        let account = bounds(*picker);
        let model = bounds(button(&small, "Model · personal-model"));
        let send = bounds(button(&small, "Send"));
        assert!(account.x1 <= model.x0 && model.x1 <= send.x0);
        assert!(
            (account.y1 - send.y1).abs() <= 1.0 && (model.y1 - send.y1).abs() <= 1.0,
            "The chat controls must align: {account:?}, {model:?}, {send:?}"
        );
    }
    app.show_files = false;
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![click(*picker)]);
    let menu = frame(&mut app, &ctx, vec![]);
    button(&menu, "ChatGPT · Personal");
    button(&menu, "Manage connections…");
    frame(&mut app, &ctx, vec![click(button(&menu, "ChatGPT · Work"))]);
    let switched = frame(&mut app, &ctx, vec![]);
    button(&switched, "Model · work-model");
    assert_eq!(app.drafts[&writer], "My draft");
    frame(&mut app, &ctx, vec![click(*picker)]);
    let menu = frame(&mut app, &ctx, vec![]);
    frame(
        &mut app,
        &ctx,
        vec![click(button(&menu, "Manage connections…"))],
    );
    let settings = frame(&mut app, &ctx, vec![]);
    assert!(
        settings
            .nodes
            .iter()
            .any(|(_, n)| n.role() == Role::Window && n.label() == Some("Settings"))
    );
    frame(&mut app, &ctx, vec![click(button(&settings, "Close"))]);
    let chat = frame(&mut app, &ctx, vec![]);
    assert!(
        !chat
            .nodes
            .iter()
            .any(|(_, n)| n.role() == Role::Window && n.label() == Some("Settings"))
    );
    drop(app);
    let reopened = Hub::open(directory.path().into(), "local".into(), 11434).unwrap();
    let agents = reopened.snapshot();
    let saved = |id| reopened.agent_connection(agents.iter().find(|a| a.id == id).unwrap());
    assert!(saved(writer).same_provider(&work));
    assert!(saved(editor).same_provider(&personal));
    assert!(reopened.connection().same_provider(&Connection::default()));
}

#[test]
fn return_in_the_name_field_opens_a_chat_ready_for_typing() {
    let directory = tempfile::tempdir().unwrap();
    let hub = Hub::open(directory.path().into(), "local".into(), 11434).unwrap();
    let mut app = Desktop::new(hub);
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    app.style(&ctx);
    app.new_agent();
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![egui::Event::Text("Editor".into())]);
    frame(
        &mut app,
        &ctx,
        vec![egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    let chat = frame(&mut app, &ctx, vec![]);
    assert!(!app.creating);
    let composer = chat
        .nodes
        .iter()
        .find(|(_, n)| n.label() == Some("Message Editor"))
        .unwrap();
    assert_eq!(chat.focus, composer.0);
    assert!(app.hub.snapshot()[0].entries.is_empty());
}
