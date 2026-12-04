use crate::i18n::{t, t_args};
use crossbeam_channel::{Receiver, Sender};
use eframe::egui;
use image::imageops::FilterType;
use serde::Deserialize;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::config::{Config, PatchSource};
use crate::messages::AppMsg;
use crate::patch_core::{dxt, upk};
use crate::patcher::catalog::PatchCatalog;
use crate::patcher::patch_source_selector;
use crate::patcher::upk_package::UpkPackage;

const GFX_UPK: &str = "GFX_Hud_SF.upk";

// JSON field, UPK export name, width, height. DXT5 uses one byte per pixel.
const TEXTURE_EXPORTS: [(&str, &str, usize, usize); 4] = [
    ("Background", "BoostMeter_Background", 256, 256),
    ("Fill", "BoostMeter_Fill", 256, 256),
    (
        "FillTintablePortion",
        "BoostMeter_FillTintablePortion",
        256,
        256,
    ),
    ("Glow", "BoostMeter_Glow", 64, 64),
];

#[derive(Clone, Debug)]
struct PackageHeader {
    licensee_version: u16,
    name_count: usize,
    name_offset: usize,
    export_count: usize,
    export_offset: usize,
}

#[derive(Clone, Debug)]
struct ExportEntry {
    object_name_index: usize,
    serial_size: usize,
    serial_offset: usize,
}

/// Boost view of GFX_Hud_SF. Decryption, decompression and repacking are
/// UpkPackage's, so header-only (AES-ECB) and chunk-encrypted (AES-CTR,
/// flag 0x0800) packages both work.
struct EncryptedPackage {
    raw: Vec<u8>,
    upk: UpkPackage,
    logical_data: Vec<u8>,
    names: Vec<String>,
    exports: Vec<ExportEntry>,
    modified_ranges: Vec<(usize, usize)>,
}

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

    fn u64(&mut self) -> Result<u64, String> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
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

fn read_package_header(raw: &[u8]) -> Result<PackageHeader, String> {
    let mut reader = ByteCursor::new(raw);
    if reader.u32()? != upk::UPK_MAGIC {
        return Err("GFX_Hud_SF has an invalid UPK signature".to_string());
    }
    let _file_version = reader.u16()?;
    let licensee_version = reader.u16()?;
    let _total_header_size = reader.i32()?;
    reader.skip_fstring()?;
    let _package_flags = reader.u32()?;
    let name_count = non_negative(reader.i32()?, "name count")?;
    let name_offset = non_negative(reader.i32()?, "name offset")?;
    let export_count = non_negative(reader.i32()?, "export count")?;
    let export_offset = non_negative(reader.i32()?, "export offset")?;
    // UpkPackage has already validated the rest of the summary.
    Ok(PackageHeader {
        licensee_version,
        name_count,
        name_offset,
        export_count,
        export_offset,
    })
}

fn load_upk_keys(path: &Path) -> Result<Vec<(usize, [u8; 32])>, String> {
    if path.as_os_str().is_empty() {
        return crate::upk_keys::embedded();
    }
    let text = fs::read_to_string(path).map_err(|error| {
        format!(
            "Failed to read test key catalog {}: {error}",
            path.display()
        )
    })?;
    crate::upk_keys::parse(&text, &path.display().to_string())
}

fn non_negative_i64(value: i64, field: &str) -> Result<usize, String> {
    usize::try_from(value).map_err(|_| format!("Invalid negative or oversized {field}: {value}"))
}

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
        reader.i32()?;
        reader.i32()?;
        reader.i32()?;
        let object_name_index = non_negative(reader.i32()?, "export name index")?;
        reader.i32()?;
        reader.i32()?;
        reader.u64()?;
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
            object_name_index,
            serial_size,
            serial_offset,
        });
    }
    Ok(exports)
}

impl EncryptedPackage {
    fn load(raw: Vec<u8>) -> Result<Self, String> {
        let upk = UpkPackage::from_bytes(raw.clone())?;
        let header = read_package_header(&upk.image)?;
        let names = parse_names(&upk.image, &header)?;
        let exports = parse_exports(&upk.image, &header)?;
        if exports
            .iter()
            .any(|export| export.object_name_index >= names.len())
        {
            return Err("GFX_Hud_SF export table contains an invalid name index".to_string());
        }
        Ok(Self {
            raw,
            logical_data: upk.image.clone(),
            upk,
            names,
            exports,
            modified_ranges: Vec::new(),
        })
    }

    fn texture_range(
        &self,
        export_name: &str,
        width: usize,
        height: usize,
    ) -> Result<(usize, usize), String> {
        let export = self
            .exports
            .iter()
            .find(|export| self.names[export.object_name_index].eq_ignore_ascii_case(export_name))
            .ok_or_else(|| format!("Texture export {export_name} was not found in GFX_Hud_SF"))?;
        let dxt_size = width
            .checked_mul(height)
            .ok_or("Texture dimensions are too large")?;
        let prefix_size = export
            .serial_size
            .checked_sub(dxt_size + 60)
            .ok_or_else(|| format!("Texture export {export_name} is smaller than expected"))?;
        if prefix_size > 4096 {
            return Err(format!(
                "Texture export {export_name} has an unexpected {prefix_size}-byte prefix"
            ));
        }
        let start = export
            .serial_offset
            .checked_add(prefix_size)
            .ok_or("Texture export offset overflow")?;
        let end = start.checked_add(dxt_size).ok_or("Texture size overflow")?;
        if end
            .checked_add(60)
            .is_none_or(|tail| tail > self.logical_data.len())
        {
            return Err(format!(
                "Texture export {export_name} is outside GFX_Hud_SF"
            ));
        }
        Ok((start, end))
    }

    /// Commits an edit already made to `logical_data`.
    fn mark_modified_range(&mut self, start: usize, end: usize) -> Result<(), String> {
        let bytes = self
            .logical_data
            .get(start..end)
            .ok_or("Boost texture data is outside GFX_Hud_SF")?
            .to_vec();
        self.upk.patch(start, &bytes)?;
        self.modified_ranges.push((start, end));
        Ok(())
    }
}

fn repack_package(package: &EncryptedPackage) -> Result<Vec<u8>, String> {
    if package.modified_ranges.is_empty() {
        return Err("No UPK chunks were modified".to_string());
    }
    let output = package.upk.repacked()?;
    let reloaded = UpkPackage::from_bytes(output.clone())
        .map_err(|error| format!("Generated UPK failed validation: {error}"))?;
    for &(start, end) in &package.modified_ranges {
        if reloaded.image.get(start..end) != package.logical_data.get(start..end) {
            return Err("Generated UPK did not round-trip exactly".to_string());
        }
    }
    Ok(output)
}

fn dxt5_alpha_block(a: &[u8; 16]) -> [u8; 8] {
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

    let mut out = [0u8; 8];
    out[0] = a_max;
    out[1] = a_min;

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
        out[2 + i] = ((indices >> (i * 8)) & 0xFF) as u8;
    }
    out
}

fn resize_rgba_isolated(img: &image::RgbaImage, dst_w: u32, dst_h: u32) -> image::RgbaImage {
    let (src_w, src_h) = img.dimensions();
    let mut r = image::GrayImage::new(src_w, src_h);
    let mut g = image::GrayImage::new(src_w, src_h);
    let mut b = image::GrayImage::new(src_w, src_h);
    let mut a = image::GrayImage::new(src_w, src_h);

    for (x, y, px) in img.enumerate_pixels() {
        r.put_pixel(x, y, image::Luma([px[0]]));
        g.put_pixel(x, y, image::Luma([px[1]]));
        b.put_pixel(x, y, image::Luma([px[2]]));
        a.put_pixel(x, y, image::Luma([px[3]]));
    }

    let r = image::imageops::resize(&r, dst_w, dst_h, FilterType::CatmullRom);
    let g = image::imageops::resize(&g, dst_w, dst_h, FilterType::CatmullRom);
    let b = image::imageops::resize(&b, dst_w, dst_h, FilterType::CatmullRom);
    let a = image::imageops::resize(&a, dst_w, dst_h, FilterType::CatmullRom);

    let mut out = image::RgbaImage::new(dst_w, dst_h);
    for y in 0..dst_h {
        for x in 0..dst_w {
            out.put_pixel(
                x,
                y,
                image::Rgba([
                    r.get_pixel(x, y)[0],
                    g.get_pixel(x, y)[0],
                    b.get_pixel(x, y)[0],
                    a.get_pixel(x, y)[0],
                ]),
            );
        }
    }
    out
}

pub fn image_to_dxt5_with_alpha(img: &image::RgbaImage, width: usize, height: usize) -> Vec<u8> {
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
                    a[idx] = pixel[3];
                }
            }

            let alpha_block = dxt5_alpha_block(&a);
            dxt5[out_idx..out_idx + 8].copy_from_slice(&alpha_block);

            let color_block = dxt5_color_block(&r, &g, &b, &a);
            dxt5[out_idx + 8..out_idx + 16].copy_from_slice(&color_block);

            out_idx += 16;
        }
    }
    dxt5
}

fn dxt5_color_block(r: &[i32; 16], g: &[i32; 16], b: &[i32; 16], a: &[u8; 16]) -> [u8; 8] {
    // Packed RGB565 ordering prioritizes red: a dark red/green edge can rank
    // above the bright green fill and exclude it from the entire palette.
    // Fit endpoint pairs from the visible colours instead. Hidden RGB must
    // not affect the fit, and alpha squared measures error after compositing.
    let mut colors = [0u16; 16];
    let mut count = 0;
    for i in 0..16 {
        if a[i] == 0 {
            continue;
        }
        let color = dxt::rgb_to_rgb565(r[i], g[i], b[i]);
        if !colors[..count].contains(&color) {
            colors[count] = color;
            count += 1;
        }
    }

    let expand = |color| {
        let (r, g, b) = dxt::rgb565_to_rgb(color);
        [r | (r >> 5), g | (g >> 6), b | (b >> 5)]
    };
    let mut best_error = u64::MAX;
    let mut best_block = [0u8; 8];
    for first in 0..count {
        for second in 0..=first {
            let mut c0 = colors[first].max(colors[second]);
            let mut c1 = colors[first].min(colors[second]);
            if c0 == c1 {
                if c0 < u16::MAX {
                    c0 += 1;
                } else {
                    c1 -= 1;
                }
            }
            let p0 = expand(c0);
            let p1 = expand(c1);
            let palette = [
                p0,
                p1,
                std::array::from_fn(|c| (2 * p0[c] + p1[c]) / 3),
                std::array::from_fn(|c| (p0[c] + 2 * p1[c]) / 3),
            ];
            let mut error = 0u64;
            let mut indices = 0u32;
            for i in 0..16 {
                if a[i] == 0 {
                    continue;
                }
                let (index, distance) = palette
                    .iter()
                    .enumerate()
                    .map(|(index, p)| {
                        let dr = r[i] - p[0];
                        let dg = g[i] - p[1];
                        let db = b[i] - p[2];
                        (index, dr * dr + dg * dg + db * db)
                    })
                    .min_by_key(|(_, distance)| *distance)
                    .unwrap();
                indices |= (index as u32) << (i * 2);
                error += distance as u64 * u64::from(a[i]).pow(2);
                if error >= best_error {
                    break;
                }
            }
            if error < best_error {
                best_error = error;
                best_block[..2].copy_from_slice(&c0.to_le_bytes());
                best_block[2..4].copy_from_slice(&c1.to_le_bytes());
                best_block[4..].copy_from_slice(&indices.to_le_bytes());
            }
        }
    }
    best_block
}

#[cfg(test)]
mod texture_encoding_tests {
    use super::image_to_dxt5_with_alpha;
    use image::{Rgba, RgbaImage};

    fn roundtrip(image: &RgbaImage) -> Vec<u8> {
        let encoded = image_to_dxt5_with_alpha(image, 4, 4);
        let mut decoded = vec![0; 64];
        bcdec_rs::bc3(&encoded, &mut decoded, 16);
        decoded
    }

    #[test]
    fn green_fill_is_not_replaced_by_darker_redder_edge() {
        // ColouredSmall's green fill has less red than its dark edge. Numeric
        // RGB565 extrema used to turn (18,196,0) into roughly (24,72,0).
        let mut image = RgbaImage::from_pixel(4, 4, Rgba([18, 196, 0, 255]));
        image.put_pixel(2, 3, Rgba([24, 72, 0, 255]));
        image.put_pixel(3, 3, Rgba([0, 0, 0, 255]));
        let decoded = roundtrip(&image);
        for pixel in decoded[..14 * 4].chunks_exact(4) {
            assert!(
                pixel[0] <= 32 && pixel[1] >= 185 && pixel[2] <= 8,
                "{pixel:?}"
            );
            assert_eq!(pixel[3], 255);
        }
        assert!(decoded[60..63].iter().all(|channel| *channel <= 8));
    }

    #[test]
    fn hidden_rgb_does_not_pollute_visible_colours_or_change_alpha() {
        let mut image = RgbaImage::from_pixel(4, 4, Rgba([255, 0, 255, 0]));
        image.put_pixel(0, 0, Rgba([18, 196, 0, 255]));
        image.put_pixel(1, 0, Rgba([18, 196, 0, 255]));
        let decoded = roundtrip(&image);
        for pixel in decoded[..8].chunks_exact(4) {
            assert!(
                pixel[0] <= 24 && pixel[1] >= 190 && pixel[2] <= 8,
                "{pixel:?}"
            );
            assert_eq!(pixel[3], 255);
        }
        assert!(decoded[8..].chunks_exact(4).all(|pixel| pixel[3] == 0));
    }

    #[test]
    fn flat_black_white_and_transparent_blocks_remain_valid() {
        for source in [[0, 0, 0, 255], [255, 255, 255, 255], [255, 0, 255, 0]] {
            let decoded = roundtrip(&RgbaImage::from_pixel(4, 4, Rgba(source)));
            for pixel in decoded.chunks_exact(4) {
                assert_eq!(pixel[3], source[3]);
                if source[3] != 0 {
                    assert_eq!(&pixel[..3], &source[..3]);
                }
            }
        }
    }
}

pub fn patch_boost_meter(
    game_dir: &str,
    backup_dir: &str,
    key_file: &Path,
    png_data_map: &HashMap<String, Vec<u8>>,
) -> Result<(), String> {
    let upk_path = Path::new(game_dir).join(GFX_UPK);
    if !upk_path.exists() {
        return Err(format!("{} not found in game directory.", GFX_UPK));
    }

    // Validate the key catalog before changing backups or the live game.
    load_upk_keys(key_file)?;

    fs::create_dir_all(backup_dir)
        .map_err(|e| format!("Failed to create backup directory: {e}"))?;
    // Validate the installed package before it can become the new pristine backup.
    let live_raw = fs::read(&upk_path).map_err(|e| format!("Failed to read {}: {e}", GFX_UPK))?;
    let mut package = EncryptedPackage::load(live_raw)
        .map_err(|e| format!("Installed {} is not a valid package: {e}", GFX_UPK))?;
    crate::patcher::backup_guard::prepare(
        Path::new(game_dir),
        Path::new(backup_dir),
        "boost-build.sha256",
        |name| name == format!("{}.bak", GFX_UPK),
    )?;
    let backup_upk = Path::new(backup_dir).join(format!("{}.bak", GFX_UPK));
    if !backup_upk.exists() {
        fs::copy(&upk_path, &backup_upk)
            .map_err(|e| format!("Failed to backup {}: {}", GFX_UPK, e))?;
    }

    let vanilla_raw = fs::read(&backup_upk).map_err(|e| format!("Failed to read backup: {}", e))?;
    let vanilla = EncryptedPackage::load(vanilla_raw).map_err(|error| {
        format!(
            "Could not open the pristine GFX_Hud_SF backup: {error}. If this backup was made from a broken patch, restore/verify Rocket League and remove {} before trying again",
            backup_upk.display()
        )
    })?;
    tracing::info!(
        key_line = package.upk.key_id(),
        "matched GFX_Hud_SF encryption key from embedded catalog"
    );
    let mut patched_texture_count = 0usize;

    for (json_key, export_name, width, height) in TEXTURE_EXPORTS {
        let (start, end) = package.texture_range(export_name, width, height)?;
        let encoded;
        let bytes = if let Some(png_bytes) = png_data_map.get(json_key) {
            let img = image::load_from_memory(png_bytes)
                .map_err(|e| format!("Failed to load {}: {}", json_key, e))?
                .to_rgba8();
            let resized = resize_rgba_isolated(&img, width as u32, height as u32);
            encoded = image_to_dxt5_with_alpha(&resized, width, height);
            patched_texture_count += 1;
            encoded.as_slice()
        } else {
            // Restore omitted pack layers from the backup while keeping the
            // live HUD movie, which may also contain team ring and title edits.
            let (start, end) = vanilla.texture_range(export_name, width, height)?;
            &vanilla.logical_data[start..end]
        };
        if bytes.len() != end - start {
            return Err(format!("{json_key}: unexpected boost texture size"));
        }
        if package.logical_data[start..end] != *bytes {
            package.logical_data[start..end].copy_from_slice(bytes);
            package.mark_modified_range(start, end)?;
        }
    }

    if patched_texture_count == 0 {
        return Err("The selected boost pack contains no recognized texture images".to_string());
    }
    install_boost_textures(&upk_path, &package)?;
    crate::patcher::chat_paste::reapply(Path::new(game_dir), Path::new(backup_dir))
}

fn install_boost_textures(path: &Path, package: &EncryptedPackage) -> Result<(), String> {
    if package.modified_ranges.is_empty() {
        return Ok(());
    }
    let _guard = super::title_patcher::UI_PATCH_LOCK.lock().map_err(|_| "UI patch lock unavailable")?;
    let bytes = repack_package(package)?;
    let staged = path.with_extension(format!("boost-textures-{:016x}.tmp", rand::random::<u64>()));
    let result = (|| {
        fs::write(&staged, bytes).map_err(|error| error.to_string())?;
        if fs::read(path).map_err(|error| error.to_string())? != package.raw {
            return Err("The HUD changed while the boost textures were being prepared.".into());
        }
        let cooked = path.parent().ok_or("Missing HUD package directory")?;
        super::upk_history::install_copy(cooked, &staged, path, "Boost meter textures")
    })();
    let _ = fs::remove_file(staged);
    result
}

pub(super) fn restore_for_uninstall(cooked: &Path, backups: &Path) -> Result<(), String> {
    let backup = backups.join(format!("{GFX_UPK}.bak"));
    if !backup.is_file() || !backups.join("boost-build.sha256").is_file() {
        return Ok(());
    }
    crate::patcher::backup_guard::check(cooked, backups, "boost-build.sha256",
        |name| name == format!("{GFX_UPK}.bak"))?;
    restore_boost_textures(&cooked.join(GFX_UPK), &backup)?;
    crate::patcher::chat_paste::reapply(cooked, backups)
}

fn restore_boost_textures(path: &Path, backup: &Path) -> Result<(), String> {
    let original =
        fs::read(backup).map_err(|error| format!("Could not read boost backup: {error}"))?;
    let vanilla = EncryptedPackage::load(original)?;
    let live = fs::read(path).map_err(|error| error.to_string())?;
    let mut package = EncryptedPackage::load(live)?;
    for (_, export, width, height) in TEXTURE_EXPORTS {
        let (start, end) = package.texture_range(export, width, height)?;
        let (original_start, original_end) = vanilla.texture_range(export, width, height)?;
        let original = &vanilla.logical_data[original_start..original_end];
        if package.logical_data[start..end] != *original {
            package.logical_data[start..end].copy_from_slice(original);
            package.mark_modified_range(start, end)?;
        }
    }
    install_boost_textures(path, &package)
}

#[test]
fn team_ring_survives_boost_texture_apply_and_restore() {
    let Some(original) = std::env::var_os("HEBNIX_BOOST_HUD_FIXTURE") else {
        return;
    };
    let root = std::env::temp_dir().join(format!(
        "hebnix-ring-textures-{:016x}",
        rand::random::<u64>()
    ));
    let cooked = root.join("TAGame/CookedPCConsole");
    let backups = cooked.join("Backups");
    let live = cooked.join(GFX_UPK);
    fs::create_dir_all(&cooked).unwrap();
    fs::create_dir_all(root.join("Binaries/Win64")).unwrap();
    fs::write(root.join("Binaries/Win64/RocketLeague.exe"), b"fixture").unwrap();
    fs::copy(original, &live).unwrap();
    assert!(super::title_patcher::toggle_boost_ring(&cooked).unwrap());
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(4, 4, image::Rgba([255, 0, 0, 255]))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    patch_boost_meter(
        &cooked.to_string_lossy(),
        &backups.to_string_lossy(),
        Path::new(""),
        &HashMap::from([("Fill".into(), png.into_inner())]),
    )
    .unwrap();
    restore_boost_textures(&live, &backups.join(format!("{GFX_UPK}.bak"))).unwrap();
    assert!(!super::title_patcher::toggle_boost_ring(&cooked).unwrap());
    fs::remove_file(live).unwrap();
}

#[derive(Deserialize)]
struct BoostDef {
    #[serde(rename = "Background")]
    background: Option<String>,
    #[serde(rename = "Fill")]
    fill: Option<String>,
    #[serde(rename = "Tint")]
    tint: Option<String>,
    #[serde(rename = "FillTintablePortion")]
    fill_tintable_portion: Option<String>,
    #[serde(rename = "Glow")]
    glow: Option<String>,
}

#[derive(Clone)]
pub struct BoostItem {
    pub name: String,
    pub json_path: PathBuf,
    pub image_paths: HashMap<String, PathBuf>,
    pub background_image: Option<Arc<[u8]>>,
    pub fill_image: Option<Arc<[u8]>>,
    pub glow_image: Option<Arc<[u8]>>,
    pub tint_image: Option<Arc<[u8]>>,
}

enum BoostOp {
    Applied(String),
    TeamRingChanged(bool),
    Restored,
    Error(String),
}

pub struct BoostPatcherState {
    base_dir: PathBuf,
    pub boosts_dir: PathBuf,
    pub boosts: Vec<BoostItem>,
    pub active_boost: Option<String>,
    pub processing_target: Option<String>,
    pub search_input: String,
    pub search_filter: String,
    pub show_applied: bool,
    pub page: usize,
    pub(crate) source: PatchSource,
    catalog: PatchCatalog,
    local_tx: Sender<BoostOp>,
    local_rx: Receiver<BoostOp>,
    pub confirm_delete: Option<BoostItem>,
}

impl BoostPatcherState {
    pub fn new(base_dir: &Path, config: &Config) -> Self {
        let boosts_dir = base_dir.join("boosts");
        let _ = fs::create_dir_all(&boosts_dir);

        let (local_tx, local_rx) = crossbeam_channel::unbounded();

        let mut state = Self {
            base_dir: base_dir.to_path_buf(),
            boosts_dir,
            boosts: Vec::new(),
            active_boost: config.patcher.active_boost.clone(),
            processing_target: None,
            search_input: String::new(),
            search_filter: String::new(),
            show_applied: false,
            page: 0,
            source: config.patcher.boost_source,
            catalog: PatchCatalog::new(base_dir, "boost"),
            confirm_delete: None,
            local_tx,
            local_rx,
        };
        state.refresh_boosts();
        state
    }

    pub fn refresh_boosts(&mut self) {
        self.boosts.clear();
        if !self.boosts_dir.exists() {
            return;
        }

        let mut to_visit = vec![self.boosts_dir.clone()];
        while let Some(dir) = to_visit.pop() {
            if let Ok(entries) = fs::read_dir(&dir) {
                for entry in entries.filter_map(|e| e.ok()) {
                    let path = entry.path();
                    if path.is_dir() {
                        to_visit.push(path);
                    } else if path.extension().and_then(|s| s.to_str()) == Some("json") {
                        self.parse_boost_json(&path);
                    }
                }
            }
        }
    }

    fn parse_boost_json(&mut self, json_path: &Path) {
        if let Ok(content) = fs::read_to_string(json_path) {
            if let Ok(parsed) = serde_json::from_str::<HashMap<String, BoostDef>>(&content) {
                for (name, def) in parsed {
                    let mut image_paths = HashMap::new();
                    let mut background_image = None;
                    let mut fill_image = None;
                    let mut glow_image = None;
                    let mut tint_image = None;

                    if let Some(parent) = json_path.parent() {
                        let mut check_and_add = |key: &str, file_name: &Option<String>| {
                            if let Some(fname) = file_name {
                                let p = parent.join(fname);
                                if p.exists() {
                                    image_paths.insert(key.to_string(), p.clone());
                                    if key == "Background" {
                                        background_image = fs::read(&p).ok().map(Arc::from);
                                    } else if key == "Fill" {
                                        fill_image = fs::read(&p).ok().map(Arc::from);
                                    } else if key == "Glow" {
                                        glow_image = fs::read(&p).ok().map(Arc::from);
                                    } else if key == "FillTintablePortion" {
                                        tint_image = fs::read(&p).ok().map(Arc::from);
                                    }
                                }
                            }
                        };

                        check_and_add("Background", &def.background);
                        check_and_add("Fill", &def.fill);
                        check_and_add(
                            "FillTintablePortion",
                            &def.tint.clone().or(def.fill_tintable_portion.clone()),
                        );
                        check_and_add("Glow", &def.glow);
                    }

                    if image_paths.contains_key("Background") && image_paths.contains_key("Fill") {
                        self.boosts.push(BoostItem {
                            name,
                            json_path: json_path.to_path_buf(),
                            image_paths,
                            background_image,
                            fill_image,
                            glow_image,
                            tint_image,
                        });
                    }
                }
            }
        }
    }

    fn import_zip(&mut self, zip_path: &Path, tx: &Sender<AppMsg>) -> bool {
        let _ = tx.send(AppMsg::Log("[Boost] Extracting ZIP...".to_string()));

        match (|| -> Result<(), String> {
            let file = fs::File::open(zip_path).map_err(|e| e.to_string())?;
            let mut archive = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;

            let zip_stem = zip_path.file_stem().unwrap().to_string_lossy().to_string();
            let temp_dir = self.boosts_dir.join(format!("temp_{}", zip_stem));

            fs::create_dir_all(&temp_dir).map_err(|e| e.to_string())?;
            archive.extract(&temp_dir).map_err(|e| e.to_string())?;

            let entries: Vec<_> = fs::read_dir(&temp_dir)
                .unwrap()
                .filter_map(|e| e.ok())
                .collect();
            if entries.len() == 1 && entries[0].file_type().unwrap().is_dir() {
                let inner_dir = entries[0].path();
                let dest = self.boosts_dir.join(inner_dir.file_name().unwrap());
                let _ = fs::rename(&inner_dir, &dest);
                let _ = fs::remove_dir_all(&temp_dir);
            } else {
                let dest = self.boosts_dir.join(&zip_stem);
                let _ = fs::rename(&temp_dir, &dest);
            }
            Ok(())
        })() {
            Ok(_) => {
                let _ = tx.send(AppMsg::Log("[Boost] Imported successfully!".to_string()));
                self.refresh_boosts();
                true
            }
            Err(e) => {
                let _ = tx.send(AppMsg::Log(format!("[Boost] Failed to import ZIP: {}", e)));
                false
            }
        }
    }

    fn spawn_restore_thread(
        &mut self,
        cooked_pc: &Path,
        backups_dir: &Path,
        tx: &Sender<AppMsg>,
        ctx: &egui::Context,
    ) {
        if crate::messages::block_item_action_if_game_running(tx) {
            return;
        }
        self.processing_target = Some("Global_Restore".to_string());

        let cooked_pc_clone = cooked_pc.to_path_buf();
        let backups_dir_clone = backups_dir.to_path_buf();
        let local_tx = self.local_tx.clone();
        let ctx_clone = ctx.clone();

        let _ = tx.send(AppMsg::Log(
            "[Boost] Restoring original files...".to_string(),
        ));

        std::thread::spawn(move || {
            if let Err(error) = crate::patcher::backup_guard::check(
                &cooked_pc_clone,
                &backups_dir_clone,
                "boost-build.sha256",
                |name| name == format!("{}.bak", GFX_UPK),
            ) {
                let _ = local_tx.send(BoostOp::Error(error));
                ctx_clone.request_repaint();
                return;
            }
            let backup_gfx = backups_dir_clone.join(format!("{}.bak", GFX_UPK));
            let op = match restore_boost_textures(&crate::patcher::game_path::resolve(&cooked_pc_clone, GFX_UPK), &backup_gfx)
                .and_then(|()| crate::patcher::chat_paste::reapply(&cooked_pc_clone, &backups_dir_clone))
            {
                Ok(()) => BoostOp::Restored,
                Err(error) => BoostOp::Error(error),
            };
            let _ = local_tx.send(op);
            ctx_clone.request_repaint();
        });
    }

    pub fn begin_restore(
        &mut self,
        cooked_pc: &Path,
        backups_dir: &Path,
        tx: &Sender<AppMsg>,
        ctx: &egui::Context,
    ) {
        self.spawn_restore_thread(cooked_pc, backups_dir, tx, ctx);
    }

    pub fn begin_apply_named(
        &mut self,
        name: &str,
        cooked_pc: &Path,
        backups_dir: &Path,
        tx: &Sender<AppMsg>,
        ctx: &egui::Context,
    ) -> Result<(), String> {
        let boost = self
            .boosts
            .iter()
            .find(|boost| boost.name == name)
            .cloned()
            .ok_or_else(|| format!("Boost '{name}' is not installed locally"))?;
        self.spawn_apply_thread(&boost, cooked_pc, backups_dir, tx, ctx);
        Ok(())
    }

    pub fn poll_ops(&mut self, tx: &Sender<AppMsg>, config: &mut Config) {
        while let Ok(op) = self.local_rx.try_recv() {
            self.processing_target = None;
            match op {
                BoostOp::Applied(name) => {
                    self.active_boost = Some(name.clone());
                    config.patcher.active_boost = Some(name.clone());
                    let _ = tx.send(AppMsg::Log(format!("[Boost] Successfully applied {name}!")));
                }
                BoostOp::TeamRingChanged(enabled) => {
                    let key = if enabled {
                        "boost-team-ring-enabled"
                    } else {
                        "boost-team-ring-disabled"
                    };
                    let _ = tx.send(AppMsg::Log(format!("[Boost] {}", t(key))));
                }
                BoostOp::Restored => {
                    self.active_boost = None;
                    config.patcher.active_boost = None;
                    let _ = tx.send(AppMsg::Log(
                        "[Boost] Restored original boost successfully.".into(),
                    ));
                }
                BoostOp::Error(error) => {
                    if error.starts_with("Rocket League was updated") {
                        self.active_boost = None;
                        config.patcher.active_boost = None;
                    }
                    let _ = tx.send(AppMsg::Log(format!("[Boost] Error: {error}")));
                }
            }
            let _ = config.save(&self.base_dir);
        }
    }

    fn spawn_apply_thread(
        &mut self,
        boost: &BoostItem,
        cooked_pc: &Path,
        backups_dir: &Path,
        tx: &Sender<AppMsg>,
        ctx: &egui::Context,
    ) {
        if crate::messages::block_item_action_if_game_running(tx) {
            return;
        }
        self.processing_target = Some(boost.name.clone());
        let boost_name = boost.name.clone();
        let cooked_clone = cooked_pc.to_path_buf();
        let backups_clone = backups_dir.to_path_buf();
        let key_file_clone = PathBuf::new();
        let paths_clone = boost.image_paths.clone();
        let local_tx = self.local_tx.clone();
        let ctx_clone = ctx.clone();
        let _ = tx.send(AppMsg::Log(format!("[Boost] Patching {}...", boost.name)));
        std::thread::spawn(move || {
            let result = (|| -> Result<(), String> {
                let mut png_data = HashMap::new();
                for (slot, path) in &paths_clone {
                    png_data.insert(
                        slot.clone(),
                        fs::read(path)
                            .map_err(|error| format!("Failed to read {slot}: {error}"))?,
                    );
                }
                patch_boost_meter(
                    &cooked_clone.to_string_lossy(),
                    &backups_clone.to_string_lossy(),
                    &key_file_clone,
                    &png_data,
                )
            })();
            let _ = local_tx.send(match result {
                Ok(()) => BoostOp::Applied(boost_name),
                Err(error) => BoostOp::Error(error),
            });
            ctx_clone.request_repaint();
        });
    }

    pub fn render_tab(
        &mut self,
        ui: &mut egui::Ui,
        cooked_pc: &Path,
        backups_dir: &Path,
        tx: &Sender<AppMsg>,
        ctx: &egui::Context,
        config: &mut Config,
    ) {
        self.poll_ops(tx, config);

        crate::ui::browser::header(ui, t("nav-boost-meter"), |ui| {
            if ui
                .add_enabled(
                    self.processing_target.is_none(),
                    egui::Button::new(t("boost-team-ring-toggle")),
                )
                .on_hover_text(t("boost-team-ring-hint"))
                .clicked()
                && !crate::messages::block_item_action_if_game_running(tx)
            {
                self.processing_target = Some(t("boost-team-ring-toggle"));
                let cooked = cooked_pc.to_path_buf();
                let result = self.local_tx.clone();
                let ctx = ctx.clone();
                std::thread::spawn(move || {
                    let op = match super::title_patcher::toggle_boost_ring(&cooked) {
                        Ok(enabled) => BoostOp::TeamRingChanged(enabled),
                        Err(error) => BoostOp::Error(error),
                    };
                    let _ = result.send(op);
                    ctx.request_repaint();
                });
            }
            if ui.button(t("btn-refresh")).clicked() {
                if self.source == PatchSource::Catalog {
                    self.catalog.refresh(ctx);
                } else {
                    self.refresh_boosts();
                    let _ = tx.send(AppMsg::Log(
                        "[Boost] Boost meter list refreshed.".to_string(),
                    ));
                }
            }

            let restore_enabled = self.active_boost.is_some() && self.processing_target.is_none();
            if ui
                .add_enabled(
                    restore_enabled,
                    egui::Button::new(t("ball-restore-original"))
                        .fill(egui::Color32::from_rgb(180, 50, 50)),
                )
                .clicked()
            {
                self.spawn_restore_thread(cooked_pc, backups_dir, tx, ctx);
            }

            if ui
                .add_enabled(
                    self.processing_target.is_none(),
                    egui::Button::new(t("ball-import-zip")),
                )
                .clicked() || crate::file_pick::ready("patcher/boost_patcher:1727")
            {
                let dialog = rfd::FileDialog::new().add_filter(t("ball-zip-archives"), &["zip"]);
                if let Some(file) = crate::file_pick::file("patcher/boost_patcher:1727", dialog) {
                    if self.import_zip(&file, tx) {
                        self.source = PatchSource::Custom;
                        config.patcher.boost_source = self.source;
                        let _ = config.save(&self.base_dir);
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

        ui.add_space(8.0);
        ui.separator();
        ui.add_space(8.0);

        if patch_source_selector(ui, &mut self.source) {
            config.patcher.boost_source = self.source;
            let _ = config.save(&self.base_dir);
        }
        ui.add_space(8.0);

        if self.source == PatchSource::Catalog {
            if let Some(path) = self.catalog.render(ui, &self.search_filter, ctx, tx) {
                if self.import_zip(&path, tx) {
                    self.source = PatchSource::Custom;
                    config.patcher.boost_source = self.source;
                    let _ = config.save(&self.base_dir);
                }
            }
            return;
        }
        let query = self.search_filter.to_lowercase().trim().to_string();
        let filtered: Vec<BoostItem> = self
            .boosts
            .iter()
            .filter(|b| {
                b.name.to_lowercase().contains(&query)
                    && (!self.show_applied || self.active_boost.as_deref() == Some(b.name.as_str()))
            })
            .cloned()
            .collect();

        let column_count = crate::ui::browser::columns(ui, 224.0);
        let page_size = column_count * crate::ui::browser::ROWS;
        crate::ui::browser::pagination(ui, &mut self.page, filtered.len(), page_size);
        if filtered.is_empty() {
            ui.add_space(20.0);
            ui.vertical_centered(|ui| {
                if self.boosts.is_empty() {
                    ui.label(
                        egui::RichText::new(t("tab-no-boost-meters-found-in-the"))
                            .color(egui::Color32::GRAY),
                    );
                } else {
                    ui.label(
                        egui::RichText::new(t("tab-no-boost-meters-match-your-search"))
                            .color(egui::Color32::GRAY),
                    );
                }
            });
            return;
        }

        let start = self.page * page_size;
        let visible: Vec<_> = filtered.into_iter().skip(start).take(page_size).collect();
        egui::ScrollArea::vertical()
            .id_salt("patcher_boosts_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| crate::panel::followed(ui, |ui| {
                for row in visible.chunks(column_count) {
                    ui.columns(column_count, |columns| {
                        for (column, boost) in row.iter().enumerate() {
                            egui::Frame::group(columns[column].style()).show(
                                &mut columns[column],
                                |ui| {
                                    ui.set_min_height(190.0);
                                    ui.vertical_centered(|ui| {
                                        let size = egui::vec2(ui.available_width(), 120.0);
                                        let (rect, _) =
                                            ui.allocate_exact_size(size, egui::Sense::hover());
                                        if let Some(bytes) = &boost.background_image {
                                            ui.put(
                                                rect,
                                                egui::Image::from_bytes(
                                                    format!(
                                                        "bytes://boost/background/{}",
                                                        boost.name
                                                    ),
                                                    bytes.clone(),
                                                )
                                                .fit_to_exact_size(size),
                                            );
                                        }
                                        if let Some(bytes) = &boost.fill_image {
                                            ui.put(
                                                rect,
                                                egui::Image::from_bytes(
                                                    format!("bytes://boost/fill/{}", boost.name),
                                                    bytes.clone(),
                                                )
                                                .fit_to_exact_size(size),
                                            );
                                        }
                                        if let Some(bytes) = &boost.glow_image {
                                            ui.put(
                                                rect,
                                                egui::Image::from_bytes(
                                                    format!("bytes://boost/glow/{}", boost.name),
                                                    bytes.clone(),
                                                )
                                                .fit_to_exact_size(size),
                                            );
                                        }
                                        if let Some(bytes) = &boost.tint_image {
                                            ui.put(
                                                rect,
                                                egui::Image::from_bytes(
                                                    format!("bytes://boost/tint/{}", boost.name),
                                                    bytes.clone(),
                                                )
                                                .fit_to_exact_size(size),
                                            );
                                        }
                                        if boost.background_image.is_none()
                                            && boost.fill_image.is_none()
                                            && boost.glow_image.is_none()
                                            && boost.tint_image.is_none()
                                        {
                                            ui.put(rect, egui::Label::new(t("ball-no-image")));
                                        }
                                        ui.strong(&boost.name);
                                        ui.add_space(5.0);
                                        let busy = self.processing_target.is_some();
                                        if self.processing_target.as_deref()
                                            == Some(boost.name.as_str())
                                        {
                                            ui.spinner();
                                        } else if self.active_boost.as_deref()
                                            == Some(boost.name.as_str())
                                        {
                                            if ui
                                                .add_enabled(
                                                    !busy,
                                                    egui::Button::new(t("app-restore")).min_size(
                                                        egui::vec2(ui.available_width(), 24.0),
                                                    ),
                                                )
                                                .clicked()
                                            {
                                                self.spawn_restore_thread(
                                                    cooked_pc,
                                                    backups_dir,
                                                    tx,
                                                    ctx,
                                                );
                                            }
                                        } else if ui
                                            .add_enabled(
                                                !busy,
                                                egui::Button::new(t("ball-apply")).min_size(
                                                    egui::vec2(ui.available_width(), 24.0),
                                                ),
                                            )
                                            .clicked()
                                        {
                                            self.spawn_apply_thread(
                                                boost,
                                                cooked_pc,
                                                backups_dir,
                                                tx,
                                                ctx,
                                            );
                                        }
                                        if ui
                                            .add_enabled(
                                                !busy,
                                                egui::Button::new(t("presets-delete"))
                                                    .fill(egui::Color32::from_rgb(180, 50, 50))
                                                    .min_size(egui::vec2(
                                                        ui.available_width(),
                                                        24.0,
                                                    )),
                                            )
                                            .clicked()
                                        {
                                            self.confirm_delete = Some(boost.clone());
                                        }
                                    });
                                },
                            );
                        }
                    });
                    ui.add_space(6.0);
                }
            }));

        if let Some(boost_to_delete) = self.confirm_delete.clone() {
            let mut close = false;
            egui::Window::new(t("render-confirm-deletion"))
                .id(egui::Id::new("Confirm Deletion"))
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(t_args(
                        "tab-are-you-sure-you-want-to",
                        &[("boost_to_delete", boost_to_delete.name.to_string().into())],
                    ));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.button(t("plugin-delete-prompt-yes")).clicked() {
                            for path in boost_to_delete.image_paths.values() {
                                let _ = fs::remove_file(path);
                            }
                            let _ = fs::remove_file(&boost_to_delete.json_path);

                            if let Some(parent) = boost_to_delete.json_path.parent() {
                                let _ = fs::remove_dir(parent);
                            }

                            if self.active_boost.as_deref() == Some(boost_to_delete.name.as_str()) {
                                self.active_boost = None;
                                config.patcher.active_boost = None;
                                let _ = config.save(&self.base_dir);
                            }

                            self.refresh_boosts();
                            let _ = tx.send(AppMsg::Log(format!(
                                "[Boost] Deleted boost '{}'",
                                boost_to_delete.name
                            )));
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
    }
}

impl BoostPatcherState {
    fn web_import(&mut self, path: &Path, config: &mut Config, tx: &Sender<AppMsg>) {
        if self.import_zip(path, tx) {
            self.source = PatchSource::Custom;
            config.patcher.boost_source = self.source;
            let _ = config.save(&self.base_dir);
        }
    }

    pub(crate) fn web_snapshot(&mut self, ctx: &egui::Context, config: &mut Config, tx: &Sender<AppMsg>, visible: &[String]) -> serde_json::Value {
        use serde_json::json;
        self.poll_ops(tx, config);
        let mut catalog = serde_json::Value::Null;
        if self.source == PatchSource::Catalog {
            let (model, ready) = self.catalog.web_snapshot(ctx, tx, visible);
            catalog = model;
            if let Some(path) = ready { self.web_import(&path, config, tx); }
        }
        let rows: Vec<_> = self.boosts.iter().map(|item| {
            let images: Vec<String> = if visible.contains(&item.name) {
                [&item.background_image, &item.fill_image, &item.glow_image, &item.tint_image]
                .into_iter().filter_map(|bytes| bytes.as_deref().and_then(crate::ui::browser::image_url)).collect()
            } else { Vec::new() };
            json!({
                "id": item.name, "name": item.name, "images": images,
                "active": self.active_boost.as_deref() == Some(item.name.as_str()), "delete": self.processing_target.is_none(),
            })
        }).collect();
        json!({
            "page": "studio-asset", "kind": "boost", "catalog": catalog, "rows": rows,
            "custom": self.source == PatchSource::Custom, "busy": self.processing_target.is_some(),
            "active": self.active_boost.is_some(), "confirm": self.confirm_delete.as_ref().map(|item| &item.name),
            "labels": {
                "refresh": t("btn-refresh"), "restore": t("ball-restore-original"), "import": t("ball-import-zip"),
                "applied": t("ball-show-applied"), "search": t("ball-name-or-author"), "downloaded": t("render-view-downloaded"),
                "apply": t("ball-apply"), "delete": t("presets-delete"), "confirm": t("render-confirm-deletion"),
                "yes": t("plugin-delete-prompt-yes"), "no": t("plugin-delete-prompt-no"),
                "ring": t("boost-team-ring-toggle"), "ringHint": t("boost-team-ring-hint"),
            },
        })
    }

    pub(crate) fn web_action(&mut self, key: &str, id: Option<String>, cooked: &Path, config: &mut Config, tx: &Sender<AppMsg>, ctx: &egui::Context) {
        let busy = self.processing_target.is_some();
        let backups = cooked.join("Backups");
        match key {
            "source" => {
                self.source = if id.as_deref() == Some("custom") { PatchSource::Custom } else { PatchSource::Catalog };
                config.patcher.boost_source = self.source;
                let _ = config.save(&self.base_dir);
            }
            "refresh" if self.source == PatchSource::Catalog => self.catalog.refresh(ctx),
            "refresh" => self.refresh_boosts(),
            "download" if self.source == PatchSource::Catalog && !busy => {
                if let Some(path) = id.and_then(|id| self.catalog.web_download(id, ctx)) { self.web_import(&path, config, tx); }
            }
            "import" if !busy => {
                let dialog = rfd::FileDialog::new().add_filter(t("ball-zip-archives"), &["zip"]);
                if let Some(path) = crate::file_pick::file("patcher/boost_patcher:2040", dialog) { self.web_import(&path, config, tx); }
            }
            "apply" if self.source == PatchSource::Custom && !busy => {
                if let Some(item) = self.boosts.iter().find(|item| id.as_deref() == Some(item.name.as_str())).cloned() {
                    self.spawn_apply_thread(&item, cooked, &backups, tx, ctx);
                }
            }
            "restore" if !busy && self.active_boost.is_some() => self.spawn_restore_thread(cooked, &backups, tx, ctx),
            "delete" if self.source == PatchSource::Custom && !busy => {
                self.confirm_delete = self.boosts.iter().find(|item| id.as_deref() == Some(item.name.as_str()) && self.processing_target.is_none()).cloned();
            }
            "cancel" => self.confirm_delete = None,
            "confirm" if !busy => {
                if let Some(item) = self.confirm_delete.take() {
                    for path in item.image_paths.values() { let _ = fs::remove_file(path); }
                    let _ = fs::remove_file(&item.json_path);
                    if let Some(parent) = item.json_path.parent() { let _ = fs::remove_dir(parent); }
                    if self.active_boost.as_deref() == Some(item.name.as_str()) {
                        self.active_boost = None;
                        config.patcher.active_boost = None;
                        let _ = config.save(&self.base_dir);
                    }
                    self.refresh_boosts();
                    let _ = tx.send(AppMsg::Log(format!("[Boost] Deleted boost '{}'", item.name)));
                }
            }
            "ring" if !busy && !crate::messages::block_item_action_if_game_running(tx) => {
                self.processing_target = Some(t("boost-team-ring-toggle"));
                let cooked = cooked.to_owned();
                let result = self.local_tx.clone();
                let ctx = ctx.clone();
                std::thread::spawn(move || {
                    let op = match super::title_patcher::toggle_boost_ring(&cooked) {
                        Ok(enabled) => BoostOp::TeamRingChanged(enabled),
                        Err(error) => BoostOp::Error(error),
                    };
                    let _ = result.send(op);
                    ctx.request_repaint();
                });
            }
            _ => {}
        }
    }
}
