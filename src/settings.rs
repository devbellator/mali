mod chatgpt;
mod form;
use crate::{
    providers::{Backend, Connection},
    team::{Agent, Hub},
};
use eframe::egui;
use form::ConnectionForm;

pub struct ChatSubscription {
    agent_id: u64,
    agent_name: String,
    form: ConnectionForm,
}

impl ChatSubscription {
    pub fn new(agent: &Agent, backend: Backend) -> Self {
        Self {
            agent_id: agent.id,
            agent_name: agent.name.clone(),
            form: ConnectionForm::new(Connection::for_backend(backend)),
        }
    }

    pub fn show(&mut self, ctx: &egui::Context, hub: &Hub) -> bool {
        let backend = self.form.draft.backend;
        let mut close = false;
        let modal =
            egui::Modal::new(egui::Id::new(("chat_subscription", self.agent_id))).show(ctx, |ui| {
                ui.set_width((ctx.content_rect().width() - 60.0).clamp(240.0, 430.0));
                ui.heading(format!("{} for {}", backend.label(), self.agent_name));
                egui::ScrollArea::vertical()
                    .max_height((ctx.content_rect().height() - 140.0).max(100.0))
                    .show(ui, |ui| self.form.fields(ui));
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(
                            self.form.ready_to_save(),
                            egui::Button::new("Use in this chat"),
                        )
                        .clicked()
                    {
                        match self.form.validated().and_then(|connection| {
                            hub.connect_subscription(self.agent_id, connection)
                        }) {
                            Ok(()) => close = true,
                            Err(error) => self.form.message = error,
                        }
                    }
                    close |= ui.button("Cancel").clicked();
                });
            });
        !close && !modal.should_close()
    }
}

pub struct Settings {
    form: ConnectionForm,
    saved: Connection,
    open: bool,
    save_when_ready: bool,
}

impl Settings {
    pub fn new(connection: Connection) -> Self {
        Self {
            saved: connection.clone(),
            form: ConnectionForm::new(connection),
            open: true,
            save_when_ready: false,
        }
    }

    pub fn show_status(&self, ctx: &egui::Context) -> bool {
        if self.open || (!self.form.chat.pending() && self.form.message.is_empty()) {
            return false;
        }
        egui::TopBottomPanel::bottom("connection_progress")
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if self.form.chat.pending() {
                        ui.label("Finishing ChatGPT connection…");
                    } else {
                        ui.label("Connection not saved. Your draft is kept in Settings.");
                    }
                    ui.button("Open Settings").clicked()
                })
                .inner
            })
            .inner
    }

    pub fn show(&mut self, ctx: &egui::Context, hub: &Hub, raise: bool) {
        if raise {
            if !self.changed() && self.saved != hub.connection() {
                self.saved = hub.connection();
                self.form.draft = self.saved.clone();
                self.form.chat = Default::default();
            }
            self.open = true;
            self.save_when_ready = false;
        }
        if self.form.draft.backend == Backend::ChatGpt {
            self.form.chat.poll(ctx, &mut self.form.draft);
        }
        if self.save_when_ready && !self.form.chat.pending() {
            self.save_when_ready = false;
            let result = if let Some(error) = self.form.chat.error() {
                Err(error.to_owned())
            } else {
                self.save(hub)
            };
            if let Err(error) = result {
                self.form.message =
                    format!("Connection not saved: {error} Your selections are kept here.");
            }
        }
        if !self.open {
            return;
        }
        let popup_open = egui::Popup::is_any_open(ctx);
        let mut open = true;
        let mut saved = false;
        let mut close = false;
        let window = egui::Window::new("Settings")
            .id(egui::Id::new("settings"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .max_height((ctx.content_rect().height() - 88.0).max(180.0))
            .default_width(430.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.strong(concat!("Installed version ", env!("CARGO_PKG_VERSION")));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        close = ui.button("Close").clicked();
                    });
                });
                #[cfg(mali_updates)]
                ui.horizontal_wrapped(crate::mac::updates::settings);
                #[cfg(not(mali_updates))]
                ui.hyperlink_to(
                    "View latest release",
                    "https://github.com/devbellator/mali/releases/latest",
                );
                ui.separator();
                egui::ScrollArea::vertical()
                    .id_salt("settings_details")
                    .show(ui, |ui| saved = self.contents(ui, hub));
            });
        if let Some(window) = window {
            let layer = window.response.layer_id;
            if raise {
                ctx.move_to_top(layer);
            }
            if !popup_open
                && ctx.top_layer_id() == Some(layer)
                && ctx.memory(|memory| memory.is_above_modal_layer(layer))
                && ctx
                    .input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
            {
                close = true;
            }
        }
        if saved {
            self.open = false;
        } else if close || !open {
            self.close(hub);
        }
    }

    fn discard(&mut self, hub: &Hub) {
        self.saved = hub.connection();
        self.form = ConnectionForm::new(self.saved.clone());
        self.save_when_ready = false;
    }

    fn changed(&self) -> bool {
        self.form.draft != self.saved || !self.form.key.trim().is_empty()
    }

    fn close(&mut self, hub: &Hub) {
        self.open = false;
        if self.form.draft.backend == Backend::ChatGpt && self.form.chat.pending() {
            self.save_when_ready = true;
        } else if !self.form.key.trim().is_empty() {
            self.form.message = "Key not saved. Finish entering your API key and choose Save connection. Your draft stays here until you save or clear it.".into();
        } else if let Err(error) = self.save(hub) {
            self.form.message =
                format!("Connection not saved: {error} Your selections are kept here.");
        }
    }

    fn contents(&mut self, ui: &mut egui::Ui, hub: &Hub) -> bool {
        let provider_label =
            ui.label(egui::RichText::new("Default connection for new agents").strong());
        let previous = self.form.draft.backend;
        egui::ComboBox::from_id_salt("provider")
            .width(ui.available_width())
            .selected_text(previous.label())
            .show_ui(ui, |ui| {
                for backend in Backend::SUBSCRIPTIONS.iter().copied().chain([
                    Backend::Local,
                    Backend::OllamaKey,
                    Backend::Xai,
                ]) {
                    ui.selectable_value(&mut self.form.draft.backend, backend, backend.label());
                }
            })
            .response
            .labelled_by(provider_label.id);
        let backend = self.form.draft.backend;
        if previous != backend {
            self.form = ConnectionForm::new(
                hub.connections()
                    .into_iter()
                    .find(|saved| saved.backend == backend)
                    .unwrap_or_else(|| Connection::for_backend(backend)),
            );
        }
        self.form.fields(ui);
        if hub.connection() != self.saved && ui.button("Use active connection").clicked() {
            self.discard(hub);
        }
        if (self.changed() || self.form.chat.pending() || !self.form.message.is_empty())
            && ui.button("Discard changes").clicked()
        {
            self.discard(hub);
            return true;
        }
        if ui
            .add_enabled(
                self.form.ready_to_save(),
                egui::Button::new("Save connection"),
            )
            .clicked()
        {
            match self.save(hub) {
                Ok(()) => return true,
                Err(error) => self.form.message = error,
            }
        }
        #[cfg(target_os = "macos")]
        {
            ui.separator();
            ui.label(egui::RichText::new("Voice").strong());
            ui.label("Read replies aloud");
            let previous = crate::mac::speech_scope();
            let mut scope = previous;
            ui.horizontal_wrapped(|ui| {
                for (value, label) in [(0, "Off"), (1, "Voice commands"), (2, "All replies")] {
                    ui.radio_value(&mut scope, value, label);
                }
            });
            if scope != previous {
                crate::mac::set_speech_scope(scope);
            }
            ui.weak("All replies includes new typed, spoken, and delegated answers.");
            ui.label(crate::mac::status());
            if ui.button("Choose voice or wake phrase…").clicked() {
                crate::mac::options();
            }
        }
        false
    }

    fn save(&mut self, hub: &Hub) -> Result<(), String> {
        if !self.changed() {
            self.form.message.clear();
            return Ok(());
        }
        if hub.connection() != self.saved {
            return Err("The active connection changed elsewhere. Choose Use active connection to reload it before saving.".into());
        }
        let connection = self.form.validated()?;
        hub.save_connection(connection.clone(), || self.form.prepare_credentials())?;
        self.saved = connection.clone();
        self.form.draft = connection;
        self.form.key.clear();
        self.form.message.clear();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace() -> (tempfile::TempDir, Hub) {
        let directory = tempfile::tempdir().unwrap();
        let hub = Hub::open(directory.path().into(), String::new(), 11434).unwrap();
        (directory, hub)
    }

    fn account_connection(model: &str) -> Connection {
        Connection {
            backend: Backend::OllamaAccount,
            model: model.into(),
            ..Connection::default()
        }
    }

    fn frame(
        settings: &mut Settings,
        ctx: &egui::Context,
        hub: &Hub,
        events: Vec<egui::Event>,
        raise: bool,
    ) -> egui::accesskit::TreeUpdate {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000.0, 700.0),
                )),
                events,
                ..Default::default()
            },
            |ctx| {
                let reopen = settings.show_status(ctx);
                settings.show(ctx, hub, raise || reopen);
            },
        )
        .platform_output
        .accesskit_update
        .unwrap()
    }

    #[test]
    fn close_button_hides_settings_and_reopening_keeps_an_incomplete_draft() {
        use egui::accesskit::{Action, ActionRequest, Role};
        let (_directory, hub) = workspace();
        let mut settings = Settings::new(hub.connection());
        settings.form.draft.backend = Backend::Xai;
        settings.form.key = "unfinished-secret".into();
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        frame(&mut settings, &ctx, &hub, vec![], false);
        let tree = frame(&mut settings, &ctx, &hub, vec![], false);
        assert!(
            !tree
                .nodes
                .iter()
                .any(|(_, n)| n.label() == Some("Authorize saved credential"))
        );
        let close = tree
            .nodes
            .iter()
            .find(|(_, n)| n.role() == Role::Button && n.label() == Some("Close window"))
            .unwrap()
            .0;
        frame(
            &mut settings,
            &ctx,
            &hub,
            vec![egui::Event::AccessKitActionRequest(ActionRequest {
                action: Action::Click,
                target: close,
                data: None,
            })],
            false,
        );
        assert!(
            !settings.open,
            "The Settings close button must dismiss an unfinished connection"
        );
        let hidden = frame(&mut settings, &ctx, &hub, vec![], false);
        assert!(
            !hidden
                .nodes
                .iter()
                .any(|(_, n)| n.role() == Role::Window && n.label() == Some("Settings"))
        );
        let reopen = hidden
            .nodes
            .iter()
            .find(|(_, n)| n.role() == Role::Button && n.label() == Some("Open Settings"))
            .unwrap()
            .0;
        frame(
            &mut settings,
            &ctx,
            &hub,
            vec![egui::Event::AccessKitActionRequest(ActionRequest {
                action: Action::Click,
                target: reopen,
                data: None,
            })],
            false,
        );
        frame(&mut settings, &ctx, &hub, vec![], false);
        assert!(settings.open);
        assert_eq!(settings.form.key, "unfinished-secret");
        assert!(settings.form.draft.backend == Backend::Xai);
        assert!(hub.connection().backend == Backend::Local);
    }

    #[test]
    fn escape_dismisses_settings_after_dismissing_its_provider_popup() {
        use egui::accesskit::{Action, ActionRequest, Role};
        let (_directory, hub) = workspace();
        let mut settings = Settings::new(hub.connection());
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        frame(&mut settings, &ctx, &hub, vec![], false);
        let tree = frame(&mut settings, &ctx, &hub, vec![], false);
        let picker = tree
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::ComboBox)
            .unwrap()
            .0;
        frame(
            &mut settings,
            &ctx,
            &hub,
            vec![egui::Event::AccessKitActionRequest(ActionRequest {
                action: Action::Click,
                target: picker,
                data: None,
            })],
            false,
        );
        frame(&mut settings, &ctx, &hub, vec![], false);
        assert!(egui::Popup::is_any_open(&ctx));
        let escape = || egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&mut settings, &ctx, &hub, vec![escape()], false);
        assert!(settings.open);
        assert!(!egui::Popup::is_any_open(&ctx));
        frame(&mut settings, &ctx, &hub, vec![], false);
        frame(&mut settings, &ctx, &hub, vec![escape()], false);
        assert!(!settings.open);
    }

    #[test]
    fn escape_does_not_close_settings_behind_another_window() {
        let (_directory, hub) = workspace();
        let mut settings = Settings::new(hub.connection());
        let ctx = egui::Context::default();
        for pressed in [false, false, false, true] {
            let _ = ctx.run(
                egui::RawInput {
                    events: if pressed {
                        vec![egui::Event::Key {
                            key: egui::Key::Escape,
                            physical_key: None,
                            pressed: true,
                            repeat: false,
                            modifiers: egui::Modifiers::NONE,
                        }]
                    } else {
                        Vec::new()
                    },
                    ..Default::default()
                },
                |ctx| {
                    settings.show(ctx, &hub, false);
                    let other = egui::Window::new("Other window")
                        .show(ctx, |ui| ui.label("Keep this window active"))
                        .unwrap();
                    ctx.move_to_top(other.response.layer_id);
                },
            );
        }
        assert!(settings.open);
    }

    #[test]
    fn closing_changed_settings_persists_without_explicit_save() {
        let (directory, hub) = workspace();
        let mut settings = Settings::new(hub.connection());
        settings.form.draft = account_connection("chosen-model");
        settings.close(&hub);
        assert!(!settings.open);
        assert!(hub.connection() == settings.form.draft);
        let stored: Connection = serde_json::from_slice(
            &std::fs::read(directory.path().join("connection.json")).unwrap(),
        )
        .unwrap();
        assert!(stored == settings.form.draft);
        assert!(!settings.changed());
    }

    #[test]
    fn unchanged_settings_do_not_write_a_connection() {
        let (directory, hub) = workspace();
        let mut settings = Settings::new(hub.connection());
        settings.close(&hub);
        assert!(!settings.open);
        assert!(!directory.path().join("connection.json").exists());
    }

    #[test]
    fn closing_incomplete_connection_preserves_draft_without_trapping_the_user() {
        let (_directory, hub) = workspace();
        let saved = hub.connection();
        let mut settings = Settings::new(saved.clone());
        settings.form.draft.backend = Backend::ChatGpt;
        settings.close(&hub);
        assert!(!settings.open);
        assert!(settings.form.message.contains("not saved"));
        assert!(hub.connection() == saved);
        assert!(settings.form.draft.backend == Backend::ChatGpt);
    }

    #[test]
    fn close_cannot_commit_a_partially_entered_key() {
        let (_directory, hub) = workspace();
        let mut settings = Settings::new(hub.connection());
        settings.form.draft.backend = Backend::Xai;
        settings.form.key = "unfinished-secret".into();
        settings.close(&hub);
        assert!(!settings.open);
        assert!(settings.form.message.contains("Key not saved"));
        assert!(hub.connection().backend == Backend::Local);
        assert_eq!(settings.form.key, "unfinished-secret");
    }

    #[test]
    fn stale_settings_cannot_replace_a_newer_connection() {
        let (_directory, hub) = workspace();
        let mut settings = Settings::new(hub.connection());
        settings.form.draft = account_connection("draft-model");
        let newer = account_connection("newer-model");
        hub.save_connection(newer.clone(), || Ok(())).unwrap();
        settings.close(&hub);
        assert!(!settings.open);
        assert!(settings.form.message.contains("changed elsewhere"));
        assert!(hub.connection() == newer);
    }

    #[test]
    fn persistence_failure_keeps_the_draft_and_allows_dismissal() {
        let (directory, hub) = workspace();
        let saved = hub.connection();
        std::fs::create_dir(directory.path().join("connection.json")).unwrap();
        let mut settings = Settings::new(saved.clone());
        settings.form.draft = account_connection("draft-model");
        settings.close(&hub);
        assert!(!settings.open);
        assert!(settings.form.message.contains("not saved"));
        assert!(hub.connection() == saved);
        assert_eq!(settings.form.draft.model, "draft-model");
    }

    #[test]
    fn discard_clears_an_incomplete_key_and_allows_returning_to_chat() {
        let (_directory, hub) = workspace();
        let mut settings = Settings::new(hub.connection());
        settings.form.draft.backend = Backend::Xai;
        settings.form.key = "unfinished-secret".into();
        settings.close(&hub);
        assert!(!settings.open);
        settings.discard(&hub);
        settings.close(&hub);
        assert!(!settings.open);
        assert!(settings.form.key.is_empty());
        assert!(settings.form.message.is_empty());
        assert!(!settings.changed());
        assert!(settings.form.draft == hub.connection());
    }
}
