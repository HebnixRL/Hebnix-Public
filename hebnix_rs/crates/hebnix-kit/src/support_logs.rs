//! "Copy logs for support": redacted copies of Rocket League's Launch.log and
//! hebnix.log, and watchdog.log when there is one, put on the clipboard as files.

use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use regex::Regex;

/// each secret's shape, and what it is replaced with ($1 keeps the label)
static SECRETS: LazyLock<Vec<(Regex, &str)>> = LazyLock::new(|| {
    [
        (r"(-AUTH_(?:LOGIN|PASSWORD)=)[^\s]+", "${1}[redacted]"),
        // JSON web tokens
        (r"eyJ[\w-]+(?:\.[\w-]+)+", "[redacted]"),
        // Headscale and Tailscale keys
        (r"\b(?:hs|ts)key-[\w-]+", "[redacted]"),
        (r#"(?i)(\b(?:authorization:\s*(?:bearer|basic)|bearer)\s+)[^\s"']+"#, "${1}[redacted]"),
        // name=value, name: value and "name": "value"
        (
            r#"(?i)([\w-]*(?:token|ticket|password|passwd|secret|signature|session_?id|api_?key|psysig)[\w-]*"?\s*[=:]\s*"?)[^\s"'&,;)<\[]+"#,
            "${1}[redacted]",
        ),
        // e-mail addresses
        (r"[\w.+-]+@[\w-]+(?:\.[\w-]+)*\.[A-Za-z]{2,}", "[redacted]"),
    ]
    .into_iter()
    .map(|(pattern, with)| (Regex::new(pattern).expect("a valid pattern"), with))
    .collect()
});

/// Takes login secrets out of a log. Account IDs and names stay: support needs them.
pub fn redact(text: &str) -> String {
    let mut text = text.to_string();
    for (secret, with) in SECRETS.iter() {
        text = secret.replace_all(&text, *with).into_owned();
    }
    text
}

/// Writes redacted copies of the logs that exist under `base_dir/cache/support-logs`.
/// Returns the copies and the names of the logs that could not be read.
pub fn write_copies(base_dir: &Path, sources: &[PathBuf]) -> Result<(Vec<PathBuf>, Vec<String>), String> {
    let folder = base_dir.join("cache/support-logs");
    std::fs::create_dir_all(&folder).map_err(|error| format!("cannot create {}: {error}", folder.display()))?;
    let (mut copies, mut missing) = (Vec::new(), Vec::new());
    for source in sources {
        let name = source.file_name().ok_or("a log path without a file name")?;
        // the game writes its log as bytes, not always UTF-8
        let Ok(bytes) = std::fs::read(source) else {
            missing.push(name.to_string_lossy().into_owned());
            continue;
        };
        let copy = folder.join(name);
        std::fs::write(&copy, redact(&String::from_utf8_lossy(&bytes)))
            .map_err(|error| format!("cannot write {}: {error}", copy.display()))?;
        copies.push(copy);
    }
    Ok((copies, missing))
}

/// Redacted copies of Launch.log, hebnix.log and watchdog.log, and the names of those not
/// found. watchdog.log only exists once Hebnix has been closed, so it is never missed.
pub fn collect(base_dir: &Path) -> Result<(Vec<PathBuf>, Vec<String>), String> {
    let launch_log = hebnix_sdk::utils::paths::documents_dir()
        .map(|documents| documents.join("My Games/Rocket League/TAGame/Logs/Launch.log"));
    let sources: Vec<PathBuf> = launch_log.into_iter().chain([base_dir.join("hebnix.log")])
        .chain(Some(base_dir.join("watchdog.log")).filter(|log| log.is_file())).collect();
    let (copies, missing) = write_copies(base_dir, &sources)?;
    if copies.is_empty() {
        return Err("no log files were found".into());
    }
    Ok((copies, missing))
}

/// Puts redacted copies of the logs on the clipboard as files. Returns what to tell the
/// user.
pub fn copy_to_clipboard(base_dir: &Path) -> Result<String, String> {
    // kept for the life of the app: the clipboard is served by whoever set it
    static CLIPBOARD: Mutex<Option<arboard::Clipboard>> = Mutex::new(None);
    let (copies, missing) = collect(base_dir)?;
    let mut clipboard = CLIPBOARD.lock().unwrap_or_else(|e| e.into_inner());
    if clipboard.is_none() {
        *clipboard = Some(arboard::Clipboard::new().map_err(|error| error.to_string())?);
    }
    let set = clipboard.as_mut().map(|clipboard| clipboard.set().file_list(&copies));
    if let Some(Err(error)) = set {
        return Err(format!("could not use the clipboard: {error}"));
    }
    let names: Vec<_> = copies.iter().filter_map(|copy| Some(copy.file_name()?.to_string_lossy().into_owned())).collect();
    let mut said = format!("Copied {}. Paste it into Discord.", names.join(" and "));
    if !missing.is_empty() {
        said.push_str(&format!(" Not found: {}.", missing.join(", ")));
    }
    Ok(said)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hides_the_game_login_on_the_command_line() {
        let out = redact("Init: Command line: -AUTH_LOGIN=unused -AUTH_PASSWORD=2eac70dcdfe440 -AUTH_TYPE=exchangecode -epicuserid=b83466ee");
        assert!(!out.contains("2eac70dcdfe440"), "{out}");
        assert!(out.contains("-AUTH_PASSWORD=[redacted]"), "{out}");
        assert!(out.contains("-AUTH_LOGIN=[redacted]"), "{out}");
        assert!(out.contains("-AUTH_TYPE=exchangecode -epicuserid=b83466ee"), "{out}");
    }

    #[test]
    fn hides_tokens_tickets_and_keys() {
        for (line, secret) in [
            ("PsyToken=abc123def", "abc123def"),
            (r#"{"access_token": "zzz.yyy-1", "expires": 5}"#, "zzz.yyy-1"),
            ("GET /x?SessionID=9abc-def&UserID=Epic|a1", "9abc-def"),
            ("https://cdn.example/f?Expires=1&Signature=Qm9ndXM%2B&x=1", "Qm9ndXM%2B"),
            ("Authorization: Bearer q1w2e3r4", "q1w2e3r4"),
            ("Authorization: basic dXNlcjpwYXNz", "dXNlcjpwYXNz"),
            ("AuthTicket: 14000000f00d", "14000000f00d"),
            ("password = hunter2", "hunter2"),
            ("api_key=sk_live_1", "sk_live_1"),
            ("joining with hskey-auth-kAbC123-def456", "kAbC123"),
            ("got eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.sig_part", "eyJzdWIiOiIxIn0"),
            ("mail me@example.com now", "me@example.com"),
        ] {
            let out = redact(line);
            assert!(!out.contains(secret), "{line} -> {out}");
            assert!(out.contains("[redacted]"), "{line} -> {out}");
        }
    }

    #[test]
    fn keeps_what_support_needs() {
        for line in [
            "[0012.34] Log: PlayerName=miku PlayerID=Epic|b83466eefee44400b5d6fa27a8aa95f7|0",
            "inventory: session token changed; delivery state reset old= new=2026/12/29 - 22:22:45",
            "[0001.00] Auth: token expired, logging in again",
            "Encryption: Product vaults: 0123456789abcdef",
            "connected to 34.120.1.2:7777 region=EU playlist=11",
        ] {
            assert_eq!(redact(line), line);
        }
    }

    #[test]
    fn copies_are_redacted_and_originals_untouched() {
        let dir = std::env::temp_dir().join(format!("hebnix-support-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("Launch.log");
        std::fs::write(&log, b"-AUTH_PASSWORD=secret1\n\xff broken utf8\n").unwrap();

        let (copies, missing) = write_copies(&dir, &[log.clone(), dir.join("hebnix.log")]).unwrap();

        assert_eq!(missing, vec!["hebnix.log".to_string()]);
        assert_eq!(copies, vec![dir.join("cache/support-logs/Launch.log")]);
        assert!(!std::fs::read_to_string(&copies[0]).unwrap().contains("secret1"));
        assert!(std::fs::read(&log).unwrap().starts_with(b"-AUTH_PASSWORD=secret1"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
