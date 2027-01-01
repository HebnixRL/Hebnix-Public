//! The Wry colour picker (`ui/colour-picker.js`) as an egui widget, so the
//! Modern and Legacy layouts choose colours the same way.
use eframe::egui::{self, epaint::Hsva, Color32, Pos2, Rect, Response, Sense, Stroke, Ui, Vec2};

const WIDTH: f32 = 220.0;
const HUES: [Color32; 7] = [
    Color32::from_rgb(255, 0, 0), Color32::from_rgb(255, 255, 0), Color32::from_rgb(0, 255, 0),
    Color32::from_rgb(0, 255, 255), Color32::from_rgb(0, 0, 255), Color32::from_rgb(255, 0, 255),
    Color32::from_rgb(255, 0, 0),
];

/// A colour swatch that opens the picker. The response is marked changed when
/// the colour was edited.
pub fn button(ui: &mut Ui, rgb: &mut [u8; 3]) -> Response {
    let (rect, mut response) = ui.allocate_exact_size(ui.spacing().interact_size, Sense::click());
    let visuals = ui.style().interact(&response);
    let outline = visuals.bg_stroke.color;
    ui.painter().rect(rect, 4.0, Color32::from_rgb(rgb[0], rgb[1], rgb[2]),
        Stroke::new(1.0, if response.hovered() { visuals.fg_stroke.color } else { outline }), egui::StrokeKind::Inside);
    let id = response.id.with("hsv");
    let mut changed = false;
    egui::Popup::from_toggle_button_response(&response)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| changed = picker(ui, id, rgb));
    if changed {
        response.mark_changed();
    }
    response
}

/// Saturation/brightness square above a hue slider.
fn picker(ui: &mut Ui, id: egui::Id, rgb: &mut [u8; 3]) -> bool {
    // Hue and saturation cannot be recovered from black or grey, so keep them
    // for as long as the colour is still the one they produced.
    let stored = ui.data(|d| d.get_temp::<([u8; 3], [f32; 3])>(id));
    let [mut h, mut s, mut v] = match stored {
        Some((from, hsv)) if from == *rgb => hsv,
        _ => {
            let hsv = Hsva::from_srgb(*rgb);
            [hsv.h, hsv.s, hsv.v]
        }
    };
    let colour = |h: f32, s: f32, v: f32| Color32::from(Hsva::new(h, s, v, 1.0));
    let mut changed = false;
    ui.set_width(WIDTH);

    let (square, response) = ui.allocate_exact_size(Vec2::new(WIDTH, 156.0), Sense::click_and_drag());
    if let Some(at) = response.interact_pointer_pos() {
        s = ((at.x - square.left()) / square.width()).clamp(0.0, 1.0);
        v = 1.0 - ((at.y - square.top()) / square.height()).clamp(0.0, 1.0);
        changed = true;
    }
    // A grid keeps the two-axis blend exact between the corners.
    const STEPS: u32 = 16;
    let mut mesh = egui::Mesh::default();
    for y in 0..=STEPS {
        for x in 0..=STEPS {
            let (tx, ty) = (x as f32 / STEPS as f32, y as f32 / STEPS as f32);
            mesh.colored_vertex(Pos2::new(square.left() + tx * square.width(), square.top() + ty * square.height()), colour(h, tx, 1.0 - ty));
            if x < STEPS && y < STEPS {
                let at = y * (STEPS + 1) + x;
                mesh.add_triangle(at, at + 1, at + STEPS + 1);
                mesh.add_triangle(at + 1, at + STEPS + 2, at + STEPS + 1);
            }
        }
    }
    ui.painter().add(mesh);

    ui.add_space(10.0);
    let (track, response) = ui.allocate_exact_size(Vec2::new(WIDTH, 16.0), Sense::click_and_drag());
    let span = track.shrink2(Vec2::new(8.0, 0.0));
    if let Some(at) = response.interact_pointer_pos() {
        h = ((at.x - span.left()) / span.width()).clamp(0.0, 1.0);
        changed = true;
    }
    let bar = Rect::from_center_size(track.center(), Vec2::new(span.width(), 8.0));
    let stops: Vec<_> = HUES.iter().enumerate().map(|(i, hue)| (i as f32 / 6.0, *hue)).collect();
    gradient_bar(ui.painter(), bar, &stops);
    ui.painter().circle(Pos2::new(span.left() + h * span.width(), track.center().y), 8.0, Color32::from_gray(238), Stroke::new(2.0, ui.visuals().selection.stroke.color));

    if changed {
        let next = colour(h, s, v);
        *rgb = [next.r(), next.g(), next.b()];
    }
    let marker = Pos2::new(square.left() + s * square.width(), square.top() + (1.0 - v) * square.height());
    ui.painter().circle_stroke(marker, 7.0, Stroke::new(1.0, Color32::from_black_alpha(160)));
    ui.painter().circle_stroke(marker, 6.0, Stroke::new(2.0, Color32::WHITE));
    ui.data_mut(|d| d.insert_temp(id, (*rgb, [h, s, v])));
    changed
}

/// A horizontal gradient through `stops`, given as positions 0 to 1 in order.
pub fn gradient_bar(painter: &egui::Painter, rect: Rect, stops: &[(f32, Color32)]) {
    let (Some(first), Some(last)) = (stops.first(), stops.last()) else { return };
    let mut mesh = egui::Mesh::default();
    // The end colours carry on to the edges, as in CSS.
    let points = std::iter::once((0.0, first.1)).chain(stops.iter().copied()).chain(std::iter::once((1.0, last.1)));
    for (index, (at, colour)) in points.enumerate() {
        let x = rect.left() + at * rect.width();
        mesh.colored_vertex(Pos2::new(x, rect.top()), colour);
        mesh.colored_vertex(Pos2::new(x, rect.bottom()), colour);
        if index > 0 {
            let at = index as u32 * 2;
            mesh.add_triangle(at - 2, at, at - 1);
            mesh.add_triangle(at - 1, at, at + 1);
        }
    }
    painter.add(mesh);
}
