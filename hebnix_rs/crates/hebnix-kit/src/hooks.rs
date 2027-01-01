//! calls the patcher makes up into modules above it. the app sets them once at startup.

use std::sync::OnceLock;

pub const PREVIEW_PORT: u16 = 47853;
pub const CLEANUP_WATCHDOG_ARG: &str = "--cleanup-watchdog";

pub static PREVIEW_WARM: OnceLock<fn()> = OnceLock::new();
pub static REPLACEMENT_RUNNING: OnceLock<fn(u32) -> bool> = OnceLock::new();
pub static WATCHDOG_READY: OnceLock<fn() -> bool> = OnceLock::new();
pub static WATCHDOG_SPAWN: OnceLock<fn() -> bool> = OnceLock::new();

/// the address the game downloads a map's preview from
pub fn preview_url(id: &str) -> String {
    format!("http://127.0.0.1:{PREVIEW_PORT}/p/{id}.png")
}

pub fn warm_previews() {
    if let Some(warm) = PREVIEW_WARM.get() {
        warm();
    }
}

pub fn replacement_is_running(parent_pid: u32) -> bool {
    REPLACEMENT_RUNNING.get().is_some_and(|running| running(parent_pid))
}

pub fn parent_pid() -> Option<u32> {
    let mut args = std::env::args();
    while let Some(argument) = args.next() {
        if argument == CLEANUP_WATCHDOG_ARG {
            return args.next()?.parse().ok();
        }
    }
    None
}

/// whether the cleanup watchdog child is still running
pub fn watchdog_ready() -> bool {
    WATCHDOG_READY.get().is_some_and(|ready| ready())
}

/// start the cleanup watchdog, false if it could not start
pub fn watchdog_spawn() -> bool {
    WATCHDOG_SPAWN.get().is_some_and(|spawn| spawn())
}
