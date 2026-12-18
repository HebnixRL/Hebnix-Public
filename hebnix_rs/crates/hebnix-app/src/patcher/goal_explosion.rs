//! Goal explosion size. Rocket League calls Ball_TA.SetExplosionFXActor with
//! the explosion's actor when a goal is scored. The patch adds
//!
//!     ExplosionFX.SetDrawScale(scale);
//!
//! before that function returns, the way Ball_TA.SetBallScale scales the
//! ball. The function is relocated, so Hebnix keeps its original payload in
//! Backups/GoalExplosion and puts it back to restore. The avatar and Workshop
//! patches only touch their own exports and carry this one along; Colours
//! rebuilds TAGame.upk from a pristine copy and calls `reapply`.
use super::script_patch::{Script, replace_script, same_function};
use super::upk_package::UpkPackage;
use super::{backup_guard, game_path};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const FUNCTION: &str = "Ball_TA.SetExplosionFXActor";
const SET_DRAW_SCALE: &str = "Engine.Actor.SetDrawScale";
/// Return, Nothing, EndOfScript: how every function here ends.
const END: [u8; 3] = [0x04, 0x0b, 0x4c];

pub const MIN_SCALE: f32 = 0.1;
pub const MAX_SCALE: f32 = 10.0;

/// The statement `ExplosionFX.SetDrawScale(scale)`, copied from the game's own
/// context calls: Context, no fail flag, the object (a local, 0x2b), skip
/// size of the call, no return property, then the final-function call.
fn statement(parameter: i32, set_draw_scale: i32, scale: f32) -> Script {
    let mut call = Script::new();
    call.raw(&[0x1c]).object(set_draw_scale).raw(&[0x1e]).raw(&scale.to_le_bytes()).raw(&[0x16]);
    let mut out = Script::new();
    out.raw(&[0x5e, 0x19, 0x00, 0x2b]).object(parameter);
    out.raw(&(call.mem_size() as u16).to_le_bytes());
    out.object(0).raw(&[0x00]).append(&call);
    out
}

pub fn apply(upk: &mut UpkPackage, scale: f32) -> Result<(), String> {
    if !(MIN_SCALE..=MAX_SCALE).contains(&scale) {
        return Err(format!("Goal explosion scale must be between {MIN_SCALE} and {MAX_SCALE}"));
    }
    let object = |path: &str| upk.find_object(path).ok_or_else(|| format!("{path} was not found"));
    let parameter = object(&format!("{FUNCTION}.ExplosionFX"))?;
    let set_draw_scale = object(SET_DRAW_SCALE)?;
    let function = object(FUNCTION)?;
    let export = &upk.exports[function as usize - 1];
    let old = upk.image[export.serial_offset..export.serial_offset + export.serial_size].to_vec();
    let mut script = Script::of_function(&old)?;
    if script.bytes().windows(4).any(|w| w == set_draw_scale.to_le_bytes()) {
        return Err(format!("{FUNCTION} already scales the explosion"));
    }
    if !script.bytes().ends_with(&END) {
        return Err(format!("{FUNCTION} changed layout in this Rocket League version"));
    }
    script.split_off(END.len());
    script.append(&statement(parameter, set_draw_scale, scale)).raw(&END);
    replace_script(upk, FUNCTION, &script)
}


const PACKAGE: &str = "TAGame.upk";

#[derive(Serialize, Deserialize)]
struct Saved {
    build: String,
    scale: f32,
    /// SetExplosionFXActor's export payload before the patch.
    original: Vec<u8>,
}

fn saved_path(backups: &Path) -> PathBuf {
    backups.join("GoalExplosion").join("state.json")
}

fn read_saved(backups: &Path) -> Option<Saved> {
    serde_json::from_slice(&std::fs::read(saved_path(backups)).ok()?).ok()
}

/// The scale the patch is set to, if it is on.
pub fn current(backups: &Path) -> Option<f32> {
    read_saved(backups).map(|saved| saved.scale)
}

fn function_index(upk: &UpkPackage) -> Result<usize, String> {
    upk.find_object(FUNCTION)
        .filter(|index| *index > 0)
        .map(|index| index as usize - 1)
        .ok_or_else(|| format!("{FUNCTION} was not found"))
}

fn payload(upk: &UpkPackage, index: usize) -> Vec<u8> {
    let export = &upk.exports[index];
    upk.image[export.serial_offset..export.serial_offset + export.serial_size].to_vec()
}

fn is_patched(upk: &UpkPackage, index: usize) -> Result<bool, String> {
    let set_draw_scale = upk
        .find_object(SET_DRAW_SCALE)
        .ok_or_else(|| format!("{SET_DRAW_SCALE} was not found"))?;
    Ok(Script::of_function(&payload(upk, index))?
        .bytes()
        .windows(4)
        .any(|w| w == set_draw_scale.to_le_bytes()))
}

fn ensure_closed() -> Result<(), String> {
    if hebnix_sdk::process::is_rocket_league_running() {
        Err("Close Rocket League before changing the goal explosion scale.".into())
    } else {
        Ok(())
    }
}

/// Write `upk` over the live package after proving the staged copy loads and
/// has (or lacks) the patch.
fn install(cooked: &Path, live: &Path, upk: &UpkPackage, patched: bool) -> Result<(), String> {
    let temp = cooked.join("TAGame.upk.goal_explosion.tmp");
    upk.save_fast(&temp)?;
    let check = UpkPackage::load(&temp)
        .and_then(|saved| function_index(&saved).and_then(|i| is_patched(&saved, i)));
    if check != Ok(patched) {
        let _ = std::fs::remove_file(&temp);
        return Err(format!("Staged {PACKAGE} failed validation: {check:?}"));
    }
    let copied = std::fs::copy(&temp, live);
    let _ = std::fs::remove_file(&temp);
    copied.map(|_| ()).map_err(|e| format!("Could not write {PACKAGE}: {e}"))
}

/// Turn the patch on, or change its scale.
pub fn enable(cooked: &Path, backups: &Path, scale: f32) -> Result<(), String> {
    ensure_closed()?;
    backup_guard::claim_if_empty(cooked, backups)?;
    let live = game_path::resolve(cooked, PACKAGE);
    let mut upk = UpkPackage::load(&live)?;
    let index = function_index(&upk)?;
    let build = backup_guard::build_id(cooked)?;
    let original = if is_patched(&upk, index)? {
        let saved = read_saved(backups)
            .filter(|saved| same_function(&payload(&upk, index), &saved.original))
            .ok_or("The goal explosion patch has no matching backup. Verify the game files.")?;
        upk.replace_export_payload(index, &saved.original)?;
        saved.original
    } else {
        payload(&upk, index)
    };
    apply(&mut upk, scale)?;
    install(cooked, &live, &upk, true)?;
    let saved = Saved { build, scale, original };
    let path = saved_path(backups);
    std::fs::create_dir_all(path.parent().unwrap_or(backups)).map_err(|e| e.to_string())?;
    std::fs::write(path, serde_json::to_vec(&saved).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())
}

/// Turn the patch off.
pub fn restore(cooked: &Path, backups: &Path) -> Result<(), String> {
    let Some(saved) = read_saved(backups) else {
        return Ok(());
    };
    ensure_closed()?;
    let live = game_path::resolve(cooked, PACKAGE);
    let mut upk = UpkPackage::load(&live)?;
    let index = function_index(&upk)?;
    if is_patched(&upk, index)? {
        if !same_function(&payload(&upk, index), &saved.original) {
            return Err("The saved copy of the goal explosion function doesn't fit this game version. Verify the game files.".into());
        }
        upk.replace_export_payload(index, &saved.original)?;
        install(cooked, &live, &upk, false)?;
    }
    let _ = std::fs::remove_dir_all(backups.join("GoalExplosion"));
    Ok(())
}

/// Put the patch back after another feature rewrote TAGame.upk from a backup.
pub fn reapply(cooked: &Path, backups: &Path) -> Result<(), String> {
    match read_saved(backups) {
        Some(saved) => enable(cooked, backups, saved.scale),
        None => Ok(()),
    }
}

/// `reapply`, but only when a TAGame.upk rewrite really dropped the patch.
pub fn reapply_if_missing(cooked: &Path, backups: &Path) -> Result<(), String> {
    if read_saved(backups).is_none() || hebnix_sdk::process::is_rocket_league_running() { return Ok(()); }
    let upk = UpkPackage::load(&game_path::resolve(cooked, PACKAGE))?;
    if is_patched(&upk, function_index(&upk)?)? { return Ok(()); }
    drop(upk);
    reapply(cooked, backups)
}

pub(super) fn recover_after_update(cooked: &Path, archive: &Path, scale: f32) -> Result<(), String> {
    let backups = cooked.join("Backups");
    let package = UpkPackage::load(&game_path::resolve(cooked, PACKAGE))?;
    if !is_patched(&package, function_index(&package)?)? {
        return enable(cooked, &backups, scale);
    }
    let saved = read_saved(archive).ok_or("Goal explosion restore state is missing")?;
    if !same_function(&payload(&package, function_index(&package)?), &saved.original) {
        return Err("Goal explosion still contains a patch from an older game version. Verify the game files and retry repatch.".into());
    }
    let path = saved_path(&backups);
    std::fs::create_dir_all(path.parent().unwrap()).map_err(|error| error.to_string())?;
    super::upk_history::replace(&path, &serde_json::to_vec(&saved).map_err(|error| error.to_string())?)
}

/// Page state: the slider and the job writing the package.
pub struct State {
    scale: f32,
    loaded: bool,
    job: Option<std::sync::mpsc::Receiver<Result<String, String>>>,
    status: String,
}

impl Default for State {
    fn default() -> Self {
        Self { scale: 3.0, loaded: false, job: None, status: String::new() }
    }
}

impl State {
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    fn poll(&mut self, ctx: &eframe::egui::Context, backups: &Path) {
        if !self.loaded {
            self.loaded = true;
            if let Some(scale) = current(backups) {
                self.scale = scale;
            }
        }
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

    fn start(&mut self, cooked: &Path, backups: &Path, restore_original: bool) {
        use crate::i18n::{t, t_args};
        if self.busy() || (restore_original && current(backups).is_none()) { return; }
        let (cooked, backups, scale) = (cooked.to_path_buf(), backups.to_path_buf(), self.scale);
        let (tx, rx) = std::sync::mpsc::channel();
        self.job = Some(rx);
        self.status.clear();
        std::thread::spawn(move || {
            let result = if !restore_original {
                enable(&cooked, &backups, scale).map(|_| {
                    t_args("goal-explosion-applied", &[("scale", format!("{scale:.2}").into())])
                })
            } else {
                restore(&cooked, &backups).map(|_| t("goal-explosion-restored"))
            };
            let _ = tx.send(result);
        });
    }

    pub(crate) fn web_snapshot(&mut self, ctx: &eframe::egui::Context, backups: &Path) -> serde_json::Value {
        use crate::i18n::{t, t_args};
        self.poll(ctx, backups);
        let active = current(backups);
        let status = if self.status.is_empty() {
            active.map(|value| t_args("goal-explosion-active", &[("scale", format!("{value:.2}").into())])).unwrap_or_default()
        } else {
            self.status.clone()
        };
        serde_json::json!({
            "title": t("nav-goal-explosion-scale"), "description": t("goal-explosion-description"),
            "value": self.scale, "min": MIN_SCALE, "max": MAX_SCALE, "suffix": "x", "log": true, "mute": "",
            "busy": self.busy(), "active": active.is_some(), "status": status,
            "apply": t("goal-explosion-apply"), "restore": t("goal-explosion-restore"),
        })
    }

    pub(crate) fn web_run(&mut self, cooked: &Path, value: f32, restore: bool) {
        if value.is_finite() && !self.busy() {
            self.scale = value.clamp(MIN_SCALE, MAX_SCALE);
            self.start(cooked, &cooked.join("Backups"), restore);
        }
    }

    pub fn render(&mut self, ui: &mut eframe::egui::Ui, cooked: &Path, backups: &Path) {
        use crate::i18n::{t, t_args};
        use eframe::egui;
        self.poll(ui.ctx(), backups);
        ui.heading(t("nav-goal-explosion-scale"));
        ui.label(t("goal-explosion-description"));
        ui.add_space(8.0);
        ui.add_enabled(
            !self.busy(),
            egui::Slider::new(&mut self.scale, MIN_SCALE..=MAX_SCALE).logarithmic(true).text("x"),
        );
        ui.horizontal(|ui| {
            let apply_clicked = ui
                .add_enabled(!self.busy(), egui::Button::new(t("goal-explosion-apply")))
                .clicked();
            let restore_clicked = ui
                .add_enabled(
                    !self.busy() && current(backups).is_some(),
                    egui::Button::new(t("goal-explosion-restore")),
                )
                .clicked();
            if apply_clicked || restore_clicked {
                self.start(cooked, backups, restore_clicked);
            }
        });
        if self.busy() {
            ui.spinner();
        } else if !self.status.is_empty() {
            ui.label(&self.status);
        } else if let Some(scale) = current(backups) {
            ui.label(t_args("goal-explosion-active", &[("scale", format!("{scale:.2}").into())]));
        }
    }
}
