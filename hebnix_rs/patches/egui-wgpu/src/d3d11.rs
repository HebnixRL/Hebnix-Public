//! Hebnix: the main window drawn with Direct3D 11 instead of wgpu's DX12.
//!
//! A DX12 window costs ~170 MB of private memory in NVIDIA's driver before anything is drawn,
//! a D3D11 one ~55 MB. This also lets go of the graphics device while every window is
//! minimized or in the tray, and leaves the screen alone when a frame is the same as the last one.
//!
//! Unless [`use_gpu`] is on, egui-cpu draws the picture and a software device only shows it. That
//! saves the graphics driver's ~50 MB, and costs more CPU time while something moves.
//!
//! Output matches `egui.wgsl`'s `fs_main_gamma_framebuffer`. Paint callbacks and screenshots
//! are not supported; Hebnix uses neither. `--safe-rendering` still takes the wgpu path.

#![allow(unsafe_code, clippy::undocumented_unsafe_blocks)]

use std::collections::HashMap;
use std::hash::{BuildHasher as _, Hasher as _};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use egui::{ViewportId, ViewportIdMap, ViewportIdSet};
use epaint::textures::{TextureFilter, TextureOptions, TextureWrapMode, TexturesDelta};
use epaint::{ClippedPrimitive, ColorImage, ImageData, ImageDelta, Primitive, TextureId, Vertex};
use windows::Win32::Foundation::{E_FAIL, HWND};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONULL, MonitorFromWindow};
use windows::Win32::UI::WindowsAndMessaging::{IsIconic, IsWindowVisible};
use windows::core::{Error, Interface as _, PCSTR, Result, s};
use winit::raw_window_handle::{HasWindowHandle as _, RawWindowHandle};

use crate::renderer::ScissorRect;
use crate::{RendererOptions, WgpuConfiguration, WgpuSetup};

/// The limit egui-wgpu asks its own device for.
pub const MAX_TEXTURE_SIDE: usize = 8192;
/// How long every window has to be hidden before the graphics device is let go.
const RELEASE_AFTER: Duration = Duration::from_secs(3);
/// Skipped frames have no vsync to wait on, so a page that repaints nonstop is held to this.
const MIN_FRAME: Duration = Duration::from_millis(7);

const SHADER: &str = "
cbuffer Locals : register(b0) { float2 screen_size; uint dithering; uint unused; };
struct Varying { float4 position : SV_Position; float2 uv : TEXCOORD0; float4 color : COLOR0; };
Texture2D image : register(t0);
SamplerState image_sampler : register(s0);

Varying vs_main(float2 position : POSITION, float2 uv : TEXCOORD0, float4 color : COLOR0) {
    Varying output;
    output.position = float4(2.0 * position.x / screen_size.x - 1.0, 1.0 - 2.0 * position.y / screen_size.y, 0.0, 1.0);
    output.uv = uv;
    output.color = color;
    return output;
}

float4 ps_main(Varying input) : SV_Target {
    float4 color = input.color * image.Sample(image_sampler, input.uv);
    if (dithering == 1) {
        float noise = frac(52.9829189 * frac(0.06711056 * input.position.x + 0.00583715 * input.position.y));
        color.rgb += (noise - 0.5) * 0.95 / 255.0;
    }
    return color;
}
";

static USE_GPU: AtomicBool = AtomicBool::new(false);

/// Draw with the graphics card. Can change at any time, the next frame follows.
pub fn use_gpu(on: bool) {
    USE_GPU.store(on, Ordering::Relaxed);
}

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

pub struct D3d11Painter {
    context: egui::Context,
    dithering: bool,
    gpu: Option<Gpu>,
    cpu: Option<Cpu>,
    /// Pixels of the textures while there is no device to hold them.
    parked: HashMap<TextureId, Parked>,
    windows: ViewportIdMap<Window>,
    last_paint: Instant,
    hasher: ahash::RandomState,
}

/// Draws the picture itself, `Gpu` only shows it.
#[derive(Default)]
struct Cpu {
    raster: egui_cpu::Raster,
    pixels: Vec<[u8; 4]>,
    /// Milliseconds of work in the last frame, over all threads.
    work: f32,
}

struct Gpu {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    factory: IDXGIFactory2,
    composition: IDCompositionDevice,
    vertex_shader: ID3D11VertexShader,
    pixel_shader: ID3D11PixelShader,
    layout: ID3D11InputLayout,
    blend: ID3D11BlendState,
    rasterizer: ID3D11RasterizerState,
    locals: ID3D11Buffer,
    vertices: Option<(ID3D11Buffer, usize)>,
    indices: Option<(ID3D11Buffer, usize)>,
    samplers: HashMap<TextureOptions, ID3D11SamplerState>,
    textures: HashMap<TextureId, Texture>,
}

struct Texture {
    texture: ID3D11Texture2D,
    view: ID3D11ShaderResourceView,
    options: TextureOptions,
    size: [u32; 2],
}

struct Parked {
    pixels: Vec<u8>,
    options: TextureOptions,
    size: [u32; 2],
}

struct Window {
    // keeps the window handle valid
    _window: Arc<winit::window::Window>,
    hwnd: HWND,
    size: [u32; 2],
    surface: Option<Surface>,
    /// Hash of what is on screen, None when it has to be drawn again.
    shown: Option<u64>,
}

struct Surface {
    chain: IDXGISwapChain1,
    target: Option<ID3D11RenderTargetView>,
    size: [u32; 2],
    // the window shows the swap chain for as long as these live
    _target: IDCompositionTarget,
    _visual: IDCompositionVisual,
}

impl D3d11Painter {
    /// None when wgpu has to draw: another setup was asked for, or there is no usable device.
    pub fn new(context: &egui::Context, config: &WgpuConfiguration, options: RendererOptions) -> Option<Self> {
        let WgpuSetup::CreateNew(setup) = &config.wgpu_setup else {
            return None;
        };
        let descriptor = &setup.instance_descriptor;
        let composed = matches!(
            descriptor.backend_options.dx12.presentation_system,
            wgpu::Dx12SwapchainKind::DxgiFromVisual
        );
        if descriptor.backends != wgpu::Backends::DX12 || !composed {
            return None;
        }
        let cpu = (!USE_GPU.load(Ordering::Relaxed)).then(Cpu::default);
        match Gpu::new(cpu.is_some()) {
            Ok(gpu) => {
                log::info!("drawing with {}", drawer(cpu.is_some()));
                context.add_plugin(PendingTextures::default());
                Some(Self {
                    context: context.clone(),
                    dithering: options.dithering,
                    gpu: Some(gpu),
                    cpu,
                    parked: HashMap::new(),
                    windows: ViewportIdMap::default(),
                    last_paint: Instant::now(),
                    hasher: ahash::RandomState::with_seeds(1, 2, 3, 4),
                })
            }
            Err(error) => {
                log::warn!("Direct3D 11 is not available, using wgpu: {error}");
                None
            }
        }
    }

    /// Called every pass, also while minimized, which is when the device can go.
    pub fn set_window(&mut self, id: ViewportId, window: Option<Arc<winit::window::Window>>) {
        let Some(window) = window else {
            self.windows.clear();
            return;
        };
        if !self.windows.contains_key(&id) {
            let Ok(RawWindowHandle::Win32(handle)) = window.window_handle().map(|h| h.as_raw()) else {
                log::error!("no window handle to draw to");
                return;
            };
            let size = window.inner_size();
            self.windows.insert(
                id,
                Window {
                    hwnd: HWND(handle.hwnd.get() as *mut _),
                    _window: window,
                    size: [size.width, size.height],
                    surface: None,
                    shown: None,
                },
            );
        }
        if self.gpu.is_some()
            && self.last_paint.elapsed() >= RELEASE_AFTER
            && self.windows.iter().all(|(id, window)| is_hidden(*id, window.hwnd))
        {
            self.release();
        }
    }

    pub fn resized(&mut self, id: ViewportId, size: [u32; 2]) {
        if let Some(window) = self.windows.get_mut(&id) {
            window.size = size;
        }
    }

    pub fn gc_viewports(&mut self, active: &ViewportIdSet) {
        self.windows.retain(|id, _| active.contains(id));
    }

    /// Returns the seconds spent waiting for vsync.
    pub fn paint(
        &mut self,
        id: ViewportId,
        pixels_per_point: f32,
        clear_color: [f32; 4],
        primitives: &[ClippedPrimitive],
        textures: &TexturesDelta,
        window: &Arc<winit::window::Window>,
    ) -> f32 {
        if self.windows.get(&id).is_some_and(|window| is_hidden(id, window.hwnd)) {
            // Hebnix goes on running in the tray. The pictures wait for the next real paint.
            std::thread::sleep(MIN_FRAME);
            self.context.with_plugin(|pending: &mut PendingTextures| pending.0.append(textures.clone()));
            return MIN_FRAME.as_secs_f32();
        }
        let since_last = self.last_paint.elapsed();
        self.last_paint = Instant::now();
        let mut pending = self.context.with_plugin(|pending: &mut PendingTextures| std::mem::take(&mut pending.0)).unwrap_or_default();
        pending.append(textures.clone());
        let textures = &pending;
        let result = self.try_paint(id, pixels_per_point, clear_color, primitives, textures, window);
        // whatever was drawn, textures egui dropped are not used again
        for id in &textures.free {
            self.parked.remove(id);
            if let Some(cpu) = &mut self.cpu {
                cpu.raster.free_texture(*id);
            }
            if let Some(gpu) = &mut self.gpu {
                gpu.textures.remove(id);
            }
        }
        match result {
            Ok(Some(waited)) => waited,
            Ok(None) => {
                let wait = MIN_FRAME.saturating_sub(since_last);
                std::thread::sleep(wait);
                self.last_paint = Instant::now();
                wait.as_secs_f32()
            }
            Err(error) => {
                self.failed(&error);
                0.0
            }
        }
    }

    /// `Ok(None)` when the window already shows this frame.
    fn try_paint(
        &mut self,
        id: ViewportId,
        pixels_per_point: f32,
        clear_color: [f32; 4],
        primitives: &[ClippedPrimitive],
        textures: &TexturesDelta,
        window: &Arc<winit::window::Window>,
    ) -> Result<Option<f32>> {
        if self.cpu.is_some() == USE_GPU.load(Ordering::Relaxed) {
            self.switch();
        }
        if self.gpu.is_none() {
            self.gpu = Some(Gpu::new(self.cpu.is_some())?);
        }
        let gpu = self.gpu.as_mut().ok_or_else(|| Error::from_hresult(E_FAIL))?;
        for (id, parked) in self.parked.drain() {
            match &mut self.cpu {
                Some(cpu) => {
                    let image = ColorImage::from_rgba_premultiplied(parked.size.map(|side| side as usize), &parked.pixels);
                    cpu.raster.update_texture(id, &ImageDelta::full(image, parked.options));
                }
                None => gpu.create_texture(id, parked.size, &parked.pixels, parked.options)?,
            }
        }
        for (id, delta) in &textures.set {
            match &mut self.cpu {
                Some(cpu) => cpu.raster.update_texture(*id, delta),
                None => gpu.update_texture(*id, delta)?,
            }
        }

        let Some(target) = self.windows.get_mut(&id) else {
            return Ok(Some(0.0));
        };
        let size = target.size;
        if size[0] == 0 || size[1] == 0 {
            return Ok(Some(0.0));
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
        if !textures.set.is_empty() {
            // the same triangles can show a changed picture, in any window
            for window in self.windows.values_mut() {
                window.shown = None;
            }
        }
        let Some(target) = self.windows.get_mut(&id) else {
            return Ok(Some(0.0));
        };
        if target.shown == Some(frame) {
            return Ok(None);
        }

        gpu.prepare_surface(target)?;
        let Some(surface) = &target.surface else {
            return Err(Error::from_hresult(E_FAIL));
        };
        match &mut self.cpu {
            Some(Cpu { raster, pixels, work }) => {
                let [width, height] = surface.size.map(|side| side as usize);
                if pixels.len() != width * height {
                    *pixels = vec![[0; 4]; width * height];
                }
                let [r, g, b, a] = clear_color.map(|part| (part * 255.0).round() as u8);
                // one thread as long as that keeps up with a 180 Hz screen
                let helpers = (*work / 4.0).min(3.0) as usize;
                let begin = Instant::now();
                raster.draw(pixels, [width, height], [b, g, r, a], primitives, pixels_per_point, helpers);
                *work = begin.elapsed().as_secs_f32() * 1000.0 * (helpers + 1) as f32;
                unsafe {
                    let buffer: ID3D11Texture2D = surface.chain.GetBuffer(0)?;
                    gpu.context.UpdateSubresource(&buffer, 0, None, pixels.as_ptr().cast(), surface.size[0] * 4, 0);
                }
            }
            None => gpu.draw(surface, pixels_per_point, clear_color, primitives, self.dithering)?,
        }
        window.pre_present_notify();
        let start = Instant::now();
        unsafe { surface.chain.Present(1, DXGI_PRESENT(0)).ok()? };
        target.shown = Some(frame);
        Ok(Some(start.elapsed().as_secs_f32()))
    }

    /// Give the device back while nothing can be seen. The driver frees its memory within
    /// about ten seconds; the next paint makes a new device and puts the textures back.
    fn release(&mut self) {
        let Some(gpu) = &self.gpu else { return };
        let mut parked = HashMap::new();
        for (id, texture) in &gpu.textures {
            match gpu.read_texture(texture) {
                Ok(pixels) => {
                    parked.insert(*id, Parked { pixels, options: texture.options, size: texture.size });
                }
                Err(error) => {
                    // keep the device rather than lose a picture
                    log::warn!("could not read back a texture, keeping the device: {error}");
                    self.last_paint = Instant::now();
                    return;
                }
            }
        }
        let mut bytes: usize = parked.values().map(|texture| texture.pixels.len()).sum();
        self.parked = parked;
        if let Some(cpu) = &mut self.cpu {
            cpu.pixels = Vec::new();
            bytes = cpu.raster.texture_bytes();
        }
        log::info!("released the graphics device ({} KB of pictures kept)", bytes / 1024);
        self.drop_gpu();
    }

    /// Change between drawing on the CPU and on the graphics card, pictures included.
    fn switch(&mut self) {
        // egui holds on to the pictures it already sent, so they have to come along
        self.release();
        if self.gpu.is_some() {
            return;
        }
        if let Some(mut cpu) = self.cpu.take() {
            for (id, size, options, pixels) in cpu.raster.take_textures() {
                self.parked.insert(id, Parked { pixels, options, size: size.map(|side| side as u32) });
            }
        } else {
            self.cpu = Some(Cpu::default());
        }
        log::info!("now drawing with {}", drawer(self.cpu.is_some()));
    }

    fn drop_gpu(&mut self) {
        for window in self.windows.values_mut() {
            window.surface = None;
            window.shown = None;
        }
        if let Some(gpu) = self.gpu.take() {
            unsafe {
                gpu.context.ClearState();
                gpu.context.Flush();
            }
        }
    }

    fn failed(&mut self, error: &Error) {
        let removed = self.gpu.as_ref().and_then(|gpu| unsafe { gpu.device.GetDeviceRemovedReason() }.err());
        let Some(reason) = removed else {
            log::error!("could not draw a frame: {error}");
            for window in self.windows.values_mut() {
                window.shown = None;
            }
            self.context.request_repaint_after(Duration::from_millis(500));
            return;
        };
        // A driver update or crash took the device and every texture on it. Have egui send the
        // fonts and images again: a family nobody uses makes the definitions differ.
        log::warn!("graphics device lost ({reason}), making a new one");
        self.drop_gpu();
        self.parked.clear();
        self.context.forget_all_images();
        let mut fonts = self.context.fonts(|fonts| fonts.definitions().clone());
        let name = format!("device-lost-{:?}", Instant::now());
        fonts.families.insert(egui::FontFamily::Name(name.into()), Vec::new());
        self.context.set_fonts(fonts);
        self.context.request_repaint_after(Duration::from_millis(100));
    }
}

fn drawer(cpu: bool) -> &'static str {
    if cpu { "the CPU" } else { "Direct3D 11" }
}

/// Minimized, or on no monitor, which is where Hebnix puts its window to hide to the tray.
/// Closed plugin windows are kept invisible. The main one only starts that way, until its first frame.
fn is_hidden(id: ViewportId, hwnd: HWND) -> bool {
    unsafe {
        IsIconic(hwnd).as_bool()
            || MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL).is_invalid()
            || id != ViewportId::ROOT && !IsWindowVisible(hwnd).as_bool()
    }
}

impl Gpu {
    fn new(software: bool) -> Result<Self> {
        unsafe {
            let mut device = None;
            let mut context = None;
            D3D11CreateDevice(
                None,
                if software { D3D_DRIVER_TYPE_WARP } else { D3D_DRIVER_TYPE_HARDWARE },
                Default::default(),
                // a UI does not need the driver's own worker threads or their memory
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS,
                Some(&[D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_10_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            let (Some(device), Some(context)) = (device, context) else {
                return Err(Error::from_hresult(E_FAIL));
            };
            let dxgi: IDXGIDevice1 = device.cast()?;
            dxgi.SetMaximumFrameLatency(1)?;
            let factory: IDXGIFactory2 = dxgi.GetAdapter()?.GetParent()?;
            let composition: IDCompositionDevice = DCompositionCreateDevice(&dxgi)?;

            let vertex_code = compile(s!("vs_main"), s!("vs_4_0"))?;
            let pixel_code = compile(s!("ps_main"), s!("ps_4_0"))?;
            let mut vertex_shader = None;
            device.CreateVertexShader(bytes(&vertex_code), None, Some(&mut vertex_shader))?;
            let mut pixel_shader = None;
            device.CreatePixelShader(bytes(&pixel_code), None, Some(&mut pixel_shader))?;
            let element = |name, format, offset| D3D11_INPUT_ELEMENT_DESC {
                SemanticName: name,
                Format: format,
                AlignedByteOffset: offset,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                ..Default::default()
            };
            let mut layout = None;
            device.CreateInputLayout(
                &[
                    element(s!("POSITION"), DXGI_FORMAT_R32G32_FLOAT, 0),
                    element(s!("TEXCOORD"), DXGI_FORMAT_R32G32_FLOAT, 8),
                    element(s!("COLOR"), DXGI_FORMAT_R8G8B8A8_UNORM, 16),
                ],
                bytes(&vertex_code),
                Some(&mut layout),
            )?;

            let mut blend_desc = D3D11_BLEND_DESC::default();
            blend_desc.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: true.into(),
                SrcBlend: D3D11_BLEND_ONE,
                DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_INV_DEST_ALPHA,
                DestBlendAlpha: D3D11_BLEND_ONE,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
            };
            let mut blend = None;
            device.CreateBlendState(&blend_desc, Some(&mut blend))?;
            let mut rasterizer = None;
            device.CreateRasterizerState(
                &D3D11_RASTERIZER_DESC {
                    FillMode: D3D11_FILL_SOLID,
                    CullMode: D3D11_CULL_NONE,
                    DepthClipEnable: true.into(),
                    ScissorEnable: true.into(),
                    ..Default::default()
                },
                Some(&mut rasterizer),
            )?;
            let mut locals = None;
            device.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: 16,
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut locals),
            )?;

            let made = || Error::from_hresult(E_FAIL);
            Ok(Self {
                factory,
                composition,
                vertex_shader: vertex_shader.ok_or_else(made)?,
                pixel_shader: pixel_shader.ok_or_else(made)?,
                layout: layout.ok_or_else(made)?,
                blend: blend.ok_or_else(made)?,
                rasterizer: rasterizer.ok_or_else(made)?,
                locals: locals.ok_or_else(made)?,
                vertices: None,
                indices: None,
                samplers: HashMap::new(),
                textures: HashMap::new(),
                device,
                context,
            })
        }
    }

    fn create_texture(&mut self, id: TextureId, size: [u32; 2], pixels: &[u8], options: TextureOptions) -> Result<()> {
        assert_eq!(pixels.len(), size[0] as usize * size[1] as usize * 4, "texture size and pixels differ");
        let desc = D3D11_TEXTURE2D_DESC {
            Width: size[0],
            Height: size[1],
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            ..Default::default()
        };
        let data = D3D11_SUBRESOURCE_DATA {
            pSysMem: pixels.as_ptr().cast(),
            SysMemPitch: size[0] * 4,
            SysMemSlicePitch: 0,
        };
        unsafe {
            let mut texture = None;
            self.device.CreateTexture2D(&desc, Some(&data), Some(&mut texture))?;
            let texture = texture.ok_or_else(|| Error::from_hresult(E_FAIL))?;
            let mut view = None;
            self.device.CreateShaderResourceView(&texture, None, Some(&mut view))?;
            let view = view.ok_or_else(|| Error::from_hresult(E_FAIL))?;
            self.textures.insert(id, Texture { texture, view, options, size });
        }
        Ok(())
    }

    fn update_texture(&mut self, id: TextureId, delta: &ImageDelta) -> Result<()> {
        let ImageData::Color(image) = &delta.image;
        let size = [image.width() as u32, image.height() as u32];
        let pixels: &[u8] = bytemuck::cast_slice(&image.pixels);
        let Some(pos) = delta.pos else {
            return self.create_texture(id, size, pixels, delta.options);
        };
        assert_eq!(pixels.len(), size[0] as usize * size[1] as usize * 4, "texture size and pixels differ");
        let [left, top] = [pos[0] as u32, pos[1] as u32];
        let Some(texture) = self.textures.get_mut(&id) else {
            log::warn!("update for a texture that is gone: {id:?}");
            return Ok(());
        };
        if size[0] == 0 || size[1] == 0 || left + size[0] > texture.size[0] || top + size[1] > texture.size[1] {
            log::warn!("update outside of texture {id:?}");
            return Ok(());
        }
        texture.options = delta.options;
        let area = D3D11_BOX { left, top, front: 0, right: left + size[0], bottom: top + size[1], back: 1 };
        unsafe {
            self.context.UpdateSubresource(&texture.texture, 0, Some(&area), pixels.as_ptr().cast(), size[0] * 4, 0);
        }
        Ok(())
    }

    fn read_texture(&self, texture: &Texture) -> Result<Vec<u8>> {
        let [width, height] = texture.size;
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_STAGING,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..Default::default()
        };
        let row = width as usize * 4;
        let mut pixels = Vec::with_capacity(row * height as usize);
        unsafe {
            let mut staging = None;
            self.device.CreateTexture2D(&desc, None, Some(&mut staging))?;
            let staging = staging.ok_or_else(|| Error::from_hresult(E_FAIL))?;
            self.context.CopyResource(&staging, &texture.texture);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            for y in 0..height as usize {
                let start = mapped.pData.cast::<u8>().add(y * mapped.RowPitch as usize);
                pixels.extend_from_slice(std::slice::from_raw_parts(start, row));
            }
            self.context.Unmap(&staging, 0);
        }
        Ok(pixels)
    }

    /// Make the window's swap chain, or fit it to the window.
    fn prepare_surface(&self, window: &mut Window) -> Result<()> {
        let size = window.size;
        unsafe {
            if let Some(surface) = &mut window.surface {
                if surface.size != size {
                    // every reference to the old buffers has to go first
                    surface.target = None;
                    self.context.ClearState();
                    self.context.Flush();
                    surface.chain.ResizeBuffers(0, size[0], size[1], DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0))?;
                    surface.target = Some(self.target_of(&surface.chain)?);
                    surface.size = size;
                }
                return Ok(());
            }
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: size[0],
                Height: size[1],
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                ..Default::default()
            };
            let chain = self.factory.CreateSwapChainForComposition(&self.device, &desc, None)?;
            let target = self.composition.CreateTargetForHwnd(window.hwnd, false)?;
            let visual = self.composition.CreateVisual()?;
            visual.SetContent(&chain)?;
            target.SetRoot(&visual)?;
            self.composition.Commit()?;
            window.surface = Some(Surface {
                target: Some(self.target_of(&chain)?),
                chain,
                size,
                _target: target,
                _visual: visual,
            });
        }
        Ok(())
    }

    fn target_of(&self, chain: &IDXGISwapChain1) -> Result<ID3D11RenderTargetView> {
        unsafe {
            let buffer: ID3D11Texture2D = chain.GetBuffer(0)?;
            let mut target = None;
            self.device.CreateRenderTargetView(&buffer, None, Some(&mut target))?;
            target.ok_or_else(|| Error::from_hresult(E_FAIL))
        }
    }

    fn draw(
        &mut self,
        surface: &Surface,
        pixels_per_point: f32,
        clear_color: [f32; 4],
        primitives: &[ClippedPrimitive],
        dithering: bool,
    ) -> Result<()> {
        let size = surface.size;
        let meshes = || {
            primitives.iter().filter_map(|clipped| match &clipped.primitive {
                Primitive::Mesh(mesh) => Some((&clipped.clip_rect, mesh)),
                Primitive::Callback(_) => None,
            })
        };
        let vertex_count: usize = meshes().map(|(_, mesh)| mesh.vertices.len()).sum();
        let index_count: usize = meshes().map(|(_, mesh)| mesh.indices.len()).sum();
        unsafe {
            let context = self.context.clone();
            let Some(target) = &surface.target else {
                return Err(Error::from_hresult(E_FAIL));
            };
            context.ClearRenderTargetView(target, &clear_color);
            if vertex_count == 0 || index_count == 0 {
                return Ok(());
            }
            upload(&self.device, &context, &mut self.vertices, D3D11_BIND_VERTEX_BUFFER, vertex_count, meshes().map(|(_, mesh)| mesh.vertices.as_slice()))?;
            upload(&self.device, &context, &mut self.indices, D3D11_BIND_INDEX_BUFFER, index_count, meshes().map(|(_, mesh)| mesh.indices.as_slice()))?;
            let locals = [
                (size[0] as f32 / pixels_per_point).to_bits(),
                (size[1] as f32 / pixels_per_point).to_bits(),
                u32::from(dithering),
                0,
            ];
            context.UpdateSubresource(&self.locals, 0, None, locals.as_ptr().cast(), 0, 0);

            // a flip swap chain unbinds its buffer on every present
            context.OMSetRenderTargets(Some(&[Some(target.clone())]), None);
            context.OMSetBlendState(&self.blend, None, u32::MAX);
            context.RSSetState(&self.rasterizer);
            context.RSSetViewports(Some(&[D3D11_VIEWPORT {
                Width: size[0] as f32,
                Height: size[1] as f32,
                MaxDepth: 1.0,
                ..Default::default()
            }]));
            context.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.IASetInputLayout(&self.layout);
            let vertices = self.vertices.as_ref().map(|(buffer, _)| buffer.clone());
            context.IASetVertexBuffers(0, 1, Some(&vertices), Some(&(size_of::<Vertex>() as u32)), Some(&0));
            context.IASetIndexBuffer(self.indices.as_ref().map(|(buffer, _)| buffer), DXGI_FORMAT_R32_UINT, 0);
            context.VSSetShader(&self.vertex_shader, None);
            context.PSSetShader(&self.pixel_shader, None);
            context.VSSetConstantBuffers(0, Some(&[Some(self.locals.clone())]));
            context.PSSetConstantBuffers(0, Some(&[Some(self.locals.clone())]));

            let (mut first_vertex, mut first_index) = (0, 0);
            for (clip_rect, mesh) in meshes() {
                let (vertex, index) = (first_vertex, first_index);
                first_vertex += mesh.vertices.len() as i32;
                first_index += mesh.indices.len() as u32;
                let clip = ScissorRect::new(clip_rect, pixels_per_point, size);
                if clip.width == 0 || clip.height == 0 || mesh.indices.is_empty() {
                    continue;
                }
                let Some(texture) = self.textures.get(&mesh.texture_id) else {
                    log::warn!("Missing texture: {:?}", mesh.texture_id);
                    continue;
                };
                let sampler = match self.samplers.get(&texture.options) {
                    Some(sampler) => sampler.clone(),
                    None => {
                        let sampler = create_sampler(&self.device, texture.options)?;
                        self.samplers.insert(texture.options, sampler.clone());
                        sampler
                    }
                };
                context.RSSetScissorRects(Some(&[windows::Win32::Foundation::RECT {
                    left: clip.x as i32,
                    top: clip.y as i32,
                    right: (clip.x + clip.width) as i32,
                    bottom: (clip.y + clip.height) as i32,
                }]));
                context.PSSetShaderResources(0, Some(&[Some(texture.view.clone())]));
                context.PSSetSamplers(0, Some(&[Some(sampler)]));
                context.DrawIndexed(mesh.indices.len() as u32, index, vertex);
            }
        }
        Ok(())
    }
}

/// Fill a dynamic buffer with all of `parts`, making a larger one when they don't fit.
fn upload<'a, T: bytemuck::Pod>(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    slot: &mut Option<(ID3D11Buffer, usize)>,
    bind: D3D11_BIND_FLAG,
    count: usize,
    parts: impl Iterator<Item = &'a [T]>,
) -> Result<()> {
    unsafe {
        if slot.as_ref().is_none_or(|(_, capacity)| *capacity < count) {
            let capacity = count.next_power_of_two().max(1024);
            let desc = D3D11_BUFFER_DESC {
                ByteWidth: (capacity * size_of::<T>()) as u32,
                Usage: D3D11_USAGE_DYNAMIC,
                BindFlags: bind.0 as u32,
                CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
                ..Default::default()
            };
            let mut buffer = None;
            device.CreateBuffer(&desc, None, Some(&mut buffer))?;
            *slot = buffer.map(|buffer| (buffer, capacity));
        }
        let Some((buffer, _)) = slot else {
            return Err(Error::from_hresult(E_FAIL));
        };
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        context.Map(&*buffer, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))?;
        let mut to = mapped.pData.cast::<T>();
        for part in parts {
            std::ptr::copy_nonoverlapping(part.as_ptr(), to, part.len());
            to = to.add(part.len());
        }
        context.Unmap(&*buffer, 0);
    }
    Ok(())
}

fn create_sampler(device: &ID3D11Device, options: TextureOptions) -> Result<ID3D11SamplerState> {
    // egui-wgpu's textures have no mipmaps either
    let filter = match (options.minification, options.magnification) {
        (TextureFilter::Nearest, TextureFilter::Nearest) => D3D11_FILTER_MIN_MAG_MIP_POINT,
        (TextureFilter::Nearest, TextureFilter::Linear) => D3D11_FILTER_MIN_POINT_MAG_LINEAR_MIP_POINT,
        (TextureFilter::Linear, TextureFilter::Nearest) => D3D11_FILTER_MIN_LINEAR_MAG_MIP_POINT,
        (TextureFilter::Linear, TextureFilter::Linear) => D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT,
    };
    let wrap = match options.wrap_mode {
        TextureWrapMode::ClampToEdge => D3D11_TEXTURE_ADDRESS_CLAMP,
        TextureWrapMode::Repeat => D3D11_TEXTURE_ADDRESS_WRAP,
        TextureWrapMode::MirroredRepeat => D3D11_TEXTURE_ADDRESS_MIRROR,
    };
    let desc = D3D11_SAMPLER_DESC {
        Filter: filter,
        AddressU: wrap,
        AddressV: wrap,
        AddressW: wrap,
        ComparisonFunc: D3D11_COMPARISON_NEVER,
        MaxLOD: D3D11_FLOAT32_MAX,
        ..Default::default()
    };
    let mut sampler = None;
    unsafe { device.CreateSamplerState(&desc, Some(&mut sampler))? };
    sampler.ok_or_else(|| Error::from_hresult(E_FAIL))
}

fn compile(entry: PCSTR, target: PCSTR) -> Result<ID3DBlob> {
    let mut code = None;
    let mut errors: Option<ID3DBlob> = None;
    let result = unsafe {
        D3DCompile(SHADER.as_ptr().cast(), SHADER.len(), None, None, None, entry, target, 0, 0, &mut code, Some(&mut errors))
    };
    if let (Err(_), Some(errors)) = (&result, &errors) {
        log::error!("shader: {}", String::from_utf8_lossy(bytes(errors)));
    }
    result?;
    code.ok_or_else(|| Error::from_hresult(E_FAIL))
}

fn bytes(blob: &ID3DBlob) -> &[u8] {
    unsafe { std::slice::from_raw_parts(blob.GetBufferPointer().cast(), blob.GetBufferSize()) }
}
