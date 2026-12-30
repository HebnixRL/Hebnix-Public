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
#[derive(Clone, Copy)]
pub(super) enum Page {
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
        A::CustomRadio { .. } => patcher(ItemsMode::CustomRadio),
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
        A::PluginDelete { .. } | A::OverlayMove { .. } | A::OverlayTarget { .. } | A::PluginToggle { .. }
        | A::PluginSettings { .. } | A::PluginCommand { .. } => Page::Plugins(PluginsSubTab::Installed),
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

/// Names `hebnix state` takes.
const STATE_PAGES: &[(&str, Source)] = {
    use Source::Manager as M;
    &[
        ("plugins", M(Page::Plugins(PluginsSubTab::Installed))),
        ("plugin-store", M(Page::Plugins(PluginsSubTab::Browse))),
        ("plugin-settings", M(Page::Plugins(PluginsSubTab::Settings))),
        ("player-name", M(Page::Spoofer(SpooferSubTab::Username))),
        ("titles", M(Page::Spoofer(SpooferSubTab::Titles))),
        ("friends", M(Page::Spoofer(SpooferSubTab::Friends))),
        ("scoreboard", M(Page::Spoofer(SpooferSubTab::Scoreboard))),
        ("profile-pictures", M(Page::Spoofer(SpooferSubTab::ProfilePictures))),
        ("banner-border", M(Page::Spoofer(SpooferSubTab::BannerBorder))),
        ("rank", M(Page::Spoofer(SpooferSubTab::TitleRank))),
        ("loadouts", M(Page::Items(ItemsSubTab::Loadouts))),
        ("preset-creator", M(Page::Items(ItemsSubTab::PresetCreator))),
        ("presets", M(Page::Items(ItemsSubTab::Presets))),
        ("colours", M(Page::Items(ItemsSubTab::Colours))),
        ("swapper", Source::Swapper),
        ("active-items", Source::ActiveItems),
        ("active-cosmetics", M(Page::Active(ActiveSettingsPage::Cosmetics))),
        ("history", M(Page::Active(ActiveSettingsPage::History))),
        ("spawned", M(Page::Active(ActiveSettingsPage::Spawned))),
        ("ball", M(Page::Patcher(ItemsMode::Patching, Some(PatcherSubTab::Ball)))),
        ("boost", M(Page::Patcher(ItemsMode::Patching, Some(PatcherSubTab::BoostMeter)))),
        ("car", M(Page::Patcher(ItemsMode::Patching, Some(PatcherSubTab::Car)))),
        ("anthem", M(Page::Patcher(ItemsMode::Patching, Some(PatcherSubTab::Anthem)))),
        ("thumbnail", M(Page::Patcher(ItemsMode::Patching, Some(PatcherSubTab::Thumbnail)))),
        ("decal", M(Page::Patcher(ItemsMode::Patching, Some(PatcherSubTab::Decal)))),
        ("item-names", M(Page::Patcher(ItemsMode::ItemNames, None))),
        ("speed", M(Page::Patcher(ItemsMode::SpeedPatch, None))),
        ("goal-explosion", M(Page::Patcher(ItemsMode::GoalExplosion, None))),
        ("wheels", M(Page::Patcher(ItemsMode::WheelAlignment, None))),
        ("lighting", M(Page::Patcher(ItemsMode::CarLighting, None))),
        ("game-colours", M(Page::Patcher(ItemsMode::GameColours, None))),
        ("ball-appearance", M(Page::Patcher(ItemsMode::BallAppearance, None))),
        ("menu-textures", M(Page::Patcher(ItemsMode::MenuTextures, None))),
        ("startup-music", M(Page::Patcher(ItemsMode::StartupMusic, None))),
        ("custom-radio", M(Page::Patcher(ItemsMode::CustomRadio, None))),
        ("freeplay", M(Page::Freeplay(FreeplayPage::Practice))),
        ("bots", M(Page::Freeplay(FreeplayPage::BotsAndPodium))),
        ("checkpoint", M(Page::Freeplay(FreeplayPage::Checkpoint))),
        ("match-setup", M(Page::GameMods(MatchToolsPage::MatchSetup))),
        ("match-chat", M(Page::GameMods(MatchToolsPage::Chat))),
        ("lan-hosting", M(Page::GameMods(MatchToolsPage::LanHosting))),
        ("maps", Source::Maps),
        ("add-maps", M(Page::Workshop(WorkshopView::Import))),
        ("workshop-menu", M(Page::Workshop(WorkshopView::InGameMenu))),
        ("multiplayer", M(Page::Workshop(WorkshopView::Multiplayer))),
        ("menu-map", M(Page::Workshop(WorkshopView::MenuMap))),
        ("arenas", Source::Arena(false)),
        ("map-swapper", Source::Arena(true)),
        ("replay-timeline", M(Page::Replays(ReplaysSubTab::ReplayTimeline))),
        ("training", M(Page::Replays(ReplaysSubTab::Training))),
        ("replay-upload", Source::ReplayUpload),
        ("bot-detection", Source::BotDetection),
        ("tracker", Source::Tracker),
        ("live-match", Source::LiveMatch),
        ("appearance", M(Page::Settings(HebnixSettingsTab::Interface))),
        ("theme", M(Page::ThemeEditor)),
        ("directories", M(Page::Settings(HebnixSettingsTab::Directories))),
        ("system", M(Page::Settings(HebnixSettingsTab::System))),
        ("discord", M(Page::Settings(HebnixSettingsTab::Discord))),
        ("action-button", M(Page::Settings(HebnixSettingsTab::ActionButton))),
    ]
};

/// Where a page's JSON comes from.
#[derive(Clone, Copy)]
enum Source {
    Manager(Page),
    Swapper,
    ActiveItems,
    Maps,
    Arena(bool),
    Tracker,
    LiveMatch,
    ReplayUpload,
    BotDetection,
}

/// pages send their pictures inline, which would bury everything else
fn leave_out_pictures(data: &mut serde_json::Value) {
    use serde_json::Value;
    match data {
        Value::String(text) if text.starts_with("data:") => *text = "(picture)".into(),
        Value::Array(items) => items.iter_mut().for_each(leave_out_pictures),
        Value::Object(fields) => fields.values_mut().for_each(leave_out_pictures),
        _ => {}
    }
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
    /// a patch job was already running, so it is not this command's to wait for
    was_busy: bool,
    /// the page an action went to, whose jobs need collecting while it is off screen
    page: Option<Page>,
}

/// how long without a new line ends a command
const QUIET: Duration = Duration::from_millis(1500);
/// run it anyway after this long: the command says itself what is missing
const READY_LIMIT: Duration = Duration::from_secs(60);
const SESSION_LIMIT: Duration = Duration::from_secs(30 * 60);

/// commands and pages that read the item catalogue
fn needs_catalogs(request: &Request) -> bool {
    match request {
        Request::Console { line } => {
            matches!(line.split_whitespace().next(), Some("find" | "spawn" | "swap" | "swaps" | "unswap"))
        }
        Request::State { page: Some(page), .. } => matches!(
            page.as_str(),
            "swapper" | "active-items" | "loadouts" | "preset-creator" | "presets" | "ball" | "boost" | "car"
                | "anthem" | "thumbnail" | "decal" | "item-names"
        ),
        _ => false,
    }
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
                was_busy: false,
                page: None,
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
        let mut sessions = std::mem::take(&mut self.cli_sessions);
        sessions.retain_mut(|session| self.tick_session(ctx, session));
        // a command may have been added while the others ran
        sessions.append(&mut self.cli_sessions);
        self.cli_sessions = sessions;
        ctx.request_repaint_after(Duration::from_millis(100));
    }

    /// false once the command is finished
    fn tick_session(&mut self, ctx: &egui::Context, session: &mut Session) -> bool {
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
            session.was_busy = self.recovery_running() || self.patch_jobs_busy();
            if let Some((lines, ok)) = self.run_cli_request(ctx, request) {
                for line in lines {
                    let _ = session.reply.send(CliReply::Line(line));
                }
                let _ = session.reply.send(CliReply::Done { ok });
                return false;
            }
            session.page = self.cli_acted_on.take();
        }
        let busy = !session.was_busy && (self.recovery_running() || self.patch_jobs_busy());
        if busy && let Some(page) = session.page {
            // a job is only collected when its page is drawn
            let before = self.shown_page();
            self.open_page(page);
            crate::patcher::looking::only(|| self.manager_data(ctx));
            self.restore_page(before);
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
            Request::State { page: None, .. } => {
                let names: Vec<_> = STATE_PAGES.iter().map(|(name, _)| *name).collect();
                Some(answer(Ok(names.join("\n"))))
            }
            Request::State { page: Some(page), arg } => Some(answer(self.cli_state(ctx, &page, arg.as_deref()))),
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

    /// a page's contents, read as if it were open
    fn cli_state(&mut self, ctx: &egui::Context, name: &str, arg: Option<&str>) -> Result<String, String> {
        let &(_, source) = STATE_PAGES
            .iter()
            .find(|(page, _)| *page == name)
            .ok_or_else(|| format!("No page '{name}'. `hebnix state` lists them."))?;
        let category = match arg {
            Some(arg) => Some(crate::swapper::SwapperState::console_category(arg).ok_or_else(|| format!("No item category '{arg}'"))?),
            None => None,
        };
        let before = self.shown_page();
        let rl_path = self.config.settings.rl_path.clone();
        self.cli_reading = true;
        let data = crate::patcher::looking::only(|| match source {
            Source::Manager(page) => {
                self.open_page(page);
                Some(self.manager_data(ctx))
            }
            Source::Swapper => {
                self.open_page(Page::Items(ItemsSubTab::Swapper));
                let shown = self.swapper_subtab;
                let shown_category = match shown {
                    PatcherSubTab::Swapper(shown) => shown,
                    _ => crate::swapper::SwapCategory::Bodies,
                };
                self.swapper_subtab = PatcherSubTab::Swapper(category.unwrap_or(shown_category));
                let data = self.swapper_data(ctx);
                self.swapper_subtab = shown;
                data
            }
            Source::ActiveItems => {
                self.open_page(Page::Active(ActiveSettingsPage::Garage));
                self.swapper_data(ctx)
            }
            Source::Maps => {
                self.open_page(Page::Workshop(WorkshopView::Browse));
                Some(self.workshop.browse_web_snapshot(&rl_path, &self.tx, ctx))
            }
            Source::Arena(full) => {
                self.open_page(Page::Workshop(if full { WorkshopView::MapSwapper } else { WorkshopView::ArenaBackgrounds }));
                Some(self.workshop.background_changer.web_snapshot(&rl_path, full, ctx))
            }
            Source::Tracker => Some(serde_json::to_value(self.home_tracker.web_snapshot()).unwrap_or_default()),
            Source::LiveMatch => Some(serde_json::to_value(self.live_match_web_data()).unwrap_or_default()),
            Source::ReplayUpload => Some(self.replay_upload_data()),
            Source::BotDetection => Some(self.bot_detection_data()),
        });
        self.cli_reading = false;
        self.restore_page(before);
        let mut data = data.ok_or("That page has nothing to show right now")?;
        leave_out_pictures(&mut data);
        serde_json::to_string_pretty(&data).map_err(|error| error.to_string())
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
        self.cli_acted_on = page;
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
        // these are dropped unless the Plugins page is open
        for action in [
            json!({"type": "plugin_toggle", "id": "x", "enabled": true}),
            json!({"type": "plugin_settings", "id": "x"}),
            json!({"type": "plugin_command", "key": "reload"}),
        ] {
            assert!(matches!(page(manage(action), None), Ok(Some(Page::Plugins(PluginsSubTab::Installed)))));
        }
    }

    #[test]
    fn state_pages_have_one_name_each() {
        let mut names: Vec<_> = STATE_PAGES.iter().map(|(name, _)| *name).collect();
        for name in ["plugins", "maps", "swapper", "loadouts", "tracker", "replay-upload"] {
            assert!(names.contains(&name), "{name}");
        }
        let count = names.len();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), count);
    }

    #[test]
    fn pictures_are_left_out_of_state() {
        let mut data = json!({"maps": [{"banner": "data:image/png;base64,AAAA", "name": "Dunk House"}]});
        leave_out_pictures(&mut data);
        assert_eq!(data, json!({"maps": [{"banner": "(picture)", "name": "Dunk House"}]}));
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
