use crate::{
    providers::{Backend, Connection},
    team::{Agent, Hub},
};
use eframe::egui;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

type Catalog = Vec<(String, String)>;

pub(super) struct ModelPicker {
    agent_id: u64,
    connection: Connection,
    text: String,
    catalog: Catalog,
    loading: Option<Receiver<Result<Catalog, String>>>,
    catalog_error: Option<String>,
    error: Option<String>,
    focus: bool,
}

impl ModelPicker {
    pub fn new(agent: &Agent, connection: Connection, port: u16, ctx: &egui::Context) -> Self {
        let text = if connection.backend == Backend::ChatGpt {
            String::new()
        } else {
            agent.model_for(&connection).into()
        };
        let mut picker = Self {
            agent_id: agent.id,
            connection,
            text,
            catalog: Vec::new(),
            loading: None,
            catalog_error: None,
            error: None,
            focus: true,
        };
        picker.load(port, ctx);
        picker
    }

    fn load(&mut self, port: u16, ctx: &egui::Context) {
        let backend = self.connection.backend;
        if !matches!(backend, Backend::ChatGpt | Backend::Local) {
            return;
        }
        let account = self.connection.account.clone();
        let (tx, rx) = mpsc::channel();
        self.loading = Some(rx);
        self.catalog_error = None;
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = if backend == Backend::ChatGpt {
                crate::chatgpt::models(&account).map(|models| {
                    models
                        .into_iter()
                        .map(|m| (m.slug, m.display_name))
                        .collect()
                })
            } else {
                installed_models(port)
                    .map(|models| models.into_iter().map(|id| (id.clone(), id)).collect())
            };
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }

    pub fn show(&mut self, ctx: &egui::Context, hub: &Hub, agent: &Agent) -> bool {
        if self.agent_id != agent.id
            || agent.busy
            || !self.connection.same_provider(&hub.agent_connection(agent))
        {
            return false;
        }
        if let Some(rx) = &self.loading {
            let result = match rx.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Disconnected) => Some(Err("Model lookup stopped.".into())),
                Err(TryRecvError::Empty) => None,
            };
            if let Some(result) = result {
                self.loading = None;
                match result {
                    Ok(models) => self.catalog = models,
                    Err(error) => self.catalog_error = Some(error),
                }
            }
        }
        let chatgpt = self.connection.backend == Backend::ChatGpt;
        let mut choice = None;
        let modal = egui::Modal::new(egui::Id::new(("choose_model", agent.id))).show(ctx, |ui| {
            ui.set_width(340.0);
            ui.heading("Choose a model");
            ui.label(format!("{} · {}", agent.name, self.connection.label()));
            let entry = ui.add(
                egui::TextEdit::singleline(&mut self.text)
                    .hint_text(if chatgpt {
                        "Find a model"
                    } else {
                        "Model identifier"
                    })
                    .desired_width(f32::INFINITY),
            );
            ui.ctx().accesskit_node_builder(entry.id, |node| {
                node.set_label(if chatgpt {
                    "Find a model"
                } else {
                    "Model identifier"
                })
            });
            if std::mem::take(&mut self.focus) {
                entry.request_focus();
            }
            let enter = entry.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if self.loading.is_some() {
                ui.weak("Loading available models…");
            } else if let Some(error) = &self.catalog_error {
                ui.label(error);
                if ui.small_button("Retry").clicked() {
                    self.load(hub.port, ctx);
                }
            } else if chatgpt && self.catalog.is_empty() {
                ui.label("Your account returned no models.");
            }
            let filter = self.text.trim().to_lowercase();
            egui::ScrollArea::vertical()
                .max_height(160.0)
                .show(ui, |ui| {
                    for (id, name) in &self.catalog {
                        if chatgpt
                            && !(name.to_lowercase().contains(&filter)
                                || id.to_lowercase().contains(&filter))
                        {
                            continue;
                        }
                        if ui
                            .selectable_label(agent.model_for(&self.connection) == id, name)
                            .on_hover_text(id)
                            .clicked()
                            || (chatgpt && enter && id.eq_ignore_ascii_case(&filter))
                        {
                            choice = Some(Some(id.clone()));
                        }
                    }
                });
            if let Some(error) = &self.error {
                ui.label(error);
            }
            ui.horizontal(|ui| {
                if !chatgpt
                    && !self.text.trim().is_empty()
                    && (ui.button("Apply").clicked() || enter)
                {
                    choice = Some(Some(self.text.trim().to_owned()));
                }
                let default = if self.connection.backend.is_native() {
                    "Provider default"
                } else {
                    "Use default"
                };
                if ui.button(default).clicked() {
                    choice = Some(None);
                }
                if ui.button("Cancel").clicked() {
                    ui.close();
                }
            });
        });
        if let Some(model) = choice {
            match hub.set_model(agent.id, &self.connection, model.as_deref()) {
                Ok(()) => return false,
                Err(error) => self.error = Some(error),
            }
        }
        !modal.should_close()
    }
}

fn installed_models(port: u16) -> Result<Vec<String>, String> {
    #[derive(serde::Deserialize)]
    struct Installed {
        name: String,
    }
    #[derive(serde::Deserialize)]
    struct Tags {
        models: Vec<Installed>,
    }
    let client = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .proxy(None)
            .max_redirects(0)
            .timeout_global(Some(Duration::from_secs(3)))
            .build(),
    );
    let tags: Tags = client
        .get(format!("http://127.0.0.1:{port}/api/tags"))
        .call()
        .map_err(|_| "Start Ollama to list installed models, or enter a model identifier.")?
        .body_mut()
        .with_config()
        .limit(2 * 1024 * 1024)
        .read_json()
        .map_err(|_| "Ollama returned an unreadable model list.")?;
    Ok(tags.models.into_iter().map(|m| m.name).collect())
}
