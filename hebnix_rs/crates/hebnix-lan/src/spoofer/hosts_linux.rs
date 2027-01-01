//! hosts file redirect, the game ignores any http proxy config. needs root -
//! callers go through `spoofer::run_privileged` (a one-shot pkexec call for
//! just this action) rather than expecting the whole process to already be
//! running elevated.

use std::path::{Path, PathBuf};

// our lines end with this so we can find them later
pub const MARK: &str = "# hebnix spoofer";

pub fn hosts_path() -> PathBuf {
    PathBuf::from("/etc/hosts")
}

/// a missing hosts file (some minimal installs and containers have none)
/// reads as empty, so redirects can recreate it instead of failing
fn read_hosts(path: &Path) -> std::io::Result<String> {
    match std::fs::read_to_string(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        result => result,
    }
}

fn line_for(host: &str) -> String {
    format!("127.0.0.1 {host} {MARK}")
}

/// Ensure exactly one Hebnix redirect per requested host. Leave the file
/// untouched when it already has the desired entries.
pub fn set_redirects(hosts: &[&str]) -> Result<(), String> {
    let path = hosts_path();
    let content = read_hosts(&path).map_err(|e| format!("cant read the hosts file: {e}"))?;
    if redirects_match(&content, hosts) {
        return Ok(());
    }

    let out = with_redirects(&content, hosts);
    write(&path, &out)?;
    let verified = std::fs::read_to_string(&path)
        .map_err(|e| format!("cant verify hosts redirects: {e}"))?;
    if !redirects_match(&verified, hosts) {
        return Err("Hebnix hosts redirects did not match the requested hosts".into());
    }
    Ok(())
}

/// true when /etc/hosts already redirects exactly `hosts`
pub fn redirects_current(hosts: &[&str]) -> bool {
    read_hosts(&hosts_path())
        .map(|content| redirects_match(&content, hosts))
        .unwrap_or(false)
}

fn redirects_match(content: &str, hosts: &[&str]) -> bool {
    let ours: Vec<&str> = content.lines().filter(|line| is_ours(line)).collect();
    ours.len() == hosts.len()
        && hosts.iter().all(|host| {
            ours.iter()
                .filter(|line| line.trim().eq_ignore_ascii_case(&line_for(host)))
                .count() == 1
        })
}

pub fn has_redirects() -> bool {
    read_hosts(&hosts_path())
        .map(|content| content.lines().any(is_ours))
        .unwrap_or(false)
}

/// drops our lines, whatever host they were for
pub fn clear() -> Result<(), String> {
    let path = hosts_path();
    let content = read_hosts(&path).map_err(|e| format!("cant read the hosts file: {e}"))?;

    if !content.lines().any(is_ours) {
        return Ok(());
    }

    let out = without_redirects(&content);
    write(&path, &out)?;
    let verified = std::fs::read_to_string(&path)
        .map_err(|e| format!("cant verify hosts cleanup: {e}"))?;
    if verified.lines().any(is_ours) {
        return Err("Hebnix redirects remain in the hosts file after cleanup".into());
    }
    Ok(())
}

fn is_ours(line: &str) -> bool {
    let Some((mapping, comment)) = line.rsplit_once('#') else { return false };
    let mut fields = mapping.split_whitespace();
    if fields.next() != Some("127.0.0.1") || fields.next().is_none() {
        return false;
    }
    matches!(comment.trim().to_ascii_lowercase().as_str(), "hebnix spoofer" | "hebnix")
}

fn without_redirects(content: &str) -> String {
    content
        .split_inclusive('\n')
        .filter(|line| !is_ours(line.trim_end_matches(['\r', '\n'])))
        .collect()
}

fn with_redirects(content: &str, hosts: &[&str]) -> String {
    let mut out = without_redirects(content);
    let newline = if content.contains("\r\n") { "\r\n" } else { "\n" };
    if !out.is_empty() && !out.ends_with('\n') {
        out.push_str(newline);
    }
    for host in hosts {
        out.push_str(&line_for(host));
        out.push_str(newline);
    }
    out
}

fn write(path: &Path, content: &str) -> Result<(), String> {
    std::fs::write(path, content).map_err(|e| {
        if e.kind() == std::io::ErrorKind::PermissionDenied {
            "the hosts file needs root, restart hebnix elevated".to_string()
        } else {
            format!("cant write the hosts file: {e}")
        }
    })
}

/// glibc's resolver doesn't cache by default, but systemd-resolved (the
/// common Arch setup with NetworkManager) does -- flush it if present.
/// Best-effort: silently does nothing if resolved isn't running.
///
/// Deliberately NOT called from set_redirects/clear above, even though
/// they used to do this internally: those two run inside the root-elevated
/// `run_privileged` one-shot helper, and flushing your own session's DNS
/// cache as root (rather than as yourself) can hit a stricter/different
/// polkit rule than the same request from your own active session -
/// caused a *second* unexpected auth prompt right after the hosts-file one
/// on at least one real setup. Callers call this separately, from the
/// normal (never-elevated) app process, after run_privileged succeeds.
pub fn flush_dns() {
    let _ = std::process::Command::new("resolvectl")
        .arg("flush-caches")
        .output();
}
