//! File-backed cosmetic values. Package changes are owned, reversible transactions.
mod runtime;
mod lifecycle;
mod game_mods;
mod movies;
mod decal_slots;
pub(crate) use lifecycle::{start, cleanup_after_exit, reinstall_async, uninstall_async, legacy_claims};
use serde::{Deserialize, Serialize};
use std::{fs, path::{Path, PathBuf}, sync::Mutex};

pub const FILE: &str = "HbxLiveCosmetics.ini";

/// Every name the live hooks call, renamed or vanilla.
pub(crate) fn hook_names() -> Vec<&'static str> {
    runtime::wanted_names()
}

/// Live Cosmetics' name-slot choice, for tests in other patchers that share TAGame.upk.
#[cfg(test)]
pub(crate) fn prepare_names_for_test(p: &mut super::upk_package::UpkPackage, ledger: &mut super::slot_ledger::Ledger) -> Result<Vec<(usize, String, String)>, String> {
    runtime::prepare_names(p, ledger)
}
static SETTINGS: Mutex<Option<Settings>> = Mutex::new(None);
static STATUS: Mutex<String> = Mutex::new(String::new());

#[derive(Clone, Default, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Alignment {
    pub camber: f32,
    pub vertical: f32,
    pub lateral: f32,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Paint {
    pub enabled: bool,
    pub rgb: [u8; 3],
    pub rainbow: bool,
}
impl Default for Paint {
    fn default() -> Self { Self { enabled: false, rgb: [255; 3], rainbow: false } }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TeamColours { pub enabled: bool, pub blue: [u8; 3], pub orange: [u8; 3] }
impl Default for TeamColours {
    fn default() -> Self { Self { enabled: false, blue: [25, 115, 255], orange: [195, 100, 25] } }
}
#[derive(Clone, Default, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// Original catalog asset -> immutable cooked revision used by the live hook.
    pub decal_assets: std::collections::BTreeMap<String, String>,
    /// Runtime PathName -> catalog identity, including the previous live slot.
    pub decal_aliases: std::collections::BTreeMap<String, String>,
    pub decal_product_ids: std::collections::BTreeMap<String, String>,
    pub player_name: String,
    pub alignment: Alignment,
    /// Zero means leave the game's original scale untouched.
    pub goal_explosion_scale: f32,
    pub primary: Paint,
    pub secondary: Paint,
    pub heatseeker: Paint,
    pub trim: Paint,
    pub wheels: Paint,
    pub boost: Paint,
    pub decal: Paint,
    pub antenna: Paint,
    pub topper: Paint,
    pub trail: Paint,
    pub goal_explosion: Paint,
    pub banner: Paint,
    pub avatar_border: Paint,
    pub scoreboard_mmr: bool,
    pub scoreboard_names: bool,
    pub stadium: TeamColours,
    pub hud: TeamColours,
    pub hud_matches_stadium: bool,
    pub game_mods: std::collections::BTreeMap<String, bool>,
    pub bindings: std::collections::BTreeMap<String, String>,
    pub instant_mode: u8,
    pub instant_private: bool,
    pub instant_tournaments: bool,
}
impl Settings {
    fn validate(&self) -> Result<(), String> {
        if self.player_name.chars().count() > crate::spoofer::MAX_NAME_LENGTH
            || self.player_name.chars().any(char::is_control)
        {
            return Err("Live player name is invalid".into());
        }
        for (value, limit) in [(self.alignment.camber, 30.), (self.alignment.vertical, 15.), (self.alignment.lateral, 15.)] {
            if !value.is_finite() || value.abs() > limit { return Err("Live alignment is outside its slider limits".into()); }
        }
        if !self.goal_explosion_scale.is_finite() || (self.goal_explosion_scale != 0. && !(0.1..=10.).contains(&self.goal_explosion_scale)) {
            return Err("Goal explosion scale must be default or between 0.1 and 10".into());
        }
        Ok(())
    }
    fn encode(&self) -> Result<String, String> {
        self.validate()?;
        // UI camber/track-width directions oppose the game's wheel-bone axes.
        // Translate on write so existing installed hooks get the correction live.
        let mut text = format!("\nHbxLive.version=1\nHbxLive.camber={}\nHbxLive.vertical={}\nHbxLive.lateral={}\n", -self.alignment.camber, self.alignment.vertical, -self.alignment.lateral);
        let mut lookups = std::collections::BTreeMap::new();
        for (original, revision) in &self.decal_assets {
            if !valid_decal_path(original) || !valid_decal_path(revision) {
                return Err("Invalid live decal asset path".into());
            }
            for alias in decal_lookup_paths(original) { lookups.insert(alias.to_ascii_uppercase(), revision); }
            lookups.insert(qualified_decal_path(revision).to_ascii_uppercase(), revision);
        }
        for (alias, original) in &self.decal_aliases {
            if !valid_decal_path(alias) || !valid_decal_path(original) { return Err("Invalid live decal alias".into()); }
            if let Some((_, revision)) = self.decal_assets.iter().find(|(key, _)| key.eq_ignore_ascii_case(original)) {
                lookups.insert(alias.to_ascii_uppercase(), revision);
            }
        }
        for (id, original) in &self.decal_product_ids {
            if id.parse::<u32>().ok().filter(|id| *id > 0).is_none() { return Err("Invalid live decal product ID".into()); }
            if let Some((_, revision)) = self.decal_assets.iter().find(|(key, _)| key.eq_ignore_ascii_case(original)) {
                lookups.insert(format!("PRODUCT_{id}"), revision);
            }
        }
        for (alias, revision) in lookups {
            text.push_str(&format!("HbxLive.decal-asset.{alias}={revision}\n"));
        }
        text.push_str(&format!("HbxLive.decal-assets.enabled={}\n", u8::from(!self.decal_assets.is_empty())));
        text.push_str(&format!("HbxLive.player-name={}\n", self.player_name));
        text.push_str(&format!("HbxLive.goal-explosion.enabled={}\nHbxLive.goal-explosion.scale={}\n", u8::from(self.goal_explosion_scale != 0.), self.goal_explosion_scale));
        for (key, paint) in [("primary", &self.primary), ("secondary", &self.secondary), ("heatseeker", &self.heatseeker), ("trim", &self.trim), ("wheels", &self.wheels), ("boost", &self.boost), ("decal", &self.decal), ("antenna", &self.antenna), ("topper", &self.topper), ("trail", &self.trail), ("goal_explosion", &self.goal_explosion), ("banner", &self.banner), ("avatar_border", &self.avatar_border)] {
            text.push_str(&format!("HbxLive.{key}.enabled={}\n", u8::from(paint.enabled)));
            // Goal FX rebuild particle state when repainted. Keep rainbow disabled.
            text.push_str(&format!("HbxLive.{key}.rainbow={}\n", u8::from(paint.rainbow && !matches!(key, "goal_explosion" | "boost" | "trail"))));
            for (channel, value) in ["r", "g", "b"].into_iter().zip(paint.rgb) {
                // Material parameters use linear RGB.
                let srgb = value as f32 / 255.;
                let value = if srgb <= 0.04045 { srgb / 12.92 } else { ((srgb + 0.055) / 1.055).powf(2.4) };
                text.push_str(&format!("HbxLive.{key}.{channel}={value:.7}\n"));
            }
        }
        let item_paints = [&self.trim, &self.wheels, &self.boost, &self.decal, &self.antenna, &self.topper, &self.trail, &self.goal_explosion];
        text.push_str(&format!("HbxLive.items.enabled={}\n", u8::from(item_paints.iter().any(|paint| paint.enabled))));
        // Wheel/boost/UI animation have dedicated update paths. Only these
        // colours need the car's native material iterator to keep running.
        let material_paints = [&self.primary, &self.secondary, &self.trim, &self.decal,
            &self.antenna, &self.topper];
        text.push_str(&format!("HbxLive.materials.animated={}\n", u8::from(material_paints.iter().any(|paint| paint.enabled && paint.rainbow))));
        let matched_hud;
        let hud = if self.hud_matches_stadium {
            matched_hud = TeamColours { enabled: self.hud.enabled, blue: self.stadium.blue, orange: self.stadium.orange };
            &matched_hud
        } else { &self.hud };
        for (key, group) in [("stadium", &self.stadium), ("hud", hud)] {
            text.push_str(&format!("HbxLive.{key}.enabled={}\n", u8::from(group.enabled)));
            for (team, rgb) in [("blue", group.blue), ("orange", group.orange)] {
                for (channel, value) in ["r", "g", "b"].into_iter().zip(rgb) {
                    let srgb = value as f32 / 255.;
                    let value = if srgb <= 0.04045 { srgb / 12.92 } else { ((srgb + 0.055) / 1.055).powf(2.4) };
                    text.push_str(&format!("HbxLive.{key}.{team}.{channel}={value:.7}\n"));
                }
            }
        }
        for (id, enabled) in &self.game_mods {
            if !MOD_IDS.contains(&id.as_str()) { return Err("Unknown live Game Mod".into()); }
            text.push_str(&format!("HbxLive.mods.{id}={}\n", u8::from(*enabled)));
        }
        for (id, binding) in &self.bindings {
            if !valid_binding(id, binding) { return Err("Invalid live Game Mod binding".into()); }
            text.push_str(&format!("HbxLive.bind.{id}={binding}\n"));
        }
        text.push_str(&format!("HbxLive.instant.mode={}\nHbxLive.instant.private={}\nHbxLive.instant.tournaments={}\n", self.instant_mode.min(4), u8::from(self.instant_private), u8::from(self.instant_tournaments)));
        text.push_str(&format!("HbxLive.scoreboard.mmr={}\nHbxLive.scoreboard.names={}\nHbxLive.end=1\n", u8::from(self.scoreboard_mmr), u8::from(self.scoreboard_names)));
        if text.len() > 8192 { return Err("Live cosmetic settings exceed the runtime file limit".into()); }
        Ok(text)
    }
}
fn preferences() -> PathBuf { crate::config::base_dir().join("live-cosmetics.json") }
fn values() -> Settings {
    let mut slot = SETTINGS.lock().unwrap_or_else(|e| e.into_inner());
    let settings = slot.get_or_insert_with(|| fs::read(preferences()).ok().and_then(|b| serde_json::from_slice::<Settings>(&b).ok()).filter(|s| s.validate().is_ok()).unwrap_or_default());
    for path in settings.decal_assets.values_mut() { *path = qualified_decal_path(path); }
    settings.goal_explosion.rainbow = false;
    settings.boost.rainbow = false;
    settings.trail.rainbow = false;
    settings.clone()
}
pub fn snapshot() -> serde_json::Value {
    let running = hebnix_sdk::process::is_rocket_league_running();
    serde_json::json!({"settings": values(), "status": STATUS.lock().map(|s| s.clone()).unwrap_or_default(), "running": running,
        "runtime": if running { runtime_report() } else { serde_json::Value::Null }})
}
fn parse_runtime_report(text: &str) -> Option<serde_json::Value> {
    if text.len() > 8192 || !text.ends_with("HbxLiveRuntime.end=1\n") { return None; }
    let lines: std::collections::HashMap<_, _> = text.lines().filter_map(|line| line.split_once('=')).collect();
    let revision: u32 = lines.get("HbxLiveRuntime.version")?.parse().ok()?;
    let mut channels = serde_json::Map::new();
    for key in ["trim", "decal", "wheels", "boost", "antenna", "topper", "trail", "goal_explosion", "banner", "avatar_border"] {
        let boolean = |suffix| match lines.get(format!("{key}.{suffix}").as_str()).copied() {
            Some("1") => serde_json::Value::Bool(true), Some("0") => serde_json::Value::Bool(false), _ => serde_json::Value::Null,
        };
        channels.insert(key.into(), serde_json::json!({"found": boolean("found"), "applied": boolean("applied")}));
    }
    Some(serde_json::json!({"revision": revision, "current": revision == runtime::REVISION, "channels": channels}))
}
fn runtime_report() -> serde_json::Value {
    (|| {
        let path = lifecycle::runtime_report_path()?;
        let metadata = fs::metadata(&path).ok()?;
        if metadata.len() > 8192 || metadata.modified().ok()?.elapsed().ok()?.as_secs() > 4 { return None; }
        parse_runtime_report(&fs::read_to_string(path).ok()?.replace('\r', ""))
    })().unwrap_or(serde_json::Value::Null)
}
/// The live install's bar for the dashboard.
pub fn progress_bar() -> Option<(f32, String)> {
    lifecycle::progress_now()
}
pub fn status_snapshot(enabled: bool) -> serde_json::Value {
    let detail = STATUS.lock().map(|s| s.clone()).unwrap_or_default();
    let installed = detail == "Live features ready";
    let failed = detail.starts_with("Error:");
    let disabled = !enabled;
    let checking = detail.starts_with("Checking installed");
    let close = !installed && !checking && hebnix_sdk::process::is_rocket_league_running();
    serde_json::json!({"label": if detail.starts_with("Uninstalling") { "Uninstalling" } else if disabled && !failed { "Not installed" } else if failed { "Error" } else if installed { "Installed" } else if checking { "Checking" } else if close { "Close RL" } else { "Installing" },
        "enabled": !disabled,
        "progress": progress_bar().map(|(fraction, _)| (fraction.clamp(0., 1.) * 100.).round() as u32).unwrap_or(if installed { 100 } else { 0 }),
        "installing": !disabled && !failed && !installed && !close && !checking,
        "checking": checking,
        "colour": if failed { "danger" } else if installed { "success" } else if close { "danger" } else { "warning" }, "detail": detail})
}
fn status(value: impl Into<String>) {
    let value = value.into();
    if let Ok(mut slot) = STATUS.lock() {
        // each status change is a console line, so users and support can follow the long live patch
        if *slot != value { crate::toast::console(format!("[Live Cosmetics] {}", value.trim_start_matches("Error: "))); }
        *slot = value;
    }
}
pub fn unavailable(message: &str) { status(message); }
pub fn managed() -> bool { lifecycle::managed() }
fn valid_decal_path(path: &str) -> bool {
    !path.is_empty() && path.len() <= 240 && path.contains('.')
        && path.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.'))
}
pub(crate) fn qualified_decal_path(path: &str) -> String {
    let Some((root, tail)) = path.split_once('.') else { return path.into(); };
    let slot = root.strip_prefix("hbx_decal").filter(|s| s.len() == 3).and_then(|s| s.parse::<usize>().ok());
    if slot.is_some_and(|s| (1..=128).contains(&s)) && !tail.starts_with(&format!("{root}.")) {
        format!("{root}.{path}")
    } else { path.into() }
}
fn decal_lookup_paths(original: &str) -> Vec<String> {
    let Some((root, _)) = original.split_once('.') else { return vec![original.into()]; };
    vec![original.into(), format!("{root}.{original}"), format!("{root}_SF.{original}")]
}
/// A running game needs the new hook installed before it was launched.
pub(crate) fn require_live_decals(cooked: &Path) -> Result<(), String> {
    if !managed() || busy() { return Err("Install Live Cosmetics with Rocket League closed before patching decals live".into()); }
    lifecycle::require_installed(cooked)?;
    decal_slots::require(cooked)
}
pub(crate) fn reserve_decal_slot(cooked: &Path) -> Result<String, String> { decal_slots::reserve(cooked) }
/// Publish only after the cooked revision is complete. The existing file poll
/// delivers this callback to both menu and match PlayerTick hooks.
pub(crate) fn refresh_decal(cooked: &Path, original: &str, revision: &str, product_id: &str) -> Result<(), String> {
    if !valid_decal_path(original) || !valid_decal_path(revision) { return Err("Invalid live decal asset path".into()); }
    let mut settings = values();
    if product_id.parse::<u32>().ok().is_some_and(|id| id > 0) {
        settings.decal_product_ids.insert(product_id.into(), original.into());
    }
    let previous = settings.decal_assets.iter().find(|(key, _)| key.eq_ignore_ascii_case(original)).map(|(_, value)| qualified_decal_path(value));
    // Bound alias growth to the previous and current revision of each target.
    settings.decal_aliases.retain(|_, target| !target.eq_ignore_ascii_case(original));
    for alias in previous.into_iter().chain([qualified_decal_path(revision)]) {
        settings.decal_aliases.insert(alias, original.into());
    }
    settings.decal_assets.retain(|key, _| !key.eq_ignore_ascii_case(original));
    settings.decal_assets.insert(original.into(), revision.into());
    update(cooked, settings)
}
pub(crate) fn forget_decal(cooked: &Path, original: Option<&str>) -> Result<(), String> {
    // Live removal publishes a fresh clean revision. Keep that redirect until
    // the current process has replaced its already-loaded custom asset.
    if hebnix_sdk::process::is_rocket_league_running() { return Ok(()); }
    let mut settings = values();
    let before = settings.decal_assets.len();
    settings.decal_assets.retain(|key, _| original.is_some_and(|path| !key.eq_ignore_ascii_case(path)));
    if settings.decal_assets.len() == before { return Ok(()); }
    update(cooked, settings)
}
pub(crate) fn has_live_decal(original: &str) -> bool {
    values().decal_assets.keys().any(|key| key.eq_ignore_ascii_case(original))
}
pub fn busy() -> bool { lifecycle::busy() }
const MOD_IDS: &[&str] = &["forfeit", "celebration", "bots-freeplay", "chat-export", "lan-commands", "chat-paste", "instant-suite", "chat-test"];
fn valid_binding(id: &str, binding: &str) -> bool {
    let Some((feature, kind)) = id.split_once('.') else { return false; };
    let kind = match (feature, kind.split_once('.')) {
        ("freeplay-checkpoint", Some(("rewind", "hold"))) => {
            return binding.parse::<f32>().is_ok_and(|seconds| super::freeplay_checkpoint::HOLD_RANGE.contains(&seconds) || seconds == 0.0);
        }
        ("freeplay-checkpoint", Some((action, kind))) if super::freeplay_checkpoint::ACTIONS.contains(&action) => {
            // the patch reads an unset binding as its default key, so "no key/button" is spelt None
            if binding == "None" { return true; }
            kind
        }
        ("forfeit" | "celebration" | "bots-freeplay", _) => kind,
        _ => return false,
    };
    match kind {
        "key" => super::forfeit_command::KEYS.contains(&binding),
        "pad" => binding.is_empty() || super::forfeit_command::PAD_BUTTONS.iter().any(|(name, _)| format!("XboxTypeS_{name}") == binding),
        _ => false,
    }
}
pub fn mod_enabled(id: &str) -> bool { values().game_mods.get(id).copied().unwrap_or(false) }
fn apply_game_options(s: &mut Settings, cfg: &crate::config::GameModsCfg) {
    for (id, key, pad, default) in [("forfeit", &cfg.forfeit_key, &cfg.forfeit_pad, super::forfeit_command::DEFAULT_KEY),
        ("celebration", &cfg.celebration_key, &cfg.celebration_pad, super::celebration::DEFAULT_KEY),
        ("bots-freeplay", &cfg.bots_freeplay_key, &cfg.bots_freeplay_pad, super::bots_freeplay::DEFAULT_KEY)] {
        s.bindings.insert(format!("{id}.key"), if key.is_empty() { default.to_owned() } else { key.clone() });
        s.bindings.insert(format!("{id}.pad"), if pad.is_empty() { String::new() } else { format!("XboxTypeS_{pad}") });
    }
    for (action, key, pad) in super::freeplay_checkpoint::bindings(cfg) {
        s.bindings.insert(format!("freeplay-checkpoint.{action}.key"), key.to_owned());
        s.bindings.insert(format!("freeplay-checkpoint.{action}.pad"), if pad.is_empty() { "None".into() } else { format!("XboxTypeS_{pad}") });
    }
    s.bindings.insert("freeplay-checkpoint.rewind.hold".into(), super::freeplay_checkpoint::hold_value(cfg));
    s.instant_mode = ["requeue", "freeplay", "menu", "workshop"].iter().position(|mode| *mode == cfg.instant_suite_mode).map_or(0, |i| i as u8 + 1);
    s.instant_private = cfg.instant_suite_private;
    s.instant_tournaments = cfg.instant_suite_tournaments;
}
pub fn sync_game_options(cooked: &Path, cfg: &crate::config::GameModsCfg) -> Result<(), String> {
    let mut s = values();
    let before = s.encode()?;
    apply_game_options(&mut s, cfg);
    if s.encode()? != before { update(cooked, s)?; }
    Ok(())
}
pub fn set_mod(cooked: &Path, id: &str, enabled: bool, binding: Option<(&str, &str)>) -> Result<(), String> {
    if !MOD_IDS.contains(&id) { return Err("Unknown Game Mod".into()); }
    crate::toast::console(format!("[Game Mods] {} {id}…", if enabled { "Enabling" } else { "Disabling" }));
    let mut settings = values();
    settings.game_mods.insert(id.to_owned(), enabled);
    if let Some((key, pad)) = binding {
        settings.bindings.insert(format!("{id}.key"), key.to_owned());
        settings.bindings.insert(format!("{id}.pad"), if pad.is_empty() { String::new() } else { format!("XboxTypeS_{pad}") });
    }
    let result = update(cooked, settings);
    if let Err(error) = &result { crate::toast::console(format!("[Game Mods] {id}: {error}")); }
    result
}
pub fn scoreboard_options() -> (bool, bool) { let s = values(); (s.scoreboard_mmr, s.scoreboard_names) }
pub fn set_scoreboard(game: &Path, mmr: bool, names: bool) -> Result<(), String> {
    let mut s = values(); s.scoreboard_mmr = mmr; s.scoreboard_names = names;
    update(&game.join("TAGame/CookedPCConsole"), s)
}
pub fn set_player_name(game: &Path, name: &str) -> Result<(), String> {
    let mut settings = values();
    let name: String = name.chars().take(crate::spoofer::MAX_NAME_LENGTH).collect();
    let cooked = game.join("TAGame/CookedPCConsole");
    if settings.player_name == name {
        // Preferences can outlive the runtime file. Startup sync must repair a
        // missing or stale INI even when the selected name itself is unchanged.
        let line = format!("HbxLive.player-name={name}");
        let current = cooked.parent().and_then(|parent| fs::read_to_string(parent.join(FILE)).ok());
        if current.as_deref().is_some_and(|text| text.lines().any(|candidate| candidate.trim_end_matches('\r') == line)) { return Ok(()); }
    }
    settings.player_name = name;
    update(&cooked, settings)
}
pub(super) fn owns_instant_bridge(cooked: &Path, package: &super::upk_package::UpkPackage) -> Result<bool, String> {
    lifecycle::owns_instant_bridge(cooked, package)
}

pub(super) fn local_title_payload(package: &super::upk_package::UpkPackage, original: &[u8]) -> Result<Vec<u8>, String> {
    runtime::local_title_payload(package, original)
}
pub(super) fn flag(package: &super::upk_package::UpkPackage, key: &str) -> Result<super::script_patch::Script, String> { runtime::flag(package, key) }
/// The string HbxLive.<key> holds in the game: "" without live features, "0" when the file lacks it.
pub(super) fn live_value(package: &super::upk_package::UpkPackage, key: &str) -> Result<super::script_patch::Script, String> { runtime::get(package, &format!("HbxLive.{key}")) }
pub(super) fn save_value(package: &super::upk_package::UpkPackage, key: &str, value: super::script_patch::Script) -> Result<super::script_patch::Script, String> { runtime::set(package, key, value) }
pub(super) fn saved_value(package: &super::upk_package::UpkPackage, key: &str) -> Result<super::script_patch::Script, String> { runtime::get(package, key) }
/// Appended to GFxModal_Info_TA.HandleButtonClicked at `base`: while a Hebnix
/// notice with buttons is open (`id_key` saved), write "id|index" to `path`,
/// forget the id and close the notice.
pub(super) fn notice_click(package: &super::upk_package::UpkPackage, base: usize, id_key: &str, path: &str) -> Result<super::script_patch::Script, String> {
    use runtime::{call, cast, get, guard, native, raw, set, static_call, text, var, virtual_call};
    let p = package;
    // 0x2b: local variable, 0x53: int to string, 0xf8: string concatenation, 0xc0: string inequality
    let index = cast(0x53, var(p, 0x2b, "GFxModal_Info_TA.HandleButtonClicked.Index")?);
    let line = native(0xf8, &[native(0xf8, &[get(p, id_key)?, text("|")]), index]);
    let save = static_call(p, "Core.FileSystem", call(p, "Core.FileSystem.SaveStringToFile", &[text(path), line])?, None)?;
    let mut body = raw(&[0x0e]);
    body.object(p.find_object("Core.FileSystem.SaveStringToFile.ReturnValue").filter(|i| *i != 0).ok_or("Missing SaveStringToFile.ReturnValue")?).append(&save);
    body.append(&set(p, id_key, text(""))?);
    body.append(&virtual_call(p, "Close", &[])?);
    guard(base, native(0xc0, &[get(p, id_key)?, text("")]), body)
}
pub fn has_native_bridge(package: &super::upk_package::UpkPackage) -> bool {
    let Some(index) = package.find_object("UISavedValues_TA.Get").filter(|i| *i > 0) else { return false; };
    let e = &package.exports[index as usize - 1];
    package.image[e.serial_offset..e.serial_offset + e.serial_size].windows(b"HbxLive.refresh".len()).any(|w| w == b"HbxLive.refresh")
}
pub fn update(cooked: &Path, mut settings: Settings) -> Result<(), String> {
    settings.goal_explosion.rainbow = false;
    settings.boost.rainbow = false;
    settings.trail.rainbow = false;
    settings.validate()?;
    for value in [&mut settings.alignment.camber, &mut settings.alignment.vertical, &mut settings.alignment.lateral] { *value = (*value * 2.).round() / 2.; }
    let text = settings.encode()?;
    let parent = cooked.parent().ok_or("Invalid game directory")?;
    if !cooked.is_dir() { return Err("Select the Rocket League installation first".into()); }
    fs::create_dir_all(crate::config::base_dir()).map_err(|e| e.to_string())?;
    super::upk_history::replace(&preferences(), &serde_json::to_vec_pretty(&settings).map_err(|e| e.to_string())?)?;
    super::upk_history::replace(&parent.join(FILE), text.as_bytes())?;
    *SETTINGS.lock().map_err(|e| e.to_string())? = Some(settings);
    Ok(())
}

pub fn render(ui: &mut eframe::egui::Ui, cooked: &Path, alignment: bool) {
    let mut settings = values();
    let mut changed = false;
    ui.group(|ui| {
        ui.strong(if alignment { "Live Wheel Alignment · All local cars" } else { "Live Car Colours" });
        ui.label("Changes update automatically. The local file remains available while Hebnix is closed.");
        if alignment {
            changed |= ui.add(eframe::egui::Slider::new(&mut settings.alignment.camber, -30.0..=30.0).step_by(0.5).text("Camber")).changed();
            changed |= ui.add(eframe::egui::Slider::new(&mut settings.alignment.vertical, -15.0..=15.0).step_by(0.5).text("Up / Down")).changed();
            changed |= ui.add(eframe::egui::Slider::new(&mut settings.alignment.lateral, -15.0..=15.0).step_by(0.5).text("Track width")).changed();
            if ui.button("Reset alignment").clicked() { settings.alignment = Alignment::default(); changed = true; }
        } else {
            ui.strong("Car Colours");
            for (label, paint) in [("Primary paint", &mut settings.primary), ("Secondary paint", &mut settings.secondary), ("Body / trim", &mut settings.trim), ("Decal", &mut settings.decal), ("Wheels", &mut settings.wheels),
                // ("Antenna", &mut settings.antenna),
                ("Topper", &mut settings.topper), ("Boost", &mut settings.boost), ("Trail", &mut settings.trail), ("Goal explosion", &mut settings.goal_explosion), ("Player banner", &mut settings.banner), ("Avatar border", &mut settings.avatar_border), ("Heatseeker ball", &mut settings.heatseeker)] {
                if label == "Boost" { ui.separator(); ui.strong("Effects"); }
                if label == "Player banner" { ui.separator(); ui.strong("Player Colours"); }
                if label == "Heatseeker ball" { ui.separator(); ui.strong("Heatseeker Ball"); }
                ui.horizontal(|ui| {
                    changed |= ui.checkbox(&mut paint.enabled, label).changed();
                    ui.add_enabled_ui(!paint.rainbow, |ui| { changed |= ui.color_edit_button_srgb(&mut paint.rgb).changed(); });
                    // Rainbow only applies to an enabled paint, so ticking it enables the paint too.
                    if matches!(label, "Goal explosion" | "Boost" | "Trail") {
                        // Rainbow goal explosions are disabled: repeated FX setup stutters.
                        paint.rainbow = false;
                    } else if ui.checkbox(&mut paint.rainbow, "Rainbow").changed() { paint.enabled |= paint.rainbow; changed = true; }
                });
                if label == "Goal explosion" { ui.label(eframe::egui::RichText::new("Only in game").small().weak()); }
            }
        }
        if !alignment {
            changed |= ui.checkbox(&mut settings.stadium.enabled, "Stadium team colours").changed();
            if settings.stadium.enabled {
                ui.horizontal(|ui| {
                    ui.label("Blue");
                    changed |= ui.color_edit_button_srgb(&mut settings.stadium.blue).changed();
                    ui.label("Orange");
                    changed |= ui.color_edit_button_srgb(&mut settings.stadium.orange).changed();
                });
            }
            changed |= ui.checkbox(&mut settings.hud.enabled, "HUD team colours").changed();
            if settings.hud.enabled {
                changed |= ui.checkbox(&mut settings.hud_matches_stadium, "Match stadium colours").changed();
                ui.add_enabled_ui(!settings.hud_matches_stadium, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Blue");
                        changed |= ui.color_edit_button_srgb(&mut settings.hud.blue).changed();
                        ui.label("Orange");
                        changed |= ui.color_edit_button_srgb(&mut settings.hud.orange).changed();
                    });
                });
            }
        }
    });
    if changed { if let Err(e) = update(cooked, settings) { status(e); } }
}


pub fn render_goal_explosion(ui: &mut eframe::egui::Ui, cooked: &Path) {
    let mut settings = values();
    let mut enabled = settings.goal_explosion_scale != 0.;
    let mut changed = ui.checkbox(&mut enabled, "Custom goal explosion scale").changed();
    if changed { settings.goal_explosion_scale = if enabled { 1. } else { 0. }; }
    if enabled {
        changed |= ui.add(eframe::egui::Slider::new(&mut settings.goal_explosion_scale, 0.1..=10.).step_by(0.1).text("x")).changed();
    }
    ui.label("Default preserves the game's original scale. Changes apply to the next goal explosion.");
    if changed { if let Err(error) = update(cooked, settings) { status(error); } }
}

#[cfg(test)]
mod live_decal_tests {
    use super::*;
    #[test]
    fn live_decal_lookup_matches_seekfree_runtime_and_previous_equipped_revision() {
        let mut settings = Settings::default();
        let original = "skin_quantize.skin_quantize";
        let next = "hbx_decal006.hbx_decal006.skin_quantize";
        settings.decal_assets.insert(original.into(), next.into());
        settings.decal_product_ids.insert("1684".into(), original.into());
        settings.decal_aliases.insert("hbx_decal004.hbx_decal004.skin_quantize".into(), original.into());
        let encoded = settings.encode().unwrap();
        for key in ["SKIN_QUANTIZE.SKIN_QUANTIZE", "SKIN_QUANTIZE.SKIN_QUANTIZE.SKIN_QUANTIZE", "SKIN_QUANTIZE_SF.SKIN_QUANTIZE.SKIN_QUANTIZE", "HBX_DECAL004.HBX_DECAL004.SKIN_QUANTIZE", "PRODUCT_1684"] {
            assert!(encoded.contains(&format!("\nHbxLive.decal-asset.{key}={next}\n")), "missing runtime lookup {key}");
        }
    }
    #[test]
    fn live_decal_runtime_paths_include_file_outer_and_preserve_qualified_paths() {
        let full = "hbx_decal002.hbx_decal002.Skin_bartees";
        assert_eq!(qualified_decal_path("hbx_decal002.Skin_bartees"), full);
        assert_eq!(qualified_decal_path(full), full);
        assert_eq!(qualified_decal_path("skin_bartees.Skin_bartees"), "skin_bartees.Skin_bartees");
    }
    #[test]
    fn live_decal_settings_encode_paths_and_reject_ini_injection() {
        let mut settings = Settings::default();
        settings.decal_assets.insert("Skin_Example.Decal".into(), "hebnix_skin_123_456.Decal".into());
        let encoded = settings.encode().unwrap();
        assert!(encoded.contains("\nHbxLive.decal-asset.SKIN_EXAMPLE.DECAL=hebnix_skin_123_456.Decal\n"));
        assert!(encoded.contains("\nHbxLive.decal-assets.enabled=1\n"));
        settings.decal_assets.insert("bad\nHbxLive.primary.enabled=1".into(), "x.y".into());
        assert!(settings.encode().is_err());
    }
    #[test]
    fn live_decal_settings_accept_old_preferences() {
        let settings: Settings = serde_json::from_str("{}").unwrap();
        assert!(settings.decal_assets.is_empty());
        assert!(settings.encode().unwrap().contains("HbxLive.decal-assets.enabled=0\n"));
        assert!(!valid_decal_path("../other.file"));
        assert!(!valid_decal_path("a.b=c"));
        assert!(!valid_decal_path(&format!("{}.asset", "x".repeat(240))));
    }
}
