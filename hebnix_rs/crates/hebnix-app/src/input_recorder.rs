//! Keeps the local car's inputs for each match, so a replay of that match can show them later.
//! Replays hold no controller input, so this recording is the only exact source.

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// Recordings kept in the folder; the oldest go first.
const KEEP: usize = 100;
/// The file is rewritten this often during a match, so a crash loses at most this much.
const FLUSH_EVERY: Duration = Duration::from_secs(30);

#[derive(Default)]
pub struct InputRecorder {
    current: Option<Recording>,
}

/// The right stick and camera buttons: what a `CameraChange` event adds to a recorded row.
/// `pitch` and `yaw` arrive as bytes (127 centred) and are kept as -1 to 1 under `cam_pitch` and `cam_yaw`.
pub fn camera_fields(camera: &Value) -> Value {
    let axis = |key: &str| json!(((camera[key].as_f64().unwrap_or(127.0) - 127.0) / 127.0).clamp(-1.0, 1.0));
    json!({ "cam_pitch": axis("pitch"), "cam_yaw": axis("yaw"),
        "ball_cam": camera["ball_cam"].as_bool().unwrap_or(false), "rear_view": camera["rear_view"].as_bool().unwrap_or(false) })
}

/// `into` with the keys of `fields` set. Both are JSON objects.
pub fn merge(into: &mut Value, fields: &Value) {
    if let (Some(into), Some(fields)) = (into.as_object_mut(), fields.as_object()) {
        into.extend(fields.iter().map(|(k, v)| (k.clone(), v.clone())));
    }
}

struct Recording {
    guid: String,
    rows: Vec<Value>,
    flushed: Instant,
    /// The newest row, which a camera change repeats with the camera fields updated.
    last: Value,
}

impl InputRecorder {
    /// A match began. Without a valid match GUID there is no file name, so nothing is kept.
    pub fn start(&mut self, guid: Option<&str>) {
        self.finish();
        self.current = guid.filter(|guid| valid_guid(guid)).map(|guid| Recording {
            guid: guid.to_owned(),
            rows: Vec::new(),
            flushed: Instant::now(),
            last: json!({ "pitch": 0, "yaw": 0, "roll": 0, "steer": 0, "throttle": 0, "boost": false }),
        });
    }

    /// One `InputChange` event. `input` is the event's data with the camera fields already merged in.
    pub fn sample(&mut self, input: &Value) {
        let Some(recording) = self.current.as_mut() else { return };
        recording.last = input.clone();
        recording.rows.push(input.clone());
        recording.flush_if_due();
    }

    /// One `CameraChange` event: the last input row again, at the event's time, with the new camera fields.
    pub fn sample_camera(&mut self, event: &Value) {
        let Some(recording) = self.current.as_mut() else { return };
        let mut row = recording.last.clone();
        merge(&mut row, &camera_fields(event));
        row["replay"] = event["replay"].clone();
        row["frame"] = event["frame"].clone();
        recording.last = row.clone();
        recording.rows.push(row);
        recording.flush_if_due();
    }

    /// The match is over: write what was recorded.
    pub fn finish(&mut self) {
        if let Some(recording) = self.current.take().filter(|recording| !recording.rows.is_empty()) {
            save(&recording.guid, &recording.rows);
        }
    }
}

impl Recording {
    fn flush_if_due(&mut self) {
        if self.flushed.elapsed() >= FLUSH_EVERY {
            self.flushed = Instant::now();
            save(&self.guid, &self.rows);
        }
    }
}

/// Same rule as the replay file names in auto_upload_replays.
fn valid_guid(guid: &str) -> bool {
    !guid.is_empty() && guid.len() <= 128 && guid.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

/// The pad buttons Jump, Boost and Handbrake are bound to, without the `XboxTypeS_` prefix
/// (`A`, `B`, `X`). Replays have no binds of their own, so these come from the game's TAInput.ini.
pub fn pad_binds() -> &'static [String; 3] {
    static BINDS: std::sync::OnceLock<[String; 3]> = std::sync::OnceLock::new();
    BINDS.get_or_init(|| {
        let mut binds: [String; 3] = Default::default();
        let ini = hebnix_sdk::utils::paths::documents_dir().map(|docs| docs.join("My Games/Rocket League/TAGame/Config/TAInput.ini"));
        let Some(text) = ini.and_then(|path| std::fs::read_to_string(path).ok()) else { return binds };
        for (slot, action) in ["Jump", "Boost", "Handbrake"].into_iter().enumerate() {
            let start = format!("GamepadBindings=( Action=\"{action}\"");
            let line = text.lines().find(|line| line.trim_start().starts_with(&start));
            if let Some(key) = line.and_then(|line| line.split("Key=\"").nth(1)).and_then(|rest| rest.split('"').next()) {
                binds[slot] = key.strip_prefix("XboxTypeS_").unwrap_or(key).to_owned();
            }
        }
        binds
    })
}

/// Looks up the recorded input at a replay's frame. The rows of one match load once.
#[derive(Default)]
pub struct InputPlayback {
    guid: String,
    rows: Vec<Value>,
    seen: bool,
}

impl InputPlayback {
    /// The last recorded row at or before `frame`, once the replay has reached a recorded frame.
    pub fn at(&mut self, guid: &str, frame: i64) -> Option<Value> {
        if !self.seen {
            self.seen = true;
            tracing::info!("replay frame {frame} for match {guid:?}");
        }
        if guid != self.guid {
            self.guid = guid.to_owned();
            self.rows = load(guid);
            tracing::info!("input recording {guid}: {} rows", self.rows.len());
        }
        // rows are in time order, and the ones before the replay's own clock starts say replay 0
        let at = self.rows.partition_point(|row| row["replay"].as_i64().unwrap_or(0) <= frame);
        let row = self.rows.get(at.checked_sub(1)?)?;
        (row["replay"].as_i64().unwrap_or(0) > 0).then(|| row.clone())
    }

    /// `at`, with the analog axes blended toward the next recorded row by how far `frame` is between them.
    pub fn smooth(&mut self, guid: &str, frame: i64) -> Option<Value> {
        let mut row = self.at(guid, frame)?;
        let at = self.rows.partition_point(|row| row["replay"].as_i64().unwrap_or(0) <= frame);
        let Some(next) = self.rows.get(at) else { return Some(row) };
        let (from, to) = (row["replay"].as_i64().unwrap_or(0), next["replay"].as_i64().unwrap_or(0));
        if to <= from {
            return Some(row);
        }
        let blend = (frame - from) as f64 / (to - from) as f64;
        // throttle stays a step: on keyboard it is 0, 1 or -1, and a blend would fade through zero
        for axis in ["pitch", "yaw", "roll", "steer"] {
            if let (Some(a), Some(b)) = (row[axis].as_f64(), next[axis].as_f64()) {
                row[axis] = json!(a + (b - a) * blend);
            }
        }
        Some(row)
    }
}

fn load(guid: &str) -> Vec<Value> {
    if !valid_guid(guid) { return Vec::new(); }
    std::fs::read(folder().join(format!("{guid}.json")))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|file| file["rows"].as_array().cloned())
        .unwrap_or_default()
}

fn folder() -> PathBuf {
    hebnix_sdk::utils::paths::base_dir().join("input-recordings")
}

fn save(guid: &str, rows: &[Value]) {
    if let Err(error) = write(guid, rows) {
        tracing::warn!("input recording: {error}");
    }
}

fn write(guid: &str, rows: &[Value]) -> Result<(), String> {
    let dir = folder();
    std::fs::create_dir_all(&dir).map_err(|e| format!("could not create {}: {e}", dir.display()))?;
    let body = serde_json::to_vec(&json!({ "match_guid": guid, "rows": rows })).map_err(|e| e.to_string())?;
    // Written whole, then renamed, so a half-written file never replaces a good one.
    let temporary = dir.join(format!("{guid}.partial"));
    std::fs::write(&temporary, body).map_err(|e| e.to_string())?;
    std::fs::rename(&temporary, dir.join(format!("{guid}.json"))).map_err(|e| e.to_string())?;
    prune(&dir);
    Ok(())
}

fn prune(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut files: Vec<(SystemTime, PathBuf)> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .filter_map(|path| Some((std::fs::metadata(&path).ok()?.modified().ok()?, path)))
        .collect();
    files.sort();
    for (_, path) in files.iter().take(files.len().saturating_sub(KEEP)) {
        let _ = std::fs::remove_file(path);
    }
}
