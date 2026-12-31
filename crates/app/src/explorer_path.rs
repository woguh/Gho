//! Path bar: breadcrumbs, the › and "…" folder menus, and autocomplete while typing a path.
//!
//! - The bar sits in each pane's first row, between Up and the view buttons (see
//!   `explorer_topbar.rs`).
//! - A segment navigates; a click on the blank end of the bar starts editing (also Ctrl+L, Alt+D).
//! - A › between segments lists the folders in the level to its left (current one in bold) for
//!   jumping to siblings; the trailing › lists subfolders. The collapsed "…" lists the hidden
//!   levels. The menu opens under the bar, or above it when there is no room below.
//! - While typing, matching folders show below: Up/Down to pick, Tab to complete, Enter to go.
//!
//! Folder listing always runs on a background thread; results carry a request id and stale ones are
//! dropped.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use arke_core::NavKind;
use arke_core::entry::Entry;
use arke_core::filetype::FileKind;
use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, FocusHandle, KeyBinding, MouseDownEvent, Pixels,
    SharedString, Window, actions, anchored, canvas, deferred, div, point, prelude::*, px, svg,
};
use rust_i18n::t;

use super::{AppEvent, Explorer, kind_icon, spawn_thread};
use crate::a11y::A11yExt as _;
use crate::assets::Icon;
use crate::theme::{self, UiFont as _};

actions!(explorer, [PathUp, PathDown, PathAccept, PathClose]);

/// Empty space kept at the end of the path bar so there's always somewhere to click to edit the
/// path (the breadcrumbs collapse before eating into it).
fn path_blank_min() -> gpui::Pixels {
    crate::theme::scaled_px(40.)
}
/// How much more readily the levels above the current folder shrink than the current folder
/// itself, once collapsing levels into "…" isn't enough (a single very long name).
const CRUMBS_GIVE_WAY: f32 = 1000.;
/// Max autocomplete entries
const MAX_SUGGESTIONS: usize = 8;
/// Folder menu width
fn popup_w() -> gpui::Pixels {
    crate::theme::scaled_px(260.)
}
/// Room for the icon in front of the path.
fn lead_w() -> gpui::Pixels {
    theme::icon() + theme::s_12()
}
/// The › at the end of a level.
fn arrow_w() -> gpui::Pixels {
    theme::s_16()
}
/// Space around a level's name: before it, and between it and its ›.
fn name_pad() -> (gpui::Pixels, gpui::Pixels) {
    (theme::s_6(), theme::s_2())
}
/// Autocomplete never gets wider than this, however wide the bar is.
fn suggest_w() -> gpui::Pixels {
    crate::theme::scaled_px(460.)
}
fn popup_max_h() -> gpui::Pixels {
    crate::theme::scaled_px(360.)
}

pub(super) fn bind_keys(cx: &mut App) {
    let bar = Some("PathBar");
    let popup = Some("PathPopup");
    cx.bind_keys([
        KeyBinding::new("up", PathUp, bar),
        KeyBinding::new("down", PathDown, bar),
        KeyBinding::new("tab", PathAccept, bar),
        KeyBinding::new("up", PathUp, popup),
        KeyBinding::new("down", PathDown, popup),
        KeyBinding::new("enter", PathAccept, popup),
        KeyBinding::new("escape", PathClose, popup),
    ]);
}

/// Folder menu opened from › or "…".
pub(crate) struct PathPopup {
    /// What it opens under (logical pixels): the bar's height, from just left of the › pressed,
    /// so it flips above the bar rather than over it when there is no room below.
    control: Bounds<Pixels>,
    /// None while reading
    items: Option<Vec<(String, PathBuf)>>,
    /// The entry on the current path (in bold)
    current: Option<PathBuf>,
    /// The keyboard row, on the current entry until an arrow key moves it.
    highlighted: Option<usize>,
    /// Whether the keyboard row is lit: once an arrow key moved it, or when opened with the keys.
    /// Opened with the mouse, the row under the pointer is the only one lit.
    keyboard: bool,
    /// Opened from the trailing › (that button draws as open)
    tail: bool,
    request: u64,
    focus: FocusHandle,
    /// The window it is drawn in (`popup.rs`).
    popup: crate::popup::Single,
    scroll: gpui::ScrollHandle,
    wheel: crate::wheel_scroll::WheelScroll,
}

/// The › or "…" menu a press outside it closed: which one (`tail`, `current`) and where the press
/// was. The release of that press on the button that opened it would open it again; it stays
/// closed instead, as a menu does when its button is pressed again.
pub(crate) struct Dismissed {
    tail: bool,
    current: Option<PathBuf>,
    at: gpui::Point<Pixels>,
}

/// Autocomplete while typing a path.
#[derive(Default)]
pub(crate) struct Suggest {
    items: Vec<(String, PathBuf)>,
    highlighted: Option<usize>,
    /// The part of a name typed so far, lit in the names below.
    prefix: String,
    /// Last listed folder, so typing doesn't reread on every keystroke. Whole entries are kept
    /// (not just names) so the hidden rules are applied at match time and a "Show hidden items"
    /// toggle while typing takes effect without relisting.
    listed: Option<(PathBuf, Arc<Vec<Entry>>)>,
    request: u64,
}

/// Path bar bounds after layout (menus align to it).
pub(crate) type PathBounds = Rc<Cell<Bounds<Pixels>>>;
/// Width of the title bar slot holding the path bar and the drag area after it, after layout (the
/// breadcrumbs collapse to fit it).
pub(crate) type SlotWidth = Rc<Cell<Pixels>>;

fn next_request() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Everything in `dir`, or a server's shares for `\\nas` (no folder there to list). Blocks; call
/// from a background thread.
pub(super) fn list_blocking(
    fs: &dyn arke_core::Fs,
    probe: Option<&dyn arke_core::net::NetProbe>,
    dir: &Path,
) -> std::io::Result<Vec<Entry>> {
    if let Some((probe, server)) = probe.zip(arke_core::net::share_server(dir)) {
        return probe
            .shares(server)
            .map(|shares| arke_core::net::share_entries(&shares));
    }
    if let Some(Err(err)) = probe.and_then(|probe| probe.reconnect(dir)) {
        return Err(err);
    }
    fs.read_dir(dir)
        .map(|iter| iter.filter_map(Result::ok).collect())
}

/// Split input into the folder to list and the name prefix. `C:\Users\Pu` -> (`C:\Users\`, `Pu`).
fn split_input(base: &Path, text: &str) -> Option<(PathBuf, String)> {
    let text = text.trim().trim_matches('"').replace('/', "\\");
    if text.is_empty() {
        return None;
    }
    // Drive letter only: list the drive root.
    if text.len() == 2 && text.ends_with(':') {
        return Some((PathBuf::from(format!("{text}\\")), String::new()));
    }
    match text.rfind('\\') {
        Some(i) => {
            let dir = arke_core::path::resolve_input(base, &text[..=i])?;
            Some((dir, text[i + 1..].to_owned()))
        }
        None => Some((base.to_path_buf(), text)),
    }
}

/// Prefix matches first, then substring matches; exact matches are skipped (already typed).
///
/// `names` pairs each folder name with whether the list would hide it (see [`Entry::concealed`]).
/// Hidden folders are offered only when the typed prefix starts with `$` or `.` and the name starts
/// with it, so typing `$Win` still completes `$WinREAgent` the way File Explorer lets you type a
/// hidden name, while an empty or ordinary prefix never surfaces them.
fn matching<'a>(names: impl IntoIterator<Item = (&'a str, bool)>, prefix: &str) -> Vec<String> {
    let lower = prefix.to_lowercase();
    let reveal = lower.starts_with(['$', '.']);
    let mut starts: Vec<&str> = Vec::new();
    let mut contains: Vec<&str> = Vec::new();
    for (name, concealed) in names {
        let n = name.to_lowercase();
        if n == lower {
            continue;
        }
        if concealed {
            if reveal && n.starts_with(&lower) {
                starts.push(name);
            }
            continue;
        }
        if n.starts_with(&lower) {
            starts.push(name);
        } else if !lower.is_empty() && n.contains(&lower) {
            contains.push(name);
        }
    }
    starts
        .into_iter()
        .chain(contains)
        .take(MAX_SUGGESTIONS)
        .map(str::to_owned)
        .collect()
}

impl Explorer {
    // ───────────────────────── Folder menus (› and "…") ─────────────────────────

    /// List folders in `dir` in the background. Results go to `handle_path_folders`.
    /// Lists the folders in `dir` on a background thread. Hidden ones are kept: the › menu and
    /// autocomplete each apply the list's hidden rules when they use the result.
    fn list_folders(&self, dir: PathBuf, request: u64) {
        let fs = Arc::clone(&self.services.fs);
        let probe = self.services.shell.net_probe();
        let tx = self.events_tx.clone();
        spawn_thread("path-folders", move || {
            let mut folders: Vec<Entry> = list_blocking(&*fs, probe.as_deref(), &dir)
                .unwrap_or_default()
                .into_iter()
                .filter(Entry::is_dir_like)
                .collect();
            folders.sort_by(|a, b| arke_core::sort::natural_cmp(&a.sort_key, &b.sort_key));
            let _ = tx.send(AppEvent::PathFolders {
                request,
                dir,
                folders,
            });
        });
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "what the menu lists, where it opens and how it was opened"
    )]
    fn open_path_popup(
        &mut self,
        items: Option<Vec<(String, PathBuf)>>,
        current: Option<PathBuf>,
        tail: bool,
        at: Pixels,
        keys: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> u64 {
        let request = next_request();
        let bar = self.path_bounds.get();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let highlighted = items
            .as_ref()
            .and_then(|items| items.iter().position(|(_, p)| Some(p) == current.as_ref()));
        self.path_popup = Some(PathPopup {
            scroll: Default::default(),
            wheel: Default::default(),
            control: Bounds::from_corners(
                point(at - theme::s_8(), bar.top()),
                point(at + theme::s_8(), bar.bottom()),
            ),
            items,
            current,
            highlighted,
            keyboard: keys,
            tail,
            request,
            focus,
            popup: crate::popup::Single::new(),
        });
        cx.notify();
        request
    }

    /// › clicked (with the keys: `keys`): list folders in `dir` with `current` in bold.
    pub(crate) fn show_folders(
        &mut self,
        dir: PathBuf,
        current: Option<PathBuf>,
        at: Pixels,
        keys: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tail = current.is_none();
        let request = self.open_path_popup(None, current, tail, at, keys, window, cx);
        self.list_folders(dir, request);
    }

    /// Whether click `e` on the button of the menu (`tail`, `current`) releases the press that just
    /// closed that same menu: then it stays closed.
    fn reopens_dismissed(&mut self, tail: bool, current: Option<&Path>, e: &ClickEvent) -> bool {
        let dismissed = self.path_popup_dismissed.take();
        match (dismissed, e) {
            (Some(d), ClickEvent::Mouse(click)) => {
                d.tail == tail && d.current.as_deref() == current && d.at == click.down.position
            }
            _ => false,
        }
    }

    pub(super) fn close_path_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.path_popup.take().is_some() {
            window.focus(&self.list_focus, cx);
            cx.notify();
        }
    }

    pub(super) fn handle_path_folders(
        &mut self,
        request: u64,
        dir: &Path,
        folders: Vec<Entry>,
        cx: &mut Context<Self>,
    ) {
        let show_hidden = self.show_hidden;
        if let Some(popup) = self.path_popup.as_mut().filter(|p| p.request == request) {
            // Same rules as the list, so protected system folders and dot folders follow their
            // settings here too.
            let items: Vec<(String, PathBuf)> = folders
                .iter()
                .filter(|e| !e.concealed(show_hidden))
                .map(|e| {
                    let name = e.name.to_string();
                    let path = dir.join(&name);
                    (name, path)
                })
                .collect();
            popup.highlighted = items
                .iter()
                .position(|(_, p)| Some(p) == popup.current.as_ref());
            popup.items = Some(items);
            cx.notify();
        } else if self.suggest.request == request {
            self.suggest.listed = Some((dir.to_path_buf(), Arc::new(folders)));
            self.refresh_suggestions(cx);
        }
    }

    fn popup_go(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let target = self
            .path_popup
            .as_ref()
            .and_then(|p| p.items.as_ref()?.get(ix).map(|(_, path)| path.clone()));
        self.close_path_popup(window, cx);
        if let Some(target) = target {
            self.navigate(target, NavKind::New, cx);
        }
    }

    // ───────────────────────── Autocomplete ─────────────────────────

    /// Input changed: filter the cached listing right away, or list in the background if not
    /// cached.
    pub(super) fn refresh_suggestions(&mut self, cx: &mut Context<Self>) {
        let text = self.path_input.read(cx).text().to_owned();
        let expanded = self.services.shell.expand_env(&text);
        let base = self
            .display_path()
            .map_or_else(|| PathBuf::from("C:\\"), Path::to_path_buf);
        let Some((dir, prefix)) = split_input(&base, &expanded) else {
            self.suggest.items.clear();
            self.suggest.highlighted = None;
            cx.notify();
            return;
        };
        match &self.suggest.listed {
            Some((listed, folders)) if *listed == dir => {
                let show_hidden = self.show_hidden;
                let names = folders.iter().map(|e| (&*e.name, e.concealed(show_hidden)));
                self.suggest.items = matching(names, &prefix)
                    .into_iter()
                    .map(|n| {
                        let path = dir.join(&n);
                        (n, path)
                    })
                    .collect();
                self.suggest.highlighted = None;
                self.suggest.prefix = prefix;
            }
            _ => {
                self.suggest.items.clear();
                self.suggest.highlighted = None;
                self.suggest.request = next_request();
                self.list_folders(dir, self.suggest.request);
            }
        }
        cx.notify();
    }

    pub(super) fn clear_suggestions(&mut self) {
        self.suggest.items.clear();
        self.suggest.highlighted = None;
        self.suggest.request = 0;
    }

    /// Selected suggestion (Enter goes there).
    pub(super) fn chosen_suggestion(&self) -> Option<PathBuf> {
        let ix = self.suggest.highlighted?;
        self.suggest.items.get(ix).map(|(_, p)| p.clone())
    }

    /// Tab: complete the selected suggestion (or the first) and append `\` for the next level.
    fn complete_suggestion(&mut self, cx: &mut Context<Self>) {
        let ix = self.suggest.highlighted.unwrap_or(0);
        let Some((_, path)) = self.suggest.items.get(ix).cloned() else {
            return;
        };
        let mut text = path.display().to_string();
        if !text.ends_with('\\') {
            text.push('\\');
        }
        // Completes what was typed: Ctrl+Z takes it back to that.
        self.path_input
            .update(cx, |input, cx| input.replace_text(text, cx));
        self.refresh_suggestions(cx);
    }

    // ───────────────────────── Keyboard ─────────────────────────

    fn move_path_highlight(&mut self, forward: bool, cx: &mut Context<Self>) {
        let (len, current) = match &self.path_popup {
            Some(p) => (p.items.as_ref().map_or(0, Vec::len), p.highlighted),
            None => (self.suggest.items.len(), self.suggest.highlighted),
        };
        if len == 0 {
            return;
        }
        let next = match (current, forward) {
            (None, true) => 0,
            (None, false) => len - 1,
            (Some(i), true) => (i + 1) % len,
            (Some(i), false) => (i + len - 1) % len,
        };
        match self.path_popup.as_mut() {
            Some(p) => {
                p.highlighted = Some(next);
                p.keyboard = true;
            }
            None => self.suggest.highlighted = Some(next),
        }
        cx.notify();
    }

    pub(super) fn path_up(&mut self, _: &PathUp, _: &mut Window, cx: &mut Context<Self>) {
        self.move_path_highlight(false, cx);
    }

    pub(super) fn path_down(&mut self, _: &PathDown, _: &mut Window, cx: &mut Context<Self>) {
        self.move_path_highlight(true, cx);
    }

    pub(super) fn path_accept(
        &mut self,
        _: &PathAccept,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.path_popup.as_ref().and_then(|p| p.highlighted) {
            Some(ix) => self.popup_go(ix, window, cx),
            None if self.path_popup.is_none() => self.complete_suggestion(cx),
            None => {}
        }
    }

    pub(super) fn path_close(
        &mut self,
        _: &PathClose,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_path_popup(window, cx);
    }

    // ───────────────────────── Rendering ─────────────────────────

    /// Segments to draw (index, name and path; None is the collapsed "…"), total count, and the
    /// collapsed segments.
    ///
    /// The whole path shows whenever it fits; only when it doesn't do levels collapse into "…",
    /// from the middle outwards (see [`super::layout::collapse_crumbs`]), keeping the drive and
    /// the current folder.
    #[allow(
        clippy::type_complexity,
        reason = "crumbs with their collapsed levels, taken apart right at the call"
    )]
    fn shown_crumbs(
        &self,
        compact: bool,
        window: &Window,
    ) -> (
        Vec<(usize, Option<(String, PathBuf)>)>,
        usize,
        Vec<(String, PathBuf)>,
    ) {
        let mut crumbs = self
            .display_path()
            .map_or_default(arke_core::path::breadcrumbs);
        // A renamed drive or network place shows its name.
        for (label, path) in &mut crumbs {
            if let Some(name) = crate::place_names::shown_name(&self.place_names, path) {
                *label = name;
            }
        }
        let total = crumbs.len();
        // Too narrow even for "… › current folder" (a split pane in a small window): just the
        // current folder. Up still goes up.
        let slot = self.path_slot.get();
        if compact && total > 1 && slot > px(0.) && slot < theme::scaled_px(140.) {
            let hidden = crumbs[..total - 1].to_vec();
            let current = crumbs.into_iter().last();
            return (vec![(total - 1, current)], total, hidden);
        }
        let Some(hide) = self.crumbs_to_hide(&crumbs, compact, window) else {
            let shown = crumbs
                .into_iter()
                .enumerate()
                .map(|(i, c)| (i, Some(c)))
                .collect();
            return (shown, total, Vec::new());
        };
        let hidden = crumbs[hide.clone()].to_vec();
        let mut shown = Vec::with_capacity(total - hidden.len() + 1);
        for (i, crumb) in crumbs.into_iter().enumerate() {
            if i == hide.start {
                shown.push((i, None));
            }
            if !hide.contains(&i) {
                shown.push((i, Some(crumb)));
            }
        }
        (shown, total, hidden)
    }

    /// Tests: the labels of the breadcrumbs as drawn.
    #[cfg(test)]
    pub(crate) fn crumb_labels_for_test(&self, window: &Window) -> Vec<String> {
        let (shown, ..) = self.shown_crumbs(false, window);
        shown
            .into_iter()
            .filter_map(|(_, crumb)| crumb.map(|(label, _)| label))
            .collect()
    }

    /// Levels to collapse so the breadcrumbs fit the path bar as laid out on the last frame
    /// (`None`: everything fits, or the bar hasn't been measured yet). `compact`: the bar is
    /// shrunk for the search box, so only the current folder shows.
    fn crumbs_to_hide(
        &self,
        crumbs: &[(String, PathBuf)],
        compact: bool,
        window: &Window,
    ) -> Option<std::ops::Range<usize>> {
        let slot = self.path_slot.get();
        if slot <= px(0.) {
            return None;
        }
        // Shrunk for the search box: just "… › current folder".
        if compact && crumbs.len() > 1 {
            return Some(0..crumbs.len() - 1);
        }
        // The bar's padding, the icon in front and the blank area for clicking to edit.
        let avail = slot - theme::s_4() * 2. - lead_w() - path_blank_min();
        let text_w = |text: &str, size: Pixels, weight: gpui::FontWeight| {
            super::top_bar::text_width(text, size, weight, window)
        };
        let (before, after) = name_pad();
        let around = before + after + arrow_w();
        let last = crumbs.len().saturating_sub(1);
        let widths: Vec<Pixels> = crumbs
            .iter()
            .enumerate()
            .map(|(i, (label, _))| {
                // Match the breadcrumb text style when measuring truncation.
                let weight = if i == last {
                    theme::FW_STRONG
                } else {
                    gpui::FontWeight::NORMAL
                };
                text_w(label, theme::fs_14(), weight) + around
            })
            .collect();
        let more = text_w("…", theme::fs_14(), gpui::FontWeight::NORMAL) + around;
        super::layout::collapse_crumbs(&widths, avail, more)
    }

    /// The path bar's slot in the pane row: the bar fills it. `compact`: the slot is narrow, so it
    /// shows only the current folder.
    pub(super) fn render_path_slot(
        &mut self,
        compact: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let slot = Rc::clone(&self.path_slot);
        // The breadcrumbs collapse based on this width: when it changes, draw once more with the
        // new value (the slot's width doesn't depend on its content, so this settles at once).
        let capture = canvas(
            move |b, window, _| {
                if slot.replace(b.size.width) != b.size.width {
                    crate::motion::redraw_after(window);
                }
            },
            |_, (), _, _| {},
        )
        .absolute()
        .size_full();
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .child(capture)
            .child(self.render_path_bar(compact, window, cx))
            .into_any_element()
    }

    fn render_path_bar(
        &mut self,
        compact: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let bounds = Rc::clone(&self.path_bounds);
        // Menus and autocomplete line up with the bar: draw once more when it moves or resizes.
        let capture = canvas(
            move |b, window, _| {
                if bounds.replace(b) != b {
                    crate::motion::redraw_after(window);
                }
            },
            |_, (), _, _| {},
        )
        // Pinned to the corner: without insets it starts inside the bar's padding, and the
        // suggestions under the bar sat that far right of it.
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        let bar = div()
            .id("path-bar")
            .debug_selector(|| "path-bar".to_owned())
            .a11y(gpui::Role::Toolbar, t!("a11y.address"))
            .relative()
            .flex_1()
            .min_w_0()
            .h(theme::h_ctl())
            .flex()
            .items_center()
            .px(theme::s_4())
            .rounded(theme::r_8())
            .bg(theme::wash())
            .border_1()
            .border_color(theme::clear())
            .child(capture)
            .when(!compact || self.editing_path, |d| d.child(self.path_lead(cx)));
        if self.editing_path {
            return bar
                .bg(theme::surface())
                .border_color(theme::signal_line())
                .key_context("PathBar")
                .on_action(cx.listener(Self::path_up))
                .on_action(cx.listener(Self::path_down))
                .on_action(cx.listener(Self::path_accept))
                // A press anywhere else ends editing, as clicking the list does, even on parts that
                // don't take focus (header rows, the sidebar, the title row). Not while the input's
                // own edit menu is open: that press is for the menu.
                .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    if this.editing_path && !this.path_input.read(cx).menu_open() {
                        this.stop_edit_path(window, cx);
                    }
                }))
                .child(div().flex_1().min_w_0().child(self.path_input.clone()))
                .into_any_element();
        }
        let crumbs = self.crumb_elements(compact, window, cx);
        // No outline of its own under the pointer: the level pointed at has one.
        bar.cursor_text()
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.start_edit_path(window, cx);
            }))
            // Right click: copy address, copy path, edit address, clear history
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(|this, e: &gpui::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_path_menu(None, e.position, window, cx);
                }),
            )
            .child(div().flex().items_center().min_w_0().children(crumbs))
            // The blank end: a click edits the path. Tooltip only here, so it doesn't cover the
            // menus from segments and ›.
            .child(
                div()
                    .id("path-blank")
                    .debug_selector(|| "path-blank".to_owned())
                    .a11y_button(t!("path.edit_tip"))
                    .flex_1()
                    .min_w(if compact { theme::s_8() } else { path_blank_min() })
                    .h_full()
                    .tooltip(|_, cx| {
                        cx.new(|_| crate::workspace::Tooltip(t!("path.edit_tip").into_owned().into()))
                            .into()
                    }),
            )
            .into_any_element()
    }

    /// The icon in front of the path, the same while it is typed so nothing jumps: the one the
    /// sidebar has for this place (Desktop, a drive, ...), otherwise a folder,
    /// in the color and with the symbol it was given there.
    fn path_lead(&self, cx: &App) -> gpui::Div {
        let path = self.display_path();
        let place = path.and_then(|path| self.places.iter().find(|p| p.path == path));
        let icon = match (place, path.filter(|p| p.parent().is_none())) {
            (Some(place), _) => crate::workspace::place_icon(place.kind),
            (None, Some(root)) if root.to_string_lossy().starts_with(r"\\") => Icon::NetDrive,
            (None, Some(_)) => Icon::Drive,
            (None, None) => Icon::Folder,
        };
        let icon = match (icon, path) {
            (Icon::Folder, Some(path)) => crate::folder_look::shown(path, cx).draw(theme::icon()),
            _ => crate::assets::tinted(icon, theme::icon(), theme::text_muted()),
        };
        div()
            .flex_none()
            .w(lead_w())
            .flex()
            .justify_center()
            .child(icon)
    }

    /// The levels of the path. A level is its name and the › that lists what is in it: one shape
    /// under the pointer, two things to press.
    fn crumb_elements(
        &self,
        compact: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let (shown, total, hidden) = self.shown_crumbs(compact, window);
        let last = total.saturating_sub(1);
        let popup_parent = self.path_popup.as_ref().and_then(|p| p.current.clone());
        // Where each › leads: the level drawn after it (for "…", the first one it hides).
        let next: Vec<Option<(usize, PathBuf)>> = shown
            .iter()
            .skip(1)
            .map(|(i, crumb)| {
                let path = crumb.as_ref().or_else(|| hidden.first()).map(|(_, p)| p.clone())?;
                Some((*i, path))
            })
            .chain([None])
            .collect();
        shown
            .into_iter()
            .zip(next)
            .map(|((i, crumb), next)| {
                let is_last = i == last;
                let (open, arrow) = match next {
                    // The folders in this level, with the one the path goes through highlighted.
                    Some((next, here)) => {
                        let open = popup_parent.as_ref() == Some(&here);
                        let arrow = chevron_button(("crumb-sep", next), open).on_click(cx.listener(
                            move |this, e: &ClickEvent, window, cx| {
                                cx.stop_propagation();
                                if !this.reopens_dismissed(false, Some(&here), e)
                                    && let Some(parent) = here.parent().map(Path::to_path_buf)
                                {
                                    this.show_folders(
                                        parent,
                                        Some(here.clone()),
                                        e.position().x,
                                        e.is_keyboard(),
                                        window,
                                        cx,
                                    );
                                }
                            },
                        ));
                        (open, Some(arrow))
                    }
                    // Left out while the bar is shrunk.
                    None if compact => (false, None),
                    None => {
                        let open = self.path_popup.as_ref().is_some_and(|p| p.tail);
                        let arrow = self.display_path().map(Path::to_path_buf).map(|dir| {
                            chevron_button("crumb-tail", open).on_click(cx.listener(
                                move |this, e: &ClickEvent, window, cx| {
                                    cx.stop_propagation();
                                    if this.reopens_dismissed(true, None, e) {
                                        return;
                                    }
                                    this.show_folders(
                                        dir.clone(),
                                        None,
                                        e.position().x,
                                        e.is_keyboard(),
                                        window,
                                        cx,
                                    );
                                },
                            ))
                        });
                        (open, arrow)
                    }
                };
                // Every level can shrink, so a name too long for the bar truncates instead of
                // running over what's next to it; the current folder gives way last. The "…"
                // never shrinks: squeezed, it would leave a stray ›.
                let shrink = match crumb {
                    None => 0.,
                    Some(_) if is_last => 1.,
                    Some(_) => CRUMBS_GIVE_WAY,
                };
                let piece = match crumb {
                    // Collapsed levels: list them for direct jumps.
                    None => more_piece(i, hidden.clone(), cx),
                    Some((label, target)) => crumb_piece(i, label, target, is_last, cx),
                };
                let level = div()
                    .id(("crumb-level", i))
                    .debug_selector(move || format!("crumb-{i}"))
                    .relative()
                    .h(theme::s_24())
                    .flex()
                    .items_center()
                    .min_w_0()
                    .flex_shrink(shrink)
                    .rounded(theme::r_8());
                // The level whose folders are listed stays lit.
                let level = if open {
                    level.bg(theme::wash())
                } else {
                    crate::liquid_glass::hover(level, theme::r_8())
                };
                level.child(piece).children(arrow).into_any_element()
            })
            .collect()
    }

    /// Overlays below the path bar: the › folder menu or autocomplete while typing.
    pub(super) fn render_path_overlays(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.path_popup.is_some() {
            return self.render_path_popup(window, cx);
        }
        if self.editing_path && !self.suggest.items.is_empty() {
            return Some(self.render_suggestions(cx));
        }
        None
    }

    /// The › folder menu is drawn in a window of its own (`popup.rs`); what stays here is its
    /// keys and focus, and closing it on a press anywhere in the window.
    fn render_path_popup(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let popup = self.path_popup.as_mut()?;
        let control = crate::popup::rect_to_screen(window, popup.control);
        popup.popup.ensure(
            || crate::popup::Anchor::Below {
                control,
                align_right: false,
            },
            |this: &mut Self| this.path_popup.as_mut().map(|p| &mut p.popup),
            Self::path_popup_panel,
            Self::close_path_popup,
            window,
            cx,
        );
        Some(
            div()
                .absolute()
                .size_0()
                .key_context("PathPopup")
                .track_focus(&popup.focus)
                .on_action(cx.listener(Self::path_up))
                .on_action(cx.listener(Self::path_down))
                .on_action(cx.listener(Self::path_accept))
                .on_action(cx.listener(Self::path_close))
                .on_mouse_down_out(cx.listener(|this, e: &MouseDownEvent, window, cx| {
                    this.path_popup_dismissed = this.path_popup.as_ref().map(|p| Dismissed {
                        tail: p.tail,
                        current: p.current.clone(),
                        at: e.position,
                    });
                    this.close_path_popup(window, cx);
                }))
                .into_any_element(),
        )
    }

    /// The › folder menu's panel, drawn in its own window.
    fn path_popup_panel(
        &mut self,
        _: Pixels,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let popup = self.path_popup.as_ref()?;
        let owner = popup.popup.owner();
        let body: AnyElement = match &popup.items {
            None => note(t!("info.loading").into_owned()),
            Some(items) if items.is_empty() => note(t!("path.no_folders").into_owned()),
            Some(items) => {
                let list = div()
                    .id("path-popup-list")
                    .flex()
                    .flex_col()
                    .max_h(popup_max_h())
                    .overflow_y_scroll()
                    .track_scroll(&popup.scroll)
                    .children(items.iter().enumerate().map(|(ix, (name, path))| {
                        let current = popup.current.as_ref() == Some(path);
                        folder_row(
                            ("path-popup-row", ix),
                            name.clone(),
                            popup.keyboard && popup.highlighted == Some(ix),
                            current,
                            "",
                        )
                        .on_click(crate::popup::listener_in(
                            owner,
                            cx,
                            move |this, _: &ClickEvent, window, cx| {
                                this.popup_go(ix, window, cx);
                            },
                        ))
                    }));
                let (list, capture) = popup.wheel.bind(list, popup.scroll.clone(), false);
                div()
                    .relative()
                    .child(list)
                    .child(capture)
                    .into_any_element()
            }
        };
        Some(crate::motion::appear(
            menu_panel("path-popup")
                .relative()
                .child(crate::liquid_glass::popup_pane(theme::r_12()))
                .w(popup_w()).child(body),
            "path-popup-appear",
            0.,
            -crate::motion::NUDGE,
        ))
    }

    fn render_suggestions(&self, cx: &mut Context<Self>) -> AnyElement {
        let bar = self.path_bounds.get();
        let rows = self
            .suggest
            .items
            .iter()
            .enumerate()
            .map(|(ix, (name, path))| {
                let path = path.clone();
                folder_row(
                    ("path-suggest", ix),
                    name.clone(),
                    self.suggest.highlighted == Some(ix),
                    false,
                    &self.suggest.prefix,
                )
                // Navigate on mouse down; on click the input has already lost focus and the list is
                // gone.
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        this.stop_edit_path(window, cx);
                        this.navigate(path.clone(), NavKind::New, cx);
                    }),
                )
            });
        deferred(
            anchored()
                .position(point(bar.left(), bar.bottom() + theme::s_4()))
                .snap_to_window_with_margin(theme::s_8())
                .child(crate::motion::appear(
                    menu_panel("path-suggest-panel")
                        .bg(theme::overlay())
                        .w(bar.size.width.min(suggest_w()).max(popup_w()))
                        .children(rows)
                        .child(
                            div()
                                .mt(theme::s_4())
                                .mx(theme::s_12())
                                .pt(theme::s_6())
                                .pb(theme::s_4())
                                .border_t_1()
                                .border_color(theme::line())
                                .flex()
                                .items_center()
                                .gap(theme::s_12())
                                .text_size(theme::fs_12())
                                .text_color(theme::text_subtle())
                                .child(key_hint("↑↓", t!("path.hint_choose")))
                                .child(key_hint("Tab", t!("path.hint_complete")))
                                .child(key_hint("Enter", t!("path.hint_go"))),
                        ),
                    "path-suggest-appear",
                    0.,
                    -crate::motion::NUDGE,
                )),
        )
        .with_priority(1)
        .into_any_element()
    }
}

/// The collapsed "…": click to list the hidden levels and jump to one.
fn more_piece(i: usize, hidden: Vec<(String, PathBuf)>, cx: &mut Context<Explorer>) -> AnyElement {
    div()
        .id(("crumb-more", i))
        .a11y_button(t!("a11y.more_folders"))
        .flex_none()
        .h_full()
        .flex()
        .items_center()
        .pl(name_pad().0)
        .pr(name_pad().1)
        .cursor_pointer()
        .text_color(theme::text_muted())
        .hover(|s| s.text_color(theme::text()))
        .child("…")
        .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
            cx.stop_propagation();
            if this.reopens_dismissed(false, None, e) {
                return;
            }
            this.open_path_popup(
                Some(hidden.clone()),
                None,
                false,
                e.position().x,
                e.is_keyboard(),
                window,
                cx,
            );
        }))
        .into_any_element()
}

fn crumb_piece(
    i: usize,
    label: String,
    target: PathBuf,
    is_last: bool,
    cx: &mut Context<Explorer>,
) -> AnyElement {
    // Hovering here during a drag opens it after a delay (see `spring.rs`).
    let spring_key = format!("crumb:{}", target.display());
    let spring_bar = crate::spring::bar(&spring_key, cx);
    let me = cx.entity().downgrade();
    div()
        .id(("crumb", i))
        .a11y_lazy(gpui::Role::Link, || label.clone())
        .relative()
        .h_full()
        .line_height(theme::s_24())
        .pl(name_pad().0)
        .pr(name_pad().1)
        .rounded(theme::r_8())
        .cursor_pointer()
        .whitespace_nowrap()
        // When space runs out earlier segments truncate first; the current folder truncates last.
        .min_w_0()
        .truncate()
        .when(is_last, |d| {
            d.font_weight(theme::FW_STRONG).text_color(theme::text())
        })
        .when(!is_last, |d| {
            d.text_color(theme::text_muted()).hover(|s| s.text_color(theme::text()))
        })
        .active(|s| s.bg(theme::signal_wash()))
        .can_drop({
            let check = target.clone();
            move |value, _, cx| super::accepts_drop(value, &check, cx)
        })
        .drag_over::<super::DraggedFiles>(|s, _, _, _| s.bg(theme::signal_wash()))
        .on_drag_move({
            let dest = target.clone();
            move |e: &gpui::DragMoveEvent<super::DraggedFiles>, window, cx| {
                super::report_drop_target(&dest, e, cx);
                // No need to open the current folder again.
                if !is_last {
                    crate::spring::hover(
                        spring_key.clone(),
                        crate::spring::Action::Open(dest.clone()),
                        crate::spring::Target::Explorer(me.clone()),
                        e,
                        window,
                        cx,
                    );
                }
            }
        })
        .on_drop({
            let dest = target.clone();
            move |dragged: &super::DraggedFiles, window, cx| {
                super::drop_into(dragged, dest.clone(), window, cx);
            }
        })
        .child(label)
        .children(spring_bar)
        // Middle click opens it in a tab behind this one, right click offers more for it.
        .on_mouse_down(gpui::MouseButton::Middle, {
            let path = target.clone();
            cx.listener(move |_, _: &gpui::MouseDownEvent, _, cx| {
                cx.stop_propagation();
                cx.emit(super::ExplorerEvent::OpenInNewTab {
                    path: path.clone(),
                    activate: false,
                });
            })
        })
        .on_mouse_down(gpui::MouseButton::Right, {
            let path = target.clone();
            cx.listener(move |this, e: &gpui::MouseDownEvent, window, cx| {
                cx.stop_propagation();
                this.open_path_menu(Some(path.clone()), e.position, window, cx);
            })
        })
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
            cx.stop_propagation();
            this.navigate(target.clone(), NavKind::New, cx);
        }))
        .into_any_element()
}

/// The › after a level: lists its folders, and points down while they are shown.
fn chevron_button(id: impl Into<gpui::ElementId>, open: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .a11y_button(t!("a11y.subfolders"))
        .aria_expanded(open)
        .group("crumb-arrow")
        .relative()
        .flex_none()
        .w(arrow_w())
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .rounded(theme::r_8())
        .cursor_pointer()
        .when(!open, |d| d.hover(|s| s.bg(theme::wash_strong())))
        .active(|s| s.bg(theme::signal_wash()))
        .child(
            svg()
                .path(Icon::ChevronRight.path())
                .size(theme::s_12())
                .text_color(if open {
                    theme::text()
                } else {
                    theme::text_subtle()
                })
                .group_hover("crumb-arrow", |s| s.text_color(theme::text()))
                .with_transformation(gpui::Transformation::rotate(gpui::radians(if open {
                    std::f32::consts::FRAC_PI_2
                } else {
                    0.
                }))),
        )
}

fn menu_panel(id: &'static str) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .role(gpui::Role::Menu)
        .occlude()
        .flex()
        .flex_col()
        .py(theme::s_4())
        .rounded(theme::r_12())
        .shadow(theme::elev_float())
        .ui_font()
        .text_size(theme::fs_14())
        .text_color(theme::text())
}

fn folder_row(
    id: impl Into<gpui::ElementId>,
    name: String,
    highlighted: bool,
    current: bool,
    typed: &str,
) -> gpui::Stateful<gpui::Div> {
    let lit = typed_part(&name, typed).map(|range| {
        let style = gpui::HighlightStyle {
            color: Some(theme::signal().into()),
            ..gpui::HighlightStyle::default()
        };
        (range, style)
    });
    div()
        .id(id)
        .a11y_lazy(gpui::Role::MenuItem, || name.clone())
        .when(
            highlighted,
            gpui::StatefulInteractiveElement::aria_active_descendant,
        )
        .h(theme::s_32())
        .mx(theme::s_4())
        .px(theme::s_8())
        .flex()
        .flex_none()
        .items_center()
        .gap(theme::s_8())
        .rounded(theme::r_8())
        .cursor_pointer()
        .when(highlighted, |d| d.bg(theme::wash_strong()))
        .when(!highlighted, |d| d.hover(|s| s.bg(theme::wash())))
        .child(kind_icon(FileKind::Folder, theme::icon()))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .when(current, |d| d.font_weight(theme::FW_STRONG))
                .child(gpui::StyledText::new(name).with_highlights(lit)),
        )
}

/// Where `typed` is in `name`, ignoring case. None when lowercasing moves the letters around.
fn typed_part(name: &str, typed: &str) -> Option<std::ops::Range<usize>> {
    let lower = name.to_lowercase();
    let typed = typed.to_lowercase();
    if typed.is_empty() || lower.len() != name.len() {
        return None;
    }
    let at = lower.find(&typed)?;
    let range = at..at + typed.len();
    name.get(range.clone()).map(|_| range)
}

/// A key and what it does, under the suggestions.
fn key_hint(key: &'static str, does: std::borrow::Cow<'static, str>) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap(theme::s_4())
        .child(super::view::kbd(key))
        .child(SharedString::from(does))
}

fn note(text: String) -> AnyElement {
    div()
        .px(theme::s_12())
        .py(theme::s_6())
        .text_size(theme::fs_12())
        .text_color(theme::text_subtle())
        .child(text)
        .into_any_element()
}

#[cfg(test)]
impl Explorer {
    /// Tests: the open › menu's place on the screen, its keyboard row and whether that is lit.
    pub(crate) fn path_popup_for_test(
        &self,
    ) -> Option<(Option<crate::popup::ScreenRect>, Option<usize>, bool)> {
        let popup = self.path_popup.as_ref()?;
        Some((popup.popup.placed(), popup.highlighted, popup.keyboard))
    }

    /// Tests: where the path bar was drawn.
    pub(crate) fn path_bar_bounds_for_test(&self) -> Bounds<Pixels> {
        self.path_bounds.get()
    }

    /// Tests: current autocomplete entries.
    pub(crate) fn suggestion_names(&self) -> Vec<String> {
        self.suggest.items.iter().map(|(n, _)| n.clone()).collect()
    }

    /// Tests: the search box's input.
    pub(crate) fn filter_input_for_test(&self) -> gpui::Entity<crate::text_input::TextInput> {
        self.filter_input.clone()
    }

    /// Tests: path input text.
    #[cfg(test)]
    pub(crate) fn path_input_for_test(&self) -> gpui::Entity<crate::text_input::TextInput> {
        self.path_input.clone()
    }

    pub(crate) fn path_text(&self, cx: &App) -> String {
        self.path_input.read(cx).text().to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_typed_part_of_a_name_is_found_whatever_its_case() {
        assert_eq!(super::typed_part("Program Files", "pro"), Some(0..3));
        assert_eq!(super::typed_part("My Files", "FILE"), Some(3..7));
        assert_eq!(super::typed_part("Été", "é"), Some(0..2));
        assert_eq!(super::typed_part("İx", "x"), None);
        assert_eq!(super::typed_part("Games", ""), None);
    }

    #[test]
    fn splits_typed_paths() {
        let base = Path::new(r"C:\home");
        assert_eq!(
            split_input(base, r"C:\Users\al"),
            Some((PathBuf::from(r"C:\Users\"), "al".to_owned()))
        );
        assert_eq!(
            split_input(base, "D:"),
            Some((PathBuf::from(r"D:\"), String::new()))
        );
        assert_eq!(
            split_input(base, "docs"),
            Some((PathBuf::from(r"C:\home"), "docs".to_owned()))
        );
        assert_eq!(split_input(base, "  "), None);
    }

    #[test]
    fn prefix_matches_come_first() {
        let names = ["Downloads", "Documents", "My Docs", "docs"].map(|n| (n, false));
        assert_eq!(
            matching(names, "do"),
            ["Downloads", "Documents", "docs", "My Docs"]
        );
        // Exact matches are skipped (already typed).
        assert_eq!(matching(names, "docs"), ["My Docs"]);
        assert_eq!(matching(names, "").len(), 4);
    }

    #[test]
    fn hidden_folders_need_a_typed_hidden_prefix() {
        // (name, hidden under the list's current rules)
        let names = [
            ("$Recycle.Bin", true),
            ("$WinREAgent", true),
            ("$Visible", false),
            (".git", true),
            ("ProgramData", true),
            ("Program Files", false),
            ("Windows", false),
        ];
        // Nothing typed or an ordinary prefix: hidden folders stay out, as in the list.
        assert_eq!(
            matching(names, ""),
            ["$Visible", "Program Files", "Windows"]
        );
        assert_eq!(matching(names, "pro"), ["Program Files"]);
        // A substring match never reveals a hidden folder.
        assert!(matching(names, "data").is_empty());
        // Typing the start of a hidden name that begins with $ or . completes it.
        assert_eq!(matching(names, "$win"), ["$WinREAgent"]);
        assert_eq!(
            matching(names, "$"),
            ["$Recycle.Bin", "$WinREAgent", "$Visible"]
        );
        assert_eq!(matching(names, ".g"), [".git"]);
    }

    #[test]
    fn hidden_rules_follow_the_list() {
        use arke_core::entry::EntryKind;
        // Hidden, and Hidden + System (protected), as Windows reports them.
        let hidden = Entry::new("ProgramData", EntryKind::Dir, 0, None, 0x2);
        let protected = Entry::new("System Volume Information", EntryKind::Dir, 0, None, 0x6);
        let plain = Entry::new("Users", EntryKind::Dir, 0, None, 0);
        let names = |show_hidden: bool, show_protected: bool| {
            let flags: Vec<(&str, bool)> = [&hidden, &protected, &plain]
                .iter()
                .map(|e| {
                    (
                        &*e.name,
                        e.concealed_with(show_hidden, true, show_protected),
                    )
                })
                .collect();
            matching(flags, "")
        };
        assert_eq!(names(false, false), ["Users"]);
        // "Show hidden items" alone still keeps protected system folders out.
        assert_eq!(names(true, false), ["ProgramData", "Users"]);
        assert_eq!(
            names(true, true),
            ["ProgramData", "System Volume Information", "Users"]
        );
    }
}
