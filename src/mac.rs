use crate::team::Hub;
use eframe::egui;
use std::ffi::{CStr, CString, c_char};
use std::sync::{
    OnceLock,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

unsafe extern "C" {
    fn qs_install(command: extern "C" fn(*const c_char), quit: extern "C" fn());
    fn qs_hide();
    fn qs_reply(text: *const c_char, success: bool);
    fn qs_voice_status() -> *const c_char;
    fn qs_voice_options();
    fn qs_other_reply(text: *const c_char);
    fn qs_speech_scope() -> isize;
    fn qs_set_speech_scope(scope: isize);
}

struct App {
    ctx: egui::Context,
    hub: Hub,
    selected: AtomicU64,
    quitting: AtomicBool,
}

static APP: OnceLock<App> = OnceLock::new();

pub fn update(ctx: &egui::Context, hub: &Hub, selected: Option<u64>) {
    if APP.get().is_none() {
        let _ = APP.set(App {
            ctx: ctx.clone(),
            hub: hub.clone(),
            selected: AtomicU64::new(selected.unwrap_or_default()),
            quitting: AtomicBool::new(false),
        });
        unsafe { qs_install(command, quit) };
    }
    let app = APP.get().unwrap();
    app.selected
        .store(selected.unwrap_or_default(), Ordering::Release);
    if ctx.input(|i| i.viewport().close_requested()) && !app.quitting.load(Ordering::Acquire) {
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        unsafe { qs_hide() };
    }
}

extern "C" fn quit() {
    if let Some(app) = APP.get() {
        app.quitting.store(true, Ordering::Release);
        app.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        app.ctx.request_repaint();
    }
}

extern "C" fn command(ptr: *const c_char) {
    let Some(app) = APP.get() else { return };
    let task = unsafe { CStr::from_ptr(ptr) }
        .to_string_lossy()
        .into_owned();
    let result = app
        .hub
        .send_then(app.selected.load(Ordering::Acquire), &task, respond);
    if let Err(message) = result {
        respond(Err(message));
    }
    app.ctx.request_repaint();
}

fn respond(result: Result<String, String>) {
    let success = result.is_ok();
    let text = result.unwrap_or_else(|error| error).replace('\0', " ");
    let text = CString::new(text).unwrap();
    unsafe { qs_reply(text.as_ptr(), success) };
    if let Some(app) = APP.get() {
        app.ctx.request_repaint();
    }
}

pub fn status() -> String {
    unsafe {
        CStr::from_ptr(qs_voice_status())
            .to_string_lossy()
            .into_owned()
    }
}
pub fn options() {
    unsafe { qs_voice_options() }
}

pub fn other_reply(text: &str) {
    if APP.get().is_some() {
        let text = CString::new(text.replace('\0', " ")).unwrap();
        unsafe { qs_other_reply(text.as_ptr()) };
    }
}

pub fn speech_scope() -> isize {
    unsafe { qs_speech_scope() }
}

pub fn set_speech_scope(scope: isize) {
    unsafe { qs_set_speech_scope(scope) }
}
