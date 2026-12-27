//! Windows side: read the notification centre, pop toasts.

use crate::{ENGINE, engine, platform::show as desktop_show, ui_changed};
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use dupe_core::{Host, LocalNotif, Notif};
use std::{
    collections::{HashMap, HashSet},
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}},
    time::Duration,
};
use tauri::AppHandle;
use windows::{
    ApplicationModel::AppInfo,
    Data::Xml::Dom::XmlDocument,
    Foundation::{Size, TypedEventHandler},
    Storage::Streams::DataReader,
    UI::Notifications::{
        KnownNotificationBindings, Management::{UserNotificationListener, UserNotificationListenerAccessStatus},
        NotificationKinds, ToastActivatedEventArgs, ToastDismissalReason, ToastDismissedEventArgs,
        ToastNotification, ToastNotificationManager, UserNotification,
    },
    Win32::{
        System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegSetKeyValueW},
        UI::Shell::{SetCurrentProcessExplicitAppUserModelID, ShellExecuteW},
    },
    core::{HSTRING, IInspectable, Interface, PCWSTR, Result, h, w},
};

/// Unpackaged apps need an AUMID in the registry before Windows shows toasts.
const AUMID: &HSTRING = h!("lol.dupe.app");
const GROUP: &HSTRING = h!("dupe");

static ALLOWED: AtomicBool = AtomicBool::new(true);

pub fn allowed() -> bool {
    ALLOWED.load(Ordering::Relaxed)
}

pub fn ask() {
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            w!("ms-settings:privacy-notifications"),
            PCWSTR::null(),
            PCWSTR::null(),
            windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
        );
    }
}

fn register(icon: &Path) -> Result<()> {
    let set = |name: PCWSTR, value: &str| unsafe {
        let wide: Vec<u16> = value.encode_utf16().chain([0]).collect();
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Classes\\AppUserModelId\\lol.dupe.app"),
            name,
            REG_SZ.0,
            Some(wide.as_ptr().cast()),
            (wide.len() * 2) as u32,
        )
        .ok()
    };
    set(w!("DisplayName"), "dupe")?;
    set(w!("IconUri"), &icon.to_string_lossy())?;
    unsafe { SetCurrentProcessExplicitAppUserModelID(AUMID) }
}

fn hash(s: &str) -> String {
    let mut h = DefaultHasher::new();
    s.hash(&mut h);
    format!("{:016x}", h.finish())
}

fn xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            // Not legal in XML 1.0, and one is enough to lose the toast.
            c if c.is_control() && !matches!(c, '\n' | '\t') => {}
            c => out.push(c),
        }
    }
    out
}

pub struct Toasts {
    app: AppHandle,
    icons: PathBuf,
    /// Kept alive so their click and dismiss handlers keep working.
    up: Arc<Mutex<HashMap<String, ToastNotification>>>,
}

impl Toasts {
    pub fn new(app: AppHandle, dir: &Path) -> std::result::Result<Self, Box<dyn std::error::Error>> {
        let icons = dir.join("icons");
        std::fs::create_dir_all(&icons)?;
        let icon = dir.join("dupe.png");
        std::fs::write(&icon, include_bytes!("../icons/128x128@2x.png"))?;
        register(&icon)?;
        Ok(Self { app, icons, up: Arc::default() })
    }

    fn icon(&self, n: &Notif) -> Option<String> {
        let data = n.icon.as_deref()?;
        let file = self.icons.join(format!("{}.png", hash(data)));
        if !file.exists() {
            std::fs::write(&file, B64.decode(data).ok()?).ok()?;
        }
        Some(file.to_string_lossy().into_owned())
    }

    fn pop(&self, n: &Notif, code: Option<&str>) -> Result<()> {
        let image = self.icon(n).map_or_else(String::new, |f| {
            format!(r#"<image placement="appLogoOverride" src="{}"/>"#, xml(&f))
        });
        let action = code.map_or_else(String::new, |c| {
            format!(r#"<actions><action content="copy {c}" arguments="copy:{c}"/></actions>"#)
        });
        let doc = XmlDocument::new()?;
        doc.LoadXml(&HSTRING::from(format!(
            r#"<toast launch="open"><visual><binding template="ToastGeneric"><text>{}</text><text>{}</text>{image}<text placement="attribution">{}</text></binding></visual>{action}</toast>"#,
            xml(if n.title.is_empty() { &n.app } else { &n.title }),
            xml(&n.body),
            xml(&n.app),
        )))?;
        let toast = ToastNotification::CreateToastNotification(&doc)?;
        toast.SetTag(&HSTRING::from(hash(&n.id)))?;
        toast.SetGroup(GROUP)?;

        let app = self.app.clone();
        toast.Activated(&TypedEventHandler::<_, IInspectable>::new(move |_, args| {
            let args = args.ok()?.cast::<ToastActivatedEventArgs>()?.Arguments()?.to_string();
            match args.strip_prefix("copy:") {
                Some(code) => {
                    let _ = arboard::Clipboard::new().and_then(|mut c| c.set_text(code));
                }
                None => desktop_show(&app),
            }
            Ok(())
        }))?;
        let (id, up) = (n.id.clone(), Arc::downgrade(&self.up));
        toast.Dismissed(&TypedEventHandler::<_, ToastDismissedEventArgs>::new(move |_, args| {
            // Timing out just moves it to the notification centre.
            if args.ok()?.Reason()? == ToastDismissalReason::UserCanceled {
                if let Some(up) = up.upgrade() {
                    up.lock().unwrap().remove(&id);
                }
                engine().dismissed(&id);
            }
            Ok(())
        }))?;
        ToastNotificationManager::CreateToastNotifierWithId(AUMID)?.Show(&toast)?;
        self.up.lock().unwrap().insert(n.id.clone(), toast);
        Ok(())
    }
}

impl Host for Toasts {
    fn show(&self, n: &Notif, code: Option<&str>) {
        if let Err(e) = self.pop(n, code) {
            eprintln!("dupe: toast: {e}");
        }
    }

    fn hide(&self, id: &str) {
        self.up.lock().unwrap().remove(id);
        let _ = ToastNotificationManager::History()
            .and_then(|h| h.RemoveGroupedTagWithId(&HSTRING::from(hash(id)), GROUP, AUMID));
    }

    fn dismiss(&self, key: &str) {
        if let Ok(id) = key.parse() {
            let _ = UserNotificationListener::Current().and_then(|l| l.RemoveNotification(id));
        }
    }

    fn changed(&self) {
        ui_changed();
    }
}

/// Windows only raises change events for packaged apps, so look at the
/// notification centre a few times a second. It's an in-memory list.
pub fn listen() {
    std::thread::spawn(|| {
        let mut seen: Option<HashSet<u32>> = None;
        let mut logos = HashMap::new();
        loop {
            let ok = match poll(&mut seen, &mut logos) {
                Ok(ok) => ok,
                Err(e) => {
                    eprintln!("dupe: listener: {e}");
                    false
                }
            };
            if ALLOWED.swap(ok, Ordering::Relaxed) != ok {
                ui_changed();
            }
            std::thread::sleep(Duration::from_millis(if ok { 400 } else { 3000 }));
        }
    });
}

fn poll(seen: &mut Option<HashSet<u32>>, logos: &mut HashMap<String, Option<String>>) -> Result<bool> {
    let listener = UserNotificationListener::Current()?;
    let mut access = listener.GetAccessStatus()?;
    if access == UserNotificationListenerAccessStatus::Unspecified {
        access = listener.RequestAccessAsync()?.get()?;
    }
    if access != UserNotificationListenerAccessStatus::Allowed {
        *seen = None;
        return Ok(false);
    }
    let list = listener.GetNotificationsAsync(NotificationKinds::Toast)?.get()?;
    let mut now = HashSet::new();
    for n in list {
        let id = n.Id()?;
        now.insert(id);
        // Whatever was there before we started is old news.
        let fresh = seen.as_ref().is_some_and(|s| !s.contains(&id));
        if fresh && let Some(local) = read(id, &n, logos) {
            engine().posted(local);
        }
    }
    if let (Some(before), Some(engine)) = (&seen, ENGINE.get()) {
        for gone in before.difference(&now) {
            engine.removed(&gone.to_string());
        }
    }
    *seen = Some(now);
    Ok(true)
}

fn read(id: u32, n: &UserNotification, logos: &mut HashMap<String, Option<String>>) -> Option<LocalNotif> {
    // Some classic desktop apps have no app info at all.
    let info = n.AppInfo().ok();
    let pkg = info.as_ref().and_then(|i| i.AppUserModelId().ok()).map(|s| s.to_string());
    if pkg.as_deref() == Some("lol.dupe.app") {
        return None;
    }
    let app = info
        .as_ref()
        .and_then(|i| i.DisplayInfo().ok()?.DisplayName().ok())
        .map(|s| s.to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Windows".into());
    let pkg = pkg.unwrap_or_else(|| app.clone());

    let binding = n
        .Notification()
        .ok()?
        .Visual()
        .ok()?
        .GetBinding(&KnownNotificationBindings::ToastGeneric().ok()?)
        .ok()?;
    let mut lines = binding
        .GetTextElements()
        .ok()?
        .into_iter()
        .filter_map(|t| t.Text().ok())
        .map(|t| t.to_string())
        .filter(|t| !t.trim().is_empty());
    let title = lines.next().unwrap_or_default();
    let body = lines.collect::<Vec<_>>().join("\n");
    let icon = logos
        .entry(pkg.clone())
        .or_insert_with(|| info.as_ref().and_then(|i| logo(i).ok()))
        .clone();
    Some(LocalNotif { key: id.to_string(), pkg, app, title, body, icon })
}

fn logo(info: &AppInfo) -> Result<String> {
    let size = Size { Width: 48.0, Height: 48.0 };
    let stream = info.DisplayInfo()?.GetLogo(size)?.OpenReadAsync()?.get()?;
    let len = stream.Size()? as u32;
    let reader = DataReader::CreateDataReader(&stream)?;
    reader.LoadAsync(len)?.get()?;
    let mut bytes = vec![0; len as usize];
    reader.ReadBytes(&mut bytes)?;
    Ok(B64.encode(bytes))
}
