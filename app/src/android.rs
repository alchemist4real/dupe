//! JNI bridge to `Core.kt`. The engine starts from whichever comes first:
//! the activity, or the notification listener after a reboot.

use crate::{APP, ENGINE, Env, RELAY, engine, ui_changed};
use dupe_core::{Engine, Host, LocalNotif, Notif, Os};
use jni::{
    JNIEnv, JavaVM,
    objects::{GlobalRef, JClass, JObject, JString, JValue},
};
use std::sync::OnceLock;
use tauri::{App, AppHandle, Builder, Wry};

/// Threads made by Rust can't look up app classes, so hold on to ours.
static CORE: OnceLock<(JavaVM, GlobalRef)> = OnceLock::new();

pub fn plugins(b: Builder<Wry>) -> Builder<Wry> {
    b.plugin(tauri_plugin_barcode_scanner::init())
}

pub fn setup(_: &mut App) -> Result<(), Box<dyn std::error::Error>> {
    Ok(())
}

fn call<T>(f: impl FnOnce(&mut JNIEnv, &GlobalRef) -> jni::errors::Result<T>) -> Option<T> {
    let (vm, core) = CORE.get()?;
    let mut env = vm.attach_current_thread().ok()?;
    // Local refs would otherwise pile up on Rust's long-lived threads.
    let out = env.with_local_frame(16, |env| f(env, core));
    match out {
        Ok(v) => Some(v),
        Err(e) => {
            let _ = env.exception_describe();
            let _ = env.exception_clear();
            eprintln!("dupe: jni: {e}");
            None
        }
    }
}

fn call_with_string(method: &str, arg: &str) {
    call(|env, core| {
        let s = env.new_string(arg)?;
        env.call_static_method(core, method, "(Ljava/lang/String;)V", &[JValue::Object(&s)])?;
        Ok(())
    });
}

pub fn env(_: &AppHandle) -> Env {
    let bits = call(|env, core| env.call_static_method(core, "perms", "()I", &[])?.i()).unwrap_or(0);
    Env {
        mobile: true,
        listen: bits & 1 != 0,
        post: bits & 2 != 0,
        battery: bits & 4 != 0,
        autostart: true,
    }
}

pub fn ask(what: &str) {
    call_with_string("ask", what);
}

pub fn autostart(_: &AppHandle, _: bool) {}

struct Phone;

impl Host for Phone {
    fn show(&self, n: &Notif, code: Option<&str>) {
        call(|env, core| {
            let s = |v: &str| env.new_string(v).map(JObject::from);
            let args = [
                s(&n.id)?,
                s(&n.app)?,
                s(&n.title)?,
                s(&n.body)?,
                s(n.icon.as_deref().unwrap_or(""))?,
                s(code.unwrap_or(""))?,
            ];
            let args: Vec<_> = args.iter().map(JValue::Object).collect();
            let sig = "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)V";
            env.call_static_method(core, "show", sig, &args)?;
            Ok(())
        });
    }

    fn hide(&self, id: &str) {
        call_with_string("hide", id);
    }

    fn dismiss(&self, key: &str) {
        call_with_string("dismiss", key);
    }

    fn changed(&self) {
        if APP.get().is_some() {
            ui_changed();
        }
    }
}

fn text(env: &mut JNIEnv, s: &JString) -> String {
    if s.is_null() {
        return String::new();
    }
    env.get_string(s).map(Into::into).unwrap_or_default()
}

#[unsafe(no_mangle)]
extern "system" fn Java_lol_dupe_app_Core_start(mut env: JNIEnv, class: JClass, dir: JString, name: JString) {
    if ENGINE.get().is_some() {
        return;
    }
    let (Ok(vm), Ok(core)) = (env.get_java_vm(), env.new_global_ref(class)) else { return };
    let _ = CORE.set((vm, core));
    let file = std::path::Path::new(&text(&mut env, &dir)).join("dupe.json");
    let name = text(&mut env, &name);
    let _ = ENGINE.set(Engine::start(RELAY, file, name, Os::Android, Phone));
}

#[unsafe(no_mangle)]
extern "system" fn Java_lol_dupe_app_Core_posted(
    mut env: JNIEnv,
    _: JClass,
    key: JString,
    pkg: JString,
    app: JString,
    title: JString,
    body: JString,
    icon: JString,
) {
    let icon = text(&mut env, &icon);
    let n = LocalNotif {
        key: text(&mut env, &key),
        pkg: text(&mut env, &pkg),
        app: text(&mut env, &app),
        title: text(&mut env, &title),
        body: text(&mut env, &body),
        icon: (!icon.is_empty()).then_some(icon),
    };
    engine().posted(n);
}

#[unsafe(no_mangle)]
extern "system" fn Java_lol_dupe_app_Core_removed(mut env: JNIEnv, _: JClass, key: JString) {
    let key = text(&mut env, &key);
    engine().removed(&key);
}

#[unsafe(no_mangle)]
extern "system" fn Java_lol_dupe_app_Core_dismissed(mut env: JNIEnv, _: JClass, id: JString) {
    let id = text(&mut env, &id);
    engine().dismissed(&id);
}

#[unsafe(no_mangle)]
extern "system" fn Java_lol_dupe_app_Core_network(_: JNIEnv, _: JClass) {
    engine().network_changed();
}
