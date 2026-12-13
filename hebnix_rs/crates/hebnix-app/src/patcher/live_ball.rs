//! Immutable ball texture revisions layered over the existing all-mip patcher.
use std::path::Path;
use std::{collections::BTreeMap, fs, io::{Read, Seek, SeekFrom, Write}, path::PathBuf};

const SOURCE: &str = "gameinfo_soccar_SF.upk";
const TEXTURE: &str = "Ball_Default_Textures.Textures.Ball_Default00_D";

#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct PendingStockPatch {
    pub cooked: PathBuf,
    pub name: Option<String>,
    pub image: Option<Vec<u8>>,
}
pub(super) fn pending_path(base: &Path) -> PathBuf { base.join("state/pending-ball-stock.json") }
pub(super) fn queue_stock_patch(base: &Path, cooked: &Path, name: Option<&str>, image: Option<&[u8]>) -> Result<(), String> {
    if name.is_some() != image.is_some() { return Err("Pending ball selection/image mismatch".into()); }
    let pending = PendingStockPatch { cooked: cooked.to_path_buf(), name: name.map(str::to_owned), image: image.map(<[u8]>::to_vec) };
    let path = pending_path(base);
    fs::create_dir_all(path.parent().ok_or("Missing pending ball directory")?).map_err(|e| e.to_string())?;
    super::upk_history::replace(&path, &serde_json::to_vec(&pending).map_err(|e| e.to_string())?)
}

/// Compact copies contain every referenced external mip, but none of the
/// gigabytes between stock cache offsets. No stock file is opened for writing.
fn prepare_private(cooked: &Path, backups: &Path, output: &Path, png: Option<&[u8]>) -> Result<PathBuf, String> {
    use super::upk_package::{UpkPackage, strip};
    if png.is_some() { super::patch_core::standard_ball::validate_standard_tfcs(&cooked.to_string_lossy())?; }
    let backup = super::game_path::resolve(backups, format!("{SOURCE}.bak"));
    let source = if backup.is_file() { backup } else { super::game_path::resolve(cooked, SOURCE) };
    let staged = output.join(SOURCE);
    if let Some(png) = png { super::patch_core::gameinfo::patch_soccar_ball_copy(&source, &staged, png)?; }
    else { fs::copy(&source, &staged).map_err(|e| format!("Cannot copy ball baseline {}: {e}", source.display()))?; }
    let mut p = UpkPackage::load(&staged)?;
    let mut records = Vec::new();
    let mut ranges = BTreeMap::<(String, u64), usize>::new();
    for (i, e) in p.exports.iter().enumerate() {
        if strip(&p.class_of(e)) != "Texture2D" { continue; }
        let (props, _) = p.serialized_props(e)?;
        for r in super::cosmetic_upk::texture_bulk_records(&p, i)? {
            if r.flags & 1 == 0 || r.flags & 32 != 0 || r.size == 0 { continue; }
            let prop = props.iter().find(|v| v.name == "TextureFileCacheName").ok_or("Ball mip has no texture cache")?;
            let cache = p.names.get(p.read_int(e.serial_offset + prop.value_offset)? as usize).ok_or("Invalid ball cache name")?.clone();
            let offset = r.offset.ok_or("Ball mip has no external offset")? as u64;
            ranges.entry((cache.clone(), offset)).and_modify(|size| *size = (*size).max(r.size)).or_insert(r.size);
            records.push((cache, offset, r.offset_field.ok_or("Ball mip has no offset field")?));
        }
    }
    // Keep both stock high-mip chains in the same encoding pass, even when the
    // donor references only one. Only the destination offsets are different.
    if png.is_some() {
        for (file, offset, size, _) in super::patch_core::standard_ball::TFC_ENTRIES {
            ranges.entry((file.trim_end_matches(".tfc").into(), offset)).and_modify(|n| *n = (*n).max(size)).or_insert(size);
        }
    }
    let mut mapping = BTreeMap::new();
    let mut files = BTreeMap::<String, fs::File>::new();
    for ((cache, old), size) in ranges {
        if size > 64 * 1024 * 1024 { return Err("Ball mip exceeds the private cache size limit".into()); }
        let source_path = super::game_path::resolve(cooked, format!("{cache}.tfc"));
        let mut source = fs::File::open(&source_path).map_err(|e| format!("Cannot read ball cache {}: {e}", source_path.display()))?;
        if !files.contains_key(&cache) {
            let target_path = output.join(format!("{cache}.tfc"));
            let mut target = fs::OpenOptions::new().write(true).create_new(true).open(&target_path)
                .map_err(|e| format!("Cannot create private cache {}: {e}", target_path.display()))?;
            let mut header = vec![0; 65_552];
            source.read_exact(&mut header[..16]).map_err(|e| e.to_string())?;
            target.write_all(&header).map_err(|e| e.to_string())?;
            files.insert(cache.clone(), target);
        }
        let mut bytes = vec![0; size];
        let backup = backups.join(format!("{cache}.tfc_{old}.bin"));
        if png.is_none() && backup.is_file() {
            bytes = fs::read(&backup).map_err(|e| format!("Cannot read original ball mip {}: {e}", backup.display()))?;
            if bytes.len() != size { return Err(format!("Original ball mip has the wrong length: {}", backup.display())); }
        } else {
            source.seek(SeekFrom::Start(old)).and_then(|_| source.read_exact(&mut bytes))
                .map_err(|e| format!("Cannot read ball mip {} at {old}: {e}", source_path.display()))?;
        }
        let target = files.get_mut(&cache).unwrap();
        let offset = target.stream_position().map_err(|e| e.to_string())?;
        target.write_all(&bytes).map_err(|e| e.to_string())?;
        mapping.insert((cache, old), offset);
    }
    for file in files.values_mut() { file.sync_all().map_err(|e| e.to_string())?; }
    drop(files);
    for (cache, old, field) in records {
        p.patch(field, &mapping[&(cache, old)].to_le_bytes())?;
    }
    fs::write(&staged, p.repacked()?).map_err(|e| e.to_string())?;
    if let Some(png) = png {
        let slots: Vec<_> = super::patch_core::standard_ball::TFC_ENTRIES.into_iter().map(|(file, old, size, width)|
            (file, mapping[&(file.trim_end_matches(".tfc").into(), old)], size, width)).collect();
        let private_backups = output.join("encoding-backups"); fs::create_dir_all(&private_backups).map_err(|e| e.to_string())?;
        super::patch_core::standard_ball::patch_standard_tfcs_at(&output.to_string_lossy(), &private_backups.to_string_lossy(), png, &slots)?;
    }
    Ok(staged)
}

/// Publish a live-only edit from private files. Offline apply/restore keeps
/// using the original stock writer. The immutable redirect persists on restart.
pub(super) fn patch_live(cooked: &Path, backups: &Path, base: &Path, png: Option<&[u8]>) -> Result<String, String> {
    let output = base.join("live-ball-staging").join(format!("{:016x}", rand::random::<u64>()));
    fs::create_dir_all(&output).map_err(|e| e.to_string())?;
    let result = (|| {
        let source = prepare_private(cooked, backups, &output, png)?;
        let revision = super::decal_patcher::publish_live_asset_from_caches(cooked, base, &source, TEXTURE, "Texture2D", &output)?;
        super::live_cosmetics::refresh_ball(cooked, revision.clone())?;
        Ok(revision)
    })();
    // Only remove this randomly created staging tree after checking its parent.
    if let (Ok(path), Ok(root)) = (output.canonicalize(), base.join("live-ball-staging").canonicalize()) {
        if path != root && path.starts_with(&root) { let _ = fs::remove_dir_all(path); }
    }
    result
}

/// Check before changing any files while the game is running.
pub(super) fn require(cooked: &Path) -> Result<(), String> {
    super::live_cosmetics::require_live_decals(cooked)
        .map_err(|error| error.replace("decals", "ball textures").replace("decal", "ball"))?;
    let p = super::upk_package::UpkPackage::load(&super::game_path::resolve(cooked, SOURCE))?;
    let index = p.find_object(TEXTURE).filter(|i| *i > 0).ok_or("The standard ball diffuse texture is missing")?;
    if super::upk_package::strip(&p.class_of(&p.exports[index as usize - 1])) != "Texture2D" {
        return Err("The standard ball diffuse has the wrong asset class".into());
    }
    Ok(())
}

/// The closed-game writer owns the native texture used by menus and matches.
/// Never republish a live carrier here: an older private override could hide
/// the newly written stock texture on the next launch.
pub(super) fn finish_offline(cooked: &Path, base: &Path, tx: &crossbeam_channel::Sender<crate::messages::AppMsg>) {
    match super::live_cosmetics::forget_ball_when_closed(cooked) {
        Ok(()) => {
            match fs::remove_file(pending_path(base)) {
                Ok(()) => {}, Err(e) if e.kind() == std::io::ErrorKind::NotFound => {},
                Err(error) => { let _ = tx.send(crate::messages::AppMsg::Log(format!("[Ball] Could not clear pending stock patch: {error}"))); }
            }
            let _ = fs::remove_file(base.join("state/pending-ball-stock.png"));
        }
        Err(error) => { let _ = tx.send(crate::messages::AppMsg::Log(format!("[Ball] Stock mipmap pass finished, but clearing the live override failed: {error}"))); }
    }
}

