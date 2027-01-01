//! Non-Steam shortcut support for RlLaunchMode::SteamShortcut (see
//! config.rs): finds the shortcuts in Steam's shortcuts.vdf so the setup
//! wizard can offer them. Steam and Epic dispatch stay in sys/windows.rs.

use std::path::{Path, PathBuf};

use crate::config::{RlLaunchCfg, RlLaunchMode};
use crate::rl_launch_setup::NoEacSetup;


/// a Steam non-Steam-shortcut found in shortcuts.vdf - offered in the setup
/// wizard so the user doesn't have to dig the numeric ID out by hand.
pub struct ShortcutCandidate {
    pub app_name: String,
    pub exe: String,
    pub rungameid: u64,
}

/// Steam's shortcut ID algorithm (reverse-engineered, used by every
/// third-party Steam shortcut tool): crc32(exe + appname), top bit forced
/// set, packed into the upper 32 bits of a 64-bit ID with a fixed
/// 0x02000000 suffix.
pub fn compute_shortcut_id(exe: &str, app_name: &str) -> u64 {
    let mut hasher = crc32fast::Hasher::new();
    hasher.update(exe.as_bytes());
    hasher.update(app_name.as_bytes());
    let top = (hasher.finalize() as u64) | 0x8000_0000;
    (top << 32) | 0x0200_0000
}

/// Steam's own install directory, from the same registry key Steam itself
/// writes on install (HKCU\Software\Valve\Steam, "SteamPath").
fn steam_install_dir() -> Option<PathBuf> {
    let key = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .open_subkey(r"Software\Valve\Steam")
        .ok()?;
    let path: String = key.get_value("SteamPath").ok()?;
    Some(PathBuf::from(path))
}

pub fn steam_executable() -> Option<PathBuf> {
    let registered = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .open_subkey(r"Software\Valve\Steam").ok()
        .and_then(|key| key.get_value::<String, _>("SteamExe").ok()).map(PathBuf::from);
    registered.filter(|path| path.is_file())
        .or_else(|| steam_install_dir().map(|path| path.join("steam.exe")).filter(|path| path.is_file()))
}

fn shortcuts_vdf_path() -> Option<PathBuf> {
    let userdata = steam_install_dir()?.join("userdata");
    let entries = std::fs::read_dir(&userdata).ok()?;
    for entry in entries.flatten() {
        let candidate = entry.path().join("config").join("shortcuts.vdf");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

// shortcuts.vdf is a simple untyped binary keyed map: each entry is a type
// byte (0x00 nested map, 0x01 string, 0x02 int32, 0x08 map-end) followed by
// a null-terminated key, then the value. No official spec, but this format
// is stable and widely relied on by other Steam shortcut tools.
fn parse_map(data: &[u8], mut i: usize) -> Option<(Vec<(String, VdfValue)>, usize)> {
    let mut entries = Vec::new();
    loop {
        let tag = *data.get(i)?;
        i += 1;
        if tag == 0x08 {
            return Some((entries, i));
        }
        let key_end = i + data[i..].iter().position(|b| *b == 0)?;
        let key = String::from_utf8_lossy(&data[i..key_end]).into_owned();
        i = key_end + 1;
        let value = match tag {
            0x00 => {
                let (nested, next) = parse_map(data, i)?;
                i = next;
                VdfValue::Map(nested)
            }
            0x01 => {
                let end = i + data[i..].iter().position(|b| *b == 0)?;
                let s = String::from_utf8_lossy(&data[i..end]).into_owned();
                i = end + 1;
                VdfValue::Str(s)
            }
            0x02 => {
                let bytes: [u8; 4] = data.get(i..i + 4)?.try_into().ok()?;
                i += 4;
                VdfValue::Int(i32::from_le_bytes(bytes))
            }
            _ => return None,
        };
        entries.push((key, value));
    }
}

enum VdfValue {
    Map(Vec<(String, VdfValue)>),
    Str(String),
    Int(i32),
}

struct ParsedShortcut {
    app_name: String,
    exe: String,
    rungameid: u64,
    launch_options: String,
}

/// every non-Steam shortcut, for the setup wizard to offer.
pub fn find_steam_shortcuts() -> Vec<ShortcutCandidate> {
    let Some(path) = shortcuts_vdf_path() else {
        return Vec::new();
    };
    let Ok(data) = std::fs::read(&path) else {
        return Vec::new();
    };
    parse_shortcuts(&data)
        .into_iter()
        .map(|shortcut| ShortcutCandidate {
            app_name: shortcut.app_name,
            exe: shortcut.exe,
            rungameid: shortcut.rungameid,
        })
        .collect()
}

fn parse_shortcuts(data: &[u8]) -> Vec<ParsedShortcut> {
    let Some((root, _)) = parse_map(data, 0) else {
        return Vec::new();
    };
    let Some((_, VdfValue::Map(shortcuts))) = root.into_iter().find(|(k, _)| k == "shortcuts")
    else {
        return Vec::new();
    };

    let mut candidates = Vec::new();
    for (_, entry) in shortcuts {
        let VdfValue::Map(fields) = entry else {
            continue;
        };
        let mut app_name = None;
        let mut exe = None;
        let mut appid = None;
        let mut launch_options = String::new();
        for (key, value) in &fields {
            match (key.to_ascii_lowercase().as_str(), value) {
                ("appname", VdfValue::Str(s)) => app_name = Some(s.clone()),
                ("exe", VdfValue::Str(s)) => exe = Some(s.clone()),
                ("appid", VdfValue::Int(id)) => appid = Some(*id),
                ("launchoptions", VdfValue::Str(s)) => launch_options = s.clone(),
                _ => {}
            }
        }
        let (Some(app_name), Some(exe)) = (app_name, exe) else {
            continue;
        };
        // Current Steam stores the shortcut's own ID; only shortcuts made by
        // old Steam versions lack it and use the CRC scheme.
        let rungameid = match appid {
            Some(id) => ((id as u32 as u64) << 32) | 0x0200_0000,
            None => compute_shortcut_id(&exe, &app_name),
        };
        candidates.push(ParsedShortcut {
            app_name,
            exe,
            rungameid,
            launch_options,
        });
    }
    candidates
}

const WRAPPER_FLAG: &str = "--rl-launch-wrapper";
const TARGET_FILE: &str = "rl-launch-target.txt";
const NO_EAC_FLAG: &str = "noeac-once";
const WRAPPER_LOG: &str = "rl-launch-wrapper.log";
const FLAG_MAX_AGE: std::time::Duration = std::time::Duration::from_secs(120);

fn state_dir() -> PathBuf {
    crate::config::base_dir().join("state")
}

fn unquote(text: &str) -> String {
    text.trim().trim_matches('"').to_string()
}

fn same_exe(a: &str, b: &Path) -> bool {
    fn norm(path: &Path) -> String {
        let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let text = resolved.to_string_lossy().replace('/', "\\");
        let trimmed = text.strip_prefix(r"\\?\").unwrap_or(&text).to_string();
        trimmed.to_ascii_lowercase()
    }
    let a = unquote(a);
    !a.is_empty() && norm(Path::new(&a)) == norm(b)
}

fn find_shortcut(id: &str) -> Option<ParsedShortcut> {
    let path = shortcuts_vdf_path()?;
    let data = std::fs::read(path).ok()?;
    parse_shortcuts(&data)
        .into_iter()
        .find(|shortcut| shortcut.rungameid.to_string() == id)
}

fn launch_options_with_wrapper(current: &str) -> String {
    let current = current.trim();
    if current.split_whitespace().any(|word| word == WRAPPER_FLAG) {
        current.to_string()
    } else if current.is_empty() {
        WRAPPER_FLAG.to_string()
    } else {
        format!("{WRAPPER_FLAG} {current}")
    }
}

/// None once the shortcut's Target is Hebnix (with the wrapper flag in its
/// Launch Options), otherwise the one-time setup the user has to put into the
/// shortcut's Steam Properties. Also remembers the launcher the shortcut
/// pointed at, so the wrapper can start it after the Target is switched.
pub fn missing_no_eac_setup(cfg: &RlLaunchCfg) -> Result<Option<NoEacSetup>, String> {
    if !cfg.without_eac || cfg.mode != RlLaunchMode::SteamShortcut {
        return Ok(None);
    }
    let current_exe = std::env::current_exe()
        .map_err(|error| format!("cannot locate the Hebnix executable: {error}"))?;
    let shortcut = find_shortcut(&cfg.steam_id);
    let shortcut_exe = shortcut.as_ref().map(|shortcut| shortcut.exe.clone());
    let options = shortcut
        .as_ref()
        .map(|shortcut| shortcut.launch_options.clone())
        .unwrap_or_default();
    let points_at_hebnix = shortcut_exe
        .as_deref()
        .is_some_and(|exe| same_exe(exe, &current_exe));
    let has_flag = options
        .split_whitespace()
        .any(|word| word == WRAPPER_FLAG);
    let launcher = if points_at_hebnix {
        unquote(&cfg.shortcut_exe)
    } else {
        shortcut_exe
            .as_deref()
            .map(unquote)
            .unwrap_or_else(|| unquote(&cfg.shortcut_exe))
    };
    if !launcher.is_empty() && !same_exe(&launcher, &current_exe) {
        let dir = state_dir();
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join(TARGET_FILE), launcher);
    }
    if points_at_hebnix && has_flag {
        return Ok(None);
    }
    Ok(Some(NoEacSetup {
        message: "One-time setup: in Steam, open the shortcut's Properties, set Target to the path below, and prepend --rl-launch-wrapper to its Launch Options (keep your other options).",
        fields: vec![
            ("Target".to_string(), current_exe.display().to_string()),
            ("Launch Options".to_string(), launch_options_with_wrapper(&options)),
        ],
    }))
}

fn flag_is_fresh(path: &Path) -> bool {
    let Ok(modified) = std::fs::metadata(path).and_then(|metadata| metadata.modified()) else {
        return false;
    };
    modified
        .elapsed()
        .is_ok_and(|age| age < FLAG_MAX_AGE)
}

/// Leaves (or clears) the one-time note the wrapper reads before the next
/// launch made through steam://rungameid.
pub fn set_no_eac_for_next_launch(cfg: &RlLaunchCfg, without_eac: bool) -> Result<(), String> {
    let flag = state_dir().join(NO_EAC_FLAG);
    if !without_eac {
        let _ = std::fs::remove_file(flag);
        return Ok(());
    }
    if let Some(setup) = missing_no_eac_setup(cfg)? {
        let details = setup
            .fields
            .iter()
            .map(|(label, value)| format!("{label}: {value}"))
            .collect::<Vec<_>>()
            .join(" | ");
        return Err(format!(
            "To launch without EAC, set up the shortcut once in Steam. {} {details}",
            setup.message
        ));
    }
    let dir = state_dir();
    std::fs::create_dir_all(&dir)
        .map_err(|error| format!("could not create the Hebnix state folder: {error}"))?;
    std::fs::write(&flag, "").map_err(|error| format!("could not ask for -noeac: {error}"))
}

pub fn is_wrapper_launch() -> bool {
    std::env::args_os().skip(1).any(|arg| arg == WRAPPER_FLAG)
}

fn wrapper_target() -> Result<PathBuf, String> {
    let from_file = std::fs::read_to_string(state_dir().join(TARGET_FILE))
        .ok()
        .map(|text| unquote(&text))
        .filter(|path| !path.is_empty());
    let target = from_file.or_else(|| {
        let base_dir = crate::config::base_dir();
        let cfg = crate::config::Config::load(&base_dir);
        let path = unquote(&cfg.rl_launch.shortcut_exe);
        (!path.is_empty()).then_some(path)
    });
    let Some(target) = target else {
        return Err("Rocket League's launch target is missing. Open Hebnix, go to Settings > Rocket League Launch Setup and enable Launch without EAC again.".to_string());
    };
    Ok(PathBuf::from(target))
}

/// Runs as `hebnix.exe --rl-launch-wrapper <shortcut launch options>`: starts
/// the real launcher with the shortcut's arguments, adding -noeac only when
/// Hebnix left a fresh flag for this launch.
pub fn run_wrapper() -> Result<(), String> {
    let args: Vec<std::ffi::OsString> = std::env::args_os()
        .skip(1)
        .filter(|arg| arg != WRAPPER_FLAG)
        .collect();
    let target = wrapper_target()?;
    let flag = state_dir().join(NO_EAC_FLAG);
    let add_no_eac = flag_is_fresh(&flag);
    if flag.exists() {
        let _ = std::fs::remove_file(&flag);
    }
    let mut command = std::process::Command::new(&target);
    command.args(&args);
    if let Some(dir) = target.parent() {
        command.current_dir(dir);
    }
    if add_no_eac {
        command.arg("-noeac");
    }
    command
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("could not start {}: {error}", target.display()))
}

pub fn report_wrapper_error(error: &str) {
    let dir = state_dir();
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(WRAPPER_LOG))
    {
        use std::io::Write;
        let _ = writeln!(file, "{error}");
    }
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, MB_ICONERROR, MB_OK, MB_SETFOREGROUND,
    };
    let text: Vec<u16> = error.encode_utf16().chain(std::iter::once(0)).collect();
    let caption: Vec<u16> = "Hebnix Rocket League launcher"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let _ = MessageBoxW(
            None::<HWND>,
            PCWSTR(text.as_ptr()),
            PCWSTR(caption.as_ptr()),
            MB_OK | MB_ICONERROR | MB_SETFOREGROUND,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shortcut_vdf(launch_options: &str) -> Vec<u8> {
        let mut data = Vec::new();
        data.push(0x00);
        data.extend_from_slice(b"shortcuts\0");
        data.push(0x00);
        data.extend_from_slice(b"0\0");
        data.push(0x02);
        data.extend_from_slice(b"appid\0");
        data.extend_from_slice(&4242u32.to_le_bytes());
        data.push(0x01);
        data.extend_from_slice(b"AppName\0");
        data.extend_from_slice(b"Rocket League\0");
        data.push(0x01);
        data.extend_from_slice(b"Exe\0");
        data.extend_from_slice(b"\"C:\\Rocket League.exe\"\0");
        data.push(0x01);
        data.extend_from_slice(b"LaunchOptions\0");
        data.extend_from_slice(launch_options.as_bytes());
        data.push(0);
        data.push(0x08);
        data.push(0x08);
        data.push(0x08);
        data
    }

    #[test]
    fn launch_options_are_read() {
        let parsed = parse_shortcuts(&shortcut_vdf("%command% --config=alt.json"));
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].rungameid, (4242u64 << 32) | 0x0200_0000);
        assert_eq!(parsed[0].launch_options, "%command% --config=alt.json");
    }

    #[test]
    fn wrapper_launch_options_are_prefixed_once() {
        assert_eq!(launch_options_with_wrapper(""), "--rl-launch-wrapper");
        assert_eq!(
            launch_options_with_wrapper("--config=alt.json"),
            "--rl-launch-wrapper --config=alt.json"
        );
        assert_eq!(
            launch_options_with_wrapper("  --rl-launch-wrapper --config=alt.json "),
            "--rl-launch-wrapper --config=alt.json"
        );
    }

    #[test]
    fn exe_paths_compare_case_insensitively() {
        assert!(same_exe("\"C:\\Hebnix Test\\Hebnix.exe\"", Path::new("c:/hebnix test/hebnix.exe")));
        assert!(!same_exe("", Path::new("C:/Hebnix/Hebnix.exe")));
        assert!(!flag_is_fresh(Path::new("C:/definitely-missing-hebnix-flag")));
    }
}
