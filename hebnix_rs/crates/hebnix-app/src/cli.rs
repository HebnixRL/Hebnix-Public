//! `hebnix <command>`: drives the running app from a terminal, see docs/cli.md.
//!
//! The app listens on a loopback port and writes it, with a random token, to
//! `<base dir>/cli.json`. A command line run reads that file, sends one request as
//! a line of JSON and prints the lines that come back.

use std::io::{BufRead, BufReader, Read, Write};
use std::process::Stdio;
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::time::{Duration, Instant};

use crossbeam_channel::Sender;
use hebnix_kit::messages::CliReply;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const ENDPOINT_FILE: &str = "cli.json";

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Request {
    /// A Console page command.
    Console { line: String },
    /// A message as the app's own pages send it.
    /// `page` picks between pages that take the same message.
    Action { message: Value, page: Option<String> },
    Status,
    /// A page's contents as JSON; without a page, the pages there are.
    State { page: Option<String>, arg: Option<String> },
    Show,
    Hide,
    Exit,
    SettingsGet { path: Option<String> },
    SettingsSet { path: String, value: String },
}

#[derive(Debug, PartialEq)]
pub enum Invocation {
    Help,
    Version,
    Send { request: Request, wait: Option<u64> },
}

/// Console commands, sent to the app as typed.
const CONSOLE: [&str; 18] = [
    "info", "server", "webview", "clear", "plugins", "plugin", "cvar", "quit", "restart",
    "repatch", "find", "spawn", "swap", "swaps", "unswap", "account", "open", "unlock",
];

pub const USAGE: &str = "\
Usage: hebnix <command> [--wait <seconds>]

Sends a command to the running Hebnix, starting it in the tray first if needed.

  status                                what is running and connected
  state [page]                          a page's contents as JSON, or the page names
  show | hide | exit                    the Hebnix window, or quit Hebnix
  logs [--copy]                         redacted Launch.log and hebnix.log: paths, or copy
  settings get [path]                   read a setting, such as settings.theme
  settings set <path> <value>           change a setting
  info | server | webview | clear       as on the Console page
  plugins list                          plugins and whether they are on
  plugin load|reload|unload <name>
  cvar <name> [value]
  quit | restart                        Rocket League
  repatch [all]
  find [category] <name|product id>     categories: bodies, wheels, skins, ...
  spawn <product id> [paint] [rarity]
  swap <category> <item> --replaces <item>
  swaps | unswap <number|all>
  account
  open game|config|plugins|logs
  action [--page <name>] <type> [json]  anything a Hebnix page can do

--wait keeps listening until that many seconds pass without a new line.
More in docs/cli.md.";

/// `None` when the arguments are not meant for the command line: no arguments, a
/// `hebnix://` link, or one of the flags Hebnix passes to itself.
pub fn parse(args: &[String]) -> Option<Result<Invocation, String>> {
    let mut args = args.to_vec();
    let mut wait = None;
    if let Some(at) = args.iter().position(|arg| arg == "--wait") {
        let Some(seconds) = args.get(at + 1).and_then(|arg| arg.parse().ok()) else {
            return Some(Err("--wait needs a number of seconds".into()));
        };
        wait = Some(seconds);
        args.drain(at..=at + 1);
    }
    let first = args.first()?.as_str();
    match first {
        "--help" | "-h" | "help" => return Some(Ok(Invocation::Help)),
        "--version" | "-V" => return Some(Ok(Invocation::Version)),
        _ => {}
    }
    // only a bare word is a command: links, paths, files and flags are not
    let bare = first.starts_with(|c: char| c.is_ascii_lowercase())
        && first.chars().all(|c| c.is_ascii_lowercase() || c == '-');
    if !bare {
        return None;
    }
    Some(request(&args).map(|request| Invocation::Send { request, wait }))
}

fn request(args: &[String]) -> Result<Request, String> {
    let rest: Vec<&str> = args[1..].iter().map(String::as_str).collect();
    Ok(match (args[0].as_str(), rest.as_slice()) {
        ("status", []) => Request::Status,
        ("state", []) => Request::State { page: None, arg: None },
        ("state", [page]) => Request::State { page: Some((*page).into()), arg: None },
        ("state", [page, arg]) => Request::State { page: Some((*page).into()), arg: Some((*arg).into()) },
        ("show", []) => Request::Show,
        ("hide", []) => Request::Hide,
        ("exit", []) => Request::Exit,
        ("logs", []) => Request::Console { line: "logs path".into() },
        ("logs", ["--copy"]) => Request::Console { line: "logs".into() },
        ("settings", ["get"]) => Request::SettingsGet { path: None },
        ("settings", ["get", path]) => Request::SettingsGet { path: Some((*path).into()) },
        ("settings", ["set", path, value]) => Request::SettingsSet {
            path: (*path).into(),
            value: (*value).into(),
        },
        ("settings", _) => return Err("Usage: settings get [path] | settings set <path> <value>".into()),
        ("action", ["--page", page, kind]) => action(kind, None, Some(page))?,
        ("action", ["--page", page, kind, json]) => action(kind, Some(json), Some(page))?,
        ("action", [kind]) => action(kind, None, None)?,
        ("action", [kind, json]) => action(kind, Some(json), None)?,
        ("action", _) => return Err("Usage: action [--page <name>] <type> [json]".into()),
        (command, _) if CONSOLE.contains(&command) || command == "lock" => {
            Request::Console { line: console_line(args) }
        }
        (command, _) => return Err(format!("Unknown command '{command}'. See hebnix --help")),
    })
}

fn action(kind: &str, json: Option<&str>, page: Option<&str>) -> Result<Request, String> {
    Ok(Request::Action { message: page_message(kind, json)?, page: page.map(str::to_string) })
}

/// the command as it would be typed on the Console page
fn console_line(args: &[String]) -> String {
    let quote_spaces = args[0] == "cvar";
    args.iter()
        .enumerate()
        .map(|(at, arg)| match arg.as_str() {
            // `>` would be a redirect in the shell
            "--replaces" if args[0] == "swap" => ">".to_string(),
            _ if quote_spaces && at > 1 && arg.contains(char::is_whitespace) => format!("\"{arg}\""),
            _ => arg.clone(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Actions with fields of their own, such as a dialog, take them at the top level;
/// the rest wrap the JSON in `action`.
fn page_message(kind: &str, json: Option<&str>) -> Result<Value, String> {
    let body = match json {
        Some(text) => Some(serde_json::from_str::<Value>(text).map_err(|e| format!("Not JSON: {e}"))?),
        None => None,
    };
    let top_level = matches!(kind, "dialog" | "about_link" | "panel_advanced" | "panel_select" | "select" | "nested");
    Ok(match body {
        None => json!({ "type": kind }),
        Some(Value::Object(mut fields)) if top_level => {
            fields.insert("type".into(), kind.into());
            Value::Object(fields)
        }
        Some(body) => json!({ "type": kind, "action": body }),
    })
}

#[derive(Debug)]
pub enum SendError {
    /// Nothing answers: no `cli.json`, or nothing listens on its port.
    NotRunning,
    Failed(String),
}

#[derive(Serialize, Deserialize)]
struct Endpoint {
    port: u16,
    token: String,
}

#[derive(Serialize, Deserialize)]
struct Envelope {
    token: String,
    request: Request,
    wait: Option<u64>,
}

/// one line of the reply
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Frame {
    Line(String),
    Done(bool),
    Refused(String),
}

/// a request is a command or one page message, never this large
const MAX_REQUEST: u64 = 1024 * 1024;

fn write_frame(stream: &mut TcpStream, frame: &Frame) -> std::io::Result<()> {
    let mut text = serde_json::to_string(frame)?;
    text.push('\n');
    stream.write_all(text.as_bytes())
}

/// only the user may read it: the token lets a caller drive Hebnix
fn write_endpoint(path: &Path, endpoint: &Endpoint) -> std::io::Result<()> {
    // removed first: the mode is only applied to a new file
    let _ = std::fs::remove_file(path);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)?.write_all(serde_json::to_string(endpoint)?.as_bytes())
}

/// Listens for command line runs. `handle` gets each request with the right token;
/// the connection stays open until a `CliReply::Done` or its sender is dropped.
pub fn serve(
    base_dir: &Path,
    handle: impl Fn(Request, Option<u64>, Sender<CliReply>) + Send + 'static,
) -> std::io::Result<()> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let token: String = rand::random::<[u8; 32]>().iter().map(|byte| format!("{byte:02x}")).collect();
    let endpoint = Endpoint { port: listener.local_addr()?.port(), token };
    write_endpoint(&base_dir.join(ENDPOINT_FILE), &endpoint)?;
    let token = endpoint.token;
    std::thread::Builder::new().name("cli".into()).spawn(move || {
        let handle = std::sync::Arc::new(std::sync::Mutex::new(handle));
        for stream in listener.incoming().flatten() {
            let (handle, token) = (handle.clone(), token.clone());
            std::thread::spawn(move || {
                if let Err(error) = answer(stream, &token, |request, wait, reply| {
                    if let Ok(handle) = handle.lock() {
                        handle(request, wait, reply);
                    }
                }) {
                    tracing::debug!("command line connection: {error}");
                }
            });
        }
    })?;
    Ok(())
}

fn answer(
    mut stream: TcpStream,
    token: &str,
    handle: impl FnOnce(Request, Option<u64>, Sender<CliReply>),
) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut text = String::new();
    BufReader::new((&stream).take(MAX_REQUEST)).read_line(&mut text)?;
    let envelope = match serde_json::from_str::<Envelope>(&text) {
        Ok(envelope) if envelope.token == token => envelope,
        Ok(_) => return write_frame(&mut stream, &Frame::Refused("wrong token".into())),
        Err(error) => {
            return write_frame(&mut stream, &Frame::Refused(format!("request not understood: {error}")));
        }
    };
    let (reply, replies) = crossbeam_channel::unbounded();
    handle(envelope.request, envelope.wait, reply);
    for message in replies {
        match message {
            CliReply::Line(line) => write_frame(&mut stream, &Frame::Line(line))?,
            CliReply::Done { ok } => return write_frame(&mut stream, &Frame::Done(ok)),
        }
    }
    Ok(())
}

/// Sends one request and gives each reply line to `line`. True if it went well.
pub fn send(
    base_dir: &Path,
    request: &Request,
    wait: Option<u64>,
    line: &mut dyn FnMut(&str),
) -> Result<bool, SendError> {
    let endpoint: Endpoint = std::fs::read(base_dir.join(ENDPOINT_FILE))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .ok_or(SendError::NotRunning)?;
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, endpoint.port));
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_secs(2))
        .map_err(|_| SendError::NotRunning)?;
    let failed = |error: std::io::Error| SendError::Failed(error.to_string());
    let mut text = serde_json::to_string(&Envelope { token: endpoint.token, request: request.clone(), wait })
        .map_err(|error| SendError::Failed(error.to_string()))?;
    text.push('\n');
    stream.write_all(text.as_bytes()).map_err(failed)?;
    for text in BufReader::new(stream).lines() {
        match serde_json::from_str(&text.map_err(failed)?) {
            Ok(Frame::Line(text)) => line(&text),
            Ok(Frame::Done(ok)) => return Ok(ok),
            Ok(Frame::Refused(why)) => return Err(SendError::Failed(why)),
            Err(error) => return Err(SendError::Failed(error.to_string())),
        }
    }
    Err(SendError::Failed("Hebnix closed the connection".into()))
}

fn walk<'a>(mut value: &'a mut Value, path: &str) -> Result<&'a mut Value, String> {
    for key in path.split('.') {
        value = value.get_mut(key).ok_or_else(|| format!("No setting '{path}'"))?;
    }
    Ok(value)
}

/// The value at a dotted path, such as `settings.theme`.
pub fn settings_get(config: &Value, path: Option<&str>) -> Result<String, String> {
    let mut config = config.clone();
    let value = match path {
        None => &mut config,
        Some(path) => walk(&mut config, path)?,
    };
    hide_secrets(value);
    serde_json::to_string_pretty(value).map_err(|error| error.to_string())
}

/// Keys stay out of dumps, which get pasted and read by tools. One asked for by
/// name is not a field of what was asked for, so it is still given.
fn hide_secrets(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            for (name, value) in fields {
                let secret = ["api_key", "token", "secret", "password"].iter().any(|part| name.contains(part));
                match value {
                    Value::String(text) if secret && !text.is_empty() => *text = "(hidden)".into(),
                    _ => hide_secrets(value),
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(hide_secrets),
        _ => {}
    }
}

/// Puts `raw` at a dotted path, keeping the type that is there.
pub fn settings_set(config: &mut Value, path: &str, raw: &str) -> Result<(), String> {
    let slot = walk(config, path)?;
    let parsed = serde_json::from_str::<Value>(raw).ok();
    let new = match &*slot {
        Value::String(_) => match parsed {
            Some(Value::String(text)) => Value::String(text),
            _ => Value::String(raw.to_string()),
        },
        Value::Null => parsed.unwrap_or_else(|| Value::String(raw.to_string())),
        old => parsed
            .filter(|new| std::mem::discriminant(new) == std::mem::discriminant(old))
            .ok_or_else(|| format!("'{raw}' is the wrong kind of value for {path}, which is {old}"))?,
    };
    *slot = new;
    Ok(())
}

/// Whether a console line says the command did not work.
pub fn is_failure(line: &str) -> bool {
    const SIGNS: [&str; 14] = [
        "Not available", "must be", "has not been registered", "Invalid cvar",
        "Usage:", "Error:", "failed:", "Failed:", "unrecognized", "Cannot ", "Close Rocket League",
        "still loading", "No account save", "No swap with that number",
    ];
    crate::ui::console::patch_error(line).is_some() || SIGNS.iter().any(|sign| line.contains(sign))
}

/// started by the command line: no window
pub fn tray_requested() -> bool {
    std::env::args().any(|arg| arg == "--tray")
}

/// starts Hebnix without a window, to take the command
fn start_app() -> std::io::Result<()> {
    // an AppImage's own path goes away with the process that mounted it
    let exe = std::env::var_os("APPIMAGE").map_or_else(std::env::current_exe, |path| Ok(path.into()))?;
    let mut command = std::process::Command::new(exe);
    command.arg("--tray").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // Ctrl-C in this terminal must not reach it
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    command.spawn().map(drop)
}

/// the Windows build has no console of its own
fn attach_console() {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

/// Does what the command line asked and returns the exit code.
pub fn run(invocation: Result<Invocation, String>) -> i32 {
    attach_console();
    let say = |line: &str| drop(writeln!(std::io::stdout(), "{line}"));
    let fail = |line: String| drop(writeln!(std::io::stderr(), "{line}"));
    let (request, wait) = match invocation {
        Ok(Invocation::Help) => {
            say(USAGE);
            return 0;
        }
        Ok(Invocation::Version) => {
            say(&format!("Hebnix {}", env!("CARGO_PKG_VERSION")));
            return 0;
        }
        Ok(Invocation::Send { request, wait }) => (request, wait),
        Err(error) => {
            fail(error);
            return 2;
        }
    };
    let base_dir = hebnix_kit::config::base_dir();
    // needs no app, and starting one would rotate away the log that is wanted
    let print_logs = || match hebnix_kit::support_logs::collect(&base_dir) {
        Ok((copies, _)) => {
            copies.iter().for_each(|copy| say(&copy.display().to_string()));
            0
        }
        Err(error) => {
            fail(format!("Error: {error}"));
            1
        }
    };
    if matches!(&request, Request::Console { line } if line == "logs path") {
        return print_logs();
    }
    let attempt = || send(&base_dir, &request, wait, &mut |line| say(line));
    let mut result = attempt();
    if matches!(result, Err(SendError::NotRunning)) {
        if request == Request::Exit {
            say("Hebnix is not running");
            return 0;
        }
        if matches!(&request, Request::Console { line } if line == "logs") {
            fail("Hebnix is not running, so nothing can hold the clipboard. Attach these files:".into());
            return print_logs();
        }
        fail("Starting Hebnix...".into());
        if let Err(error) = start_app() {
            fail(format!("Could not start Hebnix: {error}"));
            return 1;
        }
        let deadline = Instant::now() + Duration::from_secs(60);
        while matches!(result, Err(SendError::NotRunning)) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(500));
            result = attempt();
        }
    }
    match result {
        Ok(true) => 0,
        Ok(false) => 1,
        Err(SendError::NotRunning) => {
            fail("Hebnix did not answer. If an older Hebnix is running, quit it and try again.".into());
            1
        }
        Err(SendError::Failed(error)) => {
            fail(format!("Error: {error}"));
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("hebnix-cli-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn run(args: &[&str]) -> Option<Result<Invocation, String>> {
        parse(&args.iter().map(|arg| arg.to_string()).collect::<Vec<_>>())
    }

    fn sent(args: &[&str]) -> Request {
        match run(args) {
            Some(Ok(Invocation::Send { request, .. })) => request,
            other => panic!("{args:?} gave {other:?}"),
        }
    }

    fn console(args: &[&str]) -> String {
        match sent(args) {
            Request::Console { line } => line,
            other => panic!("{args:?} gave {other:?}"),
        }
    }

    #[test]
    fn leaves_the_apps_own_arguments_alone() {
        for args in [
            &[][..],
            &["hebnix://install/x"],
            &["--tray"],
            &["--safe-rendering"],
            &["--priv-action", "hosts"],
            &["--no-elevate"],
            &["/some/RocketLeague.exe"],
            &["Game.exe"],
        ] {
            assert_eq!(run(args), None, "{args:?}");
        }
    }

    #[test]
    fn console_commands_are_passed_through() {
        assert_eq!(console(&["info"]), "info");
        assert_eq!(console(&["find", "body", "Octane", "ZSR"]), "find body Octane ZSR");
        assert_eq!(console(&["plugin", "load", "Stadium TV"]), "plugin load Stadium TV");
        assert_eq!(console(&["cvar", "hud_text", "two words"]), "cvar hud_text \"two words\"");
        assert_eq!(console(&["logs"]), "logs path");
        assert_eq!(console(&["logs", "--copy"]), "logs");
    }

    #[test]
    fn swap_takes_replaces_instead_of_a_shell_redirect() {
        assert_eq!(
            console(&["swap", "body", "Octane", "--replaces", "Fennec"]),
            "swap body Octane > Fennec"
        );
    }

    #[test]
    fn app_commands_and_wait() {
        assert_eq!(sent(&["status"]), Request::Status);
        assert_eq!(sent(&["show"]), Request::Show);
        assert_eq!(sent(&["hide"]), Request::Hide);
        assert_eq!(sent(&["exit"]), Request::Exit);
        assert_eq!(sent(&["settings", "get"]), Request::SettingsGet { path: None });
        assert_eq!(
            sent(&["settings", "set", "settings.theme", "dark"]),
            Request::SettingsSet { path: "settings.theme".into(), value: "dark".into() }
        );
        for args in [&["--wait", "30", "repatch"][..], &["repatch", "--wait", "30"]] {
            assert_eq!(
                run(args),
                Some(Ok(Invocation::Send {
                    request: Request::Console { line: "repatch".into() },
                    wait: Some(30)
                }))
            );
        }
        assert_eq!(run(&["--help"]), Some(Ok(Invocation::Help)));
        assert_eq!(run(&["help"]), Some(Ok(Invocation::Help)));
        assert_eq!(run(&["--version"]), Some(Ok(Invocation::Version)));
    }

    #[test]
    fn actions_become_page_messages() {
        assert_eq!(
            sent(&["action", "manage", r#"{"type":"freeplay_reset"}"#]),
            Request::Action { message: json!({"type": "manage", "action": {"type": "freeplay_reset"}}), page: None }
        );
        assert_eq!(
            sent(&["action", "dev_patches"]),
            Request::Action { message: json!({"type": "dev_patches"}), page: None }
        );
        assert_eq!(
            sent(&["action", "--page", "boost", "dev_patches"]),
            Request::Action { message: json!({"type": "dev_patches"}), page: Some("boost".into()) }
        );
        assert_eq!(
            sent(&["action", "dialog", r#"{"id":"a","key":"b"}"#]),
            Request::Action { message: json!({"type": "dialog", "id": "a", "key": "b"}), page: None }
        );
    }

    #[test]
    fn state_names_a_page() {
        assert_eq!(sent(&["state"]), Request::State { page: None, arg: None });
        assert_eq!(sent(&["state", "plugins"]), Request::State { page: Some("plugins".into()), arg: None });
        assert_eq!(
            sent(&["state", "swapper", "bodies"]),
            Request::State { page: Some("swapper".into()), arg: Some("bodies".into()) }
        );
    }

    #[test]
    fn whole_settings_dumps_hide_api_keys() {
        let config = json!({"replay_upload": {"api_key": "s3cret", "fiftyfifty_api_key": "", "hotkey": "f5"}});
        for path in [None, Some("replay_upload")] {
            let shown = settings_get(&config, path).unwrap();
            assert!(!shown.contains("s3cret"), "{shown}");
            assert!(shown.contains("(hidden)") && shown.contains("f5"), "{shown}");
        }
        // asked for by name, it is given
        assert_eq!(settings_get(&config, Some("replay_upload.api_key")).unwrap(), "\"s3cret\"");
    }

    #[test]
    fn mistakes_are_reported() {
        for args in [
            &["inffo"][..],
            &["action"],
            &["action", "manage", "not json"],
            &["settings"],
            &["settings", "set", "settings.theme"],
            &["--wait", "soon", "info"],
        ] {
            assert!(matches!(run(args), Some(Err(_))), "{args:?}");
        }
    }

    #[test]
    fn a_request_and_its_replies_cross_the_socket() {
        let dir = test_dir("replies");
        serve(&dir, |request, wait, reply| {
            reply.send(CliReply::Line(format!("{request:?} {wait:?}"))).unwrap();
            reply.send(CliReply::Done { ok: false }).unwrap();
        })
        .unwrap();
        let mut lines = Vec::new();
        let ok = send(&dir, &Request::Status, Some(3), &mut |line| lines.push(line.to_string()));
        assert!(!ok.unwrap());
        assert_eq!(lines, ["Status Some(3)"]);
    }

    #[test]
    fn a_wrong_token_is_refused() {
        let dir = test_dir("token");
        let (called, calls) = crossbeam_channel::unbounded();
        serve(&dir, move |_, _, _| called.send(()).unwrap()).unwrap();
        let path = &dir.join("cli.json");
        let mut file: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        file["token"] = json!("guess");
        std::fs::write(&path, file.to_string()).unwrap();
        let result = send(&dir, &Request::Exit, None, &mut |_| {});
        assert!(matches!(result, Err(SendError::Failed(_))), "{result:?}");
        assert!(calls.try_recv().is_err());
    }

    #[test]
    fn nothing_listening_means_not_running() {
        let dir = test_dir("down");
        let result = send(&dir, &Request::Status, None, &mut |_| {});
        assert!(matches!(result, Err(SendError::NotRunning)), "{result:?}");
    }

    #[test]
    fn settings_keep_their_type() {
        let mut config = json!({"settings": {"theme": "dark", "start_in_tray": false, "fps": 60}});
        assert_eq!(settings_get(&config, Some("settings.theme")).unwrap(), "\"dark\"");
        settings_set(&mut config, "settings.theme", "neon").unwrap();
        settings_set(&mut config, "settings.start_in_tray", "true").unwrap();
        settings_set(&mut config, "settings.fps", "120").unwrap();
        assert_eq!(config, json!({"settings": {"theme": "neon", "start_in_tray": true, "fps": 120}}));
        assert!(settings_set(&mut config, "settings.fps", "fast").is_err());
        assert!(settings_set(&mut config, "settings.nope", "1").is_err());
        assert!(settings_get(&config, Some("nope")).is_err());
    }

    #[test]
    fn failure_lines_are_recognised() {
        for line in [
            "[Console] Usage: repatch [all]",
            "[Console] Error: plugin 'x' not found.",
            "[Console] Command 'x' unrecognized. Options: help",
            "[Console] Swap failed: no",
            "[Console] Close Rocket League before swapping.",
            "[Console] Cvar 'x' has not been registered by a plugin.",
            "[Console] Invalid cvar command: no value.",
            "[Swapper] Error: could not write",
        ] {
            assert!(is_failure(line), "{line}");
        }
        for line in ["[Console] 3 match(es)", "[Console] Spawned Fennec (product 1, paint 0)."] {
            assert!(!is_failure(line), "{line}");
        }
    }
}
