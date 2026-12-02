mod chatgpt;
use crate::{
    keys,
    providers::{Backend, Connection},
    team::Hub,
};
use eframe::egui;

pub struct Settings {
    draft: Connection,
    key: String,
    chat: chatgpt::ChatSettings,
    message: String,
}

impl Settings {
    pub fn new(connection: Connection) -> Self {
        Self {
            draft: connection,
            key: String::new(),
            chat: Default::default(),
            message: String::new(),
        }
    }

    pub fn show(&mut self, ctx: &egui::Context, hub: &Hub, raise: bool) -> bool {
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
        open && !saved
    }

    fn contents(&mut self, ui: &mut egui::Ui, hub: &Hub) -> bool {
        ui.label(egui::RichText::new("Model connection").strong());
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
            });
        let backend = self.draft.backend;
        if previous != backend {
            let saved = hub.connection();
            self.draft = if saved.backend == backend {
                saved
            } else {
                Connection {
                    backend,
                    model: backend.default_model().into(),
                    account: String::new(),
                }
            };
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
                ui.label(format!("Mali runs tasks through {client} on this computer. The client manages your sign-in, model, and plan limits."));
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
                ui.label("Start Ollama and choose a downloaded model in each teammate’s profile.");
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
                    ui.label("API key");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.key)
                            .password(true)
                            .hint_text("Paste a key, or leave blank to keep yours")
                            .desired_width(f32::INFINITY),
                    );
                    ui.horizontal(|ui| {
                        ui.weak("Saved in macOS Keychain.");
                        if ui.small_button("Remove saved key").clicked() {
                            self.key.clear();
                            self.message = match keys::mac::remove(backend.key_name().unwrap()) {
                                Ok(()) => "Saved key removed.".into(),
                                Err(e) => e,
                            };
                        }
                    });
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
            ui.label("Team model");
            ui.add(egui::TextEdit::singleline(&mut self.draft.model).desired_width(f32::INFINITY));
        }
        if backend != Backend::Local {
            ui.weak("New tasks send the teammate’s instructions, recent chat, and tool results to the selected provider.");
        }
        if !self.message.is_empty() {
            ui.label(&self.message);
        }
        if ui.button("Save connection").clicked() {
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

    fn save(&self, hub: &Hub) -> Result<(), String> {
        let mut connection = self.draft.clone();
        connection.model = connection.model.trim().into();
        let backend = connection.backend;
        if backend == Backend::ChatGpt && !self.chat.ready(&connection) {
            return Err("Connect a ChatGPT account and choose an available model.".into());
        }
        if backend.is_native() {
            crate::native_agent::program(backend)?;
        }
        hub.save_connection(connection, || {
            if let Some(_account) = backend.key_name() {
                #[cfg(target_os = "macos")]
                if !self.key.trim().is_empty() {
                    return keys::mac::store(_account, self.key.trim());
                }
                keys::get(backend)?;
            }
            Ok(())
        })
    }
}
