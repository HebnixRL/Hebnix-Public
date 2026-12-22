//! Dev patches window: apply the Lua patch files in `%APPDATA%\Hebnix\patches` to
//! TAGame.upk without rebuilding Hebnix. Hidden until the code Ctrl + up, up, down, down,
//! left, right, left, right is typed; typing it again hides it. Whether it is shown
//! is remembered in a marker file beside the patches. The egui shell draws it as a window;
//! the Wry shell shows `web_dialog` in its pop-up (the webviews report the code, see modern.rs).
use crate::patcher::external_patch::{self, Status};
use eframe::egui;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant, SystemTime};

enum Msg {
    Log(String),
    Statuses(HashMap<String, Status>),
    Done,
}

pub struct DevPatches {
    shown: bool,
    ids: Vec<String>,
    statuses: HashMap<String, Status>,
    log: Vec<String>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    busy: bool,
    auto: bool,
    /// Modified time of each patch file when last looked at, for auto apply.
    seen: HashMap<String, SystemTime>,
    last_scan: Instant,
}

fn marker() -> PathBuf {
    external_patch::patches_dir().join(".dev-patches-shown")
}

/// Ctrl held, then up, up, down, down, left, right, left, right, one key at a time.
/// Ctrl keeps it apart from the home page's own Konami code.
fn code_entered(ctx: &egui::Context) -> bool {
    use egui::Key::*;
    const CODE: [egui::Key; 8] = [ArrowUp, ArrowUp, ArrowDown, ArrowDown, ArrowLeft, ArrowRight, ArrowLeft, ArrowRight];
    let id = egui::Id::new("dev_patches_code");
    let mut step = ctx.data_mut(|d| d.get_temp::<usize>(id).unwrap_or_default());
    let keys: Vec<egui::Key> = ctx.input(|i| {
        i.events
            .iter()
            .filter_map(|event| match event {
                egui::Event::Key { key, pressed: true, repeat: false, modifiers, .. } if modifiers.ctrl => Some(*key),
                _ => None,
            })
            .collect()
    });
    let mut done = false;
    for key in keys {
        // a repeated Up keeps the progress of "up, up"
        step = if key == CODE[step] { step + 1 } else if key == ArrowUp { step.clamp(1, 2) } else { 0 };
        if step == CODE.len() {
            done = true;
            step = 0;
        }
    }
    ctx.data_mut(|d| d.insert_temp(id, step));
    done
}

impl Default for DevPatches {
    fn default() -> Self {
        let (tx, rx) = channel();
        Self {
            shown: marker().is_file(),
            ids: Vec::new(),
            statuses: HashMap::new(),
            log: Vec::new(),
            tx,
            rx,
            busy: false,
            auto: false,
            seen: HashMap::new(),
            last_scan: Instant::now(),
        }
    }
}

fn label(status: Option<&Status>) -> &'static str {
    match status {
        None => "unknown",
        Some(Status::Absent) => "not applied",
        Some(Status::Installed) => "applied",
        Some(Status::Outdated) => "file changed, apply again",
        Some(Status::Damaged) => "damaged (verify or other patch)",
    }
}

fn open_folder() {
    let dir = external_patch::patches_dir();
    let _ = std::fs::create_dir_all(&dir);
    let _ = open::that(dir);
}

impl DevPatches {
    pub fn toggle(&mut self, cooked: &Path) {
        self.shown = !self.shown;
        let _ = std::fs::create_dir_all(external_patch::patches_dir());
        if self.shown {
            let _ = std::fs::write(marker(), b"");
            self.refresh(cooked);
        } else {
            let _ = std::fs::remove_file(marker());
        }
    }

    /// The Wry shell's pop-up, None while hidden.
    pub fn web_dialog(&self) -> Option<Value> {
        if !self.shown {
            return None;
        }
        let mut lines = vec![
            format!("Patch files: {}", external_patch::patches_dir().display()),
            "Rocket League has to be closed to apply or remove a patch.".to_owned(),
        ];
        if self.ids.is_empty() {
            lines.push("No .lua files in the folder yet.".to_owned());
        }
        let rows: Vec<Value> = self
            .ids
            .iter()
            .map(|id| {
                json!({"name": id, "status": label(self.statuses.get(id)), "actions": [
                    {"key": format!("apply:{id}"), "label": "Apply", "disabled": self.busy},
                    {"key": format!("remove:{id}"), "label": "Remove", "disabled": self.busy},
                ]})
            })
            .collect();
        Some(json!({
            "id": "dev-patches",
            "title": "Dev patches",
            "lines": lines,
            "rows": rows,
            "log": self.log,
            "toggle": {"label": "Apply when a file is saved", "checked": self.auto},
            "buttons": [
                {"key": "folder", "label": "Open folder", "close": false},
                {"key": "refresh", "label": "Refresh status", "close": false},
                {"key": "dismiss", "label": "Close", "close": true},
            ],
        }))
    }

    /// A button or the toggle of `web_dialog`.
    pub fn web_action(&mut self, key: &str, cooked: &Path) {
        match key.split_once(':') {
            Some(("apply", id)) if !self.busy && self.ids.iter().any(|i| i == id) => self.apply(cooked, id),
            Some(("remove", id)) if !self.busy && self.ids.iter().any(|i| i == id) => self.remove(cooked, id),
            _ => match key {
                "folder" => open_folder(),
                "refresh" if !self.busy => self.refresh(cooked),
                "on" => self.auto = true,
                "off" => self.auto = false,
                "dismiss" => self.hide(),
                _ => {}
            },
        }
    }

    fn hide(&mut self) {
        self.shown = false;
        let _ = std::fs::remove_file(marker());
    }

    /// Runs every frame. `window` draws the egui window, off under the Wry shell.
    pub fn render(&mut self, ctx: &egui::Context, cooked: &Path, window: bool) {
        if code_entered(ctx) {
            self.toggle(cooked);
        }
        if !self.shown {
            return;
        }
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Log(line) => self.log.push(line),
                Msg::Statuses(s) => self.statuses = s,
                Msg::Done => self.busy = false,
            }
        }
        if self.last_scan.elapsed() > Duration::from_millis(500) {
            self.last_scan = Instant::now();
            self.ids = external_patch::available();
            self.auto_apply(cooked);
        }
        ctx.request_repaint_after(Duration::from_millis(500));
        if !window {
            return;
        }
        let mut open = true;
        egui::Window::new("Dev patches").id(egui::Id::new("dev_patches_window")).open(&mut open).default_width(520.0).show(ctx, |ui| {
            ui.label(format!("Patch files: {}", external_patch::patches_dir().display()));
            ui.horizontal(|ui| {
                if ui.button("Open folder").clicked() {
                    open_folder();
                }
                if ui.add_enabled(!self.busy, egui::Button::new("Refresh status")).clicked() {
                    self.refresh(cooked);
                }
                ui.checkbox(&mut self.auto, "Apply when a file is saved");
            });
            ui.label("Rocket League has to be closed to apply or remove a patch.");
            ui.separator();
            if self.ids.is_empty() {
                ui.label("No .lua files in the folder yet.");
            }
            for id in self.ids.clone() {
                ui.horizontal(|ui| {
                    ui.strong(&id);
                    ui.label(label(self.statuses.get(&id)));
                    if ui.add_enabled(!self.busy, egui::Button::new("Apply")).clicked() {
                        self.apply(cooked, &id);
                    }
                    if ui.add_enabled(!self.busy, egui::Button::new("Remove")).clicked() {
                        self.remove(cooked, &id);
                    }
                });
            }
            ui.separator();
            egui::ScrollArea::vertical().max_height(160.0).stick_to_bottom(true).show(ui, |ui| {
                for line in &self.log {
                    ui.label(line);
                }
            });
        });
        if !open {
            self.hide();
        }
    }

    fn spawn(&mut self, work: impl FnOnce(&Sender<Msg>) + Send + 'static) {
        self.busy = true;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            work(&tx);
            let _ = tx.send(Msg::Done);
        });
    }

    fn refresh(&mut self, cooked: &Path) {
        let cooked = cooked.to_path_buf();
        self.ids = external_patch::available();
        self.spawn(move |tx| {
            let statuses = external_patch::available().into_iter().map(|id| (external_patch::status(&cooked, &id), id)).map(|(s, id)| (id, s)).collect();
            let _ = tx.send(Msg::Statuses(statuses));
        });
    }

    fn apply(&mut self, cooked: &Path, id: &str) {
        let (cooked, id) = (cooked.to_path_buf(), id.to_string());
        self.spawn(move |tx| {
            let line = match std::fs::read_to_string(external_patch::patches_dir().join(format!("{id}.lua"))) {
                Ok(source) => match external_patch::install(&cooked, &id, &source) {
                    Ok(done) => done,
                    Err(error) => format!("{id}: {error}"),
                },
                Err(error) => format!("{id}: {error}"),
            };
            let _ = tx.send(Msg::Log(line));
            let _ = tx.send(Msg::Statuses(
                external_patch::available().into_iter().map(|i| (i.clone(), external_patch::status(&cooked, &i))).collect(),
            ));
        });
    }

    fn remove(&mut self, cooked: &Path, id: &str) {
        let (cooked, id) = (cooked.to_path_buf(), id.to_string());
        self.spawn(move |tx| {
            let line = external_patch::remove(&cooked, &id).unwrap_or_else(|error| format!("{id}: {error}"));
            let _ = tx.send(Msg::Log(line));
            let _ = tx.send(Msg::Statuses(
                external_patch::available().into_iter().map(|i| (i.clone(), external_patch::status(&cooked, &i))).collect(),
            ));
        });
    }

    /// Apply a patch file that was saved since it was last looked at. The first sight of a file only records it.
    fn auto_apply(&mut self, cooked: &Path) {
        if !self.auto || self.busy {
            return;
        }
        for id in self.ids.clone() {
            let Some(modified) = std::fs::metadata(external_patch::patches_dir().join(format!("{id}.lua"))).and_then(|m| m.modified()).ok() else {
                continue;
            };
            match self.seen.insert(id.clone(), modified) {
                Some(before) if before != modified => {
                    if hebnix_sdk::process::is_rocket_league_running() {
                        self.log.push(format!("{id}: saved, but Rocket League is running. Close it and press Apply."));
                    } else {
                        self.apply(cooked, &id);
                        return;
                    }
                }
                _ => {}
            }
        }
    }
}
