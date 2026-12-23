//! Group-by view (off by default). The details view splits into sections by the sort column,
//! each with a header row.
//!
//! - Date modified uses relative buckets (today, yesterday, earlier this week, ...), then years.
//!   Size uses the same buckets as Windows. Name groups by first letter. Folders sorted first
//!   get their own section.
//! - Grouping by the sort column means sections are already contiguous, so one linear pass is
//!   enough (a few ms for tens of thousands of items). Cached by (list, sort, today).
//! - Rows mix headers and items. Selection, cursor and keyboard only see items; rows are
//!   converted only for scrolling and marquee selection. Clicking a header selects its section.
//! - Grid view groups too. List rows must have uniform height, so the unit is a smaller slot:
//!   a header takes one slot, a row of tiles takes [`TILE_SLOTS`] (drawn in its first slot and
//!   overflowing down; when scrolled mid-row, the top slot draws the row upward).

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::SystemTime;

use arke_core::{Entry, SortColumn};
use arke_core::sort::{DownloadDates, days_from_civil, year_month};
use gpui::{AnyElement, ClickEvent, Context, SharedString, div, prelude::*, px};
use rust_i18n::t;

use super::{Explorer, ViewMode};
use crate::a11y::A11yExt as _;
use crate::theme;

/// One row in the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Row {
    /// Section header: label, first item and item count.
    Header {
        label: SharedString,
        start: usize,
        count: usize,
    },
    /// An item, by index in the list.
    Item(usize),
}

pub(crate) struct Groups {
    key: (usize, usize, SortColumn, bool, i64),
    pub(crate) rows: Vec<Row>,
    /// Row index of each item.
    row_of: Vec<u32>,
}

/// Cached layouts, queried on every render.
#[derive(Default)]
pub(crate) struct GroupCache(RefCell<Option<Rc<Groups>>>, RefCell<Option<Rc<GridGroups>>>);

/// Slots taken by one row of tiles when grouping in grid view (a header takes one).
pub(crate) const TILE_SLOTS: usize = 4;

/// One slot of the grouped grid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Slot {
    Header {
        label: SharedString,
        start: usize,
        count: usize,
    },
    /// Tile row and slot within it (0 is where the row is drawn).
    Row(usize, usize),
}

/// Layout of the grouped grid.
pub(crate) struct GridGroups {
    key: (usize, usize, SortColumn, bool, i64, usize),
    pub(crate) slots: Vec<Slot>,
    /// Each tile row: item range and first slot.
    pub(crate) rows: Vec<(std::ops::Range<usize>, usize)>,
    /// Tile row of each item.
    row_of_item: Vec<u32>,
}

impl GridGroups {
    fn new(key: (usize, usize, SortColumn, bool, i64, usize), detail: &[Row], cols: usize) -> Self {
        let cols = cols.max(1);
        let mut slots = Vec::new();
        let mut rows = Vec::new();
        let mut row_of_item = Vec::with_capacity(key.1);
        for row in detail {
            let Row::Header {
                label,
                start,
                count,
            } = row
            else {
                continue;
            };
            slots.push(Slot::Header {
                label: label.clone(),
                start: *start,
                count: *count,
            });
            let end = start + count;
            let mut at = *start;
            while at < end {
                let stop = (at + cols).min(end);
                let r = rows.len();
                rows.push((at..stop, slots.len()));
                for _ in at..stop {
                    row_of_item.push(u32::try_from(r).unwrap_or(u32::MAX));
                }
                slots.extend((0..TILE_SLOTS).map(|k| Slot::Row(r, k)));
                at = stop;
            }
        }
        Self {
            key,
            slots,
            rows,
            row_of_item,
        }
    }

    /// Tile row containing the item.
    pub(crate) fn row_of(&self, ix: usize) -> Option<usize> {
        self.row_of_item.get(ix).map(|r| *r as usize)
    }

    /// First slot of the item's row, for scrolling.
    pub(crate) fn slot_of(&self, ix: usize) -> usize {
        self.row_of(ix)
            .and_then(|r| self.rows.get(r))
            .map_or(0, |r| r.1)
    }

    /// Moves `delta` rows, keeping the column (clamped to the last item of a shorter row).
    pub(crate) fn step(&self, ix: usize, delta: isize) -> usize {
        let Some(row) = self.row_of(ix) else {
            return ix;
        };
        let col = ix - self.rows[row].0.start;
        let target = row
            .saturating_add_signed(delta)
            .min(self.rows.len().saturating_sub(1));
        let range = &self.rows[target].0;
        (range.start + col).min(range.end.saturating_sub(1))
    }

    /// Rows overlapping slots `s0..=s1`.
    pub(crate) fn rows_in_slots(
        &self,
        s0: usize,
        s1: usize,
    ) -> impl Iterator<Item = &std::ops::Range<usize>> {
        self.rows
            .iter()
            .filter(move |(_, first)| *first <= s1 && first + TILE_SLOTS > s0)
            .map(|(range, _)| range)
    }
}

impl Groups {
    pub(crate) fn row_of(&self, ix: usize) -> usize {
        self.row_of.get(ix).map_or(ix, |r| *r as usize)
    }
}

/// "Today" for date buckets: local day number and the local offset from UTC in seconds.
#[derive(Clone, Copy)]
pub(crate) struct Today {
    day: i64,
    offset: i64,
}

impl Today {
    pub(crate) fn now(shell: &dyn crate::shell::Shell) -> Self {
        let now = SystemTime::now();
        let utc = unix_secs(now);
        let offset = shell.local_parts(now).map_or(0, |[y, m, d, h, mi, s]| {
            let local = days_from_civil(i64::from(y), i64::from(m), i64::from(d)) * 86_400
                + i64::from(h) * 3600
                + i64::from(mi) * 60
                + i64::from(s);
            // Round to whole minutes.
            ((local - utc) as f64 / 60.).round() as i64 * 60
        });
        Self {
            day: (utc + offset).div_euclid(86_400),
            offset,
        }
    }

    fn local_day(self, t: SystemTime) -> i64 {
        (unix_secs(t) + self.offset).div_euclid(86_400)
    }
}

fn unix_secs(t: SystemTime) -> i64 {
    match t.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_secs()).unwrap_or(i64::MAX),
        Err(e) => -i64::try_from(e.duration().as_secs()).unwrap_or(i64::MAX),
    }
}

// Resolve each local midnight separately: the UTC offset can change across a DST
// boundary. Overlapping ranges (e.g. Monday or January 1) use first-match priority.
fn download_boundaries(today: Today, shell: &dyn crate::shell::Shell) -> DownloadDates {
    let day = today.day;
    let monday = day - (day + 3).rem_euclid(7);
    let (year, month) = year_month(day);
    let dates = [
        day,
        day - 1,
        monday,
        monday - 7,
        days_from_civil(year, month, 1),
        days_from_civil(year, 1, 1),
    ];
    let midnight = |d: i64| {
        let candidate = d * 86400 - today.offset;
        let instant =
            SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(candidate.max(0) as u64);
        shell
            .local_parts(instant)
            .map_or(candidate, |[y, m, day, h, min, sec]| {
                let actual = days_from_civil(y.into(), m.into(), day.into());
                candidate + (d - actual) * 86400
                    - i64::from(h) * 3600
                    - i64::from(min) * 60
                    - i64::from(sec)
            })
    };
    DownloadDates {
        start: dates.map(midnight),
        tomorrow: midnight(day + 1),
    }
}

const DOWNLOAD_LABELS: [&str; 7] = [
    "group.today",
    "group.yesterday",
    "group.this_week",
    "group.last_week",
    "group.this_month",
    "group.this_year",
    "group.older",
];

/// "March 2024".
fn month_label(year: i64, month: i64) -> String {
    let names = t!("group.months");
    let name = names.split(' ').nth(usize::try_from(month - 1).unwrap_or(0)).unwrap_or_default();
    format!("{name} {year}")
}

fn date_group(t: Option<SystemTime>, today: Today) -> String {
    let Some(t) = t else {
        return t!("group.unknown").into_owned();
    };
    let day = today.local_day(t);
    let now = today.day;
    // Weeks start on Monday (0 = Monday).
    let weekday = (now + 3).rem_euclid(7);
    let week_start = now - weekday;
    let (y, m) = year_month(day);
    let (ny, nm) = year_month(now);
    let key = if day > now {
        "group.future"
    } else if day == now {
        "group.today"
    } else if day == now - 1 {
        "group.yesterday"
    } else if day >= week_start {
        "group.this_week"
    } else if day >= week_start - 7 {
        "group.last_week"
    } else if (y, m) == (ny, nm) {
        "group.this_month"
    } else if (y * 12 + m) == (ny * 12 + nm - 1) {
        "group.last_month"
    } else if y == ny {
        "group.this_year"
    } else {
        return t!("group.year", year = y).into_owned();
    };
    t!(key).into_owned()
}

/// Size section, using the same buckets as Windows.
fn size_group(entry: &Entry) -> String {
    const KB: u64 = 1024;
    const MB: u64 = 1024 * KB;
    const GB: u64 = 1024 * MB;
    let key = match entry.size {
        0 => "group.size_empty",
        s if s < 16 * KB => "group.size_tiny",
        s if s < MB => "group.size_small",
        s if s < 128 * MB => "group.size_medium",
        s if s < GB => "group.size_large",
        s if s < 4 * GB => "group.size_huge",
        _ => "group.size_gigantic",
    };
    t!(key).into_owned()
}

/// Name section: first ASCII letter, with one section for digits and one for everything else.
fn name_group(entry: &Entry) -> String {
    match entry.name.chars().next() {
        Some(c) if c.is_ascii_alphabetic() => c.to_ascii_uppercase().to_string(),
        Some(c) if c.is_ascii_digit() => "0–9".into(),
        _ => t!("group.other").into_owned(),
    }
}

/// Section label for an entry. `folders_apart`: folders are sorted first and form their own
/// section.
fn group_of(entry: &Entry, column: SortColumn, folders_apart: bool, today: Today) -> String {
    let dir = entry.is_dir_like();
    if dir && (folders_apart || !matches!(column, SortColumn::Modified | SortColumn::Created)) {
        // Same localized "folder" label as the Type column.
        return arke_core::format::type_label(entry);
    }
    match column {
        SortColumn::Name => name_group(entry),
        SortColumn::Modified => date_group(entry.modified, today),
        SortColumn::Type => arke_core::format::type_label(entry),
        SortColumn::Size => size_group(entry),
        SortColumn::Created => date_group(entry.created, today),
        SortColumn::Extension => match entry.extension() {
            "" => t!("group.no_extension").into_owned(),
            ext => ext.to_uppercase(),
        },
        SortColumn::Attributes => match entry.attribute_letters() {
            "" => t!("group.no_attributes").into_owned(),
            letters => letters.to_owned(),
        },
    }
}

/// Splits the list into sections, merging adjacent entries with the same label.
// Icon grids need distinct headers and counts only. Skip allocating a second
// full-sized layout and per-file index vector for every grid resize.
fn build<const HEADERS_ONLY: bool>(
    entries: &[Entry],
    column: SortColumn,
    folders_apart: bool,
    today: Today,
    downloads: Option<&DownloadDates>,
) -> (Vec<Row>, Vec<u32>) {
    let detail_len = if HEADERS_ONLY { 0 } else { entries.len() };
    let mut rows = Vec::with_capacity(detail_len + 16);
    let mut row_of = Vec::with_capacity(detail_len);
    let mut current: Option<String> = None;
    let mut header_at = 0usize;
    let mut last_band = None;
    for (ix, entry) in entries.iter().enumerate() {
        // An expanded child stays with its parent, even if its own date differs.
        let nested = !HEADERS_ONLY && downloads.is_some() && arke_core::tree::parent(&entry.name).is_some();
        let label = if nested {
            None
        } else if let Some(dates) = downloads {
            let band = dates.band(entry.modified);
            (last_band.replace(band) != Some(band)).then(|| t!(DOWNLOAD_LABELS[band]).into_owned())
        } else {
            let group = group_of(entry, column, folders_apart, today);
            (current.as_deref() != Some(group.as_str())).then(|| {
                current = Some(group.clone());
                group
            })
        };
        if let Some(group) = label {
            header_at = rows.len();
            rows.push(Row::Header {
                label: SharedString::from(group),
                start: ix,
                count: 0,
            });
        }
        if let Some(Row::Header { count, .. }) = rows.get_mut(header_at) {
            *count += 1;
        }
        if !HEADERS_ONLY {
            row_of.push(u32::try_from(rows.len()).unwrap_or(u32::MAX));
            rows.push(Row::Item(ix));
        }
    }
    (rows, row_of)
}

impl Explorer {
    pub(super) fn is_downloads(&self, path: &std::path::Path) -> bool {
        use crate::shell::{KnownFolder, PlaceKind};
        self.places.iter().any(|place| {
            matches!(place.kind, PlaceKind::Folder(KnownFolder::Downloads))
                && place
                    .path
                    .as_os_str()
                    .eq_ignore_ascii_case(path.as_os_str())
        })
    }

    pub(super) fn download_dates(&self, path: &std::path::Path) -> Option<DownloadDates> {
        (self.group_downloads && self.is_downloads(path)).then(|| {
            let shell = self.services.shell.as_ref();
            download_boundaries(Today::now(shell), shell)
        })
    }

    pub(super) fn sync_download_dates(&mut self, cx: &mut Context<Self>) {
        let dates = self.current_path().and_then(|p| self.download_dates(p));
        if self.sort.downloads != dates {
            self.sort.downloads = dates;
            self.ensure_sorted(cx);
        }
    }

    // Only show headings for the order actually on screen, including while a
    // background sort is running. Filtered results preserve the input order.
    fn download_order(&self) -> Option<&DownloadDates> {
        if let Some(filtered) = self.displayed_filter() {
            return filtered.key.2.downloads.as_ref();
        }
        self.model.as_ref()?.sorted_by.downloads.as_ref()
    }

    // Only visible Downloads views check the clock. No timers or wakeups while idle.
    pub(super) fn refresh_download_day(&mut self, cx: &mut Context<Self>) {
        if let Some(dates) = &self.sort.downloads {
            let now = unix_secs(SystemTime::now());
            if now < dates.start[0] || now >= dates.tomorrow {
                self.sync_download_dates(cx);
            }
        }
    }

    fn group_clock(&self) -> Today {
        // The sort already froze the local boundaries. Avoid querying Windows for
        // a time-zone conversion on every hit test, scroll event and grid paint.
        if let Some(dates) = self.download_order() {
            Today {
                day: dates.start[0],
                offset: 0,
            }
        } else {
            Today::now(self.services.shell.as_ref())
        }
    }

    pub(super) fn grouping(&self) -> bool {
        !self.search_mode
            && if self.download_order().is_some() {
                self.view_mode != ViewMode::Icons
            } else {
                self.group_rows && self.view_mode == ViewMode::Details && !self.tree_expanding()
            }
    }

    /// What the picture wall's sections depend on besides the list; `None` without sections.
    pub(super) fn wall_sections_key(&self) -> Option<(SortColumn, bool, bool, i64)> {
        let months = self.wall_months();
        (months || self.group_rows || self.download_order().is_some())
            .then(|| (self.sort.column, !self.sort.mixed, months, self.group_clock().day))
    }

    /// By date, pictures are sorted into months, as in every photo library.
    fn wall_months(&self) -> bool {
        self.download_order().is_none()
            && matches!(self.sort.column, SortColumn::Modified | SortColumn::Created)
    }

    /// The picture wall's sections: heading, first item and item count.
    pub(super) fn wall_sections(&self, entries: &[Entry]) -> Vec<(SharedString, usize, usize)> {
        let Some((column, folders_apart, months, _)) = self.wall_sections_key() else {
            return Vec::new();
        };
        let today = self.group_clock();
        if !months {
            let downloads = self.download_order();
            return build::<true>(entries, column, folders_apart, today, downloads)
                .0
                .into_iter()
                .filter_map(|row| match row {
                    Row::Header { label, start, count } => Some((label, start, count)),
                    Row::Item(_) => None,
                })
                .collect();
        }
        // `None` for folders, then the month; an unknown date is its own section.
        let key = |entry: &Entry| {
            (!(folders_apart && entry.is_dir_like())).then(|| {
                let time = if column == SortColumn::Created { entry.created } else { entry.modified };
                time.map(|t| year_month(today.local_day(t)))
            })
        };
        let mut out: Vec<(SharedString, usize, usize)> = Vec::new();
        let mut current = None;
        for (ix, entry) in entries.iter().enumerate() {
            let key = key(entry);
            if current != Some(key) {
                current = Some(key);
                let label = match key {
                    None => arke_core::format::type_label(entry),
                    Some(None) => t!("group.unknown").into_owned(),
                    Some(Some((year, month))) => month_label(year, month),
                };
                out.push((label.into(), ix, 0));
            }
            if let Some(section) = out.last_mut() {
                section.2 += 1;
            }
        }
        out
    }

    /// Grouped grid layout, or `None` when not grouping.
    pub(crate) fn grid_groups(&self) -> Option<Rc<GridGroups>> {
        if self.view_mode != ViewMode::Icons || self.search_mode
            || (!self.group_rows && self.download_order().is_none())
        {
            return None;
        }
        let view = self.view()?;
        let today = self.group_clock();
        let folders_apart = !self.sort.mixed;
        let cols = self.grid_cols.max(1);
        let key = (
            Arc::as_ptr(&view) as usize,
            view.len(),
            self.sort.column,
            folders_apart,
            today.day,
            cols,
        );
        if let Some(cached) = self
            .group_cache
            .1
            .borrow()
            .as_ref()
            .filter(|g| g.key == key)
        {
            return Some(Rc::clone(cached));
        }
        let (rows, grid_index) = build::<true>(
            &view,
            self.sort.column,
            folders_apart,
            today,
            self.download_order(),
        );
        debug_assert!(grid_index.is_empty());
        let grid = Rc::new(GridGroups::new(key, &rows, cols));
        *self.group_cache.1.borrow_mut() = Some(Rc::clone(&grid));
        Some(grid)
    }

    /// Draws slots `range` of the grouped grid. Headers draw themselves; a tile row draws in its
    /// first
    /// slot and overflows down. If the top slot is mid-row, that row is drawn upward from here.
    pub(super) fn render_grouped_grid(
        &mut self,
        groups: &GridGroups,
        range: std::ops::Range<usize>,
        focused: bool,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let tile_h = self.tile().h;
        let slot_h = tile_h / TILE_SLOTS as f32;
        let first = range.start;
        let mut wanted: Vec<(usize, usize)> = Vec::new();
        for slot in range.clone() {
            if let Some(Slot::Row(r, k)) = groups.slots.get(slot)
                && (*k == 0 || slot == first)
            {
                wanted.push((*r, *k));
            }
        }
        let ranges: Vec<std::ops::Range<usize>> = wanted
            .iter()
            .map(|(r, _)| groups.rows[*r].0.clone())
            .collect();
        let mut tiles = self.render_tile_rows(ranges, focused, window, cx).into_iter();
        let mut wanted = wanted.into_iter().peekable();
        range
            .map(|slot| match groups.slots.get(slot) {
                Some(Slot::Header {
                    label,
                    start,
                    count,
                }) => self.group_header(slot, label.clone(), *start, *count, Some(slot_h), cx),
                Some(Slot::Row(r, k)) if wanted.peek() == Some(&(*r, *k)) => {
                    wanted.next();
                    let row = tiles.next().unwrap_or_else(|| div().into_any_element());
                    let up = slot_h * *k as f32;
                    div()
                        .h(slot_h)
                        .relative()
                        .child(
                            div()
                                .absolute()
                                .top(-up)
                                .left_0()
                                .right_0()
                                .h(tile_h)
                                .child(row),
                        )
                        .into_any_element()
                }
                _ => div().h(slot_h).into_any_element(),
            })
            .collect()
    }

    /// Sections of the current list, or `None` when not grouping.
    pub(crate) fn groups(&self) -> Option<Rc<Groups>> {
        if !self.grouping() {
            return None;
        }
        let view = self.view()?;
        let today = self.group_clock();
        let folders_apart = !self.sort.mixed;
        let key = (
            Arc::as_ptr(&view) as usize,
            view.len(),
            self.sort.column,
            folders_apart,
            today.day,
        );
        if let Some(cached) = self
            .group_cache
            .0
            .borrow()
            .as_ref()
            .filter(|g| g.key == key)
        {
            return Some(Rc::clone(cached));
        }
        let (rows, row_of) = build::<false>(
            &view,
            self.sort.column,
            folders_apart,
            today,
            self.download_order(),
        );
        let groups = Rc::new(Groups { key, rows, row_of });
        *self.group_cache.0.borrow_mut() = Some(Rc::clone(&groups));
        Some(groups)
    }

    /// Number of rows in the list, including headers when grouping.
    pub(super) fn display_len(&self, items: usize) -> usize {
        self.groups().map_or(items, |g| g.rows.len())
    }

    /// Row of an item, for scrolling.
    pub(super) fn display_row(&self, ix: usize) -> usize {
        self.groups().map_or(ix, |g| g.row_of(ix))
    }

    /// Item at a row, for marquee selection. `None` for headers.
    pub(super) fn item_at_row(&self, row: usize) -> Option<usize> {
        match self.groups() {
            None => Some(row),
            Some(g) => match g.rows.get(row)? {
                Row::Item(ix) => Some(*ix),
                Row::Header { .. } => None,
            },
        }
    }

    /// Draws rows `range` when grouping. Headers draw themselves; runs of items use the normal
    /// rows.
    pub(super) fn render_grouped_rows(
        &mut self,
        groups: &Groups,
        range: std::ops::Range<usize>,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut out = Vec::with_capacity(range.len());
        let mut run: Option<std::ops::Range<usize>> = None;
        for row in range {
            match groups.rows.get(row) {
                Some(Row::Item(ix)) => {
                    run = Some(match run {
                        Some(r) if r.end == *ix => r.start..ix + 1,
                        Some(r) => {
                            out.extend(self.render_rows(r, focused, &[], cx));
                            *ix..ix + 1
                        }
                        None => *ix..ix + 1,
                    });
                }
                Some(Row::Header {
                    label,
                    start,
                    count,
                }) => {
                    if let Some(r) = run.take() {
                        out.extend(self.render_rows(r, focused, &[], cx));
                    }
                    out.push(self.group_header(row, label.clone(), *start, *count, None, cx));
                }
                None => {}
            }
        }
        if let Some(r) = run {
            out.extend(self.render_rows(r, focused, &[], cx));
        }
        out
    }

    /// Section header with label, count and a rule. Clicking selects the section.
    pub(super) fn group_header(
        &self,
        row: usize,
        label: SharedString,
        start: usize,
        count: usize,
        height: Option<gpui::Pixels>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .id(("group-header", row))
            .a11y_lazy(gpui::Role::Heading, || format!("{label} ({count})"))
            .aria_level(1)
            // Full width, and at least as wide as Details rows when they scroll sideways.
            .w_full()
            .when_some(self.cols, |d, c| d.min_w(c.row))
            .h(height.unwrap_or_else(|| self.row_height()))
            .px(theme::s_12())
            .flex()
            .items_end()
            .pb(theme::s_6())
            .gap(theme::s_8())
            .cursor_pointer()
            .rounded(theme::r_8())
            .hover(|s| s.bg(theme::wash()))
            // Keep the heading quieter than filenames.
            .child(
                div()
                    .flex_none()
                    .text_size(theme::fs_13())
                    .font_weight(theme::FW_STRONG)
                    .text_color(theme::text_muted())
                    .child(label),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(theme::fs_12())
                    .text_color(theme::text_subtle())
                    .child(arke_core::format::format_count(count)),
            )
            .child(div().flex_1().h(px(1.)).mb(crate::theme::scaled_px(6.)).bg(theme::line()))
            .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _: &gpui::MouseDownEvent, _, _| {
                // Don't start a marquee from a header.
                this.row_pressed = true;
            }))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                window.focus(&this.list_focus, cx);
                let Some(view) = this.view() else {
                    return;
                };
                // Ctrl adds to the existing selection.
                let mut names: Vec<std::sync::Arc<str>> = if event.modifiers().control {
                    this.selection.names().cloned().collect()
                } else {
                    Vec::new()
                };
                let end = (start + count).min(view.len());
                let roots_only = this.tree_expanding();
                names.extend(view[start.min(end)..end].iter()
                    .filter(|e| !roots_only || arke_core::tree::parent(&e.name).is_none())
                    .map(|e| Arc::clone(&e.name)));
                this.selection.select_names(names);
                this.selection
                    .set_cursor_name(view.get(start).map(|e| Arc::clone(&e.name)));
                this.cursor = Some(start);
                cx.notify();
            }))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_rows_break_at_groups_and_step_by_column() {
        // The locale is process-wide; every test that sets it uses English, the default.
        rust_i18n::set_locale("en");
        let today = Today {
            day: 20_000,
            offset: 0,
        };
        let mut entries = vec![Entry::new("docs", EntryKind::Dir, 0, None, 0)];
        for name in ["a1", "a2", "a3", "a4", "a5", "b1", "b2"] {
            entries.push(Entry::new(name, EntryKind::File, 1, None, 0));
        }
        let (rows, grid_index) = build::<true>(&entries, SortColumn::Name, true, today, None);
        assert_eq!(rows.len(), 3, "only the three section headings are allocated");
        assert!(grid_index.is_empty());
        let grid = GridGroups::new((0, entries.len(), SortColumn::Name, true, 0, 3), &rows, 3);
        // Folders 1 row, A two rows (3+2), B 1 row; a header slot before each section.
        let ranges: Vec<_> = grid.rows.iter().map(|(r, _)| r.clone()).collect();
        assert_eq!(ranges, [0..1, 1..4, 4..6, 6..8]);
        assert_eq!(grid.slots.len(), 3 + 4 * TILE_SLOTS);
        assert_eq!(grid.slot_of(0), 1);
        assert_eq!(grid.slot_of(5), 1 + TILE_SLOTS + 1 + TILE_SLOTS);
        // Down from a3 (column 2): the next row has only two items, so a5; then column 2 of B, b2.
        assert_eq!(grid.step(3, 1), 5);
        assert_eq!(grid.step(5, 1), 7);
        assert_eq!(grid.step(7, -1), 5);
        assert_eq!(grid.step(0, -1), 0);
        // Slots 2-3 (A's first row).
        let hit: Vec<_> = grid.rows_in_slots(6, 7).cloned().collect();
        assert_eq!(hit.len(), 1);
        assert_eq!(hit[0], 1..4);
    }
    use arke_core::EntryKind;
    use std::time::Duration;

    fn at(today: Today, days_ago: i64) -> SystemTime {
        let secs = today.day * 86_400 - today.offset + 12 * 3600 - days_ago * 86_400;
        SystemTime::UNIX_EPOCH + Duration::from_secs(u64::try_from(secs).unwrap())
    }

    #[test]
    fn download_dates_cover_every_band_and_cross_years() {
        let shell = crate::tests::FakeShell::default();
        let today = Today {
            day: days_from_civil(2026, 12, 24),
            offset: 0,
        };
        let dates = download_boundaries(today, &shell);
        for (ix, ago) in [0, 1, 2, 5, 20, 40, 400].into_iter().enumerate() {
            assert_eq!(dates.band(Some(at(today, ago))), ix);
        }
        assert_eq!(dates.band(None), 6);
        let monday = Today {
            day: days_from_civil(2024, 1, 1),
            offset: 0,
        };
        let dates = download_boundaries(monday, &shell);
        assert_eq!(dates.band(Some(at(monday, 1))), 1);
        assert_eq!(dates.band(Some(at(monday, 2))), 3);
        assert_eq!(dates.band(Some(at(monday, 8))), 6);
    }

    #[test]
    fn civil_dates_round_trip() {
        for (y, m, d) in [(1970, 1, 1), (2000, 2, 29), (2026, 11, 10), (2026, 12, 31)] {
            let days = days_from_civil(y, m, d);
            assert_eq!(year_month(days), (y, m));
        }
        assert_eq!(days_from_civil(1970, 1, 1), 0);
    }

    #[test]
    fn dates_fall_into_relative_buckets() {
        rust_i18n::set_locale("en");
        // 2026-11-10 is a Tuesday.
        let today = Today {
            day: days_from_civil(2026, 11, 10),
            offset: 8 * 3600,
        };
        let g = |ago| date_group(Some(at(today, ago)), today);
        assert_eq!(g(0), t!("group.today"));
        assert_eq!(g(1), t!("group.yesterday"));
        assert_eq!(g(3), t!("group.last_week"), "Nov 7 is last Saturday");
        assert_eq!(g(9), t!("group.this_month"));
        assert_eq!(g(20), t!("group.last_month"));
        assert_eq!(g(100), t!("group.this_year"));
        assert_eq!(g(400), t!("group.year", year = 2025));
    }

    #[test]
    fn runs_become_groups_with_counts() {
        rust_i18n::set_locale("en");
        let today = Today {
            day: 20_000,
            offset: 0,
        };
        let entries = vec![
            Entry::new("docs", EntryKind::Dir, 0, None, 0),
            Entry::new("apple.txt", EntryKind::File, 1, None, 0),
            Entry::new("avocado.txt", EntryKind::File, 1, None, 0),
            Entry::new("banana.txt", EntryKind::File, 1, None, 0),
            // A non-ASCII first letter falls into "Other".
            Entry::new("報告.docx", EntryKind::File, 1, None, 0),
        ];
        let (rows, row_of) = build::<false>(&entries, SortColumn::Name, true, today, None);
        let headers: Vec<(String, usize)> = rows
            .iter()
            .filter_map(|r| match r {
                Row::Header { label, count, .. } => Some((label.to_string(), *count)),
                Row::Item(_) => None,
            })
            .collect();
        assert_eq!(
            headers,
            [
                (arke_core::format::type_label(&entries[0]), 1),
                ("A".into(), 2),
                ("B".into(), 1),
                (t!("group.other").into_owned(), 1)
            ]
        );
        assert_eq!(rows.len(), entries.len() + 4);
        // Every item maps back to its row.
        for (ix, row) in row_of.iter().enumerate() {
            assert_eq!(rows[*row as usize], Row::Item(ix));
        }
    }
}
