//! Shared spawn validation and egui controls for the native inventory inbox.
use super::*;

pub(super) struct SpawnPicker {
    category: crate::swapper::SwapCategory,
    sources: Vec<String>,
    scope: String,
    paint: usize,
    /// A rarity value from `item_cleanup::QUALITIES`; empty keeps the item's own.
    quality: &'static str,
    error: Option<String>,
}

/// Runs every spawn, so one bad entry does not stop the rest.
pub(super) fn spawn_each(ids: &[String], mut spawn: impl FnMut(&str) -> Result<(), String>) -> Result<(), String> {
    let errors: Vec<_> = ids.iter().filter_map(|id| spawn(id).err()).collect();
    match errors.first() {
        None => Ok(()),
        Some(error) if ids.len() == 1 => Err(error.clone()),
        Some(error) => Err(format!("{} of {} could not be spawned: {error}", errors.len(), ids.len())),
    }
}

impl HebnixApp {
    /// Spawns several items with one colour and rarity. Those that cannot be painted keep their own colour.
    pub(super) fn spawn_inventory_items(&mut self, category: crate::swapper::SwapCategory, sources: &[String], paint: usize, quality: Option<&str>, scope: &str) -> Result<(), String> {
        spawn_each(sources, |source| {
            let paintable = sources.len() == 1
                || self.swapper.spawn_item_details(category, source).is_some_and(|(_, paintable)| paintable);
            self.spawn_inventory_selection(category, source, if paintable { paint } else { 0 }, quality, scope)
        })
    }

    pub(super) fn spawn_inventory_selection(&mut self, category: crate::swapper::SwapCategory, source: &str, paint: usize, quality: Option<&str>, scope: &str) -> Result<(), String> {
        if !self.config.settings.live_cosmetics_enabled { return Err("Install Live Cosmetics on Dashboard before spawning items".into()); }
        let native = self.spoofer_mgr.native_inventory_status();
        if !native.ready || native.scope != scope { return Err("The game account or native inventory connection changed; reopen Spawn".into()); }
        if self.owned_inventory.selected_account_scope().as_deref() != Some(scope) { return Err("Select the account currently connected to Rocket League".into()); }
        if !self.catalogs_loaded || self.catalogs_loading { return Err("Wait for the item catalogue to load".into()); }
        let save = self.owned_inventory.selected_save().ok_or("Select the account to receive this item first")?;
        let (product, paint, label) = self.swapper.web_spawn_selection(category, source, paint)?;
        self.spoofer_mgr.spawn_native_item(save, product, paint, quality, &label, category == crate::swapper::SwapCategory::Finishes)?;
        Ok(())
    }

    pub(super) fn open_egui_spawn(&mut self, category: crate::swapper::SwapCategory, sources: Vec<String>) {
        self.egui_spawn_picker = Some(SpawnPicker { category, sources,
            scope: self.owned_inventory.selected_account_scope().unwrap_or_default(), paint: 0, quality: "", error: None });
    }

    pub(super) fn render_egui_spawn(&mut self, ctx: &egui::Context) {
        let Some(mut picker) = self.egui_spawn_picker.take() else { return; };
        let native = self.spoofer_mgr.native_inventory_status();
        if native.ready && self.owned_inventory.selected_account_scope().as_deref() != Some(native.scope.as_str())
            && self.owned_inventory.select_scope(&native.scope) {
            picker.scope = native.scope.clone();
        }
        if self.owned_inventory.selected_account_scope().as_deref().unwrap_or("") != picker.scope { return; }
        let details: Vec<_> = picker.sources.iter().filter_map(|source| self.swapper.spawn_item_details(picker.category, source)).collect();
        let paintable = details.iter().filter(|(_, paintable)| *paintable).count();
        let label = match &details[..] {
            [] => return,
            [(label, _)] => label.clone(),
            _ if paintable > 0 && paintable < details.len() => format!("{} items. The colour applies to the {paintable} that can be painted.", details.len()),
            _ => format!("{} items", details.len()),
        };
        let paintable = paintable > 0;
        if !self.config.settings.live_cosmetics_enabled {
            let mut open = true;
            egui::Window::new("Spawn item").id(egui::Id::new("inventory_spawn_picker")).collapsible(false).resizable(false).open(&mut open)
                .show(ctx, |ui| { ui.label("Install Live Cosmetics on Dashboard before spawning items."); });
            if open { self.egui_spawn_picker = Some(picker); }
            return;
        }
        let ready = native.ready && native.scope == picker.scope;
        let mut open = true;
        let mut confirm = false;
        egui::Window::new("Spawn item").id(egui::Id::new("inventory_spawn_picker"))
            .collapsible(false).resizable(false).open(&mut open).show(ctx, |ui| {
                ui.strong(label);
                ui.label(if picker.paint == 0 { "None" } else { crate::patcher::painted_swap::SwapPaint::ALL[picker.paint].label() });
                let choices: Vec<_> = std::iter::once(0).chain(paintable.then_some(crate::patcher::painted_swap::SwapPaint::SPAWN_ORDER).into_iter().flatten()).collect();
                egui::Grid::new("inventory_spawn_paints").spacing([8.0, 8.0]).show(ui, |ui| {
                    for (position, index) in choices.into_iter().enumerate() {
                        let paint = crate::patcher::painted_swap::SwapPaint::ALL[index];
                        let selected = picker.paint == index;
                        let (rect, response) = ui.allocate_exact_size(egui::vec2(44.0, 44.0), egui::Sense::click());
                        let fill = if index == 0 { ui.visuals().extreme_bg_color } else { egui::Color32::from_rgb(paint.rgb()[0], paint.rgb()[1], paint.rgb()[2]) };
                        ui.painter().rect_filled(rect, 4, fill);
                        ui.painter().rect_stroke(rect, 4, egui::Stroke::new(if selected { 3.0 } else { 1.0 }, if selected { ui.visuals().selection.bg_fill } else { ui.visuals().window_stroke.color }), egui::StrokeKind::Inside);
                        if index == 0 {
                            let circle = egui::Rect::from_center_size(rect.center(), egui::vec2(24.0, 24.0));
                            ui.painter().circle_stroke(circle.center(), 12.0, egui::Stroke::new(2.0, ui.visuals().text_color()));
                            ui.painter().line_segment([circle.left_bottom() + egui::vec2(3.0, -3.0), circle.right_top() + egui::vec2(-3.0, 3.0)], egui::Stroke::new(2.0, ui.visuals().text_color()));
                        }
                        if selected {
                            let center = rect.right_top() + egui::vec2(-10.0, 10.0);
                            ui.painter().circle_filled(center, 9.0, egui::Color32::from_rgb(16, 24, 32));
                            ui.painter().text(center, egui::Align2::CENTER_CENTER, "✓", egui::FontId::proportional(16.0), egui::Color32::WHITE);
                        }
                        if response.on_hover_text(if index == 0 { "None" } else { paint.label() }).clicked() { picker.paint = index; }
                        if position % 5 == 4 { ui.end_row(); }
                    }
                });
                egui::ComboBox::from_label("Rarity")
                    .selected_text(crate::item_cleanup::QUALITIES.iter().find(|(value, _)| *value == picker.quality).map_or("Default", |(_, name)| *name))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut picker.quality, "", "Default");
                        for (value, name) in crate::item_cleanup::QUALITIES { ui.selectable_value(&mut picker.quality, value, name); }
                    });
                if !ready { ui.label(if native.ready { "Select the account currently connected to Rocket League" } else { &native.message }); }
                if let Some(error) = &picker.error { ui.colored_label(ui.visuals().error_fg_color, error); }
                confirm = ui.add_enabled(ready, egui::Button::new("Spawn").fill(egui::Color32::from_rgb(30, 125, 70))).clicked();
            });
        if confirm {
            match self.spawn_inventory_items(picker.category, &picker.sources, picker.paint, Some(picker.quality).filter(|quality| !quality.is_empty()), &picker.scope) {
                Ok(()) => { self.owned_inventory.refresh_web(ctx, None); return; }
                Err(error) => picker.error = Some(error),
            }
        }
        if open { self.egui_spawn_picker = Some(picker); }
    }
}
