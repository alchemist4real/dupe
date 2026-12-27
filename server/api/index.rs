//! The dupe relay. It shuffles ciphertext between paired devices and can't
//! read any of it: storage and live fan-out happen in Postgres (see
//! migrations/), this function is the only thing holding the key to it.

#[path = "../src/site.rs"]
mod site;

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{sync::Arc, time::Duration};
use tower::ServiceBuilder;
use vercel_runtime::{Error, axum::VercelLayer};

const MAX_BODY: usize = 48 * 1024;

struct Relay {
    http: reqwest::Client,
    url: String,
    key: String,
    secret: String,
}

#[derive(Deserialize)]
struct Push {
    room: String,
    auth: String,
    from: String,
    body: String,
}

#[derive(Deserialize)]
struct Pull {
    room: String,
    auth: String,
    #[serde(default = "minus_one")]
    after: i64,
}

fn minus_one() -> i64 {
    -1
}

struct Fail(StatusCode, &'static str);

impl IntoResponse for Fail {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "error": self.1 }))).into_response()
    }
}

const BAD: Fail = Fail(StatusCode::BAD_REQUEST, "bad_request");

fn hex_id(s: &str, len: usize) -> Result<(), Fail> {
    let ok = s.len() == len && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    if ok { Ok(()) } else { Err(BAD) }
}

/// Hashed with the secret so raw addresses never land in the database.
fn caller(headers: &HeaderMap, secret: &str) -> String {
    let ip = headers
        .get("x-real-ip")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("local");
    let digest = Sha256::digest(format!("{secret}:{ip}"));
    digest[..12].iter().map(|b| format!("{b:02x}")).collect()
}

impl Relay {
    async fn rpc(&self, name: &str, args: Value) -> Result<Value, Fail> {
        let down = Fail(StatusCode::BAD_GATEWAY, "relay_down");
        let sent = self
            .http
            .post(format!("{}/rest/v1/rpc/{name}", self.url))
            .header("apikey", &self.key)
            .json(&args)
            .send()
            .await;
        let res = match sent {
            Ok(r) => r,
            Err(e) => {
                eprintln!("{name}: {e}");
                return Err(down);
            }
        };
        let status = res.status();
        let body: Value = res.json().await.unwrap_or(Value::Null);
        if status.is_success() {
            return Ok(body);
        }
        match body["message"].as_str() {
            Some("forbidden") => Err(Fail(StatusCode::FORBIDDEN, "forbidden")),
            Some("slow_down") => Err(Fail(StatusCode::TOO_MANY_REQUESTS, "slow_down")),
            other => {
                eprintln!("{name}: {status} {other:?}");
                Err(down)
            }
        }
    }
}

/// Tells clients where the live socket is, so none of it is baked into the apps.
async fn hello(State(r): State<Arc<Relay>>) -> Json<Value> {
    Json(json!({
        "v": 1,
        "socket": format!("{}/realtime/v1/websocket", r.url.replacen("http", "ws", 1)),
        "key": r.key,
    }))
}

async fn push(
    State(r): State<Arc<Relay>>,
    headers: HeaderMap,
    Json(m): Json<Push>,
) -> Result<Json<Value>, Fail> {
    hex_id(&m.room, 32)?;
    hex_id(&m.auth, 64)?;
    hex_id(&m.from, 16)?;
    if m.body.is_empty() || m.body.len() > MAX_BODY - 1024 {
        return Err(BAD);
    }
    let args = json!({
        "p_secret": r.secret, "p_ip": caller(&headers, &r.secret),
        "p_room": m.room, "p_auth": m.auth, "p_sender": m.from, "p_body": m.body,
    });
    let seq = r.rpc("dupe_push", args).await?;
    Ok(Json(json!({ "seq": seq })))
}

async fn pull(
    State(r): State<Arc<Relay>>,
    headers: HeaderMap,
    Json(m): Json<Pull>,
) -> Result<Json<Value>, Fail> {
    hex_id(&m.room, 32)?;
    hex_id(&m.auth, 64)?;
    let args = json!({
        "p_secret": r.secret, "p_ip": caller(&headers, &r.secret),
        "p_room": m.room, "p_auth": m.auth, "p_after": m.after,
    });
    Ok(Json(r.rpc("dupe_pull", args).await?))
}

#[tokio::main]
async fn main() -> Result<(), Error> {
    let env = |k: &str| std::env::var(k).map_err(|_| format!("{k} is not set"));
    let secret = env("RELAY_SECRET")?;
    let site = site::router(&secret, std::env::var("DUPE_PASS").ok());
    let relay = Arc::new(Relay {
        http: reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()?,
        url: env("SUPABASE_URL")?.trim_end_matches('/').to_owned(),
        key: env("SUPABASE_PUBLISHABLE_KEY")?,
        secret,
    });
    let router = Router::new()
        .route("/api/hello", get(hello))
        .route("/api/push", post(push))
        .route("/api/pull", post(pull))
        .layer(DefaultBodyLimit::max(MAX_BODY))
        .with_state(relay)
        .merge(site);

    // `cargo run` with PORT set is the local dev server.
    if std::env::var("VERCEL").is_err() {
        let port = std::env::var("PORT").unwrap_or_else(|_| "8787".into());
        let listener = tokio::net::TcpListener::bind(format!("127.0.0.1:{port}")).await?;
        println!("dupe relay on http://127.0.0.1:{port}");
        return Ok(axum::serve(listener, router).await?);
    }
    let app = ServiceBuilder::new().layer(VercelLayer::new()).service(router);
    vercel_runtime::run(app).await
}
