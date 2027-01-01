//! System font fallbacks for UI text and multilingual player names.
//! Complex-script shaping and bidirectional layout depend on egui.

use std::borrow::Cow;
use std::path::PathBuf;

use eframe::egui;

/// languages the built-in fonts already cover need no fallback
#[cfg(target_os = "linux")]
fn needs_fallback(code: &str) -> bool {
    let lower = code.to_ascii_lowercase();
    let primary = lower.split('-').next().unwrap_or("");
    matches!(
        primary,
        "zh" | "ja" | "ko" | "ar" | "fa" | "ur" | "he" | "th" | "hi" | "mr" | "ne"
    )
}

/// Ask fontconfig for a font matching the language or representative glyph.
#[cfg(target_os = "linux")]
fn fontconfig_match(code: &str) -> Option<PathBuf> {
    let pattern = match code {
        "symbols" => ":charset=2605".to_owned(),
        "emoji" => ":charset=1f600".to_owned(),
        _ => format!(":lang={code}"),
    };
    let output = std::process::Command::new("fc-match")
        .args(["-f", "%{file}", &pattern])
        .output()
        .ok()?;
    let file = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (output.status.success() && !file.is_empty()).then(|| PathBuf::from(file))
}

#[cfg(target_os = "linux")]
fn fallback_bytes(code: &str) -> Option<Cow<'static, [u8]>> {
    if !needs_fallback(code) && !matches!(code, "symbols" | "emoji") {
        return None;
    }
    let bytes = fontconfig_match(code).and_then(|path| map_font(&path));
    if bytes.is_none() {
        tracing::warn!("i18n: no system font found for `{code}`, glyphs may be missing");
    }
    bytes.map(Cow::Borrowed)
}

#[cfg(not(target_os = "linux"))]
fn candidates(code: &str) -> &'static [&'static str] {
    let lower = code.to_ascii_lowercase();
    let primary = lower.split('-').next().unwrap_or("");
    match primary {
        "zh" if lower.contains("hant") || lower.ends_with("-tw") || lower.ends_with("-hk") => {
            &["msjh.ttc", "msyh.ttc", "simsun.ttc"]
        }
        "zh" => &["msyh.ttc", "msjh.ttc", "simsun.ttc"],
        "ja" => &["YuGothR.ttc", "meiryo.ttc", "msgothic.ttc"],
        "ko" => &["malgun.ttf", "batang.ttc"],
        "ar" | "fa" | "ur" | "he" => &["segoeui.ttf", "arial.ttf"],
        "th" => &["leelawui.ttf", "tahoma.ttf"],
        "hi" | "mr" | "ne" => &["Nirmala.ttc", "mangal.ttf"],
        "symbols" => &["seguisym.ttf"],
        "emoji" => &["seguiemj.ttf"],
        _ => &[],
    }
}

#[cfg(not(target_os = "linux"))]
fn fonts_dir() -> PathBuf {
    let windir = std::env::var_os("WINDIR")
        .or_else(|| std::env::var_os("SystemRoot"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    windir.join("Fonts")
}

/// Maps a system font file instead of reading it: the nine fallbacks add up to ~86 MB, which
/// as heap copies stayed resident for the whole run. A mapping is paged in as glyphs need it
/// and kept for the run, so rebuilding the font set later reuses it.
fn map_font(path: &std::path::Path) -> Option<&'static [u8]> {
    static MAPPED: std::sync::Mutex<Vec<(PathBuf, &'static [u8])>> = std::sync::Mutex::new(Vec::new());
    let mut mapped = MAPPED.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some((_, bytes)) = mapped.iter().find(|(known, _)| known == path) {
        return Some(bytes);
    }
    let file = std::fs::File::open(path).ok()?;
    // SAFETY: installed system fonts, which updates replace rather than rewrite
    let map = Box::leak(Box::new(unsafe { memmap2::Mmap::map(&file) }.ok()?));
    let bytes: &'static [u8] = &map[..];
    mapped.push((path.to_path_buf(), bytes));
    Some(bytes)
}

#[cfg(not(target_os = "linux"))]
fn fallback_bytes(code: &str) -> Option<Cow<'static, [u8]>> {
    let dir = fonts_dir();
    candidates(code)
        .iter()
        .find_map(|file| map_font(&dir.join(file)))
        .map(Cow::Borrowed)
}

/// Keep theme fonts first and prefer the active language for shared glyphs.
pub fn add_fallbacks(fonts: &mut egui::FontDefinitions) {
    let code = super::current();
    for language in std::iter::once(code.as_str()).chain([
        "zh", "zh-Hant", "ja", "ko", "th", "hi", "ar", "symbols", "emoji",
    ]) {
        if fonts
            .font_data
            .contains_key(&format!("i18n-fallback-{language}"))
        {
            continue;
        }
        let Some(bytes) = fallback_bytes(language) else {
            continue;
        };
        if fonts
            .font_data
            .values()
            .any(|font| font.font.as_ref() == &*bytes)
        {
            continue;
        }
        let name = format!("i18n-fallback-{language}");
        let data = match bytes {
            Cow::Borrowed(bytes) => egui::FontData::from_static(bytes),
            Cow::Owned(bytes) => egui::FontData::from_owned(bytes),
        };
        fonts.font_data.insert(name.clone(), data.into());
        for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
            fonts.families.entry(family).or_default().push(name.clone());
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    /// Read into the heap, the fallback fonts stay there for the whole run.
    #[test]
    fn fallback_fonts_are_mapped_not_copied() {
        let Some(first) = fallback_bytes("symbols") else { return };
        assert!(matches!(first, Cow::Borrowed(_)), "the font was copied into the heap");
        let second = fallback_bytes("symbols").unwrap();
        assert_eq!(first.as_ptr(), second.as_ptr(), "one mapping per file");
    }
}
