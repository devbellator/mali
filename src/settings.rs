mod chatgpt;
use crate::{
    keys,
    providers::{Backend, Connection},
    team::Hub,
};
use eframe::egui;

pub struct Settings {
    draft: Connection,
    saved: Connection,
    open: bool,
    save_when_ready: bool,
    key: String,
    chat: chatgpt::ChatSettings,
    message: String,
}

impl Settings {
    pub fn new(connection: Connection) -> Self {
        Self {
            saved: connection.clone(),
            draft: connection,
            open: true,
            save_when_ready: false,
            key: String::new(),
            chat: Default::default(),
            message: String::new(),
        }
    }

    pub fn show(&mut self, ctx: &egui::Context, hub: &Hub, raise: bool) {
        if raise {
            if !self.changed() && self.saved != hub.connection() {
                self.saved = hub.connection();
                self.draft = self.saved.clone();
                self.chat = Default::default();
            }
            self.open = true;
            self.save_when_ready = false;
        }
        if self.draft.backend == Backend::ChatGpt {
            self.chat.poll(ctx, &mut self.draft);
        }
        if self.save_when_ready && !self.chat.pending() {
            self.save_when_ready = false;
            let result = if let Some(error) = self.chat.error() {
                Err(error.to_owned())
            } else {
                self.save(hub)
            };
            if let Err(error) = result {
                self.message =
                    format!("Connection not saved: {error} Your selections are kept here.");
                self.open = true;
            }
        }
        if !self.open {
            if self.chat.pending() {
                egui::TopBottomPanel::bottom("connection_progress").show(ctx, |ui| {
                    ui.label(
                        "Finishing ChatGPT connection… Settings will reopen if it needs attention.",
                    );
                });
            }
            return;
        }
        let mut open = true;
        let mut saved = false;
        let window = egui::Window::new("Settings")
            .id(egui::Id::new("settings"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .max_height((ctx.content_rect().height() - 88.0).max(180.0))
            .default_width(430.0)
            .show(ctx, |ui| {
                ui.strong(concat!("Installed version ", env!("CARGO_PKG_VERSION")));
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
        if raise && let Some(window) = window {
            ctx.move_to_top(window.response.layer_id);
        }
        if saved {
            self.open = false;
        } else if !open {
            self.close(hub);
        }
    }

    fn discard(&mut self, hub: &Hub) {
        self.saved = hub.connection();
        self.draft = self.saved.clone();
        self.key.clear();
        self.chat = Default::default();
        self.message.clear();
        self.save_when_ready = false;
    }

    fn changed(&self) -> bool {
        self.draft != self.saved || !self.key.trim().is_empty()
    }

    fn close(&mut self, hub: &Hub) {
        if self.draft.backend == Backend::ChatGpt && self.chat.pending() {
            self.save_when_ready = true;
            self.open = false;
        } else if !self.changed() {
            self.open = false;
        } else if !self.key.trim().is_empty() {
            self.message = "Key not saved. Finish entering your API key and choose Save connection. Your draft stays here until you save or clear it.".into();
        } else {
            match self.save(hub) {
                Ok(()) => self.open = false,
                Err(error) => {
                    self.message =
                        format!("Connection not saved: {error} Your selections are kept here.")
                }
            }
        }
    }

    fn contents(&mut self, ui: &mut egui::Ui, hub: &Hub) -> bool {
        let provider_label =
            ui.label(egui::RichText::new("Default connection for new agents").strong());
        let previous = self.draft.backend;
        egui::ComboBox::from_id_salt("provider")
            .width(ui.available_width())
            .selected_text(previous.label())
            .show_ui(ui, |ui| {
                for backend in [
                    #[cfg(target_os = "macos")]
                    Backend::ChatGpt,
                    #[cfg(unix)]
                    Backend::Claude,
                    #[cfg(unix)]
                    Backend::Grok,
                    #[cfg(unix)]
                    Backend::Google,
                    Backend::Local,
                    Backend::OllamaAccount,
                    Backend::OllamaKey,
                    Backend::Xai,
                ] {
                    ui.selectable_value(&mut self.draft.backend, backend, backend.label());
                }
            })
            .response
            .labelled_by(provider_label.id);
        let backend = self.draft.backend;
        if previous != backend {
            self.draft = hub
                .connections()
                .into_iter()
                .find(|saved| saved.backend == backend)
                .unwrap_or_else(|| Connection {
                    backend,
                    model: backend.default_model().into(),
                    ..Connection::default()
                });
            self.chat = Default::default();
            self.key.clear();
            self.message.clear();
        }
        match backend {
            Backend::ChatGpt => self.chat.show(ui, &mut self.draft),
            Backend::Claude | Backend::Grok | Backend::Google => {
                let (client, url) = match backend {
                    Backend::Claude => ("Claude Code", "https://code.claude.com/docs/en/setup"),
                    Backend::Grok => ("Grok CLI", "https://docs.grok.com/build/cli"),
                    _ => (
                        "Google Antigravity CLI",
                        "https://antigravity.google/docs/cli",
                    ),
                };
                ui.label(format!("Mali runs tasks through {client} on this computer. The client manages your sign-in and plan limits."));
                ui.hyperlink_to(format!("Install {client}"), url);
                #[cfg(target_os = "macos")]
                if ui.button(format!("Sign in with {client}")).clicked() {
                    self.message = match crate::native_agent::sign_in(backend) {
                        Ok(()) => {
                            "Finish signing in in Terminal, then save this connection.".into()
                        }
                        Err(error) => error,
                    };
                }
                #[cfg(not(target_os = "macos"))]
                {
                    let command = match backend {
                        Backend::Claude => "claude auth login",
                        Backend::Grok => "grok login",
                        _ => "agy acp --login",
                    };
                    ui.label("Sign in from a terminal, then save this connection.");
                    ui.code(command);
                }
            }
            Backend::Local => {
                ui.label(
                    "Start Ollama and choose a downloaded model using Model below the message box.",
                );
                ui.hyperlink_to("Download Ollama", "https://ollama.com/download");
            }
            Backend::OllamaAccount => {
                ui.label("Sign in to the Ollama desktop app on this device. Cloud requests use your Ollama account and its plan limits.");
                #[cfg(target_os = "macos")]
                if ui.button("Open Ollama to sign in").clicked() {
                    match std::process::Command::new("/usr/bin/open")
                        .args(["-a", "Ollama"])
                        .status()
                    {
                        Ok(s) if s.success() => {}
                        _ => self.message = "Install Ollama, then open it and sign in.".into(),
                    }
                }
                ui.hyperlink_to("Ollama account setup", "https://docs.ollama.com/cloud");
            }
            Backend::OllamaKey | Backend::Xai => {
                if backend == Backend::Xai {
                    ui.label("xAI bills API usage separately from Grok chat subscriptions.");
                }
                let (label, url) = if backend == Backend::Xai {
                    ("Get an xAI API key", "https://console.x.ai/")
                } else {
                    ("Get an Ollama API key", "https://ollama.com/settings/keys")
                };
                ui.hyperlink_to(label, url);
                #[cfg(target_os = "macos")]
                {
                    let label = ui.label("API key");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.key)
                            .password(true)
                            .hint_text("Paste a key, or leave blank to keep yours")
                            .desired_width(f32::INFINITY),
                    )
                    .labelled_by(label.id);
                    ui.horizontal_wrapped(|ui| {
                        ui.weak("Saved in macOS Keychain.");
                        if ui.small_button("Authorize saved credential").clicked() {
                            self.message = match keys::mac::authorize(backend.key_name().unwrap()) {
                                Ok(Some(_)) => "Saved credential authorized.".into(),
                                Ok(None) => "No saved key. Paste your API key above.".into(),
                                Err(error) => error,
                            };
                        }
                        if ui.small_button("Remove saved key").clicked() {
                            self.key.clear();
                            self.message = match keys::mac::remove(backend.key_name().unwrap()) {
                                Ok(()) => "Saved key removed.".into(),
                                Err(e) => e,
                            };
                        }
                    });
                    ui.weak("When authorizing, choose Always Allow to trust this copy of Mali. Allow grants one read.");
                }
                #[cfg(not(target_os = "macos"))]
                ui.label(format!(
                    "Set {} before starting Mali.",
                    backend.key_name().unwrap()
                ));
            }
        }
        if matches!(
            backend,
            Backend::OllamaAccount | Backend::OllamaKey | Backend::Xai
        ) {
            let label = ui.label("Default model");
            ui.add(egui::TextEdit::singleline(&mut self.draft.model).desired_width(f32::INFINITY))
                .labelled_by(label.id);
        }
        if backend != Backend::Local {
            ui.weak("New tasks send the teammate’s instructions, recent chat, and tool results to the selected provider.");
        }
        if !self.message.is_empty() {
            ui.label(&self.message);
        }
        if hub.connection() != self.saved && ui.button("Use active connection").clicked() {
            self.discard(hub);
        }
        if (self.changed() || self.chat.pending() || !self.message.is_empty())
            && ui.button("Discard changes").clicked()
        {
            self.discard(hub);
            return true;
        }
        if ui
            .add_enabled(
                backend != Backend::ChatGpt || !self.chat.pending(),
                egui::Button::new("Save connection"),
            )
            .clicked()
        {
            match self.save(hub) {
                Ok(()) => return true,
                Err(error) => self.message = error,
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
            return Ok(());
        }
        if hub.connection() != self.saved {
            return Err("The active connection changed elsewhere. Choose Use active connection to reload it before saving.".into());
        }
        let mut connection = self.draft.clone();
        connection.model = connection.model.trim().into();
        let backend = connection.backend;
        if backend == Backend::ChatGpt && !self.chat.ready(&connection) {
            return Err("Connect a ChatGPT account and choose an available model.".into());
        }
        if backend == Backend::ChatGpt {
            connection.account_name = self.chat.account_name(&connection).unwrap_or_default();
        }
        if backend.is_native() {
            crate::native_agent::program(backend)?;
        }
        hub.save_connection(connection.clone(), || {
            if let Some(_account) = backend.key_name() {
                #[cfg(target_os = "macos")]
                if !self.key.trim().is_empty() {
                    return keys::mac::store(_account, self.key.trim());
                }
                keys::get(backend)?;
            }
            Ok(())
        })?;
        self.saved = connection.clone();
        self.draft = connection;
        self.key.clear();
        self.message.clear();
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

    #[test]
    fn closing_changed_settings_persists_without_explicit_save() {
        let (directory, hub) = workspace();
        let mut settings = Settings::new(hub.connection());
        settings.draft = account_connection("chosen-model");
        settings.close(&hub);
        assert!(!settings.open);
        assert!(hub.connection() == settings.draft);
        let stored: Connection = serde_json::from_slice(
            &std::fs::read(directory.path().join("connection.json")).unwrap(),
        )
        .unwrap();
        assert!(stored == settings.draft);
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
    fn incomplete_connection_remains_visible_and_preserves_saved_provider() {
        let (_directory, hub) = workspace();
        let saved = hub.connection();
        let mut settings = Settings::new(saved.clone());
        settings.draft.backend = Backend::ChatGpt;
        settings.close(&hub);
        assert!(settings.open);
        assert!(settings.message.contains("not saved"));
        assert!(hub.connection() == saved);
        assert!(settings.draft.backend == Backend::ChatGpt);
    }

    #[test]
    fn close_cannot_commit_a_partially_entered_key() {
        let (_directory, hub) = workspace();
        let mut settings = Settings::new(hub.connection());
        settings.draft.backend = Backend::Xai;
        settings.key = "unfinished-secret".into();
        settings.close(&hub);
        assert!(settings.open);
        assert!(settings.message.contains("Key not saved"));
        assert!(hub.connection().backend == Backend::Local);
        assert_eq!(settings.key, "unfinished-secret");
    }

    #[test]
    fn stale_settings_cannot_replace_a_newer_connection() {
        let (_directory, hub) = workspace();
        let mut settings = Settings::new(hub.connection());
        settings.draft = account_connection("draft-model");
        let newer = account_connection("newer-model");
        hub.save_connection(newer.clone(), || Ok(())).unwrap();
        settings.close(&hub);
        assert!(settings.open);
        assert!(settings.message.contains("changed elsewhere"));
        assert!(hub.connection() == newer);
    }

    #[test]
    fn discard_clears_an_incomplete_key_and_allows_returning_to_chat() {
        let (_directory, hub) = workspace();
        let mut settings = Settings::new(hub.connection());
        settings.draft.backend = Backend::Xai;
        settings.key = "unfinished-secret".into();
        settings.close(&hub);
        assert!(settings.open);
        settings.discard(&hub);
        settings.close(&hub);
        assert!(!settings.open);
        assert!(settings.key.is_empty());
        assert!(settings.message.is_empty());
        assert!(!settings.changed());
        assert!(settings.draft == hub.connection());
    }
}
