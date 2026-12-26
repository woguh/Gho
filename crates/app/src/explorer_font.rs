//! Font previews: a font's letters and a sample sentence, drawn straight from the file.
//!
//! The font is never installed or handed to Windows or to GPUI's own fonts (one with the same name
//! as Gho's interface font would take its place). HarfBuzz's port to Rust, which already draws the
//! text in SVGs, places the letters; their outlines become an SVG and GPUI's renderer turns that
//! into pictures. The pictures are masks, painted in the theme's text color when they are drawn.

use std::cell::RefCell;
use std::fmt::Write as _;
use std::sync::Arc;

use gpui::{
    AnyElement, App, DevicePixels, ObjectFit, RenderImage, SharedString, SvgSize, div, img,
    prelude::*,
};
use rustybuzz::ttf_parser::{GlyphId, OutlineBuilder, name_id};

use super::PreviewData;
use crate::theme;

/// The largest font read (Chinese, Japanese and Korean collections reach about 40 MB).
pub(super) const MAX_SOURCE: u64 = 96 << 20;
/// Pictures have twice the pixels, for screens with scaling.
const DETAIL: f32 = 2.;
/// The outlines of one line may take this much text; more is not a line of letters.
const MAX_OUTLINE: usize = 4 << 20;
/// Symbols shown for a font without the Latin alphabet, in lines of so many.
const SYMBOLS: usize = 60;
const SYMBOL_LINE: usize = 6;

const LETTERS: [&str; 6] = [
    "ABCDEFGHIJKLM",
    "NOPQRSTUVWXYZ",
    "abcdefghijklm",
    "nopqrstuvwxyz",
    "0123456789",
    "&@!?#%()*",
];
/// The sentence, in parts that go under each other where there is little room.
const SENTENCE: [&str; 2] = ["The quick brown fox", "jumps over the lazy dog"];
const SIZES: [f32; 4] = [16., 22., 30., 44.];
/// A line for each other script a font may have.
const SCRIPTS: &str = include_str!("../assets/font-samples.txt");

/// Lines that go side by side while there is room.
struct Block {
    lines: usize,
    /// Between them, at 100%: a word space of their size.
    gap: f32,
    /// Only in Quick Look.
    large: bool,
}

/// A line of the font, `width` by `height` at 100%.
struct Line {
    width: f32,
    height: f32,
    mask: Arc<RenderImage>,
}

#[derive(Default)]
struct Painted {
    color: Option<[u8; 3]>,
    images: Vec<Arc<RenderImage>>,
    /// In an earlier theme's color, still to be dropped from the graphics card.
    old: Vec<Arc<RenderImage>>,
}

pub(crate) struct FontSample {
    pub(crate) family: SharedString,
    pub(crate) style: String,
    pub(crate) version: Option<String>,
    pub(crate) glyphs: usize,
    /// Every line, in the order of `blocks`.
    lines: Vec<Line>,
    blocks: Vec<Block>,
    painted: RefCell<Painted>,
}

/// SVG path data, collected at a place on the line. Fonts count upwards, SVGs downwards.
struct Pen {
    path: String,
    x: f32,
    y: f32,
    low: (f32, f32),
    high: (f32, f32),
}

impl Pen {
    const fn new() -> Self {
        Self {
            path: String::new(),
            x: 0.,
            y: 0.,
            low: (f32::MAX, f32::MAX),
            high: (f32::MIN, f32::MIN),
        }
    }

    fn put(&mut self, command: char, points: &[(f32, f32)]) {
        self.path.push(command);
        for &(x, y) in points {
            let (x, y) = (self.x + x, -(self.y + y));
            self.low = (self.low.0.min(x), self.low.1.min(y));
            self.high = (self.high.0.max(x), self.high.1.max(y));
            let _ = write!(self.path, "{x} {y} ");
        }
    }
}

impl OutlineBuilder for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.put('M', &[(x, y)]);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.put('L', &[(x, y)]);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.put('Q', &[(x1, y1), (x, y)]);
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.put('C', &[(x1, y1), (x2, y2), (x, y)]);
    }
    fn close(&mut self) {
        self.path.push('Z');
    }
}

struct Maker<'a> {
    face: rustybuzz::Face<'a>,
    svg: &'a gpui::SvgRenderer,
}

impl Maker<'_> {
    fn has(&self, text: &str) -> bool {
        text.chars()
            .filter(|c| !c.is_whitespace())
            .all(|c| self.face.glyph_index(c).is_some_and(|g| g.0 != 0))
    }

    fn text(&self, text: &str, size: f32) -> Option<Line> {
        let mut buffer = rustybuzz::UnicodeBuffer::new();
        buffer.push_str(text);
        buffer.guess_segment_properties();
        let shaped = rustybuzz::shape(&self.face, &[], buffer);
        let mut pen = Pen::new();
        let mut at = (0., 0.);
        for (glyph, place) in shaped.glyph_infos().iter().zip(shaped.glyph_positions()) {
            pen.x = at.0 + place.x_offset as f32;
            pen.y = at.1 + place.y_offset as f32;
            let id = GlyphId(u16::try_from(glyph.glyph_id).ok()?);
            self.face.outline_glyph(id, &mut pen);
            at.0 += place.x_advance as f32;
            at.1 += place.y_advance as f32;
        }
        self.draw(&pen, size)
    }

    /// Glyphs side by side, each in the middle of a cell of its own.
    fn symbols(&self, glyphs: &[GlyphId], size: f32) -> Option<Line> {
        let cell = (self.face.units_per_em() as f32) * 1.6;
        let mut pen = Pen::new();
        for (ix, &glyph) in glyphs.iter().enumerate() {
            let Some(bounds) = self.face.glyph_bounding_box(glyph) else {
                continue;
            };
            let middle = (f32::from(bounds.x_min) + f32::from(bounds.x_max)) / 2.;
            pen.x = cell.mul_add(ix as f32 + 0.5, -middle);
            self.face.outline_glyph(glyph, &mut pen);
        }
        if pen.path.is_empty() {
            return None;
        }
        // Every line as wide, so the cells line up.
        pen.low.0 = pen.low.0.min(0.);
        pen.high.0 = pen.high.0.max(cell * SYMBOL_LINE as f32);
        self.draw(&pen, size)
    }

    /// `size`: pixels to the em.
    fn draw(&self, pen: &Pen, size: f32) -> Option<Line> {
        if pen.path.is_empty() || pen.path.len() > MAX_OUTLINE {
            return None;
        }
        let em = (self.face.units_per_em() as f32).max(1.);
        // Lines keep the font's own height, unless letters reach out of it. A broken font may put
        // them anywhere: past two ems they are cut off.
        let top = pen
            .low
            .1
            .min(-f32::from(self.face.ascender()))
            .max(-2. * em);
        let bottom = pen
            .high
            .1
            .max(-f32::from(self.face.descender()))
            .min(2. * em);
        let left = pen.low.0.max(-2. * em);
        let right = pen.high.0.min(60. * em);
        let scale = size / em;
        let (width, height) = ((right - left) * scale, (bottom - top) * scale);
        if !(width > 0. && height > 0.) {
            return None;
        }
        let pixels = |side: f32| (side * DETAIL).ceil().max(1.) as i32;
        let (wide, high) = (pixels(width), pixels(height));
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="{wide}" height="{high}" viewBox="{left} {top} {} {}" preserveAspectRatio="none"><path fill="#fff" d="{}"/></svg>"##,
            right - left,
            bottom - top,
            pen.path,
        );
        let parsed = self.svg.parse_svg(svg.as_bytes()).ok()?;
        let exact = gpui::size(DevicePixels(wide), DevicePixels(high));
        let mask = self
            .svg
            .render_parsed(&parsed, SvgSize::ExactSize(exact))
            .ok()?;
        Some(Line {
            width,
            height,
            mask,
        })
    }

    /// The first glyphs that stand for a character and have a shape.
    fn first_symbols(&self) -> Vec<GlyphId> {
        let mut found = Vec::new();
        let Some(cmap) = self.face.tables().cmap else {
            return found;
        };
        for table in cmap.subtables {
            table.codepoints(|code| {
                if found.len() < SYMBOLS
                    && let Some(glyph) = table.glyph_index(code)
                    && !found.contains(&glyph)
                    && self.face.glyph_bounding_box(glyph).is_some()
                {
                    found.push(glyph);
                }
            });
            if !found.is_empty() {
                break;
            }
        }
        found
    }

    fn name(&self, ids: [u16; 2]) -> Option<String> {
        ids.into_iter().find_map(|id| {
            let names = || {
                self.face
                    .names()
                    .into_iter()
                    .filter(|n| n.name_id == id && n.is_unicode())
            };
            // US English first; a font may only have a name in its own language.
            names()
                .find(|n| n.language_id == 0x409)
                .or_else(|| names().next())
                .and_then(|n| n.to_string())
                .map(|n| n.trim().to_owned())
                .filter(|n| !n.is_empty())
        })
    }
}

/// Reads a TrueType or OpenType font (the first of a collection). `None`: not one, or without
/// outlines (color emoji), or compressed for the web.
fn read(bytes: &[u8], svg: &gpui::SvgRenderer, file: &str) -> Option<FontSample> {
    let maker = Maker {
        face: rustybuzz::Face::from_slice(bytes, 0)?,
        svg,
    };
    let mut lines = Vec::new();
    let mut blocks = Vec::new();
    let mut add = |made: Vec<Option<Line>>, gap: f32, large: bool| {
        let before = lines.len();
        lines.extend(made.into_iter().flatten());
        if lines.len() > before {
            blocks.push(Block {
                lines: lines.len() - before,
                gap,
                large,
            });
        }
    };
    if maker.has("AaBbegnz") {
        add(vec![maker.text("Aa", 96.)], 0., false);
        for pair in LETTERS.chunks(2) {
            add(
                pair.iter().map(|text| maker.text(text, 30.)).collect(),
                10.,
                false,
            );
        }
        for size in SIZES {
            add(
                SENTENCE.iter().map(|text| maker.text(text, size)).collect(),
                size * 0.24,
                size > 24.,
            );
        }
    }
    for text in SCRIPTS.lines() {
        if maker.has(text) {
            add(vec![maker.text(text, 28.)], 0., false);
        }
    }
    if lines.is_empty() {
        for row in maker.first_symbols().chunks(SYMBOL_LINE) {
            lines.extend(maker.symbols(row, 34.));
        }
        blocks.push(Block {
            lines: lines.len(),
            gap: 0.,
            large: false,
        });
    }
    if lines.is_empty() {
        return None;
    }
    Some(FontSample {
        family: maker
            .name([name_id::TYPOGRAPHIC_FAMILY, name_id::FAMILY])
            // Fonts taken out of a PDF or an app often have no name of their own.
            .unwrap_or_else(|| file.to_owned())
            .into(),
        style: maker
            .name([name_id::TYPOGRAPHIC_SUBFAMILY, name_id::SUBFAMILY])
            .unwrap_or_default(),
        version: maker.name([name_id::VERSION, name_id::VERSION]).map(|v| {
            // "Version 4.001;git-…": what follows is for the font's makers.
            let v = v.split(';').next().unwrap_or_default().trim();
            v.strip_prefix("Version ").unwrap_or(v).to_owned()
        }),
        glyphs: usize::from(maker.face.number_of_glyphs()),
        lines,
        blocks,
        painted: RefCell::default(),
    })
}

/// On a background thread.
pub(super) fn load(
    fs: &dyn arke_core::Fs,
    svg: &gpui::SvgRenderer,
    path: &std::path::Path,
    size: u64,
) -> PreviewData {
    if size == 0 || size > MAX_SOURCE {
        return PreviewData::Nothing;
    }
    let Ok(bytes) = fs.read(path, MAX_SOURCE) else {
        return PreviewData::Nothing;
    };
    let file = path.file_stem().unwrap_or_default().to_string_lossy();
    // The file is anyone's, and the libraries index a lot: a broken font is no preview, not a
    // preview thread less.
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| read(&bytes, svg, &file)))
        .ok()
        .flatten()
        .map_or(PreviewData::Nothing, |sample| {
            PreviewData::Font(Box::new(sample))
        })
}

/// `mask` in `color` (both blue, green, red).
fn paint(mask: &RenderImage, color: [u8; 3]) -> Option<Arc<RenderImage>> {
    let size = mask.size(0);
    let mut pixels = mask.as_bytes(0)?.to_vec();
    for pixel in pixels.chunks_exact_mut(4) {
        pixel[..3].copy_from_slice(&color);
    }
    let (width, height) = (
        u32::try_from(size.width.0).ok()?,
        u32::try_from(size.height.0).ok()?,
    );
    let buffer = image::RgbaImage::from_raw(width, height, pixels)?;
    Some(Arc::new(RenderImage::new([image::Frame::new(buffer)])))
}

impl FontSample {
    /// The lines in the theme's text color; made again only when that changes.
    fn images(&self) -> Vec<Arc<RenderImage>> {
        let text = theme::text();
        let color = [text.b, text.g, text.r].map(|c| (c * 255.).round() as u8);
        let mut painted = self.painted.borrow_mut();
        if painted.color != Some(color) {
            let old = std::mem::take(&mut painted.images);
            painted.old.extend(old);
            painted.images = self
                .lines
                .iter()
                .map(|line| paint(&line.mask, color).unwrap_or_else(|| Arc::clone(&line.mask)))
                .collect();
            painted.color = Some(color);
        }
        painted.images.clone()
    }

    /// Gives the graphics card its memory back.
    pub(super) fn release(self: &Arc<Self>, cx: &mut App) {
        let painted = self.painted.take();
        for image in painted.images.into_iter().chain(painted.old) {
            crate::media::drop_image_later(image, cx);
        }
    }

    /// Its name, style and size, over the letters. `zoom`: in Quick Look, how large.
    pub(super) fn render(&self, zoom: Option<f32>, scroll: &gpui::ScrollHandle) -> AnyElement {
        let scale = zoom.unwrap_or(1.);
        let images = self.images();
        let mut from = 0;
        let mut rows = Vec::new();
        for block in &self.blocks {
            let range = from..from + block.lines;
            from += block.lines;
            if block.large && zoom.is_none() {
                continue;
            }
            rows.push(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_end()
                    .gap_x(theme::scaled_px(block.gap * scale))
                    .gap_y(theme::s_4())
                    .children(range.filter_map(|ix| {
                        let line = self.lines.get(ix)?;
                        let mut picture = img(Arc::clone(images.get(ix)?))
                            .w(theme::scaled_px(line.width * scale))
                            .max_w_full()
                            .object_fit(ObjectFit::Contain);
                        picture.style().aspect_ratio = Some(line.width / line.height);
                        Some(picture)
                    })),
            );
        }
        let about = [
            Some(self.style.clone()).filter(|s| !s.is_empty()),
            Some(tn!("preview.glyphs_n", self.glyphs).into_owned()),
        ];
        let about = about.into_iter().flatten().collect::<Vec<_>>().join(" · ");
        div()
            .id("preview-font")
            .debug_selector(|| "preview-font".to_owned())
            .size_full()
            .overflow_y_scroll()
            .track_scroll(scroll)
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(theme::s_16())
                    .map(|d| {
                        if zoom.is_some() {
                            d.px(theme::scaled_px(64.)).py(theme::s_32())
                        } else {
                            d.p(theme::s_12())
                        }
                    })
                    .child(
                        div()
                            .child(
                                div()
                                    .font_weight(theme::FW_STRONG)
                                    .text_size(theme::fs_15())
                                    .child(self.family.clone()),
                            )
                            .child(
                                div()
                                    .text_size(theme::fs_12())
                                    .text_color(theme::text_muted())
                                    .child(about),
                            ),
                    )
                    .children(rows),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(bytes: &[u8]) -> Option<FontSample> {
        read(
            bytes,
            &gpui::SvgRenderer::new(Arc::new(crate::assets::Assets)),
            "Taken from a PDF",
        )
    }

    const INTER: &[u8] = include_bytes!("../assets/fonts/Inter-SemiBold.otf");

    #[test]
    fn a_font_shows_its_name_and_letters() {
        let font = sample(INTER).unwrap();
        assert!(font.family.starts_with("Inter"), "{}", font.family);
        assert!(font.glyphs > 100);
        assert_eq!(
            font.lines.len(),
            font.blocks.iter().map(|b| b.lines).sum::<usize>()
        );
        assert_eq!(font.blocks[0].lines, 1);
        for line in &font.lines {
            let inked = line
                .mask
                .as_bytes(0)
                .unwrap()
                .chunks_exact(4)
                .filter(|p| p[3] > 0)
                .count();
            assert!(inked > 50, "an empty line");
        }
        // Other tests change the theme meanwhile, and a new text color paints it again.
        let kept = (0..50).any(|_| font.images()[0].id == font.images()[0].id);
        assert!(kept, "painted once");
    }

    #[test]
    fn broken_fonts_are_no_preview() {
        let fs = arke_core::fake::FakeFs::new();
        let path = std::path::Path::new(r"C:\f\x.ttf");
        let svg = gpui::SvgRenderer::new(Arc::new(crate::assets::Assets));
        let mut noisy = INTER.to_vec();
        for (ix, byte) in noisy.iter_mut().enumerate().skip(200) {
            if ix % 97 == 0 {
                *byte = byte.wrapping_add(113);
            }
        }
        for bytes in [b"not a font".to_vec(), INTER[..4000].to_vec(), noisy] {
            fs.insert_dir(
                r"C:\f",
                vec![arke_core::Entry::new(
                    "x.ttf",
                    arke_core::EntryKind::File,
                    9,
                    None,
                    0,
                )],
            );
            fs.set_content(path, bytes);
            // Any answer will do, as long as there is one.
            let _ = load(&*fs, &svg, path, 9);
        }
    }
}
