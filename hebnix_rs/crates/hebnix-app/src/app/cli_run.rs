//! Runs what `hebnix <command>` asks for inside the app, see src/cli.rs.

use std::time::Instant;

use super::*;
use crate::app::home::HomeTab;
use crate::cli::Request;
use crate::modern_ui::{Action, ManageAction};
use crate::ui::workshop::WorkshopView;
use crossbeam_channel::Sender;
use hebnix_kit::messages::CliReply;

/// The page a message has to be sent from.
enum Page {
    Home,
    Tracker,
    Console,
    About,
    Workshop(WorkshopView),
    Spoofer(SpooferSubTab),
    Patcher(ItemsMode, Option<PatcherSubTab>),
    Items(ItemsSubTab),
    Settings(HebnixSettingsTab),
    ThemeEditor,
    Active(ActiveSettingsPage),
    Plugins(PluginsSubTab),
    Replays(ReplaysSubTab),
    Freeplay(FreeplayPage),
    GameMods(MatchToolsPage),
}

/// `None` for messages that work from anywhere. `hint` picks between pages that
/// take the same message.
fn page_for(action: &Action, hint: Option<&str>) -> Result<Option<Page>, String> {
    Ok(Some(match action {
        Action::Manage { action, .. } => return manage_page(action, hint),
        Action::Maintenance | Action::AboutLink(_) => Page::About,
        Action::Console(_) => Page::Console,
        Action::ReplayUpload(_) => Page::Replays(ReplaysSubTab::AutoUploadReplays),
        Action::BotDetection(_) => Page::Replays(ReplaysSubTab::BotDetection),
        Action::Tracker(_) => Page::Tracker,
        Action::BrowseMaps(_) => Page::Workshop(WorkshopView::Browse),
        Action::Arena(_) if hint == Some("map-swapper") => Page::Workshop(WorkshopView::MapSwapper),
        Action::Arena(_) => Page::Workshop(WorkshopView::ArenaBackgrounds),
        Action::Swapper(crate::modern_ui::SwapperAction::Restore { .. }) => Page::Active(ActiveSettingsPage::Garage),
        Action::Swapper(_) => Page::Items(ItemsSubTab::Swapper),
        _ => return Ok(None),
    }))
}

fn manage_page(action: &ManageAction, hint: Option<&str>) -> Result<Option<Page>, String> {
    use ManageAction as A;
    let patcher = |mode| Page::Patcher(mode, None);
    let patching = |tab| Page::Patcher(ItemsMode::Patching, Some(tab));
    Ok(Some(match action {
        A::Maintenance { .. } => Page::About,
        A::StudioDecal { .. } => patching(PatcherSubTab::Decal),
        A::ItemArtwork { .. } => match hint {
            Some("item-names") => patcher(ItemsMode::ItemNames),
            Some("thumbnail") => patching(PatcherSubTab::Thumbnail),
            _ => return Err("Add --page item-names or --page thumbnail".into()),
        },
        A::Anthem { .. } => patching(PatcherSubTab::Anthem),
        A::StudioAsset { .. } | A::StudioAssetPreviews { .. } => patching(match hint {
            Some("ball") => PatcherSubTab::Ball,
            Some("boost") => PatcherSubTab::BoostMeter,
            Some("car") => PatcherSubTab::Car,
            _ => return Err("Add --page ball, --page boost or --page car".into()),
        }),
        A::ThemeEditor { .. } => Page::ThemeEditor,
        A::SpawnedPreviews { .. } | A::SpawnedItems { .. } => Page::Active(ActiveSettingsPage::Spawned),
        A::UpkHistory { .. } => Page::Active(ActiveSettingsPage::History),
        A::StudioRestore { .. } => Page::Active(ActiveSettingsPage::Cosmetics),
        A::StartupMusic { .. } => patcher(ItemsMode::StartupMusic),
        A::MenuTextures { .. } => patcher(ItemsMode::MenuTextures),
        A::StudioCustomPage { .. } | A::StudioAppearancePage { .. } => patching(PatcherSubTab::Ball),
        A::GameColours { .. } | A::BagBinding { .. } | A::LiveCosmetics { .. } => patcher(ItemsMode::GameColours),
        A::BallAppearance { .. } => patcher(ItemsMode::BallAppearance),
        A::WheelSelect { .. } | A::WheelApply { .. } => patcher(ItemsMode::WheelAlignment),
        A::GoalExplosion { .. } => patcher(ItemsMode::GoalExplosion),
        A::SpeedItems { .. } | A::SpeedChoose | A::SpeedRun { .. } => patcher(ItemsMode::SpeedPatch),
        A::MenuMap { .. } => Page::Workshop(WorkshopView::MenuMap),
        A::Multiplayer { .. } => Page::Workshop(WorkshopView::Multiplayer),
        A::AddMaps { .. } => Page::Workshop(WorkshopView::Import),
        A::WorkshopMenu { .. } => Page::Workshop(WorkshopView::InGameMenu),
        A::Titles { .. } => Page::Spoofer(SpooferSubTab::Titles),
        A::BannerBorder { .. } => Page::Spoofer(SpooferSubTab::BannerBorder),
        A::ProfilePicture { .. } => Page::Spoofer(SpooferSubTab::ProfilePictures),
        A::PlayerRank { .. } | A::PlayerRankApply { .. } => Page::Spoofer(SpooferSubTab::TitleRank),
        A::PlayerName { .. } | A::PlayerNameEnabled { .. } | A::FriendStatus { .. } => Page::Spoofer(SpooferSubTab::Username),
        A::FriendNamesEnabled { .. } | A::FriendName { .. } | A::RevertFriendNames => Page::Spoofer(SpooferSubTab::Friends),
        A::Scoreboard { .. } => Page::Spoofer(SpooferSubTab::Scoreboard),
        A::PluginSettingsSelect { .. } | A::PluginSettingsInput { .. } | A::PluginSettingsExpand { .. }
        | A::PluginSettingsInstalled => Page::Plugins(PluginsSubTab::Settings),
        A::PluginPreviews { .. } | A::PluginInstall { .. } => Page::Plugins(PluginsSubTab::Browse),
        A::PluginDelete { .. } | A::OverlayMove { .. } | A::OverlayTarget { .. } => Page::Plugins(PluginsSubTab::Installed),
        A::PluginToggle { .. } | A::PluginSettings { .. } | A::PluginCommand { .. } => return Ok(None),
        A::ReplayTraining { .. } => Page::Replays(ReplaysSubTab::Training),
        A::ReplayLibrary { .. } | A::DollyCam { .. } => Page::Replays(ReplaysSubTab::ReplayTimeline),
        A::GameMod { id, .. } => match id.split('.').next().unwrap_or_default() {
            "bots-freeplay" | "celebration" => Page::Freeplay(FreeplayPage::BotsAndPodium),
            "freeplay-checkpoint" => Page::Freeplay(FreeplayPage::Checkpoint),
            "chat-export" | "chat-paste" | "chat-test" => Page::GameMods(MatchToolsPage::Chat),
            "lan-commands" => Page::GameMods(MatchToolsPage::LanHosting),
            _ => Page::GameMods(MatchToolsPage::MatchSetup),
        },
        A::FreeplayToggle { .. } | A::FreeplayPick { .. } | A::FreeplayReset | A::FreeplayGoalBlock { .. }
        | A::FreeplayGoalMarker { .. } | A::FreeplayTraining { .. } => Page::Freeplay(FreeplayPage::Practice),
        A::LaunchSetup { .. } | A::Files { .. } => Page::Settings(HebnixSettingsTab::Directories),
        A::Appearance { key, .. } if matches!(key.as_str(), "live_cosmetics" | "remove_on_close" | "dismiss_close_game_notice"
            | "feature_profile" | "feature_workshop" | "feature_replays" | "feature_ranks") => Page::Home,
        A::Appearance { .. } => Page::Settings(HebnixSettingsTab::Interface),
        A::SystemToggle { .. } | A::SystemFps { .. } | A::SystemCommand { .. } | A::SystemBackups { .. } => {
            Page::Settings(HebnixSettingsTab::System)
        }
        A::DiscordOption { .. } | A::DiscordMessage { .. } | A::DiscordLink { .. } => Page::Settings(HebnixSettingsTab::Discord),
        A::Preset { .. } => Page::Items(ItemsSubTab::Presets),
        A::Loadouts { .. } | A::LoadoutsReloadCatalogs if hint == Some("preset-creator") => Page::Items(ItemsSubTab::PresetCreator),
        A::Loadouts { .. } | A::LoadoutsReloadCatalogs => Page::Items(ItemsSubTab::Loadouts),
        A::ActionButtonVisibility { .. } | A::ActionButtonToggle { .. } | A::ActionButtonMove { .. } => {
            Page::Settings(HebnixSettingsTab::ActionButton)
        }
    }))
}

/// Where the window was, so a command leaves it as it found it.
struct Shown {
    tab: Tab,
    home: HomeTab,
    workshop: WorkshopView,
    spoofer: SpooferSubTab,
    items_mode: ItemsMode,
    items: ItemsSubTab,
    patcher: PatcherSubTab,
    settings: HebnixSettingsTab,
    appearance: AppearanceSubTab,
    active: ActiveSettingsPage,
    plugins: PluginsSubTab,
    replays: ReplaysSubTab,
    freeplay: FreeplayPage,
    match_tools: MatchToolsPage,
    maintenance: bool,
}

/// A command whose console lines are still being passed back.
pub(super) struct Session {
    reply: Sender<CliReply>,
    /// not run yet: waiting for the game status or the item catalogue
    waiting: Option<Request>,
    mark: u64,
    quiet: Duration,
    started: Instant,
    active: Instant,
    ok: bool,
}

/// how long without a new line ends a command
const QUIET: Duration = Duration::from_millis(1500);
/// run it anyway after this long: the command says itself what is missing
const READY_LIMIT: Duration = Duration::from_secs(60);
const SESSION_LIMIT: Duration = Duration::from_secs(30 * 60);

/// console commands that read the item catalogue
fn needs_catalogs(request: &Request) -> bool {
    matches!(request, Request::Console { line }
        if matches!(line.split_whitespace().next(), Some("find" | "spawn" | "swap" | "swaps" | "unswap")))
}

impl HebnixApp {
    pub(super) fn cli_request(&mut self, request: serde_json::Value, wait: Option<u64>, reply: Sender<CliReply>) {
        let now = Instant::now();
        match serde_json::from_value::<Request>(request) {
            Ok(request) => self.cli_sessions.push(Session {
                reply,
                waiting: Some(request),
                mark: 0,
                quiet: wait.map_or(QUIET, Duration::from_secs),
                started: now,
                active: now,
                ok: true,
            }),
            Err(error) => {
                let _ = reply.send(CliReply::Line(format!("Error: {error}")));
                let _ = reply.send(CliReply::Done { ok: false });
            }
        }
    }

    /// runs what is waiting and passes new console lines back
    pub(super) fn tick_cli(&mut self, ctx: &egui::Context) {
        if self.cli_quit_at.is_some_and(|at| Instant::now() >= at) {
            self.cli_quit_at = None;
            self.force_quit(ctx);
            return;
        }
        if self.cli_sessions.is_empty() && self.cli_quit_at.is_none() {
            return;
        }
        let busy = self.recovery_running() || self.patch_jobs_busy();
        let mut sessions = std::mem::take(&mut self.cli_sessions);
        sessions.retain_mut(|session| self.tick_session(ctx, session, busy));
        // a command may have been added while the others ran
        sessions.append(&mut self.cli_sessions);
        self.cli_sessions = sessions;
        ctx.request_repaint_after(Duration::from_millis(100));
    }

    /// false once the command is finished
    fn tick_session(&mut self, ctx: &egui::Context, session: &mut Session, busy: bool) -> bool {
        if let Some(request) = session.waiting.take() {
            let catalogs = needs_catalogs(&request);
            if catalogs && !self.catalogs_loaded && !self.catalogs_loading {
                self.reload_catalogs(ctx);
            }
            // Lite has no game monitor to report a first status
            let ready = (crate::edition::is_lite() || !self.first_status)
                && (!catalogs || self.catalogs_loaded && !self.catalogs_loading);
            if !ready && session.started.elapsed() < READY_LIMIT {
                session.waiting = Some(request);
                return true;
            }
            session.mark = self.console.mark();
            session.active = Instant::now();
            if let Some((lines, ok)) = self.run_cli_request(ctx, request) {
                for line in lines {
                    let _ = session.reply.send(CliReply::Line(line));
                }
                let _ = session.reply.send(CliReply::Done { ok });
                return false;
            }
        }
        let new = self.console.since(session.mark);
        if !new.is_empty() {
            session.active = Instant::now();
        }
        for line in new {
            session.ok &= !crate::cli::is_failure(&line.text);
            if session.reply.send(CliReply::Line(line.text.clone())).is_err() {
                return false; // the command line run is gone
            }
        }
        session.mark = self.console.mark();
        if busy {
            session.active = Instant::now();
        }
        let timed_out = session.started.elapsed() > SESSION_LIMIT;
        if session.active.elapsed() < session.quiet && !timed_out {
            return true;
        }
        let _ = session.reply.send(CliReply::Done { ok: session.ok && !timed_out });
        false
    }

    /// Lines and success for a request that is answered at once; `None` for one
    /// whose answer arrives on the console.
    fn run_cli_request(&mut self, ctx: &egui::Context, request: Request) -> Option<(Vec<String>, bool)> {
        let answer = |result: Result<String, String>| match result {
            Ok(text) => (text.lines().map(str::to_string).collect(), true),
            Err(error) => (vec![format!("Error: {error}")], false),
        };
        match request {
            Request::Console { line } => {
                self.execute_command(line, ctx);
                None
            }
            Request::Action { message, page } => match self.run_cli_action(ctx, message, page.as_deref()) {
                Ok(()) => None,
                Err(error) => Some(answer(Err(error))),
            },
            Request::Status => Some(answer(Ok(self.cli_status()))),
            Request::Show => {
                self.set_hidden(ctx, false);
                Some(answer(Ok("Window shown".into())))
            }
            Request::Hide => {
                self.set_hidden(ctx, true);
                Some(answer(Ok("Window hidden".into())))
            }
            Request::Exit => {
                // late enough for the reply to leave first
                self.cli_quit_at = Some(Instant::now() + Duration::from_millis(300));
                Some(answer(Ok("Hebnix is quitting".into())))
            }
            Request::SettingsGet { path } => Some(answer(
                serde_json::to_value(&self.config)
                    .map_err(|error| error.to_string())
                    .and_then(|config| crate::cli::settings_get(&config, path.as_deref())),
            )),
            Request::SettingsSet { path, value } => Some(answer(self.cli_set(&path, &value))),
        }
    }

    fn cli_set(&mut self, path: &str, value: &str) -> Result<String, String> {
        let mut config = serde_json::to_value(&self.config).map_err(|error| error.to_string())?;
        crate::cli::settings_set(&mut config, path, value)?;
        self.config = serde_json::from_value(config).map_err(|error| error.to_string())?;
        self.save_config();
        Ok(format!("{path} = {value}"))
    }

    fn cli_status(&mut self) -> String {
        let yes = |on: bool| if on { "yes" } else { "no" };
        format!(
            "Hebnix {APP_VERSION} (pid {})\nWindow: {}\nRocket League running: {}\nStatsAPI connected: {}\nRocket League folder: {}\nSettings folder: {}\nAccount: {}\nPlugins: {}",
            std::process::id(),
            if self.hidden { "hidden" } else { "shown" },
            yes(self.last_rl_open),
            yes(self.currently_connected),
            self.config.settings.rl_path,
            self.base_dir.display(),
            self.owned_inventory.selected_account_scope().unwrap_or_else(|| "none".into()),
            self.plugin_mgr.plugins.len(),
        )
    }

    /// sends a page message as if its page were open
    fn run_cli_action(&mut self, ctx: &egui::Context, message: serde_json::Value, hint: Option<&str>) -> Result<(), String> {
        let action = crate::modern_ui::parse_action(message)?;
        let page = page_for(&action, hint)?;
        let before = self.shown_page();
        let restore = page.is_some();
        if let Some(page) = page {
            self.open_page(page);
        }
        self.cli_dispatch = true;
        self.dispatch_action(action, ctx);
        self.cli_dispatch = false;
        if restore {
            self.restore_page(before);
        }
        self.console.write("[CLI] Sent.");
        Ok(())
    }

    fn open_page(&mut self, page: Page) {
        match page {
            Page::Home => self.tab = Tab::Home,
            Page::Tracker => {
                self.tab = Tab::Home;
                self.home.tab = HomeTab::Tracker;
            }
            Page::Console => self.tab = Tab::Console,
            Page::About => self.tab = Tab::About,
            Page::Workshop(view) => {
                self.tab = Tab::Workshop;
                self.workshop.view = view;
            }
            Page::Spoofer(sub) => {
                self.tab = Tab::Spoofer;
                self.spoofer_subtab = sub;
            }
            Page::Patcher(mode, sub) => {
                self.tab = Tab::Patcher;
                self.items_mode = mode;
                if let Some(sub) = sub {
                    self.patcher_subtab = sub;
                }
            }
            Page::Items(sub) => {
                self.tab = Tab::Items;
                self.items_subtab = sub;
            }
            Page::Settings(sub) => {
                self.tab = Tab::Settings;
                self.hebnix_settings_tab = sub;
            }
            Page::ThemeEditor => {
                self.tab = Tab::Settings;
                self.hebnix_settings_tab = HebnixSettingsTab::Interface;
                self.appearance_subtab = AppearanceSubTab::Theme;
            }
            Page::Active(sub) => {
                self.tab = Tab::Settings;
                self.hebnix_settings_tab = HebnixSettingsTab::Active;
                self.active_settings_page = sub;
            }
            Page::Plugins(sub) => {
                self.tab = Tab::Plugins;
                self.plugins_subtab = sub;
            }
            Page::Replays(sub) => {
                self.tab = Tab::Replays;
                self.replays_subtab = sub;
            }
            Page::Freeplay(sub) => {
                self.tab = Tab::Freeplay;
                self.freeplay_page = sub;
            }
            Page::GameMods(sub) => {
                self.tab = Tab::GameMods;
                self.match_tools_page = sub;
            }
        }
    }

    fn shown_page(&self) -> Shown {
        Shown {
            tab: self.tab,
            home: self.home.tab,
            workshop: self.workshop.view,
            spoofer: self.spoofer_subtab,
            items_mode: self.items_mode,
            items: self.items_subtab,
            patcher: self.patcher_subtab,
            settings: self.hebnix_settings_tab,
            appearance: self.appearance_subtab,
            active: self.active_settings_page,
            plugins: self.plugins_subtab,
            replays: self.replays_subtab,
            freeplay: self.freeplay_page,
            match_tools: self.match_tools_page,
            maintenance: self.maintenance.tab,
        }
    }

    fn restore_page(&mut self, shown: Shown) {
        self.tab = shown.tab;
        self.home.tab = shown.home;
        self.workshop.view = shown.workshop;
        self.spoofer_subtab = shown.spoofer;
        self.items_mode = shown.items_mode;
        self.items_subtab = shown.items;
        self.patcher_subtab = shown.patcher;
        self.hebnix_settings_tab = shown.settings;
        self.appearance_subtab = shown.appearance;
        self.active_settings_page = shown.active;
        self.plugins_subtab = shown.plugins;
        self.replays_subtab = shown.replays;
        self.freeplay_page = shown.freeplay;
        self.match_tools_page = shown.match_tools;
        self.maintenance.tab = shown.maintenance;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn page(message: serde_json::Value, hint: Option<&str>) -> Result<Option<Page>, String> {
        page_for(&crate::modern_ui::parse_action(message).unwrap(), hint)
    }

    fn manage(action: serde_json::Value) -> serde_json::Value {
        json!({"type": "manage", "action": action})
    }

    #[test]
    fn actions_find_their_page() {
        assert!(matches!(
            page(manage(json!({"type": "freeplay_reset"})), None),
            Ok(Some(Page::Freeplay(FreeplayPage::Practice)))
        ));
        assert!(matches!(
            page(manage(json!({"type": "game_mod", "id": "chat-paste.send", "key": "k", "value": 1})), None),
            Ok(Some(Page::GameMods(MatchToolsPage::Chat)))
        ));
        assert!(matches!(
            page(manage(json!({"type": "appearance", "key": "live_cosmetics", "value": true})), None),
            Ok(Some(Page::Home))
        ));
        assert!(matches!(
            page(manage(json!({"type": "appearance", "key": "zoom", "value": 1})), None),
            Ok(Some(Page::Settings(HebnixSettingsTab::Interface)))
        ));
        assert!(matches!(page(manage(json!({"type": "plugin_toggle", "id": "x", "enabled": true})), None), Ok(None)));
    }

    #[test]
    fn shared_messages_need_a_page_name() {
        let asset = manage(json!({"type": "studio_asset", "key": "k", "id": null}));
        assert!(page(asset.clone(), None).is_err());
        assert!(matches!(
            page(asset, Some("boost")),
            Ok(Some(Page::Patcher(ItemsMode::Patching, Some(PatcherSubTab::BoostMeter))))
        ));
    }
}
