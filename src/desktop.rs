use crate::team::{Agent, EntryKind, Hub};
use eframe::egui::{self, Color32, RichText};
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

const INK: Color32 = Color32::from_rgb(39, 38, 35);
const MUTED: Color32 = Color32::from_rgb(121, 117, 109);
const TEAL: Color32 = Color32::from_rgb(69, 82, 69);
const CANVAS: Color32 = Color32::from_rgb(250, 249, 246);

pub struct Desktop {
    hub: Hub,
    selected: Option<u64>,
    drafts: HashMap<u64, String>,
    creating: bool,
    editing: Option<u64>,
    name: String,
    role: String,
    model: String,
    error: Option<String>,
    show_files: bool,
    preview: Option<(String, String)>,
    styled: bool,
    settings: Option<crate::settings::Settings>,
    computer: Option<crate::computer_view::ComputerView>,
}

impl Desktop {
    pub fn new(hub: Hub) -> Self {
        let model = hub.default_model.clone();
        Self {
            hub,
            selected: None,
            drafts: HashMap::new(),
            creating: false,
            editing: None,
            name: String::new(),
            role: String::new(),
            model,
            error: None,
            show_files: false,
            preview: None,
            styled: false,
            settings: None,
            computer: None,
        }
    }

    fn style(&mut self, ctx: &egui::Context) {
        let mut style = (*ctx.style()).clone();
        style.visuals = egui::Visuals::light();
        style.visuals.override_text_color = Some(INK);
        style.visuals.panel_fill = CANVAS;
        style.visuals.window_fill = Color32::WHITE;
        style.visuals.extreme_bg_color = Color32::WHITE;
        style.visuals.selection.bg_fill = Color32::from_rgb(224, 229, 217);
        style.visuals.selection.stroke = egui::Stroke::new(1.0, TEAL);
        style.visuals.widgets.active.bg_fill = Color32::from_rgb(224, 229, 217);
        style.visuals.widgets.hovered.bg_fill = Color32::from_rgb(238, 236, 229);
        style.spacing.item_spacing = egui::vec2(10.0, 10.0);
        style.spacing.button_padding = egui::vec2(12.0, 8.0);
        style
            .text_styles
            .insert(egui::TextStyle::Body, egui::FontId::proportional(15.0));
        style
            .text_styles
            .insert(egui::TextStyle::Button, egui::FontId::proportional(14.0));
        style
            .text_styles
            .insert(egui::TextStyle::Heading, egui::FontId::proportional(24.0));
        ctx.set_style(style);
        self.styled = true;
    }

    fn roster(&mut self, ctx: &egui::Context, agents: &[Agent]) -> bool {
        let mut open_settings = false;
        egui::SidePanel::left("teammates")
            .default_width(250.0)
            .width_range(210.0..=320.0)
            .frame(
                egui::Frame::new()
                    .fill(Color32::from_rgb(242, 240, 234))
                    .inner_margin(16),
            )
            .show(ctx, |ui| {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Mali").size(23.0).strong());
                    ui.small(env!("CARGO_PKG_VERSION"));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        open_settings = ui.button("Settings").clicked();
                    });
                });
                ui.add(
                    egui::Label::new(
                        RichText::new(self.hub.connection().backend.label())
                            .size(11.0)
                            .color(MUTED),
                    )
                    .truncate(),
                );
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Agents").strong().color(MUTED));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("+ New").clicked() {
                            self.editing = None;
                            self.name.clear();
                            self.role.clear();
                            self.model = self.hub.default_model.clone();
                            self.creating = true;
                        }
                    });
                });
                ui.add_space(6.0);
                egui::ScrollArea::vertical()
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for agent in agents {
                            let selected = self.selected == Some(agent.id);
                            let response = egui::Frame::new()
                                .fill(if selected {
                                    Color32::from_rgb(226, 225, 215)
                                } else {
                                    Color32::TRANSPARENT
                                })
                                .corner_radius(10)
                                .inner_margin(12)
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(initial(&agent.name))
                                                .size(20.0)
                                                .color(TEAL)
                                                .strong(),
                                        );
                                        ui.add(
                                            egui::Label::new(RichText::new(&agent.name).strong())
                                                .truncate(),
                                        );
                                        if agent.busy {
                                            ui.add(egui::Spinner::new().size(12.0));
                                        } else {
                                            let (rect, response) = ui.allocate_exact_size(
                                                egui::vec2(8.0, 14.0),
                                                egui::Sense::hover(),
                                            );
                                            ui.painter().circle_filled(rect.center(), 3.0, TEAL);
                                            response.on_hover_text("Ready");
                                        }
                                    });
                                    let preview = if agent.busy {
                                        "Working on your task…".to_owned()
                                    } else {
                                        agent
                                            .entries
                                            .iter()
                                            .rev()
                                            .find(|entry| {
                                                !matches!(entry.kind, EntryKind::Activity)
                                            })
                                            .map(|entry| {
                                                entry
                                                    .text
                                                    .split_whitespace()
                                                    .take(18)
                                                    .collect::<Vec<_>>()
                                                    .join(" ")
                                            })
                                            .unwrap_or_else(|| agent.role.clone())
                                    };
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(preview).size(12.0).color(MUTED),
                                        )
                                        .truncate(),
                                    );
                                })
                                .response;
                            if ui
                                .interact(
                                    response.rect,
                                    ui.id().with(agent.id),
                                    egui::Sense::click(),
                                )
                                .clicked()
                            {
                                self.selected = Some(agent.id);
                                self.preview = None;
                            }
                        }
                        if agents.is_empty() {
                            ui.label(
                                RichText::new("Add your first agent to get started.").color(MUTED),
                            );
                        }
                    });
            });
        open_settings
    }

    fn files_panel(&mut self, ctx: &egui::Context, agent: &Agent) {
        if ctx.content_rect().width() < 940.0 {
            let mut open = true;
            egui::Window::new("Work files")
                .open(&mut open)
                .default_width(260.0)
                .default_height(320.0)
                .show(ctx, |ui| self.files_content(ui, agent));
            self.show_files = open;
            return;
        }
        egui::SidePanel::right("files")
            .default_width(235.0)
            .width_range(180.0..=350.0)
            .frame(egui::Frame::new().fill(Color32::WHITE).inner_margin(20))
            .show(ctx, |ui| self.files_content(ui, agent));
    }

    fn files_content(&mut self, ui: &mut egui::Ui, agent: &Agent) {
        ui.add_space(12.0);
        ui.label(RichText::new("Work files").size(18.0).strong());
        ui.label(
            RichText::new("Drop files here to share them.")
                .size(12.0)
                .color(MUTED),
        );
        if ui.button("Open folder").clicked()
            && let Err(error) = open_folder(&self.hub.folder(agent.id))
        {
            self.error = Some(error);
        }
        ui.separator();
        match self.hub.files(agent.id) {
            Ok(files) => {
                if files.is_empty() {
                    ui.label(
                        RichText::new("Files your teammate creates will appear here.").color(MUTED),
                    );
                }
                egui::ScrollArea::vertical().show(ui, |ui| {
                    for name in files {
                        if ui.add(egui::Button::new(&name).wrap()).clicked() {
                            match self.hub.read_file(agent.id, &name) {
                                Ok(text) => self.preview = Some((name, text)),
                                Err(error) => self.error = Some(error),
                            }
                        }
                    }
                });
            }
            Err(error) => {
                ui.colored_label(Color32::from_rgb(165, 49, 49), error);
            }
        }
    }

    fn conversation(&mut self, ctx: &egui::Context, agent: &Agent) {
        let connection = self.hub.connection();
        let model: &str = if connection.backend == crate::providers::Backend::Local {
            &agent.model
        } else if connection.backend.is_native() {
            connection.backend.label()
        } else {
            &connection.model
        };
        egui::TopBottomPanel::top("conversation_header")
            .exact_height(82.0)
            .frame(
                egui::Frame::new()
                    .fill(Color32::WHITE)
                    .inner_margin(egui::Margin::symmetric(24, 10)),
            )
            .show(ctx, |ui| {
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), 32.0),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        if ui.selectable_label(self.show_files, "Files").clicked() {
                            self.show_files = !self.show_files;
                        }
                        if ui
                            .selectable_label(self.computer.is_some(), "Computer")
                            .clicked()
                        {
                            self.computer = if self.computer.is_some() {
                                None
                            } else {
                                Some(crate::computer_view::ComputerView::new(
                                    agent.id,
                                    self.hub.computer(agent.id),
                                    ctx.clone(),
                                ))
                            };
                        }
                        if ui
                            .add_enabled(!agent.busy, egui::Button::new("Edit"))
                            .clicked()
                        {
                            self.editing = Some(agent.id);
                            self.name = agent.name.clone();
                            self.role = agent.role.clone();
                            self.model = agent.model.clone();
                            self.creating = true;
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.add(
                                egui::Label::new(RichText::new(&agent.name).size(19.0).strong())
                                    .truncate(),
                            )
                            .on_hover_text(&agent.name);
                        });
                    },
                );
                ui.horizontal(|ui| {
                    if agent.busy {
                        ui.add(egui::Spinner::new().size(14.0));
                        ui.label(RichText::new("Working").color(TEAL).size(12.0));
                    }
                    ui.add(
                        egui::Label::new(RichText::new(model).color(MUTED).size(11.0)).truncate(),
                    )
                    .on_hover_text(model);
                });
            });

        egui::TopBottomPanel::bottom("composer")
            .exact_height(134.0)
            .frame(
                egui::Frame::new()
                    .fill(CANVAS)
                    .inner_margin(egui::Margin::symmetric(20, 16)),
            )
            .show(ctx, |ui| {
                let draft = self.drafts.entry(agent.id).or_default();
                let response = ui.add_sized(
                    [ui.available_width(), 60.0],
                    egui::TextEdit::multiline(draft)
                        .hint_text(format!("Message {}…", agent.name))
                        .desired_rows(2)
                        .interactive(!agent.busy),
                );
                let shortcut = response.has_focus()
                    && ctx.input(|input| {
                        input.modifiers.command && input.key_pressed(egui::Key::Enter)
                    });
                let mut send = false;
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), 32.0),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        send = ui
                            .add_enabled(
                                !agent.busy && !draft.trim().is_empty(),
                                egui::Button::new(RichText::new("Send").color(Color32::WHITE))
                                    .fill(TEAL),
                            )
                            .clicked();
                        let hint = if cfg!(target_os = "macos") {
                            "⌘ Enter to send"
                        } else {
                            "Ctrl Enter to send"
                        };
                        ui.add(
                            egui::Label::new(RichText::new(hint).size(11.0).color(MUTED))
                                .truncate(),
                        );
                    },
                );
                if (send || shortcut) && !agent.busy && !draft.trim().is_empty() {
                    match self.hub.send(agent.id, draft.trim()) {
                        Ok(()) => draft.clear(),
                        Err(error) => self.error = Some(error),
                    }
                }
            });

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(CANVAS).inner_margin(24))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt(("thread", agent.id))
                    .stick_to_bottom(true)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if agent.entries.is_empty() {
                            ui.add_space(12.0);
                            ui.heading(format!("What can {} help with?", agent.name));
                            ui.label(&agent.role);
                        }
                        let mut index = 0;
                        while index < agent.entries.len() {
                            let entry = &agent.entries[index];
                            if matches!(entry.kind, EntryKind::Activity) {
                                let start = index;
                                while index < agent.entries.len()
                                    && matches!(agent.entries[index].kind, EntryKind::Activity)
                                {
                                    index += 1;
                                }
                                egui::CollapsingHeader::new(
                                    RichText::new(format!(
                                        "Agent activity · {} steps",
                                        index - start
                                    ))
                                    .size(12.0)
                                    .color(MUTED),
                                )
                                .id_salt((agent.id, start))
                                .show(ui, |ui| {
                                    for activity in &agent.entries[start..index] {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(&activity.text)
                                                    .size(12.0)
                                                    .color(MUTED),
                                            )
                                            .selectable(true)
                                            .wrap(),
                                        );
                                    }
                                });
                                ui.add_space(6.0);
                                continue;
                            }
                            let (label, fill, color) = match &entry.kind {
                                EntryKind::User => ("You", Color32::from_rgb(238, 237, 230), INK),
                                EntryKind::Reply => (agent.name.as_str(), Color32::WHITE, INK),
                                EntryKind::Activity => unreachable!(),
                                EntryKind::Error => (
                                    "Needs attention",
                                    Color32::from_rgb(253, 235, 232),
                                    Color32::from_rgb(155, 48, 41),
                                ),
                            };
                            egui::Frame::new()
                                .fill(fill)
                                .corner_radius(12)
                                .inner_margin(18)
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(label).strong().color(color).size(12.0),
                                        );
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if ui.small_button("Copy").clicked() {
                                                    ctx.copy_text(entry.text.clone());
                                                }
                                            },
                                        );
                                    });
                                    ui.add(
                                        egui::Label::new(RichText::new(&entry.text).color(color))
                                            .selectable(true)
                                            .wrap(),
                                    );
                                });
                            ui.add_space(10.0);
                            index += 1;
                        }
                    });
            });
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        if self.creating {
            let mut open = true;
            let mut created = false;
            egui::Window::new(if self.editing.is_some() {
                "Edit teammate"
            } else {
                "Create a teammate"
            })
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(430.0)
            .show(ctx, |ui| {
                ui.label("Name");
                ui.add(egui::TextEdit::singleline(&mut self.name).desired_width(f32::INFINITY));
                ui.label("Role and instructions");
                ui.add(
                    egui::TextEdit::multiline(&mut self.role)
                        .hint_text("What should this teammate help with? How should it work?")
                        .desired_rows(5)
                        .desired_width(f32::INFINITY),
                );
                if self.hub.connection().backend == crate::providers::Backend::Local {
                    ui.label("Local model");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.model).desired_width(f32::INFINITY),
                    );
                    ui.label(
                        RichText::new("Use a model installed in your local Ollama server.")
                            .small()
                            .color(MUTED),
                    );
                }
                if ui
                    .add_enabled(
                        !self.name.trim().is_empty()
                            && !self.role.trim().is_empty()
                            && !self.model.trim().is_empty(),
                        egui::Button::new(if self.editing.is_some() {
                            "Save changes"
                        } else {
                            "Create teammate"
                        }),
                    )
                    .clicked()
                {
                    let result = if let Some(id) = self.editing {
                        self.hub
                            .update(id, self.name.trim(), self.role.trim(), self.model.trim())
                            .map(|()| id)
                    } else {
                        self.hub
                            .add(self.name.trim(), self.role.trim(), self.model.trim())
                    };
                    match result {
                        Ok(id) => {
                            self.selected = Some(id);
                            self.name.clear();
                            self.role.clear();
                            created = true;
                        }
                        Err(error) => self.error = Some(error),
                    }
                }
            });
            self.creating = open && !created;
        }
        if let Some((name, text)) = &self.preview {
            let mut open = true;
            egui::Window::new(name)
                .open(&mut open)
                .default_size([640.0, 470.0])
                .show(ctx, |ui| {
                    if ui.button("Copy file").clicked() {
                        ctx.copy_text(text.clone());
                    }
                    egui::ScrollArea::both().show(ui, |ui| {
                        ui.add(egui::Label::new(RichText::new(text).monospace()).selectable(true));
                    });
                });
            if !open {
                self.preview = None;
            }
        }
        if let Some(error) = &self.error {
            let mut open = true;
            egui::Window::new("Something needs attention")
                .open(&mut open)
                .collapsible(false)
                .show(ctx, |ui| {
                    ui.label(error);
                });
            if !open {
                self.error = None;
            }
        }
    }
}

impl eframe::App for Desktop {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if !self.styled {
            self.style(ctx);
        }
        let agents = self.hub.snapshot();
        if !agents.iter().any(|agent| Some(agent.id) == self.selected) {
            self.selected = agents.first().map(|agent| agent.id);
        }
        let open_settings = self.roster(ctx, &agents);
        #[cfg(target_os = "macos")]
        let open_settings = {
            crate::mac::update(ctx, &self.hub, self.selected);
            crate::mac::take_settings_request() || open_settings
        };
        if let Some(agent) = agents.iter().find(|agent| Some(agent.id) == self.selected) {
            let dropped = ctx.input(|input| input.raw.dropped_files.clone());
            for file in dropped {
                if let Some(path) = file.path
                    && let Err(error) = self.hub.import_file(agent.id, &path)
                {
                    self.error = Some(error);
                }
            }
            if self.show_files {
                self.files_panel(ctx, agent);
            }
            self.conversation(ctx, agent);
        } else {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(100.0);
                    ui.heading("Create your first teammate");
                    ui.label("Choose a name and what you want it to help with.");
                    if ui.button("Create a teammate").clicked() {
                        self.creating = true;
                    }
                });
            });
        }
        self.dialogs(ctx);
        if let Some((id, title)) = self.hub.pending_permission() {
            egui::Window::new("Provider permission")
                .id(egui::Id::new(("permission", id)))
                .collapsible(false)
                .show(ctx, |ui| {
                    ui.label(title);
                    ui.horizontal(|ui| {
                        if ui.button("Deny").clicked() {
                            self.hub.answer_permission(id, false);
                        }
                        if ui.button("Allow once").clicked() {
                            self.hub.answer_permission(id, true);
                        }
                    });
                });
        }
        if let Some(view) = &self.computer
            && self.selected != Some(view.agent_id)
        {
            self.computer = self.selected.map(|id| {
                crate::computer_view::ComputerView::new(id, self.hub.computer(id), ctx.clone())
            });
        }
        if let Some(view) = &mut self.computer
            && let Some(agent) = agents.iter().find(|agent| agent.id == view.agent_id)
            && !view.show(ctx, &agent.name)
        {
            self.computer = None;
        }
        if open_settings {
            self.settings
                .get_or_insert_with(|| crate::settings::Settings::new(self.hub.connection()));
        }
        if let Some(settings) = &mut self.settings
            && !settings.show(ctx, &self.hub, open_settings)
        {
            self.settings = None;
        }
        ctx.request_repaint_after(Duration::from_millis(
            if agents.iter().any(|agent| agent.busy) {
                150
            } else {
                1000
            },
        ));
    }
}

fn initial(name: &str) -> String {
    name.chars().next().unwrap_or('A').to_uppercase().collect()
}

fn open_folder(path: &Path) -> Result<(), String> {
    let program = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(target_os = "windows") {
        "explorer"
    } else {
        "xdg-open"
    };
    std::process::Command::new(program)
        .arg(path)
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("Could not open the work folder: {error}"))
}
