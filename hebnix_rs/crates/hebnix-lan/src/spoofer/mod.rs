// crates/hebnix-app/src/spoofer/mod.rs
//! name spoofer. our own CA (ca), our own mitm proxy (proxy), spoofs live in rules.

pub mod ca;
pub mod crl;
pub mod dns;
#[path = "http_linux.rs"]
mod http;
pub mod proxy;
pub mod rules;

pub use crate::recovery_tasks::cleanup_websocket_once;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use crossbeam_channel::Sender;

use crate::messages::AppMsg;
use crate::spoofer::rules::{NameRule, Rule, TitleSpoofSettings};
use http::HttpProxy;

pub const PROXY_HOST: &str = "127.0.0.1";
pub const ACCOUNT_HOST: &str = "api.epicgames.dev";
const PROXY_PORTS: &[u16] = &[6969, 143, 6970, 6971, 6972, 6973, 0];
/// bind the first free port of `ports` on PROXY_HOST
pub(crate) fn bind_local(what: &str, ports: &[u16]) -> Result<std::net::TcpListener, String> {
    let mut last_error = None;
    for &port in ports {
        match std::net::TcpListener::bind((PROXY_HOST, port)) {
            Ok(listener) => {
                if let Ok(address) = listener.local_addr() {
                    tracing::info!("{what} listening on {address}");
                }
                return Ok(listener);
            }
            Err(error) => {
                tracing::debug!("{what}: {PROXY_HOST}:{port} unavailable: {error}");
                last_error = Some(error);
            }
        }
    }
    Err(format!(
        "Cannot bind {what}: {}",
        last_error.map_or_else(|| "no ports to try".to_string(), |e| e.to_string())
    ))
}

fn proxy_server(port: u16) -> String {
    format!("http={PROXY_HOST}:{port};https={PROXY_HOST}:{port}")
}

/// is `server` a proxy setting Hebnix wrote, on any port? Older versions
/// wrote a bare `127.0.0.1:8080`.
fn hebnix_proxy_port(server: &str) -> Option<u16> {
    server
        .strip_prefix(&format!("http={PROXY_HOST}:"))
        .and_then(|rest| rest.split_once(';'))
        .and_then(|(port, _)| port.parse::<u16>().ok())
        .filter(|port| server == proxy_server(*port))
}

/// After Hebnix exits while Rocket League is running, the game keeps using the
/// proxy it started with. Serve that port untouched until the game closes so its
/// EOS connection survives, then let the caller restore the system proxy.
pub fn hold_proxy_until_game_exits(base_dir: &Path) {
    if !marker_path(base_dir).is_file() || !hebnix_sdk::process::is_rocket_league_running() {
        return;
    }
    let Some(port) = read_current_proxy()
        .proxy_server
        .as_deref()
        .and_then(hebnix_proxy_port)
    else {
        return;
    };
    let proxy = match http::HttpProxy::start_passthrough(port) {
        Ok(proxy) => proxy,
        Err(error) => {
            tracing::warn!("HTTP proxy port {port} could not be held for the running game: {error}");
            return;
        }
    };
    tracing::info!("HTTP proxy port {port} held until Rocket League exits");
    while hebnix_sdk::process::is_rocket_league_running() {
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
    proxy.stop();
    tracing::info!("Rocket League exited; HTTP proxy port {port} released");
}

fn is_hebnix_proxy_server(server: &str) -> bool {
    let port = server
        .strip_prefix(&format!("http={PROXY_HOST}:"))
        .and_then(|rest| rest.split_once(';'))
        .and_then(|(port, _)| port.parse::<u16>().ok());
    port.is_some_and(|port| server == proxy_server(port))
        || server == format!("{PROXY_HOST}:8080")
}
pub use crate::config::MAX_NAME_LENGTH;
pub const WEBSOCKET_UNAVAILABLE: &str = "WebSocket proxy features are unavailable.";

const INET_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Internet Settings";

pub fn is_admin() -> bool {
    type BOOL = i32;
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn IsUserAnAdmin() -> BOOL;
    }
    unsafe { IsUserAnAdmin() != 0 }
}

pub const SKIP_ELEVATE_ARG: &str = "--no-elevate";
pub fn disable_saved_http_features(base_dir: &Path) -> std::io::Result<()> {
    for (file, flags) in [
        ("spoofer_settings.json", &["spoofer_master", "spoofer_username_enabled"][..]),
        ("friends.json", &["spoofer_friends_enabled"][..]),
    ] {
        let path = base_dir.join(file);
        if !path.is_file() {
            continue;
        }
        let text = std::fs::read_to_string(&path)?;
        let mut settings: serde_json::Value = serde_json::from_str(&text)
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
        if let Some(object) = settings.as_object_mut() {
            for flag in flags {
                object.insert((*flag).to_string(), serde_json::Value::Bool(false));
            }
        }
        let output = serde_json::to_vec_pretty(&settings)
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
        std::fs::write(path, output)?;
    }
    Ok(())
}
/// The HTTP features use the per-user WinINet proxy and the user certificate
/// store, so they never need Hebnix to run as Administrator.
pub fn http_needs_elevated_relaunch() -> bool {
    false
}

/// Trust the proxy certificate. The caller has checked
/// `http_needs_elevated_relaunch`.
pub fn install_certificate(base_dir: &std::path::Path) -> Result<(), String> {
    ca::install(base_dir)
}

/// Remove the proxy certificate. The caller has checked
/// `http_needs_elevated_relaunch`.
pub fn uninstall_certificate(_base_dir: &std::path::Path) -> Result<(), String> {
    ca::uninstall()
}

pub fn spawn_elevated_relaunch() -> bool {
    use std::os::windows::process::CommandExt;

    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    if !crate::maintenance::elevation_location_ready(&exe) {
        return false;
    }
    let exe = exe.to_string_lossy().replace('\'', "''"); // ps single quote escape
    let pid = std::process::id();
    let renderer_args = if crate::window_state::safe_rendering() {
        " -ArgumentList '--safe-rendering'"
    } else {
        ""
    };
    let fallback_args = if crate::window_state::safe_rendering() {
        format!("{SKIP_ELEVATE_ARG} --safe-rendering")
    } else {
        SKIP_ELEVATE_ARG.to_string()
    };
    let script = format!(
        "Wait-Process -Id {pid} -ErrorAction SilentlyContinue; \
         try {{ Start-Process -FilePath '{exe}'{renderer_args} -Verb RunAs -ErrorAction Stop }} \
         catch {{ Start-Process -FilePath '{exe}' -ArgumentList '{fallback_args}' }}"
    );
    let Some(system_root) = std::env::var_os("SystemRoot") else {
        return false;
    };
    let powershell = PathBuf::from(system_root).join("System32/WindowsPowerShell/v1.0/powershell.exe");
    let started = std::process::Command::new(powershell)
        .env_remove("HEBNIX_RELOCATION_ACK")
        .env_remove("HEBNIX_UPDATE_ACK")
        .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &script])
        .creation_flags(0x08000000) // CREATE_NO_WINDOW
        .spawn()
        .is_ok();
    if started {
        crate::maintenance::acknowledge_update();
    }
    started
}

fn marker_path(base_dir: &Path) -> PathBuf {
    ca::dir(base_dir).join("proxy_backup.json")
}

#[derive(serde::Serialize, serde::Deserialize)]
struct ProxyBackup {
    proxy_enable: Option<u32>,
    proxy_server: Option<String>,
    #[serde(default)]
    proxy_override: Option<String>,
}

fn read_current_proxy() -> ProxyBackup {
    use winreg::RegKey;
    let hkcu = RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
    match hkcu.open_subkey(INET_KEY) {
        Ok(k) => ProxyBackup {
            proxy_enable: k.get_value("ProxyEnable").ok(),
            proxy_server: k.get_value("ProxyServer").ok(),
            proxy_override: k.get_value("ProxyOverride").ok(),
        },
        Err(_) => ProxyBackup {
            proxy_enable: None,
            proxy_server: None,
            proxy_override: None,
        },
    }
}

fn apply_proxy(state: &ProxyBackup) -> Result<(), String> {
    use winreg::RegKey;
    use winreg::enums::*;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let (settings, _) = hkcu
        .create_subkey(INET_KEY)
        .map_err(|e| format!("open inet key: {e}"))?;

    for (name, value) in [
        ("ProxyServer", &state.proxy_server),
        ("ProxyOverride", &state.proxy_override),
    ] {
        match value {
            Some(v) => settings
                .set_value(name, v)
                .map_err(|e| format!("set {name}: {e}"))?,
            None => {
                let _ = settings.delete_value(name);
            }
        }
    }

    settings
        .set_value("ProxyEnable", &state.proxy_enable.unwrap_or(0))
        .map_err(|e| format!("set ProxyEnable: {e}"))?;
    refresh_wininet();
    Ok(())
}

fn restore_legacy_hebnix_proxy(base_dir: &Path) {
    let marker = marker_path(base_dir);
    if !marker.is_file() {
        return;
    }
    let current = read_current_proxy();
    let legacy_hebnix_proxy = current
        .proxy_server
        .as_deref()
        .is_some_and(is_hebnix_proxy_server);
    if legacy_hebnix_proxy {
        // without a readable backup, no proxy at all is the one setting that lets Windows online
        let backup = std::fs::read(&marker)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<ProxyBackup>(&bytes).ok())
            .unwrap_or_else(|| {
                tracing::error!("Cannot read the HTTP proxy backup; turning the proxy off");
                ProxyBackup { proxy_enable: Some(0), proxy_server: None, proxy_override: None }
            });
        if let Err(error) = apply_proxy(&backup) {
            tracing::error!("Could not restore HTTP proxy settings: {error}");
            return;
        }
        tracing::info!("Windows proxy settings restored");
    }
    let _ = std::fs::remove_file(&marker);
}

pub fn restore_if_crashed(base_dir: &Path) {
    if marker_path(base_dir).is_file() {
        tracing::warn!("stale HTTP proxy marker, restoring system proxy");
        restore_legacy_hebnix_proxy(base_dir);
    }
    // Older versions redirected the account host through the hosts file.
    if is_admin() {
        if let Err(error) = crate::hosts_file::set_host_redirect(ACCOUNT_HOST, false) {
            tracing::warn!("Could not clean up the account HTTP redirect: {error}");
        }
    }
}

/// One log line on what Hebnix has left in the system's network settings. A proxy
/// Hebnix did not set is only reported as "other": its address is private.
pub fn network_state(base_dir: &Path) -> String {
    let current = read_current_proxy();
    let proxy = match current.proxy_server.as_deref() {
        _ if current.proxy_enable.unwrap_or(0) == 0 => "off",
        Some(server) if is_hebnix_proxy_server(server) => "hebnix",
        _ => "other",
    };
    format!(
        "system proxy: {proxy}, proxy backup: {}, hosts redirects: {}",
        marker_path(base_dir).is_file(),
        crate::hosts_file::has_redirects()
    )
}

fn refresh_wininet() {
    use windows::Win32::Networking::WinInet::{
        INTERNET_OPTION_REFRESH, INTERNET_OPTION_SETTINGS_CHANGED, InternetSetOptionW,
    };
    unsafe {
        let _ = InternetSetOptionW(None, INTERNET_OPTION_SETTINGS_CHANGED, None, 0);
        let _ = InternetSetOptionW(None, INTERNET_OPTION_REFRESH, None, 0);
    }
}

pub struct SpooferManager {
    base_dir: PathBuf,
    tx: Sender<AppMsg>,
    spoofed_name: Arc<Mutex<String>>,
    pub spoofed_friends: Arc<Mutex<HashMap<String, String>>>,
    pub discovered_friends: Arc<Mutex<HashMap<String, String>>>,
    http_proxy: Mutex<Option<HttpProxy>>,
    http_active: Arc<AtomicBool>,
    redirect_active: AtomicBool,
    game_present: Arc<AtomicBool>,
    item_cleanup: crate::item_cleanup::Cleaner,
    crl: Mutex<Option<crl::CrlServer>>,
    runtime_lock: Mutex<()>,
    certificate_blocked: AtomicBool,
    closing: AtomicBool,
    lifecycle_started: AtomicBool,
    requested_http: AtomicBool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProxyOptions {
    pub account: bool,
    pub psynet: bool,
    pub replays: bool,
}

impl ProxyOptions {
    pub fn http_only(self) -> Self {
        Self {
            account: self.account,
            psynet: false,
            replays: false,
        }
    }

    fn for_runtime(self, game: bool, closing: bool, blocked: bool) -> Self {
        if game && !closing && !blocked {
            self.http_only()
        } else {
            Self::default()
        }
    }
}

impl SpooferManager {
    pub fn new(base_dir: PathBuf, tx: Sender<AppMsg>) -> Self {
        let item_cleanup = crate::item_cleanup::Cleaner::new(&base_dir);
        Self {
            base_dir,
            tx,
            spoofed_name: Arc::new(Mutex::new(String::new())),
            spoofed_friends: Arc::new(Mutex::new(HashMap::new())),
            discovered_friends: Arc::new(Mutex::new(HashMap::new())),
            http_proxy: Mutex::new(None),
            http_active: Arc::new(AtomicBool::new(false)),
            redirect_active: AtomicBool::new(false),
            game_present: Arc::new(AtomicBool::new(
                hebnix_sdk::process::is_rocket_league_running(),
            )),
            item_cleanup,
            crl: Mutex::new(None),
            runtime_lock: Mutex::new(()),
            certificate_blocked: AtomicBool::new(false),
            closing: AtomicBool::new(false),
            lifecycle_started: AtomicBool::new(false),
            requested_http: AtomicBool::new(false),
        }
    }

    pub fn game_running(&self) -> bool {
        self.game_present.load(Ordering::Acquire)
    }
    pub fn configure(&self, options: ProxyOptions) {
        self.requested_http
            .store(options.http_only().account, Ordering::Release);
    }
    pub fn http_running(&self) -> bool {
        self.http_active.load(Ordering::Acquire)
            && self
                .http_proxy
                .lock()
                .is_ok_and(|proxy| proxy.as_ref().is_some_and(HttpProxy::is_running))
    }
    pub fn account_redirect_active(&self) -> bool {
        self.redirect_active.load(Ordering::Acquire)
    }
    pub fn socket_running(&self) -> bool {
        false
    }
    pub fn rlapi_running(&self) -> bool {
        false
    }
    pub fn relay_running(&self) -> bool {
        false
    }
    pub fn enable_rlapi(&self) -> Result<(), String> {
        Err(WEBSOCKET_UNAVAILABLE.into())
    }
    pub fn disable_rlapi(&self) {
        hebnix_sdk::rlapi::session::shared_game_session().reset();
    }
    pub fn cleanup_idle_rlapi(&self) {
        self.disable_rlapi();
    }
    pub fn update_ranks(&self, _ranks: HashMap<i32, (i32, f64)>) {}
    pub fn set_titles(&self, _titles: Vec<TitleSpoofSettings>) {}
    pub fn set_title_enabled(&self, _enabled: bool) {}

    pub fn set_username(&self, name: &str) {
        if let Ok(mut guard) = self.spoofed_name.lock() {
            *guard = name.chars().take(MAX_NAME_LENGTH).collect();
        }
    }
    pub fn update_friends(&self, spoofs: HashMap<String, String>) {
        if let Ok(mut guard) = self.spoofed_friends.lock() {
            *guard = spoofs;
        }
    }
    pub fn item_status(&self) -> crate::item_cleanup::ItemStatus {
        self.item_cleanup.status()
    }
    pub fn spawned_items(&self) -> Result<Vec<serde_json::Value>, String> { self.item_cleanup.spawned_items() }
    pub fn remove_spawned_item(&self, id: &str) -> Result<(), String> { self.item_cleanup.begin_remove(id) }
    pub fn remove_spawned_account(&self, scope: &str, id: Option<&str>) -> Result<(), String> {
        if hebnix_sdk::process::detector::rocket_league_running_checked()? {
            let native = self.item_cleanup.native_inventory_status();
            if !native.ready { return Err(native.message); }
            if native.scope != scope {
                return Err("Select the account currently connected to Rocket League before removing items live".into());
            }
        }
        self.item_cleanup.begin_remove_account(scope, id)
    }
    pub fn stage_spawned_item(&self, save: &std::path::Path, product: i32, paint: u8, label: &str) -> Result<String, String> {
        self.item_cleanup.spawn_saved_item(save, product, paint, label)
    }
    pub fn native_inventory_status(&self) -> crate::item_cleanup::delivery::Status { self.item_cleanup.native_inventory_status() }
    pub fn retry_native_item(&self, scope: &str, id: &str) -> Result<(), String> {
        self.item_cleanup.retry_native_item(scope, id)
    }
    pub fn spawn_native_title(&self, save: &std::path::Path, title: &str, label: &str, color: Option<&str>, glow: Option<&str>) -> Result<String, String> {
        self.item_cleanup.spawn_native_title(save, title, label, color, glow)
    }
    pub fn spawn_native_item(&self, save: &std::path::Path, product: i32, paint: u8, quality: Option<&str>, label: &str, finish: bool) -> Result<String, String> {
        self.item_cleanup.spawn_native_item(save, product, paint, quality, label, finish)
    }
    pub fn spawn_quiet_item(&self, save: &std::path::Path, product: i32, paint: u8, label: &str, finish: bool) -> Result<String, String> {
        self.item_cleanup.spawn_quiet_item(save, product, paint, label, finish)
    }
    pub fn prepare_spawned_inventory_startup(&self) -> Result<bool, String> {
        self.item_cleanup.prepare_startup()
    }
    pub fn begin_item_clear(&self) -> Result<(), String> {
        self.item_cleanup.begin_clear()
    }
    pub fn cancel_item_clear(&self) -> Result<(), String> {
        self.item_cleanup.cancel_clear()
    }
    pub fn finish_item_clear(&self) -> Result<bool, String> {
        self.item_cleanup.finish_clear()
    }

    fn start_http(&self) -> Result<(), String> {
        // not http_running(), which also says no while the proxy only waits to be used again
        if self.http_proxy.lock().is_ok_and(|proxy| proxy.as_ref().is_some_and(HttpProxy::is_running)) {
            if !crate::hooks::watchdog_ready() && !crate::hooks::watchdog_spawn() {
                return Err("HTTP proxy recovery watchdog stopped.".into());
            }
            self.http_active.store(true, Ordering::Release);
            return Ok(());
        }
        if !ca::is_current_installed(&self.base_dir) {
            return Err(
                "Install the Hebnix certificate in Settings > System to enable HTTP proxying."
                    .into(),
            );
        }
        let ca = Arc::new(ca::ensure(&self.base_dir)?);
        let mut crl = self.crl.lock().map_err(|_| "CRL lock poisoned")?;
        if crl.is_none() {
            *crl = Some(crl::CrlServer::start(ca.crl_der()?, self.tx.clone())?);
        }
        drop(crl);
        let rules: Vec<Box<dyn Rule>> = vec![
            Box::new(NameRule::new(Arc::clone(&self.spoofed_name))),
            Box::new(rules::FriendsRule::new(
                Arc::clone(&self.spoofed_friends),
                Arc::clone(&self.discovered_friends),
            )),
        ];
        let rules = Arc::new(
            rules
                .into_iter()
                .map(|inner| {
                    Box::new(rules::EnabledRule {
                        inner,
                        http: Arc::clone(&self.http_active),
                        socket: Arc::new(AtomicBool::new(false)),
                        game: Arc::clone(&self.game_present),
                    }) as Box<dyn Rule>
                })
                .collect(),
        );
        let proxy = HttpProxy::start(ca, rules, self.tx.clone(), PROXY_PORTS)?;
        // Recovery must be ready before the system proxy points at this listener.
        if !crate::hooks::watchdog_spawn() {
            proxy.stop();
            return Err("Could not start HTTP proxy recovery watchdog.".into());
        }
        // A marker left by a crash already holds the user's original settings.
        let marker = marker_path(&self.base_dir);
        let current = read_current_proxy();
        let ours = current.proxy_server.as_deref().is_some_and(is_hebnix_proxy_server);
        if !(ours && marker.is_file()) {
            let backup = serde_json::to_vec(&current).map_err(|e| e.to_string())?;
            std::fs::create_dir_all(marker.parent().unwrap()).map_err(|e| e.to_string())?;
            crate::patcher::upk_history::replace(&marker, &backup).map_err(|e| format!("write proxy backup: {e}"))?;
        }
        *self
            .http_proxy
            .lock()
            .map_err(|_| "HTTP proxy lock poisoned")? = Some(proxy);
        let port = self
            .http_proxy
            .lock()
            .ok()
            .and_then(|p| p.as_ref().map(HttpProxy::port))
            .ok_or("HTTP proxy stopped")?;
        self.http_active.store(true, Ordering::Release);
        self.redirect_active.store(true, Ordering::Release);
        apply_proxy(&ProxyBackup {
            proxy_enable: Some(1),
            proxy_server: Some(proxy_server(port)),
            proxy_override: Some("127.0.0.1;localhost;<local>".into()),
        })?;
        tracing::info!("Windows proxy settings point at Hebnix on port {port}");
        let _ = self.tx.send(AppMsg::Log(format!(
            "[Spoofer] Account HTTPS proxy ready on {PROXY_HOST}:{port} for {ACCOUNT_HOST}. Restart Rocket League to refresh its cached display name."
        )));
        Ok(())
    }

    fn stop_http(&self) -> Result<(), String> {
        let was_active = self.http_active.swap(false, Ordering::AcqRel);
        // The running game cached this proxy: keep it up (rules are off) until the
        // game exits. If Hebnix itself exits first, the watchdog takes the port over.
        if self.redirect_active.load(Ordering::Acquire) && self.game_running() {
            // the lifecycle monitor calls this 4 times a second; log the change only
            if was_active {
                tracing::info!("HTTP spoofing off; proxy stays up until Rocket League exits");
            }
            return Ok(());
        }
        if self.redirect_active.load(Ordering::Acquire) {
            // If cleanup fails, keep forwarding through the listener until recovery succeeds.
            restore_legacy_hebnix_proxy(&self.base_dir);
            if marker_path(&self.base_dir).is_file() {
                return Err("could not restore the Windows proxy settings".into());
            }
            self.redirect_active.store(false, Ordering::Release);
        }
        if let Ok(mut proxy) = self.http_proxy.lock() {
            if let Some(proxy) = proxy.take() {
                proxy.stop();
                tracing::info!("HTTP proxy stopped");
            }
        }
        if let Ok(mut crl) = self.crl.lock() {
            if let Some(crl) = crl.take() {
                crl.stop();
            }
        }
        Ok(())
    }

    fn sync_proxy_options(&self) -> Result<(), String> {
        let _guard = self.runtime_lock.lock().unwrap_or_else(|e| e.into_inner());
        let options = ProxyOptions {
            account: self.requested_http.load(Ordering::Acquire),
            ..Default::default()
        }
        .for_runtime(
            self.game_running(),
            self.closing.load(Ordering::Acquire),
            self.certificate_blocked.load(Ordering::Acquire),
        );
        if options.account {
            if let Err(error) = self.start_http() {
                if let Err(cleanup) = self.stop_http() {
                    return Err(format!("{error}. Account redirect cleanup also failed: {cleanup}"));
                }
                return Err(error);
            }
        } else {
            self.stop_http()?;
        }
        Ok(())
    }
    pub fn disable_spoofing(&self) {
        self.closing.store(true, Ordering::Release);
        self.shutdown();
    }
    pub fn shutdown(&self) {
        let _guard = self.runtime_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.requested_http.store(false, Ordering::Release);
        self.disable_rlapi();
        if let Err(error) = self.stop_http() {
            tracing::error!("Account HTTP proxy cleanup failed: {error}");
            let _ = self.tx.send(AppMsg::Log(format!("[Spoofer] Account redirect cleanup failed: {error}")));
        }
    }
    pub fn block_for_certificate_removal(&self) {
        self.certificate_blocked.store(true, Ordering::Release);
        self.shutdown();
    }
    pub fn certificate_setup_ready(&self) {
        self.certificate_blocked.store(false, Ordering::Release);
    }
    pub fn start_lifecycle_monitor(self: &Arc<Self>) -> Result<(), String> {
        if self.lifecycle_started.swap(true, Ordering::AcqRel) {
            return Ok(());
        }
        let manager = Arc::downgrade(self);
        let result = std::thread::Builder::new()
            .name("proxy-lifecycle".into())
            .spawn(move || {
                let mut last_error = None;
                // opening the cert store 4 times a second is wasted work while
                // the game runs; a removed certificate is still caught within 2s
                let mut cert_checked: Option<std::time::Instant> = None;
                loop {
                    let Some(manager) = manager.upgrade() else {
                        break;
                    };
                    manager.game_present.store(
                        hebnix_sdk::process::is_rocket_league_running(),
                        Ordering::Release,
                    );
                    let check_cert = cert_checked
                        .is_none_or(|at| at.elapsed() >= std::time::Duration::from_secs(2));
                    if check_cert && manager.requested_http.load(Ordering::Acquire) {
                        cert_checked = Some(std::time::Instant::now());
                    }
                    if check_cert
                        && manager.requested_http.load(Ordering::Acquire)
                        && !manager.certificate_blocked.load(Ordering::Acquire)
                        && !ca::is_current_installed(&manager.base_dir)
                    {
                        manager.block_for_certificate_removal();
                        let _ = manager.tx.send(AppMsg::SpooferCertificateLost);
                    }
                    match manager.sync_proxy_options() {
                        Err(error) => {
                            if last_error.as_ref() != Some(&error) {
                                let _ = manager.tx.send(AppMsg::Log(format!("[Spoofer] {error}")));
                            }
                            last_error = Some(error);
                        }
                        Ok(()) => last_error = None,
                    }
                    drop(manager);
                    std::thread::sleep(std::time::Duration::from_millis(250));
                }
            });
        if let Err(error) = result {
            self.lifecycle_started.store(false, Ordering::Release);
            return Err(format!("Could not start HTTP proxy monitor: {error}"));
        }
        Ok(())
    }
}
