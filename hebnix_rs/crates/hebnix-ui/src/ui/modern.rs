// Linux builds only use the egui shell: the shared types below plus a Navigation without web views.
#![cfg_attr(not(windows), allow(dead_code))]

use eframe::egui;
use std::borrow::Cow;
#[cfg(windows)]
use wry::{
    Rect, WebView, WebViewBuilder, WebViewBuilderExtWindows, WebViewExtWindows,
    dpi::{PhysicalPosition, PhysicalSize},
    http::{Method, Response, StatusCode, header::CONTENT_TYPE},
};


/// A static, because a plain include_bytes! ended up in the exe twice.
macro_rules! web_file {
    ($file:literal) => {{
        static FILE: &[u8] = include_bytes!(concat!("../../../hebnix-app/ui/", $file));
        Cow::Borrowed(FILE)
    }};
}

fn rank_asset(path: &str) -> Option<(&'static str, Cow<'static, [u8]>)> {
    const PLAYLISTS: [&[u8]; 10] = [
        include_bytes!("../../../hebnix-app/assets/ingame-rank/Playlists/0.png"),
        include_bytes!("../../../hebnix-app/assets/ingame-rank/Playlists/1.png"),
        include_bytes!("../../../hebnix-app/assets/ingame-rank/Playlists/2.png"),
        include_bytes!("../../../hebnix-app/assets/ingame-rank/Playlists/3.png"),
        include_bytes!("../../../hebnix-app/assets/ingame-rank/Playlists/4.png"),
        include_bytes!("../../../hebnix-app/assets/ingame-rank/Playlists/5.png"),
        include_bytes!("../../../hebnix-app/assets/ingame-rank/Playlists/6.png"),
        include_bytes!("../../../hebnix-app/assets/ingame-rank/Playlists/7.png"),
        include_bytes!("../../../hebnix-app/assets/ingame-rank/Playlists/8.png"),
        include_bytes!("../../../hebnix-app/assets/ingame-rank/Playlists/9.png"),
    ];
    const TIERS: [&[u8]; 23] = [
        include_bytes!("../../../hebnix-app/assets/ingame-rank/Tiers/0.png"),
        include_bytes!("../../../hebnix-app/assets/ingame-rank/Tiers/1.png"),
        include_bytes!("../../../hebnix-app/assets/ingame-rank/Tiers/2.png"),
        include_bytes!("../../../hebnix-app/assets/ingame-rank/Tiers/3.png"),
        include_bytes!("../../../hebnix-app/assets/ingame-rank/Tiers/4.png"),
        include_bytes!("../../../hebnix-app/assets/ingame-rank/Tiers/5.png"),
        include_bytes!("../../../hebnix-app/assets/ingame-rank/Tiers/6.png"),
        include_bytes!("../../../hebnix-app/assets/ingame-rank/Tiers/7.png"),
        include_bytes!("../../../hebnix-app/assets/ingame-rank/Tiers/8.png"),
        include_bytes!("../../../hebnix-app/assets/ingame-rank/Tiers/9.png"),
        include_bytes!("../../../hebnix-app/assets/ingame-rank/Tiers/10.png"),
        include_bytes!("../../../hebnix-app/assets/ingame-rank/Tiers/11.png"),
        include_bytes!("../../../hebnix-app/assets/ingame-rank/Tiers/12.png"),
        include_bytes!("../../../hebnix-app/assets/ingame-rank/Tiers/13.png"),
        include_bytes!("../../../hebnix-app/assets/ingame-rank/Tiers/14.png"),
        include_bytes!("../../../hebnix-app/assets/ingame-rank/Tiers/15.png"),
        include_bytes!("../../../hebnix-app/assets/ingame-rank/Tiers/16.png"),
        include_bytes!("../../../hebnix-app/assets/ingame-rank/Tiers/17.png"),
        include_bytes!("../../../hebnix-app/assets/ingame-rank/Tiers/18.png"),
        include_bytes!("../../../hebnix-app/assets/ingame-rank/Tiers/19.png"),
        include_bytes!("../../../hebnix-app/assets/ingame-rank/Tiers/20.png"),
        include_bytes!("../../../hebnix-app/assets/ingame-rank/Tiers/21.png"),
        include_bytes!("../../../hebnix-app/assets/ingame-rank/Tiers/22.png"),
    ];
    let name = path.strip_prefix("/rank-icons/")?.strip_suffix(".png")?;
    let (kind, index) = name.split_once('-')?;
    let index = index.parse::<usize>().ok()?;
    let bytes = match kind {
        "playlist" => PLAYLISTS.get(index),
        "tier" => TIERS.get(index),
        _ => None,
    }?;
    Some(("image/png", Cow::Borrowed(*bytes)))
}

pub const SIDEBAR_WIDTH: f32 = 216.0;

pub fn styled_controls(ui: &mut egui::Ui, render: impl FnOnce(&mut egui::Ui)) {
    use egui::{Color32, Stroke};
    ui.scope(|ui| {
        // the egui shell has no web page to match, so these controls follow the active theme
        if SEE_THROUGH_PAGES.load(std::sync::atomic::Ordering::Relaxed) {
            let spacing = &mut ui.style_mut().spacing;
            spacing.button_padding = egui::vec2(9.0, 5.0);
            spacing.interact_size.y = spacing.interact_size.y.max(26.0);
            render(ui);
            return;
        }
        let mut visuals = egui::Visuals::dark();
        visuals.override_text_color = Some(Color32::from_rgb(232, 240, 253));
        visuals.panel_fill = Color32::from_rgb(13, 23, 38);
        visuals.window_fill = Color32::from_rgb(16, 29, 48);
        visuals.extreme_bg_color = Color32::from_rgb(10, 18, 29);
        visuals.faint_bg_color = Color32::from_rgb(18, 31, 50);
        visuals.text_edit_bg_color = Some(visuals.extreme_bg_color);
        visuals.selection.bg_fill = Color32::from_rgb(35, 65, 106);
        visuals.selection.stroke = Stroke::new(1.0, Color32::from_rgb(114, 200, 255));
        for (widget, fill) in [
            (&mut visuals.widgets.noninteractive, [16, 29, 48]),
            (&mut visuals.widgets.inactive, [23, 38, 59]),
            (&mut visuals.widgets.hovered, [32, 53, 81]),
            (&mut visuals.widgets.active, [38, 70, 109]),
            (&mut visuals.widgets.open, [27, 47, 73]),
        ] {
            widget.bg_fill = Color32::from_rgb(fill[0], fill[1], fill[2]);
            widget.weak_bg_fill = widget.bg_fill;
            widget.bg_stroke = Stroke::new(1.0, Color32::from_rgb(45, 67, 98));
            widget.corner_radius = egui::CornerRadius::same(5);
        }
        ui.style_mut().visuals = visuals;
        let spacing = &mut ui.style_mut().spacing;
        spacing.button_padding = egui::vec2(9.0, 5.0);
        spacing.interact_size.y = spacing.interact_size.y.max(26.0);
        render(ui);
    });
}
const HEADER_HEIGHT: f32 = 52.0;
const fn default_action_width() -> u16 {
    180
}
const SCHEME: &str = "hebnix-ui";
// pages are transparent in the egui shell so see-through themes reach them; the CSS supplies the opaque default
static SEE_THROUGH_PAGES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether egui draws the shell (the Wry layout is off); the flag doubles as page transparency.
pub fn egui_shell_active() -> bool {
    SEE_THROUGH_PAGES.load(std::sync::atomic::Ordering::Relaxed)
}
const PAGE: &str = "hebnix-ui://app/index.html";

const ABOUT_PAGE: &str = "hebnix-ui://app/about.html";
const REPLAY_PAGE: &str = "hebnix-ui://app/replay-upload.html";
const SWAPPER_PAGE: &str = "hebnix-ui://app/swapper.html";
const SWAPPER_URL: &str = "https://hebnix-ui.app/swapper.html";
const CONSOLE_PAGE: &str = "hebnix-ui://app/console.html";
const CONSOLE_URL: &str = "https://hebnix-ui.app/console.html";
const ABOUT_URL: &str = "https://hebnix-ui.app/about.html";
const REPLAY_URL: &str = "https://hebnix-ui.app/replay-upload.html";
const BOT_PAGE: &str = "hebnix-ui://app/bot-detection.html";
const BOT_URL: &str = "https://hebnix-ui.app/bot-detection.html";

const HEADER_PAGE: &str = "hebnix-ui://app/header.html";
const DIALOG_PAGE: &str = "hebnix-ui://app/dialog.html";
const TRACKER_PAGE: &str = "hebnix-ui://app/tracker.html";
const TRACKER_URL: &str = "https://hebnix-ui.app/tracker.html";
const MANAGE_URL: &str = "https://hebnix-ui.app/manage.html";
pub const PLUGIN_WINDOW_PAGE: &str = "hebnix-ui://app/manage.html";
const ARENA_URL: &str = "https://hebnix-ui.app/arena-editor.html";
const LIVE_MATCH_URL: &str = "https://hebnix-ui.app/live-match.html";
const BROWSE_MAPS_URL: &str = "https://hebnix-ui.app/browse-maps.html";

#[derive(serde::Serialize)]
pub struct TabLabels {
    /// the tab's untranslated config key, which picks its icon
    pub key: &'static str,
    pub label: String,
    pub children: Vec<String>,
    pub descendants: Vec<Vec<(usize, String)>>,
}

/// A page message sent from the command line, without the pages' visibility checks.
pub fn parse_action(mut message: serde_json::Value) -> Result<Action, String> {
    use serde::Deserialize;
    let parsed = NavigationMessage::deserialize(&message).map_err(|error| format!("Not a page message: {error}"))?;
    Ok(match parsed {
        NavigationMessage::Nested { tab, child, leaf } => Action::Nested { tab, child, leaf },
        NavigationMessage::Select { tab, child } => Action::Select { tab, child },
        NavigationMessage::PanelBack => Action::PanelBack,
        NavigationMessage::PanelSelect { index } => Action::PanelSelect { index },
        NavigationMessage::PanelAdvanced { enabled } => Action::PanelAdvanced { enabled },
        NavigationMessage::Dialog { id, key } => Action::Dialog { id, key },
        NavigationMessage::DevPatches => Action::DevPatches,
        NavigationMessage::Header { action } => Action::Header(action),
        NavigationMessage::Manage { action } => Action::Manage { action, message: message["action"].take() },
        NavigationMessage::Arena { action } => Action::Arena(action),
        NavigationMessage::BrowseMaps { action } => Action::BrowseMaps(action),
        NavigationMessage::Tracker { action } => Action::Tracker(action),
        NavigationMessage::Swapper { action } => Action::Swapper(action),
        NavigationMessage::Console { action } => Action::Console(action),
        NavigationMessage::ReplayUpload { action } => Action::ReplayUpload(action),
        NavigationMessage::BotDetection { action } => Action::BotDetection(action),
        NavigationMessage::Maintenance => Action::Maintenance,
        NavigationMessage::Onboarding => Action::Onboarding,
        NavigationMessage::AboutLink { link } => Action::AboutLink(link),
        _ => return Err("That message is only for a page to send".into()),
    })
}

#[derive(serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum NavigationMessage {
    ContentPrepared { url: String, revision: u64 },
    Nested { tab: usize, child: usize, leaf: usize },
    Ready,
    AboutReady,
    HeaderReady,
    PanelBack,
    PanelSelect { index: usize },
    PanelAdvanced { enabled: bool },
    DialogReady,
    Dialog { id: String, key: String },
    DevPatches,
    DismissHeader,
    Header {
        action: HeaderAction,
    },
    TrackerReady,
    LiveMatchReady,
    BrowseMapsReady,
    ArenaReady,
    ManageReady,
    Manage {
        action: ManageAction,
    },
    Arena {
        action: crate::ui::workshop::background_changer::ArenaAction,
    },
    BrowseMaps {
        action: crate::ui::workshop::BrowseMapsAction,
    },
    Tracker {
        action: TrackerAction,
    },
    SwapperReady,
    Swapper {
        action: SwapperAction,
    },
    ConsoleReady,
    Console {
        action: ConsoleAction,
    },
    ReplayUploadReady,
    ReplayUpload {
        action: ReplayUploadAction,
    },
    BotDetectionReady,
    BotDetection {
        action: BotDetectionAction,
    },
    Maintenance,
    Onboarding,
    AboutLink {
        link: AboutLink,
    },
    Select {
        tab: usize,
        child: Option<usize>,
    },
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AboutLink {
    Website,
    Hebbins,
    Nixvio64,
    Xplodingeggo,
    Rlyvision,
    Noxygalaxy,
    Foxynoxy,
    Geo242,
    Tomod4chi,
    Neko,
    Oneko,
}

impl AboutLink {
    pub fn url(self) -> &'static str {
        match self {
            Self::Website => "https://hebnix.com",
            Self::Hebbins => "https://github.com/Hebbins",
            Self::Nixvio64 => "https://github.com/nixvio64",
            Self::Xplodingeggo => "https://github.com/xplodingeggo",
            Self::Rlyvision => "https://github.com/rlyvision",
            Self::Noxygalaxy => "https://github.com/noxygalaxy",
            Self::Foxynoxy => "https://github.com/F0xyN0xy",
            Self::Geo242 => "https://github.com/geo242",
            Self::Tomod4chi => "https://github.com/TOMOD4CHI",
            Self::Neko => "https://en.wikipedia.org/wiki/Neko_(software)",
            Self::Oneko => "https://github.com/adryd325/oneko.js",
        }
    }
}

pub enum Action {
    Nested { tab: usize, child: usize, leaf: usize },
    PanelBack,
    PanelSelect { index: usize },
    PanelAdvanced { enabled: bool },
    Select { tab: usize, child: Option<usize> },
    Maintenance,
    Onboarding,
    AboutLink(AboutLink),
    Header(HeaderAction),
    Dialog { id: String, key: String },
    DevPatches,
    Tracker(TrackerAction),
    BrowseMaps(crate::ui::workshop::BrowseMapsAction),
    Arena(crate::ui::workshop::background_changer::ArenaAction),
    /// `message` is the action as the page sent it, for sending it again.
    Manage { action: ManageAction, message: serde_json::Value },
    Swapper(SwapperAction),
    Console(ConsoleAction),
    ReplayUpload(ReplayUploadAction),
    BotDetection(BotDetectionAction),
    RocketCreate(RocketMessage),
}

/// What the Rocket Create page sends to Hebnix (see rocket-create.js).
#[derive(serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RocketMessage {
    Ready,
    List,
    /// A finished Hebnix ZIP, base64 encoded.
    Save { name: String, data: String },
    OpenInstalled { id: String },
    OpenSystem,
}

pub const ROCKET_CREATE_URL: &str = "https://create.hebnix.com/";

#[derive(serde::Serialize, PartialEq, Eq)]
pub struct About {
    pub version: String,
    pub maintenance: String,
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HeaderPanel {
    Settings,
    Actions,
    Notifications,
    Network,
}

impl HeaderPanel {
    fn height(self, action_count: usize) -> f32 {
        match self {
            Self::Actions => HEADER_HEIGHT + 14.0 + 36.0 * action_count as f32,
            Self::Notifications => 382.0,
            Self::Network => 560.0,
            Self::Settings => 250.0,
        }
    }

    fn width(self, action_width: u16) -> f32 {
        match self {
            Self::Actions => f32::from(action_width),
            Self::Notifications => 360.0,
            Self::Network => 400.0,
            Self::Settings => 360.0,
        }
    }
}

#[derive(serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HeaderAction {
    Panel {
        panel: Option<HeaderPanel>,
        #[serde(default)]
        action_inset: u16,
        #[serde(default = "default_action_width")]
        action_width: u16,
    },
    ActionAnchor {
        inset: u16,
        width: u16,
    },
    Run {
        action: crate::config::ActionButtonAction,
    },
    OwnedAccount { account: String },
    TrackerAccount { account: String },
    RefreshSave,
    OwnedOnly { enabled: bool },
    LaunchWithoutEac { enabled: bool },
    MoreSettings,
    ClearNotifications,
    Network {
        action: crate::web_actions::NetworkWebAction,
    },
}

#[derive(serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ManageAction {
    ThemeEditor { theme: String, key: String, #[serde(default)] path: Vec<String>, #[serde(default)] value: serde_json::Value },
    SpawnedItems { key: String, id: Option<String>, #[serde(default)] scope: String },
    SpawnedPreviews { ids: Vec<String> },
    MenuTextures { key: String, value: serde_json::Value },
    StartupMusic { key: String, value: serde_json::Value },
    CustomRadio { key: String, value: serde_json::Value },
    UpkHistory { key: String, index: Option<usize>, value: serde_json::Value },
    Anthem { key: String, id: Option<String>, value: serde_json::Value },
    ItemArtwork { key: String, value: serde_json::Value },
    StudioDecal { key: String, id: Option<String>, value: serde_json::Value },
    Maintenance { key: String, enabled: Option<bool> },
    StudioCustomPage { index: usize },
    StudioAsset { key: String, id: Option<String> },
    StudioAssetPreviews { ids: Vec<String> },
    GameColours { settings: Option<crate::patcher::colours::ColourSettings>, restore: bool },
    BallAppearance { key: String, value: serde_json::Value },
    WheelSelect { index: usize },
    WheelApply { settings: Option<crate::patcher::wheel_alignment::Settings>, remove: Option<String> },
    LiveCosmetics { settings: crate::patcher::live_cosmetics::Settings },
    BagBinding { clear: bool },
    BannerBorder { key: String, value: serde_json::Value },
    MenuMap { action: crate::ui::workshop::WebMapAction },
    Multiplayer { action: crate::ui::workshop::MultiplayerAction },
    Titles { action: TitlesAction },
    PluginSettingsSelect { id: String },
    PluginSettingsInput { plugin: String, id: String, value: serde_json::Value },
    PluginSettingsExpand { plugin: String, id: String, open: bool },
    PluginSettingsInstalled,
    ReplayLibrary { action: crate::web_actions::ReplayWebAction },
    ReplayTraining { action: crate::web_actions::ReplayTrainingAction },
    DollyCam { action: crate::web_actions::DollyCamAction },
    StudioRestore { kind: Option<String>, target: Option<String> },
    GameMod { id: String, key: String, value: serde_json::Value },
    AddMaps { action: crate::ui::workshop::AddMapsAction },
    Files { key: String, value: Option<String> },
    LaunchSetup { key: String, draft: Option<crate::config::RlLaunchCfg>, candidate: Option<usize> },
    Appearance { key: String, value: serde_json::Value },
    SystemToggle { key: String, enabled: bool },
    SystemFps { fps: u32 },
    SystemCommand { key: String },
    SystemBackups { key: String },
    SpeedItems { enabled: bool },
    SpeedChoose,
    SpeedRun { speed: f32, restore: bool },
    StudioAppearancePage { index: usize },
    GoalExplosion { volume: bool, value: f32, restore: bool },
    DiscordOption { key: String, enabled: bool },
    DiscordMessage { message: String },
    DiscordLink { code: String },
    Preset { action: PresetAction },
    WorkshopMenu { action: crate::ui::workshop::ingame_menu::WebMenuAction },
    ProfilePicture { key: String, value: serde_json::Value },
    PlayerRank { id: i32, enabled: Option<bool>, rank: Option<i32>, division: Option<u8>, mmr: Option<String> },
    PlayerRankApply { restore: bool },
    Loadouts { action: crate::ui::loadouts::web::WebAction },
    LoadoutsReloadCatalogs,
    FreeplayToggle { enabled: bool },
    FreeplayPick { index: usize, value: usize },
    FreeplayReset,
    FreeplayGoalBlock { value: usize },
    FreeplayGoalMarker { value: bool },
    FreeplayTraining { action: crate::ui::workshop::freeplay::TrainingAction },
    PlayerName { name: String, commit: bool },
    PlayerNameEnabled { enabled: bool },
    /// The text friends see under your name in the game's friends list.
    FriendStatus { status: crate::patcher::live_cosmetics::FriendStatus },
    FriendNamesEnabled { enabled: bool },
    FriendName { id: String, enabled: Option<bool>, name: Option<String> },
    RevertFriendNames,
    Scoreboard { key: String, value: serde_json::Value },
    ActionButtonVisibility { enabled: bool },
    ActionButtonToggle { running: bool, index: usize, enabled: bool },
    ActionButtonMove { running: bool, from: usize, to: usize },
    PluginPreviews { ids: Vec<String> },
    OverlayMove { id: String, step: i8 },
    OverlayTarget { id: String, target: crate::config::OverlayTarget },
    PluginToggle {
        id: String,
        enabled: bool,
    },
    PluginSettings {
        id: String,
    },
    PluginDelete {
        id: String,
    },
    PluginInstall {
        id: String,
    },
    PluginCommand {
        key: String,
    },
}

impl ManageAction {
    pub fn is_dashboard_feature_action(&self) -> bool {
        matches!(self, Self::Appearance { key, value } if value.is_boolean() && matches!(key.as_str(),
            "live_cosmetics" | "remove_on_close" | "feature_profile" | "feature_workshop" | "feature_replays" | "feature_ranks"))
    }
}

#[derive(serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TitlesAction {
    Spawn { ids: Vec<String>, scope: String },
    SpawnCustom { text: String, rgb: [u8; 3], glow: Option<[u8; 3]>, scope: String },
    Reload,
    Account { id: Option<String> },
    Owned { enabled: bool },
    Copy { id: String },
    Text { text: String },
    Colour { glow: bool, rgb: [u8; 3] },
    Glow { enabled: bool },
    Target { id: Option<String> },
    Save,
    Edit { index: usize },
    Remove { index: usize },
    Apply,
    Restore { key: String },
    Admin,
}

#[derive(serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PresetAction {
    Capture { name: String, patches: bool },
    Refresh,
    ImportFile,
    Select { index: usize },
    Apply,
    Edit,
    Delete,
    Draft { name: String, patches: bool },
    RemoveSwap { index: usize },
    RemovePatch { kind: String, key: Option<String> },
    Save,
    Cancel,
    RemoveMissing,
    IgnoreMissing,
    ShowKey,
    ImportKey { key: String },
}

#[derive(serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TrackerAction {
    Select { id: i64 },
}

#[derive(serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SwapperAction {
    Spawn { sources: Vec<String>, paint: usize, #[serde(default)] quality: Option<String>, scope: String },
    Category {
        index: usize,
    },
    Reload,
    Inventory {
        account: Option<String>,
    },
    Apply {
        swap: crate::swapper::WebSwap,
    },
    Restore {
        key: Option<String>,
    },
    Infinium {
        bakkes: bool,
    },
    Previews {
        category: Option<usize>,
        ids: Vec<String>,
    },
}

#[derive(serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ConsoleAction {
    Draft { value: String },
    HistoryDraft { value: String },
    Submit { value: String },
}

#[derive(serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ReplayUploadAction {
    Enable { value: bool },
    SaveLocally { value: bool },
    UploadEnabled { value: bool },
    ApiKey { value: String },
    NamingTemplate { value: String },
    Visibility { value: String },
    GroupId { value: String },
    FiftyfiftyEnabled { value: bool },
    FiftyfiftyApiKey { value: String },
    FiftyfiftyGroupId { value: String },
    DebugLogging { value: bool },
    Check,
    Open { guid: String },
    OpenFiftyfifty { guid: String },
}

#[derive(serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum BotDetectionAction {
    Enable { value: bool },
    CaptureHotkey,
    ClearHotkey,
    OpenPicker,
    ClosePicker,
    Analyze { path: String },
    Remove { id: String },
    Retry { id: String },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ContentPage {
    About,
    Tracker,
    LiveMatch,
    BrowseMaps,
    Arena,
    Manage,
    Swapper,
    Console,
    ReplayUpload,
    BotDetection,
}

impl ContentPage {
    fn url(self) -> &'static str {
        match self {
            Self::About => ABOUT_URL,
            Self::Tracker => TRACKER_URL,
            Self::LiveMatch => LIVE_MATCH_URL,
            Self::BrowseMaps => BROWSE_MAPS_URL,
            Self::Arena => ARENA_URL,
            Self::Manage => MANAGE_URL,
            Self::Swapper => SWAPPER_URL,
            Self::Console => CONSOLE_URL,
            Self::ReplayUpload => REPLAY_URL,
            Self::BotDetection => BOT_URL,
        }
    }

    fn update_function(self) -> &'static str {
        match self {
            Self::About => "showAbout",
            Self::Tracker => "showTracker",
            Self::LiveMatch => "showLiveMatch",
            Self::BrowseMaps => "showBrowseMaps",
            Self::Arena => "showArenaEditor",
            Self::Manage => "showManager",
            Self::Swapper => "showSwapper",
            Self::Console => "showConsole",
            Self::ReplayUpload => "showReplayUpload",
            Self::BotDetection => "showBotDetection",
        }
    }
}

#[cfg(windows)]
struct ContentView {
    page: ContentPage,
    surface: WebSurface,
}

#[cfg(windows)]
type TabSelection = (usize, Option<usize>, Option<usize>);

#[cfg(windows)]
struct WebSurface {
    webview: WebView,
    ready: bool,
    shown: bool,
    bounds: Option<Rect>,
    parent_position: Option<egui::Pos2>,
    data: Option<String>,
    theme: Option<String>,
    wait_for_paint: bool,
    revision: u64,
    painted: u64,
    /// When the current revision was handed to the page. If the page never reports it
    /// prepared (a script error, a lost message), it is shown anyway after a moment
    /// rather than leaving the tab blank.
    prepared_at: Option<std::time::Instant>,
}

/// Rocket Create (create.hebnix.com), shown over the workspace in place of a content page.
#[cfg(windows)]
struct RocketView {
    webview: WebView,
    shown: bool,
    bounds: Option<Rect>,
    /// The theme the page was last given; None until it says it is ready for one.
    theme: Option<String>,
}

#[cfg(windows)]
impl RocketView {
    fn hide(&mut self) {
        if self.shown {
            self.shown = false;
            if let Err(error) = self.webview.set_visible(false) {
                tracing::warn!(%error, "could not hide Rocket Create");
            }
        }
    }
}

#[cfg(windows)]
pub struct Navigation {
    // None when egui draws the sidebar and header
    webview: Option<WebView>,
    rocket: Option<RocketView>,
    rocket_tried: bool,
    rocket_messages: crossbeam_channel::Receiver<String>,
    rocket_sender: crossbeam_channel::Sender<String>,
    pub egui_shell: bool,
    messages: crossbeam_channel::Receiver<String>,
    shown: bool,
    ready: bool,
    selected: Option<TabSelection>,
    content_selection: Option<TabSelection>,
    size: Option<PhysicalSize<u32>>,
    content: Option<ContentView>,
    cached_content: Vec<ContentView>,
    header: Option<WebSurface>,
    dialog: Option<WebSurface>,
    pub header_panel: Option<HeaderPanel>,
    pub action_inset: u16,
    pub action_width: u16,
    workspace: Option<egui::Rect>,
    header_region: Option<(i32, i32, i32, i32, i32)>,
    theme: String,
    sidebar_theme: String,
    // pages and the dialog are built on first use, each WebView2 costs ~90ms at startup
    parent: ParentWindow,
    ctx: egui::Context,
    sender: crossbeam_channel::Sender<String>,
    navigation_script: String,
    dialog_tried: bool,
}

/// the main window's HWND, kept so views can be built after startup
#[cfg(windows)]
struct ParentWindow(std::num::NonZeroIsize);

#[cfg(windows)]
impl raw_window_handle::HasWindowHandle for ParentWindow {
    fn window_handle(&self) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
        let handle = raw_window_handle::Win32WindowHandle::new(self.0);
        Ok(unsafe { raw_window_handle::WindowHandle::borrow_raw(raw_window_handle::RawWindowHandle::Win32(handle)) })
    }
}

#[cfg(windows)]
impl Navigation {
    pub fn new(cc: &eframe::CreationContext<'_>, tabs: &[TabLabels], egui_shell: bool) -> wry::Result<Self> {
        SEE_THROUGH_PAGES.store(egui_shell, std::sync::atomic::Ordering::Relaxed);
        let labels = serde_json::to_string(tabs).expect("tab labels are serializable");
        let script =
            include_str!("../../../hebnix-app/ui/navigation.js").replace("/*TABS*/[]", &labels.replace('<', "\\u003c"));
        let (sender, messages) = crossbeam_channel::unbounded();
        let parent = match raw_window_handle::HasWindowHandle::window_handle(cc)?.as_raw() {
            raw_window_handle::RawWindowHandle::Win32(handle) => ParentWindow(handle.hwnd),
            _ => return Err(raw_window_handle::HandleError::NotSupported.into()),
        };
        let ctx = cc.egui_ctx.clone();
        let (webview, content, header) = if egui_shell {
            (None, None, None)
        } else {
            let webview = Self::build_view(cc, &ctx, PAGE, script.clone(), sender.clone())?;
            let content =
                Self::optional_surface(cc, &ctx, ABOUT_PAGE, sender.clone()).map(|mut surface| { surface.wait_for_paint = true; ContentView {
                    page: ContentPage::About,
                    surface,
                }});
            let header = Self::optional_surface(cc, &ctx, HEADER_PAGE, sender.clone());
            (Some(webview), content, header)
        };
        let (rocket_sender, rocket_messages) = crossbeam_channel::unbounded();
        Ok(Self {
            webview,
            rocket: None,
            rocket_tried: false,
            rocket_messages,
            rocket_sender,
            egui_shell,
            messages,
            shown: false,
            ready: false,
            selected: None,
            content_selection: None,
            size: None,
            content,
            cached_content: Vec::new(),
            header,
            dialog: None,
            header_panel: None,
            action_inset: 0,
            action_width: default_action_width(),
            workspace: None,
            header_region: None,
            theme: "null".into(),
            sidebar_theme: String::new(),
            parent,
            ctx,
            sender,
            navigation_script: script,
            dialog_tried: false,
        })
    }

    /// Swap between the full Wry shell and the egui shell without restarting.
    /// Content views are rebuilt because their transparency is fixed when the
    /// underlying WebView2 surface is created.
    pub fn set_egui_shell(&mut self, egui_shell: bool) -> wry::Result<()> {
        if self.egui_shell == egui_shell { return Ok(()); }
        self.rebuild(egui_shell)
    }

    /// The sidebar's tabs differ by edition. They are baked into the sidebar page,
    /// so a new edition rebuilds it. The egui shell reads its tabs live.
    pub fn set_tabs(&mut self, tabs: &[TabLabels]) -> wry::Result<()> {
        let labels = serde_json::to_string(tabs).expect("tab labels are serializable");
        self.navigation_script =
            include_str!("../../../hebnix-app/ui/navigation.js").replace("/*TABS*/[]", &labels.replace('<', "\\u003c"));
        if self.egui_shell { return Ok(()); }
        self.rebuild(false)
    }

    fn rebuild(&mut self, egui_shell: bool) -> wry::Result<()> {
        self.hide();
        // Messages from discarded controllers must not mark the new pages ready.
        while self.messages.try_recv().is_ok() {}
        SEE_THROUGH_PAGES.store(egui_shell, std::sync::atomic::Ordering::Relaxed);
        self.content = None;
        self.cached_content.clear();
        self.dialog = None;
        self.dialog_tried = false;
        self.webview = None;
        self.header = None;
        if !egui_shell {
            self.webview = Some(Self::build_view(
                &self.parent, &self.ctx, PAGE, self.navigation_script.clone(), self.sender.clone())?);
            self.content = Self::optional_surface(&self.parent, &self.ctx, ABOUT_PAGE, self.sender.clone())
                .map(|mut surface| { surface.wait_for_paint = true; ContentView { page: ContentPage::About, surface } });
            self.header = Self::optional_surface(&self.parent, &self.ctx, HEADER_PAGE, self.sender.clone());
        }
        self.egui_shell = egui_shell;
        self.shown = false;
        self.ready = false;
        self.selected = None;
        self.content_selection = None;
        self.size = None;
        self.workspace = None;
        self.header_region = None;
        self.sidebar_theme.clear();
        Ok(())
    }

    fn optional_surface(
        parent: &impl raw_window_handle::HasWindowHandle,
        ctx: &egui::Context,
        page: &'static str,
        sender: crossbeam_channel::Sender<String>,
    ) -> Option<WebSurface> {
        match Self::build_view(parent, ctx, page, String::new(), sender) {
            Ok(webview) => Some(WebSurface {
                webview,
                ready: false,
                shown: false,
                bounds: None,
                parent_position: None,
                data: None,
                theme: None,
                wait_for_paint: false,
                revision: 0,
                painted: 0,
                prepared_at: None,
            }),
            Err(error) => {
                tracing::warn!(%error, page, "could not initialize the Modern UI web view");
                None
            }
        }
    }

    pub fn build_view(
        parent: &impl raw_window_handle::HasWindowHandle,
        ctx: &egui::Context,
        page: &'static str,
        script: String,
        sender: crossbeam_channel::Sender<String>,
    ) -> wry::Result<WebView> {
        let browser_page = page.replacen("hebnix-ui://", "https://hebnix-ui.", 1);
        let ctx = ctx.clone();
        WebViewBuilder::new()
            .with_visible(false)
            .with_background_color(if page == DIALOG_PAGE || SEE_THROUGH_PAGES.load(std::sync::atomic::Ordering::Relaxed) { (0, 0, 0, 0) } else { (16, 20, 29, 255) })
            .with_transparent(page == DIALOG_PAGE || SEE_THROUGH_PAGES.load(std::sync::atomic::Ordering::Relaxed))
            .with_hotkeys_zoom(false)
            .with_browser_accelerator_keys(false)
            .with_default_context_menus(false)
            .with_initialization_script(if matches!(page, HEADER_PAGE | DIALOG_PAGE) {
                ""
            } else {
                r#"document.addEventListener("pointerdown", () => window.ipc.postMessage('{"type":"dismiss_header"}'));"#
            })
            // the webviews take the keys egui would see, so forward the onboarding shortcut
            .with_initialization_script(r#"document.addEventListener("keydown", event => {
  if (event.ctrlKey && event.altKey && event.shiftKey && event.code === "KeyO" && !event.repeat) {
    event.preventDefault();
    window.ipc.postMessage('{"type":"onboarding"}');
  }
}, true);"#)
            // and the Dev patches code: Ctrl + up, up, down, down, left, right, left, right
            .with_initialization_script(r#"(() => {
  const code = ["ArrowUp", "ArrowUp", "ArrowDown", "ArrowDown", "ArrowLeft", "ArrowRight", "ArrowLeft", "ArrowRight"];
  let step = 0;
  document.addEventListener("keydown", event => {
    if (!event.ctrlKey || event.repeat || event.key === "Control") return;
    // a repeated Up keeps the progress of "up, up"
    step = event.key === code[step] ? step + 1 : event.key === "ArrowUp" ? Math.min(Math.max(step, 1), 2) : 0;
    if (step === code.length) {
      step = 0;
      window.ipc.postMessage('{"type":"dev_patches"}');
    }
  }, true);
})();"#)
            .with_initialization_script(include_str!("../../../hebnix-app/ui/controller.js"))
            .with_initialization_script(include_str!("../../../hebnix-app/ui/colour-picker.js"))
            .with_initialization_script(include_str!("../../../hebnix-app/ui/preview-requests.js"))
            .with_https_scheme(true)
            .with_custom_protocol(SCHEME.into(), {
                let font_ctx = ctx.clone();
                move |_, request| {
                if request.method() == Method::GET && let Some(hash) = request.uri().path().strip_prefix("/thumbnail/") {
                    return match crate::image_cache::web_image(hash) {
                        Some((mime, bytes)) => Response::builder().header(CONTENT_TYPE, mime)
                            .header("Cache-Control", "no-store").body(Cow::Owned(bytes)),
                        None => Response::builder().status(StatusCode::NOT_FOUND).body(Cow::Borrowed(&[][..])),
                    }.expect("thumbnail response");
                }
                let asset: Option<(&str, Cow<'static, [u8]>)> =
                    match (request.method(), request.uri().path()) {
                        (&Method::GET, "/index.html") => Some((
                            "text/html; charset=utf-8",
                            web_file!("index.html"),
                        )),
                        (&Method::GET, "/bootstrap.min.css") => Some((
                            "text/css; charset=utf-8",
                            web_file!("bootstrap.min.css"),
                        )),
                        (&Method::GET, "/styles.css") => Some((
                            "text/css; charset=utf-8",
                            web_file!("styles.css"),
                        )),
                        (&Method::GET, "/about.html") => Some((
                            "text/html; charset=utf-8",
                            web_file!("about.html"),
                        )),
                        (&Method::GET, "/about.js") => Some((
                            "text/javascript; charset=utf-8",
                            web_file!("about.js"),
                        )),
                        (&Method::GET, "/replay-upload.html") => Some((
                            "text/html; charset=utf-8",
                            web_file!("replay-upload.html"),
                        )),
                        (&Method::GET, "/replay-upload.js") => Some((
                            "text/javascript; charset=utf-8",
                            web_file!("replay-upload.js"),
                        )),
                        (&Method::GET, "/bot-detection.html") => Some((
                            "text/html; charset=utf-8",
                            web_file!("bot-detection.html"),
                        )),
                        (&Method::GET, "/bot-detection.js") => Some((
                            "text/javascript; charset=utf-8",
                            web_file!("bot-detection.js"),
                        )),
                        (&Method::GET, "/console.html") => Some((
                            "text/html; charset=utf-8",
                            web_file!("console.html"),
                        )),
                        (&Method::GET, "/console.js") => Some((
                            "text/javascript; charset=utf-8",
                            web_file!("console.js"),
                        )),
                        (&Method::GET, "/swapper.html") => Some((
                            "text/html; charset=utf-8",
                            web_file!("swapper.html"),
                        )),
                        (&Method::GET, "/swapper.js") => Some((
                            "text/javascript; charset=utf-8",
                            web_file!("swapper.js"),
                        )),
                        (&Method::GET, "/header.html") => Some((
                            "text/html; charset=utf-8",
                            web_file!("header.html"),
                        )),
                        (&Method::GET, "/header.js") => Some((
                            "text/javascript; charset=utf-8",
                            web_file!("header.js"),
                        )),
                        (&Method::GET, "/dialog.html") => Some((
                            "text/html; charset=utf-8", web_file!("dialog.html"),
                        )),
                        (&Method::GET, "/dialog.js") => Some((
                            "text/javascript; charset=utf-8", web_file!("dialog.js"),
                        )),
                        (&Method::GET, "/tracker.html") => Some((
                            "text/html; charset=utf-8",
                            web_file!("tracker.html"),
                        )),
                        (&Method::GET, "/tracker.js") => Some((
                            "text/javascript; charset=utf-8",
                            web_file!("tracker.js"),
                        )),
                        (&Method::GET, "/live-match.html") => Some((
                            "text/html; charset=utf-8",
                            web_file!("live-match.html"),
                        )),
                        (&Method::GET, "/live-match.js") => Some((
                            "text/javascript; charset=utf-8",
                            web_file!("live-match.js"),
                        )),
                        (&Method::GET, "/browse-maps.html") => Some((
                            "text/html; charset=utf-8",
                            web_file!("browse-maps.html"),
                        )),
                        (&Method::GET, "/browse-maps.js") => Some((
                            "text/javascript; charset=utf-8",
                            web_file!("browse-maps.js"),
                        )),
                        (&Method::GET, "/tracker-logo.png") => Some((
                            "image/png",
                            Cow::Borrowed(include_bytes!("../../../hebnix-app/assets/hebnix.png")),
                        )),
                        (&Method::GET, "/network-globe.svg") => Some((
                            "image/svg+xml",
                            Cow::Borrowed(include_bytes!("../../../hebnix-app/assets/network-globe.svg")),
                        )),
                        (&Method::GET, "/notification-bell.svg") => Some((
                            "image/svg+xml",
                            Cow::Borrowed(include_bytes!("../../../hebnix-app/assets/notification-bell.svg")),
                        )),
                        (&Method::GET, "/arena-editor.html") => Some((
                            "text/html; charset=utf-8", web_file!("arena-editor.html"),
                        )),
                        (&Method::GET, "/arena-editor.js") => Some((
                            "text/javascript; charset=utf-8", web_file!("arena-editor.js"),
                        )),
                        (&Method::GET, "/manage.html") => Some((
                            "text/html; charset=utf-8", web_file!("manage.html"),
                        )),
                        (&Method::GET, "/patch-progress.js") => Some((
                            "text/javascript; charset=utf-8", web_file!("patch-progress.js"),
                        )),
                        (&Method::GET, "/selection.js") => Some((
                            "text/javascript; charset=utf-8", web_file!("selection.js"),
                        )),
                        (&Method::GET, "/manage.js") => Some((
                            "text/javascript; charset=utf-8", web_file!("manage.js"),
                        )),
                        (&Method::GET, "/theme-font") => crate::theme::web_font(&font_ctx).and_then(|font| font.bytes)
                            .map(|bytes| ("font/ttf", Cow::Owned(bytes.as_ref().clone()))),
                        (&Method::GET, "/theme-background") => crate::theme::presentation(&font_ctx)
                            .and_then(|theme| theme.web_background().map(|(_, mime, bytes)| (mime, Cow::Owned(bytes.to_vec())))),
                        (&Method::GET, "/navigation.js") => Some((
                            "text/javascript; charset=utf-8",
                            Cow::Owned(script.as_bytes().to_vec()),
                        )),
                        (&Method::GET, path) => rank_asset(path),
                        _ => None,
                    };
                match asset {
                    Some((mime, bytes)) => {
                        let bytes = if mime.starts_with("text/html") {
                            Cow::Owned(String::from_utf8_lossy(&bytes).replace("default-src 'none';", "default-src 'none'; font-src 'self';").into_bytes())
                        } else { bytes };
                        Response::builder().header(CONTENT_TYPE, mime).header("Cache-Control", "no-store").body(bytes)
                    }
                    None => Response::builder()
                        .status(StatusCode::NOT_FOUND)
                        .body(Cow::<[u8]>::Borrowed(&[])),
                }
                .expect("static asset response")
            }})
            .with_navigation_handler(move |url| {
                if matches!(page, PAGE | HEADER_PAGE | DIALOG_PAGE) {
                    url == page || url == browser_page
                } else {
                    matches!(
                        url.as_str(),
                        ABOUT_PAGE
                            | ABOUT_URL
                            | REPLAY_PAGE
                            | REPLAY_URL
                            | BOT_PAGE
                            | BOT_URL
                            | CONSOLE_PAGE
                            | CONSOLE_URL
                            | SWAPPER_PAGE
                            | SWAPPER_URL
                            | TRACKER_PAGE
                            | TRACKER_URL
                            | LIVE_MATCH_URL
                            | ARENA_URL | MANAGE_URL
                            | PLUGIN_WINDOW_PAGE
                            | BROWSE_MAPS_URL
                    )
                }
            })
            .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
            .with_ipc_handler(move |message| {
                if sender.send(message.into_body()).is_ok() {
                    ctx.request_repaint();
                }
            })
            .with_url(page)
            .build_as_child(parent)
    }

    fn build_rocket(
        parent: &impl raw_window_handle::HasWindowHandle,
        ctx: &egui::Context,
        sender: crossbeam_channel::Sender<String>,
    ) -> wry::Result<WebView> {
        let ctx = ctx.clone();
        let own_origin = |url: &str| url == "about:blank" || url.starts_with(ROCKET_CREATE_URL) || url.starts_with("blob:https://create.hebnix.com/");
        WebViewBuilder::new()
            .with_visible(false)
            .with_background_color((16, 20, 29, 255))
            .with_hotkeys_zoom(false)
            .with_browser_accelerator_keys(false)
            .with_initialization_script(include_str!("../../../hebnix-app/ui/rocket-create.js"))
            .with_https_scheme(true)
            // the page can reach Hebnix through ipc, so it must stay on its own site
            .with_navigation_handler(move |url| own_origin(&url))
            .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
            .with_ipc_handler(move |message| {
                if message.uri().host() == Some("create.hebnix.com") && sender.send(message.into_body()).is_ok() {
                    ctx.request_repaint();
                }
            })
            .with_url(ROCKET_CREATE_URL)
            .build_as_child(parent)
    }

    /// Shows Rocket Create over the workspace. The view is built on first use and then kept,
    /// so the editor keeps its state while the user visits other pages.
    pub fn show_rocket_create(&mut self, ui: &egui::Ui) -> wry::Result<bool> {
        for content in self.content.iter_mut().chain(self.cached_content.iter_mut()) { content.surface.hide(); }
        if self.rocket.is_none() && !self.rocket_tried {
            self.rocket_tried = true;
            match Self::build_rocket(&self.parent, &self.ctx, self.rocket_sender.clone()) {
                Ok(webview) => self.rocket = Some(RocketView { webview, shown: false, bounds: None, theme: None }),
                Err(error) => tracing::warn!(%error, "could not initialize Rocket Create"),
            }
        }
        let Some(rocket) = &mut self.rocket else { return Ok(false) };
        let rect = self.workspace.unwrap_or_else(|| ui.available_rect_before_wrap());
        let scale = ui.ctx().pixels_per_point();
        let bounds = Rect {
            position: PhysicalPosition::new((rect.min.x * scale).round() as i32, (rect.min.y * scale).round() as i32).into(),
            size: PhysicalSize::new((rect.width() * scale).round() as u32, (rect.height() * scale).round() as u32).into(),
        };
        if rocket.bounds != Some(bounds) {
            rocket.webview.set_bounds(bounds)?;
            rocket.bounds = Some(bounds);
        }
        if rocket.theme.as_ref().is_some_and(|theme| *theme != self.theme) {
            rocket.webview.evaluate_script(&format!("window.__hebnix?.setTheme({})", self.theme))?;
            rocket.theme = Some(self.theme.clone());
        }
        if !rocket.shown {
            rocket.webview.set_visible(true)?;
            rocket.shown = true;
        }
        Ok(true)
    }

    pub fn rocket_eval(&self, script: &str) {
        if let Some(rocket) = &self.rocket && let Err(error) = rocket.webview.evaluate_script(script) {
            tracing::debug!(%error, "could not reach Rocket Create");
        }
    }

    pub fn take_actions(&mut self) -> Vec<Action> {
        let mut actions = Vec::new();
        while let Ok(message) = self.rocket_messages.try_recv() {
            if let Ok(message) = serde_json::from_str(&message) {
                // a freshly loaded page needs the theme again
                if matches!(message, RocketMessage::Ready) && let Some(rocket) = &mut self.rocket {
                    rocket.theme = Some(String::new());
                }
                actions.push(Action::RocketCreate(message));
            }
        }
        while let Ok(message) = self.messages.try_recv() {
            match serde_json::from_str(&message) {
                Ok(NavigationMessage::Nested { tab, child, leaf }) if self.shown => actions.push(Action::Nested { tab, child, leaf }),
                Ok(NavigationMessage::PanelBack) => actions.push(Action::PanelBack),
                Ok(NavigationMessage::PanelSelect { index }) if self.content_visible(ContentPage::Manage) => actions.push(Action::PanelSelect { index }),
                Ok(NavigationMessage::PanelAdvanced { enabled }) if self.content_visible(ContentPage::Manage) => actions.push(Action::PanelAdvanced { enabled }),
                Ok(NavigationMessage::DialogReady) => {
                    if let Some(dialog) = &mut self.dialog { dialog.ready = true; }
                }
                Ok(NavigationMessage::Dialog { id, key }) if self.dialog.as_ref().is_some_and(|dialog| dialog.shown) => {
                    actions.push(Action::Dialog { id, key });
                }
                Ok(NavigationMessage::DevPatches) => actions.push(Action::DevPatches),
                Ok(NavigationMessage::Ready) => {
                    if !self.ready {
                        tracing::info!("Modern UI web navigation loaded");
                    }
                    self.ready = true;
                    self.selected = None;
                }
                Ok(NavigationMessage::HeaderReady) => {
                    if let Some(header) = &mut self.header {
                        header.ready = true;
                        header.data = None;
                    }
                }
                Ok(NavigationMessage::DismissHeader) => self.header_panel = None,
                Ok(NavigationMessage::Header { action })
                    if self.header.as_ref().is_some_and(|header| header.shown) =>
                {
                    actions.push(Action::Header(action));
                }
                Ok(NavigationMessage::ContentPrepared { url, revision }) => {
                    for content in self.content.iter_mut().chain(self.cached_content.iter_mut()) {
                        if content.page.url() == url && content.surface.revision == revision { content.surface.painted = revision; }
                    }
                }
                Ok(NavigationMessage::TrackerReady) => self.content_ready(ContentPage::Tracker),
                Ok(NavigationMessage::LiveMatchReady) => self.content_ready(ContentPage::LiveMatch),
                Ok(NavigationMessage::ManageReady) => self.content_ready(ContentPage::Manage),
                Ok(NavigationMessage::Manage { action })
                    if self.content_visible(ContentPage::Manage) || (self.content_visible(ContentPage::LiveMatch)
                        && action.is_dashboard_feature_action()) =>
                {
                    if let Some(content) = &mut self.content {
                        content.surface.data = None;
                    }
                    let message = serde_json::from_str::<serde_json::Value>(&message)
                        .map(|mut message| message["action"].take())
                        .unwrap_or_default();
                    actions.push(Action::Manage { action, message });
                }
                Ok(NavigationMessage::ArenaReady) => self.content_ready(ContentPage::Arena),
                Ok(NavigationMessage::Arena { action })
                    if self.content_visible(ContentPage::Arena) =>
                {
                    actions.push(Action::Arena(action));
                }
                Ok(NavigationMessage::BrowseMapsReady) => {
                    self.content_ready(ContentPage::BrowseMaps)
                }
                Ok(NavigationMessage::BrowseMaps { action })
                    if self.content_visible(ContentPage::BrowseMaps) =>
                {
                    actions.push(Action::BrowseMaps(action));
                }
                Ok(NavigationMessage::Tracker { action })
                    if self.content_visible(ContentPage::Tracker) =>
                {
                    actions.push(Action::Tracker(action));
                }
                Ok(NavigationMessage::ConsoleReady) => self.content_ready(ContentPage::Console),
                Ok(NavigationMessage::Console { action })
                    if self.content_visible(ContentPage::Console) =>
                {
                    actions.push(Action::Console(action));
                }
                Ok(NavigationMessage::SwapperReady) => self.content_ready(ContentPage::Swapper),
                Ok(NavigationMessage::Swapper { action })
                    if self.content_visible(ContentPage::Swapper) =>
                {
                    actions.push(Action::Swapper(action));
                }
                Ok(NavigationMessage::AboutReady) => self.content_ready(ContentPage::About),
                Ok(NavigationMessage::ReplayUploadReady) => {
                    self.content_ready(ContentPage::ReplayUpload)
                }
                Ok(NavigationMessage::BotDetectionReady) => {
                    self.content_ready(ContentPage::BotDetection)
                }
                Ok(NavigationMessage::BotDetection { action })
                    if self.content_visible(ContentPage::BotDetection) =>
                {
                    if let Some(content) = &mut self.content {
                        content.surface.data = None;
                    }
                    actions.push(Action::BotDetection(action));
                }
                Ok(NavigationMessage::Select { tab, child }) if self.shown => {
                    actions.push(Action::Select { tab, child });
                }
                Ok(NavigationMessage::Maintenance) if self.content_visible(ContentPage::About) => {
                    actions.push(Action::Maintenance);
                }
                Ok(NavigationMessage::Onboarding) => actions.push(Action::Onboarding),
                Ok(NavigationMessage::AboutLink { link })
                    if self.content_visible(ContentPage::About) =>
                {
                    actions.push(Action::AboutLink(link));
                }
                Ok(NavigationMessage::ReplayUpload { action })
                    if self.content_visible(ContentPage::ReplayUpload) =>
                {
                    if let Some(content) = &mut self.content {
                        content.surface.data = None;
                    }
                    actions.push(Action::ReplayUpload(action));
                }
                _ => {}
            }
        }
        actions
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        selected: TabSelection,
    ) -> wry::Result<()> {
        let Some(webview) = &self.webview else {
            return Ok(());
        };
        let scale = ctx.pixels_per_point();
        let height = ctx.input(|input| {
            input
                .viewport()
                .inner_rect
                .unwrap_or(input.viewport_rect())
                .height()
        });
        let size = PhysicalSize::new(
            (SIDEBAR_WIDTH * scale).round() as u32,
            (height * scale).round() as u32,
        );
        if self.size != Some(size) {
            webview.set_bounds(Rect {
                position: PhysicalPosition::new(0, 0).into(),
                size: size.into(),
            })?;
            self.size = Some(size);
        }
        if self.ready && self.selected != Some(selected) {
            let (tab, child, leaf) = selected;
            let child = child.map_or_else(|| "null".to_owned(), |index| index.to_string());
            let leaf = leaf.map_or_else(|| "null".to_owned(), |index| index.to_string());
            webview
                .evaluate_script(&format!("window.selectHebnixTab({tab}, {child}, {leaf})"))?;
            self.selected = Some(selected);
        }
        if self.ready && self.sidebar_theme != self.theme {
            webview.evaluate_script(&format!("window.applyHebnixTheme({})", self.theme))?;
            self.sidebar_theme.clone_from(&self.theme);
        }
        if !self.shown {
            webview.set_visible(true)?;
            self.shown = true;
        }
        Ok(())
    }

    fn content_ready(&mut self, page: ContentPage) {
        for content in self.content.iter_mut().chain(self.cached_content.iter_mut()).filter(|content| content.page == page) {
            content.surface.ready = true;
            content.surface.data = None;
            content.surface.theme = None;
        }
    }

    fn content_visible(&self, page: ContentPage) -> bool {
        self.content
            .as_ref()
            .is_some_and(|content| content.page == page && content.surface.shown)
    }

    pub fn keep_content(&mut self, page: Option<ContentPage>) {
        if page.is_none() {
            if let Some(rocket) = &mut self.rocket { rocket.hide(); }
        }
        if page.is_none() {
            for content in self.content.iter_mut().chain(self.cached_content.iter_mut()) { content.surface.hide(); }
        }
    }

    pub fn show_header(
        &mut self,
        ui: &egui::Ui,
        data: &impl serde::Serialize,
        action_count: usize,
    ) -> wry::Result<Option<f32>> {
        let Some(header) = self.header.as_mut().filter(|header| header.ready) else {
            return Ok(None);
        };
        let hwnd = header.webview.hwnd();
        let scale = ui.ctx().pixels_per_point();
        let dpi = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd) }.max(96);
        let web_scale = dpi as f32 / 96.0;
        let height = self
            .header_panel
            .map_or(HEADER_HEIGHT, |panel| panel.height(action_count))
            * web_scale;
        // a panel taller than the window would cut off its last rows
        let window = ui.ctx().content_rect().height() * scale;
        let height = height.min(window.max(HEADER_HEIGHT * web_scale));
        let rect = egui::Rect::from_min_size(
            ui.available_rect_before_wrap().min,
            egui::vec2(ui.available_width(), height / scale),
        );
        header.present(ui.ctx(), rect, "showHeader", data)?;
        header.apply_theme(&self.theme)?;
        let width = (rect.width() * scale).round() as i32;
        let region = self.header_panel.map(|panel| {
            let panel_width = (panel.width(self.action_width) * web_scale).round() as i32;
            let right_inset = if panel == HeaderPanel::Actions {
                (f32::from(self.action_inset) * web_scale).round() as i32
            } else {
                0
            }
            .min((width - panel_width).max(0));
            let right = width - right_inset;
            (
                width,
                height.round() as i32,
                (HEADER_HEIGHT * web_scale).round() as i32,
                (right - panel_width).max(0),
                right,
            )
        });
        if self.header_region != region {
            clip_header_window(hwnd, region)?;
            self.header_region = region;
        }
        if region.is_some() {
            use windows::Win32::UI::WindowsAndMessaging::{
                HWND_TOP, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
            };
            unsafe {
                SetWindowPos(
                    hwnd,
                    Some(HWND_TOP),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                )
            }
            .map_err(std::io::Error::other)?;
        }
        Ok(Some(HEADER_HEIGHT * web_scale / scale))
    }

    pub fn set_workspace(&mut self, rect: Option<egui::Rect>) {
        self.workspace = rect;
    }

    pub fn set_theme(&mut self, name: &str, ctx: &egui::Context) {
        self.apply_window_opacity(ctx);
        if name == "Dark" {
            self.theme = "null".into();
            return;
        }
        use serde_json::json;
        let style = ctx.global_style();
        let visuals = &style.visuals;
        let color = |value: egui::Color32| {
            let [r, g, b, a] = value.to_srgba_unmultiplied();
            if a == 255 { format!("#{r:02x}{g:02x}{b:02x}") } else { format!("rgba({r},{g},{b},{:.3})", f32::from(a) / 255.0) }
        };
        let presentation = crate::theme::presentation(ctx);
        let font = crate::theme::web_font(ctx);
        let widgets: serde_json::Map<String, serde_json::Value> = [
            ("inactive", &visuals.widgets.inactive), ("hovered", &visuals.widgets.hovered),
            ("active", &visuals.widgets.active), ("open", &visuals.widgets.open), ("noninteractive", &visuals.widgets.noninteractive),
        ].into_iter().map(|(name, widget)| (name.into(), json!({"fill": color(widget.bg_fill), "weak": color(widget.weak_bg_fill), "border": color(widget.bg_stroke.color), "text": color(widget.fg_stroke.color)}))).collect();
        let values = json!({
            "mode": if ctx.theme() == egui::Theme::Light { "light" } else { "dark" },
            "background": color(visuals.panel_fill),
            "surface": color(visuals.window_fill),
            "input": color(visuals.text_edit_bg_color.unwrap_or(visuals.extreme_bg_color)),
            "text": color(visuals.text_color()),
            "muted": color(visuals.weak_text_color.unwrap_or_else(|| visuals.widgets.noninteractive.fg_stroke.color)),
            "border": color(visuals.window_stroke.color),
            "accent": color(visuals.selection.bg_fill),
            "link": color(visuals.hyperlink_color),
            "warn": color(visuals.warn_fg_color), "error": color(visuals.error_fg_color),
            "code": color(visuals.code_bg_color), "faint": color(visuals.faint_bg_color),
            "widgets": widgets,
            "font": font.as_ref().map(|font| &font.family),
            "fontVersion": font.as_ref().map(|font| font.version.to_string()),
            "fontFile": font.as_ref().is_some_and(|font| font.bytes.is_some()),
            "backgroundImage": presentation.as_ref().and_then(|p| p.web_background().map(|(version, ..)| version.to_owned())),
            "radius": visuals.window_corner_radius.nw,
            "padding": presentation.as_ref().map(|p| p.layout.content_padding),
            "navigation": presentation.as_ref().map(|p| (&p.components.navigation.surface, &p.components.navigation.selected, &p.components.navigation.text)),
        });
        self.theme = values.to_string();
    }

    fn apply_window_opacity(&self, ctx: &egui::Context) {
        use windows::Win32::UI::WindowsAndMessaging::{
            GetAncestor, GA_ROOT, GetWindowLongPtrW, SetWindowLongPtrW, GWL_EXSTYLE,
            WS_EX_LAYERED, GetLayeredWindowAttributes, SetLayeredWindowAttributes, LAYERED_WINDOW_ATTRIBUTES_FLAGS, LWA_ALPHA,
        };
        use windows::Win32::Foundation::COLORREF;
        let opacity = ctx.data_mut(|data| data.get_temp::<f32>(egui::Id::new("hebnix.theme.opacity"))).unwrap_or(1.0);
        unsafe {
            let window = GetAncestor(windows::Win32::Foundation::HWND(self.parent.0.get() as *mut core::ffi::c_void), GA_ROOT);
            let alpha = (opacity.clamp(0.5, 1.0) * 255.0).round() as u8;
            // Called every frame, and setting either has Windows compose the window again.
            // Ask the window: hiding and showing it changes both behind our back.
            let style = GetWindowLongPtrW(window, GWL_EXSTYLE);
            let (mut current, mut flags) = (0, LAYERED_WINDOW_ATTRIBUTES_FLAGS(0));
            if style & WS_EX_LAYERED.0 as isize != 0
                && GetLayeredWindowAttributes(window, None, Some(&mut current), Some(&mut flags)).is_ok()
                && flags == LWA_ALPHA && current == alpha
            {
                return;
            }
            SetWindowLongPtrW(window, GWL_EXSTYLE, style | WS_EX_LAYERED.0 as isize);
            if let Err(error) = SetLayeredWindowAttributes(window, COLORREF(0), alpha, LWA_ALPHA) {
                tracing::debug!(%error, "could not set Wry window opacity");
            }
        }
    }

    pub fn panel_input(&self, events: &[crate::panel::PadEvent]) {
        let surface = self.dialog.as_ref().filter(|dialog| dialog.shown)
            .or_else(|| self.content.as_ref().map(|view| &view.surface).filter(|surface| surface.shown));
        let Some(surface) = surface else { return };
        for event in events {
            use crate::panel::PadEvent::*;
            let key = match event {
                Up => "up", Down => "down", Left => "left", Right => "right", Accept => "accept",
                Back => "back", PrevListPage => "previous", NextListPage => "next",
                PrevPage | NextPage => continue,
            };
            if let Err(error) = surface.webview.evaluate_script(&format!("window.navigateController?.('{key}')")) {
                tracing::debug!(%error, "could not send controller input to Wry");
            }
        }
    }

    pub fn show_dialog(&mut self, ctx: &egui::Context, data: Option<&serde_json::Value>) -> wry::Result<()> {
        if data.is_some() && self.dialog.is_none() && !self.dialog_tried {
            self.dialog_tried = true;
            self.dialog = Self::optional_surface(&self.parent, &self.ctx, DIALOG_PAGE, self.sender.clone());
        }
        let Some(dialog) = &mut self.dialog else { return Ok(()) };
        let Some(data) = data else {
            if dialog.shown { dialog.webview.evaluate_script("window.clearDialog()")?; }
            dialog.hide();
            return Ok(());
        };
        if !dialog.ready { return Ok(()) }
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, ctx.viewport_rect().size());
        dialog.present(ctx, rect, "showDialog", data)?;
        dialog.apply_theme(&self.theme)?;
        use windows::Win32::UI::WindowsAndMessaging::{HWND_TOP, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos};
        unsafe {
            SetWindowPos(dialog.webview.hwnd(), Some(HWND_TOP), 0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE)
        }.map_err(std::io::Error::other)?;
        Ok(())
    }

    pub fn show_content(
        &mut self,
        ui: &egui::Ui,
        page: ContentPage,
        data: &impl serde::Serialize,
    ) -> wry::Result<bool> {
        if let Some(rocket) = &mut self.rocket { rocket.hide(); }
        if self.content.is_none() {
            // the egui shell starts without a page view
            if let Some(mut surface) = Self::optional_surface(&self.parent, &self.ctx, page.url(), self.sender.clone()) {
                surface.wait_for_paint = true;
                self.content = Some(ContentView { page, surface });
            }
        }
        if self.content.as_ref().is_some_and(|content| content.page != page) {
            if let Some(index) = self.cached_content.iter().position(|content| content.page == page) {
                let content = self.content.as_mut().unwrap();
                content.surface.webview.evaluate_script("document.activeElement?.blur();document.documentElement.style.pointerEvents='none';")?;
                std::mem::swap(content, &mut self.cached_content[index]);
                content.surface.webview.evaluate_script("if(document.documentElement)document.documentElement.style.pointerEvents='auto';")?;
            } else if let Some(mut surface) = Self::optional_surface(&self.parent, &self.ctx, page.url(), self.sender.clone()) {
                // first visit: build the page now and keep the old one cached
                surface.wait_for_paint = true;
                let content = self.content.as_mut().unwrap();
                content.surface.webview.evaluate_script("document.activeElement?.blur();document.documentElement.style.pointerEvents='none';")?;
                let previous = std::mem::replace(content, ContentView { page, surface });
                self.cached_content.push(previous);
            }
        }
        let Some(content) = &mut self.content else {
            return Ok(false);
        };
        if content.page != page {
            content.surface.hide();
            content.surface.webview.load_url(page.url())?;
            content.page = page;
            content.surface.ready = false;
        }
        if !content.surface.ready {
            let rect = self
                .workspace
                .unwrap_or_else(|| ui.available_rect_before_wrap());
            let painter = ui.painter();
            painter.rect_filled(rect, 0.0, egui::Color32::from_rgb(16, 20, 29));
            return Ok(true);
        }
        content.surface.apply_theme(&self.theme)?;
        let was_shown = content.surface.shown;
        content.surface.present(
            ui.ctx(),
            self.workspace
                .unwrap_or_else(|| ui.available_rect_before_wrap()),
            page.update_function(),
            data,
        )?;
        if content.surface.shown {
            if !was_shown || self.content_selection != self.selected {
                content.surface.webview.evaluate_script("window.animateHebnixTab()")?;
                self.content_selection = self.selected;
            }
            for previous in &mut self.cached_content { previous.surface.hide(); }
        }
        Ok(true)
    }

    pub fn hide_header(&mut self) {
        if let Some(header) = &mut self.header {
            header.hide();
        }
        self.header_panel = None;
    }

    pub fn hide(&mut self) {
        if let Some(dialog) = &mut self.dialog { dialog.hide(); }
        self.hide_shell();
    }

    pub fn hide_shell(&mut self) {
        self.workspace = None;
        self.keep_content(None);
        self.hide_header();
        self.hide_sidebar();
    }

    pub fn hide_sidebar(&mut self) {
        if self.shown {
            self.shown = false;
            if let Some(Err(error)) = self.webview.as_ref().map(|webview| webview.set_visible(false)) {
                tracing::warn!(%error, "could not hide Wry navigation");
            }
        }
    }
}

#[cfg(windows)]
fn clip_header_window(
    hwnd: windows::Win32::Foundation::HWND,
    region: Option<(i32, i32, i32, i32, i32)>,
) -> std::io::Result<()> {
    use windows::Win32::{
        Foundation::POINT,
        Graphics::Gdi::{CreatePolygonRgn, DeleteObject, HGDIOBJ, SetWindowRgn, WINDING},
    };
    // Clip the WebView's input region as well as its drawing.
    let handle = region.map(|(width, height, strip, left, right)| {
        let strip = strip.min(height);
        let points = [
            POINT { x: 0, y: 0 },
            POINT { x: width, y: 0 },
            POINT { x: width, y: strip },
            POINT { x: right, y: strip },
            POINT {
                x: right,
                y: height,
            },
            POINT { x: left, y: height },
            POINT { x: left, y: strip },
            POINT { x: 0, y: strip },
        ];
        unsafe { CreatePolygonRgn(&points, WINDING) }
    });
    if handle.is_some_and(|handle| handle.is_invalid()) {
        return Err(std::io::Error::last_os_error());
    }
    if unsafe { SetWindowRgn(hwnd, handle, true) } == 0 {
        let error = std::io::Error::last_os_error();
        if let Some(handle) = handle {
            // Windows takes ownership only after SetWindowRgn succeeds.
            let _ = unsafe { DeleteObject(HGDIOBJ(handle.0)) };
        }
        return Err(error);
    }
    Ok(())
}

#[cfg(windows)]
impl WebSurface {
    fn apply_theme(&mut self, theme: &str) -> wry::Result<()> {
        if self.theme.as_deref() != Some(theme) {
            self.webview.evaluate_script(&format!("window.applyHebnixTheme({theme})"))?;
            self.theme = Some(theme.to_string());
        }
        Ok(())
    }

    fn present(
        &mut self,
        ctx: &egui::Context,
        rect: egui::Rect,
        update: &str,
        data: &impl serde::Serialize,
    ) -> wry::Result<()> {
        let position = ctx.input(|input| input.viewport().outer_rect.map(|rect| rect.min));
        if position != self.parent_position {
            self.parent_position = position;
            // WebView2 owns native popups; notify it when the host moves even
            // when the child view's bounds within the host did not change.
            if let Err(error) = unsafe { self.webview.controller().NotifyParentWindowPositionChanged() } {
                tracing::debug!(%error, "could not notify WebView2 of parent movement");
            }
        }
        let scale = ctx.pixels_per_point();
        let bounds = Rect {
            position: PhysicalPosition::new(
                (rect.min.x * scale).round() as i32,
                (rect.min.y * scale).round() as i32,
            )
            .into(),
            size: PhysicalSize::new(
                (rect.width() * scale).round() as u32,
                (rect.height() * scale).round() as u32,
            )
            .into(),
        };
        if self.bounds != Some(bounds) {
            self.webview.set_bounds(bounds)?;
            self.bounds = Some(bounds);
        }
        let json = serde_json::to_string(data).expect("content data is serializable");
        if self.data.as_ref() != Some(&json) {
            let activation = if self.data.is_none() {
                "window.dispatchEvent(new Event('hebnix-content-activated'));"
            } else { "" };
            // A throwing page update must not stop the prepared message below, or the
            // view would wait for it forever and the tab would never open again.
            let mut script = format!(
                "{activation}document.documentElement.style.pointerEvents='auto';try{{window.{update}({json});}}catch(error){{console.error(error);}}"
            );
            if self.wait_for_paint && !self.shown {
                self.revision = self.revision.wrapping_add(1);
                self.prepared_at = Some(std::time::Instant::now());
                // Hidden WebView2 surfaces suspend animation frames. Flush DOM
                // layout before the handover without waiting on a hidden rAF.
                script.push_str(&format!("queueMicrotask(()=>{{document.body.getBoundingClientRect();window.ipc.postMessage(JSON.stringify({{type:'content_prepared',url:location.href,revision:{}}}));}});", self.revision));
            }
            self.webview.evaluate_script(&script)?;
            self.data = Some(json);
        }
        const PREPARE_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(400);
        if !self.shown {
            let overdue = self.prepared_at.is_some_and(|at| at.elapsed() >= PREPARE_TIMEOUT);
            if !self.wait_for_paint || self.painted == self.revision || overdue {
                if overdue && self.painted != self.revision {
                    tracing::debug!("Modern UI content did not report prepared in time; showing it anyway");
                }
                self.webview.set_visible(true)?;
                self.shown = true;
                self.prepared_at = None;
            } else {
                // nothing else may repaint while the page is still preparing
                ctx.request_repaint_after(PREPARE_TIMEOUT);
            }
        }
        Ok(())
    }

    fn hide(&mut self) {
        // A view can be left while its first frame is still being prepared.
        // Cancel its preview requests too, and require a fresh activation when
        // it returns, even if it never reached set_visible(true).
        if self.data.take().is_some() {
            let _ = self.webview.evaluate_script("window.dispatchEvent(new Event('hebnix-content-hidden'));");
        }
        self.prepared_at = None;
        if self.shown {
            self.shown = false;
            if let Err(error) = self.webview.set_visible(false) {
                tracing::warn!(%error, "could not hide the Modern UI content view");
            }
        }
    }
}

/// Linux has no Wry UI: the modern shell is always the egui sidebar and header, so this
/// only keeps the state routes.rs and manage.rs share with the Windows navigation.
#[cfg(not(windows))]
pub struct Navigation {
    pub egui_shell: bool,
    pub header_panel: Option<HeaderPanel>,
    pub action_inset: u16,
    pub action_width: u16,
}

#[cfg(not(windows))]
impl Navigation {
    pub fn new() -> Self {
        SEE_THROUGH_PAGES.store(true, std::sync::atomic::Ordering::Relaxed);
        Self { egui_shell: true, header_panel: None, action_inset: 0, action_width: default_action_width() }
    }

    pub fn keep_content(&mut self, _page: Option<ContentPage>) {}
    pub fn show_rocket_create(&mut self, _ui: &egui::Ui) -> Result<bool, std::convert::Infallible> { Ok(false) }
    pub fn rocket_eval(&self, _script: &str) {}
    pub fn take_actions(&mut self) -> Vec<Action> { Vec::new() }
    pub fn set_theme(&mut self, _name: &str, _ctx: &egui::Context) {}
    pub fn set_workspace(&mut self, _rect: Option<egui::Rect>) {}
    pub fn panel_input(&self, _events: &[crate::panel::PadEvent]) {}
    pub fn hide(&mut self) { self.header_panel = None; }
    pub fn hide_shell(&mut self) { self.header_panel = None; }
    pub fn hide_header(&mut self) { self.header_panel = None; }

    pub fn show(&mut self, _ctx: &egui::Context, _selected: (usize, Option<usize>, Option<usize>)) -> Result<(), std::convert::Infallible> {
        Ok(())
    }

    pub fn show_dialog(&mut self, _ctx: &egui::Context, _data: Option<&serde_json::Value>) -> Result<(), std::convert::Infallible> {
        Ok(())
    }

    /// Never reached in the egui shell, which draws every page itself.
    pub fn show_content(&mut self, _ui: &egui::Ui, _page: ContentPage, _data: &impl serde::Serialize) -> Result<bool, std::convert::Infallible> {
        Ok(false)
    }

    pub fn show_header(&mut self, _ui: &egui::Ui, _data: &impl serde::Serialize, _action_count: usize) -> Result<Option<f32>, std::convert::Infallible> {
        Ok(None)
    }
}


#[cfg(test)]
mod cli_message_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn page_messages_parse_without_a_page() {
        let message = json!({"type": "manage", "action": {"type": "freeplay_pick", "index": 1, "value": 2}});
        match parse_action(message) {
            Ok(Action::Manage { action: ManageAction::FreeplayPick { index: 1, value: 2 }, message }) => {
                assert_eq!(message["value"], 2);
            }
            _ => panic!("not the manage action"),
        }
        assert!(matches!(parse_action(json!({"type": "dev_patches"})), Ok(Action::DevPatches)));
        assert!(parse_action(json!({"type": "ready"})).is_err());
        assert!(parse_action(json!({"type": "manage", "action": {"type": "nope"}})).is_err());
    }
}
