# Hebnix English strings. This file is the source of truth for every locale.
#
# - keys are stable ids, never use the english text as the id
# - { $name } is a variable, translators must keep the same variables
# - plurals use a selector and always need a *[other] default
# - see locales/README.md for the translation workflow

## language picker
language-draft-suffix = draft
settings-language-label = Language:
settings-language-auto = Auto (system)

## main tabs
tab-console = Console
tab-workshop = Maps
tab-spoofer = Customisation
tab-patcher = Items
tab-colours = Colours
tab-settings = Settings
tab-plugins = Plugins
tab-replays = Replays
tab-game-mods = Game Mods
tab-freeplay = Freeplay
status-waiting-for-rocket-league = Waiting for Rocket League...
status-rocket-league-starting = Rocket League starting...
delete-backups = Delete backups
delete-backups-confirm = Yes, delete backups
delete-backups-cancel = Cancel
delete-backups-note = Main use: after a game update, when the old backups no longer match the game. Deletes Hebnix's copies of the original game files and its patch records. Mods that are on stay on, but can no longer be turned off. To get clean files, use Verify game files in Epic or Steam.
game-mod-forfeit = Forfeit command
game-mod-forfeit-description = Adds a Forfeit command you can bind to a key, to start the forfeit vote in matches that allow it. Rocket League must be closed to switch it on or off.
game-mod-forfeit-key = Forfeit key
game-mod-forfeit-on = Forfeit command is on.
game-mod-forfeit-off = Forfeit command is off.
game-mod-controller-button = Controller button
game-mod-press-a-button = Press a button on your controller...
game-mod-no-controller-button = None
game-mod-bind-controller = Bind controller
game-mod-clear-controller = Clear
game-mod-press-a-key = Press a key... (Esc cancels)
game-mod-no-key = None
game-mod-bind-key = Bind key
game-mod-clear-key = Clear
game-mod-key-not-available = No key was set: that key can't be used here, or none was pressed.
game-mod-chat-test = Chat functions and Extended plugins
game-mod-chat-test-description = Show a message in your match chat, or as an in-game popup or notice, that only you see. Send as Me sends a real chat message everyone in the match sees.
game-mod-chat-test-title = Title (Hebnix)
game-mod-chat-test-placeholder = Message
game-mod-chat-test-send = Send Test Chat
game-mod-chat-test-say-all = Send as Me (All)
game-mod-chat-test-say-team = Send as Me (Team)
game-mod-chat-test-say-party = Send as Me (Party)
game-mod-chat-test-popup = Send Test Popup
game-mod-chat-test-notice = Send Test Notice
game-mod-chat-test-installing = Close Rocket League so Hebnix can finish installing Chat functions and Extended plugins.
game-mod-chat-test-notice-hint = In a match, the notice only shows once you open the pause menu. The title is used for popups and notices.
game-mod-chat-test-connect = Enable Chat functions and Extended plugins and start a match with StatsAPI connected.
game-mod-chat-export = Chat export
game-mod-chat-export-description = Saves the text chat you see in matches to a file, one JSON line per message, for plugins to read. Rocket League must be closed to switch it on or off.
game-mod-chat-export-on = Chat export is on.
game-mod-chat-export-off = Chat export is off.
game-mod-lan-commands = LAN chat commands
game-mod-lan-commands-description = When you host a LAN match, type !map <map name> (for example !map Stadium_P) in the text chat to change the map, or !kick <player name> to kick a player. Only the host can use them. Rocket League must be closed to switch it on or off.
game-mod-lan-commands-on = LAN chat commands are on.
game-mod-lan-commands-off = LAN chat commands are off.
game-mod-chat-paste = Chat paste
game-mod-chat-paste-description = Lets you paste text into the match chat box with Ctrl+V. Rocket League must be closed to switch it on or off.
game-mod-chat-paste-on = Chat paste is on.
game-mod-chat-paste-off = Chat paste is off.
game-mod-celebration-key = Celebration key
game-mod-celebration-on = Celebration command is on.
game-mod-celebration-off = Celebration command is off.
game-mod-instant-suite = Instant suite
game-mod-instant-suite-description = When a match ends, automatically requeue, go to freeplay, leave to the main menu or load a Workshop map as the winner screen appears. Rocket League must be closed to switch it on or off. The action can be changed while you play, but Hebnix has to be open for it to happen.
game-mod-instant-suite-mode = After a match
game-mod-instant-suite-private = Enable for private matches and training
game-mod-instant-suite-tournaments = Enable for tournaments
game-mod-instant-suite-mode-nothing = Do nothing
game-mod-instant-suite-mode-requeue = Requeue
game-mod-instant-suite-mode-freeplay = Go to freeplay
game-mod-instant-suite-mode-menu = Leave to main menu
game-mod-instant-suite-mode-workshop = Load a Workshop map
game-mod-instant-suite-map = Map
game-mod-instant-suite-pick-map = Pick a map
game-mod-instant-suite-reload-maps = Reload
game-mod-instant-suite-needs-menu = Enable the in-game Workshop menu (Workshop tab) first. It loads the map.
game-mod-instant-suite-on = Instant suite is on.
game-mod-instant-suite-off = Instant suite is off.
game-mod-celebration = Celebration
game-mod-celebration-description = Adds a Celebration command you can bind to a key, to put the cars on the podium in freeplay whenever you like. Rocket League must be closed to switch it on or off.
game-mod-bots-freeplay = Bots in freeplay
game-mod-bots-freeplay-key = Bots in freeplay key
game-mod-bots-freeplay-on = Bots in freeplay command is on.
game-mod-bots-freeplay-off = Bots in freeplay command is off.
game-mod-freeplay-checkpoint = Freeplay checkpoint
game-mod-freeplay-checkpoint-description = Rewind, checkpoints, a frozen ball and mirrored shots in offline freeplay. Rocket League must be closed to switch it on or off. Everything below changes while it runs.
game-mod-freeplay-checkpoint-section-rewind = Rewind
game-mod-freeplay-checkpoint-section-rewind-hint = Steer to scrub through the last 20 seconds (hold full lock to go faster), then drive, jump, boost or powerslide to carry on from there. Press Rewind again to carry on and let the game reset the ball.
game-mod-freeplay-checkpoint-section-checkpoint = Checkpoint
game-mod-freeplay-checkpoint-section-checkpoint-hint = Save puts the car, ball and boost aside; Load puts them back and holds them there, as a rewind does, until you carry on. Carrying on from a rewind also saves that moment.
game-mod-freeplay-checkpoint-section-ball = Ball and mirror
game-mod-freeplay-checkpoint-section-ball-hint = Freeze ball holds the ball where it is until pressed again; while rewinding it carries on with the car only. Mirror flips the car and ball to the other side of the field.
game-mod-freeplay-checkpoint-mode = Rewind starts
game-mod-freeplay-checkpoint-mode-hold = When held (a tap is Reset Ball)
game-mod-freeplay-checkpoint-mode-press = As soon as it is pressed
game-mod-freeplay-checkpoint-hold = Hold for
game-mod-freeplay-checkpoint-save = Save checkpoint
game-mod-freeplay-checkpoint-load = Load checkpoint
game-mod-freeplay-checkpoint-rewind = Rewind
game-mod-freeplay-checkpoint-freeze_ball = Freeze ball
game-mod-freeplay-checkpoint-mirror = Mirror
game-mod-freeplay-checkpoint-needs-live = Install Live Cosmetics on Dashboard to change the keys. Until then F3 or R3 rewinds, and Save and Load have no keys.
game-mod-freeplay-checkpoint-on = Freeplay checkpoint is on. Start Rocket League to use it.
game-mod-freeplay-checkpoint-off = Freeplay checkpoint is off.
game-mod-queue-both = Queue casual and competitive together
game-mod-queue-both-description = Queues every ticked mode that is on the menus now, casual and competitive, from all screens. Needs multiselect on. Install as a developer patch with Rocket League closed.
game-mod-queue-both-waiting = Takes effect after the developer patch is installed, with Rocket League closed.
game-mod-hebnix-settings = Hebnix Settings in game
game-mod-hebnix-settings-description = Adds HEBNIX SETTINGS to the main menu and the pause menu: plugins, their settings and Hebnix options without leaving Rocket League. Rocket League must be closed to switch it on or off.
game-mod-hebnix-settings-on = Hebnix Settings in game is on. Start Rocket League to use it.
game-mod-hebnix-settings-off = Hebnix Settings in game is off.
game-mod-menu-access = Menu access in game
game-mod-menu-access-description = Lets you open Private Match, LAN and other main-menu-only Play cards from freeplay and training instead of showing "Access is disabled in your current game mode". Don't start one from an online match: leaving it that way can count as an abandon.
game-mod-menu-access-on = Menu access in game is on. Start Rocket League to use it.
game-mod-menu-access-off = Menu access in game is off.
game-mod-font-glyphs = All-language font
game-mod-font-glyphs-description = Adds the Cyrillic, Korean, Japanese and Chinese letters from the game's other language fonts to the English UI font, plus symbols and other scripts from your installed Windows fonts, so names using them show instead of white blocks. Built from your own game files.
game-mod-font-glyphs-on = All-language font is on. Start Rocket League to see it.
game-mod-font-glyphs-off = All-language font is off.
game-mod-bots-freeplay-description = Adds a bot to freeplay each time you press the key you bind it to. Rocket League must be closed to switch it on or off.
app-automatically-upload-replays = Auto Save/Upload Replays
tab-about = About

## shared buttons
btn-browse = Browse
btn-refresh = Refresh
btn-reset = Reset
btn-open-folder = Open Folder

## action button
action-start-rocket-league = Start Rocket League
action-restart-rocket-league = Restart Rocket League
action-close-rocket-league = Close Rocket League
action-open-hebnix-folder = Open Hebnix Folder
action-open-plugins-folder = Open Plugins Folder
action-reload-plugins = Reload Plugins
action-fix-epic-connection = Fix Epic Connection
action-settings-intro = Choose the actions available for each Rocket League state.
action-settings-hint = Drag the :: handle to reorder. The first checked action is the main button action.
action-state-closed = State: Rocket League Closed
action-state-open = State: Rocket League Open
action-keep-one = At least one action must remain selected.

## tray
tray-show = Show
tray-hide = Hide
tray-close = Close

## settings: navigation
settings-subtab-hebnix = Hebnix Settings
settings-subtab-plugin = Plugin Settings
settings-nav-interface = Interface
settings-nav-directories = Directories & Files
settings-nav-system = System
settings-nav-discord = Discord
settings-nav-action-button = Action Button
settings-heading-interface = Interface Configuration
settings-heading-directories = Directories & Files Configuration
settings-heading-system = System Configuration
settings-heading-discord = Discord
settings-heading-action-button = Action Button

## settings: interface
settings-keybind-label = Open/Close Keybind:
settings-keybind-listening = Listening...
settings-keybind-set = Set Keybind
settings-appearance-general = General
settings-appearance-theme = Theme
settings-theme-label = Theme:
settings-import-themes = Import Themes
settings-open-fonts-folder = Open Fonts Folder
settings-opacity-label = Window Opacity:
settings-overlay-font-label = Overlay font:
settings-overlay-font-default = Default
settings-overlay-font-weight-label = Overlay font weight:
settings-overlay-font-weight-hint = Only for variable fonts (like Lexend-VariableFont_wght). Bold is what plugins draw with bold = true.
settings-overlay-font-weight-regular = Regular
settings-overlay-font-weight-bold = Bold
console-themes-rescanned = Themes directory rescanned and updated.
console-theme-changed = Theme changed to '{ $theme }'.
console-theme-failed = Theme '{ $theme }' failed to load. Defaulted to Dark mode. Check theme_errors.txt

## settings: directories
settings-dirs-autodetected = (auto-detected from the running game)
settings-rl-folder-label = Rocket League Folder:
settings-statsapi-ini-label = DefaultStatsAPI.ini:
filter-ini-files = INI files
settings-not-found = Not Found
settings-set-value = Set { $value }
settings-ini-restart-note = Changes to the ini apply after restarting Rocket League.
settings-replay-save-folder = Replay save folder:
settings-rl-launch-heading = Rocket League Launch
settings-rl-launch-desc = Tells Hebnix how to restart Rocket League - used by the Restart Rocket League button and Workshop LAN's Host/Join. Leave as auto-detect unless you launch it through a non-Steam shortcut.
settings-rl-mode-unconfigured = Auto-detect (Steam or Epic)
settings-rl-mode-steam-native = Real Steam game
settings-rl-mode-epic-direct = Epic Games Launcher
settings-rl-mode-steam-shortcut = Non-Steam shortcut (any launcher, e.g. Slipstream)
settings-rl-current-setup = Current setup: { $mode }
settings-rl-launch-setup-button = Rocket League Launch Setup...

## settings: discord
discord-enable = Enable Discord Rich Presence
discord-rl-only = Limit Discord RPC to Rocket League only
discord-message-label = Message:
discord-game-state = Game State
discord-show-score = Show score
discord-show-map = Show map
discord-show-gamemode = Show gamemode
discord-custom = Custom
discord-custom-hint = Custom message
discord-custom-disabled-note = The custom message is disabled while Game State is selected.
discord-link-heading = Link Account to Hebnix Server
discord-link-instruction = Type !link in the Hebnix Discord Server
discord-link-code = Code:
discord-link-button = Link
discord-link-status-ready = Ready to link.
discord-link-status-linking = Linking account…
discord-link-status-linked = Account linked.
discord-link-status-code-required = Enter the code from the Hebnix Discord Server.
discord-link-status-game-required = Rocket League must be open before linking an account.
discord-link-status-player-required = Could not find your Rocket League account. Launch Rocket League and try again.
discord-link-status-start-failed = Could not start the Discord link request.
discord-link-status-save-failed = Account linked, but Hebnix could not remember it.
discord-linked-accounts = Linked Accounts:

## settings: system
system-start-with-windows = Start with Windows:
system-start-with-linux = Start with Linux:
console-startup-failed = Failed to update startup entry: { $error }
system-start-in-tray = Start in Tray:
system-run-as-admin = Always Run as Admin:
system-run-as-admin-hint = Start Hebnix as administrator so features like the Name Changer work without a restart. Windows asks for permission at each launch.
system-close-to-tray = Close to Tray:
system-p2p = P2P File Sharing:
system-p2p-note = Turning this off stops other players in Workshop multiplayer from downloading maps from your PC. Custom maps that aren't on the Hebnix Workshop can then no longer be downloaded by other players.
system-suppress-left = Suppress Left Alerts:
system-console-timestamps = Show Console Timestamps:
system-fullscreen-override = Fullscreen Override:
system-fullscreen-override-note = Always use the normal overlay window. By default, the game draws plugin overlays itself unless it's Borderless.
system-gpu-acceleration = GPU acceleration:
system-gpu-acceleration-note = Draw the Hebnix window with your graphics card. Uses less CPU while scrolling, but about 50 MB more memory.
system-allow-draw-focus = Allow Draw on Hebnix Focus:
system-limit-hotkey = Limit Hotkey to Hebnix/Rocket League:
system-statsapi-rate = StatsAPI Rate Warning:
system-statsapi-note = Warns when PacketSendRate isn't 20. Rates of 10 and under always warn.
system-default-tab = Default Tab:

## settings: plugins page
plugin-settings-none = No Plugins with Settings Enabled
plugin-settings-go = Go to Plugins

## update and changelog
update-required-title = Update Required
update-required-heading = Hebnix v{ $version } is required
update-locked-note = Hebnix is locked until the required update is installed.
update-downloading = Downloading & Installing...
update-button = Update Hebnix
update-required-banner = A required Hebnix update is available
appimage-update-title = Update available
appimage-update-text = Hebnix v{ $version } is available.
appimage-update-done = Update installed. Restart Hebnix to use it.
appimage-update-later = Later
changelog-title = Change Log
changelog-heading = Hebnix v{ $version }
changelog-added = ADDED:
changelog-changed = CHANGED:
changelog-fixed = FIXED:
changelog-removed = REMOVED:

## dialogs
btn-ok = OK
launch-notice-body = You must start Rocket League at least once with Hebnix running to use this function.

## discord presence (shown to other people on Discord)
discord-presence-playing = Playing Rocket League
discord-presence-in-game = In Rocket League
discord-presence-main-menu = Main menu
discord-presence-in-match = In a match
discord-presence-score = Score: { $score }
discord-button-website = Hebnix Website
discord-button-community = Hebnix Discord

## lite app (wording that differs from the full app)
lite-update-required-banner = A required Hebnix Lite update is available
lite-update-required-heading = Hebnix Lite v{ $version } is required
lite-update-locked-note = Hebnix Lite is locked until the required update is installed.
lite-system-start-hidden = Start Hidden:
lite-system-start-hidden-hover = Starts minimised. Use the toggle hotkey to show it.
lite-system-statsapi-note = Warns when PacketSendRate is not 20.
lite-refresh-statsapi = Refresh StatsAPI values

## items tab
items-active-changes =
    { $count ->
        [one] { $count } active change
       *[other] { $count } active changes
    }
console-swapper-restored =
    Restored { $count ->
        [one] { $count } active swap
       *[other] { $count } active swaps
    }.

## app.rs
presets-presets = Swapper presets
presets-save-and-restore-named-collections-of = Save and restore named collections of your current item changes.
presets-name = Name:
presets-include-patches = Include patches
presets-save-preset = Save Preset
presets-import-json = Import JSON
presets-json = JSON
presets-no-presets-saved = No presets saved.
presets-preset-contents-are-shown-above-applying = Preset contents are shown above; applying a preset will be enabled alongside the patch restore/apply operations.
spoofer-spoofer-settings = Spoofer Settings
spoofer-name-title = Name & Title
spoofer-rank = Ranks
spoofer-friends = Friends
spoofer-enable-spoofer = Enable Spoofer
spoofer-account-proxy = Account Proxy
spoofer-running = Running
spoofer-waiting-for-game = Ready · waiting for Rocket League
spoofer-session-lifecycle = Pauses when Rocket League closes and resumes automatically when it opens.
spoofer-stopped = Stopped
spoofer-psynet-proxy = PsyNet Proxy
spoofer-installed = Installed
spoofer-remove = Remove
spoofer-missing = Missing
spoofer-install-certificate = Install Certificate
spoofer-refresh-status = Refresh Status
spoofer-name-title-spoofing = Name & Title Spoofing
spoofer-enable-username-spoof = Enable Username Spoof
spoofer-use-recent-spoofed-name = Use recent spoofed name
spoofer-titles = Titles
spoofer-title-to-replace = Title to replace:
spoofer-filter = Filter:
spoofer-search-titles = Search titles...
spoofer-clear = Clear
spoofer-all = All
spoofer-copy-title = Copy title:
spoofer-choose-a-title = Choose a title...
spoofer-this-title-is-already-being-replaced = This title is already being replaced
spoofer-no-titles-added = No titles added
spoofer-glow = Glow
spoofer-replaces = replaces
spoofer-remove-this-title = Remove this title
spoofer-friend-spoofing = Friend Spoofing
spoofer-enable-friend-name-spoof = Enable Friend Name Spoof
spoofer-search = Search:
spoofer-revert-all = Revert All
spoofer-spoofed-name = Spoofed Name
spoofer-rank-spoofing = Rank Spoofing
spoofer-apply-ranks = Apply ranks
spoofer-restore-ranks = Restore ranks
spoofer-restore-ranks-help = Restore the original rank display for all playlists. Your selections are kept for next time.
spoofer-mmr = MMR
overlay-order-drag-to-reorder-renders-based-on = Drag to reorder. Renders based on number order.
plugins-install-plugin = Install Plugin
plugins-delete-plugin = Delete plugin
plugins-no-plugins-installed-drop-a-plugin = No plugins installed. Drop a plugin folder into plugins/.
about-hebnix = Hebnix
about-built-with-help-from-the-community = Built with help from the community
    Contributors:
    xplodingeggo
    rlyvision
    FoxyNoxy
    noxygalaxy
statsapi-notice-set-20 = Set 20
web-port-notice-set-49124 = Set 49124
web-port-notice-dismiss = Dismiss
spawner-enable-prompt-read-the-tutorial-tab-before-enabling = Read the Tutorial tab before enabling Item Spawner.
spawner-enable-prompt-rocket-league-must-be-closed-first = Rocket League must be closed first. Item spawning is temporary.
spawner-enable-prompt-continue = Continue
spawner-enable-prompt-cancel = Cancel
colour-admin-prompt-windows-denied-write-access-to-tagame = Windows denied write access to TAGame.upk. Restart Hebnix as Administrator, then return to Colours and apply again.
colour-admin-prompt-restart-as-administrator = Restart as Administrator
plugin-delete-prompt-yes = Yes
plugin-delete-prompt-no = No
item-action-prompt-rocket-league-must-be-closed-to = Rocket League must be closed to swap items, patch, or change colours.
item-action-prompt-quit-rocket-league = Quit Rocket League
item-action-prompt-close-prompt = Close Prompt
owned-proxy-prompt-hebnix-needs-its-local-proxy-to = Hebnix needs its local proxy to read your Rocket League inventory.
    The response is observed locally and is not modified or uploaded.
owned-proxy-prompt-the-hebnix-proxy-certificate-will-also = The Hebnix proxy certificate will also be installed.
owned-proxy-prompt-enable-proxy = Enable Proxy
rl-launch-setup-how-do-you-actually-launch-rocket = How do you actually launch Rocket League? This decides how the Restart Rocket League button and Workshop LAN's Host/Join work. Auto-detect (the default) works for real Steam and Epic Games Launcher installs already - only pick something else here if you launch it through a non-Steam shortcut.
rl-launch-setup-auto-detect-steam-or-epic-games = Auto-detect (Steam or Epic Games Launcher)
rl-launch-setup-steam-app-id-252950-is-rocket = Steam App ID (252950 is Rocket League's own real listing):
rl-launch-setup-no-candidates-found-yet-click-scan = No candidates found yet - click Scan, or enter the ID manually below.
rl-launch-setup-scan-steam-shortcuts = Scan Steam shortcuts
rl-launch-setup-search-shortcuts = Search shortcuts…
rl-launch-setup-steam-shortcut-id = Steam shortcut ID:
rl-launch-setup-save = Save
install-modal-plugin-archives = Plugin Archives
hebnix-install-back = < Back
hebnix-install-search-plugins = 🔍 Search plugins...
hebnix-install-fetching-plugins = Fetching plugins...
hebnix-install-disable = Disable
hebnix-install-install = Install
app-items-swapper = Item Swapper
app-items-recolour = Recolour
recolour-description = Select an owned item, choose a colour, then apply it.
recolour-scope = Changes affect local game assets and all copies of the item. Engine Audios and Player Anthems have no visual colours.
recolour-search = Search owned items
recolour-show-recoloured = Show Recoloured Items
recolour-show-recoloured-hint = Show only owned items with a colour currently applied.
recolour-painted-only = Show only factory-painted items
recolour-owned-paints = Owned factory colours: { $paints }
recolour-all-copies = The local recolour applies to all copies that use this asset.
recolour-multi-hint = Hold Ctrl and click to select multiple items in this category.
recolour-multi-selected = { $count } items selected
recolour-multi-result = Updated { $count } of { $total } items.
recolour-no-inventory = No owned products were found. Refresh the selected account's inventory above.
recolour-loading-catalogue = Loading item catalogue…
recolour-applied = Applied: { $item } · { $paint }
recolour-restore-original = Restore original
recolour-apply = Apply recolour
recolour-restored = Restored { $item }
recolour-recoloured = Recoloured { $item } · { $paint }
recolour-no-matches = No matching owned items with installed assets in this category.
recolour-page = { $count } owned items · Page { $page } of { $pages }
app-items-patching = Item Patching
app-items-spawner = Item Spawner
app-enable-items-spawner = Enable Items Spawner
app-read-tutorial-before-enabling = Read Tutorial before enabling.
app-tutorial = Tutorial
app-item-spawner-tutorial = Item Spawner Tutorial
app-rocket-league-must-be-closed-before = Rocket League must be closed before you enable the Item Spawner.
app-if-you-close-hebnix-while-rocket = If you close Hebnix while Rocket League is open, its network watchdog stays active until the game exits.
app-if-you-have-problems-connecting-to = If you have problems connecting to Epic, open Hebnix while Rocket League is closed, enable Item Spawner and disable it again, then open Rocket League.
app-spawned-items-can-persist-locally-or = Spawned items can persist locally or disappear, including mid match.
app-disabling-item-spawner-stops-interceptio = Disabling Item Spawner stops interception but does not edit Rocket League account saves.
app-start-rocket-league-to-use-the = Start Rocket League to use the item categories.
app-loading-item-catalogs = Loading item catalogs...
app-reload-catalogs = Reload Catalogs
app-ball-patcher = Ball Patcher
app-boost-patcher = Boost Patcher
app-decal-patcher = Decal Patcher
app-active = Active
app-active-items = Active Items
app-no-patches-or-swaps-are-active = No patches or swaps are active.
app-replaced-the-default-ball = Replaced the default ball
app-restore = Restore
app-replaced-the-default-boost-meter = Replaced the default boost meter
app-rlapi = RLAPI
app-ball-appearance = Ball Appearance
app-car-patcher = Car Patcher
app-wheel-alignment = Wheel Alignment
nav-goal-explosion-scale = Goal Explosion Scale
nav-goal-explosion = Goal Explosion
goal-explosion-description = Make goal explosions bigger or smaller, including your own. Rocket League must be closed.
goal-explosion-apply = Apply
goal-explosion-restore = Restore
goal-explosion-applied = Goal explosions are now { $scale }x.
goal-explosion-restored = Goal explosions are back to normal.
goal-explosion-active = Goal explosions are { $scale }x.
goal-explosion-volume-title = Goal explosion volume
goal-explosion-volume-description = Make goal explosion sounds quieter, muted, or a little louder (up to +6 dB). Rocket League must be closed.
goal-explosion-volume-mute = Muted
goal-explosion-volume-applied = Goal explosion volume is now { $db } dB.
goal-explosion-volume-restored = Goal explosion volume is back to normal.
goal-explosion-volume-active = Goal explosion volume is { $db } dB.
app-hebnix-has-initialised-statsapi-please-r = Hebnix has initialised StatsAPI. Please restart Rocket League to initialise Hebnix.
presets-delete = Delete
spoofer-requires-admin-for-hosts-file-intercepti = Requires Admin for hosts-file interception
spoofer-for-username-friends-and-rank-spoofing = Used automatically for enabled username and friends options.
spoofer-for-title-and-rank-spoofing = Used automatically for enabled title, rank, owned-item capture and replay options.
spoofer-add-title-to-list = Add title to list
spoofer-enabled-titles = Enabled titles:
spoofer-start-rocket-league-to-populate-friends = Start Rocket League to populate friends list
plugins-reload = Reload
hebnix-settings-packetsendrate = PacketSendRate:
hebnix-settings-port = Port:
hebnix-settings-webport = WebPort:
statsapi-notice-statsapi-configuration = StatsAPI configuration
statsapi-notice-edit-it-by-hand-or-restart = Edit it by hand, or restart Hebnix as administrator.
statsapi-notice-turn-this-off-in-settings-system = Turn this off in Settings > System.
web-port-notice-webport-configuration = WebPort configuration
spawner-enable-prompt-read-the-item-spawner-tutorial = Read the Item Spawner tutorial
admin-prompt-administrator-required = Administrator required
plugin-delete-prompt-delete-plugin = Delete plugin?
item-action-prompt-rocket-league-is-open = Rocket League is open
owned-proxy-prompt-enable-owned-item-catalog = Enable owned-item catalog
launch-path-notice-rocket-league = Rocket League
rl-launch-setup-rocket-league-launch-setup = Rocket League Launch Setup
install-modal-install-from-hebnix = ☁
    
    Install from Hebnix
install-modal-install-from-zip = Install from .ZIP
plugins-game-drawn-always = Prioritize game-drawn overlays
plugins-game-drawn-always-hover = The game draws plugin overlays itself in every window mode, Borderless and Windowed too, and the normal overlay window stays off. Faster, but it looks simpler and HTML overlays don't show. Needs Chat functions and Extended plugins.
plugins-game-drawn-interval = Game-drawn update every
plugins-game-drawn-interval-hover = The shortest wait between game-drawn overlay updates. Lower looks smoother but sends more to the game and can cost frames.
hebnix-install-no-plugins-found = No plugins found.
hebnix-install-enable = Enable
hebnix-install-installing = Installing...
hebnix-install-next = Next >
hebnix-install-prev = < Prev
app-restore-all = Restore All

## epic_connection.rs
epic-connection-rocket-league-must-close-to-repair = Rocket League must close to repair the Epic connection. Close it now?
epic-connection-epic-connection-repaired = Epic Connection Repaired

## lite_app.rs
overlay-order-drag-to-reorder-the-top-one = Drag to reorder. The top one draws over the ones below it.
install-modal-plugin-archive = Plugin archive
install-modal-search-plugins = Search plugins
about-hebnix-lite = Hebnix Lite
notices-don-t-show-again = Don't show again
notices-no-game-data-reaches-plugins-until = No game data reaches plugins until this is fixed.
notices-set-packetsendrate-to-20 = Set PacketSendRate to 20
notices-later = Later

## patcher.rs
patch-source-selector-catalog = Catalog
patch-source-selector-local = Local

## patcher/ball.rs
render-ball = Ball
ball-name-or-author = Name or author...
ball-search = Search
ball-zip-archives = ZIP Archives
ball-show-applied = Show Applied
render-confirm-deletion = Confirm Deletion
ball-restore-original = Restore Original
ball-import-zip = Import ZIP
ball-no-balls-found-in-the-balls = No balls found in the /balls/ directory.
ball-no-balls-match-your-search = No balls match your search.
ball-previous = Previous
ball-next = Next
ball-no-image = No Image
ball-apply = Apply

## patcher/car_patcher.rs
tab-search-local-patches = Search local patches
tab-no-local-car-patches-import-a = No local car patches. Import a ZIP containing a JSON manifest and UPK.
tab-these-packages-can-safely-replace-their = These packages can safely replace their resolved stock body UPK.
tab-not-supported = Not supported
tab-kept-for-reference-applying-these-profil = Kept for reference; applying these profiles is disabled.

## patcher/catalog.rs
render-refreshing-catalog = Refreshing catalog...
render-view-downloaded = View Downloaded
card-failed-to-load-image = Failed to load image
card-no-image = No image
card-loading-image = Loading image...

## patcher/decal_patcher.rs
tab-restore-every-patched-decal = Restore every patched decal
tab-retry-loading-catalog = Retry Loading Catalog
tab-active-decal-patches = Active decal patches
tab-no-active-decal-patches = No patched decals yet. Applied decals will appear here.
tab-each-item-lists-api-decals-for = Each item lists API decals for its matching car. Patched targets stay locked until restored.
tab-restore-every-patch-using-this-decal = Restore every patch using this decal before deleting it
tab-legacy-this-will-restore-all-decals-to = This will restore ALL decals to their original state.
tab-legacy-search-decals = Search decals...
tab-legacy-this-decal-s-bodyid-does-not = This decal's BodyID does not match a car in the catalogs
tab-legacy-decal-to-replace = Decal to replace:
tab-legacy-no-decals-available-check-skins-json = No decals available - check skins.json
tab-legacy-select-an-imported-decal-first = Select an imported decal first
tab-legacy-no-decal-applied-to-this-skin = No decal applied to this skin
tab-confirm-restore-all-decals = Confirm Restore All Decals
tab-legacy-confirm-restore-all = Confirm Restore All
tab-legacy-available-decals = Available Decals
tab-legacy-no-decals-found = No decals found
tab-legacy-target-skin = Target Skin
tab-legacy-no-decals-match-the-filter = No decals match the filter
tab-legacy-apply-decal = Apply Decal
tab-legacy-select-a-decal-from-the-left = Select a decal from the left panel

## patcher/swapper.rs
thumbnail-status-retry-previews = Retry previews
resolved-items-preparing-items = Preparing items...
active-swaps-item-swaps = Item swaps
active-swaps-original-replacement = Original → replacement
tab-show-only-owned-replacements = Show only owned replacements
tab-waiting-for-rocket-league-inventory = Waiting for Rocket League inventory...
tab-car = Car:
tab-search-cars = Search cars...
tab-match-selected-car = Match Selected Car
tab-limit-replacement-decals-to-the-selected = Limit replacement decals to the selected car
tab-search-items = Search items...
tab-no-owned-replacement-is-available = No owned replacement is available
spawn-catalog-could-not-be-loaded = Catalog could not be loaded
spawn-no-spawnable-items-match-the-search = No spawnable items match the search.
spawn-paint = Paint
spawn-spawn = Spawn

## patcher/wheel_alignment.rs
render-filter-cars = Filter cars…
render-car-catalog-is-not-available-yet = Car catalog is not available yet.
render-negative-tops-inward-positive-tops-outwa = Negative: tops inward. Positive: tops outward.
render-positive-up-negative-down-values-are = Positive: up. Negative: down. Values are model units.
render-mirrored-adjustment-positive-moves-both = Mirrored adjustment: positive moves both sides outward; negative moves inward.
render-close-rocket-league-before-changing-alig = Close Rocket League before changing alignment.
render-revert-settings = Revert settings
render-revert-to-0 = Revert to 0
render-close-rocket-league-before-restoring-ali = Close Rocket League before restoring alignment.
render-no-cars-adjusted-yet = No cars adjusted yet.
render-apply-alignment = Apply alignment

## ui/console.rs
render-enter-system-command = Enter system command...
console-copy = Copy
console-copy-tooltip = Copy the console output to the clipboard
console-copy-logs = Copy logs for support
console-copy-logs-tooltip = Copy Launch.log and hebnix.log as files to paste into Discord, with login secrets removed

## ui/rlapi.rs
rlapi-enable-before-launching-rocket-league-to = Enable before launching Rocket League to capture its session. Requests share the game's connection.
rlapi-disabling-stops-new-requests-the-relay = Disabling stops new requests. The relay stays running until Rocket League exits, even if you close this window.
rlapi-endpoint = Endpoint
rlapi-namespace-endpoint-v1 = Namespace/Endpoint v1
rlapi-payload-json = Payload (JSON)
rlapi-waiting-for-response = Waiting for response…
rlapi-response = Response
rlapi-send-request = Send request
rlapi-format-json = Format JSON
rlapi-copy-response = Copy response

## ui/workshop.rs
my-slot-everyone-has-it = everyone has it
player-maps-hasn-t-replaced-any-map = Hasn't replaced any map.
player-maps-imported-not-on-the-workshop = (imported, not on the Workshop)
player-maps-you-have-it = you have it
player-maps-from-the-cdn = From the CDN
player-maps-from-this-player = From this player
player-maps-hosting = Hosting now: { $name }
player-maps-download-to-workshop = Download to Workshop menu
join-mismatch = { $name } is hosting a map you do not have, so joining failed.
join-mismatch-title = Missing map
join-mismatch-dismiss = Dismiss
multiplayer-help-button-using-a-vpn-proxy-or-having = Using a VPN/proxy, or having issues? Read this
multiplayer-help-button-opens-the-workshop-multiplayer-help-page = Opens the Workshop multiplayer help page on GitHub
render-browse-maps = Browse Maps
render-background-changer = Background Changer
menu-map-title = Menu Map
menu-map-description = Choose the complete arena shown behind your car in the main menu, including its playing surface and goals.
menu-map-close-game = Close Rocket League before applying or restoring. Changes appear when the game starts.
menu-map-choose = Choose a map
menu-map-loading = Loading installed arenas…
menu-map-scan-failed = Could not finish scanning the game maps. Try Scan again.
menu-map-apply = Apply
menu-map-restore = Restore
menu-map-applying = Applying the menu map…
menu-map-restoring = Restoring the original menu map…
menu-map-active = Current menu map: { $map }
menu-map-restore-first = Restore the original menu map before choosing another arena.
menu-map-empty = No installed arenas found. Check your Rocket League folder in Settings.
menu-map-source-arenas = Game arenas
menu-map-source-workshop = Workshop maps
menu-map-workshop-empty = No workshop maps downloaded yet. Download or import one in Browse first.
menu-map-workshop-note = Workshop maps can run their own events in the menu, and maps not centred like a normal field may look offset behind your car.
menu-map-camera-title = Camera (experimental)
menu-map-camera-description = Moves one of the fixed cameras in the menu level, such as the one used after you press Play. The home screen camera isn't one of these: it follows your car, so use Car position above for that.
menu-map-camera-none = No cameras were found in this game version's menu.
menu-map-camera-enable = Change menu cameras
menu-map-camera-original = Original
menu-map-camera-move = Move
menu-map-camera-pitch = Tilt up/down
menu-map-camera-yaw = Turn left/right
menu-map-camera-fov = Field of view
menu-map-camera-reset = Reset
menu-map-camera-reapply = Reapply
menu-map-camera-reapply-hint = Restore the menu and apply the current map again with these camera values.
menu-map-camera-play = Play menu
menu-map-camera-other = Other cameras
menu-map-camera-each = Each camera keeps its own values, and every changed camera (marked •) is applied together.
menu-map-car-title = Car position (experimental)
menu-map-car-description = Moves where your car stands on the home screen. The home camera orbits your car, so it moves with it. Party members' cars turn with yours.
menu-map-car-none = No car spots were found in this game version's menu.
menu-map-car-enable = Move the home screen car
menu-map-live-on = Changes show straight away while Rocket League is at the main menu, with or without a menu map.
menu-map-live-off = Turn on Live Cosmetics on the Dashboard to see changes straight away at the main menu. Without it they need Apply or Reapply with Rocket League closed.
menu-map-plugin-title = Already using MenuCam?
menu-map-plugin-description = MenuCam is a BakkesMod plugin that also moves the menu camera and your home screen car while the game is running. If you have positions saved in it, you can import them into Camera and Car position here.
menu-map-plugin-button = Get MenuCam on GitHub
menu-map-plugin-import = Import MenuCam values
menu-map-plugin-import-hint = Fills in Car position and the cameras from MenuCam's Export for Hebnix button.
menu-map-import-pick = Pick MenuCam's hebnix.json
menu-map-import-done = Imported MenuCam values from { $path }. Press Apply, or Reapply if a menu map is already on, to use them.
menu-map-import-empty = That MenuCam export has nothing Hebnix can use.
render-import-map = Import Map
render-multiplayer = Multiplayer
render-can-t-find-the-map-you = Can't find the map you want? Paste its Steam Workshop link into the search box.
render-can-t-find-a-map = Can't find a map?
render-map-to-replace = Map To Replace:
multiplayer-workshop-multiplayer = Workshop Multiplayer
multiplayer-connects-you-to-the-private-workshop = Connects you to the private Workshop network. Host or join from inside Rocket League's own LAN match screen once it's up.
multiplayer-hide-my-ip-from-other-players = Hide my IP from other players (adds ping)
multiplayer-sends-all-multiplayer-traffic-through-ta = Sends all multiplayer traffic through Tailscale's relay servers instead of straight to other players, so they never see your real IP address. Matches will have higher ping.
multiplayer-workshop-multiplayer-requires-hebnix-to = Workshop multiplayer requires Hebnix to run as administrator.
multiplayer-back = Back
multiplayer-setup = Setup
multiplayer-connecting-to-the-private-workshop-netwo = Connecting to the private Workshop network...
multiplayer-step-1-start-rocket-league-on = Step 1: Start Rocket League on the Workshop network.
multiplayer-step-1-waiting-for-rocket-league = Step 1: Waiting for Rocket League to apply the Workshop address.
multiplayer-rocket-league-was-not-started-with = Rocket League was not started with the Workshop network address.
multiplayer-rocket-league-must-restart-because-multi = Rocket League must restart because multihome is fixed when the game starts.
multiplayer-starting-the-workshop-relay = Starting the Workshop relay...
multiplayer-ready-host-or-join-from-rocket = Ready. Host or join from Rocket League's own LAN match screen - make sure both sides have the same Workshop map installed.
multiplayer-blocks-last-until-you-disconnect = Blocks last until you disconnect.
multiplayer-unblock = Unblock
multiplayer-relaying-to-the-workshop-network = Relaying to the Workshop network.
multiplayer-disconnect = Disconnect
maps-in-use-maps-in-use = Maps in use
maps-in-use-everyone-has-to-replace-the-same = Everyone has to replace the same in-game map with the same Workshop map, e.g. Utopia Retro replaced with the same map on every PC.
maps-in-use-no-other-players-found-yet = No other players found yet.
maps-in-use-maps-installed-from-another-player-come = Maps installed from another player come straight from their PC. Only install from players you trust.
maps-in-use-block-player = Block player
maps-in-use-hide-this-player-s-maps-and = Hide this player's maps and refuse their connections until you disconnect
maps-in-use-no-players-match-that-search = No players match that search.
maps-in-use-installing-the-map = Installing the map...
peer-install-warning-hebnix-only-checks-that-the-file = Hebnix only checks that the file is a map package. Only install maps from players you trust.
render-prev = << Prev
render-next = Next >>
render-offboard-map = Offboard Map
multiplayer-connect = Connect
maps-in-use-you = You
peer-install-warning-install-from-another-player = Install from another player?
card-failed-to-load = Failed to load
card-no-image-available = No Image Available

## ui/workshop/archive.rs
render-open-the-rl-workshop-archive-request = Open the RL Workshop Archive (request a map)
render-hide-list = Hide list
render-search-name-author-or-tag = Search name, author or tag...
render-show-archive-maps = Show archive maps
render-refresh-list = Refresh list
render-download = Download

## ui/workshop/background_changer.rs
render-keep-an-arena-s-gameplay-and = Keep an arena's gameplay and networking, but borrow another arena's fog, sky, buildings, and distant scenery.
render-approved-sources-are-filtered-to-keep = Approved sources are filtered to keep only sky, atmosphere, buildings, and distant scenery; donor arena geometry is removed.
render-custom-backgrounds-are-loaded-from-path = Custom .udk/.upk backgrounds are loaded from { $path }
render-background-folder = Background Folder
render-apply-background-to-all-unchanged-maps = Apply Background to All Unchanged Maps
render-all-installed-maps-already-have-background-changes = All installed maps already have background changes.
render-applying-background-to-map-count = Applying background to maps… { $done }/{ $total }
render-apply-background-to-all-maps = Apply Background to All Maps
render-applying-to-all-maps-may-take-a-long-time = This can take a long time. Maps are processed one at a time and appear in Active Changes as they finish.
render-bulk-background-map-counts = { $targets } maps will be changed. { $skipped } existing changes will be skipped.
render-existing-background-changes-will-not-be-overwritten = Existing map background changes will not be overwritten.
render-apply-to-all = Apply to All
render-cancel = Cancel
render-close-rocket-league-before-applying-or = Close Rocket League before applying or restoring a background. Changes load when the game starts.
render-no-supported-arena-packages-were-found = No supported arena packages were found in the configured Rocket League folder.
render-scan-again = Scan Again
render-when-you-play = When you play:
render-search-maps = Search maps...
render-no-maps-match-the-filter = No maps match the filter.
render-use-the-fog-sky-background-from = Use the fog + sky + background from:
render-search-backgrounds = Search backgrounds...
render-no-background = No background
render-no-backgrounds-match-the-filter = No backgrounds match the filter.
render-choose-two-different-arenas = Choose two different arenas.
render-active-changes = Active Changes
render-no-arena-backgrounds-are-changed = No arena backgrounds are changed.
render-arena = Arena
render-borrowed-background = Borrowed background

## ui/workshop/local_import.rs
pick-map-file-rocket-league-map-or-map-zip = Rocket League map or map zip
import-vdf-steam-workshop-item = Steam workshop item
render-import-a-map = Import a map
render-add-a-map-that-isn-t = Add a map that isn't on the Workshop. Players on your Workshop network can download it from you.
render-step-1-choose-the-map-file = Step 1: Choose the map file
render-a-upk-or-udk-file-or = A .upk or .udk file, or a .zip with the map inside (like the ones from the RL Workshop Archive).
render-find-it-under-browse-maps-in = Find it under Browse Maps, in View Downloaded. Install it to the Workshop folder, then in Rocket League go to Play Offline > Workshop.
workshop-in-game-hint = Maps in your Workshop folder are in the game: Play Offline > Workshop.
workshop-in-game-hint-off = To play maps from the game's menu, turn on Workshop Maps on the Dashboard, then go to Play Offline > Workshop.
render-choose-map-file = Choose map file...
render-step-2-details = Step 2: Details
render-import-details-from-a-vdf-file = Import details from a VDF file...
render-name = Name
render-author = Author
render-description = Description
render-choose-image = Choose image...
render-image = Image
render-optional-banner-shown-on-the-map = Optional banner shown on the map card.
render-import-map-2 = Import map

## ui/workshop/steam_download.rs
archive-heading = RL Workshop Archive
archive-intro = A ready-made collection of Rocket League Workshop maps. Download one below, or open the site to request a map and download its .zip.
render-download-from-the-steam-workshop = Download from the Steam Workshop
steam-download-intro = Search the Rocket League Workshop, or paste a workshop link or id. Hebnix downloads the map straight from Steam and imports it. No API key or Steam login needed.
steam-search-hint = Search the Steam Workshop
steam-search-button = Search
steam-search-sort-popular = Most popular
steam-search-sort-trending = Trending
steam-search-sort-recent = Newest
steam-search-no-results = No maps found.
steam-search-shown-of-total = Showing { $shown } of { $total } maps
steam-search-subscribers = { $count } subscribers
steam-search-steam-page = Steam page
steam-search-more = Load more
render-workshop-link-or-id = Workshop link or id
render-https-steamcommunity-com-sharedfiles-fil = https://steamcommunity.com/sharedfiles/filedetails/?id=...
render-that-doesn-t-look-like-a = That doesn't look like a workshop link or id.
render-to-install-it-with-winget-run = To install it with winget, run this in a terminal:
render-run-in-terminal = Run in terminal
render-copy-command = Copy command
render-when-it-finishes-click-download-map = When it finishes, click Download map again.
render-download-map = Download map

## app.rs
plugin-settings-display-name-configuration = { $display_name } Configuration
about-version-app-version-a-safe-eac = Version { $version }
    
    A safe, EAC-compliant Mod Loader for Rocket League with integrated Spoofer & Item Changer.
    
    Press { $hotkey } to show/hide Hebnix.
statsapi-notice-couldn-t-write-the-file-err = Couldn't write the file:
    { $err }
plugin-delete-prompt-are-you-sure-you-want-to = Are you sure you want to delete { $plugin_name }?
hebnix-install-by-author = by { $author }
hebnix-install-page-display-page-of-total-pages = Page { $display_page } of { $total_pages }
plugin-windows-window-error-e = window error: { $e }
app-catalog-download-failed-error = Catalog download failed: { $error }
app-replaced-target-label = Replaced { $target_label }
app-replaced-target-for-its-bodyid-car = Replaced { $target } for its BodyID car
overlay-order-overlay-order-rows-layers = Overlay order ({ $rows } layers)

## epic_connection.rs
epic-connection-could-not-repair-the-epic-connection = Could not repair the Epic connection: { $error }

## lite_app.rs
install-modal-page-install-modal-of-total-pages = Page { $page } of { $total_pages }
about-version-app-version-a-safe-eac-2 = Version { $version }
    
    A safe, EAC-compliant Mod Loader for Rocket League.
    
    hebnix.com
    
    Built by Hebbins & nixvio64.
    
    Press { $hotkey } to show/hide Hebnix Lite.
plugin-windows-window-error-error = window error: { $error }

## patcher/ball.rs
render-are-you-sure-you-want-to = Are you sure you want to delete '{ $ball_to_delete }'?
ball-page-page-of-pages = Page { $page } of { $pages }

## patcher/car_patcher.rs
tab-supported-patches-supported = Supported patches ({ $supported })
tab-patching-target-to-car = Patching: { $target } to { $car }

## patcher/catalog.rs
card-number-downloads = { $number } downloads
card-by-field = by { $field }

## patcher/decal_patcher.rs
tab-patched-into-target-display-name = patched into { $target_display_name }
tab-delete-decal-from-local-decals = Delete '{ $decal }' from local decals?
tab-legacy-page-page-of-total-pages = Page { $page } of { $total_pages }
tab-legacy-set-to-car-name-skin-name = Set to { $car_name }
    { $skin_name }
    Applied decal: { $applied }
tab-legacy-are-you-sure-you-want-to = Are you sure you want to delete '{ $decal_to_delete }'?
tab-legacy-car-car = Car: { $car }

## patcher/swapper.rs
thumbnail-status-failures-previews-unavailable-items-rema = { $failures } previews unavailable; items remain selectable
active-swaps-replaced-target-name = Replaced { $target_name }
tab-owned-ids-owned-product-ids-captured = { $owned_ids } owned product IDs captured
tab-search-category = Search { $category }...
tab-page-page-of-total-pages-filtered = Page { $page } of { $total_pages }  ({ $filtered } items)
tab-set-as-active = Set as { $active }
spawn-id-item = ID: { $item }

## patcher/wheel_alignment.rs
render-edited-cars-edited = Edited cars ({ $edited })

## ui/workshop.rs
my-slot-problems-of-offers-players-differ = { $problems } of { $offers } players differ
render-remove-the-imported-map-name-its = Remove the imported map '{ $name }'? Its file and image are deleted, and you'd have to import it again.
render-are-you-sure-you-want-to-2 = Are you sure you want to delete '{ $name }' from your downloaded cache?
multiplayer-detected-lan-match-on-map-name = Detected LAN match on map { $name }.
multiplayer-tunnel-if-sent-session-received-session2 = Tunnel: { $state } · sent { $sent } · received { $received }
multiplayer-latest-flow = Latest: { $flow }
peer-install-warning-name-will-be-downloaded-straight-from = { $name } will be downloaded straight from the other player's PC, not from the Hebnix Workshop.
multiplayer-blocked-players-blocked = Blocked players ({ $blocked })
maps-in-use-players-offers = Players ({ $offers })

## ui/workshop/archive.rs
render-shown-of-maps-maps = { $shown } of { $maps } maps
render-by-map = by { $map }
render-imported-map-find-it-under-browse = Imported { $map }. Find it under Browse Maps, in View Downloaded.

## ui/workshop/local_import.rs
render-imported-name = Imported { $name }.
render-file-file = File: { $file }

## app.rs
enable-rlapi-run-hebnix-as-administrator-then-enable = Run Hebnix as administrator, then enable RLAPI capture.
rlapi-enabling-capture = Enabling capture…
handle-messages-no-maps-found = No maps found.
handle-messages-failed-to-load-maps = Failed to load maps.
handle-messages-invalid-api-response-format = Invalid API response format.
execute-command-rocket-league-is-not-running = Rocket League is not running.
execute-command-can-t-read-the-match-the = Can't read the match, the stats api is not answering.
execute-command-not-in-a-game = Not in a game.
execute-command-enabled = Enabled
execute-command-disabled = Disabled
statsapi-notice-quit-hebnix = Quit Hebnix
statsapi-notice-proceed = Proceed
admin-prompt-item-spawner-needs-administrator-access = Item Spawner needs Administrator access to update the hosts file. Hebnix will restart as Administrator.
admin-prompt-this-action-requires-hebnix-to-be = This action requires Hebnix to be run as Administrator.

## dpi_fix.rs

## lite_app.rs
handle-messages-plugin-catalog-returned-an-invalid-respo = Plugin catalog returned an invalid response.
execute-command-unknown = Unknown

## patcher/ball.rs
spawn-restore-thread-no-backups-found-to-restore = No backups found to restore.
spawn-restore-thread-restore-hit-an-unexpected-internal-error = Restore hit an unexpected internal error and was aborted.
spawn-apply-thread-no-matching-inline-ball-mips-were = No matching inline ball mips were found in the current packages.

## patcher/car_patcher.rs
import-zip-no-usable-custom-cars-were-found = No usable custom cars were found. The ZIP must contain a JSON manifest and its matching UPK file.

## patcher/catalog.rs
catalog-loading-catalog = Loading catalog...
catalog-showing-cached-catalog = Showing cached catalog.
poll-no-catalog-items-found = No catalog items found.
poll-failed-to-load-catalog = Failed to load catalog.
render-no-downloaded-items-match-your-search = No downloaded items match your search.
render-no-catalog-items-match-your-search = No catalog items match your search.
card-downloading = Downloading...
card-import = Import

## patcher/decal_patcher.rs
prepare-specific-decal-carrier-preparing-a-full-colour-decal-carrier = Preparing a full-colour decal carrier...
patch-decal-on-skin-loading-upk-keys = Loading UPK keys...
patch-decal-on-skin-finding-decal-textures = Finding decal textures...
patch-decal-on-skin-patching-blankskin = Patching BlankSkin...
patch-decal-on-skin-encrypting-patched-upk = Encrypting patched UPK...
patch-decal-on-skin-decal-patch-complete = Decal patch complete
load-car-skins-the-skins-catalog-has-not-been = The skins catalog has not been downloaded
load-car-skins-no-cars-object-found-in-skins = No 'cars' object found in skins.json
apply-decal-to-skin-this-decal-target-already-has-an = This decal target already has an applied decal; restore it first
restore-decal-from-skin-restoring-original-files = Restoring original files...
tab-no-decals-found-in-the-decals = No decals found in the /decals/ directory.
tab-no-decals-match-your-search = No decals match your search.
tab-no-api-decals-for-this-car = No API decals for this car
tab-decal-to-patch = Decal to patch...
tab-working = Working...

## patcher/swapper.rs
label-antennas = Antennas
label-anthems = Anthems
label-borders = Borders
label-bodies = Bodies
label-boosts = Boosts
label-engines = Engines
label-goals = Goals
label-finishes = Finishes
label-banners = Banners
label-decals = Decals
label-toppers = Toppers
label-trails = Trails
label-wheels = Wheels
tab-no-applied-items-match-the-search = No applied items match the search.
tab-no-items-match-the-search = No items match the search.
tab-replace-with-decal = Replace with decal
tab-replace-item = Replace item
tab-manual-mode = Manual Mode
tab-walkthrough-mode = Walkthrough Mode
tab-walkthrough-find-item = Select an item you want in game
tab-walkthrough-select-owned = Select an item you own and want to replace
tab-walkthrough-selected = Selected: { $item }
tab-walkthrough-back = Back
tab-walkthrough-no-replacements = No compatible items match the search and filters.
tab-walkthrough-applied-swap = Applied Swap
items-browser-subtitle-antennas = Browse and swap Rocket League antennas.
items-browser-subtitle-anthems = Browse and swap Rocket League player anthems.
items-browser-subtitle-borders = Browse and swap Rocket League avatar borders.
items-browser-subtitle-bodies = Browse and swap Rocket League car bodies.
items-browser-subtitle-boosts = Browse and swap Rocket League boosts.
items-browser-subtitle-skins = Browse and swap Rocket League decals for your selected car.
items-browser-subtitle-engines = Browse and swap Rocket League engine sounds.
items-browser-subtitle-goals = Browse and swap Rocket League goal explosions.
items-browser-subtitle-finishes = Browse and swap Rocket League paint finishes.
items-browser-subtitle-banners = Browse and swap Rocket League player banners.
items-browser-subtitle-toppers = Browse and swap Rocket League toppers.
items-browser-subtitle-trails = Browse and swap Rocket League trails.
items-browser-subtitle-wheels = Browse and swap Rocket League wheels.
items-browser-selected = Selected
items-browser-applied = Applied
items-browser-preview-loading = Loading preview…
items-browser-preview-missing = No preview available
items-browser-preview-failed = Preview unavailable
items-browser-first-page = First page
items-browser-last-page = Last page
items-browser-no-owned-products = No owned products were found in the selected save.

## patcher/wheel_alignment.rs
build-this-car-s-skeleton-is-unsupported = This car's skeleton is unsupported: four standard wheel anchors are required
drop-alignment-reverted-and-removed-from-the = Alignment reverted and removed from the modified list.
drop-alignment-reverted-to-captured-baseline = Alignment reverted to captured baseline; prior swaps/custom placement retained.
drop-alignment-applied-and-verified-test-stee = Alignment applied and verified. Test steering and jumping in-game.
render-alignment-worker-stopped-inspect-backup = Alignment worker stopped; inspect backup before retrying
render-camber-degrees = Camber degrees
render-up-down = Up / Down
render-left-right-track-width = Left / Right (track width)
render-preparing-alignment = Preparing alignment…

## ui/rlapi.rs
rlapi-custom-endpoint = Custom endpoint

## ui/workshop.rs
download-map-file-no-valid-upk-or-udk-map = No valid .upk or .udk map file found inside the downloaded archive.
default-connect-then-host-or-join-inside = Connect, then host or join inside Rocket League's own LAN match screen.
multiplayer-closing-rocket-league-start-it-again = Closing Rocket League. Start it again once it has exited.
multiplayer-disconnected = Disconnected.
multiplayer-run-hebnix-as-administrator-to-start = Run Hebnix as administrator to start the relay.
start-tailnet-setting-up-the-private-workshop-network = Setting up the private Workshop network...
finish-tailnet-started-connected-to-the-private-workshop-networ = Connected to the private Workshop network.
set-tailnet-ip-ready-on-the-private-workshop-network = Ready on the private Workshop network.
launch-multiplayer-the-workshop-network-is-not-ready = The Workshop network is not ready yet.
launch-multiplayer-starting-rocket-league-on-the-workshop = Starting Rocket League on the Workshop network...
finish-multiplayer-launch-rocket-league-is-starting-on-the = Rocket League is starting on the Workshop network.
start-relay-the-workshop-network-is-not-ready = The Workshop network is not ready.
start-relay-starting-the-workshop-lan-relay = Starting the Workshop LAN relay...
shutdown-multiplayer-rocket-league-closed-keeping-the-session = Rocket League closed. Keeping the session open in case it comes back...
tick-shutdown-grace-rocket-league-reconnected = Rocket League reconnected.
tick-shutdown-grace-workshop-multiplayer-stopped-because-roc = Workshop multiplayer stopped because Rocket League closed.

## ui/workshop/archive.rs
download-and-import-unpacking-the-zip = Unpacking the zip...
download-and-import-downloading-the-preview-image = Downloading the preview image...
download-and-import-saving-the-map = Saving the map...

## ui/workshop/background_changer.rs
default-choose-the-arena-you-want-to = Choose the arena you want to play, then choose the fog, sky, and background to borrow.
launch-applying-fog-sky-and-background = Applying fog, sky, and background…
launch-removing-fog-sky-and-background = Removing fog, sky, and background…
launch-restoring-the-original-arena = Restoring the original arena…
launch-restoring-all-original-arenas = Restoring all original arenas…
render-remove-background = Remove Background
render-apply-background = Apply Background

## ui/workshop/steam_download.rs
download-item-looking-up-the-workshop-item-on = Looking up the workshop item on Steam...
download-item-requesting-the-download-manifest = Requesting the download manifest...
download-item-downloading-the-map = Downloading the map...
start-saving-the-map-its-details-and = Saving the map, its details and image...

## manual additions
admin-prompt-owned-filter-needs-proxy =
    Filtering replacements by ownership needs the Hebnix proxy.
    Hebnix will restart as Administrator, enable the proxy, and build your owned-item catalog.

## patcher/boost_patcher.rs
tab-boost-meter-patcher = Boost Meter Patcher
boost-team-ring-toggle = Toggle team-coloured ring
boost-team-ring-hint = Use your team colour for the boost ring when Team-Colored Boost Meter is enabled in Rocket League’s Interface settings.
boost-team-ring-enabled = Team-coloured boost ring enabled.
boost-team-ring-disabled = Original boost ring colour restored.
tab-are-you-sure-you-want-to = Are you sure you want to delete '{ $boost_to_delete }'?
tab-no-boost-meters-found-in-the = No boost meters found in the /boosts/ directory.
tab-no-boost-meters-match-your-search = No boost meters match your search.

## patcher/colours.rs
render-stadium-hud-and-garage-palette-colours = Stadium, HUD and garage palette colours on one page.
render-stadium-colours = Stadium colours
render-apply-stadium-colours = Apply stadium colours
render-banners-flags-and-field-lines = Banners, flags and field lines.
render-defaults = Defaults
render-swap-teams = Swap teams
render-hud-colours = HUD colours
render-apply-hud-colours = Apply HUD colours
render-boost-meter-and-scoreboard = Boost meter and scoreboard.
render-match-stadium = Match stadium
render-extended-colour-palette = Extended colour palette
render-add-pure-white-to-pure-black = Add pure white to pure black to the darkest garage row
render-custom-car-colours = Custom car colours
render-apply-custom-car-colours = Add custom colours to the car palette
render-custom-car-colours-hint = Adds your colours below the existing garage palette for primary and accent. Apply them, then restart Rocket League to see them.
colours-custom-colour = Colour
render-only-you-see-these-colours-disable = Only you see these colours. Disable this and apply again to put the original palette row back.
render-heatseeker-ball-glow = Heatseeker ball glow
render-override-the-maximum-speed-glow-locally = Override the maximum-speed glow locally
render-changes-the-high-speed-bloom-and = Changes the high-speed bloom and trail only; team colouring is left untouched.
render-pristine-backup-backup-name = Pristine backup: { $backup }
ball-appearance-change-the-ball-s-shape-locally = Change the ball's shape locally while keeping its original physics and hitbox.
ball-appearance-experimental-visual-swap-collision-and-p = Experimental visual swap. Collision and physics are preserved.
ball-appearance-original-ball = Original ball
ball-appearance-replace-appearance-with = Replace appearance with
ball-appearance-include-replacement-colours-experimental = Include replacement colours (experimental)
ball-appearance-copies-the-colour-texture-special-shader = Copies the colour texture; special shaders and effects stay original.
ball-appearance-colours-are-available-for-normal-selecte = Colours are available for Normal → selected balls. This pair swaps shape only.
ball-appearance-applied-super-super2 = Applied: { $original } → { $replacement }
ball-appearance-restore-this-ball-before-choosing-anothe = Restore this ball before choosing another appearance.
render-apply-colours = Apply Colours
ball-appearance-apply-ball-appearance = Apply Ball Appearance
ball-appearance-restore-ball-appearance = Restore Ball Appearance

## colours (manual)
colours-blue-team = Blue team
colours-orange-team = Orange team
colours-max-speed = Max speed
colours-status-choose = Choose the stadium, HUD and garage palette colours, then apply them together.
colours-status-applying = Applying stadium, HUD and garage palette colours…
colours-status-restoring = Restoring original colours…
colours-status-preparing-ball = Preparing and validating visual ball swaps…
colours-status-restoring-ball = Restoring original ball geometry…
colours-status-applied = Colours applied. Start Rocket League to see them.
colours-status-restored = Original stadium, HUD and garage palette colours restored.
colours-status-ball-applied = Ball shape applied. Restart Rocket League to test it.
colours-status-ball-restored = Original ball shape restored.
spoofer-certificate-status = Certificate Status:
spoofer-certificate-required-title = Certificate Required
spoofer-certificate-required-message = The Certificate must be installed first
multiplayer-checking-launch-command = Checking the Rocket League launch command...
maps-none-replaced-yet = You haven't replaced any map yet.

speed-patch-title = Animation Speed Patch
speed-patch-description = Scales the pan and spin speeds of animated skins and decals when their package is written. Static decals are unaffected.
speed-patch-multiplier = Speed
speed-patch-roundtrip-mismatch = Speed patch round-trip mismatch
app-speed-patch = Animation Speed
speed-patch-items-page = Show a speed picker on the Items page
speed-patch-items-page-hint = Adds a speed slider to each decal and swap on the Items page. It is applied with that item and 1x leaves the item unchanged.
speed-patch-oneoff-title = Patch a package
speed-patch-oneoff-hint = Scale the animation speed of one package in CookedPCConsole. A backup is made first and Restore puts it back.
speed-patch-choose = Choose package...
speed-patch-no-package = No package chosen
speed-patch-patch = Patch
speed-patch-outside-cooked = The package must be directly inside { $folder }
speed-patch-nothing = { $file } has no animated parameters to scale.
speed-patch-done = { $file }: scaled { $count } animation values to { $speed }x
speed-patch-no-backup = No backup found for { $file }
speed-patch-restored = Restored { $file }

tab-notifications = Notifications
tab-notifications-unread = Notifications ({ $count })
settings-toast-position-label = Toast position:
toast-pos-top-left = Top left
toast-pos-top-right = Top right
toast-pos-mid-left = Middle left
toast-pos-mid-right = Middle right
toast-pos-bottom-left = Bottom left
toast-pos-bottom-right = Bottom right
toast-sent-many = sent { $count } notifications
toast-filter-all = All plugins
toast-sent-at = Sent at { $time }
toast-clear = Clear all
toast-empty = Nothing here yet. Plugins show up here when they send a toast.

## Workshop multiplayer over tailcat
multiplayer-connect-intro = Connect to Workshop Multiplayer, then host or join from Rocket League's LAN match screen. Online play stays available and Hebnix can run without administrator access.
multiplayer-relay-only-hover = Sends all multiplayer traffic through relay servers instead of straight to other players, so they never see your real IP address. Matches will have higher ping.
multiplayer-set-a-match-password = Everyone connected can see your LAN match, so set a match password in Rocket League if it's private.
multiplayer-connected = Connected
multiplayer-show-player-online-toasts = Show player online notifications
multiplayer-player-is-online = { $name } Is Online
multiplayer-no-other-players-online = No other players are on right now.
multiplayer-players-online = { $count ->
    [one] 1 other player on
   *[other] { $count } other players on
}
multiplayer-link = connected { $route }, { $ping } ms
multiplayer-link-unreachable = can't reach them right now
multiplayer-route-direct = direct
multiplayer-route-relay = through a relay
multiplayer-start-rocket-league-normally = Start Rocket League (or keep it open if it already is).
multiplayer-rocket-league-still-uses-multihome = Rocket League was started with -multihome, which Workshop multiplayer no longer uses. Restart it without that launch option.
multiplayer-could-not-start = Could not start Workshop multiplayer: { $error }
multiplayer-helper-stopped = The multiplayer connection stopped. Connect again.
multiplayer-starting-rocket-league = Starting Rocket League...
multiplayer-rocket-league-is-starting = Rocket League is starting.
spoofer-http-only = Uses the HTTP proxy only. The WebSocket bypass is no longer available.
spoofer-http-proxy = HTTP Proxy
spoofer-websocket-proxy = WebSocket Proxy

## hosts file repair
hosts-repair-done = [Hosts] The hosts file was not valid UTF-8 and was converted. Your original is saved at { $backup }.
render-arena-look-note = Experimental. The arena you play keeps its own goals, boost pads and physics, only the scenery changes. Restore from Active changes below.
nav-scoreboard = Scoreboard
scoreboard-show-mmr = Show MMR
req-clock-warning-title = PC clock may be out of sync
req-clock-warning-body = Hebnix could not authenticate the request. Sync your PC clock in your system’s date and time settings, then try again.

game-update-title = Rocket League files changed
game-update-choice = Repatch all active items using the installed Rocket League files, or clear all active items.
game-update-close-game = Close Rocket League before continuing.
game-update-reload-catalogs = Reload Catalogs
game-update-loading-catalogs = Loading item catalogs...
game-update-working = Repatching active items…
game-update-repatch = Repatch All
game-update-clear = Clear Active Items
scoreboard-unanonymize = Unanonymize Players
scoreboard-enable-unanonymize = Show real names and avatars on the scoreboard, in chat and above cars
scoreboard-ignore-self = Ignore self
scoreboard-enable-mmr = Enable MMR display
scoreboard-current-playlist = Show current playlist
scoreboard-current-gamemode = Show current gamemode
scoreboard-manual-selection = Choose a playlist manually
scoreboard-choose-mode = Choose a gamemode
scoreboard-club-tags = Club tags
scoreboard-club-show = Show club tags
scoreboard-club-hide-self = Hide my club tag
scoreboard-club-hide-all = Hide everyone's club tags

settings-nav-preferences = Preferences
settings-heading-preferences = Preferences
preferences-black-infinium = Black Infinium paint
preferences-black-infinium-hint = BakkesMod paints Infinium wheels a plain #000000. The in-game Black finish looks different. This decides which one Hebnix uses when something swaps to Black Infinium.
preferences-black-infinium-ask = Ask me
preferences-black-infinium-bakkes = BakkesMod Infinium (#000000)
preferences-black-infinium-vanilla = Vanilla Infinium (in-game Black)
infinium-prompt-title = Black Infinium
infinium-prompt-body = Something is swapping to Black Infinium wheels. Use the BakkesMod look (pure #000000) or the vanilla in-game Black? You can change this later in Settings > Preferences.
infinium-prompt-bakkes = Use BakkesMod Infinium
infinium-prompt-vanilla = Use vanilla Infinium
infinium-prompt-saved = Black Infinium choice saved. Apply the swap again.
swapper-infinium-choose = Choose BakkesMod or vanilla Black Infinium, then apply again.
workshop-menu-lock-title = Enable the in-game Workshop menu
workshop-menu-lock-body = Browse Maps and Add Maps need Rocket League's in-game Workshop menu. Enable it to continue. Installed maps will then show up in the game's Workshop menu.
workshop-menu-lock-enable = Enable in-game Workshop menu
workshop-menu-lock-busy = Enabling…

nav-startup-music = Startup Music
startup-music-title = Startup music
startup-music-description = Pick the song Rocket League plays on its title screen, along with its album cover. It replaces whatever song the game would use, so it stays even when Psyonix changes the theme. Rocket League must be closed.
startup-music-search = Search songs
startup-music-loading = Reading the song list…
startup-music-more = { $count } more songs. Search to narrow the list.
startup-music-apply = Apply
startup-music-restore = Restore
startup-music-applied = Startup music is now { $song }. Start Rocket League to hear it.
startup-music-restored = Startup music is back to the game's own song.
startup-music-active = Startup music: { $song }.
startup-music-none = No songs match that search.
startup-music-start = Start at
startup-music-start-hint = Skip this many seconds into the song when the title screen starts it. 0 plays it from the beginning.
startup-music-logo = Logo time
startup-music-logo-hint = How long the startup logo stays up, between 2.5 and 5 seconds. 0 keeps the game's own time.
overlay-obs-hint = OBS: add a Browser Source with this address, at the size of your game. To move or resize overlays, right-click the source, choose Interact and double-click.
overlay-obs-copy = Copy
overlay-target-game = In game
overlay-target-obs = OBS only
overlay-target-both = Game and OBS

nav-custom-radio = Custom Radio
custom-radio-title = Custom radio
custom-radio-description = Make your own playlists for Rocket League's music player. Each song borrows the place of a hidden game track, and Rocket League must be closed to apply.
custom-radio-new = New playlist
custom-radio-summary = Songs: { $songs }, { $length }
custom-radio-default-name = My playlist { $number }
custom-radio-name = Playlist name
custom-radio-add = Add songs
custom-radio-apply = Apply to game
custom-radio-restore = Turn off
custom-radio-cover = Choose cover
custom-radio-cover-clear = Remove cover
custom-radio-delete = Delete playlist
custom-radio-delete-confirm = Click again to delete
custom-radio-song-title = Title
custom-radio-song-artist = Artist
custom-radio-remove = Remove song
custom-radio-up = Move up
custom-radio-down = Move down
custom-radio-edit = Edit
custom-radio-no-playlist = Make a playlist to start.
custom-radio-no-songs = No songs yet. Add MP3, WAV, FLAC or OGG files.
custom-radio-memory = Songs: { $songs }. They use { $size } MB of game memory.
custom-radio-memory-warn = Songs: { $songs }. They use { $size } MB of game memory, which may make Rocket League load slowly or crash.
custom-radio-working = Working…
custom-radio-applied = Your radio is in the game. Start Rocket League to hear it.
custom-radio-restored = Custom radio is off and the game's music is back.
custom-radio-on = Your radio is in the game.
custom-radio-stale = You have changes that aren't in the game yet. Apply to add them.
