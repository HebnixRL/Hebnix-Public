//! File-backed cosmetic values. Package changes are owned, reversible transactions.
mod runtime;
mod lifecycle;
mod game_mods;
mod movies;
mod boost_movie;
mod decal_slots;
mod bag_input;
mod vanity_textures;
mod colour_rows;
mod custom_titles;
pub use custom_titles::{clean_title, set_titles, titles, CustomTitle, SharedTitle, Titles, MAX_TITLE_LENGTH};
pub use colour_rows::{colour_sections, ColourPage};
pub use vanity_textures::{set_vanity_image, Vanity};
pub use bag_input::{bag_capture_start, bag_capturing, bag_clear_binding};
pub use lifecycle::{start, cleanup_after_exit, reinstall_async, uninstall_async, legacy_claims};
pub use runtime::{LOADOUT_ENTRY, LOADOUT_MAGIC, RULE_DIGITS};
use serde::{Deserialize, Serialize};
use std::{fs, path::{Path, PathBuf}, sync::Mutex};

pub const FILE: &str = "HbxLiveCosmetics.ini";

/// Every name the live hooks call, renamed or vanilla.
pub fn hook_names() -> Vec<&'static str> {
    runtime::wanted_names()
}

static SETTINGS_WRITE: Mutex<()> = Mutex::new(());
static SETTINGS: Mutex<Option<Settings>> = Mutex::new(None);
static STATUS: Mutex<String> = Mutex::new(String::new());
/// Problems in optional extras (Workshop menu, LAN trial, chat...). Live Cosmetics
/// stays installed and working with these; they show as "needs attention", not as
/// a failed install.
static WARNINGS: Mutex<Vec<String>> = Mutex::new(Vec::new());
pub fn warn(step: &str, message: impl std::fmt::Display) {
    let line = format!("{step}: {message}");
    tracing::warn!("Live Cosmetics extra: {line}");
    if let Ok(mut all) = WARNINGS.lock() {
        if !all.contains(&line) {
            crate::toast::console(format!("[Live Cosmetics] Needs attention: {line}"));
            all.push(line);
        }
    }
}
pub fn clear_warnings() {
    if let Ok(mut all) = WARNINGS.lock() { all.clear(); }
}

#[derive(Clone, Default, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Alignment {
    pub camber: f32,
    pub vertical: f32,
    pub lateral: f32,
}
/// Second alignment the car eases into while the Bagged Suspension toggle is on.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Bagged {
    pub enabled: bool,
    pub camber: f32,
    pub lateral: f32,
    /// How far the body drops at each end. Never negative: bags only go down.
    pub front: f32,
    pub rear: f32,
    /// Time to get fully down or back up.
    pub seconds: f32,
    /// Rocket League key name, empty for none.
    pub key: String,
    /// Controller button without the XboxTypeS_ prefix, empty for none.
    pub pad: String,
}
impl Default for Bagged {
    fn default() -> Self { Self { enabled: false, camber: 0., lateral: 0., front: 6., rear: 6., seconds: 2., key: "H".into(), pad: String::new() } }
}
pub const BAG_MAX_DROP: f32 = 15.;
pub const BAG_SECONDS: std::ops::RangeInclusive<f32> = 0.5..=8.;
impl Bagged {
    fn valid(&self) -> bool {
        let within = |value: f32, min: f32, max: f32| value.is_finite() && (min..=max).contains(&value);
        within(self.camber, -30., 30.) && within(self.lateral, -15., 15.)
            && within(self.front, 0., BAG_MAX_DROP) && within(self.rear, 0., BAG_MAX_DROP)
            && within(self.seconds, *BAG_SECONDS.start(), *BAG_SECONDS.end())
            && (self.key.is_empty() || super::forfeit_command::KEYS.contains(&self.key.as_str()))
            && (self.pad.is_empty() || super::forfeit_command::PAD_BUTTONS.iter().any(|(name, _)| *name == self.pad))
    }
    /// Camber and track width flip sign like the normal alignment.
    fn encode(&self) -> String {
        format!("HbxLive.bag.enabled={}\nHbxLive.bag.active={}\nHbxLive.bag.camber={}\nHbxLive.bag.lateral={}\nHbxLive.bag.front={}\nHbxLive.bag.rear={}\nHbxLive.bag.deep={}\nHbxLive.bag.rate={}\n",
            u8::from(self.enabled), u8::from(self.enabled && bag_input::ACTIVE.load(std::sync::atomic::Ordering::Relaxed)),
            -self.camber, -self.lateral, self.front, self.rear, self.front.max(self.rear), 1. / self.seconds)
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Paint {
    pub enabled: bool,
    pub rgb: [u8; 3],
    pub rainbow: bool,
    /// Item paint picked from the dropdown (1-based palette ID), 0 for a custom colour.
    pub preset: u8,
    /// Custom rainbow stops. Only used while `rainbow` is set.
    pub gradient: Vec<GradientStop>,
    /// Show the equipped item without its paint. Only used while not enabled.
    pub unpainted: bool,
}
impl Default for Paint {
    fn default() -> Self { Self { enabled: false, rgb: [255; 3], rainbow: false, preset: 0, gradient: Vec::new(), unpainted: false } }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GradientStop {
    /// Position along the gradient, 0 to 1.
    pub at: f32,
    pub rgb: [u8; 3],
}
impl Default for GradientStop {
    fn default() -> Self { Self { at: 0., rgb: [255; 3] } }
}
pub const MAX_GRADIENT_STOPS: usize = 16;
/// Evenly spaced samples written for the game; the last one blends back to the first.
pub const GRADIENT_SAMPLES: usize = 16;
/// Paints whose live colour can animate. The others rebuild FX state when repainted.
pub const RAINBOW_KEYS: [&str; 13] = ["primary", "secondary", "trim", "decal", "wheels", "antenna", "topper", "banner", "avatar_border", "heatseeker", "headlights", "taillights", "underglow"];
/// Paints that belong to an equipped item, so the item can be shown unpainted.
pub const UNPAINTED_KEYS: [&str; 7] = ["trim", "decal", "wheels", "topper", "boost", "trail", "goal_explosion"];
fn valid_gradient(stops: &[GradientStop]) -> bool {
    stops.len() <= MAX_GRADIENT_STOPS && stops.iter().all(|stop| stop.at.is_finite() && (0. ..=1.).contains(&stop.at))
}
fn srgb_to_linear(value: f32) -> f32 {
    if value <= 0.04045 { value / 12.92 } else { ((value + 0.055) / 1.055).powf(2.4) }
}
/// Colour of the gradient at `at`, interpolated in sRGB like the editor draws it.
fn gradient_srgb(stops: &[GradientStop], at: f32) -> [f32; 3] {
    let mut sorted: Vec<_> = stops.iter().collect();
    sorted.sort_by(|a, b| a.at.total_cmp(&b.at));
    let rgb = |stop: &GradientStop| stop.rgb.map(|v| v as f32 / 255.);
    let (Some(first), Some(last)) = (sorted.first(), sorted.last()) else { return [1.; 3]; };
    if at <= first.at { return rgb(first); }
    if at >= last.at { return rgb(last); }
    for pair in sorted.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if at <= b.at {
            let t = if b.at > a.at { (at - a.at) / (b.at - a.at) } else { 1. };
            let (a, b) = (rgb(a), rgb(b));
            return [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t);
        }
    }
    rgb(last)
}
/// Three linear digits (000-999) per channel for each sample, as the game hook reads them.
fn gradient_samples(stops: &[GradientStop]) -> String {
    let mut text = String::with_capacity(GRADIENT_SAMPLES * 9);
    for i in 0..GRADIENT_SAMPLES {
        for value in gradient_srgb(stops, i as f32 / (GRADIENT_SAMPLES - 1) as f32) {
            text.push_str(&format!("{:03}", (srgb_to_linear(value.clamp(0., 1.)) * 999.).round() as u32));
        }
    }
    text
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TeamColours { pub enabled: bool, pub blue: [u8; 3], pub orange: [u8; 3] }
impl Default for TeamColours {
    fn default() -> Self { Self { enabled: false, blue: [25, 115, 255], orange: [195, 100, 25] } }
}
/// An actor of the menu level and where it should stand. Absolute, so the game
/// can apply it any number of times and turning a change off just publishes the
/// original again.
#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MenuActor {
    pub name: String,
    pub location: [f32; 3],
    /// Pitch, yaw, roll in Unreal rotator units.
    pub rotation: [i32; 3],
    /// Field of view for a camera, 0 to leave it alone.
    pub fov: f32,
}
/// The Menu Map page's car and camera changes, applied while the game runs.
#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MenuView {
    pub car: Option<super::menu_map::CarTweak>,
    pub cameras: Vec<super::menu_map::CameraTweak>,
    pub actors: Vec<MenuActor>,
}
/// 4 car spots and every menu camera, with room to spare.
pub const MAX_MENU_ACTORS: usize = 24;
impl MenuView {
    fn valid(&self) -> bool {
        self.actors.len() <= MAX_MENU_ACTORS && self.actors.iter().all(|actor| {
            !actor.name.is_empty() && actor.name.len() <= 64 && actor.name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
                && actor.location.iter().all(|v| v.is_finite() && v.abs() < 1e6)
                && actor.rotation.iter().all(|v| v.unsigned_abs() < 1 << 24)
                && (actor.fov == 0. || (10. ..=170.).contains(&actor.fov))
        })
    }
    /// One fixed-width line per actor: seven numbers, then the name.
    fn encode(&self) -> String {
        let mut text = format!("HbxLive.menu-actors={}\n", self.actors.len());
        for (i, actor) in self.actors.iter().enumerate() {
            text.push_str(&format!("HbxLive.decal-asset.MENU-{i}="));
            for value in actor.location { text.push_str(&format!("{value:012.3}")); }
            for value in actor.rotation { text.push_str(&format!("{value:012}")); }
            text.push_str(&format!("{:012.3}{}\n", actor.fov, actor.name));
        }
        text
    }
}
/// What friends see under your name in the friends list.
#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FriendStatus {
    pub enabled: bool,
    pub menu: String,
    /// Shown in matches. `{status}` becomes the game's own text, score included.
    pub game: String,
}
pub const MAX_STATUS_LENGTH: usize = 60;
/// The settings file is read as plain ASCII, one value per line.
fn clean_status(text: &str) -> String {
    let text: String = text.chars().filter(|c| c.is_ascii_graphic() || *c == ' ').collect();
    text.trim().chars().take(MAX_STATUS_LENGTH).collect::<String>().trim_end().to_owned()
}
#[derive(Clone, Default, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub menu_view: MenuView,
    pub friend_status: FriendStatus,
    /// Original catalog asset -> immutable cooked revision used by the live hook.
    pub decal_assets: std::collections::BTreeMap<String, String>,
    /// Runtime PathName -> catalog identity, including the previous live slot.
    pub decal_aliases: std::collections::BTreeMap<String, String>,
    pub decal_product_ids: std::collections::BTreeMap<String, String>,
    /// Fresh all-mip ball texture, also retained after a live restore.
    pub ball_texture: Option<String>,
    /// Background texture of a private HUD pack; all four layers share its root.
    pub boost_meter_texture: Option<String>,
    /// Custom art drawn over the equipped player banner and avatar border.
    pub banner_texture: Option<String>,
    pub border_texture: Option<String>,
    pub player_name: String,
    pub alignment: Alignment,
    pub bagged: Bagged,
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
    pub flip_reset: Paint,
    pub banner: Paint,
    pub avatar_border: Paint,
    pub headlights: Paint,
    pub taillights: Paint,
    /// Lamp brightness, 1 to 20. 0 is the default.
    pub headlights_strength: u8,
    pub taillights_strength: u8,
    /// A glow on the ground around the car. Experimental.
    pub underglow: Paint,
    /// Underglow brightness, 1 to 20. 0 is the default.
    pub underglow_strength: u8,
    /// A ring that keeps running outwards through the underglow.
    pub underglow_pulse: bool,
    /// Custom and shared titles, set while Hebnix runs.
    #[serde(skip)]
    pub titles: Titles,
    pub scoreboard_mmr: bool,
    pub scoreboard_names: bool,
    /// Club tags on the scoreboard: 0 shown, 1 hidden for you, 2 hidden for everyone.
    pub club_tags: u8,
    /// Which goals Heatseeker can't score in, as `goal_block::Block::index`.
    pub goal_block: u8,
    /// Ring a blocked goal where the ball would have scored.
    pub goal_marker: bool,
    pub stadium: TeamColours,
    pub hud: TeamColours,
    pub hud_matches_stadium: bool,
    pub game_mods: std::collections::BTreeMap<String, bool>,
    pub bindings: std::collections::BTreeMap<String, String>,
    pub instant_mode: u8,
    pub instant_private: bool,
    pub instant_tournaments: bool,
    /// The custom rainbow last chosen or edited; new custom rainbows start from it.
    pub last_gradient: Vec<GradientStop>,
    /// Rainbow speed, 1 to 20. 0 is the default speed.
    pub rainbow_speed: u8,
    /// Animation speed of the equipped decal as a multiple of its own. None leaves it alone.
    pub decal_speed: Option<f32>,
}
/// The speed of the original six second rainbow.
pub const DEFAULT_RAINBOW_SPEED: u8 = 5;
/// Of the underglow and both lamps.
pub const DEFAULT_LIGHT_STRENGTH: u8 = 5;
impl Settings {
    fn paints(&self) -> [(&'static str, &Paint); 17] {
        [("primary", &self.primary), ("secondary", &self.secondary), ("heatseeker", &self.heatseeker), ("trim", &self.trim), ("wheels", &self.wheels), ("boost", &self.boost), ("decal", &self.decal), ("antenna", &self.antenna), ("topper", &self.topper), ("trail", &self.trail), ("goal_explosion", &self.goal_explosion), ("flip_reset", &self.flip_reset), ("banner", &self.banner), ("avatar_border", &self.avatar_border), ("headlights", &self.headlights), ("taillights", &self.taillights), ("underglow", &self.underglow)]
    }
    fn validate(&self) -> Result<(), String> {
        if self.player_name.chars().count() > crate::config::MAX_NAME_LENGTH
            || self.player_name.chars().any(char::is_control)
        {
            return Err("Live player name is invalid".into());
        }
        for (value, limit) in [(self.alignment.camber, 30.), (self.alignment.vertical, 15.), (self.alignment.lateral, 15.)] {
            if !value.is_finite() || value.abs() > limit { return Err("Live alignment is outside its slider limits".into()); }
        }
        if !self.bagged.valid() { return Err("Bagged suspension values are outside their limits".into()); }
        if !self.goal_explosion_scale.is_finite() || (self.goal_explosion_scale != 0. && !(0.1..=10.).contains(&self.goal_explosion_scale)) {
            return Err("Goal explosion scale must be default or between 0.1 and 10".into());
        }
        if !valid_gradient(&self.last_gradient) || self.paints().iter().any(|(_, paint)| !valid_gradient(&paint.gradient)) {
            return Err("Custom rainbow is invalid".into());
        }
        if !self.menu_view.valid() { return Err("Live menu positions are outside their limits".into()); }
        if [&self.friend_status.menu, &self.friend_status.game].into_iter().any(|text| *text != clean_status(text)) {
            return Err("Friends list status is invalid".into());
        }
        if self.rainbow_speed > 20 { return Err("Rainbow speed must be between 1 and 20".into()); }
        if self.decal_speed.is_some_and(|speed| !(crate::speed_patch::MIN_MULTIPLIER..=crate::speed_patch::MAX_MULTIPLIER).contains(&speed)) {
            return Err("Decal speed must be between 0 and 20".into());
        }
        if [self.underglow_strength, self.headlights_strength, self.taillights_strength].iter().any(|v| *v > 20) { return Err("Light brightness must be between 1 and 20".into()); }
        Ok(())
    }
    fn encode(&self) -> Result<String, String> {
        self.validate()?;
        // UI camber/track-width directions oppose the game's wheel-bone axes.
        // Translate on write so existing installed hooks get the correction live.
        let mut text = format!("\nHbxLive.version=1\nHbxLive.camber={}\nHbxLive.vertical={}\nHbxLive.lateral={}\n", -self.alignment.camber, self.alignment.vertical, -self.alignment.lateral);
        text.push_str(&self.bagged.encode());
        text.push_str(&self.menu_view.encode());
        text.push_str(&self.titles.encode());
        let strength = |set: u8| f32::from(if set == 0 { DEFAULT_LIGHT_STRENGTH } else { set });
        // Each scales its colour. The ground glow is added to what is under it, so it needs far less.
        text.push_str(&format!("HbxLive.underglow.strength={}\n", channel_text(strength(self.underglow_strength) * 0.12)));
        if self.underglow_pulse { text.push_str("HbxLive.underglow.pulse=1\n"); }
        // Squared, as the eye sees steps that way. The offsets make 1 the dimmest useful
        // setting of each lamp: 0.16 times the colour for headlights, 1 times for taillights.
        for (key, set, offset) in [("headlights", self.headlights_strength, 1.), ("taillights", self.taillights_strength, 4.)] {
            text.push_str(&format!("HbxLive.{key}.strength={}\n", channel_text(((strength(set) + offset) / 5.).powi(2))));
        }
        // The decal-asset prefix is read back as text by the installed getter.
        for (key, status) in [("MENU", &self.friend_status.menu), ("GAME", &self.friend_status.game)] {
            if self.friend_status.enabled && !status.is_empty() { text.push_str(&format!("HbxLive.decal-asset.STATUS-{key}={status}\n")); }
        }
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
        if let Some(path) = &self.ball_texture {
            if !valid_decal_path(path) { return Err("Invalid live ball texture path".into()); }
            text.push_str(&format!("HbxLive.ball-texture={path}\n"));
        } else { text.push_str("HbxLive.ball-texture=0\n"); }
        if let Some(path) = &self.boost_meter_texture {
            if !valid_decal_path(path) || !path.ends_with(".BoostMeter_Background") {
                return Err("Invalid live boost meter texture path".into());
            }
            let (root, _) = path.rsplit_once('.').ok_or("Missing boost meter content group")?;
            for layer in ["Background", "Fill", "FillTintablePortion", "Glow"] {
                text.push_str(&format!("HbxLive.boost-meter.{layer}={root}.BoostMeter_{layer}\n"));
            }
        } else {
            for layer in ["Background", "Fill", "FillTintablePortion", "Glow"] {
                text.push_str(&format!("HbxLive.boost-meter.{layer}=0\n"));
            }
        }
        // The decal-asset prefix is read back as text by the installed getter.
        for (key, texture) in [("banner", &self.banner_texture), ("avatar_border", &self.border_texture)] {
            if let Some(path) = texture {
                if !valid_decal_path(path) { return Err("Invalid live banner or border texture path".into()); }
                text.push_str(&format!("HbxLive.decal-asset.VANITY-{key}={path}\n"));
            }
        }
        text.push_str(&format!("HbxLive.player-name={}\n", self.player_name));
        text.push_str(&format!("HbxLive.goal-explosion.enabled={}\nHbxLive.goal-explosion.scale={}\n", u8::from(self.goal_explosion_scale != 0.), self.goal_explosion_scale));
        for (key, paint) in self.paints() {
            text.push_str(&format!("HbxLive.{key}.enabled={}\n", u8::from(paint.enabled)));
            let unpainted = !paint.enabled && paint.unpainted && UNPAINTED_KEYS.contains(&key);
            text.push_str(&format!("HbxLive.{key}.unpainted={}\n", u8::from(unpainted)));
            // Goal FX rebuild particle state when repainted. Keep rainbow disabled.
            // A switched-off paint never animates, whatever its saved rainbow state.
            let rainbow = paint.enabled && paint.rainbow && RAINBOW_KEYS.contains(&key);
            text.push_str(&format!("HbxLive.{key}.rainbow={}\n", u8::from(rainbow)));
            if rainbow && paint.gradient.len() >= 2 {
                text.push_str(&format!("HbxLive.{key}.gsamples={}\n", gradient_samples(&paint.gradient)));
            }
            for (channel, value) in ["r", "g", "b"].into_iter().zip(paint.rgb) {
                // Material parameters use linear RGB.
                let srgb = value as f32 / 255.;
                let value = if srgb <= 0.04045 { srgb / 12.92 } else { ((srgb + 0.055) / 1.055).powf(2.4) };
                text.push_str(&format!("HbxLive.{key}.{channel}={}\n", channel_text(value)));
            }
        }
        // The hook skips its per-tick rainbow step entirely when nothing animates.
        let animated = self.paints().iter().any(|(key, paint)| paint.enabled && paint.rainbow && RAINBOW_KEYS.contains(key));
        text.push_str(&format!("HbxLive.rainbow.any={}\n", u8::from(animated)));
        let speed = if self.rainbow_speed == 0 { DEFAULT_RAINBOW_SPEED } else { self.rainbow_speed };
        text.push_str(&format!("HbxLive.rainbow-speed={speed}\n"));
        text.push_str(&format!("HbxLive.decal-speed.enabled={}\nHbxLive.decal-speed={}\n", u8::from(self.decal_speed.is_some()), self.decal_speed.unwrap_or(1.)));
        // Which car paints are on, one digit each. The game rebuilds the car's
        // materials once when this changes, so a paint set back to Default shows
        // its own colour again straight away instead of at the next garage visit.
        // The last digit is the decal speed, which goes back to stock the same way.
        let mask: String = [&self.primary, &self.secondary, &self.trim, &self.decal, &self.wheels, &self.antenna, &self.topper, &self.headlights, &self.taillights]
            .iter().map(|paint| if paint.enabled { '1' } else if paint.unpainted { '2' } else { '0' })
            .chain([if self.decal_speed.is_some() { '1' } else { '0' }]).collect();
        text.push_str(&format!("HbxLive.paints.mask={mask}\n"));
        let item_paints = [&self.trim, &self.wheels, &self.boost, &self.decal, &self.antenna, &self.topper, &self.trail, &self.goal_explosion];
        text.push_str(&format!("HbxLive.items.enabled={}\n", u8::from(item_paints.iter().any(|paint| paint.enabled))));
        // Wheel/boost/UI animation have dedicated update paths. Only these
        // colours need the car's native material iterator to keep running.
        let material_paints = [&self.primary, &self.secondary, &self.trim, &self.decal,
            &self.antenna, &self.topper, &self.headlights, &self.taillights];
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
                    text.push_str(&format!("HbxLive.{key}.{team}.{channel}={}\n", channel_text(value)));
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
        let block = super::goal_block::Block::from_index(self.goal_block);
        text.push_str(&format!("HbxLive.goal-block.blue={}\nHbxLive.goal-block.orange={}\n", u8::from(block.blue()), u8::from(block.orange())));
        text.push_str(&format!("HbxLive.goal-block.marker={}\n", u8::from(self.goal_marker)));
        text.push_str(&format!("HbxLive.scoreboard.mmr={}\nHbxLive.scoreboard.names={}\nHbxLive.scoreboard.club-self={}\nHbxLive.scoreboard.club-all={}\nHbxLive.end=1\n",
            u8::from(self.scoreboard_mmr), u8::from(self.scoreboard_names), u8::from(self.club_tags == 1), u8::from(self.club_tags >= 2)));
        let text = compact(&text);
        // Other players' titles are the first thing to go when the file is full.
        if text.len() > MAX_FILE && !self.titles.shared.is_empty() {
            let mut smaller = self.clone();
            smaller.titles.shared.clear();
            return smaller.encode();
        }
        if text.len() > MAX_FILE { return Err("Live cosmetic settings exceed the runtime file limit".into()); }
        Ok(text)
    }
}
/// Longest settings file the installed getter accepts.
const MAX_FILE: usize = 16384;
/// Drops settings that are zero: the getter reads a missing key as "0". Values
/// that are text stay, whatever they say.
fn compact(text: &str) -> String {
    text.split_inclusive('\n').filter(|line| {
        let Some((key, value)) = line.trim_end().split_once('=') else { return true; };
        key.starts_with("HbxLive.decal-asset.") || key == "HbxLive.player-name" || !matches!(value, "0" | "-0")
    }).collect()
}
/// A colour channel for the game, without trailing zeros.
fn channel_text(value: f32) -> String {
    let text = format!("{value:.7}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}
fn preferences() -> PathBuf { crate::config::base_dir().join("live-cosmetics.json") }
fn values() -> Settings {
    let mut slot = SETTINGS.lock().unwrap_or_else(|e| e.into_inner());
    let settings = slot.get_or_insert_with(|| {
        let path = preferences();
        if !path.is_file() { return Settings::default(); }
        if let Some(settings) = fs::read(&path).ok().and_then(|b| serde_json::from_slice::<Settings>(&b).ok()).filter(|s| s.validate().is_ok()) { return settings; }
        let kept = path.with_extension("json.bad");
        match fs::rename(&path, &kept) {
            Ok(()) => tracing::warn!("Live Cosmetics settings could not be read, kept as {}", kept.display()),
            Err(error) => tracing::warn!("Live Cosmetics settings could not be read: {error}"),
        }
        Settings::default()
    });
    for path in settings.decal_assets.values_mut() { *path = qualified_decal_path(path); }
    settings.goal_explosion.rainbow = false;
    settings.boost.rainbow = false;
    settings.trail.rainbow = false;
    settings.flip_reset.rainbow = false;
    settings.clone()
}
pub fn snapshot() -> serde_json::Value {
    let running = hebnix_sdk::process::is_rocket_league_running();
    let paints: Vec<_> = super::painted_swap::item_paints().into_iter()
        .map(|(id, name, rgb)| serde_json::json!({"id": id, "name": name, "rgb": rgb})).collect();
    serde_json::json!({"settings": values(), "paints": paints, "bag_capturing": bag_capturing(), "rainbow_keys": RAINBOW_KEYS, "unpainted_keys": UNPAINTED_KEYS, "max_gradient_stops": MAX_GRADIENT_STOPS, "default_rainbow_speed": DEFAULT_RAINBOW_SPEED, "default_light_strength": DEFAULT_LIGHT_STRENGTH,
        "status": STATUS.lock().map(|s| s.clone()).unwrap_or_default(), "running": running,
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
    let warnings = WARNINGS.lock().map(|w| w.clone()).unwrap_or_default();
    let detail = if installed && !warnings.is_empty() { format!("{detail}. Needs attention: {}", warnings.join("; ")) } else { detail };
    let failed = detail.starts_with("Error:");
    let disabled = !enabled;
    let checking = detail.starts_with("Checking installed");
    let close = !installed && !checking && hebnix_sdk::process::is_rocket_league_running();
    serde_json::json!({"label": if detail.starts_with("Uninstalling") { "Uninstalling" } else if disabled && !failed { "Not installed" } else if failed { "Error" } else if installed { "Installed" } else if checking { "Checking" } else if close { "Close RL" } else { "Installing" },
        "enabled": !disabled,
        "progress": progress_bar().map(|(fraction, _)| (fraction.clamp(0., 1.) * 100.).round() as u32).unwrap_or(if installed { 100 } else { 0 }),
        "installing": !disabled && !failed && !installed && !close && !checking,
        "checking": checking,
        "colour": if failed { "danger" } else if installed && warnings.is_empty() { "success" } else if installed { "warning" } else if close { "danger" } else { "warning" },
        "warnings": warnings, "detail": detail})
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
pub fn qualified_decal_path(path: &str) -> String {
    let Some((root, tail)) = path.split_once('.') else { return path.into(); };
    let is_slot = |name: &str| name.to_ascii_lowercase().strip_prefix("hbx_decal")
        .filter(|s| s.len() == 3).and_then(|s| s.parse::<usize>().ok()).is_some_and(|n| (1..=128).contains(&n));
    // The on-disk export path starts with a content group, not the file root.
    // Keep those names distinct: duplicate roots collide in DynamicLoadObject.
    if root.to_ascii_lowercase().ends_with("_content") {
        let slot = &root[..root.len() - "_Content".len()];
        if is_slot(slot) { return format!("{slot}.{path}"); }
    }
    // Preserve already-qualified new paths and old preferences/aliases. Older
    // carriers require a fresh slot; changing their string cannot repair them.
    if is_slot(root) && !tail.contains('.') { return format!("{root}.{path}"); }
    path.into()
}
fn decal_lookup_paths(original: &str) -> Vec<String> {
    let Some((root, _)) = original.split_once('.') else { return vec![original.into()]; };
    vec![original.into(), format!("{root}.{original}"), format!("{root}_SF.{original}")]
}

/// A running game needs the new hook installed before it was launched.
pub fn require_live_decals(cooked: &Path) -> Result<(), String> {
    if !managed() || busy() { return Err("Install Live Cosmetics with Rocket League closed before patching decals live".into()); }
    lifecycle::require_installed(cooked)?;
    decal_slots::require(cooked)
}
pub fn reserve_decal_slot(cooked: &Path) -> Result<String, String> { decal_slots::reserve(cooked) }
pub fn refresh_ball(cooked: &Path, revision: String) -> Result<(), String> {
    let _write = SETTINGS_WRITE.lock().map_err(|e| e.to_string())?;
    let mut settings = values();
    settings.ball_texture = Some(revision);
    write_settings(cooked, settings)
}
pub fn refresh_boost_meter(cooked: &Path, revision: Option<String>) -> Result<(), String> {
    let _write = SETTINGS_WRITE.lock().map_err(|e| e.to_string())?;
    let mut settings = values();
    if settings.boost_meter_texture == revision { return Ok(()); }
    settings.boost_meter_texture = revision;
    write_settings(cooked, settings)
}
pub fn forget_ball_when_closed(cooked: &Path) -> Result<(), String> {
    if hebnix_sdk::process::is_rocket_league_running() { return Ok(()); }
    let _write = SETTINGS_WRITE.lock().map_err(|e| e.to_string())?;
    let mut settings = values();
    if settings.ball_texture.take().is_none() { return Ok(()); }
    write_settings(cooked, settings)
}

/// Publish only after the cooked revision is complete. The existing file poll
/// delivers this callback to both menu and match PlayerTick hooks.
pub fn refresh_decal(cooked: &Path, original: &str, revision: &str, product_id: &str) -> Result<(), String> {
    if !valid_decal_path(original) || !valid_decal_path(revision) { return Err("Invalid live decal asset path".into()); }
    let _write = SETTINGS_WRITE.lock().map_err(|e| e.to_string())?;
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
    write_settings(cooked, settings)
}
pub fn forget_decal(cooked: &Path, original: Option<&str>) -> Result<(), String> {
    // Live removal publishes a fresh clean revision. Keep that redirect until
    // the current process has replaced its already-loaded custom asset.
    if hebnix_sdk::process::is_rocket_league_running() { return Ok(()); }
    let _write = SETTINGS_WRITE.lock().map_err(|e| e.to_string())?;
    let mut settings = values();
    let before = settings.decal_assets.len();
    settings.decal_assets.retain(|key, _| original.is_some_and(|path| !key.eq_ignore_ascii_case(path)));
    if settings.decal_assets.len() == before { return Ok(()); }
    write_settings(cooked, settings)
}
pub fn vanity_image_on(kind: Vanity) -> bool {
    let s = values();
    match kind { Vanity::Banner => s.banner_texture.is_some(), Vanity::Border => s.border_texture.is_some() }
}
/// Installs or updates the in-game hooks now, or once Rocket League closes.
pub fn update_hooks() { lifecycle::reconcile_async(); }
pub fn has_live_decal(original: &str) -> bool {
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
/// checked from per-frame ticks, so this reads the cached settings in place
/// instead of cloning all of them like values() does
pub fn mod_enabled(id: &str) -> bool {
    if let Some(settings) = SETTINGS.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        return settings.game_mods.get(id).copied().unwrap_or(false);
    }
    values().game_mods.get(id).copied().unwrap_or(false)
}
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
/// The goals Heatseeker is blocked from scoring in. Read from the cached settings in place.
pub fn goal_block() -> super::goal_block::Block {
    let index = match SETTINGS.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        Some(settings) => settings.goal_block,
        None => values().goal_block,
    };
    super::goal_block::Block::from_index(index)
}
pub fn set_goal_block(cooked: &Path, block: super::goal_block::Block) -> Result<(), String> {
    let mut settings = values();
    settings.goal_block = block.index();
    update(cooked, settings)
}
pub fn goal_marker() -> bool {
    match SETTINGS.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        Some(settings) => settings.goal_marker,
        None => values().goal_marker,
    }
}
pub fn set_goal_marker(cooked: &Path, on: bool) -> Result<(), String> {
    let mut settings = values();
    settings.goal_marker = on;
    update(cooked, settings)
}
pub fn club_tags() -> u8 { values().club_tags }
pub fn set_club_tags(game: &Path, mode: u8) -> Result<(), String> {
    let mut s = values(); s.club_tags = mode.min(2);
    update(&game.join("TAGame/CookedPCConsole"), s)
}
pub fn scoreboard_options() -> (bool, bool) { let s = values(); (s.scoreboard_mmr, s.scoreboard_names) }
pub fn set_scoreboard(game: &Path, mmr: bool, names: bool) -> Result<(), String> {
    let mut s = values(); s.scoreboard_mmr = mmr; s.scoreboard_names = names;
    update(&game.join("TAGame/CookedPCConsole"), s)
}
/// What each preset's live colours were when it was last equipped.
#[derive(Default, Serialize, Deserialize)]
struct PresetColours {
    /// Primary and secondary from BakkesMod imports, for presets not equipped since.
    presets: std::collections::BTreeMap<String, [[u8; 3]; 2]>,
    /// The preset whose look is on now. Older files called it `applied`.
    #[serde(default, alias = "applied")]
    current: Option<String>,
    #[serde(default)]
    looks: std::collections::BTreeMap<String, Look>,
    /// The player's own look, from before an imported preset's colours went on.
    #[serde(default)]
    base: Option<Look>,
}
type Look = std::collections::BTreeMap<String, serde_json::Value>;
const LOOK_EXTRAS: [&str; 5] = ["headlights_strength", "taillights_strength", "underglow_strength", "underglow_pulse", "rainbow_speed"];
fn look(settings: &Settings) -> Look {
    let all = serde_json::to_value(settings).unwrap_or_default();
    settings.paints().iter().map(|(key, _)| *key).chain(LOOK_EXTRAS)
        .filter_map(|key| all.get(key).map(|value| (key.to_owned(), value.clone()))).collect()
}
fn with_look(settings: &Settings, look: &Look) -> Result<Settings, String> {
    let mut all = serde_json::to_value(settings).map_err(|e| e.to_string())?;
    for (key, value) in look { all[key.as_str()] = value.clone(); }
    let mut changed: Settings = serde_json::from_value(all).map_err(|e| e.to_string())?;
    changed.titles = settings.titles.clone();
    Ok(changed)
}
/// Saves the look of the preset being left and returns the one to put on, if it
/// differs. A preset never seen before keeps what is on.
fn switch_preset(store: &mut PresetColours, equipped: &str, now: &Settings) -> Option<Look> {
    if store.current.as_deref() == Some(equipped) { return None; }
    let on = look(now);
    let left = store.current.replace(equipped.to_owned());
    let left_import = left.as_ref().is_some_and(|name| store.presets.contains_key(name));
    if let Some(left) = left { store.looks.insert(left, on.clone()); }
    let target = if let Some(saved) = store.looks.get(equipped) {
        Some(saved.clone())
    } else if let Some(colours) = store.presets.get(equipped) {
        let base = store.base.get_or_insert_with(|| on.clone()).clone();
        let mut target = base;
        for (key, rgb) in ["primary", "secondary"].into_iter().zip(colours) {
            target.insert(key.to_owned(), serde_json::to_value(Paint { enabled: true, rgb: *rgb, ..Paint::default() }).ok()?);
        }
        Some(target)
    } else if left_import {
        store.base.take()
    } else {
        None
    };
    target.filter(|target| *target != on)
}
/// The import worker and the frame loop both rewrite the preset colours.
static PRESET_COLOURS: Mutex<()> = Mutex::new(());
fn preset_colours_path() -> PathBuf { crate::config::base_dir().join("state/live-cosmetics/preset-colours.json") }
fn read_preset_colours() -> PresetColours {
    fs::read(preset_colours_path()).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}
fn show_preset_colours(cooked: &Path, store: &mut PresetColours, equipped: &str) -> Result<bool, String> {
    let now = values();
    let Some(target) = switch_preset(store, equipped, &now) else { return Ok(false) };
    update(cooked, with_look(&now, &target)?)?;
    Ok(true)
}
fn write_preset_colours(store: &PresetColours) -> Result<(), String> {
    let path = preset_colours_path();
    fs::create_dir_all(path.parent().ok_or("Invalid preset colours path")?).map_err(|e| e.to_string())?;
    super::upk_history::replace(&path, &serde_json::to_vec_pretty(store).map_err(|e| e.to_string())?)
}
/// Gives an imported, now equipped preset its live colours, or none.
pub fn set_preset_colours(cooked: &Path, name: &str, colours: Option<([u8; 3], [u8; 3])>) -> Result<(), String> {
    let _lock = PRESET_COLOURS.lock().unwrap_or_else(|e| e.into_inner());
    let mut store = read_preset_colours();
    match colours {
        Some((primary, secondary)) => { store.presets.insert(name.to_owned(), [primary, secondary]); }
        None => { store.presets.remove(name); }
    }
    // The import wins over what this name looked like before.
    store.looks.remove(name);
    if store.current.as_deref() == Some(name) {
        store.current = None;
        if let Some(base) = store.base.take() { update(cooked, with_look(&values(), &base)?)?; }
    }
    show_preset_colours(cooked, &mut store, name)?;
    write_preset_colours(&store)
}
/// Drops a deleted preset's colours. They stay on until the next preset is equipped.
pub fn forget_preset_colours(name: &str) -> Result<(), String> {
    let _lock = PRESET_COLOURS.lock().unwrap_or_else(|e| e.into_inner());
    let mut store = read_preset_colours();
    store.presets.remove(name);
    store.looks.remove(name);
    if store.current.as_deref() == Some(name) { store.current = None; }
    write_preset_colours(&store)
}
/// Moves a renamed preset's colours to its new name.
/// shortcut: a rename made in game isn't seen, so the new name starts from what is on.
pub fn rename_preset_colours(old: &str, new: &str) -> Result<(), String> {
    let _lock = PRESET_COLOURS.lock().unwrap_or_else(|e| e.into_inner());
    let mut store = read_preset_colours();
    if let Some(colours) = store.presets.remove(old) { store.presets.insert(new.to_owned(), colours); }
    if let Some(look) = store.looks.remove(old) { store.looks.insert(new.to_owned(), look); }
    if store.current.as_deref() == Some(old) { store.current = Some(new.to_owned()); }
    write_preset_colours(&store)
}
/// Follows the preset equipped in game. Called every frame; checks once a second.
pub fn sync_preset_colours(cooked: &Path) {
    static CHECKED: Mutex<Option<(std::time::Instant, String)>> = Mutex::new(None);
    let Ok(mut checked) = CHECKED.lock() else { return };
    if checked.as_ref().is_some_and(|(at, _)| at.elapsed() < std::time::Duration::from_secs(1)) { return; }
    let Some(equipped) = crate::item_cleanup::delivery::live_loadout::equipped_preset() else {
        *checked = Some((std::time::Instant::now(), String::new()));
        return;
    };
    let changed = checked.as_ref().is_none_or(|(_, last)| *last != equipped);
    *checked = Some((std::time::Instant::now(), equipped.clone()));
    if !changed { return; }
    let _lock = PRESET_COLOURS.lock().unwrap_or_else(|e| e.into_inner());
    let mut store = read_preset_colours();
    match show_preset_colours(cooked, &mut store, &equipped).and_then(|_| write_preset_colours(&store)) {
        Ok(()) => {},
        Err(error) => warn("Preset colours", error),
    }
}
pub fn set_player_name(game: &Path, name: &str) -> Result<(), String> {
    let mut settings = values();
    let name: String = name.chars().take(crate::config::MAX_NAME_LENGTH).collect();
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
pub(super) fn strip_local_title(package: &super::upk_package::UpkPackage, installed: &[u8]) -> Option<Vec<u8>> {
    runtime::strip_local_title(package, installed)
}
pub(super) fn reveal_payload(package: &super::upk_package::UpkPackage, original: &[u8], live: bool) -> Result<Vec<u8>, String> {
    runtime::reveal_payload(package, original, live)
}
pub(super) fn strip_reveal(package: &super::upk_package::UpkPackage, installed: &[u8]) -> Option<Vec<u8>> {
    runtime::strip_reveal(package, installed)
}
pub(super) fn flag(package: &super::upk_package::UpkPackage, key: &str) -> Result<super::script_patch::Script, String> { runtime::flag(package, key) }
/// The string HbxLive.<key> holds in the game: "" without live features, "0" when the file lacks it.
pub(super) fn live_value(package: &super::upk_package::UpkPackage, key: &str) -> Result<super::script_patch::Script, String> { runtime::get(package, &format!("HbxLive.{key}")) }
/// `class'<class>'.default.<property>`
pub(super) fn default_value(package: &super::upk_package::UpkPackage, class: &str, property: &str) -> Result<super::script_patch::Script, String> { runtime::default_value(package, class, property) }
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
    let _write = SETTINGS_WRITE.lock().map_err(|e| e.to_string())?;
    // UI snapshots must not roll back assets published by another worker.
    let current = values();
    settings.ball_texture = current.ball_texture;
    settings.boost_meter_texture = current.boost_meter_texture;
    settings.banner_texture = current.banner_texture;
    settings.border_texture = current.border_texture;
    settings.decal_assets = current.decal_assets;
    settings.decal_aliases = current.decal_aliases;
    settings.decal_product_ids = current.decal_product_ids;
    settings.menu_view = current.menu_view;
    settings.friend_status = current.friend_status;
    settings.titles = current.titles;
    write_settings(cooked, settings)
}
pub fn menu_view() -> MenuView { values().menu_view }
pub fn set_menu_view(cooked: &Path, view: MenuView) -> Result<(), String> {
    let _write = SETTINGS_WRITE.lock().map_err(|e| e.to_string())?;
    let mut settings = values();
    if settings.menu_view == view { return Ok(()); }
    settings.menu_view = view;
    write_settings(cooked, settings)
}
pub fn friend_status() -> FriendStatus { values().friend_status }
pub fn set_friend_status(cooked: &Path, status: FriendStatus) -> Result<(), String> {
    let _write = SETTINGS_WRITE.lock().map_err(|e| e.to_string())?;
    let mut settings = values();
    let status = FriendStatus { enabled: status.enabled, menu: clean_status(&status.menu), game: clean_status(&status.game) };
    if settings.friend_status == status { return Ok(()); }
    settings.friend_status = status;
    write_settings(cooked, settings)
}
fn write_settings(cooked: &Path, mut settings: Settings) -> Result<(), String> {
    settings.goal_explosion.rainbow = false;
    settings.boost.rainbow = false;
    settings.trail.rainbow = false;
    settings.flip_reset.rainbow = false;
    settings.validate()?;
    for value in [&mut settings.alignment.camber, &mut settings.alignment.vertical, &mut settings.alignment.lateral] { *value = (*value * 2.).round() / 2.; }
    let bagged = &mut settings.bagged;
    for value in [&mut bagged.camber, &mut bagged.lateral, &mut bagged.front, &mut bagged.rear, &mut bagged.seconds] { *value = (*value * 2.).round() / 2.; }
    let text = settings.encode()?;
    let parent = cooked.parent().ok_or("Invalid game directory")?;
    if !cooked.is_dir() { return Err("Select the Rocket League installation first".into()); }
    fs::create_dir_all(crate::config::base_dir()).map_err(|e| e.to_string())?;
    super::upk_history::replace(&preferences(), &serde_json::to_vec_pretty(&settings).map_err(|e| e.to_string())?)?;
    super::upk_history::replace(&parent.join(FILE), text.as_bytes())?;
    *SETTINGS.lock().map_err(|e| e.to_string())? = Some(settings);
    Ok(())
}

pub const STATUS_HINT: &str = "Changes the text friends see under your name in Rocket League's friends list. Leave a box empty to keep the game's own text. In a match, {status} is replaced by the game's text, such as the mode and score.";
/// The friends list status settings, for both egui layouts. Returns the settings to save.
pub fn friend_status_controls(ui: &mut eframe::egui::Ui) -> Option<FriendStatus> {
    use eframe::egui;
    let saved = friend_status();
    let mut next = saved.clone();
    let mut done = false;
    ui.strong("Friends list status");
    ui.label(STATUS_HINT);
    if !managed() { ui.label("Turn on Live Cosmetics on the Dashboard to use this."); }
    done |= ui.checkbox(&mut next.enabled, "Use my own status").changed();
    for (label, value) in [("At the menu", &mut next.menu), ("In a match", &mut next.game)] {
        ui.label(label);
        let id = egui::Id::new(("friend_status", label));
        let mut draft: String = ui.data(|d| d.get_temp(id)).unwrap_or_else(|| value.clone());
        let response = ui.add(egui::TextEdit::singleline(&mut draft).char_limit(MAX_STATUS_LENGTH).desired_width(f32::INFINITY));
        if response.has_focus() {
            ui.data_mut(|d| d.insert_temp(id, draft));
        } else {
            ui.data_mut(|d| d.remove::<String>(id));
            if response.lost_focus() { *value = draft; done = true; }
        }
    }
    (done && next != saved).then_some(next)
}

pub const BAG_HINT: &str = "With Hebnix running, press your key or button in a menu or match to ease down to these settings, and again to return to the normal alignment above. Wheels stay on the ground while the body lowers and tilts.";
/// The Bagged Suspension settings, for both egui layouts. Returns whether anything changed.
pub fn bagged_controls(ui: &mut eframe::egui::Ui, bag: &mut Bagged) -> bool {
    use eframe::egui;
    let mut changed = false;
    ui.strong("Bagged Suspension");
    ui.label(BAG_HINT);
    changed |= ui.checkbox(&mut bag.enabled, "Enable Bagged Suspension").changed();
    for (label, value, min, max) in [("Bagged camber", &mut bag.camber, -30., 30.), ("Bagged track width", &mut bag.lateral, -15., 15.),
        ("Front drop", &mut bag.front, 0., BAG_MAX_DROP), ("Rear drop", &mut bag.rear, 0., BAG_MAX_DROP),
        ("Transition seconds", &mut bag.seconds, *BAG_SECONDS.start(), *BAG_SECONDS.end())] {
        changed |= ui.add(egui::Slider::new(value, min..=max).step_by(0.5).text(label)).changed();
    }
    ui.horizontal(|ui| {
        ui.label("Toggle");
        if bag_capturing() {
            ui.spinner();
            ui.label("Press a key or controller button...");
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
            return;
        }
        let pad = if bag.pad.is_empty() { String::new() } else { format!("Controller {}", bag.pad) };
        let bound = [bag.key.clone(), pad].into_iter().filter(|name| !name.is_empty()).collect::<Vec<_>>().join(" / ");
        if bound.is_empty() { ui.weak("None"); } else { ui.strong(bound); }
        if ui.button("Set key").clicked() { bag_capture_start(ui.ctx()); }
        if ui.add_enabled(!bag.key.is_empty() || !bag.pad.is_empty(), egui::Button::new("Clear")).clicked() {
            bag.key.clear();
            bag.pad.clear();
            changed = true;
        }
    });
    changed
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
            ui.separator();
            changed |= bagged_controls(ui, &mut settings.bagged);
        } else {
            changed |= colour_sections(ui, &mut settings, ColourPage::Items);
            changed |= colour_sections(ui, &mut settings, ColourPage::Heatseeker);
        }
        if !alignment {
            changed |= ui.checkbox(&mut settings.stadium.enabled, "Stadium team colours").changed();
            if settings.stadium.enabled {
                ui.horizontal(|ui| {
                    ui.label("Blue");
                    changed |= crate::colour_picker::button(ui, &mut settings.stadium.blue).changed();
                    ui.label("Orange");
                    changed |= crate::colour_picker::button(ui, &mut settings.stadium.orange).changed();
                });
            }
            changed |= ui.checkbox(&mut settings.hud.enabled, "HUD team colours").changed();
            if settings.hud.enabled {
                changed |= ui.checkbox(&mut settings.hud_matches_stadium, "Match stadium colours").changed();
                ui.add_enabled_ui(!settings.hud_matches_stadium, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Blue");
                        changed |= crate::colour_picker::button(ui, &mut settings.hud.blue).changed();
                        ui.label("Orange");
                        changed |= crate::colour_picker::button(ui, &mut settings.hud.orange).changed();
                    });
                });
            }
        }
    });
    if changed { if let Err(e) = update(cooked, settings) { status(e); } }
}


/// Headlights, taillights and underglow, for the classic layout.
pub fn render_car_lighting(ui: &mut eframe::egui::Ui, cooked: &Path) {
    let mut settings = values();
    let changed = ui.group(|ui| {
        ui.strong("Car Lighting");
        colour_sections(ui, &mut settings, ColourPage::Lighting)
    }).inner;
    if changed { if let Err(error) = update(cooked, settings) { status(error); } }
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
mod bagged_tests {
    use super::*;

    #[test]
    fn bags_only_lower_and_old_preferences_still_load() {
        let mut settings: Settings = serde_json::from_str("{}").unwrap();
        assert!(!settings.bagged.enabled);
        settings.bagged = Bagged { enabled: true, front: 10., rear: 0., ..Bagged::default() };
        let text = settings.encode().unwrap();
        assert!(text.contains("HbxLive.bag.enabled=1\n") && !text.contains("HbxLive.bag.active="));
        // The deeper end sets how far both travel.
        assert!(text.contains("HbxLive.bag.deep=10\n"));
        settings.bagged.front = -1.;
        assert!(settings.encode().is_err());
    }
}

#[cfg(test)]
mod preset_tests {
    use super::*;

    #[test]
    fn each_preset_gets_its_own_look_back() {
        let mut store = PresetColours::default();
        let plain = Settings::default();
        let mut red = plain.clone();
        red.primary = Paint { enabled: true, rgb: [255, 0, 0], ..Paint::default() };
        assert!(switch_preset(&mut store, "a", &red).is_none());
        // a new preset keeps what is on
        assert!(switch_preset(&mut store, "b", &red).is_none());
        let back = switch_preset(&mut store, "a", &plain).expect("a was red");
        assert_eq!(with_look(&plain, &back).unwrap().primary, red.primary);
    }
}
