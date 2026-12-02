use super::*;
use crate::providers::Backend;
use egui::accesskit::{Action, ActionRequest, NodeId, Role, TreeUpdate};

fn frame(app: &mut Desktop, ctx: &egui::Context, events: Vec<egui::Event>) -> TreeUpdate {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1000.0, 700.0),
        )),
        events,
        ..Default::default()
    };
    ctx.run(input, |ctx| {
        let agents = app.hub.snapshot();
        app.roster(ctx, &agents);
        if let Some(agent) = agents.iter().find(|a| Some(a.id) == app.selected) {
            app.conversation(ctx, agent);
        }
        app.dialogs(ctx);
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
