//! Texture2D mips and the textures materials draw with.
//!
//! Mips are read as Hebnix's `cosmetic_thumbnail` reads them: after the properties come the
//! source-art bulk record and the mip list, each mip a bulk record (inline, or in the
//! `<TextureFileCacheName>.tfc` file beside the packages, optionally zlib-chunked) followed by
//! its width and height. Block-compressed data is passed on as is for the GPU to decode.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use crate::upk::{Export, Package, Prop, rd_i32, strip};

/// Largest mip edge sent to the viewer; smaller keeps memory and load time down.
pub const MAX_EDGE: usize = 512;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    Dxt1 = 1,
    Dxt3 = 3,
    Dxt5 = 5,
    Bc7 = 7,
    /// Uncompressed RGBA, converted from BGRA or grey.
    Rgba8 = 8,
}

pub struct Mip {
    pub width: usize,
    pub height: usize,
    pub data: Vec<u8>,
}

/// The mip chain from the largest level sent down to the smallest one available, so distant
/// tiled detail filters instead of shimmering.
pub struct Texture {
    pub format: Format,
    pub mips: Vec<Mip>,
}

fn name_prop(p: &Package, props: &[Prop], name: &str) -> Option<String> {
    let x = props.iter().find(|x| x.name == name)?;
    p.names.get(usize::try_from(p.i32_at(x.at)?).ok()?).cloned()
}

struct Bulk {
    flags: u32,
    size: usize,
    disk: usize,
    offset: u64,
    inline: Option<(usize, usize)>,
}

fn bulk(d: &[u8], at: &mut usize, wide: bool) -> Option<Bulk> {
    let word = |at: &mut usize| -> Option<u32> {
        let v = rd_i32(d, *at)? as u32;
        *at += 4;
        Some(v)
    };
    let flags = word(at)?;
    let size = word(at)? as usize;
    let stored = word(at)?;
    let disk = if flags & 32 != 0 && size == 0 && stored == u32::MAX { 0 } else { stored as usize };
    if size > 64 << 20 || disk > 64 << 20 {
        return None;
    }
    // Rocket League omits the offset when BULKDATA_NoOffsetFixUp is set
    let offset = if flags & 0x10000 != 0 && flags & 1 == 0 {
        0
    } else {
        let low = word(at)? as u64;
        if wide { low | ((word(at)? as u64) << 32) } else { low }
    };
    let inline = if flags & (1 | 32) == 0 {
        let start = *at;
        *at += disk;
        (*at <= d.len()).then_some((start, disk))?;
        Some((start, disk))
    } else {
        None
    };
    Some(Bulk { flags, size, disk, offset, inline })
}

fn bulk_bytes(d: &[u8], b: &Bulk, cooked: &Path, cache: Option<&str>) -> Option<Vec<u8>> {
    if b.flags & 32 != 0 || b.size == 0 {
        return None;
    }
    let stored = if b.flags & 1 != 0 {
        let cache = cache.filter(|c| !c.contains(['/', '\\', ':', '.']))?;
        let mut file = std::fs::File::open(crate::scene::file_path(cooked, cache, "tfc")?).ok()?;
        file.seek(SeekFrom::Start(b.offset)).ok()?;
        let mut bytes = vec![0; b.disk];
        file.read_exact(&mut bytes).ok()?;
        bytes
    } else {
        let (start, len) = b.inline?;
        d.get(start..start + len)?.to_vec()
    };
    let bytes = if b.flags & 2 != 0 {
        crate::upk::decompress_chunk(&stored, 0).ok()?
    } else if b.flags & (16 | 128) != 0 {
        return None; // LZO / other compression is not used by current packages
    } else {
        stored
    };
    (bytes.len() == b.size).then_some(bytes)
}

/// Largest lightmap atlas edge sent; atlases pack many surfaces, so they keep more detail.
pub const LIGHTMAP_EDGE: usize = 1024;

/// The mip chain from the largest level no bigger than `max_edge`.
pub fn read(p: &Package, e: &Export, cooked: &Path, max_edge: usize) -> Option<Texture> {
    let (props, mut at) = p.props(e)?;
    let format = match name_prop(p, &props, "Format")?.as_str() {
        "PF_DXT1" => Format::Dxt1,
        "PF_DXT3" => Format::Dxt3,
        "PF_DXT5" => Format::Dxt5,
        "PF_BC7" => Format::Bc7,
        "PF_A8R8G8B8" | "PF_G8" => Format::Rgba8,
        _ => return None,
    };
    let grey = name_prop(p, &props, "Format").as_deref() == Some("PF_G8");
    let cache = name_prop(p, &props, "TextureFileCacheName");
    let d = &p.image[..e.serial_offset + e.serial_size];
    let wide = p.licensee_version >= 22;
    bulk(d, &mut at, wide)?; // source art
    let count = rd_i32(d, at)?;
    at += 4;
    if !(1..=32).contains(&count) {
        return None;
    }
    let mut mips = Vec::new();
    for _ in 0..count {
        let b = bulk(d, &mut at, wide)?;
        let w = rd_i32(d, at)? as usize;
        let h = rd_i32(d, at + 4)? as usize;
        at += 8;
        mips.push((b, w, h));
    }
    let mut chain: Vec<Mip> = Vec::new();
    for (b, w, h) in mips.iter().filter(|(_, w, h)| (*w).max(*h) <= max_edge) {
        let (w, h) = (*w, *h);
        // each level must halve the one before it; block formats need whole blocks
        if let Some(last) = chain.last() {
            if w != (last.width / 2).max(1) || h != (last.height / 2).max(1) {
                break;
            }
        }
        if w == 0 || h == 0 || (format != Format::Rgba8 && (w % 4 != 0 || h % 4 != 0)) {
            if chain.is_empty() {
                continue;
            }
            break;
        }
        let Some(bytes) = bulk_bytes(d, b, cooked, cache.as_deref()) else {
            if chain.is_empty() {
                continue;
            }
            break;
        };
        let blocks = w.div_ceil(4) * h.div_ceil(4);
        let data = match format {
            Format::Dxt1 if bytes.len() == blocks * 8 => bytes,
            Format::Dxt3 | Format::Dxt5 | Format::Bc7 if bytes.len() == blocks * 16 => bytes,
            Format::Rgba8 if grey && bytes.len() == w * h => bytes.iter().flat_map(|&g| [g, g, g, 255]).collect(),
            Format::Rgba8 if !grey && bytes.len() == w * h * 4 => {
                bytes.chunks_exact(4).flat_map(|c| [c[2], c[1], c[0], c[3]]).collect()
            }
            _ if chain.is_empty() => continue,
            _ => break,
        };
        chain.push(Mip { width: w, height: h, data });
        if format == Format::Rgba8 {
            break; // the viewer generates the rest
        }
    }
    // skies and other uncompressed textures may come as one large level: shrink it here
    if chain.is_empty() && format == Format::Rgba8 {
        let edge = if name_prop(p, &props, "LODGroup").as_deref() == Some("TEXTUREGROUP_Skybox") { 2048 } else { max_edge };
        let (b, w, h) = mips.iter().rev().find(|(_, w, h)| *w > 0 && *h > 0)?;
        let bytes = bulk_bytes(d, b, cooked, cache.as_deref())?;
        let (mut w, mut h) = (*w, *h);
        let mut data: Vec<u8> = if grey && bytes.len() == w * h {
            bytes.iter().flat_map(|&g| [g, g, g, 255]).collect()
        } else if !grey && bytes.len() == w * h * 4 {
            bytes.chunks_exact(4).flat_map(|c| [c[2], c[1], c[0], c[3]]).collect()
        } else {
            return None;
        };
        while w.max(h) > edge && w > 1 && h > 1 {
            let (nw, nh) = (w / 2, h / 2);
            let mut half = vec![0u8; nw * nh * 4];
            for y in 0..nh {
                for x in 0..nw {
                    for c in 0..4 {
                        let at = |xx: usize, yy: usize| data[(yy * w + xx) * 4 + c] as u32;
                        let sum = at(2 * x, 2 * y) + at(2 * x + 1, 2 * y) + at(2 * x, 2 * y + 1) + at(2 * x + 1, 2 * y + 1);
                        half[(y * nw + x) * 4 + c] = (sum / 4) as u8;
                    }
                }
            }
            data = half;
            w = nw;
            h = nh;
        }
        chain.push(Mip { width: w, height: h, data });
    }
    (!chain.is_empty()).then_some(Texture { format, mips: chain })
}

// ---------- materials ----------

/// How a material draws, as far as the viewer cares.
#[derive(Clone, Copy, Debug, Default)]
pub struct Material {
    /// (package, export) of its colour texture.
    pub texture: Option<(usize, usize)>,
    /// Cut-out alpha (leaves, fences).
    pub masked: bool,
    pub translucent: bool,
    /// Adds light rather than covering what is behind (glows, beams).
    pub additive: bool,
    pub unlit: bool,
    /// The texture is a mask or gradient: it shapes the surface's opacity and brightness,
    /// and the colour comes from `color`.
    pub mask: bool,
    /// A colour parameter (tint or base colour), linear RGB.
    pub color: Option<[f32; 3]>,
    /// `LightColor` of Rocket League's fake-lit unlit materials (pitch, scenery), which
    /// multiplies their colour in place of real lighting.
    pub light: Option<[f32; 3]>,
}

/// Higher is more likely the surface colour, by vector parameter name.
fn tint_score(parameter: &str) -> Option<i32> {
    let p = parameter.to_ascii_lowercase();
    if ["emiss", "glow", "spec", "fresnel", "rim", "light", "fog", "team", "reflect", "edge", "flash", "pulse", "uv", "pan", "scale", "offset"]
        .iter()
        .any(|w| p.contains(w))
    {
        return None;
    }
    let score = [("diffuse", 6), ("basecolor", 6), ("base_color", 6), ("albedo", 6), ("tint", 4), ("color", 3), ("colour", 3)]
        .iter()
        .filter(|(w, _)| p.contains(w))
        .map(|(_, s)| s)
        .sum::<i32>();
    (score > 0).then_some(score)
}

/// Whether a texture is the colour map (true) or a mask, gradient or other single-channel
/// texture (false), with a score where higher is more likely; None for textures that are
/// never drawn as a surface (normal maps, reflection cubes, lightmaps).
fn texture_score(parameter: &str, texture: &str) -> Option<(bool, i32)> {
    let p = parameter.to_ascii_lowercase();
    let t = texture.to_ascii_lowercase();
    let both = format!("{p} {t} ");
    const NEVER: &[&str] = &["normal", "_n ", "nrm", "_nm", "bump", "detail_n", "cube", "env", "reflect", "lightmap", "distort", "flow"];
    if NEVER.iter().any(|w| both.contains(w)) || t.ends_with("_nrm") {
        return None;
    }
    const NOT_COLOUR: &[&str] = &[
        "mask", "rough", "spec", "metal", "noise", "_orm", "_rma", "height", "_ao", "opacity", "alpha", "gradient", "ramp",
        "pack", "curve", "flare", "swirl", "caustic", "shockwave", "foam", "ripple", "wetmask",
    ];
    if NOT_COLOUR.iter().any(|w| both.contains(w)) || t.ends_with("_m") || t.ends_with("_h") {
        // effects draw with these: prefer soft shapes over noise used to animate them
        let mut score = 1;
        for (word, points) in [("cloud", 4), ("flare", 4), ("beam", 3), ("gradient", 3), ("curve", 2), ("ramp", 2), ("alpha", 2), ("opacity", 2), ("mask", 1)] {
            if both.contains(word) {
                score += points;
            }
        }
        for word in ["rough", "spec", "metal", "_orm", "_rma", "height", "_ao", "noise", "swirl", "caustic", "shockwave", "foam"] {
            if both.contains(word) {
                score -= 4;
            }
        }
        return Some((false, score));
    }
    colour_score(&p, &t).map(|s| (true, s))
}

/// Higher is more likely the colour map, by lower-case parameter and texture name.
fn colour_score(p: &str, t: &str) -> Option<i32> {
    let mut score = 1;
    for (word, points) in [("diffuse", 6), ("albedo", 6), ("basecolor", 6), ("base_color", 6), ("diff", 4), ("color", 3), ("colour", 3), ("tex", 1), ("main", 2)] {
        if p.contains(word) {
            score += points;
        }
        if t.contains(word) {
            score += points / 2;
        }
    }
    if t.ends_with("_d") || t.ends_with("_diff") || t.ends_with("_c") || t.ends_with("_clr") || t.ends_with("_col") {
        score += 4;
    }
    Some(score)
}

/// Texture references in a compiled material resource: arrays (count, then refs) whose every
/// entry is a texture of some kind (2D, cube, render target); the 2D ones are returned.
fn texture_refs(p: &Package, start: usize, end: usize) -> Vec<i32> {
    let in_range = |r: i32| {
        if r > 0 { (r as usize) <= p.exports.len() } else { r < 0 && r.unsigned_abs() as usize <= p.imports.len() }
    };
    let is_texture = |r: i32| in_range(r) && strip(&p.class_of_ref(r)).starts_with("Texture");
    let mut found = Vec::new();
    let mut at = start;
    while at + 8 <= end {
        let n = rd_i32(&p.image, at).unwrap_or(0);
        if (1..=32).contains(&n) && at + 4 + n as usize * 4 <= end {
            let refs: Vec<i32> = (0..n as usize).filter_map(|i| rd_i32(&p.image, at + 4 + i * 4)).collect();
            if refs.iter().all(|&r| is_texture(r)) {
                for r in refs.into_iter().filter(|&r| strip(&p.class_of_ref(r)) == "Texture2D") {
                    if !found.contains(&r) {
                        found.push(r);
                    }
                }
                at += 4 + n as usize * 4;
                continue;
            }
        }
        at += 4;
    }
    found
}

pub struct Resolver<'a> {
    /// The map's packages, then the shared assets it imports from.
    pkgs: &'a [&'a Package],
    cache: HashMap<(usize, i32), Material>,
}

impl<'a> Resolver<'a> {
    pub fn new(pkgs: &'a [&'a Package]) -> Self {
        Self { pkgs, cache: HashMap::new() }
    }

    /// An export reference in package `pi`, following imports by name and class into the
    /// other packages of the map.
    pub fn locate(&self, pi: usize, r: i32, classes: &[&str]) -> Option<(usize, usize)> {
        let p = self.pkgs[pi];
        if r > 0 {
            return Some((pi, r as usize - 1));
        }
        if r == 0 {
            return None;
        }
        let name = p.obj_name(r);
        // shared assets are found by the import's own package, as names repeat across them
        let top = {
            let mut outer = r;
            let mut top = String::new();
            while outer < 0 {
                let Some(i) = p.imports.get((-outer - 1) as usize) else { break };
                top = p.name(i.name);
                outer = i.outer_index;
            }
            top
        };
        let in_top = |q: &Package, e: &Export| {
            let mut outer = e.outer_index;
            let mut last = String::new();
            while outer > 0 {
                let o = &q.exports[outer as usize - 1];
                last = q.name(o.name);
                outer = o.outer_index;
            }
            last.eq_ignore_ascii_case(&top)
        };
        let found = self.pkgs.iter().enumerate().find_map(|(qi, q)| {
            q.exports
                .iter()
                .position(|e| {
                    e.serial_size > 0 && q.name(e.name) == name && classes.contains(&strip(&q.class_of(e))) && in_top(q, e)
                })
                .map(|ei| (qi, ei))
        });
        if found.is_some() {
            return found;
        }
        self.pkgs.iter().enumerate().find_map(|(qi, q)| {
            q.exports
                .iter()
                .position(|e| e.serial_size > 0 && q.name(e.name) == name && classes.contains(&strip(&q.class_of(e))))
                .map(|ei| (qi, ei))
        })
    }

    pub fn material(&mut self, pi: usize, r: i32) -> Material {
        if let Some(m) = self.cache.get(&(pi, r)) {
            return *m;
        }
        let m = self.resolve(pi, r, 0).unwrap_or_default();
        self.cache.insert((pi, r), m);
        m
    }

    fn resolve(&self, pi: usize, r: i32, depth: usize) -> Option<Material> {
        if depth > 6 {
            return None;
        }
        let (qi, ei) = self.locate(pi, r, &["Material", "MaterialInstanceConstant", "MaterialInstance"])?;
        let p = &self.pkgs[qi];
        let e = &p.exports[ei];
        let class = p.class_of(e);
        let (props, _) = p.props(e)?;
        // (score, texture ref) candidates in this package: colour maps, and the masks and
        // gradients effects, fog and sky materials draw with when they have no colour map
        let mut best: Option<(i32, i32)> = None;
        let mut best_mask: Option<(i32, i32)> = None;
        // a texture named like its material (LightCone_Mat, LightCone_Pack) is its main shape
        let own_words: Vec<String> = p
            .name(e.name)
            .to_ascii_lowercase()
            .split('_')
            .filter(|w| w.len() >= 4 && !["material", "inst", "team1", "team2"].contains(w))
            .map(str::to_string)
            .collect();
        let mut consider = |parameter: &str, texture: i32| {
            if texture == 0 {
                return;
            }
            let name = p.obj_name(texture);
            let lower = name.to_ascii_lowercase();
            let kin = if own_words.iter().any(|w| lower.contains(w.as_str())) { 5 } else { 0 };
            match texture_score(parameter, &name) {
                Some((true, score)) if best.is_none_or(|(s, _)| score + kin > s) => best = Some((score + kin, texture)),
                Some((false, score)) if best_mask.is_none_or(|(s, _)| score + kin > s) => best_mask = Some((score + kin, texture)),
                _ => {}
            }
        };
        if strip(&class) == "Material" {
            let mut m = Material::default();
            for x in &props {
                if x.tag_type == "ByteProperty" && x.size == 8 {
                    let value = p.i32_at(x.at).and_then(|i| p.names.get(i as usize)).map(String::as_str).unwrap_or("");
                    match (x.name.as_str(), value) {
                        ("BlendMode", "BLEND_Masked") => m.masked = true,
                        ("BlendMode", "BLEND_Additive") => {
                            m.translucent = true;
                            m.additive = true;
                        }
                        ("BlendMode", "BLEND_Translucent" | "BLEND_Modulate" | "BLEND_AlphaComposite") => m.translucent = true,
                        ("LightingModel", "MLM_Unlit") => m.unlit = true,
                        _ => {}
                    }
                }
            }
            if let Some(list) = props.iter().find(|x| x.name == "Expressions" && x.tag_type == "ArrayProperty") {
                let n = p.i32_at(list.at).unwrap_or(0).max(0) as usize;
                for i in 0..n.min(2048) {
                    let Some(expr) = p.i32_at(list.at + 4 + i * 4).filter(|&r| r > 0) else { continue };
                    let ex = &p.exports[expr as usize - 1];
                    if !p.class_of(ex).starts_with("MaterialExpressionTextureSample") {
                        continue;
                    }
                    let Some((eprops, _)) = p.props(ex) else { continue };
                    let texture = eprops.iter().find(|x| x.name == "Texture").and_then(|x| p.i32_at(x.at)).unwrap_or(0);
                    let parameter = name_prop(p, &eprops, "ParameterName").unwrap_or_default();
                    consider(&parameter, texture);
                }
            }
            // cooking strips most expressions; the compiled material resource after the
            // properties still lists every texture it samples
            if let Some((_, end)) = p.props(e) {
                for t in texture_refs(p, end, e.serial_offset + e.serial_size) {
                    let parameter = String::new();
                    consider(&parameter, t);
                }
            }
            if let Some((_, t)) = best {
                m.texture = self.locate(qi, t, &["Texture2D"]);
            }
            // only glows, beams and sheets are shaped by a mask; a solid surface's masks are
            // its height, roughness and the like
            if m.texture.is_none() && (m.translucent || m.unlit) {
                if let Some((_, t)) = best_mask {
                    m.texture = self.locate(qi, t, &["Texture2D"]);
                    m.mask = m.texture.is_some();
                }
            }
            return Some(m);
        }
        // material instance: its own texture parameters, then its parent's look
        if let Some(list) = props.iter().find(|x| x.name == "TextureParameterValues" && x.tag_type == "ArrayProperty") {
            let n = p.i32_at(list.at).unwrap_or(0).max(0);
            let end = list.at + list.size;
            let mut at = list.at + 4;
            for _ in 0..n.min(256) {
                let Some((entry, next)) = p.props_at(at, end) else { break };
                let parameter = name_prop(p, &entry, "ParameterName").unwrap_or_default();
                let texture = entry.iter().find(|x| x.name == "ParameterValue").and_then(|x| p.i32_at(x.at)).unwrap_or(0);
                consider(&parameter, texture);
                at = next;
            }
        }
        let mut tint: Option<(i32, [f32; 3])> = None;
        let mut light: Option<[f32; 3]> = None;
        if let Some(list) = props.iter().find(|x| x.name == "VectorParameterValues" && x.tag_type == "ArrayProperty") {
            let n = p.i32_at(list.at).unwrap_or(0).max(0);
            let end = list.at + list.size;
            let mut at = list.at + 4;
            for _ in 0..n.min(256) {
                let Some((entry, next)) = p.props_at(at, end) else { break };
                let parameter = name_prop(p, &entry, "ParameterName").unwrap_or_default();
                let value = entry
                    .iter()
                    .find(|x| x.name == "ParameterValue" && x.size == 16)
                    .and_then(|v| match [p.f32_at(v.at), p.f32_at(v.at + 4), p.f32_at(v.at + 8)] {
                        [Some(r), Some(g), Some(b)] if r.is_finite() && g.is_finite() && b.is_finite() => {
                            Some([r.clamp(0.0, 4.0), g.clamp(0.0, 4.0), b.clamp(0.0, 4.0)])
                        }
                        _ => None,
                    });
                if let Some(rgb) = value {
                    let lower = parameter.to_ascii_lowercase();
                    if parameter.eq_ignore_ascii_case("LightColor") {
                        light = Some(rgb);
                    } else if let Some(score) = tint_score(&parameter) {
                        if tint.is_none_or(|(s, _)| score > s) {
                            tint = Some((score, rgb));
                        }
                    } else if ["emiss", "glow"].iter().any(|w| lower.contains(w)) && tint.is_none_or(|(s, _)| s < 1) {
                        // the colour glows, beams and fog sheets are drawn in
                        tint = Some((0, rgb));
                    }
                }
                at = next;
            }
        }
        let parent = props.iter().find(|x| x.name == "Parent").and_then(|x| p.i32_at(x.at)).unwrap_or(0);
        let mut m = self.resolve(qi, parent, depth + 1).unwrap_or_default();
        if let Some((_, rgb)) = tint {
            m.color = Some(rgb);
        }
        if light.is_some() {
            m.light = light;
        }
        // a colour map here wins; a mask only replaces a parent without any texture or with a mask
        if let Some((_, t)) = best {
            if let Some(found) = self.locate(qi, t, &["Texture2D"]) {
                m.texture = Some(found);
                m.mask = false;
            }
        } else if let Some((_, t)) = best_mask {
            if (m.texture.is_none() || m.mask) && (m.translucent || m.unlit) {
                if let Some(found) = self.locate(qi, t, &["Texture2D"]) {
                    m.texture = Some(found);
                    m.mask = true;
                }
            }
        }
        Some(m)
    }
}
