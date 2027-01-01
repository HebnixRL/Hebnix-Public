use super::HebnixApp;
use crate::i18n::t;
use eframe::egui;
use hebnix_sdk::stats::{EventData, StatsEvent, TeamState, UpdateStateData};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum HomeTab {
    #[default]
    Dashboard,
    LiveMatch,
    Tracker,
}

struct MatchEvent {
    clock: Option<(i64, bool)>,
    message: String,
}

#[derive(Default)]
pub(super) struct HomeState {
    pub(super) tab: HomeTab,
    snapshot: Option<UpdateStateData>,
    updated: Option<Instant>,
    match_guid: Option<String>,
    clock: Option<(i64, bool)>,
    events: VecDeque<MatchEvent>,
    ended: bool,
}

impl HomeState {
    pub(super) fn clear_match(&mut self) {
        *self = Self {
            tab: self.tab,
            ..Self::default()
        };
    }

    pub(super) fn event(&mut self, event: &StatsEvent) {
        if event.event_type == "MatchDestroyed" {
            self.clear_match();
            return;
        }
        if event.event_type == "MatchCreated"
            || event
                .match_guid
                .as_ref()
                .is_some_and(|guid| self.match_guid.as_ref() != Some(guid))
        {
            self.clear_match();
        }
        if event.match_guid.is_some() {
            self.match_guid = event.match_guid.clone();
        }
        let message = match &event.data {
            EventData::UpdateState(state) => {
                self.clock = Some((state.game.time_seconds, state.game.overtime));
                self.snapshot = Some(state.clone());
                self.updated = Some(Instant::now());
                None
            }
            EventData::ClockUpdatedSeconds(clock) => {
                self.clock = Some((clock.time_seconds, clock.overtime));
                if let Some(state) = &mut self.snapshot {
                    state.game.time_seconds = clock.time_seconds;
                    state.game.overtime = clock.overtime;
                }
                None
            }
            EventData::GoalScored(goal) => Some(format!(
                "{} · {} · {:.0} km/h",
                t("home-goal"),
                goal.scorer.name,
                goal.goal_speed
            )),
            EventData::Statfeed(stat) => {
                Some(format!("{} · {}", stat.main_target.name, stat.stat_type))
            }
            EventData::MatchEnded(_) => {
                self.ended = true;
                Some(t("home-match-ended"))
            }
            EventData::Simple if event.event_type == "MatchStarted" => {
                Some(t("home-match-started"))
            }
            _ => None,
        };
        if let Some(message) = message {
            self.events.push_front(MatchEvent {
                clock: self.clock,
                message,
            });
            self.events.truncate(256);
        }
    }
}

pub(super) const TROUBLESHOOTING_URL: &str = "https://github.com/HebnixRL/Hebnix-Public/blob/main/docs/troubleshooting.md";

/// Up up down down left right left right B A shows the troubleshooting button
/// without an error, for testing it.
fn konami(ctx: &egui::Context) -> bool {
    crate::update::konami(ctx, "home_konami")
}

pub(super) fn open_troubleshooting() {
    if let Err(error) = open::that(TROUBLESHOOTING_URL) {
        tracing::warn!(%error, "could not open the troubleshooting guide");
    }
}

/// Until Rocket League runs once, Hebnix may not know where it is installed.
fn game_folder_unknown(rl_path: &str) -> bool {
    !hebnix_kit::recent::is_dir(&std::path::Path::new(rl_path).join("TAGame/CookedPCConsole"))
}

const OPEN_RL_NOTICE: &str = "Please open Rocket League while Hebnix is running";

fn troubleshooting_button(ui: &mut egui::Ui) {
    let button = egui::Button::new(egui::RichText::new("How to fix / Troubleshooting guide").color(egui::Color32::WHITE))
        .fill(egui::Color32::from_rgb(170, 50, 50));
    if ui.add(button).on_hover_text(TROUBLESHOOTING_URL).clicked() {
        open_troubleshooting();
    }
}

fn match_clock(clock: Option<(i64, bool)>) -> String {
    let Some((seconds, overtime)) = clock else {
        return "—:—".into();
    };
    let seconds = seconds.unsigned_abs();
    format!(
        "{}{}:{:02}",
        if overtime { "+" } else { "" },
        seconds / 60,
        seconds % 60
    )
}

fn team_colour(team: &TeamState) -> egui::Color32 {
    let raw = team.color_primary.trim().trim_start_matches('#');
    let raw = raw
        .strip_prefix("0x")
        .or_else(|| raw.strip_prefix("0X"))
        .unwrap_or(raw);
    if (raw.len() == 6 || raw.len() == 8) && raw.is_ascii() {
        if let Ok(rgb) = u32::from_str_radix(&raw[..6], 16) {
            return egui::Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8);
        }
    }
    if team.team_num == 0 {
        egui::Color32::from_rgb(40, 115, 210)
    } else {
        egui::Color32::from_rgb(225, 120, 30)
    }
}

fn readable_text(background: egui::Color32) -> egui::Color32 {
    let linear = |channel: u8| {
        let v = f32::from(channel) / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let luminance = 0.2126 * linear(background.r())
        + 0.7152 * linear(background.g())
        + 0.0722 * linear(background.b());
    if (luminance + 0.05) / 0.05 >= 1.05 / (luminance + 0.05) {
        egui::Color32::BLACK
    } else {
        egui::Color32::WHITE
    }
}

fn team_scoreboard(ui: &mut egui::Ui, state: &UpdateStateData, team: &TeamState) {
    let colour = team_colour(team);
    let text_colour = readable_text(colour);
    let name = if team.name.is_empty() {
        t(if team.team_num == 0 {
            "home-blue-team"
        } else {
            "home-orange-team"
        })
    } else {
        team.name.clone()
    };
    egui::Frame::new()
        .fill(egui::Color32::from_rgba_unmultiplied(
            colour.r(),
            colour.g(),
            colour.b(),
            210,
        ))
        .inner_margin(10)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(name)
                            .color(text_colour)
                            .size(22.0)
                            .strong(),
                    )
                    .wrap(),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        egui::RichText::new(team.score.to_string())
                            .color(text_colour)
                            .size(28.0)
                            .strong(),
                    );
                });
            });
        });
    let surface = ui.visuals().panel_fill;
    let mix = |a: u8, b: u8| (f32::from(a) * 0.14 + f32::from(b) * 0.86).round() as u8;
    let body = egui::Color32::from_rgb(
        mix(colour.r(), surface.r()),
        mix(colour.g(), surface.g()),
        mix(colour.b(), surface.b()),
    );
    let text_colour = readable_text(body);
    egui::Frame::new()
        .fill(egui::Color32::from_rgba_unmultiplied(
            body.r(),
            body.g(),
            body.b(),
            190,
        ))
        .inner_margin(10)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::ScrollArea::horizontal()
                .id_salt(("home_team_players", team.team_num))
                .show(ui, |ui| {
                    egui::Grid::new(("home_team_scoreboard", team.team_num))
                        .striped(false)
                        .spacing([14.0, 8.0])
                        .show(ui, |ui| {
                            for key in [
                                "home-player",
                                "home-score",
                                "home-goals",
                                "home-assists",
                                "home-saves",
                                "home-shots",
                            ] {
                                ui.label(egui::RichText::new(t(key)).color(text_colour).strong());
                            }
                            ui.end_row();
                            let mut players: Vec<_> = state
                                .players
                                .iter()
                                .filter(|p| p.team_num == team.team_num)
                                .collect();
                            players.sort_by_key(|p| std::cmp::Reverse(p.score));
                            for player in players {
                                ui.label(egui::RichText::new(&player.name).color(text_colour));
                                for value in [
                                    player.score,
                                    player.goals,
                                    player.assists,
                                    player.saves,
                                    player.shots,
                                ] {
                                    ui.label(
                                        egui::RichText::new(value.to_string()).color(text_colour),
                                    );
                                }
                                ui.end_row();
                            }
                        });
                });
        });
}

fn live_match(ui: &mut egui::Ui, home: &HomeState, connected: bool, running: bool) {
    let height = ui.available_height().max(0.0);
    let spacing = ui.spacing().item_spacing.x;
    let events_width = (ui.available_width() * 0.30)
        .clamp(170.0, 320.0)
        .min(ui.available_width() * 0.45);
    let scoreboard_width = (ui.available_width() - events_width - spacing).max(0.0);
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(
            egui::vec2(scoreboard_width, height),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_max_width(scoreboard_width);
                egui::ScrollArea::vertical()
                    .id_salt("home_live_scoreboard")
                    .max_height(height)
                    .auto_shrink([false, false])
                    .show(ui, |ui| crate::panel::followed(ui, |ui| {
                        ui.heading(t("home-live-match"));
                        if connected && let Some(state) = &home.snapshot {
                            ui.heading(match_clock(Some((
                                state.game.time_seconds,
                                state.game.overtime,
                            ))));
                            ui.label(crate::discord_presence::display_map_name(&state.game.arena));
                            if home.ended || state.game.has_winner {
                                ui.label(t("home-match-ended"));
                            }
                            if state.game.replay {
                                ui.label(t("home-replay"));
                            }
                            if let Some(updated) = home.updated
                                && updated.elapsed().as_secs() >= 5
                            {
                                ui.weak(format!(
                                    "{}: {}s",
                                    t("home-last-update"),
                                    updated.elapsed().as_secs()
                                ));
                            }
                            ui.add_space(8.0);
                            let mut teams: Vec<_> = state.game.teams.iter().collect();
                            teams.sort_by_key(|team| team.team_num);
                            for team in teams {
                                team_scoreboard(ui, state, team);
                                ui.add_space(10.0);
                            }
                            // Keep players visible while the API is still assembling team details.
                            let unassigned: Vec<_> = state
                                .players
                                .iter()
                                .filter(|p| {
                                    !state
                                        .game
                                        .teams
                                        .iter()
                                        .any(|team| team.team_num == p.team_num)
                                })
                                .collect();
                            if !unassigned.is_empty() {
                                ui.strong(t("home-spectator"));
                                for player in unassigned {
                                    ui.label(&player.name);
                                }
                            }
                        } else {
                            ui.label(t(if !running {
                                "home-launch-hint"
                            } else if !connected {
                                "home-api-hint"
                            } else {
                                "home-match-hint"
                            }));
                        }
                    }));
            },
        );
        ui.allocate_ui_with_layout(
            egui::vec2(events_width, height),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_max_width(events_width);
                ui.heading(t("home-events"));
                egui::ScrollArea::vertical()
                    .id_salt("home_match_events")
                    .max_height(ui.available_height().max(0.0))
                    .auto_shrink([false, false])
                    .show(ui, |ui| crate::panel::followed(ui, |ui| {
                        if !connected || home.events.is_empty() {
                            ui.label(t("home-no-events"));
                        } else {
                            for event in &home.events {
                                egui::Frame::group(ui.style()).show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.strong(match_clock(event.clock));
                                    ui.add(egui::Label::new(&event.message).wrap());
                                });
                            }
                        }
                    }));
            },
        );
    });
}

impl HebnixApp {
    pub(super) fn live_match_web_data(&self) -> serde_json::Value {
        use serde_json::json;
        let lite = crate::edition::is_lite();
        let running = self.last_rl_open;
        let connected = running && self.stats.connected();
        let game = self.home.snapshot.as_ref().filter(|_| connected).map(|state| {
            let mut teams: Vec<_> = state.game.teams.iter().collect();
            teams.sort_by_key(|team| team.team_num);
            let teams: Vec<_> = teams.into_iter().map(|team| {
                let colour = team_colour(team);
                let name = if team.name.is_empty() {
                    t(if team.team_num == 0 { "home-blue-team" } else { "home-orange-team" })
                } else {
                    team.name.clone()
                };
                let mut players: Vec<_> = state.players.iter().filter(|player| player.team_num == team.team_num).collect();
                players.sort_by_key(|player| std::cmp::Reverse(player.score));
                json!({
                    "name": name, "score": team.score,
                    "colour": format!("#{:02x}{:02x}{:02x}", colour.r(), colour.g(), colour.b()),
                    "players": players.iter().map(|p| {
                        json!([p.name, p.score, p.goals, p.assists, p.saves, p.shots])
                    }).collect::<Vec<_>>(),
                })
            }).collect();
            json!({
                "clock": match_clock(Some((state.game.time_seconds, state.game.overtime))),
                "arena": crate::discord_presence::display_map_name(&state.game.arena),
                "ended": (self.home.ended || state.game.has_winner).then(|| t("home-match-ended")),
                "replay": state.game.replay.then(|| t("home-replay")),
                "stale": self.home.updated.map(|time| time.elapsed().as_secs()).filter(|seconds| *seconds >= 5)
                    .map(|seconds| format!("{}: {seconds}s", t("home-last-update"))),
                "teams": teams,
                "spectators": state.players.iter().filter(|player| {
                    !state.game.teams.iter().any(|team| team.team_num == player.team_num)
                }).map(|player| &player.name).collect::<Vec<_>>(),
            })
        });
        let columns = [
            "home-player",
            "home-score",
            "home-goals",
            "home-assists",
            "home-saves",
            "home-shots",
        ].map(|key| t(key));
        json!({
            "dashboard": self.home.tab == HomeTab::Dashboard,
            "without_eac": self.config.rl_launch.without_eac,
            "no_eac_setup": no_eac_setup(&self.config.rl_launch).map(|setup| json!({
                "message": setup.message,
                "fields": setup.fields,
            })),
            "running": running,
            "connected": connected,
            "lite": crate::edition::is_lite(),
            "live_cosmetics": if lite { serde_json::json!({}) } else { crate::patcher::live_cosmetics::status_snapshot(self.config.settings.live_cosmetics_enabled) },
            "remove_on_close": self.config.settings.remove_patches_on_close,
            "notice_dismissed": self.config.settings.dismissed_close_game_notice,
            "features_busy": !lite && self.any_patch_busy(),
            "features": if lite { Vec::new() } else { self.installed_feature_snapshots() },
            "running_label": t(if running { "home-running" } else { "home-stopped" }),
            "connection_label": t(if connected { "home-connected" } else { "home-disconnected" }),
            "waiting": t(if !running { "home-launch-hint" } else if !connected { "home-api-hint" } else { "home-match-hint" }),
            "events_title": t("home-events"),
            "empty_events": t("home-no-events"),
            "spectator_label": t("home-spectator"),
            "columns": columns,
            "game": game,
            "events": self.home.events.iter().filter(|_| connected)
                .map(|event| json!({ "clock": match_clock(event.clock), "message": event.message }))
                .collect::<Vec<_>>(),
        })
    }

    /// Dashboard in the web version's look: a status card with large values, then a card with the primary action.
    fn modern_dashboard(&mut self, ui: &mut egui::Ui, connected: bool) {
        let green = egui::Color32::from_rgb(110, 220, 140);
        let visuals = ui.visuals().clone();
        let border = visuals.text_color().gamma_multiply(0.25);
        let card = egui::Frame::NONE
            .fill(visuals.faint_bg_color.gamma_multiply(0.6))
            .stroke(egui::Stroke::new(1.0, border))
            .corner_radius(10)
            .inner_margin(egui::Margin::symmetric(18, 14));
        let live = if crate::edition::is_lite() {
            serde_json::json!({})
        } else {
            crate::patcher::live_cosmetics::status_snapshot(self.config.settings.live_cosmetics_enabled)
        };
        let stat =|ui: &mut egui::Ui, label: &str, value: &str, colour: egui::Color32, tip: &str| {
            ui.vertical(|ui| {
                ui.label(egui::RichText::new(label).size(12.5).color(visuals.weak_text_color()));
                ui.add_space(1.0);
                ui.label(egui::RichText::new(value).size(18.0).strong().color(colour)).on_hover_text(tip);
            });
        };
        let weak = visuals.text_color();
        card.show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (running, running_colour) = (
                    t(if self.last_rl_open { "home-running" } else { "home-stopped" }),
                    if self.last_rl_open { green } else { weak },
                );
                stat(ui, "Rocket League", &running, running_colour, "");
                ui.add_space(28.0);
                ui.separator();
                ui.add_space(28.0);
                let (api, api_colour) = (
                    t(if connected { "home-connected" } else { "home-disconnected" }),
                    if connected { green } else { weak },
                );
                stat(ui, "Stats API", &api, api_colour, "");
                ui.add_space(28.0);
                ui.separator();
                ui.add_space(28.0);

            });
        });
        let test = konami(ui.ctx());
        if game_folder_unknown(&self.config.settings.rl_path) {
            ui.add_space(8.0);
            ui.label(egui::RichText::new(OPEN_RL_NOTICE).size(15.0).strong().color(egui::Color32::LIGHT_RED));
        } else if test || live["label"] == "Error" {
            ui.add_space(8.0);
            troubleshooting_button(ui);
        }
        ui.add_space(12.0);
        let running = self.last_rl_open;
        let accent = visuals.hyperlink_color;
        let bright = (u32::from(accent.r()) * 3 + u32::from(accent.g()) * 6 + u32::from(accent.b())) / 10 > 150;
        let ink = if bright { egui::Color32::from_rgb(16, 18, 28) } else { egui::Color32::WHITE };
        let mut start = false;
        let progress = self.onboarding_progress();
        card.show(ui, |ui| {
            ui.set_width(ui.available_width());
            let label = egui::RichText::new(if running { "Stop Rocket League  ■" } else { "Start Rocket League  ▶" }).size(15.0).color(ink);
            let button = egui::Button::new(label).fill(accent).stroke(egui::Stroke::NONE)
                .corner_radius(6).min_size(egui::vec2(0.0, 38.0));
            ui.horizontal_wrapped(|ui| {
                start = ui.add(button).clicked();
                if ui.checkbox(&mut self.config.rl_launch.without_eac, "Launch without EAC").changed() { self.save_config(); }
                if let Some(progress) = progress { super::onboarding::install_bar(ui, progress); }
            });
            no_eac_setup_hint(ui, &self.config.rl_launch);
        });
        if start {
            self.execute_action_button_action(if running {
                crate::config::ActionButtonAction::CloseRocketLeague
            } else {
                crate::config::ActionButtonAction::StartRocketLeague
            }, ui.ctx());
        }
    }

    pub(super) fn dashboard_feature_busy(&self, key: &str) -> bool {
        match key {
            "live_cosmetics" => crate::patcher::live_cosmetics::busy(),
            "feature_profile" => self.profile_pictures.feature_busy(),
            "feature_workshop" => self.workshop.feature_busy(),
            "feature_replays" => self.replay_history_patch.busy(),
            _ => false,
        }
    }

    fn installed_feature_snapshots(&self) -> Vec<serde_json::Value> {
        use serde_json::json;
        let live = crate::patcher::live_cosmetics::status_snapshot(self.config.settings.live_cosmetics_enabled);
        [
            ("live_cosmetics", "Live Cosmetics", "Item spawning, live colours and cosmetic controls.", live["label"] == "Installed"),
            ("feature_profile", "Profile Pictures", "Custom player avatars in Rocket League.", self.profile_pictures.feature_enabled()),
            ("feature_workshop", "Workshop Maps", "Access installed maps from the in-game Workshop menu.", self.workshop.feature_enabled()),
            ("feature_replays", "Replay Saving", "Save match replays for your replay library.", self.replay_history_patch.enabled()),
        ].into_iter().map(|(key, name, description, enabled)| {
            let operation = self.dashboard_feature_operation.as_ref().filter(|(target, _)| target == key && self.dashboard_feature_busy(key));
            let phase = if key == "live_cosmetics" { live["label"].as_str().unwrap_or("Not installed") }
                else if let Some((_, installing)) = operation { if *installing { "Installing" } else { "Uninstalling" } }
                else if enabled { "Installed" } else { "Not installed" };
            let progress = if key == "live_cosmetics" {
                crate::patcher::live_cosmetics::progress_bar()
            } else if operation.is_some() {
                Some(crate::patcher::job_progress::current().unwrap_or((0.05, phase.to_owned())))
            } else { None };
            // the game can still hold an older Workshop menu build than this Hebnix ships
            let note = if key == "feature_workshop" && enabled && self.workshop.feature_outdated() {
                "Update needed: Update Workshop patch"
            } else { "" };
            json!({"key": key, "name": name, "note": note, "description": description, "enabled": enabled,
                "phase": phase, "progress": progress.as_ref().map(|(fraction, _)| fraction.clamp(0.0, 1.0)),
                "progress_detail": progress.map(|(_, text)| text)})
        }).collect()
    }

    fn installed_features(&mut self, ui: &mut egui::Ui) {
        if self.dashboard_feature_operation.as_ref().is_some_and(|(key, _)| !self.dashboard_feature_busy(key)) {
            self.dashboard_feature_operation = None;
        }
        ui.add_space(16.0);
        let data = self.live_match_web_data();
        egui::Frame::group(ui.style()).inner_margin(16).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.heading("Installed Features");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let checkbox = ui.checkbox(&mut self.config.settings.remove_patches_on_close, "Remove on close")
                        .on_hover_text("Remove session patches when Hebnix closes. Turn off to keep them installed.");
                    if checkbox.changed() { self.save_config(); }
                });
            });
            ui.label(egui::RichText::new("Manage the features installed in Rocket League.").weak());
            ui.add_space(12.0);
            if self.last_rl_open && !self.config.settings.dismissed_close_game_notice {
                let amber = egui::Color32::from_rgb(255, 190, 0);
                egui::Frame::new()
                    .fill(amber.gamma_multiply(0.15))
                    .stroke(egui::Stroke::new(1.0, amber))
                    .corner_radius(4.0)
                    .inner_margin(egui::Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.colored_label(amber, "Close Rocket League to install or uninstall features.");
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.small_button("✕").on_hover_text("Don't show this again").clicked() {
                                    self.config.settings.dismissed_close_game_notice = true;
                                    self.save_config();
                                }
                            });
                        });
                    });
                ui.add_space(6.0);
            }
            for feature in data["features"].as_array().into_iter().flatten() {
                ui.separator();
                ui.add_space(6.0);
                ui.columns(3, |columns| {
                    let enabled = feature["enabled"].as_bool().unwrap_or(false);
                    columns[0].horizontal(|ui| {
                        ui.strong(feature["name"].as_str().unwrap_or_default());
                        ui.label(egui::RichText::new(feature["note"].as_str().unwrap_or_default()).weak());
                    });
                    columns[0].label(egui::RichText::new(feature["description"].as_str().unwrap_or_default()).weak());
                    if let Some(fraction) = feature["progress"].as_f64() {
                        columns[1].add(egui::ProgressBar::new(fraction as f32).show_percentage())
                            .on_hover_text(feature["progress_detail"].as_str().unwrap_or_default());
                    }
                    // a bare right_to_left layout claims all remaining height and blows the row up
                    let size = egui::vec2(columns[2].available_width(), 30.0);
                    columns[2].allocate_ui_with_layout(size, egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let available = !self.last_rl_open && !self.any_patch_busy();
                        let button = if enabled {
                            let red = egui::Color32::from_rgb(200, 60, 70);
                            egui::Button::new(egui::RichText::new("Uninstall").color(red)).fill(egui::Color32::TRANSPARENT).stroke(egui::Stroke::new(1.0, red))
                        } else { egui::Button::new("Install") };
                        if ui.add_enabled(available, button.min_size(egui::vec2(90.0, 30.0))).clicked() {
                            self.web_appearance_action(feature["key"].as_str().unwrap_or_default(), serde_json::json!(!enabled), ui.ctx());
                        }
                        let phase = egui::RichText::new(feature["phase"].as_str().unwrap_or(if enabled { "Installed" } else { "Not installed" }));
                        ui.label(if enabled { phase.color(egui::Color32::from_rgb(60, 180, 110)) } else { phase });
                    });
                });
                if feature["key"] == "live_cosmetics" {
                    let status = data["live_cosmetics"]["detail"].as_str().unwrap_or_default();
                    if status.starts_with("Error:") { ui.colored_label(egui::Color32::LIGHT_RED, status); }
                }
                ui.add_space(6.0);
            }
        });
    }

    pub(super) fn render_home(&mut self, ui: &mut egui::Ui, modern_navigation: bool) {
        let connected = self.last_rl_open && self.stats.connected();
        ui.ctx().request_repaint_after(Duration::from_millis(250));
        if !modern_navigation && crate::theme::presentation(ui.ctx()).is_none_or(|theme| theme.layout.show_page_heading) {
            ui.heading(t("home-title"));
            ui.add_space(8.0);
        }
        if !modern_navigation {
            ui.horizontal_wrapped(|ui| {
                for (tab, key) in [
                    (HomeTab::Dashboard, "home-dashboard"),
                    (HomeTab::LiveMatch, "home-live-match"),
                    (HomeTab::Tracker, "home-tracker"),
                ] {
                    ui.selectable_value(&mut self.home.tab, tab, t(key));
                }
            });
            ui.separator();
        }
        if self.home.tab == HomeTab::Dashboard {
            // the dashboard's cards run past short windows; Live match and Tracker scroll their own lists
            egui::ScrollArea::vertical().id_salt("home_dashboard").auto_shrink([false, false])
                .show(ui, |ui| self.home_page(ui, modern_navigation, connected));
        } else {
            self.home_page(ui, modern_navigation, connected);
        }
    }

    fn home_page(&mut self, ui: &mut egui::Ui, modern_navigation: bool, connected: bool) {
        let lite = crate::edition::is_lite();
        match self.home.tab {
            HomeTab::Dashboard if modern_navigation => self.modern_dashboard(ui, connected),
            HomeTab::Dashboard => {
                let green = if ui.visuals().dark_mode {
                    egui::Color32::LIGHT_GREEN
                } else {
                    egui::Color32::from_rgb(0, 120, 50)
                };
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.strong("Rocket League");
                        ui.colored_label(
                            if self.last_rl_open {
                                green
                            } else {
                                ui.visuals().weak_text_color()
                            },
                            t(if self.last_rl_open {
                                "home-running"
                            } else {
                                "home-stopped"
                            }),
                        );
                        ui.separator();
                        ui.strong("Stats API");
                        ui.colored_label(
                            if connected {
                                green
                            } else {
                                ui.visuals().weak_text_color()
                            },
                            t(if connected {
                                "home-connected"
                            } else {
                                "home-disconnected"
                            }),
                        );
                        if !lite {
                            ui.separator();
                            ui.strong("Live Cosmetics");
                            let live = crate::patcher::live_cosmetics::status_snapshot(self.config.settings.live_cosmetics_enabled);
                            let colour = match live["colour"].as_str() {
                                Some("success") => green,
                                Some("danger") => egui::Color32::LIGHT_RED,
                                _ => egui::Color32::YELLOW,
                            };
                            ui.colored_label(colour, live["label"].as_str().unwrap_or("Installing"))
                                .on_hover_text(live["detail"].as_str().unwrap_or_default());
                        }
                    });
                    if !lite && let Some((fraction, text)) = crate::patcher::live_cosmetics::progress_bar() {
                        ui.add(egui::ProgressBar::new(fraction).desired_width(110.0).desired_height(6.0).corner_radius(3))
                            .on_hover_text(text);
                    }
                });
                ui.add_space(8.0);
                let test = konami(ui.ctx());
                if game_folder_unknown(&self.config.settings.rl_path) {
                    ui.colored_label(egui::Color32::LIGHT_RED, egui::RichText::new(OPEN_RL_NOTICE).strong());
                    ui.add_space(8.0);
                } else if test || (!lite && crate::patcher::live_cosmetics::status_snapshot(self.config.settings.live_cosmetics_enabled)["label"] == "Error") {
                    troubleshooting_button(ui);
                    ui.add_space(8.0);
                }
                let running = self.last_rl_open;
                let mut start = false;
                let progress = self.onboarding_progress();
                ui.horizontal_wrapped(|ui| {
                    start = ui.button(if running { "Stop Rocket League  ■" } else { "Start Rocket League  ▶" }).clicked();
                    if ui.checkbox(&mut self.config.rl_launch.without_eac, "Launch without EAC").changed() { self.save_config(); }
                    if let Some(progress) = progress { super::onboarding::install_bar(ui, progress); }
                });
                no_eac_setup_hint(ui, &self.config.rl_launch);
                if start {
                    self.execute_action_button_action(if running {
                        crate::config::ActionButtonAction::CloseRocketLeague
                    } else {
                        crate::config::ActionButtonAction::StartRocketLeague
                    }, ui.ctx());
                }
            }
            HomeTab::LiveMatch => live_match(ui, &self.home, connected, self.last_rl_open),
            HomeTab::Tracker if modern_navigation => self.home_tracker.show_modern(ui),
            HomeTab::Tracker => self.home_tracker.show(ui),
        }
        if self.home.tab == HomeTab::Dashboard && !lite { self.installed_features(ui); }
    }
}

/// Cached one-time setup for a non-Steam shortcut whose "Launch without EAC"
/// tickbox still needs the wrapper; reading shortcuts.vdf every frame would
/// be wasteful.
fn no_eac_setup(cfg: &crate::config::RlLaunchCfg) -> Option<crate::rl_launch_setup::NoEacSetup> {
    if !cfg.without_eac || cfg.mode != crate::config::RlLaunchMode::SteamShortcut {
        return None;
    }
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<
        Mutex<(std::time::Instant, String, Option<crate::rl_launch_setup::NoEacSetup>)>,
    > = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new((std::time::Instant::now(), String::new(), None)));
    let mut cached = cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if cached.1 == cfg.steam_id && cached.0.elapsed() < std::time::Duration::from_secs(2) {
        return cached.2.clone();
    }
    let setup = match crate::rl_launch::missing_no_eac_setup(cfg) {
        Ok(setup) => setup,
        Err(error) => {
            tracing::warn!(%error, "no-EAC setup check failed");
            None
        }
    };
    *cached = (
        std::time::Instant::now(),
        cfg.steam_id.clone(),
        setup.clone(),
    );
    setup
}

/// A non-Steam shortcut only gets -noeac through a wrapper, set up once in
/// the shortcut's Steam Properties. Shown until the user has.
fn no_eac_setup_hint(ui: &mut egui::Ui, cfg: &crate::config::RlLaunchCfg) {
    let Some(setup) = no_eac_setup(cfg) else {
        return;
    };
    ui.add_space(6.0);
    ui.label(setup.message);
    for (label, value) in &setup.fields {
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(label).strong());
            ui.monospace(value);
            if ui.button("Copy").clicked() {
                ui.ctx().copy_text(value.clone());
            }
        });
    }
}
