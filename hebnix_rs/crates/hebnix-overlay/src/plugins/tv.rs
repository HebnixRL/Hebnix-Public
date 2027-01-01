//! `hebnix.tv`: a plugin's picture on the screens outside the stadium.
//!
//! The Stadium TV patch makes the game fetch pictures from this PC: `/screen.png`
//! when a map loads, then `/frame.jpg` over and over, each as soon as the one before
//! it is up. This serves them, drawn from an image or a window capture, and so sets
//! the frame rate by when it answers.
//!
//! A web page in the captured window can take part through a user script: it gets
//! the plugin's `hebnix.tv.send` texts from `/page/messages` and answers with
//! `/page/send`, which reaches the plugin as `on_ws_message("tv", text)`.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use crossbeam_channel::Sender;
use image::RgbImage;
use image::imageops::{self, FilterType};

use crate::messages::AppMsg;
use crate::patcher::stadium_tv::PORT;
use crate::plugins::window_capture::{CaptureFeed, CapturedFrame};

/// Small, because the game keeps every picture in memory until it next cleans up.
const SIZE: (u32, u32) = (512, 256);
const FPS: u32 = 30;
/// An unchanged picture is sent again after this long, so the game doesn't think we are gone.
const RESEND: Duration = Duration::from_secs(1);
const MAX_CONNECTIONS: usize = 32;
/// The page asks again at least this often, so it counts as gone after a bit longer.
const PAGE_WAIT: Duration = Duration::from_secs(20);
const PAGE_GONE: Duration = Duration::from_secs(40);
const MAX_PAGE_TEXT: usize = 4096;

/// How a part of the source fits the place it gets on the screen.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Fit {
    /// pulled to fill it
    Stretch,
    /// pulled to at most twice its shape, over a blurred copy
    Half,
    /// its own shape, over a blurred copy
    Whole,
    /// fills it, and what doesn't fit is cut off
    Crop,
}

impl Fit {
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "stretch" => Self::Stretch,
            "half" => Self::Half,
            "whole" => Self::Whole,
            "crop" => Self::Crop,
            _ => return None,
        })
    }
}

/// `left, top, width, height`. `from` is in page pixels when the show has a `page`, else in
/// shares (0 to 1) of the source. `to` is always in shares of the screen.
#[derive(Clone, PartialEq, Debug)]
pub struct Area {
    pub from: [f32; 4],
    pub to: [f32; 4],
    pub fit: Fit,
}

#[derive(Clone)]
pub enum Source {
    Image(Arc<RgbImage>),
    /// the capture's handle and its frames
    Window(u64, CaptureFeed),
}

#[derive(Clone)]
pub struct Show {
    pub source: Source,
    pub areas: Vec<Area>,
    /// Screen pixels per page pixel: `from` is about a web page somewhere in the window.
    pub page: Option<f32>,
}

#[derive(Default)]
struct State {
    /// the plugin the screens belong to
    owner: Option<(String, Sender<AppMsg>)>,
    show: Option<Show>,
    /// counts the calls that changed `show`
    version: u64,
    /// send one black picture, or the last one would stay up
    blank: bool,
    script: Option<Arc<Vec<u8>>>,
    /// texts for the page: how many there have been, and the newest few
    sent: u64,
    texts: VecDeque<String>,
    page_heard: Option<Instant>,
    page_found: bool,
    game_asked: Option<Instant>,
    /// pictures since `counted`, and the rate before that
    frames: u32,
    counted: Option<Instant>,
    fps: f32,
}

fn state() -> MutexGuard<'static, State> {
    static STATE: OnceLock<Mutex<State>> = OnceLock::new();
    STATE.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// signalled when there is a new text for the page
static SENT: Condvar = Condvar::new();

pub struct Status {
    /// this plugin has the screens
    pub showing: bool,
    /// the game asked for a picture in the last seconds
    pub game: bool,
    pub fps: f32,
    /// the page's script is listening
    pub page: bool,
    /// the page was located in the window
    pub page_found: bool,
}

/// Puts `show` on the screens, taking them over from any other plugin.
pub fn show(slug: &str, tx: &Sender<AppMsg>, show: Show) -> Result<(), String> {
    start()?;
    let mut state = state();
    claim(&mut state, slug, tx);
    state.show = Some(show);
    state.version += 1;
    state.blank = false;
    Ok(())
}

fn claim(state: &mut State, slug: &str, tx: &Sender<AppMsg>) {
    if state.owner.as_ref().is_some_and(|(owner, _)| owner == slug) {
        return;
    }
    // the last plugin's page and script are not this one's
    state.owner = Some((slug.to_owned(), tx.clone()));
    state.show = None;
    state.script = None;
    state.texts.clear();
    state.page_heard = None;
    state.page_found = false;
}

/// Takes the plugin's picture off, if it has the screens. Its page stays connected.
pub fn off(slug: &str) {
    let mut state = state();
    if state.show.is_some() && state.owner.as_ref().is_some_and(|(owner, _)| owner == slug) {
        state.blank = true;
        state.show = None;
        state.version += 1;
        state.page_found = false;
    }
}

/// `off`, and forgets the plugin: it is being unloaded.
pub fn release(slug: &str) {
    off(slug);
    let mut state = state();
    if state.owner.as_ref().is_some_and(|(owner, _)| owner == slug) {
        state.owner = None;
        state.script = None;
    }
}

/// Serves a user script for the browser and returns its address.
pub fn serve_script(slug: &str, tx: &Sender<AppMsg>, script: Vec<u8>) -> Result<String, String> {
    start()?;
    let mut state = state();
    claim(&mut state, slug, tx);
    state.script = Some(Arc::new(script));
    Ok(format!("http://127.0.0.1:{PORT}/script.user.js"))
}

/// Sends a text to the page. False when no page is listening.
pub fn send(slug: &str, text: String) -> bool {
    let mut state = state();
    if state.owner.as_ref().is_none_or(|(owner, _)| owner != slug) {
        return false;
    }
    state.sent += 1;
    state.texts.push_back(text);
    if state.texts.len() > 10 {
        state.texts.pop_front();
    }
    SENT.notify_all();
    recent(state.page_heard, PAGE_GONE)
}

pub fn status(slug: &str) -> Status {
    let state = state();
    let ours = state.owner.as_ref().is_some_and(|(owner, _)| owner == slug);
    let game = ours && recent(state.game_asked, Duration::from_secs(3));
    Status {
        showing: ours && state.show.is_some(),
        game,
        fps: if game { state.fps } else { 0.0 },
        page: ours && recent(state.page_heard, PAGE_GONE),
        page_found: ours && state.page_found,
    }
}

fn recent(at: Option<Instant>, within: Duration) -> bool {
    at.is_some_and(|at| at.elapsed() < within)
}

// ---- the picture ----

#[derive(Default)]
struct Render {
    finder: PageFinder,
    /// the last picture sent: the show's version and the frame's serial
    shown: Option<(u64, u64)>,
    due: Option<Instant>,
}

fn render() -> MutexGuard<'static, Render> {
    static RENDER: OnceLock<Mutex<Render>> = OnceLock::new();
    RENDER.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// Waits for a picture the game has not had yet, at most `FPS` a second. None while the
/// screens are off.
fn next_frame() -> Option<Vec<u8>> {
    let mut render = render();
    let now = Instant::now();
    if let Some(due) = render.due {
        std::thread::sleep(due.saturating_duration_since(now).min(RESEND));
    }
    let asked = Instant::now();
    loop {
        let (show, version) = {
            let mut state = state();
            state.game_asked = Some(Instant::now());
            let Some(show) = state.show.clone() else {
                render.shown = None;
                let blank = std::mem::take(&mut state.blank);
                return blank.then(|| jpeg(&RgbImage::new(SIZE.0, SIZE.1))).flatten();
            };
            (show, state.version)
        };
        let frame = show.source.frame();
        let serial = frame.as_ref().map_or(0, |frame| frame.serial);
        if render.shown == Some((version, serial)) && asked.elapsed() < RESEND {
            std::thread::sleep(Duration::from_millis(4));
            continue;
        }
        // drawn again even when nothing changed: the finder needs a few looks at a still window
        let picture = jpeg(&draw(&show, frame.as_deref(), &mut render.finder))?;
        render.shown = Some((version, serial));
        let now = Instant::now();
        let step = Duration::from_secs(1) / FPS;
        render.due = Some(render.due.map_or(now, |due| (due + step).max(now)));
        count(render.finder.origin.is_some(), now);
        return Some(picture);
    }
}

fn count(page_found: bool, now: Instant) {
    let mut state = state();
    state.page_found = page_found;
    state.frames += 1;
    let since = *state.counted.get_or_insert(now);
    let elapsed = now.duration_since(since).as_secs_f32();
    if elapsed >= 2.0 {
        state.fps = state.frames as f32 / elapsed;
        state.frames = 0;
        state.counted = Some(now);
    }
}

/// The picture as it is now, for when a map loads.
fn still() -> Option<Vec<u8>> {
    let show = state().show.clone()?;
    let frame = show.source.frame();
    let picture = draw(&show, frame.as_deref(), &mut render().finder);
    let mut out = Vec::new();
    picture
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .ok()?;
    Some(out)
}

fn jpeg(picture: &RgbImage) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85)
        .encode(picture, picture.width(), picture.height(), image::ExtendedColorType::Rgb8)
        .ok()?;
    Some(out)
}

impl Source {
    fn frame(&self) -> Option<Arc<CapturedFrame>> {
        match self {
            Self::Image(_) => None,
            Self::Window(_, feed) => feed.latest(),
        }
    }
}

/// What to copy from: an image, or a window's BGRA frame.
enum Pixels<'a> {
    Image(&'a RgbImage),
    Frame(&'a CapturedFrame),
}

impl Pixels<'_> {
    fn size(&self) -> (u32, u32) {
        match self {
            Self::Image(image) => image.dimensions(),
            Self::Frame(frame) => (frame.width, frame.height),
        }
    }

    /// The box must lie inside `size`.
    fn cut(&self, x: u32, y: u32, w: u32, h: u32) -> RgbImage {
        match self {
            Self::Image(image) => imageops::crop_imm(*image, x, y, w, h).to_image(),
            Self::Frame(frame) => {
                let mut out = Vec::with_capacity((w * h * 3) as usize);
                let row = frame.width as usize * 4;
                for line in frame.pixels.chunks_exact(row).skip(y as usize).take(h as usize) {
                    for p in line[x as usize * 4..(x + w) as usize * 4].chunks_exact(4) {
                        out.extend_from_slice(&[p[2], p[1], p[0]]);
                    }
                }
                RgbImage::from_raw(w, h, out).unwrap_or_else(|| RgbImage::new(w, h))
            }
        }
    }
}

/// Black wherever there is nothing to show: no frame yet, or a page that was not found, since
/// showing the whole window then would put the user's tabs on the screens.
fn draw(show: &Show, frame: Option<&CapturedFrame>, finder: &mut PageFinder) -> RgbImage {
    let mut screen = RgbImage::new(SIZE.0, SIZE.1);
    let pixels = match (&show.source, frame) {
        (Source::Image(image), _) => Pixels::Image(image),
        (Source::Window(..), Some(frame)) => Pixels::Frame(frame),
        (Source::Window(..), None) => return screen,
    };
    // how `from` becomes pixels of the source: the start, then the size of one unit
    let ((x0, y0), (ux, uy)) = match (show.page, &show.source, frame) {
        (Some(ratio), Source::Window(handle, _), Some(frame)) => {
            let unit = ratio * frame.scale;
            if let Some(area) = show.areas.first() {
                finder.look(*handle, frame, area.from.map(|v| (v * unit).round() as i32));
            }
            let Some((x, y)) = finder.origin else { return screen };
            ((x as f32, y as f32), (unit, unit))
        }
        _ => {
            let (w, h) = pixels.size();
            ((0.0, 0.0), (w as f32, h as f32))
        }
    };
    for (i, area) in show.areas.iter().enumerate() {
        let [left, top, width, height] = area.from;
        // the first area's edges are what locates the page: keep slivers of the page out
        let trim = if show.page.is_some() && i == 0 { 2.0 } else { 0.0 };
        let from = [
            x0 + left * ux + trim,
            y0 + top * uy + trim,
            x0 + (left + width) * ux - trim,
            y0 + (top + height) * uy - trim,
        ];
        place(&mut screen, &pixels, from, area.to, area.fit);
    }
    screen
}

/// Copies the box `from` (left, top, right, bottom in pixels) to the place `to` on the screen.
fn place(screen: &mut RgbImage, pixels: &Pixels, from: [f32; 4], to: [f32; 4], fit: Fit) {
    let (sw, sh) = pixels.size();
    if sw == 0 || sh == 0 {
        return;
    }
    let mut x = (from[0].max(0.0).round() as u32).min(sw - 1);
    let mut y = (from[1].max(0.0).round() as u32).min(sh - 1);
    let mut bw = (from[2].max(0.0).round() as u32).min(sw).saturating_sub(x).max(1);
    let mut bh = (from[3].max(0.0).round() as u32).min(sh).saturating_sub(y).max(1);

    let (full_w, full_h) = screen.dimensions();
    let left = ((to[0].clamp(0.0, 1.0) * full_w as f32).round() as u32).min(full_w - 1);
    let top = ((to[1].clamp(0.0, 1.0) * full_h as f32).round() as u32).min(full_h - 1);
    let w = ((to[2].clamp(0.0, 1.0) * full_w as f32).round() as u32).clamp(1, full_w - left);
    let h = ((to[3].clamp(0.0, 1.0) * full_h as f32).round() as u32).clamp(1, full_h - top);

    let stretch = match fit {
        Fit::Stretch => f32::INFINITY,
        Fit::Half => 2.0,
        Fit::Whole => 1.0,
        Fit::Crop => {
            let shape = w as f32 / h as f32;
            let cw = ((bh as f32 * shape) as u32).clamp(1, bw);
            let ch = ((bw as f32 / shape) as u32).clamp(1, bh);
            x += (bw - cw) / 2;
            y += ((bh - ch) as f32 * 0.42) as u32; // faces sit above the middle
            (bw, bh) = (cw, ch);
            f32::INFINITY
        }
    };
    let scale = (w as f32 / bw as f32).min(h as f32 / bh as f32);
    let fitted = |full: u32, side: u32| ((side as f32 * scale * stretch).round().max(1.0)).min(full as f32) as u32;
    let (fw, fh) = (fitted(w, bw), fitted(h, bh));
    let picture = imageops::resize(&pixels.cut(x, y, bw, bh), fw, fh, FilterType::Triangle);
    if (fw, fh) != (w, h) {
        // a blurred, darkened copy fills the rest
        let fill = (w as f32 / fw as f32).max(h as f32 / fh as f32);
        let cw = ((w as f32 / fill) as u32).clamp(1, fw);
        let ch = ((h as f32 / fill) as u32).clamp(1, fh);
        let part = imageops::crop_imm(&picture, (fw - cw) / 2, (fh - ch) / 2, cw, ch).to_image();
        let mut back = imageops::blur(&imageops::resize(&part, 32, 16, FilterType::Triangle), 1.5);
        for value in back.iter_mut() {
            *value = (f32::from(*value) * 0.55) as u8;
        }
        let back = imageops::resize(&back, w, h, FilterType::CatmullRom);
        imageops::replace(screen, &back, i64::from(left), i64::from(top));
    }
    imageops::replace(
        screen,
        &picture,
        i64::from(left + (w - fw) / 2),
        i64::from(top + (h - fh) / 2),
    );
}

/// Finds where the web page starts in the window. A page knows where its parts are on the page,
/// but not where the page itself is under the browser's bars, so this looks for two pairs of edges
/// as far apart as the first area is wide and high.
#[derive(Default)]
struct PageFinder {
    origin: Option<(u32, u32)>,
    /// the capture and window size this is about
    window: (u64, u32, u32),
    guesses: Vec<(u32, u32)>,
    looked: Option<Instant>,
}

impl PageFinder {
    const EVERY: Duration = Duration::from_millis(500);
    /// How much brighter or darker the area must be than the page beside it.
    const CLEAR: f32 = 5.0;
    /// How much of a level edge must show. Text and other lines don't reach this.
    const ACROSS: f32 = 0.85;

    /// `clip` is the area on the page in frame pixels: left, top, width, height.
    fn look(&mut self, handle: u64, frame: &CapturedFrame, clip: [i32; 4]) {
        let window = (handle, frame.width, frame.height);
        if self.window != window {
            *self = Self { window, ..Self::default() };
        }
        if self.looked.is_some_and(|at| at.elapsed() < Self::EVERY) {
            return;
        }
        self.looked = Some(Instant::now());
        let Some(guess) = Self::find(frame, clip) else { return };
        let near = |a: (u32, u32), b: (u32, u32), by| a.0.abs_diff(b.0).max(a.1.abs_diff(b.1)) <= by;
        // believed once three looks in a row agree
        self.guesses.retain(|other| near(*other, guess, 2));
        self.guesses.push(guess);
        if self.guesses.len() > 3 {
            self.guesses.remove(0);
        }
        if self.guesses.len() == 3 && self.origin.is_none_or(|origin| !near(origin, guess, 2)) {
            self.origin = Some(guess);
        }
    }

    fn find(frame: &CapturedFrame, clip: [i32; 4]) -> Option<(u32, u32)> {
        let [left, top, width, height] = clip.map(|v| usize::try_from(v).ok());
        let (left, top, width, height) = (left?, top?, width?, height?);
        let (w, h) = (frame.width as usize, frame.height as usize);
        if width == 0 || height == 0 || left + width >= w || top + height >= h {
            return None;
        }
        let grey: Vec<i32> = frame
            .pixels
            .chunks_exact(4)
            .map(|p| (i32::from(p[2]) * 299 + i32::from(p[1]) * 587 + i32::from(p[0]) * 114) / 1000)
            .collect();

        // upright edges, over the middle third of the window
        let rows = h / 3..(h * 2 / 3).max(h / 3 + 1);
        let mut upright = vec![0.0f32; w - 1];
        for y in rows.clone() {
            let line = &grey[y * w..(y + 1) * w];
            for (sum, pair) in upright.iter_mut().zip(line.windows(2)) {
                *sum += (pair[1] - pair[0]).abs() as f32;
            }
        }
        upright.iter_mut().for_each(|sum| *sum /= rows.len() as f32);
        let x = Self::best(&upright, left, width, Self::CLEAR)?;

        // level edges, over most of the clip's width: how much of the line has one, then how strong
        let columns = x + left + width / 8..(x + left + width * 7 / 8).max(x + left + width / 8 + 1);
        let count = columns.len() as f32;
        let level: Vec<f32> = (0..h - 1)
            .map(|y| {
                let (mut seen, mut sum) = (0u32, 0i32);
                for x in columns.clone() {
                    let step = (grey[(y + 1) * w + x] - grey[y * w + x]).abs();
                    seen += u32::from(step > 2);
                    sum += step;
                }
                seen as f32 / count + sum as f32 / count / 1000.0
            })
            .collect();
        let y = Self::best(&level, top, height, Self::ACROSS)?;
        Some((x as u32, y as u32))
    }

    /// Where the page must start for the area's two edges to be `first` and `first + length` in.
    /// `edges[i]` is the edge between pixels i and i + 1.
    fn best(edges: &[f32], first: usize, length: usize, enough: f32) -> Option<usize> {
        // sizes are rounded, so allow the next pixel, but prefer the exact one
        let edge = |i: usize| edges[i].max(edges.get(i + 1).map_or(0.0, |next| next * 0.95));
        let (start, clear) = (1..=edges.len().checked_sub(first + length)?)
            .map(|start| (start, edge(start + first - 1).min(edge(start + first + length - 1))))
            .fold((0, 0.0f32), |best, now| if now.1 > best.1 { now } else { best });
        (clear >= enough).then_some(start)
    }
}

// ---- the server ----

/// Starts serving, once per run. Tried again on the next call if the port was taken.
fn start() -> Result<(), String> {
    static STARTED: Mutex<bool> = Mutex::new(false);
    let mut started = STARTED.lock().unwrap_or_else(|e| e.into_inner());
    if *started {
        return Ok(());
    }
    let listener = TcpListener::bind(("127.0.0.1", PORT))
        .map_err(|error| format!("Port {PORT}, where the game looks for the picture, is taken by another program ({error})."))?;
    std::thread::Builder::new()
        .name("stadium-tv".into())
        .spawn(move || {
            static OPEN: AtomicUsize = AtomicUsize::new(0);
            for stream in listener.incoming().flatten() {
                if OPEN.fetch_add(1, Ordering::AcqRel) >= MAX_CONNECTIONS {
                    OPEN.fetch_sub(1, Ordering::AcqRel);
                    continue;
                }
                let served = std::thread::Builder::new().name("stadium-tv-client".into()).spawn(move || {
                    let _ = serve(stream);
                    OPEN.fetch_sub(1, Ordering::AcqRel);
                });
                if served.is_err() {
                    OPEN.fetch_sub(1, Ordering::AcqRel);
                }
            }
        })
        .map_err(|error| error.to_string())?;
    *started = true;
    Ok(())
}

#[derive(Default)]
struct Request {
    method: String,
    path: String,
    query: String,
    host: String,
    length: usize,
    keep_alive: bool,
    /// a web page asked, not the game
    browser: bool,
    /// Our own header. A website can't add it without asking us first, which we never allow.
    ours: bool,
}

fn read_request(reader: &mut BufReader<TcpStream>) -> std::io::Result<Option<Request>> {
    let mut head = reader.take(16 * 1024);
    let mut line = String::new();
    if head.read_line(&mut line)? == 0 {
        return Ok(None);
    }
    let mut parts = line.split_whitespace();
    let (method, target) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let mut request = Request {
        method: method.to_owned(),
        path: path.to_owned(),
        query: query.to_owned(),
        keep_alive: parts.next() == Some("HTTP/1.1"),
        ..Request::default()
    };
    loop {
        let mut header = String::new();
        if head.read_line(&mut header)? == 0 {
            return Ok(None);
        }
        if header.trim().is_empty() {
            return Ok(Some(request));
        }
        let Some((name, value)) = header.split_once(':') else { continue };
        let value = value.trim();
        match name.to_ascii_lowercase().as_str() {
            "host" => request.host = value.to_ascii_lowercase(),
            "content-length" => request.length = value.parse().unwrap_or(usize::MAX),
            "connection" if value.eq_ignore_ascii_case("close") => request.keep_alive = false,
            "connection" if value.eq_ignore_ascii_case("keep-alive") => request.keep_alive = true,
            "sec-fetch-mode" | "origin" => request.browser = true,
            "x-hebnix-tv" => request.ours = true,
            _ => {}
        }
    }
}

fn respond(stream: &mut TcpStream, request: &Request, status: &str, kind: &str, body: &[u8]) -> std::io::Result<()> {
    // in one write: a head on its own would wait for the other side to acknowledge it
    let mut out = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: {}\r\n\r\n",
        body.len(),
        if request.keep_alive { "keep-alive" } else { "close" },
    )
    .into_bytes();
    if request.method != "HEAD" {
        out.extend_from_slice(body);
    }
    stream.write_all(&out)
}

fn serve(mut stream: TcpStream) -> std::io::Result<()> {
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    stream.set_write_timeout(Some(Duration::from_secs(10)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    while let Some(mut request) = read_request(&mut reader)? {
        if request.length > MAX_PAGE_TEXT {
            request.keep_alive = false; // the body is still on its way
            return respond(&mut stream, &request, "413 Content Too Large", "text/plain", b"");
        }
        let mut body = vec![0; request.length];
        reader.read_exact(&mut body)?;
        answer(&mut stream, &request, &body)?;
        if !request.keep_alive {
            break;
        }
    }
    Ok(())
}

fn answer(stream: &mut TcpStream, request: &Request, body: &[u8]) -> std::io::Result<()> {
    // Only our own names, so another site can't reach this by rebinding DNS. Browsers always
    // name a host; the game may leave it or the port out.
    let host = request.host.split(':').next().unwrap_or("");
    let allowed = matches!(host, "" | "127.0.0.1" | "localhost")
        && match request.path.as_str() {
            // the picture is a window of the user's: for the game, not for websites
            "/frame.jpg" | "/screen.png" => !request.browser,
            "/page/messages" | "/page/send" => request.ours,
            _ => true,
        };
    if !allowed {
        return respond(stream, request, "403 Forbidden", "text/plain", b"");
    }
    match (request.method.as_str(), request.path.as_str()) {
        ("GET" | "HEAD", "/frame.jpg") => {
            if let Some(picture) = next_frame() {
                return respond(stream, request, "200 OK", "image/jpeg", &picture);
            }
        }
        ("GET" | "HEAD", "/screen.png") => {
            if let Some(picture) = still() {
                return respond(stream, request, "200 OK", "image/png", &picture);
            }
        }
        ("GET", "/script.user.js") => {
            let script = state().script.clone();
            if let Some(script) = script {
                return respond(stream, request, "200 OK", "text/javascript; charset=utf-8", &script);
            }
        }
        ("GET", "/page/messages") => {
            let seen = request
                .query
                .split('&')
                .find_map(|pair| pair.strip_prefix("since="))
                .and_then(|n| n.parse::<u64>().ok());
            let texts = messages(seen);
            return respond(stream, request, "200 OK", "application/json", texts.as_bytes());
        }
        ("POST", "/page/send") => {
            let mut state = state();
            state.page_heard = Some(Instant::now());
            if let Some((slug, tx)) = &state.owner {
                let _ = tx.send(AppMsg::PluginWsMessage {
                    slug: slug.clone(),
                    id: "tv".to_owned(),
                    data: String::from_utf8_lossy(body).into_owned(),
                });
            }
            drop(state);
            return respond(stream, request, "200 OK", "text/plain", b"");
        }
        _ => {}
    }
    respond(stream, request, "404 Not Found", "text/plain", b"")
}

/// Answers once there are more texts than the page has seen, or after `PAGE_WAIT`. A page that
/// has seen none yet (`seen` is None) only learns how many there have been.
fn messages(seen: Option<u64>) -> String {
    let mut state = state();
    state.page_heard = Some(Instant::now());
    if let Some(seen) = seen {
        state = SENT
            .wait_timeout_while(state, PAGE_WAIT, |state| state.sent == seen)
            .unwrap_or_else(|e| e.into_inner())
            .0;
        state.page_heard = Some(Instant::now());
    }
    serde_json::json!({ "count": state.sent, "latest": state.texts }).to_string()
}
