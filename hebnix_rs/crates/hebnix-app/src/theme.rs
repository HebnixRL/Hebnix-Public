//! themes: built-in Dark/Light plus user themes from themes/ (toml palettes
//! over a dark or light base).

use std::path::Path;

use eframe::egui::{self, Color32};
use serde::Deserialize;

mod presentation;
pub use presentation::*;

#[derive(Clone)]
pub(crate) struct WebFont {
    pub family: String,
    pub version: u64,
    pub bytes: Option<std::sync::Arc<Vec<u8>>>,
}
pub(crate) fn web_font(ctx: &egui::Context) -> Option<WebFont> {
    ctx.data(|data| data.get_temp(egui::Id::new("hebnix.web.font")))
}

/// a user theme file, see examples/themes/ for the format
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ThemeFile {
    /// Absent/1 keeps the original renderer. New presentation is opt-in only.
    pub schema_version: Option<u32>,
    #[serde(default)]
    pub layout: ThemeLayout,
    #[serde(default)]
    pub typography: ThemeTypography,
    #[serde(default)]
    pub components: ThemeComponents,
    #[serde(default)]
    pub pages: ThemePages,
    #[serde(default)]
    pub assets: ThemeAssets,
    #[serde(default)]
    pub base: String,
    #[serde(default)]
    pub colors: ThemeColors,
    /// optional font name. matches a filename in fonts/, not case sensitive.
    /// leave blank to use the default font.
    #[serde(default)]
    pub font: Option<String>,
    /// Where to download `font` from when it isn't installed. Asks the user first.
    #[serde(default)]
    pub font_source: Option<crate::fonts::FontSource>,
    /// Optional global UI behaviour and sizing overrides.
    #[serde(default)]
    pub style: ThemeStyle,
    /// Optional per-interaction-state widget styling.
    #[serde(default)]
    pub widgets: ThemeWidgets,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ThemeStyle {
    pub window_corner_radius: Option<u8>,
    pub menu_corner_radius: Option<u8>,
    pub widget_corner_radius: Option<u8>,
    pub window_stroke: Option<String>,
    pub window_stroke_width: Option<f32>,
    pub selection_stroke: Option<String>,
    pub selection_stroke_width: Option<f32>,
    pub item_spacing_x: Option<f32>,
    pub item_spacing_y: Option<f32>,
    pub button_padding_x: Option<f32>,
    pub button_padding_y: Option<f32>,
    pub indent: Option<f32>,
    pub interact_height: Option<f32>,
    pub slider_width: Option<f32>,
    pub text_edit_width: Option<f32>,
    pub animation_time: Option<f32>,
    pub button_frame: Option<bool>,
    pub collapsing_header_frame: Option<bool>,
    pub indent_has_left_vline: Option<bool>,
    pub striped: Option<bool>,
    pub slider_trailing_fill: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ThemeWidgets {
    #[serde(default)]
    pub noninteractive: ThemeWidgetState,
    #[serde(default)]
    pub inactive: ThemeWidgetState,
    #[serde(default)]
    pub hovered: ThemeWidgetState,
    #[serde(default)]
    pub active: ThemeWidgetState,
    #[serde(default)]
    pub open: ThemeWidgetState,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ThemeWidgetState {
    pub bg_fill: Option<String>,
    pub weak_bg_fill: Option<String>,
    pub bg_stroke: Option<String>,
    pub bg_stroke_width: Option<f32>,
    pub fg_stroke: Option<String>,
    pub fg_stroke_width: Option<f32>,
    pub corner_radius: Option<u8>,
    pub expansion: Option<f32>,
}

/// look for a .ttf or .otf in fonts_dir with this name
pub fn find_font_file(fonts_dir: &Path, name: &str) -> Option<std::path::PathBuf> {
    for ext in ["ttf", "otf"] {
        let candidate = fonts_dir.join(format!("{name}.{ext}"));
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    let entries = std::fs::read_dir(fonts_dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        let is_font = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("ttf") || e.eq_ignore_ascii_case("otf"))
            .unwrap_or(false);
        if !is_font {
            continue;
        }
        if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
            // exact stem, or a family name followed by a variant suffix:
            // "Lexend" matches "Lexend-VariableFont_wght.ttf"
            let (stem, name_lc) = (stem.to_ascii_lowercase(), name.to_ascii_lowercase());
            let variant = stem.strip_prefix(name_lc.as_str()).is_some_and(|rest| {
                matches!(rest.chars().next(), Some('-' | '_' | ' '))
            });
            if stem == name_lc || variant {
                return Some(path);
            }
        }
    }
    None
}

/// stems of the .ttf/.otf files in fonts_dir, sorted (Linux overlay font picker, theme editor)
pub fn list_fonts(fonts_dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(fonts_dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("ttf") || e.eq_ignore_ascii_case("otf"))
        })
        .filter_map(|path| path.file_stem().and_then(|s| s.to_str()).map(str::to_owned))
        .collect();
    names.sort_by_key(|name| name.to_lowercase());
    names.dedup();
    names
}

/// switches the app's font to whatever's in fonts_dir. falls back to the
/// default font if nothing's set or the file isn't there.
pub fn apply_font(ctx: &egui::Context, fonts_dir: &Path, font_name: Option<&str>) {
    ctx.set_fonts(theme_fonts(fonts_dir, font_name, false));
}


fn theme_fonts(fonts_dir: &Path, font_name: Option<&str>, bundled: bool) -> egui::FontDefinitions {
    let mut fonts = egui::FontDefinitions::default();

    if let Some(name) = font_name {
        let data = crate::fonts::resolve(fonts_dir, name)
            .map(|(bytes, index)| egui::FontData { index, ..egui::FontData::from_owned(bytes) })
            .or_else(|| (bundled && name.eq_ignore_ascii_case("Barlow-Medium")).then(||
                egui::FontData::from_static(include_bytes!("../../../examples/fonts/Barlow-Medium.ttf"))));
        if let Some(data) = data {
                fonts
                    .font_data
                    .insert(name.to_owned(), data.into());
                fonts
                    .families
                    .entry(egui::FontFamily::Proportional)
                    .or_default()
                    .insert(0, name.to_owned());
        }
    }

    // glyph fallbacks for the active language go last, behind the theme font
    crate::i18n::fonts::add_fallbacks(&mut fonts);

    fonts
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ThemeColors {
    pub accent: Option<String>,
    pub window_bg: Option<String>,
    pub panel_bg: Option<String>,
    pub widget_bg: Option<String>,
    pub extreme_bg: Option<String>,
    pub faint_bg: Option<String>,
    pub code_bg: Option<String>,
    pub text_edit_bg: Option<String>,
    pub text: Option<String>,
    pub weak_text: Option<String>,
    pub selection_text: Option<String>,
    pub hyperlink: Option<String>,
    pub warn: Option<String>,
    pub error: Option<String>,
}

fn apply_widget_state(target: &mut egui::style::WidgetVisuals, source: &ThemeWidgetState) {
    if let Some(color) = source.bg_fill.as_deref().and_then(parse_color) {
        target.bg_fill = color;
    }
    if let Some(color) = source.weak_bg_fill.as_deref().and_then(parse_color) {
        target.weak_bg_fill = color;
    }
    if let Some(color) = source.bg_stroke.as_deref().and_then(parse_color) {
        target.bg_stroke.color = color;
    }
    if let Some(width) = source.bg_stroke_width {
        target.bg_stroke.width = width.max(0.0);
    }
    if let Some(color) = source.fg_stroke.as_deref().and_then(parse_color) {
        target.fg_stroke.color = color;
    }
    if let Some(width) = source.fg_stroke_width {
        target.fg_stroke.width = width.max(0.0);
    }
    if let Some(radius) = source.corner_radius {
        target.corner_radius = egui::CornerRadius::same(radius);
    }
    if let Some(expansion) = source.expansion {
        target.expansion = expansion.max(0.0);
    }
}

pub(crate) fn parse_color(s: &str) -> Option<Color32> {
    let s = s.trim().trim_start_matches('#');
    if !s.is_ascii() { return None; }
    let bytes = match s.len() {
        6 => {
            let r = u8::from_str_radix(&s[0..2], 16).ok()?;
            let g = u8::from_str_radix(&s[2..4], 16).ok()?;
            let b = u8::from_str_radix(&s[4..6], 16).ok()?;
            (r, g, b, 255)
        }
        8 => {
            let r = u8::from_str_radix(&s[0..2], 16).ok()?;
            let g = u8::from_str_radix(&s[2..4], 16).ok()?;
            let b = u8::from_str_radix(&s[4..6], 16).ok()?;
            let a = u8::from_str_radix(&s[6..8], 16).ok()?;
            (r, g, b, a)
        }
        _ => return None,
    };
    Some(Color32::from_rgba_unmultiplied(
        bytes.0, bytes.1, bytes.2, bytes.3,
    ))
}

/// A lower-glare light palette. This remains recognisably light, but avoids
/// egui's near-white default surfaces and gives panels/widgets more depth.
fn muted_light_visuals() -> egui::Visuals {
    let mut visuals = egui::Visuals::light();
    visuals.window_fill = Color32::from_rgb(0xd8, 0xda, 0xdd);
    visuals.panel_fill = Color32::from_rgb(0xcf, 0xd2, 0xd6);
    visuals.extreme_bg_color = Color32::from_rgb(0xc2, 0xc6, 0xcb);
    visuals.faint_bg_color = Color32::from_rgb(0xc9, 0xcc, 0xd1);
    visuals.code_bg_color = Color32::from_rgb(0xc4, 0xc8, 0xcd);
    visuals.text_edit_bg_color = Some(Color32::from_rgb(0xc7, 0xca, 0xcf));

    let widget_bg = Color32::from_rgb(0xc5, 0xc9, 0xce);
    for widget in [
        &mut visuals.widgets.noninteractive,
        &mut visuals.widgets.inactive,
        &mut visuals.widgets.open,
    ] {
        widget.bg_fill = widget_bg;
        widget.weak_bg_fill = widget_bg;
    }
    visuals.widgets.hovered.bg_fill = Color32::from_rgb(0xb6, 0xc5, 0xd4);
    visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(0xb6, 0xc5, 0xd4);
    visuals.widgets.active.bg_fill = Color32::from_rgb(0x9f, 0xb6, 0xca);
    visuals.widgets.active.weak_bg_fill = Color32::from_rgb(0x9f, 0xb6, 0xca);
    visuals
}

/// scale alpha on every bg fill to make the window translucent. call after
/// apply_theme (its reset stops this compounding). needs the viewport made
/// with_transparent(true).
pub fn apply_window_opacity(ctx: &egui::Context, opacity: f32) {
    let o = opacity.clamp(0.5, 1.0);
    ctx.data_mut(|d| d.insert_temp(egui::Id::new("hebnix.theme.opacity"), o));
    if o >= 0.995 {
        return;
    }
    let scale = |c: Color32| -> Color32 {
        Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (c.a() as f32 * o) as u8)
    };
    let theme = ctx.theme();
    ctx.style_mut_of(theme, |style| {
        let v = &mut style.visuals;
        v.window_fill = scale(v.window_fill);
        v.panel_fill = scale(v.panel_fill);
        v.extreme_bg_color = scale(v.extreme_bg_color);
        v.faint_bg_color = scale(v.faint_bg_color);
        for w in [
            &mut v.widgets.noninteractive,
            &mut v.widgets.inactive,
            &mut v.widgets.open,
        ] {
            w.bg_fill = scale(w.bg_fill);
            w.weak_bg_fill = scale(w.weak_bg_fill);
        }
    });
}

/// theme names: built-ins + themes/*.toml stems
pub fn list_themes(themes_dir: &Path) -> Vec<String> {
    let mut names = vec!["Dark".to_string(), "Light".to_string()];
    if let Ok(entries) = std::fs::read_dir(themes_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().map(|e| e == "toml").unwrap_or(false) {
                if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                    names.push(stem.to_string());
                }
            }
        }
    }
    names
}

/// The font a theme asks for and where it can be downloaded, without applying the theme.
pub fn theme_font(themes_dir: &Path, name: &str) -> Option<(String, Option<crate::fonts::FontSource>)> {
    if name == "Dark" || name == "Light" {
        return None;
    }
    let text = std::fs::read_to_string(themes_dir.join(format!("{name}.toml"))).ok()?;
    let theme = parse_theme(&text).ok()?;
    Some((theme.font.filter(|font| !font.trim().is_empty())?, theme.font_source))
}

const WIDGET_OVERRIDES: &str = "theme_widget_overrides";

/// The equipped theme's own [widgets] colours, so restyled scopes can leave those alone.
pub fn widget_overrides(ctx: &egui::Context) -> ThemeWidgets {
    ctx.data(|d| d.get_temp(egui::Id::new(WIDGET_OVERRIDES))).unwrap_or_default()
}

/// apply a theme by name. Errs (for the caller to log) if the file is
/// missing/invalid, caller falls back to Dark.
pub fn apply_theme(
    ctx: &egui::Context,
    themes_dir: &Path,
    fonts_dir: &Path,
    name: &str,
) -> Result<(), String> {
    // Validate before touching the context, so a failed theme cannot half-apply.
    let loaded = if name == "Dark" || name == "Light" {
        None
    } else {
        let text = std::fs::read_to_string(themes_dir.join(format!("{name}.toml")))
            .map_err(|e| format!("Theme file '{name}.toml' is missing: {e}"))?;
        Some(parse_theme(&text)?)
    };
    prepare_presentation(ctx, loaded.as_ref(), themes_dir)?;
    let font = loaded.as_ref().and_then(|theme| theme.font.as_ref()).filter(|font| !font.is_empty()).map(|family| {
        use std::hash::{Hash, Hasher};
        let bytes = find_font_file(fonts_dir, family).and_then(|path| std::fs::read(path).ok()).map(std::sync::Arc::new);
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        family.hash(&mut hash); bytes.hash(&mut hash);
        WebFont { family: family.clone(), version: hash.finish(), bytes }
    });
    ctx.data_mut(|data| {
        let id = egui::Id::new("hebnix.web.font");
        if let Some(font) = font { data.insert_temp(id, font); } else { data.remove::<WebFont>(id); }
    });
    let widgets = loaded.as_ref().map(|theme| theme.widgets.clone()).unwrap_or_default();
    ctx.data_mut(|d| d.insert_temp(egui::Id::new(WIDGET_OVERRIDES), widgets));
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        ctx.style_mut_of(theme, |style| {
            // thin floating bars that widen a little on hover
            let scroll = &mut style.spacing.scroll;
            scroll.floating = true;
            scroll.foreground_color = true;
            scroll.bar_width = 4.0;
            scroll.floating_width = 2.0;
            scroll.bar_inner_margin = 0.0;
            scroll.bar_outer_margin = 0.0;
            scroll.handle_min_length = 28.0;
        });
    }
    match name {
        "Dark" => {
            ctx.set_theme(egui::Theme::Dark);
            ctx.set_visuals_of(egui::Theme::Dark, near_black_visuals());
            apply_font(ctx, fonts_dir, None);
            Ok(())
        }
        "Light" => {
            ctx.set_theme(egui::Theme::Light);
            ctx.set_visuals_of(egui::Theme::Light, muted_light_visuals());
            apply_font(ctx, fonts_dir, None);
            Ok(())
        }
        _ => {
            let theme = loaded.as_ref().expect("user theme was loaded above");

            let (base_theme, mut visuals) = if theme.base.eq_ignore_ascii_case("light") {
                (egui::Theme::Light, muted_light_visuals())
            } else {
                (egui::Theme::Dark, egui::Visuals::dark())
            };

            let c = &theme.colors;
            if let Some(col) = c.window_bg.as_deref().and_then(parse_color) {
                visuals.window_fill = col;
                visuals.extreme_bg_color = col.gamma_multiply(0.7);
            }
            if let Some(col) = c.panel_bg.as_deref().and_then(parse_color) {
                visuals.panel_fill = col;
                visuals.faint_bg_color = col.gamma_multiply(1.2);
            }
            if let Some(col) = c.widget_bg.as_deref().and_then(parse_color) {
                visuals.widgets.inactive.bg_fill = col;
                visuals.widgets.inactive.weak_bg_fill = col;
                visuals.widgets.noninteractive.bg_fill = col;
                visuals.widgets.noninteractive.weak_bg_fill = col;
                visuals.widgets.open.bg_fill = col;
                visuals.widgets.open.weak_bg_fill = col;
            }
            if let Some(col) = c.extreme_bg.as_deref().and_then(parse_color) {
                visuals.extreme_bg_color = col;
            }
            if let Some(col) = c.faint_bg.as_deref().and_then(parse_color) {
                visuals.faint_bg_color = col;
            }
            if let Some(col) = c.code_bg.as_deref().and_then(parse_color) {
                visuals.code_bg_color = col;
            }
            if let Some(col) = c.text_edit_bg.as_deref().and_then(parse_color) {
                visuals.text_edit_bg_color = Some(col);
            }
            if let Some(col) = c.accent.as_deref().and_then(parse_color) {
                visuals.selection.bg_fill = col;
                visuals.hyperlink_color = col;
                visuals.widgets.hovered.bg_fill = col.gamma_multiply(0.85);
                visuals.widgets.hovered.weak_bg_fill = col.gamma_multiply(0.85);
                visuals.widgets.active.bg_fill = col;
                visuals.widgets.active.weak_bg_fill = col;
            }
            if let Some(col) = c.text.as_deref().and_then(parse_color) {
                visuals.override_text_color = Some(col);
            }
            if let Some(col) = c.weak_text.as_deref().and_then(parse_color) {
                visuals.weak_text_color = Some(col);
            }
            if let Some(col) = c.selection_text.as_deref().and_then(parse_color) {
                visuals.selection.stroke.color = col;
            }
            if let Some(col) = c.hyperlink.as_deref().and_then(parse_color) {
                visuals.hyperlink_color = col;
            }
            if let Some(col) = c.warn.as_deref().and_then(parse_color) {
                visuals.warn_fg_color = col;
            }
            if let Some(col) = c.error.as_deref().and_then(parse_color) {
                visuals.error_fg_color = col;
            }

            let s = &theme.style;
            if let Some(radius) = s.window_corner_radius {
                visuals.window_corner_radius = egui::CornerRadius::same(radius);
            }
            if let Some(radius) = s.menu_corner_radius {
                visuals.menu_corner_radius = egui::CornerRadius::same(radius);
            }
            if let Some(radius) = s.widget_corner_radius {
                for widget in [
                    &mut visuals.widgets.noninteractive,
                    &mut visuals.widgets.inactive,
                    &mut visuals.widgets.hovered,
                    &mut visuals.widgets.active,
                    &mut visuals.widgets.open,
                ] {
                    widget.corner_radius = egui::CornerRadius::same(radius);
                }
            }
            if let Some(col) = s.window_stroke.as_deref().and_then(parse_color) {
                visuals.window_stroke.color = col;
            }
            if let Some(width) = s.window_stroke_width {
                visuals.window_stroke.width = width.max(0.0);
            }
            if let Some(col) = s.selection_stroke.as_deref().and_then(parse_color) {
                visuals.selection.stroke.color = col;
            }
            if let Some(width) = s.selection_stroke_width {
                visuals.selection.stroke.width = width.max(0.0);
            }
            if let Some(value) = s.button_frame {
                visuals.button_frame = value;
            }
            if let Some(value) = s.collapsing_header_frame {
                visuals.collapsing_header_frame = value;
            }
            if let Some(value) = s.indent_has_left_vline {
                visuals.indent_has_left_vline = value;
            }
            if let Some(value) = s.striped {
                visuals.striped = value;
            }
            if let Some(value) = s.slider_trailing_fill {
                visuals.slider_trailing_fill = value;
            }

            apply_widget_state(
                &mut visuals.widgets.noninteractive,
                &theme.widgets.noninteractive,
            );
            apply_widget_state(&mut visuals.widgets.inactive, &theme.widgets.inactive);
            apply_widget_state(&mut visuals.widgets.hovered, &theme.widgets.hovered);
            apply_widget_state(&mut visuals.widgets.active, &theme.widgets.active);
            apply_widget_state(&mut visuals.widgets.open, &theme.widgets.open);

            ctx.set_theme(base_theme);
            ctx.set_visuals_of(base_theme, visuals);
            ctx.style_mut_of(base_theme, |style| {
                if let Some(value) = s.item_spacing_x {
                    style.spacing.item_spacing.x = value.max(0.0);
                }
                if let Some(value) = s.item_spacing_y {
                    style.spacing.item_spacing.y = value.max(0.0);
                }
                if let Some(value) = s.button_padding_x {
                    style.spacing.button_padding.x = value.max(0.0);
                }
                if let Some(value) = s.button_padding_y {
                    style.spacing.button_padding.y = value.max(0.0);
                }
                if let Some(value) = s.indent {
                    style.spacing.indent = value.max(0.0);
                }
                if let Some(value) = s.interact_height {
                    style.spacing.interact_size.y = value.max(0.0);
                }
                if let Some(value) = s.slider_width {
                    style.spacing.slider_width = value.max(0.0);
                }
                if let Some(value) = s.text_edit_width {
                    style.spacing.text_edit_width = value.max(0.0);
                }
                if let Some(value) = s.animation_time {
                    style.animation_time = value.max(0.0);
                }
            });
            ctx.set_fonts(theme_fonts(fonts_dir, theme.font.as_deref(), theme.schema_version == Some(2)));
            apply_presentation_style(ctx, theme);
            Ok(())
        }
    }
}

/// The built-in Dark: egui's dark visuals with the greys pushed close to black.
fn near_black_visuals() -> egui::Visuals {
    let mut v = egui::Visuals::dark();
    let grey = |n: u8| egui::Color32::from_gray(n);
    v.panel_fill = grey(12);
    v.window_fill = grey(14);
    v.extreme_bg_color = grey(6);
    v.faint_bg_color = grey(18);
    v.widgets.noninteractive.bg_fill = grey(14);
    v.widgets.noninteractive.weak_bg_fill = grey(14);
    v.widgets.noninteractive.bg_stroke.color = grey(38);
    v.widgets.inactive.bg_fill = grey(32);
    v.widgets.inactive.weak_bg_fill = grey(32);
    v.widgets.hovered.bg_fill = grey(44);
    v.widgets.hovered.weak_bg_fill = grey(44);
    v.widgets.active.bg_fill = grey(38);
    v.widgets.active.weak_bg_fill = grey(38);
    v
}
