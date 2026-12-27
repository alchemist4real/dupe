//! The private showcase. Everything here, fonts aside, sits behind the
//! passphrase in `DUPE_PASS`. The apps never touch it: they talk to /api/*,
//! where every call already needs the room's own token.

use axum::{
    Form, Router,
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{sync::Arc, time::Duration};

const SHOWCASE: &str = include_str!("../site/index.html");
const GATE: &str = include_str!("../site/gate.html");
const MARK: &str = include_str!("../site/mark.svg");
const ANYBODY: &[u8] = include_bytes!("../site/fonts/anybody.woff2");
const FAMILJEN: &[u8] = include_bytes!("../site/fonts/familjen.woff2");
const COOKIE: &str = "dupe_in";

struct Gate {
    /// `None` when no passphrase is configured, which locks everyone out.
    pass: Option<[u8; 32]>,
    token: String,
}

#[derive(Deserialize)]
struct Entry {
    pass: String,
}

fn hash(parts: &[&str]) -> [u8; 32] {
    let mut h = Sha256::new();
    for p in parts {
        h.update((p.len() as u64).to_be_bytes());
        h.update(p);
    }
    h.finalize().into()
}

/// No early exit, so timing says nothing about how close a guess was.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

impl Gate {
    fn lets_in(&self, headers: &HeaderMap) -> bool {
        self.pass.is_some()
            && headers
                .get_all(header::COOKIE)
                .iter()
                .filter_map(|v| v.to_str().ok())
                .flat_map(|v| v.split(';'))
                .filter_map(|c| c.trim().split_once('='))
                .any(|(k, v)| k == COOKIE && same(v.as_bytes(), self.token.as_bytes()))
    }
}

fn page(status: StatusCode, html: String) -> Response {
    let headers = [
        (header::CACHE_CONTROL, "private, no-store"),
        (header::HeaderName::from_static("x-robots-tag"), "noindex, nofollow"),
        (header::X_FRAME_OPTIONS, "DENY"),
        (header::REFERRER_POLICY, "no-referrer"),
    ];
    (status, headers, Html(html)).into_response()
}

async fn home(State(g): State<Arc<Gate>>, headers: HeaderMap) -> Response {
    if g.lets_in(&headers) {
        page(StatusCode::OK, SHOWCASE.into())
    } else {
        page(StatusCode::UNAUTHORIZED, GATE.into())
    }
}

async fn enter(State(g): State<Arc<Gate>>, Form(e): Form<Entry>) -> Response {
    let given = hash(&["pass", e.pass.trim()]);
    if g.pass.is_some_and(|p| same(&p, &given)) {
        let cookie = format!("{COOKIE}={}; Path=/; Max-Age=2592000; HttpOnly; Secure; SameSite=Lax", g.token);
        return ([(header::SET_COOKIE, cookie)], Redirect::to("/")).into_response();
    }
    // Makes guessing slow without getting in anyone's way.
    tokio::time::sleep(Duration::from_secs(1)).await;
    let msg = if g.pass.is_some() { "nope. try again." } else { "nobody's getting in yet, no passphrase is set." };
    page(StatusCode::UNAUTHORIZED, GATE.replace("<!--msg-->", msg))
}

fn file(kind: &'static str, body: &'static [u8]) -> Response {
    let headers = [(header::CONTENT_TYPE, kind), (header::CACHE_CONTROL, "public, max-age=31536000, immutable")];
    (headers, body).into_response()
}

pub fn router(secret: &str, pass: Option<String>) -> Router {
    let pass = pass.map(|p| p.trim().to_owned()).filter(|p| !p.is_empty());
    // Changing the passphrase signs everyone out.
    let token = hash(&["cookie", secret, pass.as_deref().unwrap_or("")]);
    let gate = Gate {
        pass: pass.map(|p| hash(&["pass", &p])),
        token: token.iter().map(|b| format!("{b:02x}")).collect(),
    };
    Router::new()
        .route("/", get(home))
        .route("/enter", post(enter).get(|| async { Redirect::to("/") }))
        .route("/mark.svg", get(|| async { file("image/svg+xml", MARK.as_bytes()) }))
        .route("/fonts/anybody.woff2", get(|| async { file("font/woff2", ANYBODY) }))
        .route("/fonts/familjen.woff2", get(|| async { file("font/woff2", FAMILJEN) }))
        .with_state(Arc::new(gate))
}
