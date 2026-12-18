//! Baked lighting and foliage instances stored after a mesh component's properties.
//!
//! Layout (Rocket League, package 868), first LOD of `LODData`:
//!   ShadowMaps (array of refs) · ShadowVertexBuffers (array of refs) · LightMapType (u32)
//!   type 1, per vertex: LightGuids (array of 16-byte GUIDs) · Owner · DirectionalSamples bulk
//!       (two FColor coefficients per vertex) · 3 scale vectors · SimpleSamples bulk
//!   type 2, texture:    LightGuids · 3 × (LightMapTexture2D ref, scale vector) ·
//!       CoordinateScale (2 floats) · CoordinateBias (2 floats)
//! Coefficient 0 is the normalised average colour, coefficient 1 the directional maximum
//! (one intensity per basis direction). Instanced foliage components end with a bulk array
//! of 80-byte instances: a 4×4 matrix and the lightmap and shadow map UV biases.

use crate::upk::{Export, Package, rd_i32};

pub enum LightMap {
    /// Two coefficients per vertex, 8 bytes (B, G, R, A twice).
    Vertex { samples: Vec<u8>, scales: [[f32; 3]; 2] },
    /// Two atlas textures, their scales and where this component sits in the atlas.
    Texture { textures: [i32; 2], scales: [[f32; 3]; 2], coord: [f32; 4] },
}

pub struct Instance {
    /// Row-vector affine transform relative to the component, as `scene::Mat`.
    pub m: [f32; 12],
    pub lightmap_bias: [f32; 2],
}

pub struct Tail {
    pub lightmap: Option<LightMap>,
    pub instances: Option<Vec<Instance>>,
}

fn f32_at(d: &[u8], at: usize) -> Option<f32> {
    Some(f32::from_le_bytes(d.get(at..at + 4)?.try_into().ok()?))
}

fn vec3(d: &[u8], at: usize) -> Option<[f32; 3]> {
    Some([f32_at(d, at)?, f32_at(d, at + 4)?, f32_at(d, at + 8)?])
}

/// Skip an untyped bulk record (flags, count, size on disk, [offset], inline data).
fn bulk(d: &[u8], at: usize) -> Option<(usize, usize, usize)> {
    let flags = rd_i32(d, at)? as u32;
    let count = usize::try_from(rd_i32(d, at + 4)?).ok()?;
    let size = usize::try_from(rd_i32(d, at + 8)?).ok()?;
    let mut data = at + 12;
    if !(flags & 0x10000 != 0 && flags & 1 == 0) {
        data += 8;
    }
    let inline = flags & (1 | 32) == 0;
    Some((count, data, if inline { data + size } else { data }))
}

pub fn read(p: &Package, e: &Export, props_end: usize, vertex_count: Option<usize>, instanced: bool) -> Tail {
    let d = &p.image[..];
    let stop = e.serial_offset + e.serial_size;
    let mut lod_end = None;
    let lightmap = (|| {
        let mut at = props_end;
        if rd_i32(d, at)? < 1 {
            return None;
        }
        at += 4;
        for _ in 0..2 {
            let n = usize::try_from(rd_i32(d, at)?).ok().filter(|&n| n < 4096)?;
            at += 4 + n * 4;
        }
        let kind = rd_i32(d, at)?;
        at += 4;
        if kind == 0 {
            lod_end = Some(at);
            return None;
        }
        let guids = usize::try_from(rd_i32(d, at)?).ok().filter(|&n| n < 64)?;
        at += 4 + guids * 16;
        let found = match kind {
            1 => {
                at += 4; // owner
                let (count, data, next) = bulk(d, at)?;
                if next - data != count * 8 || vertex_count.is_some_and(|n| n != count) {
                    return None;
                }
                let samples = d.get(data..next)?.to_vec();
                at = next;
                let scales = [vec3(d, at)?, vec3(d, at + 12)?];
                at += 36;
                at = bulk(d, at)?.2; // simple samples
                LightMap::Vertex { samples, scales }
            }
            2 => {
                let textures = [rd_i32(d, at)?, rd_i32(d, at + 16)?];
                let scales = [vec3(d, at + 4)?, vec3(d, at + 20)?];
                at += 48;
                let coord = [f32_at(d, at)?, f32_at(d, at + 4)?, f32_at(d, at + 8)?, f32_at(d, at + 12)?];
                at += 16;
                if textures.iter().any(|&t| t == 0) || coord.iter().any(|v| !v.is_finite()) {
                    return None;
                }
                LightMap::Texture { textures, scales, coord }
            }
            _ => return None,
        };
        lod_end = Some(at);
        (at <= stop).then_some(found)
    })();

    // foliage: [80, N] then N instances, ending the export
    let instances = (|| {
        if !instanced {
            return None;
        }
        let mut at = lod_end.unwrap_or(props_end);
        while at + 8 <= stop {
            if rd_i32(d, at) == Some(80) {
                if let Some(n) = rd_i32(d, at + 4).and_then(|n| usize::try_from(n).ok()) {
                    if n > 0 && at + 8 + n * 80 == stop {
                        let mut list = Vec::with_capacity(n);
                        for i in 0..n {
                            let b = at + 8 + i * 80;
                            let f = |k: usize| f32_at(d, b + k * 4).unwrap_or(0.0);
                            let m = [f(0), f(1), f(2), f(4), f(5), f(6), f(8), f(9), f(10), f(12), f(13), f(14)];
                            if m.iter().all(|v| v.is_finite()) {
                                list.push(Instance { m, lightmap_bias: [f(16), f(17)] });
                            }
                        }
                        return Some(list);
                    }
                }
            }
            at += 1;
        }
        None
    })();
    Tail { lightmap, instances }
}
