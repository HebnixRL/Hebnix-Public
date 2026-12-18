//! The game folder, the arenas in it, and Hebnix arena share codes.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::groups::Group;

/// The cooked package folder of a Rocket League install. Accepts the install folder itself,
/// `TAGame`, or `CookedPCConsole`.
pub fn cooked_dir(root: &Path) -> Option<PathBuf> {
    [root.join("TAGame").join("CookedPCConsole"), root.join("CookedPCConsole"), root.to_path_buf()]
        .into_iter()
        .find(|dir| dir.ends_with("CookedPCConsole") && dir.is_dir())
}

/// The install folder for a path the user picked inside it.
pub fn install_root(picked: &Path) -> PathBuf {
    let mut p = picked.to_path_buf();
    for _ in 0..2 {
        let name = p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        if (name == "cookedpcconsole" || name == "tagame") && p.parent().is_some() {
            p = p.parent().unwrap().to_path_buf();
        }
    }
    p
}

fn config_dir() -> Option<PathBuf> {
    if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
    }
}

/// Where the viewer remembers the folder the user chose.
fn settings_file() -> Option<PathBuf> {
    config_dir().map(|d| d.join("Hebnix").join("mapview.json"))
}

pub fn saved_path() -> Option<PathBuf> {
    let text = std::fs::read_to_string(settings_file()?).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    Some(PathBuf::from(v.get("rl_path")?.as_str()?))
}

pub fn save_path(path: &Path) {
    if let Some(file) = settings_file() {
        let _ = std::fs::create_dir_all(file.parent().unwrap());
        let _ = std::fs::write(file, serde_json::json!({ "rl_path": path }).to_string());
    }
}

/// The folder Hebnix itself is set to (`rl_path` in its config.toml).
fn hebnix_path() -> Option<PathBuf> {
    let text = std::fs::read_to_string(config_dir()?.join("Hebnix").join("config.toml")).ok()?;
    text.lines().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        (key.trim() == "rl_path").then(|| PathBuf::from(value.trim().trim_matches(['\'', '"'])))
    })
}

fn epic_path() -> Option<PathBuf> {
    let dir = Path::new(r"C:\ProgramData\Epic\EpicGamesLauncher\Data\Manifests");
    std::fs::read_dir(dir).ok()?.flatten().find_map(|entry| {
        let text = std::fs::read_to_string(entry.path()).ok()?;
        let v: serde_json::Value = serde_json::from_str(&text).ok()?;
        let app = v.get("AppName")?.as_str()?;
        let name = v.get("DisplayName").and_then(|n| n.as_str()).unwrap_or("");
        if app != "Sugar" && name != "Rocket League" {
            return None;
        }
        Some(PathBuf::from(v.get("InstallLocation")?.as_str()?))
    })
}

fn steam_paths() -> Vec<PathBuf> {
    let mut libraries = Vec::new();
    let roots: Vec<PathBuf> = if cfg!(windows) {
        vec![PathBuf::from(r"C:\Program Files (x86)\Steam"), PathBuf::from(r"C:\Program Files\Steam")]
    } else {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
        vec![home.join(".steam/steam"), home.join(".local/share/Steam")]
    };
    for root in roots {
        libraries.push(root.clone());
        if let Ok(vdf) = std::fs::read_to_string(root.join("steamapps").join("libraryfolders.vdf")) {
            for line in vdf.lines() {
                let parts: Vec<&str> = line.split('"').collect();
                if parts.len() >= 4 && parts[1] == "path" {
                    libraries.push(PathBuf::from(parts[3].replace("\\\\", "\\")));
                }
            }
        }
    }
    libraries.into_iter().map(|l| l.join("steamapps").join("common").join("rocketleague")).collect()
}

/// The folder to start with: the one chosen last time, Hebnix's, then Epic, then Steam.
pub fn detect() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = [saved_path(), hebnix_path(), epic_path()].into_iter().flatten().collect();
    candidates.push(PathBuf::from(r"C:\Program Files\Epic Games\rocketleague"));
    candidates.extend(steam_paths());
    candidates.into_iter().find(|c| cooked_dir(c).is_some())
}

// ---------- arenas ----------

const ARENA_NAMES: &[(&str, &str)] = &[
    ("Stadium_P", "DFH Stadium"),
    ("Stadium_Day_P", "DFH Stadium (Day)"),
    ("Stadium_Foggy_P", "DFH Stadium (Stormy)"),
    ("Stadium_Winter_P", "DFH Stadium (Snowy)"),
    ("Stadium_10A_P", "DFH Stadium (10th Anniversary)"),
    ("Stadium_Race_Day_P", "DFH Stadium (Circuit)"),
    ("EuroStadium_P", "Mannfield"),
    ("EuroStadium_Night_P", "Mannfield (Night)"),
    ("EuroStadium_Dusk_P", "Mannfield (Dusk)"),
    ("EuroStadium_Rainy_P", "Mannfield (Stormy)"),
    ("EuroStadium_SnowNight_P", "Mannfield (Snowy)"),
    ("UtopiaStadium_P", "Utopia Coliseum"),
    ("UtopiaStadium_Dusk_P", "Utopia Coliseum (Dusk)"),
    ("UtopiaStadium_Snow_P", "Utopia Coliseum (Snowy)"),
    ("UtopiaStadium_Lux_P", "Utopia Coliseum (Gilded)"),
    ("TrainStation_P", "Urban Central"),
    ("TrainStation_Night_P", "Urban Central (Night)"),
    ("TrainStation_Dawn_P", "Urban Central (Dawn)"),
    ("Haunted_TrainStation_P", "Urban Central (Haunted)"),
    ("Park_P", "Beckwith Park"),
    ("Park_Night_P", "Beckwith Park (Midnight)"),
    ("Park_Rainy_P", "Beckwith Park (Stormy)"),
    ("Park_Snowy_P", "Beckwith Park (Snowy)"),
    ("Park_Bman_P", "Beckwith Park (Gotham Night)"),
    ("Outlaw_P", "Deadeye Canyon"),
    ("Outlaw_Oasis_P", "Deadeye Canyon (Oasis)"),
    ("UF_Day_P", "Futura Garden (Day)"),
    ("UF_Night_P", "Futura Garden (Night)"),
    ("Street_P", "Sovereign Heights"),
    ("Farm_P", "Farmstead"),
    ("Farm_Night_P", "Farmstead (Night)"),
    ("Farm_GRS_P", "Farmstead (Pitched)"),
    ("Farm_HW_P", "Farmstead (Spooky)"),
    ("Paname_Dusk_P", "Parc de Paris"),
    ("CS_P", "Champions Field"),
    ("CS_Day_P", "Champions Field (Day)"),
    ("CS_HW_P", "Champions Field (Spooky)"),
    ("Beach_P", "Salty Shores"),
    ("Beach_Night_P", "Salty Shores (Night)"),
    ("Beach_Night_GRS_P", "Salty Shores (Salty Fest)"),
    ("NeoTokyo_Standard_P", "Neo Tokyo"),
    ("NeoTokyo_P", "Neo Tokyo (Original)"),
    ("NeoTokyo_Arcade_P", "Neo Tokyo (Arcade)"),
    ("NeoTokyo_Hax_P", "Neo Tokyo (Hacked)"),
    ("NeoTokyo_Toon_P", "Neo Tokyo (Comic)"),
    ("Underwater_P", "AquaDome"),
    ("Underwater_GRS_P", "AquaDome (Salty Shallows)"),
    ("Wasteland_P", "Wasteland (Original)"),
    ("Wasteland_S_P", "Wasteland"),
    ("Wasteland_Night_P", "Wasteland (Original, Night)"),
    ("Wasteland_Night_S_P", "Wasteland (Night)"),
    ("Wasteland_GRS_P", "Wasteland (Pitched)"),
    ("CHN_Stadium_P", "Forbidden Temple"),
    ("CHN_Stadium_Day_P", "Forbidden Temple (Day)"),
    ("FNI_Stadium_P", "Forbidden Temple (Fire & Ice)"),
    ("ARC_Standard_P", "Starbase ARC"),
    ("ARC_P", "Starbase ARC (Original)"),
    ("ARC_Darc_P", "Starbase ARC (Aftermath)"),
    ("Music_P", "Neon Fields"),
    ("Woods_P", "Drift Woods"),
    ("Woods_Night_P", "Drift Woods (Night)"),
    ("Mall_Day_P", "Boostfield Mall"),
    ("FF_Dusk_P", "Estadio Vida"),
    ("HoopsStadium_P", "Dunk House"),
    ("HoopsStreet_P", "The Block"),
    ("ShatterShot_P", "Core 707"),
    ("ThrowbackStadium_P", "Throwback Stadium"),
    ("ThrowbackHockey_P", "Throwback Stadium (Snowy)"),
    ("Swoosh_P", "Swoosh"),
    ("KO_Calavera_P", "Calavera"),
    ("KO_Carbon_P", "Carbon"),
    ("KO_Quadron_P", "Quadron"),
    ("BB_P", "Barricade"),
];

/// Same rule as Hebnix's `background_merger::arena_package_name`.
fn arena_package(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.ends_with("_p")
        && !n.starts_with("bg_")
        && !n.starts_with("menu_")
        && !n.starts_with("hbnx_")
        && !n.ends_with("_vfx_p")
        && !n.ends_with("_fx_p")
        && !n.contains("_art")
        && !n.contains("_oob")
        && !n.contains("_forest_p")
        && !n.contains("_signs")
}

pub fn display_name(id: &str) -> String {
    if let Some((_, name)) = ARENA_NAMES.iter().find(|(known, _)| known.eq_ignore_ascii_case(id)) {
        return (*name).to_string();
    }
    let base = id.strip_suffix("_P").or_else(|| id.strip_suffix("_p")).unwrap_or(id);
    let (base, labs) = match base.strip_prefix("Labs_").or_else(|| base.strip_prefix("labs_")) {
        Some(rest) => (rest, true),
        None => (base, false),
    };
    let name = base
        .split('_')
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut c = w.chars();
            c.next().map(|f| f.to_ascii_uppercase().to_string() + c.as_str()).unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ");
    if labs { format!("Rocket Labs: {name}") } else { name }
}

#[derive(serde::Serialize)]
pub struct Arena {
    pub id: String,
    pub name: String,
}

/// Every arena package in the cooked folder, by display name.
pub fn arenas(cooked: &Path) -> Vec<Arena> {
    let mut list: Vec<Arena> = std::fs::read_dir(cooked)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("upk")) {
                return None;
            }
            let stem = path.file_stem()?.to_string_lossy().into_owned();
            arena_package(&stem).then(|| Arena { name: display_name(&stem), id: stem })
        })
        .collect();
    list.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()));
    list
}

// ---------- share codes ----------

const SHARE_PREFIX: &str = "HBX1.";

/// A Hebnix arena change: optionally a complete map, plus a source map per scenery group.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Change {
    pub host: String,
    #[serde(default)]
    pub map: Option<String>,
    /// group id → source map
    #[serde(default)]
    pub background: BTreeMap<String, String>,
}

fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 128 && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// The code Hebnix's Arena Backgrounds "Import code" accepts.
pub fn share_code(change: &Change) -> String {
    use base64::Engine as _;
    let mut parts = vec![format!("h={}", change.host)];
    if let Some(map) = &change.map {
        parts.push(format!("x={map}"));
    }
    // Hebnix writes groups in its own order
    for group in Group::ALL {
        if let Some(source) = change.background.get(group.id()) {
            parts.push(format!("{}={source}", group.code()));
        }
    }
    let payload = parts.join(";");
    format!(
        "{SHARE_PREFIX}{}.{:08x}",
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(payload.as_bytes()),
        crc32(payload.as_bytes())
    )
}

pub fn parse_share_code(code: &str) -> Result<Change, String> {
    use base64::Engine as _;
    let code: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    let body = code
        .get(..SHARE_PREFIX.len())
        .filter(|p| p.eq_ignore_ascii_case(SHARE_PREFIX))
        .map(|_| &code[SHARE_PREFIX.len()..])
        .ok_or("That is not a Hebnix arena code. Codes start with HBX1.")?;
    let (data, check) = body.rsplit_once('.').ok_or("The code is incomplete.")?;
    let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(data)
        .ok()
        .and_then(|b| String::from_utf8(b).ok())
        .ok_or("The code is damaged.")?;
    if u32::from_str_radix(check, 16).ok() != Some(crc32(payload.as_bytes())) {
        return Err("The code is damaged or incomplete. Copy it again.".into());
    }
    let mut change = Change::default();
    for part in payload.split(';').filter(|p| !p.is_empty()) {
        let (key, value) = part.split_once('=').ok_or("The code is damaged.")?;
        match key {
            "h" if valid_name(value) => change.host = value.to_string(),
            "x" if valid_name(value) => change.map = Some(value.to_string()),
            _ => {
                let mut chars = key.chars();
                let group = chars.next().filter(|_| chars.next().is_none()).and_then(Group::from_code);
                if let Some(group) = group {
                    if !valid_name(value) {
                        return Err("The code names a custom background, which the viewer cannot show.".into());
                    }
                    change.background.insert(group.id().to_string(), value.to_string());
                }
            }
        }
    }
    if change.host.is_empty() {
        return Err("The code does not name an arena.".into());
    }
    Ok(change)
}

/// CRC-32 (IEEE), as `crc32fast::hash` computes it in Hebnix.
fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}
