//! Autofill for the console: whole command lines that continue what is typed, in any case.

use crate::plugins::manager::PluginManager;
use crate::swapper::{SwapCategory, SwapperState};

const MAX: usize = 8;

/// A trailing space means the command takes something after it.
const COMMANDS: [&str; 10] = ["help", "info", "logs", "server", "webview", "clear", "plugins list", "plugin ", "cvar ", "quit"];
/// Not in Hebnix Lite.
const PATCH_COMMANDS: [&str; 8] = ["repatch", "find ", "spawn ", "swap ", "swaps", "unswap ", "account", "open "];

fn starts_with(text: &str, typed: &str) -> bool {
    text.to_lowercase().starts_with(&typed.to_lowercase())
}

/// The options that continue `typed`, each put after `head`.
fn pick<T: AsRef<str>>(head: &str, typed: &str, options: impl IntoIterator<Item = T>) -> Vec<String> {
    options
        .into_iter()
        .filter(|option| starts_with(option.as_ref(), typed))
        .map(|option| format!("{head}{}", option.as_ref()))
        .collect()
}

/// Items whose name holds `typed`, names starting with it first.
fn items(swapper: &SwapperState, category: Option<SwapCategory>, typed: &str) -> Vec<String> {
    let mut names: Vec<_> = swapper.console_find(category, typed).into_iter().map(|found| found.2).collect();
    names.sort_by_key(|name| !starts_with(name, typed.trim()));
    names
}

fn categories() -> impl Iterator<Item = String> {
    SwapCategory::ALL.into_iter().map(|category| format!("{} ", category.slug()))
}

pub(super) fn complete(input: &str, plugins: &PluginManager, swapper: &SwapperState, lite: bool) -> Vec<String> {
    let input = input.trim_start();
    if input.is_empty() {
        return Vec::new();
    }
    let mut found = match input.split_once(char::is_whitespace) {
        None => {
            let patching: &[&str] = if lite { &[] } else { &PATCH_COMMANDS };
            pick("", input, COMMANDS.iter().chain(&["restart"]).chain(patching))
        }
        Some((command, rest)) => {
            let command = command.to_lowercase();
            if lite && PATCH_COMMANDS.iter().any(|name| name.trim_end() == command) {
                return Vec::new();
            }
            arguments(&command, rest.trim_start(), plugins, swapper)
        }
    };
    let mut seen = std::collections::HashSet::new();
    found.retain(|line| !line.eq_ignore_ascii_case(input) && seen.insert(line.clone()));
    found.truncate(MAX);
    found
}

fn arguments(command: &str, rest: &str, plugins: &PluginManager, swapper: &SwapperState) -> Vec<String> {
    let head = format!("{command} ");
    let next = rest.split_once(char::is_whitespace);
    match command {
        "server" => pick(&head, rest, ["name", "ip", "region", "playlist"]),
        "plugins" => pick(&head, rest, ["list"]),
        "repatch" | "unswap" => pick(&head, rest, ["all"]),
        "open" => pick(&head, rest, ["game", "config", "plugins", "logs"]),
        "cvar" => pick(&head, rest, plugins.cvar_names()),
        "plugin" => {
            let Some((action, name)) = next else {
                return pick(&head, rest, ["load ", "reload ", "unload "]);
            };
            let action = action.to_lowercase();
            if !matches!(action.as_str(), "load" | "reload" | "unload") {
                return Vec::new();
            }
            let names = plugins.plugins.iter().filter(|plugin| plugin.enabled != (action == "load"));
            pick(&format!("{head}{action} "), name.trim_start(), names.map(|plugin| plugin.display_name().to_string()))
        }
        "find" => {
            if let Some((category, name)) = next.and_then(|(slug, name)| Some((SwapCategory::from_slug(slug)?, name))) {
                let head = format!("{head}{} ", category.slug());
                return items(swapper, Some(category), name).into_iter().map(|name| head.clone() + &name).collect();
            }
            let mut found = pick(&head, rest, categories());
            found.extend(items(swapper, None, rest).into_iter().map(|name| head.clone() + &name));
            found
        }
        "swap" => {
            let Some((slug, names)) = next else { return pick(&head, rest, categories()) };
            let Some(category) = SwapCategory::from_slug(slug) else { return Vec::new() };
            let head = format!("{head}{} ", category.slug());
            match names.split_once('>') {
                None => items(swapper, Some(category), names).into_iter().map(|name| format!("{head}{name} > ")).collect(),
                Some((source, target)) => {
                    let head = format!("{head}{} > ", source.trim());
                    items(swapper, Some(category), target).into_iter().map(|name| head.clone() + &name).collect()
                }
            }
        }
        // spawn <product id> <paint> <rarity>
        "spawn" => {
            let Some((product, more)) = next else { return Vec::new() };
            let Some((paint, rarity)) = more.trim_start().split_once(char::is_whitespace) else { return Vec::new() };
            pick(&format!("{head}{product} {paint} "), rarity.trim_start(), crate::item_cleanup::QUALITIES.map(|(_, name)| name))
        }
        _ => Vec::new(),
    }
}
