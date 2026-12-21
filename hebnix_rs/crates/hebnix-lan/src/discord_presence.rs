//! Small, dependency-free Discord Rich Presence client.
//!
//! Discord exposes its local RPC endpoint as a Windows named pipe. Keeping the
//! client on its own thread means a missing/restarting Discord client can never
//! stall the UI or the Rocket League monitor.

#[cfg(not(target_os = "linux"))]
use std::fs::{File as Pipe, OpenOptions};
// Linux: Discord's IPC endpoint is a Unix socket, not a named pipe
#[cfg(target_os = "linux")]
use std::os::unix::net::UnixStream as Pipe;
use std::io::{self, Read, Write};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::i18n::{t, t_args};

const RETRY_INTERVAL: Duration = Duration::from_secs(10);
const APPLICATION_ID: &str = "1517810728155746405";
const HEBNIX_DISPLAY_NAME: &str = "Hebnix";
const ROCKET_LEAGUE_DISPLAY_NAME: &str = "Rocket League with Hebnix";
const COMMUNITY_URL: &str = "https://discord.gg/yr6xXb5wQd";
const WEBSITE_URL: &str = "https://hebnix.com/";

#[derive(Clone, Debug, Default)]
pub struct MatchInfo {
    pub gamemode: String,
    pub map: String,
    pub score: String,
}

impl MatchInfo {
    pub fn from_state(
        state: &hebnix_sdk::stats::models::UpdateStateData,
        game: Option<&hebnix_sdk::log::LogGameInfo>,
    ) -> Self {
        let internal_map = if state.game.arena.is_empty() {
            game.and_then(|value| value.map_name.as_deref())
                .unwrap_or_default()
        } else {
            &state.game.arena
        };
        Self {
            gamemode: display_gamemode(game),
            map: display_map_name(internal_map),
            score: display_score(&state.game.teams),
        }
    }

    pub fn update_state(&mut self, state: &hebnix_sdk::stats::models::UpdateStateData) {
        if !state.game.arena.is_empty() {
            self.map = display_map_name(&state.game.arena);
        }
        self.score = display_score(&state.game.teams);
    }
}

#[derive(Clone, Debug, Eq)]
struct Activity {
    name: String,
    details: String,
    state: String,
    started_at: u64,
}

impl PartialEq for Activity {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name && self.details == other.details && self.state == other.state
    }
}

enum Command {
    Configure(bool),
    Activity(Option<Activity>),
    Shutdown,
}

pub struct DiscordPresence {
    tx: Sender<Command>,
    worker: Option<JoinHandle<()>>,
}

impl DiscordPresence {
    pub fn start(enabled: bool) -> Self {
        let (tx, rx) = mpsc::channel();
        let worker = std::thread::Builder::new()
            .name("discord-presence".into())
            .spawn(move || run_worker(rx, enabled))
            .ok();
        Self { tx, worker }
    }

    pub fn configure(&self, enabled: bool) {
        let _ = self.tx.send(Command::Configure(enabled));
    }

    pub fn set_match(&self, settings: &crate::config::SettingsCfg, info: &MatchInfo) {
        let (details, state) = match_activity(settings, info);
        self.set_activity(ROCKET_LEAGUE_DISPLAY_NAME, details, state);
    }

    pub fn set_idle(&self, settings: &crate::config::SettingsCfg, rocket_league_open: bool) {
        if settings.discord_rocket_league_only && !rocket_league_open {
            let _ = self.tx.send(Command::Activity(None));
            return;
        }
        let (details, state) = idle_activity(settings, rocket_league_open);
        let name = if rocket_league_open {
            ROCKET_LEAGUE_DISPLAY_NAME
        } else {
            HEBNIX_DISPLAY_NAME
        };
        self.set_activity(name, details, state);
    }

    fn set_activity(
        &self,
        name: impl Into<String>,
        details: impl Into<String>,
        state: impl Into<String>,
    ) {
        let activity = Activity {
            name: truncate_utf8(name.into().trim(), 128),
            details: truncate_utf8(details.into().trim(), 128),
            state: truncate_utf8(state.into().trim(), 128),
            started_at: unix_time(),
        };
        let _ = self.tx.send(Command::Activity(Some(activity)));
    }

    pub fn stop(&mut self) {
        let _ = self.tx.send(Command::Shutdown);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn idle_activity(
    settings: &crate::config::SettingsCfg,
    rocket_league_open: bool,
) -> (String, String) {
    if !settings.discord_game_state {
        return (
            nonempty(
                &settings.discord_custom_message,
                &t("discord-presence-playing"),
            ),
            String::new(),
        );
    }
    if !rocket_league_open {
        return (String::new(), String::new());
    }
    (
        t("discord-presence-in-game"),
        t("discord-presence-main-menu"),
    )
}

fn match_activity(settings: &crate::config::SettingsCfg, info: &MatchInfo) -> (String, String) {
    let details = if settings.discord_game_state {
        t("discord-presence-in-match")
    } else {
        nonempty(
            &settings.discord_custom_message,
            &t("discord-presence-playing"),
        )
    };
    let mut fields = Vec::with_capacity(3);
    if settings.discord_game_state {
        if settings.discord_show_score && !info.score.is_empty() {
            fields.push(t_args(
                "discord-presence-score",
                &[("score", info.score.as_str().into())],
            ));
        }
        if settings.discord_show_map && !info.map.is_empty() {
            fields.push(info.map.clone());
        }
        if settings.discord_show_gamemode && !info.gamemode.is_empty() {
            fields.push(info.gamemode.clone());
        }
    }
    (details, fields.join(" • "))
}

impl Drop for DiscordPresence {
    fn drop(&mut self) {
        self.stop();
    }
}

fn run_worker(rx: Receiver<Command>, mut enabled: bool) {
    let mut desired: Option<Activity> = None;
    let mut sent: Option<Activity> = None;
    let mut pipe: Option<Pipe> = None;
    let mut nonce = 0_u64;

    loop {
        match rx.recv_timeout(RETRY_INTERVAL) {
            Ok(Command::Configure(next_enabled)) => {
                if enabled != next_enabled {
                    clear_activity(pipe.as_mut(), &mut nonce);
                    pipe = None;
                    sent = None;
                    enabled = next_enabled;
                }
            }
            Ok(Command::Activity(activity)) => {
                if desired != activity {
                    desired = activity;
                }
            }
            Ok(Command::Shutdown) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                clear_activity(pipe.as_mut(), &mut nonce);
                break;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }

        if !enabled {
            continue;
        }

        if pipe.is_none() {
            match connect() {
                Ok(open_pipe) => {
                    tracing::info!("Discord Rich Presence connected");
                    pipe = Some(open_pipe);
                    sent = None;
                }
                Err(_) => continue,
            }
        }

        if desired != sent {
            let result = send_activity(
                pipe.as_mut().expect("pipe was connected above"),
                desired.as_ref(),
                &mut nonce,
            );
            match result {
                Ok(()) => sent = desired.clone(),
                Err(error) => {
                    tracing::debug!(%error, "Discord Rich Presence disconnected");
                    pipe = None;
                    sent = None;
                }
            }
        }
    }
}

fn clear_activity(pipe: Option<&mut Pipe>, nonce: &mut u64) {
    if let Some(pipe) = pipe {
        let _ = send_activity(pipe, None, nonce);
    }
}

/// directories Discord may put its IPC socket in, most common first
#[cfg(target_os = "linux")]
fn ipc_dirs() -> Vec<std::path::PathBuf> {
    use std::path::PathBuf;
    let mut dirs = Vec::new();
    if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from) {
        dirs.push(runtime.clone());
        dirs.push(runtime.join("app/com.discordapp.Discord"));
        dirs.push(runtime.join("app/com.discordapp.DiscordCanary"));
        dirs.push(runtime.join("snap.discord"));
        dirs.push(runtime.join("snap.discord-canary"));
    }
    for var in ["TMPDIR", "TMP", "TEMP"] {
        if let Some(dir) = std::env::var_os(var) {
            dirs.push(PathBuf::from(dir));
        }
    }
    dirs.push(PathBuf::from("/tmp"));
    dirs
}

#[cfg(target_os = "linux")]
fn connect() -> io::Result<Pipe> {
    let mut last_error = None;
    for dir in ipc_dirs() {
        for index in 0..10 {
            let path = dir.join(format!("discord-ipc-{index}"));
            match Pipe::connect(&path) {
                Ok(mut socket) => {
                    socket.set_write_timeout(Some(Duration::from_secs(2)))?;
                    let handshake = serde_json::json!({"v": 1, "client_id": APPLICATION_ID});
                    write_frame(&mut socket, 0, &handshake)?;
                    socket.set_read_timeout(Some(Duration::from_secs(5)))?;
                    read_ready(&mut socket)?;
                    socket.set_read_timeout(None)?;
                    return Ok(socket);
                }
                Err(error) => last_error = Some(error),
            }
        }
    }
    Err(last_error
        .unwrap_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Discord IPC socket not found")))
}

/// Discord answers every frame; nothing here needs the replies, but unread
/// data would eventually fill the socket buffer, so throw it away.
#[cfg(target_os = "linux")]
fn drain_replies(socket: &mut Pipe) {
    let mut scratch = [0u8; 4096];
    if socket.set_nonblocking(true).is_err() {
        return;
    }
    while matches!(socket.read(&mut scratch), Ok(n) if n > 0) {}
    let _ = socket.set_nonblocking(false);
}

#[cfg(not(target_os = "linux"))]
fn connect() -> io::Result<Pipe> {
    let mut last_error = None;
    for index in 0..10 {
        let path = format!(r"\\.\pipe\discord-ipc-{index}");
        match OpenOptions::new().read(true).write(true).open(path) {
            Ok(mut pipe) => {
                let handshake = serde_json::json!({"v": 1, "client_id": APPLICATION_ID});
                write_frame(&mut pipe, 0, &handshake)?;
                read_ready(&mut pipe)?;
                return Ok(pipe);
            }
            Err(error) => last_error = Some(error),
        }
    }
    Err(last_error
        .unwrap_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Discord IPC pipe not found")))
}

fn read_ready(pipe: &mut Pipe) -> io::Result<()> {
    let mut header = [0_u8; 8];
    pipe.read_exact(&mut header)?;
    let opcode = u32::from_le_bytes(header[..4].try_into().expect("four-byte opcode"));
    let length = u32::from_le_bytes(header[4..].try_into().expect("four-byte length")) as usize;
    if opcode != 1 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Discord returned unexpected handshake opcode {opcode}"),
        ));
    }
    if length > 64 * 1024 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Discord handshake response is too large",
        ));
    }

    let mut body = vec![0_u8; length];
    pipe.read_exact(&mut body)?;
    let response: serde_json::Value = serde_json::from_slice(&body).map_err(io::Error::other)?;
    if response.get("evt").and_then(serde_json::Value::as_str) != Some("READY") {
        return Err(io::Error::new(
            io::ErrorKind::ConnectionRefused,
            format!("Discord rejected RPC handshake: {response}"),
        ));
    }
    Ok(())
}

fn send_activity(pipe: &mut Pipe, activity: Option<&Activity>, nonce: &mut u64) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    drain_replies(pipe);
    *nonce = nonce.wrapping_add(1);
    let activity = activity.map(activity_json);
    let payload = serde_json::json!({
        "cmd": "SET_ACTIVITY",
        "args": {"pid": std::process::id(), "activity": activity},
        "nonce": nonce.to_string(),
    });
    write_frame(pipe, 1, &payload)
}

fn activity_json(activity: &Activity) -> serde_json::Value {
    let mut value = serde_json::json!({
        "name": activity.name,
        "type": 0,
        "details": activity.details,
        "state": activity.state,
        "timestamps": {"start": activity.started_at},
        "buttons": [
            {"label": t("discord-button-website"), "url": WEBSITE_URL},
            {"label": t("discord-button-community"), "url": COMMUNITY_URL},
        ],
        "instance": false,
    });
    if activity.state.is_empty() {
        value
            .as_object_mut()
            .expect("activity payload must be an object")
            .remove("state");
    }
    if activity.details.is_empty() {
        value
            .as_object_mut()
            .expect("activity payload must be an object")
            .remove("details");
    }
    value
}

fn write_frame(pipe: &mut Pipe, opcode: u32, payload: &serde_json::Value) -> io::Result<()> {
    let body = serde_json::to_vec(payload).map_err(io::Error::other)?;
    let length = u32::try_from(body.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "Discord payload is too large"))?;
    pipe.write_all(&opcode.to_le_bytes())?;
    pipe.write_all(&length.to_le_bytes())?;
    pipe.write_all(&body)?;
    pipe.flush()
}

fn nonempty(value: &str, fallback: &str) -> String {
    let value = value.trim();
    if value.is_empty() {
        fallback.to_string()
    } else {
        value.to_string()
    }
}

fn display_score(teams: &[hebnix_sdk::stats::models::TeamState]) -> String {
    let mut teams = teams.iter().collect::<Vec<_>>();
    teams.sort_by_key(|team| team.team_num);
    match teams.as_slice() {
        [blue, orange, ..] => {
            let blue_name = nonempty(&blue.name, "Blue");
            let orange_name = nonempty(&orange.name, "Orange");
            format!("{blue_name} {}–{} {orange_name}", blue.score, orange.score)
        }
        [team] => format!("{}", team.score),
        _ => String::new(),
    }
}

fn display_gamemode(game: Option<&hebnix_sdk::log::LogGameInfo>) -> String {
    let Some(game) = game else {
        return "Private Match".to_string();
    };
    if let Some(name) = game.playlist_id.and_then(hebnix_sdk::utils::playlists::known_name) {
        return name.to_owned();
    }
    if let Some(title) = game
        .playlist_name
        .as_deref()
        .filter(|title| !title.trim().is_empty())
    {
        return title.trim().to_string();
    }
    let class = game
        .game_class
        .as_deref()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if class.contains("basketball") {
        "Hoops"
    } else if class.contains("breakout") {
        "Dropshot"
    } else if class.contains("hockey") {
        "Snow Day"
    } else if class.contains("godball") {
        "Heatseeker"
    } else if class.contains("rumble") || class.contains("items") {
        "Rumble"
    } else if class.contains("knockout") {
        "Knockout"
    } else if class.contains("gridiron") {
        "Gridiron"
    } else if class.contains("soccar") {
        "Soccar"
    } else if game.offline {
        "Private Match"
    } else {
        "Rocket League"
    }
    .to_string()
}

pub use crate::map_name::display_map_name;

fn unix_time() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn truncate_utf8(value: &str, max_bytes: usize) -> String {
    if value.len() <= max_bytes {
        return value.to_string();
    }
    let mut end = max_bytes;
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    value[..end].to_string()
}
