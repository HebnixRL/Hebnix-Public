//! Replay training's game side: the external patch Hebnix carries, ext-patches/replay-training.lua,
//! installed through external_patch under its own id. In offline freeplay it adds an actor that
//! drives bots along the replay segment Hebnix wrote (see hebnix-app's replay_training). Like
//! training shots it needs the file loader Live Cosmetics brings.
use super::external_patch;
use super::upk_package::UpkPackage;
use std::path::Path;

const ID: &str = "replay-training";
const SOURCE: &str = include_str!("../../hebnix-app/ext-patches/replay-training.lua");

/// Whether the package holds this patch, which calls the file loader by name, so the loader must
/// keep its name when the features that renamed it are removed.
pub(super) fn has_native_bridge(upk: &UpkPackage) -> bool {
    main_has(upk, b"HbxReplayData.txt")
}

/// Whether the patch's main function has these bytes in it.
fn main_has(upk: &UpkPackage, part: &[u8]) -> bool {
    upk.find_object("PlayerControllerBase_TA.DebugMode.QueryCrosshair")
        .and_then(|index| usize::try_from(index).ok()?.checked_sub(1))
        .and_then(|index| upk.exports.get(index))
        .is_some_and(|export| upk.image[export.serial_offset..export.serial_offset + export.serial_size]
            .windows(part.len()).any(|bytes| bytes == part))
}

/// What the script itself says it is: VERSION in replay-training.lua, part of what it reports.
const VERSION: &[u8] = br#""version":3,"#;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Absent,
    /// An older one, which reads other files than this Hebnix writes.
    Outdated,
    Ready,
}

/// Which patch the game's own package holds right now. Reads all of TAGame.upk, so not for
/// every frame.
pub fn state(cooked: &Path) -> State {
    match UpkPackage::load(&super::game_path::resolve(cooked, "TAGame.upk")) {
        Ok(upk) if main_has(&upk, VERSION) => State::Ready,
        Ok(upk) if has_native_bridge(&upk) => State::Outdated,
        _ => State::Absent,
    }
}

pub fn enable(cooked: &Path) -> Result<(), String> {
    external_patch::install_any_build(cooked, ID, SOURCE, &[]).map(|_| ()).map_err(|error| {
        if error.contains("LoadFileToString") {
            return "Turn on Live Cosmetics first, then install Replay Training.".to_string();
        }
        match error.split_once("already hooked by external:") {
            Some((_, other)) => format!("The Dev patch '{other}' already changes these functions. Remove it in the Dev patches window first."),
            None => error,
        }
    })
}

pub fn restore(cooked: &Path) -> Result<(), String> {
    external_patch::remove(cooked, ID).map(|_| ())
}

/// Put the patch back after a verify or another feature rewrote TAGame.upk, and move it to the
/// patch this build carries.
pub fn reapply(cooked: &Path) -> Result<(), String> {
    external_patch::reapply_with(cooked, ID, SOURCE, &[], true)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Assemble the patch against a real TAGame.upk (HEBNIX_UPK_TEST_SOURCE, only read) and
    /// check that it survives a repack. HEBNIX_UPK_TEST_OUT keeps the patched copy.
    #[test]
    #[ignore = "needs a TAGame.upk"]
    fn assembles_against_the_game() {
        let source = std::env::var("HEBNIX_UPK_TEST_SOURCE").expect("HEBNIX_UPK_TEST_SOURCE");
        let mut upk = UpkPackage::load(Path::new(&source)).unwrap();
        let ops = external_patch::run(&upk, SOURCE).unwrap();
        assert_eq!(ops.len(), 6);
        external_patch::apply(&mut upk, &ops).unwrap();
        assert!(has_native_bridge(&upk));
        let packed = upk.repacked_fast().unwrap();
        assert!(has_native_bridge(&UpkPackage::from_bytes(packed.clone()).unwrap()));
        if let Ok(out) = std::env::var("HEBNIX_UPK_TEST_OUT") {
            std::fs::write(out, packed).unwrap();
        }
    }

    /// Install into a copy of the game's folder, twice, and take it out again: every function
    /// has to be back as it was.
    #[test]
    #[ignore = "needs a TAGame.upk"]
    fn installs_and_leaves_no_trace() {
        let source = std::env::var("HEBNIX_UPK_TEST_SOURCE").expect("HEBNIX_UPK_TEST_SOURCE");
        let root = std::env::temp_dir().join(format!("hebnix-replay-training-{}", std::process::id()));
        let cooked = root.join("TAGame").join("CookedPCConsole");
        std::fs::create_dir_all(&cooked).unwrap();
        let live = cooked.join("TAGame.upk");
        std::fs::copy(source, &live).unwrap();
        let scripts = || {
            let upk = UpkPackage::load(&live).unwrap();
            ["PlayerControllerBase_TA.DebugMode.QueryCrosshair", "RTObjectBase_TA.Tick", "Mutator_Freeplay_Base_TA.Init", "InputRecorder_TA.CarStates", "InputRecorder_TA.BallStates", "InputRecorder_TA.Inputs"].map(|path| {
                let export = &upk.exports[upk.find_object(path).unwrap() as usize - 1];
                upk.image[export.serial_offset..export.serial_offset + export.serial_size].to_vec()
            })
        };
        let before = scripts();
        assert_eq!(state(&cooked), State::Absent);
        enable(&cooked).unwrap();
        assert_eq!(state(&cooked), State::Ready);
        let after = scripts();
        assert!(before.iter().zip(&after).all(|(a, b)| a != b));
        enable(&cooked).unwrap();
        reapply(&cooked).unwrap();
        assert!(after == scripts());
        restore(&cooked).unwrap();
        assert_eq!(state(&cooked), State::Absent);
        assert!(before == scripts());
        std::fs::remove_dir_all(root).unwrap();
    }
}
