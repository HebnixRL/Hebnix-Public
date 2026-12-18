//! Read-only Rocket League package reader: header, key search, AES (ECB header / CTR chunks),
//! zlib chunks, then the name, import and export tables and tagged properties.
//!
//! A trimmed copy of the read path of Hebnix's `patcher::upk_package::UpkPackage`, with the
//! same key catalog, so the viewer opens every package Hebnix can. Nothing here writes.

use aes::Aes256;
use aes::cipher::{BlockDecrypt, BlockEncrypt, KeyInit, generic_array::GenericArray};
use flate2::read::ZlibDecoder;
use std::io::Read;
use std::path::Path;

const UPK_MAGIC: u32 = 0x9E2A83C1;
const MAX_IMAGE: usize = 512 * 1024 * 1024;
const BLOCK_SIZES: [u32; 6] = [32768, 65536, 131072, 262144, 524288, 1048576];

struct Header {
    file_version: u16,
    licensee_version: u16,
    package_flags: u32,
    nonce: [u8; 12],
    last_block_size: usize,
    total_header_size: usize,
    name_count: usize,
    name_offset: usize,
    export_count: usize,
    export_offset: usize,
    import_count: usize,
    import_offset: usize,
    generation_padding_size: usize,
    chunk_table_offset: usize,
}

#[derive(Clone, Copy, Debug)]
pub struct FName {
    pub index: usize,
    /// -1 for none, else the `_N` suffix.
    pub instance: i32,
}

#[derive(Clone, Debug)]
pub struct Export {
    pub class_index: i32,
    pub outer_index: i32,
    pub name: FName,
    pub serial_size: usize,
    pub serial_offset: usize,
}

#[derive(Clone, Debug)]
pub struct Import {
    pub class_name: FName,
    pub outer_index: i32,
    pub name: FName,
}

#[derive(Clone, Debug)]
pub struct Prop {
    pub name: String,
    pub tag_type: String,
    pub struct_name: String,
    pub size: usize,
    /// Absolute image offset of the value.
    pub at: usize,
    pub bool_value: Option<bool>,
    /// Array index of a static array element.
    pub array_index: i32,
}

pub struct Package {
    pub file_version: u16,
    pub licensee_version: u16,
    pub image: Vec<u8>,
    pub names: Vec<String>,
    pub imports: Vec<Import>,
    pub exports: Vec<Export>,
}

// ---------- byte helpers ----------

pub fn rd_i32(d: &[u8], at: usize) -> Option<i32> {
    Some(i32::from_le_bytes(d.get(at..at + 4)?.try_into().ok()?))
}
pub fn rd_u32(d: &[u8], at: usize) -> Option<u32> {
    rd_i32(d, at).map(|v| v as u32)
}
pub fn rd_f32(d: &[u8], at: usize) -> Option<f32> {
    Some(f32::from_le_bytes(d.get(at..at + 4)?.try_into().ok()?))
}
fn rd_i64(d: &[u8], at: usize) -> Option<i64> {
    Some(i64::from_le_bytes(d.get(at..at + 8)?.try_into().ok()?))
}

struct Cur<'a> {
    d: &'a [u8],
    p: usize,
}
impl<'a> Cur<'a> {
    fn at(d: &'a [u8], p: usize) -> Self {
        Self { d, p }
    }
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self.p.checked_add(n).ok_or("offset overflow")?;
        let s = self.d.get(self.p..end).ok_or("unexpected end of package data")?;
        self.p = end;
        Ok(s)
    }
    fn i32(&mut self) -> Result<i32, String> {
        Ok(i32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> Result<u32, String> {
        Ok(self.i32()? as u32)
    }
    fn u16(&mut self) -> Result<u16, String> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn i64(&mut self) -> Result<i64, String> {
        Ok(i64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn usize(&mut self, what: &str) -> Result<usize, String> {
        usize::try_from(self.i32()?).map_err(|_| format!("negative {what}"))
    }
    fn skip(&mut self, n: usize) -> Result<(), String> {
        self.take(n).map(|_| ())
    }
    fn skip_fstring(&mut self) -> Result<(), String> {
        let len = self.i32()?;
        let n = if len < 0 { (len.unsigned_abs() as usize) * 2 } else { len as usize };
        self.skip(n)
    }
    fn fstring(&mut self) -> Result<String, String> {
        let len = self.i32()?;
        if len == 0 {
            return Ok(String::new());
        }
        if len < 0 {
            let bytes = self.take(len.unsigned_abs() as usize * 2)?;
            let units: Vec<u16> = bytes[..bytes.len().saturating_sub(2)]
                .chunks_exact(2)
                .map(|p| u16::from_le_bytes([p[0], p[1]]))
                .collect();
            return Ok(String::from_utf16_lossy(&units));
        }
        let bytes = self.take(len as usize)?;
        Ok(bytes[..bytes.len() - 1].iter().map(|&b| b as char).collect())
    }
    fn skip_array(&mut self, size: usize) -> Result<(), String> {
        let n = self.usize("array count")?;
        self.skip(n.checked_mul(size).ok_or("array too large")?)
    }
    fn fname(&mut self) -> Result<FName, String> {
        let index = self.usize("name index")?;
        let instance = self.i32()?.wrapping_sub(1);
        Ok(FName { index, instance })
    }
}

// ---------- keys ----------

const DEFAULT_KEY: [u8; 32] = [
    199, 223, 107, 19, 37, 42, 204, 113, 71, 187, 81, 201, 138, 215, 227, 75, 127, 229, 0, 183,
    127, 165, 250, 178, 147, 226, 242, 78, 107, 23, 231, 121,
];

/// Hebnix's UPK key catalog, default key first.
fn keys() -> &'static [[u8; 32]] {
    use base64::Engine as _;
    static KEYS: std::sync::OnceLock<Vec<[u8; 32]>> = std::sync::OnceLock::new();
    KEYS.get_or_init(|| {
        let mut keys = vec![DEFAULT_KEY];
        for line in include_str!("../../hebnix-app/assets/upk_keys.txt").lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Ok(raw) = base64::engine::general_purpose::STANDARD.decode(line) else { continue };
            if let Ok(key) = <[u8; 32]>::try_from(raw.as_slice()) {
                if !keys.contains(&key) {
                    keys.push(key);
                }
            }
        }
        keys
    })
}

fn ecb_decrypt(data: &[u8], key: &[u8; 32]) -> Option<Vec<u8>> {
    if data.len() % 16 != 0 {
        return None;
    }
    let cipher = Aes256::new(GenericArray::from_slice(key));
    let mut out = data.to_vec();
    for block in out.chunks_exact_mut(16) {
        cipher.decrypt_block(GenericArray::from_mut_slice(block));
    }
    Some(out)
}

fn ctr(data: &[u8], key: &[u8; 32], nonce: &[u8; 12]) -> Vec<u8> {
    let cipher = Aes256::new(GenericArray::from_slice(key));
    let mut out = data.to_vec();
    for (i, block) in out.chunks_mut(16).enumerate() {
        let mut ks = GenericArray::default();
        ks[..12].copy_from_slice(nonce);
        ks[12..].copy_from_slice(&(i as u32).to_be_bytes());
        cipher.encrypt_block(&mut ks);
        for (b, m) in block.iter_mut().zip(ks.iter()) {
            *b ^= *m;
        }
    }
    out
}

fn decrypt_header(data: &[u8], key: &[u8; 32], h: &Header) -> Option<Vec<u8>> {
    if h.package_flags & 0x0800 != 0 { Some(ctr(data, key, &h.nonce)) } else { ecb_decrypt(data, key) }
}

fn names_plausible(data: &[u8], count: usize) -> bool {
    let mut p = 0usize;
    for _ in 0..count.min(5) {
        let Some(len) = rd_i32(data, p) else { return false };
        if len <= 0 || len > 512 {
            return false;
        }
        let len = len as usize;
        if p + 4 + len + 8 > data.len() || data[p + 4 + len - 1] != 0 {
            return false;
        }
        p += 4 + len + 8;
    }
    true
}

// ---------- header ----------

fn read_header(raw: &[u8]) -> Result<Header, String> {
    let mut r = Cur::at(raw, 0);
    if r.u32()? != UPK_MAGIC {
        return Err("not an Unreal package".into());
    }
    let file_version = r.u16()?;
    let licensee_version = r.u16()?;
    let total_header_size = r.usize("header size")?;
    r.skip_fstring()?;
    let package_flags = r.u32()?;
    let name_count = r.usize("name count")?;
    let name_offset = r.usize("name offset")?;
    let export_count = r.usize("export count")?;
    let export_offset = r.usize("export offset")?;
    let import_count = r.usize("import count")?;
    let import_offset = r.usize("import offset")?;
    r.skip(4 + 16)?; // depends offset, 4 ints
    r.skip(16)?; // guid
    r.skip_array(12)?; // generations
    r.skip(12)?; // engine, cooker, compression flags
    r.skip_array(16)?;
    r.skip(4)?;
    let strings = r.usize("string count")?;
    if strings > 100_000 {
        return Err("implausible package summary".into());
    }
    for _ in 0..strings {
        r.skip_fstring()?;
    }
    let entries = r.usize("entry count")?;
    if entries > 100_000 {
        return Err("implausible package summary".into());
    }
    for _ in 0..entries {
        r.skip(20)?;
        r.skip_array(4)?;
    }
    let generation_padding_size = r.usize("gap")?;
    let chunk_table_offset = r.usize("chunk table")?;
    let last_block_size = r.usize("last block")?;
    let mut nonce = [0u8; 12];
    if licensee_version >= 33 {
        nonce.copy_from_slice(r.take(12)?);
    }
    if name_count == 0 || export_count == 0 || name_offset >= raw.len() || total_header_size > raw.len() {
        return Err("implausible package header".into());
    }
    Ok(Header {
        file_version,
        licensee_version,
        package_flags,
        nonce,
        last_block_size,
        total_header_size,
        name_count,
        name_offset,
        export_count,
        export_offset,
        import_count,
        import_offset,
        generation_padding_size,
        chunk_table_offset,
    })
}

fn encrypted_header_size(h: &Header) -> Option<usize> {
    if h.package_flags & 0x0800 != 0 {
        return h.total_header_size.checked_sub(h.last_block_size)?.checked_sub(h.name_offset);
    }
    let n = h.total_header_size.checked_sub(h.generation_padding_size)?.checked_sub(h.name_offset)?;
    Some((n + 15) & !15)
}

struct Chunk {
    uncompressed_offset: usize,
    compressed_offset: usize,
    compressed_size: usize,
    nonce: Option<[u8; 12]>,
}

fn parse_chunks(dec: &[u8], h: &Header, raw: &[u8]) -> Result<Vec<Chunk>, String> {
    let wide = h.licensee_version >= 22;
    let os = if wide { 8 } else { 4 };
    let normal = os + 4 + os + 4;
    let off = |at: usize| -> Option<usize> {
        if wide { usize::try_from(rd_i64(dec, at)?).ok() } else { usize::try_from(rd_i32(dec, at)?).ok() }
    };
    let count = rd_i32(dec, h.chunk_table_offset).ok_or("chunk table outside header")?;
    if !(1..1000).contains(&count) {
        return Err(format!("implausible chunk count {count}"));
    }
    let count = count as usize;
    let first = h.chunk_table_offset + 4;
    let mut stride = if h.licensee_version >= 33 { normal + 12 } else { normal };
    if count >= 2 && h.licensee_version < 33 {
        let u0 = off(first);
        let s0 = rd_i32(dec, first + os).map(|v| v as usize);
        if let (Some(u0), Some(s0)) = (u0, s0) {
            if off(first + normal + 12) == Some(u0 + s0) {
                stride = normal + 12;
            }
        }
    }
    if first + count * stride > dec.len() {
        return Err("chunk table outside header".into());
    }
    let mut chunks = Vec::with_capacity(count);
    for i in 0..count {
        let e = first + i * stride;
        let uo = off(e).ok_or("bad chunk")?;
        let co = off(e + os + 4).ok_or("bad chunk")?;
        let cs = rd_i32(dec, e + os + 4 + os).ok_or("bad chunk")? as usize;
        if cs == 0 || co + cs > raw.len() {
            return Err(format!("invalid chunk {i}"));
        }
        if h.package_flags & 0x0800 == 0 && rd_u32(raw, co) != Some(UPK_MAGIC) {
            return Err(format!("invalid chunk {i}"));
        }
        let nonce = (h.licensee_version >= 33).then(|| dec[e + normal..e + normal + 12].try_into().unwrap());
        chunks.push(Chunk { uncompressed_offset: uo, compressed_offset: co, compressed_size: cs, nonce });
    }
    Ok(chunks)
}

pub fn decompress_chunk(d: &[u8], at: usize) -> Result<Vec<u8>, String> {
    let bad = || "corrupt compressed chunk".to_string();
    if rd_u32(d, at) != Some(UPK_MAGIC) {
        return Err(bad());
    }
    let block = rd_u32(d, at + 4).ok_or_else(bad)?;
    let total = rd_u32(d, at + 12).ok_or_else(bad)?;
    if !BLOCK_SIZES.contains(&block) || total == 0 || total as usize > MAX_IMAGE {
        return Err(bad());
    }
    let blocks = total.div_ceil(block) as usize;
    let mut p = at + 16 + blocks * 8;
    let mut out = Vec::with_capacity(total as usize);
    for i in 0..blocks {
        let size = rd_u32(d, at + 16 + i * 8).ok_or_else(bad)? as usize;
        let expected = block.min(total - i as u32 * block) as usize;
        let src = d.get(p..p + size).ok_or_else(bad)?;
        let before = out.len();
        ZlibDecoder::new(src).take(expected as u64 + 1).read_to_end(&mut out).map_err(|_| bad())?;
        if out.len() - before != expected {
            return Err(bad());
        }
        p += size;
    }
    Ok(out)
}

impl Package {
    pub fn load(path: &Path) -> Result<Self, String> {
        let raw = std::fs::read(path).map_err(|e| format!("Could not read {}: {e}", path.display()))?;
        Self::from_bytes(raw)
    }

    pub fn from_bytes(raw: Vec<u8>) -> Result<Self, String> {
        let h = read_header(&raw)?;
        let size = encrypted_header_size(&h).ok_or("invalid header bounds")?;
        let encrypted = raw.get(h.name_offset..h.name_offset + size).ok_or("file too small for header")?;
        let mut selected = None;
        if h.licensee_version < 33 {
            let plain = raw[h.name_offset..h.total_header_size].to_vec();
            if names_plausible(&plain, h.name_count) {
                let chunks = parse_chunks(&plain, &h, &raw).unwrap_or_default();
                selected = Some(([0u8; 32], plain, chunks));
            }
        }
        if selected.is_none() {
            for key in keys() {
                // cheap first-block test before decrypting the whole header
                let Some(first) = encrypted.get(..16).and_then(|b| decrypt_header(b, key, &h)) else { continue };
                let len = rd_i32(&first, 0).unwrap_or(0);
                if !(1..=512).contains(&len) {
                    continue;
                }
                let Some(dec) = decrypt_header(encrypted, key, &h) else { continue };
                if !names_plausible(&dec, h.name_count) {
                    continue;
                }
                if let Ok(chunks) = parse_chunks(&dec, &h, &raw) {
                    selected = Some((*key, dec, chunks));
                    break;
                }
            }
        }
        let (key, dec, chunks) = selected.ok_or("No Hebnix UPK key can decrypt this package")?;

        let mut parts = Vec::with_capacity(chunks.len());
        let mut logical = raw.len();
        for (i, c) in chunks.iter().enumerate() {
            let data = if h.package_flags & 0x0800 != 0 {
                let nonce = c.nonce.ok_or("encrypted chunk without nonce")?;
                let plain = ctr(&raw[c.compressed_offset..c.compressed_offset + c.compressed_size], &key, &nonce);
                decompress_chunk(&plain, 0)
            } else {
                decompress_chunk(&raw, c.compressed_offset)
            }
            .map_err(|e| format!("chunk {i}: {e}"))?;
            logical = logical.max(c.uncompressed_offset + data.len());
            parts.push(data);
        }
        if logical > MAX_IMAGE {
            return Err("package expands beyond 512 MiB".into());
        }
        let mut image = vec![0u8; logical];
        image[..raw.len()].copy_from_slice(&raw);
        drop(raw);
        image[h.name_offset..h.name_offset + dec.len()].copy_from_slice(&dec);
        for (c, data) in chunks.iter().zip(parts) {
            image[c.uncompressed_offset..c.uncompressed_offset + data.len()].copy_from_slice(&data);
        }

        let mut r = Cur::at(&image, h.name_offset);
        let mut names = Vec::with_capacity(h.name_count);
        for _ in 0..h.name_count {
            names.push(r.fstring()?);
            r.skip(8)?;
        }
        let mut r = Cur::at(&image, h.import_offset);
        let mut imports = Vec::with_capacity(h.import_count);
        for _ in 0..h.import_count {
            let _class_package = r.fname()?;
            let class_name = r.fname()?;
            let outer_index = r.i32()?;
            let name = r.fname()?;
            imports.push(Import { class_name, outer_index, name });
        }
        let mut r = Cur::at(&image, h.export_offset);
        let mut exports = Vec::with_capacity(h.export_count);
        for _ in 0..h.export_count {
            let class_index = r.i32()?;
            r.i32()?;
            let outer_index = r.i32()?;
            let name = r.fname()?;
            r.i32()?;
            r.i64()?;
            let serial_size = r.usize("export size")?;
            let serial_offset = if h.licensee_version >= 22 {
                usize::try_from(r.i64()?).map_err(|_| "bad export offset")?
            } else {
                r.usize("export offset")?
            };
            r.i32()?;
            let net = r.usize("net count")?;
            r.skip(net * 4)?;
            r.skip(16)?;
            r.i32()?;
            exports.push(Export { class_index, outer_index, name, serial_size, serial_offset });
        }
        Ok(Self { file_version: h.file_version, licensee_version: h.licensee_version, image, names, imports, exports })
    }

    pub fn name(&self, f: FName) -> String {
        let base = self.names.get(f.index).map(String::as_str).unwrap_or("<invalid>");
        if f.instance < 0 { base.to_string() } else { format!("{base}_{}", f.instance) }
    }

    /// Name of an object reference (positive export, negative import).
    pub fn obj_name(&self, r: i32) -> String {
        if r > 0 {
            self.exports.get(r as usize - 1).map(|e| self.name(e.name)).unwrap_or_default()
        } else if r < 0 {
            self.imports.get((-r) as usize - 1).map(|i| self.name(i.name)).unwrap_or_default()
        } else {
            "None".into()
        }
    }

    pub fn class_of(&self, e: &Export) -> String {
        if e.class_index < 0 {
            self.imports.get((-e.class_index) as usize - 1).map(|i| self.name(i.name)).unwrap_or_default()
        } else if e.class_index > 0 {
            self.exports.get(e.class_index as usize - 1).map(|x| self.name(x.name)).unwrap_or_default()
        } else {
            "Class".into()
        }
    }

    /// Class of any reference: an export's class, or an import's declared class.
    pub fn class_of_ref(&self, r: i32) -> String {
        if r > 0 {
            self.exports.get(r as usize - 1).map(|e| self.class_of(e)).unwrap_or_default()
        } else if r < 0 {
            self.imports.get((-r) as usize - 1).map(|i| self.name(i.class_name)).unwrap_or_default()
        } else {
            String::new()
        }
    }

    pub fn path(&self, mut r: i32) -> String {
        let mut parts = Vec::new();
        for _ in 0..64 {
            if r > 0 {
                let Some(e) = self.exports.get(r as usize - 1) else { break };
                parts.push(self.name(e.name));
                r = e.outer_index;
            } else if r < 0 {
                let Some(i) = self.imports.get((-r) as usize - 1) else { break };
                parts.push(self.name(i.name));
                r = i.outer_index;
            } else {
                break;
            }
        }
        parts.reverse();
        parts.join(".")
    }

    pub fn data(&self, e: &Export) -> &[u8] {
        self.image.get(e.serial_offset..e.serial_offset + e.serial_size).unwrap_or(&[])
    }

    pub fn i32_at(&self, at: usize) -> Option<i32> {
        rd_i32(&self.image, at)
    }
    pub fn f32_at(&self, at: usize) -> Option<f32> {
        rd_f32(&self.image, at)
    }

    /// One tag at `at` (absolute). Ok(None) means the stream's "None" terminator.
    fn tag(&self, at: usize, end: usize) -> Result<(Option<Prop>, usize), ()> {
        let d = self.image.get(..end).ok_or(())?;
        let mut r = Cur::at(d, at);
        let name = r.fname().map_err(|_| ())?;
        let name = self.names.get(name.index).ok_or(())?.clone();
        if name == "None" {
            return Ok((None, r.p));
        }
        let ty = r.fname().map_err(|_| ())?;
        let tag_type = self.names.get(ty.index).ok_or(())?.clone();
        if !tag_type.ends_with("Property") {
            return Err(());
        }
        let size = usize::try_from(r.i32().map_err(|_| ())?).map_err(|_| ())?;
        let array_index = r.i32().map_err(|_| ())?;
        if array_index < 0 {
            return Err(());
        }
        let mut struct_name = String::new();
        let mut bool_value = None;
        match tag_type.as_str() {
            "StructProperty" => {
                let f = r.fname().map_err(|_| ())?;
                struct_name = self.names.get(f.index).ok_or(())?.clone();
            }
            "ByteProperty" if self.file_version >= 633 => {
                r.fname().map_err(|_| ())?;
            }
            "BoolProperty" if self.file_version >= 673 => {
                bool_value = Some(r.take(1).map_err(|_| ())?[0] != 0);
            }
            _ => {}
        }
        let value = r.p;
        if value + size > end {
            return Err(());
        }
        Ok((Some(Prop { name, tag_type, struct_name, size, at: value, bool_value, array_index }), value + size))
    }

    /// The tagged property stream starting at absolute `start`, and where it ends.
    pub fn props_at(&self, start: usize, end: usize) -> Option<(Vec<Prop>, usize)> {
        let mut at = start;
        let mut props = Vec::new();
        for _ in 0..4096 {
            match self.tag(at, end) {
                Ok((None, next)) => return Some((props, next)),
                Ok((Some(p), next)) => {
                    props.push(p);
                    at = next;
                }
                Err(()) => return None,
            }
        }
        None
    }

    /// An export's property stream. Exports start with a net index; actors and components put
    /// a few extra fields first, so the stream is found at the first offset where it parses
    /// all the way to a "None". Returns the properties and the absolute offset after them.
    pub fn props(&self, e: &Export) -> Option<(Vec<Prop>, usize)> {
        let end = e.serial_offset + e.serial_size;
        let limit = e.serial_size.min(96);
        // most objects start their properties 4-byte aligned; actors with a script state frame
        // (whose latent action is a u16) start them 2 bytes off
        for (first, stride) in [(4, 4), (2, 4)] {
            let mut step = first;
            while step + 8 <= limit {
                let start = e.serial_offset + step;
                if let Some((props, next)) = self.props_at(start, end) {
                    // an empty stream must be a plain None (index 0 number 0)
                    if !props.is_empty() || self.i32_at(start + 4) == Some(0) {
                        return Some((props, next));
                    }
                }
                step += stride;
            }
        }
        None
    }
}

/// `Name_123` → `Name`; leaves names without a numeric suffix alone.
pub fn strip(name: &str) -> &str {
    match name.rsplit_once('_') {
        Some((base, n)) if !base.is_empty() && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => base,
        _ => name,
    }
}
