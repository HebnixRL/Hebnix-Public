//! windows bits: single-instance mutex, run-at-startup registry, focus handoff,
//! minimize hook, killing RL.

use std::num::NonZeroIsize;
use std::sync::atomic::{AtomicBool, Ordering};

use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawWindowHandle,
    Win32WindowHandle, WindowHandle,
};
#[cfg(target_os = "windows")]
use windows::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, LRESULT, WPARAM,
};
#[cfg(target_os = "windows")]
use windows::Win32::System::Threading::{
    AttachThreadInput, CreateMutexW, GetCurrentProcessId, GetCurrentThreadId,
};
#[cfg(target_os = "windows")]
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, RegisterHotKey, UnregisterHotKey, VK_MENU,
    keybd_event,
};
#[cfg(target_os = "windows")]
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};

#[cfg(target_os = "windows")]
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, FindWindowW, GetForegroundWindow, GetWindowThreadProcessId,
    HWND_NOTOPMOST, HWND_TOPMOST, IsIconic, IsWindow, IsWindowVisible, PostMessageW,
    RegisterWindowMessageW, SW_RESTORE, SW_SHOW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SetForegroundWindow, SetWindowPos, ShowWindow, SwitchToThisWindow,
};
#[cfg(target_os = "windows")]
use windows::core::PCWSTR;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// grab the single-instance mutex. None if another instance already holds it.
/// handle is leaked on purpose for the process lifetime.
pub fn acquire_single_instance() -> Option<HANDLE> {
    let name = wide("Global\\hebnix_SingleInstanceMutex_v1");
    unsafe {
        let handle = CreateMutexW(None, false, PCWSTR(name.as_ptr()))
            .map_err(|error| tracing::error!(%error, "could not open the single-instance guard"))
            .ok()?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            tracing::warn!("another Hebnix instance is already running; this launch will exit without initializing graphics");
            let _ = windows::Win32::Foundation::CloseHandle(handle);
            return None;
        }
        Some(handle)
    }
}

/// Our main window, registered from eframe rather than searched by title.
/// FindWindowW can wait on same-process windows on other threads.
pub fn main_window_hwnd() -> Option<HWND> {
    crate::window_state::main_window()
}

/// Pin/unpin the main window over everything (incl. the game) without
/// activating it. A topmost Hebnix is only useful while Hebnix or Rocket
/// League owns the foreground; never let it cover an unrelated application.
pub fn set_main_window_topmost(topmost: bool) {
    let topmost =
        topmost && (foreground_window_is_ours() || hebnix_sdk::process::is_rocket_league_focused());
    if let Some(hwnd) = main_window_hwnd() {
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                Some(if topmost {
                    HWND_TOPMOST
                } else {
                    HWND_NOTOPMOST
                }),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }
}

/// a second instance calls this before exiting to surface the already-running
/// window, so launching twice isn't a silent no-op.
pub fn focus_existing_instance() {
    unsafe {
        let name = wide("Hebnix");
        if let Ok(hwnd) = FindWindowW(None, PCWSTR(name.as_ptr())) {
            // Let the running instance take the foreground, then ask it to show
            // itself through its own unhide path (tray state, visibility, focus).
            let _ = AllowSetForegroundWindow(ASFW_ANY);
            if PostMessageW(Some(hwnd), show_message(), WPARAM(0), LPARAM(0)).is_err() {
                if !IsWindowVisible(hwnd).as_bool() {
                    let _ = ShowWindow(hwnd, SW_SHOW);
                }
                let _ = SetForegroundWindow(hwnd);
            }
        }
    }
}

/// Registered message a second launch posts to the running instance's main window.
fn show_message() -> u32 {
    static MSG: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *MSG.get_or_init(|| {
        let name = wide("Hebnix_ShowMainWindow_v1");
        unsafe { RegisterWindowMessageW(PCWSTR(name.as_ptr())) }
    })
}

static SHOW_REQUESTED: AtomicBool = AtomicBool::new(false);

pub fn take_show_request() -> bool {
    SHOW_REQUESTED.swap(false, Ordering::Relaxed)
}

// focus handoff

static MAIN_HIDDEN: AtomicBool = AtomicBool::new(false);
static CAME_FROM_GAME: AtomicBool = AtomicBool::new(false);

fn window_is_ours(hwnd: HWND) -> bool {
    unsafe {
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        pid == GetCurrentProcessId()
    }
}

pub fn foreground_window_is_ours() -> bool {
    unsafe {
        let hwnd = GetForegroundWindow();
        !hwnd.is_invalid() && window_is_ours(hwnd)
    }
}

pub fn main_window_hidden() -> bool {
    MAIN_HIDDEN.load(Ordering::Relaxed)
}

struct DialogParent(HWND);

impl HasWindowHandle for DialogParent {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let hwnd = NonZeroIsize::new(self.0.0 as isize).ok_or(HandleError::Unavailable)?;
        let handle = Win32WindowHandle::new(hwnd);
        Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::Win32(handle)) })
    }
}

impl HasDisplayHandle for DialogParent {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        Ok(DisplayHandle::windows())
    }
}

pub fn parent_file_dialog(dialog: rfd::FileDialog) -> rfd::FileDialog {
    main_window_hwnd()
        .map(|hwnd| dialog.clone().set_parent(&DialogParent(hwnd)))
        .unwrap_or(dialog)
}

pub fn parent_message_dialog(dialog: rfd::MessageDialog) -> rfd::MessageDialog {
    main_window_hwnd()
        .map(|hwnd| dialog.clone().set_parent(&DialogParent(hwnd)))
        .unwrap_or(dialog)
}

fn focus_window(hwnd: HWND) -> bool {
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() {
            return false;
        }
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        if SetForegroundWindow(hwnd).as_bool() {
            return true;
        }
        // Windows only lets the process that got the last input event take the foreground,
        // and pad presses don't count. A tap of Alt is an input event from us, which is why
        // this works right after you click the panel and breaks once you click into the game.
        keybd_event(VK_MENU.0 as u8, 0, KEYBD_EVENT_FLAGS(0), 0);
        keybd_event(VK_MENU.0 as u8, 0, KEYEVENTF_KEYUP, 0);
        if SetForegroundWindow(hwnd).as_bool() {
            return true;
        }
        // a pad press isn't input Windows counts, so the lock above refuses. Sharing the
        // foreground thread's input state lifts it for this one call.
        let foreground_thread = GetWindowThreadProcessId(GetForegroundWindow(), None);
        let own_thread = GetCurrentThreadId();
        if foreground_thread != 0
            && foreground_thread != own_thread
            && AttachThreadInput(own_thread, foreground_thread, true).as_bool()
        {
            let focused = SetForegroundWindow(hwnd).as_bool();
            let _ = AttachThreadInput(own_thread, foreground_thread, false);
            if focused {
                return true;
            }
        }
        SwitchToThisWindow(hwnd, true); // alt-tab's path
        GetForegroundWindow() == hwnd
    }
}

/// note which program we came from. ours doesnt count, the monitor calls this
/// on its tick so it tracks whatever you were last actually in.
pub fn note_foreground() {
    if foreground_window_is_ours() {
        return;
    }
    CAME_FROM_GAME.store(
        hebnix_sdk::process::is_rocket_league_focused(),
        Ordering::Relaxed,
    );
}

/// hand the foreground back, but only when the game is what we came from.
pub fn restore_foreground() -> bool {
    // alt-tabbed off and hid it from there, whoever holds focus keeps it
    if !foreground_window_is_ours() {
        return false;
    }
    if !CAME_FROM_GAME.swap(false, Ordering::Relaxed) {
        return false; // one shot
    }
    let Some(hwnd) = hebnix_sdk::process::rocket_league_hwnd() else {
        return false;
    };
    // a minimised game stays minimised, thats the user's call
    if unsafe { IsIconic(hwnd).as_bool() } {
        return false;
    }
    focus_window(hwnd)
}

pub fn focus_main_window() -> bool {
    match main_window_hwnd() {
        Some(hwnd) => focus_window(hwnd),
        None => false,
    }
}

// minimize hook so that instead of minimizing it triggers the
// hide function since minimization cause bugs

const WM_SYSCOMMAND: u32 = 0x0112;
const SC_MINIMIZE: usize = 0xF020;

static MINIMIZE_REQUESTED: AtomicBool = AtomicBool::new(false);
static REPAINT_CTX: std::sync::OnceLock<eframe::egui::Context> = std::sync::OnceLock::new();

pub fn take_minimize_request() -> bool {
    MINIMIZE_REQUESTED.swap(false, Ordering::Relaxed)
}

fn wake_ui() {
    if let Some(ctx) = REPAINT_CTX.get() {
        ctx.request_repaint();
    }
}

unsafe extern "system" fn minimize_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    unsafe {
        // low 4 bits are reserved
        if msg == WM_SYSCOMMAND && (wparam.0 & 0xFFF0) == SC_MINIMIZE {
            MINIMIZE_REQUESTED.store(true, Ordering::Relaxed);
            wake_ui();
            return LRESULT(0);
        }
        if msg == WM_HOTKEY && wparam.0 == TOGGLE_HOTKEY_ID {
            if let Some(action) = TOGGLE_ACTION.get() {
                action();
            }
            return LRESULT(0);
        }
        if msg == show_message() {
            SHOW_REQUESTED.store(true, Ordering::Relaxed);
            wake_ui();
            return LRESULT(0);
        }
        DefSubclassProc(hwnd, msg, wparam, lparam)
    }
}

// Global show/hide key. RegisterHotKey reaches the window whatever has focus, which
// GetAsyncKeyState polling never did while Rocket League was in front.
const TOGGLE_HOTKEY_ID: usize = 1;
const WM_HOTKEY: u32 = 0x0312;
const MOD_NOREPEAT: u32 = 0x4000;
static TOGGLE_ACTION: std::sync::OnceLock<Box<dyn Fn() + Send + Sync>> = std::sync::OnceLock::new();
static TOGGLE_VK: std::sync::Mutex<Option<u32>> = std::sync::Mutex::new(None);
static TOGGLE_POLLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The bound key is one RegisterHotKey accepts but never reports: a mouse button, or a
/// left or right modifier.
pub fn toggle_key_is_polled() -> bool {
    TOGGLE_POLLED.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn set_toggle_action(action: impl Fn() + Send + Sync + 'static) {
    let _ = TOGGLE_ACTION.set(Box::new(action));
}

/// Bind the show/hide key. False when the key is unknown, or the window is not up yet
/// or another program holds the key; the key is then registered once the window exists.
pub fn bind_toggle_key(key: &str) -> bool {
    let Some(vk) = hebnix_sdk::input::name_to_vk(key) else {
        tracing::warn!("cannot map '{key}' to a hotkey");
        return false;
    };
    let polled = matches!(vk as u32, 0x01..=0x06 | 0xA0..=0xA5);
    TOGGLE_POLLED.store(polled, std::sync::atomic::Ordering::Relaxed);
    if let Ok(mut current) = TOGGLE_VK.lock() {
        *current = (!polled).then_some(vk as u32);
    }
    main_window_hwnd().is_some_and(register_toggle_key)
}

/// Replace the registration on the main window. Runs on the UI thread, which owns the window.
fn register_toggle_key(hwnd: HWND) -> bool {
    let vk = TOGGLE_VK.lock().ok().and_then(|vk| *vk);
    unsafe {
        let _ = UnregisterHotKey(Some(hwnd), TOGGLE_HOTKEY_ID as i32);
        let Some(vk) = vk else {
            return true;
        };
        match RegisterHotKey(Some(hwnd), TOGGLE_HOTKEY_ID as i32, HOT_KEY_MODIFIERS(MOD_NOREPEAT), vk) {
            Ok(()) => true,
            Err(error) => {
                tracing::warn!(%error, "could not register the show/hide key, another program may hold it");
                false
            }
        }
    }
}

pub fn install_minimize_hook(hwnd: HWND, ctx: &eframe::egui::Context) {
    let _ = REPAINT_CTX.set(ctx.clone());
    unsafe {
        if !SetWindowSubclass(hwnd, Some(minimize_proc), 0x4842_584D /* "HBXM" */, 0).as_bool() {
            tracing::warn!("minimize hook not installed, the button will still minimize");
        }
    }
    register_toggle_key(hwnd);
}

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "Hebnix";

/// is hebnix set to start with windows
pub fn is_startup_enabled() -> bool {
    winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .open_subkey(RUN_KEY)
        .and_then(|key| key.get_value::<String, _>(RUN_VALUE))
        .is_ok()
}

/// toggle start-with-windows via the HKCU Run key
pub fn set_startup_enabled(enabled: bool) -> std::io::Result<()> {
    let hkcu = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
    let (key, _) = hkcu.create_subkey(RUN_KEY)?;
    if enabled {
        let exe = std::env::current_exe()?;
        key.set_value(RUN_VALUE, &format!("\"{}\"", exe.display()))?;
    } else {
        let _ = key.delete_value(RUN_VALUE);
    }
    Ok(())
}

/// force-kill RocketLeague.exe (console quit command)
pub fn kill_rocket_league() -> std::io::Result<()> {
    match hebnix_sdk::process::window::close_rocket_league() {
        // the reason comes from taskkill in the language of Windows, and it is nearly always this one
        Err(error) => {
            let Some(pid) = hebnix_sdk::process::find_process("rocketleague.exe") else {
                return Ok(());
            };
            let answer = rfd::MessageDialog::new()
                .set_title("Rocket League could not close")
                .set_description("Windows did not let Hebnix close Rocket League. Try closing it as administrator?")
                .set_buttons(rfd::MessageButtons::YesNo)
                .show();
            if answer != rfd::MessageDialogResult::Yes {
                return Err(error);
            }
            close_rocket_league_as_admin(pid)
        }
        result => result,
    }
}

fn close_rocket_league_as_admin(pid: u32) -> std::io::Result<()> {
    use std::{os::windows::ffi::OsStrExt, path::PathBuf};
    use windows::{
        core::PCWSTR,
        Win32::{
            Foundation::{CloseHandle, WAIT_OBJECT_0},
            System::Threading::{INFINITE, WaitForSingleObject},
            UI::{Shell::{SEE_MASK_NOCLOSEPROCESS, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW}, WindowsAndMessaging::SW_HIDE},
        },
    };

    let system = std::env::var_os("WINDIR").map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let file: Vec<u16> = system.join("System32\\taskkill.exe").as_os_str().encode_wide().chain(Some(0)).collect();
    let verb: Vec<u16> = "runas\0".encode_utf16().collect();
    let parameters: Vec<u16> = format!("/F /PID {pid}\0").encode_utf16().collect();
    unsafe {
        let mut info = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
            lpVerb: PCWSTR(verb.as_ptr()),
            lpFile: PCWSTR(file.as_ptr()),
            lpParameters: PCWSTR(parameters.as_ptr()),
            nShow: SW_HIDE.0,
            ..Default::default()
        };
        ShellExecuteExW(&mut info).map_err(|error| std::io::Error::from_raw_os_error(error.code().0))?;
        if info.hProcess.is_invalid() {
            return Err(std::io::Error::other("The administrator close request did not start."));
        }
        let waited = WaitForSingleObject(info.hProcess, INFINITE);
        let _ = CloseHandle(info.hProcess);
        if waited != WAIT_OBJECT_0 {
            return Err(std::io::Error::other("Timed out waiting for the administrator close request."));
        }
    }
    if hebnix_sdk::process::find_process("rocketleague.exe") == Some(pid) {
        Err(std::io::Error::other("Rocket League is still running after the administrator close request."))
    } else {
        Ok(())
    }
}

/// Remove Rocket League's embedded-browser cache, if it exists, including
/// when Windows redirects Documents to OneDrive or another drive/share.
pub fn clear_rocket_league_web_cache() -> std::io::Result<()> {
    let documents = hebnix_sdk::utils::paths::documents_dir().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "Documents folder is unavailable",
        )
    })?;
    if !documents.is_absolute() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Documents folder must be an absolute path",
        ));
    }
    let web_cache = documents.join(r"My Games\Rocket League\TAGame\Cache\WebCache");

    match std::fs::remove_dir_all(web_cache) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

const EPIC_LAUNCH_URI: &str = "com.epicgames.launcher://apps/9773aa1aa54f4f7b80e44bef04986cea%3A530145df28a24424923f5828cc9031a1%3ASugar?action=launch&silent=true";

// The monitor updates SettingsCfg.rl_path from the running process before a
// launch command is handled. Steam installs can live in any library, so use
// the Steam-owned directory markers rather than a fixed drive/path.
fn is_steam_path(game_path: &std::path::Path) -> bool {
    let path = game_path.to_string_lossy().to_ascii_lowercase();
    path.contains("steamapps") || path.contains("steam\\common") || path.contains("steam/library")
}

/// steam://... or com.epicgames.launcher://..., opened via `cmd /C start`.
fn simple_launch_uri(cfg: &crate::config::RlLaunchCfg, game_path: &std::path::Path) -> String {
    use crate::config::RlLaunchMode;
    match cfg.mode {
        // a non-Steam shortcut gets a plain restart through Steam (steam
        // overlay/input/presence all work here)
        RlLaunchMode::SteamNative | RlLaunchMode::SteamShortcut => {
            format!("steam://rungameid/{}", cfg.steam_id)
        }
        RlLaunchMode::EpicDirect => EPIC_LAUNCH_URI.to_string(),
        RlLaunchMode::Unconfigured => {
            if is_steam_path(game_path) {
                "steam://rungameid/252950".to_string()
            } else {
                EPIC_LAUNCH_URI.to_string()
            }
        }
    }
}

fn configured_launch_uri(cfg: &crate::config::RlLaunchCfg, game_path: &std::path::Path) -> std::io::Result<String> {
    use crate::config::RlLaunchMode;
    let steam = matches!(cfg.mode, RlLaunchMode::SteamNative | RlLaunchMode::SteamShortcut)
        || cfg.mode == RlLaunchMode::Unconfigured && is_steam_path(game_path);
    if steam {
        if cfg.mode == RlLaunchMode::SteamShortcut {
            crate::rl_launch::set_no_eac_for_next_launch(cfg, cfg.without_eac)
                .map_err(std::io::Error::other)?;
        } else if cfg.without_eac {
            let id = if cfg.mode == RlLaunchMode::SteamNative { cfg.steam_id.as_str() } else { "252950" };
            return Ok(format!("steam://run/{id}//-noeac/"));
        }
    } else {
        update_epic_eac_option(cfg.without_eac).map_err(std::io::Error::other)?;
    }
    Ok(simple_launch_uri(cfg, game_path))
}

fn steam_no_eac_arguments(launch: &str) -> Option<[String; 3]> {
    let (app_id, arguments) = launch.strip_prefix("steam://run/")?.split_once("//")?;
    if arguments != "-noeac/" || app_id.is_empty() || !app_id.bytes().all(|byte| byte.is_ascii_digit()) { return None; }
    Some(["-applaunch".into(), app_id.into(), "-noeac".into()])
}

fn launch_configured_game(cfg: &crate::config::RlLaunchCfg, game_path: &std::path::Path) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let launch = configured_launch_uri(cfg, game_path)?;
    // Steam forwards -applaunch to its existing client when it is already open.
    // Keep each argument separate so the game flag reaches Steam unchanged.
    if let (Some(arguments), Some(steam)) = (steam_no_eac_arguments(&launch), crate::rl_launch::steam_executable()) {
        tracing::info!(app_id = %arguments[1], "Launching Rocket League through Steam with -noeac");
        return std::process::Command::new(steam).args(arguments)
            .creation_flags(CREATE_NO_WINDOW).spawn().map(|_| ());
    }
    std::process::Command::new("cmd").args(["/C", "start", "", &launch])
        .creation_flags(CREATE_NO_WINDOW).spawn().map(|_| ())
}

/// Epic only reads its per-game arguments when its launcher starts. Preserve
/// other launch options, and only remove a flag previously installed by Hebnix.
fn set_no_eac_argument(previous: &str, enabled: bool) -> String {
    let mut quoted = false;
    let mut escaped = false;
    let mut start = 0;
    let mut retained = String::new();
    for (at, character) in previous.char_indices() {
        if character == '"' && !escaped { quoted = !quoted; }
        if character.is_whitespace() && !quoted {
            if !previous[start..at].eq_ignore_ascii_case("-noeac") { retained.push_str(&previous[start..at + character.len_utf8()]); }
            start = at + character.len_utf8();
        }
        escaped = character == '\\' && !escaped;
    }
    if !previous[start..].eq_ignore_ascii_case("-noeac") { retained.push_str(&previous[start..]); }
    let mut arguments = retained.trim().to_owned();
    if enabled { if !arguments.is_empty() { arguments.push(' '); } arguments.push_str("-noeac"); }
    arguments
}

fn update_epic_eac_option(enabled: bool) -> Result<(), String> {
    let marker = crate::config::base_dir().join("state/launch-without-eac");
    if !enabled && !marker.exists() { return Ok(()); }
    let root = dirs::data_local_dir().ok_or("Cannot locate Epic launcher settings")?.join("EpicGamesLauncher/Saved/Config");
    let command = "9773aa1aa54f4f7b80e44bef04986cea:530145df28a24424923f5828cc9031a1:Sugar_AdditionalCommands";
    let active = format!("{command}Enabled");
    let mut found = false;
    let mut changed = false;
    for name in ["WindowsEditor", "Windows"] {
        let path = root.join(name).join("GameUserSettings.ini");
        if !path.is_file() { continue; }
        let original = std::fs::read_to_string(&path).map_err(|error| error.to_string())?;
        let mut lines: Vec<_> = original.lines().map(str::to_owned).collect();
        let prefixes: Vec<_> = lines.iter().filter_map(|line| line.strip_prefix('[')?.strip_suffix("_Launcher]").map(str::to_owned)).collect();
        for prefix in prefixes {
            let heading = format!("[{prefix}_Settings]");
            let start = if let Some(start) = lines.iter().position(|line| line == &heading) { start }
                else { lines.push(heading); lines.len() - 1 };
            let end = (start + 1..lines.len()).find(|index| lines[*index].starts_with('[')).unwrap_or(lines.len());
            let position = (start + 1..end).find(|index| lines[*index].split_once('=').is_some_and(|(key, _)| key == command));
            let previous = position.and_then(|index| lines[index].split_once('=').map(|(_, value)| value.to_owned())).unwrap_or_default();
            let arguments = set_no_eac_argument(&previous, enabled);
            if let Some(position) = position { lines[position] = format!("{command}={arguments}"); }
            else { lines.insert(end, format!("{command}={arguments}")); }
            let end = (start + 1..lines.len()).find(|index| lines[*index].starts_with('[')).unwrap_or(lines.len());
            let position = (start + 1..end).find(|index| lines[*index].split_once('=').is_some_and(|(key, _)| key == active));
            let flag = format!("{active}={}", if arguments.is_empty() { "False" } else { "True" });
            if let Some(position) = position { lines[position] = flag; } else { lines.insert(end, flag); }
            found = true;
        }
        let updated = lines.join("\r\n") + "\r\n";
        if updated != original { std::fs::write(&path, updated).map_err(|error| error.to_string())?; changed = true; }
    }
    if !found { return Err("Open Epic Games Launcher once to create its launch settings, then try again".into()); }
    if enabled {
        std::fs::create_dir_all(marker.parent().unwrap()).map_err(|error| error.to_string())?;
        std::fs::write(&marker, b"-noeac").map_err(|error| error.to_string())?;
    }
    if changed { restart_epic_launcher_for_multihome()?; }
    if !enabled { let _ = std::fs::remove_file(marker); }
    Ok(())
}


pub fn start_rocket_league(
    cfg: &crate::config::RlLaunchCfg,
    game_path: &std::path::Path,
) -> std::io::Result<()> {
    launch_configured_game(cfg, game_path)
}

pub fn restart_rocket_league(
    cfg: &crate::config::RlLaunchCfg,
    game_path: &std::path::Path,
) -> std::io::Result<()> {
    #[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let _ = kill_rocket_league();
    for _ in 0..60 {
        let running = std::process::Command::new("tasklist")
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map(|output| {
                String::from_utf8_lossy(&output.stdout)
                    .to_ascii_lowercase()
                    .contains("rocketleague.exe")
            })
            .unwrap_or(false);
        if !running {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }

    launch_configured_game(cfg, game_path)
}

pub fn restart_rocket_league_multihome(
    cfg: &crate::config::RlLaunchCfg,
    game_path: &std::path::Path,
    address: &str,
) -> Result<(), String> {
    use crate::config::RlLaunchMode;
    #[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    kill_rocket_league().map_err(|error| error.to_string())?;
    for _ in 0..60 {
        if !hebnix_sdk::process::is_rocket_league_running() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }

    if cfg.mode == RlLaunchMode::SteamShortcut {
        return Err(
            "A non-Steam shortcut can't pass -multihome: Steam won't add arguments to it"
                .to_string(),
        );
    }

    let is_steam = match cfg.mode {
        RlLaunchMode::SteamNative => true,
        RlLaunchMode::EpicDirect => false,
        RlLaunchMode::Unconfigured => is_steam_path(game_path),
        RlLaunchMode::SteamShortcut => unreachable!(),
    };
    if is_steam {
        let steam_id = if cfg.mode == RlLaunchMode::SteamNative {
            cfg.steam_id.as_str()
        } else {
            "252950"
        };
        let extra = if cfg.without_eac { "%20-noeac" } else { "" };
        let launch = format!("steam://run/{steam_id}//-multihome%3D{address}{extra}/");
        std::process::Command::new("cmd")
            .args(["/C", "start", "", &launch])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|error| error.to_string())?;
        return Ok(());
    }
    update_epic_eac_option(cfg.without_eac)?;
    apply_epic_multihome(address)?;
    restart_epic_launcher_for_multihome()?;
    std::process::Command::new("cmd")
        .args(["/C", "start", "", EPIC_LAUNCH_URI])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|error| error.to_string())?;
    Ok(())
}

pub fn stop_epic_launcher() -> Result<(), String> {
    restart_epic_launcher_for_multihome()
}

fn restart_epic_launcher_for_multihome() -> Result<(), String> {
    #[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let _ = std::process::Command::new("taskkill")
        .args(["/F", "/IM", "EpicGamesLauncher.exe"])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    for _ in 0..40 {
        let running = std::process::Command::new("tasklist")
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map(|output| {
                String::from_utf8_lossy(&output.stdout)
                    .to_ascii_lowercase()
                    .contains("epicgameslauncher.exe")
            })
            .unwrap_or(false);
        if !running {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    Err(
        "Epic Games Launcher did not close so its launch options could not be refreshed"
            .to_string(),
    )
}

pub fn clear_rocket_league_multihome() -> Result<(), String> {
    clear_epic_multihome()
}

fn apply_epic_multihome(address: &str) -> Result<(), String> {
    let config_root = dirs::data_local_dir()
        .ok_or_else(|| "could not find LocalAppData".to_string())?
        .join("EpicGamesLauncher")
        .join("Saved")
        .join("Config");
    let paths = [
        config_root
            .join("WindowsEditor")
            .join("GameUserSettings.ini"),
        config_root.join("Windows").join("GameUserSettings.ini"),
    ];
    let command_key = "9773aa1aa54f4f7b80e44bef04986cea:530145df28a24424923f5828cc9031a1:Sugar_AdditionalCommands";
    let enabled_key = "9773aa1aa54f4f7b80e44bef04986cea:530145df28a24424923f5828cc9031a1:Sugar_AdditionalCommandsEnabled";
    let mut changed = false;
    for path in paths.into_iter().filter(|path| path.is_file()) {
        let original = std::fs::read_to_string(&path).map_err(|error| error.to_string())?;
        let mut lines: Vec<String> = original.lines().map(str::to_owned).collect();
        let prefixes = lines
            .iter()
            .filter_map(|line| {
                line.strip_prefix('[')
                    .and_then(|line| line.strip_suffix("_Launcher]"))
                    .map(str::to_owned)
            })
            .collect::<Vec<_>>();
        for prefix in prefixes {
            let settings_section = format!("[{prefix}_Settings]");
            let settings = match lines.iter().position(|line| line == &settings_section) {
                Some(index) => index,
                None => {
                    lines.push(settings_section);
                    lines.len() - 1
                }
            };
            let end = lines
                .iter()
                .skip(settings + 1)
                .position(|line| line.starts_with('['))
                .map(|offset| settings + 1 + offset)
                .unwrap_or(lines.len());
            let mut command_found = false;
            let mut enabled_found = false;
            for line in &mut lines[settings + 1..end] {
                if let Some((key, value)) = line.split_once('=') {
                    if key == command_key {
                        let mut arguments = value
                            .split_whitespace()
                            .filter(|argument| !argument.starts_with("-multihome="))
                            .map(str::to_owned)
                            .collect::<Vec<_>>();
                        arguments.push(format!("-multihome={address}"));
                        *line = format!("{command_key}={}", arguments.join(" "));
                        command_found = true;
                    } else if key == enabled_key {
                        *line = format!("{enabled_key}=True");
                        enabled_found = true;
                    }
                }
            }
            if !command_found {
                lines.insert(end, format!("{command_key}=-multihome={address}"));
            }
            if !enabled_found {
                let enabled_at = if command_found { end } else { end + 1 };
                lines.insert(enabled_at, format!("{enabled_key}=True"));
            }
            changed = true;
        }
        if lines.join("\n") != original.replace("\r\n", "\n") {
            std::fs::write(path, lines.join("\r\n")).map_err(|error| error.to_string())?;
        }
    }
    if changed {
        Ok(())
    } else {
        Err("Epic Games Launcher settings were not found".to_string())
    }
}

fn clear_epic_multihome() -> Result<(), String> {
    let backup = crate::config::base_dir()
        .join("state")
        .join("epic_multihome_backup.txt");
    if let Ok(contents) = std::fs::read_to_string(&backup) {
        if let Some((path, original)) = contents.split_once('\n') {
            std::fs::write(path, original).map_err(|error| error.to_string())?;
            let _ = std::fs::remove_file(&backup);
            // same reason as below - the launcher only reads this file on
            // startup, so it needs restarting for the reverted setting to
            // actually take effect instead of silently launching with the
            // stale -multihome argument next time
            restart_epic_launcher_for_multihome()?;
            return Ok(());
        }
    }
    let config_root = dirs::data_local_dir()
        .ok_or_else(|| "could not find LocalAppData".to_string())?
        .join("EpicGamesLauncher")
        .join("Saved")
        .join("Config");
    let paths = [
        config_root
            .join("WindowsEditor")
            .join("GameUserSettings.ini"),
        config_root.join("Windows").join("GameUserSettings.ini"),
    ];
    let mut any_changed = false;
    for path in paths.into_iter().filter(|path| path.is_file()) {
        let original = std::fs::read_to_string(&path).map_err(|error| error.to_string())?;
        let mut lines: Vec<String> = original.lines().map(str::to_owned).collect();
        let mut changed = false;
        for line in &mut lines {
            if let Some((key, value)) = line.split_once('=') {
                if key.ends_with(":Sugar_AdditionalCommands") {
                    // tailnet IPs aren't a fixed subnet Hebnix can pattern-match
                    // (headscale assigns them dynamically), so strip any
                    // -multihome argument outright -- Hebnix is the only thing
                    // that ever sets one.
                    let remaining = value
                        .split_whitespace()
                        .filter(|argument| !argument.starts_with("-multihome="))
                        .collect::<Vec<_>>()
                        .join(" ");
                    if remaining != value {
                        *line = format!("{key}={remaining}");
                        changed = true;
                    }
                }
            }
        }
        let commands_empty = lines.iter().all(|line| {
            line.split_once('=')
                .filter(|(key, _)| key.ends_with(":Sugar_AdditionalCommands"))
                .is_none_or(|(_, value)| value.trim().is_empty())
        });
        if commands_empty {
            for line in &mut lines {
                if let Some((key, value)) = line.split_once('=')
                    && key.ends_with(":Sugar_AdditionalCommandsEnabled")
                    && !value.eq_ignore_ascii_case("false")
                {
                    *line = format!("{key}=False");
                    changed = true;
                }
            }
        }
        if changed {
            std::fs::write(&path, lines.join("\r\n")).map_err(|error| error.to_string())?;
            any_changed = true;
        }
    }
    let _ = std::fs::remove_file(backup);
    if any_changed {
        // mirrors apply_epic_multihome's own restart -- the launcher only
        // reads GameUserSettings.ini on startup, so without this it keeps
        // running with the stale -multihome argument cached in memory and
        // launches Rocket League with it again next time regardless of
        // what's now on disk
        restart_epic_launcher_for_multihome()?;
    }
    Ok(())
}

/// hide by dropping the os alpha to 0. SW_HIDE crashes wgpu and takes the
/// plugin child windows with it. an alpha 0 window is still a normal one to the
/// os though, so NOACTIVATE stops it being handed the foreground when whatever
/// sat on top goes away, and TOOLWINDOW drops it from alt-tab.
pub fn set_main_window_invisible(invisible: bool) {
    MAIN_HIDDEN.store(invisible, Ordering::Relaxed);
    if let Some(hwnd) = main_window_hwnd() {
        crate::window_state::apply_window_visibility(hwnd, invisible);
    }
}
