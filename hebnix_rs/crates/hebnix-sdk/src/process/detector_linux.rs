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

/// DBE_Production/ under a Documents folder: the platform's own when known,
/// else whichever of Steam's and Epic's has the newest .save
pub fn save_data_dir_in(docs: &Path, platform: RlPlatform) -> PathBuf {
    match platform {
        RlPlatform::Steam => docs.join(SAVE_PATH_STEAM),
        RlPlatform::Epic => docs.join(SAVE_PATH_EPIC),
        RlPlatform::Unknown => [SAVE_PATH_STEAM, SAVE_PATH_EPIC]
            .into_iter()
            .map(|rel| docs.join(rel))
            .filter_map(|dir| Some((newest_save_time(&dir)?, dir)))
            .max_by_key(|(modified, _)| *modified)
            .map(|(_, dir)| dir)
            .unwrap_or_else(|| docs.join(SAVE_PATH_STEAM)),
    }
}

fn newest_save_time(dir: &Path) -> Option<std::time::SystemTime> {
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|entry| {
            entry
                .path()
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("save"))
        })
        .filter_map(|entry| entry.metadata().ok()?.modified().ok())
        .max()
}

/// full path to DBE_Production/ for the platform
pub fn get_save_data_path(platform: RlPlatform) -> PathBuf {
    if let Some(docs) = super::wine_prefix::rocket_league_documents_dir() {
        return save_data_dir_in(&docs, platform);
    }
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

/// name-only check for a running RocketLeague.exe. works even when the exe
/// path is unreadable (eac protects it), unlike find_rocket_league.
/// Cached for half a second: this walks all of /proc, and the app asks
/// several times per frame, which starved the UI thread (and with it the
/// plugin overlays) on desktops with many processes. Anything that must
/// know the game is closed right now uses `rocket_league_running_checked`.
pub fn is_rocket_league_running() -> bool {
    rocket_league_pid().is_some()
}

/// start time of a process in clock ticks since boot (/proc/<pid>/stat field 22).
/// A reused pid has a different one, so (pid, start time) identifies a process.
pub(crate) fn proc_start(pid: u32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // comm may contain spaces and parens: the numeric fields start after the last ')'
    stat.rsplit_once(')')?.1.split_whitespace().nth(19)?.parse().ok()
}

/// processes named like the game. /proc lists no threads at its top level.
fn game_pids() -> impl Iterator<Item = u32> {
    std::fs::read_dir("/proc").into_iter().flatten().flatten().filter_map(|entry| {
        let pid = entry.file_name().to_string_lossy().parse::<u32>().ok()?;
        let comm = std::fs::read_to_string(entry.path().join("comm")).ok()?;
        comm.to_lowercase().contains("rocketleague").then_some(pid)
    })
}

/// pid of the running RocketLeague process. A found pid is kept and only
/// re-checked by start time (one small read), so a running game costs no scan.
/// Without a game it walks /proc at most every 3s.
pub fn rocket_league_pid() -> Option<u32> {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    struct Cache {
        found: Option<(u32, u64)>,
        scanned: Option<Instant>,
    }
    static CACHE: Mutex<Cache> = Mutex::new(Cache { found: None, scanned: None });
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((pid, start)) = cache.found {
        if proc_start(pid) == Some(start) {
            return Some(pid);
        }
        cache.found = None;
    }
    if cache.scanned.is_some_and(|at| at.elapsed() < Duration::from_secs(3)) {
        return None;
    }
    cache.scanned = Some(Instant::now());
    cache.found = game_pids().next().and_then(|pid| Some((pid, proc_start(pid)?)));
    cache.found.map(|(pid, _)| pid)
}

/// Fallible name-only enumeration for operations that require confirmed closure.
/// An enumeration failure is unknown, never evidence that the game is closed.
pub fn rocket_league_running_checked() -> Result<bool, String> {
    // linux-port: walk /proc directly. RL runs under Wine/Proton, where comm
    // is the (truncated) exe name, e.g. "RocketLeague.ex".
    let entries =
        std::fs::read_dir("/proc").map_err(|e| format!("could not list processes: {e}"))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("could not list processes: {e}"))?;
        let name = entry.file_name();
        if !name.to_string_lossy().bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        // a process can exit between the listing and this read; that's not
        // a failure, it's just not running anymore
        let Ok(comm) = std::fs::read_to_string(entry.path().join("comm")) else {
            continue;
        };
        if comm.trim().to_lowercase().contains("rocketleague") {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The game's own exe. Under Wine/Proton /proc/PID/exe is the loader
/// (wine64-preloader), so fall back to the Windows path in argv[0], then to
/// the working directory, which Wine sets to the exe's folder.
fn game_exe_path(pid: u32, exe: Option<&Path>) -> Option<PathBuf> {
    let is_game = |path: &Path| {
        path.file_name()
            .is_some_and(|name| name.to_string_lossy().to_lowercase().contains("rocketleague"))
            && path.is_file()
    };
    if let Some(exe) = exe.filter(|exe| is_game(exe)) {
        return Some(exe.to_path_buf());
    }
    let proc_dir = PathBuf::from(format!("/proc/{pid}"));
    let cmdline = std::fs::read(proc_dir.join("cmdline")).ok()?;
    let argv0 = String::from_utf8_lossy(cmdline.split(|b| *b == 0).next()?).into_owned();
    if let Some(path) = wine_to_unix_path(&argv0, || wine_prefix_of(&proc_dir)) {
        if is_game(&path) {
            return Some(path);
        }
    }
    let cwd = std::fs::read_link(proc_dir.join("cwd")).ok()?;
    let name = argv0.rsplit(['\\', '/']).next().filter(|name| !name.is_empty())?;
    Some(cwd.join(name)).filter(|path| is_game(path))
}

/// `Z:\games\RL.exe` to `/games/RL.exe`; other drive letters go through the
/// prefix's dosdevices links. Unix paths pass through.
fn wine_to_unix_path(path: &str, prefix: impl FnOnce() -> Option<PathBuf>) -> Option<PathBuf> {
    if path.starts_with('/') {
        return Some(PathBuf::from(path));
    }
    let bytes = path.as_bytes();
    if bytes.len() < 3 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' {
        return None;
    }
    let rest = path[2..].replace('\\', "/");
    let rest = rest.trim_start_matches('/');
    let drive = bytes[0].to_ascii_lowercase();
    let root = if drive == b'z' {
        PathBuf::from("/")
    } else {
        prefix()?.join("dosdevices").join(format!("{}:", drive as char))
    };
    Some(root.join(rest))
}

fn wine_prefix_of(proc_dir: &Path) -> Option<PathBuf> {
    let environ = std::fs::read(proc_dir.join("environ")).ok()?;
    let vars: Vec<&[u8]> = environ.split(|b| *b == 0).collect();
    let get = |key: &str| {
        vars.iter().find_map(|var| {
            let var = std::str::from_utf8(var).ok()?;
            var.strip_prefix(key)?.strip_prefix('=').filter(|v| !v.is_empty()).map(PathBuf::from)
        })
    };
    get("WINEPREFIX").or_else(|| get("STEAM_COMPAT_DATA_PATH").map(|data| data.join("pfx")))
}

/// exe, install root and platform of the game running as `pid`
fn install_of(pid: u32) -> Option<(PathBuf, PathBuf, RlPlatform)> {
    let loader = std::fs::read_link(format!("/proc/{pid}/exe")).ok();
    let exe = game_exe_path(pid, loader.as_deref())?;
    let root = find_root_dir(&exe)?;
    let platform = detect_platform(&root);
    Some((exe, root, platform))
}

/// The running game's pid, exe, root and platform. Worked out once per process: the app
/// asks several times a second, and this used to read every process and thread each time.
fn running_install() -> Option<(u32, PathBuf, PathBuf, RlPlatform)> {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    type Found = Option<(u32, PathBuf, PathBuf, RlPlatform)>;
    static SEEN: Mutex<Option<(u32, u64, Instant, Found)>> = Mutex::new(None);
    let pid = rocket_league_pid()?;
    let start = proc_start(pid)?;
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((known, since, at, found)) = seen.as_ref() {
        // a failure is retried: the exe can be unreadable while the game starts
        if *known == pid && *since == start && (found.is_some() || at.elapsed() < Duration::from_secs(1)) {
            return found.clone();
        }
    }
    let of = |pid| install_of(pid).map(|(exe, root, platform)| (pid, exe, root, platform));
    let found = of(pid).or_else(|| game_pids().find_map(of));
    *seen = Some((pid, start, Instant::now(), found.clone()));
    found
}

/// find the running RL process + its info. None if not running or the exe
/// path isn't readable (eac), use is_rocket_league_running for plain liveness.
pub fn find_rocket_league() -> Option<RlProcessInfo> {
    let (pid, exe, root, platform) = running_install()?;
    // the game is often installed outside its prefix (Heroic, a games
    // drive), so the exe path alone can't say which prefix it runs in
    let save_path = super::wine_prefix::documents_dir_for_exe(&exe)
        .or_else(super::wine_prefix::rocket_league_documents_dir)
        .map(|docs| save_data_dir_in(&docs, platform))
        .unwrap_or_else(|| get_save_data_path(platform));

    Some(RlProcessInfo {
        pid,
        exe_path: exe,
        root_dir: root,
        platform,
        save_data_path: save_path,
    })
}

/// pid of the first process whose exe name contains `name` (case-insensitive).
/// Wine/Proton games show up under their Windows exe name, which the kernel
/// truncates to 15 bytes, so the full exe path's file name is checked too.
pub fn find_process(name: &str) -> Option<u32> {
    let needle = name.to_ascii_lowercase();
    let mut sys = System::new();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().with_exe(sysinfo::UpdateKind::OnlyIfNotSet).without_tasks(),
    );
    sys.processes()
        .iter()
        .find(|(_, process)| {
            process.thread_kind().is_none() && (process.name().to_string_lossy().to_lowercase().contains(&needle)
                || process
                    .exe()
                    .and_then(|exe| exe.file_name())
                    .is_some_and(|exe| exe.to_string_lossy().to_lowercase().contains(&needle)))
        })
        .map(|(pid, _)| pid.as_u32())
}

#[cfg(test)]
mod wine_path_tests {
    use super::*;

    #[test]
    fn z_drive_maps_to_root() {
        assert_eq!(
            wine_to_unix_path(r"Z:\mnt\game\Binaries\Win64\RocketLeague.exe", || None),
            Some(PathBuf::from("/mnt/game/Binaries/Win64/RocketLeague.exe"))
        );
    }

    #[test]
    fn other_drive_uses_prefix_dosdevices() {
        assert_eq!(
            wine_to_unix_path(r"C:\Games\RocketLeague.exe", || Some(PathBuf::from("/pfx"))),
            Some(PathBuf::from("/pfx/dosdevices/c:/Games/RocketLeague.exe"))
        );
        assert_eq!(wine_to_unix_path(r"C:\Games\RocketLeague.exe", || None), None);
    }

    #[test]
    fn unix_and_relative_paths() {
        assert_eq!(wine_to_unix_path("/a/RocketLeague.exe", || None), Some(PathBuf::from("/a/RocketLeague.exe")));
        assert_eq!(wine_to_unix_path("RocketLeague.exe", || None), None);
    }
}

#[cfg(test)]
mod install_tests {
    use super::*;
    use std::os::unix::process::CommandExt;

    #[test]
    fn reads_a_running_game_from_its_pid() {
        let root = std::env::temp_dir().join(format!("hebnix-install-{}", std::process::id()));
        let exe = root.join("Binaries/Win64/RocketLeague.exe");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::create_dir_all(root.join("TAGame")).unwrap();
        std::fs::write(&exe, b"").unwrap();
        // only argv[0] names the game, as under Wine. The process name stays "sleep", so a
        // Hebnix running on this machine does not think the game has started.
        let mut child = std::process::Command::new("sleep").arg0(&exe).arg("30").spawn().unwrap();

        // spawn returns a moment before the kernel has the new command line in place
        let found = (0..100).find_map(|_| {
            std::thread::sleep(std::time::Duration::from_millis(10));
            install_of(child.id())
        });

        child.kill().unwrap();
        child.wait().unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(found, Some((exe, root, RlPlatform::Unknown)));
        assert_eq!(install_of(std::process::id()), None);
    }
}
