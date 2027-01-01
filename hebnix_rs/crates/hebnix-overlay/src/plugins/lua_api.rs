//! the hebnix lua api + the egui ui bridge for plugins.
//!
//! everything runs on the ui thread. ui fns grab the current Ui from a
//! thread-local stack the host pushes before on_settings/on_window, pops after.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use crossbeam_channel::Sender;
use eframe::egui;
use mlua::{Lua, LuaSerdeExt, SerializeOptions, Table, Value as LuaValue, Variadic};

use hebnix_sdk::tracker::TrackerClient;

#[cfg(target_os = "windows")]
use crate::overlay::rect as rect_styled;
#[cfg(target_os = "linux")]
use crate::overlay::rect_styled;
use crate::messages::AppMsg;
use crate::plugins::cvar::{CvarRegistry, CvarValue};
use crate::plugins::store::PluginStore;
use crate::plugins::window_capture::WindowCaptureRegistry;

use rodio::{Decoder, OutputStream, Sink};

/// app-wide state visible to plugins (set each frame)
#[derive(Clone)]
pub struct HostShared {
    /// plugins set to show in OBS only, for `hebnix.draw.obs`
    pub obs_only: std::collections::HashSet<String>,
    /// `hebnix.draw.obs = ...` writes, for the app to save
    pub obs_requests: Vec<(String, bool)>,
    pub is_gui_open: bool,
    pub rl_connected: bool,
    pub in_match: bool,
    pub local_chat_enabled: bool,
    pub local_chat_socket: Option<std::sync::Arc<hebnix_sdk::stats::websocket::WsStatsClient>>,
    pub app_version: String,
    /// Detected game platform ("steam", "epic", or "" if unknown).
    pub platform: String,
    pub suppress_plugin_logs: bool,
    /// Directory containing DefaultStatsAPI.ini and the game configuration
    /// files exposed through the deliberately small Lua config API.
    pub rl_config_dir: PathBuf,
    /// The game's CookedPCConsole folder, where the map loading files go.
    pub cooked_pc: PathBuf,
    /// Process-local values registered by enabled plugins. Any plugin may read
    /// or write them; ownership is used to clean them up when a plugin unloads.
    pub cvars: CvarRegistry,
    /// The plugin that last turned on `hebnix.ball.show_path`.
    pub ball_path_owner: Option<String>,
    /// Whether the game was last told to send `InputChange` events (None: not told since it
    /// connected), and the latest one for `hebnix.car_input()`.
    pub input_events: Option<bool>,
    pub last_input: Option<serde_json::Value>,
    /// The user's "record my inputs" setting, mirrored here for `sync_input_events`.
    pub record_inputs: bool,
    /// The StatsAPI socket was connected when last checked.
    pub stats_socket_up: bool,
    /// Produced only by UI-thread Lua callbacks and drained every UI logic pass.
    /// Keep bulky browser payloads out of the background game-event queue.
    pub overlay_messages: Vec<(String, serde_json::Value)>,
}

pub(crate) const BALL_SHOW: &str = "HebnixBallShow";
/// `HebnixInputEvents` {On: "1" or ""}: whether the game sends `InputChange` events.
pub(crate) const INPUT_EVENTS: &str = "HebnixInputEvents";

/// `HebnixBallShow`'s data that hides the drawn ball path.
pub(crate) fn ball_path_hidden() -> serde_json::Value {
    serde_json::json!({ "Time": "", "R": "0", "G": "0", "B": "0", "Marks": "" })
}

const RL_CONFIG_FILES:[(&str, &str); 2] = [
    ("TASystemSettings", "TASystemSettings.ini"),
    ("TAInput", "TAInput.ini"),
];

fn rl_config_path(config_dir: &Path, filename: &str) -> Option<PathBuf> {
    RL_CONFIG_FILES
        .iter()
        .find(|(name, file)| filename == *name || filename == *file)
        .map(|(_, file)| config_dir.join(file))
}

fn rl_backup_path(path: &Path) -> PathBuf {
    let mut backup = path.as_os_str().to_os_string();
    backup.push(".bak");
    PathBuf::from(backup)
}

fn write_rl_config(config_dir: &Path, filename: &str, content: &[u8]) -> bool {
    let Some(path) = rl_config_path(config_dir, filename) else {
        return false;
    };
    if !path.is_file() {
        return false;
    }

    let backup = rl_backup_path(&path);
    if backup.exists() {
        if !backup.is_file() {
            return false;
        }
    } else if std::fs::copy(&path, &backup).is_err() {
        return false;
    }

    std::fs::write(path, content).is_ok()
}

fn restore_rl_configs(config_dir: &Path) -> bool {
    let mut restored_any = false;
    let mut succeeded = true;

    for (_, filename) in RL_CONFIG_FILES {
        let path = config_dir.join(filename);
        let backup = rl_backup_path(&path);
        if backup.is_file() {
            restored_any = true;
            if std::fs::copy(backup, path).is_err() {
                succeeded = false;
            }
        }
    }

    restored_any && succeeded
}

/// a window side, either a size in points or a share of the monitor RL is on
#[derive(Debug, Clone, Copy)]
pub enum SizeSpec {
    Fixed(f32),
    /// 0.0 to 1.0
    Percent(f32),
}

impl SizeSpec {
    /// monitor_px is that side of the RL monitor
    pub fn resolve(self, monitor_px: f32, ppp: f32) -> f32 {
        match self {
            Self::Fixed(v) => v,
            Self::Percent(p) => (monitor_px * p / ppp.max(0.1)).max(1.0),
        }
    }
}

/// number, or "50%" / "50 %" / 50.0 with a percent sign
fn parse_size_spec(v: &LuaValue) -> Option<SizeSpec> {
    match v {
        LuaValue::Integer(n) => Some(SizeSpec::Fixed(*n as f32)),
        LuaValue::Number(n) => Some(SizeSpec::Fixed(*n as f32)),
        LuaValue::String(s) => {
            let text = s.to_str().ok()?;
            let text = text.trim();
            match text.strip_suffix('%') {
                Some(num) => num
                    .trim()
                    .parse::<f32>()
                    .ok()
                    .map(|p| SizeSpec::Percent((p / 100.0).clamp(0.0, 1.0))),
                None => text.parse::<f32>().ok().map(SizeSpec::Fixed),
            }
        }
        _ => None,
    }
}

/// a plugin's floating always-on-top window
#[derive(Debug, Clone)]
pub struct WindowState {
    pub open: bool,
    pub title: String,
    pub width: SizeSpec,
    pub height: SizeSpec,
    pub close_button: bool,
    pub opacity: f32,
    /// keep it shown over every app. off means it hides unless the game or hebnix has focus
    pub always_on_top: bool,
    /// where we ask egui to put the window, set on open only. an observed
    /// position fed back into the builder is a SetWindowPos mid drag, and over
    /// a dpi boundary the read and the write use different scales.
    pub pos: Option<(f32, f32)>,
    pub last_pos: Option<(f32, f32)>, // where it actually is, for persisting
    pub pos_dirty: bool,
}

impl Default for WindowState {
    fn default() -> Self {
        Self {
            open: false,
            title: String::new(),
            width: SizeSpec::Fixed(260.0),
            height: SizeSpec::Fixed(160.0),
            close_button: false,
            opacity: 0.9,
            always_on_top: false,
            pos: None,
            last_pos: None,
            pos_dirty: false,
        }
    }
}

impl WindowState {
    /// focus_ok is the game or hebnix holding the foreground
    pub fn shown(&self, focus_ok: bool) -> bool {
        self.open && (self.always_on_top || focus_ok)
    }
}

/// per-plugin host context captured by the lua closures
pub struct HostCtx {
    pub slug: String,
    pub display_name: RefCell<String>,
    pub tx: Sender<AppMsg>,
    pub store: Rc<RefCell<PluginStore>>,
    pub window: RefCell<WindowState>,
    pub shared: Rc<RefCell<HostShared>>,
    /// draft buffers for text inputs (key to current text)
    pub text_bufs: RefCell<std::collections::HashMap<String, String>>,
    /// the plugin's own folder, assets resolve under dir/assets
    pub dir: std::path::PathBuf,
    /// asset bytes by relative path. None means it failed and was already logged, the ui callbacks run every frame so it can only be said once.
    pub assets: RefCell<std::collections::HashMap<String, Option<std::sync::Arc<[u8]>>>>,
    /// Native window captures owned by this plugin. Dropping the host stops
    /// and joins every capture worker.
    pub captures: WindowCaptureRegistry,
    /// canonicalized directory roots this plugin may read via read_file,
    /// expanded from [permissions] read_roots in its plugin.toml
    pub read_roots: Vec<std::path::PathBuf>,
    /// hebnix.draw.move: where the user put this plugin's overlay
    pub layout: RefCell<super::layout::LayoutState>,
}

impl HostCtx {
    pub fn log(&self, msg: &str) {
        if self.shared.borrow().suppress_plugin_logs {
            return;
        }
        let name = self.display_name.borrow();
        let _ = self.tx.send(AppMsg::Log(format!("[{}] {}", name, msg)));
    }
}

// Plugin assets

// pulls a small palette out of an image so a plugin can theme its ui off it.
// dominant is the most common colour, vibrant the most saturated, light/dark
// are the dominant nudged toward white/black
fn image_palette(path: &std::path::Path) -> Option<[(&'static str, String); 10]> {
    let img = image::open(path).ok()?.to_rgb8();
    let small = image::imageops::resize(&img, 48, 48, image::imageops::FilterType::Triangle);

    let mut buckets: std::collections::HashMap<u16, (u64, u64, u64, u64)> =
        std::collections::HashMap::new();
    let (mut ar, mut ag, mut ab, mut total) = (0u64, 0u64, 0u64, 0u64);
    for p in small.pixels() {
        let (r, g, b) = (p[0] as u64, p[1] as u64, p[2] as u64);
        ar += r;
        ag += g;
        ab += b;
        total += 1;
        let key = (((r >> 4) << 8) | ((g >> 4) << 4) | (b >> 4)) as u16;
        let e = buckets.entry(key).or_default();
        e.0 += 1;
        e.1 += r;
        e.2 += g;
        e.3 += b;
    }
    if total == 0 {
        return None;
    }

    let mean = |b: &(u64, u64, u64, u64)| (b.1 / b.0, b.2 / b.0, b.3 / b.0);
    let dominant = mean(buckets.values().max_by_key(|v| v.0)?);

    // vibrant is the most saturated colour, base is the one the panel is themed
    // off, prominence weighted so a washed background loses to a real colour
    let min_count = (total / 200).max(2);
    let mut vibrant = dominant;
    let mut base = dominant;
    let (mut best_sat, mut best_base) = (-1.0f64, -1.0f64);
    for v in buckets.values() {
        if v.0 < min_count {
            continue;
        }
        let (r, g, b) = mean(v);
        let mx = r.max(g).max(b) as f64;
        let mn = r.min(g).min(b) as f64;
        let sat = if mx <= 0.0 { 0.0 } else { (mx - mn) / mx };
        let vib = sat * (v.0 as f64).sqrt();
        if vib > best_sat {
            best_sat = vib;
            vibrant = (r, g, b);
        }
        let prom = (v.0 as f64) * (0.35 + sat);
        if prom > best_base {
            best_base = prom;
            base = (r, g, b);
        }
    }

    let hex = |(r, g, b): (u64, u64, u64)| {
        format!("#{:02x}{:02x}{:02x}", r.min(255), g.min(255), b.min(255))
    };
    let lighten = |(r, g, b): (u64, u64, u64), t: f64| {
        let f = |c: u64| (c as f64 + (255.0 - c as f64) * t) as u64;
        (f(r), f(g), f(b))
    };
    let darken = |(r, g, b): (u64, u64, u64), t: f64| {
        let f = |c: u64| (c as f64 * (1.0 - t)) as u64;
        (f(r), f(g), f(b))
    };

    // readable text colour on the dominant panel, WCAG contrast. prefer the
    // vibrant accent when it stands out enough, else plain black or white
    let lum = |(r, g, b): (u64, u64, u64)| {
        let f = |c: u64| {
            let c = c as f64 / 255.0;
            if c <= 0.03928 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b)
    };
    let contrast = |a, b| {
        let (la, lb) = (lum(a), lum(b));
        let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
        (hi + 0.05) / (lo + 0.05)
    };
    let black = (0u64, 0u64, 0u64);
    let white = (255u64, 255u64, 255u64);
    // text and accent read against base, the panel's mid tone
    let bw = if contrast(base, black) >= contrast(base, white) {
        black
    } else {
        white
    };
    let text = if contrast(base, vibrant) >= 3.0 {
        vibrant
    } else {
        bw
    };

    // accent keeps the vibrant hue but nudges toward bw until it's clearly seen
    let mix = |a: (u64, u64, u64), b: (u64, u64, u64), t: f64| {
        let f = |x: u64, y: u64| (x as f64 + (y as f64 - x as f64) * t) as u64;
        (f(a.0, b.0), f(a.1, b.1), f(a.2, b.2))
    };
    let mut accent = vibrant;
    let mut step = 0;
    while contrast(base, accent) < 3.0 && step < 10 {
        accent = mix(accent, bw, 0.3);
        step += 1;
    }

    Some([
        ("average", hex((ar / total, ag / total, ab / total))),
        ("dominant", hex(dominant)),
        ("vibrant", hex(vibrant)),
        ("base", hex(base)),
        ("grad1", hex(lighten(base, 0.16))),
        ("grad2", hex(darken(base, 0.4))),
        ("light", hex(lighten(base, 0.35))),
        ("dark", hex(darken(base, 0.45))),
        ("text", hex(text)),
        ("accent", hex(accent)),
    ])
}

// asset path where root is relative to plugin <slug>/assets/
#[derive(Default)]
struct AssetImport {
    title: Option<String>,
    filter_name: Option<String>,
    extensions: Vec<String>,
    path: Option<String>,
    name: Option<String>,
}

const MAX_IMPORTED_ASSET_BYTES: u64 = 64 * 1024 * 1024;

/// a file name that is safe to create inside the assets folder
fn asset_file_name(name: &str) -> Option<String> {
    let name = name.rsplit(['/', '\\']).next()?.trim();
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let cleaned = cleaned.trim_matches(['.', ' ']).to_string();
    (!cleaned.is_empty()).then_some(cleaned)
}

/// `dir/name`, or `name (2)`, `name (3)`... when another file already has
/// that name. A file with the same contents is reused instead.
fn free_asset_name(dir: &std::path::Path, name: &str, bytes: &[u8]) -> String {
    let path = std::path::Path::new(name);
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or(name);
    let ext = path.extension().and_then(|s| s.to_str());
    for n in 1.. {
        let candidate = match (n, ext) {
            (1, _) => name.to_string(),
            (_, Some(ext)) => format!("{stem} ({n}).{ext}"),
            (_, None) => format!("{stem} ({n})"),
        };
        match std::fs::read(dir.join(&candidate)) {
            Ok(existing) if existing == bytes => return candidate,
            Ok(_) => continue,
            Err(_) if dir.join(&candidate).exists() => continue,
            Err(_) => return candidate,
        }
    }
    unreachable!()
}

/// Ok(None) when the file dialog was cancelled
fn import_asset(assets_dir: &std::path::Path, request: AssetImport) -> Result<Option<String>, String> {
    let extensions: Vec<String> = request
        .extensions
        .iter()
        .map(|ext| ext.trim().trim_start_matches('.').to_ascii_lowercase())
        .filter(|ext| !ext.is_empty())
        .collect();
    let source = match request.path {
        Some(path) => std::path::PathBuf::from(path),
        None => {
            let mut dialog = rfd::FileDialog::new();
            if let Some(title) = &request.title {
                dialog = dialog.set_title(title);
            }
            if !extensions.is_empty() {
                dialog = dialog.add_filter(
                    request.filter_name.as_deref().unwrap_or("Files"),
                    &extensions,
                );
            }
            match crate::winutil::parent_file_dialog(dialog).pick_file() {
                Some(path) => path,
                None => return Ok(None),
            }
        }
    };
    let wanted = request
        .name
        .or_else(|| source.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_default();
    let name = asset_file_name(&wanted).ok_or_else(|| format!("{wanted} is not a usable file name"))?;
    if !extensions.is_empty() {
        let ext = std::path::Path::new(&name)
            .extension()
            .map(|ext| ext.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        if !extensions.contains(&ext) {
            return Err(format!("{name} is not one of: {}", extensions.join(", ")));
        }
    }
    let meta = std::fs::metadata(&source)
        .map_err(|e| format!("could not read {}: {e}", source.display()))?;
    if !meta.is_file() {
        return Err(format!("{} is not a file", source.display()));
    }
    if meta.len() > MAX_IMPORTED_ASSET_BYTES {
        return Err(format!(
            "{} is larger than {} MB",
            source.display(),
            MAX_IMPORTED_ASSET_BYTES / 1024 / 1024
        ));
    }
    let bytes = std::fs::read(&source)
        .map_err(|e| format!("could not read {}: {e}", source.display()))?;
    std::fs::create_dir_all(assets_dir)
        .map_err(|e| format!("could not create the assets folder: {e}"))?;
    let name = free_asset_name(assets_dir, &name, &bytes);
    let target = assets_dir.join(&name);
    if !target.exists() {
        let temporary = assets_dir.join(format!(".{name}.importing"));
        std::fs::write(&temporary, &bytes)
            .and_then(|()| std::fs::rename(&temporary, &target))
            .map_err(|e| {
                let _ = std::fs::remove_file(&temporary);
                format!("could not copy into the assets folder: {e}")
            })?;
    }
    Ok(Some(name))
}

/// `hebnix.tv.show`'s options: `areas` is a list of {from=, to=, fit=}, and without one the
/// whole source fills the screen with `fit`. `page` is the page's pixel ratio.
fn tv_options(opts: Option<&Table>) -> mlua::Result<(Vec<crate::plugins::tv::Area>, Option<f32>)> {
    use crate::plugins::tv::{Area, Fit};
    let bad = |text: &str| mlua::Error::RuntimeError(format!("hebnix.tv.show: {text}"));
    let fit_of = |table: &Table, default: Fit| -> mlua::Result<Fit> {
        match table.get::<Option<String>>("fit")? {
            Some(name) => Fit::parse(&name).ok_or_else(|| bad("fit is \"stretch\", \"half\", \"whole\" or \"crop\"")),
            None => Ok(default),
        }
    };
    let box_of = |table: &Table, key: &str| -> mlua::Result<[f32; 4]> {
        match table.get::<Option<Vec<f32>>>(key)? {
            None => Ok([0.0, 0.0, 1.0, 1.0]),
            Some(values) => <[f32; 4]>::try_from(values)
                .ok()
                .filter(|v| v.iter().all(|n| n.is_finite() && n.abs() < 20000.0) && v[2] > 0.0 && v[3] > 0.0)
                .ok_or_else(|| bad(&format!("{key} is {{left, top, width, height}}"))),
        }
    };
    let whole = |fit| vec![Area { from: [0.0, 0.0, 1.0, 1.0], to: [0.0, 0.0, 1.0, 1.0], fit }];
    let Some(opts) = opts else { return Ok((whole(Fit::Stretch), None)) };
    let fit = fit_of(opts, Fit::Stretch)?;
    let page = opts.get::<Option<f32>>("page")?;
    if page.is_some_and(|ratio| !(ratio.is_finite() && ratio > 0.0 && ratio < 20.0)) {
        return Err(bad("page is the page's devicePixelRatio"));
    }
    let Some(list) = opts.get::<Option<Vec<Table>>>("areas")? else {
        if page.is_some() {
            return Err(bad("page needs areas"));
        }
        return Ok((whole(fit), None));
    };
    if list.is_empty() || list.len() > 8 {
        return Err(bad("areas takes 1 to 8 areas"));
    }
    let areas = list
        .iter()
        .map(|area| Ok(Area { from: box_of(area, "from")?, to: box_of(area, "to")?, fit: fit_of(area, fit)? }))
        .collect::<mlua::Result<Vec<_>>>()?;
    Ok((areas, page))
}

fn asset_path(plugin_dir: &std::path::Path, rel: &str) -> Result<std::path::PathBuf, String> {
    let root = plugin_dir.join("assets");
    let cleaned = rel.replace('\\', "/");
    let cleaned = cleaned.trim_start_matches('/');
    if cleaned.is_empty() {
        return Err("empty asset path".to_string());
    }
    for part in cleaned.split('/') {
        if part == ".." {
            return Err(format!("{rel} points outside the assets folder"));
        }
        // drive letters
        if part.contains(':') {
            return Err(format!("{rel} is not a plain relative path"));
        }
    }

    let root = root
        .canonicalize()
        .map_err(|_| "this plugin has no assets folder".to_string())?;
    let full = root
        .join(cleaned)
        .canonicalize()
        .map_err(|_| format!("{rel} was not found in the assets folder"))?;
    // symlinks detection
    if !full.starts_with(&root) {
        return Err(format!("{rel} points outside the assets folder"));
    }
    Ok(full)
}

fn is_http_url(path: &str) -> bool {
    path.starts_with("https://") || path.starts_with("http://")
}

/// cached asset bytes. a failed read is tried again next time, so a file added
/// while the plugin is running is picked up; it is only logged the first time.
fn load_asset(host: &HostCtx, rel: &str) -> Option<std::sync::Arc<[u8]>> {
    let cached = host.assets.borrow().get(rel).cloned();
    if let Some(Some(bytes)) = &cached {
        return Some(bytes.clone());
    }
    let failed_before = cached.is_some();
    let loaded = asset_path(&host.dir, rel)
        .and_then(|p| std::fs::read(&p).map_err(|e| format!("{rel}: {e}")));
    let entry = match loaded {
        Ok(bytes) => Some(std::sync::Arc::<[u8]>::from(bytes)),
        Err(e) => {
            if !failed_before {
                host.log(&e);
            }
            None
        }
    };
    host.assets
        .borrow_mut()
        .insert(rel.to_string(), entry.clone());
    entry
}

/// resolve a writable path under the plugin's own assets/ folder, rejecting
/// any .. or drive-letter escape. unlike asset_path this doesn't require the
/// file to exist, so it's usable for writes.
fn writable_asset_path(plugin_dir: &std::path::Path, rel: &str) -> Option<std::path::PathBuf> {
    let cleaned = rel.replace('\\', "/");
    let cleaned = cleaned.trim_start_matches('/');
    if cleaned.is_empty() {
        return None;
    }
    for part in cleaned.split('/') {
        if part == ".." || part.contains(':') {
            return None;
        }
    }
    Some(plugin_dir.join("assets").join(cleaned))
}

/// write bytes to a file under the plugin's own assets/ (creating parents).
fn write_asset(plugin_dir: &std::path::Path, rel: &str, data: &[u8]) -> bool {
    let Some(path) = writable_asset_path(plugin_dir, rel) else {
        return false;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    std::fs::write(path, data).is_ok()
}

/// remove every file directly inside assets/<rel> (the directory itself stays).
fn clear_asset_dir(plugin_dir: &std::path::Path, rel: &str) -> bool {
    let Some(dir) = writable_asset_path(plugin_dir, rel) else {
        return false;
    };
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return false;
    };
    let mut ok = true;
    for e in entries.flatten() {
        let p = e.path();
        if p.is_file() && std::fs::remove_file(&p).is_err() {
            ok = false;
        }
    }
    ok
}

#[cfg(target_os = "windows")]
fn shell_open(target: &str) -> bool {
    #[cfg(target_os = "windows")]
use windows::Win32::UI::Shell::ShellExecuteW;
    #[cfg(target_os = "windows")]
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let verb: Vec<u16> = "open\0".encode_utf16().collect();
    let file: Vec<u16> = format!("{target}\0").encode_utf16().collect();
    let hinst = unsafe {
        ShellExecuteW(
            None,
            windows::core::PCWSTR(verb.as_ptr()),
            windows::core::PCWSTR(file.as_ptr()),
            windows::core::PCWSTR::null(),
            windows::core::PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    hinst.0 as usize > 32
}

#[cfg(target_os = "linux")]
fn shell_open(target: &str) -> bool {
    std::process::Command::new("xdg-open")
        .arg(target)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .is_ok()
}

// Current-Ui stack

thread_local! {
    static UI_STACK: RefCell<Vec<*mut egui::Ui>> = const { RefCell::new(Vec::new()) };
}

/// run f with ui as the current target for plugin ui calls
pub fn with_ui_scope<R>(ui: &mut egui::Ui, f: impl FnOnce() -> R) -> R {
    UI_STACK.with(|stack| stack.borrow_mut().push(ui as *mut egui::Ui));
    let result = f();
    UI_STACK.with(|stack| {
        stack.borrow_mut().pop();
    });
    result
}

/// current Ui, None if called outside a render scope
fn with_current_ui<R>(f: impl FnOnce(&mut egui::Ui) -> R) -> Option<R> {
    UI_STACK.with(|stack| {
        let ptr = stack.borrow().last().copied();
        // SAFETY: the pointer is only on the stack for the duration of
        // `with_ui_scope`, during which the &mut egui::Ui outlives all Lua
        // calls made inside it (everything is single-threaded).
        ptr.map(|p| unsafe { f(&mut *p) })
    })
}

/// serialize to lua with None becoming nil. mlua otherwise maps None to a
/// "null" light-userdata (NOT nil), which breaks checks like res.error ~= nil.
pub fn to_lua<T: serde::Serialize>(lua: &Lua, value: &T) -> mlua::Result<LuaValue> {
    lua.to_value_with(
        value,
        SerializeOptions::new()
            .serialize_none_to_null(false)
            .serialize_unit_to_null(false),
    )
}

pub(crate) fn tracker_client() -> &'static TrackerClient {
    static CLIENT: OnceLock<TrackerClient> = OnceLock::new();
    CLIENT.get_or_init(TrackerClient::default)
}

fn xinput_controllers(lua: &Lua) -> mlua::Result<Option<Table>> {
    use hebnix_sdk::input::xinput as xi;

    let list = lua.create_table()?;
    let mut output_index = 1;
    for user_index in 0..4 {
        let Some(state) = xi::get_xinput_state(user_index) else {
            continue;
        };
        let axis = |value: i16| {
            if value >= 0 {
                value as f32 / i16::MAX as f32
            } else {
                value as f32 / 32768.0
            }
        };
        let pad = lua.create_table()?;
        pad.set("id", format!("xinput-{user_index}"))?;
        pad.set("name", format!("XInput Controller {}", user_index + 1))?;
        pad.set("kind", "xinput")?;
        pad.set("lx", axis(state.thumb_lx))?;
        pad.set("ly", axis(state.thumb_ly))?;
        pad.set("rx", axis(state.thumb_rx))?;
        pad.set("ry", axis(state.thumb_ry))?;
        pad.set("lt", state.left_trigger as f32 / 255.0)?;
        pad.set("rt", state.right_trigger as f32 / 255.0)?;
        pad.set("btn_south", state.is_pressed(xi::XINPUT_A))?;
        pad.set("btn_east", state.is_pressed(xi::XINPUT_B))?;
        pad.set("btn_west", state.is_pressed(xi::XINPUT_X))?;
        pad.set("btn_north", state.is_pressed(xi::XINPUT_Y))?;
        pad.set("dpad_up", state.is_pressed(xi::XINPUT_DPAD_UP))?;
        pad.set("dpad_down", state.is_pressed(xi::XINPUT_DPAD_DOWN))?;
        pad.set("dpad_left", state.is_pressed(xi::XINPUT_DPAD_LEFT))?;
        pad.set("dpad_right", state.is_pressed(xi::XINPUT_DPAD_RIGHT))?;
        pad.set("bumper_l", state.is_pressed(xi::XINPUT_LB))?;
        pad.set("bumper_r", state.is_pressed(xi::XINPUT_RB))?;
        pad.set("trigger_l", state.left_trigger > 30)?;
        pad.set("trigger_r", state.right_trigger > 30)?;
        pad.set("stick_l", state.is_pressed(xi::XINPUT_LS))?;
        pad.set("stick_r", state.is_pressed(xi::XINPUT_RS))?;
        pad.set("select", state.is_pressed(xi::XINPUT_SELECT))?;
        pad.set("start", state.is_pressed(xi::XINPUT_START))?;
        pad.set("touchpad", false)?;
        pad.set("meta", false)?;
        list.set(output_index, pad)?;
        output_index += 1;
    }

    Ok((output_index > 1).then_some(list))
}

// Async player-profile fetches shared across plugins; results are pollable from Lua

const ASYNC_PROFILE_RESULT_TTL: Duration = Duration::from_secs(15);

enum AsyncStats {
    Pending,
    Done {
        stats: hebnix_sdk::tracker::PlayerStats,
        completed_at: Instant,
    },
}

fn profile_result_needs_refresh(result: Option<&AsyncStats>) -> bool {
    match result {
        None => true,
        Some(AsyncStats::Pending) => false,
        Some(AsyncStats::Done { completed_at, .. }) => {
            completed_at.elapsed() >= ASYNC_PROFILE_RESULT_TTL
        }
    }
}

fn async_stats() -> &'static std::sync::Mutex<std::collections::HashMap<String, AsyncStats>> {
    static MAP: OnceLock<std::sync::Mutex<std::collections::HashMap<String, AsyncStats>>> =
        OnceLock::new();
    MAP.get_or_init(Default::default)
}

/// Requests handled by the profile worker; both resolve to PlayerStats.
enum FetchSpec {
    /// full StatsAPI PrimaryId, e.g. "Steam|76561198..|0"
    PrimaryId { pid: String, name: String },
    /// Supported platform slug + platform account ID.
    Profile { slug: String, identifier: String },
}

/// Single worker thread for profile requests. Results
/// land in async_stats under the request key.
fn stats_queue() -> &'static crossbeam_channel::Sender<(String, FetchSpec)> {
    static QUEUE: OnceLock<crossbeam_channel::Sender<(String, FetchSpec)>> = OnceLock::new();
    QUEUE.get_or_init(|| {
        let (tx, rx) = crossbeam_channel::unbounded::<(String, FetchSpec)>();
        std::thread::Builder::new()
            .name("tracker-worker".into())
            .spawn(move || {
                while let Ok((key, spec)) = rx.recv() {
                    let run = |spec: &FetchSpec| match spec {
                        FetchSpec::PrimaryId { pid, name } => tracker_client().refresh(pid, name),
                        FetchSpec::Profile { slug, identifier } => {
                            tracker_client().refresh_profile(slug, identifier)
                        }
                    };
                    let result = run(&spec);
                    let stats = result.unwrap_or_else(|e| {
                        tracing::warn!("profile fetch '{key}' refused: {e}");
                        hebnix_sdk::tracker::PlayerStats {
                            primary_id: key.clone(),
                            error: Some(e),
                            ..Default::default()
                        }
                    });
                    if let Some(err) = &stats.error {
                        tracing::info!("profile fetch '{key}' error: {err}");
                    }
                    async_stats().lock().unwrap().insert(
                        key,
                        AsyncStats::Done {
                            stats,
                            completed_at: Instant::now(),
                        },
                    );
                }
            })
            .ok();
        tx
    })
}

enum AsyncLog {
    Pending,
    Done(hebnix_sdk::log::LogInfo),
}

fn async_log() -> &'static std::sync::Mutex<std::collections::HashMap<String, AsyncLog>> {
    static MAP: OnceLock<std::sync::Mutex<std::collections::HashMap<String, AsyncLog>>> =
        OnceLock::new();
    MAP.get_or_init(Default::default)
}

/// single worker a verify=true parse waits on the stats api and the psynet
/// config, they are too slow for the ui thread lua runs on
fn log_queue() -> &'static crossbeam_channel::Sender<(String, bool)> {
    static QUEUE: OnceLock<crossbeam_channel::Sender<(String, bool)>> = OnceLock::new();
    QUEUE.get_or_init(|| {
        let (tx, rx) = crossbeam_channel::unbounded::<(String, bool)>();
        std::thread::Builder::new()
            .name("launch-log-worker".into())
            .spawn(move || {
                while let Ok((key, verify)) = rx.recv() {
                    let info = hebnix_sdk::log::parse_launch_log(None, verify, "INT");
                    async_log()
                        .lock()
                        .unwrap()
                        .insert(key, AsyncLog::Done(info));
                }
            })
            .ok();
        tx
    })
}

enum AsyncSaveSummary {
    Pending,
    Done {
        path: std::path::PathBuf,
        result: Result<hebnix_sdk::save_file::SaveData, String>,
    },
}

fn async_save_summary()
-> &'static std::sync::Mutex<std::collections::HashMap<String, AsyncSaveSummary>> {
    static MAP: OnceLock<std::sync::Mutex<std::collections::HashMap<String, AsyncSaveSummary>>> =
        OnceLock::new();
    MAP.get_or_init(Default::default)
}

/// single worker: find_save_file (can scan platform profile dirs) + decrypt
/// + parse is real work, too slow for the ui thread lua runs on (same
/// reasoning as log_queue above).
fn save_summary_queue() -> &'static crossbeam_channel::Sender<(String, Option<std::path::PathBuf>)>
{
    static QUEUE: OnceLock<crossbeam_channel::Sender<(String, Option<std::path::PathBuf>)>> =
        OnceLock::new();
    QUEUE.get_or_init(|| {
        let (tx, rx) = crossbeam_channel::unbounded::<(String, Option<std::path::PathBuf>)>();
        std::thread::Builder::new()
            .name("save-summary-worker".into())
            .spawn(move || {
                while let Ok((key, path)) = rx.recv() {
                    let resolved = path.or_else(|| hebnix_sdk::save_file::find_save_file(None));
                    let done = match resolved {
                        Some(path) => {
                            let result = hebnix_sdk::save_file::load(&path, false)
                                .map_err(|e| e.to_string());
                            AsyncSaveSummary::Done { path, result }
                        }
                        None => AsyncSaveSummary::Done {
                            path: std::path::PathBuf::new(),
                            result: Err("no .save file found".to_string()),
                        },
                    };
                    async_save_summary().lock().unwrap().insert(key, done);
                }
            })
            .ok();
        tx
    })
}

use std::io::Cursor;
fn play_audio(
    bytes: std::sync::Arc<[u8]>,
    volume: f32,
    tx: crossbeam_channel::Sender<AppMsg>,
    plugin_name: String,
) {
    std::thread::spawn(move || {
        let log = |msg: &str| {
            let _ = tx.send(AppMsg::Log(format!("[{}] {}", plugin_name, msg)));
        };

        let Ok((_stream, stream_handle)) = OutputStream::try_default() else {
            log("Audio Error: Failed to open default audio output stream.");
            return;
        };

        let Ok(sink) = Sink::try_new(&stream_handle) else {
            log("Audio Error: Failed to create audio sink.");
            return;
        };

        let cursor = Cursor::new(bytes.to_vec());
        let source = match Decoder::new(cursor) {
            Ok(s) => s,
            Err(e) => {
                log(&format!(
                    "Audio Error: Failed to decode file (Did you enable the feature in Cargo.toml?): {}",
                    e
                ));
                return;
            }
        };

        sink.set_volume(volume);
        sink.append(source);
        sink.sleep_until_end();
    });
}

/// Optional Lua body to a JSON object for plugin Stats API commands.
fn lua_body_to_json(lua: &Lua, body: Option<LuaValue>) -> serde_json::Value {
    match body {
        None | Some(LuaValue::Nil) => serde_json::json!({}),
        Some(v) => match lua.from_value::<serde_json::Value>(v) {
            Ok(serde_json::Value::Array(a)) if a.is_empty() => serde_json::json!({}),
            Ok(json) => json,
            Err(_) => serde_json::json!({}),
        },
    }
}

/// normalize platform names to profile service slugs
fn normalize_slug(platform: &str) -> String {
    match platform.trim().to_lowercase().as_str() {
        "steam" => "steam",
        "epic" | "epicgames" => "epic",
        "xbl" | "xbox" | "xboxone" => "xboxone",
        "psn" | "ps4" | "ps5" | "playstation" => "psn",
        "switch" | "nintendo" => "switch",
        other => return other.to_string(),
    }
    .to_string()
}

// Async bind capture (one capture at a time is plenty)

enum CaptureState {
    Idle,
    Pending,
    Done(Option<String>),
}

fn capture_state() -> &'static std::sync::Mutex<CaptureState> {
    static STATE: OnceLock<std::sync::Mutex<CaptureState>> = OnceLock::new();
    STATE.get_or_init(|| std::sync::Mutex::new(CaptureState::Idle))
}

// ui.keybind capture: the widget waiting (plugin slug and setting) and, once done, the bind
// (None for a timeout or Esc).
static KEYBIND_CAPTURE: std::sync::Mutex<Option<(String, Option<Option<String>>)>> = std::sync::Mutex::new(None);

/// Start waiting for widget `id`'s key or controller button, unless one is already waiting.
fn keybind_start(id: &str, ctx: Option<egui::Context>) {
    let mut capture = KEYBIND_CAPTURE.lock().unwrap_or_else(|e| e.into_inner());
    // a finished capture nobody took (its settings were closed) does not block a new one
    if capture.as_ref().is_some_and(|(_, done)| done.is_none()) { return; }
    *capture = Some((id.to_owned(), None));
    let id = id.to_owned();
    std::thread::spawn(move || {
        let bind = hebnix_sdk::input::detect_any_hotkey(Some(Duration::from_secs(10)))
            .map(|bind| hebnix_sdk::input::bind_to_string(&bind))
            .filter(|bind| !matches!(bind.as_str(), "esc" | "escape"));
        if let Ok(mut capture) = KEYBIND_CAPTURE.lock() { *capture = Some((id, Some(bind))); }
        if let Some(ctx) = ctx { ctx.request_repaint(); }
    });
}

/// Widget `id`'s finished capture, taken: Some(Some(bind)) for a press, Some(None) for none.
/// Then whether it is still waiting and whether any widget is waiting.
fn keybind_poll(id: &str) -> (Option<Option<String>>, bool, bool) {
    let mut capture = KEYBIND_CAPTURE.lock().unwrap_or_else(|e| e.into_inner());
    let result = match capture.as_ref() {
        Some((owner, Some(_))) if owner == id => capture.take().and_then(|(_, result)| result),
        _ => None,
    };
    let waiting = capture.as_ref().is_some_and(|(owner, done)| owner == id && done.is_none());
    (result, waiting, capture.as_ref().is_some_and(|(_, done)| done.is_none()))
}

fn parse_hex_color(s: &str) -> Option<egui::Color32> {
    let s = s.trim().trim_start_matches('#');
    // the slices below would cut a longer character in half
    if !s.is_ascii() {
        return None;
    }
    match s.len() {
        6 => {
            let r = u8::from_str_radix(&s[0..2], 16).ok()?;
            let g = u8::from_str_radix(&s[2..4], 16).ok()?;
            let b = u8::from_str_radix(&s[4..6], 16).ok()?;
            Some(egui::Color32::from_rgb(r, g, b))
        }
        8 => {
            let r = u8::from_str_radix(&s[0..2], 16).ok()?;
            let g = u8::from_str_radix(&s[2..4], 16).ok()?;
            let b = u8::from_str_radix(&s[4..6], 16).ok()?;
            let a = u8::from_str_radix(&s[6..8], 16).ok()?;
            Some(egui::Color32::from_rgba_unmultiplied(r, g, b, a))
        }
        _ => None,
    }
}

fn opt_f32(opts: &Option<Table>, key: &str, default: f32) -> f32 {
    opts.as_ref()
        .and_then(|t| t.get::<f32>(key).ok())
        .unwrap_or(default)
}

fn opt_bool(opts: &Option<Table>, key: &str, default: bool) -> bool {
    opts.as_ref()
        .and_then(|t| t.get::<bool>(key).ok())
        .unwrap_or(default)
}

fn opt_num(opts: &Option<Table>, key: &str) -> Option<f32> {
    opts.as_ref().and_then(|t| t.get::<f32>(key).ok())
}

/// browser UA, reqwest's default gets 403'd by some hosts
fn http_client() -> &'static reqwest::blocking::Client {
    static CLIENT: OnceLock<reqwest::blocking::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(10))
            .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36")
            .build()
            .unwrap_or_default()
    })
}

/// status 0 when it never landed
fn send_req(req: reqwest::blocking::RequestBuilder) -> (u16, String) {
    match req.send() {
        Ok(res) => (res.status().as_u16(), res.text().unwrap_or_default()),
        Err(e) => (0, e.to_string()),
    }
}

/// like send_req but returns the body as raw bytes (byte-safe for binary, e.g.
/// protobuf) plus response headers as a JSON object string (lowercased keys).
/// status 0 / "{}" when the request never landed.
fn send_req_full(req: reqwest::blocking::RequestBuilder) -> (u16, Vec<u8>, String) {
    match req.send() {
        Ok(res) => {
            let status = res.status().as_u16();
            let mut map = serde_json::Map::new();
            for (k, v) in res.headers().iter() {
                if let Ok(s) = v.to_str() {
                    map.insert(
                        k.as_str().to_lowercase(),
                        serde_json::Value::String(s.to_string()),
                    );
                }
            }
            let headers = serde_json::to_string(&map).unwrap_or_else(|_| "{}".to_string());
            let body = res.bytes().map(|b| b.to_vec()).unwrap_or_default();
            (status, body, headers)
        }
        Err(e) => (0, e.to_string().into_bytes(), "{}".to_string()),
    }
}

// P-256 / ES256 signing (for plugins that speak DPoP etc.)

/// load a P-256 signing key from a PKCS#8 key, PEM or DER.
fn load_p256_signing(key: &[u8]) -> Option<p256::ecdsa::SigningKey> {
    use p256::pkcs8::DecodePrivateKey;
    if let Ok(s) = std::str::from_utf8(key) {
        if s.contains("BEGIN") {
            if let Ok(sk) = p256::ecdsa::SigningKey::from_pkcs8_pem(s) {
                return Some(sk);
            }
        }
    }
    p256::ecdsa::SigningKey::from_pkcs8_der(key).ok()
}

/// ES256 signature (SHA-256 + ECDSA P-256), returned as the 64-byte fixed
/// r||s form JWS/DPoP expects. None if the key can't be parsed.
fn p256_sign(key: &[u8], msg: &[u8]) -> Option<Vec<u8>> {
    use p256::ecdsa::{Signature, signature::Signer};
    let sk = load_p256_signing(key)?;
    let sig: Signature = sk.sign(msg);
    Some(sig.to_bytes().to_vec())
}

/// the public key as an uncompressed SEC1 point: 65 bytes, 0x04 || x || y.
fn p256_public(key: &[u8]) -> Option<Vec<u8>> {
    let sk = load_p256_signing(key)?;
    Some(
        sk.verifying_key()
            .to_encoded_point(false)
            .as_bytes()
            .to_vec(),
    )
}

// generic websocket for plugins (ws_connect_async / ws_send / ws_close)

enum WsCmd {
    Send(String),
    Close,
}

/// a connection's number, so an old one can't be mistaken for its replacement
type WsEntry = (u64, std::sync::mpsc::Sender<WsCmd>);

/// live plugin websocket connections, keyed by "slug\0id" -> command channel.
fn ws_registry() -> &'static std::sync::Mutex<std::collections::HashMap<String, WsEntry>> {
    static R: OnceLock<std::sync::Mutex<std::collections::HashMap<String, WsEntry>>> =
        OnceLock::new();
    R.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

fn ws_is_current(key: &str, number: u64) -> bool {
    ws_registry().lock().unwrap().get(key).is_some_and(|entry| entry.0 == number)
}

/// forgets connection `number`; false when it was already replaced or its plugin unloaded
fn ws_forget(key: &str, number: u64) -> bool {
    let mut registry = ws_registry().lock().unwrap();
    let current = registry.get(key).is_some_and(|entry| entry.0 == number);
    if current {
        registry.remove(key);
    }
    current
}

/// ends every connection of a plugin that is being unloaded
pub fn ws_drop_all(slug: &str) {
    let prefix = ws_key(slug, "");
    ws_registry().lock().unwrap().retain(|key, _| !key.starts_with(&prefix));
}

fn ws_key(slug: &str, id: &str) -> String {
    format!("{slug}\u{0}{id}")
}

fn set_ws_read_timeout(
    socket: &mut tungstenite::WebSocket<tungstenite::stream::MaybeTlsStream<std::net::TcpStream>>,
    dur: Duration,
) {
    use tungstenite::stream::MaybeTlsStream;
    match socket.get_ref() {
        MaybeTlsStream::Plain(s) => {
            let _ = s.set_read_timeout(Some(dur));
        }
        MaybeTlsStream::NativeTls(s) => {
            let _ = s.get_ref().set_read_timeout(Some(dur));
        }
        _ => {}
    }
}

/// open a websocket on a background thread. delivers PluginWsOpen, then a
/// PluginWsMessage per text/binary frame, then PluginWsClose. reads with a
/// short timeout so ws_send / ws_close and server pings are serviced promptly.
fn ws_connect(tx: Sender<AppMsg>, slug: String, id: String, url: String) {
    let (cmd_tx, cmd_rx) = std::sync::mpsc::channel::<WsCmd>();
    let key = ws_key(&slug, &id);
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let number = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    ws_registry().lock().unwrap().insert(key.clone(), (number, cmd_tx));

    std::thread::spawn(move || {
        let mut socket = match tungstenite::connect(&url) {
            Ok((s, _resp)) => s,
            Err(e) => {
                if ws_forget(&key, number) {
                    let _ = tx.send(AppMsg::PluginWsClose {
                        slug,
                        id,
                        reason: format!("connect failed: {e}"),
                    });
                }
                return;
            }
        };
        if !ws_is_current(&key, number) {
            let _ = socket.close(None);
            return;
        }
        set_ws_read_timeout(&mut socket, Duration::from_millis(200));
        let _ = tx.send(AppMsg::PluginWsOpen {
            slug: slug.clone(),
            id: id.clone(),
        });

        let reason = 'outer: loop {
            // outgoing: sends + close requests from the plugin
            loop {
                match cmd_rx.try_recv() {
                    Ok(WsCmd::Send(text)) => {
                        let _ = socket.send(tungstenite::Message::Text(text));
                    }
                    Ok(WsCmd::Close) => {
                        let _ = socket.close(None);
                        break 'outer "closed by plugin".to_string();
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        let _ = socket.close(None);
                        break 'outer "handle dropped".to_string();
                    }
                }
            }
            // incoming (times out periodically -> WouldBlock, which we ignore)
            match socket.read() {
                Ok(tungstenite::Message::Text(t)) => {
                    let _ = tx.send(AppMsg::PluginWsMessage {
                        slug: slug.clone(),
                        id: id.clone(),
                        data: t,
                    });
                }
                Ok(tungstenite::Message::Binary(b)) => {
                    let _ = tx.send(AppMsg::PluginWsMessage {
                        slug: slug.clone(),
                        id: id.clone(),
                        data: String::from_utf8_lossy(&b).into_owned(),
                    });
                }
                Ok(tungstenite::Message::Ping(p)) => {
                    let _ = socket.send(tungstenite::Message::Pong(p));
                }
                Ok(tungstenite::Message::Close(_)) => {
                    break 'outer "server closed".to_string();
                }
                Ok(_) => {}
                Err(tungstenite::Error::Io(e))
                    if e.kind() == std::io::ErrorKind::WouldBlock
                        || e.kind() == std::io::ErrorKind::TimedOut => {}
                Err(e) => {
                    break 'outer format!("error: {e}");
                }
            }
        };
        if ws_forget(&key, number) {
            let _ = tx.send(AppMsg::PluginWsClose { slug, id, reason });
        }
    });
}

fn ws_send_cmd(slug: &str, id: &str, cmd: WsCmd) -> bool {
    if let Some((_, tx)) = ws_registry().lock().unwrap().get(&ws_key(slug, id)) {
        tx.send(cmd).is_ok()
    } else {
        false
    }
}

/// separate client with redirects disabled — needed for OAuth flows (e.g.
/// PSN's NPSSO exchange) that 302-redirect with the payload (an auth code)
/// in the Location header itself; http_client()'s default policy follows
/// redirects automatically, which would silently discard that header and
/// hand back the followed-to page's body instead.
fn http_client_no_redirect() -> &'static reqwest::blocking::Client {
    static CLIENT: OnceLock<reqwest::blocking::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36")
            .build()
            .unwrap_or_default()
    })
}

/// like send_req but returns the response's Location header instead of the
/// body — status 0 (empty location) when the request never landed.
fn send_req_location(req: reqwest::blocking::RequestBuilder) -> (u16, String) {
    match req.send() {
        Ok(res) => {
            let status = res.status().as_u16();
            let location = res
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default()
                .to_string();
            (status, location)
        }
        Err(_) => (0, String::new()),
    }
}

/// like send_req but preserves raw bytes instead of decoding as UTF-8 text —
/// res.text() mangles/truncates binary responses (e.g. avatar images), since
/// it forces the body into a Rust String. status 0 when it never landed.
fn send_req_bytes(req: reqwest::blocking::RequestBuilder) -> (u16, Vec<u8>) {
    match req.send() {
        Ok(res) => {
            let status = res.status().as_u16();
            let body = res.bytes().map(|b| b.to_vec()).unwrap_or_default();
            (status, body)
        }
        Err(e) => (0, e.to_string().into_bytes()),
    }
}

/// posts a multipart/form-data body. fields are plain text, files map a
/// field name to a local path and get read off disk. status 0 if the
/// request never landed or a file couldn't be read.
fn send_multipart_req(
    url: &str,
    fields: Option<std::collections::HashMap<String, String>>,
    files: Option<std::collections::HashMap<String, String>>,
    headers: Option<std::collections::HashMap<String, String>>,
) -> (u16, String) {
    let mut form = reqwest::blocking::multipart::Form::new();

    if let Some(fields) = fields {
        for (k, v) in fields {
            form = form.text(k, v);
        }
    }

    if let Some(files) = files {
        for (field_name, path) in files {
            form = match form.file(field_name, &path) {
                Ok(f) => f,
                Err(e) => return (0, format!("failed to read file '{path}': {e}")),
            };
        }
    }

    let mut req = http_client().post(url).multipart(form);
    if let Some(hdrs) = headers {
        for (k, v) in hdrs {
            req = req.header(k, v);
        }
    }

    send_req(req)
}

// hebnix.screen: read colours off the Rocket League window.
// coordinates are window pixels from the top-left, the same space draw.* uses.
// the capture starts on the first call and stops ~10s after the last one.
//
//   screen.available()                          -> bool
//   screen.size()                               -> w, h (nil if no frame)
//   screen.pixel(x, y)                          -> r, g, b (nil if no frame)
//   screen.average(x, y, w, h)                  -> r, g, b
//   screen.match_color(x, y, w, h, r, g, b, tol) -> 0..1 share of matching pixels
//   screen.cursor()                             -> x, y of the mouse in window pixels
fn install_screen_api(lua: &Lua, hebnix: &Table) -> mlua::Result<()> {
    use crate::screen::service;

    fn frame() -> Option<std::sync::Arc<crate::screen::Frame>> {
        service()?.frame()
    }
    fn px(v: f64) -> i32 {
        v.round() as i32
    }

    let screen = lua.create_table()?;
    screen.set(
        "available",
        lua.create_function(|_, ()| Ok(frame().is_some()))?,
    )?;
    screen.set(
        "size",
        lua.create_function(|_, ()| {
            Ok(match frame() {
                Some(f) => (Some(f.width), Some(f.height)),
                None => (None, None),
            })
        })?,
    )?;
    screen.set(
        "pixel",
        lua.create_function(|_, (x, y): (f64, f64)| {
            Ok(match frame().and_then(|f| f.pixel(px(x), px(y))) {
                Some((r, g, b)) => (Some(r), Some(g), Some(b)),
                None => (None, None, None),
            })
        })?,
    )?;
    screen.set(
        "average",
        lua.create_function(|_, (x, y, w, h): (f64, f64, f64, f64)| {
            Ok(
                match frame().and_then(|f| f.average(px(x), px(y), px(w), px(h))) {
                    Some((r, g, b)) => (Some(r), Some(g), Some(b)),
                    None => (None, None, None),
                },
            )
        })?,
    )?;
    screen.set(
        "match_color",
        lua.create_function(
            |_, (x, y, w, h, r, g, b, tol): (f64, f64, f64, f64, u8, u8, u8, Option<u8>)| {
                Ok(frame().and_then(|f| {
                    f.match_color(px(x), px(y), px(w), px(h), (r, g, b), tol.unwrap_or(20))
                }))
            },
        )?,
    )?;
    screen.set(
        "cursor",
        lua.create_function(|_, ()| {
            #[cfg(target_os = "windows")]
            {
                let Some((left, top, _, _)) = hebnix_sdk::process::get_rocket_league_window_rect()
                else {
                    return Ok((None, None));
                };
                let mut p = windows::Win32::Foundation::POINT::default();
                if unsafe { windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut p) }.is_err() {
                    return Ok((None, None));
                }
                Ok((Some(p.x - left), Some(p.y - top)))
            }
            #[cfg(target_os = "linux")]
            {
                // linux-port: the compositor gives the cursor (Hyprland, KDE,
                // X11 desktops), relative to RL's window rect. That rect can be in
                // logical units on a scaled monitor while frames are in the
                // window's real pixels, so scale it onto the frame when they differ
                let Some((left, top, right, bottom)) =
                    hebnix_sdk::process::get_rocket_league_window_rect()
                else {
                    return Ok((None, None));
                };
                let Some((mut x, mut y)) = hebnix_sdk::process::cursor_in_rl_window() else {
                    return Ok((None, None));
                };
                let (rect_w, rect_h) = (right - left, bottom - top);
                if let Some(f) = frame()
                    && rect_w > 0
                    && rect_h > 0
                    && (f.width as i32 != rect_w || f.height as i32 != rect_h)
                {
                    x = x * f.width as i32 / rect_w;
                    y = y * f.height as i32 / rect_h;
                }
                Ok((Some(x), Some(y)))
            }
        })?,
    )?;
    hebnix.set("screen", screen)?;
    Ok(())
}

const UI_TABLE_REGISTRY: &str = "hebnix_ui_table";
const DRAW_TABLE_REGISTRY: &str = "hebnix_draw_table";

/// install the hebnix global + build the ui bridge table
pub fn install_api(lua: &Lua, host: Rc<HostCtx>) -> mlua::Result<()> {
    let hebnix = lua.create_table()?;

    // Logging
    {
        let host = Rc::clone(&host);
        hebnix.set(
            "log",
            lua.create_function(move |_, args: Variadic<LuaValue>| {
                let parts: Vec<String> = args
                    .iter()
                    .map(|v| match v {
                        LuaValue::String(s) => s.to_string_lossy().to_string(),
                        other => format!("{other:?}"),
                    })
                    .collect();
                host.log(&parts.join(" "));
                Ok(())
            })?,
        )?;
    }

    // Process-local plugin communication variables. Registration is owned by
    // the calling plugin, while reads and writes are intentionally shared.
    {
        let cvar = lua.create_table()?;

        let register_host = Rc::clone(&host);
        cvar.set(
            "register",
            lua.create_function(move |_, name: String| {
                let result = register_host.shared.borrow_mut().cvars.register(
                    &name,
                    &register_host.slug,
                    Rc::clone(&register_host.store),
                );
                if let Err(error) = &result {
                    register_host.log(&format!("Error: {error}."));
                }
                Ok(result.is_ok())
            })?,
        )?;

        let set_host = Rc::clone(&host);
        cvar.set(
            "set",
            lua.create_function(move |_, (name, value): (String, LuaValue)| {
                let value = match value {
                    LuaValue::String(value) => {
                        CvarValue::String(value.to_string_lossy().to_string())
                    }
                    LuaValue::Integer(value) => CvarValue::Integer(value),
                    LuaValue::Number(value) if value.is_finite() => CvarValue::Number(value),
                    _ => {
                        set_host.log(&format!(
                            "Error: cvar '{name}' only accepts strings and finite numbers."
                        ));
                        return Ok(false);
                    }
                };
                let result = set_host.shared.borrow_mut().cvars.set(&name, value);
                if let Err(error) = &result {
                    set_host.log(&format!("Error: {error}."));
                }
                Ok(result.is_ok())
            })?,
        )?;

        let get_host = Rc::clone(&host);
        cvar.set(
            "get",
            lua.create_function(move |lua, name: String| {
                let value = get_host.shared.borrow().cvars.get(&name);
                match value {
                    None => Ok((LuaValue::Nil, Some("not_registered"))),
                    Some(None) => Ok((LuaValue::Nil, Some("unset"))),
                    Some(Some(CvarValue::String(value))) => {
                        Ok((LuaValue::String(lua.create_string(value)?), None))
                    }
                    Some(Some(CvarValue::Integer(value))) => Ok((LuaValue::Integer(value), None)),
                    Some(Some(CvarValue::Number(value))) => Ok((LuaValue::Number(value), None)),
                }
            })?,
        )?;

        let delete_host = Rc::clone(&host);
        cvar.set(
            "delete",
            lua.create_function(move |_, name: String| {
                let result = delete_host
                    .shared
                    .borrow_mut()
                    .cvars
                    .delete(&name, &delete_host.slug);
                if let Err(error) = &result {
                    delete_host.log(&format!("Error: {error}."));
                }
                Ok(result.is_ok())
            })?,
        )?;

        hebnix.set("cvar", cvar)?;
    }

    // Persisted settings
    {
        let host = Rc::clone(&host);
        hebnix.set(
            "get_bool",
            lua.create_function(move |_, (key, default): (String, Option<bool>)| {
                Ok(host.store.borrow().get_bool(&key, default.unwrap_or(false)))
            })?,
        )?;
    }
    {
        let host = Rc::clone(&host);
        hebnix.set(
            "get_string",
            lua.create_function(move |_, (key, default): (String, Option<String>)| {
                Ok(host
                    .store
                    .borrow()
                    .get_string(&key, default.as_deref().unwrap_or("")))
            })?,
        )?;
    }
    {
        let host = Rc::clone(&host);
        hebnix.set(
            "get_number",
            lua.create_function(move |_, (key, default): (String, Option<f64>)| {
                Ok(host.store.borrow().get_number(&key, default.unwrap_or(0.0)))
            })?,
        )?;
    }
    {
        let host = Rc::clone(&host);
        hebnix.set(
            "set",
            lua.create_function(move |_, (key, value): (String, LuaValue)| {
                let mut store = host.store.borrow_mut();
                match value {
                    LuaValue::Boolean(b) => store.set_bool(&key, b),
                    LuaValue::Integer(i) => store.set_number(&key, i as f64),
                    LuaValue::Number(n) => store.set_number(&key, n),
                    LuaValue::String(s) => store.set_string(&key, &s.to_string_lossy()),
                    other => {
                        return Err(mlua::Error::runtime(format!(
                            "hebnix.set: unsupported value type {}",
                            other.type_name()
                        )));
                    }
                }
                Ok(())
            })?,
        )?;
    }

    // App state
    {
        let host = Rc::clone(&host);
        hebnix.set(
            "is_gui_open",
            lua.create_function(move |_, ()| Ok(host.shared.borrow().is_gui_open))?,
        )?;
    }
    {
        let host = Rc::clone(&host);
        hebnix.set(
            "in_match",
            lua.create_function(move |_, ()| Ok(host.shared.borrow().in_match))?,
        )?;
    }
    {
        let host = Rc::clone(&host);
        hebnix.set(
            "rl_connected",
            lua.create_function(move |_, ()| Ok(host.shared.borrow().rl_connected))?,
        )?;
    }
    // whether the game's window has the focus, so a plugin's keys don't act while typing elsewhere
    hebnix.set(
        "rl_focused",
        lua.create_function(|_, ()| Ok(hebnix_sdk::process::is_rocket_league_focused()))?,
    )?;

    // Rocket League config editing. Only the allowlisted files in the same
    // directory as DefaultStatsAPI.ini are ever reachable from Lua.
    {
        let host = Rc::clone(&host);
        hebnix.set(
            "rl_read_config",
            lua.create_function(move |lua, filename: String| {
                let config_dir = host.shared.borrow().rl_config_dir.clone();
                let Some(path) = rl_config_path(&config_dir, &filename) else {
                    return Ok(LuaValue::Nil);
                };
                match std::fs::read(path) {
                    Ok(content) => Ok(LuaValue::String(lua.create_string(&content)?)),
                    Err(_) => Ok(LuaValue::Nil),
                }
            })?,
        )?;
    }
    {
        let host = Rc::clone(&host);
        hebnix.set(
            "rl_write_config",
            lua.create_function(move |_, (filename, content): (String, mlua::String)| {
                let config_dir = host.shared.borrow().rl_config_dir.clone();
                Ok(write_rl_config(
                    &config_dir,
                    &filename,
                    content.as_bytes().as_ref(),
                ))
            })?,
        )?;
    }
    {
        let host = Rc::clone(&host);
        hebnix.set(
            "rl_config_exists",
            lua.create_function(move |_, filename: String| {
                let config_dir = host.shared.borrow().rl_config_dir.clone();
                Ok(rl_config_path(&config_dir, &filename).is_some_and(|path| path.is_file()))
            })?,
        )?;
    }
    {
        let host = Rc::clone(&host);
        hebnix.set(
            "rl_restore",
            lua.create_function(move |_, ()| {
                let config_dir = host.shared.borrow().rl_config_dir.clone();
                Ok(restore_rl_configs(&config_dir))
            })?,
        )?;
    }

    // Synthetic keyboard input.
    //
    // input.send taps arbitrary keys and is disabled while a match is in
    // progress, so it can't be turned into a gameplay macro (jump/boost/flip
    // sequences, etc). chat.send is a separate, narrower endpoint that only
    // opens a chat channel, types a message, and hits enter — that's allowed
    // mid-match because sending chat isn't a competitive advantage, it's the
    // point of the feature.
    let input = lua.create_table()?;
    {
        let host = Rc::clone(&host);
        input.set(
            "send",
            lua.create_function(move |_, keys: Variadic<String>| {
                if host.shared.borrow().in_match {
                    return Err(mlua::Error::runtime(
                        "hebnix.input.send is disabled while a match is in progress",
                    ));
                }
                if !hebnix_sdk::process::is_rocket_league_focused() {
                    return Err(mlua::Error::runtime(
                        "hebnix.input.send requires Rocket League to be focused",
                    ));
                }
                for key in keys.iter() {
                    if !hebnix_sdk::process::is_rocket_league_focused() {
                        return Err(mlua::Error::runtime(
                            "hebnix.input.send stopped because Rocket League lost focus",
                        ));
                    }
                    if !hebnix_sdk::input::tap_key(key) {
                        return Err(mlua::Error::runtime(format!(
                            "hebnix.input.send: unknown key '{key}'"
                        )));
                    }
                }
                Ok(())
            })?,
        )?;
    }
    hebnix.set("input", input)?;

    // hebnix.chat.send(channel, message)
    // channel is "global", "team" or "party".
    // Opens that chat channel, types the message, hits enter.
    // Uses whatever key the player actually has that channel bound to
    // (read from their save file), not the T/Y/U defaults — so this still
    // works if they've rebound chat. Keyboard binds only, controller chat
    // binds aren't read.
    let chat = lua.create_table()?;
    chat.set(
        "send",
        lua.create_function(|_, (channel, message): (String, String)| {
            if !hebnix_sdk::process::is_rocket_league_focused() {
                return Err(mlua::Error::runtime(
                    "hebnix.chat.send requires Rocket League to be focused",
                ));
            }
            let channel = channel.to_lowercase();
            if !matches!(channel.as_str(), "global" | "team" | "party") {
                return Err(mlua::Error::runtime(format!(
                    "hebnix.chat.send: unknown channel '{channel}', expected global, team or party"
                )));
            }
            let open_key = hebnix_sdk::input::chat_channel_bind(&channel);
            hebnix_sdk::input::tap_key(&open_key);
            std::thread::sleep(Duration::from_millis(100));
            if !hebnix_sdk::process::is_rocket_league_focused() {
                return Err(mlua::Error::runtime(
                    "hebnix.chat.send stopped because Rocket League lost focus",
                ));
            }
            if !hebnix_sdk::input::type_text_while(&message, || {
                hebnix_sdk::process::is_rocket_league_focused()
            }) {
                return Err(mlua::Error::runtime(
                    "hebnix.chat.send stopped because Rocket League lost focus",
                ));
            }
            std::thread::sleep(Duration::from_millis(30));
            if !hebnix_sdk::process::is_rocket_league_focused() {
                return Err(mlua::Error::runtime(
                    "hebnix.chat.send stopped because Rocket League lost focus",
                ));
            }
            hebnix_sdk::input::tap_key("enter");
            Ok(())
        })?,
    )?;
    // hebnix.chat.history(limit?) -> the last `limit` exported messages (default 100),
    // oldest first, each { time, player, message }. Needs the chat export mod on.
    chat.set(
        "history",
        lua.create_function(|lua, limit: Option<usize>| {
            let text = std::fs::read_to_string(crate::patcher::chat_export::output_path()).unwrap_or_default();
            let mut messages: Vec<serde_json::Value> = text
                .lines()
                .rev()
                .take(limit.unwrap_or(100))
                .filter_map(|line| serde_json::from_str(line).ok())
                .collect();
            messages.reverse();
            to_lua(lua, &messages)
        })?,
    )?;
    {
        let host = Rc::clone(&host);
        // hebnix.chat.msg(text) -> true once queued on the local StatsAPI socket.
        chat.set("msg", lua.create_function(move |_, text: String| {
            let shared = host.shared.borrow();
            if !shared.local_chat_enabled {
                return Err(mlua::Error::RuntimeError("Turn on Chat functions and Extended plugins in Match Tools > Chat first. If it is on, close Rocket League so Hebnix can finish installing them.".into()));
            }
            let socket = shared.local_chat_socket.as_ref().ok_or_else(|| {
                mlua::Error::RuntimeError("Rocket League StatsAPI is disconnected.".into())
            })?;
            crate::patcher::chat_test::send(socket, &text).map_err(mlua::Error::RuntimeError)?;
            Ok(true)
        })?)?;
    }
    // hebnix.chat.say(text, channel?) -> true once queued. A real chat message from
    // you that other players see; channel "all" (default), "team" or "party".
    {
        let host = Rc::clone(&host);
        chat.set("say", lua.create_function(move |_, (text, channel): (String, Option<String>)| {
            let shared = host.shared.borrow();
            if !shared.local_chat_enabled {
                return Err(mlua::Error::RuntimeError("Turn on Chat functions and Extended plugins in Match Tools > Chat first. If it is on, close Rocket League so Hebnix can finish installing them.".into()));
            }
            let socket = shared.local_chat_socket.as_ref().ok_or_else(|| {
                mlua::Error::RuntimeError("Rocket League StatsAPI is disconnected.".into())
            })?;
            crate::patcher::chat_test::say(socket, &text, channel.as_deref().unwrap_or("all"))
                .map_err(mlua::Error::RuntimeError)?;
            Ok(true)
        })?)?;
    }
    hebnix.set("chat", chat)?;
    // hebnix.game.popup(title, body?) -> the social/challenge popup in the corner.
    // hebnix.game.notice(title, body?) -> the centred notice with an OK button; it takes
    // input until closed, and in a match it shows once the pause menu is open.
    // Both only show to you and need Chat functions and Extended plugins on.
    {
        use crate::patcher::chat_test::{Popup, send_popup};
        let game = lua.create_table()?;
        for (name, kind) in [("popup", Popup::Corner), ("notice", Popup::Notice)] {
            let host = Rc::clone(&host);
            game.set(name, lua.create_function(move |_, (title, body): (String, Option<String>)| {
                let shared = host.shared.borrow();
                if !shared.local_chat_enabled {
                    return Err(mlua::Error::RuntimeError("Turn on Chat functions and Extended plugins in Match Tools > Chat first. If it is on, close Rocket League so Hebnix can finish installing them.".into()));
                }
                let socket = shared.local_chat_socket.as_ref().ok_or_else(|| {
                    mlua::Error::RuntimeError("Rocket League StatsAPI is disconnected.".into())
                })?;
                send_popup(socket, kind, &title, body.as_deref().unwrap_or_default())
                    .map_err(mlua::Error::RuntimeError)?;
                Ok(true)
            })?)?;
        }
        // hebnix.game.notice(title, body?, {"Yes", "No"}) -> id. Up to 4 buttons replace OK;
        // the click arrives as on_game_event("NoticeButton", {data = {id, button, label}}).
        let host = Rc::clone(&host);
        let notice: mlua::Function = game.get("notice")?;
        game.set("notice", lua.create_function(move |lua, (title, body, buttons): (String, Option<String>, Option<Vec<String>>)| {
            let Some(buttons) = buttons else {
                return Ok(LuaValue::Boolean(notice.call::<bool>((title, body))?));
            };
            let shared = host.shared.borrow();
            if !shared.local_chat_enabled {
                return Err(mlua::Error::RuntimeError("Turn on Chat functions and Extended plugins in Match Tools > Chat first. If it is on, close Rocket League so Hebnix can finish installing them.".into()));
            }
            let socket = shared.local_chat_socket.as_ref().ok_or_else(|| {
                mlua::Error::RuntimeError("Rocket League StatsAPI is disconnected.".into())
            })?;
            crate::patcher::chat_test::send_button_notice(socket, &title, body.as_deref().unwrap_or_default(), &buttons)
                .map_err(mlua::Error::RuntimeError)
                .and_then(|id| Ok(LuaValue::String(lua.create_string(&id)?)))
        })?)?;
        hebnix.set("game", game)?;
    }
    // hebnix.map.load(name)       travel to a stock map, e.g. "Stadium_P", in freeplay
    // hebnix.workshop.list()      -> { {id, title, author, path}, ... } installed Workshop maps
    // hebnix.workshop.load(id)    travel to one of them
    // Need the Freeplay patch (Workshop Maps). Allowed online, as in BakkesMod; load a map
    // while connected to a match and you leave it.
    {
        let send = |host: &Rc<HostCtx>, target: String| -> mlua::Result<bool> {
            let shared = host.shared.borrow();
            let socket = shared.local_chat_socket.as_ref().filter(|s| s.connected()).ok_or_else(|| {
                mlua::Error::RuntimeError("Rocket League StatsAPI is disconnected.".into())
            })?;
            let command = crate::patcher::workshop_host::open_map(&shared.cooked_pc, &target)
                .map_err(mlua::Error::RuntimeError)?;
            socket.send_command(command).map_err(|e| mlua::Error::RuntimeError(e.to_string()))?;
            Ok(true)
        };
        let map = lua.create_table()?;
        let h = Rc::clone(&host);
        map.set("load", lua.create_function(move |_, name: String| send(&h, name))?)?;
        hebnix.set("map", map)?;
        let workshop = lua.create_table()?;
        let h = Rc::clone(&host);
        workshop.set("list", lua.create_function(move |lua, ()| {
            let cooked = h.shared.borrow().cooked_pc.clone();
            let maps: Vec<serde_json::Value> = crate::patcher::workshop_menu::ui_all_maps(&cooked)
                .iter()
                .map(|m| serde_json::json!({
                    "id": m.id.to_string(), "title": m.title, "author": m.author,
                    "path": m.path.to_string_lossy(),
                }))
                .collect();
            to_lua(lua, &maps)
        })?)?;
        let h = Rc::clone(&host);
        workshop.set("load", lua.create_function(move |_, id: String| {
            let cooked = h.shared.borrow().cooked_pc.clone();
            let map = crate::patcher::workshop_menu::ui_all_maps(&cooked)
                .into_iter()
                .find(|m| m.id.to_string() == id)
                .ok_or_else(|| mlua::Error::RuntimeError(format!("no installed Workshop map has id {id}")))?;
            send(&h, map.path.to_string_lossy().into_owned())
        })?)?;
        hebnix.set("workshop", workshop)?;
    }
    // hebnix.training.load(code)  open a custom training pack -> "TrainingPackLaunch" {Accepted}
    // Needs the Load training pack patch. Allowed online like the maps above, and leaves the match too.
    {
        let training = lua.create_table()?;
        let h = Rc::clone(&host);
        training.set("load", lua.create_function(move |_, code: String| {
            let shared = h.shared.borrow();
            let socket = shared.local_chat_socket.as_ref().filter(|s| s.connected()).ok_or_else(|| {
                mlua::Error::RuntimeError("Rocket League StatsAPI is disconnected.".into())
            })?;
            let command = crate::patcher::load_training_pack::open(&shared.cooked_pc, &code)
                .map_err(mlua::Error::RuntimeError)?;
            socket.send_command(command).map_err(|e| mlua::Error::RuntimeError(e.to_string()))?;
            Ok(true)
        })?)?;
        hebnix.set("training", training)?;
    }
    // hebnix.tv: a picture on the screens outside the stadium. Needs the Stadium TV patch.
    //   hebnix.tv.show(source, opts?)  source is an image in the plugin's assets folder, or a
    //                                  hebnix.capture handle. opts: {fit=, areas=, page=}
    //   hebnix.tv.off()
    //   hebnix.tv.status()             {showing, game, fps, page, page_found}
    //   hebnix.tv.script(asset)        serve a user script for the browser -> its address
    //   hebnix.tv.send(text)           to that script -> whether one is listening
    //   its answers arrive in on_ws_message("tv", text)
    {
        use crate::plugins::tv;
        let tv_table = lua.create_table()?;
        let h = Rc::clone(&host);
        tv_table.set("show", lua.create_function(move |_, (source, opts): (LuaValue, Option<Table>)| {
            if !crate::patcher::stadium_tv::installed(&h.shared.borrow().cooked_pc) {
                return Err(mlua::Error::RuntimeError("The Stadium TV patch isn't installed. Turn on Live Cosmetics, then close Rocket League so Hebnix can install it.".into()));
            }
            let source = match &source {
                LuaValue::String(rel) => {
                    let path = asset_path(&h.dir, &rel.to_str()?).map_err(mlua::Error::RuntimeError)?;
                    let image = image::open(&path)
                        .map_err(|e| mlua::Error::RuntimeError(format!("{}: {e}", path.display())))?;
                    // the screen shows far fewer pixels than this
                    let image = if image.width().max(image.height()) > 2048 { image.thumbnail(2048, 2048) } else { image };
                    tv::Source::Image(std::sync::Arc::new(image.to_rgb8()))
                }
                LuaValue::Integer(_) | LuaValue::Number(_) => {
                    let handle = source.as_i64().or_else(|| source.as_f64().map(|n| n as i64)).unwrap_or(0) as u64;
                    let feed = h.captures.feed(handle).ok_or_else(|| {
                        mlua::Error::RuntimeError("hebnix.tv.show: that window capture has been stopped".into())
                    })?;
                    tv::Source::Window(handle, feed)
                }
                _ => return Err(mlua::Error::RuntimeError("hebnix.tv.show needs an image in the assets folder or a hebnix.capture handle".into())),
            };
            let (areas, page) = tv_options(opts.as_ref())?;
            if page.is_some() && !matches!(source, tv::Source::Window(..)) {
                return Err(mlua::Error::RuntimeError("hebnix.tv.show: `page` is only for a window capture".into()));
            }
            tv::show(&h.slug, &h.tx, tv::Show { source, areas, page }).map_err(mlua::Error::RuntimeError)
        })?)?;
        let h = Rc::clone(&host);
        tv_table.set("off", lua.create_function(move |_, ()| {
            tv::off(&h.slug);
            Ok(())
        })?)?;
        let h = Rc::clone(&host);
        tv_table.set("status", lua.create_function(move |lua, ()| {
            let status = tv::status(&h.slug);
            let t = lua.create_table()?;
            t.set("showing", status.showing)?;
            t.set("game", status.game)?;
            t.set("fps", status.fps)?;
            t.set("page", status.page)?;
            t.set("page_found", status.page_found)?;
            Ok(t)
        })?)?;
        let h = Rc::clone(&host);
        tv_table.set("script", lua.create_function(move |_, rel: String| {
            let path = asset_path(&h.dir, &rel).map_err(mlua::Error::RuntimeError)?;
            let script = std::fs::read(&path).map_err(|e| mlua::Error::RuntimeError(format!("{rel}: {e}")))?;
            tv::serve_script(&h.slug, &h.tx, script).map_err(mlua::Error::RuntimeError)
        })?)?;
        let h = Rc::clone(&host);
        tv_table.set("send", lua.create_function(move |_, text: String| Ok(tv::send(&h.slug, text)))?)?;
        hebnix.set("tv", tv_table)?;
    }
    // Matchmaking, party and settings through the game's own menus. They need
    // Chat functions and Extended plugins on. Answers come back as on_game_event:
    //   hebnix.queue.start(playlist_id?)  queue that playlist, or what the Play menu has picked
    //   hebnix.queue.cancel()
    //   hebnix.queue.eta()                -> "QueueEta" {seconds}
    //   hebnix.party.create() / leave()   leave asks first, as the menu does
    //   hebnix.party.list()               -> "Party" {count, members = {names}}
    //   hebnix.party.kick(n) / join(n)    n is the member's place in that list, from 1
    //   hebnix.settings.set(id, value)    a user setting by its id, e.g. "CameraFOV"
    //   hebnix.settings.get(id)           -> "Setting" {id, value}
    //   hebnix.ball.predict(seconds)      -> "BallPrediction" {time, x, y, z, vx, vy, vz}, the ball that far ahead, 0 to 10
    //   hebnix.ball.path(seconds)         -> "BallPath" {step, points = {{x, y, z, vx, vy, vz}, ...}}, one point a step, 0.05 to 6
    //   hebnix.ball.show_path{seconds=, color="#rrggbb", marks=true}  the path drawn in game; show_path(false) hides it
    // Car events, only for your car: "Supersonic" {on} and "Landed".
    {
        let bridge = |name: &'static str, data: fn(LuaValue, LuaValue) -> mlua::Result<serde_json::Value>| {
            let host = Rc::clone(&host);
            lua.create_function(move |_, (a, b): (LuaValue, LuaValue)| {
                let shared = host.shared.borrow();
                if !shared.local_chat_enabled {
                    return Err(mlua::Error::RuntimeError("Turn on Chat functions and Extended plugins in Match Tools > Chat first. If it is on, close Rocket League so Hebnix can finish installing them.".into()));
                }
                let socket = shared.local_chat_socket.as_ref().ok_or_else(|| {
                    mlua::Error::RuntimeError("Rocket League StatsAPI is disconnected.".into())
                })?;
                crate::patcher::chat_test::send_bridge(socket, name, data(a, b)?).map_err(mlua::Error::RuntimeError)?;
                Ok(true)
            })
        };
        fn none(_: LuaValue, _: LuaValue) -> mlua::Result<serde_json::Value> { Ok(serde_json::json!({})) }
        fn text(value: &LuaValue, what: &str) -> mlua::Result<String> {
            match value {
                LuaValue::String(s) => Ok(s.to_str()?.to_string()),
                LuaValue::Integer(n) => Ok(n.to_string()),
                LuaValue::Number(n) => Ok(n.to_string()),
                LuaValue::Boolean(b) => Ok(b.to_string()),
                _ => Err(mlua::Error::runtime(format!("{what} is required"))),
            }
        }
        // a member's place, 1-based in Lua, 0-based in the game
        fn member(n: LuaValue, _: LuaValue) -> mlua::Result<serde_json::Value> {
            match n {
                LuaValue::Integer(n) if (1..=4).contains(&n) => Ok(serde_json::json!({ "Index": n - 1 })),
                _ => Err(mlua::Error::runtime("the member is a place in party.list(), 1 to 4")),
            }
        }
        let queue = lua.create_table()?;
        queue.set("start", bridge("HebnixQueue", |id, _| match id {
            LuaValue::Nil => Ok(serde_json::json!({ "Id": -1 })),
            LuaValue::Integer(id) if id >= 0 => Ok(serde_json::json!({ "Id": id })),
            _ => Err(mlua::Error::runtime("queue.start takes a playlist id, or nothing for the Play menu's picks")),
        })?)?;
        queue.set("cancel", bridge("HebnixQueueCancel", none)?)?;
        queue.set("eta", bridge("HebnixQueueEta", none)?)?;
        hebnix.set("queue", queue)?;
        let party = lua.create_table()?;
        party.set("create", bridge("HebnixPartyCreate", none)?)?;
        party.set("leave", bridge("HebnixPartyLeave", none)?)?;
        party.set("list", bridge("HebnixPartyList", none)?)?;
        party.set("kick", bridge("HebnixPartyKick", member)?)?;
        party.set("join", bridge("HebnixPartyJoin", member)?)?;
        hebnix.set("party", party)?;
        let settings = lua.create_table()?;
        settings.set("set", bridge("HebnixSettingSet", |id, value| {
            Ok(serde_json::json!({ "Id": text(&id, "the setting id")?, "Value": text(&value, "the value")? }))
        })?)?;
        settings.set("get", bridge("HebnixSettingGet", |id, _| Ok(serde_json::json!({ "Id": text(&id, "the setting id")? })))?)?;
        hebnix.set("settings", settings)?;
        let ball = lua.create_table()?;
        ball.set("predict", bridge("HebnixBallPredict", |seconds, _| match seconds {
            LuaValue::Integer(_) | LuaValue::Number(_) => {
                let seconds = match seconds { LuaValue::Integer(n) => n as f64, LuaValue::Number(n) => n, _ => 0.0 };
                if !(0.0..=10.0).contains(&seconds) {
                    return Err(mlua::Error::runtime("ball.predict takes seconds from 0 to 10"));
                }
                Ok(serde_json::json!({ "Time": format!("{seconds:.3}") }))
            }
            _ => Err(mlua::Error::runtime("ball.predict takes seconds from 0 to 10")),
        })?)?;
        fn path_seconds(value: &LuaValue, what: &str) -> mlua::Result<f64> {
            let seconds = match value { LuaValue::Integer(n) => *n as f64, LuaValue::Number(n) => *n, _ => -1.0 };
            if !(0.05..=6.0).contains(&seconds) {
                return Err(mlua::Error::runtime(format!("{what} takes seconds from 0.05 to 6")));
            }
            Ok(seconds)
        }
        ball.set("path", bridge("HebnixBallPath", |seconds, _| {
            Ok(serde_json::json!({ "Time": format!("{:.3}", path_seconds(&seconds, "ball.path")?) }))
        })?)?;
        // show_path{seconds=3, color="#rrggbb", marks=true}, or show_path(false) to hide it
        let show = bridge(BALL_SHOW, |options, _| {
            let LuaValue::Table(options) = options else {
                return Ok(ball_path_hidden());
            };
            let seconds = path_seconds(&options.get::<LuaValue>("seconds")?, "ball.show_path")?;
            let color = options.get::<Option<String>>("color")?.unwrap_or_else(|| "#32a0ff".into());
            let hex = color.trim_start_matches('#');
            let rgb = (hex.len() == 6).then(|| u32::from_str_radix(hex, 16).ok()).flatten()
                .ok_or_else(|| mlua::Error::runtime("ball.show_path's color is \"#rrggbb\""))?;
            let marks = options.get::<Option<bool>>("marks")?.unwrap_or(true);
            Ok(serde_json::json!({
                "Time": format!("{seconds:.3}"),
                "R": (rgb >> 16 & 0xff).to_string(), "G": (rgb >> 8 & 0xff).to_string(), "B": (rgb & 0xff).to_string(),
                "Marks": if marks { "1" } else { "" },
            }))
        })?;
        let host = Rc::clone(&host);
        ball.set("show_path", lua.create_function(move |_, (options, b): (LuaValue, LuaValue)| {
            let on = matches!(options, LuaValue::Table(_));
            let sent = show.call::<bool>((options, b))?;
            // the game keeps the path in its saved values, so the host takes it off when this plugin unloads
            let mut shared = host.shared.borrow_mut();
            if on {
                shared.ball_path_owner = Some(host.slug.clone());
            } else if shared.ball_path_owner.as_deref() == Some(host.slug.as_str()) {
                shared.ball_path_owner = None;
            }
            Ok(sent)
        })?)?;
        hebnix.set("ball", ball)?;
    }
    install_screen_api(lua, &hebnix)?;
    {
        let host = Rc::clone(&host);
        hebnix.set(
            "app_version",
            lua.create_function(move |_, ()| Ok(host.shared.borrow().app_version.clone()))?,
        )?;
    }
    {
        let host = Rc::clone(&host);
        hebnix.set(
            "slug",
            lua.create_function(move |_, ()| Ok(host.slug.clone()))?,
        )?;
    }
    // Absolute path to this plugin's own folder — same base used to
    // resolve draw.image/ui.image's relative paths (base_dir/plugins/
    // <slug>). Lua's plain io.* library has no notion of "the plugin's
    // folder" — it resolves relative paths against the process's
    // current working directory, which the host never chdir()s, so it
    // isn't reliably anything in particular. Plugins that need io.open
    // (e.g. writing a downloaded file before draw.image can show it)
    // should join this with a relative path instead of using a bare
    // relative path directly.
    {
        let host = Rc::clone(&host);
        hebnix.set(
            "plugin_dir",
            lua.create_function(move |_, ()| {
                let dir = crate::config::base_dir().join("plugins").join(&host.slug);
                Ok(dir.to_string_lossy().to_string())
            })?,
        )?;
    }

    // SDK helpers
    hebnix.set(
        "shorten_rank",
        lua.create_function(|_, rank: String| Ok(hebnix_sdk::utils::shorten_rank(&rank)))?,
    )?;
    hebnix.set(
        "tier_name",
        lua.create_function(|_, id: usize| Ok(hebnix_sdk::utils::get_tier_name(id).to_string()))?,
    )?;
    hebnix.set(
        "platform_tag",
        lua.create_function(|_, pid: String| {
            Ok(hebnix_sdk::utils::get_platform_tag(&pid).to_string())
        })?,
    )?;
    hebnix.set(
        "is_bot",
        lua.create_function(|_, pid: String| Ok(hebnix_sdk::utils::is_bot(&pid)))?,
    )?;
    hebnix.set(
        "is_bind_pressed",
        lua.create_function(|_, bind: String| Ok(hebnix_sdk::input::is_bind_pressed(&bind)))?,
    )?;
    // "(Xinput)" / "(Playstation)" / "(Dinput)" / "" (keyboard) - pair with
    // ui.bind_icon to show the user which input method a bind came from.
    hebnix.set(
        "bind_type_label",
        lua.create_function(|_, bind: String| {
            let label = hebnix_sdk::input::resolve_bind_string(&bind)
                .map(|b| crate::plugins::gamepad_icons::bind_type_label(&b))
                .unwrap_or("");
            Ok(label)
        })?,
    )?;
    // Rocket League's name for a Hebnix key name, for draw.input_key: "left ctrl" ->
    // "LeftControl", "num 1" -> "NumPadOne", "mouse_left" -> "LeftMouseButton". nil when the
    // game has no name for it (F13 and up, controller binds).
    hebnix.set(
        "key_game_name",
        lua.create_function(|_, name: String| Ok(hebnix_sdk::input::rl_keys::to_rl(&name)))?,
    )?;
    hebnix.set(
        "get_action_binds",
        lua.create_function(|lua, action: String| {
            let result = lua.create_table()?;
            for (index, bind) in hebnix_sdk::input::action_binds(&action).iter().enumerate() {
                result.set(index + 1, bind.clone())?;
            }
            Ok(result)
        })?,
    )?;
    hebnix.set(
        "is_action_pressed",
        lua.create_function(|_, action: String| Ok(hebnix_sdk::input::is_action_pressed(&action)))?,
    )?;
    hebnix.set(
        "ui_scale",
        lua.create_function(|_, ()| Ok(hebnix_sdk::input::ui_scale()))?,
    )?;
    hebnix.set(
        "refresh_action_binds",
        lua.create_function(|_, ()| {
            hebnix_sdk::input::clear_action_bind_cache();
            Ok(())
        })?,
    )?;
    hebnix.set(
        "monotonic_seconds",
        lua.create_function(|_, ()| {
            static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
            Ok(START
                .get_or_init(std::time::Instant::now)
                .elapsed()
                .as_secs_f64())
        })?,
    )?;

    // wall clock epoch millis, os.time in lua is whole seconds only
    hebnix.set(
        "unix_millis",
        lua.create_function(|_, ()| {
            Ok(std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as f64)
                .unwrap_or(0.0))
        })?,
    )?;

    // hebnix.car_input() -> the latest car input {frame, pitch, yaw, roll, steer, throttle, boost},
    // or nil. The game sends it when it changes, to plugins that name this call or the
    // "InputChange" event in their Lua (see manifest::wants_inputs). Not hebnix.input: that
    // table already holds the keyboard `send`.
    {
        let host = Rc::clone(&host);
        hebnix.set(
            "car_input",
            lua.create_function(move |lua, ()| match &host.shared.borrow().last_input {
                Some(input) => to_lua(lua, input),
                None => Ok(LuaValue::Nil),
            })?,
        )?;
    }

    // connected pads (Universal Analog Support)
    hebnix.set(
        "controllers",
        lua.create_function(|lua, ()| {
            if let Some(list) = xinput_controllers(lua)? {
                return Ok(list);
            }
            // Use a static OnceLock so the hardware context stays alive across frames
            static GAMEPADS: std::sync::OnceLock<std::sync::Mutex<gamepads::Gamepads>> =
                std::sync::OnceLock::new();
            let mut gp = GAMEPADS
                .get_or_init(|| std::sync::Mutex::new(gamepads::Gamepads::new()))
                .lock()
                .unwrap();

            // Poll hardware for fresh inputs
            gp.poll();

            let list = lua.create_table()?;
            let mut i = 1;

            for gamepad in gp.all() {
                let pad = lua.create_table()?;

                pad.set("id", format!("{:?}", gamepad.id()))?;
                pad.set("name", format!("Gamepad {:?}", gamepad.id()))?;
                pad.set("kind", "universal")?;

                // Analog Axes (-1.0 to 1.0)
                pad.set("lx", gamepad.left_stick_x())?;
                pad.set("ly", gamepad.left_stick_y())?;
                pad.set("rx", gamepad.right_stick_x())?;
                pad.set("ry", gamepad.right_stick_y())?;

                // Analog Triggers (0.0 to 1.0)
                pad.set("lt", gamepad.left_trigger())?;
                pad.set("rt", gamepad.right_trigger())?;

                // Standard SDL Mapped Buttons (Cross-Platform)
                pad.set(
                    "btn_south",
                    gamepad.is_currently_pressed(gamepads::Button::ActionDown),
                )?; // A / Cross
                pad.set(
                    "btn_east",
                    gamepad.is_currently_pressed(gamepads::Button::ActionRight),
                )?; // B / Circle
                pad.set(
                    "btn_west",
                    gamepad.is_currently_pressed(gamepads::Button::ActionLeft),
                )?; // X / Square
                pad.set(
                    "btn_north",
                    gamepad.is_currently_pressed(gamepads::Button::ActionUp),
                )?; // Y / Triangle

                pad.set(
                    "dpad_up",
                    gamepad.is_currently_pressed(gamepads::Button::DPadUp),
                )?;
                pad.set(
                    "dpad_down",
                    gamepad.is_currently_pressed(gamepads::Button::DPadDown),
                )?;
                pad.set(
                    "dpad_left",
                    gamepad.is_currently_pressed(gamepads::Button::DPadLeft),
                )?;
                pad.set(
                    "dpad_right",
                    gamepad.is_currently_pressed(gamepads::Button::DPadRight),
                )?;

                pad.set(
                    "bumper_l",
                    gamepad.is_currently_pressed(gamepads::Button::FrontLeftUpper),
                )?;
                pad.set(
                    "bumper_r",
                    gamepad.is_currently_pressed(gamepads::Button::FrontRightUpper),
                )?;
                pad.set(
                    "trigger_l",
                    gamepad.is_currently_pressed(gamepads::Button::FrontLeftLower),
                )?;
                pad.set(
                    "trigger_r",
                    gamepad.is_currently_pressed(gamepads::Button::FrontRightLower),
                )?;
                pad.set(
                    "stick_l",
                    gamepad.is_currently_pressed(gamepads::Button::LeftStick),
                )?;
                pad.set(
                    "stick_r",
                    gamepad.is_currently_pressed(gamepads::Button::RightStick),
                )?;
                // Center controls are exposed with neutral names so plugins
                // work with both DualShock/DualSense and Xbox layouts.
                pad.set(
                    "select",
                    gamepad.is_currently_pressed(gamepads::Button::LeftCenterCluster),
                )?;
                pad.set(
                    "start",
                    gamepad.is_currently_pressed(gamepads::Button::RightCenterCluster),
                )?;
                // SDL's standard mapping reports the DualShock touchpad
                // click as the Mode button. Xbox pads simply report false.
                pad.set(
                    "touchpad",
                    gamepad.is_currently_pressed(gamepads::Button::Mode),
                )?;

                list.set(i, pad)?;
                i += 1;
            }
            // the gamepads crate never sees a DualSense on windows, so read it
            // through winmm like the bind detection does
            #[cfg(target_os = "windows")]
            if i == 1
                && let Some(ds5) = hebnix_sdk::input::dinput::winmm_ds5_pad()
            {
                let held = |name: &str| ds5.pressed.contains(name);
                let [lx, ly, rx, ry, lt, rt] = ds5.axes;
                let pad = lua.create_table()?;
                pad.set("id", "winmm-ds5")?;
                pad.set("name", "DualSense")?;
                pad.set("kind", "dualsense")?;
                pad.set("lx", lx)?;
                pad.set("ly", ly)?;
                pad.set("rx", rx)?;
                pad.set("ry", ry)?;
                pad.set("lt", lt)?;
                pad.set("rt", rt)?;
                pad.set("btn_south", held("south"))?;
                pad.set("btn_east", held("east"))?;
                pad.set("btn_west", held("west"))?;
                pad.set("btn_north", held("north"))?;
                pad.set("dpad_up", held("dpad_up"))?;
                pad.set("dpad_down", held("dpad_down"))?;
                pad.set("dpad_left", held("dpad_left"))?;
                pad.set("dpad_right", held("dpad_right"))?;
                pad.set("bumper_l", held("l1"))?;
                pad.set("bumper_r", held("r1"))?;
                pad.set("trigger_l", held("l2"))?;
                pad.set("trigger_r", held("r2"))?;
                pad.set("stick_l", held("l3"))?;
                pad.set("stick_r", held("r3"))?;
                pad.set("select", held("select"))?;
                pad.set("start", held("start"))?;
                pad.set(
                    "touchpad",
                    ds5.raw.contains(&hebnix_sdk::input::bindings::DS5_TOUCHPAD_CODE),
                )?;
                pad.set("meta", held("mode"))?;
                list.set(1, pad)?;
            }
            Ok(list)
        })?,
    )?;

    // fullscreen / windowed / borderless, out of TASystemSettings.ini
    hebnix.set(
        "window_mode",
        lua.create_function(|_, ()| {
            Ok(hebnix_sdk::utils::system_settings::window_mode().map(|m| m.as_str().to_string()))
        })?,
    )?;

    // player ranks (blocking network call, cached per player)
    hebnix.set(
        "fetch_stats",
        lua.create_function(|lua, (primary_id, display_name): (String, String)| {
            match tracker_client().fetch(&primary_id, &display_name) {
                Ok(stats) => Ok(to_lua(lua, &stats)?),
                Err(_) => Ok(LuaValue::Nil),
            }
        })?,
    )?;
    hebnix.set(
        "cached_stats",
        lua.create_function(|lua, primary_id: String| {
            match tracker_client().get_cached(&primary_id) {
                Some(stats) => Ok(to_lua(lua, &stats)?),
                None => Ok(LuaValue::Nil),
            }
        })?,
    )?;

    {
        let host = Rc::clone(&host);
        hebnix.set(
            "list_assets",
            lua.create_function(move |lua, ()| {
                let assets_dir = host.dir.join("assets");
                let list = lua.create_table()?;
                let mut i = 1;

                if let Ok(entries) = std::fs::read_dir(assets_dir) {
                    for entry in entries.flatten() {
                        if let Ok(file_type) = entry.file_type() {
                            if file_type.is_file() {
                                if let Some(name) = entry.file_name().to_str() {
                                    list.set(i, name)?;
                                    i += 1;
                                }
                            }
                        }
                    }
                }
                Ok(list)
            })?,
        )?;
    }

    // copy a file into this plugin's assets folder: the one picked in a file
    // dialog, or opts.path. Result lands in on_asset_imported(req_id, name,
    // error), name being the file name inside assets/ (what list_assets
    // returns); both are nil when the dialog was cancelled.
    // opts: title, filter_name, extensions = {"png", ...}, path, name
    {
        let host = Rc::clone(&host);
        hebnix.set(
            "import_asset_async",
            lua.create_function(move |_, (req_id, opts): (String, Option<Table>)| {
                let mut request = AssetImport::default();
                if let Some(opts) = opts {
                    request.title = opts.get("title")?;
                    request.filter_name = opts.get("filter_name")?;
                    request.extensions = opts
                        .get::<Option<Vec<String>>>("extensions")?
                        .unwrap_or_default();
                    request.path = opts.get("path")?;
                    request.name = opts.get("name")?;
                }
                let assets_dir = host.dir.join("assets");
                let tx = host.tx.clone();
                let slug = host.slug.clone();
                std::thread::spawn(move || {
                    let (name, error) = match import_asset(&assets_dir, request) {
                        Ok(name) => (name, None),
                        Err(error) => (None, Some(error)),
                    };
                    let _ = tx.send(AppMsg::PluginAssetImported {
                        slug,
                        req_id,
                        name,
                        error,
                    });
                });
                Ok(())
            })?,
        )?;
    }

    // non-blocking rank fetch by StatsAPI PrimaryId ("Steam|..|0")
    // Poll with hebnix.stats_result(primary_id).
    hebnix.set(
        "fetch_stats_async",
        lua.create_function(|_, (primary_id, display_name): (String, String)| {
            if primary_id.is_empty() || hebnix_sdk::utils::is_bot(&primary_id) {
                return Ok(false);
            }
            let mut map = async_stats().lock().unwrap();
            if !profile_result_needs_refresh(map.get(&primary_id)) {
                return Ok(false); // pending or still fresh
            }
            map.insert(primary_id.clone(), AsyncStats::Pending);
            drop(map);
            let _ = stats_queue().send((
                primary_id.clone(),
                FetchSpec::PrimaryId {
                    pid: primary_id,
                    name: display_name,
                },
            ));
            Ok(true)
        })?,
    )?;

    // Non-blocking rank fetch by platform + platform id:
    //   hebnix.fetch_profile_async("steam", "76561198..")   -- id64
    //   hebnix.fetch_profile_async("epic", "account-id")
    // Returns the key to poll with hebnix.stats_result(key), or nil.
    hebnix.set(
        "fetch_profile_async",
        lua.create_function(|_, (platform, identifier): (String, String)| {
            let slug = normalize_slug(&platform);
            let identifier = identifier.trim().to_string();
            if slug.is_empty() || identifier.is_empty() {
                return Ok(None);
            }
            let key = format!("{slug}:{identifier}");
            let mut map = async_stats().lock().unwrap();
            if profile_result_needs_refresh(map.get(&key)) {
                map.insert(key.clone(), AsyncStats::Pending);
                drop(map);
                let _ = stats_queue().send((key.clone(), FetchSpec::Profile { slug, identifier }));
            }
            Ok(Some(key))
        })?,
    )?;

    // Returns nil (never requested), "pending", or a stats table (check
    // .error on it for failures).
    hebnix.set(
        "stats_result",
        lua.create_function(|lua, primary_id: String| {
            let map = async_stats().lock().unwrap();
            match map.get(&primary_id) {
                None => Ok(LuaValue::Nil),
                Some(AsyncStats::Pending) => Ok(LuaValue::String(lua.create_string("pending")?)),
                Some(AsyncStats::Done { stats, .. }) => Ok(to_lua(lua, stats)?),
            }
        })?,
    )?;

    hebnix.set(
        "clear_stats_cache",
        lua.create_function(|_, ()| {
            async_stats().lock().unwrap().clear();
            tracker_client().clear_cache();
            Ok(())
        })?,
    )?;

    // The detected platform of the running game ("steam" / "epic" / "").
    {
        let host = Rc::clone(&host);
        hebnix.set(
            "detected_platform",
            lua.create_function(move |_, ()| Ok(host.shared.borrow().platform.clone()))?,
        )?;
    }
    hebnix.set("rlapi", crate::plugins::rlapi::api_table(lua)?)?;

    // Audio Control
    let audio = lua.create_table()?;
    {
        let host = Rc::clone(&host);
        audio.set(
            "play",
            lua.create_function(move |_, (path, volume): (String, Option<f32>)| {
                let Some(bytes) = load_asset(&host, &path) else {
                    host.log(&format!("Audio file not found: {}", path));
                    return Ok(false);
                };

                let vol = volume.unwrap_or(1.0).clamp(0.0, 5.0);

                play_audio(
                    bytes,
                    vol,
                    host.tx.clone(),
                    host.display_name.borrow().clone(),
                );

                Ok(true)
            })?,
        )?;
    }
    hebnix.set("audio", audio)?;

    // Read UTF-8 text bundled beneath a plugin's assets directory.  This keeps
    // plugin data files sandboxed while allowing small lookup tables.
    {
        let host = Rc::clone(&host);
        hebnix.set(
            "read_asset_text",
            lua.create_function(move |_, path: String| {
                let Some(bytes) = load_asset(&host, &path) else {
                    return Ok(None::<String>);
                };
                Ok(std::str::from_utf8(&bytes).ok().map(str::to_owned))
            })?,
        )?;
    }

    // Names directly inside a folder beneath the plugin's assets directory, such as a plugin's
    // theme folders. Folders come back with a trailing "/". An empty path lists assets/ itself.
    {
        let host = Rc::clone(&host);
        hebnix.set(
            "list_asset_dir",
            lua.create_function(move |lua, rel: Option<String>| {
                let list = lua.create_table()?;
                let Ok(root) = host.dir.join("assets").canonicalize() else {
                    return Ok(list);
                };
                let rel = rel.unwrap_or_default();
                let dir = if rel.trim_matches(['/', '\\']).is_empty() {
                    root
                } else {
                    match asset_path(&host.dir, &rel) {
                        Ok(path) => path,
                        Err(_) => return Ok(list),
                    }
                };
                let Ok(entries) = std::fs::read_dir(dir) else {
                    return Ok(list);
                };
                let mut names: Vec<String> = entries
                    .flatten()
                    .filter_map(|entry| {
                        let kind = entry.file_type().ok()?;
                        if kind.is_symlink() {
                            return None;
                        }
                        let name = entry.file_name().to_str()?.to_owned();
                        Some(if kind.is_dir() { format!("{name}/") } else { name })
                    })
                    .collect();
                names.sort();
                for (i, name) in names.into_iter().enumerate() {
                    list.set(i + 1, name)?;
                }
                Ok(list)
            })?,
        )?;
    }

    // Pixel size of an image bundled beneath the plugin's assets directory, as
    // { width = w, height = h }, or nil when it can't be read.
    {
        let host = Rc::clone(&host);
        hebnix.set(
            "image_size",
            lua.create_function(move |lua, rel: String| {
                let Ok(path) = asset_path(&host.dir, &rel) else {
                    return Ok(LuaValue::Nil);
                };
                let Ok((width, height)) = image::image_dimensions(path) else {
                    return Ok(LuaValue::Nil);
                };
                let size = lua.create_table()?;
                size.set("width", width)?;
                size.set("height", height)?;
                Ok(LuaValue::Table(size))
            })?,
        )?;
    }

    // Non-blocking bind capture (keyboard, XInput or PlayStation button).
    hebnix.set(
        "capture_bind_async",
        lua.create_function(|_, timeout: Option<f64>| {
            {
                let mut state = capture_state().lock().unwrap();
                if matches!(*state, CaptureState::Pending) {
                    return Ok(false);
                }
                *state = CaptureState::Pending;
            }
            let timeout = Duration::from_secs_f64(timeout.filter(|t| t.is_finite()).unwrap_or(10.0).clamp(1.0, 60.0));
            std::thread::spawn(move || {
                let result = hebnix_sdk::input::detect_any_hotkey(Some(timeout))
                    .map(|bind| hebnix_sdk::input::bind_to_string(&bind));
                *capture_state().lock().unwrap() = CaptureState::Done(result);
            });
            Ok(true)
        })?,
    )?;

    // Returns (status, bind): ("idle", nil) / ("pending", nil) /
    // ("done", "tab") / ("timeout", nil). "done"/"timeout" reset to idle.
    hebnix.set(
        "capture_bind_result",
        lua.create_function(|_, ()| {
            let mut state = capture_state().lock().unwrap();
            match &*state {
                CaptureState::Idle => Ok(("idle".to_string(), None::<String>)),
                CaptureState::Pending => Ok(("pending".to_string(), None)),
                CaptureState::Done(result) => {
                    let out = match result {
                        Some(bind) => ("done".to_string(), Some(bind.clone())),
                        None => ("timeout".to_string(), None),
                    };
                    *state = CaptureState::Idle;
                    Ok(out)
                }
            }
        })?,
    )?;

    hebnix.set(
        "parse_launch_log",
        lua.create_function(|lua, verify: Option<bool>| {
            let info = hebnix_sdk::log::parse_launch_log(None, verify.unwrap_or(true), "INT");
            to_lua(lua, &info)
        })?,
    )?;

    // Launch.log verify=true (default) confirms the match against the stats
    // api Returns the key to poll with hebnix.launch_log_result(key).
    hebnix.set(
        "parse_launch_log_async",
        lua.create_function(|_, verify: Option<bool>| {
            let verify = verify.unwrap_or(true);
            let key = format!("launchlog:{verify}");
            let mut map = async_log().lock().unwrap();
            if !map.contains_key(&key) {
                map.insert(key.clone(), AsyncLog::Pending);
                drop(map);
                let _ = log_queue().send((key.clone(), verify));
            }
            Ok(key)
        })?,
    )?;

    // Returns nil (never requested), "pending", or the log table.
    hebnix.set(
        "launch_log_result",
        lua.create_function(|lua, key: String| {
            let map = async_log().lock().unwrap();
            match map.get(&key) {
                None => Ok(LuaValue::Nil),
                Some(AsyncLog::Pending) => Ok(LuaValue::String(lua.create_string("pending")?)),
                Some(AsyncLog::Done(info)) => Ok(to_lua(lua, info)?),
            }
        })?,
    )?;

    // cleans the parseso the next _async call re-reads the log
    hebnix.set(
        "clear_launch_log",
        lua.create_function(|_, ()| {
            async_log().lock().unwrap().clear();
            Ok(())
        })?,
    )?;

    // Process detection
    hebnix.set(
        "find_rocket_league",
        lua.create_function(|lua, ()| match hebnix_sdk::process::find_rocket_league() {
            Some(rl) => {
                let t = lua.create_table()?;
                t.set("pid", rl.pid)?;
                t.set("exe_path", rl.exe_path.to_string_lossy().to_string())?;
                t.set("root_dir", rl.root_dir.to_string_lossy().to_string())?;
                t.set("platform", rl.platform.as_str())?;
                t.set(
                    "save_data_path",
                    rl.save_data_path.to_string_lossy().to_string(),
                )?;
                Ok(LuaValue::Table(t))
            }
            None => Ok(LuaValue::Nil),
        })?,
    )?;
    hebnix.set(
        "rocket_league_window_rect",
        lua.create_function(|lua, ()| {
            let Some((left, top, right, bottom)) =
                hebnix_sdk::process::get_rocket_league_window_rect()
            else {
                return Ok(LuaValue::Nil);
            };
            let rect = lua.create_table()?;
            rect.set("left", left)?;
            rect.set("top", top)?;
            rect.set("right", right)?;
            rect.set("bottom", bottom)?;
            Ok(LuaValue::Table(rect))
        })?,
    )?;

    // save file access. blocking: decrypt + parse takes a
    // moment, so call from a button/on_load, not every frame.
    hebnix.set(
        "find_save_file",
        lua.create_function(|_, ()| {
            Ok(
                hebnix_sdk::save_file::find_save_file(None)
                    .map(|p| p.to_string_lossy().to_string()),
            )
        })?,
    )?;
    hebnix.set(
        "load_save_summary",
        lua.create_function(|lua, path: Option<String>| {
            let path = match path.map(std::path::PathBuf::from) {
                Some(p) => p,
                None => match hebnix_sdk::save_file::find_save_file(None) {
                    Some(p) => p,
                    None => {
                        let t = lua.create_table()?;
                        t.set("error", "no .save file found")?;
                        return Ok(LuaValue::Table(t));
                    }
                },
            };
            match hebnix_sdk::save_file::load(&path, false) {
                Ok(save) => Ok(LuaValue::Table(build_save_summary(lua, &save, &path)?)),
                Err(e) => {
                    let t = lua.create_table()?;
                    t.set("error", e.to_string())?;
                    Ok(LuaValue::Table(t))
                }
            }
        })?,
    )?;

    // non-blocking load_save_summary: call from on_tick without stalling the
    // ui thread. Returns a key to poll with hebnix.save_summary_result(key).
    // Like parse_launch_log_async, a key that's already pending/done is left
    // alone - call hebnix.clear_save_summary_cache() first to force a fresh
    // read (e.g. on your own refresh timer).
    hebnix.set(
        "load_save_summary_async",
        lua.create_function(|_, path: Option<String>| {
            let path = path.map(std::path::PathBuf::from);
            let key = format!(
                "savesummary:{}",
                path.as_deref()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_default()
            );
            let mut map = async_save_summary().lock().unwrap();
            if !map.contains_key(&key) {
                map.insert(key.clone(), AsyncSaveSummary::Pending);
                drop(map);
                let _ = save_summary_queue().send((key.clone(), path));
            }
            Ok(key)
        })?,
    )?;

    // Returns nil (never requested), "pending", or the summary table (same
    // shape as load_save_summary, including an "error" field on failure).
    hebnix.set(
        "save_summary_result",
        lua.create_function(|lua, key: String| {
            let map = async_save_summary().lock().unwrap();
            match map.get(&key) {
                None => Ok(LuaValue::Nil),
                Some(AsyncSaveSummary::Pending) => {
                    Ok(LuaValue::String(lua.create_string("pending")?))
                }
                Some(AsyncSaveSummary::Done { path, result }) => match result {
                    Ok(save) => Ok(LuaValue::Table(build_save_summary(lua, save, path)?)),
                    Err(e) => {
                        let t = lua.create_table()?;
                        t.set("error", e.clone())?;
                        Ok(LuaValue::Table(t))
                    }
                },
            }
        })?,
    )?;

    // clears the cache so the next _async call re-reads the save file
    hebnix.set(
        "clear_save_summary_cache",
        lua.create_function(|_, ()| {
            async_save_summary().lock().unwrap().clear();
            Ok(())
        })?,
    )?;

    hebnix.set(
        "find_save_accounts",
        lua.create_function(|lua, ()| {
            to_lua(lua, &hebnix_sdk::save_file::find_save_accounts(None))
        })?,
    )?;
    hebnix.set(
        "find_save_files",
        lua.create_function(|lua, ()| {
            let files = lua.create_table()?;
            let Some(dir) = hebnix_sdk::save_file::detect_save_data_path() else {
                return Ok(files);
            };
            let mut paths: Vec<_> = std::fs::read_dir(dir)
                .into_iter()
                .flatten()
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| {
                    path.is_file() && path.extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("save"))
                })
                .collect();
            // Plugins that select the first file should get the same newest-first
            // fallback as find_save_file/find_save_accounts and owned items.
            paths.sort_by_cached_key(|path| {
                (
                    std::cmp::Reverse(
                        std::fs::metadata(path)
                            .and_then(|meta| meta.modified())
                            .unwrap_or(std::time::UNIX_EPOCH),
                    ),
                    path.clone(),
                )
            });
            for (index, path) in paths.iter().enumerate() {
                files.set(index + 1, path.to_string_lossy().to_string())?;
            }
            Ok(files)
        })?,
    )?;
    hebnix.set(
        "load_save_configuration",
        lua.create_function(|lua, path: Option<String>| {
            let Some(path) = path
                .map(std::path::PathBuf::from)
                .or_else(|| hebnix_sdk::save_file::find_save_file(None))
            else {
                let result = lua.create_table()?;
                result.set("error", "no .save file found")?;
                return Ok(result);
            };
            let result = lua.create_table()?;
            result.set("path", path.to_string_lossy().to_string())?;
            match hebnix_sdk::save_file::list_configuration(&path) {
                Ok(values) => result.set("values", to_lua(lua, &values)?)?,
                Err(error) => result.set("error", error.to_string())?,
            }
            Ok(result)
        })?,
    )?;
    hebnix.set(
        "update_save_configuration",
        lua.create_function(|lua, (path, id, value): (String, String, String)| {
            let result = lua.create_table()?;
            match hebnix_sdk::save_file::update_configuration(
                std::path::Path::new(&path),
                &id,
                &value,
            ) {
                Ok(backup) => {
                    result.set("ok", true)?;
                    result.set("backup", backup.to_string_lossy().to_string())?;
                }
                Err(error) => result.set("error", error.to_string())?,
            }
            Ok(result)
        })?,
    )?;
    hebnix.set(
        "restore_save_configuration",
        lua.create_function(|lua, (path, backup): (String, String)| {
            let result = lua.create_table()?;
            match hebnix_sdk::save_file::restore_configuration(
                std::path::Path::new(&path),
                std::path::Path::new(&backup),
            ) {
                Ok(safety_backup) => {
                    result.set("ok", true)?;
                    result.set("backup", safety_backup.to_string_lossy().to_string())?;
                }
                Err(error) => result.set("error", error.to_string())?,
            }
            Ok(result)
        })?,
    )?;

    hebnix.set(
        "backup_save_configuration",
        lua.create_function(|lua, path: String| {
            let result = lua.create_table()?;
            let source = std::path::Path::new(&path);
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis();
            let backup = std::path::PathBuf::from(format!(
                "{}.backup-{stamp}.save",
                source.to_string_lossy()
            ));
            match std::fs::copy(source, &backup) {
                Ok(_) => {
                    result.set("ok", true)?;
                    result.set("backup", backup.to_string_lossy().to_string())?;
                }
                Err(error) => result.set("error", error.to_string())?,
            }
            Ok(result)
        })?,
    )?;

    // Floating window control
    let window = lua.create_table()?;
    {
        let host = Rc::clone(&host);
        window.set(
            "open",
            lua.create_function(move |_, opts: Option<Table>| {
                let mut win = host.window.borrow_mut();
                let was_open = win.open;
                win.open = true;
                if let Some(opts) = opts {
                    if let Ok(t) = opts.get::<String>("title") {
                        win.title = t;
                    }
                    // number or percent of the monitor RL is on, "50%"
                    if let Ok(w) = opts.get::<LuaValue>("width") {
                        if let Some(spec) = parse_size_spec(&w) {
                            win.width = spec;
                        }
                    }
                    if let Ok(h) = opts.get::<LuaValue>("height") {
                        if let Some(spec) = parse_size_spec(&h) {
                            win.height = spec;
                        }
                    }
                    if let Ok(close_button) = opts.get::<bool>("close_button") {
                        win.close_button = close_button;
                    }
                    if let Ok(o) = opts.get::<f32>("opacity") {
                        win.opacity = o.clamp(0.0, 1.0); // 0 for a bare overlay
                    }
                    if let Ok(top) = opts.get::<bool>("always_on_top") {
                        win.always_on_top = top;
                    }
                }
                if win.title.is_empty() {
                    win.title = host.display_name.borrow().clone();
                }
                // Restore the last saved position, only on a fresh open, so
                // plugins that call open() every tick don't fight the user's
                // drag with stale coordinates.
                if !was_open {
                    let store = host.store.borrow();
                    let x = store.get_number("__win_x", -1.0);
                    let y = store.get_number("__win_y", -1.0);
                    if x >= 0.0 && y >= 0.0 {
                        win.pos = Some((x as f32, y as f32));
                        win.last_pos = win.pos;
                    }
                }
                Ok(())
            })?,
        )?;
    }
    {
        let host = Rc::clone(&host);
        window.set(
            "close",
            lua.create_function(move |_, ()| {
                host.window.borrow_mut().open = false;
                Ok(())
            })?,
        )?;
    }
    {
        let host = Rc::clone(&host);
        window.set(
            "is_open",
            lua.create_function(move |_, ()| Ok(host.window.borrow().open))?,
        )?;
    }
    {
        let host = Rc::clone(&host);
        window.set(
            "get_position",
            lua.create_function(move |lua, ()| {
                let position = host.window.borrow().last_pos;
                let Some((x, y)) = position else {
                    return Ok(LuaValue::Nil);
                };
                let result = lua.create_table()?;
                result.set("x", x)?;
                result.set("y", y)?;
                Ok(LuaValue::Table(result))
            })?,
        )?;
    }
    {
        let host = Rc::clone(&host);
        window.set(
            "set_title",
            lua.create_function(move |_, title: String| {
                host.window.borrow_mut().title = title;
                Ok(())
            })?,
        )?;
    }
    {
        // window.set_always_on_top(true) keeps it shown over every app, default
        // is hidden unless the game or hebnix has focus
        let host = Rc::clone(&host);
        window.set(
            "set_always_on_top",
            lua.create_function(move |_, on: bool| {
                host.window.borrow_mut().always_on_top = on;
                Ok(())
            })?,
        )?;
    }
    hebnix.set("window", window)?;

    // byte-safe download variant of http_get_async — result lands in this
    // plugin's on_http_download_response(req_id, status, body), where body
    // is a raw byte string (not decoded as UTF-8), for binary responses like
    // avatar images that http_get_async's text-based body would corrupt.
    {
        let host = Rc::clone(&host);
        hebnix.set(
            "http_download_async",
            lua.create_function(
                move |_,
                      (req_id, url, headers): (
                    String,
                    String,
                    Option<std::collections::HashMap<String, String>>,
                )| {
                    let thread_tx = host.tx.clone();
                    let slug = host.slug.clone();

                    std::thread::spawn(move || {
                        let mut req = http_client().get(&url);

                        if let Some(hdrs) = headers {
                            for (k, v) in hdrs {
                                req = req.header(k, v);
                            }
                        }

                        let (status, body) = send_req_bytes(req);
                        let _ = thread_tx.send(AppMsg::PluginHttpDownloadRes {
                            slug,
                            req_id,
                            status,
                            body,
                        });
                    });
                    Ok(())
                },
            )?,
        )?;
    }

    // no-redirect GET — result lands in this plugin's
    // on_http_redirect_response(req_id, status, location), where location
    // is the response's Location header (empty string if the response
    // wasn't a redirect, or had no such header). Needed for OAuth flows
    // that hand back a payload (e.g. an auth code) IN the Location header
    // of a 302 rather than in a followable page body — http_get_async
    // would auto-follow that redirect via http_client()'s default policy
    // and lose the header entirely.
    {
        let host = Rc::clone(&host);
        hebnix.set(
            "http_get_no_redirect_async",
            lua.create_function(
                move |_,
                      (req_id, url, headers): (
                    String,
                    String,
                    Option<std::collections::HashMap<String, String>>,
                )| {
                    let thread_tx = host.tx.clone();
                    let slug = host.slug.clone();

                    std::thread::spawn(move || {
                        let mut req = http_client_no_redirect().get(&url);

                        if let Some(hdrs) = headers {
                            for (k, v) in hdrs {
                                req = req.header(k, v);
                            }
                        }

                        let (status, location) = send_req_location(req);
                        let _ = thread_tx.send(AppMsg::PluginHttpRedirectRes {
                            slug,
                            req_id,
                            status,
                            location,
                        });
                    });
                    Ok(())
                },
            )?,
        )?;
    }

    // result lands in this plugin's on_http_response(req_id, status, body)
    {
        let host = Rc::clone(&host);
        hebnix.set(
            "http_get_async",
            lua.create_function(
                move |_,
                      (req_id, url, headers): (
                    String,
                    String,
                    Option<std::collections::HashMap<String, String>>,
                )| {
                    let thread_tx = host.tx.clone();
                    let slug = host.slug.clone();

                    std::thread::spawn(move || {
                        let mut req = http_client().get(&url);

                        if let Some(hdrs) = headers {
                            for (k, v) in hdrs {
                                req = req.header(k, v);
                            }
                        }

                        let (status, body) = send_req(req);
                        let _ = thread_tx.send(AppMsg::PluginHttpRes {
                            slug,
                            req_id,
                            status,
                            body,
                        });
                    });
                    Ok(())
                },
            )?,
        )?;
    }

    {
        let host = Rc::clone(&host);
        hebnix.set(
            "http_post_async",
            lua.create_function(
                move |_,
                      (req_id, url, body, headers): (
                    String,
                    String,
                    String,
                    Option<std::collections::HashMap<String, String>>,
                )| {
                    let thread_tx = host.tx.clone();
                    let slug = host.slug.clone();

                    std::thread::spawn(move || {
                        let mut req = http_client().post(&url).body(body);

                        if let Some(hdrs) = headers {
                            for (k, v) in hdrs {
                                req = req.header(k, v);
                            }
                        }

                        let (status, body) = send_req(req);
                        let _ = thread_tx.send(AppMsg::PluginHttpRes {
                            slug,
                            req_id,
                            status,
                            body,
                        });
                    });
                    Ok(())
                },
            )?,
        )?;
    }

    // result lands in this plugin's on_http_upload_response(req_id, status, body)
    {
        let host = Rc::clone(&host);
        hebnix.set(
            "http_multipart_post_async",
            lua.create_function(
                move |_,
                      (req_id, url, fields, files, headers): (
                    String,
                    String,
                    Option<std::collections::HashMap<String, String>>,
                    Option<std::collections::HashMap<String, String>>,
                    Option<std::collections::HashMap<String, String>>,
                )| {
                    let thread_tx = host.tx.clone();
                    let slug = host.slug.clone();

                    std::thread::spawn(move || {
                        let (status, body) = send_multipart_req(&url, fields, files, headers);
                        let _ = thread_tx.send(AppMsg::PluginHttpUploadRes {
                            slug,
                            req_id,
                            status,
                            body,
                        });
                    });
                    Ok(())
                },
            )?,
        )?;
    }

    // Browser / URL Launcher
    hebnix.set(
        "open_url",
        lua.create_function(|_, url: String| {
            let url = url.trim();
            // websites only. the shell would open files, folders or exes too, so
            // gate on http/https and reject anything that could break the call
            let lower = url.to_ascii_lowercase();
            let ok = (lower.starts_with("http://") || lower.starts_with("https://"))
                && !url.contains(['\r', '\n', '\0']);
            Ok(ok && shell_open(url))
        })?,
    )?;

    // reveal a folder in explorer
    hebnix.set(
        "open_path",
        lua.create_function(|_, path: String| {
            let path = path.trim();
            if path.is_empty() || path.contains(['\r', '\n', '\0']) {
                return Ok(false);
            }
            let p = std::path::Path::new(path);
            let dir = if p.is_dir() {
                p.to_path_buf()
            } else if p.is_file() {
                match p.parent() {
                    Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
                    _ => return Ok(false),
                }
            } else {
                return Ok(false);
            };
            Ok(shell_open(&dir.to_string_lossy()))
        })?,
    )?;

    // segoe ui pixel width of a string, so a plugin can lay text out precisely
    hebnix.set(
        "measure_text",
        lua.create_function(|_, (s, size, bold): (String, f32, Option<bool>)| {
            Ok(crate::overlay::measure_text(
                &s,
                size,
                bold.unwrap_or(false),
            ))
        })?,
    )?;

    // palette from one of the plugin's own asset images, for theming ui off it
    {
        let host = Rc::clone(&host);
        hebnix.set(
            "image_palette",
            lua.create_function(move |lua, rel: String| {
                let Ok(path) = asset_path(&host.dir, &rel) else {
                    return Ok(LuaValue::Nil);
                };
                let Some(palette) = image_palette(&path) else {
                    return Ok(LuaValue::Nil);
                };
                let t = lua.create_table()?;
                for (k, v) in palette {
                    t.set(k, v)?;
                }
                Ok(LuaValue::Table(t))
            })?,
        )?;
    }

    // JSON Data Handling
    hebnix.set(
        "json_decode",
        lua.create_function(|lua, json_str: String| {
            let json: serde_json::Value =
                serde_json::from_str(&json_str).map_err(mlua::Error::external)?;
            to_lua(lua, &json)
        })?,
    )?;

    hebnix.set(
        "json_encode",
        lua.create_function(|lua, val: LuaValue| {
            let json = lua.from_value::<serde_json::Value>(val)?;
            serde_json::to_string(&json).map_err(mlua::Error::external)
        })?,
    )?;

    // read a local file, byte-safe. only under a root from [permissions]
    // read_roots in the manifest, else nil
    {
        let host = Rc::clone(&host);
        hebnix.set(
            "read_file",
            lua.create_function(move |lua, path: String| {
                let Ok(canon) = std::path::Path::new(&path).canonicalize() else {
                    return Ok(None);
                };
                if host.read_roots.iter().any(|root| canon.starts_with(root)) {
                    match std::fs::read(&canon) {
                        Ok(bytes) => Ok(Some(lua.create_string(&bytes)?)),
                        Err(_) => Ok(None),
                    }
                } else {
                    Ok(None)
                }
            })?,
        )?;
    }

    // write bytes to a file under this plugin's own assets/ folder, creating
    // parent dirs. no path escapes out of the plugin dir
    {
        let host = Rc::clone(&host);
        hebnix.set(
            "write_asset",
            lua.create_function(move |_, (rel, data): (String, mlua::String)| {
                Ok(write_asset(&host.dir, &rel, data.as_bytes().as_ref()))
            })?,
        )?;
    }

    // remove every file inside assets/<rel>, the folder itself stays
    {
        let host = Rc::clone(&host);
        hebnix.set(
            "clear_asset_dir",
            lua.create_function(move |_, rel: String| Ok(clear_asset_dir(&host.dir, &rel)))?,
        )?;
    }

    hebnix.set(
        "p256_sign",
        lua.create_function(|lua, (key, msg): (mlua::String, mlua::String)| {
            match p256_sign(key.as_bytes().as_ref(), msg.as_bytes().as_ref()) {
                Some(sig) => Ok(Some(lua.create_string(&sig)?)),
                None => Ok(None),
            }
        })?,
    )?;

    // public key as an uncompressed point for a PKCS#8 P-256 key. slice
    // [2..34] / [34..66] in lua for the JWK x / y coords
    hebnix.set(
        "p256_public",
        lua.create_function(
            |lua, key: mlua::String| match p256_public(key.as_bytes().as_ref()) {
                Some(pt) => Ok(Some(lua.create_string(&pt)?)),
                None => Ok(None),
            },
        )?,
    )?;

    // true if a process whose exe name contains name (case-insensitive) is
    // running, e.g. hebnix.process_running("Spotify.exe"). toolhelp snapshot,
    // cache the result in on_tick instead of polling every frame
    hebnix.set(
        "process_running",
        lua.create_function(|_, name: String| {
            Ok(hebnix_sdk::process::find_process(&name).is_some())
        })?,
    )?;

    // whatever windows says is playing (browser, spotify, vlc...), or nil.
    // position_ms is as of updated_unix_ms, add the time since if playing.
    // reads a cached snapshot, refreshed about once a second
    hebnix.set(
        "media_session",
        lua.create_function(|lua, ()| {
            let Some(m) = crate::plugins::media_session::snapshot() else {
                return Ok(LuaValue::Nil);
            };
            let t = lua.create_table()?;
            t.set("title", m.title)?;
            t.set("artist", m.artist)?;
            t.set("album", m.album)?;
            t.set("album_artist", m.album_artist)?;
            t.set("app", m.app)?;
            t.set("status", m.status)?;
            t.set("is_playing", m.status == "playing")?;
            t.set("position_ms", m.position_ms)?;
            t.set("duration_ms", m.duration_ms)?;
            t.set("updated_unix_ms", m.updated_unix_ms)?;
            t.set("thumb_rev", m.thumb_rev)?;
            Ok(LuaValue::Table(t))
        })?,
    )?;

    // cover art bytes for the current media_session, nil until it loads.
    // only changes when thumb_rev does, so fetch it then, not every tick
    hebnix.set(
        "media_thumbnail",
        lua.create_function(|lua, ()| match crate::plugins::media_session::thumbnail() {
            Some(bytes) => Ok(Some(lua.create_string(&bytes)?)),
            None => Ok(None),
        })?,
    )?;

    // http put, result lands in this plugin's on_http_response(req_id, status, body)
    {
        let host = Rc::clone(&host);
        hebnix.set(
            "http_put_async",
            lua.create_function(
                move |_,
                      (req_id, url, body, headers): (
                    String,
                    String,
                    String,
                    Option<std::collections::HashMap<String, String>>,
                )| {
                    let thread_tx = host.tx.clone();
                    let slug = host.slug.clone();
                    std::thread::spawn(move || {
                        let mut req = http_client().put(&url).body(body);
                        if let Some(hdrs) = headers {
                            for (k, v) in hdrs {
                                req = req.header(k, v);
                            }
                        }
                        let (status, body) = send_req(req);
                        let _ = thread_tx.send(AppMsg::PluginHttpRes {
                            slug,
                            req_id,
                            status,
                            body,
                        });
                    });
                    Ok(())
                },
            )?,
        )?;
    }

    // generic http request, any method, returns headers too. result lands in
    // on_http_result(req_id, status, body, headers_json). body may be nil
    {
        let host = Rc::clone(&host);
        hebnix.set(
            "http_request_async",
            lua.create_function(
                move |_,
                      (req_id, method, url, body, headers): (
                    String,
                    String,
                    String,
                    Option<String>,
                    Option<std::collections::HashMap<String, String>>,
                )| {
                    let thread_tx = host.tx.clone();
                    let slug = host.slug.clone();
                    std::thread::spawn(move || {
                        let client = http_client();
                        let mut req = match method.to_ascii_uppercase().as_str() {
                            "PUT" => client.put(&url),
                            "POST" => client.post(&url),
                            "DELETE" => client.delete(&url),
                            "PATCH" => client.patch(&url),
                            _ => client.get(&url),
                        };
                        if let Some(b) = body {
                            req = req.body(b);
                        }
                        if let Some(hdrs) = headers {
                            for (k, v) in hdrs {
                                req = req.header(k, v);
                            }
                        }
                        let is_req = url.starts_with("https://req.hebnix.com/");
                        if is_req {
                            match hebnix_sdk::req_auth::app_token() {
                                Ok(token) => req = req.header("X-App-Token", token),
                                Err(error) => {
                                    let _ = thread_tx.send(AppMsg::PluginHttpResult {
                                        slug,
                                        req_id,
                                        status: 0,
                                        body: error.into_bytes(),
                                        headers: String::new(),
                                    });
                                    return;
                                }
                            }
                        }
                        let (status, body, hdrs) = send_req_full(req);
                        if is_req && status == 498 {
                            if let Ok(error) = serde_json::from_slice(&body) {
                                hebnix_sdk::req_auth::observe_response(status, &error);
                            }
                        }
                        let _ = thread_tx.send(AppMsg::PluginHttpResult {
                            slug,
                            req_id,
                            status,
                            body,
                            headers: hdrs,
                        });
                    });
                    Ok(())
                },
            )?,
        )?;
    }

    // websocket connect, events land in this plugin's on_ws_open(id),
    // on_ws_message(id, data) and on_ws_close(id, reason)
    {
        let host = Rc::clone(&host);
        hebnix.set(
            "ws_connect_async",
            lua.create_function(move |_, (id, url): (String, String)| {
                ws_connect(host.tx.clone(), host.slug.clone(), id, url);
                Ok(())
            })?,
        )?;
    }
    // WebSocket Send (backward-compatible aliases)
    {
        let host = Rc::clone(&host);
        let send_socket = lua.create_function(
            move |_, (id, text): (String, String)| {
                Ok(ws_send_cmd(&host.slug, &id, WsCmd::Send(text)))
            },
        )?;

        hebnix.set("ws_send", send_socket.clone())?;
        hebnix.set("ws_send_socket", send_socket)?;
    }
    // raw statsapi socket command, hebnix.stats_send("Name", {..})
    {
        let host = Rc::clone(&host);
        hebnix.set(
            "stats_send",
            lua.create_function(move |lua, (command, data): (String, Option<LuaValue>)| {
                let json_body = lua_body_to_json(lua, data);
                let cmd = if json_body.as_object().map_or(false, |o| o.is_empty()) {
                    hebnix_sdk::stats::websocket::WsCommand::new(command)
                } else {
                    hebnix_sdk::stats::websocket::WsCommand {
                        command,
                        data: Some(json_body),
                    }
                };
                let _ = host.tx.send(AppMsg::SendWsCommand(cmd));
                Ok(())
            })?,
        )?;
    }
    {
        let host = Rc::clone(&host);
        hebnix.set(
            "ws_close",
            lua.create_function(move |_, id: String| {
                ws_send_cmd(&host.slug, &id, WsCmd::Close);
                Ok(())
            })?,
        )?;
    }

    // Data Processing (Base64 + Zlib)
    hebnix.set(
        "base64_encode",
        lua.create_function(|_, data: mlua::String| {
            use base64::{Engine as _, engine::general_purpose::STANDARD};
            Ok(STANDARD.encode(data.as_bytes().as_ref()))
        })?,
    )?;

    hebnix.set(
        "zlib_compress",
        lua.create_function(|lua, data: mlua::String| {
            use std::io::Write;
            let mut encoder =
                flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
            encoder
                .write_all(data.as_bytes().as_ref())
                .map_err(mlua::Error::external)?;
            let compressed = encoder.finish().map_err(mlua::Error::external)?;
            lua.create_string(&compressed)
        })?,
    )?;

    // Crypto
    hebnix.set(
        "crypto_hmac_sha256",
        lua.create_function(|_, (key, message): (String, mlua::String)| {
            use hmac::{Hmac, Mac};
            use sha2::Sha256;

            type HmacSha256 = Hmac<Sha256>;

            let mut mac =
                HmacSha256::new_from_slice(key.as_bytes()).map_err(mlua::Error::external)?;
            mac.update(message.as_bytes().as_ref());
            let result = mac.finalize();
            Ok(hex::encode(result.into_bytes()))
        })?,
    )?;

    hebnix.set(
        "crypto_sha256_base64",
        lua.create_function(|_, data: mlua::String| {
            use base64::{engine::general_purpose::STANDARD, Engine as _};
            use sha2::{Digest, Sha256};

            let digest = Sha256::digest(data.as_bytes().as_ref());
            Ok(STANDARD.encode(digest))
        })?,
    )?;

    // StatsAPI socket commands.
    {
        const PERSPECTIVES: [&str; 6] = [
            "Fly",
            "SoftAttach",
            "HardAttach",
            "PlayerView",
            "AutoCam",
            "Camera_Director",
        ];

        fn send_cmd(tx: &Sender<AppMsg>, name: &str, data: serde_json::Value) {
            let _ = tx.send(AppMsg::SendWsCommand(
                hebnix_sdk::stats::websocket::WsCommand {
                    command: name.to_string(),
                    data: Some(data),
                },
            ));
        }

        let command = lua.create_table()?;

        // any time youre spectating
        {
            let host = Rc::clone(&host);
            command.set(
                "change_pov",
                lua.create_function(move |_, opts: Table| {
                    let focus: Option<String> = opts.get("focus")?;
                    let perspective: Option<String> = opts.get("perspective")?;
                    if focus.is_none() && perspective.is_none() {
                        return Err(mlua::Error::runtime(
                            "change_pov needs focus, perspective, or both",
                        ));
                    }
                    let mut data = serde_json::Map::new();
                    if let Some(focus) = focus {
                        let ok = focus == "Ball"
                            || (!focus.is_empty() && focus.bytes().all(|c| c.is_ascii_digit()));
                        if !ok {
                            return Err(mlua::Error::runtime(
                                "change_pov focus is \"Ball\" or a shortcut like \"1\"",
                            ));
                        }
                        data.insert("Focus".into(), focus.into());
                    }
                    if let Some(perspective) = perspective {
                        if !PERSPECTIVES.contains(&perspective.as_str()) {
                            return Err(mlua::Error::runtime(format!(
                                "change_pov perspective must be one of {}",
                                PERSPECTIVES.join(", ")
                            )));
                        }
                        data.insert("Perspective".into(), perspective.into());
                    }
                    send_cmd(&host.tx, "ChangePOV", data.into());
                    Ok(())
                })?,
            )?;
        }

        {
            let host = Rc::clone(&host);
            command.set(
                "load_replay",
                lua.create_function(move |_, opts: Table| {
                    let file_name: Option<String> = opts.get("file_name")?;
                    let path: Option<String> = opts.get("path")?;
                    let mut data = serde_json::Map::new();
                    if let Some(file_name) = file_name.filter(|v| !v.is_empty()) {
                        data.insert("FileName".into(), file_name.into());
                    } else if let Some(path) = path.filter(|v| !v.is_empty()) {
                        data.insert("Path".into(), path.into());
                    } else {
                        return Err(mlua::Error::runtime("load_replay needs file_name or path"));
                    }
                    send_cmd(&host.tx, "LoadReplay", data.into());
                    Ok(())
                })?,
            )?;
        }

        // only while watching a replay file
        {
            let host = Rc::clone(&host);
            command.set(
                "seek_replay",
                lua.create_function(move |_, opts: Table| {
                    let frame: Option<i64> = opts.get("frame")?;
                    let seconds: Option<f64> = opts.get("time_seconds")?;
                    let mut data = serde_json::Map::new();
                    if let Some(frame) = frame {
                        data.insert("Frame".into(), frame.into());
                    } else if let Some(seconds) = seconds {
                        data.insert("TimeSeconds".into(), seconds.into());
                    } else {
                        return Err(mlua::Error::runtime(
                            "seek_replay needs frame or time_seconds",
                        ));
                    }
                    send_cmd(&host.tx, "SeekReplay", data.into());
                    Ok(())
                })?,
            )?;
        }

        // only while watching a replay file
        {
            let host = Rc::clone(&host);
            command.set(
                "set_game_speed",
                lua.create_function(move |_, speed: f64| {
                    if speed.is_nan() || speed < 0.0 {
                        return Err(mlua::Error::runtime("set_game_speed wants 0 or more"));
                    }
                    let mut data = serde_json::Map::new();
                    data.insert("Speed".into(), speed.into());
                    send_cmd(&host.tx, "SetGameSpeed", data.into());
                    Ok(())
                })?,
            )?;
        }

        {
            let host = Rc::clone(&host);
            command.set(
                "set_hud_visibility",
                lua.create_function(move |_, visible: bool| {
                    let mut data = serde_json::Map::new();
                    data.insert("bVisible".into(), visible.into());
                    send_cmd(&host.tx, "SetHUDVisibility", data.into());
                    Ok(())
                })?,
            )?;
        }

        {
            let host = Rc::clone(&host);
            // private match with admin mode
            command.set(
                "set_match_paused",
                lua.create_function(move |_, paused: bool| {
                    let mut data = serde_json::Map::new();
                    data.insert("bPaused".into(), paused.into());
                    send_cmd(&host.tx, "SetMatchPaused", data.into());
                    Ok(())
                })?,
            )?;
        }

        hebnix.set("command", command)?;
    }

    // Analog Gamepads Crate Integration
    hebnix.set(
        "poll_gamepads",
        lua.create_function(|lua, ()| {
            // Use a static OnceLock so the hardware context stays alive across frames
            static GAMEPADS: std::sync::OnceLock<std::sync::Mutex<gamepads::Gamepads>> =
                std::sync::OnceLock::new();
            let mut gp = GAMEPADS
                .get_or_init(|| std::sync::Mutex::new(gamepads::Gamepads::new()))
                .lock()
                .unwrap();

            // Poll hardware for fresh inputs
            gp.poll();

            let list = lua.create_table()?;
            let mut i = 1;

            for gamepad in gp.all() {
                let pad = lua.create_table()?;

                pad.set("id", format!("{:?}", gamepad.id()))?;

                // Analog Axes (-1.0 to 1.0)
                pad.set("lx", gamepad.left_stick_x())?;
                pad.set("ly", gamepad.left_stick_y())?;
                pad.set("rx", gamepad.right_stick_x())?;
                pad.set("ry", gamepad.right_stick_y())?;

                // Analog Triggers (0.0 to 1.0)
                pad.set("lt", gamepad.left_trigger())?;
                pad.set("rt", gamepad.right_trigger())?;

                // Standard SDL Mapped Buttons (Cross-Platform)
                pad.set(
                    "btn_south",
                    gamepad.is_currently_pressed(gamepads::Button::ActionDown),
                )?; // A / Cross
                pad.set(
                    "btn_east",
                    gamepad.is_currently_pressed(gamepads::Button::ActionRight),
                )?; // B / Circle
                pad.set(
                    "btn_west",
                    gamepad.is_currently_pressed(gamepads::Button::ActionLeft),
                )?; // X / Square
                pad.set(
                    "btn_north",
                    gamepad.is_currently_pressed(gamepads::Button::ActionUp),
                )?; // Y / Triangle

                pad.set(
                    "dpad_up",
                    gamepad.is_currently_pressed(gamepads::Button::DPadUp),
                )?;
                pad.set(
                    "dpad_down",
                    gamepad.is_currently_pressed(gamepads::Button::DPadDown),
                )?;
                pad.set(
                    "dpad_left",
                    gamepad.is_currently_pressed(gamepads::Button::DPadLeft),
                )?;
                pad.set(
                    "dpad_right",
                    gamepad.is_currently_pressed(gamepads::Button::DPadRight),
                )?;

                pad.set(
                    "bumper_l",
                    gamepad.is_currently_pressed(gamepads::Button::FrontLeftUpper),
                )?;
                pad.set(
                    "bumper_r",
                    gamepad.is_currently_pressed(gamepads::Button::FrontRightUpper),
                )?;
                pad.set(
                    "stick_l",
                    gamepad.is_currently_pressed(gamepads::Button::LeftStick),
                )?;
                pad.set(
                    "stick_r",
                    gamepad.is_currently_pressed(gamepads::Button::RightStick),
                )?;
                pad.set(
                    "select",
                    gamepad.is_currently_pressed(gamepads::Button::LeftCenterCluster),
                )?;
                pad.set(
                    "start",
                    gamepad.is_currently_pressed(gamepads::Button::RightCenterCluster),
                )?;
                pad.set(
                    "touchpad",
                    gamepad.is_currently_pressed(gamepads::Button::Mode),
                )?;

                list.set(i, pad)?;
                i += 1;
            }
            Ok(list)
        })?,
    )?;

    // Lua and the WebView consumer share the UI thread. Use a per-cycle outbox:
    // feeding large overlay snapshots back into the incoming event queue lets
    // each game event amplify a backlog that the time-budgeted consumer cannot drain.
    {
        let overlay = lua.create_table()?;
        let host = Rc::clone(&host);
        overlay.set(
            "send",
            lua.create_function(move |lua, value: LuaValue| {
                let data: serde_json::Value = lua.from_value(value)?;
                host.shared.borrow_mut().overlay_messages.push((host.slug.clone(), data));
                Ok(())
            })?,
        )?;
        hebnix.set("overlay", overlay)?;
    }

    // hebnix.capture: enumerate visible top-level windows and manage opaque,
    // plugin-scoped capture handles. Capture workers never execute Lua.
    let capture = lua.create_table()?;
    let capture_host = Rc::clone(&host);
    capture.set(
        "windows",
        lua.create_function(move |lua, ()| {
            let result = lua.create_table()?;
            for (index, window) in capture_host.captures.windows().into_iter().enumerate() {
                let item = lua.create_table()?;
                item.set("id", window.id)?;
                item.set("title", window.title)?;
                item.set("process", window.process)?;
                result.set(index + 1, item)?;
            }
            Ok(result)
        })?,
    )?;
    let capture_host = Rc::clone(&host);
    capture.set(
        "window_capture_start",
        lua.create_function(move |_, (window_id, opts): (String, Option<Table>)| {
            let fps = opts
                .as_ref()
                .and_then(|table| table.get::<u32>("fps").ok())
                .unwrap_or(30);
            let cursor = opts
                .as_ref()
                .and_then(|table| table.get::<bool>("cursor").ok())
                .unwrap_or(false);
            let plugin_name = capture_host.display_name.borrow().clone();
            Ok(capture_host
                .captures
                .start(&window_id, fps, cursor, &plugin_name))
        })?,
    )?;
    let capture_host = Rc::clone(&host);
    capture.set(
        "window_capture_frame",
        lua.create_function(move |_, handle: u64| {
            Ok(capture_host.captures.frame(handle).map(|_| handle))
        })?,
    )?;
    let capture_host = Rc::clone(&host);
    capture.set(
        "window_capture_stop",
        lua.create_function(move |_, handle: u64| Ok(capture_host.captures.stop(handle)))?,
    )?;
    let capture_host = Rc::clone(&host);
    capture.set(
        "window_capture_active",
        lua.create_function(move |_, handle: u64| Ok(capture_host.captures.active(handle)))?,
    )?;
    hebnix.set("capture", capture)?;

    // hebnix.toast(text, {accent=, background=, text=, duration=, image=}), shows
    // over the game and lands in the notifications tab. colors are "#rrggbb[aa]",
    // duration is seconds (1.5 to 5), image is a path inside the plugin assets folder.
    {
        let host = Rc::clone(&host);
        hebnix.set(
            "toast",
            lua.create_function(move |_, (text, opts): (String, Option<Table>)| {
                let color = |key: &str| {
                    opts.as_ref()
                        .and_then(|t| t.get::<String>(key).ok())
                        .and_then(|s| crate::toast::parse_hex(&s))
                };
                let image = opts
                    .as_ref()
                    .and_then(|t| t.get::<String>("image").ok())
                    .and_then(|rel| match asset_path(&host.dir, &rel) {
                        Ok(path) => Some(path.to_string_lossy().into_owned()),
                        Err(error) => {
                            host.log(&format!("toast image: {error}"));
                            None
                        }
                    });
                let _ = host.tx.send(AppMsg::Toast {
                    slug: host.slug.clone(),
                    name: host.display_name.borrow().clone(),
                    text: crate::toast::clip_text(&text).to_string(),
                    style: crate::toast::ToastStyle {
                        accent: color("accent"),
                        background: color("background"),
                        text: color("text"),
                        duration: opts.as_ref().and_then(|t| t.get::<f32>("duration").ok()),
                        image,
                        failed: false,
                    },
                });
                Ok(())
            })?,
        )?;
    }

    lua.globals().set("hebnix", hebnix)?;

    // Build the ui bridge table and stash it in the registry.
    let ui_table = build_ui_table(lua, Rc::clone(&host))?;
    lua.set_named_registry_value(UI_TABLE_REGISTRY, ui_table)?;

    // Build the overlay draw table (used by plugin.on_overlay).
    let draw_table = build_draw_table(lua, Rc::clone(&host))?;
    // hebnix.draw is the same table on_overlay receives, so a page plugin that
    // never draws can still use hebnix.draw.move
    let hebnix_draw = draw_table.clone();
    lua.set_named_registry_value(DRAW_TABLE_REGISTRY, draw_table)?;
    {
        let hebnix: Table = lua.globals().get("hebnix")?;
        hebnix.set("draw", hebnix_draw)?;
    }

    Ok(())
}

/// per-state overlay draw table
pub fn draw_table(lua: &Lua) -> mlua::Result<Table> {
    lua.named_registry_value(DRAW_TABLE_REGISTRY)
}

/// parse a "#rrggbb"/"#rrggbbaa" option into an rgba color. dcomp honors alpha,
/// the gdi fallback ignores it.
fn opt_rgba(
    opts: &Option<Table>,
    key: &str,
    default: crate::overlay::Rgba,
) -> crate::overlay::Rgba {
    opts.as_ref()
        .and_then(|t| t.get::<String>(key).ok())
        .and_then(|s| crate::toast::parse_hex(&s))
        .map(|[r, g, b, a]| crate::overlay::Rgba(r, g, b, a))
        .unwrap_or(default)
}

/// screen-space draw fns for the click-through overlay. coords are physical
/// pixels from the game window's top-left. calls outside an on_overlay frame
/// are no-ops (no active canvas).
fn build_draw_table(lua: &Lua, host: Rc<HostCtx>) -> mlua::Result<Table> {
    use crate::overlay;
    let draw = lua.create_table()?;
    const WHITE: overlay::Rgba = overlay::Rgba(255, 255, 255, 255);

    // draw.line(x1, y1, x2, y2, {color="#rrggbb[aa]", width=1})
    draw.set(
        "line",
        lua.create_function(
            |_, (x1, y1, x2, y2, opts): (f32, f32, f32, f32, Option<Table>)| {
                overlay::line(
                    x1,
                    y1,
                    x2,
                    y2,
                    opt_rgba(&opts, "color", WHITE),
                    opt_f32(&opts, "width", 1.0),
                );
                Ok(())
            },
        )?,
    )?;

    // draw.rect(x, y, w, h, {color=, filled=false, border=0, border_color=, radius=0})
    draw.set(
        "rect",
        lua.create_function(
            |_, (x, y, w, h, opts): (f32, f32, f32, f32, Option<Table>)| {
                let filled = opt_bool(&opts, "filled", false);
                let border = opts
                    .as_ref()
                    .and_then(|table| table.get::<f32>("border").ok())
                    .or_else(|| {
                        opts.as_ref()
                            .and_then(|table| table.get::<f32>("border_size").ok())
                    })
                    .unwrap_or_else(|| {
                        if filled {
                            0.0
                        } else {
                            opt_f32(&opts, "width", 1.0)
                        }
                    });
                let radius = opts
                    .as_ref()
                    .and_then(|table| table.get::<f32>("radius").ok())
                    .or_else(|| {
                        opts.as_ref()
                            .and_then(|table| table.get::<f32>("border_radius").ok())
                    })
                    .unwrap_or(0.0);
                rect_styled(
                    x,
                    y,
                    w,
                    h,
                    opt_rgba(&opts, "color", WHITE),
                    opt_rgba(&opts, "border_color", opt_rgba(&opts, "color", WHITE)),
                    border,
                    filled,
                    radius,
                );
                Ok(())
            },
        )?,
    )?;

    // draw.gradient(x, y, w, h, {color=, color2=, radius=0, angle=135})
    draw.set(
        "gradient",
        lua.create_function(
            |_, (x, y, w, h, opts): (f32, f32, f32, f32, Option<Table>)| {
                let c1 = opt_rgba(&opts, "color", WHITE);
                overlay::gradient(
                    x,
                    y,
                    w,
                    h,
                    c1,
                    opt_rgba(&opts, "color2", c1),
                    opt_f32(&opts, "radius", 0.0),
                    opt_f32(&opts, "angle", 135.0),
                );
                Ok(())
            },
        )?,
    )?;

    // draw.circle(x, y, radius, {color=, width=, filled=false})
    draw.set(
        "circle",
        lua.create_function(|_, (x, y, radius, opts): (f32, f32, f32, Option<Table>)| {
            overlay::circle(
                x,
                y,
                radius,
                opt_rgba(&opts, "color", WHITE),
                opt_f32(&opts, "width", 1.0),
                opt_bool(&opts, "filled", false),
            );
            Ok(())
        })?,
    )?;

    // draw.text(x, y, "string", {color=, size=14, halign="left"|"center"|"right",
    //           font="rl-body"|"rl-body-bold"|"rl-header"|"rl-header-thin"|"rl-digits"})
    draw.set(
        "text",
        lua.create_function(|_, (x, y, s, opts): (f32, f32, String, Option<Table>)| {
            let halign = opts
                .as_ref()
                .and_then(|t| t.get::<String>("halign").ok())
                .unwrap_or_default();
            let font = opts
                .as_ref()
                .and_then(|t| t.get::<String>("font").ok())
                .unwrap_or_default();
            // clip_x + clip_w give a fixed window, used for marquee scrolling
            let clip = match (opt_num(&opts, "clip_x"), opt_num(&opts, "clip_w")) {
                (Some(cx), Some(cw)) => Some((cx, cw)),
                _ => None,
            };
            overlay::text(
                x,
                y,
                &s,
                opt_rgba(&opts, "color", WHITE),
                opt_f32(&opts, "size", 14.0),
                &halign,
                &font,
                opt_bool(&opts, "bold", false),
                clip,
            );
            Ok(())
        })?,
    )?;

    // draw.polygon({{x,y}, {x,y}, ...}, {color=})  -- filled polygon
    draw.set(
        "polygon",
        lua.create_function(|_, (points, opts): (Table, Option<Table>)| {
            let mut pts: Vec<(f32, f32)> = Vec::new();
            for pair in points.sequence_values::<Table>() {
                let pair = pair?;
                let x: f32 = pair.get(1)?;
                let y: f32 = pair.get(2)?;
                pts.push((x, y));
            }
            overlay::polygon(&pts, opt_rgba(&opts, "color", WHITE));
            Ok(())
        })?,
    )?;

    // draw.image("asset.png", x, y, width, height, {opacity=1.0})
    let host_clone = Rc::clone(&host);
    draw.set(
        "image",
        lua.create_function(
            move |_, (path, x, y, w, h, opts): (String, f32, f32, f32, f32, Option<Table>)| {
                let requested = std::path::Path::new(&path);
                let full_path = if requested.is_absolute() {
                    requested.to_path_buf()
                } else {
                    host_clone.dir.join(requested)
                };
                let full_path = full_path.canonicalize().unwrap_or(full_path);
                overlay::image(
                    &full_path.to_string_lossy(),
                    x,
                    y,
                    w,
                    h,
                    opt_f32(&opts, "opacity", 1.0),
                    opt_f32(&opts, "radius", 0.0),
                );
                Ok(())
            },
        )?,
    )?;

    // draw.capture_image(frame, x, y, width, height, {opacity=1.0})
    let capture_host = Rc::clone(&host);
    draw.set(
        "capture_image",
        lua.create_function(
            move |_, (handle, x, y, w, h, opts): (u64, f32, f32, f32, f32, Option<Table>)| {
                if let Some(frame) = capture_host.captures.frame(handle) {
                    overlay::capture_image(
                        handle,
                        frame,
                        x,
                        y,
                        w,
                        h,
                        opt_f32(&opts, "opacity", 1.0),
                    );
                }
                Ok(())
            },
        )?,
    )?;

    // Input rects: drawn by the game from its own input every frame when it draws the
    // overlay (Fullscreen compatibility mode), so they keep up without a round trip.
    // The overlay window draws them from the plugin's own reading, the `pressed` / `x`,
    // `y` / `value` options.

    // draw.game_drawn() -- true when the game draws this frame itself (Fullscreen compatibility
    // mode), where draw.input_* follow the game's own input every frame. Then each frame
    // reaches the game only every few tens of ms (Settings > Plugins), so anything else drawn from Hebnix's own
    // reading lags by up to that much.
    draw.set("game_drawn", lua.create_function(|_, ()| Ok(overlay::game_frame()))?)?;

    // draw.input_key(x, y, w, h, "XboxTypeS_A", {color=, pressed=false}) -- filled while the
    // key is held. Any of the game's key names: XboxTypeS_DPad_Up, SpaceBar, LeftMouseButton, ...
    draw.set(
        "input_key",
        lua.create_function(
            |_, (x, y, w, h, key, opts): (f32, f32, f32, f32, String, Option<Table>)| {
                if key.is_empty() || !key.is_ascii() {
                    return Err(mlua::Error::RuntimeError("draw.input_key needs a key name".into()));
                }
                let live = opt_bool(&opts, "pressed", false).then_some((x, y, w, h));
                overlay::input_rect('K', &key, 0.0, (x, y, w, h), opt_rgba(&opts, "color", WHITE), live);
                Ok(())
            },
        )?,
    )?;

    // draw.input_stick(x, y, w, h, range, {color=, x=0, y=0}) -- moved by the left stick,
    // `range` pixels at full tilt. The game reads its car's steer and pitch; x and y are -1
    // to 1, up positive.
    draw.set(
        "input_stick",
        lua.create_function(
            |_, (x, y, w, h, range, opts): (f32, f32, f32, f32, f32, Option<Table>)| {
                let sx = opt_f32(&opts, "x", 0.0).clamp(-1.0, 1.0);
                let sy = opt_f32(&opts, "y", 0.0).clamp(-1.0, 1.0);
                let live = Some((x + sx * range, y - sy * range, w, h));
                overlay::input_rect('S', "", range, (x, y, w, h), opt_rgba(&opts, "color", WHITE), live);
                Ok(())
            },
        )?,
    )?;

    // draw.input_camera(x, y, w, h, range, {color=, x=0, y=0}) -- moved by the camera swivel
    // (the right stick), `range` pixels at full tilt. The game reads the player's swivel input
    // itself; x and y are -1 to 1, up positive, for the overlay window.
    draw.set(
        "input_camera",
        lua.create_function(
            |_, (x, y, w, h, range, opts): (f32, f32, f32, f32, f32, Option<Table>)| {
                let sx = opt_f32(&opts, "x", 0.0).clamp(-1.0, 1.0);
                let sy = opt_f32(&opts, "y", 0.0).clamp(-1.0, 1.0);
                let live = Some((x + sx * range, y - sy * range, w, h));
                overlay::input_rect('C', "", range, (x, y, w, h), opt_rgba(&opts, "color", WHITE), live);
                Ok(())
            },
        )?,
    )?;

    // draw.input_trigger(x, y, w, h, "left"|"right", {color=, value=0, vertical=false}) -- filled from the
    // left, `w` wide when fully pressed, or from the bottom up with `vertical`. The game reads its car's throttle (reverse for
    // "left"); value is 0 to 1.
    draw.set(
        "input_trigger",
        lua.create_function(
            |_, (x, y, w, h, side, opts): (f32, f32, f32, f32, String, Option<Table>)| {
                let value = opt_f32(&opts, "value", 0.0).clamp(0.0, 1.0);
                let up = opt_bool(&opts, "vertical", false);
                let live = (value > 0.0).then_some(if up { (x, y + h * (1.0 - value), w, h * value) } else { (x, y, w * value, h) });
                let right = if side == "right" { 1.0 } else { 0.0 } + if up { 2.0 } else { 0.0 };
                overlay::input_rect('B', "", right, (x, y, w, h), opt_rgba(&opts, "color", WHITE), live);
                Ok(())
            },
        )?,
    )?;

    install_move(lua, &draw, host)?;
    Ok(draw)
}

/// `draw.move`, `draw.move.resize` and `draw.move.reset`, written as plain
/// assignments:
///
///   hebnix.draw.move = true          the user can drag the overlay
///   hebnix.draw.move.resize = true   the user can resize it
///   hebnix.draw.move.reset = true    put it back where it started, once
///
/// `move` is a boolean you assign and a table you index, which a Lua value
/// cannot be, so it is never a real field. draw's metatable takes the write and
/// hands back a proxy table for the read.
fn install_move(lua: &Lua, draw: &Table, host: Rc<HostCtx>) -> mlua::Result<()> {
    fn truthy(value: &LuaValue) -> bool {
        !matches!(value, LuaValue::Nil | LuaValue::Boolean(false))
    }

    let proxy = lua.create_table()?;
    let proxy_meta = lua.create_table()?;
    {
        let host = Rc::clone(&host);
        proxy_meta.set(
            "__index",
            lua.create_function(move |_, (_, key): (Table, String)| {
                // reset is an action, it reads back false once done
                let state = host.layout.borrow();
                Ok(match key.as_str() {
                    "resize" => LuaValue::Boolean(state.resize_on),
                    "min_scale" => LuaValue::Number(state.min_scale as f64),
                    "max_scale" => LuaValue::Number(state.max_scale as f64),
                    _ => LuaValue::Boolean(false),
                })
            })?,
        )?;
    }
    {
        let host = Rc::clone(&host);
        proxy_meta.set(
            "__newindex",
            lua.create_function(move |_, (_, key, value): (Table, String, LuaValue)| {
                match key.as_str() {
                    "resize" => host.layout.borrow_mut().resize_on = truthy(&value),
                    // hebnix.draw.move.min_scale = 0.3, how small resize can go
                    "min_scale" | "max_scale" => {
                        let number = match value {
                            LuaValue::Number(n) => Some(n as f32),
                            LuaValue::Integer(n) => Some(n as f32),
                            _ => None,
                        };
                        let mut state = host.layout.borrow_mut();
                        if key == "min_scale" {
                            state.set_limits(number, None);
                        } else {
                            state.set_limits(None, number);
                        }
                    }
                    "reset" if truthy(&value) => {
                        let mut state = host.layout.borrow_mut();
                        if !state.layout.is_default() {
                            state.layout = super::layout::Layout::default();
                            state.save(&mut host.store.borrow_mut());
                        }
                    }
                    "reset" => {}
                    other => {
                        return Err(mlua::Error::RuntimeError(format!(
                            "hebnix.draw.move has resize, reset, min_scale and max_scale, not '{other}'"
                        )));
                    }
                }
                Ok(())
            })?,
        )?;
    }
    proxy.set_metatable(Some(proxy_meta))?;

    let meta = lua.create_table()?;
    {
        let host = Rc::clone(&host);
        meta.set(
            "__newindex",
            lua.create_function(move |_, (table, key, value): (Table, LuaValue, LuaValue)| {
                if matches!(&key, LuaValue::String(s) if s.as_bytes() == b"move") {
                    host.layout.borrow_mut().move_on = truthy(&value);
                } else if matches!(&key, LuaValue::String(s) if s.as_bytes() == b"obs") {
                    if cfg!(windows) {
                        let on = truthy(&value);
                        let mut shared = host.shared.borrow_mut();
                        if on {
                            shared.obs_only.insert(host.slug.clone());
                        } else {
                            shared.obs_only.remove(&host.slug);
                        }
                        shared.obs_requests.push((host.slug.clone(), on));
                    }
                } else {
                    table.raw_set(key, value)?;
                }
                Ok(())
            })?,
        )?;
    }
    meta.set(
        "__index",
        lua.create_function(move |_, (_, key): (Table, LuaValue)| {
            Ok(match &key {
                LuaValue::String(s) if s.as_bytes() == b"move" => LuaValue::Table(proxy.clone()),
                // nil where there is no OBS page, so a plugin can hide its checkbox
                LuaValue::String(s) if s.as_bytes() == b"obs" && cfg!(windows) => {
                    LuaValue::Boolean(host.shared.borrow().obs_only.contains(&host.slug))
                }
                _ => LuaValue::Nil,
            })
        })?,
    )?;
    draw.set_metatable(Some(meta))?;
    Ok(())
}

/// per-state ui bridge table
pub fn ui_table(lua: &Lua) -> mlua::Result<Table> {
    lua.named_registry_value(UI_TABLE_REGISTRY)
}

/// compact lua table for a parsed .save. the typed models carry the full raw
/// trees which are way too big to hand to plugins, so we pick the useful bits.
fn build_save_summary(
    lua: &Lua,
    save: &hebnix_sdk::save_file::SaveData,
    path: &std::path::Path,
) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    t.set("path", path.to_string_lossy().to_string())?;
    t.set("engine_version", save.header.engine_version)?;
    t.set("license_version", save.header.licensee_version)?;
    t.set("objects", save.objects.len())?;

    // 3 values per stat id, slots unconfirmed
    if let Some(stats) = save.stats() {
        let s = lua.create_table()?;
        for (id, values) in &stats.stats {
            let v = lua.create_table()?;
            for (i, n) in values.iter().enumerate() {
                v.set(i + 1, *n)?;
            }
            s.set(id.clone(), v)?;
        }
        t.set("stats", s)?;
        t.set("product_stat_count", stats.product_stats.len())?;
    }

    if let Some(xp) = save.xp() {
        let x = lua.create_table()?;
        x.set("level", xp.level)?;
        x.set("xp", xp.xp)?;
        x.set("total_xp", xp.total_xp)?;
        x.set("next_threshold", xp.next_threshold)?;
        t.set("xp", x)?;
    }

    if let Some(video) = save.video() {
        let v = lua.create_table()?;
        v.set("window_mode", video.window_mode.as_str())?;
        v.set("resolution", video.resolution.clone())?;
        v.set("width", video.res_width)?;
        v.set("height", video.res_height)?;
        v.set("max_fps", video.max_fps)?;
        let opts = lua.create_table()?;
        for (k, val) in &video.options {
            opts.set(k.clone(), val.clone())?;
        }
        v.set("options", opts)?;
        t.set("video", v)?;
    }

    if let Some(camera) = save.camera() {
        let c = lua.create_table()?;
        c.set("fov", camera.fov)?;
        c.set("height", camera.height)?;
        c.set("angle", camera.angle)?;
        c.set("distance", camera.distance)?;
        c.set("stiffness", camera.stiffness)?;
        c.set("swivel_speed", camera.swivel_speed)?;
        c.set("transition_speed", camera.transition_speed)?;
        c.set("ball_cam_default", camera.prefers_secondary_camera)?;
        t.set("camera", c)?;
    }

    let skills = save.skills();
    if !skills.is_empty() {
        let sk = lua.create_table()?;
        for (playlist_id, skill) in &skills {
            let entry = lua.create_table()?;
            entry.set("tier", skill.tier)?;
            entry.set(
                "tier_name",
                hebnix_sdk::utils::get_tier_name(skill.tier.max(0) as usize),
            )?;
            entry.set("matches_played", skill.matches_played)?;
            sk.set(*playlist_id, entry)?;
        }
        t.set("skills", sk)?;
    }

    // slots past 3 unknown, so pass the raw array too
    if let Some(loadout) = save.loadout() {
        let l = lua.create_table()?;
        l.set("body", loadout.body())?;
        l.set("decal", loadout.decal())?;
        l.set("wheels", loadout.wheels())?;
        l.set("boost", loadout.boost())?;
        let slots = lua.create_table()?;
        for (i, p) in loadout.products.iter().enumerate() {
            slots.set(i, *p)?;
        }
        l.set("slots", slots)?;
        l.set("team_color_id", loadout.team_paint.team_color_id)?;
        l.set("custom_color_id", loadout.team_paint.custom_color_id)?;
        t.set("loadout", l)?;
    }

    if let Some(profile) = save.profile() {
        t.set("profile_name", profile.profile_name)?;
        t.set("player_title", profile.player_title)?;
    }

    if let Some(display) = save.gameplay_display() {
        t.set("ui_scale", display.ui_scale)?;
    }

    t.set("inventory_count", save.inventory().len())?;
    t.set("recent_players_count", save.recent_players().len())?;
    t.set("observed_players_count", save.observed_players().len())?;

    Ok(t)
}

#[path = "lua_api/web_settings.rs"]
pub mod web_settings;

fn build_ui_table(lua: &Lua, host: Rc<HostCtx>) -> mlua::Result<Table> {
    let ui = lua.create_table()?;

    ui.set(
        "label",
        lua.create_function(|_, text: String| {
            if web_settings::active() {
                web_settings::widget("label", &text, serde_json::json!({"label": text}), false);
                return Ok(());
            }
            with_current_ui(|ui| {
                ui.label(text);
            });
            Ok(())
        })?,
    )?;

    ui.set(
        "heading",
        lua.create_function(|_, text: String| {
            if web_settings::active() {
                web_settings::widget("heading", &text, serde_json::json!({"label": text}), false);
                return Ok(());
            }
            with_current_ui(|ui| {
                ui.heading(text);
            });
            Ok(())
        })?,
    )?;

    ui.set(
        "colored_label",
        lua.create_function(|_, (hex, text): (String, String)| {
            if web_settings::active() {
                web_settings::widget("colored_label", &text, serde_json::json!({"label": text, "color": hex}), false);
                return Ok(());
            }
            with_current_ui(|ui| {
                let color = parse_hex_color(&hex).unwrap_or(egui::Color32::GRAY);
                ui.colored_label(color, text);
            });
            Ok(())
        })?,
    )?;

    ui.set(
        "copy_to_clipboard",
        lua.create_function(|_, text: String| {
            if web_settings::copy(&text) { return Ok(()); }
            with_current_ui(|ui| ui.ctx().copy_text(text));
            Ok(())
        })?,
    )?;
    // Persisted colour picker: ui.color_picker("key", "Label", "#rrggbb[aa]") -> hex
    // The alpha byte, when supplied, is preserved while selecting the RGB tint.
    {
        let host = Rc::clone(&host);
        ui.set(
            "color_picker",
            lua.create_function(
                move |_, (key, label, default): (String, String, Option<String>)| {
                    let fallback = default.unwrap_or_else(|| "#ffffff".to_string());
                    let mut value = host.store.borrow().get_string(&key, &fallback);
                    let had_alpha = value.trim().trim_start_matches('#').len() == 8;
                    let [r, g, b, alpha] = crate::toast::parse_hex(&value)
                        .or_else(|| crate::toast::parse_hex(&fallback))
                        .unwrap_or([255; 4]);
                    let mut rgb = [r, g, b];
                    if let Some(action) = web_settings::widget("color", &key, serde_json::json!({ "label": label, "value": format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]) }), true) {
                        if let Some(hex) = action.as_ref().and_then(serde_json::Value::as_str).and_then(parse_hex_color) {
                            value = if had_alpha {
                                format!("#{:02x}{:02x}{:02x}{alpha:02x}", hex.r(), hex.g(), hex.b())
                            } else { format!("#{:02x}{:02x}{:02x}", hex.r(), hex.g(), hex.b()) };
                            host.store.borrow_mut().set_string(&key, &value);
                        }
                        return Ok(value);
                    }
                    let changed = with_current_ui(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(&label);
                            crate::patcher::colour_picker::button(ui, &mut rgb).changed()
                        })
                        .inner
                    })
                    .unwrap_or(false);
                    if changed {
                        let color = egui::Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
                        value = if had_alpha {
                            format!(
                                "#{:02x}{:02x}{:02x}{alpha:02x}",
                                color.r(),
                                color.g(),
                                color.b()
                            )
                        } else {
                            format!("#{:02x}{:02x}{:02x}", color.r(), color.g(), color.b())
                        };
                        host.store.borrow_mut().set_string(&key, &value);
                    }
                    Ok(value)
                },
            )?,
        )?;
    }

    ui.set(
        "separator",
        lua.create_function(|_, ()| {
            if web_settings::widget("separator", "", serde_json::json!({}), false).is_some() {
                return Ok(());
            }
            with_current_ui(|ui| {
                ui.separator();
            });
            Ok(())
        })?,
    )?;

    ui.set(
        "space",
        lua.create_function(|_, px: Option<f32>| {
            if web_settings::widget("space", "", serde_json::json!({ "size": px.unwrap_or(8.0) }), false).is_some() {
                return Ok(());
            }
            with_current_ui(|ui| ui.add_space(px.unwrap_or(8.0)));
            Ok(())
        })?,
    )?;

    // ui.refresh(ms) -- draw this page again after that long (at least 16 ms, default 50), for
    // live values. While the game is closed the page is otherwise only drawn once a second.
    ui.set(
        "refresh",
        lua.create_function(|_, ms: Option<u64>| {
            let after = Duration::from_millis(ms.unwrap_or(50).max(16));
            match web_settings::ctx() {
                Some(ctx) => ctx.request_repaint_after(after),
                None => { with_current_ui(|ui| ui.ctx().request_repaint_after(after)); }
            }
            Ok(())
        })?,
    )?;

    ui.set(
        "button",
        lua.create_function(|_, text: String| {
            if let Some(action) = web_settings::widget("button", &text, serde_json::json!({ "label": text }), true) {
                return Ok(action.is_some());
            }
            Ok(with_current_ui(|ui| ui.button(text).clicked()).unwrap_or(false))
        })?,
    )?;

    {
        let host = Rc::clone(&host);
        ui.set(
            "slider",
            lua.create_function(
                move |_, (key, label, min, max, default, step): (String, String, f32, f32, Option<f32>, Option<f32>)| {
                    // ui.slider(key, label, min, max, default, step): a step of 1 gives whole numbers
                    let step = step.filter(|step| step.is_finite() && *step > 0.0 && min.is_finite() && max.is_finite());
                    let snap = |value: f32| match step {
                        Some(step) => (min + ((value - min) / step).round() * step).clamp(min, max.max(min)),
                        None => value,
                    };
                    let mut value = snap(host.store.borrow().get_number(&key, default.unwrap_or(min) as f64) as f32);
                    if let Some(action) = web_settings::widget("slider", &key, serde_json::json!({ "label": label, "value": value, "min": min, "max": max, "step": step }), true) {
                        if let Some(number) = action.as_ref().and_then(serde_json::Value::as_f64).map(|number| number as f32).filter(|number| number.is_finite() && min <= max) {
                            value = snap(number.clamp(min, max));
                            host.store.borrow_mut().set_number(&key, value as f64);
                        }
                        return Ok(value);
                    }

                    let changed = with_current_ui(|ui| {
                        let mut is_changed = false;
                        ui.horizontal(|ui| {
                            ui.label(&label);
                            let mut slider = egui::Slider::new(&mut value, min..=max);
                            if let Some(step) = step {
                                slider = slider.step_by(step as f64);
                            }
                            is_changed = ui.add(slider).changed();
                        });
                        is_changed
                    }).unwrap_or(false);
                    value = snap(value);

                    if changed {
                        host.store.borrow_mut().set_number(&key, value as f64);
                    }
                    Ok(value)
                }
            )?
        )?;
    }

    {
        let host = Rc::clone(&host);
        ui.set(
            "combo_box",
            lua.create_function(move |_, (key, label, options): (String, String, Table)| {
                let mut opts = Vec::new();
                for val in options.sequence_values::<String>() {
                    if let Ok(s) = val {
                        opts.push(s);
                    }
                }

                let mut current_val = host.store.borrow().get_string(&key, "");
                let mut changed = false;

                if !opts.contains(&current_val) && !opts.is_empty() {
                    current_val = opts[0].clone();
                    changed = true;
                }
                if let Some(action) = web_settings::widget("select", &key, serde_json::json!({ "label": label, "value": current_val, "options": opts }), true) {
                    if let Some(choice) = action.as_ref().and_then(serde_json::Value::as_str).filter(|choice| opts.iter().any(|option| option == *choice)) {
                        current_val = choice.to_owned();
                        changed = true;
                    }
                    if changed { host.store.borrow_mut().set_string(&key, &current_val); }
                    return Ok(current_val);
                }

                let _ = with_current_ui(|ui| {
                    ui.horizontal(|ui| {
                        ui.label(&label);
                        egui::ComboBox::from_id_salt(&key)
                            .selected_text(&current_val)
                            .show_ui(ui, |ui| {
                                for opt in &opts {
                                    if ui
                                        .selectable_value(&mut current_val, opt.clone(), opt)
                                        .changed()
                                    {
                                        changed = true;
                                    }
                                }
                            });
                    });
                });

                if changed {
                    host.store.borrow_mut().set_string(&key, &current_val);
                }
                Ok(current_val)
            })?,
        )?;
    }

    // Persisted key bind, set by pressing it: ui.keybind("key", "Label", default) -> the bind
    // ("tab", "left ctrl", "num 1", "mouse_x1", "controller_a"; "" for none). Bind waits for the
    // next key or controller button (Esc cancels), Clear empties it. Check it with
    // hebnix.is_bind_pressed(bind); hebnix.bind_type_label and ui.bind_icon describe it.
    {
        let host = Rc::clone(&host);
        ui.set(
            "keybind",
            lua.create_function(
                move |_, (key, label, default): (String, String, Option<String>)| {
                    let id = format!("{}/{key}", host.slug);
                    let mut value = host.store.borrow().get_string(&key, default.as_deref().unwrap_or(""));
                    let (result, waiting, busy) = keybind_poll(&id);
                    if let Some(Some(bind)) = result {
                        value = bind;
                        host.store.borrow_mut().set_string(&key, &value);
                    }
                    if let Some(action) = web_settings::widget("keybind", &key, serde_json::json!({
                        "label": label, "value": value, "waiting": waiting, "busy": busy,
                    }), true) {
                        match action.as_ref().and_then(serde_json::Value::as_str) {
                            Some("bind") => keybind_start(&id, web_settings::ctx()),
                            Some("clear") if !value.is_empty() => {
                                value.clear();
                                host.store.borrow_mut().set_string(&key, &value);
                            }
                            _ => {}
                        }
                        return Ok(value);
                    }
                    let mut cleared = false;
                    let _ = with_current_ui(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(&label);
                            if waiting {
                                ui.spinner();
                                ui.label("Press a key or button... (Esc cancels)");
                                ui.ctx().request_repaint_after(Duration::from_millis(100));
                                return;
                            }
                            if value.is_empty() { ui.weak("None"); } else { ui.strong(&value); }
                            if ui.add_enabled(!busy, egui::Button::new("Bind")).clicked() {
                                keybind_start(&id, Some(ui.ctx().clone()));
                            }
                            if !value.is_empty() && ui.button("Clear").clicked() {
                                cleared = true;
                            }
                        });
                    });
                    if cleared {
                        value.clear();
                        host.store.borrow_mut().set_string(&key, &value);
                    }
                    Ok(value)
                },
            )?,
        )?;
    }

    // Persisted checkbox: ui.checkbox("key", "Label", default) -> bool
    {
        let host = Rc::clone(&host);
        ui.set(
            "checkbox",
            lua.create_function(
                move |_, (key, label, default): (String, String, Option<bool>)| {
                    let mut value = host.store.borrow().get_bool(&key, default.unwrap_or(false));
                    if let Some(action) = web_settings::widget("checkbox", &key, serde_json::json!({ "label": label, "value": value }), true) {
                        if let Some(on) = action.as_ref().and_then(serde_json::Value::as_bool) {
                            value = on;
                            host.store.borrow_mut().set_bool(&key, value);
                        }
                        return Ok(value);
                    }
                    let changed = with_current_ui(|ui| ui.checkbox(&mut value, label).changed())
                        .unwrap_or(false);
                    if changed {
                        host.store.borrow_mut().set_bool(&key, value);
                    }
                    Ok(value)
                },
            )?,
        )?;
    }

    // Update both the live edit buffer and the persisted value.
    {
        let host = Rc::clone(&host);
        ui.set(
            "set_text_input",
            lua.create_function(move |_, (key, value): (String, String)| {
                host.text_bufs.borrow_mut().insert(key.clone(), value.clone());
                host.store.borrow_mut().set_string(&key, &value);
                Ok(())
            })?,
        )?;
    }

    // Persisted text input: ui.text_input("key", "placeholder") -> string
    {
        let host = Rc::clone(&host);
        ui.set(
            "text_input",
            lua.create_function(move |_, (key, placeholder): (String, Option<String>)| {
                let mut buf = {
                    let bufs = host.text_bufs.borrow();
                    match bufs.get(&key) {
                        Some(b) => b.clone(),
                        None => host.store.borrow().get_string(&key, ""),
                    }
                };
                #[cfg(windows)]
                if let Some(value) = web_text_input(&host, &key, placeholder.as_deref(), &buf, false) {
                    return Ok(value);
                }
                let committed = with_current_ui(|ui| {
                    let mut edit = egui::TextEdit::singleline(&mut buf);
                    if let Some(ph) = &placeholder {
                        edit = edit.hint_text(ph.clone());
                    }
                    let response = ui.add(edit);
                    response.lost_focus()
                })
                .unwrap_or(false);
                host.text_bufs.borrow_mut().insert(key.clone(), buf.clone());
                if committed {
                    host.store.borrow_mut().set_string(&key, &buf);
                }
                Ok(buf)
            })?,
        )?;
    }
    // Persisted password input: ui.password_input("key", "placeholder") -> string
    {
        let host = Rc::clone(&host);
        ui.set(
            "password_input",
            lua.create_function(move |_, (key, placeholder): (String, Option<String>)| {
                let mut buf = {
                    let bufs = host.text_bufs.borrow();
                    match bufs.get(&key) {
                        Some(b) => b.clone(),
                        None => host.store.borrow().get_string(&key, ""),
                    }
                };

                #[cfg(windows)]
                if let Some(value) = web_text_input(&host, &key, placeholder.as_deref(), &buf, true) {
                    return Ok(value);
                }
                let committed = with_current_ui(|ui| {
                    let mut edit = egui::TextEdit::singleline(&mut buf).password(true);

                    if let Some(ph) = &placeholder {
                        edit = edit.hint_text(ph.clone());
                    }

                    let response = ui.add(edit);
                    response.lost_focus()
                })
                .unwrap_or(false);

                host.text_bufs.borrow_mut().insert(key.clone(), buf.clone());

                if committed {
                    host.store.borrow_mut().set_string(&key, &buf);
                }

                Ok(buf)
            })?,
        )?;
    }

    {
        ui.set(
            "readonly_textbox",
            lua.create_function(move |_, (text, height): (String, Option<f32>)| {
                if web_settings::widget("readonly", "", serde_json::json!({ "label": text, "height": height.unwrap_or(260.0).max(48.0) }), false).is_some() {
                    return Ok(());
                }
                let _ = with_current_ui(|ui| {
                    let display_text = text;
                    let height = height.unwrap_or(260.0).max(48.0);
                    egui::ScrollArea::vertical()
                        .max_height(height)
                        .show(ui, |ui| crate::panel::followed(ui, |ui| {
                            ui.monospace(&display_text);
                        }));
                });
                Ok(())
            })?,
        )?;
    }

    // ui.image("logo.png", {width=, height=, x=, y=, tint="#rrggbb[aa]"})
    // false when the file isn't in the plugin's assets folder, or for a url
    // hebnix holds no cached avatar for. x and y need both sizes, they paint
    // in place so images can stack instead of pushing the layout cursor along.
    {
        let host = Rc::clone(&host);
        ui.set(
            "image",
            lua.create_function(move |_, (path, opts): (String, Option<Table>)| {
                let (bytes, uri) = if is_http_url(&path) {
                    // plugin's own urls never land in this cache, only tracker profile avatars do
                    match tracker_client().avatar_bytes(&path) {
                        Some(bytes) => (bytes, format!("bytes://remote/{path}")),
                        None => return Ok(false),
                    }
                } else {
                    match load_asset(&host, &path) {
                        Some(bytes) => (bytes, format!("bytes://plugin/{}/{}", host.slug, path)),
                        None => return Ok(false),
                    }
                };
                if web_settings::active() { return Ok(web_settings::image(&path, bytes.as_ref(), &opts)); }
                let w = opt_num(&opts, "width");
                let h = opt_num(&opts, "height");
                let at = match (opt_num(&opts, "x"), opt_num(&opts, "y")) {
                    (Some(x), Some(y)) => Some(egui::vec2(x, y)),
                    _ => None,
                };
                let tint = opts
                    .as_ref()
                    .and_then(|t| t.get::<String>("tint").ok())
                    .and_then(|s| parse_hex_color(&s));

                let drawn = with_current_ui(|ui| {
                    let mut img = egui::Image::from_bytes(uri, bytes);
                    if let Some(c) = tint {
                        img = img.tint(c);
                    }
                    match (w, h) {
                        (Some(w), Some(h)) => {
                            img = img.fit_to_exact_size(egui::vec2(w, h));
                        }
                        (Some(w), None) => img = img.max_width(w),
                        _ => {}
                    }
                    match (at, w, h) {
                        (Some(offset), Some(w), Some(h)) => {
                            // off the cursor, not min_rect, so a stack lands
                            // below whatever was drawn before it
                            let min = ui.cursor().min + offset;
                            img.paint_at(ui, egui::Rect::from_min_size(min, egui::vec2(w, h)));
                        }
                        _ => {
                            ui.add(img);
                        }
                    }
                    true
                })
                .unwrap_or(false);
                Ok(drawn)
            })?,
        )?;
    }

    // ui.bind_icon("controller_a", {width=, height=, x=, y=, tint="#rrggbb[aa]"})
    // draws the button-prompt icon for a bind string (xbox/playstation/dinput,
    // whichever is currently connected for dinput binds). false for keyboard
    // binds or buttons with no icon in the pack (e.g. the guide/PS button) -
    // pair with hebnix.bind_type_label to also show "(Xinput)" etc as text.
    ui.set(
        "bind_icon",
        lua.create_function(move |_, (bind, opts): (String, Option<Table>)| {
            let Some(resolved) = hebnix_sdk::input::resolve_bind_string(&bind) else {
                return Ok(false);
            };
            let Some((bytes, cache_key)) = crate::plugins::gamepad_icons::bind_icon(&resolved)
            else {
                return Ok(false);
            };

            if web_settings::active() { return Ok(web_settings::image(&cache_key, bytes.as_ref(), &opts)); }
            let w = opt_num(&opts, "width");
            let h = opt_num(&opts, "height");
            let at = match (opt_num(&opts, "x"), opt_num(&opts, "y")) {
                (Some(x), Some(y)) => Some(egui::vec2(x, y)),
                _ => None,
            };
            let tint = opts
                .as_ref()
                .and_then(|t| t.get::<String>("tint").ok())
                .and_then(|s| parse_hex_color(&s));

            let drawn = with_current_ui(|ui| {
                let uri = format!("bytes://gamepad-icon/{cache_key}.svg");
                let mut img = egui::Image::from_bytes(uri, bytes);
                if let Some(c) = tint {
                    img = img.tint(c);
                }
                match (w, h) {
                    (Some(w), Some(h)) => {
                        img = img.fit_to_exact_size(egui::vec2(w, h));
                    }
                    (Some(w), None) => img = img.max_width(w),
                    _ => {}
                }
                match (at, w, h) {
                    (Some(offset), Some(w), Some(h)) => {
                        let min = ui.cursor().min + offset;
                        img.paint_at(ui, egui::Rect::from_min_size(min, egui::vec2(w, h)));
                    }
                    _ => {
                        ui.add(img);
                    }
                }
                true
            })
            .unwrap_or(false);
            Ok(drawn)
        })?,
    )?;

    // ui.horizontal(function() ... end)
    ui.set(
        "horizontal",
        lua.create_function(|lua, f: mlua::Function| {
            let ui_tbl: Table = ui_table(lua)?;
            if web_settings::container("horizontal", "", serde_json::json!({}), || f.call::<()>(ui_tbl.clone()))? {
                return Ok(());
            }
            with_current_ui(|outer| {
                outer.horizontal(|inner| {
                    with_ui_scope(inner, || {
                        if let Err(e) = f.call::<()>(ui_tbl.clone()) {
                            tracing::warn!("plugin ui.horizontal callback error: {e}");
                        }
                    });
                });
            });
            Ok(())
        })?,
    )?;

    // ui.collapsing("Label", function(ui) ... end) -- starts folded
    ui.set(
        "collapsing",
        lua.create_function(|lua, (label, f): (String, mlua::Function)| {
            let ui_tbl: Table = ui_table(lua)?;
            if web_settings::container("collapsing", &label, serde_json::json!({"label": label}), || f.call::<()>(ui_tbl.clone()))? {
                return Ok(());
            }
            with_current_ui(|outer| {
                egui::CollapsingHeader::new(&label)
                    .id_salt(&label)
                    .show(outer, |inner| {
                        with_ui_scope(inner, || {
                            if let Err(e) = f.call::<()>(ui_tbl.clone()) {
                                tracing::warn!("plugin ui.collapsing callback error: {e}");
                            }
                        });
                    });
            });
            Ok(())
        })?,
    )?;

    // ui.columns(left_fn, right_fn [, right_width]) -- two blocks side by side.
    // the right one is right_width points wide (default 280), the left takes
    // the rest. each callback gets the ui table.
    ui.set(
        "columns",
        lua.create_function(
            |lua, (left, right, right_width): (mlua::Function, mlua::Function, Option<f32>)| {
                let ui_tbl: Table = ui_table(lua)?;
                if web_settings::container("columns", "", serde_json::json!({"width": right_width.unwrap_or(280.0)}), || {
                    web_settings::container("column", "left", serde_json::json!({}), || left.call::<()>(ui_tbl.clone()))?;
                    web_settings::container("column", "right", serde_json::json!({}), || right.call::<()>(ui_tbl.clone()))?;
                    Ok(())
                })? {
                    return Ok(());
                }
                with_current_ui(|outer| {
                    let spacing = outer.spacing().item_spacing.x;
                    let total = outer.available_width();
                    let right_width = right_width
                        .unwrap_or(280.0)
                        .clamp(120.0, (total * 0.6).max(120.0));
                    let left_width = (total - right_width - spacing * 2.0 - 2.0).max(80.0);
                    outer.horizontal_top(|row| {
                        let column = |row: &mut egui::Ui, width: f32, f: &mlua::Function| {
                            row.allocate_ui_with_layout(
                                egui::vec2(width, 0.0),
                                egui::Layout::top_down(egui::Align::LEFT),
                                |inner| {
                                    inner.set_width(width);
                                    with_ui_scope(inner, || {
                                        if let Err(e) = f.call::<()>(ui_tbl.clone()) {
                                            tracing::warn!("plugin ui.columns callback error: {e}");
                                        }
                                    });
                                },
                            );
                        };
                        column(row, left_width, &left);
                        row.separator();
                        column(row, right_width, &right);
                    });
                });
                Ok(())
            },
        )?,
    )?;

    // ui.scroll_area(max_height, function(ui) ... end) -- vertical scroll
    // area that follows its newest line until the user scrolls up
    ui.set(
        "scroll_area",
        lua.create_function(|lua, (max_height, f): (f32, mlua::Function)| {
            let ui_tbl: Table = ui_table(lua)?;
            if web_settings::container("scroll", "", serde_json::json!({"height": max_height.max(20.0)}), || f.call::<()>(ui_tbl.clone()))? {
                return Ok(());
            }
            with_current_ui(|outer| {
                egui::ScrollArea::vertical()
                    .max_height(max_height.max(20.0))
                    .auto_shrink([false, true])
                    .stick_to_bottom(true)
                    .show(outer, |inner| crate::panel::followed(inner, |inner| {
                        with_ui_scope(inner, || {
                            if let Err(e) = f.call::<()>(ui_tbl.clone()) {
                                tracing::warn!("plugin ui.scroll_area callback error: {e}");
                            }
                        });
                    }));
            });
            Ok(())
        })?,
    )?;

    Ok(ui)
}

fn web_text_input(host: &HostCtx, key: &str, placeholder: Option<&str>, buf: &str, password: bool) -> Option<String> {
    let kind = if password { "password" } else { "text" };
    let action = web_settings::widget(kind, key, serde_json::json!({
        "label": placeholder.unwrap_or(key), "value": buf,
    }), true)?;
    if let Some(value) = action.as_ref().and_then(serde_json::Value::as_str) {
        host.text_bufs.borrow_mut().insert(key.to_owned(), value.to_owned());
        host.store.borrow_mut().set_string(key, value);
        return Some(value.to_owned());
    }
    Some(buf.to_owned())
}

/// save the plugin window pos for next session. two disk writes, dont call it
/// per frame.
pub fn persist_window_pos(host: &HostCtx, x: f32, y: f32) {
    if x >= 0.0 && y >= 0.0 {
        let mut store = host.store.borrow_mut();
        store.set_number("__win_x", x as f64);
        store.set_number("__win_y", y as f64);
    }
}
