//! Shared content-only browsing layout. Does not style application navigation.
use crate::i18n::{t, t_args};
use eframe::egui;

pub(crate) const ROWS: usize = 3;

pub(crate) fn frame(ui: &egui::Ui, selected: bool) -> egui::Frame {
    egui::Frame::new()
        .fill(if selected {
            ui.visuals().selection.bg_fill.gamma_multiply(0.35)
        } else {
            ui.visuals().faint_bg_color
        })
        .stroke(if selected {
            egui::Stroke::new(2.0, ui.visuals().selection.stroke.color)
        } else {
            ui.visuals().widgets.noninteractive.bg_stroke
        })
        .corner_radius(ui.visuals().widgets.inactive.corner_radius)
        .inner_margin(10)
}

pub(crate) fn fallback_image(base_dir: &std::path::Path) -> std::sync::Arc<[u8]> {
    std::fs::read(base_dir.join("assets").join("hebnix.png"))
        .unwrap_or_else(|_| include_bytes!("../../assets/hebnix.png").to_vec())
        .into()
}

pub(crate) fn columns_for_width(width: f32, gap: f32, minimum: f32) -> usize {
    ((width + gap) / (minimum + gap)).floor().clamp(1.0, 6.0) as usize
}

pub(crate) fn columns(ui: &egui::Ui, minimum: f32) -> usize {
    columns_for_width(
        ui.available_width() - ui.spacing().scroll.allocated_width(),
        ui.spacing().item_spacing.x,
        minimum,
    )
}

pub(crate) const TILE_HEIGHT: f32 = 208.0;

/// Fill the preview rectangle without stretching the source image.
pub(crate) fn cover_image<'a>(
    ui: &egui::Ui,
    image: egui::Image<'a>,
    size: egui::Vec2,
) -> egui::Image<'a> {
    let mut uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
    if let Some(source) = image.load_for_size(ui.ctx(), size).ok().and_then(|poll| poll.size()) {
        let source_ratio = source.x / source.y;
        let viewport_ratio = size.x / size.y;
        let visible = egui::vec2(
            (viewport_ratio / source_ratio).min(1.0),
            (source_ratio / viewport_ratio).min(1.0),
        );
        let center = egui::pos2(0.5, 0.5);
        uv = egui::Rect::from_center_size(center, visible);
    }
    image.uv(uv).maintain_aspect_ratio(false).fit_to_exact_size(size)
}

pub(crate) fn header(ui: &mut egui::Ui, title: String, actions: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal_top(|ui| {
        crate::theme::page_heading(ui, title);
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), ui.spacing().interact_size.y),
            egui::Layout::right_to_left(egui::Align::Center).with_main_wrap(true),
            actions,
        );
    });
}

pub(crate) fn pagination(ui: &mut egui::Ui, page: &mut usize, count: usize, page_size: usize) {
    pagination_with_prompt(ui, page, count, page_size, false);
}

/// `pagination`, plus the L2/R2 prompt after the buttons when the controller panel pages the list.
pub(crate) fn pagination_with_prompt(
    ui: &mut egui::Ui,
    page: &mut usize,
    count: usize,
    page_size: usize,
    pad_prompt: bool,
) {
    let pages = count.div_ceil(page_size).max(1);
    *page = (*page).min(pages - 1);
    ui.horizontal_wrapped(|ui| {
        ui.weak(t_args(
            "tab-page-page-of-total-pages-filtered",
            &[
                ("page", (*page + 1).to_string().into()),
                ("total_pages", pages.to_string().into()),
                ("filtered", count.to_string().into()),
            ],
        ));
        if ui
            .add_enabled(*page > 0, egui::Button::new("|‹"))
            .on_hover_text(t("items-browser-first-page"))
            .clicked()
        {
            *page = 0;
        }
        if ui
            .add_enabled(*page > 0, egui::Button::new(t("ball-previous")))
            .clicked()
        {
            *page -= 1;
        }
        // A bounded window keeps pagination usable with large catalogues.
        let start = page.saturating_sub(1).min(pages.saturating_sub(3));
        for index in start..(start + 3).min(pages) {
            if ui
                .selectable_label(*page == index, (index + 1).to_string())
                .clicked()
            {
                *page = index;
            }
        }
        if ui
            .add_enabled(*page + 1 < pages, egui::Button::new(t("ball-next")))
            .clicked()
        {
            *page += 1;
        }
        if ui
            .add_enabled(*page + 1 < pages, egui::Button::new("›|"))
            .on_hover_text(t("items-browser-last-page"))
            .clicked()
        {
            *page = pages - 1;
        }
        if pad_prompt {
            crate::plugins::gamepad_icons::prompt_row(ui, &[(&["l2", "r2"], "Page")]);
        }
    });
    ui.add_space(6.0);
}

pub(crate) fn search(ui: &mut egui::Ui, input: &mut String, hint: String) -> bool {
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        // Reserve room for Clear; the field itself owns the search affordance.
        let clear_width = ui
            .painter()
            .layout_no_wrap(
                t("spoofer-clear"),
                egui::TextStyle::Button.resolve(ui.style()),
                ui.visuals().text_color(),
            )
            .size()
            .x
            + ui.spacing().button_padding.x * 2.0
            + ui.spacing().item_spacing.x;
        let mut focused = false;
        let field = egui::Frame::new()
            .fill(ui.visuals().text_edit_bg_color())
            .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
            .corner_radius(ui.visuals().widgets.inactive.corner_radius)
            .inner_margin(egui::Margin::symmetric(8, 4))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let (rect, _) =
                        ui.allocate_exact_size(egui::vec2(16.0, 18.0), egui::Sense::hover());
                    let center = rect.center() - egui::vec2(2.0, 2.0);
                    let stroke = egui::Stroke::new(1.4, ui.visuals().weak_text_color());
                    ui.painter().circle_stroke(center, 4.5, stroke);
                    ui.painter().line_segment(
                        [center + egui::vec2(3.0, 3.0), center + egui::vec2(7.0, 7.0)],
                        stroke,
                    );
                    let width = (ui.available_width() - clear_width - 40.0).max(60.0);
                    let response = ui.add(
                        egui::TextEdit::singleline(input)
                            .hint_text(hint)
                            .frame(egui::Frame::NONE)
                            .desired_width(width),
                    );
                    changed |= response.changed();
                    focused = response.has_focus();
                });
            });
        if focused {
            ui.painter().rect_stroke(
                field.response.rect,
                ui.visuals().widgets.inactive.corner_radius,
                egui::Stroke::new(1.0, ui.visuals().selection.stroke.color),
                egui::StrokeKind::Inside,
            );
        }
        if ui.button(t("spoofer-clear")).clicked() {
            input.clear();
            changed = true;
        }
    });
    changed
}

pub(crate) fn image_url(bytes: &[u8]) -> Option<String> {
    use base64::Engine;
    let mime = match image::guess_format(bytes).ok()? {
        image::ImageFormat::Png => "image/png",
        image::ImageFormat::Jpeg => "image/jpeg",
        image::ImageFormat::Gif => "image/gif",
        image::ImageFormat::WebP => "image/webp",
        _ => return None,
    };
    Some(format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    ))
}
