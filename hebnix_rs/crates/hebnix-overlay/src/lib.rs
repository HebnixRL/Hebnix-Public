//! game overlay, plugin runtime, embedded webview and the preview/thumbnail server.
//!
//! the kit modules keep their old `crate::` paths in here; the crate sits above
//! hebnix-patcher and below hebnix-lan and hebnix-ui.

pub use hebnix_kit::{
    browser, config, edition, file_pick, fonts, gamepad_icons, hooks, i18n, image_cache, layout,
    maintenance, map_name, messages, msg_types, notifications, panel, rl_launch, theme, toast, ui_work, update,
    window_state, winutil,
};
pub use hebnix_patcher as patcher;
pub use hebnix_patcher::{item_cleanup, owned_inventory, replay_history_patch, swapper};

#[cfg(target_os = "windows")]
pub mod obs;
#[cfg(target_os = "windows")]
pub mod overlay;
#[cfg(target_os = "linux")]
#[path = "overlay/mod_linux.rs"]
pub mod overlay;
pub mod plugins;
pub mod preview_server;
pub mod screen;
#[cfg(target_os = "windows")]
pub mod webview;
#[cfg(target_os = "linux")]
#[path = "webview_linux.rs"]
pub mod webview;
