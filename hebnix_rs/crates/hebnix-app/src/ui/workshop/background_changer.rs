//! Arena pages: the Map Swapper (one arena loads another's complete map) and Arena Backgrounds
//! (mix an arena's sky, fog, trees and other scenery from any installed map). Both share one
//! list of active changes, since a host can carry a map swap and a background mix together.

use crate::i18n::{t, t_args};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crossbeam_channel::{Receiver, Sender};
use eframe::egui;

use crate::messages::AppMsg;
use crate::patcher::arena_scenery::{Group, Plan};
use crate::patcher::background_merger::{self as engine, Catalog, HostChange, Shared, display_name};
mod web;
pub(crate) use web::ArenaAction;

/// Arenas the Map Swapper and Menu Map offer.
pub(super) fn map_swapper_arena(package: &str) -> Option<String> {
    let base = package.strip_suffix(".upk").unwrap_or(package);
    engine::arena_package_name(base).then(|| display_name(base))
}

enum Analysis {
    Progress(usize, usize, String),
    Done(Result<Catalog, String>),
}

/// The background editor: the plan being built for one host.
#[derive(Clone, Default)]
pub(crate) struct Editor {
    host: String,
    plan: Plan,
}

/// A pasted share code and what applying it would do.
#[derive(Clone, Default)]
pub(crate) struct Import {
    code: String,
    parsed: Option<Result<Shared, String>>,
}

/// One line of an import preview.
pub(crate) struct ImportRow {
    group: Group,
    source: String,
    works: bool,
}

pub(crate) struct ImportPreview {
    shared: Shared,
    rows: Vec<ImportRow>,
    /// Why nothing can be applied, if so.
    blocked: Option<String>,
    existing: Option<HostChange>,
}

enum Job {
    Change { host: String, map: Option<Option<String>>, background: Option<Plan> },
    Restore(String),
    RestoreAll,
    Reapply,
}

pub struct BackgroundChangerState {
    last_rl_path: String,
    busy: bool,
    status: String,
    changes: Vec<(String, HostChange)>,
    /// Arena packages in the game folder, by file name
    installed: Vec<String>,
    catalog: Option<Arc<Catalog>>,
    analysis: Option<Receiver<Analysis>>,
    analysis_progress: (usize, usize),
    analysis_error: Option<String>,
    /// Map Swapper picks
    host: String,
    donor: String,
    host_search: String,
    donor_search: String,
    apply_all_prompt: bool,
    /// Arena Backgrounds
    search: String,
    editor: Option<Editor>,
    import: Option<Import>,
    /// Work a button asked for while the page was drawing
    pending: Option<Job>,
    pending_refresh: bool,
    web: web::Previews,
}

impl Default for BackgroundChangerState {
    fn default() -> Self {
        Self {
            last_rl_path: String::new(),
            busy: false,
            status: String::new(),
            changes: Vec::new(),
            installed: Vec::new(),
            catalog: None,
            analysis: None,
            analysis_progress: (0, 0),
            analysis_error: None,
            host: String::new(),
            donor: String::new(),
            host_search: String::new(),
            donor_search: String::new(),
            apply_all_prompt: false,
            search: String::new(),
            editor: None,
            import: None,
            pending: None,
            pending_refresh: false,
            web: web::Previews::default(),
        }
    }
}

impl BackgroundChangerState {
    pub(super) fn busy(&self) -> bool {
        self.busy
    }

    fn cooked_dir(rl_path: &str) -> PathBuf {
        Path::new(rl_path).join("TAGame").join("CookedPCConsole")
    }

    fn state_dir() -> PathBuf {
        crate::config::base_dir().join("state").join("background_changer")
    }

/// Reloads the active changes and the arena list. Both come from file names and the state
    /// file, so this reads no map. The catalog is read again only for the background editor.
    fn refresh(&mut self, rl_path: &str, _ctx: &egui::Context) {
        if self.last_rl_path != rl_path {
            self.catalog = None;
            self.analysis = None;
            self.web.reanalyze = true;
        }
        self.last_rl_path = rl_path.to_string();
        self.changes = engine::changes(&Self::state_dir());
        let cooked = Self::cooked_dir(rl_path);
        self.installed = engine::installed_arenas(&cooked);
        self.web.index_previews(&cooked);
    }

    /// The background editor needs the catalog: show the cached one at once and bring it up
    /// to date in the background. The Map Swapper never calls this.
    fn ensure_catalog(&mut self, ctx: &egui::Context) {
        if self.catalog.is_none() && !self.last_rl_path.is_empty() {
            self.catalog = engine::cached_catalog(&Self::state_dir()).map(Arc::new);
            self.web.reanalyze = true;
        }
        if std::mem::take(&mut self.web.reanalyze) {
            self.analyze(ctx);
        }
    }

    /// Starts reading changed maps in the background.
    fn analyze(&mut self, ctx: &egui::Context) {
        if self.analysis.is_some() || self.last_rl_path.is_empty() {
            return;
        }
        let cooked = Self::cooked_dir(&self.last_rl_path);
        let state = Self::state_dir();
        let (tx, rx) = crossbeam_channel::unbounded();
        self.analysis = Some(rx);
        self.analysis_error = None;
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let mut last = std::time::Instant::now();
            let result = engine::analyze(&cooked, &state, |done, total, name| {
                if last.elapsed().as_millis() > 120 || done == total {
                    last = std::time::Instant::now();
                    let _ = tx.send(Analysis::Progress(done, total, name.to_string()));
                    ctx.request_repaint();
                }
            });
            let _ = tx.send(Analysis::Done(result));
            ctx.request_repaint();
        });
    }

    fn poll(&mut self, rl_path: &str, ctx: &egui::Context) {
        if self.last_rl_path != rl_path {
            self.refresh(rl_path, ctx);
        }
        let Some(rx) = &self.analysis else {
            return;
        };
        let mut finished = false;
        while let Ok(message) = rx.try_recv() {
            match message {
                Analysis::Progress(done, total, _) => self.analysis_progress = (done, total),
                Analysis::Done(Ok(catalog)) => {
                    self.catalog = Some(Arc::new(catalog));
                    finished = true;
                }
                Analysis::Done(Err(error)) => {
                    self.analysis_error = Some(error);
                    finished = true;
                }
            }
        }
        if finished {
            self.analysis = None;
        }
    }

    fn analyzing(&self) -> bool {
        self.analysis.is_some()
    }

    /// Playable arenas with a thumbnail: hosts, and complete maps to load. Listed by file name,
    /// so no map is read. An arena whose thumbnail is missing or failed to load is left out;
    /// one with a change stays, so it can still be restored.
    fn arenas(&self) -> Vec<(String, String)> {
        self.installed
            .iter()
            .filter(|id| self.web.has_preview(id) || self.change_of(id).is_some())
            .map(|id| (id.clone(), display_name(id)))
            .collect()
    }

    fn change_of(&self, host: &str) -> Option<&HostChange> {
        self.changes.iter().find(|(h, _)| h.eq_ignore_ascii_case(host)).map(|(_, c)| c)
    }

    /// The map a host loads: its swapped map, else itself.
    fn level_of(&self, host: &str) -> String {
        self.change_of(host).and_then(|c| c.map.clone()).unwrap_or_else(|| host.to_string())
    }

    fn stale_count(&self) -> usize {
        self.changes.iter().filter(|(_, c)| c.stale).count()
    }

    fn launch(&mut self, job: Job, tx: &Sender<AppMsg>, ctx: &egui::Context) {
        if self.busy || self.last_rl_path.is_empty() {
            return;
        }
        self.busy = true;
        self.status = match &job {
            Job::Change { .. } => "Building the arena…".to_string(),
            Job::Restore(_) => t("launch-restoring-the-original-arena"),
            Job::RestoreAll => t("launch-restoring-all-original-arenas"),
            Job::Reapply => "Applying arena changes again…".to_string(),
        };
        let cooked = Self::cooked_dir(&self.last_rl_path);
        let state = Self::state_dir();
        let tx = tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = match job {
                Job::Change { host, map, background } => engine::change(&cooked, &state, &host, map, background),
                Job::Restore(host) => engine::restore(&cooked, &state, &host),
                Job::RestoreAll => engine::reset(&cooked, &state),
                Job::Reapply => {
                    let progress_tx = tx.clone();
                    let progress_ctx = ctx.clone();
                    engine::reapply(&cooked, &state, |host, result| {
                        let message = match result {
                            Ok(message) => message,
                            Err(error) => format!("Could not apply {} again: {error}", display_name(host)),
                        };
                        let _ = progress_tx.send(AppMsg::BackgroundChangerProgress(message));
                        progress_ctx.request_repaint();
                    })
                }
            };
            let _ = tx.send(AppMsg::BackgroundChangerDone(result));
            ctx.request_repaint();
        });
    }

    fn set_map(&mut self, host: String, map: Option<String>, tx: &Sender<AppMsg>, ctx: &egui::Context) {
        self.launch(Job::Change { host, map: Some(map), background: None }, tx, ctx);
    }

    fn set_background(&mut self, host: String, plan: Plan, tx: &Sender<AppMsg>, ctx: &egui::Context) {
        self.launch(Job::Change { host, map: None, background: Some(plan) }, tx, ctx);
    }

    /// Arenas without a map swap, other than the chosen map.
    fn bulk_targets(&self) -> Vec<String> {
        self.arenas()
            .into_iter()
            .map(|(id, _)| id)
            .filter(|id| !id.eq_ignore_ascii_case(&self.donor))
            .filter(|id| self.change_of(id).is_none_or(|c| c.map.is_none() || c.stale))
            .collect()
    }

    fn launch_all(&mut self, tx: &Sender<AppMsg>, ctx: &egui::Context) {
        if self.busy || self.donor.is_empty() {
            return;
        }
        let targets = self.bulk_targets();
        if targets.is_empty() {
            self.status = "Every installed arena already loads another map.".into();
            return;
        }
        let total = targets.len();
        self.busy = true;
        self.status = t_args("render-applying-background-to-map-count", &[("done", "0".into()), ("total", total.to_string().into())]);
        let cooked = Self::cooked_dir(&self.last_rl_path);
        let state = Self::state_dir();
        let map = self.donor.clone();
        let tx = tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let (mut applied, mut skipped, mut failed) = (0usize, 0usize, 0usize);
            let result = engine::apply_all(&cooked, &state, &targets, &map, |index, host, result| {
                let message = match result {
                    Ok(true) => {
                        applied += 1;
                        format!("{} now loads {} ({}/{total}).", display_name(host), display_name(&map), index + 1)
                    }
                    Ok(false) => {
                        skipped += 1;
                        format!("Skipped {} ({}/{total}).", display_name(host), index + 1)
                    }
                    Err(error) => {
                        failed += 1;
                        format!("Could not swap {} ({}/{total}): {error}", display_name(host), index + 1)
                    }
                };
                let _ = tx.send(AppMsg::BackgroundChangerProgress(message));
                ctx.request_repaint();
            });
            let result = match result {
                Err(error) => Err(format!("{error} Swapped {applied} arenas before stopping.")),
                Ok(()) if applied == 0 && failed > 0 => Err(format!("No arena was swapped; {failed} failed.")),
                Ok(()) => Ok(format!(
                    "{applied} arenas now load {}; {skipped} skipped; {failed} failed.",
                    display_name(&map)
                )),
            };
            let _ = tx.send(AppMsg::BackgroundChangerDone(result));
            ctx.request_repaint();
        });
    }

    fn open_background_folder(&mut self) {
        let result = engine::custom_backgrounds_dir().and_then(|path| {
            std::fs::create_dir_all(&path).map_err(|error| format!("Could not create background folder: {error}"))?;
            open::that(&path).map_err(|error| format!("Could not open background folder: {error}"))
        });
        if let Err(error) = result {
            self.status = error;
        }
    }

    pub fn progress(&mut self, message: String) -> String {
        self.changes = engine::changes(&Self::state_dir());
        self.status = message.clone();
        format!("[Maps] {message}")
    }

    pub fn finish(&mut self, result: Result<String, String>) -> String {
        self.busy = false;
        self.changes = engine::changes(&Self::state_dir());
        // files changed, so the catalog's view of them did too
        self.analysis = None;
        self.catalog_dirty();
        match result {
            Ok(message) => {
                self.status = message.clone();
                format!("[Maps] {message}")
            }
            Err(error) => {
                self.status = error.clone();
                format!("[Maps] Arena change failed: {error}")
            }
        }
    }

    /// Marks the catalog for a refresh on the next frame; the cached part makes it quick.
    fn catalog_dirty(&mut self) {
        self.analysis_progress = (0, 0);
        self.analysis = None;
        self.web.reanalyze = true;
    }

    fn copy_code(&mut self, host: &str, ctx: &egui::Context) {
        if let Some(change) = self.change_of(host).filter(|c| c.legacy.is_none() && !c.is_empty()).cloned() {
            ctx.copy_text(engine::share_code(host, &change));
            self.status = format!("Copied the code for {}. Anyone with Hebnix can import it.", display_name(host));
        }
    }

    // ---- background editor ---------------------------------------------------------------

    fn open_editor(&mut self, host: &str) {
        let plan = self.change_of(host).map(|c| c.background.clone()).unwrap_or_default();
        self.editor = Some(Editor { host: host.to_string(), plan });
    }

    /// Why the editor's plan cannot be applied, if so.
    fn editor_problem(&self, editor: &Editor) -> Option<String> {
        let catalog = self.catalog.as_ref()?;
        catalog.check(&editor.host, &self.level_of(&editor.host), &editor.plan).err()
    }

    fn editor_budget(&self, editor: &Editor) -> (usize, usize) {
        let Some(catalog) = &self.catalog else {
            return (0, 0);
        };
        let level = self.level_of(&editor.host);
        let room = catalog.maps.get(&level).map(|m| m.streams).unwrap_or(0);
        (catalog.streamed_packages(&editor.plan).len(), room)
    }

    fn apply_editor(&mut self, tx: &Sender<AppMsg>, ctx: &egui::Context) {
        let Some(editor) = self.editor.clone() else {
            return;
        };
        if self.editor_problem(&editor).is_some() {
            return;
        }
        let unchanged = self.change_of(&editor.host).map(|c| &c.background) == Some(&editor.plan)
            && self.change_of(&editor.host).is_some_and(|c| !c.stale);
        self.editor = None;
        if !unchanged && !(editor.plan.is_empty() && self.change_of(&editor.host).is_none()) {
            self.set_background(editor.host, editor.plan, tx, ctx);
        }
    }

    // ---- import --------------------------------------------------------------------------

    fn set_import_code(&mut self, code: String) {
        let parsed = (!code.trim().is_empty()).then(|| engine::parse_share_code(&code));
        self.import = Some(Import { code, parsed });
    }

    fn import_preview(&self) -> Option<Result<ImportPreview, String>> {
        let import = self.import.as_ref()?;
        let shared = match import.parsed.clone()? {
            Ok(shared) => shared,
            Err(error) => return Some(Err(error)),
        };
        let Some(catalog) = &self.catalog else {
            return Some(Err("Hebnix is still reading your maps. Try again in a moment.".into()));
        };
        let host_known = catalog.maps.get(&shared.host).is_some_and(|m| m.arena)
            || catalog.maps.iter().any(|(id, m)| m.arena && id.eq_ignore_ascii_case(&shared.host));
        let mut shared = shared;
        if let Some(id) = catalog.maps.keys().find(|id| id.eq_ignore_ascii_case(&shared.host)) {
            shared.host = id.clone();
        }
        let map_known = shared.map.as_ref().is_none_or(|map| catalog.maps.iter().any(|(id, m)| m.arena && id.eq_ignore_ascii_case(map)));
        let existing = self.change_of(&shared.host).filter(|c| c.legacy.is_none()).cloned();
        let level = shared
            .map
            .clone()
            .or_else(|| existing.as_ref().and_then(|c| c.map.clone()))
            .unwrap_or_else(|| shared.host.clone());
        let mut rows = Vec::new();
        let mut kept = Plan::new();
        for (group, source) in &shared.background {
            let source_id = catalog.maps.keys().find(|id| id.eq_ignore_ascii_case(source)).cloned().unwrap_or(source.clone());
            let works = catalog.sources(&level, &shared.host, *group).iter().any(|s| s == &source_id) && {
                let mut next = kept.clone();
                next.insert(*group, source_id.clone());
                catalog.check(&shared.host, &level, &next).is_ok()
            };
            if works {
                kept.insert(*group, source_id.clone());
            }
            rows.push(ImportRow { group: *group, source: source_id, works });
        }
        let blocked = if !host_known {
            Some(format!("{} is not installed.", display_name(&shared.host)))
        } else if !map_known {
            Some(format!("{} is not installed, so the map swap cannot be applied.", display_name(shared.map.as_deref().unwrap_or(""))))
        } else if shared.map.is_none() && kept.is_empty() {
            Some("None of these changes work with your installed maps.".into())
        } else {
            None
        };
        shared.background = kept;
        Some(Ok(ImportPreview { shared, rows, blocked, existing }))
    }

    /// Applies the previewed import. The dialog closes either way.
    fn apply_import(&mut self, tx: &Sender<AppMsg>, ctx: &egui::Context) {
        let preview = self.import_preview();
        self.import = None;
        let preview = match preview {
            Some(Ok(preview)) => preview,
            Some(Err(error)) => {
                self.status = error;
                return;
            }
            None => return,
        };
        if let Some(blocked) = preview.blocked {
            self.status = blocked;
            return;
        }
        if self.busy {
            self.status = "Wait for the current arena change to finish, then import again.".into();
            return;
        }
        let shared = preview.shared;
        let map = shared.map.clone().map(|map| {
            self.catalog
                .as_ref()
                .and_then(|c| c.maps.keys().find(|id| id.eq_ignore_ascii_case(&map)).cloned())
                .unwrap_or(map)
        });
        self.import = None;
        self.launch(
            Job::Change { host: shared.host, map: map.map(Some), background: Some(shared.background) },
            tx,
            ctx,
        );
    }

    // ---- classic layout ------------------------------------------------------------------

    pub fn render(&mut self, ui: &mut egui::Ui, rl_path: &str, tx: &Sender<AppMsg>, full_map: bool) {
        let ctx = ui.ctx().clone();
        self.poll(rl_path, &ctx);
        if !full_map || self.editor.is_some() || self.import.is_some() {
            self.ensure_catalog(&ctx);
        }
        let running = hebnix_sdk::process::is_rocket_league_running();
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.heading(t(if full_map { "nav-map-swapper" } else { "nav-arena-backgrounds" }));
            ui.separator();
            ui.label(if full_map {
                "Choose the map you want, then choose the arena it will replace. The arena keeps working online where the two maps match."
            } else {
                "Pick an arena, then choose where its sky, fog, trees and other scenery come from. Mix groups from different maps."
            });
        });
        ui.add_space(10.0);
        if !full_map {
            self.render_analysis(ui);
        }
        if full_map {
            self.render_swapper(ui, tx, &ctx, running);
        } else {
            self.render_backgrounds(ui, tx, &ctx, running);
        }
        ui.add_space(10.0);
        if self.busy {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Updating arenas…");
            });
            ui.add_space(10.0);
        }
        self.render_active(ui, tx, &ctx, running);
        self.render_editor_window(&ctx, tx, running);
        self.render_import_window(&ctx, tx, running);
    }

    fn render_analysis(&mut self, ui: &mut egui::Ui) {
        if let Some(error) = &self.analysis_error {
            ui.colored_label(ui.visuals().warn_fg_color, format!("Could not read the maps: {error}"));
        } else if self.analyzing() {
            let (done, total) = self.analysis_progress;
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(if total > 0 { format!("Reading maps ({done}/{total})…") } else { "Reading maps…".into() });
            });
        }
    }

    fn render_swapper(&mut self, ui: &mut egui::Ui, tx: &Sender<AppMsg>, ctx: &egui::Context, running: bool) {
        let arenas = self.arenas();
        if arenas.is_empty() {
            if !self.analyzing() {
                ui.label(t("render-no-supported-arena-packages-were-found"));
            }
            return;
        }
        if !arenas.iter().any(|(id, _)| *id == self.host) {
            self.host.clear();
        }
        if !arenas.iter().any(|(id, _)| *id == self.donor) {
            self.donor.clear();
        }
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label("Map you want");
            picker(ui, "swap_donor", &arenas, &mut self.donor, &mut self.donor_search);
            ui.add_space(8.0);
            ui.label("Arena it replaces");
            picker(ui, "swap_host", &arenas, &mut self.host, &mut self.host_search);
            ui.add_space(10.0);
            let valid = !self.busy && !running && !self.host.is_empty() && !self.donor.is_empty() && self.host != self.donor;
            ui.horizontal(|ui| {
                if ui.add_enabled(valid, egui::Button::new("Swap map")).clicked() {
                    self.set_map(self.host.clone(), Some(self.donor.clone()), tx, ctx);
                }
                let bulk = !self.busy && !running && !self.donor.is_empty() && !self.bulk_targets().is_empty();
                if ui.add_enabled(bulk, egui::Button::new("Swap every unchanged arena")).clicked() {
                    self.apply_all_prompt = true;
                }
            });
            if !self.host.is_empty() && self.host == self.donor {
                ui.small(t("render-choose-two-different-arenas"));
            }
        });
        if self.apply_all_prompt {
            let targets = self.bulk_targets().len();
            let mut open = true;
            let (mut confirm, mut cancel) = (false, false);
            egui::Window::new("Swap every unchanged arena")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(format!(
                        "{targets} arenas without a map swap will load {}. This can take a while.",
                        display_name(&self.donor)
                    ));
                    ui.label("Their background mixes stay.");
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        confirm = ui.add_enabled(targets > 0, egui::Button::new(t("render-apply-to-all"))).clicked();
                        cancel = ui.button(t("render-cancel")).clicked();
                    });
                });
            self.apply_all_prompt = open && !confirm && !cancel;
            if confirm {
                self.launch_all(tx, ctx);
            }
        }
    }

    fn render_backgrounds(&mut self, ui: &mut egui::Ui, tx: &Sender<AppMsg>, ctx: &egui::Context, running: bool) {
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.heading("Arenas");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(t("render-background-folder")).clicked() {
                        self.open_background_folder();
                    }
                    if ui.add_enabled(!self.busy && !running, egui::Button::new("Import code")).clicked() {
                        self.import = Some(Import::default());
                    }
                });
            });
            ui.add(egui::TextEdit::singleline(&mut self.search).hint_text(t("render-search-maps")).desired_width(240.0));
            ui.add_space(6.0);
            let query = self.search.trim().to_ascii_lowercase();
            let arenas: Vec<_> = self
                .arenas()
                .into_iter()
                .filter(|(id, name)| query.is_empty() || name.to_ascii_lowercase().contains(&query) || id.to_ascii_lowercase().contains(&query))
                .collect();
            if arenas.is_empty() && !self.analyzing() {
                ui.label(t("render-no-maps-match-the-filter"));
            }
            let mut open = None;
            egui::ScrollArea::vertical()
                .id_salt("background_arena_list")
                .max_height(360.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    // one row per arena: its name, an "Edited" chip when it has a change, and the
                    // button on the right. What changed is in the chip's tooltip and Active changes,
                    // so a long mix never widens the list past the window.
                    for (index, (id, name)) in arenas.iter().enumerate() {
                        let change = self.change_of(id);
                        let has_background = change.is_some_and(|c| !c.background.is_empty());
                        let summary = change.map(change_summary).unwrap_or_default();
                        let streams = self.catalog.as_ref().and_then(|c| c.maps.get(&self.level_of(id))).map(|m| m.streams);
                        let can_edit = !self.busy && !running && self.catalog.is_some();
                        let fill = if index % 2 == 1 { ui.visuals().faint_bg_color } else { egui::Color32::TRANSPARENT };
                        egui::Frame::NONE.fill(fill).inner_margin(egui::Margin::symmetric(6, 4)).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                let label = if has_background { "Edit background" } else { "Change background" };
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    let response = ui.add_enabled(can_edit, egui::Button::new(label));
                                    let response = match streams {
                                        Some(0) => response.on_hover_text("This arena cannot stream scenery; only colour grading can change."),
                                        _ if self.catalog.is_none() => response.on_disabled_hover_text("Waiting for the maps to be read."),
                                        _ => response,
                                    };
                                    if response.clicked() {
                                        open = Some(id.clone());
                                    }
                                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                        ui.add(egui::Label::new(name.as_str()).truncate());
                                        if change.is_some() {
                                            let chip = egui::Frame::NONE
                                                .stroke(egui::Stroke::new(1.0, ui.visuals().selection.bg_fill))
                                                .corner_radius(10.0)
                                                .inner_margin(egui::Margin::symmetric(8, 1))
                                                .show(ui, |ui| {
                                                    ui.small(if change.is_some_and(|c| c.stale) { "Needs applying again" } else { "Edited" });
                                                })
                                                .response;
                                            if !summary.is_empty() {
                                                chip.on_hover_text(summary.replace(" · ", "\n"));
                                            }
                                        }
                                    });
                                });
                            });
                        });
                    }
                });
            if let Some(id) = open {
                self.open_editor(&id);
            }
        });
        let _ = (tx, ctx);
    }

    fn render_active(&mut self, ui: &mut egui::Ui, tx: &Sender<AppMsg>, ctx: &egui::Context, running: bool) {
        let mut action: Option<Box<dyn FnOnce(&mut Self)>> = None;
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.heading(t("render-active-changes"));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let enabled = !self.busy && !running;
                    if !self.changes.is_empty() && ui.add_enabled(enabled, egui::Button::new(t("app-restore-all"))).clicked() {
                        action = Some(Box::new(|s: &mut Self| s.pending = Some(Job::RestoreAll)));
                    }
                    if self.stale_count() > 0 && ui.add_enabled(enabled, egui::Button::new("Apply again")).clicked() {
                        action = Some(Box::new(|s: &mut Self| s.pending = Some(Job::Reapply)));
                    }
                    if ui.button(t("btn-refresh")).clicked() {
                        action = Some(Box::new(|s: &mut Self| s.pending_refresh = true));
                    }
                });
            });
            ui.separator();
            if self.changes.is_empty() {
                ui.label(t("render-no-arena-backgrounds-are-changed"));
                return;
            }
            for (host, change) in self.changes.clone() {
                egui::Frame::NONE.inner_margin(egui::Margin::symmetric(0, 4)).show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.strong(display_name(&host));
                        if change.stale {
                            ui.colored_label(ui.visuals().warn_fg_color, "Needs applying again");
                        }
                        if change.offline_only {
                            ui.colored_label(ui.visuals().warn_fg_color, "Offline only");
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        for chip in chips(&change) {
                            chip_label(ui, &chip);
                        }
                    });
                    ui.horizontal(|ui| {
                        let enabled = !self.busy && !running;
                        if change.legacy.is_none() {
                            if ui.add_enabled(enabled && self.catalog.is_some(), egui::Button::new("Edit background")).clicked() {
                                let host = host.clone();
                                action = Some(Box::new(move |s: &mut Self| s.open_editor(&host)));
                            }
                            if ui.button("Copy code").clicked() {
                                let host = host.clone();
                                let ctx = ctx.clone();
                                action = Some(Box::new(move |s: &mut Self| s.copy_code(&host, &ctx)));
                            }
                            if change.map.is_some() && !change.background.is_empty() && ui.add_enabled(enabled, egui::Button::new("Remove map swap")).clicked() {
                                let host = host.clone();
                                action = Some(Box::new(move |s: &mut Self| s.pending = Some(Job::Change { host, map: Some(None), background: None })));
                            }
                        }
                        if ui.add_enabled(enabled, egui::Button::new(t("app-restore"))).clicked() {
                            let host = host.clone();
                            action = Some(Box::new(move |s: &mut Self| s.pending = Some(Job::Restore(host))));
                        }
                    });
                });
                ui.separator();
            }
        });
        if let Some(action) = action {
            action(self);
        }
        self.run_pending(tx, ctx);
    }

    fn run_pending(&mut self, tx: &Sender<AppMsg>, ctx: &egui::Context) {
        if std::mem::take(&mut self.pending_refresh) {
            self.web.clear();
            self.catalog_dirty();
            let path = self.last_rl_path.clone();
            self.refresh(&path, ctx);
        }
        if let Some(job) = self.pending.take() {
            self.launch(job, tx, ctx);
        }
    }

    fn render_editor_window(&mut self, ctx: &egui::Context, tx: &Sender<AppMsg>, running: bool) {
        let Some(mut editor) = self.editor.clone() else {
            return;
        };
        let Some(catalog) = self.catalog.clone() else {
            return;
        };
        let level = self.level_of(&editor.host);
        let (used, room) = self.editor_budget(&editor);
        let problem = self.editor_problem(&editor);
        let (mut apply, mut close, mut remove) = (false, false, false);
        let modal = egui::Modal::new(egui::Id::new("arena_background_editor_classic")).show(ctx, |ui| {
                ui.set_width(520.0_f32.min((ctx.content_rect().width() - 48.0).max(200.0)));
                ui.heading(format!("Background for {}", display_name(&editor.host)));
                ui.separator();
                if level != editor.host {
                    ui.weak(format!("This arena loads {}; the background changes that map.", display_name(&level)));
                }
                ui.weak("Each group keeps the arena's own scenery unless you pick a map to take it from.");
                ui.add_space(6.0);
                egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                    egui::Grid::new("arena_background_groups").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                        for group in Group::ALL {
                            let sources = catalog.sources(&level, &editor.host, group);
                            let usable = !sources.is_empty() && (!group.streamed() || room > 0);
                            ui.label(group.label()).on_hover_text(group.hint());
                            let current = editor.plan.get(&group).cloned();
                            // packages a choice adds on top of the other groups' picks
                            let mut others = editor.plan.clone();
                            others.remove(&group);
                            let others_used = catalog.streamed_packages(&others).len();
                            let free = room.saturating_sub(others_used);
                            let cost = |source: &str| {
                                if !group.streamed() {
                                    return String::new();
                                }
                                let mut with = others.clone();
                                with.insert(group, source.to_string());
                                let adds = catalog.streamed_packages(&with).len().saturating_sub(others_used);
                                match adds {
                                    0 => "   no extra packages".to_string(),
                                    n if n > free => format!("   +{n} package{}, only {free} free", if n == 1 { "" } else { "s" }),
                                    n => format!("   +{n} package{}", if n == 1 { "" } else { "s" }),
                                }
                            };
                            let text = current.as_deref().map(display_name).unwrap_or_else(|| "Original".into());
                            ui.add_enabled_ui(usable || current.is_some(), |ui| {
                                egui::ComboBox::from_id_salt(("arena_group", group.id()))
                                    .selected_text(text)
                                    .width(260.0)
                                    .height(320.0)
                                    .show_ui(ui, |ui| {
                                        if ui.selectable_label(current.is_none(), "Original").clicked() {
                                            editor.plan.remove(&group);
                                        }
                                        for source in &sources {
                                            let picked = current.as_deref() == Some(source.as_str());
                                            let mut text = egui::text::LayoutJob::default();
                                            text.append(&display_name(source), 0.0, egui::TextFormat {
                                                color: ui.visuals().text_color(),
                                                ..Default::default()
                                            });
                                            text.append(&cost(source), 0.0, egui::TextFormat {
                                                color: ui.visuals().weak_text_color(),
                                                font_id: egui::FontId::proportional(12.0),
                                                ..Default::default()
                                            });
                                            if ui.selectable_label(picked, text).clicked() {
                                                editor.plan.insert(group, source.clone());
                                            }
                                        }
                                    });
                            });
                            ui.end_row();
                        }
                    });
                });
                ui.add_space(6.0);
                let over = used > room;
                ui.add(
                    egui::ProgressBar::new(if room == 0 { 1.0 } else { (used as f32 / room as f32).min(1.0) })
                        .text(format!("Scenery packages: {used} / {room}"))
                        .fill(if over { ui.visuals().warn_fg_color } else { ui.visuals().selection.bg_fill }),
                );
                if !over {
                    ui.weak(format!(
                        "Each map you take scenery from loads its own packages next to the arena, and {} has room for {room}. \
                         Taking several groups from one map usually costs less. Colour grading is free.",
                        display_name(&editor.host)
                    ));
                }
                if let Some(problem) = &problem {
                    ui.colored_label(ui.visuals().warn_fg_color, problem);
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let can = !self.busy && !running && problem.is_none();
                    apply = ui.add_enabled(can, egui::Button::new("Apply")).clicked();
                    let has = self.change_of(&editor.host).is_some_and(|c| !c.background.is_empty());
                    if has {
                        remove = ui.add_enabled(!self.busy && !running, egui::Button::new("Remove background")).clicked();
                    }
                    close = ui.button(t("render-cancel")).clicked();
                });
            });
        if close || modal.should_close() {
            self.editor = None;
            return;
        }
        self.editor = Some(editor.clone());
        if remove {
            self.editor = None;
            self.set_background(editor.host, Plan::new(), tx, ctx);
        } else if apply {
            self.apply_editor(tx, ctx);
        }
    }

    fn render_import_window(&mut self, ctx: &egui::Context, tx: &Sender<AppMsg>, running: bool) {
        let Some(import) = self.import.clone() else {
            return;
        };
        let mut code = import.code.clone();
        let preview = self.import_preview();
        let (mut apply, mut close) = (false, false);
        let modal = egui::Modal::new(egui::Id::new("arena_import_classic")).show(ctx, |ui| {
                ui.set_width(460.0_f32.min((ctx.content_rect().width() - 48.0).max(200.0)));
                ui.heading("Import arena code");
                ui.separator();
                ui.label("Paste a code someone shared. You will see what changes before anything is applied.");
                ui.add(egui::TextEdit::singleline(&mut code).hint_text("HBX1.…").desired_width(f32::INFINITY));
                ui.add_space(6.0);
                let mut can = false;
                match &preview {
                    None => {}
                    Some(Err(error)) => {
                        ui.colored_label(ui.visuals().warn_fg_color, error);
                    }
                    Some(Ok(preview)) => {
                        ui.strong(display_name(&preview.shared.host));
                        for line in preview_lines(preview) {
                            ui.label(line);
                        }
                        for row in &preview.rows {
                            let text = format!("{}: {}", row.group.label(), display_name(&row.source));
                            if row.works {
                                ui.label(format!("✓ {text}"));
                            } else {
                                ui.weak(format!("✗ {text} (skipped: not available here)"));
                            }
                        }
                        if let Some(blocked) = &preview.blocked {
                            ui.colored_label(ui.visuals().warn_fg_color, blocked);
                        } else {
                            can = true;
                        }
                    }
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    apply = ui.add_enabled(can && !self.busy && !running, egui::Button::new("Import")).clicked();
                    close = ui.button(t("render-cancel")).clicked();
                });
            });
        if close || modal.should_close() {
            self.import = None;
            return;
        }
        if code != import.code {
            self.set_import_code(code);
        }
        if apply {
            self.apply_import(tx, ctx);
        }
    }
}

/// What applying an import changes about the host's current state.
fn preview_lines(preview: &ImportPreview) -> Vec<String> {
    let mut lines = Vec::new();
    match (&preview.shared.map, preview.existing.as_ref().and_then(|c| c.map.as_ref())) {
        (Some(map), _) => lines.push(format!("Loads the complete map {}.", display_name(map))),
        (None, Some(current)) => lines.push(format!("Keeps its current map swap ({}).", display_name(current))),
        (None, None) => {}
    }
    if preview.existing.as_ref().is_some_and(|c| !c.background.is_empty()) {
        lines.push("Replaces this arena's current background.".into());
    }
    if preview.shared.background.is_empty() && preview.shared.map.is_some() {
        lines.push("Removes this arena's background mix.".into());
    }
    lines
}

/// A short description of a change for lists.
fn change_summary(change: &HostChange) -> String {
    if let Some(legacy) = &change.legacy {
        return legacy.clone();
    }
    chips(change).join(" · ")
}

/// One label per layer of a change: the map swap, then each background group.
fn chips(change: &HostChange) -> Vec<String> {
    if let Some(legacy) = &change.legacy {
        return vec![format!("{legacy} (older version, restore only)")];
    }
    let mut chips = Vec::new();
    if let Some(map) = &change.map {
        chips.push(format!("Map: {}", display_name(map)));
    }
    for (group, source) in &change.background {
        chips.push(format!("{}: {}", group.label(), display_name(source)));
    }
    chips
}

fn chip_label(ui: &mut egui::Ui, text: &str) {
    let stroke = ui.visuals().widgets.noninteractive.bg_stroke;
    egui::Frame::NONE
        .stroke(stroke)
        .corner_radius(10.0)
        .inner_margin(egui::Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.small(text);
        });
}

fn picker(ui: &mut egui::Ui, id: &str, rows: &[(String, String)], value: &mut String, search: &mut String) {
    let selected = rows.iter().find(|(row, _)| row == value).map(|(_, name)| name.clone()).unwrap_or_else(|| "Choose an arena".into());
    egui::ComboBox::from_id_salt(id)
        .selected_text(selected)
        .width(360.0)
        .height(320.0)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show_ui(ui, |ui| {
            ui.set_min_height(300.0);
            ui.horizontal(|ui| {
                ui.label(t("spoofer-filter"));
                ui.add(egui::TextEdit::singleline(search).hint_text(t("render-search-maps")).desired_width(180.0));
                if ui.small_button(t("spoofer-clear")).clicked() {
                    search.clear();
                }
            });
            ui.separator();
            let query = search.trim().to_ascii_lowercase();
            let mut found = false;
            for (row, name) in rows {
                if query.is_empty() || name.to_ascii_lowercase().contains(&query) || row.to_ascii_lowercase().contains(&query) {
                    found = true;
                    ui.selectable_value(value, row.clone(), name);
                }
            }
            if !found {
                ui.weak(t("render-no-maps-match-the-filter"));
            }
        });
}
