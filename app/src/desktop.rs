use crate::{ENGINE, Env, RELAY, engine};
use dupe_core::Engine;
use tauri::{
    App, AppHandle, Builder, Manager, WindowEvent, Wry,
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};

pub fn plugins(b: Builder<Wry>) -> Builder<Wry> {
    b.plugin(tauri_plugin_single_instance::init(|app, _, _| show(app)))
        .plugin(tauri_plugin_autostart::init(MacosLauncher::LaunchAgent, Some(vec!["--hidden"])))
        // Closing the window isn't quitting. The tray has a real quit.
        .on_window_event(|w, e| {
            if let WindowEvent::CloseRequested { api, .. } = e {
                api.prevent_close();
                let _ = w.hide();
            }
        })
}

pub fn show(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

fn name() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .map_or_else(|_| "my pc".into(), |n| n.to_lowercase())
}

pub fn setup(app: &mut App) -> Result<(), Box<dyn std::error::Error>> {
    let dir = app.path().app_local_data_dir()?;
    std::fs::create_dir_all(&dir)?;
    #[cfg(windows)]
    let (host, os) = (crate::win::Toasts::new(app.handle().clone(), &dir)?, dupe_core::Os::Windows);
    #[cfg(not(windows))]
    let (host, os) = (Quiet, dupe_core::Os::Other);
    let _ = ENGINE.set(Engine::start(RELAY, dir.join("state.json"), name(), os, host));
    #[cfg(windows)]
    crate::win::listen();

    let open = MenuItem::with_id(app, "open", "open dupe", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "quit", true, None::<&str>)?;
    TrayIconBuilder::new()
        .icon(app.default_window_icon().expect("bundled icon").clone())
        .tooltip("dupe")
        .menu(&Menu::with_items(app, &[&open, &quit])?)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, e| match e.id.as_ref() {
            "open" => show(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, e| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = e
            {
                show(tray.app_handle());
            }
        })
        .build(app)?;

    if !std::env::args().any(|a| a == "--hidden") {
        show(app.handle());
    }
    Ok(())
}

pub fn env(app: &AppHandle) -> Env {
    #[cfg(windows)]
    let listen = crate::win::allowed();
    #[cfg(not(windows))]
    let listen = true;
    let _ = engine();
    Env {
        mobile: false,
        listen,
        post: true,
        battery: true,
        autostart: app.autolaunch().is_enabled().unwrap_or(false),
    }
}

pub fn ask(_what: &str) {
    #[cfg(windows)]
    crate::win::ask();
}

pub fn autostart(app: &AppHandle, on: bool) {
    let a = app.autolaunch();
    let done = if on { a.enable() } else { a.disable() };
    if let Err(e) = done {
        eprintln!("dupe: autostart: {e}");
    }
}

/// Lets the app run on Linux and macOS for development, feed only.
#[cfg(not(windows))]
struct Quiet;

#[cfg(not(windows))]
impl dupe_core::Host for Quiet {
    fn show(&self, n: &dupe_core::Notif, _: Option<&str>) {
        println!("{}: {}", n.app, n.title);
    }
    fn hide(&self, _: &str) {}
    fn dismiss(&self, _: &str) {}
    fn changed(&self) {
        crate::ui_changed();
    }
}
