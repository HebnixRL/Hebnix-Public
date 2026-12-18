//! Hebnix and Hebnix Lite are one program. Lite never patches the game, so going
//! from Hebnix to Lite takes every feature back out of Rocket League first, and
//! asks what to do with swaps (ball, decal, boost, item swaps and the like).

use super::HebnixApp;
use crate::edition::Edition;
use crate::maintenance::PatchGroup;
use crate::messages::AppMsg;
use eframe::egui;
use serde_json::{Value, json};

#[derive(Clone)]
pub(super) enum EditionStage {
    /// Swaps or patches are applied: keep them or take them out too?
    Ask,
    /// Features are being removed from the game.
    Working,
    /// Something could not be removed. The edition stays as it was.
    Failed(String),
}

pub(super) struct EditionSwitch {
    stage: EditionStage,
}

fn button(key: &str, label: &str) -> Value {
    json!({ "key": key, "label": label, "close": false })
}

impl HebnixApp {
    /// What Settings > System asks for. Lite -> Hebnix needs nothing removed;
    /// Hebnix -> Lite goes through the prompt and the removal below.
    pub(super) fn request_edition(&mut self, target: Edition, ctx: &egui::Context) {
        if target == crate::edition::current() || self.edition_switch.is_some() {
            return;
        }
        if target == Edition::Full {
            self.apply_edition(Edition::Full, ctx);
            return;
        }
        let game = std::path::Path::new(&self.config.settings.rl_path);
        let has_game = game.join("TAGame/CookedPCConsole").is_dir();
        if !has_game {
            // nothing of ours can be in a game folder that is not there
            self.apply_edition(Edition::Lite, ctx);
            return;
        }
        if hebnix_sdk::process::is_rocket_league_running() {
            self.edition_switch = Some(EditionSwitch {
                stage: EditionStage::Failed("Close Rocket League first. Hebnix Lite takes its features out of the game files, which can't change while it is running.".into()),
            });
            return;
        }
        if self.any_patch_busy() {
            self.edition_switch = Some(EditionSwitch {
                stage: EditionStage::Failed("A patch is still running. Wait for it to finish, then switch.".into()),
            });
            return;
        }
        if self.has_swaps_applied() {
            self.edition_switch = Some(EditionSwitch { stage: EditionStage::Ask });
        } else {
            self.begin_edition_removal(false, ctx);
        }
    }

    /// Any swap or custom patch that Lite would leave behind: item, ball, decal, boost,
    /// car and anthem swaps, ball visuals, thumbnails, arena and menu maps.
    fn has_swaps_applied(&mut self) -> bool {
        let cooked = self.swapper_cooked_path();
        let backups = cooked.join("Backups");
        self.patcher_ball.active_ball.is_some()
            || self.patcher_boost.active_boost.is_some()
            || !self.patcher_decal.active_decals.is_empty()
            || !self.patcher_car.active_cars.is_empty()
            || !self.patcher_anthem.active_anthems.is_empty()
            || (backups.is_dir()
                && (self.swapper.active_count(&backups) > 0
                    || crate::patcher::ball_visual::active(&backups).is_ok_and(|swaps| !swaps.is_empty())))
            || crate::patcher::menu_map::active(&cooked).ok().flatten().is_some()
            || self.base_dir.join("state/background_changer/arena_changes.json").exists()
            || self.base_dir.join("state/background_changer/background_swaps.json").exists()
    }

    /// Takes the features (Live Cosmetics, replays, freeplay, the Workshop menu and
    /// the rest) out of the game, and the swaps too unless `keep_swaps`.
    pub(super) fn begin_edition_removal(&mut self, keep_swaps: bool, ctx: &egui::Context) {
        let mut groups = vec![PatchGroup::GameMods, PatchGroup::Workshop];
        if !keep_swaps {
            groups.extend([PatchGroup::Swaps, PatchGroup::Custom]);
        }
        // nothing here blocks the switch: what can't be undone is skipped
        let decals = if keep_swaps {
            Vec::new()
        } else {
            self.patcher_decal.uninstall_targets().unwrap_or_default()
        };
        self.config.settings.live_cosmetics_enabled = false;
        self.save_config();
        self.spoofer_mgr.shutdown();
        self.edition_switch = Some(EditionSwitch { stage: EditionStage::Working });
        // the shared "busy" screen, so no page runs patch work while the files change
        self.maintenance_running = true;
        let base = self.base_dir.clone();
        let game = std::path::PathBuf::from(&self.config.settings.rl_path);
        let patcher = self.config.patcher.clone();
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            crate::patcher::live_cosmetics::uninstall_async();
            while crate::patcher::live_cosmetics::busy() {
                std::thread::sleep(std::time::Duration::from_millis(250));
            }
            let live = crate::patcher::live_cosmetics::status_snapshot(true);
            if live["label"] == "Error" {
                crate::toast::console(format!(
                    "[Lite] Skipped Live Cosmetics: {}",
                    live["detail"].as_str().unwrap_or("could not be removed")
                ));
            }
            // a game started meanwhile is the one thing that stops it: its files can't change
            let result = if hebnix_sdk::process::is_rocket_league_running() {
                Err("Close Rocket League, then switch again.".to_owned())
            } else {
                for line in crate::patcher::uninstall::remove_for_lite(&base, &game, keep_swaps, &decals, &patcher) {
                    crate::toast::console(format!("[Lite] Skipped {line}"));
                }
                Ok(())
            };
            let restored = if result.is_ok() { groups } else { Vec::new() };
            let _ = tx.send(AppMsg::EditionSwitched { result, restored });
            ctx.request_repaint();
        });
    }

    pub(super) fn finish_edition_switch(
        &mut self,
        result: Result<(), String>,
        restored: Vec<PatchGroup>,
        ctx: &egui::Context,
    ) {
        self.maintenance_running = false;
        if restored.contains(&PatchGroup::GameMods) {
            self.config.game_mods.instant_suite_mode = "nothing".into();
        }
        if restored.contains(&PatchGroup::Custom) {
            self.config.patcher.active_ball = None;
            self.config.patcher.active_boost = None;
            self.config.patcher.active_decals.clear();
            self.config.patcher.active_cars.clear();
            self.config.patcher.active_anthems.clear();
            self.patcher_ball.active_ball = None;
            self.patcher_boost.active_boost = None;
            self.patcher_decal.active_decals.clear();
            self.patcher_car.active_cars.clear();
            self.patcher_anthem.active_anthems.clear();
        }
        self.save_config();
        match result {
            Ok(()) => self.apply_edition(Edition::Lite, ctx),
            Err(error) => {
                self.edition_switch = Some(EditionSwitch { stage: EditionStage::Failed(error) });
            }
        }
    }

    /// Makes `target` the running edition: the tabs, Settings pages and console follow it.
    pub(super) fn apply_edition(&mut self, target: Edition, ctx: &egui::Context) {
        self.edition_switch = None;
        let was_lite = crate::edition::is_lite();
        crate::edition::set(target);
        self.config.settings.edition = target;
        self.config.settings.edition_chosen = true;
        if target.is_lite() {
            self.config.settings.live_cosmetics_enabled = false;
            self.live_setup_pending = false;
            self.panel.active = false;
            if self.hebnix_settings_tab == super::HebnixSettingsTab::Active {
                self.hebnix_settings_tab = super::HebnixSettingsTab::System;
            }
            // a page Lite does not have: stay in Settings, where the switch was made
            if !super::Tab::visible().contains(&self.tab) {
                self.tab = super::Tab::Settings;
            }
        } else {
            // Hebnix starts its session work again, as on a normal launch
            self.live_setup_pending = true;
            if was_lite {
                // the setup a Lite launch skips
                self.reload_catalogs(ctx);
                match self.spoofer_mgr.start_lifecycle_monitor() {
                    Ok(()) => self.evaluate_proxies(),
                    Err(error) => {
                        self.disable_certificate_features();
                        self.console.write(format!("[Spoofer] {error}"));
                    }
                }
            }
        }
        self.save_config();
        // the sidebar's web view is rebuilt before the next frame, never inside a UI pass
        #[cfg(windows)]
        {
            self.pending_tab_rebuild = true;
        }
        let (tab, _) = self.modern_tab_selection();
        self.select_modern_tab(tab, None);
        self.console.write(format!(
            "[Core] Now running {}.",
            if target.is_lite() { "Hebnix Lite" } else { "Hebnix" }
        ));
        ctx.request_repaint();
    }

    #[cfg(windows)]
    pub(super) fn apply_pending_tab_rebuild(&mut self, ctx: &egui::Context) {
        if !std::mem::take(&mut self.pending_tab_rebuild) {
            return;
        }
        let labels = Self::modern_tab_labels();
        if let Some(navigation) = &mut self.modern_navigation
            && let Err(error) = navigation.set_tabs(&labels)
        {
            self.console.write(format!("[UI] Could not rebuild the navigation: {error}"));
        }
        ctx.request_repaint();
    }

    /// The prompt while a switch is asking, working or has failed.
    pub(super) fn edition_dialog(&self) -> Option<Value> {
        let switch = self.edition_switch.as_ref()?;
        Some(match &switch.stage {
            EditionStage::Ask => json!({
                "id": "edition",
                "title": "Switch to Hebnix Lite?",
                "lines": [
                    "Hebnix Lite only runs plugins. Every feature is removed from Rocket League: Live Cosmetics, replays, freeplay, the Workshop menu and the in-game mods.",
                    "You have active swaps or patches applied, would you like to keep these? Ball, decal, boost and item swaps stay in the game if you keep them, and Lite can't remove them later.",
                ],
                "buttons": [
                    button("primary", "Keep swaps"),
                    button("remove", "Remove swaps"),
                    button("dismiss", "Cancel"),
                ],
            }),
            EditionStage::Working => json!({
                "id": "edition-working",
                "title": "Switching to Hebnix Lite",
                "lines": ["Removing features from Rocket League…"],
                "buttons": [],
            }),
            EditionStage::Failed(error) => json!({
                "id": "edition-failed",
                "title": "Could not switch to Hebnix Lite",
                "lines": ["Hebnix is still running as the full suite."],
                "error": error,
                "buttons": [button("dismiss", "OK")],
            }),
        })
    }

    pub(super) fn handle_edition_dialog(&mut self, id: &str, key: &str, ctx: &egui::Context) {
        match (id, key) {
            ("edition", "primary") => self.begin_edition_removal(true, ctx),
            ("edition", "remove") => self.begin_edition_removal(false, ctx),
            ("edition", "dismiss") | ("edition-failed", "dismiss") => self.edition_switch = None,
            _ => {}
        }
    }
}
