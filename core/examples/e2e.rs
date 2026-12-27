//! Two engines talking through a real relay. `RELAY=http://... cargo run --example e2e`

use dupe_core::{Engine, Host, LocalNotif, Notif, Os};
use std::{
    sync::mpsc::{Receiver, Sender, channel},
    time::{Duration, Instant},
};

struct Probe(Sender<String>);

impl Host for Probe {
    fn show(&self, n: &Notif, code: Option<&str>) {
        let _ = self.0.send(format!("show {}|{}|{}", n.title, n.body, code.unwrap_or("-")));
    }
    fn hide(&self, _: &str) {
        let _ = self.0.send("hide".into());
    }
    fn dismiss(&self, key: &str) {
        let _ = self.0.send(format!("dismiss {key}"));
    }
    fn changed(&self) {}
}

fn device(name: &str, os: Os) -> (Engine, Receiver<String>) {
    let (tx, rx) = channel();
    let file = std::env::temp_dir().join(format!("dupe-e2e-{}-{name}.json", std::process::id()));
    let relay = std::env::var("RELAY").expect("set RELAY");
    (Engine::start(&relay, file, name.into(), os, Probe(tx)), rx)
}

fn json(e: &Engine) -> serde_json::Value {
    serde_json::to_value(e.snapshot()).unwrap()
}

fn until(what: &str, f: impl Fn() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(t.elapsed() < Duration::from_secs(20), "timed out: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
    println!("ok   {what} ({} ms)", t.elapsed().as_millis());
}

fn expect(rx: &Receiver<String>, want: &str) {
    let t = Instant::now();
    let got = rx.recv_timeout(Duration::from_secs(20)).expect(want);
    assert_eq!(got, want);
    println!("ok   {want} ({} ms)", t.elapsed().as_millis());
}

fn local(key: &str, title: &str, body: &str) -> LocalNotif {
    LocalNotif {
        key: key.into(),
        pkg: "com.whatsapp".into(),
        app: "WhatsApp".into(),
        title: title.into(),
        body: body.into(),
        icon: None,
    }
}

fn main() {
    let (pc, pc_rx) = device("pc", Os::Windows);
    let (phone, phone_rx) = device("phone", Os::Android);
    let code = pc.pair_new();
    until("pc live", || json(&pc)["link"] == "live");
    assert!(phone.pair_join(&code));
    until("phone live", || json(&phone)["link"] == "live");
    until("they know each other", || {
        json(&pc)["peers"][0]["name"] == "phone" && json(&phone)["peers"][0]["name"] == "pc"
    });

    phone.posted(local("k1", "Bank", "Kode OTP 482913"));
    expect(&pc_rx, "show Bank|Kode OTP 482913|482913");
    phone.posted(local("k1", "Bank", "Kode OTP 482913")); // identical repost: silent
    pc.posted(local("w1", "Teams", "standup in 5"));
    expect(&phone_rx, "show Teams|standup in 5|-");

    let id = json(&pc)["feed"][0]["id"].as_str().unwrap().to_owned();
    pc.dismissed(&id);
    expect(&pc_rx, "hide");
    expect(&phone_rx, "dismiss k1");
    pc.removed("w1");
    expect(&phone_rx, "hide");

    phone.set_muted("com.whatsapp", true);
    phone.posted(local("k2", "muted", "nope"));
    phone.set_muted("com.whatsapp", false);
    for i in 0..10 {
        phone.posted(local(&format!("b{i}"), "burst", &i.to_string()));
    }
    for i in 0..10 {
        expect(&pc_rx, &format!("show burst|{i}|-"));
    }
    phone.unpair();
    until("goodbye", || json(&pc)["peers"].as_array().unwrap().is_empty());
    println!("all good");
}
