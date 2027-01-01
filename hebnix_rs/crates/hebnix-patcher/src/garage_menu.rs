//! The garage menu with server picks: Back or a middle click on an item you own picks it as what
//! other players see in place of a spawned item, and an eye marks the picked one. Live Cosmetics'
//! hooks (live_cosmetics/inventory_picks.rs) store and send the pick.
use super::{packed_movies, title_patcher::UI_PATCH_LOCK, workshop_menu_ui::Movie};
use std::path::Path;

const MOVIE: Movie = Movie {
    package: "GFx_GarageMenu_SF.upk",
    export: "GFx_GarageMenu.GarageMenu",
    patched: &packed_movies::GARAGE_MENU,
    marker: "hbxPick",
};

/// Put the movie in, or update an earlier build of it. Refuses a garage menu a game update changed.
pub fn apply(cooked: &Path) -> Result<(), String> {
    let _guard = UI_PATCH_LOCK.lock().map_err(|_| "UI patch lock unavailable")?;
    MOVIE.apply(cooked, &cooked.join("Backups"))
}

pub fn restore(cooked: &Path, backups: &Path) -> Result<(), String> {
    let _guard = UI_PATCH_LOCK.lock().map_err(|_| "UI patch lock unavailable")?;
    MOVIE.restore(cooked, backups)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs the game's package: HEBNIX_TEST_GARAGE=<path to GFx_GarageMenu_SF.upk>.
    #[test]
    fn replaces_only_the_games_own_movie() {
        let Some(source) = std::env::var_os("HEBNIX_TEST_GARAGE") else { return };
        let mut package = super::super::upk_package::UpkPackage::load(Path::new(&source)).unwrap();
        let vanilla = MOVIE.movie(&package).unwrap();
        assert!(MOVIE.original(&vanilla) && !MOVIE.ours(&vanilla));
        MOVIE.replace_movie(&mut package, &MOVIE.patched.bytes()).unwrap();
        let patched = MOVIE.movie(&package).unwrap();
        assert!(MOVIE.ours(&patched) && MOVIE.current(&patched) && !MOVIE.original(&patched));
        let restored = MOVIE.remove_from_movie(&patched, &vanilla).unwrap().unwrap();
        assert!(MOVIE.original(&restored));
    }
}
