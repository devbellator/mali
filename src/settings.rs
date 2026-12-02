use crate::{
    keys,
    providers::{Backend, Connection},
    team::Hub,
};
use eframe::egui;

pub struct Settings {
    draft: Connection,
    key: String,
    message: String,
}

impl Settings {
    pub fn new(connection: Connection) -> Self {
        Self {
            draft: connection,
            key: String::new(),
            message: String::new(),
        }
    }

    pub fn show(&mut self, ctx: &egui::Context, hub: &Hub) -> bool {
        let mut open = true;
        let mut saved = false;
        egui::Window::new("Settings")
            .id(egui::Id::new("settings"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .vscroll(true)
            .max_height((ctx.content_rect().height() - 88.0).max(180.0))
            .default_width(430.0)
            .show(ctx, |ui| saved = self.contents(ui, hub));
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
            self.draft.model = backend.default_model().into();
            self.key.clear();
            self.message.clear();
        }
        match backend {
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
        if backend != Backend::Local {
            ui.label("Team model");
            ui.add(egui::TextEdit::singleline(&mut self.draft.model).desired_width(f32::INFINITY));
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
            ui.label(crate::mac::status());
            if ui.button("Menu bar voice controls…").clicked() {
                crate::mac::options();
            }
        }
        false
    }

    fn save(&self, hub: &Hub) -> Result<(), String> {
        let mut connection = self.draft.clone();
        connection.model = connection.model.trim().into();
        let backend = connection.backend;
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
