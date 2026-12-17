//! Startup music: the song the title screen plays, and its cover, swapped for any song the game
//! ships with a cover. The functions come from the external patch Hebnix carries,
//! ext-patches/startup-music.lua, installed through external_patch under its own id so a Dev
//! patches file never replaces it. The patch names its song and cover in two `local` lines;
//! `render_source` swaps in the chosen ones before it is installed. The choice is kept in
//! Backups/StartupMusic so a verify or a game update can put the same song back.
use super::external_patch;
use super::game_path;
use super::upk_package::UpkPackage;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;

const ID: &str = "startup-music";
const SOURCE: &str = include_str!("../../ext-patches/startup-music.lua");
const PACKAGE: &str = "TAGame.upk";
const DIR: &str = "StartupMusic";
const STATE: &str = "song.json";
/// The song and cover the patch file ships with.
const DEFAULT_SONG: &str = "MX_OST_Season24.PrimateAndNersha_Gravity_RLedit";
const DEFAULT_COVER: &str = "UI_MusicPlaylistThumbs.ArtistSingles.PrimateAndNersha_Gravity";
const COVERS: &str = "UI_MusicPlaylistThumbs.";
/// The cover for an old main-menu theme that has none of its own: the theme's default icon.
const FALLBACK_COVER: &str = "UI_MusicPlaylistThumbs.Monstercat2022";
/// How many rows the pages draw at once; the filter narrows the rest.
const SHOWN: usize = 1000;
/// Cover thumbnails are drawn this big (pixels) and kept as small PNGs.
const THUMB: u32 = 192;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Song {
    /// The AkSoundCue's path in TAGame.upk.
    pub cue: String,
    /// The cover texture's path in TAGame.upk.
    pub cover: String,
    pub title: String,
    /// The cover as a URL the pages can draw. Not saved.
    #[serde(skip)]
    pub image: Option<String>,
}

fn default_song() -> Song {
    Song { cue: DEFAULT_SONG.into(), cover: DEFAULT_COVER.into(), title: title_of(DEFAULT_SONG), image: None }
}

/// "MX_OST_Season24.PrimateAndNersha_Gravity_RLedit" -> "Primate And Nersha - Gravity".
fn title_of(cue: &str) -> String {
    let name = cue.rsplit('.').next().unwrap_or(cue);
    let name = strip_edit(name.strip_prefix("MX_").unwrap_or(name));
    let mut out = String::new();
    let chars: Vec<char> = name.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        if c == '_' {
            out.push_str(" - ");
            continue;
        }
        let before = i.checked_sub(1).map(|p| chars[p]);
        let after = chars.get(i + 1).copied();
        let word_start = c.is_uppercase()
            && before.is_some_and(|b| b != '_' && (b.is_lowercase() || b.is_ascii_digit() || (b.is_uppercase() && after.is_some_and(char::is_lowercase))));
        if word_start {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

/// The name without a trailing "_RLedit" (any case).
fn strip_edit(name: &str) -> &str {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with("_rledit") { &name[..name.len() - "_rledit".len()] } else { name }
}

fn is_rl_edit(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with("_rledit")
}

/// Object paths go into Lua source, so only plain path characters are accepted.
fn valid_path(path: &str) -> bool {
    !path.is_empty() && path.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

/// The patch source with `song` named in it.
fn render_source(song: &Song) -> Result<String, String> {
    if !valid_path(&song.cue) || !valid_path(&song.cover) {
        return Err("That song has a name Hebnix can't use.".into());
    }
    let (cue_line, cover_line) = (format!("local SONG = \"{DEFAULT_SONG}\""), format!("local COVER = \"{DEFAULT_COVER}\""));
    if !SOURCE.contains(&cue_line) || !SOURCE.contains(&cover_line) {
        return Err("The startup music patch this build carries is damaged.".into());
    }
    Ok(SOURCE
        .replacen(&cue_line, &format!("local SONG = \"{}\"", song.cue), 1)
        .replacen(&cover_line, &format!("local COVER = \"{}\"", song.cover), 1))
}

/// Every song with a cover in the live package: a cue whose name (without "_RLedit") matches a
/// texture in UI_MusicPlaylistThumbs. The radio edit is preferred, as the stock title tracks use it.
pub fn scan(cooked: &Path) -> Result<Vec<Song>, String> {
    let _lock = super::profile_pictures::PACKAGE_EDIT.lock().map_err(|e| e.to_string())?;
    let upk = UpkPackage::load(&game_path::resolve(cooked, PACKAGE))?;
    // cover texture by lower-cased song name; a single's own cover beats an album's
    let mut covers: HashMap<String, Vec<String>> = HashMap::new();
    let mut cover_export: HashMap<String, usize> = HashMap::new();
    let mut cues: Vec<(String, String)> = Vec::new();
    for (i, entry) in upk.exports.iter().enumerate() {
        // class_of writes an instance-suffixed name ("Texture2D_-2") for most objects
        let class = upk.class_of(entry);
        let class = super::upk_package::strip(&class);
        if class != "AkSoundCue" && class != "Texture2D" {
            continue;
        }
        let path = upk.asset_path(i as i32 + 1);
        if class == "AkSoundCue" {
            if path.starts_with("MX_") {
                let name = path.rsplit('.').next().unwrap_or(&path).to_owned();
                cues.push((path, name));
            }
        } else if let Some(rest) = path.strip_prefix(COVERS) {
            let name = rest.rsplit('.').next().unwrap_or(rest).to_ascii_lowercase();
            cover_export.insert(path.clone(), i);
            covers.entry(name).or_default().push(path);
        }
    }
    let mut chosen: HashMap<String, (String, String)> = HashMap::new();
    cues.sort();
    for (path, name) in cues {
        let key = strip_edit(name.strip_prefix("MX_").unwrap_or(&name)).to_ascii_lowercase();
        let pick = |options: &Vec<String>| options.iter().find(|c| c.contains(".ArtistSingles.")).or_else(|| options.first()).cloned().unwrap_or_default();
        let cover = match covers.get(&key) {
            Some(options) => pick(options),
            // an old main-menu theme: a cover named like it with a suffix ("..._VIP"), else the default
            None if path.starts_with("MX_MainMenu.") => covers.iter()
                .filter(|(cover_name, _)| cover_name.starts_with(&key))
                .min_by_key(|(cover_name, _)| cover_name.len())
                .map_or_else(|| FALLBACK_COVER.to_owned(), |(_, options)| pick(options)),
            None => continue,
        };
        match chosen.get(&key) {
            Some((have, _)) if is_rl_edit(have.rsplit('.').next().unwrap_or(have)) || !is_rl_edit(&name) => {}
            _ => { chosen.insert(key, (path, cover)); }
        }
    }
    let mut songs: Vec<Song> = chosen
        .into_values()
        // the patch looks both up by path, and a path with two matches is refused
        .filter(|(cue, cover)| valid_path(cue) && valid_path(cover) && upk.find_objects(cue).len() == 1 && upk.find_objects(cover).len() == 1)
        .map(|(cue, cover)| Song { title: title_of(&cue), cue, cover, image: None })
        .collect();
    // one decode per cover; the fallback cover is shared by many songs
    let directory = game_path::resolve(cooked, PACKAGE).parent().map(Path::to_path_buf).unwrap_or_else(|| cooked.to_path_buf());
    let mut images: HashMap<String, Option<String>> = HashMap::new();
    for song in &mut songs {
        song.image = images.entry(song.cover.clone()).or_insert_with(|| {
            let entry = upk.exports.get(*cover_export.get(&song.cover)?)?;
            let pixels = super::cosmetic_thumbnail::texture(&upk, entry, &directory).ok()?;
            let small = image::DynamicImage::ImageRgba8(pixels).thumbnail(THUMB, THUMB).to_rgba8();
            crate::ui::browser::image_url(&super::cosmetic_thumbnail::preview_png(small).ok()?)
        }).clone();
    }
    songs.sort_by_key(|song| song.title.to_lowercase());
    Ok(songs)
}

fn state_path(backups: &Path) -> std::path::PathBuf {
    backups.join(DIR).join(STATE)
}

/// The song the patch is set to, if it is on.
pub fn current(backups: &Path) -> Option<Song> {
    serde_json::from_slice(&std::fs::read(state_path(backups)).ok()?).ok()
}

pub fn enable(cooked: &Path, song: &Song) -> Result<(), String> {
    let source = render_source(song)?;
    external_patch::install(cooked, ID, &source).map_err(|error| {
        match error.split_once("already hooked by external:") {
            Some((_, other)) => format!("The Dev patch '{other}' already changes these functions. Remove it in the Dev patches window first."),
            None => error,
        }
    })?;
    let path = state_path(&cooked.join("Backups"));
    std::fs::create_dir_all(path.parent().unwrap_or(cooked)).map_err(|e| e.to_string())?;
    std::fs::write(path, serde_json::to_vec(song).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

pub fn restore(cooked: &Path, backups: &Path) -> Result<(), String> {
    external_patch::remove(cooked, ID)?;
    let _ = std::fs::remove_dir_all(backups.join(DIR));
    Ok(())
}

/// Put the song back after a verify or another feature rewrote TAGame.upk, and move it to the
/// patch this build carries.
pub(crate) fn reapply(cooked: &Path) -> Result<(), String> {
    let Some(song) = current(&cooked.join("Backups")) else { return Ok(()) };
    external_patch::reapply(cooked, ID, &render_source(&song)?)
}

enum Songs {
    Unloaded,
    Loading(std::sync::mpsc::Receiver<Result<Vec<Song>, String>>),
    Ready(Vec<Song>),
    Failed(String),
}

/// Page state: the song list, the pick and the job writing the package.
pub struct State {
    songs: Songs,
    selected: Option<String>,
    filter: String,
    job: Option<std::sync::mpsc::Receiver<Result<String, String>>>,
    status: String,
}

impl Default for State {
    fn default() -> Self {
        Self { songs: Songs::Unloaded, selected: None, filter: String::new(), job: None, status: String::new() }
    }
}

impl State {
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    fn poll(&mut self, ctx: &eframe::egui::Context, cooked: &Path, backups: &Path) {
        if matches!(self.songs, Songs::Unloaded) {
            let cooked = cooked.to_path_buf();
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || { let _ = tx.send(scan(&cooked)); });
            self.songs = Songs::Loading(rx);
        }
        if let Songs::Loading(rx) = &self.songs {
            match rx.try_recv() {
                Ok(Ok(songs)) => self.songs = Songs::Ready(songs),
                Ok(Err(error)) => self.songs = Songs::Failed(error),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.songs = Songs::Failed("The song list could not be read.".into()),
                Err(std::sync::mpsc::TryRecvError::Empty) => ctx.request_repaint(),
            }
        }
        if self.selected.is_none() {
            self.selected = Some(current(backups).map_or_else(|| DEFAULT_SONG.to_owned(), |song| song.cue));
        }
        if let Some(job) = &self.job {
            match job.try_recv() {
                Ok(result) => {
                    self.status = result.unwrap_or_else(|e| e);
                    self.job = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.job = None,
                Err(std::sync::mpsc::TryRecvError::Empty) => ctx.request_repaint(),
            }
        }
    }

    fn songs(&self) -> &[Song] {
        match &self.songs { Songs::Ready(songs) => songs, _ => &[] }
    }

    /// The songs the filter lets through, the picked one kept in view.
    fn visible(&self) -> Vec<&Song> {
        let words: Vec<String> = self.filter.to_lowercase().split_whitespace().map(str::to_owned).collect();
        self.songs().iter().filter(|song| {
            let title = song.title.to_lowercase();
            words.iter().all(|word| title.contains(word))
        }).collect()
    }

    fn start(&mut self, cooked: &Path, restore_stock: bool) {
        use crate::i18n::{t, t_args};
        if self.busy() { return; }
        let song = if restore_stock {
            None
        } else {
            let cue = self.selected.clone().unwrap_or_else(|| DEFAULT_SONG.to_owned());
            let found = self.songs().iter().find(|song| song.cue == cue).cloned()
                .or_else(|| (cue == DEFAULT_SONG).then(default_song));
            match found {
                Some(song) => Some(song),
                None => return,
            }
        };
        let cooked = cooked.to_path_buf();
        let backups = cooked.join("Backups");
        let (tx, rx) = std::sync::mpsc::channel();
        self.job = Some(rx);
        self.status.clear();
        std::thread::spawn(move || {
            let result = match song {
                Some(song) => enable(&cooked, &song).map(|_| t_args("startup-music-applied", &[("song", song.title.into())])),
                None => restore(&cooked, &backups).map(|_| t("startup-music-restored")),
            };
            let _ = tx.send(result);
        });
    }

    /// An action from the web page: "select" (cue), "filter" (text), "apply" or "restore".
    pub(crate) fn web_run(&mut self, cooked: &Path, key: &str, value: &serde_json::Value) {
        match (key, value) {
            ("select", serde_json::Value::String(cue)) => self.selected = Some(cue.clone()),
            ("filter", serde_json::Value::String(text)) => self.filter = text.clone(),
            ("apply", _) => self.start(cooked, false),
            ("restore", _) => self.start(cooked, true),
            _ => {}
        }
    }

    pub(crate) fn web_snapshot(&mut self, ctx: &eframe::egui::Context, cooked: &Path) -> serde_json::Value {
        use crate::i18n::{t, t_args};
        let backups = cooked.join("Backups");
        self.poll(ctx, cooked, &backups);
        let active = current(&backups);
        let visible = self.visible();
        let total = visible.len();
        let rows: Vec<_> = visible.iter().take(SHOWN).map(|song| serde_json::json!({ "cue": song.cue, "title": song.title, "image": song.image })).collect();
        let status = if !self.status.is_empty() {
            self.status.clone()
        } else if let Some(song) = &active {
            t_args("startup-music-active", &[("song", song.title.clone().into())])
        } else {
            String::new()
        };
        serde_json::json!({
            "page": "startup-music",
            "title": t("startup-music-title"), "description": t("startup-music-description"),
            "songs": rows, "total": total, "shown": SHOWN,
            "selected": self.selected, "filter": self.filter, "active": active.is_some(),
            "loading": matches!(self.songs, Songs::Loading(_) | Songs::Unloaded),
            "error": if let Songs::Failed(error) = &self.songs { error.as_str() } else { "" },
            "busy": self.busy(), "status": status,
            "labels": {
                "search": t("startup-music-search"), "apply": t("startup-music-apply"), "restore": t("startup-music-restore"),
                "loading": t("startup-music-loading"), "none": t("startup-music-none"),
                "more": t_args("startup-music-more", &[("count", (total.saturating_sub(SHOWN) as i64).into())]),
            },
        })
    }

    pub fn render(&mut self, ui: &mut eframe::egui::Ui, cooked: &Path, backups: &Path) {
        use crate::i18n::{t, t_args};
        use eframe::egui;
        self.poll(ui.ctx(), cooked, backups);
        ui.heading(t("startup-music-title"));
        ui.label(t("startup-music-description"));
        ui.add_space(8.0);
        let busy = self.busy();
        ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text(t("startup-music-search")).desired_width(f32::INFINITY));
        let visible: Vec<(String, String, Option<String>)> = self.visible().iter().take(SHOWN).map(|song| (song.cue.clone(), song.title.clone(), song.image.clone())).collect();
        let total = self.visible().len();
        let mut picked = None;
        egui::ScrollArea::vertical().id_salt("startup_music_songs").max_height(420.0).show(ui, |ui| {
            if matches!(self.songs, Songs::Loading(_)) {
                ui.horizontal(|ui| { ui.spinner(); ui.label(t("startup-music-loading")); });
            }
            ui.horizontal_wrapped(|ui| {
                for (cue, title, image) in &visible {
                    let selected = self.selected.as_deref() == Some(cue.as_str());
                    if song_tile(ui, title, image.as_deref(), selected, !busy) {
                        picked = Some(cue.clone());
                    }
                }
            });
            if total == 0 && !matches!(self.songs, Songs::Loading(_)) {
                ui.label(egui::RichText::new(t("startup-music-none")).weak());
            }
            if total > visible.len() {
                ui.label(egui::RichText::new(t_args("startup-music-more", &[("count", (total - visible.len()).into())])).weak());
            }
        });
        if let Some(cue) = picked { self.selected = Some(cue); }
        if let Songs::Failed(error) = &self.songs { ui.label(error); }
        ui.add_space(8.0);
        let active = current(backups).is_some();
        ui.horizontal(|ui| {
            if ui.add_enabled(!busy && self.selected.is_some(), egui::Button::new(t("startup-music-apply"))).clicked() {
                self.start(cooked, false);
            }
            if ui.add_enabled(!busy && active, egui::Button::new(t("startup-music-restore"))).clicked() {
                self.start(cooked, true);
            }
            if busy { ui.spinner(); }
        });
        let status = if !self.status.is_empty() {
            self.status.clone()
        } else {
            current(backups).map(|song| t_args("startup-music-active", &[("song", song.title.into())])).unwrap_or_default()
        };
        if !status.is_empty() { ui.label(status); }
    }
}

/// A catalog tile: the cover above the title.
fn song_tile(ui: &mut eframe::egui::Ui, title: &str, image: Option<&str>, selected: bool, enabled: bool) -> bool {
    use eframe::egui;
    let accent = ui.visuals().selection.stroke.color;
    let size = egui::vec2(120.0, 150.0);
    let (rect, response) = ui.allocate_exact_size(size, if enabled { egui::Sense::click() } else { egui::Sense::hover() });
    let line = if selected { accent } else { ui.visuals().widgets.noninteractive.bg_stroke.color };
    let fill = if selected {
        accent.gamma_multiply(0.45)
    } else if response.hovered() && enabled {
        ui.visuals().widgets.hovered.weak_bg_fill
    } else {
        egui::Color32::TRANSPARENT
    };
    ui.painter().rect(rect, 6.0, fill, egui::Stroke::new(1.0, line), egui::StrokeKind::Inside);
    if let Some(url) = image {
        let art = egui::Rect::from_min_size(rect.min + egui::vec2(10.0, 6.0), egui::vec2(100.0, 100.0));
        // painted in place: ui.put would move the wrapped row's cursor and stagger the tiles
        egui::Image::from_uri(url.to_owned()).fit_to_exact_size(art.size()).paint_at(ui, art);
    }
    let color = if enabled { ui.visuals().text_color() } else { ui.visuals().weak_text_color() };
    let text = ui.painter().layout(title.to_owned(), egui::FontId::proportional(12.0), color, size.x - 10.0);
    let at = egui::pos2(rect.center().x - text.size().x / 2.0, rect.bottom() - 40.0);
    ui.painter().with_clip_rect(rect).galley(at, text, color);
    response.on_hover_text(title).clicked() && enabled
}
