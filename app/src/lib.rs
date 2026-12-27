//! The window, the commands behind it, and the wiring to each platform.

#[cfg(target_os = "android")]
#[path = "android.rs"]
mod platform;
#[cfg(not(target_os = "android"))]
#[path = "desktop.rs"]
mod platform;
#[cfg(windows)]
mod win;

use dupe_core::{Engine, Snapshot};
use serde::Serialize;
use std::sync::OnceLock;
use tauri::{AppHandle, Emitter};

/// Where the relay lives. Set `DUPE_RELAY` at build time to use your own.
pub const RELAY: &str = match option_env!("DUPE_RELAY") {
    Some(url) => url,
    None => "https://dupe-relay.vercel.app",
};

/// Outlives the window: on Android the listener service runs without one.
static ENGINE: OnceLock<Engine> = OnceLock::new();
static APP: OnceLock<AppHandle> = OnceLock::new();

fn engine() -> &'static Engine {
    ENGINE.get().expect("engine is started before the window")
}

fn ui_changed() {
    if let Some(app) = APP.get() {
        let _ = app.emit("changed", ());
    }
}

#[derive(Serialize)]
struct Env {
    mobile: bool,
    /// Can read other apps' notifications.
    listen: bool,
    /// Can show its own.
    post: bool,
    /// Won't be put to sleep.
    battery: bool,
    autostart: bool,
}

#[derive(Serialize)]
struct Code {
    code: String,
    svg: String,
}

#[tauri::command]
fn snapshot() -> Snapshot {
    engine().snapshot()
}

#[tauri::command]
fn env(app: AppHandle) -> Env {
    platform::env(&app)
}

#[tauri::command]
fn ask(what: &str) {
    platform::ask(what);
}

#[tauri::command]
fn pair_new() -> Code {
    let code = engine().pair_new();
    Code { svg: qr(&code), code }
}

#[tauri::command]
fn pair_join(code: &str) -> bool {
    engine().pair_join(code)
}

#[tauri::command]
fn unpair() {
    engine().unpair();
}

#[tauri::command]
fn dismiss(id: &str) {
    engine().dismissed(id);
}

#[tauri::command]
fn clear() {
    engine().clear();
}

#[tauri::command]
fn mute(app: &str, muted: bool) {
    engine().set_muted(app, muted);
}

#[tauri::command]
fn pause(paused: bool) {
    engine().set_paused(paused);
}

#[tauri::command]
fn ping() {
    engine().ping();
}

#[tauri::command]
fn wake() {
    engine().poke();
}

#[tauri::command]
fn autostart(app: AppHandle, on: bool) {
    platform::autostart(&app, on);
}

/// The code as one SVG path. Dashes are fine in alphanumeric mode, so it
/// stays a small, chunky QR.
fn qr(text: &str) -> String {
    let Ok(code) = qrcode::QrCode::new(text) else { return String::new() };
    let w = code.width();
    let mut path = String::new();
    for (i, c) in code.to_colors().iter().enumerate() {
        if *c == qrcode::Color::Dark {
            path += &format!("M{} {}h1v1h-1z", i % w, i / w);
        }
    }
    format!(r#"<svg viewBox="0 0 {w} {w}" shape-rendering="crispEdges"><path d="{path}"/></svg>"#)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    platform::plugins(tauri::Builder::default())
        .invoke_handler(tauri::generate_handler![
            snapshot, env, ask, pair_new, pair_join, unpair, dismiss, clear, mute, pause, ping, wake,
            autostart,
        ])
        .setup(|app| {
            let _ = APP.set(app.handle().clone());
            platform::setup(app)
        })
        .run(tauri::generate_context!())
        .expect("couldn't start dupe");
}
