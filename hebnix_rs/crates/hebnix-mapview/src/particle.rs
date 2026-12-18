//! Ambient particle emitters (falling leaves, mist, rain, bubbles) reduced to what a simple
//! sprite simulation needs: spawn rate, lifetime, start size, velocity, acceleration, spawn
//! volume and colour over life.
//!
//! Cooked Cascade modules keep their values in baked lookup tables: two header floats, then
//! one entry per time step of 1 (float), 2 (float range), 3 (vector) or 6 (vector range)
//! floats. Modules the viewer does not model are left out; emitters drawn as meshes, beams
//! or trails are skipped.

use std::collections::HashMap;

use crate::upk::{Package, Prop, strip};

/// A value that may vary per particle (a min..max range) and over its life.
#[derive(Clone, Debug)]
struct Table {
    /// Entries over time; each is `width` floats (min then max when ranged).
    entries: Vec<Vec<f32>>,
    ranged: bool,
}

impl Table {
    fn at(&self, t: f32) -> &[f32] {
        let n = self.entries.len();
        let i = ((t.clamp(0.0, 1.0) * (n - 1) as f32).round() as usize).min(n - 1);
        &self.entries[i]
    }
    /// (min, max) of a float at time t.
    fn float(&self, t: f32) -> [f32; 2] {
        let e = self.at(t);
        if self.ranged && e.len() >= 2 { [e[0], e[1]] } else { [e[0], e[0]] }
    }
    /// (min, max) of a vector at time t.
    fn vector(&self, t: f32) -> [[f32; 3]; 2] {
        let e = self.at(t);
        if self.ranged && e.len() >= 6 {
            [[e[0], e[1], e[2]], [e[3], e[4], e[5]]]
        } else if e.len() >= 3 {
            [[e[0], e[1], e[2]]; 2]
        } else {
            [[e[0]; 3]; 2]
        }
    }
}

/// An emitter as the viewer simulates it.
#[derive(Clone, Debug, serde::Serialize)]
pub struct Emitter {
    /// Material reference in the package the system was read from.
    #[serde(skip)]
    pub material: i32,
    /// Particles per second.
    pub rate: f32,
    pub life: [f32; 2],
    /// Start size range (x, y, z).
    pub size: [[f32; 3]; 2],
    pub velocity: [[f32; 3]; 2],
    pub acceleration: [f32; 3],
    /// Spawn box offset range.
    pub location: [[f32; 3]; 2],
    /// Spawn cylinder or sphere: radius and height (0 when none).
    pub radius: f32,
    pub height: f32,
    /// Colour at the start, middle and end of life.
    pub color: [[f32; 3]; 3],
    pub alpha: [f32; 3],
    /// Sub-image grid, and whether frames play over life (else one random frame).
    pub frames: [u32; 2],
    pub frames_over_life: bool,
    /// Spin range in turns per second.
    pub spin: [f32; 2],
}

fn byte(p: &Package, x: &Prop) -> Option<u8> {
    match x.tag_type.as_str() {
        "ByteProperty" if x.size == 1 => p.image.get(x.at).copied(),
        "IntProperty" => p.i32_at(x.at).map(|v| v as u8),
        _ => None,
    }
}

fn name_value(p: &Package, x: &Prop) -> Option<String> {
    p.i32_at(x.at).and_then(|i| p.names.get(usize::try_from(i).ok()?).cloned())
}

fn props(p: &Package, r: i32) -> Vec<Prop> {
    usize::try_from(r - 1)
        .ok()
        .and_then(|i| p.exports.get(i))
        .and_then(|e| p.props(e))
        .map(|(l, _)| l)
        .unwrap_or_default()
}

fn find<'a>(list: &'a [Prop], name: &str) -> Option<&'a Prop> {
    list.iter().find(|x| x.name == name && x.array_index == 0)
}

fn f32_of(p: &Package, list: &[Prop], name: &str) -> Option<f32> {
    find(list, name).filter(|x| x.tag_type == "FloatProperty").and_then(|x| p.f32_at(x.at)).filter(|v| v.is_finite())
}

fn vec3_of(p: &Package, list: &[Prop], name: &str) -> Option<[f32; 3]> {
    let x = find(list, name).filter(|x| x.tag_type == "StructProperty" && x.size == 12)?;
    Some([p.f32_at(x.at)?, p.f32_at(x.at + 4)?, p.f32_at(x.at + 8)?])
}

/// A raw distribution struct (`vector` says which kind), from its baked table or, failing
/// that, the distribution object it was baked from.
fn table(p: &Package, x: &Prop, vector: bool, params: &HashMap<String, [f32; 3]>) -> Option<Table> {
    let (inner, _) = p.props_at(x.at, x.at + x.size)?;
    let op = find(&inner, "Op").and_then(|y| byte(p, y)).unwrap_or(1);
    let ranged = op >= 2;
    let width = match (vector, ranged) {
        (false, false) => 1,
        (false, true) => 2,
        (true, false) => 3,
        (true, true) => 6,
    };
    if let Some(list) = find(&inner, "LookupTable").filter(|y| y.tag_type == "ArrayProperty") {
        let n = p.i32_at(list.at).unwrap_or(0).max(0) as usize;
        if n > 2 && 4 + n * 4 <= list.size {
            let values: Vec<f32> = (2..n).filter_map(|i| p.f32_at(list.at + 4 + i * 4)).collect();
            if values.len() >= width && values.iter().all(|v| v.is_finite()) {
                let entries = values.chunks_exact(width).map(<[f32]>::to_vec).collect();
                return Some(Table { entries, ranged });
            }
        }
    }
    // the distribution object itself
    let r = find(&inner, "Distribution").and_then(|y| p.i32_at(y.at)).filter(|&r| r != 0)?;
    let class = strip(&p.class_of_ref(r)).to_string();
    let list = props(p, r);
    let one = |v: Vec<f32>| Some(Table { entries: vec![v], ranged: false });
    match class.as_str() {
        "DistributionFloatConstant" => one(vec![f32_of(p, &list, "Constant").unwrap_or(0.0)]),
        "DistributionFloatUniform" => Some(Table {
            entries: vec![vec![f32_of(p, &list, "Min").unwrap_or(0.0), f32_of(p, &list, "Max").unwrap_or(0.0)]],
            ranged: true,
        }),
        "DistributionVectorConstant" => one(vec3_of(p, &list, "Constant").unwrap_or([0.0; 3]).to_vec()),
        "DistributionVectorUniform" => {
            let (lo, hi) = (vec3_of(p, &list, "Min").unwrap_or([0.0; 3]), vec3_of(p, &list, "Max").unwrap_or([0.0; 3]));
            Some(Table { entries: vec![[lo, hi].concat()], ranged: true })
        }
        "DistributionVectorParticleParameter" | "DistributionFloatParticleParameter" => {
            let parameter = find(&list, "ParameterName").and_then(|y| name_value(p, y)).unwrap_or_default();
            if let Some(v) = params.get(&parameter.to_ascii_lowercase()) {
                return one(if vector { v.to_vec() } else { vec![v[0]] });
            }
            if vector {
                one(vec3_of(p, &list, "Constant").unwrap_or([1.0; 3]).to_vec())
            } else {
                one(vec![f32_of(p, &list, "Constant").unwrap_or(1.0)])
            }
        }
        _ => None,
    }
}

/// The emitters of the ParticleSystem export `r` in `p`. `params` holds the component's
/// vector parameters by lower-case name.
pub fn read(p: &Package, r: i32, params: &HashMap<String, [f32; 3]>) -> Vec<Emitter> {
    let mut out = Vec::new();
    let system = props(p, r);
    let Some(list) = find(&system, "Emitters").filter(|x| x.tag_type == "ArrayProperty") else { return out };
    let n = p.i32_at(list.at).unwrap_or(0).max(0) as usize;
    if 4 + n * 4 != list.size {
        return out;
    }
    for i in 0..n.min(32) {
        let Some(er) = p.i32_at(list.at + 4 + i * 4).filter(|&r| r > 0) else { continue };
        if strip(&p.class_of_ref(er)) != "ParticleSpriteEmitter" {
            continue;
        }
        let emitter = props(p, er);
        if find(&emitter, "bCookedOut").and_then(|x| x.bool_value) == Some(true) {
            continue;
        }
        let Some(lods) = find(&emitter, "LODLevels").filter(|x| x.tag_type == "ArrayProperty" && x.size >= 8) else { continue };
        let Some(lod) = p.i32_at(lods.at + 4).filter(|&r| r > 0) else { continue };
        let lod = props(p, lod);
        if find(&lod, "bEnabled").and_then(|x| x.bool_value) == Some(false) {
            continue;
        }
        if find(&lod, "TypeDataModule").and_then(|x| p.i32_at(x.at)).is_some_and(|r| r != 0) {
            continue; // mesh, beam and trail emitters
        }
        let mut e = Emitter {
            material: 0,
            rate: 0.0,
            life: [1.0; 2],
            size: [[10.0; 3]; 2],
            velocity: [[0.0; 3]; 2],
            acceleration: [0.0; 3],
            location: [[0.0; 3]; 2],
            radius: 0.0,
            height: 0.0,
            color: [[1.0; 3]; 3],
            alpha: [1.0; 3],
            frames: [1, 1],
            frames_over_life: false,
            spin: [0.0; 2],
        };
        // required module: material and sub-images
        if let Some(req) = find(&lod, "RequiredModule").and_then(|x| p.i32_at(x.at)).filter(|&r| r > 0) {
            let req = props(p, req);
            e.material = find(&req, "Material").and_then(|x| p.i32_at(x.at)).unwrap_or(0);
            let method = find(&req, "InterpolationMethod").and_then(|x| name_value(p, x)).unwrap_or_default();
            if !method.is_empty() && method != "PSUVIM_None" {
                let h = find(&req, "SubImages_Horizontal").and_then(|x| p.i32_at(x.at)).unwrap_or(1).clamp(1, 16);
                let v = find(&req, "SubImages_Vertical").and_then(|x| p.i32_at(x.at)).unwrap_or(1).clamp(1, 16);
                e.frames = [h as u32, v as u32];
                e.frames_over_life = method.starts_with("PSUVIM_Linear");
            }
        }
        // spawn rate
        if let Some(spawn) = find(&lod, "SpawnModule").and_then(|x| p.i32_at(x.at)).filter(|&r| r > 0) {
            let spawn = props(p, spawn);
            let rate = find(&spawn, "Rate").and_then(|x| table(p, x, false, params)).map(|t| t.float(0.0));
            let scale = find(&spawn, "RateScale").and_then(|x| table(p, x, false, params)).map(|t| t.float(0.0)[1]).unwrap_or(1.0);
            if let Some(r) = rate {
                e.rate = (r[0] + r[1]) * 0.5 * scale;
            }
        }
        if !(e.rate > 0.01) || e.material == 0 {
            continue; // bursts only play on goals and events
        }
        let Some(modules) = find(&lod, "Modules").filter(|x| x.tag_type == "ArrayProperty") else { continue };
        let count = p.i32_at(modules.at).unwrap_or(0).max(0) as usize;
        for k in 0..count.min(64) {
            let Some(mr) = p.i32_at(modules.at + 4 + k * 4).filter(|&r| r > 0) else { continue };
            let class = strip(&p.class_of_ref(mr)).to_string();
            let m = props(p, mr);
            if find(&m, "bEnabled").and_then(|x| x.bool_value) == Some(false) {
                continue;
            }
            let t = |name: &str, vector: bool| find(&m, name).and_then(|x| table(p, x, vector, params));
            match class.as_str() {
                "ParticleModuleLifetime" => {
                    if let Some(v) = t("LifeTime", false) {
                        e.life = v.float(0.0).map(|l| l.max(0.05));
                    }
                }
                "ParticleModuleSize" => {
                    if let Some(v) = t("StartSize", true) {
                        e.size = v.vector(0.0);
                    }
                }
                "ParticleModuleVelocity" => {
                    if let Some(v) = t("StartVelocity", true) {
                        e.velocity = v.vector(0.0);
                    }
                }
                "ParticleModuleAcceleration" | "ParticleModuleAccelerationConstant" => {
                    if let Some(v) = t("Acceleration", true) {
                        let [lo, hi] = v.vector(0.0);
                        e.acceleration = [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5, (lo[2] + hi[2]) * 0.5];
                    } else if let Some(v) = vec3_of(p, &m, "Acceleration") {
                        e.acceleration = v;
                    }
                }
                "ParticleModuleLocation" => {
                    if let Some(v) = t("StartLocation", true) {
                        e.location = v.vector(0.0);
                    }
                }
                "ParticleModuleLocationPrimitiveCylinder" | "ParticleModuleLocationPrimitiveCylinder_Seeded" => {
                    e.radius = t("StartRadius", false).map(|v| v.float(0.0)[1]).unwrap_or(50.0);
                    e.height = t("StartHeight", false).map(|v| v.float(0.0)[1]).unwrap_or(50.0);
                }
                "ParticleModuleLocationPrimitiveSphere" | "ParticleModuleLocationPrimitiveSphere_Seeded" => {
                    e.radius = t("StartRadius", false).map(|v| v.float(0.0)[1]).unwrap_or(50.0);
                    e.height = e.radius * 2.0;
                }
                "ParticleModuleColor" => {
                    if let Some(v) = t("StartColor", true) {
                        let [lo, hi] = v.vector(0.0);
                        let c = [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5, (lo[2] + hi[2]) * 0.5];
                        e.color = [c; 3];
                    }
                    if let Some(v) = t("StartAlpha", false) {
                        let a = v.float(0.0);
                        e.alpha = [(a[0] + a[1]) * 0.5; 3];
                    }
                }
                "ParticleModuleColorOverLife" => {
                    if let Some(v) = t("ColorOverLife", true) {
                        for (j, time) in [0.0, 0.5, 1.0].into_iter().enumerate() {
                            let [lo, hi] = v.vector(time);
                            e.color[j] = [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5, (lo[2] + hi[2]) * 0.5];
                        }
                    }
                    if let Some(v) = t("AlphaOverLife", false) {
                        for (j, time) in [0.0, 0.5, 1.0].into_iter().enumerate() {
                            let a = v.float(time);
                            e.alpha[j] = (a[0] + a[1]) * 0.5;
                        }
                    }
                }
                "ParticleModuleRotationRate" => {
                    if let Some(v) = t("StartRotationRate", false) {
                        e.spin = v.float(0.0);
                    }
                }
                _ => {}
            }
        }
        let sane = |v: f32| v.is_finite() && v.abs() < 1e6;
        let all = e.size.iter().chain(&e.velocity).chain(&e.location).flatten().chain(&e.acceleration).all(|&v| sane(v));
        if all && e.life.iter().all(|&v| sane(v)) {
            out.push(e);
        }
    }
    out
}
