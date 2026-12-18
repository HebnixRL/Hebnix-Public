//! Geometry of a cooked Rocket League `StaticMesh` (package version 868), LOD 0 only.
//!
//! Layout after the tagged properties:
//!   Bounds (28) · BodySetup (4) · kDOP root bound (24) · kDOP nodes (bulk) · kDOP triangles (bulk)
//!   · InternalVersion · source/LOD headers · sections · position stream · UV stream
//!   · colour stream · NumVerts · index buffer
//!
//! Section records vary between meshes (fragment lists, a PS3 flag byte), so the position
//! stream is found by its signature, `[12, N, 12, N]`, checked against the UV stream header
//! that must follow it, and the section list is the one that ends exactly where it starts.

use crate::upk::{Export, Package, rd_i32};

#[derive(Clone, Debug)]
pub struct Section {
    /// Material reference stored on the mesh (0 when the component supplies it).
    pub material: i32,
    /// Slot in the component's Materials array that overrides it.
    pub material_index: usize,
    pub first_index: usize,
    pub index_count: usize,
}

pub struct MeshData {
    pub name: String,
    /// xyz per vertex.
    pub positions: Vec<f32>,
    /// TangentZ per vertex as stored (unsigned bytes, value = b / 127.5 - 1).
    pub normals: Vec<u8>,
    /// First UV set, as half floats (u, v) per vertex.
    pub uvs: Vec<u16>,
    /// The UV set the baked lightmap uses (`LightMapCoordinateIndex`), as half floats.
    pub lightmap_uvs: Vec<u16>,
    pub indices: Vec<u32>,
    pub sections: Vec<Section>,
}

fn bulk_skip(d: &[u8], at: usize, end: usize) -> Option<usize> {
    let size = rd_i32(d, at)?;
    let count = rd_i32(d, at + 4)?;
    if !(0..=256).contains(&size) || count < 0 {
        return None;
    }
    let next = at + 8 + size as usize * count as usize;
    (next <= end).then_some(next)
}

pub fn parse(p: &Package, e: &Export) -> Option<MeshData> {
    let (props, props_end) = p.props(e)?;
    let lightmap_set = props
        .iter()
        .find(|x| x.name == "LightMapCoordinateIndex" && x.tag_type == "IntProperty")
        .and_then(|x| p.i32_at(x.at))
        .and_then(|i| usize::try_from(i).ok())
        .unwrap_or(0);
    let d = &p.image[..];
    let end = e.serial_offset + e.serial_size;
    // bounds, body setup, kDOP root bound
    let mut at = props_end + 28 + 4 + 24;
    at = bulk_skip(d, at, end)?; // kDOP nodes
    at = bulk_skip(d, at, end)?; // kDOP triangles

    let scan_end = (at + 8192).min(end.saturating_sub(16));
    let mut x = at;
    while x < scan_end {
        if rd_i32(d, x) == Some(12) && rd_i32(d, x + 8) == Some(12) {
            let n = rd_i32(d, x + 4).unwrap_or(0);
            if n > 0 && rd_i32(d, x + 12) == Some(n) {
                if let Some(mut mesh) = read_lod(d, x, n as usize, end, lightmap_set) {
                    mesh.name = p.name(e.name);
                    mesh.sections = sections(d, at, x, mesh.indices.len()).unwrap_or_else(|| {
                        vec![Section { material: 0, material_index: 0, first_index: 0, index_count: mesh.indices.len() }]
                    });
                    return Some(mesh);
                }
            }
        }
        x += 1;
    }
    None
}

/// The section list that ends exactly at `stream` (the position stream).
fn sections(d: &[u8], from: usize, stream: usize, index_count: usize) -> Option<Vec<Section>> {
    let lowest = from.max(stream.saturating_sub(64 * 1024));
    let mut s = stream.checked_sub(46)?;
    while s >= lowest {
        if let Some(list) = sections_at(d, s, stream, index_count) {
            return Some(list);
        }
        s -= 1;
    }
    None
}

fn sections_at(d: &[u8], s: usize, stream: usize, index_count: usize) -> Option<Vec<Section>> {
    let count = rd_i32(d, s)?;
    if !(1..=64).contains(&count) {
        return None;
    }
    let mut at = s + 4;
    let mut list = Vec::new();
    for _ in 0..count {
        // Material, EnableCollision, OldEnableCollision, bEnableShadowCasting,
        // FirstIndex, NumTriangles, MinVertexIndex, MaxVertexIndex, MaterialIndex
        let material = rd_i32(d, at)?;
        let first_index = usize::try_from(rd_i32(d, at + 16)?).ok()?;
        let triangles = usize::try_from(rd_i32(d, at + 20)?).ok()?;
        let material_index = usize::try_from(rd_i32(d, at + 32)?).ok()?;
        if first_index + triangles * 3 > index_count || material_index > 64 {
            return None;
        }
        // fragments: (BaseIndex, NumPrimitives) pairs, then the PS3 data flag byte
        let fragments = usize::try_from(rd_i32(d, at + 36)?).ok()?;
        if fragments > 1024 {
            return None;
        }
        at += 40 + fragments * 8 + 1;
        if at > stream {
            return None;
        }
        list.push(Section { material, material_index, first_index, index_count: triangles * 3 });
    }
    (at == stream).then_some(list)
}

fn f32_to_f16(v: f32) -> u16 {
    let bits = v.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xff) as i32 - 127 + 15;
    let mant = bits & 0x7f_ffff;
    if exp <= 0 {
        return sign; // tiny values become zero
    }
    if exp >= 31 {
        return sign | 0x7bff; // clamp to the largest half
    }
    sign | ((exp as u16) << 10) | ((mant >> 13) as u16)
}

fn read_lod(d: &[u8], at: usize, n: usize, end: usize, lightmap_set: usize) -> Option<MeshData> {
    if n > 4_000_000 {
        return None;
    }
    let pos_at = at + 16;
    let uv_header = pos_at + n * 12;
    if uv_header + 24 > end {
        return None;
    }
    // UV stream: NumTexCoords, ItemSize, NumVerts, bUseFullPrecisionUVs, [extra flags], bulk(ItemSize, N)
    let tex_coords = rd_i32(d, uv_header)?;
    let item = rd_i32(d, uv_header + 4)?;
    if !(1..=8).contains(&tex_coords) || !(8..=96).contains(&item) || rd_i32(d, uv_header + 8)? as usize != n {
        return None;
    }
    let full_precision = rd_i32(d, uv_header + 12)? != 0;
    let uv_bulk = [uv_header + 16, uv_header + 20, uv_header + 12]
        .into_iter()
        .find(|&b| rd_i32(d, b) == Some(item) && rd_i32(d, b + 4).map(|c| c as usize) == Some(n))?;
    let uv_data = uv_bulk + 8;
    let item = item as usize;
    let mut cur = uv_data + item * n;
    if cur + 8 > end {
        return None;
    }
    // colour stream: ItemSize, NumVerts, [bulk when NumVerts > 0]
    let colours = rd_i32(d, cur + 4)?;
    cur += 8;
    if colours > 0 {
        cur = bulk_skip(d, cur, end)?;
    }
    // NumVerts, then the index buffer
    if rd_i32(d, cur)? as usize != n {
        return None;
    }
    cur += 4;
    let width = rd_i32(d, cur)?;
    let count = usize::try_from(rd_i32(d, cur + 4)?).ok()?;
    if !(width == 2 || width == 4) || count == 0 || count % 3 != 0 {
        return None;
    }
    let ix = cur + 8;
    if ix + count * width as usize > end {
        return None;
    }
    let mut indices = Vec::with_capacity(count);
    for i in 0..count {
        let v = if width == 2 {
            u16::from_le_bytes([d[ix + i * 2], d[ix + i * 2 + 1]]) as u32
        } else {
            u32::from_le_bytes(d[ix + i * 4..ix + i * 4 + 4].try_into().ok()?)
        };
        if v as usize >= n {
            return None;
        }
        indices.push(v);
    }
    let positions: Vec<f32> = d[pos_at..pos_at + n * 12]
        .chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect();
    if positions.iter().any(|v| !v.is_finite()) {
        return None;
    }
    // each UV item: TangentX, TangentZ (packed normals), then the UV sets
    let set_size = if full_precision { 8 } else { 4 };
    let sets = (tex_coords as usize).min((item - 8) / set_size);
    let lightmap_set = lightmap_set.min(sets.saturating_sub(1));
    let read_set = |base: usize, set: usize, out: &mut Vec<u16>| -> Option<()> {
        let at = base + 8 + set * set_size;
        if full_precision {
            for k in 0..2 {
                out.push(f32_to_f16(f32::from_le_bytes(d[at + k * 4..at + k * 4 + 4].try_into().ok()?)));
            }
        } else {
            out.push(u16::from_le_bytes([d[at], d[at + 1]]));
            out.push(u16::from_le_bytes([d[at + 2], d[at + 3]]));
        }
        Some(())
    };
    let mut normals = Vec::with_capacity(n * 4);
    let mut uvs = Vec::with_capacity(n * 2);
    let mut lightmap_uvs = Vec::with_capacity(n * 2);
    for v in 0..n {
        let base = uv_data + v * item;
        normals.extend_from_slice(&d[base + 4..base + 8]);
        read_set(base, 0, &mut uvs)?;
        read_set(base, lightmap_set, &mut lightmap_uvs)?;
    }
    Some(MeshData { name: String::new(), positions, normals, uvs, lightmap_uvs, indices, sections: Vec::new() })
}
