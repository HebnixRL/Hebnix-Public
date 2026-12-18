//! Hebnix ships as one program with two editions. Full is the whole suite; Lite is
//! plugins and live match data only, and never patches the game. The choice lives
//! in `config.toml` (`settings.edition`) and this module mirrors it in a global so
//! code far from the config (navigation, plugins, console) can ask without
//! threading it through.

use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Edition {
    #[default]
    Full,
    Lite,
}

impl Edition {
    pub fn is_lite(self) -> bool {
        self == Self::Lite
    }
}

static LITE: AtomicBool = AtomicBool::new(false);

/// Mirror the configured edition. Called wherever the config is loaded or the edition changes.
pub fn set(edition: Edition) {
    LITE.store(edition.is_lite(), Ordering::Relaxed);
}

pub fn is_lite() -> bool {
    LITE.load(Ordering::Relaxed)
}

pub fn current() -> Edition {
    if is_lite() { Edition::Lite } else { Edition::Full }
}

/// A binary still named like the old standalone Lite (`Hebnix Lite.exe`, `hebnix-lite.exe`).
/// The old Lite updater keeps replacing that file name, so an existing Lite install
/// that updates lands here with a config that has no `edition` yet.
pub fn running_as_legacy_lite() -> bool {
    std::env::current_exe().is_ok_and(|path| {
        path.file_stem()
            .is_some_and(|stem| stem.to_string_lossy().to_ascii_lowercase().contains("lite"))
    })
}
