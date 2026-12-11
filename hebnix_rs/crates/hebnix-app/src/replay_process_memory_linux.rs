//! Reading the Epic launcher's memory for a session token goes through Win32
//! process APIs and isn't ported, so `scan_memory` reports nothing found and
//! replay upload sign-in falls back to its own error messages on Linux.
//! Process lookup and start time are ported.

use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

fn snapshot() -> System {
    let mut sys = System::new();
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::everything());
    sys
}

pub fn started_at(pid: u32) -> Option<std::time::SystemTime> {
    let sys = snapshot();
    let secs = sys.process(Pid::from_u32(pid))?.start_time();
    std::time::UNIX_EPOCH.checked_add(std::time::Duration::from_secs(secs))
}

/// Wine/Proton processes show a kernel `comm` cut to 15 bytes (`RocketLeague.ex`),
/// so match the name without ".exe" against comm and the full cmdline.
pub fn find_process(name: &str) -> Option<u32> {
    let lower = name.to_ascii_lowercase();
    let needle = lower.strip_suffix(".exe").unwrap_or(&lower);
    snapshot()
        .processes()
        .iter()
        .find(|(_, p)| {
            // sysinfo lists threads too, and Wine threads share the game's
            // name; a thread's start time is not the game's
            p.thread_kind().is_none()
                && (p.name().to_string_lossy().to_lowercase().contains(needle)
                    || p.cmd()
                        .iter()
                        .any(|a| a.to_string_lossy().to_lowercase().contains(needle)))
        })
        .map(|(pid, _)| pid.as_u32())
}

pub fn scan_memory(_pid: u32, _needle: &[u8]) -> Vec<String> {
    Vec::new()
}
