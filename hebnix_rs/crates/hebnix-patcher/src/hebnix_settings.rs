//! Hebnix Settings in game: a HEBNIX SETTINGS entry in the main menu and the pause menu,
//! opening a Hebnix tab in the game's Settings that src/ingame_menu.rs fills. The movies and
//! the bridge come from the external patch Hebnix carries, ext-patches/hebnix-menu.lua,
//! installed through external_patch under its own id so a Dev patches file never replaces it.
use super::{external_patch, packed_movies::{self, Packed}};
use std::path::Path;

const ID: &str = "hebnix-settings";
const SOURCE: &str = include_str!("../../hebnix-app/ext-patches/hebnix-menu.lua");
/// The movies hebnix-menu.lua's movie() calls name.
const MOVIES: [(&str, &Packed); 3] = [
    ("hebnix-menu.swf", &packed_movies::HEBNIX_MENU),
    ("hebnix-mainmenu.swf", &packed_movies::HEBNIX_MAINMENU),
    ("hebnix-pausemenu.swf", &packed_movies::HEBNIX_PAUSEMENU),
];

fn with_movies<T>(run: impl FnOnce(&[(&str, &[u8])]) -> T) -> T {
    let movies = MOVIES.map(|(name, movie)| (name, movie.bytes()));
    run(&movies.each_ref().map(|(name, movie)| (*name, movie.as_slice())))
}

pub fn enabled(cooked: &Path) -> bool {
    external_patch::recorded(cooked, ID)
}

pub fn enable(cooked: &Path) -> Result<(), String> {
    with_movies(|movies| external_patch::install_any_build(cooked, ID, SOURCE, movies)).map(|_| ()).map_err(|error| {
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
/// to the patch and movies this build carries.
pub fn reapply(cooked: &Path) -> Result<(), String> {
    if !enabled(cooked) { return Ok(()); }
    with_movies(|movies| external_patch::reapply_with(cooked, ID, SOURCE, movies, true))
}

/// Page state: the job writing the packages.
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

    pub fn set_enabled(&mut self, cooked: &Path, want: bool) {
        use crate::i18n::t;
        if self.busy() { return; }
        let cooked = cooked.to_path_buf();
        let (tx, rx) = std::sync::mpsc::channel();
        self.job = Some(rx);
        self.status.clear();
        std::thread::spawn(move || {
            let result = if want {
                enable(&cooked).map(|_| t("game-mod-hebnix-settings-on"))
            } else {
                restore(&cooked).map(|_| t("game-mod-hebnix-settings-off"))
            };
            let _ = tx.send(result);
        });
    }

    pub fn web_snapshot(&mut self, ctx: &eframe::egui::Context, cooked: &Path) -> serde_json::Value {
        use crate::i18n::t;
        self.poll(ctx);
        serde_json::json!({
            "id": ID, "enabled": enabled(cooked), "busy": self.busy(), "status": self.status,
            "label": t("game-mod-hebnix-settings"), "description": t("game-mod-hebnix-settings-description"),
        })
    }

    pub fn render(&mut self, ui: &mut eframe::egui::Ui, cooked: &Path) {
        use crate::i18n::t;
        self.poll(ui.ctx());
        let on = enabled(cooked);
        let mut want = on;
        ui.add_enabled_ui(!self.busy(), |ui| {
            ui.checkbox(&mut want, t("game-mod-hebnix-settings")).on_hover_text(t("game-mod-hebnix-settings-description"));
            ui.separator();
            ui.label(t("game-mod-hebnix-settings-description"));
        });
        if want != on {
            self.set_enabled(cooked, want);
        }
        if self.busy() {
            ui.spinner();
        } else if !self.status.is_empty() {
            ui.label(&self.status);
        }
    }
}
