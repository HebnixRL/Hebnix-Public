use std::path::{Path, PathBuf};

/// plugin id the workshop map loader caches its files under
pub const WORKSHOP_PLUGIN_ID: &str = "workshop_map_loader";

/// where imported banners sit, relative to the map cache
pub const LOCAL_BANNER_DIR: &str = "files/maps/local";

/// the newest banner image stored for a map, `<id>_<tag>.<ext>` in the
/// banner folder (a re-import with a new picture leaves the old one behind)
pub fn local_banner_file(cache_dir: &Path, id: &str) -> Option<PathBuf> {
    let prefix = format!("{id}_");
    std::fs::read_dir(cache_dir.join(LOCAL_BANNER_DIR))
        .ok()?
        .flatten()
        .filter(|entry| {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            name.starts_with(&prefix.to_ascii_lowercase())
                && [".png", ".jpg", ".webp", ".bmp"].iter().any(|ext| name.ends_with(ext))
        })
        .max_by_key(|entry| entry.metadata().and_then(|m| m.modified()).ok())
        .map(|entry| entry.path())
}

/// Convert the cooked-package identifier emitted by StatsAPI into the arena
/// name shown in Rocket League. The standard set comes from the supported arena
/// catalog; special/Labs identifiers are supplemented by RLBot's map enum.
pub fn display_map_name(internal: &str) -> String {
    let leaf = internal
        .rsplit(|character| character == '/' || character == char::from(92))
        .next()
        .unwrap_or(internal)
        .trim_end_matches(".upk");
    let mut key = leaf.to_ascii_lowercase();
    if key.starts_with("p_") {
        key.drain(..2);
        if !key.ends_with("_p") {
            key.push_str("_p");
        }
    }
    let known = match key.as_str() {
        "stadium_p" => "DFH Stadium",
        "stadium_day_p" => "DFH Stadium (Day)",
        "stadium_foggy_p" => "DFH Stadium (Stormy)",
        "stadium_winter_p" => "DFH Stadium (Snowy)",
        "eurostadium_p" => "Mannfield",
        "eurostadium_night_p" => "Mannfield (Night)",
        "eurostadium_dusk_p" => "Mannfield (Dusk)",
        "eurostadium_rainy_p" => "Mannfield (Stormy)",
        "eurostadium_snownight_p" => "Mannfield (Snowy)",
        "utopiastadium_p" => "Utopia Coliseum",
        "utopiastadium_dusk_p" => "Utopia Coliseum (Dusk)",
        "utopiastadium_snow_p" => "Utopia Coliseum (Snowy)",
        "utopiastadium_lux_p" => "Utopia Coliseum (Gilded)",
        "trainstation_p" => "Urban Central",
        "trainstation_night_p" => "Urban Central (Night)",
        "trainstation_dawn_p" => "Urban Central (Dawn)",
        "haunted_trainstation_p" => "Urban Central (Haunted)",
        "park_p" => "Beckwith Park",
        "park_night_p" => "Beckwith Park (Midnight)",
        "park_rainy_p" => "Beckwith Park (Stormy)",
        "park_snowy_p" => "Beckwith Park (Snowy)",
        "park_bman_p" => "Beckwith Park (Gotham Night)",
        "outlaw_p" => "Deadeye Canyon",
        "uf_night_p" => "Futura Garden (Night)",
        "uf_day_p" => "Futura Garden (Day)",
        "street_p" => "Sovereign Heights",
        "farm_p" => "Farmstead",
        "farm_night_p" => "Farmstead (Night)",
        "farm_grs_p" => "Farmstead (Pitched)",
        "farm_hw_p" => "Farmstead (Spooky)",
        "paname_dusk_p" => "Parc de Paris",
        "cs_p" => "Champions Field",
        "cs_day_p" => "Champions Field (Day)",
        "cs_hw_p" => "Rivals Arena",
        "bb_p" => "Champions Field (NFL)",
        "beach_p" => "Salty Shores",
        "beach_night_p" => "Salty Shores (Night)",
        "neotokyo_standard_p" => "Neo Tokyo",
        "neotokyo_p" => "Tokyo Underpass",
        "underwater_p" => "AquaDome",
        "underwater_grs_p" => "AquaDome (Salty Shallows)",
        "wasteland_s_p" => "Wasteland",
        "wasteland_night_s_p" => "Wasteland (Night)",
        "wasteland_p" => "Badlands",
        "wasteland_night_p" => "Badlands (Night)",
        "chn_stadium_p" => "Forbidden Temple",
        "chn_stadium_day_p" => "Forbidden Temple (Day)",
        "arc_standard_p" => "Starbase ARC",
        "arc_darc_p" => "Starbase ARC (Aftermath)",
        "arc_p" => "Arctagon",
        "music_p" => "Neon Fields",
        "woods_p" => "Drift Woods",
        "woods_night_p" => "Drift Woods (Night)",
        "mall_day_p" => "Boostfield Mall",
        "ff_dusk_p" => "Estadio Vida",
        "hoopsstadium_p" => "Dunk House",
        "shattershot_p" => "Core 707",
        "throwbackstadium_p" => "Throwback Stadium",
        "stadium_race_day_p" => "DFH Stadium (Circuit)",
        "labs_circlepillars_p" => "Pillars",
        "labs_cosmic_v4_p" => "Cosmic",
        "labs_doublegoal_v2_p" => "Double Goal",
        "labs_octagon_02_p" => "Octagon",
        "labs_underpass_p" => "Underpass",
        "labs_utopia_p" => "Utopia Retro",
        _ => return prettify_unknown_map(leaf),
    };
    known.to_string()
}

fn prettify_unknown_map(internal: &str) -> String {
    let value = internal
        .strip_suffix("_P")
        .or_else(|| internal.strip_suffix("_p"))
        .unwrap_or(internal)
        .replace('_', " ");
    value
        .split_whitespace()
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}
