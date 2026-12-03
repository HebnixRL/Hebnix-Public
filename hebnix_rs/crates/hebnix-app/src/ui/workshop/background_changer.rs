use crate::i18n::{t, t_args};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crossbeam_channel::Sender;
use eframe::egui;
use serde::Deserialize;

use crate::messages::AppMsg;
use crate::patcher::background_merger::SCENERY_DONORS;
mod web;
pub(crate) use web::ArenaAction;

const ARENAS: &[(&str, &str)] = &[
    ("Stadium_P", "DFH Stadium"),
    ("Stadium_Day_P", "DFH Stadium (Day)"),
    ("Stadium_Foggy_P", "DFH Stadium (Stormy)"),
    ("Stadium_Winter_P", "DFH Stadium (Snowy)"),
    ("EuroStadium_P", "Mannfield"),
    ("EuroStadium_Night_P", "Mannfield (Night)"),
    ("EuroStadium_Dusk_P", "Mannfield (Dusk)"),
    ("EuroStadium_Rainy_P", "Mannfield (Stormy)"),
    ("EuroStadium_SnowNight_P", "Mannfield (Snowy)"),
    ("UtopiaStadium_P", "Utopia Coliseum"),
    ("UtopiaStadium_Dusk_P", "Utopia Coliseum (Dusk)"),
    ("UtopiaStadium_Snow_P", "Utopia Coliseum (Snowy)"),
    ("UtopiaStadium_Lux_P", "Utopia Coliseum (Gilded)"),
    ("TrainStation_P", "Urban Central"),
    ("TrainStation_Night_P", "Urban Central (Night)"),
    ("TrainStation_Dawn_P", "Urban Central (Dawn)"),
    ("Park_P", "Beckwith Park"),
    ("Park_Night_P", "Beckwith Park (Midnight)"),
    ("Park_Rainy_P", "Beckwith Park (Stormy)"),
    ("Park_Snowy_P", "Beckwith Park (Snowy)"),
    ("Outlaw_P", "Deadeye Canyon"),
    ("UF_Night_P", "Futura Garden (Night)"),
    ("Street_P", "Sovereign Heights"),
    ("Farm_P", "Farmstead"),
    ("Farm_Night_P", "Farmstead (Night)"),
    ("Farm_GRS_P", "Farmstead (Pitched)"),
    ("UF_Day_P", "Futura Garden (Day)"),
    ("Paname_Dusk_P", "Parc de Paris"),
    ("CS_P", "Champions Field"),
    ("CS_Day_P", "Champions Field (Day)"),
    ("Beach_P", "Salty Shores"),
    ("Beach_Night_P", "Salty Shores (Night)"),
    ("NeoTokyo_Standard_P", "Neo Tokyo"),
    ("Underwater_P", "AquaDome"),
    ("Wasteland_S_P", "Wasteland"),
    ("Wasteland_Night_S_P", "Wasteland (Night)"),
    ("CHN_Stadium_P", "Forbidden Temple"),
    ("CHN_Stadium_Day_P", "Forbidden Temple (Day)"),
    ("ARC_Standard_P", "Starbase ARC"),
    ("Music_P", "Neon Fields"),
    ("Woods_P", "Drift Woods"),
    ("Woods_Night_P", "Drift Woods (Night)"),
    ("Mall_Day_P", "Boostfield Mall"),
    ("FF_Dusk_P", "Estadio Vida"),
];

const NO_BACKGROUND: &str = "__HBNX_NO_BACKGROUND__";
const ARENA_LOOK: &str = " — full arena look";
/// Installs the donor's whole package, renumbered to answer to the server's copy of the host.
const COMPLETE_MAP: &str = " — complete map";

/// The arena package behind an `arena:` donor.
fn arena_of(donor: &str) -> Option<&str> {
    donor.strip_prefix(crate::patcher::background_merger::FULL_MAP_DONOR_PREFIX)
        .or_else(|| donor.strip_prefix(crate::patcher::background_merger::ARENA_DONOR_PREFIX))
}

/// The exact arena catalog exposed by the full Map Swapper.
pub(super) fn map_swapper_arena(package: &str) -> Option<&'static str> {
    ARENAS.iter().find_map(|(id, label)| id.eq_ignore_ascii_case(package).then_some(*label))
}

#[cfg(test)]
mod catalog_tests {
    use super::map_swapper_arena;

    #[test]
    fn menu_map_filter_uses_only_map_swapper_arenas() {
        assert_eq!(map_swapper_arena("Stadium_P"), Some("DFH Stadium"));
        assert_eq!(map_swapper_arena("stadium_p"), Some("DFH Stadium"));
        assert_eq!(map_swapper_arena("HoopsStadium_P"), None);
        assert_eq!(map_swapper_arena("Labs_CirclePillars_P"), None);
    }
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct SwapState {
    donor: String,
}

#[derive(Clone)]
struct DonorEntry {
    package: String,
    display: String,
    custom: bool,
}

pub struct BackgroundChangerState {
    host: String,
    donor: String,
    host_search: String,
    donor_search: String,
    installed_hosts: Vec<usize>,
    installed_donors: Vec<DonorEntry>,
    active: HashMap<String, SwapState>,
    last_rl_path: String,
    busy: bool,
    apply_all_prompt: bool,
    status: String,
    web: web::Previews,
}

impl Default for BackgroundChangerState {
    fn default() -> Self {
        Self {
            host: String::new(),
            donor: String::new(),
            host_search: String::new(),
            donor_search: String::new(),
            installed_hosts: Vec::new(),
            installed_donors: Vec::new(),
            active: HashMap::new(),
            last_rl_path: String::new(),
            busy: false,
            apply_all_prompt: false,
            status: t("default-choose-the-arena-you-want-to").to_string(),
            web: web::Previews::default(),
        }
    }
}

impl BackgroundChangerState {
    pub(super) fn busy(&self) -> bool { self.busy }

    fn cooked_dir(rl_path: &str) -> PathBuf {
        Path::new(rl_path).join("TAGame").join("CookedPCConsole")
    }

    fn state_dir() -> PathBuf {
        crate::config::base_dir()
            .join("state")
            .join("background_changer")
    }

    fn manifest_path() -> PathBuf {
        Self::state_dir().join("background_swaps.json")
    }

    fn display_name(package: &str) -> String {
        if package == NO_BACKGROUND {
            return t("render-no-background");
        }
        if let Some(file_name) =
            package.strip_prefix(crate::patcher::background_merger::CUSTOM_DONOR_PREFIX)
        {
            return Path::new(file_name)
                .file_stem()
                .and_then(|name| name.to_str())
                .unwrap_or(file_name)
                .replace(['_', '-'], " ");
        }
        if let Some(arena) = package.strip_prefix(crate::patcher::background_merger::FULL_MAP_DONOR_PREFIX) {
            return format!("{}{COMPLETE_MAP}", Self::display_name(arena));
        }
        if let Some(arena) = arena_of(package) {
            return format!("{}{ARENA_LOOK}", Self::display_name(arena));
        }
        ARENAS
            .iter()
            .chain(SCENERY_DONORS.iter())
            .find_map(|(pkg, display)| (*pkg == package).then_some(*display))
            .unwrap_or(package)
            .to_string()
    }

    fn message_name(package: &str) -> String {
        let display = Self::display_name(package);
        display
            .strip_suffix(" — scenery")
            .or_else(|| display.strip_suffix(ARENA_LOOK))
            .or_else(|| display.strip_suffix(COMPLETE_MAP))
            .unwrap_or(&display)
            .to_string()
    }

    fn refresh(&mut self, rl_path: &str) {
        self.last_rl_path = rl_path.to_string();
        let cooked = Self::cooked_dir(rl_path);
        self.installed_hosts = ARENAS
            .iter()
            .enumerate()
            .filter_map(|(index, (package, _))| {
                (crate::patcher::game_path::resolve(&cooked, format!("{package}.upk")).is_file()
                    || crate::patcher::game_path::resolve(&cooked, format!("{package}.upk.hbnx_mapbak")).is_file())
                .then_some(index)
            })
            .collect();
        self.installed_hosts
            .sort_by_key(|index| ARENAS[*index].1.to_ascii_lowercase());
        // Approved packages are filtered into portable exterior-only layers.
        // Full arena sources never stream their gameplay geometry or collision.
        self.installed_donors = SCENERY_DONORS
            .iter()
            .filter(|(package, _)| {
                crate::patcher::game_path::resolve(&cooked, format!("{package}.upk")).is_file()
                    || crate::patcher::game_path::resolve(&cooked, format!("{package}.upk.hbnx_mapbak")).is_file()
            })
            .map(|(package, display)| DonorEntry {
                package: (*package).to_string(),
                display: (*display).to_string(),
                custom: false,
            })
            .collect();
        for index in &self.installed_hosts {
            let (package, display) = ARENAS[*index];
            // The visual-only `arena:` look is no longer offered; old swaps still restore.
            self.installed_donors.push(DonorEntry {
                package: format!("{}{package}", crate::patcher::background_merger::FULL_MAP_DONOR_PREFIX),
                display: display.to_string(),
                custom: false,
            });
        }
        if let Ok(backgrounds) = crate::patcher::background_merger::custom_backgrounds_dir() {
            if let Ok(entries) = std::fs::read_dir(backgrounds) {
                for path in entries.flatten().map(|entry| entry.path()) {
                    let extension = path
                        .extension()
                        .and_then(|value| value.to_str())
                        .unwrap_or_default();
                    if !path.is_file()
                        || (!extension.eq_ignore_ascii_case("upk")
                            && !extension.eq_ignore_ascii_case("udk"))
                    {
                        continue;
                    }
                    let Some(file_name) = path.file_name().and_then(|name| name.to_str()) else {
                        continue;
                    };
                    let display = path
                        .file_stem()
                        .and_then(|name| name.to_str())
                        .unwrap_or(file_name)
                        .replace(['_', '-'], " ");
                    self.installed_donors.push(DonorEntry {
                        package: format!(
                            "{}{file_name}",
                            crate::patcher::background_merger::CUSTOM_DONOR_PREFIX
                        ),
                        display: format!("{display} — custom"),
                        custom: true,
                    });
                }
            }
        }
        self.installed_donors
            .sort_by_key(|donor| (donor.custom, donor.display.to_ascii_lowercase()));
        if !self
            .installed_hosts
            .iter()
            .any(|index| ARENAS[*index].0 == self.host)
        {
            self.host = self
                .installed_hosts
                .first()
                .map(|index| ARENAS[*index].0)
                .unwrap_or("")
                .to_string();
        }
        if !self
            .installed_donors
            .iter()
            .any(|entry| entry.package == self.donor)
            && self.donor != NO_BACKGROUND
        {
            self.donor = self
                .installed_donors
                .first()
                .map(|entry| entry.package.as_str())
                .unwrap_or("")
                .to_string();
        }
        self.active = std::fs::read(Self::manifest_path())
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
    }

    fn launch(
        &mut self,
        command: &'static str,
        rl_path: &str,
        host: Option<String>,
        donor: Option<String>,
        tx: &Sender<AppMsg>,
        ctx: &egui::Context,
    ) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.status = match command {
            "apply" => t("launch-applying-fog-sky-and-background").to_string(),
            "remove" => t("launch-removing-fog-sky-and-background").to_string(),
            "undo" => t("launch-restoring-the-original-arena").to_string(),
            _ => t("launch-restoring-all-original-arenas").to_string(),
        };
        let cooked = Self::cooked_dir(rl_path);
        let state = Self::state_dir();
        let tx = tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = crate::patcher::background_merger::run(
                command,
                &cooked,
                &state,
                host.as_deref(),
                donor.as_deref(),
            )
            .map(
                |helper_message| match (command, host.as_deref(), donor.as_deref()) {
                    ("apply", Some(host), Some(donor)) if arena_of(donor).is_some() => format!(
                        "{} now loads {}.",
                        Self::message_name(host),
                        Self::message_name(donor)
                    ),
                    ("apply", Some(host), Some(donor)) => format!(
                        "{} now uses {}'s background.",
                        Self::message_name(host),
                        Self::message_name(donor)
                    ),
                    ("undo", _, _) => String::new(),
                    _ => helper_message,
                },
            );
            let _ = tx.send(AppMsg::BackgroundChangerDone(result));
            ctx.request_repaint();
        });
    }

    fn bulk_targets(&self) -> Vec<String> {
        self.installed_hosts
            .iter()
            .filter_map(|index| {
                let package = ARENAS[*index].0;
                (!self.active.contains_key(package) && package != self.donor)
                    .then(|| package.to_string())
            })
            .collect()
    }

    fn installed_existing_change_count(&self) -> usize {
        self.installed_hosts
            .iter()
            .filter(|index| self.active.contains_key(ARENAS[**index].0))
            .count()
    }

    fn launch_all(&mut self, rl_path: &str, tx: &Sender<AppMsg>, ctx: &egui::Context) {
        if self.busy || self.donor.is_empty() || self.donor == NO_BACKGROUND {
            return;
        }
        let targets = self.bulk_targets();
        if targets.is_empty() {
            self.status = t("render-all-installed-maps-already-have-background-changes");
            return;
        }
        let skipped = self.installed_existing_change_count();
        let total = targets.len();
        self.busy = true;
        self.status = t_args(
            "render-applying-background-to-map-count",
            &[("done", "0".into()), ("total", total.to_string().into())],
        );
        let cooked = Self::cooked_dir(rl_path);
        let state = Self::state_dir();
        let donor = self.donor.clone();
        let tx = tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let mut applied = 0usize;
            let mut failed = 0usize;
            let mut skipped = skipped;
            let result = crate::patcher::background_merger::apply_all(
                &cooked,
                &state,
                &targets,
                &donor,
                |index, host, result| {
                    let message = match result {
                        Ok(true) => {
                            applied += 1;
                            format!(
                                "Applied {} to {} ({}/{}).",
                                Self::message_name(&donor),
                                Self::message_name(host),
                                index + 1,
                                total
                            )
                        }
                        Ok(false) => {
                            skipped += 1;
                            format!("Skipped {} ({}/{}), which already has a background change.",
                                Self::message_name(host), index + 1, total)
                        }
                        Err(error) => {
                            failed += 1;
                            format!(
                                "Could not apply {} to {} ({}/{}): {error}",
                                Self::message_name(&donor),
                                Self::message_name(host),
                                index + 1,
                                total
                            )
                        }
                    };
                    let _ = tx.send(AppMsg::BackgroundChangerProgress(message));
                    ctx.request_repaint();
                },
            );
            if let Err(error) = result {
                let message = format!("{error} Applied to {applied} maps before stopping.");
                let _ = tx.send(AppMsg::BackgroundChangerDone(Err(message)));
                ctx.request_repaint();
                return;
            }
            let summary = format!(
                "Applied {} to {applied} maps; skipped {skipped} existing changes; {failed} failed.",
                Self::message_name(&donor)
            );
            let result = if applied == 0 && failed > 0 {
                Err(summary)
            } else {
                Ok(summary)
            };
            let _ = tx.send(AppMsg::BackgroundChangerDone(result));
            ctx.request_repaint();
        });
    }

    fn open_background_folder(&mut self) {
        let result = crate::patcher::background_merger::custom_backgrounds_dir().and_then(|path| {
            std::fs::create_dir_all(&path)
                .map_err(|error| format!("Could not create background folder: {error}"))?;
            open::that(&path).map_err(|error| format!("Could not open background folder: {error}"))
        });
        if let Err(error) = result {
            self.status = error;
        }
    }

    pub fn progress(&mut self, message: String) -> String {
        self.refresh(&self.last_rl_path.clone());
        self.status = message.clone();
        format!("[Maps] {message}")
    }

    pub fn finish(&mut self, result: Result<String, String>) -> String {
        self.busy = false;
        self.refresh(&self.last_rl_path.clone());
        match result {
            Ok(message) => {
                self.status = message.clone();
                format!("[Maps] {message}")
            }
            Err(error) => {
                self.status = error.clone();
                format!("[Maps] Background changer failed: {error}")
            }
        }
    }

    fn restore_mode(&mut self, rl_path: &str, full_map: bool, tx: &Sender<AppMsg>, ctx: &egui::Context) {
        if self.busy {
            return;
        }
        let hosts: Vec<_> = self.active.iter()
            .filter(|(_, change)| arena_of(&change.donor).is_some() == full_map)
            .map(|(host, _)| host.clone()).collect();
        if hosts.is_empty() {
            return;
        }
        self.busy = true;
        self.status = t("launch-restoring-all-original-arenas");
        let cooked = Self::cooked_dir(rl_path);
        let state = Self::state_dir();
        let tx = tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let mut restored = 0;
            let result = (|| {
                for host in hosts {
                    crate::patcher::background_merger::run("undo", &cooked, &state, Some(&host), None)
                        .map_err(|error| format!("Restored {restored} maps before {host} failed: {error}"))?;
                    restored += 1;
                }
                Ok(format!("Restored {restored} maps."))
            })();
            let _ = tx.send(AppMsg::BackgroundChangerDone(result));
            ctx.request_repaint();
        });
    }

    pub fn render(&mut self, ui: &mut egui::Ui, rl_path: &str, tx: &Sender<AppMsg>, full_map: bool) {
        if self.last_rl_path != rl_path {
            self.refresh(rl_path);
        }
        if (arena_of(&self.donor).is_some() != full_map) || self.donor.is_empty() {
            self.donor = self.installed_donors.iter()
                .find(|entry| arena_of(&entry.package).is_some() == full_map)
                .map(|entry| entry.package.clone()).unwrap_or_default();
        }
        let ctx = ui.ctx().clone();
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.heading(t(if full_map { "nav-map-swapper" } else { "nav-arena-backgrounds" }));
            ui.separator();
            if full_map { ui.label("Choose the map you want, then choose the arena it will replace."); }
            else { ui.label(t("render-keep-an-arena-s-gameplay-and")); }
            ui.add_space(8.0);
            ui.weak(t("render-close-rocket-league-before-applying-or"));
        });
        ui.add_space(12.0);

        let has_arenas = !self.installed_hosts.is_empty();
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.heading(t("render-apply-background"));
            ui.separator();
            if !has_arenas {
                ui.label(t("render-no-supported-arena-packages-were-found"));
                if ui.button(t("render-scan-again")).clicked() {
                    self.refresh(rl_path);
                }
                return;
            }
            ui.label(t("render-when-you-play"));
            egui::ComboBox::from_id_salt("background_host")
                .selected_text(Self::display_name(&self.host))
                .width(360.0)
                .height(320.0)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show_ui(ui, |ui| {
                    ui.set_min_height(300.0);
                    ui.horizontal(|ui| {
                        ui.label(t("spoofer-filter"));
                        ui.add(
                            egui::TextEdit::singleline(&mut self.host_search)
                                .hint_text(t("render-search-maps"))
                                .desired_width(180.0),
                        );
                        if ui.small_button(t("spoofer-clear")).clicked() {
                            self.host_search.clear();
                        }
                    });
                    ui.separator();
                    let query = self.host_search.trim().to_ascii_lowercase();
                    let mut found = false;
                    for index in &self.installed_hosts {
                        let (package, display) = ARENAS[*index];
                        if query.is_empty()
                            || display.to_ascii_lowercase().contains(&query)
                            || package.to_ascii_lowercase().contains(&query)
                        {
                            found = true;
                            ui.selectable_value(&mut self.host, package.to_string(), display);
                        }
                    }
                    if !found {
                        ui.weak(t("render-no-maps-match-the-filter"));
                    }
                });
            ui.add_space(8.0);
            ui.label(t("render-use-the-fog-sky-background-from"));
            egui::ComboBox::from_id_salt("background_donor")
                .selected_text(Self::display_name(&self.donor))
                .width(360.0)
                .height(320.0)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show_ui(ui, |ui| {
                    ui.set_min_height(300.0);
                    ui.horizontal(|ui| {
                        ui.label(t("spoofer-filter"));
                        ui.add(
                            egui::TextEdit::singleline(&mut self.donor_search)
                                .hint_text(t("render-search-backgrounds"))
                                .desired_width(180.0),
                        );
                        if ui.small_button(t("spoofer-clear")).clicked() {
                            self.donor_search.clear();
                        }
                    });
                    ui.separator();
                    if !full_map {
                    ui.selectable_value(
                        &mut self.donor,
                        NO_BACKGROUND.to_string(),
                        t("render-no-background"),
                    );
                    ui.separator();
                    }
                    let query = self.donor_search.trim().to_ascii_lowercase();
                    let matches = |entry: &&DonorEntry| {
                        query.is_empty()
                            || entry.display.to_ascii_lowercase().contains(&query)
                            || entry.package.to_ascii_lowercase().contains(&query)
                    };
                    let built_in: Vec<_> = self
                        .installed_donors
                        .iter()
                        .filter(|entry| !entry.custom)
                        .filter(|entry| arena_of(&entry.package).is_some() == full_map)
                        .filter(matches)
                        .collect();
                    let custom: Vec<_> = self
                        .installed_donors
                        .iter()
                        .filter(|entry| entry.custom && !full_map)
                        .filter(matches)
                        .collect();
                    let found = !built_in.is_empty() || !custom.is_empty();
                    for entry in built_in {
                        ui.selectable_value(&mut self.donor, entry.package.clone(), &entry.display);
                    }
                    if !custom.is_empty() {
                        ui.separator();
                        for entry in custom {
                            ui.selectable_value(
                                &mut self.donor,
                                entry.package.clone(),
                                &entry.display,
                            );
                        }
                    }
                    if !found {
                        ui.weak(t("render-no-backgrounds-match-the-filter"));
                    }
                });
            ui.add_space(10.0);
            let valid = !self.busy
                && !self.host.is_empty()
                && !self.donor.is_empty()
                && (self.donor == NO_BACKGROUND
                    || self.host != arena_of(&self.donor).unwrap_or(&self.donor));
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        valid,
                        egui::Button::new(if self.donor == NO_BACKGROUND {
                            t("render-remove-background")
                        } else {
                            t("render-apply-background")
                        }),
                    )
                    .clicked()
                {
                    self.launch(
                        if self.donor == NO_BACKGROUND {
                            "remove"
                        } else {
                            "apply"
                        },
                        rl_path,
                        Some(self.host.clone()),
                        Some(self.donor.clone()),
                        tx,
                        &ctx,
                    );
                }
                if ui.button(t("render-background-folder")).clicked() {
                    self.open_background_folder();
                }
            });
            if !full_map && arena_of(&self.donor).is_some() {
                ui.small(t("render-arena-look-note"));
            }
            if self.donor != NO_BACKGROUND && arena_of(&self.donor).is_none() {
                let can_apply_all =
                    !self.busy && !self.donor.is_empty() && !self.bulk_targets().is_empty();
                if ui
                    .add_enabled(
                        can_apply_all,
                        egui::Button::new(t("render-apply-background-to-all-unchanged-maps")),
                    )
                    .clicked()
                {
                    self.apply_all_prompt = true;
                }
            }
            if arena_of(&self.donor).unwrap_or(&self.donor) == self.host && self.donor != NO_BACKGROUND {
                ui.small(t("render-choose-two-different-arenas"));
            }
        });

        if !has_arenas {
            return;
        }

        if self.apply_all_prompt {
            let targets = self.bulk_targets().len();
            let skipped = self.installed_existing_change_count();
            let mut open = true;
            let mut confirm = false;
            let mut cancel = false;
            egui::Window::new(t("render-apply-background-to-all-maps"))
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(&ctx, |ui| {
                    ui.label(t("render-applying-to-all-maps-may-take-a-long-time"));
                    ui.label(t_args(
                        "render-bulk-background-map-counts",
                        &[
                            ("targets", targets.to_string().into()),
                            ("skipped", skipped.to_string().into()),
                        ],
                    ));
                    ui.label(t(
                        "render-existing-background-changes-will-not-be-overwritten",
                    ));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(targets > 0, egui::Button::new(t("render-apply-to-all")))
                            .clicked()
                        {
                            confirm = true;
                        }
                        if ui.button(t("render-cancel")).clicked() {
                            cancel = true;
                        }
                    });
                });
            self.apply_all_prompt = open && !confirm && !cancel;
            if confirm {
                self.launch_all(rl_path, tx, &ctx);
            }
        }

        ui.add_space(10.0);
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.heading("Status");
            ui.separator();
            if self.busy {
                ui.spinner();
            }
            ui.label(&self.status);
        });
        ui.add_space(12.0);
        let mut restore = None;
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.heading(t("render-active-changes"));
            ui.separator();
            if ui.button(t("btn-refresh")).clicked() {
                self.refresh(rl_path);
            }
            let mut rows: Vec<_> = self
                .active
                .iter()
                .filter(|(_, swap)| arena_of(&swap.donor).is_some() == full_map)
                .map(|(host, swap)| (host.clone(), swap.donor.clone()))
                .collect();
            rows.sort_by(|a, b| Self::display_name(&a.0).cmp(&Self::display_name(&b.0)));
            if rows.is_empty() {
                ui.label(t("render-no-arena-backgrounds-are-changed"));
            } else {
                egui::Grid::new("active_background_changes")
                    .striped(true)
                    .show(ui, |ui| {
                        ui.strong(t("render-arena"));
                        ui.strong(t("render-borrowed-background"));
                        ui.end_row();
                        for (host, donor) in rows {
                            ui.label(Self::display_name(&host));
                            ui.label(Self::display_name(&donor));
                            if ui
                                .add_enabled(!self.busy, egui::Button::new(t("app-restore")))
                                .clicked()
                            {
                                restore = Some(host);
                            }
                            ui.end_row();
                        }
                    });
                ui.add_space(8.0);
                if ui
                    .add_enabled(!self.busy, egui::Button::new(t("app-restore-all")))
                    .clicked()
                {
                    self.restore_mode(rl_path, full_map, tx, &ctx);
                }
            }
        });
        if let Some(host) = restore {
            self.launch("undo", rl_path, Some(host), None, tx, &ctx);
        }
    }
}
