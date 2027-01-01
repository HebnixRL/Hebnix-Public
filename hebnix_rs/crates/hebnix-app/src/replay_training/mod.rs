//! Replays > Replay Training: play a piece of a replay in the game, with bots driving as its
//! players did, and take one of them over. This side reads the replay, opens the match, and
//! tells the game what to play through the files ext-patches/replay-training.lua lists; the
//! game does the driving and reports where it is over the Stats API.
mod replay;

use crate::patcher::{replay_training_patch, workshop_host, workshop_menu};
use crate::patcher::replay_training_patch::State as Patch;
use crate::web_actions::ReplayTrainingAction as Action;
use eframe::egui;
use hebnix_sdk::stats::{StatsEvent, WsStatsClient};
use replay::{LONGEST, RATE, Replay};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const EVENT: &str = "HebnixReplayTraining";
const CONTROL: &str = "HbxReplay.txt";
const DATA: &str = "HbxReplayData.txt";
/// The shortest piece worth looping.
const SHORTEST: f64 = 1.0;
/// What a scrub key moves a second while it is held, and at least once pressed.
const KEY_SPEED: f64 = 4.0;
/// How many replays the page lists.
const LISTED: usize = 100;
/// An unopened match is given up on after this, so it can't start out of nowhere.
const OPEN_LIMIT: Duration = Duration::from_secs(180);

/// What the game last said about itself.
#[derive(Clone)]
struct Report {
    at: Instant,
    time: f64,
    paused: bool,
    live: bool,
    running: bool,
    session: u32,
    seek: u32,
    /// The segment made it into the game.
    loaded: bool,
}

/// The replay being trained on.
struct Session {
    replay: Arc<Replay>,
    /// What loops, in seconds of the replay. Never longer than LONGEST.
    clip: (f64, f64),
    /// The piece the game has, which holds the clip. None before the first one.
    given: Option<(f64, f64)>,
    /// When the clip last moved: a drag isn't written at every step.
    moved: Instant,
    /// Counters: a new number tells the game to do it again.
    segment: u32,
    roster: u32,
    seek: u32,
    pause: u32,
    seek_to: f64,
    paused: bool,
    /// The player you are, None to watch.
    taken: Option<usize>,
    /// Whose view a spectator starts on.
    watch: usize,
}

impl Session {
    fn new(replay: Arc<Replay>, first: u32) -> Self {
        // start on the first goal, the part people open a replay for
        let end = replay.goals.first().map_or(LONGEST, |goal| goal.time + 1.0).clamp(SHORTEST, replay.duration.max(SHORTEST));
        let clip = ((end - 12.0).max(0.0), end);
        Session {
            replay, clip, given: None, moved: Instant::now() - Duration::from_secs(1), segment: first, roster: first, seek: first, pause: first,
            seek_to: clip.0, paused: false, taken: None, watch: 0,
        }
    }

    /// Where playback is, in seconds of the replay.
    fn now(&self, report: Option<&Report>) -> f64 {
        let Some((report, (start, _))) = report.zip(self.given).filter(|(r, _)| r.running && r.session == self.segment && r.seek == self.seek) else {
            return self.seek_to;
        };
        let since = if report.paused { 0.0 } else { report.at.elapsed().as_secs_f64().min(0.2) };
        (start + report.time + since).clamp(self.clip.0, self.clip.1)
    }

    fn seek(&mut self, to: f64) {
        // a player starts held still, so there is time to see where the car is
        self.paused |= self.taken.is_some();
        self.seek_to = to.clamp(self.clip.0, self.clip.1);
        self.seek += 1;
    }

    /// Loop `start` to `end` from now on.
    fn set_clip(&mut self, start: f64, end: f64, now: f64) {
        let whole = self.replay.duration;
        let start = start.clamp(0.0, (whole - SHORTEST).max(0.0));
        let end = end.clamp(start + SHORTEST, (start + LONGEST).max(start + SHORTEST)).min(whole.max(start + SHORTEST));
        self.clip = (start, end);
        self.moved = Instant::now();
        if now < start || now > end {
            self.seek(start);
        } else {
            self.seek_to = now;
        }
    }

    /// Go to `to`, taking the clip along when it lies outside.
    fn go(&mut self, to: f64) {
        let to = to.clamp(0.0, self.replay.duration);
        let long = self.clip.1 - self.clip.0;
        if to < self.clip.0 {
            self.clip = (to, to + long);
        } else if to > self.clip.1 {
            self.clip = ((to - long).max(0.0), to);
        }
        self.moved = Instant::now();
        self.seek(to);
    }

    /// Jump the clip to a moment, `to` with a run-up.
    fn jump(&mut self, start: f64, end: f64) {
        self.set_clip(start, end, -1.0);
        self.seek(self.clip.0);
    }

    fn take(&mut self, player: Option<usize>, now: f64) {
        let player = player.filter(|p| *p < self.replay.players.len());
        if player == self.taken {
            return;
        }
        self.watch = player.or(self.taken).unwrap_or(self.watch);
        self.taken = player;
        self.paused = false;
        self.seek(now);
    }

    fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        self.pause += 1;
    }

    /// The piece the game should have, if it isn't the one it has: a clip with as much around
    /// it as fits, so trimming it needs no new one.
    fn wanted(&self) -> Option<(f64, f64)> {
        let inside = self.given.is_some_and(|(start, end)| start <= self.clip.0 + 1.0e-6 && self.clip.1 <= end + 1.0e-6);
        if inside {
            return None;
        }
        let around = (LONGEST - (self.clip.1 - self.clip.0)).max(0.0) / 2.0;
        // on a sample, so the game's first frame is exactly the start
        let start = ((self.clip.0 - around).max(0.0) * RATE).floor() / RATE;
        // and past the clip's end, which the rounding above can leave up to a sample outside
        let end = ((start + LONGEST).max(self.clip.1) * RATE - 1.0e-6).ceil() / RATE;
        Some((start, end.min(self.replay.duration)))
    }

    /// The controls, for InputRecorder_TA.Inputs. `beat` changes to show Hebnix is still here.
    fn control(&self, active: bool, beat: u32) -> Value {
        let entry = |values: [f64; 7], handbrake: bool, jump: bool| json!({
            "Throttle": values[0], "Steer": values[1], "Pitch": values[2], "Yaw": values[3], "Roll": values[4],
            "DodgeForward": values[5], "DodgeRight": values[6], "bHandbrake": handbrake, "bJump": jump,
            "bActivateBoost": false, "bHoldingBoost": false, "bJumped": false, "bGrab": false, "bButtonMash": false,
        });
        let (start, end) = self.given.unwrap_or_default();
        let (_, frames) = self.replay.frames(start, end);
        let players = &self.replay.players;
        let mut inputs = vec![
            entry([
                f64::from(self.seek), f64::from(self.segment), f64::from(self.roster), self.taken.map_or(-1.0, |p| p as f64),
                self.seek_to - start, self.clip.0 - start, (self.clip.1 - start).min((frames - 1) as f64 / RATE),
            ], active, self.paused),
            entry([players.len() as f64, frames as f64, RATE, f64::from(self.pause), self.watch as f64, f64::from(beat), 0.0], false, false),
        ];
        inputs.extend(players.iter().map(|p| entry([f64::from(p.team), 0.0, 0.0, 0.0, 0.0, 0.0, 0.0], false, false)));
        inputs.push(entry([0.0; 7], false, false));
        json!({ "Inputs": inputs })
    }
}

/// What the writer thread, the page and the overlay share.
#[derive(Default)]
struct Shared {
    cooked: PathBuf,
    session: Option<Session>,
    report: Option<Report>,
    /// The game is in this replay's map and mode.
    in_match: bool,
    /// A file could not be written.
    trouble: Option<String>,
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(|e| e.into_inner())
}

fn folder_of(cooked: &Path) -> Option<PathBuf> {
    cooked.is_dir().then(|| cooked.parent().map(Path::to_path_buf)).flatten()
}

/// Replace the file in one step, so the game never reads half of it.
fn write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let temp = path.with_extension("tmp");
    std::fs::write(&temp, bytes)?;
    // the game may be reading the old one right now
    let mut result = Ok(());
    for _ in 0..20 {
        result = std::fs::rename(&temp, path);
        if result.is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    result
}

/// UTF-16 with a mark, the one encoding the game's file loader takes any name in.
fn wide(text: &str) -> Vec<u8> {
    std::iter::once(0xfeff).chain(text.encode_utf16()).flat_map(u16::to_le_bytes).collect()
}

/// Whether the log's current map is offline freeplay on `map` with `game` and the mutators in `tags`.
fn is_match(url: &str, map: &str, game: &str, tags: &str) -> bool {
    let mut parts = url.split('?');
    let here = parts.next().unwrap_or_default().trim();
    let options: Vec<_> = parts.collect();
    let has = |key: &str, want: &str| options.iter().filter_map(|o| o.split_once('='))
        .any(|(k, v)| k.eq_ignore_ascii_case(key) && v.split(',').any(|v| v.trim().eq_ignore_ascii_case(want)));
    // left over from another replay, these would change this one
    let ours = |tag: &str| ["Ball_", "ItemsMode"].iter().any(|kind| tag.starts_with(kind)) || matches!(tag, "UnlimitedBooster" | "NoBooster");
    let extra = options.iter().filter_map(|o| o.split_once('=')).filter(|(k, _)| k.eq_ignore_ascii_case("GameTags"))
        .flat_map(|(_, v)| v.split(',')).any(|tag| ours(tag.trim()) && !tags.split(',').any(|want| want.eq_ignore_ascii_case(tag.trim())));
    here.eq_ignore_ascii_case(map) && has("Game", &format!("TAGame.{game}")) && tags.split(',').all(|tag| has("GameTags", tag)) && !extra
}

/// Write the piece, the names and what to do with them; watch the keys. Lives as long as the page's state.
fn work(shared: Weak<Mutex<Shared>>, ctx: egui::Context) {
    let mut keys = Keys::default();
    let (mut beat, mut beat_at) = (0u32, Instant::now());
    let mut written = String::new();
    // the last controls for the piece the game has
    let mut last = Value::Null;
    let mut looked = Instant::now() - Duration::from_secs(5);
    let mut leaving = false;
    // since when the game has had the piece's number but not the piece
    let mut without: Option<Instant> = None;
    while let Some(state) = shared.upgrade() {
        let running = hebnix_sdk::process::is_rocket_league_running();
        let (folder, wanted) = {
            let now = lock(&state);
            let missing = now.session.as_ref().zip(now.report.as_ref()).is_some_and(|(s, r)|
                s.given.is_some() && r.running && !r.loaded && r.session == s.segment && r.at.elapsed() < Duration::from_secs(1));
            without = if missing { without.or_else(|| Some(Instant::now())) } else { None };
            // the game reads a piece once, so one it could not read is written again as a new one
            let again = without.is_some_and(|at| at.elapsed() > Duration::from_secs(3));
            if again {
                without = None;
            }
            let wanted = now.session.as_ref().filter(|s| s.moved.elapsed() > Duration::from_millis(200) || s.given.is_none())
                .and_then(|s| Some((s.replay.clone(), s.wanted().or(s.given.filter(|_| again))?, s.roster)));
            (folder_of(&now.cooked), wanted)
        };
        let Some(folder) = folder.filter(|_| running) else {
            lock(&state).in_match = false;
            drop(state);
            std::thread::sleep(Duration::from_millis(300));
            continue;
        };
        if looked.elapsed() > Duration::from_millis(700) {
            looked = Instant::now();
            let wants = lock(&state).session.as_ref().map(|s| (s.replay.map.clone(), s.replay.mode.game_info(), s.replay.game_tags()));
            let here = wants.is_some_and(|(map, game, tags)| hebnix_sdk::log::current_map_url().is_some_and(|url| is_match(&url, &map, game, &tags)));
            lock(&state).in_match = here;
        }
        if let Some((replay, (start, end), roster)) = wanted {
            let result = write(&folder.join(DATA), replay.segment(start, end).as_bytes()).and_then(|()| {
                replay.players.iter().enumerate().try_for_each(|(i, p)| write(&folder.join(format!("HbxReplayName{i}.txt")), &wide(&p.name)))
            });
            let mut now = lock(&state);
            now.trouble = result.err().map(|e| format!("Could not write to the game folder: {e}"));
            // unless another replay was picked meanwhile
            let report = now.report.clone();
            if now.trouble.is_none() && let Some(s) = now.session.as_mut().filter(|s| s.roster == roster) {
                let at = s.now(report.as_ref());
                s.given = Some((start, end));
                s.segment += 1;
                s.seek(at);
            }
        }
        {
            let mut now = lock(&state);
            if now.in_match && hebnix_sdk::process::is_rocket_league_focused() {
                keys.poll(&mut now);
            } else {
                keys.release();
            }
        }
        if beat_at.elapsed() > Duration::from_millis(500) {
            (beat, beat_at) = (beat % 1_000_000 + 1, Instant::now());
        }
        let text = {
            let now = lock(&state);
            now.session.as_ref().filter(|s| s.given.is_some()).map(|s| {
                // until the next piece is there, times in it mean nothing to the game: only stay alive
                if s.wanted().is_none() || last.is_null() {
                    last = s.control(now.in_match, beat);
                } else {
                    last["Inputs"][0]["bHandbrake"] = json!(now.in_match);
                    last["Inputs"][1]["DodgeForward"] = json!(f64::from(beat));
                }
                last.to_string()
            })
        };
        match text {
            Some(text) => {
                leaving = true;
                if text != written && write(&folder.join(CONTROL), text.as_bytes()).is_ok() {
                    written = text;
                }
            }
            // the last thing the game reads is that it's over
            None if leaving => {
                leaving = false;
                written.clear();
                last = Value::Null;
                let over = json!({ "Inputs": [{ "bHandbrake": false }, { "DodgeForward": beat }, {}] });
                let _ = write(&folder.join(CONTROL), over.to_string().as_bytes());
                let _ = std::fs::remove_file(folder.join(DATA));
                ctx.request_repaint();
            }
            None => {}
        }
        drop(state);
        std::thread::sleep(Duration::from_millis(if leaving { 15 } else { 150 }));
    }
}

/// The keys that work in the game. Next to each other on the keyboard, and free in the game.
const HINTS: [(&str, &str); 6] = [
    ("Left / Right", "Scrub"), ("Up / Down", "Player"), ("Insert", "Play / pause"), ("Delete", "Restart"), ("Home / End", "Set start / stop"), ("Page Up / Down", "Goals"),
];

#[derive(Default)]
struct Keys {
    down: HashMap<&'static str, bool>,
    held: Option<Instant>,
    /// Playback went on before the scrub, so it does after it.
    resume: bool,
}

impl Keys {
    fn release(&mut self) {
        // what is held when the game comes back counts as already pressed
        self.down.clear();
        self.held = None;
    }

    fn poll(&mut self, shared: &mut Shared) {
        let mut pressed = |key: &'static str| {
            let now = hebnix_sdk::input::is_key_pressed(key);
            // seen for the first time counts as already down
            let was = self.down.insert(key, now).unwrap_or(true);
            now && !was
        };
        let hits: Vec<_> = ["left", "right", "up", "down", "insert", "delete", "home", "end", "page up", "page down"]
            .into_iter().filter(|key| pressed(key)).collect();
        let report = shared.report.clone();
        let Some(s) = shared.session.as_mut() else { return };
        let now = s.now(report.as_ref());
        let paused = report.as_ref().map_or(s.paused, |r| r.paused);
        for key in &hits {
            match *key {
                "up" | "down" => {
                    // you are one of the players, or watching: one ring
                    let ring = s.replay.players.len() + 1;
                    let at = s.taken.map_or(0, |p| p + 1);
                    let at = if *key == "down" { at + 1 } else { at + ring - 1 } % ring;
                    s.take(at.checked_sub(1), now);
                }
                "insert" => s.set_paused(!paused),
                "delete" => s.seek(s.clip.0),
                "home" => s.set_clip(now.min(s.clip.1 - SHORTEST), s.clip.1, now),
                "end" => s.set_clip(s.clip.0, now.max(s.clip.0 + SHORTEST), now),
                "page up" | "page down" => {
                    let forward = *key == "page down";
                    let at = s.clip.1 - 1.0;
                    let goals = s.replay.goals.iter().map(|g| g.time);
                    let next = if forward { goals.filter(|t| *t > at + 0.5).min_by(f64::total_cmp) } else { goals.filter(|t| *t < at - 0.5).max_by(f64::total_cmp) };
                    if let Some(goal) = next {
                        s.jump(goal - 11.0, goal + 1.0);
                    }
                }
                _ => {}
            }
        }
        let side = if self.down.get("right") == Some(&true) { 1.0 } else if self.down.get("left") == Some(&true) { -1.0 } else { 0.0 };
        if side == 0.0 {
            if self.held.take().is_some() && self.resume && s.taken.is_none() {
                s.set_paused(false);
            }
        } else if hits.contains(&"left") || hits.contains(&"right") {
            self.resume = if self.held.is_some() { self.resume } else { !paused };
            self.held = Some(Instant::now());
            s.paused = true;
            s.go(now + side * 0.2);
        } else if let Some(at) = self.held.filter(|at| at.elapsed() > Duration::from_millis(50)) {
            self.held = Some(Instant::now());
            s.go(s.seek_to + side * at.elapsed().as_secs_f64() * KEY_SPEED);
        }
    }
}

struct Listed {
    path: PathBuf,
    row: Value,
}

pub struct ReplayTraining {
    shared: Arc<Mutex<Shared>>,
    working: bool,
    folder: Option<PathBuf>,
    files: Vec<Listed>,
    listing: Option<Receiver<Vec<Listed>>>,
    listed: Option<Instant>,
    reading: Option<Receiver<Result<Replay, String>>>,
    /// The match is to be opened as soon as the game can take it.
    opening: Option<Instant>,
    /// When the game was last told to open it.
    asked: Option<Instant>,
    patching: Option<Receiver<Result<bool, String>>>,
    /// Which patch the package holds, for the package as it was at that time.
    installed: Option<(SystemTime, Patch)>,
    checking: Option<Receiver<(SystemTime, Patch)>>,
    status: String,
}

impl Default for ReplayTraining {
    fn default() -> Self {
        Self {
            shared: Default::default(), working: false, folder: None, files: Vec::new(), listing: None, listed: None,
            reading: None, opening: None, asked: None, patching: None, installed: None, checking: None, status: String::new(),
        }
    }
}

impl Drop for ReplayTraining {
    fn drop(&mut self) {
        // the game notices the silence and ends by itself; the file shouldn't outlive that
        if let Some(folder) = folder_of(&lock(&self.shared).cooked) {
            let _ = std::fs::remove_file(folder.join(CONTROL));
        }
    }
}

/// The replay folder's newest files with what their headers say.
fn list(folder: &Path) -> Vec<Listed> {
    let mut files: Vec<_> = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("replay")))
        .filter_map(|p| Some((p.metadata().ok()?.modified().ok()?, p))).collect();
    files.sort_by(|a, b| b.0.cmp(&a.0));
    files.into_iter().take(LISTED).filter_map(|(saved, path)| {
        let head = replay::headline(&path)?;
        let map = crate::map_name::display_map_name(&head.map);
        let size = head.team_size.clamp(1, 4);
        let when = time::OffsetDateTime::from(saved);
        let when = time::UtcOffset::current_local_offset().map_or(when, |offset| when.to_offset(offset));
        let date = format!("{:04}-{:02}-{:02} {:02}:{:02}", when.year(), u8::from(when.month()), when.day(), when.hour(), when.minute());
        let title = if head.title.trim().is_empty() { map.clone() } else { head.title.clone() };
        let detail = format!("{} · {map} · {size}v{size} · {}–{} · {date}", head.mode, head.score.0, head.score.1);
        Some(Listed { row: json!({ "title": title, "detail": detail, "players": head.players.join(", ") }), path })
    }).collect()
}

fn clock(seconds: f64) -> String {
    let tenths = (seconds.max(0.0) * 10.0).round() as u64;
    format!("{}:{:02}.{}", tenths / 600, tenths / 10 % 60, tenths % 10)
}

/// Takes in what the game says, on the thread that hears it: behind the other events on the UI
/// thread, a report could be seconds old by the time the page or a key press goes by it.
pub struct Reports(Arc<Mutex<Shared>>);

impl Reports {
    /// A line from the game. True when it was this feature's.
    pub fn take(&self, event: &StatsEvent, ctx: &egui::Context) -> bool {
        if event.event_type != EVENT {
            return false;
        }
        // the game writes numbers and True/False as text
        let number = |key: &str| event.raw_data.get(key).and_then(|v| v.as_f64().or_else(|| v.as_str()?.parse().ok())).unwrap_or(0.0);
        let truth = |key: &str| event.raw_data.get(key).is_some_and(|v| v.as_bool().unwrap_or_else(|| v.as_str().is_some_and(|s| s.eq_ignore_ascii_case("true"))));
        let report = Report {
            at: Instant::now(),
            time: number("time"),
            paused: truth("paused"),
            live: truth("live"),
            running: truth("running"),
            session: number("session") as u32,
            seek: number("seek") as u32,
            loaded: number("loaded") > 0.0,
        };
        let shown = |r: &Report| (r.running, r.loaded, r.paused, r.live);
        let before = lock(&self.0).report.replace(report.clone());
        // the page and the overlay repaint by themselves while it plays
        if before.is_none_or(|r| shown(&r) != shown(&report) || r.at.elapsed() > Duration::from_secs(1)) {
            ctx.request_repaint();
        }
        true
    }
}

impl ReplayTraining {
    pub fn reports(&self) -> Reports {
        Reports(self.shared.clone())
    }

    /// Whether the overlay has a timeline to draw.
    pub fn on_screen(&self) -> bool {
        let shared = lock(&self.shared);
        shared.session.is_some() && shared.in_match && shared.report.as_ref().is_some_and(|r| r.at.elapsed() < Duration::from_secs(3))
    }

    /// Called every frame, on any page.
    pub fn tick(&mut self, ctx: &egui::Context, cooked: &Path, ws: &WsStatsClient) {
        {
            let mut shared = lock(&self.shared);
            if shared.cooked != cooked {
                shared.cooked = cooked.to_owned();
            }
        }
        if let Some(job) = &self.reading {
            match job.try_recv() {
                Ok(Ok(replay)) => {
                    self.reading = None;
                    self.status.clear();
                    // numbers the running match hasn't seen, also after Hebnix restarts
                    let first = SystemTime::now().duration_since(UNIX_EPOCH).map_or(1, |d| d.as_secs() % 8_000_000) as u32 + 1;
                    lock(&self.shared).session = Some(Session::new(Arc::new(replay), first));
                    self.opening = Some(Instant::now());
                    self.asked = None;
                }
                Ok(Err(error)) => (self.reading, self.status) = (None, error),
                Err(TryRecvError::Disconnected) => (self.reading, self.status) = (None, "This replay can't be read.".into()),
                Err(TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(50)),
            }
        }
        if let Some(job) = &self.patching {
            match job.try_recv() {
                Ok(Ok(on)) => (self.patching, self.status) = (None, if on { "Ready. Pick a replay below." } else { "Removed." }.into()),
                Ok(Err(error)) => (self.patching, self.status) = (None, error),
                Err(TryRecvError::Disconnected) => (self.patching, self.status) = (None, "The setup stopped.".into()),
                Err(TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(200)),
            }
        }
        if let Some(job) = &self.listing && let Ok(files) = job.try_recv() {
            (self.files, self.listing) = (files, None);
        }
        self.open_match(ctx, cooked, ws);
    }

    /// Send the game to the replay's map and mode once it can go there.
    fn open_match(&mut self, ctx: &egui::Context, cooked: &Path, ws: &WsStatsClient) {
        let Some(since) = self.opening else { return };
        ctx.request_repaint_after(Duration::from_millis(300));
        let target = {
            let shared = lock(&self.shared);
            match &shared.session {
                Some(s) if !shared.in_match => Some((s.replay.map.clone(), s.replay.mode, s.replay.game_tags())),
                _ => None,
            }
        };
        let Some((map, mode, tags)) = target else {
            (self.opening, self.asked) = (None, None);
            self.status.clear();
            return;
        };
        if since.elapsed() > OPEN_LIMIT {
            (self.opening, self.asked) = (None, None);
            self.status = "The match didn't open. Press Open match to try again.".into();
            return;
        }
        if !ws.connected() || self.asked.is_some_and(|at| at.elapsed() < Duration::from_secs(45)) {
            return;
        }
        // never pull anyone out of an online match
        let url = hebnix_sdk::log::current_map_url().unwrap_or_default();
        let here = url.split('?').next().unwrap_or_default();
        let offline = here.eq_ignore_ascii_case("MENU_Main_p") || url.to_ascii_lowercase().contains("gametags=freeplay");
        if !offline {
            self.status = "Go to the main menu or freeplay and the match opens by itself.".into();
            return;
        }
        let known = ["upk", "umap"].iter().any(|e| cooked.join(format!("{map}.{e}")).is_file());
        let result = if known { workshop_host::open_freeplay(cooked, &map, mode.game_info(), &tags) } else { Err(format!("Your game no longer has this replay's map ({map}).")) };
        match result.and_then(|command| ws.send_command(command).map_err(|e| e.to_string())) {
            Ok(()) => {
                self.asked = Some(Instant::now());
                self.status = format!("Opening {} in {}…", crate::map_name::display_map_name(&map), mode.label());
            }
            Err(error) => (self.opening, self.status) = (None, error),
        }
    }

    fn patch(&mut self, ctx: &egui::Context, on: bool) {
        if self.patching.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let cooked = lock(&self.shared).cooked.clone();
        let ctx = ctx.clone();
        self.patching = Some(rx);
        self.status = if on { "Setting up…" } else { "Removing…" }.into();
        std::thread::spawn(move || {
            let _turn = crate::patcher::patch_queue::PATCHES.lock_as("Replay Training");
            let result = if on {
                // the match is opened by the Freeplay patch
                let freeplay = if workshop_menu::read_solo_preferences(&cooked).0 { Ok(()) } else {
                    workshop_host::set_freeplay_patch(&cooked, true)
                        .and_then(|()| workshop_menu::store_solo_preferences(&cooked, true, "Freeplay", false))
                };
                freeplay.and_then(|()| replay_training_patch::enable(&cooked))
            } else {
                replay_training_patch::restore(&cooked)
            };
            let _ = tx.send(result.map(|()| on));
            ctx.request_repaint();
        });
    }

    /// Look into the package again whenever it was written since the last look. None until known.
    fn check_installed(&mut self, ctx: &egui::Context) -> Option<Patch> {
        if let Some(job) = &self.checking {
            match job.try_recv() {
                Ok(found) => (self.checking, self.installed) = (None, Some(found)),
                Err(TryRecvError::Disconnected) => self.checking = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        let cooked = lock(&self.shared).cooked.clone();
        let Ok(written) = cooked.join("TAGame.upk").metadata().and_then(|m| m.modified()) else { return Some(Patch::Absent) };
        if self.installed.is_none_or(|(at, _)| at != written) && self.checking.is_none() && self.patching.is_none() {
            let (tx, rx) = std::sync::mpsc::channel();
            let ctx = ctx.clone();
            self.checking = Some(rx);
            std::thread::spawn(move || {
                let _ = tx.send((written, replay_training_patch::state(&cooked)));
                ctx.request_repaint();
            });
        }
        self.installed.map(|(_, on)| on)
    }

    fn refresh(&mut self, ctx: &egui::Context) {
        let Some(folder) = self.folder.clone().filter(|_| self.listing.is_none()) else { return };
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        (self.listing, self.listed) = (Some(rx), Some(Instant::now()));
        std::thread::spawn(move || {
            let _ = tx.send(list(&folder));
            ctx.request_repaint();
        });
    }

    pub fn act(&mut self, action: Action, ctx: &egui::Context) {
        match action {
            Action::Install => self.patch(ctx, true),
            Action::Remove => self.patch(ctx, false),
            Action::Refresh => self.refresh(ctx),
            Action::Pick { index } => {
                let Some(path) = self.files.get(index).map(|f| f.path.clone()).filter(|_| self.reading.is_none()) else { return };
                if !self.working {
                    self.working = true;
                    let (weak, ctx) = (Arc::downgrade(&self.shared), ctx.clone());
                    let _ = std::thread::Builder::new().name("replay-training".into()).spawn(move || work(weak, ctx));
                }
                let (tx, rx) = std::sync::mpsc::channel();
                let ctx = ctx.clone();
                self.reading = Some(rx);
                self.status = "Reading the replay…".into();
                std::thread::spawn(move || {
                    let _ = tx.send(replay::read(&path));
                    ctx.request_repaint();
                });
            }
            Action::Open => (self.opening, self.asked) = (Some(Instant::now()), None),
            Action::Close => {
                lock(&self.shared).session = None;
                (self.opening, self.asked) = (None, None);
                self.status.clear();
            }
            play => {
                let mut shared = lock(&self.shared);
                let report = shared.report.clone();
                let Some(s) = shared.session.as_mut() else { return };
                let now = s.now(report.as_ref());
                match play {
                    Action::Take { player } => s.take(player, now),
                    Action::Seek { time } if time.is_finite() => s.go(time),
                    Action::Clip { start, end } if start.is_finite() && end.is_finite() => s.set_clip(start, end, now),
                    Action::Goal { index } => {
                        if let Some(goal) = s.replay.goals.get(index).map(|g| g.time) {
                            s.jump(goal - 11.0, goal + 1.0);
                        }
                    }
                    Action::Toggle => {
                        let paused = report.as_ref().filter(|r| r.running).map_or(s.paused, |r| r.paused);
                        s.set_paused(!paused);
                    }
                    Action::Restart => s.seek(s.clip.0),
                    _ => {}
                }
            }
        }
        ctx.request_repaint();
    }

    pub fn web_snapshot(&mut self, folder: Result<PathBuf, String>, ws: &WsStatsClient, overlay: bool, ctx: &egui::Context) -> Value {
        let mut error = None;
        match folder {
            Ok(folder) if self.folder.as_ref() != Some(&folder) => {
                self.folder = Some(folder);
                self.refresh(ctx);
            }
            Err(message) => error = Some(message),
            // a match played meanwhile adds a replay
            _ if self.listed.is_some_and(|at| at.elapsed() > Duration::from_secs(20)) && lock(&self.shared).session.is_none() => self.refresh(ctx),
            _ => {}
        }
        let installed = self.check_installed(ctx);
        let shared = lock(&self.shared);
        let report = shared.report.as_ref().filter(|r| r.at.elapsed() < Duration::from_secs(3));
        let running = hebnix_sdk::process::is_rocket_league_running();
        let session = shared.session.as_ref().map(|s| {
            let r = &s.replay;
            let playing = shared.in_match && report.is_some_and(|r| r.running && r.loaded);
            ctx.request_repaint_after(Duration::from_millis(if playing { 60 } else { 500 }));
            json!({
                "title": r.title, "map": crate::map_name::display_map_name(&r.map), "mode": r.mode.label(), "duration": r.duration,
                "players": r.players.iter().map(|p| json!({ "name": p.name, "team": p.team })).collect::<Vec<_>>(),
                "goals": r.goals.iter().map(|g| json!({ "time": g.time, "player": g.player, "team": g.team, "clock": clock(g.time) })).collect::<Vec<_>>(),
                "taken": s.taken, "start": s.clip.0, "end": s.clip.1, "now": s.now(report), "clock": clock(s.now(report)),
                "range": format!("{} – {} ({:.0} s)", clock(s.clip.0), clock(s.clip.1), s.clip.1 - s.clip.0),
                "paused": report.filter(|r| r.running).map_or(s.paused, |r| r.paused),
                "live": report.is_some_and(|r| r.live), "playing": playing, "longest": LONGEST,
                "waiting": if playing { "" }
                    else if !running { "Start Rocket League. The match opens by itself at the main menu." }
                    else if !ws.connected() { "Waiting for Rocket League to answer…" }
                    else if !shared.in_match { if self.opening.is_some() { "Opening the match…" } else { "The match isn't open." } }
                    else if report.is_none() { "The match is loading…" }
                    else { "Loading the replay into the match…" },
            })
        });
        let files: Vec<_> = if session.is_some() { Vec::new() } else { self.files.iter().map(|f| f.row.clone()).collect() };
        json!({
            "page": "replay-training", "installed": installed.map(|patch| patch == Patch::Ready), "outdated": installed == Some(Patch::Outdated), "overlay": overlay, "gameRunning": running,
            "busy": self.patching.is_some() || self.reading.is_some(), "listing": self.listing.is_some(), "files": files,
            "session": session, "opening": self.opening.is_some(), "status": shared.trouble.clone().unwrap_or_else(|| self.status.clone()), "error": error,
            "hints": HINTS,
        })
    }

    /// The timeline over the game: where you are, who you are, and the keys.
    pub fn draw(&self, width: f32, height: f32) {
        use crate::overlay::{Rgba, text};
        #[cfg(target_os = "windows")]
        use crate::overlay::rect;
        // Linux's `rect` is the plain one; this takes the same arguments as Windows'
        #[cfg(target_os = "linux")]
        use crate::overlay::rect_styled as rect;
        let shared = lock(&self.shared);
        let Some(s) = shared.session.as_ref() else { return };
        let report = shared.report.as_ref();
        let now = s.now(report);
        let held = report.is_some_and(|r| r.running && r.paused);
        let scale = (height / 1080.0).clamp(0.6, 2.0);
        let none = Rgba(0, 0, 0, 0);
        let (blue, orange, white, soft) = (Rgba(61, 139, 255, 255), Rgba(255, 145, 50, 255), Rgba(255, 255, 255, 255), Rgba(200, 210, 225, 220));
        let team = |t: u8| if t == 0 { blue } else { orange };
        let (w, h) = (720.0 * scale, if held || s.taken.is_none() { 86.0 } else { 50.0 } * scale);
        let (x, y) = ((width - w) / 2.0, height - h - 26.0 * scale);
        rect(x, y, w, h, Rgba(10, 16, 28, 205), none, 0.0, true, 10.0 * scale);
        let (who, colour) = s.taken.and_then(|p| s.replay.players.get(p)).map_or(("Watching".to_string(), white), |p| (p.name.clone(), team(p.team)));
        let line = y + 9.0 * scale;
        text(x + 14.0 * scale, line, &who, colour, 16.0 * scale, "left", "", true, Some((w * 0.45, 24.0 * scale)));
        let state = if !report.is_some_and(|r| r.running && r.loaded) { "Loading" }
            else if held && s.taken.is_some() { "Drive to start, steer to scrub" }
            else if held { "Paused" }
            else if report.is_some_and(|r| r.live) { "Your play" } else { "Replay" };
        text(x + w - 14.0 * scale, line, &format!("{state}   {} / {}", clock(now), clock(s.replay.duration)), soft, 14.0 * scale, "right", "", false, None);
        // the clip, so its 30 seconds get the whole width
        let (bx, bw, by, bh) = (x + 14.0 * scale, w - 28.0 * scale, y + 35.0 * scale, 6.0 * scale);
        let long = (s.clip.1 - s.clip.0).max(0.1);
        let at = |t: f64| bx + (((t - s.clip.0) / long).clamp(0.0, 1.0) as f32) * bw;
        rect(bx, by, bw, bh, Rgba(70, 84, 108, 230), none, 0.0, true, 3.0 * scale);
        rect(bx, by, at(now) - bx, bh, white, none, 0.0, true, 3.0 * scale);
        for goal in s.replay.goals.iter().filter(|g| g.time >= s.clip.0 && g.time <= s.clip.1) {
            rect(at(goal.time) - 2.0 * scale, by - 4.0 * scale, 4.0 * scale, bh + 8.0 * scale, team(goal.team), none, 0.0, true, 2.0 * scale);
        }
        if held || s.taken.is_none() {
            let hints: Vec<_> = HINTS.iter().map(|(key, what)| format!("{key} {what}")).collect();
            text(x + w / 2.0, y + 56.0 * scale, &hints.join("    "), soft, 11.5 * scale, "center", "", false, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use replay::{Goal, Mode, Player};

    fn session(duration: f64) -> Session {
        let count = (duration * RATE) as usize + 1;
        let player = |name: &str, team| Player { name: name.into(), team, samples: vec![None; count], touches: Vec::new(), look: Default::default() };
        let replay = Replay {
            title: "t".into(), map: "Stadium_P".into(), mode: Mode::Soccar, players: vec![player("a", 0), player("b", 1)],
            ball: vec![None; count], seek: Vec::new(), rules: Default::default(), goals: vec![Goal { time: 100.0, player: "a".into(), team: 0 }], duration,
        };
        Session::new(Arc::new(replay), 7)
    }

    #[test]
    fn the_clip_never_outgrows_the_limit() {
        let mut s = session(300.0);
        assert_eq!(s.clip, (89.0, 101.0));
        for (start, end) in [(0.0, 300.0), (-20.0, 5.0), (299.9, 500.0), (50.0, 40.0), (280.0, 310.0)] {
            s.set_clip(start, end, 0.0);
            let (a, b) = s.clip;
            assert!(a >= 0.0 && b <= 300.0 && b - a >= SHORTEST - 1.0e-9 && b - a <= LONGEST + 1.0e-9, "{start} {end}: {a} {b}");
            assert!(s.seek_to >= a && s.seek_to <= b);
        }
        // scrubbing past an edge takes the clip along at the same length
        s.jump(100.0, 110.0);
        s.go(130.0);
        assert_eq!(s.clip, (120.0, 130.0));
        s.go(50.0);
        assert_eq!(s.clip, (50.0, 60.0));
    }

    #[test]
    fn trimming_needs_no_new_piece_and_moving_does() {
        let mut s = session(300.0);
        let (start, end) = s.wanted().unwrap();
        assert!(start <= 89.0 && end >= 101.0 && end - start <= LONGEST + 1.0e-9);
        s.given = Some((start, end));
        assert_eq!(s.wanted(), None);
        s.set_clip(90.0, 95.0, 91.0);
        assert_eq!(s.wanted(), None);
        s.jump(200.0, 210.0);
        assert!(s.wanted().is_some());
        // a replay shorter than the limit fits whole
        let mut short = session(4.0);
        let piece = short.wanted().unwrap();
        assert!(piece.0 >= 0.0 && piece.1 <= 4.0);
        short.given = Some(piece);
        assert_eq!(short.wanted(), None);
    }

    #[test]
    fn a_report_counts_without_the_ui() {
        let training = ReplayTraining::default();
        let (reports, ctx) = (training.reports(), egui::Context::default());
        let line = br#"{"Event":"HebnixReplayTraining","Data":{"version":3,"time":4.5,"paused":"False","live":"True","running":"True","player":1.0,"session":9.0,"seek":12.0,"bots":2,"loaded":900,"balls":450,"state":"Active"}}"#;
        assert!(reports.take(&hebnix_sdk::stats::parse_message(line).unwrap(), &ctx));
        assert!(!reports.take(&StatsEvent::simple("UpdateState"), &ctx));
        let report = lock(&training.shared).report.clone().unwrap();
        assert_eq!((report.time, report.session, report.seek), (4.5, 9, 12));
        assert!(report.running && report.live && report.loaded && !report.paused);
    }

    #[test]
    fn a_clip_of_any_place_and_length_fits_its_piece() {
        for tenth in 0..3000 {
            for long in [1.0, 12.0, 29.99, LONGEST] {
                let mut s = session(300.0);
                let start = f64::from(tenth) * 0.1003;
                s.set_clip(start, start + long, 0.0);
                // else the piece is written over and over, and the controls wait for it for good
                s.given = s.wanted();
                assert_eq!(s.wanted(), None, "{:?} in {:?}", s.clip, s.given);
            }
        }
    }

    #[test]
    fn the_controls_are_where_the_patch_looks() {
        let mut s = session(300.0);
        s.given = s.wanted();
        s.take(Some(1), 95.0);
        let control: Value = s.control(true, 3);
        let inputs = control["Inputs"].as_array().unwrap();
        // two of settings, one a player, one to hold a car still
        assert_eq!(inputs.len(), 2 + 2 + 1);
        assert_eq!(inputs[0]["Yaw"], 1.0);
        assert_eq!(inputs[0]["bHandbrake"], true);
        assert_eq!(inputs[0]["bJump"], true);
        assert_eq!(inputs[0]["Roll"], 95.0 - s.given.unwrap().0);
        assert_eq!(inputs[1]["Throttle"], 2.0);
        assert_eq!(inputs[1]["Steer"], 901.0);
        assert_eq!(inputs[3]["Throttle"], 1.0);
        // every field of every entry, or the game would keep an old value
        assert!(inputs.iter().all(|entry| entry.as_object().unwrap().len() == 14));
    }

    #[test]
    fn only_the_right_offline_match_counts() {
        let url = "Stadium_P?Name=x?Game=TAGame.GameInfo_Basketball_TA?GameTags=Freeplay,Foo";
        assert!(is_match(url, "stadium_p", "GameInfo_Basketball_TA", "Freeplay"));
        assert!(!is_match(url, "stadium_p", "GameInfo_Soccar_TA", "Freeplay"));
        assert!(!is_match(url, "Park_P", "GameInfo_Basketball_TA", "Freeplay"));
        assert!(!is_match(url, "stadium_p", "GameInfo_Basketball_TA", "Freeplay,UnlimitedBooster"), "a mutator is missing");
        assert!(!is_match("Stadium_P?Game=TAGame.GameInfo_Basketball_TA", "Stadium_P", "GameInfo_Basketball_TA", "Freeplay"));
        let url = "Park_P?Game=TAGame.GameInfo_Soccar_TA?GameTags=Freeplay,UnlimitedBooster";
        assert!(is_match(url, "Park_P", "GameInfo_Soccar_TA", "Freeplay,UnlimitedBooster"));
        assert!(!is_match(url, "Park_P", "GameInfo_Soccar_TA", "Freeplay"), "one too many");
    }
}