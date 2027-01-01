use aes::Aes256;
use aes::cipher::{BlockDecrypt, BlockEncrypt, KeyInit, generic_array::GenericArray};
use std::collections::{HashMap, HashSet};
use std::path::Path;

use crate::patch_core::upk;

const UPK_MAGIC: u32 = 0x9E2A83C1;
const MAX_LOGICAL_SIZE: usize = upk::MAX_CHUNK_SIZE as usize;

#[derive(Clone, Debug)]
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

#[derive(Clone, Debug)]
struct Chunk {
    uncompressed_offset: usize,
    uncompressed_size: usize,
    compressed_offset: usize,
    physical_size: usize,
    block_size: usize,
    table_entry_offset: usize,
    nonce: Option<[u8; 12]>,
}

#[derive(Clone, Copy, Debug)]
pub struct FName {
    pub name_index: usize,
    pub instance: i32,
}

#[derive(Clone, Debug)]
pub struct ExportEntry {
    #[allow(dead_code)]
    pub table_index: usize,
    #[allow(dead_code)]
    pub entry_offset: usize,
    pub class_index: i32,
    pub outer_index: i32,
    pub object_name: FName,
    pub serial_size: usize,
    pub serial_offset: usize,
}

#[derive(Clone, Debug)]
struct ImportEntry {
    entry_offset: usize,
    class_package: FName,
    class_name: FName,
    outer_index: i32,
    object_name: FName,
}

#[derive(Clone, Debug)]
pub struct Prop {
    pub name: String,
    pub tag_type: String,
    #[allow(dead_code)]
    pub struct_name: String,
    pub size: usize,
    #[allow(dead_code)]
    pub tag_offset: usize,
    pub value_offset: usize,
    pub bool_value: Option<bool>,
}

pub struct UpkPackage {
    raw: Vec<u8>,
    header: Header,
    key: [u8; 32],
    /// Catalog line of `key` (0 is the built-in default). None for a plain, unencrypted header.
    key_id: Option<usize>,
    encrypted_header_size: usize,
    decrypted_header: Vec<u8>,
    chunks: Vec<Chunk>,
    pub image: Vec<u8>,
    pub names: Vec<String>,
    imports: Vec<ImportEntry>,
    pub exports: Vec<ExportEntry>,
    modified_chunks: HashSet<usize>,
    header_dirty: bool,
    raw_dirty: bool,
    // Original slot capacities survive the restore-then-repatch staging pass.
    // Only pointer-free title movies opt into this; bulk-data relocations keep
    // their existing append/rebase behavior.
    title_capacities: HashMap<usize, (usize, usize)>,
    /// `find_object`'s index: objects by the last part of their path. Only a
    /// hint, since names and exports are public: a hit is checked against the
    /// real path, and a miss scans every object.
    lookup: std::sync::Mutex<Option<Lookup>>,
}

struct Lookup {
    /// names, exports and imports counts when it was built
    shape: (usize, usize, usize),
    by_last_part: HashMap<String, Vec<i32>>,
}

struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}
impl<'a> Cursor<'a> {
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
        let out = self
            .data
            .get(self.pos..end)
            .ok_or("Unexpected end of UPK data")?;
        self.pos = end;
        Ok(out)
    }
    fn skip(&mut self, len: usize) -> Result<(), String> {
        self.take(len).map(|_| ())
    }
    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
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
            self.skip(
                usize::try_from(-len)
                    .map_err(|_| "Invalid FString")?
                    .checked_mul(2)
                    .ok_or("FString too large")?,
            )
        } else {
            self.skip(usize::try_from(len).map_err(|_| "Invalid FString")?)
        }
    }
    fn fstring(&mut self) -> Result<String, String> {
        let len = self.i32()?;
        if len == 0 {
            return Ok(String::new());
        }
        if len < 0 {
            let units = usize::try_from(-len).map_err(|_| "Invalid FString")?;
            let bytes = self.take(units.checked_mul(2).ok_or("FString too large")?)?;
            if bytes.len() < 2 {
                return Err("Invalid UTF-16 FString".into());
            }
            let utf16: Vec<u16> = bytes[..bytes.len() - 2]
                .chunks_exact(2)
                .map(|p| u16::from_le_bytes(p.try_into().unwrap()))
                .collect();
            return String::from_utf16(&utf16).map_err(|_| "Invalid UTF-16 FString".into());
        }
        let bytes = self.take(usize::try_from(len).map_err(|_| "Invalid FString")?)?;
        if bytes.last() != Some(&0) {
            return Err("UPK FString is not null terminated".into());
        }
        Ok(bytes[..bytes.len() - 1]
            .iter()
            .map(|b| char::from(*b))
            .collect())
    }
    fn skip_array(&mut self, size: usize) -> Result<(), String> {
        let count = non_negative(self.i32()?, "array count")?;
        self.skip(count.checked_mul(size).ok_or("Array too large")?)
    }
}

fn non_negative(value: i32, name: &str) -> Result<usize, String> {
    usize::try_from(value).map_err(|_| format!("Invalid negative {name}: {value}"))
}
fn non_negative_i64(value: i64, name: &str) -> Result<usize, String> {
    usize::try_from(value).map_err(|_| format!("Invalid negative or oversized {name}: {value}"))
}
fn renamed_name_table(
    header: &[u8],
    count: usize,
    replacements: &[(usize, String)],
) -> Result<(Vec<u8>, usize), String> {
    let mut edits = HashMap::new();
    for (index, name) in replacements {
        if *index >= count
            || name.is_empty()
            || !name.is_ascii()
            || name.as_bytes().contains(&0)
            || edits.insert(*index, name).is_some()
        {
            return Err("Invalid or duplicate name-table edit".into());
        }
    }
    let mut reader = Cursor::new(header);
    let mut table = Vec::new();
    for index in 0..count {
        let start = reader.pos;
        let length = reader.i32()?;
        let stored = if length > 0 {
            length as usize
        } else if length < 0 {
            length.checked_neg().ok_or("Name size overflow")? as usize * 2
        } else {
            return Err("Empty serialized name".into());
        };
        let value = reader.take(stored)?;
        let flags = reader.take(8)?;
        if let Some(name) = edits.get(&index) {
            if length <= 0 || value.last() != Some(&0) {
                return Err("Edited names must use ASCII framing".into());
            }
            let new_length = i32::try_from(name.len() + 1).map_err(|_| "Name too large")?;
            table.extend(new_length.to_le_bytes());
            table.extend(name.as_bytes());
            table.push(0);
            table.extend(flags);
        } else {
            table.extend(&header[start..reader.pos]);
        }
    }
    if table.len() != reader.pos {
        return Err("Combined name-table size must remain unchanged".into());
    }
    Ok((table, reader.pos))
}

pub fn read_i32(data: &[u8], offset: usize) -> Result<i32, String> {
    Ok(i32::from_le_bytes(
        data.get(offset..offset + 4)
            .ok_or_else(|| format!("UPK field at {offset} is out of bounds"))?
            .try_into()
            .unwrap(),
    ))
}
fn read_i64(data: &[u8], offset: usize) -> Result<i64, String> {
    Ok(i64::from_le_bytes(
        data.get(offset..offset + 8)
            .ok_or_else(|| format!("UPK field at {offset} is out of bounds"))?
            .try_into()
            .unwrap(),
    ))
}
fn write_i32(data: &mut [u8], offset: usize, value: i32) -> Result<(), String> {
    data.get_mut(offset..offset + 4)
        .ok_or_else(|| format!("UPK field at {offset} is out of bounds"))?
        .copy_from_slice(&value.to_le_bytes());
    Ok(())
}
fn write_i64(data: &mut [u8], offset: usize, value: i64) -> Result<(), String> {
    data.get_mut(offset..offset + 8)
        .ok_or_else(|| format!("UPK field at {offset} is out of bounds"))?
        .copy_from_slice(&value.to_le_bytes());
    Ok(())
}

fn write_fname_bytes(data: &mut [u8], offset: usize, name_index: usize) -> Result<(), String> {
    let name_index = i32::try_from(name_index).map_err(|_| "Name index is too large")?;
    write_i32(data, offset, name_index)?;
    // Serialized FName number zero means the base name without an instance suffix.
    write_i32(data, offset + 4, 0)
}

fn read_header(raw: &[u8]) -> Result<Header, String> {
    let mut r = Cursor::new(raw);
    if r.u32()? != UPK_MAGIC {
        return Err("Invalid UPK signature".into());
    }
    let file_version = r.u16()?;
    let licensee_version = r.u16()?;
    let total_header_size = non_negative(r.i32()?, "total header size")?;
    r.skip_fstring()?;
    let package_flags = r.u32()?;
    let name_count = non_negative(r.i32()?, "name count")?;
    let name_offset = non_negative(r.i32()?, "name offset")?;
    let export_count = non_negative(r.i32()?, "export count")?;
    let export_offset = non_negative(r.i32()?, "export offset")?;
    let import_count = non_negative(r.i32()?, "import count")?;
    let import_offset = non_negative(r.i32()?, "import offset")?;
    r.i32()?;
    for _ in 0..4 {
        r.i32()?;
    }
    r.skip(16)?;
    r.skip_array(12)?;
    r.u32()?;
    r.u32()?;
    r.u32()?;
    r.skip_array(16)?;
    r.i32()?;
    let strings = non_negative(r.i32()?, "summary string count")?;
    if strings > 100_000 {
        return Err("UPK summary has too many strings".into());
    }
    for _ in 0..strings {
        r.skip_fstring()?;
    }
    let entries = non_negative(r.i32()?, "summary entry count")?;
    if entries > 100_000 {
        return Err("UPK summary has too many entries".into());
    }
    for _ in 0..entries {
        r.skip(20)?;
        r.skip_array(4)?;
    }
    let generation_padding_size = non_negative(r.i32()?, "header gap size")?;
    let chunk_table_offset = non_negative(r.i32()?, "chunk table offset")?;
    let last_block_size = non_negative(r.i32()?, "last block size")?;
    let mut nonce = [0u8; 12];
    if licensee_version >= 33 {
        nonce.copy_from_slice(r.take(12)?);
    }
    if name_count == 0
        || name_count > 1_000_000
        || export_count == 0
        || export_count > 1_000_000
        || name_offset >= raw.len()
        || total_header_size > raw.len()
    {
        return Err("Implausible UPK header".into());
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

fn check_key_id(written: Option<usize>, original: Option<usize>) -> Result<(), String> {
    if written == original {
        return Ok(());
    }
    Err(format!(
        "The package header is encrypted with UPK key {written:?} but the original file uses {original:?}. The game cannot read it, so it was not installed."
    ))
}

fn encrypted_header_size(h: &Header) -> Result<usize, String> {
    if h.package_flags & 0x0800 != 0 {
        return h
            .total_header_size
            .checked_sub(h.last_block_size)
            .and_then(|x| x.checked_sub(h.name_offset))
            .ok_or_else(|| "Invalid encrypted header bounds".into());
    }
    let n = h
        .total_header_size
        .checked_sub(h.generation_padding_size)
        .and_then(|x| x.checked_sub(h.name_offset))
        .ok_or("Invalid encrypted header bounds")?;
    Ok(n.checked_add(15).ok_or("Encrypted header too large")? & !15)
}
fn crypt(data: &[u8], key: &[u8; 32], encrypt: bool) -> Result<Vec<u8>, String> {
    if data.len() % 16 != 0 {
        return Err("AES data is not block aligned".into());
    }
    let cipher = Aes256::new(GenericArray::from_slice(key));
    let mut output = data.to_vec();
    for block in output.chunks_exact_mut(16) {
        if encrypt {
            cipher.encrypt_block(GenericArray::from_mut_slice(block));
        } else {
            cipher.decrypt_block(GenericArray::from_mut_slice(block));
        }
    }
    Ok(output)
}
/// Whether `key` turns the header's first block into the start of a name entry: a length
/// `validate_names` accepts, then no control bytes. A cheap test before the full decryption;
/// a wrong key passes it about once in billions of tries.
fn first_name_plausible(encrypted: &[u8], key: &[u8; 32], header: &Header) -> bool {
    let Some(block) = encrypted.get(..16) else {
        // too short to test; leave it to the full check
        return true;
    };
    let Ok(plain) = crypt_header(block, key, false, header) else {
        return true;
    };
    let len = i32::from_le_bytes([plain[0], plain[1], plain[2], plain[3]]);
    if len <= 0 || len > 512 {
        return false;
    }
    // the name's characters before its terminating zero
    let chars = (len as usize - 1).min(12);
    plain[4..4 + chars].iter().all(|&byte| byte >= 0x20)
}

fn validate_names(data: &[u8], count: usize) -> bool {
    let mut r = Cursor::new(data);
    for _ in 0..count.min(5) {
        let start = r.pos;
        let Ok(len) = r.i32() else { return false };
        if len <= 0 || len > 512 {
            return false;
        }
        let len = len as usize;
        if r.pos
            .checked_add(len + 8)
            .is_none_or(|end| end > data.len())
            || data[r.pos + len - 1] != 0
        {
            return false;
        }
        r.pos = start + 4 + len + 8;
    }
    true
}
fn read_chunk_offset(data: &[u8], offset: usize, i64_offsets: bool) -> Result<usize, String> {
    if i64_offsets {
        non_negative_i64(read_i64(data, offset)?, "chunk offset")
    } else {
        non_negative(read_i32(data, offset)?, "chunk offset")
    }
}
pub fn crypt_ctr(data: &[u8], key: &[u8; 32], nonce: &[u8; 12]) -> Result<Vec<u8>, String> {
    let cipher = Aes256::new(GenericArray::from_slice(key));
    let mut output = data.to_vec();
    for (index, block) in output.chunks_mut(16).enumerate() {
        let counter = u32::try_from(index).map_err(|_| "AES-CTR counter overflow")?;
        let mut input = GenericArray::default();
        input[..12].copy_from_slice(nonce);
        input[12..].copy_from_slice(&counter.to_be_bytes());
        cipher.encrypt_block(&mut input);
        for (byte, mask) in block.iter_mut().zip(input.iter()) {
            *byte ^= *mask;
        }
    }
    Ok(output)
}

fn crypt_header(
    data: &[u8],
    key: &[u8; 32],
    encrypt: bool,
    header: &Header,
) -> Result<Vec<u8>, String> {
    if header.package_flags & 0x0800 != 0 {
        crypt_ctr(data, key, &header.nonce)
    } else {
        crypt(data, key, encrypt)
    }
}

fn parse_chunks(decrypted: &[u8], h: &Header, raw: &[u8]) -> Result<Vec<Chunk>, String> {
    let wide = h.licensee_version >= 22;
    let os = if wide { 8 } else { 4 };
    let normal_stride = os + 4 + os + 4;
    let count = non_negative(read_i32(decrypted, h.chunk_table_offset)?, "chunk count")?;
    if count == 0 || count >= 1000 {
        return Err(format!("Implausible compressed chunk count: {count}"));
    }
    let first = h.chunk_table_offset + 4;
    let mut stride = if h.licensee_version >= 33 {
        normal_stride + 12
    } else {
        normal_stride
    };
    if count >= 2 && h.licensee_version < 33 {
        let u0 = read_chunk_offset(decrypted, first, wide)?;
        let s0 = non_negative(read_i32(decrypted, first + os)?, "chunk size")?;
        if read_chunk_offset(decrypted, first + normal_stride + 12, wide).ok() == Some(u0 + s0) {
            stride = normal_stride + 12;
        }
    }
    if first
        .checked_add(count.checked_mul(stride).ok_or("Chunk table too large")?)
        .is_none_or(|x| x > decrypted.len())
    {
        return Err("Chunk table outside header".into());
    }
    let mut chunks = Vec::with_capacity(count);
    for index in 0..count {
        let entry = first + index * stride;
        let uo = read_chunk_offset(decrypted, entry, wide)?;
        let us = non_negative(read_i32(decrypted, entry + os)?, "chunk size")?;
        let co = read_chunk_offset(decrypted, entry + os + 4, wide)?;
        let cs = non_negative(read_i32(decrypted, entry + os + 4 + os)?, "compressed size")?;
        if us == 0
            || cs == 0
            || co.checked_add(cs).is_none_or(|e| e > raw.len())
            || (h.package_flags & 0x0800 == 0 && read_i32(raw, co).unwrap_or(0) as u32 != UPK_MAGIC)
        {
            return Err(format!("Invalid compressed chunk {index}"));
        }
        let nonce = if h.licensee_version >= 33 {
            Some(
                decrypted[entry + normal_stride..entry + normal_stride + 12]
                    .try_into()
                    .unwrap(),
            )
        } else {
            None
        };
        chunks.push(Chunk {
            uncompressed_offset: uo,
            uncompressed_size: us,
            compressed_offset: co,
            physical_size: if h.package_flags & 0x0800 != 0 { cs } else { 0 },
            block_size: 0,
            table_entry_offset: entry,
            nonce,
        });
    }
    Ok(chunks)
}

fn read_fname(r: &mut Cursor<'_>, version: u16) -> Result<FName, String> {
    let name_index = non_negative(r.i32()?, "name index")?;
    let instance = if version >= 343 {
        r.i32()?.wrapping_sub(1)
    } else {
        -1
    };
    Ok(FName {
        name_index,
        instance,
    })
}

/// The names of a package's top-level exports, read from its header alone: no chunk is
/// decompressed, so this is cheap enough to run over every package in the game folder.
/// `raw` needs only the file's first `total_header_size` bytes (plus one AES block).
pub fn top_level_export_names(raw: &[u8]) -> Result<Vec<String>, String> {
    let header = read_header(raw)?;
    let size = encrypted_header_size(&header)?;
    let encrypted = raw
        .get(header.name_offset..header.name_offset + size)
        .ok_or("File too small for encrypted header")?;
    let mut decrypted = None;
    if header.licensee_version < 33 {
        let plain = &raw[header.name_offset..header.total_header_size];
        if validate_names(plain, header.name_count) {
            decrypted = Some(plain.to_vec());
        }
    }
    if decrypted.is_none() {
        for (_, key) in crate::upk_keys::embedded()? {
            if !first_name_plausible(encrypted, &key, &header) {
                continue;
            }
            let Ok(plain) = crypt_header(encrypted, &key, false, &header) else {
                continue;
            };
            if validate_names(&plain, header.name_count) {
                decrypted = Some(plain);
                break;
            }
        }
    }
    let decrypted = decrypted.ok_or("No embedded key can decrypt this UPK")?;
    let mut image = raw[..raw.len().min((header.name_offset + decrypted.len()).max(header.total_header_size))].to_vec();
    image[header.name_offset..header.name_offset + decrypted.len()].copy_from_slice(&decrypted);
    let mut r = Cursor::at(&image, header.name_offset)?;
    let mut names = Vec::with_capacity(header.name_count);
    for _ in 0..header.name_count {
        names.push(r.fstring()?);
        r.skip(8)?;
    }
    let mut r = Cursor::at(&image, header.export_offset)?;
    let mut top = Vec::new();
    for _ in 0..header.export_count {
        r.i32()?;
        r.i32()?;
        let outer_index = r.i32()?;
        let object_name = read_fname(&mut r, header.file_version)?;
        r.i32()?;
        r.i64()?;
        r.i32()?;
        if header.licensee_version >= 22 {
            r.i64()?;
        } else {
            r.i32()?;
        }
        r.i32()?;
        let net = non_negative(r.i32()?, "net object count")?;
        r.skip(net.checked_mul(4).ok_or("Export too large")?)?;
        r.skip(16)?;
        r.i32()?;
        // an instance number makes it `name_N`, never a package name
        if outer_index == 0 && object_name.instance < 0 {
            if let Some(name) = names.get(object_name.name_index) {
                top.push(name.clone());
            }
        }
    }
    Ok(top)
}

/// The name table of a package with a plain (unencrypted) header, without
/// decompressing its chunks. None for encrypted or unreadable packages.
pub fn plain_names(path: &Path) -> Option<Vec<String>> {
    let raw = std::fs::read(path).ok()?;
    let header = read_header(&raw).ok()?;
    if header.licensee_version >= 33 {
        return None;
    }
    let dec = raw.get(header.name_offset..header.total_header_size)?;
    if !validate_names(dec, header.name_count) {
        return None;
    }
    let mut r = Cursor::new(dec);
    let mut names = Vec::with_capacity(header.name_count);
    for _ in 0..header.name_count {
        names.push(r.fstring().ok()?);
        r.skip(8).ok()?;
    }
    Some(names)
}

impl UpkPackage {
    pub fn load(path: &Path) -> Result<Self, String> {
        // TAGame.upk takes ~430 MB while it loads (file, chunks, image). The startup status
        // checks each load it on their own thread, which peaked at 3 GB, so one loads at a time.
        static LOAD_GATE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _gate = LOAD_GATE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let raw =
            std::fs::read(path).map_err(|e| format!("Could not read {}: {e}", path.display()))?;
        Self::from_bytes(raw)
    }

    pub fn from_bytes(raw: Vec<u8>) -> Result<Self, String> {
        Self::from_bytes_with_key(raw, None)
    }

    /// Like `from_bytes`, but with `Some(id)` only that catalog key may decrypt the header,
    /// as the game does. A plain header has no key, so it fails any `Some`.
    pub fn from_bytes_with_key(raw: Vec<u8>, only: Option<usize>) -> Result<Self, String> {
        let header = read_header(&raw)?;
        let encrypted_header_size = encrypted_header_size(&header)?;
        let encrypted = raw
            .get(header.name_offset..header.name_offset + encrypted_header_size)
            .ok_or("File too small for encrypted header")?;
        let mut selected = None;
        if header.licensee_version < 33 && only.is_none() {
            let dec = raw[header.name_offset..header.total_header_size].to_vec();
            if validate_names(&dec, header.name_count) {
                let chunks = parse_chunks(&dec, &header, &raw).unwrap_or_default();
                selected = Some(([0u8; 32], None, dec, chunks));
            }
        }
        // Older cooked packages can also have AES-encrypted headers.
        // Plain custom packages are accepted above; fall back to keys if needed.
        if selected.is_none() {
            for (id, key) in crate::upk_keys::embedded()? {
                if only.is_some_and(|only| only != id) {
                    continue;
                }
                // Most keys are wrong: rule them out on the first block before decrypting
                // the whole header with them.
                if !first_name_plausible(encrypted, &key, &header) {
                    continue;
                }
                let Ok(dec) = crypt_header(encrypted, &key, false, &header) else {
                    continue;
                };
                if !validate_names(&dec, header.name_count) {
                    continue;
                }
                if let Ok(chunks) = parse_chunks(&dec, &header, &raw) {
                    selected = Some((key, Some(id), dec, chunks));
                    break;
                }
            }
        }
        let (key, key_id, decrypted_header, mut chunks) =
            selected.ok_or("No embedded key can decrypt this UPK")?;
        let mut decompressed = Vec::with_capacity(chunks.len());
        let mut logical_size = raw.len();
        for (i, chunk) in chunks.iter_mut().enumerate() {
            let (data, block_size, physical_size) = if header.package_flags & 0x0800 != 0 {
                let nonce = chunk.nonce.ok_or("Encrypted chunk has no nonce")?;
                let encrypted = raw
                    .get(chunk.compressed_offset..chunk.compressed_offset + chunk.physical_size)
                    .ok_or("Encrypted chunk outside file")?;
                let decrypted = crypt_ctr(encrypted, &key, &nonce)?;
                let (data, block_size, _) = upk::decomp_chunk_at(&decrypted, 0)
                    .map_err(|e| format!("Failed to decompress UPK chunk {i}: {e:?}"))?;
                (data, block_size, chunk.physical_size)
            } else {
                let (data, block_size, end) =
                    upk::decomp_chunk_at(&raw, chunk.compressed_offset)
                        .map_err(|e| format!("Failed to decompress UPK chunk {i}: {e:?}"))?;
                (
                    data,
                    block_size,
                    end.checked_sub(chunk.compressed_offset)
                        .ok_or("Chunk boundary underflow")?,
                )
            };
            chunk.physical_size = physical_size;
            chunk.block_size = block_size as usize;
            logical_size = logical_size.max(
                chunk
                    .uncompressed_offset
                    .checked_add(data.len())
                    .ok_or("Logical size overflow")?,
            );
            decompressed.push(data);
        }
        if logical_size > MAX_LOGICAL_SIZE {
            return Err("UPK expands beyond the 512 MiB safety limit".into());
        }
        let mut image = vec![0u8; logical_size];
        image[..raw.len()].copy_from_slice(&raw);
        image[header.name_offset..header.name_offset + decrypted_header.len()]
            .copy_from_slice(&decrypted_header);
        for (chunk, data) in chunks.iter().zip(decompressed) {
            image[chunk.uncompressed_offset..chunk.uncompressed_offset + data.len()]
                .copy_from_slice(&data);
        }
        let mut r = Cursor::at(&image, header.name_offset)?;
        let mut names = Vec::with_capacity(header.name_count);
        for _ in 0..header.name_count {
            names.push(r.fstring()?);
            r.skip(8)?;
        }
        let mut r = Cursor::at(&image, header.import_offset)?;
        let mut imports = Vec::with_capacity(header.import_count);
        for _ in 0..header.import_count {
            let entry_offset = r.pos;
            let class_package = read_fname(&mut r, header.file_version)?;
            let class_name = read_fname(&mut r, header.file_version)?;
            let outer_index = r.i32()?;
            imports.push(ImportEntry {
                entry_offset,
                class_package,
                class_name,
                outer_index,
                object_name: read_fname(&mut r, header.file_version)?,
            });
        }
        let mut r = Cursor::at(&image, header.export_offset)?;
        let mut exports = Vec::with_capacity(header.export_count);
        for table_index in 0..header.export_count {
            let entry_offset = r.pos;
            let class_index = r.i32()?;
            r.i32()?;
            let outer_index = r.i32()?;
            let object_name = read_fname(&mut r, header.file_version)?;
            r.i32()?;
            r.i64()?;
            let serial_size = non_negative(r.i32()?, "export size")?;
            let serial_offset = if header.licensee_version >= 22 {
                non_negative_i64(r.i64()?, "export offset")?
            } else {
                non_negative(r.i32()?, "export offset")?
            };
            r.i32()?;
            let net = non_negative(r.i32()?, "net object count")?;
            r.skip(net.checked_mul(4).ok_or("Export too large")?)?;
            r.skip(16)?;
            r.i32()?;
            exports.push(ExportEntry {
                table_index,
                entry_offset,
                class_index,
                outer_index,
                object_name,
                serial_size,
                serial_offset,
            });
        }
        Ok(Self {
            raw,
            header,
            key,
            key_id,
            encrypted_header_size,
            decrypted_header,
            chunks,
            image,
            names,
            imports,
            exports,
            modified_chunks: HashSet::new(),
            header_dirty: false,
            raw_dirty: false,
            title_capacities: HashMap::new(),
            lookup: Default::default(),
        })
    }

    pub fn key_id(&self) -> Option<usize> {
        self.key_id
    }

    /// Re-encrypts the header with catalog key `id`. Only header-only encryption can change
    /// key; with encrypted chunks (flag 0x0800) every chunk would need re-encrypting too.
    pub fn set_key_id(&mut self, id: usize) -> Result<(), String> {
        if self.key_id == Some(id) {
            return Ok(());
        }
        if self.key_id.is_none() || self.header.package_flags & 0x0800 != 0 {
            return Err(format!(
                "This package cannot be re-keyed from {:?} to key {id}.",
                self.key_id
            ));
        }
        let (_, key) = crate::upk_keys::embedded()?
            .into_iter()
            .find(|(line, _)| *line == id)
            .ok_or_else(|| format!("UPK key {id} is not in the key catalog."))?;
        self.key = key;
        self.key_id = Some(id);
        self.header_dirty = true;
        Ok(())
    }

    /// Offset of the 16-byte package GUID in the plaintext summary, after the folder-name string
    /// and the flag, count and offset fields. Servers compare it with the client's copy.
    fn guid_offset(raw: &[u8]) -> Result<usize, String> {
        let len = read_i32(raw, 12)?;
        let bytes = if len < 0 { len.unsigned_abs() as usize * 2 } else { len as usize };
        Ok(12 + 4 + bytes + 4 + 24 + 4 + 16)
    }

    pub fn guid(&self) -> Result<[u8; 16], String> {
        let at = Self::guid_offset(&self.raw)?;
        self.raw
            .get(at..at + 16)
            .map(|b| b.try_into().unwrap())
            .ok_or_else(|| "UPK GUID is out of bounds".to_string())
    }

    /// Overwrites the package GUID, so a stand-in package passes the server's version check
    /// as the file it replaces.
    pub fn set_guid(&mut self, guid: [u8; 16]) -> Result<(), String> {
        let at = Self::guid_offset(&self.raw)?;
        self.raw
            .get_mut(at..at + 16)
            .ok_or("UPK GUID is out of bounds")?
            .copy_from_slice(&guid);
        if self.chunks.is_empty() {
            self.image
                .get_mut(at..at + 16)
                .ok_or("UPK GUID is out of bounds")?
                .copy_from_slice(&guid);
            self.raw_dirty = true;
        }
        Ok(())
    }

    /// Image offset of an export's net index: the int just before its property stream. Actors
    /// put a state frame and components a template owner ahead of it, so the stream is found
    /// at the first offset where it parses. Dominant lights lead with their shadow map, a u16 array.
    pub fn net_index_offset(&self, e: &ExportEntry) -> Option<usize> {
        let shadow_map = self.read_int(e.serial_offset).ok().and_then(|n| usize::try_from(n).ok()).map(|n| 4 + n * 2);
        [Some(0), shadow_map]
            .into_iter()
            .flatten()
            .filter(|base| base + 8 <= e.serial_size)
            .find_map(|base| {
                // An empty stream must end in a plain None, not any FName that happens to read as one.
                (base + 4..=(base + 64).min(e.serial_size)).find(|&start| match self.props_from(e, start) {
                    Ok((props, _)) => !props.is_empty() || self.read_int(e.serial_offset + start + 4).is_ok_and(|n| n == 0),
                    Err(_) => false,
                })
            })
            .map(|start| e.serial_offset + start - 4)
    }

    /// Offsets of the net object counts in the summary's generation table, one per generation.
    fn generation_net_count_offsets(&self) -> Result<Vec<usize>, String> {
        let table = Self::guid_offset(&self.raw)? + 16;
        let count = usize::try_from(read_i32(&self.raw, table)?).map_err(|_| "Invalid generation count")?;
        Ok((0..count).map(|i| table + 4 + i * 12 + 8).collect())
    }

    /// Net object count of the package at each generation. Client and server must agree on it.
    pub fn generation_net_counts(&self) -> Result<Vec<i32>, String> {
        self.generation_net_count_offsets()?.into_iter().map(|at| read_i32(&self.raw, at)).collect()
    }

    pub fn set_generation_net_counts(&mut self, counts: &[i32]) -> Result<(), String> {
        let offsets = self.generation_net_count_offsets()?;
        if offsets.len() != counts.len() {
            return Err("Generation tables differ in length".into());
        }
        for (at, count) in offsets.into_iter().zip(counts) {
            write_i32(&mut self.raw, at, *count)?;
            if self.chunks.is_empty() {
                write_i32(&mut self.image, at, *count)?;
                self.raw_dirty = true;
            }
        }
        Ok(())
    }

    /// Checks `raw` the way the game reads it: the header must open with the key the
    /// original file used, not whichever catalog key happens to fit.
    pub fn require_key_id(raw: Vec<u8>, expected: Option<usize>) -> Result<(), String> {
        let package = match expected {
            Some(_) => Self::from_bytes_with_key(raw, expected)?,
            None => Self::from_bytes(raw)?,
        };
        check_key_id(package.key_id, expected)
    }

    pub fn read_int(&self, offset: usize) -> Result<i32, String> {
        read_i32(&self.image, offset)
    }
    pub fn name_of(&self, f: FName) -> String {
        let base = self
            .names
            .get(f.name_index)
            .map(String::as_str)
            .unwrap_or("<invalid>");
        if f.instance == 0 {
            base.to_string()
        } else {
            format!("{base}_{}", f.instance - 1)
        }
    }
    pub fn class_of(&self, e: &ExportEntry) -> String {
        if e.class_index < 0 {
            self.imports
                .get((-e.class_index - 1) as usize)
                .map(|i| self.name_of(i.object_name))
                .unwrap_or_default()
        } else if e.class_index > 0 {
            self.exports
                .get((e.class_index - 1) as usize)
                .map(|x| self.name_of(x.object_name))
                .unwrap_or_default()
        } else {
            "Class".into()
        }
    }

    pub fn object_path(&self, index: i32) -> String {
        let mut parts = Vec::new();
        let mut current = index;
        for _ in 0..64 {
            if current > 0 {
                let Some(entry) = self.exports.get((current - 1) as usize) else {
                    break;
                };
                parts.push(self.name_of(entry.object_name));
                current = entry.outer_index;
            } else if current < 0 {
                let Some(entry) = self.imports.get((-current - 1) as usize) else {
                    break;
                };
                parts.push(self.name_of(entry.object_name));
                current = entry.outer_index;
            } else {
                break;
            }
        }
        parts.reverse();
        parts.join(".")
    }

    pub fn asset_path(&self, index: i32) -> String {
        self.object_path(index)
            .split('.')
            .map(strip)
            .collect::<Vec<_>>()
            .join(".")
    }

    pub fn find_object(&self, path: &str) -> Option<i32> {
        self.find_objects(path).into_iter().next()
    }

    /// Every object whose path is `path`: exports first, then imports.
    pub fn find_objects(&self, path: &str) -> Vec<i32> {
        let last = path.rsplit('.').next().unwrap_or(path).to_ascii_lowercase();
        let shape = (self.names.len(), self.exports.len(), self.imports.len());
        let hinted = {
            let mut lookup = self.lookup.lock().unwrap_or_else(|e| e.into_inner());
            if lookup.as_ref().is_none_or(|l| l.shape != shape) {
                let mut by_last_part: HashMap<String, Vec<i32>> = HashMap::new();
                let all = (1..=self.exports.len() as i32).chain((1..=self.imports.len() as i32).map(|i| -i));
                for index in all {
                    let name = if index > 0 { self.exports[(index - 1) as usize].object_name } else { self.imports[(-index - 1) as usize].object_name };
                    let full = self.name_of(name);
                    let part = strip(full.rsplit('.').next().unwrap_or(&full)).to_ascii_lowercase();
                    by_last_part.entry(part).or_default().push(index);
                }
                *lookup = Some(Lookup { shape, by_last_part });
            }
            lookup.as_ref().and_then(|l| l.by_last_part.get(&last).cloned()).unwrap_or_default()
        };
        let found: Vec<i32> = hinted.into_iter().filter(|index| self.path_is(*index, path)).collect();
        if !found.is_empty() {
            return found;
        }
        // renamed since the index was built, or not in the package
        (1..=self.exports.len() as i32)
            .chain((1..=self.imports.len() as i32).map(|i| -i))
            .filter(|index| self.path_is(*index, path))
            .collect()
    }

    /// `asset_path(index).eq_ignore_ascii_case(path)`, without building the path:
    /// the path's parts are compared to the object and its outers from the end.
    /// A name with a dot in it takes the slow way.
    fn path_is(&self, index: i32, path: &str) -> bool {
        let mut parts = path.as_bytes().rsplit(|b| *b == b'.');
        let mut current = index;
        for _ in 0..64 {
            if current == 0 {
                return parts.next().is_none();
            }
            let entry = if current > 0 {
                self.exports.get((current - 1) as usize).map(|e| (e.object_name, e.outer_index))
            } else {
                self.imports.get((-current - 1) as usize).map(|e| (e.object_name, e.outer_index))
            };
            let Some((name, outer)) = entry else { break };
            let Some(part) = parts.next() else { return false };
            match self.part_is(name, part) {
                Some(true) => current = outer,
                Some(false) => return false,
                None => break,
            }
        }
        self.asset_path(index).eq_ignore_ascii_case(path)
    }

    /// Whether `name` is the path part `part` the way `asset_path` writes it.
    /// None for a name holding a dot, which `asset_path` would split.
    fn part_is(&self, name: FName, part: &[u8]) -> Option<bool> {
        let base = self.names.get(name.name_index).map_or("<invalid>", String::as_str);
        if base.contains('.') {
            return None;
        }
        let base = base.as_bytes();
        Some(match name.instance {
            0 => strip(std::str::from_utf8(base).unwrap_or_default()).as_bytes().eq_ignore_ascii_case(part),
            // name_of writes "_-2" here, and strip takes it off again
            -1 => base.eq_ignore_ascii_case(part),
            instance => {
                part.len() > base.len()
                    && part[..base.len()].eq_ignore_ascii_case(base)
                    && part[base.len()..] == *format!("_{}", instance - 1).as_bytes()
            }
        })
    }

    pub fn reference_class(&self, index: i32) -> Result<(String, String), String> {
        let import = if index < 0 {
            self.imports
                .get((-index - 1) as usize)
                .ok_or("Invalid object import")?
        } else {
            let export = self
                .exports
                .get((index - 1) as usize)
                .ok_or("Invalid object export")?;
            if export.class_index >= 0 {
                return Err("Unsupported locally defined object class".into());
            }
            let class = self
                .imports
                .get((-export.class_index - 1) as usize)
                .ok_or("Invalid class import")?;
            return Ok((
                self.asset_path(class.outer_index),
                strip(&self.name_of(class.object_name)).to_string(),
            ));
        };
        Ok((
            strip(&self.name_of(import.class_package)).to_string(),
            strip(&self.name_of(import.class_name)).to_string(),
        ))
    }

    pub fn import_debug(&self) -> Vec<(String, String, String)> {
        self.imports
            .iter()
            .enumerate()
            .map(|(index, entry)| {
                (
                    self.object_path(-(index as i32) - 1),
                    self.name_of(entry.class_package),
                    self.name_of(entry.class_name),
                )
            })
            .collect()
    }

    /// The name slots the import table uses, with repeats.
    pub fn import_name_indices(&self) -> impl Iterator<Item = usize> + '_ {
        self.imports.iter().flat_map(|i| [i.class_package, i.class_name, i.object_name]).map(|f| f.name_index)
    }

    /// How many import and export table entries use name `index`.
    pub fn name_users(&self, index: usize) -> usize {
        let imports = self.imports.iter().flat_map(|i| [i.class_package, i.class_name, i.object_name]);
        let exports = self.exports.iter().map(|e| e.object_name);
        imports.chain(exports).filter(|f| f.name_index == index).count()
    }

    pub fn empty_import_slots(&self) -> Vec<usize> {
        self.imports
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| {
                (self.name_of(entry.class_package).starts_with("None")
                    && self.name_of(entry.class_name).starts_with("None")
                    && entry.outer_index == 0
                    && self.name_of(entry.object_name).starts_with("None"))
                .then_some(index)
            })
            .collect()
    }

    /// Add `count` blank import slots at the end of the table, so no existing index
    /// changes. The import table follows the name table: shortening the names in
    /// `shorten` frees exactly the bytes the new entries need, and nothing after the
    /// import table moves. Callers must establish that the text of those names is unused.
    pub fn add_blank_imports(&mut self, count: usize, shorten: &[usize]) -> Result<(), String> {
        const ENTRY: usize = 28;
        let base = self.header.name_offset;
        let end = self.header.import_offset + self.imports.len() * ENTRY;
        if end != self.header.export_offset || self.name_entry(self.names.len())? + base != self.header.import_offset {
            return Err("The import table cannot grow in this package layout".into());
        }
        let needed = count * ENTRY;
        let mut left = needed;
        let mut short: HashMap<usize, String> = HashMap::new();
        for &index in shorten {
            if left == 0 { break; }
            let name = self.names.get(index).ok_or("Invalid name index")?;
            let new = format!("Hbx{index}");
            let saved = name.len().saturating_sub(new.len()).min(left);
            if saved == 0 || !name.is_ascii() || short.contains_key(&index) { continue; }
            short.insert(index, format!("{new:X<width$}", width = name.len() - saved));
            left -= saved;
        }
        if left != 0 { return Err(format!("No room for {count} more import slots ({left} bytes short)")); }

        let mut table = Vec::with_capacity(end - base);
        let mut reader = Cursor::new(&self.decrypted_header);
        for index in 0..self.names.len() {
            let start = reader.pos;
            reader.skip_fstring()?;
            let flags = reader.take(8)?;
            if let Some(name) = short.get(&index) {
                table.extend((name.len() as i32 + 1).to_le_bytes());
                table.extend(name.as_bytes());
                table.push(0);
                table.extend(flags);
            } else {
                table.extend(&self.decrypted_header[start..reader.pos]);
            }
        }
        let offset = base + table.len();
        table.extend(&self.decrypted_header[self.header.import_offset - base..end - base]);
        let mut blank = [0u8; ENTRY];
        let none = self.exact_name_index("None")?;
        for at in [0, 8, 20] { write_fname_bytes(&mut blank, at, none)?; }
        for _ in 0..count { table.extend(blank); }
        if table.len() != end - base { return Err("The grown import table does not fit".into()); }

        // Read back before anything is written, so an error leaves the package as it was.
        let mut entries = Cursor::at(&table, offset - base)?;
        let mut imports = Vec::with_capacity(self.imports.len() + count);
        for _ in 0..self.imports.len() + count {
            imports.push(ImportEntry {
                entry_offset: base + entries.pos,
                class_package: read_fname(&mut entries, self.header.file_version)?,
                class_name: read_fname(&mut entries, self.header.file_version)?,
                outer_index: entries.i32()?,
                object_name: read_fname(&mut entries, self.header.file_version)?,
            });
        }
        // The import count and offset are in the plain summary, after the folder name.
        let mut summary = Cursor::at(&self.raw, 12)?;
        summary.skip_fstring()?;
        let field = summary.pos + 20;
        if read_i32(&self.raw, field)? as usize != self.imports.len() || read_i32(&self.raw, field + 4)? as usize != self.header.import_offset {
            return Err("The package summary does not match its import table".into());
        }
        for data in [&mut self.raw, &mut self.image] {
            write_i32(data, field, imports.len() as i32)?;
            write_i32(data, field + 4, offset as i32)?;
        }
        self.decrypted_header[..table.len()].copy_from_slice(&table);
        self.image[base..end].copy_from_slice(&table);
        self.header.import_count = imports.len();
        self.header.import_offset = offset;
        self.imports = imports;
        for (index, name) in short { self.names[index] = name; }
        self.header_dirty = true;
        Ok(())
    }

    /// Reuse a blank import for a reflected field of an already imported native
    /// class. This cannot introduce asset packages or change object identities.
    pub fn bind_native_field(&mut self, slot: usize, outer: i32, class: &str, name: &str) -> Result<(Vec<u8>, Vec<u8>), String> {
        if !self.empty_import_slots().contains(&slot) || outer >= 0 || !self.imports.get((-outer - 1) as usize).is_some_and(|i| strip(&self.name_of(i.class_package)) == "Core") {
            return Err("Native field binding requires a blank slot and an existing native class import".into());
        }
        let mut bytes = vec![0; 28];
        write_fname_bytes(&mut bytes, 0, self.exact_name_index("Core")?)?;
        write_fname_bytes(&mut bytes, 8, self.exact_name_index(class)?)?;
        write_i32(&mut bytes, 16, outer)?;
        write_fname_bytes(&mut bytes, 20, self.exact_name_index(name)?)?;
        let before = self.import_bytes(slot)?;
        self.restore_import_bytes(slot, &bytes)?;
        Ok((before, bytes))
    }
    pub fn import_bytes(&self, slot: usize) -> Result<Vec<u8>, String> {
        let at = self.imports.get(slot).ok_or("Invalid import slot")?.entry_offset;
        Ok(self.image[at..at + 28].to_vec())
    }
    pub fn restore_import_bytes(&mut self, slot: usize, bytes: &[u8]) -> Result<(), String> {
        if bytes.len() != 28 { return Err("Invalid import record size".into()); }
        let at = self.imports.get(slot).ok_or("Invalid import slot")?.entry_offset;
        let mut cursor = Cursor::new(bytes);
        let class_package = read_fname(&mut cursor, self.header.file_version)?;
        let class_name = read_fname(&mut cursor, self.header.file_version)?;
        let outer_index = cursor.i32()?;
        let object_name = read_fname(&mut cursor, self.header.file_version)?;
        if !self.valid_fname(class_package) || !self.valid_fname(class_name) || !self.valid_fname(object_name) { return Err("Invalid import names".into()); }
        self.patch(at, bytes)?;
        self.imports[slot] = ImportEntry { entry_offset: at, class_package, class_name, outer_index, object_name };
        Ok(())
    }

    fn exact_name_index(&self, wanted: &str) -> Result<usize, String> {
        self.names
            .iter()
            .position(|name| name == wanted)
            .ok_or_else(|| format!("The target package has no '{wanted}' name entry"))
    }

    /// Point a car ProductAsset's Mesh property at a SkeletalMesh in an
    /// external package. This deliberately reuses two genuinely blank import
    /// slots so the encrypted header never changes size.
    pub fn inject_external_car_mesh(
        &mut self,
        package_name: &str,
        mesh_name: &str,
    ) -> Result<(), String> {
        if self.header.file_version != 868 || self.header.licensee_version < 33 {
            return Err(
                "External car mesh injection requires a current Rocket League package".into(),
            );
        }
        // Reuse a real optional texture dependency rather than a reserved blank
        // slot. Cooked UE3 dependency maps do not resolve newly populated blank
        // imports, while this pair is already part of the seek-free graph.
        let package_slot = self
            .imports
            .iter()
            .position(|entry| {
                strip(&self.name_of(entry.class_name)) == "Package"
                    && strip(&self.name_of(entry.object_name)) == "Detail_Fur"
                    && entry.outer_index == 0
            })
            .ok_or("The body package has no reusable Detail_Fur package import")?;
        let package_reference = -(i32::try_from(package_slot).unwrap() + 1);
        let mesh_slot = self
            .imports
            .iter()
            .position(|entry| {
                strip(&self.name_of(entry.object_name)) == "Fur_N"
                    && entry.outer_index == package_reference
            })
            .ok_or("The body package has no reusable Detail_Fur.Fur_N import")?;

        let core = self.exact_name_index("Core")?;
        let package_class = self.exact_name_index("Package")?;
        let engine = self.exact_name_index("Engine")?;
        let skeletal_mesh = self.exact_name_index("SkeletalMesh")?;
        let package_object = self.exact_name_index(package_name)?;
        let mesh_object = self.exact_name_index(mesh_name)?;

        let package_entry = self.imports[package_slot].entry_offset;
        let mesh_entry = self.imports[mesh_slot].entry_offset;
        let mut encoded = [0u8; 28];
        write_fname_bytes(&mut encoded, 0, core)?;
        write_fname_bytes(&mut encoded, 8, package_class)?;
        write_i32(&mut encoded, 16, 0)?;
        write_fname_bytes(&mut encoded, 20, package_object)?;
        self.patch(package_entry, &encoded)?;

        encoded.fill(0);
        write_fname_bytes(&mut encoded, 0, engine)?;
        write_fname_bytes(&mut encoded, 8, skeletal_mesh)?;
        write_i32(&mut encoded, 16, package_reference)?;
        write_fname_bytes(&mut encoded, 20, mesh_object)?;
        self.patch(mesh_entry, &encoded)?;

        let mut targets = Vec::new();
        for export in &self.exports {
            if strip(&self.class_of(export)) != "ProductAsset_Body_TA" {
                continue;
            }
            for property in self.parse_props(export) {
                if property.name == "Mesh"
                    && property.tag_type == "ObjectProperty"
                    && property.size == 4
                {
                    targets.push(export.serial_offset + property.value_offset);
                }
            }
        }
        if targets.len() != 1 {
            return Err(format!(
                "Expected one ProductAsset_Body_TA.Mesh property, found {}",
                targets.len()
            ));
        }
        let mesh_reference = -(i32::try_from(mesh_slot).unwrap() + 1);
        self.patch_i32(targets[0], mesh_reference)?;
        Ok(())
    }
    pub fn obj_name(&self, reference: i32) -> String {
        if reference > 0 {
            self.exports
                .get((reference - 1) as usize)
                .map(|x| self.name_of(x.object_name))
                .unwrap_or_default()
        } else if reference < 0 {
            self.imports
                .get((-reference - 1) as usize)
                .map(|i| self.name_of(i.object_name))
                .unwrap_or_default()
        } else {
            "None".into()
        }
    }
    #[allow(dead_code)]
    pub fn owner_classes(&self, e: &ExportEntry) -> Vec<String> {
        let mut result = Vec::new();
        let mut outer = e.outer_index;
        for _ in 0..64 {
            if outer <= 0 {
                break;
            }
            let Some(owner) = self.exports.get((outer - 1) as usize) else {
                break;
            };
            result.push(strip(&self.class_of(owner)).to_string());
            outer = owner.outer_index;
        }
        result
    }

    fn valid_fname(&self, f: FName) -> bool {
        f.name_index < self.names.len()
    }
    fn parse_tag(&self, raw: &[u8], offset: usize) -> (Option<Prop>, usize, bool) {
        if offset.checked_add(8).is_none_or(|x| x > raw.len()) {
            return (None, offset, false);
        }
        let parsed = (|| -> Result<(Option<Prop>, usize, bool), String> {
            let mut r = Cursor::at(raw, offset)?;
            let name_ref = read_fname(&mut r, self.header.file_version)?;
            if !self.valid_fname(name_ref) {
                return Ok((None, offset, false));
            }
            let name = self.names[name_ref.name_index].clone();
            if name == "None" {
                return Ok((None, r.pos, true));
            }
            let type_ref = read_fname(&mut r, self.header.file_version)?;
            if !self.valid_fname(type_ref) {
                return Ok((None, offset, false));
            }
            let tag_type = self.names[type_ref.name_index].clone();
            const TYPES: &[&str] = &[
                "ArrayProperty",
                "BoolProperty",
                "ByteProperty",
                "ClassProperty",
                "ComponentProperty",
                "DelegateProperty",
                "FloatProperty",
                "IntProperty",
                "InterfaceProperty",
                "MapProperty",
                "NameProperty",
                "ObjectProperty",
                "QWordProperty",
                "StrProperty",
                "StructProperty",
            ];
            if !TYPES.contains(&tag_type.as_str()) {
                return Ok((None, offset, false));
            }
            let size = non_negative(r.i32()?, "property size")?;
            if r.i32()? < 0 {
                return Ok((None, offset, false));
            }
            let mut struct_name = String::new();
            let mut bool_value = None;
            if tag_type == "StructProperty" {
                let f = read_fname(&mut r, self.header.file_version)?;
                if !self.valid_fname(f) {
                    return Ok((None, offset, false));
                }
                struct_name = self.names[f.name_index].clone();
            } else if tag_type == "ByteProperty" && self.header.file_version >= 633 {
                let f = read_fname(&mut r, self.header.file_version)?;
                if !self.valid_fname(f) {
                    return Ok((None, offset, false));
                }
            } else if tag_type == "BoolProperty" && self.header.file_version >= 673 {
                bool_value = Some(r.u8()? > 0);
            }
            let value_offset = r.pos;
            if value_offset.checked_add(size).is_none_or(|x| x > raw.len()) {
                return Ok((None, offset, false));
            }
            Ok((
                Some(Prop {
                    name,
                    tag_type,
                    struct_name,
                    size,
                    tag_offset: offset,
                    value_offset,
                    bool_value,
                }),
                value_offset + size,
                false,
            ))
        })();
        parsed.unwrap_or((None, offset, false))
    }
    /// Read the property stream immediately after UObject's net index. Unlike
    /// the recovery scanner, this never interprets texture pixels as tags.
    pub fn serialized_props(&self, e: &ExportEntry) -> Result<(Vec<Prop>, usize), String> {
        self.props_from(e, 4)
    }

    /// The property stream starting `start` bytes into the export.
    pub fn props_from(&self, e: &ExportEntry, start: usize) -> Result<(Vec<Prop>, usize), String> {
        let raw = self
            .image
            .get(e.serial_offset..e.serial_offset.saturating_add(e.serial_size))
            .ok_or("Truncated export")?;
        let mut at = start;
        let mut props = Vec::new();
        for _ in 0..4096 {
            let (prop, next, ended) = self.parse_tag(raw, at);
            if ended {
                return Ok((props, next));
            }
            props.push(prop.ok_or("Invalid serialized property stream")?);
            if next <= at {
                return Err("Property stream did not advance".into());
            }
            at = next;
        }
        Err("Too many serialized properties".into())
    }

    pub fn bulk_offset_width(&self) -> usize {
        if self.header.licensee_version >= 22 {
            8
        } else {
            4
        }
    }

    /// FObjectExport flags follow the serial offset (64-bit in current RL).
    /// These are distinct from the UObject flags earlier in the same record.
    pub fn export_flags(&self, index: usize) -> Result<u32, String> {
        let export = self.exports.get(index).ok_or("Invalid export index")?;
        self.read_int(export.entry_offset + 36 + self.bulk_offset_width()).map(|flags| flags as u32)
    }

    pub fn set_export_flags(&mut self, index: usize, flags: u32) -> Result<(), String> {
        let export = self.exports.get(index).ok_or("Invalid export index")?;
        self.patch_i32(export.entry_offset + 36 + self.bulk_offset_width(), flags as i32)
    }

    /// Read a bounded nested tagged struct. Offsets are absolute in `image`.
    pub fn nested_props(
        &self,
        start: usize,
        end: usize,
    ) -> Result<(Vec<Prop>, usize), String> {
        let raw = self
            .image
            .get(..end)
            .ok_or("Nested property range outside UPK")?;
        let mut at = start;
        let mut props = Vec::new();
        for _ in 0..4096 {
            let (prop, next, ended) = self.parse_tag(raw, at);
            if ended {
                return Ok((props, next));
            }
            props.push(prop.ok_or("Invalid nested property stream")?);
            if next <= at {
                return Err("Nested property stream did not advance".into());
            }
            at = next;
        }
        Err("Too many nested properties".into())
    }
    pub fn parse_props(&self, e: &ExportEntry) -> Vec<Prop> {
        let Some(raw) = self
            .image
            .get(e.serial_offset..e.serial_offset.saturating_add(e.serial_size))
        else {
            return Vec::new();
        };
        if raw.len() < 24 {
            return Vec::new();
        }
        let mut best = Vec::new();
        let mut best_score = -1i64;
        for start in 0..=raw.len() - 24 {
            let Ok(n) = read_i32(raw, start) else {
                continue;
            };
            if n < 0 || n as usize >= self.names.len() {
                continue;
            }
            let mut props = Vec::new();
            let mut at = start;
            let mut seen = HashSet::new();
            let mut ended = false;
            for _ in 0..4096 {
                if !seen.insert(at) {
                    break;
                }
                let (p, next, end) = self.parse_tag(raw, at);
                if end {
                    ended = true;
                    break;
                }
                let Some(p) = p else { break };
                props.push(p);
                at = next;
            }
            if !props.is_empty() {
                let score = props.len() as i64 * 1000
                    + if ended { 250 } else { 0 }
                    + (at.saturating_sub(start).min(512) as i64)
                    - start as i64;
                if score > best_score {
                    best_score = score;
                    best = props;
                }
            }
        }
        best
    }

    pub fn find_all_stream_name_indices(&self) -> Vec<usize> {
        let mut out = Vec::new();
        for e in &self.exports {
            if strip(&self.class_of(e)).starts_with("LevelStreaming") {
                if let Some(p) = self
                    .parse_props(e)
                    .into_iter()
                    .find(|p| p.name == "PackageName")
                {
                    if let Ok(v) = self.read_int(e.serial_offset + p.value_offset) {
                        if v >= 0 && (v as usize) < self.names.len() {
                            out.push(v as usize)
                        }
                    }
                }
            }
        }
        out
    }
    pub fn find_stream_name_index(&self) -> Option<usize> {
        let list = self.find_all_stream_name_indices();
        list.iter()
            .copied()
            .find(|i| {
                let n = self.names[*i].to_ascii_lowercase();
                ["sfx", "audio", "sound", "ambient", "tutorial"]
                    .iter()
                    .any(|x| n.contains(x))
            })
            .or_else(|| {
                list.iter().copied().find(|i| {
                    let n = self.names[*i].to_ascii_lowercase();
                    ["oob", "background", "backdrop", "sky", "bg_"]
                        .iter()
                        .any(|x| n.contains(x))
                })
            })
            .or_else(|| list.first().copied())
    }
    /// Image offset of an ANSI name entry's characters.
    pub fn name_string_offset(&self, index: usize) -> Result<usize, String> {
        Ok(self.header.name_offset + self.name_entry(index)? + 4)
    }

    fn name_entry(&self, index: usize) -> Result<usize, String> {
        let mut pos = 0usize;
        for _ in 0..index {
            let len = read_i32(&self.decrypted_header, pos)?;
            pos +=
                4 + if len >= 0 {
                    len as usize
                } else {
                    (-len) as usize * 2
                } + 8;
        }
        if read_i32(&self.decrypted_header, pos)? < 0 {
            return Err("Unicode name entries are unsupported".into());
        }
        Ok(pos)
    }

    pub fn rename_name(&mut self, index: usize, new_name: &str) -> Result<(), String> {
        let old = self.names.get(index).ok_or("Invalid name index")?;
        if old.len() != new_name.len() || !new_name.is_ascii() {
            return Err(format!("Name length must remain {} bytes", old.len()));
        }
        let pos = self.name_entry(index)?;
        self.decrypted_header[pos + 4..pos + 4 + new_name.len()]
            .copy_from_slice(new_name.as_bytes());
        let abs = self.header.name_offset + pos + 4;
        self.image[abs..abs + new_name.len()].copy_from_slice(new_name.as_bytes());
        self.names[index] = new_name.into();
        self.header_dirty = true;
        Ok(())
    }
    /// Rename selected ASCII entries while preserving the total serialized name
    /// table size. Callers must establish that repurposed names are unused.
    /// No indices or following package offsets move; donor entries may shrink
    /// to balance a longer replacement elsewhere in the table.
    pub fn rename_names_same_size(
        &mut self,
        replacements: &[(usize, String)],
    ) -> Result<(), String> {
        let (table, end) =
            renamed_name_table(&self.decrypted_header, self.names.len(), replacements)?;
        self.decrypted_header[..end].copy_from_slice(&table);
        let start = self.header.name_offset;
        self.image[start..start + end].copy_from_slice(&table);
        for (index, name) in replacements {
            self.names[*index] = name.clone();
        }
        self.header_dirty = true;
        Ok(())
    }
    pub fn patch(&mut self, offset: usize, data: &[u8]) -> Result<(), String> {
        let end = offset.checked_add(data.len()).ok_or("Patch overflow")?;
        if end > self.image.len() {
            return Err("Patch is outside UPK".into());
        }
        // The physical encrypted header includes a chunk table/padding past the
        // virtual header boundary. Export bytes at those logical addresses are
        // chunk data, not header bytes: writing them into decrypted_header can
        // corrupt compression metadata instead of changing the actual object.
        let logical_header_end = self
            .chunks
            .iter()
            .map(|chunk| chunk.uncompressed_offset)
            .min()
            .unwrap_or(self.header.name_offset + self.decrypted_header.len());
        if offset >= self.header.name_offset && end <= logical_header_end {
            self.image[offset..end].copy_from_slice(data);
            let rel = offset - self.header.name_offset;
            self.decrypted_header[rel..rel + data.len()].copy_from_slice(data);
            self.header_dirty = true;
            return Ok(());
        }
        if self.chunks.is_empty() {
            self.image[offset..end].copy_from_slice(data);
            self.raw_dirty = true;
            return Ok(());
        }
        let mut covered = offset;
        let mut touched = Vec::new();
        while covered < end {
            let Some((index, chunk_end)) =
                self.chunks.iter().enumerate().find_map(|(index, chunk)| {
                    // UE3 can leave alignment bytes between the declared payloads. Repacking already
                    // assigns that span to the preceding chunk, so patch validation must do the same.
                    let chunk_end = self
                        .chunks
                        .get(index + 1)
                        .map(|next| next.uncompressed_offset)
                        .unwrap_or(chunk.uncompressed_offset + chunk.uncompressed_size)
                        .max(chunk.uncompressed_offset + chunk.uncompressed_size);
                    (covered >= chunk.uncompressed_offset && covered < chunk_end)
                        .then_some((index, chunk_end))
                })
            else {
                return Err(format!(
                    "Patch {offset}..{end} is outside compressed UPK data at byte {covered}"
                ));
            };
            touched.push(index);
            covered = end.min(chunk_end);
        }
        self.image[offset..end].copy_from_slice(data);
        self.modified_chunks.extend(touched);
        Ok(())
    }
    #[allow(dead_code)]
    pub fn patch_i32(&mut self, offset: usize, value: i32) -> Result<(), String> {
        self.patch(offset, &value.to_le_bytes())
    }

    /// Replace a title movie without appending it again when its existing slot
    /// fits. A baseline restore can shrink the serialized length while retaining
    /// capacity for the subsequent patch in the same staging transaction.
    pub fn replace_title_export(
        &mut self,
        index: usize,
        bytes: &[u8],
    ) -> Result<(), String> {
        if self.header.file_version != 868 || self.header.licensee_version < 22 {
            return Err("Title replacement requires the inspected Rocket League format".into());
        }
        let export = self
            .exports
            .get(index)
            .ok_or("Invalid title export index")?
            .clone();
        if !matches!(strip(&self.class_of(&export)), "SwfMovie" | "GFxMovieInfo") {
            return Err("In-place title replacement requires a pointer-free movie export".into());
        }
        if bytes.is_empty() || bytes.len() > i32::MAX as usize {
            return Err("Invalid title export size".into());
        }
        let capacity = self
            .title_capacities
            .get(&index)
            .filter(|(offset, _)| *offset == export.serial_offset)
            .map(|(_, size)| *size)
            .unwrap_or(export.serial_size);
        if bytes.len() <= capacity {
            self.patch(export.serial_offset, bytes)?;
            self.patch_i32(export.entry_offset + 32, bytes.len() as i32)?;
            self.exports[index].serial_size = bytes.len();
            self.title_capacities
                .insert(index, (export.serial_offset, capacity));
            Ok(())
        } else {
            self.replace_export_payload(index, bytes)?;
            self.title_capacities
                .insert(index, (self.exports[index].serial_offset, bytes.len()));
            Ok(())
        }
    }

    /// Relocate a caller-validated pointer-free export payload to the logical end.
    /// The caller must rebase any absolute bulk-data pointers before using this.
    pub fn replace_export_payload(
        &mut self,
        index: usize,
        bytes: &[u8],
    ) -> Result<(), String> {
        if self.header.file_version != 868 || self.header.licensee_version < 22 {
            return Err("Export relocation requires the inspected Rocket League format".into());
        }
        let entry = self
            .exports
            .get(index)
            .ok_or("Invalid export index")?
            .entry_offset;
        let last = self
            .chunks
            .len()
            .checked_sub(1)
            .ok_or("Package has no chunks")?;
        let chunk_start = self.chunks[last].uncompressed_offset;
        if self
            .chunks
            .iter()
            .any(|c| c.uncompressed_offset > chunk_start)
        {
            return Err("Chunk table is not in logical order".into());
        }
        let start = (self.image.len() + 3) & !3;
        let end = start
            .checked_add(bytes.len())
            .ok_or("Export relocation overflow")?;
        if end > MAX_LOGICAL_SIZE || bytes.len() > i32::MAX as usize {
            return Err("Relocated export is too large".into());
        }
        self.image.resize(start, 0);
        self.image.extend_from_slice(bytes);
        self.chunks[last].uncompressed_size = end - chunk_start;
        // Chunk metadata belongs to the physical header. Its padded range can
        // overlap logical export addresses, so writing through patch() would
        // corrupt an unrelated export in the decompressed image.
        let size_field = self.chunks[last].table_entry_offset + 8;
        write_i32(
            &mut self.decrypted_header,
            size_field,
            (end - chunk_start) as i32,
        )?;
        self.header_dirty = true;
        self.patch_i32(entry + 32, bytes.len() as i32)?;
        self.patch(entry + 36, &(start as i64).to_le_bytes())?;
        self.exports[index].serial_size = bytes.len();
        self.exports[index].serial_offset = start;
        self.modified_chunks.insert(last);
        Ok(())
    }
    pub fn save(&self, path: &Path) -> Result<(), String> {
        crate::upk_history::write_synced(path, &self.repacked()?)
            .map_err(|e| format!("Could not write {}: {e}", path.display()))
    }
    /// Same package framing/encryption with faster zlib compression. Intended
    /// for verified title staging, where latency matters more than file size.
    pub fn save_fast(&self, path: &Path) -> Result<(), String> {
        crate::upk_history::write_synced(path, &self.repacked_fast()?)
            .map_err(|e| format!("Could not write {}: {e}", path.display()))
    }
    /// Duplicate a validated local template into a stripped export slot.
    /// Used only by the offline experiment; existing exports stay in place.
    pub fn clone_into_empty_export(&mut self, template: usize) -> Result<usize, String> {
        let slot = self
            .exports
            .iter()
            .position(|e| {
                e.class_index == 0
                    && e.serial_size == 0
                    && strip(&self.name_of(e.object_name)) == "None"
            })
            .ok_or("No stripped export slots remain")?;
        let source = self
            .exports
            .get(template)
            .ok_or("Invalid template")?
            .clone();
        let destination = self.exports[slot].entry_offset;
        let source_end = self
            .exports
            .get(template + 1)
            .ok_or("Cannot clone final export entry")?
            .entry_offset;
        let destination_end = self
            .exports
            .get(slot + 1)
            .ok_or("Cannot use final export entry")?
            .entry_offset;
        if source_end - source.entry_offset != destination_end - destination {
            return Err("Export entry widths differ".into());
        }
        let mut metadata = self.image[source.entry_offset..source_end].to_vec();
        write_i32(&mut metadata, 16, 10000 + slot as i32)?;
        self.patch(destination, &metadata)?;
        let mut entry = source.clone();
        entry.entry_offset = destination;
        entry.table_index = slot;
        entry.object_name.instance = 9999 + slot as i32;
        self.exports[slot] = entry;
        let bytes =
            self.image[source.serial_offset..source.serial_offset + source.serial_size].to_vec();
        self.replace_export_payload(slot, &bytes)?;
        Ok(slot)
    }
    pub fn repacked(&self) -> Result<Vec<u8>, String> {
        self.repacked_with_compression(9)
    }
    pub fn repacked_fast(&self) -> Result<Vec<u8>, String> {
        self.repacked_with_compression(1)
    }

    fn repacked_with_compression(&self, compression: u32) -> Result<Vec<u8>, String> {
        super::job_progress::working("packing the game package");
        if self.chunks.is_empty() && (self.raw_dirty || self.header_dirty) {
            let mut output = self.image.clone();
            if self.header_dirty && self.key != [0; 32] {
                let encrypted =
                    crypt_header(&self.decrypted_header, &self.key, true, &self.header)?;
                output
                    [self.header.name_offset..self.header.name_offset + self.encrypted_header_size]
                    .copy_from_slice(&encrypted);
            }
            return Ok(output);
        }
        if self.modified_chunks.is_empty() {
            let mut output = self.raw.clone();
            if self.header_dirty {
                let encrypted =
                    crypt_header(&self.decrypted_header, &self.key, true, &self.header)?;
                output
                    [self.header.name_offset..self.header.name_offset + self.encrypted_header_size]
                    .copy_from_slice(&encrypted);
            }
            return Ok(output);
        }
        let mut indexes: Vec<usize> = (0..self.chunks.len()).collect();
        indexes.sort_by_key(|i| self.chunks[*i].compressed_offset);
        let mut output = Vec::with_capacity(self.raw.len() + 4096);
        let mut old_cursor = 0;
        let mut offsets = vec![0; self.chunks.len()];
        let mut sizes = vec![0; self.chunks.len()];
        for index in indexes {
            let c = &self.chunks[index];
            if c.compressed_offset < old_cursor {
                return Err("Overlapping compressed chunks".into());
            }
            output.extend_from_slice(&self.raw[old_cursor..c.compressed_offset]);
            offsets[index] = output.len();
            if self.modified_chunks.contains(&index) {
                let span = self
                    .chunks
                    .get(index + 1)
                    .and_then(|n| n.uncompressed_offset.checked_sub(c.uncompressed_offset))
                    .unwrap_or(c.uncompressed_size)
                    .max(c.uncompressed_size);
                let payload = self
                    .image
                    .get(c.uncompressed_offset..c.uncompressed_offset + span)
                    .ok_or("Logical chunk outside image")?;
                let packed = pack_chunk(payload, c.block_size, compression)?;
                let packed = if self.header.package_flags & 0x0800 != 0 {
                    crypt_ctr(
                        &packed,
                        &self.key,
                        &c.nonce.ok_or("Encrypted chunk has no nonce")?,
                    )?
                } else {
                    packed
                };
                sizes[index] = packed.len();
                output.extend_from_slice(&packed)
            } else {
                let end = c.compressed_offset + c.physical_size;
                output.extend_from_slice(
                    self.raw
                        .get(c.compressed_offset..end)
                        .ok_or("Compressed chunk outside file")?,
                );
                sizes[index] = c.physical_size
            }
            old_cursor = c.compressed_offset + c.physical_size;
        }
        output.extend_from_slice(self.raw.get(old_cursor..).ok_or("Invalid last chunk")?);
        let wide = self.header.licensee_version >= 22;
        let os = if wide { 8 } else { 4 };
        let mut header = self.decrypted_header.clone();
        for (i, c) in self.chunks.iter().enumerate() {
            let field = c.table_entry_offset + os + 4;
            if wide {
                write_i64(&mut header, field, offsets[i] as i64)?;
                write_i32(&mut header, field + 8, sizes[i] as i32)?
            } else {
                write_i32(&mut header, field, offsets[i] as i32)?;
                write_i32(&mut header, field + 4, sizes[i] as i32)?
            }
        }
        let encrypted = crypt_header(&header, &self.key, true, &self.header)?;
        output[self.header.name_offset..self.header.name_offset + self.encrypted_header_size]
            .copy_from_slice(&encrypted);
        Ok(output)
    }
}

fn pack_chunk(payload: &[u8], block_size: usize, compression: u32) -> Result<Vec<u8>, String> {
    if payload.is_empty() {
        return Err("Cannot compress empty chunk".into());
    }
    let bs = if block_size == 0 { 131072 } else { block_size };
    let mut blocks = Vec::new();
    for block in payload.chunks(bs) {
        blocks.push(
            upk::zlib_compress(block, compression)
                .map_err(|e| format!("Compression failed: {e:?}"))?,
        )
    }
    let compressed: usize = blocks.iter().map(Vec::len).sum();
    let header_len = 16 + blocks.len() * 8;
    let mut out = vec![0u8; header_len + compressed];
    upk::write_u32(&mut out, 0, UPK_MAGIC);
    upk::write_u32(&mut out, 4, bs as u32);
    upk::write_u32(&mut out, 8, compressed as u32);
    upk::write_u32(&mut out, 12, payload.len() as u32);
    let mut pos = header_len;
    for (i, b) in blocks.iter().enumerate() {
        upk::write_u32(&mut out, 16 + i * 8, b.len() as u32);
        upk::write_u32(&mut out, 20 + i * 8, bs.min(payload.len() - i * bs) as u32);
        out[pos..pos + b.len()].copy_from_slice(b);
        pos += b.len()
    }
    Ok(out)
}

pub fn strip(name: &str) -> &str {
    name.strip_suffix("_-2").unwrap_or(name)
}
