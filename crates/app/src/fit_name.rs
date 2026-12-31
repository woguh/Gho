//! A name on one or two lines that is shortened in the middle, so its end stays visible:
//! `Gemini_Gene…538gn.png`. GPUI shortens in the middle on one line only.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    App, AvailableSpace, Bounds, Element, ElementId, Font, GlobalElementId, InspectorElementId,
    IntoElement, LayoutId, Pixels, SharedString, TextAlign, TextRun, Window, WrappedLine, px, size,
};
use unicode_segmentation::UnicodeSegmentation as _;

const DOTS: &str = "…";
const LINES: usize = 2;
/// Characters kept before the extension.
const TAIL: usize = 5;
/// The longest ending that counts as an extension, without its dot.
const EXTENSION_MAX: usize = 5;
/// Shortened names remembered; the grid asks for the same ones in every frame.
const REMEMBERED: usize = 2000;

type Key = (SharedString, Font, u32, u32, bool);

thread_local! {
    static SHORT: RefCell<HashMap<Key, SharedString>> = RefCell::default();
}

/// Where the part of `name` that always stays visible starts.
fn tail_start(name: &str) -> usize {
    let stem = match name.rfind('.') {
        Some(dot) if dot > 0 && (1..=EXTENSION_MAX).contains(&(name.len() - dot - 1)) => dot,
        _ => name.len(),
    };
    name[..stem].grapheme_indices(true).rev().take(TAIL).last().map_or(stem, |(at, _)| at)
}

/// The longest version of `name` that `fits`: whole, else its start, dots and its end; with no
/// room even for that, as much of its start as there is room for.
fn shorten(name: &str, mut fits: impl FnMut(&str) -> bool) -> String {
    if fits(name) {
        return name.to_owned();
    }
    let tail = tail_start(name);
    let mut longest = |limit: usize, end: &str| {
        let cuts: Vec<usize> =
            name[..limit].grapheme_indices(true).map(|(at, _)| at).filter(|&at| at > 0).collect();
        let short = |cut: usize| format!("{}{DOTS}{end}", name[..cut].trim_end());
        let count = cuts.partition_point(|&cut| fits(&short(cut)));
        (count > 0).then(|| short(cuts[count - 1]))
    };
    longest(tail, name[tail..].trim_start())
        .or_else(|| longest(name.len(), ""))
        .unwrap_or_else(|| DOTS.to_owned())
}

/// `name` with a line break before its extension when the line would break inside it (`pd`, `f`).
fn keep_extension(name: &str, fits: impl Fn(&str) -> bool) -> String {
    match name.rfind('.') {
        Some(dot)
            if dot > 0
                && !name.contains(|c: char| c.is_whitespace() || c == '-')
                && fits(&name[..=dot])
                && !fits(name) =>
        {
            format!("{}\n{}", &name[..dot], &name[dot..])
        }
        _ => name.to_owned(),
    }
}

/// `name` with every word that does not `fit` on a line cut at its end.
fn fit_words(name: &str, mut fits: impl FnMut(&str) -> bool) -> String {
    let mut words = name.split_whitespace().map(|word| {
        if fits(word) {
            return word.to_owned();
        }
        let ends: Vec<usize> = word.grapheme_indices(true).map(|(at, _)| at).skip(1).collect();
        let count = ends.partition_point(|&end| fits(&format!("{}{DOTS}", &word[..end])));
        format!("{}{DOTS}", &word[..count.checked_sub(1).map_or(0, |at| ends[at])])
    });
    let first = words.next().unwrap_or_default();
    words.fold(first, |line, word| line + " " + &word)
}

/// A name drawn by this module.
pub(crate) struct FitName {
    text: SharedString,
    /// Break between words only: a word too wide for a line is shortened by itself.
    words: bool,
    align: TextAlign,
}

impl FitName {
    pub(crate) fn left(self) -> Self {
        Self { align: TextAlign::Left, ..self }
    }
}

/// A file's name on up to two lines.
pub(crate) fn file(text: SharedString) -> FitName {
    FitName { text, words: false, align: TextAlign::Center }
}

/// A place's name on up to two lines, never broken inside a word.
pub(crate) fn place(text: SharedString) -> FitName {
    FitName { text, words: true, align: TextAlign::Center }
}

#[derive(Default)]
pub(crate) struct Shaped {
    lines: Vec<WrappedLine>,
    line_height: Pixels,
}

impl IntoElement for FitName {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for FitName {
    type RequestLayoutState = Rc<RefCell<Shaped>>;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        _: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line_height =
            window.pixel_snap(style.line_height.to_pixels(font_size.into(), window.rem_size()));
        let run = style.to_run(0);
        let (text, words) = (self.text.clone(), self.words);
        let state = Rc::new(RefCell::new(Shaped::default()));
        let shaped = Rc::clone(&state);
        let id = window.request_measured_layout(Default::default(), move |known, space, window, _| {
            let width = known.width.or(match space.width {
                AvailableSpace::Definite(width) => Some(width),
                _ => None,
            });
            let text = match width {
                Some(width) => fitted(&text, words, width, font_size, &run, window),
                None => text.clone(),
            };
            let lines = shape(text, font_size, &run, width, Some(LINES), window);
            let mut total = size(px(0.), px(0.));
            for line in &lines {
                let line = line.size(line_height);
                total.height += line.height;
                total.width = total.width.max(line.width).ceil();
            }
            *shaped.borrow_mut() = Shaped { lines, line_height };
            total
        });
        (id, state)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        _: &mut Window,
        _: &mut App,
    ) {
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        (): &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let shaped = state.borrow();
        let mut origin = bounds.origin;
        for line in &shaped.lines {
            let painted =
                line.paint(origin, shaped.line_height, self.align, Some(bounds), window, cx);
            if let Err(err) = painted {
                log::warn!("a name can't be drawn: {err}");
            }
            origin.y += line.size(shaped.line_height).height;
        }
    }
}

fn shape(
    text: SharedString,
    font_size: Pixels,
    run: &TextRun,
    width: Option<Pixels>,
    max_lines: Option<usize>,
    window: &Window,
) -> Vec<WrappedLine> {
    let run = TextRun { len: text.len(), ..run.clone() };
    window
        .text_system()
        .shape_text(text, font_size, &[run], width, max_lines)
        .map(|lines| lines.into_iter().collect())
        .unwrap_or_default()
}

/// What to draw of `text` on two lines of `width`.
fn fitted(
    text: &SharedString,
    words: bool,
    width: Pixels,
    font_size: Pixels,
    run: &TextRun,
    window: &Window,
) -> SharedString {
    let key = (
        text.clone(),
        run.font.clone(),
        f32::from(font_size).to_bits(),
        f32::from(width).to_bits(),
        words,
    );
    if let Some(known) = SHORT.with_borrow(|short| short.get(&key).cloned()) {
        return known;
    }
    let shaped = |text: &str, width: Option<Pixels>| {
        shape(SharedString::from(text.to_owned()), font_size, run, width, None, window)
    };
    let one_line = |text: &str| shaped(text, None).iter().all(|line| line.width() <= width);
    let whole = if words { fit_words(text, one_line) } else { keep_extension(text, one_line) };
    let known = SharedString::from(shorten(&whole, |text| {
        let lines = shaped(text, Some(width));
        lines.iter().map(|line| line.wrap_boundaries().len() + 1).sum::<usize>() <= LINES
    }));
    SHORT.with_borrow_mut(|short| {
        if short.len() >= REMEMBERED {
            short.clear();
        }
        short.insert(key, known.clone());
    });
    known
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cut(name: &str, room: usize) -> String {
        shorten(name, |text| text.chars().count() <= room)
    }

    #[test]
    fn long_names_keep_their_start_and_their_end() {
        assert_eq!(cut("notes.txt", 20), "notes.txt");
        assert_eq!(cut("Gemini_Generated_Image_a538gn.png", 21), "Gemini_Gene…538gn.png");
        // Two names that only differ at the end stay apart.
        assert_ne!(cut("Screenshot 2026-12-30 1.png", 16), cut("Screenshot 2026-12-30 2.png", 16));
        // Hidden extensions and folders: the last letters.
        assert_eq!(cut("Quarterly report final", 14), "Quarterl…final");
        // No space on either side of the dots.
        assert_eq!(cut("Generated Image December 08", 16), "Generated…er 08");
    }

    #[test]
    fn an_extension_stays_in_one_piece() {
        let keep = |name: &str| keep_extension(name, |text| text.chars().count() <= 14);
        assert_eq!(keep("Notes_Filled.pdf"), "Notes_Filled\n.pdf");
        assert_eq!(keep("Notes.pdf"), "Notes.pdf");
        // These break at a better place by themselves.
        assert_eq!(keep("Notes Filled.pdf"), "Notes Filled.pdf");
        assert_eq!(keep("Notes_Filled_In_Again.pdf"), "Notes_Filled_In_Again.pdf");
    }

    #[test]
    fn a_word_too_wide_for_a_line_is_cut_by_itself() {
        let cut = |name: &str| fit_words(name, |text| text.chars().count() <= 9);
        assert_eq!(cut("Programming Languages"), "Programm… Languages");
        assert_eq!(cut("Program Files"), "Program Files");
        assert_eq!(cut(""), "");
    }

    #[test]
    fn little_room_and_odd_names_still_give_something() {
        assert_eq!(cut("Gemini_Generated.png", 5), "Gemi…");
        assert_eq!(cut("Gemini", 0), "…");
        assert_eq!(cut("", 5), "");
        assert_eq!(cut(".gitignore_global_file", 10), ".git…_file");
        // Joined characters are never split.
        let family = "👨‍👩‍👧";
        let name = family.repeat(12);
        assert_eq!(cut(&name, 40).replace(family, "").as_str(), DOTS);
    }
}
