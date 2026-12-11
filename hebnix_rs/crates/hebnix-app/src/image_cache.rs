//! Shared, disposable image bytes for native and web layouts. Originals and
//! downloaded map/patch archives never live here.
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    io::Read,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock, RwLock,
        atomic::{AtomicU64, Ordering},
    },
};

const MAX_BYTES: u64 = 32 * 1024 * 1024;
const MAGIC: &[u8] = b"HBXIMG01";
static GENERATION: AtomicU64 = AtomicU64::new(0);
static FILES: RwLock<()> = RwLock::new(());
// Original bytes backing URLs already handed to a webview. These let a visible
// image repair its disposable disk entry after Clear or an external deletion.
static SOURCES: OnceLock<Mutex<HashMap<String, Arc<[u8]>>>> = OnceLock::new();

pub fn generation() -> u64 {
    GENERATION.load(Ordering::Acquire)
}
pub fn changed(previous: &mut u64) -> bool {
    let current = generation();
    let changed = *previous != current;
    *previous = current;
    changed
}
pub fn retry_due(key: &str) -> bool {
    static RETRIES: OnceLock<Mutex<HashMap<String, std::time::Instant>>> = OnceLock::new();
    let mut retries = RETRIES
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if retries
        .get(key)
        .is_some_and(|at| at.elapsed().as_secs() < 10)
    {
        return false;
    }
    retries.insert(key.to_owned(), std::time::Instant::now());
    true
}
pub fn directory() -> PathBuf {
    crate::config::base_dir().join("cache").join("thumbnails")
}
fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}
fn entry(root: &Path, key: &str) -> PathBuf {
    root.join(format!("{}.img", digest(key.as_bytes())))
}

pub fn mime(bytes: &[u8]) -> Option<&'static str> {
    if std::str::from_utf8(bytes).ok().is_some_and(|s| {
        s.trim_start().starts_with("<svg")
            || (s.trim_start().starts_with("<?xml") && s.contains("<svg"))
    }) {
        return Some("image/svg+xml");
    }
    Some(match image::guess_format(bytes).ok()? {
        image::ImageFormat::Png => "image/png",
        image::ImageFormat::Jpeg => "image/jpeg",
        image::ImageFormat::Gif => "image/gif",
        image::ImageFormat::WebP => "image/webp",
        image::ImageFormat::Bmp => "image/bmp",
        image::ImageFormat::Ico => "image/x-icon",
        _ => return None,
    })
}

fn valid(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes.len() as u64 > MAX_BYTES {
        return false;
    }
    if mime(bytes) == Some("image/svg+xml") {
        return true;
    }
    let Ok(mut reader) = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format()
    else {
        return false;
    };
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    reader.decode().is_ok()
}

fn read_at(root: &Path, key: &str) -> Option<Vec<u8>> {
    let file = entry(root, key);
    if std::fs::metadata(&file).ok()?.len() > MAX_BYTES + 40 {
        return None;
    }
    let bytes = std::fs::read(file).ok()?;
    let body = bytes.get(MAGIC.len() + 32..)?;
    (bytes.starts_with(MAGIC)
        && bytes.get(MAGIC.len()..MAGIC.len() + 32)? == Sha256::digest(body).as_slice())
    .then(|| body.to_vec())
}

fn write_at(root: &Path, key: &str, bytes: &[u8]) -> std::io::Result<()> {
    std::fs::create_dir_all(root)?;
    let target = entry(root, key);
    let temporary = root.join(format!(
        "{}.{}.tmp",
        digest(key.as_bytes()),
        rand::random::<u64>()
    ));
    let mut packed = Vec::with_capacity(MAGIC.len() + 32 + bytes.len());
    packed.extend_from_slice(MAGIC);
    packed.extend_from_slice(&Sha256::digest(bytes));
    packed.extend_from_slice(bytes);
    std::fs::write(&temporary, packed)?;
    // Windows rename does not replace an existing file. The write lock makes
    // replacement and clear atomic to readers in this process.
    let _ = std::fs::remove_file(&target);
    let result = std::fs::rename(&temporary, &target);
    if result.is_err() {
        let _ = std::fs::remove_file(temporary);
    }
    result
}

fn cached_at(
    root: &Path,
    key: &str,
    make: impl FnOnce() -> Result<Vec<u8>, String>,
) -> Result<Vec<u8>, String> {
    static JOBS: OnceLock<[Mutex<()>; 32]> = OnceLock::new();
    let bucket = Sha256::digest(key.as_bytes())[0] as usize % 32;
    let _job = JOBS.get_or_init(|| std::array::from_fn(|_| Mutex::new(())))[bucket]
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let started = generation();
    {
        let _lock = FILES.read().unwrap_or_else(|e| e.into_inner());
        if let Some(bytes) = read_at(root, key) {
            return Ok(bytes);
        }
    }
    let bytes = make()?;
    if !valid(&bytes) {
        return Err("Image is empty, invalid, or exceeds the thumbnail limits".into());
    }
    let _lock = FILES.write().unwrap_or_else(|e| e.into_inner());
    // A download started before Clear must not repopulate the cache afterward.
    if generation() == started {
        if let Err(error) = write_at(root, key, &bytes) {
            tracing::debug!(%error, "Image cache write failed");
        }
    }
    Ok(bytes)
}

pub fn cached(
    key: &str,
    make: impl FnOnce() -> Result<Vec<u8>, String>,
) -> Result<Vec<u8>, String> {
    cached_at(&directory(), key, make)
}

pub fn file_key(path: &Path, kind: &str) -> String {
    let metadata = std::fs::metadata(path).ok();
    let modified = metadata
        .as_ref()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
    format!(
        "file-v1|{kind}|{}|{}|{modified:?}",
        path.display(),
        metadata.map(|m| m.len()).unwrap_or(0)
    )
}

pub fn file(path: &Path) -> Result<Vec<u8>, String> {
    cached(&file_key(path, "original"), || {
        std::fs::read(path).map_err(|e| e.to_string())
    })
}

pub fn download(url: &str) -> Result<Vec<u8>, String> {
    download_at(&directory(), url)
}

fn download_at(root: &Path, url: &str) -> Result<Vec<u8>, String> {
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return Err("Unsupported image URL".into());
    }
    cached_at(root, &format!("url-v1|{url}"), || {
        let response = ureq::AgentBuilder::new()
            .try_proxy_from_env(false)
            .timeout_connect(std::time::Duration::from_secs(10))
            .timeout_read(std::time::Duration::from_secs(20))
            .build()
            .get(url)
            .call()
            .map_err(|e| e.to_string())?;
        let mut bytes = Vec::new();
        response
            .into_reader()
            .take(MAX_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        Ok(bytes)
    })
}

/// Content-addressed URLs avoid repeatedly sending large base64 payloads over IPC.
pub fn web_url(bytes: &[u8]) -> Option<String> {
    mime(bytes)?;
    let hash = digest(bytes);
    let mut sources = SOURCES
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if !sources.contains_key(&hash) {
        // Keep the original bytes only while the app is using the corresponding
        // web assets. The page models already retain their own originals too.
        sources.insert(hash.clone(), Arc::from(bytes));
    }
    drop(sources);
    Some(format!("https://hebnix-ui.app/thumbnail/{hash}"))
}

pub fn web_image(hash: &str) -> Option<(&'static str, Vec<u8>)> {
    if hash.len() != 64 || !hash.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let key = format!("content-v1|{hash}");
    let bytes = cached(&key, || {
        SOURCES
            .get_or_init(Default::default)
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(hash)
            .map(|bytes| bytes.to_vec())
            .ok_or_else(|| "Image source is unavailable".into())
    })
    .ok()?;
    Some((mime(&bytes)?, bytes))
}

pub fn uri_bytes(uri: &str) -> Option<Vec<u8>> {
    if let Some(hash) = uri.strip_prefix("https://hebnix-ui.app/thumbnail/") {
        return web_image(hash).map(|(_, bytes)| bytes);
    }
    use base64::Engine;
    let (_, encoded) = uri.split_once(',')?;
    base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .ok()
}

pub fn clear() -> Result<(), String> {
    clear_at(&crate::config::base_dir())
}

fn clear_at(base: &Path) -> Result<(), String> {
    let _lock = FILES.write().unwrap_or_else(|e| e.into_inner());
    let mut roots = vec![
        base.join("cache/thumbnails"),
        base.join("cache/previews"),
        base.join("plugins/cache/workshop_map_loader/thumbs"),
    ];
    // Earlier releases kept catalog thumbnails beside downloaded patch ZIPs.
    // Remove only the thumbnail subfolders, preserving downloads and metadata.
    if let Ok(kinds) = std::fs::read_dir(base.join("plugins/cache/patcher_catalog")) {
        roots.extend(kinds.flatten().map(|kind| kind.path().join("thumbnails")));
    }
    for root in roots.iter().filter(|root| root.exists()) {
        let base = base.canonicalize().map_err(|e| e.to_string())?;
        let resolved = root.canonicalize().map_err(|e| e.to_string())?;
        if resolved == base
            || !resolved.starts_with(&base)
            || std::fs::symlink_metadata(&root)
                .map_err(|e| e.to_string())?
                .file_type()
                .is_symlink()
        {
            return Err("Thumbnail cache is outside the application data directory".into());
        }
    }
    for root in roots.iter().filter(|root| root.exists()) {
        std::fs::remove_dir_all(root).map_err(|e| e.to_string())?;
    }
    GENERATION.fetch_add(1, Ordering::AcqRel);
    Ok(())
}

#[derive(Clone)]
enum Load {
    Pending,
    Ready(Arc<[u8]>),
    Failed(std::time::Instant, String),
}
#[derive(Default)]
struct Loader {
    images: Arc<Mutex<HashMap<String, Load>>>,
    revision: Arc<AtomicU64>,
}

pub fn install(ctx: &eframe::egui::Context) {
    ctx.add_bytes_loader(Arc::new(Loader::default()));
}

impl eframe::egui::load::BytesLoader for Loader {
    fn id(&self) -> &str {
        "hebnix-persistent-images"
    }
    fn load(&self, ctx: &eframe::egui::Context, uri: &str) -> eframe::egui::load::BytesLoadResult {
        use eframe::egui::load::{BytesPoll, LoadError};
        if !uri.starts_with("https://")
            && !uri.starts_with("http://")
            && !uri.starts_with("file://")
        {
            return Err(LoadError::NotSupported);
        }
        let mut images = self.images.lock().unwrap_or_else(|e| e.into_inner());
        match images.get(uri) {
            Some(Load::Ready(bytes)) => {
                return Ok(BytesPoll::Ready {
                    size: None,
                    bytes: bytes.clone().into(),
                    mime: mime(bytes).map(str::to_owned),
                });
            }
            Some(Load::Pending) => return Ok(BytesPoll::Pending { size: None }),
            Some(Load::Failed(at, error)) if at.elapsed().as_secs() < 3 => {
                return Err(LoadError::Loading(error.clone()));
            }
            _ => {}
        }
        images.insert(uri.to_owned(), Load::Pending);
        let (images, revision, started, ctx, uri) = (
            self.images.clone(),
            self.revision.clone(),
            self.revision.load(Ordering::Acquire),
            ctx.clone(),
            uri.to_owned(),
        );
        std::thread::spawn(move || {
            let result = if let Some(hash) = uri.strip_prefix("https://hebnix-ui.app/thumbnail/") {
                web_image(hash)
                    .map(|(_, bytes)| bytes)
                    .ok_or_else(|| "Thumbnail not found".into())
            } else if uri.starts_with("file://") {
                url::Url::parse(&uri)
                    .ok()
                    .and_then(|url| url.to_file_path().ok())
                    .ok_or_else(|| "Invalid image file URL".to_owned())
                    .and_then(|path| file(&path))
            } else {
                download(&uri)
            };
            if revision.load(Ordering::Acquire) == started {
                let state = match result {
                    Ok(bytes) => Load::Ready(bytes.into()),
                    Err(error) => Load::Failed(std::time::Instant::now(), error),
                };
                images
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(uri, state);
            }
            ctx.request_repaint();
        });
        Ok(BytesPoll::Pending { size: None })
    }
    fn forget(&self, uri: &str) {
        self.images
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(uri);
    }
    fn forget_all(&self) {
        self.revision.fetch_add(1, Ordering::AcqRel);
        self.images
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }
    fn byte_size(&self) -> usize {
        self.images
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .map(|state| match state {
                Load::Ready(bytes) => bytes.len(),
                _ => 0,
            })
            .sum()
    }
    fn has_pending(&self) -> bool {
        self.images
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .any(|state| matches!(state, Load::Pending))
    }
}

