//! Freeplay > Practice > Training: make shots, try them live, save them under keys.
//! A background thread listens for the keys and tells the game what to do through
//! TAGame\HbxTraining.ini (read by ext-patches/training-shots.lua).
use super::freeplay::{SessionOrigin, current_session_origin};
use crate::patcher::training_patch;
use crate::training_shots::{self as shots, Aim, Library, Mode, Shot};
use eframe::egui;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const FILE: &str = "HbxTraining.ini";
const IDLE: &str = "HbxShot0";
const STARTED: &str = "Drive to start the shot.";
/// How long the game's older Training patch is shown a shot, which it lets go when that ends.
const OLD_HOLD: Duration = Duration::from_millis(200);
const OUTDATED: &str = "Shots still start by themselves: Training has an update. Close Rocket League and leave Hebnix open to finish it.";
/// A forgotten preview lets go of the ball and car by itself.
const PREVIEW_LIMIT: Duration = Duration::from_secs(120);

/// What the listener thread and the page share.
#[derive(Default)]
struct Shared {
    cooked: PathBuf,
    library: Library,
    /// The shot shown live, and when it last changed.
    preview: Option<(Shot, Instant)>,
    launch: Option<Shot>,
    /// What the reset key starts again.
    last: Option<Shot>,
    /// The running game has an older Training patch.
    outdated: bool,
    /// A key is being captured; presses don't start shots meanwhile.
    capturing: bool,
    /// The captured key, for the shot at this index or (None) the reset key.
    captured: Option<(Option<usize>, Option<String>)>,
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Default)]
pub struct State {
    shared: Arc<Mutex<Shared>>,
    listening: bool,
    draft: Shot,
    /// The saved shot the draft was loaded from.
    editing: Option<usize>,
    /// The new/edit window is open.
    editor: bool,
    /// Edits are shown in the running game.
    live: bool,
    /// The target the shot is kept pointed at while its ball moves.
    aimed: Option<Aim>,
    picked_mode: bool,
    code: String,
    status: String,
    pending_delete: Option<usize>,
}

/// The mode of the running freeplay session, if there is one.
fn session_mode() -> Option<Mode> {
    if current_session_origin() != SessionOrigin::Freeplay {
        return None;
    }
    let heatseeker = hebnix_sdk::log::current_map_url().is_some_and(|url| url.contains("HbxSoloPractice"));
    Some(if heatseeker { Mode::Heatseeker } else { Mode::Soccar })
}

/// The text the game reads: "HbxShot1" and 14 numbers of 6 digits, each plus 100000.
fn payload(shot: &Shot) -> String {
    let mut s = shot.clone();
    s.normalize();
    let velocity = s.velocity().map(|v| v.round() as i32);
    let pose = s.car_pose();
    let [car_pitch, car_yaw, car_roll] = pose.rotation.map(|degrees| (degrees * 65536. / 360.).round() as i32);
    let numbers = [
        s.ball[0], s.ball[1], s.ball[2], velocity[0], velocity[1], velocity[2],
        pose.at[0], pose.at[1], pose.at[2], car_yaw, i32::from(1 - s.target_team()), s.speed_units(),
        car_pitch, car_roll,
    ];
    numbers.iter().fold("HbxShot1".to_string(), |text, n| text + &format!("{:06}", n + 100_000))
}

/// A shot to play: the game holds it until you drive. `launch` is another number every time,
/// or the game takes the same shot again for the one it already let go.
fn launch_payload(shot: &Shot, launch: u32) -> String {
    format!("HbxShot2{}{:06}", &payload(shot)[8..], launch % 900_000 + 100_000)
}

fn file_of(cooked: &Path) -> Option<PathBuf> {
    cooked.is_dir().then(|| cooked.parent().map(|game| game.join(FILE))).flatten()
}

/// Replace the file in one step, so the game never reads half of it.
fn write(path: &Path, text: &str) -> bool {
    let temp = path.with_extension("tmp");
    std::fs::write(&temp, text).and_then(|()| std::fs::rename(&temp, path)).is_ok()
}

fn listen(shared: Weak<Mutex<Shared>>) {
    let mut down: HashMap<String, bool> = HashMap::new();
    // the shot being played; the game knows by itself when it has started
    let mut playing: Option<(Shot, Instant)> = None;
    // the folder whose patch was looked at since the game was opened, which it runs until closed
    let mut looked: Option<PathBuf> = None;
    // not one the running game may have seen from an earlier Hebnix
    let mut launch = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| (d.as_secs() % 900_000) as u32);
    // the game folder and text last written, so the folder is only looked at for a change
    let mut written: Option<(PathBuf, String)> = None;
    let mut session = (Instant::now() - Duration::from_secs(1), None);
    while let Some(shared) = shared.upgrade() {
        let (keys, capturing) = {
            let shared = lock(&shared);
            let mut keys: Vec<String> = shared.library.shots.iter().filter(|s| s.enabled).map(|s| s.key.clone()).collect();
            keys.push(shared.library.reset_key.clone());
            keys.retain(|key| !key.is_empty());
            (keys, shared.capturing)
        };
        let mut pressed = Vec::new();
        down.retain(|key, _| keys.contains(key));
        for key in &keys {
            let now = hebnix_sdk::input::is_key_pressed(key);
            // a key seen for the first time counts as already down, so binding it doesn't fire it
            let was = down.insert(key.clone(), now).unwrap_or(true);
            if now && !was && !pressed.contains(key) {
                pressed.push(key.clone());
            }
        }
        if !pressed.is_empty() && !capturing && hebnix_sdk::process::is_rocket_league_focused() {
            if let Some(mode) = session_mode() {
                let mut shared = lock(&shared);
                for key in pressed {
                    let found = shared.library.shots.iter().find(|s| s.enabled && s.mode == mode && s.key == key).cloned();
                    let again = (shared.library.reset_key == key).then(|| shared.last.clone()).flatten().filter(|s| s.mode == mode);
                    if let Some(shot) = found.or(again) {
                        shared.launch = Some(shot);
                    }
                }
            }
        }
        let running = hebnix_sdk::process::is_rocket_league_running();
        let folder = lock(&shared).cooked.clone();
        if !running {
            looked = None;
        } else if looked.as_ref() != Some(&folder) {
            let outdated = training_patch::enabled(&folder) && !training_patch::waits_for_driver(&folder);
            lock(&shared).outdated = outdated;
            looked = Some(folder);
        }
        let (cooked, preview, outdated) = {
            let mut shared = lock(&shared);
            if let Some(shot) = shared.launch.take() {
                shared.preview = None;
                shared.last = Some(shot.clone());
                playing = Some((shot, Instant::now()));
                launch = (launch + 1) % 900_000;
                session = (Instant::now(), session_mode());
            }
            if shared.preview.as_ref().is_some_and(|(_, since)| since.elapsed() > PREVIEW_LIMIT) {
                shared.preview = None;
            }
            (shared.cooked.clone(), shared.preview.as_ref().map(|(shot, _)| shot.clone()), shared.outdated && running)
        };
        // editing it again takes over
        if preview.is_some() {
            playing = None;
        }
        // only ask the game's log where it is while there is something to show
        let every = Duration::from_millis(if playing.is_some() { 2000 } else { 500 });
        if (playing.is_some() || preview.is_some()) && session.0.elapsed() >= every {
            session = (Instant::now(), session_mode());
        }
        // a shot that can't be played here doesn't wait for a match where it can
        playing = playing.filter(|(shot, since)| session.1 == Some(shot.mode) && !(outdated && since.elapsed() >= OLD_HOLD));
        let text = match (&playing, &preview) {
            (Some((shot, _)), _) if outdated => payload(shot),
            (Some((shot, _)), _) => launch_payload(shot, launch),
            (None, Some(shot)) if session.1 == Some(shot.mode) => payload(shot),
            _ => IDLE.to_string(),
        };
        let current = written.as_ref().is_some_and(|(c, t)| *c == cooked && *t == text);
        if !current && let Some(path) = file_of(&cooked) {
            // never make the file just to say there is nothing in it, and don't look for it again
            if (text == IDLE && !path.is_file()) || write(&path, &text) {
                written = Some((cooked, text));
            }
        }
        drop(shared);
        // shots only fire in the game, so there is nothing to catch while it is closed
        std::thread::sleep(Duration::from_millis(if running { 10 } else { 250 }));
    }
    if let Some(path) = written.and_then(|(cooked, _)| file_of(&cooked)).filter(|path| path.is_file()) {
        write(&path, IDLE);
    }
}

impl Drop for State {
    fn drop(&mut self) {
        let shared = lock(&self.shared);
        if let Some(path) = file_of(&shared.cooked).filter(|path| path.is_file()) {
            write(&path, IDLE);
        }
    }
}

/// The editor's controls: (id, group, label, range, step). The "exact" ones are also set
/// by dragging on the web page's field map.
const CONTROLS: [(&str, &str, &str, (i32, i32), i32); 11] = [
    ("ball_z", "ball", "Height", shots::BALL_Z, shots::POS_STEP),
    ("speed", "shot", "Speed (km/h)", (0, shots::MAX_KPH), 1),
    ("pitch", "shot", "Down / up angle", (-90, 90), shots::ANGLE_STEP),
    ("car_yaw", "car", "Facing (90 orange, 270 blue)", (0, 360 - shots::ANGLE_STEP), shots::ANGLE_STEP),
    ("car_z", "car", "Height", shots::CAR_Z, shots::POS_STEP),
    ("car_pitch", "car", "Nose down / up (from the surface it's on)", (-90, 90), shots::ANGLE_STEP),
    ("ball_x", "exact", "Ball side to side", shots::BALL_X, shots::POS_STEP),
    ("ball_y", "exact", "Ball blue to orange", shots::BALL_Y, shots::POS_STEP),
    ("heading", "exact", "Shot direction (90 orange, 270 blue)", (0, 360 - shots::ANGLE_STEP), shots::ANGLE_STEP),
    ("car_x", "exact", "Car side to side", shots::CAR_X, shots::POS_STEP),
    ("car_y", "exact", "Car blue to orange", shots::CAR_Y, shots::POS_STEP),
];

/// The target a shot already points at, if any.
fn aim_of(shot: &Shot) -> Option<Aim> {
    Aim::ALL.into_iter().find(|aim| {
        let mut aimed = shot.clone();
        aimed.aim(*aim);
        (aimed.heading, aimed.pitch, aimed.target_team()) == (shot.heading, shot.pitch, shot.target_team())
    })
}

fn slot<'a>(shot: &'a mut Shot, id: &str) -> Option<&'a mut i32> {
    Some(match id {
        "ball_x" => &mut shot.ball[0],
        "ball_y" => &mut shot.ball[1],
        "ball_z" => &mut shot.ball[2],
        "speed" => &mut shot.kph,
        "heading" => &mut shot.heading,
        "pitch" => &mut shot.pitch,
        "car_x" => &mut shot.car[0],
        "car_y" => &mut shot.car[1],
        "car_z" => &mut shot.car[2],
        "car_yaw" => &mut shot.car_yaw,
        "car_pitch" => &mut shot.car_pitch,
        _ => return None,
    })
}

/// What either page asks for.
#[derive(serde::Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Action {
    Mode { heatseeker: bool },
    Set { field: String, value: i32 },
    /// Put the ball or the car somewhere on the field.
    Move { car: bool, x: i32, y: i32 },
    /// Turn the car towards the ball.
    FaceBall,
    Aim { index: usize },
    Target { orange: bool },
    Preview { on: bool },
    Shoot,
    New,
    /// Close the editor without saving.
    Close,
    Name { name: String },
    Save { copy: bool },
    Load { index: usize },
    Play { index: usize },
    Delete { index: usize },
    Enable { index: usize, on: bool },
    Bind { index: Option<usize> },
    Unbind { index: Option<usize> },
    Copy { index: usize },
    Import { code: String },
}

impl State {
    /// Called every frame: starts the listener and takes in what it captured.
    pub fn poll(&mut self, ctx: &egui::Context, cooked: &Path, heatseeker: bool) {
        if !self.listening {
            self.listening = true;
            {
                let mut shared = lock(&self.shared);
                shared.library = Library::load();
                shared.cooked = cooked.to_owned();
                // a shot left in the file by a crash would pin the ball
                if let Some(path) = file_of(cooked).filter(|path| path.is_file()) {
                    write(&path, IDLE);
                }
            }
            let weak = Arc::downgrade(&self.shared);
            let _ = std::thread::Builder::new().name("training-shots".into()).spawn(move || listen(weak));
        }
        // until a mode is picked here, follow the page's Game Mode
        if !self.picked_mode && self.editing.is_none() {
            self.draft.mode = if heatseeker { Mode::Heatseeker } else { Mode::Soccar };
        }
        let captured = {
            let mut shared = lock(&self.shared);
            if shared.cooked != cooked {
                shared.cooked = cooked.to_owned();
            }
            shared.captured.take()
        };
        if let Some((target, key)) = captured {
            self.bind(target, key);
        }
    }

    /// Keep the change, or say why it wasn't saved.
    fn store(&mut self, said: &str) {
        let result = lock(&self.shared).library.save();
        self.status = result.map_or_else(|error| error, |()| said.to_string());
    }

    fn bind(&mut self, target: Option<usize>, key: Option<String>) {
        lock(&self.shared).capturing = false;
        // Escape or no press at all leaves the binding as it was
        let Some(key) = key.map(|k| k.to_lowercase()).filter(|k| k != "escape" && k != "esc") else {
            self.status = "No key set.".into();
            return;
        };
        if !hebnix_sdk::input::is_bindable_key(&key) {
            self.status = format!("{key} can't be used for a shot.");
            return;
        }
        {
            let library = &mut lock(&self.shared).library;
            // one key does one thing within a mode
            match target.and_then(|i| library.shots.get(i).map(|s| (i, s.mode))) {
                Some((index, mode)) => {
                    for (i, shot) in library.shots.iter_mut().enumerate() {
                        if i == index {
                            shot.key = key.clone();
                            shot.enabled = true;
                        } else if shot.mode == mode && shot.key == key {
                            shot.key.clear();
                        }
                    }
                    if library.reset_key == key {
                        library.reset_key.clear();
                    }
                }
                None if target.is_none() => {
                    library.shots.iter_mut().filter(|s| s.key == key).for_each(|s| s.key.clear());
                    library.reset_key = key.clone();
                }
                None => return,
            }
        }
        self.store(&format!("Key set to {}.", key.to_uppercase()));
    }

    /// Run a change that may move the car. A car put on a surface lies flat on it, whatever
    /// its nose did in the air.
    fn moving(&mut self, change: impl FnOnce(&mut Shot)) {
        let was_on = self.draft.car_on_surface();
        change(&mut self.draft);
        self.draft.normalize();
        if !was_on && self.draft.car_on_surface() {
            self.draft.car_pitch = 0;
        }
        self.changed();
    }

    /// The draft changed: keep it valid and aimed, and show it in game if that's on.
    fn changed(&mut self) {
        self.draft.normalize();
        if let Some(aim) = self.aimed {
            self.draft.aim(aim);
        }
        if self.live {
            lock(&self.shared).preview = Some((self.draft.clone(), Instant::now()));
        }
    }

    fn open_editor(&mut self, draft: Shot, editing: Option<usize>) {
        self.aimed = aim_of(&draft);
        self.draft = draft;
        self.editing = editing;
        self.editor = true;
        self.live = true;
        self.status.clear();
        self.changed();
    }

    fn close_editor(&mut self) {
        self.draft = Shot { mode: self.draft.mode, ..Shot::default() };
        self.editing = None;
        self.editor = false;
        self.live = false;
        self.aimed = None;
        lock(&self.shared).preview = None;
    }

    fn previewing(&self) -> bool {
        lock(&self.shared).preview.is_some()
    }

    pub fn act(&mut self, action: Action, rl_path: &str, ctx: &egui::Context) {
        if !matches!(action, Action::Delete { .. }) {
            self.pending_delete = None;
        }
        match action {
            Action::Mode { heatseeker } => {
                let mode = if heatseeker { Mode::Heatseeker } else { Mode::Soccar };
                self.picked_mode = true;
                if self.draft.mode != mode {
                    self.close_editor();
                    self.draft.mode = mode;
                }
            }
            Action::Set { field, value } => {
                if matches!(field.as_str(), "heading" | "pitch") {
                    self.aimed = None;
                }
                self.moving(|draft| {
                    if let Some(slot) = slot(draft, &field) {
                        *slot = value;
                    }
                });
            }
            Action::Move { car, x, y } => {
                self.moving(|draft| {
                    let at = if car { &mut draft.car } else { &mut draft.ball };
                    (at[0], at[1]) = (x, y);
                });
            }
            Action::FaceBall => {
                self.draft.face_ball();
                self.changed();
            }
            Action::Aim { index } => {
                if let Some(aim) = Aim::ALL.get(index) {
                    self.aimed = Some(*aim);
                    self.changed();
                }
            }
            Action::Target { orange } => {
                self.draft.target = Some(u8::from(orange));
                // an aim decides the target too, so it would put the old one back
                self.aimed = None;
                self.changed();
            }
            Action::Preview { on } => {
                self.live = on;
                lock(&self.shared).preview = None;
                self.changed();
            }
            Action::Shoot => {
                self.draft.normalize();
                lock(&self.shared).launch = Some(self.draft.clone());
                self.status = match session_mode() {
                    Some(mode) if mode == self.draft.mode => STARTED.into(),
                    _ => format!("Open {} freeplay in Rocket League to play this shot.", self.draft.mode.label()),
                };
            }
            Action::New => {
                self.picked_mode = true;
                self.open_editor(Shot { mode: self.draft.mode, ..Shot::default() }, None);
            }
            Action::Close => {
                self.close_editor();
                self.status.clear();
            }
            Action::Name { name } => self.draft.name = name.chars().take(40).collect(),
            Action::Save { copy } => {
                let editing = self.editing.filter(|_| !copy);
                {
                    let library = &mut lock(&self.shared).library;
                    let mut shot = self.draft.clone();
                    shot.normalize();
                    let existing = editing.and_then(|i| library.shots.get_mut(i));
                    match existing {
                        Some(old) => {
                            shot.name = if shot.name.trim().is_empty() { old.name.clone() } else { shot.name.trim().to_string() };
                            // the list owns the key and whether it's on
                            (shot.key, shot.enabled) = (old.key.clone(), old.enabled);
                            *old = shot.clone();
                        }
                        None => {
                            if copy && self.editing.and_then(|i| library.shots.get(i)).is_some_and(|s| s.name == shot.name) {
                                shot.name.clear();
                            }
                            (shot.key, shot.enabled) = (String::new(), true);
                            library.add(shot);
                        }
                    }
                }
                self.close_editor();
                self.store("Shot saved. Set a key for it to play it in freeplay.");
            }
            Action::Load { index } => {
                let shot = lock(&self.shared).library.shots.get(index).cloned();
                if let Some(shot) = shot {
                    self.picked_mode = true;
                    self.open_editor(shot, Some(index));
                }
            }
            Action::Play { index } => {
                let shot = lock(&self.shared).library.shots.get(index).cloned();
                if let Some(shot) = shot {
                    self.status = match session_mode() {
                        Some(mode) if mode == shot.mode => STARTED.into(),
                        _ => format!("Open {} freeplay in Rocket League to play this shot.", shot.mode.label()),
                    };
                    lock(&self.shared).launch = Some(shot);
                }
            }
            Action::Delete { index } => {
                if self.pending_delete != Some(index) {
                    self.pending_delete = Some(index);
                    return;
                }
                self.pending_delete = None;
                {
                    let library = &mut lock(&self.shared).library;
                    if index >= library.shots.len() {
                        return;
                    }
                    library.shots.remove(index);
                }
                self.editing = match self.editing {
                    Some(i) if i == index => None,
                    Some(i) if i > index => Some(i - 1),
                    other => other,
                };
                self.store("Shot deleted.");
            }
            Action::Enable { index, on } => {
                if let Some(shot) = lock(&self.shared).library.shots.get_mut(index) {
                    shot.enabled = on;
                }
                self.store(if on { "Shot on." } else { "Shot off." });
            }
            Action::Bind { index } => {
                {
                    let mut shared = lock(&self.shared);
                    if shared.capturing {
                        return;
                    }
                    shared.capturing = true;
                }
                self.status = "Press a key (Escape to cancel)…".into();
                let shared = Arc::clone(&self.shared);
                let ctx = ctx.clone();
                std::thread::spawn(move || {
                    let name = hebnix_sdk::input::detect_hotkey(Some(Duration::from_secs(10)));
                    lock(&shared).captured = Some((index, name));
                    ctx.request_repaint();
                });
            }
            Action::Unbind { index } => {
                {
                    let library = &mut lock(&self.shared).library;
                    match index {
                        Some(index) => {
                            if let Some(shot) = library.shots.get_mut(index) {
                                shot.key.clear();
                            }
                        }
                        None => library.reset_key.clear(),
                    }
                }
                self.store("Key cleared.");
            }
            Action::Copy { index } => {
                let code = lock(&self.shared).library.shots.get(index).map(shots::encode);
                if let Some(code) = code {
                    ctx.copy_text(code.clone());
                    self.status = format!("Code copied: {code}");
                    self.code = code;
                }
            }
            Action::Import { code } => match shots::decode(&code) {
                Ok(shot) => {
                    let (mode, name) = {
                        let library = &mut lock(&self.shared).library;
                        let mode = shot.mode;
                        let index = library.add(shot);
                        (mode, library.shots[index].name.clone())
                    };
                    self.draft.mode = mode;
                    self.picked_mode = true;
                    self.code.clear();
                    self.store(&format!("Imported \"{name}\" into {}.", mode.label()));
                }
                Err(error) => self.status = error,
            },
        }
        ctx.request_repaint();
    }

    pub fn web_snapshot(&self, rl_path: &str) -> Value {
        let cooked = Path::new(rl_path).join("TAGame/CookedPCConsole");
        let previewing = self.previewing();
        let shared = lock(&self.shared);
        let mut draft = self.draft.clone();
        let controls: Vec<_> = CONTROLS
            .iter()
            .map(|(id, group, label, (min, max), step)| {
                let value = slot(&mut draft, id).map_or(0, |v| *v);
                let min = if *id == "car_pitch" { draft.min_car_pitch() } else { *min };
                json!({ "id": id, "group": group, "label": label, "min": min, "max": max, "step": step, "value": value })
            })
            .collect();
        let rows: Vec<_> = shared
            .library
            .shots
            .iter()
            .enumerate()
            .filter(|(_, shot)| shot.mode == self.draft.mode)
            .map(|(index, shot)| {
                json!({
                    "index": index, "name": shot.name, "enabled": shot.enabled, "key": shot.key.to_uppercase(),
                    "code": shots::encode(shot),
                    "deleting": self.pending_delete == Some(index),
                })
            })
            .collect();
        json!({
            "installed": training_patch::enabled(&cooked),
            "heatseeker": self.draft.mode == Mode::Heatseeker,
            "editor": self.editor,
            "controls": controls,
            "aimed": self.aimed.and_then(|aim| Aim::ALL.iter().position(|a| *a == aim)),
            "targetOrange": self.draft.target_team() == 1,
            "aims": Aim::ALL.map(Aim::label),
            "preview": previewing,
            "name": self.draft.name,
            "nextName": shared.library.next_name(self.draft.mode),
            "editing": self.editing.is_some(),
            "shots": rows,
            "resetKey": shared.library.reset_key.to_uppercase(),
            "capturing": shared.capturing,
            "status": if shared.outdated && (self.status.is_empty() || self.status == STARTED) && hebnix_sdk::process::is_rocket_league_running() { OUTDATED } else { &self.status },
        })
    }

    fn render_editor(ctx: &egui::Context, data: &Value, actions: &mut Vec<Action>) {
        let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
        let flag = |v: &Value| v.as_bool().unwrap_or(false);
        let editing = flag(&data["editing"]);
        let modal = egui::Modal::new(egui::Id::new("training-shot")).show(ctx, |ui| {
            ui.set_width(440.0);
            ui.heading(if editing { "Edit shot" } else { "New shot" });
            let mut name = text(&data["name"]);
            let hint = text(&data["nextName"]);
            if ui.add(egui::TextEdit::singleline(&mut name).hint_text(hint).desired_width(f32::INFINITY)).changed() {
                actions.push(Action::Name { name });
            }
            let controls = |ui: &mut egui::Ui, group: &str, actions: &mut Vec<Action>| {
                for control in data["controls"].as_array().into_iter().flatten().filter(|c| c["group"] == group) {
                    let number = |key: &str| control[key].as_i64().unwrap_or(0) as i32;
                    let mut value = number("value");
                    let widget = egui::Slider::new(&mut value, number("min")..=number("max"))
                        .step_by(f64::from(number("step")))
                        .text(text(&control["label"]));
                    if ui.add(widget).changed() {
                        actions.push(Action::Set { field: text(&control["id"]), value });
                    }
                }
            };
            egui::ScrollArea::vertical().max_height((ctx.content_rect().height() - 220.0).max(160.0)).show(ui, |ui| {
                ui.strong("Positions and direction");
                controls(ui, "exact", actions);
                ui.separator();
                ui.strong("Ball");
                controls(ui, "ball", actions);
                ui.separator();
                ui.strong("Shot");
                ui.horizontal_wrapped(|ui| {
                    ui.label("Aim at");
                    for (index, aim) in Aim::ALL.iter().enumerate() {
                        if ui.selectable_label(data["aimed"].as_u64() == Some(index as u64), aim.label()).clicked() {
                            actions.push(Action::Aim { index });
                        }
                    }
                });
                controls(ui, "shot", actions);
                if flag(&data["heatseeker"]) {
                    ui.horizontal(|ui| {
                        ui.label("Heatseeker ball goes for");
                        let orange = flag(&data["targetOrange"]);
                        for (label, wanted) in [("Orange net", true), ("Blue net", false)] {
                            if ui.selectable_label(orange == wanted, label).clicked() {
                                actions.push(Action::Target { orange: wanted });
                            }
                        }
                    });
                }
                ui.separator();
                ui.strong("Car");
                if ui.button("Face the ball").clicked() {
                    actions.push(Action::FaceBall);
                }
                controls(ui, "car", actions);
            });
            ui.separator();
            let mut preview = flag(&data["preview"]);
            if ui.checkbox(&mut preview, "Show in game while editing").changed() {
                actions.push(Action::Preview { on: preview });
            }
            let status = text(&data["status"]);
            if !status.is_empty() {
                ui.label(status);
            }
            ui.horizontal(|ui| {
                if ui.button("Test shot").clicked() {
                    actions.push(Action::Shoot);
                }
                if ui.button("Cancel").clicked() {
                    actions.push(Action::Close);
                }
                if editing && ui.button("Save as new").clicked() {
                    actions.push(Action::Save { copy: true });
                }
                if ui.button(if editing { "Save changes" } else { "Save shot" }).clicked() {
                    actions.push(Action::Save { copy: false });
                }
            });
        });
        // A click outside keeps the window: it would throw the shot away.
        if ctx.input(|input| input.key_pressed(egui::Key::Escape)) && modal.is_top_modal {
            actions.push(Action::Close);
        }
    }

    /// The egui view of the same page.
    pub fn render(&mut self, ui: &mut egui::Ui, rl_path: &str) {
        let data = self.web_snapshot(rl_path);
        let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
        let flag = |v: &Value| v.as_bool().unwrap_or(false);
        let mut actions = Vec::new();
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.heading("Training");
            ui.separator();
            if !flag(&data["installed"]) {
                ui.weak("Training isn't installed. Close Rocket League, then turn Enable Training off and on again. The Console shows why if it stays uninstalled.");
            }
            ui.horizontal(|ui| {
                let heatseeker = flag(&data["heatseeker"]);
                for (label, wanted) in [("Soccar", false), ("Heatseeker", true)] {
                    if ui.selectable_label(heatseeker == wanted, label).clicked() {
                        actions.push(Action::Mode { heatseeker: wanted });
                    }
                }
                ui.separator();
                ui.label("Reset shot key");
                let key = text(&data["resetKey"]);
                if ui.button(if key.is_empty() { "Set key" } else { &key }).clicked() {
                    actions.push(Action::Bind { index: None });
                }
                if !key.is_empty() && ui.button("Clear").clicked() {
                    actions.push(Action::Unbind { index: None });
                }
            });
            if ui.button("New shot").clicked() {
                actions.push(Action::New);
            }
            ui.separator();
            if data["shots"].as_array().is_none_or(Vec::is_empty) {
                ui.weak("No shots yet. Make one with New shot, or import a code below.");
            }
            for row in data["shots"].as_array().into_iter().flatten() {
                let index = row["index"].as_u64().unwrap_or(0) as usize;
                ui.horizontal(|ui| {
                    let mut on = flag(&row["enabled"]);
                    if ui.checkbox(&mut on, "").changed() {
                        actions.push(Action::Enable { index, on });
                    }
                    ui.label(text(&row["name"]));
                    let key = text(&row["key"]);
                    if ui.button(if key.is_empty() { "Set key" } else { &key }).clicked() {
                        actions.push(Action::Bind { index: Some(index) });
                    }
                    if !key.is_empty() && ui.button("Clear").clicked() {
                        actions.push(Action::Unbind { index: Some(index) });
                    }
                    if ui.button("Play").clicked() {
                        actions.push(Action::Play { index });
                    }
                    if ui.button("Edit").clicked() {
                        actions.push(Action::Load { index });
                    }
                    if ui.button("Copy code").clicked() {
                        actions.push(Action::Copy { index });
                    }
                    if ui.button(if flag(&row["deleting"]) { "Confirm delete" } else { "Delete" }).clicked() {
                        actions.push(Action::Delete { index });
                    }
                });
            }
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.code).hint_text("Shot code").desired_width(180.0));
                if ui.button("Import").clicked() {
                    actions.push(Action::Import { code: self.code.clone() });
                }
            });
            let status = text(&data["status"]);
            if !status.is_empty() {
                ui.label(status);
            }
        });
        let ctx = ui.ctx().clone();
        if self.editor {
            Self::render_editor(&ctx, &data, &mut actions);
        }
        for action in actions {
            self.act(action, rl_path, &ctx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payload_is_fixed_width() {
        let text = payload(&Shot::default());
        assert_eq!(text.len(), 8 + 14 * 6);
        assert!(text.starts_with("HbxShot1100000100000100093"));
        // sideways on a wall: the last number is the car's roll, a quarter turn
        let wall = payload(&Shot { car: [4080, 0, 1007], ..Shot::default() });
        assert_eq!(wall.len(), text.len());
        assert_eq!(&wall[wall.len() - 6..], "116384");
    }

    #[test]
    fn a_launch_is_the_shot_and_a_new_number() {
        let (shot, first) = (payload(&Shot::default()), launch_payload(&Shot::default(), 7));
        assert_eq!(first, format!("HbxShot2{}100007", &shot[8..]));
        assert_ne!(first, launch_payload(&Shot::default(), 8));
        assert_eq!(launch_payload(&Shot::default(), 899_999).len(), first.len());
    }
}
