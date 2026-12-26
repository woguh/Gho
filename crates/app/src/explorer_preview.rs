//! Preview: the side preview pane and Quick Look on Space (like macOS).
//!
//! Both show the item under the cursor.
//! - Images: decoded in the background to 1600 px on the long side (own decoder, no third-party
//!   thumbnail handlers).
//! - Text and code: first 64 KB with encoding detection (UTF-8, UTF-16, legacy system code pages
//!   like Big5); binary-looking files are skipped. Code gets line numbers and basic highlighting
//!   (`arke_core::highlight`); Markdown is parsed (`arke_core::markdown`) and laid out like GitHub.
//! - PDFs: rendered by Windows (`win_pdf.rs`), sized for the space in device pixels. The pane
//!   scrolls through every page (`explorer_pdf_pane.rs`), Quick Look turns them (Left/Right, Page
//!   Up/Down, Home/End). Recent Quick Look pages share a bounded cache across tabs.
//! - SVG: rendered with GPUI's own SVG renderer (the same resvg that draws Gho's icons) to an
//!   image; no third-party handlers.
//! - Plain `.gz` (one compressed file, not `.tar.gz`): the inner file's name and uncompressed size,
//!   and its text when it is small text. Only the header, the size field and the first 64 KB are
//!   read.
//! - Archives: list the contents without extracting (zip reads only the central directory, tar
//!   stops at a limit).
//! - Folders: list the contents (in column view the third column is the next level; clicking enters
//!   and selects).
//! - Office Open XML (`explorer_office.rs`): Word text with basic structure, Excel sheets as a grid
//!   (Quick Look switches sheets), PowerPoint's embedded thumbnail and every slide's text in the
//!   pane, slide text cards in Quick Look (page keys turn slides). Parsed by Gho itself; no
//!   Office or preview handlers.
//! - Fonts (`explorer_font.rs`): the letters and a sample sentence, drawn from the file without
//!   installing it.
//! - Anything else: large icon and details.
//!
//! Quick Look is a card over the dimmed window, sized from the window: a title bar (name, details,
//! Open, Open with, Close), the content on a stage (images and PDF pages edge to edge, text like an
//! editor), and a bottom bar with key hints and the item's position.
//!
//! Reading and decoding run on background threads. Fast cursor movement is debounced and stale
//! results dropped.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use arke_core::archive::{ArchiveListing, archive_kind};
use arke_core::filetype::{FileKind, file_kind};
use arke_core::format::{format_size, type_label};
use arke_core::highlight::Token;
use arke_core::text::{TextEncoding, decode_text};
use arke_core::{Entry, Fs};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use arke_core::exif::PhotoInfo;
use gpui::{
    AnyElement, Bounds, ClickEvent, Context, DispatchPhase, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ObjectFit, Pixels, Point, RenderImage, ScrollEvent, SharedString,
    Window, anchored, canvas, deferred, div, img, point, prelude::*, px,
};
use rust_i18n::t;

use super::{AppEvent, Explorer, kind_icon, kind_icon_for_extension, spawn_thread};
use office::{SlidesView, WorkbookView, load_office};

#[path = "explorer_font.rs"]
mod font;
#[path = "explorer_office.rs"]
mod office;
#[path = "explorer_pdf_pane.rs"]
mod pdf_pane;
use crate::a11y::A11yExt as _;
use crate::shell::Shell;
use crate::theme::{self, UiFont as _};
pub(crate) use pdf_pane::RenderedPage;

/// Delay after the cursor stops before reading, so holding an arrow key doesn't read every row. The
/// test clock doesn't advance on its own, so tests skip the delay.
#[cfg(not(test))]
const PREVIEW_DELAY: Duration = Duration::from_millis(80);
#[cfg(test)]
const PREVIEW_DELAY: Duration = Duration::ZERO;
/// Only draw the loading skeleton after this long; most items finish first, so it doesn't flicker.
const LOADING_GRACE: Duration = Duration::from_millis(250);
/// Skeleton pulse period
const SKELETON_PULSE: Duration = Duration::from_millis(1200);
/// Long side of image previews
const IMAGE_SIDE: u32 = 1600;
/// Bytes read for text previews
const TEXT_HEAD: u64 = 64 * 1024;
/// Max lines in text previews
const TEXT_LINES: usize = 400;
/// Max folder preview entries (beyond that only the total is shown)
const FOLDER_ITEMS: usize = 500;
/// Max archive preview entries
const ARCHIVE_ITEMS: usize = 300;

/// One text preview line: the text and its highlight ranges (byte offsets within the line).
pub(crate) struct CodeLine {
    pub(crate) text: SharedString,
    pub(crate) marks: Vec<(std::ops::Range<usize>, Token)>,
}

/// Split text into lines and distribute highlight ranges per line (multi-line comments and strings
/// are marked on each line).
fn split_lines(text: &str, marks: &[(std::ops::Range<usize>, Token)]) -> Vec<CodeLine> {
    let mut lines = Vec::new();
    let mut next = 0;
    for (start, end) in line_spans(text).take(TEXT_LINES) {
        // Skip ranges that ended before this line.
        while marks.get(next).is_some_and(|(r, _)| r.end <= start) {
            next += 1;
        }
        let line_marks = marks[next..]
            .iter()
            .take_while(|(r, _)| r.start < end)
            .filter_map(|(r, token)| {
                let s = r.start.max(start) - start;
                let e = r.end.min(end) - start;
                (s < e).then_some((s..e, *token))
            })
            .collect();
        lines.push(CodeLine {
            text: SharedString::from(text[start..end].to_owned()),
            marks: line_marks,
        });
    }
    lines
}

/// The first [`TEXT_LINES`] lines of a Markdown file, joined with `\n` (the layout splits on that),
/// with every hard break ending a line as in [`line_spans`].
fn markdown_lines(text: &str) -> String {
    line_spans(text)
        .take(TEXT_LINES)
        .map(|(start, end)| &text[start..end])
        .collect::<Vec<_>>()
        .join("\n")
}

/// Byte ranges of the lines in `text`, without their breaks. Every hard break DirectWrite knows
/// ends a line, not just `\n`: CRLF, a lone `\r` (old Mac CSV exports), VT, FF, NEL and the Unicode
/// line and paragraph separators. Left inside a line, DirectWrite breaks it into more lines than
/// GPUI's layout reads, and the whole line draws empty.
fn line_spans(text: &str) -> impl Iterator<Item = (usize, usize)> + '_ {
    let mut start = Some(0);
    let mut chars = text.char_indices().peekable();
    std::iter::from_fn(move || {
        let from = start?;
        while let Some((ix, c)) = chars.next() {
            if matches!(
                c,
                '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{85}' | '\u{2028}' | '\u{2029}'
            ) {
                if c == '\r' && chars.next_if(|&(_, n)| n == '\n').is_some() {
                    start = Some(ix + 2);
                } else {
                    start = Some(ix + c.len_utf8());
                }
                return Some((from, ix));
            }
        }
        start = None;
        Some((from, text.len()))
    })
}

pub(crate) enum PreviewBody {
    /// Loading, with the start time (nothing is drawn for the first moment)
    Loading(std::time::Instant),
    Image {
        image: Arc<RenderImage>,
        /// Original size (already rotated per EXIF orientation)
        width: u32,
        height: u32,
        /// Capture info (photos only)
        info: Option<PhotoInfo>,
    },
    /// Text and code: lines with highlight ranges
    Text {
        lines: Arc<Vec<CodeLine>>,
        encoding: TextEncoding,
        /// Set for the text inside a `.gz` file (its details are listed with the file's)
        inner: Option<GzipInner>,
    },
    /// A `.gz` file whose content isn't small text: only what it holds is shown
    Gzip(GzipInner),
    /// A rendered PDF page
    Pdf(PdfView),
    /// Markdown, parsed
    Markdown(Arc<arke_core::markdown::Doc>),
    /// Archive contents
    Archive(Arc<ArchiveListing>),
    /// Folder contents (folders first, natural name order) and total count
    Folder {
        entries: Arc<Vec<Entry>>,
        total: usize,
    },
    /// Word document text
    Document(Arc<arke_core::office::Document>),
    /// Excel workbook: one sheet's grid
    Workbook(WorkbookView),
    /// PowerPoint slides (and the embedded thumbnail for the pane)
    Slides(SlidesView),
    /// A font's letters
    Font(Arc<font::FontSample>),
    /// Nothing to preview (shows a large icon and details)
    Nothing,
    /// Cloud placeholder: content isn't local and reading would trigger a download, so it's skipped
    Cloud,
    /// An archive that can't be listed, with the localized reason (e.g. a RAR on a Windows without
    /// a RAR reader), so it doesn't look like an empty preview
    Unreadable(SharedString),
}

/// What a plain `.gz` file holds.
#[derive(Clone, Debug)]
pub(crate) struct GzipInner {
    /// The name stored in the header, else the file's own name without `.gz`
    pub(crate) name: String,
    /// Uncompressed size, when it can be told
    pub(crate) size: Option<u64>,
}

pub(crate) struct Preview {
    pub(crate) path: PathBuf,
    pub(crate) entry: Entry,
    pub(crate) body: PreviewBody,
}

impl Preview {
    fn is_photo(&self) -> bool {
        matches!(self.body, PreviewBody::Image { .. }) && file_kind(&self.entry) == FileKind::Image
    }
}

/// Content loaded in the background.
pub(crate) enum PreviewData {
    Image {
        image: Arc<RenderImage>,
        /// Original size (already rotated per EXIF orientation)
        width: u32,
        height: u32,
        /// Capture info (photos only)
        info: Option<PhotoInfo>,
    },
    Text {
        lines: Vec<CodeLine>,
        encoding: TextEncoding,
    },
    /// A PDF page rendered for `target`
    Pdf {
        page: u32,
        target: (u32, u32),
        render: PdfPage,
    },
    Markdown(arke_core::markdown::Doc),
    Archive(ArchiveListing),
    /// A `.gz` file, with its content's text when that is small text
    Gzip {
        inner: GzipInner,
        text: Option<(Vec<CodeLine>, TextEncoding)>,
    },
    Folder {
        entries: Vec<Entry>,
        total: usize,
    },
    Document(arke_core::office::Document),
    Workbook(arke_core::office::Workbook),
    Slides {
        deck: arke_core::office::Presentation,
        thumb: Option<Arc<RenderImage>>,
    },
    Font(Box<font::FontSample>),
    Unreadable(String),
    Nothing,
}

/// A rendered PDF page, ready to draw.
#[derive(Clone)]
pub(crate) struct PdfPage {
    pub(crate) image: Arc<RenderImage>,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) pages: u32,
}

/// The PDF page on screen.
pub(crate) struct PdfView {
    pub(crate) page: u32,
    pub(crate) render: PdfPage,
    /// Box (device pixels) the page was rendered for
    target: (u32, u32),
    /// A page (and box) being rendered to replace this one
    pending: Option<(u32, (u32, u32))>,
    /// The pane's own pages, scrolled through
    pane: pdf_pane::PanePages,
    quick_look: pdf_pane::PanePages,
}

/// Where Quick Look goes for a page key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PageTurn {
    Prev,
    Next,
    First,
    Last,
}

/// The page a turn leads to, or `None` at the ends (and for single pages).
pub(crate) const fn turned(page: u32, pages: u32, turn: PageTurn) -> Option<u32> {
    let last = pages.saturating_sub(1);
    let next = match turn {
        PageTurn::Prev if page > 0 => page - 1,
        PageTurn::Next if page < last => page + 1,
        PageTurn::First => 0,
        PageTurn::Last => last,
        _ => return None,
    };
    if next == page { None } else { Some(next) }
}

/// Recently rendered PDF pages (keyed by file identity, page and box), least recently used first.
/// One cache for all tabs: kept per tab, 12 pages each, a few tabs on large pages could hold
/// hundreds of MB. A tab's handle onto it (the pages are only touched on the UI thread).
#[derive(Default)]
pub(crate) struct PdfCache;

thread_local! {
    static PDF_PAGES: std::cell::RefCell<std::collections::VecDeque<(PdfKey, PdfPage)>> =
        std::cell::RefCell::default();
}

/// Pages kept at most, in all tabs together.
const PDF_CACHE: usize = 24;
/// Bytes of pages kept at most (a full-screen page at 200 % is about 30 MB, most are far
/// smaller). The page just rendered stays even when it alone is bigger.
const PDF_CACHE_BYTES: usize = 96 << 20;

/// Bytes a page holds (BGRA).
const fn page_bytes(page: &PdfPage) -> usize {
    (page.width as usize) * (page.height as usize) * 4
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PdfKey {
    path: PathBuf,
    modified: Option<std::time::SystemTime>,
    size: u64,
    page: u32,
    target: (u32, u32),
}

impl PdfKey {
    fn new(path: &Path, entry: &Entry, page: u32, target: (u32, u32)) -> Self {
        Self {
            path: path.to_path_buf(),
            modified: entry.modified,
            size: entry.size,
            page,
            target,
        }
    }
}

impl PdfCache {
    /// A page rendered for this file and a box close to `key`'s (see [`close_enough`]).
    #[allow(
        clippy::unused_self,
        reason = "a tab's handle: the pages are shared by all tabs"
    )]
    fn get(&mut self, key: &PdfKey) -> Option<PdfPage> {
        PDF_PAGES.with_borrow_mut(|pages| {
            let ix = pages.iter().position(|(k, _)| {
                k.page == key.page
                    && k.size == key.size
                    && k.modified == key.modified
                    && k.path == key.path
                    && close_enough(k.target, key.target)
            })?;
            let hit = pages.remove(ix)?;
            let page = hit.1.clone();
            pages.push_back(hit);
            Some(page)
        })
    }

    #[allow(
        clippy::unused_self,
        reason = "a tab's handle: the pages are shared by all tabs"
    )]
    fn put(&mut self, key: PdfKey, page: PdfPage) {
        PDF_PAGES.with_borrow_mut(|pages| {
            pages.retain(|(k, _)| *k != key);
            pages.push_back((key, page));
            let mut bytes: usize = pages.iter().map(|(_, p)| page_bytes(p)).sum();
            while pages.len() > 1 && (pages.len() > PDF_CACHE || bytes > PDF_CACHE_BYTES) {
                if let Some((_, old)) = pages.pop_front() {
                    bytes -= page_bytes(&old);
                }
            }
        });
    }
}

/// A rendered size close enough to the wanted one that rerendering wouldn't show.
fn close_enough(have: (u32, u32), want: (u32, u32)) -> bool {
    let near = |a: u32, b: u32| a.abs_diff(b) * 10 <= b.max(1);
    near(have.0, want.0) && near(have.1, want.1)
}

/// Render a PDF page on a background thread.
fn load_pdf(shell: &dyn Shell, path: &Path, page: u32, target: (u32, u32)) -> PreviewData {
    match shell.render_pdf(path, page, target) {
        Ok(render) => {
            let (width, height, pages) = (render.image.width, render.image.height, render.pages);
            crate::media::to_render_image(render.image).map_or_else(
                || PreviewData::Unreadable(t!("preview.pdf_unreadable").into_owned()),
                |image| PreviewData::Pdf {
                    page,
                    target,
                    render: PdfPage {
                        image,
                        width,
                        height,
                        pages,
                    },
                },
            )
        }
        Err(e) => {
            log::info!("pdf preview of {} failed: {e}", path.display());
            PreviewData::Unreadable(t!("preview.pdf_unreadable").into_owned())
        }
    }
}

/// Markdown by extension.
fn is_markdown(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("md") || e.eq_ignore_ascii_case("markdown"))
}

/// List a folder: folders first, natural name order, at most [`FOLDER_ITEMS`] entries.
fn load_folder(
    fs: &dyn Fs,
    path: &Path,
    show_hidden: bool,
    sort: arke_core::SortSpec,
) -> PreviewData {
    let Ok(iter) = fs.read_dir(path) else {
        return PreviewData::Nothing;
    };
    let mut entries: Vec<Entry> = iter
        .filter_map(Result::ok)
        .filter(|e| show_hidden || !e.is_hidden())
        .collect();
    sort.sort(&mut entries);
    let total = entries.len();
    entries.truncate(FOLDER_ITEMS);
    PreviewData::Folder { entries, total }
}

/// An archive listing, or why it can't be read (shown instead of a blank preview).
fn archive_preview(
    listing: Result<ArchiveListing, arke_core::archive::ArchiveError>,
) -> PreviewData {
    match listing {
        Ok(listing) => PreviewData::Archive(listing.into_tree_order()),
        Err(e) => PreviewData::Unreadable(e.to_string()),
    }
}

/// Largest SVG source rendered. Real drawings are far smaller; this keeps a huge or hostile file
/// from taking long to parse.
const SVG_MAX_SOURCE: u64 = 8 * 1024 * 1024;
/// Width the first, small render of an SVG is made at to learn its proportions.
const SVG_PROBE_SIDE: u32 = 512;

/// Most markup tags a previewed SVG may have. Drawings with more take seconds to render and
/// nothing in a preview is worth that.
const SVG_MAX_TAGS: usize = 150_000;

/// Whether an SVG is fine to hand to the renderer: not absurdly complex, and with no `<image>` or
/// `<feImage>` pointing anywhere but inside the file (`data:` or `#id`). The renderer would read
/// any other `href` as a local file path, so a downloaded SVG could show another file's picture.
fn svg_is_self_contained(bytes: &[u8]) -> bool {
    let mut tags = 0;
    let mut at = 0;
    while let Some(found) = bytes[at..].iter().position(|&b| b == b'<') {
        at += found + 1;
        tags += 1;
        if tags > SVG_MAX_TAGS {
            return false;
        }
        // The tag's name after any namespace prefix (`<svg:image`).
        let name_len = bytes[at..]
            .iter()
            .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
            .count();
        let name = &bytes[at..at + name_len];
        let local = name
            .iter()
            .rposition(|&b| b == b':')
            .map_or(name, |colon| &name[colon + 1..]);
        if !(local == b"image" || local == b"feImage") {
            continue;
        }
        let rest = &bytes[at..];
        // The tag's attributes, up to the `>` outside quotes.
        let mut quote = None;
        let end = rest
            .iter()
            .position(|&b| match (quote, b) {
                (None, b'"' | b'\'') => {
                    quote = Some(b);
                    false
                }
                (Some(q), _) if q == b => {
                    quote = None;
                    false
                }
                (None, b'>') => true,
                _ => false,
            })
            .unwrap_or(rest.len());
        let tag = &rest[..end];
        let mut from = 0;
        while let Some(h) = find(&tag[from..], b"href") {
            let value = tag[from + h + 4..]
                .iter()
                .skip_while(|b| b.is_ascii_whitespace())
                .skip(1) // `=`
                .skip_while(|b| b.is_ascii_whitespace())
                .skip(1) // the opening quote
                .copied()
                .take(5)
                .collect::<Vec<u8>>();
            if !(value.starts_with(b"#") || value.eq_ignore_ascii_case(b"data:")) {
                return false;
            }
            from += h + 4;
        }
    }
    true
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// An SVG rendered to `IMAGE_SIDE` on its long side by GPUI's renderer (resvg). It is parsed once
/// and rendered twice: a small render shows whether it is portrait or landscape, since the
/// renderer fits a width. Fonts come from the system; the file is never run or fetched from.
fn load_svg(fs: &dyn Fs, renderer: &gpui::SvgRenderer, path: &Path, size: u64, side: u32) -> PreviewData {
    use gpui::{DevicePixels, SvgSize};
    if size == 0 || size > SVG_MAX_SOURCE {
        return PreviewData::Nothing;
    }
    let device = |v: u32| DevicePixels(i32::try_from(v).unwrap_or(i32::MAX));
    let Ok(bytes) = fs.read(path, SVG_MAX_SOURCE) else {
        return PreviewData::Nothing;
    };
    if !svg_is_self_contained(&bytes) {
        return PreviewData::Nothing;
    }
    let Ok(parsed) = renderer.parse_svg(&bytes) else {
        return PreviewData::Nothing;
    };
    let Ok(probe) = renderer.render_parsed(
        &parsed,
        SvgSize::Size(gpui::size(device(SVG_PROBE_SIDE), device(SVG_PROBE_SIDE))),
    ) else {
        return PreviewData::Nothing;
    };
    let probe_size = probe.size(0);
    // Width over height of the picture; at least 1 pixel each way.
    let aspect = u32::try_from(probe_size.width.0).unwrap_or(1).max(1) as f32
        / u32::try_from(probe_size.height.0).unwrap_or(1).max(1) as f32;
    let picture = if aspect >= 1. {
        // Landscape or square: the width is the long side, and the height follows.
        renderer.render_parsed(
            &parsed,
            SvgSize::Size(gpui::size(device(side), device(side))),
        )
    } else {
        let width = (side as f32 * aspect).round().max(1.) as u32;
        renderer.render_parsed(
            &parsed,
            SvgSize::ExactSize(gpui::size(device(width), device(side))),
        )
    };
    let Ok(image) = picture else {
        return PreviewData::Nothing;
    };
    let rendered_size = image.size(0);
    PreviewData::Image {
        width: u32::try_from(rendered_size.width.0).unwrap_or(1),
        height: u32::try_from(rendered_size.height.0).unwrap_or(1),
        image,
        info: None,
    }
}

pub(crate) fn svg_thumbnail(
    fs: &dyn Fs, renderer: &gpui::SvgRenderer, path: &Path, size: u64, side: u32,
) -> Option<Arc<gpui::RenderImage>> {
    if size > arke_core::filetype::MAX_SVG_THUMBNAIL_SOURCE { return None; }
    match load_svg(fs, renderer, path, size, side) {
        PreviewData::Image { image, .. } => Some(image),
        _ => None,
    }
}

/// A plain `.gz`: the inner name and size, and the content when it is small text. Reads the
/// header, the last four bytes and at most `TEXT_HEAD` of content, however large the file is.
/// Not on a server (opening would fetch the whole file).
fn load_gzip(fs: &dyn Fs, shell: &dyn Shell, path: &Path, entry: &Entry) -> PreviewData {
    if arke_core::remote::is_remote(path) {
        return PreviewData::Nothing;
    }
    let Ok(reader) = fs.open(path) else {
        return PreviewData::Nothing;
    };
    let Ok(info) = arke_core::gzip::inspect(reader, TEXT_HEAD) else {
        return PreviewData::Nothing;
    };
    // `gzip` run on a pipe stores no name: the file's own name without `.gz` is the best guess.
    // A file named just `.gz` has nothing left after the cut: its own name then.
    let name = info.name.unwrap_or_else(|| {
        let stem = entry
            .name
            .get(..entry.name.len().saturating_sub(".gz".len()))
            .unwrap_or_default();
        let name = if stem.is_empty() { &entry.name } else { stem };
        name.to_owned()
    });
    let decode = |bytes: &[u8]| shell.decode_ansi(bytes);
    let text = if info.head.is_empty() {
        None
    } else {
        decode_text(&info.head, &decode).map(|(text, encoding)| {
            let marks = Path::new(&name)
                .extension()
                .and_then(|e| e.to_str())
                .and_then(arke_core::highlight::lang_for)
                .map_or_default(|lang| arke_core::highlight::highlight(&text, lang));
            (split_lines(&text, &marks), encoding)
        })
    };
    PreviewData::Gzip {
        inner: GzipInner {
            name,
            size: info.size,
        },
        text,
    }
}

/// The line the pane and Quick Look show for a `.gz` whose content isn't text.
fn gzip_summary(inner: &GzipInner) -> String {
    match inner.size {
        Some(size) => format!("{} ({})", inner.name, format_size(size)),
        None => inner.name.clone(),
    }
}

/// Read and decode on a background thread.
fn load(
    fs: &dyn Fs,
    shell: &dyn Shell,
    path: &Path,
    entry: &Entry,
    show_hidden: bool,
    sort: arke_core::SortSpec,
    pdf_target: (u32, u32),
    svg: &gpui::SvgRenderer,
) -> PreviewData {
    let kind = file_kind(entry);
    let size = entry.size;
    if entry.is_dir_like() {
        return load_folder(fs, path, show_hidden, sort);
    }
    if let Some(office) = arke_core::office::office_kind(&entry.name) {
        return load_office(fs, path, size, office, 0);
    }
    if let Some(archive) = archive_kind(&entry.name) {
        let decode = |bytes: &[u8]| shell.decode_ansi(bytes);
        if archive.needs_path() && arke_core::remote::is_remote(path) {
            // libarchive opens the file itself, so it can't read from a server.
            return PreviewData::Nothing;
        }
        if archive.needs_path() {
            // RAR and compressed tars are read by Windows' libarchive, which opens the file (and
            // any further volumes) itself rather than through `Fs`.
            return archive_preview(arke_core::archive::list_path(
                archive,
                path,
                ARCHIVE_ITEMS,
                &decode,
            ));
        }
        let Ok(reader) = fs.open(path) else {
            return PreviewData::Nothing;
        };
        return archive_preview(arke_core::archive::list(
            archive,
            reader,
            if matches!(archive, arke_core::archive::ArchiveKind::Zip) {
                4096
            } else {
                ARCHIVE_ITEMS
            },
            &decode,
        ));
    }
    // A plain gzip file: `.tar.gz` was listed above as an archive.
    if entry.extension() == "gz" {
        return load_gzip(fs, shell, path, entry);
    }
    match kind {
        FileKind::Image if entry.extension() == "svg" => load_svg(fs, svg, path, size, IMAGE_SIDE),
        // A frame, as in the icons view (made by Windows in the thumbnail host). The frame's size
        // is not the video's, so no dimensions are shown for it.
        _ if arke_core::filetype::can_host_thumbnail(entry) => shell
            .video_thumbnail(path, IMAGE_SIDE)
            .ok()
            .flatten()
            .and_then(|frame| {
                let (width, height) = (frame.width, frame.height);
                crate::media::to_render_image(frame).map(|image| PreviewData::Image {
                    image,
                    width,
                    height,
                    info: None,
                })
            })
            .unwrap_or(PreviewData::Nothing),
        FileKind::Image if size <= arke_core::filetype::MAX_THUMBNAIL_SOURCE => {
            let Ok(bytes) = fs.read(path, arke_core::filetype::MAX_THUMBNAIL_SOURCE) else {
                return PreviewData::Nothing;
            };
            match arke_core::thumbs::decode_photo(&bytes, IMAGE_SIDE) {
                Ok(photo) => crate::media::to_render_image(photo.image).map_or(
                    PreviewData::Nothing,
                    |image| PreviewData::Image {
                        image,
                        width: photo.width,
                        height: photo.height,
                        info: photo.info,
                    },
                ),
                Err(_) => PreviewData::Nothing,
            }
        }
        FileKind::Font => font::load(fs, svg, path, size),
        FileKind::Pdf => load_pdf(shell, path, 0, pdf_target),
        FileKind::Text | FileKind::Code => {
            let Ok(bytes) = fs.read_head(path, TEXT_HEAD) else {
                return PreviewData::Nothing;
            };
            // Detect the encoding (legacy code pages like Big5 go to the system decoder); skip
            // binary-looking files.
            let decode = |bytes: &[u8]| shell.decode_ansi(bytes);
            let Some((text, encoding)) = decode_text(&bytes, &decode) else {
                return PreviewData::Nothing;
            };
            if is_markdown(path) {
                return PreviewData::Markdown(arke_core::markdown::parse(&markdown_lines(&text)));
            }
            let marks = path
                .extension()
                .and_then(|e| e.to_str())
                .and_then(arke_core::highlight::lang_for)
                .map_or_default(|lang| arke_core::highlight::highlight(&text, lang));
            PreviewData::Text {
                lines: split_lines(&text, &marks),
                encoding,
            }
        }
        _ => PreviewData::Nothing,
    }
}

impl Explorer {
    /// The item to preview: the cursor item when it's selected, otherwise the only selected item.
    /// With nothing selected (Esc, a click on empty space, back from another folder) there's
    /// nothing to preview, even though the keyboard cursor still rests on an item; showing it
    /// would contradict the status line. Quick Look follows the cursor regardless, since Space on
    /// the cursor item asks for it explicitly.
    fn preview_target(&self) -> Option<(PathBuf, Entry)> {
        self.item_target(self.quick_look)
    }

    /// [`preview_target`](Self::preview_target); `follow_cursor` takes the cursor item even when
    /// it isn't selected (Quick Look).
    fn item_target(&self, follow_cursor: bool) -> Option<(PathBuf, Entry)> {
        if self.search_mode {
            // Search results are single-select: the cursor is the selection.
            let hit = self.search_hit(Some(self.current_cursor()?))?;
            let root = &self.search_results.as_ref()?.root;
            return Some((root.join(&*hit.rel), hit.entry.clone()));
        }
        let model = self.model.as_ref()?;
        let view = self.view()?;
        let at_cursor = self.current_cursor().and_then(|ix| view.get(ix));
        let entry = match at_cursor {
            Some(entry) if follow_cursor || self.selection.contains(&entry.name) => entry,
            _ if follow_cursor || self.selection.len() != 1 => return None,
            _ => {
                let name = self.selection.names().next()?;
                view.iter().find(|e| e.name == *name)?
            }
        };
        Some((model.path.join(&*entry.name), entry.clone()))
    }

    /// Called on every render: when the preview is open and the cursor moved to another item,
    /// schedule a read.
    #[allow(
        clippy::too_many_lines,
        reason = "One pass over what can happen on a frame (same PDF resized, cache hit, cloud, load); split up, the order of the checks would be harder to follow"
    )]
    pub(super) fn sync_preview(&mut self, cx: &mut Context<Self>) {
        if !(self.quick_look || self.preview_shown() || self.hosts_shared_preview()) {
            return;
        }
        let Some((path, entry)) = self.preview_target() else {
            // Quick Look with nothing to show draws nothing, but left switched on it would pop up
            // again on the next plain click (which moves the cursor). Close it for real.
            self.close_quick_look(cx);
            self.set_preview(None, cx);
            return;
        };
        if self
            .video_look
            .as_ref()
            .is_some_and(|video| !self.quick_look || !video.is_for(&path, &entry))
        {
            self.video_look.take();
        }
        if self.quick_look && crate::audio_preview::supports(&path, &entry) {
            if !self
                .audio_look
                .as_ref()
                .is_some_and(|audio| audio.is_for(&path, &entry))
            {
                self.audio_look.take();
                self.preview_task = None;
                self.reset_zoom(cx);
                self.preview_gen += 1;
                self.set_preview(
                    Some(Preview {
                        path: path.clone(),
                        entry: entry.clone(),
                        body: PreviewBody::Nothing,
                    }),
                    cx,
                );
                self.audio_look = Some(crate::audio_preview::AudioPreview::start(path, &entry, cx));
            }
            return;
        }
        self.audio_look.take();
        if self.quick_look
            && self.video_look.is_none()
            && crate::video_preview::supports(&path, &entry)
        {
            self.video_look = Some(crate::video_preview::VideoPreview::start(
                path.clone(), &entry, false, cx,
            ));
        }
        let pdf_target = self.pdf_target();
        if let Some(preview) = self.preview.as_ref().filter(|p| p.path == path) {
            // Same PDF, but Quick Look opened or closed or the window was resized: render the page
            // again for the new space (the current one stays up meanwhile).
            if let PreviewBody::Pdf(view) = &preview.body
                && !(self.quick_look && view.render.pages > 1)
                && view.pending.is_none()
                && !close_enough(view.target, pdf_target)
            {
                let page = view.page;
                self.request_pdf_page(page, cx);
            }
            return;
        }
        // New item: reset "actual size" to fit.
        self.reset_zoom(cx);
        self.preview_gen += 1;
        let generation = self.preview_gen;
        let show_hidden = self.show_hidden;
        let sort = self.sort;
        let target = entry.clone();
        if file_kind(&entry) == FileKind::Pdf
            && !entry.is_cloud_placeholder()
            && let Some(render) = self
                .pdf_cache
                .get(&PdfKey::new(&path, &entry, 0, pdf_target))
        {
            self.set_preview(
                Some(Preview {
                    path,
                    entry,
                    body: PreviewBody::Pdf(PdfView {
                        page: 0,
                        render,
                        target: pdf_target,
                        pending: None,
                        pane: pdf_pane::PanePages::default(),
                        quick_look: pdf_pane::PanePages::default(),
                    }),
                }),
                cx,
            );
            return;
        }
        if entry.is_cloud_placeholder() {
            // OneDrive online-only: downloading on cursor hover would be alarming, so only on open.
            self.set_preview(
                Some(Preview {
                    path,
                    entry,
                    body: PreviewBody::Cloud,
                }),
                cx,
            );
            return;
        }
        // Opening a local photo is deliberate. Keep a debounce when scrubbing a list.
        let delay = if self.quick_look && file_kind(&entry) == FileKind::Image
            && !arke_core::remote::is_remote(&path)
        {
            if self.preview.is_none() { Duration::ZERO } else { PREVIEW_DELAY / 2 }
        } else {
            PREVIEW_DELAY
        };
        self.set_preview(
            Some(Preview {
                path: path.clone(),
                entry,
                body: PreviewBody::Loading(std::time::Instant::now()),
            }),
            cx,
        );
        // If reading takes long, redraw when the grace period ends to show the skeleton.
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(LOADING_GRACE).await;
            let _ = this.update(cx, |this, cx| {
                if this.preview_gen == generation
                    && matches!(
                        this.preview.as_ref().map(|p| &p.body),
                        Some(PreviewBody::Loading(_))
                    )
                {
                    cx.notify();
                }
            });
        })
        .detach();
        let fs = Arc::clone(&self.services.fs);
        let shell = Arc::clone(&self.services.shell);
        let tx = self.events_tx.clone();
        let svg = cx.svg_renderer();
        self.preview_task = Some(cx.spawn(async move |this, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let still = this
                .read_with(cx, |this, _| this.preview_gen == generation)
                .unwrap_or(false);
            if !still {
                return;
            }
            spawn_thread("preview", move || {
                // Search hits come without a creation time; a local stat is cheap, a server
                // round trip isn't worth it for one row.
                if target.created.is_none()
                    && !arke_core::remote::is_remote(&path)
                    && let Some(created) = fs.stat(&path).ok().and_then(|e| e.created)
                {
                    let _ = tx.send(AppEvent::PreviewCreated {
                        generation,
                        created,
                    });
                }
                let data = load(
                    fs.as_ref(),
                    shell.as_ref(),
                    &path,
                    &target,
                    show_hidden,
                    sort,
                    pdf_target,
                    &svg,
                );
                let _ = tx.send(AppEvent::Preview { generation, data });
            });
        }));
    }

    /// Replace the preview and drop the old image from the GPU atlas so memory doesn't grow while
    /// browsing images.
    fn set_preview(&mut self, preview: Option<Preview>, cx: &mut Context<Self>) {
        self.zip_pick = None;
        if self.preview.as_ref().map(|p| &p.path) != preview.as_ref().map(|p| &p.path) {
            self.preview_scroll.set_offset(point(px(0.), px(0.)));
            self.look_scroll.set_offset(point(px(0.), px(0.)));
        }
        match self.preview.take() {
            Some(Preview {
                body: PreviewBody::Image { image, .. },
                ..
            }) => crate::media::drop_image_later(image, cx),
            // The cache keeps the pixels; only the GPU copy goes.
            Some(Preview {
                body: PreviewBody::Pdf(view),
                ..
            }) => {
                view.pane.release(cx);
                view.quick_look.release(cx);
                crate::media::drop_image_later(view.render.image, cx);
            }
            Some(Preview {
                body: PreviewBody::Slides(view),
                ..
            }) => view.drop_thumb(cx),
            Some(Preview {
                body: PreviewBody::Font(sample),
                ..
            }) => sample.release(cx),
            _ => {}
        }
        self.preview = preview;
    }

    pub(super) fn handle_preview(
        &mut self,
        generation: u64,
        data: PreviewData,
        cx: &mut Context<Self>,
    ) {
        if generation != self.preview_gen {
            match data {
                PreviewData::Image { image, .. }
                | PreviewData::Slides {
                    thumb: Some(image), ..
                } => crate::media::drop_image_later(image, cx),
                _ => {}
            }
            return;
        }
        if self.handle_pdf_page(&data, cx) {
            return;
        }
        let Some(data) = self.handle_sheet(data, cx) else {
            return;
        };
        if let Some(preview) = self.preview.as_mut() {
            preview.body = match data {
                PreviewData::Image {
                    image,
                    width,
                    height,
                    info,
                } => PreviewBody::Image {
                    image,
                    width,
                    height,
                    info,
                },
                PreviewData::Text { lines, encoding } => PreviewBody::Text {
                    lines: Arc::new(lines),
                    encoding,
                    inner: None,
                },
                PreviewData::Gzip { inner, text } => match text {
                    Some((lines, encoding)) => PreviewBody::Text {
                        lines: Arc::new(lines),
                        encoding,
                        inner: Some(inner),
                    },
                    None => PreviewBody::Gzip(inner),
                },
                PreviewData::Pdf {
                    page,
                    target,
                    render,
                } => {
                    self.pdf_cache.put(
                        PdfKey::new(&preview.path, &preview.entry, page, target),
                        render.clone(),
                    );
                    PreviewBody::Pdf(PdfView {
                        page,
                        render,
                        target,
                        pending: None,
                        pane: pdf_pane::PanePages::default(),
                        quick_look: pdf_pane::PanePages::default(),
                    })
                }
                PreviewData::Markdown(doc) => PreviewBody::Markdown(Arc::new(doc)),
                PreviewData::Archive(listing) => PreviewBody::Archive(Arc::new(listing)),
                PreviewData::Folder { entries, total } => PreviewBody::Folder {
                    entries: Arc::new(entries),
                    total,
                },
                PreviewData::Document(doc) => PreviewBody::Document(Arc::new(doc)),
                PreviewData::Workbook(book) => PreviewBody::Workbook(WorkbookView::new(book)),
                PreviewData::Slides { deck, thumb } => {
                    PreviewBody::Slides(SlidesView::new(deck, thumb))
                }
                PreviewData::Font(sample) => PreviewBody::Font(Arc::from(sample)),
                PreviewData::Unreadable(reason) => PreviewBody::Unreadable(reason.into()),
                PreviewData::Nothing => PreviewBody::Nothing,
            };
            if self.quick_look && preview.is_photo() {
                self.show_photo_controls(cx);
            }
            cx.notify();
        }
    }

    /// Tests: show `entry` as loading since `since`, and drop any load in flight.
    #[cfg(test)]
    pub(crate) fn show_loading_for_test(
        &mut self,
        path: PathBuf,
        entry: Entry,
        since: std::time::Instant,
        cx: &mut Context<Self>,
    ) {
        self.preview_gen += 1;
        self.preview_task = None;
        self.preview = Some(Preview {
            path,
            entry,
            body: PreviewBody::Loading(since),
        });
        cx.notify();
    }

    /// Tests: the preview pane's scroll position and how far it can scroll each way.
    #[cfg(test)]
    pub(crate) fn preview_scroll_for_test(&self) -> (Point<Pixels>, Point<Pixels>) {
        (
            self.preview_scroll.offset(),
            self.preview_scroll.max_offset(),
        )
    }

    /// Tests: the Info list's rows (label, value) for the item on screen.
    #[cfg(test)]
    pub(crate) fn preview_info_for_test(&self) -> Vec<(String, String)> {
        self.preview
            .as_ref()
            .map_or_default(|p| self.preview_details(p))
    }

    pub(super) fn handle_preview_created(
        &mut self,
        generation: u64,
        created: std::time::SystemTime,
        cx: &mut Context<Self>,
    ) {
        if generation != self.preview_gen {
            return;
        }
        if let Some(preview) = self.preview.as_mut() {
            preview.entry.created = Some(created);
            cx.notify();
        }
    }

    /// Space: the user's own QuickLook app when that setting is on and it's running or installed
    /// (it toggles its preview itself, so Space again closes it), otherwise Gho's Quick Look.
    fn play_video_preview(&mut self, cx: &mut Context<Self>) {
        let Some((path, entry)) = self.preview_target() else {
            return;
        };
        if !crate::video_preview::supports(&path, &entry) {
            return;
        }
        if !self.quick_look {
            self.toggle_quick_look(cx);
        }
        self.video_look = Some(crate::video_preview::VideoPreview::start(path, &entry, true, cx));
        cx.notify();
    }

    pub(super) fn space_preview(&mut self, cx: &mut Context<Self>) {
        if let Some(video) = &self.video_look
            && !video.failed()
        {
            video.toggle();
            return;
        }
        if self.quick_look
            && self.video_look.is_none()
            && self
                .preview_target()
                .is_some_and(|(path, entry)| crate::video_preview::supports(&path, &entry))
        {
            self.play_video_preview(cx);
            return;
        }
        if let Some(audio) = &self.audio_look {
            audio.toggle();
            return;
        }
        if !self.quick_look
            && self.item_target(true).is_some_and(|(path, entry)| {
                crate::audio_preview::supports(&path, &entry)
                    || crate::video_preview::supports(&path, &entry)
            })
        {
            self.toggle_quick_look(cx);
            return;
        }
        let on = crate::settings::SettingsStore::global(cx)
            .read(cx)
            .settings
            .space_quicklook
            && crate::quicklook::available();
        // Servers (SFTP, WebDAV) are Gho's own; QuickLook can't read them.
        let item = (on && !self.quick_look)
            .then(|| self.item_target(true))
            .flatten()
            .filter(|(path, _)| !arke_core::remote::is_remote(path));
        let Some((item, _)) = item else {
            self.toggle_quick_look(cx);
            return;
        };
        let exe = crate::quicklook::exe();
        let shell = Arc::clone(&self.services.shell);
        let tx = self.events_tx.clone();
        spawn_thread("quicklook", move || {
            if let Err(e) = shell.run_quicklook(exe.as_deref(), &item) {
                log::warn!("QuickLook did not start: {e}");
                let _ = tx.send(AppEvent::Notice(Err(t!(
                    "error.quicklook_failed",
                    error = e
                )
                .into_owned())));
            }
        });
    }

    /// Space: toggle Quick Look. Closing fades the card out; the item (and zoom) stay until the
    /// fade is over so the ghost doesn't change under it.
    pub(super) fn toggle_quick_look(&mut self, cx: &mut Context<Self>) {
        self.quick_look = !self.quick_look;
        self.zip_pick = None;
        if self.quick_look {
            self.closing_quick_look = None;
            if self.preview.as_ref().is_some_and(|p| p.is_photo()) {
                self.show_photo_controls(cx);
            }
        } else {
            let owner = cx.entity_id();
            self.media.update(cx, |store, _| store.want_filmstrip(owner, Vec::new()));
            self.zoom.overlay.sleeper = None;
            self.video_look.take();
            // Audio must stop immediately. Its empty fallback would flash a document-sized card.
            if self.audio_look.take().is_none() {
                crate::motion::Leaving::start(self, (), |this| &mut this.closing_quick_look, cx);
            }
            if self.closing_quick_look.is_some() {
                cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(crate::motion::EXIT + std::time::Duration::from_millis(40))
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        if !this.quick_look {
                            this.after_quick_look(cx);
                        }
                    });
                })
                .detach();
            } else {
                self.after_quick_look(cx);
            }
        }
        cx.notify();
    }

    /// Quick Look is closed (and done fading): back to normal zoom, and drop the item unless the
    /// preview pane shows it.
    fn after_quick_look(&mut self, cx: &mut Context<Self>) {
        if let Some(PreviewBody::Pdf(pdf)) = self.preview.as_mut().map(|preview| &mut preview.body)
        {
            pdf.quick_look.clear_images(cx);
        }
        self.reset_zoom(cx);
        self.zoom.expanded = false;
        self.zoom.doc = DOC_ZOOM_NORMAL;
        self.zoom.wheel = 0.;
        if !self.preview_pane {
            self.set_preview(None, cx);
        }
    }

    /// Closes Quick Look if it's open (navigation, window deactivation, nothing left to show).
    pub(super) fn close_quick_look(&mut self, cx: &mut Context<Self>) {
        if self.quick_look {
            self.toggle_quick_look(cx);
        }
    }

    // ───────────────────────── PDF pages ─────────────────────────

    /// Box (device pixels) a PDF page is rendered for: Quick Look's page area, or the pane's
    /// page frame.
    fn pdf_target(&self) -> (u32, u32) {
        let scale = self.screen.1;
        let area = if self.quick_look {
            self.look_pdf_box(scale)
        } else {
            let w = self.pane_frame_w();
            gpui::size(w, self.pdf_frame_h(w))
        };
        let device = |v: Pixels| (f32::from(v) * scale).round().max(1.) as u32;
        (device(area.width), device(area.height))
    }

    /// Width of the pane's preview frame (the pane minus its padding).
    fn pane_frame_w(&self) -> Pixels {
        (self.preview_w() - theme::s_16() * 2.).max(px(1.))
    }

    /// Width of the side preview this pane draws into: its own, or the split tab's shared one.
    fn preview_w(&self) -> Pixels {
        match self.pane.preview_host {
            Some(shared) if self.hosts_shared_preview() => shared.width,
            _ => self.fit.preview_w,
        }
    }

    /// Split tab: the tab's shared preview shows this pane's item. A column view showing its
    /// own last column keeps the item there instead, so it isn't drawn twice.
    pub(super) fn hosts_shared_preview(&self) -> bool {
        self.pane.preview_host.is_some() && !self.preview_shown()
    }

    /// Takes the workspace's layout info for this pane. A side that stops being the shared
    /// preview's host drops its preview and any read still on the way, so a late result from
    /// the side left behind can't land anywhere and its images leave the GPU.
    pub(crate) fn set_pane_info(&mut self, info: super::PaneInfo, cx: &mut Context<Self>) {
        if self.pane == info {
            return;
        }
        let lost_host = self.pane.preview_host.is_some() && info.preview_host.is_none();
        self.pane = info;
        if lost_host && !self.quick_look && !self.preview_shown() {
            self.preview_gen += 1;
            self.preview_task = None;
            self.set_preview(None, cx);
        }
    }

    /// Height of the pane's frame for a PDF: page-shaped, but leaving room for the details below.
    fn pdf_frame_h(&self, width: Pixels) -> Pixels {
        (width * PDF_FRAME_RATIO).min(self.screen.0.height * 0.55)
    }

    /// Pixel size of what the body draws as one picture (images, SVG, video thumbnails, a
    /// single-page PDF); `None` for everything else, which fills its frame.
    const fn content_size(body: &PreviewBody) -> Option<(u32, u32)> {
        match body {
            PreviewBody::Image { width, height, .. } => Some((*width, *height)),
            PreviewBody::Pdf(view) if view.render.pages <= 1 => {
                Some((view.render.width, view.render.height))
            }
            _ => None,
        }
    }

    /// Height of the pane's frame for images and text: the image ratio, but in a pane dragged
    /// wide it stops growing so the name and details stay on screen.
    fn image_frame_h(&self, width: Pixels) -> Pixels {
        (width / PANE_IMAGE_RATIO).min(self.screen.0.height * 0.45)
    }

    /// Shows page `page` of the PDF on screen: from the cache, or rendered in the background
    /// while the current page stays up.
    fn request_pdf_page(&mut self, page: u32, cx: &mut Context<Self>) {
        let target = self.pdf_target();
        let generation = self.preview_gen;
        let Some(preview) = self.preview.as_mut() else {
            return;
        };
        let PreviewBody::Pdf(view) = &mut preview.body else {
            return;
        };
        if let Some(render) =
            self.pdf_cache
                .get(&PdfKey::new(&preview.path, &preview.entry, page, target))
        {
            let old = std::mem::replace(&mut view.render, render);
            view.page = page;
            view.target = target;
            view.pending = None;
            crate::media::drop_image_later(old.image, cx);
            cx.notify();
            return;
        }
        view.pending = Some((page, target));
        let path = preview.path.clone();
        let shell = Arc::clone(&self.services.shell);
        let tx = self.events_tx.clone();
        spawn_thread("pdf-page", move || {
            let data = load_pdf(shell.as_ref(), &path, page, target);
            let _ = tx.send(AppEvent::Preview { generation, data });
        });
        cx.notify();
    }

    /// A page rendered for the PDF already on screen (page turn or new size). Returns whether
    /// `data` was that.
    fn handle_pdf_page(&mut self, data: &PreviewData, cx: &mut Context<Self>) -> bool {
        let Some(preview) = self.preview.as_mut() else {
            return false;
        };
        let PreviewBody::Pdf(view) = &mut preview.body else {
            return false;
        };
        match data {
            PreviewData::Pdf {
                page,
                target,
                render,
            } => {
                self.pdf_cache.put(
                    PdfKey::new(&preview.path, &preview.entry, *page, *target),
                    render.clone(),
                );
                if view.pending == Some((*page, *target)) {
                    let old = std::mem::replace(&mut view.render, render.clone());
                    view.page = *page;
                    view.target = *target;
                    view.pending = None;
                    crate::media::drop_image_later(old.image, cx);
                    cx.notify();
                }
            }
            // A page that failed to render: stay on the current one.
            _ => view.pending = None,
        }
        true
    }

    /// Quick Look on a PDF with several pages (or a presentation with several slides): turn
    /// pages. Returns whether the key was used (otherwise it moves through the list as usual).
    pub(super) fn turn_pdf_page(&mut self, turn: PageTurn, cx: &mut Context<Self>) -> bool {
        if !self.quick_look {
            return false;
        }
        if let Some(used) = self.turn_slide(turn, cx) {
            return used;
        }
        let Some(PreviewBody::Pdf(view)) = self.preview.as_ref().map(|p| &p.body) else {
            return false;
        };
        if view.render.pages < 2 {
            return false;
        }
        let from = view.quick_look.middle(self.look_pdf_list_frame(), view, self.doc_zoom());
        if let Some(page) = turned(from, view.render.pages, turn) {
            self.look_scrollbar.wheel.cancel();
            view.quick_look.jump_to(page);
            cx.notify();
        }
        true
    }

    /// The PDF page on screen, centered in `area` (logical pixels): with a hairline edge in the
    /// pane, `raised` like a sheet on Quick Look's stage.
    fn pdf_page_view(render: &PdfPage, area: gpui::Size<Pixels>, raised: bool) -> AnyElement {
        let fit = fit_rect(
            Bounds::new(Point::default(), area),
            render.width,
            render.height,
        );
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w(fit.size.width)
                    .h(fit.size.height)
                    .flex_none()
                    .rounded(theme::r_4())
                    .overflow_hidden()
                    .when(raised, |d| d.shadow(theme::elev_float()))
                    .when(!raised, |d| d.border_1().border_color(theme::line()))
                    .child(
                        img(Arc::clone(&render.image))
                            .size_full()
                            .object_fit(ObjectFit::Contain),
                    ),
            )
            .into_any_element()
    }

    // ───────────────────────── Rendering ─────────────────────────

    /// Under the preview, like File Explorer's details pane: the kind's icon and the name on the
    /// left, the item's actions as icon buttons on the right. The row wraps: when the name and the
    /// actions don't fit side by side (a narrow pane, a long name), the actions move to a line of
    /// their own and the name gets the whole width, wrapping instead of being cut.
    fn pane_title(preview: &Preview, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(theme::s_12())
            .gap_y(theme::s_6())
            .child(
                // Grows from the name's own width (not `flex_1`'s zero basis), so a name too wide
                // to sit next to the actions pushes them to the next line.
                div()
                    .flex_grow_1()
                    .flex_shrink_1()
                    .min_w_0()
                    .flex()
                    .items_start()
                    .gap(theme::s_12())
                    .child(div().flex_none().child(kind_icon_for_extension(
                        file_kind(&preview.entry),
                        preview.entry.extension(),
                        theme::icon_lg(),
                    )))
                    .child(
                        div()
                            .debug_selector(|| "pane-name".into())
                            .min_w_0()
                            .font_weight(theme::FW_STRONG)
                            .text_size(theme::fs_15())
                            .child(SharedString::from(
                                arke_core::tree::leaf(&preview.entry.name).to_owned(),
                            )),
                    ),
            )
            .child(
                div()
                    .debug_selector(|| "pane-actions".into())
                    .ml_auto()
                    .child(Self::pane_actions(preview, cx)),
            )
            .into_any_element()
    }

    /// Open, Open with, Copy path, Properties: what the context menu offers most for one item. Quiet
    /// on purpose (small, with a light hover), so the preview stays the thing to look at.
    fn pane_actions(preview: &Preview, cx: &mut Context<Self>) -> AnyElement {
        let is_dir = preview.entry.is_dir_like();
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(theme::s_2())
            .child(quiet_button(
                "pane-open",
                crate::assets::Icon::External,
                true,
                t!("menu.open"),
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    let Some((path, is_dir)) = this
                        .preview
                        .as_ref()
                        .map(|p| (p.path.clone(), p.entry.is_dir_like()))
                    else {
                        return;
                    };
                    if is_dir {
                        this.navigate(path, arke_core::NavKind::New, cx);
                    } else {
                        this.open_file(path, cx);
                    }
                }),
            ))
            .when(!is_dir, |d| {
                d.child(quiet_button(
                    "pane-open-with",
                    crate::assets::Icon::OpenWith,
                    true,
                    t!("menu.choose_app"),
                    cx.listener(|this, _: &ClickEvent, window, _| {
                        if let Some(path) = this.preview.as_ref().map(|p| p.path.clone()) {
                            this.choose_app(path, window);
                        }
                    }),
                ))
            })
            .child(quiet_button(
                "pane-copy-path",
                crate::assets::Icon::CopyPath,
                true,
                t!("menu.copy_path"),
                cx.listener(|this, _: &ClickEvent, _, _| {
                    if let Some(p) = this.preview.as_ref() {
                        this.copy_paths(&[(p.path.clone(), p.entry.is_dir_like())]);
                    }
                }),
            ))
            .child(quiet_button(
                "pane-properties",
                crate::assets::Icon::Info,
                true,
                t!("menu.properties"),
                cx.listener(|this, _: &ClickEvent, window, cx| {
                    if let Some(p) = this.preview.as_ref() {
                        let target = (p.path.clone(), p.entry.is_dir_like());
                        this.open_properties(vec![target], window, cx);
                    }
                }),
            ))
            .into_any_element()
    }

    /// The details as a titled list: label on the left, value on the right, grouped by spacing
    /// rather than lines. Values wrap instead of being cut, so a narrow pane still shows all of
    /// them. `raised`: drawn on Quick Look's card, which needs the stronger subtle text.
    fn pane_info(&self, preview: &Preview, raised: bool, cx: &mut Context<Self>) -> AnyElement {
        let location = t!("col.location").into_owned();
        let subtle = if raised {
            theme::text_subtle_raised()
        } else {
            theme::text_subtle()
        };
        // In search results the item's folder isn't the one on screen: its location goes there.
        let reveal = self.search_mode;
        let rows = self.preview_details(preview);
        div()
            .flex()
            .flex_col()
            .text_size(theme::fs_12())
            .gap(theme::s_6())
            .child(
                div()
                    .pb(theme::s_2())
                    .text_color(subtle)
                    .child(t!("preview.info").into_owned()),
            )
            .children(rows.into_iter().enumerate().map(|(ix, (key, value))| {
                let icon = detail_icon(&key);
                let link = reveal && key == location;
                let value = div()
                    .debug_selector(move || format!("pane-info-value-{ix}"))
                    .min_w_0()
                    .text_color(theme::text_muted())
                    .map(|d| {
                        // A path wraps at its separators, so all of it shows.
                        if key == location {
                            d.child(wrappable_path(&value))
                        } else {
                            d.child(value)
                        }
                    });
                // A label column of fixed width with the value right after it, so the eye doesn't
                // cross the pane to pair them.
                div()
                    .flex()
                    .items_start()
                    .gap(theme::s_12())
                    .child(
                        div()
                            .w(detail_label_w())
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(theme::s_6())
                            .text_color(subtle)
                            .children(icon.map(|icon| {
                                gpui::svg()
                                    .path(icon.path())
                                    .size(crate::theme::scaled_px(14.))
                                    .flex_none()
                                    .text_color(subtle)
                            }))
                            .child(key),
                    )
                    .child(div().flex_1().min_w_0().map(|d| {
                        if link {
                            d.child(
                                value
                                    .id("pane-location")
                                    .cursor_pointer()
                                    .hover(|s| s.text_color(theme::text()).underline())
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, _| {
                                        if let Some(path) =
                                            this.preview.as_ref().map(|p| p.path.clone())
                                        {
                                            let _ = this.events_tx.send(AppEvent::RevealPath(path));
                                        }
                                    }))
                                    .tooltip(crate::workspace::tooltip(t!(
                                        "menu.open_file_location"
                                    ))),
                            )
                        } else {
                            d.child(value)
                        }
                    }))
            }))
            .into_any_element()
    }

    /// The rows of the Info list: a label and its value.
    fn preview_details(&self, preview: &Preview) -> Vec<(String, String)> {
        let shell = &self.services.shell;
        let mut rows = vec![(t!("col.type").to_string(), type_label(&preview.entry))];
        if !preview.entry.is_dir_like() {
            rows.push((t!("col.size").to_string(), format_size(preview.entry.size)));
        }
        if let PreviewBody::Image {
            width,
            height,
            info,
            ..
        } = &preview.body
            && file_kind(&preview.entry) != FileKind::Video
            // A drawing has no pixel size of its own; the render's is not its.
            && preview.entry.extension() != "svg"
        {
            rows.push((
                t!("preview.dimensions").to_string(),
                format!("{width} × {height}"),
            ));
            if let Some(info) = info {
                for (key, value) in [
                    ("preview.taken", &info.taken),
                    ("preview.camera", &info.camera),
                    ("preview.lens", &info.lens),
                    ("preview.exposure", &info.exposure),
                ] {
                    if let Some(value) = value {
                        rows.push((t!(key).into_owned(), value.clone()));
                    }
                }
            }
        }
        if let PreviewBody::Gzip(inner)
        | PreviewBody::Text {
            inner: Some(inner), ..
        } = &preview.body
        {
            rows.push((t!("preview.gzip_name").to_string(), inner.name.clone()));
            if let Some(size) = inner.size {
                rows.push((t!("preview.gzip_size").to_string(), format_size(size)));
            }
        }
        if let PreviewBody::Text { encoding, .. } = &preview.body {
            rows.push((
                t!("preview.encoding").to_string(),
                match encoding {
                    TextEncoding::Legacy => t!("preview.encoding_legacy").into_owned(),
                    other => other.label().to_owned(),
                },
            ));
        }
        if let Some(t) = preview.entry.created {
            rows.push((t!("col.created").to_string(), shell.format_time(t)));
        }
        if let Some(t) = preview.entry.modified {
            rows.push((t!("col.modified").to_string(), shell.format_time(t)));
        }
        if let PreviewBody::Pdf(view) = &preview.body {
            rows.push((
                t!("preview.pages").to_string(),
                arke_core::format::format_count(view.render.pages as usize),
            ));
        }
        if let PreviewBody::Font(font) = &preview.body
            && let Some(version) = &font.version
        {
            rows.push((t!("preview.font_version").to_string(), version.clone()));
        }
        rows.extend(office::details(&preview.body));
        rows.push((
            t!("col.location").to_string(),
            preview
                .path
                .parent()
                .map_or_default(|p| p.display().to_string()),
        ));
        rows
    }

    /// Scrollable content (text, Markdown, folders, archives) gets a scrollbar overlay.
    const fn scrolls(body: &PreviewBody) -> bool {
        matches!(
            body,
            PreviewBody::Text { .. }
                | PreviewBody::Markdown(_)
                | PreviewBody::Archive(_)
                | PreviewBody::Folder { .. }
                | PreviewBody::Document(_)
                | PreviewBody::Font(_)
        )
    }

    /// Text that is a table (CSV, TSV): lines stay whole and the preview scrolls sideways instead
    /// of wrapping, so the columns stay lined up.
    fn is_table_text(preview: &Preview) -> bool {
        matches!(preview.body, PreviewBody::Text { .. })
            && std::path::Path::new(preview.entry.name.as_ref())
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("csv") || e.eq_ignore_ascii_case("tsv"))
    }

    /// Stack scrollable content with its scrollbar on the right.
    fn with_preview_scrollbar(
        body: AnyElement,
        scroll: &gpui::ScrollHandle,
        drag: &crate::scrollbar::ScrollbarDrag,
    ) -> AnyElement {
        Self::with_preview_scrollbars(body, scroll, drag, None)
    }

    /// [`Self::with_preview_scrollbar`], plus a sideways bar along the bottom for content that can
    /// be wider than its frame.
    fn with_preview_scrollbars(
        body: AnyElement,
        scroll: &gpui::ScrollHandle,
        drag: &crate::scrollbar::ScrollbarDrag,
        hdrag: Option<&crate::scrollbar::ScrollbarDrag>,
    ) -> AnyElement {
        let pane = div()
            .relative()
            .size_full()
            .child(body)
            .child(crate::scrollbar::scrollbar(scroll.clone(), Rc::clone(drag)))
            .when_some(hdrag, |d, hdrag| {
                d.child(crate::scrollbar::hscrollbar(
                    scroll.clone(),
                    Rc::clone(hdrag),
                ))
            });
        let (pane, capture) = drag.wheel.bind(pane, scroll.clone(), false);
        pane.child(capture)
            .when_some(hdrag, |pane, hdrag| {
                let (pane, capture) =
                    hdrag
                        .wheel
                        .bind_axis(pane, scroll.clone(), gpui::Axis::Horizontal, false);
                pane.child(capture)
            })
            .into_any_element()
    }

    /// `frame_ratio`: width over height of the frame the body is drawn in.
    fn preview_body(
        preview: &Preview,
        scroll: &gpui::ScrollHandle,
        bars: office::SheetBars,
        frame_ratio: f32,
    ) -> AnyElement {
        match &preview.body {
            // Give the element the frame's aspect ratio; otherwise GPUI sizes by the image's own
            // ratio and portrait photos overflow (and a frame hugging a wide picture would cut
            // it off).
            PreviewBody::Image { image, .. } => img(Arc::clone(image))
                .size_full()
                .aspect_ratio(frame_ratio)
                .object_fit(ObjectFit::Contain)
                .rounded(theme::r_8())
                .into_any_element(),
            PreviewBody::Pdf(view) => img(Arc::clone(&view.render.image))
                .size_full()
                .object_fit(ObjectFit::Contain)
                .into_any_element(),
            PreviewBody::Text { lines, .. } => {
                code_view(lines, false, !Self::is_table_text(preview), scroll)
            }
            PreviewBody::Archive(listing) => Self::archive_list(listing, scroll),
            PreviewBody::Gzip(inner) => div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(theme::s_8())
                .px(theme::s_12())
                .text_size(theme::fs_12())
                .text_color(theme::text_subtle())
                .child(kind_icon_for_extension(
                    file_kind(&preview.entry),
                    preview.entry.extension(),
                    crate::theme::scaled_px(64.),
                ))
                .child(div().text_center().child(gzip_summary(inner)))
                .into_any_element(),
            PreviewBody::Markdown(text) => div()
                .id("preview-markdown")
                .size_full()
                .overflow_y_scroll()
                .track_scroll(scroll)
                .p(theme::s_12())
                .map(theme::preview_sheet)
                .child(super::markdown_view::markdown(text, false))
                .into_any_element(),
            PreviewBody::Folder { entries, total } => {
                Self::folder_list(&preview.path, entries, *total, scroll, None)
            }
            PreviewBody::Document(doc) => office::document_body(doc, false, scroll),
            PreviewBody::Workbook(view) => office::sheet_grid(view, false, scroll, Some(bars)),
            PreviewBody::Slides(view) => office::slides_pane(view),
            PreviewBody::Font(font) => font.render(None, scroll),
            PreviewBody::Loading(since) if media_loading(&preview.entry) => {
                media_placeholder(*since, &preview.entry)
            }
            PreviewBody::Loading(since) => loading_skeleton(*since),
            PreviewBody::Cloud => div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(theme::s_8())
                .text_size(theme::fs_12())
                .text_color(theme::text_subtle())
                .child(
                    gpui::svg()
                        .path(crate::assets::Icon::Cloud.path())
                        .size(crate::theme::scaled_px(32.))
                        .text_color(theme::text_subtle()),
                )
                .child(t!("preview.cloud").to_string())
                .into_any_element(),
            PreviewBody::Unreadable(reason) => div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(theme::s_8())
                .px(theme::s_12())
                .text_size(theme::fs_12())
                .text_color(theme::text_subtle())
                .child(kind_icon_for_extension(
                    file_kind(&preview.entry),
                    preview.entry.extension(),
                    crate::theme::scaled_px(32.),
                ))
                .child(div().text_center().child(reason.clone()))
                .into_any_element(),
            PreviewBody::Nothing => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(kind_icon_for_extension(
                    file_kind(&preview.entry),
                    preview.entry.extension(),
                    crate::theme::scaled_px(64.),
                ))
                .into_any_element(),
        }
    }

    /// Folder contents. With `cx` the entries are clickable: enter that folder and select the
    /// clicked item.
    fn folder_list(
        dir: &Path,
        entries: &Arc<Vec<Entry>>,
        total: usize,
        scroll: &gpui::ScrollHandle,
        cx: Option<&mut Context<Self>>,
    ) -> AnyElement {
        Self::folder_list_at(dir, entries, total, None, scroll, cx)
    }

    /// [`folder_list`](Self::folder_list); `zoom` is Quick Look's text scale (`None` in the
    /// pane, which keeps the text size around it).
    fn folder_list_at(
        dir: &Path,
        entries: &Arc<Vec<Entry>>,
        total: usize,
        zoom: Option<f32>,
        scroll: &gpui::ScrollHandle,
        mut cx: Option<&mut Context<Self>>,
    ) -> AnyElement {
        let scale = zoom.unwrap_or(1.);
        if entries.is_empty() {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(theme::fs_12())
                .text_color(theme::text_subtle())
                .child(t!("list.empty").into_owned())
                .into_any_element();
        }
        let rows: Vec<AnyElement> = entries
            .iter()
            .enumerate()
            .map(|(ix, entry)| {
                let row = div()
                    .id(("preview-row", ix))
                    .h((theme::s_24() + theme::s_4()) * scale)
                    .px(theme::s_8())
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(theme::s_8())
                    .rounded(theme::r_8())
                    .when(entry.is_hidden(), |d| d.text_color(theme::text_subtle()))
                    .child(kind_icon_for_extension(
                        file_kind(entry),
                        entry.extension(),
                        theme::icon() * scale,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(SharedString::from(Arc::clone(&entry.name))),
                    );
                match cx.as_deref_mut() {
                    Some(cx) => {
                        let dir = dir.to_path_buf();
                        let name = Arc::clone(&entry.name);
                        row.cursor_pointer()
                            .hover(|s| s.bg(theme::wash()))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.navigate_selecting(
                                    dir.clone(),
                                    arke_core::NavKind::New,
                                    Some(Arc::clone(&name)),
                                    cx,
                                );
                            }))
                            .into_any_element()
                    }
                    None => row.into_any_element(),
                }
            })
            .collect();
        let more = total.saturating_sub(entries.len());
        div()
            .id("preview-folder")
            .size_full()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .track_scroll(scroll)
            .when_some(zoom, |d, zoom| d.text_size(theme::fs_14() * zoom))
            .children(rows)
            .when(more > 0, |d| {
                d.child(
                    div()
                        .px(theme::s_8() * scale)
                        .py(theme::s_4() * scale)
                        .text_size(theme::fs_12() * scale)
                        .text_color(theme::text_subtle())
                        .child(
                            t!(
                                "preview.more_items",
                                count = arke_core::format::format_count(more)
                            )
                            .into_owned(),
                        ),
                )
            })
            .into_any_element()
    }

    /// Archive contents: dimmed parent folder, name, size.
    fn archive_list(listing: &ArchiveListing, scroll: &gpui::ScrollHandle) -> AnyElement {
        Self::archive_list_at(listing, None, scroll)
    }

    /// [`archive_list`](Self::archive_list); `zoom` is Quick Look's text scale (`None` in the
    /// pane, which keeps the text size around it).
    fn archive_list_at(
        listing: &ArchiveListing,
        zoom: Option<f32>,
        scroll: &gpui::ScrollHandle,
    ) -> AnyElement {
        let scale = zoom.unwrap_or(1.);
        let rows: Vec<AnyElement> = listing
            .items
            .iter()
            .take(ARCHIVE_ITEMS)
            .enumerate()
            .map(|(ix, item)| {
                let (dir, name) = match item.path.rsplit_once('/') {
                    Some((dir, name)) => (Some(format!("{dir}/")), name.to_owned()),
                    None => (None, item.path.clone()),
                };
                let icon = if item.is_dir {
                    kind_icon(FileKind::Folder, theme::icon() * scale)
                } else {
                    let ext = Path::new(&name)
                        .extension()
                        .and_then(|ext| ext.to_str())
                        .unwrap_or_default()
                        .to_ascii_lowercase();
                    kind_icon_for_extension(
                        arke_core::filetype::kind_for_extension(&ext),
                        &ext,
                        theme::icon() * scale,
                    )
                };
                div()
                    .id(("archive-row", ix))
                    .h((theme::s_24() + theme::s_4()) * scale)
                    .px(theme::s_8())
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(theme::s_8())
                    .child(icon)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .children(dir.map(|d| {
                                div()
                                    .flex_shrink(1.)
                                    .min_w_0()
                                    .text_ellipsis_start()
                                    .overflow_hidden()
                                    .text_color(theme::text_subtle())
                                    .child(d)
                            }))
                            .child(div().flex_none().child(name)),
                    )
                    .when(!item.is_dir, |d| {
                        d.child(
                            div()
                                .flex_none()
                                .text_size(theme::fs_12() * scale)
                                .text_color(theme::text_subtle())
                                .child(format_size(item.size)),
                        )
                    })
                    .into_any_element()
            })
            .collect();
        let shown = listing.items.len();
        let more = (listing.files + listing.dirs).saturating_sub(shown);
        div()
            .id("preview-archive")
            .size_full()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .track_scroll(scroll)
            .when_some(zoom, |d, zoom| d.text_size(theme::fs_14() * zoom))
            .children(rows)
            .when(more > 0 || !listing.complete, |d| {
                d.child(
                    div()
                        .px(theme::s_8() * scale)
                        .py(theme::s_4() * scale)
                        .text_size(theme::fs_12() * scale)
                        .text_color(theme::text_subtle())
                        .child(if listing.complete {
                            t!(
                                "preview.more_items",
                                count = arke_core::format::format_count(more)
                            )
                            .into_owned()
                        } else {
                            t!("preview.more_unknown").into_owned()
                        }),
                )
            })
            .into_any_element()
    }

    fn details_grid(rows: Vec<(String, String)>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap(theme::s_6())
            .children(rows.into_iter().map(|(k, v)| {
                div()
                    .flex()
                    .gap(theme::s_12())
                    .text_size(theme::fs_12())
                    .child(
                        div()
                            .w(crate::theme::scaled_px(64.))
                            .flex_none()
                            .text_color(theme::text_subtle())
                            .child(k),
                    )
                    .child(
                        // Keep the end of long paths (the levels nearest the file).
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis_start()
                            .text_color(theme::text_muted())
                            .child(v),
                    )
            }))
    }

    /// Divider on the preview pane's left edge: drag to resize the pane (app-wide), double click
    /// to go back to the automatic width. Same feel as the Details column dividers. In the column
    /// view it is the current folder column's divider instead (drag to size that column, double
    /// click to fit it to its names; the preview takes the rest).
    /// `in_gap`: a split tab's shared preview, whose edge is the gap left of its paper.
    pub(super) fn preview_resize_handle(
        &self,
        in_gap: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let dragging = (self.preview_resized
            || self.view_column_resized == Some(crate::prefs::ViewColumn::Current))
            && cx.has_active_drag();
        let edge = DraggedPreviewEdge(cx.entity_id());
        let gap = super::layout::shared_gap();
        div()
            .id("preview-resize")
            .absolute()
            .top_0()
            .bottom_0()
            // Starts on the border and covers the pane's padding: the list's scrollbar stops at
            // the border, so both stay easy to grab.
            .when(!in_gap, |d| d.left_0().w(theme::s_8()))
            // The gap lies over the right pane's box: keep the press from reaching that pane,
            // which would make it the active side and hand the preview (and this drag) over.
            .when(in_gap, |d| d.left(-gap).w(gap).occlude())
            .cursor_col_resize()
            .group("preview-resize")
            .child(
                div()
                    .absolute()
                    .top(if in_gap { theme::r_12() } else { px(0.) })
                    .bottom(if in_gap { theme::r_12() } else { px(0.) })
                    .left(if in_gap { gap / 2. - px(1.) } else { px(0.) })
                    .w(px(2.))
                    .when(in_gap, |d| d.rounded(theme::R_FULL))
                    .when(dragging, |d| d.bg(theme::signal()))
                    .when(!dragging, |d| {
                        d.group_hover("preview-resize", |s| s.bg(theme::signal_line()))
                    }),
            )
            // Where the press started and the width then: the drag moves the edge by as much as
            // the cursor moved, so it neither jumps to the cursor nor lags by the drag threshold.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, _, _| {
                    this.preview_drag_start = Some((e.position.x, this.preview_w()));
                    // In the column view this edge is the current folder column's divider.
                    this.view_column_drag = (this.columns_active() && !in_gap).then(|| {
                        let current = crate::prefs::ViewColumn::Current;
                        (current, e.position.x, this.view_column_shown_width(current))
                    });
                }),
            )
            .on_drag(edge, |_, _, _, cx| cx.new(|_| super::details::ColumnDragView))
            .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                if e.click_count() < 2 {
                    return;
                }
                if this.columns_active() && !in_gap {
                    this.fit_view_column(crate::prefs::ViewColumn::Current, window, cx);
                } else {
                    crate::prefs::set_preview_width(None);
                    this.preview_resized = true;
                    this.save_preview_width(cx);
                }
            }))
    }

    /// The preview's edge moved during a drag. The preview is anchored to the right edge:
    /// dragging left widens it by as much as the cursor moved since the press.
    pub(super) fn drag_preview_edge(
        &mut self,
        e: &gpui::DragMoveEvent<DraggedPreviewEdge>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pane = e.drag(cx).0;
        if pane != cx.entity_id() {
            return;
        }
        if let Some((col, from, start)) = self.view_column_drag {
            self.drag_view_column(col, start + e.event.position.x - from, cx);
            return;
        }
        let Some((from, start)) = self.preview_drag_start else {
            return;
        };
        let room = match self.pane.preview_host {
            Some(shared) if self.hosts_shared_preview() => shared.room,
            _ => {
                super::layout::preview_room(&self.fit_input(self.paper_width, self.screen.0.width))
            }
        };
        let width = (start + from - e.event.position.x).clamp(super::layout::preview_min(), room);
        crate::prefs::set_preview_width(Some(width));
        self.preview_resized = true;
        cx.notify();
    }

    /// After dragging the preview pane's edge: save its width to settings (shared by all windows).
    pub(super) fn save_preview_width(&mut self, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.preview_resized) {
            return;
        }
        let width = crate::prefs::stored_preview_width();
        log::info!("preview pane width: {width:?}");
        crate::settings::SettingsStore::global(cx).update(cx, |store, cx| {
            store.update(|st| st.preview_width = width, cx);
        });
        cx.notify();
    }

    /// The frame height from the share the user dragged the boundary to (`None`: automatic, or the
    /// column isn't measured yet).
    fn dragged_frame_h(&self) -> Option<Pixels> {
        let share = crate::prefs::preview_split()?;
        let column = self.pane_split.get().column;
        (column > px(0.)).then(|| (column * share).max(pane_frame_min_h()))
    }

    /// A strip along the bottom of the preview content: drag it to give the content more or less
    /// of the pane's height (kept as a share of it, app-wide), double click for the automatic
    /// height again.
    fn preview_split_handle(&self, cx: &mut Context<Self>) -> impl IntoElement {
        // Its own row between the frame and the title, taking no height: the negative margin
        // cancels the column's gap above it. It lies in the gap under the frame, so it never
        // covers the content's scrollbars at the frame's bottom edge.
        div()
            .h_0()
            .mt(-theme::s_12())
            .relative()
            .child(self.preview_split_strip(cx))
    }

    fn preview_split_strip(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let dragging = self.pane_split.get().unsaved && cx.has_active_drag();
        div()
            .id("preview-split")
            .absolute()
            .left_0()
            .right_0()
            .top_0()
            .h(theme::s_12())
            .cursor_row_resize()
            .group("preview-split")
            .debug_selector(|| "preview-split".into())
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top_0()
                    .h(px(2.))
                    .when(dragging, |d| d.bg(theme::signal()))
                    .when(!dragging, |d| {
                        d.group_hover("preview-split", |s| s.bg(theme::signal_line()))
                    }),
            )
            // Where the press landed relative to the frame's bottom edge: the drag then moves the
            // edge by as much as the cursor moved.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _, _| {
                    let mut split = this.pane_split.get();
                    let bottom = split.top + this.pane_frame_h.get().unwrap_or_default();
                    split.grab = e.position.y - bottom;
                    this.pane_split.set(split);
                }),
            )
            .on_drag(DraggedPreviewSplit(cx.entity_id()), |_, _, _, cx| {
                cx.new(|_| super::details::ColumnDragView)
            })
            .on_drag_move(cx.listener(Self::drag_preview_split))
            .on_click(cx.listener(|this, e: &ClickEvent, _, cx| {
                if e.click_count() < 2 {
                    return;
                }
                crate::prefs::set_preview_split(None);
                let mut split = this.pane_split.get();
                split.unsaved = true;
                this.pane_split.set(split);
                this.save_preview_split(cx);
            }))
    }

    /// The boundary moved during a drag: the frame's bottom edge follows the cursor, kept as a
    /// share of the pane's height within the limits in `prefs`.
    fn drag_preview_split(
        &mut self,
        e: &gpui::DragMoveEvent<DraggedPreviewSplit>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if e.drag(cx).0 != cx.entity_id() {
            return;
        }
        let mut split = self.pane_split.get();
        if split.column <= px(0.) {
            return;
        }
        let height = e.event.position.y - split.grab - split.top;
        crate::prefs::set_preview_split(Some(f32::from(height) / f32::from(split.column)));
        split.unsaved = true;
        self.pane_split.set(split);
        cx.notify();
    }

    /// After dragging the boundary (or resetting it): save the share to settings (all windows).
    pub(super) fn save_preview_split(&mut self, cx: &mut Context<Self>) {
        let mut split = self.pane_split.get();
        if !std::mem::take(&mut split.unsaved) {
            return;
        }
        self.pane_split.set(split);
        let share = crate::prefs::stored_preview_split();
        log::info!("preview split: {share:?}");
        crate::settings::SettingsStore::global(cx).update(cx, |store, cx| {
            store.update(|st| st.preview_split = share, cx);
        });
        cx.notify();
    }

    /// The side preview (pane or the column view's last column) is on and fits at this width.
    pub(super) fn preview_shown(&self) -> bool {
        (self.preview_pane || self.columns_active()) && self.fit.preview
    }

    /// Side preview pane (inside the paper, right of the list).
    /// What the preview pane shows, for screen readers: the item's name and details.
    pub(super) fn preview_a11y_description(&self) -> Option<String> {
        if self.selection.len() > 1 && !self.search_mode {
            return Some(tn!("preview.selected", self.selection.len()).into_owned());
        }
        let preview = self.preview.as_ref()?;
        let details: Vec<String> = self
            .preview_details(preview)
            .into_iter()
            .map(|(key, value)| format!("{key}: {value}"))
            .collect();
        Some(crate::a11y::item_label(&preview.entry.name, &details))
    }

    pub(super) fn render_preview_pane(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.preview_shown() || self.quick_look {
            return None;
        }
        Some(
            self.preview_column(
                Self::preview_frame(self.fit.preview_w)
                    .border_l_1()
                    .border_color(theme::line()),
                cx,
            ),
        )
    }

    /// The side preview's box, `width` wide.
    pub(super) fn preview_frame(width: Pixels) -> gpui::Div {
        div()
            .w(width)
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .gap(theme::s_12())
            .p(theme::s_16())
    }

    /// What the side preview shows in `pane` (from [`Self::preview_frame`]): the item, a
    /// summary of a multiple selection, or a note that nothing is selected.
    #[allow(
        clippy::too_many_lines,
        reason = "Layouts for each kind (no selection, archive, folder, other) are kept together for easy comparison"
    )]
    pub(super) fn preview_column(&self, pane: gpui::Div, cx: &mut Context<Self>) -> AnyElement {
        // The boundary between the content and the details was released: save its share (app-wide).
        if self.pane_split.get().unsaved && !cx.has_active_drag() {
            let this = cx.entity().downgrade();
            cx.defer(move |cx| {
                let _ = this.update(cx, Self::save_preview_split);
            });
        }
        // Several selected: previewing the cursor item means little, show a summary instead.
        if self.selection.len() > 1 && !self.search_mode {
            return self.selection_summary(pane);
        }
        let Some(preview) = &self.preview else {
            return pane
                .items_center()
                .justify_center()
                .text_size(theme::fs_12())
                .text_color(theme::text_subtle())
                .child(t!("preview.nothing_selected").to_string())
                .into_any_element();
        };
        // Folders and archives: name and summary, the contents filling the column, and the same
        // details as a file's below. Loading has the same layout, so nothing jumps or disappears
        // when the contents come in (#290).
        let contents = match &preview.body {
            PreviewBody::Archive(_) | PreviewBody::Folder { .. } => true,
            PreviewBody::Loading(_) => {
                preview.entry.is_dir_like() || archive_kind(&preview.entry.name).is_some()
            }
            _ => false,
        };
        if contents {
            let summary = match &preview.body {
                PreviewBody::Archive(listing) => archive_summary(listing),
                PreviewBody::Folder { total, .. } => tn!("info.items", *total).into_owned(),
                // Keeps the line, so the list doesn't move up and back.
                _ => "\u{a0}".to_owned(),
            };
            let (scroll, drag) = (
                self.preview_scroll.clone(),
                Rc::clone(&self.preview_scrollbar),
            );
            let list = match &preview.body {
                PreviewBody::Archive(listing) => Self::with_preview_scrollbar(
                    Self::archive_list(listing, &scroll),
                    &scroll,
                    &drag,
                ),
                PreviewBody::Folder { entries, total } => Self::with_preview_scrollbar(
                    Self::folder_list(&preview.path, entries, *total, &scroll, Some(cx)),
                    &scroll,
                    &drag,
                ),
                PreviewBody::Loading(since) => loading_skeleton(*since),
                _ => div().into_any_element(),
            };
            return pane
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap(theme::s_8())
                        .child(div().flex_none().child(kind_icon_for_extension(
                            file_kind(&preview.entry),
                            preview.entry.extension(),
                            crate::theme::scaled_px(20.),
                        )))
                        .child(
                            // Wraps like a file's name, so a narrow pane shows all of it.
                            div()
                                .flex_1()
                                .min_w_0()
                                .font_weight(theme::FW_STRONG)
                                .text_size(theme::fs_15())
                                .child(SharedString::from(
                                    arke_core::tree::leaf(&preview.entry.name).to_owned(),
                                )),
                        ),
                )
                .child(
                    div()
                        .text_size(theme::fs_12())
                        .text_color(theme::text_subtle())
                        .child(summary),
                )
                .child(
                    div()
                        .flex_1()
                        .min_h(crate::theme::scaled_px(96.))
                        .child(list),
                )
                .child(self.pane_info_block(preview, cx))
                .into_any_element();
        }
        // The pane's width follows the window or the user's drag, so the frame keeps the image
        // ratio instead of a fixed height (a fixed 200 px let wide panes push the image over the
        // name).
        let frame_w = self.pane_frame_w();
        // PDFs get a page-shaped frame from the start, so the layout doesn't jump once it renders.
        let paged =
            matches!(file_kind(&preview.entry), FileKind::Pdf | FileKind::Font)
                || office::page_shaped(&preview.entry);
        let auto_h = if paged && !matches!(preview.body, PreviewBody::Cloud) {
            self.pdf_frame_h(frame_w)
        } else {
            self.image_frame_h(frame_w)
        };
        // The height the user dragged the boundary to replaces the automatic one.
        let dragged = self.dragged_frame_h();
        // A picture with a known shape doesn't get a frame taller than it is at this width, so
        // the boundary handle sits right under it.
        let frame_h = hugged_frame_h(
            dragged.unwrap_or(auto_h),
            frame_w,
            Self::content_size(&preview.body),
        );
        // The frame takes up to `frame_h` and gives height back in a short window, so the name and
        // details below it stay on screen. PDF pages fit the height it got (measured at the last
        // layout; drawn once more when that changes).
        let shown = gpui::size(
            frame_w,
            self.pane_frame_h
                .get()
                .map_or(frame_h, |h| h.clamp(pane_frame_min_h(), frame_h)),
        );
        let measured = std::rc::Rc::clone(&self.pane_frame_h);
        let frame_split = Rc::clone(&self.pane_split);
        let measure = gpui::canvas(
            move |bounds, _, _| {
                measured.set(Some(bounds.size.height));
                let mut split = frame_split.get();
                split.top = bounds.origin.y;
                frame_split.set(split);
            },
            move |bounds, (), window, _| {
                if bounds.size.height.clamp(pane_frame_min_h(), frame_h) != shown.height {
                    window.refresh();
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        // The whole column's height, which the dragged share is of. It is known only after the
        // first layout and changes with the window: draw again when it differs from the one used.
        let used_column = self.pane_split.get().column;
        let column_split = Rc::clone(&self.pane_split);
        let share_set = crate::prefs::preview_split().is_some();
        let column_measure = gpui::canvas(
            move |bounds, _, _| {
                let mut split = column_split.get();
                split.column = bounds.size.height;
                column_split.set(split);
            },
            move |bounds, (), window, _| {
                if share_set && bounds.size.height != used_column {
                    window.refresh();
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        pane.relative()
            .child(column_measure)
            .child(
                div()
                    .relative()
                    .min_h(pane_frame_min_h())
                    .overflow_hidden()
                    .debug_selector(|| "preview-frame".into())
                    .map(|d| {
                        if dragged.is_some() {
                            // The dragged height, giving way first when the window is too short.
                            d.h(frame_h).flex_shrink(1.)
                        } else {
                            d.flex_1().max_h(frame_h)
                        }
                    })
                    .child(measure)
                    .child({
                        if let PreviewBody::Pdf(view) = &preview.body {
                            if view.render.pages > 1 {
                                self.pane_pdf_pages(pdf_pane::PdfList::Pane, view, shown, cx)
                            } else {
                                Self::pdf_page_view(&view.render, shown, false)
                            }
                        } else if let PreviewBody::Slides(view) = &preview.body
                            && view.deck.slides.len() > 1
                        {
                            Self::with_preview_scrollbar(
                                office::slides_list(view, frame_w, &self.preview_scroll),
                                &self.preview_scroll,
                                &self.preview_scrollbar,
                            )
                        } else {
                            let body = Self::preview_body(
                                preview,
                                &self.preview_scroll,
                                (
                                    Rc::clone(&self.preview_scrollbar),
                                    Rc::clone(&self.preview_hscrollbar),
                                ),
                                f32::from(shown.width) / f32::from(shown.height).max(1.),
                            );
                            if Self::scrolls(&preview.body) {
                                // A table reaches past the frame sideways: its own bar.
                                Self::with_preview_scrollbars(
                                    body,
                                    &self.preview_scroll,
                                    &self.preview_scrollbar,
                                    Self::is_table_text(preview)
                                        .then_some(&self.preview_hscrollbar),
                                )
                            } else {
                                body
                            }
                        }
                    }),
            )
            .child(self.preview_split_handle(cx))
            .child(div().flex_none().child(Self::pane_title(preview, cx)))
            .when(
                crate::video_preview::supports(&preview.path, &preview.entry),
                |pane| {
                    pane.child(div().flex_none().child(crate::video_preview::control(
                        "pane-play-video",
                        "Play in Quick Look",
                        cx.listener(|this, _, _, cx| this.play_video_preview(cx)),
                    )))
                },
            )
            .child(self.pane_info_block(preview, cx))
            .into_any_element()
    }

    /// The details under the preview, with Gho’s smooth nested scrolling.
    fn pane_info_block(&self, preview: &Preview, cx: &mut Context<Self>) -> AnyElement {
        crate::scrollbar::nested(
            div()
                .id("pane-info-scroll")
                .flex_initial()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.pane_info_scroll.0)
                .child(self.pane_info(preview, false, cx)),
            &self.pane_info_scroll.0,
            Rc::clone(&self.pane_info_scroll.1),
        )
        .flex()
        .flex_col()
        .flex_shrink(1.)
        .min_h_0()
        .into_any_element()
    }

    fn quick_look_video(
        &self,
        preview: &Preview,
        width: Pixels,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let video = self.video_look.as_ref();
        let session = video.filter(|video| !video.failed());
        let started = session.is_some_and(|video| video.started());
        let control = crate::video_preview::icon_control(
            "quick-look-video-control",
            video.map_or("Play video", |video| video.label()),
            video.map_or(crate::assets::Icon::Play, |video| video.icon()),
            cx.listener(|this, _, _, cx| {
                if let Some(video) = &this.video_look {
                    video.toggle();
                } else {
                    this.play_video_preview(cx);
                }
            }),
        );
        let toolbar = match video {
            // Nothing to control; the stage says why.
            Some(video) if video.failed() => None,
            Some(video) => Some(video.toolbar(control, width, cx)),
            None => Some(control.into_any_element()),
        };
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .map(theme::preview_corners)
            .bg(theme::stage())
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .relative()
                    .when(!started, |stage| stage.child(self.quick_look_middle(preview, window, cx)))
                    // Keep the native video surface clear of the previous and next arrows.
                    .children(session.map(|video| div()
                        .absolute()
                        .inset_0()
                        .px(theme::scaled_px(56.))
                        .flex()
                        .flex_col()
                        .child(video.render()))),
            )
            .children(toolbar.map(|toolbar| {
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .min_h(theme::h_bar())
                    .py(theme::s_4())
                    .bg(theme::overlay())
                    .map(theme::preview_corners)
                    .child(toolbar)
            }))
            .into_any_element()
    }

    /// A bounded neighborhood in the same order as the file grid or search results.
    /// Never enumerate a directory or decode full images on the render thread.
    fn photo_strip(&self, card: gpui::Size<Pixels>, cx: &mut Context<Self>) -> Option<AnyElement> {
        let cursor = self.current_cursor()?;
        if !self.show_thumbnails || card.height < theme::scaled_px(270.) {
            return None;
        }
        let edge = theme::scaled_px(if card.width >= theme::scaled_px(900.) { 48. } else { 40. });
        let gap = theme::s_4();
        let stacked = card.width < theme::scaled_px(730.);
        let room = if stacked { card.width } else { card.width - theme::scaled_px(460.) };
        let slots = [7usize, 5, 3].into_iter()
            .find(|&count| (edge + gap) * count as f32 + theme::s_16() <= room)?;
        let view = if self.search_mode { None } else { self.view() };
        let results = self.search_results.as_ref();
        let entry_at = |ix: usize| {
            if self.search_mode {
                results?.hits.get(ix).map(|hit| &hit.entry)
            } else {
                view.as_ref()?.get(ix)
            }
        };
        if !arke_core::filetype::can_thumbnail(entry_at(cursor)?) {
            return None;
        }
        let mut photos = Vec::with_capacity(slots);
        let mut left = cursor;
        let mut right = cursor;
        photos.push(cursor);
        for _ in 0..24 {
            if left > 0 {
                left -= 1;
                if entry_at(left).is_some_and(arke_core::filetype::can_thumbnail) {
                    photos.push(left);
                }
            }
            if photos.len() == slots { break; }
            right += 1;
            if entry_at(right).is_some_and(arke_core::filetype::can_thumbnail) {
                photos.push(right);
            }
            if photos.len() == slots || (left == 0 && entry_at(right).is_none()) { break; }
        }
        if photos.len() < 2 { return None; }
        photos.sort_unstable();
        let mut keys = Vec::with_capacity(photos.len());
        let mut tiles = Vec::with_capacity(photos.len());
        let mut allowed_dir = None;
        let folder = self.current_path();
        for ix in photos {
            let entry = entry_at(ix)?;
            // Reuse the view resolved above during zoom and navigation.
            let path = if self.search_mode {
                self.path_at(ix)?.0
            } else {
                folder?.join(&*entry.name)
            };
            let dir = path.parent()?;
            if allowed_dir.as_deref() != Some(dir) {
                if !self.media_ok(dir, cx) { continue; }
                allowed_dir = Some(dir.to_path_buf());
            }
            let key = crate::media::MediaKey::at(path, entry, Some(96))?;
            let media = self.media.read(cx);
            let exact = media.get(&key);
            let needs_key = exact.is_some();
            let picture = exact.or_else(|| media.get_or_nearby(&key));
            // Keep loaded strip images in the wanted set while the card is open.
            // An existing grid image at another resolution needs no second decode.
            if needs_key || picture.is_none() { keys.push(key); }
            let active = ix == cursor;
            let label = SharedString::from(Arc::clone(&entry.name));
            tiles.push(div()
                .id(("photo-thumb", ix))
                .debug_selector(move || format!("photo-thumb-{ix}"))
                .a11y_button(label.clone())
                .tooltip(super::tooltip(label))
                .aria_selected(active)
                .size(edge).flex_none().flex().items_center().justify_center()
                .rounded(theme::r_8()).p(theme::s_2())
                .border_2().border_color(if active { theme::signal() } else { theme::clear() })
                .bg(if active { theme::signal_wash() } else { theme::wash() })
                .when(!active, |d| d.cursor_pointer()
                    .hover(|s| s.bg(theme::wash_strong()).border_color(theme::line_strong()))
                    .active(|s| s.bg(theme::selection()).border_color(theme::signal_line())))
                .child(match picture {
                    // Keep the entire frame visible for portraits and panoramas.
                    Some(image) => img(image).size_full().rounded(theme::r_4())
                        .object_fit(ObjectFit::Contain).into_any_element(),
                    None => kind_icon_for_extension(FileKind::Image, entry.extension(), theme::icon()),
                })
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    if !active { this.select_index(ix, cx); }
                })));
        }
        if tiles.len() < 2 { return None; }
        if self.quick_look {
            let owner = cx.entity_id();
            self.media.update(cx, |store, _| store.want_filmstrip(owner, keys));
        }
        let tray = floating_panel("photo-strip", cx).debug_selector(|| "photo-strip".to_owned())
            .p(theme::s_4()).gap(gap).children(tiles);
        Some(div().absolute().left_0().w_full().flex().justify_center()
            .bottom(if stacked { theme::scaled_px(56.) } else { theme::s_12() })
            .child(tray).into_any_element())
    }

    /// Keep the image stage fixed as tools appear and disappear. The audio
    /// player has its own compact proportions, independent of the document card.
    pub(super) fn render_quick_look(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let leaving = match &self.closing_quick_look {
            _ if self.quick_look => None,
            Some(ghost) => Some(ghost.id("quick-look-leave")),
            None => return None,
        };
        let _area = crate::liquid_glass::Area::QuickLook.enter();
        let preview = self.preview.as_ref()?;
        let viewport = window.viewport_size();
        let photo = preview.is_photo();
        let audio = self.audio_look.is_some();
        let expanded = photo && self.zoom.expanded;
        let size = if audio {
            audio_card(viewport)
        } else if photo || (matches!(preview.body, PreviewBody::Loading(_))
            && file_kind(&preview.entry) == FileKind::Image)
        {
            photo_card(viewport, self.zoom.expanded)
        } else {
            look_card(viewport)
        };
        let opacity = if photo { self.zoom.overlay.opacity(Instant::now(), window) } else { 1. };
        let show_tools = photo && opacity > 0.;
        let strip = if show_tools { self.photo_strip(size, cx) } else { None };
        // Retain the bounded filmstrip while hidden to avoid thumbnail churn on wheel zoom.
        let cover = if !photo && self.quick_look {
            let owner = cx.entity_id();
            let key = self.audio_look.as_ref().and_then(|_| {
                crate::media::MediaKey::at(preview.path.clone(), &preview.entry, Some(192))
            });
            self.media.update(cx, |store, _| {
                let image = key.as_ref().and_then(|k| store.get_or_nearby(k));
                store.want_filmstrip(owner, key.into_iter().collect());
                image
            })
        } else { None };
        let audio_cover = cover.clone().filter(|_| audio);
        let card = div()
            .id("quick-look")
            .debug_selector(|| "quick-look".into())
            .a11y_lazy(gpui::Role::Dialog, || preview.entry.name.to_string())
            .w(size.width)
            .h(size.height)
            .flex()
            .flex_col()
            .rounded(theme::r_12())
            // The player is one piece, without a bar on top.
            .bg(if audio { theme::paper() } else { theme::overlay() })
            .shadow(theme::elev_3())
            .overflow_hidden()
            .ui_font()
            .text_size(theme::fs_14())
            .text_color(theme::text())
            .on_click(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, e: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_preview_menu(e.position, window, cx);
                    // Else focus goes back to the list, and the menu never sees Esc.
                    window.prevent_default();
                }),
            )
            .when(!expanded, |card| card.child(self.quick_look_header(preview, size, cover, cx)))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(if let Some(audio) = &self.audio_look {
                        audio.render(size, audio_cover.as_deref())
                    } else if crate::video_preview::supports(&preview.path, &preview.entry) {
                        self.quick_look_video(preview, size.width, window, cx)
                    } else {
                        self.quick_look_middle(preview, window, cx)
                            .into_any_element()
                    })
                    .when(!audio && !photo, |stage| stage
                        .children(self.quick_look_arrow(false, false, cx))
                        .children(self.quick_look_arrow(true, false, cx)))
                    .when(show_tools, |stage| stage.child(
                        div().absolute().top_0().left_0().size_full().opacity(opacity)
                            .children(self.quick_look_arrow(false, true, cx))
                            .children(self.quick_look_arrow(true, true, cx))
                            .children(self.photo_tools(preview, size.width, window.scale_factor(), cx))
                            .children(strip)
                            .when(expanded, |layer| layer.child(div().absolute().top_0().left_0()
                                .w_full().bg(floating_fill())
                                .child(self.quick_look_header(preview, size, None, cx))))
                    )),
            )
            .when(!photo && !audio && self.video_look.is_none(), |card| {
                card.child(self.quick_look_footer(preview, size.width))
            });
        if let Some(id) = leaving {
            // Dismissed: veil and card fade out together. The veil lets clicks through to the list
            // at once; only the card is covered.
            let veil = div()
                .w(viewport.width)
                .h(viewport.height)
                .flex()
                .items_center()
                .justify_center()
                .bg(theme::scrim_strong())
                .child(crate::motion::inert(card));
            return Some(
                deferred(anchored().position(point(px(0.), px(0.))).child(
                    gpui::AnimationExt::with_animation(veil, id, crate::motion::exit(), |el, t| {
                        crate::motion::slide_out(el, t, 0., 0.)
                    }),
                ))
                .with_priority(2)
                .into_any_element(),
            );
        }
        // The veil covers the whole window (sidebar and title bar too) and occludes everything
        // under it, so neither the wheel nor clicks reach the list behind.
        let veil = div()
            .id("quick-look-veil")
            .occlude()
            .w(viewport.width)
            .h(viewport.height)
            .flex()
            .items_center()
            .justify_center()
            .bg(theme::scrim_strong())
            // The wheel belongs to Quick Look (it scrolls documents and zooms images); the list
            // must not scroll underneath.
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .when(photo, |veil| veil.on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                if this.zoom.overlay.pointer != Some(event.position) && event.pressed_button.is_none() {
                    this.zoom.overlay.pointer = Some(event.position);
                    if this.zoom.overlay.phase != ToolPhase::Zooming {
                        this.show_photo_controls(cx);
                    }
                }
            })))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.close_quick_look(cx)))
            .child(crate::motion::appear(
                card,
                "quick-look-card",
                0.,
                crate::motion::SLIDE_LG,
            ));
        Some(
            deferred(
                anchored()
                    .position(point(px(0.), px(0.)))
                    .child(crate::motion::appear(veil, "quick-look-veil", 0., 0.)),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }

    fn quick_look_arrow(&self, forward: bool, photo: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let cursor = self.current_cursor()?;
        let available = if forward {
            cursor + 1 < self.list_len()
        } else {
            cursor > 0
        };
        let audio = self.audio_look.is_some();
        if !available && !audio {
            return None;
        }
        let (id, label, rotation) = if forward {
            ("ql-next-item", t!("preview.next_item"), 0.)
        } else {
            (
                "ql-prev-item",
                t!("preview.prev_item"),
                std::f32::consts::PI,
            )
        };
        Some(
            div()
                .id(id)
                .debug_selector(move || id.into())
                .when(!audio, |d| d.absolute()
                    .top(gpui::relative(0.5))
                    .mt(-theme::h_ctl() / 2.)
                    .when(forward, |d| d.right(theme::s_12()))
                    .when(!forward, |d| d.left(theme::s_12())))
                .size(theme::h_ctl())
                .flex()
                .items_center()
                .justify_center()
                .rounded(theme::R_FULL)
                .occlude()
                .cursor_pointer()
                .when(photo, |d| d.on_hover(cx.listener(PhotoOverlay::hover)))
                .when(!audio, |d| floating_glass(d.size(theme::scaled_px(36.)).mt(-theme::scaled_px(18.)), theme::R_FULL))
                .when(audio, |d| d.relative().size(theme::h_ctl_sm()).rounded(theme::r_8()))
                .when(available, |d| crate::liquid_glass::hover(d, if audio { theme::r_8() } else { theme::R_FULL }))
                .a11y_button(label.clone()).a11y_disabled(!available)
                .tooltip(super::tooltip(label.into_owned()))
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .when(!available, |d| d.opacity(0.4).cursor_default())
                .when(available, |d| d.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.look_step(forward, cx);
                })))
                .child(
                    gpui::svg()
                        .path(crate::assets::Icon::ChevronRight.path())
                        .size(theme::icon())
                        .text_color(theme::text())
                        .with_transformation(gpui::Transformation::rotate(gpui::radians(rotation))),
                )
                .into_any_element(),
        )
    }

    /// Between Quick Look's bars: the stage, all of the card's width (the preview is what Quick
    /// Look is for; the details stay one line in the title bar).
    fn quick_look_middle(
        &self,
        preview: &Preview,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .debug_selector(|| "ql-stage".into())
            .flex_1()
            .min_h_0()
            .relative()
            .border_y_1()
            .border_color(theme::line())
            .bg(look_backdrop(preview))
            .when(preview.is_photo() && !self.zoom.expanded, theme::preview_corners)
            .child(self.quick_look_body(preview, window, cx))
            .children(self.doc_zoom_chip(preview, cx))
            .child(Self::look_wheel_capture(cx))
    }

    /// Document zoom chip ("150%"), shown only while zoomed; a click goes back to 100%. Images
    /// have their own.
    fn doc_zoom_chip(&self, preview: &Preview, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.zoom.doc == DOC_ZOOM_NORMAL
            || matches!(
                preview.body,
                PreviewBody::Image { .. }
                    | PreviewBody::Loading(_)
                    | PreviewBody::Nothing
                    | PreviewBody::Gzip(_)
            )
        {
            return None;
        }
        let tip = SharedString::from(t!("preview.doc_zoom_tip").into_owned());
        Some(floating(
            div().id("ql-doc-zoom-pill").child(
                div()
                    .id("ql-doc-zoom")
                    .debug_selector(|| "ql-doc-zoom".into())
                    .a11y_button(tip.clone())
                    .h(theme::h_ctl())
                    .px(theme::s_12())
                    .flex()
                    .items_center()
                    .rounded(theme::R_FULL)
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::wash_strong()).text_color(theme::text()))
                    .tooltip(super::tooltip(tip))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.reset_doc_zoom(cx);
                    }))
                    .child(format!("{:.0}%", self.doc_zoom() * 100.)),
            ),
            true,
        ))
    }

    /// Multi-page PDFs use the same continuous list at every zoom level.
    fn pdf_look(&self, view: &PdfView, cx: &mut Context<Self>) -> AnyElement {
        if view.render.pages > 1 {
            let frame = self.look_pdf_list_frame();
            return div()
                .size_full()
                .px(theme::s_12())
                .child(self.pane_pdf_pages(pdf_pane::PdfList::QuickLook, view, frame, cx))
                .into_any_element();
        }
        if self.doc_zoom() <= 1. {
            return div()
                .size_full()
                .pt(pdf_pad())
                .px(pdf_pad())
                .pb(pdf_pad_bottom())
                .child(Self::pdf_page_view(
                    &view.render,
                    self.look_pdf_area(),
                    true,
                ))
                .into_any_element();
        }
        let page = fit_rect(
            Bounds::new(Point::default(), self.look_pdf_area()),
            view.render.width,
            view.render.height,
        )
        .size;
        let sheet = div()
            .w(page.width)
            .h(page.height)
            .flex_none()
            .rounded(theme::r_4())
            .overflow_hidden()
            .shadow(theme::elev_float())
            .child(img(Arc::clone(&view.render.image)).size_full());
        // Sized explicitly: centered while narrower than the stage, scrolling sideways when wider.
        let width = (page.width + pdf_pad() * 2.).max(self.look_area().width);
        let scroller = div()
            .id("ql-pdf-scroll")
            .size_full()
            .overflow_scroll()
            .track_scroll(&self.look_scroll)
            .child(
                div()
                    .w(width)
                    .flex()
                    .justify_center()
                    .pt(pdf_pad())
                    .px(pdf_pad())
                    .pb(pdf_pad_bottom())
                    .child(sheet),
            )
            .into_any_element();
        div()
            .relative()
            .size_full()
            .child(Self::with_preview_scrollbar(
                scroller,
                &self.look_scroll,
                &self.look_scrollbar,
            ))
            .into_any_element()
    }

    /// Floating previous / `label` / next pill at the bottom of the stage; the buttons turn pages
    /// like ← and →. `can` enables previous and next, `buttons` gives their ids and tooltips.
    pub(super) fn page_pill(
        label: String,
        can: (bool, bool),
        buttons: [(&'static str, String); 2],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let [(prev_id, prev_tip), (next_id, next_tip)] = buttons;
        floating(
            div()
                .id("ql-pages")
                .child(super::ghost_button(
                    prev_id,
                    crate::assets::Icon::ArrowLeft,
                    can.0,
                    prev_tip,
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.turn_pdf_page(PageTurn::Prev, cx);
                    }),
                ))
                .child(
                    div()
                        .min_w(crate::theme::scaled_px(96.))
                        .px(theme::s_4())
                        .flex()
                        .justify_center()
                        .child(label),
                )
                .child(super::ghost_button(
                    next_id,
                    crate::assets::Icon::ArrowRight,
                    can.1,
                    next_tip,
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.turn_pdf_page(PageTurn::Next, cx);
                    }),
                )),
            false,
        )
    }

    fn item_position(&self) -> String {
        t!(
            "preview.position",
            index = arke_core::format::format_count(self.current_cursor().map_or(0, |i| i + 1)),
            total = arke_core::format::format_count(self.list_len()),
        ).into_owned()
    }

    fn photo_tools(&self, preview: &Preview, card_width: Pixels, scale: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let PreviewBody::Image { width, height, .. } = preview.body else { return None };
        let position = self.item_position();
        let (width, height) = self.zoom.rotation.dimensions(width, height);
        let tight = card_width < theme::scaled_px(400.);
        let fit = self.photo_fit(width, height, scale);
        let min = fit.size.width / actual_size(width, height, scale).width;
        let level = if self.zoom.on { self.zoom.scale.max(min) } else { min };
        let step = |up: bool, cx: &mut Context<Self>| {
            let (id, label, symbol, enabled) = if up {
                ("ql-zoom-in", "Zoom in (Ctrl++)", "+", level < ZOOM_MAX)
            } else {
                ("ql-zoom-out", "Zoom out (Ctrl+-)", "−", level > min)
            };
            photo_button(id, label)
                .a11y_disabled(!enabled)
                .text_size(theme::fs_15())
                .when(!enabled, |d| d.opacity(0.4).cursor_default())
                .when(enabled, |d| d.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    let center = this.zoom.view.get().center();
                    this.wheel_zoom(center, if up { 1. } else { -1. }, window.scale_factor(), cx);
                    this.show_photo_controls(cx);
                    cx.stop_propagation();
                })))
                .child(symbol)
        };
        let turn = |clockwise: bool, cx: &mut Context<Self>| {
            let (id, label, icon) = if clockwise {
                ("ql-rotate-right", "Rotate right", crate::assets::Icon::Refresh)
            } else {
                ("ql-rotate-left", "Rotate left", crate::assets::Icon::RotateLeft)
            };
            photo_button(id, label)
                .child(gpui::svg().path(icon.path()).size(theme::icon()).text_color(theme::text()))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.turn_preview(clockwise, cx);
                    cx.stop_propagation();
                }))
        };
        let tip = if self.zoom.on { "Fit to window (Ctrl+0)" }
            else if min >= 1. { "Zoom to 200%" } else { "Actual size (100%)" };
        let label = if !self.zoom.on && !tight {
            format!("{} ({:.0}%)", t!("preview.zoom_fit"), level * 100.)
        } else {
            format!("{:.0}%", level * 100.)
        };
        let separator = || div().w(px(1.)).h(theme::s_16()).mx(theme::s_4()).bg(theme::line_strong());
        let tools = floating_panel("ql-zoom-pill", cx)
            .debug_selector(|| "ql-zoom-pill".into()).p(theme::s_4())
            .child(step(false, cx))
            .child(photo_button("ql-zoom", tip)
                .w(theme::scaled_px(if tight { 48. } else { 72. }))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.toggle_zoom(this.zoom.view.get().center(), window.scale_factor(), cx);
                    this.show_photo_controls(cx);
                    cx.stop_propagation();
                }))
                .child(label))
            .child(step(true, cx))
            .child(separator())
            .child(turn(false, cx))
            .child(turn(true, cx));
        let (expand, icon) = if self.zoom.expanded {
            ("Restore preview", crate::assets::Icon::WinRestore)
        } else {
            ("Expand preview", crate::assets::Icon::ExpandPhoto)
        };
        let summary = floating_panel("ql-file-details", cx)
            .debug_selector(|| "ql-file-details".into()).p(theme::s_4())
            .when(!tight, |d| d
                .child(div().mx(theme::s_6()).max_w(theme::scaled_px(96.)).truncate().child(position)))
            .child(photo_button("ql-expand", expand)
                .child(gpui::svg().path(icon.path()).size(theme::icon()).text_color(theme::text()))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.zoom.expanded = !this.zoom.expanded;
                    this.zoom.motion.set(None);
                    this.show_photo_controls(cx);
                    cx.notify();
                    cx.stop_propagation();
                })));
        Some(div().absolute().bottom(theme::s_12()).left_0().w_full()
            .px(theme::s_12()).flex().items_center().justify_between()
            .child(tools).child(summary).into_any_element())
    }

    /// Quick Look title bar: kind icon, name over a details line (type, size, modified...), then
    /// Open, Open with, Show in folder (search results) and Close. A name too long for the bar
    /// shows whole on hover.
    fn quick_look_header(
        &self, preview: &Preview, card: gpui::Size<Pixels>, cover: Option<Arc<RenderImage>>, cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let leaf = arke_core::tree::leaf(&preview.entry.name);
        let name = if leaf.len() == preview.entry.name.len() {
            SharedString::from(Arc::clone(&preview.entry.name))
        } else {
            SharedString::from(leaf.to_owned())
        };
        let is_dir = preview.entry.is_dir_like();
        let compact = card.width < theme::scaled_px(440.);
        let audio = self.audio_look.is_some();
        // A song's cover and title are the top of the player rather than a title bar.
        let small = card.width < theme::scaled_px(510.) || crate::audio_preview::is_short(card);
        let picture = match audio {
            true if small => theme::h_ctl(),
            true => theme::scaled_px(72.),
            false => theme::h_ctl(),
        };
        div()
            .map(|d| if audio {
                let pad = crate::audio_preview::pad(card);
                d.pt(if small { theme::s_8() } else { pad }).pb(if small { theme::s_4() } else { theme::s_16() })
            } else {
                d.h(theme::h_bar())
            })
            .flex_none()
            .flex()
            .map(|d| if audio && !small { d.items_start() } else { d.items_center() })
            .gap(if compact { theme::s_4() } else if audio && !small { theme::s_16() } else { theme::s_12() })
            .pl(if audio { crate::audio_preview::pad(card) } else if compact { theme::s_8() } else { theme::s_16() })
            .pr(if audio && !small { theme::s_16() } else { theme::s_8() })
            .when(!compact, |d| d.child(match cover {
                Some(image) => img(image).size(picture).flex_none()
                    .rounded(if audio && !small { theme::r_8() } else { theme::r_4() }).object_fit(ObjectFit::Cover).into_any_element(),
                None => kind_icon_for_extension(file_kind(&preview.entry),
                    preview.entry.extension(), if audio { picture } else { theme::icon_lg() }),
            }))
            .child(if let Some(player) = &self.audio_look {
                player.heading(name, &preview.entry, small)
            } else {
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id("ql-name")
                            .truncate()
                            .font_weight(theme::FW_STRONG)
                            .tooltip(super::tooltip(name.clone()))
                            .child(name),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(theme::fs_12())
                            .text_color(theme::text_subtle_raised())
                            .child(self.look_meta(preview)),
                    )
                    .into_any_element()
            })
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(if compact { px(0.) } else { theme::s_4() })
                    .when(audio, |d| d
                        .children(self.quick_look_arrow(false, false, cx))
                        .children(self.quick_look_arrow(true, false, cx)))
                    .child(open_button(
                        "ql-open",
                        false,
                        cx.listener(|this, _: &ClickEvent, _, cx| this.look_open(cx)),
                    ))
                    .when(!is_dir, |d| {
                        d.child(super::ghost_button(
                            "ql-open-with",
                            crate::assets::Icon::OpenWith,
                            true,
                            t!("menu.choose_app"),
                            cx.listener(|this, _: &ClickEvent, window, cx| {
                                if let Some(path) = this.preview.as_ref().map(|p| p.path.clone()) {
                                    this.choose_app(path, window);
                                }
                                cx.stop_propagation();
                            }),
                        ))
                    })
                    // In the folder itself the item is already selected behind the card; in search
                    // results, go to it.
                    .when(self.search_mode, |d| {
                        d.child(super::ghost_button(
                            "ql-reveal",
                            crate::assets::Icon::Folder,
                            true,
                            t!("menu.open_file_location"),
                            cx.listener(|this, _: &ClickEvent, _, _| {
                                if let Some(path) = this.preview.as_ref().map(|p| p.path.clone()) {
                                    let _ = this.events_tx.send(AppEvent::RevealPath(path));
                                }
                            }),
                        ))
                    })
                    .child(
                        div()
                            .w(px(1.))
                            .h(theme::s_16())
                            .mx(theme::s_4())
                            .bg(theme::line()),
                    )
                    .child(super::ghost_button(
                        "quick-look-close",
                        crate::assets::Icon::Close,
                        true,
                        format!("{} (Esc)", t!("toast.close")),
                        cx.listener(|this, _: &ClickEvent, _, cx| this.close_quick_look(cx)),
                    )),
            )
    }

    /// The details under the name: type, document information, and modified date.
    fn look_meta(&self, preview: &Preview) -> String {
        let entry = &preview.entry;
        let mut parts = vec![type_label(entry)];
        // Keep the stage as tall as possible. The native transport replaces
        // the usual footer, so keep size and item position by the file name.
        if self.video_look.is_some() {
            parts.push(format_size(entry.size));
            parts.push(self.item_position());
        }
        match &preview.body {
            PreviewBody::Image { width, height, .. } if preview.is_photo() => {
                // A drawing has no size of its own.
                if entry.extension() != "svg" {
                    parts.push(format!("{width} × {height}"));
                }
                parts.push(format_size(entry.size));
            }
            PreviewBody::Folder { total, .. } => {
                parts.push(tn!("info.items", *total).into_owned());
            }
            PreviewBody::Archive(listing) => parts.push(archive_summary(listing)),
            _ if entry.is_dir_like() => {}
            body => match body {
                PreviewBody::Pdf(view) => {
                    parts.push(tn!("preview.pages_n", view.render.pages as usize).into_owned());
                }
                PreviewBody::Slides(view) => {
                    parts.push(tn!("preview.slides_n", view.deck.count).into_owned());
                }
                PreviewBody::Workbook(view) => {
                    parts.push(tn!("preview.sheets_n", view.book.names.len()).into_owned());
                }
                PreviewBody::Text { encoding, .. } => parts.push(match encoding {
                    TextEncoding::Legacy => t!("preview.encoding_legacy").into_owned(),
                    other => other.label().to_owned(),
                }),
                _ => {}
            },
        }
        if let Some(time) = entry.modified {
            parts.push(self.services.shell.format_time(time));
        }
        parts.join(" · ")
    }

    /// Keep file metadata centered, even when the optional hints or item counter change width.
    fn quick_look_footer(&self, preview: &Preview, width: Pixels) -> impl IntoElement + use<> {
        let entry = &preview.entry;
        let details = if entry.is_dir_like() {
            None
        } else {
            let size = format_size(entry.size);
            Some(match &preview.body {
                PreviewBody::Image { width, height, .. }
                    if file_kind(entry) != FileKind::Video && entry.extension() != "svg" =>
                {
                    format!("{size}  ·  {width} × {height}")
                }
                _ => size,
            })
        };
        // The only item here: nothing to step to.
        let alone = self.list_len() < 2;
        let pages = match &preview.body {
            PreviewBody::Pdf(view) => view.render.pages > 1,
            PreviewBody::Slides(view) => view.deck.slides.len() > 1,
            _ => false,
        };
        let hint = |keys: &[&'static str], label: String| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(theme::s_4())
                .children(keys.iter().copied().map(key_cap))
                .child(div().ml(theme::s_2()).child(label))
        };
        div()
            .h(theme::h_ctx())
            .flex_none()
            .flex()
            .items_center()
            .gap(theme::s_8())
            .px(theme::s_16())
            .text_size(theme::fs_12())
            .text_color(theme::text_subtle_raised())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(theme::s_8())
                    .overflow_hidden()
                    .when(width >= look_hints_min_w() + theme::scaled_px(120.), |d| {
                        d.when(!alone, |d| {
                            d.child(hint(&["↑", "↓"], t!("preview.ql_key_move").into_owned()))
                        })
                        .when(pages, |d| {
                            d.child(hint(&["←", "→"], t!("preview.ql_key_pages").into_owned()))
                        })
                    })
                    .when(width >= theme::scaled_px(640.), |d| {
                        d.child(
                            if crate::video_preview::supports(&preview.path, &preview.entry)
                            {
                                hint(&["Space"], "Play / pause".to_owned())
                            } else {
                                hint(&["Enter"], t!("menu.open").into_owned())
                            },
                        )
                        .child(hint(&["Esc"], t!("toast.close").into_owned()))
                    }),
            )
            .children(details.map(|details| {
                let details = SharedString::from(details);
                div()
                    .id("ql-file-details")
                    .tooltip(super::tooltip(details.clone()))
                    .debug_selector(|| "ql-file-details".into())
                    .max_w(width / 2.)
                    .truncate()
                    .text_color(theme::text_muted())
                    .child(details)
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .justify_end()
                    .overflow_hidden()
                    .when(!alone, |d| d.child(div().truncate().child(self.item_position()))),
            )
    }

    /// Quick Look's Open: enter a folder, or open a file with its default app; either way Quick
    /// Look closes.
    fn look_open(&mut self, cx: &mut Context<Self>) {
        let Some((path, is_dir)) = self
            .preview
            .as_ref()
            .map(|p| (p.path.clone(), p.entry.is_dir_like()))
        else {
            return;
        };
        self.close_quick_look(cx);
        if is_dir {
            self.navigate(path, arke_core::NavKind::New, cx);
        } else {
            self.open_file(path, cx);
        }
    }

    /// Quick Look's previous / next buttons: the item before or after the cursor, as ↑ and ↓ do
    /// in a list.
    fn look_step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(cursor) = self.current_cursor() else {
            return;
        };
        let next = if forward {
            cursor + 1
        } else if let Some(prev) = cursor.checked_sub(1) {
            prev
        } else {
            return;
        };
        if next < self.list_len() {
            self.select_index(next, cx);
        }
    }
}

/// Quick Look card size for a window: most of it, keeping a margin on every side, and no larger
/// than [`theme::ql_max_w()`] × [`theme::ql_max_h()`] on big screens.
pub(crate) fn look_card(viewport: gpui::Size<Pixels>) -> gpui::Size<Pixels> {
    let side = |total: Pixels, max: Pixels| {
        let margin = (total * (1. - LOOK_SHARE) / 2.).max(theme::ql_margin());
        (total - margin * 2.).min(max).max(px(1.))
    };
    gpui::size(
        side(viewport.width, theme::ql_max_w()),
        side(viewport.height, theme::ql_max_h()),
    )
}

fn photo_card(viewport: gpui::Size<Pixels>, expanded: bool) -> gpui::Size<Pixels> {
    if expanded { viewport } else { look_card(viewport) }
}

fn audio_card(viewport: gpui::Size<Pixels>) -> gpui::Size<Pixels> {
    let width = (viewport.width - theme::s_24()).clamp(px(1.), theme::scaled_px(680.));
    let height = if width < theme::scaled_px(510.) { theme::scaled_px(292.) }
        else { theme::scaled_px(316.) };
    gpui::size(width, height.min(viewport.height - theme::s_24()).max(px(1.)))
}

fn floating_fill() -> gpui::Rgba {
    gpui::Rgba { a: 0.82, ..theme::paper() }
}

/// The face of a control that floats over a preview: a pane of glass that bends and frosts what is
/// under it, or a plain fill where glass is off.
fn floating_glass(el: gpui::Stateful<gpui::Div>, radius: Pixels) -> gpui::Stateful<gpui::Div> {
    // Tinted enough to read its text over a white page.
    let tint = crate::liquid_glass::tint(theme::paper(), 0.68);
    match crate::liquid_glass::surface(radius, tint, 1., 1.) {
        Some(glass) => el.rounded(radius).child(glass),
        None => el.rounded(radius).bg(floating_fill()).border_1().border_color(theme::line_strong()),
    }
}

fn photo_button(id: &'static str, label: &'static str) -> gpui::Stateful<gpui::Div> {
    let button = div().id(id).debug_selector(move || id.into()).a11y_button(label)
        .tooltip(super::tooltip(label)).relative()
        .size(theme::h_ctl_sm()).flex().items_center().justify_center()
        .rounded(theme::r_8()).cursor_pointer();
    crate::liquid_glass::hover(button, theme::r_8())
}

fn floating_panel(id: &'static str, cx: &mut Context<Explorer>) -> gpui::Stateful<gpui::Div> {
    floating_glass(div().id(id).relative(), theme::r_12())
        .occlude().flex().items_center().flex_none()
        .on_hover(cx.listener(PhotoOverlay::hover))
        .text_color(theme::text()).text_size(theme::fs_12())
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

/// Quick Look's stage (between the title and bottom bars and their hairlines) for a window.
fn look_stage(viewport: gpui::Size<Pixels>) -> gpui::Size<Pixels> {
    let card = look_card(viewport);
    gpui::size(
        card.width,
        (card.height - theme::h_bar() - theme::h_ctx() - px(2.)).max(px(1.)),
    )
}

/// Width of the label column in the preview pane's Info list (the icon and the longest label).
fn detail_label_w() -> gpui::Pixels {
    crate::theme::scaled_px(108.)
}

/// A path that may wrap after each separator: the line breaker doesn't break after a backslash by
/// itself, so a zero-width space after every one gives it the place to. Spaces inside names become
/// no-break spaces, so a name like "Project 2026" isn't split at its space.
fn wrappable_path(path: &str) -> String {
    path.replace(' ', "\u{a0}").replace('\\', "\\\u{200b}")
}

/// The small icon in front of a detail in the preview pane's Info list, by the detail's (translated)
/// label.
fn detail_icon(key: &str) -> Option<crate::assets::Icon> {
    use crate::assets::Icon;
    // One icon per row, so no two rows of one item look alike.
    let icons = [
        ("col.type", Icon::FileExt),
        ("col.size", Icon::Drive),
        ("col.created", Icon::Calendar),
        ("col.modified", Icon::Clock),
        ("col.location", Icon::Folder),
        ("preview.dimensions", Icon::Dimensions),
        ("preview.taken", Icon::Image),
        ("preview.camera", Icon::Camera),
        ("preview.lens", Icon::Lens),
        ("preview.exposure", Icon::Sun),
        ("preview.encoding", Icon::Font),
        ("preview.gzip_name", Icon::FtArchive),
        ("preview.gzip_size", Icon::Zip),
        ("preview.pages", Icon::PageLine),
        ("preview.sheets", Icon::FtSheet),
        ("preview.slides", Icon::FtSlides),
    ];
    icons
        .into_iter()
        .find(|(label, _)| t!(*label) == key)
        .map(|(_, icon)| icon)
}

/// A small icon button for actions next to content (the preview pane's title row): its icon
/// lights up on a light wash under the mouse, where toolbars' `ghost_button` uses the stronger
/// pressed wash.
fn quiet_button(
    id: &'static str,
    icon: crate::assets::Icon,
    enabled: bool,
    tip: impl std::fmt::Display,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    use crate::a11y::A11yExt as _;
    use crate::workspace::TooltipBelowExt as _;
    let tip = SharedString::from(tip.to_string());
    div()
        .id(id)
        .group(id)
        .a11y_button(tip.clone())
        .a11y_disabled(!enabled)
        .size(theme::h_ctl_sm())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(theme::r_8())
        .when(enabled, |d| {
            crate::liquid_glass::hover(d.cursor_pointer(), theme::r_8())
                .on_click(on_click)
        })
        .child(
            gpui::svg()
                .path(icon.path())
                .size(theme::icon())
                .text_color(theme::text_muted())
                .when(enabled, |s| {
                    s.group_hover(id, |s| s.text_color(theme::text()))
                }),
        )
        .tooltip_below(tip)
}

/// What sits behind Quick Look's content: the darker stage for images, PDFs and pages to read (so
/// they read edge to edge, or as a sheet), paper for text and code, the card itself for lists and
/// empty states.
fn look_backdrop(preview: &Preview) -> gpui::Rgba {
    match &preview.body {
        // Pages to read sit on the stage too, as a sheet (see the Markdown and document bodies).
        PreviewBody::Image { .. }
        | PreviewBody::Pdf(_)
        | PreviewBody::Slides(_)
        | PreviewBody::Markdown(_)
        | PreviewBody::Document(_) => theme::stage(),
        PreviewBody::Loading(_) if media_loading(&preview.entry) => theme::stage(),
        PreviewBody::Text { .. } | PreviewBody::Font(_) => theme::surface(),
        _ => theme::overlay(),
    }
}

/// Kinds Quick Look shows on the darker stage (images, PDF pages, slides).
fn on_stage(entry: &Entry) -> bool {
    matches!(file_kind(entry), FileKind::Image | FileKind::Pdf)
        || arke_core::office::office_kind(&entry.name)
            == Some(arke_core::office::OfficeKind::Presentation)
}

/// Media that waits behind a picture-shaped placeholder: what lands on the stage as a picture
/// (images, PDF pages, slides) and a video, which lands as its frame.
fn media_loading(entry: &Entry) -> bool {
    on_stage(entry) || file_kind(entry) == FileKind::Video
}

/// A pill floating at the bottom of Quick Look's stage (page control, zoom). It occludes, so
/// clicks on it don't reach the image underneath.
/// `end` puts it in the bottom-right corner instead of the middle.
fn floating(pill: gpui::Stateful<gpui::Div>, end: bool) -> AnyElement {
    div()
        .absolute()
        .bottom(theme::s_12())
        .left_0()
        .right_0()
        .px(theme::s_12())
        .flex()
        .when(end, gpui::Styled::justify_end)
        .when(!end, gpui::Styled::justify_center)
        .child(
            pill.occlude()
                .h(theme::h_ctl() + theme::s_4())
                .p(theme::s_2())
                .flex()
                .items_center()
                .gap(theme::s_2())
                .rounded(theme::R_FULL)
                .bg(theme::overlay())
                .shadow(theme::elev_float())
                .text_size(theme::fs_12())
                .text_color(theme::text_muted()),
        )
        .into_any_element()
}

/// "Open" text button (Quick Look's title bar and its empty states); `primary` fills it with the
/// accent.
fn open_button(
    id: &'static str,
    primary: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let label = SharedString::from(t!("menu.open").into_owned());
    div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .a11y_button(label.clone())
        .h(if primary {
            theme::h_ctl()
        } else {
            theme::h_ctl_sm()
        })
        .px(if primary {
            theme::s_16()
        } else {
            theme::s_12()
        })
        .flex()
        .flex_none()
        .items_center()
        .rounded(theme::r_8())
        .cursor_pointer()
        .text_size(if primary {
            theme::fs_14()
        } else {
            theme::fs_12()
        })
        .when(primary, |d| {
            d.bg(theme::signal())
                .text_color(theme::on_signal())
                .hover(|s| s.opacity(0.9))
        })
        .when(!primary, |d| {
            crate::liquid_glass::hover(d.bg(theme::wash()), theme::r_8())
        })
        .on_click(on_click)
        .child(label)
        .when(!primary, |button| button.gap(theme::s_6()).child(
            gpui::svg().path(crate::assets::Icon::External.path())
                .size(theme::s_12()).text_color(theme::text())
        ))
}

/// Quick Look's empty states: the kind icon large, a title, an optional detail line, and an Open
/// button.
fn look_empty(icon: AnyElement, detail: Option<SharedString>, open: AnyElement) -> AnyElement {
    look_empty_titled(icon, t!("preview.no_preview").into_owned().into(), detail, open)
}

fn look_empty_titled(
    icon: AnyElement,
    title: SharedString,
    detail: Option<SharedString>,
    open: AnyElement,
) -> AnyElement {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(theme::s_8())
        .px(theme::s_24())
        .child(div().mb(theme::s_8()).child(icon))
        .child(
            div()
                .text_size(theme::fs_15())
                .font_weight(theme::FW_STRONG)
                .child(title),
        )
        .children(detail.map(|detail| {
            div()
                .max_w(theme::tooltip_max_w())
                .text_center()
                .text_size(theme::fs_12())
                .text_color(theme::text_subtle_raised())
                .child(detail)
        }))
        .child(div().mt(theme::s_12()).child(open))
        .into_any_element()
}

/// A key in Quick Look's hints, like the toolbar's shortcut badges but legible on the card.
fn key_cap(key: &'static str) -> impl IntoElement {
    div()
        .min_w(theme::s_16())
        .px(theme::s_4())
        .flex()
        .justify_center()
        .rounded(theme::r_4())
        .bg(theme::wash_strong())
        .text_size(theme::fs_11())
        .child(key)
}

/// Smallest card width that still shows the key hints next to the position.
fn look_hints_min_w() -> gpui::Pixels {
    crate::theme::scaled_px(640.)
}
/// Share of the window Quick Look takes (before the margin and size caps).
const LOOK_SHARE: f32 = 0.88;
/// Room around a PDF page on the stage; below it the floating page control sits clear of the page.
fn pdf_pad() -> gpui::Pixels {
    theme::s_24()
}
fn pdf_pad_bottom() -> gpui::Pixels {
    crate::theme::scaled_px(56.)
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum ToolPhase {
    #[default]
    Visible,
    Zooming,
    Idle,
}

#[derive(Default)]
struct PhotoOverlay {
    pointer: Option<Point<Pixels>>,
    over_tools: bool,
    deadline: Option<Instant>,
    sleeper: Option<gpui::Task<()>>,
    phase: ToolPhase,
    transition: Option<(Instant, f32)>,
}

impl PhotoOverlay {
    fn alpha(&self, now: Instant) -> f32 {
        let target = if self.phase == ToolPhase::Visible { 1. } else { 0. };
        if let Some((start, from)) = self.transition && crate::motion::enabled() {
            let duration = if self.phase == ToolPhase::Zooming { crate::motion::FAST } else { crate::motion::BASE };
            let t = now.saturating_duration_since(start).as_secs_f32() / duration.as_secs_f32();
            if t < 1. {
                return from + (target - from) * crate::motion::ease_in_out(t);
            }
        }
        target
    }

    fn opacity(&self, now: Instant, window: &Window) -> f32 {
        let alpha = self.alpha(now);
        if self.phase == ToolPhase::Visible && alpha < 1. || self.phase != ToolPhase::Visible && alpha > 0. {
            window.request_animation_frame();
        }
        alpha
    }

    // Reverse a fade from its current opacity, even on rapid wheel / pointer changes.
    fn transition_to(&mut self, phase: ToolPhase, now: Instant) {
        self.transition = Some((now, self.alpha(now)));
        self.phase = phase;
    }

    fn hover(this: &mut Explorer, inside: &bool, _: &mut Window, cx: &mut Context<Explorer>) {
        if this.zoom.overlay.phase == ToolPhase::Visible {
            this.zoom.overlay.over_tools = *inside;
            if !inside && this.quick_look {
                this.show_photo_controls(cx);
            }
        }
    }
}

/// The original stays available to the preview pane. Only the displayed turn
/// needs a second pixel buffer, and repeated clicks share a single worker.
#[derive(Default)]
struct PhotoRotation {
    desired: u8,
    shown: u8,
    image: Option<Arc<RenderImage>>,
    task: Option<gpui::Task<()>>,
}

impl PhotoRotation {
    fn dimensions(&self, width: u32, height: u32) -> (u32, u32) {
        if self.shown % 2 == 1 { (height, width) } else { (width, height) }
    }
}

fn turn_photo(source: &RenderImage, turns: u8) -> Option<Arc<RenderImage>> {
    let size = source.size(0);
    // Rotation is a pixel permutation. Keep GPUI's channel order unchanged.
    let pixels = image::ImageBuffer::<image::Rgba<u8>, _>::from_raw(
        size.width.0 as u32, size.height.0 as u32, source.as_bytes(0)?,
    )?;
    let output = match turns {
        1 => image::imageops::rotate90(&pixels),
        2 => image::imageops::rotate180(&pixels),
        3 => image::imageops::rotate270(&pixels),
        _ => return None,
    };
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(output)])))
}

/// Quick Look zoom: fit to window by default; the wheel zooms around the pointer, a click toggles
/// actual size (one image pixel per screen pixel), and a drag pans. Everything else (text,
/// documents, listings, PDF pages) zooms in steps with Ctrl+wheel, kept from item to item until
/// Quick Look closes.
pub(crate) struct Zoom {
    // Wheel ticks accumulate against the target. Paint samples the motion independently.
    motion: Cell<Option<ZoomMotion>>,
    pending_full: bool,
    overlay: PhotoOverlay,
    rotation: PhotoRotation,
    expanded: bool,
    /// Step in [`DOC_ZOOMS`] for everything but images
    doc: usize,
    /// Wheel notches not yet turned into a document zoom step or a page turn (touchpads send
    /// fractions)
    wheel: f32,
    on: bool,
    /// Displayed size relative to actual size (1.0 = 100%) while `on`.
    scale: f32,
    /// Full-resolution image (long side up to [`ZOOM_SIDE`]); until loaded, the preview image is
    /// scaled up
    full: Option<Arc<RenderImage>>,
    generation: u64,
    /// Image top-left relative to the image area's top-left
    pan: Point<Pixels>,
    /// Press position and last position; releasing without much movement counts as a click
    press: Option<(Point<Pixels>, Point<Pixels>)>,
    /// Image area bounds, known after paint
    view: Rc<Cell<Bounds<Pixels>>>,
    /// Whether this image needs something behind it on a stage of this color ([`lost_on`])
    lost: RefCell<Option<(gpui::ImageId, gpui::Rgba, bool)>>,
}

impl Default for Zoom {
    fn default() -> Self {
        Self {
            motion: Cell::new(None),
            pending_full: false,
            overlay: PhotoOverlay::default(),
            rotation: PhotoRotation::default(),
            expanded: false,
            doc: DOC_ZOOM_NORMAL,
            wheel: 0.,
            on: false,
            scale: 0.,
            full: None,
            generation: 0,
            pan: Point::default(),
            press: None,
            view: Rc::default(),
            lost: RefCell::default(),
        }
    }
}

#[derive(Clone, Copy)]
struct ZoomMotion {
    from: Bounds<Pixels>,
    start: Instant,
    duration: Duration,
    slope: f32,
}

impl ZoomMotion {
    // Match the incoming zoom velocity on repeated wheel ticks. Limiting the
    // tangent to [0, 3] keeps the interpolation monotonic on quick reversals.
    fn next_slope(self, target: Bounds<Pixels>, next: Pixels, shown: Pixels, now: Instant, duration: Duration) -> f32 {
        let t = (now.saturating_duration_since(self.start).as_secs_f32() / self.duration.as_secs_f32()).min(1.);
        let delta = next - shown;
        if delta.abs() < px(0.01) { return 0.; }
        let rate = (1. - t) * (6. * t + self.slope * (1. - 3. * t));
        let velocity = (target.size.width - self.from.size.width) * rate / self.duration.as_secs_f32();
        (velocity * duration.as_secs_f32() / delta).clamp(0., 3.)
    }


    fn sample(self, target: Bounds<Pixels>, now: Instant) -> Bounds<Pixels> {
        let elapsed = now.saturating_duration_since(self.start);
        if elapsed >= self.duration {
            return target;
        }
        // Interpolate origin and size together so the point beneath the pointer stays fixed.
        let t = elapsed.as_secs_f32() / self.duration.as_secs_f32();
        let t = crate::motion::ease_in_out(t) + self.slope * t * (1. - t).powi(2);
        let lerp = |a: Pixels, b: Pixels| a + (b - a) * t;
        Bounds::new(
            point(lerp(self.from.origin.x, target.origin.x), lerp(self.from.origin.y, target.origin.y)),
            gpui::size(
                lerp(self.from.size.width, target.size.width),
                lerp(self.from.size.height, target.size.height),
            ),
        )
    }
}

impl Zoom {
    #[cfg(test)]
    pub(crate) fn photo_turns(&self) -> u8 { self.rotation.shown }

    #[cfg(test)]
    pub(crate) fn photo_state(&self) -> (Option<f32>, u64) {
        (self.on.then_some(self.scale), self.generation)
    }

    fn target(&self, fit: Bounds<Pixels>, actual: gpui::Size<Pixels>, area: gpui::Size<Pixels>) -> Bounds<Pixels> {
        if !self.on {
            return fit;
        }
        let ratio = self.scale.max(fit.size.width / actual.width);
        let size = gpui::size(actual.width * ratio, actual.height * ratio);
        Bounds::new(clamp_pan(self.pan, size, area), size)
    }

    fn sample(&self, target: Bounds<Pixels>, now: Instant) -> Bounds<Pixels> {
        if let Some(motion) = self.motion.get() {
            if crate::motion::enabled() && now.saturating_duration_since(motion.start) < motion.duration {
                return motion.sample(target, now);
            }
            self.motion.set(None);
        }
        target
    }
}

/// Quick Look's document zoom steps (text size, or PDF page size relative to fitting the stage).
const DOC_ZOOMS: [f32; 10] = [0.75, 0.9, 1., 1.1, 1.25, 1.5, 1.75, 2., 2.5, 3.];
const DOC_ZOOM_NORMAL: usize = 2;
/// Longest side (device pixels) a zoomed PDF page is rendered at; past it the page is scaled up
/// (a full-screen page at 300 % would otherwise be a 100 MB bitmap).
const PDF_ZOOM_SIDE: f32 = 4096.;

/// Preview pane frame ratio: pane width minus 32 padding, to height
const PANE_IMAGE_RATIO: f32 = 268. / 200.;

/// The preview pane's left edge being dragged, in this pane (in split view both panes see the
/// drag; only the one it started in resizes).
#[derive(Clone, Copy, Debug)]
pub(crate) struct DraggedPreviewEdge(pub(super) gpui::EntityId);

/// The boundary between the preview content and the details below it being dragged, in this pane.
#[derive(Clone, Copy, Debug)]
pub(crate) struct DraggedPreviewSplit(pub(super) gpui::EntityId);

/// Where the side preview was drawn at the last layout, and the drag of the boundary between its
/// content frame and its details. Measured while drawing and read by the drag, which works from
/// the cursor's position, so it is a `Cell` shared with the drawing callbacks.
#[derive(Clone, Copy, Default)]
pub(crate) struct PaneSplit {
    /// Window y of the frame's top edge.
    top: Pixels,
    /// Height of the whole pane column, padding included.
    column: Pixels,
    /// How far below the frame's bottom edge the press landed, so the edge doesn't jump to the
    /// cursor.
    grab: Pixels,
    /// Dragged or reset but not saved yet (saved when the mouse is released).
    unsaved: bool,
}
/// Pane frame for PDFs: height to width, a little squatter than A4 so details still fit
const PDF_FRAME_RATIO: f32 = 1.3;
/// The least height the side preview's frame keeps when the window is short (it gives up the rest
/// so the name and details stay on screen).
fn pane_frame_min_h() -> gpui::Pixels {
    crate::theme::scaled_px(96.)
}
/// The frame height for a picture of `content` pixels (`None`: not a picture): `frame_h`, or less
/// when the picture fitted to `frame_w` is shorter, but never below the smallest frame.
fn hugged_frame_h(
    frame_h: gpui::Pixels,
    frame_w: gpui::Pixels,
    content: Option<(u32, u32)>,
) -> gpui::Pixels {
    match content {
        Some((w, h)) if w > 0 && h > 0 => {
            let fitted = frame_w * (h as f32 / w as f32);
            frame_h.min(fitted).max(pane_frame_min_h().min(frame_h))
        }
        _ => frame_h,
    }
}
/// Long side of the high-res image for "actual size" (4096² × 4 ≈ 64 MB)
const ZOOM_SIDE: u32 = 4096;
#[derive(Clone, Copy)]
enum PhotoZoom {
    Fit,
    Actual,
    Step(f32),
}

/// Zoom change per wheel notch
const ZOOM_STEP: f32 = 1.2;
/// Largest zoom (relative to actual size)
const ZOOM_MAX: f32 = 16.;
/// Max items counted for the multi-select summary (beyond that only the count is shown)
const SUMMARY_MAX: usize = 5_000;
/// Number of kinds listed in the multi-select summary
const KINDS_SHOWN: usize = 6;

/// Fit-to-window rect of the image within the image area (centered, aspect kept).
fn fit_rect(view: Bounds<Pixels>, width: u32, height: u32) -> Bounds<Pixels> {
    let aspect = width as f32 / height.max(1) as f32;
    let (vw, vh) = (view.size.width, view.size.height);
    let fw = vw.min(vh * aspect);
    let fh = fw / aspect;
    Bounds::new(
        point(
            view.origin.x + (vw - fw) / 2.,
            view.origin.y + (vh - fh) / 2.,
        ),
        gpui::size(fw, fh),
    )
}

/// Image size at 100% (logical pixels).
fn actual_size(width: u32, height: u32, scale: f32) -> gpui::Size<Pixels> {
    gpui::size(px(width as f32 / scale), px(height as f32 / scale))
}

/// Where Quick Look draws the image when not zoomed: fitted to the area, but never enlarged past
/// its actual size (`scale` is the window's scale factor). A small image stays sharp at 1:1 in
/// the middle instead of being blown up into a blur; the wheel still zooms past that.
fn shown_rect(view: Bounds<Pixels>, width: u32, height: u32, scale: f32) -> Bounds<Pixels> {
    let fit = fit_rect(view, width, height);
    let actual = actual_size(width, height, scale);
    if fit.size.width <= actual.width {
        return fit;
    }
    Bounds::new(
        point(
            view.origin.x + (view.size.width - actual.width) / 2.,
            view.origin.y + (view.size.height - actual.height) / 2.,
        ),
        actual,
    )
}

/// Where a photo rests in Quick Look before it is zoomed, in a stage of `area`: a small margin
/// frames it, except in the expanded view, which gives it everything.
fn photo_rest(
    area: gpui::Size<Pixels>,
    expanded: bool,
    (width, height): (u32, u32),
    scale: f32,
) -> Bounds<Pixels> {
    let margin = if expanded { px(0.) } else { theme::s_12() };
    let room = gpui::size(
        (area.width - margin * 2.).max(px(1.)),
        (area.height - margin * 2.).max(px(1.)),
    );
    shown_rect(Bounds::new(point(margin, margin), room), width, height, scale)
}

/// Whether a see-through picture (BGRA pixels) would be hard to make out on a ground of `stage`:
/// a good part of what it draws is about as light as that. A dark logo in the dark theme.
fn lost_on(pixels: &[u8], stage: gpui::Rgba) -> bool {
    let light = |r: f32, g: f32, b: f32| 0.3 * r + 0.59 * g + 0.11 * b;
    let ground = light(stage.r, stage.g, stage.b) * 255.;
    // A few thousand pixels tell; an odd step doesn't keep hitting the same column.
    let step = (pixels.len() / 4 / 8192).max(1) | 1;
    let (mut clear, mut solid, mut close) = (0_usize, 0_usize, 0_usize);
    for p in pixels.chunks_exact(4).step_by(step) {
        if p[3] < 128 {
            clear += 1;
            continue;
        }
        solid += 1;
        if (light(p[2].into(), p[1].into(), p[0].into()) - ground).abs() < 40. {
            close += 1;
        }
    }
    clear * 50 > solid && close * 4 > solid
}

/// A checkerboard under `rect`, drawn only where it shows in the stage of `area`.
fn checkerboard(rect: Bounds<Pixels>, area: gpui::Size<Pixels>) -> AnyElement {
    let shown = rect.intersect(&Bounds::new(Point::default(), area));
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let (light, dark) = theme::checker();
            window.paint_quad(gpui::fill(bounds, light));
            let cell = theme::s_12();
            let (columns, rows) = (
                (bounds.size.width / cell).ceil() as usize,
                (bounds.size.height / cell).ceil() as usize,
            );
            for row in 0..rows {
                for column in (row % 2..columns).step_by(2) {
                    let at = bounds.origin + point(cell * column as f32, cell * row as f32);
                    let square = Bounds::new(at, gpui::size(cell, cell)).intersect(&bounds);
                    window.paint_quad(gpui::fill(square, dark));
                }
            }
        },
    )
    .absolute()
    .left(shown.origin.x)
    .top(shown.origin.y)
    .w(shown.size.width)
    .h(shown.size.height)
    .into_any_element()
}

/// An image larger than the area can't be dragged past its edges; a smaller one stays centered.
fn clamp_pan(
    pan: Point<Pixels>,
    content: gpui::Size<Pixels>,
    view: gpui::Size<Pixels>,
) -> Point<Pixels> {
    let axis = |p: Pixels, c: Pixels, v: Pixels| {
        if c > v {
            p.max(v - c).min(px(0.))
        } else {
            (v - c) / 2.
        }
    };
    point(
        axis(pan.x, content.width, view.width),
        axis(pan.y, content.height, view.height),
    )
}

impl Explorer {
    fn show_photo_controls(&mut self, cx: &mut Context<Self>) {
        self.schedule_photo_tools(ToolPhase::Visible, cx);
    }

    /// One timer per active preview. Wheel bursts postpone the reveal, then the
    /// regular inactivity timeout takes over. No background ticks while idle.
    fn schedule_photo_tools(&mut self, phase: ToolPhase, cx: &mut Context<Self>) {
        const IDLE: Duration = Duration::from_millis(2400);
        const SETTLE: Duration = Duration::from_millis(420);
        let overlay = &mut self.zoom.overlay;
        let now = Instant::now();
        let mut deadline = now + if phase == ToolPhase::Zooming { SETTLE } else { IDLE };
        overlay.deadline = Some(deadline);
        if overlay.phase != phase {
            overlay.transition_to(phase, now);
            overlay.over_tools = false;
            // A scroll needs a shorter deadline than a pending idle timer.
            overlay.sleeper = None;
            cx.notify();
        }
        if overlay.sleeper.is_some() { return; }
        overlay.sleeper = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(deadline.saturating_duration_since(Instant::now())).await;
                let keep_waiting = this.update(cx, |this, cx| {
                    let overlay = &mut this.zoom.overlay;
                    if let Some(later) = overlay.deadline && later > deadline {
                        deadline = later;
                        return true;
                    }
                    let now = Instant::now();
                    if overlay.phase == ToolPhase::Zooming {
                        overlay.transition_to(ToolPhase::Visible, now);
                        deadline = now + IDLE;
                        overlay.deadline = Some(deadline);
                        cx.notify();
                        return true;
                    }
                    if !overlay.over_tools {
                        overlay.transition_to(ToolPhase::Idle, now);
                        cx.notify();
                    }
                    overlay.sleeper = None;
                    false
                });
                if !matches!(keep_waiting, Ok(true)) { break; }
            }
        }));
    }

    fn turn_preview(&mut self, clockwise: bool, cx: &mut Context<Self>) {
        let rotation = &mut self.zoom.rotation;
        rotation.desired = (rotation.desired + if clockwise { 1 } else { 3 }) % 4;
        self.show_photo_controls(cx);
        self.update_rotation(cx);
    }

    fn update_rotation(&mut self, cx: &mut Context<Self>) {
        let Some(PreviewBody::Image { image, .. }) = self.preview.as_ref().map(|p| &p.body)
        else { return; };
        let turns = self.zoom.rotation.desired;
        if turns == 0 {
            self.apply_turn(0, None, cx);
            return;
        }
        if self.zoom.rotation.task.is_some() { return; }
        let source = self.zoom.full.as_ref().unwrap_or(image).clone();
        let id = source.id;
        self.zoom.rotation.task = Some(cx.spawn(async move |this, cx| {
            let rotated = cx.background_executor().spawn(async move { turn_photo(&source, turns) }).await;
            let _ = this.update(cx, |this, cx| {
                this.zoom.rotation.task = None;
                if this.zoom.rotation.desired != turns
                    || this.zoom.full.as_ref().is_some_and(|full| full.id != id)
                {
                    this.update_rotation(cx);
                } else if rotated.is_some() {
                    this.apply_turn(turns, rotated, cx);
                }
            });
        }));
    }

    fn apply_turn(&mut self, turns: u8, image: Option<Arc<RenderImage>>, cx: &mut Context<Self>) {
        let rotation = &mut self.zoom.rotation;
        if let Some(old) = std::mem::replace(&mut rotation.image, image) {
            crate::media::drop_image_later(old, cx);
        }
        if rotation.shown != turns {
            rotation.shown = turns;
            self.zoom.on = false;
            self.zoom.motion.set(None);
            self.zoom.press = None;
        }
        cx.notify();
    }

    /// Back to fit-to-window, dropping the high-res image.
    pub(super) fn reset_zoom(&mut self, cx: &mut Context<Self>) {
        self.zoom.overlay = PhotoOverlay::default();
        if let Some(old) = std::mem::take(&mut self.zoom.rotation).image {
            crate::media::drop_image_later(old, cx);
        }
        if let Some(image) = self.zoom.full.take() {
            crate::media::drop_image_later(image, cx);
        }
        self.zoom.on = false;
        self.zoom.motion.set(None);
        self.zoom.pending_full = false;
        self.zoom.press = None;
        self.zoom.generation += 1;
    }

    pub(super) fn handle_zoom_image(
        &mut self,
        generation: u64,
        image: Option<Arc<RenderImage>>,
        cx: &mut Context<Self>,
    ) {
        if generation == self.zoom.generation {
            self.zoom.pending_full = false;
        }
        match image {
            Some(image) if generation == self.zoom.generation && self.zoom.on => {
                if let Some(old) = self.zoom.full.replace(image) {
                    crate::media::drop_image_later(old, cx);
                }
                if self.zoom.rotation.desired != 0 { self.update_rotation(cx); }
                cx.notify();
            }
            Some(image) => crate::media::drop_image_later(image, cx),
            None => {}
        }
    }

    fn toggle_zoom(&mut self, at: Point<Pixels>, scale: f32, cx: &mut Context<Self>) {
        let action = if self.zoom.on { PhotoZoom::Fit } else { PhotoZoom::Actual };
        self.change_photo_zoom(at, action, scale, cx);
    }

    fn wheel_zoom(&mut self, at: Point<Pixels>, notches: f32, scale: f32, cx: &mut Context<Self>) {
        if notches.is_finite() && notches != 0. {
            self.change_photo_zoom(at, PhotoZoom::Step(notches), scale, cx);
        }
    }

    fn change_photo_zoom(&mut self, at: Point<Pixels>, action: PhotoZoom, scale: f32, cx: &mut Context<Self>) {
        let Some(PreviewBody::Image { width, height, .. }) = self.preview.as_ref().map(|p| &p.body)
        else { return };
        let (width, height) = self.zoom.rotation.dimensions(*width, *height);
        let view = self.zoom.view.get();
        if view.size.width <= px(0.) || view.size.height <= px(0.) || width == 0 || height == 0 {
            return;
        }
        let actual = actual_size(width, height, scale);
        let fit = photo_rest(view.size, self.zoom.expanded, (width, height), scale);
        let min = fit.size.width / actual.width;
        let target = self.zoom.target(fit, actual, view.size);
        let current = target.size.width / actual.width;
        let (next, duration) = match action {
            PhotoZoom::Step(n) => ((current * ZOOM_STEP.powf(n)).clamp(min, ZOOM_MAX), crate::motion::BASE),
            // When fit is already 1:1, make a click useful on small images too.
            PhotoZoom::Actual => (if min >= 1. { 2. } else { 1. }, crate::motion::BASE),
            PhotoZoom::Fit => (min, crate::motion::BASE),
        };
        if (next - current).abs() < f32::EPSILON && self.zoom.on == (next > min) {
            return;
        }
        let now = Instant::now();
        let shown = self.zoom.sample(target, now);
        let pointer = at - view.origin;
        let anchor = if matches!(action, PhotoZoom::Actual) {
            point(view.size.width / 2., view.size.height / 2.)
        } else {
            pointer
        };
        let size = gpui::size(actual.width * next, actual.height * next);
        let pan = point(
            anchor.x - size.width * ((pointer.x - shown.origin.x) / shown.size.width).clamp(0., 1.),
            anchor.y - size.height * ((pointer.y - shown.origin.y) / shown.size.height).clamp(0., 1.),
        );
        self.zoom.pan = clamp_pan(pan, size, view.size);
        self.zoom.on = next > min;
        self.zoom.scale = next;
        self.zoom.motion.set(crate::motion::enabled().then(|| {
            let slope = self.zoom.motion.get().map_or(1.6, |previous| {
                previous.next_slope(target, size.width, shown.size.width, now, duration)
            });
            ZoomMotion { from: shown, start: now, duration, slope }
        }));
        if self.zoom.on && width.max(height) as f32 * next > IMAGE_SIDE as f32 {
            self.load_full_image(width, height);
        }
        cx.notify();
    }

    /// The preview image is at most `IMAGE_SIDE` on the long side; when zoomed, load a sharp one
    /// in the background if the original is larger.
    fn load_full_image(&mut self, width: u32, height: u32) {
        if !self.zoom.pending_full && self.zoom.full.is_none() && width.max(height) > IMAGE_SIDE {
            let Some(path) = self.preview.as_ref().map(|p| p.path.clone()) else { return };
            self.zoom.pending_full = true;
            self.zoom.generation += 1;
            let generation = self.zoom.generation;
            let fs = Arc::clone(&self.services.fs);
            let tx = self.events_tx.clone();
            spawn_thread("zoom-image", move || {
                let image = fs
                    .read(&path, arke_core::filetype::MAX_THUMBNAIL_SOURCE)
                    .ok()
                    .and_then(|bytes| arke_core::thumbs::decode_photo(&bytes, ZOOM_SIDE).ok())
                    .and_then(|photo| crate::media::to_render_image(photo.image));
                let _ = tx.send(AppEvent::ZoomImage { generation, image });
            });
        }
    }

    fn pan_zoom(&mut self, delta: Point<Pixels>, scale: f32, cx: &mut Context<Self>) {
        let Some(PreviewBody::Image { width, height, .. }) = self.preview.as_ref().map(|p| &p.body)
        else { return };
        let area = self.zoom.view.get().size;
        let (width, height) = self.zoom.rotation.dimensions(*width, *height);
        let actual = actual_size(width, height, scale);
        let fit = photo_rest(area, self.zoom.expanded, (width, height), scale);
        let shown = self.zoom.sample(self.zoom.target(fit, actual, area), Instant::now());
        self.zoom.motion.set(None);
        self.zoom.scale = shown.size.width / actual.width;
        self.zoom.pan = clamp_pan(shown.origin + delta, shown.size, area);
        cx.notify();
    }

    /// Quick Look's image area: the stage between the title and bottom bars. Computed from the
    /// window rather than measured, so the first frame and the PDF render size already match.
    fn look_area(&self) -> gpui::Size<Pixels> {
        look_stage(self.screen.0)
    }

    fn photo_area(&self) -> gpui::Size<Pixels> {
        if !self.preview.as_ref().is_some_and(Preview::is_photo) {
            return self.look_area();
        }
        let mut stage = photo_card(self.screen.0, self.zoom.expanded);
        let bar = if self.zoom.expanded { px(0.) } else { theme::h_bar() };
        stage.height = (stage.height - bar - px(2.)).max(px(1.));
        stage
    }

    fn photo_fit(&self, width: u32, height: u32, scale: f32) -> Bounds<Pixels> {
        photo_rest(self.photo_area(), self.zoom.expanded, (width, height), scale)
    }

    fn look_pdf_list_frame(&self) -> gpui::Size<Pixels> {
        let stage = self.look_area();
        gpui::size(
            (stage.width - theme::s_12() * 2.).max(px(1.)),
            (stage.height - px(2.)).max(px(1.)),
        )
    }

    /// Box a PDF page fits in on the stage (inside the room around it).
    fn look_page_area(&self) -> gpui::Size<Pixels> {
        let stage = self.look_area();
        gpui::size(
            (stage.width - pdf_pad() * 2.).max(px(1.)),
            (stage.height - pdf_pad() - pdf_pad_bottom()).max(px(1.)),
        )
    }

    /// Box a PDF page is drawn in at the document zoom: the page area scaled.
    fn look_pdf_area(&self) -> gpui::Size<Pixels> {
        let area = self.look_page_area();
        let zoom = self.doc_zoom();
        gpui::size(area.width * zoom, area.height * zoom)
    }

    /// Box a Quick Look PDF page is rendered for (logical pixels): the zoomed page area, no
    /// larger than [`PDF_ZOOM_SIDE`] device pixels on its long side (`scale` is the window's).
    fn look_pdf_box(&self, scale: f32) -> gpui::Size<Pixels> {
        let area = self.look_pdf_area();
        let long = f32::from(area.width.max(area.height)) * scale;
        let shrink = (PDF_ZOOM_SIDE / long.max(1.)).min(1.);
        gpui::size(area.width * shrink, area.height * shrink)
    }

    /// Quick Look's document zoom (1.0 = normal).
    pub(crate) fn doc_zoom(&self) -> f32 {
        DOC_ZOOMS[self.zoom.doc.min(DOC_ZOOMS.len() - 1)]
    }

    /// Ctrl+wheel in Quick Look: `notches` (positive = in) zoom an image around `at`, or step the
    /// document zoom once per whole notch.
    fn look_zoom_wheel(
        &mut self,
        at: Point<Pixels>,
        notches: f32,
        scale: f32,
        cx: &mut Context<Self>,
    ) {
        if matches!(
            self.preview.as_ref().map(|p| &p.body),
            Some(PreviewBody::Image { .. })
        ) {
            self.wheel_zoom(at, notches, scale, cx);
            return;
        }
        self.zoom.wheel += notches;
        let whole = self.zoom.wheel.trunc();
        if whole != 0. {
            self.zoom.wheel -= whole;
            // A wheel never sends anywhere near i32's range; the steps are clamped anyway.
            self.step_doc_zoom(whole.clamp(-16., 16.) as i32, cx);
        }
    }

    /// Moves the document zoom `steps` steps (clamped to [`DOC_ZOOMS`]).
    fn step_doc_zoom(&mut self, steps: i32, cx: &mut Context<Self>) {
        let last = DOC_ZOOMS.len() - 1;
        let next = self
            .zoom
            .doc
            .saturating_add_signed(steps as isize)
            .min(last);
        if next != self.zoom.doc {
            self.apply_doc_zoom(next, cx);
        }
    }

    /// Ctrl+= / Ctrl+- (`Some(±1)`) and Ctrl+0 (`None`) while Quick Look is open; otherwise the
    /// keys pass on.
    pub(super) fn look_zoom_key(
        &mut self,
        steps: Option<i32>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !self.quick_look {
            cx.propagate();
            return;
        }
        let image = matches!(
            self.preview.as_ref().map(|p| &p.body),
            Some(PreviewBody::Image { .. })
        );
        match steps {
            Some(steps) if image => {
                let center = self.zoom.view.get().center();
                self.wheel_zoom(center, steps as f32, window.scale_factor(), cx);
            }
            Some(steps) => self.step_doc_zoom(steps, cx),
            None if image => self.change_photo_zoom(
                self.zoom.view.get().center(), PhotoZoom::Fit, window.scale_factor(), cx,
            ),
            None => self.reset_doc_zoom(cx),
        }
    }

    /// Document zoom back to 100%.
    fn reset_doc_zoom(&mut self, cx: &mut Context<Self>) {
        if self.zoom.doc != DOC_ZOOM_NORMAL {
            self.apply_doc_zoom(DOC_ZOOM_NORMAL, cx);
        }
    }

    fn apply_doc_zoom(&mut self, zoom: usize, cx: &mut Context<Self>) {
        if let Some(PreviewBody::Pdf(view)) = self.preview.as_ref().map(|p| &p.body)
            && view.render.pages > 1
        {
            let page = view.quick_look.middle(self.look_pdf_list_frame(), view, self.doc_zoom());
            self.look_scrollbar.wheel.cancel();
            view.quick_look.jump_to(page);
        }
        self.zoom.doc = zoom;
        cx.notify();
    }

    /// Turns a slide with the wheel when it reaches a scroll edge.
    fn look_wheel_slides(&mut self, delta: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        let Some(PreviewBody::Slides(view)) = self.preview.as_ref().map(|p| &p.body) else {
            return false;
        };
        if view.deck.slides.len() < 2 || delta.y == px(0.) {
            return false;
        }
        let down = delta.y < px(0.);
        let (offset, max) = (self.look_scroll.offset().y, self.look_scroll.max_offset().y);
        let at_edge = if down {
            offset <= -max + px(0.5)
        } else {
            offset >= px(-0.5)
        };
        if !at_edge {
            self.zoom.wheel = 0.;
            return false;
        }
        let line = crate::theme::scaled_px(20.);
        self.zoom.wheel += delta.y / (line * 3.);
        if self.zoom.wheel.abs() < 1. {
            return true;
        }
        self.zoom.wheel = 0.;
        let turn = if down { PageTurn::Next } else { PageTurn::Prev };
        let x = self.look_scroll.offset().x;
        let before = view.page;
        self.turn_slide(turn, cx);
        if matches!(self.preview.as_ref().map(|p| &p.body), Some(PreviewBody::Slides(view)) if view.page != before) {
            self.look_scroll.set_offset(point(x, px(0.)));
            if !down {
                // Going back lands at the page's end.
                self.look_scroll.scroll_to_bottom();
            }
        }
        true
    }

    #[cfg(test)]
    pub(crate) fn quick_look_pdf_page_for_test(&self) -> Option<u32> {
        let PreviewBody::Pdf(view) = &self.preview.as_ref()?.body else {
            return None;
        };
        Some(
            if self.quick_look && view.render.pages > 1 {
                view.quick_look.middle(self.look_pdf_list_frame(), view, self.doc_zoom())
            } else {
                view.page
            },
        )
    }

    /// Captures Ctrl+wheel for zoom and wheel input at the end of a slide.
    fn look_wheel_capture(cx: &mut Context<Self>) -> AnyElement {
        let this = cx.entity();
        canvas(
            |bounds, _, _| bounds,
            move |_, bounds, window, _| {
                window.on_mouse_event(move |e: &ScrollEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture || !bounds.contains(&e.position) {
                        return;
                    }
                    let line = crate::theme::scaled_px(20.);
                    let delta = e.delta.pixel_delta(line);
                    let scale = window.scale_factor();
                    let used = this.update(cx, |this, cx| {
                        if !this.quick_look {
                            return false;
                        }
                        if delta.y != px(0.) && this.preview.as_ref().is_some_and(Preview::is_photo) {
                            this.zoom.overlay.pointer = Some(e.position);
                            this.schedule_photo_tools(ToolPhase::Zooming, cx);
                            this.wheel_zoom(e.position, delta.y / (line * 3.), scale, cx);
                            return true;
                        }
                        if e.modifiers.control {
                            this.look_zoom_wheel(e.position, delta.y / (line * 3.), scale, cx);
                            return true;
                        }
                        this.look_wheel_slides(delta, cx)
                    });
                    if used {
                        cx.stop_propagation();
                    }
                });
            },
        )
        // Pinned to the corner: without insets an absolute box sits where it would flow, below
        // the stage's content.
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element()
    }

    /// Quick Look body: images fill the stage and zoom with the wheel, toggle actual size on click
    /// and pan by drag; PDF pages sit on the stage with a page control; text reads like an editor;
    /// items without a preview get a large icon and an Open button.
    #[allow(
        clippy::too_many_lines,
        reason = "The image's mouse handling is one chain; the other kinds return early above it"
    )]
    fn quick_look_body(
        &self,
        preview: &Preview,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = || {
            open_button(
                "ql-empty-open",
                true,
                cx.listener(|this, _: &ClickEvent, _, cx| this.look_open(cx)),
            )
            .into_any_element()
        };
        let kind = file_kind(&preview.entry);
        let zoom = self.doc_zoom();
        let (width, height, image) = match &preview.body {
            PreviewBody::Image {
                image,
                width,
                height,
                ..
            } => (*width, *height, image),
            PreviewBody::Pdf(view) => return self.pdf_look(view, cx),
            PreviewBody::Text { lines, .. } => {
                let wrap = !Self::is_table_text(preview);
                return Self::with_preview_scrollbars(
                    code_view_at(lines, Some(zoom), wrap, &self.look_scroll),
                    &self.look_scroll,
                    &self.look_scrollbar,
                    (!wrap).then_some(&self.look_hscrollbar),
                );
            }
            PreviewBody::Markdown(text) => {
                let page = div()
                    .id("preview-markdown")
                    .size_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .overflow_y_scroll()
                    .track_scroll(&self.look_scroll)
                    .p(theme::s_24())
                    .child(
                        div()
                            .w_full()
                            // Zoomed text keeps as many words per line, up to the stage's width.
                            .max_w(theme::read_w() * zoom)
                            .px(theme::s_32())
                            .py(theme::s_24())
                            .map(theme::preview_sheet)
                            .rounded(theme::r_12())
                            .child(super::markdown_view::markdown_at(text, true, zoom)),
                    )
                    .into_any_element();
                return Self::with_preview_scrollbar(page, &self.look_scroll, &self.look_scrollbar);
            }
            PreviewBody::Gzip(inner) => {
                let detail = format!(
                    "{} · {} · {}",
                    type_label(&preview.entry),
                    format_size(preview.entry.size),
                    gzip_summary(inner)
                );
                return look_empty(
                    kind_icon(kind, theme::icon_hero()),
                    Some(detail.into()),
                    open(),
                );
            }
            PreviewBody::Nothing => {
                // Its type and size are in the header already. A video says why it doesn't play.
                let failed = self.video_look.as_ref().filter(|video| video.failed());
                return look_empty_titled(
                    kind_icon_for_extension(kind, preview.entry.extension(), theme::icon_hero()),
                    failed.map_or_else(
                        || t!("preview.no_preview").into_owned().into(),
                        |video| video.label().into(),
                    ),
                    None,
                    open(),
                );
            }
            PreviewBody::Cloud => {
                return look_empty(
                    gpui::svg()
                        .path(crate::assets::Icon::Cloud.path())
                        .size(theme::icon_hero() / 2.)
                        .text_color(theme::text_subtle())
                        .into_any_element(),
                    Some(t!("preview.cloud").into_owned().into()),
                    open(),
                );
            }
            PreviewBody::Unreadable(reason) => {
                return look_empty(
                    kind_icon_for_extension(kind, preview.entry.extension(), theme::icon_hero()),
                    Some(reason.clone()),
                    open(),
                );
            }
            PreviewBody::Document(doc) => {
                return Self::with_preview_scrollbar(
                    office::document_at(doc, Some(zoom), &self.look_scroll),
                    &self.look_scroll,
                    &self.look_scrollbar,
                );
            }
            PreviewBody::Workbook(view) => {
                return div()
                    .size_full()
                    .p(theme::s_8())
                    .child(self.workbook_look(view, cx))
                    .into_any_element();
            }
            PreviewBody::Slides(view) => return self.slides_look(view, cx),
            PreviewBody::Font(font) => {
                return Self::with_preview_scrollbar(
                    font.render(Some(zoom), &self.look_scroll),
                    &self.look_scroll,
                    &self.look_scrollbar,
                );
            }
            // Pictures, video frames, PDFs and slides wait on the stage with the same pulsing
            // frame as the side pane: bars would flash where the picture lands.
            PreviewBody::Loading(since) if media_loading(&preview.entry) => {
                // Keep small thumbnails in the filmstrip. Only show the decoded photo on stage.
                return div()
                    .size_full()
                    .p(theme::s_8())
                    .child(media_placeholder(*since, &preview.entry))
                    .into_any_element();
            }
            PreviewBody::Archive(listing)
                if preview
                    .path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
                    && !arke_core::remote::is_remote(&preview.path) =>
            {
                return self.zip_list(listing, zoom, cx);
            }
            PreviewBody::Loading(_) | PreviewBody::Folder { .. } | PreviewBody::Archive(_) => {
                let body = match &preview.body {
                    PreviewBody::Archive(listing) => {
                        Self::archive_list_at(listing, Some(zoom), &self.look_scroll)
                    }
                    PreviewBody::Folder { entries, total } => Self::folder_list_at(
                        &preview.path,
                        entries,
                        *total,
                        Some(zoom),
                        &self.look_scroll,
                        None,
                    ),
                    _ => Self::preview_body(
                        preview,
                        &self.look_scroll,
                        (
                            Rc::clone(&self.look_scrollbar),
                            Rc::clone(&self.look_hscrollbar),
                        ),
                        PANE_IMAGE_RATIO,
                    ),
                };
                let body = if Self::scrolls(&preview.body) {
                    Self::with_preview_scrollbar(body, &self.look_scroll, &self.look_scrollbar)
                } else {
                    body
                };
                return div()
                    .size_full()
                    .p(theme::s_8())
                    .child(body)
                    .into_any_element();
            }
        };
        let (width, height) = self.zoom.rotation.dimensions(width, height);
        let view = Rc::clone(&self.zoom.view);
        let capture = canvas(move |bounds, _, _| view.set(bounds), |_, (), _, _| {})
            .absolute()
            .size_full();
        let scale = window.scale_factor();
        let fit = self.photo_fit(width, height, scale);
        let area = self.photo_area();
        let target = self.zoom.target(fit, actual_size(width, height, scale), area);
        let rect = self.zoom.sample(target, Instant::now());
        let moving = self.zoom.motion.get().is_some();
        if moving {
            window.request_animation_frame();
        }
        let source = if let Some(rotated) = &self.zoom.rotation.image {
            rotated
        } else if self.zoom.on || moving {
            self.zoom.full.as_ref().unwrap_or(image)
        } else {
            image
        };
        // Corners like the card's while all of it is in view; zoomed in it fills the stage.
        let whole = rect.origin.x >= px(0.) && rect.origin.y >= px(0.);
        let backing = {
            let mut known = self.zoom.lost.borrow_mut();
            let stage_color = theme::stage();
            match *known {
                Some((id, ground, lost)) if id == image.id && ground == stage_color => lost,
                _ => {
                    let lost = image.as_bytes(0).is_some_and(|pixels| lost_on(pixels, stage_color));
                    *known = Some((image.id, stage_color, lost));
                    lost
                }
            }
        }
        .then(|| checkerboard(rect, area));
        let picture = img(Arc::clone(source))
            .when(whole && !self.zoom.expanded && backing.is_none(), |d| d.rounded(theme::r_8()))
            .absolute()
            .left(rect.origin.x)
            .top(rect.origin.y)
            .w(rect.size.width)
            .h(rect.size.height);
        let stage = div()
            .id("ql-image")
            .debug_selector(|| "ql-image".into())
            .relative()
            .size_full()
            .overflow_hidden()
            .when(self.zoom.on, |d| d.cursor(gpui::CursorStyle::OpenHand))
            .when(!self.zoom.on, |d| d.cursor(gpui::CursorStyle::PointingHand))
            .child(capture)
            .children(backing)
            .child(picture)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _, cx| {
                    this.zoom.press = Some((e.position, e.position));
                    cx.stop_propagation();
                }),
            )
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, window, cx| {
                let Some((start, last)) = this.zoom.press else {
                    return;
                };
                if e.pressed_button != Some(MouseButton::Left) {
                    this.zoom.press = None;
                    return;
                }
                if this.zoom.on {
                    this.pan_zoom(e.position - last, window.scale_factor(), cx);
                }
                this.zoom.press = Some((start, e.position));
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, e: &MouseUpEvent, window, cx| {
                    let Some((start, _)) = this.zoom.press.take() else {
                        return;
                    };
                    let moved = e.position - start;
                    if moved.x.abs() < crate::theme::scaled_px(4.) && moved.y.abs() < crate::theme::scaled_px(4.) {
                        this.toggle_zoom(e.position, window.scale_factor(), cx);
                    }
                    cx.stop_propagation();
                }),
            )
            // Wheel zooms around the pointer (like image viewers). Windows reports a wheel notch as
            // three lines by default, so three lines (or the same distance in touchpad pixels)
            // make one zoom step.
            .on_scroll(cx.listener(|this, e: &ScrollEvent, window, cx| {
                let line = crate::theme::scaled_px(20.);
                let notches = e.delta.pixel_delta(line).y / (line * 3.);
                this.wheel_zoom(e.position, notches, window.scale_factor(), cx);
                cx.stop_propagation();
            }));
        stage.into_any_element()
    }

    /// Modified-date range of the selection (a single value if all share the same minute).
    fn modified_range(&self, entries: &[&Entry]) -> Option<String> {
        let times: Vec<std::time::SystemTime> = entries.iter().filter_map(|e| e.modified).collect();
        let (first, last) = (times.iter().min()?, times.iter().max()?);
        let shell = &self.services.shell;
        let (a, b) = (shell.format_time(*first), shell.format_time(*last));
        Some(if a == b {
            a
        } else {
            t!("preview.range", from = a, to = b).into_owned()
        })
    }

    /// Multi-select summary: count, files and folders, total size, modified range, counts by kind.
    fn selection_summary(&self, pane: gpui::Div) -> AnyElement {
        let count = self.selection.len();
        let subtle = |text: String| {
            div()
                .text_size(theme::fs_12())
                .text_color(theme::text_subtle())
                .child(text)
        };
        let pane = pane.child(
            div()
                .font_weight(theme::FW_STRONG)
                .text_size(theme::fs_15())
                .child(tn!("preview.selected", count).into_owned()),
        );
        // The list on screen, so items in expanded tree folders count too.
        let Some(view) = self.view() else {
            return pane.into_any_element();
        };
        if count > SUMMARY_MAX {
            return pane
                .child(subtle(t!("preview.too_many").into_owned()))
                .into_any_element();
        }
        let entries: Vec<&Entry> = view
            .iter()
            .filter(|e| self.selection.contains(&e.name))
            .collect();
        let dirs = entries.iter().filter(|e| e.is_dir_like()).count();
        let files = entries.len() - dirs;
        let mut rows: Vec<(String, String)> = Vec::new();
        if files > 0 {
            let size = format_size(self.selected_size().unwrap_or(0));
            rows.push((
                t!("preview.total_size").into_owned(),
                if dirs > 0 {
                    t!("preview.total_size_files", size = size).into_owned()
                } else {
                    size
                },
            ));
        }
        if let Some(range) = self.modified_range(&entries) {
            rows.push((t!("preview.modified_range").into_owned(), range));
        }
        let kinds = kind_counts(&entries);
        let other: usize = kinds.iter().skip(KINDS_SHOWN).map(|k| k.2).sum();
        // Don't write "0 files" when there are only files or only folders.
        let parts = match (files, dirs) {
            (_, 0) => tn!("preview.files_only", files),
            (0, _) => tn!("preview.dirs_only", dirs),
            _ => t!(
                "preview.selected_parts",
                files = tn!("preview.files_only", files),
                dirs = tn!("preview.dirs_only", dirs)
            ),
        };
        pane.child(subtle(parts.into_owned()))
            .child(Self::details_grid(rows))
            .child(
                div()
                    .mt(theme::s_8())
                    .child(subtle(t!("preview.by_type").into_owned())),
            )
            .children(kinds.iter().take(KINDS_SHOWN).map(|(label, kind, n)| {
                div()
                    .flex()
                    .items_center()
                    .gap(theme::s_8())
                    .text_size(theme::fs_12())
                    .child(kind_icon(*kind, theme::icon()))
                    .child(div().flex_1().min_w_0().truncate().child(label.clone()))
                    .child(
                        div()
                            .text_color(theme::text_subtle())
                            .child(arke_core::format::format_count(*n)),
                    )
            }))
            .when(other > 0, |d| {
                d.child(subtle(
                    t!(
                        "preview.other_types",
                        count = arke_core::format::format_count(other)
                    )
                    .into_owned(),
                ))
            })
            .into_any_element()
    }
}

/// Counts by kind, largest first (ties by name).
fn kind_counts(entries: &[&Entry]) -> Vec<(String, FileKind, usize)> {
    let mut kinds: Vec<(String, FileKind, usize)> = Vec::new();
    for entry in entries {
        let label = type_label(entry);
        match kinds.iter_mut().find(|k| k.0 == label) {
            Some(k) => k.2 += 1,
            None => kinds.push((label, file_kind(entry), 1)),
        }
    }
    kinds.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
    kinds
}

#[cfg(test)]
mod pdf_tests {
    use super::*;

    #[test]
    fn page_turns_stop_at_the_ends() {
        assert_eq!(turned(0, 3, PageTurn::Next), Some(1));
        assert_eq!(turned(2, 3, PageTurn::Next), None);
        assert_eq!(turned(0, 3, PageTurn::Prev), None);
        assert_eq!(turned(2, 3, PageTurn::Prev), Some(1));
        assert_eq!(turned(1, 3, PageTurn::First), Some(0));
        assert_eq!(turned(1, 3, PageTurn::Last), Some(2));
        assert_eq!(turned(2, 3, PageTurn::Last), None);
        assert_eq!(turned(0, 1, PageTurn::Next), None);
        assert_eq!(turned(0, 0, PageTurn::Last), None);
    }

    #[test]
    fn sizes_within_ten_percent_are_close_enough() {
        assert!(close_enough((1000, 800), (1000, 800)));
        assert!(close_enough((950, 800), (1000, 820)));
        assert!(!close_enough((500, 400), (1000, 800)));
        assert!(!close_enough((1000, 800), (1000, 1000)));
    }

    #[test]
    fn cache_keeps_the_most_recent_pages() {
        let mut cache = PdfCache;
        let entry = Entry::new("a.pdf", arke_core::EntryKind::File, 10, None, 0);
        let image = crate::media::to_render_image(arke_core::thumbs::Thumbnail {
            width: 1,
            height: 1,
            rgba: vec![255; 4],
        })
        .unwrap();
        let page = PdfPage {
            image,
            width: 1,
            height: 1,
            pages: 40,
        };
        let key = |n| PdfKey::new(Path::new(r"C:\a.pdf"), &entry, n, (100, 100));
        for n in 0..30 {
            cache.put(key(n), page.clone());
        }
        assert!(cache.get(&key(0)).is_none(), "oldest pages are dropped");
        assert!(cache.get(&key(19)).is_some());
        // A different size or an edited file is a different page.
        let mut other = key(19);
        other.target = (200, 200);
        assert!(cache.get(&other).is_none());
        other.target = (98, 101);
        assert!(cache.get(&other).is_some(), "a nearly equal box is fine");
        other = key(19);
        other.size = 11;
        assert!(cache.get(&other).is_none());
    }

    /// All tabs share one cache with a byte limit: big pages push older ones out well before the
    /// page count does, and the page just rendered always stays.
    #[test]
    fn cache_holds_at_most_its_bytes() {
        let page = |side: u32| PdfPage {
            image: crate::media::to_render_image(arke_core::thumbs::Thumbnail {
                width: 1,
                height: 1,
                rgba: vec![255; 4],
            })
            .unwrap(),
            width: side,
            height: side,
            pages: 40,
        };
        let entry = Entry::new("big.pdf", arke_core::EntryKind::File, 10, None, 0);
        let key = |n| PdfKey::new(Path::new(r"C:big.pdf"), &entry, n, (100, 100));
        // About 30 MB each: three fit in 96 MB, a fourth pushes the oldest out.
        let (mut one, mut two) = (PdfCache, PdfCache);
        for n in 0..4 {
            one.put(key(n), page(2800));
        }
        assert!(two.get(&key(0)).is_none(), "the oldest went, for every tab");
        assert!(two.get(&key(3)).is_some(), "shared by the tabs");
        // One page bigger than the whole budget is still kept.
        one.put(key(9), page(6000));
        assert!(two.get(&key(9)).is_some());
        assert!(two.get(&key(3)).is_none());
    }
}

#[cfg(test)]
mod zoom_tests {
    use super::*;

    #[test]
    fn only_a_see_through_picture_as_dark_as_the_stage_gets_a_ground() {
        let stage = theme::stage();
        let [r, g, b] = [stage.r, stage.g, stage.b].map(|v| (v * 255.) as u8);
        let far = if r > 127 { 0 } else { 255 };
        let picture = |color: [u8; 3], alpha: u8| {
            let [r, g, b] = color;
            [[b, g, r, 255], [0, 0, 0, alpha]].concat().repeat(4000)
        };
        assert!(lost_on(&picture([r, g, b], 0), stage));
        assert!(!lost_on(&picture([far; 3], 0), stage));
        assert!(!lost_on(&picture([r, g, b], 255), stage), "a photo without clear parts");
        assert!(!lost_on(&[], stage));
    }

    #[test]
    fn a_photo_rests_inside_a_margin_except_when_expanded() {
        let area = gpui::size(px(800.), px(600.));
        let framed = photo_rest(area, false, (4000, 3000), 1.);
        assert_eq!(framed.origin.y, theme::s_12());
        assert_eq!(framed.center(), point(px(400.), px(300.)));
        assert_eq!(photo_rest(area, true, (4000, 3000), 1.).size, area);
        // A small one keeps its own size in the middle.
        assert_eq!(photo_rest(area, false, (40, 40), 1.).size, gpui::size(px(40.), px(40.)));
    }

    #[test]
    fn photo_zoom_keeps_the_pointer_fixed_and_lands_exactly() {
        let start = Instant::now();
        let from = Bounds::new(point(px(0.), px(0.)), gpui::size(px(400.), px(300.)));
        let end = Bounds::new(point(px(-200.), px(-300.)), gpui::size(px(1200.), px(900.)));
        let motion = ZoomMotion { from, start, duration: crate::motion::BASE, slope: 1.6 };
        assert_eq!(motion.sample(end, start), from);
        for tick in 1..10 {
            let frame = motion.sample(end, start + motion.duration * tick / 10);
            assert!(frame.size.width > from.size.width && frame.size.width < end.size.width);
            assert!((frame.origin.x + frame.size.width * 0.25 - px(100.)).abs() < px(0.001));
            assert!((frame.origin.y + frame.size.height * 0.5 - px(150.)).abs() < px(0.001));
        }
        assert_eq!(motion.sample(end, start + motion.duration), end);
    }

    #[test]
    fn quick_look_zoom_retargets_without_speed_jumps_or_overshoot() {
        let start = Instant::now();
        let from = Bounds::new(Point::default(), gpui::size(px(400.), px(300.)));
        let first = Bounds::new(Point::default(), gpui::size(px(480.), px(360.)));
        let second = Bounds::new(Point::default(), gpui::size(px(576.), px(432.)));
        let duration = crate::motion::BASE;
        let old = ZoomMotion { from, start, duration, slope: 1.6 };
        let now = start + duration / 3;
        let shown = old.sample(first, now);
        let slope = old.next_slope(first, second.size.width, shown.size.width, now, duration);
        let new = ZoomMotion { from: shown, start: now, duration, slope };
        assert_eq!(new.sample(second, now), shown);
        let dt = Duration::from_micros(200);
        let before = shown.size.width - old.sample(first, now - dt).size.width;
        let after = new.sample(second, now + dt).size.width - shown.size.width;
        assert!((before - after).abs() < px(0.003));
        assert_eq!(old.next_slope(first, from.size.width, shown.size.width, now, duration), 0.);
        assert_eq!(new.sample(second, now + duration), second);
    }

    #[test]
    fn fit_and_clamp() {
        let view = Bounds::new(
            point(crate::theme::scaled_px(10.), crate::theme::scaled_px(20.)),
            gpui::size(crate::theme::scaled_px(400.), crate::theme::scaled_px(300.)),
        );
        // Wide image: fills the width with space above and below.
        let fit = fit_rect(view, 800, 200);
        assert_eq!(
            fit.size,
            gpui::size(crate::theme::scaled_px(400.), crate::theme::scaled_px(100.))
        );
        assert_eq!(
            fit.origin,
            point(crate::theme::scaled_px(10.), crate::theme::scaled_px(120.))
        );
        // Larger than the view: can't drag past the edges. Smaller: centered.
        let content = gpui::size(
            crate::theme::scaled_px(1000.),
            crate::theme::scaled_px(200.),
        );
        let p = clamp_pan(
            point(crate::theme::scaled_px(50.), px(-80.)),
            content,
            view.size,
        );
        assert_eq!(p, point(px(0.), crate::theme::scaled_px(50.)));
        let p = clamp_pan(point(px(-900.), px(0.)), content, view.size);
        assert_eq!(p.x, px(-600.));
    }

    /// Fit mode shrinks large images but leaves small ones at actual size, centered.
    #[test]
    fn small_images_are_not_enlarged() {
        let view = Bounds::new(
            point(crate::theme::scaled_px(10.), crate::theme::scaled_px(20.)),
            gpui::size(crate::theme::scaled_px(400.), crate::theme::scaled_px(300.)),
        );
        // 64 × 48 at 100 %: drawn 64 × 48 in the middle, not stretched to 400 × 300.
        let shown = shown_rect(view, 64, 48, 1.);
        assert_eq!(
            shown.size,
            gpui::size(crate::theme::scaled_px(64.), crate::theme::scaled_px(48.))
        );
        assert_eq!(shown.origin, point(px(10. + 168.), px(20. + 126.)));
        // At 200 % scaling its actual size is half that in logical pixels.
        assert_eq!(
            shown_rect(view, 64, 48, 2.).size,
            gpui::size(crate::theme::scaled_px(32.), crate::theme::scaled_px(24.))
        );
        // Larger than the view: same as fit.
        assert_eq!(shown_rect(view, 800, 200, 1.), fit_rect(view, 800, 200));
    }

    #[test]
    fn quick_look_rotation_preserves_pixels_and_source() {
        let pixels = image::RgbaImage::from_fn(3, 2, |x, y| image::Rgba([(x + y * 3) as u8, 9, 21, 255]));
        let original = RenderImage::new(vec![image::Frame::new(pixels)]);
        let order = |image: &RenderImage| image.as_bytes(0).unwrap().chunks_exact(4).map(|p| p[0]).collect::<Vec<_>>();
        assert_eq!(order(&turn_photo(&original, 1).unwrap()), [3, 0, 4, 1, 5, 2]);
        assert_eq!(order(&turn_photo(&original, 2).unwrap()), [5, 4, 3, 2, 1, 0]);
        assert_eq!(order(&turn_photo(&original, 3).unwrap()), [2, 5, 1, 4, 0, 3]);
        assert_eq!(order(&original), [0, 1, 2, 3, 4, 5]);
    }

    /// Quick Look takes most of the window, keeps a margin on small windows and stops growing on
    /// big screens; the stage is what's left under the title bar and above the bottom bar.
    #[test]
    fn quick_look_card_follows_the_window() {
        let card = look_card(gpui::size(
            crate::theme::scaled_px(1280.),
            crate::theme::scaled_px(800.),
        ));
        assert!(
            card.width > crate::theme::scaled_px(1100.)
                && card.width <= crate::theme::scaled_px(1280.) - theme::ql_margin() * 2.
        );
        assert!(
            card.height > crate::theme::scaled_px(680.)
                && card.height <= crate::theme::scaled_px(800.) - theme::ql_margin() * 2.
        );
        let small = look_card(gpui::size(
            crate::theme::scaled_px(300.),
            crate::theme::scaled_px(300.),
        ));
        assert_eq!(
            small,
            gpui::size(crate::theme::scaled_px(252.), crate::theme::scaled_px(252.))
        );
        let huge = look_card(gpui::size(
            crate::theme::scaled_px(3840.),
            crate::theme::scaled_px(2160.),
        ));
        assert_eq!(huge, gpui::size(theme::ql_max_w(), theme::ql_max_h()));
        let stage = look_stage(gpui::size(
            crate::theme::scaled_px(3840.),
            crate::theme::scaled_px(2160.),
        ));
        assert_eq!(
            stage.height,
            theme::ql_max_h() - theme::h_bar() - theme::h_ctx() - px(2.)
        );
        // The stage takes the card's whole width.
        assert_eq!(stage.width, theme::ql_max_w());
        // A window too small for a card still gets a positive size.
        let tiny = look_stage(gpui::size(
            crate::theme::scaled_px(10.),
            crate::theme::scaled_px(10.),
        ));
        assert!(tiny.width > px(0.) && tiny.height > px(0.));
    }
}

/// Text and code: line numbers on the left; long lines wrap and the number stays aligned to the
/// first row. `large` (Quick Look) fills the stage like an editor: a ruled gutter, roomier lines.
/// Without `wrap` (tables) lines stay whole and the view scrolls sideways.
fn code_view(
    lines: &Arc<Vec<CodeLine>>,
    large: bool,
    wrap: bool,
    scroll: &gpui::ScrollHandle,
) -> AnyElement {
    code_view_at(lines, large.then_some(1.), wrap, scroll)
}

/// [`code_view`]; `zoom` is Quick Look's text scale (`None` in the pane).
fn code_view_at(
    lines: &Arc<Vec<CodeLine>>,
    zoom: Option<f32>,
    wrap: bool,
    scroll: &gpui::ScrollHandle,
) -> AnyElement {
    let large = zoom.is_some();
    let zoom = zoom.unwrap_or(1.);
    let digits = lines.len().max(1).to_string().len();
    // Line numbers take about 8 px a digit at normal size.
    let numbers = px((8. * digits as f32 + 8.) * zoom);
    let rows: Vec<AnyElement> = lines
        .iter()
        .enumerate()
        .map(|(ix, line)| {
            let marks = line.marks.iter().map(|(range, token)| {
                (
                    range.clone(),
                    gpui::HighlightStyle {
                        color: Some(theme::code_color(*token).into()),
                        ..gpui::HighlightStyle::default()
                    },
                )
            });
            let number = div()
                .flex_none()
                .flex()
                .justify_end()
                .text_color(theme::text_disabled())
                .child((ix + 1).to_string());
            let text = div()
                .when(wrap, |d| d.flex_1().min_w_0())
                .when(!wrap, |d| d.flex_none().whitespace_nowrap())
                .child(gpui::StyledText::new(line.text.clone()).with_highlights(marks));
            if large {
                div()
                    .flex()
                    .child(
                        number
                            .w(numbers + theme::s_16() + theme::s_12())
                            .pl(theme::s_16())
                            .pr(theme::s_12())
                            .border_r_1()
                            .border_color(theme::line()),
                    )
                    .child(
                        text.pl(theme::s_16())
                            .pr(theme::s_24())
                            .text_color(theme::text()),
                    )
                    .into_any_element()
            } else {
                div()
                    .flex()
                    .gap(theme::s_8())
                    .child(number.w(numbers))
                    .child(text.text_color(theme::text_muted()))
                    .into_any_element()
            }
        })
        .collect();
    // Both axes scroll for a table, and the plain wheel still goes up and down: GPUI only turns
    // the wheel sideways when x alone scrolls.
    let area = div()
        .id("preview-text")
        .debug_selector(|| "preview-text".into())
        .size_full();
    let area = if wrap {
        area.overflow_y_scroll()
    } else {
        area.overflow_scroll().flex().items_start()
    };
    area.track_scroll(scroll)
        .font_family("Cascadia Mono")
        .when(large, |d| {
            d.py(theme::s_12())
                .text_size(theme::fs_13() * zoom)
                .line_height(gpui::relative(1.6))
        })
        .when(!large, |d| {
            d.p(theme::s_8())
                .map(theme::preview_sheet)
                .text_size(theme::fs_12())
        })
        .child(
            // Without wrapping the lines set the width, which may pass the frame's.
            div()
                .flex()
                .flex_col()
                .when(!wrap, |d| d.flex_none().min_w_full())
                .children(rows),
        )
        .into_any_element()
}

/// "12 files, 3 folders · 4.2 MB unpacked"
fn archive_summary(listing: &ArchiveListing) -> String {
    let mut text = t!(
        "preview.archive_summary",
        files = tn!("preview.files_only", listing.files),
        dirs = tn!("preview.dirs_only", listing.dirs),
        size = format_size(listing.size)
    )
    .into_owned();
    if !listing.complete {
        text.push_str(&t!("preview.archive_partial"));
    }
    text
}

#[cfg(test)]
impl PreviewBody {
    /// Tests: text preview content (lines joined by newlines).
    pub(crate) fn text(&self) -> Option<String> {
        match self {
            Self::Text { lines, .. } => Some(
                lines
                    .iter()
                    .map(|l| l.text.to_string())
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
            _ => None,
        }
    }
}

#[cfg(test)]
mod code_tests {
    use super::*;

    #[test]
    fn marks_are_split_per_line() {
        let text = "let a = 1; /* x\ny */ let";
        let lang = arke_core::highlight::lang_for("rs").unwrap();
        let marks = arke_core::highlight::highlight(text, lang);
        let lines = split_lines(text, &marks);
        assert_eq!(lines.len(), 2);
        let first: Vec<_> = lines[0]
            .marks
            .iter()
            .map(|(r, t)| (&lines[0].text[r.clone()], *t))
            .collect();
        assert_eq!(
            first,
            [
                ("let", Token::Keyword),
                ("1", Token::Number),
                ("/* x", Token::Comment)
            ]
        );
        let second: Vec<_> = lines[1]
            .marks
            .iter()
            .map(|(r, t)| (&lines[1].text[r.clone()], *t))
            .collect();
        assert_eq!(second, [("y */", Token::Comment), ("let", Token::Keyword)]);
    }

    /// A long location wraps between folders, not inside a name.
    #[test]
    fn paths_may_wrap_after_each_separator() {
        assert_eq!(
            wrappable_path(r"C:\Users\me\專案"),
            "C:\\\u{200b}Users\\\u{200b}me\\\u{200b}專案"
        );
        assert_eq!(wrappable_path("plain"), "plain");
        assert_eq!(wrappable_path(r"D:\My Files"), "D:\\\u{200b}My\u{a0}Files");
    }

    /// Markdown saved with lone CRs previewed empty (one line with a CR per paragraph), and a
    /// paragraph with form feeds vanished; both now split like text does.
    #[test]
    fn markdown_lines_end_at_every_hard_break() {
        assert_eq!(
            markdown_lines("# Title\r\rtext\r- item\r\nlast"),
            "# Title\n\ntext\n- item\nlast"
        );
        assert_eq!(markdown_lines("a\u{c}b\u{c}c"), "a\nb\nc");
        let long = "line\r".repeat(TEXT_LINES + 10);
        assert_eq!(markdown_lines(&long).lines().count(), TEXT_LINES);
    }

    /// A CSV saved with lone CRs (old Mac Excel), or with CRs, VTs, FFs or NELs inside its fields,
    /// used to preview empty: the line reached DirectWrite with more breaks than GPUI reads.
    #[test]
    fn every_hard_break_ends_a_line() {
        let text = "a,1\rb,2\rc,3\rd,4\re,5\r\nf\u{b}g\u{c}h\u{85}i\u{2028}j\u{2029}k\n";
        let lines: Vec<_> = split_lines(text, &[])
            .into_iter()
            .map(|l| l.text.to_string())
            .collect();
        assert_eq!(
            lines,
            [
                "a,1", "b,2", "c,3", "d,4", "e,5", "f", "g", "h", "i", "j", "k", ""
            ]
        );
        let lang = arke_core::highlight::lang_for("rs").unwrap();
        let text = "let\r/* x */\rlet";
        let lines = split_lines(text, &arke_core::highlight::highlight(text, lang));
        assert_eq!(lines[1].marks, [(0..7, Token::Comment)]);
        assert_eq!(lines[2].marks, [(0..3, Token::Keyword)]);
    }

    #[test]
    fn crlf_lines_keep_marks_inside_the_text() {
        let text = "// a
let
";
        let lang = arke_core::highlight::lang_for("rs").unwrap();
        let lines = split_lines(text, &arke_core::highlight::highlight(text, lang));
        assert_eq!(lines[0].text.as_ref(), "// a");
        assert_eq!(lines[0].marks, [(0..4, Token::Comment)]);
        assert_eq!(lines[1].text.as_ref(), "let");
        assert_eq!(lines[1].marks, [(0..3, Token::Keyword)]);
    }
}

/// Loading: draw nothing for the first moment (most loads finish by then), then a few pulsing gray
/// bars. Quieter than a "Loading…" line. No pulse when system animations are off.
fn loading_skeleton(since: std::time::Instant) -> AnyElement {
    const WIDTHS: [f32; 7] = [0.82, 0.64, 0.9, 0.55, 0.74, 0.6, 0.86];
    if since.elapsed() < LOADING_GRACE {
        return div().size_full().into_any_element();
    }
    let bars = div()
        .id("preview-skeleton")
        .size_full()
        .flex()
        .flex_col()
        .gap(theme::s_12())
        .p(theme::s_8())
        .children(WIDTHS.iter().map(|w| {
            div()
                .flex()
                .items_center()
                .gap(theme::s_8())
                .child(
                    div()
                        .size(crate::theme::scaled_px(14.))
                        .flex_none()
                        .rounded(theme::r_4())
                        .bg(theme::wash_strong()),
                )
                .child(
                    div()
                        .h(crate::theme::scaled_px(10.))
                        .w(gpui::relative(*w))
                        .rounded(theme::r_4())
                        .bg(theme::wash_strong()),
                )
        }));
    pulsing(bars, "preview-skeleton-pulse")
}

/// Loading a picture or a video frame: draw nothing for the first moment, then a blank pulsing
/// frame that fills the media area, so the picture replaces it in place. A faint icon of the
/// kind sits in the middle. No text.
fn media_placeholder(since: std::time::Instant, entry: &Entry) -> AnyElement {
    if since.elapsed() < LOADING_GRACE {
        return div().size_full().into_any_element();
    }
    let kind = match file_kind(entry) {
        FileKind::Video => FileKind::Video,
        FileKind::Image => FileKind::Image,
        _ => FileKind::Pdf,
    };
    let frame = div()
        .id("media-placeholder")
        .debug_selector(|| "media-placeholder".into())
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .rounded(theme::r_8())
        .bg(theme::wash())
        .child(
            div()
                .id("media-placeholder-icon")
                .debug_selector(|| "media-placeholder-icon".into())
                .opacity(0.45)
                .child(kind_icon_for_extension(
                    kind,
                    entry.extension(),
                    crate::theme::scaled_px(40.),
                )),
        );
    pulsing(frame, "media-placeholder-pulse")
}

/// `el` pulsing gently while something loads (still with animations off).
pub(super) fn pulsing<E>(el: E, id: impl Into<gpui::ElementId>) -> AnyElement
where
    E: Styled + IntoElement + 'static,
{
    if !crate::motion::enabled() {
        return el.into_any_element();
    }
    gpui::AnimationExt::with_animation(
        el,
        id,
        gpui::Animation::new(SKELETON_PULSE).repeat(),
        |d, t| {
            // Smooth 0 -> 1 -> 0 wave
            let pulse = (1. - (t * std::f32::consts::TAU).cos()) / 2.;
            d.opacity(0.45 + 0.55 * pulse)
        },
    )
    .into_any_element()
}

#[cfg(test)]
mod svg_guard_tests {
    use super::svg_is_self_contained as ok;

    #[test]
    fn external_images_are_refused() {
        assert!(ok(
            b"<svg><rect/><image href=\"data:image/png;base64,AAAA\"/></svg>"
        ));
        assert!(ok(
            b"<svg><image xlink:href='#other'/><a href=\"https://x\"/></svg>"
        ));
        assert!(!ok(b"<svg><image href=\"C:\\Users\\a\\b.png\"/></svg>"));
        assert!(!ok(b"<svg><image xlink:href = 'photo.png'/></svg>"));
        assert!(!ok(b"<svg><feImage href=\"..\\x.png\"/></svg>"));
        assert!(!ok(b"<svg><image id=\">\" href=\"x.png\"/></svg>"));
        assert!(!ok(b"<svg><image href=\"&h;\"/></svg>"));
        // A namespace prefix is the same tag.
        assert!(!ok(
            b"<svg xmlns:s=\"http://www.w3.org/2000/svg\"><s:image href=\"x.png\"/></svg>"
        ));
        assert!(!ok(b"<svg><svg:feImage href=\"x.png\"/></svg>"));
        assert!(ok(b"<svg><imageset/><s:images href=\"x\"/></svg>"));
    }

    #[test]
    fn absurdly_many_tags_are_refused() {
        let many = "<g/>".repeat(super::SVG_MAX_TAGS + 1);
        assert!(!ok(format!("<svg>{many}</svg>").as_bytes()));
        assert!(ok(b"<svg><g/></svg>"));
    }
}
