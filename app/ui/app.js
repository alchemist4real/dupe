const T = window.__TAURI__;
const { invoke } = T.core;
const $ = (s, el = document) => el.querySelector(s);
const root = document.documentElement;

/** Tiny DOM builder. Text always goes in as text, never as markup. */
function h(tag, props = {}, ...kids) {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(props)) {
    if (k.startsWith("on")) el.addEventListener(k.slice(2), v);
    else if (k in el && typeof v !== "string") el[k] = v;
    else if (v !== undefined) el.setAttribute(k, v);
  }
  el.append(...kids.flat().filter((k) => k != null && k !== false));
  return el;
}

function icon(d) {
  const t = document.createElement("template");
  t.innerHTML = `<svg viewBox="0 0 12 12" aria-hidden="true"><path d="${d}"/></svg>`;
  return t.content.firstChild;
}

let s; // latest snapshot from Rust
let env; // { mobile, listen, post, battery, autostart }
let tab = "feed";
let joining = null; // null | "type" | "show"
let error = "";
let hint = false;
let top;

const btn = (label, onclick, cls = "") => h("button", { class: `btn ${cls}`, type: "button", onclick }, label);

let toastTimer;
function say(text) {
  const t = $("#toast");
  t.textContent = text;
  t.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => (t.hidden = true), 2200);
}

function ago(ms) {
  const m = Math.floor((Date.now() - ms) / 60000);
  if (m < 1) return "now";
  if (m < 60) return `${m}m`;
  if (m < 1440) return `${Math.floor(m / 60)}h`;
  return `${Math.floor(m / 1440)}d`;
}

async function copy(text) {
  try {
    await navigator.clipboard.writeText(text);
    say("copied");
  } catch {
    say("couldn't copy. hold the text to select it");
  }
}

function status() {
  if (s.link === "unpaired") return "one phone. one pc. same notifs.";
  if (s.paused) return "paused. nothing in, nothing out.";
  if (s.link === "connecting") return "finding the internet…";
  if (!s.peers.length) return "waiting for your other device";
  return `live with ${s.peers.map((p) => p.name).join(" + ")}`;
}

/* ---------- pages ---------- */

function missing() {
  if (!env.listen)
    return ["let dupe see your notifs", env.mobile ? "find dupe in the list and switch it on. android will warn you, that's normal for apps like this." : "windows settings will open. switch on notification access, then dupe.", "listen"];
  if (!env.post) return ["let dupe send notifs", "so pings from your pc can show up here.", "post"];
  if (!env.battery) return ["don't let android nap dupe", "battery saver kills the live connection when your screen is off.", "battery"];
  return null;
}

function pair() {
  const scan = env.mobile && btn("scan the code on your pc", startScan);
  const showing = joining === "show" || (!env.mobile && joining !== "type");
  if (showing) {
    const qr = h("div", { class: "qr", role: "img", "aria-label": "Pairing QR code" });
    const key = h("p", { class: "key" });
    invoke("pair_new").then(({ code, svg }) => {
      qr.innerHTML = svg; // made by our own Rust, digits and path data only
      key.textContent = code;
    });
    return h("section", { class: "page" },
      h("h2", { class: "big" }, env.mobile ? "scan this" : "point your phone here"),
      qr,
      h("div", {}, h("p", {}, "or type this in dupe on the other device"), key),
      h("div", { class: "stack bottom" },
        btn("copy code", () => copy(key.textContent), "alt"),
        btn(env.mobile ? "back" : "i already have a code", () => go(env.mobile ? null : "type"), "alt")));
  }
  if (joining === "type") {
    return h("section", { class: "page" },
      h("h2", { class: "big" }, "got a code? drop it"),
      h("form", { onsubmit: (e) => { e.preventDefault(); join(new FormData(e.target).get("code")); } },
        h("label", { class: "field" }, "pairing code",
          h("input", { type: "text", name: "code", autocomplete: "off", autocapitalize: "characters", spellcheck: "false", placeholder: "DUPE-…", "aria-describedby": "err" })),
        h("p", { class: "err", id: "err", role: "alert" }, error),
        h("button", { class: "btn" }, "link up")),
      h("div", { class: "stack bottom" }, btn("back", () => go(null), "alt")));
  }
  return h("section", { class: "page" },
    h("h2", { class: "big" }, "your phone and your pc should talk"),
    h("p", {}, "open dupe on your pc and scan its code. no account, no email. only your devices can read what's sent."),
    h("div", { class: "stack bottom" }, scan, btn("type a code", () => go("type"), "alt"), btn("show a code", () => go("show"), "alt")));
}

function feed() {
  const need = missing();
  if (need) {
    const [title, why, what] = need;
    // Android locks this switch for apps that didn't come from a store.
    if (what === "listen" && hint) {
      return h("section", { class: "page" }, h("h2", { class: "big" }, "greyed out? android's just careful"),
        h("p", {}, "open app info, tap the three dots in the corner, pick \"allow restricted settings\". then come back and switch dupe on."),
        h("div", { class: "stack bottom" }, btn("open app info", () => invoke("ask", { what: "info" })),
          btn("ok, done that", () => { hint = false; invoke("ask", { what: "listen" }); draw(true); }, "alt")));
    }
    return h("section", { class: "page" }, h("h2", { class: "big" }, title), h("p", {}, why),
      h("div", { class: "stack bottom" }, btn("open settings", () => invoke("ask", { what })),
        what === "listen" && env.mobile && btn("it's greyed out", () => { hint = true; draw(true); }, "alt"),
        what !== "listen" && btn("skip", () => { env[what] = true; draw(); }, "alt")));
  }
  if (!s.peers.length) {
    return h("section", { class: "page" }, h("h2", { class: "big" }, "nobody else here yet"),
      h("p", {}, "open dupe on the other device and use this code."), h("p", { class: "key" }, s.code ?? ""),
      h("div", { class: "stack bottom" }, btn("copy code", () => copy(s.code)), btn("start over", unpair, "alt")));
  }
  if (!s.feed.length) {
    const other = s.peers[0].name;
    return h("section", { class: "page" }, h("h2", { class: "big" }, "dead quiet"),
      h("p", {}, `the next ping on ${other} lands here too.`),
      h("div", { class: "stack bottom" }, btn(`poke ${other}`, ping)));
  }
  return h("div", {}, h("ul", { class: "feed" }, s.feed.map(item)),
    h("button", { class: "wipe", type: "button", onclick: () => invoke("clear") }, "clear everywhere"));
}

function item(n) {
  const li = h("li", { class: "n", "data-id": n.id, "data-at": String(n.at) },
    h("div", { class: "meta" },
      n.icon && h("img", { src: `data:image/png;base64,${n.icon}`, alt: "" }),
      h("span", {}, n.app),
      h("time", {}, ago(n.at))),
    h("h2", {}, n.title || n.app),
    n.body && h("p", {}, n.body),
    n.code && h("button", { class: "code", type: "button", onclick: () => copy(n.code) }, n.code, h("small", {}, "copy")),
    h("button", { class: "x", type: "button", "aria-label": `Dismiss ${n.app}`, onclick: () => bin(li, n.id) }, icon("M1 1l10 10m0-10L1 11")));
  return li;
}

async function bin(li, id) {
  li.dataset.closing = "";
  await Promise.race([Promise.allSettled(li.getAnimations().map((a) => a.finished)), new Promise((r) => setTimeout(r, 600))]);
  invoke("dismiss", { id });
}

function toggle(name, hint, checked, onchange) {
  return h("li", { class: "row" },
    h("label", { for: `sw-${name}` }, h("b", {}, name), hint && h("p", {}, hint)),
    h("input", { type: "checkbox", role: "switch", id: `sw-${name}`, checked, onchange: (e) => onchange(e.target.checked) }));
}

function apps() {
  if (!s.apps.length)
    return h("section", { class: "page" }, h("h2", { class: "big" }, "no apps yet"), h("p", {}, "apps show up here the first time they ping this device. then you can mute the annoying ones."));
  return h("section", { class: "page" },
    h("p", {}, "who gets to leave this device?"),
    h("ul", { class: "rows" }, s.apps.map((a) => {
      const row = toggle(a.name, null, !a.muted, (on) => invoke("mute", { app: a.id, muted: !on }));
      row.classList.toggle("off", a.muted);
      return row;
    })));
}

function setup() {
  return h("section", { class: "page" },
    h("ul", { class: "rows" },
      s.peers.map((p) => h("li", { class: "row" }, h("div", {}, h("b", {}, p.name), h("p", {}, p.os === "android" ? "phone" : p.os === "windows" ? "pc" : "device")), btn("poke", ping))),
      toggle("pause", "stop syncing both ways", s.paused, (on) => invoke("pause", { paused: on })),
      !env.mobile && toggle("start with windows", "sits in the tray, stays out of your way", env.autostart, async (on) => { await invoke("autostart", { on }); env.autostart = on; })),
    h("div", {}, h("p", {}, "add another device with this code. anyone who has it can read your notifs, so don't post it."), h("p", { class: "key" }, s.code ?? "")),
    h("div", { class: "stack bottom" }, btn("copy code", () => copy(s.code), "alt"), btn("unlink this device", unpair)));
}

/* ---------- actions ---------- */

function go(mode) { joining = mode; error = ""; draw(true); }
async function join(code) {
  if (await invoke("pair_join", { code })) { joining = null; tab = "feed"; error = ""; }
  else error = "that's not a dupe code. check it and try again.";
  await refresh(true);
}
async function unpair() { joining = null; tab = "feed"; await invoke("unpair"); refresh(true); }
async function ping() { await invoke("ping"); say("poked"); }

async function startScan() {
  const scan = (cmd, args) => invoke(`plugin:barcode-scanner|${cmd}`, args);
  let p = await scan("check_permissions");
  if (p.camera !== "granted") p = await scan("request_permissions");
  if (p.camera !== "granted") return say("no camera, no scan. type the code instead");
  root.classList.add("scanning");
  $("#scanner").hidden = false;
  try {
    const { content } = await scan("scan", { formats: ["QR_CODE"], windowed: true, cameraDirection: "back" });
    stopScan(false);
    await join(content);
    if (error) { joining = "type"; draw(true); }
  } catch { stopScan(false); }
}
function stopScan(cancel = true) {
  root.classList.remove("scanning");
  $("#scanner").hidden = true;
  if (cancel) invoke("plugin:barcode-scanner|cancel").catch(() => {});
}

/* ---------- drawing ---------- */

let drawn = "";
function draw(force = false) {
  // Only stretch out once there's someone on the other end.
  root.dataset.link = s.link === "live" && !s.peers.length ? "connecting" : s.link;
  root.dataset.paused = s.paused;
  $("#status").textContent = status();
  // A pc showing its code already has a room, but it isn't "linked" until someone joins.
  const alone = s.link === "unpaired" || (joining === "show" || !env.mobile) && !s.peers.length;
  $("#tabs").hidden = alone;
  for (const b of $("#tabs").children) b.toggleAttribute("aria-current", b.dataset.tab === tab);

  const { link, ...rest } = s;
  const key = JSON.stringify([alone, tab, joining, error, env, alone ? 0 : rest]);
  if (key === drawn && !force) return;
  drawn = key;

  const newest = s.feed[0] && s.feed[0].id + s.feed[0].at;
  if (top !== undefined && newest && newest !== top) {
    root.classList.remove("hit");
    void root.offsetWidth;
    root.classList.add("hit");
  }
  top = newest ?? null;

  const main = $("#main");
  const page = alone ? pair() : { feed, apps, setup }[tab]();
  const old = $(".feed", main), next = $(".feed", page);
  if (old && next) return patch(old, next);
  const y = main.scrollTop, focus = document.activeElement?.id;
  main.replaceChildren(page);
  main.scrollTop = force ? 0 : y;
  if (focus) document.getElementById(focus)?.focus();
}

/** Keep untouched rows in place so only the new one animates in. */
function patch(old, next) {
  const have = new Map([...old.children].map((li) => [li.dataset.id + li.dataset.at, li]));
  const want = [...next.children].map((li) => have.get(li.dataset.id + li.dataset.at) ?? li);
  for (const li of have.values()) if (!want.includes(li)) li.remove();
  want.forEach((li, i) => { if (old.children[i] !== li) old.insertBefore(li, old.children[i] ?? null); });
}

async function refresh(force) {
  s = await invoke("snapshot");
  if (s.peers.length) joining = null;
  draw(force);
}
async function wake() {
  env = { ...env, ...(await invoke("env")) };
  await refresh();
}

root.addEventListener("animationend", () => root.classList.remove("hit"));
$("#tabs").addEventListener("click", (e) => { const t = e.target.dataset.tab; if (t) { tab = t; draw(true); } });
$("#stop").addEventListener("click", () => stopScan());
document.addEventListener("visibilitychange", () => { if (!document.hidden) { invoke("wake"); wake(); } });
addEventListener("focus", wake);
setInterval(() => document.querySelectorAll(".n").forEach((li) => ($("time", li).textContent = ago(+li.dataset.at))), 20000);

env = await invoke("env");
if (!env.mobile) {
  $(".bar").hidden = false;
  const w = T.window.getCurrentWindow();
  $("#min").addEventListener("click", () => w.minimize());
  $("#close").addEventListener("click", () => w.close());
}
await T.event.listen("changed", () => refresh());
await refresh();
