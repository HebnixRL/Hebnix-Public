//! action payloads the modern web UI sends up to the app. plain serde data so the UI
//! crate and the app can both name them.

use serde::Deserialize;

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum NetworkWebAction {
    SignIn,
    SignOut,
    LoadSettings,
    Presence { value: String },
    Notifications { hide_match_users: bool, hide_presence: bool, #[serde(default)] hide_titles: bool },
    Add { code: String },
    AddUsername { username: String },
    /// Invite the friend's account `index` to the party in Rocket League.
    Invite { id: String, index: usize },
    Friend { id: String, operation: String },
    Ranks { id: String, index: usize },
    Unlink { platform: String, platform_id: String },
    Relink { key: String },
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ReplayWebAction {
    Detect,
    Capture,
    Clear,
    CancelScan,
    RetryScan,
    Toggle,
    Scrub { frame: i64 },
    AddKey,
    PickKey { frame: i64 },
    DeleteKey,
    AddCommand { index: usize },
    RemoveCommand { index: usize },
    CommandValue { index: usize, value: serde_json::Value },
    View { zoom: f64, start: f64 },
}
