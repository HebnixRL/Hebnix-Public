//! multiplayer LAN, the spoofer, and the shared non-UI services the screens and the app
//! both reach for (presets, stats API settings, training shots, Discord presence,
//! bundled multiplayer assets, hosts file and legacy proxy recovery).

pub use hebnix_kit::{
    browser, config, edition, file_pick, fonts, gamepad_icons, hooks, i18n, image_cache, layout,
    maintenance, map_name, messages, msg_types, notifications, panel, rl_launch, theme, toast, ui_work, update,
    window_state, winutil,
};
pub use hebnix_patcher as patcher;
pub use hebnix_patcher::{item_cleanup, owned_inventory, replay_history_patch, swapper};

pub mod discord_presence;
#[cfg(target_os = "windows")]
pub mod hosts_file;
#[cfg(target_os = "windows")]
#[path = "multiplayer-lan/mod.rs"]
pub mod multiplayer_lan;
#[cfg(target_os = "linux")]
pub mod multiplayer_lan;
pub mod multiplayer_assets;
pub mod presets;
#[cfg(target_os = "windows")]
pub mod recovery_tasks;
#[cfg(target_os = "linux")]
#[path = "recovery_tasks_linux.rs"]
pub mod recovery_tasks;
#[cfg(target_os = "windows")]
pub mod spoofer;
#[cfg(target_os = "linux")]
#[path = "spoofer/mod_linux.rs"]
pub mod spoofer;
pub mod statsapi_ini;
pub mod training_shots;
