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

struct Recording {
    guid: String,
    rows: Vec<Value>,
    flushed: Instant,
}

impl InputRecorder {
    /// A match began. Without a valid match GUID there is no file name, so nothing is kept.
    pub fn start(&mut self, guid: Option<&str>) {
        self.finish();
        self.current = guid.filter(|guid| valid_guid(guid)).map(|guid| Recording {
            guid: guid.to_owned(),
            rows: Vec::new(),
            flushed: Instant::now(),
        });
    }

    /// One `InputChange` event, as the game sent it.
    pub fn sample(&mut self, input: &Value) {
        let Some(recording) = self.current.as_mut() else { return };
        recording.rows.push(input.clone());
        if recording.flushed.elapsed() >= FLUSH_EVERY {
            recording.flushed = Instant::now();
            save(&recording.guid, &recording.rows);
        }
    }

    /// The match is over: write what was recorded.
    pub fn finish(&mut self) {
        if let Some(recording) = self.current.take().filter(|recording| !recording.rows.is_empty()) {
            save(&recording.guid, &recording.rows);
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
        let ini = dirs::document_dir().map(|docs| docs.join("My Games/Rocket League/TAGame/Config/TAInput.ini"));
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
}

fn load(guid: &str) -> Vec<Value> {
    let Some(dir) = folder() else { return Vec::new() };
    if !valid_guid(guid) { return Vec::new(); }
    std::fs::read(dir.join(format!("{guid}.json")))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|file| file["rows"].as_array().cloned())
        .unwrap_or_default()
}

fn folder() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("Hebnix").join("input-recordings"))
}

fn save(guid: &str, rows: &[Value]) {
    if let Err(error) = write(guid, rows) {
        tracing::warn!("input recording: {error}");
    }
}

fn write(guid: &str, rows: &[Value]) -> Result<(), String> {
    let dir = folder().ok_or("APPDATA is not set")?;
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
