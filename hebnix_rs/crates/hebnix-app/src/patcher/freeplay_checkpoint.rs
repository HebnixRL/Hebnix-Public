//! Freeplay checkpoint: save and load a checkpoint of car and ball, and rewind, in
//! offline freeplay. The functions come from the external patch Hebnix carries,
//! ext-patches/checkpoint.lua, installed through external_patch under its own id so a
//! Dev patches file never replaces it. Each action's key and controller button is written
//! into the patch from the live settings file when it installs, so the game never looks
//! them up while it runs. A changed binding applies the next time the patch is installed,
//! with the game closed.
use super::external_patch;
use super::forfeit_command::{KEYS, PAD_BUTTONS, key_picker, pad_picker};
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
pub(crate) fn key_choices() -> impl Iterator<Item = &'static str> {
    std::iter::once("None").chain(KEYS)
}

/// The page's order: (action, the section it starts).
const SECTIONS: [(&str, Option<&str>); 5] = [
    ("rewind", Some("rewind")), ("save", Some("checkpoint")), ("load", None),
    ("freeze_ball", Some("ball")), ("mirror", None),
];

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

/// The hold times the page offers, in seconds.
pub(crate) const HOLD_RANGE: std::ops::RangeInclusive<f32> = 0.1..=1.5;

/// What the patch reads as HbxLive.bind.freeplay-checkpoint.rewind.hold: seconds Rewind must be
/// held, 0 to rewind on press. Always with decimals, since the game reads a bare "0" as unset.
pub(crate) fn hold_value(cfg: &GameModsCfg) -> String {
    let seconds = if cfg.checkpoint_rewind_press { 0.0 } else { cfg.checkpoint_hold_seconds.clamp(*HOLD_RANGE.start(), *HOLD_RANGE.end()) };
    format!("{seconds:.2}")
}

/// Set how Rewind starts from the page: "mode" ("hold" or "press") or "hold" (seconds).
/// Returns whether it changed.
pub(crate) fn set_rewind_option(cfg: &mut GameModsCfg, key: &str, value: &serde_json::Value) -> bool {
    match (key, value) {
        ("mode", serde_json::Value::String(mode)) if mode == "hold" || mode == "press" => {
            let press = mode == "press";
            if cfg.checkpoint_rewind_press == press { return false; }
            cfg.checkpoint_rewind_press = press;
        }
        ("hold", value) => {
            let Some(seconds) = value.as_f64().map(|s| s as f32).filter(|s| HOLD_RANGE.contains(s)) else { return false };
            if cfg.checkpoint_hold_seconds == seconds { return false; }
            cfg.checkpoint_hold_seconds = seconds;
        }
        _ => return false,
    }
    true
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

/// The patch with the bindings from the live settings file written in front of it.
fn source(cooked: &Path) -> String {
    let settings = cooked.parent().map(|dir| dir.join(super::live_cosmetics::FILE));
    with_bindings(&settings.and_then(|path| std::fs::read_to_string(path).ok()).unwrap_or_default())
}

fn with_bindings(settings: &str) -> String {
    let safe = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.');
    let entries: String = settings.lines()
        .filter_map(|line| line.trim().strip_prefix("HbxLive.bind.freeplay-checkpoint.")?.split_once('='))
        .filter(|(key, value)| safe(key) && safe(value))
        .map(|(key, value)| format!("[\"{key}\"]=\"{value}\","))
        .collect();
    format!("local BAKED = {{{entries}}}\n{SOURCE}")
}

pub fn enable(cooked: &Path) -> Result<(), String> {
    external_patch::install(cooked, ID, &source(cooked)).map(|_| ()).map_err(|error| {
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
    external_patch::reapply(cooked, ID, &source(cooked))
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
        let all = bindings(cfg);
        // page order, with a heading over the first binding of each section
        let rows: Vec<_> = SECTIONS.iter().map(|(action, section)| {
            let (_, key, pad) = all.iter().find(|(a, _, _)| a == action).expect("every action has a binding");
            let mut row = serde_json::json!({
                "id": format!("{ID}.{action}"), "label": t(&format!("game-mod-freeplay-checkpoint-{action}")), "keyboard": key, "pad": pad,
            });
            if let Some(section) = section {
                row["heading"] = serde_json::json!(t(&format!("game-mod-freeplay-checkpoint-section-{section}")));
                row["hint"] = serde_json::json!(t(&format!("game-mod-freeplay-checkpoint-section-{section}-hint")));
            }
            if *action == "rewind" {
                row["rewind"] = serde_json::json!({
                    "mode": if cfg.checkpoint_rewind_press { "press" } else { "hold" },
                    "hold": cfg.checkpoint_hold_seconds.clamp(*HOLD_RANGE.start(), *HOLD_RANGE.end()),
                    "min": HOLD_RANGE.start(), "max": HOLD_RANGE.end(),
                    "modes": [["hold", t("game-mod-freeplay-checkpoint-mode-hold")], ["press", t("game-mod-freeplay-checkpoint-mode-press")]],
                    "labels": { "mode": t("game-mod-freeplay-checkpoint-mode"), "hold": t("game-mod-freeplay-checkpoint-hold") },
                });
            }
            row
        }).collect();
        let mut row = serde_json::json!({
            "id": ID, "enabled": enabled(cooked), "busy": self.busy(), "status": self.status,
            "label": t("game-mod-freeplay-checkpoint"), "description": t("game-mod-freeplay-checkpoint-description"),
        });
        // "keys" without "bindings" would draw the page's single-binding picker, which has nothing to set here
        if live {
            row["keys"] = serde_json::json!(key_choices().collect::<Vec<_>>());
            // the name for no key, so the page offers to clear one
            row["noKey"] = serde_json::json!("None");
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
                    // empty is the patch's default key, shown as that key
                    if key.is_empty() {
                        if let Some((_, default, _)) = DEFAULTS.iter().find(|(a, _, _)| *a == action) { *key = (*default).to_owned(); }
                    }
                    let label = t(&format!("game-mod-freeplay-checkpoint-{action}"));
                    changed |= key_picker(ui, &format!("{ID}.{action}"), &label, key, Some("None"));
                    changed |= pad_picker(ui, &format!("checkpoint_{action}_pad"), pad);
                }
                ui.horizontal(|ui| {
                    ui.label(t("game-mod-freeplay-checkpoint-mode"));
                    changed |= ui.radio_value(&mut cfg.checkpoint_rewind_press, false, t("game-mod-freeplay-checkpoint-mode-hold")).changed();
                    changed |= ui.radio_value(&mut cfg.checkpoint_rewind_press, true, t("game-mod-freeplay-checkpoint-mode-press")).changed();
                });
                ui.add_enabled_ui(!cfg.checkpoint_rewind_press, |ui| {
                    let slider = ui.add(egui::Slider::new(&mut cfg.checkpoint_hold_seconds, HOLD_RANGE).step_by(0.05).suffix(" s")
                        .text(t("game-mod-freeplay-checkpoint-hold")));
                    // save once a drag ends, not every frame of it
                    changed |= slider.drag_stopped() || (slider.changed() && !slider.dragged());
                });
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

#[cfg(test)]
mod baked_tests {
    use super::*;

    #[test]
    fn bindings_go_in_front_of_the_patch() {
        let source = with_bindings("HbxLive.version=1\nHbxLive.bind.freeplay-checkpoint.rewind.key=F3\nHbxLive.bind.freeplay-checkpoint.rewind.hold=0.50\nHbxLive.bind.freeplay-checkpoint.save.key=\"]=os\nHbxLive.bind.other.key=G\n");
        let first = source.lines().next().unwrap();
        assert_eq!(first, r#"local BAKED = {["rewind.key"]="F3",["rewind.hold"]="0.50",}"#);
        assert!(source.ends_with(SOURCE));
    }
}
