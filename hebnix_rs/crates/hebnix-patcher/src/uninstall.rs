//! Restore feature records before dropping any Hebnix data. Recovery files stay
//! in the game directory, including when a restore fails part way through.
use std::fs;
use std::path::Path;

pub fn restore_group(
    base: &Path,
    game: &Path,
    group: crate::maintenance::PatchGroup,
    decals: &[(String, Option<String>)],
    patcher: &crate::config::PatcherCfg,
    also_remove_custom: bool,
) -> Result<(), String> {
    use crate::maintenance::PatchGroup;
    if hebnix_sdk::process::is_rocket_league_running() {
        return Err("Close Rocket League before restoring game changes.".into());
    }
    let cooked = game.join("TAGame/CookedPCConsole");
    if !cooked.is_dir() {
        return Err("The configured Rocket League folder could not be found. Correct it in Settings before restoring game changes.".into());
    }
    let backups = cooked.join("Backups");
    if backups.is_dir() {
        super::backup_guard::check_install(&cooked, &backups)?;
    }
    let heatseeker_backup = backups.join("Mutators_Balls_SF.upk.heatseeker-glow.bak");
    if patcher.active_ball.is_some()
        && heatseeker_backup.is_file()
        && (group == PatchGroup::Custom || (group == PatchGroup::GameMods && !also_remove_custom))
    {
        return Err("The Heatseeker glow and custom ball share a package. Select Game Mod Patches and Custom Patches together to restore both.".into());
    }
    if group == PatchGroup::Custom
        && patcher.active_ball.is_some()
        && !super::ball_visual::active(&backups)?.is_empty()
    {
        return Err(
            "Remove the active ball visual swaps before restoring the custom ball patch.".into(),
        );
    }
    match group {
        PatchGroup::Swaps => {
            if !backups.is_dir() {
                return Ok(());
            }
            let (tx, _rx) = crossbeam_channel::unbounded();
            super::swapper::SwapperState::new(base).restore_all_active(&cooked, &backups, &tx)?;
            super::wheel_alignment::restore_for_uninstall(&cooked)?;
            for swap in super::ball_visual::active(&backups)?.into_iter().rev() {
                super::ball_visual::restore(&cooked, &backups, swap.source)?;
            }
            for language in super::item_name::languages(&cooked) {
                if !super::item_name::load(&backups, &language)?
                    .patches
                    .is_empty()
                {
                    super::item_name::rename(&cooked, &backups, &language, "", None)?;
                }
            }
            super::colours::restore_for_uninstall(&cooked, &backups)?;
        }
        PatchGroup::GameMods => {
            if crate::replay_history_patch::installed(game)? {
                crate::replay_history_patch::set_enabled(game, false)?;
            }
            if super::profile_pictures::scoreboard::installed(game)
                .is_ok_and(|options| options.show_mmr || options.unanonymize)
            {
                super::profile_pictures::scoreboard::set_options(game, Default::default())?;
            }
            if super::profile_pictures::name_bridge::recorded(game) {
                super::profile_pictures::name_bridge::set_enabled(game, false)?;
            }
            if super::profile_pictures::status(game).is_ok_and(|(enabled, _)| enabled) {
                super::profile_pictures::set_enabled(game, false)?;
            }
            super::title_patcher::restore_for_uninstall(base, &cooked)?;
            if !backups.is_dir() {
                return Ok(());
            }
            super::goal_explosion::restore(&cooked, &backups)?;
            super::goal_explosion_volume::restore(&cooked, &backups)?;
            super::forfeit_command::restore(&cooked, &backups)?;
            super::celebration::restore(&cooked, &backups)?;
            super::bots_freeplay::restore(&cooked, &backups)?;
            super::freeplay_checkpoint::restore(&cooked)?;
            super::queue_both::restore(&cooked)?;
            super::startup_music::restore(&cooked, &backups)?;
            super::custom_radio::restore(&cooked)?;
            super::goal_block::restore(&cooked)?;
            super::direct_connect::restore(&cooked)?;
            super::load_training_pack::restore(&cooked)?;
            super::stadium_tv::restore(&cooked)?;
            super::training_patch::restore(&cooked)?;
        super::replay_training_patch::restore(&cooked)?;
        super::dolly_cam_patch::restore(&cooked)?;
            super::hebnix_settings::restore(&cooked)?;
            super::garage_menu::restore(&cooked, &backups)?;
            super::menu_access::restore(&cooked, &backups)?;
            super::font_glyphs::restore(&cooked, &backups)?;
            let _ = super::celebration::unbind();
            let _ = super::bots_freeplay::unbind();
            let _ = super::forfeit_command::unbind();
            super::chat_export::restore(&cooked, &backups)?;
            super::chat_test::restore(&cooked, &backups)?;
            super::lan_commands::restore(&cooked, &backups)?;
            super::sync_block::disable(&cooked, &backups)?;
            super::instant_suite::restore(&cooked, &backups)?;
            super::heatseeker::restore(&cooked, &backups)?;
            super::chat_paste::restore(&cooked, &backups)?;
        }
        PatchGroup::Workshop => {
            if super::workshop_host::freeplay_ready(&cooked) {
                super::workshop_host::set_freeplay_patch(&cooked, false)?;
            }
            if super::workshop_host::ready(&cooked) {
                super::workshop_host::restore(&cooked)?;
            }
            if super::workshop_menu::status(&cooked)? {
                super::workshop_menu::restore(&cooked, &backups)?;
            }
        }
        PatchGroup::Custom => {
            let background = base.join("state/background_changer");
            if background.join("arena_changes.json").exists() || background.join("background_swaps.json").exists() {
                super::background_merger::run("reset", &cooked, &background, None, None)?;
            }
            if super::menu_map::active(&cooked)?.is_some() {
                super::menu_map::restore(&cooked)?;
            }
            if !backups.is_dir() {
                return Ok(());
            }
            super::thumbnail_patcher::restore_all(&cooked, &backups)?;
            super::decal_patcher::restore_uninstall_targets(decals, &cooked, &backups, base)?;
            if patcher.active_ball.is_some() {
                restore_ball_regions(&backups, &cooked)?;
                restore_packages_matching(
                    &backups,
                    &cooked,
                    super::patch_core::gameinfo::is_ball_upk,
                )?;
            }
            if patcher.active_boost.is_some() {
                super::boost_patcher::restore_for_uninstall(&cooked, &backups)?;
            }
            if !patcher.active_cars.is_empty() {
                restore_packages(&backups.join("CarPatcher"), &cooked)?;
            }
            if !patcher.active_anthems.is_empty() {
                restore_packages(&backups.join("Anthems"), &cooked)?;
            }
        }
    }
    Ok(())
}

/// The removal for switching to Hebnix Lite. Unlike `restore_group` it never
/// stops: each step is tried on its own and what can't be undone is skipped.
/// Features come out of the game files. Swaps (unless `keep_swaps`) do too, and
/// stop being listed as active even when their files couldn't be restored.
/// Returns a line for every step that was skipped.
pub fn remove_for_lite(
    base: &Path,
    game: &Path,
    keep_swaps: bool,
    decals: &[(String, Option<String>)],
    patcher: &crate::config::PatcherCfg,
) -> Vec<String> {
    let cooked = game.join("TAGame/CookedPCConsole");
    let backups = cooked.join("Backups");
    let mut skipped = Vec::new();
    let mut step = |name: &str, result: Result<(), String>| -> bool {
        let done = result.is_ok();
        if let Err(error) = result {
            skipped.push(format!("{name}: {error}"));
        }
        done
    };
    if backups.is_dir() {
        // backups of files the game has replaced are never copied back over them
        step("Old backups", super::backup_guard::check_install(&cooked, &backups));
    }

    if crate::replay_history_patch::installed(game).unwrap_or(false) {
        step("Replay saving", crate::replay_history_patch::set_enabled(game, false).map(drop));
    }
    if super::profile_pictures::scoreboard::installed(game)
        .is_ok_and(|options| options.show_mmr || options.unanonymize)
    {
        step("Scoreboard options", super::profile_pictures::scoreboard::set_options(game, Default::default()).map(drop));
    }
    if super::profile_pictures::name_bridge::recorded(game) {
        step("Name bridge", super::profile_pictures::name_bridge::set_enabled(game, false).map(drop));
    }
    if super::profile_pictures::status(game).is_ok_and(|(enabled, _)| enabled) {
        step("Profile pictures", super::profile_pictures::set_enabled(game, false).map(drop));
    }
    step("Titles", super::title_patcher::restore_for_uninstall(base, &cooked).map(drop));
    if backups.is_dir() {
        step("Goal explosion", super::goal_explosion::restore(&cooked, &backups).map(drop));
        step("Goal explosion volume", super::goal_explosion_volume::restore(&cooked, &backups).map(drop));
        step("Forfeit command", super::forfeit_command::restore(&cooked, &backups).map(drop));
        step("Celebration", super::celebration::restore(&cooked, &backups).map(drop));
        step("Freeplay bots", super::bots_freeplay::restore(&cooked, &backups).map(drop));
        step("Freeplay checkpoint", super::freeplay_checkpoint::restore(&cooked).map(drop));
        step("Casual and competitive queue", super::queue_both::restore(&cooked).map(drop));
        step("Startup music", super::startup_music::restore(&cooked, &backups).map(drop));
        step("Custom radio", super::custom_radio::restore(&cooked));
        step("Goal block", super::goal_block::restore(&cooked).map(drop));
        step("Direct connect", super::direct_connect::restore(&cooked).map(drop));
        step("Load training pack", super::load_training_pack::restore(&cooked).map(drop));
        step("Stadium TV", super::stadium_tv::restore(&cooked).map(drop));
        step("Training", super::training_patch::restore(&cooked).map(drop));
    step("Replay Training", super::replay_training_patch::restore(&cooked).map(drop));
    step("Dolly Cam", super::dolly_cam_patch::restore(&cooked).map(drop));
        step("Hebnix settings menu", super::hebnix_settings::restore(&cooked).map(drop));
        step("Garage menu", super::garage_menu::restore(&cooked, &backups).map(drop));
        step("Menu access", super::menu_access::restore(&cooked, &backups).map(drop));
        step("Font glyphs", super::font_glyphs::restore(&cooked, &backups).map(drop));
        let _ = super::celebration::unbind();
        let _ = super::bots_freeplay::unbind();
        let _ = super::forfeit_command::unbind();
        step("Chat export", super::chat_export::restore(&cooked, &backups).map(drop));
        step("Chat test", super::chat_test::restore(&cooked, &backups).map(drop));
        step("LAN commands", super::lan_commands::restore(&cooked, &backups).map(drop));
        step("Sync block", super::sync_block::disable(&cooked, &backups).map(drop));
        step("Instant suite", super::instant_suite::restore(&cooked, &backups).map(drop));
        // its backup is the ball package: putting it back would also undo a kept ball
        if !(keep_swaps && patcher.active_ball.is_some()) {
            step("Heatseeker glow", super::heatseeker::restore(&cooked, &backups).map(drop));
        }
        step("Chat paste", super::chat_paste::restore(&cooked, &backups).map(drop));
    }
    if super::workshop_host::freeplay_ready(&cooked) {
        step("Workshop freeplay", super::workshop_host::set_freeplay_patch(&cooked, false).map(drop));
    }
    if super::workshop_host::ready(&cooked) {
        step("Workshop host", super::workshop_host::restore(&cooked).map(drop));
    }
    if super::workshop_menu::status(&cooked).unwrap_or(false) {
        step("Workshop menu", super::workshop_menu::restore(&cooked, &backups).map(drop));
    }
    if keep_swaps {
        return skipped;
    }

    let background = base.join("state/background_changer");
    if background.join("arena_changes.json").exists() || background.join("background_swaps.json").exists() {
        step("Arena backgrounds", super::background_merger::run("reset", &cooked, &background, None, None).map(drop));
    }
    if super::menu_map::active(&cooked).ok().flatten().is_some() {
        step("Menu map", super::menu_map::restore(&cooked).map(drop));
    }
    if !backups.is_dir() {
        return skipped;
    }
    // A swap which can't be undone is forgotten, so it is no longer listed as active.
    let forget = |record: std::path::PathBuf| {
        let _ = fs::remove_file(record);
    };
    let (tx, _rx) = crossbeam_channel::unbounded();
    if !step("Item swaps", super::swapper::SwapperState::new(base).restore_all_active(&cooked, &backups, &tx).map(drop)) {
        forget(backups.join("swapper_swaps.json"));
    }
    step("Wheel alignment", super::wheel_alignment::restore_for_uninstall(&cooked).map(drop));
    match super::ball_visual::active(&backups) {
        Ok(swaps) => {
            for swap in swaps.into_iter().rev() {
                if !step("Ball visual swap", super::ball_visual::restore(&cooked, &backups, swap.source).map(drop)) {
                    forget(backups.join("ball_visual_swaps/state.json"));
                }
            }
        }
        Err(error) => {
            step("Ball visual swaps", Err(error));
            forget(backups.join("ball_visual_swaps/state.json"));
        }
    }
    for language in super::item_name::languages(&cooked) {
        let result = super::item_name::load(&backups, &language).map_err(|e| e.to_string()).and_then(|saved| {
            if saved.patches.is_empty() {
                return Ok(());
            }
            super::item_name::rename(&cooked, &backups, &language, "", None).map(drop)
        });
        if !step("Item names", result) {
            forget(backups.join("ItemName").join(&language).join("patches.json"));
        }
    }
    step("Colours", super::colours::restore_for_uninstall(&cooked, &backups));
    if !step("Thumbnails", super::thumbnail_patcher::restore_all(&cooked, &backups).map(drop)) {
        forget(super::thumbnail_patcher::directory(&backups).join("patches.json"));
    }
    step("Decals", super::decal_patcher::restore_uninstall_targets(decals, &cooked, &backups, base).map(drop));
    if patcher.active_ball.is_some() {
        step("Ball textures", restore_ball_regions(&backups, &cooked));
        step("Ball packages", restore_packages_matching(&backups, &cooked, super::patch_core::gameinfo::is_ball_upk));
    }
    if patcher.active_boost.is_some() {
        step("Boost meter", super::boost_patcher::restore_for_uninstall(&cooked, &backups).map(drop));
    }
    if !patcher.active_cars.is_empty() {
        step("Car swaps", restore_packages(&backups.join("CarPatcher"), &cooked));
    }
    if !patcher.active_anthems.is_empty() {
        step("Anthems", restore_packages(&backups.join("Anthems"), &cooked));
    }
    skipped
}

fn restore_ball_regions(backups: &Path, cooked: &Path) -> Result<(), String> {
    use std::io::{Seek, SeekFrom, Write};
    for entry in fs::read_dir(backups).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !super::patch_core::standard_ball::is_ball_tfc_backup(&name) {
            continue;
        }
        let (file, offset) = name
            .strip_suffix(".bin")
            .and_then(|s| s.rsplit_once('_'))
            .ok_or("Invalid ball texture recovery filename")?;
        let offset = offset.parse::<u64>().map_err(|e| e.to_string())?;
        let bytes = fs::read(entry.path()).map_err(|e| e.to_string())?;
        let mut live = fs::OpenOptions::new()
            .write(true)
            .open(cooked.join(file))
            .map_err(|e| e.to_string())?;
        if offset
            .checked_add(bytes.len() as u64)
            .is_none_or(|end| end > live.metadata().map(|m| m.len()).unwrap_or(0))
        {
            return Err(format!(
                "Ball texture backup is outside {file}; recovery files kept."
            ));
        }
        live.seek(SeekFrom::Start(offset))
            .and_then(|_| live.write_all(&bytes))
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn restore_packages(backups: &Path, cooked: &Path) -> Result<(), String> {
    restore_packages_matching(backups, cooked, |_| true)
}

fn restore_packages_matching(
    backups: &Path,
    cooked: &Path,
    include: impl Fn(&str) -> bool,
) -> Result<(), String> {
    if !backups.exists() {
        return Ok(());
    }
    for entry in fs::read_dir(backups).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        if !entry.file_type().map_err(|e| e.to_string())?.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(live) = name.strip_suffix(".bak") else {
            continue;
        };
        if !include(live) {
            continue;
        }
        if ![".upk", ".tfc", ".bnk"]
            .iter()
            .any(|ext| live.ends_with(ext))
        {
            continue;
        }
        let target = super::game_path::resolve(cooked, live);
        if !target.is_file() {
            return Err(format!(
                "Cannot restore missing game file {live}; verify game files first."
            ));
        }
        if live.ends_with(".bnk") || live.ends_with(".tfc") {
            super::backup_guard::require_fitting(cooked, &entry.path(), &target)?;
        }
        if live.ends_with(".tfc") {
            // these can be larger than the space left on the drive, so no second copy of them
            fs::copy(entry.path(), &target).map(|_| ()).map_err(|e| e.to_string())
        } else {
            super::upk_history::copy_over(&entry.path(), &target)
        }
        .map_err(|e| format!("Could not restore {live}: {e}"))?;
    }
    Ok(())
}

/// Remove only item changes already applied during this recovery. The old
/// backup tree has been quarantined before this function can run.
pub fn restore_repatched_items(base: &Path, cooked: &Path) -> Result<(), String> {
    let backups = cooked.join("Backups");
    super::backup_guard::check_install(cooked, &backups)?;
    let (tx, _rx) = crossbeam_channel::unbounded();
    super::swapper::SwapperState::new(base).restore_all_active(cooked, &backups, &tx)?;
    super::thumbnail_patcher::restore_all(cooked, &backups)?;
    super::wheel_alignment::restore_for_uninstall(cooked)?;
    for swap in super::ball_visual::active(&backups)?.into_iter().rev() {
        super::ball_visual::restore(cooked, &backups, swap.source)?;
    }
    for file in super::item_name::languages(cooked) {
        if !super::item_name::load(&backups, &file)?.patches.is_empty() {
            super::item_name::rename(cooked, &backups, &file, "", None)?;
        }
    }
    super::decal_patcher::restore_for_uninstall(cooked, &backups)?;
    restore_ball_regions(&backups, cooked)?;
    let item_packages = super::upk_history::tracked_items(cooked)?;
    restore_packages_matching(&backups, cooked, |file| {
        item_packages.contains(&file.to_ascii_lowercase())
            || (super::patch_core::gameinfo::is_ball_upk(file)
                && !super::patch_core::gameinfo::owned_elsewhere(cooked, file))
    })?;
    restore_packages(&backups.join("Anthems"), cooked)?;
    restore_packages(&backups.join("CarPatcher"), cooked)
}
