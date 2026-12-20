//! One console function that runs every Hebnix command. A key action runs a
//! console command (see actions.rs), a console command needs an exec function,
//! and the package cannot gain functions, so one existing exec function with an
//! int parameter, PlayerController_TA.NetClientInputRate(int Rate), is rewritten
//! into a chain of the game's own `if (Rate == id) { ... }`:
//!
//!     07 <end of block> 9a 2b <Rate> 2c <id> 16  <body>
//!
//! JumpIfNot, the native int == call (its parameters, then end), a local, a
//! byte constant. The jump target counts bytes in memory form, where object
//! references take 8 bytes. A feature adds or removes its own block, the
//! targets are worked out again each time, and the function's first form is
//! kept in Backups/Dispatcher and put back when the last block goes.
//!
//! A body may hold jumps of its own (an `if` inside a command). Jump targets
//! count from the start of the function, so a body is written with targets
//! counted from its own start, memory form, and the position of each target
//! word is passed to `install`. Those positions are kept in the saved state, and
//! the targets are shifted by the block's place whenever the blocks are put together.
use super::script_patch::{Script, function_payload, same_function};
use super::upk_package::UpkPackage;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

const DONOR: &str = "PlayerController_TA.NetClientInputRate";
const PARAM: &str = "PlayerController_TA.NetClientInputRate.Rate";
/// The console command a key action runs, with the block id after it.
pub const COMMAND: &str = "NetClientInputRate";
/// Return, Nothing, EndOfScript: how the function ends.
const END: [u8; 3] = [0x04, 0x0b, 0x4c];
/// A block's header in the file, and in memory (the parameter takes 8 bytes).
const HEADER: usize = 12;
const HEADER_MEMORY: usize = 16;

struct Block {
    id: u8,
    /// Jump targets inside are counted from the start of the body.
    body: Script,
    /// Byte positions in `body` of its jump target words.
    jumps: Vec<usize>,
}

#[derive(Serialize, Deserialize)]
struct Saved {
    build: String,
    /// The donor's export payload before any block.
    original: Vec<u8>,
    /// Jump target positions of each block's body, by block id.
    #[serde(default)]
    jumps: BTreeMap<u8, Vec<usize>>,
}

fn saved_path(backups: &Path) -> std::path::PathBuf {
    backups.join("Dispatcher").join("state.json")
}

fn read_saved(backups: &Path) -> Option<Saved> {
    serde_json::from_slice(&std::fs::read(saved_path(backups)).ok()?).ok()
}

pub(super) fn retain_recovery_state(cooked: &Path, archive: &Path, upk: &UpkPackage) -> Result<(), String> {
    let backups = cooked.join("Backups");
    let path = saved_path(&backups);
    if path.is_file() || ![1, 2, 3].into_iter().any(|id| has(upk, id)) {
        return Ok(());
    }
    let Some(saved) = read_saved(archive) else { return Ok(()) };
    if !same_function(&payload(upk, export(upk)?), &saved.original) {
        return Err("The installed Game Mods dispatcher still uses an older build. Verify the game files and retry repatch.".into());
    }
    std::fs::create_dir_all(path.parent().unwrap()).map_err(|error| error.to_string())?;
    super::upk_history::replace(&path, &serde_json::to_vec(&saved).map_err(|error| error.to_string())?)
}

fn export(upk: &UpkPackage) -> Result<usize, String> {
    upk.find_object(DONOR).filter(|index| *index > 0).map(|index| index as usize - 1).ok_or_else(|| format!("{DONOR} was not found"))
}

fn payload(upk: &UpkPackage, index: usize) -> Vec<u8> {
    let export = &upk.exports[index];
    upk.image[export.serial_offset..export.serial_offset + export.serial_size].to_vec()
}

fn rate(upk: &UpkPackage) -> Result<i32, String> {
    upk.find_object(PARAM).ok_or_else(|| format!("{PARAM} was not found"))
}

fn is_header(bytes: &[u8], at: usize, rate: i32) -> bool {
    bytes.get(at..at + HEADER).is_some_and(|h| h[0] == 0x07 && h[3] == 0x9a && h[4] == 0x2b && h[5..9] == rate.to_le_bytes() && h[9] == 0x2c && h[11] == 0x16)
}

/// The blocks of a rewritten function, or none for the game's own.
fn parse(script: &Script, rate: i32, jumps: &BTreeMap<u8, Vec<usize>>) -> Result<Vec<Block>, String> {
    let bytes = script.bytes();
    let starts: Vec<usize> = (0..bytes.len()).filter(|&at| is_header(bytes, at, rate)).collect();
    if starts.first() != Some(&0) {
        return Ok(Vec::new());
    }
    let end = bytes.len() - END.len();
    let mut memory = 0;
    let mut blocks = Vec::new();
    for (n, &start) in starts.iter().enumerate() {
        let next = starts.get(n + 1).copied().unwrap_or(end);
        let target = u16::from_le_bytes([bytes[start + 1], bytes[start + 2]]) as usize;
        let size = target.checked_sub(memory).filter(|size| *size >= HEADER_MEMORY).ok_or("A dispatcher block has a bad jump target")?;
        let refs = size
            .checked_sub(next - start)
            .filter(|extra| extra % 4 == 0)
            .map(|extra| extra / 4)
            .filter(|refs| *refs >= 1)
            .ok_or("A dispatcher block has an unexpected size")?;
        let id = bytes[start + 10];
        let mut body = Script::from_parts(bytes[start + HEADER..next].to_vec(), refs - 1);
        let own = jumps.get(&id).cloned().unwrap_or_default();
        let base = memory + HEADER_MEMORY;
        for &at in &own {
            let target = u16::from_le_bytes([body.bytes()[at], body.bytes()[at + 1]]) as usize;
            body.set_word(at, target.checked_sub(base).ok_or("A dispatcher jump points before its block")? as u16);
        }
        blocks.push(Block { id, body, jumps: own });
        memory = target;
    }
    Ok(blocks)
}

fn assemble(blocks: &[Block], rate: i32) -> Script {
    let mut out = Script::new();
    let mut memory = 0;
    for block in blocks {
        let base = memory + HEADER_MEMORY;
        memory = base + block.body.mem_size();
        let mut body = block.body.clone();
        for &at in &block.jumps {
            let target = u16::from_le_bytes([body.bytes()[at], body.bytes()[at + 1]]) as usize;
            body.set_word(at, (target + base) as u16);
        }
        out.raw(&[0x07]).raw(&(memory as u16).to_le_bytes()).raw(&[0x9a, 0x2b]).object(rate).raw(&[0x2c, block.id, 0x16]).append(&body);
    }
    out.raw(&END);
    out
}

fn current(upk: &UpkPackage, jumps: &BTreeMap<u8, Vec<usize>>) -> Result<(usize, Vec<u8>, Vec<Block>), String> {
    let index = export(upk)?;
    let old = payload(upk, index);
    let blocks = parse(&Script::of_function(&old)?, rate(upk)?, jumps)?;
    Ok((index, old, blocks))
}

fn saved_jumps(backups: &Path) -> BTreeMap<u8, Vec<usize>> {
    read_saved(backups).map(|saved| saved.jumps).unwrap_or_default()
}

/// Keep the jump positions of `blocks` in the saved state.
fn save_jumps(backups: &Path, blocks: &[Block]) -> Result<(), String> {
    let mut saved = read_saved(backups).ok_or("The dispatcher backup is missing. Verify the game files.")?;
    saved.jumps = blocks.iter().filter(|b| !b.jumps.is_empty()).map(|b| (b.id, b.jumps.clone())).collect();
    std::fs::write(saved_path(backups), serde_json::to_vec(&saved).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

/// Whether block `id` is in the package.
pub fn has(upk: &UpkPackage, id: u8) -> bool {
    current(upk, &BTreeMap::new()).is_ok_and(|(_, _, blocks)| blocks.iter().any(|b| b.id == id))
}
pub(super) fn normalize_for_live(upk: &mut UpkPackage, backups: &Path) -> Result<(), String> {
    let Some(saved) = read_saved(backups) else { return Ok(()); };
    let (index, _, blocks) = current(upk, &saved.jumps)?;
    if blocks.is_empty() { return Ok(()); }
    if blocks.iter().any(|block| !(1..=3).contains(&block.id)) { return Err("Unknown dispatcher extension prevents live migration".into()); }
    upk.replace_export_payload(index, &saved.original)
}

/// Put `body` in as block `id`, replacing the block with that id. The first
/// block saves the game's function under `backups`. `jumps` are the byte
/// positions in `body` of its own jump targets, counted from the body's start.
pub fn install(upk: &mut UpkPackage, backups: &Path, build: &str, id: u8, body: &Script, jumps: &[usize]) -> Result<(), String> {
    let (index, old, mut blocks) = current(upk, &saved_jumps(backups))?;
    // the game's own function is the one to keep, whatever was saved before an update
    if blocks.is_empty() {
        let path = saved_path(backups);
        std::fs::create_dir_all(path.parent().unwrap_or(backups)).map_err(|e| e.to_string())?;
        let saved = Saved { build: build.into(), original: old.clone(), jumps: BTreeMap::new() };
        std::fs::write(path, serde_json::to_vec(&saved).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    }
    blocks.retain(|b| b.id != id);
    blocks.push(Block { id, body: body.clone(), jumps: jumps.to_vec() });
    let script = assemble(&blocks, rate(upk)?);
    upk.replace_export_payload(index, &function_payload(&old, &script)?)?;
    save_jumps(backups, &blocks)
}

/// Take block `id` out. The last block puts the game's function back.
pub fn remove(upk: &mut UpkPackage, backups: &Path, id: u8) -> Result<(), String> {
    let (index, old, mut blocks) = current(upk, &saved_jumps(backups))?;
    if !blocks.iter().any(|b| b.id == id) {
        return Ok(());
    }
    blocks.retain(|b| b.id != id);
    if blocks.is_empty() {
        let saved = read_saved(backups).ok_or("The dispatcher backup is missing. Verify the game files.")?;
        if !same_function(&old, &saved.original) {
            return Err("The saved copy of the dispatcher function doesn't fit this game version. Verify the game files.".into());
        }
        upk.replace_export_payload(index, &saved.original)?;
        let _ = std::fs::remove_dir_all(backups.join("Dispatcher"));
        return Ok(());
    }
    let script = assemble(&blocks, rate(upk)?);
    upk.replace_export_payload(index, &function_payload(&old, &script)?)?;
    save_jumps(backups, &blocks)
}
