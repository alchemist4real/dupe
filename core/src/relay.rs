//! HTTP to the relay for sending and catching up, plus a websocket that
//! delivers new messages the moment they're stored.

use crate::crypto::Pair;
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::Duration;
use tokio::{net::TcpStream, time::timeout};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async, tungstenite::Message};

#[derive(Debug)]
pub enum Error {
    /// Offline, relay down, rate limited: worth another go.
    Retry(String),
    /// The relay will never accept this.
    Rejected(String),
}

impl<E: std::error::Error> From<E> for Error {
    fn from(e: E) -> Self {
        Error::Retry(e.to_string())
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct Sealed {
    pub seq: i64,
    pub from: String,
    pub body: String,
}

#[derive(Deserialize)]
pub struct Page {
    pub last: i64,
    pub messages: Vec<Sealed>,
}

#[derive(Deserialize)]
struct Hello {
    socket: String,
    key: String,
}

pub struct Relay {
    http: reqwest::Client,
    base: String,
}

impl Relay {
    pub fn new(base: &str) -> Self {
        // Both reqwest and tungstenite pick this up. ring over aws-lc because it
        // cross-compiles to Android and Windows without a C toolchain fight.
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()
            .expect("http client");
        Self { http, base: base.trim_end_matches('/').to_owned() }
    }

    async fn post<T: for<'a> Deserialize<'a>>(&self, path: &str, body: Value) -> Result<T, Error> {
        let res = self.http.post(format!("{}{path}", self.base)).json(&body).send().await?;
        let status = res.status();
        if status.is_success() {
            return Ok(res.json().await?);
        }
        let why = format!("{path}: {status}");
        if status.is_client_error() && status.as_u16() != 429 && status.as_u16() != 408 {
            Err(Error::Rejected(why))
        } else {
            Err(Error::Retry(why))
        }
    }

    pub async fn push(&self, p: &Pair, from: &str, body: &str) -> Result<(), Error> {
        let msg = json!({ "room": p.room, "auth": p.auth, "from": from, "body": body });
        self.post::<Value>("/api/push", msg).await.map(drop)
    }

    pub async fn pull(&self, p: &Pair, after: i64) -> Result<Page, Error> {
        self.post("/api/pull", json!({ "room": p.room, "auth": p.auth, "after": after })).await
    }

    pub async fn listen(&self, p: &Pair) -> Result<Socket, Error> {
        let res = self.http.get(format!("{}/api/hello", self.base)).send().await?;
        let hello: Hello = res.error_for_status()?.json().await?;
        let url = format!("{}?apikey={}&vsn=1.0.0", hello.socket, hello.key);
        let (ws, _) = timeout(Duration::from_secs(15), connect_async(url)).await??;
        let mut s = Socket { ws, topic: format!("realtime:dupe:{}", p.room), beat: 1 };
        s.send(
            &s.topic.clone(),
            "phx_join",
            json!({ "config": {
                "broadcast": { "self": true, "ack": false },
                "presence": { "key": "" },
                "postgres_changes": [],
                "private": false,
            }}),
        )
        .await?;
        let joined = timeout(Duration::from_secs(15), async {
            loop {
                match s.frame().await? {
                    v if v["event"] == "phx_reply" && v["topic"] == s.topic.as_str() => {
                        return if v["payload"]["status"] == "ok" {
                            Ok(())
                        } else {
                            Err(Error::Retry(format!("join refused: {}", v["payload"])))
                        };
                    }
                    _ => continue,
                }
            }
        });
        joined.await??;
        Ok(s)
    }
}

pub struct Socket {
    ws: WebSocketStream<MaybeTlsStream<TcpStream>>,
    topic: String,
    beat: u64,
}

pub enum Incoming {
    Message(Sealed),
    /// The server answered a heartbeat, or said anything else.
    Alive,
}

impl Socket {
    async fn send(&mut self, topic: &str, event: &str, payload: Value) -> Result<(), Error> {
        self.beat += 1;
        let frame = json!({
            "topic": topic, "event": event, "payload": payload,
            "ref": self.beat.to_string(), "join_ref": "1",
        });
        Ok(self.ws.send(Message::text(frame.to_string())).await?)
    }

    pub async fn heartbeat(&mut self) -> Result<(), Error> {
        self.send("phoenix", "heartbeat", json!({})).await
    }

    async fn frame(&mut self) -> Result<Value, Error> {
        loop {
            match self.ws.next().await {
                Some(Ok(Message::Text(t))) => return Ok(serde_json::from_str(t.as_str())?),
                Some(Ok(Message::Close(_))) | None => {
                    return Err(Error::Retry("socket closed".into()));
                }
                Some(Ok(_)) => continue,
                Some(Err(e)) => return Err(e.into()),
            }
        }
    }

    /// Cancel safe: a frame is either returned whole or still in the stream.
    pub async fn next(&mut self) -> Result<Incoming, Error> {
        let mut v = self.frame().await?;
        if v["topic"] == self.topic.as_str() {
            match v["event"].as_str() {
                Some("broadcast") if v["payload"]["event"] == "m" => {
                    if let Ok(m) = serde_json::from_value(v["payload"]["payload"].take()) {
                        return Ok(Incoming::Message(m));
                    }
                }
                Some("phx_error" | "phx_close") => {
                    return Err(Error::Retry("channel closed".into()));
                }
                _ => {}
            }
        }
        Ok(Incoming::Alive)
    }
}
