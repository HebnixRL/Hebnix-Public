//! Queue casual and competitive together: matchmaking sends every ticked playlist that has a
//! button on the play menu, from all screens. The function comes from the external patch
//! Hebnix carries, ext-patches/queue-both.lua. This is a developer patch, outside Live Cosmetics.
use super::external_patch;
use std::path::Path;

const ID: &str = "queue-casual-competitive";
/// The id the patch had as a Dev patches file, which claims the same function.
const DEV_ID: &str = "queue-both";
const SOURCE: &str = include_str!("../../hebnix-app/ext-patches/queue-both.lua");

/// Put the patch in TAGame.upk, or bring it up to date.
pub fn ensure(cooked: &Path) -> Result<(), String> {
    if external_patch::recorded(cooked, DEV_ID) {
        external_patch::remove(cooked, DEV_ID)?;
    }
    if external_patch::recorded(cooked, ID) {
        external_patch::reapply(cooked, ID, SOURCE)
    } else {
        external_patch::install(cooked, ID, SOURCE).map(|_| ())
    }
}

pub fn restore(cooked: &Path) -> Result<(), String> {
    external_patch::remove(cooked, ID).map(|_| ())
}

#[derive(Default)]
pub struct State {
    status: String,
}

impl State {
    pub fn set_enabled(&mut self, cooked: &Path, want: bool) {
        self.status = if want {
            external_patch::install(cooked, DEV_ID, SOURCE).map(|_| ()).err().unwrap_or_default()
        } else {
            external_patch::remove(cooked, DEV_ID).err().unwrap_or_default()
        };
    }

    fn status(&self, cooked: &Path) -> String {
        self.status.clone()
    }

    pub fn web_snapshot(&mut self, cooked: &Path) -> serde_json::Value {
        use crate::i18n::t;
        serde_json::json!({
            "id": DEV_ID, "enabled": external_patch::recorded(cooked, DEV_ID), "busy": false, "status": self.status(cooked),
            "label": t("game-mod-queue-both"), "description": t("game-mod-queue-both-description"),
        })
    }

    pub fn render(&mut self, ui: &mut eframe::egui::Ui, cooked: &Path) {
        use crate::i18n::t;
        let on = external_patch::recorded(cooked, DEV_ID);
        let mut want = on;
        ui.checkbox(&mut want, t("game-mod-queue-both"));
        ui.label(t("game-mod-queue-both-description"));
        if want != on {
            self.set_enabled(cooked, want);
        }
        let status = self.status(cooked);
        if !status.is_empty() {
            ui.label(status);
        }
    }
}
