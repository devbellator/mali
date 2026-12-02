mod model_picker;
#[cfg(test)]
mod tests;

use crate::providers::{Backend, Connection};
use crate::team::{Agent, EntryKind, Hub};
use eframe::egui::{self, Color32, RichText};
use model_picker::ModelPicker;
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

const INK: Color32 = Color32::from_rgb(39, 38, 35);
const MUTED: Color32 = Color32::from_rgb(93, 90, 83);
const TEAL: Color32 = Color32::from_rgb(69, 82, 69);
const CANVAS: Color32 = Color32::from_rgb(250, 249, 246);

pub struct Desktop {
    hub: Hub,
    selected: Option<u64>,
    drafts: HashMap<u64, String>,
    creating: bool,
    focus_name: bool,
    focus_composer: bool,
    model_picker: Option<ModelPicker>,
    editing: Option<u64>,
    name: String,
    role: String,
    model: String,
    profile_connection: Connection,
    error: Option<String>,
    show_files: bool,
    preview: Option<(String, String)>,
    styled: bool,
    settings: Option<crate::settings::Settings>,
    chat_subscription: Option<crate::settings::ChatSubscription>,
    computer: Option<crate::computer_view::ComputerView>,
}

impl Desktop {
    pub fn new(hub: Hub) -> Self {
        let model = hub.default_model.clone();
        let profile_connection = hub.connection();
        Self {
            hub,
            selected: None,
            drafts: HashMap::new(),
            creating: false,
            focus_name: false,
            focus_composer: false,
            model_picker: None,
            editing: None,
            name: String::new(),
            role: String::new(),
            model,
            profile_connection,
            error: None,
            show_files: false,
            preview: None,
            styled: false,
            settings: None,
            chat_subscription: None,
            computer: None,
        }
    }

    fn new_agent(&mut self) {
        self.editing = None;
        self.name.clear();
        self.role.clear();
        self.model = self.hub.default_model.clone();
        self.profile_connection = self.hub.connection();
        self.error = None;
        self.creating = true;
        self.focus_name = true;
        self.model_picker = None;
    }

    fn style(&mut self, ctx: &egui::Context) {
        let mut style = (*ctx.style()).clone();
        style.visuals = egui::Visuals::light();
        style.visuals.override_text_color = Some(INK);
        style.visuals.weak_text_color = Some(MUTED);
        style.visuals.hyperlink_color = Color32::from_rgb(28, 94, 139);
        style.visuals.panel_fill = CANVAS;
        style.visuals.window_fill = Color32::WHITE;
        style.visuals.extreme_bg_color = Color32::WHITE;
        style.visuals.selection.bg_fill = Color32::from_rgb(224, 229, 217);
        style.visuals.selection.stroke = egui::Stroke::new(2.0, TEAL);
        style.visuals.widgets.inactive.bg_stroke =
            egui::Stroke::new(1.0, Color32::from_rgb(133, 130, 122));
        style.visuals.widgets.active.bg_stroke = egui::Stroke::new(2.0, TEAL);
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
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Agents").strong().color(MUTED));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("New agent").clicked() {
                            self.new_agent();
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
                                            ui.label(RichText::new("Ready").small().color(MUTED));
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
                                    if !preview.is_empty() {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(preview).size(12.0).color(MUTED),
                                            )
                                            .truncate(),
                                        );
                                    }
                                })
                                .response;
                            let row = ui.interact(
                                response.rect,
                                ui.id().with(agent.id),
                                egui::Sense::click(),
                            );
                            row.widget_info(|| {
                                egui::WidgetInfo::selected(
                                    egui::WidgetType::SelectableLabel,
                                    true,
                                    selected,
                                    format!(
                                        "{}, {}",
                                        agent.name,
                                        if agent.busy { "Working" } else { "Ready" }
                                    ),
                                )
                            });
                            if row.has_focus() {
                                ui.painter().rect_stroke(
                                    response.rect,
                                    10.0,
                                    egui::Stroke::new(2.0, TEAL),
                                    egui::StrokeKind::Inside,
                                );
                            }
                            if row.clicked() {
                                self.selected = Some(agent.id);
                                self.preview = None;
                            }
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

    fn chat_connection(&mut self, ui: &mut egui::Ui, agent: &Agent, current: &Connection) -> bool {
        let provider = current.label();
        let mut manage = false;
        let picker = egui::ComboBox::from_id_salt(("chat_connection", agent.id))
            .width(ui.available_width())
            .truncate()
            .selected_text(&provider)
            .show_ui(ui, |ui| {
                let connections = self.hub.connections();
                for saved in &connections {
                    let active = current.same_provider(saved);
                    if ui.selectable_label(active, saved.label()).clicked() {
                        if !active {
                            match self.hub.set_agent_connection(agent.id, saved) {
                                Ok(()) => self.focus_composer = true,
                                Err(error) => self.error = Some(error),
                            }
                        }
                        ui.close();
                    }
                }
                ui.separator();
                for &backend in Backend::SUBSCRIPTIONS {
                    let registered = connections.iter().any(|saved| saved.backend == backend);
                    let label = if !registered {
                        format!("Connect {}…", backend.label())
                    } else if backend == Backend::ChatGpt {
                        "Choose ChatGPT account…".into()
                    } else {
                        continue;
                    };
                    if ui.button(label).clicked() {
                        self.chat_subscription =
                            Some(crate::settings::ChatSubscription::new(agent, backend));
                        ui.close();
                    }
                }
                manage = ui.button("Manage connections…").clicked();
                if manage {
                    ui.close();
                }
            })
            .response;
        ui.ctx().accesskit_node_builder(picker.id, |node| {
            node.set_label("Chat subscription or connection");
        });
        picker.on_hover_text(format!(
            "Choose a subscription or connection for this agent ({provider})"
        ));
        manage
    }

    fn conversation(&mut self, ctx: &egui::Context, agent: &Agent) -> bool {
        let mut open_settings = false;
        let connection = self.hub.agent_connection(agent);
        let model = agent.model_for(&connection);
        let label = if model.is_empty() {
            "Provider default"
        } else {
            model
        };
        egui::TopBottomPanel::top("conversation_header")
            .exact_height(if agent.busy { 82.0 } else { 58.0 })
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
                            self.profile_connection = connection.clone();
                            self.error = None;
                            self.focus_name = true;
                            self.creating = true;
                            self.model_picker = None;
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
                if agent.busy {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(14.0));
                        ui.label(RichText::new("Working").color(TEAL).size(12.0));
                    });
                }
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
                        .id_salt(("message", agent.id))
                        .hint_text(format!("Message {}…", agent.name))
                        .desired_rows(2)
                        .interactive(!agent.busy),
                );
                ctx.accesskit_node_builder(response.id, |node| {
                    node.set_label(format!("Message {}", agent.name))
                });
                if std::mem::take(&mut self.focus_composer) {
                    response.request_focus();
                }
                let shortcut = response.has_focus()
                    && ctx.input(|input| {
                        input.modifiers.command && input.key_pressed(egui::Key::Enter)
                    });
                let can_send = !agent.busy && !draft.trim().is_empty();
                let mut send = false;
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), 32.0),
                    egui::Layout::right_to_left(egui::Align::Min),
                    |ui| {
                        send = ui
                            .add_enabled(
                                can_send,
                                egui::Button::new(RichText::new("Send").color(Color32::WHITE))
                                    .fill(TEAL),
                            )
                            .clicked();
                        ui.allocate_ui_with_layout(
                            egui::vec2(ui.available_width(), 32.0),
                            egui::Layout::left_to_right(egui::Align::Min),
                            |ui| {
                                let width = (ui.available_width() * 0.52).min(260.0);
                                ui.allocate_ui(egui::vec2(width, 32.0), |ui| {
                                    if agent.busy {
                                        ui.disable();
                                    }
                                    open_settings = self.chat_connection(ui, agent, &connection);
                                });
                                if ui
                                    .add_enabled(
                                        !agent.busy,
                                        egui::Button::new(format!("Model · {label}")).truncate(),
                                    )
                                    .on_hover_text("Choose this agent’s model")
                                    .clicked()
                                {
                                    self.model_picker = Some(ModelPicker::new(
                                        agent,
                                        connection.clone(),
                                        self.hub.port,
                                        ctx,
                                    ));
                                }
                            },
                        );
                    },
                );
                if (send || shortcut) && can_send {
                    match self.hub.send(agent.id, self.drafts[&agent.id].trim()) {
                        Ok(()) => {
                            self.drafts.remove(&agent.id);
                        }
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
                            if !agent.role.is_empty() {
                                ui.label(&agent.role);
                            }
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
        if let Some(picker) = &mut self.model_picker
            && !picker.show(ctx, &self.hub, agent)
        {
            self.model_picker = None;
            self.focus_composer = !agent.busy;
        }
        open_settings
    }

    fn show_settings(&mut self, ctx: &egui::Context, open: bool) {
        if open {
            self.settings
                .get_or_insert_with(|| crate::settings::Settings::new(self.hub.connection()));
        }
        if let Some(settings) = &mut self.settings {
            settings.show(ctx, &self.hub, open);
        }
        if let Some(setup) = &mut self.chat_subscription
            && !setup.show(ctx, &self.hub)
        {
            self.chat_subscription = None;
            self.focus_composer = true;
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        if self.creating {
            let mut created = false;
            let modal = egui::Modal::new(egui::Id::new("agent_profile")).show(ctx, |ui| {
                ui.set_width(if self.editing.is_some() { 400.0 } else { 320.0 });
                ui.heading(if self.editing.is_some() {
                    "Edit agent"
                } else {
                    "New agent"
                });
                let name_label = ui.label("Name");
                let name = ui
                    .add(egui::TextEdit::singleline(&mut self.name).desired_width(f32::INFINITY))
                    .labelled_by(name_label.id);
                if std::mem::take(&mut self.focus_name) {
                    name.request_focus();
                }
                let enter = self.editing.is_none()
                    && name.lost_focus()
                    && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let label = ui.label("Connection");
                let picker = egui::ComboBox::from_id_salt("agent_connection")
                    .width(ui.available_width())
                    .selected_text(self.profile_connection.label())
                    .show_ui(ui, |ui| {
                        for saved in self.hub.connections() {
                            if ui
                                .selectable_label(
                                    saved.same_provider(&self.profile_connection),
                                    saved.label(),
                                )
                                .clicked()
                            {
                                self.profile_connection = saved;
                            }
                        }
                    });
                picker.response.labelled_by(label.id);
                if self.editing.is_some() {
                    let label = ui.label("Instructions (optional)");
                    ui.add(
                        egui::TextEdit::multiline(&mut self.role)
                            .desired_rows(5)
                            .desired_width(f32::INFINITY),
                    )
                    .labelled_by(label.id);
                }
                if self.editing.is_some()
                    && self.profile_connection.backend == crate::providers::Backend::Local
                {
                    let label = ui.label("Local model");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.model).desired_width(f32::INFINITY),
                    )
                    .labelled_by(label.id);
                    ui.label(
                        RichText::new("Use a model installed in your local Ollama server.")
                            .small()
                            .color(MUTED),
                    );
                }
                let ready = !self.name.trim().is_empty() && !self.model.trim().is_empty();
                if let Some(error) = &self.error {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
                let submit = ui
                    .horizontal(|ui| {
                        let start = ui
                            .add_enabled(
                                ready,
                                egui::Button::new(if self.editing.is_some() {
                                    "Save changes"
                                } else {
                                    "Start chat"
                                }),
                            )
                            .clicked();
                        if ui.button("Cancel").clicked() {
                            ui.close();
                        }
                        start
                    })
                    .inner;
                if ready && (submit || enter) {
                    let result = if let Some(id) = self.editing {
                        self.hub
                            .update(
                                id,
                                &self.name,
                                &self.role,
                                &self.model,
                                &self.profile_connection,
                            )
                            .map(|()| id)
                    } else {
                        self.hub.add(
                            &self.name,
                            &self.role,
                            &self.model,
                            &self.profile_connection,
                        )
                    };
                    match result {
                        Ok(id) => {
                            self.selected = Some(id);
                            self.focus_composer = self.editing.is_none();
                            self.preview = None;
                            self.name.clear();
                            self.role.clear();
                            created = true;
                        }
                        Err(error) => self.error = Some(error),
                    }
                }
            });
            self.creating = !created && !modal.should_close();
            if !self.creating {
                self.error = None;
            }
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
        if !self.creating
            && let Some(error) = &self.error
        {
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
        let mut open_settings = self.roster(ctx, &agents);
        #[cfg(target_os = "macos")]
        {
            crate::mac::update(ctx, &self.hub, self.selected);
            open_settings |= crate::mac::take_settings_request();
        }
        open_settings |= self.settings.as_ref().is_some_and(|s| s.show_status(ctx));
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
            open_settings |= self.conversation(ctx, agent);
        } else {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(100.0);
                    ui.heading("Create your first agent");
                    if ui.button("New agent").clicked() {
                        self.new_agent();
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
        self.show_settings(ctx, open_settings);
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
