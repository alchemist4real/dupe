//! Owns the pairing, the feed and the two network loops. Platforms feed it
//! local notifications and implement [`Host`] to show remote ones.

use crate::{
    crypto::{Pair, hex, random},
    otp::find_code,
    relay::{Error, Incoming, Relay, Sealed},
    wire::{Event, Notif, Os},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    hash::{DefaultHasher, Hash, Hasher},
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{runtime::Runtime, sync::Notify, time::Instant};

const FEED_MAX: usize = 80;
const OUTBOX_MAX: usize = 200;
/// Plaintext per message. Leaves room for base64 under the relay's limit.
const BATCH_MAX: usize = 30_000;
const ICON_MAX: usize = 14_000;
const HEARTBEAT: Duration = Duration::from_secs(25);

pub trait Host: Send + Sync + 'static {
    /// Pop a notification that came from another device.
    fn show(&self, n: &Notif, code: Option<&str>);
    /// Take that popup away again, it was handled elsewhere.
    fn hide(&self, id: &str);
    /// Another device dismissed one of *our* notifications.
    fn dismiss(&self, key: &str);
    /// Something the UI shows has changed.
    fn changed(&self);
}

pub struct LocalNotif {
    pub key: String,
    /// Stable app identity: package name or AUMID.
    pub pkg: String,
    pub app: String,
    pub title: String,
    pub body: String,
    pub icon: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Link {
    #[default]
    Unpaired,
    Connecting,
    Live,
}

#[derive(Clone, Serialize, Deserialize)]
struct Peer {
    name: String,
    os: Os,
}

#[derive(Clone, Serialize, Deserialize)]
struct AppRule {
    name: String,
    #[serde(default)]
    muted: bool,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    device: String,
    code: Option<String>,
    cursor: i64,
    peers: BTreeMap<String, Peer>,
    apps: BTreeMap<String, AppRule>,
    feed: VecDeque<Notif>,
    paused: bool,
}

struct State {
    saved: Saved,
    pair: Option<Arc<Pair>>,
    link: Link,
    outbox: VecDeque<Event>,
    /// Native keys we've shared and that are still up, with a content hash.
    ours: HashMap<String, u64>,
}

#[derive(Serialize)]
pub struct FeedItem {
    #[serde(flatten)]
    notif: Notif,
    code: Option<String>,
    device: String,
}

#[derive(Serialize)]
pub struct AppItem {
    id: String,
    name: String,
    muted: bool,
}

/// Everything the UI needs, in one go.
#[derive(Serialize)]
pub struct Snapshot {
    link: Link,
    code: Option<String>,
    name: String,
    os: Os,
    paused: bool,
    peers: Vec<Peer>,
    apps: Vec<AppItem>,
    feed: Vec<FeedItem>,
}

struct Inner {
    name: String,
    os: Os,
    file: PathBuf,
    relay: Relay,
    host: Box<dyn Host>,
    state: Mutex<State>,
    /// Pairing changed or the network came back: reconnect right now.
    poke: Notify,
    outgoing: Notify,
}

#[derive(Clone)]
pub struct Engine(Arc<Inner>, Arc<Runtime>);

type Effect = Box<dyn FnOnce(&dyn Host)>;

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

fn clip(s: &str, max: usize) -> String {
    let s = s.trim();
    match s.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", s[..i].trim_end()),
        None => s.to_owned(),
    }
}

/// Packs as much of the outbox as fits into one message, so a burst that piles
/// up during one round trip goes out in the next.
fn batch(outbox: &VecDeque<Event>) -> (Vec<u8>, usize) {
    let mut out = vec![b'['];
    let mut count = 0;
    for e in outbox {
        let one = serde_json::to_vec(e).expect("events serialize");
        if count > 0 {
            if out.len() + one.len() > BATCH_MAX {
                break;
            }
            out.push(b',');
        }
        out.extend(one);
        count += 1;
    }
    out.push(b']');
    (out, count)
}

impl Engine {
    pub fn start(relay: &str, file: PathBuf, name: String, os: Os, host: impl Host) -> Self {
        let mut saved: Saved = std::fs::read(&file)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        if saved.device.len() != 16 {
            saved.device = hex(&random::<8>());
        }
        let pair = saved.code.as_deref().and_then(Pair::parse).map(Arc::new);
        let link = if pair.is_some() { Link::Connecting } else { Link::Unpaired };
        let inner = Arc::new(Inner {
            name: clip(&name, 40),
            os,
            file,
            relay: Relay::new(relay),
            host: Box::new(host),
            state: Mutex::new(State {
                saved,
                pair,
                link,
                outbox: VecDeque::new(),
                ours: HashMap::new(),
            }),
            poke: Notify::new(),
            outgoing: Notify::new(),
        });
        inner.save(&inner.lock());
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("runtime");
        rt.spawn(inner.clone().receive_loop());
        rt.spawn(inner.clone().send_loop());
        Self(inner, Arc::new(rt))
    }

    pub fn snapshot(&self) -> Snapshot {
        let s = self.0.lock();
        let feed = s.saved.feed.iter().map(|n| FeedItem {
            code: find_code(&format!("{} {}", n.title, n.body)),
            device: n
                .id
                .split_once(':')
                .and_then(|(d, _)| s.saved.peers.get(d))
                .map_or_else(String::new, |p| p.name.clone()),
            notif: n.clone(),
        });
        let mut apps: Vec<_> = s
            .saved
            .apps
            .iter()
            .map(|(id, a)| AppItem { id: id.clone(), name: a.name.clone(), muted: a.muted })
            .collect();
        apps.sort_by_key(|a| a.name.to_lowercase());
        Snapshot {
            link: s.link,
            code: s.pair.as_ref().map(|p| p.code()),
            name: self.0.name.clone(),
            os: self.0.os,
            paused: s.saved.paused,
            peers: s.saved.peers.values().cloned().collect(),
            apps,
            feed: feed.collect(),
        }
    }

    /// Start a new room and return its code. Keeps the current one if nobody
    /// has joined it yet.
    pub fn pair_new(&self) -> String {
        let s = self.0.lock();
        if let (Some(p), true) = (&s.pair, s.saved.peers.is_empty()) {
            return p.code();
        }
        drop(s);
        let pair = Pair::generate();
        let code = pair.code();
        self.0.set_pair(Some(pair));
        code
    }

    pub fn pair_join(&self, code: &str) -> bool {
        let Some(pair) = Pair::parse(code) else { return false };
        self.0.set_pair(Some(pair));
        true
    }

    pub fn unpair(&self) {
        let (pair, device) = {
            let s = self.0.lock();
            (s.pair.clone(), s.saved.device.clone())
        };
        self.0.set_pair(None);
        if let Some(pair) = pair {
            // Best effort goodbye. The key is already gone from this device.
            let inner = self.0.clone();
            self.1.spawn(async move {
                let body = pair.seal(&device, &serde_json::to_vec(&[Event::Bye]).unwrap());
                let _ = inner.relay.push(&pair, &device, &body).await;
            });
        }
    }

    pub fn set_paused(&self, paused: bool) {
        self.0.update(|s| s.saved.paused = paused);
    }

    pub fn set_muted(&self, app: &str, muted: bool) {
        self.0.update(|s| {
            if let Some(a) = s.saved.apps.get_mut(app) {
                a.muted = muted;
            }
        });
    }

    /// A notification appeared (or changed) on this device.
    pub fn posted(&self, n: LocalNotif) {
        let (title, body) = (clip(&n.title, 160), clip(&n.body, 1200));
        if title.is_empty() && body.is_empty() {
            return;
        }
        let mut h = DefaultHasher::new();
        (&title, &body).hash(&mut h);
        let hash = h.finish();

        let mut s = self.0.lock();
        let new_app = !s.saved.apps.contains_key(&n.pkg);
        let rule = s.saved.apps.entry(n.pkg).or_insert(AppRule { name: n.app.clone(), muted: false });
        let muted = rule.muted;
        if new_app {
            self.0.save(&s);
        }
        let blocked = muted || s.saved.paused || s.pair.is_none();
        // Apps love re-posting the same thing.
        if !blocked && s.ours.insert(n.key.clone(), hash) != Some(hash) {
            let id = format!("{}:{}", s.saved.device, n.key);
            let event = Event::Notif(Notif {
                id,
                app: n.app,
                title,
                body,
                icon: n.icon.filter(|i| i.len() <= ICON_MAX),
                at: now_ms(),
                os: self.0.os,
            });
            self.0.queue(&mut s, event);
        }
        drop(s);
        if new_app {
            self.0.host.changed();
        }
    }

    /// It was dismissed on this device.
    pub fn removed(&self, key: &str) {
        let mut s = self.0.lock();
        if s.ours.remove(key).is_some() {
            let id = format!("{}:{key}", s.saved.device);
            self.0.queue(&mut s, Event::Gone { id });
        }
    }

    /// The user dismissed a remote notification here, in the feed or its popup.
    pub fn dismissed(&self, id: &str) {
        let had = self.0.update(|s| {
            let before = s.saved.feed.len();
            s.saved.feed.retain(|n| n.id != id);
            let had = s.saved.feed.len() != before;
            if had {
                self.0.queue(s, Event::Gone { id: id.to_owned() });
            }
            had
        });
        if had {
            self.0.host.hide(id);
        }
    }

    pub fn clear(&self) {
        let ids: Vec<_> = self.0.lock().saved.feed.iter().map(|n| n.id.clone()).collect();
        for id in ids {
            self.dismissed(&id);
        }
    }

    pub fn ping(&self) {
        let mut s = self.0.lock();
        let id = format!("{}:ping", s.saved.device);
        let event = Event::Notif(Notif {
            id,
            app: "dupe".into(),
            title: "it works".into(),
            body: format!("{} says hi. your notifs live here now.", self.0.name),
            icon: None,
            at: now_ms(),
            os: self.0.os,
        });
        self.0.queue(&mut s, event);
    }

    /// Network is back or the app was opened: skip any backoff.
    pub fn poke(&self) {
        if self.0.lock().link != Link::Live {
            self.0.poke.notify_one();
        }
        self.0.outgoing.notify_one();
    }

    /// Same, but the old socket is known to be dead.
    pub fn network_changed(&self) {
        self.0.poke.notify_one();
        self.0.outgoing.notify_one();
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn save(&self, s: &State) {
        let write = || {
            let tmp = self.file.with_extension("tmp");
            if let Some(dir) = self.file.parent() {
                std::fs::create_dir_all(dir)?;
            }
            std::fs::write(&tmp, serde_json::to_vec(&s.saved)?)?;
            std::fs::rename(&tmp, &self.file)
        };
        if let Err(e) = write() {
            eprintln!("dupe: couldn't save state: {e}");
        }
    }

    fn update<T>(&self, f: impl FnOnce(&mut State) -> T) -> T {
        let mut s = self.lock();
        let out = f(&mut s);
        self.save(&s);
        drop(s);
        self.host.changed();
        out
    }

    fn queue(&self, s: &mut State, e: Event) {
        if s.pair.is_none() {
            return;
        }
        if s.outbox.len() >= OUTBOX_MAX {
            s.outbox.pop_front();
        }
        s.outbox.push_back(e);
        self.outgoing.notify_one();
    }

    fn set_pair(&self, pair: Option<Pair>) {
        let ids = self.update(|s| {
            s.link = if pair.is_some() { Link::Connecting } else { Link::Unpaired };
            s.saved.code = pair.as_ref().map(Pair::code);
            s.pair = pair.map(Arc::new);
            s.saved.cursor = -1;
            s.saved.peers.clear();
            s.outbox.clear();
            s.ours.clear();
            let hello = Event::Hello { name: self.name.clone(), os: self.os, reply: true };
            self.queue(s, hello);
            std::mem::take(&mut s.saved.feed)
        });
        for n in ids {
            self.host.hide(&n.id);
        }
        self.poke.notify_one();
    }

    fn is_current(&self, pair: &Arc<Pair>) -> bool {
        self.lock().pair.as_ref().is_some_and(|p| Arc::ptr_eq(p, pair))
    }

    fn set_link(&self, pair: &Arc<Pair>, link: Link) {
        let mut s = self.lock();
        let current = s.pair.as_ref().is_some_and(|p| Arc::ptr_eq(p, pair));
        if current && s.link != link {
            s.link = link;
            drop(s);
            self.host.changed();
        }
    }

    async fn send_loop(self: Arc<Self>) {
        let mut wait = Duration::from_secs(1);
        loop {
            let next = {
                let s = self.lock();
                match &s.pair {
                    // Joining sets the cursor first, so replies aren't skipped.
                    Some(p) if s.saved.cursor >= 0 && !s.outbox.is_empty() => {
                        let (plain, count) = batch(&s.outbox);
                        let device = s.saved.device.clone();
                        Some((p.clone(), p.seal(&device, &plain), device, count))
                    }
                    _ => None,
                }
            };
            let Some((pair, body, device, count)) = next else {
                self.outgoing.notified().await;
                continue;
            };
            let sent = self.relay.push(&pair, &device, &body).await;
            if let Err(Error::Retry(why)) = &sent {
                eprintln!("dupe: send failed, retrying: {why}");
                let _ = tokio::time::timeout(wait, self.outgoing.notified()).await;
                wait = (wait * 2).min(Duration::from_secs(60));
                continue;
            }
            if let Err(Error::Rejected(why)) = &sent {
                eprintln!("dupe: relay refused a message: {why}");
            }
            wait = Duration::from_secs(1);
            // set_pair() may have swapped the outbox while we were sending.
            let mut s = self.lock();
            if s.pair.as_ref().is_some_and(|p| Arc::ptr_eq(p, &pair)) {
                let count = count.min(s.outbox.len());
                s.outbox.drain(..count);
            }
        }
    }

    async fn receive_loop(self: Arc<Self>) {
        let mut wait = Duration::from_secs(1);
        loop {
            let Some(pair) = self.lock().pair.clone() else {
                self.poke.notified().await;
                continue;
            };
            let started = Instant::now();
            let ended = tokio::select! {
                e = self.session(&pair) => Some(e),
                _ = self.poke.notified() => None,
            };
            self.set_link(&pair, Link::Connecting);
            let Some(why) = ended else {
                wait = Duration::from_secs(1);
                continue;
            };
            eprintln!("dupe: disconnected: {why:?}");
            if started.elapsed() > Duration::from_secs(60) {
                wait = Duration::from_secs(1);
            }
            let _ = tokio::time::timeout(wait, self.poke.notified()).await;
            wait = (wait * 2).min(Duration::from_secs(60));
        }
    }

    /// One connection, from join to failure.
    async fn session(&self, pair: &Arc<Pair>) -> Error {
        match self.run(pair).await {
            Ok(never) => match never {},
            Err(e) => e,
        }
    }

    async fn run(&self, pair: &Arc<Pair>) -> Result<std::convert::Infallible, Error> {
        // Subscribe first, then catch up, so nothing falls in between.
        let mut socket = self.relay.listen(pair).await?;
        self.catch_up(pair).await?;
        self.set_link(pair, Link::Live);
        let mut beat = tokio::time::interval(HEARTBEAT);
        beat.reset();
        let (mut heard, mut beats) = (true, 0u32);
        loop {
            tokio::select! {
                got = socket.next() => {
                    heard = true;
                    if let Incoming::Message(m) = got? {
                        let cursor = self.lock().saved.cursor;
                        if m.seq == cursor + 1 {
                            self.take(pair, m);
                        } else if m.seq > cursor {
                            self.catch_up(pair).await?;
                        }
                    }
                }
                _ = beat.tick() => {
                    if !heard {
                        return Err(Error::Retry("no heartbeat".into()));
                    }
                    heard = false;
                    socket.heartbeat().await?;
                    beats += 1;
                    // Belt and braces for a broadcast that never arrived.
                    if beats.is_multiple_of(36) {
                        self.catch_up(pair).await?;
                    }
                }
            }
        }
    }

    async fn catch_up(&self, pair: &Arc<Pair>) -> Result<(), Error> {
        loop {
            let after = self.lock().saved.cursor;
            let page = self.relay.pull(pair, after).await?;
            if !self.is_current(pair) {
                return Ok(());
            }
            let done = page.messages.is_empty();
            for m in page.messages {
                self.take(pair, m);
            }
            if done {
                // Fresh join, or older messages have expired.
                let mut s = self.lock();
                if s.saved.cursor != page.last {
                    s.saved.cursor = page.last;
                    self.save(&s);
                }
                drop(s);
                self.outgoing.notify_one();
                return Ok(());
            }
        }
    }

    fn take(&self, pair: &Arc<Pair>, m: Sealed) {
        let mut s = self.lock();
        if !s.pair.as_ref().is_some_and(|p| Arc::ptr_eq(p, pair)) || m.seq <= s.saved.cursor {
            return;
        }
        s.saved.cursor = m.seq;
        let mine = m.from == s.saved.device;
        let events = pair
            .open(&m.from, &m.body)
            .filter(|_| !mine)
            .and_then(|b| serde_json::from_slice::<Vec<Event>>(&b).ok())
            .unwrap_or_default();
        // Side effects run after the lock is gone: hosts may call back in.
        let then: Vec<_> = events.into_iter().filter_map(|e| self.apply(&mut s, &m.from, e)).collect();
        self.save(&s);
        drop(s);
        if !mine {
            then.into_iter().for_each(|f| f(&*self.host));
            self.host.changed();
        }
    }

    /// Updates the state and says what the platform should do about it.
    fn apply(&self, s: &mut State, from: &str, event: Event) -> Option<Effect> {
        match event {
            Event::Hello { name, os, reply } => {
                s.saved.peers.insert(from.to_owned(), Peer { name: clip(&name, 40), os });
                if reply {
                    let hello = Event::Hello { name: self.name.clone(), os: self.os, reply: false };
                    self.queue(s, hello);
                }
                None
            }
            Event::Bye => {
                s.saved.peers.remove(from);
                None
            }
            Event::Notif(n) => {
                // A device can only speak for itself.
                let theirs = n.id.strip_prefix(from).is_some_and(|k| k.starts_with(':'));
                if !theirs || s.saved.paused || s.saved.feed.contains(&n) {
                    return None;
                }
                s.saved.feed.retain(|o| o.id != n.id);
                s.saved.feed.push_front(n.clone());
                s.saved.feed.truncate(FEED_MAX);
                Some(Box::new(move |h| {
                    let code = find_code(&format!("{} {}", n.title, n.body));
                    h.show(&n, code.as_deref());
                }))
            }
            Event::Gone { id } => {
                let ours = id.strip_prefix(&s.saved.device).and_then(|k| k.strip_prefix(':'));
                if let Some(key) = ours.map(str::to_owned) {
                    s.ours.remove(&key)?;
                    return Some(Box::new(move |h| h.dismiss(&key)));
                }
                s.saved.feed.retain(|n| n.id != id);
                Some(Box::new(move |h| h.hide(&id)))
            }
        }
    }
}
