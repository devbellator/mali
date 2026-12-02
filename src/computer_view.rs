use crate::computer::{Computer, HEIGHT, Input, WIDTH};
use eframe::egui::{self, Color32, RichText};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

enum Command {
    Refresh,
    Start,
    Stop,
    TakeControl,
    Release,
    Input(Input),
}

struct Update {
    refresh: bool,
    enabled: bool,
    control: bool,
    frame: Option<egui::ColorImage>,
    error: Option<String>,
}

pub struct ComputerView {
    pub agent_id: u64,
    computer: Computer,
    commands: Sender<Command>,
    updates: Receiver<Update>,
    texture: Option<egui::TextureHandle>,
    enabled: bool,
    control: bool,
    pending: Option<&'static str>,
    error: Option<String>,
    text: String,
    refreshed: Instant,
    refreshing: bool,
    capture_failed: bool,
}

impl ComputerView {
    pub fn new(agent_id: u64, computer: Computer, ctx: egui::Context) -> Self {
        let computer = computer.new_view();
        let worker_computer = computer.clone();
        let (commands, requests) = mpsc::channel();
        let (results, updates) = mpsc::channel();
        std::thread::spawn(move || {
            let computer = worker_computer;
            while let Ok(command) = requests.recv() {
                let refresh = matches!(command, Command::Refresh);
                let result = match command {
                    Command::Refresh => Ok(()),
                    Command::Start => computer.start(),
                    Command::Stop => computer.stop(),
                    Command::TakeControl => computer.take_control(),
                    Command::Release => {
                        computer.release();
                        Ok(())
                    }
                    Command::Input(input) => computer.user_input(input),
                };
                let enabled = computer.enabled();
                let control = computer.user_controls();
                let mut error = result.err();
                let frame = if enabled {
                    match read_frame(&computer) {
                        Ok(frame) => Some(frame),
                        Err(capture_error) => {
                            error.get_or_insert(capture_error);
                            None
                        }
                    }
                } else {
                    None
                };
                if results
                    .send(Update {
                        refresh,
                        enabled,
                        control,
                        frame,
                        error,
                    })
                    .is_err()
                {
                    break;
                }
                ctx.request_repaint();
            }
        });
        let mut view = Self {
            agent_id,
            computer,
            commands,
            updates,
            texture: None,
            enabled: false,
            control: false,
            pending: None,
            error: None,
            text: String::new(),
            refreshed: Instant::now(),
            refreshing: false,
            capture_failed: false,
        };
        view.send(Command::Refresh, "Connecting…");
        view
    }

    fn send(&mut self, command: Command, label: &'static str) {
        let refresh = matches!(command, Command::Refresh);
        match self.commands.send(command) {
            Ok(()) if refresh => self.refreshing = true,
            Ok(()) => self.pending = Some(label),
            Err(_) => self.error = Some("The computer connection closed. Reopen this view.".into()),
        }
    }

    pub fn show(&mut self, ctx: &egui::Context, name: &str) -> bool {
        while let Ok(update) = self.updates.try_recv() {
            self.enabled = update.enabled;
            self.control = update.control;
            if update.refresh {
                self.refreshing = false;
            } else {
                self.pending = None;
            }
            if !update.refresh || update.error.is_some() || self.capture_failed {
                self.error = update.error;
            }
            self.capture_failed = update.enabled && update.frame.is_none();
            self.refreshed = Instant::now();
            if let Some(frame) = update.frame {
                match &mut self.texture {
                    Some(texture) => texture.set(frame, egui::TextureOptions::LINEAR),
                    None => {
                        self.texture = Some(ctx.load_texture(
                            format!("computer-{}", self.agent_id),
                            frame,
                            egui::TextureOptions::LINEAR,
                        ));
                    }
                }
            } else {
                self.texture = None;
            }
        }
        let mut open = true;
        egui::Window::new(format!("{name}’s computer"))
            .id(egui::Id::new("agent_computer"))
            .open(&mut open)
            .default_size([900.0, 720.0])
            .default_pos(egui::pos2(
                ((ctx.content_rect().width() - 900.0) / 2.0).max(12.0),
                24.0,
            ))
            .max_height((ctx.content_rect().height() - 90.0).max(250.0))
            .min_width(420.0)
            .vscroll(true)
            .show(ctx, |ui| self.content(ui));
        if open
            && self.enabled
            && self.pending.is_none()
            && !self.refreshing
            && !self.capture_failed
            && self.refreshed.elapsed() >= Duration::from_millis(400)
        {
            self.send(Command::Refresh, "Refreshing…");
        }
        ctx.request_repaint_after(Duration::from_millis(100));
        open
    }

    fn content(&mut self, ui: &mut egui::Ui) {
        let available = self.pending.is_none();
        ui.horizontal_wrapped(|ui| {
            if self.enabled {
                if self.error.is_some()
                    && ui
                        .add_enabled(available, egui::Button::new("Restart computer"))
                        .clicked()
                {
                    self.send(Command::Start, "Restarting…");
                }
                if ui
                    .add_enabled(available, egui::Button::new("Stop computer"))
                    .clicked()
                {
                    self.send(Command::Stop, "Stopping…");
                }
                if self.control {
                    if ui
                        .add_enabled(available, egui::Button::new("Hand back to agent"))
                        .clicked()
                    {
                        self.send(Command::Release, "Handing back…");
                    }
                    ui.label("You have control");
                    for (label, app) in [("Open editor", "editor"), ("Open browser", "browser")] {
                        if ui
                            .add_enabled(available, egui::Button::new(label))
                            .clicked()
                        {
                            self.send(Command::Input(Input::Open(app.into())), "Opening app…");
                        }
                    }
                } else if ui
                    .add_enabled(available, egui::Button::new("Take control"))
                    .clicked()
                {
                    self.send(Command::TakeControl, "Taking control…");
                }
            } else if ui
                .add_enabled(available, egui::Button::new("Start computer"))
                .clicked()
            {
                self.send(Command::Start, "Starting computer…");
            }
            if let Some(label) = self.pending {
                ui.add(egui::Spinner::new().size(12.0));
                ui.label(RichText::new(label).small());
            }
        });
        if let Some(error) = &self.error {
            ui.colored_label(Color32::from_rgb(165, 49, 49), error);
        }
        ui.separator();
        if let Some(texture) = &self.texture {
            let controls_height = if self.control { 390.0 } else { 190.0 };
            let screen_height = (ui.ctx().content_rect().height() - controls_height).max(180.0);
            let width = ui
                .available_width()
                .min(WIDTH as f32)
                .min(screen_height * WIDTH as f32 / HEIGHT as f32);
            let size = egui::vec2(width, width * HEIGHT as f32 / WIDTH as f32);
            let response = ui.add(
                egui::Image::new(texture)
                    .fit_to_exact_size(size)
                    .sense(egui::Sense::click()),
            );
            if response.clicked()
                && self.control
                && available
                && let Some(position) = response.interact_pointer_pos()
            {
                let relative = position - response.rect.min;
                let x = (relative.x / response.rect.width() * WIDTH as f32)
                    .clamp(0.0, (WIDTH - 1) as f32) as u32;
                let y = (relative.y / response.rect.height() * HEIGHT as f32)
                    .clamp(0.0, (HEIGHT - 1) as f32) as u32;
                self.send(Command::Input(Input::Click { x, y }), "Clicking…");
            }
        } else {
            ui.add_space(24.0);
            if self.capture_failed {
                ui.label("The computer screen is unavailable. Restart the computer to reconnect.");
            } else {
                ui.label("Each agent has a Linux desktop with its own saved files.");
                ui.label("Start the computer to see its screen. The first start builds the desktop and can take several minutes.");
            }
            ui.add_space(24.0);
        }
        if self.enabled && !self.capture_failed {
            if self.control {
                ui.separator();
                ui.label("Click the screen to focus an app, then send text or a key.");
                ui.add_enabled_ui(available, |ui| {
                    ui.add(
                        egui::TextEdit::multiline(&mut self.text)
                            .hint_text("Text to type in the computer…")
                            .desired_rows(2)
                            .desired_width(f32::INFINITY),
                    );
                    if ui
                        .add_enabled(!self.text.is_empty(), egui::Button::new("Send text"))
                        .clicked()
                    {
                        self.send(Command::Input(Input::Text(self.text.clone())), "Typing…");
                    }
                    ui.horizontal_wrapped(|ui| {
                        for (label, key) in [
                            ("Enter", "Return"),
                            ("Tab", "Tab"),
                            ("Backspace", "BackSpace"),
                            ("Escape", "Escape"),
                            ("Left", "Left"),
                            ("Up", "Up"),
                            ("Down", "Down"),
                            ("Right", "Right"),
                            ("Delete", "Delete"),
                            ("Save", "ctrl+s"),
                            ("Select all", "ctrl+a"),
                            ("Copy", "ctrl+c"),
                            ("Paste", "ctrl+v"),
                            ("Undo", "ctrl+z"),
                            ("Address bar", "ctrl+l"),
                        ] {
                            if ui.small_button(label).clicked() {
                                self.send(Command::Input(Input::Key(key.into())), "Sending key…");
                            }
                        }
                    });
                });
                ui.label(RichText::new("Agent input pauses while you have control. Closing this view hands control back.").small());
            } else {
                ui.label(
                    RichText::new("Watching live · Take control to use the computer yourself.")
                        .small(),
                );
            }
        }
    }
}

impl Drop for ComputerView {
    fn drop(&mut self) {
        self.computer.close_view();
    }
}

fn read_frame(computer: &Computer) -> Result<egui::ColorImage, String> {
    let bytes = computer.screenshot()?;
    let image = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
        .map_err(|error| format!("Could not display the computer screen: {error}"))?
        .to_rgba8();
    Ok(egui::ColorImage::from_rgba_unmultiplied(
        [image.width() as usize, image.height() as usize],
        image.as_raw(),
    ))
}
