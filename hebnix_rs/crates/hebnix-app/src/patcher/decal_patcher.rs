// crates/hebnix-app/src/decal_patcher.rs
use crate::i18n::{t, t_args};
use crossbeam_channel::Sender;
use eframe::egui;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::config::{Config, PatchSource};
use crate::messages::AppMsg;
use crate::patch_core::upk;
use crate::patcher::{catalog::PatchCatalog, patch_source_selector};
use crate::patcher::upk_package::UpkPackage;

// UPK magic constant
const UPK_MAGIC: u32 = 0x9E2A83C1;
const BLACK_DXT5_BLOCK: [u8; 16] = [255, 255, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 85, 85, 85, 85];
fn decal_refresh_acknowledged(log: &str, revision: &str) -> bool {
    log.lines().any(|line| line.split_once("HEBNIX_DECAL_REFRESH: ")
        .is_some_and(|(_, applied)| applied.trim().eq_ignore_ascii_case(revision)))
}

#[cfg(test)]
#[test]
fn live_decal_confirmation_requires_the_game_success_marker_and_exact_revision() {
    let revision = "hbx_decal004.hbx_decal004.skin_quantize";
    assert!(!decal_refresh_acknowledged(&format!("Warning: Failed to load {revision}"), revision));
    assert!(!decal_refresh_acknowledged("HEBNIX_DECAL_REFRESH: hbx_decal003.hbx_decal003.skin_quantize", revision));
    assert!(decal_refresh_acknowledged(&format!("[0042.00] ScriptLog: HEBNIX_DECAL_REFRESH: {revision}\r\n"), revision));
}

/// Keep both scroll areas bounded by the viewport, even on narrow windows.
fn decal_pane_rects(rect: egui::Rect) -> (egui::Rect, egui::Rect) {
    let gap = 12.0;
    if rect.width() >= 760.0 {
        let sidebar_width = (rect.width() * 0.25).clamp(240.0, 340.0);
        let split = rect.right() - sidebar_width;
        (
            egui::Rect::from_min_max(rect.min, egui::pos2(split - gap, rect.bottom())),
            egui::Rect::from_min_max(egui::pos2(split, rect.top()), rect.max),
        )
    } else {
        let sidebar_height = (rect.height() * 0.3).min(220.0);
        let split = rect.bottom() - sidebar_height;
        (
            egui::Rect::from_min_max(
                rect.min,
                egui::pos2(rect.right(), (split - gap).max(rect.top())),
            ),
            egui::Rect::from_min_max(egui::pos2(rect.left(), split), rect.max),
        )
    }
}

// ============================================================================
// UPK STRUCTS - Matches boost_patcher.rs
// ============================================================================

#[derive(Clone, Debug)]
struct PackageHeader {
    licensee_version: u16,
    name_count: usize,
    name_offset: usize,
    export_count: usize,
    export_offset: usize,
    import_count: usize,
    import_offset: usize,
}

#[derive(Clone, Debug)]
struct ExportEntry {
    class_index: i32,
    object_name_index: usize,
    serial_size: usize,
    serial_offset: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TextureFormat {
    Dxt1,
    Dxt5,
    Bgra8,
}

#[derive(Clone, Debug)]
struct TextureMip {
    inline_data: bool,
    tfc_offset: usize,
    disk_size: usize,
    memory_size: usize,
    format: TextureFormat,
    offset_field: usize,
    memory_size_field: usize,
    legacy_offset: bool,
}

#[derive(Clone, Debug)]
struct TextureExport {
    export_name: String,
    tfc_name: Option<String>,
    mips: Vec<TextureMip>,
    /// Lowercase material texture parameters bound to this export.
    parameters: Vec<String>,
}

/// Decal view of a package. Decryption, decompression and repacking are
/// UpkPackage's, so header-only (AES-ECB) and chunk-encrypted (AES-CTR,
/// flag 0x0800) packages both work.
struct EncryptedPackage {
    upk: UpkPackage,
    header: PackageHeader,
    logical_data: Vec<u8>,
    names: Vec<String>,
    exports: Vec<ExportEntry>,
}

// ============================================================================
// BYTE CURSOR - Matches boost_patcher.rs
// ============================================================================

struct ByteCursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> ByteCursor<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn at(data: &'a [u8], pos: usize) -> Result<Self, String> {
        if pos > data.len() {
            return Err(format!("UPK offset {pos} is outside the file"));
        }
        Ok(Self { data, pos })
    }

    fn take(&mut self, len: usize) -> Result<&'a [u8], String> {
        let end = self.pos.checked_add(len).ok_or("UPK offset overflow")?;
        let bytes = self
            .data
            .get(self.pos..end)
            .ok_or_else(|| "Unexpected end of UPK data".to_string())?;
        self.pos = end;
        Ok(bytes)
    }

    fn skip(&mut self, len: usize) -> Result<(), String> {
        self.take(len).map(|_| ())
    }

    fn u16(&mut self) -> Result<u16, String> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }

    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn i32(&mut self) -> Result<i32, String> {
        Ok(i32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn i64(&mut self) -> Result<i64, String> {
        Ok(i64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }

    fn skip_fstring(&mut self) -> Result<(), String> {
        let len = self.i32()?;
        if len < 0 {
            self.skip(usize::try_from(-len).map_err(|_| "Invalid UPK string length")? * 2)
        } else {
            self.skip(usize::try_from(len).map_err(|_| "Invalid UPK string length")?)
        }
    }

    fn fstring(&mut self) -> Result<String, String> {
        let len = self.i32()?;
        if len == 0 {
            return Ok(String::new());
        }
        if len < 0 {
            let units = usize::try_from(-len).map_err(|_| "Invalid UPK string length")?;
            let bytes = self.take(units.checked_mul(2).ok_or("UPK string is too large")?)?;
            if bytes.len() < 2 {
                return Err("Invalid UTF-16 UPK string".to_string());
            }
            let mut utf16 = Vec::with_capacity(units.saturating_sub(1));
            for pair in bytes[..bytes.len() - 2].chunks_exact(2) {
                utf16.push(u16::from_le_bytes(pair.try_into().unwrap()));
            }
            return String::from_utf16(&utf16)
                .map_err(|_| "Invalid UTF-16 text in UPK name table".to_string());
        }

        let bytes = self.take(usize::try_from(len).map_err(|_| "Invalid UPK string length")?)?;
        if bytes.last() != Some(&0) {
            return Err("UPK string is not null terminated".to_string());
        }
        Ok(bytes[..bytes.len() - 1]
            .iter()
            .map(|byte| char::from(*byte))
            .collect())
    }
}

fn non_negative(value: i32, field: &str) -> Result<usize, String> {
    usize::try_from(value).map_err(|_| format!("Invalid negative {field}: {value}"))
}

fn non_negative_i64(value: i64, field: &str) -> Result<usize, String> {
    usize::try_from(value).map_err(|_| format!("Invalid negative or oversized {field}: {value}"))
}

fn read_i32_at(data: &[u8], offset: usize) -> Result<i32, String> {
    let bytes = data
        .get(offset..offset + 4)
        .ok_or_else(|| format!("UPK field at {offset} is out of bounds"))?;
    Ok(i32::from_le_bytes(bytes.try_into().unwrap()))
}

// ============================================================================
// KEY HELPERS
// ============================================================================

fn load_upk_keys(_base_dir: &Path) -> Result<Vec<(usize, [u8; 32])>, String> {
    crate::upk_keys::embedded()
}

// ============================================================================
// READ PACKAGE HEADER - Matches boost_patcher.rs
// ============================================================================

fn read_package_header(raw: &[u8]) -> Result<PackageHeader, String> {
    let mut reader = ByteCursor::new(raw);
    if reader.u32()? != UPK_MAGIC {
        return Err("Invalid UPK signature".to_string());
    }
    let _file_version = reader.u16()?;
    let licensee_version = reader.u16()?;
    let _total_header_size = reader.i32()?;
    reader.skip_fstring()?;
    let _package_flags = reader.u32()?;
    // UpkPackage has already validated the rest of the summary.
    Ok(PackageHeader {
        licensee_version,
        name_count: non_negative(reader.i32()?, "name count")?,
        name_offset: non_negative(reader.i32()?, "name offset")?,
        export_count: non_negative(reader.i32()?, "export count")?,
        export_offset: non_negative(reader.i32()?, "export offset")?,
        import_count: non_negative(reader.i32()?, "import count")?,
        import_offset: non_negative(reader.i32()?, "import offset")?,
    })
}

// ============================================================================
// PARSE NAMES & EXPORTS - Matches boost_patcher.rs
// ============================================================================

fn parse_names(data: &[u8], header: &PackageHeader) -> Result<Vec<String>, String> {
    let mut reader = ByteCursor::at(data, header.name_offset)?;
    let mut names = Vec::with_capacity(header.name_count);
    for _ in 0..header.name_count {
        names.push(reader.fstring()?);
        reader.skip(8)?;
    }
    Ok(names)
}

fn parse_exports(data: &[u8], header: &PackageHeader) -> Result<Vec<ExportEntry>, String> {
    let mut reader = ByteCursor::at(data, header.export_offset)?;
    let use_i64 = header.licensee_version >= 22;
    let mut exports = Vec::with_capacity(header.export_count);
    for _ in 0..header.export_count {
        let class_index = reader.i32()?;
        reader.i32()?;
        reader.i32()?;
        let object_name_index = non_negative(reader.i32()?, "export name index")?;
        reader.i32()?;
        reader.i32()?;
        reader.i64()?; // serial_size is u64 in some versions
        let serial_size = non_negative(reader.i32()?, "export serial size")?;
        let serial_offset = if use_i64 {
            non_negative_i64(reader.i64()?, "export serial offset")?
        } else {
            non_negative(reader.i32()?, "export serial offset")?
        };
        reader.i32()?;
        let net_object_count = non_negative(reader.i32()?, "export net object count")?;
        reader.skip(
            net_object_count
                .checked_mul(4)
                .ok_or("Export row is too large")?,
        )?;
        reader.skip(16)?;
        reader.i32()?;
        exports.push(ExportEntry {
            class_index,
            object_name_index,
            serial_size,
            serial_offset,
        });
    }
    Ok(exports)
}

// ============================================================================
// ENCRYPTED PACKAGE - Matches boost_patcher.rs EncryptedPackage
// ============================================================================

fn startup_upk_field_override(body_id: i32, field_key: &str) -> Option<&'static str> {
    // Direct port of the C# StartupUpkFieldOverrides table.
    // Body 23 is Octane in the current catalog and pins its diffuse export.
    if body_id == 23 {
        match field_key {
            "diffuse" | "1_diffuse_skin" => Some("Pepe_Body_D"),
            "curvaturepack" => Some("Body_Octane_Curvature_New"),
            "blankskin" => Some("Pepe_Body_BlankSkin"),
            _ => None,
        }
    } else {
        None
    }
}

fn keywords_for_field(field_key: &str) -> &'static [&'static str] {
    // Direct port of C# FieldExportKeywords + KeywordTokens.
    match field_key {
        "diffuse" | "1_diffuse_skin" => &["_d", "_diffuse", "_basecolor", "_basecoloropacity"],
        "curvaturepack" => &["curvature"],
        "masks" | "bodymasks" | "2_diffuse_skin_mask" => &["mask", "_rgb"],
        "skin" => &["_rgb"],
        "normal" => &["_n", "_normal"],
        "f1detailnormal" | "f2detailnormal" => &["detailnormal", "detail_n"],
        "detail_emissive" => &["emissive", "_e"],
        "trimsheet" => &["_logo"],
        key if key.contains("diffuse") => &["_d", "_diffuse", "_basecolor", "_basecoloropacity"],
        key if key.contains("normal") => &["_n", "_normal"],
        key if key.contains("mask") => &["mask", "_rgb"],
        key if key.contains("emissive") => &["emissive", "_e"],
        key if key.contains("curvature") => &["curvature"],
        key if key.contains("metallic") => &["metallic", "pbr"],
        key if key.contains("roughness") => &["roughness", "pbr"],
        key if key.contains("pbr") => &["pbr"],
        _ => &[],
    }
}

fn effective_field_key_for_matching(field_key: &str, total_field_count: usize) -> String {
    // Direct port of C# EffectiveFieldKeyForMatching.
    let key = field_key.to_ascii_lowercase();
    if key.starts_with("chassis.") || total_field_count != 1 || !keywords_for_field(&key).is_empty()
    {
        return key;
    }
    "diffuse".to_string()
}

fn is_decal_identifier_field(field_key: &str) -> bool {
    matches!(
        field_key.trim().to_ascii_lowercase().as_str(),
        "id" | "decalid" | "decal_id"
    )
}

fn is_non_diffuse_export(name: &str) -> bool {
    const HINTS: &[&str] = &[
        "mask",
        "rgb",
        "normal",
        "curvature",
        "emissive",
        "pbr",
        "metallic",
        "roughness",
        "guide",
        "autouni",
        "bevel",
        "specular",
        "gloss",
        "cavity",
        "_ao",
        "clut",
        "logo",
    ];
    HINTS.iter().any(|hint| name.contains(hint))
}

fn texture_name_matches(name: &str, keyword: &str) -> bool {
    // Direct port of the local C# Matches() function.
    if keyword.starts_with('_') && !keyword.starts_with("_rgb") {
        name.ends_with(keyword)
    } else {
        name.ends_with(keyword) || name.contains(keyword)
    }
}

fn match_texture_export<'a>(
    body_id: i32,
    field_key: &str,
    textures: &'a [TextureExport],
    exclude: Option<&str>,
    skin_specific_upk: bool,
) -> Option<&'a TextureExport> {
    let field_key = field_key.to_ascii_lowercase();
    // Chassis support is deferred; never route a chassis field to body art.
    if field_key.starts_with("chassis.") {
        return None;
    }

    // C# ResolveTextureForField first checks a body-specific pinned export.
    if !skin_specific_upk {
        if let Some(pinned_name) = startup_upk_field_override(body_id, &field_key) {
            if let Some(texture) = textures.iter().find(|texture| {
                !exclude.is_some_and(|x| texture.export_name.eq_ignore_ascii_case(x))
                    && texture.export_name.eq_ignore_ascii_case(pinned_name)
            }) {
                return Some(texture);
            }
        }
    }

    let keywords = keywords_for_field(&field_key);
    if keywords.is_empty() {
        return None;
    }

    let is_skin_variant = field_key.contains("skin") || field_key.contains("esport");
    // Imported Body.Diffuse and legacy 1_Diffuse_Skin fields both replace
    // the equipped decal. Base-paint textures may be bundled in its package
    // without being used by the decal material (including on other cars).
    if skin_specific_upk {
        // Body.Skin is the material's Skin parameter: a normal decal's colour
        // mask, painted with the car's colours. Full-colour (esports) decals
        // have no such slot, and name matching hits detail or blend masks.
        if field_key == "skin" {
            // Esports decals such as G2 also bind their own art to Diffuse,
            // which would show under the mask. Their base paint is Body_*_D.
            if textures.iter().any(|texture| {
                let name = texture.export_name.to_ascii_lowercase();
                texture.parameters.iter().any(|parameter| parameter == "diffuse")
                    && !name.contains("body_")
                    && !name.starts_with("chassis_")
            }) {
                return None;
            }
            return textures.iter().find(|texture| {
                texture.parameters.iter().any(|parameter| parameter == "skin")
                    && !texture.export_name.to_ascii_lowercase().contains("blankskin")
                    && !exclude.is_some_and(|x| texture.export_name.eq_ignore_ascii_case(x))
            });
        }
        if field_key.contains("diffuse") && !field_key.contains("mask") {
            // Body_*_D is the car's base paint in many decal packages. Patching
            // it reports success while leaving the equipped decal unchanged.
            // A full-colour carrier must have its own skin texture.
            let skin_textures: Vec<&TextureExport> = textures
                .iter()
                .filter(|texture| {
                    let name = texture.export_name.to_ascii_lowercase();
                    (name.starts_with("skin_")
                        || (name.starts_with("body_") && name.contains("_skin_"))
                        || name.ends_with("_basecolor")
                        || name.ends_with("_basecoloropacity"))
                        && !is_non_diffuse_export(&name)
                        && !exclude.is_some_and(|x| texture.export_name.eq_ignore_ascii_case(x))
                })
                .collect();
            return skin_textures.iter().copied().find(|texture| {
                let name = texture.export_name.to_ascii_lowercase();
                name.ends_with("_d")
                    || name.contains("_diffuse")
                    || name.ends_with("_basecolor")
                    || name.ends_with("_basecoloropacity")
            });
        }
        if field_key.contains("mask") {
            let diffuse = match_texture_export(body_id, "diffuse", textures, exclude, true)?;
            let diffuse_name = diffuse.export_name.to_ascii_lowercase();
            let stem = ["_basecoloropacity", "_basecolor", "_diffuse", "_d"]
                .iter()
                .find_map(|suffix| diffuse_name.strip_suffix(suffix))?;
            let prefix = format!("{stem}_");
            return textures.iter().find(|texture| {
                let name = texture.export_name.to_ascii_lowercase();
                name.starts_with(&prefix)
                    && (name.contains("_rgb") || name.contains("mask"))
                    && !name.contains("blankskin")
                    && !exclude.is_some_and(|x| texture.export_name.eq_ignore_ascii_case(x))
            });
        }
    }

    let mut candidates: Vec<&TextureExport> = Vec::new();

    // C# builds a de-duplicated candidate list in keyword order.
    for keyword in keywords {
        for texture in textures {
            let name = &texture.export_name;
            if exclude.is_some_and(|x| name.eq_ignore_ascii_case(x)) {
                continue;
            }
            if candidates
                .iter()
                .any(|existing| existing.export_name.eq_ignore_ascii_case(name))
            {
                continue;
            }
            let lower = name.to_ascii_lowercase();
            if texture_name_matches(&lower, keyword) {
                candidates.push(texture);
            }
        }
    }

    // C# fallback: on a skin-specific UPK, a diffuse field can use the only
    // non-technical texture export even when it has no conventional suffix.
    if candidates.is_empty() {
        if skin_specific_upk && field_key.contains("diffuse") {
            let fallback: Vec<&TextureExport> = textures
                .iter()
                .filter(|texture| {
                    !exclude.is_some_and(|x| texture.export_name.eq_ignore_ascii_case(x))
                })
                .filter(|texture| !is_non_diffuse_export(&texture.export_name.to_ascii_lowercase()))
                .collect();
            if fallback.len() == 1 {
                return fallback.first().copied();
            }
        }
        return None;
    }

    // C# prefers a skin_* export for skin-variant fields.
    if is_skin_variant {
        if field_key.contains("diffuse") {
            let skin: Vec<&TextureExport> = candidates
                .iter()
                .copied()
                .filter(|texture| {
                    let lower = texture.export_name.to_ascii_lowercase();
                    (lower.starts_with("skin_") || lower.contains("_skin_"))
                        && !is_non_diffuse_export(&lower)
                })
                .collect();
            if skin.len() == 1 {
                return skin.first().copied();
            }
        }

        if let Some(skin) = candidates.iter().copied().find(|texture| {
            let lower = texture.export_name.to_ascii_lowercase();
            lower.starts_with("skin_") || lower.contains("_skin_")
        }) {
            return Some(skin);
        }
    }

    // C# prefers the sole *_basecolor texture for diffuse fields in a
    // skin-specific UPK.
    if skin_specific_upk && field_key.contains("diffuse") {
        let basecolors: Vec<&TextureExport> = candidates
            .iter()
            .copied()
            .filter(|texture| {
                texture
                    .export_name
                    .to_ascii_lowercase()
                    .ends_with("_basecolor")
            })
            .collect();
        if basecolors.len() == 1 {
            return basecolors.first().copied();
        }
    }

    // Finally, prefer the first non-skin export, otherwise the first candidate.
    candidates
        .iter()
        .copied()
        .find(|texture| {
            !texture
                .export_name
                .to_ascii_lowercase()
                .starts_with("skin_")
        })
        .or_else(|| candidates.first().copied())
}

/// Give a never-loaded carrier its own compact caches. UE3 may keep an open
/// archive (including its old file length) for a stock TFC, so a new UObject name
/// alone is insufficient when its new mips were appended to that old file.
fn isolate_live_decal_caches(carrier: &Path, cooked: &Path) -> Result<(), String> {
    let output = carrier.parent().ok_or("Missing live decal carrier directory")?;
    let mut package = EncryptedPackage::load(fs::read(carrier).map_err(|e| e.to_string())?)?;
    let mut records = Vec::new();
    for (index, export) in package.upk.exports.iter().enumerate() {
        if super::upk_package::strip(&package.upk.class_of(export)) != "Texture2D" { continue; }
        for record in super::cosmetic_upk::texture_bulk_records(&package.upk, index)? {
            if record.flags & 1 == 0 || record.flags & 32 != 0 || record.size == 0 { continue; }
            let cache = texture_cache_name(&package.upk, index)?.ok_or("External texture has no cache name")?;
            records.push((cache, record));
        }
    }
    let caches: HashSet<_> = records.iter().map(|(cache, _)| cache.clone()).collect();
    let mut created = Vec::new();
    let result = (|| {
        for old in caches {
            let name_index = package.names.iter().position(|n| n == &old).ok_or("Missing carrier cache name")?;
            let mut source = fs::File::open(crate::patcher::game_path::resolve(cooked, format!("{old}.tfc"))).map_err(|e| e.to_string())?;
            let (new, mut target) = loop {
                let random = format!("{:032x}", rand::random::<u128>());
                let new = format!("Hbx{}", &random[..old.len().checked_sub(3).filter(|len| *len <= 32).ok_or("Unsupported TFC name length")?]);
                let path = output.join(format!("{new}.tfc"));
                match fs::OpenOptions::new().write(true).create_new(true).open(&path) {
                    Ok(file) => { created.push(path); break (new, file); }
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(e) => return Err(e.to_string()),
                }
            };
            let mut header = vec![0; 65_552];
            source.read_exact(&mut header[..16]).map_err(|e| e.to_string())?;
            target.write_all(&header).map_err(|e| e.to_string())?;
            let mut offset = header.len();
            for (_, record) in records.iter().filter(|(cache, _)| cache == &old) {
                if record.size > 64 * 1024 * 1024 { return Err("Live decal mip is too large".into()); }
                let mut bytes = vec![0; record.size];
                source.seek(SeekFrom::Start(record.offset.ok_or("External mip has no offset")? as u64)).map_err(|e| e.to_string())?;
                source.read_exact(&mut bytes).map_err(|e| e.to_string())?;
                target.write_all(&bytes).map_err(|e| e.to_string())?;
                let field = record.offset_field.ok_or("External mip has no offset field")?;
                package.logical_data[field..field + 8].copy_from_slice(&(offset as i64).to_le_bytes());
                package.mark_modified_range(field, field + 8)?;
                offset += bytes.len();
            }
            target.sync_all().map_err(|e| e.to_string())?;
            package.upk.rename_name(name_index, &new)?;
        }
        let bytes = package.upk.repacked()?;
        // The caller has not published or linked this unique carrier yet.
        if output == cooked {
            super::upk_history::install_linked(output, carrier, &bytes, "Live decal texture cache")
        } else {
            // A read-only game source can also build a snapshot in staging.
            fs::write(carrier, bytes).map_err(|e| e.to_string())
        }
    })();
    if result.is_err() { for path in created { let _ = fs::remove_file(path); } }
    result
}

fn publish_live_decal_revision(cooked: &Path, base: &Path, source: &Path, source_asset: &str) -> Result<String, String> {
    let slot = super::live_cosmetics::reserve_decal_slot(cooked)?;
    let asset = format!("{slot}.{}", source_asset.rsplit('.').next().ok_or("Missing decal export name")?);
    let staging = base.join("live-decal-staging").join(format!("{:016x}", rand::random::<u64>()));
    fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
    // Keep the donor's seek-free group distinct while rebuilding. Only the
    // pre-indexed bare slot file is installed into CookedPCConsole.
    let staged = staging.join(format!("{slot}_SF.upk"));
    let result = (|| {
        super::cosmetic_upk::create_decal_carrier(source, &staged, base, source_asset, &asset)?;
        isolate_live_decal_caches(&staged, cooked)?;
        let checked = UpkPackage::load(&staged)?;
        let export = checked.find_object(&asset).filter(|i| *i > 0).ok_or("Live decal slot does not export its requested asset")?;
        if super::upk_package::strip(&checked.class_of(&checked.exports[export as usize - 1])) != "ProductAsset_Skin_TA" {
            return Err("Live decal slot has the wrong asset class".into());
        }
        for entry in fs::read_dir(&staging).map_err(|e| e.to_string())? {
            let path = entry.map_err(|e| e.to_string())?.path();
            if path.extension().is_some_and(|e| e == "tfc") {
                let mut from = fs::File::open(&path).map_err(|e| e.to_string())?;
                let mut to = fs::OpenOptions::new().write(true).create_new(true)
                    .open(cooked.join(path.file_name().ok_or("Missing cache filename")?)).map_err(|e| e.to_string())?;
                std::io::copy(&mut from, &mut to).and_then(|_| to.sync_all()).map_err(|e| e.to_string())?;
            }
        }
        // Replace only an unused, pre-indexed slot after all its caches exist.
        super::upk_history::install_linked(cooked, &cooked.join(format!("{slot}.upk")), &fs::read(&staged).map_err(|e| e.to_string())?, "Live decal revision")?;
        // The slot file is the runtime outer package; the cooked asset path
        // starts with an exported group of the same name. Both are required.
        Ok(super::live_cosmetics::qualified_decal_path(&asset))
    })();
    // This directory is created above with a random leaf and contains only our
    // staging files. Never remove a caller-provided or computed game directory.
    for entry in fs::read_dir(&staging).into_iter().flatten().flatten() { let _ = fs::remove_file(entry.path()); }
    let _ = fs::remove_dir(staging);
    result
}

fn restore_live_decal_files(cooked: &Path, backup: &Path, base: &Path, skin: &SkinInfo, original: &str) -> Result<String, String> {
    let revision = publish_live_decal_revision(cooked, base, backup, original)?;
    let live = crate::patcher::game_path::resolve(cooked, &skin.upk_path);
    if skin.shared_package {
        super::decal_variant::restore_product(&live, backup, original)?;
    } else {
        super::upk_history::install_linked(cooked, &live, &fs::read(backup).map_err(|e| e.to_string())?, "Live decal removal")?;
    }
    Ok(revision)
}

#[cfg(test)]
#[test]
#[ignore = "requires HEBNIX_VARIANT_GAME_DIR; reads game data and writes only target/ fixtures"]
fn live_decal_revision_caches_preserve_all_mip_bytes() {
    let root = PathBuf::from(std::env::var_os("HEBNIX_VARIANT_GAME_DIR").unwrap());
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/live-decal-cache-{:016x}", rand::random::<u64>()));
    let output = fixture.join("TAGame/CookedPCConsole");
    fs::create_dir_all(&output).unwrap();
    fs::create_dir_all(fixture.join("Binaries/Win64")).unwrap();
    fs::write(fixture.join("Binaries/Win64/RocketLeague.exe"), b"test build").unwrap();
    super::backup_guard::check_install(&output, &output.join("Backups")).unwrap();
    let carrier = output.join("hbx_decal001_SF.upk");
    let asset = "hbx_decal001.skin_octane_g2_esports";
    super::cosmetic_upk::create_decal_carrier(
        &root.join("skin_octane_g2_esports_SF.upk"), &carrier, &output,
        "skin_octane_g2_esports.v3.skin_octane_g2_esports", asset,
    ).unwrap();
    let before = EncryptedPackage::load(fs::read(&carrier).unwrap()).unwrap();
    let textures = parse_texture_exports(&before, &root).unwrap();
    assert!(!textures.is_empty());
    isolate_live_decal_caches(&carrier, &root).unwrap();
    let after = EncryptedPackage::load(fs::read(&carrier).unwrap()).unwrap();
    assert!(after.upk.find_object(asset).is_some_and(|i| i > 0));
    let snapshots = parse_texture_exports(&after, &output).unwrap();
    assert_eq!(textures.len(), snapshots.len());
    for texture in &textures {
        let copied = snapshots.iter().find(|t| t.export_name == texture.export_name).unwrap();
        assert_eq!(texture.mips.len(), copied.mips.len());
        for (original, snapshot) in texture.mips.iter().zip(&copied.mips).filter(|(m, _)| m.inline_data) {
            assert_eq!(&before.logical_data[original.offset_field..original.offset_field + original.disk_size],
                &after.logical_data[snapshot.offset_field..snapshot.offset_field + snapshot.disk_size]);
        }
        if texture.mips.iter().all(|m| m.inline_data) { continue; }
        let source_name = texture.tfc_name.as_ref().unwrap();
        let copied_name = copied.tfc_name.as_ref().unwrap();
        assert_ne!(source_name, copied_name);
        assert!(copied_name.starts_with("Hbx"));
        let mut source = fs::File::open(root.join(format!("{source_name}.tfc"))).unwrap();
        let mut target = fs::File::open(output.join(format!("{copied_name}.tfc"))).unwrap();
        for (original, snapshot) in texture.mips.iter().zip(&copied.mips) {
            if original.inline_data { continue; }
            assert_eq!(original.memory_size, snapshot.memory_size);
            let mut expected = vec![0; original.memory_size];
            source.seek(SeekFrom::Start(original.tfc_offset as u64)).unwrap();
            source.read_exact(&mut expected).unwrap();
            let mut actual = vec![0; snapshot.memory_size];
            target.seek(SeekFrom::Start(snapshot.tfc_offset as u64)).unwrap();
            target.read_exact(&mut actual).unwrap();
            assert_eq!(expected, actual, "{} mip changed", texture.export_name);
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let names: HashSet<_> = snapshots.iter().filter_map(|t| t.tfc_name.as_deref()).collect();
        let locked: Vec<_> = names.into_iter().map(|name| {
            let path = output.join(format!("{name}.tfc"));
            let bytes = fs::read(&path).unwrap();
            // FILE_SHARE_READ permits the snapshot reads but reproduces the
            // game's denial of write access to an already-open cache.
            let handle = fs::OpenOptions::new().read(true).share_mode(1).open(&path).unwrap();
            assert_eq!(fs::OpenOptions::new().write(true).open(&path).unwrap_err().raw_os_error(), Some(32));
            (path, bytes, handle)
        }).collect();
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(8, 8, image::Rgba([210, 40, 160, 255])))
            .write_to(&mut png, image::ImageFormat::Png).unwrap();
        let fields = HashMap::from([("Diffuse".into(), png.into_inner())]);
        patch_decal_on_skin(23, &[("hbx_decal001_SF.upk".into(), true)], &output,
            &output.join("Backups"), &fixture, &fields, &HashMap::new(), true, true, &|_, _| {}).unwrap();
        let patched = EncryptedPackage::load(fs::read(&carrier).unwrap()).unwrap();
        let patched_textures = parse_texture_exports(&patched, &output).unwrap();
        let diffuse = match_texture_export(23, "diffuse", &patched_textures, None, true).unwrap();
        let inline = diffuse.mips.iter().find(|m| m.inline_data).expect("G2 diffuse artwork is stored inline");
        assert_eq!(inline.format, TextureFormat::Dxt5);
        let mut decoded = [0u8; 64];
        bcdec_rs::bc3(&patched.logical_data[inline.offset_field..inline.offset_field + 16], &mut decoded, 16);
        for (actual, expected) in decoded[..4].iter().zip([210u8, 40, 160, 255]) {
            assert!(actual.abs_diff(expected) <= 8, "inline decal colour did not update: {:?}", &decoded[..4]);
        }
        // Exercise the exact next step that previously reported a negative
        // bulk size: rename/rebase the patched package into a refresh slot.
        let delivered = output.join("hbx_decal002_SF.upk");
        super::cosmetic_upk::create_decal_carrier(&carrier, &delivered, &fixture,
            asset, "hbx_decal002.skin_octane_g2_esports").unwrap();
        // A displayed custom decal needs another immutable identity on removal:
        // loading the original name would return the cached custom UObject.
        let owned: Vec<_> = (1..=128).map(|i| format!("hbx_decal{i:03}")).collect();
        for slot in &owned { fs::write(output.join(format!("{slot}.upk")), b"placeholder").unwrap(); }
        let pool = super::shared_state::folder(&output, "live-decal-slots");
        fs::create_dir_all(&pool).unwrap();
        fs::write(pool.join("pool.json"), serde_json::to_vec(&serde_json::json!({"owned": owned, "used": ["hbx_decal001", "hbx_decal002"]})).unwrap()).unwrap();
        let backup = output.join("Backups/hbx_decal001_SF.upk.bak");
        let skin = SkinInfo { id: "test".into(), name: "Test".into(), upk_path: "hbx_decal001_SF.upk".into(), asset_path: Some(asset.into()), shared_package: false };
        let restored = restore_live_decal_files(&output, &backup, &fixture, &skin, asset).unwrap();
        assert_eq!(restored, "hbx_decal003.hbx_decal003.skin_octane_g2_esports");
        assert_eq!(fs::read(&carrier).unwrap(), fs::read(&backup).unwrap());
        let clean = EncryptedPackage::load(fs::read(output.join("hbx_decal003.upk")).unwrap()).unwrap();
        let clean_textures = parse_texture_exports(&clean, &output).unwrap();
        let original = match_texture_export(23, "diffuse", &textures, None, true).unwrap().mips.iter().find(|m| m.inline_data).unwrap();
        let restored_mip = match_texture_export(23, "diffuse", &clean_textures, None, true).unwrap().mips.iter().find(|m| m.inline_data).unwrap();
        assert_eq!(&before.logical_data[original.offset_field..original.offset_field + 16],
            &clean.logical_data[restored_mip.offset_field..restored_mip.offset_field + 16]);
        for (path, expected, _handle) in &locked {
            assert_eq!(fs::read(path).unwrap(), *expected, "patch changed a locked source cache");
            assert!(!patched_textures.iter().any(|t| t.tfc_name.as_deref() == path.file_stem().and_then(|s| s.to_str())));
        }
    }
}

#[cfg(test)]
#[test]
#[ignore = "requires HEBNIX_VARIANT_GAME_DIR; copies game textures into target/ fixtures"]
fn live_decal_structured_snapshots_preserve_all_texture_layouts() {
    let root = PathBuf::from(std::env::var_os("HEBNIX_VARIANT_GAME_DIR").unwrap());
    for file in ["skin_autostreettiger_SF.upk", "skin_quantize_SF.upk", "Backups/Skin_bartees_SF.upk.bak"] {
        let source = root.join(file);
        let output = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/live-decal-layout-{:016x}", rand::random::<u64>()));
        fs::create_dir_all(&output).unwrap();
        let carrier = output.join("snapshot.upk");
        fs::copy(&source, &carrier).unwrap();
        let before = UpkPackage::load(&carrier).unwrap();
        isolate_live_decal_caches(&carrier, &root).unwrap();
        let after = UpkPackage::load(&carrier).unwrap();
        let mut external = 0;
        for (index, export) in before.exports.iter().enumerate() {
            if super::upk_package::strip(&before.class_of(export)) != "Texture2D" { continue; }
            let old = super::cosmetic_upk::texture_bulk_records(&before, index).unwrap();
            let new = super::cosmetic_upk::texture_bulk_records(&after, index).unwrap();
            assert_eq!(old.len(), new.len());
            for (old, new) in old.iter().zip(&new) {
                assert_eq!((old.flags, old.count, old.size, old.dimensions), (new.flags, new.count, new.size, new.dimensions));
                if old.flags & 32 != 0 || old.size == 0 { continue; }
                if old.flags & 1 != 0 {
                    external += 1;
                    let a = texture_cache_name(&before, index).unwrap().unwrap();
                    let b = texture_cache_name(&after, index).unwrap().unwrap();
                    assert_ne!(a, b);
                    let mut from = fs::File::open(root.join(format!("{a}.tfc"))).unwrap();
                    let mut to = fs::File::open(output.join(format!("{b}.tfc"))).unwrap();
                    from.seek(SeekFrom::Start(old.offset.unwrap() as u64)).unwrap();
                    to.seek(SeekFrom::Start(new.offset.unwrap() as u64)).unwrap();
                    let mut original = vec![0; old.size]; let mut snapshot = vec![0; new.size];
                    from.read_exact(&mut original).unwrap(); to.read_exact(&mut snapshot).unwrap();
                    assert_eq!(original, snapshot, "{file}: external mip bytes changed");
                } else {
                    let a = old.offset_field.map_or(old.size_field + 4, |field| field + 8);
                    let b = new.offset_field.map_or(new.size_field + 4, |field| field + 8);
                    assert_eq!(&before.image[a..a + old.size], &after.image[b..b + new.size], "{file}: inline pixels changed");
                }
            }
        }
        assert!(external > 0, "{file}: no external records were exercised");
    }
}

fn texture_cache_name(package: &UpkPackage, index: usize) -> Result<Option<String>, String> {
    let export = &package.exports[index];
    let (properties, _) = package.serialized_props(export)?;
    let Some(property) = properties.iter().find(|p| p.name == "TextureFileCacheName") else { return Ok(None); };
    let index = package.read_int(export.serial_offset + property.value_offset)?;
    Ok(usize::try_from(index).ok().and_then(|i| package.names.get(i)).filter(|n| n.as_str() != "None").cloned())
}

fn parse_texture_exports(package: &EncryptedPackage, _game_dir: &Path) -> Result<Vec<TextureExport>, String> {
    let bindings = material_texture_parameters(&package.upk);
    let mut textures = Vec::new();
    for (index, export) in package.upk.exports.iter().enumerate() {
        if super::upk_package::strip(&package.upk.class_of(export)) != "Texture2D" { continue; }
        let export_name = package.upk.names[export.object_name.name_index].clone();
        let (props, _) = package.upk.serialized_props(export)?;
        let format = props.iter().find(|p| p.name == "Format").and_then(|p| {
            let index = package.upk.read_int(export.serial_offset + p.value_offset).ok()?;
            match package.upk.names.get(usize::try_from(index).ok()?)?.as_str() {
                "PF_DXT1" => Some(TextureFormat::Dxt1), "PF_DXT5" => Some(TextureFormat::Dxt5),
                "PF_A8R8G8B8" => Some(TextureFormat::Bgra8), _ => None,
            }
        });
        let records = super::cosmetic_upk::texture_bulk_records(&package.upk, index)?;
        let mut mips = Vec::new();
        for record in records {
            if record.flags & 32 != 0 || record.size == 0 { continue; }
            let Some((width, height)) = record.dimensions else { continue; };
            // Encoding supports square DXT1/DXT5/BGRA mips. The snapshot
            // walker independently preserves other formats and dimensions.
            if width != height { continue; }
            let Some(format) = format else { continue; };
            let pixels = width.checked_mul(height).ok_or("Texture dimensions overflow")?;
            let expected = match format { TextureFormat::Dxt1 => pixels.div_ceil(2).max(8), TextureFormat::Dxt5 => pixels.max(16), TextureFormat::Bgra8 => pixels * 4 };
            if record.count != expected { continue; }
            let inline_data = record.flags & 1 == 0;
            // Raw inline mips are patched in the UPK at their actual data
            // range. Never interpret their pixel bytes as TFC headers.
            if inline_data && (record.size != record.count || record.flags & 2 != 0) { continue; }
            let field = if inline_data { record.offset_field.map_or(record.size_field + 4, |field| field + 8) }
                else { record.offset_field.ok_or("External mip has no offset field")? };
            mips.push(TextureMip { inline_data, tfc_offset: record.offset.unwrap_or(0), disk_size: record.count,
                memory_size: record.size, format, offset_field: field,
                memory_size_field: record.size_field, legacy_offset: false });
        }
        if !mips.is_empty() {
            textures.push(TextureExport { parameters: bindings.iter().filter(|(_, texture)| texture.eq_ignore_ascii_case(&export_name))
                .map(|(parameter, _)| parameter.clone()).collect(), export_name,
                tfc_name: texture_cache_name(&package.upk, index)?, mips });
        }
    }
    Ok(textures)
}

/// (lowercase parameter, texture export) pairs from the package's material
/// instances. Only textures exported by this package are listed.
fn material_texture_parameters(package: &UpkPackage) -> Vec<(String, String)> {
    let name = |index: i32| usize::try_from(index).ok().and_then(|i| package.names.get(i));
    let mut bindings = Vec::new();
    for export in &package.exports {
        if !package.class_of(export).starts_with("MaterialInstance") {
            continue;
        }
        let Ok((props, _)) = package.serialized_props(export) else {
            continue;
        };
        let Some(array) = props
            .iter()
            .find(|prop| prop.name == "TextureParameterValues" && prop.tag_type == "ArrayProperty")
        else {
            continue;
        };
        let start = export.serial_offset + array.value_offset;
        let Ok(count) = package.read_int(start) else {
            continue;
        };
        let mut at = start + 4;
        for _ in 0..count.max(0) {
            let Ok((fields, next)) = package.nested_props(at, start + array.size) else {
                break;
            };
            let value = |field: &str| {
                fields
                    .iter()
                    .find(|prop| prop.name == field)
                    .and_then(|prop| package.read_int(prop.value_offset).ok())
            };
            if let (Some(parameter), Some(texture)) =
                (value("ParameterName").and_then(name), value("ParameterValue"))
            {
                if let Some(texture) = usize::try_from(texture - 1)
                    .ok()
                    .and_then(|index| package.exports.get(index))
                    .and_then(|export| package.names.get(export.object_name.name_index))
                {
                    bindings.push((parameter.to_ascii_lowercase(), texture.clone()));
                }
            }
            at = next;
        }
    }
    bindings
}

impl EncryptedPackage {
    fn load(raw: Vec<u8>) -> Result<Self, String> {
        let upk = UpkPackage::from_bytes(raw)?;
        let header = read_package_header(&upk.image)?;
        let names = parse_names(&upk.image, &header)?;
        let exports = parse_exports(&upk.image, &header)?;
        if exports
            .iter()
            .any(|export| export.object_name_index >= names.len())
        {
            return Err("Export table contains an invalid name index".to_string());
        }
        Ok(Self {
            logical_data: upk.image.clone(),
            upk,
            header,
            names,
            exports,
        })
    }

    /// Commits an edit already made to `logical_data`.
    fn mark_modified_range(&mut self, start: usize, end: usize) -> Result<(), String> {
        let bytes = self
            .logical_data
            .get(start..end)
            .ok_or("Texture data is outside the UPK")?
            .to_vec();
        self.upk.patch(start, &bytes)
    }
}

// ============================================================================
// PNG TO DXT - Matches boost_patcher.rs image_to_dxt5_with_alpha
// ============================================================================

fn image_to_dxt5_with_alpha(
    img: &image::RgbaImage,
    width: usize,
    height: usize,
    force_opaque_alpha: bool,
) -> Vec<u8> {
    use crate::patch_core::dxt;

    // The game uses the same BCn layout as the other patchers.  Keep the
    // colour encoder shared with patch_core (in particular its endpoint
    // ordering and flat-colour handling); a subtly malformed DXT block is
    // rendered by UE as a solid/white texture.  We only need the local path
    // below when preserving source alpha for mask textures.
    if force_opaque_alpha {
        return dxt::image_to_dxt5(img, width, height);
    }

    let mut dxt5 = vec![0u8; width.max(4) / 4 * height.max(4) / 4 * 16];
    let mut out_idx = 0;

    let mut r = [0i32; 16];
    let mut g = [0i32; 16];
    let mut b = [0i32; 16];
    let mut a = [0u8; 16];

    for y in (0..height).step_by(4) {
        for x in (0..width).step_by(4) {
            for cy in 0..4 {
                for cx in 0..4 {
                    let px = (x + cx).min(width - 1) as u32;
                    let py = (y + cy).min(height - 1) as u32;
                    let pixel = img.get_pixel(px, py).0;
                    let idx = cy * 4 + cx;
                    r[idx] = pixel[0] as i32;
                    g[idx] = pixel[1] as i32;
                    b[idx] = pixel[2] as i32;
                    a[idx] = if force_opaque_alpha { 255 } else { pixel[3] };
                }
            }

            // Alpha block - DXT5
            let mut a_max = a[0];
            let mut a_min = a[0];
            for i in 1..16 {
                if a[i] > a_max {
                    a_max = a[i];
                }
                if a[i] < a_min {
                    a_min = a[i];
                }
            }

            dxt5[out_idx] = a_max;
            dxt5[out_idx + 1] = a_min;

            let mut indices = 0u64;
            if a_max != a_min {
                let a_max = a_max as i32;
                let a_min = a_min as i32;
                let palettes = [
                    a_max,
                    a_min,
                    (6 * a_max + a_min + 3) / 7,
                    (5 * a_max + 2 * a_min + 3) / 7,
                    (4 * a_max + 3 * a_min + 3) / 7,
                    (3 * a_max + 4 * a_min + 3) / 7,
                    (2 * a_max + 5 * a_min + 3) / 7,
                    (a_max + 6 * a_min + 3) / 7,
                ];
                for i in 0..16 {
                    let mut best_dist = i32::MAX;
                    let mut best_idx = 0;
                    for j in 0..8 {
                        let dist = (a[i] as i32 - palettes[j]).abs();
                        if dist < best_dist {
                            best_dist = dist;
                            best_idx = j;
                        }
                    }
                    indices |= (best_idx as u64) << (i * 3);
                }
            }
            for i in 0..6 {
                dxt5[out_idx + 2 + i] = ((indices >> (i * 8)) & 0xFF) as u8;
            }

            // Color block - use the canonical encoder shared by the other
            // patchers.  This avoids endpoint ordering differences that can
            // make UE sample a white/invalid block.
            let color_block = dxt::dxt1_block(&r, &g, &b);
            dxt5[out_idx + 8..out_idx + 16].copy_from_slice(&color_block);

            out_idx += 16;
        }
    }
    dxt5
}

fn image_to_dxt1(img: &image::RgbaImage, width: usize, height: usize) -> Vec<u8> {
    crate::patch_core::dxt::image_to_dxt1(img, width, height)
}

fn image_to_bgra8(img: &image::RgbaImage) -> Vec<u8> {
    let mut output = Vec::with_capacity(img.len());
    for pixel in img.pixels() {
        output.extend_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]]);
    }
    output
}

fn texture_mip_side(mip: &TextureMip) -> usize {
    match mip.format {
        TextureFormat::Dxt1 => ((mip.disk_size * 2) as f64).sqrt() as usize,
        TextureFormat::Dxt5 => (mip.disk_size as f64).sqrt() as usize,
        TextureFormat::Bgra8 => ((mip.disk_size / 4) as f64).sqrt() as usize,
    }
}

/// Match the C# patcher's per-channel resize. Resizing RGBA as a single image
/// can premultiply RGB by alpha in some image paths and damages decal colours.
fn resize_rgba_isolated(image: &image::RgbaImage, width: u32, height: u32) -> image::RgbaImage {
    use image::imageops::FilterType;
    let (source_width, source_height) = image.dimensions();
    let mut channels = std::array::from_fn(|_| image::GrayImage::new(source_width, source_height));
    for (x, y, pixel) in image.enumerate_pixels() {
        for channel in 0..4 {
            channels[channel].put_pixel(x, y, image::Luma([pixel[channel]]));
        }
    }
    let [red, green, blue, alpha] = channels
        .map(|channel| image::imageops::resize(&channel, width, height, FilterType::CatmullRom));
    image::RgbaImage::from_fn(width, height, |x, y| {
        image::Rgba([
            red.get_pixel(x, y)[0],
            green.get_pixel(x, y)[0],
            blue.get_pixel(x, y)[0],
            alpha.get_pixel(x, y)[0],
        ])
    })
}

fn build_tfc_chunk(payload: &[u8], available_compressed: Option<usize>) -> Result<Vec<u8>, String> {
    let mut blocks = Vec::new();
    for block in payload.chunks(131_072) {
        blocks.push(
            upk::zlib_compress(block, 9)
                .map_err(|error| format!("Failed to compress TFC texture block: {error:?}"))?,
        );
    }
    let compressed_size: usize = blocks.iter().map(Vec::len).sum();
    if available_compressed.is_some_and(|available| compressed_size > available) {
        return Err(format!("compressed texture needs {compressed_size} bytes"));
    }
    let stored_compressed_size = available_compressed.unwrap_or(compressed_size);
    let mut output = vec![0u8; 16 + blocks.len() * 8 + stored_compressed_size];
    output[0..4].copy_from_slice(&UPK_MAGIC.to_le_bytes());
    output[4..8].copy_from_slice(&131_072u32.to_le_bytes());
    output[8..12].copy_from_slice(&(compressed_size as u32).to_le_bytes());
    output[12..16].copy_from_slice(&(payload.len() as u32).to_le_bytes());
    let mut write_pos = 16 + blocks.len() * 8;
    for (index, block) in blocks.iter().enumerate() {
        let uncompressed_size = 131_072.min(payload.len() - index * 131_072);
        output[16 + index * 8..20 + index * 8].copy_from_slice(&(block.len() as u32).to_le_bytes());
        output[20 + index * 8..24 + index * 8]
            .copy_from_slice(&(uncompressed_size as u32).to_le_bytes());
        output[write_pos..write_pos + block.len()].copy_from_slice(block);
        write_pos += block.len();
    }
    Ok(output)
}

fn tfc_region_backup_path(backup_dir: &Path, tfc_path: &Path, offset: usize) -> PathBuf {
    let stem = tfc_path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("Textures");
    backup_dir.join(format!("{stem}_{offset}_tfc.bin"))
}

fn backup_tfc_region(
    tfc_path: &Path,
    backup_dir: &Path,
    offset: usize,
    size: usize,
) -> Result<(), String> {
    let region_backup = tfc_region_backup_path(backup_dir, tfc_path, offset);
    if region_backup.is_file() {
        return Ok(());
    }
    let full_backup = backup_dir.join(format!(
        "{}.bak",
        tfc_path.file_name().unwrap_or_default().to_string_lossy()
    ));
    let source = if full_backup.is_file() {
        full_backup
    } else {
        tfc_path.to_path_buf()
    };
    let mut file = fs::File::open(&source)
        .map_err(|error| format!("Failed to open {}: {error}", source.display()))?;
    file.seek(SeekFrom::Start(offset as u64))
        .map_err(|error| format!("Failed to seek {}: {error}", source.display()))?;
    let mut bytes = vec![0u8; size];
    file.read_exact(&mut bytes)
        .map_err(|error| format!("Failed to backup {} region: {error}", source.display()))?;
    fs::write(&region_backup, bytes).map_err(|error| {
        format!(
            "Failed to write region backup {}: {error}",
            region_backup.display()
        )
    })
}

fn write_tfc_region(
    tfc_path: &Path,
    backup_dir: &Path,
    offset: usize,
    payload: &[u8],
) -> Result<(), String> {
    backup_tfc_region(tfc_path, backup_dir, offset, payload.len())?;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .open(tfc_path)
        .map_err(|error| format!("Failed to open {}: {error}", tfc_path.display()))?;
    file.seek(SeekFrom::Start(offset as u64))
        .map_err(|error| format!("Failed to seek {}: {error}", tfc_path.display()))?;
    file.write_all(payload)
        .map_err(|error| format!("Failed to patch {}: {error}", tfc_path.display()))
}

fn append_tfc_chunk(tfc_path: &Path, backup_dir: &Path, payload: &[u8]) -> Result<usize, String> {
    let stem = tfc_path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("Textures");
    let length_backup = backup_dir.join(format!("{stem}_APPENDLEN.txt"));
    let full_backup = backup_dir.join(format!(
        "{}.bak",
        tfc_path.file_name().unwrap_or_default().to_string_lossy()
    ));
    if !length_backup.is_file() {
        let original_len = if full_backup.is_file() {
            fs::metadata(&full_backup)
        } else {
            fs::metadata(tfc_path)
        }
        .map_err(|error| format!("Failed to inspect {}: {error}", tfc_path.display()))?
        .len();
        fs::write(&length_backup, original_len.to_string()).map_err(|error| {
            format!(
                "Failed to record original length for {}: {error}",
                tfc_path.display()
            )
        })?;
    }
    let mut file = fs::OpenOptions::new()
        .write(true)
        .open(tfc_path)
        .map_err(|error| format!("Failed to open {}: {error}", tfc_path.display()))?;
    let offset = file
        .seek(SeekFrom::End(0))
        .map_err(|error| format!("Failed to seek {}: {error}", tfc_path.display()))?;
    file.write_all(payload)
        .map_err(|error| format!("Failed to append {}: {error}", tfc_path.display()))?;
    usize::try_from(offset).map_err(|_| "TFC offset exceeds this platform's limits".to_string())
}

fn restore_package_texture_regions(
    package_name: &str,
    game_dir: &Path,
    backup_dir: &Path,
    _base_dir: &Path,
) -> Result<(), String> {
    let package_backup = backup_dir.join(format!("{package_name}.bak"));
    if !package_backup.is_file() {
        return Ok(());
    }
    let raw = fs::read(&package_backup)
        .map_err(|error| format!("Failed to read {}: {error}", package_backup.display()))?;
    let package = EncryptedPackage::load(raw)?;
    let textures = parse_texture_exports(&package, game_dir)?;
    for texture in textures {
        let Some(tfc_name) = texture.tfc_name else {
            continue;
        };
        let tfc_path = crate::patcher::game_path::resolve(&game_dir, format!("{tfc_name}.tfc"));
        for mip in texture.mips {
            if mip.inline_data { continue; }
            let region = tfc_region_backup_path(backup_dir, &tfc_path, mip.tfc_offset);
            if !region.is_file() {
                continue;
            }
            let bytes = fs::read(&region)
                .map_err(|error| format!("Failed to read {}: {error}", region.display()))?;
            let mut file = fs::OpenOptions::new()
                .write(true)
                .open(&tfc_path)
                .map_err(|error| format!("Failed to open {}: {error}", tfc_path.display()))?;
            file.seek(SeekFrom::Start(mip.tfc_offset as u64))
                .and_then(|_| file.write_all(&bytes))
                .map_err(|error| format!("Failed to restore {}: {error}", tfc_path.display()))?;
        }
    }
    // Keep appended TFC chunks until Restore All: other active packages may
    // still point to data appended after this package was patched.
    super::upk_history::install_linked(game_dir, &crate::patcher::game_path::resolve(&game_dir, package_name), &fs::read(&package_backup).map_err(|e| e.to_string())?, "Restore decal")
        .map_err(|error| format!("Failed to restore {package_name}: {error}"))?;
    Ok(())
}
// ============================================================================
// DECAL ITEMS - UI State
// ============================================================================

#[derive(Clone)]
pub struct DecalItem {
    pub name: String,
    pub json_path: PathBuf,
    pub preview_image: Option<Arc<[u8]>>,
    pub body_id: i32,
    pub fields: HashMap<String, PathBuf>,
}

#[derive(Clone)]
pub struct SkinInfo {
    pub id: String,
    pub name: String,
    pub upk_path: String,
    pub asset_path: Option<String>,
    pub shared_package: bool,
}

impl SkinInfo {
    fn same_target(&self, other: &Self) -> bool {
        self.upk_path.eq_ignore_ascii_case(&other.upk_path)
            && (!(self.shared_package || other.shared_package)
                || (self.id == other.id
                    && self.asset_path.as_deref().map(str::to_ascii_lowercase)
                        == other.asset_path.as_deref().map(str::to_ascii_lowercase)))
    }
}

#[derive(Clone)]
pub struct CarSkinInfo {
    pub car_key: String,
    pub car_name: String,
    pub skins: Vec<SkinInfo>,
}

#[derive(Clone)]
pub struct DecalZipEntry {
    pub body_id: i32,
    pub fields: HashMap<String, Vec<u8>>,
    pub field_labels: HashMap<String, String>,
}

// ============================================================================
// DECAL PATCHER STATE - UI State
// ============================================================================

pub struct DecalPatcherState {
    base_dir: PathBuf,
    pub decals_dir: PathBuf,
    pub decals: Vec<DecalItem>,
    pub active_decals: HashMap<String, String>,
    pub processing_target: Option<String>,
    pub progress: Option<f32>,
    pub progress_label: String,
    pub search_input: String,
    pub search_filter: String,
    pub show_applied: bool,
    pub page: usize,
    pub(crate) source: PatchSource,
    pub confirm_delete: Option<DecalItem>,
    pub restore_all_confirmed: bool,
    pub skin_dropdown_filter: String,
    pub car_skins: Vec<CarSkinInfo>,
    /// The body whose decals are being browsed for the selected imported decal.
    pub selected_car: Option<String>,
    /// The catalog owner of the selected target decal. This can be UNIVERSAL.
    pub selected_target_car: Option<String>,
    pub selected_skin_id: Option<String>,
    pub selected_decal_name: Option<String>,
    target_by_decal: HashMap<String, String>,
    body_by_decal: HashMap<String, String>,
    target_filter_by_decal: HashMap<String, String>,
    speed_by_decal: HashMap<String, f32>,
    pub catalog_error: Option<String>,
    catalog: PatchCatalog,
    bodies_catalog: Option<Value>,
    skins_catalog: Option<Value>,
    local_tx: crossbeam_channel::Sender<DecalOp>,
    local_rx: crossbeam_channel::Receiver<DecalOp>,
    web_preview_urls: HashMap<String, (Arc<[u8]>, String)>,
    web_targets: HashMap<String, Vec<(String, String, bool)>>,
    web_targets_signature: u64,
    pending_refreshes: Vec<(String, std::time::Instant)>,
    refresh_checked_at: Option<std::time::Instant>,
}

enum DecalOp {
    RefreshQueued(String),
    RefreshFailed(String),
    Applied {
        name: String,
        active_key: String,
        target_upk: String,
        replaced_keys: Vec<String>,
    },
    Restored {
        active_key: String,
        name: String,
    },
    RestoredAll {
        count: usize,
    },
    Progress {
        fraction: f32,
        label: String,
    },
    Error(String),
}

// ============================================================================
// DECAL PATCHING - Core logic using EncryptedPackage
// ============================================================================

fn package_supports_decal_fields(
    body_id: i32,
    package_path: &Path,
    game_dir: &Path,
    _base_dir: &Path,
    fields: &HashMap<String, Vec<u8>>,
) -> Result<bool, String> {
    let raw = fs::read(package_path)
        .map_err(|error| format!("Failed to read {}: {error}", package_path.display()))?;
    let package = EncryptedPackage::load(raw)?;
    let textures = parse_texture_exports(&package, game_dir)?;
    let effective = fields
        .keys()
        .map(|field| effective_field_key_for_matching(field, fields.len()))
        .collect::<Vec<_>>();
    Ok(!effective.is_empty()
        && effective
            .iter()
            .all(|field| match_texture_export(body_id, field, &textures, None, true).is_some()))
}

fn prepare_specific_decal_carrier(
    body_id: i32,
    target_upk: &str,
    donor_upks: &[String],
    game_dir: &Path,
    backup_dir: &Path,
    base_dir: &Path,
    fields: &HashMap<String, Vec<u8>>,
    progress: &dyn Fn(f32, &str),
) -> Result<bool, String> {
    let target_live = crate::patcher::game_path::resolve(&game_dir, target_upk);
    if package_supports_decal_fields(body_id, &target_live, game_dir, base_dir, fields)? {
        return Ok(false);
    }

    progress(
        0.12,
        &t("prepare-specific-decal-carrier-preparing-a-full-colour-decal-carrier"),
    );
    let target_backup = backup_dir.join(format!("{target_upk}.bak"));
    if !target_backup.is_file() {
        fs::copy(&target_live, &target_backup)
            .map_err(|error| format!("Failed to back up {target_upk}: {error}"))?;
    }
    for donor_upk in donor_upks {
        if donor_upk.eq_ignore_ascii_case(target_upk) {
            continue;
        }
        let donor_live = crate::patcher::game_path::resolve(&game_dir, donor_upk);
        let donor_backup = backup_dir.join(format!("{donor_upk}.bak"));
        let donor = if donor_backup.is_file() {
            &donor_backup
        } else {
            &donor_live
        };
        if !donor.is_file()
            || !package_supports_decal_fields(body_id, donor, game_dir, base_dir, fields)
                .unwrap_or(false)
        {
            continue;
        }
        // Build beside the backups and install through the UPK history, so a
        // later restore or apply does not see the carrier as an outside edit.
        let staged_dir = backup_dir.join("decal-carrier");
        let staged = staged_dir.join(target_upk);
        let result = fs::create_dir_all(&staged_dir)
            .map_err(|error| error.to_string())
            .and_then(|()| {
                crate::cosmetic_upk::patch_for_target(
                    donor,
                    &target_backup,
                    &staged,
                    base_dir,
                    None,
                    None,
                )
            })
            .and_then(|()| fs::read(&staged).map_err(|error| error.to_string()))
            .and_then(|bytes| {
                super::upk_history::install_linked(game_dir, &target_live, &bytes, "Custom decal carrier")
            });
        let _ = fs::remove_file(&staged);
        let _ = fs::remove_dir(&staged_dir);
        result.map_err(|error| {
            format!("Failed to prepare {target_upk} from carrier {donor_upk}: {error}")
        })?;
        progress(0.2, &format!("Using {donor_upk} as the decal carrier..."));
        return Ok(true);
    }
    Err(format!(
        "{target_upk} is a colour-mask decal and no compatible full-colour carrier UPK was found for this car"
    ))
}

fn patch_decal_on_skin(
    body_id: i32,
    target_candidates: &[(String, bool)],
    game_dir: &Path,
    backup_dir: &Path,
    base_dir: &Path,
    png_data_map: &HashMap<String, Vec<u8>>,
    field_labels: &HashMap<String, String>,
    use_live_package: bool,
    force_append: bool,
    progress: &dyn Fn(f32, &str),
) -> Result<(String, Vec<String>), String> {
    load_upk_keys(base_dir)?;
    progress(0.08, &t("patch-decal-on-skin-loading-upk-keys"));
    fs::create_dir_all(backup_dir)
        .map_err(|e| format!("Failed to create backup directory: {e}"))?;

    let total_field_count = png_data_map.len();
    let mut selected = None;
    let mut failures = Vec::new();
    for (index, (candidate, skin_specific)) in target_candidates.iter().enumerate() {
        let upk_path = crate::patcher::game_path::resolve(&game_dir, candidate);
        if !upk_path.is_file() {
            failures.push(format!("{candidate}: file not found"));
            continue;
        }
        progress(
            0.12 + index as f32 * 0.12,
            &format!("Decrypting and decompressing {candidate}..."),
        );
        let backup = backup_dir.join(format!("{candidate}.bak"));
        let source = if !use_live_package && backup.is_file() {
            &backup
        } else {
            &upk_path
        };
        let raw = match fs::read(source) {
            Ok(raw) => raw,
            Err(error) => {
                failures.push(format!("{candidate}: {error}"));
                continue;
            }
        };
        let package = match EncryptedPackage::load(raw) {
            Ok(package) => package,
            Err(error) => {
                failures.push(format!("{candidate}: {error}"));
                continue;
            }
        };
        progress(
            0.16 + index as f32 * 0.12,
            &format!("Extracting texture BulkData from {candidate}..."),
        );
        let textures = match parse_texture_exports(&package, game_dir) {
            Ok(textures) => textures,
            Err(error) => {
                failures.push(format!("{candidate}: {error}"));
                continue;
            }
        };
        let effective_fields: Vec<String> = png_data_map
            .keys()
            .map(|field_key| effective_field_key_for_matching(field_key, total_field_count))
            .collect();
        let valid = !effective_fields.is_empty()
            && effective_fields.iter().all(|field| {
                match_texture_export(body_id, field, &textures, None, *skin_specific).is_some()
            });
        if valid {
            selected = Some((
                candidate.clone(),
                upk_path,
                backup,
                package,
                textures,
                *skin_specific,
            ));
            break;
        }
        failures.push(format!(
            "{candidate}: no matching decal texture (exports: {})",
            textures
                .iter()
                .map(|texture| texture.export_name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    let Some((target_upk, upk_path, backup_upk, mut package, mut textures, skin_specific)) = selected
    else {
        return Err(format!(
            "No compatible decal texture package was found. {}",
            failures.join("; ")
        ));
    };

    if !backup_upk.exists() {
        fs::copy(&upk_path, &backup_upk)
            .map_err(|e| format!("Failed to backup {}: {}", target_upk, e))?;
    }
    if force_append {
        // Appending still requests write access and fails on a TFC held open
        // by Rocket League. Detach BEFORE encoding/writing, not only when the
        // finished patch is published to its runtime slot. Every append below
        // now targets a new private cache, including blank/mask cleanup mips.
        isolate_live_decal_caches(&upk_path, game_dir)?;
        package = EncryptedPackage::load(fs::read(&upk_path).map_err(|e| e.to_string())?)?;
        textures = parse_texture_exports(&package, game_dir)?;
    }
    progress(0.42, &format!("Using {target_upk}..."));
    progress(0.42, &t("patch-decal-on-skin-finding-decal-textures"));

    let mut patched_fields = Vec::new();
    let mut patched_exports = HashSet::new();
    let mut diffuse_patched_mips = HashSet::new();
    let mut diffuse_export_name = None::<String>;

    for (field_index, (field_key, png_bytes)) in png_data_map.iter().enumerate() {
        let label = field_labels.get(field_key).unwrap_or(field_key);
        let effective_key = effective_field_key_for_matching(field_key, total_field_count);
        let Some(texture) =
            match_texture_export(body_id, &effective_key, &textures, None, skin_specific)
        else {
            return Err(format!(
                "No matching texture export for {field_key} ({label})"
            ));
        };
        progress(
            0.45 + 0.35 * (field_index as f32 / png_data_map.len().max(1) as f32),
            &format!("Patching {label}..."),
        );
        if !patched_exports.insert(texture.export_name.to_ascii_lowercase()) {
            return Err(format!(
                "Multiple imported fields map to {}; use one image per texture",
                texture.export_name
            ));
        }
        tracing::info!(
            "[Decals] {field_key} ({label}) -> {} ({:?}) in {target_upk}",
            texture.export_name,
            texture.mips.first().map(|mip| mip.format)
        );
        let tfc_path = texture.tfc_name.as_ref().map(|name| crate::patcher::game_path::resolve(game_dir, format!("{name}.tfc")));
        if texture.mips.iter().any(|m| !m.inline_data) && !tfc_path.as_ref().is_some_and(|p| p.is_file()) {
            return Err(format!("Missing external texture cache for {}", texture.export_name));
        }
        let source = image::load_from_memory(png_bytes)
            .map_err(|error| format!("Failed to load '{}': {error}", label))?
            .to_rgba8();
        let force_opaque_alpha = skin_specific
            && effective_key.contains("diffuse")
            && !effective_key.contains("mask")
            && !texture
                .export_name
                .to_ascii_lowercase()
                .ends_with("_basecolor");
        let mut patched_mips = 0usize;

        for (mip_index, mip) in texture.mips.iter().enumerate() {
            let side = texture_mip_side(mip);
            let valid_size = match mip.format {
                TextureFormat::Dxt1 => side * side == mip.disk_size * 2,
                TextureFormat::Dxt5 => side * side == mip.disk_size,
                TextureFormat::Bgra8 => side * side * 4 == mip.disk_size,
            };
            if side == 0 || !valid_size {
                continue;
            }
            let resized = resize_rgba_isolated(&source, side as u32, side as u32);
            let encoded = match mip.format {
                TextureFormat::Dxt1 => image_to_dxt1(&resized, side, side),
                TextureFormat::Dxt5 => {
                    image_to_dxt5_with_alpha(&resized, side, side, force_opaque_alpha)
                }
                TextureFormat::Bgra8 => image_to_bgra8(&resized),
            };
            if encoded.len() != mip.disk_size {
                return Err(format!(
                    "{} mip size mismatch: {} != {}",
                    texture.export_name,
                    encoded.len(),
                    mip.disk_size
                ));
            }
            if mip.inline_data {
                package.logical_data[mip.offset_field..mip.offset_field + encoded.len()].copy_from_slice(&encoded);
                package.mark_modified_range(mip.offset_field, mip.offset_field + encoded.len())?;
            } else {
                let tfc_path = tfc_path.as_ref().ok_or("Missing external texture cache")?;
            let block_count = mip.disk_size.div_ceil(131_072);
            let available_compressed = mip
                .memory_size
                .checked_sub(16 + block_count * 8)
                .ok_or("Invalid TFC mip allocation")?;
            match (!force_append)
                .then(|| build_tfc_chunk(&encoded, Some(available_compressed)))
                .transpose()
            {
                Ok(Some(chunk))
                    if mip.tfc_offset.checked_add(chunk.len()).is_some_and(|end| {
                        fs::metadata(&tfc_path)
                            .map(|metadata| end as u64 <= metadata.len())
                            .unwrap_or(false)
                    }) =>
                {
                    write_tfc_region(&tfc_path, backup_dir, mip.tfc_offset, &chunk)?;
                }
                _ => {
                    let chunk = build_tfc_chunk(&encoded, None)?;
                    let new_offset = append_tfc_chunk(&tfc_path, backup_dir, &chunk)?;
                    if mip.legacy_offset {
                        let value = u32::try_from(new_offset)
                            .map_err(|_| "TFC file exceeds legacy 32-bit offsets")?;
                        package.logical_data[mip.offset_field..mip.offset_field + 4]
                            .copy_from_slice(&value.to_le_bytes());
                        package.mark_modified_range(mip.offset_field, mip.offset_field + 4)?;
                    } else {
                        package.logical_data[mip.offset_field..mip.offset_field + 8]
                            .copy_from_slice(&(new_offset as i64).to_le_bytes());
                        package.mark_modified_range(mip.offset_field, mip.offset_field + 8)?;
                    }
                    let chunk_len =
                        i32::try_from(chunk.len()).map_err(|_| "TFC chunk is too large")?;
                    package.logical_data[mip.memory_size_field..mip.memory_size_field + 4]
                        .copy_from_slice(&chunk_len.to_le_bytes());
                    package
                        .mark_modified_range(mip.memory_size_field, mip.memory_size_field + 4)?;
                }
            }
            }
            patched_mips += 1;
            if skin_specific && effective_key.contains("diffuse") {
                diffuse_patched_mips.insert(mip_index);
                diffuse_export_name = Some(texture.export_name.clone());
            }
        }
        if patched_mips == 0 {
            return Err(format!(
                "'{}' matched '{}' but none of its mips could be patched",
                label, texture.export_name
            ));
        }
        patched_fields.push(label.clone());
    }

    if patched_fields.is_empty() {
        return Err("No textures were patched successfully".to_string());
    }

    let has_imported_mask = png_data_map.keys().any(|field_key| {
        effective_field_key_for_matching(field_key, total_field_count).contains("mask")
    });

    // The matching BlankSkin mip chain can still project the target decal's
    // artwork over a replacement texture. Clear it for both body and
    // skin-specific carriers so decals such as Complexity cannot bleed through.
    if let Some(diffuse_name) = diffuse_export_name.as_deref() {
        if !diffuse_patched_mips.is_empty() {
            let diffuse_sides = textures
                .iter()
                .find(|texture| texture.export_name == diffuse_name)
                .map(|texture| {
                    texture
                        .mips
                        .iter()
                        .map(texture_mip_side)
                        .collect::<Vec<_>>()
                });
            let mut blanks: Vec<&TextureExport> = textures
                .iter()
                .filter(|texture| {
                    texture
                        .export_name
                        .to_ascii_lowercase()
                        .contains("blankskin")
                })
                .collect();
            if let Some(pinned) = startup_upk_field_override(body_id, "blankskin") {
                if let Some(texture) = blanks
                    .iter()
                    .copied()
                    .find(|texture| texture.export_name.eq_ignore_ascii_case(pinned))
                {
                    blanks = vec![texture];
                }
            }
            let matching_blanks = diffuse_sides
                .as_ref()
                .map(|sides| {
                    blanks
                        .iter()
                        .copied()
                        .filter(|texture| {
                            texture
                                .mips
                                .iter()
                                .map(texture_mip_side)
                                .eq(sides.iter().copied())
                        })
                        .collect::<Vec<_>>()
                })
                .filter(|matches| !matches.is_empty())
                .unwrap_or(blanks);
            let mut cleanup_textures = matching_blanks;
            if skin_specific && !has_imported_mask {
                // A full-colour replacement without its own mask must not
                // inherit the selected decal's RGB mask. That mask is what
                // keeps a logo such as Complexity visible over the new art.
                cleanup_textures.extend(textures.iter().filter(|texture| {
                    let name = texture.export_name.to_ascii_lowercase();
                    name.ends_with("_rgb") && (name.starts_with("skin_") || name.contains("_skin_"))
                }));
            }
            for blank in cleanup_textures {
                progress(0.82, &t("patch-decal-on-skin-patching-blankskin"));
                let tfc_path = blank.tfc_name.as_ref().map(|name| crate::patcher::game_path::resolve(game_dir, format!("{name}.tfc")));
                for mip_index in diffuse_patched_mips.iter().copied() {
                    let Some(mip) = blank.mips.get(mip_index) else {
                        continue;
                    };
                    let side = texture_mip_side(mip);
                    let valid_size = match mip.format {
                        TextureFormat::Dxt1 => side * side == mip.disk_size * 2,
                        TextureFormat::Dxt5 => side * side == mip.disk_size,
                        TextureFormat::Bgra8 => side * side * 4 == mip.disk_size,
                    };
                    if side == 0 || !valid_size {
                        continue;
                    }
                    let mut black = vec![0u8; mip.disk_size];
                    if mip.format == TextureFormat::Dxt5 {
                        for block in black.chunks_exact_mut(BLACK_DXT5_BLOCK.len()) {
                            block.copy_from_slice(&BLACK_DXT5_BLOCK);
                        }
                    }
                    if mip.inline_data {
                        package.logical_data[mip.offset_field..mip.offset_field + black.len()].copy_from_slice(&black);
                        package.mark_modified_range(mip.offset_field, mip.offset_field + black.len())?;
                        continue;
                    }
                    let tfc_path = tfc_path.as_ref().ok_or("BlankSkin has no external texture cache")?;
                    if force_append {
                        let chunk = build_tfc_chunk(&black, None)?;
                        let new_offset = append_tfc_chunk(&tfc_path, backup_dir, &chunk)?;
                        if mip.legacy_offset {
                            let value = u32::try_from(new_offset)
                                .map_err(|_| "TFC file exceeds legacy 32-bit offsets")?;
                            package.logical_data[mip.offset_field..mip.offset_field + 4]
                                .copy_from_slice(&value.to_le_bytes());
                            package.mark_modified_range(mip.offset_field, mip.offset_field + 4)?;
                        } else {
                            package.logical_data[mip.offset_field..mip.offset_field + 8]
                                .copy_from_slice(&(new_offset as i64).to_le_bytes());
                            package.mark_modified_range(mip.offset_field, mip.offset_field + 8)?;
                        }
                        let chunk_len =
                            i32::try_from(chunk.len()).map_err(|_| "TFC chunk is too large")?;
                        package.logical_data[mip.memory_size_field..mip.memory_size_field + 4]
                            .copy_from_slice(&chunk_len.to_le_bytes());
                        package.mark_modified_range(
                            mip.memory_size_field,
                            mip.memory_size_field + 4,
                        )?;
                    } else {
                        let block_count = mip.disk_size.div_ceil(131_072);
                        let Some(available) = mip.memory_size.checked_sub(16 + block_count * 8)
                        else {
                            continue;
                        };
                        if let Ok(chunk) = build_tfc_chunk(&black, Some(available)) {
                            write_tfc_region(&tfc_path, backup_dir, mip.tfc_offset, &chunk)?;
                        }
                    }
                }
            }
        }
    }

    let final_out = package.upk.repacked()?;
    progress(0.9, &t("patch-decal-on-skin-encrypting-patched-upk"));
    super::upk_history::install_linked(game_dir, &upk_path, &final_out, "Custom decal")?;
    progress(1.0, &t("patch-decal-on-skin-decal-patch-complete"));
    Ok((target_upk, patched_fields))
}

// ============================================================================
// DECAL PATCHER STATE IMPL
// ============================================================================

fn restore_decal_candidates(
    target_candidates: &[String],
    cooked_pc: &Path,
    backups_dir: &Path,
) -> Result<(), String> {
    let mut restored_package = false;
    for target_upk in target_candidates {
        let backup_upk = backups_dir.join(format!("{target_upk}.bak"));
        // Legacy whole-file Startup.upk backups predate Titles; keep the backup
        // for a later restore rather than erase active title edits.
        if backup_upk.is_file() && !super::title_patcher::owns(cooked_pc, target_upk) {
            super::upk_history::install_linked(cooked_pc, &crate::patcher::game_path::resolve(&cooked_pc, target_upk), &fs::read(&backup_upk).map_err(|e| e.to_string())?, "Restore decal")
                .map_err(|error| format!("Failed to restore {target_upk}: {error}"))?;
            restored_package = true;
        }
    }
    if !restored_package {
        return Err("No decal package backup was found".to_string());
    }
    let entries: Vec<PathBuf> = fs::read_dir(backups_dir)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .collect()
        })
        .unwrap_or_default();
    let mut restored_regions = false;
    for path in &entries {
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let Some(stem) = name.strip_suffix("_tfc.bin") else {
            continue;
        };
        let Some((tfc_stem, offset)) = stem.rsplit_once('_') else {
            continue;
        };
        let Ok(offset) = offset.parse::<u64>() else {
            continue;
        };
        let tfc_path = crate::patcher::game_path::resolve(&cooked_pc, format!("{tfc_stem}.tfc"));
        let bytes = fs::read(path)
            .map_err(|error| format!("Failed to read {}: {error}", path.display()))?;
        let mut file = fs::OpenOptions::new()
            .write(true)
            .open(&tfc_path)
            .map_err(|error| format!("Failed to open {}: {error}", tfc_path.display()))?;
        file.seek(SeekFrom::Start(offset))
            .and_then(|_| file.write_all(&bytes))
            .map_err(|error| format!("Failed to restore {}: {error}", tfc_path.display()))?;
        restored_regions = true;
    }
    for path in &entries {
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let Some(stem) = name.strip_suffix("_APPENDLEN.txt") else {
            continue;
        };
        let Ok(length) = fs::read_to_string(path).and_then(|value| {
            value
                .trim()
                .parse::<u64>()
                .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))
        }) else {
            continue;
        };
        let tfc_path = crate::patcher::game_path::resolve(&cooked_pc, format!("{stem}.tfc"));
        fs::OpenOptions::new()
            .write(true)
            .open(&tfc_path)
            .and_then(|file| file.set_len(length))
            .map_err(|error| format!("Failed to truncate {}: {error}", tfc_path.display()))?;
        restored_regions = true;
    }
    // Compatibility with backups created by the previous full-file Rust
    // implementation. New applies use surgical region backups above.
    if !restored_regions {
        for path in &entries {
            let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            if let Some(original_name) = name.strip_suffix(".tfc.bak") {
                fs::copy(path, crate::patcher::game_path::resolve(&cooked_pc, format!("{original_name}.tfc")))
                    .map_err(|error| format!("Failed to restore {original_name}.tfc: {error}"))?;
            }
        }
    }
    Ok(())
}

fn restore_all_decal_files(
    target_candidates: &[String],
    cooked_pc: &Path,
    backups_dir: &Path,
) -> Result<usize, String> {
    let package_count = target_candidates
        .iter()
        .filter(|target| backups_dir.join(format!("{target}.bak")).is_file())
        .count();
    let tfc_count = fs::read_dir(backups_dir)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .filter(|entry| {
                    entry
                        .file_name()
                        .to_str()
                        .is_some_and(|name| name.ends_with(".tfc.bak"))
                })
                .count()
        })
        .unwrap_or_default();
    restore_decal_candidates(target_candidates, cooked_pc, backups_dir)?;
    Ok(package_count + tfc_count)
}

pub(crate) fn restore_uninstall_targets(
    targets: &[(String, Option<String>)],
    cooked: &Path,
    backups: &Path,
    base: &Path,
) -> Result<(), String> {
    for (name, asset) in targets {
        if let Some(asset) = asset {
            super::decal_variant::restore_product(
                &cooked.join(name), &backups.join(format!("{name}.bak")), asset,
            )?;
        } else {
            restore_package_texture_regions(name, cooked, backups, base)?;
        }
    }
    Ok(())
}

pub(crate) fn restore_for_uninstall(cooked: &Path, backups: &Path) -> Result<(), String> {
    let mut targets = Vec::new();
    let mut has_regions = false;
    for entry in fs::read_dir(backups).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Some(target) = name.strip_suffix(".upk.bak") {
            targets.push(format!("{target}.upk"));
        }
        has_regions |= name.ends_with("_tfc.bin") || name.ends_with("_APPENDLEN.txt");
    }
    if !targets.is_empty() { restore_all_decal_files(&targets, cooked, backups)?; }
    else if has_regions { return Err("Texture recovery data has no matching package backup. Verify Rocket League files before uninstalling.".into()); }
    Ok(())
}

fn decal_catalog_id(value: Option<&Value>) -> Option<i32> {
    value.and_then(|value| {
        value
            .as_i64()
            .and_then(|id| i32::try_from(id).ok())
            .or_else(|| value.as_str()?.parse().ok())
    })
}

fn normalize_catalog_name(value: &str) -> String {
    value
        .chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn sort_and_deduplicate_decal_targets(
    targets: &mut Vec<(String, SkinInfo)>,
    preferred_car_key: &str,
) {
    targets.sort_by(|left, right| {
        left.1
            .name
            .to_ascii_lowercase()
            .cmp(&right.1.name.to_ascii_lowercase())
            .then_with(|| {
                let left_is_fallback = !left.0.eq_ignore_ascii_case(preferred_car_key);
                let right_is_fallback = !right.0.eq_ignore_ascii_case(preferred_car_key);
                left_is_fallback.cmp(&right_is_fallback)
            })
            .then_with(|| left.0.cmp(&right.0))
    });

    // Deduplicate aliases of the same product, preserving products that share
    // a package or display name. Prefer the selected car over universal aliases.
    let mut seen_products = HashSet::new();
    targets.retain(|(_, skin)| {
        seen_products.insert((
            skin.id.clone(),
            skin.asset_path
                .as_deref()
                .unwrap_or(&skin.upk_path)
                .to_ascii_lowercase(),
        ))
    });
}

impl DecalPatcherState {
    pub fn preset_item_available(&self, decal_name: &str, car_key: &str, skin_id: &str) -> bool {
        self.decals.iter().any(|decal| decal.name == decal_name)
            && self.find_skin(car_key, skin_id).is_ok()
    }

    pub fn new(base_dir: &Path, config: &Config) -> Self {
        let decals_dir = base_dir.join("decals");
        let _ = fs::create_dir_all(&decals_dir);

        let (local_tx, local_rx) = crossbeam_channel::unbounded();

        let state = Self {
            base_dir: base_dir.to_path_buf(),
            decals_dir,
            decals: Vec::new(),
            active_decals: config.patcher.active_decals.clone(),
            processing_target: None,
            progress: None,
            progress_label: String::new(),
            search_input: String::new(),
            search_filter: String::new(),
            show_applied: false,
            page: 0,
            source: config.patcher.decal_source,
            confirm_delete: None,
            restore_all_confirmed: false,
            car_skins: Vec::new(),
            selected_car: None,
            selected_target_car: None,
            selected_skin_id: None,
            selected_decal_name: None,
            target_by_decal: HashMap::new(),
            body_by_decal: HashMap::new(),
            target_filter_by_decal: HashMap::new(),
            speed_by_decal: HashMap::new(),
            catalog_error: None,
            catalog: PatchCatalog::new(base_dir, "decal"),
            bodies_catalog: None,
            skins_catalog: None,
            skin_dropdown_filter: String::new(),
            local_tx,
            local_rx,
            web_preview_urls: HashMap::new(),
            web_targets: HashMap::new(),
            web_targets_signature: 0,
            pending_refreshes: Vec::new(),
            refresh_checked_at: None,
        };

        state
    }

    fn find_skin(&self, car_key: &str, skin_id: &str) -> Result<SkinInfo, String> {
        let car = self
            .car_skins
            .iter()
            .find(|c| c.car_key == car_key)
            .ok_or_else(|| format!("Car '{}' not found", car_key))?;

        let skin = car
            .skins
            .iter()
            .find(|s| s.id == skin_id)
            .ok_or_else(|| format!("Skin '{}' not found for car '{}'", skin_id, car_key))?;

        Ok(skin.clone())
    }

    fn target_is_patched(&self, car_key: &str, skin: &SkinInfo) -> bool {
        let key = format!("{car_key}|{}", skin.id);
        self.active_decals.contains_key(&key)
            || self.active_decals.keys().any(|active| {
                active
                    .split_once('|')
                    .and_then(|(active_car, active_skin)| {
                        self.find_skin(active_car, active_skin).ok()
                    })
                    .is_some_and(|active_skin| active_skin.same_target(skin))
            })
    }

    pub fn target_display_name(&self, active_key: &str) -> String {
        let Some((car_key, skin_id)) = active_key.split_once('|') else {
            return active_key.to_string();
        };
        self.car_skins
            .iter()
            .find(|car| car.car_key == car_key)
            .and_then(|car| {
                car.skins
                    .iter()
                    .find(|skin| skin.id == skin_id)
                    .map(|skin| format!("{} · {}", car.car_name, skin.name))
            })
            .unwrap_or_else(|| active_key.to_string())
    }

    pub fn set_catalogs(&mut self, skins: Value, bodies: Value) -> Result<(), String> {
        self.skins_catalog = Some(skins);
        self.bodies_catalog = Some(bodies);
        self.web_targets.clear();
        self.load_car_skins();
        if let Some(error) = self.catalog_error.clone() {
            return Err(error);
        }
        self.refresh_decals();
        Ok(())
    }

    fn load_car_skins(&mut self) {
        self.catalog_error = None;

        let Some(json) = self.skins_catalog.as_ref() else {
            self.car_skins.clear();
            self.catalog_error =
                Some(t("load-car-skins-the-skins-catalog-has-not-been").to_string());
            return;
        };

        let cars = match json.get("cars").and_then(|v| v.as_object()) {
            Some(c) => c,
            None => {
                self.car_skins.clear();
                self.catalog_error =
                    Some(t("load-car-skins-no-cars-object-found-in-skins").to_string());
                return;
            }
        };

        let mut car_skins = Vec::new();
        for (car_key, car_data) in cars {
            let skins = match car_data.get("skins").and_then(|v| v.as_array()) {
                Some(s) => s,
                None => continue,
            };

            let car_name = Self::format_car_name(car_key);
            let mut skin_list = Vec::new();

            for skin in skins {
                let id = match skin.get("id").and_then(|v| {
                    v.as_str()
                        .map(str::to_string)
                        .or_else(|| v.as_i64().map(|id| id.to_string()))
                }) {
                    Some(id) => id,
                    None => continue,
                };
                let name = match skin.get("name").and_then(|v| v.as_str()) {
                    Some(n) => n.to_string(),
                    None => continue,
                };
                let upk_path = match skin.get("upk_path").and_then(|v| v.as_str()) {
                    Some(s) => s.to_string(),
                    None => continue,
                };
                skin_list.push(SkinInfo {
                    id,
                    name,
                    upk_path,
                    asset_path: skin.get("path").and_then(Value::as_str).map(str::to_string),
                    shared_package: false,
                });
            }

            if !skin_list.is_empty() {
                car_skins.push(CarSkinInfo {
                    car_key: car_key.to_string(),
                    car_name,
                    skins: skin_list,
                });
            }
        }

        let mut packages: HashMap<String, HashSet<String>> = HashMap::new();
        for car in &car_skins {
            for skin in &car.skins {
                packages
                    .entry(skin.upk_path.to_ascii_lowercase())
                    .or_default()
                    .insert(skin.id.clone());
            }
        }
        for car in &mut car_skins {
            for skin in &mut car.skins {
                skin.shared_package = packages[&skin.upk_path.to_ascii_lowercase()].len() > 1;
            }
        }
        car_skins.sort_by(|a, b| a.car_name.cmp(&b.car_name));
        self.car_skins = car_skins;
        if !self.car_skins.is_empty() {
            self.catalog_error = None;
        }
    }

    fn format_car_name(raw: &str) -> String {
        raw.split('_')
            .map(|w| {
                let mut c = w.chars();
                match c.next() {
                    None => String::new(),
                    Some(f) => {
                        f.to_uppercase().collect::<String>() + c.as_str().to_lowercase().as_str()
                    }
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub fn refresh_decals(&mut self) {
        self.decals.clear();
        if !self.decals_dir.exists() {
            return;
        }

        let mut to_visit = vec![self.decals_dir.clone()];
        while let Some(dir) = to_visit.pop() {
            if let Ok(entries) = fs::read_dir(&dir) {
                for entry in entries.filter_map(|e| e.ok()) {
                    let path = entry.path();
                    if path.is_dir() {
                        let staging =
                            path.file_name()
                                .and_then(|name| name.to_str())
                                .is_some_and(|name| {
                                    name.starts_with("temp_import_")
                                        || name.starts_with("temp_previous_")
                                });
                        if !staging {
                            to_visit.push(path);
                        }
                    } else if path.extension().and_then(|s| s.to_str()) == Some("json") {
                        self.parse_decal_json(&path);
                    }
                }
            }
        }
    }

    fn parse_decal_json(&mut self, json_path: &Path) {
        if let Ok(content) = fs::read_to_string(json_path) {
            if let Ok(parsed) = serde_json::from_str::<Value>(&content) {
                if let Some(obj) = parsed.as_object() {
                    for (pack_name, pack_data) in obj {
                        let body_id = pack_data
                            .get("BodyID")
                            .or(pack_data.get("body_id"))
                            .and_then(|v| v.as_i64())
                            .unwrap_or(0) as i32;

                        let mut fields = HashMap::new();
                        let mut preview_image = None;

                        let parent = json_path.parent().unwrap_or(Path::new(""));
                        for section_name in ["Body", "Chassis"] {
                            let section = pack_data
                                .get(section_name)
                                .or_else(|| pack_data.get(section_name.to_ascii_lowercase()));
                            if let Some(section) = section.and_then(Value::as_object) {
                                for (field_key, field_value) in section {
                                    if is_decal_identifier_field(field_key) {
                                        continue;
                                    }
                                    if let Some(filename) = field_value.as_str() {
                                        let image_path = parent.join(filename);
                                        let extension = image_path
                                            .extension()
                                            .and_then(|x| x.to_str())
                                            .unwrap_or("")
                                            .to_ascii_lowercase();
                                        if !matches!(
                                            extension.as_str(),
                                            "png" | "jpg" | "jpeg" | "webp" | "bmp" | "gif"
                                        ) {
                                            continue;
                                        }
                                        if preview_image.is_none() && section_name == "Body" {
                                            if let Ok(bytes) = fs::read(&image_path) {
                                                preview_image = Some(Arc::from(bytes));
                                            }
                                        }
                                        let key = if section_name == "Chassis" {
                                            format!("Chassis.{field_key}")
                                        } else {
                                            field_key.clone()
                                        };
                                        fields.insert(key, image_path);
                                    }
                                }
                            }
                        }

                        if !fields.is_empty() {
                            let display_name = pack_name.to_string();

                            self.decals.push(DecalItem {
                                name: display_name,
                                json_path: json_path.to_path_buf(),
                                preview_image,
                                body_id,
                                fields,
                            });
                        }
                    }
                }
            }
        }
    }

    fn lookup_body_name(&self, body_id: i32) -> String {
        if let Some(json) = self.load_bodies_catalog() {
            if let Some(bodies) = json.get("bodies").and_then(Value::as_array) {
                for body in bodies {
                    if decal_catalog_id(body.get("id")) == Some(body_id) {
                        if let Some(name) = body.get("name").and_then(Value::as_str) {
                            return name.to_string();
                        }
                    }
                }
            }
        }
        format!("Body {}", body_id)
    }

    fn car_key_for_body_id(&self, body_id: i32) -> Option<String> {
        let body_name = self.lookup_body_name(body_id);
        let normalized_body = normalize_catalog_name(&body_name);
        self.car_skins
            .iter()
            .find(|car| {
                normalize_catalog_name(&car.car_name) == normalized_body
                    || normalize_catalog_name(&car.car_key) == normalized_body
            })
            .map(|car| car.car_key.clone())
    }

    pub(crate) fn catalog_cars(&self) -> Vec<(String, String)> {
        let mut cars = self.car_skins.iter()
            .filter(|car| !car.car_key.eq_ignore_ascii_case("universal"))
            .map(|car| (car.car_key.clone(), car.car_name.clone()))
            .collect::<Vec<_>>();
        let bodies = self.bodies_catalog.as_ref()
            .and_then(|catalog| catalog.get("bodies"))
            .and_then(Value::as_array);
        for body in bodies.into_iter().flatten() {
            let Some(name) = body.get("name").and_then(Value::as_str) else {
                continue;
            };
            let normalized = normalize_catalog_name(name);
            if !cars.iter().any(|(key, label)| {
                normalize_catalog_name(key) == normalized || normalize_catalog_name(label) == normalized
            }) {
                cars.push((name.to_owned(), name.to_owned()));
            }
        }
        cars.sort_by(|left, right| left.1.cmp(&right.1));
        cars
    }

    pub(crate) fn decal_targets_for_body(&self, body_car_key: &str) -> Vec<(String, SkinInfo)> {
        let mut targets = self
            .car_skins
            .iter()
            .filter(|car| {
                car.car_key.eq_ignore_ascii_case(body_car_key)
                    || car.car_key.eq_ignore_ascii_case("UNIVERSAL")
            })
            .flat_map(|car| {
                car.skins
                    .iter()
                    .cloned()
                    .map(move |skin| (car.car_key.clone(), skin))
            })
            .collect::<Vec<_>>();
        sort_and_deduplicate_decal_targets(&mut targets, body_car_key);
        targets
    }

    fn visible_decal_targets_for_body(
        &self,
        body_car_key: &str,
        owned_ids: &HashSet<i64>,
        only_owned: bool,
    ) -> Vec<(String, SkinInfo)> {
        self.decal_targets_for_body(body_car_key)
            .into_iter()
            .filter(|(_, skin)| {
                !only_owned
                    || skin
                        .id
                        .parse::<i64>()
                        .ok()
                        .is_some_and(|id| owned_ids.contains(&id))
            })
            .collect()
    }

    fn carrier_skins(&self, body_car_key: Option<&str>, target_car_key: &str) -> Vec<SkinInfo> {
        let carrier_key = body_car_key.unwrap_or(target_car_key);
        self.car_skins
            .iter()
            .find(|car| car.car_key.eq_ignore_ascii_case(carrier_key))
            .map(|car| car.skins.clone())
            .unwrap_or_default()
    }

    fn lookup_body_upk(&self, body_id: i32) -> Option<String> {
        let json = self.load_bodies_catalog()?;
        json.get("bodies")?
            .as_array()?
            .iter()
            .find(|body| decal_catalog_id(body.get("id")) == Some(body_id))?
            .get("upk_path")?
            .as_str()
            .map(str::to_string)
    }

    fn load_bodies_catalog(&self) -> Option<&Value> {
        self.bodies_catalog.as_ref()
    }

    fn validate_key_file(&self) -> Result<(), String> {
        load_upk_keys(&self.base_dir).map(|_| ())
    }

    fn build_backend_entry(&self, decal: &DecalItem) -> Result<DecalZipEntry, String> {
        let mut fields_map = HashMap::new();
        let mut field_labels = HashMap::new();
        // Both fields target the same decal artwork slot. Bundles can include
        // both, so prefer the explicit body diffuse and keep the legacy field
        // only when it is the sole diffuse alias.
        let has_diffuse = decal
            .fields
            .keys()
            .any(|key| key.eq_ignore_ascii_case("diffuse"));
        for (key, path) in &decal.fields {
            if key.to_ascii_lowercase().starts_with("chassis.")
                || (has_diffuse && key.eq_ignore_ascii_case("1_diffuse_skin"))
            {
                continue;
            }
            {
                let bytes = fs::read(path).map_err(|error| {
                    format!("Cannot read {key} texture {}: {error}", path.display())
                })?;
                image::load_from_memory(&bytes).map_err(|error| {
                    format!("Invalid {key} texture {}: {error}", path.display())
                })?;
                fields_map.insert(key.clone(), bytes);
                field_labels.insert(
                    key.clone(),
                    path.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_string(),
                );
            }
        }

        if fields_map.is_empty() {
            return Err("The decal contains no supported body or finish textures; chassis textures are skipped for now".into());
        }
        Ok(DecalZipEntry {
            body_id: decal.body_id,
            fields: fields_map,
            field_labels,
        })
    }

    pub fn apply_decal_to_skin(
        &mut self,
        decal_name: &str,
        car_key: &str,
        skin_id: &str,
        speed: f32,
        cooked_pc: &Path,
        backups_dir: &Path,
        tx: &Sender<AppMsg>,
        ctx: &egui::Context,
    ) -> Result<(), String> {
        let live_apply = hebnix_sdk::process::is_rocket_league_running();
        if live_apply && !super::live_cosmetics::managed() {
            return Err("Install Live Cosmetics with Rocket League closed before patching decals live".into());
        }
        if self.processing_target.is_some() { return Err("Wait for the current decal operation to finish".into()); }
        crate::patcher::backup_guard::check_install(cooked_pc, backups_dir)?;
        self.validate_key_file()?;

        let decal_name_owned = decal_name.to_string();
        let car_key_owned = car_key.to_string();
        let skin_id_owned = skin_id.to_string();

        let skin_info = self.find_skin(car_key, skin_id)?;
        let active_key = format!("{car_key}|{skin_id}");
        let legacy_package = !live_apply && skin_info.shared_package
            && super::decal_variant::legacy_shared_package(
                &crate::patcher::game_path::resolve(&cooked_pc, &skin_info.upk_path),
                &backups_dir.join(format!("{}.bak", skin_info.upk_path)),
            )?;
        let replaced_keys = self
            .active_decals
            .keys()
            .filter(|key| {
                *key == &active_key
                    || key
                        .split_once('|')
                        .and_then(|(active_car, active_skin)| {
                            self.find_skin(active_car, active_skin).ok()
                        })
                        .is_some_and(|skin| {
                            skin.same_target(&skin_info)
                                || (legacy_package
                                    && skin.upk_path.eq_ignore_ascii_case(&skin_info.upk_path))
                        })
            })
            .cloned()
            .collect::<Vec<_>>();
        // Replacing a preset target is intentional. The worker restores the
        // original texture regions below before installing the requested decal.

        let decal = self
            .decals
            .iter()
            .find(|d| d.name == decal_name)
            .ok_or_else(|| format!("Decal '{}' not found", decal_name))?;
        if let Some(expected_car) = self.car_key_for_body_id(decal.body_id) {
            if expected_car != car_key && !car_key.eq_ignore_ascii_case("UNIVERSAL") {
                return Err(format!(
                    "'{}' is for {}, not {}",
                    decal_name,
                    self.lookup_body_name(decal.body_id),
                    car_key
                ));
            }
        }
        // The imported decal's BodyID constrains which car can be targeted, while
        // the selected catalog skin is the concrete decal package to replace.
        // Never fall back to Body_*.upk or Startup.upk here: those textures are
        // shared by the whole car and are not a skin/decal replacement.
        let target_candidates = vec![(skin_info.upk_path.clone(), true)];

        let car_info = self
            .car_skins
            .iter()
            .find(|c| c.car_key == car_key)
            .ok_or_else(|| format!("Car '{}' not found", car_key))?;
        // Universal is the target's catalog owner, not the imported decal's
        // body. Its carrier still needs that body's UVs and material bindings.
        let carrier_car_key = self.car_key_for_body_id(decal.body_id);
        let mut donor_skins = self.carrier_skins(carrier_car_key.as_deref(), car_key);
        donor_skins.sort_by_key(|skin| {
            let name = skin.name.to_ascii_lowercase();
            let preferred =
                name.contains("esports") || name.contains("(home)") || name.contains("(away)");
            (!preferred, skin.name.clone())
        });
        let carrier_sources: Vec<_> = donor_skins
            .iter()
            .filter_map(|skin| Some((skin.upk_path.clone(), skin.asset_path.clone()?)))
            .collect();
        let donor_upks = donor_skins
            .into_iter()
            .map(|skin| skin.upk_path)
            .collect::<Vec<_>>();
        let entry = self.build_backend_entry(decal)?;
        self.processing_target = Some(format!("{} -> {}", decal_name, skin_info.name));

        let _ = tx.send(AppMsg::Log(format!(
            "[Decals] Applying '{}' for {}'s {} skin (checking: {})",
            decal_name,
            car_info.car_name,
            skin_info.name,
            target_candidates
                .iter()
                .map(|(target, _)| target.as_str())
                .collect::<Vec<_>>()
                .join(" -> ")
        )));

        // Spawn thread for patching
        let decal_name_clone = decal_name_owned.clone();
        let car_key_clone = car_key_owned.clone();
        let skin_id_clone = skin_id_owned.clone();
        let cooked_clone = cooked_pc.to_path_buf();
        let backups_clone = backups_dir.to_path_buf();
        let base_dir_clone = self.base_dir.clone();
        let fields_clone = entry.fields.clone();
        let field_labels_clone = entry.field_labels.clone();
        let target_candidates_clone = target_candidates.clone();
        let selected_skin_upk = skin_info.upk_path.clone();
        let selected_skin_asset = skin_info.asset_path.clone();
        let shared_package = skin_info.shared_package;
        let donor_upks_clone = donor_upks;
        let local_tx = self.local_tx.clone();
        let ctx_clone = ctx.clone();
        let replaced_keys_clone = replaced_keys;

        std::thread::spawn(move || {
            let mut live_revision = None;
            // Receipt verification hashes/reads large packages. Never run it
            // on the UI thread when Apply is clicked.
            if live_apply {
                let ready = super::live_cosmetics::require_live_decals(&cooked_clone).and_then(|()| {
                    if shared_package && super::decal_variant::legacy_shared_package(
                        &crate::patcher::game_path::resolve(&cooked_clone, &selected_skin_upk),
                        &backups_clone.join(format!("{selected_skin_upk}.bak")))? {
                        return Err("Restore this legacy shared decal with Rocket League closed before patching it live".into());
                    }
                    Ok(())
                });
                if let Err(error) = ready {
                    let _ = local_tx.send(DecalOp::Error(error));
                    ctx_clone.request_repaint();
                    return;
                }
            }
            let progress_tx = local_tx.clone();
            let snapshot =
                fs::read(crate::patcher::game_path::resolve(&cooked_clone, &selected_skin_upk)).map_err(|error| error.to_string());
            let result = if shared_package {
                (|| {
                    let target_asset = selected_skin_asset
                        .as_deref()
                        .ok_or("The shared decal has no catalog asset path")?;
                    let (donor, donor_asset) = carrier_sources
                        .iter()
                        .find_map(|(name, asset)| {
                            let backup = backups_clone.join(format!("{name}.bak"));
                            let source = if backup.is_file() {
                                backup
                            } else {
                                cooked_clone.join(name)
                            };
                            package_supports_decal_fields(
                                entry.body_id,
                                &source,
                                &cooked_clone,
                                &base_dir_clone,
                                &fields_clone,
                            )
                            .ok()
                            .filter(|supported| *supported)
                            .map(|_| (source, asset))
                        })
                        .ok_or("No compatible full-colour decal carrier was found for this car")?;
                    let (carrier, carrier_asset) = super::decal_variant::make_carrier(
                        &donor,
                        donor_asset,
                        target_asset,
                        &cooked_clone,
                        &base_dir_clone,
                    )?;
                    let (_, fields) = patch_decal_on_skin(
                        entry.body_id,
                        &[(carrier.clone(), true)],
                        &cooked_clone,
                        &backups_clone,
                        &base_dir_clone,
                        &fields_clone,
                        &field_labels_clone,
                        true,
                        true,
                        &|fraction, label| {
                            let _ = progress_tx.send(DecalOp::Progress {
                                fraction,
                                label: label.into(),
                            });
                        },
                    )?;
                    if crate::speed_patch::is_active(speed) {
                        crate::speed_patch::apply(&cooked_clone.join(&carrier), None, speed)?;
                    }
                    super::decal_variant::link_product(
                        &cooked_clone.join(&carrier),
                        &carrier_asset,
                        &crate::patcher::game_path::resolve(&cooked_clone, &selected_skin_upk),
                        &backups_clone.join(format!("{selected_skin_upk}.bak")),
                        target_asset,
                        &base_dir_clone,
                    )?;
                    live_revision = Some((carrier, carrier_asset));
                    Ok((selected_skin_upk.clone(), fields))
                })()
            } else {
                snapshot
                    .as_ref()
                    .map_err(Clone::clone)
                    .map(|_| ())
                    .and_then(|()| {
                        // Loaded textures can still stream the old chunks.
                        if hebnix_sdk::process::is_rocket_league_running() {
                            // Repair the UPK without restoring or truncating
                            // TFCs that the game may still be streaming.
                            let backup = backups_clone.join(format!("{selected_skin_upk}.bak"));
                            if backup.is_file() {
                                super::upk_history::install_linked(&cooked_clone,
                                    &crate::patcher::game_path::resolve(&cooked_clone, &selected_skin_upk),
                                    &fs::read(backup).map_err(|e| e.to_string())?, "Live decal clean baseline")?;
                            }
                            return Ok(());
                        }
                        restore_package_texture_regions(
                            &selected_skin_upk,
                            &cooked_clone,
                            &backups_clone,
                            &base_dir_clone,
                        )
                    })
                    .and_then(|()| {
                        prepare_specific_decal_carrier(
                            entry.body_id,
                            &selected_skin_upk,
                            &donor_upks_clone,
                            &cooked_clone,
                            &backups_clone,
                            &base_dir_clone,
                            &fields_clone,
                            &|fraction, label| {
                                let _ = progress_tx.send(DecalOp::Progress {
                                    fraction,
                                    label: label.into(),
                                });
                            },
                        )
                    })
                    .and_then(|_| {
                        patch_decal_on_skin(
                            entry.body_id,
                            &target_candidates_clone,
                            &cooked_clone,
                            &backups_clone,
                            &base_dir_clone,
                            &fields_clone,
                            &field_labels_clone,
                            true,
                            true,
                            &|fraction, label| {
                                let _ = progress_tx.send(DecalOp::Progress {
                                    fraction,
                                    label: label.into(),
                                });
                            },
                        )
                    })
            };
            if result.is_err() {
                if let Ok(bytes) = snapshot {
                    let live = crate::patcher::game_path::resolve(&cooked_clone, &selected_skin_upk);
                    // A carrier may already be recorded; roll back through the
                    // history so the next apply does not see an outside edit.
                    if let Err(error) = super::upk_history::install_linked(&cooked_clone, &live, &bytes, "Custom decal rollback")
                        .or_else(|_| fs::write(&live, &bytes).map_err(|error| error.to_string()))
                    {
                        let _ = local_tx.send(DecalOp::Error(format!(
                            "Could not roll back {selected_skin_upk}: {error}"
                        )));
                    }
                }
            }

            match result {
                Ok((target_upk, _patched_fields)) => {
                    if !shared_package && crate::speed_patch::is_active(speed) {
                        match crate::speed_patch::apply(
                            &crate::patcher::game_path::resolve(&cooked_clone, &target_upk),
                            Some(&backups_clone.join(format!("{target_upk}.bak"))),
                            speed,
                        ) {
                            Ok(0) => {}
                            Ok(count) => {
                                tracing::info!(
                                    "[Speed] {target_upk}: scaled {count} animation values"
                                )
                            }
                            Err(error) => tracing::warn!("[Speed] {target_upk}: {error}"),
                        }
                    }
                    let refresh = (|| {
                        if !super::live_cosmetics::managed() { return Ok(None); }
                        let path = crate::patcher::game_path::resolve(&cooked_clone, &target_upk);
                        let package = super::upk_package::UpkPackage::load(&path)?;
                        let original = selected_skin_asset.clone().or_else(|| {
                            let mut assets = package.exports.iter().filter(|e|
                                super::upk_package::strip(&package.class_of(e)) == "ProductAsset_Skin_TA");
                            let first = assets.next()?;
                            assets.next().is_none().then(|| package.asset_path(first.table_index as i32 + 1))
                        }).ok_or("Cannot uniquely identify the decal asset for live refresh")?;
                        let (source, source_asset) = match live_revision {
                            Some((file, asset)) => (cooked_clone.join(file), asset),
                            None => (path, original.clone()),
                        };
                        let revision = publish_live_decal_revision(&cooked_clone, &base_dir_clone, &source, &source_asset)?;
                        super::live_cosmetics::refresh_decal(&cooked_clone, &original, &revision, &skin_id_clone)?;
                        Ok(Some(revision))
                    })();
                    let _ = local_tx.send(DecalOp::Applied {
                        name: decal_name_clone,
                        active_key: format!("{}|{}", car_key_clone, skin_id_clone),
                        target_upk,
                        replaced_keys: replaced_keys_clone,
                    });
                    match refresh {
                        Err(error) => { let _ = local_tx.send(DecalOp::RefreshFailed(error)); }
                        Ok(Some(revision)) if hebnix_sdk::process::is_rocket_league_running() => { let _ = local_tx.send(DecalOp::RefreshQueued(revision)); }
                        _ => {}
                    }
                }
                Err(e) => {
                    let _ = local_tx.send(DecalOp::Error(e));
                }
            }
            ctx_clone.request_repaint();
        });

        Ok(())
    }

    fn restore_live_targets(&mut self, targets: Vec<(String, String, SkinInfo)>, cooked: &Path, backups: &Path, ctx: &egui::Context) -> Result<(), String> {
        if self.processing_target.is_some() { return Err("Wait for the current decal operation to finish".into()); }
        if targets.is_empty() { return Err("No active decals to restore".into()); }
        self.processing_target = Some("Restoring live decals".into());
        self.progress_label = "Restoring original decal materials…".into();
        let cooked = cooked.to_path_buf(); let backups = backups.to_path_buf(); let base = self.base_dir.clone();
        let tx = self.local_tx.clone(); let ctx = ctx.clone();
        std::thread::spawn(move || {
            let mut restored = Vec::new();
            let result = (|| {
                super::live_cosmetics::require_live_decals(&cooked)?;
                super::backup_guard::check_install(&cooked, &backups)?;
                for (key, name, skin) in targets {
                    let backup = backups.join(format!("{}.bak", skin.upk_path));
                    let clean = UpkPackage::load(&backup)?;
                    let original = skin.asset_path.clone().or_else(|| {
                        let mut assets = clean.exports.iter().filter(|e| super::upk_package::strip(&clean.class_of(e)) == "ProductAsset_Skin_TA");
                        let first = assets.next()?;
                        assets.next().is_none().then(|| clean.asset_path(first.table_index as i32 + 1))
                    }).ok_or("Cannot identify the original decal asset")?;
                    if !super::live_cosmetics::has_live_decal(&original) {
                        return Err(format!("{name} was patched by an older method. Close Rocket League once to restore its shared texture data"));
                    }
                    // The original UObject may already contain custom materials.
                    // Deliver clean backup data under an unused slot identity.
                    let revision = restore_live_decal_files(&cooked, &backup, &base, &skin, &original)?;
                    super::live_cosmetics::refresh_decal(&cooked, &original, &revision, &skin.id)?;
                    restored.push((key, name));
                }
                Ok::<_, String>(())
            })();
            // Publish UI changes only after this worker has finished, including
            // partial success if a later legacy target cannot be restored live.
            for (active_key, name) in restored { let _ = tx.send(DecalOp::Restored { active_key, name }); }
            if let Err(error) = result { let _ = tx.send(DecalOp::Error(error)); }
            ctx.request_repaint();
        });
        Ok(())
    }

    pub fn restore_decal_from_skin(
        &mut self,
        car_key: &str,
        skin_id: &str,
        cooked_pc: &Path,
        backups_dir: &Path,
        _tx: &Sender<AppMsg>,
        ctx: &egui::Context,
    ) -> Result<(), String> {
        if hebnix_sdk::process::is_rocket_league_running() {
            let key = format!("{car_key}|{skin_id}");
            let name = self.active_decals.get(&key).cloned().ok_or("No decal applied to this skin")?;
            return self.restore_live_targets(vec![(key, name, self.find_skin(car_key, skin_id)?)], cooked_pc, backups_dir, ctx);
        }
        if let Err(error) = crate::patcher::backup_guard::check_install(cooked_pc, backups_dir) {
            self.active_decals.clear();
            return Err(error);
        }
        let active_key = format!("{}|{}", car_key, skin_id);
        let decal_name = self
            .active_decals
            .get(&active_key)
            .cloned()
            .ok_or_else(|| "No decal applied to this skin".to_string())?;

        // Find the skin info to get the target UPK
        let skin_info = self.find_skin(car_key, skin_id)?;
        let variant_asset = if skin_info.shared_package {
            Some(
                skin_info
                    .asset_path
                    .clone()
                    .ok_or("The shared decal has no catalog asset path")?,
            )
        } else {
            None
        };
        let target_candidates = vec![skin_info.upk_path];

        self.processing_target = Some(format!("Restoring {}", decal_name));
        self.progress = Some(0.05);
        self.progress_label = t("restore-decal-from-skin-restoring-original-files").to_string();
        let target_candidates_clone = target_candidates.clone();
        let cooked_clone = cooked_pc.to_path_buf();
        let backups_clone = backups_dir.to_path_buf();
        let base_dir_clone = self.base_dir.clone();
        let active_key_clone = active_key.clone();
        let decal_name_clone = decal_name.clone();
        let local_tx = self.local_tx.clone();
        let ctx_clone = ctx.clone();
        std::thread::spawn(move || {
            let result = target_candidates_clone.iter().try_for_each(|target| {
                let backup = backups_clone.join(format!("{target}.bak"));
                if !backup.is_file() {
                    return Err(format!("No decal package backup was found for {target}"));
                }
                if let Some(asset) = variant_asset.as_deref() {
                    return super::decal_variant::restore_product(
                        &cooked_clone.join(target),
                        &backup,
                        asset,
                    );
                }
                restore_package_texture_regions(
                    target,
                    &cooked_clone,
                    &backups_clone,
                    &base_dir_clone,
                )
            });
            match result {
                Ok(()) => {
                    let _ = local_tx.send(DecalOp::Restored {
                        active_key: active_key_clone,
                        name: decal_name_clone,
                    });
                }
                Err(error) => {
                    let _ = local_tx.send(DecalOp::Error(error));
                }
            }
            ctx_clone.request_repaint();
        });
        Ok(())
    }

    pub(crate) fn uninstall_targets(&self) -> Result<Vec<(String, Option<String>)>, String> {
        self.active_decals.keys().map(|key| {
            let (car, skin) = key.split_once('|').ok_or("Invalid active decal record")?;
            let skin = self.find_skin(car, skin)?;
            let asset = if skin.shared_package {
                Some(skin.asset_path.ok_or("The shared decal has no catalog asset path")?)
            } else {
                None
            };
            Ok((skin.upk_path, asset))
        }).collect()
    }

    pub fn restore_all_decals(
        &mut self,
        cooked_pc: &Path,
        backups_dir: &Path,
        _tx: &Sender<AppMsg>,
        ctx: &egui::Context,
    ) -> Result<(), String> {
        if hebnix_sdk::process::is_rocket_league_running() {
            let targets = self.active_decals.iter().map(|(key, name)| {
                let (car, skin) = key.split_once('|').ok_or("Invalid active decal target")?;
                Ok((key.clone(), name.clone(), self.find_skin(car, skin)?))
            }).collect::<Result<Vec<_>, String>>()?;
            return self.restore_live_targets(targets, cooked_pc, backups_dir, ctx);
        }
        if let Err(error) = crate::patcher::backup_guard::check_install(cooked_pc, backups_dir) {
            self.active_decals.clear();
            return Err(error);
        }
        let mut target_candidates = HashSet::new();
        let mut variant_targets = Vec::new();
        for active_key in self.active_decals.keys() {
            let Some((car_key, skin_id)) = active_key.split_once('|') else {
                continue;
            };
            if let Ok(skin) = self.find_skin(car_key, skin_id) {
                if skin.shared_package {
                    variant_targets.push((
                        skin.upk_path,
                        skin.asset_path
                            .ok_or("The shared decal has no catalog asset path")?,
                    ));
                } else {
                    target_candidates.insert(skin.upk_path);
                }
            }
        }
        // Include shared packages touched by older Rust builds so Restore All
        // also migrates those accidental whole-car patches back to originals.
        for decal_name in self.active_decals.values() {
            let Some(decal) = self.decals.iter().find(|decal| decal.name == *decal_name) else {
                continue;
            };
            if let Some(body_upk) = self.lookup_body_upk(decal.body_id) {
                if backups_dir.join(format!("{body_upk}.bak")).is_file() {
                    target_candidates.insert(body_upk);
                }
                if backups_dir.join("Startup.upk.bak").is_file() {
                    target_candidates.insert("Startup.upk".to_string());
                }
            }
        }
        if target_candidates.is_empty() && variant_targets.is_empty() {
            return Err("No active decals to restore".to_string());
        }

        self.processing_target = Some("Global_Restore".to_string());
        self.progress = Some(0.05);
        self.progress_label = t("restore-decal-from-skin-restoring-original-files").to_string();
        let cooked_clone = cooked_pc.to_path_buf();
        let backups_clone = backups_dir.to_path_buf();
        let target_candidates: Vec<String> = target_candidates.into_iter().collect();
        let local_tx = self.local_tx.clone();
        let ctx_clone = ctx.clone();
        let base_dir_clone = self.base_dir.clone();
        std::thread::spawn(move || {
            let result = (|| {
                let mut count = 0;
                for target in &target_candidates {
                    restore_package_texture_regions(
                        target,
                        &cooked_clone,
                        &backups_clone,
                        &base_dir_clone,
                    )?;
                    count += 1;
                }
                for (name, asset) in variant_targets {
                    super::decal_variant::restore_product(
                        &cooked_clone.join(&name),
                        &backups_clone.join(format!("{name}.bak")),
                        &asset,
                    )?;
                    count += 1;
                }
                Ok::<_, String>(count)
            })();
            match result {
                Ok(count) => {
                    let _ = local_tx.send(DecalOp::RestoredAll { count });
                }
                Err(error) => {
                    let _ = local_tx.send(DecalOp::Error(error));
                }
            }
            ctx_clone.request_repaint();
        });
        Ok(())
    }

    pub fn import_zip(&mut self, zip_path: &Path, tx: &Sender<AppMsg>) -> Result<(), String> {
        if self.processing_target.is_some() {
            return Err("Wait for decal patching to finish before importing".into());
        }
        let _ = tx.send(AppMsg::Log("[Decals] Extracting ZIP...".into()));
        let file = fs::File::open(zip_path).map_err(|e| e.to_string())?;
        let mut archive = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
        let zip_stem = zip_path
            .file_stem()
            .ok_or("ZIP filename is invalid")?
            .to_string_lossy();
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_nanos();
        let root = fs::canonicalize(&self.decals_dir).map_err(|e| e.to_string())?;
        let temp = root.join(format!("temp_import_{unique}"));
        let previous = root.join(format!("temp_previous_{unique}"));
        fs::create_dir(&temp).map_err(|e| e.to_string())?;
        let result = (|| {
            archive.extract(&temp).map_err(|e| e.to_string())?;
            let entries = fs::read_dir(&temp)
                .map_err(|e| e.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?;
            let source = if entries.len() == 1
                && entries[0].file_type().map_err(|e| e.to_string())?.is_dir()
            {
                entries[0].path()
            } else {
                temp.clone()
            };
            let resolved_source = fs::canonicalize(&source).map_err(|e| e.to_string())?;
            if resolved_source == root || !resolved_source.starts_with(&root) {
                return Err("Extracted folder is outside the decals folder".into());
            }
            let destination = if source != temp {
                root.join(source.file_name().ok_or("ZIP folder is invalid")?)
            } else {
                root.join(zip_stem.as_ref())
            };
            if destination.exists() {
                let resolved = fs::canonicalize(&destination).map_err(|e| e.to_string())?;
                if resolved == root || !resolved.starts_with(&root) {
                    return Err("Import destination is outside the decals folder".into());
                }
                if let Some(decal) = self.decals.iter().find(|decal| {
                    self.active_decals.values().any(|name| name == &decal.name)
                        && fs::canonicalize(&decal.json_path)
                            .is_ok_and(|path| path.starts_with(&resolved))
                }) {
                    return Err(format!(
                        "Restore '{}' before replacing its imported files",
                        decal.name
                    ));
                }
                fs::rename(&destination, &previous)
                    .map_err(|e| format!("Cannot replace existing decal folder: {e}"))?;
            }
            if let Err(error) = fs::rename(&source, &destination) {
                if previous.exists() {
                    fs::rename(&previous, &destination).map_err(|e| {
                        format!("Import failed: {error}; could not recover previous folder: {e}")
                    })?;
                }
                return Err(format!("Could not install imported decal: {error}"));
            }
            Ok(())
        })();
        // Only remove staging paths after checking their resolved locations.
        for staging in [&temp, &previous] {
            if staging == &previous && result.is_err() {
                continue;
            }
            if let Ok(resolved) = fs::canonicalize(staging) {
                if resolved != root && resolved.starts_with(&root) {
                    if let Err(error) = fs::remove_dir_all(&resolved) {
                        tracing::warn!(
                            "[Decals] Could not remove staging folder {}: {error}",
                            resolved.display()
                        );
                    }
                }
            }
        }
        result?;
        self.refresh_decals();
        let _ = tx.send(AppMsg::Log("[Decals] Imported successfully!".into()));
        Ok(())
    }

    pub fn delete_decal(
        &mut self,
        decal_name: &str,
        tx: &Sender<AppMsg>,
        config: &mut Config,
    ) -> Result<(), String> {
        let decal = self
            .decals
            .iter()
            .find(|d| d.name == decal_name)
            .ok_or_else(|| format!("Decal '{}' not found", decal_name))?;

        for path in decal.fields.values() {
            let _ = fs::remove_file(path);
        }
        let _ = fs::remove_file(&decal.json_path);
        if let Some(parent) = decal.json_path.parent() {
            let _ = fs::remove_dir(parent);
        }

        self.active_decals.retain(|_, v| v != decal_name);
        config.patcher.active_decals = self.active_decals.clone();
        let _ = config.save(&self.base_dir);

        self.refresh_decals();
        let _ = tx.send(AppMsg::Log(format!("[Decals] Deleted '{}'", decal_name)));
        Ok(())
    }

    pub fn handle_op_result(&mut self, tx: &Sender<AppMsg>, config: &mut Config) {
        let mut active_changed = false;
        while let Ok(op) = self.local_rx.try_recv() {
            match op {
                DecalOp::RefreshQueued(revision) => {
                    self.pending_refreshes.push((revision, std::time::Instant::now()));
                    let _ = tx.send(AppMsg::Log("[Decals] Live refresh queued for the matching local car and garage preview".into()));
                }
                DecalOp::RefreshFailed(error) => {
                    let _ = tx.send(AppMsg::Log(format!("[Decals] Disk patch applied, but live refresh failed: {error}")));
                }
                DecalOp::Applied {
                    name,
                    active_key,
                    target_upk,
                    replaced_keys,
                } => {
                    self.processing_target = None;
                    self.progress = None;
                    self.progress_label.clear();
                    for replaced in replaced_keys {
                        self.active_decals.remove(&replaced);
                    }
                    self.active_decals.insert(active_key, name.clone());
                    self.target_by_decal.remove(&name);
                    active_changed = true;
                    let _ = tx.send(AppMsg::Log(format!(
                        "[Decals] Successfully applied '{}' to {}!",
                        name, target_upk
                    )));
                }
                DecalOp::Restored { active_key, name } => {
                    self.processing_target = None;
                    self.progress = None;
                    self.progress_label.clear();
                    self.active_decals.remove(&active_key);
                    if let Some((car, skin)) = active_key.split_once('|') {
                        if let Ok(skin) = self.find_skin(car, skin) {
                            let cooked = Path::new(&config.settings.rl_path).join("TAGame/CookedPCConsole");
                            // Catalogs normally include the asset path. Older
                            // single-product catalogs can derive it from disk.
                            let asset = skin.asset_path.or_else(|| {
                                let p = super::upk_package::UpkPackage::load(&crate::patcher::game_path::resolve(&cooked, &skin.upk_path)).ok()?;
                                let e = p.exports.iter().find(|e| super::upk_package::strip(&p.class_of(e)) == "ProductAsset_Skin_TA")?;
                                Some(p.asset_path(e.table_index as i32 + 1))
                            });
                            if let Some(asset) = asset {
                                if let Err(error) = super::live_cosmetics::forget_decal(&cooked, Some(&asset)) {
                                    let _ = tx.send(AppMsg::Log(format!("[Decals] Could not clear live refresh: {error}")));
                                }
                            }
                        }
                    }
                    active_changed = true;
                    let _ = tx.send(AppMsg::Log(format!(
                        "[Decals] Restored '{}' successfully!",
                        name
                    )));
                }
                DecalOp::RestoredAll { count } => {
                    self.processing_target = None;
                    self.progress = None;
                    self.progress_label.clear();
                    self.active_decals.clear();
                    let cooked = Path::new(&config.settings.rl_path).join("TAGame/CookedPCConsole");
                    if let Err(error) = super::live_cosmetics::forget_decal(&cooked, None) {
                        let _ = tx.send(AppMsg::Log(format!("[Decals] Could not clear live refresh: {error}")));
                    }
                    active_changed = true;
                    let _ = tx.send(AppMsg::Log(format!("[Decals] Restored {} file(s)", count)));
                }
                DecalOp::Progress { fraction, label } => {
                    self.progress = Some(fraction.clamp(0.0, 1.0));
                    self.progress_label = label;
                }
                DecalOp::Error(e) => {
                    self.processing_target = None;
                    self.progress = None;
                    self.progress_label.clear();
                    let _ = tx.send(AppMsg::Log(format!("[Decals] Error: {}", e)));
                }
            }
        }
        self.poll_refresh_confirmation(tx);
        if active_changed {
            config.patcher.active_decals = self.active_decals.clone();
            let _ = config.save(&self.base_dir);
        }
    }

    fn poll_refresh_confirmation(&mut self, tx: &Sender<AppMsg>) {
        if self.pending_refreshes.is_empty() || self.refresh_checked_at.is_some_and(|at| at.elapsed().as_millis() < 1000) { return; }
        self.refresh_checked_at = Some(std::time::Instant::now());
        let log = (|| {
            let path = dirs::document_dir()?.join("My Games/Rocket League/TAGame/Logs/Launch.log");
            let mut file = fs::File::open(path).ok()?;
            let size = file.metadata().ok()?.len();
            file.seek(SeekFrom::Start(size.saturating_sub(65_536))).ok()?;
            let mut bytes = Vec::new(); file.read_to_end(&mut bytes).ok()?;
            Some(String::from_utf8_lossy(&bytes).into_owned())
        })().unwrap_or_default();
        let observed = log.lines().rev().find_map(|line| line.split_once("HEBNIX_DECAL_SEEN: ").map(|(_, path)| path.trim()))
            .unwrap_or("no preview mesh reported");
        self.pending_refreshes.retain(|(revision, queued)| {
            if decal_refresh_acknowledged(&log, revision) {
                let _ = tx.send(AppMsg::Log(format!("[Decals] Live refresh confirmed by Rocket League: {revision}")));
                false
            } else if queued.elapsed().as_secs() >= 12 {
                let _ = tx.send(AppMsg::Log(format!("[Decals] Live refresh unconfirmed: Rocket League has not reported applying {revision}. Last observed asset: {observed}. The disk patch is still applied.")));
                false
            } else { true }
        });
    }

    /// One row per patched target, independent of the library's filter and page.
    pub(crate) fn web_snapshot(&mut self, config: &mut Config, tx: &Sender<AppMsg>, owned: &HashSet<i64>, visible: &[String], ctx: &egui::Context) -> Value {
        use serde_json::json;
        self.handle_op_result(tx, config);
        let catalog = if self.source == PatchSource::Catalog {
            let (model, archive) = self.catalog.web_snapshot(ctx, tx, visible);
            if let Some(archive) = archive { self.web_import(&archive, tx, config); }
            model
        } else { Value::Null };
        let key_ok = self.validate_key_file();
        // Preview bytes are immutable Arcs; encode once per import rather than
        // rebuilding multi-megabyte data URLs on every UI frame.
        let active_names: HashSet<_> = self.active_decals.values().map(String::as_str).collect();
        self.web_preview_urls.retain(|name, _| visible.contains(name) || active_names.contains(name.as_str()));
        for decal in &self.decals {
            if !visible.contains(&decal.name) && !self.active_decals.values().any(|name| name == &decal.name) { continue; }
            if let Some(bytes) = &decal.preview_image {
                if self.web_preview_urls.get(&decal.name).is_some_and(|(cached, _)| Arc::ptr_eq(cached, bytes)) { continue; }
                if let Some(url) = crate::ui::browser::image_url(bytes) { self.web_preview_urls.insert(decal.name.clone(), (bytes.clone(), url)); }
            } else { self.web_preview_urls.remove(&decal.name); }
        }
        let patched_packages: HashSet<_> = self.active_decals.keys().filter_map(|key| {
            let (car, skin) = key.split_once('|')?; self.find_skin(car, skin).ok().map(|skin| skin.upk_path.to_ascii_lowercase())
        }).collect();
        use std::hash::{Hash, Hasher};
        let mut signature = std::collections::hash_map::DefaultHasher::new();
        config.patcher.decal_only_owned.hash(&mut signature);
        if config.patcher.decal_only_owned {
            let mut ids: Vec<_> = owned.iter().collect(); ids.sort_unstable(); ids.hash(&mut signature);
        }
        let mut active_keys: Vec<_> = self.active_decals.keys().collect(); active_keys.sort_unstable(); active_keys.hash(&mut signature);
        let signature = signature.finish();
        if self.web_targets_signature != signature { self.web_targets.clear(); self.web_targets_signature = signature; }
        let bodies_needed: HashSet<_> = self.decals.iter().filter(|d| visible.contains(&d.name))
            .filter_map(|d| self.car_key_for_body_id(d.body_id).or_else(|| self.body_by_decal.get(&d.name).cloned())).collect();
        for body in bodies_needed {
            if self.web_targets.contains_key(&body) { continue; }
            let targets = self.visible_decal_targets_for_body(&body, owned, config.patcher.decal_only_owned).into_iter().map(|(car, skin)| {
                let patched = patched_packages.contains(&skin.upk_path.to_ascii_lowercase());
                (format!("{car}|{}", skin.id), skin.name, patched)
            }).collect();
            self.web_targets.insert(body, targets);
        }
        let active = self.active_decals.iter().map(|(key, name)| {
            let image = self.web_preview_urls.get(name).map(|(_, url)| url);
            json!({"id": key, "name": name, "target": self.target_display_name(key), "image": image})
        }).collect::<Vec<_>>();
        let mut active = active;
        active.sort_by_cached_key(|row| row["target"].as_str().unwrap_or_default().to_lowercase());
        let rows = self.decals.iter().map(|decal| {
            let visible = visible.contains(&decal.name);
            let body = self.car_key_for_body_id(decal.body_id).or_else(|| self.body_by_decal.get(&decal.name).cloned());
            let targets = if visible {
                body.as_ref().and_then(|body| self.web_targets.get(body)).cloned().unwrap_or_default()
            } else { Vec::new() };
            let patched = self.active_decals.values().any(|name| name == &decal.name);
            json!({
                "id": decal.name, "name": decal.name, "body": body, "subtitle": self.lookup_body_name(decal.body_id),
                "images": if visible { self.web_preview_urls.get(&decal.name).map(|(_, url)| url).into_iter().collect::<Vec<_>>() } else { Vec::new() },
                "targets": targets, "target": self.target_by_decal.get(&decal.name), "active": patched, "delete": !patched,
                "chassis": decal.fields.keys().any(|key| key.to_ascii_lowercase().starts_with("chassis.")),
                "speed": self.speed_by_decal.get(&decal.name).copied().unwrap_or(1.0),
            })
        }).collect::<Vec<_>>();
        let bodies = self.car_skins.iter().filter(|car| !car.car_key.eq_ignore_ascii_case("UNIVERSAL"))
            .map(|car| (&car.car_key, &car.car_name)).collect::<Vec<_>>();
        json!({
            "page": "studio-asset", "kind": "decal", "catalog": catalog, "rows": rows, "bodies": bodies,
            "custom": self.source == PatchSource::Custom, "busy": self.processing_target.is_some(), "progress": self.progress,
            "status": self.progress_label, "active": !self.active_decals.is_empty(), "activeDecals": active,
            "ownedOnly": config.patcher.decal_only_owned, "speed": config.speed_patch.items_page,
            "confirm": self.confirm_delete.as_ref().map(|decal| &decal.name), "confirmRestore": self.restore_all_confirmed,
            "catalogError": self.catalog_error, "error": key_ok.err(),
            "labels": {
                "refresh": t("btn-refresh"), "restore": t("ball-restore-original"), "import": t("ball-import-zip"),
                "applied": t("ball-show-applied"), "search": t("ball-name-or-author"), "downloaded": t("render-view-downloaded"),
                "apply": t("ball-apply"), "delete": t("presets-delete"), "confirm": t("render-confirm-deletion"),
                "yes": t("plugin-delete-prompt-yes"), "no": t("plugin-delete-prompt-no"),
                "target": t("tab-decal-to-patch"), "restoreTitle": t("tab-confirm-restore-all-decals"),
                "active": t("tab-active-decal-patches"), "empty": t("tab-no-active-decal-patches"),
                "retry": t("tab-retry-loading-catalog"),
            },
        })
    }

    fn web_import(&mut self, path: &Path, tx: &Sender<AppMsg>, config: &mut Config) {
        match self.import_zip(path, tx) {
            Ok(()) => {
                self.source = PatchSource::Custom;
                config.patcher.decal_source = self.source;
                let _ = config.save(&self.base_dir);
            }
            Err(error) => { let _ = tx.send(AppMsg::Log(format!("[Decals] Import failed: {error}"))); }
        }
    }

    pub(crate) fn web_action(&mut self, key: &str, id: Option<String>, value: Value, cooked: &Path, owned: &HashSet<i64>, tx: &Sender<AppMsg>, config: &mut Config, ctx: &egui::Context) {
        if self.processing_target.is_some() { return; }
        let backups = cooked.join("Backups");
        let id = id.as_deref().unwrap_or_default();
        let result = match key {
            "source" => {
                self.source = if id == "custom" { PatchSource::Custom } else { PatchSource::Catalog };
                config.patcher.decal_source = self.source;
                let _ = config.save(&self.base_dir);
                Ok(())
            }
            "refresh" if self.source == PatchSource::Catalog => { self.catalog.refresh(ctx); Ok(()) }
            "refresh" => { self.refresh_decals(); Ok(()) }
            "reload" => { let _ = tx.send(AppMsg::ReloadCatalogs); Ok(()) }
            "owned" => {
                config.patcher.decal_only_owned = value.as_bool().unwrap_or(false);
                let _ = config.save(&self.base_dir);
                Ok(())
            }
            "download" if self.source == PatchSource::Catalog => {
                if let Some(path) = self.catalog.web_download(id.into(), ctx) { self.web_import(&path, tx, config); }
                Ok(())
            }
            "import" => {
                let dialog = rfd::FileDialog::new().add_filter(t("ball-zip-archives"), &["zip"]);
                if let Some(path) = crate::file_pick::file("patcher/decal_patcher:3740", dialog) { self.web_import(&path, tx, config); }
                Ok(())
            }
            "restore" if id.is_empty() && !self.active_decals.is_empty() && self.validate_key_file().is_ok() => {
                self.restore_all_confirmed = true;
                Ok(())
            }
            "restore" if self.active_decals.contains_key(id) => {
                let Some((car, skin)) = id.split_once('|') else { return };
                self.restore_decal_from_skin(car, skin, cooked, &backups, tx, ctx)
            }
            "restore-all" if std::mem::take(&mut self.restore_all_confirmed) => self.restore_all_decals(cooked, &backups, tx, ctx),
            "cancel" => { self.confirm_delete = None; self.restore_all_confirmed = false; Ok(()) }
            "confirm" => {
                if let Some(decal) = self.confirm_delete.take() && !self.active_decals.values().any(|name| name == &decal.name) {
                    self.delete_decal(&decal.name, tx, config)
                } else { Ok(()) }
            }
            "body" | "target" | "speed" | "apply" | "delete" if self.source == PatchSource::Custom => {
                let Some(decal) = self.decals.iter().find(|decal| decal.name == id) else { return };
                let body = self.car_key_for_body_id(decal.body_id);
                match key {
                    "body" if body.is_none() => {
                        let Some(value) = value.as_str().filter(|value| self.car_skins.iter().any(|car| car.car_key == *value && !car.car_key.eq_ignore_ascii_case("UNIVERSAL"))) else { return };
                        self.body_by_decal.insert(id.into(), value.into());
                        self.target_by_decal.remove(id);
                        Ok(())
                    }
                    "speed" => {
                        if let Some(speed) = value.as_f64().filter(|speed| speed.is_finite() && (0.1..=20.0).contains(speed)) {
                            self.speed_by_decal.insert(id.into(), speed as f32);
                        }
                        Ok(())
                    }
                    "delete" if !self.active_decals.values().any(|name| name == id) => {
                        self.confirm_delete = Some(decal.clone());
                        Ok(())
                    }
                    "target" | "apply" => {
                        let target = if key == "target" { value.as_str() } else { self.target_by_decal.get(id).map(String::as_str) };
                        let Some((car, skin)) = target.and_then(|target| target.split_once('|')) else { return };
                        let Some(body) = body.or_else(|| self.body_by_decal.get(id).cloned()) else { return };
                        if !self.visible_decal_targets_for_body(&body, owned, config.patcher.decal_only_owned).iter()
                            .any(|(owner, row)| owner == car && row.id == skin) { return; }
                        if key == "target" {
                            self.target_by_decal.insert(id.into(), format!("{car}|{skin}"));
                            Ok(())
                        } else {
                            let (car, skin) = (car.to_owned(), skin.to_owned());
                            let speed = if config.speed_patch.items_page { self.speed_by_decal.get(id).copied().unwrap_or(1.0) } else { 1.0 };
                            self.apply_decal_to_skin(id, &car, &skin, speed, cooked, &backups, tx, ctx)
                        }
                    }
                    _ => return,
                }
            }
            _ => return,
        };
        if let Err(error) = result { let _ = tx.send(AppMsg::Log(format!("[Decals] {error}"))); }
    }

    fn render_active_decals(&self, ui: &mut egui::Ui, busy: bool) -> Option<(String, String)> {
        let mut restore = None;
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.add(
                    egui::Label::new(egui::RichText::new(t("tab-active-decal-patches")).strong())
                        .truncate(),
                );
                ui.weak(self.active_decals.len().to_string());
            });
            ui.separator();
            egui::ScrollArea::vertical()
                .id_salt("patcher_active_decals_scroll")
                .min_scrolled_height(0.0)
                .auto_shrink([false, false])
                .show(ui, |ui| crate::panel::followed(ui, |ui| {
                    if self.active_decals.is_empty() {
                        ui.weak(t("tab-no-active-decal-patches"));
                        return;
                    }
                    let mut active: Vec<_> = self
                        .active_decals
                        .iter()
                        .map(|(target, replacement)| {
                            (target, replacement, self.target_display_name(target))
                        })
                        .collect();
                    active.sort_by_cached_key(|(target, _, display)| {
                        (display.to_lowercase(), (*target).clone())
                    });
                    let restore_label = t("app-restore");
                    for (target, replacement, display) in active {
                        ui.push_id(target, |ui| {
                            ui.horizontal(|ui| {
                                let size = egui::vec2(36.0, 40.0);
                                if let Some(bytes) = self
                                    .decals
                                    .iter()
                                    .find(|decal| &decal.name == replacement)
                                    .and_then(|decal| decal.preview_image.as_ref())
                                {
                                    ui.add(
                                        egui::Image::from_bytes(
                                            format!("bytes://decal/{replacement}"),
                                            bytes.clone(),
                                        )
                                        .fit_to_exact_size(size),
                                    );
                                } else {
                                    ui.allocate_space(size);
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui
                                            .add_enabled(!busy, egui::Button::new(&restore_label))
                                            .clicked()
                                        {
                                            restore = target.split_once('|').map(|(car, skin)| {
                                                (car.to_string(), skin.to_string())
                                            });
                                        }
                                        ui.allocate_ui_with_layout(
                                            egui::vec2(ui.available_width(), 40.0),
                                            egui::Layout::top_down(egui::Align::Min),
                                            |ui| {
                                                ui.add(
                                                    egui::Label::new(
                                                        egui::RichText::new(replacement).strong(),
                                                    )
                                                    .truncate(),
                                                )
                                                .on_hover_text(replacement);
                                                ui.add(
                                                    egui::Label::new(
                                                        egui::RichText::new(&display).weak(),
                                                    )
                                                    .truncate(),
                                                )
                                                .on_hover_text(display);
                                            },
                                        );
                                    },
                                );
                            });
                            ui.separator();
                        });
                    }
                }));
        });
        restore
    }

    pub fn render_tab(
        &mut self,
        ui: &mut egui::Ui,
        cooked_pc: &Path,
        backups_dir: &Path,
        tx: &Sender<AppMsg>,
        ctx: &egui::Context,
        config: &mut Config,
        owned_inventory: &mut crate::owned_inventory::OwnedInventory,
    ) {
        self.handle_op_result(tx, config);
        // the browser below repeats it, and the modern header has its own title
        if !owned_inventory.in_header {
            ui.heading(t("nav-decals"));
        }
        owned_inventory.show_with_actions(ui, |ui| {
            let label = "Show only owned items";
            let width = ui.spacing().icon_width
                + ui.spacing().icon_spacing
                + ui.painter()
                    .layout_no_wrap(
                        label.into(),
                        egui::TextStyle::Body.resolve(ui.style()),
                        ui.visuals().text_color(),
                    )
                    .size()
                    .x;
            let remaining = ui.available_size_before_wrap().x;
            let width = if remaining >= width {
                remaining
            } else {
                ui.max_rect().width()
            };
            ui.allocate_ui_with_layout(
                egui::vec2(width, ui.spacing().interact_size.y),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    if ui
                        .checkbox(&mut config.patcher.decal_only_owned, label)
                        .changed()
                    {
                        let _ = config.save(&self.base_dir);
                    }
                },
            );
        });
        let owned_ids = &owned_inventory.ids;
        let tab_rect = ui.available_rect_before_wrap();
        let busy = self.processing_target.is_some();
        let key_ok = self.validate_key_file().is_ok();

        crate::ui::browser::header(ui, t("nav-decals"), |ui| {
            if ui.button(t("btn-refresh")).clicked() {
                if self.source == PatchSource::Catalog {
                    self.catalog.refresh(ctx);
                } else {
                    self.refresh_decals();
                    let _ = tx.send(AppMsg::Log("[Decals] Decal list refreshed.".into()));
                }
            }
            if ui
                .add_enabled(
                    !self.active_decals.is_empty() && !busy && key_ok,
                    egui::Button::new(t("ball-restore-original"))
                        .fill(egui::Color32::from_rgb(180, 50, 50)),
                )
                .on_hover_text(t("tab-restore-every-patched-decal"))
                .clicked()
            {
                self.restore_all_confirmed = true;
            }
            if ui
                .add_enabled(!busy, egui::Button::new(t("ball-import-zip")))
                .clicked() || crate::file_pick::ready("patcher/decal_patcher:3971")
            {
                let dialog = rfd::FileDialog::new().add_filter(t("ball-zip-archives"), &["zip"]);
                if let Some(file) = crate::file_pick::file("patcher/decal_patcher:3971", dialog) {
                    match self.import_zip(&file, tx) {
                        Ok(()) => {
                            self.source = PatchSource::Custom;
                            config.patcher.decal_source = self.source;
                            let _ = config.save(&self.base_dir);
                        }
                        Err(error) => {
                            let _ =
                                tx.send(AppMsg::Log(format!("[Decals] Import failed: {error}")));
                        }
                    }
                }
            }
            if ui
                .checkbox(&mut self.show_applied, t("ball-show-applied"))
                .changed()
            {
                self.page = 0;
            }
        });
        ui.add_space(8.0);
        if crate::ui::browser::search(ui, &mut self.search_input, t("ball-name-or-author")) {
            self.search_filter = self.search_input.clone();
            self.page = 0;
        }
        let only_owned = config.patcher.decal_only_owned;

        ui.add_space(8.0);
        ui.separator();
        ui.add_space(8.0);

        if patch_source_selector(ui, &mut self.source) {
            config.patcher.decal_source = self.source;
            let _ = config.save(&self.base_dir);
        }
        ui.add_space(8.0);

        if self.restore_all_confirmed {
            let mut close = false;
            egui::Window::new(t("tab-confirm-restore-all-decals"))
                .id(egui::Id::new("tab-confirm-restore-all-decals"))
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(format!(
                        "Restore all {} patched decal target(s)?",
                        self.active_decals.len()
                    ));
                    ui.horizontal(|ui| {
                        if ui.button(t("app-restore-all")).clicked() {
                            if let Err(error) =
                                self.restore_all_decals(cooked_pc, backups_dir, tx, ctx)
                            {
                                let _ = tx
                                    .send(AppMsg::Log(format!("[Decals] Restore failed: {error}")));
                            }
                            close = true;
                        }
                        if ui.button(t("spawner-enable-prompt-cancel")).clicked() {
                            close = true;
                        }
                    });
                });
            if close {
                self.restore_all_confirmed = false;
            }
        }

        let content_rect = ui.available_rect_before_wrap();
        let (grid_rect, patched_rect) = decal_pane_rects(content_rect);
        let restore = ui
            .scope_builder(
                egui::UiBuilder::new()
                    .id_salt("decal_patched_pane")
                    .max_rect(patched_rect),
                |ui| {
                    ui.shrink_clip_rect(patched_rect);
                    self.render_active_decals(ui, busy)
                },
            )
            .inner;
        let mut apply = None;
        let mut delete = None;
        ui.scope_builder(
            egui::UiBuilder::new()
                .id_salt("decal_grid_pane")
                .max_rect(grid_rect),
            |ui| {
                ui.shrink_clip_rect(grid_rect);
                let column_count = crate::ui::browser::columns(ui, 224.0);
                if self.source == PatchSource::Catalog {
                    if let Some(path) =
                        self.catalog
                            .render(ui, &self.search_filter, ctx, tx)
                    {
                        match self.import_zip(&path, tx) {
                            Ok(()) => {
                                self.source = PatchSource::Custom;
                                config.patcher.decal_source = self.source;
                                let _ = config.save(&self.base_dir);
                            }
                            Err(error) => {
                                let _ = tx.send(AppMsg::Log(format!(
                                    "[Decals] Catalog import failed: {error}"
                                )));
                            }
                        }
                    }
                    return;
                }
                if let Some(error) = self.catalog_error.as_ref() {
                    ui.colored_label(egui::Color32::from_rgb(231, 76, 60), error);
                    if ui.button(t("tab-retry-loading-catalog")).clicked() {
                        let _ = tx.send(AppMsg::ReloadCatalogs);
                    }
                    return;
                }
                let query = self.search_filter.trim().to_ascii_lowercase();
                let filtered: Vec<DecalItem> = self
                    .decals
                    .iter()
                    .filter(|decal| {
                        decal.name.to_ascii_lowercase().contains(&query)
                            && (!self.show_applied
                                || self.active_decals.values().any(|name| name == &decal.name))
                    })
                    .cloned()
                    .collect();

                let page_size = column_count * crate::ui::browser::ROWS;
                crate::ui::browser::pagination(ui, &mut self.page, filtered.len(), page_size);

                let visible: Vec<_> = filtered
                    .into_iter()
                    .skip(self.page * page_size)
                    .take(page_size)
                    .collect();
                egui::ScrollArea::vertical()
                    .id_salt("patcher_decals_scroll")
                    .min_scrolled_height(0.0)
                    .auto_shrink([false, false])
                    .show(ui, |ui| crate::panel::followed(ui, |ui| {
                        if visible.is_empty() {
                            ui.add_space(20.0);
                            ui.vertical_centered(|ui| {
                                ui.weak(if self.decals.is_empty() {
                                    t("tab-no-decals-found-in-the-decals")
                                } else {
                                    t("tab-no-decals-match-your-search")
                                });
                            });
                            return;
                        }
                        for row in visible.chunks(column_count) {
                            ui.columns(column_count, |columns| {
                                for (column, decal) in row.iter().enumerate() {
                                    let body_car_key = self
                                        .car_key_for_body_id(decal.body_id)
                                        .or_else(|| self.body_by_decal.get(&decal.name).cloned());
                                    egui::Frame::group(columns[column].style()).show(
                                        &mut columns[column],
                                        |ui| {
                                            ui.set_min_height(245.0);
                                            ui.vertical_centered(|ui| {
                                                let size = egui::vec2(ui.available_width(), 120.0);
                                                if let Some(bytes) = decal.preview_image.as_ref() {
                                                    let image = egui::Image::from_bytes(
                                                        format!("bytes://decal/{}", decal.name),
                                                        bytes.clone(),
                                                    );
                                                    ui.add(crate::ui::browser::cover_image(ui, image, size));
                                                } else {
                                                    ui.add_sized(
                                                        size,
                                                        egui::Label::new(t("ball-no-image")),
                                                    );
                                                }
                                                ui.add(
                                                    egui::Label::new(
                                                        egui::RichText::new(&decal.name).strong(),
                                                    )
                                                    .truncate(),
                                                )
                                                .on_hover_text(&decal.name);
                                                ui.add(
                                                    egui::Label::new(
                                                        egui::RichText::new(
                                                            self.lookup_body_name(decal.body_id),
                                                        )
                                                        .weak(),
                                                    )
                                                    .truncate(),
                                                );
                                                if decal.fields.keys().any(|key| key.to_ascii_lowercase().starts_with("chassis.")) {
                                                    ui.weak("Chassis textures skipped").on_hover_text("Only body artwork and finish textures are applied for now.");
                                                }
                                                ui.add_space(5.0);
                                                let selected_target =
                                                    self.target_by_decal.get(&decal.name).cloned();
                                                let target_options = body_car_key
                                                    .as_deref()
                                                    .map(|car_key| {
                                                        self.visible_decal_targets_for_body(car_key, owned_ids, only_owned)
                                                    })
                                                    .unwrap_or_default();
                                                let selected_text = selected_target
                                                    .as_deref()
                                                    .and_then(|key| {
                                                        target_options.iter().find(
                                                            |(car_key, skin)| {
                                                                key == format!(
                                                                    "{}|{}",
                                                                    car_key, skin.id
                                                                )
                                                            },
                                                        )
                                                    })
                                                    .map(|(_, skin)| skin.name.clone())
                                                    .unwrap_or_else(|| {
                                                        t("tab-decal-to-patch").to_string()
                                                    });
                                                let mut next_target = None;
                                                if body_car_key.is_none() {
                                                    let mut selected_body = String::new();
                                                    egui::ComboBox::from_id_salt((
                                                        "decal_patch_body",
                                                        &decal.name,
                                                    ))
                                                    .width(ui.available_width())
                                                    .selected_text("Select body...")
                                                    .show_ui(ui, |ui| {
                                                        for car in
                                                            self.car_skins.iter().filter(|car| {
                                                                !car.car_key.eq_ignore_ascii_case(
                                                                    "UNIVERSAL",
                                                                )
                                                            })
                                                        {
                                                            if ui
                                                                .selectable_value(
                                                                    &mut selected_body,
                                                                    car.car_key.clone(),
                                                                    &car.car_name,
                                                                )
                                                                .changed()
                                                            {
                                                                self.body_by_decal.insert(
                                                                    decal.name.clone(),
                                                                    selected_body.clone(),
                                                                );
                                                                self.target_by_decal
                                                                    .remove(&decal.name);
                                                                ui.close();
                                                            }
                                                        }
                                                    });
                                                } else {
                                                    let mut filter = self
                                                        .target_filter_by_decal
                                                        .get(&decal.name)
                                                        .cloned()
                                                        .unwrap_or_default();
                                                    ui.add_enabled_ui(!busy, |ui| {
                                                        egui::ComboBox::from_id_salt((
                                                            "decal_patch_target",
                                                            &decal.name,
                                                        ))
                                                        .width(ui.available_width())
                                                        .height(300.0)
                                                        .close_behavior(
                                                            egui::PopupCloseBehavior::IgnoreClicks,
                                                        )
                                                        .selected_text(selected_text)
                                                        .show_ui(ui, |ui| {
                                                            ui.horizontal(|ui| {
                                                                ui.label(t("spoofer-filter"));
                                                                ui.text_edit_singleline(
                                                                    &mut filter,
                                                                );
                                                                if ui.small_button("×").clicked() {
                                                                    filter.clear();
                                                                }
                                                            });
                                                            ui.separator();
                                                            let filter_query =
                                                                filter.trim().to_ascii_lowercase();
                                                            for (car_key, skin) in target_options
                                                                .iter()
                                                                .filter(|(_, skin)| {
                                                                    filter_query.is_empty()
                                                                        || skin
                                                                            .name
                                                                            .to_ascii_lowercase()
                                                                            .contains(&filter_query)
                                                                        || skin
                                                                            .id
                                                                            .to_ascii_lowercase()
                                                                            .contains(&filter_query)
                                                                })
                                                            {
                                                                let key = format!(
                                                                    "{}|{}",
                                                                    car_key, skin.id
                                                                );
                                                                let patched = self
                                                                    .target_is_patched(
                                                                        car_key, skin,
                                                                    );
                                                                ui.scope(|ui| {
                                                                    let label = if patched {
                                                                        format!(
                                                                            "{} (patched)",
                                                                            skin.name
                                                                        )
                                                                    } else {
                                                                        skin.name.clone()
                                                                    };
                                                                    if ui
                                                                        .selectable_label(
                                                                            selected_target
                                                                                .as_deref()
                                                                                == Some(&key),
                                                                            label,
                                                                        )
                                                                        .clicked()
                                                                    {
                                                                        next_target = Some(key);
                                                                        ui.close();
                                                                    }
                                                                });
                                                            }
                                                        });
                                                    });
                                                    self.target_filter_by_decal
                                                        .insert(decal.name.clone(), filter);
                                                }
                                                if let Some(target) = next_target {
                                                    self.target_by_decal
                                                        .insert(decal.name.clone(), target);
                                                }
                                                let selected_target =
                                                    self.target_by_decal.get(&decal.name).cloned();
                                                let target_available = selected_target
                                                    .as_deref()
                                                    .and_then(|key| key.split_once('|'))
                                                    .and_then(|(car_key, skin_id)| {
                                                        target_options.iter().find(|(owner, skin)| owner == car_key && skin.id == skin_id)
                                                    })
                                                    .is_some();
                                                let can_apply = target_available && !busy && key_ok;
                                                if config.speed_patch.items_page {
                                                    let speed = self
                                                        .speed_by_decal
                                                        .entry(decal.name.clone())
                                                        .or_insert(1.0);
                                                    ui.push_id(
                                                        ("decal_speed", &decal.name),
                                                        |ui| {
                                                            crate::speed_patch::compact_speed_slider(
                                                                ui, speed,
                                                            );
                                                        },
                                                    );
                                                }
                                                if self.processing_target.as_deref()
                                                    == Some(decal.name.as_str())
                                                {
                                                    ui.spinner();
                                                } else if ui
                                                    .add_enabled(
                                                        can_apply,
                                                        egui::Button::new(t("ball-apply"))
                                                            .min_size(egui::vec2(
                                                                ui.available_width(),
                                                                24.0,
                                                            )),
                                                    )
                                                    .clicked()
                                                {
                                                    if let Some(target) = selected_target {
                                                        apply = target.split_once('|').map(
                                                            |(car, skin)| {
                                                                (
                                                                    decal.name.clone(),
                                                                    car.to_string(),
                                                                    skin.to_string(),
                                                                )
                                                            },
                                                        );
                                                    }
                                                }
                                                let in_use = self
                                                    .active_decals
                                                    .values()
                                                    .any(|name| name == &decal.name);
                                                if ui
                                                    .add_enabled(
                                                        !busy && !in_use,
                                                        egui::Button::new(t("presets-delete"))
                                                            .small(),
                                                    )
                                                    .on_disabled_hover_text(t(
                                                        "tab-restore-every-patch-using-this-decal",
                                                    ))
                                                    .clicked()
                                                {
                                                    delete = Some(decal.clone());
                                                }
                                            });
                                        },
                                    );
                                }
                            });
                            ui.add_space(6.0);
                        }
                    }));
            },
        );

        if let Some((car, skin)) = restore {
            if let Err(error) =
                self.restore_decal_from_skin(&car, &skin, cooked_pc, backups_dir, tx, ctx)
            {
                let _ = tx.send(AppMsg::Log(format!("[Decals] Restore failed: {error}")));
            }
        }

        if let Some((decal, car, skin)) = apply {
            let speed = if config.speed_patch.items_page {
                self.speed_by_decal.get(&decal).copied().unwrap_or(1.0)
            } else {
                1.0
            };
            if let Err(error) = self.apply_decal_to_skin(
                &decal,
                &car,
                &skin,
                speed,
                cooked_pc,
                backups_dir,
                tx,
                ctx,
            ) {
                let _ = tx.send(AppMsg::Log(format!("[Decals] Apply failed: {error}")));
            }
        }
        if let Some(decal) = delete {
            self.confirm_delete = Some(decal);
        }

        if let Some(decal) = self.confirm_delete.clone() {
            let mut close = false;
            egui::Window::new(t("render-confirm-deletion"))
                .id(egui::Id::new("render-confirm-deletion"))
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(t_args(
                        "tab-delete-decal-from-local-decals",
                        &[("decal", decal.name.to_string().into())],
                    ));
                    ui.horizontal(|ui| {
                        if ui.button(t("presets-delete")).clicked() {
                            if let Err(error) = self.delete_decal(&decal.name, tx, config) {
                                let _ = tx
                                    .send(AppMsg::Log(format!("[Decals] Delete failed: {error}")));
                            }
                            close = true;
                        }
                        if ui.button(t("spawner-enable-prompt-cancel")).clicked() {
                            close = true;
                        }
                    });
                });
            if close {
                self.confirm_delete = None;
            }
        }

        if busy {
            ui.painter().rect_filled(
                tab_rect,
                0.0,
                egui::Color32::from_rgba_unmultiplied(20, 30, 40, 95),
            );
            ui.interact(
                tab_rect,
                ui.id().with("decal_processing_overlay"),
                egui::Sense::click(),
            );
            ui.painter().text(
                tab_rect.center(),
                egui::Align2::CENTER_CENTER,
                if self.progress_label.is_empty() {
                    t("tab-working")
                } else {
                    self.progress_label.clone()
                },
                egui::FontId::proportional(16.0),
                egui::Color32::WHITE,
            );
        }
    }

    #[allow(dead_code)]
    fn render_tab_legacy(
        &mut self,
        ui: &mut egui::Ui,
        cooked_pc: &Path,
        backups_dir: &Path,
        tx: &Sender<AppMsg>,
        ctx: &egui::Context,
        config: &mut Config,
    ) {
        // Handle async operations
        self.handle_op_result(tx, config);
        // Start below the app's global tab/header area. Using max_rect here
        // also covered the main navigation and made the transparent window
        // show the desktop through the entire app while a decal was running.
        let decal_tab_rect = ui.available_rect_before_wrap();

        ui.heading(t("nav-decals"));
        ui.add_space(4.0);

        let key_ok = self.validate_key_file().is_ok();

        if let Some(ref error) = self.catalog_error {
            ui.colored_label(
                egui::Color32::from_rgb(0xe7, 0x4c, 0x3c),
                format!("⚠ {}", error),
            );
            ui.add_space(8.0);
            if ui.button(t("tab-retry-loading-catalog")).clicked() {
                let _ = tx.send(AppMsg::ReloadCatalogs);
            }
            ui.add_space(8.0);
        }

        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add_enabled(
                        self.processing_target.is_none(),
                        egui::Button::new(t("btn-refresh")),
                    )
                    .clicked()
                {
                    self.refresh_decals();
                    let _ = tx.send(AppMsg::Log("[Decals] Decal list refreshed.".to_string()));
                }
                let has_active = !self.active_decals.is_empty();
                let is_processing = self.processing_target.is_some();
                if ui
                    .add_enabled(
                        has_active && !is_processing && key_ok,
                        egui::Button::new(t("ball-restore-original"))
                            .fill(egui::Color32::from_rgb(180, 50, 50)),
                    )
                    .clicked()
                {
                    self.restore_all_confirmed = true;
                }

                if ui
                    .add_enabled(!is_processing, egui::Button::new(t("ball-import-zip")))
                    .clicked() || crate::file_pick::ready("patcher/decal_patcher:4545")
                {
                    let dialog =
                        rfd::FileDialog::new().add_filter(t("ball-zip-archives"), &["zip"]);
                    if let Some(file) = crate::file_pick::file("patcher/decal_patcher:4545", dialog) {
                        if let Err(e) = self.import_zip(&file, tx) {
                            let _ = tx.send(AppMsg::Log(format!("[Decals] Import failed: {}", e)));
                        }
                    }
                }
                if ui
                    .checkbox(&mut self.show_applied, t("ball-show-applied"))
                    .changed()
                {
                    self.page = 0;
                }
            });
        });

        ui.add_space(8.0);
        ui.separator();
        ui.add_space(8.0);

        // Restore All confirmation
        if self.restore_all_confirmed {
            let mut close = false;
            egui::Window::new(t("tab-legacy-confirm-restore-all"))
                .id(egui::Id::new("tab-legacy-confirm-restore-all"))
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(t("tab-legacy-this-will-restore-all-decals-to"));
                    ui.label(format!(
                        "{} decal(s) will be reverted.",
                        self.active_decals.len()
                    ));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.button(t("app-restore-all")).clicked() {
                            if let Err(e) = self.restore_all_decals(cooked_pc, backups_dir, tx, ctx)
                            {
                                let _ =
                                    tx.send(AppMsg::Log(format!("[Decals] Restore failed: {}", e)));
                            }
                            close = true;
                        }
                        if ui.button(t("spawner-enable-prompt-cancel")).clicked() {
                            close = true;
                        }
                    });
                });
            if close {
                self.restore_all_confirmed = false;
            }
        }

        ui.horizontal(|ui| {
            let row_width = ui.available_width();
            let left_width = (row_width * 0.48).max(280.0);
            let right_width = (row_width - left_width - 16.0).max(280.0);

            // Left panel: Available decals
            ui.allocate_ui_with_layout(
                egui::vec2(left_width, 440.0),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.label(egui::RichText::new(t("tab-legacy-available-decals")).strong());
                    ui.add_space(4.0);

                    ui.horizontal(|ui| {
                        ui.strong(t("spoofer-search"));
                        let search_resp = ui.add(
                            egui::TextEdit::singleline(&mut self.search_input)
                                .hint_text(t("tab-legacy-search-decals"))
                                .desired_width(150.0),
                        );
                        let submitted = search_resp.lost_focus()
                            && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        if ui.button("🔍").clicked() || submitted {
                            self.search_filter = self.search_input.clone();
                            self.page = 0;
                        }
                        if ui.button(t("spoofer-clear")).clicked() {
                            self.search_input.clear();
                            self.search_filter.clear();
                            self.page = 0;
                        }
                    });
                    ui.add_space(4.0);

                    let decal_body_ids: HashSet<i32> =
                        self.decals.iter().map(|decal| decal.body_id).collect();
                    let decal_car_keys: HashMap<i32, String> = decal_body_ids
                        .into_iter()
                        .filter_map(|body_id| {
                            self.car_key_for_body_id(body_id)
                                .map(|car_key| (body_id, car_key))
                        })
                        .collect();
                    let query = self.search_filter.to_lowercase().trim().to_string();
                    let filtered: Vec<&DecalItem> = self
                        .decals
                        .iter()
                        .filter(|d| {
                            d.name.to_lowercase().contains(&query)
                                && (!self.show_applied
                                    || self.active_decals.values().any(|name| name == &d.name))
                        })
                        .collect();
                    const PAGE_SIZE: usize = 12;
                    let total_pages = filtered.len().div_ceil(PAGE_SIZE).max(1);
                    self.page = self.page.min(total_pages - 1);
                    ui.horizontal(|ui| {
                        ui.label(t_args(
                            "tab-legacy-page-page-of-total-pages",
                            &[
                                ("page", (self.page + 1).to_string().into()),
                                ("total_pages", total_pages.to_string().into()),
                            ],
                        ));
                        if ui
                            .add_enabled(self.page > 0, egui::Button::new(t("ball-previous")))
                            .clicked()
                        {
                            self.page -= 1;
                        }
                        if ui
                            .add_enabled(
                                self.page + 1 < total_pages,
                                egui::Button::new(t("ball-next")),
                            )
                            .clicked()
                        {
                            self.page += 1;
                        }
                    });
                    let visible = &filtered
                        [self.page * PAGE_SIZE..((self.page + 1) * PAGE_SIZE).min(filtered.len())];

                    egui::ScrollArea::vertical()
                        .id_salt("available_decals")
                        .auto_shrink([false, false])
                        .max_height(400.0)
                        .show(ui, |ui| crate::panel::followed(ui, |ui| {
                            if filtered.is_empty() {
                                ui.label(
                                    egui::RichText::new(t("tab-legacy-no-decals-found"))
                                        .color(egui::Color32::GRAY),
                                );
                                return;
                            }

                            for row in visible.chunks(2) {
                                ui.columns(2, |columns| {
                                    for (column, decal) in row.iter().enumerate() {
                                        let is_selected = self.selected_decal_name.as_deref()
                                            == Some(decal.name.as_str());
                                        egui::Frame::group(columns[column].style()).show(
                                            &mut columns[column],
                                            |ui| {
                                                ui.set_min_height(172.0);
                                                ui.vertical_centered(|ui| {
                                                    let size = egui::vec2(ui.available_width(), 120.0);
                                                    if let Some(bytes) = &decal.preview_image {
                                                        let image = egui::Image::from_bytes(
                                                            format!(
                                                                "bytes://decal/preview/{}",
                                                                decal.name
                                                            ),
                                                            bytes.clone(),
                                                        );
                                                        ui.add(crate::ui::browser::cover_image(ui, image, size));
                                                    } else {
                                                        ui.add_sized(
                                                            size,
                                                            egui::Label::new(t("ball-no-image")),
                                                        );
                                                    }
                                                    if ui
                                                        .selectable_label(
                                                            is_selected,
                                                            egui::RichText::new(&decal.name)
                                                                .strong(),
                                                        )
                                                        .clicked()
                                                    {
                                                        self.selected_decal_name =
                                                            Some(decal.name.clone());
                                                        let next_car = decal_car_keys
                                                            .get(&decal.body_id)
                                                            .cloned();
                                                        if self.selected_car != next_car {
                                                            self.selected_car = next_car;
                                                            self.selected_target_car = None;
                                                            self.selected_skin_id = None;
                                                            self.skin_dropdown_filter.clear();
                                                        }
                                                    }
                                                    if self.processing_target.as_deref()
                                                        == Some(decal.name.as_str())
                                                    {
                                                        ui.spinner();
                                                    }
                                                    if ui
                                                        .add_enabled(
                                                            self.processing_target.is_none(),
                                                            egui::Button::new(t("presets-delete"))
                                                                .fill(egui::Color32::from_rgb(
                                                                    180, 50, 50,
                                                                ))
                                                                .small(),
                                                        )
                                                        .clicked()
                                                    {
                                                        self.confirm_delete =
                                                            Some((*decal).clone());
                                                    }
                                                });
                                            },
                                        );
                                    }
                                });
                                ui.add_space(6.0);
                            }
                        }));
                },
            );

            ui.separator();
            ui.add_space(8.0);

            // Right panel: Car/Skin selection
            ui.allocate_ui_with_layout(
                egui::vec2(right_width, 440.0),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.label(egui::RichText::new(t("tab-legacy-target-skin")).strong());
                    ui.add_space(4.0);

                    let selected_car_clone = self.selected_car.clone();
                    let selected_target_car_clone = self.selected_target_car.clone();
                    let selected_skin_id_clone = self.selected_skin_id.clone();
                    let selected_decal_name_clone = self.selected_decal_name.clone();
                    if let Some(car) = selected_car_clone.as_ref().and_then(|car_key| {
                        self.car_skins.iter().find(|car| &car.car_key == car_key)
                    }) {
                        ui.label(
                            egui::RichText::new(t_args(
                                "tab-legacy-car-car",
                                &[("car", car.car_name.to_string().into())],
                            ))
                            .strong(),
                        );
                    } else if selected_decal_name_clone.is_some() {
                        ui.colored_label(
                            egui::Color32::from_rgb(230, 160, 60),
                            t("tab-legacy-this-decal-s-bodyid-does-not"),
                        );
                    } else {
                        ui.label(
                            egui::RichText::new(t("tab-legacy-select-an-imported-decal-first"))
                                .color(egui::Color32::GRAY),
                        );
                    }

                    ui.add_enabled_ui(self.processing_target.is_none(), |ui| {
                        if selected_decal_name_clone.is_some() && selected_car_clone.is_none() {
                            ui.horizontal(|ui| {
                                ui.label("Body:");
                                let mut body = String::new();
                                egui::ComboBox::from_id_salt("decal_body_combo")
                                    .width(250.0)
                                    .selected_text("Select body...")
                                    .show_ui(ui, |ui| {
                                        for car in self.car_skins.iter().filter(|car| {
                                            !car.car_key.eq_ignore_ascii_case("UNIVERSAL")
                                        }) {
                                            if ui
                                                .selectable_value(
                                                    &mut body,
                                                    car.car_key.clone(),
                                                    &car.car_name,
                                                )
                                                .changed()
                                            {
                                                self.selected_car = Some(body.clone());
                                                self.selected_target_car = None;
                                                self.selected_skin_id = None;
                                                self.skin_dropdown_filter.clear();
                                                ui.close();
                                            }
                                        }
                                    });
                            });
                            ui.add_space(6.0);
                        }

                        // SKIN DROPDOWN
                        ui.horizontal(|ui| {
                            ui.label(t("tab-legacy-decal-to-replace"));

                            let target_options = selected_car_clone
                                .as_deref()
                                .map(|car_key| self.decal_targets_for_body(car_key))
                                .unwrap_or_default();

                            let mut selected_skin_id =
                                selected_skin_id_clone.clone().unwrap_or_default();

                            if !target_options.is_empty() {
                                let combo = egui::ComboBox::from_id_salt("skin_combo")
                                    .width(250.0)
                                    .height(300.0)
                                    .close_behavior(egui::PopupCloseBehavior::IgnoreClicks)
                                    .selected_text(
                                        target_options
                                            .iter()
                                            .find(|(car_key, skin)| {
                                                Some(car_key) == selected_target_car_clone.as_ref()
                                                    && Some(&skin.id)
                                                        == selected_skin_id_clone.as_ref()
                                            })
                                            .map(|(_, skin)| skin.name.clone())
                                            .unwrap_or_else(|| "Select decal...".to_string()),
                                    )
                                    .show_ui(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.label(t("spoofer-filter"));
                                            ui.add_sized(
                                                [185.0, 20.0],
                                                egui::TextEdit::singleline(
                                                    &mut self.skin_dropdown_filter,
                                                )
                                                .hint_text(t("tab-legacy-search-decals")),
                                            );
                                            if ui.small_button("×").clicked() {
                                                self.skin_dropdown_filter.clear();
                                            }
                                        });
                                        ui.separator();

                                        let query = self.skin_dropdown_filter.trim().to_lowercase();
                                        let mut sorted_skins: Vec<(String, String, String)> =
                                            target_options
                                                .iter()
                                                .filter(|(_, skin)| {
                                                    query.is_empty()
                                                        || skin.name.to_lowercase().contains(&query)
                                                        || skin.id.to_lowercase().contains(&query)
                                                })
                                                .map(|(car_key, skin)| {
                                                    (
                                                        car_key.clone(),
                                                        skin.id.clone(),
                                                        skin.name.clone(),
                                                    )
                                                })
                                                .collect();
                                        sorted_skins.sort_by(|a, b| {
                                            a.2.to_ascii_lowercase().cmp(&b.2.to_ascii_lowercase())
                                        });

                                        if sorted_skins.is_empty() {
                                            ui.label(
                                                egui::RichText::new(t(
                                                    "tab-legacy-no-decals-match-the-filter",
                                                ))
                                                .color(egui::Color32::GRAY),
                                            );
                                        } else {
                                            for (car_key, skin_id, skin_name) in sorted_skins {
                                                if ui
                                                    .selectable_value(
                                                        &mut selected_skin_id,
                                                        skin_id.clone(),
                                                        skin_name,
                                                    )
                                                    .changed()
                                                {
                                                    self.selected_target_car = Some(car_key);
                                                    self.selected_skin_id = Some(skin_id);
                                                    ui.close();
                                                }
                                            }
                                        }
                                    });
                                let _ = combo;
                            } else if self.car_skins.is_empty() {
                                ui.label(t("tab-legacy-no-decals-available-check-skins-json"));
                            } else {
                                ui.label(t("tab-legacy-select-an-imported-decal-first"));
                            }
                        });
                    });

                    ui.add_space(8.0);

                    if let (Some(car_key), Some(skin_id)) = (
                        selected_target_car_clone.as_ref(),
                        selected_skin_id_clone.as_ref(),
                    ) {
                        let active_key = format!("{}|{}", car_key, skin_id);
                        if let Some(applied) = self.active_decals.get(&active_key) {
                            let car_name = self
                                .car_skins
                                .iter()
                                .find(|car| &car.car_key == car_key)
                                .map(|car| car.car_name.as_str())
                                .unwrap_or(car_key);
                            let skin_name = self
                                .car_skins
                                .iter()
                                .find(|car| &car.car_key == car_key)
                                .and_then(|car| car.skins.iter().find(|skin| &skin.id == skin_id))
                                .map(|skin| skin.name.as_str())
                                .unwrap_or(skin_id);
                            ui.colored_label(
                                egui::Color32::from_rgb(46, 204, 113),
                                t_args(
                                    "tab-legacy-set-to-car-name-skin-name",
                                    &[
                                        ("car_name", car_name.to_string().into()),
                                        ("skin_name", skin_name.to_string().into()),
                                        ("applied", applied.to_string().into()),
                                    ],
                                ),
                            );
                        } else {
                            ui.colored_label(
                                egui::Color32::GRAY,
                                t("tab-legacy-no-decal-applied-to-this-skin"),
                            );
                        }
                    }

                    ui.add_space(8.0);

                    let can_apply = selected_decal_name_clone.is_some()
                        && selected_target_car_clone.is_some()
                        && selected_skin_id_clone.is_some()
                        && key_ok
                        && self.processing_target.is_none();

                    let is_restoring = selected_target_car_clone.is_some()
                        && selected_skin_id_clone.is_some()
                        && self.active_decals.contains_key(&format!(
                            "{}|{}",
                            selected_target_car_clone.as_ref().unwrap(),
                            selected_skin_id_clone.as_ref().unwrap()
                        ))
                        && self.processing_target.is_none();

                    ui.horizontal(|ui| {
                        if is_restoring {
                            if ui
                                .add_enabled(
                                    key_ok && self.processing_target.is_none(),
                                    egui::Button::new(t("app-restore"))
                                        .fill(egui::Color32::from_rgb(200, 100, 50)),
                                )
                                .clicked()
                            {
                                if let (Some(car_key), Some(skin_id)) = (
                                    selected_target_car_clone.as_ref(),
                                    selected_skin_id_clone.as_ref(),
                                ) {
                                    if let Err(e) = self.restore_decal_from_skin(
                                        car_key,
                                        skin_id,
                                        cooked_pc,
                                        backups_dir,
                                        tx,
                                        ctx,
                                    ) {
                                        let _ = tx.send(AppMsg::Log(format!(
                                            "[Decals] Restore failed: {}",
                                            e
                                        )));
                                    } else {
                                        config.patcher.active_decals = self.active_decals.clone();
                                        let _ = config.save(&self.base_dir);
                                    }
                                }
                            }
                        } else {
                            if ui
                                .add_enabled(
                                    can_apply,
                                    egui::Button::new(t("tab-legacy-apply-decal"))
                                        .fill(egui::Color32::from_rgb(46, 204, 113)),
                                )
                                .clicked()
                            {
                                if let (Some(decal_name), Some(car_key), Some(skin_id)) = (
                                    selected_decal_name_clone.as_ref(),
                                    selected_target_car_clone.as_ref(),
                                    selected_skin_id_clone.as_ref(),
                                ) {
                                    if let Err(e) = self.apply_decal_to_skin(
                                        decal_name,
                                        car_key,
                                        skin_id,
                                        1.0,
                                        cooked_pc,
                                        backups_dir,
                                        tx,
                                        ctx,
                                    ) {
                                        let _ = tx.send(AppMsg::Log(format!(
                                            "[Decals] Apply failed: {}",
                                            e
                                        )));
                                    } else {
                                        config.patcher.active_decals = self.active_decals.clone();
                                        let _ = config.save(&self.base_dir);
                                    }
                                }
                            }
                        }
                    });

                    if self.selected_decal_name.is_none() && !self.decals.is_empty() {
                        ui.label(
                            egui::RichText::new(t("tab-legacy-select-a-decal-from-the-left"))
                                .color(egui::Color32::GRAY)
                                .size(11.0),
                        );
                    }
                },
            );
        });

        // Delete confirmation
        if let Some(decal_to_delete) = self.confirm_delete.clone() {
            let mut close = false;
            egui::Window::new(t("render-confirm-deletion"))
                .id(egui::Id::new("render-confirm-deletion"))
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(t_args(
                        "tab-legacy-are-you-sure-you-want-to",
                        &[("decal_to_delete", decal_to_delete.name.to_string().into())],
                    ));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.button(t("plugin-delete-prompt-yes")).clicked() {
                            if let Err(e) = self.delete_decal(&decal_to_delete.name, tx, config) {
                                let _ =
                                    tx.send(AppMsg::Log(format!("[Decals] Delete failed: {}", e)));
                            }
                            close = true;
                        }
                        if ui.button(t("plugin-delete-prompt-no")).clicked() {
                            close = true;
                        }
                    });
                });
            if close {
                self.confirm_delete = None;
            }
        }

        if self.processing_target.is_some() {
            ui.painter().rect_filled(
                decal_tab_rect,
                0.0,
                egui::Color32::from_rgba_unmultiplied(20, 30, 40, 95),
            );
            ui.interact(
                decal_tab_rect,
                ui.id().with("decal_processing_overlay"),
                egui::Sense::click(),
            );
            ui.painter().text(
                decal_tab_rect.center(),
                egui::Align2::CENTER_CENTER,
                if self.progress_label.is_empty() {
                    t("tab-working")
                } else {
                    self.progress_label.clone()
                },
                egui::FontId::proportional(16.0),
                egui::Color32::WHITE,
            );
        }
    }
}

#[cfg(test)]
mod decal_matching_tests {
    use super::*;

    /// needs a chunk-encrypted (flag 0x0800) package, e.g. skin_grain_benchriver02_SF.upk:
    /// HEBNIX_CTR_UPK points at it inside CookedPCConsole. The file is only read.
    #[test]
    #[ignore]
    fn chunk_encrypted_package_patches_and_repacks() {
        let path = PathBuf::from(std::env::var("HEBNIX_CTR_UPK").expect("set HEBNIX_CTR_UPK"));
        let mut package = EncryptedPackage::load(fs::read(&path).unwrap()).unwrap();
        let textures = parse_texture_exports(&package, path.parent().unwrap()).unwrap();
        let field = textures.first().expect("no decal textures").mips[0].memory_size_field;
        package.logical_data[field..field + 4].copy_from_slice(&123i32.to_le_bytes());
        package.mark_modified_range(field, field + 4).unwrap();
        let reloaded = EncryptedPackage::load(package.upk.repacked().unwrap()).unwrap();
        assert_eq!(reloaded.logical_data[field..field + 4], 123i32.to_le_bytes());
    }

    fn texture(name: &str) -> TextureExport {
        TextureExport {
            export_name: name.into(),
            tfc_name: Some("Textures2".into()),
            mips: Vec::new(),
            parameters: Vec::new(),
        }
    }

    #[test]
    fn diffuse_rejects_base_paint_in_decal_packages() {
        // Dissolver bundles another car's diffuse; Fennec Flames bundles its
        // base paint. Neither is a full-colour decal carrier.
        for name in ["Body_Sourdough_D", "Body_Grain_D", "Pepe_Body_D"] {
            let textures = vec![texture(name), texture("Body_Grain_Flames_RGB")];
            for field in ["Diffuse", "1_Diffuse_Skin"] {
                for body_id in [4284, 23] {
                    assert!(
                        match_texture_export(body_id, field, &textures, None, true).is_none(),
                        "{field} matched {name}"
                    );
                }
            }
            let effective = effective_field_key_for_matching("CustomArt", 1);
            assert!(match_texture_export(4284, &effective, &textures, None, true).is_none());
        }
    }

    #[test]
    fn modern_and_legacy_diffuse_choose_the_decal_artwork() {
        let textures = vec![
            texture("Body_Grain_D"),
            texture("Pepe_Body_D"),
            texture("Skin_Grain_Esports_RGB"),
            texture("Skin_Grain_Esports_D"),
        ];
        for field in ["Diffuse", "1_Diffuse_Skin"] {
            for body_id in [4284, 23] {
                assert_eq!(
                    match_texture_export(body_id, field, &textures, None, true)
                        .unwrap()
                        .export_name,
                    "Skin_Grain_Esports_D"
                );
            }
        }
        assert!(
            match_texture_export(
                4284,
                "diffuse",
                &textures,
                Some("Skin_Grain_Esports_D"),
                true
            )
            .is_none()
        );
    }

    #[test]
    fn skin_field_targets_the_material_skin_parameter() {
        let bound = |name: &str, parameter: &str| TextureExport {
            parameters: vec![parameter.into()],
            ..texture(name)
        };
        let field = effective_field_key_for_matching("Skin", 1);
        let bolty = vec![
            bound("Body_Grain_D", "diffuse"),
            bound("Body_Ron_BlankSkin_RGB", "skin"),
            bound("Skin_Grain_Bolty_RGB", "skin"),
        ];
        assert_eq!(
            match_texture_export(4284, &field, &bolty, None, true)
                .unwrap()
                .export_name,
            "Skin_Grain_Bolty_RGB"
        );
        // Full-colour decals bind their art and mask to other slots, and
        // Chameleon's _RGB is a detail map.
        let complexity = vec![
            bound("skin_grain_complexity_Away", "1_diffuse_skin"),
            bound("skin_grain_complexity_Away_RGB", "2_diffuse_skin_mask"),
            bound("Detail_Rocky_RGB", "detail1"),
            texture("Skin_Grain_Flames_RGB"),
        ];
        assert!(match_texture_export(4284, &field, &complexity, None, true).is_none());
        // G2's mask sits over its own Diffuse art.
        let g2 = vec![
            bound("Skin_Octane_G2_Diffuse", "diffuse"),
            bound("Skin_Octane_G2_RGB", "skin"),
        ];
        assert!(match_texture_export(23, &field, &g2, None, true).is_none());
    }

    #[test]
    fn basecolor_and_shared_package_matching_are_preserved() {
        let textures = vec![texture("Body_Grain_D"), texture("Custom_BaseColor")];
        assert_eq!(
            match_texture_export(4284, "diffuse", &textures, None, true)
                .unwrap()
                .export_name,
            "Custom_BaseColor"
        );
        let textures = vec![texture("Body_Octane_D"), texture("Pepe_Body_D")];
        assert_eq!(
            match_texture_export(23, "diffuse", &textures, None, false)
                .unwrap()
                .export_name,
            "Pepe_Body_D"
        );
    }

    #[test]
    fn universal_target_uses_the_imported_body_carriers() {
        let root =
            std::env::temp_dir().join(format!("hebnix-decal-carriers-{}", std::process::id()));
        let mut state = DecalPatcherState::new(&root, &Config::default());
        state.car_skins = ["FENNEC", "OCTANE", "UNIVERSAL"]
            .into_iter()
            .map(|key| CarSkinInfo {
                car_key: key.into(),
                car_name: key.into(),
                skins: vec![SkinInfo {
                    id: key.into(),
                    name: key.into(),
                    upk_path: format!("{key}.upk"),
                    asset_path: None,
                    shared_package: false,
                }],
            })
            .collect();
        assert_eq!(
            state.carrier_skins(Some("FENNEC"), "UNIVERSAL")[0].upk_path,
            "FENNEC.upk"
        );
        assert_eq!(
            state.carrier_skins(Some("OCTANE"), "OCTANE")[0].upk_path,
            "OCTANE.upk"
        );
        assert_eq!(
            state.carrier_skins(None, "FENNEC")[0].upk_path,
            "FENNEC.upk"
        );
        assert!(state.carrier_skins(Some("MISSING"), "UNIVERSAL").is_empty());
        let _ = fs::remove_dir_all(root);
    }
}

#[cfg(test)]
mod decal_pack_tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!(
                "hebnix-decal-pack-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&root).unwrap();
            Self(root)
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let temp = fs::canonicalize(std::env::temp_dir()).unwrap();
            let root = fs::canonicalize(&self.0).unwrap();
            assert!(
                root.starts_with(temp)
                    && root
                        .file_name()
                        .unwrap()
                        .to_string_lossy()
                        .starts_with("hebnix-decal-pack-")
            );
            let _ = fs::remove_dir_all(root);
        }
    }
    fn image_bytes() -> Vec<u8> {
        let image = image::RgbaImage::from_pixel(4, 4, image::Rgba([30, 120, 240, 255]));
        let mut bytes = std::io::Cursor::new(Vec::new());
        image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        bytes.into_inner()
    }
    #[test]
    fn splatter_applies_body_and_finish_while_skipping_chassis() {
        let fixture = Fixture::new();
        let mut state = DecalPatcherState::new(&fixture.0, &Config::default());
        for name in ["body.PNG", "finish.png", "chassis.png"] {
            fs::write(fixture.0.join(name), image_bytes()).unwrap();
        }
        let manifest = fixture.0.join("Splatter.json");
        fs::write(&manifest, r#"{"Splatter":{"BodyID":4284,"Body":{"Diffuse":"body.PNG","Skin_Mask":"finish.png","ID":"preview.png"},"Chassis":{"Diffuse":"chassis.png"}}}"#).unwrap();
        state.parse_decal_json(&manifest);
        let decal = &state.decals[0];
        assert_eq!(decal.fields.len(), 3);
        assert!(decal.fields.contains_key("Diffuse"));
        assert!(decal.fields.contains_key("Skin_Mask"));
        assert!(decal.fields.contains_key("Chassis.Diffuse"));
        let entry = state.build_backend_entry(decal).unwrap();
        assert_eq!(entry.fields.len(), 2);
        assert!(!entry.fields.contains_key("Chassis.Diffuse"));
        let mut chassis_only = decal.clone();
        chassis_only
            .fields
            .retain(|key, _| key.starts_with("Chassis."));
        assert!(
            state
                .build_backend_entry(&chassis_only)
                .err()
                .unwrap()
                .contains("no supported body or finish")
        );
        fs::remove_file(fixture.0.join("chassis.png")).unwrap();
        assert!(state.build_backend_entry(decal).is_ok());
        fs::remove_file(fixture.0.join("body.PNG")).unwrap();
        assert!(
            state
                .build_backend_entry(decal)
                .err()
                .unwrap()
                .contains("Diffuse")
        );
    }
    #[test]
    fn bundle_prefers_diffuse_over_legacy_alias() {
        let fixture = Fixture::new();
        let mut state = DecalPatcherState::new(&fixture.0, &Config::default());
        for name in ["legacy.png", "art.png", "finish.png"] {
            fs::write(fixture.0.join(name), image_bytes()).unwrap();
        }
        let manifest = fixture.0.join("item.json");
        fs::write(
            &manifest,
            br#"{"Bundle":{"BodyID":4284,"Body":{"1_Diffuse_Skin":"legacy.png","Diffuse":"art.png","Skin_Mask":"finish.png"}}}"#,
        )
        .unwrap();
        state.parse_decal_json(&manifest);
        let mut decal = state.decals[0].clone();
        let entry = state.build_backend_entry(&decal).unwrap();
        assert_eq!(entry.fields.len(), 2);
        assert_eq!(entry.field_labels["Diffuse"], "art.png");
        assert!(entry.fields.contains_key("Skin_Mask"));

        decal.fields.remove("Diffuse");
        let entry = state.build_backend_entry(&decal).unwrap();
        assert_eq!(entry.field_labels["1_Diffuse_Skin"], "legacy.png");
    }
    #[test]
    fn chassis_fields_and_finish_masks_do_not_match_body_diffuse() {
        let textures = [
            "Body_Grain_D",
            "Body_Grain_Flames_RGB",
            "Pyramids_Skin_D",
            "Chassis_Grain_D",
            "Skin_Grain_Esports_D",
            "Skin_Grain_Esports_RGB2",
        ]
        .map(|name| TextureExport {
            export_name: name.into(),
            tfc_name: None,
            mips: vec![],
            parameters: vec![],
        });
        for (field, expected) in [
            ("Diffuse", "Skin_Grain_Esports_D"),
            ("Skin_Mask", "Skin_Grain_Esports_RGB2"),
        ] {
            assert_eq!(
                match_texture_export(4284, field, &textures, None, true)
                    .unwrap()
                    .export_name,
                expected
            );
        }
        for skin_specific in [false, true] {
            assert!(
                match_texture_export(4284, "Chassis.Diffuse", &textures, None, skin_specific)
                    .is_none()
            );
        }
        assert!(
            match_texture_export(4284, "Chassis.Nonexistent", &textures, None, false).is_none()
        );
        assert_eq!(
            effective_field_key_for_matching("Chassis.Nonexistent", 1),
            "chassis.nonexistent"
        );
        assert!(match_texture_export(4284, "Diffuse", &textures[..3], None, true).is_none());
        let material_only = [TextureExport {
            export_name: "Skin_Grain_Audio_M1".into(),
            tfc_name: None,
            mips: vec![],
            parameters: vec![],
        }];
        assert!(match_texture_export(4284, "Diffuse", &material_only, None, true).is_none());
        let colors = [TextureExport {
            export_name: "Fennec_Boston_BaseColorOpacity".into(),
            tfc_name: None,
            mips: vec![],
            parameters: vec![],
        }];
        assert!(match_texture_export(4284, "Diffuse", &colors, None, true).is_some());
    }
}

#[cfg(test)]
mod decal_import_tests {
    use super::*;
    fn write_zip(path: &Path, bytes: &[u8], nested: bool) {
        let mut archive = zip::ZipWriter::new(fs::File::create(path).unwrap());
        let prefix = if nested { "bundle/" } else { "" };
        archive
            .start_file(
                format!("{prefix}Pack.json"),
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
        archive
            .write_all(br#"{"Pack":{"BodyID":4284,"Body":{"Diffuse":"art.png"}}}"#)
            .unwrap();
        archive
            .start_file(
                format!("{prefix}art.png"),
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
        archive.write_all(bytes).unwrap();
        archive.finish().unwrap();
    }
    #[test]
    fn reimport_replaces_existing_files_and_protects_applied_packs() {
        let root = std::env::temp_dir().join(format!("hebnix-decal-import-{}", std::process::id()));
        let mut state = DecalPatcherState::new(&root, &Config::default());
        let (tx, _) = crossbeam_channel::unbounded();
        for nested in [false, true] {
            let archive = root.join(if nested { "Nested.zip" } else { "Pack.zip" });
            let destination = state
                .decals_dir
                .join(if nested { "bundle" } else { "Pack" })
                .join("art.png");
            write_zip(&archive, b"first", nested);
            state.import_zip(&archive, &tx).unwrap();
            assert_eq!(fs::read(&destination).unwrap(), b"first");
            write_zip(&archive, b"second", nested);
            state
                .active_decals
                .insert("FENNEC|test".into(), "Pack".into());
            assert!(
                state
                    .import_zip(&archive, &tx)
                    .unwrap_err()
                    .contains("Restore")
            );
            assert_eq!(fs::read(&destination).unwrap(), b"first");
            state.active_decals.clear();
            state.import_zip(&archive, &tx).unwrap();
            assert_eq!(fs::read(&destination).unwrap(), b"second");
        }
        assert!(
            fs::read_dir(&state.decals_dir)
                .unwrap()
                .filter_map(Result::ok)
                .all(|e| !e.file_name().to_string_lossy().starts_with("temp_"))
        );
        let temp = fs::canonicalize(std::env::temp_dir()).unwrap();
        let resolved = fs::canonicalize(&root).unwrap();
        assert!(
            resolved.starts_with(temp)
                && resolved
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("hebnix-decal-import-")
        );
        fs::remove_dir_all(resolved).unwrap();
    }
}

#[cfg(test)]
mod shared_variant_catalog_tests {
    use super::*;
    #[test]
    fn live_decal_picker_reuses_targets_and_invalidates_owned_and_patch_status() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/decal-picker-cache-{:016x}", rand::random::<u64>()));
        let mut config = Config::default(); config.patcher.decal_only_owned = true;
        let mut state = DecalPatcherState::new(&root, &config); state.source = PatchSource::Custom;
        state.bodies_catalog = Some(serde_json::json!({"bodies": [{"id":23,"name":"Octane"}]}));
        state.car_skins = vec![CarSkinInfo { car_key: "OCTANE".into(), car_name: "Octane".into(), skins: (1..=2).map(|id| SkinInfo {
            id: id.to_string(), name: format!("Decal {id}"), upk_path: format!("skin_{id}_SF.upk"), asset_path: Some(format!("skin_{id}.Decal")), shared_package: false,
        }).collect() }];
        state.decals.push(DecalItem { name:"Pack".into(), json_path:root.join("Pack.json"), body_id:23, fields:HashMap::new(),
            preview_image:Some(Arc::from(&b"\x89PNG\r\n\x1a\nart"[..])) });
        let ctx = egui::Context::default(); let (tx, _) = crossbeam_channel::unbounded();
        let visible = vec!["Pack".into()]; let mut owned = HashSet::from([1]);
        let first = state.web_snapshot(&mut config, &tx, &owned, &visible, &ctx);
        assert_eq!(first["rows"][0]["targets"].as_array().unwrap().len(), 1);
        let targets = state.web_targets["OCTANE"].as_ptr();
        let image = state.web_preview_urls["Pack"].1.as_ptr();
        state.web_snapshot(&mut config, &tx, &owned, &visible, &ctx);
        assert_eq!(targets, state.web_targets["OCTANE"].as_ptr());
        assert_eq!(image, state.web_preview_urls["Pack"].1.as_ptr());
        owned.insert(2);
        let second = state.web_snapshot(&mut config, &tx, &owned, &visible, &ctx);
        assert_eq!(second["rows"][0]["targets"].as_array().unwrap().len(), 2);
        state.active_decals.insert("OCTANE|1".into(), "Pack".into());
        let patched = state.web_snapshot(&mut config, &tx, &owned, &visible, &ctx);
        assert!(patched["rows"][0]["targets"].as_array().unwrap().iter().any(|row| row[0] == "OCTANE|1" && row[2] == true));
        state.active_decals.clear();
        state.web_snapshot(&mut config, &tx, &owned, &[], &ctx);
        assert!(state.web_preview_urls.is_empty(), "offscreen previews must not accumulate in the URL cache");
    }
    #[test]
    fn custom_patch_picker_keeps_all_rank_products_and_independent_status() {
        let base =
            std::env::temp_dir().join(format!("hebnix-variant-catalog-{}", rand::random::<u64>()));
        let mut state = DecalPatcherState::new(&base, &Config::default());
        let skins =
            serde_json::from_str(include_str!("../../testdata/season12-variants.json")).unwrap();
        state
            .set_catalogs(skins, serde_json::json!({"bodies":[]}))
            .unwrap();
        let targets = state.decal_targets_for_body("OCTANE");
        assert_eq!(targets.len(), 7);
        assert!(
            targets
                .iter()
                .all(|(_, skin)| skin.shared_package && skin.asset_path.is_some())
        );
        // Owning one rank must not expose the other products in its shared UPK.
        let owned_ids = HashSet::from([4659, 4681]);
        let owned = state.visible_decal_targets_for_body("OCTANE", &owned_ids, true);
        assert_eq!(
            owned
                .iter()
                .map(|(_, skin)| skin.id.as_str())
                .collect::<HashSet<_>>(),
            HashSet::from(["4659", "4681"])
        );
        assert_eq!(
            state
                .visible_decal_targets_for_body("OCTANE", &owned_ids, false)
                .len(),
            7
        );
        assert!(
            state
                .visible_decal_targets_for_body("OCTANE", &HashSet::new(), true)
                .is_empty()
        );
        let other_account =
            state.visible_decal_targets_for_body("OCTANE", &HashSet::from([4660]), true);
        assert_eq!(other_account.len(), 1);
        assert_eq!(other_account[0].1.id, "4660");
        state
            .active_decals
            .insert("UNIVERSAL|4681".into(), "Silver artwork".into());
        for (owner, skin) in targets {
            assert_eq!(state.target_is_patched(&owner, &skin), skin.id == "4681");
        }
        drop(state);
        let _ = std::fs::remove_dir_all(base);
    }
}
#[cfg(test)]
mod shared_variant_texture_tests {
    use super::*;
    use crate::patcher::{
        decal_variant,
        upk_package::{UpkPackage, strip},
    };
    use std::io::{Cursor, Read, Seek, SeekFrom, Write};
    fn products(package: &UpkPackage) -> Vec<Vec<u8>> {
        package
            .exports
            .iter()
            .filter(|e| strip(&package.class_of(e)) == "ProductAsset_Skin_TA")
            .map(|e| package.image[e.serial_offset..e.serial_offset + e.serial_size].to_vec())
            .collect()
    }
    #[test]
    #[ignore = "requires HEBNIX_VARIANT_GAME_DIR; reads installed packages and patches only target/ copies"]
    fn full_colour_png_patch_isolated_from_other_rank_variants_and_tfc_mips() {
        let root = PathBuf::from(
            std::env::var("HEBNIX_VARIANT_GAME_DIR")
                .expect("Set HEBNIX_VARIANT_GAME_DIR to CookedPCConsole"),
        );
        let out = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!(
            "../../target/variant-texture-check-{}",
            rand::random::<u64>()
        ));
        fs::create_dir_all(&out).unwrap();
        let shared = "skin_seasontwelve_SF.upk";
        let live = out.join(shared);
        let backup = out.join(format!("{shared}.bak"));
        fs::copy(root.join(shared), &live).unwrap();
        fs::copy(&live, &backup).unwrap();
        let before = products(&UpkPackage::load(&live).unwrap());
        let silver = "skin_seasontwelve.skin_seasontwelve02";
        let (carrier, asset) = decal_variant::make_carrier(
            &root.join("skin_octane_g2_esports_SF.upk"),
            "skin_octane_g2_esports.v3.skin_octane_g2_esports",
            silver,
            &out,
            &out,
        )
        .unwrap();
        let mut package =
            EncryptedPackage::load(fs::read(out.join(&carrier)).unwrap()).unwrap();
        let textures = parse_texture_exports(&package, &root).unwrap();
        let mut original_regions = Vec::new();
        // Compact test caches contain only the carrier's original mip regions.
        // Installed TFCs are opened read-only and never copied or modified whole.
        for texture in &textures {
            let Some(name) = &texture.tfc_name else {
                continue;
            };
            let filename = format!("{name}.tfc");
            let mut source = fs::File::open(root.join(&filename)).unwrap();
            let mut target = fs::OpenOptions::new()
                .create(true)
                .read(true)
                .write(true)
                .truncate(false)
                .open(out.join(&filename))
                .unwrap();
            for mip in &texture.mips {
                if mip.inline_data { continue; }
                let mut bytes = vec![0; mip.disk_size];
                source.seek(SeekFrom::Start(mip.tfc_offset as u64)).unwrap();
                source.read_exact(&mut bytes).unwrap();
                let compact_offset = (target.metadata().unwrap().len() + 15) & !15;
                target.seek(SeekFrom::Start(compact_offset)).unwrap();
                target.write_all(&bytes).unwrap();
                let width = if mip.legacy_offset { 4 } else { 8 };
                if width == 4 {
                    package.logical_data[mip.offset_field..mip.offset_field + 4]
                        .copy_from_slice(&(compact_offset as u32).to_le_bytes());
                } else {
                    package.logical_data[mip.offset_field..mip.offset_field + 8]
                        .copy_from_slice(&(compact_offset as i64).to_le_bytes());
                }
                package
                    .mark_modified_range(mip.offset_field, mip.offset_field + width)
                    .unwrap();
                original_regions.push((filename.clone(), compact_offset, bytes));
            }
        }
        fs::write(out.join(&carrier), package.upk.repacked().unwrap()).unwrap();
        let image = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            16,
            16,
            image::Rgba([190, 30, 220, 255]),
        ));
        let mut png = Cursor::new(Vec::new());
        image.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let fields = HashMap::from([("Diffuse".to_string(), png.into_inner())]);
        patch_decal_on_skin(
            23,
            &[(carrier.clone(), true)],
            &out,
            &out,
            &out,
            &fields,
            &HashMap::new(),
            true,
            true,
            &|_, _| {},
        )
        .unwrap();
        for (file, offset, before) in original_regions {
            let mut current = fs::File::open(out.join(file)).unwrap();
            let mut bytes = vec![0; before.len()];
            current.seek(SeekFrom::Start(offset as u64)).unwrap();
            current.read_exact(&mut bytes).unwrap();
            assert_eq!(
                before, bytes,
                "isolated patch overwrote an existing TFC mip"
            );
        }
        decal_variant::link_product(&out.join(carrier), &asset, &live, &backup, silver, &out)
            .unwrap();
        let after = products(&UpkPackage::load(&live).unwrap());
        assert_ne!(before[1], after[1]);
        for i in [0, 2, 3, 4, 5, 6] {
            assert_eq!(before[i], after[i], "rank {i} changed");
        }
        decal_variant::restore_product(&live, &backup, silver).unwrap();
        assert_eq!(before, products(&UpkPackage::load(&live).unwrap()));
    }
}
