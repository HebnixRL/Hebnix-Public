//! egui screens and the modern web UI. sits above the patcher, overlay and lan crates
//! and below the app binary.

pub use hebnix_kit::{
    browser, config, edition, file_pick, fonts, gamepad_icons, hooks, i18n, image_cache, layout,
    maintenance, map_name, messages, msg_types, notifications, panel, rl_launch, theme, toast, ui_work, update,
    web_actions, window_state, winutil,
};
pub use hebnix_patcher as patcher;
pub use hebnix_patcher::{item_cleanup, owned_inventory, replay_history_patch, swapper};

pub use hebnix_overlay::{overlay, plugins, preview_server, screen, webview};
#[cfg(target_os = "windows")]
pub use hebnix_overlay::obs;

pub use hebnix_lan::{
    discord_presence, multiplayer_assets, multiplayer_lan, presets, recovery_tasks, spoofer,
    statsapi_ini, training_shots,
};
#[cfg(target_os = "windows")]
pub use hebnix_lan::hosts_file;

#[path = "ui/modern.rs"]
pub mod modern_ui;
pub mod ui;
