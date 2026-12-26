//! Independent Freeplay settings, applied through the Workshop travel patch.
use super::lan_mutators;
pub use super::training::Action as TrainingAction;
use crate::patcher::goal_block::{self, Block};
use crate::patcher::patch_queue::PATCHES;
use crate::patcher::{live_cosmetics, replay_training_patch, training_patch, workshop_host, workshop_menu};
use eframe::egui;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const PRACTICE: &str =
    "?HbxSoloPractice?Playtest?NumPublicConnections=1?NumOpenPublicConnections=0?Lan?Listen";
const FREEPLAY_TURN: &str = "the Freeplay patch";
const HEATSEEKER: &str = "TAGame.GameInfo_GodBall_TA";

#[derive(Default)]
pub struct State {
    install: PathBuf,
    enabled: bool,
    picks: Vec<usize>,
    status: String,
    session_check: Option<(Instant, SessionOrigin)>,
    patch_job: Option<std::sync::mpsc::Receiver<Result<bool, String>>>,
    package_stamp: Option<(u64, std::time::SystemTime)>,
    /// when the package was last looked at, polling runs every frame
    stamp_checked: Option<Instant>,
    patch_probe: Option<std::sync::mpsc::Receiver<bool>>,
    patch_ready: Option<bool>,
    pub training: super::training::State,
}

fn launch_settings(picks: &[usize]) -> (String, &'static str) {
    let mut tags: Vec<_> = lan_mutators::travel_tags(picks)
        .filter(|tag| *tag != "FreePlay")
        .collect();
    if lan_mutators::heatseeker(picks) {
        tags.extend(["BotsNone", "PlayerCount2"]);
        if !tags
            .iter()
            .any(|tag| matches!(*tag, "10Minutes" | "20Minutes" | "UnlimitedTime"))
        {
            tags.push("UnlimitedTime");
        }
        return (tags.join(","), PRACTICE);
    }
    tags.insert(0, "Freeplay");
    (tags.join(","), "")
}

fn panel(ui: &mut egui::Ui, title: &str, content: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.heading(egui::RichText::new(title).size(22.0));
        ui.separator();
        content(ui);
    });
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SessionOrigin {
    Freeplay,
    WorkshopOrLan,
    Other,
}

/// The marker survives travel into a listen server and identifies who launched it.
fn session_origin(current: &str) -> SessionOrigin {
    use SessionOrigin::*;
    let Some((map, query)) = current.split_once('?') else {
        return Other;
    };
    if map.is_empty() || map.eq_ignore_ascii_case("MENU_Main_p") {
        return Other;
    }
    let query: Vec<_> = query.split('?').collect();
    let has = |name: &str| query.iter().any(|part| part.eq_ignore_ascii_case(name));
    let option = |name: &str| {
        query
            .iter()
            .filter_map(|part| part.split_once('='))
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value)
    };
    let freeplay = option("GameTags").is_some_and(|tags| {
        tags.split(',')
            .any(|tag| tag.eq_ignore_ascii_case("Freeplay"))
    });
    let local_map = map
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        || (Path::new(map).is_absolute() && Path::new(map).is_file() && has("Workshop"));
    if local_map && has("HbxSoloPractice") {
        Freeplay
    } else if has("Workshop") || has("Lan") || has("Listen") {
        WorkshopOrLan
    } else if local_map && freeplay {
        Freeplay
    } else {
        Other
    }
}

pub(super) fn current_session_origin() -> SessionOrigin {
    if !hebnix_sdk::process::is_rocket_league_running() {
        return SessionOrigin::Other;
    }
    hebnix_sdk::log::current_map_url()
        .as_deref()
        .map_or(SessionOrigin::Other, session_origin)
}

impl State {
    pub fn patch_busy(&self) -> bool {
        self.patch_job.is_some()
    }

    pub fn render(&mut self, ui: &mut egui::Ui, rl_path: &str) {
        let cooked = Path::new(rl_path).join("TAGame").join("CookedPCConsole");
        let previous_picks = self.picks.clone();
        panel(ui, "Freeplay", |ui| {
            let closed = cooked.is_dir() && !hebnix_sdk::process::is_rocket_league_running();
            let mut enabled = self.enabled && self.patch_ready != Some(false);
            if ui
                .add_enabled(
                    closed && !self.patch_busy(),
                    egui::Checkbox::new(&mut enabled, "Enable Training"),
                )
                .on_disabled_hover_text(
                    "Close Rocket League before enabling or disabling the Freeplay patch.",
                )
                .changed()
            {
                self.toggle_patch(&cooked, enabled, ui.ctx());
            }
            if self.enabled && self.patch_ready == Some(false) {
                ui.weak("TAGame.upk no longer contains the current Freeplay patch. Close Rocket League and enable Training again.");
            }
            ui.add_enabled_ui(self.enabled, |ui| {
                ui.horizontal_wrapped(|ui| {
                    lan_mutators::render_picks(ui, "freeplay-mode", &mut self.picks, |s| s.label == "Game Mode");
                    if lan_mutators::heatseeker(&self.picks) {
                        ui.weak("Use a Soccar arena and pick a team when the Heatseeker practice lobby opens.");
                    }
                });
            });
            let interval = Duration::from_millis(500);
            if self
                .session_check
                .is_none_or(|(checked, _)| checked.elapsed() >= interval)
            {
                self.session_check = Some((Instant::now(), current_session_origin()));
            }
            ui.ctx().request_repaint_after(interval);
            if self
                .session_check
                .is_some_and(|(_, origin)| origin == SessionOrigin::WorkshopOrLan)
            {
                ui.weak("This session uses Maps > Workshop Mutators controls.");
            }
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(self.enabled, egui::Button::new("Reset to defaults"))
                    .clicked()
                {
                    self.picks.fill(0);
                }
            });
        });
        ui.add_space(8.0);
        ui.columns(2, |columns| {
            panel(&mut columns[0], "Ball", |ui| {
                ui.add_enabled_ui(self.enabled, |ui| {
                    lan_mutators::render_picks(ui, "freeplay-ball", &mut self.picks, |s| {
                        s.label.starts_with("Ball") || s.label == "Number Of Balls"
                    });
                });
            });
                if lan_mutators::heatseeker(&self.picks) {
                    panel(&mut columns[0], "Block goal", |ui| {
                        ui.add_enabled_ui(self.enabled, |ui| {
                            let current = live_cosmetics::goal_block();
                            let mut chosen = current;
                            ui.horizontal(|ui| {
                                ui.label("Goal");
                                egui::ComboBox::from_id_salt("freeplay-goal-block")
                                    .selected_text(current.label())
                                    .show_ui(ui, |ui| {
                                        for block in Block::ALL {
                                            ui.selectable_value(&mut chosen, block, block.label());
                                        }
                                    });
                            });
                            ui.weak("A blocked goal acts like the backboard: the ball bounces out, then goes for the other net. Only applies when you host.");
                            if !live_cosmetics::managed() {
                                ui.weak("Turn on Live Cosmetics for goal blocking to work.");
                            }
                            if chosen != current {
                                self.set_goal_block(rl_path, chosen);
                            }
                            let mut marker = live_cosmetics::goal_marker();
                            if ui.checkbox(&mut marker, goal_block::MARKER_LABEL).changed() {
                                self.set_goal_marker(rl_path, marker);
                            }
                        });
                    });
                }
            columns[0].add_space(8.0);
            self.training.render(&mut columns[0], rl_path);
            let rules = &mut columns[1];
            egui::ScrollArea::vertical()
                .id_salt("freeplay-rules-scroll")
                .max_height(rules.available_height())
                .show(rules, |ui| {
                    panel(ui, "Cars and Rules", |ui| {
                        ui.add_enabled_ui(self.enabled, |ui| {
                            lan_mutators::render_picks(
                                ui,
                                "freeplay-rules",
                                &mut self.picks,
                                |s| {
                                    !s.label.starts_with("Ball")
                                        && !matches!(
                                            s.label,
                                            "Game Mode"
                                                | "Free Play"
                                                | "Number Of Balls"
                                                | "Bot Loadouts"
                                        )
                                },
                            );
                        });
                    });
                });
        });
        self.store_changes(&cooked, previous_picks);
    }

    fn toggle_patch(&mut self, cooked: &Path, enabled: bool, ctx: &egui::Context) {
        let (tx, rx) = std::sync::mpsc::channel();
        let cooked = cooked.to_owned();
        let ctx = ctx.clone();
        let (tags, options) = launch_settings(&self.picks);
        self.patch_job = Some(rx);
        self.status = "Updating Freeplay patch…".into();
        std::thread::spawn(move || {
            // One patch writes at a time: wait for any other job, then run this one start to finish.
            let _turn = PATCHES.lock_as(FREEPLAY_TURN);
            // Training comes out first, so the file loader's name can go back with Freeplay's patch
            if !enabled {
                if let Err(error) = training_patch::restore(&cooked) {
                    crate::toast::console(format!("[Freeplay] Training: {error}"));
                }
                if let Err(error) = replay_training_patch::restore(&cooked) {
                    crate::toast::console(format!("[Freeplay] Replay Training: {error}"));
                }
            }
            let result =
                workshop_host::set_freeplay_patch(&cooked, enabled).and_then(|()| {
                    workshop_menu::store_solo_preferences(
                        &cooked,
                        enabled,
                        &format!("{tags}{options}"),
                        !options.is_empty(),
                    )?;
                    Ok(enabled)
                });
            // The goal block rides along with the Freeplay patch. Its failure leaves Freeplay on.
            if result.is_ok() {
                let blocked = if enabled { goal_block::enable(&cooked) } else { goal_block::release(&cooked) };
                if let Err(error) = blocked {
                    crate::toast::console(format!("[Freeplay] Goal block: {error}"));
                }
                if enabled {
                    if let Err(error) = training_patch::enable(&cooked) {
                        crate::toast::console(format!("[Freeplay] Training: {error}"));
                    }
                }
            }
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }

    /// Choose the goals Heatseeker can't score in. The game reads it live, so it also changes a running session.
    pub fn set_goal_block(&mut self, rl_path: &str, block: Block) {
        let cooked = Path::new(rl_path).join("TAGame").join("CookedPCConsole");
        self.status = match live_cosmetics::set_goal_block(&cooked, block) {
            Ok(()) => "Goal block saved.".into(),
            Err(error) => error,
        };
    }

    pub fn set_goal_marker(&mut self, rl_path: &str, on: bool) {
        let cooked = Path::new(rl_path).join("TAGame").join("CookedPCConsole");
        self.status = match live_cosmetics::set_goal_marker(&cooked, on) {
            Ok(()) => "Goal block saved.".into(),
            Err(error) => error,
        };
    }

    fn store_changes(&mut self, cooked: &Path, previous_picks: Vec<usize>) {
        if self.enabled && self.picks != previous_picks {
            let (tags, options) = launch_settings(&self.picks);
            self.status = match workshop_menu::store_solo_preferences(
                cooked,
                true,
                &format!("{tags}{options}"),
                !options.is_empty(),
            ) {
                Ok(()) => "Changes saved for the next Freeplay launch.".into(),
                Err(error) => {
                    self.picks = previous_picks;
                    error
                }
            };
        }
    }

    pub fn web_snapshot(&mut self, rl_path: &str, ctx: &egui::Context) -> serde_json::Value {
        use serde_json::json;
        let interval = Duration::from_millis(500);
        if self.session_check.is_none_or(|(checked, _)| checked.elapsed() >= interval) {
            self.session_check = Some((Instant::now(), current_session_origin()));
        }
        ctx.request_repaint_after(interval);
        let rows: Vec<_> = lan_mutators::SETTINGS.iter().enumerate().filter_map(|(index, setting)| {
            let group = freeplay_group(setting.label)?;
            let options: Vec<_> = setting.options.iter().map(|(name, _)| *name).collect();
            Some(json!({
                "index": index, "group": group, "label": setting.label,
                "pick": self.picks.get(index).copied().unwrap_or(0), "options": options,
            }))
        }).collect();
        json!({
            "page": "freeplay", "rows": rows, "enabled": self.enabled,
            "checked": self.enabled && self.patch_ready != Some(false),
            "canToggle": Path::new(rl_path).join("TAGame/CookedPCConsole").is_dir()
                && !hebnix_sdk::process::is_rocket_league_running() && !self.patch_busy(),
            "patchMissing": self.enabled && self.patch_ready == Some(false),
            "heatseeker": lan_mutators::heatseeker(&self.picks),
            "goalBlock": {
                "pick": live_cosmetics::goal_block().index(),
                "options": Block::ALL.map(Block::label),
            },
            "goalMarker": live_cosmetics::goal_marker(),
            "goalBlockNeedsLive": !live_cosmetics::managed(),
            "lanSession": self.session_check.is_some_and(|(_, origin)| origin == SessionOrigin::WorkshopOrLan),
            "training": self.training.web_snapshot(rl_path),
            "status": self.status,
        })
    }

    pub fn web_toggle(&mut self, rl_path: &str, enabled: bool, ctx: &egui::Context) {
        let cooked = Path::new(rl_path).join("TAGame/CookedPCConsole");
        if cooked.is_dir() && !hebnix_sdk::process::is_rocket_league_running() && !self.patch_busy() {
            self.toggle_patch(&cooked, enabled, ctx);
        }
    }

    pub fn web_pick(&mut self, rl_path: &str, pick: Option<(usize, usize)>) {
        if !self.enabled {
            return;
        }
        let previous = self.picks.clone();
        self.picks.resize(lan_mutators::SETTINGS.len(), 0);
        match pick {
            Some((index, value)) => {
                let Some(setting) = lan_mutators::SETTINGS.get(index) else { return };
                if freeplay_group(setting.label).is_none() || value >= setting.options.len() {
                    return;
                }
                self.picks[index] = value;
            }
            None => self.picks.fill(0),
        }
        self.store_changes(&Path::new(rl_path).join("TAGame/CookedPCConsole"), previous);
    }

    pub fn poll_patch(&mut self, ctx: &egui::Context, rl_path: &str) {
        let cooked = Path::new(rl_path).join("TAGame/CookedPCConsole");
        self.training.poll(ctx, &cooked, lan_mutators::heatseeker(&self.picks));
        if self.patch_job.is_some() {
            // while the job waits its turn, say what it waits for
            self.status = match PATCHES.running() {
                Some((label, _)) if label != FREEPLAY_TURN => format!("Waiting for {label} to finish..."),
                _ => "Updating Freeplay patch...".into(),
            };
            ctx.request_repaint_after(Duration::from_millis(500));
        }
        if let Some(job) = &self.patch_job {
            match job.try_recv() {
                Ok(result) => {
                    self.patch_job = None;
                    self.package_stamp = None;
                    self.patch_probe = None;
                    self.status = match result {
                        Ok(enabled) => {
                            self.enabled = enabled;
                            self.patch_ready = Some(enabled);
                            if enabled {
                                "Training enabled.".into()
                            } else {
                                "Training disabled.".into()
                            }
                        }
                        Err(error) => error,
                    };
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.patch_job = None;
                    self.status = "The Freeplay patch operation stopped.".into();
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        let cooked = Path::new(rl_path).join("TAGame/CookedPCConsole");
        if self.install != cooked && !self.patch_busy() {
            self.install = cooked.clone();
            let (enabled, stored) = workshop_menu::read_solo_preferences(&cooked);
            self.enabled = enabled;
            (self.picks, _) =
                lan_mutators::parse(stored.split('?').next().unwrap_or_default().split(','));
            self.status.clear();
            self.session_check = None;
            self.package_stamp = None;
            self.patch_probe = None;
            self.patch_ready = None;
        }
        if self.enabled && !self.patch_busy() {
            let recent = self.stamp_checked.is_some_and(|at| at.elapsed() < Duration::from_secs(1));
            let stamp = if recent && self.package_stamp.is_some() { self.package_stamp } else {
                self.stamp_checked = Some(Instant::now());
                let live = crate::patcher::game_path::resolve(&self.install, "TAGame.upk");
                std::fs::metadata(live)
                    .ok()
                    .and_then(|meta| Some((meta.len(), meta.modified().ok()?)))
            };
            if stamp != self.package_stamp {
                self.package_stamp = stamp;
                self.patch_ready = stamp.is_none().then_some(false);
                self.patch_probe = stamp.map(|_| {
                    let (tx, rx) = std::sync::mpsc::channel();
                    let cooked = self.install.clone();
                    let ctx = ctx.clone();
                    std::thread::spawn(move || {
                        let _ = tx.send(workshop_host::freeplay_patch_intact(&cooked));
                        ctx.request_repaint();
                    });
                    rx
                });
            }
            if let Some(ready) = self
                .patch_probe
                .as_ref()
                .and_then(|job| job.try_recv().ok())
            {
                self.patch_ready = Some(ready);
                self.patch_probe = None;
            }
            // the package stamp is only a file stat; poll it fast only while a probe runs
            ctx.request_repaint_after(Duration::from_secs(if self.patch_probe.is_some() { 2 } else { 5 }));
        }
    }
}

fn freeplay_group(label: &str) -> Option<&str> {
    match label {
        "Game Mode" => Some("mode"),
        "Free Play" | "Bot Loadouts" => None,
        "Number Of Balls" => Some("ball"),
        label if label.starts_with("Ball") => Some("ball"),
        _ => Some("rules"),
    }
}
