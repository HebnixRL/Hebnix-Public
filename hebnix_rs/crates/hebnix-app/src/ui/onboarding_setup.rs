//! Last first-run step (Full edition, Windows): find Rocket League, log the paths Hebnix
//! needs, close the game and set the Stats API. The picked features install afterwards.

use super::HebnixApp;
use eframe::egui;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const SETUP: &str = "onboarding_setup";
/// Read by onboarding.rs: setup was skipped, so the picks are not queued.
const SKIPPED: &str = "onboarding_setup_skipped";
const STATS_RATE: &str = "20";
const STATS_WEB_PORT: &str = "49124";

#[derive(Clone)]
enum Phase {
    Locate,
    Close { asked: Option<(Instant, Instant)> },
    Review,
}

#[derive(Clone)]
struct Setup {
    phase: Phase,
    root: Option<PathBuf>,
    problems: Vec<String>,
    /// show `problems` and wait for Continue
    report: bool,
}

fn log_paths(root: &Path) {
    let upk = root.join("TAGame").join("CookedPCConsole").join("TAGame.upk");
    let save = hebnix_sdk::process::get_save_data_path(hebnix_sdk::process::detect_platform(root));
    let launch_log = hebnix_sdk::utils::paths::documents_dir()
        .map(|d| d.join("My Games").join("Rocket League").join("TAGame").join("Logs").join("Launch.log"));
    tracing::info!("[Setup] game root: {}", root.display());
    tracing::info!("[Setup] CookedPCConsole: {}", root.join("TAGame").join("CookedPCConsole").display());
    tracing::info!("[Setup] TAGame.upk: {}", upk.display());
    tracing::info!("[Setup] DefaultStatsAPI.ini: {}", root.join("TAGame").join("Config").join("DefaultStatsAPI.ini").display());
    tracing::info!("[Setup] save data: {}", save.display());
    if let Some(log) = launch_log {
        tracing::info!("[Setup] Launch.log: {}", log.display());
    }
}

/// Ends RocketLeague_EAC.exe, the anticheat launcher that owns the error dialog.
fn kill_eac_launcher() {
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new("taskkill")
        .args(["/F", "/IM", "RocketLeague_EAC.exe"])
        .creation_flags(0x0800_0000)
        .output();
}

impl HebnixApp {
    /// Draws the setup step. Returns true once it is over (finished or skipped).
    pub(super) fn render_onboarding_setup(&mut self, ui: &mut egui::Ui) -> bool {
        let ctx = ui.ctx().clone();
        let id = egui::Id::new(SETUP);
        let mut state = ctx.data_mut(|d| d.get_temp::<Setup>(id))
            .unwrap_or(Setup { phase: Phase::Locate, root: None, problems: Vec::new(), report: false });
        let mut done = false;
        let mut skip = false;
        let mut message = String::new();

        match state.phase.clone() {
            Phase::Locate => {
                // wait for the game itself: the setup closes it, so it has to be running first
                let running = hebnix_sdk::process::detector::rocket_league_running_checked().unwrap_or(false);
                let found = running.then(|| {
                    Some(PathBuf::from(&self.config.settings.rl_path)).filter(|p| hebnix_sdk::process::is_game_root(p))
                        .or_else(|| hebnix_sdk::process::find_rocket_league().map(|i| i.root_dir).filter(|p| hebnix_sdk::process::is_game_root(p)))
                        // HEBNIX_SETUP_NO_SCAN: test switch, skips the Epic and Steam folders
                        .or_else(|| std::env::var_os("HEBNIX_SETUP_NO_SCAN").is_none().then(hebnix_sdk::process::find_installed_game).flatten())
                }).flatten();
                if let Some(root) = found {
                    log_paths(&root);
                    self.auto_resolve_paths(&root.to_string_lossy());
                    state.root = Some(root);
                    state.phase = Phase::Close { asked: None };
                    ctx.request_repaint();
                } else {
                    ctx.request_repaint_after(Duration::from_millis(500));
                }
            }
            Phase::Close { asked } => {
                message = "Closing Rocket League...".into();
                // uncached: the cached check lags up to a second behind a game that just started
                if !hebnix_sdk::process::detector::rocket_league_running_checked().unwrap_or(true) {
                    state.phase = Phase::Review;
                    ctx.request_repaint();
                } else {
                    let started = asked.map_or_else(Instant::now, |(started, _)| started);
                    let tried = asked.map_or_else(Instant::now, |(_, tried)| tried);
                    if asked.is_none() {
                        // the same call as the "Stop Rocket League" button
                        std::thread::spawn(|| {
                            let result = crate::winutil::kill_rocket_league();
                            // the anticheat launcher shows "Launch Error (10009)" a moment after the
                            // game dies, so keep ending it for a few seconds
                            for _ in 0..16 {
                                kill_eac_launcher();
                                std::thread::sleep(Duration::from_millis(500));
                            }
                            if let Err(error) = result {
                                tracing::warn!("[Setup] could not close Rocket League: {error}");
                            }
                        });
                    }
                    if started.elapsed() > Duration::from_secs(30) {
                        state.problems.push("Rocket League did not close. Close it yourself, then install features from the Dashboard.".into());
                        state.phase = Phase::Review;
                    } else {
                        state.phase = Phase::Close { asked: Some((started, tried)) };
                    }
                    ctx.request_repaint_after(Duration::from_millis(500));
                }
            }
            Phase::Review if state.report => {}
            Phase::Review => {
                if let Some(root) = &state.root {
                    let ini = root.join("TAGame").join("Config").join("DefaultStatsAPI.ini");
                    for (key, value) in [("PacketSendRate", STATS_RATE), ("WebPort", STATS_WEB_PORT)] {
                        match crate::statsapi_ini::update_ini_setting(&ini, key, value) {
                            Ok(()) => tracing::info!("[Setup] Stats API {key}={value}"),
                            Err(error) => {
                                tracing::warn!("[Setup] Stats API {key}: {error}");
                                state.problems.push(format!("Could not set Stats API {key}: {error}. Set it later in Settings."));
                            }
                        }
                    }
                    self.refresh_stats_api_viewer();
                }
                if state.problems.is_empty() {
                    done = true;
                } else {
                    state.report = true;
                }
            }
        }
        let report = state.report;

        egui::CentralPanel::default().show(ui, |ui| {
            let available = ui.available_width();
            let width = available.min(460.0);
            ui.add_space(48.0);
            ui.horizontal_top(|ui| {
                ui.add_space(((available - width) / 2.0).max(0.0));
                ui.vertical(|ui| {
                    ui.set_width(width);
                    let locating = matches!(state.phase, Phase::Locate) && !report;
                    ui.label(egui::RichText::new(if locating { "Open Rocket League" } else { "Setting up Rocket League" }).size(22.0).strong());
                    ui.add_space(4.0);
                    if report {
                        for problem in &state.problems {
                            ui.add(egui::Label::new(egui::RichText::new(problem).color(ui.visuals().error_fg_color)).wrap());
                        }
                        ui.add_space(12.0);
                        done = ui.button("Continue").clicked();
                    } else if locating {
                        ui.add(egui::Label::new(egui::RichText::new("Hebnix needs the game running once to find its files.").weak()).wrap());
                        ui.add_space(14.0);
                        ui.horizontal(|ui| {
                            ui.add(egui::Spinner::new().size(16.0));
                            ui.label("Waiting for Rocket League to start");
                        });
                        ui.add_space(14.0);
                        for (number, step) in [
                            "Start Rocket League from Steam or Epic.",
                            "Hebnix then closes it, sets the Stats API and installs your features.",
                        ].iter().enumerate() {
                            ui.add(egui::Label::new(format!("{}.  {step}", number + 1)).wrap());
                        }
                        ui.add_space(6.0);
                        ui.add(egui::Label::new(egui::RichText::new("The game closes by itself. Do not wait for the main menu.").weak()).wrap());
                        ui.add_space(26.0);
                        ui.horizontal(|ui| {
                            if ui.small_button("Choose the game folder").clicked() {
                                if let Some(dir) = rfd::FileDialog::new().set_title("Select the Rocket League folder").pick_folder() {
                                    if hebnix_sdk::process::is_game_root(&dir) {
                                        self.config.settings.rl_path = dir.to_string_lossy().into_owned();
                                    } else {
                                        state.problems.push(format!("{} has no TAGame\\CookedPCConsole folder.", dir.display()));
                                    }
                                }
                            }
                            skip = ui.small_button("Skip for now").clicked();
                        });
                        for problem in &state.problems {
                            ui.add(egui::Label::new(egui::RichText::new(problem).color(ui.visuals().error_fg_color)).wrap());
                        }
                    } else {
                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            ui.add(egui::Spinner::new().size(16.0));
                            ui.label(message.as_str());
                        });
                    }
                });
            });
        });
        if skip {
            ctx.data_mut(|d| d.insert_temp(egui::Id::new(SKIPPED), true));
            done = true;
        }
        if done {
            ctx.data_mut(|d| d.remove::<Setup>(id));
        } else {
            ctx.data_mut(|d| d.insert_temp(id, state));
        }
        done
    }
}
