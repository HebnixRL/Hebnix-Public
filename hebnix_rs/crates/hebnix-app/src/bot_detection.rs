//! Bot Detection: uploads a Rocket League replay to whosbotting.com and keeps the results.

use crate::messages::AppMsg;
use crossbeam_channel::Sender;
use eframe::egui;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const URL: &str = "https://whosbotting.com/analyze";
const RESULTS_FILE: &str = "bot_detection_results.json";
const MAX_REPLAY_BYTES: u64 = 100 * 1024 * 1024;
const MAX_RESULTS: usize = 200;
const MAX_LISTED_REPLAYS: usize = 300;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BotPlayer {
    pub name: String,
    pub confidence: f64,
    pub verdict: String,
    pub reason: String,
    pub input_type: String,
    pub platform: String,
    pub platform_id: String,
    pub team: String,
    pub is_bot: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BotResult {
    pub id: String,
    pub name: String,
    pub path: String,
    /// "tag" for a match tagged with the hotkey, "manual" for a chosen replay.
    pub source: String,
    pub at: i64,
    /// "analyzing", "done" or "failed"
    pub state: String,
    #[serde(default)]
    pub error: String,
    #[serde(default)]
    pub players: Vec<BotPlayer>,
    #[serde(default)]
    pub extra: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReplayFile {
    pub path: String,
    pub name: String,
    pub modified: i64,
    pub size: u64,
}

pub struct BotDetection {
    base_dir: PathBuf,
    results: Vec<BotResult>,
    analyzing: HashSet<String>,
    picker: Option<Vec<ReplayFile>>,
    pub capturing_hotkey: bool,
}

impl BotDetection {
    pub fn new(base_dir: &Path) -> Self {
        let mut results: Vec<BotResult> = std::fs::read(base_dir.join(RESULTS_FILE))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        // a check that was running when Hebnix closed can never finish
        for result in results.iter_mut().filter(|r| r.state == "analyzing") {
            result.state = "failed".into();
            result.error = "Hebnix closed before the check finished".into();
        }
        Self {
            base_dir: base_dir.to_path_buf(),
            results,
            analyzing: HashSet::new(),
            picker: None,
            capturing_hotkey: false,
        }
    }

    /// Start checking a replay. A replay already being checked is left alone.
    pub fn start(
        &mut self,
        path: &Path,
        source: &str,
        tx: Sender<AppMsg>,
        ctx: egui::Context,
    ) -> Result<(), String> {
        let id = path
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .ok_or("That replay has no file name")?
            .to_string();
        // a tagged match is only checked (and reported) once
        if source == "tag" && self.results.iter().any(|r| r.id == id && r.state == "done") {
            return Ok(());
        }
        if !self.analyzing.insert(id.clone()) {
            return Ok(());
        }
        self.results.retain(|r| r.id != id);
        self.results.insert(
            0,
            BotResult {
                id: id.clone(),
                name: id.clone(),
                path: path.to_string_lossy().into_owned(),
                source: source.into(),
                at: now(),
                state: "analyzing".into(),
                error: String::new(),
                players: Vec::new(),
                extra: Vec::new(),
            },
        );
        self.results.truncate(MAX_RESULTS);
        let path = path.to_path_buf();
        let worker_id = id.clone();
        let spawn = std::thread::Builder::new()
            .name("bot-detection".into())
            .spawn(move || {
                let result = analyze(&path);
                let _ = tx.send(AppMsg::BotDetectionFinished {
                    id: worker_id,
                    result,
                });
                ctx.request_repaint();
            });
        if let Err(error) = spawn {
            self.analyzing.remove(&id);
            self.finish(&id, Err(format!("Could not start the check: {error}")));
        }
        Ok(())
    }

    /// Store a finished check. Returns how many players look like bots.
    pub fn finish(&mut self, id: &str, result: Result<Value, String>) -> Option<usize> {
        self.analyzing.remove(id);
        let entry = self.results.iter_mut().find(|r| r.id == id)?;
        let bots = match result {
            Ok(value) => {
                entry.players = parse_players(&value);
                entry.extra = value
                    .get("extra_infos")
                    .and_then(Value::as_object)
                    .map(|extra| {
                        extra
                            .iter()
                            .map(|(key, value)| match value.as_str() {
                                Some(text) => format!("{key}: {text}"),
                                None => format!("{key}: {value}"),
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                entry.state = "done".into();
                entry.error.clear();
                Some(entry.players.iter().filter(|p| p.is_bot).count())
            }
            Err(error) => {
                entry.state = "failed".into();
                entry.error = error;
                None
            }
        };
        self.save();
        bots
    }

    /// The replay path and source of a failed check, so it can be sent again.
    pub fn retry_target(&self, id: &str) -> Option<(PathBuf, String)> {
        self.results
            .iter()
            .find(|r| r.id == id && r.state == "failed")
            .map(|r| (PathBuf::from(&r.path), r.source.clone()))
    }

    pub fn remove(&mut self, id: &str) {
        if self.analyzing.contains(id) {
            return;
        }
        self.results.retain(|r| r.id != id);
        self.save();
    }

    fn save(&self) {
        let Ok(bytes) = serde_json::to_vec_pretty(&self.results) else {
            return;
        };
        let temporary = self.base_dir.join("bot_detection_results.tmp");
        if std::fs::write(&temporary, bytes).is_ok()
            && std::fs::rename(&temporary, self.base_dir.join(RESULTS_FILE)).is_err()
        {
            // renaming over an existing file can fail on Windows; write it directly instead
            if let Ok(bytes) = serde_json::to_vec_pretty(&self.results) {
                let _ = std::fs::write(self.base_dir.join(RESULTS_FILE), bytes);
            }
            let _ = std::fs::remove_file(&temporary);
        }
    }

    pub fn open_picker(&mut self, directories: &[PathBuf]) {
        self.picker = Some(list_replays(directories));
    }

    pub fn close_picker(&mut self) {
        self.picker = None;
    }

    /// The path of a listed replay, if `path` is one of them.
    pub fn picked(&self, path: &str) -> Option<PathBuf> {
        self.picker
            .as_ref()?
            .iter()
            .find(|file| file.path == path)
            .map(|file| PathBuf::from(&file.path))
    }

    pub fn web_state(&self) -> Value {
        serde_json::json!({
            "results": self.results,
            "picker": self.picker,
            "busy": !self.analyzing.is_empty(),
            "capturing": self.capturing_hotkey,
        })
    }
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// The replay folders Rocket League saves to: Demos (Steam) and DemosEpic, plus any extra folders.
pub fn replay_folders(extra: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
    let mut folders: Vec<PathBuf> = extra.into_iter().collect();
    if let Some(documents) = hebnix_sdk::utils::paths::documents_dir() {
        folders.push(crate::auto_upload_replays::replay_directory_in(&documents, true));
        folders.push(crate::auto_upload_replays::replay_directory_in(&documents, false));
    }
    folders.sort();
    folders.dedup();
    folders
}

fn list_replays(directories: &[PathBuf]) -> Vec<ReplayFile> {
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
            if !metadata.is_file() || metadata.len() > MAX_REPLAY_BYTES {
                continue;
            }
            let modified = metadata
                .modified()
                .ok()
                .and_then(|m| m.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs() as i64);
            files.push(ReplayFile {
                name: path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Replay")
                    .to_string(),
                path: path.to_string_lossy().into_owned(),
                modified,
                size: metadata.len(),
            });
        }
    }
    files.sort_by(|a, b| b.modified.cmp(&a.modified));
    files.truncate(MAX_LISTED_REPLAYS);
    files
}

/// POST the raw replay bytes to the detector and return its JSON answer.
fn analyze(path: &Path) -> Result<Value, String> {
    use std::io::Read;
    let file = std::fs::File::open(path).map_err(|e| format!("could not open the replay: {e}"))?;
    let mut data = Vec::new();
    file.take(MAX_REPLAY_BYTES + 1)
        .read_to_end(&mut data)
        .map_err(|e| format!("could not read the replay: {e}"))?;
    if data.len() as u64 > MAX_REPLAY_BYTES {
        return Err("the replay file is too large".into());
    }
    let client = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(120))
        .build()
        .map_err(|e| e.to_string())?;
    let response = client
        .post(URL)
        .header(reqwest::header::CONTENT_TYPE, "application/replay")
        .header(reqwest::header::USER_AGENT, "hebnix-bot-detection/1.0")
        .body(data)
        .send()
        .map_err(|e| format!("could not reach whosbotting.com: {e}"))?;
    let status = response.status();
    let body = response
        .text()
        .map_err(|e| format!("could not read the answer ({status}): {e}"))?;
    if !status.is_success() {
        let detail: String = body.chars().take(200).collect();
        return Err(format!("whosbotting.com returned {status}: {detail}"));
    }
    serde_json::from_str(&body).map_err(|e| format!("whosbotting.com sent an unreadable answer: {e}"))
}

fn parse_players(result: &Value) -> Vec<BotPlayer> {
    let mut players: Vec<BotPlayer> = result
        .get("player_results")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .map(|p| {
                    let id = p.get("platform_id").and_then(Value::as_array);
                    let part = |index: usize| {
                        id.and_then(|id| id.get(index))
                            .map(|v| match v.as_str() {
                                Some(text) => text.to_string(),
                                None => v.to_string(),
                            })
                            .unwrap_or_else(|| "?".into())
                    };
                    let platform = part(0);
                    let confidence = p
                        .get("confidence_percent")
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0);
                    let toggling = p.get("is_toggling").and_then(Value::as_bool).unwrap_or(false);
                    let ai_bot = platform.trim().eq_ignore_ascii_case("bot");
                    BotPlayer {
                        name: p
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("Unknown")
                            .to_string(),
                        confidence,
                        verdict: describe(confidence, &platform).into(),
                        reason: if toggling {
                            "Toggling".into()
                        } else {
                            String::new()
                        },
                        input_type: if p.get("is_kbm").and_then(Value::as_bool).unwrap_or(false) {
                            "Keyboard & Mouse".into()
                        } else {
                            "Controller".into()
                        },
                        platform,
                        platform_id: part(1),
                        team: match p.get("team_num").and_then(Value::as_i64) {
                            Some(0) => "Blue".into(),
                            Some(1) => "Orange".into(),
                            _ => String::new(),
                        },
                        is_bot: confidence > 40.0 || ai_bot,
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    players.sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
    players
}

/// The wording whosbotting.com uses for a confidence.
fn describe(confidence: f64, platform: &str) -> &'static str {
    if confidence <= 0.0 {
        "No signs of botting."
    } else if confidence <= 20.0 {
        "Unlikely to be botting."
    } else if confidence <= 40.0 {
        "Somewhat suspicious."
    } else if confidence <= 70.0 {
        "Likely botting."
    } else if platform.trim().eq_ignore_ascii_case("bot") {
        "Is a bot (not analyzed as a cheater)."
    } else {
        "Definitely botting."
    }
}
