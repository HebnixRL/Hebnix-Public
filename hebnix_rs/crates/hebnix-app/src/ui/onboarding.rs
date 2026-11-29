//! First start: pick the Modern sidebar or the Horizontal tabs.

use super::HebnixApp;
use eframe::egui;

impl HebnixApp {
    /// Fills the window with the layout picker. Returns false once it has been answered.
    pub(super) fn render_onboarding(&mut self, ui: &mut egui::Ui) -> bool {
        if self.config.settings.onboarded {
            return false;
        }
        let ctx = ui.ctx().clone();
        let horizontal_id = egui::Id::new("onboarding_horizontal");
        let mut horizontal = ctx.data_mut(|d| d.get_temp::<bool>(horizontal_id).unwrap_or(false));
        let mut done = false;
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                let available = ui.available_size();
                let spacing = 16.0;
                // previews are ~0.6 tall; keep both cards plus ~300 px of text on screen
                let fit_height = ((available.y - 300.0) / 0.6 + 24.0) * 2.0 + spacing;
                let width = (available.x - 48.0).min(1100.0).min(fit_height).max(280.0).min(available.x);
                let stacked = width < 640.0;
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
                            (false, "Modern", "Sidebar on the left. Menus fold open under each section.",
                                egui::include_image!("../../assets/onboarding/modern.jpg")),
                            (true, "Horizontal", "Tabs across the top, leaving more room for each page.",
                                egui::include_image!("../../assets/onboarding/horizontal.jpg")),
                        ];
                        let mut card = |ui: &mut egui::Ui, (value, title, about, image): (bool, &str, &str, egui::ImageSource<'static>)| {
                            let selected = horizontal == value;
                            let visuals = ui.visuals();
                            let stroke = if selected {
                                egui::Stroke::new(2.0, visuals.selection.bg_fill)
                            } else {
                                egui::Stroke::new(1.0, visuals.widgets.noninteractive.bg_stroke.color)
                            };
                            let inner = ui.available_width() - 24.0;
                            let response = egui::Frame::new()
                                .fill(visuals.faint_bg_color)
                                .stroke(stroke)
                                .corner_radius(10)
                                .inner_margin(10)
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
                            let [a, b] = cards;
                            ui.columns(2, |columns| {
                                card(&mut columns[0], a);
                                card(&mut columns[1], b);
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
                            let button = egui::Button::new(egui::RichText::new("Continue").size(16.0))
                                .fill(ui.visuals().selection.bg_fill)
                                .min_size(egui::vec2(160.0, 36.0));
                            done = ui.add(button).clicked();
                        });
                        ui.add_space(28.0);
                    });
                });
            });
        });
        ctx.data_mut(|d| d.insert_temp(horizontal_id, horizontal));
        if done {
            #[cfg(windows)]
            self.switch_interface(horizontal, false);
            #[cfg(not(windows))]
            {
                self.config.settings.legacy_ui = horizontal;
            }
            self.config.settings.onboarded = true;
            self.save_config();
        }
        true
    }
}
