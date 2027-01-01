// leases the LAN map slot (hbx_slotNNN) a hosted map loads under from the
// directory (sidecar/directory), so two hosts never load different maps under
// one slot and guests can stage every host's map. a directory that predates
// leases answers 400, which reads as unreachable.

use std::time::Duration;

use crate::patcher::workshop_slots::SLOTS;

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .try_proxy_from_env(false)
        .timeout(Duration::from_secs(3))
        .build()
}

/// the slot number the directory leased this node for `map_id`. `current` is
/// the slot a renewal already uses; `avoid` are slots older hosts use without
/// a lease.
pub fn lease_slot(node: &str, map_id: &str, current: Option<usize>, avoid: &[usize]) -> Result<usize, String> {
    let body = serde_json::json!({ "id": node, "slot_for": map_id, "slot": current, "avoid": avoid });
    let reply: serde_json::Value = match agent()
        .post(&super::directory_url())
        .set("X-Hebnix-Key", super::directory_key()?)
        .send_json(body)
    {
        Ok(reply) => reply.into_json().map_err(|e| e.to_string())?,
        Err(ureq::Error::Status(503, _)) => return Err(format!("all {SLOTS} LAN map slots are in use")),
        Err(error) => return Err(error.to_string()),
    };
    reply["slot"]
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .filter(|n| (1..=SLOTS).contains(n))
        .ok_or_else(|| "the directory sent no slot".to_string())
}

/// give the lease up, best effort; an unrenewed lease expires on its own
pub fn release_slot(node: &str, map_id: &str) {
    let Ok(key) = super::directory_key() else { return };
    let _ = agent()
        .request("DELETE", &super::directory_url())
        .set("X-Hebnix-Key", key)
        .send_json(serde_json::json!({ "id": node, "slot_for": map_id }));
}
