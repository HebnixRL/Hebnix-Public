// crates/hebnix-app/src/app.rs
mod cli_run;
mod console_complete;
mod game_update;

#[path = "../ui/routes.rs"]
mod modern_routes;
#[path = "../ui/manage.rs"]
mod modern_manage;
#[path = "../ui/dialogs.rs"]
mod modern_dialogs;
#[path = "../ui/rocket_create.rs"]
mod rocket_create;
#[cfg(windows)]
#[path = "../ui/plugin_window.rs"]
mod wry_plugin_window;
#[path = "ui/home.rs"]
mod home;
#[path = "ui/onboarding.rs"]
mod onboarding;
#[cfg(windows)]
#[path = "ui/onboarding_setup.rs"]
mod onboarding_setup;
#[path = "ui/edition_switch.rs"]
mod edition_switch;
#[path = "ui/home_tracker.rs"]
mod home_tracker;
#[path = "ui/name.rs"]
mod name;
#[path = "ui/spoofer_controls.rs"]
mod spoofer_controls;
#[path = "ui/titles.rs"]
mod titles;
#[path = "ui/menu_textures.rs"]
mod menu_textures;
#[path = "ui/theme_editor.rs"]
mod theme_editor;
#[path = "ui/item_spawn.rs"]
mod item_spawn;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender};
use eframe::egui::{self, Color32};
use serde_json::Value;

use hebnix_sdk::save_file::WindowMode;
use hebnix_sdk::stats::StatsClient;

use crate::config::{ActionButtonAction, ActionButtonEntry, Config};
use crate::hotkey::ToggleHotkey;
use crate::i18n::{t, t_args, t_n};
use crate::messages::AppMsg;
use crate::monitor::{Monitor, MonitorShared};
use crate::plugins::PluginManager;
use crate::spoofer;
use crate::spoofer::SpooferManager;
use crate::spoofer::rules::TitleSpoofSettings;
use crate::statsapi_ini;
use crate::theme;
use crate::tray::Tray;
use crate::ui::console::ConsoleState;
use crate::ui::workshop::{ImageState, WorkshopState};
use crate::winutil;

pub const APP_VERSION: &str = "2.5.5";

/// draws toast cards on the overlay
struct OverlayToastPainter;

impl crate::toast::ToastPainter for OverlayToastPainter {
    fn measure_text(&self, s: &str, size: f32, bold: bool) -> f32 {
        crate::overlay::measure_text(s, size, bold)
    }
    fn rect(&self, x: f32, y: f32, w: f32, h: f32, fill: [u8; 4], border: [u8; 4], width: f32, filled: bool, radius: f32) {
        let c = |c: [u8; 4]| crate::overlay::Rgba(c[0], c[1], c[2], c[3]);
        #[cfg(target_os = "windows")]
        crate::overlay::rect(x, y, w, h, c(fill), c(border), width, filled, radius);
        #[cfg(target_os = "linux")]
        crate::overlay::rect_styled(x, y, w, h, c(fill), c(border), width, filled, radius);
    }
    fn image(&self, path: &str, x: f32, y: f32, w: f32, h: f32, opacity: f32, radius: f32) {
        crate::overlay::image(path, x, y, w, h, opacity, radius);
    }
    fn text(&self, x: f32, y: f32, s: &str, color: [u8; 4], size: f32, halign: &str, font: &str, bold: bool, clip: Option<(f32, f32)>) {
        crate::overlay::text(x, y, s, crate::overlay::Rgba(color[0], color[1], color[2], color[3]), size, halign, font, bold, clip);
    }
}

pub use crate::panel::{MIN_HEIGHT, MIN_WIDTH};
pub const DEFAULT_WIDTH: f32 = MIN_WIDTH;
pub const DEFAULT_HEIGHT: f32 = MIN_HEIGHT;

const USERNAME_HISTORY_LIMIT: usize = 9;
/// Choices for `game_drawn_interval_ms` in Settings > System, in ms.
const GAME_DRAWN_INTERVALS: [u32; 6] = [16, 33, 50, 66, 100, 200];

/// A non-Steam shortcut that probably starts Rocket League: its name says so,
/// or it points at a launcher Rocket League is played through on Linux.
fn likely_rocket_league_shortcut(candidate: &crate::rl_launch::ShortcutCandidate) -> bool {
    let name = candidate.app_name.to_lowercase();
    let exe = candidate.exe.to_lowercase();
    name.contains("rocket")
        || ["slipstream", "heroic", "legendary", "rocketleague"]
            .iter()
            .any(|launcher| exe.contains(launcher))
}

/// "Start with Windows" on Windows, "Start with Linux" on Linux.
const START_WITH_SYSTEM_KEY: &str = if cfg!(target_os = "linux") {
    "system-start-with-linux"
} else {
    "system-start-with-windows"
};

/// width for a settings page's label column: the widest label on that page,
/// never narrower than the old fixed 130px, so longer translations aren't
/// clipped and the inputs next to them still line up.
fn label_column_width(ui: &egui::Ui, labels: &[String]) -> f32 {
    crate::i18n::layout::label_column_width(ui, labels, 130.0)
}

fn get_retry(url: &str, timeout: Duration) -> Result<ureq::Response, String> {
    let agent = ureq::AgentBuilder::new().try_proxy_from_env(false).build();
    let mut last = String::new();
    for attempt in 0..3 {
        match agent.get(url).timeout(timeout).call() {
            Ok(r) => return Ok(r),
            Err(e @ ureq::Error::Status(..)) => return Err(e.to_string()),
            Err(e) => {
                last = e.to_string();
                if attempt < 2 {
                    std::thread::sleep(Duration::from_millis(600 * (attempt + 1)));
                }
            }
        }
    }
    Err(last)
}

const RANK_SPOOF_PLAYLISTS: &[(i32, &str, u8)] = &[
    (10, "Ranked 1v1", 2),
    (11, "Ranked 2v2", 4),
    (13, "Ranked 3v3", 6),
    (61, "Quads", 8),
    (34, "Tournaments", 6),
    (27, "Hoops", 4),
    (28, "Rumble", 6),
    (29, "Dropshot", 6),
    (30, "Snow Day", 6),
    (63, "Heatseeker", 4),
];

#[allow(dead_code)]
fn playlist_name(id: i32) -> String {
    hebnix_sdk::utils::playlists::display_name(i64::from(id))
}

fn rank_name(id: i32) -> &'static str {
    match id {
        0 => "Unranked",
        1 => "Bronze I",
        2 => "Bronze II",
        3 => "Bronze III",
        4 => "Silver I",
        5 => "Silver II",
        6 => "Silver III",
        7 => "Gold I",
        8 => "Gold II",
        9 => "Gold III",
        10 => "Platinum I",
        11 => "Platinum II",
        12 => "Platinum III",
        13 => "Diamond I",
        14 => "Diamond II",
        15 => "Diamond III",
        16 => "Champion I",
        17 => "Champion II",
        18 => "Champion III",
        19 => "Grand Champion I",
        20 => "Grand Champion II",
        21 => "Grand Champion III",
        22 => "Supersonic Legend",
        _ => "Unknown Rank",
    }
}

fn default_mu_for_tier(tier: i32) -> f64 {
    match tier {
        0 => 0.0,
        1 => 15.0,
        2 => 18.0,
        3 => 21.0,
        4 => 24.0,
        5 => 27.0,
        6 => 30.0,
        7 => 33.0,
        8 => 36.0,
        9 => 39.0,
        10 => 42.0,
        11 => 45.0,
        12 => 48.0,
        13 => 52.0,
        14 => 56.0,
        15 => 60.0,
        16 => 64.0,
        17 => 68.0,
        18 => 72.0,
        19 => 78.0,
        20 => 84.0,
        21 => 90.0,
        22 => 95.0,
        _ => 50.0,
    }
}

#[derive(Clone, Debug, Default)]
struct RankSpoofState {
    enabled: bool,
    rank: i32,
    division: u8,
    mmr: String,
}

#[derive(Clone, serde::Deserialize)]
struct TitleCatalogEntry {
    id: String,
    text: String,
    color: Option<String>,
    glow: Option<String>,
}

impl TitleCatalogEntry {
    fn game_color(&self) -> Color32 {
        let [red, green, blue] = self
            .color
            .as_deref()
            .map(parse_hex_color)
            .unwrap_or([0xE8, 0xE8, 0xE8]);
        Color32::from_rgb(red, green, blue)
    }

}

/// Settings > Directories override for Rocket League's Documents folder
#[cfg(target_os = "linux")]
fn apply_rl_documents_path(settings: &crate::config::SettingsCfg) {
    let path = settings.rl_documents_path.trim();
    hebnix_sdk::process::set_documents_override(
        (!path.is_empty()).then(|| std::path::PathBuf::from(path)),
    );
}

const CATALOG_NAMES: [&str; 14] = [
    "antennas", "anthems", "banners", "bodies", "boosts", "borders", "engines", "finishes",
    "goals", "skins", "titles", "toppers", "trails", "wheels",
];

fn titles_from_catalog(root: &Value) -> Result<Vec<TitleCatalogEntry>, String> {
    let titles = root
        .get("titles")
        .cloned()
        .ok_or_else(|| "The titles catalog has no 'titles' array".to_string())?;
    let titles: Vec<TitleCatalogEntry> = serde_json::from_value(titles)
        .map_err(|error| format!("Failed to parse the titles catalog: {error}"))?;
    if titles.is_empty() {
        Err("The titles catalog is empty".to_string())
    } else {
        Ok(titles)
    }
}

fn valid_catalog(name: &str, root: &Value) -> bool {
    if name == "skins" {
        root.get("cars").is_some_and(Value::is_object)
    } else {
        root.get(name).is_some_and(Value::is_array)
    }
}

/// The last downloaded catalogs, kept in `cache/catalogs`: they show at once on the next
/// start while new ones download, and the patcher tabs still work when api.hebnix.com
/// can't be reached.
fn cached_catalogs(dir: &std::path::Path, names: &[&str]) -> Option<HashMap<String, Value>> {
    let mut catalogs = HashMap::new();
    for &name in names {
        let bytes = std::fs::read(dir.join(format!("{name}.json"))).ok()?;
        let root: Value = serde_json::from_slice(&bytes).ok()?;
        if !valid_catalog(name, &root) {
            return None;
        }
        catalogs.insert(name.to_string(), root);
    }
    Some(catalogs)
}

pub(crate) fn fetch_catalogs(tx: Sender<AppMsg>, ctx: egui::Context, names: &'static [&str]) {
    let dir = crate::config::base_dir().join("cache").join("catalogs");
    std::thread::Builder::new()
        .name("catalog-fetcher".into())
        .spawn(move || {
            let cached = cached_catalogs(&dir, names);
            if let Some(cached) = &cached {
                let _ = tx.send(AppMsg::CatalogsFetched { result: Ok(cached.clone()) });
                ctx.request_repaint();
            }
            let result = (|| {
                let mut catalogs = HashMap::new();
                for &name in names {
                    let url = format!("https://api.hebnix.com/catalogs/{name}.json");
                    let response = get_retry(&url, Duration::from_secs(20))
                        .map_err(|error| format!("Failed to fetch {name}.json: {error}"))?;
                    let root: Value = response
                        .into_json()
                        .map_err(|error| format!("Failed to parse {name}.json: {error}"))?;
                    if !valid_catalog(name, &root) {
                        return Err(format!("{name}.json has an invalid catalog structure"));
                    }
                    catalogs.insert(name.to_string(), root);
                }
                Ok(catalogs)
            })();
            let result = match result {
                // the cached copies are already showing
                Ok(catalogs) if cached.as_ref() == Some(&catalogs) => return,
                Err(error) if cached.is_some() => {
                    tracing::warn!(%error, "catalog download failed, using the cached copies");
                    return;
                }
                Ok(catalogs) => {
                    let _ = std::fs::create_dir_all(&dir);
                    for (name, root) in &catalogs {
                        if let Ok(bytes) = serde_json::to_vec(root) {
                            let _ = std::fs::write(dir.join(format!("{name}.json")), bytes);
                        }
                    }
                    Ok(catalogs)
                }
                Err(error) => Err(error),
            };
            let _ = tx.send(AppMsg::CatalogsFetched { result });
            ctx.request_repaint();
        })
        .ok();
}

fn parse_hex_color(value: &str) -> [u8; 3] {
    let value = value.trim().trim_start_matches('#');
    if value.len() == 6 && value.is_ascii() {
        if let (Ok(red), Ok(green), Ok(blue)) = (
            u8::from_str_radix(&value[0..2], 16),
            u8::from_str_radix(&value[2..4], 16),
            u8::from_str_radix(&value[4..6], 16),
        ) {
            return [red, green, blue];
        }
    }
    [0xE8, 0xE8, 0xE8]
}

impl RankSpoofState {
    fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "enabled": self.enabled,
            "rank": self.rank,
            "division": self.division,
            "mmr": self.mmr
        })
    }
    fn from_json(v: &serde_json::Value) -> Self {
        Self {
            enabled: v.get("enabled").and_then(|v| v.as_bool()).unwrap_or(false),
            rank: v.get("rank").and_then(|v| v.as_i64()).unwrap_or(0).clamp(0, 22) as i32,
            division: v.get("division").and_then(|v| v.as_u64()).unwrap_or(0).min(3) as u8,
            mmr: v
                .get("mmr")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
        }
    }
}

/// a horizontally-centered row of label/hyperlink pieces (piece.1 is a URL
/// for a hyperlink, None for a plain label) with a space between each.
/// ui.horizontal() reserves the full available width, so wrapping it in
/// vertical_centered never centers it; measure the real width and pad instead.
fn credits_row(ui: &mut egui::Ui, pieces: &[(&str, Option<&str>)]) {
    let spacing = 4.0;
    let font_id = egui::TextStyle::Body.resolve(ui.style());
    let total_width: f32 = pieces
        .iter()
        .map(|(text, _)| {
            ui.painter()
                .layout_no_wrap(text.to_string(), font_id.clone(), egui::Color32::WHITE)
                .size()
                .x
        })
        .sum::<f32>()
        + spacing * (pieces.len().saturating_sub(1)) as f32;

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = spacing;
        ui.add_space(((ui.available_width() - total_width) / 2.0).max(0.0));
        for (text, url) in pieces {
            match url {
                Some(url) => {
                    ui.hyperlink_to(*text, *url);
                }
                None => {
                    ui.label(*text);
                }
            }
        }
    });
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct FriendSpoofState {
    enabled: bool,
    original_name: String,
    spoofed_name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Home,
    Console,
    Workshop,
    Spoofer,
    Items,
    Patcher,
    Freeplay,
    GameMods,
    LiveEditor,
    Settings,
    Plugins,
    Replays,
    About,
}

impl Tab {
    const ALL: [Self; 12] = [
        Self::Home,
        Self::Workshop,
        Self::Items,
        Self::Patcher,
        Self::Freeplay,
        Self::GameMods,
        Self::Spoofer,
        Self::Replays,
        Self::Plugins,
        Self::Settings,
        Self::Console,
        Self::About,
    ];

    /// Hebnix Lite: plugins and live match data, no game patching.
    const LITE: [Self; 5] = [
        Self::Home,
        Self::Plugins,
        Self::Settings,
        Self::Console,
        Self::About,
    ];

    /// The tabs of the running edition, in sidebar order.
    fn visible() -> &'static [Self] {
        if crate::edition::is_lite() { &Self::LITE } else { &Self::ALL }
    }

    /// translated tab name for the UI
    fn label(self) -> String {
        match self {
            Self::Home => t("home-title"),
            Self::Console => t("tab-console"),
            Self::Workshop => t("tab-workshop"),
            Self::Spoofer => t("nav-player"),
            Self::Items => t("nav-garage"),
            Self::Patcher => t("nav-cosmetics"),
            Self::Freeplay => t("tab-freeplay"),
            Self::GameMods => t("nav-match-tools"),
            Self::LiveEditor => t("nav-live-editor"),
            Self::Settings => t("tab-settings"),
            Self::Plugins => t("tab-plugins"),
            Self::Replays => t("tab-replays"),
            Self::About => t("tab-about"),
        }
    }

    /// Stable English value stored in config.toml (`default_tab`), never translated.
    /// Legacy names are handled by `from_config_key` so existing configs keep working.
    fn config_key(self) -> &'static str {
        match self {
            Self::Home => "Home",
            Self::Console => "Console",
            Self::Workshop => "Maps",
            Self::Spoofer => "Spoofer",
            Self::Items => "Items",
            Self::Patcher => "UPK Studio",
            Self::Freeplay => "Freeplay",
            Self::GameMods => "Game Mods",
            Self::LiveEditor => "Live Editor",
            Self::Settings => "Settings",
            Self::Plugins => "Plugins",
            Self::Replays => "Replays",
            Self::About => "About",
        }
    }

    /// A saved tab that this edition does not have opens Home instead.
    fn from_config_key(key: &str) -> Self {
        let tab = Self::from_saved_key(key);
        if Self::visible().contains(&tab) { tab } else { Self::Home }
    }

    fn from_saved_key(key: &str) -> Self {
        // Keep saved defaults from earlier navigation layouts working.
        match key {
            "Live Editor" | "Cosmetics" | "Colours" | "UPK Studio" | "Patcher" => return Self::Patcher,
            "Garage" => return Self::Items,
            "Workshop" => return Self::Workshop,
            "Player" | "Customisation" => return Self::Spoofer,
            _ => {}
        }
        // Preserve the saved default from before Experimental became Replays.
        if key == "Experimental" {
            return Self::Replays;
        }
        Self::ALL
            .into_iter()
            .find(|tab| tab.config_key() == key)
            .unwrap_or(Self::Home)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MatchToolsPage {
    MatchSetup,
    Chat,
    LanHosting,
}

impl MatchToolsPage {
    const PAGES: [(Self, &'static str); 3] = [
        (Self::MatchSetup, "nav-match-setup"),
        (Self::Chat, "nav-match-chat"),
        (Self::LanHosting, "nav-lan-hosting"),
    ];
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FreeplayPage {
    Practice,
    BotsAndPodium,
    Checkpoint,
}

impl FreeplayPage {
    const PAGES: [(Self, &'static str); 3] = [
        (Self::Practice, "nav-practice"),
        (Self::BotsAndPodium, "nav-bots-and-podium"),
        (Self::Checkpoint, "nav-freeplay-checkpoint"),
    ];
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LiveEditorPage {
    Colours,
    Wheels,
    Lighting,
    GoalExplosion,
}

impl LiveEditorPage {
    // Colours lives under Items > Colours
    const PAGES: [(Self, &'static str); 2] = [
        (Self::Wheels, "app-wheel-alignment"),
        (Self::GoalExplosion, "nav-goal-explosion-scale"),
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ItemsMode {
    Swapper,
    Recolour,
    Patching,
    SpeedPatch,
    WheelAlignment,
    BallAppearance,
    GameColours,
    CarLighting,
    ArenaBackgrounds,
    GoalExplosion,
    MenuTextures,
    StartupMusic,
    CustomRadio,
    RocketCreate,
    ItemNames,
    Manage,
    ItemsActive,
    History,
    Presets,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StudioSection {
    CustomAssets,
    Appearance,
    Active,
    History,
}

impl ItemsMode {
    fn section(self) -> Option<StudioSection> {
        Some(match self {
            Self::Swapper | Self::Recolour | Self::ItemsActive | Self::Presets => return None,
            Self::SpeedPatch => StudioSection::Appearance,
            Self::Patching | Self::ItemNames | Self::RocketCreate => StudioSection::CustomAssets,
            Self::WheelAlignment | Self::BallAppearance | Self::GameColours | Self::CarLighting | Self::ArenaBackgrounds | Self::GoalExplosion | Self::MenuTextures | Self::StartupMusic | Self::CustomRadio => StudioSection::Appearance,
            Self::Manage => StudioSection::Active,
            Self::History => StudioSection::History,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ItemsSubTab {
    Swapper,
    Colours,
    Active,
    Presets,
    Loadouts,
    PresetCreator,
    SaveFile,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PatcherSubTab {
    Ball,
    BoostMeter,
    Decal,
    Car,
    Anthem,
    Thumbnail,
    Swapper(crate::swapper::SwapCategory),
    Active,
    Presets,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReplaysSubTab {
    AutoUploadReplays,
    ReplayTimeline,
    Training,
    BotDetection,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PluginsSubTab {
    Installed,
    Browse,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AppearanceSubTab {
    General,
    Theme,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HebnixSettingsTab {
    Active,
    Interface,
    Directories,
    Preferences,
    Discord,
    ActionButton,
    System,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveSettingsPage {
    Garage,
    Cosmetics,
    History,
    Spawned,
}

impl ActiveSettingsPage {
    const PAGES: [(Self, &'static str); 4] = [
        (Self::Garage, "nav-active-swapped"),
        (Self::Cosmetics, "nav-active-costmetics"),
        (Self::History, "upk-history"),
        (Self::Spawned, "nav-active-spawned"),
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SpooferSubTab {
    Username,
    Status,
    Titles,
    ProfilePictures,
    BannerBorder,
    Scoreboard,
    TitleRank,
    Friends,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StatsApiNotice {
    NotConfigured,
    TooLow(i64),
    BelowTarget(i64),
    AboveTarget(i64),
}

impl StatsApiNotice {
    fn classify(rate: Option<&str>) -> Option<Self> {
        match rate.map(str::trim) {
            None => Some(StatsApiNotice::NotConfigured),
            Some(s) => match s.parse::<i64>() {
                Err(_) => Some(StatsApiNotice::NotConfigured),
                Ok(0) => Some(StatsApiNotice::NotConfigured),
                Ok(n) if n <= 10 => Some(StatsApiNotice::TooLow(n)),
                Ok(n) if n < 20 => Some(StatsApiNotice::BelowTarget(n)),
                Ok(20) => None,
                Ok(n) => Some(StatsApiNotice::AboveTarget(n)),
            },
        }
    }

    fn blocking(self) -> bool {
        matches!(
            self,
            StatsApiNotice::NotConfigured | StatsApiNotice::TooLow(_)
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WebPortNotice {
    NotConfigured,
    InvalidPort(u16),
}

#[derive(Default)]
struct InstallModal {
    open: bool,
    hebnix_stage: bool,
    fetching: bool,
    downloading_id: Option<String>,
    error: Option<String>,
    catalog: Vec<Value>,
    search_query: String,
    current_page: usize,
    images: HashMap<String, ImageState>,
    /// Lists themes from api.hebnix.com instead of plugins.
    themes: bool,
    /// Catalog id to the theme names it installed this session, for the Apply button.
    installed_themes: HashMap<String, Vec<String>>,
}

pub struct HebnixApp {
    modern_navigation: Option<crate::modern_ui::Navigation>,
    #[cfg(windows)]
    pending_interface: Option<(bool, bool)>,
    plugin_web_preview_ids: Vec<String>,
    swapper_web_status: Option<Result<String, String>>,
    spawned_items_error: Option<String>,
    swapper_web_infinium: bool,
    swapper_preview_ids: Vec<String>,
    base_dir: PathBuf,
    pending_installs: crate::deep_link::PendingInstalls,
    themes_dir: PathBuf,
    fonts_dir: PathBuf,
    plugin_dir: PathBuf,
    config: Config,

    tx: Sender<AppMsg>,
    rx: Receiver<AppMsg>,
    control_rx: Receiver<AppMsg>,
    /// `hebnix <command>` runs still being answered
    cli_sessions: Vec<cli_run::Session>,
    /// a page message from the command line is being handled
    cli_dispatch: bool,
    /// `hebnix state` is reading a page, which must change nothing
    cli_reading: bool,
    /// the page the last command line action was sent to
    cli_acted_on: Option<cli_run::Page>,
    /// `hebnix exit`
    cli_quit_at: Option<std::time::Instant>,

    stats: Arc<StatsClient>,
    home: home::HomeState,
    home_tracker: home_tracker::Tracker,
    ws_stats: Arc<hebnix_sdk::stats::websocket::WsStatsClient>,
    stats_tx: crossbeam_channel::Sender<hebnix_sdk::stats::StatsEvent>,
    monitor: Monitor,
    discord_presence: crate::discord_presence::DiscordPresence,
    discord_link: crate::discord_link::DiscordLinkState,
    plugin_mgr: PluginManager,
    tray: Option<Tray>,
    hotkey: Option<ToggleHotkey>,
    bot_hotkey: Option<ToggleHotkey>,
    bot_detection: crate::bot_detection::BotDetection,
    panel: crate::panel::Panel,
    _secretsequence: crate::veryimportantfile::SecretSequenceListener,

    tab: Tab,
    match_tools_page: MatchToolsPage,
    freeplay_page: FreeplayPage,
    live_editor_page: LiveEditorPage,
    plugins_subtab: PluginsSubTab,
    hebnix_settings_tab: HebnixSettingsTab,
    active_settings_page: ActiveSettingsPage,
    appearance_subtab: AppearanceSubTab,
    spoofer_subtab: SpooferSubTab,
    patcher_subtab: PatcherSubTab,
    swapper_subtab: PatcherSubTab,
    items_subtab: ItemsSubTab,
    replays_subtab: ReplaysSubTab,
    replay_timeline: crate::replay_timeline::ReplayTimeline,
    replay_training: crate::replay_training::ReplayTraining,
    dolly_cam: crate::dolly_cam::DollyCam,
    input_recorder: crate::input_recorder::InputRecorder,
    /// The newest `CameraChange`, as `camera_fields`: merged into every `InputChange` row.
    camera_state: serde_json::Value,
    input_playback: crate::input_recorder::InputPlayback,
    /// The match GUID of the replay being watched, from its own Stats events.
    replay_match: String,
    /// The recorded row last handed to the game for the replay overlay.
    replay_input_sent: Option<serde_json::Value>,
    speed_patch: crate::speed_patch::State,
    console: ConsoleState,
    dev_patches: crate::ui::dev_patches::DevPatches,
    workshop: WorkshopState,
    freeplay: crate::ui::workshop::freeplay::State,
    rlapi_panel: crate::ui::rlapi::RlApiPanel,
    auto_upload_replays: crate::auto_upload_replays::AutoUploadReplays,
    replay_history_patch: crate::replay_history_patch::State,

    hidden: bool,
    /// The window was maximized when hidden, so Show maximizes it again.
    /// (Windows keeps this in window_state.)
    #[cfg(target_os = "linux")]
    restore_maximized: bool,
    topmost: bool,
    currently_connected: bool,
    last_rl_open: bool,
    last_api_open: bool,
    in_match: bool,
    discord_match: Option<crate::discord_presence::MatchInfo>,
    /// true once MatchEnded fires, until MatchDestroyed/disconnect. while
    /// set, UpdateState (which keeps arriving through the post-game screen)
    /// doesn't re-set in_match, so hebnix.input.send unlocks right at the
    /// final whistle instead of staying locked until the lobby is left.
    match_ended: bool,
    first_status: bool,
    status_text: String,
    status_color: Color32,

    capturing_hotkey: bool,
    theme_options: Vec<String>,
    theme_editor: theme_editor::ThemeEditor,
    egui_spawn_picker: Option<item_spawn::SpawnPicker>,
    /// Features picked in the intro, installed one at a time once Rocket League is closed.
    onboarding_queue: Vec<&'static str>,
    /// Everything the intro queued, kept until the queue has run so the result can be checked.
    onboarding_picked: Vec<&'static str>,
    /// Picked features that were not on after the queue finished.
    onboarding_failed: Vec<&'static str>,
    /// How many features the intro queued, for the progress bar on the Dashboard.
    onboarding_total: usize,
    packet_rate: Option<String>,
    port_value: Option<String>,
    web_port_value: Option<String>,
    packet_rate_edit: String,
    port_edit: String,
    web_port_edit: String,
    current_api_port: u16,

    selected_settings_plugin: Option<String>,
    web_plugin_settings: modern_manage::PluginSettingsState,
    #[cfg(windows)]
    wry_plugin_windows: std::collections::HashMap<String, wry_plugin_window::PluginWindow>,
    install_modal: InstallModal,
    restart_notice: bool,
    neko: crate::neko::Neko,
    window_mode: Option<WindowMode>,
    statsapi_notice: Option<StatsApiNotice>,
    statsapi_apply_error: Option<String>,
    statsapi_checked: bool,
    web_port_notice: Option<WebPortNotice>,
    startup_enabled: bool,
    quitting: bool,
    last_size: (u32, u32),
    overlay: crate::overlay::Overlay,
    native_overlay: crate::overlay::native::NativeOverlay,
    /// whether the HEBNIX settings tab is applied, and when its receipts were last looked for
    menu_mod_checked: Option<(std::time::Instant, bool)>,
    /// when `ui()` last ran, see `rest_while_in_game`
    ui_ran: std::time::Instant,
    /// When the window last came back from hidden.
    shown_at: std::time::Instant,
    network: network::Network,
    toasts: crate::toast::ToastCenter,
    toast_view: crate::ui::toasts::ToastView,
    webview: Option<crate::webview::host::WebviewHost>,
    overlay_unavailable_said: bool,
    overlay_rect: Option<(i32, i32, i32, i32)>,
    overlay_rect_checked: Option<std::time::Instant>,
    /// the game window's size for the OBS page, and when it was last read
    #[cfg(windows)]
    obs_size: Option<(std::time::Instant, (u32, u32))>,
    #[cfg(windows)]
    obs_unavailable_said: bool,
    plugin_monitor_size: (f32, f32),
    plugin_monitor_checked: Option<std::time::Instant>,
    update_info: Option<crate::update::UpdateInfo>,
    update_downloading: bool,
    #[cfg(target_os = "linux")]
    appimage_update: Option<crate::update::AppImageBanner>,
    update_error: Option<String>,
    update_progress: crate::update::SharedProgress,
    maintenance: crate::maintenance::UninstallUi,
    maintenance_running: bool,
    /// Settings > System > Edition: a switch to Lite that is asking or working
    edition_switch: Option<edition_switch::EditionSwitch>,
    /// The Wry sidebar lists the tabs of one edition; rebuild it after a switch
    #[cfg(windows)]
    pending_tab_rebuild: bool,
    changelog_popup: Option<crate::update::ChangelogEntry>,
    notification_popup: Option<crate::notifications::Notification>,
    req_clock_warning_open: bool,
    epic_repair: crate::epic_connection::RepairState,
    launch_path_notice: bool,
    rl_launch_setup_open: bool,
    rl_launch_draft: crate::config::RlLaunchCfg,
    rl_launch_shortcut_candidates: Vec<crate::rl_launch::ShortcutCandidate>,
    rl_launch_shortcut_search: String,

    spoofer_mgr: Arc<SpooferManager>,
    owned_inventory: crate::owned_inventory::OwnedInventory,
    title_patcher: crate::patcher::title_patcher::TitlePatcherState,
    title_only_owned: bool,
    pending_spoofer_features: Option<spoofer_controls::HttpSpooferFeatures>,
    spoofer_username_enabled: bool,
    spoofer_username: String,
    spoofer_username_history: Vec<String>,
    spoofer_title_enabled: bool,
    spoofer_title: String,
    spoofer_title_color: [u8; 3],
    spoofer_title_glow: bool,
    spoofer_title_glow_color: [u8; 3],
    title_editor: titles::TitleEditorState,
    profile_pictures: crate::profile_pictures::State,
    banner_border: crate::banner_border::State,
    scoreboard: crate::scoreboard::State,
    menu_textures: menu_textures::MenuTextureState,
    spoofer_title_target: Option<String>,
    spoofer_titles: Vec<TitleSpoofSettings>,
    spoofer_title_filter: String,
    spoofer_title_copy: Option<String>,
    spoofer_title_copy_filter: String,
    title_catalog: Vec<TitleCatalogEntry>,
    catalogs_loading: bool,
    catalogs_loaded: bool,
    catalogs_error: Option<String>,
    rank_patch: crate::patcher::title_patcher::RankPatchState,
    spoofer_ranks: HashMap<i32, RankSpoofState>,
    spoofer_cert_installed: bool,
    spoofer_certificate_prompt_open: bool,
    black_infinium_prompt_open: bool,
    spoofer_friends_enabled: bool,
    spoofer_friends: HashMap<String, FriendSpoofState>,
    friends_search: String,
    item_clear_error: Option<String>,
    item_clear_prompt_dismissed: bool,
    items_mode: ItemsMode,

    patcher_ball: crate::ball::PatcherState,
    patcher_boost: crate::boost_patcher::BoostPatcherState,
    patcher_decal: crate::decal_patcher::DecalPatcherState,
    patcher_car: crate::car_patcher::CarPatcherState,
    patcher_anthem: crate::patcher::anthem_patcher::AnthemPatcherState,
    wheel_alignment: crate::patcher::wheel_alignment::WheelAlignmentState,
    upk_history: crate::patcher::upk_history::History,
    goal_explosion: crate::patcher::goal_explosion::State,
    goal_explosion_volume: crate::patcher::goal_explosion_volume::State,
    forfeit_command: crate::patcher::forfeit_command::State,
    celebration: crate::patcher::celebration::State,
    bots_freeplay: crate::patcher::bots_freeplay::State,
    freeplay_checkpoint: crate::patcher::freeplay_checkpoint::State,
    queue_both: crate::patcher::queue_both::State,
    startup_music: crate::patcher::startup_music::State,
    custom_radio: crate::patcher::custom_radio::State,
    hebnix_settings: crate::patcher::hebnix_settings::State,
    menu_access: crate::patcher::menu_access::State,
    font_glyphs: crate::patcher::font_glyphs::State,
    delete_backups: crate::patcher::delete_backups::State,
    chat_export: crate::patcher::chat_export::State,
    chat_test: crate::patcher::chat_test::State,
    lan_commands: crate::patcher::lan_commands::State,
    chat_paste: crate::patcher::chat_paste::State,
    instant_suite: crate::patcher::instant_suite::State,
    ingame_menu: crate::ingame_menu::Menu,
    swapper: crate::swapper::SwapperState,
    game_update: game_update::State,
    colours: crate::patcher::colours::ColoursState,
    colour_admin_prompt_open: bool,
    admin_prompt_open: bool,
    live_setup_pending: bool,
    dashboard_feature_operation: Option<(String, bool)>,
    item_action_prompt_open: bool,
    plugin_delete_prompt: Option<String>,
    presets: crate::presets::PresetStore,
    loadouts: crate::ui::loadouts::LoadoutsPanel,
    save_file_items: crate::ui::save_file_items::SaveFileItemsPanel,
}

/// load the overlay font picked in settings (bundled default when unset or
/// missing)
#[cfg(target_os = "linux")]
fn apply_overlay_font(fonts_dir: &std::path::Path, settings: &crate::config::SettingsCfg) {
    let path = Some(settings.overlay_font.as_str())
        .filter(|name| !name.is_empty())
        .and_then(|name| theme::find_font_file(fonts_dir, name));
    crate::overlay::set_font(
        path.as_deref(),
        settings.overlay_font_weight as f32,
        settings.overlay_font_bold_weight as f32,
    );
}

#[cfg(target_os = "linux")]
enum TitlebarIcon {
    Close,
    Minimize,
}

/// Hand-painted instead of a unicode glyph: the bundled font's coverage for those is
/// inconsistent across systems.
#[cfg(target_os = "linux")]
fn titlebar_icon_button(ui: &mut egui::Ui, icon: TitlebarIcon) -> egui::Response {
    let size = egui::vec2(22.0, 22.0);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let visuals = ui.style().interact(&response);
        if response.hovered() {
            ui.painter().rect_filled(rect, 2.0, visuals.bg_fill);
        }
        let stroke = egui::Stroke::new(1.3, visuals.fg_stroke.color);
        let c = rect.center();
        let h = 4.0;
        match icon {
            TitlebarIcon::Minimize => {
                ui.painter().line_segment([c - egui::vec2(h, 0.0), c + egui::vec2(h, 0.0)], stroke);
            }
            TitlebarIcon::Close => {
                ui.painter().line_segment([c - egui::vec2(h, h), c + egui::vec2(h, h)], stroke);
                ui.painter().line_segment([c - egui::vec2(h, -h), c + egui::vec2(h, -h)], stroke);
            }
        }
    }
    response
}

impl HebnixApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        crate::window_state::init(cc);
        hebnix_sdk::input::init_controllers();
        egui_extras::install_image_loaders(&cc.egui_ctx);
        crate::image_cache::install(&cc.egui_ctx);

        crate::patcher::chat_export::watch();
        let base_dir = crate::config::base_dir();
        let themes_dir = base_dir.join("themes");
        let fonts_dir = base_dir.join("fonts");
        let plugin_dir = base_dir.join("plugins");
        let _ = std::fs::create_dir_all(&themes_dir);
        let _ = std::fs::create_dir_all(&fonts_dir);
        let _ = std::fs::create_dir_all(&plugin_dir);

        let mut config = Config::load(&base_dir);
        config.restore_navigation_memory(&base_dir);
        if !config.settings.home_default_migrated {
            config.settings.default_tab = "Home".to_string();
            config.settings.home_default_migrated = true;
        }

        let error_file = base_dir.join("theme_errors.txt");
        match theme::apply_theme(
            &cc.egui_ctx,
            &themes_dir,
            &fonts_dir,
            &config.settings.theme,
        ) {
            Ok(()) => {
                let _ = std::fs::remove_file(&error_file);
            }
            Err(e) => {
                let _ = std::fs::write(
                    &error_file,
                    format!("Startup Theme Error ({}): {e}\n", config.settings.theme),
                );
                let _ = theme::apply_theme(&cc.egui_ctx, &themes_dir, &fonts_dir, "Dark");
                config.settings.theme = "Dark".to_string();
                let _ = config.save(&base_dir);
            }
        }
        theme::apply_window_opacity(&cc.egui_ctx, config.settings.window_opacity);
        #[cfg(target_os = "linux")]
        apply_overlay_font(&fonts_dir, &config.settings);
        let theme_options = theme::list_themes(&themes_dir);

        let (tx, rx) = crossbeam_channel::unbounded::<AppMsg>();
        let (control_tx, control_rx) = crossbeam_channel::unbounded();
        crate::toast::install_sink(tx.clone(), cc.egui_ctx.clone());
        {
            // what support needs first: version, game folder and build
            let rl = std::path::Path::new(&config.settings.rl_path);
            let cooked = rl.join("TAGame/CookedPCConsole");
            let game = if config.settings.rl_path.is_empty() {
                "not set (choose it in Settings > Directories)".to_string()
            } else if !cooked.is_dir() {
                format!("{} (CookedPCConsole not found, check the folder)", config.settings.rl_path)
            } else {
                match crate::patcher::backup_guard::build_id(&cooked) {
                    Ok(build) => format!("{} (build {build})", config.settings.rl_path),
                    Err(error) => format!("{} (build unknown: {error})", config.settings.rl_path),
                }
            };
            let _ = tx.send(AppMsg::Log(format!("[Core] Hebnix {} | Rocket League folder: {game}", env!("CARGO_PKG_VERSION"))));
        }
        #[cfg(windows)]
        match crate::hosts_file::startup_repair() {
            Some(Ok(backup)) => {
                let _ = tx.send(AppMsg::Log(t_args(
                    "hosts-repair-done",
                    &[("backup", backup.display().to_string().into())],
                )));
            }
            Some(Err(error)) => crate::toast::report_failed("hosts-repair", error),
            None => {}
        }
        crate::notifications::check_on_start(
            config.notification_id,
            tx.clone(),
            cc.egui_ctx.clone(),
        );

        let show_changelog = crate::maintenance::changelog_pending(&base_dir);
        let launch_marker = base_dir.join(".launch");
        if launch_marker.exists() {
            let _ = std::fs::remove_file(&launch_marker);
        }
        let tx_update = tx.clone();
        let ctx_update = cc.egui_ctx.clone();
        std::thread::Builder::new()
            .name("update-checker".into())
            .spawn(move || {
                if let Ok(info) = crate::update::fetch_info(APP_VERSION, false) {
                    let _ = tx_update.send(AppMsg::AppUpdateFetched {
                        result: Ok(info.update),
                    });
                    if show_changelog {
                        let _ = tx_update.send(AppMsg::ChangelogFetched {
                            result: Ok(info.newest_changelog),
                        });
                    }
                    ctx_update.request_repaint();
                }
            })
            .ok();

        // one-shot cleanup of what the old tailscaled-based multiplayer could
        // leave behind: a stale Tailscale DNS policy rule and the
        // HebnixTailscale service (see legacy_cleanup.rs). Registry, a short
        // socket probe and sc.exe, so it goes on its own thread rather than
        // blocking startup.
        {
            let tx = tx.clone();
            let ctx = cc.egui_ctx.clone();
            std::thread::Builder::new()
                .name("dns-policy-check".into())
                .spawn(move || {
                    let log = |msg: &str| {
                        let _ = tx.send(AppMsg::Log(msg.to_string()));
                        ctx.request_repaint();
                    };
                    crate::multiplayer_lan::clean_stale_nrpt_rule(log);
                    crate::multiplayer_lan::remove_windivert_files(&crate::config::base_dir());
                    if crate::spoofer::is_admin() {
                        crate::multiplayer_lan::remove_legacy_service(
                            &crate::config::base_dir(),
                            log,
                        );
                    }
                })
                .ok();
        }

        let stats = Arc::new(StatsClient::new("127.0.0.1", 49123));
        let (stats_tx, stats_rx) = crossbeam_channel::unbounded();
        let replay_training = crate::replay_training::ReplayTraining::default();
        let dolly_cam = crate::dolly_cam::DollyCam::new(&base_dir);
        {
            let replay_reports = replay_training.reports();
            let dolly_reports = dolly_cam.reports();
            let tx = tx.clone();
            let ctx = cc.egui_ctx.clone();
            std::thread::Builder::new()
                .name("stats-forwarder".into())
                .spawn(move || {
                    while let Ok(event) = stats_rx.recv() {
                        if replay_reports.take(&event, &ctx) || dolly_reports.take(&event, &ctx) {
                            continue;
                        }
                        let _ = tx.send(AppMsg::GameEvent(event));
                        ctx.request_repaint();
                    }
                })
                .ok();
        }

        let ws_stats = Arc::new(hebnix_sdk::stats::websocket::WsStatsClient::new(
            "127.0.0.1",
            49124,
        ));

        let monitor = Monitor::start(
            MonitorShared {
                api_port: 49123,
                statsapi_path: config.settings.statsapi_path.clone(),
                rl_path: config.settings.rl_path.clone(),
                #[cfg(target_os = "linux")]
                rl_launch: config.rl_launch.clone(),
            },
            tx.clone(),
            cc.egui_ctx.clone(),
        );

        crate::screen::init(tx.clone());
        let mut plugin_mgr = PluginManager::new(plugin_dir.clone(), tx.clone(), APP_VERSION);
        { plugin_mgr.shared.borrow_mut().local_chat_socket = Some(Arc::clone(&ws_stats)); }
        plugin_mgr.refresh(&mut config, true);
        let _ = config.save(&base_dir);

        #[cfg(target_os = "linux")]
        {
            apply_rl_documents_path(&config.settings);
            // outside Hyprland (KDE Plasma and the rest) the hotkey only
            // reliably hides and shows the window when it minimizes it
            if !config.settings.desktop_defaults_applied {
                config.settings.desktop_defaults_applied = true;
                if !winutil::is_hyprland() {
                    config.settings.minimize_to_tray = true;
                }
                let _ = config.save(&base_dir);
            }
            winutil::set_minimize_to_tray(config.settings.minimize_to_tray);
            winutil::set_hotkey_restricted(config.settings.restrict_hotkey_to_hebnix_or_rocket_league);
        }
        crate::ui::save_file_items::set_unlocked(config.settings.save_file_items_unlocked);
        let hidden = (config.settings.start_in_tray || crate::cli::tray_requested())
            && !crate::window_state::safe_rendering();
        tracing::info!(
            hidden,
            theme = %config.settings.theme,
            "main window startup settings"
        );
        let tray = Tray::new(&base_dir, "Hebnix", hidden);
        if let Some(tray) = &tray {
            tray.listen(control_tx.clone(), cc.egui_ctx.clone());
        }

        let mut hotkey = ToggleHotkey::new();
        if let Some(hk) = &mut hotkey {
            hk.rebind(&config.settings.hotkey);
        }
        let toggle_tx = control_tx.clone();
        let toggle_ctx = cc.egui_ctx.clone();
        let on_toggle = move || {
            // open on a workspace nobody is looking at: bring it here instead of hiding it.
            // Done on this thread, as a window out of view may get no redraws
            #[cfg(target_os = "linux")]
            if winutil::bring_main_window_here() {
                tracing::info!("show/hide key brought the window to this workspace");
                return;
            }
            // a window minimized on Wayland gets no redraws, so the toggle
            // below would never be handled until it is back
            #[cfg(target_os = "linux")]
            winutil::wake_minimized_main_window();
            let queued = crate::ui_work::send_toggle_control(&toggle_tx, &toggle_ctx, AppMsg::ToggleVisibility);
            tracing::info!(queued, "show/hide key pressed");
        };
        // Windows: RegisterHotKey, polling never saw the key while Rocket League had focus.
        // The few keys it cannot report are polled all the same.
        #[cfg(target_os = "windows")]
        {
            let on_toggle = std::sync::Arc::new(on_toggle);
            if let Some(hotkey) = &hotkey {
                let on_toggle = on_toggle.clone();
                hotkey.listen(move || if winutil::toggle_key_is_polled() { on_toggle() });
            }
            winutil::set_toggle_action(move || on_toggle());
            winutil::bind_toggle_key(&config.settings.hotkey);
        }
        #[cfg(not(target_os = "windows"))]
        {
            if let Some(hotkey) = &hotkey {
                hotkey.listen(on_toggle);
            }
        }

        // tags the live match for bot detection; the key is dropped while it is switched off
        let mut bot_hotkey = ToggleHotkey::new();
        if let Some(hk) = &mut bot_hotkey {
            if config.bot_detection.enabled {
                hk.rebind(&config.bot_detection.hotkey);
            }
            let tx = control_tx.clone();
            let ctx = cc.egui_ctx.clone();
            hk.listen(move || {
                let _ = crate::ui_work::send_control(&tx, &ctx, AppMsg::BotTagPressed);
            });
        }

        let panel = crate::panel::Panel::new(control_tx.clone(), cc.egui_ctx.clone());
        {
            let (tx, ctx) = (control_tx.clone(), cc.egui_ctx.clone());
            let served = crate::cli::serve(&base_dir, move |request, wait, reply| {
                if let Ok(request) = serde_json::to_value(request) {
                    let _ = crate::ui_work::send_control(&tx, &ctx, AppMsg::Cli { request, wait, reply });
                }
            });
            if let Err(error) = served {
                tracing::warn!("command line control is off: {error}");
            }
        }

        let secretsequence = crate::veryimportantfile::SecretSequenceListener::new();
        secretsequence.start();

        if let Some(hwnd) = winutil::main_window_hwnd() {
            crate::dpi_fix::install(hwnd);
            winutil::install_minimize_hook(hwnd, &cc.egui_ctx);
        } else {
            tracing::warn!("dpi_fix: main window not found at startup");
        }

        let mut workshop = WorkshopState::new(&base_dir);
        workshop.set_share_files(config.settings.p2p_file_sharing);
        workshop.fetch_catalog(tx.clone(), cc.egui_ctx.clone());

        let last_size = (config.window.width, config.window.height);
        let startup_enabled = winutil::is_startup_enabled();

        let spoofer_mgr = Arc::new(SpooferManager::new(base_dir.clone(), tx.clone()));
        {
            // Login delivery waits on the inventory poll: run it off the UI thread,
            // so a hidden or idle window doesn't slow it down.
            let spoofer = spoofer_mgr.clone();
            std::thread::spawn(move || loop {
                let _ = spoofer.native_inventory_status();
                std::thread::sleep(Duration::from_millis(100));
            });
        }

        let mut spoofer_username_enabled = false;
        let mut spoofer_username = "Hebnix".to_string();
        let mut spoofer_username_history = Vec::new();
        let mut spoofer_title_enabled = false;
        let mut spoofer_title = String::new();
        let mut spoofer_title_color = [0xE8, 0xE8, 0xE8];
        let mut spoofer_title_glow = false;
        let mut spoofer_title_glow_color = None;
        let mut title_editor = titles::TitleEditorState::default();
        let mut legacy_single_title = false;
        let mut spoofer_title_target = None;
        let mut spoofer_titles = Vec::new();
        let mut spoofer_title_copy = None;
        let mut title_only_owned = true;
        let mut spoofer_ranks = HashMap::new();

        for name in ["spoofer_settings.json", "friends.json"] {
            let path = base_dir.join(name);
            // the next save would write the defaults over whatever can still be read in it
            if std::fs::read(&path).is_ok_and(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).is_err()) {
                let _ = std::fs::rename(&path, base_dir.join(format!("{name}.bad")));
            }
        }
        if let Ok(text) = std::fs::read_to_string(base_dir.join("spoofer_settings.json")) {
            if let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) {
                spoofer_username_enabled = json
                    .get("spoofer_username_enabled")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                if let Some(s) = json.get("spoofer_username").and_then(|v| v.as_str()) {
                    spoofer_username = s.chars().take(spoofer::MAX_NAME_LENGTH).collect();
                }
                if let Some(history) = json
                    .get("spoofer_username_history")
                    .and_then(|v| v.as_array())
                {
                    let mut seen = std::collections::HashSet::new();
                    spoofer_username_history = history
                        .iter()
                        .filter_map(|value| value.as_str())
                        .map(str::trim)
                        .filter(|value| !value.is_empty())
                        .map(|value| {
                            value.chars().take(spoofer::MAX_NAME_LENGTH).collect::<String>()
                        })
                        .filter(|value| seen.insert(value.clone()))
                        .take(USERNAME_HISTORY_LIMIT)
                        .collect();
                }
                spoofer_title_enabled = json
                    .get("spoofer_title_enabled")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                title_only_owned = json.get("title_only_owned").and_then(Value::as_bool).unwrap_or(true);
                if let Some(s) = json.get("spoofer_title").and_then(|v| v.as_str()) {
                    spoofer_title = s.to_string();
                }
                if let Some(color) = json.get("spoofer_title_color").and_then(|v| v.as_str()) {
                    spoofer_title_color = parse_hex_color(color);
                }
                spoofer_title_glow = json
                    .get("spoofer_title_glow")
                    .and_then(|value| value.as_bool())
                    .unwrap_or(false);
                spoofer_title_glow_color = json.get("spoofer_title_glow_color").and_then(Value::as_str).map(parse_hex_color);
                title_editor = json.get("title_editor").and_then(|value| serde_json::from_value(value.clone()).ok()).unwrap_or_default();
                legacy_single_title = json.get("spoofer_titles").is_none();
                spoofer_title_target = json
                    .get("spoofer_title_target")
                    .and_then(|value| value.as_str())
                    .filter(|value| !value.is_empty())
                    .map(str::to_string);
                if let Some(titles) = json.get("spoofer_titles") {
                    spoofer_titles = serde_json::from_value(titles.clone()).unwrap_or_default();
                }
                spoofer_title_copy = json
                    .get("spoofer_title_copy")
                    .and_then(|value| value.as_str())
                    .filter(|value| !value.is_empty())
                    .map(str::to_string);

                if let Some(ranks_obj) = json.get("ranks").and_then(|v| v.as_object()) {
                    for (k, v) in ranks_obj {
                        if let Ok(id) = k.parse::<i32>() {
                            spoofer_ranks.insert(id, RankSpoofState::from_json(v));
                        }
                    }
                }
                if json.get("rank_display_version").is_none() {
                    // Live match data identifies Heatseeker as playlist 63.
                    // Retain an existing spoof when migrating the earlier IDs.
                    if !spoofer_ranks.contains_key(&63) {
                        if let Some(state) = spoofer_ranks
                            .remove(&34)
                            .or_else(|| spoofer_ranks.remove(&43))
                            .or_else(|| spoofer_ranks.remove(&38))
                        {
                            spoofer_ranks.insert(63, state);
                        }
                    }
                    spoofer_ranks.remove(&34);
                    spoofer_ranks.remove(&38);
                    spoofer_ranks.remove(&43);
                }
            }
        }

        // Migrate the former single-title settings into the stack once.
        if legacy_single_title && spoofer_titles.is_empty() && spoofer_title_enabled && !spoofer_title.trim().is_empty() {
            spoofer_titles.push(TitleSpoofSettings {
                text: spoofer_title.trim().chars().take(64).collect(),
                color: format!(
                    "{:02X}{:02X}{:02X}",
                    spoofer_title_color[0], spoofer_title_color[1], spoofer_title_color[2]
                ),
                glow: spoofer_title_glow,
                glow_color: spoofer_title_glow_color.map(titles::hex_color),
                target_id: spoofer_title_target.clone(),
            });
            spoofer_title.clear();
        }

        // Title editing now uses local UPK patches independently of proxy settings.
        // Keep the legacy key for compatibility; local editing is always available.
        spoofer_title_enabled = true;

        let mut spoofer_friends_enabled = false;
        let mut spoofer_friends: HashMap<String, FriendSpoofState> = HashMap::new();
        if let Ok(text) = std::fs::read_to_string(base_dir.join("friends.json")) {
            if let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) {
                spoofer_friends_enabled = json
                    .get("spoofer_friends_enabled")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                if let Some(obj) = json.get("friends").and_then(|v| v.as_object()) {
                    for (k, v) in obj {
                        if let Ok(state) = serde_json::from_value(v.clone()) {
                            spoofer_friends.insert(k.clone(), state);
                        }
                    }
                }
            }
        }

        // HTTP consumers now request elevation themselves, independently of the
        // retired master switch. A declined UAC relaunch must not loop.
        if (spoofer_username_enabled || spoofer_friends_enabled) && spoofer::http_needs_elevated_relaunch() {
            let skip_elevate = std::env::args().any(|arg| arg == spoofer::SKIP_ELEVATE_ARG);
            if !skip_elevate && spoofer::spawn_elevated_relaunch() {
                std::process::exit(0);
            }
            spoofer_username_enabled = false;
            spoofer_friends_enabled = false;
        }

        spoofer_mgr.set_username(if spoofer_username_enabled { &spoofer_username } else { "" });
        spoofer_mgr.set_titles(spoofer_titles.clone());
        spoofer_mgr.set_title_enabled(spoofer_title_enabled);

        let patcher_ball = crate::ball::PatcherState::new(&base_dir, &config);
        let patcher_boost = crate::boost_patcher::BoostPatcherState::new(&base_dir, &config);
        let patcher_decal = crate::decal_patcher::DecalPatcherState::new(&base_dir, &config);
        let patcher_car = crate::car_patcher::CarPatcherState::new(&base_dir, &config);
        let patcher_anthem = crate::patcher::anthem_patcher::AnthemPatcherState::new(&base_dir, &config);
        let swapper = crate::swapper::SwapperState::new(&base_dir);
        let owned_restart_marker = base_dir.join("enable_owned_replacements.pending");
        if owned_restart_marker.is_file() {
            let _ = std::fs::remove_file(&owned_restart_marker);

        }
        let cert_installed = spoofer::ca::is_current_installed(&base_dir);
        let rl_launch_draft = config.rl_launch.clone();
        let default_tab = Tab::from_config_key(&config.settings.default_tab);
        let default_items_mode = if config.settings.default_tab == "Colours" {
            ItemsMode::GameColours
        } else {
            ItemsMode::Patching
        };

        let discord_presence =
            crate::discord_presence::DiscordPresence::start(config.settings.discord_rich_presence);
        discord_presence.set_idle(
            &config.settings,
            hebnix_sdk::process::is_rocket_league_running(),
        );

        let mut app = Self {
            modern_navigation: None,
            #[cfg(windows)]
            pending_interface: None,
            plugin_web_preview_ids: Vec::new(),
            swapper_web_status: None,
            spawned_items_error: None,
            swapper_web_infinium: false,
            swapper_preview_ids: Vec::new(),
            base_dir: base_dir.clone(),
            pending_installs: crate::deep_link::PendingInstalls::start(&base_dir, &cc.egui_ctx),
            themes_dir,
            fonts_dir,
            plugin_dir,
            config,
            tx,
            rx,
            control_rx,
            cli_sessions: Vec::new(),
            cli_dispatch: false,
            cli_reading: false,
            cli_acted_on: None,
            cli_quit_at: None,
            stats,
            home: home::HomeState::default(),
            home_tracker: home_tracker::Tracker::new(&base_dir),
            ws_stats: Arc::clone(&ws_stats),
            stats_tx,
            monitor,
            discord_presence,
            discord_link: crate::discord_link::DiscordLinkState::new(&base_dir),
            plugin_mgr,
            tray,
            hotkey,
            bot_hotkey,
            bot_detection: crate::bot_detection::BotDetection::new(&base_dir),
            panel,
            _secretsequence: secretsequence,
            tab: default_tab,
            match_tools_page: MatchToolsPage::MatchSetup,
            freeplay_page: FreeplayPage::Practice,
            live_editor_page: LiveEditorPage::Wheels,
            plugins_subtab: PluginsSubTab::Installed,
            hebnix_settings_tab: HebnixSettingsTab::Interface,
            active_settings_page: ActiveSettingsPage::Garage,
            appearance_subtab: AppearanceSubTab::General,
            spoofer_subtab: SpooferSubTab::Username,
            patcher_subtab: PatcherSubTab::Car,
            swapper_subtab: PatcherSubTab::Swapper(crate::swapper::SwapCategory::Bodies),
            items_subtab: ItemsSubTab::Swapper,
            replays_subtab: ReplaysSubTab::AutoUploadReplays,
            replay_timeline: crate::replay_timeline::ReplayTimeline::new(&base_dir, &cc.egui_ctx),
            replay_training,
            dolly_cam,
            input_recorder: Default::default(),
            camera_state: serde_json::json!({}),
            input_playback: Default::default(),
            replay_match: String::new(),
            replay_input_sent: None,
            speed_patch: crate::speed_patch::State::default(),
            console: ConsoleState::default(),
            dev_patches: Default::default(),
            workshop,
            freeplay: Default::default(),
            rlapi_panel: crate::ui::rlapi::RlApiPanel::default(),
            auto_upload_replays: crate::auto_upload_replays::AutoUploadReplays::new(&base_dir).with_refresh_client(Arc::clone(&ws_stats)),
            replay_history_patch: Default::default(),
            hidden,
            #[cfg(target_os = "linux")]
            restore_maximized: false,
            topmost: false,
            currently_connected: false,
            last_rl_open: false,
            last_api_open: false,
            in_match: false,
            discord_match: None,
            match_ended: false,
            first_status: true,
            status_text: String::new(),
            status_color: Color32::from_rgb(0xDC, 0xE4, 0xEE),
            capturing_hotkey: false,
            theme_options,
            theme_editor: Default::default(),
            egui_spawn_picker: None,
            onboarding_queue: Vec::new(),
            onboarding_picked: Vec::new(),
            onboarding_failed: Vec::new(),
            onboarding_total: 0,
            packet_rate: None,
            port_value: None,
            web_port_value: None,
            packet_rate_edit: String::new(),
            port_edit: String::new(),
            web_port_edit: String::new(),
            current_api_port: 49123,
            selected_settings_plugin: None,
            web_plugin_settings: Default::default(),
            #[cfg(windows)]
            wry_plugin_windows: Default::default(),
            install_modal: InstallModal::default(),
            restart_notice: false,
            neko: Default::default(),
            window_mode: None,
            statsapi_notice: None,
            statsapi_apply_error: None,
            statsapi_checked: false,
            web_port_notice: None,
            startup_enabled,
            quitting: false,
            last_size,
            overlay: crate::overlay::Overlay::new(),
            native_overlay: crate::overlay::native::NativeOverlay::new(),
            menu_mod_checked: None,
            ui_ran: std::time::Instant::now(),
            shown_at: std::time::Instant::now(),
            network: Default::default(),
            toasts: Default::default(),
            toast_view: Default::default(),
            webview: None,
            overlay_unavailable_said: false,
            overlay_rect: None,
            overlay_rect_checked: None,
            #[cfg(windows)]
            obs_size: None,
            #[cfg(windows)]
            obs_unavailable_said: false,
            plugin_monitor_size: (1920.0, 1080.0),
            plugin_monitor_checked: None,
            update_info: None,
            update_downloading: false,
            #[cfg(target_os = "linux")]
            appimage_update: None,
            update_error: None,
            update_progress: Default::default(),
            maintenance: Default::default(),
            maintenance_running: false,
            edition_switch: None,
            #[cfg(windows)]
            pending_tab_rebuild: false,
            changelog_popup: None,
            notification_popup: None,
            req_clock_warning_open: false,
            epic_repair: Default::default(),
            launch_path_notice: false,
            rl_launch_setup_open: false,
            rl_launch_draft,
            rl_launch_shortcut_candidates: Vec::new(),
            rl_launch_shortcut_search: String::new(),
            spoofer_mgr,
            owned_inventory: crate::owned_inventory::OwnedInventory::default(),
            title_patcher: crate::patcher::title_patcher::TitlePatcherState::default(),
            title_only_owned,
            pending_spoofer_features: None,
            spoofer_username_enabled,
            spoofer_username,
            spoofer_username_history,
            spoofer_title_enabled,
            spoofer_title,
            spoofer_title_color,
            spoofer_title_glow,
            spoofer_title_glow_color: spoofer_title_glow_color.unwrap_or(spoofer_title_color),
            title_editor,
            profile_pictures: crate::profile_pictures::State::new(&base_dir),
            banner_border: crate::banner_border::State::new(&base_dir),
            scoreboard: Default::default(),
            menu_textures: Default::default(),
            spoofer_title_target,
            spoofer_titles,
            spoofer_title_filter: String::new(),
            spoofer_title_copy,
            spoofer_title_copy_filter: String::new(),
            title_catalog: Vec::new(),
            catalogs_loading: true,
            catalogs_loaded: false,
            catalogs_error: None,
            rank_patch: Default::default(),
            spoofer_ranks,
            spoofer_cert_installed: cert_installed,
            spoofer_certificate_prompt_open: false,
            black_infinium_prompt_open: false,
            spoofer_friends_enabled,
            spoofer_friends,
            friends_search: String::new(),
            item_clear_error: None,
            item_clear_prompt_dismissed: false,
            items_mode: default_items_mode,
            patcher_ball,
            patcher_boost,
            patcher_decal,
            patcher_car,
            patcher_anthem,
            wheel_alignment: Default::default(),
            upk_history: Default::default(),
            goal_explosion: Default::default(),
            goal_explosion_volume: Default::default(),
            forfeit_command: Default::default(),
            celebration: Default::default(),
            bots_freeplay: Default::default(),
            freeplay_checkpoint: Default::default(),
            queue_both: Default::default(),
            startup_music: Default::default(),
            custom_radio: Default::default(),
            hebnix_settings: Default::default(),
            menu_access: Default::default(),
            font_glyphs: Default::default(),
            delete_backups: Default::default(),
            chat_export: Default::default(),
            chat_test: Default::default(),
            lan_commands: Default::default(),
            chat_paste: Default::default(),
            instant_suite: Default::default(),
            ingame_menu: Default::default(),
            swapper,
            game_update: game_update::State::default(),
            colours: crate::patcher::colours::ColoursState::new(),
            colour_admin_prompt_open: false,
            admin_prompt_open: false,
            live_setup_pending: true,
            dashboard_feature_operation: None,
            item_action_prompt_open: false,
            plugin_delete_prompt: None,
            presets: crate::presets::PresetStore::new(&base_dir.clone()),
            loadouts: Default::default(),
            save_file_items: Default::default(),
        };

        if hidden {
            winutil::set_main_window_invisible(true);
            cc.egui_ctx.send_viewport_cmd(egui::ViewportCommand::MousePassthrough(true));
            #[cfg(target_os = "linux")]
            winutil::park_main_window_when_mapped();
        }
        app.plugin_mgr.shared.borrow_mut().is_gui_open = !hidden;
        app.refresh_stats_api_viewer();
        app.check_web_port();

        // Hebnix Lite never patches, spoofs or swaps: none of the setup below runs
        if crate::edition::is_lite() {
            app.save_config();
        } else {
        // Spawned inventory outlives app sessions and patch lifecycle changes.
        // Resume only an explicit selection made in Active Spawned.
        match app.spoofer_mgr.prepare_spawned_inventory_startup() {
            Ok(true) => app.check_item_clear(),
            Ok(false) => {},
            Err(error) => app.console.write(format!("[Items] Could not check pending removal: {error}")),
        }

        app.save_friends_internal();
        app.save_config();
        if let Err(error) = app.spoofer_mgr.start_lifecycle_monitor() {
            app.disable_certificate_features();
            app.console.write(format!("[Spoofer] {error}"));
        } else {
            app.evaluate_proxies();
        }
        app.sync_live_player_name();
        if app.spoofer_certificate_prompt_open || app.admin_prompt_open {
            app.set_hidden(&cc.egui_ctx, false);
        }
        fetch_catalogs(app.tx.clone(), cc.egui_ctx.clone(), &CATALOG_NAMES);
        }

        #[cfg(target_os = "linux")]
        if crate::visibility::begin_change(&cc.egui_ctx, app.hidden) {
            crate::visibility::applied(&cc.egui_ctx);
        }

        app
    }

    fn save_config(&mut self) {
        #[cfg(target_os = "linux")]
        winutil::set_hotkey_restricted(self.config.settings.restrict_hotkey_to_hebnix_or_rocket_league);
        if let Err(e) = self.config.save(&self.base_dir) {
            self.console
                .write(format!("[Console] Failed to save config: {e}"));
        }

        let mut map = serde_json::Map::new();
        for (k, v) in &self.spoofer_ranks {
            map.insert(k.to_string(), v.to_json());
        }
        let json_obj = serde_json::json!({
            "spoofer_master": self.http_spoofer_features().any(),
            "spoofer_username_enabled": self.spoofer_username_enabled,
            "spoofer_username": self.spoofer_username,
            "spoofer_username_history": self.spoofer_username_history,
            "spoofer_title_enabled": self.spoofer_title_enabled,
            "spoofer_title": self.spoofer_title,
            "spoofer_title_color": format!("{:02X}{:02X}{:02X}", self.spoofer_title_color[0], self.spoofer_title_color[1], self.spoofer_title_color[2]),
            "spoofer_title_glow": self.spoofer_title_glow,
            "spoofer_title_glow_color": titles::hex_color(self.spoofer_title_glow_color),
            "title_editor": self.title_editor,
            "spoofer_title_target": self.spoofer_title_target,
            "spoofer_titles": self.spoofer_titles,
            "spoofer_title_copy": self.spoofer_title_copy,
            "title_only_owned": self.title_only_owned,
            "rank_display_version": 1,
            "ranks": map,
        });

        let _ = crate::patcher::upk_history::replace(
            &self.base_dir.join("spoofer_settings.json"),
            serde_json::to_string_pretty(&json_obj).unwrap_or_default().as_bytes(),
        );

        // Persist patch status beside the currently selected game too.  This
        // keeps Steam and Epic active-state manifests independent across both
        // app restarts and live store switches.
        // Lite never writes into the game folder
        if !crate::edition::is_lite() {
            let game_root = self.config.settings.rl_path.clone();
            self.remember_patcher_state(&game_root);
        }
    }

    fn remember_username_spoof(&mut self) {
        let name: String = self
            .spoofer_username
            .trim()
            .chars()
            .take(spoofer::MAX_NAME_LENGTH)
            .collect();
        if name.is_empty() {
            return;
        }
        self.spoofer_username_history.retain(|saved| saved != &name);
        self.spoofer_username_history.insert(0, name);
        self.spoofer_username_history.truncate(USERNAME_HISTORY_LIMIT);
    }

    fn apply_downloaded_catalogs(
        &mut self,
        catalogs: HashMap<String, Value>,
    ) -> Result<(), String> {
        let titles = titles_from_catalog(
            catalogs
                .get("titles")
                .ok_or_else(|| "The titles catalog was not downloaded".to_string())?,
        )?;
        let skins = catalogs
            .get("skins")
            .ok_or_else(|| "The skins catalog was not downloaded".to_string())?;
        let bodies = std::sync::Arc::new(
            catalogs
                .get("bodies")
                .cloned()
                .ok_or_else(|| "The bodies catalog was not downloaded".to_string())?,
        );
        self.swapper.set_catalogs(&catalogs)?;
        if let Some(anthems) = catalogs.get("anthems") {
            self.patcher_anthem.set_catalog(anthems.clone());
        }
        self.wheel_alignment.set_catalog(&bodies);
        self.patcher_decal.set_catalogs(skins, bodies.clone())?;
        self.patcher_car.set_catalog(bodies)?;
        self.title_catalog = titles;
        self.title_editor.invalidate_catalog();
        Ok(())
    }

    fn reload_catalogs(&mut self, ctx: &egui::Context) {
        if self.catalogs_loading {
            return;
        }
        self.catalogs_loading = true;
        self.catalogs_error = None;
        fetch_catalogs(self.tx.clone(), ctx.clone(), &CATALOG_NAMES);
    }

    fn enable_rlapi(&mut self) {
        self.rlapi_panel.complete(Err(spoofer::WEBSOCKET_UNAVAILABLE.into()));
    }

    fn render_rlapi_tab(&mut self, ui: &mut egui::Ui) {
        use crate::ui::rlapi::Action;
        ui.weak(spoofer::WEBSOCKET_UNAVAILABLE);
        ui.disable();
        let session = hebnix_sdk::rlapi::session::shared_game_session();
        let status = if self.rlapi_panel.starting {
            t("rlapi-enabling-capture").into()
        } else {
            session.status()
        };
        match self
            .rlapi_panel
            .show(ui, session.enabled(), session.connected(), &status)
        {
            Some(Action::Enable) => self.enable_rlapi(),
            Some(Action::Disable) => self.spoofer_mgr.disable_rlapi(),
            Some(Action::Send { service, body }) => {
                let tx = self.tx.clone();
                std::thread::spawn(move || {
                    let result = session.request(&service, body);
                    let _ = tx.send(AppMsg::RlApiResponse(result));
                });
            }
            None => {}
        }
    }

    /// Whether any package patch is running. Only one may run at a time:
    /// each edits the live game files, and two at once collide.
    fn any_patch_busy(&self) -> bool {
        self.patcher_ball.processing_target.is_some()
        || self.patcher_boost.processing_target.is_some()
        || self.patcher_decal.processing_target.is_some()
        || self.patcher_anthem.busy() || self.colours.busy()
        || self.wheel_alignment.busy() || self.speed_patch.busy() || self.goal_explosion.busy() || self.goal_explosion_volume.busy() || self.forfeit_command.busy() || self.celebration.busy() || self.bots_freeplay.busy() || self.freeplay_checkpoint.busy() || self.startup_music.busy() || self.custom_radio.busy() || self.hebnix_settings.busy() || self.menu_access.busy() || self.font_glyphs.busy() || self.chat_export.busy() || self.chat_test.busy() || self.lan_commands.busy() || self.chat_paste.busy() || self.instant_suite.busy()
        || self.title_patcher.busy() || self.rank_patch.busy() || self.swapper.busy()
        || self.scoreboard.busy()
        || self.workshop.maintenance_busy()
        || self.freeplay.patch_busy()
        || self.replay_history_patch.busy()
        || self.profile_pictures.feature_busy()
        || self.banner_border.busy()
        || crate::patcher::live_cosmetics::busy()
    }

    fn page_tabs<T: Copy + PartialEq>(ui: &mut egui::Ui, current: &mut T, pages: &[(T, &str)]) {
        ui.horizontal_wrapped(|ui| {
            for &(page, label) in pages {
                ui.selectable_value(current, page, t(label));
            }
        });
    }

    fn game_mod_visible(&self, id: &str) -> bool {
        // a mod's own bindings are "<mod>.<action>"
        let id = id.split_once('.').map_or(id, |(module, _)| module);
        match self.tab {
            Tab::Freeplay if self.freeplay_page == FreeplayPage::BotsAndPodium => {
                matches!(id, "bots-freeplay" | "celebration")
            }
            Tab::Freeplay if self.freeplay_page == FreeplayPage::Checkpoint => id == "freeplay-checkpoint",
            Tab::GameMods => match self.match_tools_page {
                MatchToolsPage::MatchSetup => matches!(id, "forfeit" | "instant-suite" | "queue-casual-competitive" | "menu-access" | "font-glyphs" | "hebnix-settings"),
                MatchToolsPage::Chat => matches!(id, "chat-export" | "chat-paste" | "chat-test"),
                MatchToolsPage::LanHosting => id == "lan-commands",
            },
            _ => false,
        }
    }

    fn render_game_mods_tab(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical()
            .id_salt("game_mods_options")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let cooked_pc = PathBuf::from(&self.config.settings.rl_path).join("TAGame").join("CookedPCConsole");
                let backups_dir = cooked_pc.join("Backups");
                // another patch running greys out every panel but its own
                let locked = self.any_patch_busy();
                if self.game_mod_visible("forfeit") {
                    crate::i18n::layout::bordered_panel(ui, |ui| {
                        ui.add_enabled_ui(!locked || self.forfeit_command.busy(), |ui| {
                            if self.forfeit_command.render(ui, &cooked_pc, &backups_dir, &mut self.config.game_mods.forfeit_key, &mut self.config.game_mods.forfeit_pad) {
                                self.save_config();
                            }
                        });
                    });
                    ui.add_space(8.0);
                }
                if self.game_mod_visible("instant-suite") {
                    crate::i18n::layout::bordered_panel(ui, |ui| {
                        ui.add_enabled_ui(!locked || self.instant_suite.busy(), |ui| {
                            if self.instant_suite.render(ui, &cooked_pc, &backups_dir, &mut self.config.game_mods) {
                                self.save_config();
                            }
                        });
                    });
                    ui.add_space(8.0);
                }
                // Hidden for now: queueing both ships as the queue-both dev patch.
                // if self.game_mod_visible("queue-casual-competitive") {
                //     crate::i18n::layout::bordered_panel(ui, |ui| {
                //         ui.add_enabled_ui(!locked || self.queue_both.busy(), |ui| {
                //             self.queue_both.render(ui, &cooked_pc);
                //         });
                //     });
                //     ui.add_space(8.0);
                // }
                if self.game_mod_visible("chat-paste") {
                    crate::i18n::layout::bordered_panel(ui, |ui| {
                        ui.add_enabled_ui(!locked || self.chat_paste.busy(), |ui| {
                            let rules = self.title_rules();
                            self.chat_paste.render(ui, &cooked_pc, &backups_dir, rules, |error| {
                                self.console.write(format!("[Chat Paste] {error}"));
                            });
                        });
                    });
                    ui.add_space(8.0);
                }
                if self.game_mod_visible("chat-export") {
                    crate::i18n::layout::bordered_panel(ui, |ui| {
                        ui.add_enabled_ui(!locked || self.chat_export.busy(), |ui| {
                            self.chat_export.render(ui, &cooked_pc, &backups_dir);
                        });
                    });
                    ui.add_space(8.0);
                }
                if self.game_mod_visible("chat-test") {
                    crate::i18n::layout::bordered_panel(ui, |ui| {
                        ui.add_enabled_ui(!locked || self.chat_test.busy(), |ui| {
                            self.chat_test.render(ui, &cooked_pc, &self.ws_stats);
                        });
                    });
                    ui.add_space(8.0);
                }
                if self.game_mod_visible("lan-commands") {
                    crate::i18n::layout::bordered_panel(ui, |ui| {
                        ui.add_enabled_ui(!locked || self.lan_commands.busy(), |ui| {
                            self.lan_commands.render(ui, &cooked_pc, &backups_dir, |error| {
                                self.console.write(format!("[LAN chat commands] {error}"));
                            });
                        });
                    });
                    ui.add_space(8.0);
                }
                if self.game_mod_visible("bots-freeplay") {
                    crate::i18n::layout::bordered_panel(ui, |ui| {
                        ui.add_enabled_ui(!locked || self.bots_freeplay.busy(), |ui| {
                            if self.bots_freeplay.render(ui, &cooked_pc, &backups_dir, &mut self.config.game_mods.bots_freeplay_key, &mut self.config.game_mods.bots_freeplay_pad) {
                                self.save_config();
                            }
                        });
                    });
                    ui.add_space(8.0);
                }
                if self.game_mod_visible("freeplay-checkpoint") {
                    crate::i18n::layout::bordered_panel(ui, |ui| {
                        ui.add_enabled_ui(!locked || self.freeplay_checkpoint.busy(), |ui| {
                            if self.freeplay_checkpoint.render(ui, &cooked_pc, &mut self.config.game_mods, self.config.settings.live_cosmetics_enabled) {
                                self.save_config();
                                if let Err(error) = crate::patcher::live_cosmetics::sync_game_options(&cooked_pc, &self.config.game_mods) {
                                    self.console.write(format!("[Live Game Mods] {error}"));
                                }
                            }
                        });
                    });
                    ui.add_space(8.0);
                }
                if self.game_mod_visible("celebration") {
                    crate::i18n::layout::bordered_panel(ui, |ui| {
                        ui.add_enabled_ui(!locked || self.celebration.busy(), |ui| {
                            if self.celebration.render(ui, &cooked_pc, &backups_dir, &mut self.config.game_mods.celebration_key, &mut self.config.game_mods.celebration_pad) {
                                self.save_config();
                            }
                        });
                    });
                    ui.add_space(8.0);
                }
                if self.game_mod_visible("menu-access") {
                    crate::i18n::layout::bordered_panel(ui, |ui| {
                        ui.add_enabled_ui(!locked || self.menu_access.busy(), |ui| {
                            self.menu_access.render(ui, &cooked_pc, &backups_dir);
                        });
                    });
                    ui.add_space(8.0);
                }
                if self.game_mod_visible("font-glyphs") {
                    crate::i18n::layout::bordered_panel(ui, |ui| {
                        ui.add_enabled_ui(!locked || self.font_glyphs.busy(), |ui| {
                            self.font_glyphs.render(ui, &cooked_pc, &backups_dir);
                        });
                    });
                    ui.add_space(8.0);
                }
                if self.game_mod_visible("hebnix-settings") {
                    crate::i18n::layout::bordered_panel(ui, |ui| {
                        ui.add_enabled_ui(!locked || self.hebnix_settings.busy(), |ui| {
                            self.hebnix_settings.render(ui, &cooked_pc);
                        });
                    });
                    ui.add_space(8.0);
                }
            });
    }

    fn render_replay_auto_upload_tab(&mut self, ui: &mut egui::Ui) {
        let mut config_changed = false;
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.heading("Auto Save + Upload");
            ui.separator();
            ui.label("Replay history is checked when a match ends or is left while Rocket League is open.");
            let locked = self.any_patch_busy() && !self.replay_history_patch.busy();
            ui.add_enabled_ui(!locked, |ui| self.replay_history_patch.show(ui));
            ui.add_enabled_ui(self.replay_history_patch.enabled(), |ui| {
                config_changed |= ui
                    .checkbox(
                        &mut self.config.replay_upload.save_locally,
                        "Save replays locally",
                    )
                    .changed();
                config_changed |= ui
                    .checkbox(
                        &mut self.config.replay_upload.upload_enabled,
                        "Upload to ballchasing.com",
                    )
                    .changed();
            });
            ui.add_enabled_ui(self.config.replay_upload.upload_enabled, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label("API key:");
                    config_changed |= ui
                        .add(
                            egui::TextEdit::singleline(&mut self.config.replay_upload.api_key)
                                .password(true)
                                .desired_width(ui.available_width()),
                        )
                        .changed();
                });
            });
            ui.add_enabled_ui(self.replay_history_patch.enabled(), |ui| {
                config_changed |= ui
                    .checkbox(
                        &mut self.config.replay_upload.fiftyfifty_enabled,
                        "Upload to fiftyfifty",
                    )
                    .on_hover_text("Replays uploaded to fiftyfifty are always public.")
                    .changed();
            });
            ui.add_enabled_ui(self.config.replay_upload.fiftyfifty_enabled, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label("API key:");
                    config_changed |= ui
                        .add(
                            egui::TextEdit::singleline(
                                &mut self.config.replay_upload.fiftyfifty_api_key,
                            )
                            .password(true)
                            .desired_width(ui.available_width()),
                        )
                        .changed();
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label("Group ID or link (optional):");
                    config_changed |= ui
                        .text_edit_singleline(&mut self.config.replay_upload.fiftyfifty_group_id)
                        .changed();
                });
            });
        });
        ui.add_space(8.0);
        let check_now = egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.heading("Replay Details");
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                ui.label("Replay name:");
                config_changed |= ui
                    .add(
                        egui::TextEdit::singleline(&mut self.config.replay_upload.naming_template)
                            .desired_width(ui.available_width()),
                    )
                    .changed();
            });
            ui.label(
                egui::RichText::new(
                    "Placeholders: {date}  {time}  {time24}  {winning_team}  {gamemode}  {map}  {match_guid}",
                )
                .small()
                .weak(),
            );
            ui.add_enabled_ui(self.config.replay_upload.upload_enabled, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label("Ballchasing visibility:");
                    egui::ComboBox::from_id_salt("replay_upload_visibility")
                        .selected_text(&self.config.replay_upload.visibility)
                        .show_ui(ui, |ui| {
                            for visibility in ["private", "unlisted", "public"] {
                                config_changed |= ui
                                    .selectable_value(
                                        &mut self.config.replay_upload.visibility,
                                        visibility.to_string(),
                                        visibility,
                                    )
                                    .changed();
                            }
                        });
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label("Ballchasing group ID (optional):");
                    config_changed |= ui
                        .text_edit_singleline(&mut self.config.replay_upload.group_id)
                        .changed();
                });
            });
            config_changed |= ui
                .checkbox(
                    &mut self.config.replay_upload.debug_logging,
                    "Debug logging",
                )
                .changed();
            ui
                .add_enabled(
                    self.replay_options_enabled(),
                    egui::Button::new("Check latest matches now"),
                )
                .clicked()
        }).inner;
        if config_changed {
            self.replay_upload_settings_changed();
        }
        if check_now {
            self.check_replay_upload(ui.ctx());
        }
        ui.add_space(8.0);
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.heading("Status");
            ui.separator();
            if self.config.replay_upload.upload_enabled
                && self.config.replay_upload.api_key.trim().is_empty()
            {
                ui.colored_label(
                    egui::Color32::YELLOW,
                    "Enter a ballchasing.com API key to upload replays.",
                );
            }
            if self.config.replay_upload.fiftyfifty_enabled {
                if self.config.replay_upload.fiftyfifty_api_key.trim().is_empty() {
                    ui.colored_label(
                        egui::Color32::YELLOW,
                        "Enter a fiftyfifty API key to upload replays.",
                    );
                }
                if let Err(error) = crate::auto_upload_replays::fiftyfifty_group(
                    &self.config.replay_upload.fiftyfifty_group_id,
                ) {
                    ui.colored_label(egui::Color32::YELLOW, format!("fiftyfifty: {error}"));
                }
            }
            self.auto_upload_replays.show_status(ui);
        });
    }

    fn replay_upload_settings_changed(&mut self) {
        self.auto_upload_replays.stop();
        self.save_config();
        self.evaluate_proxies();
    }

    fn check_replay_upload(&mut self, ctx: &egui::Context) {
        if self.replay_options_enabled() {
            self.auto_upload_replays.check(
                &self.config.replay_upload,
                Path::new(&self.config.settings.rl_path),
                &self.config.rl_launch,
                self.tx.clone(),
                ctx.clone(),
                true,
            );
        }
    }
    fn process_preset_operations(
        &mut self,
        cooked_pc: &std::path::Path,
        backups_dir: &std::path::Path,
        ctx: &egui::Context,
    ) {
        self.patcher_ball.poll_ops(&self.tx, ctx, &mut self.config);
        self.patcher_boost.poll_ops(&self.tx, &mut self.config);
        self.patcher_decal
            .handle_op_result(&self.tx, &mut self.config);
        self.colours.poll();
        if !self.colours.is_busy()
            && let Some(cars) = self.presets.pending_cars.take()
        {
            // a preset's colours join the custom car colours, so the Colours page
            // shows them ticked and a later Apply keeps their palette cells
            self.colours.add_custom_colours(
                backups_dir,
                [cars.blue_primary, cars.orange_primary, cars.blue_accent, cars.orange_accent]
                    .into_iter()
                    .flatten()
                    .chain(cars.extra),
            );
            self.colours.begin(
                crate::patcher::colours::ColourAction::Apply,
                cooked_pc,
                backups_dir,
                &self.tx,
                ctx,
            );
        }
        if self.patcher_ball.processing_target.is_none()
            && self.patcher_ball.active_ball.is_none()
            && let Some(name) = self.presets.pending_ball.take()
            && let Err(error) =
                self.patcher_ball
                    .begin_apply_named(&name, cooked_pc, backups_dir, &self.tx, ctx)
        {
            self.presets
                .status
                .push_str(&format!("\nSkipped ball '{name}': {error}"));
            self.presets
                .missing
                .push(crate::presets::MissingItem::Patch {
                    kind: "ball".into(),
                    key: None,
                });
        }
        if self.patcher_boost.processing_target.is_none()
            && self.patcher_boost.active_boost.is_none()
            && let Some(name) = self.presets.pending_boost.take()
            && let Err(error) =
                self.patcher_boost
                    .begin_apply_named(&name, cooked_pc, backups_dir, &self.tx, ctx)
        {
            self.presets
                .status
                .push_str(&format!("\nSkipped boost '{name}': {error}"));
            self.presets
                .missing
                .push(crate::presets::MissingItem::Patch {
                    kind: "boost".into(),
                    key: None,
                });
        }
        if self.patcher_decal.processing_target.is_none() && !self.presets.pending_decals.is_empty()
        {
            let (key, name) = self.presets.pending_decals.remove(0);
            let (car, skin) = key
                .split_once('|')
                .map(|(car, skin)| (car.to_string(), skin.to_string()))
                .unwrap_or_default();
            if let Err(error) = self.patcher_decal.apply_decal_to_skin(
                &name,
                &car,
                &skin,
                1.0,
                cooked_pc,
                backups_dir,
                &self.tx,
                ctx,
            ) {
                self.presets
                    .status
                    .push_str(&format!("\nSkipped decal '{name}': {error}"));
                self.presets
                    .missing
                    .push(crate::presets::MissingItem::Patch {
                        kind: "decals".into(),
                        key: Some(key),
                    });
            }
        }
    }

    fn apply_selected_preset(
        &mut self,
        cooked_pc: &std::path::Path,
        backups_dir: &std::path::Path,
        ctx: &egui::Context,
    ) {
        if crate::messages::block_item_action_if_game_running(&self.tx) {
            return;
        }
        let Some(preset) = self.presets.presets.get(self.presets.selected).cloned() else {
            return;
        };
        self.presets.missing.clear();
        self.presets.pending_ball = None;
        self.presets.pending_boost = None;
        self.presets.pending_decals.clear();
        self.presets.pending_cars = None;
        let swap_report = self
            .swapper
            .apply_preset_swaps(&preset.swaps, cooked_pc, backups_dir);
        self.presets.missing.extend(
            swap_report
                .skipped_indexes
                .iter()
                .copied()
                .map(crate::presets::MissingItem::Swap),
        );
        let mut messages = swap_report.skipped;
        let mut queued = 0usize;
        if preset.include_patches {
            let patches = preset.patches.as_object();
            if let Some(name) = patches.and_then(|p| p.get("ball")).and_then(|v| v.as_str()) {
                if !self.patcher_ball.balls.iter().any(|item| item.name == name) {
                    messages.push(format!("Ball '{name}' is not installed locally"));
                    self.presets
                        .missing
                        .push(crate::presets::MissingItem::Patch {
                            kind: "ball".into(),
                            key: None,
                        });
                } else if self.patcher_ball.active_ball.is_some() {
                    self.presets.pending_ball = Some(name.to_string());
                    self.patcher_ball
                        .begin_restore(cooked_pc, backups_dir, &self.tx, ctx);
                    queued += 1;
                } else if let Err(error) =
                    self.patcher_ball
                        .begin_apply_named(name, cooked_pc, backups_dir, &self.tx, ctx)
                {
                    messages.push(error);
                } else {
                    queued += 1;
                }
            }
            if let Some(name) = patches
                .and_then(|p| p.get("boost"))
                .and_then(|v| v.as_str())
            {
                if !self
                    .patcher_boost
                    .boosts
                    .iter()
                    .any(|item| item.name == name)
                {
                    messages.push(format!("Boost '{name}' is not installed locally"));
                    self.presets
                        .missing
                        .push(crate::presets::MissingItem::Patch {
                            kind: "boost".into(),
                            key: None,
                        });
                } else if self.patcher_boost.active_boost.is_some() {
                    self.presets.pending_boost = Some(name.to_string());
                    self.patcher_boost
                        .begin_restore(cooked_pc, backups_dir, &self.tx, ctx);
                    queued += 1;
                } else if let Err(error) = self.patcher_boost.begin_apply_named(
                    name,
                    cooked_pc,
                    backups_dir,
                    &self.tx,
                    ctx,
                ) {
                    messages.push(error);
                } else {
                    queued += 1;
                }
            }
            if let Some(cars) = patches
                .and_then(|p| p.get("car_colours"))
                .filter(|v| !v.is_null())
                .and_then(|v| serde_json::from_value::<crate::patcher::colours::CarColours>(v.clone()).ok())
            {
                if !spoofer::is_admin()
                    && crate::patcher::colours::needs_admin(cooked_pc)
                {
                    messages.push(if cfg!(target_os = "linux") {
                        "Car colours can't be written: make the game folder writable by your user".into()
                    } else {
                        "Car colours need administrator rights; apply them from the Colours tab".into()
                    });
                } else {
                    self.presets.pending_cars = Some(cars);
                    queued += 1;
                }
            }
            if let Some(decals) = patches
                .and_then(|p| p.get("decals"))
                .and_then(|v| v.as_object())
            {
                for (key, value) in decals {
                    let Some(name) = value.as_str() else { continue };
                    let Some((car, skin)) = key.split_once('|') else {
                        messages.push(format!("Decal '{name}' has an invalid target"));
                        self.presets
                            .missing
                            .push(crate::presets::MissingItem::Patch {
                                kind: "decals".into(),
                                key: Some(key.clone()),
                            });
                        continue;
                    };
                    if self.patcher_decal.preset_item_available(name, car, skin) {
                        self.presets.pending_decals.push((key.clone(), name.into()));
                        queued += 1;
                    } else {
                        messages.push(format!(
                            "Decal '{name}' or its target '{key}' is not installed locally"
                        ));
                        self.presets
                            .missing
                            .push(crate::presets::MissingItem::Patch {
                                kind: "decals".into(),
                                key: Some(key.clone()),
                            });
                    }
                }
            }
            if let Some(cars) = patches
                .and_then(|p| p.get("cars"))
                .and_then(|v| v.as_object())
            {
                for (target, value) in cars {
                    let Some(name) = value.as_str() else { continue };
                    if let Err(error) = self.patcher_car.apply_preset(
                        name,
                        target,
                        cooked_pc,
                        backups_dir,
                        &self.tx,
                        &mut self.config,
                    ) {
                        messages.push(format!("Car '{name}': {error}"));
                        self.presets
                            .missing
                            .push(crate::presets::MissingItem::Patch {
                                kind: "cars".into(),
                                key: Some(target.clone()),
                            });
                    } else {
                        queued += 1;
                    }
                }
            }
        }
        self.presets.status = format!(
            "Applied {} swap(s); queued/applied {queued} patch item(s).",
            swap_report.applied
        );
        if !messages.is_empty() {
            self.presets.status.push_str("\nSkipped items:\n- ");
            self.presets.status.push_str(&messages.join("\n- "));
        }
        self.process_preset_operations(cooked_pc, backups_dir, ctx);
    }

    fn capture_preset(&self, backups_dir: &std::path::Path) -> crate::presets::Preset {
        let swaps = std::fs::read(backups_dir.join("swapper_swaps.json"))
            .ok()
            .and_then(|b| serde_json::from_slice::<Vec<serde_json::Value>>(&b).ok())
            .unwrap_or_default();
        let patches = if self.presets.include_patches {
            serde_json::json!({
                "ball": self.patcher_ball.active_ball,
                "boost": self.patcher_boost.active_boost,
                "decals": self.patcher_decal.active_decals,
                "cars": self.patcher_car.active_cars,
                "car_colours": self.colours.settings.car_colours_patch(),
            })
        } else {
            serde_json::Value::Null
        };
        crate::presets::Preset {
            name: self.presets.name_edit.trim().to_string(),
            include_patches: self.presets.include_patches,
            patches,
            swaps,
        }
    }

    fn render_presets_tab(
        &mut self,
        ui: &mut egui::Ui,
        cooked_pc: &std::path::Path,
        backups_dir: &std::path::Path,
        ctx: &egui::Context,
    ) {
        self.process_preset_operations(cooked_pc, backups_dir, ctx);
        crate::i18n::layout::bordered_panel(ui, |ui| {
            ui.heading(t("studio-swap-presets"));
            ui.separator();
            ui.label(t("presets-save-and-restore-named-collections-of"));
            ui.horizontal(|ui| {
                ui.label(t("presets-name"));
                ui.text_edit_singleline(&mut self.presets.name_edit);
                ui.checkbox(
                    &mut self.presets.include_patches,
                    t("presets-include-patches"),
                );
                if ui.button(t("presets-save-preset")).clicked() {
                    let preset = self.capture_preset(backups_dir);
                    if let Err(error) = self.presets.save(preset) {
                        self.console.write(format!("[Presets] {error}"));
                    }
                }
            });
            ui.horizontal(|ui| {
                if ui.button(t("btn-refresh")).clicked() {
                    self.presets.refresh();
                }
                if ui.button(t("presets-import-json")).clicked() || crate::file_pick::ready("app:2339") {
                    if let Some(file) = crate::file_pick::file("app:2339", rfd::FileDialog::new()
                        .add_filter(t("presets-json"), &["json"])
                        )
                    {
                        if let Ok(bytes) = std::fs::read(file) {
                            if let Ok(preset) = serde_json::from_slice::<crate::presets::Preset>(&bytes)
                            {
                                let _ = self.presets.save(preset);
                            }
                        }
                    }
                }
            });
            ui.separator();
            if self.presets.presets.is_empty() {
                ui.weak(t("presets-no-presets-saved"));
            } else {
                let names: Vec<String> = self
                    .presets
                    .presets
                    .iter()
                    .map(|p| p.name.clone())
                    .collect();
                egui::ComboBox::from_id_salt("preset_select")
                    .selected_text(&names[self.presets.selected])
                    .show_ui(ui, |ui| {
                        for (index, name) in names.iter().enumerate() {
                            ui.selectable_value(&mut self.presets.selected, index, name);
                        }
                    });
                ui.horizontal(|ui| {
                    if ui.button("Apply Preset").clicked() {
                        self.apply_selected_preset(cooked_pc, backups_dir, ctx);
                    }
                    if ui.button("Edit Preset").clicked() {
                        self.presets.begin_edit_selected();
                    }
                    if ui.button(t("presets-delete")).clicked() {
                        self.presets.delete_selected();
                    }
                });
            }
        });
        let editing = self.presets.editing.is_some();
        let mut save_edit = false;
        let mut cancel_edit = false;
        if let Some(draft) = self.presets.editing.as_mut() {
            ui.group(|ui| {
                ui.strong("Edit preset");
                ui.horizontal(|ui| {
                    ui.label(t("presets-name"));
                    ui.text_edit_singleline(&mut draft.name);
                    ui.checkbox(&mut draft.include_patches, t("presets-include-patches"));
                });
                let mut remove_swap = None;
                for (index, swap) in draft.swaps.iter().enumerate() {
                    ui.horizontal(|ui| {
                        let source = swap
                            .get("source_name")
                            .and_then(|v| v.as_str())
                            .unwrap_or("?");
                        let target = swap
                            .get("target_name")
                            .and_then(|v| v.as_str())
                            .unwrap_or("?");
                        ui.label(source);
                        let arrow =
                            ui.allocate_response(egui::vec2(18.0, 18.0), egui::Sense::hover());
                        let visuals = ui.style().interact(&arrow);
                        let center = arrow.rect.center();
                        ui.painter().line_segment(
                            [
                                center + egui::vec2(-3.5, -3.5),
                                center + egui::vec2(0.0, 0.0),
                            ],
                            visuals.fg_stroke,
                        );
                        ui.painter().line_segment(
                            [
                                center + egui::vec2(0.0, 0.0),
                                center + egui::vec2(-3.5, 3.5),
                            ],
                            visuals.fg_stroke,
                        );
                        ui.label(target);
                        if ui.small_button("Remove").clicked() {
                            remove_swap = Some(index);
                        }
                    });
                }
                if let Some(index) = remove_swap {
                    draft.swaps.remove(index);
                }
                let mut remove_patch = None;
                if let Some(patches) = draft.patches.as_object() {
                    for (kind, value) in patches {
                        if let Some(entries) = value.as_object() {
                            for (key, item) in entries {
                                ui.horizontal(|ui| {
                                    ui.label(format!("{kind} / {key}: {item}"));
                                    if ui.small_button("Remove").clicked() {
                                        remove_patch = Some((kind.clone(), Some(key.clone())));
                                    }
                                });
                            }
                        } else if !value.is_null() {
                            ui.horizontal(|ui| {
                                ui.label(format!("{kind}: {value}"));
                                if ui.small_button("Remove").clicked() {
                                    remove_patch = Some((kind.clone(), None));
                                }
                            });
                        }
                    }
                }
                if let Some((kind, key)) = remove_patch {
                    if let Some(patches) = draft.patches.as_object_mut() {
                        if let Some(key) = key {
                            if let Some(entries) =
                                patches.get_mut(&kind).and_then(|v| v.as_object_mut())
                            {
                                entries.remove(&key);
                            }
                        } else {
                            patches.remove(&kind);
                        }
                    }
                }
                ui.horizontal(|ui| {
                    if ui.button("Save Changes").clicked() {
                        save_edit = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel_edit = true;
                    }
                });
            });
        }
        if save_edit && let Err(error) = self.presets.save_edit() {
            self.presets.status = error;
        }
        if cancel_edit {
            self.presets.cancel_edit();
        }
        if !editing && let Some(preset) = self.presets.presets.get(self.presets.selected) {
            ui.add_space(8.0);
            ui.strong(format!(
                "{}{}",
                preset.name,
                if preset.include_patches {
                    " (with patches)"
                } else {
                    " (swaps only)"
                }
            ));
            for swap in &preset.swaps {
                let source = swap
                    .get("source_name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("?");
                let target = swap
                    .get("target_name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("?");
                ui.horizontal(|ui| {
                    ui.label(source);
                    let arrow = ui.allocate_response(egui::vec2(18.0, 18.0), egui::Sense::hover());
                    let visuals = ui.style().interact(&arrow);
                    let center = arrow.rect.center();
                    ui.painter().line_segment(
                        [
                            center + egui::vec2(-3.5, -3.5),
                            center + egui::vec2(0.0, 0.0),
                        ],
                        visuals.fg_stroke,
                    );
                    ui.painter().line_segment(
                        [
                            center + egui::vec2(0.0, 0.0),
                            center + egui::vec2(-3.5, 3.5),
                        ],
                        visuals.fg_stroke,
                    );
                    ui.label(target);
                });
            }
            if let Some(obj) = preset.patches.as_object() {
                for (kind, value) in obj {
                    if !value.is_null() {
                        ui.label(format!("{kind}: {value}"));
                    }
                }
            }
        }
        if !self.presets.status.is_empty() {
            ui.separator();
            ui.label(&self.presets.status);
        }
        if !self.presets.missing.is_empty() {
            ui.horizontal(|ui| {
                if ui.button("Remove Missing Items from Preset").clicked()
                    && let Err(error) = self.presets.remove_missing_selected()
                {
                    self.presets.status = error;
                }
                if ui.button("Ignore Missing Items").clicked() {
                    self.presets.missing.clear();
                    self.presets.status.clear();
                }
            });
        }
        ui.separator();
        ui.strong("Preset Key");
        ui.label("Share or paste a base64 preset key. Imported items remain listed even when their local files are missing.");
        ui.add(
            egui::TextEdit::multiline(&mut self.presets.preset_key)
                .desired_rows(3)
                .desired_width(f32::INFINITY),
        );
        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    !self.presets.presets.is_empty(),
                    egui::Button::new("Show Preset Key"),
                )
                .clicked()
            {
                match self.presets.selected_key() {
                    Ok(key) => self.presets.preset_key = key,
                    Err(error) => self.presets.status = error,
                }
            }
            if ui.button("Import Preset").clicked() {
                let key = self.presets.preset_key.clone();
                match self.presets.import_key(&key) {
                    Ok(()) => {
                        self.presets.status =
                            "Preset imported. Missing local items will be skipped when applied."
                                .into()
                    }
                    Err(error) => self.presets.status = error,
                }
            }
        });
    }

    fn save_friends_internal(&self) {
        let mut to_save = HashMap::new();
        for (id, state) in &self.spoofer_friends {
            if !state.spoofed_name.trim().is_empty() {
                to_save.insert(id.clone(), state.clone());
            }
        }
        let obj = serde_json::json!({
            "spoofer_friends_enabled": self.spoofer_friends_enabled,
            "friends": to_save
        });
        let _ = crate::patcher::upk_history::replace(
            &self.base_dir.join("friends.json"),
            serde_json::to_string_pretty(&obj).unwrap_or_default().as_bytes(),
        );

        let mut active = HashMap::new();
        if self.http_spoofer_ready() && self.spoofer_friends_enabled {
            for (id, state) in &self.spoofer_friends {
                if state.enabled && !state.spoofed_name.trim().is_empty() {
                    active.insert(id.clone(), state.spoofed_name.clone());
                }
            }
        }
        self.spoofer_mgr.update_friends(active);
    }

    fn save_friends(&mut self) {
        self.save_friends_internal();
    }

    fn replay_options_enabled(&self) -> bool {
        self.config.replay_upload.enabled()
            && self.replay_history_patch.enabled()
    }

    fn sync_proxy_consumers(&mut self) {
        self.spoofer_mgr.configure(self.proxy_options());
        self.auto_upload_replays.sync(
            self.replay_options_enabled() && !self.epic_repair.running,
            true,
            true,
        );
    }

    fn proxy_options(&self) -> spoofer::ProxyOptions {
        if self.epic_repair.running {
            return spoofer::ProxyOptions::default();
        }
        spoofer::ProxyOptions {
            account: self.http_spoofer_features().any() && self.http_spoofer_ready(),
            psynet: false,
            replays: false,
        }
    }
    fn evaluate_proxies(&mut self) {
        self.prompt_for_missing_spoofer_certificate();
        self.spoofer_mgr
            .set_username(if self.http_spoofer_ready() && self.spoofer_username_enabled {
                &self.spoofer_username
            } else {
                ""
            });
        self.spoofer_mgr
            .set_title_enabled(self.spoofer_title_enabled);
        self.save_friends_internal();
        self.sync_proxy_consumers();
    }

    fn disable_certificate_features(&mut self) {
        self.spoofer_mgr.block_for_certificate_removal();
        // Disable HTTP consumers without discarding their names or history.
        self.spoofer_username_enabled = false;
        self.spoofer_friends_enabled = false;

        self.spoofer_certificate_prompt_open = false;
        self.spoofer_mgr.set_username("");
        self.save_friends_internal();
        self.save_config();
        if hebnix_sdk::process::is_rocket_league_running() {
            self.console.write("[Spoofer] Proxy disabled. Restart Rocket League to discard its current cached local connection.");
        }
    }

    /// Linux has no web views to build: its modern UI is always the egui shell.
    #[cfg(not(windows))]
    pub(crate) fn enable_modern_ui(&mut self, _cc: &eframe::CreationContext<'_>) {
        self.modern_navigation = Some(crate::modern_ui::Navigation::new());
        let (tab, _) = self.modern_tab_selection();
        self.select_modern_tab(tab, if self.tab == Tab::Home { Some(0) } else { None });
    }

    #[cfg(target_os = "windows")]
    pub(crate) fn enable_modern_ui(&mut self, cc: &eframe::CreationContext<'_>) {
        let labels = Self::modern_tab_labels();
        let started = std::time::Instant::now();
        let built = crate::modern_ui::Navigation::new(cc, &labels, !self.config.settings.wry_ui);
        tracing::info!("Modern UI web views built in {:?}", started.elapsed());
        match built {
            Ok(navigation) => {
                self.modern_navigation = Some(navigation);
                let (tab, _) = self.modern_tab_selection();
                self.select_modern_tab(tab, if self.tab == Tab::Home { Some(0) } else { None });
            }
            Err(error) => {
                tracing::warn!(%error, "could not start Wry navigation");
                rfd::MessageDialog::new()
                    .set_title("Hebnix")
                    .set_description("Modern UI could not open. Hebnix will open in Horizontal UI.")
                    .set_level(rfd::MessageLevel::Warning)
                    .show();
            }
        }
    }

    /// Queue renderer changes: WebView2 pumps native messages while building a
    /// controller. Doing that inside egui's UI pass can re-enter the frame and
    /// deadlock, leaving the old onboarding pixels and an unresponsive window.
    #[cfg(windows)]
    pub(crate) fn switch_interface(&mut self, legacy: bool, wry: bool) {
        self.pending_interface = Some((legacy, wry));
    }

    #[cfg(windows)]
    fn apply_pending_interface(&mut self, ctx: &egui::Context) {
        let Some((legacy, wry)) = self.pending_interface.take() else { return; };
        if let Some(navigation) = &mut self.modern_navigation {
            if legacy {
                navigation.hide();
            } else if let Err(error) = navigation.set_egui_shell(!wry) {
                self.console.write(format!("[UI] Could not switch renderer: {error}"));
                ctx.request_repaint();
                return;
            }
        }
        self.config.settings.legacy_ui = legacy;
        self.config.settings.wry_ui = wry;
        self.save_config();
        ctx.request_repaint();
    }

    fn poll_modern_navigation(&mut self, ctx: &egui::Context) {
        use crate::modern_ui::Action;

        self.collect_rocket_create_file();
        let Some(navigation) = &mut self.modern_navigation else {
            return;
        };
        for action in navigation.take_actions() {
            self.dispatch_action(action, ctx);
        }
    }

    /// One thing a page, or the command line, asked for.
    fn dispatch_action(&mut self, action: crate::modern_ui::Action, ctx: &egui::Context) {
        use crate::modern_ui::Action;

        match action {
            Action::Select { tab, child } => self.select_modern_tab(tab, child),
            Action::Nested { tab, child, leaf } => {
                self.select_modern_tab(tab, Some(child));
                self.select_modern_leaf(child, leaf);
            }
            Action::Maintenance if self.tab == Tab::About => self.maintenance.tab = true,
            Action::Onboarding => self.replay_onboarding(ctx),
            Action::AboutLink(link) if self.tab == Tab::About && !self.maintenance.tab => {
                if let Err(error) = open::that(link.url()) {
                    tracing::warn!(%error, "could not open About link");
                }
            }
            Action::ReplayUpload(action)
                if self.tab == Tab::Replays && self.replays_subtab == ReplaysSubTab::AutoUploadReplays =>
            {
                self.handle_modern_replay_upload(action, ctx);
            }
            Action::BotDetection(action)
                if self.tab == Tab::Replays && self.replays_subtab == ReplaysSubTab::BotDetection =>
            {
                self.handle_modern_bot_detection(action, ctx);
            }
            Action::Console(action) if self.tab == Tab::Console => {
                self.handle_modern_console(action, ctx);
            }
            Action::Dialog { id, key } => self.handle_global_dialog(&id, &key, ctx),
            Action::DevPatches => {
                let cooked = self.swapper_cooked_path();
                self.dev_patches.toggle(&cooked);
            }
            Action::PanelBack if self.panel.active => self.panel.pending_back = true,
            Action::PanelSelect { index } if self.panel.active && self.panel.page.is_none()
                && index < self.panel_pages().len() => self.panel.page = Some(index),
            Action::PanelAdvanced { enabled } if self.panel.active && self.panel.page.is_none() => {
                self.config.settings.panel_advanced = enabled;
                self.save_config();
            }
            Action::Header(action) => self.handle_modern_header(action, ctx),
            Action::Tracker(action) if self.on_tracker_page() => {
                self.handle_modern_tracker(action, ctx);
            }
            Action::BrowseMaps(action) if self.on_browse_maps_page() => {
                self.workshop.browse_web_action(action, &self.config.settings.rl_path, &self.tx, ctx);
            }
            Action::Arena(action) => {
                if let Some(full) = self.arena_page() {
                    self.workshop.background_changer.web_action(action, &self.config.settings.rl_path, full, &self.tx, ctx);
                }
            }
            // a file picker opened by this action sends `message` again once it has a path
            Action::Manage { action, message } => {
                crate::file_pick::replaying(&message, || self.handle_modern_manager(action, ctx));
            }
            Action::RocketCreate(message) => self.handle_rocket_create(message),
            Action::Swapper(action)
                if self.on_active_garage_page() || self.tab == Tab::Items && self.items_subtab == ItemsSubTab::Swapper =>
            {
                self.handle_modern_swapper(action, ctx);
            }
            _ => {
                if self.cli_dispatch {
                    self.console.write("[CLI] Error: that action does nothing from here.");
                }
            }
        }
    }

    fn show_modern_navigation(&mut self, ui: &mut egui::Ui) -> bool {
        self.poll_modern_navigation(ui.ctx());
        let (tab_index, child) = self.modern_tab_selection();
        let leaf = child.and_then(|child| {
            let key = format!("{}/{}", self.tab.config_key(), modern_routes::subtabs(self.tab)[child].1);
            self.config.settings.navigation_memory.get(&key).copied()
        });
        let selected = (tab_index, child, leaf);
        let content = self.modern_content_page();
        let Some(navigation) = &mut self.modern_navigation else {
            return false;
        };
        navigation.set_theme(&self.config.settings.theme, ui.ctx());
        navigation.keep_content(content);
        if navigation.egui_shell {
            self.show_egui_sidebar(ui);
            return true;
        }
        if let Err(error) = navigation.show(ui.ctx(), selected) {
            tracing::warn!(%error, "could not display Wry navigation");
            return false;
        }
        egui::Panel::left("modern_navigation")
            .exact_size(crate::modern_ui::SIDEBAR_WIDTH)
            .frame(egui::Frame::NONE)
            .show(ui, |ui| ui.set_min_width(crate::modern_ui::SIDEBAR_WIDTH));
        true
    }

    /// Linux, niri: note where the floating window is, so it can go back there
    #[cfg(target_os = "linux")]
    fn remember_window_geometry(&mut self) {
        if let Some(geometry) = hebnix_sdk::process::own_window_geometry(std::process::id())
            && geometry != self.config.window.niri
        {
            self.config.window.niri = geometry;
            self.save_config();
        }
    }

    /// put a newly shown window back where it was
    #[cfg(target_os = "linux")]
    fn restore_window_geometry(&mut self, pop_over: bool) {
        // not noted again until it has had time to get there
        *NEXT_GEOMETRY_CHECK.lock().unwrap() =
            Some(std::time::Instant::now() + Duration::from_secs(3));
        hebnix_sdk::process::restore_own_window(std::process::id(), self.config.window.niri, pop_over);
    }

    /// called every frame: restores once at startup, then notes moves and resizes
    #[cfg(target_os = "linux")]
    fn track_window_geometry(&mut self) {
        if self.hidden {
            return;
        }
        let next = *NEXT_GEOMETRY_CHECK.lock().unwrap();
        match next {
            None => self.restore_window_geometry(false),
            Some(at) if std::time::Instant::now() >= at => {
                *NEXT_GEOMETRY_CHECK.lock().unwrap() =
                    Some(std::time::Instant::now() + Duration::from_secs(2));
                self.remember_window_geometry();
            }
            Some(_) => {}
        }
    }

    #[cfg(target_os = "linux")]
    fn set_hidden(&mut self, ctx: &egui::Context, hidden: bool) {
        if !crate::visibility::begin_change(ctx, hidden) { return; }
        tracing::info!(hidden, "toggling main window visibility");
        if hidden {
            self.panel.leave(ctx);
            // while the window still exists
            self.remember_window_geometry();
            if !self.hidden {
                self.restore_maximized = ctx.input(|i| i.viewport().maximized) == Some(true);
            }
        } else {
            winutil::note_foreground();
        }
        self.hidden = hidden;

        if let Some(tray) = &self.tray {
            tray.set_hidden(hidden);
        }
        winutil::set_main_window_invisible(hidden);
        // Windows hides the window by dropping its layered-window alpha. On
        // Wayland/X11 a transparent window stays mapped (a blank, click-through
        // window left on screen, and showing it again never re-maps it above
        // the game), so the viewport is really unmapped here.
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(!hidden));
        ctx.send_viewport_cmd(egui::ViewportCommand::MousePassthrough(hidden));
        if winutil::minimize_to_tray() {
            // Un-minimizing only works from here on X11; on Wayland
            // wake_minimized_main_window() (hotkey/tray threads) already did it.
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(hidden));
            if !hidden {
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
        }
        // Hyprland maps a maximize request to fullscreen, which is what F2
        // sometimes did to the window, so it is never asked there.
        if !hidden && std::mem::take(&mut self.restore_maximized) && !hebnix_sdk::process::is_hyprland() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
        }

        if hidden {
            self.topmost = false;
            winutil::set_main_window_topmost(false);
            winutil::park_main_window();
            winutil::restore_foreground();
        } else {
            winutil::unpark_main_window();
            if self.topmost || hebnix_sdk::process::is_rocket_league_focused() {
                self.topmost = true;
                winutil::set_main_window_topmost(true);
            }
            // Wayland has no exclusive fullscreen, so the window can always be
            // raised over the game. focus_main_window() also moves it onto the
            // game's workspace, so only do that when popping over the game;
            // otherwise F2 from another workspace would drag the user back.
            // XWayland always takes focus on show, so the window is typeable at once.
            // Hyprland puts a parked window back where it was hidden from, which may
            // not be the workspace in use now, so it is brought over.
            if self.topmost
                || (!hebnix_sdk::process::bring_own_window_here(std::process::id(), || {})
                    && self.config.settings.hide_method == crate::config::HideMethod::XWayland)
            {
                winutil::focus_main_window();
            }
            self.restore_window_geometry(self.topmost);
        }

        ctx.request_repaint();
        self.plugin_mgr.dispatch_gui_visibility(!hidden);
        crate::visibility::applied(ctx);
    }

    #[cfg(not(target_os = "linux"))]
    fn set_hidden(&mut self, ctx: &egui::Context, hidden: bool) {
        tracing::info!(hidden, "toggling main window visibility");
        if hidden {
            self.panel.leave(ctx);
            if let Some(navigation) = &mut self.modern_navigation { navigation.hide(); }
        }
        let rocket_league_had_focus =
            !hidden && hebnix_sdk::process::is_rocket_league_focused();
        tracing::info!(hidden, rocket_league_had_focus, rl_window = ?hebnix_sdk::process::rocket_league_hwnd(), foreground_ours = winutil::foreground_window_is_ours(), "visibility focus state");
        // window_state::apply_window_visibility re-maximizes a window that was
        // maximized when hidden.
        let maximized = ctx.input(|i| i.viewport().maximized) == Some(true);
        if !hidden {
            self.shown_at = std::time::Instant::now();
            winutil::note_foreground();
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        }
        self.hidden = hidden;

        if let Some(tray) = &self.tray {
            tray.set_hidden(hidden);
        }
        winutil::set_main_window_invisible(hidden);
        ctx.send_viewport_cmd(egui::ViewportCommand::MousePassthrough(hidden));

        if hidden {
            // A maximized native frame can remain on screen when only the
            // client surface is made transparent and parked. Minimize the
            // viewport as well so Windows removes its non-client title bar.
            // Only then: eframe repaints a minimized window at most every
            // 100ms, which drops the plugin overlay to 10 fps.
            if maximized {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            }
            self.topmost = false;
            winutil::set_main_window_topmost(false);
            winutil::restore_foreground();
        } else {
            // Topmost alone doesn't activate the window, so it can stay behind
            // until alt-tabbed to. Take focus, except from an exclusive
            // fullscreen game, which would minimize.
            let take_focus = !(rocket_league_had_focus
                && self.window_mode == Some(WindowMode::Fullscreen));
            if take_focus {
                winutil::focus_main_window();
            }
            if self.topmost || rocket_league_had_focus {
                self.topmost = true;
                winutil::set_main_window_topmost(true);
                // Hiding minimizes the viewport, and its restore completes after
                // this call, which can drop the window behind the game. Focus and
                // pin it again once the restore has landed.
                std::thread::spawn(move || {
                    for ms in [40u64, 120, 250, 500] {
                        std::thread::sleep(std::time::Duration::from_millis(ms));
                        if winutil::main_window_hidden() { return; }
                        if take_focus && ms == 120 && !winutil::foreground_window_is_ours() {
                            winutil::focus_main_window();
                        }
                        winutil::set_main_window_topmost(true);
                    }
                });
            }
        }

        ctx.request_repaint();
        self.plugin_mgr.dispatch_gui_visibility(!hidden);
    }

    fn handle_toggle_visibility(&mut self, ctx: &egui::Context) {
        let hebnix_focused = own_window_focused();
        let rocket_league_focused = hebnix_sdk::process::is_rocket_league_focused();
        if self
            .config
            .settings
            .restrict_hotkey_to_hebnix_or_rocket_league
            && !hebnix_focused
            && !rocket_league_focused
        {
            tracing::info!(hebnix_focused, rocket_league_focused, "show/hide key ignored by foreground restriction");
            crate::visibility::cancel_queued_toggle();
            return;
        }

        tracing::info!(hidden = self.hidden, hebnix_focused, rocket_league_focused, "handling show/hide key");
        self.set_hidden(ctx, !self.hidden);
    }

    /// Controller chord: dock the panel beside the game, or close it again.
    fn handle_toggle_panel(&mut self, ctx: &egui::Context) {
        if self.panel.active {
            self.set_hidden(ctx, true);
            return;
        }
        if !self.config.settings.panel_enabled {
            return;
        }
        if self
            .config
            .settings
            .restrict_hotkey_to_hebnix_or_rocket_league
            && !own_window_focused()
            && !hebnix_sdk::process::is_rocket_league_focused()
        {
            return;
        }
        self.panel.page = None;
        let settings = &self.config.settings;
        self.panel.enter(ctx, crate::panel::Look { left: settings.panel_left, width: settings.panel_width, animate: settings.panel_animate });
        if self.hidden {
            self.set_hidden(ctx, false);
        } else {
            winutil::focus_main_window();
        }
    }

    /// Move the open panel page to its previous or next sub-tab. Pages without any ignore it.
    fn step_panel_subtab(&mut self, tab: Tab, step: i32) {
        fn walk<T: Copy + PartialEq>(list: &[T], current: &mut T, step: i32) {
            let at = list.iter().position(|item| item == current).unwrap_or(0) as i32;
            *current = list[(at + step).rem_euclid(list.len() as i32) as usize];
        }
        match tab {
            Tab::GameMods => walk(&MatchToolsPage::PAGES.map(|(page, _)| page), &mut self.match_tools_page, step),
            Tab::Freeplay => walk(&FreeplayPage::PAGES.map(|(page, _)| page), &mut self.freeplay_page, step),
            Tab::LiveEditor => walk(&LiveEditorPage::PAGES.map(|(page, _)| page), &mut self.live_editor_page, step),
            Tab::Workshop => self.workshop.step_view(step),
            Tab::Plugins => {
                let before = self.plugins_subtab;
                walk(
                    &[PluginsSubTab::Installed, PluginsSubTab::Browse, PluginsSubTab::Settings],
                    &mut self.plugins_subtab,
                    step,
                );
                self.maybe_fetch_plugin_catalog(before);
            }
            Tab::Items => {
                let mut pages = vec![
                    ItemsSubTab::Swapper,
                    ItemsSubTab::Colours,
                    ItemsSubTab::Loadouts,
                    ItemsSubTab::PresetCreator,
                    ItemsSubTab::Presets,
                ];
                if crate::ui::save_file_items::unlocked() {
                    pages.push(ItemsSubTab::SaveFile);
                }
                walk(&pages[..], &mut self.items_subtab, step)
            }
            Tab::Spoofer => walk(
                &[
                    SpooferSubTab::Username,
                    SpooferSubTab::Titles,
                    SpooferSubTab::ProfilePictures,
                    SpooferSubTab::BannerBorder,
                    SpooferSubTab::Scoreboard,
                    SpooferSubTab::TitleRank,
                    SpooferSubTab::Friends,
                    SpooferSubTab::Status,
                ],
                &mut self.spoofer_subtab,
                step,
            ),
            Tab::Settings => walk(
                &[
                    HebnixSettingsTab::Interface,
                    HebnixSettingsTab::Directories,
                    HebnixSettingsTab::Preferences,
                    HebnixSettingsTab::Discord,
                    HebnixSettingsTab::ActionButton,
                    HebnixSettingsTab::System,
                    HebnixSettingsTab::Active,
                ][..if crate::edition::is_lite() { 6 } else { 7 }],
                &mut self.hebnix_settings_tab,
                step,
            ),
            _ => {}
        }
    }

    fn panel_pages(&self) -> Vec<Tab> {
        let mut pages = vec![Tab::Workshop, Tab::Plugins];
        if self.config.settings.panel_advanced {
            pages.extend([Tab::Items, Tab::Patcher, Tab::Freeplay, Tab::GameMods, Tab::Spoofer, Tab::Settings]);
        }
        pages
    }

    #[cfg(windows)]
    fn render_wry_panel(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.poll_modern_navigation(&ctx);
        self.panel.step_slide(&ctx);
        let pages = self.panel_pages();
        if std::mem::take(&mut self.panel.pending_back) && self.panel.page.take().is_none() {
            self.set_hidden(&ctx, true);
            return;
        }
        let step = std::mem::take(&mut self.panel.pending_page);
        if let Some(tab) = self.panel.page.and_then(|index| pages.get(index)).copied() {
            self.tab = tab;
            if step != 0 { self.step_panel_subtab(tab, step); }
            let page = self.modern_content_page();
            if let Some(navigation) = &mut self.modern_navigation {
                navigation.hide_sidebar();
                navigation.keep_content(page);
            }
            self.render_modern_header(ui);
            if let Some(navigation) = &mut self.modern_navigation {
                navigation.set_workspace(Some(ui.available_rect_before_wrap()));
            }
            self.render_wry_page(ui);
        } else {
            self.panel.page = None;
            if let Some(navigation) = &mut self.modern_navigation {
                navigation.hide_sidebar();
                navigation.hide_header();
                navigation.set_workspace(Some(ui.available_rect_before_wrap()));
                let model = serde_json::json!({
                    "page": "controller-menu", "pages": pages.iter().map(|tab| tab.label()).collect::<Vec<_>>(),
                    "advanced": self.config.settings.panel_advanced,
                });
                if let Err(error) = navigation.show_content(ui, crate::modern_ui::ContentPage::Manage, &model) {
                    tracing::warn!(%error, "could not display the controller menu");
                }
            }
        }
    }

    /// Big-picture side panel: a list of large cards, each opening one existing page.
    fn render_panel(&mut self, ui: &mut egui::Ui) {
        let pages = self.panel_pages();
        let pages = &pages;
        let ctx = ui.ctx().clone();
        self.panel.begin_frame(&ctx);
        let step = std::mem::take(&mut self.panel.pending_page);
        let back = std::mem::take(&mut self.panel.pending_back);
        let list_page = std::mem::take(&mut self.panel.pending_list_page);
        if back {
            if self.panel.page.take().is_none() {
                self.set_hidden(&ctx, true);
                return;
            }
        }
        // LB/RB only move between the open page's sub-tabs; changing page means going back
        if let (true, Some(index)) = (step != 0, self.panel.page) {
            self.step_panel_subtab(pages[index.min(pages.len() - 1)], step);
        }
        if list_page != 0 && self.panel.page.is_some_and(|index| pages.get(index) == Some(&Tab::Workshop)) {
            self.workshop.step_browse_page(list_page);
        }

        if self.panel.page.is_some_and(|index| index >= pages.len()) {
            self.panel.page = None;
        }
        for font in ui.style_mut().text_styles.values_mut() {
            font.size *= 1.25;
        }
        let spacing = ui.spacing_mut();
        spacing.interact_size.y = 40.0;
        spacing.button_padding = egui::vec2(12.0, 8.0);
        spacing.item_spacing = egui::vec2(10.0, 10.0);
        ui.visuals_mut().selection.stroke.width = 3.0;

        egui::CentralPanel::default().show(ui, |ui| match self.panel.page {
            None => {
                ui.heading("Hebnix");
                crate::plugins::gamepad_icons::prompt_row(ui, &[(&["south"], "Select"), (&["east"], "Close"), (&["l3", "r3"], "Close")]);
                ui.add_space(6.0);
                for (index, tab) in pages.iter().enumerate() {
                    let card = ui.add_sized(
                        [ui.available_width(), 64.0],
                        egui::Button::new(egui::RichText::new(tab.label()).size(22.0)),
                    );
                    if index == 0 && ctx.memory(|m| m.focused()).is_none() {
                        card.request_focus();
                    }
                    if card.clicked() {
                        self.panel.page = Some(index);
                    }
                }
                ui.add_space(6.0);
                if ui
                    .checkbox(&mut self.config.settings.panel_advanced, "Advanced mode")
                    .changed()
                {
                    self.save_config();
                }
            }
            Some(index) => {
                if pages[index] == Tab::Replays && self.tab != Tab::Replays {
                    self.replays_subtab = ReplaysSubTab::AutoUploadReplays;
                }
                self.tab = pages[index];
                ui.horizontal(|ui| {
                    if ui.button("< Back").clicked() {
                        self.panel.page = None;
                    }
                    ui.heading(pages[index].label());
                });
                let mut prompts: Vec<(&[&'static str], &str)> = vec![(&["south"], "Select"), (&["east"], "Back"), (&["l1", "r1"], "Sub-tab")];
                if pages[index] == Tab::Workshop {
                    prompts.push((&["l2", "r2"], "Page"));
                }
                crate::plugins::gamepad_icons::prompt_row(ui, &prompts);
                ui.separator();
                egui::ScrollArea::vertical()
                    .auto_shrink(false)
                    .show(ui, |ui| crate::panel::followed(ui, |ui| {
                        self.render_current_page(ui, false);
                        crate::panel::follow_focus(ui);
                    }));
            }
        });
    }

    /// On Hyprland XWayland the compositor ignores StartDrag, so the bar moves
    /// the window itself: cursor delta since the press, from the window's
    /// position at the press. Native Wayland drags fine through StartDrag.
    #[cfg(target_os = "linux")]
    fn drag_titlebar(&self, ctx: &egui::Context, bar_resp: &egui::Response) {
        type DragState = ((i32, i32), (i32, i32));
        let hypr_drag = egui::Id::new("hyprland_titlebar_drag");
        if !(hebnix_sdk::process::is_hyprland()
            && self.config.settings.hide_method == crate::config::HideMethod::XWayland)
        {
            if bar_resp.drag_started() {
                ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
            }
            return;
        }
        if bar_resp.drag_started() {
            let outer = ctx.input(|i| i.viewport().outer_rect);
            if let (Some(cursor), Some(outer)) = (hebnix_sdk::process::cursor_position(), outer) {
                let win = (outer.min.x as i32, outer.min.y as i32);
                ctx.data_mut(|d| d.insert_temp::<DragState>(hypr_drag, (cursor, win)));
            }
        }
        if bar_resp.dragged()
            && let Some((start, win)) = ctx.data(|d| d.get_temp::<DragState>(hypr_drag))
            && let Some(cursor) = hebnix_sdk::process::cursor_position()
        {
            hebnix_sdk::process::move_own_window(
                win.0 + cursor.0 - start.0,
                win.1 + cursor.1 - start.1,
            );
        }
        if bar_resp.drag_stopped() {
            ctx.data_mut(|d| d.remove::<DragState>(hypr_drag));
        }
    }

    #[cfg(not(target_os = "linux"))]
    fn drag_titlebar(&self, ctx: &egui::Context, bar_resp: &egui::Response) {
        if bar_resp.drag_started() {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
    }

    /// Custom titlebar: the window has no compositor chrome (decorations are off), so
    /// this thin strip is the drag handle and the only close/minimize buttons.
    #[cfg(target_os = "linux")]
    fn render_titlebar(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let ctx = &ctx;
        let (bar_rect, bar_resp) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), 22.0),
            egui::Sense::click_and_drag(),
        );
        self.drag_titlebar(ctx, &bar_resp);
        let mut bar_ui = ui.new_child(
            egui::UiBuilder::new().max_rect(bar_rect).layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        bar_ui.add_space(6.0);
        bar_ui.label(egui::RichText::new("Hebnix").strong().size(12.0));
        bar_ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add_space(4.0);
            if titlebar_icon_button(ui, TitlebarIcon::Close).on_hover_text("Close").clicked() {
                self.force_quit(ctx);
            }
            if titlebar_icon_button(ui, TitlebarIcon::Minimize).on_hover_text("Minimize to tray").clicked() {
                ctx.data_mut(|d| d.insert_temp(egui::Id::new("hbx_minimize_request"), true));
                ctx.request_repaint();
            }
        });
        ui.separator();
    }

    fn force_quit(&mut self, ctx: &egui::Context) {
        tracing::info!(
            "exit: closing, Rocket League running: {}",
            hebnix_sdk::process::is_rocket_league_running()
        );
        self.quitting = true;
        self.config.window.width = self.last_size.0;
        self.config.window.height = self.last_size.1;
        self.save_config();

        if crate::watchdog::handoff_live_spoofer(Arc::clone(&self.spoofer_mgr)) {
            self.plugin_mgr.unload_all();
            self.stats.stop();
            self.ws_stats.stop();
            self.monitor.stop();
            self.discord_presence.stop();
            self.tray = None;
            // Keep the proxy alive without leaving a transparent viewport on screen.
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }

        exit_step("spoofer", || self.spoofer_mgr.shutdown());
        exit_step("plugins", || self.plugin_mgr.unload_all());
        exit_step("stats", || self.stats.stop());
        exit_step("websocket stats", || self.ws_stats.stop());
        exit_step("game monitor", || self.monitor.stop());
        exit_step("Discord presence", || self.discord_presence.stop());
        self.tray = None;
        // std::process::exit() terminates immediately without running Rust
        // destructors, so `impl Drop for HebnixApp` (which would otherwise
        // stop the multiplayer sidecar) never runs on this path. Do that
        // explicitly here rather than relying on process teardown to do it.
        exit_step("multiplayer", || self.workshop.suspend_multiplayer());
        tracing::info!("exit: done, {}", crate::spoofer::network_state(&self.base_dir));
        std::process::exit(0);
    }

    fn handle_messages(&mut self, ctx: &egui::Context) {
        for msg in crate::ui_work::priority_messages(&self.control_rx, &self.rx, ctx) {
            match msg {
                AppMsg::Log(s) => self.console.write(s),
                AppMsg::Cli { request, wait, reply } => self.cli_request(request, wait, reply),
                AppMsg::SpooferCertificateLost => {
                    self.disable_certificate_features();
                    self.spoofer_cert_installed = false;
                    self.spoofer_certificate_prompt_open = !spoofer::http_needs_elevated_relaunch();
                    if self.spoofer_certificate_prompt_open {
                        self.set_hidden(ctx, false);
                    }
                    self.console.write("[Spoofer] Certificate trust was removed; proxy features were turned off and redirects cleaned up.");
                }
                AppMsg::RlApiCaptureReady(result) => {
                    self.rlapi_panel.starting = false;
                    if let Err(error) = result {
                        self.rlapi_panel.complete(Err(error));
                    }
                }
                AppMsg::RlApiResponse(result) => self.rlapi_panel.complete(result),
                AppMsg::ReplayUploadFinished(result) => {
                    let debug = self.config.replay_upload.debug_logging;
                    let message = if debug {
                        Some(match &result.result {
                            Ok(Some(entry)) => {
                                let mut message = format!(
                                    "[Replays] match {}: {}",
                                    entry.match_guid,
                                    crate::auto_upload_replays::replay_outcome(entry)
                                );
                                for detail in [
                                    &entry.local_path,
                                    &entry.location,
                                    &entry.fiftyfifty_location,
                                    &entry.warning,
                                ] {
                                    if !detail.is_empty() {
                                        message.push_str(" · ");
                                        message.push_str(&detail.replace('\n', " · "));
                                    }
                                }
                                message
                            }
                            Ok(None) => "[Replays] Replay history is up to date".into(),
                            Err(error) => format!(
                                "[Replay Upload] match {} failed: {error}",
                                result.match_guid
                            ),
                        })
                    } else {
                        None
                    };
                    let tagged = self.auto_upload_replays.finish_upload(result);
                    if let Some(message) = message {
                        self.console.write(message);
                    }
                    // a tagged match's replay is on this computer now
                    if let Some(entry) = tagged {
                        self.start_bot_detection(Path::new(&entry.local_path), "tag", ctx);
                    }
                }
                AppMsg::BotDetectionFinished { id, result } => {
                    let failed = result.as_ref().err().cloned();
                    let bots = self.bot_detection.finish(&id, result);
                    let text = match (bots, failed) {
                        (Some(0), _) => format!("No bots found in {id}"),
                        (Some(1), _) => format!("Bot detected in {id}"),
                        (Some(count), _) => format!("{count} bots detected in {id}"),
                        (None, Some(error)) => format!("Bot detection failed: {error}"),
                        (None, None) => String::new(),
                    };
                    if !text.is_empty() {
                        self.console.write(format!("[Bot Detection] {text}"));
                        self.bot_toast(&text);
                    }
                }
                AppMsg::BotTagPressed => self.tag_match_for_bot_detection(ctx),
                AppMsg::BotTagHotkeyCaptured(name) => {
                    self.bot_detection.capturing_hotkey = false;
                    if let Some(name) = name {
                        self.update_bot_hotkey(&name);
                    }
                }
                AppMsg::GameEvent(event) => self.handle_game_event(event, ctx),
                AppMsg::RlStatus {
                    rl_open,
                    api_open,
                    root_dir,
                } => {
                    self.spoofer_mgr.cleanup_idle_rlapi();
                    let rl_state_changed = rl_open != self.last_rl_open;
                    let mut platform_changed = false;
                    if let Some(root) = root_dir {
                        let previous_root = self.config.settings.rl_path.clone();
                        let previous_platform = hebnix_sdk::process::detect_platform(
                            std::path::Path::new(&previous_root),
                        );
                        let detected_platform =
                            hebnix_sdk::process::detect_platform(std::path::Path::new(&root));
                        platform_changed = !previous_root
                            .trim_end_matches(['\\', '/'])
                            .eq_ignore_ascii_case(root.trim_end_matches(['\\', '/']));
                        let platform_switched = previous_platform != detected_platform
                            && previous_platform != hebnix_sdk::process::RlPlatform::Unknown
                            && detected_platform != hebnix_sdk::process::RlPlatform::Unknown;
                        // Snapshot the currently selected installation before path
                        // auto-detection changes it.  Steam and Epic can each have
                        // independent patched files and backups.
                        if platform_changed {
                            self.remember_patcher_state(&previous_root);
                        }
                        if rl_open && (!self.last_rl_open || platform_changed) {
                            // Load the target installation before auto-resolving
                            // paths, since path resolution saves the global config.
                            // Doing this in the opposite order overwrites Epic's
                            // marker with Steam's active patch state (and vice versa).
                            self.reload_game_patcher_state(&root);
                        }
                        let folder_was_unknown = !std::path::Path::new(&self.config.settings.rl_path).join("TAGame/CookedPCConsole").is_dir();
                        self.auto_resolve_paths(&root);
                        // live patching starts below once the game closes
                        if folder_was_unknown && rl_open {
                            crate::patcher::live_cosmetics::unavailable("Found Rocket League. Close it to install live features.");
                        }
                        if rl_open && (!self.last_rl_open || platform_changed) {
                            self.workshop.manager.reload_install_state(&root);
                        }
                        self.plugin_mgr.shared.borrow_mut().platform =
                            detected_platform.as_str().to_string();
                        if rl_open && platform_switched {
                            self.plugin_mgr.reload_enabled_silent(&mut self.config);
                        }
                    }
                    let launched = rl_open && !self.last_rl_open;
                    if !self.live_setup_pending && !self.admin_prompt_open && !self.colour_admin_prompt_open
                        && (rl_state_changed || platform_changed) && !rl_open && crate::watchdog::is_ready() {
                        crate::patcher::live_cosmetics::start(&self.config.settings.rl_path);
                    }

                    self.handle_rl_status(rl_open, api_open);
                    self.sync_proxy_consumers();

                    if launched {
                        self.workshop.rocket_league_reopened();
                        self.check_statsapi_rate();
                        self.check_web_port();
                    }
                    // the tailnet sidecar costs ~95 MB, so it only comes back with the game
                    if rl_open {
                        self.workshop.resume_multiplayer(&self.tx, ctx);
                    }
                    if rl_state_changed || platform_changed {
                        self.workshop.refresh_launch_status(&self.tx, ctx);
                    }
                    if rl_state_changed && !rl_open {
                        self.workshop.shutdown_multiplayer();
                    }
                    self.workshop.tick_shutdown_grace();
                }
                AppMsg::AppUpdateFetched { result } => match result {
                    Ok(Some(info)) => {
                        self.console
                            .write(format!("[Core] Update available: v{}", info.version));
                        if !cfg!(windows) {
                            #[cfg(target_os = "linux")]
                            {
                                let in_app = crate::update::appimage_path().is_some();
                                self.console.write(crate::update::linux_update_hint(in_app));
                                if in_app {
                                    self.appimage_update = Some(crate::update::AppImageBanner {
                                        version: info.version,
                                        downloading: false,
                                        done: false,
                                        error: None,
                                    });
                                }
                            }
                            #[cfg(not(target_os = "linux"))]
                            self.console.write(
                                "[Core] To update: download the new version from https://hebnix.com/download.",
                            );
                        } else if hebnix_sdk::utils::paths::portable_option("skip_update_lock") {
                            self.console.write(
                                "[Core] skip_update_lock is set in portable.txt, not locking for the update.",
                            );
                        } else {
                            self.update_info = Some(info);
                            // show the update once; after that it can be hidden or closed
                            if self.hidden {
                                self.set_hidden(ctx, false);
                            }
                        }
                    }
                    Ok(None) => {
                        self.console
                            .write("[Core] Hebnix is up to date. Checking for plugin updates...");
                        let payload = self
                            .plugin_mgr
                            .plugins
                            .iter()
                            .filter_map(|plugin| {
                                plugin
                                    .manifest
                                    .plugin_id
                                    .as_deref()
                                    .filter(|id| !id.is_empty())
                                    .map(|id| {
                                        serde_json::json!({
                                            "plugin_id": id,
                                            "version": plugin.manifest.version,
                                        })
                                    })
                            })
                            .collect::<Vec<_>>();
                        if payload.is_empty() {
                            self.console.write("[Core] All plugins are up to date.");
                            continue;
                        }
                        let payload_json = serde_json::Value::Array(payload);
                        let tx = self.tx.clone();
                        let ctx_local = ctx.clone();

                        std::thread::spawn(move || {
                            let result: Result<Vec<serde_json::Value>, String> = (|| {
                                let agent =
                                    ureq::AgentBuilder::new().try_proxy_from_env(false).build();
                                let resp = agent.post("https://api.hebnix.com/check")
                                    .set("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36")
                                    .send_json(payload_json)
                                    .map_err(|e| format!("Failed to check plugin updates: {e}"))?;
                                let json: serde_json::Value =
                                    resp.into_json().map_err(|e| format!("Invalid JSON: {e}"))?;
                                let arr = json.as_array().cloned().unwrap_or_default();
                                Ok(arr)
                            })(
                            );
                            let _ = tx.send(AppMsg::PluginUpdatesFound { updates: result });
                            ctx_local.request_repaint();
                        });
                    }
                    Err(_) => {}
                },
                AppMsg::ChangelogFetched { result } => {
                    if let Ok(Some(entry)) = result {
                        self.changelog_popup = Some(entry);
                        if self.hidden {
                            self.set_hidden(ctx, false);
                        }
                    }
                }
                AppMsg::NotificationFetched(notification) => {
                    if notification.is_newer_than(self.config.notification_id) {
                        self.notification_popup = Some(notification);
                    }
                }
                AppMsg::AppUpdateReady { staged } => {
                    match crate::maintenance::launch_update(&staged, &self.base_dir) {
                        Ok(()) => { self.spoofer_mgr.shutdown(); self.force_quit(ctx); }
                        Err(error) => {
                            let _ = std::fs::remove_file(staged);
                            self.update_downloading = false;
                            self.update_error = Some(error);
                        }
                    }
                }
                AppMsg::EditionSwitched { result, restored } => {
                    self.finish_edition_switch(result, restored, ctx);
                }
                AppMsg::MaintenanceFinished { result, restored, quit } => {
                    self.maintenance_running = false;
                    if restored.contains(&crate::maintenance::PatchGroup::GameMods) {
                        self.config.game_mods.instant_suite_mode = "nothing".into();
                        self.save_config();
                    }
                    if restored.contains(&crate::maintenance::PatchGroup::Custom) {
                        self.config.patcher.active_ball = None;
                        self.config.patcher.active_boost = None;
                        self.config.patcher.active_decals.clear();
                        self.config.patcher.active_cars.clear();
                        self.config.patcher.active_anthems.clear();
                        self.patcher_ball.active_ball = None;
                        self.patcher_boost.active_boost = None;
                        self.patcher_decal.active_decals.clear();
                        self.patcher_car.active_cars.clear();
                        self.patcher_anthem.active_anthems.clear();
                        self.save_config();
                    }
                    match result {
                        Ok(()) if quit => {
                            if self.maintenance.certificate { self.disable_certificate_features(); }
                            self.spoofer_mgr.shutdown();
                            self.force_quit(ctx);
                        }
                        Ok(()) => {
                            self.maintenance.confirm = false;
                            self.maintenance.patch_groups = [false; 4];
                            self.maintenance.error = None;
                            self.console.write(t("maintenance-patches-removed"));
                        }
                        Err(error) => { self.maintenance.error = Some(error); }
                    }
                }
                #[cfg(target_os = "linux")]
                AppMsg::AppImageUpdateDone { result } => {
                    if let Some(banner) = self.appimage_update.as_mut() {
                        banner.downloading = false;
                        match result {
                            Ok(()) => banner.done = true,
                            Err(error) => banner.error = Some(error),
                        }
                    }
                }
                AppMsg::AppUpdateFailed { error } => {
                    self.update_downloading = false;
                    self.update_error = Some(error);
                }
                AppMsg::PluginUpdatesFound { updates } => match updates {
                    Ok(list) => {
                        if list.is_empty() {
                            self.console.write("[Core] All plugins are up to date.");
                        } else {
                            for update in list {
                                let plugin_id = update
                                    .get("plugin_id")
                                    .or_else(|| update.get("id"))
                                    .and_then(|value| value.as_str())
                                    .unwrap_or("");
                                let update_version = update
                                    .get("version")
                                    .and_then(|value| value.as_str())
                                    .unwrap_or("unknown");
                                if plugin_id.is_empty() {
                                    continue;
                                }
                                if let Some(local_p) =
                                    self.plugin_mgr.plugins.iter().find(|plugin| {
                                        plugin.manifest.plugin_id.as_deref() == Some(plugin_id)
                                    })
                                {
                                    let slug = local_p.slug.clone();
                                    let name = local_p.display_name().to_string();
                                    let was_enabled = local_p.enabled;
                                    self.plugin_mgr.set_enabled(&slug, false, &mut self.config);
                                    // only off for the update, so Hebnix closing in the middle of it must not make that last
                                    if was_enabled {
                                        self.config.plugins.insert(slug.clone(), true);
                                    }
                                    self.save_config();

                                    let plugin_dir = self.plugin_dir.clone();
                                    let id_str = plugin_id.to_string();
                                    let name_str = name.to_string();
                                    let version_str = update_version.to_string();
                                    let slug_str = slug.clone();
                                    let tx = self.tx.clone();

                                    std::thread::spawn(move || {
                                        let res: Result<String, String> = (|| {
                                            let url = format!(
                                                "https://api.hebnix.com/download/plugin/{id_str}"
                                            );
                                            let resp = get_retry(&url, Duration::from_secs(20))?;
                                            let mut bytes = Vec::new();
                                            std::io::Read::read_to_end(
                                                &mut resp.into_reader(),
                                                &mut bytes,
                                            )
                                            .map_err(|e| e.to_string())?;
                                            let temp_zip = plugin_dir
                                                .join(format!("temp_plugin_{id_str}.zip"));
                                            std::fs::write(&temp_zip, &bytes)
                                                .map_err(|e| e.to_string())?;
                                            let extract = install_plugin_update(
                                                &temp_zip,
                                                &plugin_dir,
                                                &slug_str,
                                                &id_str,
                                            );
                                            let _ = std::fs::remove_file(&temp_zip);
                                            extract?;
                                            Ok(format!(
                                                "Successfully updated {name_str} to {version_str}."
                                            ))
                                        })(
                                        );
                                        let _ = tx.send(AppMsg::PluginAutoUpdateDone {
                                            slug,
                                            was_enabled,
                                            result: res,
                                        });
                                    });
                                }
                            }
                        }
                    }
                    Err(e) => self.console.write(e),
                },
                AppMsg::PluginAutoUpdateDone {
                    slug,
                    was_enabled,
                    result,
                } => match result {
                    Ok(msg) => {
                        self.console.write(format!("[Console] {msg}"));
                        self.plugin_mgr
                            .reload_updated_plugin(&slug, was_enabled, &mut self.config);
                        self.save_config();
                    }
                    Err(e) => {
                        self.console
                            .write(format!("[Console] Failed to auto-update plugin: {e}"));
                        // the version from before the update is back in place
                        self.plugin_mgr
                            .reload_updated_plugin(&slug, was_enabled, &mut self.config);
                        self.save_config();
                    }
                },
                AppMsg::SendWsCommand(cmd) => {
                    if let Err(e) = self.ws_stats.send_command(cmd) {
                        self.console
                            .write(format!("[Core] Failed to send WS command: {e}"));
                    }
                }
                AppMsg::WindowMode(mode) => {
                    self.window_mode = Some(mode);
                }
                AppMsg::StatsApiInitialised => {
                    self.restart_notice = true;
                    self.console.write(
                        "[Monitor] StatsAPI initialised (PacketSendRate=20). Restart Rocket League."
                            .to_string(),
                    );
                    self.refresh_stats_api_viewer();
                    self.check_statsapi_rate();
                    self.check_web_port();
                }
                AppMsg::ToggleVisibility => {
                    self.handle_toggle_visibility(ctx);
                }
                AppMsg::TrayToggleVisibility => {
                    self.set_hidden(ctx, !self.hidden);
                }
                AppMsg::TogglePanel => self.handle_toggle_panel(ctx),
                AppMsg::TrayQuit => {
                    tracing::info!("handling tray quit on UI thread");
                    self.force_quit(ctx);
                }
                AppMsg::HotkeyCaptured(name) => {
                    self.capturing_hotkey = false;
                    if let Some(name) = name {
                        self.update_hotkey(&name);
                    }
                }
                AppMsg::Topmost(topmost) => {
                    if self.topmost != topmost {
                        self.topmost = topmost;
                        winutil::set_main_window_topmost(topmost);
                    }
                }
                AppMsg::ItemActionBlocked => {
                    self.console.write("[Patcher] Not applied: close Rocket League first, then try again.");
                    self.item_action_prompt_open = true;
                }
                AppMsg::ReloadCatalogs => {
                    self.reload_catalogs(ctx);
                }
                AppMsg::CatalogsFetched { result } => {
                    self.catalogs_loading = false;
                    let result =
                        result.and_then(|catalogs| self.apply_downloaded_catalogs(catalogs));
                    match result {
                        Ok(()) => {
                            self.catalogs_loaded = true;
                            self.catalogs_error = None;
                        }
                        Err(error) => {
                            self.catalogs_error = Some(error.clone());
                            self.console.write(format!("[Catalogs] {error}"));
                        }
                    }
                }
                AppMsg::WorkshopSteamPage { generation, more, result } => {
                    if let Err(e) = &result {
                        self.console.write(format!("[Core] Failed to fetch maps: {e}"));
                    }
                    self.workshop.add_steam_page(generation, more, result);
                }
                AppMsg::WorkshopImage { key, bytes } => {
                    let state = if bytes.is_empty() {
                        ImageState::Failed
                    } else {
                        ImageState::Ready(Arc::from(bytes))
                    };
                    self.workshop.images.insert(key, state);
                }
                AppMsg::PluginImage { key, bytes } => {
                    let state = if bytes.is_empty() {
                        ImageState::Failed
                    } else {
                        ImageState::Ready(Arc::from(bytes))
                    };
                    self.install_modal.images.insert(key, state);
                }
                AppMsg::WorkshopOpDone { id, message } => {
                    self.console.write(message);
                    self.workshop.finish_op(&id);
                }
                AppMsg::BackgroundChangerDone(result) => {
                    let message = self.workshop.finish_background_changer(result);
                    self.console.write(message);
                    self.repatch_for_arenas(ctx);
                }
                AppMsg::MenuMapDone(result) => {
                    let message = self.workshop.finish_menu_map(result);
                    self.console.write(message);
                }
                AppMsg::BackgroundChangerProgress(message) => {
                    let message = self.workshop.update_background_changer_progress(message);
                    self.console.write(message);
                }
                AppMsg::WorkshopTailnetStarted { result } => {
                    let result = result.and_then(|handle| {
                        handle
                            .downcast::<std::sync::Arc<crate::multiplayer_lan::TailcatSidecarHandle>>()
                            .map_err(|_| "unexpected multiplayer payload".to_string())
                    });
                    if let Err(error) = &result {
                        self.console.write(format!(
                            "[Multiplayer] Could not start: {}",
                            crate::multiplayer_lan::redact(error)
                        ));
                    }
                    self.workshop.finish_tailnet_started(result, &self.tx, ctx);
                }
                AppMsg::WorkshopRelayStarted { result } => {
                    let result = result.and_then(|session| {
                        session
                            .downcast::<crate::multiplayer_lan::HostSession>()
                            .map_err(|_| "unexpected multiplayer payload".to_string())
                    });
                    self.workshop.finish_relay_started(result);
                }
                AppMsg::WorkshopPlayerUpdated { result } => {
                    self.workshop.finish_player_update(result);
                }
                AppMsg::WorkshopHostSessionCheck { result } => {
                    let result = result.and_then(|room| {
                        room.downcast::<crate::multiplayer_lan::Room>()
                            .map_err(|_| "unexpected multiplayer payload".to_string())
                    });
                    self.workshop.finish_host_session_check(result);
                }
                AppMsg::WorkshopLaunchCheck {
                    rl_open,
                    launch_ready,
                } => {
                    self.workshop.finish_launch_check(rl_open, launch_ready);
                    if self.workshop.retry_multihome_check() {
                        self.workshop.refresh_launch_status(&self.tx, ctx);
                    }
                }
                AppMsg::PluginFetch { result } => {
                    self.install_modal.fetching = false;
                    match result {
                        Ok(data) => {
                            if let Some(arr) = data.as_array() {
                                self.install_modal.catalog = arr.clone();
                                self.install_modal.error = None;
                            } else {
                                self.install_modal.error = Some(
                                    t("handle-messages-invalid-api-response-format").to_string(),
                                );
                            }
                        }
                        Err(e) => {
                            self.install_modal.error = Some(e);
                        }
                    }
                }
                AppMsg::PluginDownloadDone { result } => {
                    self.install_modal.downloading_id = None;
                    match result {
                        Ok((plugin_id, message)) => {
                            match self
                                .plugin_mgr
                                .enable_installed_plugin(&plugin_id, &mut self.config)
                            {
                                Ok(()) => self.console.write(format!("[Console] {message}")),
                                Err(error) => self.console.write(format!(
                                    "[Console] Plugin was installed but could not be enabled: {error}"
                                )),
                            }
                            if !self.install_modal.hebnix_stage && self.plugins_subtab != PluginsSubTab::Browse {
                                self.install_modal = InstallModal::default();
                            }
                            self.save_config();
                        }
                        Err(e) => {
                            self.console.write(format!("[Console] Install failed: {e}"));
                        }
                    }
                }
                AppMsg::ThemeInstallDone { id, result } => {
                    if self.install_modal.downloading_id.as_deref() == Some(id.as_str()) {
                        self.install_modal.downloading_id = None;
                    }
                    match result {
                        Ok((name, author, themes)) => {
                            self.theme_options = theme::list_themes(&self.themes_dir);
                            self.console
                                .write(format!("[Console] Installed Theme {name} by {author}"));
                            if !themes.is_empty() {
                                self.install_modal.installed_themes.insert(id, themes);
                            }
                        }
                        Err(error) => self
                            .console
                            .write(format!("[Console] Theme installation failed: {error}")),
                    }
                }
                AppMsg::Toast {
                    slug,
                    name,
                    text,
                    style,
                } => self.toasts.push(&slug, &name, &text, style),
                AppMsg::Progress {
                    key,
                    text,
                    fraction,
                    done,
                    failed,
                } => self.toasts.progress(&key, &text, fraction, done, failed),
                AppMsg::PluginHttpRes {
                    slug,
                    req_id,
                    status,
                    body,
                } => {
                    self.plugin_mgr
                        .on_http_response(&slug, &req_id, status, &body);
                    ctx.request_repaint();
                }
                AppMsg::PluginHttpDownloadRes {
                    slug,
                    req_id,
                    status,
                    body,
                } => {
                    self.plugin_mgr
                        .on_http_download_response(&slug, &req_id, status, &body);
                    ctx.request_repaint();
                }
                AppMsg::PluginHttpRedirectRes {
                    slug,
                    req_id,
                    status,
                    location,
                } => {
                    self.plugin_mgr
                        .on_http_redirect_response(&slug, &req_id, status, &location);
                    ctx.request_repaint();
                }
                AppMsg::PluginHttpUploadRes {
                    slug,
                    req_id,
                    status,
                    body,
                } => {
                    self.plugin_mgr
                        .on_http_upload_response(&slug, &req_id, status, &body);
                    ctx.request_repaint();
                }
                AppMsg::PluginAssetImported {
                    slug,
                    req_id,
                    name,
                    error,
                } => {
                    if let Some(error) = &error {
                        self.console
                            .write(format!("[Plugins] {slug}: could not import asset: {error}"));
                    }
                    self.plugin_mgr.on_asset_imported(
                        &slug,
                        &req_id,
                        name.as_deref(),
                        error.as_deref(),
                    );
                    ctx.request_repaint();
                }
                AppMsg::PluginHttpResult {
                    slug,
                    req_id,
                    status,
                    body,
                    headers,
                } => {
                    self.plugin_mgr
                        .on_http_result(&slug, &req_id, status, &body, &headers);
                    ctx.request_repaint();
                }
                AppMsg::PluginWsOpen { slug, id } => {
                    self.plugin_mgr.on_ws_open(&slug, &id);
                    ctx.request_repaint();
                }
                AppMsg::PluginWsMessage { slug, id, data } => {
                    self.plugin_mgr.on_ws_message(&slug, &id, &data);
                    ctx.request_repaint();
                }
                AppMsg::PluginWsClose { slug, id, reason } => {
                    self.plugin_mgr.on_ws_close(&slug, &id, &reason);
                    ctx.request_repaint();
                }
                AppMsg::TailcatPeer { id, name, online } => {
                    self.workshop.multiplayer_peer_presence(id, &name, online);
                }
                AppMsg::TailcatStatus { peers } => {
                    self.workshop.multiplayer_players(peers);
                }
                AppMsg::TailcatExited => {
                    self.workshop.multiplayer_sidecar_exited(&self.tx);
                }
            }
        }
    }

    /// Linux has no OBS page, so everything stays on screen there.
    fn overlay_target(&self, slug: &str) -> crate::config::OverlayTarget {
        if cfg!(windows) {
            self.config.overlay_targets.get(slug).copied().unwrap_or_default()
        } else {
            Default::default()
        }
    }

    fn set_overlay_target(&mut self, slug: &str, target: crate::config::OverlayTarget) {
        if target == Default::default() {
            self.config.overlay_targets.remove(slug);
        } else {
            self.config.overlay_targets.insert(slug.to_owned(), target);
        }
        self.save_config();
    }

    /// `hebnix.draw.obs`: save what plugins asked for, then tell them where they are
    #[cfg(windows)]
    fn sync_obs_requests(&mut self) {
        use crate::config::OverlayTarget;
        let requests = std::mem::take(&mut self.plugin_mgr.shared.borrow_mut().obs_requests);
        for (slug, on) in requests {
            self.set_overlay_target(&slug, if on { OverlayTarget::Obs } else { OverlayTarget::Game });
        }
        let obs_only = self
            .config
            .overlay_targets
            .iter()
            .filter(|(_, target)| **target == OverlayTarget::Obs)
            .map(|(slug, _)| slug.clone())
            .collect();
        self.plugin_mgr.shared.borrow_mut().obs_only = obs_only;
    }

    /// Feed the OBS browser source. Gives back what the plugins shown in both places
    /// drew, so the game overlay reuses it instead of running them twice a frame.
    #[cfg(windows)]
    fn render_obs_overlay(&mut self) -> std::collections::HashMap<String, Vec<crate::overlay::native::Cmd>> {
        use crate::overlay::native;
        let mut shared = std::collections::HashMap::new();
        let layers = self.plugin_mgr.overlay_layers(&self.config.overlay_order);
        let wanted = layers.iter().any(|layer| self.overlay_target(&layer.0).in_obs());
        // with nothing set to OBS, only clear a source that is still showing something
        if !wanted && !crate::obs::connected() {
            return shared;
        }
        if let Err(error) = crate::obs::start() {
            if !self.obs_unavailable_said {
                self.obs_unavailable_said = true;
                self.console.write(format!(
                    "[Core] OBS overlay could not start on port {}: {error}",
                    crate::obs::PORT
                ));
            }
            return shared;
        }

        let now = std::time::Instant::now();
        let size = match self.obs_size {
            Some((read, size)) if now.duration_since(read).as_millis() < 500 => size,
            previous => {
                let size = hebnix_sdk::process::get_rocket_league_window_rect()
                    .map(|(l, t, r, b)| ((r - l).max(1) as u32, (b - t).max(1) as u32))
                    // game closed or minimised: keep the last size, or a 1080p canvas
                    .filter(|(w, h)| *w > 200 && *h > 200)
                    .or(previous.map(|(_, size)| size))
                    .unwrap_or((1920, 1080));
                self.obs_size = Some((now, size));
                size
            }
        };

        let draws = self.plugin_mgr.overlay_plugins();
        let shown: Vec<_> = layers
            .into_iter()
            .filter(|layer| self.overlay_target(&layer.0).in_obs())
            .map(|(slug, page, assets, _)| {
                let draws = draws.contains(&slug);
                (slug, page, assets, draws)
            })
            .collect();
        crate::obs::set_layers(&shown, size);
        let mut items = self.plugin_mgr.layout_items();
        items.retain(|item| item["slug"].as_str().is_some_and(|slug| self.overlay_target(slug).in_obs()));
        crate::obs::set_layout(&items);
        // what the user arranged in the browser source
        let moved = crate::obs::take_moved();
        if !moved.is_empty() {
            for (slug, place) in moved {
                if !shown.iter().any(|layer| layer.0 == slug) {
                    continue;
                }
                if place.is_default() {
                    self.config.obs_layouts.remove(&slug);
                } else {
                    self.config.obs_layouts.insert(slug, place);
                }
            }
            self.save_config();
        }
        crate::obs::set_places(&self.config.obs_layouts);

        // no one watching, no need to run the plugins
        if !crate::obs::connected() {
            return shared;
        }
        let for_game = self.last_rl_open && self.game_drawn();
        let mut batches = Vec::new();
        for (slug, _, _, draws) in &shown {
            if !*draws {
                continue;
            }
            let both = self.overlay_target(slug).in_game();
            let mut error = None;
            let cmds = native::record_layer(size, both && for_game, |width, height| {
                error = self.plugin_mgr.render_overlay_gdi(slug, width, height).err();
            });
            if let Some(error) = error {
                self.console.write(format!("[Core] Overlay error in '{slug}': {error}"));
            }
            batches.push((slug.clone(), native::obs_ops(&cmds), native::bounds(&cmds)));
            if both {
                shared.insert(slug.clone(), cmds);
            }
        }
        crate::obs::paint(batches);
        shared
    }

    fn deliver_overlay_messages(&self) {
        for (slug, data) in self.plugin_mgr.take_overlay_messages() {
            #[cfg(windows)]
            if self.overlay_target(&slug).in_obs() {
                crate::obs::deliver(&slug, &data);
            }
            if !self.overlay_target(&slug).in_game() {
                continue;
            }
            if let Some(webview) = &self.webview {
                if let Err(error) = webview.deliver(&slug, data) {
                    tracing::debug!("overlay.send from '{slug}' dropped: {error}");
                }
            }
        }
    }

    fn handle_game_event(&mut self, event: hebnix_sdk::stats::StatsEvent, _ctx: &egui::Context) {
        self.home.event(&event);
        self.plugin_mgr.shared.borrow_mut().record_inputs = self.config.game_mods.record_inputs;
        let replay_event = self.replay_timeline.is_replay_event(&event);
        if replay_event {
            if let Some(guid) = event.match_guid.as_deref().filter(|guid| !guid.is_empty()) {
                self.replay_match = guid.to_owned();
            }
        }
        self.replay_timeline.event(&event, &self.ws_stats);
        self.sync_proxy_consumers();
        if !replay_event
            && (event.event_type == "MatchStarted"
                || (event.event_type == "UpdateState" && !self.match_ended))
        {
            self.auto_upload_replays.track_match(event.match_guid.as_deref());
        }
        match event.event_type.as_str() {
            "MatchCreated" | "MatchStarted" => {
                if !replay_event {
                    let cooked = Path::new(&self.config.settings.rl_path).join("TAGame/CookedPCConsole");
                    crate::patcher::instant_suite::clear_match_end(&cooked);
                    if self.config.game_mods.record_inputs {
                        self.input_recorder.start(event.match_guid.as_deref());
                    }
                }
                self.plugin_mgr.dispatch_game_event(&event);
            }
            "UpdateState" => {
                let entered_match = !self.in_match && !self.match_ended;
                if !self.match_ended {
                    self.in_match = true;
                    self.plugin_mgr.shared.borrow_mut().in_match = true;
                }
                if let Some(state) = event.update_state() {
                    if !replay_event {
                        self.scoreboard.update(event.match_guid.as_deref(), state, &self.config.scoreboard);
                    }
                    self.workshop
                        .update_workshop_map_from_stats(&state.game.arena, &self.tx);
                    let log = (!replay_event && entered_match)
                        .then(|| hebnix_sdk::log::parse_launch_log(None, true, "INT"));
                    if entered_match {
                        self.network.set_match_kind(log.as_ref().and_then(|log| log.game.as_ref()));
                        self.discord_match = Some(crate::discord_presence::MatchInfo::from_state(
                            state,
                            log.as_ref().and_then(|log| log.game.as_ref()),
                        ));
                    } else if let Some(info) = self.discord_match.as_mut() {
                        info.update_state(state);
                    }
                    if let Some(info) = self.discord_match.as_ref() {
                        self.discord_presence.set_match(&self.config.settings, info);
                        if !replay_event && !self.match_ended {
                            self.network.update_match_presence(&state.game, Some(&info.gamemode));
                            self.network.update_match_players(&state.players);
                        }
                    }
                }
                self.plugin_mgr.dispatch_game_event(&event);
            }
            "MatchEnded" => {
                if !replay_event {
                    self.network.clear_match_presence();
                    self.auto_upload_replays.match_over();
                    self.input_recorder.finish();
                }
                if !replay_event && !self.match_ended {
                    let cooked = Path::new(&self.config.settings.rl_path).join("TAGame/CookedPCConsole");
                    crate::patcher::instant_suite::match_ended(
                        &cooked,
                        event.match_guid.as_deref(),
                        self.config.game_mods.instant_suite_private,
                        self.config.game_mods.instant_suite_tournaments,
                    );
                }
                self.in_match = false;
                self.match_ended = true;
                self.plugin_mgr.shared.borrow_mut().in_match = false;
                self.refresh_discord_presence();
                self.plugin_mgr.dispatch_game_event(&event);
            }
            "MatchDestroyed" => {
                if !replay_event {
                    self.network.clear_match_presence();
                    // left early: no MatchEnded, but the replay can still be looked for
                    self.auto_upload_replays.match_over();
                    self.input_recorder.finish();
                }
                if !replay_event {
                    let cooked = Path::new(&self.config.settings.rl_path).join("TAGame/CookedPCConsole");
                    crate::patcher::instant_suite::match_destroyed(&cooked);
                    self.scoreboard.end_match();
                }
                self.in_match = false;
                self.match_ended = false;
                self.plugin_mgr.shared.borrow_mut().in_match = false;
                self.discord_match = None;
                self.refresh_discord_presence();
                if !self.config.settings.suppress_left_alerts {
                    self.console
                        .write("[Core] Left match or game closed. Resetting plugin metrics.");
                }
                self.plugin_mgr
                    .dispatch_simple("GameLeft", event.raw_data.clone());
            }
            "InputChange" => {
                // the right stick and camera buttons ride along on every input row
                let mut event = event;
                crate::input_recorder::merge(&mut event.raw_data, &self.camera_state);
                if !replay_event {
                    self.input_recorder.sample(&event.raw_data);
                }
                self.plugin_mgr.dispatch_game_event(&event);
            }
            "CameraChange" => {
                self.camera_state = crate::input_recorder::camera_fields(&event.raw_data);
                if !replay_event {
                    self.input_recorder.sample_camera(&event.raw_data);
                }
                self.plugin_mgr.dispatch_game_event(&event);
            }
            "ReplayFrame" => {
                let frame = event.raw_data["frame"].as_i64().unwrap_or(0);
                // the game's replay header has no match GUID, so use the one the replay's own events carry
                let guid = match event.raw_data["match"].as_str().unwrap_or_default() {
                    "" => self.replay_match.clone(),
                    guid => guid.to_owned(),
                };
                // what was pressed at this frame of the replay, for the overlay; sent only when it changes
                let row = self.input_playback.at(&guid, frame);
                // plugins get the row blended toward the next one on every frame; an empty payload clears it
                let smooth = self.input_playback.smooth(&guid, frame);
                if smooth.is_some() || self.replay_input_sent.is_some() {
                    self.plugin_mgr.dispatch_simple("ReplayInput", smooth.unwrap_or_else(|| serde_json::json!({})));
                }
                if row != self.replay_input_sent {
                    self.push_replay_input(row.as_ref());
                    self.replay_input_sent = row;
                }
                self.plugin_mgr.dispatch_game_event(&event);
            }
            "HebnixChat" => {
                crate::patcher::chat_export::record(&event.raw_data);
                self.plugin_mgr.dispatch_game_event(&event);
            }
            "HebnixWorkshop" => crate::ui::workshop::workshop_request(&event.raw_data),
            _ => self.plugin_mgr.dispatch_game_event(&event),
        }
    }

    /// Hands the recorded row to the game as saved values, for controller-overlay.lua's replay
    /// view. `None` clears them: the overlay then shows the replay's own data.
    fn push_replay_input(&self, row: Option<&serde_json::Value>) {
        let shared = self.plugin_mgr.shared.borrow();
        let Some(socket) = shared.local_chat_socket.as_ref().filter(|s| s.connected()) else { return };
        let num = |key: &str| row.and_then(|row| row[key].as_f64()).unwrap_or(0.0).to_string();
        let boost = if row.and_then(|row| row["boost"].as_bool()).unwrap_or(false) { "1" } else { "0" };
        let pads = crate::input_recorder::pad_binds();
        let data = serde_json::json!({
            "On": if row.is_some() { "1" } else { "" },
            "Pitch": num("pitch"), "Yaw": num("yaw"), "Roll": num("roll"),
            "Steer": num("steer"), "Throttle": num("throttle"), "Boost": boost,
            "JumpPad": pads[0], "BoostPad": pads[1], "HandbrakePad": pads[2],
        });
        let _ = crate::patcher::chat_test::send_bridge(socket, crate::patcher::chat_test::REPLAY_INPUT, data);
    }

    fn handle_rl_status(&mut self, rl_open: bool, api_open: bool) {
        if !rl_open || !api_open {
            self.home.clear_match();
            self.scoreboard.end_match();
            // game closed or Stats API lost mid-match: no MatchEnded is coming
            self.auto_upload_replays.match_over();
        }
        self.home_tracker.set_running(rl_open);
        self.last_rl_open = rl_open;
        self.last_api_open = api_open;
        let is_ready = rl_open && api_open;

        if is_ready && !self.currently_connected {
            self.currently_connected = true;
            self.status_text = "✔ Rocket League Connected".to_string();
            self.status_color = Color32::from_rgb(0x2e, 0xcc, 0x71);
            self.console
                .write("[Monitor] Rocket League & StatsAPI detected. Starting listener...");
            self.stats.set_port(self.current_api_port);
            self.stats.start(self.stats_tx.clone());

            let web_port = self
                .web_port_value
                .as_deref()
                .and_then(|p| p.parse().ok())
                .unwrap_or(49124);
            self.ws_stats.set_port(web_port);

            let (ws_tx, ws_dummy_rx) = crossbeam_channel::unbounded();
            std::thread::Builder::new()
                .name("ws-discarder".into())
                .spawn(move || while ws_dummy_rx.recv().is_ok() {})
                .ok();
            self.ws_stats.start(ws_tx);

            self.console.write(format!(
                "[Core] Connected to Rocket League StatsAPI on 127.0.0.1:{} (TCP) and {} (WS)",
                self.current_api_port, web_port
            ));

            self.plugin_mgr
                .dispatch_simple("GameConnected", serde_json::json!({}));
        } else if !is_ready && (self.currently_connected || self.first_status) {
            let was_connected = self.currently_connected;
            self.currently_connected = false;

            if was_connected {
                self.console
                    .write("[Monitor] Connection lost. Halting listener...");
                self.stats.stop();
                let cooked = Path::new(&self.config.settings.rl_path).join("TAGame/CookedPCConsole");
                crate::patcher::instant_suite::match_destroyed(&cooked);
                self.match_ended = false;
                if self.in_match {
                    self.in_match = false;
                    self.plugin_mgr.shared.borrow_mut().in_match = false;
                    self.console
                        .write("[Core] Stats API connection lost. Resetting plugin metrics.");
                    self.plugin_mgr.dispatch_simple(
                        "GameLeft",
                        serde_json::json!({"reason": "connection_lost"}),
                    );
                }
                self.plugin_mgr.dispatch_simple(
                    "GameDisconnected",
                    serde_json::json!({"reason": "connection_lost"}),
                );
            }
        }

        if !self.currently_connected {
            self.status_text = if rl_open {
                format!("⌛ {}", t("status-rocket-league-starting"))
            } else {
                format!("⌛ {}", t("status-waiting-for-rocket-league"))
            };
            self.status_color = Color32::from_rgb(0xDC, 0xE4, 0xEE);
        }

        self.plugin_mgr.shared.borrow_mut().rl_connected = self.currently_connected;
        {
            // a path left on from before is cleared; a plugin still showing it sends it again
            let mut shared = self.plugin_mgr.shared.borrow_mut();
            let up = shared.local_chat_socket.as_ref().is_some_and(|s| s.connected());
            if std::mem::replace(&mut shared.stats_socket_up, up) != up && up {
                PluginManager::hide_ball_path(&mut shared);
                // the game starts with the input events off in its saved values; ask again
                shared.input_events = None;
                shared.last_input = None;
            }
        }
        if !self.in_match && !self.match_ended {
            self.discord_presence
                .set_idle(&self.config.settings, rl_open);
        }
        self.first_status = false;
    }

    fn refresh_discord_presence(&self) {
        if (self.in_match || self.match_ended)
            && let Some(info) = self.discord_match.as_ref()
        {
            self.discord_presence.set_match(&self.config.settings, info);
        } else {
            self.discord_presence
                .set_idle(&self.config.settings, self.last_rl_open);
        }
    }

    fn update_hotkey(&mut self, key_name: &str) {
        let ok = self
            .hotkey
            .as_mut()
            .map(|hk| hk.rebind(key_name))
            .unwrap_or(false);
        #[cfg(target_os = "windows")]
        let ok = ok && winutil::bind_toggle_key(key_name);
        if ok {
            self.config.settings.hotkey = key_name.to_string();
            self.save_config();
            self.console.write(format!(
                "[Console] Menu toggle keybind updated to: {}",
                key_name.to_uppercase()
            ));
        } else {
            let previous = self.config.settings.hotkey.clone();
            if let Some(hotkey) = self.hotkey.as_mut() {
                hotkey.rebind(&previous);
            }
            #[cfg(target_os = "windows")]
            winutil::bind_toggle_key(&previous);
            self.console.write(format!(
                "[Console] Could not bind '{key_name}' (unmappable or already taken by another application). Keeping '{}'.",
                self.config.settings.hotkey.to_uppercase()
            ));
        }
    }

    fn bot_toast(&mut self, text: &str) {
        self.toasts.push(
            "hebnix-bot-detection",
            "Bot Detection",
            text,
            crate::toast::ToastStyle::default(),
        );
    }

    fn start_bot_detection(&mut self, path: &Path, source: &str, ctx: &egui::Context) {
        if let Err(error) = self
            .bot_detection
            .start(path, source, self.tx.clone(), ctx.clone())
        {
            self.bot_toast(&format!("Bot detection failed: {error}"));
        }
    }

    /// The tag key was pressed: queue the live match's replay for bot detection.
    fn tag_match_for_bot_detection(&mut self, ctx: &egui::Context) {
        if !self.config.bot_detection.enabled || !self.replay_options_enabled() {
            return;
        }
        let tagged = if self.in_match {
            self.auto_upload_replays.tag_current()
        } else {
            None
        };
        match tagged {
            Some(crate::auto_upload_replays::Tagged::Ready(entry)) => {
                self.bot_toast("This match will be checked for bots");
                self.start_bot_detection(Path::new(&entry.local_path), "tag", ctx);
            }
            Some(crate::auto_upload_replays::Tagged::Queued) => {
                self.bot_toast("This match will be checked for bots");
            }
            None => self.bot_toast("You need to be in a match to tag for bot detection."),
        }
    }

    /// Bind the tag key while Bot Detection is on, and release it while it is off.
    fn sync_bot_hotkey(&mut self) {
        let Some(hotkey) = self.bot_hotkey.as_mut() else {
            return;
        };
        if self.config.bot_detection.enabled && !self.config.bot_detection.hotkey.is_empty() {
            hotkey.rebind(&self.config.bot_detection.hotkey);
        } else {
            hotkey.clear();
        }
    }

    fn update_bot_hotkey(&mut self, key_name: &str) {
        let ok = hebnix_sdk::input::is_bindable_key(&key_name.trim().to_lowercase());
        if ok {
            self.config.bot_detection.hotkey = key_name.trim().to_lowercase();
            self.sync_bot_hotkey();
            self.save_config();
        } else {
            self.console.write(format!(
                "[Bot Detection] Could not bind '{key_name}'. Keeping '{}'.",
                self.config.bot_detection.hotkey.to_uppercase()
            ));
        }
    }

    fn start_bot_hotkey_capture(&mut self, ctx: &egui::Context) {
        if self.bot_detection.capturing_hotkey {
            return;
        }
        self.bot_detection.capturing_hotkey = true;
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let name = hebnix_sdk::input::detect_hotkey(Some(Duration::from_secs(10)));
            let _ = tx.send(AppMsg::BotTagHotkeyCaptured(name));
            ctx.request_repaint();
        });
    }

    fn start_hotkey_capture(&mut self, ctx: &egui::Context) {
        if self.capturing_hotkey {
            return;
        }
        self.capturing_hotkey = true;
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let name = hebnix_sdk::input::detect_hotkey(Some(Duration::from_secs(10)));
            let _ = tx.send(AppMsg::HotkeyCaptured(name));
            ctx.request_repaint();
        });
    }

    fn auto_resolve_paths(&mut self, root_dir: &str) {
        let norm = |s: &str| s.trim_end_matches(['\\', '/']).to_lowercase();
        let mut changed = false;

        if !self.config.settings.rl_path_confirmed {
            self.config.settings.rl_path_confirmed = true;
            changed = true;
        }

        if norm(&self.config.settings.rl_path) != norm(root_dir) {
            self.config.settings.rl_path = root_dir.to_string();
            self.remember_patcher_state(root_dir);
            changed = true;
        }

        let detected_ini = std::path::Path::new(root_dir)
            .join("TAGame")
            .join("Config")
            .join("DefaultStatsAPI.ini")
            .to_string_lossy()
            .to_string();
        if norm(&self.config.settings.statsapi_path) != norm(&detected_ini) {
            self.config.settings.statsapi_path = detected_ini;
            changed = true;
        }

        if changed {
            self.save_config();
            self.refresh_stats_api_viewer();
        }
    }

    /// Install state is local to the Steam/Epic game directory.  Reload the
    /// marker and all active manifests at the moment RL transitions to open,
    /// so a store switch cannot leave the previous install selected.
    fn reload_game_patcher_state(&mut self, root_dir: &str) {
        let root = std::path::Path::new(root_dir);
        let marker = root.join("patcher.json");
        let same_install = self
            .config
            .settings
            .rl_path
            .trim_end_matches(['\\', '/'])
            .eq_ignore_ascii_case(root_dir.trim_end_matches(['\\', '/']));
        // A legacy marker has only game_path.  Do not turn a known active state
        // into an empty state simply because that old marker lacks the new field.
        let mut patcher = if same_install {
            self.config.patcher.clone()
        } else {
            crate::config::PatcherCfg::default()
        };
        self.config.settings.rl_path = root.to_string_lossy().to_string();
        if let Ok(bytes) = std::fs::read(&marker) {
            if let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) {
                if let Some(saved) = value.get("patcher") {
                    patcher = serde_json::from_value(saved.clone()).unwrap_or_default();
                }
            }
        }
        self.config.patcher = patcher;
        self.patcher_ball.active_ball = self.config.patcher.active_ball.clone();
        self.patcher_boost.active_boost = self.config.patcher.active_boost.clone();
        self.patcher_decal.active_decals = self.config.patcher.active_decals.clone();
        self.patcher_car.active_cars = self.config.patcher.active_cars.clone();
        self.patcher_anthem.active_anthems = self.config.patcher.active_anthems.clone();
        self.patcher_ball.source = self.config.patcher.ball_source;
        self.patcher_boost.source = self.config.patcher.boost_source;
        self.patcher_decal.source = self.config.patcher.decal_source;
        self.patcher_car.source = self.config.patcher.car_source;
        self.patcher_ball.refresh_balls();
        self.patcher_boost.refresh_boosts();
        self.patcher_decal.refresh_decals();
        self.patcher_car.refresh_cars();
        self.save_config();
    }

    /// Keep install-local patcher state beside the game it belongs to. Steam
    /// and Epic have separate CookedPCConsole/Backups trees; a single global
    /// manifest would otherwise make restore operations target the wrong copy.
    fn remember_patcher_state(&self, root_dir: &str) {
        let root = std::path::Path::new(root_dir);
        if !root.is_dir() {
            return;
        }
        let state = serde_json::json!({
            "game_path": root.to_string_lossy(),
            "patcher": &self.config.patcher,
        });
        let _ = std::fs::write(
            root.join("patcher.json"),
            serde_json::to_vec_pretty(&state).unwrap_or_default(),
        );
    }

    fn refresh_stats_api_viewer(&mut self) {
        let ini_path = statsapi_ini::resolve_ini_path(
            &self.config.settings.statsapi_path,
            &self.config.settings.rl_path,
        );
        let resolved_str = ini_path.to_string_lossy().to_string();
        if ini_path.exists() && resolved_str != self.config.settings.statsapi_path {
            self.config.settings.statsapi_path = resolved_str;
            self.save_config();
        }

        let (rate, port, web_port) = statsapi_ini::read_ini(&ini_path);
        self.packet_rate = rate;
        self.port_value = port.clone();
        self.web_port_value = web_port;
        self.packet_rate_edit = self.packet_rate.clone().unwrap_or_default();
        self.port_edit = self.port_value.clone().unwrap_or_default();
        self.web_port_edit = self.web_port_value.clone().unwrap_or_default();

        self.current_api_port = port
            .as_deref()
            .and_then(|p| p.parse().ok())
            .unwrap_or(49123);
        self.stats.set_port(self.current_api_port);
        self.monitor.update_shared(crate::monitor::MonitorShared {
            api_port: self.current_api_port,
            statsapi_path: self.config.settings.statsapi_path.clone(),
            rl_path: self.config.settings.rl_path.clone(),
            #[cfg(target_os = "linux")]
            rl_launch: self.config.rl_launch.clone(),
        });
    }

    fn check_statsapi_rate(&mut self) {
        let ini_path = statsapi_ini::resolve_ini_path(
            &self.config.settings.statsapi_path,
            &self.config.settings.rl_path,
        );
        if !ini_path.exists() {
            return;
        }
        self.statsapi_checked = true;

        let (rate, _, _) = statsapi_ini::read_ini(&ini_path);
        let notice = StatsApiNotice::classify(rate.as_deref());
        let Some(notice) = notice else {
            self.statsapi_notice = None;
            self.statsapi_apply_error = None;
            return;
        };
        if !notice.blocking() && self.config.settings.suppress_statsapi_rate_warning {
            return;
        }
        self.statsapi_notice = Some(notice);
        self.statsapi_apply_error = None;
    }

    fn check_web_port(&mut self) {
        let ini_path = statsapi_ini::resolve_ini_path(
            &self.config.settings.statsapi_path,
            &self.config.settings.rl_path,
        );
        if !ini_path.exists() {
            return;
        }

        let (_, _, web_port) = statsapi_ini::read_ini(&ini_path);
        match web_port.as_deref().map(str::trim) {
            None => self.web_port_notice = Some(WebPortNotice::NotConfigured),
            Some(s) => match s.parse::<u16>() {
                Ok(49124) => self.web_port_notice = None,
                Ok(p) => self.web_port_notice = Some(WebPortNotice::InvalidPort(p)),
                Err(_) => self.web_port_notice = Some(WebPortNotice::NotConfigured),
            },
        }
    }

    fn apply_statsapi_rate(&mut self) {
        let ini_path = statsapi_ini::resolve_ini_path(
            &self.config.settings.statsapi_path,
            &self.config.settings.rl_path,
        );
        match statsapi_ini::update_ini_setting(&ini_path, "PacketSendRate", "20") {
            Ok(()) => {
                self.console
                    .write("[Console] Successfully set PacketSendRate to 20.");
                self.statsapi_notice = None;
                self.statsapi_apply_error = None;
                self.restart_notice = true;
                self.refresh_stats_api_viewer();
            }
            Err(e) => {
                self.statsapi_apply_error = Some(format!("{e}\n{}", ini_path.display()));
                self.console
                    .write(format!("[Console] Failed to update PacketSendRate: {e}"));
            }
        }
    }

    fn apply_web_port_setting(&mut self) {
        let ini_path = statsapi_ini::resolve_ini_path(
            &self.config.settings.statsapi_path,
            &self.config.settings.rl_path,
        );
        match statsapi_ini::update_ini_setting(&ini_path, "WebPort", "49124") {
            Ok(()) => {
                self.console
                    .write("[Console] Successfully set WebPort to 49124.");
                self.web_port_notice = None;
                self.restart_notice = true;
                self.refresh_stats_api_viewer();
            }
            Err(e) => {
                self.console
                    .write(format!("[Console] Failed to update WebPort: {e}"));
            }
        }
    }

    fn update_ini_setting(&mut self, key: &str, value: &str) {
        let ini_path = statsapi_ini::resolve_ini_path(
            &self.config.settings.statsapi_path,
            &self.config.settings.rl_path,
        );
        match statsapi_ini::update_ini_setting(&ini_path, key, value) {
            Ok(()) => {
                self.console
                    .write(format!("[Console] Successfully set {key} to {value}."));
            }
            Err(e) => {
                self.console
                    .write(format!("[Console] Failed to update {key}: {e}"));
            }
        }
        self.refresh_stats_api_viewer();
    }

    fn execute_command(&mut self, raw: String, ctx: &egui::Context) {
        let parts: Vec<String> = raw.split_whitespace().map(str::to_string).collect();
        let cmd = parts.first().map(|s| s.to_lowercase()).unwrap_or_default();
        let lite = crate::edition::is_lite();

        // Hebnix Lite never patches the game, so the patching commands are not there
        if lite && matches!(cmd.as_str(), "repatch" | "find" | "spawn" | "swap" | "swaps" | "unswap" | "account" | "open" | "unlock" | "lock") {
            self.console.write("[Console] Not available in Hebnix Lite. Switch to Hebnix in Settings > System.");
            return;
        }

        match cmd.as_str() {
            "help" => {
                self.console.write(if lite { "[Console] Hebnix Lite Commands:" } else { "[Console] Hebnix Commands:" });
                self.console
                    .write("  help                 - shows this list of commands");
                self.console
                    .write("  info                 - info about the current Hebnix build & state");
                self.console
                    .write("  server               - shows information about the connected server");
                self.console
                    .write("  webview              - state of the overlay webview");
                self.console
                    .write("  clear                - clears the console output");
                self.console
                    .write("  plugins list         - lists all plugins in the plugins folder");
                self.console
                    .write("  plugin load <name>   - load a disabled plugin");
                self.console
                    .write("  plugin reload <name> - reload an enabled plugin");
                self.console
                    .write("  plugin unload <name> - unloads an enabled plugin");
                self.console
                    .write("  cvar <name>          - gets a registered plugin cvar");
                self.console
                    .write("  cvar <name> <value>  - sets a cvar (quote string values)");
                self.console
                    .write("  quit                 - force kills the Rocket League process");
                self.console
                    .write("  restart              - restarts Rocket League through Steam or Epic");
                self.console
                    .write("  logs [path]          - copies Launch.log and hebnix.log to paste into Discord, secrets removed");
                if lite {
                    return;
                }
                self.console
                    .write("  repatch              - retries failed item patches");
                self.console.write("  repatch all          - reapplies all active item patches");
                self.console.write("  find [category] <name|product id> - looks up items and their product IDs");
                self.console.write("  spawn <product id> [paint 0-18] [rarity]   - adds an item to the connected account inventory");
                self.console.write("  swap <category> <item> > <replaced item> - swaps an item (close Rocket League first)");
                self.console.write("  swaps                - lists active swaps");
                self.console.write("  unswap <number|all>  - restores a swap from the swaps list");
                self.console.write("  account              - shows the selected account and inventory connection");
                self.console.write("  open <game|config|plugins|logs> - opens a Hebnix or game folder");
            }
            "logs" if parts.get(1).is_some_and(|arg| arg.eq_ignore_ascii_case("path")) => {
                match hebnix_kit::support_logs::collect(&self.base_dir) {
                    Ok((copies, _)) => for copy in copies {
                        self.console.write(format!("[Logs] {}", copy.display()));
                    },
                    Err(error) => self.console.write(format!("[Logs] Failed: {error}")),
                }
            }
            "logs" => match hebnix_kit::support_logs::copy_to_clipboard(&self.base_dir) {
                Ok(said) => {
                    self.toasts.push("hebnix-logs", "Logs", &said, Default::default());
                    self.console.write(format!("[Logs] {said}"));
                }
                Err(error) => self.console.write(format!("[Logs] Copy failed: {error}")),
            },
            "repatch" => match parts.get(1).map(String::as_str) {
                None => self.repatch_from_console(ctx, false),
                Some(arg) if arg.eq_ignore_ascii_case("all") => self.repatch_from_console(ctx, true),
                _ => self.console.write("[Console] Usage: repatch [all]"),
            },
            "find" | "spawn" | "swap" | "swaps" | "unswap" | "account" | "open" => self.execute_item_command(&cmd, &parts, ctx),
            "restart" => {
                let path = self.config.settings.rl_path.clone();
                match crate::winutil::restart_rocket_league(
                    &self.config.rl_launch,
                    std::path::Path::new(&path),
                ) {
                    Ok(()) => self.console.write("[Console] Rocket League restarted."),
                    Err(error) => self
                        .console
                        .write(format!("[Console] Restart failed: {error}")),
                }
            }
            "server" => {
                let sub_cmd = parts.get(1).map(|s| s.to_lowercase());
                let tx = self.tx.clone();
                std::thread::spawn(move || {
                    let log_info = hebnix_sdk::log::parse_launch_log(None, true, "INT"); // verify so a menu or a closed game cant serve the last match
                    if let Some(game) = log_info.game {
                        let name = game.server_name.unwrap_or_else(|| "Unknown".to_string());
                        let ip = game.server_ip.unwrap_or_else(|| "Unknown".to_string());
                        let port = game
                            .server_port
                            .map(|p| p.to_string())
                            .unwrap_or_else(|| "Unknown".to_string());
                        let region = game.region.unwrap_or_else(|| "Unknown".to_string());
                        let playlist = game
                            .playlist_id
                            .map(|p| p.to_string())
                            .unwrap_or_else(|| "Unknown".to_string());

                        match sub_cmd.as_deref() {
                            Some("name") => {
                                let _ = tx
                                    .send(AppMsg::Log(format!("[Console] Server Name: {}", name)));
                            }
                            Some("ip") | Some("port") => {
                                let _ = tx.send(AppMsg::Log(format!(
                                    "[Console] Server IP/Port: {}:{}",
                                    ip, port
                                )));
                            }
                            Some("region") => {
                                let _ = tx.send(AppMsg::Log(format!(
                                    "[Console] Server Region: {}",
                                    region
                                )));
                            }
                            Some("playlist") => {
                                let _ = tx.send(AppMsg::Log(format!(
                                    "[Console] Playlist ID: {}",
                                    playlist
                                )));
                            }
                            _ => {
                                let _ = tx
                                    .send(AppMsg::Log(format!("[Console] Server Name: {}", name)));
                                let _ = tx.send(AppMsg::Log(format!(
                                    "[Console] Server IP/Port: {}:{}",
                                    ip, port
                                )));
                                let _ = tx.send(AppMsg::Log(format!(
                                    "[Console] Server Region: {}",
                                    region
                                )));
                                let _ = tx.send(AppMsg::Log(format!(
                                    "[Console] Playlist ID: {}",
                                    playlist
                                )));
                            }
                        }
                    } else {
                        let reason = if !hebnix_sdk::process::is_rocket_league_running() {
                            t("execute-command-rocket-league-is-not-running")
                        } else if !log_info.stats_api_available {
                            t("execute-command-can-t-read-the-match-the")
                        } else {
                            t("execute-command-not-in-a-game")
                        };
                        let _ = tx.send(AppMsg::Log(format!("[Console] {reason}")));
                    }
                });
            }
            "webview" => {
                let line = match (
                    crate::webview::runtime::is_available(),
                    self.overlay.webview_target().is_some(),
                    self.webview.as_ref(),
                ) {
                    (false, _, _) => "no WebView2 runtime, overlays are off".to_string(),
                    (true, false, _) => "no overlay window on this machine".to_string(),
                    (true, true, None) => "not built, no plugin uses the overlay".to_string(),
                    (true, true, Some(webview)) => webview.status(),
                };
                self.console
                    .write(format!("[Console] Overlay webview: {line}"));
            }
            "info" => {
                self.console
                    .write(format!("[Console] Hebnix Engine Version: {APP_VERSION}"));
                self.console.write(format!(
                    "[Console] Active Base Directory: {}",
                    self.base_dir.display()
                ));
                self.console.write(format!(
                    "[Console] Registered Plugins In Cache: {}",
                    self.plugin_mgr.plugins.len()
                ));
                self.console.write(format!("[Console] StatsAPI: 127.0.0.1:{} | game running: {} | port open: {} | listener connected: {}", self.current_api_port, self.last_rl_open, self.last_api_open, self.currently_connected));
            }
            // hidden on purpose: not listed in `help`
            "unlock" | "lock" if parts.get(1).map(|s| s.to_lowercase()).as_deref() == Some("save-file-items") => {
                let on = cmd == "unlock";
                crate::ui::save_file_items::set_unlocked(on);
                self.config.settings.save_file_items_unlocked = on;
                let _ = self.config.save(&self.base_dir);
                self.console.write(if on {
                    "[Console] Save file (experimental) unlocked."
                } else {
                    "[Console] Save file (experimental) locked."
                });
            }
            "clear" => self.console.clear(),
            "cvar" => self
                .console
                .write(self.plugin_mgr.execute_cvar_command(&raw)),
            "quit" => {
                self.console
                    .write("[Console] Killing RocketLeague process threads and exiting...");
                match winutil::kill_rocket_league() {
                    Ok(()) => self
                        .console
                        .write("[Console] Process rocketleague.exe terminated successfully."),
                    Err(e) => self.console.write(format!(
                        "[Console] Process termination execution fault: {e}"
                    )),
                }
            }
            "plugins" if parts.get(1).map(|s| s.to_lowercase()) == Some("list".into()) => {
                self.console.write("[Console] Installed Plugins List:");
                if self.plugin_mgr.plugins.is_empty() {
                    self.console
                        .write("[Console] No plugins currently loaded in memory.");
                }
                let lines: Vec<String> = self
                    .plugin_mgr
                    .plugins
                    .iter()
                    .map(|p| {
                        let status = if p.enabled {
                            t("execute-command-enabled")
                        } else {
                            t("execute-command-disabled")
                        };
                        format!(
                            "[Console] - {} v{} ({status})",
                            p.display_name(),
                            p.manifest.version
                        )
                    })
                    .collect();
                for line in lines {
                    self.console.write(line);
                }
            }
            "plugin" if parts.len() >= 3 => {
                let action = parts[1].to_lowercase();
                let target_name = parts[2..].join(" ");
                let slug = self
                    .plugin_mgr
                    .plugins
                    .iter()
                    .find(|p| {
                        p.display_name().eq_ignore_ascii_case(&target_name)
                            || p.slug.eq_ignore_ascii_case(&target_name)
                    })
                    .map(|p| p.slug.clone());

                match (action.as_str(), slug) {
                    ("load" | "reload", Some(slug)) => {
                        if self.plugin_mgr.set_enabled(&slug, true, &mut self.config) {
                            self.console.write(format!(
                                "[Console] Plugin '{target_name}' loaded successfully."
                            ));
                        } else {
                            self.console.write(format!("[Console] Error: Unable to locate or instantiate plugin '{target_name}'."));
                        }
                        self.save_config();
                    }
                    ("unload", Some(slug)) => {
                        self.plugin_mgr.set_enabled(&slug, false, &mut self.config);
                        self.save_config();
                        self.console.write(format!(
                            "[Console] Plugin '{target_name}' unloaded successfully."
                        ));
                    }
                    (_, None) => {
                        self.console.write(format!(
                            "[Console] Error: plugin '{target_name}' not found."
                        ));
                    }
                    _ => {
                        self.console.write(
                            "[Console] Invalid syntax. Format: plugin [load/reload/unload] <name>",
                        );
                    }
                }
            }
            _ => {
                self.console.write(if lite {
                    format!("[Console] Command '{raw}' unrecognized. Options: help, info, server, webview, plugins list, plugin, cvar, clear, quit, restart")
                } else {
                    format!("[Console] Command '{raw}' unrecognized. Options: help, info, plugins list, plugin, cvar, find, spawn, swap, swaps, unswap, account, open, clear, quit, restart")
                });
            }
        }
    }


    /// Console commands for finding, spawning and swapping items.
    fn execute_item_command(&mut self, cmd: &str, parts: &[String], ctx: &egui::Context) {
        let say = |app: &mut Self, text: String| app.console.write(format!("[Console] {text}"));
        let rest = |from: usize| parts.get(from..).unwrap_or_default().join(" ");
        match cmd {
            "find" => {
                if !self.catalogs_loaded { return say(self, "The item catalogue is still loading.".into()); }
                let (category, from) = match parts.get(1).and_then(|p| crate::swapper::SwapperState::console_category(p)) {
                    Some(category) => (Some(category), 2),
                    None => (None, 1),
                };
                let query = rest(from);
                if query.is_empty() { return say(self, "Usage: find [category] <name|product id>".into()); }
                let found = self.swapper.console_find(category, &query);
                for (cat, _, label, id) in found.iter().take(25) {
                    let id = id.map_or("no id".to_string(), |id| id.to_string());
                    say(self, format!("{:<10} {id:<8} {label}", cat.slug()));
                }
                say(self, format!("{} match(es){}", found.len(), if found.len() > 25 { ", showing 25" } else { "" }));
            }
            "spawn" => {
                let Some(product) = parts.get(1).and_then(|p| p.parse::<i32>().ok()).filter(|p| *p > 0) else {
                    return say(self, "Usage: spawn <product id> [paint 0-18] [rarity]".into());
                };
                let paint = match parts.get(2) {
                    None => 0,
                    Some(p) => match p.parse::<u8>() { Ok(p) if p <= 18 => p, _ => return say(self, "Paint must be 0 to 18.".into()) },
                };
                let quality = match parts.get(3..).filter(|words| !words.is_empty()).map(|words| words.join(" ")) {
                    None => None,
                    Some(name) => match crate::item_cleanup::quality_value(&name) {
                        Some(value) => Some(value),
                        None => return say(self, format!("Rarity must be one of: {}.", crate::item_cleanup::QUALITIES.map(|(_, name)| name).join(", "))),
                    },
                };
                if !self.config.settings.live_cosmetics_enabled { return say(self, "Install Live Cosmetics on the Dashboard first.".into()); }
                let native = self.spoofer_mgr.native_inventory_status();
                if !native.ready { return say(self, native.message); }
                if self.owned_inventory.selected_account_scope().as_deref() != Some(native.scope.as_str()) {
                    self.owned_inventory.select_scope(&native.scope);
                }
                let Some(save) = self.owned_inventory.selected_save().map(|s| s.to_path_buf()) else {
                    return say(self, "No account save found for the connected account.".into());
                };
                let known = self.swapper.console_find(None, &product.to_string());
                let label = known.first().map_or(format!("Product {product}"), |f| f.2.clone());
                let finish = known.first().is_some_and(|f| f.0 == crate::swapper::SwapCategory::Finishes);
                match self.spoofer_mgr.spawn_native_item(&save, product, paint, quality, &label, finish) {
                    Ok(_) => say(self, format!("Spawned {label} (product {product}, paint {paint}).")),
                    Err(error) => say(self, format!("Spawn failed: {error}")),
                }
                self.owned_inventory.refresh_web(ctx, None);
            }
            "account" => {
                let native = self.spoofer_mgr.native_inventory_status();
                say(self, format!("Inventory connection: {}", if native.ready { "ready" } else { "not ready" }));
                say(self, format!("Connected account: {}", if native.ready { native.scope.as_str() } else { "none" }));
                say(self, format!("Selected account: {}", self.owned_inventory.selected_account_scope().unwrap_or_else(|| "none".into())));
                if !native.ready { say(self, native.message); }
            }
            "open" => {
                let target = match parts.get(1).map(|p| p.to_lowercase()).as_deref() {
                    Some("game") => std::path::PathBuf::from(&self.config.settings.rl_path),
                    Some("config") => self.base_dir.clone(),
                    Some("plugins") => self.base_dir.join("plugins"),
                    Some("logs") => self.base_dir.join("logs"),
                    _ => return say(self, "Usage: open <game|config|plugins|logs>".into()),
                };
                match open::that(&target) {
                    Ok(()) => say(self, format!("Opened {}", target.display())),
                    Err(error) => say(self, format!("Cannot open {}: {error}", target.display())),
                }
            }
            "swaps" => {
                let cooked = self.swapper_cooked_path();
                let active = self.swapper.console_active(&cooked);
                if active.is_empty() { return say(self, "No active swaps.".into()); }
                for (i, (_, source, target)) in active.iter().enumerate() {
                    say(self, format!("{}. {source} replaces {target}", i + 1));
                }
            }
            "unswap" => {
                if hebnix_sdk::process::is_rocket_league_running() { return say(self, "Close Rocket League first.".into()); }
                let cooked = self.swapper_cooked_path();
                let active = self.swapper.console_active(&cooked);
                let result = match parts.get(1).map(String::as_str) {
                    Some(arg) if arg.eq_ignore_ascii_case("all") => self.swapper.restore_all_active(&cooked, &cooked.join("Backups"), &self.tx).map(|n| format!("Restored {n} swaps")),
                    Some(n) => match n.parse::<usize>().ok().and_then(|n| n.checked_sub(1)).and_then(|i| active.get(i)) {
                        Some((key, ..)) => self.swapper.restore_web_active(&cooked, key),
                        None => Err("No swap with that number. Use swaps to list them.".into()),
                    },
                    None => Err("Usage: unswap <number|all>".into()),
                };
                say(self, result.unwrap_or_else(|e| format!("Unswap failed: {e}")));
            }
            _ => {
                if hebnix_sdk::process::is_rocket_league_running() { return say(self, "Close Rocket League before swapping.".into()); }
                if !self.catalogs_loaded || self.catalogs_loading { return say(self, "The item catalogue is still loading.".into()); }
                let Some(category) = parts.get(1).and_then(|p| crate::swapper::SwapperState::console_category(p)) else {
                    return say(self, "Usage: swap <category> <item> > <replaced item>".into());
                };
                let text = rest(2);
                let Some((source, target)) = text.split_once('>') else {
                    return say(self, "Usage: swap <category> <item> > <replaced item>".into());
                };
                let (source, target) = match (self.swapper.console_resolve(category, source), self.swapper.console_resolve(category, target)) {
                    (Ok(a), Ok(b)) => (a, b),
                    (Err(e), _) | (_, Err(e)) => return say(self, e),
                };
                let cooked = self.swapper_cooked_path();
                self.swapper.speed_enabled = self.config.speed_patch.items_page;
                let swap = crate::swapper::WebSwap { source: source.0, target: target.0, owned_only: false, match_car: false, paint: 0, custom_colour: [255, 255, 255], speed: 1.0 };
                let result = self.swapper.apply_web_swap(ctx, category, &cooked, &self.owned_inventory.ids, swap);
                say(self, result.unwrap_or_else(|e| format!("Swap failed: {e}")));
            }
        }
    }

    fn render_console_tab(&mut self, ui: &mut egui::Ui, _modern_navigation: bool) {
        self.render_game_update_controls(ui);
        if _modern_navigation && self.render_modern_console(ui) {
            return;
        }
        let timestamps = self.config.settings.console_timestamps;
        let lite = crate::edition::is_lite();
        let complete = |text: &str| console_complete::complete(text, &self.plugin_mgr, &self.swapper, lite);
        let submitted = self.console.render(ui, &complete, timestamps);
        if let Some(cmd) = submitted {
            self.execute_command(cmd, ui.ctx());
        }
    }

    fn sync_friend_names(&mut self) -> bool {
        let discovered = self.spoofer_mgr.discovered_friends.lock().unwrap().clone();
        let has_discovered = !discovered.is_empty();
        let mut changed = false;
        for (id, name) in discovered {
            let state = self.spoofer_friends.entry(id).or_insert_with(|| {
                changed = true;
                FriendSpoofState {
                    enabled: false,
                    original_name: name.clone(),
                    spoofed_name: String::new(),
                }
            });
            if state.original_name != name {
                state.original_name = name;
                changed = true;
            }
        }
        if changed {
            self.save_friends();
        }
        has_discovered
    }

    fn render_banner_border(&mut self, ui: &mut egui::Ui) {
        let data = self.banner_border.web_snapshot();
        let mut actions = Vec::new();
        egui::ScrollArea::vertical()
            .id_salt("banner_border_page")
            .show(ui, |ui| Self::egui_banner_border(ui, &data, &mut actions));
        let cooked = self.swapper_cooked_path();
        for action in actions {
            let key = action["key"].as_str().unwrap_or_default().to_owned();
            self.banner_border.web_action(&cooked, &key, &action["value"], ui.ctx());
        }
    }

    fn render_spoofer_tab(&mut self, ui: &mut egui::Ui, modern_navigation: bool) {
        if modern_navigation && self.render_modern_manager(ui) {
            return;
        }
        if !modern_navigation {
            theme::secondary_navigation(ui, "spoofer_settings_list").show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("spoofer_settings_names")
                    .show(ui, |ui| {
                        crate::panel::followed(ui, |ui| {
                            let tabs = [
                                (SpooferSubTab::Username, t("nav-player-name")),
                                (SpooferSubTab::Titles, t("nav-titles")),
                                (SpooferSubTab::ProfilePictures, t("nav-profile-pictures")),
                                (SpooferSubTab::BannerBorder, t("nav-banner-border")),
                                (SpooferSubTab::Scoreboard, t("nav-scoreboard")),
                                (SpooferSubTab::TitleRank, t("spoofer-rank")),
                                (SpooferSubTab::Friends, t("spoofer-friends")),
                                (SpooferSubTab::Status, t("nav-status")),
                            ];
                            for (value, label) in tabs {
                                crate::i18n::layout::side_select(ui, &mut self.spoofer_subtab, value, label);
                            }
                        });
                    });
            });
        }
        egui::CentralPanel::default()
            .frame(crate::i18n::layout::subtab_content_frame())
            .show(ui, |ui| {
                if self.spoofer_subtab == SpooferSubTab::Titles {
                    self.render_titles_page(ui);
                    return;
                }
                self.title_editor.leave_page();
                if self.spoofer_subtab == SpooferSubTab::ProfilePictures {
                    self.profile_pictures.show(ui, std::path::Path::new(&self.config.settings.rl_path));
                    return;
                }
                if self.spoofer_subtab == SpooferSubTab::Username {
                    self.render_name_page(ui);
                    return;
                }
                if self.spoofer_subtab == SpooferSubTab::BannerBorder {
                    self.render_banner_border(ui);
                    return;
                }
                egui::ScrollArea::vertical()
                    .id_salt("spoofer_settings_view")
                    .auto_shrink([false, false])
                    .show(ui, |ui| crate::panel::followed(ui, |ui| match self.spoofer_subtab {
                        SpooferSubTab::Username => {
                            unreachable!("Name uses its own centered scroll area")
                        }
                        SpooferSubTab::Titles => {
                            unreachable!("Titles uses its own scrolling columns")
                        }
                        SpooferSubTab::Scoreboard => {
                            if self.scoreboard.show(ui, &mut self.config.scoreboard) {
                                self.save_config();
                            }
                        }
                        SpooferSubTab::ProfilePictures => unreachable!("Profile pictures uses its own page"),
                        SpooferSubTab::Status => {
                            crate::i18n::layout::bordered_panel(ui, |ui| {
                                if let Some(status) = crate::patcher::live_cosmetics::friend_status_controls(ui) {
                                    self.save_friend_status(status);
                                }
                            });
                        }
                        SpooferSubTab::BannerBorder => unreachable!("Banner and border use their own page"),

                        SpooferSubTab::Friends => {
                            crate::i18n::layout::bordered_panel(ui, |ui| {
                                crate::theme::page_heading(ui, t("spoofer-friends"));
                                ui.separator();

                                ui.scope(|ui| {
                                    ui.horizontal(|ui| {
                                        if ui
                                            .checkbox(
                                                &mut self.spoofer_friends_enabled,
                                                t("spoofer-enable-friend-name-spoof"),
                                            )
                                            .changed()
                                        {
                                            self.save_friends();
                                            self.evaluate_proxies();
                                        }
                                    });
                                    ui.add_space(8.0);

                                    ui.horizontal(|ui| {
                                        ui.label(t("spoofer-search"));
                                        ui.add(
                                            egui::TextEdit::singleline(&mut self.friends_search)
                                                .desired_width(150.0),
                                        );
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if ui.button(t("spoofer-revert-all")).clicked() {
                                                    for state in self.spoofer_friends.values_mut() {
                                                        state.enabled = false;
                                                        state.spoofed_name.clear();
                                                    }
                                                    self.save_friends();
                                                }
                                            },
                                        );
                                    });
                                    ui.add_space(8.0);

                                    let has_discovered = self.sync_friend_names();

                                    let mut friends_vec: Vec<_> =
                                        self.spoofer_friends.iter_mut().collect();
                                    friends_vec.sort_by(|a, b| {
                                        a.1.original_name
                                            .to_lowercase()
                                            .cmp(&b.1.original_name.to_lowercase())
                                    });

                                    let query = self.friends_search.to_lowercase();
                                    friends_vec.retain(|(_, state)| {
                                        query.is_empty()
                                            || state.original_name.to_lowercase().contains(&query)
                                            || state.spoofed_name.to_lowercase().contains(&query)
                                    });

                                    if !has_discovered && friends_vec.is_empty() {
                                        ui.label(
                                            egui::RichText::new(t(
                                                "spoofer-start-rocket-league-to-populate-friends",
                                            ))
                                            .color(egui::Color32::GRAY),
                                        );
                                    } else {
                                        let mut any_interaction = false;

                                        egui::ScrollArea::vertical()
                                            .id_salt("friends_scroll")
                                            .auto_shrink([false, false])
                                            .show(ui, |ui| {
                                                for (_id, state) in friends_vec {
                                                    ui.horizontal(|ui| {
                                                        if ui.checkbox(&mut state.enabled, "").changed()
                                                        {
                                                            any_interaction = true;
                                                        }

                                                        let mut orig_name_display =
                                                            state.original_name.clone();
                                                        ui.add_sized(
                                                            [150.0, 20.0],
                                                            egui::TextEdit::singleline(
                                                                &mut orig_name_display,
                                                            )
                                                            .interactive(false),
                                                        );

                                                        let text_resp = ui.add(
                                                            egui::TextEdit::singleline(
                                                                &mut state.spoofed_name,
                                                            )
                                                            .hint_text(t("spoofer-spoofed-name")),
                                                        );
                                                        if text_resp.changed() {
                                                            any_interaction = true;
                                                        }
                                                    });
                                                }
                                            });

                                        if any_interaction {
                                            self.save_friends();
                                        }
                                    }
                                });
                            });
                        }
                        SpooferSubTab::TitleRank => self.render_rank_display(ui),
                    }));
            });
    }

    fn update_rank_display(&mut self, cooked: PathBuf, restore: bool, ctx: &egui::Context) {
        use crate::patcher::title_patcher::RankPick;
        if restore {
            self.rank_patch.start(
                self.base_dir.clone(),
                cooked,
                Vec::new(),
                ctx.clone(),
            );
        } else {
            let picks = RANK_SPOOF_PLAYLISTS
                .iter()
                .filter_map(|&(id, name, players)| {
                    let state = self.spoofer_ranks.get(&id).filter(|state| state.enabled)?;
                    let mmr = if state.mmr.trim().is_empty() {
                        Ok((default_mu_for_tier(state.rank) * 20.0 + 100.0) as usize)
                    } else {
                        state
                            .mmr
                            .trim()
                            .parse::<usize>()
                            .ok()
                            .filter(|mmr| (100..=9999).contains(mmr))
                            .ok_or_else(|| {
                                format!("Enter an MMR between 100 and 9999 for {name}.")
                            })
                    };
                    Some(mmr.map(|mmr| RankPick {
                        playlist: id as u8,
                        tier: state.rank as u8,
                        division: state.division,
                        mmr,
                        players,
                    }))
                })
                .collect::<Result<Vec<_>, _>>();
            match picks {
                Ok(picks) => {
                    self.rank_patch.start(
                        self.base_dir.clone(),
                        cooked,
                        picks,
                        ctx.clone(),
                    );
                }
                Err(error) => self.rank_patch.status = error,
            }
        }
    }

    fn render_rank_display(&mut self, ui: &mut egui::Ui) {
        if self.egui_shell() {
            crate::theme::page_heading(ui, t("spoofer-rank-spoofing"));
            self.render_rank_tiles(ui);
            return;
        }
        crate::i18n::layout::bordered_panel(ui, |ui| {
            crate::theme::page_heading(ui, t("spoofer-rank-spoofing"));
            ui.label("Choose the rank, division and MMR shown locally in Rocket League.");
            ui.weak("Close Rocket League before applying. Untick a playlist and apply to restore its display.");
            ui.add_space(8.0);

            ui.add_enabled_ui(!self.rank_patch.busy(), |ui| {
                egui::Grid::new("rank_display_grid")
                    .spacing([12.0, 5.0])
                    .show(ui, |ui| {
                        for &(id, name, _) in RANK_SPOOF_PLAYLISTS {
                            let state = self.spoofer_ranks.entry(id).or_default();
                            ui.checkbox(&mut state.enabled, name);
                            egui::ComboBox::from_id_salt(("rank", id))
                                .selected_text(rank_name(state.rank))
                                .width(150.0)
                                .show_ui(ui, |ui| {
                                    for rank in 0..=22 {
                                        if ui
                                            .selectable_value(&mut state.rank, rank, rank_name(rank))
                                            .changed()
                                        {
                                            state.mmr = ((default_mu_for_tier(rank) * 20.0 + 100.0)
                                                as u32)
                                                .to_string();
                                        }
                                    }
                                });
                            let divisions =
                                ["Division I", "Division II", "Division III", "Division IV"];
                            ui.add_enabled_ui((1..22).contains(&state.rank), |ui| {
                                egui::ComboBox::from_id_salt(("rank_division", id))
                                    .selected_text(divisions[usize::from(state.division)])
                                    .show_ui(ui, |ui| {
                                        for (division, name) in divisions.into_iter().enumerate() {
                                            ui.selectable_value(
                                                &mut state.division,
                                                division as u8,
                                                name,
                                            );
                                        }
                                    });
                            });
                            ui.add(
                                egui::TextEdit::singleline(&mut state.mmr)
                                    .desired_width(65.0)
                                    .hint_text(t("spoofer-mmr")),
                            );
                            ui.end_row();
                        }
                    });
                ui.add_space(8.0);
                let cooked = std::path::Path::new(&self.config.settings.rl_path)
                    .join("TAGame")
                    .join("CookedPCConsole");
                let ready = cooked.is_dir()
                    && !self.last_rl_open
                    && !self.first_status
                    && !self.title_patcher.busy();
                let (apply, restore) = ui.horizontal(|ui| {
                    let blocked = "Set the Rocket League folder and close the game first.";
                    let apply = ui
                        .add_enabled(ready, egui::Button::new(t("spoofer-apply-ranks")))
                        .on_disabled_hover_text(blocked)
                        .clicked();
                    let restore = ui
                        .add_enabled(ready, egui::Button::new(t("spoofer-restore-ranks")))
                        .on_hover_text(t("spoofer-restore-ranks-help"))
                        .on_disabled_hover_text(blocked)
                        .clicked();
                    (apply, restore)
                }).inner;
                if restore || apply {
                    self.update_rank_display(cooked, restore, ui.ctx());
                }
            });
            if self.rank_patch.busy() {
                ui.spinner();
            }
            ui.label(&self.rank_patch.status);
        });
    }

    /// topmost first. hidden with fewer than two layers.
    fn render_overlay_order(&mut self, ui: &mut egui::Ui) {
        let layers = self.plugin_mgr.overlay_layers(&self.config.overlay_order);
        if layers.is_empty() || (!cfg!(windows) && layers.len() < 2) {
            return;
        }
        let draws = self.plugin_mgr.overlay_plugins();

        // top of screen first, the stack is stored bottom first
        let mut rows: Vec<(String, String, &'static str)> = layers
            .iter()
            .rev()
            .map(|(slug, page, _, _)| {
                let name = self
                    .plugin_mgr
                    .plugins
                    .iter()
                    .find(|p| &p.slug == slug)
                    .map(|p| p.display_name().to_string())
                    .unwrap_or_else(|| slug.clone());
                let kind = match (page.is_some(), draws.contains(slug)) {
                    (true, true) => "page + draw",
                    (true, false) => "page",
                    _ => "draw",
                };
                (slug.clone(), name, kind)
            })
            .collect();

        let mut moved: Option<(usize, usize)> = None;
        let mut retargeted: Option<(String, crate::config::OverlayTarget)> = None;
        egui::CollapsingHeader::new(t_args(
            "overlay-order-overlay-order-rows-layers",
            &[("rows", (rows.len()).to_string().into())],
        ))
        .id_salt("overlay_order")
        .show(ui, |ui| {
            ui.label(t("overlay-order-drag-to-reorder-renders-based-on"));
            #[cfg(windows)]
            ui.horizontal_wrapped(|ui| {
                ui.label(t("overlay-obs-hint"));
                ui.monospace(crate::obs::URL);
                if ui.button(t("overlay-obs-copy")).clicked() {
                    ui.ctx().copy_text(crate::obs::URL.to_owned());
                }
            });
            ui.add_space(4.0);
            for (index, (slug, name, kind)) in rows.iter().enumerate() {
                let row_id = egui::Id::new(("overlay_layer", slug));
                let (_, dropped) = ui.dnd_drop_zone::<usize, _>(
                    egui::Frame::new().inner_margin(egui::Margin::symmetric(4, 2)),
                    |ui| {
                        ui.dnd_drag_source(row_id, index, |ui| {
                            ui.horizontal(|ui| {
                                // ascii, a user font can tofu the rest
                                ui.weak(format!("{}.", index + 1));
                                ui.label(name);
                                ui.weak(format!("({kind})"));
                            });
                        });
                        #[cfg(windows)]
                        {
                            use crate::config::OverlayTarget;
                            let label = |target| match target {
                                OverlayTarget::Game => t("overlay-target-game"),
                                OverlayTarget::Obs => t("overlay-target-obs"),
                                OverlayTarget::Both => t("overlay-target-both"),
                            };
                            let current = self.overlay_target(slug);
                            let mut target = current;
                            egui::ComboBox::from_id_salt(("overlay_target", slug))
                                .selected_text(label(current))
                                .show_ui(ui, |ui| {
                                    for option in [OverlayTarget::Game, OverlayTarget::Obs, OverlayTarget::Both] {
                                        ui.selectable_value(&mut target, option, label(option));
                                    }
                                });
                            if target != current {
                                retargeted = Some((slug.clone(), target));
                            }
                        }
                    },
                );
                if let Some(from) = dropped {
                    moved = Some((*from, index));
                }
            }
        });

        if let Some((slug, target)) = retargeted {
            self.set_overlay_target(&slug, target);
        }

        if let Some((from, to)) = moved
            && from != to
            && from < rows.len()
        {
            let row = rows.remove(from);
            rows.insert(to.min(rows.len()), row);
            // config holds bottom first, the list is top first
            self.config.overlay_order =
                rows.iter().rev().map(|(slug, _, _)| slug.clone()).collect();
            self.save_config();
        }
    }

    fn render_plugins_tab(&mut self, ui: &mut egui::Ui, modern_navigation: bool) {
        if modern_navigation && self.render_modern_manager(ui) {
            return;
        }
        let before = self.plugins_subtab;
        if !modern_navigation {
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(
                    &mut self.plugins_subtab,
                    PluginsSubTab::Installed,
                    t("nav-installed"),
                );
                ui.selectable_value(
                    &mut self.plugins_subtab,
                    PluginsSubTab::Browse,
                    t("nav-browse"),
                );
                ui.selectable_value(
                    &mut self.plugins_subtab,
                    PluginsSubTab::Settings,
                    t("settings-subtab-plugin"),
                );
            });
            ui.separator();
        }
        self.maybe_fetch_plugin_catalog(before);
        match self.plugins_subtab {
            PluginsSubTab::Installed => self.render_installed_plugins(ui),
            PluginsSubTab::Browse => {
                let mut close = false;
                self.render_hebnix_install(ui, &mut close);
            }
            PluginsSubTab::Settings => self.render_plugin_settings(ui),
        }
    }

    fn maybe_fetch_plugin_catalog(&mut self, before: PluginsSubTab) {
        if before != self.plugins_subtab
            && self.plugins_subtab == PluginsSubTab::Browse
            && self.install_modal.catalog.is_empty()
            && !self.install_modal.fetching
        {
            self.fetch_hebnix_plugin();
        }
    }

    fn render_installed_plugins(&mut self, ui: &mut egui::Ui) {
        // Lucide icons (lucide-static 0.469.0, ISC), the sidebar's set
        let icon = |ui: &egui::Ui, source: egui::ImageSource<'static>| {
            egui::Image::new(source).fit_to_exact_size(egui::vec2(14.0, 14.0)).tint(ui.visuals().text_color())
        };
        ui.horizontal(|ui| {
            let folder = icon(ui, egui::include_image!("../assets/icons/folder-open.svg"));
            if ui.add(egui::Button::image_and_text(folder, t("action-open-plugins-folder"))).clicked() {
                let _ = open::that(&self.plugin_dir);
            }
            let zip = icon(ui, egui::include_image!("../assets/icons/folder-down.svg"));
            if ui.add(egui::Button::image_and_text(zip, t("install-modal-install-from-zip"))).clicked()
                || crate::file_pick::ready("app:5084")
            {
                let dialog = rfd::FileDialog::new().add_filter(t("install-modal-plugin-archives"), &["zip"]);
                if let Some(file) = crate::file_pick::file("app:5084", dialog) {
                    match install_zip(&file, &self.plugin_dir) {
                        Ok(()) => { self.plugin_mgr.reload_all(&mut self.config); self.save_config(); }
                        Err(error) => self.console.write(format!("[Plugins] ZIP installation failed: {error}")),
                    }
                }
            }
            if ui
                .checkbox(&mut self.config.settings.game_drawn_always, t("plugins-game-drawn-always"))
                .on_hover_text(t("plugins-game-drawn-always-hover"))
                .changed()
            {
                self.save_config();
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let reload = egui::Image::new(egui::include_image!("../assets/icons/refresh-cw.svg"))
                    .fit_to_exact_size(egui::vec2(14.0, 14.0));
                if ui
                    .add(
                        egui::Button::image_and_text(reload, t("plugins-reload"))
                            .fill(egui::Color32::from_rgb(0xd3, 0x54, 0x00)),
                    )
                    .clicked()
                {
                    self.plugin_mgr.reload_all(&mut self.config);
                    self.save_config();
                }
            });
        });
        ui.add_space(6.0);
        self.render_overlay_order(ui);

        let mut toggles: Vec<(String, bool)> = Vec::new();
        let mut open_settings: Option<String> = None;

        egui::ScrollArea::vertical()
            .id_salt("plugins_list")
            .auto_shrink([false, false])
            .show(ui, |ui| crate::panel::followed(ui, |ui| {
                for plugin in self.plugin_mgr.plugins_by_name() {
                    if let Some(err) = &plugin.load_error {
                        ui.horizontal(|ui| {
                            ui.add_enabled(false, egui::Checkbox::new(&mut false, plugin.display_name()));
                            ui.colored_label(
                                egui::Color32::from_rgb(0xe7, 0x4c, 0x3c),
                                err.clone(),
                            );
                        });
                        ui.add_space(2.0);
                        continue;
                    }
                    let mut enabled = plugin.enabled;
                    egui::Frame::group(ui.style())
                        .inner_margin(egui::Margin::same(6))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let text = format!(
                                    "{} v{} by {} ({})",
                                    plugin.display_name(),
                                    plugin.manifest.version,
                                    plugin.manifest.author,
                                    plugin.filename
                                );
                                if ui.checkbox(&mut enabled, text).changed() {
                                    toggles.push((plugin.slug.clone(), enabled));
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui
                                            .add(egui::Button::new(
                                                egui::RichText::new("🗑").color(
                                                    egui::Color32::from_rgb(0xe7, 0x4c, 0x3c),
                                                ),
                                            ))
                                            .on_hover_text(t("plugins-delete-plugin"))
                                            .clicked()
                                        {
                                            self.plugin_delete_prompt = Some(plugin.slug.clone());
                                        }
                                        let has_settings = plugin.has_settings();
                                        if ui
                                            .add_enabled(
                                                has_settings && plugin.enabled,
                                                egui::Button::new("⚙"),
                                            )
                                            .clicked()
                                        {
                                            open_settings = Some(plugin.slug.clone());
                                        }
                                    },
                                );
                            });
                        });
                    ui.add_space(2.0);
                }
                if self.plugin_mgr.plugins.is_empty() {
                    ui.add_space(30.0);
                    ui.vertical_centered(|ui| {
                        ui.label(t("plugins-no-plugins-installed-drop-a-plugin"));
                    });
                }
            }));

        for (slug, enabled) in toggles {
            let display = self
                .plugin_mgr
                .plugins
                .iter()
                .find(|p| p.slug == slug)
                .map(|p| p.display_name().to_string())
                .unwrap_or_else(|| slug.clone());
            if enabled {
                if self.plugin_mgr.set_enabled(&slug, true, &mut self.config) {
                    self.console.write(format!(
                        "[Console] {display} has been enabled and reloaded."
                    ));
                } else {
                    self.console.write(format!(
                        "[Console] {display} failed to load (syntax/import error). Disabled."
                    ));
                }
            } else {
                self.plugin_mgr.set_enabled(&slug, false, &mut self.config);
                self.console.write(format!(
                    "[Console] {display} has been disabled and unloaded."
                ));
            }
            self.save_config();
        }

        if let Some(slug) = open_settings {
            self.selected_settings_plugin = Some(slug);
            self.tab = Tab::Plugins;
            self.plugins_subtab = PluginsSubTab::Settings;
        }
    }

    fn execute_action_button_action(&mut self, action: ActionButtonAction, ctx: &egui::Context) {
        match action {
            ActionButtonAction::StartRocketLeague | ActionButtonAction::RestartRocketLeague => {
                let path = self.config.settings.rl_path.clone();
                if !self.config.settings.rl_path_confirmed
                    || path.trim().is_empty()
                    || !std::path::Path::new(&path).is_dir()
                {
                    self.launch_path_notice = true;
                    return;
                }

                let tx = self.tx.clone();
                let rl_launch = self.config.rl_launch.clone();
                std::thread::spawn(move || {
                    let (verb, result) = match action {
                        ActionButtonAction::StartRocketLeague => (
                            "start",
                            crate::winutil::start_rocket_league(
                                &rl_launch,
                                std::path::Path::new(&path),
                            ),
                        ),
                        ActionButtonAction::RestartRocketLeague => (
                            "restart",
                            crate::winutil::restart_rocket_league(
                                &rl_launch,
                                std::path::Path::new(&path),
                            ),
                        ),
                        _ => unreachable!(),
                    };
                    let message = match result {
                        Ok(()) => format!("[Core] Rocket League {verb} requested."),
                        Err(error) => format!("[Core] Rocket League {verb} failed: {error}"),
                    };
                    let _ = tx.send(AppMsg::Log(message));
                });
            }
            ActionButtonAction::CloseRocketLeague => {
                let tx = self.tx.clone();
                std::thread::spawn(move || {
                    let message = match crate::winutil::kill_rocket_league() {
                        Ok(()) => "[Core] Rocket League close requested.".to_string(),
                        Err(error) => format!("[Core] Rocket League close failed: {error}"),
                    };
                    let _ = tx.send(AppMsg::Log(message));
                });
            }
            ActionButtonAction::OpenHebnixFolder => {
                if let Err(error) = open::that(&self.base_dir) {
                    self.console
                        .write(format!("[Core] Could not open Hebnix folder: {error}"));
                }
            }
            ActionButtonAction::OpenPluginsFolder => {
                if let Err(error) = open::that(&self.plugin_dir) {
                    self.console
                        .write(format!("[Core] Could not open Plugins folder: {error}"));
                }
            }
            ActionButtonAction::ReloadPlugins => {
                self.plugin_mgr.reload_all(&mut self.config);
                self.save_config();
            }
            ActionButtonAction::FixEpicConnection => {
                self.epic_repair.begin(ctx);
                if self.epic_repair.running {
                    self.spoofer_mgr.shutdown();
                }
            }
        }
    }

    fn enabled_action_button_actions(&self) -> Vec<ActionButtonAction> {
        let entries = if self.last_rl_open {
            &self.config.action_button.rocket_league_open
        } else {
            &self.config.action_button.rocket_league_closed
        };
        entries
            .iter()
            .filter(|entry| entry.enabled)
            .map(|entry| entry.action)
            .collect()
    }

    fn render_action_button(&mut self, ui: &mut egui::Ui) {
        if !self.config.action_button.show_in_header { return; }
        let actions = self.enabled_action_button_actions();
        let Some((&primary, secondary)) = actions.split_first() else {
            return;
        };

        if secondary.is_empty() {
            if ui.button(primary.label()).clicked() {
                self.execute_action_button_action(primary, ui.ctx());
            }
            return;
        }

        let mut run_primary = false;
        let mut selected = None;
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.horizontal(|ui| {
                let main = ui.add(egui::Button::new(primary.label()).corner_radius(
                    egui::CornerRadius {
                        nw: 3,
                        ne: 0,
                        sw: 3,
                        se: 0,
                    },
                ));
                let arrow = ui.add(
                    egui::Button::new("")
                        .min_size(egui::vec2(24.0, 0.0))
                        .corner_radius(egui::CornerRadius {
                            nw: 0,
                            ne: 3,
                            sw: 0,
                            se: 3,
                        }),
                );
                run_primary = main.clicked();
                let arrow_visuals = ui.style().interact(&arrow);
                let center = arrow.rect.center();
                ui.painter().line_segment(
                    [
                        center + egui::vec2(-3.5, -1.5),
                        center + egui::vec2(0.0, 2.0),
                    ],
                    arrow_visuals.fg_stroke,
                );
                ui.painter().line_segment(
                    [
                        center + egui::vec2(0.0, 2.0),
                        center + egui::vec2(3.5, -1.5),
                    ],
                    arrow_visuals.fg_stroke,
                );

                let combined_rect = main.rect.union(arrow.rect);
                let popup_anchor = ui.interact(
                    combined_rect,
                    ui.make_persistent_id("action_button_menu_anchor"),
                    egui::Sense::hover(),
                );
                egui::Popup::menu(&popup_anchor)
                    .open_memory(arrow.clicked().then_some(egui::SetOpenCommand::Toggle))
                    .align(egui::RectAlign::BOTTOM_END)
                    .width(combined_rect.width())
                    .show(|ui| {
                        for &action in secondary {
                            if ui.button(action.label()).clicked() {
                                selected = Some(action);
                                ui.close();
                            }
                        }
                    });
            });
        });
        if run_primary {
            self.execute_action_button_action(primary, ui.ctx());
        } else if let Some(action) = selected {
            self.execute_action_button_action(action, ui.ctx());
        }
    }

    fn render_action_button_state_editor(
        ui: &mut egui::Ui,
        id: &'static str,
        entries: &mut Vec<ActionButtonEntry>,
    ) -> bool {
        let enabled_count = entries.iter().filter(|entry| entry.enabled).count();
        let mut moved = None;
        let mut changed = false;

        for (index, entry) in entries.iter_mut().enumerate() {
            let row_id = egui::Id::new((id, entry.action));
            let (_, dropped) = ui.dnd_drop_zone::<usize, _>(
                egui::Frame::new().inner_margin(egui::Margin::symmetric(4, 2)),
                |ui| {
                    ui.horizontal(|ui| {
                        ui.weak(format!("{}.", index + 1));
                        ui.dnd_drag_source(row_id, index, |ui| {
                            ui.weak("::");
                        });
                        let can_toggle = !entry.enabled || enabled_count > 1;
                        if ui
                            .add_enabled(
                                can_toggle,
                                egui::Checkbox::new(&mut entry.enabled, entry.action.label()),
                            )
                            .on_disabled_hover_text(t("action-keep-one"))
                            .changed()
                        {
                            changed = true;
                        }
                    });
                },
            );
            if let Some(from) = dropped {
                moved = Some((*from, index));
            }
        }

        if let Some((from, to)) = moved
            && from != to
            && from < entries.len()
        {
            let entry = entries.remove(from);
            entries.insert(to.min(entries.len()), entry);
            changed = true;
        }
        changed
    }

    fn render_action_button_settings(&mut self, ui: &mut egui::Ui) {
        if ui.checkbox(&mut self.config.action_button.show_in_header, "Show action button in header").changed() { self.save_config(); }
        ui.label(t("action-settings-intro"));
        ui.weak(t("action-settings-hint"));
        ui.add_space(12.0);

        ui.strong(t("action-state-closed"));
        let closed_changed = Self::render_action_button_state_editor(
            ui,
            "action_button_closed",
            &mut self.config.action_button.rocket_league_closed,
        );
        ui.add_space(12.0);
        ui.strong(t("action-state-open"));
        let open_changed = Self::render_action_button_state_editor(
            ui,
            "action_button_open",
            &mut self.config.action_button.rocket_league_open,
        );
        if closed_changed || open_changed {
            self.save_config();
        }
    }

    fn render_settings_tab(&mut self, ui: &mut egui::Ui, modern_navigation: bool) {
        if modern_navigation && self.render_modern_manager(ui) {
            return;
        }
        self.render_hebnix_settings(ui, modern_navigation);
    }

    fn render_hebnix_settings(&mut self, ui: &mut egui::Ui, modern_navigation: bool) {
        if self.hebnix_settings_tab == HebnixSettingsTab::Active {
            if modern_navigation {
                if self.active_settings_page == ActiveSettingsPage::Garage && self.egui_shell() {
                    let cooked = PathBuf::from(&self.config.settings.rl_path).join("TAGame").join("CookedPCConsole");
                    self.render_active_items(ui, &cooked, &cooked.join("Backups"));
                } else if self.active_settings_page == ActiveSettingsPage::Garage {
                    self.render_modern_swapper(ui);
                } else {
                    self.render_modern_manager(ui);
                }
                return;
            }
        }
        let ctx = ui.ctx().clone();

        if !modern_navigation {
            theme::secondary_navigation(ui, "hebnix_settings_list").show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("hebnix_settings_names")
                    .show(ui, |ui| {
                        crate::panel::followed(ui, |ui| {
                            let mut tabs = vec![
                                (HebnixSettingsTab::Active, t("nav-active")),
                                (HebnixSettingsTab::Interface, t("nav-settings-appearance")),
                                (HebnixSettingsTab::Directories, t("nav-files-folders")),
                                (HebnixSettingsTab::Preferences, t("settings-nav-preferences")),
                                (HebnixSettingsTab::System, t("settings-nav-system")),
                                (HebnixSettingsTab::Discord, t("settings-nav-discord")),
                                (HebnixSettingsTab::ActionButton, t("settings-nav-action-button")),
                            ];
                            // Hebnix Lite never applies swaps or patches, so it has no Active page
                            if crate::edition::is_lite() {
                                tabs.remove(0);
                            }
                            for (value, label) in tabs {
                                crate::i18n::layout::side_select(ui, &mut self.hebnix_settings_tab, value, label);
                            }
                        });
                    });
            });
        }
        egui::CentralPanel::default()
            .frame(crate::i18n::layout::subtab_content_frame())
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("hebnix_settings_view")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        crate::i18n::layout::bordered_panel(ui, |ui| {
                            crate::theme::page_heading(ui, match self.hebnix_settings_tab {
                                HebnixSettingsTab::Active => t("nav-active"),
                                HebnixSettingsTab::Interface => t("nav-settings-appearance"),
                                HebnixSettingsTab::Directories => t("nav-files-folders"),
                                HebnixSettingsTab::Preferences => t("settings-heading-preferences"),
                                HebnixSettingsTab::Discord => t("settings-heading-discord"),
                                HebnixSettingsTab::ActionButton => t("settings-heading-action-button"),
                                HebnixSettingsTab::System => t("settings-heading-system"),
                            });
                            ui.separator();

                            match self.hebnix_settings_tab {
                                HebnixSettingsTab::Interface => {
                                    if ui.checkbox(&mut self.config.settings.remove_patches_on_close, "Remove on close").changed() { self.save_config(); }
                                    ui.horizontal_wrapped(|ui| {
                                        ui.selectable_value(
                                            &mut self.appearance_subtab,
                                            AppearanceSubTab::General,
                                            t("settings-appearance-general"),
                                        );
                                        ui.selectable_value(
                                            &mut self.appearance_subtab,
                                            AppearanceSubTab::Theme,
                                            t("settings-appearance-theme"),
                                        );
                                    });
                                    ui.separator();
                                    if self.appearance_subtab == AppearanceSubTab::Theme {
                                        #[cfg(windows)]
                                        {
                                            let mut mode = if self.config.settings.legacy_ui { 2 }
                                                else if self.config.settings.wry_ui { 0 } else { 1 };
                                            let before = mode;
                                            ui.horizontal_wrapped(|ui| {
                                                ui.label("Interface:");
                                                egui::ComboBox::from_id_salt("layout-choice")
                                                    .selected_text(["Wry", "Modern", "Legacy"][mode])
                                                    .show_ui(ui, |ui| {
                                                        ui.selectable_value(&mut mode, 0, "Wry");
                                                        ui.selectable_value(&mut mode, 1, "Modern");
                                                        ui.selectable_value(&mut mode, 2, "Legacy");
                                                    });
                                            });
                                            if mode != before {
                                                self.switch_interface(mode == 2, mode == 0);
                                                ctx.request_repaint();
                                                return;
                                            }
                                            ui.add_space(8.0);
                                        }
                                        #[cfg(target_os = "linux")]
                                        {
                                            let mut legacy = self.config.settings.legacy_ui;
                                            ui.horizontal_wrapped(|ui| {
                                                ui.label("Interface:");
                                                ui.selectable_value(&mut legacy, false, "Modern UI");
                                                ui.selectable_value(&mut legacy, true, "Horizontal UI");
                                            });
                                            if legacy != self.config.settings.legacy_ui {
                                                self.config.settings.legacy_ui = legacy;
                                                self.save_config();
                                                ctx.request_repaint();
                                                return;
                                            }
                                            ui.add_space(8.0);
                                        }
                                        if ui.checkbox(&mut self.config.settings.cat_follows_mouse, "Cat follows mouse (real)").changed() {
                                            self.save_config();
                                        }
                                        ui.add_space(8.0);
                                        let label_w = label_column_width(ui, &[t("settings-theme-label")]);
                                        ui.horizontal_wrapped(|ui| {
                                            crate::i18n::layout::settings_label(ui, label_w, t("settings-theme-label"));
                                            let mut selected = self.config.settings.theme.clone();
                                            let mut changed = false;
                                            egui::ComboBox::from_id_salt("theme_select")
                                                .selected_text(selected.clone())
                                                .width(120.0)
                                                .show_ui(ui, |ui| {
                                                    for option in self.theme_options.clone() {
                                                        if ui
                                                            .selectable_value(
                                                                &mut selected,
                                                                option.clone(),
                                                                option,
                                                            )
                                                            .changed()
                                                        {
                                                            changed = true;
                                                        }
                                                    }
                                                });
                                            if changed {
                                                self.change_theme(&ctx, &selected);
                                            }
                                            if ui.button(t("btn-refresh")).clicked() {
                                                self.theme_options = theme::list_themes(&self.themes_dir);
                                                let selected = self.config.settings.theme.clone();
                                                self.change_theme(&ctx, &selected);
                                                self.console.write(format!(
                                                    "[Console] {}",
                                                    t("console-themes-rescanned")
                                                ));
                                            }
                                            let mut local = false;
                                            ui.menu_button("Install Theme ⏷", |ui| {
                                                local = ui.button("Local file (.toml / .zip)…").clicked();
                                                if ui.button("From Hebnix…").clicked() {
                                                    self.open_theme_store();
                                                }
                                            });
                                            if local || crate::file_pick::ready("app:5618") {
                                                let dialog = rfd::FileDialog::new()
                                                    .set_title(t("settings-import-themes"))
                                                    .add_filter("Theme", &["toml", "zip"]);
                                                if let Some(path) = crate::file_pick::file("app:5618", dialog) {
                                                    match crate::deep_link::import_theme_file(&path, &self.themes_dir, &self.fonts_dir) {
                                                        Ok(()) => {
                                                            self.theme_options = theme::list_themes(&self.themes_dir);
                                                            let selected = self.config.settings.theme.clone();
                                                            self.change_theme(&ctx, &selected);
                                                        }
                                                        Err(error) => {
                                                            let dialog = rfd::MessageDialog::new()
                                                                .set_title(t("settings-import-themes"))
                                                                .set_level(rfd::MessageLevel::Error)
                                                                .set_description(error);
                                                            let dialog = winutil::parent_message_dialog(dialog);
                                                            dialog.show();
                                                        }
                                                    }
                                                }
                                            }
                                            if ui.button(t("btn-open-folder")).clicked() {
                                                let _ = open::that(&self.themes_dir);
                                            }
                                            if ui.button(t("settings-open-fonts-folder")).clicked() {
                                                let _ = open::that(&self.fonts_dir);
                                            }
                                        });
                                        ui.add_space(8.0);
                                        self.theme_editor_ui(ui);

                                        return;
                                    }
                                    let label_w = label_column_width(
                                        ui,
                                        &[
                                            t("settings-keybind-label"),
                                            t("settings-language-label"),
                                            t("settings-opacity-label"),
                                            t("settings-toast-position-label"),
                                            t("system-default-tab"),
                                        ],
                                    );
                                    ui.horizontal(|ui| {
                                        crate::i18n::layout::settings_label(ui, label_w, t("settings-keybind-label"));
                                        let display = if self.capturing_hotkey {
                                            "...".to_string()
                                        } else {
                                            self.config.settings.hotkey.to_uppercase()
                                        };
                                        ui.add_enabled(
                                            false,
                                            egui::TextEdit::singleline(&mut display.clone())
                                                .desired_width(120.0),
                                        );
                                        let btn_text = if self.capturing_hotkey {
                                            t("settings-keybind-listening")
                                        } else {
                                            t("settings-keybind-set")
                                        };
                                        if ui
                                            .add_enabled(
                                                !self.capturing_hotkey,
                                                egui::Button::new(btn_text),
                                            )
                                            .clicked()
                                        {
                                            self.start_hotkey_capture(&ctx);
                                        }
                                    });

                                    ui.horizontal(|ui| {
                                        crate::i18n::layout::settings_label(ui, label_w, t("settings-language-label"));
                                        let mut chosen = self.config.settings.language.clone();
                                        let mut language_changed = false;
                                        let known = crate::i18n::available();
                                        let shown = if chosen.eq_ignore_ascii_case(crate::i18n::AUTO) {
                                            t("settings-language-auto")
                                        } else {
                                            known
                                                .iter()
                                                .find(|l| l.code.eq_ignore_ascii_case(&chosen))
                                                .map(crate::i18n::display_name)
                                                .unwrap_or_else(|| chosen.clone())
                                        };
                                        egui::ComboBox::from_id_salt("language_select")
                                            .selected_text(shown)
                                            .show_ui(ui, |ui| {
                                                language_changed |= ui
                                                    .selectable_value(
                                                        &mut chosen,
                                                        crate::i18n::AUTO.to_string(),
                                                        t("settings-language-auto"),
                                                    )
                                                    .changed();
                                                for locale in &known {
                                                    language_changed |= ui
                                                        .selectable_value(
                                                            &mut chosen,
                                                            locale.code.clone(),
                                                            crate::i18n::display_name(locale),
                                                        )
                                                        .changed();
                                                }
                                            });
                                        if language_changed {
                                            self.change_language(&ctx, &chosen);
                                        }
                                    });

                                    ui.horizontal(|ui| {
                                        crate::i18n::layout::settings_label(ui, label_w, t("settings-opacity-label"));
                                        let slider = ui.add(
                                            egui::Slider::new(
                                                &mut self.config.settings.window_opacity,
                                                0.5..=1.0,
                                            )
                                            .fixed_decimals(2),
                                        );
                                        if slider.changed() {
                                            let theme_name = self.config.settings.theme.clone();
                                            let _ = theme::apply_theme(
                                                &ctx,
                                                &self.themes_dir,
                                                &self.fonts_dir,
                                                &theme_name,
                                            );
                                            theme::apply_window_opacity(
                                                &ctx,
                                                self.config.settings.window_opacity,
                                            );
                                        }
                                        if slider.drag_stopped() || slider.lost_focus() {
                                            self.save_config();
                                        }
                                    });

                                    #[cfg(target_os = "linux")]
                                    ui.horizontal(|ui| {
                                        crate::i18n::layout::settings_label(ui, label_w, t("settings-overlay-font-label"));
                                        let default_label = t("settings-overlay-font-default");
                                        let current = self.config.settings.overlay_font.clone();
                                        let mut chosen = current.clone();
                                        egui::ComboBox::from_id_salt("overlay_font_select")
                                            .selected_text(if current.is_empty() {
                                                default_label.clone()
                                            } else {
                                                current.clone()
                                            })
                                            .width(160.0)
                                            .show_ui(ui, |ui| {
                                                ui.selectable_value(
                                                    &mut chosen,
                                                    String::new(),
                                                    default_label,
                                                );
                                                // only scanned while the list is open
                                                for name in theme::list_fonts(&self.fonts_dir) {
                                                    ui.selectable_value(&mut chosen, name.clone(), name);
                                                }
                                            });
                                        if chosen != current {
                                            self.config.settings.overlay_font = chosen;
                                            apply_overlay_font(&self.fonts_dir, &self.config.settings);
                                            self.save_config();
                                        }
                                        if ui.button(t("settings-open-fonts-folder")).clicked() {
                                            let _ = open::that(&self.fonts_dir);
                                        }
                                    });

                                    #[cfg(target_os = "linux")]
                                    ui.horizontal(|ui| {
                                        crate::i18n::layout::settings_label(ui, label_w, t("settings-overlay-font-weight-label"));
                                        const WEIGHTS: [(u32, &str); 9] = [
                                            (100, "Thin"),
                                            (200, "ExtraLight"),
                                            (300, "Light"),
                                            (400, "Regular"),
                                            (500, "Medium"),
                                            (600, "SemiBold"),
                                            (700, "Bold"),
                                            (800, "ExtraBold"),
                                            (900, "Black"),
                                        ];
                                        let name = |w: u32| {
                                            WEIGHTS
                                                .iter()
                                                .find(|(v, _)| *v == w)
                                                .map(|(v, n)| format!("{n} ({v})"))
                                                .unwrap_or_else(|| w.to_string())
                                        };
                                        let mut changed = false;
                                        let settings = &mut self.config.settings;
                                        for (salt, label, weight) in [
                                            (
                                                "overlay_font_weight_select",
                                                t("settings-overlay-font-weight-regular"),
                                                &mut settings.overlay_font_weight,
                                            ),
                                            (
                                                "overlay_font_bold_weight_select",
                                                t("settings-overlay-font-weight-bold"),
                                                &mut settings.overlay_font_bold_weight,
                                            ),
                                        ] {
                                            ui.label(label);
                                            egui::ComboBox::from_id_salt(salt)
                                                .selected_text(name(*weight))
                                                .width(130.0)
                                                .show_ui(ui, |ui| {
                                                    for (value, _) in WEIGHTS {
                                                        changed |= ui
                                                            .selectable_value(weight, value, name(value))
                                                            .changed();
                                                    }
                                                })
                                                .response
                                                .on_hover_text(t("settings-overlay-font-weight-hint"));
                                        }
                                        if changed {
                                            apply_overlay_font(&self.fonts_dir, &self.config.settings);
                                            self.save_config();
                                        }
                                    });

                                    ui.horizontal(|ui| {
                                        crate::i18n::layout::settings_label(ui, label_w, t("settings-toast-position-label"));
                                        let mut changed = false;
                                        egui::ComboBox::from_id_salt("toast_position_select")
                                            .selected_text(self.config.settings.toast_position.label())
                                            .show_ui(ui, |ui| {
                                                for pos in crate::toast::ToastPos::ALL {
                                                    changed |= ui
                                                        .selectable_value(
                                                            &mut self.config.settings.toast_position,
                                                            pos,
                                                            pos.label(),
                                                        )
                                                        .changed();
                                                }
                                            });
                                        if changed {
                                            self.save_config();
                                        }
                                    });
                                    ui.add_space(8.0);
                                    ui.horizontal(|ui| {
                                        crate::i18n::layout::settings_label(ui, label_w, t("system-default-tab"));
                                        let mut selected =
                                            Tab::from_config_key(&self.config.settings.default_tab);
                                        egui::ComboBox::from_id_salt("default_tab")
                                            .selected_text(selected.label())
                                            .show_ui(ui, |ui| {
                                                for &tab in Tab::visible() {
                                                    ui.selectable_value(
                                                        &mut selected,
                                                        tab,
                                                        tab.label(),
                                                    );
                                                }
                                            });
                                        if self.config.settings.default_tab != selected.config_key() {
                                            self.config.settings.default_tab =
                                                selected.config_key().to_string();
                                            self.save_config();
                                        }
                                    });
                                }

                                HebnixSettingsTab::Directories => {
                                    ui.label(
                                        egui::RichText::new(t("settings-dirs-autodetected"))
                                            .size(11.0)
                                            .color(egui::Color32::GRAY),
                                    );
                                    ui.add_space(8.0);

                                    // ini key names are technical, they stay untranslated
                                    let label_w = label_column_width(
                                        ui,
                                        &[
                                            t("settings-rl-folder-label"),
                                            "Rocket League Documents:".to_string(),
                                            t("settings-statsapi-ini-label"),
                                            "PacketSendRate:".to_string(),
                                            "Port:".to_string(),
                                            "WebPort:".to_string(),
                                            t("settings-replay-save-folder"),
                                        ],
                                    );
                                    ui.horizontal(|ui| {
                                        crate::i18n::layout::settings_label(ui, label_w, t("settings-rl-folder-label"));
                                        ui.add_enabled(
                                            false,
                                            egui::TextEdit::singleline(
                                                &mut self.config.settings.rl_path,
                                            )
                                            .desired_width(480.0),
                                        );
                                        if ui.button(t("btn-browse")).clicked() || crate::file_pick::ready("app:5918") {
                                            if let Some(dir) = crate::file_pick::folder("app:5918", rfd::FileDialog::new()
                                                .set_directory(&self.config.settings.rl_path)
                                                )
                                            {
                                                self.reload_game_patcher_state(&dir.to_string_lossy());
                                                self.refresh_stats_api_viewer();
                                            }
                                        }
                                    });

                                    // saves and logs live in the game's Wine prefix, not the
                                    // game folder; found automatically unless picked here
                                    #[cfg(target_os = "linux")]
                                    {
                                        let rl_docs = hebnix_sdk::process::rocket_league_documents_dir()
                                            .map(|docs| docs.join("My Games").join("Rocket League"));
                                        let picked = !self.config.settings.rl_documents_path.trim().is_empty();
                                        ui.horizontal(|ui| {
                                            crate::i18n::layout::settings_label(ui, label_w, "Rocket League Documents:");
                                            let mut display = match (&rl_docs, picked) {
                                                (Some(path), true) => path.display().to_string(),
                                                (Some(path), false) => format!("{} (found automatically)", path.display()),
                                                (None, _) => "Not found, start Rocket League once or pick it".to_string(),
                                            };
                                            ui.add_enabled(
                                                false,
                                                egui::TextEdit::singleline(&mut display).desired_width(480.0),
                                            );
                                            if ui.button(t("btn-browse")).clicked() || crate::file_pick::ready("app:5954") {
                                                let mut dialog = rfd::FileDialog::new();
                                                if let Some(path) = &rl_docs {
                                                    dialog = dialog.set_directory(path);
                                                }
                                                if let Some(dir) = crate::file_pick::folder("app:5954", dialog) {
                                                    self.config.settings.rl_documents_path =
                                                        dir.to_string_lossy().to_string();
                                                    apply_rl_documents_path(&self.config.settings);
                                                    self.save_config();
                                                }
                                            }
                                            if picked && ui.button("Reset").clicked() {
                                                self.config.settings.rl_documents_path.clear();
                                                apply_rl_documents_path(&self.config.settings);
                                                self.save_config();
                                            }
                                        });
                                        let docs_root = rl_docs
                                            .as_ref()
                                            .and_then(|path| path.parent())
                                            .and_then(|path| path.parent());
                                        if picked
                                            && docs_root.is_none_or(|docs| {
                                                hebnix_sdk::process::wine_prefix::rocket_league_activity(docs).is_none()
                                            })
                                        {
                                            ui.colored_label(
                                                egui::Color32::YELLOW,
                                                "No Rocket League saves or logs in this folder. Pick its My Games/Rocket League folder inside the Wine prefix.",
                                            );
                                        }
                                        ui.label(
                                            egui::RichText::new(
                                                "Where Rocket League keeps saves and logs: My Games/Rocket League in its Wine prefix's Documents, e.g. ~/Games/Heroic/Prefixes/rocketleague/pfx/drive_c/users/steamuser/Documents/My Games/Rocket League.",
                                            )
                                            .size(11.0)
                                            .color(egui::Color32::GRAY),
                                        );
                                    }

                                    ui.horizontal(|ui| {
                                        crate::i18n::layout::settings_label(ui, label_w, t("settings-statsapi-ini-label"));
                                        ui.add_enabled(
                                            false,
                                            egui::TextEdit::singleline(
                                                &mut self.config.settings.statsapi_path,
                                            )
                                            .desired_width(480.0),
                                        );
                                        if ui.button(t("btn-browse")).clicked() || crate::file_pick::ready("app:6009") {
                                            let start_dir = std::path::Path::new(
                                                &self.config.settings.statsapi_path,
                                            )
                                            .parent()
                                            .map(|p| p.to_path_buf())
                                            .unwrap_or_default();
                                            if let Some(file) = crate::file_pick::file("app:6009", rfd::FileDialog::new()
                                                .set_directory(start_dir)
                                                .add_filter(t("filter-ini-files"), &["ini"])
                                                )
                                            {
                                                self.config.settings.statsapi_path =
                                                    file.to_string_lossy().to_string();
                                                self.save_config();
                                                self.refresh_stats_api_viewer();
                                            }
                                        }
                                    });

                                    ui.horizontal(|ui| {
                                        crate::i18n::layout::settings_label(ui, label_w, t("hebnix-settings-packetsendrate"));
                                        let resp = ui.add(
                                            egui::TextEdit::singleline(&mut self.packet_rate_edit)
                                                .hint_text(t("settings-not-found"))
                                                .desired_width(100.0),
                                        );
                                        if resp.changed() {
                                            self.packet_rate_edit.retain(|c| c.is_ascii_digit());
                                        }
                                        if resp.lost_focus() {
                                            let current = self.packet_rate.clone().unwrap_or_default();
                                            if !self.packet_rate_edit.is_empty()
                                                && self.packet_rate_edit != current
                                            {
                                                let value = self.packet_rate_edit.clone();
                                                self.update_ini_setting("PacketSendRate", &value);
                                            } else {
                                                self.packet_rate_edit = current;
                                            }
                                        }
                                        if self.packet_rate.as_deref() != Some("20")
                                            && ui
                                                .add(
                                                    egui::Button::new(t_args(
                                                        "settings-set-value",
                                                        &[("value", "20".into())],
                                                    ))
                                                    .fill(egui::Color32::from_rgb(0xd3, 0x54, 0x00)),
                                                )
                                                .clicked()
                                        {
                                            self.update_ini_setting("PacketSendRate", "20");
                                        }
                                    });

                                    ui.horizontal(|ui| {
                                        crate::i18n::layout::settings_label(ui, label_w, t("hebnix-settings-port"));
                                        let resp = ui.add(
                                            egui::TextEdit::singleline(&mut self.port_edit)
                                                .hint_text(t("settings-not-found"))
                                                .desired_width(100.0),
                                        );
                                        if resp.changed() {
                                            self.port_edit.retain(|c| c.is_ascii_digit());
                                        }
                                        if resp.lost_focus() {
                                            let current = self.port_value.clone().unwrap_or_default();
                                            let valid = self
                                                .port_edit
                                                .parse::<u16>()
                                                .map(|p| p > 0)
                                                .unwrap_or(false);
                                            if valid && self.port_edit != current {
                                                let value = self.port_edit.clone();
                                                self.update_ini_setting("Port", &value);
                                            } else {
                                                self.port_edit = current;
                                            }
                                        }
                                        if self.port_value.as_deref() != Some("49123")
                                            && ui
                                                .add(
                                                    egui::Button::new(t("btn-reset")).fill(
                                                        egui::Color32::from_rgb(0xc0, 0x39, 0x2b),
                                                    ),
                                                )
                                                .clicked()
                                        {
                                            self.update_ini_setting("Port", "49123");
                                        }
                                        if ui.button(t("btn-refresh")).clicked() {
                                            self.refresh_stats_api_viewer();
                                        }
                                    });

                                    ui.horizontal(|ui| {
                                        crate::i18n::layout::settings_label(ui, label_w, t("hebnix-settings-webport"));
                                        let resp = ui.add(
                                            egui::TextEdit::singleline(&mut self.web_port_edit)
                                                .hint_text(t("settings-not-found"))
                                                .desired_width(100.0),
                                        );
                                        if resp.changed() {
                                            self.web_port_edit.retain(|c| c.is_ascii_digit());
                                        }
                                        if resp.lost_focus() {
                                            let current =
                                                self.web_port_value.clone().unwrap_or_default();
                                            let valid = self
                                                .web_port_edit
                                                .parse::<u16>()
                                                .map(|p| p > 0)
                                                .unwrap_or(false);
                                            if valid && self.web_port_edit != current {
                                                let value = self.web_port_edit.clone();
                                                self.update_ini_setting("WebPort", &value);
                                            } else {
                                                self.web_port_edit = current;
                                            }
                                        }
                                        if self.web_port_value.as_deref() != Some("49124")
                                            && ui
                                                .add(
                                                    egui::Button::new(t_args(
                                                        "settings-set-value",
                                                        &[("value", "49124".into())],
                                                    ))
                                                    .fill(egui::Color32::from_rgb(0xd3, 0x54, 0x00)),
                                                )
                                                .clicked()
                                        {
                                            self.update_ini_setting("WebPort", "49124");
                                        }
                                    });

                                    ui.label(
                                        egui::RichText::new(t("settings-ini-restart-note"))
                                            .size(11.0)
                                            .color(egui::Color32::GRAY),
                                    );

                                    ui.add_space(8.0);
                                    let replay_folder = crate::auto_upload_replays::configured_replay_directory(
                                        &self.config.replay_upload,
                                        std::path::Path::new(&self.config.settings.rl_path),
                                        &self.config.rl_launch,
                                    );
                                    ui.horizontal(|ui| {
                                        crate::i18n::layout::settings_label(ui, label_w, t("settings-replay-save-folder"));
                                        let mut display = replay_folder.as_ref()
                                            .map(|path| path.display().to_string())
                                            .unwrap_or_else(|error| error.clone());
                                        ui.add_enabled(false, egui::TextEdit::singleline(&mut display).desired_width(480.0));
                                        if ui.button(t("btn-browse")).clicked() || crate::file_pick::ready("app:6158") {
                                            let mut dialog = rfd::FileDialog::new();
                                            if let Ok(path) = &replay_folder {
                                                dialog = dialog.set_directory(path);
                                            }
                                            if let Some(folder) = crate::file_pick::folder("app:6158", dialog) {
                                                self.config.replay_upload.save_directory = folder.to_string_lossy().into_owned();
                                                self.save_config();
                                            }
                                        }
                                        if !self.config.replay_upload.save_directory.is_empty()
                                            && ui.button(t("btn-reset")).clicked()
                                        {
                                            self.config.replay_upload.save_directory.clear();
                                            self.save_config();
                                        }
                                    });

                                    ui.add_space(12.0);
                                    ui.separator();
                                    ui.add_space(4.0);
                                    ui.strong(t("settings-rl-launch-heading"));
                                    ui.label(
                                        egui::RichText::new(t("settings-rl-launch-desc"))
                                            .size(11.0)
                                            .color(egui::Color32::GRAY),
                                    );
                                    let mode_label = match self.config.rl_launch.mode {
                                        crate::config::RlLaunchMode::Unconfigured => {
                                            t("settings-rl-mode-unconfigured")
                                        }
                                        crate::config::RlLaunchMode::SteamNative => {
                                            t("settings-rl-mode-steam-native")
                                        }
                                        crate::config::RlLaunchMode::EpicDirect => {
                                            t("settings-rl-mode-epic-direct")
                                        }
                                        crate::config::RlLaunchMode::SteamShortcut => {
                                            t("settings-rl-mode-steam-shortcut")
                                        }
                                    };
                                    ui.label(t_args(
                                        "settings-rl-current-setup",
                                        &[("mode", mode_label.as_str().into())],
                                    ));
                                    if ui.button(t("settings-rl-launch-setup-button")).clicked() {
                                        self.rl_launch_draft = self.config.rl_launch.clone();
                                        self.rl_launch_shortcut_candidates.clear();
                                        self.rl_launch_shortcut_search.clear();
                                        self.rl_launch_setup_open = true;
                                    }
                                }

                                HebnixSettingsTab::Discord => {
                                    let mut changed = false;
                                    if ui
                                        .checkbox(
                                            &mut self.config.settings.discord_rich_presence,
                                            t("discord-enable"),
                                        )
                                        .changed()
                                    {
                                        self.discord_presence
                                            .configure(self.config.settings.discord_rich_presence);
                                        changed = true;
                                    }
                                    if ui
                                        .checkbox(
                                            &mut self.config.settings.discord_rocket_league_only,
                                            t("discord-rl-only"),
                                        )
                                        .changed()
                                    {
                                        changed = true;
                                    }
                                    ui.add_space(8.0);
                                    ui.label(t("discord-message-label"));
                                    let mut game_state = self.config.settings.discord_game_state;
                                    if ui
                                        .checkbox(&mut game_state, t("discord-game-state"))
                                        .changed()
                                    {
                                        self.config.settings.discord_game_state = game_state;
                                        changed = true;
                                    }

                                    ui.indent("discord_game_state_fields", |ui| {
                                        ui.add_enabled_ui(
                                            self.config.settings.discord_game_state,
                                            |ui| {
                                                let selected = self.config.settings.discord_show_score
                                                    as u8
                                                    + self.config.settings.discord_show_map as u8
                                                    + self.config.settings.discord_show_gamemode as u8;
                                                if ui
                                                    .add_enabled(
                                                        !self.config.settings.discord_show_score
                                                            || selected > 1,
                                                        egui::Checkbox::new(
                                                            &mut self
                                                                .config
                                                                .settings
                                                                .discord_show_score,
                                                            t("discord-show-score"),
                                                        ),
                                                    )
                                                    .changed()
                                                {
                                                    changed = true;
                                                }
                                                let selected = self.config.settings.discord_show_score
                                                    as u8
                                                    + self.config.settings.discord_show_map as u8
                                                    + self.config.settings.discord_show_gamemode as u8;
                                                if ui
                                                    .add_enabled(
                                                        !self.config.settings.discord_show_map
                                                            || selected > 1,
                                                        egui::Checkbox::new(
                                                            &mut self.config.settings.discord_show_map,
                                                            t("discord-show-map"),
                                                        ),
                                                    )
                                                    .changed()
                                                {
                                                    changed = true;
                                                }
                                                let selected = self.config.settings.discord_show_score
                                                    as u8
                                                    + self.config.settings.discord_show_map as u8
                                                    + self.config.settings.discord_show_gamemode as u8;
                                                if ui
                                                    .add_enabled(
                                                        !self.config.settings.discord_show_gamemode
                                                            || selected > 1,
                                                        egui::Checkbox::new(
                                                            &mut self
                                                                .config
                                                                .settings
                                                                .discord_show_gamemode,
                                                            t("discord-show-gamemode"),
                                                        ),
                                                    )
                                                    .changed()
                                                {
                                                    changed = true;
                                                }
                                            },
                                        );
                                    });

                                    ui.horizontal(|ui| {
                                        let mut custom = !self.config.settings.discord_game_state;
                                        if ui.checkbox(&mut custom, t("discord-custom")).changed() {
                                            self.config.settings.discord_game_state = !custom;
                                            changed = true;
                                        }
                                        if ui
                                            .add_enabled(
                                                custom,
                                                egui::TextEdit::singleline(
                                                    &mut self.config.settings.discord_custom_message,
                                                )
                                                .hint_text(t("discord-custom-hint"))
                                                .desired_width(280.0),
                                            )
                                            .changed()
                                        {
                                            changed = true;
                                        }
                                    });
                                    if self.config.settings.discord_game_state {
                                        ui.label(
                                            egui::RichText::new(t("discord-custom-disabled-note"))
                                                .size(11.0)
                                                .color(egui::Color32::GRAY),
                                        );
                                    }
                                    if changed {
                                        self.save_config();
                                        self.refresh_discord_presence();
                                    }
                                    let ctx = ui.ctx().clone();
                                    self.discord_link.show(ui, &ctx);
                                }

                                HebnixSettingsTab::ActionButton => {
                                    self.render_action_button_settings(ui);
                                }

                                HebnixSettingsTab::Active => {
                                    let previous = self.active_settings_page;
                                    Self::page_tabs(ui, &mut self.active_settings_page, &ActiveSettingsPage::PAGES);
                                    if previous != self.active_settings_page && self.active_settings_page == ActiveSettingsPage::History {
                                        self.upk_history.enter();
                                    }
                                    match self.active_settings_page {
                                        ActiveSettingsPage::Garage => {
                                            let cooked = PathBuf::from(&self.config.settings.rl_path).join("TAGame").join("CookedPCConsole");
                                            self.render_active_items(ui, &cooked, &cooked.join("Backups"));
                                        }
                                        ActiveSettingsPage::Cosmetics => self.render_editor_content(ui, ItemsMode::Manage),
                                        ActiveSettingsPage::History => self.render_editor_content(ui, ItemsMode::History),
                                        ActiveSettingsPage::Spawned => self.render_spawned_items(ui),
                                    }
                                }
                                HebnixSettingsTab::Preferences => {
                                    use crate::config::BlackInfinium;
                                    ui.label(t("preferences-black-infinium"));
                                    ui.label(egui::RichText::new(t("preferences-black-infinium-hint")).weak());
                                    for (value, key) in [
                                        (BlackInfinium::Ask, "preferences-black-infinium-ask"),
                                        (BlackInfinium::Bakkes, "preferences-black-infinium-bakkes"),
                                        (BlackInfinium::Vanilla, "preferences-black-infinium-vanilla"),
                                    ] {
                                        if ui
                                            .radio_value(&mut self.config.settings.black_infinium, value, t(key))
                                            .changed()
                                        {
                                            let _ = self.config.save(&self.base_dir);
                                        }
                                    }
                                }
                                HebnixSettingsTab::System => {
                                    let cooked_pc = PathBuf::from(&self.config.settings.rl_path).join("TAGame").join("CookedPCConsole");
                                    if self.maintenance.tab {
                                        if ui.button("Back to System").clicked() { self.maintenance.tab = false; }
                                        if self.maintenance.render(ui, true, &self.base_dir) { self.run_maintenance(ui.ctx()); }
                                        return;
                                    }
                                    let label_w = label_column_width(
                                        ui,
                                        &[
                                            t(START_WITH_SYSTEM_KEY),
                                            t("system-start-in-tray"),
                                            t("system-run-as-admin"),
                                            t("system-close-to-tray"),
                                            t("system-p2p"),
                                            t("system-suppress-left"),
                                            t("system-console-timestamps"),
                                            t("system-fullscreen-override"),
                                            #[cfg(windows)]
                                            t("system-gpu-acceleration"),
                                            t("system-allow-draw-focus"),
                                            t("system-limit-hotkey"),
                                            t("system-statsapi-rate"),
                                            t("system-default-tab"),
                                            "Overlay refresh rate:".to_string(),
                                            t("plugins-game-drawn-interval"),
                                        ],
                                    );
                                    ui.horizontal(|ui| {
                                        crate::i18n::layout::settings_label(ui, label_w, "Edition:".to_string());
                                        let current = crate::edition::current();
                                        for (edition, name) in [
                                            (crate::edition::Edition::Full, "Hebnix"),
                                            (crate::edition::Edition::Lite, "Hebnix Lite"),
                                        ] {
                                            if ui.selectable_label(current == edition, name).clicked() && current != edition {
                                                self.request_edition(edition, ui.ctx());
                                            }
                                        }
                                    });
                                    ui.label(egui::RichText::new(if crate::edition::is_lite() {
                                        "Plugins only. Never patches Rocket League; features are removed when you switch."
                                    } else {
                                        "The full suite: item spawning, game patches, swapping and plugins."
                                    }).weak());
                                    ui.horizontal(|ui| {
                                        crate::i18n::layout::settings_label(ui, label_w, t(START_WITH_SYSTEM_KEY));
                                        if ui.checkbox(&mut self.startup_enabled, "").changed() {
                                            if let Err(e) =
                                                winutil::set_startup_enabled(self.startup_enabled)
                                            {
                                                self.console.write(format!(
                                                    "[Console] {}",
                                                    t_args(
                                                        "console-startup-failed",
                                                        &[("error", e.to_string().into())]
                                                    )
                                                ));
                                                self.startup_enabled = winutil::is_startup_enabled();
                                            }
                                        }
                                    });
                                    ui.horizontal(|ui| {
                                        crate::i18n::layout::settings_label(ui, label_w, t("system-start-in-tray"));
                                        if ui
                                            .checkbox(&mut self.config.settings.start_in_tray, "")
                                            .changed()
                                        {
                                            self.save_config();
                                        }
                                    });
                                    #[cfg(target_os = "linux")]
                                    ui.horizontal(|ui| {
                                        crate::i18n::layout::settings_label(ui, label_w, "Minimize to Tray:");
                                        let response = ui
                                            .checkbox(&mut self.config.settings.minimize_to_tray, "")
                                            .on_hover_text(
                                                "The toggle hotkey minimizes Hebnix instead of only hiding it. \
                                                 Turn this on if the hidden window still shows in your taskbar \
                                                 or blocks your desktop (GNOME, KDE and other desktops). \
                                                 Bring it back with the hotkey, the tray icon or your taskbar.",
                                            );
                                        if response.changed() {
                                            winutil::set_minimize_to_tray(self.config.settings.minimize_to_tray);
                                            self.save_config();
                                        }
                                    });
                                    #[cfg(target_os = "linux")]
                                    ui.horizontal(|ui| {
                                        use crate::config::HideMethod;
                                        crate::i18n::layout::settings_label(ui, label_w, "Hide method:");
                                        let name = |method| match method {
                                            HideMethod::Auto => "Auto",
                                            HideMethod::Wayland => "Native Wayland",
                                            HideMethod::XWayland => "XWayland",
                                        };
                                        let before = self.config.settings.hide_method;
                                        egui::ComboBox::from_id_salt("hide_method")
                                            .selected_text(name(before))
                                            .show_ui(ui, |ui| {
                                                for method in [HideMethod::Auto, HideMethod::Wayland, HideMethod::XWayland] {
                                                    ui.selectable_value(
                                                        &mut self.config.settings.hide_method,
                                                        method,
                                                        name(method),
                                                    );
                                                }
                                            })
                                            .response
                                            .on_hover_text(
                                                "Restart Hebnix to apply. Try XWayland if the toggle hotkey leaves \
                                                 a blank window behind. Native Wayland is sharper on scaled monitors. \
                                                 Auto uses XWayland on niri.",
                                            );
                                        if self.config.settings.hide_method != before {
                                            self.save_config();
                                        }
                                    });
                                    ui.horizontal(|ui| {
                                        crate::i18n::layout::settings_label(ui, label_w, t("system-close-to-tray"));
                                        if ui
                                            .checkbox(&mut self.config.settings.close_to_tray, "")
                                            .changed()
                                        {
                                            self.save_config();
                                        }
                                    });
                                    ui.horizontal(|ui| {
                                        crate::i18n::layout::settings_label(ui, label_w, t("system-p2p"));
                                        if ui
                                            .checkbox(&mut self.config.settings.p2p_file_sharing, "")
                                            .changed()
                                        {
                                            self.workshop
                                                .set_share_files(self.config.settings.p2p_file_sharing);
                                            self.save_config();
                                        }
                                    });
                                    ui.label(
                                        egui::RichText::new(t("system-p2p-note"))
                                            .size(11.0)
                                            .color(egui::Color32::GRAY),
                                    );
                                    ui.horizontal(|ui| {
                                        crate::i18n::layout::settings_label(ui, label_w, t("system-suppress-left"));
                                        if ui
                                            .checkbox(
                                                &mut self.config.settings.suppress_left_alerts,
                                                "",
                                            )
                                            .changed()
                                        {
                                            self.save_config();
                                        }
                                    });
                                    ui.horizontal(|ui| {
                                        crate::i18n::layout::settings_label(ui, label_w, t("system-console-timestamps"));
                                        if ui
                                            .checkbox(
                                                &mut self.config.settings.console_timestamps,
                                                "",
                                            )
                                            .changed()
                                        {
                                            self.save_config();
                                        }
                                    });
                                    ui.horizontal(|ui| {
                                        crate::i18n::layout::settings_label(ui, label_w, t("system-fullscreen-override"));
                                        if ui
                                            .checkbox(&mut self.config.settings.fullscreen_override, "")
                                            .changed()
                                        {
                                            self.save_config();
                                        }
                                    });
                                    ui.label(
                                        egui::RichText::new(t("system-fullscreen-override-note"))
                                            .size(11.0)
                                            .color(egui::Color32::GRAY),
                                    );
                                    {
                                        ui.horizontal(|ui| {
                                            crate::i18n::layout::settings_label(ui, label_w, t("system-gpu-acceleration"));
                                            let gpu = &mut self.config.settings.gpu_acceleration;
                                            if ui.checkbox(gpu, "").changed() {
                                                // Linux picks its renderer at startup
                                                #[cfg(windows)]
                                                eframe::egui_wgpu::use_gpu(*gpu);
                                                self.save_config();
                                            }
                                        });
                                        ui.label(
                                            egui::RichText::new(t("system-gpu-acceleration-note"))
                                                .size(11.0)
                                                .color(egui::Color32::GRAY),
                                        );
                                    }
                                    ui.horizontal(|ui| {
                                        crate::i18n::layout::settings_label(ui, label_w, t("system-allow-draw-focus"));
                                        if ui
                                            .checkbox(
                                                &mut self.config.settings.allow_draw_on_hebnix_focus,
                                                "",
                                            )
                                            .changed()
                                        {
                                            self.save_config();
                                        }
                                    });
                                    ui.horizontal(|ui| {
                                        crate::i18n::layout::settings_label(ui, label_w, t("system-limit-hotkey"));
                                        if ui
                                            .checkbox(
                                                &mut self
                                                    .config
                                                    .settings
                                                    .restrict_hotkey_to_hebnix_or_rocket_league,
                                                "",
                                            )
                                            .changed()
                                        {
                                            self.save_config();
                                        }
                                    });
                                    ui.horizontal(|ui| {
                                        crate::i18n::layout::settings_label(ui, label_w, t("system-statsapi-rate"));
                                        let mut show =
                                            !self.config.settings.suppress_statsapi_rate_warning;
                                        if ui.checkbox(&mut show, "").changed() {
                                            self.config.settings.suppress_statsapi_rate_warning = !show;
                                            self.save_config();
                                        }
                                    });
                                    ui.label(
                                        egui::RichText::new(t("system-statsapi-note"))
                                            .size(11.0)
                                            .color(egui::Color32::GRAY),
                                    );
                                    ui.add_space(8.0);
                                    ui.horizontal(|ui| {
                                    if ui
                                        .add_enabled(
                                            !self.epic_repair.running,
                                            egui::Button::new(t("action-fix-epic-connection")),
                                        )
                                        .clicked()
                                    {
                                        self.epic_repair.begin(ui.ctx());
                                        if self.epic_repair.running {
                                            self.spoofer_mgr.shutdown();
                                        }
                                    }
                                        if ui.button("Uninstall").clicked() { self.maintenance.tab = true; }
                                        self.delete_backups.render(ui, &cooked_pc);
                                    });
                                    ui.horizontal(|ui| {
                                        crate::i18n::layout::settings_label(ui, label_w, "Overlay refresh rate:");
                                        let slider = ui
                                            .add(
                                                egui::Slider::new(
                                                    &mut self.config.settings.overlay_refresh_fps,
                                                    20..=60,
                                                )
                                                .suffix(" fps"),
                                            )
                                            .on_hover_text(
                                                "How often the overlay and plugins update while Rocket League is open. Lower it to use less CPU on slower PCs, higher is smoother.",
                                            );
                                        if slider.drag_stopped() || slider.lost_focus() {
                                            self.save_config();
                                        }
                                    });
                                    ui.horizontal(|ui| {
                                        crate::i18n::layout::settings_label(ui, label_w, t("plugins-game-drawn-interval"));
                                        let current = self.config.settings.game_drawn_interval_ms;
                                        let mut selected = current;
                                        egui::ComboBox::from_id_salt("game-drawn-interval")
                                            .selected_text(format!("{selected} ms"))
                                            .show_ui(ui, |ui| {
                                                for ms in GAME_DRAWN_INTERVALS {
                                                    ui.selectable_value(&mut selected, ms, format!("{ms} ms"));
                                                }
                                            })
                                            .response
                                            .on_hover_text(t("plugins-game-drawn-interval-hover"));
                                        if selected != current {
                                            self.config.settings.game_drawn_interval_ms = selected;
                                            self.save_config();
                                        }
                                    });
                                    #[cfg(target_os = "linux")]
                                    ui.horizontal(|ui| {
                                        use crate::webview::render_mode::{self, Choice};
                                        crate::i18n::layout::settings_label(ui, label_w, "Overlay rendering:");
                                        let auto = if render_mode::default_software() {
                                            "Automatic (Software)"
                                        } else {
                                            "Automatic (Hardware)"
                                        };
                                        let label = |choice: Choice| match choice {
                                            Choice::Auto => auto,
                                            Choice::Hardware => "Hardware (GPU)",
                                            Choice::Software => "Software (CPU)",
                                        };
                                        let current = render_mode::choice();
                                        let mut selected = current;
                                        egui::ComboBox::from_id_salt("overlay-rendering")
                                            .selected_text(label(selected))
                                            .show_ui(ui, |ui| {
                                                for choice in [Choice::Auto, Choice::Hardware, Choice::Software] {
                                                    ui.selectable_value(&mut selected, choice, label(choice));
                                                }
                                            })
                                            .response
                                            .on_hover_text(
                                                "How plugin HTML overlays (Controller Overlay and others) are drawn. \
                                                 Automatic uses Hardware on Hyprland and Software everywhere else, \
                                                 where the GPU overlay updates slowly. Software uses more CPU. \
                                                 Switches to Software by itself if the GPU overlay crashed Hebnix. \
                                                 Takes effect after restarting Hebnix.",
                                            );
                                        if selected != current {
                                            if let Err(error) = render_mode::set_choice(selected) {
                                                self.console.write(format!("[Core] Could not save the overlay rendering setting: {error}"));
                                            } else {
                                                self.console.write("[Core] Overlay rendering changes after restarting Hebnix.");
                                            }
                                        }
                                        if render_mode::choice_is_software(render_mode::choice()) != render_mode::software() {
                                            ui.weak("(restart Hebnix)");
                                        }
                                    });
                                    ui.add_space(8.0);
                                    ui.separator();
                                    self.render_spoofer_certificate_settings(ui);
                                }
                            }
                        });
                        if self.hebnix_settings_tab == HebnixSettingsTab::Interface
                            && self.appearance_subtab == AppearanceSubTab::General
                        {
                            ui.add_space(8.0);
                            self.render_controller_panel_settings(ui);
                        }
                    });
            });
    }

    fn render_controller_panel_settings(&mut self, ui: &mut egui::Ui) {
        let settings = &mut self.config.settings;
        let mut changed = false;
        crate::i18n::layout::bordered_panel(ui, |ui| {
            ui.heading("Controller panel");
            ui.separator();
            changed |= ui.checkbox(&mut settings.panel_enabled, "Enable controller panel").changed();
            // the L3 + R3 chord is off for now (panel.rs)
            // ui.weak("Open the panel beside the game with L3 + R3.");
            ui.add_enabled_ui(settings.panel_enabled, |ui| {
                let label_w = label_column_width(ui, &["Opens from".into(), "Width".into()]);
                ui.horizontal(|ui| {
                    crate::i18n::layout::settings_label(ui, label_w, "Opens from");
                    changed |= ui.selectable_value(&mut settings.panel_left, true, "Left").changed();
                    changed |= ui.selectable_value(&mut settings.panel_left, false, "Right").changed();
                });
                ui.horizontal(|ui| {
                    crate::i18n::layout::settings_label(ui, label_w, "Width");
                    changed |= ui.add(egui::Slider::new(&mut settings.panel_width, 0.2..=0.5)
                        .custom_formatter(|value, _| format!("{:.0}%", value * 100.0)))
                        .on_hover_text("Share of the game window the panel covers")
                        .changed();
                });
                changed |= ui.checkbox(&mut settings.panel_animate, "Slide in like a drawer").changed();
                changed |= ui.checkbox(&mut settings.panel_advanced, "Show every page (Advanced mode)").changed();
            });
        });
        if changed {
            self.save_config();
            if !self.config.settings.panel_enabled && self.panel.active {
                self.set_hidden(ui.ctx(), true);
            }
        }
    }

    fn change_theme(&mut self, ctx: &egui::Context, choice: &str) {
        let error_file = self.base_dir.join("theme_errors.txt");
        match theme::apply_theme(ctx, &self.themes_dir, &self.fonts_dir, choice) {
            Ok(()) => {
                let _ = std::fs::remove_file(&error_file);
                self.config.settings.theme = choice.to_string();
                self.save_config();
                self.console.write(format!(
                    "[Console] {}",
                    t_args("console-theme-changed", &[("theme", choice.into())])
                ));
                theme::apply_window_opacity(ctx, self.config.settings.window_opacity);
                self.offer_theme_font(ctx);
                return;
            }
            Err(e) => {
                let _ = std::fs::write(
                    &error_file,
                    format!("Runtime Theme Error ({choice}): {e}\n"),
                );
                let _ = theme::apply_theme(ctx, &self.themes_dir, &self.fonts_dir, "Dark");
                self.config.settings.theme = "Dark".to_string();
                self.save_config();
                self.console.write(format!(
                    "[Console] {}",
                    t_args("console-theme-failed", &[("theme", choice.into())])
                ));
            }
        }
        theme::apply_window_opacity(ctx, self.config.settings.window_opacity);
    }

    /// switch the UI language right away and remember it
    fn change_language(&mut self, ctx: &egui::Context, choice: &str) {
        crate::i18n::set_language(choice);
        self.config.settings.language = choice.to_string();
        self.save_config();

        // glyph fallback fonts depend on the language, so rebuild the fonts
        let theme_name = self.config.settings.theme.clone();
        let _ = theme::apply_theme(ctx, &self.themes_dir, &self.fonts_dir, &theme_name);
        theme::apply_window_opacity(ctx, self.config.settings.window_opacity);

        if let Some(tray) = &self.tray {
            tray.refresh_labels(self.hidden);
        }
        ctx.request_repaint();
    }

    fn render_plugin_settings(&mut self, ui: &mut egui::Ui) {
        let with_settings: Vec<(String, String)> = self
            .plugin_mgr
            .plugins_by_name()
            .filter(|p| p.enabled && p.has_settings())
            .map(|p| (p.slug.clone(), p.display_name().to_string()))
            .collect();

        if with_settings.is_empty() {
            ui.add_space(50.0);
            ui.vertical(|ui| {
                ui.label(t("plugin-settings-none"));
                ui.add_space(8.0);
                if ui.button(t("plugin-settings-go")).clicked() {
                    self.tab = Tab::Plugins;
                    self.plugins_subtab = PluginsSubTab::Installed;
                }
            });
            return;
        }

        let selected_valid = self
            .selected_settings_plugin
            .as_ref()
            .map(|s| with_settings.iter().any(|(slug, _)| slug == s))
            .unwrap_or(false);
        if !selected_valid {
            self.selected_settings_plugin = Some(with_settings[0].0.clone());
        }

        theme::secondary_navigation(ui, "plugin_settings_list").show(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("plugin_settings_names")
                .show(ui, |ui| {
                    crate::panel::followed(ui, |ui| {
                        for (slug, name) in &with_settings {
                            let selected = self.selected_settings_plugin.as_ref() == Some(slug);
                            if ui.selectable_label(selected, name).clicked() {
                                self.selected_settings_plugin = Some(slug.clone());
                            }
                        }
                    });
                });
        });

        let selected = self.selected_settings_plugin.clone().unwrap();
        let display_name = with_settings
            .iter()
            .find(|(slug, _)| *slug == selected)
            .map(|(_, name)| name.clone())
            .unwrap_or_default();

        egui::CentralPanel::default()
            .frame(crate::i18n::layout::subtab_content_frame())
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("plugin_settings_view")
                    .auto_shrink([false, false])
                    .show(ui, |ui| crate::panel::followed(ui, |ui| {
                        crate::theme::page_heading(ui, t_args(
                            "plugin-settings-display-name-configuration",
                            &[("display_name", display_name.to_string().into())],
                        ));
                        ui.add_space(8.0);
                        if let Err(e) = self.plugin_mgr.render_settings(&selected, ui) {
                            self.console.write(format!(
                                "[Console] Error rendering settings for {display_name}: {e}"
                            ));
                        }
                    }));
            });
    }

    fn about_version(&self) -> String {
        t_args(
            "about-version-app-version-a-safe-eac",
            &[
                ("version", APP_VERSION.to_owned().into()),
                ("hotkey", self.config.settings.hotkey.to_uppercase().into()),
            ],
        )
    }

    fn render_modern_about(&mut self, ui: &egui::Ui) -> bool {
        if self.maintenance.tab {
            return false;
        }
        let about = crate::modern_ui::About {
            version: self.about_version(),
            maintenance: t("maintenance-tab"),
        };
        let Some(navigation) = &mut self.modern_navigation else {
            return false;
        };
        match navigation.show_content(ui, crate::modern_ui::ContentPage::About, &about) {
            Ok(shown) => shown,
            Err(error) => {
                tracing::warn!(%error, "could not show the About web view");
                navigation.keep_content(None);
                false
            }
        }
    }

    fn run_maintenance(&mut self, ctx: &egui::Context) {
                if self.any_patch_busy()
                {
                    self.maintenance.error = Some(t("maintenance-finish-patches"));
                    return;
                }
                if hebnix_sdk::process::is_rocket_league_running() {
                    self.maintenance.error = Some(t("maintenance-close-game"));
                    return;
                }
                let decals = if self.maintenance.selected_patches().any(|group| group == crate::maintenance::PatchGroup::Custom) {
                    match self.patcher_decal.uninstall_targets() {
                        Ok(targets) => targets,
                        Err(error) => {
                            self.maintenance.error = Some(error);
                            return;
                        }
                    }
                } else {
                    Vec::new()
                };
                self.save_config();
                self.spoofer_mgr.shutdown();
                let options = self.maintenance.clone();
                let patcher = self.config.patcher.clone();
                let base = self.base_dir.clone();
                let game = std::path::PathBuf::from(&self.config.settings.rl_path);
                let tx = self.tx.clone();
                let ctx = ctx.clone();
                self.maintenance_running = true;
                std::thread::spawn(move || {
                    let mut restored = Vec::new();
                    let quit = options.removes_app_data();
                    let result = (|| -> Result<(), String> {
                        for group in options.selected_patches() {
                            crate::patcher::uninstall::restore_group(&base, &game, group, &decals, &patcher, options.patch_groups[3])?;
                            restored.push(group);
                        }
                        if options.certificate { crate::maintenance::remove_certificate()?; }
                        #[cfg(windows)]
                        if options.application || options.certificate { crate::recovery_tasks::uninstall_legacy()?; }
                        if quit { crate::maintenance::launch_uninstall(&base, &options)?; }
                        Ok(())
                    })();
                    let _ = tx.send(AppMsg::MaintenanceFinished { result, restored, quit });
                    ctx.request_repaint();
                });
    }

    fn render_about_tab(&mut self, ui: &mut egui::Ui, _modern_navigation: bool) {
        if _modern_navigation && !self.egui_shell() {
            if self.maintenance.tab {
                self.render_modern_manager(ui);
            } else {
                self.render_modern_about(ui);
            }
            return;
        }

        if self.maintenance.tab {
            let confirmed = egui::ScrollArea::vertical()
                .id_salt("about_uninstall")
                .show(ui, |ui| self.maintenance.render(ui, true, &self.base_dir))
                .inner;
            if confirmed {
                self.run_maintenance(ui.ctx());
            }
            return;
        }
        ui.add_space(40.0);
        ui.vertical_centered(|ui| {
            crate::theme::page_heading(ui, t("about-hebnix"));
            ui.add_space(10.0);
            ui.label(self.about_version());
            ui.hyperlink_to("hebnix.com", "https://hebnix.com");
            ui.add_space(12.0);
            credits_row(ui, &[
                ("Built by", None),
                ("Hebbins", Some("https://github.com/Hebbins")),
                ("·", None),
                ("nixvio64", Some("https://github.com/nixvio64")),
                ("·", None),
                ("xplodingeggo", Some("https://github.com/xplodingeggo")),
            ]);
            ui.add_space(6.0);
            ui.label(egui::RichText::new("Hebnix contributors:").weak());
            credits_row(ui, &[
                ("rlyvision", Some("https://github.com/rlyvision")),
                ("·", None),
                ("noxygalaxy", Some("https://github.com/noxygalaxy")),
                ("·", None),
                ("FoxyNoxy", Some("https://github.com/F0xyN0xy")),
                ("·", None),
                ("gtripoli", Some("https://github.com/geo242")),
                ("·", None),
                ("TOMOD4CHI", Some("https://github.com/TOMOD4CHI")),
            ]);
            ui.add_space(6.0);
            credits_row(ui, &[
                ("Cat from", None),
                ("Neko by Kenji Gotoh", Some("https://en.wikipedia.org/wiki/Neko_(software)")),
                ("and", None),
                ("oneko.js by adryd", Some("https://github.com/adryd325/oneko.js")),
            ]);
        });
    }

    fn render_statsapi_notice(&mut self, ctx: &egui::Context) {
        let Some(notice) = self.statsapi_notice else {
            return;
        };
        let blocking = notice.blocking();
        let body = match notice {
            StatsApiNotice::NotConfigured => {
                "Rocket League's StatsAPI is not configured, so Hebnix \
                 can't receive any match data.\nPacketSendRate has to be set to 20."
                    .to_string()
            }
            StatsApiNotice::TooLow(n) => format!(
                "PacketSendRate is {n}, too low for Hebnix to work properly.\nIt has to be set to 20."
            ),
            StatsApiNotice::BelowTarget(n) => format!(
                "PacketSendRate is {n}. The recommended value is 20, lower rates make plugin data \
                 update slower than intended."
            ),
            StatsApiNotice::AboveTarget(n) => format!(
                "PacketSendRate is {n}. The recommended value is 20, higher rates send more \
                 packets than Hebnix needs."
            ),
        };

        let mut apply = false;
        let mut dismiss = false;
        egui::Window::new(t("statsapi-notice-statsapi-configuration"))
            .id(egui::Id::new("StatsAPI configuration"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(body);
                if let Some(err) = &self.statsapi_apply_error {
                    ui.add_space(6.0);
                    ui.colored_label(
                        egui::Color32::from_rgb(0xe7, 0x4c, 0x3c),
                        t_args(
                            "statsapi-notice-couldn-t-write-the-file-err",
                            &[("err", err.to_string().into())],
                        ),
                    );
                    ui.label(
                        egui::RichText::new(t("statsapi-notice-edit-it-by-hand-or-restart"))
                            .size(11.0)
                            .color(egui::Color32::GRAY),
                    );
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button(t("statsapi-notice-set-20")).clicked() {
                        apply = true;
                    }
                    let dismiss_label = if blocking {
                        t("statsapi-notice-quit-hebnix")
                    } else {
                        t("statsapi-notice-proceed")
                    };
                    if ui.button(dismiss_label).clicked() {
                        dismiss = true;
                    }
                });
                if !blocking {
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new(t("statsapi-notice-turn-this-off-in-settings-system"))
                            .size(11.0)
                            .color(egui::Color32::GRAY),
                    );
                }
            });

        if apply {
            self.apply_statsapi_rate();
        } else if dismiss {
            if blocking {
                self.force_quit(ctx);
            } else {
                self.statsapi_notice = None;
            }
        }
    }

    fn render_web_port_notice(&mut self, ctx: &egui::Context) {
        let Some(notice) = self.web_port_notice else {
            return;
        };

        let body = match notice {
            WebPortNotice::NotConfigured => {
                "Rocket League's StatsAPI WebPort is not configured in DefaultStatsAPI.ini.\n\
                 It should be set to 49124."
                    .to_string()
            }
            WebPortNotice::InvalidPort(p) => {
                format!("WebPort is set to {p}. The standard port is 49124.")
            }
        };

        let mut apply = false;
        let mut dismiss = false;

        egui::Window::new(t("web-port-notice-webport-configuration"))
            .id(egui::Id::new("WebPort configuration"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(body);
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button(t("web-port-notice-set-49124")).clicked() {
                        apply = true;
                    }
                    if ui.button(t("web-port-notice-dismiss")).clicked() {
                        dismiss = true;
                    }
                });
            });

        if apply {
            self.apply_web_port_setting();
        } else if dismiss {
            self.web_port_notice = None;
        }
    }

    fn check_item_clear(&mut self) {
        match self.spoofer_mgr.finish_item_clear() {
            Ok(true) => {
                self.item_clear_error = None;
                self.console
                    .write(&format!("[Items] {}", self.spoofer_mgr.item_status().text));
            }
            Ok(false) => {
                self.item_clear_error = None;
            }
            Err(error) => {
                self.item_clear_error = Some(format!("Clear incomplete: {error}"));
            }
        }
    }

    fn render_item_clear_prompt(&mut self, ctx: &egui::Context) {
        let status = self.spoofer_mgr.item_status();
        if !status.clearing || self.item_clear_prompt_dismissed {
            return;
        }
        let mut check = false;
        let mut cancel = false;
        egui::Modal::new(egui::Id::new("clear_hebnix_items")).show(ctx, |ui| {
            ui.heading("Clear Items");
            ui.label("Removes tracked instances from the most recently saved RL account's inventory and equipped loadouts, including rotating save copies. Original saves are backed up before editing.");
            ui.label("Close Rocket League and Item Spawner to remove tracked items. Your normal inventory will not be removed.");
            ui.weak(status.text);
            if let Some(error) = &self.item_clear_error { ui.label(error); }
            if !status.can_cancel {
                ui.label("Cleanup will retry the next time you open Hebnix.");
            }
            ui.horizontal(|ui| {
                check = ui.button("Check Again").clicked();
                if status.can_cancel {
                    cancel = ui.button("Cancel").clicked();
                } else if ui.button("Dismiss").clicked() {
                    self.item_clear_prompt_dismissed = true;
                }
            });
        });
        if check {
            self.check_item_clear();
        }
        if cancel {
            match self.spoofer_mgr.cancel_item_clear() {
                Ok(()) => self.item_clear_error = None,
                Err(error) => {
                    self.item_clear_error =
                        Some(format!("Could not cancel durably: {error}. Retry Cancel."))
                }
            }
        }
    }

    fn render_colour_admin_prompt(&mut self, ctx: &egui::Context) {
        if !self.colour_admin_prompt_open {
            return;
        }
        // Linux never relaunches as root: the game files just need to be
        // writable by the user, so say that instead of offering a restart
        #[cfg(target_os = "linux")]
        {
            let mut close = false;
            egui::Window::new("Game files not writable")
                .id(egui::Id::new("colour-files-not-writable"))
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label("Your user can't write to Rocket League's TAGame.upk. Make the game folder writable by your user (for example `chown -R $USER` on it), then apply again.");
                    ui.add_space(8.0);
                    close = ui.button("OK").clicked();
                });
            if close {
                self.colour_admin_prompt_open = false;
            }
            return;
        }
        #[allow(unreachable_code)]
        let mut relaunch = false;
        let mut cancel = false;
        egui::Window::new(t("admin-prompt-administrator-required"))
            .id(egui::Id::new("admin-prompt-administrator-required"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(t(
                    "colour-admin-prompt-windows-denied-write-access-to-tagame",
                ));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui
                        .button(t("colour-admin-prompt-restart-as-administrator"))
                        .clicked()
                    {
                        relaunch = true;
                    }
                    if ui.button(t("spawner-enable-prompt-cancel")).clicked() {
                        cancel = true;
                    }
                });
            });
        if relaunch {
            self.colour_admin_prompt_open = false;
            if spoofer::spawn_elevated_relaunch() {
                self.spoofer_mgr.shutdown();
                self.workshop.suspend_multiplayer();
                std::process::exit(0);
            }
            self.console
                .write("[Colours] Hebnix could not relaunch as Administrator.");
        } else if cancel {
            self.colour_admin_prompt_open = false;
        }
    }

    fn render_plugin_delete_prompt(&mut self, ctx: &egui::Context) {
        let Some(slug) = self.plugin_delete_prompt.clone() else {
            return;
        };
        let plugin_name = self
            .plugin_mgr
            .plugins
            .iter()
            .find(|plugin| plugin.slug == slug)
            .map(|plugin| plugin.display_name().to_string())
            .unwrap_or(slug.clone());
        let mut confirm = false;
        let mut cancel = false;
        egui::Window::new(t("plugin-delete-prompt-delete-plugin"))
            .id(egui::Id::new("plugin-delete-prompt-delete-plugin"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(t_args(
                    "plugin-delete-prompt-are-you-sure-you-want-to",
                    &[("plugin_name", plugin_name.to_string().into())],
                ));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button(t("plugin-delete-prompt-yes")).clicked() {
                        confirm = true;
                    }
                    if ui.button(t("plugin-delete-prompt-no")).clicked() {
                        cancel = true;
                    }
                });
            });
        if confirm {
            self.plugin_delete_prompt = None;
            match self.plugin_mgr.delete_plugin(&slug, &mut self.config) {
                Ok(()) => self.console.write(format!("[Plugins] Deleted {slug}.")),
                Err(error) => self.console.write(format!("[Plugins] {error}")),
            }
            self.save_config();
        } else if cancel {
            self.plugin_delete_prompt = None;
        }
    }
    fn render_patch_error_prompt(&mut self, ctx: &egui::Context) {
        let Some(error) = self.console.patch_error.clone() else {
            return;
        };
        let (mut guide, mut close) = (false, false);
        egui::Window::new("Hebnix")
            .id(egui::Id::new("patch-error-prompt"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_max_width(420.0);
                ui.label(&error.text);
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    guide = error.fixable && ui.button("How to fix / Troubleshooting guide").clicked();
                    close = ui.button(t("btn-ok")).clicked();
                });
            });
        if guide {
            home::open_troubleshooting();
        }
        if guide || close {
            self.console.patch_error = None;
        }
    }

    fn render_item_action_prompt(&mut self, ctx: &egui::Context) {
        if !self.item_action_prompt_open {
            return;
        }
        let mut quit_rocket_league = false;
        let mut close = false;

        egui::Window::new(t("item-action-prompt-rocket-league-is-open"))
            .id(egui::Id::new("item-action-prompt-rocket-league-is-open"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(t("item-action-prompt-rocket-league-must-be-closed-to"));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui
                        .button(t("item-action-prompt-quit-rocket-league"))
                        .clicked()
                    {
                        quit_rocket_league = true;
                    }
                    if ui.button(t("item-action-prompt-close-prompt")).clicked() {
                        close = true;
                    }
                });
            });

        if quit_rocket_league {
            self.item_action_prompt_open = false;
            match winutil::kill_rocket_league() {
                Ok(()) if !hebnix_sdk::process::is_rocket_league_running() => {
                    self.console
                        .write("[Patcher] Rocket League was closed. Try the action again.");
                    self.item_action_prompt_open = false;
                }
                Ok(()) => self
                    .console
                    .write("[Patcher] Rocket League is still running. Close it and try again."),
                Err(error) => self
                    .console
                    .write(format!("[Patcher] Could not close Rocket League: {error}")),
            }
        } else if close {
            self.item_action_prompt_open = false;
        }
    }

    fn render_black_infinium_prompt(&mut self, ctx: &egui::Context) {
        use crate::config::BlackInfinium;
        self.swapper.set_black_infinium(self.config.settings.black_infinium);
        if self.swapper.take_infinium_prompt() {
            self.black_infinium_prompt_open = true;
        }
        if !self.black_infinium_prompt_open {
            return;
        }
        let mut choice = None;
        egui::Window::new(t("infinium-prompt-title"))
            .id(egui::Id::new("black-infinium-choice"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(t("infinium-prompt-body"));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button(t("infinium-prompt-bakkes")).clicked() {
                        choice = Some(BlackInfinium::Bakkes);
                    }
                    if ui.button(t("infinium-prompt-vanilla")).clicked() {
                        choice = Some(BlackInfinium::Vanilla);
                    }
                });
            });
        if let Some(choice) = choice {
            self.config.settings.black_infinium = choice;
            self.swapper.set_black_infinium(choice);
            let _ = self.config.save(&self.base_dir);
            self.black_infinium_prompt_open = false;
            self.console.write(t("infinium-prompt-saved"));
        }
    }

    fn render_spoofer_certificate_prompt(&mut self, ctx: &egui::Context) {
        if !self.spoofer_certificate_prompt_open {
            return;
        }

        let mut install = false;
        let mut close = false;
        egui::Window::new(t("spoofer-certificate-required-title"))
            .id(egui::Id::new("spoofer-certificate-required"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label("The HTTP proxy certificate needs to be installed again. Name and Friends have been disabled. Install it here or in Settings > System, then re-enable the features.");
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button(t("spoofer-install-certificate")).clicked() {
                        install = true;
                    }
                    if ui.button(t("tray-close")).clicked() {
                        close = true;
                    }
                });
            });

        if install {
            self.install_spoofer_certificate();
        } else if close {
            self.spoofer_certificate_prompt_open = false;
        }
    }

    /// Linux, outside Hyprland: shown once on the first start. Overlays and
    /// the show/hide hotkey were tuned on Hyprland; elsewhere the fix is
    /// usually one of the Settings > System options.
    #[cfg(target_os = "linux")]
    fn render_desktop_notice(&mut self, ctx: &egui::Context) {
        if self.config.settings.desktop_notice_shown || winutil::is_hyprland() {
            return;
        }
        let mut open_settings = false;
        let mut close = false;
        egui::Window::new("Overlays and the hotkey")
            .id(egui::Id::new("desktop-notice"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_max_width(440.0);
                let hotkey = self.config.settings.hotkey.to_uppercase();
                ui.label(format!(
                    "If the overlays don't show or update properly, or {hotkey} doesn't hide and show \
                     Hebnix, open Settings > System and try changing:"
                ));
                ui.add_space(4.0);
                ui.label("• Minimize to Tray");
                ui.label("• Overlay refresh rate");
                ui.label("• Overlay rendering (Automatic, Hardware or Software)");
                ui.add_space(4.0);
                ui.weak("Hebnix already picked the settings known to work best on your desktop.");
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Open Settings").clicked() {
                        open_settings = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button(t("tray-close")).clicked() {
                            close = true;
                        }
                    });
                });
            });
        if open_settings {
            self.tab = Tab::Settings;
            self.hebnix_settings_tab = HebnixSettingsTab::System;
        }
        if open_settings || close {
            self.config.settings.desktop_notice_shown = true;
            self.save_config();
        }
    }

    /// KDE without kdotool: overlays can't follow the game window. Shown once
    /// per run until it's installed.
    #[cfg(target_os = "linux")]
    fn render_kdotool_notice(&mut self, ctx: &egui::Context) {
        let dismissed = egui::Id::new("kdotool-notice-dismissed");
        if !hebnix_sdk::process::kdotool_missing() || ctx.data(|data| data.get_temp(dismissed).unwrap_or(false)) {
            return;
        }
        egui::Window::new("kdotool is missing")
            .id(egui::Id::new("kdotool-notice"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_max_width(440.0);
                ui.label(
                    "On KDE, Hebnix needs kdotool to find the Rocket League window. Without it, \
                     overlays assume the game fills the screen and may show in the wrong place or \
                     over other windows.",
                );
                ui.add_space(4.0);
                ui.label("Install the kdotool package, then restart Hebnix:");
                ui.monospace("Arch: paru -S kdotool");
                ui.monospace("Fedora: sudo dnf install kdotool");
                ui.monospace("Bazzite: rpm-ostree install kdotool, then reboot");
                ui.add_space(8.0);
                if ui.button(t("tray-close")).clicked() {
                    ctx.data_mut(|data| data.insert_temp(dismissed, true));
                }
            });
    }

    fn start_app_update(&mut self, info: crate::update::UpdateInfo, ctx: &egui::Context) {
        self.update_downloading = true;
        self.update_error = None;
        let setup_url = info.setup_url;
        let progress = self.update_progress.clone();
        *progress.lock().unwrap() = Default::default();
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let message = match crate::update::download_update(&setup_url, false, &progress) {
                Ok(staged) => AppMsg::AppUpdateReady { staged },
                Err(error) => AppMsg::AppUpdateFailed { error },
            };
            let _ = tx.send(message);
            ctx.request_repaint();
        });
    }

    fn render_update_modal(&mut self, ctx: &egui::Context) {
        let Some(info) = self.update_info.clone() else {
            return;
        };
        // Konami code skips the update lock, like skip_update_lock in portable.txt.
        if crate::update::konami(ctx, "skip_update_lock_konami") {
            self.update_info = None;
            return;
        }

        egui::Window::new(t("update-required-title"))
            .id(egui::Id::new("update_required_window"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.heading(t_args(
                    "update-required-heading",
                    &[("version", info.version.as_str().into())],
                ));
                ui.label(t("update-locked-note"));
                ui.add_space(8.0);

                if let Some(err) = &self.update_error {
                    ui.colored_label(egui::Color32::from_rgb(0xe7, 0x4c, 0x3c), err);
                    ui.add_space(8.0);
                }

                if self.update_downloading {
                    ui.add_enabled(false, egui::Button::new(t("update-downloading")));
                    crate::update::render_progress(ui, &self.update_progress);
                } else if ui
                    .add(
                        egui::Button::new(t("update-button"))
                            .fill(egui::Color32::from_rgb(0x2e, 0xcc, 0x71)),
                    )
                    .clicked()
                {
                    self.start_app_update(info, ctx);
                }
            });
    }

    #[cfg(target_os = "linux")]
    fn render_appimage_banner(&mut self, ctx: &egui::Context) {
        let Some(banner) = self.appimage_update.as_mut() else {
            return;
        };
        let mut dismiss = false;
        let mut start = false;
        egui::Window::new(t("appimage-update-title"))
            .id(egui::Id::new("appimage_update_window"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::RIGHT_BOTTOM, [-12.0, -12.0])
            .show(ctx, |ui| {
                if banner.done {
                    ui.label(t("appimage-update-done"));
                    dismiss = ui.button(t("tray-close")).clicked();
                    return;
                }
                ui.label(t_args(
                    "appimage-update-text",
                    &[("version", banner.version.as_str().into())],
                ));
                if let Some(err) = &banner.error {
                    ui.colored_label(egui::Color32::from_rgb(0xe7, 0x4c, 0x3c), err);
                }
                if banner.downloading {
                    ui.add_enabled(false, egui::Button::new(t("update-downloading")));
                    crate::update::render_progress(ui, &self.update_progress);
                } else {
                    ui.horizontal(|ui| {
                        start = ui
                            .add(
                                egui::Button::new(t("update-button"))
                                    .fill(egui::Color32::from_rgb(0x2e, 0xcc, 0x71)),
                            )
                            .clicked();
                        dismiss = ui.button(t("appimage-update-later")).clicked();
                    });
                }
            });
        if start {
            banner.downloading = true;
            banner.error = None;
            let version = banner.version.clone();
            let progress = self.update_progress.clone();
            *progress.lock().unwrap() = Default::default();
            let tx = self.tx.clone();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let result = crate::update::download_appimage(&version, &progress);
                let _ = tx.send(AppMsg::AppImageUpdateDone { result });
                ctx.request_repaint();
            });
        }
        if dismiss {
            self.appimage_update = None;
        }
    }

    fn render_changelog_popup(&mut self, ctx: &egui::Context) {
        let Some(entry) = self.changelog_popup.clone() else {
            return;
        };
        let mut open = true;
        egui::Window::new(t("changelog-title"))
            .id(egui::Id::new("changelog_window"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(520.0)
            .max_height(ctx.content_rect().height() * 0.85)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| crate::update::render_changelog(ui, &entry));
        if !open {
            self.changelog_popup = None;
            let _ = std::fs::remove_file(self.base_dir.join(".first"));
        }
    }

    fn render_notification_popup(&mut self, ctx: &egui::Context) {
        let Some(notification) = self.notification_popup.as_ref() else {
            return;
        };
        if crate::notifications::render_popup(ctx, notification) {
            self.config.notification_id = self.config.notification_id.max(notification.id);
            self.save_config();
            self.notification_popup = None;
        }
    }

    fn render_launch_path_notice(&mut self, ctx: &egui::Context) {
        if !self.launch_path_notice {
            return;
        }
        let mut close = false;
        egui::Window::new(t("launch-path-notice-rocket-league"))
            .id(egui::Id::new("launch-path-notice-rocket-league"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(t("launch-notice-body"));
                if ui.button(t("btn-ok")).clicked() {
                    close = true;
                }
            });
        if close {
            self.launch_path_notice = false;
        }
    }

    fn render_rl_launch_setup(&mut self, ctx: &egui::Context) {
        if !self.rl_launch_setup_open {
            return;
        }
        // Windows' Files & Folders page draws this inline; Linux keeps the egui page and this window
        #[cfg(windows)]
        if self.modern_navigation.is_some() && self.tab == Tab::Settings && self.hebnix_settings_tab == HebnixSettingsTab::Directories {
            return;
        }
        use crate::config::RlLaunchMode;

        let mut open = true;
        egui::Window::new(t("rl-launch-setup-rocket-league-launch-setup"))
            .id(egui::Id::new("rl-launch-setup-rocket-league-launch-setup"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_max_width(420.0);
                ui.label(t("rl-launch-setup-how-do-you-actually-launch-rocket"));
                ui.add_space(8.0);

                ui.radio_value(
                    &mut self.rl_launch_draft.mode,
                    RlLaunchMode::Unconfigured,
                    t("rl-launch-setup-auto-detect-steam-or-epic-games"),
                );
                ui.radio_value(
                    &mut self.rl_launch_draft.mode,
                    RlLaunchMode::SteamNative,
                    t("settings-rl-mode-steam-native"),
                );
                ui.radio_value(
                    &mut self.rl_launch_draft.mode,
                    RlLaunchMode::EpicDirect,
                    t("settings-rl-mode-epic-direct"),
                );
                ui.radio_value(
                    &mut self.rl_launch_draft.mode,
                    RlLaunchMode::SteamShortcut,
                    t("settings-rl-mode-steam-shortcut"),
                );
                ui.add_space(8.0);

                match self.rl_launch_draft.mode {
                    RlLaunchMode::Unconfigured | RlLaunchMode::EpicDirect => {}
                    RlLaunchMode::SteamNative => {
                        ui.label(t("rl-launch-setup-steam-app-id-252950-is-rocket"));
                        ui.text_edit_singleline(&mut self.rl_launch_draft.steam_id);
                    }
                    RlLaunchMode::SteamShortcut => {
                        if ui.button(t("rl-launch-setup-scan-steam-shortcuts")).clicked() {
                            let mut found = crate::rl_launch::find_steam_shortcuts();
                            // likely Rocket League launchers first, then by name
                            found.sort_by_cached_key(|candidate| {
                                (
                                    !likely_rocket_league_shortcut(candidate),
                                    candidate.app_name.to_lowercase(),
                                )
                            });
                            self.rl_launch_shortcut_candidates = found;
                        }
                        if self.rl_launch_shortcut_candidates.is_empty() {
                            ui.small(t("rl-launch-setup-no-candidates-found-yet-click-scan"));
                        } else {
                            ui.add(
                                egui::TextEdit::singleline(&mut self.rl_launch_shortcut_search)
                                    .hint_text(t("rl-launch-setup-search-shortcuts")),
                            );
                            let query = self.rl_launch_shortcut_search.trim().to_lowercase();
                            egui::ScrollArea::vertical()
                                .id_salt("rl-launch-shortcut-list")
                                .max_height(6.0 * ui.spacing().interact_size.y * 1.4)
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                                    for candidate in &self.rl_launch_shortcut_candidates {
                                        if !query.is_empty()
                                            && !candidate.app_name.to_lowercase().contains(&query)
                                            && !candidate.exe.to_lowercase().contains(&query)
                                        {
                                            continue;
                                        }
                                        if ui
                                            .button(format!("{}  ({})", candidate.app_name, candidate.exe))
                                            .clicked()
                                        {
                                            self.rl_launch_draft.steam_id =
                                                candidate.rungameid.to_string();
                                            self.rl_launch_draft.shortcut_exe =
                                                candidate.exe.trim().trim_matches('"').to_string();
                                        }
                                    }
                                });
                        }
                        ui.add_space(4.0);
                        ui.label(t("rl-launch-setup-steam-shortcut-id"));
                        ui.text_edit_singleline(&mut self.rl_launch_draft.steam_id);
                    }
                }

                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui.button(t("rl-launch-setup-save")).clicked() {
                        self.config.rl_launch = self.rl_launch_draft.clone();
                        self.save_config();
                        self.console
                            .write("[Core] Rocket League launch setup saved.");
                        self.rl_launch_setup_open = false;
                    }
                    if ui.button(t("spawner-enable-prompt-cancel")).clicked() {
                        self.rl_launch_setup_open = false;
                    }
                });
            });
        if !open {
            self.rl_launch_setup_open = false;
        }
    }

    fn render_install_modal(&mut self, ctx: &egui::Context) {
        if !self.install_modal.open {
            return;
        }
        let mut open = true;
        let mut close_requested = false;

        let title = if self.install_modal.themes { "Install Theme".to_owned() } else { t("plugins-install-plugin") };
        let window = if self.install_modal.hebnix_stage {
            // themes can make the window fill see-through, which leaves the page behind readable through it
            let [r, g, b, _] = ctx.global_style().visuals.panel_fill.to_srgba_unmultiplied();
            let screen = ctx.viewport_rect().size();
            egui::Window::new(title)
                .id(egui::Id::new("install_plugin_catalog"))
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .frame(egui::Frame::window(&ctx.global_style()).fill(egui::Color32::from_rgb(r, g, b)))
                // two full rows of tiles plus the header and pager
                .fixed_size([(screen.x - 80.0).clamp(560.0, 1100.0), (screen.y - 120.0).clamp(400.0, 700.0)])
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        } else {
            egui::Window::new(t("plugins-install-plugin"))
                .id(egui::Id::new("install_plugin_prompt"))
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        };

        window.show(ctx, |ui| {
            if !self.install_modal.hebnix_stage {
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui
                        .add_sized(
                            [160.0, 120.0],
                            egui::Button::new(t("install-modal-install-from-hebnix")),
                        )
                        .clicked()
                    {
                        self.install_modal.hebnix_stage = true;
                        self.fetch_hebnix_plugin();
                    }
                    if ui
                        .add_sized(
                            [160.0, 120.0],
                            egui::Button::new(t("install-modal-install-from-zip")),
                        )
                        .clicked() || crate::file_pick::ready("app:7790")
                    {
                        let dialog = rfd::FileDialog::new()
                            .add_filter(t("install-modal-plugin-archives"), &["zip"]);
                        if let Some(file) = crate::file_pick::file("app:7790", dialog) {
                            match install_zip(&file, &self.plugin_dir) {
                                Ok(()) => {
                                    self.console.write(format!(
                                        "[Console] Extracted contents of {} into /plugins/",
                                        file.file_name()
                                            .map(|f| f.to_string_lossy().to_string())
                                            .unwrap_or_default()
                                    ));
                                    self.plugin_mgr.reload_all(&mut self.config);
                                    self.save_config();
                                    close_requested = true;
                                }
                                Err(e) => {
                                    self.console.write(format!(
                                        "[Console] Failed to install plugin from zip: {e}"
                                    ));
                                }
                            }
                        }
                    }
                });
                ui.add_space(10.0);
            } else {
                self.render_hebnix_install(ui, &mut close_requested);
            }
        });

        if !open || close_requested {
            let installed_themes = std::mem::take(&mut self.install_modal.installed_themes);
            self.install_modal = InstallModal { installed_themes, ..Default::default() };
        }
    }

    fn render_hebnix_install(&mut self, ui: &mut egui::Ui, _close_requested: &mut bool) {
        let ctx = ui.ctx().clone();

        ui.horizontal(|ui| {
            if ui.button(t("btn-refresh")).clicked() {
                self.fetch_hebnix_plugin();
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let search_resp = ui.add(
                    egui::TextEdit::singleline(&mut self.install_modal.search_query)
                        .hint_text(if self.install_modal.themes { "Search themes...".to_owned() } else { t("hebnix-install-search-plugins") })
                        .desired_width(200.0),
                );
                if search_resp.changed() {
                    self.install_modal.current_page = 0;
                }
            });
        });
        ui.add_space(8.0);

        if self.install_modal.fetching {
            ui.vertical_centered(|ui| {
                ui.add_space(20.0);
                ui.spinner();
                ui.add_space(8.0);
                ui.label(if self.install_modal.themes { "Fetching themes...".to_owned() } else { t("hebnix-install-fetching-plugins") });
            });
            return;
        }

        if let Some(err) = &self.install_modal.error {
            ui.colored_label(egui::Color32::from_rgb(0xe7, 0x4c, 0x3c), err.clone());
            return;
        }

        // Keep two complete rows per page as the available width changes.
        let columns = ((ui.available_width() + 12.0) / 260.0).floor().max(1.0) as usize;
        let items_per_page = columns * 2;
        let (total_items, total_pages, current_page_items) = {
            let query = self.install_modal.search_query.to_lowercase();
            let filtered: Vec<&Value> = self
                .install_modal
                .catalog
                .iter()
                .filter(|p| {
                    if query.is_empty() {
                        return true;
                    }
                    let name = p
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_lowercase();
                    let author = p
                        .get("author")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_lowercase();
                    let desc = p
                        .get("short_description")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_lowercase();
                    name.contains(&query) || author.contains(&query) || desc.contains(&query)
                })
                .collect();

            let total_items = filtered.len();
            let total_pages = (total_items + items_per_page - 1) / items_per_page;

            if self.install_modal.current_page >= total_pages && total_pages > 0 {
                self.install_modal.current_page = total_pages - 1;
            }

            let start_idx = self.install_modal.current_page * items_per_page;
            let page: Vec<Value> = filtered
                .into_iter()
                .skip(start_idx)
                .take(items_per_page)
                .cloned()
                .collect();
            (total_items, total_pages, page)
        };

        for p in &current_page_items {
            let banner = p
                .get("banner_path")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            self.ensure_plugin_image(&banner, &ctx);
        }

        let mut action = None;
        enum ModalAction {
            Enable(String),
            Disable(String),
            Download(String),
            InstallTheme(String),
            ApplyTheme(String),
        }
        let themes = self.install_modal.themes;
        let current_theme = self.config.settings.theme.clone();

        // the panel draws text and buttons larger, so the fixed-height tile has to grow with them
        let text_scale = if self.panel.active { 1.25 } else { 1.0 };
        let tile_height = 292.0 * text_scale + (ui.spacing().interact_size.y - 26.0).max(0.0);
        egui::ScrollArea::vertical()
            .id_salt("plugin_catalog_scroll")
            .max_height((ui.available_height() - 35.0).max(0.0))
            .show(ui, |ui| crate::panel::followed(ui, |ui| {
                if total_items == 0 {
                    ui.add_space(20.0);
                    ui.centered_and_justified(|ui| {
                        ui.label(
                            egui::RichText::new(if self.install_modal.themes { "No themes found".to_owned() } else { t("hebnix-install-no-plugins-found") })
                                .italics()
                                .color(egui::Color32::GRAY),
                        );
                    });
                }

                for row in current_page_items.chunks(columns) {
                    ui.columns(columns, |tiles| {
                        for (column, plugin_data) in row.iter().enumerate() {
                            let ui = &mut tiles[column];
                    let id = plugin_data
                        .get("plugin_id")
                        .or_else(|| plugin_data.get("id"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    let name = plugin_data
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("Unknown");
                    let author = plugin_data
                        .get("author")
                        .and_then(|v| v.as_str())
                        .unwrap_or("Unknown");
                    let desc = plugin_data
                        .get("short_description")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    let hover = plugin_data
                        .get("long_description")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                        .unwrap_or(desc);
                    let mut short_desc = desc.trim_start().replace('\n', " ").replace('\r', "");
                    if short_desc.chars().count() > 120 {
                        short_desc = short_desc.chars().take(117).collect();
                        short_desc.push_str("...");
                    }
                    let version = plugin_data
                        .get("version_number")
                        .and_then(|v| v.as_str());
                    // themes often have no version, so they show the name alone
                    let title = match version {
                        Some(version) => format!("{name} v{version}"),
                        None if themes => name.to_owned(),
                        None => format!("{name} v?"),
                    };
                    let banner = plugin_data
                        .get("banner_path")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");


                            let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), tile_height), egui::Sense::hover());
                            let mut tile = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink(9.0)).layout(egui::Layout::top_down(egui::Align::Center)));
                            tile.set_clip_rect(rect.intersect(ui.clip_rect()));
                            let ui = &mut tile;
                            let width = ui.available_width();
                            // a fixed box for every banner: an image sized to its own aspect ratio
                            // would shrink the box and push the text and button around
                            let (image_rect, _) = ui.allocate_exact_size(egui::vec2(width, 112.0), egui::Sense::hover());
                            let mut image_ui = ui.new_child(egui::UiBuilder::new().max_rect(image_rect).layout(egui::Layout::centered_and_justified(egui::Direction::TopDown)));
                            match self.install_modal.images.get(banner) {
                                Some(ImageState::Ready(bytes)) => { image_ui.add(egui::Image::from_bytes(format!("bytes://plugin/{banner}"), bytes.clone()).max_size(image_rect.size())); }
                                Some(ImageState::Loading) => { image_ui.spinner(); }
                                _ => {}
                            }
                            ui.add(egui::Label::new(egui::RichText::new(title).strong()).truncate()).on_hover_text(name);
                            ui.add(egui::Label::new(egui::RichText::new(author).weak()).truncate());
                            let (description_rect, _) = ui.allocate_exact_size(egui::vec2(width, 66.0 * text_scale), egui::Sense::hover());
                            let mut description = ui.new_child(egui::UiBuilder::new().max_rect(description_rect).layout(egui::Layout::top_down(egui::Align::Center)));
                            description.set_clip_rect(description_rect.intersect(ui.clip_rect()));
                            description.add(egui::Label::new(short_desc).wrap().halign(egui::Align::Center)).on_hover_text(hover);
                            ui.add_space((ui.available_height() - ui.spacing().interact_size.y).max(0.0));
                            ui.horizontal(|ui| {
                                        let existing =
                                            self.plugin_mgr.plugins.iter().find(|p| {
                                                p.manifest.plugin_id.as_deref() == Some(id)
                                            });
                                        ui.add_space(((ui.available_width() - 208.0) * 0.5).max(0.0));
                                        if themes {
                                            // installed this session, or already in the themes folder under the catalog name
                                            let installed = self.install_modal.installed_themes.get(id).and_then(|names| names.first()).cloned()
                                                .or_else(|| self.theme_options.iter().find(|option| option.eq_ignore_ascii_case(name)).cloned());
                                            if self.install_modal.downloading_id.as_deref() == Some(id) {
                                                ui.add_enabled(false, egui::Button::new(t("hebnix-install-installing")));
                                            } else if let Some(name) = installed {
                                                let applied = name == current_theme;
                                                if ui.add_enabled(!applied, egui::Button::new(if applied { "Applied" } else { "Apply" }).min_size(egui::vec2(208.0, 26.0))).clicked() {
                                                    action = Some(ModalAction::ApplyTheme(name));
                                                }
                                            } else if ui.add_sized([208.0, 26.0], egui::Button::new(t("hebnix-install-install"))).clicked() {
                                                action = Some(ModalAction::InstallTheme(id.to_string()));
                                            }
                                        } else if let Some(existing) = existing {
                                            let slug = existing.slug.clone();
                                            let enabled = existing.enabled;
                                            let settings = existing.has_settings();
                                            if ui.add_sized([100.0, 26.0], egui::Button::new(t(if enabled { "plugins-unload" } else { "plugins-load" }))).clicked() {
                                                action = Some(if enabled { ModalAction::Disable(slug.clone()) } else { ModalAction::Enable(slug.clone()) });
                                            }
                                            if ui.add_enabled_ui(settings && enabled, |ui| ui.add_sized([100.0, 26.0], egui::Button::new(t("tab-settings")))).inner.clicked() {
                                                self.selected_settings_plugin = Some(slug);
                                                self.plugins_subtab = PluginsSubTab::Settings;
                                                self.tab = Tab::Plugins;
                                            }
                                        } else if self.install_modal.downloading_id.as_deref()
                                            == Some(id)
                                        {
                                            ui.add_enabled(
                                                false,
                                                egui::Button::new(t("hebnix-install-installing")),
                                            );
                                        } else if ui.add_sized([208.0, 26.0], egui::Button::new(t("hebnix-install-install"))).clicked() {
                                            action = Some(ModalAction::Download(id.to_string()));
                                        }
                            });
                        }
                    });
                    ui.add_space(12.0);
                }
            }));
        let display_page = if total_pages == 0 {
            0
        } else {
            self.install_modal.current_page + 1
        };
        let page_label = t_args(
            "hebnix-install-page-display-page-of-total-pages",
            &[
                ("display_page", display_page.to_string().into()),
                ("total_pages", total_pages.to_string().into()),
            ],
        );
        let prev_label = t("hebnix-install-prev");
        let next_label = t("hebnix-install-next");
        let font = egui::TextStyle::Button.resolve(ui.style());
        let controls_width: f32 = [&prev_label, &page_label, &next_label]
            .iter()
            .map(|label| ui.painter().layout_no_wrap(
                (*label).clone(), font.clone(), ui.visuals().text_color(),
            ).size().x)
            .sum::<f32>()
            + 4.0 * ui.spacing().button_padding.x
            + 2.0 * ui.spacing().item_spacing.x;
        let footer_height = ui.spacing().interact_size.y;
        ui.add_space((ui.available_height() - footer_height).max(0.0));
        ui.horizontal(|ui| {
            ui.add_space(((ui.available_width() - controls_width) / 2.0).max(0.0));
            ui.allocate_ui_with_layout(
                egui::vec2(controls_width, footer_height),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    if ui
                        .add_enabled(
                            self.install_modal.current_page + 1 < total_pages,
                            egui::Button::new(next_label),
                        )
                        .clicked()
                    {
                        self.install_modal.current_page += 1;
                    }

                    ui.label(page_label);

                    if ui
                        .add_enabled(
                            self.install_modal.current_page > 0,
                            egui::Button::new(prev_label),
                        )
                        .clicked()
                    {
                        self.install_modal.current_page -= 1;
                    }
                },
            );
        });

        match action {
            Some(ModalAction::Enable(slug)) => {
                if self.plugin_mgr.set_enabled(&slug, true, &mut self.config) {
                    self.console.write(format!("[Console] Enabled {slug}."));
                }
                self.save_config();
            }
            Some(ModalAction::Disable(slug)) => {
                self.plugin_mgr.set_enabled(&slug, false, &mut self.config);
                self.console.write(format!("[Console] Disabled {slug}."));
                self.save_config();
            }
            Some(ModalAction::Download(id)) => {
                self.download_hebnix_plugin(&id);
            }
            Some(ModalAction::InstallTheme(id)) => {
                self.install_modal.downloading_id = Some(id.clone());
                self.download_theme(&id);
            }
            Some(ModalAction::ApplyTheme(name)) => {
                self.change_theme(&ctx, &name);
            }
            None => {}
        }
    }

    fn ensure_plugin_image(&mut self, banner_path: &str, ctx: &egui::Context) {
        if banner_path.is_empty() || self.install_modal.images.contains_key(banner_path) {
            return;
        }
        self.install_modal
            .images
            .insert(banner_path.to_string(), ImageState::Loading);

        let cache_dir = self
            .base_dir
            .join("plugins")
            .join("cache")
            .join("plugin_store");
        crate::ui::workshop::spawn_image_fetch(
            banner_path.to_string(),
            cache_dir,
            self.tx.clone(),
            ctx.clone(),
            |key, bytes| AppMsg::PluginImage { key, bytes },
        );
    }

    fn fetch_hebnix_plugin(&mut self) {
        self.install_modal.fetching = true;
        self.install_modal.error = None;
        self.install_modal.catalog.clear();

        let tx = self.tx.clone();
        let url = if self.install_modal.themes { "https://api.hebnix.com/themes" } else { "https://api.hebnix.com/plugins" };
        std::thread::spawn(move || {
            let result: Result<Value, String> = (|| {
                let agent = ureq::AgentBuilder::new().try_proxy_from_env(false).build();
                let resp = agent
                    .get(url)
                    .timeout(Duration::from_secs(10))
                    .call()
                    .map_err(|e| e.to_string())?;
                resp.into_json().map_err(|e| e.to_string())
            })();
            let _ = tx.send(AppMsg::PluginFetch { result });
        });
    }

    fn download_theme(&self, theme_id: &str) {
        let theme_id = theme_id.to_string();
        let themes_dir = self.themes_dir.clone();
        let fonts_dir = self.fonts_dir.clone();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            // a reinstall overwrites files instead of adding them, so look at what changed
            let started = std::time::SystemTime::now() - Duration::from_secs(2);
            let result = crate::deep_link::install_theme(&theme_id, &themes_dir, &fonts_dir).map(|(name, author)| {
                let mut written: Vec<String> = std::fs::read_dir(&themes_dir)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|entry| entry.path())
                    .filter(|path| path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("toml")))
                    .filter(|path| path.metadata().and_then(|meta| meta.modified()).is_ok_and(|time| time >= started))
                    .filter_map(|path| path.file_stem().and_then(|stem| stem.to_str()).map(str::to_owned))
                    .collect();
                written.sort();
                (name, author, written)
            });
            let _ = tx.send(AppMsg::ThemeInstallDone { id: theme_id, result });
        });
    }

    /// The plugin installer's catalog view, listing themes from api.hebnix.com.
    pub(super) fn open_theme_store(&mut self) {
        let installed_themes = std::mem::take(&mut self.install_modal.installed_themes);
        self.install_modal = InstallModal { open: true, hebnix_stage: true, themes: true, installed_themes, ..Default::default() };
        self.fetch_hebnix_plugin();
    }
    fn download_hebnix_plugin(&mut self, plugin_id: &str) {
        self.install_modal.downloading_id = Some(plugin_id.to_string());
        let plugin_id = plugin_id.to_string();
        let plugin_dir = self.plugin_dir.clone();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result: Result<(String, String), String> = (|| {
                let (name, author) = crate::deep_link::plugin_identity(&plugin_id)?;
                let url = format!("https://api.hebnix.com/download/plugin/{plugin_id}");
                let resp = get_retry(&url, Duration::from_secs(20))?;
                let mut bytes = Vec::new();
                std::io::Read::read_to_end(&mut resp.into_reader(), &mut bytes)
                    .map_err(|e| e.to_string())?;
                let temp_zip = plugin_dir.join(format!("temp_plugin_{plugin_id}.zip"));
                std::fs::write(&temp_zip, &bytes).map_err(|e| e.to_string())?;
                let extract = install_zip(&temp_zip, &plugin_dir);
                let _ = std::fs::remove_file(&temp_zip);
                extract?;
                Ok((
                    plugin_id.clone(),
                    format!("{name} by {author} was installed."),
                ))
            })();
            let _ = tx.send(AppMsg::PluginDownloadDone { result });
        });
    }

    /// once, and only when a plugin wants it
    fn ensure_webview(&mut self, wanted: bool) {
        if self.webview.is_some() || !wanted {
            return;
        }
        if !crate::webview::runtime::is_available() {
            if !self.overlay_unavailable_said {
                self.overlay_unavailable_said = true;
                self.console.write(
                    "[Core] Overlays need the WebView2 runtime, which is missing. Restart Hebnix to install it.",
                );
            }
            return;
        }
        let Some((_, visual)) = self.overlay.webview_target() else {
            if !self.overlay_unavailable_said {
                self.overlay_unavailable_said = true;
                self.console
                    .write("[Core] No overlay window on this machine, plugin overlays are off.");
            }
            return;
        };
        self.webview = Some(crate::webview::host::WebviewHost::new(visual));
        self.overlay.commit();
    }

    /// Exclusive fullscreen hides the overlay window, so the game draws the plugin
    /// overlay itself through Chat functions' `HebnixDraw`.
    fn send_game_drawn_overlay(&mut self) {
        use crate::overlay::native;
        if !self.ws_stats.connected() || !self.plugin_mgr.shared.borrow().local_chat_enabled {
            // a game or Chat functions that comes back starts with no list
            native::game_list_forget();
            return;
        }
        native::set_game_interval(self.config.settings.game_drawn_interval_ms);
        let Some(list) = native::game_list_due(self.last_rl_open && self.game_drawn()) else { return };
        match crate::patcher::chat_test::send_bridge(&self.ws_stats, crate::patcher::chat_test::DRAW_NAME, serde_json::json!({ "List": list })) {
            Ok(()) => native::game_list_sent(list),
            Err(e) => tracing::debug!("game drawn overlay: {e}"),
        }
    }

    /// Whether the game draws the plugin overlay instead of the overlay window: exclusive
    /// by default, off once the game is detected as Borderless or with Fullscreen Override,
    /// or always when that's prioritized.
    fn game_drawn(&self) -> bool {
        // Lite has no Chat functions patch for the game to draw through
        !crate::edition::is_lite()
            && (self.config.settings.game_drawn_always
                || !self.config.settings.fullscreen_override && self.window_mode != Some(WindowMode::Borderless))
    }

    fn render_game_overlay(&mut self) {
        // first, and whether or not the game is open or focused: viewers only see OBS
        #[cfg(windows)]
        self.sync_obs_requests();
        #[cfg(windows)]
        let mut shared = self.render_obs_overlay();
        if !self.last_rl_open {
            self.toasts.update(false);
            crate::overlay::set_webview_clickable(false);
            self.overlay.hide();
            #[cfg(windows)]
            self.native_overlay.release();
            #[cfg(not(windows))]
            self.native_overlay.hide();
            self.overlay_rect = None;
            if let Some(webview) = &mut self.webview {
                if let Some((hwnd, _)) = self.overlay.webview_target() {
                    webview.tick(hwnd, (1, 1), false);
                }
            }
            return;
        }

        // outside Borderless the game draws the overlay, so the frame is only
        // recorded for the game and HTML pages aren't run
        let game_drawn = self.game_drawn();
        let layers = self.plugin_mgr.overlay_layers(&self.config.overlay_order);
        let html_layers = layers
            .iter()
            .filter(|(slug, page, _, _)| page.is_some() && !game_drawn && self.overlay_target(slug).in_game())
            .cloned()
            .collect::<Vec<_>>();
        // hebnix.draw.move: what the user dragged since last frame, then what the
        // overlay page needs to show. Exclusive fullscreen has no page to drag in.
        for (slug, layout, done) in crate::webview::host::take_layout_events() {
            self.plugin_mgr.set_layout(&slug, layout, done);
        }
        let layout_items = if game_drawn {
            Vec::new()
        } else {
            self.plugin_mgr.layout_items()
        };
        let moving = layout_items.iter().any(|item| {
            item["move"].as_bool().unwrap_or(false) || item["resize"].as_bool().unwrap_or(false)
        });
        self.ensure_webview(!html_layers.is_empty() || moving);
        if let Some(webview) = &mut self.webview {
            webview.sync_pages(&html_layers);
            webview.set_layout(&layout_items);
        }
        let webview_accepts_input = self
            .webview
            .as_ref()
            .is_some_and(|webview| webview.wants_input());

        let draws = self.plugin_mgr.overlay_plugins();
        let slugs = layers
            .iter()
            .map(|(slug, _, _, _)| slug.clone())
            .filter(|slug| draws.contains(slug) && self.overlay_target(slug).in_game())
            .collect::<Vec<_>>();
        let webview_wants = !game_drawn
            && self
                .webview
                .as_ref()
                .is_some_and(|webview| webview.wants_overlay());
        crate::overlay::set_allow_draw_on_hebnix_focus(
            self.config.settings.allow_draw_on_hebnix_focus,
        );
        let focused = crate::overlay::has_render_focus();
        crate::overlay::set_webview_clickable(focused && webview_accepts_input);
        let has_toast = self
            .toasts
            .update(hebnix_sdk::process::is_rocket_league_focused());
        let training = self.config.settings.replay_training_overlay && self.replay_training.on_screen();
        let dolly = self.dolly_cam.on_screen();
        if (slugs.is_empty() && !webview_wants && !has_toast && !training && !dolly) || !focused {
            self.overlay.hide();
            self.native_overlay.hide();
            self.overlay_rect = None;
            if let Some(webview) = &mut self.webview {
                if let Some((hwnd, _)) = self.overlay.webview_target() {
                    webview.tick(hwnd, (1, 1), false);
                }
            }
            self.report_webview_error();
            return;
        }

        let now = std::time::Instant::now();
        let refresh_due = self
            .overlay_rect_checked
            .map(|checked| now.duration_since(checked).as_millis() > 250)
            .unwrap_or(true);
        if refresh_due {
            self.overlay_rect_checked = Some(now);
            self.overlay_rect = hebnix_sdk::process::get_rocket_league_window_rect();
        }
        let Some(rect) = self.overlay_rect else {
            self.overlay.hide();
            self.native_overlay.hide();
            return;
        };

        let (left, top, right, bottom) = rect;
        let size = ((right - left).max(1) as u32, (bottom - top).max(1) as u32);
        if webview_wants {
            if let Some(webview) = &mut self.webview {
                if let Some((hwnd, _)) = self.overlay.webview_target() {
                    // Linux: the pages live in a full-monitor layer-shell
                    // surface above every normal window, so they are only
                    // shown while the game itself is focused (as in 2.2.6);
                    // otherwise they sit on top of Hebnix and the desktop.
                    webview.tick(hwnd, size, cfg!(not(target_os = "linux")) || focused);
                }
            }
            self.report_webview_error();
            if self
                .webview
                .as_ref()
                .is_some_and(|webview| webview.is_ready())
            {
                self.overlay.place(rect);
            } else {
                self.overlay.hide();
            }
        } else {
            self.overlay.hide();
        }

        let mut errors = Vec::new();
        if slugs.is_empty() && !has_toast && !training && !dolly {
            self.native_overlay.hide();
        } else {
            let plugin_manager = &mut self.plugin_mgr;
            let toasts = &mut self.toasts;
            let replay_training = &self.replay_training;
            let dolly_cam = &self.dolly_cam;
            let toast_pos = self.config.settings.toast_position;
            let draw = |width, height| {
                for slug in &slugs {
                    // already run for OBS this frame
                    #[cfg(windows)]
                    if let Some(cmds) = shared.remove(slug) {
                        crate::overlay::native::replay(cmds);
                        continue;
                    }
                    if let Err(error) = plugin_manager.render_overlay_gdi(slug, width, height) {
                        errors.push(format!("[Core] Overlay error in '{slug}': {error}"));
                    }
                }
                if training {
                    replay_training.draw(width, height);
                }
                if dolly {
                    dolly_cam.draw(width, height);
                }
                toasts.draw(width, height, toast_pos, &OverlayToastPainter);
            };
            if game_drawn {
                self.native_overlay.frame_for_game(rect, draw);
            } else {
                self.native_overlay.frame(rect, draw);
            }
        }
        for error in errors {
            self.console.write(error);
        }
    }
    fn report_webview_error(&mut self) {
        let Some(message) = self.webview.as_mut().and_then(|w| w.take_error()) else {
            return;
        };
        self.console
            .write(format!("[Core] Overlay webview failed: {message}"));
    }

    fn plugin_monitor_size(&mut self) -> (f32, f32) {
        let now = std::time::Instant::now();
        let due = self
            .plugin_monitor_checked
            .map(|t| now.duration_since(t).as_millis() > 500)
            .unwrap_or(true);
        if due {
            self.plugin_monitor_checked = Some(now);
            let (w, h) = hebnix_sdk::process::rocket_league_monitor_size();
            self.plugin_monitor_size = (w as f32, h as f32);
        }
        self.plugin_monitor_size
    }

    fn render_plugin_windows(&mut self, ctx: &egui::Context) {
        let (mon_w, mon_h) = self.plugin_monitor_size();
        let ppp = ctx.pixels_per_point();

        let mut active_plugins = Vec::new();
        for plugin in &self.plugin_mgr.plugins {
            if !plugin.enabled {
                continue;
            }
            if let Some(rt) = &plugin.runtime {
                let win = rt.host.window.borrow().clone();
                active_plugins.push((plugin.slug.clone(), win));
            }
        }
        let focus_ok =
            hebnix_sdk::process::is_rocket_league_focused() || winutil::foreground_window_is_ours();

        for (slug, win) in active_plugins {
            let viewport_id = egui::ViewportId::from_hash_of(("plugin_window", &slug));
            let should_be_visible = win.shown(focus_ok);
            // Wayland ignores with_visible(false) on always-on-top viewports and leaves a
            // blank undismissable box; not showing the viewport destroys the surface.
            if cfg!(target_os = "linux") && !should_be_visible {
                continue;
            }
            let size = [
                win.width.resolve(mon_w, ppp),
                win.height.resolve(mon_h, ppp),
            ];

            let mut builder = egui::ViewportBuilder::default()
                .with_title(win.title.clone())
                .with_inner_size(size)
                .with_decorations(false)
                .with_always_on_top()
                .with_resizable(false)
                .with_transparent(!crate::window_state::safe_rendering())
                .with_mouse_passthrough(false)
                .with_visible(should_be_visible)
                .with_taskbar(false);

            if let Some((x, y)) = win.pos {
                builder = builder.with_position([x, y]);
            }

            ctx.show_viewport_immediate(viewport_id, builder, |ui, _class| {
                if !should_be_visible {
                    return;
                }

                let ctx = ui.ctx().clone();
                ctx.request_repaint();
                let fill = ui.visuals().window_fill;
                let fill = egui::Color32::from_rgba_unmultiplied(
                    fill.r(),
                    fill.g(),
                    fill.b(),
                    (win.opacity * 255.0) as u8,
                );

                let frame = egui::Frame::new()
                    .fill(fill)
                    .inner_margin(egui::Margin::same(8));

                egui::CentralPanel::default().frame(frame).show(ui, |ui| {
                    let header_height = 22.0;
                    let (rect, resp) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), header_height),
                        egui::Sense::drag(),
                    );
                    if resp.drag_started() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                    }
                    let title_rect = if win.close_button {
                        egui::Rect::from_min_max(
                            rect.min,
                            egui::pos2(rect.right() - header_height, rect.bottom()),
                        )
                    } else {
                        rect
                    };
                    ui.painter().text(
                        title_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        &win.title,
                        egui::FontId::proportional(13.0),
                        ui.visuals().strong_text_color(),
                    );
                    if win.close_button {
                        let close_rect = egui::Rect::from_min_max(
                            egui::pos2(rect.right() - header_height, rect.top()),
                            rect.max,
                        );
                        if ui
                            .put(close_rect, egui::Button::new("×").frame(false))
                            .on_hover_text(t("tray-close"))
                            .clicked()
                        {
                            self.plugin_mgr.close_window(&slug);
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    }
                    ui.separator();

                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| crate::panel::followed(ui, |ui| {
                            if let Err(e) = self.plugin_mgr.render_window(&slug, ui) {
                                ui.colored_label(
                                    egui::Color32::from_rgb(0xe7, 0x4c, 0x3c),
                                    t_args(
                                        "plugin-windows-window-error-e",
                                        &[("e", e.to_string().into())],
                                    ),
                                );
                            }
                        }));
                });

                if let Some(rect) = ctx.input(|i| i.viewport().outer_rect) {
                    let new_pos = (rect.min.x, rect.min.y);
                    let moved = match win.last_pos {
                        Some((x, y)) => (x - new_pos.0).abs() > 1.0 || (y - new_pos.1).abs() > 1.0,
                        None => true,
                    };

                    if moved {
                        self.plugin_mgr.set_window_pos(&slug, new_pos.0, new_pos.1);
                    }
                }
            });
        }
    }
}

fn install_plugin_update(
    zip_path: &std::path::Path,
    plugin_dir: &std::path::Path,
    slug: &str,
    plugin_id: &str,
) -> Result<(), String> {
    let target = plugin_dir.join(slug);
    let backup = plugin_dir.join(format!(".{slug}.updating"));
    if backup.exists() && !target.exists() {
        // an update cut off halfway left the only copy here
        std::fs::rename(&backup, &target).map_err(|error| error.to_string())?;
    }
    let _ = std::fs::remove_dir_all(&backup);
    if target.exists() {
        std::fs::rename(&target, &backup).map_err(|error| error.to_string())?;
    }
    let result = (|| {
        install_zip(zip_path, plugin_dir)?;
        let extracted = std::fs::read_dir(plugin_dir)
            .map_err(|error| error.to_string())?
            .flatten()
            .map(|entry| entry.path())
            .find(|path| {
                path.is_dir()
                    && path != &backup
                    && std::fs::read_to_string(path.join("plugin.toml"))
                        .ok()
                        .and_then(|text| {
                            toml::from_str::<crate::plugins::manifest::PluginManifest>(&text).ok()
                        })
                        .and_then(|manifest| manifest.plugin_id)
                        .as_deref()
                        == Some(plugin_id)
            })
            .ok_or_else(|| format!("Updated archive did not contain plugin ID {plugin_id}"))?;
        if extracted != target {
            std::fs::rename(&extracted, &target).map_err(|error| error.to_string())?;
        }
        keep_added_files(&backup.join("assets"), &target.join("assets")).map_err(|error| error.to_string())
    })();
    match result {
        Ok(()) => {
            let _ = std::fs::remove_dir_all(&backup);
            Ok(())
        }
        Err(error) => {
            let _ = std::fs::remove_dir_all(&target);
            if backup.exists() {
                let _ = std::fs::rename(&backup, &target);
            }
            Err(error)
        }
    }
}
/// Copy the files of `old` that `new` doesn't have, with their folders.
fn keep_added_files(old: &std::path::Path, new: &std::path::Path) -> std::io::Result<()> {
    if !old.is_dir() {
        return Ok(());
    }
    std::fs::create_dir_all(new)?;
    for entry in std::fs::read_dir(old)? {
        let entry = entry?;
        let to = new.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            keep_added_files(&entry.path(), &to)?;
        } else if !to.exists() {
            std::fs::copy(entry.path(), &to)?;
        }
    }
    Ok(())
}
fn install_zip(zip_path: &std::path::Path, plugin_dir: &std::path::Path) -> Result<(), String> {
    let file = std::fs::File::open(zip_path).map_err(|e| e.to_string())?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    archive.extract(plugin_dir).map_err(|e| e.to_string())?;
    Ok(())
}

/// Runs one part of closing Hebnix and logs how long it took.
fn exit_step<T>(name: &str, step: impl FnOnce() -> T) {
    let began = std::time::Instant::now();
    step();
    tracing::info!("exit: {name} stopped in {} ms", began.elapsed().as_millis());
}

impl Drop for HebnixApp {
    fn drop(&mut self) {
        if !crate::watchdog::has_live_handoff()
            && !crate::watchdog::handoff_live_spoofer(Arc::clone(&self.spoofer_mgr))
        {
            self.spoofer_mgr.shutdown();
        }
        self.workshop.suspend_multiplayer();
        self.discord_presence.stop();
    }
}

impl eframe::App for HebnixApp {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        // eframe calls this before Context::run_ui, outside the active UI pass.
        #[cfg(windows)]
        {
            self.apply_pending_tab_rebuild(ctx);
            self.apply_pending_interface(ctx);
        }
        if !self.panel.active {
            return;
        }
        let events = self.panel.pad.drain();
        if !self.config.settings.legacy_ui && let Some(navigation) = &self.modern_navigation {
            for event in &events {
                match event {
                    crate::panel::PadEvent::PrevPage => self.panel.pending_page -= 1,
                    crate::panel::PadEvent::NextPage => self.panel.pending_page += 1,
                    _ => {}
                }
            }
            navigation.panel_input(&events);
            return;
        }
        let (page, back, list_page) = crate::panel::feed(ctx, raw_input, &events, &mut self.panel.pending_nav);
        self.panel.pending_page += page;
        self.panel.pending_back |= back;
        self.panel.pending_list_page += list_page;
    }

    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        #[cfg(windows)]
        self.trim_working_set_when_idle(ctx);
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        self.trim_heap_when_idle();
        // Controls must precede network, patch recovery and plugin polling:
        // a slow background task must not prevent the selected hotkey or tray
        // from delivering an already-queued visibility request.
        self.handle_messages(ctx);
        self.tick_cli(ctx);
        if crate::edition::is_lite() {
            self.logic_lite(ctx);
            return;
        }
        self.replay_file_picks(ctx);
        // Stock ball synchronization must run with Wry/EGUI pages hidden too.
        // Page-specific polling can miss the entire interval while RL is closed.
        self.patcher_ball.poll_ops(&self.tx, ctx, &mut self.config);
        // Collect worker completions regardless of the selected Wry/EGUI page.
        self.patcher_boost.poll_ops(&self.tx, &mut self.config);
        self.patcher_decal.handle_op_result(&self.tx, &mut self.config);
        if self.live_setup_pending && !self.admin_prompt_open && !self.colour_admin_prompt_open
            // wait for the edition prompt: Lite takes these features back out
            && (self.config.settings.edition_chosen || self.hidden) && self.edition_switch.is_none()
            && !self.spoofer_certificate_prompt_open && crate::watchdog::is_ready() {
            // App construction/evaluate_proxies may open the startup admin
            // prompt. Only the final session may begin patching after it closes.
            self.live_setup_pending = false;
            crate::patcher::live_cosmetics::start(&self.config.settings.rl_path);
        }
        self.owned_inventory.poll(ctx);
        self.owned_inventory.follow_game_account(ctx,self.last_rl_open);
        self.run_onboarding_queue(ctx);
        self.onboarding_test_shortcut(ctx);
        crate::item_cleanup::delivery::set_enabled(self.config.settings.live_cosmetics_enabled);
        // The celebration still counts: item work waits until the player has left the match.
        crate::item_cleanup::delivery::set_in_match((self.in_match || self.match_ended) && self.last_api_open);
        self.loadouts.resume_queued_import(&self.spoofer_mgr, ctx);
        if self.config.settings.live_cosmetics_enabled && self.last_rl_open {
            crate::patcher::live_cosmetics::sync_preset_colours(&PathBuf::from(&self.config.settings.rl_path).join("TAGame").join("CookedPCConsole"));
        }
        if self.owned_inventory.in_header && let Some(id) = self.owned_inventory.selected_account_id() {
            self.profile_pictures.select_save_account(id);
        }
        let engine_cooked=PathBuf::from(&self.config.settings.rl_path).join("TAGame").join("CookedPCConsole");
        self.swapper.refresh_engine_audio_ownership(ctx,&engine_cooked,&mut self.owned_inventory.ids);
        crate::visibility::poll(ctx);
        // The game invites, joins and adds people itself, through commands Live Cosmetics patches in.
        let game_blocked = if !self.last_rl_open {
            Some("Start Rocket League to invite, join or add friends.")
        } else if !self.network.has_friends() {
            None
        } else if !crate::patcher::chat_test::invites_installed(&engine_cooked) {
            Some("Party and friend options need the latest Live Cosmetics patch. Turn on Live Cosmetics, then restart Rocket League.")
        } else if !self.ws_stats.connected() {
            Some("Waiting for Rocket League's Stats API.")
        } else {
            None
        };
        self.network.set_game_blocked(game_blocked);
        self.network.tick(ctx, &mut self.toasts, self.last_rl_open);
        if let Some((action, name, player)) = self.network.take_game_action() {
            use crate::{patcher::chat_test, web_actions::NetworkGameAction::*};
            let (sent, text) = match action {
                Invite => (chat_test::invite_to_party(&self.ws_stats, &player), format!("Inviting {name} to your party")),
                Join => (chat_test::ask_to_join(&self.ws_stats, &player), format!("Asking to join {name}'s party")),
                AddFriend => (chat_test::add_friend(&self.ws_stats, &player), format!("Sending {name} a Rocket League friend request")),
            };
            match sent {
                Ok(()) => self.toasts.push("hebnix-network", "Network", &text, Default::default()),
                Err(error) => self.network.game_action_failed(error),
            }
        }
        self.sync_live_titles();
        self.freeplay.poll_patch(ctx, &self.config.settings.rl_path);
        if self.quitting && crate::watchdog::has_live_handoff() {
            if !hebnix_sdk::process::is_rocket_league_running() {
                crate::watchdog::finish_live_handoff();
                std::process::exit(0);
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            ctx.request_repaint_after(Duration::from_secs(1));
            return;
        }
        // exempt_own_window_decorations() (main.rs) is a map-time window rule
        // set before our window exists; re-apply float/no-blur/no-border to
        // the live window once, in case the rule didn't take (2.2.6 did this)
        #[cfg(target_os = "linux")]
        {
            static REASSERTED: std::sync::Once = std::sync::Once::new();
            REASSERTED.call_once(|| {
                hebnix_sdk::process::reassert_own_window_decorations(std::process::id());
            });
        }
        crate::maintenance::acknowledge_update();
        ctx.request_repaint_after(Duration::from_secs(30));
        self.title_patcher.poll();
        if self.rank_patch.poll() {
            self.save_config();
        }
        self.check_game_update(ctx);
        let cooked = Path::new(&self.config.settings.rl_path).join("TAGame/CookedPCConsole");
        self.chat_test.tick();
        {
        let chat = !self.recovery_running() && !self.chat_test.busy()
            && crate::patcher::chat_test::enabled() && crate::patcher::chat_test::installed(&cooked);
        self.plugin_mgr.shared.borrow_mut().local_chat_enabled = chat;
        if let Some(click) = crate::patcher::chat_test::poll_click() {
            self.plugin_mgr.dispatch_simple("NoticeButton", click);
        }
        // the HEBNIX settings tab only exists while the game mod or its dev patch is applied
        let checked = self.menu_mod_checked.filter(|(at, _)| at.elapsed() < Duration::from_secs(1));
        let (at, menu_mod) = checked.unwrap_or_else(|| (std::time::Instant::now(),
            crate::patcher::hebnix_settings::enabled(&cooked) || crate::patcher::external_patch::recorded(&cooked, "hebnix-menu")));
        self.menu_mod_checked = Some((at, menu_mod));
        if menu_mod {
            crate::ingame_menu::watch(ctx);
            let app = crate::ingame_menu::Context { ctx, plugins: &mut self.plugin_mgr, config: &mut self.config, instant_suite: &mut self.instant_suite };
            if self.ingame_menu.tick(app, &cooked) {
                self.save_config();
            }
        }
        }
        if !self.recovery_running() && !self.maintenance_running {
            self.instant_suite.tick(&cooked, &cooked.join("Backups"), &self.config.game_mods.instant_suite_mode, &self.config.game_mods.instant_suite_map);
            if self.instant_suite.busy() {
                ctx.request_repaint_after(Duration::from_millis(100));
            }

            self.replay_history_patch.tick(ctx, std::path::Path::new(&self.config.settings.rl_path));
            self.workshop.tick_features(&self.swapper_cooked_path(), ctx);
            self.workshop.startup_sync(&self.config.settings.rl_path, ctx);
            self.scoreboard.tick(ctx, std::path::Path::new(&self.config.settings.rl_path), &self.config.scoreboard, self.last_rl_open);
            self.profile_pictures.tick(ctx, std::path::Path::new(&self.config.settings.rl_path));
            self.banner_border.tick(ctx);
        self.poll_font_download(ctx);
        } else {
            crate::patcher::instant_suite::suspend(&cooked);
        }
        // Controls are drained at the start of logic(), including while occluded.
        self.home_tracker.tick(ctx);
        self.workshop.tick_multiplayer(&self.config.settings.rl_path, &self.tx, ctx);
        // peers' map names and the game's requests need this on every tab, hidden or
        // minimized: Host LAN is pressed in the game, where Hebnix is usually minimized.
        // Not while the screens that take over ui() rewrite the game files.
        if !(self.recovery_running() || self.maintenance_running || self.update_info.is_some()) {
            let join_rl_path = self.config.settings.rl_path.clone();
            self.workshop.sync_lan_connection(&join_rl_path);
            self.workshop.poll_downloads(&join_rl_path, &self.tx.clone(), ctx);
        }
        self.deliver_overlay_messages();
        self.replay_training.tick(ctx, &cooked, &self.ws_stats);
        self.dolly_cam.tick(ctx, &cooked);
        self.replay_timeline.tick(ctx, &self.ws_stats,
            self.tab == Tab::Replays && self.replays_subtab == ReplaysSubTab::ReplayTimeline);
        self.auto_upload_replays.sync(self.replay_options_enabled() && !self.epic_repair.running, true, true);
        self.auto_upload_replays.check(&self.config.replay_upload,
            std::path::Path::new(&self.config.settings.rl_path), &self.config.rl_launch,
            self.tx.clone(), ctx.clone(), false);
        if winutil::take_minimize_request() && !self.hidden {
            self.set_hidden(ctx, true);
        }
        if winutil::take_show_request() {
            if self.hidden {
                self.set_hidden(ctx, false);
            }
            winutil::focus_main_window();
        }
        #[cfg(target_os = "linux")]
        self.track_window_geometry();
        self.run_plugins_and_overlay(ctx);
        #[cfg(windows)]
        self.rest_while_in_game(ctx);
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        let alpha = if crate::window_state::safe_rendering() { 1.0 } else { 0.0 };
        [0.0, 0.0, 0.0, alpha]
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = &ui.ctx().clone();
        crate::visibility::note_ui_frame(ctx);
        self.ui_ran = std::time::Instant::now();
        let modern_mode = self.modern_navigation.is_some() && !self.config.settings.legacy_ui;
        if let Some(navigation) = &mut self.modern_navigation {
            navigation.set_theme(&self.config.settings.theme, ctx);
        }
        self.owned_inventory.in_header = modern_mode;
        // Linux only has the egui shell and keeps its own egui prompts and dialogs
        #[cfg(windows)]
        let wry_ui = modern_mode;
        #[cfg(not(windows))]
        let wry_ui = false;
        // the Wry webviews would cover it
        let cat_hidden = self.modern_navigation.as_ref().is_some_and(|n| !n.egui_shell) && !self.config.settings.legacy_ui;
        if self.config.settings.cat_follows_mouse && !self.hidden && !cat_hidden {
            self.neko.show(ctx);
        }
        #[cfg(target_os = "windows")]
        if self.hidden
            || (self.quitting && crate::watchdog::has_live_handoff())
        {
            if let Some(navigation) = &mut self.modern_navigation {
                navigation.hide();
            }
        }
        if self.recovery_running() {
            #[cfg(windows)]
            if wry_ui {
                self.poll_modern_navigation(ctx);
                if let Some(navigation) = &mut self.modern_navigation { navigation.hide_shell(); }
                self.show_global_dialog(ctx);
                return;
            }
            self.render_game_update_controls(ui);
            return;
        }

        if let Some((plugins, themes)) = self.pending_installs.take() {
            for plugin_id in plugins {
                self.download_hebnix_plugin(&plugin_id);
            }
            for theme_id in themes {
                self.download_theme(&theme_id);
            }
        }
        if self.quitting && crate::watchdog::has_live_handoff() {
            return;
        }

        // rl_path can change after startup, no-ops if unchanged
        crate::patcher::rl_font::set_install_dir(std::path::Path::new(
            &self.config.settings.rl_path,
        ));

        if !self.statsapi_checked {
            self.check_statsapi_rate();
            self.check_web_port();
        }

        crate::dpi_fix::install_on_all_windows();

        if let Some(rect) = ctx.input(|i| i.viewport().inner_rect) {
            let size = rect.size();
            if size.x > 0.0 && size.y > 0.0 {
                self.last_size = (size.x as u32, size.y as u32);
            }
        }

        if ctx.input(|i| i.viewport().close_requested()) && !self.quitting {
            if self.config.settings.close_to_tray {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.set_hidden(ctx, true);
            } else {
                self.force_quit(ctx);
            }
        }

        if self.maintenance_running {
            #[cfg(windows)]
            if wry_ui {
                self.poll_modern_navigation(ctx);
                if let Some(navigation) = &mut self.modern_navigation { navigation.hide_shell(); }
                self.show_global_dialog(ctx);
                ctx.request_repaint_after(Duration::from_millis(100));
                return;
            }
            egui::CentralPanel::default().show(ui, |ui| {
                ui.centered_and_justified(|ui| {
                    ui.vertical_centered(|ui| { ui.spinner(); ui.label(t("maintenance-working")); });
                });
            });
            ctx.request_repaint_after(Duration::from_millis(100));
            return;
        }

        if !self.hidden && !(self.config.settings.onboarded && self.config.settings.edition_chosen) {
            if let Some(navigation) = &mut self.modern_navigation { navigation.hide(); }
            self.render_onboarding(ui);
            ctx.request_repaint_after(Duration::from_millis(100));
            return;
        }

        if self.update_info.is_some() {
            #[cfg(windows)]
            if wry_ui {
                self.poll_modern_navigation(ctx);
                if let Some(navigation) = &mut self.modern_navigation { navigation.hide_shell(); }
                self.show_global_dialog(ctx);
                ctx.request_repaint_after(Duration::from_millis(100));
                return;
            }
            egui::CentralPanel::default().show(ui, |ui| {
                ui.disable();
                ui.centered_and_justified(|ui| {
                    ui.heading(t("update-required-banner"));
                });
            });
            self.render_update_modal(ctx);
            ctx.request_repaint_after(Duration::from_millis(100));
            return;
        }

        if !self.hidden {
            #[cfg(target_os = "linux")]
            egui::Panel::top("linux_titlebar").show(ui, |ui| self.render_titlebar(ui));
            let modern_navigation = !self.config.settings.legacy_ui
                && !self.panel.active && self.show_modern_navigation(ui);
            #[cfg(windows)]
            theme::set_workspace_title(ctx, None);
            let modern_header = modern_navigation && self.render_modern_header(ui);
            if let Some(navigation) = &mut self.modern_navigation {
                navigation.set_workspace(modern_header.then(|| ui.available_rect_before_wrap()));
            }
            #[cfg(windows)]
            let rendered_wry = modern_mode;
            // the controller panel keeps its own egui pages on Linux
            #[cfg(not(windows))]
            let rendered_wry = modern_navigation;
            if rendered_wry {
                #[cfg(windows)]
                if self.panel.active {
                    self.render_wry_panel(ui);
                } else {
                    self.render_wry_page(ui);
                }
                #[cfg(not(windows))]
                self.render_wry_page(ui);
            } else if self.panel.active {
                self.render_panel(ui);
            } else if let Some(presentation) = theme::presentation(ctx) {
                if modern_header {
                    theme::show_shell_content(ui, &presentation, |ui| {
                        self.render_themed_content(ui, &presentation, modern_navigation);
                    });
                } else {
                    self.render_themed_shell(ui, &presentation, modern_navigation);
                }
            } else {
            egui::CentralPanel::default().show(ui, |ui| {
                if !modern_header {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if !modern_navigation {
                        for &tab in Tab::visible() {
                            if tab == Tab::Home {
                                if ui.add(egui::Button::image(egui::Image::new(egui::include_image!("../assets/navigation/home.svg"))
                                    .fit_to_exact_size(egui::vec2(18.0, 18.0)).tint(ui.visuals().text_color()))
                                    .selected(self.tab == tab)).on_hover_text(tab.label()).clicked() {
                                    self.tab = tab;
                                }
                            } else if ui.selectable_value(&mut self.tab, tab, tab.label()).clicked() && tab == Tab::Replays {
                                self.replays_subtab = ReplaysSubTab::AutoUploadReplays;
                            }
                        }
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        crate::ui::toasts::render_bell(ui, &mut self.toast_view, &mut self.toasts);
                        self.render_network_button(ui);
                        ui.label(
                            egui::RichText::new(&self.status_text)
                                .strong()
                                .size(12.0)
                                .color(self.status_color),
                        );
                        self.render_action_button(ui);
                    });
                });
                ui.separator();
                }

                self.render_current_page(ui, modern_navigation);
            });
            }
        }

        if self.restart_notice && !self.hidden && !wry_ui {
            let mut close = false;
            egui::Window::new(t("about-hebnix"))
                .id(egui::Id::new("Hebnix"))
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(t("app-hebnix-has-initialised-statsapi-please-r"));
                    ui.add_space(8.0);
                    ui.vertical_centered(|ui| {
                        if ui.button(t("action-restart-rocket-league")).clicked() {
                            let path = self.config.settings.rl_path.clone();
                            let _ = crate::winutil::restart_rocket_league(
                                &self.config.rl_launch,
                                std::path::Path::new(&path),
                            );
                            close = true;
                        }
                        if ui.button(t("btn-ok")).clicked() {
                            close = true;
                        }
                    });
                });
            if close {
                self.restart_notice = false;
            }
        }

        if !self.hidden {
            // the modern egui shell sets wry_ui too but still draws the swapper in egui
            self.render_egui_spawn(ctx);
            self.render_onboarding_status(ctx);
            if !wry_ui {
                if let Some(dialog) = self.edition_dialog() {
                    self.show_egui_dialog(ctx, &dialog);
                }
                self.render_item_clear_prompt(ctx);
                self.render_admin_prompt(ctx);
                self.render_colour_admin_prompt(ctx);
                self.render_item_action_prompt(ctx);
                self.render_patch_error_prompt(ctx);
                self.render_plugin_delete_prompt(ctx);
                self.render_spoofer_certificate_prompt(ctx);
                self.render_statsapi_notice(ctx);
                self.render_web_port_notice(ctx);
                self.render_launch_path_notice(ctx);
                self.render_changelog_popup(ctx);
                self.render_update_modal(ctx);
                self.render_install_modal(ctx);
                self.render_rl_launch_setup(ctx);
            }
            self.render_black_infinium_prompt(ctx);
            // outside the egui-only block: the code and the window work in the modern shell too
            {
                let cooked = PathBuf::from(&self.config.settings.rl_path).join("TAGame").join("CookedPCConsole");
                self.dev_patches.render(ctx, &cooked, !wry_ui || self.egui_shell());
            }
            #[cfg(target_os = "linux")]
            self.render_appimage_banner(ctx);
            #[cfg(target_os = "linux")]
            self.render_desktop_notice(ctx);
            #[cfg(target_os = "linux")]
            self.render_kdotool_notice(ctx);
            let repair_was_running = self.epic_repair.running;
            if wry_ui {
                self.epic_repair.poll();
            } else {
                self.epic_repair.show(ctx);
            }
            if !repair_was_running && self.epic_repair.running {
                self.spoofer_mgr.shutdown();
            } else if repair_was_running && !self.epic_repair.running {
                self.evaluate_proxies();
            }
        }
        // the tray icon registers and answers over GLib's main loop, which winit does not run
        #[cfg(target_os = "linux")]
        {
            crate::webview::WebviewOverlay::pump();
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        // the title bar's minimize button: hide to the tray, or minimize when there is no tray
        #[cfg(target_os = "linux")]
        if ctx.data_mut(|d| d.remove_temp::<bool>(egui::Id::new("hbx_minimize_request"))).unwrap_or(false) {
            if self.tray.is_some() {
                self.set_hidden(ctx, true);
            } else {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            }
        }
        self.workshop.panel_mode = self.panel.active;
        let join_rl_path = self.config.settings.rl_path.clone();
        if wry_ui {
            self.workshop.poll_join_prompt(ctx, &join_rl_path);
        } else {
            self.workshop.render_join_prompt(ctx, &join_rl_path);
        }
        if !self.hidden && !wry_ui
            && !crate::notifications::render_clock_warning(ctx, &mut self.req_clock_warning_open)
        {
            self.render_notification_popup(ctx);
        }
        #[cfg(windows)]
        if wry_ui {
            self.req_clock_warning_open |= hebnix_sdk::req_auth::take_clock_warning();
            self.show_global_dialog(ctx);
            if self.install_modal.themes {
                self.render_install_modal(ctx);
            }
        }
    }
}

impl HebnixApp {
    /// What Hebnix Lite runs each pass: plugins, the overlay and live match data.
    /// Nothing here reads or writes the game's files.
    /// A hidden Hebnix with the game closed keeps ~100 MB of GPU driver, UI and plugin pages
    /// resident for nothing. Dropping them leaves only what the idle ticks touch again.
    #[cfg(windows)]
    fn trim_working_set_when_idle(&self, ctx: &egui::Context) {
        use std::sync::Mutex;
        use std::time::Instant;
        static LAST: Mutex<Option<Instant>> = Mutex::new(None);
        unsafe extern "system" {
            fn GetCurrentProcess() -> *mut std::ffi::c_void;
            fn K32EmptyWorkingSet(process: *mut std::ffi::c_void) -> i32;
            fn HeapSetInformation(heap: *mut std::ffi::c_void, class: i32, info: *const u32, size: usize) -> i32;
        }
        // Startup leaves ~200 MB resident. Trim it once when that work is over, even with the
        // window open: waiting for the first minimize kept it for as long as the window stayed up.
        static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        static STARTUP_TRIMMED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        let minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        let started = START.get_or_init(Instant::now).elapsed() >= Duration::from_secs(20)
            && (crate::edition::is_lite() || !self.live_setup_pending)
            && !crate::patcher::live_cosmetics::busy();
        let after_startup = started && !STARTUP_TRIMMED.swap(true, std::sync::atomic::Ordering::Relaxed);
        if !(self.hidden || minimized || after_startup) {
            return;
        }
        // with the game open the overlay keeps touching pages, so trim less often
        let every = Duration::from_secs(if self.last_rl_open { 60 } else { 20 });
        let Ok(mut last) = LAST.lock() else { return };
        if last.is_some_and(|at| at.elapsed() < every) {
            return;
        }
        *last = Some(Instant::now());
        self.workshop.trim_sidecar_memory();
        // HeapOptimizeResources: every heap gives the free memory it is holding on to back
        const OPTIMIZE_RESOURCES: i32 = 3;
        let info: [u32; 2] = [1, 0]; // HEAP_OPTIMIZE_RESOURCES_INFORMATION, version 1
        // SAFETY: no heap means all of them, and the others only take the pseudo handle for
        // this process
        unsafe {
            HeapSetInformation(std::ptr::null_mut(), OPTIMIZE_RESOURCES, info.as_ptr(), size_of_val(&info));
            K32EmptyWorkingSet(GetCurrentProcess())
        };
    }

    /// glibc holds on to freed memory. Give it back once startup is over and then while
    /// hidden, at the pace of the Windows trim.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    fn trim_heap_when_idle(&self) {
        use std::sync::Mutex;
        use std::time::Instant;
        static LAST: Mutex<Option<Instant>> = Mutex::new(None);
        static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        static STARTUP_TRIMMED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        let started = START.get_or_init(Instant::now).elapsed() >= Duration::from_secs(20)
            && (crate::edition::is_lite() || !self.live_setup_pending)
            && !crate::patcher::live_cosmetics::busy();
        let after_startup = started && !STARTUP_TRIMMED.swap(true, std::sync::atomic::Ordering::Relaxed);
        if !(self.hidden || after_startup) {
            return;
        }
        let every = Duration::from_secs(if self.last_rl_open { 60 } else { 20 });
        let Ok(mut last) = LAST.lock() else { return };
        if !after_startup && last.is_some_and(|at| at.elapsed() < every) {
            return;
        }
        *last = Some(Instant::now());
        // SAFETY: only asks the allocator to release its free pages
        unsafe { libc::malloc_trim(0) };
    }

    fn logic_lite(&mut self, ctx: &egui::Context) {
        crate::visibility::poll(ctx);
        #[cfg(target_os = "linux")]
        {
            static REASSERTED: std::sync::Once = std::sync::Once::new();
            REASSERTED.call_once(|| {
                hebnix_sdk::process::reassert_own_window_decorations(std::process::id());
            });
        }
        crate::maintenance::acknowledge_update();
        ctx.request_repaint_after(Duration::from_secs(30));
        self.home_tracker.tick(ctx);
        self.deliver_overlay_messages();
        if winutil::take_minimize_request() && !self.hidden {
            self.set_hidden(ctx, true);
        }
        if winutil::take_show_request() {
            if self.hidden {
                self.set_hidden(ctx, false);
            }
            winutil::focus_main_window();
        }
        #[cfg(target_os = "linux")]
        self.track_window_geometry();
        self.run_plugins_and_overlay(ctx);
    }

    /// The game repaints Hebnix `overlay_refresh_fps` times a second for its plugins and overlay,
    /// which only need `logic()`. While the game is in front, let `ui()` run less often: 5 times
    /// a second, or once when the window is in the tray or all behind the game. The last frame stays on screen.
    #[cfg(windows)]
    fn rest_while_in_game(&self, ctx: &egui::Context) {
        let window = crate::window_state::main_window();
        let game = hebnix_sdk::process::focused_rocket_league_hwnd();
        let every = match window.zip(game) {
            _ if self.hidden => 1000,
            Some((window, game)) if crate::window_state::covers(game, window) => 1000,
            Some(_) => 200,
            None => 0,
        };
        let covered = self.ui_ran.elapsed() < Duration::from_millis(every)
            && crate::visibility::settled()
            // a page takes several passes to come back, and the game still has the focus then
            && self.shown_at.elapsed() > Duration::from_secs(3)
            // a pass without `ui()` has nothing for a click or the controller panel to land on
            && !ctx.input(|input| input.pointer.has_pointer())
            && !self.panel.active
            && !self.config.settings.cat_follows_mouse;
        // patches/egui-winit reads this before the next pass
        let id = egui::Id::new("hebnix covered window");
        let resting = ctx.data(|data| data.get_temp::<isize>(id)).is_some();
        match window.filter(|_| covered) {
            Some(window) => {
                ctx.data_mut(|data| data.insert_temp(id, window.0 as isize));
            }
            None => {
                ctx.data_mut(|data| data.remove_temp::<isize>(id));
            }
        }
        if resting && !covered {
            ctx.request_repaint();
        }
    }

    /// Plugin ticks, plugin windows and the game overlay. Called from `logic()`
    /// because eframe skips `ui()` while the main window is minimized.
    fn run_plugins_and_overlay(&mut self, ctx: &egui::Context) {
        let started = std::time::Instant::now();
        // the same screens that take over `ui()` also pause plugins
        if self.recovery_running()
            || self.maintenance_running
            || self.update_info.is_some()
            || (!self.hidden && !(self.config.settings.onboarded && self.config.settings.edition_chosen))
        {
            return;
        }
        let fast_ms = 1000 / u64::from(self.config.settings.overlay_refresh_fps.clamp(20, 60));
        // a stream overlay is watched whether or not the game is open
        #[cfg(windows)]
        let on_stream = crate::obs::connected();
        #[cfg(not(windows))]
        let on_stream = false;
        let plugin_tick_interval = if self.last_rl_open || on_stream {
            Duration::from_millis(fast_ms)
        } else {
            Duration::from_millis(500)
        };
        if self.plugin_mgr.reload_step(&mut self.config) {
            ctx.request_repaint();
        }
        self.plugin_mgr.dispatch_tick_if_due(plugin_tick_interval);
        #[cfg(windows)]
        let wry_ui = self.modern_navigation.is_some() && !self.config.settings.legacy_ui;
        #[cfg(not(windows))]
        let wry_ui = false;
        if wry_ui {
            #[cfg(windows)]
            self.render_wry_plugin_windows(ctx);
        } else {
            self.render_plugin_windows(ctx);
        }
        self.plugin_mgr.flush_window_positions();
        self.render_game_overlay();
        self.send_game_drawn_overlay();

        #[cfg(windows)]
        let streaming = crate::obs::connected();
        #[cfg(not(windows))]
        let streaming = false;
        let fast = streaming
            || self.last_rl_open
                && (self.plugin_mgr.has_tick_plugins()
                    || !self.plugin_mgr.overlay_plugins().is_empty()
                    || (self.config.settings.replay_training_overlay && self.replay_training.on_screen())
                    || self.dolly_cam.on_screen()
                    || self.toasts.has_work());
        let heartbeat = if self.toasts.showing() {
            Duration::from_millis(16)
        } else if fast {
            // From the start of this pass, so the next plugin tick is due when it wakes. egui
            // takes a predicted frame off every delay, which had this running at twice the rate.
            let frame = Duration::from_secs_f32(ctx.input(|input| input.predicted_dt));
            Duration::from_millis(fast_ms + 1).saturating_sub(started.elapsed()) + frame
        } else if self.hidden {
            Duration::from_secs(2)
        } else {
            Duration::from_secs(1)
        };
        ctx.request_repaint_after(heartbeat);
    }

    fn render_items_tab(&mut self, ui: &mut egui::Ui, modern_navigation: bool) {
        if self.items_subtab == ItemsSubTab::SaveFile && !crate::ui::save_file_items::unlocked() {
            self.items_subtab = ItemsSubTab::Swapper;
        }
        if modern_navigation && self.render_modern_manager(ui) {
            return;
        }
        if modern_navigation && !self.egui_shell() && matches!(self.items_subtab, ItemsSubTab::Swapper | ItemsSubTab::Active) && self.render_modern_swapper(ui) {
            return;
        }
        if !modern_navigation {
            ui.horizontal_wrapped(|ui| {
                for (value, key) in [
                    (ItemsSubTab::Swapper, "nav-swapper"),
                    (ItemsSubTab::Colours, "nav-colours"),
                    (ItemsSubTab::Loadouts, "loadouts-title"),
                    (ItemsSubTab::PresetCreator, "nav-preset-creator"),
                    (ItemsSubTab::Presets, "nav-swapper-presets"),
                ] {
                    ui.selectable_value(&mut self.items_subtab, value, t(key));
                }
                if crate::ui::save_file_items::unlocked() {
                    ui.selectable_value(&mut self.items_subtab, ItemsSubTab::SaveFile, t("nav-save-file-items"));
                }
            });
            ui.separator();
        }
        if matches!(
            self.items_subtab,
            ItemsSubTab::Swapper | ItemsSubTab::Colours
        ) {
            theme::secondary_navigation(ui, "items_categories").show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("items_category_pages")
                    .show(ui, |ui| {
                        crate::panel::followed(ui, |ui| {
                            if self.items_subtab == ItemsSubTab::Colours {
                                self.swapper.render_recolour_categories(ui);
                            } else {
                                let mut categories = crate::swapper::SwapCategory::ALL;
                                categories.sort_by_key(|category| category.label().to_lowercase());
                                for category in categories {
                                    let value = PatcherSubTab::Swapper(category);
                                    crate::i18n::layout::side_select(ui, &mut self.swapper_subtab, value, category.label());
                                }
                            }
                        });
                    });
            });
        }
        if self.items_subtab == ItemsSubTab::SaveFile {
            let cooked_pc = PathBuf::from(&self.config.settings.rl_path).join("TAGame").join("CookedPCConsole");
            egui::ScrollArea::vertical().id_salt("save_file_items_scroll").auto_shrink([false; 2]).show(ui, |ui| {
                crate::panel::followed(ui, |ui| {
                    self.save_file_items.show(ui, &self.swapper, &cooked_pc, self.catalogs_loading);
                });
            });
            return;
        }
        if matches!(self.items_subtab, ItemsSubTab::Loadouts | ItemsSubTab::PresetCreator) {
            if self.catalogs_loading {
                ui.horizontal(|ui| { ui.spinner(); ui.label(t("app-loading-item-catalogs")); });
            }
            if let Some(error) = self.catalogs_error.clone() {
                ui.colored_label(ui.visuals().error_fg_color, t_args("app-catalog-download-failed-error", &[("error", error.into())]));
                if ui.button(t("app-reload-catalogs")).clicked() {
                    self.reload_catalogs(ui.ctx());
                }
            }
            let cooked_pc = PathBuf::from(&self.config.settings.rl_path)
                .join("TAGame")
                .join("CookedPCConsole");
            let apply = egui::ScrollArea::vertical()
                .id_salt("loadouts_scroll")
                .auto_shrink([false; 2])
                .show(ui, |ui| {
                    crate::panel::followed(ui, |ui| {
                        self.loadouts.show(ui, &mut self.swapper, &cooked_pc, &mut self.presets, self.catalogs_loading)
                    })
                })
                .inner;
            if let Some(name) = apply {
                if let Some(index) = self.presets.presets.iter().position(|p| p.name == name) {
                    self.presets.selected = index;
                    let backups_dir = cooked_pc.join("Backups");
                    let ctx = ui.ctx().clone();
                    self.apply_selected_preset(&cooked_pc, &backups_dir, &ctx);
                }
            }
            return;
        }
        let mode = match self.items_subtab {
            ItemsSubTab::Swapper => ItemsMode::Swapper,
            ItemsSubTab::Colours => ItemsMode::Recolour,
            ItemsSubTab::Active => ItemsMode::ItemsActive,
            ItemsSubTab::Presets => ItemsMode::Presets,
            ItemsSubTab::Loadouts | ItemsSubTab::PresetCreator | ItemsSubTab::SaveFile => unreachable!("this page has its own editor"),
        };
        self.render_editor_content(ui, mode);
    }

    fn select_studio_section(&mut self, section: StudioSection) {
        if self.items_mode.section() == Some(section) {
            return;
        }
        self.items_mode = match section {
            StudioSection::CustomAssets => ItemsMode::Patching,
            StudioSection::Appearance => ItemsMode::GameColours,
            StudioSection::Active => ItemsMode::Manage,
            StudioSection::History => ItemsMode::History,
        };
        if section == StudioSection::History {
            self.upk_history.enter();
        }
    }

    fn render_upk_studio(&mut self, ui: &mut egui::Ui, modern_navigation: bool) {
        if modern_navigation && !self.egui_shell() {
            self.render_modern_manager(ui);
            return;
        }
        let mut section = self.items_mode.section().expect("studio page");
        if !modern_navigation {
            ui.horizontal_wrapped(|ui| {
                for (value, key) in [
                    (StudioSection::CustomAssets, "studio-custom-assets"),
                    (StudioSection::Appearance, "studio-appearance"),
                ] {
                    ui.selectable_value(&mut section, value, t(key));
                }
            });
            self.select_studio_section(section);
            ui.separator();
        }
        // the sidebar already lists these pages in the modern shell
        if !modern_navigation && !matches!(section, StudioSection::Active | StudioSection::History) {
            theme::secondary_navigation(ui, "studio_navigation").show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("studio_pages")
                    .show(ui, |ui| crate::panel::followed(ui, |ui| match section {
                        StudioSection::CustomAssets => {
                            let mut pages = [
                                (Some(PatcherSubTab::Car), "nav-car-models"),
                                (Some(PatcherSubTab::Decal), "nav-decals"),
                                (Some(PatcherSubTab::Anthem), "studio-player-anthems"),
                                (Some(PatcherSubTab::Ball), "nav-ball-textures"),
                                (Some(PatcherSubTab::BoostMeter), "nav-boost-meter"),
                                (Some(PatcherSubTab::Thumbnail), "nav-item-thumbnails"),
                                (None, "nav-item-names"),
                            ];
                            pages.sort_by_key(|(_, key)| t(key).to_lowercase());
                            for (value, key) in pages {
                                let Some(value) = value else {
                                    crate::i18n::layout::side_select(ui, &mut self.items_mode, ItemsMode::ItemNames, t(key));
                                    continue;
                                };
                                let selected = self.items_mode == ItemsMode::Patching
                                    && self.patcher_subtab == value;
                                if ui.selectable_label(selected, t(key)).clicked() {
                                    self.items_mode = ItemsMode::Patching;
                                    self.patcher_subtab = value;
                                }
                            }
                        }
                        StudioSection::Appearance => {
                            let mut pages = [
                                (ItemsMode::GameColours, "nav-game-colours"),
                                (ItemsMode::CarLighting, "nav-car-lighting"),
                                (ItemsMode::BallAppearance, "nav-ball-shape"),
                                (ItemsMode::WheelAlignment, "app-wheel-alignment"),
                                (ItemsMode::SpeedPatch, "app-speed-patch"),
                                (ItemsMode::GoalExplosion, "nav-goal-explosion"),
                                (ItemsMode::MenuTextures, "nav-menu-textures-experimental"),
                                (ItemsMode::StartupMusic, "nav-startup-music"),
                                (ItemsMode::CustomRadio, "nav-custom-radio"),
                            ];
                            pages.sort_by_key(|(_, key)| t(key).to_lowercase());
                            for (value, key) in pages {
                                crate::i18n::layout::side_select(ui, &mut self.items_mode, value, t(key));
                            }
                        }
                        StudioSection::Active | StudioSection::History => unreachable!(),
                    }));
            });
        }
        self.render_editor_content(ui, self.items_mode);
    }

    fn render_active_items(
        &mut self,
        ui: &mut egui::Ui,
        cooked_pc: &std::path::Path,
        backups_dir: &std::path::Path,
    ) {
        egui::ScrollArea::vertical()
            .id_salt("active_item_swaps")
            .show(ui, |ui| {
                crate::i18n::layout::bordered_panel(ui, |ui| {
                    ui.heading(t("nav-active"));
                    ui.separator();
                    let count = self.swapper.active_count(backups_dir);
                    ui.horizontal(|ui| {
                        ui.label(t_n("items-active-changes", count as i64));
                        if ui
                            .add_enabled(count > 0, egui::Button::new(t("app-restore-all")))
                            .clicked()
                        {
                            match self
                                .swapper
                                .restore_all_active(cooked_pc, backups_dir, &self.tx)
                            {
                                Ok(count) => self
                                    .console
                                    .write(format!("[Items] Restored {count} item changes.")),
                                Err(error) => self
                                    .console
                                    .write(format!("[Items] Restore failed: {error}")),
                            }
                        }
                    });
                    ui.separator();
                    if count == 0 {
                        ui.weak(t("app-no-patches-or-swaps-are-active"));
                    }
                    self.swapper
                        .render_active_swaps(ui, cooked_pc, backups_dir, &self.tx);
                });
            });
    }

    fn render_active_patch_tiles(
        &mut self,
        ui: &mut egui::Ui,
        cooked: &std::path::Path,
        backups: &std::path::Path,
        ctx: &egui::Context,
    ) {
        enum Patch {
            Ball,
            Boost,
            Decal(String),
            Car(String),
            Anthem(String),
        }

        let image = |id: String, bytes: std::sync::Arc<[u8]>| {
            egui::Image::from_bytes(
                format!("bytes://active/{id}/{:08x}", crc32fast::hash(&bytes)),
                bytes,
            )
        };
        let mut tiles = Vec::new();
        if let Some(name) = &self.patcher_ball.active_ball {
            let images = self
                .patcher_ball
                .balls
                .iter()
                .find(|item| &item.name == name)
                .and_then(|item| item.image_bytes.clone())
                .map(|bytes| image(format!("ball/{name}"), bytes))
                .into_iter()
                .collect::<Vec<_>>();
            tiles.push((
                Patch::Ball,
                name.clone(),
                t("app-replaced-the-default-ball"),
                images,
            ));
        }
        if let Some(name) = &self.patcher_boost.active_boost {
            let images = self
                .patcher_boost
                .boosts
                .iter()
                .find(|item| &item.name == name)
                .into_iter()
                .flat_map(|item| {
                    [
                        ("background", &item.background_image),
                        ("fill", &item.fill_image),
                        ("glow", &item.glow_image),
                        ("tint", &item.tint_image),
                    ]
                })
                .filter_map(|(layer, bytes)| {
                    Some(image(format!("boost/{name}/{layer}"), bytes.clone()?))
                })
                .collect();
            tiles.push((
                Patch::Boost,
                name.clone(),
                t("app-replaced-the-default-boost-meter"),
                images,
            ));
        }
        for (target, name) in &self.patcher_decal.active_decals {
            let images = self
                .patcher_decal
                .decals
                .iter()
                .find(|item| &item.name == name)
                .and_then(|item| item.preview_image.clone())
                .map(|bytes| image(format!("decal/{target}"), bytes))
                .into_iter()
                .collect();
            let description = t_args(
                "app-replaced-target-label",
                &[(
                    "target_label",
                    self.patcher_decal.target_display_name(target).into(),
                )],
            );
            tiles.push((
                Patch::Decal(target.clone()),
                name.clone(),
                description,
                images,
            ));
        }
        for (target, name) in &self.patcher_car.active_cars {
            let images = self
                .patcher_car
                .active_preview(target, name)
                .into_iter()
                .collect();
            let description = t_args(
                "app-replaced-target-for-its-bodyid-car",
                &[("target", target.clone().into())],
            );
            tiles.push((
                Patch::Car(target.clone()),
                name.clone(),
                description,
                images,
            ));
        }
        for (key, name) in &self.patcher_anthem.active_anthems {
            tiles.push((
                Patch::Anthem(key.clone()),
                name.clone(),
                "Patched anthem audio".into(),
                Vec::new(),
            ));
        }
        tiles.sort_by(|(_, a, a_description, _), (_, b, b_description, _)| {
            a.cmp(b).then_with(|| a_description.cmp(b_description))
        });

        let columns = crate::ui::browser::columns(ui, 224.0);
        let mut restore = None;
        for row in tiles.chunks(columns) {
            ui.columns(columns, |uis| {
                for (ui, (patch, name, description, images)) in uis.iter_mut().zip(row) {
                    crate::ui::browser::frame(ui, false).show(ui, |ui| {
                        ui.vertical_centered(|ui| {
                            let width = ui.available_width();
                            let size = egui::vec2(width, width * 2.0 / 3.0);
                            let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                            if images.is_empty() {
                                ui.painter().text(
                                    rect.center(),
                                    egui::Align2::CENTER_CENTER,
                                    t("items-browser-preview-missing"),
                                    egui::TextStyle::Body.resolve(ui.style()),
                                    ui.visuals().weak_text_color(),
                                );
                            }
                            for image in images {
                                let image = if matches!(patch, Patch::Car(_) | Patch::Decal(_)) {
                                    crate::ui::browser::cover_image(ui, image.clone(), size)
                                } else {
                                    image.clone().fit_to_exact_size(size)
                                };
                                ui.place(rect, image);
                            }
                            ui.add(egui::Label::new(egui::RichText::new(name).strong()).truncate())
                                .on_hover_text(name);
                            ui.add(
                                egui::Label::new(egui::RichText::new(description).weak())
                                    .truncate(),
                            )
                            .on_hover_text(description);
                            if ui.button(t("app-restore")).clicked() {
                                restore = Some(patch);
                            }
                        });
                    });
                }
            });
        }
        match restore {
            Some(Patch::Ball) => self
                .patcher_ball
                .begin_restore(cooked, backups, &self.tx, ctx),
            Some(Patch::Boost) => self
                .patcher_boost
                .begin_restore(cooked, backups, &self.tx, ctx),
            Some(Patch::Decal(target)) => {
                if let Some((car, skin)) = target.split_once('|') {
                    let _ = self
                        .patcher_decal
                        .restore_decal_from_skin(car, skin, cooked, backups, &self.tx, ctx);
                }
            }
            Some(Patch::Car(target)) => {
                if let Err(error) =
                    self.patcher_car
                        .restore(target, cooked, backups, &self.tx, &mut self.config)
                {
                    let _ = self
                        .tx
                        .send(AppMsg::Log(format!("[Cars] Restore failed: {error}")));
                }
            }
            Some(Patch::Anthem(key)) => {
                self.patcher_anthem
                    .update_enabled(key.clone(), false, cooked, ctx);
            }
            None => {}
        }
    }

    fn render_editor_content(&mut self, ui: &mut egui::Ui, mode: ItemsMode) {
        let ctx = &ui.ctx().clone();
        let cooked_pc = PathBuf::from(&self.config.settings.rl_path)
            .join("TAGame")
            .join("CookedPCConsole");
        let backups_dir = cooked_pc.join("Backups");
        egui::CentralPanel::default()
            .frame(crate::i18n::layout::subtab_content_frame())
            .show(ui, |ui| {
                if matches!(
                    mode,
                    ItemsMode::Swapper
                        | ItemsMode::Patching
                        | ItemsMode::Manage
                        | ItemsMode::Presets
                ) {
                    let selected_subtab = if mode == ItemsMode::Patching {
                        self.patcher_subtab
                    } else if mode == ItemsMode::Manage {
                        PatcherSubTab::Active
                    } else if mode == ItemsMode::Presets {
                        PatcherSubTab::Presets
                    } else {
                        self.swapper_subtab
                    };
                    let catalog_required = matches!(
                        selected_subtab,
                        PatcherSubTab::Decal
                            | PatcherSubTab::Car
                            | PatcherSubTab::Anthem
                            | PatcherSubTab::Swapper(_)
                    );
                    if self.catalogs_loading {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(t("app-loading-item-catalogs"));
                        });
                        ui.add_space(8.0);
                    }
                    if let Some(error) = self.catalogs_error.clone() {
                        ui.colored_label(
                            egui::Color32::from_rgb(0xe7, 0x4c, 0x3c),
                            t_args(
                                "app-catalog-download-failed-error",
                                &[("error", error.to_string().into())],
                            ),
                        );
                        if ui.button(t("app-reload-catalogs")).clicked() {
                            self.reload_catalogs(ctx);
                        }
                        ui.add_space(8.0);
                    }
                    if catalog_required && !self.catalogs_loaded {
                        return;
                    }

                    match selected_subtab {
                        PatcherSubTab::Ball => {
                            self.patcher_ball.render_ball_tab(
                                ui,
                                &cooked_pc,
                                &cooked_pc.join("Mutators_Balls_SF.upk"),
                                &backups_dir,
                                &self.tx,
                                ctx,
                                &mut self.config,
                            );
                        }
                        PatcherSubTab::BoostMeter => {
                            self.patcher_boost.render_tab(
                                ui,
                                &cooked_pc,
                                &backups_dir,
                                &self.tx,
                                ctx,
                                &mut self.config,
                            );
                        }
                        PatcherSubTab::Decal => {
                            self.patcher_decal.render_tab(
                                ui,
                                &cooked_pc,
                                &backups_dir,
                                &self.tx,
                                ctx,
                                &mut self.config,
                                &mut self.owned_inventory,
                            );
                        }
                        PatcherSubTab::Car => {
                            self.patcher_car.render_tab(
                                ui,
                                ctx,
                                &cooked_pc,
                                &backups_dir,
                                &self.tx,
                                &mut self.config,
                            );
                        }
                        PatcherSubTab::Anthem => {
                            ui.heading(t("studio-player-anthems"));
                            self.owned_inventory.show(ui);
                            self.patcher_anthem.render_tab(
                                ui,
                                &cooked_pc,
                                &self.tx,
                                &mut self.config,
                                &self.owned_inventory.ids,
                            );
                        }
                        PatcherSubTab::Swapper(category) => {
                            self.swapper.speed_enabled = self.config.speed_patch.items_page;
                            self.swapper.render_owned_tab(
                                ui,
                                category,
                                &cooked_pc,
                                &backups_dir,
                                &self.tx,
                                &mut self.owned_inventory,
                            );
                            if let Some((category, sources)) = self.swapper.take_spawn_request() { self.open_egui_spawn(category, sources); ui.ctx().request_repaint(); }
                        }
                        PatcherSubTab::Thumbnail => {
                            self.swapper.render_owned_thumbnail_patcher(
                                ui,
                                &cooked_pc,
                                &backups_dir,
                                &mut self.owned_inventory,
                            );
                        }
                        PatcherSubTab::Active => {
                            self.patcher_ball.poll_ops(&self.tx, ctx, &mut self.config);
                            self.patcher_boost.poll_ops(&self.tx, &mut self.config);
                            self.patcher_decal
                                .handle_op_result(&self.tx, &mut self.config);
                            crate::i18n::layout::bordered_panel(ui, |ui| {
                                ui.heading(t("nav-active"));
                                ui.separator();
                                let active_count =
                                    usize::from(self.patcher_ball.active_ball.is_some())
                                        + usize::from(
                                            self.patcher_boost.active_boost.is_some(),
                                        )
                                        + self.patcher_decal.active_decals.len()
                                        + self.patcher_car.active_cars.len()
                                        + self.patcher_anthem.active_anthems.len();
                                ui.horizontal(|ui| {
                                    ui.label(t_n("items-active-changes", active_count as i64));
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ui
                                                .add_enabled(
                                                    active_count > 0,
                                                    egui::Button::new(t("app-restore-all")),
                                                )
                                                .clicked()
                                            {
                                                if !self
                                                    .patcher_anthem
                                                    .active_anthems
                                                    .is_empty()
                                                {
                                                    self.patcher_anthem
                                                        .restore_all(&cooked_pc, ctx);
                                                }
                                                if self.patcher_ball.active_ball.is_some() {
                                                    self.patcher_ball.begin_restore(
                                                        &cooked_pc,
                                                        &backups_dir,
                                                        &self.tx,
                                                        ctx,
                                                    );
                                                }
                                                if self.patcher_boost.active_boost.is_some() {
                                                    self.patcher_boost.begin_restore(
                                                        &cooked_pc,
                                                        &backups_dir,
                                                        &self.tx,
                                                        ctx,
                                                    );
                                                }
                                                if !self.patcher_decal.active_decals.is_empty()
                                                {
                                                    let _ =
                                                        self.patcher_decal.restore_all_decals(
                                                            &cooked_pc,
                                                            &backups_dir,
                                                            &self.tx,
                                                            ctx,
                                                        );
                                                }
                                                if !self.patcher_car.active_cars.is_empty() {
                                                    if let Err(error) =
                                                        self.patcher_car.restore_all(
                                                            &cooked_pc,
                                                            &backups_dir,
                                                            &self.tx,
                                                            &mut self.config,
                                                        )
                                                    {
                                                        let _ =
                                                            self.tx.send(AppMsg::Log(format!(
                                                                "[Cars] Restore failed: {error}"
                                                            )));
                                                    }
                                                }
                                            }
                                        },
                                    );
                                });
                                ui.separator();
                                if active_count == 0 {
                                    ui.vertical_centered(|ui| {
                                        ui.weak(t("app-no-patches-or-swaps-are-active"))
                                    });
                                }
                            });
                            ui.add_space(8.0);
                            egui::ScrollArea::vertical()
                                .id_salt("active_upk_studio")
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    self.render_active_patch_tiles(ui, &cooked_pc, &backups_dir, ctx);
                                });
                        }
                        PatcherSubTab::Presets => {
                            self.render_presets_tab(ui, &cooked_pc, &backups_dir, ctx);
                        }
                    }
                } else if mode == ItemsMode::History {
                    self.upk_history.render(ui, &cooked_pc, &self.swapper);
                } else if mode == ItemsMode::ItemsActive {
                    self.render_active_items(ui, &cooked_pc, &backups_dir);
                } else if mode == ItemsMode::ItemNames {
                    self.swapper.render_owned_item_names(
                        ui,
                        &cooked_pc,
                        &backups_dir,
                        &mut self.owned_inventory,
                    );
                } else if mode == ItemsMode::Recolour {
                    // the Live Editor's colours: they update in game without patching item files
                    crate::patcher::live_cosmetics::render(ui, &cooked_pc, false);
                } else if mode == ItemsMode::SpeedPatch {
                    egui::ScrollArea::vertical()
                        .id_salt("items_speed_patch")
                        .show(ui, |ui| {
                            crate::i18n::layout::bordered_panel(ui, |ui| {
                                if self.speed_patch.render(
                                    ui,
                                    &mut self.config.speed_patch,
                                    &cooked_pc,
                                    &backups_dir,
                                    &self.tx,
                                ) {
                                    self.save_config();
                                }
                            });
                        });
                } else if mode == ItemsMode::MenuTextures {
                    self.render_menu_textures_page(ui);
                } else if mode == ItemsMode::StartupMusic {
                    let locked = self.any_patch_busy();
                    crate::i18n::layout::bordered_panel(ui, |ui| {
                        ui.add_enabled_ui(!locked || self.startup_music.busy(), |ui| {
                            self.startup_music.render(ui, &cooked_pc, &backups_dir);
                        });
                    });
                } else if mode == ItemsMode::CustomRadio {
                    let locked = self.any_patch_busy();
                    crate::i18n::layout::bordered_panel(ui, |ui| {
                        ui.add_enabled_ui(!locked || self.custom_radio.busy(), |ui| {
                            self.custom_radio.render(ui, &cooked_pc);
                        });
                    });
                } else if mode == ItemsMode::GoalExplosion {
                    // scale (Live Cosmetics) and volume (a package patch) share one page
                    crate::patcher::live_cosmetics::render_goal_explosion(ui, &cooked_pc);
                    ui.add_space(8.0);
                    let locked = self.any_patch_busy();
                    crate::i18n::layout::bordered_panel(ui, |ui| {
                        ui.add_enabled_ui(!locked || self.goal_explosion_volume.busy(), |ui| {
                            self.goal_explosion_volume.render(ui, &cooked_pc, &backups_dir);
                        });
                    });
                } else if mode == ItemsMode::CarLighting {
                    crate::patcher::live_cosmetics::render_car_lighting(ui, &cooked_pc);
                } else if mode == ItemsMode::WheelAlignment {
                    crate::patcher::live_cosmetics::render(ui, &cooked_pc, true);
                } else if mode == ItemsMode::BallAppearance {
                    self.colours.poll();
                    if let Some(action) = self.colours.render_ball_appearance(ui, &backups_dir) {
                        if crate::messages::block_item_action_if_game_running(&self.tx) {
                            self.console
                                .write("[Colours] Close Rocket League before changing game files.");
                        } else if !spoofer::is_admin()
                            && crate::patcher::colours::needs_admin(&cooked_pc)
                        {
                            self.colour_admin_prompt_open = true;
                        } else {
                            self.colours
                                .begin(action, &cooked_pc, &backups_dir, &self.tx, ctx);
                        }
                    }
                } else if mode == ItemsMode::GameColours {
                    self.colours.poll();
                    if let Some(action) = self.colours.render(ui, &backups_dir) {
                        if crate::messages::block_item_action_if_game_running(&self.tx) {
                            self.console
                                .write("[Colours] Close Rocket League before changing game files.");
                        } else if !spoofer::is_admin()
                            && crate::patcher::colours::needs_admin(&cooked_pc)
                        {
                            self.colour_admin_prompt_open = true;
                        } else {
                            self.colours
                                .begin(action, &cooked_pc, &backups_dir, &self.tx, ctx);
                        }
                    }

                } else {
                    let page = match mode {
                        ItemsMode::ArenaBackgrounds => {
                            crate::ui::workshop::StudioMapPage::ArenaBackgrounds
                        }
                        _ => unreachable!("studio mode has an editor"),
                    };
                    self.workshop.render_studio_page(
                        page,
                        ui,
                        &self.config.settings.rl_path,
                        &self.tx,
                    );
                }
            });
    }

    fn render_scoped_controls(
        &mut self,
        ui: &mut egui::Ui,
        modern_navigation: bool,
        render: fn(&mut Self, &mut egui::Ui, bool),
    ) {
        if modern_navigation {
            crate::modern_ui::styled_controls(ui, |ui| render(self, ui, modern_navigation));
            return;
        }
        render(self, ui, modern_navigation);
    }

    fn render_current_page(&mut self, ui: &mut egui::Ui, modern_navigation: bool) {
        self.patcher_anthem.poll(&mut self.config, &self.tx);
        if self.tab != Tab::Patcher
            || self.items_mode != ItemsMode::Patching
            || self.patcher_subtab != PatcherSubTab::Anthem
        {
            self.patcher_anthem.leave_page();
        }
        if self.tab != Tab::Spoofer || self.spoofer_subtab != SpooferSubTab::Titles {
            self.title_editor.leave_page();
        }
        match self.tab {
            Tab::Home => {
                if modern_navigation && self.render_modern_home(ui) {
                    return;
                }
                self.render_home(ui, modern_navigation);
            }
            Tab::Console => self.render_console_tab(ui, modern_navigation),
            Tab::Workshop => {
                if modern_navigation && self.render_modern_manager(ui) {
                    return;
                }
                if modern_navigation && let Some(full) = self.arena_page() && self.render_modern_arena(ui, full) {
                    return;
                }
                if modern_navigation && self.on_browse_maps_page() && self.render_modern_browse_maps(ui) {
                    return;
                }
                let rl_path = self.config.settings.rl_path.clone();
                let tx = self.tx.clone();
                self.workshop.render(ui, &rl_path, &tx, modern_navigation);
            }
            Tab::Spoofer => self.render_scoped_controls(ui, modern_navigation, Self::render_spoofer_tab),
            Tab::Items => self.render_items_tab(ui, modern_navigation),
            Tab::Patcher => self.render_upk_studio(ui, modern_navigation),
            Tab::Freeplay | Tab::GameMods | Tab::LiveEditor => {
                if !modern_navigation {
                    match self.tab {
                        Tab::Freeplay => Self::page_tabs(ui, &mut self.freeplay_page, &FreeplayPage::PAGES),
                        Tab::GameMods => Self::page_tabs(ui, &mut self.match_tools_page, &MatchToolsPage::PAGES),
                        Tab::LiveEditor => Self::page_tabs(ui, &mut self.live_editor_page, &LiveEditorPage::PAGES),
                        _ => unreachable!(),
                    }
                }
                if modern_navigation && self.render_modern_manager(ui) {
                    return;
                }
                match self.tab {
                    Tab::Freeplay if self.freeplay_page == FreeplayPage::Practice => {
                        self.freeplay.render(ui, &self.config.settings.rl_path);
                    }
                    Tab::LiveEditor => {
                        let cooked = PathBuf::from(&self.config.settings.rl_path)
                            .join("TAGame").join("CookedPCConsole");
                        if self.live_editor_page == LiveEditorPage::GoalExplosion {
                            crate::patcher::live_cosmetics::render_goal_explosion(ui, &cooked);
                        } else {
                            crate::patcher::live_cosmetics::render(ui, &cooked, self.live_editor_page == LiveEditorPage::Wheels);
                        }
                    }
                    _ => self.render_game_mods_tab(ui),
                }
            }
            Tab::Settings => self.render_scoped_controls(ui, modern_navigation, Self::render_settings_tab),
            Tab::Plugins => self.render_scoped_controls(ui, modern_navigation, Self::render_plugins_tab),
            Tab::Replays => {
                if !modern_navigation {
                    ui.horizontal_wrapped(|ui| {
                        ui.selectable_value(
                            &mut self.replays_subtab,
                            ReplaysSubTab::AutoUploadReplays,
                            t("nav-auto-upload"),
                        );
                        ui.selectable_value(
                            &mut self.replays_subtab,
                            ReplaysSubTab::ReplayTimeline,
                            t("nav-replay-library"),
                        );
                        ui.selectable_value(
                            &mut self.replays_subtab,
                            ReplaysSubTab::Training,
                            t("nav-replay-training"),
                        );
                        ui.selectable_value(
                            &mut self.replays_subtab,
                            ReplaysSubTab::BotDetection,
                            t("nav-bot-detection"),
                        );
                    });
                    ui.separator();
                }
                match self.replays_subtab {
                    ReplaysSubTab::BotDetection => {
                        if modern_navigation && self.render_modern_bot_detection(ui) {
                            return;
                        }
                        // the egui version of this page comes later
                        ui.label("Bot Detection is available in the Wry UI.");
                    }
                    ReplaysSubTab::Training => {
                        self.render_modern_manager(ui);
                    }
                    ReplaysSubTab::ReplayTimeline => {
                        if modern_navigation && self.render_modern_manager(ui) {
                            return;
                        }
                        let folder = crate::auto_upload_replays::configured_replay_directory(
                            &self.config.replay_upload,
                            std::path::Path::new(&self.config.settings.rl_path),
                            &self.config.rl_launch,
                        );
                        egui::CollapsingHeader::new("Dolly Cam").show(ui, |ui| self.classic_dolly_cam(ui));
                        self.replay_timeline.show(ui, folder, &self.ws_stats);
                    }
                    ReplaysSubTab::AutoUploadReplays => {
                        if modern_navigation && self.render_modern_replay_upload(ui) {
                            return;
                        }
                        ui.columns(2, |columns| {
                            egui::ScrollArea::vertical()
                                .id_salt("replays_auto_upload")
                                .auto_shrink([false, false])
                                .show(&mut columns[0], |ui| {
                                    self.render_replay_auto_upload_tab(ui);
                                });
                            egui::Frame::group(columns[1].style()).show(&mut columns[1], |ui| {
                                ui.set_width(ui.available_width());
                                self.auto_upload_replays.show_history(ui);
                            });
                        });
                    }
                }
            }
            Tab::About => self.render_about_tab(ui, modern_navigation),
        }
    }
    fn render_themed_navigation(&mut self, ui: &mut egui::Ui, p: &theme::Presentation, vertical: bool) {
        let tabs = Tab::visible();
        let labels: Vec<String> = tabs.iter().map(|tab| tab.label()).collect();
        let pages: Vec<(&str, &str)> = tabs.iter().zip(&labels)
            .map(|(tab, label)| (tab.config_key(), label.as_str())).collect();
        for (key, label) in p.ordered_pages(&pages) {
            let tab = Tab::from_config_key(key);
            let width = vertical.then(|| ui.available_width());
            if p.nav_item(ui, self.tab == tab, key, label, width).clicked() {
                self.tab = tab;
                if tab == Tab::Replays { self.replays_subtab = ReplaysSubTab::AutoUploadReplays; }
            }
        }
    }

    fn render_network_button(&mut self, ui: &mut egui::Ui) {
        self.network.render_button(ui);
    }

    fn render_themed_sidebar_footer(&mut self, ui: &mut egui::Ui) {
        self.render_action_button(ui);
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            crate::ui::toasts::render_bell(ui, &mut self.toast_view, &mut self.toasts);
            self.render_network_button(ui);
            ui.add(egui::Label::new(egui::RichText::new(t("tab-notifications")).small()).wrap());
        });
        ui.add(egui::Label::new(egui::RichText::new(&self.status_text)
            .small().color(self.status_color)).wrap());
    }

    fn render_themed_shell(&mut self, ui: &mut egui::Ui, p: &theme::Presentation, modern_navigation: bool) {
        let modern_layout;
        let p = if modern_navigation && matches!(p.layout.shell, theme::Shell::Sidebar | theme::Shell::Rail) {
            modern_layout = theme::Presentation {
                layout: theme::ThemeLayout {
                    shell: theme::Shell::Topbar,
                    ..p.layout.clone()
                },
                ..p.clone()
            };
            &modern_layout
        } else {
            p
        };
        theme::show_shell(ui, p, |ui, part| match part {
            theme::ShellPart::Navigation(true) => {
                theme::sidebar(ui, |ui, part| match part {
                    theme::SidebarPart::Footer => self.render_themed_sidebar_footer(ui),
                    theme::SidebarPart::Pages => {
                        if !modern_navigation {
                            ui.heading("Hebnix");
                            ui.add_space(10.0);
                            egui::ScrollArea::vertical().id_salt("theme_nav_scroll")
                                .auto_shrink([false, false])
                                .show(ui, |ui| crate::panel::followed(ui, |ui| self.render_themed_navigation(ui, p, true)));
                        }
                    }
                });
            }
            theme::ShellPart::Navigation(false) => {
                theme::toolbar(ui, |ui| {
                    if !modern_navigation {
                        self.render_themed_navigation(ui, p, false);
                        ui.add_space(8.0);
                    }
                    p.toolbar_actions(ui, |ui| {
                        self.render_action_button(ui);
                        crate::ui::toasts::render_bell(ui, &mut self.toast_view, &mut self.toasts);
                        self.render_network_button(ui);
                        ui.add(egui::Label::new(egui::RichText::new(&self.status_text)
                            .small().color(self.status_color)).wrap_mode(egui::TextWrapMode::Extend));
                    });
                });
            }
            theme::ShellPart::Content => self.render_themed_content(ui, p, modern_navigation),
        });
    }

    fn render_themed_content(&mut self, ui: &mut egui::Ui, presentation: &theme::Presentation, modern_navigation: bool) {
        if presentation.layout.show_page_heading && !matches!(self.tab, Tab::Workshop | Tab::Home) {
            theme::page_heading(ui, self.tab.label());
            ui.add_space(8.0);
        }
        self.render_current_page(ui, modern_navigation);
    }
}

pub(crate) mod network;

/// when the window's place is next noted; None before the startup restore
#[cfg(target_os = "linux")]
static NEXT_GEOMETRY_CHECK: std::sync::Mutex<Option<std::time::Instant>> =
    std::sync::Mutex::new(None);

/// Is Hebnix's own window focused? On Linux `foreground_window_is_ours` is a
/// constant false on Hyprland/KDE/niri, which made the "only from Hebnix or
/// Rocket League" hotkey restriction swallow every press made from Hebnix, so
/// the compositor is asked directly. Only called on a hotkey press.
fn own_window_focused() -> bool {
    // a compositor that can't be asked (GNOME) can't enforce the restriction
    #[cfg(target_os = "linux")]
    {
        !hebnix_sdk::process::can_query_focus() || winutil::hebnix_window_focused()
    }
    #[cfg(not(target_os = "linux"))]
    {
        winutil::foreground_window_is_ours()
    }
}
