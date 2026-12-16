//! Embedded UI icons. See THIRD_PARTY_NOTICES.md for artwork credits.
//!
//! Each SVG is a single-color shape; GPUI draws it as a mask and `theme` picks the color.
//! File artwork uses full-color images. Colored place icons use a tinted fill under the line.

use std::borrow::Cow;
use std::sync::{Arc, LazyLock};

use arke_core::filetype::FileKind;
use gpui::{
    AnyElement, AssetSource, Hsla, Image, ImageFormat, IntoElement, ParentElement, Pixels, Result,
    SharedString, Styled, div, svg,
};

use crate::theme;

pub(crate) struct Assets;

macro_rules! icons {
    ($($variant:ident => $name:literal $([$($part:literal),+])?),* $(,)?) => {
        const ICONS: &[(&str, &[u8])] =
            &[$(($name, include_bytes!(concat!("../assets/icons/", $name, ".svg")))),*];

        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub(crate) enum Icon {
            $($variant),*
        }

        impl Icon {
            /// Stable, distinct atlas keys for independently moving SVG groups.
            pub(crate) const fn parts(self) -> &'static [&'static str] {
                match self {
                    $($(Icon::$variant => &[$(concat!("icons/", $name, ".svg#p", $part)),+],)?)*
                    _ => &[],
                }
            }

            pub(crate) const fn path(self) -> &'static str {
                match self {
                    $(Icon::$variant => concat!("icons/", $name, ".svg")),*
                }
            }
        }
    };
}

icons![
    ArrowLeft => "arrow-left",
    ArrowRight => "arrow-right",
    ArrowUp => "arrow-up",
    Refresh => "refresh",
    Bolt => "bolt",
    ChevronRight => "chevron-right",
    Drive => "drive" [0, 1, 2],
    NetDrive => "net-drive",
    Close => "close",
    Plus => "plus",
    GitHub => "github",
    Search => "search",
    Subfolders => "subfolders",
    FolderPlus => "folder-plus" [0, 1],
    Cut => "cut" [0, 1],
    Copy => "copy" [0, 1],
    Paste => "paste" [0, 1, 2],
    Rename => "rename",
    Trash => "trash",
    TrashBars => "trash-bars",
    TrashBody => "trash-body",
    TrashLid => "trash-lid",
    More => "more" [0, 1, 2],
    Restore => "restore",
    ViewList => "view-list" [0, 1, 2],
    ViewGrid => "view-grid" [0, 1, 2, 3],
    ViewColumns => "view-columns" [0, 1, 2],
    Split => "split" [0, 1],
    Density => "density",
    Preview => "preview" [0, 1],
    Cloud => "cloud",
    CloudLocal => "cloud-local",
    CloudPinned => "cloud-pinned",
    CloudSyncing => "cloud-syncing",
    CloudError => "cloud-error",
    Shelf => "shelf",
    // Symlink/junction badge over an item's icon (fill, frame, arrow)
    LinkBadgeFill => "link-badge-fill",
    LinkBadgeFrame => "link-badge-frame",
    LinkBadgeArrow => "link-badge-arrow",
    // File icon layers
    PageFill => "page-fill",
    PageLine => "page-line",
    // Type glyphs on the file page
    FtImage => "ft-image",
    FtVideo => "ft-video",
    FtAudio => "ft-audio",
    FtAudioPlay => "ft-audio-play",
    FtArchive => "ft-archive",
    FtArchivePull => "ft-archive-pull",
    FtCode => "ft-code",
    FtText => "ft-text",
    FtPdf => "ft-pdf",
    FtPdfLabel => "ft-pdf-label",
    FtDoc => "ft-doc",
    FtSheet => "ft-sheet",
    FtSlides => "ft-slides",
    FtApp => "ft-app",
    FtShortcut => "ft-shortcut",
    FtFont => "ft-font",
    FtDisk => "ft-disk",
    // Known folders (favorites tiles)
    KfHome => "kf-home" [0, 1],
    KfUser => "kf-user",
    KfDesktop => "kf-desktop" [0, 1],
    KfDownload => "kf-download" [0, 1],
    KfDocuments => "kf-documents" [0, 1, 2, 3],
    KfPictures => "kf-pictures" [0, 1, 2],
    KfMusic => "kf-music" [0, 1, 2],
    KfVideos => "kf-videos" [0, 1],
    Folder => "folder",
    // Tint layers under colored place icons (`theme::place_tint`), see `tinted`
    KfHomeFill => "kf-home-fill",
    KfUserFill => "kf-user-fill",
    KfDesktopFill => "kf-desktop-fill",
    KfDownloadFill => "kf-download-fill",
    KfDocumentsFill => "kf-documents-fill",
    KfPicturesFill => "kf-pictures-fill",
    KfMusicFill => "kf-music-fill",
    KfVideosFill => "kf-videos-fill",
    CloudFill => "cloud-fill",
    DriveFill => "drive-fill",
    NetDriveFill => "net-drive-fill",
    TerminalFill => "terminal-fill",
    // Custom window buttons
    WinMin => "win-min",
    WinMax => "win-max",
    WinRestore => "win-restore",
    WinClose => "win-close",
    // Menu check mark
    Check => "check",
    Settings => "settings",
    SettingsRing => "settings-ring",
    SettingsHub => "settings-hub",
    Menu => "menu",
    Sidebar => "sidebar" [0, 1, 2],
    // Settings card icons
    Theme => "theme",
    Accent => "accent",
    // Context menu
    Terminal => "terminal",
    Pin => "pin",
    External => "external",
    Open => "open",
    // "Open with" / "Open with <editor>" when the app's own icon can't be read. Not `FtApp`: that
    // is a glyph drawn small inside a file page and shrinks to a dot on its own.
    OpenWith => "open-with",
    Zip => "zip",
    Eye => "eye" [0, 1],
    Filter => "filter" [0, 1, 2],
    EyeOff => "eye-off" [0, 1],
    FileExt => "file-ext",
    Image => "image",
    Sort => "sort" [0, 1],
    Globe => "globe",
    Power => "power",
    Info => "info",
    History => "history",
    Clock => "clock",
    Calendar => "calendar",
    Dimensions => "dimensions",
    Camera => "camera",
    Lens => "lens",
    Sun => "sun",
    Window => "window",
    // One metaphor per command, so no two neighbors in a menu or settings page look alike
    Undo => "undo",
    Redo => "redo",
    CopyPath => "copy-path" [0, 1],
    Font => "font",
    Update => "update",
    Feedback => "feedback",
    Tray => "tray",
    TabNew => "tab-new",
    TabOpen => "tab-open",
    // Dual pane: synchronized browsing, folder compare; saved workspaces
    Link => "link",
    Compare => "compare",
    Workspaces => "workspaces",
    Explorer => "explorer",
    WindowStart => "window-start",
];

impl Icon {
    /// The fill drawn under a colored place icon, if it has one.
    pub(crate) const fn tint_layer(self) -> Option<Self> {
        Some(match self {
            Self::KfHome => Self::KfHomeFill,
            Self::KfUser => Self::KfUserFill,
            Self::KfDesktop => Self::KfDesktopFill,
            Self::KfDownload => Self::KfDownloadFill,
            Self::KfDocuments => Self::KfDocumentsFill,
            Self::KfPictures => Self::KfPicturesFill,
            Self::KfMusic => Self::KfMusicFill,
            Self::KfVideos => Self::KfVideosFill,
            Self::Cloud => Self::CloudFill,
            Self::Drive => Self::DriveFill,
            Self::NetDrive => Self::NetDriveFill,
            Self::Terminal => Self::TerminalFill,
            _ => return None,
        })
    }
}

macro_rules! file_art {
    ($format:ident, $name:literal) => {{
        static IMAGE: LazyLock<Arc<Image>> = LazyLock::new(|| {
            let bytes = include_bytes!(concat!("../assets/file-icons/", $name));
            Arc::new(Image::from_bytes(ImageFormat::$format, bytes.to_vec()))
        });
        Arc::clone(&IMAGE)
    }};
}

/// GPUI shares one render per SVG and display-size bucket across all file rows.
pub(crate) struct FileArtAtSize;

impl gpui::Asset for FileArtAtSize {
    type Source = (Arc<Image>, gpui::DevicePixels);
    type Output = std::result::Result<Arc<gpui::RenderImage>, gpui::ImageCacheError>;

    fn load(
        source: Self::Source,
        cx: &mut gpui::App,
    ) -> impl Future<Output = Self::Output> + Send + 'static {
        let renderer = cx.svg_renderer();
        async move {
            let (image, width) = source;
            let svg = renderer.parse_svg(image.bytes())?;
            let size = gpui::SvgSize::Size(gpui::size(width, width));
            renderer.render_parsed(&svg, size).map_err(Into::into)
        }
    }
}

/// Keep the bitmap close to its on-screen size without caching every slider position.
pub(crate) fn file_art_device_size(size: Pixels, scale: f32) -> gpui::DevicePixels {
    let pixels = (f32::from(size) * scale).ceil() as i32;
    const SIZES: [i32; 22] = [
        16, 20, 24, 28, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160, 192, 224, 256, 320, 384,
        448, 512,
    ];
    gpui::DevicePixels(
        SIZES
            .into_iter()
            .find(|&width| width >= pixels)
            .unwrap_or(SIZES[SIZES.len() - 1]),
    )
}

pub(crate) fn folder_front_art() -> Arc<Image> {
    file_art!(Svg, "folder-front.svg")
}

pub(crate) fn sculpted_file_art(kind: FileKind, extension: &str) -> Option<Arc<Image>> {
    let source = match kind {
        FileKind::Folder => file_art!(Svg, "folder.svg"),
        FileKind::Archive => file_art!(Svg, "folder_zip.svg"),
        FileKind::Code if matches!(extension, "ini" | "cfg" | "conf") => file_art!(Svg, "txt.svg"),
        FileKind::Code => file_art!(Svg, "code.svg"),
        FileKind::Executable | FileKind::Shortcut => file_art!(Svg, "app.svg"),
        FileKind::Image => file_art!(Svg, "image.svg"),
        FileKind::Audio => file_art!(Svg, "audio.svg"),
        FileKind::Pdf => file_art!(Svg, "pdf.svg"),
        FileKind::Spreadsheet => file_art!(Svg, "xlsx.svg"),
        FileKind::Text if extension == "csv" => file_art!(Svg, "xlsx.svg"),
        FileKind::Text if extension == "rtf" => file_art!(Svg, "docx.svg"),
        FileKind::Text => file_art!(Svg, "txt.svg"),
        FileKind::Video => file_art!(Svg, "video.svg"),
        FileKind::Document => file_art!(Svg, "docx.svg"),
        FileKind::Other | FileKind::Presentation | FileKind::Font | FileKind::DiskImage => {
            file_art!(Svg, "file.svg")
        }
    };
    Some(source)
}

/// A place icon in its own color, like the known folders in File Explorer and Files: a soft
/// tinted fill under the line, both from [`theme::place_tint`]. A plain folder uses the main
/// folder artwork; any other icon is a plain line in `color`. For the sidebar, Home and Ctrl+T; menus and
/// settings keep one-color line icons.
pub(crate) fn tinted(icon: Icon, size: Pixels, color: impl Into<Hsla>) -> AnyElement {
    if icon == Icon::Folder {
        return crate::explorer::kind_icon(FileKind::Folder, size);
    }
    let layer = |icon: Icon, color: Hsla| {
        svg()
            .absolute()
            .top_0()
            .left_0()
            .size(size)
            .path(icon.path())
            .text_color(color)
    };
    match (theme::place_tint(icon), icon.tint_layer()) {
        (Some((line, fill)), Some(under)) => div()
            .relative()
            .size(size)
            .flex_none()
            .child(layer(under, fill.into()))
            .child(layer(icon, line.into()))
            .into_any_element(),
        _ => svg()
            .path(icon.path())
            .size(size)
            .flex_none()
            .text_color(color)
            .into_any_element(),
    }
}

/// Progress ring track: the whole circle the arcs of [`ring_arc`] run along.
pub(crate) const RING_TRACK: &str = "ring/track.svg";
/// Arc lengths the ring is drawn with: `ring_arc` rounds to 1/RING_STEPS of a turn.
const RING_STEPS: u32 = 48;

/// Progress ring arc of `sweep` turns, clockwise from 12 o'clock. Made when first loaded (see
/// [`ring_svg`]); GPUI rasterizes each length once, and the spinner rotates the same sprite.
pub(crate) fn ring_arc(sweep: f32) -> String {
    let steps = (sweep.clamp(0., 1.) * RING_STEPS as f32).round() as u32;
    format!("ring/arc-{}.svg", steps.clamp(1, RING_STEPS))
}

/// The SVG for a [`RING_TRACK`] or [`ring_arc`] path: a 2-unit stroke of radius 7 on the 16-unit
/// grid, like the icons.
fn ring_svg(path: &str) -> Option<String> {
    let shape = if path == RING_TRACK {
        r#"<circle cx="8" cy="8" r="7"/>"#.to_owned()
    } else {
        let steps: u32 = path
            .strip_prefix("ring/arc-")?
            .strip_suffix(".svg")?
            .parse()
            .ok()?;
        if !(1..=RING_STEPS).contains(&steps) {
            return None;
        }
        if steps == RING_STEPS {
            r#"<circle cx="8" cy="8" r="7"/>"#.to_owned()
        } else {
            let turn = steps as f32 / RING_STEPS as f32;
            let angle = turn * std::f32::consts::TAU;
            let (x, y) = (8. + 7. * angle.sin(), 8. - 7. * angle.cos());
            let large = u8::from(turn > 0.5);
            format!(r#"<path d="M8 1A7 7 0 {large} 1 {x:.3} {y:.3}"/>"#)
        }
    };
    Some(format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="#000" stroke-width="2">{shape}</svg>"##
    ))
}

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path.starts_with("ring/") {
            return Ok(ring_svg(path).map(|svg| Cow::Owned(svg.into_bytes())));
        }
        let (path, part) = path
            .split_once('#')
            .map_or((path, None), |(p, id)| (p, Some(id)));
        let Some(name) = path
            .strip_prefix("icons/")
            .and_then(|p| p.strip_suffix(".svg"))
        else {
            return Ok(None);
        };
        let Some(&(_, bytes)) = ICONS.iter().find(|(n, _)| *n == name) else {
            return Ok(None);
        };
        let Some(part) = part else {
            return Ok(Some(Cow::Borrowed(bytes)));
        };
        // Only on a sprite atlas miss. Animated artwork has a shared view-box transform
        // and flat, named groups. Reuse the original paths without duplicating assets.
        let svg = std::str::from_utf8(bytes)?;
        let Some((header, groups)) = svg.split_once("<g id=\"") else {
            return Ok(None);
        };
        for group in groups.split("<g id=\"") {
            if let Some(body) = group
                .strip_prefix(part)
                .and_then(|s| s.strip_prefix("\">"))
                .and_then(|s| s.split_once("</g>"))
            {
                return Ok(Some(Cow::Owned(
                    format!("{header}{}</g></svg>", body.0).into_bytes(),
                )));
            }
        }
        Ok(None)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(ICONS
            .iter()
            .map(|(n, _)| SharedString::from(format!("icons/{n}.svg")))
            .filter(|p| p.starts_with(path))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_art_has_antialiased_edges_at_display_sizes() {
        let renderer = gpui::SvgRenderer::new(Arc::new(Assets));
        let source = sculpted_file_art(FileKind::Folder, "").unwrap();
        let svg = renderer.parse_svg(source.bytes()).unwrap();
        for (scale, expected) in [(1.0, 128), (1.25, 160), (2.0, 256)] {
            let width = file_art_device_size(gpui::px(120.), scale);
            assert_eq!(width, gpui::DevicePixels(expected));
            let image = renderer
                .render_parsed(&svg, gpui::SvgSize::Size(gpui::size(width, width)))
                .unwrap();
            assert_eq!(image.size(0).width, width);
            let pixels = image.as_bytes(0).unwrap();
            assert!(pixels.chunks_exact(4).any(|p| p[3] > 0 && p[3] < 255));
        }
    }

    #[test]
    fn supplied_file_art_decodes_with_transparency() {
        let renderer = gpui::SvgRenderer::new(Arc::new(Assets));
        for (kind, extension) in [
            (FileKind::Folder, ""),
            (FileKind::Archive, "zip"),
            (FileKind::Code, "ini"),
            (FileKind::Code, "rs"),
            (FileKind::Executable, "exe"),
            (FileKind::Image, "png"),
            (FileKind::Image, "svg"),
            (FileKind::Audio, "mp3"),
            (FileKind::Pdf, "pdf"),
            (FileKind::Presentation, "pptx"),
            (FileKind::Spreadsheet, "xlsx"),
            (FileKind::Text, "txt"),
            (FileKind::Video, "mp4"),
            (FileKind::Document, "docx"),
            (FileKind::Other, ""),
        ] {
            let asset = sculpted_file_art(kind, extension).expect("supplied icon");
            let image = asset.to_image_data(renderer.clone()).expect(extension);
            let pixels = image.as_bytes(0).unwrap();
            assert!(
                pixels.chunks_exact(4).any(|p| p[3] == 0),
                "{kind:?} transparency"
            );
            assert!(
                pixels.chunks_exact(4).any(|p| p[3] > 128),
                "{kind:?} visible pixels"
            );
        }
        assert!(Arc::ptr_eq(
            &sculpted_file_art(FileKind::Archive, "zip").unwrap(),
            &sculpted_file_art(FileKind::Archive, "7z").unwrap(),
        ));
        assert!(Arc::ptr_eq(
            &sculpted_file_art(FileKind::Image, "svg").unwrap(),
            &sculpted_file_art(FileKind::Image, "png").unwrap(),
        ));
    }

    /// The progress ring's layers load for every length it can be drawn with, and nothing else.
    #[test]
    fn ring_arcs_load_for_every_length() {
        let load = |path: &str| Assets.load(path).unwrap();
        for sweep in [0., 0.01, 0.04, 0.25, 0.5, 0.51, 0.99, 1.] {
            let path = ring_arc(sweep);
            let svg = load(&path).unwrap_or_else(|| panic!("{path}"));
            let svg = String::from_utf8_lossy(&svg);
            assert!(svg.contains(r#"viewBox="0 0 16 16""#), "{svg}");
        }
        assert_eq!(ring_arc(0.25), "ring/arc-12.svg");
        assert!(load(RING_TRACK).is_some());
        assert!(load("ring/arc-0.svg").is_none());
        assert!(load("ring/arc-49.svg").is_none());
        // More than half a turn takes the long way round.
        let long = load(&ring_arc(0.75)).unwrap();
        assert!(String::from_utf8_lossy(&long).contains("0 1 1 "));
    }

    /// Every icon is drawn on the same 16-unit grid, so icons line up at any size.
    #[test]
    fn icons_share_the_16_unit_grid() {
        for (name, bytes) in ICONS {
            let svg = String::from_utf8_lossy(bytes);
            assert!(svg.contains(r#"viewBox="0 0 16 16""#), "{name}");
        }
    }

    /// A place gets a color exactly when it has a fill layer to show it with.
    #[test]
    fn tinted_places_have_a_fill_layer() {
        let places = [
            Icon::KfHome,
            Icon::KfUser,
            Icon::KfDesktop,
            Icon::KfDownload,
            Icon::KfDocuments,
            Icon::KfPictures,
            Icon::KfMusic,
            Icon::KfVideos,
            Icon::Cloud,
            Icon::Drive,
            Icon::NetDrive,
            Icon::Terminal,
            Icon::Folder,
            Icon::Copy,
        ];
        for icon in places {
            assert_eq!(
                theme::place_tint(icon).is_some(),
                icon.tint_layer().is_some(),
                "{icon:?}"
            );
        }
    }
}
