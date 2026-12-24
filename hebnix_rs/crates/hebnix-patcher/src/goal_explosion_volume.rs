//! Goal explosion volume, per Wwise bank (SFX_GoalExplosion_*.bnk). Every Play
//! target of each bank gets `gain` dB added to its Volume. Volume is a bundle
//! entry (pID 0) on the object: when it exists its float changes, when it is
//! missing the entry is inserted and the object and HIRC sizes grow by 5 bytes.
//! `goal_explosion_volume.json` holds the offsets and values for one game
//! build; a build that does not match is refused.
use serde::{Deserialize, Serialize};
use std::path::Path;

const MANIFEST: &str = include_str!("goal_explosion_volume.json");
const DIR: &str = "GoalExplosionVolume";
const STATE: &str = "state.json";
const VOLUME: u8 = 0;
const INSERT_LEN: u32 = 5;

pub const MIN_DB: f32 = -96.0;
pub const MAX_DB: f32 = 6.0;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    banks: Vec<Bank>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Bank {
    bank: String,
    hirc_len_pos: usize,
    hirc_len: u32,
    targets: Vec<Target>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Target {
    c_props: usize,
    obj_size_pos: usize,
    obj_size: u32,
}

#[derive(Serialize, Deserialize)]
struct Saved {
    gain: f32,
}

fn manifest() -> Result<Manifest, String> {
    serde_json::from_str(MANIFEST).map_err(|e| format!("goal_explosion_volume.json: {e}"))
}

fn mismatch(bank: &Bank) -> String {
    format!("{} does not match this Rocket League build. Verify game files.", bank.bank)
}

/// Whether `bytes` is a bank laid out as the game ships it: its header, its
/// object section length and every Play target's size are where the patch
/// writes, and hold the game's values. A bank Hebnix has raised has longer ones.
fn is_original(bytes: &[u8], bank: &Bank) -> bool {
    let word = |at: usize| bytes.get(at..at + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
    bytes.starts_with(b"BKHD")
        && word(bank.hirc_len_pos) == Some(bank.hirc_len)
        && bank.targets.iter().all(|t| word(t.obj_size_pos) == Some(t.obj_size))
}

/// Patch one bank's original bytes. No layout check, so tests can use small buffers.
fn patch_bytes(original: &[u8], bank: &Bank, gain: f32) -> Result<Vec<u8>, String> {
    let bad = || mismatch(bank);
    let mut edits: Vec<(usize, usize, Vec<u8>)> = Vec::new();
    let mut hirc_delta = 0;
    for t in &bank.targets {
        let c = t.c_props;
        let n = *original.get(c).ok_or_else(bad)? as usize;
        let ids = original.get(c + 1..c + 1 + n).ok_or_else(bad)?;
        let values = c + 1 + n;
        if let Some(k) = ids.iter().position(|&id| id == VOLUME) {
            let pos = values + 4 * k;
            let bytes: [u8; 4] = original.get(pos..pos + 4).ok_or_else(bad)?.try_into().map_err(|_| bad())?;
            let raised = f32::from_le_bytes(bytes) + gain;
            edits.push((pos, 4, raised.to_le_bytes().to_vec()));
        } else {
            let body = original.get(values..values + 4 * n).ok_or_else(bad)?;
            let mut buf = Vec::with_capacity(1 + 5 * n + 5);
            buf.push((n + 1) as u8);
            buf.push(VOLUME);
            buf.extend_from_slice(ids);
            buf.extend_from_slice(&gain.to_le_bytes());
            buf.extend_from_slice(body);
            edits.push((c, 1 + 5 * n, buf));
            edits.push((t.obj_size_pos, 4, (t.obj_size + INSERT_LEN).to_le_bytes().to_vec()));
            hirc_delta += INSERT_LEN;
        }
    }
    if hirc_delta > 0 {
        let len = bank.hirc_len + hirc_delta;
        edits.push((bank.hirc_len_pos, 4, len.to_le_bytes().to_vec()));
    }
    edits.sort_by_key(|e| e.0);
    let mut out = Vec::with_capacity(original.len() + 64);
    let mut last = 0;
    for (pos, old_len, buf) in edits {
        if pos < last || pos + old_len > original.len() {
            return Err(format!("{}: patch position out of range", bank.bank));
        }
        out.extend_from_slice(&original[last..pos]);
        out.extend_from_slice(&buf);
        last = pos + old_len;
    }
    out.extend_from_slice(&original[last..]);
    Ok(out)
}

fn patch(original: &[u8], bank: &Bank, gain: f32) -> Result<Vec<u8>, String> {
    if !is_original(original, bank) {
        return Err(mismatch(bank));
    }
    patch_bytes(original, bank, gain)
}

fn ensure_closed() -> Result<(), String> {
    if hebnix_sdk::process::is_rocket_league_running() {
        Err("Close Rocket League before changing the goal explosion volume.".into())
    } else {
        Ok(())
    }
}

fn write_live(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let temp = path.with_extension("bnk.hebnix_tmp");
    std::fs::write(&temp, bytes).map_err(|e| e.to_string())?;
    let copied = std::fs::copy(&temp, path);
    let _ = std::fs::remove_file(&temp);
    copied.map(|_| ()).map_err(|e| format!("Could not write {}: {e}", path.display()))
}

/// Set aside originals of banks which are neither the original nor what Hebnix
/// makes from it, as the game replaced those.
fn retire_replaced(cooked: &Path, backups: &Path) -> Result<(), String> {
    let dir = backups.join(DIR);
    let gain = current(backups);
    for bank in &manifest()?.banks {
        let path = dir.join(&bank.bank);
        let (Ok(original), Ok(live)) = (std::fs::read(&path), std::fs::read(cooked.join(&bank.bank))) else {
            continue;
        };
        if live != original && gain.is_some_and(|gain| !patch_bytes(&original, bank, gain).is_ok_and(|ours| ours == live)) {
            super::backup_guard::retire(backups, &path)?;
        }
    }
    Ok(())
}

/// Set every goal explosion bank's Play targets to `gain` dB, from the backed-up originals.
pub fn apply(cooked: &Path, backups: &Path, gain: f32) -> Result<(), String> {
    if !(MIN_DB..=MAX_DB).contains(&gain) {
        return Err(format!("Goal explosion volume must be between {MIN_DB} and {MAX_DB} dB"));
    }
    ensure_closed()?;
    super::backup_guard::check_install(cooked, backups)?;
    let manifest = manifest()?;
    let dir = backups.join(DIR);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    retire_replaced(cooked, backups)?;
    for bank in &manifest.banks {
        let original = dir.join(&bank.bank);
        if original.exists() {
            continue;
        }
        let live = std::fs::read(cooked.join(&bank.bank)).map_err(|e| e.to_string())?;
        if !is_original(&live, bank) {
            return Err(mismatch(bank));
        }
        std::fs::write(&original, &live).map_err(|e| e.to_string())?;
    }
    for bank in &manifest.banks {
        let original = std::fs::read(dir.join(&bank.bank)).map_err(|e| e.to_string())?;
        let patched = patch(&original, bank, gain)?;
        write_live(&cooked.join(&bank.bank), &patched)?;
    }
    let saved = serde_json::to_vec(&Saved { gain }).map_err(|e| e.to_string())?;
    std::fs::write(dir.join(STATE), saved).map_err(|e| e.to_string())
}

/// Put every goal explosion bank back to its original bytes.
pub fn restore(cooked: &Path, backups: &Path) -> Result<(), String> {
    let dir = backups.join(DIR);
    if !dir.exists() {
        return Ok(());
    }
    ensure_closed()?;
    super::backup_guard::check_install(cooked, backups)?;
    retire_replaced(cooked, backups)?;
    let manifest = manifest()?;
    for bank in &manifest.banks {
        let original = dir.join(&bank.bank);
        if original.exists() {
            let bytes = std::fs::read(&original).map_err(|e| e.to_string())?;
            write_live(&cooked.join(&bank.bank), &bytes)?;
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

/// The gain the patch is set to, if it is on.
pub fn current(backups: &Path) -> Option<f32> {
    let bytes = std::fs::read(backups.join(DIR).join(STATE)).ok()?;
    serde_json::from_slice::<Saved>(&bytes).ok().map(|saved| saved.gain)
}

pub(super) fn recover_after_update(cooked: &Path, archive: &Path, gain: f32) -> Result<(), String> {
    let backups = cooked.join("Backups");
    let dir = backups.join(DIR);
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    for bank in manifest()?.banks {
        let live = std::fs::read(cooked.join(&bank.bank)).map_err(|error| error.to_string())?;
        if is_original(&live, &bank) {
            continue;
        }
        let source = archive.join(DIR).join(&bank.bank);
        let original = std::fs::read(source).map_err(|error| error.to_string())?;
        if patch(&original, &bank, gain)? != live {
            return Err(mismatch(&bank));
        }
        super::upk_history::replace(&dir.join(&bank.bank), &original)?;
    }
    apply(cooked, &backups, gain)
}

/// Page state: the slider and the job writing the banks.
pub struct State {
    gain: f32,
    loaded: bool,
    job: Option<std::sync::mpsc::Receiver<Result<String, String>>>,
    status: String,
}

impl Default for State {
    fn default() -> Self {
        Self { gain: 0.0, loaded: false, job: None, status: String::new() }
    }
}

impl State {
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    fn poll(&mut self, ctx: &eframe::egui::Context, backups: &Path) {
        if !self.loaded {
            self.loaded = true;
            if let Some(gain) = current(backups) {
                self.gain = gain;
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
        let (cooked, backups, gain) = (cooked.to_path_buf(), backups.to_path_buf(), self.gain);
        let (tx, rx) = std::sync::mpsc::channel();
        self.job = Some(rx);
        self.status.clear();
        std::thread::spawn(move || {
            let result = if !restore_original {
                apply(&cooked, &backups, gain).map(|_| {
                    t_args("goal-explosion-volume-applied", &[("db", format!("{gain:.0}").into())])
                })
            } else {
                restore(&cooked, &backups).map(|_| t("goal-explosion-volume-restored"))
            };
            let _ = tx.send(result);
        });
    }

    pub fn web_snapshot(&mut self, ctx: &eframe::egui::Context, backups: &Path) -> serde_json::Value {
        use crate::i18n::{t, t_args};
        self.poll(ctx, backups);
        let active = current(backups);
        let status = if self.status.is_empty() {
            active.map(|value| t_args("goal-explosion-volume-active", &[("db", format!("{value:.0}").into())])).unwrap_or_default()
        } else {
            self.status.clone()
        };
        serde_json::json!({
            "title": t("goal-explosion-volume-title"), "description": t("goal-explosion-volume-description"),
            "value": self.gain, "min": MIN_DB, "max": MAX_DB, "suffix": " dB", "log": false, "mute": t("goal-explosion-volume-mute"),
            "busy": self.busy(), "active": active.is_some(), "status": status,
            "apply": t("goal-explosion-apply"), "restore": t("goal-explosion-restore"),
        })
    }

    pub fn web_run(&mut self, cooked: &Path, value: f32, restore: bool) {
        if value.is_finite() && !self.busy() {
            self.gain = value.clamp(MIN_DB, MAX_DB);
            self.start(cooked, &cooked.join("Backups"), restore);
        }
    }

    pub fn render(&mut self, ui: &mut eframe::egui::Ui, cooked: &Path, backups: &Path) {
        use crate::i18n::{t, t_args};
        use eframe::egui;
        self.poll(ui.ctx(), backups);
        ui.heading(t("goal-explosion-volume-title"));
        ui.label(t("goal-explosion-volume-description"));
        ui.add_space(8.0);
        ui.add_enabled(
            !self.busy(),
            egui::Slider::new(&mut self.gain, MIN_DB..=MAX_DB).suffix(" dB"),
        );
        if self.gain <= MIN_DB {
            ui.label(t("goal-explosion-volume-mute"));
        }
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
        } else if let Some(gain) = current(backups) {
            ui.label(t_args("goal-explosion-volume-active", &[("db", format!("{gain:.0}").into())]));
        }
    }
}
