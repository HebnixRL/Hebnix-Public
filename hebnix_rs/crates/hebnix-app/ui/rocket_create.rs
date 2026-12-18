//! Rocket Create (create.hebnix.com) inside Hebnix: Save to Hebnix, and opening installed
//! or on-disk decals and ball skins in the editor. The page side is rocket-create.js.
use super::HebnixApp;
use crate::modern_ui::RocketMessage;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};

/// Fennec, Octane and Dominus: the bodies Rocket Create can edit.
const BODIES: [(i64, &str); 3] = [(4284, "Fennec"), (23, "Octane"), (403, "Dominus")];
/// Rocket Create refuses larger ZIPs, so there is no point in sending one.
const MAX_ZIP: usize = 150_000_000;
const PICKER: &str = "rocket-create-open";
const SEPARATOR: char = '\u{1f}';

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Decal,
    Ball,
}

/// Decal ZIPs carry a manifest with a BodyID; ball skin ZIPs one with Params.Diffuse.
fn kind_of(bytes: &[u8]) -> Result<Kind, String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("Not a ZIP file: {e}"))?;
    let (mut decal, mut ball) = (false, false);
    for index in 0..archive.len() {
        let Ok(mut file) = archive.by_index(index) else { continue };
        if !file.name().to_ascii_lowercase().ends_with(".json") || file.size() > 4_000_000 {
            continue;
        }
        let mut text = String::new();
        if file.read_to_string(&mut text).is_err() {
            continue;
        }
        let Ok(Value::Object(entries)) = serde_json::from_str::<Value>(&text) else { continue };
        for entry in entries.values() {
            decal |= entry.get("BodyID").is_some();
            ball |= entry["Params"]["Diffuse"].is_string();
        }
    }
    match (decal, ball) {
        (true, false) => Ok(Kind::Decal),
        (false, true) => Ok(Kind::Ball),
        _ => Err("The ZIP holds no decal or ball skin manifest".into()),
    }
}

fn clean_name(name: &str) -> String {
    let name: String = name.chars().filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_')).collect();
    let name = name.trim();
    if name.is_empty() { "Rocket Create".into() } else { name.chars().take(80).collect() }
}

fn collect_strings(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::String(text) => out.push(text.clone()),
        Value::Array(items) => items.iter().for_each(|item| collect_strings(item, out)),
        Value::Object(map) => map.values().for_each(|item| collect_strings(item, out)),
        _ => {}
    }
}

/// A Hebnix ZIP of one installed item: its manifest entry and every texture it names.
fn pack(json_path: &Path, entry: &str, extra: &[PathBuf]) -> Result<Vec<u8>, String> {
    let text = std::fs::read_to_string(json_path).map_err(|e| e.to_string())?;
    let mut manifest: Value = serde_json::from_str(&text).map_err(|e| format!("Manifest is not valid JSON: {e}"))?;
    if let Value::Object(map) = &mut manifest {
        if let Some(own) = map.get(entry).cloned() {
            map.clear();
            map.insert(entry.to_string(), own);
        }
    }
    let folder = json_path.parent().ok_or("Manifest has no folder")?;
    let mut names = Vec::new();
    collect_strings(&manifest, &mut names);
    let mut files: Vec<PathBuf> = names
        .iter()
        .map(|name| folder.join(name.replace('\\', "/")))
        .chain(extra.iter().map(|path| if path.is_absolute() { path.clone() } else { folder.join(path) }))
        .filter(|path| path.is_file() && !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("json")))
        .collect();
    files.sort();
    files.dedup();

    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    let mut used = HashSet::new();
    let manifest_name = json_path.file_name().and_then(|n| n.to_str()).unwrap_or("item.json").to_string();
    writer.start_file(manifest_name.as_str(), options).map_err(|e| e.to_string())?;
    writer.write_all(serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?.as_bytes()).map_err(|e| e.to_string())?;
    used.insert(manifest_name);
    let mut total = 0usize;
    for path in files {
        // keep the folder layout the manifest refers to, or fall back to the bare file name
        let name = path
            .strip_prefix(folder)
            .ok()
            .map(|relative| relative.to_string_lossy().replace('\\', "/"))
            .or_else(|| path.file_name().map(|n| n.to_string_lossy().into_owned()))
            .ok_or("A texture has no file name")?;
        if !used.insert(name.clone()) {
            continue;
        }
        let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        total += bytes.len();
        if total > MAX_ZIP {
            return Err("The textures are too large to open in Rocket Create".into());
        }
        writer.start_file(name, options).map_err(|e| e.to_string())?;
        writer.write_all(&bytes).map_err(|e| e.to_string())?;
    }
    Ok(writer.finish().map_err(|e| e.to_string())?.into_inner())
}

impl HebnixApp {
    /// Shows Rocket Create in the workspace; false while it cannot be shown.
    pub(super) fn show_rocket_create(&mut self, ui: &mut eframe::egui::Ui) -> bool {
        let Some(navigation) = self.modern_navigation.as_mut() else { return false };
        match navigation.show_rocket_create(ui) {
            Ok(shown) => shown,
            Err(error) => {
                tracing::warn!(%error, "could not display Rocket Create");
                navigation.keep_content(None);
                false
            }
        }
    }

    fn rocket_script(&self, script: String) {
        if let Some(navigation) = &self.modern_navigation {
            navigation.rocket_eval(&script);
        }
    }

    fn rocket_toast(&self, text: &str, ok: bool) {
        self.rocket_script(format!("window.__hebnix?.toast({},{ok})", json!(text)));
    }

    fn rocket_open(&self, name: &str, bytes: &[u8]) {
        self.rocket_script(format!("window.__hebnix?.openZip({},{})", json!(name), json!(STANDARD.encode(bytes))));
    }

    /// Installed items Rocket Create can open: decals on a supported body, and every ball skin.
    fn rocket_installed(&self) -> Vec<Value> {
        let item = |kind: &str, path: &Path, name: &str, label: String| {
            json!({ "kind": kind, "label": label, "id": format!("{kind}{SEPARATOR}{}{SEPARATOR}{name}", path.display()) })
        };
        let decals = self.patcher_decal.decals.iter().filter_map(|decal| {
            let (_, car) = BODIES.iter().find(|(id, _)| *id == i64::from(decal.body_id))?;
            Some(item("decal", &decal.json_path, &decal.name, format!("{} · {car}", decal.name)))
        });
        let balls = self.patcher_ball.balls.iter().map(|ball| item("ball", &ball.json_path, &ball.name, ball.name.clone()));
        decals.chain(balls).collect()
    }

    fn rocket_installed_zip(&self, id: &str) -> Result<(String, Vec<u8>), String> {
        let mut parts = id.splitn(3, SEPARATOR);
        let (kind, path, name) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default(), parts.next().unwrap_or_default());
        let path = Path::new(path);
        let bytes = match kind {
            "decal" => {
                let decal = self.patcher_decal.decals.iter().find(|d| d.name == name && d.json_path == path)
                    .ok_or("That decal is no longer installed")?;
                let extra: Vec<PathBuf> = decal.fields.values().cloned().collect();
                pack(&decal.json_path, &decal.name, &extra)?
            }
            "ball" => {
                let ball = self.patcher_ball.balls.iter().find(|b| b.name == name && b.json_path == path)
                    .ok_or("That ball skin is no longer installed")?;
                pack(&ball.json_path, &ball.name, std::slice::from_ref(&ball.image_path))?
            }
            _ => return Err("Unknown item".into()),
        };
        Ok((clean_name(name), bytes))
    }

    fn save_rocket_create(&mut self, name: &str, data: &str) -> Result<String, String> {
        let bytes = STANDARD.decode(data).map_err(|e| format!("The export was damaged: {e}"))?;
        if bytes.len() > MAX_ZIP {
            return Err("The export is too large".into());
        }
        let name = clean_name(name);
        match kind_of(&bytes)? {
            Kind::Decal => {
                self.patcher_decal.import_rocket_create(&name, &bytes, &self.tx, &mut self.config)?;
                Ok(format!("Saved decal '{name}' to Hebnix"))
            }
            Kind::Ball => {
                self.patcher_ball.import_rocket_create(&name, &bytes, &mut self.config, &self.tx)?;
                Ok(format!("Saved ball skin '{name}' to Hebnix"))
            }
        }
    }

    pub(super) fn handle_rocket_create(&mut self, message: RocketMessage) {
        match message {
            RocketMessage::Ready | RocketMessage::List => {
                let list = Value::Array(self.rocket_installed());
                self.rocket_script(format!("window.__hebnix?.setInstalled({list})"));
            }
            RocketMessage::Save { name, data } => match self.save_rocket_create(&name, &data) {
                Ok(done) => {
                    self.console.write(format!("[Rocket Create] {done}."));
                    self.rocket_toast(&format!("{done}. Find it under Cosmetics > Custom Assets."), true);
                }
                Err(error) => {
                    self.console.write(format!("[Rocket Create] Could not save to Hebnix: {error}"));
                    self.rocket_toast(&format!("Could not save to Hebnix: {error}"), false);
                }
            },
            RocketMessage::OpenInstalled { id } => match self.rocket_installed_zip(&id) {
                Ok((name, bytes)) => self.rocket_open(&name, &bytes),
                Err(error) => self.rocket_toast(&format!("Could not open it: {error}"), false),
            },
            RocketMessage::OpenSystem => {
                // the picker runs on its own thread; collect_rocket_create_file picks up the answer
                let dialog = rfd::FileDialog::new().add_filter("Hebnix decal or ball skin ZIP", &["zip"]);
                let _ = crate::file_pick::file(PICKER, dialog);
            }
        }
    }

    /// Opens the ZIP chosen with "From system" once the picker has an answer.
    pub(super) fn collect_rocket_create_file(&mut self) {
        if !crate::file_pick::ready(PICKER) {
            return;
        }
        let Some(path) = crate::file_pick::file(PICKER, rfd::FileDialog::new()) else { return };
        let result = std::fs::read(&path).map_err(|e| e.to_string()).and_then(|bytes| {
            if bytes.len() > MAX_ZIP {
                return Err("The file is too large".to_string());
            }
            kind_of(&bytes).map(|_| bytes)
        });
        match result {
            Ok(bytes) => {
                let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                self.rocket_open(&name, &bytes);
            }
            Err(error) => self.rocket_toast(&format!("Could not open {}: {error}", path.display()), false),
        }
    }
}
