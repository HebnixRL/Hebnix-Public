use crate::{game_path, title_patcher::{self, abc, movie}, upk_package::UpkPackage, workshop_menu_ui::Movie};
use std::path::Path;
type R<T> = Result<T, String>;
pub const FILES: &[(&str, &str)] = &[("GFX_Hud_SF.upk", "GFX_Hud.HUD"), ("GFX_WinnerMenu_SF.upk", "GFX_WinnerMenu.WinnerMenu")];
pub fn prepare(cooked: &Path, file: &str, baseline: Option<&[u8]>) -> R<(String, Vec<u8>, Vec<u8>)> {
    let (_, export) = FILES.iter().find(|(name, _)| *name == file).ok_or("Unknown live movie package")?;
    let mut package = UpkPackage::load(&game_path::resolve(cooked, file))?;
    let index = package.find_object(export).filter(|i| *i > 0).ok_or("Missing live movie export")? as usize - 1;
    // The journal records the movie without Titles or Rank display; recovery puts them back on top.
    if let Some(bottom) = title_patcher::ui_layers(cooked, file, &package, index)?.last() {
        package.replace_export_payload(index, &bottom.original)?;
    }
    if let Some(baseline) = baseline { package.replace_export_payload(index, baseline)?; }
    let entry = &package.exports[index];
    let before = package.image[entry.serial_offset..entry.serial_offset + entry.serial_size].to_vec();
    let descriptor = if file == FILES[0].0 {
        Movie { package: FILES[0].0, export: FILES[0].1, patched: include_bytes!("../../../hebnix-app/assets/chat-paste/chat_paste_ui.swf"), vanilla: "2ff1feb78cd58b0732b0906e4f7a4bbb14bdf7441223d8972a8ec14741d561f8" }
    } else {
        Movie { package: FILES[1].0, export: FILES[1].1, patched: include_bytes!("../../../hebnix-app/assets/instant-suite/winner_menu_ui.swf"), vanilla: "28f28cd0d1f94f3d4926a381a903514b4b14d69b90ad73a1676cd1b19cf60069" }
    };
    let current = descriptor.movie(&package)?;
    let (contains_hook, mut desired) = if file == FILES[0].0 {
        let found = std::cell::Cell::new(false);
        movie::rewrite(&current, &|data| { if abc::has_chat_paste(data)? { found.set(true); } Ok(None) })?;
        (found.get(), current.clone())
    } else {
        let found = std::cell::Cell::new(false);
        movie::rewrite(&current, &|data| { if abc::instant_suite_hook(data)?.is_some() { found.set(true); } Ok(None) })?;
        (found.get(), current.clone())
    };
    if !contains_hook {
        if crate::workshop_menu_ui::digest(&current) == descriptor.vanilla { desired = descriptor.patched.to_vec(); }
        else {
            let original = descriptor.recover_original(cooked, &cooked.join("Backups"), &package).ok_or("Cannot identify the original movie for live Game Mods")?;
            desired = if file == FILES[0].0 { movie::install_chat_paste(&current, &original, descriptor.patched)? }
                else { movie::apply_template(&current, &original, descriptor.patched)? }.ok_or("Live movie code block not found")?;
        }
    }
    if file == FILES[0].0 {
        if let Some((updated, _)) = movie::rewrite(&desired, &abc::live_chat_paste)? { desired = updated; }
        // Remove the retired native-swap aliases and install the HUD-local helper.
        desired = super::boost_movie::apply(&desired, false)?;
        desired = movie::live_boost(&desired, true)?;
    } else if let Some((updated, _)) = movie::rewrite(&desired, &|data| abc::instant_suite_bridge(data, true))? { desired = updated; }
    descriptor.replace_movie(&mut package, &desired)?;
    let entry = &package.exports[index];
    let after = package.image[entry.serial_offset..entry.serial_offset + entry.serial_size].to_vec();
    Ok((export.to_string(), before, after))
}

/// False when the movie holds none of the code a journal can own: the game files
/// were verified or updated, or the package was restored from a clean backup.
pub fn holds_live_code(package: &UpkPackage, file: &str) -> R<bool> {
    let (file, path) = FILES.iter().find(|(name, _)| *name == file).copied().ok_or("Unknown live movie")?;
    let current = Movie { package: file, export: path, patched: &[], vanilla: "" }.movie(package)?;
    let hud = file == FILES[0].0;
    let found = std::cell::Cell::new(false);
    movie::rewrite(&current, &|data| {
        if if hud { abc::has_chat_paste(data)? } else { abc::instant_suite_hook(data)?.is_some() } { found.set(true); }
        Ok(None)
    })?;
    Ok(found.get() || (hud && (super::boost_movie::enabled(&current)? || movie::live_boost(&current, false)? != current)))
}

/// Rebase only the journal-owned movie delta onto a changed export. Named ABC
/// blocks and their template edits are verified; unrelated tags/blocks survive.
pub fn rebase_owned(
    package: &mut UpkPackage, file: &str, before: &[u8], after: &[u8],
) -> R<(Vec<u8>, Vec<u8>)> {
    let (file, path) = FILES.iter().find(|(name, _)| *name == file).copied().ok_or("Unknown live movie")?;
    let descriptor = Movie { package: file, export: path, patched: &[], vanilla: "" };
    let index = package.find_object(path).filter(|i| *i > 0).ok_or("Missing live movie export")? as usize - 1;
    let entry = &package.exports[index];
    let current = package.image[entry.serial_offset..entry.serial_offset + entry.serial_size].to_vec();
    let result = (|| {
        package.replace_export_payload(index, before)?;
        let stock_movie = descriptor.movie(package)?;
        package.replace_export_payload(index, after)?;
        let live_movie = descriptor.movie(package)?;
        package.replace_export_payload(index, &current)?;
        let current_movie = descriptor.movie(package)?;
        let (disabled, enabled) = rebase_movies(file, &current_movie, &stock_movie, &live_movie)?;
        let mut exports = Vec::new();
        for desired in [disabled, enabled] {
            package.replace_export_payload(index, &current)?;
            descriptor.replace_movie(package, &desired)?;
            let entry = &package.exports[index];
            exports.push(package.image[entry.serial_offset..entry.serial_offset + entry.serial_size].to_vec());
        }
        Ok((exports.remove(0), exports.remove(0)))
    })();
    // The caller stages either variant only after journalling both results.
    package.replace_export_payload(index, &current)?;
    result
}

fn rebase_movies(file: &str, current: &[u8], before: &[u8], after: &[u8]) -> R<(Vec<u8>, Vec<u8>)> {
    let (mut disabled, mut enabled) = rebase_code(file, current, before, after)?;
    if file == FILES[0].0 {
        let old = super::boost_movie::enabled(before)?;
        let new = super::boost_movie::enabled(after)?;
        if old != new {
            disabled = super::boost_movie::apply(&disabled, old)?;
            enabled = super::boost_movie::apply(&enabled, new)?;
        }
    }
    Ok((disabled, enabled))
}

fn rebase_code(file: &str, current: &[u8], before: &[u8], after: &[u8]) -> R<(Vec<u8>, Vec<u8>)> {
    let normal = (|| {
        let disabled = movie::apply_template(current, after, before)?.unwrap_or_else(|| current.to_vec());
        let enabled = movie::apply_template(current, before, after)?.unwrap_or_else(|| current.to_vec());
        Ok((disabled, enabled))
    })();
    if normal.is_ok() || file != FILES[0].0 { return normal; }
    // Older Chat Paste/boost repairs can put the standalone HUD hook back over
    // the journal's live-gated hook. It is a known third state, not a conflicting
    // user edit. Match its target ABC exactly before replacing that block; the
    // movie merger still preserves unrelated tags and rejects changed HUD code.
    let standalone = include_bytes!("../../../hebnix-app/assets/chat-paste/chat_paste_ui.swf");
    let disabled = movie::apply_template(current, standalone, before)?
        .unwrap_or_else(|| current.to_vec());
    let enabled = movie::apply_template(current, standalone, after)?
        .unwrap_or_else(|| current.to_vec());
    Ok((disabled, enabled))
}
