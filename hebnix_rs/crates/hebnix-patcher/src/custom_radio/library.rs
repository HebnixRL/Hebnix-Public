//! The player's playlists, kept in Hebnix's own folder: library.json, a copy of every
//! song under audio/ and every cover as a 256x256 PNG under covers/, named by content so
//! songs from one album share a file (and one of the game's spare covers).
use lofty::prelude::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// The game's covers are this wide and tall.
pub const COVER_SIZE: u32 = 256;
pub const AUDIO_TYPES: [&str; 4] = ["mp3", "wav", "flac", "ogg"];
pub const IMAGE_TYPES: [&str; 6] = ["png", "jpg", "jpeg", "webp", "bmp", "gif"];
/// The longest title, artist or playlist name kept.
const TEXT: usize = 120;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Song {
    pub id: u32,
    /// File name under audio/.
    pub file: String,
    pub title: String,
    pub artist: String,
    /// File name under covers/.
    pub cover: Option<String>,
    pub seconds: f32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Playlist {
    pub id: u32,
    pub name: String,
    pub cover: Option<String>,
    pub songs: Vec<Song>,
}

impl Playlist {
    /// The playlist's own cover, else its first song's.
    pub fn shown_cover(&self) -> Option<&str> {
        self.cover.as_deref().or_else(|| self.songs.iter().find_map(|s| s.cover.as_deref()))
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Library {
    last_id: u32,
    pub playlists: Vec<Playlist>,
}

pub fn folder() -> PathBuf {
    crate::config::base_dir().join("custom-radio")
}

pub fn audio_path(file: &str) -> PathBuf {
    folder().join("audio").join(file)
}

pub fn cover_path(file: &str) -> PathBuf {
    folder().join("covers").join(file)
}

/// Trim a name the player typed or a file carried.
pub fn clean(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(TEXT).collect()
}

impl Library {
    pub fn load() -> Result<Self, String> {
        let path = folder().join("library.json");
        match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| format!("{} is damaged: {e}", path.display())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error.to_string()),
        }
    }

    pub fn save(&self) -> Result<(), String> {
        std::fs::create_dir_all(folder()).map_err(|e| e.to_string())?;
        crate::upk_history::replace(&folder().join("library.json"), &serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?)
    }

    /// Changes when anything that reaches the game changes.
    pub fn fingerprint(&self) -> String {
        hex::encode(Sha256::digest(serde_json::to_vec(&self.playlists).unwrap_or_default()))
    }

    pub fn songs(&self) -> usize {
        self.playlists.iter().map(|p| p.songs.len()).sum()
    }

    /// Game memory the songs take as 48 kHz stereo PCM.
    pub fn memory_bytes(&self) -> u64 {
        self.playlists.iter().flat_map(|p| &p.songs).map(|s| (f64::from(s.seconds) * 48_000.0 * 4.0) as u64).sum()
    }

    fn next_id(&mut self) -> u32 {
        self.last_id += 1;
        self.last_id
    }

    pub fn playlist(&mut self, id: u32) -> Option<&mut Playlist> {
        self.playlists.iter_mut().find(|p| p.id == id)
    }

    pub fn song(&mut self, id: u32) -> Option<&mut Song> {
        self.playlists.iter_mut().flat_map(|p| &mut p.songs).find(|s| s.id == id)
    }

    pub fn add_playlist(&mut self, name: String) -> u32 {
        let id = self.next_id();
        self.playlists.push(Playlist { id, name, cover: None, songs: Vec::new() });
        id
    }

    /// Copy `source` into the library and read its title, artist, length and cover.
    pub fn import(&mut self, playlist: u32, source: &Path) -> Result<(), String> {
        let extension = source.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
        let name = source.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        if !AUDIO_TYPES.contains(&extension.as_str()) {
            return Err(format!("{name}: only MP3, WAV, FLAC and OGG files can be added."));
        }
        // refuse now what Apply could not decode later
        let file = std::fs::File::open(source).map_err(|e| format!("{name}: {e}"))?;
        rodio::Decoder::new(std::io::BufReader::new(file)).map_err(|e| format!("{name}: could not read the audio ({e})."))?;
        let tagged = lofty::read_from_path(source).map_err(|e| format!("{name}: {e}"))?;
        let tag = tagged.primary_tag().or_else(|| tagged.first_tag());
        let text = |value: Option<std::borrow::Cow<str>>| value.map(|v| clean(&v)).filter(|v| !v.trim().is_empty());
        let title = text(tag.and_then(|t| t.title())).unwrap_or_else(|| clean(&name));
        let artist = text(tag.and_then(|t| t.artist())).unwrap_or_default();
        let cover = tag.and_then(|t| t.pictures().first()).and_then(|p| store_cover(p.data()).ok());
        let seconds = tagged.properties().duration().as_secs_f32();
        let id = self.next_id();
        let file = format!("{id}.{extension}");
        std::fs::create_dir_all(folder().join("audio")).map_err(|e| e.to_string())?;
        std::fs::copy(source, audio_path(&file)).map_err(|e| format!("{name}: {e}"))?;
        self.playlist(playlist).ok_or("That playlist is gone.")?.songs.push(Song { id, file, title, artist, cover, seconds });
        Ok(())
    }

    pub fn remove_song(&mut self, id: u32) {
        for playlist in &mut self.playlists {
            playlist.songs.retain(|s| s.id != id);
        }
    }

    pub fn move_song(&mut self, id: u32, down: bool) {
        for playlist in &mut self.playlists {
            let Some(at) = playlist.songs.iter().position(|s| s.id == id) else { continue };
            let to = if down { at + 1 } else { at.wrapping_sub(1) };
            if to < playlist.songs.len() {
                playlist.songs.swap(at, to);
            }
        }
    }

    /// Delete the copied songs and covers nothing refers to any more.
    pub fn sweep(&self) {
        let songs: HashSet<&str> = self.playlists.iter().flat_map(|p| &p.songs).map(|s| s.file.as_str()).collect();
        let covers: HashSet<&str> = self
            .playlists
            .iter()
            .flat_map(|p| p.cover.as_deref().into_iter().chain(p.songs.iter().filter_map(|s| s.cover.as_deref())))
            .collect();
        for (dir, keep) in [("audio", songs), ("covers", covers)] {
            for entry in std::fs::read_dir(folder().join(dir)).into_iter().flatten().flatten() {
                if !entry.file_name().to_str().is_some_and(|name| keep.contains(name)) {
                    let _ = std::fs::remove_file(entry.path());
                }
            }
        }
    }
}

/// Crop `bytes` (any image) square, scale it to the game's cover size and keep it.
pub fn store_cover(bytes: &[u8]) -> Result<String, String> {
    let image = image::load_from_memory(bytes).map_err(|e| format!("Could not read that picture: {e}"))?;
    let small = image.resize_to_fill(COVER_SIZE, COVER_SIZE, image::imageops::FilterType::Lanczos3).to_rgba8();
    let mut png = std::io::Cursor::new(Vec::new());
    small.write_to(&mut png, image::ImageFormat::Png).map_err(|e| e.to_string())?;
    let png = png.into_inner();
    let file = format!("{}.png", &hex::encode(Sha256::digest(&png))[..16]);
    std::fs::create_dir_all(folder().join("covers")).map_err(|e| e.to_string())?;
    std::fs::write(cover_path(&file), png).map_err(|e| e.to_string())?;
    Ok(file)
}
