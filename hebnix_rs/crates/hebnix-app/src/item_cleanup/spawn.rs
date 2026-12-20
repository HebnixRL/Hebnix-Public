//! Stage one stable local product and add its native save membership.
use super::{Cleaner, save_cleanup, store};
use hebnix_sdk::save_file::{loadout_code::Item, loadout_edit::Edit};
use serde_json::json;
use std::{path::Path, time::{SystemTime, UNIX_EPOCH}};

// Verified against ProductAttribute_TitleID_TA inventory members in a native save.
pub(super) const TITLE_PRODUCT_ID: i32 = 3036;

fn staging_instances(save: &Path, live: bool) -> Result<Vec<(i32, u64, u64, i64)>, String> {
    // The live account is authenticated by the native inbox. Its selected save
    // is only an account identifier and may have rotated since discovery.
    if live { return Ok(Vec::new()); }
    save_cleanup::loadout_owned_instances(save)
        .map_err(|error| format!("Cannot read inventory save {}: {error}", save.display()))
}

impl Cleaner {
    pub fn spawn_saved_item(&self, save: &Path, product: i32, paint: u8, label: &str) -> Result<String, String> {
        self.stage_product(save, product, paint, label, false, false, false, None)
    }
    pub fn spawn_native_item(&self, save: &Path, product: i32, paint: u8, label: &str, finish: bool) -> Result<String, String> {
        self.stage_product(save, product, paint, label, true, finish, false, None)
    }
    /// A native spawn delivered without the game's new-item popup, for preset imports.
    pub fn spawn_quiet_item(&self, save: &Path, product: i32, paint: u8, label: &str, finish: bool) -> Result<String, String> {
        self.stage_product(save, product, paint, label, true, finish, true, None)
    }
    pub fn spawn_native_title(&self, save: &Path, title: &str, label: &str, color: Option<&str>, glow: Option<&str>) -> Result<String, String> {
        if title.is_empty() || title.len() > 256 || title.chars().any(char::is_control) {
            return Err("Invalid title ID".into());
        }
        self.stage_product(save, TITLE_PRODUCT_ID, 0, label, true, false, false, Some((title, color, glow)))
    }
    fn stage_product(&self, save: &Path, product: i32, paint: u8, label: &str, live: bool, finish: bool, quiet: bool, title: Option<(&str, Option<&str>, Option<&str>)>) -> Result<String, String> {
        if product <= 0 || paint > 18 { return Err("Invalid item or paint".into()); }
        if !live && hebnix_sdk::process::detector::rocket_league_running_checked()? {
            return Err("Close Rocket League before adding an item to its save".into());
        }
        let account = save.file_stem().and_then(|name| name.to_str()).and_then(|name| name.split('_').next())
            .ok_or("Select a Rocket League account save first")?;
        let scope = if account.len() == 32 && account.bytes().all(|b| b.is_ascii_hexdigit()) {
            format!("Epic|{}|0", account.to_ascii_lowercase())
        } else if (10..=20).contains(&account.len()) && account.bytes().all(|b| b.is_ascii_digit()) {
            format!("Steam|{account}|0")
        } else { return Err("Unsupported account save identity".into()); };
        if live {
            let native = self.native_inventory_status();
            if !native.ready { return Err(native.message); }
            if native.scope != scope { return Err("Select the account currently connected to Rocket League".into()); }
        }
        // Offline edits require the actual save; native delivery must not depend
        // on a cached save filename remaining present while the game runs.
        let owned = staging_instances(save, live)?;
        let _guard = self.session.lock().map_err(|_| "Inventory lock poisoned")?;
        let mut session = self.acquire()?;
        if session.stores.iter().any(|(_, store)| store.pending_clear || store.clear_committed) {
            return Err("Finish or cancel item removal before spawning".into());
        }
        let (path, registry) = session.stores.first_mut().ok_or("No local inventory store")?;
        let existing = registry.active.iter().find(|(_, item)| {
            let item_paint = item.product["Attributes"].as_array().into_iter().flatten()
                .find(|attribute| attribute["Key"] == "Painted")
                .and_then(|attribute| attribute["Value"].as_u64()).unwrap_or(0);
            let item_title = item.product["Attributes"].as_array().into_iter().flatten()
                .find(|attribute| attribute["Key"] == "TitleId").and_then(|attribute| attribute["Value"].as_str());
            item_title == title.map(|title| title.0) && item.scope == scope && item.product["ProductID"] == product && item_paint == u64::from(paint)
        }).map(|(id, _)| id.clone());
        let id = if let Some(id) = existing { id } else {
            let id = loop {
                let candidate = format!("{:032x}", rand::random::<u128>());
                if candidate != "00000000000000000000000000000000" &&
                    !registry.active.contains_key(&candidate) && !registry.tombstones.contains(&candidate) &&
                    !owned.iter().any(|(_, upper, lower, _)| format!("{upper:016x}{lower:016x}") == candidate) {
                    break candidate;
                }
            };
            let now = SystemTime::now().duration_since(UNIX_EPOCH).map_err(|e| e.to_string())?.as_secs();
            let mut attributes = if paint == 0 { vec![] } else { vec![json!({"Key": "Painted", "Value": paint})] };
            if let Some((title, _, _)) = title { attributes.push(json!({"Key": "TitleId", "Value": title})); }
            registry.active.insert(id.clone(), store::SyntheticItem {
                provenance: "Hebnix.local.synthetic".into(), scope: scope.clone(), created_at: now as i64,
                product: json!({"InstanceID": id, "ProductID": product, "SeriesID": 0,
                    "Attributes": attributes, "AddedTimestamp": now as i64, "UpdatedTimestamp": now as i64,
                    "TradeHold": 0, "HebnixLabel": label,
                    "HebnixTitle": title.map(|(id, color, glow)| json!({"id": id, "text": label, "color": color.unwrap_or("E8E8E8"), "glow": glow})), "HebnixPaintFinish": finish, "HebnixQuiet": quiet, "DeliveryPending": true}),
            });
            registry.generation = registry.generation.checked_add(1).ok_or("Inventory generation exhausted")?;
            // Journal before mutating the save. A failed/interrupted edit can
            // be retried with the same instance or removed via Active Spawned.
            store::atomic_save(path, registry)?;
            id
        };
        if registry.active[&id].product["HebnixPaintFinish"] != finish {
            registry.active.get_mut(&id).unwrap().product["HebnixPaintFinish"] = json!(finish);
            registry.generation = registry.generation.checked_add(1).ok_or("Inventory generation exhausted")?;
            store::atomic_save(path, registry)?;
        }
        let tracked = &registry.active[&id];
        let upper = u64::from_str_radix(&id[..16], 16).map_err(|_| "Invalid tracked instance")?;
        let lower = u64::from_str_radix(&id[16..], 16).map_err(|_| "Invalid tracked instance")?;
        if !live && !owned.iter().any(|(id, hi, lo, colour)| *id == product && *hi == upper && *lo == lower && *colour == i64::from(paint)) {
            let item = Item {
                product_id: product, instance_upper: upper, instance_lower: lower, series_id: 0,
                added_timestamp: tracked.product["AddedTimestamp"].as_u64().ok_or("Invalid tracked timestamp")?,
                trade_hold: Some(0),
                attributes: if paint == 0 { vec![] } else { vec![("Painted".into(), paint.to_string())] },
            };
            save_cleanup::apply_loadout_edit(save, &Edit::AddItems(vec![item]))?;
        }
        // Save publication is distinct from the game's live acknowledgement.
        // DeliveryPending stays true until the native inbox confirms receipt.
        Ok(id)
    }
}
