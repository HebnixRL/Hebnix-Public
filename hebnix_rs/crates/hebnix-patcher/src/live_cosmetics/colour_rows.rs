//! Live colour rows for both egui layouts, matching the Wry page: a paint
//! dropdown, Rainbow and Custom Rainbow, and the gradient editor.
use super::{GradientStop, Paint, Settings, DEFAULT_RAINBOW_SPEED, DEFAULT_LIGHT_STRENGTH, MAX_GRADIENT_STOPS, RAINBOW_KEYS, UNPAINTED_KEYS};
use crate::colour_picker;
use eframe::egui::{self, Color32, Pos2, Rect, Response, Sense, Stroke, Ui, Vec2};

type Palette = [(u8, String, [u8; 3])];

const LABEL_WIDTH: f32 = 130.0;
const SWATCH: Vec2 = Vec2::new(56.0, 22.0);

/// The page a group of live colours is shown on.
#[derive(Clone, Copy, PartialEq)]
pub enum ColourPage { Items, Lighting, Heatseeker }

/// The live colours shown on `page`.
pub fn colour_sections(ui: &mut Ui, settings: &mut Settings, page: ColourPage) -> bool {
    let mut palette: Vec<_> = crate::painted_swap::item_paints().into_iter()
        .map(|(id, name, rgb)| (id, name.to_string(), rgb)).collect();
    palette.sort_by(|a, b| a.1.cmp(&b.1));
    let mut changed = false;
    let Settings { primary, secondary, trim, decal, wheels, topper, boost, trail, goal_explosion, flip_reset, banner, avatar_border, headlights, taillights, underglow, underglow_strength, underglow_pulse, headlights_strength, taillights_strength, heatseeker: ball, last_gradient, rainbow_speed, decal_speed, .. } = settings;
    let sections: [(ColourPage, &str, Vec<(&str, &str, &mut Paint)>); 5] = [
        (ColourPage::Items, "Car Colours", vec![("primary", "Primary paint", primary), ("secondary", "Secondary paint", secondary), ("trim", "Body / trim", trim), ("decal", "Decal", decal), ("wheels", "Wheels", wheels), ("topper", "Topper", topper)]),
        (ColourPage::Lighting, "", vec![("headlights", "Headlights", headlights), ("taillights", "Taillights", taillights), ("underglow", "Underglow", underglow)]),
        (ColourPage::Items, "Effects", vec![("boost", "Boost", boost), ("trail", "Trail", trail), ("goal_explosion", "Goal explosion", goal_explosion), ("flip_reset", "Flip reset", flip_reset)]),
        (ColourPage::Items, "Player Colours", vec![("banner", "Player banner", banner), ("avatar_border", "Avatar border", avatar_border)]),
        (ColourPage::Heatseeker, "", vec![("heatseeker", "Heatseeker ball", ball)]),
    ];
    for (on, title, rows) in sections {
        if on != page { continue; }
        ui.add_space(8.0);
        if !title.is_empty() { ui.strong(title); }
        for (key, label, paint) in rows {
            changed |= paint_row(ui, key, label, paint, last_gradient, &palette);
            if key == "decal" { changed |= decal_speed_row(ui, decal_speed); }
            let brightness = match key {
                "headlights" => Some(("Headlight brightness", &mut *headlights_strength)),
                "taillights" => Some(("Taillight brightness", &mut *taillights_strength)),
                "underglow" => Some(("Underglow brightness", &mut *underglow_strength)),
                _ => None,
            };
            if let Some((label, saved)) = brightness {
                let mut strength = if *saved == 0 { DEFAULT_LIGHT_STRENGTH } else { *saved };
                ui.horizontal(|ui| {
                    row_label(ui, label);
                    if ui.add(egui::Slider::new(&mut strength, 1..=20)).changed() {
                        *saved = strength;
                        changed = true;
                    }
                });
            }
            if key == "underglow" {
                ui.horizontal(|ui| {
                    row_label(ui, "Underglow pulse");
                    changed |= ui.checkbox(underglow_pulse, "").on_hover_text("A ring keeps running outwards through the glow").changed();
                });
            }
            if key == "goal_explosion" { ui.label(egui::RichText::new("Only in game").small().weak()); }
        }
    }
    // One speed for every Rainbow and Custom Rainbow paint.
    ui.add_space(8.0);
    ui.strong("Rainbow");
    let mut speed = if *rainbow_speed == 0 { DEFAULT_RAINBOW_SPEED } else { *rainbow_speed };
    ui.horizontal(|ui| {
        row_label(ui, "Rainbow speed");
        if ui.add(egui::Slider::new(&mut speed, 1..=20)).changed() {
            *rainbow_speed = speed;
            changed = true;
        }
    });
    changed
}

fn decal_speed_row(ui: &mut Ui, decal_speed: &mut Option<f32>) -> bool {
    use crate::speed_patch::{is_active, MAX_MULTIPLIER, MIN_MULTIPLIER};
    let mut speed = decal_speed.unwrap_or(1.);
    let changed = ui.horizontal(|ui| {
        row_label(ui, "Decal speed");
        ui.add(egui::Slider::new(&mut speed, MIN_MULTIPLIER..=MAX_MULTIPLIER).step_by(0.25).suffix("x"))
            .on_hover_text("Animated decals only. 1x is the decal's own speed.").changed()
    }).inner;
    if changed { *decal_speed = is_active(speed).then_some(speed); }
    changed
}

fn row_label(ui: &mut Ui, label: &str) {
    ui.allocate_ui_with_layout(Vec2::new(LABEL_WIDTH, ui.spacing().interact_size.y), egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.set_min_width(LABEL_WIDTH);
        ui.label(label);
    });
}

#[derive(Clone, Copy, PartialEq)]
enum Mode { Actual, Unpainted, Preset(u8), Custom, Rainbow, CustomRainbow }

fn mode_of(paint: &Paint, palette: &Palette) -> Mode {
    if !paint.enabled { if paint.unpainted { Mode::Unpainted } else { Mode::Actual } }
    else if paint.rainbow { if paint.gradient.len() >= 2 { Mode::CustomRainbow } else { Mode::Rainbow } }
    else if paint.preset != 0 && palette.iter().any(|(id, ..)| *id == paint.preset) { Mode::Preset(paint.preset) }
    else { Mode::Custom }
}

fn set_mode(paint: &mut Paint, mode: Mode, last_gradient: &mut Vec<GradientStop>, palette: &Palette) {
    paint.enabled = !matches!(mode, Mode::Actual | Mode::Unpainted);
    paint.unpainted = mode == Mode::Unpainted;
    paint.rainbow = matches!(mode, Mode::Rainbow | Mode::CustomRainbow);
    paint.preset = 0;
    if let Mode::Preset(id) = mode {
        if let Some((_, _, rgb)) = palette.iter().find(|(item, ..)| *item == id) {
            paint.preset = id;
            paint.rgb = *rgb;
        }
    }
    if mode == Mode::CustomRainbow {
        // A new custom rainbow starts from the last one chosen or edited.
        paint.gradient = if last_gradient.len() >= 2 { last_gradient.clone() } else { default_gradient() };
        last_gradient.clone_from(&paint.gradient);
    } else {
        paint.gradient.clear();
    }
}

fn default_gradient() -> Vec<GradientStop> {
    [[255, 0, 0], [255, 255, 0], [0, 255, 0], [0, 255, 255], [0, 0, 255], [255, 0, 255], [255, 0, 0]]
        .into_iter().enumerate().map(|(i, rgb)| GradientStop { at: i as f32 / 6.0, rgb }).collect()
}

fn gradient_points(stops: &[GradientStop]) -> Vec<(f32, Color32)> {
    let mut points: Vec<_> = stops.iter().map(|stop| (stop.at, Color32::from_rgb(stop.rgb[0], stop.rgb[1], stop.rgb[2]))).collect();
    points.sort_by(|a, b| a.0.total_cmp(&b.0));
    points
}

fn swatch(ui: &mut Ui, stops: &[GradientStop], sense: Sense, selected: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(SWATCH, sense);
    colour_picker::gradient_bar(ui.painter(), rect.shrink(1.0), &gradient_points(stops));
    let stroke = if selected { Stroke::new(2.0, ui.visuals().selection.stroke.color) } else { ui.visuals().widgets.noninteractive.bg_stroke };
    ui.painter().rect_stroke(rect, 4.0, stroke, egui::StrokeKind::Outside);
    response
}

fn paint_row(ui: &mut Ui, key: &str, label: &str, paint: &mut Paint, last_gradient: &mut Vec<GradientStop>, palette: &Palette) -> bool {
    let rainbow = RAINBOW_KEYS.contains(&key);
    let mut changed = false;
    if !rainbow && paint.rainbow {
        paint.rainbow = false;
        changed = true;
    }
    // One custom rainbow editor is open at a time.
    let open_id = egui::Id::new("live_gradient_open");
    let mut open = ui.data(|d| d.get_temp::<String>(open_id)).unwrap_or_default();
    let mut swatch_rect = Rect::NOTHING;
    ui.horizontal(|ui| {
        row_label(ui, label);
        let before = mode_of(paint, palette);
        let mut mode = before;
        let name = |mode: Mode| match mode {
            Mode::Actual if ["headlights", "taillights", "underglow"].contains(&key) => "Off".to_owned(),
            Mode::Actual => "Actual item colour".to_owned(),
            Mode::Unpainted => "Unpainted".to_owned(),
            Mode::Preset(id) => palette.iter().find(|(item, ..)| *item == id).map(|item| item.1.clone()).unwrap_or_default(),
            Mode::Custom => "Custom".to_owned(),
            Mode::Rainbow => "Rainbow".to_owned(),
            Mode::CustomRainbow => "Custom Rainbow".to_owned(),
        };
        egui::ComboBox::from_id_salt(("live_colour", key)).width(160.0).selected_text(name(mode)).show_ui(ui, |ui| {
            ui.selectable_value(&mut mode, Mode::Actual, name(Mode::Actual));
            if UNPAINTED_KEYS.contains(&key) {
                ui.selectable_value(&mut mode, Mode::Unpainted, name(Mode::Unpainted));
            }
            for (id, text, _) in palette {
                ui.selectable_value(&mut mode, Mode::Preset(*id), text.as_str());
            }
            ui.separator();
            ui.selectable_value(&mut mode, Mode::Custom, name(Mode::Custom));
            if rainbow {
                ui.selectable_value(&mut mode, Mode::Rainbow, name(Mode::Rainbow));
                ui.selectable_value(&mut mode, Mode::CustomRainbow, name(Mode::CustomRainbow));
            }
        });
        if mode != before {
            set_mode(paint, mode, last_gradient, palette);
            // The editor opens only when its swatch is clicked.
            if open == key { open.clear(); }
            changed = true;
        }
        match mode {
            Mode::Actual | Mode::Unpainted => {}
            Mode::Custom => {
                ui.scope(|ui| {
                    ui.spacing_mut().interact_size = SWATCH;
                    changed |= colour_picker::button(ui, &mut paint.rgb).changed();
                });
            }
            Mode::Preset(_) => {
                swatch(ui, &[GradientStop { at: 0.0, rgb: paint.rgb }], Sense::hover(), false);
            }
            Mode::Rainbow => {
                swatch(ui, &default_gradient(), Sense::hover(), false);
            }
            Mode::CustomRainbow => {
                let response = swatch(ui, &paint.gradient, Sense::click(), open == key).on_hover_text("Edit custom rainbow");
                swatch_rect = response.rect;
                if response.clicked() {
                    open = if open == key { String::new() } else { key.to_owned() };
                    ui.data_mut(|d| d.remove::<usize>(egui::Id::new(("live_gradient_stop", key))));
                }
            }
        }
    });
    if open == key && mode_of(paint, palette) == Mode::CustomRainbow {
        // A click elsewhere closes the editor; a click in the stop colour
        // picker (a popup) is part of it.
        let popup = egui::Popup::is_any_open(ui.ctx());
        let editor = ui.group(|ui| gradient_editor(ui, key, &mut paint.gradient));
        if editor.inner {
            last_gradient.clone_from(&paint.gradient);
            changed = true;
        }
        let outside = ui.input(|i| i.pointer.any_click() && i.pointer.interact_pos()
            .is_some_and(|at| !editor.response.rect.contains(at) && !swatch_rect.contains(at)));
        if outside && !popup && !egui::Popup::is_any_open(ui.ctx()) { open.clear(); }
    }
    ui.data_mut(|d| d.insert_temp(open_id, open));
    changed
}

fn gradient_editor(ui: &mut Ui, key: &str, stops: &mut Vec<GradientStop>) -> bool {
    const WIDTH: f32 = 340.0;
    let selected_id = egui::Id::new(("live_gradient_stop", key));
    let mut selected = ui.data(|d| d.get_temp::<usize>(selected_id)).unwrap_or(0).min(stops.len() - 1);
    let mut changed = false;
    let mut remove = None;
    ui.set_width(WIDTH);

    let (bar, response) = ui.allocate_exact_size(Vec2::new(WIDTH, 24.0), Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::Copy).on_hover_text("Click to add a stop");
    let position = |at: Pos2| ((at.x - bar.left()) / bar.width()).clamp(0.0, 1.0);
    if response.clicked() && stops.len() < MAX_GRADIENT_STOPS {
        if let Some(at) = response.interact_pointer_pos().map(position) {
            let rgb = super::gradient_srgb(stops, at).map(|v| (v * 255.0).round() as u8);
            stops.push(GradientStop { at, rgb });
            selected = stops.len() - 1;
            changed = true;
        }
    }
    colour_picker::gradient_bar(ui.painter(), bar, &gradient_points(stops));

    let (track, _) = ui.allocate_exact_size(Vec2::new(WIDTH, 22.0), Sense::hover());
    for index in 0..stops.len() {
        let id = ui.id().with(("stop", index));
        let x = bar.left() + stops[index].at * bar.width();
        let hit = Rect::from_center_size(Pos2::new(x, track.center().y), Vec2::new(14.0, 22.0));
        let response = ui.interact(hit, id, Sense::click_and_drag()).on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
        if response.clicked() || response.drag_started() {
            selected = index;
            response.request_focus();
        }
        let mut away = false;
        if response.dragged() || response.drag_stopped() {
            if let Some(at) = response.interact_pointer_pos() {
                stops[index].at = position(at);
                // Dragging well below the bar removes the stop, as in image editors.
                away = at.y - track.bottom() > 32.0 && stops.len() > 2;
                if away && response.drag_stopped() { remove = Some(index); }
                changed = true;
            }
        }
        if response.has_focus() {
            ui.memory_mut(|m| m.set_focus_lock_filter(id, egui::EventFilter { horizontal_arrows: true, ..Default::default() }));
            let (left, right, delete, shift) = ui.input(|i| (i.key_pressed(egui::Key::ArrowLeft), i.key_pressed(egui::Key::ArrowRight),
                i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace), i.modifiers.shift));
            let step = if shift { 0.1 } else { 0.01 };
            if left || right {
                stops[index].at = (stops[index].at + if left { -step } else { step }).clamp(0.0, 1.0);
                changed = true;
            }
            if delete { remove = Some(index); }
        }
        let stop = &stops[index];
        let x = bar.left() + stop.at * bar.width();
        let outline = if index == selected { ui.visuals().selection.stroke.color } else { Color32::WHITE };
        let fade = if away { 0.35 } else { 1.0 };
        ui.painter().add(egui::Shape::convex_polygon(
            vec![Pos2::new(x, track.top()), Pos2::new(x + 5.0, track.top() + 6.0), Pos2::new(x - 5.0, track.top() + 6.0)],
            outline.gamma_multiply(fade), Stroke::NONE));
        ui.painter().rect(Rect::from_min_size(Pos2::new(x - 7.0, track.top() + 6.0), Vec2::new(14.0, 15.0)), 3.0,
            Color32::from_rgb(stop.rgb[0], stop.rgb[1], stop.rgb[2]).gamma_multiply(fade),
            Stroke::new(2.0, outline.gamma_multiply(fade)), egui::StrokeKind::Inside);
    }

    ui.horizontal(|ui| {
        ui.scope(|ui| {
            ui.spacing_mut().interact_size = SWATCH;
            changed |= colour_picker::button(ui, &mut stops[selected].rgb).changed();
        });
        ui.label("Location");
        let mut percent = (stops[selected].at * 100.0).round();
        if ui.add(egui::DragValue::new(&mut percent).range(0.0..=100.0).suffix("%")).changed() {
            stops[selected].at = percent / 100.0;
            changed = true;
        }
        if ui.add_enabled(stops.len() > 2, egui::Button::new("Remove stop")).clicked() { remove = Some(selected); }
        if ui.button("Reset").clicked() {
            *stops = default_gradient();
            selected = 0;
            remove = None;
            changed = true;
        }
    });
    ui.label(egui::RichText::new("Click the bar to add a stop. Drag a stop to move it, or drag it down to remove it.").small().weak());

    if let Some(index) = remove.filter(|index| *index < stops.len() && stops.len() > 2) {
        stops.remove(index);
        selected = index.min(stops.len() - 1);
        changed = true;
    }
    ui.data_mut(|d| d.insert_temp(selected_id, selected));
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_round_trip_and_every_row_draws() {
        let palette = [(3u8, "Crimson".to_string(), [200, 0, 0])];
        let mut settings = Settings::default();
        for mode in [Mode::Preset(3), Mode::Custom, Mode::Rainbow, Mode::CustomRainbow, Mode::Unpainted, Mode::Actual] {
            set_mode(&mut settings.primary, mode, &mut settings.last_gradient, &palette);
            assert!(mode_of(&settings.primary, &palette) == mode);
        }
        set_mode(&mut settings.primary, Mode::CustomRainbow, &mut settings.last_gradient, &palette);
        set_mode(&mut settings.secondary, Mode::Rainbow, &mut settings.last_gradient, &palette);
        let ctx = egui::Context::default();
        ctx.data_mut(|d| d.insert_temp(egui::Id::new("live_gradient_open"), "primary".to_string()));
        let before = settings.primary.gradient.clone();
        for _ in 0..2 {
            let _ = ctx.run_ui(Default::default(), |ui| {
                for page in [ColourPage::Items, ColourPage::Lighting, ColourPage::Heatseeker] { colour_sections(ui, &mut settings, page); }
            });
        }
        assert!(settings.primary.gradient == before);
    }
}