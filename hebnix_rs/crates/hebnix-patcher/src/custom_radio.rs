//! Custom Radio: the player's own playlists in Rocket League's music player, each with a
//! cover, and songs with their own title, artist and cover. `library` keeps them, `install`
//! puts them into the game. This is the page: egui here, and a snapshot the web page draws.
mod install;
pub mod library;

use crate::i18n::{t, t_args};
use eframe::egui;
use library::{AUDIO_TYPES, IMAGE_TYPES, Library, Playlist};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc;

pub use install::{MAX_SONGS, reapply, restore};

/// Game memory past which the page warns: what a player anthem bank may hold.
const WARN_BYTES: u64 = 256 * 1024 * 1024;

enum Message {
    Progress(String),
    Done(Result<String, String>),
}

#[derive(Default)]
pub struct State {
    /// None until first shown; an error if library.json can't be read, so it is never overwritten.
    library: Option<Result<Library, String>>,
    selected: u32,
    /// The song whose details are open.
    editing: u32,
    /// The playlist waiting for a second click on Delete.
    deleting: u32,
    job: Option<mpsc::Receiver<Message>>,
    status: String,
    /// Cover file name to a URL the pages can draw. Files are named by content.
    images: HashMap<String, Option<String>>,
    /// (applied, changed since), read when something changed.
    applied: Option<(PathBuf, bool, bool)>,
}

fn length(seconds: f32) -> String {
    let seconds = seconds.round() as u32;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

fn pick_key(action: &str, id: u32) -> String {
    format!("custom-radio/{action}/{id}")
}

fn pick_image(key: &str) -> Option<PathBuf> {
    crate::file_pick::file(key, rfd::FileDialog::new().add_filter("Images", &IMAGE_TYPES))
}

impl State {
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    fn poll(&mut self, ctx: &egui::Context, cooked: &Path) {
        if self.library.is_none() {
            let library = Library::load();
            if let Ok(library) = &library {
                self.selected = library.playlists.first().map_or(0, |p| p.id);
            }
            self.library = Some(library);
        }
        while let Some(job) = &self.job {
            match job.try_recv() {
                Ok(Message::Progress(text)) => self.status = text,
                Ok(Message::Done(result)) => {
                    self.status = result.unwrap_or_else(|e| e);
                    self.job = None;
                    self.applied = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.job = None;
                    self.applied = None;
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(100));
                    break;
                }
            }
        }
        if self.applied.as_ref().is_none_or(|(path, ..)| path != cooked)
            && let Some(Ok(library)) = &self.library
        {
            let (on, stale) = install::state(cooked, library);
            self.applied = Some((cooked.to_path_buf(), on, stale));
        }
    }

    fn library(&self) -> Option<&Library> {
        self.library.as_ref().and_then(|l| l.as_ref().ok())
    }

    fn image(&mut self, file: Option<&str>) -> Option<String> {
        let file = file?;
        self.images
            .entry(file.to_owned())
            .or_insert_with(|| crate::browser::image_url(&std::fs::read(library::cover_path(file)).ok()?))
            .clone()
    }

    /// Change the library, save it and note that the game is now behind.
    fn edit(&mut self, change: impl FnOnce(&mut Library) -> Result<(), String>) {
        let Some(Ok(library)) = &mut self.library else { return };
        // what was added before an error is kept
        let result = change(library);
        let saved = library.save();
        if saved.is_ok() {
            library.sweep();
        }
        self.status = result.and(saved).err().unwrap_or_default();
        self.applied = None;
    }

    fn add_songs(&mut self, playlist: u32, paths: Vec<PathBuf>) {
        self.edit(|library| {
            let mut problems = Vec::new();
            for path in paths {
                if let Err(error) = library.import(playlist, &path) {
                    problems.push(error);
                }
            }
            if problems.is_empty() { Ok(()) } else { Err(problems.join("\n")) }
        });
    }

    fn run(&mut self, cooked: &Path, turn_on: bool) {
        if self.busy() {
            return;
        }
        let Some(library) = self.library().cloned() else { return };
        let cooked = cooked.to_path_buf();
        let (tx, rx) = mpsc::channel();
        self.job = Some(rx);
        self.status = t("custom-radio-working");
        let (applied, off) = (t("custom-radio-applied"), t("custom-radio-restored"));
        std::thread::spawn(move || {
            let progress = |text: String| drop(tx.send(Message::Progress(text)));
            let result = if turn_on {
                install::enable(&cooked, &library, &progress).map(|_| applied)
            } else {
                install::restore(&cooked).map(|_| off)
            };
            let _ = tx.send(Message::Done(result));
        });
    }

    /// One thing the player did, on either page. `id` is the playlist or song it was done to.
    fn act(&mut self, cooked: &Path, action: &str, id: u32, text: &str) {
        if self.busy() {
            return;
        }
        if action != "delete" {
            self.deleting = 0;
        }
        let text = library::clean(text);
        match action {
            "select" => self.selected = id,
            "open" => self.editing = if self.editing == id { 0 } else { id },
            "new" => {
                let name = t_args("custom-radio-default-name", &[("number", (self.library().map_or(0, |l| l.playlists.len()) as i64 + 1).into())]);
                let mut added = 0;
                self.edit(|library| {
                    added = library.add_playlist(name);
                    Ok(())
                });
                self.selected = added;
            }
            "name" => self.edit(|l| {
                l.playlist(id).ok_or("That playlist is gone.")?.name = text;
                Ok(())
            }),
            "delete" => {
                if self.deleting != id {
                    self.deleting = id;
                    return;
                }
                self.deleting = 0;
                self.edit(|l| {
                    l.playlists.retain(|p| p.id != id);
                    Ok(())
                });
                self.selected = self.library().and_then(|l| l.playlists.first()).map_or(0, |p| p.id);
            }
            "add" => {
                let dialog = rfd::FileDialog::new().add_filter("Audio", &AUDIO_TYPES);
                if let Some(paths) = crate::file_pick::files(&pick_key(action, id), dialog) {
                    self.add_songs(id, paths);
                }
            }
            "playlist_cover" => {
                if let Some(path) = pick_image(&pick_key(action, id)) {
                    self.edit(|l| {
                        let cover = library::store_cover(&std::fs::read(path).map_err(|e| e.to_string())?)?;
                        l.playlist(id).ok_or("That playlist is gone.")?.cover = Some(cover);
                        Ok(())
                    });
                }
            }
            "song_cover" => {
                if let Some(path) = pick_image(&pick_key(action, id)) {
                    self.edit(|l| {
                        let cover = library::store_cover(&std::fs::read(path).map_err(|e| e.to_string())?)?;
                        l.song(id).ok_or("That song is gone.")?.cover = Some(cover);
                        Ok(())
                    });
                }
            }
            "playlist_cover_clear" => self.edit(|l| {
                l.playlist(id).ok_or("That playlist is gone.")?.cover = None;
                Ok(())
            }),
            "song_cover_clear" => self.edit(|l| {
                l.song(id).ok_or("That song is gone.")?.cover = None;
                Ok(())
            }),
            "title" => self.edit(|l| {
                l.song(id).ok_or("That song is gone.")?.title = text;
                Ok(())
            }),
            "artist" => self.edit(|l| {
                l.song(id).ok_or("That song is gone.")?.artist = text;
                Ok(())
            }),
            "remove" => self.edit(|l| {
                l.remove_song(id);
                Ok(())
            }),
            "up" | "down" => self.edit(|l| {
                l.move_song(id, action == "down");
                Ok(())
            }),
            "apply" => self.run(cooked, true),
            "restore" => self.run(cooked, false),
            _ => {}
        }
    }

    pub fn web_run(&mut self, cooked: &Path, key: &str, value: &Value) {
        let id = value["id"].as_u64().and_then(|id| u32::try_from(id).ok()).unwrap_or(0);
        self.act(cooked, key, id, value["text"].as_str().unwrap_or_default());
    }

    fn memory_text(&self) -> (String, bool) {
        let (songs, bytes) = self.library().map_or((0, 0), |l| (l.songs(), l.memory_bytes()));
        let warn = bytes > WARN_BYTES;
        let key = if warn { "custom-radio-memory-warn" } else { "custom-radio-memory" };
        let text = t_args(key, &[("songs", (songs as i64).into()), ("size", ((bytes / (1024 * 1024)) as i64).into())]);
        (text, warn)
    }

    fn status_text(&self) -> String {
        match &self.applied {
            _ if !self.status.is_empty() => self.status.clone(),
            Some((_, true, true)) => t("custom-radio-stale"),
            Some((_, true, false)) => t("custom-radio-on"),
            _ => String::new(),
        }
    }

    fn selected_playlist(&self) -> Option<Playlist> {
        self.library()?.playlists.iter().find(|p| p.id == self.selected).cloned()
    }

    pub fn web_snapshot(&mut self, ctx: &egui::Context, cooked: &Path) -> Value {
        self.poll(ctx, cooked);
        let playlists: Vec<Playlist> = self.library().map(|l| l.playlists.clone()).unwrap_or_default();
        let rows: Vec<_> = playlists
            .iter()
            .map(|p| json!({ "id": p.id, "name": p.name, "count": p.songs.len(), "image": self.image(p.shown_cover()) }))
            .collect();
        let open = self.selected_playlist().map(|p| {
            let songs: Vec<_> = p
                .songs
                .iter()
                .map(|s| {
                    json!({
                        "id": s.id, "title": s.title, "artist": s.artist, "length": length(s.seconds),
                        "image": self.image(s.cover.as_deref().or(p.shown_cover())), "ownCover": s.cover.is_some(),
                    })
                })
                .collect();
            let seconds = p.songs.iter().map(|s| s.seconds).sum();
            let summary = t_args("custom-radio-summary", &[("songs", (p.songs.len() as i64).into()), ("length", length(seconds).into())]);
            json!({ "id": p.id, "name": p.name, "summary": summary, "image": self.image(p.shown_cover()), "ownCover": p.cover.is_some(), "songs": songs })
        });
        let (memory, warn) = self.memory_text();
        let labels: serde_json::Map<String, Value> = [
            ("newPlaylist", "new"), ("name", "name"), ("add", "add"), ("apply", "apply"), ("restore", "restore"),
            ("cover", "cover"), ("coverClear", "cover-clear"), ("delete", "delete"), ("deleteConfirm", "delete-confirm"),
            ("title", "song-title"), ("artist", "song-artist"), ("remove", "remove"), ("up", "up"), ("down", "down"),
            ("edit", "edit"), ("noPlaylist", "no-playlist"), ("noSongs", "no-songs"),
        ]
        .into_iter()
        .map(|(name, key)| (name.to_owned(), Value::String(t(&format!("custom-radio-{key}")))))
        .collect();
        json!({
            "page": "custom-radio",
            "title": t("custom-radio-title"), "description": t("custom-radio-description"),
            "playlists": rows, "playlist": open, "selected": self.selected, "editing": self.editing,
            "deleting": self.deleting, "memory": memory, "warn": warn,
            "active": self.applied.as_ref().is_some_and(|(_, on, _)| *on),
            "error": self.library.as_ref().and_then(|l| l.as_ref().err()),
            "busy": self.busy(), "status": self.status_text(), "labels": labels,
        })
    }

    pub fn render(&mut self, ui: &mut egui::Ui, cooked: &Path) {
        // a track's buttons stay near its title on a wide window
        let size = egui::vec2(ui.available_width().min(860.0), ui.available_height());
        ui.allocate_ui_with_layout(size, egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.set_max_width(size.x);
            self.page(ui, cooked);
        });
    }

    fn page(&mut self, ui: &mut egui::Ui, cooked: &Path) {
        self.poll(ui.ctx(), cooked);
        ui.heading(t("custom-radio-title"));
        ui.label(t("custom-radio-description"));
        ui.add_space(8.0);
        if let Some(Err(error)) = &self.library {
            ui.colored_label(ui.visuals().error_fg_color, error);
            return;
        }
        let busy = self.busy();
        let mut actions: Vec<(&'static str, u32, String)> = Vec::new();
        let active = self.applied.as_ref().is_some_and(|(_, on, _)| *on);
        let has_songs = self.library().is_some_and(|l| l.songs() > 0);
        ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(!busy && has_songs, egui::Button::new(egui::RichText::new(t("custom-radio-apply")).strong())).clicked() {
                actions.push(("apply", 0, String::new()));
            }
            if ui.add_enabled(!busy && active, egui::Button::new(t("custom-radio-restore"))).clicked() {
                actions.push(("restore", 0, String::new()));
            }
            if busy {
                ui.spinner();
            }
            ui.label(self.status_text());
        });
        let (memory, warn) = self.memory_text();
        let color = if warn { ui.visuals().warn_fg_color } else { ui.visuals().weak_text_color() };
        ui.label(egui::RichText::new(memory).small().color(color));
        ui.separator();

        let playlists: Vec<(u32, String, usize, Option<String>)> = self
            .library()
            .map(|l| l.playlists.clone())
            .unwrap_or_default()
            .iter()
            .map(|p| (p.id, p.name.clone(), p.songs.len(), self.image(p.shown_cover())))
            .collect();
        let open = self.selected_playlist();
        ui.add_enabled_ui(!busy, |ui| {
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(egui::vec2(190.0, 0.0), egui::Layout::top_down_justified(egui::Align::Min), |ui| {
                    ui.set_width(190.0);
                    for (id, name, count, image) in &playlists {
                        if playlist_row(ui, name, *count, image.as_deref(), *id == self.selected) {
                            actions.push(("select", *id, String::new()));
                        }
                    }
                    if ui.button(t("custom-radio-new")).clicked() {
                        actions.push(("new", 0, String::new()));
                    }
                });
                ui.separator();
                ui.vertical(|ui| match &open {
                    Some(playlist) => self.render_playlist(ui, playlist, &mut actions),
                    None => {
                        ui.label(egui::RichText::new(t("custom-radio-no-playlist")).weak());
                    }
                });
            });
        });

        // files dropped on the window (Wayland does not offer this)
        let dropped: Vec<PathBuf> = ui.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
        if !dropped.is_empty() && !busy && open.is_some() {
            self.add_songs(self.selected, dropped);
        }
        for (action, id, text) in actions {
            self.act(cooked, action, id, &text);
        }
    }

    fn render_playlist(&mut self, ui: &mut egui::Ui, playlist: &Playlist, actions: &mut Vec<(&'static str, u32, String)>) {
        let id = playlist.id;
        let shown = self.image(playlist.shown_cover());
        ui.horizontal(|ui| {
            cover(ui, shown.as_deref(), 112.0);
            ui.vertical(|ui| {
                let mut name = playlist.name.clone();
                if ui.add(egui::TextEdit::singleline(&mut name).font(egui::TextStyle::Heading).desired_width(280.0)).changed() {
                    actions.push(("name", id, name));
                }
                let seconds = playlist.songs.iter().map(|s| s.seconds).sum();
                let summary = t_args("custom-radio-summary", &[("songs", (playlist.songs.len() as i64).into()), ("length", length(seconds).into())]);
                ui.label(egui::RichText::new(summary).weak());
                ui.horizontal_wrapped(|ui| {
                    if ui.button(t("custom-radio-cover")).clicked() || crate::file_pick::ready(&pick_key("playlist_cover", id)) {
                        actions.push(("playlist_cover", id, String::new()));
                    }
                    if playlist.cover.is_some() && ui.button(t("custom-radio-cover-clear")).clicked() {
                        actions.push(("playlist_cover_clear", id, String::new()));
                    }
                    let label = if self.deleting == id { "custom-radio-delete-confirm" } else { "custom-radio-delete" };
                    if ui.button(t(label)).clicked() {
                        actions.push(("delete", id, String::new()));
                    }
                });
            });
        });
        ui.add_space(8.0);
        if ui.button(t("custom-radio-add")).clicked() || crate::file_pick::ready(&pick_key("add", id)) {
            actions.push(("add", id, String::new()));
        }
        if playlist.songs.is_empty() {
            ui.label(egui::RichText::new(t("custom-radio-no-songs")).weak());
        }
        egui::ScrollArea::vertical().id_salt(("custom_radio_songs", id)).max_height(ui.available_height().max(440.0)).show(ui, |ui| {
            for (at, song) in playlist.songs.iter().enumerate() {
                let image = self.image(song.cover.as_deref().or(playlist.shown_cover()));
                // buttons are placed first, from the right, so the title gets what is left
                // however wide the theme makes them; a row can never grow the list
                let size = egui::vec2(ui.available_width(), 40.0);
                ui.allocate_ui_with_layout(size, egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("🗑").on_hover_text(t("custom-radio-remove")).clicked() {
                        actions.push(("remove", song.id, String::new()));
                    }
                    if ui.add_enabled(at + 1 < playlist.songs.len(), egui::Button::new("⏷").small()).on_hover_text(t("custom-radio-down")).clicked() {
                        actions.push(("down", song.id, String::new()));
                    }
                    if ui.add_enabled(at > 0, egui::Button::new("⏶").small()).on_hover_text(t("custom-radio-up")).clicked() {
                        actions.push(("up", song.id, String::new()));
                    }
                    if ui.button(t("custom-radio-edit")).clicked() {
                        actions.push(("open", song.id, String::new()));
                    }
                    ui.label(egui::RichText::new(length(song.seconds)).weak());
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        cover(ui, image.as_deref(), 40.0);
                        ui.vertical(|ui| {
                            ui.add(egui::Label::new(&song.title).truncate());
                            ui.add(egui::Label::new(egui::RichText::new(&song.artist).small().weak()).truncate());
                        });
                    });
                });
                let choosing = crate::file_pick::ready(&pick_key("song_cover", song.id));
                if self.editing == song.id || choosing {
                    ui.indent(("custom_radio_edit", song.id), |ui| {
                        egui::Grid::new(("custom_radio_fields", song.id)).num_columns(2).show(ui, |ui| {
                            for (action, label, value) in [("title", "custom-radio-song-title", &song.title), ("artist", "custom-radio-song-artist", &song.artist)] {
                                ui.label(t(label));
                                let mut value = value.clone();
                                if ui.add(egui::TextEdit::singleline(&mut value).desired_width(260.0)).changed() {
                                    actions.push((action, song.id, value));
                                }
                                ui.end_row();
                            }
                        });
                        ui.horizontal(|ui| {
                            if ui.button(t("custom-radio-cover")).clicked() || choosing {
                                actions.push(("song_cover", song.id, String::new()));
                            }
                            if song.cover.is_some() && ui.button(t("custom-radio-cover-clear")).clicked() {
                                actions.push(("song_cover_clear", song.id, String::new()));
                            }
                        });
                    });
                }
                ui.separator();
            }
        });
    }
}

/// A cover, or an empty square where there is none.
fn cover(ui: &mut egui::Ui, image: Option<&str>, size: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(size), egui::Sense::hover());
    match image {
        Some(url) => egui::Image::from_uri(url.to_owned()).fit_to_exact_size(rect.size()).paint_at(ui, rect),
        None => {
            ui.painter().rect_filled(rect, 4.0, ui.visuals().widgets.noninteractive.bg_stroke.color);
        }
    }
}

fn playlist_row(ui: &mut egui::Ui, name: &str, count: usize, image: Option<&str>, selected: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 44.0), egui::Sense::click());
    let fill = if selected {
        ui.visuals().selection.bg_fill.gamma_multiply(0.45)
    } else if response.hovered() {
        ui.visuals().widgets.hovered.weak_bg_fill
    } else {
        egui::Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, 6.0, fill);
    let art = egui::Rect::from_min_size(rect.min + egui::vec2(4.0, 4.0), egui::Vec2::splat(36.0));
    match image {
        Some(url) => egui::Image::from_uri(url.to_owned()).fit_to_exact_size(art.size()).paint_at(ui, art),
        None => {
            ui.painter().rect_filled(art, 4.0, ui.visuals().widgets.noninteractive.bg_stroke.color);
        }
    }
    let text = ui.painter().with_clip_rect(rect);
    let at = egui::pos2(art.right() + 8.0, rect.top() + 6.0);
    text.text(at, egui::Align2::LEFT_TOP, name, egui::FontId::proportional(13.0), ui.visuals().text_color());
    text.text(at + egui::vec2(0.0, 18.0), egui::Align2::LEFT_TOP, count, egui::FontId::proportional(11.0), ui.visuals().weak_text_color());
    response.on_hover_text(name).clicked()
}
