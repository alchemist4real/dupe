//! A fake PC for poking at a real phone. Lines on stdin become notifications.
//! `RELAY=https://... cargo run -p dupe-core --example peer`

use dupe_core::{Engine, Host, LocalNotif, Notif, Os};

struct Log;

impl Host for Log {
    fn show(&self, n: &Notif, code: Option<&str>) {
        let icon = n.icon.as_ref().map_or(0, String::len);
        println!("show {} | {} | {} | icon {icon} | code {code:?}", n.app, n.title, n.body);
    }
    fn hide(&self, id: &str) {
        println!("hide {id}");
    }
    fn dismiss(&self, key: &str) {
        println!("dismiss {key}");
    }
    fn changed(&self) {}
}

fn main() {
    let relay = std::env::var("RELAY").expect("set RELAY");
    let file = std::env::temp_dir().join("dupe-peer.json");
    let e = Engine::start(&relay, file, "fake-pc".into(), Os::Windows, Log);
    println!("{}", e.pair_new());
    for (i, line) in std::io::stdin().lines().map_while(Result::ok).enumerate() {
        match line.strip_prefix("gone ") {
            Some(key) => e.removed(key),
            None => e.posted(LocalNotif {
                key: i.to_string(),
                pkg: "peer".into(),
                app: "Slack".into(),
                title: line,
                body: "from the fake pc".into(),
                icon: None,
            }),
        }
    }
}
