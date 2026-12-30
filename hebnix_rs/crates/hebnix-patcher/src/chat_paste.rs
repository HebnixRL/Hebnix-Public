//! Chat paste. Rocket League's match chat box (GFX_Hud_SF, tagame.controls.
//! ChatTextInput) ignores Ctrl+V. The patched HUD movie (see
//! assets/chat-paste/README.md) inserts the clipboard at the caret through the
//! game's own Shell.PasteFromClipboard, line breaks turned into spaces.
//! The boost meter textures live in the same package, so only the movie is
//! swapped; the vanilla movie is kept in Backups/ChatPaste and swapped back to
//! restore. The boost patcher rebuilds the package from its backup and calls
//! `reapply`.
use super::upk_package::UpkPackage;
use super::workshop_menu_ui::{Movie, same};
use std::path::{Path, PathBuf};
use super::title_patcher::{self, TitleOverride};

const PACKAGE: &str = "GFX_Hud_SF.upk";

const MOVIE: Movie = Movie {
    package: PACKAGE,
    export: "GFX_Hud.HUD",
    patched: &super::packed_movies::CHAT_PASTE,
    marker: "hbxPaste",
};

fn has_title_code(movie: &[u8]) -> bool {
    title_patcher::movie::has_title_patch(movie).unwrap_or(false)
}

fn saved_path(backups: &Path) -> PathBuf {
    backups.join("ChatPaste").join("vanilla.swf")
}

/// Switched on, even while another feature has put a package without the patch back.
pub fn enabled(backups: &Path) -> bool {
    if super::live_cosmetics::managed() { return super::live_cosmetics::mod_enabled("chat-paste"); }
    saved_path(backups).is_file()
}

fn ensure_closed() -> Result<(), String> {
    if hebnix_sdk::process::is_rocket_league_running() {
        Err("Close Rocket League before changing chat paste.".into())
    } else {
        Ok(())
    }
}

/// Swap `swf` into the live package after proving the staged copy loads and holds it.
fn install(cooked: &Path, before: &[u8], upk: &mut UpkPackage, swf: &[u8]) -> Result<(), String> {
    let live = super::game_path::resolve(cooked, PACKAGE);
    let temp = cooked.join(format!("{PACKAGE}.paste.tmp"));
    let result = MOVIE.with_movie(upk, swf, &temp).and_then(|()| {
        if !same(&MOVIE.movie(&UpkPackage::load(&temp)?)?, swf) {
            return Err(format!("Staged {PACKAGE} failed validation"));
        }
        super::upk_history::install_linked_from(cooked, &live, before, &std::fs::read(&temp).map_err(|e| e.to_string())?, "Chat Paste")
    });
    let _ = std::fs::remove_file(&temp);
    result
}

fn patch_with_rules(cooked: &Path, backups: &Path, rules: &[TitleOverride]) -> Result<(), String> {
    let _guard = title_patcher::UI_PATCH_LOCK.lock().map_err(|_| "UI patch lock unavailable")?;
    super::backup_guard::check_install(cooked, backups)?;
    let live = super::game_path::resolve(cooked, PACKAGE);
    let before = std::fs::read(&live).map_err(|e| e.to_string())?;
    let mut upk = UpkPackage::from_bytes(before.clone())?;
    let current = MOVIE.movie(&upk)?;
    let saved = saved_path(backups);
    let had_backup = saved.is_file();
    let kept = std::fs::read(&saved).ok().filter(|swf| MOVIE.original(swf));
    if MOVIE.ours(&current) && !MOVIE.earlier_build(&current, kept.as_deref()) {
        if !saved.is_file() {
            let original = MOVIE.recover_original(cooked, backups, &upk)
                .ok_or("Chat Paste is already installed, but its restore baseline is missing.")?;
            std::fs::create_dir_all(saved.parent().unwrap()).map_err(|e| e.to_string())?;
            super::upk_history::replace(&saved, &original)?;
        }
        return Ok(());
    }
    if MOVIE.ours(&current) {
        // an earlier build of ours: the vanilla movie is already saved
        if kept.is_none() {
            return Err("No clean copy of the HUD movie to update from. Verify the game files.".into());
        }
    } else if !MOVIE.original(&current) {
        let index = usize::try_from(upk.find_object(MOVIE.export).ok_or("HUD movie is missing")? - 1)
            .map_err(|_| "Invalid HUD movie export")?;
        let existing = saved.is_file();
        let original = MOVIE.recover_original(cooked, backups, &upk)
            .ok_or("No compatible HUD baseline is available for Chat Paste.")?;
        std::fs::create_dir_all(saved.parent().unwrap_or(backups)).map_err(|e| e.to_string())?;
        super::upk_history::replace(&saved, &original)?;
        let patched = MOVIE.patched.bytes();
        let edit = |raw: &[u8]| {
            title_patcher::movie::apply_template(raw, &original, &patched)
                .map(|movie| movie.map(|movie| (movie, 1)))
        };
        let result = (|| {
            if title_patcher::rebase_hud_movie(
                cooked, &live, &before, UpkPackage::from_bytes(before.clone())?, index, rules, &edit,
            )? {
                return Ok(());
            }
            if let Some((movie, _)) = edit(&current)? {
                install(cooked, &before, &mut upk, &movie)?;
            }
            Ok(())
        })();
        if result.is_err() && !existing {
            let _ = std::fs::remove_file(&saved);
        }
        return result;
    } else {
        std::fs::create_dir_all(saved.parent().unwrap_or(backups)).map_err(|e| e.to_string())?;
        std::fs::write(&saved, &current).map_err(|e| e.to_string())?;
    }
    if let Err(error) = install(cooked, &before, &mut upk, &MOVIE.patched.bytes()) {
        if !had_backup && MOVIE.original(&current) {
            let _ = std::fs::remove_file(&saved);
        }
        return Err(error);
    }
    Ok(())
}

/// Turn chat paste on.
fn enable(cooked: &Path, backups: &Path, rules: &[TitleOverride]) -> Result<(), String> {
    ensure_closed()?;
    patch_with_rules(cooked, backups, rules)
}

/// Turn chat paste off.
pub fn restore(cooked: &Path, backups: &Path) -> Result<(), String> {
    restore_with_rules(cooked, backups, &[])
}

fn restore_with_rules(cooked: &Path, backups: &Path, rules: &[TitleOverride]) -> Result<(), String> {
    if !enabled(backups) {
        return Ok(());
    }
    ensure_closed()?;
    super::backup_guard::check_install(cooked, backups)?;
    unpatch_with_rules(cooked, backups, rules)
}

fn unpatch_with_rules(cooked: &Path, backups: &Path, rules: &[TitleOverride]) -> Result<(), String> {
    let _guard = title_patcher::UI_PATCH_LOCK.lock().map_err(|_| "UI patch lock unavailable")?;
    let live = super::game_path::resolve(cooked, PACKAGE);
    let before = std::fs::read(&live).map_err(|e| e.to_string())?;
    let mut upk = UpkPackage::from_bytes(before.clone())?;
    let current = MOVIE.movie(&upk)?;
    if MOVIE.ours(&current) {
        let vanilla = std::fs::read(saved_path(backups)).map_err(|e| e.to_string())?;
        if !MOVIE.original(&vanilla) {
            return Err("The saved Chat Paste baseline failed verification.".into());
        }
        let patched = MOVIE.patched.bytes();
        if same(&current, &patched) || (MOVIE.earlier_build(&current, Some(&vanilla)) && !has_title_code(&current)) {
            install(cooked, &before, &mut upk, &vanilla)?;
        } else {
            let index = usize::try_from(upk.find_object(MOVIE.export).ok_or("HUD movie is missing")? - 1)
                .map_err(|_| "Invalid HUD movie export")?;
            let edit = |raw: &[u8]| {
                title_patcher::movie::apply_template(raw, &patched, &vanilla)
                    .map(|movie| movie.map(|movie| (movie, 1)))
            };
            if !title_patcher::rebase_hud_movie(
                cooked, &live, &before, UpkPackage::from_bytes(before.clone())?, index, rules, &edit,
            )? && let Some((movie, _)) = edit(&current)? {
                install(cooked, &before, &mut upk, &movie)?;
            }
        }
    }
    let _ = std::fs::remove_file(saved_path(backups));
    Ok(())
}

/// Put the patch back after another feature rewrote GFX_Hud_SF.upk from a backup.
pub fn reapply(cooked: &Path, backups: &Path) -> Result<(), String> {
    if !enabled(backups) {
        return Ok(());
    }
    let kept = std::fs::read(saved_path(backups)).ok().filter(|swf| MOVIE.original(swf));
    let installed = UpkPackage::load(&super::game_path::resolve(cooked, PACKAGE))
        .and_then(|upk| MOVIE.movie(&upk));
    if installed.is_ok_and(|swf| MOVIE.ours(&swf) && !MOVIE.earlier_build(&swf, kept.as_deref())) {
        return Ok(());
    }
    ensure_closed()?;
    patch_with_rules(cooked, backups, &[])
}

pub(super) fn retain_recovery_backup(cooked: &Path, archive: &Path) -> Result<(), String> {
    let saved = saved_path(&cooked.join("Backups"));
    let source = saved_path(archive);
    if saved.is_file() || !source.is_file() {
        return Ok(());
    }
    let movie = MOVIE.movie(&UpkPackage::load(&super::game_path::resolve(cooked, PACKAGE))?)?;
    if !MOVIE.ours(&movie) {
        return Ok(());
    }
    let bytes = std::fs::read(source).map_err(|error| error.to_string())?;
    if !MOVIE.original(&bytes) {
        return Err("The archived Chat Paste baseline failed verification.".into());
    }
    std::fs::create_dir_all(saved.parent().unwrap()).map_err(|error| error.to_string())?;
    super::upk_history::replace(&saved, &bytes)
}

pub(super) fn recover_after_update(cooked: &Path, archive: &Path) -> Result<(), String> {
    retain_recovery_backup(cooked, archive)?;
    let backups = cooked.join("Backups");
    if enabled(archive) && !enabled(&backups) {
        enable(cooked, &backups, &[])?;
    }
    Ok(())
}

/// Page state: whether the patch is in, and the job writing the package.
#[derive(Default)]
pub struct State {
    job: Option<std::sync::mpsc::Receiver<Result<String, String>>>,
    status: String,
    /// an earlier build's movie was checked for (and replaced) once the game was closed
    upgraded: bool,
}

impl State {
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    /// Draw the toggle.
    fn poll(&mut self, ctx: &eframe::egui::Context, mut report: impl FnMut(&str)) {
        if let Some(job) = &self.job {
            match job.try_recv() {
                Ok(result) => {
                    if let Err(error) = &result {
                        report(error);
                    }
                    self.status = result.unwrap_or_else(|e| e);
                    self.job = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.job = None,
                Err(std::sync::mpsc::TryRecvError::Empty) => ctx.request_repaint(),
            }
        }
    }

    pub fn set_enabled(&mut self, cooked: &Path, backups: &Path, want: bool, rules: Vec<TitleOverride>) {
        if super::live_cosmetics::managed() {
            self.status = super::live_cosmetics::set_mod(cooked, "chat-paste", want, None).map(|()| String::new()).unwrap_or_else(|e| e);
            return;
        }
        use crate::i18n::t;
        if self.busy() { return; }
        let (cooked, backups) = (cooked.to_path_buf(), backups.to_path_buf());
        let (tx, rx) = std::sync::mpsc::channel();
        self.job = Some(rx);
        self.status.clear();
        std::thread::spawn(move || {
            let result = if want {
                enable(&cooked, &backups, &rules).map(|_| t("game-mod-chat-paste-on"))
            } else {
                restore_with_rules(&cooked, &backups, &rules).map(|_| t("game-mod-chat-paste-off"))
            };
            let _ = tx.send(result);
        });
    }

    fn upgrade_if_needed(&mut self, cooked: &Path, backups: &Path) -> bool {
        let on = enabled(backups);
        if on && !self.upgraded && !self.busy() && !crate::looking::is_only()
            && !hebnix_sdk::process::is_rocket_league_running()
        {
            self.upgraded = true;
            let (cooked, backups) = (cooked.to_path_buf(), backups.to_path_buf());
            let (tx, rx) = std::sync::mpsc::channel();
            self.job = Some(rx);
            std::thread::spawn(move || {
                let _ = tx.send(reapply(&cooked, &backups).map(|_| String::new()));
            });
        }
        on
    }

    pub fn web_snapshot(&mut self, ctx: &eframe::egui::Context, backups: &Path, cooked: &Path, report: impl FnMut(&str)) -> serde_json::Value {
        use crate::i18n::t;
        self.poll(ctx, report);
        let on = self.upgrade_if_needed(cooked, backups);
        serde_json::json!({
            "id": "chat-paste", "enabled": on, "busy": self.busy(), "status": self.status,
            "label": t("game-mod-chat-paste"), "description": t("game-mod-chat-paste-description"),
        })
    }

    pub fn render(&mut self, ui: &mut eframe::egui::Ui, cooked: &Path, backups: &Path, rules: Vec<TitleOverride>, report: impl FnMut(&str)) {
        use crate::i18n::t;
        self.poll(ui.ctx(), report);
        let on = self.upgrade_if_needed(cooked, backups);
        let mut want = on;
        ui.add_enabled_ui(!self.busy(), |ui| {
            ui.checkbox(&mut want, t("game-mod-chat-paste")).on_hover_text(t("game-mod-chat-paste-description"));
        });
        ui.label(t("game-mod-chat-paste-description"));
        if want != on {
            self.set_enabled(cooked, backups, want, rules);
        }
        if self.busy() {
            ui.spinner();
        } else if !self.status.is_empty() {
            ui.label(&self.status);
        }
    }
}

#[cfg(test)]
mod looking_tests {
    use super::*;

    #[test]
    fn only_looking_starts_no_upgrade() {
        let cooked = std::env::temp_dir().join(format!("hebnix-looking-{}", std::process::id()));
        let backups = cooked.join("Backups");
        std::fs::create_dir_all(saved_path(&backups).parent().unwrap()).unwrap();
        std::fs::write(saved_path(&backups), b"movie").unwrap();
        let mut panel = State::default();
        let on = crate::looking::only(|| panel.upgrade_if_needed(&cooked, &backups));
        let _ = std::fs::remove_dir_all(&cooked);
        assert!(on, "chat paste reads as on");
        assert!(!panel.busy() && !panel.upgraded, "looking started the upgrade");
    }
}
