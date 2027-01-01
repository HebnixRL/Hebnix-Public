//! wlr-layer-shell overlay surface + wl_shm software rendering.
//!
//! A fullscreen, click-through `Layer::Overlay` surface (empty input region,
//! `KeyboardInteractivity::None`) rendered with tiny-skia into wl_shm
//! buffers.
//!
//! The layer surface only exists while something is drawn: hiding destroys
//! it and the next drawn frame creates a new one on the monitor Rocket
//! League is on (matched by the game window's position), the same way the
//! HTML overlay's GTK layer surface comes and goes. Created once and left
//! to the compositor, it stayed on whichever monitor was active when Hebnix
//! started, and unmapping/remapping one surface trips over compositors that
//! reset its state on unmap (KWin).
//!
//! Works over RL in both Borderless Windowed and the game's own real
//! fullscreen (confirmed live on Hyprland) -- the `Overlay` layer is above
//! `top` by design, so it isn't subject to whatever the compositor does to
//! hide bars/panels during fullscreen.
//!
//! The layer surface covers the monitor with a single transparent pixel, and
//! the picture is on a subsurface only as large as what's drawn: resizing a
//! layer surface needs the compositor's answer first and shows a frame in the
//! wrong place, while a subsurface changes place, size and picture in one
//! commit. Only the pixels that changed are copied and damaged.
//!
//! With a scaled monitor plugins still draw in its logical size, onto a canvas
//! with all of its physical pixels (see `Screen`).

use smithay_client_toolkit::compositor::{CompositorHandler, CompositorState, Region};
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::registry_handlers;
use smithay_client_toolkit::reexports::protocols::wp::viewporter::client::{
    wp_viewport::WpViewport, wp_viewporter::WpViewporter,
};
use smithay_client_toolkit::shell::wlr_layer::{
    Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
    LayerSurfaceConfigure,
};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shm::slot::{Buffer, SlotPool};
use smithay_client_toolkit::shm::{Shm, ShmHandler};
use smithay_client_toolkit::subcompositor::SubcompositorState;
use smithay_client_toolkit::{
    delegate_compositor, delegate_layer, delegate_output, delegate_registry, delegate_shm,
    delegate_subcompositor,
};
use wayland_client::protocol::{wl_output, wl_shm, wl_subsurface, wl_surface};
use wayland_client::{Connection, EventQueue, QueueHandle, delegate_noop};

use super::Screen;
use super::area::Area;

/// the picture's edges fall on multiples of this many logical pixels: a
/// widget that grows a little doesn't need new buffers, and with any
/// fractional scale (they come in 120ths) they're whole physical pixels
const GRID: u32 = 120;
/// how long the picture has to be needlessly large before it shrinks
const SHRINK_AFTER: std::time::Duration = std::time::Duration::from_secs(2);

struct State {
    registry_state: RegistryState,
    output_state: OutputState,
    shm: Shm,
    pool: SlotPool,
    width: u32,
    height: u32,
    configured: bool,
    closed: bool,
}

impl CompositorHandler for State {
    /// nothing to do: `screen` takes the scale from the monitor's mode, which
    /// also knows fractional ones, before every frame
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: i32,
    ) {
    }
    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {}
    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for State {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl LayerShellHandler for State {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface) {
        self.closed = true;
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _: u32,
    ) {
        let (w, h) = configure.new_size;
        if w > 0 && h > 0 {
            self.width = w;
            self.height = h;
            self.configured = true;
        } else if w == 0 && h == 0 {
            // with all anchors set, compositor should give us full size and keep previous size if we have one
            if self.width > 0 && self.height > 0 {
                self.configured = true;
            }
        } else {
            if w > 0 && h > 0 {
                self.width = w;
                self.height = h;
                self.configured = true;
            } else if self.width > 0 && self.height > 0 {
                self.configured = true;
            }
        }
    }
}

impl ShmHandler for State {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

delegate_compositor!(State);
delegate_output!(State);
delegate_shm!(State);
delegate_subcompositor!(State);
delegate_noop!(State: ignore WpViewporter);
delegate_noop!(State: ignore WpViewport);
delegate_layer!(State);
delegate_registry!(State);

impl ProvidesRegistryState for State {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState];
}

/// a buffer of the picture, and what of it isn't up to date
struct Picture {
    buffer: Buffer,
    stale: Option<Area>,
}

/// the surfaces on screen
struct Shown {
    layer: LayerSurface,
    layer_view: Option<WpViewport>,
    /// the size the layer surface's transparent pixel was stretched to
    covers: Option<(u32, u32)>,
    blank: Option<Buffer>,
    picture: wl_surface::WlSurface,
    picture_at: wl_subsurface::WlSubsurface,
    picture_view: Option<WpViewport>,
    /// the part of the canvas on the picture, in physical pixels
    area: Option<Area>,
    /// since when a smaller one would have done
    too_large: Option<std::time::Instant>,
}

impl Drop for Shown {
    fn drop(&mut self) {
        for view in [&self.picture_view, &self.layer_view].into_iter().flatten() {
            view.destroy();
        }
        self.picture_at.destroy();
        self.picture.destroy();
        // the layer surface destroys itself
    }
}

pub struct WaylandOverlay {
    conn: Connection,
    queue: EventQueue<State>,
    qh: QueueHandle<State>,
    state: State,
    compositor: CompositorState,
    layer_shell: LayerShell,
    subcompositor: SubcompositorState,
    /// None on the few compositors without it, where nothing is scaled
    viewporter: Option<WpViewporter>,
    /// the mapped surfaces, None while hidden (see module docs)
    shown: Option<Shown>,
    /// the monitor they were created on; None when left to the compositor
    output: Option<wl_output::WlOutput>,
    /// Rocket League's window, (left, top, right, bottom) in the
    /// compositor's logical desktop coordinates
    target: Option<(i32, i32, i32, i32)>,
    /// buffers presented so far, reused round-robin once the compositor
    /// releases them (see `present`). Capped at a handful so a burst of
    /// frames outrunning the compositor's release rate can't grow the
    /// wl_shm pool without bound -- it used to allocate a brand new buffer
    /// on every single frame, which measurably leaked into the multiple
    /// gigabytes range over a session with sustained overlay activity.
    pictures: Vec<Picture>,
}

impl WaylandOverlay {
    pub fn new() -> Result<Self, String> {
        let conn = Connection::connect_to_env()
            .map_err(|e| format!("wayland connect failed: {e}"))?;
        let (globals, mut queue) = wayland_client::globals::registry_queue_init(&conn)
            .map_err(|e| format!("wayland registry init failed: {e}"))?;
        let qh = queue.handle();

        let compositor =
            CompositorState::bind(&globals, &qh).map_err(|e| format!("wl_compositor: {e}"))?;
        let layer_shell = LayerShell::bind(&globals, &qh)
            .map_err(|e| format!("wlr-layer-shell not available (compositor isn't wlroots-based, or doesn't support it): {e}"))?;
        let shm = Shm::bind(&globals, &qh).map_err(|e| format!("wl_shm: {e}"))?;
        let subcompositor =
            SubcompositorState::bind(compositor.wl_compositor().clone(), &globals, &qh)
                .map_err(|e| format!("wl_subcompositor: {e}"))?;
        let viewporter = globals.bind(&qh, 1..=1, ()).ok();
        // grows with the picture
        let pool = SlotPool::new(256 * 1024, &shm).map_err(|e| format!("shm pool: {e}"))?;

        let mut state = State {
            registry_state: RegistryState::new(&globals),
            output_state: OutputState::new(&globals, &qh),
            shm,
            pool,
            width: 0,
            height: 0,
            configured: false,
            closed: false,
        };
        // fetch the monitors' names and positions, needed to place the
        // surface on the game's monitor
        queue
            .roundtrip(&mut state)
            .map_err(|e| format!("wayland output query failed: {e}"))?;

        Ok(WaylandOverlay {
            conn,
            queue,
            qh,
            state,
            compositor,
            layer_shell,
            subcompositor,
            viewporter,
            shown: None,
            output: None,
            target: None,
            pictures: Vec::new(),
        })
    }

    /// where Rocket League's window is, so the overlay goes on its monitor.
    /// None (unknown) keeps whatever monitor the surface is already on.
    pub fn set_target(&mut self, rect: Option<(i32, i32, i32, i32)>) {
        self.target = rect;
    }

    /// the monitor holding the centre of the game window
    fn target_output(&self) -> Option<(wl_output::WlOutput, Screen)> {
        let (left, top, right, bottom) = self.target?;
        let (cx, cy) = ((left + right) / 2, (top + bottom) / 2);
        self.state.output_state.outputs().find_map(|output| {
            let info = self.state.output_state.info(&output)?;
            let (x, y) = info.logical_position.unwrap_or(info.location);
            let screen = self.screen_of(&output)?;
            let inside = (x..x + screen.width as i32).contains(&cx)
                && (y..y + screen.height as i32).contains(&cy);
            inside.then_some((output, screen))
        })
    }

    fn screen_of(&self, output: &wl_output::WlOutput) -> Option<Screen> {
        let info = self.state.output_state.info(output)?;
        let mode = info.modes.iter().find(|m| m.current).map(|m| m.dimensions);
        // a monitor on its side has its mode's width as height
        let turned = matches!(
            info.transform,
            wl_output::Transform::_90
                | wl_output::Transform::_270
                | wl_output::Transform::Flipped90
                | wl_output::Transform::Flipped270
        );
        let mode = mode.map(|(w, h)| if turned { (h, w) } else { (w, h) });
        let (w, h) = info.logical_size.or_else(|| {
            // no xdg-output: physical mode size over the integer scale
            let scale = info.scale_factor.max(1);
            mode.map(|(w, h)| (w / scale, h / scale))
        })?;
        if w <= 0 || h <= 0 {
            return None;
        }
        let mode = mode.filter(|(mode_w, mode_h)| {
            self.viewporter.is_some() && *mode_w > 0 && *mode_h > 0
        });
        Some(Screen::new((w as u32, h as u32), mode.map(|(w, h)| (w as u32, h as u32))))
    }

    /// the screen the mapped surfaces are on, at the size the compositor gave
    fn screen(&self) -> Screen {
        let size = (self.state.width, self.state.height);
        let known = self.output.as_ref().and_then(|output| self.screen_of(output));
        known.filter(|screen| (screen.width, screen.height) == size).unwrap_or(Screen::new(size, None))
    }

    /// create, set up and commit a fresh layer surface (no buffer yet; the
    /// compositor answers the commit with the configure `present` waits for)
    fn create_layer(&mut self) {
        let output = self.target_output().map(|(output, _)| output);
        let surface = self.compositor.create_surface(&self.qh);

        // click-through: empty input region so pointer/keyboard events pass
        // straight through to whatever's underneath.
        if let Ok(region) = Region::new(&self.compositor) {
            surface.set_input_region(Some(region.wl_region()));
        }

        let layer = self.layer_shell.create_layer_surface(
            &self.qh,
            surface,
            Layer::Overlay,
            Some("hebnix-overlay"),
            output.as_ref(),
        );
        layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer.set_size(0, 0); // 0,0 with all anchors = compositor picks full output size
        layer.commit();

        let (picture_at, picture) =
            self.subcompositor.create_subsurface(layer.wl_surface().clone(), &self.qh);
        if let Ok(region) = Region::new(&self.compositor) {
            picture.set_input_region(Some(region.wl_region()));
        }
        let view = |surface: &wl_surface::WlSurface| {
            self.viewporter.as_ref().map(|v| v.get_viewport(surface, &self.qh, ()))
        };

        self.state.configured = false;
        self.shown = Some(Shown {
            layer_view: view(layer.wl_surface()),
            picture_view: view(&picture),
            layer,
            covers: None,
            blank: None,
            picture,
            picture_at,
            area: None,
            too_large: None,
        });
        self.output = output;
    }

    /// destroy the surfaces (and the buffers that were attached to them)
    fn destroy_layer(&mut self) {
        self.pictures.clear();
        self.shown = None;
        self.output = None;
        self.state.configured = false;
        let _ = self.conn.flush();
    }

    /// read and dispatch whatever the compositor has sent, without blocking.
    /// Marks the connection closed if it died.
    fn pump(&mut self) {
        let _ = self.conn.flush();
        // `dispatch_pending` alone only processes events already read
        // into the queue's internal buffer -- it does not itself read
        // the socket. Without also reading here, events the compositor
        // sends later (critically, wl_buffer.release) never arrive, so
        // `present`'s buffer-reuse check sees every buffer as
        // permanently "still active" and silently drops every frame
        // after the first few.
        //
        // `ReadEventsGuard::read()` may only be called when the fd is
        // actually readable -- calling it unconditionally desyncs
        // fd-bearing messages on the socket. A protocol error surfaces
        // through `read()`'s Result, not `dispatch_pending`'s, so both
        // must be checked, or a dead connection looks alive forever and
        // the auto-recreate path never runs.
        let mut dead = false;
        if let Some(guard) = self.queue.prepare_read() {
            use std::os::fd::AsFd;
            let readable = nix::poll::poll(
                &mut [nix::poll::PollFd::new(self.queue.as_fd(), nix::poll::PollFlags::POLLIN)],
                nix::poll::PollTimeout::ZERO,
            )
            .map(|n| n > 0)
            .unwrap_or(false);
            if readable {
                if let Err(e) = guard.read() {
                    tracing::warn!("overlay: wayland read failed, will recreate: {e}");
                    dead = true;
                }
            }
        }
        if let Err(e) = self.queue.dispatch_pending(&mut self.state) {
            tracing::warn!("overlay: wayland dispatch failed, will recreate: {e}");
            dead = true;
        }
        if dead {
            // connection is dead (protocol error, compositor hung up,
            // etc). Mark closed so `NativeOverlay` (mod_linux.rs) tears
            // down and recreates the backend instead of retrying a broken
            // connection forever.
            self.state.closed = true;
        }
    }

    /// pump pending wayland events (non-blocking) and return the screen to
    /// draw for: the mapped surface's, else the game's. None if the
    /// connection died or no size is known yet.
    pub fn poll_screen(&mut self) -> Option<Screen> {
        self.pump();
        if self.state.closed {
            return None;
        }
        let target = self.target_output();
        // the game moved to another monitor: start over there
        if let (Some(_), Some((want, _))) = (&self.shown, &target)
            && self.output.as_ref() != Some(want)
        {
            self.destroy_layer();
        }
        if self.shown.is_some() && self.state.configured {
            return Some(self.screen());
        }
        if let Some((_, screen)) = target {
            return Some(screen);
        }
        if self.state.width > 0 && self.state.height > 0 {
            return Some(self.screen());
        }
        // nothing known about the monitors: map a surface once to learn the
        // size (it stays mapped only if the frame draws something)
        if self.shown.is_none() {
            self.create_layer();
            if let Err(e) = self.queue.roundtrip(&mut self.state) {
                tracing::warn!("overlay: wayland roundtrip failed, will recreate: {e}");
                self.state.closed = true;
                return None;
            }
        }
        (self.state.configured && self.state.width > 0 && self.state.height > 0)
            .then(|| self.screen())
    }

    /// put `pixmap` on screen, mapping the surfaces first if they're hidden.
    /// `changed` is what differs from the last frame that was committed, and
    /// `drawn` the box around everything on it. A frame drawn for a size other
    /// than the one the compositor configured is skipped (the next one uses
    /// the right size). Returns whether it was committed.
    pub fn present(&mut self, pixmap: &tiny_skia::Pixmap, changed: Area, drawn: Area) -> bool {
        if self.state.closed {
            return false;
        }
        if self.shown.is_none() {
            self.create_layer();
        }
        if !self.state.configured {
            if let Err(e) = self.queue.roundtrip(&mut self.state) {
                tracing::warn!("overlay: wayland roundtrip failed, will recreate: {e}");
                self.state.closed = true;
                return false;
            }
            if !self.state.configured {
                return false;
            }
        }
        let screen = self.screen();
        if screen.width == 0
            || screen.height == 0
            || (pixmap.width(), pixmap.height()) != screen.pixels
        {
            return false;
        }
        self.cover(&screen);
        let Some(shown) = self.shown.as_mut() else { return false };

        // the picture grows at once and shrinks after a while
        let needed = screen.snapped(&drawn, GRID);
        let kept = shown.area.filter(|area| {
            if !area.contains(&needed) || area.right > screen.pixels.0 || area.bottom > screen.pixels.1 {
                return false;
            }
            if *area == needed {
                shown.too_large = None;
                return true;
            }
            shown.too_large.get_or_insert_with(std::time::Instant::now).elapsed() < SHRINK_AFTER
        });
        let moved = kept.is_none();
        let area = kept.unwrap_or(needed);
        if moved {
            shown.too_large = None;
            self.pictures.clear();
        }
        // what falls outside was blank before and still is
        let Some(changed) = (if moved { Some(area) } else { changed.intersection(&area) }) else {
            return true;
        };

        let free = self.pictures.iter().position(|p| !p.buffer.slot().has_active_buffers());
        let index = match free {
            Some(index) => index,
            None if self.pictures.len() < 3 => {
                let created = self.state.pool.create_buffer(
                    area.width() as i32,
                    area.height() as i32,
                    area.width() as i32 * 4,
                    wl_shm::Format::Argb8888,
                );
                match created {
                    Ok((buffer, _canvas)) => {
                        self.pictures.push(Picture { buffer, stale: Some(area) });
                        self.pictures.len() - 1
                    }
                    Err(e) => {
                        tracing::warn!("overlay: create_buffer failed: {e}");
                        return false;
                    }
                }
            }
            // compositor hasn't released any of our buffers yet -- drop
            // this frame rather than growing the pool further.
            None => return false,
        };
        // the others miss this change until it's their turn
        for (i, picture) in self.pictures.iter_mut().enumerate() {
            if i != index {
                picture.stale = Some(picture.stale.map_or(changed, |stale| stale.union(&changed)));
            }
        }
        let Picture { buffer, stale } = &mut self.pictures[index];
        let copied = stale.map_or(changed, |stale| stale.union(&changed));
        let Some(canvas) = buffer.canvas(&mut self.state.pool) else {
            return false;
        };
        copy(pixmap, canvas, &area, &copied);
        *stale = None;

        if moved {
            let (left, top) = screen.logical(area.left, area.top);
            let (right, bottom) = screen.logical(area.right, area.bottom);
            shown.picture_at.set_position(left as i32, top as i32);
            if let Some(view) = &shown.picture_view {
                view.set_destination((right - left) as i32, (bottom - top) as i32);
            }
            shown.area = Some(area);
        }
        shown.picture.damage_buffer(
            (changed.left - area.left) as i32,
            (changed.top - area.top) as i32,
            changed.width() as i32,
            changed.height() as i32,
        );
        if let Err(e) = buffer.attach_to(&shown.picture) {
            tracing::warn!("overlay: buffer attach failed: {e}");
            return false;
        }
        // the subsurface's commit waits for its parent's
        shown.picture.commit();
        shown.layer.commit();
        let _ = self.conn.flush();
        true
    }

    /// cover the monitor with a transparent pixel, or as many as it has
    /// where nothing can stretch one
    fn cover(&mut self, screen: &Screen) {
        let Some(shown) = self.shown.as_mut() else { return };
        let size = (screen.width, screen.height);
        if shown.covers == Some(size) {
            return;
        }
        let (width, height) = if shown.layer_view.is_some() { (1, 1) } else { size };
        let created = self.state.pool.create_buffer(
            width as i32,
            height as i32,
            width as i32 * 4,
            wl_shm::Format::Argb8888,
        );
        let (buffer, canvas) = match created {
            Ok(created) => created,
            Err(e) => {
                tracing::warn!("overlay: create_buffer failed: {e}");
                return;
            }
        };
        canvas.fill(0);
        let surface = shown.layer.wl_surface();
        if let Some(view) = &shown.layer_view {
            view.set_destination(size.0 as i32, size.1 as i32);
        }
        surface.damage_buffer(0, 0, width as i32, height as i32);
        if let Err(e) = buffer.attach_to(surface) {
            tracing::warn!("overlay: buffer attach failed: {e}");
            return;
        }
        shown.blank = Some(buffer);
        shown.covers = Some(size);
    }

    /// true while a layer surface is mapped
    pub fn is_shown(&self) -> bool {
        self.shown.is_some()
    }

    /// true once the connection has died (protocol error, compositor
    /// hangup) or the layer surface was closed by the compositor.
    pub fn is_closed(&self) -> bool {
        self.state.closed
    }

    /// hide the overlay by destroying the layer surface. Unmapping it with
    /// a null buffer instead resets its state on KWin, and a surface kept
    /// around would stay on the monitor it was created on.
    pub fn hide(&mut self) {
        if self.shown.is_some() {
            self.destroy_layer();
        }
    }
}

/// copy `part` of the canvas into a buffer that holds `area` of it
fn copy(pixmap: &tiny_skia::Pixmap, buffer: &mut [u8], area: &Area, part: &Area) {
    let bytes = part.width() as usize * 4;
    for y in part.top..part.bottom {
        let from = (y as usize * pixmap.width() as usize + part.left as usize) * 4;
        let to = ((y - area.top) as usize * area.width() as usize
            + (part.left - area.left) as usize)
            * 4;
        let src = &pixmap.data()[from..from + bytes];
        let dst = &mut buffer[to..to + bytes];
        // tiny-skia stores premultiplied RGBA8 (R,G,B,A byte order);
        // wl_shm Argb8888 wants premultiplied little-endian 0xAARRGGBB, i.e.
        // byte order B,G,R,A.
        for (dst, src) in dst.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
            dst[0] = src[2];
            dst[1] = src[1];
            dst[2] = src[0];
            dst[3] = src[3];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_lands_at_its_place_in_the_buffer() {
        let mut pixmap = tiny_skia::Pixmap::new(10, 8).unwrap();
        pixmap.data_mut()[(5 * 10 + 6) * 4..][..4].copy_from_slice(&[1, 2, 3, 4]);
        let area = Area { left: 4, top: 4, right: 10, bottom: 8 };
        let mut buffer = vec![9; 6 * 4 * 4];
        copy(&pixmap, &mut buffer, &area, &Area { left: 6, top: 5, right: 8, bottom: 6 });
        let at = (6 + 2) * 4;
        assert_eq!(buffer[at..at + 4], [3, 2, 1, 4]);
        assert_eq!(buffer[at + 4..at + 8], [0; 4]);
        // the rest of the buffer isn't touched
        assert!(buffer[..at].iter().chain(&buffer[at + 8..]).all(|byte| *byte == 9));
    }
}
