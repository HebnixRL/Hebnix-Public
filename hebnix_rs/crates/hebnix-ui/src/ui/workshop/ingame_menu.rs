//! Page that turns on Rocket League's own Workshop menu on the
//! Epic build and fills it with maps from a local folder.
use super::lan_mutators::{self, SETTINGS};
use super::local_import::parse_workshop_vdf;
use super::steam_download::fetch_details;
use crate::messages::AppMsg;
use crate::patcher::goal_block::{self, Block};
use crate::patcher::live_cosmetics;
use crate::patcher::patch_queue::PATCHES;
use crate::patcher::workshop_menu::{self, WorkshopMap};
use crossbeam_channel::Sender;
use eframe::egui;
use std::fs;
use std::hash::{Hash, Hasher};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

/// Metadata written beside maps loaded into Hebnix's workshop folder.
pub(super) const META: &str = "hebnix.json";

fn status_job(cooked: &Path) -> Job {
    Job::Status(workshop_menu::status(cooked), crate::patcher::workshop_menu_ui::outdated(cooked))
}

enum Job {
    /// enabled, and whether the game holds an older menu build
    Status(Result<bool, String>, bool),
    Done(Result<String, String>),
}

#[derive(serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WebMenuAction {
    Enable { enabled: bool },
    Update,
    Rescan,
    TeamSize { value: usize },
    Bots { value: usize },
    Access { custom: bool, name: String, password: String },
    Mutator { index: usize, value: usize },
    GoalBlock { value: u8 },
    GoalMarker { value: bool },
    Reset,
}

#[derive(Default)]
pub struct InGameMenuState {
    folder: String,
    maps: Vec<WorkshopMap>,
    /// index of the map chosen in the list
    selected: usize,
    install: Option<PathBuf>,
    enabled: Option<Result<bool, String>>,
    outdated: bool,
    status: String,
    pending: Option<Receiver<Job>>,
    lan: LanHost,
}

/// Hebnix's own flags, as URL options after the settings. The game ignores them.

const BOTS: [&str; 5] = [
    "BotsNone",
    "BotsEasy",
    "BotsMedium",
    "BotsHard",
    "BotsUnfair",
];
/// Options after the game tags, as Rocket Plugin hosts with.
const LISTEN: &str = "?Playtest?NumPublicConnections=10?NumOpenPublicConnections=10?Lan?Listen";

/// LAN hosting from the Workshop menu. The host file (or its parked copy while
/// hosting is off) is the only copy of the settings and is parsed back on start.
/// Hosting is on when `always` is ticked, or `auto` is ticked and Hebnix is
/// connected to the multiplayer network.
#[derive(Default)]
struct LanHost {
    loaded: bool,
    override_credentials: bool,
    name: String,
    password: String,
    team_size: usize,
    bots: usize,
    /// chosen option of each game setting in `lan_mutators::SETTINGS`
    picks: Vec<usize>,
    /// tags no setting claims, comma separated, kept as written
    extra: String,
}

impl LanHost {
    fn load(&mut self, cooked: &Path) {
        self.loaded = true;
        let credentials = crate::patcher::workshop_host::read_lan_credentials(cooked);
        self.override_credentials = credentials.is_some();
        (self.name, self.password) = credentials.unwrap_or_default();
        let text = workshop_menu::read_host(cooked).unwrap_or_default();
        let tags = text.split('?').next().unwrap_or_default();
        (self.team_size, self.bots) = (3, 0);
        let mut rest = Vec::new();
        for tag in tags.split(',').map(str::trim).filter(|t| !t.is_empty()) {
            if let Some(n) = tag
                .strip_prefix("PlayerCount")
                .and_then(|n| n.parse::<usize>().ok())
            {
                self.team_size = (n / 2).clamp(1, 4);
            } else if let Some(i) = BOTS.iter().position(|b| *b == tag) {
                self.bots = i;
            } else {
                rest.push(tag);
            }
        }
        let (picks, extra) = lan_mutators::parse(rest.into_iter());
        self.picks = picks;
        self.extra = extra.join(",");
    }

    fn file_text(&self) -> String {
        let mut tags: Vec<String> = lan_mutators::travel_tags(&self.picks)
            .map(str::to_string)
            .chain(
                self.extra
                    .split(',')
                    .map(|t| t.trim().replace('?', ""))
                    .filter(|t| !t.is_empty()),
            )
            .collect();
        tags.push(BOTS[self.bots].to_string());
        tags.push(format!("PlayerCount{}", self.team_size * 2));
        format!("{}{LISTEN}", tags.join(","))
    }

    /// Save the settings read by the in-game Host LAN launch path. Heatseeker only exists
    /// in a hosted match, so while it is selected a normal pick of a map hosts as well.
    fn sync(&self, cooked: &Path) -> Result<bool, String> {
        let heatseeker = lan_mutators::heatseeker(&self.picks);
        workshop_menu::store_host(cooked, &self.file_text(), heatseeker, heatseeker)
    }
}

/// Rewrite the host settings on a connection change, whichever tab is showing, which
/// also clears the always/auto hosting older builds saved.
pub fn sync_lan(cooked: &Path, _connected: bool) {
    if !cooked.is_dir() {
        return;
    }
    let mut lan = LanHost::default();
    lan.load(cooked);
    // the map list tells the menu whether a plain pick hosts
    if let Ok(true) = lan.sync(cooked) {
        refresh_in_background(cooked);
    }
}

fn refresh_in_background(cooked: &Path) {
    let cooked = cooked.to_owned();
    std::thread::spawn(move || drop(refresh(&cooked)));
}

/// One request from the Workshop menus: a line they log through DevUtil.Log,
/// sent at once as a `HebnixWorkshop` Stats API event by the live cosmetics hook
/// (`live_cosmetics::game_mods`).
pub fn workshop_request(data: &serde_json::Value) {
    let text = data["text"].as_str().unwrap_or_default().trim();
    let tag = data["tag"].as_str().unwrap_or_default();
    tracing::info!("workshop request: {tag} {text}");
    match tag {
        "HBXSYNC" => queue_sync(text),
        "HBXDL" => queue_download(text),
        "HBXHOSTREQ" => queue_host(text),
        "HBXSEARCH" => queue_search(text),
        _ => {}
    }
}

/// the downloader's search box and when it last changed: the game sends it on every key typed
static SEARCH: std::sync::Mutex<Option<(String, std::time::Instant)>> = std::sync::Mutex::new(None);

fn queue_search(query: &str) {
    if let Ok(mut search) = SEARCH.lock() {
        *search = Some((query.to_string(), std::time::Instant::now()));
    }
}

/// what the game's downloader searched for, once the typing has stopped
pub fn take_search_request() -> Option<String> {
    let mut search = SEARCH.lock().ok()?;
    if search.as_ref()?.1.elapsed() < Duration::from_millis(600) {
        return None;
    }
    search.take().map(|(query, _)| query)
}

/// a search is still waiting for the typing to stop
pub fn search_waiting() -> bool {
    SEARCH.lock().is_ok_and(|search| search.is_some())
}

static SYNC: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// the LAN browser's sync button sends owner|server|map of the selected row; the
/// map title is what is kept for the multiplayer code to pick up
fn queue_sync(row: &str) {
    let title = row.trim().rsplit('|').next().unwrap_or_default().to_string();
    if let Ok(mut request) = SYNC.lock() {
        *request = Some(title);
    }
    crate::toast::report("slot-sync", "Syncing map slots...", None, false);
}

static DOWNLOADS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// the Workshop menu's downloader sends the catalogue id of each map picked
fn queue_download(id: &str) {
    let Ok(mut queue) = DOWNLOADS.lock() else {
        return;
    };
    if !id.is_empty() && !queue.iter().any(|queued| queued == id) {
        queue.push(id.to_string());
    }
}

static HOST: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
/// a host request is queued or being prepared
static HOST_BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// the Workshop list sends the path of a map it was asked to host; Hebnix
/// leases a LAN slot, puts the map in it and starts the match
fn queue_host(path: &str) {
    tracing::info!("lan host: request received");
    // a second press while one is getting ready would copy the map twice
    if HOST_BUSY.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    // shown from here so the card does not wait for Hebnix's next frame
    crate::toast::report("lan-host", "[Workshop] Getting the map ready to host...", Some(0.0), false);
    if let Ok(mut request) = HOST.lock() {
        *request = Some(path.to_string());
    }
}

/// the host request taken from `take_host_request` is finished
pub fn host_done() {
    HOST_BUSY.store(false, std::sync::atomic::Ordering::SeqCst);
}

/// the path of a map the game asked to host, once
pub fn take_host_request() -> Option<String> {
    HOST.lock().ok()?.take()
}

/// Put the map the in-game list asked to host into a leased LAN slot and queue
/// it to start. `path` comes from the game log, so it must be a listed map.
/// `advertised` are the slots online peers host in (`hosted::advertised`).
pub fn host_lan_path(cooked: &Path, path: &str, advertised: &[(usize, String)]) -> Result<String, String> {
    let maps = all_maps(cooked);
    let map = maps
        .iter()
        .find(|m| crate::patcher::game_path::for_game(&m.path) == path || m.path.to_string_lossy() == path)
        .ok_or("the game asked to host a map that is not in the Workshop folder")?;
    host_lan(cooked, map, advertised)?;
    Ok(map.title.clone())
}

/// catalogue ids picked in the game's downloader since the last call
pub fn take_download_requests() -> Vec<String> {
    DOWNLOADS
        .lock()
        .map(|mut queue| std::mem::take(&mut *queue))
        .unwrap_or_default()
}

/// the map title of a sync asked for in the game, once
pub fn take_sync_request() -> Option<String> {
    SYNC.lock().ok()?.take()
}

fn extension(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

fn files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .collect();
    files.sort();
    files
}

/// Map files in the folder and in each of its subfolders, the layout Steam
/// uses (one folder per workshop item, named by its id, with an optional .vdf).
fn scan(folder: &Path) -> Vec<WorkshopMap> {
    let mut dirs: Vec<PathBuf> = files(folder).into_iter().filter(|p| p.is_dir()).collect();
    dirs.insert(0, folder.to_path_buf());
    let mut maps = Vec::new();
    for dir in dirs {
        let files = files(&dir);
        let vdf = files
            .iter()
            .find(|p| extension(p) == "vdf")
            .and_then(|p| fs::read_to_string(p).ok())
            .and_then(|text| parse_workshop_vdf(&text).ok());
        let meta: serde_json::Value = fs::read_to_string(dir.join(META))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        let field = |key: &str| {
            meta.get(key)
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string()
        };
        let id = dir
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.parse::<u64>().ok());
        for path in files.iter().cloned() {
            if !matches!(extension(&path).as_str(), "udk" | "umap") {
                continue;
            }
            let stem = path.file_stem().unwrap_or_default().to_string_lossy();
            let vdf_field = |get: fn(&super::local_import::VdfItem) -> &String| {
                vdf.as_ref().map(|v| get(v).clone()).unwrap_or_default()
            };
            let pick = |a: String, b: String| if a.is_empty() { b } else { a };
            let title = pick(
                pick(field("title"), vdf_field(|v| &v.title)),
                stem.to_string(),
            );
            // non-Steam folders get a stable id from their path
            let id = id.unwrap_or_else(|| {
                let mut hash = std::collections::hash_map::DefaultHasher::new();
                path.hash(&mut hash);
                hash.finish() >> 11
            });
            maps.push(WorkshopMap {
                id,
                title,
                author: pick(field("author"), vdf_field(|v| &v.author)),
                description: pick(field("description"), vdf_field(|v| &v.description)),
                preview_url: field("preview_url"),
                path,
            });
        }
    }
    maps
}

/// A profile's display name, from its public xml page (no api key needed).
/// Lookups now and then fail for a moment, so retry with growing waits.
fn persona(steam_id: &str) -> Option<String> {
    [0, 1, 2, 4].into_iter().find_map(|wait| {
        std::thread::sleep(Duration::from_secs(wait));
        let response = ureq::get(&format!(
            "https://steamcommunity.com/profiles/{steam_id}/?xml=1"
        ))
        .timeout(Duration::from_secs(15))
        .call()
        .ok()?;
        let mut body = String::new();
        response
            .into_reader()
            .take(256 * 1024)
            .read_to_string(&mut body)
            .ok()?;
        persona_from_xml(&body)
    })
}

fn persona_from_xml(xml: &str) -> Option<String> {
    let name = xml
        .split("<steamID><![CDATA[")
        .nth(1)?
        .split("]]>")
        .next()?;
    (!name.trim().is_empty()).then(|| name.to_string())
}

/// Names found earlier, by SteamID64, so a failed lookup keeps the name.
const AUTHORS: &str = "WorkshopMenu.authors.json";

/// Fill in what the local files lack from the Steam workshop: the author
/// always, the title and description only when there was no vdf, and the
/// preview image the game downloads itself.
fn from_steam(maps: &mut [WorkshopMap], cooked: &Path) {
    let cache = cooked.join("Backups").join(AUTHORS);
    let mut authors: std::collections::HashMap<String, String> = fs::read_to_string(&cache)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    // maps from Hebnix's folder already carry everything. one request each, so a big
    // library goes eight at a time rather than one after the other
    let ids: Vec<String> = maps
        .iter()
        .filter(|m| m.preview_url.is_empty())
        .map(|m| m.id.to_string())
        .collect();
    let mut fetched = Vec::with_capacity(ids.len());
    for batch in ids.chunks(8) {
        std::thread::scope(|scope| {
            let jobs: Vec<_> = batch
                .iter()
                .map(|id| scope.spawn(|| fetch_details(id)))
                .collect();
            fetched.extend(
                jobs.into_iter()
                    .map(|job| job.join().ok().and_then(Result::ok)),
            );
        });
    }
    let mut fetched = fetched.into_iter();
    for map in maps.iter_mut().filter(|m| m.preview_url.is_empty()) {
        let Some(Some(details)) = fetched.next() else {
            continue;
        };
        if map.author.is_empty() {
            match persona(&details.creator) {
                Some(name) => {
                    authors.insert(details.creator.clone(), name.clone());
                    map.author = name;
                }
                None => map.author = authors.get(&details.creator).cloned().unwrap_or_default(),
            }
        }
        if map.path.file_stem().is_some_and(|s| *s == *map.title) {
            map.title = details.title;
        }
        if map.description.is_empty() {
            map.description = details.description;
        }
        // the game cannot decode some full-size uploads (a 1 MB png failed);
        // Steam's image CDN resizes and re-encodes to jpeg on request
        if !details.preview_url.is_empty() {
            map.preview_url = format!(
                "{}?imw=512&imh=512&ima=fit&impolicy=Letterbox",
                details.preview_url
            );
        }
    }
    if let Ok(text) = serde_json::to_string(&authors) {
        let _ = fs::write(&cache, text);
    }
}

/// The maps in the game's mods folder.
pub fn all_maps(cooked: &Path) -> Vec<WorkshopMap> {
    scan(&workshop_menu::maps_folder(cooked))
}

/// Make a map joinable over LAN: lease it a slot, hardlink (or copy) it in and
/// name the slot copy in the run file the game's host command loads. Each
/// step moves the `lan-host` card the log watcher put up.
fn host_lan(cooked: &Path, map: &WorkshopMap, advertised: &[(usize, String)]) -> Result<(), String> {
    const KEY: &str = "lan-host";
    let started = std::time::Instant::now();
    let step = |text: &str, fraction: f32| {
        tracing::info!("lan host: {text} at {} ms", started.elapsed().as_millis());
        crate::toast::report(KEY, &format!("[Workshop] {text}"), Some(fraction), false);
    };
    if !crate::patcher::workshop_host::ready(cooked) {
        return Err("Hebnix's in-game host command is not installed yet, let Hebnix finish setting up live features and try again".into());
    }
    if workshop_menu::read_host(cooked).is_none() {
        return Err(
            "LAN host settings are missing, open the in-game Workshop menu settings once".into(),
        );
    }
    step("Checking the map...", 0.05);
    let id = super::hosted::map_id(&map.path, |done| {
        crate::toast::report(KEY, "[Workshop] Checking the map...", Some(0.05 + done * 0.6), false);
    })
    .ok_or("could not read the map file")?;
    // a slot the game has loaded can't be overwritten, so lease another one
    let mut tried = advertised.to_vec();
    let copy = loop {
        step("Reserving a LAN slot...", 0.7);
        let slot = super::hosted::start_lease(&id, &tried)?;
        step(&format!("Linking the map into {slot}..."), 0.8);
        match crate::patcher::workshop_slots::host(cooked, &map.path, &map.title, &slot, KEY) {
            Ok(copy) => break copy,
            Err(error) if error.contains("in use by the game") => {
                let Some(number) = super::hosted::slot_number(&slot) else { return Err(error) };
                // the same slot handed back would loop forever
                if tried.iter().any(|(n, id)| *n == number && id.is_empty()) {
                    super::hosted::drop_lease_now();
                    return Err(error);
                }
                tracing::warn!("lan host: {error}, trying another slot");
                super::hosted::drop_lease_now();
                // an empty map id never matches, so start_lease avoids the slot
                tried.push((number, String::new()));
            }
            Err(error) => return Err(error),
        }
    };
    step("Starting the match...", 1.0);
    let host = workshop_menu::host_path(cooked);
    let text = format!(
        "{}?{}",
        crate::patcher::game_path::for_game(&copy),
        host.file_name().unwrap_or_default().to_string_lossy()
    );
    let run = crate::patcher::workshop_host::run_file(cooked);
    std::fs::write(&run, text).map_err(|e| format!("Could not write {}: {e}", run.display()))
}

/// Rebuild the list for an active Workshop loader.
/// Returns Ok(None) when the menu is not enabled.
pub fn refresh(cooked: &Path) -> Result<Option<usize>, String> {
    if !workshop_menu::status(cooked)? {
        return Ok(None);
    }
    let mut maps = all_maps(cooked);
    from_steam(&mut maps, cooked);
    workshop_menu::write_list(cooked, &maps)?;
    Ok(Some(maps.len()))
}

impl InGameMenuState {
    pub(super) fn web_snapshot(&mut self, cooked: &Path, lan_only: bool, ctx: &egui::Context) -> serde_json::Value {
        use serde_json::json;
        self.tick(cooked, ctx);
        if self.folder.is_empty() {
            self.folder = workshop_menu::maps_folder(cooked).to_string_lossy().into_owned();
            self.maps = all_maps(cooked);
        }
        if !self.lan.loaded { self.lan.load(cooked); }
        let rows: Vec<_> = SETTINGS.iter().enumerate().map(|(index, setting)| {
            let options: Vec<_> = setting.options.iter().map(|(label, _)| *label).collect();
            json!({ "index": index, "label": setting.label, "options": options, "pick": self.lan.picks[index] })
        }).collect();
        json!({
            "page": "workshop-menu", "rows": rows, "lanOnly": lan_only, "enabled": self.is_enabled(),
            "busy": self.busy(), "status": self.status, "error": self.enabled.as_ref().and_then(|result| result.as_ref().err()),
            "folder": self.folder,
            "count": self.maps.len(), "team": self.lan.team_size, "bots": self.lan.bots,
            "botChoices": BOTS.map(|label| label.trim_start_matches("Bots")),
            "custom": self.lan.override_credentials, "name": self.lan.name, "password": self.lan.password,
            "heatseeker": lan_mutators::heatseeker(&self.lan.picks),
            "goalBlock": { "pick": live_cosmetics::goal_block().index(), "options": Block::ALL.map(Block::label) },
            "goalMarker": live_cosmetics::goal_marker(),
            "goalBlockNeedsLive": !live_cosmetics::managed(),
            "extra": self.lan.extra, "offers": crate::patcher::workshop_lan_trial::offer_status(cooked),
            "freeplay": super::freeplay::current_session_origin() == super::freeplay::SessionOrigin::Freeplay,
        })
    }

    pub(super) fn web_action(&mut self, action: WebMenuAction, cooked: &Path, lan_only: bool, tx: &Sender<AppMsg>, ctx: &egui::Context) {
        if !self.lan.loaded { self.lan.load(cooked); }
        match action {
            WebMenuAction::Enable { enabled } if !lan_only && self.is_enabled().is_some() => self.start(ctx, cooked, enabled, tx),
            WebMenuAction::Update if !lan_only && !self.busy() && self.is_enabled() == Some(true) => {
                if !crate::messages::block_item_action_if_game_running(tx) {
                    let cooked = cooked.to_owned();
                    self.spawn(ctx, move || Job::Done(workshop_menu::upgrade_movie(&cooked)
                        .map(|()| "Workshop patch updated. Start Rocket League to use it.".into())));
                }
            }
            WebMenuAction::Rescan if !lan_only => self.maps = all_maps(cooked),
            WebMenuAction::Access { custom, name, password } => {
                self.lan.override_credentials = custom;
                self.lan.name = name.chars().take(32).collect();
                self.lan.password = password.chars().take(32).collect();
                let credentials = custom.then_some((self.lan.name.trim(), self.lan.password.as_str()));
                self.status = crate::patcher::workshop_host::store_lan_credentials(cooked, credentials)
                    .map(|()| "LAN match access saved. Host a new match to refresh the server listing.".into())
                    .unwrap_or_else(|error| error);
            }
            WebMenuAction::TeamSize { value } if (1..=4).contains(&value) => {
                self.lan.team_size = value;
                self.sync_web_lan(cooked);
            }
            WebMenuAction::Bots { value } if value < BOTS.len() => {
                self.lan.bots = value;
                self.sync_web_lan(cooked);
            }
            WebMenuAction::Mutator { index, value } if SETTINGS.get(index).is_some_and(|setting| value < setting.options.len()) => {
                self.lan.picks[index] = value;
                self.sync_web_lan(cooked);
            }
            WebMenuAction::GoalBlock { value } if usize::from(value) < Block::ALL.len() => {
                self.set_goal_block(ctx, cooked, Block::from_index(value));
            }
            WebMenuAction::GoalMarker { value } => self.set_goal_marker(cooked, value),
            WebMenuAction::Reset => {
                self.lan.picks.fill(0);
                self.lan.extra.clear();
                self.sync_web_lan(cooked);
            }
            _ => {}
        }
    }

    fn sync_web_lan(&mut self, cooked: &Path) {
        match self.lan.sync(cooked) {
            Err(error) => self.status = error,
            Ok(true) => refresh_in_background(cooked),
            Ok(false) => {}
        }
    }

    /// Choose the goals Heatseeker can't score in, and install the patch that does it if needed.
    fn set_goal_block(&mut self, ctx: &egui::Context, cooked: &Path, block: Block) {
        if let Err(error) = live_cosmetics::set_goal_block(cooked, block) {
            self.status = error;
            return;
        }
        self.status = "Goal block saved.".into();
        if block == Block::None || goal_block::enabled(cooked) || self.busy() {
            return;
        }
        if hebnix_sdk::process::is_rocket_league_running() {
            self.status = "Goal block saved. Close Rocket League, then press Update Workshop patch to install it.".into();
            return;
        }
        let cooked = cooked.to_owned();
        self.spawn(ctx, move || {
            let _turn = PATCHES.lock_as("Goal block");
            Job::Done(goal_block::enable(&cooked).map(|()| "Goal block installed.".into()))
        });
    }

    fn set_goal_marker(&mut self, cooked: &Path, on: bool) {
        self.status = match live_cosmetics::set_goal_marker(cooked, on) {
            Ok(()) => "Goal block saved.".into(),
            Err(error) => error,
        };
    }

    fn spawn(&mut self, ctx: &egui::Context, job: impl FnOnce() -> Job + Send + 'static) {
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(job());
            ctx.request_repaint();
        });
        self.pending = Some(rx);
    }

    fn poll(&mut self, cooked: &Path, ctx: &egui::Context) {
        let Some(rx) = &self.pending else { return };
        let job = match rx.try_recv() {
            Ok(job) => job,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Job::Done(Err("Workshop operation stopped unexpectedly. Check the Console before retrying.".into())),
        };
        self.pending = None;
        match job {
            Job::Status(enabled, outdated) => (self.enabled, self.outdated) = (Some(enabled), outdated),
            Job::Done(result) => {
                match &result {
                    Ok(message) => crate::toast::console(format!("[Workshop Menu] {message}")),
                    Err(error) => crate::toast::console(format!("[Workshop Menu] Failed: {error}")),
                }
                self.status = result.unwrap_or_else(|e| e);
                let cooked = cooked.to_path_buf();
                self.spawn(ctx, move || status_job(&cooked));
            }
        }
    }

    pub(super) fn tick(&mut self, cooked: &Path, ctx: &egui::Context) {
        let previous = self.install.clone();
        self.poll(previous.as_deref().unwrap_or(cooked), ctx);
        if self.pending.is_none()
            && (self.install.as_deref() != Some(cooked) || crate::patcher::workshop_menu_ui::take_installed())
        {
            // a re-check after an install keeps showing the last answer until it lands
            if self.install.as_deref() != Some(cooked) {
                self.install = Some(cooked.to_owned());
                self.enabled = None;
                self.folder.clear();
                self.lan.loaded = false;
            }
            let cooked = cooked.to_owned();
            self.spawn(ctx, move || status_job(&cooked));
        }
    }

    /// Whether the game holds an older build of the menu than this Hebnix ships.
    pub(super) fn is_outdated(&self) -> bool {
        self.outdated
    }

    /// Whether the menu is enabled, None while that is still being checked.
    pub(super) fn is_enabled(&self) -> Option<bool> {
        match &self.enabled {
            Some(Ok(on)) => Some(*on),
            _ => None,
        }
    }

    pub(super) fn busy(&self) -> bool {
        self.pending.is_some()
    }

    /// Patch the game to show the menu (or take it out again) and list the maps.
    pub(super) fn start(
        &mut self,
        ctx: &egui::Context,
        cooked: &Path,
        enable: bool,
        tx: &Sender<AppMsg>,
    ) {
        if self.busy() || crate::messages::block_item_action_if_game_running(tx) {
            return;
        }
        self.status = "Patching TAGame.upk...".into();
        crate::toast::console(if enable { "[Workshop Menu] Installing the in-game map menu (patches TAGame.upk)…" } else { "[Workshop Menu] Removing the in-game map menu…" });
        let (cooked, backups) = (cooked.to_path_buf(), cooked.join("Backups"));
        if enable {
            let folder = workshop_menu::maps_folder(&cooked);
            let mut maps = all_maps(&cooked);
            self.spawn(ctx, move || {
                from_steam(&mut maps, &cooked);
                let applied = workshop_menu::apply(&cooked, &backups, &folder, &maps);
                // Goal blocking comes with the menu. Its failure leaves the menu on.
                if applied.is_ok() {
                    let _turn = PATCHES.lock_as("Goal block");
                    if let Err(error) = goal_block::enable(&cooked) {
                        crate::toast::console(format!("[Workshop Menu] Goal block: {error}"));
                    }
                }
                Job::Done(applied)
            });
        } else {
            self.spawn(ctx, move || {
                let restored = workshop_menu::restore_from_dashboard(&cooked, &backups);
                if restored.is_ok() {
                    let _turn = PATCHES.lock_as("Goal block");
                    if let Err(error) = goal_block::release(&cooked) {
                        crate::toast::console(format!("[Workshop Menu] Goal block: {error}"));
                    }
                }
                Job::Done(restored)
            });
        }
    }

    /// `lan_only` drops the map list and the menu patch controls, leaving the LAN hosting settings.
    pub fn render(
        &mut self,
        ui: &mut egui::Ui,
        rl_path: &str,
        _connected: bool,
        lan_only: bool,
        tx: &Sender<AppMsg>,
    ) {
        let ctx = ui.ctx().clone();
        let cooked = Path::new(rl_path).join("TAGame").join("CookedPCConsole");
        self.tick(&cooked, &ctx);
        if self.folder.is_empty() {
            self.folder = workshop_menu::maps_folder(&cooked)
                .to_string_lossy()
                .into_owned();
            self.maps = all_maps(&cooked);
        }

        if !self.lan.loaded {
            self.lan.load(&cooked);
        }
        if super::freeplay::current_session_origin() == super::freeplay::SessionOrigin::Freeplay {
            ui.weak("The active practice session uses the Freeplay tab. LAN settings below apply to Workshop and LAN matches.");
        }
        let mut changed = false;
        let mut chosen_block = None;
        let mut chosen_marker = None;
        ui.columns(2, |columns| {
            let [left, right] = columns else { unreachable!() };
            egui::ScrollArea::vertical().id_salt("workshop_menu_controls").show(left, |ui| {
                if !lan_only {
                    crate::i18n::layout::bordered_panel(ui, |ui| {
                        ui.heading("In-game Workshop menu");
                        ui.label("Adds Workshop to Rocket League’s offline Play menu. Close Rocket League before changing it.");
                        let busy = self.busy();
                        let mut menu_on = self.is_enabled().unwrap_or(false);
                        if ui.add_enabled(!busy && self.is_enabled().is_some(), egui::Checkbox::new(&mut menu_on, "Enable in-game menu")).changed() {
                            self.start(&ctx, &cooked, menu_on, tx);
                        }
                        if ui.add_enabled(!busy && self.is_enabled() == Some(true), egui::Button::new("Update Workshop patch"))
                            .on_hover_text("Close Rocket League before updating the in-game menu patch.")
                            .clicked() && !crate::messages::block_item_action_if_game_running(tx) {
                            let cooked = cooked.clone();
                            self.spawn(&ctx, move || Job::Done(workshop_menu::upgrade_movie(&cooked)
                                .map(|()| "Workshop patch updated. Start Rocket League to use it.".into())));
                        }
                        if let Some(Err(error)) = &self.enabled {
                            ui.label(error);
                        }
                        if busy {
                            ui.spinner();
                        }
                        if !self.status.is_empty() {
                            ui.label(&self.status);
                        }
                    });
                    ui.add_space(8.0);
                    crate::i18n::layout::bordered_panel(ui, |ui| {
                        ui.heading("Map downloader");
                        ui.weak("Press L3 in the Workshop menu to browse maps.");
                    });
                    ui.add_space(8.0);
                    crate::i18n::layout::bordered_panel(ui, |ui| {
                        ui.heading("Local maps");
                        ui.label(&self.folder);
                        if ui.button("Rescan").clicked() {
                            self.maps = all_maps(&cooked);
                        }
                        ui.label(format!("{} maps found.", self.maps.len()));
                    });
                    ui.add_space(8.0);
                }
                crate::i18n::layout::bordered_panel(ui, |ui| {
                    ui.heading("LAN match");
                    ui.label("Used when you host a map from the in-game Workshop menu.");
                    let lan = &mut self.lan;
            ui.horizontal(|ui| {
                ui.label("Team size");
                egui::ComboBox::from_id_salt("workshop_lan_team_size")
                    .selected_text(format!("{0}v{0}", lan.team_size))
                    .show_ui(ui, |ui| {
                        for n in 1..=4 {
                            changed |= ui.selectable_value(&mut lan.team_size, n, format!("{n}v{n}")).changed();
                        }
                    });
                ui.label("Bots");
                egui::ComboBox::from_id_salt("workshop_lan_bots")
                    .selected_text(BOTS[lan.bots].trim_start_matches("Bots"))
                    .show_ui(ui, |ui| {
                        for (i, bots) in BOTS.iter().enumerate() {
                            changed |= ui.selectable_value(&mut lan.bots, i, bots.trim_start_matches("Bots")).changed();
                        }
                    });
            });
                    for line in crate::patcher::workshop_lan_trial::offer_status(&cooked) {
                        ui.label(format!("Peer map: {line}"));
                    }
                });
                ui.add_space(8.0);
                crate::i18n::layout::bordered_panel(ui, |ui| {
                    ui.heading("LAN match access");
                    let lan = &mut self.lan;
                    ui.checkbox(&mut lan.override_credentials, "Use custom LAN credentials");
                    ui.add_enabled_ui(lan.override_credentials, |ui| {
                        ui.label("Match name");
                        ui.add(egui::TextEdit::singleline(&mut lan.name).char_limit(32).hint_text("Game default"));
                        ui.label("Password");
                        ui.add(egui::TextEdit::singleline(&mut lan.password).char_limit(32).password(true).hint_text("No password"));
                    });
                    if ui.button("Save LAN match access").clicked() {
                        let credentials = lan.override_credentials.then_some((lan.name.trim(), lan.password.as_str()));
                        let result = crate::patcher::workshop_host::store_lan_credentials(&cooked, credentials);
                        self.status = result.map(|()| "LAN match access saved. Host a new match to refresh the server listing.".into())
                            .unwrap_or_else(|error| error);
                    }
                });
            });
            crate::i18n::layout::bordered_panel(right, |ui| {
                ui.heading("LAN Mutators");
                egui::ScrollArea::vertical().id_salt("workshop_game_settings").show(ui, |ui| {
                    let lan = &mut self.lan;
                ui.weak("These settings are used when hosting a LAN match. Heatseeker needs two Soccar goals.");
                if lan_only && !self.status.is_empty() {
                    ui.label(&self.status);
                }
                changed |= lan_mutators::render_picks(ui, "workshop_lan_settings", &mut lan.picks, |_| true);
                if !lan.extra.is_empty() {
                    ui.label(format!("Other tags kept: {}", lan.extra));
                }
                if ui.button("Reset to defaults").clicked() {
                    lan.picks = vec![0; SETTINGS.len()];
                    lan.extra.clear();
                    changed = true;
                }
                if lan_mutators::heatseeker(&lan.picks) {
                    ui.separator();
                    ui.weak("While Heatseeker is selected, a normal pick of a map hosts it as a LAN match too.");
                    let current = live_cosmetics::goal_block();
                    let mut chosen = current;
                    ui.horizontal(|ui| {
                        ui.label("Block goal");
                        egui::ComboBox::from_id_salt("workshop-goal-block")
                            .selected_text(current.label())
                            .show_ui(ui, |ui| {
                                for block in Block::ALL {
                                    ui.selectable_value(&mut chosen, block, block.label());
                                }
                            });
                    });
                    ui.weak("A blocked goal acts like the backboard: the ball bounces out, then goes for the other net. Only applies when you host.");
                    if !live_cosmetics::managed() {
                        ui.weak("Turn on Live Cosmetics for goal blocking to work.");
                    }
                    if chosen != current {
                        chosen_block = Some(chosen);
                    }
                    let mut marker = live_cosmetics::goal_marker();
                    if ui.checkbox(&mut marker, goal_block::MARKER_LABEL).changed() {
                        chosen_marker = Some(marker);
                    }
                }
                });
            });
        });
        if let Some(on) = chosen_marker {
            self.set_goal_marker(&cooked, on);
        }
        if let Some(block) = chosen_block {
            self.set_goal_block(&ctx, &cooked, block);
        }
        let lan = &mut self.lan;
        if changed {
            match lan.sync(&cooked) {
                Err(e) => self.status = e,
                Ok(true) => refresh_in_background(&cooked),
                Ok(false) => {}
            }
        }
    }
}
