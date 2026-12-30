//! Putting the library into the game. A patch can't add objects to TAGame.upk, so every
//! song borrows a sound cue the music player never lists (the theme's AdditionalTracks)
//! and every cover one of the thumbnails only those tracks use. The song itself goes into
//! the cue's own sound bank as a new event; ext-patches/custom-radio.lua does the rest.
use super::library::{self, COVER_SIZE, Library};
use crate::anthem_patcher::bank::Bank;
use crate::upk_package::{ExportEntry, UpkPackage, strip};
use crate::{external_patch, game_path};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

const ID: &str = "custom-radio";
const SOURCE: &str = include_str!("../../../hebnix-app/ext-patches/custom-radio.lua");
const DIR: &str = "CustomRadio";
const THEME: &str = "Archetypes.Misc.MusicPlaylist_Default";
const COVERS: &str = "UI_MusicPlaylistThumbs.";
/// The cover of a playlist or song that has no picture at all.
const FALLBACK_COVER: &str = "UI_MusicPlaylistThumbs.Monstercat2022";
/// New events are "Play_hbx_NN": short enough to fit over every stock event name.
pub const MAX_SONGS: usize = 99;
const COVER_BYTES: usize = (COVER_SIZE * COVER_SIZE * 4) as usize;
const RATE: u32 = 48_000;
/// The longest song taken, in seconds.
const LONGEST: usize = 20 * 60;

/// What the last Apply left in the game.
#[derive(Default, Serialize, Deserialize)]
struct Installed {
    /// Sound bank file name to the SHA-256 of what was written to it.
    banks: BTreeMap<String, String>,
    library: String,
}

fn event_name(song: usize) -> String {
    format!("Play_hbx_{song:02}")
}

fn marker(song: usize) -> String {
    format!("hbx_{song:02}")
}

fn folder(cooked: &Path) -> PathBuf {
    cooked.join("Backups").join(DIR)
}

fn installed(cooked: &Path) -> Option<Installed> {
    serde_json::from_slice(&std::fs::read(folder(cooked).join("installed.json")).ok()?).ok()
}

/// (the radio is on, the library changed since it was applied)
pub fn state(cooked: &Path, library: &Library) -> (bool, bool) {
    installed(cooked).map_or((false, false), |i| (true, i.library != library.fingerprint()))
}

struct Cue {
    path: String,
    event: String,
    bank: String,
}

struct Slots {
    cues: Vec<Cue>,
    /// (texture path, where its pixels start in the export)
    covers: Vec<(String, usize)>,
}

fn export_data<'a>(upk: &'a UpkPackage, entry: &ExportEntry) -> &'a [u8] {
    upk.image.get(entry.serial_offset..entry.serial_offset + entry.serial_size).unwrap_or_default()
}

/// Every export index among `wanted` that `data` mentions, at any alignment.
fn mentions(data: &[u8], wanted: &HashSet<i32>, into: &mut HashSet<i32>) {
    for window in data.windows(4) {
        let value = i32::from_le_bytes(window.try_into().unwrap_or_default());
        if wanted.contains(&value) {
            into.insert(value);
        }
    }
}

/// Where the pixels of a 256x256 uncompressed cover start: after the only mip's two sizes.
fn pixel_offset(data: &[u8]) -> Option<usize> {
    let size = (COVER_BYTES as i32).to_le_bytes();
    let header = [size, size].concat();
    let at = data.windows(8).position(|w| w == header)? + 8;
    let dimension = (COVER_SIZE as i32).to_le_bytes();
    let tail = data.get(at + COVER_BYTES..at + COVER_BYTES + 8)?;
    (tail == [dimension, dimension].concat()).then_some(at)
}

/// The spare cues and covers of this build of the game.
fn slots(upk: &UpkPackage, skip: &HashSet<String>) -> Result<Slots, String> {
    let (mut cues, mut thumbs) = (HashSet::new(), HashSet::new());
    let (mut playlists, mut theme) = (Vec::new(), None);
    for (i, entry) in upk.exports.iter().enumerate() {
        let index = i as i32 + 1;
        let class = upk.class_of(entry);
        match strip(&class) {
            "AkSoundCue" if upk.asset_path(index).starts_with("MX_") => {
                cues.insert(index);
            }
            "Texture2D" if upk.asset_path(index).starts_with(COVERS) => {
                thumbs.insert(index);
            }
            "MusicPlaylist_TA" => playlists.push(entry),
            "MusicTheme_TA" if upk.asset_path(index) == THEME => theme = Some(entry),
            _ => {}
        }
    }
    let theme = theme.ok_or("This version of the game has no music theme Hebnix knows.")?;
    let wanted: HashSet<i32> = cues.union(&thumbs).copied().collect();
    let mut listed = HashSet::new();
    for entry in playlists {
        mentions(export_data(upk, entry), &wanted, &mut listed);
    }
    let (mut extra, mut special) = (HashSet::new(), HashSet::new());
    // a tag's value_offset counts from the start of its export
    for prop in upk.parse_props(theme) {
        let Some(value) = export_data(upk, theme).get(prop.value_offset..prop.value_offset + prop.size) else { continue };
        let into = match prop.name.as_str() {
            "AdditionalTracks" => &mut extra,
            "TitleTracks" | "NeverPlayInFirstTracklist" | "Credits" | "KonamiCode" | "DefaultIcon" => &mut special,
            _ => continue,
        };
        mentions(value, &wanted, into);
    }
    let mut spare: Vec<i32> = extra.difference(&listed).filter(|i| !special.contains(i)).copied().collect();
    spare.sort_by_key(|i| upk.asset_path(*i));
    let mut out = Slots { cues: Vec::new(), covers: Vec::new() };
    for index in spare {
        let path = upk.asset_path(index);
        if skip.contains(&path) || upk.find_objects(&path).len() != 1 {
            continue;
        }
        let entry = &upk.exports[index as usize - 1];
        if thumbs.contains(&index) {
            if let Some(offset) = pixel_offset(export_data(upk, entry)) {
                out.covers.push((path, offset));
            }
            continue;
        }
        let props = upk.parse_props(entry);
        let prop = |name: &str| props.iter().find(|p| p.name == name);
        let bank = prop("RequiredBank").and_then(|p| upk.read_int(entry.serial_offset + p.value_offset).ok()).filter(|i| *i > 0);
        let event = prop("StartEvent").and_then(|p| export_data(upk, entry).get(p.value_offset + 4..p.value_offset + p.size));
        let (Some(bank), Some(event)) = (bank, event) else { continue };
        let event = String::from_utf8_lossy(event).trim_end_matches('\0').to_owned();
        let bank = upk.asset_path(bank).rsplit('.').next().unwrap_or_default().to_owned();
        if event.len() >= event_name(0).len() && !bank.is_empty() {
            out.cues.push(Cue { path, event, bank: format!("{bank}.bnk") });
        }
    }
    Ok(out)
}

/// A song as 48 kHz stereo, brought to about the loudness of the game's own music.
fn decode(path: &Path) -> Result<Vec<i16>, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let decoder = rodio::Decoder::new(std::io::BufReader::new(file)).map_err(|e| format!("Could not read the audio: {e}"))?;
    let limit = LONGEST * RATE as usize * 2;
    let mut samples: Vec<i16> = rodio::source::UniformSourceIterator::<_, i16>::new(decoder, 2, RATE).take(limit + 1).collect();
    if samples.is_empty() || samples.len() > limit {
        return Err("The song is empty or longer than 20 minutes.".into());
    }
    samples.truncate(samples.len() & !1);
    let peak = samples.iter().map(|s| f64::from(*s).abs()).fold(0.0, f64::max);
    let rms = (samples.iter().map(|s| f64::from(*s).powi(2)).sum::<f64>() / samples.len() as f64).sqrt();
    if rms >= 1.0 {
        // -16 dBFS on average, never past -1.5 dBFS at the peak
        let gain = (0.158 * 32767.0 / rms).min(0.841 * 32767.0 / peak);
        for sample in &mut samples {
            *sample = (f64::from(*sample) * gain).round() as i16;
        }
    }
    Ok(samples)
}

fn chunk(tag: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = [tag.as_slice(), &(data.len() as u32).to_le_bytes(), data].concat();
    if data.len() % 2 == 1 {
        out.push(0);
    }
    out
}

/// Wwise's PCM layout, with the cue label the game reads as the song's marker.
fn wem(samples: &[i16], marker: &str) -> Vec<u8> {
    let mut format = Vec::new();
    format.extend(0xfffe_u16.to_le_bytes());
    format.extend(2_u16.to_le_bytes());
    format.extend(RATE.to_le_bytes());
    format.extend((RATE * 4).to_le_bytes());
    for value in [4_u16, 16, 6, 0] {
        format.extend(value.to_le_bytes());
    }
    format.extend(((3_u32 << 12) | 0x100 | 2).to_le_bytes());
    let mut cue = [1_u32.to_le_bytes(), 0_u32.to_le_bytes(), 0_u32.to_le_bytes()].concat();
    cue.extend(b"data");
    cue.extend([0; 12]);
    let label = [0_u32.to_le_bytes().as_slice(), marker.as_bytes(), &[0]].concat();
    let mut body = b"WAVE".to_vec();
    body.extend(chunk(b"fmt ", &format));
    body.extend(chunk(b"cue ", &cue));
    body.extend(chunk(b"LIST", &[b"adtl".as_slice(), &chunk(b"labl", &label)].concat()));
    // the samples start on a 16 byte boundary: RIFF header, body, JUNK header, data header
    let pad = (16 - (8 + body.len() + 8 + 8) % 16) % 16;
    body.extend(chunk(b"JUNK", &vec![0; pad]));
    let pcm: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
    body.extend(chunk(b"data", &pcm));
    chunk(b"RIFF", &body)
}

fn sha(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    // a rename, not a write in place: the game's banks can be hard linked
    crate::upk_history::replace(path, bytes).map_err(|e| format!("Could not write {}: {e}", path.display()))
}

/// The bank as the game shipped it, taking its backup first when the game's copy is new.
fn original_bank(cooked: &Path, name: &str, before: Option<&Installed>) -> Result<Vec<u8>, String> {
    let live = std::fs::read(game_path::resolve(cooked, name)).map_err(|e| format!("Could not read {name}: {e}"))?;
    let backup = folder(cooked).join(format!("{name}.bak"));
    let ours = before.and_then(|i| i.banks.get(name)).is_some_and(|hash| *hash == sha(&live));
    let bank = Bank::parse(&live)?;
    if ours || (0..MAX_SONGS).any(|song| bank.has_event(&event_name(song))) {
        return std::fs::read(&backup).map_err(|_| format!("{name} already holds Custom Radio songs and its backup is missing. Verify the game files, then apply again."));
    }
    std::fs::create_dir_all(folder(cooked)).map_err(|e| e.to_string())?;
    write_atomic(&backup, &live)?;
    Ok(live)
}

/// Bytes as a Lua string literal.
fn lua(bytes: impl AsRef<[u8]>) -> String {
    let mut out = String::from("\"");
    for byte in bytes.as_ref() {
        out.push_str(&format!("\\{byte:03}"));
    }
    out.push('"');
    out
}

/// A string as the constant UnrealScript holds it: ANSI when it can be, UTF-16 otherwise.
fn script_string(text: &str) -> Vec<u8> {
    if text.is_ascii() {
        [&[0x1f], text.as_bytes(), &[0]].concat()
    } else {
        let wide: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        [&[0x34], wide.as_slice()].concat()
    }
}

/// A name left blank still needs something to show in game.
fn named<'a>(text: &'a str, otherwise: &'a str) -> &'a str {
    if text.trim().is_empty() { otherwise } else { text }
}

fn game_closed() -> Result<(), String> {
    if hebnix_sdk::process::is_rocket_league_running() {
        return Err("Close Rocket League first.".into());
    }
    Ok(())
}

/// A verify or a game update leaves the old receipt describing a package that is gone.
fn forget_stale(cooked: &Path) {
    if external_patch::recorded(cooked, ID) && external_patch::status(cooked, ID) == external_patch::Status::Damaged {
        external_patch::forget(cooked, ID);
    }
}

/// Write every playlist with songs into the game. `progress` hears what is being done.
pub fn enable(cooked: &Path, library: &Library, progress: &dyn Fn(String)) -> Result<(), String> {
    game_closed()?;
    let playlists: Vec<_> = library.playlists.iter().filter(|p| !p.songs.is_empty()).collect();
    let songs: Vec<_> = playlists.iter().flat_map(|p| &p.songs).collect();
    if songs.is_empty() {
        return Err("Add a song to a playlist first.".into());
    }
    let before = installed(cooked);
    progress("Reading the game's music".into());
    forget_stale(cooked);
    // a song or cover the startup screen was given stays as it is
    let skip: HashSet<String> = crate::startup_music::current(&cooked.join("Backups"))
        .map(|saved| [saved.song.cue, saved.song.cover].into())
        .unwrap_or_default();
    let mut slots = slots(&external_patch::package_without(cooked, ID)?, &skip)?;
    // Player Anthems rebuilds its banks from its own backups, which would drop our songs
    slots.cues.retain(|cue| !cooked.join("Backups/Anthems").join(format!("{}.bak", cue.bank)).is_file());
    let room = slots.cues.len().min(MAX_SONGS);
    if songs.len() > room {
        return Err(format!("The game has room for {room} songs and the playlists hold {}.", songs.len()));
    }

    let mut covers: Vec<&str> = Vec::new();
    for playlist in &playlists {
        for cover in playlist.shown_cover().into_iter().chain(playlist.songs.iter().filter_map(|s| s.cover.as_deref())) {
            if !covers.contains(&cover) {
                covers.push(cover);
            }
        }
    }
    if covers.len() > slots.covers.len() {
        return Err(format!("The game has room for {} different covers and the playlists use {}.", slots.covers.len(), covers.len()));
    }
    let mut pixels = Vec::new();
    for cover in &covers {
        let mut image = image::open(library::cover_path(cover)).map_err(|e| format!("Could not read a cover: {e}"))?.to_rgba8();
        if image.dimensions() != (COVER_SIZE, COVER_SIZE) {
            return Err("A saved cover has the wrong size. Choose it again.".into());
        }
        image.pixels_mut().for_each(|p| p.0.swap(0, 2));
        pixels.push(image.into_raw());
    }
    let texture = |cover: Option<&str>| {
        cover.and_then(|c| covers.iter().position(|have| *have == c)).map_or(FALLBACK_COVER, |at| slots.covers[at].0.as_str())
    };

    // the sound banks, built whole before anything in the game changes
    let mut banks: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (song, cue) in slots.cues.iter().take(songs.len()).enumerate() {
        banks.entry(cue.bank.as_str()).or_default().push(song);
    }
    let mut built = Vec::new();
    for (name, members) in &banks {
        let mut bank = Bank::parse(&original_bank(cooked, name, before.as_ref())?)?;
        let template = slots
            .cues
            .iter()
            .filter(|cue| cue.bank == *name)
            .map(|cue| cue.event.clone())
            .find(|event| bank.can_copy_song(event))
            .ok_or_else(|| format!("{name} has no song Hebnix can copy in this version of the game."))?;
        for &song in members {
            progress(format!("Converting {} ({} of {})", songs[song].title, song + 1, songs.len()));
            let samples = decode(&library::audio_path(&songs[song].file)).map_err(|e| format!("{}: {e}", songs[song].title))?;
            let seconds = (samples.len() / 2) as f64 / f64::from(RATE);
            bank.add_song(&template, &event_name(song), &wem(&samples, &marker(song)), seconds)?;
        }
        let bytes = bank.encode();
        Bank::validate_media_alignment(&bytes)?;
        built.push((name.to_string(), bytes));
    }

    let mut data = String::from("local CUES = {\n");
    for (song, cue) in slots.cues.iter().take(songs.len()).enumerate() {
        data += &format!("{{ {}, {}, {} }},\n", lua(&cue.path), lua(&cue.event), lua(event_name(song)));
    }
    data += "}\nlocal COVERS = {\n";
    let mut files = Vec::new();
    for (at, image) in pixels.iter().enumerate() {
        let (path, offset) = &slots.covers[at];
        // the digest makes a changed picture a changed patch
        data += &format!("{{ {}, {offset}, \"cover{at}\" }}, -- {}\n", lua(path), sha(image));
        files.push((format!("cover{at}"), image.as_slice()));
    }
    data += "}\nlocal PLAYLISTS = {\n";
    let mut song = 0;
    for playlist in &playlists {
        let shown = playlist.shown_cover();
        data += &format!(
            "{{ number = {}, label = {}, icon = {}, tracks = {{\n",
            // well past any instance number the game itself uses for this name
            5000 + playlist.id,
            lua(script_string(named(&playlist.name, "Playlist"))),
            lua(texture(shown)),
        );
        for track in &playlist.songs {
            data += &format!("  {{ cue = {}, icon = {} }},\n", lua(&slots.cues[song].path), lua(texture(track.cover.as_deref().or(shown))));
            song += 1;
        }
        data += "} },\n";
    }
    data += "}\nlocal TITLES = {\n";
    for (song, track) in songs.iter().enumerate() {
        data += &format!("{{ {}, {}, {} }},\n", lua(marker(song)), lua(script_string(named(&track.title, "Untitled"))), lua(script_string(&track.artist)));
    }
    data += "}\n";
    if !SOURCE.contains("--[[DATA]]") {
        return Err("The radio patch this build carries is damaged.".into());
    }
    let source = SOURCE.replacen("--[[DATA]]", &data, 1);

    progress("Writing the game files".into());
    let files: Vec<(&str, &[u8])> = files.iter().map(|(name, bytes)| (name.as_str(), *bytes)).collect();
    external_patch::install_with(cooked, ID, &source, &files).map_err(|error| match error.split_once("already hooked by external:") {
        Some((_, other)) => format!("The Dev patch '{other}' already changes the music player. Remove it in the Dev patches window first."),
        None => error,
    })?;
    let mut now = Installed { banks: BTreeMap::new(), library: library.fingerprint() };
    let written = built.iter().try_for_each(|(name, bytes)| {
        now.banks.insert(name.clone(), sha(bytes));
        write_atomic(&game_path::resolve(cooked, name), bytes)
    });
    // recorded before any error is returned, so Turn off can undo a half finished apply
    let mut record = now;
    for (name, hash) in before.iter().flat_map(|i| &i.banks) {
        if !record.banks.contains_key(name) && restore_bank(cooked, name, hash).is_err() {
            record.banks.insert(name.clone(), hash.clone());
        }
    }
    std::fs::create_dir_all(folder(cooked)).map_err(|e| e.to_string())?;
    write_atomic(&folder(cooked).join("installed.json"), &serde_json::to_vec(&record).map_err(|e| e.to_string())?)?;
    written
}

/// Put one bank back, unless the game has since replaced it.
fn restore_bank(cooked: &Path, name: &str, written: &str) -> Result<(), String> {
    let live = game_path::resolve(cooked, name);
    let backup = folder(cooked).join(format!("{name}.bak"));
    if std::fs::read(&live).is_ok_and(|bytes| sha(&bytes) == written) {
        write_atomic(&live, &std::fs::read(&backup).map_err(|e| format!("The backup of {name} is missing: {e}"))?)?;
    }
    let _ = std::fs::remove_file(backup);
    Ok(())
}

/// Turn the radio off: the patch out of the package and the stock banks back.
pub fn restore(cooked: &Path) -> Result<(), String> {
    let Some(state) = installed(cooked) else { return Ok(()) };
    game_closed()?;
    forget_stale(cooked);
    external_patch::remove(cooked, ID)?;
    for (name, hash) in &state.banks {
        restore_bank(cooked, name, hash)?;
    }
    let _ = std::fs::remove_dir_all(folder(cooked));
    Ok(())
}

/// Put the radio back after a verify or a game update replaced what Apply wrote.
pub fn reapply(cooked: &Path) -> Result<(), String> {
    let Some(state) = installed(cooked) else { return Ok(()) };
    let mut hashes = HashMap::new();
    for name in state.banks.keys() {
        hashes.insert(name, std::fs::read(game_path::resolve(cooked, name)).map(|b| sha(&b)).unwrap_or_default());
    }
    let banks_ok = state.banks.iter().all(|(name, hash)| hashes.get(name) == Some(hash));
    if banks_ok && external_patch::status(cooked, ID) == external_patch::Status::Installed {
        return Ok(());
    }
    enable(cooked, &Library::load()?, &|_| {})
}
