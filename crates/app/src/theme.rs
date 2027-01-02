//! Design tokens.
//!
//! Two color layers:
//! - **Raw** ([`Palette`]): a few solid colors per theme. Switching theme only swaps this layer.
//! - **Semantic** (the functions below): the only layer components may use. Text, lines and washes are
//!   ink at some opacity, with opacities tuned per theme for contrast targets (noted on [`LIGHT`] / [`DARK`]).
//!
//! Lengths always come from the scales (`S_*` spacing, `H_*` heights, `FS_*` font sizes, `R_*` radii).
//! Literal colors or ad hoc radii outside `theme.rs` are rejected by `tests::ui_code_uses_theme_tokens`.
//!
//! The accent (signal color) is configurable ([`set_accent`]). Any color keeps its hue and chroma and only
//! lightness is adjusted so it stays legible in both light and dark themes ([`accent_for`]).

use std::borrow::Cow;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use arke_core::dirsize::Category;
use gpui::{
    BoxShadow, FontWeight, Hsla, Pixels, Rgba, StatefulInteractiveElement, Styled, point, px,
};

use crate::assets::Icon;
use crate::settings::DarkShade;

// --- Type ---

const WINDOWS_UI_FONT: &str = "Segoe UI Variable Text";
static BUNDLED_UI_FAMILIES: OnceLock<[&'static str; 2]> = OnceLock::new();
pub(crate) const DEFAULT_UI_FONT_LABEL: &str = "Inter Medium";
const BUNDLED_FONTS: [(&str, &str, FontWeight, &[u8]); 5] = [
    (
        "Allo Medium",
        "Allo",
        FontWeight::MEDIUM,
        include_bytes!("../assets/fonts/Allo-Medium.otf"),
    ),
    (
        "Allo SemiBold",
        "Allo",
        FontWeight::SEMIBOLD,
        include_bytes!("../assets/fonts/Allo-SemiBold.otf"),
    ),
    (
        "Inter Regular",
        "Inter",
        FontWeight::NORMAL,
        include_bytes!("../assets/fonts/Inter-Regular.otf"),
    ),
    (
        DEFAULT_UI_FONT_LABEL,
        "Inter",
        FontWeight::MEDIUM,
        include_bytes!("../assets/fonts/Inter-Medium.otf"),
    ),
    (
        "Inter SemiBold",
        "Inter",
        FontWeight::SEMIBOLD,
        include_bytes!("../assets/fonts/Inter-SemiBold.otf"),
    ),
];

pub(crate) fn bundled_font_labels() -> impl Iterator<Item = &'static str> {
    BUNDLED_FONTS.iter().map(|(label, _, _, _)| *label)
}

pub(crate) fn ui_font_label(label: &str) -> &str {
    match label {
        "" => DEFAULT_UI_FONT_LABEL,
        "Allo" | "Allo Thin" | "Allo Extra Light" | "Allo Light" | "Allo Regular" => "Allo Medium",
        "Allo Bold" | "Allo Extra Bold" | "Allo Black" => "Allo SemiBold",
        _ => label,
    }
}

pub(crate) fn ui_font_choice(label: &str) -> (&str, FontWeight) {
    let label = ui_font_label(label);
    BUNDLED_FONTS
        .iter()
        .find(|(name, _, _, _)| name.eq_ignore_ascii_case(label))
        .map_or((label, FontWeight::NORMAL), |(_, family, weight, _)| {
            let families = BUNDLED_UI_FAMILIES.get().copied();
            let family =
                families.map_or(*family, |families| families[usize::from(*family == "Allo")]);
            (family, *weight)
        })
}

/// Loads Gho's bundled UI faces into the app's private font collection.
pub(crate) fn register_ui_fonts(cx: &gpui::App) {
    let text = cx.text_system();
    let faces = BUNDLED_FONTS
        .iter()
        .map(|(_, _, _, bytes)| Cow::Borrowed(*bytes))
        .collect();
    let families = BUNDLED_UI_FAMILIES.get_or_init(|| {
        if let Err(error) = text.add_fonts(faces) {
            log::warn!("Could not load bundled UI fonts: {error:#}");
            return [WINDOWS_UI_FONT; 2];
        }
        ["Inter", "Allo"].map(|family| {
            if text
                .get_font_for_id(text.resolve_font(&gpui::font(family)))
                .is_some_and(|resolved| resolved.family == family)
            {
                family
            } else {
                WINDOWS_UI_FONT
            }
        })
    });
    log::info!("Default interface font: {}", families[0]);
}

/// User-selected UI font (`None` if unchanged).
static FONT: parking_lot::RwLock<Option<gpui::SharedString>> = parking_lot::RwLock::new(None);

/// UI font.
fn selected_ui_font() -> (gpui::SharedString, FontWeight) {
    let selected = FONT.read();
    let (family, weight) = ui_font_choice(selected.as_deref().unwrap_or_default());
    (family.to_owned().into(), weight)
}

/// Sets the UI font (empty string means default). Returns whether it changed.
pub(crate) fn set_font(name: &str) -> bool {
    let wanted =
        (!name.trim().is_empty()).then(|| gpui::SharedString::from(name.trim().to_owned()));
    let mut font = FONT.write();
    if *font == wanted {
        return false;
    }
    *font = wanted;
    drop(font);
    LOOK.fetch_add(1, Ordering::Relaxed);
    true
}

/// Sets the application font on UI elements. Windows handles fallback glyphs for
/// filenames containing other writing systems.
pub(crate) trait UiFont: gpui::Styled + Sized {
    #[must_use]
    fn ui_font(mut self) -> Self {
        let style = self.text_style();
        let (family, weight) = selected_ui_font();
        style.font_family = Some(family);
        if style.font_weight.is_none() {
            style.font_weight = Some(weight);
        }
        self
    }
}

impl<T: gpui::Styled> UiFont for T {}

/// The UI font at `weight`, for measuring text before layout.
pub(crate) fn ui_font_at(weight: FontWeight) -> gpui::Font {
    let (family, base_weight) = selected_ui_font();
    gpui::Font {
        family,
        features: gpui::FontFeatures::default(),
        fallbacks: None,
        weight: if weight == FontWeight::NORMAL {
            base_weight
        } else {
            weight
        },
        style: gpui::FontStyle::Normal,
    }
}

pub(crate) const FW_STRONG: FontWeight = FontWeight::SEMIBOLD;

// --- Interface scale ---

/// Interface scale in percent (80..=150), applied on top of the Windows DPI scale.
static SCALE_PCT: AtomicU32 = AtomicU32::new(100);

pub(crate) const SCALES: [u32; 6] = [80, 90, 100, 110, 125, 150];

/// Sets the interface scale (percent). Returns whether it changed; every window repaints.
pub(crate) fn set_scale(pct: u32) -> bool {
    let pct = pct.clamp(SCALES[0], SCALES[SCALES.len() - 1]);
    if SCALE_PCT.swap(pct, Ordering::Relaxed) == pct {
        return false;
    }
    LOOK.fetch_add(1, Ordering::Relaxed);
    true
}

pub(crate) fn scale_pct() -> u32 {
    SCALE_PCT.load(Ordering::Relaxed)
}

/// A size in logical pixels at 100%, multiplied by the interface scale.
pub(crate) fn scaled_px(base: f32) -> Pixels {
    px(base * scale_pct() as f32 / 100.)
}

macro_rules! scaled {
    ($name:ident, $base:expr) => {
        #[inline]
        pub(crate) fn $name() -> Pixels {
            scaled_px($base)
        }
    };
}

// Keyboard shortcut badges only (`Ctrl T`, `Esc`); everything else reads at 12 px or more.
scaled!(fs_11, 11.);
// Secondary text: dates, types, sizes, captions, hints.
scaled!(fs_12, 12.);
scaled!(fs_13, 13.);
// Body: list names, menu items, sidebar items, section headings (WinUI's body size).
scaled!(fs_14, 14.);
scaled!(fs_15, 15.);
scaled!(fs_20, 20.);
// Page titles (Home, Settings), semibold.
scaled!(fs_24, 24.);

// --- Spacing and heights (multiples of 4) ---

scaled!(s_2, 2.);
scaled!(s_4, 4.);
scaled!(s_6, 6.);
scaled!(s_8, 8.);
scaled!(s_12, 12.);
scaled!(s_16, 16.);
scaled!(s_20, 20.);
scaled!(s_24, 24.);
// Max tooltip width; longer text wraps.
scaled!(tooltip_max_w, 360.);
scaled!(s_32, 32.);

// List row height (standard density).
scaled!(h_row, 32.);
// List row height (compact, used in dual pane).
scaled!(h_row_compact, 28.);
// List row height (comfortable).
scaled!(h_row_comfortable, 40.);
// Controls: buttons, inputs.
scaled!(h_ctl, 32.);
// Small controls: context bar actions.
scaled!(h_ctl_sm, 26.);
// Controls inside popovers: segments, filter buttons, menu rows.
scaled!(h_ctl_md, 30.);
// Frame top bar.
scaled!(h_bar, 48.);
// Context bar.
scaled!(h_ctx, 44.);
// Column header row.
scaled!(h_header, 30.);

// Sidebar width, including the left margin.
pub(crate) const SIDEBAR_W_BASE: f32 = 248.;
pub(crate) const SIDEBAR_MIN: f32 = 180.;
pub(crate) const SIDEBAR_MAX: f32 = 420.;

static SIDEBAR_BASE: AtomicU32 = AtomicU32::new(0);

/// Sets the dragged sidebar width (at 100%); 0 is the default. Returns whether it changed.
pub(crate) fn set_sidebar_base(base: f32) -> bool {
    let bits = if base <= 0. {
        0
    } else {
        base.clamp(SIDEBAR_MIN, SIDEBAR_MAX).to_bits()
    };
    if SIDEBAR_BASE.swap(bits, Ordering::Relaxed) == bits {
        return false;
    }
    LOOK.fetch_add(1, Ordering::Relaxed);
    true
}

/// The dragged sidebar width at 100% (0 when it is the default).
pub(crate) fn sidebar_base() -> f32 {
    f32::from_bits(SIDEBAR_BASE.load(Ordering::Relaxed))
}

/// Full sidebar width, including the left margin.
pub(crate) fn sidebar_full_width() -> Pixels {
    let bits = SIDEBAR_BASE.load(Ordering::Relaxed);
    scaled_px(if bits == 0 {
        SIDEBAR_W_BASE
    } else {
        f32::from_bits(bits)
    })
}
// Width of the collapsed sidebar: a column of icons (#91).
scaled!(rail_w, 52.);

static SIDEBAR_COLLAPSED: AtomicBool = AtomicBool::new(false);

/// Collapses or expands the sidebar. Returns whether it changed; windows must repaint if so.
pub(crate) fn set_sidebar_collapsed(collapsed: bool) -> bool {
    let changed = SIDEBAR_COLLAPSED.swap(collapsed, Ordering::Relaxed) != collapsed;
    if changed {
        LOOK.fetch_add(1, Ordering::Relaxed);
    }
    changed
}

pub(crate) fn sidebar_collapsed() -> bool {
    SIDEBAR_COLLAPSED.load(Ordering::Relaxed)
}

/// The sidebar's width now: full, or the column of icons.
pub(crate) fn sidebar_width() -> Pixels {
    if sidebar_collapsed() {
        rail_w()
    } else {
        sidebar_full_width()
    }
}
// Search options panel below the filter box (scope, filters, contents): wide enough for every
// control on one line in each language.
scaled!(search_panel_w, 440.);
// Widest value shown on a filter button (a long hand-typed term is cut off).
scaled!(filter_value_max_w, 180.);
// Narrowest filter menu in the search panel.
scaled!(filter_menu_w, 208.);
// The Name column's automatic width, until the user sizes it: what the other columns leave in
// the pane, but at least `col_name()` and at most `col_name_max()` (see `explorer_layout.rs`).
scaled!(col_name, 180.);
scaled!(col_name_max, 480.);
scaled!(col_modified, 140.);
scaled!(col_type, 130.);
scaled!(col_size, 84.);
scaled!(col_extension, 72.);
scaled!(col_attributes, 64.);
scaled!(col_link_target, 240.);
scaled!(col_location, 260.);
/// One icon size of the grid: cell size, the area thumbnails and icons fill, and what an icon that
/// only exists at a small size is drawn at instead (stretched further it would blur).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Tile {
    pub(crate) w: Pixels,
    pub(crate) h: Pixels,
    pub(crate) image: Pixels,
    pub(crate) icon: Pixels,
}

// Height is the image area plus two lines of 12 px file name plus padding (52); both lines must
// fit. Width leaves the name 28 px more than the image, with a floor so short names still fit.
/// Small icons.
pub(crate) const TILE_LARGEST: Tile = Tile {
    w: px(284.),
    h: px(308.),
    image: px(256.),
    icon: px(160.),
};

pub(crate) const TILE_SMALL: Tile = Tile {
    w: px(84.),
    h: px(100.),
    image: px(48.),
    icon: px(40.),
};
/// Medium icons.
pub(crate) const TILE_MEDIUM: Tile = Tile {
    w: px(96.),
    h: px(116.),
    image: px(64.),
    icon: px(48.),
};
/// Large icons (the default).
pub(crate) const TILE_LARGE: Tile = Tile {
    w: px(116.),
    h: px(140.),
    image: px(88.),
    icon: px(64.),
};
/// Extra large icons.
pub(crate) const TILE_XL: Tile = Tile {
    w: px(220.),
    h: px(244.),
    image: px(192.),
    icon: px(128.),
};
// Details view tree: indent per nesting level and the expand chevron's box.
scaled!(tree_indent, 18.);
scaled!(tree_chevron, 16.);
// Quick Look card: the largest it grows on big screens, and the smallest gap it keeps to the
// window edges (it otherwise takes a share of the window, see `explorer_preview.rs`).
scaled!(ql_max_w, 1280.);
scaled!(ql_max_h, 960.);
scaled!(ql_margin, 24.);
// Comfortable reading width for documents (Quick Look's Markdown).
scaled!(read_w, 760.);
// Quick Look's empty states: the kind icon, large.
scaled!(icon_hero, 96.);
// Title icons (the preview pane's folder name, Quick Look's title bar).
scaled!(icon_lg, 20.);
// Icons.
scaled!(icon, 16.);
scaled!(icon_sm, 12.);

// --- Radii: outer - padding = inner ---

// Badges, kbd, thumbnails.
scaled!(r_4, 4.);
// Buttons, rows, inputs, menu items.
scaled!(r_8, 8.);
// Cards, menus, dialogs.
scaled!(r_12, 12.);
/// Pills, progress bars.
pub(crate) const R_FULL: Pixels = px(999.);

// --- Raw layer ---

pub(crate) struct Palette {
    ground: Rgba,
    surface: Rgba,
    overlay: Rgba,
    ink: Rgba,
    signal: Rgba,
    danger: Rgba,
    /// Error InfoBar background (WinUI's critical severity fill): soft, so text stays in `ink`
    /// and only the icon carries the danger color.
    danger_surface: Rgba,
    /// Green check for cloud files available on this device (green, as in Windows Explorer).
    synced: Rgba,
    /// Folder compare: an item only one side has (blue, like an added line in a diff).
    diff_unique: Rgba,
    /// Folder compare: an item both sides have in different versions (amber).
    diff_changed: Rgba,
    on_signal: Rgba,
    veil: Rgba,
    /// Fraction of the signal color mixed into the frame.
    frame_tint: f32,
    a_muted: f32,
    a_subtle: f32,
    a_disabled: f32,
    a_line: f32,
    a_line_strong: f32,
    a_wash: f32,
    a_wash_strong: f32,
    a_signal_wash: f32,
    /// OKLCH lightness and chroma for file type colors.
    kind_l: f32,
    kind_c: f32,
}

const fn hex(v: u32) -> Rgba {
    Rgba {
        r: ((v >> 16) & 0xff) as f32 / 255.,
        g: ((v >> 8) & 0xff) as f32 / 255.,
        b: (v & 0xff) as f32 / 255.,
        a: 1.,
    }
}

/// Light. Contrast on surface/ground: muted 8.4/7.8, subtle 5.0/4.8, signal 5.0/4.7.
pub(crate) const LIGHT: Palette = Palette {
    ground: hex(0xf3f3f3),
    surface: hex(0xfbfbfb),
    overlay: hex(0xffffff),
    ink: hex(0x1b1b1b),
    // A clean orange (Tailwind orange-700) rather than the old brick #b9491f, which read brown
    // next to the gray frame.
    signal: hex(0xc2410c),
    danger: hex(0xc4314b),
    danger_surface: hex(0xfde7e9),
    synced: hex(0x107c10),
    diff_unique: hex(0x0a5aa4),
    diff_changed: hex(0x875000),
    on_signal: hex(0xffffff),
    veil: hex(0x141414),
    frame_tint: 0.,
    a_muted: 0.78,
    a_subtle: 0.63,
    a_disabled: 0.36,
    a_line: 0.10,
    a_line_strong: 0.22,
    a_wash: 0.045,
    a_wash_strong: 0.08,
    a_signal_wash: 0.12,
    kind_l: 0.60,
    kind_c: 0.15,
};

/// Dark, the default: near black and neutral, so pictures and file icons are what lights up. In
/// every dark theme the frame is the darkest layer, the file pane one step up, and floating layers
/// one more. The colored presets inherit its text and control weights.
pub(crate) const DARK: Palette = Palette {
    ground: hex(0x0c0c0c),
    surface: hex(0x171717),
    overlay: hex(0x282828),
    // Softer than white, which glares on a background this dark.
    ink: hex(0xececec),
    // Tailwind orange-400: saturated orange, not salmon.
    signal: hex(0xfb923c),
    danger: hex(0xf07a8c),
    danger_surface: hex(0x2e191b),
    synced: hex(0x6ccb5f),
    diff_unique: hex(0x60cdff),
    diff_changed: hex(0xf2c661),
    on_signal: hex(0x1a0f0a),
    veil: hex(0x000000),
    frame_tint: 0.,
    a_muted: 0.77,
    a_subtle: 0.58,
    a_disabled: 0.34,
    // Lines and washes carry more of the structure than the small steps between the layers.
    a_line: 0.09,
    a_line_strong: 0.18,
    a_wash: 0.05,
    a_wash_strong: 0.09,
    // The signal is bright, so its wash stays low (text on it stays above 9.5:1).
    a_signal_wash: 0.10,
    kind_l: 0.74,
    kind_c: 0.12,
};

/// Dark gray: soft contrast for bright rooms. The same layers as Dark, on a clearly gray pane.
pub(crate) const DARK_GRAY: Palette = Palette {
    ground: hex(0x202020),
    surface: hex(0x2c2c2c),
    overlay: hex(0x3b3b3b),
    ink: hex(0xfafafa),
    signal: hex(0xffab62),
    danger_surface: hex(0x442726),
    a_muted: 0.84,
    a_subtle: 0.66,
    a_disabled: 0.34,
    a_wash_strong: 0.075,
    ..DARK
};

const MIDNIGHT: Palette = Palette {
    ground: hex(0x0b111b),
    surface: hex(0x131c2a),
    overlay: hex(0x213046),
    ink: hex(0xe2ecfa),
    signal: hex(0x8abaff),
    on_signal: hex(0x101a2c),
    ..DARK
};

const PINE: Palette = Palette {
    ground: hex(0x0a1310),
    surface: hex(0x111e19),
    overlay: hex(0x1f322a),
    ink: hex(0xe0eee6),
    signal: hex(0x73d9ad),
    on_signal: hex(0x0d2017),
    ..DARK
};

const PLUM: Palette = Palette {
    ground: hex(0x130d18),
    surface: hex(0x1d1625),
    overlay: hex(0x30253d),
    ink: hex(0xece3f4),
    signal: hex(0xd1a7f2),
    on_signal: hex(0x22162e),
    ..DARK
};

const DARK_PALETTES: [Palette; 5] = [DARK, DARK_GRAY, MIDNIGHT, PINE, PLUM];
const SHADE_SELECTION: f32 = 0.11;
const DARK_SELECTION: f32 = 0.13;

static IS_DARK: AtomicBool = AtomicBool::new(false);
static DARK_SHADE: AtomicU32 = AtomicU32::new(DarkShade::Dark as u32);
static BLUR_TINT: AtomicU32 = AtomicU32::new(0);
static TRANSPARENCY: AtomicU32 = AtomicU32::new(0);
/// Bumped on every mode or accent change. Each window remembers the version it drew and repaints fully on mismatch.
static LOOK: AtomicU32 = AtomicU32::new(0);

/// Another display preference changed (list columns, date format, ...); all windows must repaint.
pub(crate) fn touch() {
    LOOK.fetch_add(1, Ordering::Relaxed);
}

/// Current look version (mode, accent).
pub(crate) fn look() -> u32 {
    LOOK.load(Ordering::Relaxed)
}

// --- Accent ---

/// No custom accent; use the theme's Gho orange.
const NO_ACCENT: u32 = u32::MAX;
/// Custom accent: light theme signal and its text color, then dark theme signal and its text color (0xRRGGBB).
static ACCENT: [AtomicU32; 4] = [
    AtomicU32::new(NO_ACCENT),
    AtomicU32::new(NO_ACCENT),
    AtomicU32::new(NO_ACCENT),
    AtomicU32::new(NO_ACCENT),
];

/// Wash strength of the custom accent (light, dark theme) as `f32` bits; `NO_ACCENT` means the
/// palette's own.
static ACCENT_WASH: [AtomicU32; 2] = [AtomicU32::new(NO_ACCENT), AtomicU32::new(NO_ACCENT)];

/// Minimum contrast of the signal color against the background when used for text or icons.
const ACCENT_CONTRAST: f32 = 4.5;
/// Max OKLCH lightness of the dark theme signal; brighter and text on the wash drops below 10:1.
const ACCENT_DARK_MAX_L: f32 = 0.75;

/// Settings page swatches (besides Gho orange). Names are locale key suffixes.
pub(crate) const ACCENT_PRESETS: [(&str, u32); 9] = [
    ("blue", 0x0078d4),
    ("indigo", 0x5b5fc7),
    ("purple", 0x8e4ec6),
    ("pink", 0xd6338a),
    ("red", 0xd13438),
    ("amber", 0xc27c0e),
    ("green", 0x2e8b3a),
    ("teal", 0x0e8a8a),
    ("graphite", 0x69797e),
];

/// Color of one hue strip cell (`hue` is the OKLCH angle).
pub(crate) fn accent_from_hue(hue: f32) -> u32 {
    pack(in_gamut(0.62, 0.16, hue))
}

/// Sets the accent (`None` restores Gho orange). Returns whether it changed; windows must repaint if so.
pub(crate) fn set_accent(color: Option<u32>) -> bool {
    let values = match color {
        None => [NO_ACCENT; 4],
        Some(rgb) => {
            let color = hex(rgb & 0x00ff_ffff);
            let (light, on_light) = accent_for(color, &LIGHT);
            let (dark, on_dark) = accent_for(color, dark_palette());
            [pack(light), pack(on_light), pack(dark), pack(on_dark)]
        }
    };
    let washes = match color {
        None => [NO_ACCENT; 2],
        Some(_) => [
            wash_strength(hex(values[0]), &LIGHT).to_bits(),
            wash_strength(hex(values[2]), dark_palette()).to_bits(),
        ],
    };
    for (slot, value) in ACCENT_WASH.iter().zip(washes) {
        slot.store(value, Ordering::Relaxed);
    }
    let mut changed = false;
    for (slot, value) in ACCENT.iter().zip(values) {
        changed |= slot.swap(value, Ordering::Relaxed) != value;
    }
    if changed {
        LOOK.fetch_add(1, Ordering::Relaxed);
    }
    changed
}

/// Default accent (Gho orange) as it appears in the light theme, for the settings swatches and hex input.
pub(crate) const GHO_ACCENT: u32 = 0x00c2_410c;

/// Signal color actually used for `color` in the current theme. Swatches use it so they match the result.
pub(crate) fn accent_preview(color: u32) -> Rgba {
    accent_for(hex(color & 0x00ff_ffff), p()).0
}

/// Default accent (Gho orange) in the current theme.
pub(crate) fn accent_default() -> Rgba {
    p().signal
}

/// Turns a user color into this theme's signal color plus the text color drawn on it.
///
/// Hue and chroma are kept; only lightness moves (darker in light theme, lighter in dark theme) until it reaches
/// [`ACCENT_CONTRAST`] against both paper and frame. Colors that already pass are left unchanged.
fn accent_for(color: Rgba, palette: &Palette) -> (Rgba, Rgba) {
    let (l, c, h) = to_oklch(color);
    let dark_theme = luminance(palette.surface) < 0.2;
    let clear_enough = |candidate: Rgba| {
        contrast(candidate, palette.surface) >= ACCENT_CONTRAST
            && contrast(candidate, palette.ground) >= ACCENT_CONTRAST
    };
    let mut signal = Rgba { a: 1., ..color };
    let too_bright = dark_theme && l > ACCENT_DARK_MAX_L;
    if too_bright || !clear_enough(signal) {
        // Step toward legibility and stop at the first passing lightness, the closest to the original.
        let mut lightness = if too_bright {
            ACCENT_DARK_MAX_L
        } else {
            l.clamp(0.06, 0.97)
        };
        let step = if dark_theme { 0.005 } else { -0.005 };
        loop {
            signal = in_gamut(lightness, c, h);
            if clear_enough(signal) || !(0.05..=0.98).contains(&lightness) {
                break;
            }
            lightness += step;
        }
    }
    // Text on it: white or a very dark shade of the same hue, whichever contrasts more.
    let white = hex(0xffffff);
    let deep = in_gamut(0.17, 0.02, h);
    let on = if contrast(white, signal) >= contrast(deep, signal) {
        white
    } else {
        deep
    };
    (signal, on)
}

fn pack(c: Rgba) -> u32 {
    let channel = |v: f32| (v.clamp(0., 1.) * 255.).round() as u32;
    (channel(c.r) << 16) | (channel(c.g) << 8) | channel(c.b)
}

/// How strongly `signal` washes selected rows so they stand out from the paper as much as with Gho
/// orange: a fixed alpha leaves dark accents (blue, red) fainter than light ones (orange, amber).
/// Same contrast against the paper also means text on the wash reads the same.
fn wash_strength(signal: Rgba, palette: &Palette) -> f32 {
    let target = contrast(
        mix(palette.surface, palette.signal, palette.a_signal_wash),
        palette.surface,
    );
    let (mut low, mut high) = (palette.a_signal_wash * 0.5, palette.a_signal_wash * 2.);
    for _ in 0..16 {
        let mid = f32::midpoint(low, high);
        if contrast(mix(palette.surface, signal, mid), palette.surface) < target {
            low = mid;
        } else {
            high = mid;
        }
    }
    high
}

/// Custom accent for the current theme (`None` if not set). `which`: 0 is the signal, 1 the text on it.
fn accent(which: usize) -> Option<Rgba> {
    let slot = if is_dark() { 2 } else { 0 } + which;
    let value = ACCENT[slot].load(Ordering::Relaxed);
    (value != NO_ACCENT).then(|| hex(value))
}

fn luminance(c: Rgba) -> f32 {
    let lin = |v: f32| {
        if v <= 0.039_28 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
}

/// WCAG contrast; a translucent `fg` is composited onto `bg` first.
fn contrast(fg: Rgba, bg: Rgba) -> f32 {
    let fg = mix(bg, Rgba { a: 1., ..fg }, fg.a);
    let (a, b) = (luminance(fg), luminance(bg));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

pub(crate) fn set_transparency(percent: u8) {
    let percent = u32::from(percent.min(100));
    if TRANSPARENCY.swap(percent, Ordering::Relaxed) != percent {
        LOOK.fetch_add(1, Ordering::Relaxed);
    }
}

pub(crate) fn set_blur_color(color: Option<u32>) {
    let value = color.map_or(0, |rgb| 0xff00_0000 | (rgb & 0x00ff_ffff));
    if BLUR_TINT.swap(value, Ordering::Relaxed) != value {
        touch();
    }
}

pub(crate) fn see_through() -> bool {
    TRANSPARENCY.load(Ordering::Relaxed) > 0
}

pub(crate) const fn window_background(transparent: bool) -> gpui::WindowBackgroundAppearance {
    if transparent {
        gpui::WindowBackgroundAppearance::Transparent
    } else {
        gpui::WindowBackgroundAppearance::Opaque
    }
}

/// How much of the desktop shows at 100%. The rest is a light backing that keeps labels visible.
const MOST_SEE_THROUGH: f32 = 0.85;

/// One backing for the whole frame. Every percent lets the same amount more through.
fn frame_color(base: Rgba, percent: u32, tint: u32) -> Rgba {
    let t = percent.min(100) as f32 / 100.;
    let through = MOST_SEE_THROUGH * t;
    let color = if tint == 0 || percent == 0 {
        base
    } else {
        // Change hue independently from both the opacity and the blur radius.
        let tone = tint_like(hex(tint & 0x00ff_ffff), base, 0.12);
        mix(base, tone, (t * 2.).min(0.68))
    };
    alpha(color, 1. - through)
}

// --- Background tint ---

/// Frame (sidebar, top bar) tint: light theme ground, dark theme ground (0xRRGGBB).
static TINT: [AtomicU32; 2] = [AtomicU32::new(NO_ACCENT), AtomicU32::new(NO_ACCENT)];
/// A lighter tint for the light and dark content surfaces.
static PAPER_TINT: [AtomicU32; 2] = [AtomicU32::new(NO_ACCENT), AtomicU32::new(NO_ACCENT)];

/// Max tint chroma (OKLCH): visible without competing with content.
const TINT_CHROMA: f32 = 0.035;
/// Paper gets half the tint: same hue as the frame, without skewing file icon and thumbnail colors.
const PAPER_TINT_CHROMA: f32 = 0.016;

/// Tints the frame with the hue of `color` (`None` is neutral gray). Returns whether it changed.
pub(crate) fn set_tint(color: Option<u32>, custom: bool) -> bool {
    let values = match color {
        None => [NO_ACCENT; 2],
        Some(rgb) => {
            let color = hex(rgb & 0x00ff_ffff);
            [
                pack(tint_for(color, &LIGHT)),
                pack(if custom {
                    custom_surface(color, false)
                } else {
                    tint_for(color, dark_palette())
                }),
            ]
        }
    };
    let paper = match color {
        None => [NO_ACCENT; 2],
        Some(rgb) => {
            let color = hex(rgb & 0x00ff_ffff);
            let like = |base: Rgba| pack(tint_like(color, base, PAPER_TINT_CHROMA));
            [
                like(LIGHT.surface),
                if custom {
                    pack(custom_surface(color, true))
                } else {
                    like(dark_palette().surface)
                },
            ]
        }
    };
    let mut changed = false;
    for (slot, value) in TINT.iter().zip(values) {
        changed |= slot.swap(value, Ordering::Relaxed) != value;
    }
    for (slot, value) in PAPER_TINT.iter().zip(paper) {
        changed |= slot.swap(value, Ordering::Relaxed) != value;
    }
    if changed {
        LOOK.fetch_add(1, Ordering::Relaxed);
    }
    changed
}

/// The chosen color controls both hue and brightness within the readable dark palette.
fn custom_surface(color: Rgba, paper: bool) -> Rgba {
    let (lightness, chroma, hue) = to_oklch(color);
    let base = if paper { 0.18 } else { 0.12 };
    let max_chroma = if paper { 0.040 } else { 0.050 };
    in_gamut(base + lightness * 0.087, chroma.min(max_chroma), hue)
}

/// Frame and paper of the custom theme in this color, for the settings preview.
pub(crate) fn custom_preview(rgb: u32) -> (Rgba, Rgba) {
    let color = hex(rgb & 0x00ff_ffff);
    (custom_surface(color, false), custom_surface(color, true))
}

/// Frame tinted with `color` in the current theme, for the settings preview (`None` is neutral gray).
pub(crate) fn tint_preview(color: Option<u32>) -> Rgba {
    let palette = p();
    color.map_or(palette.ground, |rgb| {
        tint_for(hex(rgb & 0x00ff_ffff), palette)
    })
}

/// A mini window drawn in the light or dark theme whatever the current one is, for the Theme
/// preview tiles in Settings. Follows the chosen accent and background tint.
pub(crate) struct ModePreview {
    pub(crate) frame: Rgba,
    pub(crate) paper: Rgba,
    /// Text lines and the selected row's label.
    pub(crate) ink: Rgba,
    /// Secondary lines and the sidebar.
    pub(crate) ink_faint: Rgba,
    pub(crate) accent: Rgba,
}

/// Other presets show their own palette, with the accent the user chose (it stays when they switch).
/// The active shade also previews custom overrides.
pub(crate) fn mode_preview(shade: Option<DarkShade>, show_tint: bool) -> ModePreview {
    let palette = shade.map_or(&LIGHT, |shade| &DARK_PALETTES[shade as usize]);
    let slot = usize::from(shade.is_some());
    let in_use = shade.is_none_or(|shade| shade as u32 == DARK_SHADE.load(Ordering::Relaxed));
    let stored = |value: u32| (value != NO_ACCENT).then(|| hex(value));
    let tinted = |value: u32| stored(value).filter(|_| in_use);
    ModePreview {
        frame: tinted(TINT[slot].load(Ordering::Relaxed))
            .filter(|_| show_tint)
            .unwrap_or(palette.ground),
        paper: tinted(PAPER_TINT[slot].load(Ordering::Relaxed))
            .filter(|_| show_tint)
            .unwrap_or(palette.surface),
        ink: alpha(palette.ink, palette.a_muted),
        ink_faint: alpha(palette.ink, palette.a_disabled),
        accent: stored(ACCENT[slot * 2].load(Ordering::Relaxed)).unwrap_or(palette.signal),
    }
}

/// Frame color: same lightness as the original ground (text contrast unchanged), with the hue and a little chroma of `color`.
fn tint_for(color: Rgba, palette: &Palette) -> Rgba {
    tint_like(color, palette.ground, TINT_CHROMA)
}

/// Lightness of `base`, hue of `color`, chroma capped at `max_chroma`.
fn tint_like(color: Rgba, base: Rgba, max_chroma: f32) -> Rgba {
    let (_, chroma, hue) = to_oklch(color);
    let (lightness, _, _) = to_oklch(base);
    in_gamut(lightness, chroma.min(max_chroma), hue)
}

fn paper_tint() -> Option<Rgba> {
    let value = PAPER_TINT[usize::from(is_dark())].load(Ordering::Relaxed);
    (value != NO_ACCENT).then(|| hex(value))
}

/// Window ground, tinted when a background tint is set.
fn ground() -> Rgba {
    let value = TINT[usize::from(is_dark())].load(Ordering::Relaxed);
    if value == NO_ACCENT {
        p().ground
    } else {
        hex(value)
    }
}

/// Switches theme to follow the system light/dark mode. Windows must repaint afterwards.
pub(crate) fn set_dark(dark: bool) {
    if IS_DARK.swap(dark, Ordering::Relaxed) != dark {
        LOOK.fetch_add(1, Ordering::Relaxed);
    }
}

pub(crate) fn is_dark() -> bool {
    IS_DARK.load(Ordering::Relaxed)
}

/// Set before deriving the accent and background tint for this palette.
pub(crate) fn set_dark_shade(shade: DarkShade) {
    if DARK_SHADE.swap(shade as u32, Ordering::Relaxed) != shade as u32 {
        touch();
    }
}

fn dark_palette() -> &'static Palette {
    &DARK_PALETTES[DARK_SHADE.load(Ordering::Relaxed) as usize]
}

fn p() -> &'static Palette {
    if is_dark() { dark_palette() } else { &LIGHT }
}

const fn alpha(c: Rgba, a: f32) -> Rgba {
    Rgba { a, ..c }
}

/// Interpolates between two colors including alpha, for animation frames.
pub(crate) fn blend(from: Rgba, to: Rgba, t: f32) -> Rgba {
    let t = t.clamp(0., 1.);
    Rgba {
        r: from.r + (to.r - from.r) * t,
        g: from.g + (to.g - from.g) * t,
        b: from.b + (to.b - from.b) * t,
        a: from.a + (to.a - from.a) * t,
    }
}

fn mix(base: Rgba, other: Rgba, t: f32) -> Rgba {
    Rgba {
        r: base.r + (other.r - base.r) * t,
        g: base.g + (other.g - base.g) * t,
        b: base.b + (other.b - base.b) * t,
        a: 1.,
    }
}

// --- Semantic: surfaces ---

/// Frame behind the sidebar and top bar.
pub(crate) fn frame() -> Rgba {
    frame_color(
        frame_solid(),
        TRANSPARENCY.load(Ordering::Relaxed),
        BLUR_TINT.load(Ordering::Relaxed),
    )
}

/// Full-strength frame color for overlays.
pub(crate) fn frame_solid() -> Rgba {
    mix(ground(), signal(), p().frame_tint)
}

/// The content pane and the active top tab use the same background.
pub(crate) fn paper() -> Rgba {
    surface()
}

// Fixed artwork and overlay colors must remain legible over arbitrary media.
pub(crate) fn media_white() -> Rgba { gpui::rgb(0xffffff) }
pub(crate) fn folder_liner() -> Rgba { gpui::rgb(0xffefbd) }
pub(crate) fn film_hole() -> Rgba { gpui::rgb(0xd0d4dc) }
pub(crate) fn film_edge() -> Rgba { gpui::rgb(0x171a21) }

pub(crate) fn preview_corners<T: gpui::Styled>(el: T) -> T {
    el.rounded_bl(r_12()).rounded_br(r_12())
}

pub(crate) fn footer_corners<T: gpui::Styled>(el: T) -> T {
    el.rounded_tl(r_12()).rounded_tr(r_12())
}
/// Rounds only the left corners, for the first of several pieces side by side.
pub(crate) fn round_left<E: Styled>(el: E, radius: Pixels) -> E {
    el.rounded_tl(radius).rounded_bl(radius)
}
/// Rounds only the right corners, for the last of several pieces side by side.
pub(crate) fn round_right<E: Styled>(el: E, radius: Pixels) -> E {
    el.rounded_tr(radius).rounded_br(radius)
}

/// Selected items in navigation-style lists (sidebar, recycle bin rows, settings pages): a
/// neutral wash strong enough to read at a glance on its own.
pub(crate) fn selection() -> Rgba {
    alpha(
        p().ink,
        if is_dark() {
            if DARK_SHADE.load(Ordering::Relaxed) == DarkShade::Dark as u32 {
                DARK_SELECTION
            } else {
                SHADE_SELECTION
            }
        } else {
            0.10
        },
    )
}

/// Selected rows in the file list and keyboard-driven pickers: the accent wash while the list
/// has keyboard focus (like Files and File Explorer), a neutral one once focus moves elsewhere,
/// so the active pane stands out in split view.
pub(crate) fn list_selection(focused: bool) -> Rgba {
    if focused {
        signal_wash()
    } else {
        wash_strong()
    }
}

/// Settings cards: on the paper, slightly lighter (like Windows 11 Settings cards). Border uses `line()`.
/// The page a text, Markdown or document preview sits on in the preview pane: a card with a hairline
/// edge, so it reads as a sheet rather than a hole in the pane.
pub(crate) fn preview_sheet<E: gpui::Styled>(element: E) -> E {
    element
        .rounded(r_8())
        .border_1()
        .border_color(line())
        .bg(card())
}

pub(crate) fn card() -> Rgba {
    if is_dark() {
        alpha(hex(0xffffff), 0.045)
    } else {
        alpha(hex(0xffffff), 0.8)
    }
}
/// A tile lying right on the paper, with no outline of its own. A light card is as white as light
/// paper, so there it gets the soft fill of a button.
pub(crate) fn tile() -> Rgba {
    if is_dark() { card() } else { wash() }
}
/// Paper: file list, preview.
pub(crate) fn surface() -> Rgba {
    paper_tint().unwrap_or_else(|| p().surface)
}
/// Overlays: menus, tooltips, dialogs.
pub(crate) fn overlay() -> Rgba {
    p().overlay
}
/// The tint of a glass popup. In the dark theme it is darker than a solid menu, so text keeps its
/// contrast with a white window behind.
pub(crate) fn popup_glass() -> Rgba {
    if is_dark() {
        alpha(mix(p().overlay, hex(0x000000), 0.15), 0.72)
    } else {
        alpha(p().overlay, 0.76)
    }
}
/// Dialog backdrop.
pub(crate) fn veil() -> Rgba {
    alpha(p().veil, 0.32)
}
/// Lighter backdrop for transient overlays (Ctrl+T): dims the window enough to focus the panel
/// without hiding where you are.
pub(crate) fn scrim() -> Rgba {
    alpha(p().veil, 0.20)
}
/// Quick Look backdrop: darker than the dialog veil, so the window recedes and the media in front
/// reads like a photo viewer.
pub(crate) fn scrim_strong() -> Rgba {
    alpha(p().veil, if is_dark() { 0.55 } else { 0.40 })
}
/// Black over a picture, under white text or a white icon. The same in every theme.
pub(crate) fn picture_shade(strength: f32) -> Rgba {
    alpha(gpui::rgb(0x000000), strength)
}
/// Quick Look's stage behind images and PDF pages: the frame color, a step below the card, so
/// media edges stay visible without a border.
pub(crate) fn stage() -> Rgba {
    p().ground
}
/// The two squares of the checkerboard behind a see-through picture that would be lost on
/// [`stage`]: far enough from it, and from black and white.
pub(crate) fn checker() -> (Rgba, Rgba) {
    (mix(stage(), text(), 0.5), mix(stage(), text(), 0.56))
}
pub(crate) fn clear() -> Rgba {
    alpha(p().ink, 0.)
}

// --- Semantic: text ---

pub(crate) fn text() -> Rgba {
    p().ink
}
/// Secondary (>= 7:1): dates, types, sizes.
pub(crate) fn text_muted() -> Rgba {
    alpha(p().ink, p().a_muted)
}
/// Tertiary (>= 4.5:1): column headers, section labels, shortcut hints.
pub(crate) fn text_subtle() -> Rgba {
    alpha(p().ink, p().a_subtle)
}
/// Tertiary text on floating surfaces (Quick Look's details line and key hints): the dark
/// overlay is lighter than the paper, so the subtle ink is lifted a little to keep 4.5:1.
pub(crate) fn text_subtle_raised() -> Rgba {
    alpha(p().ink, subtle_raised(p()))
}
const fn subtle_raised(p: &Palette) -> f32 {
    p.a_subtle + RAISED_LIFT
}
/// Extra ink for subtle text on overlays.
const RAISED_LIFT: f32 = 0.05;
pub(crate) fn text_disabled() -> Rgba {
    alpha(p().ink, p().a_disabled)
}
pub(crate) fn placeholder() -> Hsla {
    Hsla::from(text_subtle())
}

// --- Semantic: lines and fills ---

pub(crate) fn line() -> Rgba {
    alpha(p().ink, p().a_line)
}
pub(crate) fn line_strong() -> Rgba {
    alpha(p().ink, p().a_line_strong)
}
/// Hover, input background.
pub(crate) fn wash() -> Rgba {
    alpha(p().ink, p().a_wash)
}
/// Pressed, active toggles, unfocused selection.
pub(crate) fn wash_strong() -> Rgba {
    alpha(p().ink, p().a_wash_strong)
}

/// The faint red disc behind a tab's close button under the pointer. See-through, so it takes on
/// the tab's own color in every theme.
pub(crate) const TAB_CLOSE_DISC: Rgba = alpha(hex(0xd64a4c), 0.2);
/// The red X on [`TAB_CLOSE_DISC`].
pub(crate) fn on_tab_close() -> Rgba {
    hex(if is_dark() { 0xf07f80 } else { 0xa3262a })
}

// --- Semantic: signal ---

/// Accent (Gho orange by default): selection, focus, primary buttons, progress.
pub(crate) fn signal() -> Rgba {
    accent(0).unwrap_or_else(|| p().signal)
}
/// Selected row.
pub(crate) fn signal_wash() -> Rgba {
    let value = ACCENT_WASH[usize::from(is_dark())].load(Ordering::Relaxed);
    let strength = if value == NO_ACCENT {
        p().a_signal_wash
    } else {
        f32::from_bits(value)
    };
    alpha(signal(), strength)
}
/// Keyboard cursor and focus rings.
pub(crate) fn signal_line() -> Rgba {
    alpha(signal(), 0.55)
}
/// Text selection.
pub(crate) fn text_selection() -> Rgba {
    alpha(signal(), 0.28)
}
/// Text on the signal color.
pub(crate) fn on_signal() -> Rgba {
    accent(1).unwrap_or_else(|| p().on_signal)
}
/// Only for destructive actions and errors, always paired with an icon.
pub(crate) fn danger() -> Rgba {
    p().danger
}
/// Error InfoBar fill; text on it stays `text()` (>= 10:1), only the icon uses `danger()`.
pub(crate) fn danger_surface() -> Rgba {
    p().danger_surface
}
/// Cloud file available on this device (status icon, always paired with an icon).
pub(crate) fn synced() -> Rgba {
    p().synced
}
// Folder compare badge for an item only one side has; always a text label, never color alone.
pub(crate) fn diff_unique() -> Rgba {
    p().diff_unique
}
/// Folder compare badge for an item that differs between the sides (newer, older, different).
pub(crate) fn diff_changed() -> Rgba {
    p().diff_changed
}
/// `color` as an accent on [`paper`]: its own hue, lighter (or darker, in the light theme) until it
/// stands out there.
pub(crate) fn accent_from(color: Rgba) -> Rgba {
    let (ink, ground) = (text(), Rgba { a: 1., ..paper() });
    (0..20)
        .map(|step| mix(color, ink, step as f32 * 0.05))
        .find(|c| contrast(*c, ground) >= 4.5)
        .unwrap_or(ink)
}

/// What to draw in on a fill of `color`: black or white, whichever reads better.
pub(crate) fn on_color(color: Rgba) -> Rgba {
    let (black, white) = (hex(0x00_0000), hex(0xff_ffff));
    if contrast(black, color) >= contrast(white, color) { black } else { white }
}

/// Fill behind a folder compare badge, from its text color.
pub(crate) const fn diff_wash(color: Rgba) -> Rgba {
    alpha(color, 0.12)
}
/// Cloud file waiting for or in the middle of a transfer (status icon, paired with its tooltip).
pub(crate) fn syncing() -> Rgba {
    text_muted()
}

// --- Shadows ---

fn hairline(color: Rgba) -> BoxShadow {
    BoxShadow {
        color: color.into(),
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(1.),
        inset: false,
    }
}

/// A 1 px ring just inside the element, over its background (but under its children).
fn inner_hairline(color: Rgba) -> BoxShadow {
    BoxShadow {
        inset: true,
        ..hairline(color)
    }
}

/// Dark theme: the 1 px near-black outline around raised surfaces. Gray-on-gray layers need a
/// crisp dark edge to separate (WinUI does the same); the light theme doesn't.
fn dark_outline() -> BoxShadow {
    hairline(alpha(hex(0x000000), 0.6))
}

/// Dark theme: the light inner edge of floating surfaces (ink at this opacity), so menus and
/// popovers read as lit from above instead of blending into the paper.
const FLOAT_EDGE: f32 = 0.14;

fn drop_shadow(color: Rgba, y: f32, blur: f32) -> BoxShadow {
    BoxShadow {
        color: color.into(),
        offset: point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(0.),
        inset: false,
    }
}

/// Cards: a single hairline border.
pub(crate) fn elev_1() -> Vec<BoxShadow> {
    vec![hairline(line())]
}
/// The lines around raised paper ([`elev_2`]): the one just outside its edge and the one just
/// inside. The active tab carries them on around itself, so tab and paper are one sheet.
pub(crate) fn paper_edges() -> (Rgba, Option<Rgba>) {
    if is_dark() {
        (alpha(hex(0x000000), 0.6), Some(line()))
    } else {
        (line(), None)
    }
}

/// Raised paper (the list sheet, Home, Settings).
///
pub(crate) fn elev_2() -> Vec<BoxShadow> {
    let drop = drop_shadow(
        alpha(p().veil, if is_dark() { 0.35 } else { 0.10 }),
        8.,
        24.,
    );
    if is_dark() {
        vec![dark_outline(), drop, inner_hairline(line())]
    } else {
        vec![hairline(line()), drop]
    }
}
/// Floating surfaces: menus, popovers, tooltips, toasts, drag previews. They are always opaque
/// (`overlay()`), so the dark theme can use the outline plus a lit inner edge.
/// Tooltips: lighter than menus. No dark outline (on a small label it reads as a black ring), a
/// faint edge and a short, soft shadow, so the tip floats without weighing on what it explains.
pub(crate) fn elev_tooltip() -> Vec<BoxShadow> {
    let drop = drop_shadow(alpha(p().veil, if is_dark() { 0.22 } else { 0.08 }), 2., 8.);
    if is_dark() {
        vec![inner_hairline(alpha(p().ink, 0.08)), drop]
    } else {
        vec![hairline(line()), drop]
    }
}

pub(crate) fn elev_float() -> Vec<BoxShadow> {
    let drop = drop_shadow(
        alpha(p().veil, if is_dark() { 0.35 } else { 0.10 }),
        8.,
        24.,
    );
    if is_dark() {
        vec![
            dark_outline(),
            drop,
            inner_hairline(alpha(p().ink, FLOAT_EDGE)),
        ]
    } else {
        vec![hairline(line()), drop]
    }
}
/// Dialogs, Ctrl+T, Quick Look.
pub(crate) fn elev_3() -> Vec<BoxShadow> {
    let drop = drop_shadow(
        alpha(p().veil, if is_dark() { 0.5 } else { 0.22 }),
        24.,
        56.,
    );
    if is_dark() {
        vec![
            dark_outline(),
            drop,
            inner_hairline(alpha(p().ink, FLOAT_EDGE)),
        ]
    } else {
        vec![hairline(line()), drop]
    }
}

// --- Segmented controls (view switcher, search scope) ---

/// The groove the segments sit in. It is recessed (darker than its background) so the selected
/// segment reads as a raised pill; the dark theme darkens instead of lightening, because the
/// thumb there is the overlay gray.
pub(crate) fn segment_track() -> Rgba {
    if is_dark() {
        alpha(hex(0x000000), 0.22)
    } else {
        alpha(p().ink, 0.06)
    }
}
/// The selected segment: white in the light theme, the overlay gray in the dark one.
pub(crate) fn segment_thumb() -> Rgba {
    p().overlay
}
/// The selected segment's lift: a hairline and a 1 px soft shadow.
pub(crate) fn elev_thumb() -> Vec<BoxShadow> {
    vec![
        hairline(line()),
        drop_shadow(alpha(p().veil, if is_dark() { 0.3 } else { 0.08 }), 1., 2.),
    ]
}

// --- File icons ---

/// Line and soft fill of a colored place icon (known folders, OneDrive, drives) in the sidebar
/// and on Home, or `None` for icons drawn in the text color. Same rule as the file types: this
/// theme's fixed lightness and chroma with one hue per place, so no place shouts; devices are a
/// muted steel. The fill is the line color, translucent, so it follows the surface under it.
///
/// A color the user picked for the place ([`set_place_colors`]) comes first.
pub(crate) fn place_tint(icon: Icon) -> Option<(Rgba, Rgba)> {
    let picked = PLACE_COLORS
        .read()
        .iter()
        .find_map(|(place, tone)| (*place == icon).then_some(*tone));
    match picked {
        Some((hue, chroma)) => Some(tint_of(hue, chroma, p(), is_dark())),
        None => own_place_tint(icon),
    }
}

/// [`place_tint`] without the user's colors: what the place looks like out of the box.
pub(crate) fn own_place_tint(icon: Icon) -> Option<(Rgba, Rgba)> {
    place_tint_in(icon, p(), is_dark())
}

/// Hue and chroma of the places the user recolored.
static PLACE_COLORS: parking_lot::RwLock<Vec<(Icon, (f32, f32))>> =
    parking_lot::RwLock::new(Vec::new());

/// Sets the places' picked colors, as hue and share of this theme's chroma.
pub(crate) fn set_place_colors(colors: Vec<(Icon, (f32, f32))>) {
    if *PLACE_COLORS.read() != colors {
        *PLACE_COLORS.write() = colors;
        touch();
    }
}

fn tint_of(hue: f32, chroma: f32, palette: &Palette, dark: bool) -> (Rgba, Rgba) {
    let line = in_gamut(palette.kind_l, palette.kind_c * chroma, hue);
    (line, alpha(line, if dark { 0.24 } else { 0.18 }))
}

fn place_tint_in(icon: Icon, palette: &Palette, dark: bool) -> Option<(Rgba, Rgba)> {
    let (hue, chroma) = match icon {
        Icon::KfHome => (50., 1.),
        Icon::KfUser => (295., 1.),
        Icon::KfDesktop => (215., 1.),
        Icon::KfDownload => (145., 1.),
        Icon::KfDocuments => (260., 1.),
        Icon::KfPictures => (325., 1.),
        Icon::KfMusic => (180., 1.),
        Icon::KfVideos => (10., 1.),
        Icon::Cloud => (235., 1.),
        Icon::Drive | Icon::NetDrive | Icon::Terminal => (250., 0.4),
        _ => return None,
    };
    Some(tint_of(hue, chroma, palette, dark))
}

/// A folder's own color in the sidebar, at this theme's fixed lightness like the places' icons.
pub(crate) fn look_color(hue: f32, chroma: f32) -> Rgba {
    in_gamut(p().kind_l, p().kind_c * chroma, hue)
}

/// The color of a file type's tile in the search panel: one hue per type at this theme's fixed
/// lightness and chroma, the same hue as that type's place in the sidebar where it has one.
pub(crate) fn search_type_color(kind: arke_core::index_query::TypeFilter) -> Rgba {
    use arke_core::index_query::TypeFilter as T;
    let hue = match kind {
        T::Folder => 75.,
        T::Document => 260.,
        T::Image => 325.,
        T::Audio => 180.,
        T::Video => 10.,
        T::Archive => 45.,
        T::Code => 295.,
        T::Executable => 145.,
    };
    in_gamut(p().kind_l, p().kind_c, hue)
}

/// Colors for the storage breakdown in Properties.
pub(crate) fn category_color(category: Category) -> Rgba {
    let hue = |h: f32| oklch(LIGHT.kind_l, LIGHT.kind_c, h);
    match category {
        Category::Code => hue(280.),
        Category::Video => hue(355.),
        Category::Images => hue(315.),
        Category::Documents => hue(250.),
        Category::Audio => hex(0xa44b8e),
        Category::Archives => hex(0x008d85),
        Category::Other => text_subtle(),
    }
}

/// Code colors in the preview: same lightness and chroma as file types, different hues; comments use subtle text.
pub(crate) fn code_color(token: arke_core::highlight::Token) -> Rgba {
    use arke_core::highlight::Token;
    let hue = |h: f32| oklch(p().kind_l, p().kind_c, h);
    match token {
        Token::Keyword => hue(300.),
        Token::String => hue(145.),
        Token::Number => hue(60.),
        Token::Comment => text_subtle(),
    }
}

/// OKLCH to sRGB (`h` in degrees).
fn oklch(l: f32, c: f32, h: f32) -> Rgba {
    let lin = oklch_linear(l, c, h);
    let gamma = |x: f32| {
        let x = x.clamp(0., 1.);
        if x <= 0.003_130_8 {
            12.92 * x
        } else {
            1.055 * x.powf(1. / 2.4) - 0.055
        }
    };
    Rgba {
        r: gamma(lin[0]),
        g: gamma(lin[1]),
        b: gamma(lin[2]),
        a: 1.,
    }
}

/// OKLCH to linear sRGB, unclamped; values outside 0-1 are out of the display gamut.
fn oklch_linear(l: f32, c: f32, h: f32) -> [f32; 3] {
    let (sin, cos) = h.to_radians().sin_cos();
    let (a, b) = (c * cos, c * sin);
    let l_ = l + 0.396_337_78 * a + 0.215_803_76 * b;
    let m_ = l - 0.105_561_346 * a - 0.063_854_17 * b;
    let s_ = l - 0.089_484_18 * a - 1.291_485_5 * b;
    let (l3, m3, s3) = (l_.powi(3), m_.powi(3), s_.powi(3));
    [
        4.076_741_7 * l3 - 3.307_711_6 * m3 + 0.230_969_94 * s3,
        -1.268_438 * l3 + 2.609_757_4 * m3 - 0.341_319_38 * s3,
        -0.004_196_086_3 * l3 - 0.703_418_6 * m3 + 1.707_614_7 * s3,
    ]
}

/// Displayable color at this lightness and hue with chroma at most `c`. Reduces chroma when out of gamut so the hue does not shift.
fn in_gamut(l: f32, c: f32, h: f32) -> Rgba {
    let mut chroma = c;
    for _ in 0..40 {
        let lin = oklch_linear(l, chroma, h);
        if lin.iter().all(|v| (-0.0005..=1.0005).contains(v)) {
            break;
        }
        chroma *= 0.92;
    }
    oklch(l, chroma, h)
}

/// sRGB to OKLCH (lightness, chroma, hue in degrees).
fn to_oklch(color: Rgba) -> (f32, f32, f32) {
    let lin = |v: f32| {
        if v <= 0.040_45 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let (r, g, b) = (lin(color.r), lin(color.g), lin(color.b));
    let l_ = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m_ = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s_ = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    let l = 0.210_454_26 * l_ + 0.793_617_8 * m_ - 0.004_072_047 * s_;
    let a = 1.977_998_5 * l_ - 2.428_592_2 * m_ + 0.450_593_7 * s_;
    let b = 0.025_904_037 * l_ + 0.782_771_77 * m_ - 0.808_675_77 * s_;
    (l, a.hypot(b), b.atan2(a).to_degrees().rem_euclid(360.))
}

/// The face of a button beside the main one: a soft fill that answers the pointer and the press.
pub(crate) fn soft_button<E: StatefulInteractiveElement + Styled>(el: E) -> E {
    el.bg(wash())
        .hover(|s| s.bg(wash_strong()))
        .active(|s| s.opacity(0.8))
}

/// The face of the main button, filled with `color`: the accent, or red for something that deletes.
pub(crate) fn solid_button<E: StatefulInteractiveElement + Styled>(el: E, color: Rgba) -> E {
    el.bg(color)
        .text_color(on_signal())
        .hover(|s| s.opacity(0.9))
        .active(|s| s.opacity(0.8))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_transparency_is_continuous_and_independent_of_tint() {
        for base in [LIGHT.ground, DARK.ground] {
            let tint = 0xff00_dabc;
            assert_eq!(frame_color(base, 0, tint), base);
            let mut last = 1.;
            for n in 1..=100 {
                let plain = frame_color(base, n, 0);
                let colored = frame_color(base, n, tint);
                assert_eq!(plain.a, colored.a);
                assert!((last - plain.a - 0.0085).abs() < 1e-4, "every step is the same");
                last = plain.a;
            }
            assert!((last - 0.15).abs() < 1e-5);
            assert_eq!(frame_color(base, 255, tint), frame_color(base, 100, tint));
        }
    }

    #[test]
    fn frame_text_reads_over_any_desktop_up_to_40_percent() {
        for (palette, worst) in [(&DARK, 1.), (&LIGHT, 0.)] {
            let desktop = Rgba { r: worst, g: worst, b: worst, a: 1. };
            for n in 0..=40 {
                let frame = frame_color(palette.ground, n, 0);
                let shown = mix(desktop, Rgba { a: 1., ..frame }, frame.a);
                assert!(contrast(palette.ink, shown) >= 4.5, "{n}%");
            }
        }
    }

    #[test]
    fn custom_theme_color_preserves_readability() {
        for rgb in [0, 0xffffff, 0xff0000, 0x00ff00, 0x0000ff] {
            let frame = custom_surface(hex(rgb), false);
            let paper = custom_surface(hex(rgb), true);
            assert!(luminance(frame) < luminance(paper));
            assert!(contrast(alpha(DARK.ink, DARK.a_subtle), paper) >= 4.5);
        }
    }

    /// Colored place icons read as graphics (3:1) on the sidebar and the paper in both themes,
    /// and no two places share a color.
    #[test]
    fn place_tints_read_in_both_themes() {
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
        ];
        for (dark, p) in [(false, &LIGHT), (true, &DARK_GRAY), (true, &DARK)] {
            let lines = places.map(|icon| {
                let (line, _) = place_tint_in(icon, p, dark).expect("tinted");
                for bg in [p.surface, p.ground] {
                    assert!(
                        contrast(line, bg) >= 3.0,
                        "{icon:?} dark={dark}: {:.2}",
                        contrast(line, bg)
                    );
                }
                pack(line)
            });
            let mut unique = lines.to_vec();
            unique.sort_unstable();
            unique.dedup();
            assert_eq!(unique.len(), lines.len(), "dark={dark}");
        }
        assert!(place_tint_in(Icon::Copy, &LIGHT, false).is_none());
    }

    /// Every text role meets its contrast target in both themes on both backgrounds.
    #[test]
    fn dark_preset_frames_match_their_settings_tiles() {
        for (shade, frame, paper) in [
            (DarkShade::DarkGray, 0x202020, 0x2c2c2c),
            (DarkShade::Dark, 0x0c0c0c, 0x171717),
        ] {
            let tile = mode_preview(Some(shade), false);
            assert_eq!(pack(tile.frame), frame);
            assert_eq!(pack(tile.paper), paper);
        }
    }

    /// The frame is the darkest layer, then the paper, then what floats above it, each step
    /// visible; and Dark is the darkest neutral theme.
    #[test]
    fn dark_themes_rise_from_frame_to_paper_to_overlay() {
        for p in &DARK_PALETTES {
            assert!(contrast(p.surface, p.ground) >= 1.08, "{:06x}", pack(p.surface));
            assert!(contrast(p.overlay, p.surface) >= 1.2, "{:06x}", pack(p.overlay));
        }
        assert!(contrast(DARK_GRAY.surface, DARK.surface) >= 1.25, "told apart at a glance");
    }

    /// Every tile shows the accent chosen for its mode, also those of shades not in use.
    #[test]
    fn theme_tiles_show_the_chosen_accent() {
        for shade in [None, Some(DarkShade::DarkGray), Some(DarkShade::Dark), Some(DarkShade::Pine)] {
            let value = ACCENT[usize::from(shade.is_some()) * 2].load(Ordering::Relaxed);
            if value != NO_ACCENT {
                assert_eq!(pack(mode_preview(shade, false).accent), value, "{shade:?}");
            }
        }
    }

    #[test]
    fn text_roles_meet_contrast_targets() {
        // Read the palettes directly instead of the global mode and accent, which other tests change concurrently.
        let shades = [
            (false, &LIGHT, 0.10),
            (true, &DARK_GRAY, SHADE_SELECTION),
            (true, &DARK, DARK_SELECTION),
            (true, &MIDNIGHT, SHADE_SELECTION),
            (true, &PINE, SHADE_SELECTION),
            (true, &PLUM, SHADE_SELECTION),
        ];
        for (dark, p, selection) in shades {
            for bg in [p.surface, p.ground] {
                assert!(
                    contrast(alpha(p.ink, p.a_muted), bg) >= 7.0,
                    "muted dark={dark} background={:06x}", pack(bg)
                );
                assert!(
                    contrast(alpha(p.ink, p.a_subtle), bg) >= 4.5,
                    "subtle dark={dark}"
                );
                assert!(contrast(p.signal, bg) >= 4.5, "signal dark={dark}");
            }
            // Selected rows: far above AAA (7:1) even with the dark theme's softer text.
            assert!(contrast(p.ink, mix(p.surface, p.signal, p.a_signal_wash)) >= 9.5);
            // The neutral selection is deliberately strong (it has to show on gray paper), which
            // costs a little contrast in the dark theme: still far above AAA's 7:1.
            assert!(
                contrast(p.ink, mix(p.surface, p.ink, selection)) >= 8.5,
                "selection dark={dark}: {:.2}",
                contrast(p.ink, mix(p.surface, p.ink, selection))
            );
            assert!(contrast(p.ink, mix(p.surface, p.ink, p.a_wash_strong)) >= 9.5);
            // Folder compare badges: their text on their own wash over the paper.
            for color in [p.diff_unique, p.diff_changed] {
                let washed = mix(p.surface, color, 0.12);
                assert!(
                    contrast(color, washed) >= 4.5,
                    "compare badge dark={dark}: {:.2}",
                    contrast(color, washed)
                );
            }
            // Error InfoBar: body text stays ink, and the danger icon still reads on the fill.
            assert!(
                contrast(p.ink, p.danger_surface) >= 10.0,
                "infobar text dark={dark}"
            );
            assert!(
                contrast(p.danger, p.danger_surface) >= 3.0,
                "infobar icon dark={dark}"
            );
            // Quick Look's stage (the frame color) is darker than the card around it, and the
            // hints and counters drawn on the card read.
            assert!(
                luminance(p.ground) < luminance(p.overlay),
                "stage dark={dark}"
            );
            assert!(
                contrast(alpha(p.ink, subtle_raised(p)), p.overlay) >= 4.5,
                "subtle on card dark={dark}"
            );
            // Floating surfaces sit above the paper they cover.
            assert!(
                luminance(p.overlay) >= luminance(p.surface),
                "overlay dark={dark}"
            );
        }
    }

    /// Any accent stays legible in both themes, and text on its wash still reaches 10:1.
    #[test]
    fn any_accent_is_legible_in_both_themes() {
        let mut colors: Vec<u32> = ACCENT_PRESETS.iter().map(|&(_, c)| c).collect();
        colors.extend((0..36).map(|i| accent_from_hue(i as f32 * 10.)));
        // Extremes: black, white, pure colors, very light, very dark.
        colors.extend([
            0x000000, 0xffffff, 0xff0000, 0x00ff00, 0x0000ff, 0xffff00, 0x00ffff, 0xff00ff,
            0xfff4c2, 0x10203a, 0x808080,
        ]);
        for rgb in colors {
            for palette in [&LIGHT, &DARK_GRAY, &DARK] {
                let (signal, on) = accent_for(hex(rgb), palette);
                for bg in [palette.surface, palette.ground] {
                    assert!(
                        contrast(signal, bg) >= ACCENT_CONTRAST,
                        "{rgb:06x} as signal color is too faint: {:.2}",
                        contrast(signal, bg)
                    );
                }
                assert!(
                    contrast(on, signal) >= 4.5,
                    "{rgb:06x} text on it is too faint: {:.2}",
                    contrast(on, signal)
                );
                let washed = mix(palette.surface, signal, wash_strength(signal, palette));
                assert!(
                    contrast(palette.ink, washed) >= 9.5,
                    "{rgb:06x} text on its wash is below 9.5:1: {:.2}",
                    contrast(palette.ink, washed)
                );
            }
        }
    }

    /// Selected rows stand out from the paper the same with any preset accent as with Gho orange.
    #[test]
    fn accent_washes_stand_out_alike() {
        for palette in [&LIGHT, &DARK_GRAY, &DARK] {
            let arke = contrast(
                mix(palette.surface, palette.signal, palette.a_signal_wash),
                palette.surface,
            );
            for &(name, rgb) in &ACCENT_PRESETS {
                let (signal, _) = accent_for(hex(rgb), palette);
                let washed = mix(palette.surface, signal, wash_strength(signal, palette));
                let ratio = contrast(washed, palette.surface);
                assert!(
                    (ratio - arke).abs() < 0.01,
                    "{name}: {ratio:.3} vs {arke:.3}"
                );
            }
        }
    }

    /// Text and signal colors stay legible on tinted frames.
    #[test]
    fn tinted_frames_keep_text_legible() {
        let mut tints: Vec<u32> = ACCENT_PRESETS.iter().map(|&(_, c)| c).collect();
        tints.extend((0..36).map(|i| accent_from_hue(i as f32 * 10.)));
        tints.extend([0x000000, 0xffffff, 0xff0000, 0xffff00, 0x0000ff]);
        for rgb in tints {
            for palette in [&LIGHT, &DARK_GRAY, &DARK] {
                let bg = tint_for(hex(rgb), palette);
                let paper = tint_like(hex(rgb), palette.surface, PAPER_TINT_CHROMA);
                let ink = |a: f32| alpha(palette.ink, a);
                for under in [bg, paper] {
                    assert!(
                        contrast(ink(palette.a_muted), under) >= 7.0,
                        "{rgb:06x} muted {:.2}",
                        contrast(ink(palette.a_muted), under)
                    );
                    assert!(
                        contrast(ink(palette.a_subtle), under) >= 4.5,
                        "{rgb:06x} subtle {:.2}",
                        contrast(ink(palette.a_subtle), under)
                    );
                }
                // Default accent and every swatch, on the tinted frame.
                let accents = std::iter::once(palette.signal).chain(
                    ACCENT_PRESETS
                        .iter()
                        .map(|&(_, c)| accent_for(hex(c), palette).0),
                );
                for signal in accents {
                    assert!(
                        contrast(signal, bg) >= 4.3,
                        "{rgb:06x} signal color {:06x} on it: {:.2}",
                        pack(signal),
                        contrast(signal, bg)
                    );
                }
            }
        }
    }

    #[test]
    fn storage_categories_have_distinct_colors() {
        let colors = Category::ALL.map(|category| pack(category_color(category)));
        for (i, color) in colors.iter().enumerate() {
            assert!(!colors[..i].contains(color), "{:?}", Category::ALL[i]);
        }
    }

    /// Colors that already pass are untouched; others only change lightness, never hue.
    #[test]
    fn accents_keep_their_hue() {
        // Windows blue is just under 4.5 in the light theme, so it only darkens slightly.
        let (light, on) = accent_for(hex(0x0078d4), &LIGHT);
        assert_eq!(pack(on), 0xffffff);
        let (_, _, hue) = to_oklch(hex(0x0078d4));
        let (_, _, h_light) = to_oklch(light);
        assert!((h_light - hue).abs() < 2., "{h_light} vs {hue}");
        // Dark theme: same hue, light enough to read on the dark paper.
        let (dark, _) = accent_for(hex(0x0078d4), &DARK_GRAY);
        let (_, _, h_dark) = to_oklch(dark);
        assert!((h_dark - hue).abs() < 2., "{h_dark} vs {hue}");
        assert!(contrast(dark, DARK_GRAY.surface) >= ACCENT_CONTRAST);
        // A dark enough color stays unchanged in the light theme.
        let (same, _) = accent_for(hex(0x8e4ec6), &LIGHT);
        assert_eq!(pack(same), 0x8e4ec6);
    }

    #[test]
    fn oklch_round_trips() {
        for rgb in [
            0xc2410c_u32,
            0xfb923c,
            0x0078d4,
            0x2e8b3a,
            0x808080,
            0xffffff,
        ] {
            let (l, c, h) = to_oklch(hex(rgb));
            assert_eq!(pack(oklch(l, c, h)), rgb, "{rgb:06x}");
        }
    }

    #[test]
    fn oklch_matches_reference() {
        // oklch(0.628 0.2577 29.23) is pure sRGB red.
        let red = oklch(0.627_955, 0.257_683, 29.233_885);
        assert!((red.r - 1.).abs() < 0.01 && red.g < 0.01 && red.b < 0.01);
    }
}

/// The "Dev version" badge, the same in every theme so it is never mistaken for part of one.
pub(crate) fn dev_badge_fill() -> Rgba {
    gpui::rgba(0xf6c744d9)
}

pub(crate) fn dev_badge_text() -> Rgba {
    gpui::rgb(0x241b06)
}
