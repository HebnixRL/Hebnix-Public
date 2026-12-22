//! Queue casual and competitive together: matchmaking sends the current screen's ticked
//! playlists plus the standard Soccar ones ticked on other screens. The function comes from
//! the external patch Hebnix carries, ext-patches/queue-both.lua, installed through
//! external_patch under its own id.
use super::external_patch;
use std::path::Path;

const ID: &str = "queue-casual-competitive";
/// The id the patch had as a Dev patches file, which claims the same function.
const DEV_ID: &str = "queue-both";
const SOURCE: &str = include_str!("../../hebnix-app/ext-patches/queue-both.lua");

pub fn enabled(cooked: &Path) -> bool {
    external_patch::recorded(cooked, ID)
}

pub fn enable(cooked: &Path) -> Result<(), String> {
    if external_patch::recorded(cooked, DEV_ID) {
        external_patch::remove(cooked, DEV_ID)?;
    }
    external_patch::install(cooked, ID, SOURCE).map(|_| ())
}

pub fn restore(cooked: &Path) -> Result<(), String> {
    external_patch::remove(cooked, ID).map(|_| ())
}

/// Put the patch back after a verify or another feature rewrote TAGame.upk, and move it
/// to the patch this build carries.
pub fn reapply(cooked: &Path) -> Result<(), String> {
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

    pub fn set_enabled(&mut self, cooked: &Path, want: bool) {
        use crate::i18n::t;
        if self.busy() {
            return;
        }
        let cooked = cooked.to_path_buf();
        let (tx, rx) = std::sync::mpsc::channel();
        self.job = Some(rx);
        self.status.clear();
        std::thread::spawn(move || {
            let result = if want {
                enable(&cooked).map(|_| t("game-mod-queue-both-on"))
            } else {
                restore(&cooked).map(|_| t("game-mod-queue-both-off"))
            };
            let _ = tx.send(result);
        });
    }

    pub fn web_snapshot(&mut self, ctx: &eframe::egui::Context, cooked: &Path) -> serde_json::Value {
        use crate::i18n::t;
        self.poll(ctx);
        serde_json::json!({
            "id": ID, "enabled": enabled(cooked), "busy": self.busy(), "status": self.status,
            "label": t("game-mod-queue-both"), "description": t("game-mod-queue-both-description"),
        })
    }

    pub fn render(&mut self, ui: &mut eframe::egui::Ui, cooked: &Path) {
        use crate::i18n::t;
        self.poll(ui.ctx());
        let on = enabled(cooked);
        let mut want = on;
        ui.add_enabled_ui(!self.busy(), |ui| {
            ui.checkbox(&mut want, t("game-mod-queue-both"));
            ui.label(t("game-mod-queue-both-description"));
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
