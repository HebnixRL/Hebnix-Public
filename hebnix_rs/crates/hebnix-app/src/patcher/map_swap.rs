//! Arena look swap: a host arena shows another arena's scenery and keeps its own gameplay.
//! `stage` writes the patched files to a scratch folder and never touches the game folder.

use super::background_merger::{
    Patch, apply_patches, disable_old_atmosphere, donor_copy_label, is_gameplay_actor_class,
    make_copy_name, visible_sublevel, world_visual_patches,
};
use super::upk_package::{Prop, UpkPackage, strip};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Default)]
pub struct Staged {
    /// Name of the donor copy the host's streaming slot points at
    pub copy_name: String,
    pub files: Vec<PathBuf>,
    /// Host scenery references emptied
    pub hidden: usize,
    /// Donor gameplay and collision edits
    pub stripped: usize,
}

fn collidable(props: &[Prop]) -> bool {
    props.iter().any(|p| {
        matches!(p.name.as_str(), "BlockRigidBody" | "CollideActors") && p.bool_value == Some(true)
    })
}

/// Empties a host's scenery: meshes, particles, lights and fog. The invisible collision
/// meshes and the components of gameplay actors (boost pads, goals) stay as they are.
fn hide_scenery(package: &UpkPackage) -> Result<Vec<Patch>, String> {
    let mut patches = Vec::new();
    for e in &package.exports {
        let class = strip(&package.class_of(e)).to_string();
        let property = match class.as_str() {
            "StaticMeshComponent" | "InstancedStaticMeshComponent" => "StaticMesh",
            "SkeletalMeshComponent" => "SkeletalMesh",
            "ParticleSystemComponent" => "Template",
            _ => continue,
        };
        if package.owner_classes(e).iter().any(|owner| is_gameplay_actor_class(owner)) {
            continue;
        }
        // Packages outside the level (pickups, ball explosions, the standard prefab) load once and the
        // donor copy shares them, so emptying them would hide both arenas' boost pads and goal effects.
        if !package.asset_path(e.outer_index).starts_with("TheWorld.") {
            continue;
        }
        let props = package.parse_props(e);
        if collidable(&props) {
            continue;
        }
        if let Some(p) = props.iter().find(|p| p.name == property && p.tag_type == "ObjectProperty") {
            let offset = e.serial_offset + p.value_offset;
            if package.read_int(offset)? != 0 {
                patches.push((offset, vec![0; 4]));
            }
        }
    }
    patches.extend(disable_old_atmosphere(package)?);
    Ok(patches)
}

/// Keeps a donor arena's scenery and removes what would play: gameplay actors, collision
/// and physics. The host supplies those, so the match stays the host map's.
fn strip_gameplay(package: &UpkPackage) -> Result<Vec<Patch>, String> {
    let mut patches = Vec::new();
    for e in &package.exports {
        let class = strip(&package.class_of(e)).to_string();
        let props = package.parse_props(e);
        let gameplay = is_gameplay_actor_class(&class);
        let brush = class == "BrushComponent" || class == "ModelComponent";
        for p in &props {
            let offset = e.serial_offset + p.value_offset;
            let drop_reference = p.tag_type == "ObjectProperty"
                && (gameplay || (brush && matches!(p.name.as_str(), "Brush" | "Model" | "BrushAggGeom")));
            if drop_reference && package.read_int(offset)? != 0 {
                patches.push((offset, vec![0; 4]));
            }
        }
        if class.ends_with("MeshComponent") || class.contains("Collision") || brush || gameplay {
            for p in &props {
                if p.tag_type == "BoolProperty"
                    && (p.name.contains("Collide") || p.name.contains("Block") || p.name.contains("RigidBody"))
                {
                    patches.push((e.serial_offset + p.value_offset - 1, vec![0]));
                }
            }
        }
    }
    patches.extend(drop_gameplay_actors(package)?);
    Ok(patches)
}

/// Takes the donor's goals, boost pads (with their glow actors) and spawn points out of its level.
/// The copy streams in beside the host, so those actors would run too: pads that never empty,
/// and offline a second pair of goals that scores crossbar hits and explodes at the centre.
fn drop_gameplay_actors(package: &UpkPackage) -> Result<Vec<Patch>, String> {
    let (index, level) = package
        .exports
        .iter()
        .enumerate()
        .find(|(_, e)| strip(&package.class_of(e)) == "Level")
        .ok_or("The donor arena has no level")?;
    // ULevel: tagged properties, then the actor list as its owner (the level) and the array.
    let (_, end) = package.serialized_props(level)?;
    let list = level.serial_offset + end;
    if package.read_int(list)? != index as i32 + 1 {
        return Err("The donor arena's actor list is not where it was expected".into());
    }
    let count = usize::try_from(package.read_int(list + 4)?).map_err(|_| "Invalid donor actor count")?;
    let actor = |reference: i32| {
        usize::try_from(reference - 1).ok().and_then(|i| package.exports.get(i))
    };
    let slots = (0..count)
        .map(|i| Ok((list + 8 + i * 4, package.read_int(list + 8 + i * 4)?)))
        .collect::<Result<Vec<_>, String>>()?;
    let mut dropped: HashSet<i32> = slots
        .iter()
        .map(|&(_, reference)| reference)
        .filter(|&reference| actor(reference).is_some_and(|e| is_gameplay_actor_class(strip(&package.class_of(e)))))
        .collect();
    let effects = dropped
        .iter()
        .filter_map(|&reference| actor(reference))
        .flat_map(|e| {
            package
                .parse_props(e)
                .into_iter()
                .filter(|p| p.name == "FXActor" && p.tag_type == "ObjectProperty")
                .map(move |p| package.read_int(e.serial_offset + p.value_offset))
        })
        .collect::<Result<Vec<_>, String>>()?;
    dropped.extend(effects);
    dropped.remove(&0);
    let mut patches: Vec<Patch> = slots
        .iter()
        .filter(|(_, reference)| dropped.contains(reference))
        .map(|&(at, _)| (at, vec![0; 4]))
        .collect();
    // The level also heads the navigation, cover and pylon lists, which reach the spawn points
    // without the actor list: six references, each list's first and last. The navigation list
    // runs from a spawn point to the pylon, which tells it from the pylon list's own pair.
    let heads = |at: usize| -> bool {
        (0..6).all(|k| {
            package
                .read_int(at + k * 4)
                .is_ok_and(|r| dropped.contains(&r) || (r == 0 && k >= 2))
        }) && package.read_int(at).ok() != package.read_int(at + 4).ok()
    };
    let lists_end = level.serial_offset + level.serial_size;
    if dropped.iter().any(|&r| actor(r).is_some_and(|e| strip(&package.class_of(e)).contains("PlayerStart"))) {
        let at = (list + 8 + count * 4..lists_end.saturating_sub(24))
            .rev()
            .find(|&at| heads(at))
            .ok_or("The donor arena's navigation list was not found")?;
        for k in 0..6 {
            if package.read_int(at + k * 4)? != 0 {
                patches.push((at + k * 4, vec![0; 4]));
            }
        }
    }
    Ok(patches)
}

/// A complete map swap plays online only when the donor answers to the host map's network
/// identity. The server runs the host map: it names objects by net index, and forced-export
/// packages by name and GUID. So the donor takes the host's net index for every object it can
/// match, gives its own copies of those packages the host's names and GUIDs, and reports the
/// host's net object counts. Returns false when the donor's generation table is shorter than
/// the host's: client and server then settle on an older, smaller count that leaves the host's
/// last objects (WorldInfo among them) out of reach, so the swap only holds offline.
pub(super) fn adopt_host_network(
    donor: &mut UpkPackage,
    host: &UpkPackage,
    donor_name: &str,
    host_name: &str,
) -> Result<bool, String> {
    adopt_net_packages(donor, host, donor_name, host_name)?;
    for (at, net) in net_index_patches(donor, host)? {
        donor.patch_i32(at, net)?;
    }
    let host_counts = host.generation_net_counts()?;
    let last = *host_counts.last().ok_or("The host arena has no generations")?;
    let generations = donor.generation_net_counts()?.len();
    let counts: Vec<i32> = (0..generations).map(|i| host_counts.get(i).copied().unwrap_or(last)).collect();
    donor.set_generation_net_counts(&counts)?;
    Ok(counts.last().is_some_and(|&count| count >= last))
}

/// A top-level package export the server lists by GUID.
struct NetPackage {
    index: usize,
    name: String,
    guid: [u8; 16],
    /// Image offset of the export's per-generation net object counts; the GUID follows them.
    counts_at: usize,
    counts: Vec<i32>,
}

fn net_packages(package: &UpkPackage) -> Result<Vec<NetPackage>, String> {
    let mut packages = Vec::new();
    for (index, e) in package.exports.iter().enumerate() {
        if e.outer_index != 0 || strip(&package.class_of(e)) != "Package" {
            continue;
        }
        // Export entry: ..., flags at +44, then the generation counts and the package GUID.
        let counts_at = e.entry_offset + 52;
        let count = usize::try_from(package.read_int(counts_at - 4)?).map_err(|_| "Invalid export generations")?;
        let counts = (0..count)
            .map(|k| package.read_int(counts_at + k * 4))
            .collect::<Result<Vec<_>, String>>()?;
        let at = counts_at + count * 4;
        let guid: [u8; 16] = package
            .image
            .get(at..at + 16)
            .and_then(|b| b.try_into().ok())
            .ok_or("Truncated export table")?;
        if guid != [0; 16] {
            let name = strip(&package.name_of(e.object_name)).to_string();
            packages.push(NetPackage { index, name, guid, counts_at, counts });
        }
    }
    Ok(packages)
}

fn adopt_net_packages(
    donor: &mut UpkPackage,
    host: &UpkPackage,
    donor_name: &str,
    host_name: &str,
) -> Result<(), String> {
    // The map's own package is the file itself, which answers with the header's GUID and generations.
    let mut wanted = net_packages(host)?;
    wanted.retain(|p| !p.name.eq_ignore_ascii_case(host_name));
    let mut own = net_packages(donor)?;
    own.retain(|p| !p.name.eq_ignore_ascii_case(donor_name));
    let mut renames = Vec::new();
    let mut spare = Vec::new();
    for h in &wanted {
        // The donor's own copy, else the counterpart sharing the longest prefix
        // (MX_Park_Stingers for MX_Aquatic_Stingers).
        let shared = |d: &NetPackage| {
            d.name.bytes().zip(h.name.bytes()).take_while(|(a, b)| a.eq_ignore_ascii_case(b)).count()
        };
        let pick = if let Some(i) = own.iter().position(|d| d.name.eq_ignore_ascii_case(&h.name)) {
            Some(i)
        } else {
            let best = own.iter().map(shared).max().filter(|&n| n >= 3);
            let hits: Vec<usize> = (0..own.len()).filter(|&i| Some(shared(&own[i])) == best).collect();
            (hits.len() == 1).then(|| hits[0])
        };
        // Shared packages the donor lacks (StatEvents, VO_Champions) come from other loaded packages.
        let Some(i) = pick else {
            continue;
        };
        let d = own.remove(i);
        if d.counts.len() != h.counts.len() {
            return Err(format!("{} has a different history in the two arenas", h.name));
        }
        if !d.name.eq_ignore_ascii_case(&h.name) {
            let outer = d.index as i32 + 1;
            let mut cues = sole_cues(donor, |e| e.outer_index == outer);
            // The package takes over one of its cues' name entries, so its sound bank keeps the
            // name its bank file loads by. The cue becomes "<host name>_0".
            let entry = if let Some(cue) = cues.pop() {
                let (cue_at, package_at) = (donor.exports[cue].entry_offset, donor.exports[d.index].entry_offset);
                let entry = donor.exports[cue].object_name.name_index;
                donor.patch_i32(cue_at + 16, 1)?;
                donor.patch_i32(package_at + 12, entry as i32)?;
                donor.patch_i32(package_at + 16, 0)?;
                entry
            } else {
                let own = donor.exports[d.index].object_name.name_index;
                if donor.name_users(own) != 1 {
                    return Err(format!("{} is named by more than its package", d.name));
                }
                own
            };
            renames.push((entry, h.name.clone()));
            spare.extend(cues.into_iter().map(|i| donor.exports[i].object_name.name_index));
            // Another package may already have loaded the host's copy, so the renamed objects give
            // up their net indices rather than collide with the real ones.
            let inner: Vec<usize> = donor
                .exports
                .iter()
                .filter(|e| e.outer_index == outer)
                .filter_map(|e| donor.net_index_offset(e))
                .collect();
            for at in inner {
                donor.patch_i32(at, -1)?;
            }
        }
        for (k, count) in h.counts.iter().enumerate() {
            donor.patch_i32(d.counts_at + k * 4, *count)?;
        }
        donor.patch(d.counts_at + d.counts.len() * 4, &h.guid)?;
    }
    if renames.is_empty() {
        return Ok(());
    }
    // The name table keeps its size, so other cue names give or take the difference: first the
    // renamed packages' cues, then any other package's.
    let taken: HashSet<usize> = renames.iter().map(|(e, _)| *e).chain(spare.iter().copied()).collect();
    spare.extend(
        sole_cues(donor, |e| donor.exports.get(e.outer_index as usize - 1).is_some_and(|p| p.outer_index == 0))
            .into_iter()
            .map(|i| donor.exports[i].object_name.name_index)
            .filter(|e| !taken.contains(e)),
    );
    let mut excess: isize = renames.iter().map(|(e, name)| name.len() as isize - donor.names[*e].len() as isize).sum();
    for (k, entry) in spare.into_iter().enumerate() {
        if excess == 0 {
            break;
        }
        let tag = format!("hbnx{k}");
        let old = donor.names[entry].len() as isize;
        let len = (old - excess).max(tag.len() as isize);
        excess -= old - len;
        renames.push((entry, format!("{tag:x<width$}", width = len as usize)));
    }
    if excess != 0 {
        return Err(format!("The donor arena has no spare names to take the host's package names ({excess} bytes over)"));
    }
    donor.rename_names_same_size(&renames)
}

/// Sound cues whose name entry nothing else uses. Cues play by event strings, so their names
/// are free to change.
fn sole_cues(package: &UpkPackage, filter: impl Fn(&super::upk_package::ExportEntry) -> bool) -> Vec<usize> {
    (0..package.exports.len())
        .filter(|&i| {
            let e = &package.exports[i];
            e.outer_index > 0
                && filter(e)
                && strip(&package.class_of(e)) == "AkSoundCue"
                && package.name_users(e.object_name.name_index) == 1
        })
        .collect()
}

/// An object in the package's own net space and where its net index sits.
struct NetObject {
    at: usize,
    net: i32,
    class: String,
    /// Prefab actors keep their placement in the shared archetype, so it identifies them.
    archetype: String,
    /// Location in 8-unit steps, for placed actors.
    location: Option<[i32; 3]>,
}

/// Every object outside the forced-export packages, which keep their own net indices.
fn net_objects(package: &UpkPackage) -> Result<Vec<NetObject>, String> {
    let mut objects = Vec::new();
    let mut seen = HashMap::new();
    for e in &package.exports {
        let mut top = e;
        while top.outer_index > 0 {
            top = package.exports.get(top.outer_index as usize - 1).ok_or("Broken export outer")?;
        }
        if e.serial_size == 0 || top.class_index == 0 || strip(&package.class_of(top)) == "Package" {
            continue;
        }
        let at = package.net_index_offset(e).ok_or_else(|| {
            format!("Could not read the net index of {}", package.object_path(e.table_index as i32 + 1))
        })?;
        let net = package.read_int(at)?;
        if net < 0 {
            continue;
        }
        let path = || package.object_path(e.table_index as i32 + 1);
        if let Some(other) = seen.insert(net, e.table_index) {
            return Err(format!("{} and {} share net index {net}", package.object_path(other as i32 + 1), path()));
        }
        let archetype = match package.read_int(e.entry_offset + 20)? {
            0 => String::new(),
            reference => package.object_path(reference),
        };
        let (props, _) = package.props_from(e, at + 4 - e.serial_offset)?;
        let location = props
            .iter()
            .find(|p| p.name == "Location" && p.size >= 12)
            .map(|p| {
                let at = e.serial_offset + p.value_offset;
                let axis = |k: usize| {
                    package.read_int(at + k * 4).map(|bits| (f32::from_bits(bits as u32) / 8.0).round() as i32)
                };
                Ok::<_, String>([axis(0)?, axis(1)?, axis(2)?])
            })
            .transpose()?;
        objects.push(NetObject {
            at,
            net,
            class: strip(&package.class_of(e)).to_string(),
            archetype: if archetype.contains("Default__") { String::new() } else { archetype },
            location,
        });
    }
    Ok(objects)
}

/// Net index rewrites that put each donor object the host has a counterpart for (same class and
/// archetype, else same class and place, else the only one of its class) on the host's index.
/// Every other donor object loses its net index, so the server never reaches it.
fn net_index_patches(donor: &UpkPackage, host: &UpkPackage) -> Result<Vec<(usize, i32)>, String> {
    let (host, donor) = (net_objects(host)?, net_objects(donor)?);
    let keys: [fn(&NetObject) -> Option<String>; 3] = [
        |o| (!o.archetype.is_empty()).then(|| format!("{} {}", o.class, o.archetype)),
        |o| o.location.map(|l| format!("{} {l:?}", o.class)),
        |o| Some(o.class.clone()),
    ];
    let mut pairs: HashMap<usize, usize> = HashMap::new();
    for key in keys {
        let taken: HashSet<usize> = pairs.values().copied().collect();
        let mut by_key: HashMap<String, (Vec<usize>, Vec<usize>)> = HashMap::new();
        for (i, o) in host.iter().enumerate().filter(|(i, _)| !pairs.contains_key(i)) {
            if let Some(k) = key(o) {
                by_key.entry(k).or_default().0.push(i);
            }
        }
        for (i, o) in donor.iter().enumerate().filter(|(i, _)| !taken.contains(i)) {
            if let Some(k) = key(o) {
                by_key.entry(k).or_default().1.push(i);
            }
        }
        for (h, d) in by_key.values() {
            if let ([h], [d]) = (h.as_slice(), d.as_slice()) {
                pairs.insert(*h, *d);
            }
        }
    }
    let assigned: HashMap<usize, i32> = pairs.iter().map(|(&h, &d)| (d, host[h].net)).collect();
    // The rest get no net index (-1): the client only takes indices below the host's net count.
    Ok(donor
        .iter()
        .enumerate()
        .filter_map(|(i, o)| {
            let net = assigned.get(&i).copied().unwrap_or(-1);
            (net != o.net).then_some((o.at, net))
        })
        .collect())
}

pub const ARENA_DONOR_PREFIX: &str = "arena:";
const BACKUP_SUFFIX: &str = ".hbnx_mapbak";

/// Where `build` writes. Staging never touches the game folder. Installing backs each
/// file up beside itself first, which is how the Background Changer restores them.
enum Target<'a> {
    Stage(&'a Path),
    Install,
}

fn build(
    cooked: &Path,
    host: &str,
    donor_source: &Path,
    donor: &str,
    target: Target,
) -> Result<(Staged, Vec<String>), String> {
    let package = |name: &str| cooked.join(format!("{name}.upk"));
    let destination = |name: &str| match &target {
        Target::Stage(out) => out.join(format!("{name}.upk")),
        Target::Install => package(name),
    };
    // Installed edits go through the package history, which is what lets the Background Changer restore them.
    let write = |upk: &UpkPackage, path: &Path| match &target {
        Target::Stage(_) => upk.save(path),
        Target::Install => super::upk_history::install_linked(cooked, path, &upk.repacked()?, "Arena look"),
    };
    if let Target::Stage(out) = &target {
        std::fs::create_dir_all(out).map_err(|e| format!("Could not create {}: {e}", out.display()))?;
    }
    let mut host_package = UpkPackage::load(&package(host))?;
    let donor_package = UpkPackage::load(donor_source)?;
    // The caller's backup is the original; a live host an older build re-keyed is written back with the original's key.
    let original = PathBuf::from(format!("{}{BACKUP_SUFFIX}", package(host).display()));
    if matches!(target, Target::Install) && original.is_file() {
        if let Some(id) = UpkPackage::load(&original)?.key_id() {
            host_package.set_key_id(id)?;
        }
    }
    // The donor copy takes over a scenery layer, so the arena keeps its own audio layer.
    // Maps with no scenery layer fall back to the slot the Background Changer uses.
    let layers = host_package.find_all_stream_name_indices();
    let scenery = |index: &usize| visible_sublevel(&host_package.names[*index]);
    let slot = layers
        .iter()
        .copied()
        .find(|i| scenery(i) && host_package.names[*i].to_ascii_lowercase().contains("oob"))
        .or_else(|| layers.iter().copied().find(scenery))
        .or_else(|| host_package.find_stream_name_index())
        .ok_or("This map has no streaming slot and cannot host another arena's look")?;
    let copy_name = make_copy_name(&donor_copy_label(donor), host_package.names[slot].len())?;
    let mut staged = Staged { copy_name: copy_name.clone(), ..Staged::default() };
    let mut patched_layers = Vec::new();

    let copy_path = destination(&copy_name);
    std::fs::copy(donor_source, &copy_path).map_err(|e| format!("Could not copy {donor}: {e}"))?;
    let mut copy = UpkPackage::load(&copy_path)?;
    // The game opens a file it has no key for with the default key, so a donor under another key must be re-keyed.
    if copy.key_id().is_some_and(|id| id != 0) {
        copy.set_key_id(0)?;
    }
    let patches = strip_gameplay(&copy)?;
    staged.stripped = patches.len();
    apply_patches(&mut copy, patches)?;
    copy.save(&copy_path)?;
    staged.files.push(copy_path);
    let mut keys = vec![copy.key_id()];

    for index in layers.into_iter().filter(|i| *i != slot) {
        let name = host_package.names[index].clone();
        let live = package(&name);
        if !visible_sublevel(&name) || !live.is_file() {
            continue;
        }
        // A layer shared with another arena may already be backed up, keep that backup.
        let source = if matches!(target, Target::Install) {
            let backup = PathBuf::from(format!("{}{BACKUP_SUFFIX}", live.display()));
            if !backup.exists() {
                std::fs::copy(&live, &backup)
                    .map_err(|e| format!("Could not back up sub-level {name}: {e}"))?;
            }
            backup
        } else {
            live
        };
        let mut layer = UpkPackage::load(&source)?;
        let patches = hide_scenery(&layer)?;
        staged.hidden += patches.len();
        apply_patches(&mut layer, patches)?;
        let path = destination(&name);
        write(&layer, &path)?;
        staged.files.push(path);
        keys.push(layer.key_id());
        patched_layers.push(name);
    }

    host_package.rename_name(slot, &copy_name)?;
    let mut patches = hide_scenery(&host_package)?;
    patches.extend(world_visual_patches(&host_package, &donor_package)?);
    staged.hidden += patches.len();
    apply_patches(&mut host_package, patches)?;
    let path = destination(host);
    write(&host_package, &path)?;
    staged.files.push(path);
    keys.push(host_package.key_id());

    // The game opens each file with the key the original used; the loader's any-key retry would hide a mismatch.
    for (file, key) in staged.files.iter().zip(keys) {
        std::fs::read(file)
            .map_err(|e| format!("{} could not be read back: {e}", file.display()))
            .and_then(|raw| UpkPackage::require_key_id(raw, key))
            .map_err(|e| format!("{}: {e}", file.display()))?;
    }
    Ok((staged, patched_layers))
}

/// Writes everything a swap needs into `out`: the donor copy, the host arena with its
/// streaming slot pointing at that copy, and the host's other scenery layers emptied.
#[cfg(test)]
pub fn stage(cooked: &Path, host: &str, donor: &str, out: &Path) -> Result<Staged, String> {
    let donor_source = cooked.join(format!("{donor}.upk"));
    build(cooked, host, &donor_source, donor, Target::Stage(out)).map(|(staged, _)| staged)
}

/// Installs the swap into the game folder. The caller has already backed up the host
/// arena and records the result so the Background Changer can restore it.
/// Returns the donor copy's name and the host layers that were emptied.
pub fn apply_arena(
    cooked: &Path,
    host: &str,
    donor_source: &Path,
    donor: &str,
) -> Result<(String, Vec<String>), String> {
    crate::toast::console(format!("[Map Swap] Building {host} with the arena from {donor}…"));
    let result = build(cooked, host, donor_source, donor, Target::Install)
        .map(|(staged, layers)| (staged.copy_name, layers));
    match &result {
        Ok((name, layers)) => crate::toast::console(format!("[Map Swap] Installed {name} ({} layer(s))", layers.len())),
        Err(error) => crate::toast::console(format!("[Map Swap] Failed: {error}")),
    }
    result
}

#[cfg(test)]
mod layout_report {
    use super::super::background_merger::is_gameplay_actor_class;
    use super::super::upk_package::{UpkPackage, strip};
    use std::collections::BTreeMap;
    use std::path::Path;

    /// One package: size, class counts, gameplay exports and its streaming layers.
    fn report(cooked: &Path, name: &str, indent: &str, recurse: bool) {
        let path = cooked.join(format!("{name}.upk"));
        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let package = match UpkPackage::load(&path) {
            Ok(package) => package,
            Err(error) => {
                println!("{indent}{name}: cannot load ({error})");
                return;
            }
        };
        let mut classes: BTreeMap<String, usize> = BTreeMap::new();
        let mut gameplay = 0;
        let mut collidable = 0;
        let mut collidable_meshes: Vec<String> = Vec::new();
        for export in &package.exports {
            let class = package.class_of(export);
            let class = strip(&class).to_string();
            if is_gameplay_actor_class(&class) {
                gameplay += 1;
            }
            if class.ends_with("MeshComponent") {
                let props = package.parse_props(export);
                if props.iter().any(|p| {
                    matches!(p.name.as_str(), "BlockRigidBody" | "CollideActors") && p.bool_value == Some(true)
                }) {
                    collidable += 1;
                    let mesh = props
                        .iter()
                        .find(|p| p.name == "StaticMesh" && p.tag_type == "ObjectProperty")
                        .and_then(|p| package.read_int(export.serial_offset + p.value_offset).ok())
                        .map(|reference| package.obj_name(reference))
                        .unwrap_or_default();
                    let hidden = props.iter().any(|p| p.name == "HiddenGame" && p.bool_value == Some(true));
                    collidable_meshes.push(format!("{mesh}{}", if hidden { " [hidden]" } else { "" }));
                }
            }
            *classes.entry(class).or_default() += 1;
        }
        let mut top: Vec<_> = classes.into_iter().collect();
        top.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        let top: Vec<String> = top.iter().take(8).map(|(c, n)| format!("{c} {n}")).collect();
        let mut layers: Vec<String> = Vec::new();
        for index in package.find_all_stream_name_indices() {
            let layer = package.names[index].clone();
            if !layers.iter().any(|known| known.eq_ignore_ascii_case(&layer)) {
                layers.push(layer);
            }
        }
        println!(
            "{indent}{name}: {} KB, {} exports, {gameplay} gameplay, {collidable} collidable mesh components",
            size / 1024,
            package.exports.len()
        );
        println!("{indent}  top classes: {}", top.join(", "));
        if !collidable_meshes.is_empty() {
            println!("{indent}  collidable meshes: {}", collidable_meshes.join(", "));
        }
        println!("{indent}  streaming slots ({}): {}", layers.len(), layers.join(", "));
        if recurse {
            for layer in &layers {
                if cooked.join(format!("{layer}.upk")).is_file() {
                    report(cooked, layer, &format!("{indent}    "), false);
                } else {
                    println!("{indent}    {layer}: file not found");
                }
            }
        }
    }

    /// HBNX_COOKED=<CookedPCConsole> HBNX_HOST=Underwater_P HBNX_DONOR=Park_P
    /// cargo test -p hebnix-app layout_report -- --ignored --nocapture
    #[test]
    #[ignore = "reads a Rocket League install"]
    fn host_and_donor_layout() {
        let (Ok(cooked), Ok(host), Ok(donor)) = (
            std::env::var("HBNX_COOKED"),
            std::env::var("HBNX_HOST"),
            std::env::var("HBNX_DONOR"),
        ) else {
            panic!("set HBNX_COOKED, HBNX_HOST and HBNX_DONOR");
        };
        for name in [host, donor] {
            report(Path::new(&cooked), &name, "", true);
        }
    }

    /// Gives every stock map the network identity of each host in HBNX_HOSTS (comma separated)
    /// under HBNX_COOKED, in memory, and lists the pairs that fail.
    #[test]
    #[ignore = "reads a Rocket League install"]
    fn adopt_host_network_everywhere() {
        let cooked = std::path::PathBuf::from(std::env::var("HBNX_COOKED").expect("set HBNX_COOKED"));
        let hosts = std::env::var("HBNX_HOSTS").expect("set HBNX_HOSTS");
        let mut donors: Vec<String> = std::fs::read_dir(&cooked)
            .unwrap()
            .filter_map(|e| e.ok()?.file_name().to_str()?.strip_suffix(".upk").map(str::to_owned))
            .filter(|n| n.ends_with("_P") && !n.starts_with("HBNX_"))
            .collect();
        donors.sort();
        let (mut tried, mut failed, mut offline) = (0, 0, 0);
        for host in hosts.split(',') {
            let host_package = UpkPackage::load(&cooked.join(format!("{host}.upk"))).unwrap();
            for donor in donors.iter().filter(|d| !d.eq_ignore_ascii_case(host)) {
                tried += 1;
                let result = UpkPackage::load(&cooked.join(format!("{donor}.upk")))
                    .and_then(|mut p| super::adopt_host_network(&mut p, &host_package, donor, host));
                match result {
                    Ok(true) => {}
                    Ok(false) => offline += 1,
                    Err(e) => {
                        failed += 1;
                        println!("{host} <- {donor}: {e}");
                    }
                }
            }
        }
        println!("{failed} of {tried} pairs failed, {offline} offline only");
    }

    /// The Background Changer's own path on a real install, the way the app runs it:
    /// HBNX_COOKED, HBNX_STATE (its state folder), HBNX_CMD (apply, undo), HBNX_HOST and HBNX_DONOR (e.g. arena:Park_P).
    #[test]
    #[ignore = "changes a Rocket League install"]
    fn run_background_changer() {
        let get = |name: &str| std::env::var(name).ok();
        let (Some(cooked), Some(state), Some(command)) = (get("HBNX_COOKED"), get("HBNX_STATE"), get("HBNX_CMD")) else {
            panic!("set HBNX_COOKED, HBNX_STATE and HBNX_CMD");
        };
        let result = super::super::background_merger::run(
            &command,
            Path::new(&cooked),
            Path::new(&state),
            get("HBNX_HOST").as_deref(),
            get("HBNX_DONOR").as_deref(),
        );
        println!("{result:?}");
        result.unwrap();
    }

    /// HBNX_COOKED, HBNX_HOST, HBNX_DONOR and HBNX_OUT (a scratch folder, not the game's).
    #[test]
    #[ignore = "reads a Rocket League install"]
    fn stage_a_swap() {
        let get = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("set {name}"));
        let cooked = get("HBNX_COOKED");
        let out = std::path::PathBuf::from(get("HBNX_OUT"));
        assert!(!out.starts_with(&cooked), "HBNX_OUT must not be inside the game folder");
        let staged = super::stage(Path::new(&cooked), &get("HBNX_HOST"), &get("HBNX_DONOR"), &out).unwrap();
        println!("copy {} | hidden {} | stripped {}", staged.copy_name, staged.hidden, staged.stripped);
        for file in &staged.files {
            println!("  {} ({} KB)", file.display(), std::fs::metadata(file).unwrap().len() / 1024);
        }
    }
}
