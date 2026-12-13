//! What an arena has outside the pitch, sorted into groups a player can mix: the sky from one
//! map, the trees from another. Every visual object in a level is one item: a mesh, an effect,
//! a fog or a sun light. A host hides its own items of the groups it replaces; a streamed copy
//! of a source map keeps only the items of the groups it supplies.
//!
//! Anything that could take part in a match stays out of every group, so it is never hidden in
//! a host and never streamed in from a source: goals, boost pads, the pitch and its walls,
//! collision, stands, and the components of gameplay actors.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::background_merger::{Patch, is_gameplay_actor_class};
use super::upk_package::{ExportEntry, Prop, UpkPackage, strip};

/// Saved by id as a plain string, so a group can key a JSON object.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Group {
    Sky,
    Fog,
    Lighting,
    Mountains,
    Trees,
    Buildings,
    Water,
    Effects,
    Grading,
}

impl Group {
    pub const ALL: [Group; 9] = [
        Group::Sky,
        Group::Fog,
        Group::Lighting,
        Group::Mountains,
        Group::Trees,
        Group::Buildings,
        Group::Water,
        Group::Effects,
        Group::Grading,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Group::Sky => "sky",
            Group::Fog => "fog",
            Group::Lighting => "lighting",
            Group::Mountains => "mountains",
            Group::Trees => "trees",
            Group::Buildings => "buildings",
            Group::Water => "water",
            Group::Effects => "effects",
            Group::Grading => "grading",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|group| group.id() == id)
    }

    pub fn label(self) -> &'static str {
        match self {
            Group::Sky => "Sky",
            Group::Fog => "Fog & haze",
            Group::Lighting => "Sun & sky light",
            Group::Mountains => "Mountains & terrain",
            Group::Trees => "Trees & plants",
            Group::Buildings => "Buildings & city",
            Group::Water => "Water",
            Group::Effects => "Ambient effects",
            Group::Grading => "Colour grading",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Group::Sky => "Sky dome, clouds, moon and stars",
            Group::Fog => "Height fog and fog layers around the arena",
            Group::Lighting => "Sun, sky light and sun glare. Lights the cars and ball",
            Group::Mountains => "Hills, mountains, cliffs, rocks and ground outside the arena",
            Group::Trees => "Trees, bushes, grass clumps and other plants",
            Group::Buildings => "Buildings, roads, bridges, signs and city skylines",
            Group::Water => "Oceans, lakes, rivers, fountains, waterfalls and lava",
            Group::Effects => "Light beams, birds, falling leaves, snow and other ambient effects",
            Group::Grading => "The map's colour, contrast, bloom and depth of field",
        }
    }

    /// One letter per group in share codes.
    pub fn code(self) -> char {
        match self {
            Group::Sky => 's',
            Group::Fog => 'f',
            Group::Lighting => 'l',
            Group::Mountains => 'm',
            Group::Trees => 't',
            Group::Buildings => 'b',
            Group::Water => 'w',
            Group::Effects => 'e',
            Group::Grading => 'g',
        }
    }

    pub fn from_code(code: char) -> Option<Self> {
        Self::ALL.into_iter().find(|group| group.code() == code)
    }

    /// Colour grading copies WorldInfo settings into the host. Every other group streams a
    /// filtered copy of the package that holds it.
    pub fn streamed(self) -> bool {
        self != Group::Grading
    }
}

impl Serialize for Group {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.id())
    }
}

impl<'de> Deserialize<'de> for Group {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let id = String::deserialize(deserializer)?;
        Group::from_id(&id).ok_or_else(|| serde::de::Error::custom(format!("unknown scenery group {id}")))
    }
}

/// A background plan: which map supplies each group. Groups left out stay the host's own.
pub type Plan = BTreeMap<Group, String>;

const SUN_LIGHTS: &[&str] = &[
    "DirectionalLightComponent",
    "DominantDirectionalLightComponent",
    "SkyLightComponent",
    "SkyLightVolumeComponent_TA",
];
/// Point and spot lights light the pitch, cars and stands. A host keeps its own; a streamed
/// copy loses all of them so it can never light the host's arena.
const LOCAL_LIGHTS: &[&str] = &[
    "PointLightComponent",
    "SpotLightComponent",
    "PointLightComponent_TA",
    "SpotLightComponent_TA",
    "DominantSpotLightComponent",
    "DominantPointLightComponent",
];
const FOG_COMPONENTS: &[&str] = &["ExponentialHeightFogComponent", "HeightFogComponent"];

fn any(name: &str, hints: &[&str]) -> bool {
    hints.iter().any(|hint| name.contains(hint))
}

/// Pieces of the playable arena and its shell. Never hidden, never streamed in.
fn arena_piece(n: &str) -> bool {
    any(
        n,
        &[
            "goal", "field_", "field.", "field-", "cs_field", "playingfield", "playfield", "pitch",
            "soccar", "boostpad", "boost_pad", "collision", "centerpiece", "fieldwall", "fieldfloor",
            "grassfield", "stadium", "arena", "cage", "seat", "bleacher", "crowd", "stands",
            "centerwall", "staircasewall", "path_lowpoly_wall", "ball_", "circle_sprite", "egg",
            "simplicity_", "lattice", "hexshell", "netpost", "netline", "_net", "side_trim",
            "side_frame", "fieldframe", "oobfloor", "ramp", "quarterpipe", "matineecam", "adframe",
            "advert", "grass_1x1", "grass_base", "grass_side", "grass_corner", "grass_goal",
        ],
    ) || n == "net"
}

fn fog_like(n: &str) -> bool {
    any(n, &["fog", "mist", "haze", "smoke", "steam"])
}

fn sky_like(n: &str) -> bool {
    !any(n, &["skyscraper", "skyway", "skyline", "skylight"])
        && (any(n, &["skysphere", "skydome", "skybox", "sky_rift", "cloud", "moon", "aurora", "starfield", "galaxy", "nebula", "planet"])
            || n.starts_with("sky")
            || n.starts_with("sm_sky"))
}

/// The group of a mesh by its asset name; None for arena pieces and anything unrecognised,
/// which stay where they are.
pub(crate) fn mesh_group(mesh: &str) -> Option<Group> {
    let n = mesh.to_ascii_lowercase();
    if fog_like(&n) {
        return Some(Group::Fog);
    }
    if arena_piece(&n) {
        return None;
    }
    if sky_like(&n) {
        return Some(Group::Sky);
    }
    if any(&n, &["lightcone", "lightbeam", "searchlight", "godray", "sunshaft", "sunplane", "lightshaft", "spotlightbeam", "seagull", "flock", "bird", "crow", "fish", "drone", "blimp", "airplane", "propplane", "balloon"]) {
        return Some(Group::Effects);
    }
    if any(&n, &["building", "bld_", "skyscraper", "skyline", "castle", "bridge", "pier", "lighthouse", "house", "cabin", "dock", "boat", "tower", "temple", "pagoda", "condo", "motel", "office", "highrise", "shop", "hut_", "warehouse", "garage", "factory", "silo", "station"]) {
        return Some(Group::Buildings);
    }
    if (n.contains("tree") && !n.contains("street"))
        || any(&n, &["palm", "bush", "plant", "foliage", "ivy", "grass_clump", "oob_grass", "poplar", "juniper", "lombardy", "hedge", "topiary", "vine", "leaf", "leaves", "flower", "cactus", "lilypad", "kelp", "coral", "seaweed", "shrub", "fern", "garden"])
    {
        return Some(Group::Trees);
    }
    if any(&n, &["water", "ocean", "lake", "river", "pond", "moat", "waterfall", "lava", "fountain", "seawater", "_sea", "sea_"]) {
        return Some(Group::Water);
    }
    if any(&n, &["mountain", "hills", "hill_", "terrain", "landscape", "cliff", "canyon", "mesa", "dune", "rock", "island", "volcano", "crater", "glacier", "iceberg", "snowbank", "snowpile", "icicle"]) {
        return Some(Group::Mountains);
    }
    if any(&n, &["city", "road", "street", "sidewalk", "freeway", "highway", "monorail", "subway", "train", "tram", "roof", "loft", "sign", "billboard", "powerline", "antenna", "satdish", "crane", "ferris", "coaster", "scraper", "statue", "fence", "mall", "arcade"]) {
        return Some(Group::Buildings);
    }
    None
}

/// Ambient particle effects; goal, boost and ball effects stay out of every group.
fn particle_group(package: &UpkPackage, e: &ExportEntry, template: &str) -> Option<Group> {
    let mut description = template.to_ascii_lowercase();
    let mut outer = e.outer_index;
    for _ in 0..8 {
        let Some(owner) = usize::try_from(outer - 1).ok().and_then(|i| package.exports.get(i)) else {
            break;
        };
        description.push(' ');
        description.push_str(&package.name_of(owner.object_name).to_ascii_lowercase());
        outer = owner.outer_index;
    }
    if any(&description, &["boost", "explosion", "goal", "pickup", "ball", "centerpiece", "confetti", "celebration", "firework", "demolish", "replay"]) {
        return None;
    }
    Some(if fog_like(&description) { Group::Fog } else { Group::Effects })
}

fn collidable(props: &[Prop]) -> bool {
    props.iter().any(|p| {
        matches!(p.name.as_str(), "BlockRigidBody" | "CollideActors") && p.bool_value == Some(true)
    })
}

/// Patches that switch a light off.
fn light_off(e: &ExportEntry, props: &[Prop]) -> Vec<Patch> {
    let mut patches = Vec::new();
    for p in props {
        let at = e.serial_offset + p.value_offset;
        if p.tag_type == "FloatProperty" && p.name == "Brightness" {
            patches.push((at, vec![0; 4]));
        } else if p.tag_type == "StructProperty" && matches!(p.name.as_str(), "LightColor" | "LowerColor" | "UpperColor") {
            patches.push((at, vec![0; p.size.min(4)]));
        } else if p.tag_type == "BoolProperty" && p.name == "bEnabled" && p.bool_value == Some(true) {
            patches.push((at - 1, vec![0]));
        }
    }
    patches
}

/// One visual object of a level and the patches that remove it.
struct Item {
    group: Option<Group>,
    removal: Vec<Patch>,
    /// Hosts keep collidable meshes: hiding one would also take away what cars hit.
    collidable: bool,
}

fn items(package: &UpkPackage) -> Result<Vec<Item>, String> {
    let mut items = Vec::new();
    for e in &package.exports {
        let class = package.class_of(e);
        let class = strip(&class);
        let property = match class {
            "StaticMeshComponent" | "InstancedStaticMeshComponent" => Some("StaticMesh"),
            "SkeletalMeshComponent" => Some("SkeletalMesh"),
            "ParticleSystemComponent" | "LensFlareComponent" => Some("Template"),
            _ => None,
        };
        let sun = SUN_LIGHTS.contains(&class);
        let local = LOCAL_LIGHTS.contains(&class);
        let fog = FOG_COMPONENTS.contains(&class);
        if property.is_none() && !sun && !local && !fog {
            continue;
        }
        // only the level's own objects: other packages in the file are shared with the host
        if !package.asset_path(e.outer_index).starts_with("TheWorld.") {
            continue;
        }
        let owners = package.owner_classes(e);
        let gameplay = owners.iter().any(|owner| is_gameplay_actor_class(owner) || owner.contains("FXActor"));
        let props = package.parse_props(e);
        if let Some(property) = property {
            let Some(p) = props.iter().find(|p| p.name == property && p.tag_type == "ObjectProperty") else {
                continue;
            };
            let at = e.serial_offset + p.value_offset;
            let reference = package.read_int(at)?;
            if reference == 0 {
                continue;
            }
            let asset = package.obj_name(reference);
            let asset = strip(&asset);
            let group = if gameplay {
                None
            } else if class == "LensFlareComponent" {
                Some(Group::Lighting)
            } else if class == "ParticleSystemComponent" {
                particle_group(package, e, asset)
            } else {
                mesh_group(asset)
            };
            items.push(Item { group, removal: vec![(at, vec![0; 4])], collidable: collidable(&props) });
        } else if fog {
            let removal = props
                .iter()
                .filter(|p| p.tag_type == "FloatProperty" && matches!(p.name.as_str(), "FogDensity" | "FogMaxOpacity"))
                .map(|p| (e.serial_offset + p.value_offset, vec![0; 4]))
                .collect();
            items.push(Item { group: Some(Group::Fog), removal, collidable: false });
        } else {
            items.push(Item {
                group: (sun && !gameplay).then_some(Group::Lighting),
                removal: light_off(e, &props),
                collidable: false,
            });
        }
    }
    Ok(items)
}

/// What a package holds of each group, as a streamed copy would keep it.
pub(crate) fn group_counts(package: &UpkPackage) -> Result<BTreeMap<Group, u32>, String> {
    let mut counts = BTreeMap::new();
    for item in items(package)? {
        if let Some(group) = item.group.filter(|_| !item.removal.is_empty()) {
            *counts.entry(group).or_default() += 1;
        }
    }
    Ok(counts)
}

/// The host's own items of `groups`, removed. Collidable meshes stay.
pub(crate) fn hide_patches(package: &UpkPackage, groups: &BTreeSet<Group>) -> Result<Vec<Patch>, String> {
    Ok(items(package)?
        .into_iter()
        .filter(|item| !item.collidable && item.group.is_some_and(|group| groups.contains(&group)))
        .flat_map(|item| item.removal)
        .collect())
}

/// Everything in a source copy that is not one of `groups`, removed.
pub(crate) fn keep_patches(package: &UpkPackage, groups: &BTreeSet<Group>) -> Result<Vec<Patch>, String> {
    Ok(items(package)?
        .into_iter()
        .filter(|item| !item.group.is_some_and(|group| groups.contains(&group)))
        .flat_map(|item| item.removal)
        .collect())
}

fn visual_world_property(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    any(
        &n,
        &[
            "fog", "scene_", "ambient", "environment", "colorgrading", "colourgrading", "postprocess",
            "bloom", "dof", "depthoffield", "motionblur", "tonemap", "lut", "exposure", "sky", "sun",
            "lightmass",
        ],
    )
}

/// One colour grading value of a WorldInfo: where its bytes are and what they hold.
struct GradingValue {
    /// "Name", or "DefaultPostProcessSettings.Name" inside the post process settings
    key: String,
    tag_type: String,
    size: usize,
    /// Image offset of the value; a bool's byte sits just before it
    at: usize,
    bool_value: Option<bool>,
}

const COPIED_TYPES: &[&str] = &["BoolProperty", "FloatProperty", "IntProperty", "StructProperty", "ByteProperty"];

fn grading_values(package: &UpkPackage) -> Vec<GradingValue> {
    let Some(world) = package.exports.iter().find(|e| strip(&package.class_of(e)) == "WorldInfo") else {
        return Vec::new();
    };
    let mut values = Vec::new();
    for p in object_props(package, world) {
        let at = world.serial_offset + p.value_offset;
        if p.tag_type == "StructProperty" && p.name == "DefaultPostProcessSettings" {
            if let Ok((nested, _)) = package.nested_props(at, at + p.size) {
                values.extend(nested.into_iter().filter(|n| COPIED_TYPES.contains(&n.tag_type.as_str())).map(|n| {
                    GradingValue {
                        key: format!("{}.{}", p.name, n.name),
                        tag_type: n.tag_type,
                        size: n.size,
                        at: n.value_offset,
                        bool_value: n.bool_value,
                    }
                }));
            }
        } else if visual_world_property(&p.name) && COPIED_TYPES.contains(&p.tag_type.as_str()) {
            values.push(GradingValue { key: p.name, tag_type: p.tag_type, size: p.size, at, bool_value: p.bool_value });
        }
    }
    values
}

/// The colour grading values a map has, as "key:type:size". A grading source works for a
/// host when the two share at least one.
pub(crate) fn grading_properties(package: &UpkPackage) -> Vec<String> {
    let mut keys: Vec<String> =
        grading_values(package).into_iter().map(|v| format!("{}:{}:{}", v.key, v.tag_type, v.size)).collect();
    keys.sort();
    keys.dedup();
    keys
}

/// Patches that give `host` the colour grading of `source`: every value both have in the same
/// shape takes the source's bytes.
pub(crate) fn grading_patches(host: &UpkPackage, source: &UpkPackage) -> Result<Vec<Patch>, String> {
    let wanted: BTreeMap<String, GradingValue> =
        grading_values(source).into_iter().map(|v| (v.key.clone(), v)).collect();
    let mut patches = Vec::new();
    for value in grading_values(host) {
        let Some(from) = wanted.get(&value.key) else {
            continue;
        };
        if from.tag_type != value.tag_type || from.size != value.size {
            continue;
        }
        if value.tag_type == "BoolProperty" {
            patches.push((value.at - 1, vec![u8::from(from.bool_value.unwrap_or(false))]));
        } else {
            let bytes = source.image.get(from.at..from.at + from.size).ok_or("A colour grading value is outside its map")?;
            patches.push((value.at, bytes.to_vec()));
        }
    }
    Ok(patches)
}

/// A streaming slot of a level: the LevelStreaming export and the package name it loads.
#[derive(Clone, Debug)]
pub(crate) struct Slot {
    pub export: usize,
    pub name_index: usize,
    /// FName number of the package name: 0 for none, n for "<name>_<n - 1>".
    pub number: i32,
    /// Image offset of the PackageName value (name index, then number).
    pub value_at: usize,
    pub always_loaded: bool,
}

impl Slot {
    /// The package file the slot loads, without extension.
    pub fn package(&self, package: &UpkPackage) -> String {
        let base = &package.names[self.name_index];
        if self.number > 0 { format!("{base}_{}", self.number - 1) } else { base.clone() }
    }
}

/// The property stream of an object that leads with a net index, else the scanned properties.
fn object_props(package: &UpkPackage, e: &ExportEntry) -> Vec<Prop> {
    package
        .net_index_offset(e)
        .and_then(|at| package.props_from(e, at + 4 - e.serial_offset).ok())
        .map(|(props, _)| props)
        .unwrap_or_else(|| package.parse_props(e))
}

/// The level's streaming slots.
pub(crate) fn slots(package: &UpkPackage) -> Vec<Slot> {
    let mut slots = Vec::new();
    for (index, e) in package.exports.iter().enumerate() {
        let class = package.class_of(e);
        let class = strip(&class);
        if !class.starts_with("LevelStreaming") || e.serial_size == 0 {
            continue;
        }
        let Some(p) = object_props(package, e)
            .into_iter()
            .find(|p| p.name == "PackageName" && p.tag_type == "NameProperty" && p.size == 8)
        else {
            continue;
        };
        let value_at = e.serial_offset + p.value_offset;
        let (Ok(name), Ok(number)) = (package.read_int(value_at), package.read_int(value_at + 4)) else {
            continue;
        };
        if let Ok(name_index) = usize::try_from(name) {
            if name_index < package.names.len() && number >= 0 {
                slots.push(Slot {
                    export: index,
                    name_index,
                    number,
                    value_at,
                    always_loaded: class == "LevelStreamingAlwaysLoaded",
                });
            }
        }
    }
    slots
}

/// Sound-only slots: taking one over costs the arena its ambient sound and nothing it shows.
pub(crate) fn audio_slot(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    any(&n, &["sfx", "audio", "sound"])
}

/// Slots holding things a player sees.
pub(crate) fn visible_slot(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    !any(&n, &["sfx", "audio", "sound", "ambient", "tutorial"])
}

/// How many more streaming slots `add_stream` can give this level.
pub(crate) fn extra_stream_capacity(package: &UpkPackage) -> usize {
    let template = slots(package).into_iter().any(|slot| slot.always_loaded);
    if !template || streaming_levels(package).is_err() {
        return 0;
    }
    package
        .exports
        .iter()
        .filter(|e| e.class_index == 0 && e.serial_size == 0 && strip(&package.name_of(e.object_name)) == "None")
        .count()
        .min(7)
}

/// WorldInfo's index and its StreamingLevels property, read from the real property stream
/// (after the actor's state frame and net index).
fn streaming_levels(package: &UpkPackage) -> Result<(usize, Prop), String> {
    let (index, world) = package
        .exports
        .iter()
        .enumerate()
        .find(|(_, e)| strip(&package.class_of(e)) == "WorldInfo")
        .ok_or("This map has no WorldInfo")?;
    let at = package.net_index_offset(world).ok_or("This map's WorldInfo could not be read")?;
    let (props, _) = package.props_from(world, at + 4 - world.serial_offset)?;
    let prop = props
        .into_iter()
        .find(|p| p.name == "StreamingLevels" && p.tag_type == "ArrayProperty")
        .ok_or("This map's WorldInfo lists no streaming levels")?;
    let count = package.read_int(world.serial_offset + prop.value_offset)?;
    if usize::try_from(count).ok().map(|n| 4 + n * 4) != Some(prop.size) {
        return Err("This map's streaming level list has an unexpected size".into());
    }
    Ok((index, prop))
}

/// Adds a streaming slot that always loads package `name_index` with FName number `number`
/// ("<name>_<number - 1>"): a copy of an existing always-loaded slot in a stripped export
/// entry, appended to WorldInfo's StreamingLevels. Call after every other edit to the level,
/// since WorldInfo moves to the end of the package.
pub(crate) fn add_stream(package: &mut UpkPackage, name_index: usize, number: i32) -> Result<(), String> {
    let template = slots(package)
        .into_iter()
        .find(|slot| slot.always_loaded)
        .ok_or("This map has no always-loaded streaming slot to copy")?
        .export;
    let slot = package.clone_into_empty_export(template)?;
    let e = package.exports[slot].clone();
    let at = package.net_index_offset(&e).ok_or("The new streaming slot could not be read")?;
    let name = slots(package)
        .into_iter()
        .find(|s| s.export == slot)
        .ok_or("The new streaming slot has no package name")?;
    package.patch_i32(name.value_at, i32::try_from(name_index).map_err(|_| "Name index too large")?)?;
    package.patch_i32(name.value_at + 4, number)?;
    // the server never names it, and it must not share the template's net index
    package.patch_i32(at, -1)?;

    let (world_index, list) = streaming_levels(package)?;
    let world = package.exports[world_index].clone();
    let mut payload = package
        .image
        .get(world.serial_offset..world.serial_offset + world.serial_size)
        .ok_or("WorldInfo is outside the package")?
        .to_vec();
    let count = i32::from_le_bytes(payload[list.value_offset..list.value_offset + 4].try_into().unwrap());
    let end = list.value_offset + list.size;
    payload.splice(end..end, (slot as i32 + 1).to_le_bytes());
    payload[list.value_offset..list.value_offset + 4].copy_from_slice(&(count + 1).to_le_bytes());
    let size_at = list.tag_offset + 16;
    payload[size_at..size_at + 4].copy_from_slice(&((list.size + 4) as i32).to_le_bytes());
    package.replace_export_payload(world_index, &payload)
}

/// Checks a finished level streams what it should: every slot's package name.
pub(crate) fn streamed_packages(package: &UpkPackage) -> Result<Vec<String>, String> {
    let (_, list) = streaming_levels(package)?;
    let world = package
        .exports
        .iter()
        .find(|e| strip(&package.class_of(e)) == "WorldInfo")
        .ok_or("This map has no WorldInfo")?;
    let count = package.read_int(world.serial_offset + list.value_offset)?;
    let slots = slots(package);
    let mut names = Vec::new();
    for k in 0..usize::try_from(count).unwrap_or(0) {
        let reference = package.read_int(world.serial_offset + list.value_offset + 4 + k * 4)?;
        let slot = slots
            .iter()
            .find(|s| s.export as i32 + 1 == reference)
            .ok_or("A streaming level entry could not be read")?;
        names.push(slot.package(package));
    }
    Ok(names)
}
