//! Freeplay checkpoint: save and load a checkpoint of car and ball, and rewind, in
//! offline freeplay. The functions come from the external patch Hebnix carries,
//! ext-patches/checkpoint.lua, installed through external_patch under its own id so a
//! Dev patches file never replaces it. The game reads each action's key and controller
//! button from the live settings (HbxLive.bind.freeplay-checkpoint.<action>.<key|pad>),
//! so they change while it runs; without live features the patch uses DEFAULTS.
use super::external_patch;
use super::forfeit_command::{KEYS, PAD_BUTTONS, pad_picker};
use crate::config::GameModsCfg;
use std::path::Path;

const ID: &str = "freeplay-checkpoint";
const SOURCE: &str = include_str!("../../ext-patches/checkpoint.lua");
pub(crate) const ACTIONS: [&str; 5] = ["save", "load", "rewind", "freeze_ball", "mirror"];
/// Must match the BINDINGS defaults in checkpoint.lua: (action, key, controller button).
/// "None" is no key; only rewind starts bound.
const DEFAULTS: [(&str, &str, &str); 5] = [
    ("save", "None", ""), ("load", "None", ""), ("rewind", "F3", "RightThumbStick"),
    ("freeze_ball", "None", ""), ("mirror", "None", ""),
];

/// The key picker's choices: no key, then the bindable keys.
fn key_choices() -> impl Iterator<Item = &'static str> {
    std::iter::once("None").chain(KEYS)
}

fn slots(cfg: &mut GameModsCfg) -> [(&'static str, &mut String, &mut String); 5] {
    [
        ("save", &mut cfg.checkpoint_save_key, &mut cfg.checkpoint_save_pad),
        ("load", &mut cfg.checkpoint_load_key, &mut cfg.checkpoint_load_pad),
        ("rewind", &mut cfg.checkpoint_rewind_key, &mut cfg.checkpoint_rewind_pad),
        ("freeze_ball", &mut cfg.checkpoint_freeze_ball_key, &mut cfg.checkpoint_freeze_ball_pad),
        ("mirror", &mut cfg.checkpoint_mirror_key, &mut cfg.checkpoint_mirror_pad),
    ]
}

/// (action, key, controller button without the XboxTypeS_ prefix, empty for none).
pub(crate) fn bindings(cfg: &GameModsCfg) -> [(&'static str, &str, &str); 5] {
    // an empty key would fail the live settings check and stop every live setting from saving
    fn pick(value: &str, action: usize) -> &str { if value.is_empty() { DEFAULTS[action].1 } else { value } }
    [
        ("save", pick(&cfg.checkpoint_save_key, 0), cfg.checkpoint_save_pad.as_str()),
        ("load", pick(&cfg.checkpoint_load_key, 1), cfg.checkpoint_load_pad.as_str()),
        ("rewind", pick(&cfg.checkpoint_rewind_key, 2), cfg.checkpoint_rewind_pad.as_str()),
        ("freeze_ball", pick(&cfg.checkpoint_freeze_ball_key, 3), cfg.checkpoint_freeze_ball_pad.as_str()),
        ("mirror", pick(&cfg.checkpoint_mirror_key, 4), cfg.checkpoint_mirror_pad.as_str()),
    ]
}

/// Set `action`'s key ("key") or controller button ("pad", "" for none) from the web page.
/// Returns whether it changed.
pub(crate) fn set_binding(cfg: &mut GameModsCfg, action: &str, kind: &str, value: &str) -> bool {
    let valid = match kind {
        "key" => key_choices().any(|key| key == value),
        "pad" => value.is_empty() || PAD_BUTTONS.iter().any(|(name, _)| *name == value),
        _ => false,
    };
    let Some((_, key, pad)) = slots(cfg).into_iter().find(|(a, _, _)| *a == action) else { return false };
    let slot = if kind == "key" { key } else { pad };
    if !valid || *slot == value { return false; }
    *slot = value.to_owned();
    true
}

pub fn enabled(cooked: &Path) -> bool {
    external_patch::recorded(cooked, ID)
}

pub fn enable(cooked: &Path) -> Result<(), String> {
    external_patch::install(cooked, ID, SOURCE).map(|_| ()).map_err(|error| {
        match error.split_once("already hooked by external:") {
            Some((_, other)) => format!("The Dev patch '{other}' already changes these functions. Remove it in the Dev patches window first."),
            None => error,
        }
    })
}

pub fn restore(cooked: &Path) -> Result<(), String> {
    external_patch::remove(cooked, ID).map(|_| ())
}

/// Put the patch back after a verify or another feature rewrote TAGame.upk, and move it
/// to the patch this build carries.
pub(crate) fn reapply(cooked: &Path) -> Result<(), String> {
    external_patch::reapply(cooked, ID, SOURCE)
}

/// Page state: the job writing the package.
#[derive(Default)]
pub struct State {
    job: Option<std::sync::mpsc::Receiver<Result<String, String>>>,
    status: String,
}

impl State {
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    fn poll(&mut self, ctx: &eframe::egui::Context) {
        if let Some(job) = &self.job {
            match job.try_recv() {
                Ok(result) => {
                    self.status = result.unwrap_or_else(|e| e);
                    self.job = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.job = None,
                Err(std::sync::mpsc::TryRecvError::Empty) => ctx.request_repaint(),
            }
        }
    }

    pub(crate) fn set_enabled(&mut self, cooked: &Path, want: bool) {
        use crate::i18n::t;
        if self.busy() { return; }
        let cooked = cooked.to_path_buf();
        let (tx, rx) = std::sync::mpsc::channel();
        self.job = Some(rx);
        self.status.clear();
        std::thread::spawn(move || {
            let result = if want {
                enable(&cooked).map(|_| t("game-mod-freeplay-checkpoint-on"))
            } else {
                restore(&cooked).map(|_| t("game-mod-freeplay-checkpoint-off"))
            };
            let _ = tx.send(result);
        });
    }

    /// `live`: Live Cosmetics is on, so the game reads the bindings from its settings file.
    pub(crate) fn web_snapshot(&mut self, ctx: &eframe::egui::Context, cooked: &Path, cfg: &GameModsCfg, live: bool) -> serde_json::Value {
        use crate::i18n::t;
        self.poll(ctx);
        let rows: Vec<_> = bindings(cfg).into_iter().map(|(action, key, pad)| serde_json::json!({
            "id": format!("{ID}.{action}"), "label": t(&format!("game-mod-freeplay-checkpoint-{action}")), "keyboard": key, "pad": pad,
        })).collect();
        let mut row = serde_json::json!({
            "id": ID, "enabled": enabled(cooked), "busy": self.busy(), "status": self.status,
            "label": t("game-mod-freeplay-checkpoint"), "description": t("game-mod-freeplay-checkpoint-description"),
        });
        // "keys" without "bindings" would draw the page's single-binding picker, which has nothing to set here
        if live {
            row["keys"] = serde_json::json!(key_choices().collect::<Vec<_>>());
            row["bindings"] = serde_json::json!(rows);
        } else {
            row["output"] = serde_json::json!(t("game-mod-freeplay-checkpoint-needs-live"));
        }
        row
    }

    /// Draw the toggle and the key pickers. Returns true when a binding changed.
    pub fn render(&mut self, ui: &mut eframe::egui::Ui, cooked: &Path, cfg: &mut GameModsCfg, live: bool) -> bool {
        use crate::i18n::t;
        use eframe::egui;
        self.poll(ui.ctx());
        let on = enabled(cooked);
        let mut want = on;
        let mut changed = false;
        ui.add_enabled_ui(!self.busy(), |ui| {
            ui.checkbox(&mut want, t("game-mod-freeplay-checkpoint")).on_hover_text(t("game-mod-freeplay-checkpoint-description"));
            ui.separator();
            ui.label(t("game-mod-freeplay-checkpoint-description"));
            if !live {
                ui.weak(t("game-mod-freeplay-checkpoint-needs-live"));
            }
            ui.add_enabled_ui(live, |ui| {
                for (action, key, pad) in slots(cfg) {
                    ui.horizontal(|ui| {
                        ui.label(t(&format!("game-mod-freeplay-checkpoint-{action}")));
                        egui::ComboBox::from_id_salt(format!("checkpoint_{action}_key")).selected_text(key.as_str()).show_ui(ui, |ui| {
                            for option in key_choices() {
                                changed |= ui.selectable_value(key, option.to_string(), option).changed();
                            }
                        });
                    });
                    changed |= pad_picker(ui, &format!("checkpoint_{action}_pad"), pad);
                }
            });
        });
        if want != on {
            self.set_enabled(cooked, want);
        }
        if self.busy() {
            ui.spinner();
        } else if !self.status.is_empty() {
            ui.label(&self.status);
        }
        changed
    }
}
