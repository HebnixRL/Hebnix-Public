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

/// A renamed name slot. Slots renamed together to keep the table size form a group:
/// `donor_for` holds the index of the group's first slot, and is empty on that slot.
/// A size donor has no owners of its own. A group is reverted only as a whole.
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
    pub fn plan_names(&mut self, names: &[String], uses: &[NameUse], owner: &str, wanted: &[&str], min_donor: usize) -> Result<Vec<(usize, String)>, String> {
        let before = self.names.clone();
        self.plan_each(names, uses, owner, wanted, min_donor).or_else(|error| {
            self.names = before.clone();
            self.plan_together(names, uses, owner, wanted, false).or_else(|_| {
                self.names = before;
                self.plan_together(names, uses, owner, wanted, true)
            }).map_err(|why| format!("{error} ({why})"))
        })
    }

    /// Whether a slot may be renamed to one of `wanted`, or be a size donor for it.
    fn free(&self, uses: &[NameUse], wanted: &[&str], index: usize, name: &str, locals: bool) -> bool {
        let unused = match uses.get(index) {
            Some(NameUse::Free) => true,
            Some(NameUse::Local) => locals,
            _ => false,
        };
        index > 256 && unused
            && !self.claimed(index) && name.bytes().all(|b| b.is_ascii_alphanumeric()) && !wanted.contains(&name)
    }

    fn share(&mut self, index: usize, name: &str, owner: &str) {
        match self.names.iter_mut().find(|c| c.index == index) {
            Some(claim) if !claim.owners.iter().any(|o| o == owner) => claim.owners.push(owner.into()),
            Some(_) => {}
            None => self.names.push(NameClaim { index, original: name.into(), current: name.into(), owners: vec![owner.into()], donor_for: None }),
        }
    }

    /// Give each name its own slot and size donor, so each can be reverted by itself.
    fn plan_each(&mut self, names: &[String], uses: &[NameUse], owner: &str, wanted: &[&str], min_donor: usize) -> Result<Vec<(usize, String)>, String> {
        let mut names = names.to_vec();
        let mut edits = Vec::new();
        for name in wanted {
            if let Some(index) = names.iter().position(|n| n == name) {
                self.share(index, name, owner);
                continue;
            }
            let index = names.iter().enumerate()
                .filter(|(i, n)| self.free(uses, wanted, *i, n, false) && n.len() > 4)
                .min_by_key(|(_, n)| n.len().abs_diff(name.len()))
                .map(|(i, _)| i)
                .ok_or_else(|| format!("No unused name slot for {name}"))?;
            let delta = name.len() as isize - names[index].len() as isize;
            self.names.push(NameClaim { index, original: names[index].clone(), current: name.to_string(), owners: vec![owner.into()], donor_for: None });
            names[index] = name.to_string();
            edits.push((index, name.to_string()));
            if delta != 0 {
                let donor = names.iter().enumerate()
                    .find(|(i, n)| self.free(uses, wanted, *i, n, false) && n.len() as isize - delta >= min_donor as isize)
                    .map(|(i, _)| i)
                    .ok_or_else(|| format!("No name-size donor for {name}"))?;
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

    /// For packages with few unused names left: one donor takes the size difference of
    /// all the renames, so N names need N + 1 unused slots rather than up to 2N.
    /// `locals` also renames function locals: some game builds have too few unused names.
    fn plan_together(&mut self, names: &[String], uses: &[NameUse], owner: &str, wanted: &[&str], locals: bool) -> Result<Vec<(usize, String)>, String> {
        let mut missing: Vec<&str> = Vec::new();
        for name in wanted {
            match names.iter().position(|n| n == name) {
                Some(index) => self.share(index, name, owner),
                None if !missing.contains(name) => missing.push(name),
                None => {}
            }
        }
        let mut spare: Vec<usize> = names.iter().enumerate()
            .filter(|(i, n)| self.free(uses, wanted, *i, n, locals))
            .map(|(i, _)| i)
            .collect();
        let shortage = format!("{} names needed, {} unused", missing.len(), spare.len());
        if spare.len() < missing.len() { return Err(shortage); }
        let mut nearest = Vec::new();
        let mut left = spare.clone();
        for name in &missing {
            let at = (0..left.len()).min_by_key(|at| names[left[*at]].len().abs_diff(name.len())).ok_or_else(|| shortage.clone())?;
            nearest.push(left.swap_remove(at));
        }
        // The longest slots leave a donor the most room, so if these fail nothing fits.
        spare.sort_by_key(|i| std::cmp::Reverse(names[*i].len()));
        let longest = spare[..missing.len()].to_vec();
        let needed: usize = missing.iter().map(|n| n.len()).sum();
        let (slots, donor) = [nearest, longest].into_iter().find_map(|slots| {
            let held: usize = slots.iter().map(|i| names[*i].len()).sum();
            if held == needed { return Some((slots, None)); }
            let donor = spare.iter().rev().filter(|i| !slots.contains(*i)).find_map(|&i| {
                let size = (names[i].len() + held).checked_sub(needed)?;
                let replacement = format!("HbxUnused{i}");
                (replacement.len() <= size).then(|| (i, format!("{replacement:X<size$}")))
            })?;
            Some((slots, Some(donor)))
        }).ok_or(shortage)?;
        let mut edits: Vec<_> = slots.iter().copied().zip(missing.iter().map(|n| n.to_string())).collect();
        let owned = edits.len();
        edits.extend(donor);
        let first = edits.first().map(|(i, _)| *i);
        for (at, (index, name)) in edits.iter().enumerate() {
            self.names.push(NameClaim {
                index: *index,
                original: names[*index].clone(),
                current: name.clone(),
                owners: if at < owned { vec![owner.into()] } else { Vec::new() },
                donor_for: first.filter(|_| at > 0),
            });
        }
        Ok(edits)
    }

    /// Drop `owner` from every name, and return the renames that restore slots no
    /// owner uses any more, donors included.
    pub fn release_names(&mut self, owner: &str) -> Vec<(usize, String)> {
        for claim in &mut self.names {
            claim.owners.retain(|o| o != owner);
        }
        // One owner left in a group keeps all of it: reverting part changes the size.
        let owned: Vec<usize> = self.names.iter().filter(|c| !c.owners.is_empty()).map(group).collect();
        let mut reverts = Vec::new();
        self.names.retain(|c| {
            if owned.contains(&group(c)) {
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

/// The first slot of the group a claim is in: its own index, unless donor_for names it.
fn group(c: &NameClaim) -> usize {
    c.donor_for.unwrap_or(c.index)
}

/// Function locals other patches find by name (`chat_test`, `workshop_menu`). Add any new one here.
const LOCALS_LOOKED_UP: [&str; 2] = ["PredictedDot", "ItemsIdx"];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NameUse {
    /// Nothing refers to it.
    Free,
    /// Only names one local variable of a function. Bytecode refers to locals by object
    /// index and the engine finds them by offset, so the text can change.
    Local,
    Used,
}

/// How the package itself uses each name slot. Used are export names, FNames in live
/// export payloads (instance 0..=1000 or -1, so stray 4-byte object indices rarely
/// match), import names, and every Hebnix name. Replaced exports leave retired bytes in
/// the image that are never loaded; only live payloads are scanned.
pub fn referenced_names(p: &UpkPackage) -> Vec<NameUse> {
    let mut uses = vec![NameUse::Free; p.names.len()];
    for (at, export) in p.exports.iter().enumerate() {
        let name = &mut uses[export.object_name.name_index];
        *name = if *name == NameUse::Free && is_function_local(p, at) { NameUse::Local } else { NameUse::Used };
    }
    for export in &p.exports {
        for window in p.image[export.serial_offset..export.serial_offset + export.serial_size].windows(8) {
            let index = u32::from_le_bytes(window[..4].try_into().unwrap()) as usize;
            let instance = u32::from_le_bytes(window[4..].try_into().unwrap());
            if index < uses.len() && (instance <= 1000 || instance == u32::MAX) {
                uses[index] = NameUse::Used;
            }
        }
    }
    for index in p.import_name_indices() {
        if let Some(name) = uses.get_mut(index) { *name = NameUse::Used; }
    }
    for (index, name) in p.names.iter().enumerate() {
        let looked_up = LOCALS_LOOKED_UP.iter().any(|l| l.eq_ignore_ascii_case(name));
        if looked_up || name.starts_with("Hbx") || name.starts_with("HBX") || is_hebnix_name(name) { uses[index] = NameUse::Used; }
    }
    uses
}

/// Function locals nobody holds, longest name first: their text can be shortened.
pub fn spare_locals(p: &UpkPackage, ledger: &Ledger) -> Vec<usize> {
    let uses = referenced_names(p);
    let mut spare: Vec<usize> = (257..uses.len()).filter(|i| uses[*i] == NameUse::Local && !ledger.claimed(*i)).collect();
    spare.sort_by_key(|i| std::cmp::Reverse(p.names[*i].len()));
    spare
}

/// Whether an export is a property directly inside a function and not a parameter.
/// Parameters are left alone: other packages and Hebnix look some up by name.
fn is_function_local(p: &UpkPackage, at: usize) -> bool {
    const PARAMETER: u64 = 0x80;
    let export = &p.exports[at];
    let Some(outer) = usize::try_from(export.outer_index - 1).ok().and_then(|i| p.exports.get(i)) else { return false };
    if strip(&p.class_of(outer)) != "Function" || !strip(&p.class_of(export)).ends_with("Property") { return false; }
    // UProperty: net index, "None" tag, next field, array size, then the flags.
    p.image[export.serial_offset..export.serial_offset + export.serial_size].get(20..28)
        .is_some_and(|flags| u64::from_le_bytes(flags.try_into().unwrap()) & PARAMETER == 0)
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
        for (index, name) in ledger.plan_names(&names, &vec![NameUse::Free; names.len()], LIVE_COSMETICS, wanted, 24)? {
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
        // each name has its own long donor
        plan(&["ThirteenChars", "ALongUnusedNameWithPlentyOfRoom"], &["ColorParamPair"]).unwrap();
        // no long name is left: one donor serves both renames
        plan(&["ThirteenChars", "TwelveChars1", "SeventeenLetters1"], &["ColorParamPair", "GetBind"]).unwrap();
        // the sizes cancel out, so no donor is needed
        plan(&["ThirteenChars", "EightCha"], &["ColorParamPair", "GetBind"]).unwrap();
        // only longer slots leave the donor enough room
        plan(&["ThirteenChars", "TwentyCharactersLong", "Short"], &["ColorParamPair"]).unwrap();
    }

    #[test]
    fn names_that_cannot_fit_fail() {
        assert_eq!(plan(&["ThirteenChars", "Short"], &["ColorParamPair"]).unwrap_err(), "No name-size donor for ColorParamPair (1 names needed, 2 unused)");
    }

    #[test]
    fn a_shared_group_is_reverted_as_a_whole() {
        let mut names: Vec<String> = (0..=256).map(|i| format!("Used{i}")).collect();
        names.extend(["ThirteenChars", "TwelveChars1", "SeventeenLetters1"].map(String::from));
        let stock = names.clone();
        let referenced = vec![NameUse::Free; names.len()];
        let mut ledger = Ledger::default();
        for (i, name) in ledger.plan_names(&names, &referenced, LIVE_COSMETICS, &["ColorParamPair", "GetBind"], 24).unwrap() { names[i] = name; }
        assert!(ledger.plan_names(&names, &referenced, PROFILE_PICTURES, &["GetBind"], 16).unwrap().is_empty());
        assert!(ledger.release_names(LIVE_COSMETICS).is_empty());
        for (i, name) in ledger.release_names(PROFILE_PICTURES) { names[i] = name; }
        assert_eq!(names, stock);
        assert!(ledger.names.is_empty());
    }

    #[test]
    fn locals_are_only_used_when_unused_names_run_out() {
        let mut names: Vec<String> = (0..=256).map(|i| format!("Used{i}")).collect();
        names.extend(["ThirteenChars", "SomeLocalVariable", "SomeParameterName"].map(String::from));
        let mut uses = vec![NameUse::Free; names.len()];
        uses[258] = NameUse::Local;
        uses[259] = NameUse::Used;
        let same = Ledger::default().plan_names(&names, &uses, LIVE_COSMETICS, &["ThirteenOther"], 24).unwrap();
        assert_eq!(same, [(257, "ThirteenOther".to_string())]);
        let mut edits = Ledger::default().plan_names(&names, &uses, LIVE_COSMETICS, &["ColorParamPair"], 24).unwrap();
        edits.sort();
        assert_eq!(edits.iter().map(|(i, _)| *i).collect::<Vec<_>>(), [257, 258]);
    }
}
