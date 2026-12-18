//! The arena pages' snapshot and actions for the web layout and the modern egui layout.

use super::{AppMsg, BackgroundChangerState, Import, Job, change_summary, chips, display_name, preview_lines};
use crate::patcher::arena_scenery::Group;
use crossbeam_channel::{Receiver, Sender};
use eframe::egui;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

type PreviewIndex = Arc<HashMap<String, PathBuf>>;
type PreviewBatch = (PreviewIndex, Vec<(String, Option<String>)>);

#[derive(Default)]
pub(super) struct Previews {
    root: PathBuf,
    images: HashMap<String, Option<String>>,
    files: Option<PreviewIndex>,
    job: Option<Receiver<PreviewBatch>>,
    requested: Vec<String>,
    /// The catalog should be read again on the next frame.
    pub(super) reanalyze: bool,
}

impl Previews {
    pub(super) fn clear(&mut self) {
        self.images.clear();
        self.files = None;
        self.job = None;
    }

    /// Lists the thumbnail packages in the game folder: one directory read, no package read.
    pub(super) fn index_previews(&mut self, cooked: &Path) {
        if self.root != cooked {
            self.root = cooked.to_path_buf();
            self.clear();
        }
        self.files = Some(Arc::new(preview_files(cooked)));
    }

    /// Whether an arena's thumbnail resolves: a thumbnail package exists for it and, once
    /// read, gave an image. Before the folder is listed every arena counts.
    pub(super) fn has_preview(&self, package: &str) -> bool {
        let Some(files) = &self.files else {
            return true;
        };
        !matches!(self.images.get(package), Some(None)) && preview_file(files, package).is_some()
    }
}

fn preview_files(cooked: &Path) -> HashMap<String, PathBuf> {
    std::fs::read_dir(cooked)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| Some((entry.file_name().to_str()?.to_ascii_lowercase(), entry.path())))
        .filter(|(name, _)| name.ends_with("_mapimage_sf.upk") || name.ends_with("_t.upk") || name.ends_with("_t_sf.upk"))
        .collect()
}

#[derive(serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum ArenaAction {
    Preview { ids: Vec<String> },
    /// Map Swapper: `host` loads the complete map `donor`.
    Apply { host: String, donor: String },
    /// Map Swapper: every arena without a map swap loads `donor`.
    ApplyAll { donor: String },
    Restore { host: String },
    RestoreAll,
    /// Removes only the map swap, keeping the background.
    RemoveMap { host: String },
    /// Applies stale changes again after a Rocket League update.
    Reapply,
    Refresh,
    Folder,
    Copy { host: String },
    Edit { host: String },
    /// Picks the map a group comes from; none keeps the arena's own.
    EditPick { group: String, source: Option<String> },
    /// Imported code only: the arena the mix is for.
    EditHost { host: String },
    /// Imported code only: "" keeps the arena's map, "-" removes its swap, else the map's id.
    EditMap { map: String },
    PresetLoad { name: String },
    PresetSave { name: String },
    PresetDelete { name: String },
    EditApply,
    EditRemove,
    EditClose,
    ImportOpen,
    ImportCode { code: String },
    ImportApply,
    ImportClose,
}

impl BackgroundChangerState {
    pub(crate) fn web_snapshot(&mut self, rl_path: &str, full: bool, ctx: &egui::Context) -> Value {
        self.poll(rl_path, ctx);
        // the Map Swapper lists arenas by file name; only background editing reads the maps
        if !full || self.editor.is_some() || self.import.is_some() {
            self.ensure_catalog(ctx);
        }
        let arenas = self.arenas();
        let hosts: Vec<Value> = arenas
            .iter()
            .map(|(id, name)| {
                let change = self.change_of(id);
                json!({
                    "id": id,
                    "name": name,
                    "summary": change.map(change_summary).unwrap_or_default(),
                    "changed": change.is_some(),
                    "map": change.and_then(|c| c.map.clone()),
                    "streams": self.catalog.as_ref().and_then(|c| c.maps.get(&self.level_of(id))).map(|m| m.streams).unwrap_or(0),
                })
            })
            .collect();
        let active: Vec<Value> = self
            .changes
            .iter()
            .map(|(host, change)| {
                json!({
                    "host": host,
                    "name": display_name(host),
                    "map": change.map.as_ref().map(|m| json!({ "id": m, "name": display_name(m) })),
                    "background": change.background.iter().map(|(group, source)| json!({
                        "group": group.id(), "label": group.label(), "source": source, "source_name": display_name(source),
                    })).collect::<Vec<_>>(),
                    "chips": chips(change),
                    "offline_only": change.offline_only,
                    "stale": change.stale,
                    "legacy": change.legacy,
                })
            })
            .collect();
        self.poll_web_previews(rl_path, ctx);
        // Sorted: serde_json keeps insertion order here (preserve_order), and a fresh
        // HashMap iterates differently every frame. The page would then get "new" data each
        // frame and, while it waits to report it prepared, never be shown again.
        let previews: std::collections::BTreeMap<_, _> = self
            .web
            .requested
            .iter()
            .filter_map(|id| self.web.images.get(id).map(|value| (id, value)))
            .collect();
        let bulk_targets = if full { self.bulk_targets().len() } else { 0 };
        let (done, total) = self.analysis_progress;
        json!({
            "full": full,
            "hosts": hosts,
            "donors": arenas.iter().map(|(id, name)| json!({ "id": id, "name": name })).collect::<Vec<_>>(),
            "previews": previews,
            "active": active,
            "stale": self.stale_count(),
            "busy": self.busy,
            "status": self.status,
            "running": hebnix_sdk::process::is_rocket_league_running(),
            "analysis": {
                "ready": self.catalog.is_some(),
                "running": self.analyzing(),
                "done": done,
                "total": total,
                "error": self.analysis_error,
            },
            "bulk_targets": bulk_targets,
            "bulk_warning": format!(
                "{bulk_targets} arenas without a map swap will load the chosen map. Their background mixes stay. This can take a while."
            ),
            "editor": self.editor_snapshot(),
            "import": self.import_snapshot(),
        })
    }

    fn editor_snapshot(&self) -> Value {
        let (Some(editor), Some(catalog)) = (&self.editor, &self.catalog) else {
            return Value::Null;
        };
        let level = self.editor_level(editor);
        let (used, room) = self.editor_budget(editor);
        let problem = self.editor_problem(editor);
        let groups: Vec<Value> = Group::ALL
            .iter()
            .map(|&group| {
                let sources = catalog.sources(&level, &editor.host, group);
                let usable = !sources.is_empty() && (!group.streamed() || room > 0);
                // what each choice costs on top of the other groups' picks, so the dialog can
                // show where the scenery package room goes
                let mut others = editor.plan.clone();
                others.remove(&group);
                let others_used = catalog.streamed_packages(&others).len();
                let adds = |source: &str| {
                    if !group.streamed() {
                        return 0;
                    }
                    let mut with = others.clone();
                    with.insert(group, source.to_string());
                    catalog.streamed_packages(&with).len().saturating_sub(others_used)
                };
                json!({
                    "id": group.id(),
                    "label": group.label(),
                    "hint": group.hint(),
                    "selected": editor.plan.get(&group),
                    "available": usable,
                    "streamed": group.streamed(),
                    "uses": editor.plan.get(&group).map(|source| adds(source)).unwrap_or(0),
                    "free": room.saturating_sub(others_used),
                    "options": sources.iter().map(|id| json!({ "id": id, "name": display_name(id), "adds": adds(id) })).collect::<Vec<_>>(),
                })
            })
            .collect();
        let current = self.change_of(&editor.host);
        json!({
            "host": editor.host,
            "name": display_name(&editor.host),
            "level": (level != editor.host).then(|| display_name(&level)),
            "used": used,
            "room": room,
            "problem": problem,
            "groups": groups,
            "has_background": current.is_some_and(|c| !c.background.is_empty()),
            "dirty": editor.full || current.map(|c| &c.background) != Some(&editor.plan) || current.is_some_and(|c| c.stale),
            "full": editor.full,
            "note": editor.note,
            "can_save": !editor.plan.is_empty(),
            "arenas": if editor.full {
                self.arenas().iter().map(|(id, name)| json!({ "id": id, "name": name })).collect::<Vec<_>>()
            } else {
                Vec::new()
            },
            "map": match &editor.map {
                None => "",
                Some(None) => "-",
                Some(Some(id)) => id.as_str(),
            },
            "presets": self.presets.iter().map(|(name, plan)| json!({
                "name": name,
                "summary": plan.iter().map(|(g, s)| format!("{}: {}", g.label(), display_name(s))).collect::<Vec<_>>().join("\n"),
            })).collect::<Vec<_>>(),
        })
    }

    fn import_snapshot(&self) -> Value {
        let Some(import) = &self.import else {
            return Value::Null;
        };
        let preview = match self.import_preview() {
            None => Value::Null,
            Some(Err(error)) => json!({ "error": error }),
            Some(Ok(preview)) => json!({
                "host": preview.shared.host,
                "name": display_name(&preview.shared.host),
                "lines": preview_lines(&preview),
                "rows": preview.rows.iter().map(|row| json!({
                    "label": row.group.label(), "source_name": display_name(&row.source), "works": row.works,
                })).collect::<Vec<_>>(),
                "blocked": preview.blocked,
            }),
        };
        json!({ "code": import.code, "preview": preview })
    }

    pub(crate) fn web_action(&mut self, action: ArenaAction, rl_path: &str, full: bool, tx: &Sender<AppMsg>, ctx: &egui::Context) {
        self.poll(rl_path, ctx);
        let locked = self.busy || hebnix_sdk::process::is_rocket_league_running();
        match action {
            ArenaAction::Preview { ids } => {
                self.web.requested = ids.into_iter().take(96).collect();
                self.poll_web_previews(rl_path, ctx);
            }
            ArenaAction::Refresh => {
                self.web.clear();
                self.catalog_dirty();
                self.refresh(rl_path, ctx);
            }
            ArenaAction::Folder => self.open_background_folder(),
            ArenaAction::Copy { host } => self.copy_code(&host, ctx),
            ArenaAction::Edit { host } if self.valid_host(&host) && self.catalog.is_some() => self.open_editor(&host),
            ArenaAction::EditPick { group, source } => {
                let valid = source.as_ref().is_none_or(|s| {
                    let editor_host = self.editor.as_ref().map(|e| e.host.clone()).unwrap_or_default();
                    let level = self.editor.as_ref().map(|e| self.editor_level(e)).unwrap_or_default();
                    Group::from_id(&group).is_some_and(|g| {
                        self.catalog.as_ref().is_some_and(|c| c.sources(&level, &editor_host, g).contains(s))
                    })
                });
                if let (Some(editor), Some(group), true) = (self.editor.as_mut(), Group::from_id(&group), valid) {
                    match source {
                        Some(source) => editor.plan.insert(group, source),
                        None => editor.plan.remove(&group),
                    };
                }
            }
            ArenaAction::EditHost { host } => self.set_editor_host(&host),
            ArenaAction::EditMap { map } => self.set_editor_map(match map.as_str() {
                "" => None,
                "-" => Some(None),
                id => Some(Some(id.to_string())),
            }),
            ArenaAction::PresetLoad { name } => self.load_preset(&name),
            ArenaAction::PresetSave { name } => self.save_preset(&name),
            ArenaAction::PresetDelete { name } => self.delete_preset(&name),
            ArenaAction::EditClose => self.editor = None,
            ArenaAction::ImportOpen => self.import = Some(Import::default()),
            ArenaAction::ImportCode { code } if self.import.is_some() => self.set_import_code(code.chars().take(4096).collect()),
            ArenaAction::ImportClose => self.import = None,
            // the dialog has already closed, so report rather than ignore
            ArenaAction::ImportApply => self.edit_import(),
            _ if locked => {}
            ArenaAction::EditApply => self.apply_editor(tx, ctx),
            ArenaAction::EditRemove => {
                if let Some(editor) = self.editor.take() {
                    self.set_background(editor.host, Default::default(), tx, ctx);
                }
            }
            ArenaAction::Apply { host, donor } if full && self.valid_host(&host) && self.valid_host(&donor) && host != donor => {
                self.host.clone_from(&host);
                self.donor.clone_from(&donor);
                self.set_map(host, Some(donor), tx, ctx);
            }
            ArenaAction::ApplyAll { donor } if full && self.valid_host(&donor) => {
                self.donor = donor;
                self.launch_all(tx, ctx);
            }
            ArenaAction::RemoveMap { host } if self.change_of(&host).is_some_and(|c| c.map.is_some() && c.legacy.is_none()) => {
                self.launch(Job::Change { host, map: Some(None), background: None }, tx, ctx);
            }
            ArenaAction::Restore { host } if self.change_of(&host).is_some() => self.launch(Job::Restore(host), tx, ctx),
            ArenaAction::RestoreAll if !self.changes.is_empty() => self.launch(Job::RestoreAll, tx, ctx),
            ArenaAction::Reapply if self.stale_count() > 0 => self.launch(Job::Reapply, tx, ctx),
            _ => {}
        }
    }

    fn valid_host(&self, host: &str) -> bool {
        self.arenas().iter().any(|(id, _)| id == host)
    }

    fn poll_web_previews(&mut self, rl_path: &str, ctx: &egui::Context) {
        let cooked = Self::cooked_dir(rl_path);
        if self.web.root != cooked {
            self.web.root = cooked.clone();
            self.web.clear();
        }
        if let Some(rx) = &self.web.job {
            match rx.try_recv() {
                Ok((files, images)) => {
                    self.web.files = Some(files);
                    self.web.images.extend(images);
                }
                Err(crossbeam_channel::TryRecvError::Empty) => return,
                Err(crossbeam_channel::TryRecvError::Disconnected) => {}
            }
            self.web.job = None;
        }
        let pending: Vec<_> = self
            .web
            .requested
            .iter()
            .filter(|id| !self.web.images.contains_key(*id))
            .filter(|id| id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
            .cloned()
            .collect();
        if pending.is_empty() {
            return;
        }
        let (tx, rx) = crossbeam_channel::bounded(1);
        self.web.job = Some(rx);
        let ctx = ctx.clone();
        let files = self.web.files.clone();
        std::thread::spawn(move || {
            let files = files.unwrap_or_else(|| Arc::new(preview_files(&cooked)));
            let images = pending
                .into_iter()
                .map(|id| {
                    let image = arena_preview(&files, &id);
                    (id, image)
                })
                .collect();
            let _ = tx.send((files, images));
            ctx.request_repaint();
        });
    }
}

fn arena_preview(files: &HashMap<String, PathBuf>, package: &str) -> Option<String> {
    let bytes = crate::patcher::cosmetic_thumbnail::extract_arena_preview(preview_file(files, package)?).ok()?;
    crate::image_cache::web_url(&bytes)
}

/// The thumbnail package for an arena, matched by name.
fn preview_file<'a>(files: &'a HashMap<String, PathBuf>, package: &str) -> Option<&'a PathBuf> {
    if !package.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_') {
        return None;
    }
    let base = package.strip_suffix("_P").or_else(|| package.strip_suffix("_p")).unwrap_or(package);
    let stock = base.strip_prefix("BG_").or_else(|| base.strip_prefix("bg_")).unwrap_or(base);
    let alias = match stock.to_ascii_lowercase().as_str() {
        "shattershot_vfx" => "shattershot",
        "woods_day" => "woods",
        "utopiasnow" => "utopiastadium_snow",
        "labs_4v4_arena15_retro_oob" => "labs_4v4_arena15_retro",
        _ => stock,
    };
    let mut stems = vec![alias, base, stock];
    stems.dedup();
    if let Some((family, _)) = stock.split_once('_') {
        stems.push(family);
    }
    for stem in stems {
        for suffix in ["_P_MapImage_SF.upk", "_MapImage_SF.upk", "_T.upk", "_T_SF.upk"] {
            if let Some(file) = files.get(&format!("{stem}{suffix}").to_ascii_lowercase()) {
                return Some(file);
            }
        }
    }
    None
}
