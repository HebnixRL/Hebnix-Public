//! Hebnix Map Viewer: a winit window holding one wry webview. The page is served from the
//! `mapview` custom protocol, which also answers its API calls on worker threads:
//!
//!   GET  /api/init            folder, arenas, scenery groups
//!   POST /api/path   {path}   use this Rocket League folder
//!   POST /api/browse          pick the folder in a dialog
//!   POST /api/detect          find the installed game again
//!   GET  /api/scene/<map>     items, meshes and lighting of a map (JSON)
//!   GET  /api/geo/<map>       that map's vertex and index data (binary)
//!   POST /api/code   change   Hebnix share code for a change
//!   POST /api/parse  {code}   the change in a Hebnix share code
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use hebnix_mapview::{catalog, groups::Group, scene};
use serde_json::{Value, json};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::window::{Window, WindowId};
use wry::http::{Request, Response};

/// Scenes kept decoded; each holds its geometry, so keep only a few.
const CACHE: usize = 6;

#[derive(Default)]
struct State {
    root: Mutex<Option<PathBuf>>,
    scenes: Mutex<Vec<(String, Arc<scene::Scene>)>>,
    /// Serialises scene loads so two requests for one map decode it once.
    loading: Mutex<()>,
}

impl State {
    fn cooked(&self) -> Option<PathBuf> {
        self.root.lock().unwrap().as_deref().and_then(catalog::cooked_dir)
    }

    fn set_root(&self, root: PathBuf) -> Result<(), String> {
        let root = catalog::install_root(&root);
        if catalog::cooked_dir(&root).is_none() {
            return Err(format!("{} is not a Rocket League folder: it has no TAGame\\CookedPCConsole.", root.display()));
        }
        catalog::save_path(&root);
        *self.root.lock().unwrap() = Some(root);
        self.scenes.lock().unwrap().clear();
        Ok(())
    }

    fn init(&self) -> Value {
        let root = self.root.lock().unwrap().clone();
        let arenas = self.cooked().map(|c| catalog::arenas(&c)).unwrap_or_default();
        let groups: Vec<Value> = Group::ALL
            .iter()
            .map(|g| json!({ "id": g.id(), "label": g.label(), "hint": g.hint() }))
            .collect();
        json!({
            "path": root.map(|p| p.display().to_string()),
            "valid": self.cooked().is_some(),
            "arenas": arenas,
            "groups": groups,
        })
    }

    fn scene(&self, map: &str) -> Result<Arc<scene::Scene>, String> {
        if !map.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') || map.is_empty() {
            return Err("Invalid map name".into());
        }
        let find = |list: &Vec<(String, Arc<scene::Scene>)>| {
            list.iter().find(|(k, _)| k.eq_ignore_ascii_case(map)).map(|(_, s)| s.clone())
        };
        if let Some(s) = find(&self.scenes.lock().unwrap()) {
            return Ok(s);
        }
        let _guard = self.loading.lock().unwrap();
        if let Some(s) = find(&self.scenes.lock().unwrap()) {
            return Ok(s);
        }
        let cooked = self.cooked().ok_or("Choose your Rocket League folder first.")?;
        let loaded = Arc::new(scene::load(&cooked, map)?);
        let mut list = self.scenes.lock().unwrap();
        list.retain(|(k, _)| !k.eq_ignore_ascii_case(map));
        list.insert(0, (map.to_string(), loaded.clone()));
        list.truncate(CACHE);
        Ok(loaded)
    }
}

fn respond(status: u16, mime: &str, body: impl Into<Cow<'static, [u8]>>) -> Response<Cow<'static, [u8]>> {
    Response::builder()
        .status(status)
        .header("Content-Type", mime)
        .header("Cache-Control", "no-store")
        .body(body.into())
        .unwrap()
}

fn json_ok(v: Value) -> Response<Cow<'static, [u8]>> {
    respond(200, "application/json", v.to_string().into_bytes())
}

fn json_err(message: impl Into<String>) -> Response<Cow<'static, [u8]>> {
    respond(400, "application/json", json!({ "error": message.into() }).to_string().into_bytes())
}

fn asset(path: &str) -> Option<(&'static str, &'static [u8])> {
    Some(match path {
        "/" | "/index.html" => ("text/html", include_bytes!("../ui/index.html")),
        "/style.css" => ("text/css", include_bytes!("../ui/style.css")),
        "/app.js" => ("text/javascript", include_bytes!("../ui/app.js")),
        "/viewer.js" => ("text/javascript", include_bytes!("../ui/viewer.js")),
        _ => return None,
    })
}

fn handle(state: &State, request: Request<Vec<u8>>) -> Response<Cow<'static, [u8]>> {
    let path = request.uri().path().to_string();
    let body: Value = serde_json::from_slice(request.body()).unwrap_or(Value::Null);
    if let Some((mime, bytes)) = asset(&path) {
        return respond(200, mime, bytes);
    }
    match path.as_str() {
        "/api/init" => json_ok(state.init()),
        "/api/path" => match body.get("path").and_then(Value::as_str) {
            Some(p) => match state.set_root(PathBuf::from(p.trim())) {
                Ok(()) => json_ok(state.init()),
                Err(e) => json_err(e),
            },
            None => json_err("No folder given"),
        },
        "/api/browse" => {
            let mut dialog = rfd::FileDialog::new().set_title("Choose your Rocket League folder");
            if let Some(root) = state.root.lock().unwrap().clone() {
                dialog = dialog.set_directory(root);
            }
            match dialog.pick_folder() {
                Some(folder) => match state.set_root(folder) {
                    Ok(()) => json_ok(state.init()),
                    Err(e) => json_err(e),
                },
                None => json_ok(json!({ "cancelled": true })),
            }
        }
        "/api/detect" => match catalog::detect() {
            Some(found) => match state.set_root(found) {
                Ok(()) => json_ok(state.init()),
                Err(e) => json_err(e),
            },
            None => json_err("Rocket League was not found. Choose its folder with Browse."),
        },
        "/api/code" => match serde_json::from_value::<catalog::Change>(body) {
            Ok(change) if !change.host.is_empty() => json_ok(json!({ "code": catalog::share_code(&change) })),
            _ => json_err("Nothing to share yet"),
        },
        "/api/parse" => match catalog::parse_share_code(body.get("code").and_then(Value::as_str).unwrap_or("")) {
            Ok(change) => json_ok(serde_json::to_value(change).unwrap()),
            Err(e) => json_err(e),
        },
        _ => {
            if let Some(map) = path.strip_prefix("/api/scene/") {
                return match state.scene(map) {
                    Ok(s) => respond(200, "application/json", serde_json::to_vec(&*s).unwrap()),
                    Err(e) => json_err(e),
                };
            }
            if let Some(map) = path.strip_prefix("/api/tex/") {
                return match state.scene(map) {
                    Ok(s) => respond(200, "application/octet-stream", s.texture_data.clone()),
                    Err(e) => json_err(e),
                };
            }
            if let Some(map) = path.strip_prefix("/api/geo/") {
                return match state.scene(map) {
                    // the bytes are shared by the cached scene; copy for the response
                    Ok(s) => respond(200, "application/octet-stream", s.geometry.clone()),
                    Err(e) => json_err(e),
                };
            }
            respond(404, "text/plain", &b"not found"[..])
        }
    }
}

struct App {
    state: Arc<State>,
    window: Option<Window>,
    webview: Option<wry::WebView>,
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attributes = Window::default_attributes()
            .with_title("Hebnix Map Viewer")
            .with_inner_size(LogicalSize::new(1440.0, 880.0))
            .with_min_inner_size(LogicalSize::new(900.0, 560.0));
        let window = match event_loop.create_window(attributes) {
            Ok(w) => w,
            Err(e) => {
                eprintln!("Could not open the window: {e}");
                event_loop.exit();
                return;
            }
        };
        let state = self.state.clone();
        let url = if cfg!(any(target_os = "windows", target_os = "android")) {
            "http://mapview.localhost/index.html"
        } else {
            "mapview://localhost/index.html"
        };
        let webview = wry::WebViewBuilder::new()
            .with_asynchronous_custom_protocol("mapview".into(), move |_id, request, responder| {
                let state = state.clone();
                std::thread::spawn(move || responder.respond(handle(&state, request)));
            })
            .with_url(url)
            .with_devtools(cfg!(debug_assertions))
            .with_background_color((16, 20, 29, 255))
            .build(&window);
        match webview {
            Ok(webview) => self.webview = Some(webview),
            Err(e) => {
                eprintln!("Could not start the webview: {e}");
                event_loop.exit();
                return;
            }
        }
        self.window = Some(window);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                if let Some(webview) = &self.webview {
                    let _ = webview.set_bounds(wry::Rect {
                        position: wry::dpi::PhysicalPosition::new(0, 0).into(),
                        size: wry::dpi::PhysicalSize::new(size.width, size.height).into(),
                    });
                }
            }
            _ => {}
        }
    }
}

/// `--serve <port>`: the same page and API over plain HTTP on 127.0.0.1, for checking the UI
/// in a browser while developing. One request per connection.
fn serve(state: Arc<State>, port: u16) {
    use std::io::{BufRead, BufReader, Read, Write};
    let listener = std::net::TcpListener::bind(("127.0.0.1", port)).expect("port in use");
    eprintln!("Serving on http://127.0.0.1:{port}/");
    for stream in listener.incoming().flatten() {
        let state = state.clone();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(&stream);
            let mut line = String::new();
            if reader.read_line(&mut line).is_err() {
                return;
            }
            let mut parts = line.split_whitespace();
            let (method, target) = (parts.next().unwrap_or("GET").to_string(), parts.next().unwrap_or("/").to_string());
            let mut length = 0usize;
            loop {
                let mut header = String::new();
                if reader.read_line(&mut header).is_err() || header.trim().is_empty() {
                    break;
                }
                if let Some((k, v)) = header.split_once(':') {
                    if k.eq_ignore_ascii_case("content-length") {
                        length = v.trim().parse().unwrap_or(0);
                    }
                }
            }
            let mut body = vec![0; length];
            let _ = reader.read_exact(&mut body);
            let request = Request::builder().method(method.as_str()).uri(target).body(body).unwrap();
            let response = handle(&state, request);
            let mut out = &stream;
            let mime = response.headers().get("Content-Type").and_then(|v| v.to_str().ok()).unwrap_or("text/plain").to_string();
            let body = response.body();
            let _ = write!(out, "HTTP/1.1 {}\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", response.status().as_u16(), body.len());
            let _ = out.write_all(body);
        });
    }
}

fn main() {
    let state = Arc::new(State::default());
    let args: Vec<String> = std::env::args().skip(1).collect();
    let serve_port = args.iter().position(|a| a == "--serve").map(|i| args.get(i + 1).and_then(|p| p.parse().ok()).unwrap_or(8790));
    let folder = args.iter().find(|a| !a.starts_with("--") && a.parse::<u16>().is_err()).map(PathBuf::from);
    if let Some(root) = folder.or_else(catalog::detect) {
        let _ = state.set_root(root);
    }
    if let Some(port) = serve_port {
        serve(state, port);
        return;
    }
    let event_loop = match EventLoop::new() {
        Ok(l) => l,
        Err(e) => {
            eprintln!("Could not start: {e}");
            return;
        }
    };
    let mut app = App { state, window: None, webview: None };
    let _ = event_loop.run_app(&mut app);
}
