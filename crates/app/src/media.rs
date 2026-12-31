//! Thumbnail and system icon cache, one per app, shared by all tabs and windows.
//!
//! - Thumbnails: 3–6 background threads read via `Fs::read` and decode with `arke_core::thumbs`.
//!   Each result is also kept compressed ([`arke_core::thumb_cache`]) in memory, so
//!   seeing it again costs a 0.1–0.2 ms decode instead of reading the original.
//! - System icons: up to 3 background threads (each COM STA), only for `.exe`, `.lnk`, `.ico`.
//! - Folder previews, videos and PDFs: 2–4 at a time ([`crate::thumb_host::hosts`]).
//! - Both only on local fixed drives (cached per drive letter; the check itself runs in the
//!   background).
//! - The visible tab calls [`MediaStore::want`] every frame with visible items first; requests
//!   scrolled away are dropped before work starts (`arke_core::loader`).
//! - Decoded images have a small budget: least recently used ones are freed and removed from the GPU
//!   atlas, but never the ones on screen or one page around it. Scrolling back decodes them again
//!   from the compressed copy, on the UI thread while it fits in a few milliseconds.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, LazyLock, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use arke_core::Entry;
use arke_core::filetype::{
    MAX_THUMBNAIL_SOURCE, can_host_thumbnail, can_pdf_thumbnail, can_svg_thumbnail, can_thumbnail, wants_system_icon,
    wants_type_icon,
};
use arke_core::loader::Loader;
use arke_core::thumb_cache::{ThumbCache, ThumbKey};
use arke_core::thumbs::{SOURCE_SIZES, THUMBNAIL_SIZE, Thumbnail, ThumbnailDecoder};
use gpui::{App, AppContext, Context, Entity, Global, RenderImage, Task};
use parking_lot::Mutex;

use crate::explorer::Services;

/// System icon pixel size in lists. The grid loads larger ones ([`MediaKey::icon_at`]).
pub(crate) const SYSTEM_ICON_SIZE: u32 = 64;
/// Path of a type icon's key: `*` can't be in a file name, so it never names a file.
const TYPE_ICON_PREFIX: &str = "*.";
/// Decoded pixel bytes kept beyond what is on screen and a page around it. A 192px thumbnail is
/// about 150 KB, so roughly 100 fit; the compressed copies cover the rest.
const CACHE_BUDGET: usize = 16 * 1024 * 1024;
/// Compressed thumbnails in memory: 5–15 KB each, so several thousand.
const COMPRESSED_BUDGET: usize = 48 * 1024 * 1024;
/// Time per frame for decoding compressed thumbnails on the UI thread (the rest go to the loader).
const SYNC_DECODE: Duration = Duration::from_millis(3);

/// Thumbnails the background loader was asked for (tests).
#[cfg(test)]
pub(crate) static THUMBNAIL_LOADS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

/// Compressed thumbnails shared in memory by every window.
fn thumb_cache() -> &'static ThumbCache {
    static CACHE: OnceLock<ThumbCache> = OnceLock::new();
    CACHE.get_or_init(|| ThumbCache::new(COMPRESSED_BUDGET))
}

#[cfg(test)]
pub(crate) fn thumbnail_cache_memory_bytes() -> usize {
    thumb_cache().memory_bytes()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum MediaKind {
    Thumbnail,
    FolderPreview,
    SystemIcon,
    /// Windows shell artwork: video frames, album covers and codec-backed photos.
    Video,
    /// A PDF's first page, rendered by Windows in process (the same renderer as the preview).
    Pdf,
}

impl MediaKind {
    /// A picture of the content (shown like a photo), not an icon.
    pub(crate) const fn is_picture(self) -> bool {
        matches!(self, Self::Thumbnail | Self::Video | Self::Pdf)
    }
}

/// File path plus mtime and size: an edited file gets a new key and never a stale thumbnail.
/// Thumbnails also carry the size they are decoded at (one of [`SOURCE_SIZES`]).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct MediaKey {
    pub(crate) path: PathBuf,
    modified: Option<SystemTime>,
    size: u64,
    pub(crate) kind: MediaKind,
    /// Longest side to decode a thumbnail at, or its width with `wall`; for a file's own icon in
    /// the grid, the size to load it at; 0 for other system icons.
    px: u32,
    /// A photo for the Pictures view, sized and cut for its column.
    wall: bool,
}

/// Per extension: whether the registered icon is the file itself (so no type icon exists), as
/// far as the background lookup ([`start_icon_probe`]) has found out; `false` until it answers.
#[derive(Default)]
struct PerFileIcons {
    known: HashMap<String, bool>,
    asked: HashSet<String>,
}

static PER_FILE_ICONS: LazyLock<Mutex<PerFileIcons>> = LazyLock::new(Mutex::default);
static PROBE: OnceLock<flume::Sender<String>> = OnceLock::new();

fn icon_is_per_file(ext: &str) -> bool {
    let mut state = PER_FILE_ICONS.lock();
    if let Some(&known) = state.known.get(ext) {
        return known;
    }
    if let Some(probe) = PROBE.get()
        && state.asked.insert(ext.to_owned())
    {
        let _ = probe.send(ext.to_owned());
    }
    drop(state);
    false
}

/// Starts the thread that reads the `DefaultIcon` registered for each extension asked about
/// (`source`; the registry is never read on the UI thread). `changed` runs after answers
/// arrived, so views ask for the right icons.
pub(crate) fn start_icon_probe(
    source: impl Fn(&str) -> Option<String> + Send + 'static,
    changed: impl Fn() + Send + 'static,
) {
    let (tx, rx) = flume::unbounded::<String>();
    if PROBE.set(tx).is_err() {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("icon-probe".into())
        .spawn(move || {
            while let Ok(ext) = rx.recv() {
                let per_file = source(&ext)
                    .is_some_and(|icon| arke_core::filetype::default_icon_is_the_file(&icon));
                PER_FILE_ICONS.lock().known.insert(ext, per_file);
                changed();
            }
        });
    if let Err(e) = spawned {
        log::warn!("icon probe thread: {e}");
    }
}

impl MediaKey {
    /// Whether (and which) media this item needs, with thumbnails at the default size. With
    /// `thumbnails` false (Details view) only system icons.
    pub(crate) fn for_entry(dir: &Path, entry: &Entry, thumbnails: bool) -> Option<Self> {
        Self::sized(dir, entry, thumbnails.then_some(THUMBNAIL_SIZE))
    }

    /// Like [`Self::for_entry`], with thumbnails decoded at `thumbnail_px` (`None`: no
    /// thumbnails). `entry.name` may be a nested tree row's relative path.
    pub(crate) fn sized(dir: &Path, entry: &Entry, thumbnail_px: Option<u32>) -> Option<Self> {
        Self::with_path(|| dir.join(&*entry.name), entry, thumbnail_px)
    }

    /// Key for the file at `path` (whose listing entry is `entry`).
    pub(crate) fn at(path: PathBuf, entry: &Entry, thumbnail_px: Option<u32>) -> Option<Self> {
        Self::with_path(|| path, entry, thumbnail_px)
    }

    fn with_path(
        path: impl FnOnce() -> PathBuf,
        entry: &Entry,
        thumbnail_px: Option<u32>,
    ) -> Option<Self> {
        if wants_type_icon(entry)
            && !entry.is_cloud_placeholder()
            && icon_is_per_file(entry.extension())
        {
            // The registered icon is the file's own (`%1`): ask for this file, like `.ico`. Not
            // for an online-only cloud file: reading it would download it.
            return Some(Self {
                path: path(),
                modified: entry.modified,
                size: entry.size,
                kind: MediaKind::SystemIcon,
                px: 0,
                wall: false,
            });
        }
        if let Some(key) = Self::type_icon(entry) {
            return Some(key);
        }
        let (kind, px) = if wants_system_icon(entry) {
            (MediaKind::SystemIcon, 0)
        } else if can_host_thumbnail(entry) {
            (MediaKind::Video, thumbnail_px?)
        } else if can_pdf_thumbnail(entry) {
            (MediaKind::Pdf, thumbnail_px?)
        } else {
            (
                MediaKind::Thumbnail,
                thumbnail_px.filter(|_| can_thumbnail(entry) || can_svg_thumbnail(entry))?,
            )
        };
        Some(Self {
            path: path(),
            modified: entry.modified,
            size: entry.size,
            kind,
            px,
            wall: false,
        })
    }

    /// Key for the icon Windows has for `entry`'s type ([`wants_type_icon`]): one per
    /// extension, shared by every file of that type. Reads no file, so also for folders where
    /// thumbnails and file icons aren't loaded (network shares).
    pub(crate) fn type_icon(entry: &Entry) -> Option<Self> {
        (entry.kind == arke_core::EntryKind::File && entry.extension() == "zip"
            || wants_type_icon(entry)
                && (entry.is_cloud_placeholder() || !icon_is_per_file(entry.extension())))
        .then(|| Self {
            path: PathBuf::from(format!("{TYPE_ICON_PREFIX}{}", entry.extension())),
            modified: None,
            size: 0,
            kind: MediaKind::SystemIcon,
            px: 0,
            wall: false,
        })
    }

    /// The key for the icon grid, whose pictures are `px` large: a file's own icon is loaded large
    /// enough to fill the same room. Other keys stay as they are (a type's icon always comes as
    /// large as Windows has it).
    pub(crate) fn icon_at(self, px: u32) -> Self {
        if self.kind != MediaKind::SystemIcon || self.type_icon_extension().is_some() {
            return self;
        }
        Self { px: if px <= 128 { 128 } else { 256 }, ..self }
    }

    /// The key for the same photo in the Pictures view, in a column `width` pixels wide.
    pub(crate) fn on_wall(self, width: u32) -> Self {
        Self { px: width, wall: true, ..self }
    }

    /// A local folder preview in the icon grid, independently of the photo load queue.
    pub(crate) fn folder_preview(
        dir: &Path,
        entry: &Entry,
        thumbnail_px: Option<u32>,
    ) -> Option<Self> {
        if thumbnail_px.is_none()
            || entry.kind != arke_core::EntryKind::Dir
            || entry.is_cloud_placeholder()
        {
            return None;
        }
        Some(Self {
            path: dir.join(&*entry.name),
            modified: entry.modified,
            size: 0,
            kind: MediaKind::FolderPreview,
            px: 128,
            wall: false,
        })
    }

    /// The extension of a [`Self::type_icon`] key.
    fn type_icon_extension(&self) -> Option<&str> {
        self.path.to_str()?.strip_prefix(TYPE_ICON_PREFIX)
    }

    fn thumb_key(&self) -> ThumbKey {
        ThumbKey {
            path: self.path.clone(),
            modified: self.modified,
            size: self.size,
            px: self.px,
            wall: self.wall,
        }
    }
}

enum MediaEvent {
    Loaded(MediaKey, Option<PreparedImage>),
    /// The thumbnail host couldn't be asked: nothing is kept, so the item is asked again the next
    /// time it's wanted (by then the host may start).
    Unavailable(MediaKey),
    LocalDisk(PathBuf, bool),
}

struct GlobalMedia(Entity<MediaStore>);

// Shared by size workers across tabs. No timer or notification when idle.
static BUSY: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);
pub(crate) fn navigation() {
    static LAST: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);
    if let Ok(mut last) = LAST.lock()
        && last
            .replace(Instant::now())
            .is_some_and(|t| t.elapsed() < Duration::from_millis(240))
    {
        interaction();
    }
}
pub(crate) fn interaction() {
    if let Ok(mut last) = BUSY.lock() {
        *last = Some(Instant::now());
    }
}
pub(crate) fn yield_background(cancel: &std::sync::atomic::AtomicBool) {
    // Bound the wait even during continuous scrolling.
    for _ in 0..10 {
        if cancel.load(std::sync::atomic::Ordering::Relaxed)
            || !BUSY
                .lock()
                .is_ok_and(|last| last.is_some_and(|t| t.elapsed() < Duration::from_millis(110)))
        {
            return;
        }
        std::thread::sleep(Duration::from_millis(16));
    }
}

impl Global for GlobalMedia {}

/// Identifies one view into an immutable listing. A weak reference prevents
/// pointer reuse without retaining a previous folder or any rendered images.
pub(crate) struct MediaPage {
    pub entries: std::sync::Weak<Vec<Entry>>,
    pub dir: PathBuf,
    pub range: std::ops::Range<usize>,
    pub px: Option<u32>,
    /// Size of the grid's pictures, for programs' own icons; `None` in lists.
    pub icon_px: Option<u32>,
    /// Column width of the Pictures view.
    pub wall: Option<u32>,
    pub allowed: bool,
    pub backwards: bool,
    pub slots: Vec<Option<usize>>,
}

pub(crate) struct MediaStore {
    pub page: Option<MediaPage>,
    main_visible: usize,
    services: Services,
    /// `None` means loading failed (not retried until the file changes)
    cache: HashMap<MediaKey, Option<Arc<RenderImage>>>,
    // Never retain an image for animation. The cache owns it until eviction.
    arrivals: HashMap<usize, Instant>,
    // Conservative hint. An evicted size may cause an extra probe, never a false miss.
    seen_sizes: [bool; SOURCE_SIZES.len()],
    /// Recency order (oldest first)
    order: VecDeque<MediaKey>,
    bytes: usize,
    thumbs: Loader<MediaKey>,
    folders: Loader<MediaKey>,
    icons: Loader<MediaKey>,
    videos: Loader<MediaKey>,
    pdfs: Loader<MediaKey>,
    /// Wanted by the main list (in priority order)
    main_wanted: Vec<MediaKey>,
    last_range: Option<Instant>,
    prefetch_limit: usize,
    resume_prefetch: Option<gpui::Task<()>>,
    /// Wanted by the side column (column view's parent), queued after the main list
    side_wanted: Vec<MediaKey>,
    filmstrip: Option<(gpui::EntityId, Vec<MediaKey>)>,
    local_disk: HashMap<PathBuf, bool>,
    local_pending: HashSet<PathBuf>,
    tx: flume::Sender<MediaEvent>,
    _task: Task<()>,
}

/// Drive root (`C:\`); `None` for UNC or relative paths (never thumbnailed).
fn drive_root(path: &Path) -> Option<PathBuf> {
    match path.components().next()? {
        Component::Prefix(p) if matches!(p.kind(), std::path::Prefix::Disk(_)) => Some(
            PathBuf::from(format!("{}\\", p.as_os_str().to_string_lossy())),
        ),
        _ => None,
    }
}

// Prepare pixels on the loader thread before queueing a UI update.
struct PreparedImage {
    image: Arc<RenderImage>,
    bytes: usize,
}

fn prepare(t: Thumbnail) -> Option<PreparedImage> {
    let bytes = t.rgba.len();
    Some(PreparedImage { image: to_render_image(t)?, bytes })
}

pub(crate) fn to_render_image(t: Thumbnail) -> Option<Arc<RenderImage>> {
    let mut bgra = t.rgba;
    for p in bgra.as_chunks_mut::<4>().0 {
        let [r, g, b, alpha] = *p;
        *p = [b, g, r, alpha];
    }
    let buffer = image::RgbaImage::from_raw(t.width, t.height, bgra)?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])))
}

impl MediaStore {
    /// Get the global media cache, creating it on first use.
    pub(crate) fn global(services: &Services, cx: &mut App) -> Entity<Self> {
        if let Some(g) = cx.try_global::<GlobalMedia>() {
            return g.0.clone();
        }
        let services = services.clone();
        let store = cx.new(|cx| Self::new(services, cx));
        cx.set_global(GlobalMedia(store.clone()));
        store
    }

    #[allow(clippy::too_many_lines, reason = "one short loader per kind of media")]
    fn new(services: Services, cx: &mut Context<Self>) -> Self {
        let (tx, rx) = flume::unbounded::<MediaEvent>();
        let thumbs = {
            let svg = cx.svg_renderer();
            let fs = Arc::clone(&services.fs);
            let tx = tx.clone();
            // Leave headroom for navigation and file transfers. Big decodes
            // still share the single memory gate in arke_core::thumbs.
            let workers = std::thread::available_parallelism()
                .map_or(3, |n| (n.get() * 3 / 4).clamp(3, 12));
            Loader::with_worker_state("thumbnail", workers, move |decoder: &ThumbnailDecoder, key: &MediaKey| {
                #[cfg(test)]
                THUMBNAIL_LOADS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if key.path.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg")) {
                    let art = crate::explorer::svg_thumbnail(&*fs, &svg, &key.path, key.size, key.px)
                        .map(|image| PreparedImage { bytes: image_bytes(&image), image });
                    let _ = tx.send(MediaEvent::Loaded(key.clone(), art));
                    return;
                }
                let thumb = thumb_cache().load(&key.thumb_key(), || {
                    fs.read(&key.path, MAX_THUMBNAIL_SOURCE)
                        .ok()
                        .and_then(|bytes| {
                            let px = key.px.max(1);
                            if key.wall {
                                decoder.decode_wall(&bytes, px).ok()
                            } else {
                                decoder.decode(&bytes, px).ok()
                            }
                        })
                });
                let _ = tx.send(MediaEvent::Loaded(key.clone(), thumb.and_then(prepare)));
            })
        };
        let folders = {
            let fs = Arc::clone(&services.fs);
            let shell = Arc::clone(&services.shell);
            let tx = tx.clone();
            Loader::with_worker_state("folder-preview", crate::thumb_host::hosts(), move |decoder: &ThumbnailDecoder, key: &MediaKey| {
                let preview = fs.read_dir(&key.path).ok().and_then(|entries| {
                    let mut fallback = None;
                    let mut attempts = 0;
                    for entry in entries.take(24).filter_map(Result::ok) {
                        if entry.kind != arke_core::EntryKind::File
                            || entry.is_hidden()
                            || entry.is_cloud_placeholder()
                        {
                            continue;
                        }
                        if fallback.is_none() || entry.extension() == "pdf" {
                            fallback = Some(entry.extension().to_owned());
                        }
                        if attempts < 2 && can_thumbnail(&entry) {
                            attempts += 1;
                            // Kept under the photo's own time and size, so a folder seen before
                            // shows at once and an edited photo is read again.
                            let photo = ThumbKey {
                                path: key.path.join(&*entry.name),
                                modified: entry.modified,
                                size: entry.size,
                                px: key.px,
                                wall: false,
                            };
                            let thumb = thumb_cache().load(&photo, || {
                                let data = fs.read(&photo.path, MAX_THUMBNAIL_SOURCE).ok()?;
                                decoder.decode(&data, key.px).ok()
                            });
                            if thumb.is_some() {
                                return thumb;
                            }
                        }
                    }
                    let extension = fallback?;
                    shell.type_icon(&extension).or_else(|| {
                        // A document silhouette still indicates that an unregistered file is inside.
                        let size = 24u32;
                        let mut art = image::RgbaImage::new(size, size);
                        for (x, y, pixel) in art.enumerate_pixels_mut() {
                            if (4..20).contains(&x)
                                && (2..23).contains(&y)
                                && !(x > 14 && y < x - 12)
                            {
                                *pixel = image::Rgba(
                                    if (7..17).contains(&x) && matches!(y, 10 | 14 | 18) {
                                        [150, 165, 180, 255]
                                    } else {
                                        [240, 245, 250, 255]
                                    },
                                );
                            }
                        }
                        Some(Thumbnail {
                            width: size,
                            height: size,
                            rgba: art.into_raw(),
                        })
                    })
                });
                let _ = tx.send(MediaEvent::Loaded(key.clone(), preview.and_then(prepare)));
            })
        };
        let icons = {
            let shell = Arc::clone(&services.shell);
            let tx = tx.clone();
            Loader::new("system-icon", 3, move |key: &MediaKey| {
                let icon = match key.type_icon_extension() {
                    Some(ext) => shell.type_icon(ext),
                    None => shell.file_icon(&key.path, key.px.max(SYSTEM_ICON_SIZE)),
                };
                let _ = tx.send(MediaEvent::Loaded(key.clone(), icon.and_then(prepare)));
            })
        };
        let videos = {
            let shell = Arc::clone(&services.shell);
            let tx = tx.clone();
            // Videos Windows had no thumbnail for: not asked again this run (each try can take
            // seconds, and a broken file stays broken). A changed file has a new key. Not when the
            // host couldn't be asked at all: that's not the file's doing.
            let failed: Arc<parking_lot::Mutex<HashSet<ThumbKey>>> = Arc::default();
            // As many at a time as there are hosts, each making one.
            Loader::new("video-thumbnail", crate::thumb_host::hosts(), move |key: &MediaKey| {
                let thumb_key = key.thumb_key();
                let thumb = if failed.lock().contains(&thumb_key) {
                    None
                } else {
                    let mut unavailable = false;
                    let made = thumb_cache().load(&thumb_key, || {
                        shell
                            .video_thumbnail(&key.path, key.px.max(1))
                            .unwrap_or_else(|_| {
                                unavailable = true;
                                None
                            })
                    });
                    if unavailable {
                        let _ = tx.send(MediaEvent::Unavailable(key.clone()));
                        return;
                    }
                    if made.is_none() {
                        failed.lock().insert(thumb_key);
                    }
                    made
                };
                let _ = tx.send(MediaEvent::Loaded(key.clone(), thumb.and_then(prepare)));
            })
        };
        let pdfs = {
            let shell = Arc::clone(&services.shell);
            let tx = tx.clone();
            // Rendered in the thumbnail host, like videos: a damaged file can stall or crash the
            // renderer, and the host is ended after a timeout. A failed or unsupported file
            // (encrypted, damaged) stays a type icon: the store remembers the `None`. A host that
            // can't be asked at all says nothing about the file, so nothing is remembered.
            Loader::new("pdf-thumbnail", crate::thumb_host::hosts(), move |key: &MediaKey| {
                let mut unavailable = false;
                let thumb = thumb_cache().load(&key.thumb_key(), || {
                    shell
                        .pdf_thumbnail(&key.path, key.px.max(1))
                        .unwrap_or_else(|_| {
                            unavailable = true;
                            None
                        })
                });
                if unavailable {
                    let _ = tx.send(MediaEvent::Unavailable(key.clone()));
                    return;
                }
                let _ = tx.send(MediaEvent::Loaded(key.clone(), thumb.and_then(prepare)));
            })
        };
        let task = cx.spawn(async move |this, cx| {
            while let Ok(event) = rx.recv_async().await {
                // Coalesce ready results without waiting for the next thumbnail.
                if this.update(cx, |this, cx| {
                    this.handle(event, cx);
                    for _ in 1..8 {
                        let Ok(next) = rx.try_recv() else { break };
                        this.handle(next, cx);
                    }
                    cx.notify();
                }).is_err() {
                    break;
                }
            }
        });
        Self {
            services,
            cache: HashMap::new(),
            arrivals: HashMap::new(),
            seen_sizes: [false; SOURCE_SIZES.len()],
            order: VecDeque::new(),
            bytes: 0,
            thumbs,
            folders,
            icons,
            videos,
            pdfs,
            page: None,
            main_visible: 0,
            main_wanted: Vec::new(),
            last_range: None,
            prefetch_limit: usize::MAX,
            resume_prefetch: None,
            side_wanted: Vec::new(),
            filmstrip: None,
            local_disk: HashMap::new(),
            local_pending: HashSet::new(),
            tx,
            _task: task,
        }
    }

    fn handle(&mut self, event: MediaEvent, cx: &mut Context<Self>) {
        match event {
            MediaEvent::Loaded(key, thumb) => {
                // Tell the queue the result was taken (it's redone only if evicted and requested
                // again).
                match key.kind {
                    MediaKind::Thumbnail => self.thumbs.acknowledge(&key),
                    MediaKind::FolderPreview => self.folders.acknowledge(&key),
                    MediaKind::SystemIcon => self.icons.acknowledge(&key),
                    MediaKind::Video => self.videos.acknowledge(&key),
                    MediaKind::Pdf => self.pdfs.acknowledge(&key),
                }
                let reveal = crate::motion::enabled()
                    && key.kind.is_picture()
                    && thumb.is_some()
                    && self.get_or_nearby(&key).is_none();
                self.insert(key, thumb, reveal);
                self.evict(cx);
            }
            MediaEvent::Unavailable(key) => {
                match key.kind {
                    MediaKind::Pdf => self.pdfs.acknowledge(&key),
                    _ => self.videos.acknowledge(&key),
                }
                // Asked again with the next change of what's wanted.
            }
            MediaEvent::LocalDisk(root, local) => {
                self.local_pending.remove(&root);
                self.local_disk.insert(root, local);
            }
        }
    }

    /// Show the photo on its first frame. Only the last bit of opacity eases in.
    pub(crate) fn reveal_opacity(&self, image: &Arc<RenderImage>, now: Instant) -> Option<f32> {
        const REVEAL: Duration = Duration::from_millis(55);
        let since = self.arrivals.get(&(Arc::as_ptr(image) as usize))?;
        let elapsed = now.saturating_duration_since(*since);
        (elapsed < REVEAL && crate::motion::enabled()).then(|| {
            let progress = elapsed.as_secs_f32() / REVEAL.as_secs_f32();
            0.65 + 0.35 * crate::motion::ease_out(progress)
        })
    }

    fn insert(&mut self, key: MediaKey, thumb: Option<PreparedImage>, reveal: bool) {
        // Decoded twice, on the spot and in the background: keep the one on screen. Swapping it
        // would leave its texture in video memory.
        if let Some(Some(_)) = self.cache.get(&key) {
            return;
        }
        let size = thumb.as_ref().map_or(0, |t| t.bytes);
        let image = thumb.map(|t| t.image);
        if reveal && let Some(image) = &image {
            self.arrivals.insert(Arc::as_ptr(image) as usize, Instant::now());
        }
        if image.is_some() && key.kind.is_picture()
            && let Some(index) = SOURCE_SIZES.iter().position(|&s| s == key.px)
        {
            self.seen_sizes[index] = true;
        }
        self.bytes += size;
        if self.cache.insert(key.clone(), image).is_none() {
            self.order.push_back(key);
        }
    }

    /// Frees the least recently used decoded images over the budget, except the wanted ones.
    fn evict(&mut self, cx: &mut App) {
        if self.bytes <= CACHE_BUDGET {
            return;
        }
        let wanted: HashSet<&MediaKey> = self.main_wanted.iter()
            .chain(self.side_wanted.iter())
            .chain(self.filmstrip.iter().flat_map(|(_, keys)| keys.iter()))
            .collect();
        let mut kept = VecDeque::new();
        while self.bytes > CACHE_BUDGET {
            let Some(key) = self.order.pop_front() else {
                break;
            };
            if wanted.contains(&key) {
                kept.push_back(key);
                continue;
            }
            if let Some(Some(image)) = self.cache.remove(&key) {
                self.arrivals.remove(&(Arc::as_ptr(&image) as usize));
                self.bytes = self.bytes.saturating_sub(image_bytes(&image));
                // Remove from every window's GPU atlas; dropping the reference alone leaves the
                // texture in video memory.
                crate::media::drop_image_later(image, cx);
            }
        }
        // Still on screen: back at the old end, in the same order.
        while let Some(key) = kept.pop_back() {
            self.order.push_front(key);
        }
    }

    /// Loaded thumbnails and icons (for the benchmark report).
    pub(crate) fn loaded_count(&self) -> usize {
        self.cache.values().filter(|v| v.is_some()).count()
    }

    /// Loaded entries (tests).
    #[cfg(test)]
    pub(crate) fn loaded(&self) -> Vec<(PathBuf, MediaKind)> {
        let mut v: Vec<_> = self
            .cache
            .iter()
            .filter(|(_, img)| img.is_some())
            .map(|(k, _)| (k.path.clone(), k.kind))
            .collect();
        v.sort_by(|a, b| a.0.cmp(&b.0));
        v
    }

    /// Frees every decoded image and forgets what was wanted, like scrolling far away and back.
    /// Used when the last window closes, and by tests.
    pub(crate) fn drop_decoded(&mut self, cx: &mut App) {
        for (_, image) in self.cache.drain() {
            if let Some(image) = image {
                crate::media::drop_image_later(image, cx);
            }
        }
        self.arrivals = HashMap::new();
        self.seen_sizes.fill(false);
        self.cache.shrink_to_fit();
        self.order = VecDeque::new();
        self.bytes = 0;
        self.page = None;
        self.main_visible = 0;
        self.resume_prefetch = None;
        self.last_range = None;
        self.prefetch_limit = usize::MAX;
        self.main_wanted = Vec::new();
        self.side_wanted = Vec::new();
        self.filmstrip = None;
    }

    /// Decoded bytes held (tests).
    #[cfg(test)]
    pub(crate) const fn decoded_bytes(&self) -> usize {
        self.bytes
    }

    /// With no window open: frees decoded images and the compressed thumbnails; the
    /// next window decodes its own again.
    pub(crate) fn release_all(cx: &mut App) {
        if let Some(store) = cx.try_global::<GlobalMedia>().map(|g| g.0.clone()) {
            store.update(cx, |store, cx| store.drop_decoded(cx));
        }
        thumb_cache().release_memory();
    }

    /// Loaded image (`None` if failed or not loaded yet).
    pub(crate) fn get(&self, key: &MediaKey) -> Option<Arc<RenderImage>> {
        self.cache.get(key).cloned().flatten()
    }

    /// Like [`Self::get`], but while a thumbnail isn't loaded at this size yet, the same file's
    /// thumbnail at the closest other size (after an icon size change the grid keeps its pictures
    /// instead of blinking to type icons).
    pub(crate) fn get_or_nearby(&self, key: &MediaKey) -> Option<Arc<RenderImage>> {
        if let Some(found) = self.cache.get(key) {
            return found.clone();
        }
        if !key.kind.is_picture() {
            return None;
        }
        // In the common single-size case this returns before copying the path.
        let mut sizes = SOURCE_SIZES.into_iter().zip(self.seen_sizes)
            .filter_map(|(px, seen)| (seen && px != key.px).then_some(px));
        let first = sizes.next()?;
        let mut probe = key.clone();
        let mut best = None;
        let mut distance = u32::MAX;
        for px in std::iter::once(first).chain(sizes) {
            let delta = px.abs_diff(key.px);
            if delta < distance {
                probe.px = px;
                if let Some(Some(image)) = self.cache.get(&probe) {
                    best = Some(image);
                    distance = delta;
                }
            }
        }
        best.cloned()
    }

    /// Whether this folder can get thumbnails and system icons. The first time a drive is seen this
    /// returns false, and a redraw follows once the background check finishes (drives are never
    /// probed on the UI thread).
    pub(crate) fn media_allowed(&mut self, dir: &Path) -> bool {
        let Some(root) = drive_root(dir) else {
            return false;
        };
        if let Some(&local) = self.local_disk.get(&root) {
            return local;
        }
        if self.local_pending.insert(root.clone()) {
            let shell = Arc::clone(&self.services.shell);
            let tx = self.tx.clone();
            let spawned = std::thread::Builder::new()
                .name("local-disk".into())
                .spawn(move || {
                    let local = shell.is_local_disk(&root);
                    let _ = tx.send(MediaEvent::LocalDisk(root, local));
                });
            if let Err(err) = spawned {
                log::error!("cannot spawn thread: {err}");
            }
        }
        false
    }

    /// Already probed and known to be a network location (thumbnails there load only with "Show
    /// thumbnails on network locations" on). Still-probing locations count as not remote (redraws
    /// when done).
    pub(crate) fn known_remote(&mut self, dir: &Path) -> bool {
        match drive_root(dir) {
            // Drive letter: probed and not local (mapped network drive)
            Some(root) => self.local_disk.get(&root) == Some(&false),
            // \\server\share is always remote
            None => matches!(
                dir.components().next(),
                Some(Component::Prefix(p))
                    if matches!(p.kind(), std::path::Prefix::UNC(..) | std::path::Prefix::VerbatimUNC(..))
            ),
        }
    }

    /// Items the main list needs now (in priority order). Already cached ones are skipped; ones
    /// with a compressed copy in memory are decoded right away while that stays within a few
    /// milliseconds, so scrolling back shows them in the same frame.
    pub(crate) fn want(&mut self, keys: Vec<MediaKey>, cx: &mut Context<Self>) {
        let visible = keys.len();
        self.want_visible(keys, visible, cx);
    }

    // A compressed hit can cost milliseconds to decode. Only spend frame time
    // on visible items and leave all prefetch work to the background loaders.
    pub(crate) fn want_visible(&mut self, keys: Vec<MediaKey>, visible: usize, cx: &mut Context<Self>) {
        self.page = None;
        if visible == self.main_visible && keys == self.main_wanted {
            return;
        }
        self.main_visible = visible;
        let start = Instant::now();
        let mut decoded = false;
        for key in keys.iter().take(visible) {
            if !key.kind.is_picture() || self.cache.contains_key(key) {
                continue;
            }
            if start.elapsed() > SYNC_DECODE {
                break;
            }
            if let Some(thumb) = thumb_cache()
                .in_memory(&key.thumb_key())
                .and_then(|bytes| arke_core::thumb_cache::decode(&bytes))
            {
                self.insert(key.clone(), prepare(thumb), false);
                decoded = true;
            }
        }
        // Keep a small lead on fast scrolls. Only the replaceable tail waits for
        // quiet, never visible work, filmstrip, transfer or user actions.
        let fast = self
            .last_range
            .replace(start)
            .is_some_and(|prev| start.duration_since(prev) < Duration::from_millis(65));
        self.prefetch_limit = usize::MAX;
        if fast && visible > 0 && keys.len() > visible + 12 {
            interaction();
            self.prefetch_limit = visible + 12;
            if self.resume_prefetch.is_none() {
                self.resume_prefetch = Some(cx.spawn(async move |this, cx| {
                    loop {
                        cx.background_executor()
                            .timer(Duration::from_millis(70))
                            .await;
                        if this
                            .update(cx, |store, _| {
                                if store.prefetch_limit == usize::MAX {
                                    return true;
                                }
                                if store
                                    .last_range
                                    .is_some_and(|t| t.elapsed() < Duration::from_millis(55))
                                {
                                    return false;
                                }
                                store.prefetch_limit = usize::MAX;
                                store.apply_wanted();
                                true
                            })
                            .unwrap_or(true)
                        {
                            break;
                        }
                    }
                    let _ = this.update(cx, |store, _| store.resume_prefetch = None);
                }));
            }
        }
        self.main_wanted = keys;
        self.apply_wanted();
        // Not now: this runs while a window draws, and `drop_image` skips the window being
        // updated, so its GPU atlas would keep every freed thumbnail.
        if decoded {
            let this = cx.entity();
            cx.defer(move |cx| this.update(cx, |this, cx| this.evict(cx)));
        }
    }

    /// Which items of the page were tried and have no picture.
    pub(crate) fn page_failed(&self) -> Vec<bool> {
        self.page.iter().flat_map(|page| &page.slots).map(|slot| {
            slot.and_then(|i| self.cache.get(self.main_wanted.get(i)?)).is_some_and(Option::is_none)
        }).collect()
    }

    /// Resolve the latest worker results even if a redraw reused the same slots.
    pub(crate) fn page_images(&self, page: &MediaPage) -> Vec<Option<Arc<RenderImage>>> {
        page.slots.iter().map(|slot| slot.and_then(|i| self.main_image(i))).collect()
    }

    /// Slot in the original request, before worker queues deduplicate icons.
    pub(crate) fn main_image(&self, slot: usize) -> Option<Arc<RenderImage>> {
        self.main_wanted.get(slot).and_then(|key| self.get_or_nearby(key))
    }

    /// Items for the side column: queued after the main list and never cancel it.
    pub(crate) fn want_side(&mut self, keys: Vec<MediaKey>) {
        if keys == self.side_wanted {
            return;
        }
        self.side_wanted = keys;
        self.apply_wanted();
    }

    /// Quick Look shares the existing thumbnail workers without replacing the
    /// file grid's requests. A closing window only releases its own strip.
    pub(crate) fn want_filmstrip(&mut self, owner: gpui::EntityId, keys: Vec<MediaKey>) {
        if keys.is_empty() {
            if self.filmstrip.as_ref().is_none_or(|(id, _)| *id != owner) {
                return;
            }
            self.filmstrip = None;
        } else {
            if self.filmstrip.as_ref().is_some_and(|(id, old)| *id == owner && *old == keys) {
                return;
            }
            self.filmstrip = Some((owner, keys));
        }
        self.apply_wanted();
    }

    fn apply_wanted(&mut self) {
        let mut seen = HashSet::with_capacity(
            self.main_wanted.len().min(self.prefetch_limit) + self.side_wanted.len(),
        );
        // Each source already skips unchanged requests. Borrow the originals
        // instead of cloning a second list of every visible and prefetched path.
        let keys = self.filmstrip.iter().flat_map(|(_, keys)| keys.iter())
            .chain(self.main_wanted.iter().take(self.prefetch_limit))
            .chain(self.side_wanted.iter());
        let (mut thumbs, mut icons, mut videos, mut pdfs) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let mut folders = Vec::new();
        let mut recent = Vec::with_capacity(self.cache.len().min(self.main_wanted.len()));
        for key in keys {
            if !seen.insert(key) {
                continue;
            }
            if let Some(image) = self.cache.get(key) {
                if image.is_some() {
                    recent.push(key);
                } else {
                    seen.remove(key);
                }
                continue;
            }
            match key.kind {
                MediaKind::Thumbnail => thumbs.push(key.clone()),
                MediaKind::FolderPreview => folders.push(key.clone()),
                MediaKind::SystemIcon => icons.push(key.clone()),
                MediaKind::Video => videos.push(key.clone()),
                MediaKind::Pdf => pdfs.push(key.clone()),
            }
        }
        self.thumbs.set_wanted(thumbs);
        self.folders.set_wanted(folders);
        self.icons.set_wanted(icons);
        self.videos.set_wanted(videos);
        self.pdfs.set_wanted(pdfs);
        // Move used entries to the recent end so visible thumbnails aren't evicted.
        // One pass over the eviction queue instead of a full search per visible image.
        // When the entire cache is hot there are no older entries to move
        // ahead of it. Keep its existing order without cloning all the paths.
        if !recent.is_empty() && recent.len() != self.order.len() {
            self.order.retain(|key| !seen.contains(key));
            self.order.extend(recent.into_iter().cloned());
        }
    }
}

fn image_bytes(image: &RenderImage) -> usize {
    let size = image.size(0);
    (size.width.0 as usize) * (size.height.0 as usize) * 4
}

/// Frees `image` from every window's GPU atlas once the update under way is done. GPUI leaves out
/// the window it is updating, and nearly everything runs inside one (rendering, key and mouse
/// handlers), so dropping it right away kept that window's copy in video memory: the preview pane
/// kept every picture it had shown, about 7 MB each.
pub(crate) fn drop_image_later(image: Arc<RenderImage>, cx: &mut App) {
    cx.defer(move |cx| cx.drop_image(image, None));
}
