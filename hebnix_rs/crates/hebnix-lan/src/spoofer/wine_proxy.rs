//! The HTTP proxy setting inside Rocket League's Wine prefix.
//!
//! Windows Hebnix points the WinINet system proxy (HKCU Internet Settings) at
//! its HTTP proxy. Under Wine/Proton the same keys live in the prefix's
//! `user.reg`, and Wine's wininet/winhttp read them from there. A running
//! wineserver keeps the registry in memory and writes it back when it exits,
//! so `user.reg` is only edited while nothing runs in the prefix
//! (`hebnix_sdk::process::prefix_in_use`): the setting is applied before
//! Rocket League starts and restored after it has closed.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

const INTERNET_SETTINGS: &str = r"Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings";
const CONNECTIONS: &str =
    r"Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings\\Connections";

/// (registry key as written in user.reg, value name)
const VALUES: [(&str, &str); 4] = [
    (INTERNET_SETTINGS, "ProxyEnable"),
    (INTERNET_SETTINGS, "ProxyServer"),
    (INTERNET_SETTINGS, "ProxyOverride"),
    (CONNECTIONS, "DefaultConnectionSettings"),
];

/// what the four values held before Hebnix changed them: the raw user.reg
/// text after `"Name"=`, None when the value did not exist
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Backup {
    pub prefix: PathBuf,
    pub values: Vec<Option<String>>,
}

pub fn user_reg(prefix: &Path) -> PathBuf {
    prefix.join("user.reg")
}

/// the proxy server string Hebnix writes
pub fn proxy_server(host: &str, port: u16) -> String {
    format!("http={host}:{port};https={host}:{port}")
}

pub fn read_backup(prefix: &Path) -> Result<Backup, String> {
    let text = read(prefix)?;
    let values: Vec<_> = VALUES
        .iter()
        .map(|(key, name)| get_value(&text, key, name))
        .collect();
    // Hebnix's own proxy is never the original: an earlier run set it and its
    // backup was lost, so the setting to go back to is "no proxy"
    let values = if is_hebnix_setting(&values) { proxy_off() } else { values };
    Ok(Backup { prefix: prefix.to_path_buf(), values })
}

fn proxy_off() -> Vec<Option<String>> {
    vec![Some("dword:00000000".to_string()), None, None, None]
}

/// whether saved values are Hebnix's proxy rather than the user's own
fn is_hebnix_setting(values: &[Option<String>]) -> bool {
    values.get(1).and_then(Option::as_deref).is_some_and(|value| hebnix_port(value, super::PROXY_HOST).is_some())
}

/// the port of `"http=host:port;https=host:port"`, the setting Hebnix writes
fn hebnix_port(value: &str, host: &str) -> Option<u16> {
    let server = value.strip_prefix('"')?.strip_suffix('"')?;
    let port: u16 = server
        .strip_prefix(&format!("http={host}:"))?
        .split_once(';')?
        .0
        .parse()
        .ok()?;
    (server == proxy_server(host, port)).then_some(port)
}

/// points the prefix's proxy at `server`, bypassing it for local addresses
pub fn apply(prefix: &Path, server: &str) -> Result<(), String> {
    let values = [
        Some("dword:00000001".to_string()),
        Some(quote(server)),
        Some(quote("<local>")),
        Some(connection_settings(server, "<local>")),
    ];
    write_values(prefix, &values)
}

pub fn restore(backup: &Backup) -> Result<(), String> {
    if backup.values.len() != VALUES.len() {
        return Err("Malformed Wine proxy backup".into());
    }
    if is_hebnix_setting(&backup.values) {
        // older builds could save Hebnix's own proxy as the original
        return write_values(&backup.prefix, &proxy_off());
    }
    write_values(&backup.prefix, &backup.values)
}

/// the port of a Hebnix proxy setting (`proxy_server(host, port)`) in the
/// prefix, None when the prefix has no proxy or someone else's
pub fn applied_port(prefix: &Path, host: &str) -> Option<u16> {
    // the proxy monitor asks four times a second and user.reg is large, so it is only
    // read again when its time or size changed
    type Seen = (PathBuf, String, SystemTime, u64, Option<u16>);
    static SEEN: Mutex<Vec<Seen>> = Mutex::new(Vec::new());
    let meta = std::fs::metadata(user_reg(prefix)).ok()?;
    let (changed, size) = (meta.modified().ok()?, meta.len());
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let index = seen.iter().position(|(known, at, ..)| known == prefix && at == host);
    if let Some((.., when, length, port)) = index.map(|i| &seen[i]) {
        if *when == changed && *length == size {
            return *port;
        }
    }
    let text = read(prefix).ok()?;
    let port = get_value(&text, INTERNET_SETTINGS, "ProxyServer").and_then(|value| hebnix_port(&value, host));
    if let Some(i) = index {
        seen.swap_remove(i);
    }
    seen.push((prefix.to_path_buf(), host.to_string(), changed, size, port));
    port
}

fn read(prefix: &Path) -> Result<String, String> {
    let path = user_reg(prefix);
    std::fs::read_to_string(&path).map_err(|e| format!("Could not read {}: {e}", path.display()))
}

fn write_values(prefix: &Path, values: &[Option<String>]) -> Result<(), String> {
    let mut text = read(prefix)?;
    for ((key, name), value) in VALUES.iter().zip(values) {
        text = set_value(&text, key, name, value.as_deref());
    }
    let path = user_reg(prefix);
    let temporary = path.with_extension("reg.hebnix-tmp");
    std::fs::write(&temporary, text)
        .and_then(|()| {
            if let Ok(meta) = std::fs::metadata(&path) {
                let _ = std::fs::set_permissions(&temporary, meta.permissions());
            }
            std::fs::rename(&temporary, &path)
        })
        .map_err(|e| {
            let _ = std::fs::remove_file(&temporary);
            format!("Could not write {}: {e}", path.display())
        })
}

fn quote(value: &str) -> String {
    let mut quoted = String::from("\"");
    for character in value.chars() {
        if matches!(character, '"' | '\\') {
            quoted.push('\\');
        }
        quoted.push(character);
    }
    quoted.push('"');
    quoted
}

/// WinHTTP's DefaultConnectionSettings blob (what Wine's
/// WinHttpGetIEProxyConfigForCurrentUser reads): magic 0x46, a counter,
/// flags (PROXY_TYPE_DIRECT | PROXY_TYPE_PROXY), then the proxy and bypass
/// strings, each after its length
fn connection_settings(server: &str, bypass: &str) -> String {
    let mut blob = Vec::new();
    for dword in [0x46u32, 0, 3] {
        blob.extend_from_slice(&dword.to_le_bytes());
    }
    for text in [server, bypass] {
        blob.extend_from_slice(&(text.len() as u32).to_le_bytes());
        blob.extend_from_slice(text.as_bytes());
    }
    // no auto-config URL
    blob.extend_from_slice(&0u32.to_le_bytes());
    let bytes: Vec<String> = blob.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("hex:{}", bytes.join(","))
}

/// the line range [start, end) of a key's section (header line included,
/// trailing blank line excluded)
fn section(lines: &[&str], key: &str) -> Option<(usize, usize)> {
    let start = lines.iter().position(|line| {
        line.strip_prefix('[')
            .and_then(|rest| rest.split_once(']'))
            .is_some_and(|(name, _)| name.eq_ignore_ascii_case(key))
    })?;
    let end = lines[start + 1..]
        .iter()
        .position(|line| line.trim().is_empty() || line.starts_with('['))
        .map_or(lines.len(), |offset| start + 1 + offset);
    Some((start, end))
}

/// the value lines [start, end) of `name` inside a section; a value whose
/// line ends in `\` continues on the next line
fn value_lines(lines: &[&str], (start, end): (usize, usize), name: &str) -> Option<(usize, usize)> {
    let prefix = format!("{}=", quote(name));
    let first = (start + 1..end).find(|&index| {
        lines[index]
            .get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(&prefix))
    })?;
    let mut last = first;
    while last + 1 < end && lines[last].trim_end().ends_with('\\') {
        last += 1;
    }
    Some((first, last + 1))
}

fn get_value(text: &str, key: &str, name: &str) -> Option<String> {
    let lines: Vec<&str> = text.lines().collect();
    let range = section(&lines, key)?;
    let (first, end) = value_lines(&lines, range, name)?;
    let joined = lines[first..end].join("\n");
    Some(joined[quote(name).len() + 1..].to_string())
}

fn set_value(text: &str, key: &str, name: &str, value: Option<&str>) -> String {
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let borrowed: Vec<&str> = lines.iter().map(String::as_str).collect();
    let new_line = value.map(|value| format!("{}={value}", quote(name)));
    match section(&borrowed, key) {
        Some(range) => {
            let existing = value_lines(&borrowed, range, name);
            match (existing, new_line) {
                (Some((first, end)), Some(line)) => {
                    lines.splice(first..end, line.lines().map(str::to_string));
                }
                (Some((first, end)), None) => {
                    lines.drain(first..end);
                }
                (None, Some(line)) => {
                    // after the header and its optional #time line
                    let mut at = range.0 + 1;
                    if lines.get(at).is_some_and(|line| line.starts_with("#time=")) {
                        at += 1;
                    }
                    lines.splice(at..at, line.lines().map(str::to_string));
                }
                (None, None) => {}
            }
        }
        None => {
            let Some(line) = new_line else {
                return text.to_string();
            };
            let seconds = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_secs());
            while lines.last().is_some_and(|line| line.trim().is_empty()) {
                lines.pop();
            }
            lines.push(String::new());
            lines.push(format!("[{key}] {seconds}"));
            lines.extend(line.lines().map(str::to_string));
        }
    }
    let mut output = lines.join("\n");
    output.push('\n');
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn applied_port_reads_user_reg_again_only_after_it_changes() {
        let prefix = std::env::temp_dir().join(format!("hebnix-wineproxy-{}", std::process::id()));
        std::fs::create_dir_all(&prefix).unwrap();
        let reg = user_reg(&prefix);
        std::fs::write(&reg, "WINE REGISTRY Version 2\n").unwrap();
        apply(&prefix, &proxy_server("127.0.0.1", 1111)).unwrap();
        assert_eq!(applied_port(&prefix, "127.0.0.1"), Some(1111));

        // same size and time: taken as unchanged, so the file is not read
        let written = std::fs::metadata(&reg).unwrap().modified().unwrap();
        let other = std::fs::read_to_string(&reg).unwrap().replace("http=127.0.0.1:1111", "http=127.0.0.1:2222").replace("https=127.0.0.1:1111", "https=127.0.0.1:2222");
        std::fs::write(&reg, &other).unwrap();
        let file = std::fs::File::options().write(true).open(&reg).unwrap();
        file.set_modified(written).unwrap();
        assert_eq!(applied_port(&prefix, "127.0.0.1"), Some(1111));

        file.set_modified(written + std::time::Duration::from_secs(1)).unwrap();
        assert_eq!(applied_port(&prefix, "127.0.0.1"), Some(2222));
        std::fs::remove_dir_all(&prefix).unwrap();
    }
}
