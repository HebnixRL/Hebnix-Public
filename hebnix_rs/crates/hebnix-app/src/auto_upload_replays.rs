use crate::config::{ReplayUploadCfg, RlLaunchCfg, RlLaunchMode};
use crate::messages::AppMsg;
use crossbeam_channel::Sender;
use eframe::egui;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const HISTORY_FILE: &str = "replay_upload_history.json";
const MAX_REPLAY_BYTES: u64 = 100 * 1024 * 1024;
const RETRY_INTERVAL: Duration = Duration::from_secs(15);
/// How long to keep checking for a match's replay once the match is over.
const MATCH_TIMEOUT: Duration = Duration::from_secs(180);
const HISTORY_JOB: &str = "__replay_history_check__";
const FIFTYFIFTY_URL: &str = "https://fiftyfifty.comet1310.co.uk";
/// Wait before the first retry of a failed upload; doubled for each further one.
const UPLOAD_RETRY: Duration = Duration::from_secs(60);
const MAX_UPLOAD_ATTEMPTS: u32 = 5;

pub use crate::msg_types::{
    UploadFailure, UploadHistoryEntry, UploadResult, UploadRetry, UploadSite,
};

const SITES: [UploadSite; 2] = [UploadSite::Ballchasing, UploadSite::Fiftyfifty];

fn site_name(site: UploadSite) -> &'static str {
    match site {
        UploadSite::Ballchasing => "ballchasing",
        UploadSite::Fiftyfifty => "fiftyfifty",
    }
}

fn site_enabled(site: UploadSite, config: &ReplayUploadCfg) -> bool {
    match site {
        UploadSite::Ballchasing => config.upload_enabled,
        UploadSite::Fiftyfifty => config.fiftyfifty_enabled,
    }
}

fn disable_site(site: UploadSite, config: &mut ReplayUploadCfg) {
    match site {
        UploadSite::Ballchasing => config.upload_enabled = false,
        UploadSite::Fiftyfifty => config.fiftyfifty_enabled = false,
    }
}

/// The API key and group a site is used with.
fn site_account(site: UploadSite, config: &ReplayUploadCfg) -> (&str, &str) {
    match site {
        UploadSite::Ballchasing => (config.api_key.trim(), config.group_id.trim()),
        UploadSite::Fiftyfifty => (
            config.fiftyfifty_api_key.trim(),
            config.fiftyfifty_group_id.trim(),
        ),
    }
}

fn uploaded_to(site: UploadSite, entry: &UploadHistoryEntry) -> bool {
    match site {
        UploadSite::Ballchasing => !entry.replay_id.is_empty(),
        UploadSite::Fiftyfifty => !entry.fiftyfifty_id.is_empty(),
    }
}

/// A site that refuses every upload with this key and group.
struct Hold {
    key: String,
    group: String,
    message: String,
    /// None until the user changes the key or group, or checks by hand.
    until: Option<Instant>,
}

#[derive(Debug, Clone)]
struct TrackedMatch {
    match_guid: String,
}

#[derive(Clone)]
struct QueuedMatch {
    guid: String,
    /// None while the match is still being played. Its replay can't exist
    /// yet, and each HebnixMatchHistory request makes the game stall for
    /// 50-100+ ms, so a live match is never checked. The timeout starts
    /// when the match ends (see `match_over`).
    deadline: Option<Instant>,
    /// Set while waiting to retry a failed upload.
    not_before: Option<Instant>,
    upload_attempts: u32,
}

impl QueuedMatch {
    fn new(guid: String) -> Self {
        Self {
            guid,
            deadline: None,
            not_before: None,
            upload_attempts: 0,
        }
    }

    fn ready(&self) -> bool {
        self.deadline.is_some() && self.not_before.is_none_or(|at| Instant::now() >= at)
    }

    fn expired(&self) -> bool {
        self.deadline.is_some_and(|deadline| Instant::now() >= deadline)
    }
}

pub struct AutoUploadReplays {
    base_dir: PathBuf,
    running: bool,
    pending: HashSet<String>,
    history: Vec<UploadHistoryEntry>,
    status: String,
    generation: Arc<AtomicU64>,
    retry_at: Option<Instant>,
    /// GUID of the queued match the running check is for.
    checking_match: Option<String>,
    seen_matches: HashSet<String>,
    queued: VecDeque<QueuedMatch>,
    watch_start: SystemTime,
    active_config: Option<ReplayUploadCfg>,
    holds: HashMap<UploadSite, Hold>,
    refresh_client: Option<Arc<hebnix_sdk::stats::WsStatsClient>>,
    /// Matches tagged for bot detection: their replay is always saved to this
    /// computer, through the same queue as every other match.
    tagged: HashSet<String>,
    /// GUID of the live match, while one is being played.
    current_guid: Option<String>,
}

/// What tagging the live match did.
pub enum Tagged {
    /// Its replay is already on this computer.
    Ready(UploadHistoryEntry),
    /// Its replay will be saved when the match is over.
    Queued,
}

impl AutoUploadReplays {
    pub fn new(base_dir: &Path) -> Self {
        let history = std::fs::read(base_dir.join(HISTORY_FILE))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self {
            base_dir: base_dir.to_path_buf(),
            running: false,
            pending: HashSet::new(),
            history,
            status: "Disabled".into(),
            generation: Arc::new(AtomicU64::new(0)),
            retry_at: None,
            checking_match: None,
            seen_matches: HashSet::new(),
            queued: VecDeque::new(),
            watch_start: SystemTime::now(),
            active_config: None,
            holds: HashMap::new(),
            refresh_client: None,
            tagged: HashSet::new(),
            current_guid: None,
        }
    }
    pub fn running(&self) -> bool {
        self.running
    }
    pub fn with_refresh_client(mut self, client: Arc<hebnix_sdk::stats::WsStatsClient>) -> Self {
        self.refresh_client = Some(client);
        self
    }
    pub fn sync(&mut self, enabled: bool, _game_running: bool, _capture_enabled: bool) {
        if enabled {
            if !self.running {
                self.running = true;
                self.retry_at = None;
                self.status = "Waiting for a live match".into();
            }
        } else if self.running {
            self.stop();
        } else {
            self.status = "Disabled".into();
        }
    }
    pub fn stop(&mut self) {
        self.running = false;
        self.pending.clear();
        self.tagged.clear();
        self.checking_match = None;
        self.retry_at = None;
        self.generation.fetch_add(1, Ordering::AcqRel);
        self.status = "Disabled".into();
    }

    /// Tag the live match for bot detection. Matches already queued by normal
    /// tracking are reused, so a tagged match is downloaded once.
    pub fn tag_current(&mut self) -> Option<Tagged> {
        if !self.running {
            return None;
        }
        let guid = self.current_guid.clone()?;
        if let Some(done) = self.history.iter().find(|done| {
            match_guid(&done.match_guid).as_ref() == Some(&guid)
                && !done.local_path.is_empty()
                && Path::new(&done.local_path).is_file()
        }) {
            return Some(Tagged::Ready(done.clone()));
        }
        self.tagged.insert(guid.clone());
        if !self.queued.iter().any(|queued| queued.guid == guid) {
            self.seen_matches.insert(guid.clone());
            self.queued.push_back(QueuedMatch::new(guid));
        }
        self.retry_at = None;
        Some(Tagged::Queued)
    }

    pub fn track_match(&mut self, guid: Option<&str>) {
        if let Some(guid) = guid.and_then(match_guid) {
            self.current_guid = Some(guid);
        }
        if self.running
            && let Some(guid) = guid.and_then(match_guid)
            && self.seen_matches.insert(guid.clone())
        {
            if self.queued.is_empty() {
                self.retry_at = None;
            }
            self.queued.push_back(QueuedMatch::new(guid));
        }
    }

    /// The match ended or was left (or the game closed): its replay can now
    /// be looked for, for up to MATCH_TIMEOUT.
    pub fn match_over(&mut self) {
        self.current_guid = None;
        let mut started = false;
        for queued in self.queued.iter_mut().filter(|queued| queued.deadline.is_none()) {
            queued.deadline = Some(Instant::now() + MATCH_TIMEOUT);
            started = true;
        }
        if started {
            self.retry_at = None;
        }
    }

    /// The settings without the sites that can't take uploads now, and why not.
    fn usable_sites(&self, config: &ReplayUploadCfg) -> (ReplayUploadCfg, Vec<(UploadSite, String)>) {
        let mut usable = config.clone();
        let mut skipped = Vec::new();
        for site in SITES.into_iter().filter(|site| site_enabled(*site, config)) {
            let (key, group) = site_account(site, config);
            let reason = if key.is_empty() {
                Some("enter an API key".to_string())
            } else {
                self.holds
                    .get(&site)
                    .filter(|hold| {
                        hold.key == key
                            && hold.group == group
                            && hold.until.is_none_or(|until| until > Instant::now())
                    })
                    .map(|hold| hold.message.clone())
            };
            if let Some(reason) = reason {
                disable_site(site, &mut usable);
                skipped.push((site, not_uploaded(site, &reason)));
            }
        }
        (usable, skipped)
    }

    pub fn check(
        &mut self,
        config: &ReplayUploadCfg,
        game_path: &Path,
        launch: &RlLaunchCfg,
        tx: Sender<AppMsg>,
        ctx: egui::Context,
        force: bool,
    ) {
        if !self.running || !self.pending.is_empty() {
            return;
        }
        let now = Instant::now();
        let before = self.queued.len();
        self.queued
            .retain(|queued| queued.deadline.is_none_or(|deadline| deadline > now));
        if self.queued.is_empty() && !force {
            if before != 0 {
                let skipped = self.usable_sites(config).1;
                self.status = if skipped.is_empty() {
                    "Replay check timed out".into()
                } else {
                    join_messages(&skipped)
                };
            }
            return;
        }
        // Matches still being played wait for match_over(); asking the game
        // for its match history mid-match stalls it and can't find the replay.
        if !force && !self.queued.iter().any(QueuedMatch::ready) {
            if let Some(at) = self
                .queued
                .iter()
                .filter(|queued| queued.deadline.is_some())
                .filter_map(|queued| queued.not_before)
                .min()
            {
                // Keep the status that says why the upload is being retried.
                ctx.request_repaint_after(at.saturating_duration_since(now));
                return;
            }
            self.status = "Waiting for the match to end".into();
            return;
        }
        if let Some(deadline) = self.queued.iter().filter_map(|queued| queued.deadline).min() {
            ctx.request_repaint_after(deadline.saturating_duration_since(now));
        }
        if !force
            && let Some(delay) = self
                .retry_at
                .and_then(|at| at.checked_duration_since(Instant::now()))
            && !delay.is_zero()
        {
            ctx.request_repaint_after(delay);
            return;
        }
        self.retry_at = Some(Instant::now() + RETRY_INTERVAL);
        ctx.request_repaint_after(RETRY_INTERVAL);
        if !hebnix_sdk::process::is_rocket_league_running() {
            self.status = "Waiting for Rocket League to resume replay checks".into();
            return;
        }
        if force {
            // Checking by hand is also how a refused key or group is tried again.
            self.holds.retain(|_, hold| hold.until.is_some());
        }
        let (usable, skipped) = self.usable_sites(config);
        let config = &usable;
        // A tagged match is saved to this computer whatever the save setting is.
        let tagged_waiting = self
            .queued
            .iter()
            .any(|queued| self.tagged.contains(&queued.guid));
        let local_dir = if config.save_locally || tagged_waiting {
            match configured_replay_directory(config, game_path, launch) {
                Ok(path) => Some(path),
                Err(error) => {
                    self.status = error;
                    return;
                }
            }
        } else {
            None
        };
        if local_dir.is_none() && !SITES.iter().any(|site| site_enabled(*site, config)) {
            self.status = join_messages(&skipped);
            return;
        }
        let original_count = self.queued.len();
        let tagged = &self.tagged;
        let history = &self.history;
        self.queued.retain(|queued| {
            let config = config_for(config, tagged.contains(&queued.guid));
            !history.iter().any(|done| {
                match_guid(&done.match_guid).as_ref() == Some(&queued.guid)
                    && completed(done, &config, local_dir.as_deref())
            })
        });
        if self.queued.is_empty() && !force {
            if original_count != 0 {
                self.status = "Waiting for a live match".into();
            }
            return;
        }
        let target = self.queued.iter().find(|queued| queued.ready()).cloned();
        let job_id = format!("{HISTORY_JOB}{}", self.generation.load(Ordering::Acquire));
        self.pending.insert(job_id.clone());
        self.checking_match = target.as_ref().map(|queued| queued.guid.clone());
        self.status = target.as_ref().map_or_else(
            || "Checking replay history".into(),
            |queued| format!("Checking match {} · {} queued", queued.guid, self.queued.len()),
        );
        let game_path = game_path.to_path_buf();
        let watch_start = self.watch_start;
        let source_directory = configured_replay_directory(config, &game_path, launch).ok();
        let game_replays = replay_directory(&game_path, launch).ok();
        let config = config_for(
            config,
            target
                .as_ref()
                .is_some_and(|queued| self.tagged.contains(&queued.guid)),
        );
        self.active_config = Some(config.clone());
        let history = self.history.clone();
        let generation = Arc::clone(&self.generation);
        let expected_generation = generation.load(Ordering::Acquire);
        let worker_id = job_id.clone();
        // The local Stats API bridge dispatches through the existing game
        // session. It never opens a second PsyNet connection.
        let requested = self.refresh_client.as_ref().is_some_and(|client| {
            client.connected()
                && client
                    .send_command(hebnix_sdk::stats::WsCommand::new("HebnixMatchHistory"))
                    .is_ok()
        });
        let spawn = std::thread::Builder::new()
            .name("replay-direct-delivery".into())
            .spawn(move || {
                if requested {
                    // Give the asynchronous history RPC time to complete.
                    for _ in 0..30 {
                        if generation.load(Ordering::Acquire) != expected_generation {
                            return;
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
                let local = || {
                    recover_local(
                        &config,
                        local_dir.clone(),
                        source_directory.as_deref(),
                        game_replays.as_deref(),
                        watch_start,
                        None,
                        &history,
                        &skipped,
                        Arc::clone(&generation),
                        expected_generation,
                    )
                };
                let result = recover_next(
                    &config,
                    &game_path,
                    local_dir.clone(),
                    &history,
                    &skipped,
                    target.as_ref(),
                    watch_start
                        .duration_since(UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_secs() as i64,
                    Arc::clone(&generation),
                    expected_generation,
                );
                let result = match result {
                    Ok(Some(delivery)) => Ok(Some(delivery)),
                    other if target.is_some() => other,
                    Ok(None) => Ok(None),
                    other => match local() {
                        Ok(None) => other,
                        result => result,
                    },
                };
                let (result, failures) = match result {
                    Ok(Some(delivery)) => (Ok(Some(delivery.entry)), delivery.failures),
                    Ok(None) => (Ok(None), Vec::new()),
                    Err(error) => (Err(error), Vec::new()),
                };
                let _ = tx.send(AppMsg::ReplayUploadFinished(UploadResult {
                    match_guid: worker_id,
                    result,
                    failures,
                }));
                ctx.request_repaint();
            });
        if let Err(error) = spawn {
            self.pending.remove(&job_id);
            self.checking_match = None;
            self.status = format!("Could not start replay worker: {error}");
        }
    }
    /// Returns the entry of a tagged match once its replay is on this computer.
    pub fn finish_upload(&mut self, result: UploadResult) -> Option<UploadHistoryEntry> {
        if !self.pending.remove(&result.match_guid) {
            return None;
        }
        let mut tagged_ready = None;
        // Rotate after the worker finishes so matches that arrived during the
        // check also get a turn before this GUID is retried.
        if let Some(guid) = self.checking_match.take()
            && let Some(at) = self.queued.iter().position(|queued| queued.guid == guid)
            && let Some(checked) = self.queued.remove(at)
        {
            self.queued.push_back(checked);
        }
        self.retry_at = Some(Instant::now() + RETRY_INTERVAL);
        match result.result {
            Ok(Some(entry)) => {
                self.status = format!("{} · replay {}", replay_outcome(&entry), entry.match_guid);
                if !entry.warning.is_empty() {
                    self.status
                        .push_str(&format!(" · {}", entry.warning.replace('\n', " · ")));
                }
                self.history
                    .retain(|item| item.match_guid != entry.match_guid);
                let mut config = self.active_config.clone().unwrap_or_default();
                let mut retry = false;
                for failure in result.failures {
                    if let UploadRetry::Blocked(wait) = failure.retry {
                        let (key, group) = site_account(failure.site, &config);
                        let hold = Hold {
                            key: key.into(),
                            group: group.into(),
                            message: failure.message,
                            until: wait.map(|wait| Instant::now() + wait),
                        };
                        self.holds.insert(failure.site, hold);
                    }
                    if failure.retry == UploadRetry::Later {
                        retry = true;
                    } else {
                        // This site is done with the replay, one way or the other.
                        disable_site(failure.site, &mut config);
                    }
                }
                let delivered = completed(&entry, &config, Path::new(&entry.local_path).parent());
                let guid = entry.match_guid.clone();
                if !entry.local_path.is_empty() && self.tagged.remove(&guid) {
                    tagged_ready = Some(entry.clone());
                }
                self.history.insert(0, entry);
                // The UI is limited to 20 rows, but the deduplication ledger persists.
                if let Err(error) = self.save_history() {
                    self.status
                        .push_str(&format!(" · Could not save replay history: {error}"));
                }
                if delivered {
                    self.queued.retain(|queued| queued.guid != guid);
                    self.retry_at = None;
                } else if retry
                    && let Some(at) = self.queued.iter().position(|queued| queued.guid == guid)
                {
                    let queued = &mut self.queued[at];
                    queued.upload_attempts += 1;
                    if queued.upload_attempts < MAX_UPLOAD_ATTEMPTS {
                        let wait = UPLOAD_RETRY * (1 << (queued.upload_attempts - 1));
                        let next = Instant::now() + wait;
                        queued.not_before = Some(next);
                        queued.deadline = Some(next + MATCH_TIMEOUT);
                        self.status
                            .push_str(&format!(" · Trying again in {} min", wait.as_secs() / 60));
                    } else {
                        self.queued.remove(at);
                        self.status.push_str(" · Gave up after several attempts");
                    }
                }
            }
            Ok(None) => {
                self.status = if self.queued.is_empty() {
                    "Up to date · waiting for a live match".into()
                } else {
                    format!(
                        "{} match(es) queued · retrying automatically",
                        self.queued.len()
                    )
                };
            }
            Err(error) => {
                self.status = if self.queued.is_empty() {
                    error
                } else {
                    format!(
                        "{error} · {} queued, retrying automatically",
                        self.queued.len()
                    )
                };
            }
        }
        tagged_ready
    }
    fn save_history(&self) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(&self.history).map_err(|e| e.to_string())?;
        let temporary = self.base_dir.join("replay_upload_history.tmp");
        std::fs::write(&temporary, bytes).map_err(|e| e.to_string())?;
        // Windows rename cannot replace an existing file; MoveFileExW can.
        replace_file(&temporary, &self.base_dir.join(HISTORY_FILE))
    }
    pub(crate) fn web_status(&self) -> (&str, bool) {
        (&self.status, !self.pending.is_empty())
    }

    pub(crate) fn recent_history(&self) -> impl Iterator<Item = &UploadHistoryEntry> {
        self.history.iter().take(20)
    }

    pub fn show_status(&self, ui: &mut egui::Ui) {
        ui.label("Saves and uploads replays from finished matches.");
        ui.small("Each live match is checked in match history for up to three minutes from detection.");
        ui.add_space(8.0);
        ui.label(&self.status);
        if !self.pending.is_empty() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Checking or delivering replay");
            });
        }
    }
    pub fn show_history(&self, ui: &mut egui::Ui) {
        ui.heading("Last 20 Replays");
        ui.separator();
        if self.history.is_empty() {
            ui.label("No replays saved or uploaded yet.");
            return;
        }
        egui::ScrollArea::vertical()
            .id_salt("replay_upload_history")
            .show(ui, |ui| crate::panel::followed(ui, |ui| {
                for entry in self.history.iter().take(20) {
                    ui.horizontal_wrapped(|ui| {
                        ui.monospace(&entry.match_guid);
                        ui.label(replay_outcome(entry));
                        if !entry.location.is_empty() {
                            ui.hyperlink_to("Open on ballchasing.com", &entry.location);
                        }
                        if !entry.fiftyfifty_location.is_empty() {
                            ui.hyperlink_to("Open on fiftyfifty", &entry.fiftyfifty_location);
                        }
                    });
                    if !entry.title.is_empty() {
                        ui.label(&entry.title);
                    }
                    if !entry.warning.is_empty() {
                        ui.colored_label(egui::Color32::YELLOW, &entry.warning);
                    }
                    ui.separator();
                }
            }));
    }
}

#[cfg(target_os = "linux")]
fn replace_file(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::rename(from, to).map_err(|e| e.to_string())
}

#[cfg(target_os = "windows")]
fn replace_file(from: &Path, to: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Storage::FileSystem::{
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    };
    let from: Vec<u16> = from.as_os_str().encode_wide().chain(Some(0)).collect();
    let to: Vec<u16> = to.as_os_str().encode_wide().chain(Some(0)).collect();
    unsafe {
        MoveFileExW(
            windows::core::PCWSTR(from.as_ptr()),
            windows::core::PCWSTR(to.as_ptr()),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    }
    .map_err(|e| e.to_string())
}

/// The settings a match is delivered with: tagged matches are always saved locally.
fn config_for(config: &ReplayUploadCfg, tagged: bool) -> ReplayUploadCfg {
    let mut config = config.clone();
    if tagged {
        config.save_locally = true;
    }
    config
}

fn completed(
    entry: &UploadHistoryEntry,
    config: &ReplayUploadCfg,
    local_dir: Option<&Path>,
) -> bool {
    SITES
        .iter()
        .all(|site| !site_enabled(*site, config) || uploaded_to(*site, entry))
        && (!config.save_locally
            || (!entry.local_path.is_empty()
                && Path::new(&entry.local_path).is_file()
                && local_dir.is_some_and(|dir| Path::new(&entry.local_path).parent() == Some(dir))))
}

fn next_match<'a>(
    value: &'a Value,
    config: &ReplayUploadCfg,
    local_dir: Option<&Path>,
    history: &[UploadHistoryEntry],
    target: Option<&str>,
    capture_since: i64,
) -> Option<&'a Value> {
    let player = value["LocalPlayerID"].as_str().filter(|p| !p.is_empty())?;
    value
        .get("Matches")?
        .as_array()?
        .iter()
        .filter(|entry| {
            let Some(guid) = entry["Match"]["MatchGUID"].as_str().and_then(match_guid) else {
                return false;
            };
            let eligible = match target {
                Some(target) => guid == target,
                None => entry["Match"]["RecordStartTimestamp"]
                    .as_i64()
                    .is_some_and(|timestamp| timestamp >= capture_since),
            };
            eligible
                && entry["ReplayUrl"]
                    .as_str()
                    .is_some_and(|url| !url.is_empty())
                && participated(entry, player)
                && !history.iter().any(|done| {
                    normalize_guid(&done.match_guid) == guid && completed(done, config, local_dir)
                })
        })
        .max_by_key(|entry| entry["Match"]["RecordStartTimestamp"].as_i64().unwrap_or(0))
}

fn participated(entry: &Value, player: &str) -> bool {
    entry["Match"]["Players"].as_array().is_some_and(|players| {
        players.iter().any(|p| {
            p["PlayerID"].as_str() == Some(player)
                && matches!(p["LastTeam"].as_i64(), Some(0 | 1))
                && p["SecondsPlayed"]
                    .as_f64()
                    .is_some_and(|seconds| seconds > 0.0)
        })
    })
}

fn recover_next(
    config: &ReplayUploadCfg,
    game_path: &Path,
    local_dir: Option<PathBuf>,
    history: &[UploadHistoryEntry],
    skipped: &[(UploadSite, String)],
    target: Option<&QueuedMatch>,
    capture_since: i64,
    generation: Arc<AtomicU64>,
    expected_generation: u64,
) -> Result<Option<Delivery>, String> {
    if generation.load(Ordering::Acquire) != expected_generation {
        return Err("Stopped".into());
    }
    if target.is_some_and(QueuedMatch::expired) {
        return Ok(None);
    }
    let response = crate::replay_source::match_history(game_path, None)?;
    let Some(entry) = next_match(
        &response,
        config,
        local_dir.as_deref(),
        history,
        target.map(|queued| queued.guid.as_str()),
        capture_since,
    ) else {
        return Ok(None);
    };
    if target.is_some_and(QueuedMatch::expired) {
        return Ok(None);
    }
    let guid = entry["Match"]["MatchGUID"]
        .as_str()
        .and_then(match_guid)
        .ok_or("Replay has no match GUID")?;
    let job = UploadJob {
        previous: history
            .iter()
            .find(|done| normalize_guid(&done.match_guid) == guid)
            .cloned(),
        tracked: TrackedMatch { match_guid: guid },
        config: config.clone(),
        skipped: skipped.to_vec(),
        local_dir,
        generation,
        expected_generation,
    };
    let title = render_replay_title(config.naming_template.trim(), entry);
    let mut result = download_and_upload(
        &job,
        entry["ReplayUrl"]
            .as_str()
            .ok_or("Replay has no download URL")?,
        &title,
    )?;
    result.entry.recorded_at = entry["Match"]["RecordStartTimestamp"].as_i64().unwrap_or(0);
    result.entry.player_id = response["LocalPlayerID"].as_str().unwrap_or("").to_owned();
    Ok(Some(result))
}

fn recover_local(
    config: &ReplayUploadCfg,
    local_dir: Option<PathBuf>,
    source_directory: Option<&Path>,
    game_replays: Option<&Path>,
    since: SystemTime,
    target: Option<&str>,
    history: &[UploadHistoryEntry],
    skipped: &[(UploadSite, String)],
    generation: Arc<AtomicU64>,
    expected_generation: u64,
) -> Result<Option<Delivery>, String> {
    use std::io::Read;
    let mut directories = Vec::new();
    if source_directory.is_none()
        && let Some(documents) = hebnix_sdk::utils::paths::documents_dir()
    {
        directories.push(replay_directory_in(&documents, true));
        directories.push(replay_directory_in(&documents, false));
    }
    if let Some(path) = source_directory {
        directories.push(path.to_path_buf());
    }
    if let Some(path) = game_replays.filter(|_| target.is_some()) {
        directories.push(path.to_path_buf());
    }
    directories.sort();
    directories.dedup();
    let mut files = Vec::new();
    for directory in directories {
        let Ok(entries) = std::fs::read_dir(directory) else {
            continue;
        };
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            if !path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("replay"))
            {
                continue;
            }
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            let Ok(modified) = metadata.modified() else {
                continue;
            };
            if !metadata.is_file()
                || metadata.len() > MAX_REPLAY_BYTES
                || (target.is_none() && modified < since)
                || SystemTime::now()
                    .duration_since(modified)
                    .unwrap_or_default()
                    < Duration::from_secs(3)
            {
                continue;
            }
            files.push((modified, path, metadata.len()));
        }
    }
    files.sort_by_key(|entry| std::cmp::Reverse(entry.0));
    for (modified, path, size) in files {
        if generation.load(Ordering::Acquire) != expected_generation {
            return Err("Stopped".into());
        }
        if let Some(target) = target
            && crate::replay_metadata::read(&path)
                .ok()
                .and_then(|metadata| metadata.match_guid)
                .and_then(|guid| match_guid(&guid))
                .as_deref()
                != Some(target)
        {
            continue;
        }
        let Ok(file) = std::fs::File::open(&path) else {
            continue;
        };
        let mut bytes = Vec::new();
        if file
            .take(MAX_REPLAY_BYTES + 1)
            .read_to_end(&mut bytes)
            .is_err()
            || validate_replay_bytes(&bytes).is_err()
        {
            continue;
        }
        let Ok(after) = path.metadata() else {
            continue;
        };
        if after.len() != size || after.modified().ok() != Some(modified) {
            continue;
        }
        let hash = format!("{:x}", Sha256::digest(&bytes));
        let same_replay = |done: &&UploadHistoryEntry| {
            done.source_hash == hash
                || Path::new(&done.local_path) == path
                || target.is_some_and(|guid| normalize_guid(&done.match_guid) == guid)
        };
        if history
            .iter()
            .filter(same_replay)
            .any(|done| completed(done, config, local_dir.as_deref()))
        {
            continue;
        }
        let previous = history.iter().find(same_replay).cloned();
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Saved replay");
        let guid = if let Some(target) = target {
            target.to_owned()
        } else if !stem.is_empty()
            && stem.len() <= 128
            && stem
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            stem.to_ascii_uppercase()
        } else {
            format!("LOCAL_{}", &hash[..24])
        };
        let job = UploadJob {
            tracked: TrackedMatch { match_guid: guid },
            config: config.clone(),
            previous,
            skipped: skipped.to_vec(),
            local_dir,
            generation,
            expected_generation,
        };
        let client = reqwest::blocking::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(90))
            .build()
            .map_err(|e| e.to_string())?;
        let title: String = stem.chars().take(200).collect();
        return deliver_replay(&job, &bytes, &title, |site| {
            upload_replay(&client, &job, site, &bytes, &title)
        })
        .map(Some);
    }
    Ok(None)
}

struct UploadJob {
    tracked: TrackedMatch,
    /// Only the sites that can take uploads now are enabled in here.
    config: ReplayUploadCfg,
    /// What an earlier attempt already delivered.
    previous: Option<UploadHistoryEntry>,
    /// Enabled sites that can't take uploads now, and why.
    skipped: Vec<(UploadSite, String)>,
    local_dir: Option<PathBuf>,
    generation: Arc<AtomicU64>,
    expected_generation: u64,
}

impl UploadJob {
    fn cancelled(&self) -> bool {
        self.generation.load(Ordering::Acquire) != self.expected_generation
    }
}

#[derive(Debug)]
struct Delivery {
    entry: UploadHistoryEntry,
    failures: Vec<UploadFailure>,
}

#[derive(Debug)]
struct Uploaded {
    id: String,
    location: String,
    duplicate: bool,
    warning: String,
}

fn not_uploaded(site: UploadSite, reason: &str) -> String {
    format!("Not uploaded to {}: {reason}", site_name(site))
}

fn join_messages(skipped: &[(UploadSite, String)]) -> String {
    skipped
        .iter()
        .map(|(_, message)| message.as_str())
        .collect::<Vec<_>>()
        .join(" · ")
}

fn download_and_upload(
    job: &UploadJob,
    replay_url: &str,
    title: &str,
) -> Result<Delivery, String> {
    if job.cancelled() {
        return Err("Stopped".into());
    }
    let replay_url = validate_replay_url(replay_url)?;
    let client = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(90))
        .build()
        .map_err(|error| error.to_string())?;
    let response = client
        .get(replay_url)
        .send()
        .map_err(|error| format!("could not download replay: {error}"))?
        .error_for_status()
        .map_err(|error| format!("could not download replay: {error}"))?;
    if response
        .content_length()
        .is_some_and(|size| size > MAX_REPLAY_BYTES)
    {
        return Err("replay download was unexpectedly large".to_string());
    }
    use std::io::Read;
    let mut replay = Vec::new();
    response
        .take(MAX_REPLAY_BYTES + 1)
        .read_to_end(&mut replay)
        .map_err(|error| format!("could not read replay: {error}"))?;
    if replay.len() as u64 > MAX_REPLAY_BYTES {
        return Err("replay download was unexpectedly large".to_string());
    }
    validate_replay_bytes(&replay)?;
    if job.cancelled() {
        return Err("stopped".to_string());
    }

    deliver_replay(job, &replay, title, |site| {
        upload_replay(&client, job, site, &replay, title)
    })
}

// The local destination writes the downloaded bytes directly. It never calls
// Epic's replay upload service or the game's cloud-save APIs.
fn deliver_replay(
    job: &UploadJob,
    replay: &[u8],
    title: &str,
    mut upload: impl FnMut(UploadSite) -> Result<Uploaded, UploadFailure>,
) -> Result<Delivery, String> {
    if job.cancelled() {
        return Err("stopped".to_string());
    }
    let local_result = job
        .local_dir
        .as_ref()
        .map(|directory| save_local_replay(directory, &job.tracked.match_guid, replay));
    let mut entry = job.previous.clone().unwrap_or_default();
    entry.match_guid = job.tracked.match_guid.clone();
    entry.title = title.to_string();
    entry.source_hash = format!("{:x}", Sha256::digest(replay));
    if !Path::new(&entry.local_path).is_file() {
        entry.local_path.clear();
    }
    let mut warnings: Vec<String> = job
        .skipped
        .iter()
        .filter(|(site, _)| !uploaded_to(*site, &entry))
        .map(|(_, message)| message.clone())
        .collect();
    let mut failures = Vec::new();
    // One site failing never stops the other one.
    for site in SITES {
        if !site_enabled(site, &job.config) || uploaded_to(site, &entry) {
            continue;
        }
        if job.cancelled() {
            return Err("stopped".to_string());
        }
        match upload(site) {
            Ok(uploaded) => {
                if !uploaded.warning.is_empty() {
                    warnings.push(uploaded.warning);
                }
                match site {
                    UploadSite::Ballchasing => {
                        entry.replay_id = uploaded.id;
                        entry.location = uploaded.location;
                        entry.duplicate = uploaded.duplicate;
                    }
                    UploadSite::Fiftyfifty => {
                        entry.fiftyfifty_id = uploaded.id;
                        entry.fiftyfifty_location = uploaded.location;
                        entry.fiftyfifty_duplicate = uploaded.duplicate;
                    }
                }
            }
            Err(failure) => {
                warnings.push(not_uploaded(site, &failure.message));
                failures.push(failure);
            }
        }
    }
    match local_result {
        Some(Ok(path)) => entry.local_path = path.to_string_lossy().into_owned(),
        Some(Err(error)) => {
            entry.local_path.clear();
            if failures.is_empty() && !SITES.iter().any(|site| uploaded_to(*site, &entry)) {
                return Err(error);
            }
            warnings.push(format!("Not saved on this computer: {error}"));
        }
        None => {}
    }
    entry.warning = warnings.join("\n");
    Ok(Delivery { entry, failures })
}

fn upload_replay(
    client: &reqwest::blocking::Client,
    job: &UploadJob,
    site: UploadSite,
    replay: &[u8],
    title: &str,
) -> Result<Uploaded, UploadFailure> {
    let guid = &job.tracked.match_guid;
    let blocked = |message: String| UploadFailure {
        site,
        message,
        retry: UploadRetry::Blocked(None),
    };
    let (key, group) = site_account(site, &job.config);
    match site {
        UploadSite::Ballchasing => {
            let mut url = reqwest::Url::parse("https://ballchasing.com/api/v2/upload")
                .map_err(|error| blocked(error.to_string()))?;
            url.query_pairs_mut()
                .append_pair("visibility", visibility(&job.config.visibility));
            if !group.is_empty() {
                url.query_pairs_mut().append_pair("group", group);
            }
            let mut uploaded = post_replay(client, site, url, key, None, guid, replay)?;
            if uploaded.location.is_empty() {
                uploaded.location = format!("https://ballchasing.com/replay/{}", uploaded.id);
            }
            if !title.is_empty()
                && !uploaded.duplicate
                && let Err(error) = patch_replay_title(client, key, &uploaded.id, title)
            {
                uploaded.warning =
                    format!("Uploaded to ballchasing, but its name could not be set: {error}");
            }
            Ok(uploaded)
        }
        UploadSite::Fiftyfifty => {
            let base = fiftyfifty_base(&job.config.fiftyfifty_url).map_err(blocked)?;
            let group = fiftyfifty_group(group).map_err(blocked)?;
            let url = reqwest::Url::parse(&format!("{base}/api/v2/upload"))
                .map_err(|error| blocked(error.to_string()))?;
            let mut uploaded = post_replay(client, site, url, key, group.as_deref(), guid, replay)?;
            if fiftyfifty_link(&uploaded.location, &job.config.fiftyfifty_url).is_none() {
                uploaded.location.clear();
            }
            Ok(uploaded)
        }
    }
}

/// Sends one replay. Both sites share the path, key header, form and answers.
fn post_replay(
    client: &reqwest::blocking::Client,
    site: UploadSite,
    url: reqwest::Url,
    key: &str,
    group: Option<&str>,
    guid: &str,
    replay: &[u8],
) -> Result<Uploaded, UploadFailure> {
    use reqwest::header::{AUTHORIZATION, HeaderValue, RETRY_AFTER};
    let failure = |message: String, retry| UploadFailure { site, message, retry };
    let mut key = HeaderValue::from_str(key).map_err(|_| {
        failure(
            "the API key contains invalid characters. Enter it again".into(),
            UploadRetry::Blocked(None),
        )
    })?;
    key.set_sensitive(true);
    let part = reqwest::blocking::multipart::Part::bytes(replay.to_vec())
        .file_name(format!("{guid}.replay"))
        .mime_str("application/octet-stream")
        .map_err(|error| failure(error.to_string(), UploadRetry::Never))?;
    let mut request = client
        .post(url)
        .header(AUTHORIZATION, key)
        .multipart(reqwest::blocking::multipart::Form::new().part("file", part));
    if let Some(group) = group {
        request = request.header("Group-ID", group);
    }
    let response = request.send().map_err(|error| {
        let message = if error.is_timeout() {
            "the site took too long to answer".to_string()
        } else if error.is_connect() {
            "could not connect to the site".to_string()
        } else {
            error.without_url().to_string()
        };
        failure(message, UploadRetry::Later)
    })?;
    let status = response.status().as_u16();
    let retry_after = response
        .headers()
        .get(RETRY_AFTER)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<u64>().ok());
    // An error page may not be JSON; its status still says what went wrong.
    let body: Value = response
        .text()
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(Value::Null);
    if !matches!(status, 201 | 409) {
        let (message, retry) = refused(status, body["error"].as_str(), retry_after);
        return Err(failure(message, retry));
    }
    let id = match &body["id"] {
        Value::String(id) => id.clone(),
        Value::Number(id) => id.to_string(),
        _ => String::new(),
    };
    if id.is_empty() {
        return Err(failure(
            format!("the site answered {status} without a replay ID"),
            UploadRetry::Later,
        ));
    }
    Ok(Uploaded {
        id,
        location: body["location"].as_str().unwrap_or_default().to_string(),
        duplicate: status == 409,
        warning: String::new(),
    })
}

/// What to tell the user about a refused upload, and when to try again.
fn refused(status: u16, detail: Option<&str>, retry_after: Option<u64>) -> (String, UploadRetry) {
    let detail: Option<String> = detail
        .map(|detail| detail.trim().trim_end_matches('.'))
        .filter(|detail| !detail.is_empty())
        .map(|detail| detail.chars().take(300).collect());
    let explain = |fallback: &str| detail.clone().unwrap_or_else(|| fallback.to_string());
    match status {
        401 => (
            format!("{} (401). Enter a new API key", explain("the API key was not accepted")),
            UploadRetry::Blocked(None),
        ),
        403 => (
            format!(
                "{} (403). Check the group ID and API key",
                explain("your account may not upload there")
            ),
            UploadRetry::Blocked(None),
        ),
        429 => {
            let wait = retry_after.unwrap_or(300).clamp(1, 48 * 60 * 60);
            let minutes = wait.div_ceil(60);
            let wait_text = if minutes < 120 {
                format!("{minutes} min")
            } else {
                format!("{} hours", minutes.div_ceil(60))
            };
            (
                format!(
                    "{} (429). Uploads are paused for {wait_text}",
                    explain("the upload limit is used up")
                ),
                UploadRetry::Blocked(Some(Duration::from_secs(wait))),
            )
        }
        400 | 413 | 415 | 422 => (
            format!("{} ({status})", explain("the site did not accept this replay")),
            UploadRetry::Never,
        ),
        _ => (
            format!("{} ({status})", explain("the site had a problem")),
            UploadRetry::Later,
        ),
    }
}

/// The site address without a trailing slash. The key is sent there, so it must be HTTPS.
fn fiftyfifty_base(configured: &str) -> Result<String, String> {
    let address = match configured.trim() {
        "" => FIFTYFIFTY_URL,
        address => address,
    };
    let valid = reqwest::Url::parse(address).is_ok_and(|url| {
        url.scheme() == "https"
            && url.host_str().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
    });
    if valid {
        Ok(address.trim_end_matches('/').to_string())
    } else {
        Err("the fiftyfifty address in the config file must be an https:// address".into())
    }
}

/// Reads a group ID, or the address of a group's page (`…/g/<group>`).
pub(crate) fn fiftyfifty_group(value: &str) -> Result<Option<String>, String> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(None);
    }
    let id = match value.split_once("/g/") {
        Some((_, rest)) => rest.split(['/', '?', '#']).next().unwrap_or_default(),
        None => value,
    };
    if id.is_empty()
        || id.len() > 128
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return Err("the group ID is not valid. Copy it from the group's page".into());
    }
    Ok(Some(id.to_string()))
}

/// A replay link that really points at the fiftyfifty site.
pub(crate) fn fiftyfifty_link(location: &str, configured: &str) -> Option<reqwest::Url> {
    let base = reqwest::Url::parse(&fiftyfifty_base(configured).ok()?).ok()?;
    let url = reqwest::Url::parse(location).ok()?;
    (url.scheme() == "https" && url.host_str() == base.host_str()).then_some(url)
}

pub fn replay_directory(game_path: &Path, launch: &RlLaunchCfg) -> Result<PathBuf, String> {
    use hebnix_sdk::process::{RlPlatform, detect_platform};
    let steam = match detect_platform(game_path) {
        RlPlatform::Steam => true,
        RlPlatform::Epic => false,
        RlPlatform::Unknown => launch.mode == RlLaunchMode::SteamNative,
    };
    let documents = hebnix_sdk::utils::paths::documents_dir()
        .ok_or("Documents folder is unavailable")?;
    Ok(replay_directory_in(&documents, steam))
}

pub fn configured_replay_directory(
    config: &ReplayUploadCfg,
    game_path: &Path,
    launch: &RlLaunchCfg,
) -> Result<PathBuf, String> {
    let directory = config.save_directory.trim();
    if directory.is_empty() {
        return replay_directory(game_path, launch);
    }
    let path = PathBuf::from(directory);
    if !path.is_absolute() {
        return Err("Choose an absolute replay save folder".into());
    }
    Ok(path)
}

pub(crate) fn replay_directory_in(documents: &Path, steam: bool) -> PathBuf {
    documents
        .join("My Games")
        .join("Rocket League")
        .join("TAGame")
        .join(if steam { "Demos" } else { "DemosEpic" })
}

fn validate_replay_bytes(replay: &[u8]) -> Result<(), String> {
    let invalid =
        || "The replay download is incomplete or is not a Rocket League replay".to_string();
    let header_len = replay
        .get(..4)
        .map(|b| u32::from_le_bytes(b.try_into().unwrap()) as usize)
        .ok_or_else(invalid)?;
    let header_end = header_len.checked_add(8).ok_or_else(invalid)?;
    let body_start = header_end.checked_add(8).ok_or_else(invalid)?;
    let header = replay.get(8..header_end).ok_or_else(invalid)?;
    if !header
        .windows(b"TAGame.Replay".len())
        .any(|w| w == b"TAGame.Replay")
    {
        return Err(invalid());
    }
    let body_len = replay
        .get(header_end..header_end + 4)
        .map(|b| u32::from_le_bytes(b.try_into().unwrap()) as usize)
        .ok_or_else(invalid)?;
    if body_len == 0 || body_start.checked_add(body_len) != Some(replay.len()) {
        return Err(invalid());
    }
    Ok(())
}

fn save_local_replay(directory: &Path, match_guid: &str, replay: &[u8]) -> Result<PathBuf, String> {
    use std::io::Write;
    if match_guid.is_empty()
        || match_guid.len() > 128
        || !match_guid
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err("match history returned an invalid match GUID".into());
    }
    std::fs::create_dir_all(directory)
        .map_err(|e| format!("could not create replay folder: {e}"))?;
    let path = directory.join(format!("{match_guid}.replay"));
    if path.exists() {
        return if std::fs::read(&path).ok().as_deref() == Some(replay) {
            Ok(path)
        } else {
            Err(format!(
                "a different replay already exists at {}",
                path.display()
            ))
        };
    }
    // Rocket League only sees the .replay name after the complete file is synced.
    let temporary = directory.join(format!(
        "{match_guid}.{:016x}.partial",
        rand::random::<u64>()
    ));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)
        .map_err(|e| format!("could not save replay: {e}"))?;
    let written = file.write_all(replay).and_then(|_| file.sync_all());
    drop(file);
    if let Err(error) = written {
        let _ = std::fs::remove_file(&temporary);
        return Err(format!("could not save replay: {error}"));
    }
    if let Err(error) = std::fs::rename(&temporary, &path) {
        let _ = std::fs::remove_file(&temporary);
        if std::fs::read(&path).ok().as_deref() != Some(replay) {
            return Err(format!("could not finish saving replay: {error}"));
        }
    }
    Ok(path)
}

pub(crate) fn replay_outcome(entry: &UploadHistoryEntry) -> String {
    let mut parts = Vec::new();
    if !entry.local_path.is_empty() {
        parts.push("Saved locally".to_string());
    }
    for (duplicate, text) in [(false, "Uploaded to"), (true, "Already on")] {
        let names: Vec<_> = SITES
            .into_iter()
            .filter(|site| {
                let was_duplicate = match site {
                    UploadSite::Ballchasing => entry.duplicate,
                    UploadSite::Fiftyfifty => entry.fiftyfifty_duplicate,
                };
                uploaded_to(*site, entry) && was_duplicate == duplicate
            })
            .map(site_name)
            .collect();
        if !names.is_empty() {
            parts.push(format!("{text} {}", names.join(" and ")));
        }
    }
    if parts.is_empty() {
        return "Upload failed".into();
    }
    parts.join(" · ")
}

fn patch_replay_title(
    client: &reqwest::blocking::Client,
    api_key: &str,
    replay_id: &str,
    title: &str,
) -> Result<(), String> {
    let response = client
        .patch(format!("https://ballchasing.com/api/replays/{replay_id}"))
        .header(reqwest::header::AUTHORIZATION, api_key)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(serde_json::json!({ "title": title }).to_string())
        .send()
        .map_err(|error| error.without_url().to_string())?;
    if response.status().as_u16() == 204 {
        Ok(())
    } else {
        Err(format!("ballchasing returned {}", response.status()))
    }
}

fn render_replay_title(template: &str, entry: &Value) -> String {
    let details = entry.get("Match").unwrap_or(&Value::Null);
    let timestamp = details
        .get("RecordStartTimestamp")
        .and_then(Value::as_i64)
        .unwrap_or_default();
    let winning_team = match details.get("WinningTeam").and_then(Value::as_i64) {
        Some(0) => "Blue",
        Some(1) => "Orange",
        _ => "Unknown",
    };
    let playlist = details
        .get("Playlist")
        .and_then(Value::as_i64)
        .unwrap_or_default();
    let match_guid = details
        .get("MatchGUID")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let map = details
        .get("MapName")
        .and_then(Value::as_str)
        .unwrap_or("Unknown Map");
    let (date, time, time24) = local_times(timestamp);
    template
        .replace("{date}", &date)
        .replace("{time24}", &time24)
        .replace("{time}", &time)
        .replace("{winning_team}", winning_team)
        .replace("{gamemode}", &gamemode_name(playlist))
        .replace("{map}", map)
        .replace("{match_guid}", match_guid)
        .trim()
        .chars()
        .take(200)
        .collect()
}

fn local_times(timestamp: i64) -> (String, String, String) {
    let utc = time::OffsetDateTime::from_unix_timestamp(timestamp)
        .unwrap_or(time::OffsetDateTime::UNIX_EPOCH);
    let offset = time::UtcOffset::local_offset_at(utc).unwrap_or(time::UtcOffset::UTC);
    date_and_times(utc.to_offset(offset))
}

fn date_and_times(local: time::OffsetDateTime) -> (String, String, String) {
    let hour24 = local.hour();
    let minute = local.minute();
    let suffix = if hour24 < 12 { "AM" } else { "PM" };
    let hour12 = match hour24 % 12 {
        0 => 12,
        hour => hour,
    };
    (
        format!(
            "{:04}-{:02}-{:02}",
            local.year(),
            local.month() as u8,
            local.day()
        ),
        format!("{hour12}:{minute:02} {suffix}"),
        format!("{hour24:02}:{minute:02}"),
    )
}

fn gamemode_name(playlist: i64) -> String {
    hebnix_sdk::utils::playlists::display_name(playlist)
}

fn validate_replay_url(value: &str) -> Result<reqwest::Url, String> {
    let url = reqwest::Url::parse(value)
        .map_err(|_| "PsyNet returned an invalid replay URL".to_string())?;
    let trusted_host = url
        .host_str()
        .is_some_and(|host| host.eq_ignore_ascii_case("api.rlpp.psynet.gg"));
    if !trusted_host
        || url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port_or_known_default() != Some(443)
    {
        return Err("PsyNet returned an invalid replay URL".to_string());
    }
    Ok(url)
}

fn visibility(value: &str) -> &'static str {
    match value {
        "public" => "public",
        "unlisted" => "unlisted",
        _ => "private",
    }
}

fn normalize_guid(value: &str) -> String {
    value.trim().to_ascii_uppercase()
}

fn match_guid(value: &str) -> Option<String> {
    let guid = value.trim().replace('-', "");
    (guid.len() == 32 && guid.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then(|| guid.to_ascii_uppercase())
}
