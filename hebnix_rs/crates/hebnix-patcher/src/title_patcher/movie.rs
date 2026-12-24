use super::{TitleOverride, abc};
use std::io::{Read, Write};

type Result<T> = std::result::Result<T, String>;
// the all-language glyph merge grows GFX_Fonts_SF's font movie well past 32 MiB
const MAX_MOVIE: usize = 256 * 1024 * 1024;
fn u32_at(data: &[u8], at: usize) -> Result<usize> {
    Ok(u32::from_le_bytes(
        data.get(at..at + 4)
            .ok_or("Truncated UI movie")?
            .try_into()
            .unwrap(),
    ) as usize)
}

pub(super) fn patch(raw: &[u8], rules: &[TitleOverride]) -> Result<Option<(Vec<u8>, usize)>> {
    rewrite(raw, &|abc| abc::patch(abc, rules))
}

/// Apply a template's changed ABC blocks to the live movie, retaining its
/// other tags. Block names identify candidates and ABC validates the edit.
pub fn apply_template(
    live: &[u8],
    original: &[u8],
    patched: &[u8],
) -> Result<Option<Vec<u8>>> {
    let live_block = boost_block(live)?;
    let before_block = boost_block(original)?;
    let after_block = boost_block(patched)?;
    if live_block.is_some() || before_block.is_some() || after_block.is_some() {
        // A template that only changes another feature must preserve the live meter.
        let desired = if before_block == after_block { live_block } else { after_block };
        let current = live_boost(live, false)?;
        let original = live_boost(original, false)?;
        let patched = live_boost(patched, false)?;
        let merged = apply_code_template(&current, &original, &patched)?.unwrap_or(current);
        let result = set_boost_block(&merged, desired.as_deref())?;
        return Ok((result != live).then_some(result));
    }
    apply_code_template(live, original, patched)
}

fn apply_code_template(live: &[u8], original: &[u8], patched: &[u8]) -> Result<Option<Vec<u8>>> {
    fn blocks(raw: &[u8]) -> Result<std::collections::HashMap<Vec<u8>, Vec<u8>>> {
        let mut blocks = std::collections::HashMap::new();
        rewrite_blocks(raw, &mut |header, data| {
            if blocks.insert(header.to_vec(), data.to_vec()).is_some() {
                return Err("Ambiguous ABC block name in movie template".into());
            }
            Ok(None)
        })?;
        Ok(blocks)
    }
    let original = blocks(original)?;
    let mut patched = blocks(patched)?;
    if original.len() != patched.len() || !original.keys().all(|key| patched.contains_key(key)) {
        return Err("Movie template changed the ABC block layout".into());
    }
    patched.retain(|name, code| original[name] != *code);
    let mut found = std::collections::HashSet::new();
    let result = rewrite_blocks(live, &mut |name, data| {
        let Some(patch) = patched.get(name) else {
            return Ok(None);
        };
        if !found.insert(name.to_vec()) {
            return Err("Ambiguous target ABC block in live movie".into());
        }
        abc::apply_template(data, &original[name], patch)
            .map(|bytes| bytes.map(|bytes| (bytes, 1)))
    })?;
    if found.len() != patched.len() {
        return Err("A target ABC block is missing from the live movie".into());
    }
    Ok(result.map(|(bytes, _)| bytes))
}
pub fn install_chat_paste(live: &[u8], original: &[u8], patched: &[u8]) -> Result<Option<Vec<u8>>> {
    let mut replacement = None;
    rewrite_blocks(patched, &mut |header, data| {
        if abc::has_chat_paste(data)? { replacement = Some((header.to_vec(), data.to_vec())); }
        Ok(None)
    })?;
    let (header, patch) = replacement.ok_or("Missing Chat Paste template")?;
    let mut baseline = None;
    rewrite_blocks(original, &mut |name, data| { if name == header { baseline = Some(data.to_vec()); } Ok(None) })?;
    let baseline = baseline.ok_or("Missing original Chat Paste code")?;
    rewrite_blocks(live, &mut |name, data| {
        if name != header { return Ok(None); }
        if data != baseline { return Err("The chat HUD code contains other edits. Live Chat Paste left them untouched".into()); }
        Ok(Some((patch.clone(), 1)))
    }).map(|result| result.map(|(movie, _)| movie))
}

/// Run `edit` over every DoABC block of a GFx/SWF movie and rebuild the movie
/// when any block changed. `edit` returns the new ABC and a change count.
pub fn rewrite(
    raw: &[u8],
    edit: &dyn Fn(&[u8]) -> Result<Option<(Vec<u8>, usize)>>,
) -> Result<Option<(Vec<u8>, usize)>> {
    rewrite_blocks(raw, &mut |_, data| edit(data))
}

fn rewrite_blocks(
    raw: &[u8],
    edit: &mut impl FnMut(&[u8], &[u8]) -> Result<Option<(Vec<u8>, usize)>>,
) -> Result<Option<(Vec<u8>, usize)>> {
    rewrite_layout(raw, edit, None)
}

const BOOST_BLOCK: &[u8] = include_bytes!("../../../hebnix-app/assets/live-boost/live_boost.abc");

fn boost_block(raw: &[u8]) -> Result<Option<Vec<u8>>> {
    let mut found = None;
    rewrite_blocks(raw, &mut |name, data| {
        if name.get(4..) == Some(b"HbxBoostMeter\0".as_slice()) {
            if found.is_some() { return Err("Duplicate live boost code block".into()); }
            found = Some(data.to_vec());
        }
        Ok(None)
    })?;
    Ok(found)
}

/// Own the helper's named ABC block and constructor call, leaving every other
/// movie block and display tag intact. Removal validates the helper first.
pub fn live_boost(raw: &[u8], enabled: bool) -> Result<Vec<u8>> {
    set_boost_block(raw, enabled.then_some(BOOST_BLOCK))
}

fn set_boost_block(raw: &[u8], desired: Option<&[u8]>) -> Result<Vec<u8>> {
    // The block is named for Hebnix's helper, so an older build of it is
    // replaced with the current one. Anything lacking the helper class is not ours.
    let marker = b"HbxBoostMeter";
    if boost_block(raw)?.as_deref().is_some_and(|block| block != BOOST_BLOCK
        && !block.windows(marker.len()).any(|window| window == marker)) {
        return Err("Live boost code was changed outside Hebnix".into());
    }
    let current = rewrite(raw, &|data| abc::live_boost(data, desired.is_some()))?
        .map(|(movie, _)| movie).unwrap_or_else(|| raw.to_vec());
    Ok(rewrite_layout(&current, &mut |_, _| Ok(None), Some(desired))?
        .map(|(movie, _)| movie).unwrap_or(current))
}

fn rewrite_layout(
    raw: &[u8],
    edit: &mut impl FnMut(&[u8], &[u8]) -> Result<Option<(Vec<u8>, usize)>>,
    boost: Option<Option<&[u8]>>,
) -> Result<Option<(Vec<u8>, usize)>> {
    let mut boost_seen = if boost.is_some() { boost_block(raw)?.is_some() } else { false };
    if raw.len() < 9 {
        return Err("Truncated title UI movie".into());
    }
    let signature = &raw[..3];
    let compressed = matches!(signature, b"CFX" | b"CWS");
    if !compressed && !matches!(signature, b"GFX" | b"FWS") {
        return Err("Unsupported title movie encoding".into());
    }
    let size = u32_at(raw, 4)?;
    if !(9..=MAX_MOVIE).contains(&size) {
        return Err("Unsupported title movie size".into());
    }
    let mut plain = raw[..8].to_vec();
    if compressed {
        flate2::read::ZlibDecoder::new(&raw[8..])
            .take(MAX_MOVIE as u64)
            .read_to_end(&mut plain)
            .map_err(|e| e.to_string())?;
    } else {
        plain.extend_from_slice(&raw[8..]);
    }
    if plain.len() != size {
        return Err("Title movie length mismatch".into());
    }
    let bits = plain[8] >> 3;
    let start = 8 + (5 + 4 * bits as usize).div_ceil(8) + 4;
    let mut at = start;
    let mut output = plain
        .get(..start)
        .ok_or("Truncated title movie header")?
        .to_vec();
    let mut changed = 0;
    while at < plain.len() {
        let tag_start = at;
        let tag = u16::from_le_bytes(
            plain
                .get(at..at + 2)
                .ok_or("Truncated movie tag")?
                .try_into()
                .unwrap(),
        );
        at += 2;
        let len = if tag & 63 == 63 {
            let len = u32_at(&plain, at)?;
            at += 4;
            len
        } else {
            (tag & 63) as usize
        };
        let end = at
            .checked_add(len)
            .filter(|end| *end <= plain.len())
            .ok_or("Invalid movie tag length")?;
        if tag >> 6 == 82 {
            // Register the independent helper before HudScreen's ABC can
            // instantiate its document class or resolve the helper by name.
            if !boost_seen && let Some(Some(code)) = boost {
                let mut data = b"\0\0\0\0HbxBoostMeter\0".to_vec();
                data.extend_from_slice(code);
                output.extend_from_slice(&((82u16 << 6) | 63).to_le_bytes());
                output.extend_from_slice(&(data.len() as u32).to_le_bytes());
                output.extend(data);
                boost_seen = true;
                changed += 1;
            }
            let data = &plain[at..end];
            let nul = data
                .get(4..)
                .and_then(|name| name.iter().position(|b| *b == 0))
                .ok_or("Invalid DoABC name")?
                + 4;
            let abc_start = nul + 1;
            if data.get(4..abc_start) == Some(b"HbxBoostMeter\0".as_slice()) && let Some(desired) = boost {
                if desired != Some(&data[abc_start..]) {
                    changed += 1;
                    if let Some(code) = desired {
                        let len = abc_start + code.len();
                        output.extend_from_slice(&((82u16 << 6) | 63).to_le_bytes());
                        output.extend_from_slice(&(len as u32).to_le_bytes());
                        output.extend_from_slice(&data[..abc_start]);
                        output.extend_from_slice(code);
                    }
                } else { output.extend_from_slice(&plain[tag_start..end]); }
                at = end;
                continue;
            }
            if let Some((abc, count)) = edit(&data[..abc_start], &data[abc_start..])? {
                let len = abc_start + abc.len();
                output.extend_from_slice(&((82u16 << 6) | 63).to_le_bytes());
                output.extend_from_slice(&(len as u32).to_le_bytes());
                output.extend_from_slice(&data[..abc_start]);
                output.extend(abc);
                changed += count;
            } else {
                output.extend_from_slice(&plain[tag_start..end]);
            }
        } else {
            output.extend_from_slice(&plain[tag_start..end]);
        }
        at = end;
        if tag >> 6 == 0 {
            output.extend_from_slice(&plain[at..]);
            break;
        }
    }
    if changed == 0 {
        return Ok(None);
    }
    let size = u32::try_from(output.len()).map_err(|_| "Title movie too large")?;
    output[4..8].copy_from_slice(&size.to_le_bytes());
    if compressed {
        let mut compressed =
            flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        compressed
            .write_all(&output[8..])
            .map_err(|e| e.to_string())?;
        let mut encoded = output[..8].to_vec();
        encoded.extend(compressed.finish().map_err(|e| e.to_string())?);
        output = encoded;
    }
    Ok(Some((output, changed)))
}

/// The movie's ActionScript blocks, and the movie with them taken out.
pub fn split(raw: &[u8]) -> Result<(Vec<Vec<u8>>, Vec<u8>)> {
    let mut blocks = Vec::new();
    let without = rewrite_layout(raw, &mut |_, data| {
        blocks.push(data.to_vec());
        Ok(Some((Vec::new(), 1)))
    }, None)?
    .map_or_else(|| raw.to_vec(), |(movie, _)| movie);
    // the file length in the header counts the blocks' tags, so it is left out
    let mut shell = without;
    if shell.len() >= 8 && !matches!(&shell[..3], b"CFX" | b"CWS") {
        shell.drain(..8);
    }
    Ok((blocks, shell))
}

/// Every string the movie's ActionScript names.
pub fn strings(raw: &[u8]) -> Result<std::collections::HashSet<String>> {
    let mut strings = std::collections::HashSet::new();
    for block in split(raw)?.0 {
        strings.extend(abc::strings(&block)?);
    }
    Ok(strings)
}

/// True when any ABC block of the movie carries a Titles edit.
pub fn has_title_patch(raw: &[u8]) -> Result<bool> {
    let mut found = false;
    rewrite_blocks(raw, &mut |_, data| {
        found |= abc::has_title_marker(data)?;
        Ok(None)
    })?;
    Ok(found)
}

/// Rank edits leave no marker, so look for the method bodies the rank patch rewrote
/// (`before` to `after`) in the live movie. True when any is there, and also when the
/// record gives nothing to look for, so an edit is never reported gone without proof.
pub(super) fn has_rank_patch(live: &[u8], before: &[u8], after: &[u8]) -> Result<bool> {
    fn blocks(raw: &[u8]) -> Result<Vec<Vec<u8>>> {
        let mut out = Vec::new();
        rewrite_blocks(raw, &mut |_, data| {
            out.push(data.to_vec());
            Ok(None)
        })?;
        Ok(out)
    }
    let (before, after) = (blocks(before)?, blocks(after)?);
    if before.len() != after.len() {
        return Ok(true);
    }
    let mut changed = Vec::new();
    for (before, after) in before.iter().zip(&after) {
        match abc::changed_bodies(before, after)? {
            Some(bodies) => changed.extend(bodies),
            None => return Ok(true),
        }
    }
    if changed.is_empty() {
        return Ok(true);
    }
    let mut live_bodies = std::collections::HashSet::new();
    for block in blocks(live)? {
        live_bodies.extend(abc::body_bytes(&block)?);
    }
    Ok(changed.iter().any(|body| live_bodies.contains(body)))
}

/// Undo one patch's ABC edits while keeping the other methods and movie tags.
pub(super) fn revert(live: &[u8], before: &[u8], after: &[u8]) -> Result<Option<(Vec<u8>, usize)>> {
    fn blocks(raw: &[u8]) -> Result<Vec<(Vec<u8>, Vec<u8>)>> {
        let mut blocks = Vec::new();
        rewrite_blocks(raw, &mut |header, data| {
            blocks.push((header.to_vec(), data.to_vec()));
            Ok(None)
        })?;
        Ok(blocks)
    }

    let before = blocks(before)?;
    let after = blocks(after)?;
    let mut edits = before.iter().zip(&after);
    let result = rewrite_blocks(live, &mut |header, data| {
        let Some(((old_header, old), (new_header, new))) = edits.next() else {
            return Err("Unexpected ABC block in shared UI movie".into());
        };
        if header != old_header || header != new_header {
            return Err("ABC block order changed in shared UI movie".into());
        }
        let result = abc::revert(data, old, new)?;
        Ok(result.map(|data| (data, 1)))
    })?;
    if before.len() != after.len() || edits.next().is_some() {
        return Err("ABC blocks are missing from shared UI movie".into());
    }
    Ok(result)
}
