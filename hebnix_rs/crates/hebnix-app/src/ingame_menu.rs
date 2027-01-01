//! The Hebnix Settings tab in the game's Settings, from the `hebnix-menu` dev patch. Hebnix
//! writes the tab's rows to HbxMenu.txt and reads what the player changed from HbxMenuAct.txt.
//! The patch names both `..\..\TAGame\...`, which the game's LoadFileToString resolves in
//! the install (beside CookedPCConsole) and its SaveStringToFile in Documents\My Games.
//! The tab re-reads the rows every 300 ms and redraws when the `rev` line changes.
//!
//! After a `rev|<n>|<page>` line, each row is `<kind>|<id>|<label>|<description>|<value>|<extra>...`:
//! - `b` a button, `h` a row that can't be pressed (empty id)
//! - `c` a game tickbox, value 1 or 0
//! - `s` a game slider, extra min|max|step|decimals
//! - `d` a game dropdown, value the picked index, extra the options
//! - `t` a text field, typed through the game's text entry; `p` the same, hidden
//!
//! The game saves `<id>` for a button and `<id>|<value>` for the rest. A new page scrolls the
//! tab back to the top; a page with the same rows only gets its values updated.
use crate::config::Config;
use crate::patcher::{forfeit_command, freeplay_checkpoint, instant_suite};
use crate::plugins::manager::PluginManager;
use eframe::egui;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const MENU_FILE: &str = "HbxMenu.txt";
const ACTION_FILE: &str = "HbxMenuAct.txt";
/// how often a page's rows are rebuilt when nothing was pressed (plugin settings can
/// change on their own)
const REFRESH: Duration = Duration::from_millis(250);
/// what a colour setting offers, as the tab has no picker
const PALETTE: [(&str, &str); 9] = [
    ("White", "#ffffff"), ("Red", "#ff4040"), ("Orange", "#ffa500"), ("Yellow", "#ffd23a"), ("Green", "#3ec45a"),
    ("Cyan", "#3dd6e0"), ("Blue", "#3d7be0"), ("Purple", "#b05ce0"), ("Black", "#000000"),
];
/// a controller button for none, then the buttons a binding can use
const NO_BUTTON: &str = "None";

/// where the game saves the press
fn dir() -> Option<PathBuf> {
    // shortcut: Windows Documents only, like chat_test::poll_click
    Some(hebnix_sdk::utils::paths::documents_dir()?.join("My Games/Rocket League/TAGame"))
}

#[derive(Clone, PartialEq, Default)]
enum Page {
    #[default]
    Home,
    Plugins,
    Plugin(String),
    Checkpoint,
}

impl Page {
    fn key(&self) -> String {
        match self {
            Page::Home => "home".into(),
            Page::Plugins => "plugins".into(),
            Page::Plugin(slug) => format!("plugin:{}", clean(slug, 64)),
            Page::Checkpoint => "checkpoint".into(),
        }
    }
}

struct Row {
    kind: char,
    id: String,
    label: String,
    desc: String,
    value: String,
    extra: Vec<String>,
}

impl Row {
    fn line(&self) -> String {
        let mut fields = vec![self.kind.to_string(), self.id.clone(), clean(&self.label, 80), clean(&self.desc, 200), clean(&self.value, 200)];
        fields.extend(self.extra.iter().map(|option| clean(option, 80)));
        fields.join("|")
    }
}

fn button(id: impl Into<String>, label: impl Into<String>, desc: impl Into<String>) -> Row {
    Row { kind: 'b', id: id.into(), label: label.into(), desc: desc.into(), value: String::new(), extra: Vec::new() }
}

fn text(label: impl Into<String>) -> Row {
    Row { kind: 'h', ..button("", label, "") }
}

fn tickbox(id: impl Into<String>, label: impl Into<String>, desc: impl Into<String>, on: bool) -> Row {
    Row { kind: 'c', value: if on { "1" } else { "0" }.into(), ..button(id, label, desc) }
}

/// `at` is the picked option, None for none of them
fn dropdown(id: impl Into<String>, label: impl Into<String>, desc: impl Into<String>, options: Vec<String>, at: Option<usize>) -> Row {
    Row { kind: 'd', value: at.map_or("-1".into(), |at| at.to_string()), extra: options, ..button(id, label, desc) }
}

fn slider(id: impl Into<String>, label: impl Into<String>, desc: impl Into<String>, value: f64, min: f64, max: f64) -> Row {
    let range = max - min;
    let decimals = if range >= 100.0 { 0 } else if range >= 10.0 { 1 } else { 2 };
    let step = (range / 100.0).max(10f64.powi(-decimals));
    let extra = vec![number(min), number(max), number(step), decimals.to_string()];
    Row { kind: 's', value: number(value), extra, ..button(id, label, desc) }
}

/// one field of a line: no separators or line breaks, and not too long for a control
fn clean(text: &str, max: usize) -> String {
    let text: String = text.chars().map(|c| if c == '|' || c.is_control() { ' ' } else { c }).collect();
    text.trim().chars().take(max).collect()
}

/// The menu's state between ticks.
#[derive(Default)]
pub struct Menu {
    page: Page,
    rev: u64,
    written: String,
    built: Option<Instant>,
    /// the ids of the rows last written, with their kind; nothing else is accepted from the game
    ids: HashMap<String, char>,
    /// the plugin settings widgets last captured, by id
    widgets: HashMap<String, Value>,
    /// open `ui.collapsing` sections of the plugin page
    expanded: HashSet<String>,
}

/// The watcher saw a press the menu has not read yet.
static SAVED: AtomicBool = AtomicBool::new(false);

/// Wake the app when the game saves a press, so it's answered while Hebnix is hidden.
pub fn watch(ctx: &egui::Context) {
    static STARTED: std::sync::Once = std::sync::Once::new();
    let ctx = ctx.clone();
    STARTED.call_once(move || {
        std::thread::spawn(move || {
            let mut file = None;
            loop {
                std::thread::sleep(Duration::from_millis(100));
                if file.is_none() {
                    file = dir().map(|dir| dir.join(ACTION_FILE));
                }
                if file.as_ref().is_some_and(|file| file.is_file()) {
                    SAVED.store(true, Ordering::Release);
                    ctx.request_repaint();
                }
            }
        });
    });
}

/// What the game saved, once: `<id>` or `<id>|<value>`. SaveStringToFile may write ANSI or UTF-16.
fn take_action() -> Option<String> {
    if !SAVED.swap(false, Ordering::AcqRel) {
        return None;
    }
    let file = dir()?.join(ACTION_FILE);
    let bytes = std::fs::read(&file).ok()?;
    let _ = std::fs::remove_file(&file);
    let text = match bytes.strip_prefix(&[0xff, 0xfe]) {
        Some(wide) => String::from_utf16_lossy(&wide.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()),
        None => String::from_utf8_lossy(&bytes).into_owned(),
    };
    Some(text.trim_matches(['\r', '\n', '\0']).to_owned()).filter(|action| !action.is_empty())
}

/// UTF-16 with a BOM, which the game's LoadFileToString reads; written aside and renamed in.
fn write_menu(cooked: &Path, text: &str) -> Result<(), String> {
    let dir = cooked.parent().ok_or("Invalid game directory")?;
    let mut bytes = vec![0xff, 0xfe];
    bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    let temp = dir.join(format!("{MENU_FILE}.tmp"));
    std::fs::write(&temp, bytes).map_err(|e| e.to_string())?;
    std::fs::rename(&temp, dir.join(MENU_FILE)).map_err(|e| {
        let _ = std::fs::remove_file(&temp);
        e.to_string()
    })
}

fn instant_modes() -> Vec<&'static str> {
    std::iter::once(instant_suite::DEFAULT_MODE).chain(instant_suite::MODES).collect()
}

/// Put game mod settings the game reads live into its settings file, as the Match Tools page does.
fn sync_live(config: &Config, cooked: &Path) {
    if crate::patcher::live_cosmetics::managed() {
        if let Err(error) = crate::patcher::live_cosmetics::sync_game_options(cooked, &config.game_mods) {
            tracing::warn!("in-game menu: {error}");
        }
    }
}

/// a number as a short label: whole numbers bare, others to two places
fn number(value: f64) -> String {
    if value.fract() == 0.0 { format!("{value}") } else { format!("{value:.2}").trim_end_matches('0').trim_end_matches('.').to_owned() }
}

fn index(value: Option<&str>) -> Option<usize> {
    value?.parse().ok()
}

fn ticked(value: Option<&str>) -> Option<bool> {
    match value? { "1" => Some(true), "0" => Some(false), _ => None }
}

/// A colour setting's dropdown: the palette, after the current colour when it isn't in it.
fn colours(current: &str) -> (Vec<String>, Vec<Option<&'static str>>) {
    let current = current.to_ascii_lowercase();
    let mut labels: Vec<String> = PALETTE.iter().map(|(name, _)| name.to_string()).collect();
    let mut values: Vec<Option<&str>> = PALETTE.iter().map(|(_, hex)| Some(*hex)).collect();
    if !PALETTE.iter().any(|(_, hex)| current.starts_with(hex)) {
        labels.insert(0, format!("Custom ({current})"));
        values.insert(0, None);
    }
    (labels, values)
}

/// What the game's control sent, as the value the plugin widget takes.
fn widget_value(widget: &Value, value: Option<&str>) -> Option<Value> {
    match widget["type"].as_str()? {
        "checkbox" => ticked(value).map(Value::from),
        "button" => Some(json!(true)),
        "keybind" => Some(json!("bind")),
        "select" => widget["options"].as_array()?.get(index(value)?).cloned(),
        "slider" => {
            let (min, max) = (widget["min"].as_f64()?, widget["max"].as_f64()?);
            let number = value?.parse::<f64>().ok().filter(|n| n.is_finite())?;
            Some(json!(number.clamp(min, max)))
        }
        "color" => {
            let (_, values) = colours(widget["value"].as_str().unwrap_or_default());
            values.get(index(value)?).copied().flatten().map(Value::from)
        }
        "text" | "password" => Some(json!(value?.chars().take(512).collect::<String>())),
        _ => None,
    }
}

/// A captured widget as rows, its children after it.
fn widget_rows(widget: &Value, rows: &mut Vec<Row>, widgets: &mut HashMap<String, Value>) {
    let id = widget["id"].as_str().unwrap_or_default();
    let label = widget["label"].as_str().unwrap_or_default();
    let value = &widget["value"];
    let key = format!("w:{id}");
    let row = match widget["type"].as_str().unwrap_or_default() {
        "checkbox" => Some(tickbox(key, label, "", value.as_bool() == Some(true))),
        "select" => {
            let options = widget["options"].as_array().cloned().unwrap_or_default();
            let at = options.iter().position(|option| option == value);
            let labels = options.iter().map(|option| option.as_str().map_or_else(|| option.to_string(), str::to_owned)).collect();
            Some(dropdown(key, label, "", labels, at))
        }
        "slider" => {
            let (min, max) = (widget["min"].as_f64().unwrap_or(0.0), widget["max"].as_f64().unwrap_or(1.0));
            Some(slider(key, label, "", value.as_f64().unwrap_or(min), min, max))
        }
        "color" => {
            let current = value.as_str().unwrap_or_default();
            let (labels, values) = colours(current);
            let at = values.iter().position(|hex| hex.is_none_or(|hex| current.to_ascii_lowercase().starts_with(hex)));
            Some(dropdown(key, label, "", labels, at))
        }
        "button" => Some(button(key, label, "")),
        "keybind" => {
            let shown = if widget["waiting"].as_bool() == Some(true) { "PRESS A KEY...".to_owned() } else {
                Some(value.as_str().unwrap_or_default()).filter(|bind| !bind.is_empty()).map_or("NONE".into(), str::to_uppercase)
            };
            Some(button(key, format!("{label}: {shown}"), "Press, then press the key or button to use. Esc cancels."))
        }
        "collapsing" => {
            let open = widget["open"].as_bool() == Some(true);
            Some(button(key, format!("{} {label}", if open { "-" } else { "+" }), "Press to show or hide."))
        }
        "text" => Some(Row { kind: 't', value: value.as_str().unwrap_or_default().to_owned(), ..button(key, label, "Press to type.") }),
        // the value is the secret itself, so it never goes in the file
        "password" => Some(Row { kind: 'p', ..button(key, label, "Press to type.") }),
        "heading" => Some(text(label.to_uppercase())),
        "label" | "colored_label" | "readonly" if !label.trim().is_empty() => Some(text(label)),
        _ => None,
    };
    if let Some(row) = row {
        if row.kind != 'h' {
            widgets.insert(id.to_owned(), widget.clone());
        }
        rows.push(row);
    }
    for child in widget["children"].as_array().into_iter().flatten() {
        widget_rows(child, rows, widgets);
    }
}

pub struct Context<'a> {
    pub ctx: &'a egui::Context,
    pub plugins: &'a mut PluginManager,
    pub config: &'a mut Config,
    pub instant_suite: &'a mut instant_suite::State,
}

impl Menu {
    /// Answer a press and rewrite the rows when they changed. Returns whether `config`
    /// changed, which the caller saves.
    pub fn tick(&mut self, app: Context, cooked: &Path) -> bool {
        let mut changed = false;
        let action = take_action().and_then(|action| {
            let (id, value) = match action.split_once('|') {
                Some((id, value)) => (id.to_owned(), Some(value.to_owned())),
                None => (action, None),
            };
            // a button sends no value, every other row does
            let kind = *self.ids.get(&id)?;
            ((kind == 'b') == value.is_none()).then_some((id, value))
        });
        if action.is_none() && self.built.is_some_and(|at| at.elapsed() < REFRESH) {
            return false;
        }
        if !hebnix_sdk::process::is_rocket_league_running() {
            // the next game start writes the rows again
            (self.built, self.written) = (Some(Instant::now()), String::new());
            return false;
        }
        let Context { ctx, plugins, config, instant_suite } = app;
        if let Some((id, value)) = action {
            changed = self.press(&id, value.as_deref(), ctx, plugins, config, instant_suite, cooked);
        }
        // a checkpoint key pressed after its row started the wait
        if let Some((id, kind, key)) = forfeit_command::capture_take(|id| id.starts_with("freeplay-checkpoint.")) {
            let action = id.trim_start_matches("freeplay-checkpoint.");
            let kind = match kind { forfeit_command::Capture::Key => "key", forfeit_command::Capture::Pad => "pad" };
            if freeplay_checkpoint::set_binding(&mut config.game_mods, action, kind, &key) {
                sync_live(config, cooked);
                changed = true;
            }
        }
        let rows = self.rows(ctx, plugins, config, instant_suite, cooked);
        self.built = Some(Instant::now());
        self.ids = rows.iter().filter(|r| !r.id.is_empty()).map(|r| (r.id.clone(), r.kind)).collect();
        let body: String = std::iter::once(format!("{}\n", self.page.key()))
            .chain(rows.iter().map(|r| r.line() + "\n")).collect();
        if body != self.written {
            self.rev += 1;
            if let Err(error) = write_menu(cooked, &format!("rev|{}|{body}", self.rev)) {
                tracing::warn!("in-game menu: {error}");
            }
            self.written = body;
        }
        changed
    }

    #[allow(clippy::too_many_arguments)]
    fn press(&mut self, id: &str, value: Option<&str>, ctx: &egui::Context, plugins: &mut PluginManager, config: &mut Config, instant_suite: &mut instant_suite::State, cooked: &Path) -> bool {
        let (head, rest) = id.split_once(':').unwrap_or((id, ""));
        match head {
            "home" => self.page = Page::Home,
            "plugins" => self.page = Page::Plugins,
            "record" => {
                let Some(on) = ticked(value) else { return false };
                config.game_mods.record_inputs = on;
                return true;
            }
            "checkpoint" => self.page = Page::Checkpoint,
            "plugin" => {
                self.page = Page::Plugin(rest.to_owned());
                self.expanded.clear();
            }
            "toggle" => {
                let Some(on) = ticked(value) else { return false };
                if !plugins.plugins.iter().any(|p| p.slug == rest && p.load_error.is_none()) { return false; }
                plugins.set_enabled(rest, on, config);
                return true;
            }
            "instant" => {
                let (key, value) = match rest {
                    "mode" => {
                        let Some(mode) = index(value).and_then(|at| instant_modes().get(at).copied()) else { return false };
                        ("mode", json!(mode))
                    }
                    "map" => {
                        let maps = instant_suite.web_snapshot(cooked, &config.game_mods);
                        let Some(path) = index(value).and_then(|at| maps["maps"]["items"].get(at)).map(|item| item[0].clone()) else { return false };
                        ("map", path)
                    }
                    "private" | "tournaments" => {
                        let Some(on) = ticked(value) else { return false };
                        (rest, json!(on))
                    }
                    "reload" => ("reload", Value::Null),
                    _ => return false,
                };
                if !instant_suite.web_option(key, &value, &mut config.game_mods) { return false; }
                sync_live(config, cooked);
                return true;
            }
            "cp" => {
                let cfg = &mut config.game_mods;
                let changed = match rest.split_once(':').unwrap_or((rest, "")) {
                    ("mode", _) => index(value).and_then(|at| ["hold", "press"].get(at))
                        .is_some_and(|mode| freeplay_checkpoint::set_rewind_option(cfg, "mode", &json!(mode))),
                    ("hold", _) => value.and_then(|v| v.parse::<f64>().ok())
                        .is_some_and(|seconds| freeplay_checkpoint::set_rewind_option(cfg, "hold", &json!((seconds * 100.0).round() / 100.0))),
                    ("key", action) => {
                        forfeit_command::web_capture_start(&format!("freeplay-checkpoint.{action}"), forfeit_command::Capture::Key, ctx);
                        false
                    }
                    ("pad", action) => index(value).and_then(|at| pad_choices().nth(at))
                        .is_some_and(|pad| freeplay_checkpoint::set_binding(cfg, action, "pad", if pad == NO_BUTTON { "" } else { pad })),
                    _ => false,
                };
                if changed { sync_live(config, cooked); }
                return changed;
            }
            "w" => {
                let Page::Plugin(slug) = &self.page else { return false };
                let Some(data) = self.widgets.get(rest) else { return false };
                if data["type"] == "collapsing" {
                    if !self.expanded.remove(rest) {
                        self.expanded.insert(rest.to_owned());
                    }
                    return false;
                }
                let Some(value) = widget_value(data, value) else { return false };
                if let Err(error) = plugins.web_settings(slug, ctx, Some((rest.to_owned(), value)), self.expanded.clone()) {
                    tracing::warn!("in-game menu: {error}");
                }
            }
            _ => {}
        }
        false
    }

    fn rows(&mut self, ctx: &egui::Context, plugins: &PluginManager, config: &Config, instant_suite: &mut instant_suite::State, cooked: &Path) -> Vec<Row> {
        use crate::i18n::t;
        let mut rows = Vec::new();
        self.widgets.clear();
        match self.page.clone() {
            Page::Home => {
                rows.push(button("plugins", "PLUGINS", "Turn plugins on and off, and change their settings."));
                rows.push(button("checkpoint", "FREEPLAY CHECKPOINT", "Rewind and checkpoint keys and buttons."));
                let cfg = &config.game_mods;
                let modes = instant_modes();
                rows.push(dropdown("instant:mode", t("game-mod-instant-suite"), "What happens when a match ends.",
                    modes.iter().map(|mode| t(&format!("game-mod-instant-suite-mode-{mode}"))).collect(),
                    Some(modes.iter().position(|mode| *mode == cfg.instant_suite_mode).unwrap_or(0))));
                if cfg.instant_suite_mode == "workshop" {
                    let maps = instant_suite.web_snapshot(cooked, &config.game_mods);
                    let items = maps["maps"]["items"].as_array().cloned().unwrap_or_default();
                    if maps["maps"]["enabled"] == false {
                        rows.push(text(t("game-mod-instant-suite-needs-menu")));
                    }
                    rows.push(dropdown("instant:map", t("game-mod-instant-suite-map"), "The map Instant Suite loads after a match.",
                        items.iter().map(|item| item[1].as_str().unwrap_or_default().to_owned()).collect(),
                        items.iter().position(|item| item[0] == maps["map"])));
                    rows.push(button("instant:reload", "RELOAD WORKSHOP MAPS", "Read the Workshop folder again."));
                }
                rows.push(tickbox("instant:private", t("game-mod-instant-suite-private"), "", cfg.instant_suite_private));
                rows.push(tickbox("instant:tournaments", t("game-mod-instant-suite-tournaments"), "", cfg.instant_suite_tournaments));
                rows.push(tickbox("record", "RECORD MY INPUTS", "Save your car inputs in each match, so replays of it show them.", cfg.record_inputs));
            }
            Page::Checkpoint => {
                rows.push(button("home", "< BACK", ""));
                rows.push(text(t("game-mod-freeplay-checkpoint").to_uppercase()));
                if !freeplay_checkpoint::enabled(cooked) {
                    rows.push(text("Not installed. Turn it on in Hebnix with Rocket League closed."));
                } else if !config.settings.live_cosmetics_enabled {
                    rows.push(text(t("game-mod-freeplay-checkpoint-needs-live")));
                } else {
                    let cfg = &config.game_mods;
                    rows.push(dropdown("cp:mode", t("game-mod-freeplay-checkpoint-mode"), "",
                        vec![t("game-mod-freeplay-checkpoint-mode-hold"), t("game-mod-freeplay-checkpoint-mode-press")],
                        Some(usize::from(cfg.checkpoint_rewind_press))));
                    if !cfg.checkpoint_rewind_press {
                        let range = freeplay_checkpoint::HOLD_RANGE;
                        let hold = cfg.checkpoint_hold_seconds.clamp(*range.start(), *range.end());
                        rows.push(slider("cp:hold", t("game-mod-freeplay-checkpoint-hold"), "Seconds Rewind must be held.",
                            f64::from(hold), f64::from(*range.start()), f64::from(*range.end())));
                    }
                    let waiting = forfeit_command::capture_waiting();
                    let refused = forfeit_command::refused_key();
                    for (action, key, pad) in freeplay_checkpoint::bindings(cfg) {
                        let name = t(&format!("game-mod-freeplay-checkpoint-{action}"));
                        // a key is set by pressing it: this row starts the wait
                        let picker = format!("freeplay-checkpoint.{action}");
                        let label = if waiting.as_ref().is_some_and(|(id, kind)| *id == picker && *kind == forfeit_command::Capture::Key) {
                            format!("{name} KEY: PRESS A KEY...")
                        } else {
                            format!("{name} KEY: {}", key.to_uppercase())
                        };
                        let desc = if refused.as_deref() == Some(picker.as_str()) {
                            "That key can't be used here, or none was pressed. Press to try again."
                        } else {
                            "Press, then press the key to use. Esc cancels."
                        };
                        rows.push(button(format!("cp:key:{action}"), label, desc));
                        let pad = if pad.is_empty() { NO_BUTTON } else { pad };
                        rows.push(dropdown(format!("cp:pad:{action}"), format!("{name} BUTTON"), "",
                            pad_choices().map(str::to_owned).collect(), pad_choices().position(|choice| choice == pad)));
                    }
                }
            }
            Page::Plugins => {
                rows.push(button("home", "< BACK", ""));
                for plugin in plugins.plugins_by_name() {
                    let name = plugin.display_name();
                    let about = format!("{} by {}.", plugin.manifest.version, plugin.manifest.author);
                    if plugin.load_error.is_some() {
                        rows.push(text(format!("{name}: ERROR")));
                        continue;
                    }
                    rows.push(tickbox(format!("toggle:{}", plugin.slug), name, about, plugin.enabled));
                    if plugin.enabled && plugin.has_settings() {
                        rows.push(button(format!("plugin:{}", plugin.slug), format!("{name} SETTINGS"), ""));
                    }
                }
            }
            Page::Plugin(slug) => {
                rows.push(button("plugins", "< BACK", ""));
                let name = plugins.plugins.iter().find(|p| p.slug == slug).map(|p| p.display_name().to_owned());
                rows.push(text(name.unwrap_or_else(|| slug.clone()).to_uppercase()));
                match plugins.web_settings(&slug, ctx, None, self.expanded.clone()) {
                    Ok(frame) => {
                        for widget in &frame.widgets {
                            widget_rows(widget, &mut rows, &mut self.widgets);
                        }
                    }
                    Err(error) => rows.push(text(error)),
                }
            }
        }
        rows
    }
}

fn pad_choices() -> impl Iterator<Item = &'static str> {
    std::iter::once(NO_BUTTON).chain(crate::patcher::forfeit_command::PAD_BUTTONS.iter().map(|(name, _)| *name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_from_controls() {
        assert_eq!(widget_value(&json!({"type": "checkbox"}), Some("0")), Some(json!(false)));
        assert_eq!(widget_value(&json!({"type": "select", "options": ["a", "b"]}), Some("1")), Some(json!("b")));
        assert_eq!(widget_value(&json!({"type": "select", "options": ["a"]}), Some("3")), None);
        assert_eq!(widget_value(&json!({"type": "slider", "min": 0.5, "max": 3.0}), Some("9")), Some(json!(3.0)));
        assert_eq!(widget_value(&json!({"type": "color", "value": "#123456ff"}), Some("0")), None);
        assert_eq!(widget_value(&json!({"type": "color", "value": "#123456ff"}), Some("2")), Some(json!("#ff4040")));
        assert_eq!(widget_value(&json!({"type": "label"}), Some("1")), None);
    }

    #[test]
    fn rows_stay_one_line() {
        assert_eq!(clean("a|b\nc", 80), "a b c");
        assert_eq!(clean("abcdef", 3), "abc");
        let row = dropdown("d", "x|y", "", vec!["a|b".into()], None);
        assert_eq!(row.line(), "d|d|x y||-1|a b");
    }
}
