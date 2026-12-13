//! Explicit native image exports, separate from the HUD's AS3 class bindings.
use std::io::{Read, Write};
type R<T> = Result<T, String>;
const PREFIX: &str = "HbxBoostMeter_";
const LAYERS: [&str; 4] = ["Background", "Fill", "FillTintablePortion", "Glow"];
const MAX_SIZE: usize = 256 * 1024 * 1024;

struct Movie {
    plain: Vec<u8>,
    compressed: bool,
    tags: Vec<(u16, usize, usize, usize)>,
}
impl Movie {
    fn read(raw: &[u8]) -> R<Self> {
        if raw.len() < 9 { return Err("Truncated boost HUD movie".into()); }
        let compressed = matches!(&raw[..3], b"CFX" | b"CWS");
        if !compressed && !matches!(&raw[..3], b"GFX" | b"FWS") {
            return Err("Unsupported boost HUD movie encoding".into());
        }
        let size = u32::from_le_bytes(raw[4..8].try_into().unwrap()) as usize;
        if !(9..=MAX_SIZE).contains(&size) { return Err("Invalid boost HUD movie size".into()); }
        let mut plain = raw[..8].to_vec();
        if compressed {
            flate2::read::ZlibDecoder::new(&raw[8..]).take(MAX_SIZE as u64)
                .read_to_end(&mut plain).map_err(|e| e.to_string())?;
        } else { plain.extend_from_slice(&raw[8..]); }
        if plain.len() != size { return Err("Boost HUD movie size mismatch".into()); }
        let mut at = 8 + (5 + 4 * (plain[8] >> 3) as usize).div_ceil(8) + 4;
        let mut tags = Vec::new();
        while at < plain.len() {
            let start = at;
            let header = u16::from_le_bytes(plain.get(at..at + 2).ok_or("Truncated HUD tag")?.try_into().unwrap());
            at += 2;
            let size = if header & 63 == 63 {
                let size = u32::from_le_bytes(plain.get(at..at + 4).ok_or("Truncated HUD tag size")?.try_into().unwrap()) as usize;
                at += 4; size
            } else { (header & 63) as usize };
            let end = at.checked_add(size).filter(|end| *end <= plain.len()).ok_or("Invalid HUD tag size")?;
            tags.push((header >> 6, start, at, end));
            at = end;
            if header >> 6 == 0 { break; }
        }
        Ok(Self { plain, compressed, tags })
    }
    fn bindings(&self) -> R<Vec<u8>> {
        let mut ids = std::collections::BTreeMap::new();
        for &(kind, _, start, end) in &self.tags {
            if kind != 1009 { continue; }
            let data = &self.plain[start..end];
            let Some(&len) = data.get(10) else { return Err("Truncated external HUD image".into()); };
            let name = data.get(11..11 + len as usize).ok_or("Invalid external HUD image name")?;
            for layer in LAYERS {
                if name == format!("BoostMeter_{layer}").as_bytes() {
                    let id = u32::from_le_bytes(data[..4].try_into().unwrap());
                    let id = u16::try_from(id).map_err(|_| "Boost image cannot be exported as a SWF character")?;
                    if ids.insert(layer, id).is_some() { return Err("Duplicate boost image in HUD".into()); }
                }
            }
        }
        let mut data = (LAYERS.len() as u16).to_le_bytes().to_vec();
        for layer in LAYERS {
            let id = ids.get(layer).ok_or_else(|| format!("Missing boost HUD image {layer}"))?;
            data.extend_from_slice(&id.to_le_bytes());
            data.extend_from_slice(format!("{PREFIX}{layer}").as_bytes());
            data.push(0);
        }
        Ok(data)
    }
    fn owned(&self, expected: &[u8]) -> R<Option<(usize, usize)>> {
        let mut owned = None;
        for &(kind, start, data, end) in &self.tags {
            if kind != 56 { continue; }
            let bytes = &self.plain[data..end];
            if !bytes.windows(PREFIX.len()).any(|s| s == PREFIX.as_bytes()) { continue; }
            if bytes != expected || owned.is_some() { return Err("Boost HUD image exports were changed outside Hebnix".into()); }
            owned = Some((start, end));
        }
        Ok(owned)
    }
    fn encode(&self, mut plain: Vec<u8>) -> R<Vec<u8>> {
        let size = u32::try_from(plain.len()).map_err(|_| "Boost HUD movie too large")?;
        plain[4..8].copy_from_slice(&size.to_le_bytes());
        if !self.compressed { return Ok(plain); }
        let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        encoder.write_all(&plain[8..]).map_err(|e| e.to_string())?;
        let mut result = plain[..8].to_vec();
        result.extend(encoder.finish().map_err(|e| e.to_string())?);
        Ok(result)
    }
}

pub(super) fn enabled(raw: &[u8]) -> R<bool> {
    let movie = Movie::read(raw)?;
    Ok(movie.owned(&movie.bindings()?)?.is_some())
}

/// Own one exact ExportAssets tag. All other tags, including SymbolClass and
/// other features' exports, remain byte-for-byte intact in the plain movie.
pub(super) fn apply(raw: &[u8], enabled: bool) -> R<Vec<u8>> {
    let movie = Movie::read(raw)?;
    let bindings = movie.bindings()?;
    let owned = movie.owned(&bindings)?;
    if owned.is_some() == enabled { return Ok(raw.to_vec()); }
    let mut plain = movie.plain.clone();
    if let Some((start, end)) = owned {
        plain.drain(start..end);
    } else {
        let at = movie.tags.iter().find(|(kind, _, _, _)| *kind == 1)
            .map(|(_, start, _, _)| *start).ok_or("HUD movie has no first frame")?;
        let mut tag = ((56u16 << 6) | 63).to_le_bytes().to_vec();
        tag.extend_from_slice(&(bindings.len() as u32).to_le_bytes());
        tag.extend(bindings);
        plain.splice(at..at, tag);
    }
    movie.encode(plain)
}
