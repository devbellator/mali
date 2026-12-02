use super::chatgpt::ChatSettings;
use crate::{
    keys,
    providers::{Backend, Connection},
};
use eframe::egui;

pub(super) struct ConnectionForm {
    pub(super) draft: Connection,
    pub(super) key: String,
    pub(super) chat: ChatSettings,
    pub(super) message: String,
}

impl ConnectionForm {
    pub(super) fn new(draft: Connection) -> Self {
        Self {
            draft,
            key: String::new(),
            chat: ChatSettings::default(),
            message: String::new(),
        }
    }

    pub(super) fn fields(&mut self, ui: &mut egui::Ui) {
        let backend = self.draft.backend;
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
                        Ok(()) => "Finish signing in in Terminal, then return to Mali.".into(),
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
                    ui.label("Sign in from a terminal, then return to Mali.");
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
                        if ui.small_button("Remove saved key").clicked() {
                            self.key.clear();
                            self.message = match keys::mac::remove(backend.key_name().unwrap()) {
                                Ok(()) => "Saved key removed.".into(),
                                Err(e) => e,
                            };
                        }
                    });
                    let account = backend.key_name().unwrap();
                    if keys::mac::access_blocked(account)
                        || keys::mac::needs_authorization(&self.message)
                    {
                        if ui.button("Authorize saved credential").clicked() {
                            self.message = match keys::mac::authorize(account) {
                                Ok(Some(_)) => "Saved credential authorized.".into(),
                                Ok(None) => "No saved key. Paste your API key above.".into(),
                                Err(error) => error,
                            };
                        }
                        ui.weak("Choose Always Allow to trust this copy of Mali for future reads.");
                    }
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
    }

    pub(super) fn ready_to_save(&self) -> bool {
        self.draft.backend != Backend::ChatGpt || self.chat.ready(&self.draft)
    }

    pub(super) fn validated(&self) -> Result<Connection, String> {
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
        connection.validate()?;
        Ok(connection)
    }

    pub(super) fn prepare_credentials(&self) -> Result<(), String> {
        let backend = self.draft.backend;
        if let Some(_account) = backend.key_name() {
            #[cfg(target_os = "macos")]
            if !self.key.trim().is_empty() {
                return keys::mac::store(_account, self.key.trim());
            }
            keys::get(backend)?;
        }
        Ok(())
    }
}
