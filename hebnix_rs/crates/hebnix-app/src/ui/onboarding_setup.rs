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
                let saved = PathBuf::from(&self.config.settings.rl_path);
                let found = Some(saved).filter(|p| hebnix_sdk::process::is_game_root(p))
                    .or_else(|| hebnix_sdk::process::find_rocket_league().map(|i| i.root_dir).filter(|p| hebnix_sdk::process::is_game_root(p)))
                    // HEBNIX_SETUP_NO_SCAN: test switch to see the "open the game" screen
                    .or_else(|| std::env::var_os("HEBNIX_SETUP_NO_SCAN").is_none().then(hebnix_sdk::process::find_installed_game).flatten());
                if let Some(root) = found {
                    log_paths(&root);
                    self.auto_resolve_paths(&root.to_string_lossy());
                    state.root = Some(root);
                    state.phase = Phase::Close { asked: None };
                    ctx.request_repaint();
                } else {
                                        ctx.request_repaint_after(Duration::from_secs(1));
                }
            }
            Phase::Close { asked } => {
                message = "Closing Rocket League...".into();
                // uncached: the cached check lags up to a second behind a game that just started
                if !hebnix_sdk::process::detector::rocket_league_running_checked().unwrap_or(true) {
                    state.phase = Phase::Review;
                    ctx.request_repaint();
                } else {
                    // kill straight away, even while the anticheat is still starting, and
                    // again every 2 s in case the launcher respawns the process
                    let due = asked.is_none_or(|(_, tried)| tried.elapsed() > Duration::from_secs(2));
                    let started = asked.map_or_else(Instant::now, |(started, _)| started);
                    let mut tried = asked.map_or_else(Instant::now, |(_, tried)| tried);
                    if due {
                        tried = Instant::now();
                        if let Err(error) = hebnix_sdk::process::force_close_rocket_league() {
                            tracing::warn!("[Setup] force close failed: {error}");
                            // probably denied: the shared helper offers an administrator retry
                            if let Err(error) = crate::winutil::kill_rocket_league() {
                                tracing::warn!("[Setup] could not close Rocket League: {error}");
                            }
                        }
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
            ui.vertical_centered(|ui| {
                ui.set_max_width(720.0);
                ui.add_space(40.0);
                ui.heading(egui::RichText::new("Set up Rocket League").size(26.0).strong());
                ui.add_space(16.0);
                if report {
                    for problem in &state.problems {
                        ui.colored_label(ui.visuals().error_fg_color, problem);
                    }
                    ui.add_space(12.0);
                    done = ui.button("Continue").clicked();
                } else if matches!(state.phase, Phase::Locate) {
                    let accent = ui.visuals().selection.bg_fill;
                    egui::Frame::new()
                        .fill(accent.gamma_multiply(0.25))
                        .stroke(egui::Stroke::new(2.0, accent))
                        .corner_radius(10)
                        .inner_margin(24)
                        .show(ui, |ui| {
                            ui.vertical_centered(|ui| {
                                ui.label(egui::RichText::new("Open Rocket League now").size(32.0).strong());
                                ui.add_space(6.0);
                                ui.label(egui::RichText::new("Hebnix could not find the game on its own. Start it yourself and Hebnix does the rest.").size(16.0));
                                ui.add_space(14.0);
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    ui.add(egui::Spinner::new());
                                    ui.label(egui::RichText::new("Waiting for Rocket League to start...").size(16.0).strong());
                                });
                            });
                        });
                    ui.add_space(16.0);
                    for (number, step) in [
                        "Launch Rocket League from Steam or Epic.",
                        "Wait until you reach the main menu.",
                        "Hebnix notes where the game is, closes it, sets the Stats API and installs your features. Nothing else to click.",
                    ].iter().enumerate() {
                        ui.add(egui::Label::new(egui::RichText::new(format!("{}.  {step}", number + 1)).size(15.0)).wrap());
                        ui.add_space(4.0);
                    }
                    ui.add_space(24.0);
                    ui.separator();
                    ui.add_space(8.0);
                    ui.label(egui::RichText::new("Cannot start the game, or it is installed somewhere unusual?").weak());
                    ui.horizontal(|ui| {
                        if ui.small_button("Choose the Rocket League folder").clicked() {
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
                        ui.colored_label(ui.visuals().error_fg_color, problem);
                    }
                } else {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new());
                        ui.label(egui::RichText::new(message.as_str()).size(16.0));
                    });
                }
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
