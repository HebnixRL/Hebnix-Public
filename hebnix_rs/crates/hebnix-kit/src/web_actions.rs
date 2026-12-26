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
pub enum ReplayTrainingAction {
    Install,
    Remove,
    Refresh,
    /// Load the replay at this place in the list.
    Pick { index: usize },
    /// Open the match for it.
    Open,
    Close,
    /// Drive as this player, None to watch.
    Take { player: Option<usize> },
    Seek { time: f64 },
    Clip { start: f64, end: f64 },
    Goal { index: usize },
    Toggle,
    Restart,
    /// Show or hide the timeline over the game.
    Overlay { on: bool },
}

/// How the dolly cam gets from one keyframe to the next.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DollyCurve {
    Linear,
    Cosine,
    CatmullRom,
    Spline,
    Bezier,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DollyCamAction {
    Install,
    Remove,
    /// A keyframe where the camera is now.
    Add,
    Delete { index: usize },
    /// Move playback and the camera to a keyframe.
    Go { index: usize },
    Clear,
    /// Follow the path, or give the camera back.
    Play { on: bool },
    Curves { location: DollyCurve, rotation: DollyCurve },
    Save,
    Load,
    /// Show or hide the path in the game.
    Overlay { on: bool },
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
