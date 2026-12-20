//! Workshop LAN multiplayer over tailcat.
//!
//! Every player's `hebnix-tc.exe` sidecar (tailcat_sidecar.rs) announces
//! itself to the Hebnix directory and connects to every other player there,
//! peer to peer or through relay servers, so everyone sees everyone's LAN
//! matches. The sidecars proxy Rocket League's LAN discovery and game
//! traffic over loopback, so RL runs without `-multihome` (online play keeps
//! working) and nothing needs administrator rights, a network adapter or a
//! Windows service. Map sync (map_sync.rs) runs over the same connections.

mod firewall;
mod hosting;
mod legacy_cleanup;
mod map_sync;
mod models;
mod room_api;
mod slot_lease;
mod tailcat_sidecar;

use std::time::Duration;

pub use firewall::ensure_sidecar_rule;
// one session type, see hosting.rs
pub use hosting::HostSession;
pub use legacy_cleanup::{clean_stale_nrpt_rule, remove_legacy_service, remove_windivert_files};
pub use map_sync::{
    LocalInfo, MAP_SYNC_PORT, MAX_MAP_BYTES, MapFileProvider, MapProvider, PeerOffer, SlotMap,
    TransferProgress, LOCAL_BANNER_DIR, clean_preview_url, fetch_map_file, fetch_map_meta, hash_file, hash_file_with,
    is_local_map_id, local_banner_file, local_map_id, valid_map_id, valid_package_stem,
};
pub use slot_lease::{lease_slot, release_slot};
pub use models::{
    CreateRoomRequest, JoinRoomRequest, JoinedRoom, LeaveRoomRequest, Room, RoomCredentials,
    UpdatePlayerRequest,
};
pub use tailcat_sidecar::{PeerLink, TailcatSidecarHandle, redact};

mod directory_auth {
    include!(concat!(env!("OUT_DIR"), "/directory_key.rs"));
}

/// where every player's sidecar announces itself and finds the others
/// (sidecar/directory)
pub const DIRECTORY_URL: &str = "https://mp.hebnix.com/directory";

/// DIRECTORY_URL, unless `HEBNIX_DIRECTORY_URL` points somewhere else (a
/// test or self-hosted directory)
pub fn directory_url() -> String {
    std::env::var("HEBNIX_DIRECTORY_URL")
        .ok()
        .filter(|url| !url.trim().is_empty())
        .unwrap_or_else(|| DIRECTORY_URL.to_string())
}

/// the directory's shared key, baked in at build time
/// (`directory_key.txt` at the repository root, or the `HEBNIX_DIRECTORY_KEY`
/// env var in CI)
pub fn directory_key() -> Result<&'static str, String> {
    let key = directory_auth::KEY.trim();
    if key.is_empty() {
        Err("The multiplayer directory key is missing; add directory_key.txt at the repository root and rebuild Hebnix.".into())
    } else {
        Ok(key)
    }
}

/// how long a session stays alive after Rocket League exits before Hebnix
/// tears it down for real -- covers an ordinary crash/restart.
pub const CRASH_GRACE_WINDOW: Duration = Duration::from_secs(90);

pub fn cleanup_system_state() -> Result<(), String> {
    // removing rules needs admin, and the query alone costs ~2s of powershell on every quit
    if !crate::spoofer::is_admin() {
        return Ok(());
    }
    firewall::remove_rules()
}
