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
    if super::backup_guard::update_required(&cooked)? {
        return Err("Rocket League changed since the backups were made. Run repatch in the Hebnix Console before uninstalling.".into());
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
            super::menu_access::restore(&cooked, &backups)?;
            super::font_glyphs::restore(&cooked, &backups)?;
            let _ = super::celebration::unbind();
            let _ = super::bots_freeplay::unbind();
            let _ = super::forfeit_command::unbind();
            super::chat_export::restore(&cooked, &backups)?;
            super::chat_test::restore(&cooked, &backups)?;
            super::lan_commands::restore(&cooked, &backups)?;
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
            if background.join("background_swaps.json").exists() {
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
        fs::copy(entry.path(), &target).map_err(|e| format!("Could not restore {live}: {e}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Fixture(std::path::PathBuf);
    impl Fixture {
        fn new() -> Self {
            let root = std::env::temp_dir()
                .join(format!("hebnix-uninstall-{:016x}", rand::random::<u64>()));
            fs::create_dir_all(root.join("Backups")).unwrap();
            Self(root)
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    #[test]
    fn restores_packages_and_preserves_recovery_and_unrelated_files() {
        let fixture = Fixture::new();
        let cooked = &fixture.0;
        let backups = cooked.join("Backups");
        fs::write(backups.join("Example.upk.bak"), b"original").unwrap();
        fs::write(cooked.join("Example.upk"), b"patched").unwrap();
        fs::write(cooked.join("unrelated.txt"), b"keep").unwrap();
        fs::write(backups.join("unrelated.txt.bak"), b"do not restore").unwrap();
        restore_packages(&backups, cooked).unwrap();
        assert_eq!(fs::read(cooked.join("Example.upk")).unwrap(), b"original");
        assert_eq!(fs::read(cooked.join("unrelated.txt")).unwrap(), b"keep");
        assert!(backups.join("Example.upk.bak").is_file());
    }
    #[test]
    fn missing_game_file_stops_restoration_without_removing_its_backup() {
        let fixture = Fixture::new();
        let backups = fixture.0.join("Backups");
        fs::write(backups.join("Missing.upk.bak"), b"original").unwrap();
        assert!(restore_packages(&backups, &fixture.0).is_err());
        assert!(backups.join("Missing.upk.bak").is_file());
    }
}

/// Remove only item changes already applied during this recovery. The old
/// backup tree has been quarantined before this function can run.
pub(crate) fn restore_repatched_items(base: &Path, cooked: &Path) -> Result<(), String> {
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
