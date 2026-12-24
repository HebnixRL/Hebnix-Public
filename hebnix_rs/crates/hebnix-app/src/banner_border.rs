//! The Players > Banner & Border page: the last nine images of each, kept so a
//! picture can be put back on with one click.
use crate::patcher::live_cosmetics::{self, Vanity};
use eframe::egui;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::mpsc,
    time::Duration,
};

const LIMIT: usize = 9;
const KINDS: [(&str, Vanity, &str, &str); 2] = [
    ("banner", Vanity::Banner, "Player banner",
        "420 x 100. The stock art leaves 10 px clear at the top and bottom and 20 px on the right."),
    ("avatar_border", Vanity::Border, "Avatar border",
        "120 x 120, with a clear centre of about 75 x 75 for the avatar."),
];

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
struct Gallery {
    history: Vec<String>,
    active: Option<String>,
}
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Settings {
    banner: Gallery,
    border: Gallery,
}
impl Settings {
    fn gallery(&mut self, kind: Vanity) -> &mut Gallery {
        match kind {
            Vanity::Banner => &mut self.banner,
            Vanity::Border => &mut self.border,
        }
    }
}

enum Done {
    Canceled,
    Added(Vanity, String, Result<(), String>),
    Applied(Vanity, Option<String>),
    Updated,
}

pub(crate) struct State {
    root: PathBuf,
    settings: Settings,
    pending: Option<mpsc::Receiver<Result<Done, String>>>,
    status: String,
    error: bool,
    web_images: HashMap<String, String>,
}

fn valid_id(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit())
}
fn picture(root: &Path, id: &str) -> PathBuf {
    root.join("gallery").join(format!("{id}.png"))
}
/// Keep a copy at the game's own size, keeping transparency.
fn store(root: &Path, kind: Vanity, source: &Path) -> Result<String, String> {
    let mut reader = image::ImageReader::open(source)
        .and_then(|reader| reader.with_guessed_format())
        .map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    reader.limits(limits);
    let (width, height) = kind.size();
    let pixels = reader.decode().map_err(|e| e.to_string())?
        .resize_exact(width, height, image::imageops::FilterType::Lanczos3)
        .to_rgba8();
    let mut png = std::io::Cursor::new(Vec::new());
    pixels.write_to(&mut png, image::ImageFormat::Png).map_err(|e| e.to_string())?;
    let png = png.into_inner();
    let id = hex::encode(Sha256::digest(&png));
    fs::create_dir_all(root.join("gallery")).map_err(|e| e.to_string())?;
    fs::write(picture(root, &id), png).map_err(|e| e.to_string())?;
    Ok(id)
}

impl State {
    pub(crate) fn new(base: &Path) -> Self {
        let root = base.join("banner_border");
        let mut settings: Settings = fs::read(root.join("settings.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        for (_, kind, ..) in KINDS {
            let gallery = settings.gallery(kind);
            gallery.history.retain(|id| valid_id(id) && picture(&root, id).is_file());
            gallery.history.truncate(LIMIT);
            gallery.active = gallery.active.take().filter(|id| gallery.history.contains(id));
        }
        Self { root, settings, pending: None, status: String::new(), error: false, web_images: HashMap::new() }
    }

    pub(crate) fn busy(&self) -> bool {
        self.pending.is_some()
    }

    fn save(&mut self) {
        let result = (|| {
            fs::create_dir_all(&self.root).map_err(|e| e.to_string())?;
            let temporary = self.root.join("settings.tmp");
            fs::write(&temporary, serde_json::to_vec_pretty(&self.settings).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
            fs::rename(temporary, self.root.join("settings.json")).map_err(|e| e.to_string())
        })();
        if let Err(error) = result {
            self.status = format!("Could not save your images: {error}");
            self.error = true;
            return;
        }
        // Drop the files neither history still lists.
        if let Ok(entries) = fs::read_dir(self.root.join("gallery")) {
            for entry in entries.flatten() {
                let file = entry.path();
                let Some(id) = file.file_stem().and_then(|s| s.to_str()) else { continue };
                if file.extension().is_some_and(|s| s == "png") && valid_id(id)
                    && !self.settings.banner.history.iter().chain(&self.settings.border.history).any(|known| known == id)
                {
                    let _ = fs::remove_file(file);
                }
            }
        }
    }

    fn spawn(&mut self, ctx: &egui::Context, label: &str, work: impl FnOnce() -> Result<Done, String> + Send + 'static) {
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        self.status = label.into();
        self.error = false;
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(work());
            ctx.request_repaint();
        });
    }

    fn poll(&mut self) {
        let Some(receiver) = self.pending.as_ref() else { return };
        let result = match receiver.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err("The operation stopped. Please try again.".into()),
        };
        self.pending = None;
        match result {
            Ok(Done::Canceled) => self.status.clear(),
            Ok(Done::Added(kind, id, applied)) => {
                let gallery = self.settings.gallery(kind);
                gallery.history.retain(|old| old != &id);
                gallery.history.insert(0, id.clone());
                gallery.history.truncate(LIMIT);
                match applied {
                    Ok(()) => {
                        gallery.active = Some(id);
                        self.status = "Image applied.".into();
                    }
                    Err(error) => {
                        gallery.active = gallery.active.take().filter(|id| gallery.history.contains(id));
                        self.status = format!("Image saved, but not applied: {error}");
                        self.error = true;
                    }
                }
                self.save();
            }
            Ok(Done::Applied(kind, id)) => {
                self.status = if id.is_some() { "Image applied." } else { "Back to the equipped item's own art." }.into();
                self.settings.gallery(kind).active = id;
                self.save();
            }
            Ok(Done::Updated) => self.status = "Updated. If Rocket League is open, the in-game part updates after you close it.".into(),
            Err(error) => {
                crate::toast::console(format!("[Banner & Border] {error}"));
                self.status = error;
                self.error = true;
            }
        }
    }

    pub(crate) fn web_snapshot(&mut self) -> Value {
        self.poll();
        let root = self.root.clone();
        let mut sections = Vec::new();
        for (key, kind, name, hint) in KINDS {
            let gallery = self.settings.gallery(kind).clone();
            let rows: Vec<_> = gallery.history.iter().filter_map(|id| {
                if !self.web_images.contains_key(id) {
                    let url = fs::read(picture(&root, id)).ok().and_then(|bytes| crate::image_cache::web_url(&bytes))?;
                    self.web_images.insert(id.clone(), url);
                }
                Some(json!({ "id": id, "image": self.web_images.get(id)? }))
            }).collect();
            // The live settings are what the game reads, so they decide what is on.
            let active = gallery.active.filter(|_| live_cosmetics::vanity_image_on(kind));
            let (width, height) = kind.size();
            sections.push(json!({ "kind": key, "name": name, "hint": hint, "width": width, "height": height,
                "rows": rows, "active": active, "on": live_cosmetics::vanity_image_on(kind) }));
        }
        json!({ "page": "banner-border", "sections": sections, "busy": self.busy(), "status": self.status, "error": self.error })
    }

    /// `value` is `{ kind, id }`; `id` is only used by the tile actions.
    pub(crate) fn web_action(&mut self, cooked: &Path, key: &str, value: &Value, ctx: &egui::Context) {
        self.poll();
        if self.busy() {
            crate::toast::console("[Banner & Border] Busy with the previous step, try again in a moment");
            return;
        }
        let cooked = cooked.to_owned();
        let root = self.root.clone();
        if key == "update" {
            let active: Vec<_> = KINDS.iter().filter_map(|(_, kind, ..)| {
                let id = self.settings.gallery(*kind).active.clone()?;
                Some((*kind, picture(&root, &id)))
            }).collect();
            // Brings the in-game hooks up to date once Rocket League is closed.
            live_cosmetics::update_hooks();
            self.spawn(ctx, "Updating…", move || {
                // Re-applying needs the hooks in place, so let an install finish first.
                while live_cosmetics::busy() { std::thread::sleep(Duration::from_millis(250)); }
                for (kind, image) in active {
                    live_cosmetics::set_vanity_image(&cooked, kind, Some(&image))?;
                }
                Ok(Done::Updated)
            });
            return;
        }
        let Some(kind) = KINDS.iter().find(|(name, ..)| value["kind"] == *name).map(|(_, kind, ..)| *kind) else { return };
        let id = value["id"].as_str().filter(|id| self.settings.gallery(kind).history.iter().any(|known| known == id)).map(str::to_owned);
        match (key, id) {
            ("import", _) => {
                let dialog = rfd::FileDialog::new()
                    .set_title("Import image")
                    .add_filter("Pictures", &["png", "jpg", "jpeg", "webp", "gif", "bmp"]);
                self.spawn(ctx, "", move || {
                    let Some(file) = crate::winutil::parent_file_dialog(dialog).pick_file() else { return Ok(Done::Canceled) };
                    let id = store(&root, kind, &file)?;
                    let applied = live_cosmetics::set_vanity_image(&cooked, kind, Some(&picture(&root, &id)));
                    Ok(Done::Added(kind, id, applied))
                });
            }
            ("apply", Some(id)) => self.spawn(ctx, "Applying…", move || {
                live_cosmetics::set_vanity_image(&cooked, kind, Some(&picture(&root, &id)))?;
                Ok(Done::Applied(kind, Some(id)))
            }),
            ("off", _) => self.spawn(ctx, "Removing…", move || {
                live_cosmetics::set_vanity_image(&cooked, kind, None)?;
                Ok(Done::Applied(kind, None))
            }),
            ("remove", Some(id)) => {
                let was_on = self.settings.gallery(kind).active.as_deref() == Some(id.as_str());
                self.settings.gallery(kind).history.retain(|old| old != &id);
                self.save();
                if was_on {
                    self.spawn(ctx, "Removing…", move || {
                        live_cosmetics::set_vanity_image(&cooked, kind, None)?;
                        Ok(Done::Applied(kind, None))
                    });
                }
            }
            _ => {}
        }
    }

    /// Keeps a running job's result from waiting for the next page draw.
    pub(crate) fn tick(&mut self, ctx: &egui::Context) {
        self.poll();
        if self.busy() {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
    }
}
