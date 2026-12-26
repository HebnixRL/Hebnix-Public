//! Who owns which slot in a game package. TAGame.upk's name table cannot grow, so
//! features repurpose unused names and empty import slots. Each feature used to pick
//! on its own: a disabled feature's slots then looked unused, the next feature took
//! them, and re-enabling the first failed. Every pick now goes through this ledger,
//! which sits beside the game so Windows and Linux sharing a folder share it.
use super::upk_package::{UpkPackage, strip};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

pub const LIVE_COSMETICS: &str = "live-cosmetics";
pub const PROFILE_PICTURES: &str = "profile-pictures";
pub const SCOREBOARD: &str = "scoreboard";
pub const NAME_BRIDGE: &str = "name-bridge";
pub const INSTANT_SUITE: &str = "instant-suite";
pub const WORKSHOP_MENU: &str = "workshop-menu";
pub const WORKSHOP_HOST: &str = "workshop-host";

/// Names Hebnix patches renamed to or from before this ledger existed. Those installs
/// have no claims, and their code can call these names without a payload reference
/// the scan sees, so they are never offered as free slots. FNames ignore case.
const HEBNIX_NAMES: [&str; 12] = ["TransformedLeftX", "SpecialEventData", "TargetFind", "ImportJSON",
    "StringToUniqueNetId", "QueueURLForDownload", "IsURLTracked", "AddCallbackToDownload", "OnDownloadComplete",
    "DownloadNextImage", "LoadFileToString", "DeleteFile"];

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Ledger {
    #[serde(default)]
    pub names: Vec<NameClaim>,
    #[serde(default)]
    pub imports: Vec<ImportClaim>,
    #[serde(default)]
    pub exports: Vec<ExportClaim>,
}

/// A renamed name slot. A size donor has no owners of its own: it belongs to the
/// slot in `donor_for` and is reverted with it, which keeps the table size.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NameClaim {
    pub index: usize,
    pub original: String,
    pub current: String,
    pub owners: Vec<String>,
    #[serde(default)]
    pub donor_for: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImportClaim {
    pub slot: usize,
    pub before: Vec<u8>,
    pub after: Vec<u8>,
    pub owner: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExportClaim {
    pub path: String,
    pub owner: String,
}

/// `TAGame/HebnixState/slot-ledger/TAGame.upk.json` for the game whose packages are in `cooked`.
pub fn path(cooked: &Path) -> PathBuf {
    super::shared_state::folder(cooked, "slot-ledger").join("TAGame.upk.json")
}

impl Ledger {
    pub fn load(cooked: &Path) -> Result<Self, String> {
        match fs::read(path(cooked)) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| format!("Slot ledger could not be read: {e}")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.to_string()),
        }
    }

    pub fn save(&self, cooked: &Path) -> Result<(), String> {
        let path = path(cooked);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        super::upk_history::replace(&path, &serde_json::to_vec(self).map_err(|e| e.to_string())?)
    }

    /// Forget claims whose slot no longer holds our name: a verify or game update
    /// replaced the package. A slot and its donors are forgotten together.
    pub fn reconcile(&mut self, names: &[String]) {
        let drifted: Vec<usize> = self.names.iter()
            .filter(|c| names.get(c.index) != Some(&c.current))
            .map(group)
            .collect();
        self.names.retain(|c| !drifted.contains(&group(c)));
    }

    pub fn claimed(&self, index: usize) -> bool {
        self.names.iter().any(|c| c.index == index)
    }

    /// Same-size renames that give `owner` every name in `wanted`, recorded as claims.
    /// A name already in the table is shared rather than added twice.
    pub fn plan_names(&mut self, names: &[String], referenced: &[bool], owner: &str, wanted: &[&str], min_donor: usize) -> Result<Vec<(usize, String)>, String> {
        let mut names = names.to_vec();
        let mut edits = Vec::new();
        for name in wanted {
            if let Some(index) = names.iter().position(|n| n == name) {
                match self.names.iter_mut().find(|c| c.index == index) {
                    Some(claim) if !claim.owners.iter().any(|o| o == owner) => claim.owners.push(owner.into()),
                    Some(_) => {}
                    None => self.names.push(NameClaim { index, original: name.to_string(), current: name.to_string(), owners: vec![owner.into()], donor_for: None }),
                }
                continue;
            }
            let free = |ledger: &Self, i: usize, n: &str| i > 256 && !referenced.get(i).copied().unwrap_or(true)
                && !ledger.claimed(i) && n.bytes().all(|b| b.is_ascii_alphanumeric()) && !wanted.contains(&n);
            let spare: Vec<(usize, usize)> = names.iter().enumerate()
                .filter(|(i, n)| free(self, *i, n))
                .map(|(i, n)| (i, n.len()))
                .collect();
            let mut slots: Vec<_> = spare.iter().copied().filter(|(_, len)| *len > 4).collect();
            slots.sort_by_key(|(_, len)| len.abs_diff(name.len()));
            let &nearest = slots.first().ok_or_else(|| format!("No unused name slot for {name}"))?;
            // `None` needs no donor. `min` is the shortest name a donor may be left with.
            let donor_for = |(slot, len): (usize, usize), min: &dyn Fn(usize) -> usize| {
                if len == name.len() { return Some(None); }
                spare.iter().find(|(i, n)| *i != slot && n + len >= name.len() + min(*i)).map(|(i, _)| Some(*i))
            };
            // Long donors run out when many names need one. A shorter donor still works
            // if it has room for its replacement, and a longer slot gives it that room.
            let fits = |i: usize| format!("HbxUnused{i}").len();
            let (index, donor) = donor_for(nearest, &|_| min_donor).map(|donor| (nearest.0, donor))
                .or_else(|| slots.iter().find_map(|slot| donor_for(*slot, &fits).map(|donor| (slot.0, donor))))
                .ok_or_else(|| format!("No name-size donor for {name}"))?;
            let delta = name.len() as isize - names[index].len() as isize;
            self.names.push(NameClaim { index, original: names[index].clone(), current: name.to_string(), owners: vec![owner.into()], donor_for: None });
            names[index] = name.to_string();
            edits.push((index, name.to_string()));
            if let Some(donor) = donor {
                let size = (names[donor].len() as isize - delta) as usize;
                let mut replacement = format!("HbxUnused{donor}");
                replacement.extend(std::iter::repeat_n('X', size.saturating_sub(replacement.len())));
                if replacement.len() != size || names.contains(&replacement) {
                    return Err(format!("No name-size donor for {name}"));
                }
                self.names.push(NameClaim { index: donor, original: names[donor].clone(), current: replacement.clone(), owners: Vec::new(), donor_for: Some(index) });
                names[donor] = replacement.clone();
                edits.push((donor, replacement));
            }
        }
        Ok(edits)
    }

    /// Drop `owner` from every name, and return the renames that restore slots no
    /// owner uses any more, donors included.
    pub fn release_names(&mut self, owner: &str) -> Vec<(usize, String)> {
        for claim in &mut self.names {
            claim.owners.retain(|o| o != owner);
        }
        let orphaned: Vec<usize> = self.names.iter()
            .filter(|c| c.donor_for.is_none() && c.owners.is_empty())
            .map(|c| c.index)
            .collect();
        let mut reverts = Vec::new();
        self.names.retain(|c| {
            if !orphaned.contains(&group(c)) {
                return true;
            }
            if c.original != c.current {
                reverts.push((c.index, c.original.clone()));
            }
            false
        });
        reverts
    }

    /// Reserve the first empty import slot nobody holds. `record_import` fills in its bytes.
    pub fn claim_import(&mut self, empty: &[usize], owner: &str) -> Result<usize, String> {
        let slot = *empty.iter().find(|s| !self.imports.iter().any(|c| c.slot == **s)).ok_or("No unclaimed import slot")?;
        self.imports.push(ImportClaim { slot, before: Vec::new(), after: Vec::new(), owner: owner.into() });
        Ok(slot)
    }

    pub fn record_import(&mut self, slot: usize, before: Vec<u8>, after: Vec<u8>, owner: &str) {
        self.imports.retain(|c| c.slot != slot);
        self.imports.push(ImportClaim { slot, before, after, owner: owner.into() });
    }

    /// Two features replacing one function would undo each other, so the second fails here.
    pub fn claim_export(&mut self, path: &str, owner: &str) -> Result<(), String> {
        match self.exports.iter().find(|c| c.path == path) {
            Some(c) if c.owner != owner => Err(format!("{path} is already hooked by {}", c.owner)),
            Some(_) => Ok(()),
            None => {
                self.exports.push(ExportClaim { path: path.into(), owner: owner.into() });
                Ok(())
            }
        }
    }

    pub fn release_owner(&mut self, owner: &str) {
        self.imports.retain(|c| c.owner != owner);
        self.exports.retain(|c| c.owner != owner);
    }
}

/// The ledger for this package, without claims the package no longer matches. Call
/// it under `profile_pictures::PACKAGE_EDIT`, after reading the package.
pub fn open(cooked: &Path, p: &UpkPackage) -> Result<Ledger, String> {
    let mut ledger = Ledger::load(cooked)?;
    ledger.reconcile(&p.names);
    let payload = |path: &str| {
        let index = p.find_object(path).filter(|i| *i > 0)? as usize - 1;
        let e = &p.exports[index];
        Some(&p.image[e.serial_offset..e.serial_offset + e.serial_size])
    };
    // Every open, not only the first: patches installed before the ledger existed,
    // or a save lost to another process, are claimed again from their receipts.
    seed(&mut ledger, cooked, &p.names, |path, after| payload(path) == Some(after), |slot, after| p.import_bytes(slot).is_ok_and(|b| b == after))?;
    Ok(ledger)
}

/// Claim what installed receipts say is in the package now. `hooked` and `imported`
/// tell whether a recorded hook or import is in place. Claiming twice changes nothing.
fn seed(ledger: &mut Ledger, cooked: &Path, names: &[String], hooked: impl Fn(&str, &[u8]) -> bool, imported: impl Fn(usize, &[u8]) -> bool) -> Result<(), String> {
    // Seeding only protects; a receipt it cannot read must not block every patch.
    let live = super::live_cosmetics::legacy_claims(cooked).unwrap_or_else(|error| {
        tracing::warn!("slot ledger: skipped the live cosmetics journal: {error}");
        None
    });
    if let Some((renamed, imports, functions)) = live {
        ledger.record_names(names, LIVE_COSMETICS, &renamed);
        // The hooks also call names the package already had. The hooks come out
        // after every session, so nothing else would show those names are in use.
        let index: HashMap<_, _> = names.iter().enumerate().map(|(i, n)| (n.as_str(), i)).collect();
        let present: Vec<_> = super::live_cosmetics::hook_names().into_iter()
            .filter_map(|n| index.get(n).map(|i| (*i, n.to_string(), n.to_string())))
            .collect();
        ledger.record_names(names, LIVE_COSMETICS, &present);
        for (slot, before, after) in imports.into_iter().filter(|(slot, _, after)| imported(*slot, after)) {
            ledger.record_import(slot, before, after, LIVE_COSMETICS);
        }
        for (path, _) in functions.iter().filter(|(path, after)| hooked(path, after)) {
            let _ = ledger.claim_export(path, LIVE_COSMETICS);
        }
    }
    let avatars = super::profile_pictures::legacy_claims(cooked).unwrap_or_else(|error| {
        tracing::warn!("slot ledger: skipped the profile picture receipt: {error}");
        None
    });
    if let Some((renamed, exports)) = avatars {
        ledger.record_names(names, PROFILE_PICTURES, &renamed);
        for (path, _) in exports.iter().filter(|(path, after)| hooked(path, after)) {
            // a hook both receipts claim keeps its first owner; claiming decides later
            let _ = ledger.claim_export(path, PROFILE_PICTURES);
        }
    }
    Ok(())
}

/// Whether a name is one Hebnix patches renamed to or from before the ledger existed.
pub fn is_hebnix_name(name: &str) -> bool {
    HEBNIX_NAMES.iter().any(|h| h.eq_ignore_ascii_case(name))
}

impl Ledger {
    /// Claim renames `owner` made itself, as (index, original, current), where the
    /// package still holds them. Receipts do not say which rename was a size donor, so
    /// these are plain claims; releasing an owner reverts all its slots at once, which
    /// keeps the table size.
    pub fn record_names(&mut self, names: &[String], owner: &str, renamed: &[(usize, String, String)]) {
        for (index, original, current) in renamed.iter().filter(|(i, _, current)| names.get(*i) == Some(current)) {
            match self.names.iter_mut().find(|c| c.index == *index) {
                Some(claim) if !claim.owners.iter().any(|o| o == owner) => claim.owners.push(owner.into()),
                Some(_) => {}
                None => self.names.push(NameClaim { index: *index, original: original.clone(), current: current.clone(), owners: vec![owner.into()], donor_for: None }),
            }
        }
    }
}

/// The slot a claim belongs with: its own index, or the slot it donates size to.
fn group(c: &NameClaim) -> usize {
    c.donor_for.unwrap_or(c.index)
}

/// Name slots the package itself uses: export names, FNames in live export payloads
/// (instance 0..=1000 or -1, so stray 4-byte object indices rarely match), import
/// path components, and every Hebnix name. Replaced exports leave retired bytes in
/// the image that are never loaded; only live payloads are scanned.
pub fn referenced_names(p: &UpkPackage) -> Vec<bool> {
    let mut used: Vec<bool> = p.names.iter()
        .map(|n| n.starts_with("Hbx") || n.starts_with("HBX") || is_hebnix_name(n))
        .collect();
    for export in &p.exports {
        used[export.object_name.name_index] = true;
        for window in p.image[export.serial_offset..export.serial_offset + export.serial_size].windows(8) {
            let index = u32::from_le_bytes(window[..4].try_into().unwrap()) as usize;
            let instance = u32::from_le_bytes(window[4..].try_into().unwrap());
            if index < used.len() && (instance <= 1000 || instance == u32::MAX) {
                used[index] = true;
            }
        }
    }
    let lookup: HashMap<_, _> = p.names.iter().enumerate().map(|(i, n)| (n.as_str(), i)).collect();
    for (a, b, c) in p.import_debug() {
        for part in [&a, &b, &c].into_iter().flat_map(|s| s.split('.')) {
            if let Some(&index) = lookup.get(strip(part)) {
                used[index] = true;
            }
        }
    }
    used
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(spare: &[&str], wanted: &[&str]) -> Result<(), String> {
        let mut names: Vec<String> = (0..=256).map(|i| format!("Used{i}")).collect();
        names.extend(spare.iter().map(|s| s.to_string()));
        let stock = names.clone();
        let size = |names: &[String]| names.iter().map(String::len).sum::<usize>();
        let mut ledger = Ledger::default();
        for (index, name) in ledger.plan_names(&names, &vec![false; names.len()], LIVE_COSMETICS, wanted, 24)? {
            names[index] = name;
        }
        assert!(wanted.iter().all(|w| names.iter().any(|n| n == w)));
        assert_eq!(size(&names), size(&stock));
        for (index, name) in ledger.release_names(LIVE_COSMETICS) { names[index] = name; }
        assert_eq!(names, stock);
        Ok(())
    }

    #[test]
    fn names_fit_without_long_donors() {
        // nearest slot, long donor
        plan(&["ThirteenChars", "ALongUnusedNameWithPlentyOfRoom"], &["ColorParamPair"]).unwrap();
        // no name of 24 or more is left
        plan(&["ThirteenChars", "FifteenLetters1"], &["ColorParamPair"]).unwrap();
        // only a slot further from the wanted length leaves the donor enough room
        plan(&["ThirteenChars", "TwentyCharactersLong", "Short"], &["ColorParamPair"]).unwrap();
    }

    #[test]
    fn names_that_cannot_fit_fail() {
        assert_eq!(plan(&["ThirteenChars", "Short"], &["ColorParamPair"]).unwrap_err(), "No name-size donor for ColorParamPair");
    }
}
