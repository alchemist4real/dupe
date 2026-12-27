//! What travels between devices, after decryption.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Os {
    Android,
    Windows,
    Other,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Notif {
    /// Unique across devices: `<device id>:<native key>`.
    pub id: String,
    pub app: String,
    pub title: String,
    pub body: String,
    /// Small PNG, base64.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Unix millis on the device it came from.
    pub at: u64,
    pub os: Os,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum Event {
    /// "I'm here." Anyone who gets one with `reply` answers with their own.
    Hello { name: String, os: Os, reply: bool },
    Notif(Notif),
    /// Dismissed on one device, so it goes away on all of them.
    Gone { id: String },
    Bye,
}
