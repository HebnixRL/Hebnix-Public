use constify::constify;

use crate::{
    BufferMutRef,
    color::{SelectedImpl, color_span},
    egui_texture::EguiTexture,
    raster::{
        bary::SingleStepper,
        span::calc_row_span,
    },
    render::DrawInfo,
};

#[constify]
pub fn draw_tri<const SUBPIX_BITS: i32>(
    simd_impl: impl SelectedImpl,
    buffer: &mut BufferMutRef,
    texture: &EguiTexture,
    draw: &DrawInfo,
    #[constify] vert_col_vary: bool,
    #[constify] vert_uvs_vary: bool,
    #[constify] alpha_blend: bool,
) {
    simd_impl.dispatch(|simd_impl| {
        draw_tri_impl::<SUBPIX_BITS, vert_col_vary, vert_uvs_vary, alpha_blend>(
            simd_impl, buffer, texture, draw,
        )
    })
}

#[inline]
#[allow(non_upper_case_globals)]
fn draw_tri_impl<
    const SUBPIX_BITS: i32,
    const vert_col_vary: bool,
    const vert_uvs_vary: bool,
    const alpha_blend: bool,
>(
    simd_impl: impl SelectedImpl,
    buffer: &mut BufferMutRef,
    texture: &EguiTexture,
    draw: &DrawInfo,
) {
    let Some((ss_min, ss_max, sp_inv_area, mut stepper)) =
        SingleStepper::from_ss_tri_backface_cull::<SUBPIX_BITS>(draw.clip_bounds, &draw.ss_tri)
    else {
        return;
    };

    let mut vert_col_stepper = if vert_col_vary {
        stepper.attr(&draw.colors, sp_inv_area)
    } else {
        Default::default()
    };

    let mut vert_uv_stepper = if vert_uvs_vary {
        stepper.attr(&draw.uv, sp_inv_area)
    } else {
        Default::default()
    };

    let max_cols = ss_max.x - ss_min.x;
    let mut row = if vert_uvs_vary || vert_col_vary { vec![[0; 4]; max_cols as usize] } else { Vec::new() };

    for ss_y in ss_min.y..ss_max.y {
        stepper.row_start();
        if vert_col_vary {
            vert_col_stepper.row_start();
        }
        if vert_uvs_vary {
            vert_uv_stepper.row_start();
        }

        if let Some((start, end)) = calc_row_span(&stepper, max_cols) {
            if vert_col_vary {
                vert_col_stepper.attr += vert_col_stepper.step_x * start as f32;
            }
            if vert_uvs_vary {
                vert_uv_stepper.attr += vert_uv_stepper.step_x * start as f32;
            }
            let ss_start = (ss_min.x + start) as usize;
            let ss_end = (ss_min.x + end) as usize;

            let dst = buffer.get_mut_span(ss_start, ss_end, ss_y as usize);
            match (vert_uvs_vary, vert_col_vary) {
                (false, false) if alpha_blend => simd_impl.egui_blend_u8_slice_one_src(draw.const_tri_color_u8x4, dst),
                (false, false) => dst.fill(draw.const_tri_color_u8x4),
                // the usual texture for shapes is one white pixel
                (false, true) if !alpha_blend && draw.const_tex_color_u8x4 == [255; 4] => {
                    color_span(vert_col_stepper.attr, vert_col_stepper.step_x, dst);
                }
                (false, true) => {
                    let row = &mut row[..dst.len()];
                    color_span(vert_col_stepper.attr, vert_col_stepper.step_x, row);
                    if draw.const_tex_color_u8x4 == [255; 4] {
                        simd_impl.egui_blend_u8_slice(row, dst);
                    } else {
                        simd_impl.egui_blend_u8_slice_tinted(row, draw.const_tex_color_u8x4, dst);
                    }
                }
                (true, false) => {
                    let row = &mut row[..dst.len()];
                    texture.draw_span(simd_impl, vert_uv_stepper.attr, vert_uv_stepper.step_x, draw.const_vert_color_u8x4, row, dst);
                }
                (true, true) => {
                    let row = &mut row[..dst.len()];
                    texture.sample_span(vert_uv_stepper.attr, vert_uv_stepper.step_x, row);
                    for (texel, dst) in row.iter().zip(dst) {
                        let mut color = [[0; 4]];
                        color_span(vert_col_stepper.attr, vert_col_stepper.step_x, &mut color);
                        *dst = simd_impl.egui_blend_u8(simd_impl.unorm_mult4x4(color[0], *texel), *dst);
                        vert_col_stepper.col_step();
                    }
                }
            }
        };

        stepper.row_step();
        if vert_col_vary {
            vert_col_stepper.row_step();
        }
        if vert_uvs_vary {
            vert_uv_stepper.row_step();
        }
    }
}
