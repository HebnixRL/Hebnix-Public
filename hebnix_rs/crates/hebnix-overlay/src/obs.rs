//! plugin overlays for streaming: a page on localhost that OBS loads as a
//! Browser Source, so viewers see an overlay the streamer's own screen does not.
//!
//! the page holds what the game overlay holds: an iframe per HTML plugin and a
//! canvas per `hebnix.draw` plugin. updates reach it as server-sent events.
//! plugin files are served from `<plugin>.localhost`, so each plugin keeps its
//! own origin, as it does in the game overlay.

use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use serde_json::{Value, json};

use crate::plugins::layout::Layout;
use crate::plugins::window_capture::CapturedFrame;

pub const PORT: u16 = 47854;
pub const URL: &str = "http://127.0.0.1:47854/";

const PAGE: &str = include_str!("obs.html");
/// messages a slow browser source can fall behind by before it is dropped and
/// has to reconnect
const BACKLOG: usize = 64;

struct Image {
    path: PathBuf,
    /// None unless it is an animated gif
    gif: Option<Arc<crate::overlay::gif::Frames>>,
}

#[derive(Default)]
struct State {
    clients: Vec<SyncSender<Arc<str>>>,
    /// the newest of each, for a source that connects late
    layers: String,
    layout: String,
    paint: String,
    places: String,
    /// plugins the user moved or resized in the page, for the app to save
    moved: Vec<(String, Layout)>,
    delivered: HashMap<String, String>,
    /// served asset folders by host name
    hosts: BTreeMap<String, PathBuf>,
    images: HashMap<String, Arc<Image>>,
    captures: HashMap<u64, Arc<CapturedFrame>>,
}

fn state() -> MutexGuard<'static, State> {
    static STATE: OnceLock<Mutex<State>> = OnceLock::new();
    STATE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// Start serving, once per run.
pub fn start() -> Result<(), &'static str> {
    static STARTED: OnceLock<bool> = OnceLock::new();
    let ok = *STARTED.get_or_init(|| {
        let Ok(listener) = TcpListener::bind(("127.0.0.1", PORT)) else {
            return false;
        };
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                std::thread::spawn(move || {
                    let _ = serve(stream);
                });
            }
        });
        true
    });
    if ok { Ok(()) } else { Err("the port is in use") }
}

/// whether any browser source is listening
pub fn connected() -> bool {
    !state().clients.is_empty()
}

fn broadcast(state: &mut State, message: &str) {
    let message: Arc<str> = message.into();
    state
        .clients
        .retain(|client| client.try_send(Arc::clone(&message)).is_ok());
}

/// `layers` is bottom first: (slug, page file, assets dir, has on_overlay)
pub fn set_layers(layers: &[(String, Option<String>, PathBuf, bool)], size: (u32, u32)) {
    let mut hosts = BTreeMap::new();
    let specs: Vec<Value> = layers
        .iter()
        .map(|(slug, page, assets, draws)| {
            let url = page.as_ref().map(|page| {
                let host = host_name(slug);
                hosts.insert(host.clone(), assets.clone());
                format!("http://{host}:{PORT}/{page}")
            });
            json!({ "slug": slug, "url": url, "draw": draws })
        })
        .collect();
    let message = json!({ "kind": "layers", "w": size.0, "h": size.1, "layers": specs }).to_string();
    let mut state = state();
    if state.layers == message {
        return;
    }
    state.hosts = hosts;
    state.delivered.retain(|slug, _| layers.iter().any(|layer| &layer.0 == slug));
    broadcast(&mut state, &message);
    state.layers = message;
}

/// `hebnix.draw.move`, the same items the game overlay's page gets
pub fn set_layout(items: &[Value]) {
    let message = json!({ "kind": "layout", "items": items }).to_string();
    let mut state = state();
    if state.layout != message {
        broadcast(&mut state, &message);
        state.layout = message;
    }
}

/// where the user has put each plugin, see [`take_moved`]
pub fn set_places(places: &BTreeMap<String, Layout>) {
    let message = json!({ "kind": "places", "places": places }).to_string();
    let mut state = state();
    if state.places != message {
        broadcast(&mut state, &message);
        state.places = message;
    }
}

/// what the user moved or resized in the page since the last call
pub fn take_moved() -> Vec<(String, Layout)> {
    std::mem::take(&mut state().moved)
}

/// `(slug, ops, bounds)` for every plugin that draws
pub fn paint(batches: Vec<(String, Vec<Value>, Option<(f32, f32, f32, f32)>)>) {
    let batches: Vec<Value> = batches
        .into_iter()
        .map(|(slug, ops, bounds)| {
            json!({ "slug": slug, "ops": ops, "bounds": bounds.map(|(l, t, r, b)| [l, t, r, b]) })
        })
        .collect();
    let message = json!({ "kind": "paint", "batches": batches }).to_string();
    let mut state = state();
    if state.paint != message {
        broadcast(&mut state, &message);
        state.paint = message;
    }
}

/// `hebnix.overlay.send`
pub fn deliver(slug: &str, data: &Value) {
    let message = json!({ "kind": "deliver", "slug": slug, "data": data }).to_string();
    let mut state = state();
    broadcast(&mut state, &message);
    state.delivered.insert(slug.to_owned(), message);
}

#[derive(serde::Deserialize)]
struct Place {
    slug: String,
    #[serde(flatten)]
    layout: Layout,
}

fn host_name(slug: &str) -> String {
    let cleaned: String = slug
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' })
        .collect();
    let cleaned = cleaned.trim_matches('-');
    if cleaned.is_empty() {
        "plugin.localhost".to_owned()
    } else {
        format!("{cleaned}.localhost")
    }
}

/// the URL path the page loads a `draw.image` file from, None if it isn't there
pub fn image_url(path: &str) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    let key = format!("{:08x}", crc32fast::hash(format!("{path}|{}|{modified}", meta.len()).as_bytes()));
    let known = state().images.get(&key).cloned();
    let image = match known {
        Some(image) => image,
        None => {
            let gif = path
                .to_ascii_lowercase()
                .ends_with(".gif")
                .then(|| crate::overlay::gif::load(path))
                .flatten()
                .filter(|frames| frames.images.len() > 1)
                .map(Arc::new);
            let image = Arc::new(Image { path: PathBuf::from(path), gif });
            let mut state = state();
            // a page asks for each picture right after it is told of it, so old ones can go
            if state.images.len() >= 128 {
                state.images.clear();
            }
            state.images.insert(key.clone(), Arc::clone(&image));
            image
        }
    };
    let frame = image
        .gif
        .as_ref()
        .map_or(0, |frames| frames.index_at(crate::overlay::gif::clock_ms()));
    Some(format!("/img/{key}/{frame}"))
}

/// the URL path for the newest frame of a `draw.capture_image`
pub fn capture_url(handle: u64, frame: &Arc<CapturedFrame>) -> String {
    state().captures.insert(handle, Arc::clone(frame));
    format!("/cap/{handle}?{}", frame.serial)
}

fn respond(stream: &mut TcpStream, status: &str, kind: &str, extra: &str, body: &[u8]) -> std::io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n{extra}\r\n",
        body.len()
    )?;
    stream.write_all(body)
}

fn not_found(stream: &mut TcpStream) -> std::io::Result<()> {
    respond(stream, "404 Not Found", "text/plain", "", b"")
}

fn serve(mut stream: TcpStream) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(10)))?;
    let mut head = BufReader::new((&stream).take(16 * 1024));
    let mut line = String::new();
    head.read_line(&mut line)?;
    let mut host = String::new();
    let mut origin = String::new();
    let mut length = 0usize;
    loop {
        let mut header = String::new();
        if head.read_line(&mut header)? == 0 || header.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            let value = value.trim();
            match name.to_ascii_lowercase().as_str() {
                "host" => host = value.to_ascii_lowercase(),
                "origin" => origin = value.to_ascii_lowercase(),
                "content-length" => length = value.parse().unwrap_or(0),
                _ => {}
            }
        }
    }
    if line.starts_with("POST /place ") {
        // browsers always name the page a POST came from: only ours may move things,
        // not another site and not a plugin's page
        let ours = [format!("http://127.0.0.1:{PORT}"), format!("http://localhost:{PORT}")];
        // read before refusing: closing on unread bytes resets the connection
        let mut body = vec![0; length.min(1024)];
        head.read_exact(&mut body)?;
        if !ours.contains(&origin) {
            return respond(&mut stream, "403 Forbidden", "text/plain", "", b"");
        }
        return match serde_json::from_slice::<Place>(&body) {
            Ok(place) => {
                state().moved.push((place.slug, place.layout.sanitized()));
                respond(&mut stream, "204 No Content", "text/plain", "", b"")
            }
            Err(_) => respond(&mut stream, "400 Bad Request", "text/plain", "", b""),
        };
    }
    let Some(target) = line.strip_prefix("GET ").and_then(|rest| rest.split(' ').next()) else {
        return not_found(&mut stream);
    };
    let path = target.split(['?', '#']).next().unwrap_or("");
    // only our own names, so another site can't reach this by rebinding DNS
    let Some(name) = host.strip_suffix(&format!(":{PORT}")) else {
        return not_found(&mut stream);
    };
    if name != "127.0.0.1" && name != "localhost" {
        let root = state().hosts.get(name).cloned();
        return match root {
            Some(root) => serve_asset(&mut stream, &root, path),
            None => not_found(&mut stream),
        };
    }
    if path == "/" {
        return respond(&mut stream, "200 OK", "text/html; charset=utf-8", "", PAGE.as_bytes());
    }
    if path == "/events" {
        return serve_events(&mut stream);
    }
    if let Some(id) = path.strip_prefix("/font/") {
        let fonts = crate::patcher::rl_font::loaded();
        let font = fonts
            .iter()
            .find(|font| crate::patcher::rl_font::face_for(font.id) == Some(id));
        return match font {
            Some(font) => respond(&mut stream, "200 OK", "font/ttf", "", &font.ttf),
            None => not_found(&mut stream),
        };
    }
    if let Some((key, frame)) = path.strip_prefix("/img/").and_then(|rest| rest.split_once('/')) {
        let image = state().images.get(key).cloned();
        let bytes = image.and_then(|image| match &image.gif {
            Some(frames) => png(frames.images.get(frame.parse::<usize>().ok()?)?),
            None => std::fs::read(&image.path).ok(),
        });
        return match bytes {
            Some(bytes) => {
                let kind = image::guess_format(&bytes).map_or("application/octet-stream", |f| f.to_mime_type());
                respond(&mut stream, "200 OK", kind, "", &bytes)
            }
            None => not_found(&mut stream),
        };
    }
    if let Some(handle) = path.strip_prefix("/cap/") {
        let frame = handle.parse::<u64>().ok().and_then(|handle| state().captures.get(&handle).cloned());
        return match frame.and_then(|frame| jpeg(&frame)) {
            Some(bytes) => respond(&mut stream, "200 OK", "image/jpeg", "", &bytes),
            None => not_found(&mut stream),
        };
    }
    not_found(&mut stream)
}

fn serve_events(stream: &mut TcpStream) -> std::io::Result<()> {
    let (tx, rx): (SyncSender<Arc<str>>, Receiver<Arc<str>>) = sync_channel(BACKLOG);
    let snapshot: Vec<String> = {
        let mut state = state();
        state.clients.push(tx);
        [&state.layers, &state.layout, &state.places, &state.paint]
            .into_iter()
            .chain(state.delivered.values())
            .filter(|message| !message.is_empty())
            .cloned()
            .collect()
    };
    stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nConnection: close\r\n\r\nretry: 1000\n\n")?;
    for message in snapshot {
        write!(stream, "data: {message}\n\n")?;
    }
    loop {
        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(message) => write!(stream, "data: {message}\n\n")?,
            // a closed source is only noticed by writing to it
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => stream.write_all(b": ping\n\n")?,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
        }
    }
}

fn serve_asset(stream: &mut TcpStream, root: &Path, path: &str) -> std::io::Result<()> {
    let decoded = percent_decode(path.trim_start_matches('/'));
    let file = root
        .canonicalize()
        .ok()
        .and_then(|root| {
            let file = root.join(&decoded).canonicalize().ok()?;
            file.starts_with(&root).then_some(file)
        });
    let Some(Ok(mut bytes)) = file.as_ref().map(std::fs::read) else {
        return not_found(stream);
    };
    let kind = content_type(file.as_deref().unwrap_or(Path::new("")));
    if kind.starts_with("text/html") {
        // reports the page's painted bounds, which resize needs
        let script = format!("<script>{}</script>", crate::webview::host::POINTER_HIT_SCRIPT);
        bytes.extend_from_slice(script.as_bytes());
    }
    // the game overlay's rule: no pictures or media from anywhere else
    let policy = "Content-Security-Policy: img-src 'self' data: blob: https://hebnix.com https://*.hebnix.com; media-src 'self' data: blob: https://hebnix.com https://*.hebnix.com\r\n";
    respond(stream, "200 OK", kind, policy, &bytes)
}

fn content_type(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref() {
        Some("html" | "htm") => "text/html; charset=utf-8",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json") => "application/json",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("svg") => "image/svg+xml",
        Some("ttf") => "font/ttf",
        Some("otf") => "font/otf",
        Some("woff") => "font/woff",
        Some("woff2") => "font/woff2",
        Some("mp3") => "audio/mpeg",
        Some("ogg") => "audio/ogg",
        Some("wav") => "audio/wav",
        Some("mp4") => "video/mp4",
        Some("webm") => "video/webm",
        Some("wasm") => "application/wasm",
        _ => "application/octet-stream",
    }
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = (bytes[i] == b'%')
            .then(|| bytes.get(i + 1..i + 3))
            .flatten()
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match hex {
            Some(byte) => {
                out.push(byte);
                i += 3;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn png(image: &image::RgbaImage) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    image
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .ok()?;
    Some(out)
}

/// captured frames are BGRA windows, so opaque: JPEG keeps up where PNG can't
fn jpeg(frame: &CapturedFrame) -> Option<Vec<u8>> {
    let rgb: Vec<u8> = frame
        .pixels
        .chunks_exact(4)
        .flat_map(|p| [p[2], p[1], p[0]])
        .collect();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85)
        .encode(&rgb, frame.width, frame.height, image::ExtendedColorType::Rgb8)
        .ok()?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get(host: &str, path: &str) -> String {
        let mut stream = TcpStream::connect(("127.0.0.1", PORT)).unwrap();
        write!(stream, "GET {path} HTTP/1.1\r\nHost: {host}\r\n\r\n").unwrap();
        let mut out = Vec::new();
        stream.read_to_end(&mut out).unwrap();
        String::from_utf8_lossy(&out).into_owned()
    }

    #[test]
    fn serves_the_page_and_only_a_plugins_own_files() {
        let dir = std::env::temp_dir().join(format!("hebnix-obs-{}", std::process::id()));
        let assets = dir.join("assets");
        std::fs::create_dir_all(&assets).unwrap();
        std::fs::write(assets.join("my page.html"), "<p>hi</p>").unwrap();
        std::fs::write(dir.join("secret.txt"), "secret").unwrap();
        start().unwrap();
        set_layers(&[("My_Plugin".into(), Some("my%20page.html".into()), assets, false)], (1920, 1080));

        let shell = get("127.0.0.1:47854", "/");
        assert!(shell.starts_with("HTTP/1.1 200") && shell.contains("EventSource"));
        let page = get("my-plugin.localhost:47854", "/my%20page.html");
        assert!(page.starts_with("HTTP/1.1 200") && page.contains("<p>hi</p>"));
        assert!(page.contains("Content-Security-Policy"));
        assert!(get("my-plugin.localhost:47854", "/../secret.txt").starts_with("HTTP/1.1 404"));
        assert!(get("my-plugin.localhost:47854", "/%2e%2e/secret.txt").starts_with("HTTP/1.1 404"));
        assert!(get("evil.example:47854", "/").starts_with("HTTP/1.1 404"));

        let post = |origin: &str| {
            let body = r#"{"slug":"My_Plugin","dx":5,"dy":6,"scale":99}"#;
            let mut stream = TcpStream::connect(("127.0.0.1", PORT)).unwrap();
            write!(stream, "POST /place HTTP/1.1\r\nHost: 127.0.0.1:47854\r\nOrigin: {origin}\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
            let mut out = String::new();
            stream.read_to_string(&mut out).unwrap();
            out
        };
        assert!(post("http://my-plugin.localhost:47854").starts_with("HTTP/1.1 403"));
        assert!(take_moved().is_empty());
        assert!(post("http://127.0.0.1:47854").starts_with("HTTP/1.1 204"));
        assert_eq!(take_moved(), [("My_Plugin".to_owned(), Layout { dx: 5.0, dy: 6.0, scale: 4.0 })]);
        let _ = std::fs::remove_dir_all(dir);
    }
}
