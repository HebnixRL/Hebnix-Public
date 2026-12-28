//! The dolly cam in Replays > Replay Timeline: fly the camera of an opened replay along keyframes. This side keeps the
//! keyframes, works out the path between them and writes it where the game reads it; see
//! ext-patches/dolly-cam.lua for the game's side, which reports where its camera is.
mod path;

use crate::patcher::dolly_cam_patch::{self, State as Patch};
use crate::web_actions::{DollyCamAction as Action, DollyCurve as Curve};
use eframe::egui;
use hebnix_sdk::stats::StatsEvent;
use path::{Key, Pose};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const EVENT: &str = "HebnixDollyCam";
const CONTROL: &str = "HbxDolly.txt";
const DATA: &str = "HbxDollyPath.txt";
/// A replay that hasn't said anything for this long was closed.
const QUIET: Duration = Duration::from_secs(2);
/// "Here" for the keys that take the nearest keyframe, in seconds.
const NEAR: f64 = 1.0;

/// What the game last said about its replay and camera, all of it from one frame.
#[derive(Clone)]
struct Report {
    at: Instant,
    frame: i64,
    frames: i64,
    fps: f64,
    time: f64,
    pose: Pose,
    /// The free camera, the only one that follows a path.
    fly: bool,
    /// Which path the game has, and how many points of it made it there.
    path: u32,
    points: usize,
}

/// Standing on one keyframe until the game shows it, then the camera is free again.
struct Visit {
    key: Key,
    since: Instant,
}

/// What the writer thread, the page and the overlay share.
struct Shared {
    cooked: PathBuf,
    report: Option<Report>,
    /// Where every replay's keyframes and settings are kept, a file each.
    store: PathBuf,
    /// What the game says of the replay, which tells most of them apart but doesn't name them.
    header: String,
    /// When a replay may have been opened: its name is looked up after that.
    opened: Option<Instant>,
    /// The open replay's name, empty until known. What follows is its own.
    replay: String,
    keys: Vec<Key>,
    /// Its file with the last change, until the worker wrote it.
    unsaved: Option<(PathBuf, String)>,
    save_trouble: Option<String>,
    location: Curve,
    rotation: Curve,
    /// The camera follows the path whenever playback is inside it.
    on: bool,
    visit: Option<Visit>,
    /// Counts changes to what the game should have; `written` is the one its file has.
    change: u32,
    written: u32,
    seek: u32,
    seek_to: i64,
    /// The path as it is drawn.
    line: Vec<(f64, Pose)>,
    /// The in-game display.
    shown: bool,
    /// What the last key or button did.
    note: String,
    trouble: Option<String>,
}

impl Default for Shared {
    fn default() -> Self {
        // numbers the running game hasn't seen, also after Hebnix restarts, and small enough for its floats
        let first = SystemTime::now().duration_since(UNIX_EPOCH).map_or(1, |d| d.as_secs() % 8_000_000) as u32 + 2;
        Self {
            cooked: PathBuf::new(), report: None, store: PathBuf::new(), header: String::new(), opened: None, replay: String::new(), keys: Vec::new(),
            unsaved: None, save_trouble: None, location: Curve::Spline, rotation: Curve::Spline,
            on: false, visit: None, change: first, written: first - 1, seek: first, seek_to: -1, line: Vec::new(), shown: true, note: String::new(), trouble: None,
        }
    }
}

impl Shared {
    fn live(&self) -> Option<&Report> {
        self.report.as_ref().filter(|r| r.at.elapsed() < QUIET)
    }

    fn keys(&self) -> &[Key] {
        &self.keys
    }

    /// The keyframes or the way between them changed.
    fn changed(&mut self) {
        self.line = path::sample(self.keys(), self.location, self.rotation);
        self.change += 1;
        if self.line.is_empty() {
            self.on = false;
        }
    }

    /// Something of this replay's own changed: keep it.
    fn keep(&mut self) {
        if !self.replay.is_empty() {
            let file = json!({ "replay": self.replay, "location": self.location, "rotation": self.rotation, "shown": self.shown, "keys": path::to_json(&self.keys) });
            self.unsaved = Some((self.file(), serde_json::to_string_pretty(&file).unwrap_or_default()));
        }
    }

    fn edited(&mut self) {
        self.changed();
        self.keep();
    }

    fn file(&self) -> PathBuf {
        let readable: String = self.replay.chars().take(60).map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect();
        self.store.join(format!("{readable}-{:08x}.json", crc32fast::hash(self.replay.as_bytes())))
    }

    /// Back to nothing, as for a replay never seen before.
    fn close(&mut self) {
        self.replay.clear();
        self.keys.clear();
        (self.location, self.rotation, self.shown) = (Curve::Spline, Curve::Spline, true);
        (self.on, self.visit) = (false, None);
        self.note.clear();
        self.changed();
    }

    /// This replay is open: bring back what was made for it.
    fn open(&mut self, name: String) {
        if name == self.replay {
            return;
        }
        self.close();
        self.replay = name;
        let file = self.file();
        let Ok(text) = std::fs::read_to_string(&file) else { return };
        let read = serde_json::from_str::<Value>(&text).map_err(|e| e.to_string()).and_then(|saved| Ok((path::from_json(&saved["keys"])?, saved)));
        match read {
            Ok((keys, saved)) => {
                let curve = |key: &str| serde_json::from_value(saved[key].clone()).unwrap_or(Curve::Spline);
                (self.location, self.rotation, self.shown) = (curve("location"), curve("rotation"), saved["shown"].as_bool().unwrap_or(true));
                self.keys = keys;
                self.changed();
                if !self.keys.is_empty() {
                    self.say(format!("{} keyframes restored.", self.keys.len()));
                }
            }
            Err(_) => {
                // the next change would write over it
                let _ = std::fs::rename(&file, file.with_extension("json.bad"));
                self.say("This replay's saved path can't be read, so it starts empty.");
            }
        }
    }

    fn say(&mut self, note: impl Into<String>) {
        self.note = note.into();
    }

    fn hear(&mut self, report: Report, header: String) {
        let silence = self.report.as_ref().map_or(Duration::MAX, |r| r.at.elapsed());
        if header != self.header {
            self.header = header;
            self.close();
            self.opened = Some(Instant::now());
        } else if silence > Duration::from_millis(700) {
            // the game always goes quiet to load a replay, which can be another one just as long
            self.opened = Some(Instant::now());
            if silence > QUIET {
                (self.on, self.visit) = (false, None);
                self.change += 1;
            }
        }
        let there = self.visit.as_ref().is_some_and(|v| {
            let arrived = report.path == self.written && self.change == self.written && report.frame == v.key.frame
                && (0..3).all(|i| (report.pose[i] - v.key.pose[i]).abs() < 1.0);
            arrived || v.since.elapsed() > Duration::from_millis(1500)
        });
        self.report = Some(report);
        if there {
            self.visit = None;
            self.change += 1;
        }
    }

    fn add(&mut self) {
        let Some(r) = self.live().cloned() else { return };
        if self.replay.is_empty() {
            self.say("One moment, Hebnix is still finding out which replay this is.");
            return;
        }
        path::insert(&mut self.keys, Key { frame: r.frame, time: r.time, pose: r.pose });
        self.edited();
        let count = self.keys().len();
        self.say(if count == 1 { "Keyframe added. Go to another moment and add the next one.".into() } else { format!("Keyframe added, {count} in all.") });
    }

    fn remove(&mut self, index: usize) {
        if index < self.keys.len() {
            self.keys.remove(index);
            self.edited();
            self.say("Keyframe removed.");
        }
    }

    fn seek(&mut self, frame: i64) {
        self.seek += 1;
        self.seek_to = frame.max(0);
    }

    fn go(&mut self, index: usize) {
        let Some(key) = self.keys().get(index).copied() else { return };
        self.on = false;
        self.seek(key.frame);
        self.visit = Some(Visit { key, since: Instant::now() });
        self.change += 1;
        self.say(format!("Keyframe {} of {}.", index + 1, self.keys().len()));
    }

    fn play(&mut self, on: bool) {
        if !on {
            self.on = false;
            self.say("The camera is yours.");
        } else if self.line.is_empty() {
            self.say("Add at least two keyframes first.");
        } else {
            if self.visit.take().is_some() {
                self.change += 1;
            }
            self.on = true;
            // playback that is on the path already just goes on
            if !self.following() {
                self.seek(self.keys()[0].frame);
            }
            self.say("Following the path.");
        }
    }

    /// The keyframe nearest to where playback is.
    fn nearest(&self) -> Option<(usize, f64)> {
        let now = self.live()?.time;
        self.keys().iter().map(|k| (k.time - now).abs()).enumerate().min_by(|a, b| a.1.total_cmp(&b.1))
    }

    fn step(&mut self, forward: bool) {
        // while one is still being gone to, count from that one
        let Some(now) = self.visit.as_ref().map(|v| v.key.time).or_else(|| self.live().map(|r| r.time)) else { return };
        let keys = self.keys();
        let next = if forward { keys.iter().position(|k| k.time > now + 0.05) } else { keys.iter().rposition(|k| k.time < now - 0.05) };
        if let Some(next) = next {
            self.go(next);
        }
    }

    /// The camera is on the path right now.
    fn following(&self) -> bool {
        self.on && self.live().is_some_and(|r| r.fly && self.line.first().zip(self.line.last()).is_some_and(|(a, b)| r.time >= a.0 && r.time <= b.0))
    }

    /// The path the game should have.
    fn wanted(&self) -> Vec<(f64, Pose)> {
        match &self.visit {
            // whatever the time, stand there
            Some(visit) => {
                let mut pose = visit.key.pose;
                for angle in &mut pose[3..6] {
                    *angle = (*angle + 32768.0).rem_euclid(65536.0) - 32768.0;
                }
                vec![(-100_000.0, pose), (100_000.0, pose)]
            }
            None => self.line.clone(),
        }
    }

    /// The controls, for CameraTrackPoint_TA. `beat` changes to show Hebnix is still here.
    fn control(&self, beat: u32) -> Value {
        // never follow the path before last
        let active = (self.on || self.visit.is_some()) && self.change == self.written;
        json!({
            "FOV": self.written, "Time": self.seek,
            "Location": {
                "X": f64::from(beat) * if active { 1.0 } else { -1.0 }, "Y": self.seek_to,
                // often enough to draw the path with, which nobody sees while the camera is on it
                "Z": if self.shown && !self.line.is_empty() && !self.following() { 0.012 } else { 0.05 },
            },
        })
    }
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(|e| e.into_inner())
}

fn folder_of(cooked: &Path) -> Option<PathBuf> {
    cooked.is_dir().then(|| cooked.parent().map(Path::to_path_buf)).flatten()
}

/// Replace the file in one step, so the game never reads half of it.
fn write(path: &Path, text: &str) -> std::io::Result<()> {
    let temp = path.with_extension("tmp");
    std::fs::write(&temp, text)?;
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

/// Write the last change to its replay's file.
fn store(state: &Mutex<Shared>) {
    let Some((file, text)) = lock(state).unsaved.take() else { return };
    let result = file.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| write(&file, &text));
    lock(state).save_trouble = result.err().map(|e| format!("Could not save this replay's path: {e}"));
}

/// Find out which replay is open from the game's log, the only place that names its file.
fn recognise(state: &Mutex<Shared>, looked: &mut Option<(Instant, Instant)>) {
    let Some(opened) = lock(state).opened else { return };
    if looked.is_some_and(|(of, at)| of == opened && at.elapsed() < Duration::from_secs(1)) {
        return;
    }
    let name = crate::replay_timeline::current_replay_from_log().and_then(|file| Some(file.file_stem()?.to_str()?.to_lowercase()));
    *looked = Some((opened, Instant::now()));
    let mut now = lock(state);
    // unless yet another one was opened meanwhile
    if now.opened != Some(opened) {
        return;
    }
    let age = opened.elapsed();
    match name.filter(|name| !name.is_empty()) {
        Some(name) => now.open(name),
        // no name to be had: what the game says of it has to do
        None if now.replay.is_empty() && age > Duration::from_secs(3) => { let header = now.header.clone(); now.open(header) }
        None => {}
    }
    // the log can be a moment behind, so it is looked at a few times
    if age > Duration::from_secs(4) {
        now.opened = None;
    }
}

/// Keep the game's files up to date and watch the keys. Lives as long as the page's state.
fn work(shared: Weak<Mutex<Shared>>, ctx: egui::Context) {
    let mut keys = Keys::default();
    let (mut beat, mut beat_at) = (1u32, Instant::now());
    let mut sent = String::new();
    let mut looked = None;
    while let Some(state) = shared.upgrade() {
        store(&state);
        let folder = {
            let now = lock(&state);
            now.live().and_then(|_| folder_of(&now.cooked))
        };
        let Some(folder) = folder else {
            keys.0.clear();
            sent.clear();
            drop(state);
            std::thread::sleep(Duration::from_millis(200));
            continue;
        };
        recognise(&state, &mut looked);
        if hebnix_sdk::process::is_rocket_league_focused() {
            if keys.poll(&mut lock(&state)) {
                ctx.request_repaint();
            }
        } else {
            // what is held when the game comes back counts as already pressed
            keys.0.clear();
        }
        let path = {
            let now = lock(&state);
            (now.change != now.written).then(|| (now.change, now.wanted()))
        };
        if let Some((change, path)) = path {
            let result = write(&folder.join(DATA), &path::for_game(&path));
            let mut now = lock(&state);
            now.trouble = result.as_ref().err().map(|e| format!("Could not write to the game folder: {e}"));
            if result.is_ok() {
                now.written = change;
            }
        }
        if beat_at.elapsed() > Duration::from_millis(500) {
            (beat, beat_at) = (beat % 1_000_000 + 1, Instant::now());
        }
        let text = lock(&state).control(beat).to_string();
        if text != sent && write(&folder.join(CONTROL), &text).is_ok() {
            sent = text;
        }
        drop(state);
        std::thread::sleep(Duration::from_millis(15));
    }
}

/// The keys that work in an opened replay.
const HINTS: [(&str, &str); 5] = [
    ("Insert", "Add keyframe"), ("Delete", "Remove keyframe"), ("Home", "Follow path / stop"), ("Page Up / Down", "Previous / next keyframe"), ("End", "Show / hide this"),
];

#[derive(Default)]
struct Keys(HashMap<&'static str, bool>);

impl Keys {
    /// True when a key did something.
    fn poll(&mut self, shared: &mut Shared) -> bool {
        let mut hit = false;
        for key in ["insert", "delete", "home", "end", "page up", "page down"] {
            let now = hebnix_sdk::input::is_key_pressed(key);
            // seen for the first time counts as already down
            if !now || self.0.insert(key, now).unwrap_or(true) {
                self.0.insert(key, now);
                continue;
            }
            hit = true;
            match key {
                "insert" => shared.add(),
                "delete" => match shared.nearest().filter(|(_, away)| *away < NEAR) {
                    Some((index, _)) => shared.remove(index),
                    None => shared.say("No keyframe here. Page Up and Page Down go to one."),
                },
                "home" => shared.play(!shared.on),
                "end" => {
                    shared.shown = !shared.shown;
                    shared.keep();
                }
                _ => shared.step(key == "page down"),
            }
        }
        hit
    }
}

fn clock(seconds: f64) -> String {
    let hundredths = (seconds.max(0.0) * 100.0).round() as u64;
    format!("{}:{:02}.{:02}", hundredths / 6000, hundredths / 100 % 60, hundredths % 100)
}

/// Takes in what the game says, on the thread that hears it.
pub struct Reports(Arc<Mutex<Shared>>);

impl Reports {
    /// A line from the game. True when it was this feature's.
    pub fn take(&self, event: &StatsEvent, ctx: &egui::Context) -> bool {
        if event.event_type != EVENT {
            return false;
        }
        // the game writes numbers and True/False as text
        let number = |key: &str| event.raw_data.get(key).and_then(|v| v.as_f64().or_else(|| v.as_str()?.parse().ok())).unwrap_or(0.0);
        let report = Report {
            at: Instant::now(),
            frame: number("frame") as i64,
            frames: number("frames") as i64,
            fps: number("fps"),
            time: number("time"),
            pose: ["x", "y", "z", "pitch", "yaw", "roll", "fov"].map(number),
            fly: event.raw_data.get("fly").is_some_and(|v| v.as_bool().unwrap_or_else(|| v.as_str().is_some_and(|s| s.eq_ignore_ascii_case("true")))),
            path: number("path") as u32,
            points: number("points") as usize,
        };
        // the match can be empty, the length tells most replays apart then
        let header = format!("{}/{}", event.raw_data["match"].as_str().unwrap_or_default(), report.frames);
        let mut shared = lock(&self.0);
        // the page and the overlay repaint by themselves while a replay is open
        let news = shared.live().is_none_or(|r| r.fly != report.fly) || shared.header != header;
        shared.hear(report, header);
        drop(shared);
        if news {
            ctx.request_repaint();
        }
        true
    }
}

pub struct DollyCam {
    shared: Arc<Mutex<Shared>>,
    working: bool,
    patching: Option<Receiver<Result<bool, String>>>,
    saving: Option<Receiver<Option<Result<(), String>>>>,
    /// Which patch the package holds, for the package as it was at that time.
    installed: Option<(SystemTime, Patch)>,
    checking: Option<Receiver<(SystemTime, Patch)>>,
    status: String,
}

impl DollyCam {
    /// `base` is Hebnix's own folder.
    pub fn new(base: &Path) -> Self {
        let shared = Shared { store: base.join("dolly-cam"), ..Shared::default() };
        Self { shared: Arc::new(Mutex::new(shared)), working: false, patching: None, saving: None, installed: None, checking: None, status: String::new() }
    }
}

impl Drop for DollyCam {
    fn drop(&mut self) {
        store(&self.shared);
        // the game notices the silence and lets the camera go; the files shouldn't outlive that
        if let Some(folder) = folder_of(&lock(&self.shared).cooked) {
            let _ = std::fs::remove_file(folder.join(CONTROL));
            let _ = std::fs::remove_file(folder.join(DATA));
        }
    }
}

impl DollyCam {
    pub fn reports(&self) -> Reports {
        Reports(self.shared.clone())
    }

    /// Whether the overlay has something to draw. Not while the camera flies: that is the shot.
    pub fn on_screen(&self) -> bool {
        let shared = lock(&self.shared);
        shared.shown && shared.live().is_some() && !shared.following()
    }

    /// Called every frame, on any page.
    pub fn tick(&mut self, ctx: &egui::Context, cooked: &Path) {
        let live = {
            let mut shared = lock(&self.shared);
            if shared.cooked != cooked {
                shared.cooked = cooked.to_owned();
            }
            shared.live().is_some()
        };
        // nothing to do before the first replay is opened
        if live && !self.working {
            self.working = true;
            let (weak, ctx) = (Arc::downgrade(&self.shared), ctx.clone());
            let _ = std::thread::Builder::new().name("dolly-cam".into()).spawn(move || work(weak, ctx));
        }
        if let Some(job) = &self.patching {
            match job.try_recv() {
                Ok(Ok(on)) => (self.patching, self.status) = (None, if on { "Ready. Open a replay in the game." } else { "Removed." }.into()),
                Ok(Err(error)) => (self.patching, self.status) = (None, error),
                Err(TryRecvError::Disconnected) => (self.patching, self.status) = (None, "The setup stopped.".into()),
                Err(TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(200)),
            }
        }
        if let Some(job) = &self.saving {
            match job.try_recv() {
                Ok(Some(result)) => {
                    self.saving = None;
                    lock(&self.shared).say(result.map_or_else(|e| e, |()| "Path saved.".into()));
                }
                Ok(None) | Err(TryRecvError::Disconnected) => self.saving = None,
                Err(TryRecvError::Empty) => {}
            }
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
            let _turn = crate::patcher::patch_queue::PATCHES.lock_as("Dolly Cam");
            let result = if on { dolly_cam_patch::enable(&cooked) } else { dolly_cam_patch::restore(&cooked) };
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
                let _ = tx.send((written, dolly_cam_patch::state(&cooked)));
                ctx.request_repaint();
            });
        }
        self.installed.map(|(_, on)| on)
    }

    fn save(&mut self, ctx: &egui::Context) {
        let keys = lock(&self.shared).keys().to_vec();
        if keys.is_empty() || self.saving.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        self.saving = Some(rx);
        // its own thread, for the reasons in file_pick
        std::thread::spawn(move || {
            let dialog = crate::winutil::parent_file_dialog(rfd::FileDialog::new()).add_filter("Camera path", &["json"]).set_file_name("camera-path.json");
            let _ = tx.send(dialog.save_file().map(|file| std::fs::write(file, path::save(&keys)).map_err(|e| format!("The path wasn't saved: {e}"))));
            ctx.request_repaint();
        });
    }

    fn load(&mut self) {
        let Some(file) = crate::file_pick::file("dolly-cam", rfd::FileDialog::new().add_filter("Camera path", &["json"])) else { return };
        let read = std::fs::read_to_string(file).map_err(|e| format!("The file can't be read: {e}")).and_then(|text| path::load(&text));
        let mut shared = lock(&self.shared);
        let Some(report) = shared.live().cloned() else {
            shared.say("Open the replay first.");
            return;
        };
        if shared.replay.is_empty() {
            return;
        }
        match read {
            Ok(mut keys) => {
                path::onto_clock(&mut keys, report.frame, report.time, report.fps);
                let outside = keys.iter().any(|k| k.frame < 0 || k.frame > report.frames);
                let count = keys.len();
                shared.keys = keys;
                shared.edited();
                shared.say(if outside { "Path loaded, but parts of it lie outside this replay. Is it from another one?".into() } else { format!("Path loaded, {count} keyframes.") });
            }
            Err(error) => shared.say(error),
        }
    }

    pub fn act(&mut self, action: Action, ctx: &egui::Context) {
        match action {
            Action::Install => self.patch(ctx, true),
            Action::Remove => self.patch(ctx, false),
            Action::Save => self.save(ctx),
            Action::Load => self.load(),
            other => {
                let mut shared = lock(&self.shared);
                match other {
                    // all of it belongs to the open replay
                    _ if shared.live().is_none() || shared.replay.is_empty() => {}
                    Action::Overlay { on } => {
                        shared.shown = on;
                        shared.keep();
                    }
                    Action::Curves { location, rotation } => {
                        (shared.location, shared.rotation) = (location, rotation);
                        shared.edited();
                    }
                    Action::Add => shared.add(),
                    Action::Delete { index } => shared.remove(index),
                    Action::Go { index } => shared.go(index),
                    Action::Clear => {
                        shared.keys.clear();
                        shared.edited();
                        shared.say("All keyframes removed.");
                    }
                    Action::Play { on } => shared.play(on),
                    _ => {}
                }
            }
        }
        ctx.request_repaint();
    }

    /// The dolly cam's part of the Replay Timeline page.
    pub fn web_snapshot(&mut self, ctx: &egui::Context) -> Value {
        let installed = self.check_installed(ctx);
        let shared = lock(&self.shared);
        let live = shared.live();
        ctx.request_repaint_after(Duration::from_millis(250));
        // the path has been there for a while and the game still has nothing of it
        let lost = live.is_some_and(|r| shared.on && r.path == shared.written && r.points == 0);
        json!({
            "installed": installed.map(|patch| patch == Patch::Ready), "outdated": installed == Some(Patch::Outdated),
            "gameRunning": hebnix_sdk::process::is_rocket_league_running(), "busy": self.patching.is_some(), "status": self.status,
            "open": live.is_some() && !shared.replay.is_empty(), "fly": live.is_some_and(|r| r.fly), "on": shared.on, "overlay": shared.shown,
            "location": shared.location, "rotation": shared.rotation,
            "note": if lost { "The game could not read the path." } else { shared.trouble.as_deref().or(shared.save_trouble.as_deref()).unwrap_or(&shared.note) },
            "keys": shared.keys().iter().map(|k| json!({ "clock": clock(k.time), "frame": k.frame, "fov": k.pose[6].round() })).collect::<Vec<_>>(),
            "hints": HINTS,
        })
    }

    /// The path in the game's world, and the keys.
    pub fn draw(&self, width: f32, height: f32) {
        use crate::overlay::{Rgba, circle, line, text};
        #[cfg(target_os = "windows")]
        use crate::overlay::rect;
        // Linux's `rect` is the plain one; this takes the same arguments as Windows'
        #[cfg(target_os = "linux")]
        use crate::overlay::rect_styled as rect;
        let shared = lock(&self.shared);
        let Some(r) = shared.live() else { return };
        let scale = (height / 1080.0).clamp(0.6, 2.0);
        let (blue, red, white, soft) = (Rgba(61, 139, 255, 255), Rgba(255, 70, 70, 255), Rgba(255, 255, 255, 255), Rgba(200, 210, 225, 220));
        let see = |pose: &Pose| path::project(&r.pose, [pose[0], pose[1], pose[2]], width, height)
            // far off the screen a line only costs time
            .filter(|(x, y)| x.abs() < width * 4.0 && y.abs() < height * 4.0);
        let each = (shared.line.len() / 400).max(1);
        let mut before = None;
        for (time, pose) in shared.line.iter().step_by(each).chain(shared.line.last()) {
            let point = see(pose);
            if let (Some((x1, y1)), Some((x2, y2))) = (before, point) {
                line(x1, y1, x2, y2, if (time - r.time).abs() < 0.25 { red } else { blue }, 3.0 * scale);
            }
            before = point;
        }
        for (index, key) in shared.keys().iter().enumerate() {
            // the camera would sit inside the marker of the keyframe it is at
            if let Some((x, y)) = see(&key.pose) {
                circle(x, y, 7.0 * scale, white, 1.0, true);
                text(x + 11.0 * scale, y - 9.0 * scale, &format!("{}", index + 1), white, 15.0 * scale, "left", "", true, None);
            }
        }
        let hints = HINTS.map(|(key, what)| format!("{key}: {what}")).join("    ");
        let (w, h) = (860.0 * scale, 54.0 * scale);
        let (x, y) = ((width - w) / 2.0, 24.0 * scale);
        rect(x, y, w, h, Rgba(10, 16, 28, 205), Rgba(0, 0, 0, 0), 0.0, true, 10.0 * scale);
        let state = if !r.fly { "Dolly Cam: switch the replay camera to Fly" } else if shared.note.is_empty() { "Dolly Cam: fly somewhere and add a keyframe" } else { &shared.note };
        text(x + 14.0 * scale, y + 7.0 * scale, state, white, 15.0 * scale, "left", "", true, None);
        text(x + w - 14.0 * scale, y + 8.0 * scale, &format!("{} keyframes   {}", shared.keys().len(), clock(r.time)), soft, 14.0 * scale, "right", "", false, None);
        text(x + w / 2.0, y + 31.0 * scale, &hints, soft, 11.5 * scale, "center", "", false, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A dolly cam with a folder of its own, in a replay already.
    fn cam() -> DollyCam {
        static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let count = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        DollyCam::new(&std::env::temp_dir().join(format!("hebnix-dolly-{}-{count}", std::process::id())))
    }

    fn clean(cam: DollyCam) {
        let base = lock(&cam.shared).store.parent().unwrap().to_path_buf();
        drop(cam);
        std::fs::remove_dir_all(base).unwrap();
    }

    fn open(cam: &DollyCam, name: &str) {
        store(&cam.shared);
        lock(&cam.shared).open(name.into());
    }

    fn say(cam: &DollyCam, frame: i64, x: f64, path: u32) {
        let line = format!(r#"{{"Event":"HebnixDollyCam","Data":{{"version":1,"frame":{frame},"frames":9000,"fps":30.0000,"time":{:.4},"x":{x:.4},"y":0.0000,"z":100.0000,"pitch":0,"yaw":-70000,"roll":0,"fov":90.0000,"fly":"True","path":{path}.0000,"points":2,"match":""}}}}"#, frame as f64 / 30.0);
        assert!(cam.reports().take(&hebnix_sdk::stats::parse_message(line.as_bytes()).unwrap(), &egui::Context::default()));
    }

    #[test]
    fn keyframes_come_from_what_the_game_reports() {
        let (mut cam, ctx) = (cam(), egui::Context::default());
        assert!(!cam.reports().take(&StatsEvent::simple("UpdateState"), &ctx));
        cam.act(Action::Add, &ctx);
        assert!(lock(&cam.shared).keys().is_empty(), "no replay is open");
        say(&cam, 60, 5.0, 0);
        cam.act(Action::Add, &ctx);
        assert!(lock(&cam.shared).keys().is_empty(), "which replay it is isn't known yet");
        open(&cam, "a");
        cam.act(Action::Add, &ctx);
        cam.act(Action::Play { on: true }, &ctx);
        assert!(!lock(&cam.shared).on, "one keyframe is no path");
        say(&cam, 30, 1.0, 0);
        cam.act(Action::Add, &ctx);
        let before = lock(&cam.shared).seek;
        cam.act(Action::Play { on: true }, &ctx);
        {
            let mut shared = lock(&cam.shared);
            assert_eq!(shared.keys().iter().map(|k| (k.frame, k.pose[0])).collect::<Vec<_>>(), [(30, 1.0), (60, 5.0)]);
            // frame 30 is on the path already
            assert!(shared.on && shared.seek == before);
            // the game mustn't follow anything until this path is in its file
            assert!(shared.control(3)["Location"]["X"].as_f64().unwrap() < 0.0);
            shared.written = shared.change;
            assert_eq!(shared.control(3)["Location"]["X"], 3.0);
            assert_eq!(shared.control(3)["FOV"], shared.written);
            assert!(shared.following());
        }
        cam.act(Action::Play { on: false }, &ctx);
        say(&cam, 900, 1.0, 0);
        cam.act(Action::Play { on: true }, &ctx);
        {
            let shared = lock(&cam.shared);
            assert!(shared.on && !shared.following() && shared.seek == before + 1 && shared.seek_to == 30);
        }
        cam.act(Action::Delete { index: 0 }, &ctx);
        assert!(!lock(&cam.shared).on, "the path is gone");
        clean(cam);
    }

    #[test]
    fn a_visit_ends_once_the_camera_is_there() {
        let (mut cam, ctx) = (cam(), egui::Context::default());
        for (frame, x) in [(30, 1.0), (60, 500.0)] {
            say(&cam, frame, x, 0);
            open(&cam, "a");
            cam.act(Action::Add, &ctx);
        }
        cam.act(Action::Go { index: 0 }, &ctx);
        let written = {
            let mut shared = lock(&cam.shared);
            let path = shared.wanted();
            assert!(path.len() == 2 && path[0].1 == path[1].1 && path[0].1[4] == -70000.0 + 65536.0);
            shared.written = shared.change;
            shared.written
        };
        say(&cam, 60, 500.0, written);
        assert!(lock(&cam.shared).visit.is_some());
        say(&cam, 30, 1.0, written);
        let shared = lock(&cam.shared);
        assert!(shared.visit.is_none() && shared.wanted().len() > 2 && shared.change != shared.written);
        assert!(shared.control(1)["Location"]["X"].as_f64().unwrap() < 0.0);
        drop(shared);
        clean(cam);
    }

    #[test]
    fn every_replay_keeps_its_own_path_and_settings() {
        let (mut cam, ctx) = (cam(), egui::Context::default());
        let base = lock(&cam.shared).store.parent().unwrap().to_path_buf();
        for (frame, x) in [(30, 1.0), (60, 5.0)] {
            say(&cam, frame, x, 0);
            open(&cam, "first");
            cam.act(Action::Add, &ctx);
        }
        cam.act(Action::Curves { location: Curve::Bezier, rotation: Curve::Linear }, &ctx);
        cam.act(Action::Overlay { on: false }, &ctx);
        let made = lock(&cam.shared).keys.clone();
        assert_eq!(made.len(), 2);
        // another one starts fresh, and what is done there stays there
        open(&cam, "second");
        {
            let shared = lock(&cam.shared);
            assert!(shared.keys.is_empty() && shared.shown && shared.location == Curve::Spline && shared.rotation == Curve::Spline);
        }
        cam.act(Action::Curves { location: Curve::Cosine, rotation: Curve::Cosine }, &ctx);
        let same = |cam: &DollyCam| {
            let shared = lock(&cam.shared);
            assert!(!shared.shown && shared.location == Curve::Bezier && shared.rotation == Curve::Linear && shared.line.len() > 2);
            assert_eq!(shared.keys.iter().map(|k| (k.frame, k.pose)).collect::<Vec<_>>(), made.iter().map(|k| (k.frame, k.pose)).collect::<Vec<_>>());
        };
        open(&cam, "first");
        same(&cam);
        // also after Hebnix was closed, with nobody having pressed save
        drop(cam);
        let mut cam = DollyCam::new(&base);
        say(&cam, 30, 1.0, 0);
        open(&cam, "first");
        same(&cam);
        cam.act(Action::Clear, &ctx);
        open(&cam, "second");
        assert_eq!(lock(&cam.shared).location, Curve::Cosine);
        open(&cam, "first");
        assert!(lock(&cam.shared).keys.is_empty(), "removed stays removed");
        // a broken file is set aside, not written over
        open(&cam, "second");
        lock(&cam.shared).replay = "first".into();
        let file = lock(&cam.shared).file();
        lock(&cam.shared).replay = "second".into();
        std::fs::write(&file, "{ broken").unwrap();
        open(&cam, "first");
        assert!(!file.exists() && file.with_extension("json.bad").exists() && lock(&cam.shared).keys.is_empty());
        drop(cam);
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn another_replay_never_shows_the_last_ones_path() {
        let (mut cam, ctx) = (cam(), egui::Context::default());
        say(&cam, 30, 1.0, 0);
        open(&cam, "first");
        cam.act(Action::Add, &ctx);
        lock(&cam.shared).opened = None;
        say(&cam, 31, 1.0, 0);
        assert!(lock(&cam.shared).opened.is_none(), "still the same one");
        // one just as long, after the pause of loading it: its name is looked up
        lock(&cam.shared).report.as_mut().unwrap().at = Instant::now() - Duration::from_secs(1);
        say(&cam, 0, 1.0, 0);
        assert!(lock(&cam.shared).opened.is_some());
        // one of another length: gone at once
        lock(&cam.shared).header = "/1234".into();
        say(&cam, 0, 1.0, 0);
        let shared = lock(&cam.shared);
        assert!(shared.replay.is_empty() && shared.keys.is_empty() && shared.unsaved.is_some(), "and still saved");
        drop(shared);
        clean(cam);
    }
}