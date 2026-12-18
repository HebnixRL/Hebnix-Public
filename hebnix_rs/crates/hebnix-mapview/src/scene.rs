//! A map as the viewer draws it: every placed static mesh with its world transform and
//! scenery group, the meshes they use, and the map's sun, sky light and fog.
//!
//! Items follow Hebnix's background swapper: only the level's own objects count, components
//! of gameplay actors are never in a group, and collidable meshes are marked because a host
//! keeps them when it hides a group.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::groups::{self, Group};
use crate::mesh::{self, MeshData};
use crate::{lightmap, particle, texture};
use crate::upk::{Export, Package, Prop, strip};

/// Row-vector affine transform, UE3 style: world = [x y z 1] · [r0; r1; r2; t].
pub type Mat = [f32; 12];

const IDENTITY: Mat = [1., 0., 0., 0., 1., 0., 0., 0., 1., 0., 0., 0.];

#[derive(Serialize)]
pub struct Item {
    /// Index into `Scene::meshes`.
    pub mesh: usize,
    pub m: Mat,
    /// Scenery group id; None for arena pieces and anything unrecognised.
    pub g: Option<&'static str>,
    /// Hosts keep collidable meshes when they hide a group.
    pub col: bool,
    /// Owning actor's name.
    pub actor: String,
    pub class: String,
    /// Package the item came from (the map or one of its sublevels).
    pub pkg: String,
    /// Index into `Scene::materials` for each of the mesh's sections.
    pub mats: Vec<usize>,
    /// Baked lighting, when the level was lit with it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lm: Option<LightMapInfo>,
}

#[derive(Serialize, Clone)]
pub struct LightMapInfo {
    /// 1: per-vertex samples at `off` in the vertex section; 2: atlas textures `tex`.
    pub kind: u8,
    /// Scales of the average-colour and directional-maximum coefficients.
    pub s0: [f32; 3],
    pub s1: [f32; 3],
    pub tex: [i32; 2],
    /// Atlas coordinate scale (u, v) and bias (u, v).
    pub uv: [f32; 4],
    pub off: usize,
}

#[derive(Serialize, Clone, Copy, PartialEq)]
pub struct MaterialInfo {
    /// Index into `Scene::textures`, or -1 for none.
    pub tex: i32,
    pub masked: bool,
    pub translucent: bool,
    /// Adds light instead of covering what is behind.
    pub additive: bool,
    pub unlit: bool,
    /// `tex` is a mask or gradient that shapes the surface; the colour is `color`.
    pub mask: bool,
    /// Tint from the material's colour parameters, if it has one.
    pub color: Option<[f32; 3]>,
    /// Fake-light colour of unlit materials.
    pub light: Option<[f32; 3]>,
}

/// An ambient particle emitter placed in the level.
#[derive(Serialize)]
pub struct ParticleInfo {
    pub g: &'static str,
    /// Component to world transform.
    pub m: Mat,
    /// Index into `Scene::materials`.
    pub mat: usize,
    pub actor: String,
    #[serde(flatten)]
    pub emitter: particle::Emitter,
}

#[derive(Serialize)]
pub struct TextureInfo {
    pub name: String,
    /// 1 DXT1, 3 DXT3, 5 DXT5, 7 BC7, 8 RGBA8
    pub format: u32,
    /// Largest level first: width, height, byte offset and length in the texture blob.
    pub mips: Vec<[usize; 4]>,
}

#[derive(Serialize)]
pub struct SectionInfo {
    /// Byte offset of its first index in the index section.
    pub idx: usize,
    pub count: usize,
}

#[derive(Serialize, Clone, Default)]
pub struct Light {
    /// Unit vector pointing from the scene toward the light.
    pub dir: Option<[f32; 3]>,
    pub color: [f32; 3],
    pub brightness: f32,
    /// A dominant light is applied live in game, so it is missing from the lightmaps.
    pub dominant: bool,
}

/// Unreal 3 exponential height fog, with the component's own values.
#[derive(Serialize, Clone, Default)]
pub struct Fog {
    pub density: f32,
    /// World height of the fog layer.
    pub height: f32,
    pub falloff: f32,
    pub start: f32,
    pub max_opacity: f32,
    /// Colour looking away from the sun, and its brightness.
    pub color: [f32; 3],
    pub brightness: f32,
    /// Colour looking toward the sun, and its brightness.
    pub inscatter: [f32; 3],
    pub inscatter_brightness: f32,
    /// Degrees from the sun at which the fog has turned fully to the opposite colour.
    pub terminator: f32,
}

/// The map's post-processing: colour grading and bloom, as Unreal 3's uber post process
/// applies them.
#[derive(Serialize, Clone)]
pub struct Grading {
    pub shadows: [f32; 3],
    pub highlights: [f32; 3],
    pub midtones: [f32; 3],
    pub desaturation: f32,
    pub bloom: bool,
    pub bloom_scale: f32,
    pub bloom_threshold: f32,
    pub bloom_tint: [f32; 3],
}

impl Default for Grading {
    fn default() -> Self {
        Self {
            shadows: [0.0, 0.0, -0.003_921_569],
            highlights: [1.0; 3],
            midtones: [1.0; 3],
            desaturation: 0.0,
            bloom: true,
            bloom_scale: 1.0,
            bloom_threshold: 1.0,
            bloom_tint: [1.0; 3],
        }
    }
}

#[derive(Serialize, Default)]
pub struct Env {
    pub sun: Option<Light>,
    pub sky: Option<Light>,
    pub sky_lower: Option<Light>,
    pub fog: Option<Fog>,
    pub grading: Grading,
}

#[derive(Serialize)]
pub struct MeshInfo {
    pub name: String,
    pub verts: usize,
    pub tris: usize,
    /// Byte offsets into the vertex section: positions (f32 xyz), normals (u8 xyzw), UVs and
    /// lightmap UVs (f16 uv).
    pub pos: usize,
    pub nrm: usize,
    pub uv: usize,
    pub uv2: usize,
    /// Byte offset of the u32 indices in the index section.
    pub idx: usize,
    pub sections: Vec<SectionInfo>,
}

#[derive(Serialize)]
pub struct Scene {
    pub map: String,
    pub packages: Vec<String>,
    pub meshes: Vec<MeshInfo>,
    pub items: Vec<Item>,
    pub env: Env,
    /// Items per group, counting particle systems and lights as Hebnix does.
    pub groups: HashMap<&'static str, u32>,
    pub warnings: Vec<String>,
    /// Length of the vertex section at the start of `geometry`; the index section follows.
    pub vertex_bytes: usize,
    pub materials: Vec<MaterialInfo>,
    pub textures: Vec<TextureInfo>,
    pub particles: Vec<ParticleInfo>,
    #[serde(skip)]
    pub geometry: Vec<u8>,
    #[serde(skip)]
    pub texture_data: Vec<u8>,
}

// ---------- math ----------

fn rotator(pitch: i32, yaw: i32, roll: i32) -> [[f32; 3]; 3] {
    let k = std::f32::consts::PI * 2.0 / 65536.0;
    let (sp, cp) = (pitch as f32 * k).sin_cos();
    let (sy, cy) = (yaw as f32 * k).sin_cos();
    let (sr, cr) = (roll as f32 * k).sin_cos();
    [
        [cp * cy, cp * sy, sp],
        [sr * sp * cy - cr * sy, sr * sp * sy + cr * cy, -sr * cp],
        [-(cr * sp * cy + sr * sy), cy * sr - cr * sp * sy, cr * cp],
    ]
}

fn srt(scale: [f32; 3], rot: [i32; 3], loc: [f32; 3]) -> Mat {
    let r = rotator(rot[0], rot[1], rot[2]);
    let mut m = [0.0; 12];
    for i in 0..3 {
        for j in 0..3 {
            m[i * 3 + j] = r[i][j] * scale[i];
        }
    }
    m[9..12].copy_from_slice(&loc);
    m
}

/// `a` then `b`: a point goes through `a` first.
fn mul(a: &Mat, b: &Mat) -> Mat {
    let mut m = [0.0; 12];
    for i in 0..4 {
        for j in 0..3 {
            let mut v = a[i * 3] * b[j] + a[i * 3 + 1] * b[3 + j] + a[i * 3 + 2] * b[6 + j];
            if i == 3 {
                v += b[9 + j];
            }
            m[i * 3 + j] = v;
        }
    }
    m
}

// ---------- property access ----------

struct Props<'a> {
    p: &'a Package,
    list: Vec<Prop>,
}

impl<'a> Props<'a> {
    fn of(p: &'a Package, e: &Export) -> Self {
        Self { p, list: p.props(e).map(|(l, _)| l).unwrap_or_default() }
    }
    fn get(&self, name: &str) -> Option<&Prop> {
        self.list.iter().find(|x| x.name == name && x.array_index == 0)
    }
    fn f32(&self, name: &str) -> Option<f32> {
        self.get(name).filter(|x| x.tag_type == "FloatProperty").and_then(|x| self.p.f32_at(x.at))
    }
    fn obj(&self, name: &str) -> Option<i32> {
        self.get(name).filter(|x| x.tag_type == "ObjectProperty").and_then(|x| self.p.i32_at(x.at))
    }
    fn bool(&self, name: &str) -> Option<bool> {
        self.get(name).and_then(|x| x.bool_value)
    }
    fn vec3(&self, name: &str) -> Option<[f32; 3]> {
        let x = self.get(name).filter(|x| x.tag_type == "StructProperty" && x.size == 12)?;
        Some([self.p.f32_at(x.at)?, self.p.f32_at(x.at + 4)?, self.p.f32_at(x.at + 8)?])
    }
    fn rot(&self, name: &str) -> Option<[i32; 3]> {
        let x = self.get(name).filter(|x| x.tag_type == "StructProperty" && x.size == 12)?;
        Some([self.p.i32_at(x.at)?, self.p.i32_at(x.at + 4)?, self.p.i32_at(x.at + 8)?])
    }
    /// A `Color` struct (stored B, G, R, A) as linear-ish 0..1 RGB.
    fn color(&self, name: &str) -> Option<[f32; 3]> {
        let x = self.get(name).filter(|x| x.tag_type == "StructProperty" && x.size == 4)?;
        let b = self.p.image.get(x.at..x.at + 4)?;
        Some([b[2] as f32 / 255.0, b[1] as f32 / 255.0, b[0] as f32 / 255.0])
    }
    fn array(&self, name: &str) -> Vec<i32> {
        let Some(x) = self.get(name).filter(|x| x.tag_type == "ArrayProperty") else { return Vec::new() };
        let n = self.p.i32_at(x.at).unwrap_or(0).max(0) as usize;
        if 4 + n * 4 != x.size {
            return Vec::new();
        }
        (0..n).filter_map(|i| self.p.i32_at(x.at + 4 + i * 4)).collect()
    }
}

/// The persistent level's post-process settings, the values Hebnix swaps as colour grading.
fn grading(p: &Package) -> Grading {
    let mut g = Grading::default();
    let Some(world) = p.exports.iter().find(|e| strip(&p.class_of(e)) == "WorldInfo") else { return g };
    let props = Props::of(p, world);
    let Some(x) = props.get("DefaultPostProcessSettings").filter(|x| x.tag_type == "StructProperty") else { return g };
    let Some((list, _)) = p.props_at(x.at, x.at + x.size) else { return g };
    let s = Props { p, list };
    // each value has an override flag, on unless the level turned it off
    let on = |name: &str| s.bool(&format!("bOverride_{name}")) != Some(false);
    let finite = |v: [f32; 3]| v.iter().all(|c| c.is_finite()).then_some(v);
    if let Some(v) = s.vec3("Scene_Shadows").and_then(finite).filter(|_| on("Scene_Shadows")) {
        g.shadows = v;
    }
    if let Some(v) = s.vec3("Scene_HighLights").and_then(finite).filter(|_| on("Scene_HighLights")) {
        g.highlights = v.map(|c| c.max(0.05));
    }
    if let Some(v) = s.vec3("Scene_MidTones").and_then(finite).filter(|_| on("Scene_MidTones")) {
        g.midtones = v.map(|c| c.max(0.05));
    }
    if let Some(v) = s.f32("Scene_Desaturation").filter(|v| v.is_finite() && on("Scene_Desaturation")) {
        g.desaturation = v.clamp(0.0, 1.0);
    }
    if let Some(v) = s.bool("bEnableBloom").filter(|_| on("EnableBloom")) {
        g.bloom = v;
    }
    if let Some(v) = s.f32("Bloom_Scale").filter(|v| v.is_finite() && on("Bloom_Scale")) {
        g.bloom_scale = v.max(0.0);
    }
    if let Some(v) = s.f32("Bloom_Threshold").filter(|v| v.is_finite() && on("Bloom_Threshold")) {
        g.bloom_threshold = v.max(0.0);
    }
    if let Some(v) = s.color("Bloom_Tint").filter(|_| on("Bloom_Tint")) {
        g.bloom_tint = v;
    }
    g
}

/// Startup.upk holds the shared effects textures (light beams, fog sheets, clouds, grass)
/// that maps import without carrying. It is large, so it stays loaded only while maps are
/// being opened and is dropped a minute after the last one.
fn shared(cooked: &Path) -> Option<Arc<Package>> {
    type Cache = Option<(PathBuf, Arc<Package>, Instant)>;
    static CACHE: Mutex<Cache> = Mutex::new(None);
    static REAPER: OnceLock<()> = OnceLock::new();
    let path = file_path(cooked, "Startup", "upk")?;
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, pkg, used)) = cache.as_mut() {
        if *at == path {
            *used = Instant::now();
            return Some(pkg.clone());
        }
    }
    *cache = None;
    let pkg = Arc::new(Package::load(&path).ok()?);
    *cache = Some((path, pkg.clone(), Instant::now()));
    REAPER.get_or_init(|| {
        std::thread::spawn(|| loop {
            std::thread::sleep(Duration::from_secs(15));
            let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
            if cache.as_ref().is_some_and(|(_, _, used)| used.elapsed() > Duration::from_secs(60)) {
                *cache = None;
            }
        });
    });
    Some(pkg)
}

fn export(p: &Package, r: i32) -> Option<&Export> {
    usize::try_from(r - 1).ok().and_then(|i| p.exports.get(i))
}

// ---------- loading ----------

/// Case-insensitive file lookup in the cooked folder.
pub fn package_path(cooked: &Path, name: &str) -> Option<std::path::PathBuf> {
    file_path(cooked, name, "upk")
}

pub fn file_path(cooked: &Path, name: &str, extension: &str) -> Option<std::path::PathBuf> {
    let want = format!("{}.{extension}", name.to_ascii_lowercase());
    let exact = cooked.join(format!("{name}.{extension}"));
    if exact.is_file() {
        return Some(exact);
    }
    std::fs::read_dir(cooked).ok()?.flatten().find_map(|entry| {
        let file = entry.file_name();
        (file.to_string_lossy().to_ascii_lowercase() == want).then(|| entry.path())
    })
}

/// The visible sublevels a map streams in.
fn sublevels(p: &Package) -> Vec<String> {
    let mut out = Vec::new();
    for e in &p.exports {
        if !strip(&p.class_of(e)).starts_with("LevelStreaming") {
            continue;
        }
        let props = Props::of(p, e);
        let Some(x) = props.get("PackageName").filter(|x| x.tag_type == "NameProperty") else { continue };
        let (Some(index), Some(number)) = (p.i32_at(x.at), p.i32_at(x.at + 4)) else { continue };
        let Some(base) = usize::try_from(index).ok().and_then(|i| p.names.get(i)) else { continue };
        let name = if number > 0 { format!("{base}_{}", number - 1) } else { base.clone() };
        if groups::visible_slot(&name) && !out.iter().any(|n: &String| n.eq_ignore_ascii_case(&name)) {
            out.push(name);
        }
    }
    out
}

struct Builder {
    meshes: Vec<MeshInfo>,
    vertices: Vec<u8>,
    indices: Vec<u8>,
    /// (package index, export index) → mesh index; None when the mesh could not be read
    parsed: HashMap<(usize, usize), Option<usize>>,
    items: Vec<Item>,
    env: Env,
    groups: HashMap<&'static str, u32>,
    failed: usize,
    /// Per mesh: the package it lives in and its sections' stored materials.
    mesh_sections: Vec<(usize, Vec<mesh::Section>)>,
    materials: Vec<MaterialInfo>,
    textures: Vec<TextureInfo>,
    texture_data: Vec<u8>,
    /// (package, export) → texture index, -1 when unreadable
    texture_index: HashMap<(usize, usize), i32>,
    particles: Vec<ParticleInfo>,
}

impl Builder {
    fn add_mesh(&mut self, package: usize, data: MeshData) -> usize {
        let pos = self.vertices.len();
        for v in &data.positions {
            self.vertices.extend_from_slice(&v.to_le_bytes());
        }
        // normals and UVs are 4 bytes per vertex, so the section stays 4-byte aligned
        let nrm = self.vertices.len();
        self.vertices.extend_from_slice(&data.normals);
        let uv = self.vertices.len();
        for h in &data.uvs {
            self.vertices.extend_from_slice(&h.to_le_bytes());
        }
        let uv2 = self.vertices.len();
        for h in &data.lightmap_uvs {
            self.vertices.extend_from_slice(&h.to_le_bytes());
        }
        let idx = self.indices.len();
        for i in &data.indices {
            self.indices.extend_from_slice(&i.to_le_bytes());
        }
        let sections = data
            .sections
            .iter()
            .map(|s| SectionInfo { idx: idx + s.first_index * 4, count: s.index_count })
            .collect();
        self.meshes.push(MeshInfo {
            name: data.name,
            verts: data.positions.len() / 3,
            tris: data.indices.len() / 3,
            pos,
            nrm,
            uv,
            uv2,
            idx,
            sections,
        });
        self.mesh_sections.push((package, data.sections));
        self.meshes.len() - 1
    }

    fn texture(&mut self, pkgs: &[&Package], cooked: &Path, key: (usize, usize)) -> i32 {
        if let Some(&i) = self.texture_index.get(&key) {
            return i;
        }
        let p = pkgs[key.0];
        let e = &p.exports[key.1];
        let lightmap = strip(&p.class_of(e)).starts_with("LightMap");
        let edge = if lightmap { texture::LIGHTMAP_EDGE } else { texture::MAX_EDGE };
        let index = match texture::read(p, e, cooked, edge) {
            Some(t) => {
                let mut mips = Vec::with_capacity(t.mips.len());
                for mip in &t.mips {
                    let off = self.texture_data.len();
                    self.texture_data.extend_from_slice(&mip.data);
                    while self.texture_data.len() % 4 != 0 {
                        self.texture_data.push(0);
                    }
                    mips.push([mip.width, mip.height, off, mip.data.len()]);
                }
                self.textures.push(TextureInfo { name: p.name(e.name), format: t.format as u32, mips });
                self.textures.len() as i32 - 1
            }
            None => -1,
        };
        self.texture_index.insert(key, index);
        index
    }

    fn material(&mut self, info: MaterialInfo) -> usize {
        match self.materials.iter().position(|m| *m == info) {
            Some(i) => i,
            None => {
                self.materials.push(info);
                self.materials.len() - 1
            }
        }
    }

    fn count(&mut self, g: Option<Group>) {
        if let Some(g) = g {
            *self.groups.entry(g.id()).or_default() += 1;
        }
    }
}

/// A component's world transform: its own, then its actor's. Collection actors hold absolute
/// component transforms.
fn component_world(props: &Props, owner: Option<&Props>, owner_class: &str) -> Mat {
    let scale = props.f32("Scale").unwrap_or(1.0);
    let s3 = props.vec3("Scale3D").unwrap_or([1.0; 3]);
    let local = srt(
        [s3[0] * scale, s3[1] * scale, s3[2] * scale],
        props.rot("Rotation").unwrap_or([0; 3]),
        props.vec3("Translation").unwrap_or([0.0; 3]),
    );
    match owner {
        Some(o) if !owner_class.contains("CollectionActor") => {
            let ds = o.f32("DrawScale").unwrap_or(1.0);
            let d3 = o.vec3("DrawScale3D").unwrap_or([1.0; 3]);
            let actor = srt(
                [d3[0] * ds, d3[1] * ds, d3[2] * ds],
                o.rot("Rotation").unwrap_or([0; 3]),
                o.vec3("Location").unwrap_or([0.0; 3]),
            );
            mul(&local, &actor)
        }
        _ => mul(&local, &IDENTITY),
    }
}

/// A particle component's vector and colour parameters by lower-case name (leaf colours and
/// the like that its emitters read).
fn particle_params(p: &Package, props: &Props) -> HashMap<String, [f32; 3]> {
    let mut out = HashMap::new();
    let Some(list) = props.get("InstanceParameters").filter(|x| x.tag_type == "ArrayProperty") else { return out };
    let n = p.i32_at(list.at).unwrap_or(0).max(0);
    let end = list.at + list.size;
    let mut at = list.at + 4;
    for _ in 0..n.min(64) {
        let Some((entry, next)) = p.props_at(at, end) else { break };
        let e = Props { p, list: entry };
        let name = e.get("Name").and_then(|x| p.i32_at(x.at)).and_then(|i| p.names.get(usize::try_from(i).ok()?).cloned());
        if let Some(name) = name {
            if let Some(v) = e.vec3("Vector") {
                out.insert(name.to_ascii_lowercase(), v);
            } else if let Some(c) = e.color("Color") {
                out.insert(name.to_ascii_lowercase(), c);
            } else if let Some(s) = e.f32("Scalar") {
                out.insert(name.to_ascii_lowercase(), [s; 3]);
            }
        }
        at = next;
    }
    out
}

/// Resolve a StaticMesh reference to (package index, export index), following imports by name
/// into the other packages of the map.
fn find_mesh(pkgs: &[Package], pi: usize, r: i32) -> Option<(usize, usize)> {
    let p = &pkgs[pi];
    if r > 0 {
        return Some((pi, r as usize - 1));
    }
    let name = p.obj_name(r);
    pkgs.iter().enumerate().find_map(|(qi, q)| {
        q.exports
            .iter()
            .position(|e| e.serial_size > 0 && q.name(e.name) == name && q.class_of(e) == "StaticMesh")
            .map(|ei| (qi, ei))
    })
}

pub fn load(cooked: &Path, map: &str) -> Result<Scene, String> {
    let main = package_path(cooked, map).ok_or_else(|| format!("{map}.upk is not in the game folder"))?;
    let mut pkgs = vec![Package::load(&main)?];
    let mut names = vec![map.to_string()];
    let mut warnings = Vec::new();
    for sub in sublevels(&pkgs[0]) {
        match package_path(cooked, &sub).map(|path| Package::load(&path)) {
            Some(Ok(p)) => {
                pkgs.push(p);
                names.push(sub);
            }
            Some(Err(e)) => warnings.push(format!("{sub}: {e}")),
            None => {}
        }
    }

    let mut b = Builder {
        meshes: Vec::new(),
        vertices: Vec::new(),
        indices: Vec::new(),
        parsed: HashMap::new(),
        items: Vec::new(),
        env: Env::default(),
        groups: HashMap::new(),
        failed: 0,
        mesh_sections: Vec::new(),
        materials: Vec::new(),
        textures: Vec::new(),
        texture_data: Vec::new(),
        texture_index: HashMap::new(),
        particles: Vec::new(),
    };
    b.env.grading = grading(&pkgs[0]);
    let startup = shared(cooked);
    let all: Vec<&Package> = pkgs.iter().chain(startup.as_deref()).collect();
    let mut resolver = texture::Resolver::new(&all);

    for pi in 0..pkgs.len() {
        let p = &pkgs[pi];
        // light matrices stored after each light collector's properties
        let mut light_mats: HashMap<i32, usize> = HashMap::new();
        for (ei, e) in p.exports.iter().enumerate() {
            if strip(&p.class_of(e)) != "StaticLightCollectionActor" {
                continue;
            }
            let Some((props, end)) = p.props(e) else { continue };
            let list = Props { p, list: props }.array("LightComponents");
            if end + list.len() * 64 == e.serial_offset + e.serial_size {
                for (k, comp) in list.into_iter().enumerate() {
                    light_mats.insert(comp, end + k * 64);
                }
            }
            let _ = ei;
        }

        for (ei, e) in p.exports.iter().enumerate() {
            if e.serial_size == 0 {
                continue;
            }
            let class = p.class_of(e);
            let class = strip(&class);
            let is_mesh = class.ends_with("StaticMeshComponent") || class == "InteractiveFoliageComponent";
            let is_light = matches!(class, "DirectionalLightComponent" | "DominantDirectionalLightComponent" | "SkyLightComponent");
            let is_fog = matches!(class, "ExponentialHeightFogComponent" | "HeightFogComponent");
            let is_particle = matches!(class, "ParticleSystemComponent" | "LensFlareComponent");
            if !(is_mesh || is_light || is_fog || is_particle) {
                continue;
            }
            // only the level's own objects
            if !p.path(e.outer_index).starts_with("TheWorld.") {
                continue;
            }
            let owner = export(p, e.outer_index);
            let owner_class = owner.map(|o| p.class_of(o)).unwrap_or_default();
            let mut gameplay = false;
            let mut outer = e.outer_index;
            for _ in 0..16 {
                let Some(o) = export(p, outer) else { break };
                if groups::gameplay_actor_class(&p.class_of(o)) {
                    gameplay = true;
                }
                outer = o.outer_index;
            }
            let props = Props::of(p, e);

            if is_light || is_fog {
                if gameplay {
                    continue;
                }
                if is_fog {
                    b.count(Some(Group::Fog));
                    if b.env.fog.is_none() && class == "ExponentialHeightFogComponent" {
                        // Unreal 3's defaults for values the level left unchanged
                        let f = |name: &str, default: f32| props.f32(name).filter(|v| v.is_finite()).unwrap_or(default);
                        b.env.fog = Some(Fog {
                            density: f("FogDensity", 0.02),
                            height: f("FogHeight", 0.0),
                            falloff: f("FogHeightFalloff", 0.2),
                            start: f("StartDistance", 0.0),
                            max_opacity: f("FogMaxOpacity", 1.0).clamp(0.0, 1.0),
                            color: props.color("OppositeLightColor").unwrap_or([1.0; 3]),
                            brightness: f("OppositeLightBrightness", 0.1),
                            inscatter: props.color("LightInscatteringColor").unwrap_or([1.0; 3]),
                            inscatter_brightness: f("LightInscatteringBrightness", 0.1),
                            terminator: f("LightTerminatorAngle", 0.0),
                        });
                    }
                    continue;
                }
                b.count(Some(Group::Lighting));
                let light = Light {
                    dir: None,
                    color: props.color("LightColor").unwrap_or([1.0; 3]),
                    brightness: props.f32("Brightness").unwrap_or(1.0),
                    dominant: class.starts_with("Dominant"),
                };
                if class == "SkyLightComponent" {
                    if b.env.sky.is_none() {
                        b.env.sky = Some(light);
                        b.env.sky_lower = Some(Light {
                            dir: None,
                            color: props.color("LowerColor").unwrap_or([0.0; 3]),
                            brightness: props.f32("LowerBrightness").unwrap_or(0.0),
                            dominant: false,
                        });
                    }
                } else if b.env.sun.as_ref().is_none_or(|sun| light.brightness > sun.brightness) {
                    let x_axis = if let Some(&at) = light_mats.get(&(ei as i32 + 1)) {
                        [p.f32_at(at), p.f32_at(at + 4), p.f32_at(at + 8)]
                    } else {
                        let r = owner.map(|o| Props::of(p, o)).and_then(|o| o.rot("Rotation")).unwrap_or([-8192, 0, 0]);
                        let m = rotator(r[0], r[1], r[2]);
                        [Some(m[0][0]), Some(m[0][1]), Some(m[0][2])]
                    };
                    let dir = match x_axis {
                        [Some(x), Some(y), Some(z)] => {
                            let len = (x * x + y * y + z * z).sqrt();
                            (len > 1e-6).then(|| [-x / len, -y / len, -z / len])
                        }
                        _ => None,
                    };
                    b.env.sun = Some(Light { dir, ..light });
                }
                continue;
            }

            if is_particle {
                let group = if gameplay {
                    None
                } else if class == "LensFlareComponent" {
                    Some(Group::Lighting)
                } else {
                    let template = props.obj("Template").filter(|&r| r != 0).map(|r| p.obj_name(r));
                    let Some(template) = template else { continue };
                    let mut description = strip(&template).to_string();
                    let mut outer = e.outer_index;
                    for _ in 0..8 {
                        let Some(o) = export(p, outer) else { break };
                        description.push(' ');
                        description.push_str(&p.name(o.name));
                        outer = o.outer_index;
                    }
                    groups::particle_group(&description)
                };
                b.count(group);
                // ambient systems are simulated in the view; event bursts and gameplay ones are not
                let template = props.obj("Template").filter(|&r| r != 0);
                if let (Some(g), Some(template), "ParticleSystemComponent") = (group, template, class) {
                    if props.bool("HiddenGame") == Some(true) || props.bool("bAutoActivate") == Some(false) {
                        continue;
                    }
                    let Some((qi, ei)) = resolver.locate(pi, template, &["ParticleSystem"]) else { continue };
                    let params = particle_params(p, &props);
                    let world = component_world(&props, owner.map(|o| Props::of(p, o)).as_ref(), &owner_class);
                    if world.iter().any(|v| !v.is_finite()) {
                        continue;
                    }
                    for emitter in particle::read(all[qi], ei as i32 + 1, &params) {
                        let m = resolver.material(qi, emitter.material);
                        let tex = m.texture.map(|key| b.texture(&all, cooked, key)).unwrap_or(-1);
                        let mat = b.material(MaterialInfo {
                            tex,
                            masked: m.masked,
                            translucent: m.translucent,
                            additive: m.additive,
                            unlit: m.unlit,
                            mask: m.mask && tex >= 0,
                            color: m.color,
                            light: m.light,
                        });
                        if b.particles.len() < 256 {
                            b.particles.push(ParticleInfo {
                                g: g.id(),
                                m: world,
                                mat,
                                actor: owner.map(|o| p.name(o.name)).unwrap_or_default(),
                                emitter,
                            });
                        }
                    }
                }
                continue;
            }

            // static mesh component
            let Some(mesh_ref) = props.obj("StaticMesh").filter(|&r| r != 0) else { continue };
            if props.bool("HiddenGame") == Some(true) {
                continue;
            }
            let owner_props = owner.map(|o| Props::of(p, o));
            if owner_props.as_ref().and_then(|o| o.bool("bHidden")) == Some(true) {
                continue;
            }
            let asset = p.obj_name(mesh_ref);
            let group = if gameplay { None } else { groups::mesh_group(strip(&asset)) };
            let collidable = ["BlockRigidBody", "CollideActors"].iter().any(|n| props.bool(n) == Some(true));
            b.count(group);

            let key = find_mesh(&pkgs, pi, mesh_ref);
            let mesh = match key {
                Some(key) => match b.parsed.get(&key) {
                    Some(m) => *m,
                    None => {
                        let q = &pkgs[key.0];
                        let parsed = mesh::parse(q, &q.exports[key.1]).map(|data| b.add_mesh(key.0, data));
                        if parsed.is_none() {
                            b.failed += 1;
                        }
                        b.parsed.insert(key, parsed);
                        parsed
                    }
                },
                None => None,
            };
            let Some(mesh) = mesh else { continue };

            let world = component_world(&props, owner_props.as_ref(), &owner_class);
            if world.iter().any(|v| !v.is_finite()) {
                continue;
            }
            // each section draws with the component's override for its slot, else the mesh's own
            let overrides = props.array("Materials");
            let (mesh_pkg, sections) = b.mesh_sections[mesh].clone();
            let mut mats = Vec::with_capacity(sections.len());
            for s in &sections {
                let over = overrides.get(s.material_index).copied().filter(|&r| r != 0);
                let m = match over {
                    Some(r) => resolver.material(pi, r),
                    None => resolver.material(mesh_pkg, s.material),
                };
                let tex = m.texture.map(|key| b.texture(&all, cooked, key)).unwrap_or(-1);
                mats.push(b.material(MaterialInfo {
                    tex,
                    masked: m.masked,
                    translucent: m.translucent,
                    additive: m.additive,
                    unlit: m.unlit,
                    mask: m.mask && tex >= 0,
                    color: m.color,
                    light: m.light,
                }));
            }

            // baked lighting and, for foliage, the instances the component draws
            let verts = b.meshes[mesh].verts;
            let tail = p
                .props(e)
                .map(|(_, end)| lightmap::read(p, e, end, Some(verts), class.starts_with("Instanced")))
                .unwrap_or(lightmap::Tail { lightmap: None, instances: None });
            let lm = match tail.lightmap {
                Some(lightmap::LightMap::Vertex { samples, scales }) => {
                    let off = b.vertices.len();
                    b.vertices.extend_from_slice(&samples);
                    Some(LightMapInfo { kind: 1, s0: scales[0], s1: scales[1], tex: [-1, -1], uv: [1., 1., 0., 0.], off })
                }
                Some(lightmap::LightMap::Texture { textures, scales, coord }) => {
                    let mut tex = [-1; 2];
                    for k in 0..2 {
                        if let Some(key) = resolver.locate(pi, textures[k], &["LightMapTexture2D", "Texture2D"]) {
                            tex[k] = b.texture(&all, cooked, key);
                        }
                    }
                    (tex[0] >= 0 && tex[1] >= 0)
                        .then_some(LightMapInfo { kind: 2, s0: scales[0], s1: scales[1], tex, uv: coord, off: 0 })
                }
                None => None,
            };
            let item = |m: Mat, lm: Option<LightMapInfo>, mats: Vec<usize>| Item {
                mats,
                mesh,
                m,
                g: group.map(Group::id),
                col: collidable,
                actor: owner.map(|o| p.name(o.name)).unwrap_or_default(),
                class: owner_class.clone(),
                pkg: names[pi].clone(),
                lm,
            };
            match tail.instances {
                Some(instances) => {
                    for inst in instances {
                        let m = mul(&inst.m, &world);
                        if m.iter().any(|v| !v.is_finite()) {
                            continue;
                        }
                        // each instance sits at its own place in the shared atlas
                        let lm = lm.clone().filter(|l| l.kind == 2 && inst.lightmap_bias[0] >= 0.0).map(|mut l| {
                            l.uv[2] = inst.lightmap_bias[0];
                            l.uv[3] = inst.lightmap_bias[1];
                            l
                        });
                        b.items.push(item(m, lm, mats.clone()));
                    }
                }
                None => b.items.push(item(world, lm, mats)),
            }
        }
    }
    if b.failed > 0 {
        warnings.push(format!("{} meshes could not be decoded and are not shown", b.failed));
    }
    let vertex_bytes = b.vertices.len();
    let mut geometry = b.vertices;
    geometry.extend_from_slice(&b.indices);
    Ok(Scene {
        map: map.to_string(),
        packages: names,
        meshes: b.meshes,
        items: b.items,
        env: b.env,
        groups: b.groups,
        warnings,
        vertex_bytes,
        materials: b.materials,
        textures: b.textures,
        particles: b.particles,
        geometry,
        texture_data: b.texture_data,
    })
}
