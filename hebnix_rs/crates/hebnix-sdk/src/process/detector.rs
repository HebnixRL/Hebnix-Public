//! RL process detection + steam/epic platform id (by files in the game dir).

use std::path::{Path, PathBuf};

use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};

use crate::utils::constants::{SAVE_PATH_EPIC, SAVE_PATH_STEAM};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RlPlatform {
    Steam,
    Epic,
    Unknown,
}

impl RlPlatform {
    pub fn as_str(&self) -> &'static str {
        match self {
            RlPlatform::Steam => "steam",
            RlPlatform::Epic => "epic",
            RlPlatform::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone)]
pub struct RlProcessInfo {
    pub pid: u32,
    pub exe_path: PathBuf,
    pub root_dir: PathBuf,
    pub platform: RlPlatform,
    pub save_data_path: PathBuf,
}

/// walk up from exe_path to the game root (the folder with Binaries/ and
/// Engine/ or TAGame/)
fn find_root_dir(exe_path: &Path) -> Option<PathBuf> {
    let mut current = exe_path.parent()?.to_path_buf();
    for _ in 0..10 {
        let bins = current.join("Binaries");
        let engine = current.join("Engine");
        let tagame = current.join("TAGame");
        if bins.is_dir() && (engine.is_dir() || tagame.is_dir()) {
            return Some(current);
        }
        match current.parent() {
            Some(parent) if parent != current => current = parent.to_path_buf(),
            _ => break,
        }
    }
    None
}

/// steam vs epic from the root dir: appinfo.vdf = steam, .egstore = epic, else
/// sniff the path for steamapps/steamlibrary or epic games.
pub fn detect_platform(root_dir: &Path) -> RlPlatform {
    if root_dir.join("appinfo.vdf").exists() {
        return RlPlatform::Steam;
    }
    if root_dir.join(".egstore").is_dir() {
        return RlPlatform::Epic;
    }
    let root_str = root_dir.to_string_lossy().to_lowercase();
    if root_str.contains("steamapps") || root_str.contains("steamlibrary") {
        return RlPlatform::Steam;
    }
    if root_str.contains("epic games") || root_str.contains("epicgames") {
        return RlPlatform::Epic;
    }
    RlPlatform::Unknown
}

fn documents_dir() -> PathBuf {
    crate::utils::paths::documents_dir().unwrap_or_else(|| PathBuf::from("Documents"))
}

/// full path to DBE_Production/ for the platform
pub fn get_save_data_path(platform: RlPlatform) -> PathBuf {
    let docs = documents_dir();
    match platform {
        RlPlatform::Steam => docs.join(SAVE_PATH_STEAM),
        RlPlatform::Epic => docs.join(SAVE_PATH_EPIC),
        RlPlatform::Unknown => {
            for rel in [SAVE_PATH_STEAM, SAVE_PATH_EPIC] {
                let candidate = docs.join(rel);
                if candidate.is_dir() {
                    return candidate;
                }
            }
            docs.join(SAVE_PATH_STEAM) // best guess
        }
    }
}

/// pids of every process whose exe name contains "rocketleague". reads the
/// toolhelp snapshot only, so no process gets opened. sysinfo opened a handle
/// to every process (the eac protected game too) on each call, and the callers
/// poll several times a second, which made the game stutter.
pub(super) fn rocket_league_pids() -> Vec<u32> {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    // every caller shares one snapshot per second. a snapshot walks every
    // process and page-faults heavily, and it ran several times a second even
    // while hebnix sat hidden in the tray.
    static CACHE: Mutex<Option<(Instant, Vec<u32>)>> = Mutex::new(None);
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, pids)) = cache.as_ref() {
        if at.elapsed() < Duration::from_secs(1) {
            return pids.clone();
        }
    }
    let pids = scan_rocket_league_pids();
    *cache = Some((Instant::now(), pids.clone()));
    pids
}

fn scan_rocket_league_pids() -> Vec<u32> {
    nt_scan_rocket_league_pids().unwrap_or_else(toolhelp_scan_rocket_league_pids)
}

#[link(name = "ntdll", kind = "raw-dylib")]
unsafe extern "system" {
    fn NtQuerySystemInformation(class: u32, info: *mut u8, len: u32, ret: *mut u32) -> i32;
}

/// the same pids from one system information call. the toolhelp snapshot below
/// copies every process first, which cost about 8ms per scan.
fn nt_scan_rocket_league_pids() -> Option<Vec<u32>> {
    use std::sync::Mutex;
    const SYSTEM_PROCESS_INFORMATION: u32 = 5;
    const LENGTH_MISMATCH: i32 = 0xC000_0004u32 as i32;
    const NEEDLE: &[u8] = b"rocketleague";
    static BUF: Mutex<Vec<u8>> = Mutex::new(Vec::new());
    let mut buf = BUF.lock().unwrap_or_else(|e| e.into_inner());
    if buf.is_empty() {
        buf.resize(512 * 1024, 0);
    }
    for _ in 0..4 {
        let mut needed = 0u32;
        let status = unsafe {
            NtQuerySystemInformation(SYSTEM_PROCESS_INFORMATION, buf.as_mut_ptr(), buf.len() as u32, &mut needed)
        };
        if status == LENGTH_MISMATCH {
            let len = needed as usize + 64 * 1024;
            buf.resize(len, 0);
            continue;
        }
        if status < 0 {
            return None;
        }
        // x64 SYSTEM_PROCESS_INFORMATION: next entry @0, ImageName @56 (length) and @64 (pointer
        // into this buffer), UniqueProcessId @80
        let range = buf.as_ptr() as usize..buf.as_ptr() as usize + buf.len();
        let mut pids = Vec::new();
        let mut offset = 0usize;
        loop {
            let entry = buf.get(offset..offset + 88)?;
            let next = u32::from_le_bytes(entry[0..4].try_into().ok()?) as usize;
            let name_len = u16::from_le_bytes(entry[56..58].try_into().ok()?) as usize / 2;
            let name_ptr = usize::from_le_bytes(entry[64..72].try_into().ok()?);
            let pid = usize::from_le_bytes(entry[80..88].try_into().ok()?) as u32;
            if name_len >= NEEDLE.len() && range.contains(&name_ptr) && name_ptr + name_len * 2 <= range.end {
                let name = unsafe { std::slice::from_raw_parts(name_ptr as *const u16, name_len) };
                let hit = name.windows(NEEDLE.len()).any(|w| {
                    w.iter().zip(NEEDLE).all(|(&c, &n)| c < 128 && (c as u8).to_ascii_lowercase() == n)
                });
                if hit {
                    pids.push(pid);
                }
            }
            if next == 0 {
                break;
            }
            offset += next;
        }
        return Some(pids);
    }
    None
}

fn toolhelp_scan_rocket_league_pids() -> Vec<u32> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    let mut pids = Vec::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return pids;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snap, &mut entry).is_ok() {
            loop {
                let end = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                if String::from_utf16_lossy(&entry.szExeFile[..end])
                    .to_lowercase()
                    .contains("rocketleague")
                {
                    pids.push(entry.th32ProcessID);
                }
                if Process32NextW(snap, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
    }
    pids
}

/// name-only check for a running RocketLeague.exe. works even when the exe
/// path is unreadable (eac protects it), unlike find_rocket_league.
///
/// ui code asks this many times per frame, so one snapshot answers every call
/// within 200ms. callers that need a fresh answer use rocket_league_running_checked.
pub fn is_rocket_league_running() -> bool {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static CACHE: Mutex<Option<(Instant, bool)>> = Mutex::new(None);
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, running)) = *cache {
        if at.elapsed() < Duration::from_millis(200) {
            return running;
        }
    }
    let running = !rocket_league_pids().is_empty();
    *cache = Some((Instant::now(), running));
    running
}

/// Fallible name-only enumeration for operations that require confirmed closure.
/// An enumeration failure is unknown, never evidence that the game is closed.
pub fn rocket_league_running_checked() -> Result<bool, String> {
    use windows::Win32::Foundation::{CloseHandle, ERROR_NO_MORE_FILES, GetLastError};
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    unsafe {
        let snapshot =
            CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).map_err(|e| e.to_string())?;
        let result = (|| {
            let mut entry = PROCESSENTRY32W {
                dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            Process32FirstW(snapshot, &mut entry).map_err(|e| e.to_string())?;
            loop {
                let end = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                if String::from_utf16_lossy(&entry.szExeFile[..end])
                    .eq_ignore_ascii_case("RocketLeague.exe")
                {
                    return Ok(true);
                }
                if let Err(e) = Process32NextW(snapshot, &mut entry) {
                    return if GetLastError() == ERROR_NO_MORE_FILES {
                        Ok(false)
                    } else {
                        Err(e.to_string())
                    };
                }
            }
        })();
        let _ = CloseHandle(snapshot);
        result
    }
}

/// find the running RL process + its info. None if not running or the exe
/// path isn't readable (eac), use is_rocket_league_running for plain liveness.
pub fn find_rocket_league() -> Option<RlProcessInfo> {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    // a pid's exe never changes, so the game is opened once per launch rather
    // than on every poll. an unreadable result is retried every few seconds.
    static CACHE: Mutex<Option<(u32, Option<RlProcessInfo>, Instant)>> = Mutex::new(None);
    let pids = rocket_league_pids();
    if pids.is_empty() {
        return None;
    }
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((pid, info, at)) = cache.as_ref() {
        if pids.contains(pid) && (info.is_some() || at.elapsed() < Duration::from_secs(5)) {
            return info.clone();
        }
    }
    let info = find_rocket_league_among(&pids);
    *cache = Some((info.as_ref().map_or(pids[0], |i| i.pid), info.clone(), Instant::now()));
    info
}

fn find_rocket_league_among(pids: &[u32]) -> Option<RlProcessInfo> {
    let wanted: Vec<sysinfo::Pid> = pids.iter().map(|&p| sysinfo::Pid::from_u32(p)).collect();
    let mut sys = System::new();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::Some(&wanted),
        true,
        ProcessRefreshKind::nothing().with_exe(sysinfo::UpdateKind::Always),
    );

    for (pid, proc_) in sys.processes() {
        let name = proc_.name().to_string_lossy().to_lowercase();
        if !name.contains("rocketleague") {
            continue;
        }
        let Some(exe) = proc_.exe() else {
            continue;
        };
        if !exe.exists() {
            continue;
        }
        let Some(root) = find_root_dir(exe) else {
            continue;
        };
        let platform = detect_platform(&root);
        let save_path = get_save_data_path(platform);

        return Some(RlProcessInfo {
            pid: pid.as_u32(),
            exe_path: exe.to_path_buf(),
            root_dir: root,
            platform,
            save_data_path: save_path,
        });
    }
    None
}

/// pid of the first process whose exe name contains `name` (case-insensitive).
pub fn find_process(name: &str) -> Option<u32> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    let needle = name.to_ascii_lowercase();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut result = None;
        if Process32FirstW(snap, &mut entry).is_ok() {
            loop {
                let exe = String::from_utf16_lossy(&entry.szExeFile);
                let exe = exe.trim_end_matches('\0').to_ascii_lowercase();
                if exe.contains(&needle) {
                    result = Some(entry.th32ProcessID);
                    break;
                }
                if Process32NextW(snap, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
        result
    }
}

/// whether `root` is a Rocket League install Hebnix can patch
pub fn is_game_root(root: &Path) -> bool {
    root.join("TAGame").join("CookedPCConsole").is_dir()
}

/// a Rocket League install found on disk without the game running: the Epic launcher's
/// manifest, then the default Epic folder, then every Steam library. None if there is none.
pub fn find_installed_game() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    let manifests = Path::new(r"C:\ProgramData\Epic\EpicGamesLauncher\Data\Manifests");
    if let Ok(entries) = std::fs::read_dir(manifests) {
        for entry in entries.flatten() {
            let Ok(text) = std::fs::read_to_string(entry.path()) else { continue };
            let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else { continue };
            let app = value.get("AppName").and_then(|v| v.as_str()).unwrap_or("");
            let name = value.get("DisplayName").and_then(|v| v.as_str()).unwrap_or("");
            if app == "Sugar" || name == "Rocket League" {
                if let Some(dir) = value.get("InstallLocation").and_then(|v| v.as_str()) {
                    candidates.push(PathBuf::from(dir));
                }
            }
        }
    }
    candidates.push(PathBuf::from(r"C:\Program Files\Epic Games\rocketleague"));
    for steam in [r"C:\Program Files (x86)\Steam", r"C:\Program Files\Steam"] {
        let steam = PathBuf::from(steam);
        let mut libraries = vec![steam.clone()];
        if let Ok(vdf) = std::fs::read_to_string(steam.join("steamapps").join("libraryfolders.vdf")) {
            for line in vdf.lines() {
                let parts: Vec<&str> = line.split('"').collect();
                if parts.len() >= 4 && parts[1] == "path" {
                    libraries.push(PathBuf::from(parts[3].replace("\\\\", "\\")));
                }
            }
        }
        candidates.extend(libraries.into_iter().map(|l| l.join("steamapps").join("common").join("rocketleague")));
    }
    candidates.into_iter().find(|c| is_game_root(c))
}

/// Force-kills every RocketLeague.exe at once, with no polite quit first. The pids come from
/// the same scan as `is_rocket_league_running`, so a game still starting up (EAC loading, no
/// window yet) is closed too. Ok once the kill commands succeeded; the caller polls for exit.
pub fn force_close_rocket_league() -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    let mut failure = None;
    // a fresh scan: the cached one can still say the game is closed right after it starts
    for pid in scan_rocket_league_pids() {
        let output = std::process::Command::new("taskkill")
            .args(["/F", "/PID", &pid.to_string()])
            .creation_flags(0x0800_0000)
            .output()?;
        if !output.status.success() {
            failure = Some(String::from_utf8_lossy(&output.stderr).trim().to_string());
        }
    }
    match failure {
        Some(error) => Err(std::io::Error::other(error)),
        None => Ok(()),
    }
}
