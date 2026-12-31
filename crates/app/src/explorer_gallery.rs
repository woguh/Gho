//! Pictures view: a wall of columns where every picture keeps its own shape.
//!
//! - Each item goes to the shortest column, in list order. An item's place depends only on the ones
//!   before it, so picture sizes can arrive in order without moving what is already on screen.
//! - Sizes come from file headers ([`arke_core::thumbs::shape`]), read in the background once per
//!   folder. If one above the view turns out different, the scroll position moves along with it.
//! - Videos, PDFs and SVGs have a fixed shape. Folders and other files are low tiles with a name.
//! - The list underneath is a `uniform_list` of thin slices, so it scrolls, glides and drags its
//!   scrollbar like every other view. The first slice on screen draws all visible tiles.
//! - Sorted by date, the wall has a heading for each month; otherwise the sections of Group rows.

use std::collections::HashMap;
use std::io::BufReader;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Weak};
use std::time::SystemTime;

use arke_core::filetype::{
    FileKind, can_host_thumbnail, can_pdf_thumbnail, can_svg_thumbnail, can_thumbnail, file_kind,
};
use arke_core::thumbs::WALL_SHAPES as SHAPES;
use arke_core::{Entry, SortColumn};
use gpui::{
    AnyElement, Context, ObjectFit, Pixels, RenderImage, ScrollStrategy, SharedString, Task,
    Window, div, img, linear_color_stop, linear_gradient, point, prelude::*, px, uniform_list,
};

use super::view::{listed_visual, lists_shares, name_cell, shown_name};
use super::{Explorer, Step, ViewMode, spawn_thread};
use crate::a11y::A11yExt as _;
use crate::assets::Icon;
use crate::theme;

/// Column width for each pixel of icon size, so the same slider sizes both views.
const WIDTH_PER_ICON: f32 = 2.6;
/// Sizes read before the wall is first drawn, and in each later batch.
const FIRST_BATCH: usize = 48;
const BATCH: usize = 256;
/// How long the wall waits for the first sizes.
const PATIENCE: std::time::Duration = std::time::Duration::from_millis(300);

fn gap() -> Pixels {
    theme::s_4()
}
/// Height of one list slice.
fn slice() -> Pixels {
    theme::scaled_px(48.)
}
/// Height of a folder or a file without a picture.
fn low_tile() -> Pixels {
    theme::scaled_px(44.)
}
fn heading() -> Pixels {
    theme::scaled_px(38.)
}

/// Width over height, for the file as it was when read.
#[derive(Clone, Copy)]
struct Shape {
    modified: Option<SystemTime>,
    size: u64,
    ratio: f32,
}

/// A pane's wall.
#[derive(Default)]
pub(crate) struct Gallery {
    dir: PathBuf,
    shapes: HashMap<Arc<str>, Shape>,
    /// Counts batches of shapes.
    batch: u64,
    /// The listing whose shapes were last asked for.
    asked: Weak<Vec<Entry>>,
    /// Dropped to stop reading (another folder).
    reading: Option<[Task<()>; 2]>,
    /// Nothing is known yet: draw once the first batch is in, not twice.
    waiting: bool,
    wall: std::cell::RefCell<Option<Rc<Wall>>>,
}

#[derive(Clone, Copy, PartialEq)]
struct Key {
    width: Pixels,
    columns: usize,
    /// Pictures are shown (and not just their file icons).
    pictures: bool,
    sections: Option<(SortColumn, bool, bool, i64)>,
    scale: u32,
}

#[derive(Clone, Copy)]
struct Tile {
    column: u32,
    top: Pixels,
    height: Pixels,
}

/// A section's first item, item count, heading and where that is.
struct Section {
    label: SharedString,
    start: usize,
    count: usize,
    top: Pixels,
}

/// Where everything goes.
pub(crate) struct Wall {
    entries: Weak<Vec<Entry>>,
    batch: u64,
    key: Key,
    tiles: Vec<Tile>,
    /// Items of each column, top to bottom.
    columns: Vec<Vec<u32>>,
    sections: Vec<Section>,
    height: Pixels,
}

impl Wall {
    fn new(key: Key, items: impl Iterator<Item = Option<f32>>, mut sections: Vec<Section>) -> Self {
        let mut bottoms = vec![px(0.); key.columns];
        let mut columns = vec![Vec::new(); key.columns];
        let mut tiles = Vec::with_capacity(items.size_hint().0);
        let mut next = 0;
        for (ix, ratio) in items.enumerate() {
            if let Some(section) = sections.get_mut(next).filter(|s| s.start == ix) {
                section.top = bottoms.iter().copied().fold(px(0.), Pixels::max);
                bottoms.fill(section.top + heading());
                next += 1;
            }
            // The leftmost of the shortest columns.
            let column = (1..key.columns).fold(0, |best, c| {
                if bottoms[c] + px(0.5) < bottoms[best] {
                    c
                } else {
                    best
                }
            });
            let height = ratio.map_or_else(low_tile, |ratio| {
                (key.width / ratio.clamp(SHAPES.start, SHAPES.end)).round()
            });
            tiles.push(Tile {
                column: column as u32,
                top: bottoms[column],
                height,
            });
            columns[column].push(ix as u32);
            bottoms[column] += height + gap();
        }
        let height = bottoms.into_iter().fold(px(0.), Pixels::max);
        Self {
            entries: Weak::new(),
            batch: 0,
            key,
            tiles,
            columns,
            sections,
            height,
        }
    }

    /// List slices the wall takes.
    fn rows(&self) -> usize {
        (self.height / slice()).ceil() as usize
    }

    fn left(&self, column: u32) -> Pixels {
        (self.key.width + gap()) * column as f32
    }

    /// Items between two heights, in list order.
    fn between(&self, top: Pixels, bottom: Pixels) -> Vec<usize> {
        let tile = |ix: &u32| self.tiles[*ix as usize];
        let mut out: Vec<usize> = self
            .columns
            .iter()
            .flat_map(|column| {
                let from = column.partition_point(|ix| tile(ix).top + tile(ix).height <= top);
                column[from..].iter().take_while(|ix| tile(ix).top < bottom)
            })
            .map(|ix| *ix as usize)
            .collect();
        out.sort_unstable();
        out
    }

    /// Items touching a box.
    pub(crate) fn within(&self, x: Range<Pixels>, y: Range<Pixels>) -> Vec<usize> {
        let mut out = self.between(y.start, y.end);
        out.retain(|&ix| {
            let left = self.left(self.tiles[ix].column);
            left < x.end && left + self.key.width > x.start
        });
        out
    }

    /// The item of `column` whose middle is closest to `y`.
    fn nearest(&self, column: usize, y: Pixels) -> Option<usize> {
        let middle = |ix: u32| {
            let tile = self.tiles[ix as usize];
            tile.top + tile.height / 2.
        };
        let column = self.columns.get(column)?;
        let after = column.partition_point(|&ix| middle(ix) < y);
        let near = column[after.saturating_sub(1)..column.len().min(after + 1)]
            .iter()
            .copied();
        near.min_by(|&a, &b| {
            f32::from((middle(a) - y).abs()).total_cmp(&f32::from((middle(b) - y).abs()))
        })
        .map(|ix| ix as usize)
    }

    /// Where a key goes from `ix`: up and down stay in the column, left and right take the closest
    /// picture next door and go on in list order past the edge.
    fn step(&self, ix: usize, step: Step, page: Pixels) -> usize {
        let last = self.tiles.len().saturating_sub(1);
        let Some(&tile) = self.tiles.get(ix) else {
            return last;
        };
        let column = tile.column as usize;
        let middle = tile.top + tile.height / 2.;
        let in_column = |by: isize| {
            let items = &self.columns[column];
            items
                .binary_search(&(ix as u32))
                .ok()
                .and_then(|at| items.get(at.checked_add_signed(by)?))
                .map_or(ix, |ix| *ix as usize)
        };
        match step {
            Step::Prev => in_column(-1),
            Step::Next => in_column(1),
            Step::Left if column > 0 => self.nearest(column - 1, middle).unwrap_or(ix),
            Step::Left => ix.saturating_sub(1),
            Step::Right => self
                .nearest(column + 1, middle)
                .unwrap_or_else(|| (ix + 1).min(last)),
            Step::PageUp => self.nearest(column, middle - page).unwrap_or(ix),
            Step::PageDown => self.nearest(column, middle + page).unwrap_or(ix),
            Step::First => 0,
            Step::Last => last,
        }
    }
}

/// Whether the item is shown as a picture, with its shape when that is the same for all of its kind.
fn picture(entry: &Entry) -> Option<Option<f32>> {
    if can_thumbnail(entry) {
        return Some(None);
    }
    if can_svg_thumbnail(entry) {
        return Some(Some(1.));
    }
    if can_pdf_thumbnail(entry) {
        return Some(Some(210. / 297.));
    }
    if !can_host_thumbnail(entry) {
        return None;
    }
    match file_kind(entry) {
        FileKind::Audio => None,
        FileKind::Video => Some(Some(16. / 9.)),
        // Camera formats: most are 3:2, and the header tells for some.
        _ => Some(None),
    }
}

/// Shape of a picture whose header doesn't tell.
const UNKNOWN: f32 = 1.5;

impl Explorer {
    pub(super) fn gallery_active(&self) -> bool {
        self.view_mode == ViewMode::Pictures && !self.search_mode
    }

    /// Width for the tiles: the pane minus its margin and both gutters.
    fn wall_width(&self) -> Pixels {
        (self.pane_width - theme::s_8() - theme::s_16()).max(px(1.))
    }

    fn wall_columns(&self) -> usize {
        let wanted = self.tile().image * WIDTH_PER_ICON;
        (((self.wall_width() + gap()) / (wanted + gap())).round() as usize).max(1)
    }

    pub(super) fn gallery_thumbnail_px(&self) -> u32 {
        // Windows and PDF pictures go by their longest side: a page is 1.42 times as tall as wide.
        arke_core::thumbs::source_size(f32::from(self.wall_column_width()) * 1.42, self.ui_scale)
    }

    /// Width photos are decoded at for the columns as they are now.
    pub(super) fn wall_px(&self) -> u32 {
        arke_core::thumbs::source_size(self.wall_column_width().into(), self.ui_scale)
    }

    fn wall_column_width(&self) -> Pixels {
        let columns = self.wall_columns();
        ((self.wall_width() - gap() * (columns - 1) as f32) / columns as f32).floor()
    }

    /// For the size slider: how many columns the size gives.
    pub(super) fn gallery_columns_label(&self) -> String {
        let n = self.wall_columns();
        if n == 1 {
            rust_i18n::t!("view.one_column").into_owned()
        } else {
            rust_i18n::t!("view.columns_count", n = n).into_owned()
        }
    }

    /// The wall for what is listed now, built anew only when something about it changed.
    pub(super) fn wall(&self) -> Option<Rc<Wall>> {
        let entries = self.view()?;
        let columns = self.wall_columns();
        let gallery = &self.gallery;
        let key = Key {
            width: self.wall_column_width(),
            columns,
            pictures: self.show_thumbnails,
            sections: self.wall_sections_key(),
            scale: theme::scale_pct(),
        };
        let old = gallery.wall.borrow().clone();
        if let Some(old) = old
            && old.entries.as_ptr() == Arc::as_ptr(&entries)
            && old.key == key
            // Sizes that arrive while the list glides wait for it to stop.
            && (old.batch == gallery.batch || self.wheel_scroll.gliding())
        {
            return Some(old);
        }
        let sections = self
            .wall_sections(&entries)
            .into_iter()
            .map(|(label, start, count)| Section {
                label,
                start,
                count,
                top: px(0.),
            })
            .collect();
        let items = entries.iter().map(|entry| {
            let known = picture(entry).filter(|_| key.pictures)?;
            Some(known.unwrap_or_else(|| {
                gallery
                    .shapes
                    .get(&entry.name)
                    .map_or(UNKNOWN, |shape| shape.ratio)
            }))
        });
        let wall = Rc::new(Wall {
            entries: Arc::downgrade(&entries),
            batch: gallery.batch,
            ..Wall::new(key, items, sections)
        });
        *gallery.wall.borrow_mut() = Some(Rc::clone(&wall));
        Some(wall)
    }

    /// Tests: heading, first item and item count of each section.
    #[cfg(test)]
    pub(crate) fn wall_headings_for_test(&self) -> Vec<(String, usize, usize)> {
        let wall = self.wall();
        wall.iter()
            .flat_map(|w| &w.sections)
            .map(|s| (s.label.to_string(), s.start, s.count))
            .collect()
    }

    /// Rows for the scroll benchmark.
    pub(super) fn wall_rows(&self) -> usize {
        self.wall().map_or(0, |wall| wall.rows())
    }

    /// Reads the sizes the current listing still lacks, in list order.
    fn read_shapes(&mut self, cx: &mut Context<Self>) {
        let (Some(dir), Some(entries)) = (self.current_path().map(PathBuf::from), self.view())
        else {
            return;
        };
        if self.gallery.dir != dir {
            self.gallery = Gallery {
                dir: dir.clone(),
                ..Gallery::default()
            };
        }
        if self.gallery.asked.as_ptr() == Arc::as_ptr(&entries)
            || !self.show_thumbnails
            || !self.media_ok(&dir, cx)
        {
            return;
        }
        self.gallery.asked = Arc::downgrade(&entries);
        let shapes = &self.gallery.shapes;
        let wanted: Vec<Entry> = entries
            .iter()
            .filter(|entry| {
                picture(entry) == Some(None)
                    && shapes
                        .get(&entry.name)
                        .is_none_or(|s| s.modified != entry.modified || s.size != entry.size)
            })
            .cloned()
            .collect();
        self.gallery.waiting = shapes.is_empty() && !wanted.is_empty();
        if wanted.is_empty() {
            self.gallery.reading = None;
            return;
        }
        let fs = Arc::clone(&self.services.fs);
        let (tx, rx) = flume::unbounded();
        // Its own thread: a drive that hangs holds up nothing else. It ends with the receiver.
        spawn_thread("picture-shapes", move || {
            let mut rest = &wanted[..];
            let mut size = FIRST_BATCH;
            while !rest.is_empty() {
                let (batch, later) = rest.split_at(size.min(rest.len()));
                rest = later;
                size = BATCH;
                let mut read = Vec::with_capacity(batch.len());
                for entry in batch {
                    if tx.is_disconnected() {
                        return;
                    }
                    let ratio = fs
                        .open(&dir.join(&*entry.name))
                        .ok()
                        .and_then(|file| {
                            arke_core::thumbs::shape(BufReader::with_capacity(4096, file))
                        })
                        .map_or(UNKNOWN, |(w, h)| w as f32 / h as f32);
                    let shape = Shape {
                        modified: entry.modified,
                        size: entry.size,
                        ratio,
                    };
                    read.push((Arc::clone(&entry.name), shape));
                }
                if tx.send(read).is_err() {
                    return;
                }
            }
        });
        // A slow drive doesn't keep the wall away: it starts with common shapes.
        let patience = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PATIENCE).await;
            let _ = this.update(cx, |this, cx| {
                if std::mem::take(&mut this.gallery.waiting) {
                    cx.notify();
                }
            });
        });
        let reading = cx.spawn(async move |this, cx| {
            while let Ok(read) = rx.recv_async().await {
                let alive = this.update(cx, |this, cx| {
                    this.gallery.shapes.extend(read);
                    this.gallery.batch += 1;
                    this.gallery.waiting = false;
                    if this.gallery_active() {
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    return;
                }
            }
        });
        self.gallery.reading = Some([reading, patience]);
    }

    pub(super) fn gallery_list(&mut self, focused: bool, cx: &mut Context<Self>) -> AnyElement {
        self.read_shapes(cx);
        if self.gallery.waiting {
            return div().flex_1().into_any_element();
        }
        let old = self.gallery.wall.borrow().clone();
        let Some(wall) = self.wall() else {
            return div().flex_1().into_any_element();
        };
        if std::mem::take(&mut self.recenter_grid)
            && let Some(ix) = self.cursor
        {
            self.scroll_wall_to(ix, ScrollStrategy::Center);
        } else if let Some(old) = old
            .filter(|old| !Rc::ptr_eq(old, &wall) && old.entries.as_ptr() == wall.entries.as_ptr())
        {
            self.hold_wall(&old, &wall);
        }
        let list = uniform_list(
            "pictures",
            wall.rows() + super::view::tail_items(wall.rows(), slice(), &self.scroll),
            cx.processor(move |this, range: Range<usize>, window, cx| {
                this.render_wall(range, focused, window, cx)
            }),
        )
        .track_scroll(&self.scroll)
        // A sideways swipe is back or forward (#70), not a scroll down the list.
        .map(super::view::sideways_is_not_down)
        .pt(theme::s_4())
        .flex_1();
        self.with_scrollbar(list, &self.scroll)
    }

    /// Keeps the first picture on screen where it is when the wall changes around it.
    fn hold_wall(&self, old: &Wall, new: &Wall) {
        let handle = self.scroll.0.borrow().base_handle.clone();
        let offset = handle.offset();
        let top = -offset.y - theme::s_4();
        if top <= px(1.) {
            return;
        }
        if let Some(&ix) = old.between(top, top + px(1.) + heading()).first()
            && let (Some(was), Some(is)) = (old.tiles.get(ix), new.tiles.get(ix))
            && was.top != is.top
        {
            // The same part of a picture that changed height stays at the top edge.
            let into = ((top - was.top) / was.height).max(0.);
            let top = is.top + is.height * into + theme::s_4();
            handle.set_offset(point(offset.x, -top));
        }
    }

    pub(super) fn scroll_wall_to(&self, ix: usize, strategy: ScrollStrategy) {
        let Some(wall) = self.wall() else { return };
        let Some(&tile) = wall.tiles.get(ix) else {
            return;
        };
        let handle = self.scroll.0.borrow().base_handle.clone();
        let offset = handle.offset();
        let view = self.list_bounds.get().size.height - theme::s_8();
        let pad = theme::s_4();
        let top = tile.top + pad;
        let bottom = top + tile.height;
        let now = -offset.y;
        let to = match strategy {
            ScrollStrategy::Center => top + tile.height / 2. - view / 2.,
            ScrollStrategy::Top => top - pad,
            _ if top - pad < now || tile.height > view => top - pad,
            _ if bottom + pad > now + view => bottom + pad - view,
            _ => return,
        };
        handle.set_offset(point(offset.x, -to.max(px(0.))));
    }

    pub(super) fn wall_step(&self, step: Step) -> usize {
        let (Some(wall), Some(ix)) = (self.wall(), self.current_cursor()) else {
            return if matches!(step, Step::Last) {
                self.list_len().saturating_sub(1)
            } else {
                0
            };
        };
        wall.step(ix, step, self.list_bounds.get().size.height * 0.9)
    }

    fn render_wall(
        &mut self,
        range: Range<usize>,
        focused: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let empty = || div().h(slice()).into_any_element();
        // The list measures its first row before every layout.
        if range == (0..1) {
            return vec![empty()];
        }
        let wall = self.gallery.wall.borrow().clone();
        let (Some(wall), Some(entries)) = (wall, self.view()) else {
            return range.map(|_| empty()).collect();
        };
        let (top, bottom) = (slice() * range.start as f32, slice() * range.end as f32);
        let mut shown = wall.between(top, bottom);
        shown.retain(|&ix| ix < entries.len());
        let mut layer: Vec<AnyElement> = wall
            .sections
            .iter()
            .enumerate()
            .filter(|(_, s)| s.top < bottom && s.top + heading() > top)
            .map(|(n, s)| {
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(s.top - top)
                    .child(self.group_header(
                        n,
                        s.label.clone(),
                        s.start,
                        s.count,
                        Some(heading() - gap()),
                        cx,
                    ))
                    .into_any_element()
            })
            .collect();
        if let (Some(&first), Some(&last)) = (shown.first(), shown.last()) {
            let names: Vec<_> = shown
                .iter()
                .map(|&ix| Arc::clone(&entries[ix].name))
                .collect();
            let cut = self.cut_flags(&names, cx);
            let images = self.media_for(&entries, first..last + 1, true, cx);
            let failed = self.media.read(cx).page_failed();
            let tags = self.tag_marks(cx);
            let shares = lists_shares(self.current_path());
            let single = self.selection.len() <= 1;
            let scale = window.scale_factor();
            let mut reveal = self.grid_reveal(window);
            for (k, &ix) in shown.iter().enumerate() {
                let entry = &entries[ix];
                let tile = wall.tiles[ix];
                let selected = self.selection.contains(&entry.name);
                let cursor = self.cursor == Some(ix);
                let ring = cursor && focused && !(single && selected);
                let image = images.get(ix - first).cloned().flatten();
                let opacity = reveal(image.as_ref(), cx);
                let rename = self
                    .renaming
                    .as_ref()
                    .filter(|r| r.name == entry.name)
                    .map(|r| {
                        name_cell(entry, Some((r.input.clone(), r.problem)), true, false, None)
                    });
                let check = self
                    .show_checkboxes
                    .then(|| self.item_checkbox(ix, selected, cx));
                let is_picture = wall.key.pictures && picture(entry).is_some();
                // A picture shows selection as a ring: a fill behind it wouldn't be seen.
                let shell = Self::item_shell(
                    ix,
                    selected && !is_picture,
                    ring && !is_picture,
                    focused,
                    self.drop_dir(ix),
                    cx,
                )
                .a11y_item(ix, selected, cursor, || self.item_a11y_label(entry))
                .debug_selector({
                    let name = Arc::clone(&entry.name);
                    move || format!("picture:{name}")
                })
                .group(Self::check_group(ix))
                .absolute()
                .left(theme::s_8() + wall.left(tile.column))
                .top(tile.top - top)
                .w(wall.key.width)
                .h(tile.height)
                .overflow_hidden()
                .when(entry.is_hidden(), |d| d.text_color(theme::text_subtle()))
                .when(cut.get(k).copied().unwrap_or(false), |d| d.opacity(0.5));
                let tile = if is_picture {
                    let visual = match image {
                        Some(image) => fill(image, entry, wall.key.width, tile.height, scale),
                        // Still loading: just the tile. The file's icon once it's clear that no
                        // picture will come.
                        None if failed.get(ix - first).copied().unwrap_or(false) => {
                            listed_visual(false, entry, None, theme::s_32(), theme::s_32())
                        }
                        None => div().into_any_element(),
                    };
                    shell
                        .border_0()
                        .rounded(theme::r_4())
                        .bg(theme::segment_track())
                        .child(
                            div()
                                .size_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .when_some(opacity, |d, alpha| d.opacity(alpha))
                                .child(visual),
                        )
                        .when(file_kind(entry) == FileKind::Video, |d| {
                            d.child(play_mark())
                        })
                        .child(match rename {
                            Some(rename) => div()
                                .absolute()
                                .left(theme::s_4())
                                .right(theme::s_4())
                                .bottom(theme::s_4())
                                .child(rename)
                                .into_any_element(),
                            None => caption(
                                shown_name(entry, self.show_extensions),
                                selected || ring,
                                Self::check_group(ix),
                            ),
                        })
                        .children(tags.as_ref().and_then(|t| t.render(entry, true)))
                        .when(selected || ring, |d| {
                            d.child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .rounded(theme::r_4())
                                    .map(|d| if selected { d.border_2() } else { d.border_1() })
                                    .border_color(theme::signal()),
                            )
                        })
                        .children(check.map(|check| {
                            div()
                                .absolute()
                                .top(theme::s_6())
                                .left(theme::s_6())
                                .child(check)
                        }))
                } else {
                    shell
                        .flex()
                        .items_center()
                        .gap(theme::s_8())
                        .px(theme::s_8())
                        .when(!selected, |d| d.bg(theme::segment_track()))
                        .children(check)
                        .child(listed_visual(
                            shares,
                            entry,
                            image,
                            theme::s_24(),
                            theme::s_24(),
                        ))
                        .child(rename.unwrap_or_else(|| {
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(theme::fs_12())
                                .child(shown_name(entry, self.show_extensions))
                                .into_any_element()
                        }))
                        .children(tags.as_ref().and_then(|t| t.render(entry, false)))
                };
                let badge =
                    super::compare::compare_badge(self.compare_mark(&entry.name)).map(|badge| {
                        div()
                            .absolute()
                            .top(theme::s_4())
                            .right(theme::s_4())
                            .child(badge)
                    });
                layer.push(tile.children(badge).into_any_element());
            }
        }
        let mut layer = Some(layer);
        range
            .map(|_| match layer.take() {
                Some(layer) => div()
                    .h(slice())
                    .w_full()
                    .relative()
                    .children(layer)
                    .into_any_element(),
                None => empty(),
            })
            .collect()
    }
}

/// The picture over its whole tile. One much smaller than the tile stays its own size.
fn fill(
    image: Arc<RenderImage>,
    entry: &Entry,
    width: Pixels,
    height: Pixels,
    scale: f32,
) -> AnyElement {
    let size = image.size(0);
    let small = (size.width.0 as f32) < f32::from(width) * scale * 0.5
        && (size.height.0 as f32) < f32::from(height) * scale * 0.5;
    let fit = if small {
        ObjectFit::ScaleDown
    } else if entry.extension() == "svg" {
        ObjectFit::Contain
    } else {
        ObjectFit::Cover
    };
    img(image)
        .size_full()
        .rounded(theme::r_4())
        .object_fit(fit)
        .into_any_element()
}

/// The file name along the bottom edge, while pointed at or selected.
fn caption(name: impl IntoElement, always: bool, group: SharedString) -> AnyElement {
    div()
        .absolute()
        .left_0()
        .right_0()
        .bottom_0()
        .pt(theme::s_20())
        .pb(theme::s_6())
        .px(theme::s_8())
        .rounded(theme::r_4())
        .bg(linear_gradient(
            180.,
            linear_color_stop(theme::picture_shade(0.), 0.),
            linear_color_stop(theme::picture_shade(0.72), 1.),
        ))
        .text_size(theme::fs_12())
        .text_color(theme::media_white())
        .when(!always, |d| {
            d.invisible().group_hover(group, gpui::Styled::visible)
        })
        .child(div().truncate().child(name))
        .into_any_element()
}

fn play_mark() -> impl IntoElement {
    div()
        .absolute()
        .top(theme::s_6())
        .right(theme::s_6())
        .size(theme::s_20())
        .rounded(theme::s_12())
        .bg(theme::picture_shade(0.55))
        .flex()
        .items_center()
        .justify_center()
        .child(crate::assets::tinted(
            Icon::Play,
            theme::s_12(),
            theme::media_white(),
        ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wall(columns: usize, ratios: &[f32]) -> Wall {
        let key = Key {
            width: px(100.),
            columns,
            pictures: true,
            sections: None,
            scale: 100,
        };
        Wall::new(key, ratios.iter().map(|r| Some(*r)), Vec::new())
    }

    #[test]
    fn items_fill_the_shortest_column_and_never_move_earlier_ones() {
        let ratios = [2., 0.5, 1., 1., 2., 0.8, 1.3];
        let all = wall(3, &ratios);
        assert_eq!(
            all.tiles.iter().map(|t| t.column).collect::<Vec<_>>()[..4],
            [0, 1, 2, 0]
        );
        for n in 1..ratios.len() {
            let part = wall(3, &ratios[..n]);
            for (a, b) in part.tiles.iter().zip(&all.tiles) {
                assert_eq!((a.column, a.top, a.height), (b.column, b.top, b.height));
            }
        }
        for column in &all.columns {
            for pair in column.windows(2) {
                let (a, b) = (all.tiles[pair[0] as usize], all.tiles[pair[1] as usize]);
                assert_eq!(a.top + a.height + gap(), b.top, "no overlap, no holes");
            }
        }
    }

    #[test]
    fn finds_what_is_on_screen_and_in_a_box() {
        let wall = wall(2, &[1., 1., 1., 1., 1., 1.]);
        assert_eq!(wall.between(px(0.), px(100.)), [0, 1]);
        assert_eq!(wall.between(px(99.), px(105.)), [0, 1, 2, 3]);
        assert_eq!(wall.within(px(0.)..px(50.), px(0.)..px(1000.)), [0, 2, 4]);
        assert!(wall.between(px(5000.), px(6000.)).is_empty());
    }

    #[test]
    fn keys_follow_the_columns() {
        let wall = wall(2, &[1., 1., 1., 1., 1., 1.]);
        assert_eq!(wall.step(0, Step::Next, px(0.)), 2);
        assert_eq!(wall.step(4, Step::Next, px(0.)), 4, "the bottom is the end");
        assert_eq!(wall.step(2, Step::Prev, px(0.)), 0);
        assert_eq!(wall.step(2, Step::Right, px(0.)), 3);
        assert_eq!(
            wall.step(3, Step::Right, px(0.)),
            4,
            "past the edge, the next in the list"
        );
        assert_eq!(wall.step(2, Step::Left, px(0.)), 1);
        assert_eq!(wall.step(0, Step::PageDown, px(210.)), 4);
        assert_eq!(wall.step(5, Step::First, px(0.)), 0);
    }

    #[test]
    fn extreme_shapes_are_kept_in_bounds() {
        let wall = wall(1, &[50., 0.01]);
        assert_eq!(wall.tiles[0].height, (px(100.) / SHAPES.end).round());
        assert_eq!(wall.tiles[1].height, (px(100.) / SHAPES.start).round());
    }

    #[test]
    fn a_heading_starts_below_every_column() {
        let key = Key {
            width: px(100.),
            columns: 2,
            pictures: true,
            sections: None,
            scale: 100,
        };
        let section = |start, count| Section {
            label: "x".into(),
            start,
            count,
            top: px(0.),
        };
        let wall = Wall::new(
            key,
            [1., 0.5, 1.].map(Some).into_iter(),
            vec![section(0, 2), section(2, 1)],
        );
        assert_eq!(wall.sections[1].top, heading() + px(200.) + gap());
        assert_eq!(wall.tiles[2].top, wall.sections[1].top + heading());
        assert_eq!(wall.tiles[2].column, 0);
    }
}
