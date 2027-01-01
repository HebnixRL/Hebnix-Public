//! Windows retires its old WebSocket recovery boot tasks here. Linux never
//! had boot tasks: older builds' leftover hosts redirects were cleared on the
//! next start, and the one-time WebSocket cleanup below finishes the job.
use std::path::{Path, PathBuf};

pub fn session_marker(base_dir: &Path) -> PathBuf {
    base_dir.join("state").join("proxy_session.dirty")
}

/// A durable migration, retried on the next launch if cleanup cannot finish.
/// Shared certificates are retained for HTTP. Older Linux builds redirected
/// hosts through /etc/hosts, so leftover Hebnix redirects are cleared once.
pub fn cleanup_websocket_once(base_dir: &Path) -> Result<(), String> {
    run_cleanup_once(base_dir, || cleanup_legacy_state(base_dir))
}

fn run_cleanup_once(
    base_dir: &Path,
    cleanup: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let complete = base_dir.join("state/websocket_cleanup_2.2.6.done");
    if complete.is_file() {
        return Ok(());
    }
    cleanup()?;
    std::fs::create_dir_all(complete.parent().unwrap()).map_err(|e| e.to_string())?;
    std::fs::write(
        complete,
        b"WebSocket bypass retired; Hebnix hosts redirects cleared",
    )
    .map_err(|e| e.to_string())
}

fn cleanup_legacy_state(base_dir: &Path) -> Result<(), String> {
    if crate::spoofer::hosts::has_redirects() {
        crate::spoofer::clear_hosts_privileged(base_dir)?;
    }
    if hebnix_sdk::process::is_rocket_league_running() {
        return Err(
            "WebSocket cache cleanup will run at the next Hebnix start with Rocket League closed."
                .into(),
        );
    }
    crate::winutil::clear_rocket_league_web_cache().map_err(|e| e.to_string())?;
    for path in [
        session_marker(base_dir),
        base_dir.join("rank_spoofer_frames.log"),
    ] {
        match std::fs::remove_file(path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(())
}
