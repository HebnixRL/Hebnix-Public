use alloc::vec::Vec;
use egui::{Color32, TextureFilter, TextureOptions, Vec2, vec2};

use crate::{
    ColorFieldOrder,
    color::{SelectedImpl, swizzle_rgba_bgra, u8x4_to_vec4, vec4_to_u8x4},
};

pub struct EguiTexture {
    pub data: Vec<[u8; 4]>,
    // Common case: The default egui texture has the top-left corner pixel fully white.
    // https://github.com/emilk/egui/blob/c97c065a575ec6e657bb42872890a00d0fb391c1/crates/epaint/src/lib.rs#L92
    pub uv_zero_val: [u8; 4],
    /// width - 1
    pub width_extent: i32,
    /// height - 1
    pub height_extent: i32,
    pub width: usize,
    #[allow(dead_code)]
    pub height: usize,
    pub fsize: Vec2,
    pub options: TextureOptions,
    /// No pixel can be seen through.
    pub opaque: bool,
}

impl EguiTexture {
    pub fn new(
        field_order: ColorFieldOrder,
        options: TextureOptions,
        size: [usize; 2],
        pixels: &[Color32],
    ) -> EguiTexture {
        let data = pixels
            .iter()
            .map(|p| match field_order {
                ColorFieldOrder::Rgba => p.to_array(),
                ColorFieldOrder::Bgra => swizzle_rgba_bgra(p.to_array()),
            })
            .collect::<Vec<_>>();
        let uv_zero_val = data[0];
        EguiTexture {
            data,
            width_extent: size[0] as i32 - 1,
            height_extent: size[1] as i32 - 1,
            width: size[0],
            height: size[1],
            fsize: vec2(size[0] as f32, size[1] as f32),
            options,
            uv_zero_val,
            opaque: pixels.iter().all(|pixel| pixel.a() == 255),
        }
    }

    #[allow(dead_code)]
    pub fn sample_nearest(&self, uv: Vec2) -> [u8; 4] {
        let ss_x = ((uv.x * self.fsize.x) as i32).max(0).min(self.width_extent);
        let ss_y = ((uv.y * self.fsize.y) as i32)
            .max(0)
            .min(self.height_extent);
        self.data[ss_x as usize + ss_y as usize * self.width]
    }

    pub fn sample_bilinear(&self, uv: Vec2) -> [u8; 4] {
        if uv == Vec2::ZERO {
            return self.uv_zero_val;
        }

        let w = self.fsize.x;
        let h = self.fsize.y;

        #[inline(always)]
        fn mirror(v: f32) -> f32 {
            ((v * 0.5 + 0.5).fract() - 0.5) * 2.0
        }

        let uv = match self.options.wrap_mode {
            egui::TextureWrapMode::ClampToEdge => uv,
            egui::TextureWrapMode::Repeat => vec2(uv.x.fract(), uv.y.fract()),
            egui::TextureWrapMode::MirroredRepeat => vec2(mirror(uv.x), mirror(uv.y)),
        };

        let sx = uv.x * w - 0.5;
        let sy = uv.y * h - 0.5;

        let x0 = sx.floor() as i32;
        let y0 = sy.floor() as i32;
        let x1 = x0 + 1;
        let y1 = y0 + 1;

        let fx = sx - x0 as f32;
        let fy = sy - y0 as f32;

        let x0c = x0.max(0).min(self.width_extent);
        let y0c = y0.max(0).min(self.height_extent);
        let x1c = x1.max(0).min(self.width_extent);
        let y1c = y1.max(0).min(self.height_extent);

        let c00 = self.data[(x0c as usize) + (y0c as usize) * self.width];

        if self.options.magnification == TextureFilter::Nearest || (fx == 0.0 && fy == 0.0) {
            // if these are 0 the px at 0,0 will have full influence. Equivalent to nearest sampling.
            return c00;
        }

        let c10 = self.data[(x1c as usize) + (y0c as usize) * self.width];
        let c01 = self.data[(x0c as usize) + (y1c as usize) * self.width];
        let c11 = self.data[(x1c as usize) + (y1c as usize) * self.width];

        let v00 = u8x4_to_vec4(&c00);
        let v10 = u8x4_to_vec4(&c10);
        let v01 = u8x4_to_vec4(&c01);
        let v11 = u8x4_to_vec4(&c11);

        let w00 = (1.0 - fx) * (1.0 - fy);
        let w10 = fx * (1.0 - fy);
        let w01 = (1.0 - fx) * fy;
        let w11 = fx * fy;

        vec4_to_u8x4(&(v00 * w00 + v01 * w01 + v10 * w10 + v11 * w11))
    }

    /// Blend a line of samples over `dst`. `row` is scratch space of the same length.
    #[inline(always)]
    pub fn draw_span(&self, simd: impl SelectedImpl, uv: Vec2, step: Vec2, tint: [u8; 4], row: &mut [[u8; 4]], dst: &mut [[u8; 4]]) {
        if self.opaque && tint == [255; 4] {
            self.sample_span(uv, step, dst);
        } else {
            self.sample_span(uv, step, row);
            simd.egui_blend_u8_slice_tinted(row, tint, dst);
        }
    }

    /// Bilinear samples along a line, `step` apart, in fixed point.
    pub fn sample_span(&self, uv: Vec2, step: Vec2, out: &mut [[u8; 4]]) {
        const ONE: f32 = 65536.0;
        let (x, y) = (uv.x * self.fsize.x - 0.5, uv.y * self.fsize.y - 0.5);
        let (dx, dy) = (step.x * self.fsize.x, step.y * self.fsize.y);
        let count = out.len() as f32;
        // 16.16 only holds so much, and only clamped edges are done here
        let fits = [x, y, x + dx * count, y + dy * count].iter().all(|v| v.abs() < 16384.0);
        if !fits || self.options.wrap_mode != egui::TextureWrapMode::ClampToEdge || self.options.magnification == TextureFilter::Nearest {
            for (i, out) in out.iter_mut().enumerate() {
                *out = self.sample_bilinear(uv + step * i as f32);
            }
            return;
        }
        // half of the 1/256 a weight can hold, so that it rounds
        let mut x = (x * ONE) as i32 + if x < 0.0 { 127 } else { 128 };
        let mut y = (y * ONE) as i32 + if y < 0.0 { 127 } else { 128 };
        let (dx, dy) = ((dx * ONE).round() as i32, (dy * ONE).round() as i32);
        let at = |x: i32, y: i32| self.data[x.clamp(0, self.width_extent) as usize + y.clamp(0, self.height_extent) as usize * self.width];
        #[cfg(target_arch = "x86_64")]
        // drifting less than a weight can show is rounding noise
        if dy.unsigned_abs() as usize * out.len() < 256 && self.width > 1 {
            // an upright picture stays on the same two rows
            let line = |y: i32| {
                let start = y.clamp(0, self.height_extent) as usize * self.width;
                &self.data[start..start + self.width]
            };
            let (above, below, down) = (line(y >> 16), line((y >> 16) + 1), (y >> 8) & 255);
            for out in out {
                let left = x >> 16;
                // past either edge both neighbours are the edge itself
                let inside = left.clamp(0, self.width_extent - 1);
                let right = if left == inside { (x >> 8) & 255 } else if left < 0 { 0 } else { 256 };
                // SAFETY: inside + 1 is at most width - 1, the last pixel of both lines
                #[allow(unsafe_code)]
                let [above, below] = unsafe { [above, below].map(|line| line.as_ptr().add(inside as usize).cast::<i64>().read_unaligned()) };
                *out = mix(above, below, right, down);
                x += dx;
            }
            return;
        }
        for out in out {
            let (left, top) = (x >> 16, y >> 16);
            let pair = |a: [u8; 4], b: [u8; 4]| (u64::from(u32::from_le_bytes(a)) | u64::from(u32::from_le_bytes(b)) << 32) as i64;
            *out = mix(
                pair(at(left, top), at(left + 1, top)),
                pair(at(left, top + 1), at(left + 1, top + 1)),
                (x >> 8) & 255,
                (y >> 8) & 255,
            );
            x += dx;
            y += dy;
        }
    }
}

/// Two pairs of neighbours, weighted by how far right and down (of 256) the sample is.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
fn mix(above: i64, below: i64, right: i32, down: i32) -> [u8; 4] {
    use core::arch::x86_64::*;
    // SAFETY: SSE2 is part of x86_64
    #[allow(unsafe_code)]
    unsafe {
        let zero = _mm_setzero_si128();
        let above = _mm_unpacklo_epi8(_mm_cvtsi64_si128(above), zero);
        let below = _mm_unpacklo_epi8(_mm_cvtsi64_si128(below), zero);
        let rows = _mm_add_epi16(
            _mm_mullo_epi16(above, _mm_set1_epi16(256 - down as i16)),
            _mm_mullo_epi16(below, _mm_set1_epi16(down as i16)),
        );
        // madd is signed: move 0..65535 down to fit, and back up after
        let rows = _mm_xor_si128(rows, _mm_set1_epi16(i16::MIN));
        let sides = _mm_unpacklo_epi16(rows, _mm_unpackhi_epi64(rows, rows));
        let sum = _mm_madd_epi16(sides, _mm_set1_epi32(right << 16 | (256 - right)));
        let sum = _mm_srli_epi32(_mm_add_epi32(sum, _mm_set1_epi32((32768 << 8) + 32768)), 16);
        let bytes = _mm_packs_epi32(sum, zero);
        (_mm_cvtsi128_si32(_mm_packus_epi16(bytes, zero)) as u32).to_le_bytes()
    }
}

#[cfg(not(target_arch = "x86_64"))]
fn mix(above: i64, below: i64, right: i32, down: i32) -> [u8; 4] {
    let (above, below) = (above.to_le_bytes(), below.to_le_bytes());
    core::array::from_fn(|k| {
        let row = |c: [u8; 8]| i32::from(c[k]) * (256 - right) + i32::from(c[k + 4]) * right;
        ((row(above) * (256 - down) + row(below) * down + 32768) >> 16) as u8
    })
}
