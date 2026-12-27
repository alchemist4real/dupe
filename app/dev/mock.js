// Stands in for the Rust side in a plain browser. Never part of the app.
// node app/dev/preview.mjs, then open http://localhost:5199/
// ?as=phone|pc  &state=new|empty|feed  &tab=feed|apps|setup
const q = new URLSearchParams(location.search);
const phone = q.get("as") !== "pc";
const state = q.get("state") ?? "feed";
const min = 60000, now = Date.now();
const f = (id, app, title, body, m, code) => ({ id, app, title, body, at: now - m * min, os: "android", code });
const snap = {
  link: state === "new" ? "unpaired" : "live",
  code: "DUPE-3K7QX-9WZ2M-0ATGP-V5R8N-HE4C6J",
  name: "me", os: phone ? "android" : "windows", paused: false,
  peers: state === "new" ? [] : [phone ? { name: "kamar-pc", os: "windows" } : { name: "galaxy s25", os: "android" }],
  apps: ["Discord", "Gmail", "Instagram", "Shopee", "WhatsApp"].map((name) => ({ id: name, name, muted: name === "Shopee" })),
  feed: state !== "feed" ? [] : [
    f("1", "WhatsApp", "nadia: WHERE ARE YOU", "we're all outside already. raka is eating your fries btw", 0),
    f("2", "Gojek", "Your login code", "482913 is your verification code. don't share it with anyone.", 4, "482913"),
    f("3", "Instagram", "raka tagged you in a story", "", 12),
    f("4", "Calendar", "anatomy quiz", "tomorrow 08:00, room 3B", 55),
    f("5", "Spotify", "new drop from someone you follow", "it's 2 minutes long", 190),
  ],
};
let fire = () => {};
window.__push = (n) => { snap.feed.unshift({ ...f(String(Math.random()), "Discord", "new", "", 0), ...n }); fire(); };
const api = {
  snapshot: () => structuredClone(snap),
  env: () => ({ mobile: phone, listen: q.get("need") !== "listen", post: true, battery: true, autostart: true }),
  pair_new: async () => ({ code: snap.code, svg: await (await fetch("/dev/mock-qr.svg")).text().catch(() => "") }),
  pair_join: () => false,
  dismiss: ({ id }) => { snap.feed = snap.feed.filter((n) => n.id !== id); fire(); },
  clear: () => { snap.feed = []; fire(); },
  mute: ({ app, muted }) => { snap.apps.find((a) => a.id === app).muted = muted; fire(); },
  pause: ({ paused }) => { snap.paused = paused; fire(); },
};
window.__TAURI__ = {
  core: { invoke: async (cmd, args) => api[cmd]?.(args) },
  event: { listen: async (_, cb) => { fire = cb; } },
  window: { getCurrentWindow: () => ({ minimize() {}, close() {} }) },
};
