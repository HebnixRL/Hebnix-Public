mod app;
mod auto_upload_replays;
mod cli;
mod bot_detection;
mod replay_metadata;
mod replay_scan;
mod replay_timeline;
mod replay_training;
mod dolly_cam;
mod input_recorder;
mod replay_source;
mod replay_history_log;
mod ball {
    pub use crate::patcher::ball::*;
}
mod boost_patcher {
    pub use crate::patcher::boost_patcher::*;
}
mod car_patcher {
    pub use crate::patcher::car_patcher::*;
}
#[cfg(target_os = "linux")]
mod colours {
    pub use crate::patcher::colours::*;
}
mod cosmetic_thumbnail {
    pub use crate::patcher::cosmetic_thumbnail::*;
}
mod cosmetic_upk {
    pub use crate::patcher::cosmetic_upk::*;
}
mod decal_patcher {
    pub use crate::patcher::decal_patcher::*;
}
mod deep_link;
mod discord_link;
#[cfg(target_os = "windows")]
mod dpi_fix;
#[cfg(target_os = "linux")]
#[path = "dpi_fix_linux.rs"]
mod dpi_fix;
mod epic_connection;
#[cfg(target_os = "linux")]
mod glx_preload;
mod ingame_menu;
#[cfg(target_os = "windows")]
mod hotkey;
#[cfg(target_os = "linux")]
#[path = "hotkey_linux.rs"]
mod hotkey;
#[cfg(target_os = "windows")]
mod monitor;
#[cfg(target_os = "linux")]
#[path = "monitor_linux.rs"]
mod monitor;
mod veryimportantfile;
mod patch_core {
    pub use crate::patcher::patch_core::*;
}
mod banner_border;
mod profile_pictures;
mod scoreboard;
mod runtime_assets;
mod speed_patch {
    pub use crate::patcher::speed_patch::*;
}
mod swapper {
    pub use crate::patcher::swapper::*;
}
mod neko;
mod tray;
mod upk_keys {
    pub use crate::patcher::upk_keys::*;
}
#[cfg(target_os = "windows")]
mod watchdog;
#[cfg(target_os = "linux")]
#[path = "watchdog_linux.rs"]
mod watchdog;
#[cfg(target_os = "windows")]
mod visibility;
#[cfg(target_os = "linux")]
#[path = "visibility_linux.rs"]
mod visibility;

use hebnix_kit::{
    config, edition, file_pick, fonts, gamepad_icons, hooks, i18n, image_cache, layout,
    maintenance, map_name, messages, msg_types, notifications, panel, theme, toast, ui_work,
    rl_launch_setup, update, rl_launch, web_actions, window_state, winutil,
};
use hebnix_patcher as patcher;
use hebnix_patcher::{item_cleanup, owned_inventory, replay_history_patch};
pub use hebnix_overlay::{overlay, plugins, preview_server, screen, webview};
#[cfg(target_os = "windows")]
pub use hebnix_overlay::obs;
pub use hebnix_lan::{
    discord_presence, multiplayer_assets, multiplayer_lan, presets, recovery_tasks, spoofer,
    statsapi_ini, training_shots,
};
#[cfg(target_os = "windows")]
pub use hebnix_lan::hosts_file;
pub use hebnix_ui::{modern_ui, ui};

use app::HebnixApp;

/// what the patcher and the preview server call across the crate layers
fn register_hooks() {
    let _ = hooks::PREVIEW_WARM.set(preview_server::warm);
    let _ = hooks::REPLACEMENT_RUNNING.set(watchdog::replacement_is_running);
    let _ = hooks::WATCHDOG_READY.set(watchdog::is_ready);
    let _ = hooks::WATCHDOG_SPAWN.set(watchdog::spawn);
    let _ = patcher::workshop_menu::UI_HOOKS.set(patcher::workshop_menu::UiHooks {
        all_maps: ui::workshop::ingame_menu::all_maps,
        refresh_list: ui::workshop::ingame_menu::refresh,
        ensure_textures: ui::workshop::ensure_workshop_textures,
    });
}

fn load_window_icon(base_dir: &std::path::Path) -> Option<eframe::egui::IconData> {
    let bytes =
        std::fs::read(base_dir.join("hebnix.ico")).unwrap_or_else(|_| tray::EMBEDDED_ICON.to_vec());
    let img = image::load_from_memory(&bytes).ok()?;
    let rgba = img.to_rgba8();
    let (width, height) = rgba.dimensions();
    Some(eframe::egui::IconData {
        rgba: rgba.into_raw(),
        width,
        height,
    })
}

fn open_fresh_log(base_dir: &std::path::Path) -> std::io::Result<std::fs::File> {
    let log_path = base_dir.join("hebnix.log");
    let old_log_path = base_dir.join("hebnix.log.old");

    match std::fs::remove_file(&old_log_path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    match std::fs::rename(&log_path, &old_log_path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }

    std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(log_path)
}

fn setup_logging(base_dir: &std::path::Path) {
    use tracing_subscriber::fmt::writer::MakeWriterExt;

    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| "info,wgpu_core=warn,wgpu_hal=warn,naga=warn".into());

    // sync writer, nothing buffered so the log survives a hard crash.
    let log_file = open_fresh_log(base_dir).map_err(|error| {
        eprintln!("failed to refresh hebnix.log: {error}");
    });

    match log_file {
        Ok(file) => {
            let file = std::sync::Mutex::new(file);
            tracing_subscriber::fmt()
                .with_env_filter(filter)
                .with_ansi(false)
                .with_writer(file.and(std::io::stdout))
                .init();
        }
        Err(()) => {
            tracing_subscriber::fmt().with_env_filter(filter).init();
        }
    }
}

/// The cleanup watchdog runs while Hebnix is closed and while the next one starts,
/// so it appends to its own log instead of rotating hebnix.log.
fn setup_watchdog_logging(base_dir: &std::path::Path) {
    const MAX_BYTES: u64 = 256 * 1024;

    let path = base_dir.join("watchdog.log");
    if std::fs::metadata(&path).is_ok_and(|log| log.len() > MAX_BYTES) {
        let _ = std::fs::remove_file(&path);
    }
    let filter = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into());
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(false)
        // opened per line: an uninstall must be able to delete the folder meanwhile
        .with_writer(move || -> Box<dyn std::io::Write> {
            match std::fs::OpenOptions::new().create(true).append(true).open(&path) {
                Ok(file) => Box::new(file),
                Err(_) => Box::new(std::io::sink()),
            }
        })
        .try_init();
}

fn setup_panic_hook(base_dir: &std::path::Path) {
    let crash_path = base_dir.join("crash.txt");
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let backtrace = std::backtrace::Backtrace::force_capture();
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let thread = std::thread::current();
        let text = format!(
            "=== PANIC (unix time {ts}, thread {:?}) ===\n{info}\n\nbacktrace:\n{backtrace}\n\n",
            thread.name().unwrap_or("<unnamed>")
        );
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&crash_path)
        {
            use std::io::Write;
            let _ = f.write_all(text.as_bytes());
        }
        tracing::error!("PANIC: {info}");
        default_hook(info);
    }));
}

#[cfg(target_os = "windows")]
/// Only `--safe-rendering`, or a machine without Direct3D 11, draws with these. Otherwise
/// patches/egui-wgpu sees the DX12 composition setup and draws with Direct3D 11 itself.
fn dcomp_wgpu_options() -> eframe::egui_wgpu::WgpuConfiguration {
    use eframe::wgpu;

    let mut options = eframe::egui_wgpu::WgpuConfiguration::default();
    if let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) = &mut options.wgpu_setup {
        let desc = &mut setup.instance_descriptor;
        desc.backends = wgpu::Backends::DX12;
        desc.backend_options.dx12.shader_compiler = wgpu::Dx12Compiler::Fxc;
        desc.backend_options.dx12.presentation_system = if window_state::safe_rendering() {
            wgpu::Dx12SwapchainKind::DxgiFromHwnd
        } else {
            wgpu::Dx12SwapchainKind::DxgiFromVisual
        };
        // the default Performance hint reserves 128MB+ device and 64MB+ host blocks up front
        // for a UI that needs a few MB. MemoryUsage uses 8MB/4MB blocks.
        let base = std::sync::Arc::clone(&setup.device_descriptor);
        setup.device_descriptor = std::sync::Arc::new(move |adapter| {
            let mut descriptor = base(adapter);
            descriptor.memory_hints = wgpu::MemoryHints::MemoryUsage;
            // each takes 32 bytes up front, and the default is a million of them
            descriptor.required_limits.max_non_sampler_bindings = 65_536;
            descriptor
        });
    }
    options
}

#[cfg(target_os = "linux")]
fn main() -> eframe::Result {
    glx_preload::hide_from_loader();
    // glibc otherwise gives the threads up to eight 64 MB heaps per core, and what one
    // frees stays with it. Before any thread is started.
    #[cfg(target_env = "gnu")]
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, 2);
        // Left to itself glibc raises these once large buffers are freed, so the package
        // checks' buffers then land in the heaps and leave holes in them. Fixed, they are
        // mapped on their own and handed back when freed.
        libc::mallopt(libc::M_MMAP_THRESHOLD, 128 * 1024);
        libc::mallopt(libc::M_TRIM_THRESHOLD, 128 * 1024);
    }
    // `hebnix <command>` talks to the running app and never opens a window
    if let Some(invocation) = cli::parse(&std::env::args().skip(1).collect::<Vec<_>>()) {
        std::process::exit(cli::run(invocation));
    }
    register_hooks();
    unsafe {
        crate::webview::render_mode::init();
        if std::env::var_os("WAYLAND_DISPLAY").is_some_and(|value| !value.is_empty()) {
            std::env::set_var("GDK_BACKEND", "wayland");
        }
    }

    if let Some(code) = spoofer::maybe_handle_privileged_cli() {
        std::process::exit(code);
    }

    let base_dir = config::base_dir();
    if let Some(parent_pid) = watchdog::parent_pid() {
        setup_watchdog_logging(&config::base_dir());
        watchdog::run(parent_pid);
        return Ok(());
    }
    // before the log is rotated: a second launch must not wipe the running instance's log
    let Some(_lock) = winutil::acquire_single_instance() else {
        // a deep link still has to reach the running instance
        deep_link::register_and_queue_from_args(&base_dir);
        // the command line only wants it running, not raised
        if !cli::tray_requested() {
            winutil::focus_existing_instance();
        }
        return Ok(());
    };
    setup_logging(&base_dir);
    deep_link::register_and_queue_from_args(&base_dir);
    setup_panic_hook(&base_dir);
    tracing::info!("Hebnix {} starting", app::APP_VERSION);
    multiplayer_lan::raise_net_admin_ambient();

    let cfg = config::Config::load(&base_dir);
    i18n::init(&cfg.settings.language, Some(base_dir.join("locales")));

    spoofer::restore_if_crashed(&base_dir);
    if let Err(error) = spoofer::cleanup_websocket_once(&base_dir) {
        tracing::warn!("WebSocket proxy cleanup: {error}");
    }
    let _ = watchdog::spawn();

    hebnix_sdk::process::exempt_own_window_decorations();

    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_title("Hebnix")
        .with_inner_size([
            (cfg.window.width as f32).max(app::MIN_WIDTH),
            (cfg.window.height as f32).max(app::MIN_HEIGHT),
        ])
        .with_min_inner_size([app::MIN_WIDTH, app::MIN_HEIGHT])
        .with_transparent(true)
        .with_decorations(false)
        .with_visible(!(cfg.settings.start_in_tray || cli::tray_requested()));
    #[cfg(target_os = "linux")]
    if let (Some(x), Some(y)) = (cfg.window.x, cfg.window.y) {
        viewport = viewport.with_position([x as f32, y as f32]);
    }
    if let Some(icon) = load_window_icon(&base_dir) {
        viewport = viewport.with_icon(icon);
    }

    #[cfg_attr(not(target_os = "linux"), allow(unused_mut))]
    let mut options = eframe::NativeOptions {
        viewport,
        // drawn on the CPU unless GPU acceleration is on, which needs OpenGL and its driver
        renderer: if cfg.settings.gpu_acceleration { eframe::Renderer::Glow } else { eframe::Renderer::Wgpu },
        glow_options: eframe::egui_glow::GlowConfiguration {
            vsync: false,
            ..Default::default()
        },
        ..Default::default()
    };
    // only the main window: the game overlay still picks Wayland for itself
    let has = |name| std::env::var_os(name).is_some_and(|value| !value.is_empty());
    let x11 = cfg.settings.hide_method.use_x11(has("NIRI_SOCKET"), has("DISPLAY"));
    tracing::info!(method = ?cfg.settings.hide_method, x11, "main window backend");
    if x11 {
        // winit guesses the scale from the monitor's physical size (1.1667 here),
        // which made the XWayland window 17% bigger than the native one.
        if !has("WINIT_X11_SCALE_FACTOR") {
            unsafe { std::env::set_var("WINIT_X11_SCALE_FACTOR", "1") };
        }
        options.event_loop_builder = Some(Box::new(|builder| {
            use winit::platform::x11::EventLoopBuilderExtX11;
            builder.with_x11();
        }));
    }

    let result = eframe::run_native(
        "Hebnix",
        options,
        Box::new(|cc| {
            let mut app = HebnixApp::new(cc);
            app.enable_modern_ui(cc);
            Ok(Box::new(app))
        }),
    );
    watchdog::finish_live_handoff();
    result
}

#[cfg(target_os = "windows")]
fn main() -> eframe::Result {
    if rl_launch::is_wrapper_launch() {
        if let Err(error) = rl_launch::run_wrapper() {
            rl_launch::report_wrapper_error(&error);
        }
        return Ok(());
    }
    // `hebnix <command>` talks to the running app and never opens a window
    if let Some(invocation) = cli::parse(&std::env::args().skip(1).collect::<Vec<_>>()) {
        std::process::exit(cli::run(invocation));
    }
    register_hooks();
    // TEMP-HASHED-DUMP: remove after verification
    if let (Some(flag), Some(dir), Some(out)) = (std::env::args().nth(1), std::env::args().nth(2), std::env::args().nth(3)) {
        if flag == "--temp-dump-hashed" {
            let started = std::time::Instant::now();
            let dir = std::path::PathBuf::from(dir);
            let names = patcher::hashed_packages::names(&dir);
            let mut text = format!("{} names in {} ms\n", names.len(), started.elapsed().as_millis());
            for (name, file) in &names {
                text.push_str(&format!("{name}\t{}\n", file.file_name().unwrap().to_string_lossy()));
            }
            for probe in ["body_TwilightEagleT1_SF.upk", "body_TwilightEagleT1_T_SF.upk", "body_TwilightEagleT2_SF.upk", "wheel_twilighteagle_SF.upk", "engineaudio_twilighteagle_SF.upk", "Skin_TwilightEagleT1_Flames_SF.upk", "body_eagle_SF.upk"] {
                text.push_str(&format!("PROBE {probe} -> {}\n", patcher::game_path::resolve(&dir, probe).display()));
            }
            text.push_str("PER-FILE\n");
            let mut files: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).filter(|p| { let n = p.file_name().unwrap().to_string_lossy().to_string(); n.starts_with('p') && n.len() > 21 && n[1..21].chars().all(|c| c.is_ascii_hexdigit()) && n.to_ascii_lowercase().ends_with("_sf.upk") }).collect();
            files.sort();
            for file in files {
                let names = patcher::hashed_packages::package_names(&file).unwrap_or_else(|e| vec![format!("ERR {e}")]);
                text.push_str(&format!("{}\t{}\n", file.file_name().unwrap().to_string_lossy(), names.join(",")));
            }
            let _ = std::fs::write(out, text);
            return Ok(());
        }
    }
    if patcher::workshop_menu::handle_uninstall_worker() { return Ok(()); }
    if let Some(parent_pid) = watchdog::parent_pid() {
        setup_watchdog_logging(&config::base_dir());
        watchdog::run(parent_pid);
        return Ok(());
    }
    let relocation = maintenance::relocate_on_launch(false);
    if matches!(&relocation, Ok(true)) {
        return Ok(());
    }
    let base_dir = config::base_dir();
    // before the log is rotated: a second launch must not wipe the running instance's log
    let Some(_mutex) = winutil::acquire_single_instance() else {
        // a deep link still has to reach the running instance
        deep_link::register_and_queue_from_args(&base_dir);
        winutil::focus_existing_instance();
        return Ok(());
    };
    setup_logging(&base_dir);
    if let Err(error) = relocation {
        tracing::warn!("Hebnix installation: {error}");
    }
    deep_link::register_and_queue_from_args(&base_dir);
    if let Err(error) = runtime_assets::ensure_present(&base_dir) {
        tracing::warn!("failed to prepare Hebnix runtime assets: {error}");
    }
    if let Err(error) = multiplayer_assets::ensure_present(&base_dir) {
        tracing::warn!("failed to prepare Hebnix multiplayer assets: {error}");
    }
    setup_panic_hook(&base_dir);
    tracing::info!("Hebnix {} starting", app::APP_VERSION);
    tracing::info!(
        safe_rendering = window_state::safe_rendering(),
        "main window rendering mode"
    );

    let cfg = config::Config::load(&base_dir);
    tracing::info!(
        pid = std::process::id(),
        base_dir = %base_dir.display(),
        "startup configuration loaded"
    );
    i18n::init(&cfg.settings.language, Some(base_dir.join("locales")));
    tracing::info!("startup localization initialized");

    let cfg = config::Config::load(&base_dir);
    let shortcut_base = base_dir.clone();
    std::thread::spawn(move || maintenance::first_launch_shortcut(&shortcut_base));
    tracing::info!("startup single-instance guard acquired");

    hosts_file::repair_at_startup();
    spoofer::restore_if_crashed(&base_dir);
    tracing::info!("checking legacy WebSocket cleanup");
    if let Err(error) = spoofer::cleanup_websocket_once(&base_dir) {
        tracing::warn!("WebSocket proxy cleanup: {error}");
    }
    tracing::info!("legacy WebSocket cleanup check complete");
    if !watchdog::spawn() {
        patcher::live_cosmetics::unavailable("Live cosmetics unavailable: the cleanup watchdog could not start. Restart Hebnix to retry.");
        tracing::warn!("Live cosmetics disabled because the cleanup watchdog could not start");
    }

    tracing::info!("checking WebView2 runtime");
    webview::runtime::ensure_present();

    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_title("Hebnix")
        .with_inner_size([
            (cfg.window.width as f32).max(app::MIN_WIDTH),
            (cfg.window.height as f32).max(app::MIN_HEIGHT),
        ])
        .with_min_inner_size([app::MIN_WIDTH, app::MIN_HEIGHT])
        .with_transparent(!window_state::safe_rendering())
        .with_visible(!(cfg.settings.start_in_tray || cli::tray_requested()) || window_state::safe_rendering());
    if let Some(icon) = load_window_icon(&base_dir) {
        viewport = viewport.with_icon(icon);
    }

    let options = eframe::NativeOptions {
        viewport,
        wgpu_options: dcomp_wgpu_options(),
        ..Default::default()
    };

    eframe::egui_wgpu::use_gpu(cfg.settings.gpu_acceleration);
    tracing::info!("starting main window renderer");
    let result = eframe::run_native(
        "Hebnix",
        options,
        Box::new(move |cc| {
            let mut app = HebnixApp::new(cc);
            app.enable_modern_ui(cc);
            Ok(Box::new(app))
        }),
    );
    if let Err(error) = &result {
        tracing::error!(%error, "main window renderer failed");
    }
    watchdog::finish_live_handoff();
    result
}
