use super::*;
use super::super::title_patcher;
use super::super::slot_ledger;
use super::super::upk_package::UpkPackage;
use std::sync::{atomic::{AtomicBool, Ordering}, OnceLock};

static COOKED: OnceLock<Mutex<PathBuf>> = OnceLock::new();
static BUSY: AtomicBool = AtomicBool::new(false);
pub(super) fn busy() -> bool { BUSY.load(Ordering::Acquire) }
// Set by `repatch all`: rebuild the hooks instead of trusting matching bytes.
static FORCE: AtomicBool = AtomicBool::new(false);
#[cfg(windows)]
#[path = "operation_recovery.rs"]
mod operation_recovery;
pub fn managed() -> bool { COOKED.get().is_some() && live_cosmetics_enabled() }
/// Run an optional extra: a failure is recorded as a warning and never stops the install.
fn optional<T>(step: &str, result: Result<T, String>) {
    if let Err(error) = result { warn(step, error); }
}
/// several per-frame ticks ask this, and reading and parsing config.toml each
/// time added disk work to every frame. the value is reread after any save,
/// and at least every two seconds.
fn live_cosmetics_enabled() -> bool {
    static CACHE: Mutex<Option<(u64, std::time::Instant, bool)>> = Mutex::new(None);
    let generation = crate::config::Config::save_generation();
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((seen, at, enabled)) = *cache {
        if seen == generation && at.elapsed() < std::time::Duration::from_secs(2) {
            return enabled;
        }
    }
    let enabled = crate::config::Config::load(&crate::config::base_dir()).settings.live_cosmetics_enabled;
    *cache = Some((generation, std::time::Instant::now(), enabled));
    enabled
}
pub(super) fn runtime_report_path() -> Option<PathBuf> {
    Some(directory().join("runtime.ini"))
}
#[derive(Serialize, Deserialize)]
struct Function { path: String, before: Vec<u8>, after: Vec<u8>, #[serde(default)] older: Vec<Vec<u8>> }
#[derive(Clone, Serialize, Deserialize)]
struct Attachment { file: String, path: String, before: String, after: String, #[serde(default)] older: Vec<String> }
#[derive(Serialize, Deserialize)]
struct Receipt {
    version: u32,
    cooked: PathBuf,
    functions: Vec<Function>,
    names: Vec<(usize, String, String)>,
    imports: Vec<(usize, Vec<u8>, Vec<u8>)>,
    #[serde(default)]
    runtime_revision: u32,
    #[serde(default)]
    attachments: Vec<Attachment>,
}

/// The shared runtime already implements GetSCT. Only trust its recorded,
/// byte-for-byte installed function, including the Instant Suite setting gate.
pub(super) fn owns_instant_bridge(cooked: &Path, package: &UpkPackage) -> Result<bool, String> {
    let journal = super::super::shared_state::folder(cooked, "live-cosmetics").join("transaction.json");
    let bytes = match fs::read(journal) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(format!("Could not verify the shared Instant Suite bridge: {error}")),
    };
    let receipt: Receipt = serde_json::from_slice(&bytes).map_err(|e| format!("Invalid live bridge receipt: {e}"))?;
    let path = "GFxShell_TA.GetKeyForAction";
    let Some(function) = receipt.functions.iter().find(|f| f.path == path) else { return Ok(false); };
    let Some(index) = package.find_object(path).and_then(|i| i.checked_sub(1)) else { return Ok(false); };
    let Some(export) = package.exports.get(index as usize) else { return Ok(false); };
    Ok(package.image.get(export.serial_offset..export.serial_offset + export.serial_size) == Some(function.after.as_slice())
        && [b"GetSCT".as_slice(), b"mods.instant-suite".as_slice()].iter()
            .all(|marker| function.after.windows(marker.len()).any(|bytes| bytes == *marker)))
}
fn directory() -> PathBuf {
    crate::config::base_dir().join("state/live-cosmetics")
}
/// The recovery journal sits beside the game (see `shared_state`), so a Rocket League
/// folder shared by Windows and Linux has one journal for both. runtime.ini stays in
/// `directory()`: the game writes it and the hooks hold its path.
fn journal() -> PathBuf {
    let Some(cooked) = game_cooked() else { return directory() };
    let journal = super::super::shared_state::folder(&cooked, "live-cosmetics");
    if let Err(error) = migrate_journal(&cooked, &journal) {
        tracing::warn!("could not move the live cosmetic journal next to the game: {error}");
        return directory();
    }
    journal
}
fn game_cooked() -> Option<PathBuf> {
    COOKED.get().and_then(|p| p.lock().ok().map(|p| p.clone())).or_else(|| {
        // the cleanup watchdog is its own process, where start() never ran
        let cfg = crate::config::Config::load(&crate::config::base_dir());
        let cooked = Path::new(&cfg.settings.rl_path).join("TAGame/CookedPCConsole");
        cooked.is_dir().then_some(cooked)
    })
}
/// Older builds kept the journal in Hebnix's own folder, and 2.4.1-2 kept it in
/// Backups, which a game update deletes. Move it here once.
fn migrate_journal(cooked: &Path, journal: &Path) -> Result<(), String> {
    use super::super::shared_state::adopt;
    fs::create_dir_all(journal).map_err(|e| e.to_string())?;
    let marker = "transaction.json";
    adopt(&cooked.join("Backups").join("LiveCosmetics"), journal, marker, |_| true)?;
    let old = directory();
    if let Ok(bytes) = fs::read(old.join(marker)) {
        let saved: Receipt = serde_json::from_slice(&bytes)
            .map_err(|e| format!("Live cosmetic recovery journal could not be read: {e}"))?;
        // the old folder is per OS, so its journal may be for another installation
        if saved.cooked == cooked {
            adopt(&old, journal, marker, |path| path.parent() == Some(Path::new(""))
                && path.file_name().is_some_and(|name| {
                    let name = name.to_string_lossy();
                    name.starts_with("payload-") || name.ends_with(".upk")
                }))?;
        }
    }
    Ok(())
}
fn receipt_path() -> PathBuf { journal().join("transaction.json") }

/// Drop journal names whose slot holds neither its original nor our name: another
/// patch renamed it. Returns whether any were dropped.
fn drop_moved_names(names: &mut Vec<(usize, String, String)>, current: &[String]) -> bool {
    let count = names.len();
    names.retain(|(index, before, after)| current.get(*index).is_some_and(|name| name == before || name == after));
    names.len() != count
}

/// Renamed names, imports and hooks (path, installed bytes) in this game's journal,
/// wherever an older build left it. Only reads; the slot ledger seeds from it.
pub fn legacy_claims(cooked: &Path) -> Result<Option<(Vec<(usize, String, String)>, Vec<(usize, Vec<u8>, Vec<u8>)>, Vec<(String, Vec<u8>)>)>, String> {
    let own = directory();
    for folder in [super::super::shared_state::folder(cooked, "live-cosmetics"), cooked.join("Backups/LiveCosmetics"), own.clone()] {
        let Ok(bytes) = fs::read(folder.join("transaction.json")) else { continue };
        let r: Receipt = serde_json::from_slice(&bytes).map_err(|e| format!("Live cosmetic recovery journal could not be read: {e}"))?;
        // Hebnix's own folder is per OS and may hold another installation's journal.
        // Beside the game, a different path only means the other OS wrote it.
        if folder == own && r.cooked != cooked { continue; }
        let hooks = r.functions.into_iter().filter(|f| f.after != f.before).map(|f| (f.path, f.after)).collect();
        return Ok(Some((r.names, r.imports, hooks)));
    }
    Ok(None)
}
/// Keep `bytes` in the journal and return the name it is kept under.
fn blob(bytes: &[u8]) -> Result<String, String> {
    use super::super::upk_history;
    if let Some(id) = upk_history::find_copy(&journal(), "payload-", ".bin", bytes) {
        return Ok(id);
    }
    let id = upk_history::new_id();
    upk_history::replace(&journal().join(format!("payload-{id}.bin")), bytes)?;
    Ok(id)
}
fn read_blob(id: &str) -> Result<Vec<u8>, String> {
    if !matches!(id.len(), 32 | 64) || !id.bytes().all(|b| b.is_ascii_hexdigit()) { return Err("Invalid live movie journal reference".into()); }
    fs::read(journal().join(format!("payload-{id}.bin"))).map_err(|e| e.to_string())
}
/// Whether `bytes` are exactly the journal copy `id`.
fn is_blob(bytes: &[u8], id: &str) -> bool {
    read_blob(id).is_ok_and(|saved| saved == bytes)
}
/// Whether `bytes` are exactly a whole package the journal keeps.
fn is_kept(bytes: &[u8], name: &str) -> bool {
    fs::read(journal().join(name)).is_ok_and(|saved| saved == bytes)
}
/// Cached whole movie packages only fit the pair of exports they were made from.
fn drop_movie_cache(file: &str) {
    for variant in ["enabled", "disabled"] {
        let _ = fs::remove_file(journal().join(format!("{file}-{variant}.upk")));
    }
}
fn prepare_movies(cooked: &Path, old: &[Attachment]) -> Result<Vec<Attachment>, String> {
    let mut attachments = Vec::new();
    for (file, _) in super::movies::FILES {
        let previous = old.iter().find(|a| a.file == *file);
        let baseline = previous.map(|a| read_blob(&a.before)).transpose()?;
        let (path, before, after) = super::movies::prepare(cooked, file, baseline.as_deref())?;
        let before = blob(&before)?; let after = blob(&after)?;
        let mut older = previous.map(|a| a.older.clone()).unwrap_or_default();
        if let Some(previous) = previous.filter(|a| a.after != after) { older.push(previous.after.clone()); }
        if previous.is_none_or(|a| a.before != before || a.after != after) {
            drop_movie_cache(file);
        }
        attachments.push(Attachment { file: file.to_string(), path, before, after, older });
    }
    Ok(attachments)
}
/// True when the package was replaced underneath the receipt: none of our hooks
/// remain and some hooked function is no longer the code we recorded. Name slots
/// are not checked, since other Hebnix patches rename some of the same slots.
fn untouched(package: &UpkPackage, r: &Receipt) -> bool {
    let current = |f: &Function| payload(package, &f.path).map(|(_, bytes)| bytes.to_vec()).ok();
    // A hook identical to its original proves nothing about what is installed.
    r.functions.iter().all(|f| f.after == f.before || current(f).is_none_or(|bytes| bytes != f.after))
        && r.functions.iter().any(|f| current(f).is_some_and(|bytes| bytes != f.before && !f.older.contains(&bytes)))
}

/// No hook is installed, yet a journaled name slot is neither its original nor ours: a game
/// update or another feature moved it, so the journal describes a package that is gone.
fn stale_names(package: &UpkPackage, r: &Receipt) -> bool {
    let hooked = r.functions.iter().any(|f| {
        f.after != f.before && payload(package, &f.path).is_ok_and(|(_, bytes)| bytes == f.after)
    });
    !hooked
        && r.names.iter().any(|(index, before, after)| {
            package.names.get(*index).is_none_or(|current| current != before && current != after)
        })
}

fn payload<'a>(p: &'a UpkPackage, path: &str) -> Result<(usize, &'a [u8]), String> {
    let i = p.find_object(path).filter(|i| *i > 0).ok_or_else(|| format!("Missing live cosmetic function: {path}"))? as usize - 1;
    let e = &p.exports[i];
    Ok((i, &p.image[e.serial_offset..e.serial_offset + e.serial_size]))
}
fn lock(takeover: bool) -> Result<fs::File, String> {
    fs::create_dir_all(directory()).map_err(|e| e.to_string())?;
    let mut options = fs::OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(0);
    }
    let path = directory().join("operation.lock");
    let mut opened = options.open(&path);
    #[cfg(windows)]
    if opened.as_ref().is_err_and(|e| matches!(e.raw_os_error(), Some(32 | 33))) {
        status("Recovering the previous live cosmetic operation…");
        if takeover { operation_recovery::release_previous_worker(&path)?; }
        for _ in 0..40 {
            if opened.is_ok() { break; }
            std::thread::sleep(std::time::Duration::from_millis(100));
            opened = options.open(&path);
        }
    }
    let file = opened.map_err(|e| format!("Could not recover the previous live cosmetic operation: {e}"))?;
    // Unix opens are shareable: hold an OS lock until this File is dropped.
    // A crashed process releases the lock; a stale lock file remains harmless.
    #[cfg(unix)]
    file.try_lock().map_err(|e| format!("Could not recover the previous live cosmetic operation: {e}"))?;
    Ok(file)
}
fn allowed(owner: u32) -> Result<(), String> {
    if hebnix_sdk::process::is_rocket_league_running() { return Err("Waiting for Rocket League to close".into()); }
    if crate::hooks::replacement_is_running(owner) { return Err("A newer Hebnix session owns live cosmetics".into()); }
    Ok(())
}
fn receipt() -> Result<Option<Receipt>, String> {
    match fs::read(receipt_path()) {
        Ok(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(|e| format!("Live cosmetic recovery journal could not be read: {e}")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}
fn save(r: &Receipt) -> Result<(), String> {
    super::super::upk_history::replace(&receipt_path(), &serde_json::to_vec(r).map_err(|e| e.to_string())?)
}

/// Whether the live hooks from the saved receipt are in the game files now.
/// Reads only, so it is safe while Rocket League is running.
fn installed_now(cooked: &Path) -> Result<bool, String> {
    let Some(r) = receipt()? else { return Err("no receipt".into()); };
    verify_installed_receipt(cooked, &r)?;
    Ok(true)
}
pub(super) fn require_installed(cooked: &Path) -> Result<(), String> {
    installed_now(cooked).map(|_| ()).map_err(|e| format!("Live decal hook unavailable: {e}. Close Rocket League and reinstall Live Cosmetics, then launch it again."))
}

fn verify_installed_receipt(cooked: &Path, r: &Receipt) -> Result<(), String> {
    if r.version != 1 { return Err("Unsupported live cosmetic receipt version".into()); }
    if r.cooked != cooked { return Err(format!("receipt is for {}", r.cooked.display())); }
    if r.runtime_revision < runtime::REVISION { return Err(format!("installed runtime revision {} is older than bundled {}", r.runtime_revision, runtime::REVISION)); }
    let bytes = fs::read(cooked.join("TAGame.upk")).map_err(|e| e.to_string())?;
    if !is_kept(&bytes, "enabled.upk") {
        // Other Hebnix features may alter the same package. Verify
        // our owned functions rather than declaring those absent.
        let package = UpkPackage::from_bytes(bytes)?;
        for function in &r.functions {
            if payload(&package, &function.path)?.1 != function.after { return Err(format!("function {} differs", function.path)); }
        }
        for (index, _, installed) in &r.names {
            if package.names.get(*index) != Some(installed) { return Err(format!("name {index} differs")); }
        }
        for (index, _, installed) in &r.imports {
            if package.import_bytes(*index)? != *installed { return Err(format!("import {index} differs")); }
        }
    }
    for attachment in &r.attachments {
        let path = super::super::game_path::resolve(cooked, &attachment.file);
        let bytes = fs::read(path).map_err(|e| e.to_string())?;
        if !is_kept(&bytes, &format!("{}-enabled.upk", attachment.file)) {
            // Titles and Rank display sit on top of the live movies. Compare the
            // movie underneath them, as reconcile_movies does.
            let package = UpkPackage::from_bytes(bytes)?;
            let (slot, current) = payload(&package, &attachment.path)?;
            let layers = title_patcher::ui_layers(cooked, &attachment.file, &package, slot)?;
            let bottom = layers.last().map_or(current, |layer| &layer.original[..]);
            if !is_blob(bottom, &attachment.after) { return Err(format!("attachment {} differs", attachment.path)); }
        }
    }
    Ok(())
}
pub fn start(root: &str) {
    let cooked = Path::new(root).join("TAGame/CookedPCConsole");
    if !cooked.is_dir() {
        status("Error: select a valid Rocket League installation in Settings.");
        return;
    }
    // Workshop maps crash without these packages, so fetch them at startup
    // instead of waiting for a map install
    let shader_root = root.to_string();
    std::thread::spawn(move || {
        if let Err(error) = crate::workshop_menu::ui_ensure_textures(&shader_root) {
            tracing::warn!("could not fetch the workshop textures: {error}");
        }
    });
    *COOKED.get_or_init(|| Mutex::new(cooked.clone())).lock().unwrap_or_else(|e| e.into_inner()) = cooked.clone();
    let mut settings = values();
    bag_input::listen(&cooked);
    let backups = cooked.join("Backups");
    for (id, marker) in [("forfeit", "ForfeitCommand/state.json"), ("celebration", "Celebration/state.json"),
        ("bots-freeplay", "BotsFreeplay/state.json"), ("chat-export", "ChatExport/state.json"),
        ("lan-commands", "LanCommands/state.json"), ("chat-paste", "ChatPaste/vanilla.swf"), ("instant-suite", "InstantSuite.enabled"),
        ("chat-test", "ChatTest.enabled")] {
        // plugins lean on these two, so they start on
        let default_on = matches!(id, "chat-export" | "chat-test");
        settings.game_mods.entry(id.into()).or_insert_with(|| default_on || backups.join(marker).is_file());
    }
    let cfg = crate::config::Config::load(&crate::config::base_dir());
    super::apply_game_options(&mut settings, &cfg.game_mods);
    if let Err(e) = update(&cooked, settings) { status(format!("Error: {e}")); return; }
    if hebnix_sdk::process::is_rocket_league_running() {
        status("Checking installed live features…");
        std::thread::spawn(move || {
            let installed = installed_now(&cooked).unwrap_or_else(|why| {
                tracing::info!("live features not verified while Rocket League runs: {why}");
                false
            });
            status(if installed { "Live features ready" } else { "Close Rocket League to prepare live features" });
            // Wait for a safe repair opportunity if hooks are absent or outdated.
            // Chat Test's blocks go in after the live hooks, so check them too.
            if !installed || !super::super::chat_test::present_in(&cooked) {
                while hebnix_sdk::process::is_rocket_league_running() { std::thread::sleep(std::time::Duration::from_millis(500)); }
                reconcile_async();
            }
        });
    } else { reconcile_async(); }
}
static LAST_PROGRESS: std::sync::Mutex<Option<(f32, String)>> = std::sync::Mutex::new(None);

/// One card with a bar for the whole install; the fraction is how far along the
/// steps are, not a time estimate.
fn progress(fraction: f32, text: &str) {
    let text = format!("Live features: {text}");
    crate::toast::report("live-cosmetics", &text, Some(fraction), false);
    if let Ok(mut last) = LAST_PROGRESS.lock() { *last = Some((fraction, text)); }
}
/// The live install's bar for the dashboard: how far along, and the step.
pub(super) fn progress_now() -> Option<(f32, String)> {
    LAST_PROGRESS.lock().ok().and_then(|l| l.clone())
}
fn progress_done() {
    if let Ok(mut last) = LAST_PROGRESS.lock() { *last = None; }
    crate::toast::report("live-cosmetics", "", None, true);
}
/// Packing the package takes longer than a card lives without news, so repeat
/// the last step until the install finishes.
fn progress_heartbeat() {
    std::thread::spawn(|| {
        while BUSY.load(Ordering::Acquire) {
            std::thread::sleep(std::time::Duration::from_secs(5));
            let last = LAST_PROGRESS.lock().ok().and_then(|l| l.clone());
            if let Some((fraction, text)) = last { crate::toast::report("live-cosmetics", &text, Some(fraction), false); }
        }
    });
}

pub fn uninstall_async() {
    if hebnix_sdk::process::is_rocket_league_running() {
        status("Error: close Rocket League before uninstalling Live Cosmetics");
        return;
    }
    let Some(cooked) = game_cooked() else { return; };
    if BUSY.swap(true, Ordering::AcqRel) { return; }
    status("Uninstalling Live Cosmetics…");
    progress(0.02, "preparing uninstall");
    progress_heartbeat();
    std::thread::spawn(move || {
        super::super::job_progress::mute_this_thread();
        optional("Garage menu", super::super::garage_menu::restore(&cooked, &cooked.join("Backups")));
        match reconcile(&cooked, false, std::process::id()) {
            Ok(()) => status("Not installed"),
            Err(error) => status(format!("Error: {error}")),
        }
        progress_done();
        BUSY.store(false, Ordering::Release);
    });
}
pub fn reinstall_async() {
    FORCE.store(true, Ordering::Release);
    reconcile_async();
}
pub fn reconcile_async() {
    if !crate::config::Config::load(&crate::config::base_dir()).settings.live_cosmetics_enabled { return; }
    if hebnix_sdk::process::is_rocket_league_running() {
        status("Live setup will be checked when Rocket League closes");
        return;
    }
    let Some(cooked) = COOKED.get().and_then(|p| p.lock().ok().map(|p| p.clone())) else { return; };
    if BUSY.swap(true, Ordering::AcqRel) { return; }
    status("Checking installed live features…");
    std::thread::spawn(move || {
        super::super::job_progress::mute_this_thread();
        // Verify before entering an installation transaction, even with RL closed.
        // Matching/newer receipts and their owned payloads stay in place.
        let installing = FORCE.load(Ordering::Acquire) || !installed_now(&cooked).unwrap_or_else(|why| {
            tracing::info!("Live Cosmetics requires installation or repair: {why}");
            false
        });
        if installing {
            progress_heartbeat();
            status("Preparing live features…");
            progress(0.02, "preparing");
        }
        clear_warnings();
        let began = std::time::Instant::now();
        let mut attempt = 0;
        let mut backup_tried = false;
        loop {
            let outcome = if installing {
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| reconcile(&cooked, true, std::process::id())))
                    .unwrap_or_else(|_| Err("Live recovery stopped unexpectedly; the saved journal was retained".into()))
            } else { Ok(()) };
            // Once per run, retry from the game's own backup of TAGame.upk.
            let outcome = match outcome {
                Err(error) if installing && !backup_tried && !hebnix_sdk::process::is_rocket_league_running() => {
                    backup_tried = true;
                    crate::toast::console(format!("[Live Cosmetics] {error}. Trying the backed-up TAGame.upk"));
                    progress(0.05, "patching the backed-up TAGame.upk");
                    let fallback = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| install_from_backup(&cooked, std::process::id())))
                        .unwrap_or_else(|_| Err("the backup install stopped unexpectedly".into()));
                    match fallback {
                        Ok(()) => {
                            crate::toast::console("[Live Cosmetics] Patched the backed-up TAGame.upk and copied it in");
                            Ok(())
                        }
                        Err(why) => {
                            tracing::warn!("Live cosmetics backup fallback: {why}");
                            crate::toast::console(format!("[Live Cosmetics] Backup not used: {why}"));
                            Err(error)
                        }
                    }
                }
                other => other,
            };
            match outcome {
                Ok(()) => {
                    // the extras below write too: take a turn for all of them
                    let _turn = super::super::patch_queue::PATCHES.lock_as("Live Cosmetics");
                    FORCE.store(false, Ordering::Release);
                    let mut step_began = std::time::Instant::now();
                    // names a slow step in the console, so a long install says where it waited
                    let mut took = |name: &str| {
                        let seconds = step_began.elapsed().as_secs_f32();
                        if seconds > 0.5 { crate::toast::console(format!("[Live Cosmetics] {name} took {seconds:.1}s")); }
                        step_began = std::time::Instant::now();
                    };
                    // Everything below is an optional extra. The live hooks are already
                    // installed, so an extra that fails is reported as "needs attention"
                    // and the rest still run, instead of failing the whole install.
                    if installing { progress(0.90, "Workshop menu"); }
                    // Like the Game Mods, an enabled Workshop menu comes back after a verify.
                    optional("Workshop menu", super::super::workshop_menu::reapply_if_missing(&cooked));
                    took("Workshop menu");
                    optional("Menu access", super::super::menu_access::reapply_if_missing(&cooked));
                    optional("Inventory sync block", super::super::sync_block::reapply_if_missing(&cooked));
                    optional("Goal explosion", super::super::goal_explosion::reapply_if_missing(&cooked, &cooked.join("Backups")));
                    if installing { progress(0.93, "Workshop host command"); }
                    // Lets a right-click host start the match once its LAN slot copy is made.
                    if super::super::workshop_menu::status(&cooked).unwrap_or(false) {
                        optional("Workshop LAN host command", super::super::workshop_host::enable(&cooked));
                    }
                    took("Workshop host command");
                    if installing { progress(0.96, "Freeplay restart"); }
                    optional("Freeplay restart", super::super::workshop_host::reapply_freeplay(&cooked));
                    took("Freeplay restart");
                    optional("External patches", super::super::external_patch::reapply_all(&cooked));
                    optional("Freeplay checkpoint", super::super::freeplay_checkpoint::reapply(&cooked));
                    optional("Goal block", super::super::goal_block::reapply(&cooked));
                    optional("Direct connect", super::super::direct_connect::reapply(&cooked));
                    optional("Load training pack", super::super::load_training_pack::reapply(&cooked));
                    optional("Stadium TV", super::super::stadium_tv::reapply(&cooked));
                    optional("Training", super::super::training_patch::reapply(&cooked));
        optional("Replay Training", super::super::replay_training_patch::reapply(&cooked));
        optional("Dolly Cam", super::super::dolly_cam_patch::reapply(&cooked));
                    optional("Startup music", super::super::startup_music::reapply(&cooked));
                    optional("Custom radio", super::super::custom_radio::reapply(&cooked));
                    optional("Hebnix Settings in game", super::super::hebnix_settings::reapply(&cooked));
                    optional("Garage menu", super::super::garage_menu::apply(&cooked));
                    if installing { progress(0.98, "chat features"); }
                    // Always in, switched by the chat-test live flag.
                    optional("Chat Test", super::super::chat_test::ensure(&cooked));
                    took("Chat features");
                    // Warm the host check so a right-click host doesn't wait on it.
                    let _ = super::super::workshop_host::ready(&cooked);
                    took("Host check");
                    // Live working state left in the account saves by an earlier
                    // session: it slows every saved-value read and every save write.
                    match crate::item_cleanup::clear_hebnix_saved_values() {
                        Ok(0) => {}
                        Ok(count) => crate::toast::console(format!("[Live Cosmetics] Removed {count} leftover entries from the account saves (backed up beside them)")),
                        Err(error) => warn("Save cleanup", error),
                    }
                    took("Save cleanup");
                    status("Live features ready");
                    progress_done();
                    crate::toast::console(format!("[Live Cosmetics] Finished in {:.1}s", began.elapsed().as_secs_f32()));
                    break;
                }
                Err(error) => {
                    if hebnix_sdk::process::is_rocket_league_running() {
                        status("Error: Rocket League is using the game files. Live patching will resume after Rocket League closes.");
                        while hebnix_sdk::process::is_rocket_league_running()
                            && !crate::hooks::replacement_is_running(std::process::id()) {
                            std::thread::sleep(std::time::Duration::from_millis(500));
                        }
                        if crate::hooks::replacement_is_running(std::process::id()) { break; }
                        attempt = 0;
                        continue;
                    }
                    tracing::warn!(attempt, "Live cosmetics: {error}");
                    status(format!("Error: {error}"));
                    if attempt < 2 { crate::toast::console(format!("[Live Cosmetics] Retrying (attempt {} of 3); the saved journal is re-checked first", attempt + 2)); }
                    else { crate::toast::console("[Live Cosmetics] Gave up after 3 attempts. Type repatch all with Rocket League closed, and check hebnix.log"); }
                    if attempt == 2 || hebnix_sdk::process::is_rocket_league_running()
                        || crate::hooks::replacement_is_running(std::process::id()) { break; }
                    // Re-read the durable journal and actual package contents on
                    // every attempt. Never restart from assumed vanilla files.
                    std::thread::sleep(std::time::Duration::from_secs(1 + attempt));
                    attempt += 1;
                }
            }
        }
        progress_done();
        BUSY.store(false, Ordering::Release);
    });
}
pub fn cleanup_after_exit(owner: u32) {
    if !crate::config::Config::load(&crate::config::base_dir()).settings.remove_patches_on_close { return; }
    while hebnix_sdk::process::is_rocket_league_running() {
        if crate::hooks::replacement_is_running(owner) { return; }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    if crate::hooks::replacement_is_running(owner) { return; }
    crate::item_cleanup::delivery::check_closed_presets(&crate::config::base_dir());
    for attempt in 0..20 {
        if crate::hooks::replacement_is_running(owner) { return; }
        let result = (|| -> Result<(), String> {
            let Some(r) = receipt()? else { return Ok(()); };
            let cooked = game_cooked().unwrap_or(r.cooked);
            reconcile(&cooked, false, owner)?;
            // Its button does nothing without the hooks.
            optional("Garage menu", super::super::garage_menu::restore(&cooked, &cooked.join("Backups")));
            Ok(())
        })();
        match result {
            Ok(()) => {
                // These are session transport files, never the durable spawned
                // item registry. A later launch restores registered items with
                // a fresh game token and freshly installed hooks.
                for name in ["heartbeat.ini", "ack.ini", "command.ini"] {
                    let _ = fs::remove_file(directory().join("inventory").join(name));
                }
                for name in ["ack.ini", "command.ini"] {
                    let _ = fs::remove_file(directory().join("loadouts").join(name));
                }
                return;
            },
            Err(e) => {
                tracing::warn!(attempt, "Live cosmetic cleanup: {e}");
                if attempt == 19 { return; }
                std::thread::sleep(std::time::Duration::from_millis(250));
            }
        }
    }
}

/// Patching the installed TAGame.upk failed: patch the pristine copy in Backups
/// instead, but only if it belongs to this exact game build and package
/// version. The installed package is put back if that also fails.
fn install_from_backup(cooked: &Path, owner: u32) -> Result<(), String> {
    use super::super::backup_guard;
    let backups = cooked.join("Backups");
    let backup = backups.join("TAGame.upk.bak");
    if !backup.is_file() { return Err("there is no TAGame.upk.bak in Backups".into()); }
    let live = cooked.join("TAGame.upk");
    // The backup's own build marker, else the install-wide one, must name this game build.
    let recorded = fs::read_to_string(backups.join("colours-build.sha256")).ok()
        .map(|saved| saved.trim().to_owned())
        .or(backup_guard::recorded_build(&backups)?);
    if !recorded.is_some_and(|saved| backup_guard::same_build(cooked, &saved)) {
        return Err("TAGame.upk.bak was saved from a different Rocket League build".into());
    }
    if backup_guard::different_version(&backup, &live)? {
        return Err("TAGame.upk.bak is a different package version from the installed TAGame.upk".into());
    }
    let bytes = fs::read(&backup).map_err(|e| format!("Could not read {}: {e}", backup.display()))?;
    drop(UpkPackage::from_bytes(bytes.clone()).map_err(|e| format!("TAGame.upk.bak is unreadable: {e}"))?);
    let original = fs::read(&live).map_err(|e| e.to_string())?;
    // Keep the package being replaced until the patched copy is in place.
    let kept = journal().join("before-backup-install.upk");
    super::super::upk_history::replace(&kept, &original)?;
    allowed(owner)?;
    super::super::upk_history::replace(&live, &bytes)?;
    drop(bytes);
    match reconcile(cooked, true, owner) {
        Ok(()) => {
            let _ = fs::remove_file(&kept);
            Ok(())
        }
        Err(error) => {
            super::super::upk_history::replace(&live, &original)
                .map_err(|why| format!("{error}; restoring the installed TAGame.upk also failed ({why}). It is saved at {}", kept.display()))?;
            let _ = fs::remove_file(&kept);
            Err(error)
        }
    }
}

fn reconcile(cooked: &Path, install: bool, owner: u32) -> Result<(), String> {
    allowed(owner)?;
    let _process_lock = lock(install && crate::hooks::parent_pid().is_none())?;
    let _movie_lock = super::super::title_patcher::UI_PATCH_LOCK.lock().map_err(|e| e.to_string())?;
    let _package_lock = super::super::patch_queue::PATCHES.lock_as("Live Cosmetics");
    allowed(owner)?;
    if install {
        runtime::verify_dependencies(cooked)?;
        super::decal_slots::prepare(cooked)?;
    }
    // Retire the old literal-scale patch before this function enters the live journal.
    // This is idempotent: an interrupted migration resumes from its existing backup.
    if install && super::super::goal_explosion::current(&cooked.join("Backups")).is_some() {
        super::super::goal_explosion::restore(cooked, &cooked.join("Backups"))?;
        allowed(owner)?;
    }
    let live = cooked.join("TAGame.upk");
    let raw = fs::read(&live).map_err(|e| e.to_string())?;
    let mut saved = receipt()?;
    if saved.as_ref().is_some_and(|r| r.version != 1) {
        return Err("Live cosmetic recovery belongs to another game installation. Restore it before changing installations".into());
    }
    // The journal lives in this installation's Backups, so a different path means the
    // other OS wrote it (D:\... on Windows, /mnt/... on Linux). Its hooks hold that
    // OS's file paths, so they are rebuilt for this one.
    let other_os = saved.as_mut().is_some_and(|r| {
        let moved = r.cooked != cooked;
        r.cooked = cooked.to_path_buf();
        moved
    });
    let mut upgrade = install && saved.as_ref().is_some_and(|r| other_os || r.runtime_revision < runtime::REVISION || FORCE.load(Ordering::Acquire));
    // Older receipts could take another patch's reserved name as a size donor.
    let mut release = install && saved.as_ref().is_some_and(|r| r.names.iter()
        .any(|(_, before, after)| super::super::slot_ledger::is_hebnix_name(before) && after.starts_with("HbxLiveUnused")));
    if let Some(r) = saved.as_mut().filter(|_| !upgrade && !release) {
        let (wanted, other) = if install { ("enabled.upk", "disabled.upk") } else { ("disabled.upk", "enabled.upk") };
        if is_kept(&raw, wanted) { return reconcile_movies(r, install, owner); }
        // The fast path is valid only for this exact package, including other patches.
        if is_kept(&raw, other) {
            if let Ok(bytes) = fs::read(journal().join(wanted)) {
                allowed(owner)?;
                super::super::upk_history::replace(&live, &bytes)?;
                return reconcile_movies(r, install, owner);
            }
        }
    } else if !install { return Ok(()); }
    // Past every fast path: from here the package really is rewritten.
    progress(0.10, "reading game files");
    let mut package = UpkPackage::from_bytes(raw)?;
    let mut ledger = slot_ledger::open(cooked, &package)?;
    // Verifying or reinstalling the game leaves none of our edits behind. The old
    // journal then describes a package that no longer exists, so install afresh.
    if install && saved.as_ref().is_some_and(|r| untouched(&package, r) || stale_names(&package, r)) {
        saved = None;
        upgrade = false;
        release = false;
    }
    // The same after an update, when uninstalling: there are no hooks left to take out.
    if !install && !super::has_native_bridge(&package)
        && saved.as_ref().is_some_and(|r| untouched(&package, r) || stale_names(&package, r))
    {
        let mut r = saved.unwrap();
        // An update replaces the movies too. Restore only the ones still holding our export.
        let cooked_root = r.cooked.clone();
        r.attachments.retain(|a| {
            UpkPackage::load(&super::super::game_path::resolve(&cooked_root, &a.file))
                .and_then(|movie| payload(&movie, &a.path).map(|(_, bytes)| is_blob(bytes, &a.after)))
                .unwrap_or(false)
        });
        reconcile_movies(&mut r, false, owner)?;
        ledger.release_owner(slot_ledger::LIVE_COSMETICS);
        ledger.save(cooked)?;
        // Kept for inspection, but no longer the live journal.
        return fs::rename(receipt_path(), journal().join("transaction.old-build.json")).map_err(|e| e.to_string());
    }
    let previous_payloads: std::collections::HashMap<_, _> = runtime::TARGETS.iter().copied()
        .chain(super::game_mods::TARGETS.iter().copied())
        .chain(["GFxData_PRI_TA.UpdatePlayerName", "GFxData_PRI_TA.UpdatePRIData", "GFxData_PRI_TA.SetPlayerTitle", "PRI_TA.ShouldAnonymize"])
        .map(|path| Ok((path.to_owned(), payload(&package, path)?.1.to_vec())))
        .collect::<Result<_, String>>()?;
    progress(0.20, "preparing hooks");
    if saved.is_none() {
        // Never bake another program's live-control payload into our rollback.
        for path in runtime::TARGETS {
            let (_, bytes) = payload(&package, path)?;
            if bytes.windows(3).any(|w| w == b"S.C") || bytes.windows(16).any(|w| w == b"127.0.0.1:49320/") {
                return Err("Restore Shift's live patches before installing Hebnix live cosmetics".into());
            }
        }
        let mut names = runtime::prepare_names(&mut package, &mut ledger)?;
        let imports = runtime::prepare_imports(&mut package, &ledger)?;
        let (prepared, scoreboard, scoreboard_names) = super::super::profile_pictures::scoreboard::prepare_live(package)?;
        package = prepared;
        names.extend(scoreboard_names);
        let mods = super::game_mods::prepare(&mut package, &cooked.join("Backups"))?;
        let mut functions = runtime::generate_with_paths(&package, &cooked.parent().ok_or("Missing TAGame directory")?.join("HbxLiveCosmetics.ini"), &directory().join("runtime.ini"))?.into_iter().map(|(path, after)| {
            let before = payload(&package, &path)?.1.to_vec();
            Ok(Function { path, before, after, older: Vec::new() })
        }).collect::<Result<Vec<_>, String>>()?;
        functions.extend(scoreboard.into_iter().map(|(path, before, after)| Function { path, before, after, older: vec![] }));
        functions.extend(mods.into_iter().map(|(path, before, after)| Function { path, before, after, older: vec![] }));
        for f in &mut functions {
            if let Some(previous) = previous_payloads.get(&f.path).filter(|old| **old != f.before) { f.older.push(previous.clone()); }
        }
        let attachments = prepare_movies(cooked, &[])?;
        saved = Some(Receipt { version: 1, cooked: cooked.to_path_buf(), functions, names, imports, attachments, runtime_revision: runtime::REVISION });
    }
    progress(0.40, "applying hooks");
    let mut r = saved.unwrap();
    let mut changed = release && runtime::release_reserved_names(&mut package, &ledger, &mut r.names)?;
    // Another patch took one of our name slots while the hooks stayed in. The hooks
    // call names by slot index, so plan the names again and rebuild the hooks.
    if install && drop_moved_names(&mut r.names, &package.names) { upgrade = true; }
    if upgrade {
        for f in &r.functions {
            let (index, current) = payload(&package, &f.path)?;
            if current != f.before && current != f.after && !f.older.iter().any(|old| old == current) {
                return Err(format!("{} changed outside Hebnix. Live hook upgrade left the package untouched", f.path));
            }
            package.replace_export_payload(index, &f.before)?;
        }
    }
    if install {
        let mut names = Vec::new();
        for (index, before, after) in &r.names {
            match package.names.get(*index) {
                Some(current) if current == after => {},
                Some(current) if current == before => names.push((*index, after.clone())),
                _ => return Err("Live cosmetic name slots changed outside Hebnix. Recovery retained the journal".into()),
            }
        }
        if !names.is_empty() {
            // Only part of the journal may need re-applying, so the size can differ.
            if let Some(donor) = runtime::rename_balanced(&mut package, &ledger, &names)? { r.names.push(donor); }
            changed = true;
        }
        // Our hooks call LoadFileToString, but older journals left that slot to the
        // Workshop menu. After a verify nothing renames it and the game crashes at the menu.
        if !package.names.iter().any(|n| n == "LoadFileToString") {
            let index = package.names.iter().position(|n| n == "TransformedLeftX").ok_or("LoadFileToString slot is missing")?;
            package.rename_name(index, "LoadFileToString")?;
            changed = true;
        }
        for (slot, before, after) in &r.imports {
            let current = package.import_bytes(*slot)?;
            if current == *after { continue; }
            if current != *before { return Err("Native live cosmetic imports changed outside Hebnix".into()); }
            package.restore_import_bytes(*slot, after)?;
            changed = true;
        }
    }
    if upgrade {
        r.names.extend(runtime::prepare_names(&mut package, &mut ledger)?);
        r.imports.extend(runtime::prepare_imports(&mut package, &ledger)?);
        let (prepared, scoreboard, scoreboard_names) = super::super::profile_pictures::scoreboard::prepare_live(package)?;
        package = prepared;
        r.names.extend(scoreboard_names);
        let mods = super::game_mods::prepare(&mut package, &cooked.join("Backups"))?;
        let mut generated = runtime::generate_with_paths(&package, &cooked.parent().ok_or("Missing TAGame directory")?.join("HbxLiveCosmetics.ini"), &directory().join("runtime.ini"))?.into_iter().map(|(path, after)| {
            Ok((path.clone(), payload(&package, &path)?.1.to_vec(), after))
        }).collect::<Result<Vec<_>, String>>()?;
        generated.extend(scoreboard);
        generated.extend(mods);
        // a hook this build no longer makes goes back to the game's own code
        for f in r.functions.iter_mut().filter(|f| f.after != f.before && !generated.iter().any(|(path, ..)| *path == f.path)) {
            let before = f.before.clone();
            f.older.push(std::mem::replace(&mut f.after, before));
        }
        for (path, before, after) in generated {
            if let Some(f) = r.functions.iter_mut().find(|f| f.path == path) {
                if f.after != after { f.older.push(std::mem::replace(&mut f.after, after)); }
            } else {
                let older = previous_payloads.get(&path).filter(|old| **old != before).cloned().into_iter().collect();
                r.functions.push(Function { before, path, after, older });
            }
        }
        r.runtime_revision = runtime::REVISION;
        r.attachments = prepare_movies(cooked, &r.attachments)?;
        changed = true;
    }
    for f in &r.functions {
        let (index, current) = payload(&package, &f.path)?;
        let wanted = if install { &f.after } else { &f.before };
        if current == wanted { continue; }
        let other = if install { &f.before } else { &f.after };
        if current != other && !f.older.iter().any(|old| old == current) {
            return Err(format!("{} changed outside Hebnix's live cosmetics. Recovery retained the journal and left the package untouched", f.path));
        }
        package.replace_export_payload(index, wanted)?;
        changed = true;
    }
    if install {
        for f in r.functions.iter().filter(|f| f.after != f.before) { ledger.claim_export(&f.path, slot_ledger::LIVE_COSMETICS)?; }
    } else {
        ledger.release_owner(slot_ledger::LIVE_COSMETICS);
    }
    // Our names stay in the package after uninstalling, so they stay claimed.
    ledger.record_names(&package.names, slot_ledger::LIVE_COSMETICS, &r.names);
    if !changed {
        ledger.save(cooked)?;
        return reconcile_movies(&mut r, install, owner);
    }
    progress(0.55, "packing the game package");
    let bytes = package.repacked_fast()?;
    let staged = journal().join("staged.upk");
    super::super::upk_history::replace(&staged, &bytes)?;
    progress(0.70, "verifying");
    let check = UpkPackage::load(&staged)?;
    for f in &r.functions {
        if payload(&check, &f.path)?.1 != if install { &f.after[..] } else { &f.before[..] } { return Err("Staged live cosmetic verification failed".into()); }
    }
    drop(check); // Do not retain a second decompressed package while packing the restore variant.
    for f in &r.functions {
        let (index, _) = payload(&package, &f.path)?;
        package.replace_export_payload(index, if install { &f.before } else { &f.after })?;
    }
    progress(0.80, "saving a restore copy");
    let opposite = package.repacked_fast()?;
    let (disabled, enabled) = if install { (&opposite, &bytes) } else { (&bytes, &opposite) };
    // Both go before either is written, so a kept pair is never from two runs.
    let _ = fs::remove_file(journal().join("disabled.upk"));
    let _ = fs::remove_file(journal().join("enabled.upk"));
    save(&r)?; // Durable ownership before the only write to the live package.
    super::super::upk_history::replace(&journal().join("disabled.upk"), disabled)?;
    super::super::upk_history::replace(&journal().join("enabled.upk"), enabled)?;
    ledger.save(cooked)?;
    allowed(owner)?;
    progress(0.90, "writing the game package");
    super::super::upk_history::replace(&live, &bytes)?;
    let _ = fs::remove_file(staged);
    reconcile_movies(&mut r, install, owner)
}

fn reconcile_movies(r: &mut Receipt, install: bool, owner: u32) -> Result<(), String> {
    for index in 0..r.attachments.len() {
        allowed(owner)?;
        let mut a = r.attachments[index].clone();
        if !super::movies::FILES.iter().any(|(file, path)| *file == a.file && *path == a.path) { return Err("Unknown live movie recovery target".into()); }
        let live = super::super::game_path::resolve(&r.cooked, &a.file);
        let raw = fs::read(&live).map_err(|e| e.to_string())?;
        let variant = |on| format!("{}-{}.upk", a.file, if on { "enabled" } else { "disabled" });
        if is_kept(&raw, &variant(install)) { continue; }
        let cache = |on| journal().join(variant(on));
        if is_kept(&raw, &variant(!install)) {
            if let Ok(bytes) = fs::read(cache(install)) {
                allowed(owner)?;
                super::super::upk_history::replace(&live, &bytes)?;
                continue;
            }
        }
        // Titles and Rank display sit on top of both live movies. Edit the movie underneath
        // them and put them back. reconcile() already holds UI_PATCH_LOCK; locking it
        // again here deadlocked.
        let mut p = UpkPackage::from_bytes(raw.clone())?;
        let slot = payload(&p, &a.path)?.0;
        let layers = title_patcher::ui_layers(&r.cooked, &a.file, &p, slot)?;
        if let Some(bottom) = layers.last() { p.replace_export_payload(slot, &bottom.original)?; }
        let (slot, current) = payload(&p, &a.path)?;
        let wanted = if install { &a.after } else { &a.before };
        if is_blob(current, wanted) { continue; }
        let current = current.to_vec();
        let known = [&a.before, &a.after].into_iter().chain(&a.older).any(|id| is_blob(&current, id));
        if !known {
            let before = read_blob(&a.before)?;
            let after = read_blob(&a.after)?;
            let conflict = |error: String| format!("{} has conflicting movie edits: {error}. Recovery kept them untouched. With Rocket League closed, verify the game files in your launcher, then try again", a.file);
            let (rebased_before, rebased_after) = match super::movies::rebase_owned(&mut p, &a.file, &before, &after) {
                Ok(pair) => pair,
                Err(error) => {
                    if super::movies::holds_live_code(&p, &a.file)? { return Err(conflict(error)); }
                    // The journal's delta describes a movie that is gone, such as one with
                    // standalone Chat Paste that has since been reset to the game's own.
                    // There is nothing to take out, and installing starts from this movie.
                    if !install { continue; }
                    let (_, before, after) = super::movies::prepare(&r.cooked, &a.file, None).map_err(conflict)?;
                    (before, after)
                }
            };
            let mut known = vec![a.before.clone(), a.after.clone(), blob(&current)?];
            known.retain(|value| !a.older.contains(value));
            a.older.extend(known);
            a.before = blob(&rebased_before)?;
            a.after = blob(&rebased_after)?;
            drop_movie_cache(&a.file);
            r.attachments[index] = a.clone();
            // Commit provenance before touching the game. A failed/stopped
            // recovery can recognise the old export and resume this exact pair.
            save(r)?;
        }
        let wanted = if install { &a.after } else { &a.before };
        let desired = read_blob(wanted)?;
        p.replace_export_payload(slot, &desired)?;
        let pairs = title_patcher::reapply_layers(&mut p, &a.file, slot, &layers)?;
        let staged = pairs.first().map_or_else(|| desired.clone(), |(_, patched)| patched.clone());
        let bytes = p.repacked_fast()?;
        let check = UpkPackage::from_bytes(bytes.clone())?;
        if payload(&check, &a.path)?.1 != staged { return Err("Live movie staging verification failed".into()); }
        drop(check);
        // Cached whole-package variants would skip the layers' restore records.
        drop_movie_cache(&a.file);
        if layers.is_empty() {
            p.replace_export_payload(slot, &read_blob(if install { &a.before } else { &a.after })?)?;
            let opposite = p.repacked_fast()?;
            let (disabled, enabled) = if install { (&opposite, &bytes) } else { (&bytes, &opposite) };
            super::super::upk_history::replace(&cache(false), disabled)?;
            super::super::upk_history::replace(&cache(true), enabled)?;
        }
        save(r)?;
        allowed(owner)?;
        if fs::read(&live).map_err(|e| e.to_string())? != raw { return Err("A live movie package changed during staging".into()); }
        super::super::upk_history::replace(&live, &bytes)?;
        if !layers.is_empty() { title_patcher::sync_layers(&r.cooked, &a.file, slot, &layers, &pairs)?; }
    }
    Ok(())
}

#[cfg(test)]
mod build_tests {
    use super::*;

    /// Needs a stock install: set HEBNIX_TEST_COOKED to the CookedPCConsole folder.
    /// Runs the fresh-install build in memory and writes nothing to the game.
    #[test]
    fn builds_every_hook_for_an_installed_package() {
        let Ok(cooked) = std::env::var("HEBNIX_TEST_COOKED") else { return };
        let cooked = PathBuf::from(cooked);
        let scratch = std::env::temp_dir().join("hbx-live-build-test");
        let mut package = UpkPackage::load(&cooked.join("TAGame.upk")).unwrap();
        let mut ledger = slot_ledger::Ledger::default();
        runtime::prepare_names(&mut package, &mut ledger).unwrap();
        runtime::prepare_imports(&mut package, &ledger).unwrap();
        let (package_inner, scoreboard, _) = super::super::super::profile_pictures::scoreboard::prepare_live(package).unwrap();
        // Chat, nameplates and avatars show anonymous players through this one.
        assert!(scoreboard.iter().any(|(path, before, after)| path == "PRI_TA.ShouldAnonymize" && before != after), "no unanonymize hook");
        let mut package = package_inner;
        let mods = super::super::game_mods::prepare(&mut package, &scratch).unwrap();
        // it falls back quietly when the function's shape changes
        assert!(mods.iter().any(|(path, ..)| path == "GFxData_DevUtil_TA.Log"), "no Workshop request hook");
        let hooks = runtime::generate_with_paths(&package, &scratch.join("live.ini"), &scratch.join("runtime.ini")).unwrap();
        // A PlayerTick section that doesn't fit is dropped silently, so look for it.
        for path in ["PlayerController_TA.PlayerTick", "PlayerController_Menu_TA.PlayerTick", "UISavedValues_TA.Contains"] {
            assert!(hooks.iter().any(|(name, bytes)| name == path && bytes.windows(10).any(|w| w == b"HbxBag.run")), "no bagged suspension in {path}");
        }
        // The same for the parts a PlayerTick can leave out, and your car's copy in a goal replay.
        let has = |path: &str, part: &str| hooks.iter().any(|(name, bytes)| name == path && bytes.windows(part.len()).any(|w| w == part.as_bytes()));
        for part in ["HbxAnimationNext.", "HbxParticleColoursApplied.", "HbxReplay.car"] { assert!(has("PlayerController_TA.PlayerTick", part), "no {part} in a match"); }
        assert!(has("UISavedValues_TA.Clear", "HbxReplay.pass") && has("CarMeshComponentBase_TA.GetPhysicsAsset", "HbxReplay.frame"), "no replay pass");
        // Server picks: set from the garage, read by its movie, used when the loadout is sent.
        for path in ["GFxData_Garage_TA.EquipProduct", "GFxShell_TA.GetKeyForAction"] { assert!(has(path, "HebnixPick."), "no server pick in {path}"); }
        assert!(has("GFxData_Garage_TA.EquipProduct", "HebnixPickExplained"), "nothing explains server picks");
        assert!(has("PRI_TA.ReplicateLoadoutToServer", "HebnixPickItem."), "the server pick is never sent");
        let equip = &hooks.iter().find(|(name, _)| name == "GFxData_Garage_TA.EquipProduct").unwrap().1;
        assert_eq!(equip[48..50], [0x0b, 0x07], "the optional EquipAction's value must come first");
        // Spawned items show in matches through this one.
        assert!(hooks.iter().any(|(name, bytes)| name == "PRI_TA.ValidateReplicatedLoadout" && bytes.windows(12).any(|w| w == b"retained.ini")), "no replicated loadout hook");
        // Folder paths are written into the hooks, so a long one must still fit.
        // This is about the length of a data folder under a long Windows user name, and then some.
        let long = PathBuf::from(format!("/{}", "d".repeat(119)));
        runtime::generate_with_paths(&package, &long.join("live.ini"), &long.join("runtime.ini")).unwrap();
    }
    /// An update over hooks that are already in, without writing anything: set HEBNIX_TEST_UPGRADE
    /// to a folder with copies of the patched TAGame.upk and of its journal's transaction.json.
    #[test]
    fn upgrades_an_installed_package() {
        let Ok(folder) = std::env::var("HEBNIX_TEST_UPGRADE") else { return };
        let folder = PathBuf::from(folder);
        let r: Receipt = serde_json::from_slice(&fs::read(folder.join("transaction.json")).unwrap()).unwrap();
        let mut package = UpkPackage::load(&folder.join("TAGame.upk")).unwrap();
        for f in &r.functions {
            let (index, current) = payload(&package, &f.path).unwrap();
            assert!(current == f.before || current == f.after || f.older.iter().any(|old| old == current), "{} is not ours", f.path);
            package.replace_export_payload(index, &f.before).unwrap();
        }
        let mut ledger = slot_ledger::Ledger::default();
        runtime::prepare_names(&mut package, &mut ledger).unwrap();
        runtime::prepare_imports(&mut package, &ledger).unwrap();
        let (mut package, scoreboard, _) = super::super::super::profile_pictures::scoreboard::prepare_live(package).unwrap();
        let mods = super::super::game_mods::prepare(&mut package, &std::env::temp_dir().join("hbx-live-build-test")).unwrap();
        let settings = r.cooked.parent().unwrap().join("HbxLiveCosmetics.ini");
        let mut hooks = runtime::generate_with_paths(&package, &settings, &directory().join("runtime.ini")).unwrap();
        hooks.extend(scoreboard.into_iter().chain(mods).map(|(path, _, after)| (path, after)));
        for (path, bytes) in &hooks {
            if r.functions.iter().any(|f| f.path == *path && f.after != *bytes) { println!("changes {path}"); }
            let index = payload(&package, path).unwrap().0;
            package.replace_export_payload(index, bytes).unwrap();
        }
        let packed = UpkPackage::from_bytes(package.repacked_fast().unwrap()).unwrap();
        for (path, bytes) in &hooks { assert_eq!(payload(&packed, path).unwrap().1, &bytes[..], "{path}"); }
    }
    #[test]
    fn builds_both_movies_for_an_installed_package() {
        let Ok(cooked) = std::env::var("HEBNIX_TEST_COOKED") else { return };
        let cooked = PathBuf::from(cooked);
        for file in ["GFX_WinnerMenu_SF.upk", "GFX_Hud_SF.upk"] {
            if let Err(error) = super::super::movies::prepare(&cooked, file, None) {
                panic!("{file}: {error}");
            }
        }
    }
}
