//! First start: pick Wry, Modern or Legacy, then which features to install.

use super::HebnixApp;
use eframe::egui;

/// id, title, description, on by default.
const FEATURES: &[(&str, &str, &str, bool)] = &[
    ("live_cosmetics", "Live Cosmetics", "Item spawning, live colours and cosmetic controls. The game mods below need it.", true),
    ("feature_profile", "Native Profile Pictures", "Custom player avatars in Rocket League.", true),
    ("feature_workshop", "Workshop Maps menu in game", "Access installed maps from the in-game Workshop menu.", true),
    ("chat-test", "Extended Plugins", "Lets plugins send chat messages, popups and notices and start matchmaking. Settings: Match Tools > Chat.", true),
    ("chat-export", "Chat export", "Saves the chat you see in matches for plugins to read.", true),
    ("instant-suite", "Instant Suite", "Requeue, go to freeplay or the menu when a match ends. It does nothing until you pick an action in Game Mods > Instant Suite.", true),
    ("feature_replays", "Auto replay saving", "Save match replays for your replay library. Off by default.", false),
    ("menu-access", "Menu access in game", "Open Private Match, LAN and other main-menu cards from freeplay and training.", true),
    ("font-glyphs", "All-language font", "Shows every language's characters in menus and chat.", true),
    ("lan-commands", "LAN chat commands", "Host a LAN match and use !map and !kick in chat.", true),
    ("chat-paste", "Chat paste", "Paste text into the match chat box with Ctrl+V.", true),
    ("freeplay-checkpoint", "Freeplay checkpoint", "Save, load and rewind your car and the ball in offline freeplay. Change the keys in Game Mods > Freeplay.", true),
    ("hebnix-settings", "Hebnix Settings in game", "HEBNIX SETTINGS in the main menu and the pause menu: plugins and Hebnix options without leaving the game.", true),
];
/// Group title and the index of its first feature.
const GROUPS: &[(&str, usize)] = &[("Core", 0), ("Plugins", 3), ("Quality of life", 6)];
const STAGE: &str = "onboarding_stage";
const EDITION: &str = "onboarding_edition";
/// Set when the intro was reopened, not shown on a first start.
const REPLAY: &str = "onboarding_replay";

/// What each edition is, in the words of the first screen.
const EDITIONS: [(&str, &str, &[&str]); 2] = [
    ("Hebnix", "The full suite", &[
        "Item spawning",
        "Game patches",
        "Swapping: items, balls, decals and boost meters",
        "Workshop maps and the in-game menus",
        "Replay saving and freeplay tools",
        "Plugins",
    ]),
    ("Hebnix Lite", "Purely just plugins", &[
        "Plugins and their overlays",
        "Live match data",
        "No patching: Rocket League's files are never changed",
        "Switch to the full suite any time in Settings > System",
    ]),
];

/// First screen: Hebnix or Hebnix Lite. Returns true on Next.
fn render_onboarding_edition(ui: &mut egui::Ui, lite: &mut bool) -> bool {
    let mut next = false;
    egui::CentralPanel::default().show(ui, |ui| {
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let available = ui.available_width();
            let width = (available - 32.0).min(980.0).max(280.0).min(available);
            ui.add_space(28.0);
            ui.horizontal(|ui| {
                ui.add_space(((available - width) / 2.0).max(0.0));
                ui.vertical(|ui| {
                    ui.set_width(width);
                    ui.vertical_centered(|ui| {
                        ui.heading(egui::RichText::new("Pick an edition").size(26.0).strong());
                        ui.label(egui::RichText::new("You can switch later in Settings > System.").weak());
                    });
                    ui.add_space(20.0);
                    let card = |ui: &mut egui::Ui, selected: bool, (title, tagline, points): (&str, &str, &[&str])| -> bool {
                        let visuals = ui.visuals();
                        let stroke = if selected {
                            egui::Stroke::new(2.0, visuals.selection.bg_fill)
                        } else {
                            egui::Stroke::new(1.0, visuals.widgets.noninteractive.bg_stroke.color)
                        };
                        let inner = (ui.available_width() - 28.0).max(1.0);
                        egui::Frame::new()
                            .fill(visuals.faint_bg_color)
                            .stroke(stroke)
                            .corner_radius(10)
                            .inner_margin(14)
                            .show(ui, |ui| {
                                ui.set_width(inner);
                                ui.set_min_height(190.0);
                                ui.add(egui::RadioButton::new(selected, egui::RichText::new(title).size(20.0).strong()));
                                ui.label(egui::RichText::new(tagline).strong());
                                ui.add_space(8.0);
                                for point in points {
                                    ui.add(egui::Label::new(format!("•  {point}")).wrap());
                                }
                            })
                            .response
                            .interact(egui::Sense::click())
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                    };
                    let stacked = width < 700.0;
                    if stacked {
                        if card(ui, !*lite, EDITIONS[0]) { *lite = false; }
                        ui.add_space(14.0);
                        if card(ui, *lite, EDITIONS[1]) { *lite = true; }
                    } else {
                        ui.columns(2, |columns| {
                            if card(&mut columns[0], !*lite, EDITIONS[0]) { *lite = false; }
                            if card(&mut columns[1], *lite, EDITIONS[1]) { *lite = true; }
                        });
                    }
                    ui.add_space(22.0);
                    ui.vertical_centered(|ui| {
                        let button = egui::Button::new(egui::RichText::new("Next").size(16.0))
                            .fill(ui.visuals().selection.bg_fill)
                            .min_size(egui::vec2(160.0, 36.0));
                        next = ui.add(button).clicked();
                    });
                    ui.add_space(28.0);
                });
            });
        });
    });
    next
}
const PICKS: &str = "onboarding_picks";
const UPLOAD: &str = "onboarding_upload";

/// Features that install without Live Cosmetics; the rest are game mods that need it.
fn standalone(id: &str) -> bool {
    // freeplay-checkpoint falls back to its default keys without Live Cosmetics
    matches!(id, "live_cosmetics" | "feature_profile" | "feature_workshop" | "feature_replays" | "freeplay-checkpoint")
}

impl HebnixApp {
    /// Fills the window with the intro. Returns false once it has been answered.
    pub(super) fn render_onboarding(&mut self, ui: &mut egui::Ui) -> bool {
        if self.config.settings.onboarded && self.config.settings.edition_chosen {
            return false;
        }
        // an install set up before there were editions is only asked for the edition
        let edition_only = self.config.settings.onboarded;
        let ctx = ui.ctx().clone();
        let horizontal_id = egui::Id::new("onboarding_horizontal");
        let mut horizontal = ctx.data_mut(|d| d.get_temp::<u8>(horizontal_id).unwrap_or(1));
        let stage_id = egui::Id::new(STAGE);
        let mut stage = ctx.data_mut(|d| d.get_temp::<u8>(stage_id).unwrap_or(0));
        let edition_id = egui::Id::new(EDITION);
        let mut lite = ctx.data_mut(|d| d.get_temp::<bool>(edition_id).unwrap_or(false));
        let mut done = false;
        let mut next = false;
        let mut back = false;
        if stage == 0 {
            next = render_onboarding_edition(ui, &mut lite);
            ctx.data_mut(|d| d.insert_temp(edition_id, lite));
        } else if stage == 3 {
            // only reached on Windows: the features screen skips it elsewhere
            #[cfg(windows)]
            {
                done = self.render_onboarding_setup(ui);
            }
            #[cfg(not(windows))]
            {
                done = true;
            }
        } else if stage == 2 {
            done = self.render_onboarding_features(ui, &mut stage);
            // the game is closed and set up before the picks install
            #[cfg(windows)]
            if done {
                done = false;
                stage = 3;
                ctx.request_repaint();
            }
            ctx.data_mut(|d| d.insert_temp(stage_id, stage));
        } else {
            egui::CentralPanel::default().show(ui, |ui| {
                egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    let available = ui.available_size();
                    let spacing = 16.0;
                    // Use the full window for larger previews. Scroll on short windows
                    // rather than shrinking all three screenshots to fit vertically.
                    let width = (available.x - 32.0).min(1440.0).max(280.0).min(available.x);
                    let stacked = width < 900.0;
                    ui.add_space(28.0);
                    ui.horizontal(|ui| {
                        ui.add_space(((available.x - width) / 2.0).max(0.0));
                        ui.vertical(|ui| {
                            ui.set_width(width);
                            ui.vertical_centered(|ui| {
                                ui.heading(egui::RichText::new("Pick a layout").size(26.0).strong());
                                ui.label(egui::RichText::new("You can switch later in Settings > Appearance.").weak());
                            });
                            ui.add_space(20.0);
                            let cards = [
                                (0, "Wry", "Web interface with a sidebar and theme fonts. Uses more RAM.",
                                    egui::include_image!("../../assets/onboarding/wry.png")),
                                (1, "Modern", "Sidebar on the left. Menus fold open under each section. Uses less RAM than Wry.",
                                    egui::include_image!("../../assets/onboarding/modern.jpg")),
                                (2, "Legacy", "Tabs across the top, leaving more room for each page.",
                                    egui::include_image!("../../assets/onboarding/horizontal.jpg")),
                            ];
                            let mut card = |ui: &mut egui::Ui, (value, title, about, image): (u8, &str, &str, egui::ImageSource<'static>)| {
                                let selected = horizontal == value;
                                let visuals = ui.visuals();
                                let stroke = if selected {
                                    egui::Stroke::new(2.0, visuals.selection.bg_fill)
                                } else {
                                    egui::Stroke::new(1.0, visuals.widgets.noninteractive.bg_stroke.color)
                                };
                                let inner = (ui.available_width() - 28.0).max(1.0);
                                let response = egui::Frame::new()
                                    .fill(visuals.faint_bg_color)
                                    .stroke(stroke)
                                    .corner_radius(10)
                                    .inner_margin(12)
                                    .show(ui, |ui| {
                                        ui.vertical(|ui| {
                                            ui.set_width(inner);
                                            ui.add_sized([inner, inner * 0.6], egui::Image::new(image).fit_to_exact_size(egui::vec2(inner, inner * 0.6)).corner_radius(6));
                                            ui.add_space(8.0);
                                            if ui.add(egui::RadioButton::new(selected, egui::RichText::new(title).size(17.0).strong())).clicked() {
                                                horizontal = value;
                                            }
                                            ui.add(egui::Label::new(egui::RichText::new(about).weak()).wrap());
                                        });
                                    })
                                    .response
                                    .interact(egui::Sense::click())
                                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                                if response.clicked() {
                                    horizontal = value;
                                }
                            };
                            if stacked {
                                for c in cards {
                                    card(ui, c);
                                    ui.add_space(spacing);
                                }
                            } else {
                                let [a, b, c] = cards;
                                ui.columns(3, |columns| {
                                    card(&mut columns[0], a);
                                    card(&mut columns[1], b);
                                    card(&mut columns[2], c);
                                });
                            }
                            ui.add_space(18.0);
                            ui.vertical_centered(|ui| {
                                ui.add(egui::Label::new("Don't like how it looks? Change the font or install a theme in Settings > Appearance.").wrap());
                                ui.add_space(4.0);
                                ui.add(egui::Label::new(egui::RichText::new(format!(
                                    "Press {} to hide or show Hebnix. Minimizing sends it to the system tray.",
                                    self.config.settings.hotkey.to_uppercase()
                                )).weak()).wrap());
                                ui.add_space(10.0);
                                ui.checkbox(&mut self.config.settings.cat_follows_mouse, "Cat follows mouse (real)");
                                ui.add_space(18.0);
                                ui.horizontal(|ui| {
                                    if ui.add(egui::Button::new("Back").min_size(egui::vec2(100.0, 36.0))).clicked() {
                                        back = true;
                                    }
                                    let label = if lite { "Finish" } else { "Next" };
                                    let button = egui::Button::new(egui::RichText::new(label).size(16.0))
                                        .fill(ui.visuals().selection.bg_fill)
                                        .min_size(egui::vec2(160.0, 36.0));
                                    next = ui.add(button).clicked();
                                });
                            });
                            ui.add_space(28.0);
                        });
                    });
                });
            });
        }
        ctx.data_mut(|d| d.insert_temp(horizontal_id, horizontal));
        if back && stage == 1 {
            ctx.data_mut(|d| d.insert_temp(stage_id, 0u8));
            ctx.request_repaint();
        }
        if next {
            // Lite has no features to pick, so the layout screen is its last
            if edition_only || (stage == 1 && lite) {
                done = true;
            } else {
                ctx.data_mut(|d| d.insert_temp(stage_id, stage + 1));
                ctx.request_repaint();
            }
        }
        if done {
            if !edition_only {
                #[cfg(windows)]
                self.switch_interface(horizontal == 2, horizontal == 0);
                #[cfg(not(windows))]
                {
                    self.config.settings.legacy_ui = horizontal == 2;
                }
            }
            self.config.settings.edition_chosen = true;
            self.config.settings.onboarded = true;
            self.config.settings.interface_choice_version = 1;
            if lite {
                self.onboarding_queue.clear();
                self.onboarding_picked.clear();
                // a replayed intro can leave features in the game: take them out first
                let replay = ctx.data_mut(|d| d.get_temp::<bool>(egui::Id::new(REPLAY)).unwrap_or(false));
                if crate::edition::is_lite() || (!replay && !edition_only) {
                    self.apply_edition(crate::edition::Edition::Lite, &ctx);
                } else {
                    self.request_edition(crate::edition::Edition::Lite, &ctx);
                }
            } else {
                self.apply_edition(crate::edition::Edition::Full, &ctx);
                let skipped = ctx.data_mut(|d| d.remove_temp::<bool>(egui::Id::new("onboarding_setup_skipped"))).unwrap_or(false);
                if !edition_only && !skipped {
                    self.queue_onboarding_features(&ctx);
                }
            }
            self.save_config();
            ctx.data_mut(|d| {
                d.insert_temp(stage_id, 0u8);
                d.remove::<bool>(edition_id);
                d.remove::<bool>(egui::Id::new(REPLAY));
            });
            ctx.request_repaint();
        }
        true
    }

    /// The second screen. Returns true once the user presses Continue.
    fn render_onboarding_features(&mut self, ui: &mut egui::Ui, stage: &mut u8) -> bool {
        let ctx = ui.ctx().clone();
        let picks_id = egui::Id::new(PICKS);
        let upload_id = egui::Id::new(UPLOAD);
        let mut picks = ctx.data_mut(|d| d.get_temp::<Vec<bool>>(picks_id))
            .filter(|picks| picks.len() == FEATURES.len())
            .unwrap_or_else(|| FEATURES.iter().map(|f| f.3).collect());
        let mut upload = ctx.data_mut(|d| d.get_temp::<bool>(upload_id).unwrap_or(false));
        let mut done = false;
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.set_max_width(920.0);
                    ui.add_space(28.0);
                    ui.heading(egui::RichText::new("Pick your features").size(26.0).strong());
                    ui.label(egui::RichText::new("These patch Rocket League's files. Every one can be switched off later in Settings and on the Dashboard.").weak());
                    ui.add_space(16.0);
                    for (group, (title, start)) in GROUPS.iter().enumerate() {
                        let end = GROUPS.get(group + 1).map_or(FEATURES.len(), |next| next.1);
                        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                            ui.strong(*title);
                            ui.add_space(4.0);
                            let col_w = (ui.available_width() - 10.0) / 2.0;
                            let indices: Vec<usize> = (*start..end).collect();
                            for (row, pair) in indices.chunks(2).enumerate() {
                                // both cards take the taller one's height, measured last frame
                                let height_id = egui::Id::new(("onboarding_row", group, row));
                                let height = ctx.data_mut(|d| d.get_temp::<f32>(height_id)).unwrap_or(0.0);
                                let mut tallest = 0.0f32;
                                ui.horizontal_top(|ui| {
                                    ui.spacing_mut().item_spacing.x = 10.0;
                                    for &index in pair {
                                        let (id, name, about, _) = FEATURES[index];
                                        let allowed = standalone(id) || picks[0];
                                        let mut on = picks[index] && allowed;
                                        let (toggled, natural) = feature_card(ui, id, name, about, &mut on, allowed, col_w, height, feature_icon(id));
                                        if toggled {
                                            picks[index] = on;
                                        }
                                        tallest = tallest.max(natural);
                                    }
                                });
                                if tallest != height {
                                    ctx.data_mut(|d| d.insert_temp(height_id, tallest));
                                    ctx.request_repaint();
                                }
                                ui.add_space(10.0);
                            }
                            if (*start..end).any(|i| FEATURES[i].0 == "feature_replays") {
                                ui.add_enabled_ui(picks[6], |ui| {
                                    ui.checkbox(&mut upload, "Also upload replays automatically (set the service in Settings)")
                                });
                            }
                            ui.add_space(10.0);
                        });
                    }
                    ui.label(egui::RichText::new("Goal explosion size stays at the game default until you change it in Cosmetics > Visual patches > Goal explosion scale. Forfeit, Celebration and Bots in Freeplay need a key bound in Game Mods.").weak());
                    ui.add_space(12.0);
                    ui.label(if hebnix_sdk::process::is_rocket_league_running() {
                        "Rocket League is open: your picks will install once you close it."
                    } else {
                        "Your picks install as soon as you continue."
                    });
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        if ui.add(egui::Button::new("Back").min_size(egui::vec2(100.0, 36.0))).clicked() {
                            *stage = 1;
                        }
                        let button = egui::Button::new(egui::RichText::new("Continue").size(16.0))
                            .fill(ui.visuals().selection.bg_fill)
                            .min_size(egui::vec2(160.0, 36.0));
                        done = ui.add(button).clicked();
                    });
                    ui.add_space(28.0);
                });
            });
        });
        ctx.data_mut(|d| {
            d.insert_temp(picks_id, picks);
            d.insert_temp(upload_id, upload);
        });
        done
    }

    /// Turns the picks into the install queue and the replay upload setting.
    fn queue_onboarding_features(&mut self, ctx: &egui::Context) {
        let picks = ctx.data_mut(|d| d.get_temp::<Vec<bool>>(egui::Id::new(PICKS)))
            .filter(|picks| picks.len() == FEATURES.len())
            .unwrap_or_else(|| FEATURES.iter().map(|f| f.3).collect());
        self.config.replay_upload.upload_enabled = ctx.data_mut(|d| d.get_temp::<bool>(egui::Id::new(UPLOAD))).unwrap_or(false);
        let live = picks[0];
        self.onboarding_queue = FEATURES.iter().zip(&picks)
            .filter(|((id, ..), on)| **on && (live || standalone(id)))
            .map(|((id, ..), _)| *id)
            .collect();
        self.onboarding_picked = self.onboarding_queue.clone();
        self.onboarding_total = self.onboarding_queue.len();
        self.onboarding_failed.clear();
        ctx.data_mut(|d| {
            d.remove::<Vec<bool>>(egui::Id::new(PICKS));
            d.remove::<bool>(egui::Id::new(UPLOAD));
        });
    }

    /// (installed, total) of the features picked in the intro, while any are still installing.
    pub(super) fn onboarding_progress(&self) -> Option<(usize, usize)> {
        if self.onboarding_picked.is_empty() {
            return None;
        }
        let busy = self.any_patch_busy() || crate::patcher::live_cosmetics::busy() || self.dashboard_feature_operation.is_some();
        let remaining = self.onboarding_queue.len() + usize::from(busy);
        let total = self.onboarding_total.max(remaining);
        Some((total - remaining, total))
    }

    /// Ctrl+Alt+Shift+O replays the intro. Nothing is saved until it is finished.
    /// The Wry webviews forward the same keys as a message to `replay_onboarding`.
    pub(super) fn onboarding_test_shortcut(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.modifiers.ctrl && i.modifiers.alt && i.modifiers.shift && i.key_pressed(egui::Key::O)) {
            self.replay_onboarding(ctx);
        }
    }

    /// Shows the intro again over the current layout.
    pub(super) fn replay_onboarding(&mut self, ctx: &egui::Context) {
        // preselect the layout in use, so finishing the replay does not switch it
        #[cfg(windows)]
        let wry = self.config.settings.wry_ui;
        #[cfg(not(windows))]
        let wry = false;
        let current = if self.config.settings.legacy_ui { 2u8 } else if wry { 0 } else { 1 };
        ctx.data_mut(|d| {
            d.insert_temp(egui::Id::new("onboarding_horizontal"), current);
            d.insert_temp(egui::Id::new(EDITION), crate::edition::is_lite());
            d.insert_temp(egui::Id::new(REPLAY), true);
            d.insert_temp(egui::Id::new(STAGE), 0u8);
            d.remove::<Vec<bool>>(egui::Id::new(PICKS));
        });
        self.config.settings.onboarded = false;
        ctx.request_repaint();
    }

    /// Notices after the intro: waiting for the game to close, or what failed.
    pub(super) fn render_onboarding_status(&mut self, ctx: &egui::Context) {
        let name = |id: &str| FEATURES.iter().find(|f| f.0 == id).map_or(id.to_owned(), |f| f.1.to_owned());
        if !self.onboarding_queue.is_empty() && hebnix_sdk::process::is_rocket_league_running() {
            egui::Window::new("Waiting for Rocket League")
                .id(egui::Id::new("onboarding_waiting"))
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::RIGHT_BOTTOM, [-12.0, -12.0])
                .show(ctx, |ui| {
                    ui.label(format!("{} features will install once you close Rocket League.", self.onboarding_queue.len()));
                });
        }
        if self.onboarding_failed.is_empty() {
            return;
        }
        let mut dismiss = false;
        egui::Window::new("Some features did not install")
            .id(egui::Id::new("onboarding_failed"))
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                for id in &self.onboarding_failed {
                    ui.colored_label(ui.visuals().error_fg_color, name(id));
                }
                ui.add_space(6.0);
                let fix = egui::Button::new(egui::RichText::new("How to fix / Troubleshooting guide").color(egui::Color32::WHITE))
                    .fill(egui::Color32::from_rgb(190, 40, 50));
                if ui.add(fix).clicked() {
                    super::home::open_troubleshooting();
                }
                dismiss = ui.button("Dismiss").clicked();
            });
        if dismiss {
            self.onboarding_failed.clear();
        }
    }
}

/// A clickable card with a switch on the right, at least `height` tall. Returns whether it
/// was toggled and the height its content needs.
fn feature_card(ui: &mut egui::Ui, id: &str, name: &str, about: &str, on: &mut bool, enabled: bool, width: f32, height: f32, icon: egui::ImageSource<'static>) -> (bool, f32) {
    let visuals = ui.visuals().clone();
    let margin = 14.0;
    let frame = egui::Frame::new()
        .fill(visuals.faint_bg_color)
        .stroke(visuals.widgets.noninteractive.bg_stroke)
        .corner_radius(6)
        .inner_margin(margin);
    let mut prepared = frame.begin(ui);
    prepared.content_ui.set_width(width - margin * 2.0);
    prepared.content_ui.set_min_height((height - margin * 2.0).max(48.0));
    let text_w = width - margin * 2.0 - 52.0 - 48.0;
    let tint = |c: egui::Color32| if enabled { c } else { c.gamma_multiply(0.4) };
    // centre the content in a card stretched to its row: pad by half the gap, measured last frame
    let natural_id = egui::Id::new(("onboarding_card_height", id));
    let last = ui.ctx().data_mut(|d| d.get_temp::<f32>(natural_id)).unwrap_or(height);
    prepared.content_ui.add_space(((height - last) / 2.0).max(0.0));
    let content = prepared.content_ui.horizontal(|ui| {
        let (tile, _) = ui.allocate_exact_size(egui::vec2(36.0, 36.0), egui::Sense::hover());
        ui.painter().rect_filled(tile, 6.0, tint(visuals.selection.bg_fill.gamma_multiply(0.35)));
        let glyph = egui::Rect::from_center_size(tile.center(), egui::vec2(20.0, 20.0));
        egui::Image::new(icon).tint(tint(visuals.hyperlink_color)).paint_at(ui, glyph);
        ui.vertical(|ui| {
            ui.set_width(text_w);
            ui.add(egui::Label::new(egui::RichText::new(name).strong().color(tint(visuals.text_color()))));
            ui.add(egui::Label::new(egui::RichText::new(about).weak()).wrap());
        });
        let (rect, _) = ui.allocate_exact_size(egui::vec2(40.0, 22.0), egui::Sense::hover());
        let track = if *on { visuals.selection.bg_fill } else { visuals.widgets.inactive.bg_fill };
        ui.painter().rect_filled(rect, 11.0, tint(track));
        let x = if *on { rect.right() - 11.0 } else { rect.left() + 11.0 };
        ui.painter().circle_filled(egui::pos2(x, rect.center().y), 8.0, tint(egui::Color32::WHITE));
    });
    let natural = content.response.rect.height().max(48.0) + margin * 2.0;
    ui.ctx().data_mut(|d| d.insert_temp(natural_id, natural));
    let rect = prepared.content_ui.min_rect().expand(margin);
    if enabled && ui.rect_contains_pointer(rect) {
        prepared.frame.fill = visuals.faint_bg_color.lerp_to_gamma(visuals.widgets.hovered.bg_fill, 0.5);
    }
    let response = prepared.end(ui);
    let click = ui.interact(response.rect, ui.id().with(("onboarding_card", id)), egui::Sense::click());
    let toggled = enabled && click.on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
    if toggled {
        *on = !*on;
    }
    (toggled, natural)
}

fn feature_icon(id: &str) -> egui::ImageSource<'static> {
    match id {
        "live_cosmetics" => egui::include_image!("../../assets/onboarding/icons/sparkles.svg"),
        "feature_profile" => egui::include_image!("../../assets/onboarding/icons/circle-user-round.svg"),
        "feature_workshop" => egui::include_image!("../../assets/onboarding/icons/map.svg"),
        "chat-test" => egui::include_image!("../../assets/onboarding/icons/plug.svg"),
        "chat-export" => egui::include_image!("../../assets/onboarding/icons/file-text.svg"),
        "instant-suite" => egui::include_image!("../../assets/onboarding/icons/zap.svg"),
        "feature_replays" => egui::include_image!("../../assets/onboarding/icons/video.svg"),
        "menu-access" => egui::include_image!("../../assets/onboarding/icons/log-in.svg"),
        "font-glyphs" => egui::include_image!("../../assets/onboarding/icons/languages.svg"),
        "lan-commands" => egui::include_image!("../../assets/onboarding/icons/wrench.svg"),
        "freeplay-checkpoint" => egui::include_image!("../../assets/onboarding/icons/history.svg"),
        "hebnix-settings" => egui::include_image!("../../assets/onboarding/icons/settings.svg"),
        _ => egui::include_image!("../../assets/onboarding/icons/clipboard-paste.svg"),
    }
}

/// The bar beside "Launch without EAC": shown until every feature picked in the intro is installed.
pub(super) fn install_bar(ui: &mut egui::Ui, (done, total): (usize, usize)) {
    let fraction = if total == 0 { 1.0 } else { done as f32 / total as f32 };
    ui.add(egui::ProgressBar::new(fraction)
        .desired_width(300.0)
        .text(format!("Installing features {done}/{total}. Wait before starting the game")));
}
