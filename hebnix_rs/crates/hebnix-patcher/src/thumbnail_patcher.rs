//! Persistent, reversible image replacements in thumbnail UPKs. Shared packages
//! are rebuilt from one snapshot so restoring a decal retains its neighbours.
use super::{backup_guard, cosmetic_thumbnail, upk_package::UpkPackage};
use base64::{Engine, engine::general_purpose::STANDARD};
use image::{DynamicImage, RgbaImage};
use serde::{Deserialize, Serialize};
use std::{fs, path::Path};

const EDGE: u32 = 512;

#[derive(Clone, Serialize, Deserialize)]
pub struct Patch {
    pub export: usize,
    pub name: String,
    pub kind: String,
    png: String,
}

impl Patch {
    pub fn png(&self) -> Result<Vec<u8>, String> {
        STANDARD.decode(&self.png).map_err(|e| e.to_string())
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Package {
    pub file: String,
    pub patches: Vec<Patch>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Manifest {
    pub packages: Vec<Package>,
}

impl Manifest {
    pub fn count(&self) -> usize {
        self.packages.iter().map(|p| p.patches.len()).sum()
    }
}

pub fn directory(backups: &Path) -> std::path::PathBuf {
    backups.join("ThumbnailPatcher")
}

/// Experimental GFx menu textures keep their own manifest and snapshots, so
/// restoring thumbnails never touches menu packages and vice versa.
pub fn menu_directory(backups: &Path) -> std::path::PathBuf {
    backups.join("MenuTexturePatcher")
}

fn valid_file(file: &str) -> bool {
    !file.contains(['/', '\\', ':']) && file.to_ascii_lowercase().ends_with(".upk")
}

pub fn load(backups: &Path) -> Result<Manifest, String> {
    load_from(&directory(backups))
}

pub fn menu_load(backups: &Path) -> Result<Manifest, String> {
    load_from(&menu_directory(backups))
}

fn load_from(store: &Path) -> Result<Manifest, String> {
    let path = store.join("patches.json");
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Manifest::default()),
        Err(e) => return Err(format!("Could not read thumbnail patches: {e}")),
    };
    let mut manifest: Manifest = serde_json::from_slice(&bytes)
        .map_err(|e| format!("Could not read thumbnail patches: {e}"))?;
    if manifest.packages.iter().any(|p| !valid_file(&p.file)) {
        return Err("Invalid thumbnail package filename".into());
    }
    manifest.packages.retain(|package| {
        let name = format!("{}.bak", package.file);
        store.join(&name).is_file() || !backup_guard::was_retired(store, Path::new(&name))
    });
    Ok(manifest)
}

/// Fit without stretching or cropping; centre the result on a transparent square.
pub fn square(image: DynamicImage) -> RgbaImage {
    let fitted = image.thumbnail(EDGE, EDGE).to_rgba8();
    let mut output = RgbaImage::new(EDGE, EDGE);
    image::imageops::overlay(
        &mut output,
        &fitted,
        ((EDGE - fitted.width()) / 2) as i64,
        ((EDGE - fitted.height()) / 2) as i64,
    );
    output
}

pub fn import_image(path: &Path) -> Result<Vec<u8>, String> {
    let mut reader = image::ImageReader::open(path)
        .map_err(|e| e.to_string())?
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    cosmetic_thumbnail::preview_png(square(reader.decode().map_err(|e| e.to_string())?))
}

pub struct MenuTexture {
    pub export: usize,
    pub name: String,
    pub size: (u32, u32),
    pub png: Result<Vec<u8>, String>,
}

/// Every Texture2D in a GFx package, with a decoded preview where possible.
pub fn menu_textures(path: &Path) -> Result<Vec<MenuTexture>, String> {
    let upk = UpkPackage::load(path)?;
    let directory = path.parent().ok_or("Menu package has no parent directory")?;
    Ok(upk
        .exports
        .iter()
        .enumerate()
        .filter(|(_, e)| upk.class_of(e).starts_with("Texture2D"))
        .map(|(export, e)| {
            let pixels = cosmetic_thumbnail::texture(&upk, e, directory);
            MenuTexture {
                export,
                name: upk.name_of(e.object_name),
                size: pixels.as_ref().map(|p| p.dimensions()).unwrap_or((0, 0)),
                png: pixels.and_then(cosmetic_thumbnail::preview_png),
            }
        })
        .collect())
}

fn replace_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let temporary = path.with_extension("thumbnail-pending");
    fs::write(&temporary, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    if let Err(e) = fs::rename(&temporary, path) {
        let _ = fs::remove_file(&temporary);
        return Err(format!("{}: {e}", path.display()));
    }
    Ok(())
}

fn snapshot(store: &Path, package: &Package) -> Result<Vec<u8>, String> {
    fs::read(store.join(format!("{}.bak", package.file)))
        .map_err(|e| format!("Original thumbnail backup is unavailable: {e}"))
}

/// The copy of the package as last written with its thumbnails.
fn installed_path(store: &Path, file: &str) -> std::path::PathBuf {
    store.join(format!("{file}.installed"))
}

fn check_live(store: &Path, bytes: &[u8], package: &Package) -> Result<(), String> {
    // an older record kept no copy, so its textures are baked again to compare
    let installed = match fs::read(installed_path(store, &package.file)) {
        Ok(installed) => installed,
        Err(_) => rebuilt(store, package)?,
    };
    if bytes != installed {
        return Err(format!(
            "{} was changed by another patch. Undo that change before editing or restoring its thumbnails.",
            package.file
        ));
    }
    Ok(())
}

fn rebuilt(store: &Path, package: &Package) -> Result<Vec<u8>, String> {
    let original = snapshot(store, package)?;
    if package.patches.is_empty() {
        return Ok(original);
    }
    let path = store.join(format!("{}.bak", package.file));
    let mut upk = UpkPackage::load(&path)?;
    for patch in &package.patches {
        let pixels = image::load_from_memory(&patch.png()?)
            .map_err(|e| e.to_string())?
            .to_rgba8();
        let export = upk
            .exports
            .get(patch.export)
            .ok_or("Thumbnail export is missing")?;
        if !upk.class_of(export).starts_with("Texture2D") {
            return Err("Thumbnail export is not a texture".into());
        }
        let payload = cosmetic_thumbnail::bake_thumbnail(&upk, export, &pixels)?;
        upk.replace_export_payload(patch.export, &payload)?;
    }
    upk.repacked()
}

/// Commit a package and its manifest together, rolling back if state cannot save.
fn commit(
    cooked: &Path,
    store: &Path,
    file: &str,
    before: &[u8],
    after: &[u8],
    manifest: &Manifest,
) -> Result<(), String> {
    let saved = serde_json::to_vec(manifest).map_err(|e| e.to_string())?;
    let installed = installed_path(store, file);
    let previous = fs::read(&installed).ok();
    let undo_installed = || match &previous {
        Some(bytes) => replace_file(&installed, bytes),
        None => fs::remove_file(&installed).map_err(|e| e.to_string()),
    };
    replace_file(&installed, after)?;
    if let Err(error) = replace_file(&cooked.join(file), after) {
        let _ = undo_installed();
        return Err(error);
    }
    if let Err(error) = replace_file(&store.join("patches.json"), &saved) {
        if let Err(rollback) = replace_file(&cooked.join(file), before) {
            return Err(format!(
                "{error}; rollback failed: {rollback}. The original backup has been retained."
            ));
        }
        let _ = undo_installed();
        return Err(error);
    }
    super::upk_history::record(cooked, &cooked.join(file), before, "Texture replacement", None)
}

pub fn apply(
    cooked: &Path,
    backups: &Path,
    file: &str,
    kind: &str,
    name: &str,
    png: &[u8],
) -> Result<Manifest, String> {
    if !valid_file(file) {
        return Err("Invalid thumbnail package filename".into());
    }
    let upk = UpkPackage::load(&cooked.join(file))?;
    let (index, _) = cosmetic_thumbnail::readable_texture(&upk, &cooked.join(file), kind)?;
    let pixels = square(image::load_from_memory(png).map_err(|e| e.to_string())?);
    let change = (index, kind.to_string(), name.to_string(), pixels);
    apply_at(cooked, backups, &directory(backups), &upk, file, vec![change])
}

/// Replace Texture2D exports in a GFx menu package as (export, name, image).
/// Images are stretched over the texture's UV space, as Scaleform samples it.
pub fn menu_apply(
    cooked: &Path,
    backups: &Path,
    file: &str,
    textures: Vec<(usize, String, RgbaImage)>,
) -> Result<Manifest, String> {
    if !valid_file(file) {
        return Err("Invalid menu package filename".into());
    }
    let upk = UpkPackage::load(&cooked.join(file))?;
    let mut changes = Vec::new();
    for (export, name, pixels) in textures {
        if !upk
            .exports
            .get(export)
            .is_some_and(|e| upk.class_of(e).starts_with("Texture2D"))
        {
            return Err(format!("Menu export {export} is not a texture"));
        }
        changes.push((export, format!("menu|{export}"), name, pixels));
    }
    apply_at(cooked, backups, &menu_directory(backups), &upk, file, changes)
}

/// Applies (export, kind, name, image) changes to one package with a single rebuild.
fn apply_at(
    cooked: &Path,
    backups: &Path,
    store: &Path,
    upk: &UpkPackage,
    file: &str,
    changes: Vec<(usize, String, String, RgbaImage)>,
) -> Result<Manifest, String> {
    backup_guard::check_install(cooked, backups)?;
    let mut manifest = load_from(store)?;
    let live = fs::read(cooked.join(file)).map_err(|e| e.to_string())?;
    let mut package = if let Some(existing) = manifest
        .packages
        .iter()
        .find(|p| p.file.eq_ignore_ascii_case(file))
    {
        check_live(store, &live, existing)?;
        existing.clone()
    } else {
        Package {
            file: file.into(),
            patches: Vec::new(),
        }
    };
    let mut patches = Vec::new();
    for (index, kind, name, pixels) in changes {
        let png = cosmetic_thumbnail::preview_png(pixels.clone())?;
        // Validate the texture before creating a backup or modifying the live file.
        cosmetic_thumbnail::bake_thumbnail(upk, &upk.exports[index], &pixels)?;
        patches.push(Patch {
            export: index,
            name,
            kind,
            png: STANDARD.encode(png),
        });
    }
    fs::create_dir_all(store).map_err(|e| e.to_string())?;
    if package.patches.is_empty() {
        replace_file(&store.join(format!("{}.bak", package.file)), &live)?;
    }
    package
        .patches
        .retain(|p| !patches.iter().any(|new| new.export == p.export));
    package.patches.extend(patches);
    let after = rebuilt(store, &package)?;
    manifest
        .packages
        .retain(|p| !p.file.eq_ignore_ascii_case(file));
    manifest.packages.push(package);
    commit(cooked, store, file, &live, &after, &manifest)?;
    Ok(manifest)
}

pub fn restore(
    cooked: &Path,
    backups: &Path,
    file: &str,
    export: usize,
) -> Result<Manifest, String> {
    restore_in(cooked, backups, &directory(backups), file, &[export])
}

pub fn menu_restore(
    cooked: &Path,
    backups: &Path,
    file: &str,
    exports: &[usize],
) -> Result<Manifest, String> {
    restore_in(cooked, backups, &menu_directory(backups), file, exports)
}

fn restore_in(
    cooked: &Path,
    backups: &Path,
    store: &Path,
    file: &str,
    exports: &[usize],
) -> Result<Manifest, String> {
    backup_guard::check_install(cooked, backups)?;
    let mut manifest = load_from(store)?;
    let index = manifest
        .packages
        .iter()
        .position(|p| p.file.eq_ignore_ascii_case(file))
        .ok_or("Thumbnail patch is no longer active")?;
    let package = &mut manifest.packages[index];
    let live = fs::read(cooked.join(&package.file)).map_err(|e| e.to_string())?;
    check_live(store, &live, package)?;
    if !package.patches.iter().any(|p| exports.contains(&p.export)) {
        return Err("Thumbnail patch is no longer active".into());
    }
    package.patches.retain(|p| !exports.contains(&p.export));
    let after = rebuilt(store, package)?;
    if package.patches.is_empty() {
        manifest.packages.remove(index);
    }
    commit(cooked, store, file, &live, &after, &manifest)?;
    Ok(manifest)
}

pub fn restore_all(cooked: &Path, backups: &Path) -> Result<Manifest, String> {
    restore_all_in(cooked, backups, &directory(backups))
}

pub fn menu_restore_all(cooked: &Path, backups: &Path) -> Result<Manifest, String> {
    restore_all_in(cooked, backups, &menu_directory(backups))
}

fn restore_all_in(cooked: &Path, backups: &Path, store: &Path) -> Result<Manifest, String> {
    backup_guard::check_install(cooked, backups)?;
    let mut manifest = load_from(store)?;
    for package in manifest.packages.clone() {
        let live = fs::read(cooked.join(&package.file)).map_err(|e| e.to_string())?;
        check_live(store, &live, &package)?;
        let original = snapshot(store, &package)?;
        manifest.packages.retain(|p| p.file != package.file);
        commit(cooked, store, &package.file, &live, &original, &manifest)?;
    }
    Ok(manifest)
}
