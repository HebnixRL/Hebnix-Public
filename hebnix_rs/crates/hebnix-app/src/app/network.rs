use eframe::egui;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};

const LOGIN: &str = "https://api.hebnix.com/network/v1";
const REQUEST: &str = "https://req.hebnix.com/network/v1";
const HEARTBEAT: Duration = Duration::from_secs(60);

#[derive(Clone, Serialize, Deserialize)]
struct Session {
    device: String,
    token: String,
    #[serde(default)]
    player_id: Option<String>,
}

#[cfg(windows)]
fn credential(save: Option<&Session>) -> Result<Option<Session>, String> {
    use windows::{
        Win32::Security::Credentials::*,
        core::{PCWSTR, PWSTR},
    };
    let mut target: Vec<u16> = "Hebnix Network".encode_utf16().chain([0]).collect();
    unsafe {
        if let Some(session) = save {
            let mut bytes = serde_json::to_vec(session).map_err(|e| e.to_string())?;
            let entry = CREDENTIALW {
                Type: CRED_TYPE_GENERIC,
                TargetName: PWSTR(target.as_mut_ptr()),
                CredentialBlobSize: bytes.len() as u32,
                CredentialBlob: bytes.as_mut_ptr(),
                Persist: CRED_PERSIST_LOCAL_MACHINE,
                ..Default::default()
            };
            CredWriteW(&entry, 0).map_err(|e| e.to_string())?;
            return Ok(None);
        }
        let mut entry = std::ptr::null_mut();
        if let Err(error) = CredReadW(PCWSTR(target.as_ptr()), CRED_TYPE_GENERIC, None, &mut entry)
        {
            if error.code().0 as u32 == 0x80070490 {
                return Ok(None);
            }
            return Err(error.to_string());
        }
        let result = if (*entry).CredentialBlobSize == 0 {
            Ok(None)
        } else {
            serde_json::from_slice(std::slice::from_raw_parts(
                (*entry).CredentialBlob,
                (*entry).CredentialBlobSize as usize,
            ))
            .map(Some)
            .map_err(|e| e.to_string())
        };
        CredFree(entry.cast());
        result
    }
}

#[cfg(not(windows))]
fn credential(_: Option<&Session>) -> Result<Option<Session>, String> {
    Ok(None)
}

fn secret() -> String {
    use rand::RngCore;
    let mut bytes = [0; 32];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Player {
    player_id: String,
    username: String,
    #[serde(default)]
    status: String,
    #[serde(default)]
    direction: String,
    presence: Option<Presence>,
    #[serde(default)]
    links: Vec<FriendLink>,
    /// Their Discord display name. None until they sign in to a server that stores it.
    #[serde(default)]
    discord_name: Option<String>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FriendLink {
    platform: String,
    platform_id: String,
    #[serde(default)]
    display_name: String,
}

impl FriendLink {
    fn key(&self) -> String { link_key(&self.platform, &self.platform_id) }

    /// Its name, or else its platform's.
    fn label(&self) -> &str {
        if self.display_name.is_empty() { platform_name(&self.platform) } else { &self.display_name }
    }
}

#[derive(Clone, Deserialize)]
struct Presence {
    state: String,
}

impl Player {
    fn presence_label(&self) -> &'static str {
        match self
            .presence
            .as_ref()
            .map(|presence| presence.state.as_str())
        {
            Some("main_menu") => "Main Menu",
            Some("in_game") => "In Game",
            Some("in_training") => "In Training",
            Some("in_lan_match") => "In LAN Match",
            _ => "Offline",
        }
    }

    fn online(&self) -> bool {
        self.presence_label() != "Offline"
    }
}

struct Snapshot {
    unavailable_updates: Vec<String>,
    friends: Vec<Player>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AccountSettings {
    presence_visibility: String,
    friend_code: String,
    /// Rocket League accounts this Discord user owns, from `me`.
    #[serde(default)]
    links: Vec<FriendLink>,
}

/// The suppression key for an account: the app's platform code and the ID.
/// The server answers with its own platform names.
fn link_key(platform: &str, platform_id: &str) -> String {
    let platform = match platform.to_ascii_lowercase().as_str() {
        "ps4" | "ps5" | "psn" => "psn".to_owned(),
        "xboxone" | "xbox" | "xbl" => "xbox".to_owned(),
        other => other.to_owned(),
    };
    format!("{platform}:{platform_id}")
}

enum Update {
    GuestPresence,
    AccountSettings(AccountSettings),
    FriendRequestSent,
    FriendRanks(String, hebnix_sdk::tracker::PlayerStats),
    Linked(Value),
    LinkTaken(Value, String),
    Unlinked(String),
    SignedIn(Session),
    Snapshot(Snapshot),
    Modified,
    FriendRemoved(String),
}

struct Failure {
    message: String,
    status: u16,
    retry_after: Duration,
}

impl From<String> for Failure {
    fn from(message: String) -> Self {
        Self {
            message,
            status: 0,
            retry_after: Duration::ZERO,
        }
    }
}

fn response(response: reqwest::blocking::Response) -> Result<Value, Failure> {
    let status = response.status();
    let retry_after = response
        .headers()
        .get("retry-after")
        .and_then(|header| header.to_str().ok())
        .and_then(|header| header.parse().ok())
        .map_or(HEARTBEAT, Duration::from_secs);
    if !status.is_success() {
        let body = response.json::<Value>().unwrap_or_default();
        hebnix_sdk::req_auth::observe_response(status.as_u16(), &body);
        return Err(Failure {
            message: body["error"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| format!("Hebnix Network returned HTTP {status}")),
            status: status.as_u16(),
            retry_after,
        });
    }
    response
        .json()
        .map_err(|_| "Invalid Hebnix Network response".to_owned().into())
}

fn sign_in(client: reqwest::blocking::Client, mut session: Session) -> Result<Update, Failure> {
    let claim = secret();
    let challenge = |value: &str| format!("{:x}", Sha256::digest(value.as_bytes()));
    let start = response(client.post(format!("{LOGIN}/login/start"))
        .json(&json!({"deviceChallenge": challenge(&session.device), "claimChallenge": challenge(&claim)}))
        .send().map_err(|_| "Could not start Discord sign-in".to_owned())?)?;
    let url = start["authorizeUrl"]
        .as_str()
        .and_then(|url| reqwest::Url::parse(url).ok())
        .filter(|url| {
            url.scheme() == "https"
                && url.username().is_empty()
                && url.password().is_none()
                && url.port().is_none()
                && matches!(
                    url.host_str(),
                    Some("discord.com" | "discordapp.com" | "api.hebnix.com")
                )
        })
        .ok_or_else(|| "Invalid Discord authorization URL".to_owned())?;
    let id = start["loginId"]
        .as_str()
        .ok_or_else(|| "Missing login ID".to_owned())?;
    let expires = start["expiresIn"]
        .as_u64()
        .ok_or_else(|| "Missing login expiry".to_owned())?;
    open::that(url.as_str()).map_err(|_| "Could not open the Discord sign-in page".to_owned())?;
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(expires) {
        std::thread::sleep(Duration::from_secs(5));
        if started.elapsed() >= Duration::from_secs(expires) {
            break;
        }
        let redeem = client
            .post(format!("{LOGIN}/login/redeem"))
            .json(&json!({"loginId": id, "claimSecret": claim, "deviceSecret": session.device}))
            .send()
            .map_err(|_| "Could not check Discord sign-in".to_owned())?;
        if redeem.status().as_u16() == 202 {
            continue;
        }
        let redeemed = response(redeem)?;
        session.player_id = redeemed["playerId"].as_str().map(str::to_owned);
        session.token = redeemed["token"]
            .as_str()
            .filter(|token| !token.is_empty())
            .ok_or_else(|| "Missing Network session token".to_owned())?
            .to_owned();
        credential(Some(&session))?;
        return Ok(Update::SignedIn(session));
    }
    Err("Discord sign-in expired".to_owned().into())
}

fn request(
    client: &reqwest::blocking::Client,
    session: &Session,
    method: reqwest::Method,
    path: &str,
    query: Option<&str>,
    body: Option<Value>,
) -> Result<Value, Failure> {
    let mut request = client
        .request(method.clone(), format!("{REQUEST}/{path}"))
        .bearer_auth(&session.token)
        .header("X-Hebnix-Device", &session.device)
        .header("Content-Type", "application/json");
    if path != "presence" {
        request = request.header("X-App-Token", hebnix_sdk::req_auth::app_token()?);
    }
    if let Some(cursor) = query {
        request = request.query(&[("after", cursor)]);
    }
    if let Some(body) = body {
        request = request.json(&body);
    }
    response(
        request
            .send()
            .map_err(|_| "Could not reach Hebnix Network".to_owned())?,
    )
    .map_err(|mut failure| {
        failure.message = format!("{method} /network/v1/{path} · {}", failure.message);
        failure
    })
}

/// A Discord username as the user typed it, or None when Discord doesn't allow it.
fn discord_username(text: &str) -> Option<String> {
    let name = text.trim().trim_start_matches('@').to_ascii_lowercase();
    let valid = (2..=32).contains(&name.len())
        && !name.contains("..")
        && name.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'.' | b'_'));
    valid.then_some(name)
}

/// The player ID Rocket League's own servers use for a linked account. The server
/// answers with its own platform names, such as `Epic`, so case and spelling vary.
fn game_player_id(platform: &str, platform_id: &str) -> Option<String> {
    let platform = match platform.trim().to_ascii_lowercase().as_str() {
        "steam" => "Steam",
        "epic" | "epicgames" => "Epic",
        "psn" | "ps4" | "ps5" | "playstation" => "PS4",
        "xbox" | "xbl" | "xboxone" => "XboxOne",
        "switch" | "nintendo" => "Switch",
        _ => return None,
    };
    let id = platform_id.trim();
    (!id.is_empty() && !id.contains('|')).then(|| format!("{platform}|{id}|0"))
}

/// Which of a friend's accounts has its options open: the one picked, or their only one.
fn open_link<'a>(picked: &HashMap<String, String>, player: &'a Player) -> Option<&'a FriendLink> {
    match picked.get(&player.player_id) {
        Some(key) => player.links.iter().find(|link| link.key() == *key),
        None => player.links.first().filter(|_| player.links.len() == 1),
    }
}

#[derive(Clone)]
struct Avatar {
    uri: String,
    bytes: Arc<[u8]>,
}

/// Nobody has this ID, so the server answers with the picture it gives everyone without one.
const NO_PICTURE: &str = "player-999999999999";

/// The friend's own picture, or None when they have none.
fn fetch_avatar(session: &Session, player_id: &str) -> Option<Avatar> {
    static PLACEHOLDER: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    let picture = fetch_picture(session, player_id)?;
    if PLACEHOLDER.get().is_none() {
        if let Some(placeholder) = fetch_picture(session, NO_PICTURE) {
            let _ = PLACEHOLDER.set(placeholder);
        }
    }
    if PLACEHOLDER.get() == Some(&picture) {
        return None;
    }
    avatar_from(&picture)
}

/// Sized for the friends list, as every header update carries all of them.
fn avatar_from(picture: &[u8]) -> Option<Avatar> {
    use base64::Engine;
    let mut png = std::io::Cursor::new(Vec::new());
    image::load_from_memory(picture).ok()?.thumbnail(96, 96)
        .write_to(&mut png, image::ImageFormat::Png).ok()?;
    let bytes = png.into_inner();
    Some(Avatar {
        uri: format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(&bytes)),
        bytes: Arc::from(bytes),
    })
}

fn fetch_picture(session: &Session, player_id: &str) -> Option<Vec<u8>> {
    if player_id.is_empty()
        || !player_id.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return None;
    }
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(12))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .ok()?;
    let reply = client
        .get(format!("{REQUEST}/avatars/{player_id}"))
        .bearer_auth(&session.token)
        .header("X-Hebnix-Device", &session.device)
        .header("X-App-Token", hebnix_sdk::req_auth::app_token().ok()?)
        .send()
        .ok()?;
    if !reply.status().is_success() {
        return None;
    }
    // The server keeps pictures up to 1 MB.
    let bytes = reply.bytes().ok().filter(|bytes| !bytes.is_empty() && bytes.len() <= 1_000_000)?;
    Some(bytes.to_vec())
}

fn local_player_link() -> Option<Value> {
    let (platform, id, _) =
        hebnix_sdk::utils::parse_primary_id(&hebnix_sdk::log::local_player_id()?)?;
    let platform = match platform.as_str() {
        "steam" => "steam",
        "epic" | "epicgames" => "epic",
        "psn" | "ps4" | "ps5" | "playstation" => "psn",
        "xbl" | "xbox" | "xboxone" => "xbox",
        "switch" | "nintendo" => "switch",
        _ => return None,
    };
    let id = id.trim();
    if id.is_empty() || id == "0" {
        return None;
    }
    Some(json!({"platform": platform, "platformId": id}))
}

fn refresh(
    client: reqwest::blocking::Client,
    session: Session,
    presence: Option<Value>,
) -> Result<Update, Failure> {
    let mut unavailable_updates = Vec::new();
    if let Some(presence) = presence {
        if let Err(failure) = request(
            &client,
            &session,
            reqwest::Method::PUT,
            "presence",
            None,
            Some(presence),
        ) {
            if failure.status != 404 {
                return Err(failure);
            }
            unavailable_updates.push(failure.message);
        }
    }
    let friends = request(
        &client,
        &session,
        reqwest::Method::GET,
        "friends",
        None,
        None,
    )?;
    let friends = serde_json::from_value(friends["friends"].clone())
        .map_err(|_| "Invalid friends list".to_owned())?;
    Ok(Update::Snapshot(Snapshot {
        friends,
        unavailable_updates,
    }))
}

#[derive(Clone, Copy, Default, PartialEq)]
enum View {
    #[default]
    Friends,
    Pending,
    AddFriend,
    Settings,
}

#[derive(Default, serde::Deserialize, serde::Serialize)]
#[serde(default)]
struct PresenceNotificationSettings {
    hide_match_users: bool,
    hide: bool,
    /// Neither send the equipped spawned title nor show other players'.
    hide_titles: bool,
    /// Accounts the user unlinked; they are not linked again automatically.
    unlinked: Vec<String>,
    /// Show friends by their Discord display name instead of their account's.
    discord_names: bool,
    /// The account each friend was last seen online with, as `link_key`, by player ID.
    /// Kept here because the server only knows it while they are online.
    last_accounts: HashMap<String, String>,
    #[serde(skip)]
    loaded: bool,
}

impl PresenceNotificationSettings {
    fn path() -> std::io::Result<std::path::PathBuf> {
        dirs::config_dir()
            .map(|dir| dir.join("Hebnix").join("network-notifications.json"))
            .ok_or_else(|| std::io::Error::other("Hebnix configuration directory unavailable"))
    }

    fn load(&mut self) {
        if self.loaded {
            return;
        }
        if let Ok(path) = Self::path() {
            if let Ok(bytes) = std::fs::read(path) {
                if let Ok(settings) = serde_json::from_slice(&bytes) {
                    *self = settings;
                }
            }
        }
        self.loaded = true;
    }

    fn save(&self) -> std::io::Result<()> {
        let path = Self::path()?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, serde_json::to_vec(self)?)
    }

    /// Notes the account each online friend is on. True when that changed anything.
    fn remember_accounts(&mut self, friends: &[Player]) -> bool {
        let mut changed = false;
        for player in friends.iter().filter(|player| player.status == "accepted" && player.online()) {
            let Some(key) = player.links.first().map(FriendLink::key) else { continue };
            if self.last_accounts.get(&player.player_id) != Some(&key) {
                self.last_accounts.insert(player.player_id.clone(), key);
                changed = true;
            }
        }
        changed
    }

    /// The account this friend was last online with, if one was seen and is still linked.
    fn last_account<'a>(&self, player: &'a Player) -> Option<&'a FriendLink> {
        let key = self.last_accounts.get(&player.player_id)?;
        player.links.iter().find(|link| link.key() == *key)
    }

    /// The name of the account they are or were last online with.
    fn account_name<'a>(&self, player: &'a Player) -> &'a str {
        // The server puts the account they are online with first.
        let last = if player.online() { None } else { self.last_account(player) };
        last.or_else(|| player.links.first())
            .map(|link| link.display_name.as_str())
            .filter(|name| !name.is_empty())
            .unwrap_or(&player.username)
    }

    /// The name to show a friend by. Without a known Discord name it is the account's.
    fn shown_name<'a>(&self, player: &'a Player) -> &'a str {
        player.discord_name.as_deref()
            .filter(|name| self.discord_names && !name.is_empty())
            .unwrap_or_else(|| self.account_name(player))
    }
}

#[derive(Default)]
pub(super) struct Network {
    loaded: bool,
    live: Option<mpsc::Receiver<LiveEvent>>,
    live_presence: Arc<Mutex<Value>>,
    live_token: Option<String>,
    live_cancel: Option<mpsc::Sender<()>>,
    live_healthy: bool,
    /// Set once the server turns out not to offer the v2 live protocol.
    live_legacy: bool,
    live_v2: bool,
    live_match: Arc<Mutex<Value>>,
    /// Online count and the people who chose to be listed (v2 only).
    online_count: Option<u64>,
    community: Vec<CommunityMember>,
    live_retry: Option<Instant>,
    live_failures: u32,
    linked: Option<Value>,
    next_link_check: Option<Instant>,
    match_presence: Option<Value>,
    presence_account: Option<Value>,
    next_presence_account_check: Option<Instant>,
    match_state: Option<&'static str>,
    open: bool,
    session: Option<Session>,
    error: String,
    job: Option<mpsc::Receiver<Result<Update, Failure>>>,
    /// Regular checks nobody asked for. They never disable the panel's buttons.
    background: Option<mpsc::Receiver<Result<Update, Failure>>>,
    /// The error shown and when it appeared, so an old one goes away by itself.
    error_shown: Option<(String, Instant)>,
    /// Why the game can't take a `GameAction` right now, from the app each frame.
    game_blocked: Option<&'static str>,
    /// What to ask the game, a name to show and the game's text for the player.
    pending_game: Option<(GameAction, String, String)>,
    next_poll: Option<Instant>,
    rate_limited_until: Option<Instant>,
    next_heartbeat: Option<Instant>,
    rocket_league_running: bool,
    snapshot: Option<Snapshot>,
    last_online: HashMap<String, Instant>,
    first_directory: Option<Instant>,
    friend_ranks: HashMap<String, hebnix_sdk::tracker::PlayerStats>,
    match_players: Vec<(String, String, String)>,
    match_notified: std::collections::HashSet<(String, String)>,
    /// Spawned titles of the Hebnix users in this match, by platform and ID.
    match_titles: HashMap<(String, String), crate::patcher::live_cosmetics::SharedTitle>,
    live_title: Arc<Mutex<Value>>,
    match_lookup: Option<mpsc::Receiver<Vec<(String, String, String)>>>,
    next_match_lookup: Option<Instant>,
    notification_settings: PresenceNotificationSettings,
    account_settings: Option<AccountSettings>,
    account_settings_session: Option<String>,
    account_settings_requested: bool,
    friend_code_input: String,
    /// The Add tab takes a friend code instead of a Discord username.
    add_by_code: bool,
    username_input: String,
    /// Friend requests accepted by the server; the web panel clears its input when it changes.
    requests_sent: u32,
    avatars: HashMap<String, Option<Avatar>>,
    avatar_job: Option<mpsc::Receiver<(String, Option<Avatar>)>>,
    friend_open: std::collections::HashSet<String>,
    /// The account whose options are open for a friend, as `link_key`. Empty when closed.
    friend_link: HashMap<String, String>,
    /// Accounts whose ranks were asked for, as `link_key`.
    ranks_open: std::collections::HashSet<String>,
    friend_query: String,
    view: View,
    /// The friend the delete dialog is about.
    confirm_remove: Option<String>,
}

impl Network {
    pub(super) fn web_snapshot(&self) -> Value {
        let session = self.session.as_ref().filter(|session| !session.token.is_empty());
        let signed_in = session.is_some();
        let settings = self.account_settings.as_ref().filter(|_| {
            session.is_some_and(|session| self.account_settings_session.as_ref() == Some(&session.token))
        });
        let names = &self.notification_settings;
        let players: Vec<_> = self.snapshot.iter().flat_map(|snapshot| &snapshot.friends)
            .map(|player| {
                let last = names.last_account(player).map(FriendLink::key);
                let links: Vec<_> = player.links.iter().enumerate().map(|(index, link)| {
                    let stats = self.friend_ranks.get(&format!("{}:{}", link.platform, link.platform_id));
                    let mut ranks: Vec<_> = stats.into_iter().flat_map(|stats| stats.ranks.values()).collect();
                    ranks.sort_by_key(|rank| rank.playlist_id);
                    json!({
                        "key": link.key(), "platform": platform_name(&link.platform), "name": link.display_name,
                        "online": player.online() && index == 0, "last": !player.online() && last.as_ref() == Some(&link.key()),
                        "loaded": stats.is_some(), "error": stats.and_then(|stats| stats.error.as_deref()),
                        "ranks": ranks.into_iter().map(|rank| json!({
                            "mode": rank.playlist_name, "rank": format!("{} {}", rank.tier_name, rank.division_name),
                        })).collect::<Vec<_>>(),
                    })
                }).collect();
                json!({
                    "id": player.player_id, "name": names.shown_name(player), "status": player.status,
                    "account_name": names.account_name(player), "discord_name": player.discord_name,
                    "direction": player.direction, "presence": player.presence_label(), "online": player.online(),
                    "avatar": self.avatars.get(&player.player_id).and_then(|avatar| avatar.as_ref()).map(|avatar| avatar.uri.as_str()),
                    "links": links,
                })
            }).collect();
        json!({
            "signed_in": signed_in, "enabled": self.actions_enabled(), "busy": self.busy(),
            "error": self.error, "players": players,
            "warnings": self.snapshot.as_ref().filter(|_| self.rocket_league_running).map(|snapshot| &snapshot.unavailable_updates),
            "game_blocked": self.game_blocked,
            "discord_names": self.notification_settings.discord_names,
            "requests_sent": self.requests_sent,
            "friend_code": settings.map(|settings| &settings.friend_code),
            "presence": settings.map(|settings| &settings.presence_visibility),
            "hide_match_users": self.notification_settings.hide_match_users,
            "hide_presence": self.notification_settings.hide,
            "hide_titles": self.notification_settings.hide_titles,
            "links": settings.map(|settings| settings.links.iter().map(|link| json!({
                "platform": link.platform, "platformId": link.platform_id, "name": link.display_name,
            })).collect::<Vec<_>>()),
            "unlinked": self.notification_settings.unlinked,
            "online_count": self.online_count,
            "community": self.listed_players(),
        })
    }

    pub(super) fn web_action(&mut self, ctx: &egui::Context, action: WebAction) {
        use WebAction::*;
        match action {
            Notifications { hide_match_users, hide_presence, hide_titles } => {
                self.notification_settings.hide_titles = hide_titles;
                self.notification_settings.hide_match_users = hide_match_users;
                self.notification_settings.hide = hide_presence;
                if let Err(error) = self.notification_settings.save() {
                    self.error = error.to_string();
                }
                return;
            }
            NameMode { discord } => {
                self.set_name_mode(discord);
                return;
            }
            SignOut => {
                self.sign_out();
                return;
            }
            _ if !self.actions_enabled() => return,
            _ => {}
        }
        let session = self.session.clone().filter(|session| !session.token.is_empty());
        if matches!(&action, SignIn) && session.is_none() {
            let session = self.session.clone().unwrap_or_else(|| Session {
                device: secret(), token: String::new(), player_id: None,
            });
            self.start(ctx, move |client| {
                credential(Some(&session))?;
                sign_in(client, session)
            });
            return;
        }
        let Some(session) = session else { return };
        if self.account_settings_session.as_ref() != Some(&session.token) {
            self.account_settings_session = Some(session.token.clone());
            self.account_settings = None;
            self.account_settings_requested = false;
        }
        match action {
            LoadSettings if self.account_settings.is_none() => {
                self.account_settings_requested = true;
                self.account_settings_request(ctx, session, None);
            }
            Presence { value } if matches!(value.as_str(), "friends" | "offline" | "everyone") => {
                self.account_settings_request(ctx, session, Some(value));
            }
            Unlink { platform, platform_id } => self.unlink(ctx, session, platform, platform_id),
            Relink { key } => self.relink(&key),
            Add { code } if code.len() == 8 && code.bytes().all(|byte| byte.is_ascii_alphanumeric()) => {
                self.send_request(ctx, session, "friendCode", code.to_ascii_uppercase());
            }
            AddUsername { username } => match discord_username(&username) {
                Some(username) => self.send_request(ctx, session, "username", username),
                None => self.error = "That is not a Discord username.".into(),
            },
            Game { id, key, action } => self.game_action(&id, &key, action),
            Friend { id, operation } => {
                let Some(player) = self.snapshot.as_ref().and_then(|snapshot| snapshot.friends.iter().find(|player| player.player_id == id)) else { return };
                let valid = match operation.as_str() {
                    "remove" | "remove_block" => player.status == "accepted",
                    "block" => matches!(player.status.as_str(), "accepted" | "pending"),
                    "accept" | "deny" => player.status == "pending" && player.direction == "incoming",
                    "cancel" => player.status == "pending" && player.direction == "outgoing",
                    "unblock" => player.status == "blocked",
                    _ => false,
                };
                if valid {
                    self.friend_operation(ctx, session, id, operation);
                }
            }
            Ranks { id, key } => {
                if let Some(link) = self.friend_account(&id, &key).map(|(_, link)| link.clone()) {
                    self.fetch_ranks(ctx, link);
                }
            }
            _ => {}
        }
    }

    fn set_name_mode(&mut self, discord: bool) {
        self.notification_settings.discord_names = discord;
        if let Err(error) = self.notification_settings.save() {
            self.error = error.to_string();
        }
    }

    /// Changes a friendship. `remove_block` is both at once: the server keeps a friendship
    /// under a block, so without the removal unblocking would bring them back.
    fn friend_operation(&mut self, ctx: &egui::Context, session: Session, peer: String, operation: String) {
        self.start(ctx, move |client| {
            let send = |operation: &str| {
                request(&client, &session, reqwest::Method::POST, "friends", None,
                    Some(json!({"peer": peer, "operation": operation})))
            };
            match operation.as_str() {
                "remove_block" => {
                    // Blocked first, so they can't send a new request in between.
                    send("block")?;
                    send("remove")?;
                }
                "cancel" => {
                    send("cancel").map_err(|mut failure| {
                        // The operation is valid, so a server that rejects it doesn't have it.
                        if failure.status == 400 {
                            failure.message = "Hebnix Network can't cancel requests yet.".into();
                        }
                        failure
                    })?;
                }
                operation => { send(operation)?; }
            }
            Ok(match operation.as_str() {
                "remove" | "cancel" => Update::FriendRemoved(peer),
                _ => Update::Modified,
            })
        });
    }

    /// An accepted friend and one of their accounts, by `link_key`.
    fn friend_account(&self, id: &str, key: &str) -> Option<(&Player, &FriendLink)> {
        let player = self.snapshot.as_ref()?.friends.iter()
            .find(|player| player.player_id == id && player.status == "accepted")?;
        Some((player, player.links.iter().find(|link| link.key() == key)?))
    }

    fn fetch_ranks(&mut self, ctx: &egui::Context, link: FriendLink) {
        let key = format!("{}:{}", link.platform, link.platform_id);
        if self.friend_ranks.contains_key(&key) {
            return;
        }
        self.start(ctx, move |_| {
            let stats = hebnix_sdk::tracker::TrackerClient::default()
                .fetch_profile(&link.platform, &link.platform_id)
                .unwrap_or_else(|error| hebnix_sdk::tracker::PlayerStats { error: Some(error), ..Default::default() });
            Ok(Update::FriendRanks(key, stats))
        });
    }

    /// Sends a friend request. `field` is how the player was named: "friendCode" or "username".
    fn send_request(&mut self, ctx: &egui::Context, session: Session, field: &'static str, value: String) {
        self.start(ctx, move |client| {
            request(&client, &session, reqwest::Method::POST, "friends", None,
                Some(json!({"operation": "send", field: value})))
                .map_err(|mut failure| {
                    // Usernames are checked before sending, so a server that rejects one doesn't take them.
                    if field == "username" && failure.status == 400 {
                        failure.message = "Hebnix Network can't add players by Discord username yet. Use their friend code.".into();
                    }
                    failure
                })?;
            Ok(Update::FriendRequestSent)
        });
    }

    /// Whether anyone could be invited to a party, so whether it is worth finding out if the game can.
    pub(super) fn has_friends(&self) -> bool {
        self.snapshot.as_ref().is_some_and(|snapshot| snapshot.friends.iter().any(|player| player.status == "accepted"))
    }

    pub(super) fn set_game_blocked(&mut self, reason: Option<&'static str>) { self.game_blocked = reason; }

    /// What the app should ask the game, the name to show and the game's text for the player.
    pub(super) fn take_game_action(&mut self) -> Option<(GameAction, String, String)> { self.pending_game.take() }

    pub(super) fn game_action_failed(&mut self, error: String) { self.error = error; }

    /// Something the user is waiting for: their own action, or the first friends list.
    fn busy(&self) -> bool { self.job.is_some() || self.background.is_some() && self.snapshot.is_none() }

    fn game_action(&mut self, id: &str, key: &str, action: GameAction) {
        if let Some(reason) = self.game_blocked {
            self.error = reason.into();
            return;
        }
        let Some((name, link)) = self.friend_account(id, key)
            .map(|(player, link)| (player.username.clone(), link.clone()))
        else { return };
        let Some(player) = game_player_id(&link.platform, &link.platform_id) else {
            self.error = format!("That {} account has no usable player ID.", platform_name(&link.platform));
            return;
        };
        let name = if link.display_name.is_empty() { name } else { link.display_name };
        self.error.clear();
        self.pending_game = Some((action, name, player));
    }

    /// Removes an account from the signed-in Discord user. The server takes the
    /// user from the session token and device secret, never from the request.
    fn unlink(&mut self, ctx: &egui::Context, session: Session, platform: String, platform_id: String) {
        let key = link_key(&platform, &platform_id);
        self.start(ctx, move |client| {
            request(&client, &session, reqwest::Method::DELETE, "links", None,
                Some(json!({"platform": platform, "platformId": platform_id})))?;
            Ok(Update::Unlinked(key))
        });
    }

    fn relink(&mut self, key: &str) {
        self.notification_settings.unlinked.retain(|entry| entry != key);
        if let Err(error) = self.notification_settings.save() {
            self.error = error.to_string();
        }
        self.linked = None;
        self.next_link_check = None;
    }

    fn sign_out(&mut self) {
        if let Some(session) = &mut self.session {
            session.token.clear();
            session.player_id = None;
            if let Err(error) = credential(Some(session)) {
                self.error = error;
                return;
            }
        }
        self.error.clear();
        self.job = None;
        self.background = None;
        self.pending_game = None;
        self.snapshot = None;
        self.last_online.clear();
        self.first_directory = None;
        self.linked = None;
        self.next_link_check = None;
        self.next_poll = None;
        self.next_heartbeat = None;
        self.account_settings = None;
        self.account_settings_session = None;
        self.account_settings_requested = false;
        self.friend_ranks.clear();
        self.avatars.clear();
        self.avatar_job = None;
        self.friend_open.clear();
        self.friend_link.clear();
        self.ranks_open.clear();
        self.friend_query.clear();
        self.friend_code_input.clear();
        self.username_input.clear();
        self.confirm_remove = None;
        self.view = View::Friends;
    }

    fn start(
        &mut self,
        ctx: &egui::Context,
        work: impl FnOnce(reqwest::blocking::Client) -> Result<Update, Failure> + Send + 'static,
    ) {
        self.error.clear();
        self.job = Some(Self::run(ctx, work));
    }

    fn start_background(
        &mut self,
        ctx: &egui::Context,
        work: impl FnOnce(reqwest::blocking::Client) -> Result<Update, Failure> + Send + 'static,
    ) {
        self.background = Some(Self::run(ctx, work));
    }

    /// The next finished request, the user's own first.
    fn finished_job(&mut self) -> Option<Result<Update, Failure>> {
        for slot in [&mut self.job, &mut self.background] {
            let Some(job) = slot else { continue };
            let result = match job.try_recv() {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Empty) => continue,
                Err(mpsc::TryRecvError::Disconnected) => Err("Network request stopped".to_owned().into()),
            };
            *slot = None;
            return Some(result);
        }
        None
    }

    fn run(
        ctx: &egui::Context,
        work: impl FnOnce(reqwest::blocking::Client) -> Result<Update, Failure> + Send + 'static,
    ) -> mpsc::Receiver<Result<Update, Failure>> {
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = reqwest::blocking::Client::builder()
                .timeout(Duration::from_secs(12))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .map_err(|_| "Could not initialize Hebnix Network".to_owned().into())
                .and_then(work);
            let _ = tx.send(result);
            ctx.request_repaint();
        });
        rx
    }

    pub(super) fn tick(
        &mut self,
        ctx: &egui::Context,
        toasts: &mut crate::toast::ToastCenter,
        rocket_league_running: bool,
    ) {
        if self.rocket_league_running != rocket_league_running {
            self.rocket_league_running = rocket_league_running;
            self.next_heartbeat = None;
            if rocket_league_running {
                self.next_poll = self.rate_limited_until;
            }
        }
        if !self.loaded {
            self.loaded = true;
            match credential(None) {
                Ok(Some(session)) => self.session = Some(session),
                Ok(None) => {
                    let session = Session {
                        device: secret(),
                        token: String::new(),
                        player_id: None,
                    };
                    if let Err(error) = credential(Some(&session)) {
                        self.error = error;
                    }
                    self.session = Some(session);
                }
                Err(error) => self.error = error,
            }
        }
        let now = Instant::now();
        let mut presence = if !rocket_league_running {
            self.clear_match_presence();
            json!({"state": "offline"})
        } else {
            self.match_presence
                .clone()
                .unwrap_or_else(|| json!({"state": "main_menu"}))
        };
        if rocket_league_running {
            if self
                .next_presence_account_check
                .is_none_or(|next| next <= now)
            {
                self.presence_account = local_player_link();
                self.next_presence_account_check = Some(now + Duration::from_secs(5));
            }
            if let Some(account) = &self.presence_account {
                presence["account"] = account.clone();
            }
        } else {
            self.presence_account = None;
            self.next_presence_account_check = None;
        }
        if let Ok(mut current) = self.live_presence.lock() {
            *current = presence.clone();
        }
        self.notification_settings.load();
        self.poll_match_users(ctx, toasts, now);
        self.poll_live(ctx, toasts, now);
        self.poll_avatars(ctx);
        while let Some(result) = self.finished_job() {
            match result {
                Ok(Update::SignedIn(session)) => {
                    self.session = Some(session);
                    self.background = None;
                    self.next_poll = None;
                    self.next_heartbeat = None;
                    self.linked = None;
                    self.next_link_check = None;
                }
                Ok(Update::GuestPresence) => {}
                Ok(Update::AccountSettings(settings)) => self.account_settings = Some(settings),
                Ok(Update::FriendRanks(key, ranks)) => {
                    self.friend_ranks.insert(key, ranks);
                }
                Ok(Update::FriendRequestSent) => {
                    self.requests_sent += 1;
                    self.friend_code_input.clear();
                    self.username_input.clear();
                    self.error.clear();
                    self.next_poll = None;
                    toasts.push(
                        "hebnix-network",
                        "Network",
                        "Friend request sent",
                        Default::default(),
                    );
                }
                Ok(Update::Modified) => {
                    // A refresh from before the change would bring the old list back.
                    self.background = None;
                    self.next_poll = None;
                }
                Ok(Update::FriendRemoved(peer)) => {
                    self.background = None;
                    if let Some(snapshot) = &mut self.snapshot {
                        snapshot.friends.retain(|friend| friend.player_id != peer);
                    }
                    self.next_poll = None;
                }
                Ok(Update::Linked(link)) => {
                    self.linked = Some(link);
                    self.account_settings = None;
                    self.account_settings_requested = false;
                }
                Ok(Update::LinkTaken(link, message)) => {
                    self.linked = Some(link);
                    self.error = message;
                    toasts.push("hebnix-network", "Network",
                        "This Rocket League account is linked to another Discord user", Default::default());
                }
                Ok(Update::Unlinked(key)) => {
                    if let Some(settings) = &mut self.account_settings {
                        settings.links.retain(|link| link_key(&link.platform, &link.platform_id) != key);
                    }
                    if !self.notification_settings.unlinked.contains(&key) {
                        self.notification_settings.unlinked.push(key);
                        if let Err(error) = self.notification_settings.save() {
                            self.error = error.to_string();
                        }
                    }
                    self.linked = None;
                }
                Ok(Update::Snapshot(snapshot)) if !self.live_healthy => {
                    self.apply_snapshot(snapshot, toasts, now)
                }
                Ok(Update::Snapshot(_)) => {}
                Err(error) => {
                    self.error = error.message;
                    if error.status == 429 {
                        self.rate_limited_until = Some(now + error.retry_after);
                    }
                    self.next_poll = Some(
                        now + if error.status == 429 {
                            error.retry_after
                        } else {
                            HEARTBEAT
                        },
                    );
                    if error.status == 401 {
                        if let Some(session) = &mut self.session {
                            session.token.clear();
                            if let Err(error) = credential(Some(session)) {
                                self.error = error;
                            }
                        }
                        self.snapshot = None;
                        self.last_online.clear();
                        self.first_directory = None;
                    }
                }
            }
        }
        if let Some(until) = self.rate_limited_until.filter(|until| *until > now) {
            ctx.request_repaint_after(until - now);
        }
        match &self.error_shown {
            _ if self.error.is_empty() => self.error_shown = None,
            Some((shown, since)) if *shown == self.error => {
                if now.duration_since(*since) > Duration::from_secs(20) { self.error.clear(); }
            }
            _ => self.error_shown = Some((self.error.clone(), now)),
        }
        if self.job.is_some() || self.background.is_some() {
            return;
        }
        // Only when the game is signed in to an account that isn't linked yet.
        let unlinked_account = self.presence_account.clone().filter(|account| {
            self.linked.as_ref() != Some(account) && !self.notification_settings.unlinked.contains(&link_key(
                account["platform"].as_str().unwrap_or_default(),
                account["platformId"].as_str().unwrap_or_default(),
            ))
        });
        if let Some(link) = unlinked_account.filter(|_| self.actions_enabled()
            && self.next_link_check.is_none_or(|next| next <= now))
        {
            if let Some(session) = self
                .session
                .clone()
                .filter(|session| !session.token.is_empty())
            {
                self.next_link_check = Some(now + Duration::from_secs(30));
                self.start_background(ctx, move |client| {
                    match request(
                        &client,
                        &session,
                        reqwest::Method::PUT,
                        "links",
                        None,
                        Some(link.clone()),
                    ) {
                        Ok(_) => Ok(Update::Linked(link)),
                        // Someone else owns it: say so once rather than retrying.
                        Err(failure) if failure.status == 409 => Ok(Update::LinkTaken(link, failure.message)),
                        Err(failure) => Err(failure),
                    }
                });
                return;
            }
        }
        if self.live_healthy {
            return;
        }
        let session = self
            .session
            .clone()
            .filter(|session| !session.token.is_empty());
        let Some(session) = session else {
            if !rocket_league_running {
                return;
            }
            let deadline = self
                .next_heartbeat
                .into_iter()
                .chain(self.rate_limited_until)
                .max();
            if let Some(next) = deadline.filter(|next| *next > now) {
                ctx.request_repaint_after(next - now);
                return;
            }
            self.next_heartbeat = Some(now + HEARTBEAT);
            let Some(device) = self.session.as_ref().map(|session| session.device.clone()) else {
                return;
            };
            self.start_background(ctx, move |client| {
                let reply = client
                    .put(format!("{REQUEST}/presence"))
                    .header("X-Hebnix-Device", device)
                    .json(&presence)
                    .send()
                    .map_err(|_| "Could not reach Hebnix Network".to_owned())?;
                response(reply).map_err(|mut error| {
                    error.message = format!("PUT /network/v1/presence · {}", error.message);
                    error
                })?;
                Ok(Update::GuestPresence)
            });
            return;
        };
        if let Some(next) = self.next_poll.filter(|next| *next > now) {
            ctx.request_repaint_after(next - now);
            return;
        }
        let heartbeat = rocket_league_running && self.next_heartbeat.is_none_or(|next| next <= now);
        if heartbeat {
            self.next_heartbeat = Some(now + HEARTBEAT);
        }
        self.next_poll = self.next_heartbeat.or(Some(now + HEARTBEAT));
        self.start_background(ctx, move |client| {
            refresh(client, session, heartbeat.then_some(presence))
        });
    }

    fn poll_avatars(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.avatar_job {
            match rx.try_recv() {
                Ok((id, avatar)) => {
                    self.avatar_job = None;
                    self.avatars.insert(id, avatar);
                    ctx.request_repaint();
                }
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => self.avatar_job = None,
            }
        }
        let Some(session) = self.session.clone().filter(|session| !session.token.is_empty()) else {
            return;
        };
        let Some(id) = self.snapshot.iter().flat_map(|snapshot| &snapshot.friends)
            .map(|player| &player.player_id)
            .find(|id| !self.avatars.contains_key(*id))
            .cloned()
        else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        self.avatar_job = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let avatar = fetch_avatar(&session, &id);
            let _ = tx.send((id, avatar));
            ctx.request_repaint();
        });
    }

    fn apply_snapshot(
        &mut self,
        mut snapshot: Snapshot,
        toasts: &mut crate::toast::ToastCenter,
        now: Instant,
    ) {
        if !self.rocket_league_running {
            snapshot.unavailable_updates.clear();
        }
        if self.notification_settings.remember_accounts(&snapshot.friends) {
            // Only the name shown while they are offline is lost if this fails.
            let _ = self.notification_settings.save();
        }
        self.notify_online(&snapshot.friends, toasts, now);
        self.snapshot = Some(snapshot);
    }

    fn notify_online(
        &mut self,
        friends: &[Player],
        toasts: &mut crate::toast::ToastCenter,
        now: Instant,
    ) {
        let first = *self.first_directory.get_or_insert(now);
        for player in friends
            .iter()
            .filter(|p| p.status == "accepted" && p.online())
        {
            let last = self
                .last_online
                .insert(player.player_id.clone(), now)
                .unwrap_or(first);
            if now.duration_since(last) > Duration::from_secs(600)
                && !self.notification_settings.hide
            {
                toasts.push(
                    "hebnix-network",
                    "Network",
                    &format!("{} is Online", self.notification_settings.shown_name(player)),
                    Default::default(),
                );
            }
        }
        self.last_online
            .retain(|_, last| now.duration_since(*last) < Duration::from_secs(86400));
    }

    fn actions_enabled(&self) -> bool {
        self.job.is_none()
            && self
                .rate_limited_until
                .is_none_or(|until| until <= Instant::now())
    }

    pub(super) fn render_button(&mut self, ui: &mut egui::Ui) {
        let button = ui
            .add(
                egui::Button::image(
                    egui::Image::new(egui::include_image!("../../assets/network-globe.svg"))
                        .fit_to_exact_size(egui::vec2(16.0, 16.0))
                        .tint(ui.visuals().text_color()),
                )
                .selected(self.open)
                .min_size(egui::vec2(28.0, 24.0)),
            )
            .on_hover_text("Network");
        let mut open = self.open ^ button.clicked();
        let width = (ui.ctx().content_rect().width() - 32.0).clamp(180.0, 400.0);
        let child_popup_open = egui::Popup::is_any_open(ui.ctx());
        // The delete dialog sits on top: its clicks and Escape are not for this popup.
        let dialog_open = self.open && self.confirm_remove.is_some();
        let popup = egui::Popup::from_response(&button)
            .open_bool(&mut open)
            .align(egui::RectAlign::BOTTOM_END)
            .align_alternatives(&[])
            .gap(4.0)
            .width(width)
            .layout(egui::Layout::top_down(egui::Align::Min))
            .close_behavior(egui::PopupCloseBehavior::IgnoreClicks)
            .show(|ui| {
                ui.set_width(width);
                ui.horizontal(|ui| {
                    ui.heading("Network");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("×").clicked() {
                            ui.close();
                        }
                    });
                });
                ui.separator();
                let size = egui::vec2(width, crate::ui::toasts::toolbar_popup_body_height(ui) + 100.0);
                ui.allocate_ui_with_layout(size, *ui.layout(), |ui| {
                    ui.set_height(size.y);
                    self.render(ui);
                });
            });
        if self.open
            && !button.clicked()
            && !child_popup_open
            && !egui::Popup::is_any_open(ui.ctx())
            && popup.is_some_and(|popup| popup.response.clicked_elsewhere())
        {
            open = false;
        }
        self.open = open || dialog_open;
    }

    fn account_settings_request(
        &mut self,
        ctx: &egui::Context,
        session: Session,
        visibility: Option<String>,
    ) {
        self.start(ctx, move |client| {
            let method = if visibility.is_some() {
                reqwest::Method::PUT
            } else {
                reqwest::Method::GET
            };
            let body = visibility.map(|value| json!({"presenceVisibility": value}));
            let settings = request(&client, &session, method, "settings", None, body)?;
            let mut settings: AccountSettings = serde_json::from_value(settings)
                .map_err(|_| "Invalid Network settings".to_owned())?;
            let me = request(&client, &session, reqwest::Method::GET, "me", None, None)?;
            settings.links = serde_json::from_value(me["links"].clone()).unwrap_or_default();
            Ok(Update::AccountSettings(settings))
        });
    }

    pub(super) fn render(&mut self, ui: &mut egui::Ui) {
        let signed_in = self
            .session
            .clone()
            .filter(|session| !session.token.is_empty());
        let account_session = signed_in.as_ref().map(|session| &session.token);
        if self.account_settings_session.as_ref() != account_session {
            self.account_settings_session = account_session.cloned();
            self.account_settings = None;
            self.account_settings_requested = false;
            self.friend_code_input.clear();
            self.username_input.clear();
        }
        if signed_in.is_none() && self.view == View::AddFriend {
            self.view = View::Friends;
        }

        let incoming = self
            .snapshot
            .iter()
            .flat_map(|snapshot| &snapshot.friends)
            .filter(|player| player.status == "pending" && player.direction == "incoming")
            .count();
        let mut tabs = vec![
            (View::Friends, "Friends".to_owned()),
            (
                View::Pending,
                if incoming > 0 {
                    format!("Requests ({incoming})")
                } else {
                    "Requests".to_owned()
                },
            ),
        ];
        if signed_in.is_some() {
            tabs.push((View::AddFriend, "Add".to_owned()));
        }
        tabs.push((View::Settings, "Settings".to_owned()));
        ui.horizontal(|ui| {
            let gap = ui.spacing().item_spacing.x;
            let width = (ui.available_width() - gap * (tabs.len() as f32 - 1.0)) / tabs.len() as f32;
            for (view, label) in tabs {
                let selected = self.view == view;
                if ui
                    .add_sized([width.floor(), 26.0], egui::Button::selectable(selected, label))
                    .clicked()
                {
                    self.view = view;
                }
            }
        });
        ui.add_space(2.0);
        ui.separator();
        // The tabs stay put and only what's below them scrolls.
        egui::ScrollArea::vertical()
            .id_salt(("network_popup_body", self.view as u8))
            .auto_shrink([false, false])
            .show(ui, |ui| self.render_view(ui, signed_in));
    }

    fn render_view(&mut self, ui: &mut egui::Ui, signed_in: Option<Session>) {
        if !self.error.is_empty() {
            ui.colored_label(WARNING, &self.error);
        }
        let can_act = self.actions_enabled();
        if self.view == View::AddFriend || self.view == View::Settings {
            if let Some(session) = signed_in.as_ref() {
                if self.account_settings.is_none()
                    && can_act
                    && (!self.account_settings_requested
                        || ui.button("Retry loading Network settings").clicked())
                {
                    self.account_settings_requested = true;
                    self.account_settings_request(ui.ctx(), session.clone(), None);
                }
            }
        }
        if self.view == View::AddFriend {
            let Some(session) = signed_in else {
                return;
            };
            section_label(ui, "Add a friend");
            ui.horizontal(|ui| {
                let gap = ui.spacing().item_spacing.x;
                let width = ((ui.available_width() - gap) / 2.0).floor();
                for (by_username, label) in [(true, "Discord username"), (false, "Friend code")] {
                    if ui.add_sized([width, 26.0], egui::Button::selectable(self.add_by_code != by_username, label)).clicked() {
                        self.add_by_code = !by_username;
                    }
                }
            });
            ui.add_space(4.0);
            let mut send = None;
            ui.horizontal(|ui| {
                let button_width = 72.0;
                let edit_width = (ui.available_width() - button_width - ui.spacing().item_spacing.x).max(60.0);
                let edit = if !self.add_by_code {
                    egui::TextEdit::singleline(&mut self.username_input).char_limit(33).hint_text("username")
                } else {
                    egui::TextEdit::singleline(&mut self.friend_code_input)
                        .char_limit(8)
                        .hint_text("FRIEND CODE")
                        .font(egui::TextStyle::Monospace)
                };
                let edit = ui.add_sized([edit_width, 26.0], edit);
                if edit.changed() && self.add_by_code {
                    self.friend_code_input.retain(|ch| ch.is_ascii_alphanumeric());
                    self.friend_code_input.make_ascii_uppercase();
                }
                let named = if !self.add_by_code {
                    discord_username(&self.username_input).map(|name| ("username", name))
                } else {
                    (self.friend_code_input.len() == 8).then(|| ("friendCode", self.friend_code_input.clone()))
                };
                let ready = named.is_some() && can_act;
                let submitted = edit.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
                let clicked = ui
                    .add_enabled_ui(ready, |ui| {
                        ui.add_sized(
                            [button_width, 26.0],
                            accent_button(ui, "Send"),
                        )
                        .clicked()
                    })
                    .inner;
                send = named.filter(|_| ready && (clicked || submitted));
            });
            if let Some((field, value)) = send {
                self.send_request(ui.ctx(), session, field, value);
            }
            if !self.add_by_code {
                ui.weak("Their @username, not their display name. They need to have signed in to Hebnix Network.");
                return;
            }
            section_label(ui, "Your friend code");
            if let Some(settings) = &self.account_settings {
                let code = settings.friend_code.clone();
                egui::Frame::group(ui.style())
                    .corner_radius(egui::CornerRadius::same(10))
                    .inner_margin(egui::Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(&code).monospace().size(18.0).strong());
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.button("Copy").clicked() {
                                    ui.ctx().copy_text(code.clone());
                                }
                            });
                        });
                    });
                ui.weak("Friends enter this code to send you a request.");
            } else {
                ui.weak("Loading friend code…");
            }
            return;
        }
        if self.view == View::Settings {
            section_label(ui, "Presence");
            if let (Some(session), Some(settings)) =
                (signed_in.as_ref(), self.account_settings.as_ref())
            {
                let current = if settings.presence_visibility == "offline" {
                    "offline"
                } else {
                    "friends"
                };
                let mut selected = current;
                ui.add_enabled_ui(can_act, |ui| {
                    ui.horizontal(|ui| {
                        let gap = ui.spacing().item_spacing.x;
                        let width = ((ui.available_width() - gap) / 2.0).floor();
                        for (value, label) in
                            [("friends", "Online for friends"), ("offline", "Appear offline")]
                        {
                            if ui
                                .add_sized([width, 26.0], egui::Button::selectable(current == value, label))
                                .clicked()
                            {
                                selected = value;
                            }
                        }
                    });
                });
                if selected != settings.presence_visibility
                    && settings.presence_visibility != "online"
                {
                    let value = selected.to_owned();
                    self.account_settings_request(ui.ctx(), session.clone(), Some(value));
                }
            } else if signed_in.is_some() {
                ui.weak("Loading Network settings…");
            } else {
                ui.weak("Sign in to control who sees you online.");
            }
            section_label(ui, "Notifications");
            let changed = ui
                .checkbox(
                    &mut self.notification_settings.hide_match_users,
                    "Don’t notify about Hebnix users in game",
                )
                .changed();
            let hidden = ui
                .checkbox(
                    &mut self.notification_settings.hide,
                    "Hide all presence notifications",
                )
                .changed();
            let titles = ui
                .checkbox(
                    &mut self.notification_settings.hide_titles,
                    "Don’t share spawned titles with Hebnix users in game",
                )
                .changed();
            if changed || hidden || titles {
                if let Err(error) = self.notification_settings.save() {
                    self.error = error.to_string();
                }
            }
            if let Some(session) = signed_in.clone() {
                // Hidden for now: the live server does not take "everyone" yet.
                // if let Some(current) = self.account_settings.as_ref()
                //     .map(|settings| settings.presence_visibility.clone())
                //     .filter(|value| value != "offline")
                // {
                //     let mut everyone = current == "everyone";
                //     if ui.add_enabled(can_act, egui::Checkbox::new(&mut everyone, "Show me to everyone online")).changed() {
                //         let value = if everyone { "everyone" } else { "friends" };
                //         self.account_settings_request(ui.ctx(), session.clone(), Some(value.to_owned()));
                //     }
                // }
                if let Some(count) = self.online_count {
                    section_label(ui, "Online now");
                    ui.label(format!("{count} online"));
                    for name in self.listed_players() {
                        ui.label(name);
                    }
                }
                let links = self.account_settings.as_ref()
                    .map(|settings| settings.links.clone()).unwrap_or_default();
                if !links.is_empty() || !self.notification_settings.unlinked.is_empty() {
                    section_label(ui, "Linked accounts");
                }
                for link in links {
                    let label = format!("Unlink {} ({})", link.display_name, link.platform);
                    if ui.add_enabled(can_act, egui::Button::new(label)).clicked() {
                        self.unlink(ui.ctx(), session.clone(), link.platform, link.platform_id);
                    }
                }
                for key in self.notification_settings.unlinked.clone() {
                    if ui.button(format!("Link {key}")).clicked() {
                        self.relink(&key);
                    }
                }
                section_label(ui, "Account");
                if ui
                    .add_sized(
                        [ui.available_width(), 26.0],
                        egui::Button::new(egui::RichText::new("Log out of Discord").color(DANGER)),
                    )
                    .clicked()
                {
                    self.sign_out();
                }
            }
            return;
        }
        let Some(session) = signed_in else {
            ui.vertical_centered(|ui| {
                ui.add_space(24.0);
                ui.heading("Connect with friends");
                ui.add(egui::Label::new(
                    egui::RichText::new("Sign in with Discord to see who’s online, compare ranks and send invites.")
                        .weak(),
                ));
                ui.add_space(8.0);
                ui.add_enabled_ui(can_act, |ui| {
                    if ui.button("Sign in with Discord").clicked() {
                        let session = self.session.clone().unwrap_or_else(|| Session {
                            device: secret(),
                            token: String::new(),
                            player_id: None,
                        });
                        self.start(ui.ctx(), move |client| {
                            credential(Some(&session))?;
                            sign_in(client, session)
                        });
                    }
                });
                if self.busy() {
                    ui.label("Waiting for Discord sign-in…");
                }
            });
            return;
        };
        let Some(snapshot) = self.snapshot.as_ref() else {
            if self.busy() {
                empty_state(ui, "Loading Network…", "Fetching your friends.");
            }
            return;
        };
        if self.rocket_league_running {
            for warning in &snapshot.unavailable_updates {
                ui.colored_label(WARNING, warning);
            }
        }
        let accepted = snapshot.friends.iter().filter(|p| p.status == "accepted").count();
        let names = &self.notification_settings;
        let mut name_mode = names.discord_names;
        if self.view == View::Friends && accepted > 0 {
            if accepted > 6 {
                ui.add(
                    egui::TextEdit::singleline(&mut self.friend_query)
                        .hint_text("Search friends or linked accounts")
                        .desired_width(f32::INFINITY),
                );
            }
            ui.horizontal(|ui| {
                ui.weak("Show names from");
                ui.selectable_value(&mut name_mode, false, "Account")
                    .on_hover_text("The account they are online with, or were last online with");
                ui.selectable_value(&mut name_mode, true, "Discord").on_hover_text("Their Discord display name");
            });
            if names.discord_names && snapshot.friends.iter().any(|p| p.status == "accepted" && p.discord_name.is_none()) {
                ui.weak("Some friends show their account name until they next sign in with Discord.");
            }
            ui.add_space(2.0);
        }
        let mut operation: Option<(String, &str)> = None;
        let mut rank_lookup = None;
        let mut game_action = None;
        let game_blocked = self.game_blocked;
        let enabled = can_act;
        ui.scope(|ui| {
            ui.add_enabled_ui(enabled, |ui| match self.view {
                View::Friends => {
                    let mut friends: Vec<&Player> =
                        snapshot.friends.iter().filter(|p| p.status == "accepted").collect();
                    friends.sort_by_key(|player| names.shown_name(player).to_lowercase());
                    if friends.is_empty() {
                        empty_state(ui, "No friends yet", "Share your friend code or add someone from the Add tab.");
                        return;
                    }
                    let query = self.friend_query.trim().to_lowercase();
                    if !query.is_empty() {
                        friends.retain(|player| {
                            names.account_name(player).to_lowercase().contains(&query)
                                || player.discord_name.as_ref().is_some_and(|name| name.to_lowercase().contains(&query))
                                || player.links.iter().any(|link| link.display_name.to_lowercase().contains(&query))
                        });
                        if friends.is_empty() {
                            empty_state(ui, "No matches", "Nobody matches that search.");
                            return;
                        }
                    }
                    for (title, online) in [("Online", true), ("Offline", false)] {
                        let group: Vec<&Player> =
                            friends.iter().copied().filter(|p| p.online() == online).collect();
                        if group.is_empty() {
                            continue;
                        }
                        section_label(ui, &format!("{title} · {}", group.len()));
                        for player in group {
                            let id = &player.player_id;
                            let open = self.friend_open.contains(id);
                            let mut toggle = false;
                            card_frame(ui).show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                if player_header(ui, &self.avatars, player, names.shown_name(player), Some(open)).clicked() {
                                    toggle = true;
                                }
                                if !open {
                                    return;
                                }
                                ui.separator();
                                if player.links.is_empty() {
                                    ui.weak("No game accounts linked yet.");
                                }
                                let picked = open_link(&self.friend_link, player).map(FriendLink::key);
                                let last = names.last_account(player).map(FriendLink::key);
                                for (index, link) in player.links.iter().enumerate() {
                                    let key = link.key();
                                    let selected = picked.as_ref() == Some(&key);
                                    let note = if player.online() && index == 0 {
                                        Some(("Online now", ONLINE))
                                    } else if !player.online() && last.as_ref() == Some(&key) {
                                        Some(("Last online", ui.visuals().weak_text_color()))
                                    } else {
                                        None
                                    };
                                    if account_row(ui, link, note, selected).clicked() {
                                        // Empty matches no account, so a single one can be closed too.
                                        self.friend_link.insert(id.clone(), if selected { String::new() } else { key.clone() });
                                    }
                                    if !selected {
                                        continue;
                                    }
                                    ui.indent(("network_account", &key), |ui| {
                                        for (action, label) in [
                                            (GameAction::Invite, "Invite to party"),
                                            (GameAction::Join, "Request to join party"),
                                            (GameAction::AddFriend, "Add as friend in Rocket League"),
                                        ] {
                                            let row = ui.add_enabled_ui(game_blocked.is_none(), |ui| option_row(ui, label.into())).inner;
                                            if row.on_disabled_hover_text(game_blocked.unwrap_or_default()).clicked() {
                                                game_action = Some((id.clone(), key.clone(), action));
                                            }
                                        }
                                        let shown = self.ranks_open.contains(&key);
                                        if option_row(ui, if shown { "Hide ranks" } else { "View ranks" }.into()).clicked() {
                                            if shown { self.ranks_open.remove(&key); } else { self.ranks_open.insert(key.clone()); }
                                        }
                                        if !shown {
                                            return;
                                        }
                                        match self.friend_ranks.get(&format!("{}:{}", link.platform, link.platform_id)) {
                                            Some(stats) => {
                                                if let Some(error) = &stats.error {
                                                    ui.colored_label(WARNING, error);
                                                } else if stats.ranks.is_empty() {
                                                    ui.weak("No ranked playlists");
                                                } else {
                                                    let mut entries: Vec<_> = stats.ranks.values().collect();
                                                    entries.sort_by_key(|rank| rank.playlist_id);
                                                    let tiles: Vec<(String, String)> = entries
                                                        .into_iter()
                                                        .map(|rank| {
                                                            (
                                                                rank.playlist_name.clone(),
                                                                format!("{} {}", rank.tier_name, rank.division_name),
                                                            )
                                                        })
                                                        .collect();
                                                    rank_grid(ui, &key, &tiles);
                                                }
                                            }
                                            None => {
                                                ui.horizontal(|ui| {
                                                    ui.spinner();
                                                    ui.weak("Loading ranks…");
                                                });
                                                if enabled && rank_lookup.is_none() {
                                                    rank_lookup = Some(link.clone());
                                                }
                                            }
                                        }
                                    });
                                }
                                ui.separator();
                                if option_row(ui, egui::RichText::new("Delete friend…").color(DANGER)).clicked() {
                                    self.confirm_remove = Some(id.clone());
                                }
                            });
                            if toggle {
                                if open {
                                    self.friend_open.remove(id);
                                } else {
                                    self.friend_open.insert(id.clone());
                                }
                            }
                        }
                    }
                }
                View::Pending => {
                    let incoming: Vec<&Player> = snapshot
                        .friends
                        .iter()
                        .filter(|p| p.status == "pending" && p.direction == "incoming")
                        .collect();
                    let sent: Vec<&Player> = snapshot
                        .friends
                        .iter()
                        .filter(|p| p.status == "pending" && p.direction != "incoming")
                        .collect();
                    let blocked: Vec<&Player> =
                        snapshot.friends.iter().filter(|p| p.status == "blocked").collect();
                    if incoming.is_empty() && sent.is_empty() && blocked.is_empty() {
                        empty_state(ui, "All caught up", "No requests, sent invites or blocked players.");
                        return;
                    }
                    for (title, list) in [("Incoming", incoming), ("Sent", sent), ("Blocked", blocked)] {
                        if list.is_empty() {
                            continue;
                        }
                        section_label(ui, &format!("{title} · {}", list.len()));
                        for player in list {
                            let id = &player.player_id;
                            card_frame(ui).show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                player_header(ui, &self.avatars, player, &player.username, None);
                                ui.add_space(2.0);
                                ui.horizontal(|ui| {
                                    if player.status == "blocked" {
                                        if ui.button("Unblock").clicked() {
                                            operation = Some((id.clone(), "unblock"));
                                        }
                                        return;
                                    }
                                    if player.direction == "incoming" {
                                        if ui
                                            .add(accent_button(ui, "Accept"))
                                            .clicked()
                                        {
                                            operation = Some((id.clone(), "accept"));
                                        }
                                        if ui.button("Deny").clicked() {
                                            operation = Some((id.clone(), "deny"));
                                        }
                                    } else if ui.button("Cancel request").clicked() {
                                        operation = Some((id.clone(), "cancel"));
                                    }
                                    if ui.add(danger_button("Block")).clicked() {
                                        operation = Some((id.clone(), "block"));
                                    }
                                });
                            });
                        }
                    }
                }
                View::Settings | View::AddFriend => {}
            });
        });
        if let Some(id) = self.confirm_remove.clone() {
            match snapshot.friends.iter().find(|player| player.player_id == id && player.status == "accepted") {
                Some(player) => {
                    let mut close = false;
                    let dialog = egui::Modal::new(egui::Id::new("network_delete_friend")).show(ui.ctx(), |ui| {
                        ui.set_width(300.0);
                        ui.heading(format!("Delete {}?", names.shown_name(player)));
                        ui.add_space(4.0);
                        ui.label("You will no longer see each other in Hebnix Network. Blocking also stops them from sending you requests.");
                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            close |= ui.button("Cancel").clicked();
                            ui.add_enabled_ui(enabled, |ui| {
                                for (label, choice) in [("Delete", "remove"), ("Delete & Block", "remove_block")] {
                                    if ui.add(danger_button(label)).clicked() {
                                        operation = Some((id.clone(), choice));
                                        close = true;
                                    }
                                }
                            });
                        });
                    });
                    if close || dialog.should_close() {
                        self.confirm_remove = None;
                    }
                }
                None => self.confirm_remove = None,
            }
        }
        if name_mode != self.notification_settings.discord_names {
            self.set_name_mode(name_mode);
        }
        if let Some((id, key, action)) = game_action {
            self.game_action(&id, &key, action);
        } else if let Some((peer, operation)) = operation {
            self.friend_operation(ui.ctx(), session, peer, operation.to_owned());
        } else if let Some(link) = rank_lookup {
            self.fetch_ranks(ui.ctx(), link);
        }
    }
}

const WARNING: egui::Color32 = egui::Color32::from_rgb(255, 196, 112);
const DANGER: egui::Color32 = egui::Color32::from_rgb(255, 125, 125);
const ONLINE: egui::Color32 = egui::Color32::from_rgb(95, 211, 141);

/// The main action, in the theme's own selection colours.
fn accent_button(ui: &egui::Ui, text: &str) -> egui::Button<'static> {
    let selection = ui.visuals().selection;
    egui::Button::new(egui::RichText::new(text).strong().color(selection.stroke.color)).fill(selection.bg_fill)
}

/// The app's and the server's platform names, as people write them.
fn platform_name(platform: &str) -> &str {
    match platform.to_ascii_lowercase().as_str() {
        "steam" => "Steam",
        "epic" | "epicgames" => "Epic",
        "psn" | "ps4" | "ps5" => "PlayStation",
        "xbox" | "xbl" | "xboxone" => "Xbox",
        "switch" => "Switch",
        _ => platform,
    }
}

/// One of a friend's accounts: opens its options.
fn account_row(ui: &mut egui::Ui, link: &FriendLink, note: Option<(&str, egui::Color32)>, selected: bool) -> egui::Response {
    let mut label = egui::text::LayoutJob::default();
    let style = ui.style();
    let mut add = |text: String, font: egui::TextStyle, colour: egui::Color32| {
        label.append(&text, 0.0, egui::TextFormat { font_id: font.resolve(style), color: colour, ..Default::default() });
    };
    add(link.label().to_owned(), egui::TextStyle::Button, style.visuals.text_color());
    if !link.display_name.is_empty() {
        add(format!("  {}", platform_name(&link.platform)), egui::TextStyle::Small, style.visuals.weak_text_color());
    }
    if let Some((text, colour)) = note {
        add(format!("  • {text}"), egui::TextStyle::Small, colour);
    }
    let arrow = if selected { "⏷" } else { "⏵" };
    ui.add(egui::Button::selectable(selected, label).right_text(arrow).truncate().min_size(egui::vec2(ui.available_width(), 28.0)))
}

/// A full width menu entry.
fn option_row(ui: &mut egui::Ui, label: egui::RichText) -> egui::Response {
    ui.add(egui::Button::selectable(false, label).right_text("").min_size(egui::vec2(ui.available_width(), 24.0)))
}

fn danger_button(text: &str) -> egui::Button<'_> {
    egui::Button::new(egui::RichText::new(text).color(DANGER))
}

fn section_label(ui: &mut egui::Ui, text: &str) {
    ui.add_space(6.0);
    ui.label(egui::RichText::new(text.to_uppercase()).small().weak());
    ui.add_space(2.0);
}

fn empty_state(ui: &mut egui::Ui, title: &str, text: &str) {
    ui.vertical_centered(|ui| {
        ui.add_space(24.0);
        ui.label(egui::RichText::new(title).strong());
        ui.add(egui::Label::new(egui::RichText::new(text).weak()).wrap());
        ui.add_space(24.0);
    });
}

fn card_frame(ui: &egui::Ui) -> egui::Frame {
    egui::Frame::group(ui.style())
        .corner_radius(egui::CornerRadius::same(10))
        .inner_margin(egui::Margin::symmetric(8, 6))
        .outer_margin(egui::Margin::symmetric(0, 2))
}

fn rank_grid(ui: &mut egui::Ui, salt: &str, entries: &[(String, String)]) {
    let gap = 6.0;
    let width = ((ui.available_width() - gap) / 2.0).floor().max(60.0);
    egui::Grid::new(("network_ranks", salt))
        .num_columns(2)
        .spacing([gap, gap])
        .show(ui, |ui| {
            for (index, (mode, rank)) in entries.iter().enumerate() {
                egui::Frame::new()
                    .fill(ui.visuals().extreme_bg_color)
                    .corner_radius(egui::CornerRadius::same(8))
                    .inner_margin(egui::Margin::symmetric(8, 5))
                    .show(ui, |ui| {
                        ui.set_width(width - 16.0);
                        ui.add(egui::Label::new(egui::RichText::new(mode).small().weak()).truncate());
                        ui.add(egui::Label::new(egui::RichText::new(rank).strong()).truncate());
                    });
                if index % 2 == 1 {
                    ui.end_row();
                }
            }
        });
}

fn avatar_ui(ui: &mut egui::Ui, avatars: &HashMap<String, Option<Avatar>>, player: &Player, name: &str, size: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let avatar = avatars.get(&player.player_id).and_then(|avatar| avatar.as_ref());
    let hue = name
        .chars()
        .fold(0u32, |hash, ch| hash.wrapping_mul(31).wrapping_add(ch as u32))
        % 360;
    let tint = egui::Color32::from(egui::ecolor::Hsva::new(hue as f32 / 360.0, 0.38, 0.5, 1.0));
    let painter = ui.painter();
    painter.circle_filled(rect.center(), size / 2.0, tint);
    if let Some(avatar) = avatar {
        egui::Image::from_bytes(
            format!("bytes://hebnix-avatar-{}", player.player_id),
            avatar.bytes.clone(),
        )
        .fit_to_exact_size(rect.size())
        .corner_radius(size / 2.0)
        .paint_at(ui, rect);
    } else {
        let letter = name.trim().chars().next().unwrap_or('?').to_uppercase().to_string();
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            letter,
            egui::FontId::proportional(size * 0.45),
            egui::Color32::WHITE,
        );
    }
    if player.status == "accepted" {
        let colour = if player.online() { ONLINE } else { egui::Color32::from_gray(110) };
        painter.circle(
            rect.right_bottom() - egui::vec2(4.0, 4.0),
            5.5,
            colour,
            egui::Stroke::new(2.0, ui.visuals().window_fill()),
        );
    }
}

fn player_header(
    ui: &mut egui::Ui,
    avatars: &HashMap<String, Option<Avatar>>,
    player: &Player,
    name: &str,
    open: Option<bool>,
) -> egui::Response {
    let width = ui.available_width();
    let row = ui.horizontal(|ui| {
        avatar_ui(ui, avatars, player, name, 36.0);
        ui.vertical(|ui| {
            ui.set_width((width - 36.0 - 22.0 - ui.spacing().item_spacing.x * 2.0).max(40.0));
            ui.add(egui::Label::new(egui::RichText::new(name).strong()).truncate());
            let (text, colour) = match player.status.as_str() {
                "accepted" => (
                    player.presence_label(),
                    if player.online() { ONLINE } else { ui.visuals().weak_text_color() },
                ),
                "blocked" => ("Blocked", ui.visuals().weak_text_color()),
                _ if player.direction == "incoming" => ("Wants to be friends", ui.visuals().weak_text_color()),
                _ => ("Request sent", ui.visuals().weak_text_color()),
            };
            ui.add(egui::Label::new(egui::RichText::new(text).small().color(colour)).truncate());
        });
        if let Some(open) = open {
            let (_, icon) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
            egui::collapsing_header::paint_default_icon(ui, if open { 1.0 } else { 0.0 }, &icon);
        }
    });
    if open.is_some() {
        ui.interact(
            row.response.rect,
            ui.id().with(("network_header", &player.player_id)),
            egui::Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        row.response
    }
}

pub(crate) use crate::web_actions::{NetworkGameAction as GameAction, NetworkWebAction as WebAction};
#[derive(Deserialize)]
struct LiveFrame {
    #[serde(rename = "type")]
    kind: String,
    friends: Option<Vec<Player>>,
    /// v2 deltas.
    #[serde(rename = "playerId")]
    player_id: Option<String>,
    presence: Option<Presence>,
    /// With `presence`, when the account a friend is online with changed.
    username: Option<String>,
    links: Option<Vec<FriendLink>>,
    players: Option<Vec<MatchedAccount>>,
    me: Option<Value>,
    online: Option<u64>,
    community: Option<Vec<CommunityMember>>,
    joined: Option<Vec<CommunityMember>>,
    left: Option<Vec<String>>,
    /// Optional parts of the protocol the server offers, named in `ready`.
    #[serde(default)]
    features: Vec<String>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CommunityMember {
    player_id: String,
    username: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MatchedAccount {
    platform: String,
    platform_id: String,
    #[serde(default)]
    title: Value,
}

enum LiveEvent {
    Frame(LiveFrame),
    End {
        planned: bool,
        session_rejected: bool,
        /// The server has no v2 endpoint; use the old protocol.
        unsupported: bool,
    },
}

fn live_connection(
    session: Session,
    v2: bool,
    presence: Arc<Mutex<Value>>,
    match_roster: Arc<Mutex<Value>>,
    match_title: Arc<Mutex<Value>>,
    tx: &mpsc::Sender<LiveEvent>,
    cancel: mpsc::Receiver<()>,
    ctx: &egui::Context,
) -> Result<bool, tungstenite::Error> {
    use std::net::{TcpStream, ToSocketAddrs};
    use tungstenite::{Message, client::IntoClientRequest, http::HeaderValue};
    let url = if v2 {
        "wss://req.hebnix.com/network/v1/live/v2"
    } else {
        "wss://req.hebnix.com/network/v1/live"
    };
    let mut request = url.into_client_request()?;
    let headers = request.headers_mut();
    let header = |value: &str| {
        HeaderValue::from_str(value).map_err(|_| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "Invalid Network credential",
            )
        })
    };
    headers.insert("X-Hebnix-Device", header(&session.device)?);
    if !session.token.is_empty() {
        headers.insert(
            "Authorization",
            header(&format!("Bearer {}", session.token))?,
        );
        let token = hebnix_sdk::req_auth::app_token().map_err(std::io::Error::other)?;
        headers.insert("X-App-Token", header(&token)?);
    }
    let address = ("req.hebnix.com", 443)
        .to_socket_addrs()?
        .next()
        .ok_or_else(|| std::io::Error::other("Network host unavailable"))?;
    let stream = TcpStream::connect_timeout(&address, Duration::from_secs(5))?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    let (mut socket, _) =
        tungstenite::client_tls(request, stream).map_err(|error| match error {
            tungstenite::HandshakeError::Failure(error) => error,
            tungstenite::HandshakeError::Interrupted(_) => {
                std::io::Error::other("Network handshake interrupted").into()
            }
        })?;
    match socket.get_mut() {
        tungstenite::stream::MaybeTlsStream::NativeTls(stream) => stream.get_ref(),
        tungstenite::stream::MaybeTlsStream::Plain(stream) => stream,
        _ => return Ok(false),
    }
    .set_read_timeout(Some(Duration::from_millis(250)))?;
    let started = Instant::now();
    let mut sent = Value::Null;
    let mut last_ping = started;
    let mut snapshot = false;
    let mut sent_match = (Value::Null, Value::Null);
    // Only a server that knows titles is sent one.
    let mut titles = false;
    let mut heard = started;
    // v1 closes every minute; a v2 socket stays open while the server answers.
    while (if v2 { heard.elapsed() < Duration::from_secs(75) } else { started.elapsed() < HEARTBEAT })
        && matches!(cancel.try_recv(), Err(mpsc::TryRecvError::Empty))
    {
        let current = presence
            .lock()
            .map_err(|_| std::io::Error::other("Network presence unavailable"))?
            .clone();
        let mut status = current.clone();
        if v2 {
            // The match clock ticks every second and is not worth a message.
            if let Some(fields) = status.as_object_mut() {
                fields.remove("timeSeconds");
                fields.remove("account");
            }
        }
        let changed = if v2 { json!([status, current["account"]]) } else { status.clone() };
        // v2 waits for `ready`, so the first status is not sent into the handshake.
        if changed != sent && (!v2 || snapshot) {
            let mut message = json!({"type": "presence", "presence": status});
            if v2 && !current["account"].is_null() {
                // Signed in, it says which linked account friends see first.
                message[if session.token.is_empty() { "identity" } else { "account" }] = current["account"].clone();
            }
            socket.send(Message::Text(message.to_string()))?;
            sent = changed;
        }
        if v2 && snapshot {
            let roster = match_roster
                .lock()
                .map_err(|_| std::io::Error::other("Network match unavailable"))?
                .clone();
            let in_match = titles && roster.as_array().is_some_and(|players| !players.is_empty());
            let title = if in_match {
                match_title.lock().map_err(|_| std::io::Error::other("Network title unavailable"))?.clone()
            } else {
                Value::Null
            };
            let current = (roster, title);
            if current != sent_match && !current.0.is_null() {
                let mut message = json!({"type": "match", "players": current.0});
                if in_match {
                    message["title"] = current.1.clone();
                }
                socket.send(Message::Text(message.to_string()))?;
                sent_match = current;
            }
        }
        if last_ping.elapsed() >= Duration::from_secs(20) {
            socket.send(Message::Ping(Vec::new()))?;
            last_ping = Instant::now();
        }
        match socket.read() {
            Ok(Message::Text(text)) => {
                heard = Instant::now();
                if let Ok(frame) = serde_json::from_str::<LiveFrame>(&text) {
                    if frame.kind == "snapshot" || frame.kind == "ready" || (snapshot
                        && matches!(frame.kind.as_str(), "update" | "friends" | "presence" | "match" | "me" | "community"))
                    {
                        snapshot = true;
                        titles |= frame.features.iter().any(|feature| feature == "titles");
                        if tx.send(LiveEvent::Frame(frame)).is_err() {
                            return Ok(false);
                        }
                        ctx.request_repaint();
                    }
                }
            }
            Ok(Message::Ping(_)) => {
                heard = Instant::now();
                socket.flush()?;
            }
            Ok(Message::Pong(_)) => heard = Instant::now(),
            Ok(Message::Close(_)) => {
                let _ = socket.flush();
                return Ok(!v2 && snapshot && started.elapsed() >= Duration::from_secs(58));
            }
            Err(tungstenite::Error::Io(error))
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                if !snapshot && started.elapsed() >= Duration::from_secs(5) {
                    return Ok(false);
                }
            }
            Err(error) => return Err(error),
            _ => {}
        }
    }
    let _ = socket.close(None);
    Ok(snapshot)
}

impl Network {
    fn poll_live(
        &mut self,
        ctx: &egui::Context,
        toasts: &mut crate::toast::ToastCenter,
        now: Instant,
    ) {
        if self.live.is_some()
            && self.live_token.as_ref() != self.session.as_ref().map(|session| &session.token)
        {
            self.live_healthy = false;
            self.live_cancel.take();
        }
        while let Some(event) = self.live.as_ref().and_then(|rx| match rx.try_recv() {
            Ok(event) => Some(event),
            Err(mpsc::TryRecvError::Disconnected) => Some(LiveEvent::End {
                planned: false,
                session_rejected: false,
                unsupported: false,
            }),
            Err(mpsc::TryRecvError::Empty) => None,
        }) {
            match event {
                LiveEvent::Frame(mut frame) => {
                    let active_token = self.session.as_ref().map(|session| &session.token);
                    if self.live_token.as_ref() != active_token {
                        continue;
                    }
                    let signed_in = active_token.is_some_and(|token| !token.is_empty());
                    self.apply_community(&mut frame);
                    match frame.kind.as_str() {
                        "community" => continue,
                        "match" => {
                            self.notify_match(frame.players.unwrap_or_default(), toasts);
                            continue;
                        }
                        "me" => {
                            if let (Some(settings), Some(me)) = (&mut self.account_settings, frame.me) {
                                settings.links = serde_json::from_value(me["links"].clone()).unwrap_or_default();
                                if let Some(value) = me["presenceVisibility"].as_str() {
                                    settings.presence_visibility = value.to_owned();
                                }
                            }
                            continue;
                        }
                        "presence" => {
                            // One friend changed: update just that entry.
                            let Some(snapshot) = &self.snapshot else { continue };
                            let mut friends = snapshot.friends.clone();
                            if let Some(friend) = friends.iter_mut()
                                .find(|friend| Some(&friend.player_id) == frame.player_id.as_ref())
                            {
                                friend.presence = frame.presence.take();
                                if let Some(username) = frame.username.take() { friend.username = username; }
                                if let Some(links) = frame.links.take() { friend.links = links; }
                            }
                            frame.friends = Some(friends);
                        }
                        "ready" => self.live_v2 = true,
                        _ => {}
                    }
                    let replace = matches!(frame.kind.as_str(), "snapshot" | "ready");
                    if signed_in && replace && frame.friends.is_none() {
                        continue;
                    }
                    self.live_healthy = true;
                    self.live_failures = 0;
                    if !signed_in {
                        continue;
                    }
                    let friends = frame
                        .friends
                        .or_else(|| self.snapshot.take().map(|snapshot| snapshot.friends))
                        .unwrap_or_default();
                    self.apply_snapshot(
                        Snapshot {
                            friends,
                            unavailable_updates: Vec::new(),
                        },
                        toasts,
                        now,
                    );
                }
                LiveEvent::End {
                    planned,
                    session_rejected,
                    unsupported,
                } => {
                    self.live = None;
                    self.live_cancel.take();
                    self.live_healthy = false;
                    self.live_v2 = false;
                    self.online_count = None;
                    self.community.clear();
                    if unsupported {
                        self.live_legacy = true;
                        self.live_retry = None;
                        continue;
                    }
                    if session_rejected {
                        if let Some(session) = &mut self.session {
                            if self.live_token.as_ref() == Some(&session.token)
                                && !session.token.is_empty()
                            {
                                session.token.clear();
                                session.player_id = None;
                                let _ = credential(Some(session));
                                self.snapshot = None;
                                self.last_online.clear();
                                self.first_directory = None;
                                self.linked = None;
                                self.error = "Invalid or expired network session".into();
                            }
                        }
                    }
                    self.live_retry = if planned {
                        None
                    } else {
                        self.live_failures = self.live_failures.saturating_add(1);
                        let millis = 1000u64 << self.live_failures.min(5);
                        Some(
                            now + Duration::from_millis(
                                millis / 2 + rand::random::<u64>() % (millis / 2),
                            ),
                        )
                    };
                }
            }
        }
        if let Some(next) = self.live_retry.filter(|next| *next > now) {
            ctx.request_repaint_after(next - now);
            return;
        }
        if self.live.is_some() {
            return;
        }
        let Some(session) = self.session.clone() else {
            return;
        };
        self.live_token = Some(session.token.clone());
        let (tx, rx) = mpsc::channel();
        self.live = Some(rx);
        let (cancel_tx, cancel_rx) = mpsc::channel();
        self.live_cancel = Some(cancel_tx);
        let ctx = ctx.clone();
        let presence = Arc::clone(&self.live_presence);
        let match_roster = Arc::clone(&self.live_match);
        let v2 = !self.live_legacy;
        let match_title = self.live_title.clone();
        std::thread::spawn(move || {
            let result = live_connection(session, v2, presence, match_roster, match_title, &tx, cancel_rx, &ctx);
            let status = match &result {
                Err(tungstenite::Error::Http(response)) => Some(response.status().as_u16()),
                _ => None,
            };
            let _ = tx.send(LiveEvent::End {
                planned: matches!(result, Ok(true)),
                session_rejected: status == Some(401),
                unsupported: v2 && status == Some(404),
            });
            ctx.request_repaint();
        });
    }

    fn apply_community(&mut self, frame: &mut LiveFrame) {
        if let Some(online) = frame.online {
            self.online_count = Some(online);
        }
        if let Some(list) = frame.community.take() {
            self.community = list;
        }
        for member in frame.joined.take().into_iter().flatten() {
            self.community.retain(|entry| entry.player_id != member.player_id);
            self.community.push(member);
        }
        if let Some(left) = frame.left.take() {
            self.community.retain(|entry| !left.contains(&entry.player_id));
        }
    }

    /// Everyone listed except yourself, by name.
    fn listed_players(&self) -> Vec<&str> {
        let own = self.session.as_ref().and_then(|session| session.player_id.as_deref());
        let mut names: Vec<_> = self.community.iter()
            .filter(|member| Some(member.player_id.as_str()) != own)
            .map(|member| member.username.as_str())
            .collect();
        names.sort_by_key(|name| name.to_lowercase());
        names
    }

    fn notify_match(&mut self, players: Vec<MatchedAccount>, toasts: &mut crate::toast::ToastCenter) {
        if self.notification_settings.hide_match_users {
            return;
        }
        for matched in players {
            let Some((platform, id, name)) = self.match_players.iter()
                .find(|(platform, id, _)| platform == &matched.platform && id == &matched.platform_id)
                .cloned() else { continue };
            // Each message says what the player wears now; none means no spawned title.
            match crate::patcher::live_cosmetics::SharedTitle::from_wire(&matched.title) {
                Some(title) => { self.match_titles.insert((platform.clone(), id.clone()), title); }
                None => { self.match_titles.remove(&(platform.clone(), id.clone())); }
            }
            if self.match_notified.insert((platform, id)) {
                toasts.push("hebnix-network", "Network", &format!("{name} is using Hebnix"), Default::default());
            }
        }
    }

    /// The equipped spawned title, to send to the Hebnix users in the match.
    pub(super) fn set_local_title(&self, title: Option<Value>) {
        let title = title.filter(|_| !self.notification_settings.hide_titles).unwrap_or(Value::Null);
        if let Ok(mut current) = self.live_title.lock() {
            *current = title;
        }
    }
    /// Titles of the Hebnix users in this match, by the player ID the game uses.
    pub(super) fn shared_titles(&self) -> std::collections::BTreeMap<String, crate::patcher::live_cosmetics::SharedTitle> {
        if self.notification_settings.hide_titles || self.notification_settings.hide_match_users {
            return Default::default();
        }
        self.match_players.iter()
            .filter_map(|(platform, id, _)| {
                let title = self.match_titles.get(&(platform.clone(), id.clone()))?;
                Some((format!("{platform}|{id}|0"), title.clone()))
            })
            .collect()
    }

    pub(super) fn set_match_kind(&mut self, game: Option<&hebnix_sdk::log::LogGameInfo>) {
        self.match_state = game.and_then(|game| {
            let tags = game
                .game_tags
                .as_deref()
                .unwrap_or_default()
                .to_ascii_lowercase();
            let class = game
                .game_class
                .as_deref()
                .unwrap_or_default()
                .to_ascii_lowercase();
            if class.contains("training") || tags.contains("training") || tags.contains("freeplay")
            {
                Some("in_training")
            } else if tags
                .split(|c: char| !c.is_ascii_alphanumeric())
                .any(|tag| tag == "lan")
                || game
                    .server_ip
                    .as_deref()
                    .is_some_and(|ip| ip.starts_with("127.10."))
            {
                Some("in_lan_match")
            } else {
                None
            }
        });
    }

    pub(super) fn update_match_players(
        &mut self,
        players: &[hebnix_sdk::stats::models::PlayerState],
    ) {
        self.match_players = players
            .iter()
            .filter_map(|player| {
                let (platform, id, _) = hebnix_sdk::utils::parse_primary_id(&player.primary_id)?;
                let platform = match platform.as_str() {
                    "steam" => "Steam",
                    "epic" | "epicgames" => "Epic",
                    "psn" | "ps4" | "ps5" => "PS4",
                    "xbl" | "xbox" | "xboxone" => "XboxOne",
                    "switch" => "Switch",
                    _ => return None,
                };
                (!player.name.trim().is_empty() && !id.is_empty() && id != "0")
                    .then(|| (platform.to_owned(), id, player.name.clone()))
            })
            .take(20)
            .collect();
    }

    fn poll_match_users(
        &mut self,
        ctx: &egui::Context,
        toasts: &mut crate::toast::ToastCenter,
        now: Instant,
    ) {
        // With v2 the server holds the roster and tells us; no polling.
        let local_id = self.presence_account.as_ref()
            .and_then(|account| account["platformId"].as_str().map(str::to_owned));
        let roster: Vec<Value> = if self.notification_settings.hide_match_users || local_id.is_none() {
            Vec::new()
        } else {
            self.match_players.iter()
                .filter(|(_, id, _)| Some(id) != local_id.as_ref())
                .map(|(platform, id, _)| json!({"platform": platform, "platformId": id}))
                .collect()
        };
        if let Ok(mut current) = self.live_match.lock() {
            *current = Value::Array(roster);
        }
        if self.live_v2 && self.live_healthy {
            self.match_lookup = None;
            return;
        }
        if self.notification_settings.hide_match_users || self.match_players.is_empty() {
            self.match_lookup = None;
            return;
        }
        if let Some(receiver) = &self.match_lookup {
            match receiver.try_recv() {
                Ok(players) => {
                    self.match_lookup = None;
                    for (platform, id, name) in players {
                        if self
                            .match_players
                            .iter()
                            .any(|(p, i, _)| p == &platform && i == &id)
                            && self.match_notified.insert((platform, id))
                        {
                            toasts.push(
                                "hebnix-network",
                                "Network",
                                &format!("{name} is using Hebnix"),
                                Default::default(),
                            );
                        }
                    }
                }
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => self.match_lookup = None,
            }
        }
        if self.next_match_lookup.is_some_and(|next| next > now) {
            return;
        }
        let local = self
            .presence_account
            .as_ref()
            .and_then(|account| account["platformId"].as_str());
        let players: Vec<_> = self
            .match_players
            .iter()
            .filter(|(platform, id, _)| {
                local.is_some_and(|local| local != id)
                    && !self
                        .match_notified
                        .contains(&(platform.clone(), id.clone()))
            })
            .cloned()
            .collect();
        if players.is_empty() {
            return;
        }
        self.next_match_lookup = Some(now + Duration::from_secs(6));
        let session = self
            .session
            .clone()
            .filter(|session| !session.token.is_empty());
        let (tx, rx) = mpsc::channel();
        self.match_lookup = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let payload: Vec<_> = players
                .iter()
                .map(|(platform, id, _)| json!({"platform": platform, "platformId": id}))
                .collect();
            let Ok(client) = reqwest::blocking::Client::builder()
                .timeout(Duration::from_secs(8))
                .build()
            else {
                return;
            };
            let mut request = client
                .post(format!("{REQUEST}/match-players"))
                .json(&json!({"players": payload}));
            if let Some(session) = session {
                request = request
                    .bearer_auth(session.token)
                    .header("X-Hebnix-Device", session.device);
            }
            let matched = request
                .send()
                .ok()
                .and_then(|resp| resp.error_for_status().ok())
                .and_then(|resp| resp.json::<Value>().ok());
            if let Some(rows) = matched.as_ref().and_then(|data| data["players"].as_array()) {
                let _ = tx.send(
                    players
                        .into_iter()
                        .filter(|(platform, id, _)| {
                            rows.iter().any(|row| {
                                row["platform"].as_str() == Some(platform)
                                    && row["platformId"].as_str() == Some(id)
                            })
                        })
                        .collect(),
                );
            }
            ctx.request_repaint();
        });
    }

    pub(super) fn update_match_presence(
        &mut self,
        game: &hebnix_sdk::stats::models::GameState,
        mode: Option<&str>,
    ) {
        if let Some(state) = self.match_state {
            self.match_presence = Some(json!({"state": state}));
            return;
        }
        let team = |index| game.teams.iter().find(|team| team.team_num == index);
        let (Some(blue), Some(orange)) = (team(0), team(1)) else {
            return;
        };
        let mut presence = json!({
            "state": "in_game",
            "map": crate::discord_presence::display_map_name(&game.arena),
            "timeSeconds": game.time_seconds.max(0),
            "score": {"blue": blue.score.clamp(0, 999), "orange": orange.score.clamp(0, 999)},
            "teamNames": {"blue": blue.name, "orange": orange.name}
        });
        if let Some(mode) = mode.filter(|mode| !mode.is_empty()) {
            presence["gameMode"] = json!(mode);
        }
        self.match_presence = Some(presence);
    }

    pub(super) fn clear_match_presence(&mut self) {
        self.match_presence = None;
        self.match_state = None;
        self.match_players.clear();
        self.match_notified.clear();
        self.match_titles.clear();
        self.match_lookup = None;
        self.next_match_lookup = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn friend(value: Value) -> Player { serde_json::from_value(value).unwrap() }

    /// Two accounts, in the order the server sends them.
    fn two_accounts(first: &str, second: &str, state: &str) -> Player {
        friend(json!({"playerId": "player-1", "username": first, "status": "accepted", "presence": {"state": state},
            "links": [{"platform": "Epic", "platformId": first, "displayName": first}, {"platform": "Steam", "platformId": second, "displayName": second}]}))
    }

    #[test]
    fn friends_go_by_their_last_online_account_or_discord_name() {
        let mut settings = PresenceNotificationSettings::default();
        // Never seen online: the server's order.
        assert_eq!(settings.shown_name(&two_accounts("main", "alt", "offline")), "main");
        let mut online = two_accounts("main", "alt", "in_game");
        online.links.swap(0, 1);
        assert!(settings.remember_accounts(std::slice::from_ref(&online)));
        assert!(!settings.remember_accounts(std::slice::from_ref(&online)), "nothing new is not written again");
        assert_eq!(settings.shown_name(&online), "alt");
        let mut offline = two_accounts("main", "alt", "offline");
        assert_eq!(settings.shown_name(&offline), "alt");
        // Being online now beats what was remembered.
        assert_eq!(settings.shown_name(&two_accounts("main", "alt", "main_menu")), "main");

        settings.discord_names = true;
        assert_eq!(settings.shown_name(&offline), "alt", "no Discord name known yet");
        offline.discord_name = Some("Display".into());
        assert_eq!(settings.shown_name(&offline), "Display");
        settings.discord_names = false;
        assert_eq!(settings.shown_name(&offline), "alt");
        // An account they unlinked is not shown.
        offline.links.pop();
        assert_eq!(settings.shown_name(&offline), "main");
    }

    #[test]
    fn older_settings_files_still_load() {
        let settings: PresenceNotificationSettings = serde_json::from_str(r#"{"hide":true,"unlinked":["epic:1"]}"#).unwrap();
        assert!(settings.hide && !settings.discord_names && settings.last_accounts.is_empty());
    }

    #[test]
    fn a_single_account_opens_by_itself_and_can_be_closed() {
        let mut picked = HashMap::new();
        let two = two_accounts("main", "alt", "offline");
        let mut one = two.clone();
        one.links.pop();
        assert!(open_link(&picked, &two).is_none());
        assert_eq!(open_link(&picked, &one).map(FriendLink::key).as_deref(), Some("epic:main"));
        picked.insert("player-1".to_owned(), String::new());
        assert!(open_link(&picked, &one).is_none());
        picked.insert("player-1".to_owned(), "steam:alt".to_owned());
        assert_eq!(open_link(&picked, &two).map(FriendLink::key).as_deref(), Some("steam:alt"));
    }

    /// The panel in the native shell: the delete dialog is on top of it and Escape closes only that.
    #[test]
    fn escape_closes_the_delete_dialog_but_not_the_panel() {
        let friend = two_accounts("main", "alt", "in_game");
        let mut network = Network {
            open: true,
            session: Some(Session { device: "device".into(), token: "token".into(), player_id: None }),
            confirm_remove: Some(friend.player_id.clone()),
            snapshot: Some(Snapshot { unavailable_updates: Vec::new(), friends: vec![friend] }),
            ..Default::default()
        };
        network.friend_open.insert("player-1".into());
        network.friend_link.insert("player-1".into(), "epic:main".into());
        let ctx = egui::Context::default();
        let frame = |network: &mut Network, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 900.0))),
                events,
                ..Default::default()
            };
            let output = ctx.run_ui(input, |ui| network.render_button(ui));
            let mut texts = Vec::new();
            for shape in output.shapes {
                if let egui::Shape::Text(text) = shape.shape { texts.push(text.galley.text().to_owned()); }
            }
            texts
        };
        let escape = || vec![egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }];
        frame(&mut network, Vec::new());
        let texts = frame(&mut network, Vec::new());
        for text in ["Delete main?", "Cancel", "Delete", "Delete & Block", "Invite to party", "Request to join party", "Add as friend in Rocket League", "View ranks"] {
            assert!(texts.iter().any(|shown| shown == text), "{text} is missing from {texts:?}");
        }
        assert!(network.job.is_none(), "nothing is looked up before it is asked for");
        frame(&mut network, escape());
        assert!(network.confirm_remove.is_none() && network.open);
        frame(&mut network, Vec::new());
        frame(&mut network, escape());
        assert!(!network.open);
    }

    #[test]
    fn pictures_are_shrunk_and_anything_else_is_refused() {
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(512, 256).write_to(&mut png, image::ImageFormat::Png).unwrap();
        let avatar = avatar_from(png.get_ref()).unwrap();
        assert!(avatar.uri.starts_with("data:image/png;base64,"));
        assert_eq!(image::load_from_memory(&avatar.bytes).unwrap().to_rgba8().dimensions(), (96, 48));
        assert!(avatar_from(b"<svg/>").is_none());
    }

    /// The server answers with its own platform names, the app uses lowercase ones.
    #[test]
    fn every_platform_can_be_invited() {
        for (platform, game) in [("Epic", "Epic"), ("epic", "Epic"), ("Steam", "Steam"), ("steam", "Steam"),
            ("PS4", "PS4"), ("psn", "PS4"), ("XboxOne", "XboxOne"), ("xbox", "XboxOne"), ("Switch", "Switch")] {
            assert_eq!(game_player_id(platform, "123"), Some(format!("{game}|123|0")), "{platform}");
        }
        assert_eq!(game_player_id("Epic", " "), None);
    }
}
