//! what every other Hebnix crate sits on: settings, strings, toasts, the app message type and
//! the egui bits the screens share. nothing in here depends on the patcher or the overlay.

pub mod browser;
pub mod config;
pub mod edition;
pub mod file_pick;
pub mod fonts;
pub mod gamepad_icons;
pub mod hooks;
pub mod i18n;
pub mod image_cache;
pub mod layout;
pub mod maintenance;
pub mod map_name;
pub mod messages;
pub mod msg_types;
pub mod notifications;
pub mod panel;
pub mod recent;
pub mod support_logs;
pub mod rl_launch_setup;
#[cfg(target_os = "windows")]
pub mod rl_launch;
#[cfg(target_os = "linux")]
#[path = "rl_launch_linux.rs"]
pub mod rl_launch;
pub mod theme;
pub mod toast;
pub mod ui_work;
pub mod update;
pub mod web_actions;
#[cfg(target_os = "windows")]
pub mod window_state;
#[cfg(target_os = "linux")]
#[path = "window_state_linux.rs"]
pub mod window_state;
pub mod winutil;
