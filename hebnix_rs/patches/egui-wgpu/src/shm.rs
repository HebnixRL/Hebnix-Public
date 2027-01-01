//! Hebnix: the main window on Linux drawn by egui-cpu into shared memory, the counterpart of
//! `d3d11.rs`. No graphics driver is loaded, which saves about 25 MB on NVIDIA.
//!
//! Only used when eframe is told to use its wgpu renderer; wgpu itself is never started. A frame
//! that matches the one on screen is left alone. Paint callbacks and screenshots are not supported.

use std::hash::{BuildHasher as _, Hasher as _};
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{ViewportId, ViewportIdMap, ViewportIdSet};
use epaint::textures::TexturesDelta;
use epaint::{ClippedPrimitive, Primitive};
use winit::window::Window as WinitWindow;

use crate::{RendererOptions, WgpuConfiguration};

pub const MAX_TEXTURE_SIDE: usize = 8192;
/// Nothing waits for vsync, so a page that repaints nonstop is held to this.
const MIN_FRAME: Duration = Duration::from_millis(7);

/// Texture changes on their way to the next paint. eframe throws away the ones from a pass whose
/// window is not visible, and those pictures would stay blank, so take them before it can.
#[derive(Default)]
struct PendingTextures(TexturesDelta);

impl egui::Plugin for PendingTextures {
    fn debug_name(&self) -> &'static str {
        "hebnix pending textures"
    }

    fn output_hook(&mut self, _ctx: &egui::Context, output: &mut egui::FullOutput) {
        let newer = std::mem::take(&mut output.textures_delta);
        // a long time can pass between paints: drop what is already out of date
        self.0.set.retain(|(id, _)| {
            !newer.free.contains(id) && !newer.set.iter().any(|(new, delta)| new == id && delta.pos.is_none())
        });
        self.0.append(newer);
    }
}

type Surface = softbuffer::Surface<Arc<WinitWindow>, Arc<WinitWindow>>;

struct Window {
    window: Arc<WinitWindow>,
    size: [u32; 2],
    surface: Option<Surface>,
    /// Hash of what is on screen, None when it has to be drawn again.
    shown: Option<u64>,
}

pub struct ShmPainter {
    context: egui::Context,
    raster: egui_cpu::Raster,
    display: Option<softbuffer::Context<Arc<WinitWindow>>>,
    windows: ViewportIdMap<Window>,
    /// Milliseconds of work in the last frame, over all threads.
    work: f32,
    last_paint: Instant,
    hasher: ahash::RandomState,
}

impl ShmPainter {
    pub fn new(context: &egui::Context, _config: &WgpuConfiguration, _options: RendererOptions) -> Option<Self> {
        log::info!("drawing with the CPU");
        context.add_plugin(PendingTextures::default());
        Some(Self {
            context: context.clone(),
            raster: egui_cpu::Raster::default(),
            display: None,
            windows: ViewportIdMap::default(),
            work: 0.0,
            last_paint: Instant::now(),
            hasher: ahash::RandomState::with_seeds(1, 2, 3, 4),
        })
    }

    pub fn set_window(&mut self, id: ViewportId, window: Option<Arc<WinitWindow>>) {
        let Some(window) = window else {
            self.windows.clear();
            self.display = None;
            return;
        };
        self.windows.entry(id).or_insert_with(|| {
            let size = window.inner_size();
            Window { window, size: [size.width, size.height], surface: None, shown: None }
        });
    }

    pub fn resized(&mut self, id: ViewportId, size: [u32; 2]) {
        if let Some(window) = self.windows.get_mut(&id) {
            window.size = size;
        }
    }

    pub fn gc_viewports(&mut self, active: &ViewportIdSet) {
        self.windows.retain(|id, _| active.contains(id));
    }

    /// Returns the seconds spent waiting.
    pub fn paint(
        &mut self,
        id: ViewportId,
        pixels_per_point: f32,
        clear_color: [f32; 4],
        primitives: &[ClippedPrimitive],
        textures: &TexturesDelta,
        _window: &Arc<WinitWindow>,
    ) -> f32 {
        let since_last = self.last_paint.elapsed();
        self.last_paint = Instant::now();
        let mut pending = self.context.with_plugin(|pending: &mut PendingTextures| std::mem::take(&mut pending.0)).unwrap_or_default();
        pending.append(textures.clone());
        for (id, delta) in &pending.set {
            self.raster.update_texture(*id, delta);
        }
        if !pending.set.is_empty() {
            // the same triangles can show a changed picture, in any window
            for window in self.windows.values_mut() {
                window.shown = None;
            }
        }
        let result = self.try_paint(id, pixels_per_point, clear_color, primitives);
        for id in &pending.free {
            self.raster.free_texture(*id);
        }
        match result {
            Ok(true) => 0.0,
            Ok(false) => {
                let wait = MIN_FRAME.saturating_sub(since_last);
                std::thread::sleep(wait);
                self.last_paint = Instant::now();
                wait.as_secs_f32()
            }
            Err(error) => {
                log::error!("could not draw a frame: {error}");
                if let Some(window) = self.windows.get_mut(&id) {
                    window.surface = None;
                    window.shown = None;
                }
                self.context.request_repaint_after(Duration::from_millis(500));
                0.0
            }
        }
    }

    /// `Ok(false)` when nothing had to be put on screen.
    fn try_paint(
        &mut self,
        id: ViewportId,
        pixels_per_point: f32,
        clear_color: [f32; 4],
        primitives: &[ClippedPrimitive],
    ) -> Result<bool, softbuffer::SoftBufferError> {
        let Some(target) = self.windows.get_mut(&id) else {
            return Ok(false);
        };
        let size = target.size;
        let (Some(width), Some(height)) = (NonZeroU32::new(size[0]), NonZeroU32::new(size[1])) else {
            return Ok(false);
        };
        // closed plugin windows are kept invisible. Wayland cannot tell, and does not need to
        if target.window.is_minimized() == Some(true) || id != ViewportId::ROOT && target.window.is_visible() == Some(false) {
            target.shown = None;
            return Ok(false);
        }

        let mut hasher = self.hasher.build_hasher();
        hasher.write(bytemuck::cast_slice(&clear_color));
        hasher.write_u32(pixels_per_point.to_bits());
        hasher.write(bytemuck::cast_slice(&size));
        for ClippedPrimitive { clip_rect, primitive } in primitives {
            for side in [clip_rect.min.x, clip_rect.min.y, clip_rect.max.x, clip_rect.max.y] {
                hasher.write_u32(side.to_bits());
            }
            if let Primitive::Mesh(mesh) = primitive {
                hasher.write_u64(self.hasher.hash_one(mesh.texture_id));
                hasher.write(bytemuck::cast_slice(&mesh.indices));
                hasher.write(bytemuck::cast_slice(&mesh.vertices));
            }
        }
        let frame = hasher.finish();
        if target.shown == Some(frame) {
            return Ok(false);
        }

        if target.surface.is_none() {
            if self.display.is_none() {
                self.display = Some(softbuffer::Context::new(target.window.clone())?);
            }
            if let Some(display) = &self.display {
                target.surface = Some(softbuffer::Surface::new(display, target.window.clone())?);
            }
        }
        let Some(surface) = &mut target.surface else {
            return Ok(false);
        };
        surface.resize(width, height)?;
        let mut buffer = surface.buffer_mut()?;
        let [r, g, b, a] = clear_color.map(|part| (part * 255.0).round() as u8);
        // one thread as long as that keeps up with a 180 Hz screen
        let helpers = (self.work / 4.0).min(3.0) as usize;
        let begin = Instant::now();
        // a little-endian ARGB pixel is BGRA bytes, which is what egui-cpu writes
        self.raster.draw(
            bytemuck::cast_slice_mut(&mut buffer),
            [size[0] as usize, size[1] as usize],
            [b, g, r, a],
            primitives,
            pixels_per_point,
            helpers,
        );
        self.work = begin.elapsed().as_secs_f32() * 1000.0 * (helpers + 1) as f32;
        buffer.present()?;
        target.shown = Some(frame);
        Ok(true)
    }
}
