use super::*;
use crate::item_cleanup::delivery::live_loadout;

#[derive(serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum WebAction {
    DismissMessage,
    CancelQueuedImport,
    StockEngine { team: usize, product: i32, #[serde(default)] both: bool },
    Creator { action: super::creator::Action },
    Previews {
        positions: Vec<usize>,
    },
    Account {
        index: Option<usize>,
    },
    Import {
        code: String,
    },
    Plan {
        base: usize,
        target: usize,
        replace: bool,
        name: String,
        #[serde(default)]
        swap: bool,
    },
    SaveImport {
        apply: bool,
    },
    CancelImport,
    Copy {
        position: usize,
        bakkes: bool,
    },
    Open {
        position: usize,
        kind: String,
    },
    Close,
    Team {
        team: usize,
    },
    Colour {
        team: usize,
        primary: bool,
        index: u8,
    },
    /// any RGB: handled by the app, which adds it to the car palette
    CustomColour {
        team: usize,
        primary: bool,
        rgb: [u8; 3],
    },
    Item {
        team: usize,
        slot: u8,
        /// An owned instance; none empties a slot the garage can leave empty.
        option: Option<usize>,
        /// Puts it on both teams.
        #[serde(default)]
        both: bool,
    },
    /// opens a slot in the editor (`255` for the colours)
    Slot {
        slot: u8,
    },
    Confirm {
        name: Option<String>,
        destination: Option<usize>,
    },
}

impl WebAction {
    pub(crate) fn refreshes_inventory(&self) -> bool {
        // Editing a preset changes no owned items, so saving it leaves the inventory alone.
        matches!(self, Self::SaveImport { .. } | Self::Import { .. }
            | Self::Creator { action: super::creator::Action::Finish { .. } })
    }
}

/// Body, decal, wheels, boost, antenna, topper, paint finish, accent finish,
/// engine audio, trail and goal explosion, in the garage's order.
pub(super) const SLOTS: &[u8] = &[0, 1, 2, 3, 4, 5, 7, 12, 13, 14, 15];
/// The editor's colours tab, which is not an item slot.
pub(super) const PAINT: u8 = u8::MAX;
/// One body for both teams: the game resets a preset whose teams' bodies differ.
pub(super) const SHARED_SLOTS: &[u8] = &[0];
/// Slots the garage can leave empty: decal, antenna, topper, both finishes, engine audio.
pub(super) const OPTIONAL_SLOTS: &[u8] = &[1, 4, 5, 7, 12, 13];

pub(super) fn category(slot: u8) -> Option<SwapCategory> {
    match slot {
        0 => Some(SwapCategory::Bodies),
        7 | 12 => Some(SwapCategory::Finishes),
        _ => category_for_equip_slot(slot),
    }
}

fn editor_slot_name(slot: u8) -> String {
    match slot {
        7 => "Paint Finish".into(),
        12 => "Accent Finish".into(),
        _ => slot_name(slot),
    }
}

/// What a team's slot holds: the product, and the instance when the preset names one.
fn equipped(preset: &loadout_code::Preset, changes: &[(usize, usize, u64, u64)], team: usize, slot: u8) -> (i32, Option<(u64, u64)>) {
    let paint = &preset.teams[team];
    let mut product = paint.products[slot as usize];
    let change = changes.iter().find(|(t, s, _, _)| *t == team && *s == slot as usize).map(|(_, _, upper, lower)| (*upper, *lower));
    // Old saves keep finishes only in TeamPaint; the game moves them into the slots.
    // A finish just set to None stays None.
    if change.is_none() && product == 0 && slot == 7 { product = paint.team_finish; }
    if change.is_none() && product == 0 && slot == 12 { product = paint.custom_finish; }
    let instance = change
        .or_else(|| paint.items[slot as usize].and_then(|index| preset.items.get(index)).map(|item| (item.instance_upper, item.instance_lower)));
    (product, instance)
}

/// Items picked in the editor, equipped in the running game as they are picked.
/// They stay only when Save is clicked; anything else puts the originals back.
pub(super) struct Preview {
    jobs: mpsc::Sender<PreviewJob>,
    /// The instance now equipped in game for each (team, slot) picked.
    shown: Vec<(usize, usize, u64, u64)>,
    error: std::sync::Arc<std::sync::Mutex<Option<String>>>,
}

enum PreviewJob {
    Show { changes: Vec<(usize, usize, u64, u64)>, originals: Vec<(usize, usize, u64, u64)> },
    /// The edit was saved another way: keep what is shown.
    Keep,
    /// Saves the edit with what is shown kept, or puts the originals back.
    End { edit: Option<Edit>, done: Option<mpsc::Sender<Result<(), String>>> },
}

impl Preview {
    fn start(save: PathBuf, position: usize, ctx: egui::Context) -> Self {
        let (jobs, receive) = mpsc::channel();
        let error = std::sync::Arc::new(std::sync::Mutex::new(None));
        let shared = error.clone();
        std::thread::spawn(move || {
            // One command at a time, in the order the items were picked.
            for job in receive {
                match job {
                    PreviewJob::Show { changes, originals } => {
                        let result = live_loadout::preview(&save, position, &changes, &originals);
                        *shared.lock().unwrap() = result.err();
                        ctx.request_repaint();
                    }
                    PreviewJob::Keep => { live_loadout::keep_preview(); return; }
                    PreviewJob::End { edit, done } => {
                        let result = match edit {
                            Some(edit) => { live_loadout::keep_preview(); live_loadout::apply(&save, &edit) }
                            None => live_loadout::revert_preview(|_| true),
                        };
                        if let Some(done) = done { let _ = done.send(result); }
                        ctx.request_repaint();
                        return;
                    }
                }
            }
            // The editor went away without ending the preview.
            let _ = live_loadout::revert_preview(|_| true);
        });
        Self { jobs, shown: Vec::new(), error }
    }
}

impl LoadoutsPanel {
    /// Ends the editor's in-game preview: `edit` saves, none puts the originals back.
    fn end_preview(&mut self, edit: Option<Edit>, after: After) {
        let Some(preview) = self.preview.take() else { return };
        let (send, receive) = mpsc::channel();
        let _ = preview.jobs.send(PreviewJob::End { edit, done: Some(send) });
        // A change already being saved keeps the list's status; this one ends quietly.
        if self.live_job.is_none() { self.live_job = Some(receive); self.live_after = Some(after); }
    }

    pub(crate) fn set_message(&mut self, message: String) {
        self.message = message;
    }

    /// picks a colour just added to the car palette at `index`, in the open
    /// loadout editor or preset creator, and shows it in their swatches
    pub(crate) fn use_palette_colour(&mut self, team: usize, primary: bool, index: u8, rgb: [u8; 3]) {
        if let Some((_, LoadoutDialog::Edit { preset, palettes: PaletteLoad::Ready(Ok(palettes)), .. })) = self.dialog.as_mut() {
            show_palette_cell(palettes, team, primary, index, rgb);
            if primary { preset.teams[team].team_color = index; } else { preset.teams[team].custom_color = index; }
        } else {
            self.creator_use_palette_colour(team, primary, index, rgb);
        }
    }

    pub(crate) fn sync_global_save(&mut self, path: Option<&Path>, refresh: bool) {
        if let Some(job) = &self.summary_job {
            match job.try_recv() {
                Ok(summary) => {
                    self.save = summary.save;
                    self.accounts = summary.accounts;
                    self.names = summary.names;
                    self.bodies = summary.bodies;
                    self.message = summary.message;
                    self.summary_job = None;
                }
                Err(TryRecvError::Disconnected) => {
                    self.summary_job = None;
                    self.message = "Could not read Rocket League saves".into();
                }
                Err(TryRecvError::Empty) => (),
            }
        }
        let initial = !self.loaded;
        if initial { self.loaded = true; }
        if !self.preview_recovered {
            self.preview_recovered = true;
            // A preview an earlier Hebnix left in game, when its watchdog couldn't undo it.
            let me = std::process::id();
            std::thread::spawn(move || live_loadout::revert_preview_until_done(|owner| owner != me, || false));
        }
        let moved = path.is_some_and(|path| self.save.as_deref() != Some(path));
        // Rocket League alternates <id>.save and <id>_2.save as it saves: the same
        // account in its other file keeps the list, the open editor and the creator.
        let changed = moved && path.zip(self.save.as_deref()).is_none_or(|(path, save)| main_save_path(path) != main_save_path(save));
        if moved && !changed { self.save = path.map(Path::to_path_buf); }
        if changed {
            self.save = path.map(Path::to_path_buf);
            self.names.clear(); self.bodies.clear();
            self.creator = None;
            self.dialog = None; self.code = None; self.mode = SaveMode::Replace;
            self.base = 0; self.target = 0;
        }
        if initial || changed || refresh {
            // Save discovery and decryption can take seconds. Opening a tab
            // must not do that work on the UI thread or build unused previews.
            let requested = path.map(Path::to_path_buf).or_else(|| self.save.clone());
            self.save = requested.clone();
            let (send, receive) = mpsc::channel();
            self.summary_job = Some(receive);
            std::thread::spawn(move || {
                let mut panel = LoadoutsPanel::default();
                panel.refresh_accounts();
                if let Some(path) = requested { panel.save = Some(path); }
                panel.reload();
                let _ = send.send(SaveSummary { save: panel.save, accounts: panel.accounts,
                    names: panel.names, bodies: panel.bodies, message: panel.message });
            });
        }
    }

    pub(crate) fn creator_page_snapshot(&mut self, swapper: &mut SwapperState, cooked: &Path, ctx: &egui::Context) -> Value {
        if let Some(job) = &self.creator_job {
            let result = match job.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Disconnected) => Some(Err("Creating the preset stopped unexpectedly.".into())),
                Err(TryRecvError::Empty) => { ctx.request_repaint_after(std::time::Duration::from_millis(200)); None }
            };
            if let Some(result) = result {
                self.creator_job = None;
                // Ends the page's creating overlay.
                self.creator_attempt = self.creator_attempt.wrapping_add(1);
                match result {
                    Ok(()) => { self.creator = None; self.reload(); self.message = "Loadout Created".into(); }
                    Err(error) => { self.reload(); self.message = error; }
                }
            }
        }
        let live = hebnix_sdk::process::is_rocket_league_running() && self.save.as_deref().is_some_and(live_loadout::available);
        json!({"live": live, "creating": self.creator_job.is_some(),"page": "preset-creator", "creator": self.creator_snapshot(swapper, cooked, ctx),
            "rows": self.names.iter().enumerate().map(|(position, name)| json!({"position":position,"name":name})).collect::<Vec<_>>(),
            "message":self.message, "creatorAttempt":self.creator_attempt,
            "closed": !hebnix_sdk::process::is_rocket_league_running(), "loading": self.summary_job.is_some()})
    }

    pub(crate) fn web_snapshot(
        &mut self,
        swapper: &mut SwapperState,
        catalog_loading: bool,
        cooked: &Path,
        ctx: &egui::Context,
    ) -> Value {
        if !self.loaded {
            self.loaded = true;
            self.refresh_accounts();
            self.reload();
        }
        self.web_plan(swapper);
        // Closing the editor any way but Save puts back what it showed in game.
        if self.preview.is_some() && !matches!(self.dialog, Some((_, LoadoutDialog::Edit { .. }))) {
            self.end_preview(None, After::Message(String::new()));
        }
        if let Some(error) = self.preview.as_ref().and_then(|preview| preview.error.lock().unwrap().take()) {
            self.message = error;
        }
        if let Some(job) = &self.live_job {
            match job.try_recv() {
                Ok(result) => { self.live_job = None; let after = self.live_after.take(); self.finish_one(result, after, true); }
                Err(TryRecvError::Disconnected) => {
                    self.live_job = None;
                    self.live_after = None;
                    self.finish_one(Err("The loadout change stopped unexpectedly.".into()), None, true);
                }
                Err(TryRecvError::Empty) => ctx.request_repaint_after(std::time::Duration::from_millis(200)),
            }
        }
        // The save list loads off the UI thread: show it as soon as it's in.
        if self.summary_job.is_some() { ctx.request_repaint_after(std::time::Duration::from_millis(100)); }
        if let Some(job) = &self.spawn_job {
            let result = match job.result.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Disconnected) => Some(Err("The import stopped unexpectedly.".into())),
                Err(TryRecvError::Empty) => { ctx.request_repaint_after(std::time::Duration::from_millis(if job.waiting() { 1000 } else { 200 })); None }
            };
            if let Some(result) = result {
                self.spawn_job = None;
                self.reload();
                self.message = result.unwrap_or_else(|error| error);
            }
        }
        let closed = !hebnix_sdk::process::is_rocket_league_running();
        let live = !closed && self.save.as_deref().is_some_and(live_loadout::available);
        // Rocket League alternates <id>.save and <id>_2.save, so match the account id.
        let id = self.save.as_deref().and_then(|path| path.file_stem()?.to_str())
            .map(|stem| stem.split('_').next().unwrap_or(stem).to_ascii_lowercase());
        let account = self
            .accounts
            .iter()
            .position(|account| Some(&account.path) == self.save.as_ref() || id.as_deref() == Some(account.account_id.as_str()));
        let rows: Vec<_> = self.names.iter().zip(&self.bodies).enumerate().map(|(position, (name, body))| {
            let car = swapper.product_name(SwapCategory::Bodies, *body).unwrap_or_else(|| {
                t(if catalog_loading { "app-loading-item-catalogs" } else { "loadouts-unknown-car" })
            });
            let image = if self.web_previews.contains(&position) {
                swapper.web_loadout_preview(ctx, SwapCategory::Bodies, cooked, *body)
            } else { None };
            json!({ "position": position, "name": name, "body": body, "car": car, "image": image })
        }).collect();
        let spawn_plan = self.spawn_plan.as_ref().filter(|_| !self.swap).map(|(_, plan)| match plan {
            Ok(plan) => plan.preview(),
            Err(error) => json!({ "error": error }),
        });
        let plan = self.plan.as_ref().filter(|_| self.swap).map(|(_, plan)| match plan {
            Ok(plan) => {
                let rows: Vec<_> = plan.rows.iter().map(|row| {
                    let you = row.skipped.as_ref().map_or_else(|| row.you.clone(), |reason| format!("{} ({reason})", row.you));
                    json!([slot_name(row.slot), row.others, you, row.affects.join(", ")])
                }).collect();
                json!({ "rows": rows, "name": plan.name,
                    "note": t_args("loadouts-bakkes-plan-note", &[("base", self.names.get(plan.base).map_or("", String::as_str).into())]) })
            }
            Err(error) => json!({ "error": error }),
        });
        let dialog = self.web_dialog(swapper, cooked, ctx);
        let mut labels: serde_json::Map<String, Value> = [
            ("description", "loadouts-description"),
            ("save", "loadouts-save"),
            ("refresh", "loadouts-refresh-saves"),
            ("noSave", "loadouts-no-save"),
            ("select", "loadouts-select-save"),
            ("import", "loadouts-import-title"),
            ("hint", "loadouts-import-hint"),
            ("closed", "loadouts-close-game"),
            ("cars", "loadouts-cars"),
            ("list", "loadouts-list-title"),
            ("search", "loadouts-search"),
            ("copy", "loadouts-copy-code"),
            ("lds", "loadouts-format-lds"),
            ("bakkes", "loadouts-format-bakkes"),
            ("edit", "loadouts-edit"),
            ("move", "loadouts-move"),
            ("delete", "loadouts-delete"),
            ("confirm", "loadouts-save-changes"),
            ("cancel", "loadouts-cancel"),
            ("position", "loadouts-move-position"),
            ("blue", "loadouts-team-blue"),
            ("orange", "loadouts-team-orange"),
            ("owned", "loadouts-owned-only"),
            ("primary", "loadouts-primary-colour"),
            ("secondary", "loadouts-secondary-colour"),
            ("itemSearch", "loadouts-search-items"),
            ("base", "loadouts-bakkes-base"),
            ("baseHint", "loadouts-bakkes-base-hint"),
            ("name", "loadouts-bakkes-name"),
            ("target", "loadouts-bakkes-target"),
            ("new", "loadouts-bakkes-mode-new"),
            ("replace", "loadouts-bakkes-mode-replace"),
            ("apply", "loadouts-import-apply"),
            ("importOnly", "loadouts-import-only"),
            ("spawn", "loadouts-bakkes-method-spawn"),
            ("swap", "loadouts-bakkes-method-swap"),
            ("importEquip", "loadouts-bakkes-import-equip"),
            ("empty", "loadouts-empty"),
        ]
        .into_iter()
        .map(|(key, message)| (key.to_owned(), Value::String(t(message))))
        .collect();
        labels.insert(
            "plan".into(),
            Value::Array(
                [
                    "loadouts-bakkes-col-slot",
                    "loadouts-bakkes-col-others",
                    "loadouts-bakkes-col-you",
                    "loadouts-bakkes-col-affects",
                ]
                .into_iter()
                .map(|message| Value::String(t(message)))
                .collect(),
            ),
        );
        json!({
            "page": "loadouts", "rows": rows, "account": account, "loading": self.summary_job.is_some(),
            "preview_positions": self.web_previews, "creatorAttempt": self.creator_attempt,
            "accounts": self.accounts.iter().map(|account| &account.display_name).collect::<Vec<_>>(),
            "closed": closed, "live": live, "saving": self.live_job.is_some() || self.spawn_job.as_ref().is_some_and(|job| !job.waiting()),
            "queued": self.spawn_job.as_ref().filter(|job| job.waiting()).map(|job| &job.name),
            "input": self.input, "message": self.message, "dialog": dialog,
            "import": self.code.as_ref().map(|code| {
                let mut summary = t_args("loadouts-bakkes-summary", &[("count", code.blue.items.len().to_string().into())]);
                if code.blue.colors.is_some() {
                    summary.push_str(&format!(" · {}", t("loadouts-bakkes-colours")));
                }
                json!({ "base": self.base, "target": self.target, "replace": self.mode == SaveMode::Replace,
                    "name": self.name, "summary": summary, "swap": self.swap, "preview": spawn_plan.or(plan) })
            }),
            "labels": labels,
        })
    }

    fn web_plan(&mut self, swapper: &SwapperState) {
        let (Some(save), Some(code), Some(last)) = (
            self.save.as_deref(),
            self.code.as_ref(),
            self.names.len().checked_sub(1),
        ) else {
            // the save is reloading (an import just wrote it): a plan for the old list
            // would point past the empty one
            self.plan = None;
            self.spawn_plan = None;
            return;
        };
        self.base = self.base.min(last);
        if !self.swap {
            let key = self.name.clone();
            if self.spawn_plan.as_ref().is_none_or(|(built, _)| *built != key) {
                let plan = spawn_import::build_spawn_plan(save, code, swapper, &self.names, key.clone());
                self.spawn_plan = Some((key, plan));
            }
            return;
        }
        // the import replaces the base preset itself
        self.mode = SaveMode::Replace;
        self.target = self.base;
        let key = (self.base, self.mode, self.target, self.name.clone());
        if self.plan.as_ref().is_none_or(|(built, _)| *built != key) {
            let plan = build_plan(save, code, swapper, &self.names, key.clone());
            self.plan = Some((key, plan));
        }
    }

    fn web_dialog(
        &mut self,
        swapper: &mut SwapperState,
        cooked: &Path,
        ctx: &egui::Context,
    ) -> Option<Value> {
        let (position, dialog) = self.dialog.as_mut()?;
        let current = self.names.get(*position)?;
        Some(match dialog {
            LoadoutDialog::Delete => json!({ "kind": "delete", "position": position,
                "message": t_args("loadouts-delete-confirm", &[("name", current.as_str().into())]) }),
            LoadoutDialog::Move(target, _) => {
                json!({ "kind": "move", "position": position, "name": current, "target": *target - 1 })
            }
            LoadoutDialog::Edit {
                name,
                preset,
                expected,
                owned,
                team,
                changes,
                palettes,
                active,
                ..
            } => {
                if let PaletteLoad::Loading(job) = palettes {
                    match job.try_recv() {
                        Ok(result) => *palettes = PaletteLoad::Ready(result),
                        Err(TryRecvError::Disconnected) => {
                            *palettes = PaletteLoad::Ready(Err(
                                "Could not load the car colour palettes.".into(),
                            ))
                        }
                        Err(TryRecvError::Empty) => {}
                    }
                }
                let paint = &preset.teams[*team];
                let palette = match palettes {
                    PaletteLoad::Loading(_) => json!({ "loading": true }),
                    PaletteLoad::Ready(Err(error)) => json!({ "error": error }),
                    PaletteLoad::Ready(Ok(palettes)) => {
                        json!({ "primary": palettes[*team], "secondary": palettes[2] })
                    }
                };
                let paint_label = |id: i64| crate::patcher::painted_swap::factory_paint_label(id);
                let paint_rgb = |id: i64| crate::patcher::painted_swap::factory_paint_rgb(id);
                let body = paint.products[0] as i64;
                let slots: Vec<_> = SLOTS.iter().filter_map(|&slot| {
                    let category = category(slot)?;
                    let (product, instance) = equipped(preset, changes, *team, slot);
                    // The paint of what is equipped, when the instance is one this account owns.
                    let held = instance.and_then(|(upper, lower)| owned.iter().find(|o| o.1 == upper && o.2 == lower));
                    let empty = if slot == 13 { "Default" } else { "None" };
                    let mut current = swapper.product_name(category, product as i64)
                        .unwrap_or_else(|| if product == 0 { empty.into() } else { format!("#{product}") });
                    if let Some(&(_, _, _, colour)) = held && colour > 0 { current.push_str(&format!(" · {}", paint_label(colour))); }
                    let image = swapper.web_loadout_preview(ctx, category, cooked, product as i64);
                    let before = equipped(expected, &[], *team, slot).0;
                    let changed = changes.iter().any(|(t, s, _, _)| *t == *team && *s == slot as usize) || product != before;
                    let mut model = json!({ "slot": slot, "name": editor_slot_name(slot), "current": current, "image": image,
                        "product": product, "changed": changed, "shared": SHARED_SLOTS.contains(&slot),
                        "optional": OPTIONAL_SLOTS.contains(&slot).then_some(empty) });
                    if slot != *active { return Some(model); }
                    // One entry per item; its owned colours are picked separately. An
                    // item owned twice in one colour is listed once.
                    let mut items: Vec<(i32, String, Vec<(i64, usize)>)> = Vec::new();
                    for (index, &(id, upper, lower, colour)) in owned.iter().enumerate() {
                        if !swapper.loadout_item_compatible(category, id as i64, body) { continue; }
                        let Some(label) = swapper.product_name(category, id as i64) else { continue };
                        let entry = match items.iter().position(|(product, ..)| *product == id) {
                            Some(at) => &mut items[at],
                            None => { items.push((id, label, Vec::new())); items.last_mut().unwrap() }
                        };
                        let mine = instance == Some((upper, lower));
                        match entry.2.iter_mut().find(|(paint, _)| *paint == colour) {
                            // Keep the equipped instance when it is one of the copies.
                            Some(variant) => if mine { variant.1 = index; },
                            None => entry.2.push((colour, index)),
                        }
                    }
                    items.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()));
                    let choices: Vec<_> = items.into_iter().map(|(id, label, mut variants)| {
                        variants.sort_by_key(|(paint, _)| *paint);
                        let selected = id == product;
                        let current_paint = held.filter(|_| selected).map_or(0, |held| held.3);
                        // Picking the item keeps its colour, else takes it unpainted if owned.
                        let option = variants.iter().find(|(paint, _)| selected && *paint == current_paint)
                            .or_else(|| variants.iter().find(|(paint, _)| *paint == 0)).unwrap_or(&variants[0]).1;
                        // Colours only for items this account owns in more than one paint.
                        let colours: Vec<_> = if variants.len() > 1 { variants.iter().map(|&(paint, option)| json!({
                            "option": option, "label": if paint == 0 { "Unpainted".to_owned() } else { paint_label(paint) },
                            "rgb": paint_rgb(paint), "selected": selected && paint == current_paint,
                        })).collect() } else { Vec::new() };
                        let only = (variants.len() == 1 && variants[0].0 > 0).then(|| paint_label(variants[0].0));
                        json!({ "product": id, "label": label, "option": option, "selected": selected, "colours": colours, "paint": only,
                            "image": swapper.web_loadout_preview(ctx, category, cooked, id as i64) })
                    }).collect();
                    let engines: Vec<_> = if slot == 13 { swapper.owned_engine_audio_ids().iter().copied().collect::<Vec<_>>().into_iter().filter_map(|id| Some(json!({
                        "product": i32::try_from(id).ok()?, "label": swapper.product_name(category, id)?,
                        "image": swapper.web_loadout_preview(ctx, category, cooked, id) }))).collect() } else { Vec::new() };
                    model["choices"] = json!(choices);
                    model["engines"] = json!(engines);
                    Some(model)
                }).collect();
                let before = &expected.teams[*team];
                json!({ "kind": "edit", "position": position, "name": name, "team": team, "slots": slots, "palette": palette,
                    "active": if *active == PAINT { json!("paint") } else { json!(active) },
                    "primary": paint.team_color, "secondary": paint.custom_color,
                    "paintChanged": paint.team_color != before.team_color || paint.custom_color != before.custom_color,
                    // A body change is one change, though both teams get it.
                    "changes": changes.iter().filter(|(t, s, _, _)| *t == 0 || !SHARED_SLOTS.contains(&(*s as u8))).count() + (0..2).filter(|&t| preset.teams[t].team_color != expected.teams[t].team_color
                        || preset.teams[t].custom_color != expected.teams[t].custom_color).count() })
            }
        })
    }

    pub(crate) fn web_action(
        &mut self,
        action: WebAction,
        swapper: &mut SwapperState,
        cooked: &Path,
        presets: &mut PresetStore,
        spoofer: &std::sync::Arc<crate::spoofer::SpooferManager>,
        live_cosmetics: bool,
        ctx: &egui::Context,
    ) -> Option<String> {
        // One import at a time. Presets can change while it waits for the game, not while it makes the preset.
        if let Some(job) = &self.spawn_job && (matches!(action, WebAction::Import { .. } | WebAction::SaveImport { .. })
            || !job.waiting() && matches!(action, WebAction::Open { .. } | WebAction::Confirm { .. })) {
            return None;
        }
        let closed = !hebnix_sdk::process::is_rocket_league_running();
        // Editing, renaming and deleting presets also work in a running game through Live Cosmetics.
        let live = !closed && self.live_job.is_none() && self.save.as_deref().is_some_and(live_loadout::available);
        match action {
            WebAction::DismissMessage => self.message.clear(),
            WebAction::CancelQueuedImport => if let Some(job) = self.spawn_job.as_ref().filter(|job| job.waiting()) { job.cancel(); },
            WebAction::StockEngine { team, product, both } if team < 2 && swapper.owned_engine_audio_ids().contains(&(product as i64)) => {
                if let Some((_, LoadoutDialog::Edit { preset, changes, .. })) = &mut self.dialog {
                    for team in if both { vec![0, 1] } else { vec![team] } {
                        preset.teams[team].products[13] = product;
                        preset.teams[team].items[13] = None;
                        changes.retain(|(t, s, _, _)| *t != team || *s != 13);
                    }
                }
            }
            WebAction::Creator { action } => return self.creator_action(action, swapper, cooked, presets, ctx),
            WebAction::Previews { positions } => {
                self.web_previews = positions.into_iter().take(96).collect()
            }
            WebAction::Account { index } => {
                let before = self.save.clone();
                if let Some(index) = index {
                    self.save = Some(self.accounts.get(index)?.path.clone());
                } else {
                    self.refresh_accounts();
                }
                if self.save != before {
                    self.dialog = None;
                    self.code = None;
                    self.mode = SaveMode::Replace;
                    self.base = 0;
                    self.target = 0;
                }
                self.message.clear();
                self.reload();
            }
            WebAction::Import { code } if closed || live => {
                self.input = code;
                self.read_input();
            }
            WebAction::Plan {
                base,
                target,
                replace,
                name,
                swap,
            } => {
                self.swap = swap;
                self.base = base;
                self.target = target;
                self.mode = if replace {
                    SaveMode::Replace
                } else {
                    SaveMode::New
                };
                self.name = name;
            }
            WebAction::SaveImport { .. } if !self.swap && (closed || live) => {
                if !live_cosmetics {
                    self.message = t("loadouts-bakkes-need-live-cosmetics");
                    return None;
                }
                self.web_plan(swapper);
                let save = self.save.clone()?;
                let (_, Ok(plan)) = self.spawn_plan.take()? else { return None };
                let job = spawn_import::start(save, cooked.to_owned(), plan, spoofer.clone(), ctx.clone());
                // The preset is made in game, so with the game closed the import waits for it.
                self.message = if closed { t_args("loadouts-bakkes-waiting-game", &[("name", job.name.as_str().into())]) } else { String::new() };
                self.spawn_job = Some(job);
                self.code = None;
                self.input.clear();
            }
            WebAction::SaveImport { .. } if live => {
                self.web_plan(swapper);
                let save = self.save.clone()?;
                let (_, Ok(plan)) = self.plan.take()? else { return None };
                match save_plan_live(&save, cooked, &plan, presets) {
                    Ok((message, job)) => {
                        // Item swaps patch game files, so they wait for the game to close.
                        let message = format!("{message} Close Rocket League, then apply it from Presets to see the swapped items.");
                        self.code = None;
                        self.input.clear();
                        match job {
                            Some(job) => {
                                let (send, receive) = mpsc::channel();
                                let ctx = ctx.clone();
                                std::thread::spawn(move || { let _ = send.send(job()); ctx.request_repaint(); });
                                self.live_job = Some(receive);
                                self.live_after = Some(After::Message(message));
                            }
                            None => self.message = message,
                        }
                    }
                    Err(error) => self.message = error,
                }
            }
            WebAction::SaveImport { apply } if closed => {
                self.web_plan(swapper);
                let save = self.save.as_deref()?;
                let (_, Ok(plan)) = self.plan.take()? else {
                    return None;
                };
                match save_plan(save, cooked, &plan, presets) {
                    Ok(mut message) => {
                        if !apply {
                            message.push(' ');
                            message.push_str(&t("loadouts-bakkes-apply-hint"));
                        }
                        self.message = message;
                        self.reload();
                        self.code = None;
                        self.input.clear();
                        return apply.then_some(plan.name);
                    }
                    Err(error) => self.message = error,
                }
            }
            WebAction::CancelImport => {
                self.code = None;
                self.plan = None;
                self.spawn_plan = None;
            }
            WebAction::Copy { position, bakkes } if position < self.names.len() => {
                self.copy_code(ctx, position, bakkes)
            }
            WebAction::Open { position, kind } if position < self.names.len()
                && (closed || (live && matches!(kind.as_str(), "edit" | "delete"))) => {
                let save = self.save.as_deref()?;
                let dialog = match kind.as_str() {
                    "delete" => Ok(LoadoutDialog::Delete),
                    "move" => {
                        loadout_order(save).map(|order| LoadoutDialog::Move(position + 1, order))
                    }
                    "edit" => loadout_preset(save, position).and_then(|preset| {
                        let mut owned = loadout_owned_instances(save)?;
                        // Items spawned into the running game aren't in the save file yet; with
                        // the game closed, spawns are written to the save and already listed.
                        if !closed { for spawned in crate::item_cleanup::spawned_loadout_instances(save) {
                            if !owned.iter().any(|(_, upper, lower, _)| (*upper, *lower) == (spawned.1, spawned.2)) { owned.push(spawned); }
                        } }
                        let (send, receive) = mpsc::channel();
                        let cooked = cooked.to_owned();
                        let ctx = ctx.clone();
                        std::thread::spawn(move || {
                            let _ = send.send(crate::patcher::colours::loadout_palettes(&cooked));
                            ctx.request_repaint();
                        });
                        Ok(LoadoutDialog::Edit {
                            name: self.names[position].clone(),
                            expected: preset.clone(),
                            preset,
                            owned,
                            team: 0,
                            search: String::new(),
                            changes: Vec::new(),
                            palettes: PaletteLoad::Loading(receive),
                            active: SLOTS[0],
                        })
                    }),
                    _ => return None,
                };
                match dialog {
                    Ok(dialog) => self.dialog = Some((position, dialog)),
                    Err(error) => self.message = error,
                }
            }
            WebAction::Close => self.dialog = None,
            WebAction::Team { team } if team < 2 => {
                if let Some((_, LoadoutDialog::Edit { team: current, .. })) = self.dialog.as_mut() {
                    *current = team;
                }
            }
            WebAction::Colour {
                team,
                primary,
                index,
            } if team < 2 => {
                if let Some((
                    _,
                    LoadoutDialog::Edit {
                        preset,
                        palettes: PaletteLoad::Ready(Ok(palettes)),
                        ..
                    },
                )) = self.dialog.as_mut()
                    && usize::from(index) < palettes[if primary { team } else { 2 }].len()
                {
                    if primary {
                        preset.teams[team].team_color = index;
                    } else {
                        preset.teams[team].custom_color = index;
                    }
                }
            }
            WebAction::Item { team, slot, option, both } if team < 2 && SLOTS.contains(&slot) => {
                if let Some((position, LoadoutDialog::Edit { preset, owned, changes, expected, .. })) = self.dialog.as_mut()
                    && let Some(category) = category(slot)
                {
                    let pick = match option {
                        // An empty slot is the empty instance, as the garage unequips.
                        None if OPTIONAL_SLOTS.contains(&slot) => Some((0, 0, 0)),
                        None => None,
                        Some(option) => owned.get(option).filter(|&&(id, ..)| {
                            swapper.loadout_item_compatible(category, id as i64, preset.teams[team].products[0] as i64)
                                && swapper.product_name(category, id as i64).is_some()
                        }).map(|&(id, upper, lower, _)| (id, upper, lower)),
                    };
                    if let Some((id, upper, lower)) = pick {
                        // The body goes on both teams, as the garage equips it.
                        let teams = if both || SHARED_SLOTS.contains(&slot) { vec![0, 1] } else { vec![team] };
                        for &team in &teams {
                            preset.teams[team].products[slot as usize] = id;
                            changes.retain(|(t, s, _, _)| *t != team || *s != slot as usize);
                            changes.push((team, slot as usize, upper, lower));
                        }
                        // In a running game the pick is equipped now, to see it; Save keeps it.
                        if live && let Some(save) = self.save.clone() {
                            let preview = self.preview.get_or_insert_with(|| Preview::start(save, *position, ctx.clone()));
                            let picked: Vec<_> = teams.iter().map(|&team| (team, slot as usize, upper, lower))
                                .filter(|pick| !preview.shown.contains(pick)).collect();
                            if !picked.is_empty() {
                                let originals = picked.iter().filter_map(|&(team, slot, ..)| live_loadout::original(expected, team, slot)).collect();
                                for pick in &picked {
                                    preview.shown.retain(|(t, s, _, _)| (*t, *s) != (pick.0, pick.1));
                                    preview.shown.push(*pick);
                                }
                                let _ = preview.jobs.send(PreviewJob::Show { changes: picked, originals });
                            }
                        }
                    }
                }
            }
            WebAction::Slot { slot } if slot == PAINT || SLOTS.contains(&slot) => {
                if let Some((_, LoadoutDialog::Edit { active, .. })) = self.dialog.as_mut() { *active = slot; }
            }
            WebAction::Confirm { name, destination } if closed || live => {
                let (position, dialog) = self.dialog.as_ref()?;
                let position = *position;
                let edit = match dialog {
                    LoadoutDialog::Delete => Edit::Delete { position },
                    LoadoutDialog::Move(_, expected) => Edit::Move {
                        from: position,
                        to: destination.filter(|index| *index < self.names.len())?,
                        expected: expected.clone(),
                    },
                    LoadoutDialog::Edit {
                        preset,
                        expected,
                        changes,
                        ..
                    } => Edit::Update {
                        position,
                        name: name
                            .map(|name| name.trim().to_owned())
                            .filter(|name| !name.is_empty())?,
                        stock_engines: std::array::from_fn(|team| (preset.teams[team].products[13]!=expected.teams[team].products[13] && preset.teams[team].items[13].is_none() && !changes.iter().any(|(t,s,_,_)| *t==team && *s==13)).then_some(preset.teams[team].products[13])),
                        expected: expected.clone(),
                        changes: changes.clone(),
                        colours: preset
                            .teams
                            .each_ref()
                            .map(|team| [team.team_color, team.custom_color]),
                    },
                };
                let after = match (&edit, dialog) {
                    (Edit::Delete { position }, _) => After::Delete { position: *position },
                    (Edit::Move { from, to, .. }, _) => After::Move { from: *from, to: *to },
                    (Edit::Update { position, name, .. }, LoadoutDialog::Edit { preset, .. }) =>
                        After::Update { position: *position, name: name.clone(), body: i64::from(preset.teams[0].products[0]) },
                    _ => return None,
                };
                let save = self.save.as_deref()?;
                if !closed && let Some(preview) = &self.preview {
                    // What the preview equipped is already in game; send only the rest.
                    let mut edit = edit;
                    if let Edit::Update { changes, .. } = &mut edit { changes.retain(|change| !preview.shown.contains(change)); }
                    self.dialog = None;
                    self.end_preview(Some(edit), after);
                    return None;
                }
                // The game closed with items previewed: the save below writes the
                // whole edit, so the preview is kept, not put back over it.
                if let Some(preview) = self.preview.take() { let _ = preview.jobs.send(PreviewJob::Keep); }
                if !closed {
                    // The game answers each change in turn; wait for it off the UI thread.
                    // The save on disk lags the game, so the closed-game freshness check does not apply.
                    let (send, receive) = mpsc::channel();
                    let save = save.to_owned();
                    let ctx = ctx.clone();
                    std::thread::spawn(move || {
                        let _ = send.send(live_loadout::apply(&save, &edit));
                        ctx.request_repaint();
                    });
                    self.live_job = Some(receive);
                    self.live_after = Some(after);
                    self.dialog = None;
                    return None;
                }
                let result = match loadout_summaries(save) {
                    Ok(current)
                        if current
                            .iter()
                            .map(|(name, body)| (name, body))
                            .eq(self.names.iter().zip(&self.bodies)) =>
                    {
                        apply_loadout_edit(save, &edit)
                    }
                    Ok(_) => Err(t("loadouts-save-changed")),
                    Err(error) => Err(error),
                };
                self.dialog = None;
                self.finish_one(result, Some(after), false);
            }
            _ => {}
        }
        None
    }
}
