//! UPK patching and item swapping implementation.
//!
//! Keeping these modules together makes the patching boundary explicit while
//! the compatibility re-exports in main.rs preserve the existing call sites.
pub mod background_merger;
pub mod map_swap;
pub mod anthem_patcher;
pub mod backup_guard;
pub mod game_update;
pub mod shared_state;
pub(crate) mod slot_ledger;
pub mod delete_backups;
pub mod game_path;
pub mod ball;
pub mod ball_visual;
pub mod boost_patcher;
pub mod car_patcher;
pub mod catalog;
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
pub mod painted_swap;
pub mod patch_core;
pub mod rl_font;
pub mod script_patch;
pub mod external_patch;
pub mod chat_export;
pub mod chat_test;
pub mod lan_commands;
pub mod chat_paste;
pub mod actions;
pub mod dispatcher;
pub mod celebration;
pub mod bots_freeplay;
pub mod freeplay_checkpoint;
pub mod menu_access;
pub mod font_glyphs;
pub mod forfeit_command;
pub(crate) mod chat_test_cleanup;
pub mod workshop_host;
pub mod instant_suite;
pub(crate) mod live_cosmetics;
mod package_cache;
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

pub(crate) fn patch_source_selector(ui: &mut eframe::egui::Ui, source: &mut PatchSource) -> bool {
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

#[cfg(test)]
mod runtime_config_probe {
    #[test]
    #[ignore = "read-only inspection of an explicitly supplied local game package"]
    fn inspect() {
        let path = std::env::var("HEBNIX_CONFIG_PROBE").unwrap();
        let package = super::upk_package::UpkPackage::load(std::path::Path::new(&path)).unwrap();
        let patterns = std::env::var("HEBNIX_CONFIG_PATTERNS").unwrap();
        for entry in &package.exports {
            let name = package.asset_path(entry.table_index as i32 + 1);
            if !patterns.split('|').any(|pattern| pattern.strip_prefix('=').map_or_else(|| name.contains(pattern), |exact| name == exact)) { continue; }
            println!("{name} [{}] {}", package.class_of(entry), entry.serial_size);
            if patterns.split('|').any(|pattern| pattern.strip_prefix('=').is_some_and(|exact| name == exact)) {
                let bytes = &package.image[entry.serial_offset..entry.serial_offset + entry.serial_size];
                println!("hex={:02x?}", bytes);
                for at in 0..bytes.len().saturating_sub(3) {
                    let reference = i32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
                    if reference.unsigned_abs() > 8 && reference.unsigned_abs() < 100000 {
                        let path = package.asset_path(reference);
                        if !path.is_empty() && !path.starts_with('<') {
                            println!("{at:04x} ref? {reference} {path}");
                        }
                    }
                }
            }
        }
    }
}
