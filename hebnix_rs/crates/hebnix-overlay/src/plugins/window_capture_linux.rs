//! Per-plugin capture of a window the user picks.
//!
//! linux-port: Wayland apps can't list or read other windows, so this asks the
//! desktop's screen sharing portal. `windows()` has one entry, and starting it
//! opens the desktop's own picker, which is also the user's consent. Frames
//! arrive over PipeWire. Everything runs on the capture's own thread, so an
//! open picker never holds up Hebnix.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::os::fd::{FromRawFd, OwnedFd};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use gio::prelude::*;
use glib::variant::ObjectPath;
use glib::{Variant, VariantDict};
use hebnix_sdk::process::KeepPainting;
use pipewire as pw;
use pw::spa;
use pw::stream::{StreamFlags, StreamState};

const MAX_CAPTURE_FPS: u32 = 30;
const MAX_CAPTURES_PER_PLUGIN: usize = 4;
/// The only window id there is: whatever the user picks in the desktop's picker.
const PICKER: &str = "portal";
/// How long a stream that did send frames may stay paused before it counts as lost.
const PAUSED_IS_LOST: Duration = Duration::from_secs(3);

static NEXT_FRAME_SERIAL: AtomicU64 = AtomicU64::new(1);
static NEXT_CAPTURE_HANDLE: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug)]
pub struct WindowInfo {
    pub id: String,
    pub title: String,
    pub process: String,
}

/// A top-down, tightly packed, opaque BGRA frame.
#[derive(Debug)]
pub struct CapturedFrame {
    pub serial: u64,
    pub width: u32,
    pub height: u32,
    /// Frame pixels per window pixel. Always 1 here: frames keep the window's size.
    pub scale: f32,
    pub pixels: Vec<u8>,
}

struct WorkerShared {
    stop: AtomicBool,
    latest: Mutex<Option<Arc<CapturedFrame>>>,
}

impl WorkerShared {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    fn set(&self, frame: Option<CapturedFrame>) {
        if let Ok(mut latest) = self.latest.lock() {
            *latest = frame.map(Arc::new);
        }
    }
}

/// A capture's frames, for reading on another thread.
#[derive(Clone)]
pub struct CaptureFeed(Arc<WorkerShared>);

impl CaptureFeed {
    /// The newest frame, None before the first one and once the capture ended.
    pub fn latest(&self) -> Option<Arc<CapturedFrame>> {
        if self.0.stopped() {
            return None;
        }
        self.0.latest.lock().ok()?.clone()
    }
}

struct CaptureSession {
    shared: Arc<WorkerShared>,
    worker: Option<JoinHandle<()>>,
}

impl CaptureSession {
    fn stop(mut self) {
        self.shared.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// Owned by one HostCtx. Dropping the plugin drops this registry and joins all
/// capture workers, even if the plugin forgot to stop them in on_unload.
#[derive(Default)]
pub struct WindowCaptureRegistry {
    sessions: RefCell<HashMap<u64, CaptureSession>>,
}

impl WindowCaptureRegistry {
    pub fn windows(&self) -> Vec<WindowInfo> {
        vec![WindowInfo {
            id: PICKER.to_owned(),
            title: "Choose a window (your desktop asks which)".to_owned(),
            process: String::new(),
        }]
    }

    pub fn start(&self, window_id: &str, fps: u32, cursor: bool, _plugin_name: &str) -> Option<u64> {
        let mut sessions = self.sessions.borrow_mut();
        // a cancelled picker or a closed window leaves a finished worker behind
        sessions.retain(|_, session| session.worker.as_ref().is_some_and(|worker| !worker.is_finished()));
        if window_id != PICKER || sessions.len() >= MAX_CAPTURES_PER_PLUGIN {
            return None;
        }
        let handle = NEXT_CAPTURE_HANDLE.fetch_add(1, Ordering::Relaxed);
        let shared = Arc::new(WorkerShared {
            stop: AtomicBool::new(false),
            latest: Mutex::new(None),
        });
        let worker_shared = Arc::clone(&shared);
        let rate = fps.clamp(1, MAX_CAPTURE_FPS);
        let worker = std::thread::Builder::new()
            .name(format!("window-capture-{handle}"))
            .spawn(move || {
                capture_loop(rate, cursor, &worker_shared);
                worker_shared.set(None);
            })
            .ok()?;
        sessions.insert(handle, CaptureSession { shared, worker: Some(worker) });
        Some(handle)
    }

    pub fn frame(&self, handle: u64) -> Option<Arc<CapturedFrame>> {
        self.feed(handle)?.latest()
    }

    pub fn feed(&self, handle: u64) -> Option<CaptureFeed> {
        Some(CaptureFeed(Arc::clone(&self.sessions.borrow().get(&handle)?.shared)))
    }

    /// False once the picker was cancelled, the window closed or the capture was stopped.
    pub fn active(&self, handle: u64) -> bool {
        self.sessions
            .borrow()
            .get(&handle)
            .and_then(|session| session.worker.as_ref())
            .is_some_and(|worker| !worker.is_finished())
    }

    pub fn stop(&self, handle: u64) -> bool {
        let session = self.sessions.borrow_mut().remove(&handle);
        if let Some(session) = session {
            session.stop();
            true
        } else {
            false
        }
    }
}

impl Drop for WindowCaptureRegistry {
    fn drop(&mut self) {
        for (_, session) in self.sessions.get_mut().drain() {
            session.stop();
        }
    }
}

fn capture_loop(fps: u32, cursor: bool, shared: &Arc<WorkerShared>) {
    let context = glib::MainContext::new();
    let _ = context.with_thread_default(|| {
        let mut token: Option<String> = None;
        while !shared.stopped() {
            // with a token the portal hands back the same window without asking
            let Some(share) = Share::open(&context, cursor, token.take(), shared) else { break };
            token = share.token.clone();
            let started = Instant::now();
            match stream(&share, fps, shared) {
                Ok(true) => break,
                // Some compositors end the stream when the window changes size
                Ok(false) if token.is_some() => {
                    // don't spin on a window that can't be shared any more
                    while !shared.stopped() && started.elapsed() < Duration::from_secs(2) {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                }
                Ok(false) => break,
                Err(error) => {
                    tracing::warn!("window capture: PipeWire: {error:?}");
                    break;
                }
            }
        }
    });
}

// ---- the desktop's picker ----

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const SCREENCAST: &str = "org.freedesktop.portal.ScreenCast";
const CALL_TIMEOUT_MS: i32 = 5000;

/// One shared window. Sharing ends when this drops.
struct Share {
    bus: gio::DBusConnection,
    session: String,
    node: u32,
    remote: Cell<Option<OwnedFd>>,
    /// Shares the same window again without the picker, if the user allowed that.
    token: Option<String>,
}

impl Drop for Share {
    fn drop(&mut self) {
        close(&self.bus, &self.session, "org.freedesktop.portal.Session");
    }
}

/// Closes a portal session, or a request the user has not answered yet.
fn close(bus: &gio::DBusConnection, path: &str, interface: &str) {
    let _ = bus.call_sync(
        Some(PORTAL),
        path,
        interface,
        "Close",
        None,
        None,
        gio::DBusCallFlags::NONE,
        CALL_TIMEOUT_MS,
        None::<&gio::Cancellable>,
    );
}

fn unique_token() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!("hebnix{}_{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed))
}

/// Calls a portal method and waits for the answer to its request, which for
/// `Start` is the user picking a window. None when they cancel or the plugin stops.
fn ask(
    context: &glib::MainContext,
    bus: &gio::DBusConnection,
    method: &str,
    mut args: Vec<Variant>,
    options: &VariantDict,
    shared: &WorkerShared,
) -> Option<VariantDict> {
    let token = unique_token();
    options.insert_value("handle_token", &token.to_variant());
    args.push(options.end());
    let sender = bus.unique_name()?.trim_start_matches(':').replace('.', "_");
    let request = format!("{PORTAL_PATH}/request/{sender}/{token}");

    let answer: Rc<RefCell<Option<Variant>>> = Rc::default();
    let answered = Rc::clone(&answer);
    let subscription = bus.signal_subscribe(
        Some(PORTAL),
        Some("org.freedesktop.portal.Request"),
        Some("Response"),
        Some(&request),
        None,
        gio::DBusSignalFlags::NONE,
        move |_, _, _, _, _, params| *answered.borrow_mut() = Some(params.clone()),
    );
    let called = bus.call_sync(
        Some(PORTAL),
        PORTAL_PATH,
        SCREENCAST,
        method,
        Some(&Variant::tuple_from_iter(args)),
        None,
        gio::DBusCallFlags::NONE,
        CALL_TIMEOUT_MS,
        None::<&gio::Cancellable>,
    );
    match called {
        Ok(_) => {
            while answer.borrow().is_none() && !shared.stopped() {
                if !context.iteration(false) {
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
            if answer.borrow().is_none() {
                close(bus, &request, "org.freedesktop.portal.Request");
            }
        }
        Err(error) => tracing::warn!("window capture: the desktop portal refused {method}: {error}"),
    }
    bus.signal_unsubscribe(subscription);

    let answer = answer.borrow_mut().take()?;
    // 0 is success, 1 is cancelled by the user, 2 is anything else
    (answer.child_value(0).get::<u32>() == Some(0)).then(|| VariantDict::new(Some(&answer.child_value(1))))
}

impl Share {
    fn open(
        context: &glib::MainContext,
        cursor: bool,
        token: Option<String>,
        shared: &WorkerShared,
    ) -> Option<Self> {
        let bus = gio::bus_get_sync(gio::BusType::Session, None::<&gio::Cancellable>)
            .map_err(|error| tracing::warn!("window capture: no session bus: {error}"))
            .ok()?;

        let options = VariantDict::new(None);
        options.insert_value("session_handle_token", &unique_token().to_variant());
        let session = ask(context, &bus, "CreateSession", Vec::new(), &options, shared)?
            .lookup_value("session_handle", None)?
            .str()?
            .to_owned();
        let path = ObjectPath::try_from(session.clone()).ok()?.to_variant();
        // from here on, dropping `share` closes the session
        let mut share = Self { bus, session, node: 0, remote: Cell::new(None), token: None };

        let options = VariantDict::new(None);
        options.insert_value("types", &2u32.to_variant()); // windows
        options.insert_value("cursor_mode", &(if cursor { 2u32 } else { 1u32 }).to_variant());
        options.insert_value("persist_mode", &2u32.to_variant());
        if let Some(token) = token {
            options.insert_value("restore_token", &token.to_variant());
        }
        ask(context, &share.bus, "SelectSources", vec![path.clone()], &options, shared)?;

        let result = ask(
            context,
            &share.bus,
            "Start",
            vec![path.clone(), "".to_variant()],
            &VariantDict::new(None),
            shared,
        )?;
        share.node = result
            .lookup_value("streams", None)?
            .try_child_value(0)?
            .try_child_value(0)?
            .get::<u32>()?;
        share.token = result
            .lookup_value("restore_token", None)
            .and_then(|token| token.str().map(str::to_owned));

        let (_, fds) = share
            .bus
            .call_with_unix_fd_list_sync(
                Some(PORTAL),
                PORTAL_PATH,
                SCREENCAST,
                "OpenPipeWireRemote",
                Some(&Variant::tuple_from_iter([path, VariantDict::new(None).end()])),
                None,
                gio::DBusCallFlags::NONE,
                CALL_TIMEOUT_MS,
                None::<&gio::UnixFDList>,
                None::<&gio::Cancellable>,
            )
            .map_err(|error| tracing::warn!("window capture: no PipeWire connection: {error}"))
            .ok()?;
        let fd = fds.get(0).ok()?;
        // SAFETY: UnixFDList::get returns a duplicate that is ours to close
        share.remote.set(Some(unsafe { OwnedFd::from_raw_fd(fd) }));
        Some(share)
    }
}

// ---- the frames ----

struct Reader {
    format: spa::param::video::VideoInfoRaw,
    shared: Arc<WorkerShared>,
    interval: Duration,
    due: Instant,
    /// the size of the newest frame
    size: Rc<Cell<(u32, u32)>>,
}

impl Reader {
    fn read(&mut self, buffer: &mut pw::buffer::Buffer<'_>) {
        let now = Instant::now();
        if now < self.due {
            return;
        }
        let (width, height) = (self.format.size().width, self.format.size().height);
        let format = self.format.format();
        let Some(data) = buffer.datas_mut().first_mut() else { return };
        let (offset, stride, used) = {
            let chunk = data.chunk();
            (chunk.offset() as usize, chunk.stride(), chunk.size())
        };
        // an empty chunk only carries metadata, such as a moved cursor
        if used == 0 || width == 0 || height == 0 {
            return;
        }
        let row = width as usize * 4;
        let stride = usize::try_from(stride).ok().filter(|stride| *stride >= row).unwrap_or(row);
        let Some(bytes) = data.data().and_then(|bytes| bytes.get(offset..)) else { return };
        if bytes.len() < stride * (height as usize - 1) + row {
            return;
        }
        let red_first = format == spa::param::video::VideoFormat::RGBx || format == spa::param::video::VideoFormat::RGBA;
        let mut pixels = Vec::with_capacity(row * height as usize);
        for line in bytes.chunks(stride).take(height as usize) {
            pixels.extend_from_slice(&line[..row]);
        }
        for pixel in pixels.chunks_exact_mut(4) {
            if red_first {
                pixel.swap(0, 2);
            }
            pixel[3] = 255;
        }
        // a little early is fine, or a 30 fps window would lose every other frame
        self.due = now + self.interval.mul_f32(0.8);
        self.size.set((width, height));
        self.shared.set(Some(CapturedFrame {
            serial: NEXT_FRAME_SERIAL.fetch_add(1, Ordering::Relaxed),
            width,
            height,
            scale: 1.0,
            pixels,
        }));
    }
}

/// Reads frames until the plugin stops the capture (true) or the stream ends (false).
fn stream(share: &Share, fps: u32, shared: &Arc<WorkerShared>) -> Result<bool, pw::Error> {
    let Some(remote) = share.remote.take() else { return Ok(false) };
    pw::init();
    let main_loop = pw::main_loop::MainLoopRc::new(None)?;
    let context = pw::context::ContextRc::new(&main_loop, None)?;
    let core = context.connect_fd_rc(remote, None)?;
    let stream = pw::stream::StreamBox::new(
        &core,
        "hebnix-window-capture",
        pw::properties::properties! {
            *pw::keys::MEDIA_TYPE => "Video",
            *pw::keys::MEDIA_CATEGORY => "Capture",
            *pw::keys::MEDIA_ROLE => "Screen",
        },
    )?;

    let lost = Rc::new(Cell::new(false));
    let paused: Rc<Cell<Option<Instant>>> = Rc::default();
    let size = Rc::new(Cell::new((0, 0)));
    let reader = Reader {
        format: Default::default(),
        shared: Arc::clone(shared),
        interval: Duration::from_secs_f64(1.0 / f64::from(fps)),
        due: Instant::now(),
        size: Rc::clone(&size),
    };
    let (state_lost, state_paused) = (Rc::clone(&lost), Rc::clone(&paused));
    let _listener = stream
        .add_local_listener_with_user_data(reader)
        .state_changed(move |_, _, old, new| match new {
            StreamState::Error(error) => {
                tracing::warn!("window capture: the stream failed: {error}");
                state_lost.set(true);
            }
            StreamState::Unconnected => state_lost.set(true),
            StreamState::Paused if matches!(old, StreamState::Streaming) => state_paused.set(Some(Instant::now())),
            StreamState::Streaming => state_paused.set(None),
            _ => {}
        })
        .param_changed(|_, reader, id, param| {
            let Some(param) = param.filter(|_| id == spa::param::ParamType::Format.as_raw()) else { return };
            if let Err(error) = reader.format.parse(param) {
                tracing::warn!("window capture: unknown video format: {error:?}");
            }
        })
        .process(|stream, reader| {
            // only the newest matters; the others go back as they are replaced
            let mut newest = None;
            while let Some(buffer) = stream.dequeue_buffer() {
                newest = Some(buffer);
            }
            if let Some(mut buffer) = newest {
                reader.read(&mut buffer);
            }
        })
        .register()?;

    let format = formats(fps);
    let mut params: Vec<&spa::pod::Pod> = spa::pod::Pod::from_bytes(&format).into_iter().collect();
    stream.connect(
        spa::utils::Direction::Input,
        Some(share.node),
        StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS,
        &mut params,
    )?;

    // Without this Hyprland stops a window painting while the game covers it
    let mut painting: Option<KeepPainting> = None;
    let mut painting_size = (0, 0);
    loop {
        if shared.stopped() {
            return Ok(true);
        }
        if lost.get() || paused.get().is_some_and(|since| since.elapsed() > PAUSED_IS_LOST) {
            return Ok(false);
        }
        main_loop
            .loop_()
            .iterate(pw::loop_::Timeout::Finite(Duration::from_millis(100)));
        if size.get() != painting_size {
            painting_size = size.get();
            // the size tells which window it is, so only look the first time
            if painting.is_none() {
                painting = hebnix_sdk::process::keep_painting(painting_size.0, painting_size.1, fps);
            }
        }
    }
}

/// The formats we can read, as a serialized EnumFormat. It names no buffer
/// modifier, so the compositor sends plain shared memory.
fn formats(fps: u32) -> Vec<u8> {
    use spa::param::format::{FormatProperties, MediaSubtype, MediaType};
    use spa::param::video::VideoFormat;
    use spa::utils::{Fraction, Rectangle};
    let object = spa::pod::object!(
        spa::utils::SpaTypes::ObjectParamFormat,
        spa::param::ParamType::EnumFormat,
        spa::pod::property!(FormatProperties::MediaType, Id, MediaType::Video),
        spa::pod::property!(FormatProperties::MediaSubtype, Id, MediaSubtype::Raw),
        spa::pod::property!(
            FormatProperties::VideoFormat,
            Choice,
            Enum,
            Id,
            VideoFormat::BGRx,
            VideoFormat::BGRx,
            VideoFormat::BGRA,
            VideoFormat::RGBx,
            VideoFormat::RGBA,
        ),
        spa::pod::property!(
            FormatProperties::VideoSize,
            Choice,
            Range,
            Rectangle,
            Rectangle { width: 1280, height: 720 },
            Rectangle { width: 1, height: 1 },
            Rectangle { width: 8192, height: 8192 }
        ),
        spa::pod::property!(
            FormatProperties::VideoFramerate,
            Choice,
            Range,
            Fraction,
            Fraction { num: fps, denom: 1 },
            Fraction { num: 0, denom: 1 },
            Fraction { num: fps, denom: 1 }
        ),
    );
    spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &spa::pod::Value::Object(object),
    )
    .map(|(cursor, _)| cursor.into_inner())
    .unwrap_or_default()
}
