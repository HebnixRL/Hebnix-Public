//! UPK patching and item swapping implementation.
//!
//! This crate sits between hebnix-kit and the app. The app reaches back into the screens
//! through the hooks in `hebnix_kit::hooks` and `workshop_menu::UI_HOOKS`.

// the kit modules keep their old `crate::` paths in here
pub use hebnix_kit::{
    browser, config, edition, file_pick, fonts, gamepad_icons, hooks, i18n, image_cache, layout,
    maintenance, map_name, messages, msg_types, notifications, panel, rl_launch, theme, toast, ui_work, update,
    window_state, winutil,
};

pub mod item_cleanup;
/// Reading a page must change nothing, but some pages update an old patch when they
/// are drawn. They skip that while this says someone is only looking.
pub mod looking {
    use std::cell::Cell;

    thread_local!(static ONLY: Cell<bool> = const { Cell::new(false) });

    /// Runs `read` with updates held back, on this thread.
    pub fn only<T>(read: impl FnOnce() -> T) -> T {
        let before = ONLY.replace(true);
        let out = read();
        ONLY.set(before);
        out
    }

    pub fn is_only() -> bool {
        ONLY.get()
    }
}
pub mod owned_inventory;
pub mod replay_history_patch;
pub mod arena_scenery;
pub mod background_merger;
pub mod map_swap;
pub mod anthem_patcher;
pub mod backup_guard;
pub mod game_update;
pub mod shared_state;
pub mod slot_ledger;
pub mod delete_backups;
pub mod game_path;
pub mod hashed_packages;
pub mod ball;
mod live_ball;
pub mod ball_visual;
pub mod boost_patcher;
pub mod car_patcher;
pub mod catalog;
pub mod colour_picker;
pub mod colours;
pub mod cosmetic_thumbnail;
pub mod cosmetic_upk;
pub mod decal_patcher;
pub mod decal_variant;
pub mod goal_explosion;
pub mod goal_explosion_volume;
pub mod heatseeker;
pub mod item_name;
pub mod menu_map;
pub mod workshop_menu;
pub mod workshop_menu_ui;
mod packed_movies;
pub mod painted_swap;
pub mod patch_core;
pub mod rl_font;
pub mod script_patch;
pub mod external_patch;
pub mod chat_export;
pub mod chat_test;
pub mod lan_commands;
pub mod sync_block;
pub mod chat_paste;
pub mod actions;
pub mod dispatcher;
pub mod celebration;
pub mod bots_freeplay;
pub mod freeplay_checkpoint;
pub mod queue_both;
pub mod goal_block;
pub mod direct_connect;
pub mod load_training_pack;
pub mod stadium_tv;
pub mod training_patch;
pub mod replay_training_patch;
pub mod dolly_cam_patch;
pub mod patch_queue;
pub mod hebnix_settings;
pub mod garage_menu;
pub mod menu_access;
pub mod startup_music;
pub mod custom_radio;
pub mod font_glyphs;
pub mod forfeit_command;
pub mod chat_test_cleanup;
pub mod workshop_host;
pub mod instant_suite;
pub mod live_cosmetics;
pub mod title_icons;
pub mod speed_patch;
pub mod title_patcher;
pub mod thumbnail_patcher;
pub mod swapper;
pub mod upk_keys;
pub mod upk_package;
pub mod workshop_lan_trial;
pub mod workshop_slots;
pub mod profile_pictures;
pub mod wheel_alignment;
pub mod uninstall;

use crate::config::PatchSource;
use crate::i18n::t;

pub fn patch_source_selector(ui: &mut eframe::egui::Ui, source: &mut PatchSource) -> bool {
    ui.horizontal(|ui| {
        let mut changed = ui
            .selectable_value(
                source,
                PatchSource::Catalog,
                t("patch-source-selector-catalog"),
            )
            .changed();
        ui.label("|");
        changed |= ui
            .selectable_value(
                source,
                PatchSource::Custom,
                t("patch-source-selector-local"),
            )
            .changed();
        changed
    })
    .inner
}
pub mod job_progress;
pub mod upk_history;
