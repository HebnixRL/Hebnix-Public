//! Draws egui's triangles on the CPU. The rasterizer is from egui_software_backend 0.0.3
//! (MIT OR Apache-2.0, https://github.com/DGriffin91/egui_software_backend) without its cache.
#![allow(dead_code, unused_imports)]
extern crate alloc;

use std::collections::HashMap;
use std::sync::Mutex;

use egui::epaint::{ImageDelta, Primitive};
use egui::{ClippedPrimitive, Color32, Mesh, Rect, TextureId, TextureOptions, pos2, vec2};

use crate::color::{AvailableImpl, SelectedImpl, swizzle_rgba_bgra};
use crate::egui_texture::EguiTexture;
use crate::render::{draw_egui_mesh, egui_orient2df};

pub(crate) mod color;
pub(crate) mod egui_texture;
pub(crate) mod math;
pub(crate) mod raster;
pub(crate) mod render;

#[derive(Copy, Clone, Default)]
pub enum ColorFieldOrder {
    #[default]
    Rgba,
    Bgra,
}

#[derive(Default)]
pub struct Raster {
    textures: HashMap<TextureId, EguiTexture>,
    simd: AvailableImpl,
}

impl Raster {
    pub fn update_texture(&mut self, id: TextureId, delta: &ImageDelta) {
        let egui::ImageData::Color(image) = &delta.image;
        let size = image.size;
        let Some(pos) = delta.pos else {
            if size[0] > 0 && size[1] > 0 {
                self.textures.insert(id, EguiTexture::new(ColorFieldOrder::Bgra, delta.options, size, &image.pixels));
            }
            return;
        };
        let Some(texture) = self.textures.get_mut(&id) else { return };
        if size[0] == 0 || pos[0] + size[0] > texture.width || pos[1] + size[1] > texture.height {
            return;
        }
        texture.options = delta.options;
        for (y, row) in image.pixels.chunks_exact(size[0]).enumerate() {
            let start = pos[0] + (pos[1] + y) * texture.width;
            for (to, from) in texture.data[start..start + size[0]].iter_mut().zip(row) {
                *to = swizzle_rgba_bgra(from.to_array());
            }
        }
        texture.uv_zero_val = texture.data[0];
        texture.opaque &= image.pixels.iter().all(|pixel| pixel.a() == 255);
    }

    pub fn free_texture(&mut self, id: TextureId) {
        self.textures.remove(&id);
    }

    pub fn texture_bytes(&self) -> usize {
        self.textures.values().map(|texture| texture.data.len() * 4).sum()
    }

    /// Hand every texture over as RGBA, for another painter.
    pub fn take_textures(&mut self) -> Vec<(TextureId, [usize; 2], TextureOptions, Vec<u8>)> {
        let textures = std::mem::take(&mut self.textures).into_iter();
        textures.map(|(id, texture)| {
            let pixels = texture.data.iter().flat_map(|pixel| swizzle_rgba_bgra(*pixel)).collect();
            (id, [texture.width, texture.height], texture.options, pixels)
        }).collect()
    }

    /// Draw a whole frame of premultiplied BGRA into `pixels`, on this thread and `helpers` more.
    pub fn draw(&self, pixels: &mut [[u8; 4]], size: [usize; 2], clear: [u8; 4], primitives: &[ClippedPrimitive], pixels_per_point: f32, helpers: usize) {
        let meshes: Vec<(Rect, Mesh)> = primitives.iter().filter_map(|clipped| prepare(clipped, size, pixels_per_point)).collect();
        // thin strips so that a busy part of the window is shared too
        let rows = if helpers == 0 { size[1] } else { 64 };
        let strips = Mutex::new(pixels.chunks_mut(rows * size[0]).enumerate());
        let next = || strips.lock().unwrap_or_else(|broken| broken.into_inner()).next();
        let work = || {
            while let Some((index, strip)) = next() {
                strip.fill(clear);
                let (top, height) = ((index * rows) as f32, strip.len() / size[0]);
                let mut buffer = BufferMutRef::new(strip, size[0], height);
                for (clip, mesh) in &meshes {
                    let clip = clip.translate(vec2(0.0, -top));
                    if clip.max.y > 0.0 && clip.min.y < height as f32 {
                        draw_egui_mesh::<8>(self.simd, &self.textures, &mut buffer, &clip, mesh, vec2(0.0, -top), true, true);
                    }
                }
            }
        };
        std::thread::scope(|scope| {
            for _ in 0..helpers {
                scope.spawn(work);
            }
            work();
        });
    }
}

/// To pixels and BGRA, every triangle facing the same way. None when it is clipped away.
fn prepare(clipped: &ClippedPrimitive, size: [usize; 2], pixels_per_point: f32) -> Option<(Rect, Mesh)> {
    let Primitive::Mesh(mesh) = &clipped.primitive else { return None };
    let fit = |value: f32, most: usize| (value * pixels_per_point).round().clamp(0.0, most as f32);
    let clip = Rect {
        min: pos2(fit(clipped.clip_rect.min.x, size[0]), fit(clipped.clip_rect.min.y, size[1])),
        max: pos2(fit(clipped.clip_rect.max.x, size[0]), fit(clipped.clip_rect.max.y, size[1])),
    };
    if clip.min.x >= clip.max.x || clip.min.y >= clip.max.y {
        return None;
    }
    let mut mesh = mesh.clone();
    for vertex in &mut mesh.vertices {
        vertex.pos *= pixels_per_point;
        let [r, g, b, a] = vertex.color.to_array();
        vertex.color = Color32::from_rgba_premultiplied(b, g, r, a);
    }
    for triangle in mesh.indices.chunks_exact_mut(3) {
        let [a, b, c] = [0, 1, 2].map(|i| mesh.vertices[triangle[i] as usize].pos);
        if egui_orient2df(&a, &b, &c) < 0.0 {
            triangle.swap(1, 2);
        }
    }
    Some((clip, mesh))
}

pub struct BufferMutRef<'a> {
    pub data: &'a mut [[u8; 4]],
    pub width: usize,
    pub height: usize,
}

impl<'a> BufferMutRef<'a> {
    pub fn new(data: &'a mut [[u8; 4]], width: usize, height: usize) -> Self {
        assert_eq!(data.len(), width * height, "buffer and size differ");
        Self { data, width, height }
    }

    #[inline(always)]
    pub fn get_mut_span(&mut self, start: usize, end: usize, y: usize) -> &mut [[u8; 4]] {
        &mut self.data[y * self.width + start..y * self.width + end]
    }

    #[inline(always)]
    pub fn get_mut(&mut self, x: usize, y: usize) -> &mut [u8; 4] {
        &mut self.data[x + y * self.width]
    }
}
