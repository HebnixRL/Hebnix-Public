//! payloads of `AppMsg` whose owners sit above the messages module. they live down here so
//! messages does not depend on them, and their old modules re-export them.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A site replays are uploaded to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UploadSite {
    Ballchasing,
    Fiftyfifty,
}

/// When a failed upload may be tried again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UploadRetry {
    /// A temporary problem: try this replay again after a while.
    Later,
    /// The site refuses this replay itself.
    Never,
    /// The site refuses every upload for this long, or until the user changes
    /// the key or group when there is no duration.
    Blocked(Option<std::time::Duration>),
}

#[derive(Debug, Clone)]
pub struct UploadFailure {
    pub site: UploadSite,
    pub message: String,
    pub retry: UploadRetry,
}

/// `replay_id`, `location` and `duplicate` belong to ballchasing.com.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UploadHistoryEntry {
    pub match_guid: String,
    pub replay_id: String,
    pub location: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub warning: String,
    #[serde(default)]
    pub duplicate: bool,
    #[serde(default)]
    pub local_path: String,
    #[serde(default)]
    pub recorded_at: i64,
    #[serde(default)]
    pub player_id: String,
    #[serde(default)]
    pub source_hash: String,
    #[serde(default)]
    pub fiftyfifty_id: String,
    #[serde(default)]
    pub fiftyfifty_location: String,
    #[serde(default)]
    pub fiftyfifty_duplicate: bool,
}

#[derive(Debug)]
pub struct UploadResult {
    pub match_guid: String,
    pub result: Result<Option<UploadHistoryEntry>, String>,
    /// Sites that did not take the replay in `result`.
    pub failures: Vec<UploadFailure>,
}

/// one page of workshop results as catalog entries
#[derive(Debug)]
pub struct SteamPage {
    pub items: Vec<Value>,
    pub total: u64,
    pub next_cursor: Option<String>,
}

/// another player's connection, for the UI
#[derive(Debug, Clone)]
pub struct PeerLink {
    pub name: String,
    pub alias: Option<std::net::IpAddr>,
    /// "direct", "relay <region>" or "unreachable"
    pub path: String,
    pub latency_ms: Option<f64>,
}

/// a value the sender's crate owns and the receiver's crate downcasts, for payloads whose
/// types live above messages
pub struct Opaque(Box<dyn std::any::Any + Send>);

impl Opaque {
    pub fn new<T: std::any::Any + Send>(value: T) -> Self {
        Self(Box::new(value))
    }

    pub fn downcast<T: std::any::Any>(self) -> Result<T, Self> {
        self.0.downcast::<T>().map(|value| *value).map_err(Self)
    }
}

impl std::fmt::Debug for Opaque {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Opaque")
    }
}

/// a banner or preview image on its way to a screen
pub enum ImageState {
    Loading,
    Ready(std::sync::Arc<[u8]>),
    Failed,
}
