//! Uses the same endpoint, platform aliases and avatar_url schema as
//! hebnix-sdk/src/tracker/client.rs, including its short-lived request token.
use image::{ImageReader, codecs::jpeg::JpegEncoder};
use reqwest::{
    blocking::{Client, Response},
    redirect::Policy,
};
use serde_json::Value;
use std::{
    collections::HashMap,
    io::{Cursor, Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

const UPLOAD_LOOKUP: &str = "https://pubapi.hebnix.com/rocket-profiles/images";
// Match the plugin HTTP client: the public image host rejects requests with
// no User-Agent before they reach the upload/file endpoints.
const AVATAR_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";
const MAX_PROFILE: usize = 2 * 1024 * 1024;
const MAX_IMAGE: usize = 6 * 1024 * 1024;
const CACHE_LIMIT: usize = 512;
type Cached = (Instant, Duration, Result<Arc<Vec<u8>>, String>);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    pub platform: String,
    pub account: String,
}
impl Identity {
    fn parse(primary: &str) -> Result<Self, String> {
        let parts: Vec<_> = primary.split('|').collect();
        if parts.len() != 3 || parts[2].parse::<u8>().is_err() {
            return Err("Invalid PrimaryId".into());
        }
        let platform = match parts[0].to_ascii_lowercase().as_str() {
            "epic" | "epicgames" => "epic",
            "steam" => "steam",
            "psn" | "ps4" | "ps5" | "playstation" => "psn",
            "xbl" | "xbox" | "xboxone" => "xboxone",
            "switch" | "nintendo" => "switch",
            _ => return Err("Unsupported platform or bot".into()),
        };
        if parts[1].is_empty()
            || parts[1].len() > 128
            || !parts[1]
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.~".contains(&b))
        {
            return Err("Invalid account identifier".into());
        }
        Ok(Self {
            platform: platform.into(),
            account: parts[1].into(),
        })
    }
    fn key(&self) -> String {
        format!("{}:{}", self.platform, self.account)
    }
}

fn limited(mut response: Response, max: usize) -> Result<Vec<u8>, String> {
    if !response.status().is_success() {
        return Err(format!("HTTP {}", response.status().as_u16()));
    }
    if response
        .content_length()
        .is_some_and(|length| length > max as u64)
    {
        return Err("Response exceeds size limit".into());
    }
    let mut bytes = Vec::new();
    response
        .by_ref()
        .take(max as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Response read failed")?;
    if bytes.len() > max {
        return Err("Response exceeds size limit".into());
    }
    Ok(bytes)
}
pub(super) fn normalize_image(bytes: &[u8]) -> Result<Vec<u8>, String> {
    normalize_size(bytes, 250)
}
fn normalize_size(bytes: &[u8], size: u32) -> Result<Vec<u8>, String> {
    if bytes.len() > MAX_IMAGE {
        return Err("Image exceeds 6 MB.".into());
    }
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| "Unknown image format")?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let decoded = reader
        .decode()
        .map_err(|_| "Unsupported or oversized image")?;
    let pixels = decoded
        .resize(size, size, image::imageops::FilterType::Lanczos3)
        .to_rgba8();
    let mut rgb = image::RgbImage::new(size, size);
    let left = (size - pixels.width()) / 2;
    let top = (size - pixels.height()) / 2;
    for (x, y, p) in pixels.enumerate_pixels() {
        let a = p[3] as u32;
        rgb.put_pixel(
            left + x,
            top + y,
            image::Rgb([0, 1, 2].map(|c| ((p[c] as u32 * a + 127) / 255) as u8)),
        );
    }
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, 88)
        .encode_image(&rgb)
        .map_err(|_| "JPEG encoding failed")?;
    Ok(jpeg)
}

struct Resolver {
    image: Client,
    cache: Mutex<HashMap<String, Cached>>,
    pictures: Option<PathBuf>,
}
impl Resolver {
    fn new() -> Result<Self, String> {
        // Only the profile request receives the SDK token. CDN image requests
        // and public avatar uploads use separate requests without that header.
        Ok(Self {
            image: avatar_client()?,
            cache: Mutex::new(HashMap::new()),
            pictures: None,
        })
    }
    fn fetch(&self, id: &Identity) -> Result<Arc<Vec<u8>>, String> {
        let key = id.key();
        if let Some((at, ttl, value)) = self
            .cache
            .lock()
            .map_err(|_| "Cache unavailable")?
            .get(&key)
        {
            if at.elapsed() < *ttl {
                return value.clone();
            }
        }
        let result = self.fetch_uncached(id).map(Arc::new);
        let ttl = if result.is_ok() {
            300
        } else if result
            .as_ref()
            .err()
            .is_some_and(|e| e == "No avatar available")
        {
            60
        } else {
            20
        };
        let mut cache = self.cache.lock().map_err(|_| "Cache unavailable")?;
        cache.retain(|_, (at, ttl, _)| at.elapsed() < *ttl);
        if cache.len() >= CACHE_LIMIT {
            if let Some(oldest) = cache
                .iter()
                .min_by_key(|(_, v)| v.0)
                .map(|(k, _)| k.clone())
            {
                cache.remove(&oldest);
            }
        }
        cache.insert(
            key,
            (Instant::now(), Duration::from_secs(ttl), result.clone()),
        );
        result
    }
    fn fetch_uncached(&self, id: &Identity) -> Result<Vec<u8>, String> {
        if valid_upload_id(&id.account) {
            if let Some(root) = &self.pictures {
                if let Ok(bytes) =
                    std::fs::read(root.join(format!("{}-{}.jpg", id.platform, id.account)))
                {
                    return normalize_size(&bytes, 128);
                }
            }
        }
        if id.platform == "epic" {
            if valid_epic(&id.account) {
                if let Some(root) = &self.pictures {
                    if let Ok(bytes) = std::fs::read(root.join(format!("{}.jpg", id.account))) {
                        return normalize_size(&bytes, 128);
                    }
                }
            }
        }
        self.fetch_player_avatar(id, 128)
    }
    fn fetch_player_avatar(&self, id: &Identity, size: u32) -> Result<Vec<u8>, String> {
        // Epic uploads are indexed separately from the tracker profile.
        // Prefer the shared upload so another Hebnix user can see it even
        // when the tracker has no record for the account.
        if id.platform == "epic" && valid_epic(&id.account) {
            if let Ok(Some(url)) = lookup_uploaded_avatar(&self.image, UPLOAD_LOOKUP, &id.account) {
                if let Ok(bytes) = download_avatar(&self.image, &url, size) {
                    return Ok(bytes);
                }
            }
        }
        let profile = hebnix_sdk::tracker::player_profile_json(
            &id.platform,
            &id.account,
            Duration::from_secs(10),
        )?;
        let avatar = avatar_url(&profile).ok_or("No avatar available")?;
        download_avatar(&self.image, avatar, size)
    }
}

fn avatar_client() -> Result<Client, String> {
    Client::builder()
        .redirect(Policy::limited(3))
        .user_agent(AVATAR_USER_AGENT)
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|error| error.to_string())
}

fn upload_image_url(url: &str) -> String {
    url.replace("/rocket-profiles/files/", "/files/rocket-profiles/")
}

fn lookup_uploaded_avatar(
    client: &Client,
    endpoint: &str,
    account: &str,
) -> Result<Option<String>, String> {
    let response = client
        .post(endpoint)
        .header("Content-Type", "application/json")
        .body(serde_json::json!({ "platform_ids": [account.to_ascii_lowercase()] }).to_string())
        .send()
        .map_err(|_| "Shared avatar lookup unavailable")?;
    let body: Value = serde_json::from_slice(&limited(response, MAX_PROFILE)?)
        .map_err(|_| "Invalid shared avatar lookup response")?;
    let images = body
        .get("images")
        .and_then(Value::as_array)
        .ok_or("Invalid shared avatar lookup response")?;
    Ok(images.iter().find_map(|entry| {
        let id = entry.get("platform_id")?.as_str()?;
        if !id.eq_ignore_ascii_case(account) {
            return None;
        }
        let url = entry.get("image")?.as_str()?.trim();
        (!url.is_empty()).then(|| upload_image_url(url))
    }))
}

fn download_avatar(client: &Client, avatar: &str, size: u32) -> Result<Vec<u8>, String> {
    let parsed = reqwest::Url::parse(avatar).map_err(|_| "Invalid avatar URL")?;
    if parsed.scheme() != "https"
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return Err("Avatar URL must use HTTPS".into());
    }
    let image = client
        .get(parsed)
        .send()
        .map_err(|_| "Avatar download failed")?;
    normalize_size(&limited(image, MAX_IMAGE)?, size)
}

/// The picture an Epic player uploaded to the shared avatar server. Tracker
/// profiles don't list these, so they only show up through this lookup.
pub(crate) fn uploaded_avatar_url(account: &str) -> Result<Option<String>, String> {
    if !valid_epic(account) {
        return Ok(None);
    }
    lookup_uploaded_avatar(&avatar_client()?, UPLOAD_LOOKUP, account)
}

pub(crate) fn download_profile_avatar(avatar: &str) -> Result<Vec<u8>, String> {
    crate::image_cache::cached(&format!("avatar-v1|128|{avatar}"), || download_avatar(&avatar_client()?, avatar, 128))
}

fn decode_path(path: &str) -> Result<String, String> {
    let mut bytes = Vec::new();
    let mut at = 0;
    let raw = path.as_bytes();
    while at < raw.len() {
        if raw[at] == b'%' {
            let hex = raw.get(at + 1..at + 3).ok_or("Invalid URL encoding")?;
            let text = std::str::from_utf8(hex).map_err(|_| "Invalid URL encoding")?;
            bytes.push(u8::from_str_radix(text, 16).map_err(|_| "Invalid URL encoding")?);
            at += 3;
        } else {
            bytes.push(raw[at]);
            at += 1;
        }
    }
    String::from_utf8(bytes).map_err(|_| "Invalid URL encoding".into())
}
fn reply(stream: &mut TcpStream, status: &str, content_type: &str, body: &[u8]) {
    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream
        .write_all(header.as_bytes())
        .and_then(|_| stream.write_all(body));
}
fn handle(mut stream: TcpStream, resolver: &Resolver) {
    // on Windows it takes this over from the listener, and the timeouts would do nothing
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
    let mut bytes = Vec::new();
    let mut buffer = [0; 1024];
    while bytes.len() < 8192 && !bytes.windows(4).any(|v| v == b"\r\n\r\n") {
        match stream.read(&mut buffer) {
            Ok(0) | Err(_) => return,
            Ok(n) => bytes.extend_from_slice(&buffer[..n]),
        }
    }
    let header = String::from_utf8_lossy(&bytes);
    let mut request = header.lines().next().unwrap_or("").split_whitespace();
    let method = request.next().unwrap_or("");
    let path = request.next().unwrap_or("");
    if method != "GET" {
        reply(
            &mut stream,
            "405 Method Not Allowed",
            "text/plain",
            b"GET required",
        );
        return;
    }
    if path == "/health" {
        reply(
            &mut stream,
            "200 OK",
            "application/json",
            b"{\"status\":\"ok\",\"provider\":\"req.hebnix.com\"}",
        );
        return;
    }
    let id = path
        .strip_prefix("/profile/")
        .ok_or_else(|| "Unknown route".to_string())
        .and_then(decode_path)
        .and_then(|v| Identity::parse(&v));
    let Ok(id) = id else {
        println!(
            "Rejected profile route: {}",
            path.chars().take(180).collect::<String>()
        );
        reply(
            &mut stream,
            "404 Not Found",
            "text/plain",
            b"Unknown player",
        );
        return;
    };
    match resolver.fetch(&id) {
        Ok(jpeg) => {
            println!("avatar {}: ready ({} bytes)", id.key(), jpeg.len());
            reply(&mut stream, "200 OK", "image/jpeg", &jpeg);
        }
        Err(error) => {
            println!("avatar {}: {error}", id.key());
            reply(
                &mut stream,
                "404 Not Found",
                "text/plain",
                b"No avatar available",
            );
        }
    }
}
pub(super) fn valid_epic(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())
}
pub(super) fn valid_upload_id(id: &str) -> bool {
    valid_epic(id) || ((10..=20).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit()))
}
pub(super) fn account_picture(platform: &str, id: &str) -> Result<Vec<u8>, String> {
    let identity = Identity::parse(&format!("{platform}|{id}|0"))?;
    Resolver::new()?.fetch_player_avatar(&identity, 250)
}
fn avatar_url(profile: &Value) -> Option<&str> {
    profile
        .get("avatar_url")?
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("null"))
}
pub(super) fn upload(account: &str, jpeg: Vec<u8>) -> Result<String, String> {
    upload_to(
        "https://pubapi.hebnix.com/rocket-profiles/upload",
        account,
        jpeg,
    )
}
fn upload_to(endpoint: &str, account: &str, jpeg: Vec<u8>) -> Result<String, String> {
    if !valid_upload_id(account) {
        return Err("Invalid platform account.".into());
    }
    let client = Client::builder()
        .redirect(Policy::none())
        .user_agent(AVATAR_USER_AGENT)
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| e.to_string())?;
    let send = || {
        let part = reqwest::blocking::multipart::Part::bytes(jpeg.clone())
            .file_name("avatar.jpg")
            .mime_str("image/jpeg")
            .map_err(|e| e.to_string())?;
        let form = reqwest::blocking::multipart::Form::new()
            .text("platform_id", account.to_owned())
            .part("image", part);
        client.post(endpoint).multipart(form).send().map_err(|e| e.to_string())
    };
    // the server answers 429 and closes before the body is sent, which reqwest reports as
    // "channel closed" instead of the status: retry once, then explain the likely cause
    let response = match send().or_else(|_| send()) {
        Ok(response) => response,
        Err(error) => return Err(format!("{error}. The server may have refused the upload because the upload limit was reached. Try again later.")),
    };
    let status = response.status();
    // before limited(), which turns away every answer that isn't a success
    if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
        let body: Value = response.json().unwrap_or_default();
        let reason = body.get("error").and_then(Value::as_str).unwrap_or("Too many uploads");
        return Err(format!("{reason}. Try again later."));
    }
    let body: Value =
        serde_json::from_slice(&limited(response, MAX_PROFILE)?).map_err(|e| e.to_string())?;
    body.get("image")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(upload_image_url)
        .ok_or_else(|| "Upload response did not contain an image URL.".into())
}

pub(super) struct Runtime {
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
    resolver: Arc<Resolver>,
}
impl Runtime {
    pub(super) fn start(pictures: &Path) -> Result<Self, String> {
        let mut resolver = Resolver::new()?;
        resolver.pictures = Some(pictures.to_owned());
        let resolver = Arc::new(resolver);
        let listener = TcpListener::bind("127.0.0.1:17895")
            .map_err(|e| format!("Cannot start profile picture service: {e}. Stop the old avatar test server if it is still running."))?;
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = stop.clone();
        let thread_resolver = resolver.clone();
        let thread = thread::spawn(move || {
            let active = Arc::new(AtomicUsize::new(0));
            while !thread_stop.load(Ordering::Relaxed) {
                let (mut stream, _) = match listener.accept() {
                    Ok(value) => value,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(40));
                        continue;
                    }
                    Err(_) => break,
                };
                if active.fetch_add(1, Ordering::SeqCst) >= 8 {
                    active.fetch_sub(1, Ordering::SeqCst);
                    reply(
                        &mut stream,
                        "503 Service Unavailable",
                        "text/plain",
                        b"Busy",
                    );
                    continue;
                }
                let resolver = thread_resolver.clone();
                let active = active.clone();
                thread::spawn(move || {
                    handle(stream, &resolver);
                    active.fetch_sub(1, Ordering::SeqCst);
                });
            }
        });
        Ok(Self {
            stop,
            thread: Some(thread),
            resolver,
        })
    }
    pub(super) fn invalidate(&self) {
        if let Ok(mut cache) = self.resolver.cache.lock() {
            cache.clear();
        }
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
