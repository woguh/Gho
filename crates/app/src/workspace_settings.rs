//! Settings page (Ctrl+,, the sidebar Settings entry, or the title bar context menu).
//!
//! Like Files and Windows 11 Settings it lives in the content area with the sidebar still visible.
//! Categories (and the search box) on the left, the chosen category on the right; only that one is
//! built, so the page costs the same however many settings there are. A category is a few titled
//! sections, all of them in sight and listed at the top of the page. Each setting is a row (name and
//! description, control on the right): a switch, segments for a few short options, a dropdown for
//! more, or swatches and pictures for looks.
//!
//! Every change applies immediately and autosaves (`SettingsStore`); there is no Apply button.
//! Toggles found elsewhere (density, preview pane, whole-PC search) are mirrored here.
//!
//! Switching tabs or navigating from the sidebar closes the page.

use std::borrow::Cow;
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    Animation, AnimationExt, AnyElement, App, ClickEvent, Context, Entity, FocusHandle, Focusable,
    KeyBinding, ScrollHandle, SharedString, Subscription, UniformListScrollHandle, WeakEntity,
    Window, actions, anchored, canvas, deferred, div, point, prelude::*, px, svg, uniform_list,
};
use rust_i18n::t;

use super::{Workspace, chosen_accent};
use crate::a11y::A11yExt as _;
use crate::assets::Icon;
use crate::explorer::ViewMode;
use crate::scrollbar::ScrollbarDrag;
use crate::settings::{
    Accent, DarkShade, Density, FolderOrder, GlassLevels, NavScope, NewTabAction, Settings,
    SettingsStore, SortBy, StartLocation, ThemeMode, Tint,
};
use crate::text_input::{InputEvent, TextInput};
use crate::theme::{self, UiFont as _};
use crate::wheel_scroll::WheelScroll;

#[path = "workspace_settings_search.rs"]
pub(super) mod setting_search;
#[path = "workspace_theme_picker.rs"]
mod theme_picker;
use theme_picker::ThemePicker;

actions!(
    workspace,
    [
        OpenSettings,
        CloseSettings,
        DropdownUp,
        DropdownDown,
        DropdownAccept
    ]
);

/// Max width of the card column, centered in the content area so wide windows don't leave one
/// side empty.
fn page_max_w() -> gpui::Pixels {
    crate::theme::scaled_px(900.)
}
/// Minimum row height on every settings page (one or two lines of text), matching Windows 11
/// Settings.
pub(super) fn card_min_h() -> gpui::Pixels {
    crate::theme::scaled_px(46.)
}

pub(super) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-,", OpenSettings, Some("Workspace")),
        KeyBinding::new("escape", CloseSettings, Some("SettingsPage")),
        KeyBinding::new("up", DropdownUp, Some("SettingsPage")),
        KeyBinding::new("down", DropdownDown, Some("SettingsPage")),
        KeyBinding::new("enter", DropdownAccept, Some("SettingsPage")),
    ]);
}

/// Open Settings page: which tab owns it and the folder that tab was on (closes if it changes).
pub(super) struct SettingsPage {
    pub(super) focus: FocusHandle,
    /// Settings is a tab, as in Files; this is the owning tab.
    pub(super) owner: super::pages::Owner,
    scroll: ScrollHandle,
    /// Where the shown category's sections start, and the one last picked at the top.
    section_tops: SectionTops,
    section_picked: Option<usize>,
    scrollbar_drag: ScrollbarDrag,
    wheel: WheelScroll,
    /// The report text box in About › Report a problem, which scrolls inside the page.
    pub(super) report_scroll: ScrollHandle,
    pub(super) report_scrollbar: ScrollbarDrag,
    /// Accent hex input (`#RRGGBB`).
    accent_input: Entity<TextInput>,
    _accent_input: Subscription,
    theme_color_input: Entity<TextInput>,
    theme_picker: ThemePicker,
    _theme_color_input: Subscription,
    theme_color_error: bool,
    /// Expanded cards.
    pub(super) expanded: HashSet<&'static str>,
    /// Installed fonts, listed in the background when the page opens.
    fonts: std::rc::Rc<Vec<SharedString>>,
    font_search: Entity<TextInput>,
    _font_search: Subscription,
    font_scroll: UniformListScrollHandle,
    font_scrollbar: ScrollbarDrag,
    font_picker_open: bool,
    browsing_fonts: bool,
    /// Selected category index.
    pub(super) category: usize,
    search: Entity<TextInput>,
    _search: Subscription,
    search_scroll: ScrollHandle,
    search_jump: Option<setting_search::Jump>,
    /// Settings import path input; the last export/import result is in `backup`.
    import_input: Entity<TextInput>,
    _import_input: Subscription,
    /// Path input for adding an "Open with" app.
    pub(super) app_input: Entity<TextInput>,
    _app_input: Subscription,
    /// Keyboard shortcuts: search and the key being recorded.
    pub(super) shortcuts: super::shortcuts::Page,
    pub(super) backup: Option<super::backup::BackupNote>,
    /// Open dropdown.
    dropdown: Option<Dropdown>,
    /// Scroll position of a long dropdown list (fonts), so the open list can show the selection.
    list_scroll: UniformListScrollHandle,
    /// The open dropdown's list, as last drawn, for the window it is shown in.
    dropdown_panel: Rc<std::cell::RefCell<Option<PanelBuilder>>>,
    /// Which dropdown it is (`Single::serial`), 0 while none is open.
    dropdown_shown: Rc<std::cell::Cell<u64>>,
    /// Where each dropdown's button is in the window.
    dropdown_buttons:
        Rc<std::cell::RefCell<std::collections::HashMap<&'static str, gpui::Bounds<gpui::Pixels>>>>,
    /// Slides from one category to the next.
    nav_highlight: super::sidebar::SidebarHighlight,
    icon_drag: std::rc::Rc<std::cell::Cell<bool>>,
    details_icon_drag: std::rc::Rc<std::cell::Cell<bool>>,
    transparency_drag: Rc<std::cell::Cell<bool>>,
    blur_drag: Rc<std::cell::Cell<bool>>,
    glass_drag: [Rc<std::cell::Cell<bool>>; crate::liquid_glass::Area::ALL.len()],
    /// "Remove Gho from this PC" confirmation, when open.
    pub(super) uninstall: Option<super::uninstall_page::UninstallAsk>,
}

/// Categories in the order listed, by index (`setting_search::category_name`), each with the place
/// whose color its icon has. Three groups a little apart: how Gho looks, files, and the app itself.
const NAV: [(usize, Icon, Icon); 9] = [
    (APPEARANCE, Icon::Theme, Icon::KfPictures),
    (LAYOUT, Icon::Sidebar, Icon::KfUser),
    (FILES, Icon::Folder, Icon::KfHome),
    (SORTING, Icon::Sort, Icon::KfDocuments),
    (SEARCH, Icon::Search, Icon::KfDesktop),
    (MENU, Icon::Menu, Icon::KfMusic),
    (SHORTCUTS, Icon::Bolt, Icon::KfVideos),
    (STARTUP, Icon::Power, Icon::KfDownload),
    (ABOUT, Icon::Info, Icon::Cloud),
];
const APPEARANCE: usize = 0;
const FILES: usize = 1;
const STARTUP: usize = 2;
/// The "Import Gho settings" context menu opens it directly.
pub(super) const ABOUT: usize = 3;
const SORTING: usize = 4;
const SEARCH: usize = 5;
const MENU: usize = 6;
const SHORTCUTS: usize = 7;
const LAYOUT: usize = 8;

impl SettingsPage {
    /// Shows a category from its top.
    pub(super) fn show_category(&mut self, category: usize) {
        self.wheel.cancel();
        self.category = category;
        self.scroll.set_offset(point(px(0.), px(0.)));
        self.section_tops.borrow_mut().clear();
        self.section_picked = None;
        self.search_jump = None;
        self.dropdown = None;
        self.font_picker_open = false;
        LAST_TOGGLE.set(None);
    }

    /// Brings section `ix` of the shown category to the top of the page.
    fn show_section(&mut self, ix: usize, owner: gpui::EntityId, window: &Window) {
        let Some(top) = self.section_tops.borrow().get(ix).copied() else {
            return;
        };
        self.search_jump = None;
        self.section_picked = Some(ix);
        self.wheel
            .reveal(&self.scroll, -section_offset(top), owner, window);
    }
}

/// Keep offscreen rows in the layout so scroll positions stay stable, while skipping
/// their hitboxes, text painting and accessibility nodes until they enter the viewport.
pub(super) struct VisibleSetting(pub(super) AnyElement);

impl IntoElement for VisibleSetting {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl gpui::Element for VisibleSetting {
    type RequestLayoutState = ();
    type PrepaintState = bool;

    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, ()) {
        (self.0.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: gpui::Bounds<gpui::Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let visible = bounds.intersects(&window.content_mask().bounds);
        if visible {
            self.0.prepaint(window, cx);
        }
        visible
    }

    fn paint(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        _: gpui::Bounds<gpui::Pixels>,
        _: &mut (),
        visible: &mut bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        if *visible {
            self.0.paint(window, cx);
        }
    }
}

fn slider_w() -> gpui::Pixels {
    crate::theme::scaled_px(240.)
}

/// What a Browse button picks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Browse {
    OpenWithProgram,
    ImportSettings,
}

impl Browse {
    fn request(self, downloads: Option<PathBuf>) -> crate::shell::PickRequest {
        let (title, filter_name, patterns, folder) = match self {
            Self::OpenWithProgram => (
                t!("openwith.pick_title"),
                t!("openwith.filter"),
                "*.exe",
                None,
            ),
            // Exports land in Downloads, so start there.
            Self::ImportSettings => (
                t!("backup.pick_title"),
                t!("backup.filter"),
                "*.json",
                downloads,
            ),
        };
        crate::shell::PickRequest {
            title: title.into_owned(),
            filter_name: filter_name.into_owned(),
            patterns: patterns.to_owned(),
            folder,
        }
    }
}

/// What selecting a dropdown option does (change a setting, or act, like resizing a journal).
type Applier = std::rc::Rc<dyn Fn(usize, &mut App)>;

/// Font for each option's label, by option index (the font list draws each name in its font).
type OptionFont = std::rc::Rc<dyn Fn(usize) -> Option<SharedString>>;

/// Open dropdown: its id, keyboard cursor and action for Enter.
struct Dropdown {
    id: &'static str,
    cursor: usize,
    /// Whether the cursor is shown: only once an arrow key moved it. Opened with the mouse, the
    /// row under the pointer is the only one lit, as in a Windows combo box; the current row lit
    /// next to the hovered one read as two selections.
    keyboard: bool,
    option_count: usize,
    apply: Applier,
    /// The window its list is drawn in (`popup.rs`).
    popup: crate::popup::Single,
}

/// Draws an open dropdown's list.
type PanelBuilder = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;

/// Slide distance for the page's small animations (dropdowns, expanders, category changes). See
/// `motion.rs`.
const ANIM_SLIDE: f32 = crate::motion::NUDGE;

fn anim() -> Animation {
    crate::motion::enter()
}

thread_local! {
    /// The switch that was just clicked (and its serial). Only it animates; the rest draw in place.
    static LAST_TOGGLE: std::cell::Cell<Option<(&'static str, usize)>> =
        const { std::cell::Cell::new(None) };
}

/// Below this window width the category list shows icons only.
fn nav_compact_below() -> gpui::Pixels {
    crate::theme::scaled_px(1040.)
}
fn nav_w() -> gpui::Pixels {
    crate::theme::scaled_px(240.)
}
/// Height of a category in the list.
fn nav_row_h() -> gpui::Pixels {
    crate::theme::scaled_px(38.)
}
/// In a window lower than this the list has no room to spare for Gho's version under it.
fn nav_footer_from() -> gpui::Pixels {
    crate::theme::scaled_px(640.)
}
fn nav_w_compact() -> gpui::Pixels {
    crate::theme::scaled_px(56.)
}
/// Minimum width of dropdown buttons and lists.
fn dropdown_min_w() -> gpui::Pixels {
    crate::theme::scaled_px(148.)
}
fn dropdown_max_h() -> gpui::Pixels {
    crate::theme::scaled_px(340.)
}
/// Lists longer than this only build the rows in view (hundreds of fonts, each in its own font).
const LONG_LIST: usize = 12;
/// Width of the font list, which shows a sample next to each name.
fn font_list_w() -> gpui::Pixels {
    crate::theme::scaled_px(380.)
}

/// Context for drawing controls: the open dropdown, who to update, and the viewport size
/// (the outside layer has to cover it).
pub(super) struct Ui {
    /// Open dropdown and the keyboard cursor in it, while shown.
    open: Option<(&'static str, Option<usize>)>,
    workspace: WeakEntity<Workspace>,
    viewport: gpui::Size<gpui::Pixels>,
    list_scroll: UniformListScrollHandle,
    /// The open dropdown puts its list here.
    panel: Rc<std::cell::RefCell<Option<PanelBuilder>>>,
    /// Every dropdown records where its button is.
    buttons:
        Rc<std::cell::RefCell<std::collections::HashMap<&'static str, gpui::Bounds<gpui::Pixels>>>>,
}

/// Opens (`Some`) or closes the dropdown.
fn set_dropdown(workspace: &WeakEntity<Workspace>, dropdown: Option<Dropdown>, cx: &mut App) {
    let _ = workspace.update(cx, |this, cx| {
        if let Some(page) = &mut this.settings_panel {
            page.dropdown = dropdown;
        }
        cx.notify();
    });
}

/// Hue strip step in degrees and number of steps.
const HUE_STEP: f32 = 10.;
const HUE_STEPS: usize = 36;

/// Accent color for the hex input; defaults to Gho orange.
fn accent_color(accent: Accent) -> u32 {
    chosen_accent(accent).unwrap_or(theme::GHO_ACCENT)
}

/// Changes a setting: applies now, saves in the background shortly after.
pub(super) fn set(cx: &mut App, f: impl FnOnce(&mut Settings)) {
    SettingsStore::global(cx).update(cx, |s, cx| s.update(f, cx));
}

impl Workspace {
    pub(super) fn open_settings(
        &mut self,
        _: &OpenSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Nothing changed there would be kept.
        if crate::choose::active(cx) {
            return;
        }
        // QuickLook may have been started (or quit) since the last check.
        Self::recheck_quicklook(cx);
        // Already open: switch to that tab.
        let existing = self.settings_panel.as_ref().map(|p| p.owner.clone());
        if self.go_to_page(existing.as_ref(), window, cx) {
            return;
        }
        // Open in a new tab as Files does, keeping the folder tab.
        self.open_page_tab(window, cx);
        LAST_TOGGLE.set(None);
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let owner = self.owner_here(true, cx);
        let accent = SettingsStore::global(cx).read(cx).settings.accent;
        let accent_input = cx.new(|cx| {
            let mut input = TextInput::new("#RRGGBB", cx);
            input.set_text(Accent::hex(accent_color(accent)), cx);
            input
        });
        let accent_sub = cx.subscribe_in(&accent_input, window, Self::on_accent_input);
        let look = &SettingsStore::global(cx).read(cx).settings;
        let saved = look.custom_theme_color.or(match look.tint {
            Tint::Color(rgb) => Some(rgb),
            _ => None,
        });
        let theme_picker = ThemePicker::new(saved);
        let theme_color_input = cx.new(|cx| {
            let mut input = TextInput::new("#408080 or 64, 128, 128", cx);
            input.set_text(Accent::hex(theme_picker.rgb()), cx);
            input
        });
        let theme_color_sub =
            cx.subscribe_in(&theme_color_input, window, Self::on_theme_color_input);
        let import_input =
            cx.new(|cx| TextInput::new(t!("backup.import_placeholder").to_string(), cx));
        let import_sub = cx.subscribe_in(&import_input, window, Self::on_import_input);
        let app_input = cx.new(|cx| TextInput::new(t!("openwith.placeholder").to_string(), cx));
        let app_sub = cx.subscribe_in(&app_input, window, Self::on_app_input);
        let font_search = cx.new(|cx| {
            TextInput::new(t!("settings.font_search").into_owned(), cx).with_blinking_caret()
        });
        let font_scroll = UniformListScrollHandle::new();
        let search_scroll = font_scroll.clone();
        let font_search_sub = cx.subscribe(&font_search, move |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Changed) {
                search_scroll.scroll_to_item(0, gpui::ScrollStrategy::Top);
                cx.notify();
            }
        });
        let search = cx.new(|cx| TextInput::new("Search settings", cx).with_blinking_caret());
        let search_sub = cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Changed) {
                if let Some(page) = &this.settings_panel {
                    page.wheel.cancel();
                    page.search_scroll
                        .set_offset(gpui::point(gpui::px(0.), gpui::px(0.)));
                }
                cx.notify();
            }
        });
        let shortcuts = super::shortcuts::Page::new(window, cx);
        // List fonts in the background; there can be hundreds.
        let text_system = Arc::clone(cx.text_system());
        cx.spawn(async move |this, cx| {
            let names = cx
                .background_executor()
                .spawn(async move { text_system.all_font_names() })
                .await;
            let mut fonts: Vec<_> = names
                .into_iter()
                // Names starting with @ are vertical-writing variants of the same font.
                .filter(|name| !name.starts_with('@'))
                .collect();
            fonts.sort_by_cached_key(|name| name.to_lowercase());
            fonts.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
            let fonts: Vec<SharedString> = fonts.into_iter().map(SharedString::from).collect();
            let _ = this.update(cx, |this, cx| {
                if let Some(page) = &mut this.settings_panel {
                    page.fonts = std::rc::Rc::new(fonts);
                }
                cx.notify();
            });
        })
        .detach();
        self.settings_panel = Some(SettingsPage {
            focus,
            owner,
            scroll: ScrollHandle::new(),
            section_tops: Rc::default(),
            section_picked: None,
            scrollbar_drag: ScrollbarDrag::default(),
            wheel: WheelScroll::default(),
            report_scroll: ScrollHandle::new(),
            report_scrollbar: ScrollbarDrag::default(),
            accent_input,
            _accent_input: accent_sub,
            theme_color_input,
            theme_picker,
            _theme_color_input: theme_color_sub,
            theme_color_error: false,
            fonts: std::rc::Rc::default(),
            font_search,
            _font_search: font_search_sub,
            font_scroll,
            font_scrollbar: ScrollbarDrag::default(),
            font_picker_open: false,
            browsing_fonts: false,
            expanded: HashSet::new(),
            category: 0,
            search,
            _search: search_sub,
            search_scroll: ScrollHandle::new(),
            search_jump: None,
            import_input,
            _import_input: import_sub,
            app_input,
            _app_input: app_sub,
            shortcuts,
            backup: None,
            dropdown: None,
            list_scroll: UniformListScrollHandle::new(),
            dropdown_panel: Rc::default(),
            dropdown_shown: Rc::default(),
            dropdown_buttons: Rc::default(),
            nav_highlight: super::sidebar::SidebarHighlight::default(),
            icon_drag: std::rc::Rc::default(),
            details_icon_drag: std::rc::Rc::default(),
            transparency_drag: Rc::default(),
            blur_drag: Rc::default(),
            glass_drag: Default::default(),
            uninstall: None,
        });
        cx.notify();
    }

    /// Browse button: the Windows "Open" dialog (in its own process, owned by this window) on a
    /// background thread; the chosen file is applied when it closes.
    pub(super) fn browse(&mut self, what: Browse, window: &mut Window, cx: &mut Context<Self>) {
        let downloads = self
            .active_view()
            .read(cx)
            .places
            .iter()
            .find(|p| {
                matches!(
                    p.kind,
                    crate::shell::PlaceKind::Folder(crate::shell::KnownFolder::Downloads)
                )
            })
            .map(|p| p.path.clone());
        let request = what.request(downloads);
        let shell = Arc::clone(&self.services.shell);
        let owner = crate::explorer::Explorer::owner_from(window);
        let (tx, rx) = flume::bounded(1);
        crate::explorer::spawn_thread("pick-file", move || {
            let _ = tx.send(shell.pick_file(&request, owner));
        });
        cx.spawn(async move |this, cx| match rx.recv_async().await {
            Ok(Ok(Some(path))) => {
                let _ = this.update(cx, |_, cx| Self::picked(what, path, cx));
            }
            Ok(Err(err)) => log::warn!("file dialog failed: {err}"),
            _ => {}
        })
        .detach();
    }

    fn picked(what: Browse, path: PathBuf, cx: &mut Context<Self>) {
        match what {
            Browse::OpenWithProgram => set(cx, |s| {
                if !s.open_with_extra.contains(&path) {
                    s.open_with_extra.push(path);
                }
            }),
            Browse::ImportSettings => Self::import_settings(path, cx),
        }
        cx.notify();
    }

    /// Hex input: a full six-digit value applies as soon as it is typed or pasted. Enter and Esc return to the page.
    fn on_accent_input(
        &mut self,
        input: &Entity<TextInput>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = input.read(cx).committed_text();
        // While typing only accept six digits, otherwise the third digit would apply as #RGB. Shorthand needs Enter.
        let complete = text.trim().trim_start_matches('#').len() == 6;
        if (complete || *event == InputEvent::Confirm)
            && let Some(color) = Accent::parse_hex(&text)
        {
            set(cx, |s| {
                if accent_color(s.accent) != color {
                    s.accent = Accent::Color(color);
                }
            });
        }
        if matches!(event, InputEvent::Confirm | InputEvent::Cancel)
            && let Some(page) = &self.settings_panel
        {
            window.focus(&page.focus, cx);
            self.sync_accent_input(window, cx);
        }
    }

    fn on_theme_color_input(
        &mut self,
        input: &Entity<TextInput>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Confirm => self.apply_theme_color(window, cx),
            InputEvent::Cancel => {
                if let Some(page) = self.settings_panel.as_mut() {
                    page.theme_color_error = false;
                    input.update(cx, |input, cx| {
                        input.set_text(Accent::hex(page.theme_picker.rgb()), cx);
                    });
                    window.focus(&page.focus, cx);
                    cx.notify();
                }
            }
            InputEvent::Changed => {
                if let Some(page) = self.settings_panel.as_mut() {
                    page.theme_color_error = false;
                    if let Some(rgb) = parse_theme_color(&input.read(cx).committed_text()) {
                        page.theme_picker.set_rgb(rgb);
                    }
                    cx.notify();
                }
            }
        }
    }

    fn apply_theme_color(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = self.settings_panel.as_mut() else {
            return;
        };
        let value = page.theme_color_input.read(cx).committed_text();
        let Some(color) = parse_theme_color(&value) else {
            page.theme_color_error = true;
            cx.notify();
            return;
        };
        page.theme_color_error = false;
        window.focus(&page.focus, cx);
        page.theme_picker.set_rgb(color);
        page.theme_color_input
            .update(cx, |input, cx| input.set_text(Accent::hex(color), cx));
        set(cx, |s| {
            s.custom_theme_color = Some(color);
            s.theme = ThemeMode::Custom;
        });
        cx.notify();
    }

    #[cfg(test)]
    pub(crate) fn accent_input_for_test(&self) -> Option<Entity<TextInput>> {
        self.settings_panel.as_ref().map(|p| p.accent_input.clone())
    }

    /// Whether Settings › About is on screen.
    pub(super) fn about_shown(&self) -> bool {
        self.settings_open() && self.settings_panel.as_ref().is_some_and(|page| page.category == ABOUT)
    }

    /// Shows a category by its title.
    #[cfg(test)]
    pub(crate) fn settings_category_for_test(&mut self, title: &str, cx: &mut Context<Self>) {
        let ix = (0..NAV.len())
            .find(|&ix| setting_search::category_name(ix) == title)
            .expect("no such settings category");
        if let Some(page) = &mut self.settings_panel {
            page.show_category(ix);
        }
        cx.notify();
    }

    /// Opens a card that expands, by its id.
    #[cfg(test)]
    pub(crate) fn expand_settings_card_for_test(
        &mut self,
        id: &'static str,
        cx: &mut Context<Self>,
    ) {
        if let Some(page) = &mut self.settings_panel {
            page.expanded.insert(id);
        }
        cx.notify();
    }

    /// Vertical scroll offsets of the settings page and of the report text box.
    #[cfg(test)]
    pub(crate) fn settings_scroll_for_test(&self) -> Option<(gpui::Pixels, gpui::Pixels)> {
        self.settings_panel
            .as_ref()
            .map(|p| (p.scroll.offset().y, p.report_scroll.offset().y))
    }

    /// The open dropdown's list as placed on the screen (physical pixels), once placed.
    #[cfg(test)]
    pub(crate) fn settings_dropdown_placed_for_test(&self) -> Option<crate::popup::ScreenRect> {
        self.settings_panel
            .as_ref()?
            .dropdown
            .as_ref()?
            .popup
            .placed()
    }

    /// The open dropdown's list as last drawn on the screen (physical pixels).
    #[cfg(test)]
    pub(crate) fn settings_dropdown_drawn_for_test(&self) -> Option<crate::popup::ScreenRect> {
        self.settings_panel
            .as_ref()?
            .dropdown
            .as_ref()?
            .popup
            .drawn_on_screen()
    }

    /// The open dropdown's keyboard cursor and whether it is shown.
    #[cfg(test)]
    pub(crate) fn settings_dropdown_cursor_for_test(&self) -> Option<(usize, bool)> {
        let dropdown = self.settings_panel.as_ref()?.dropdown.as_ref()?;
        Some((dropdown.cursor, dropdown.keyboard))
    }

    #[cfg(test)]
    pub(crate) fn browse_for_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.browse(Browse::OpenWithProgram, window, cx);
    }

    /// Keeps the hex input in sync when the accent changes elsewhere (swatches, hue strip). Left alone while focused.
    pub(super) fn sync_accent_input(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(page) = &self.settings_panel else {
            return;
        };
        let input = page.accent_input.clone();
        if input.focus_handle(cx).is_focused(window) {
            return;
        }
        let text = Accent::hex(accent_color(
            SettingsStore::global(cx).read(cx).settings.accent,
        ));
        input.update(cx, |input, cx| {
            if input.text() != text {
                input.set_text(text, cx);
            }
        });
    }

    pub(super) fn close_settings(
        &mut self,
        _: &CloseSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(page) = &mut self.settings_panel
            && std::mem::take(&mut page.font_picker_open)
        {
            window.focus(&page.focus, cx);
            cx.notify();
            return;
        }
        // Esc closes the dropdown first; a second Esc leaves the page.
        if let Some(page) = &mut self.settings_panel
            && page.dropdown.take().is_some()
        {
            cx.notify();
            return;
        }
        if let Some(page) = self.settings_panel.take() {
            self.dismiss_page(&page.owner, window, cx);
        }
    }

    /// After the page drew: the open dropdown's list is shown in a window of its own under its
    /// button (`popup.rs`), redrawn with what the page just drew.
    pub(super) fn sync_dropdown_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The list shown last frame draws again after this one: with the rows the page draws
        // now, or not at all once its dropdown (or the page) closed, and its window goes.
        if let Some(popup) = self.dropdown_window.take() {
            App::defer(cx, move |cx| {
                let _ = popup.update(cx, |_, window, _| window.refresh());
            });
        }
        let Some(page) = self.settings_panel.as_mut() else {
            return;
        };
        page.dropdown_shown
            .set(page.dropdown.as_ref().map_or(0, |d| d.popup.serial()));
        let Some(dropdown) = page.dropdown.as_mut() else {
            return;
        };
        let Some(button) = page.dropdown_buttons.borrow().get(dropdown.id).copied() else {
            return;
        };
        let control = crate::popup::rect_to_screen(window, button);
        let content: crate::popup::Content = {
            let panel = Rc::downgrade(&page.dropdown_panel);
            let shown = Rc::downgrade(&page.dropdown_shown);
            let serial = dropdown.popup.serial();
            let closing = std::cell::Cell::new(None);
            Rc::new(move |_, window, cx| {
                let current = shown.upgrade()?.get();
                let build = panel.upgrade()?.borrow().clone()?;
                if current == serial {
                    return Some(build(window, cx));
                }
                if current != 0 || !crate::motion::enabled() {
                    return None;
                }
                let start = closing.get().unwrap_or_else(std::time::Instant::now);
                closing.set(Some(start));
                let t = start.elapsed().as_secs_f32() / crate::motion::EXIT.as_secs_f32();
                if t >= 1. {
                    return None;
                }
                crate::popup::pass_mouse_through(window);
                window.request_animation_frame();
                Some(div().opacity(1. - crate::motion::ease_in_out(t))
                    .child(build(window, cx)).into_any_element())
            })
        };
        dropdown.popup.ensure_handed(
            || crate::popup::Anchor::Below {
                control,
                align_right: true,
            },
            |this: &mut Self| {
                this.settings_panel
                    .as_mut()?
                    .dropdown
                    .as_mut()
                    .map(|d| &mut d.popup)
            },
            content,
            |this, _, cx| {
                if let Some(page) = this.settings_panel.as_mut() {
                    page.dropdown = None;
                }
                cx.notify();
            },
            window,
            cx,
        );
        self.dropdown_window = page.dropdown.as_ref().and_then(|d| d.popup.window());
    }

    /// Arrow keys move and Enter selects while a dropdown is open.
    fn dropdown_move(&mut self, down: bool, cx: &mut Context<Self>) {
        let Some(dropdown) = self
            .settings_panel
            .as_mut()
            .and_then(|p| p.dropdown.as_mut())
        else {
            return;
        };
        let last = dropdown.option_count.saturating_sub(1);
        dropdown.keyboard = true;
        dropdown.cursor = if down {
            (dropdown.cursor + 1).min(last)
        } else {
            dropdown.cursor.saturating_sub(1)
        };
        let cursor = dropdown.cursor;
        if let Some(page) = &self.settings_panel {
            page.list_scroll
                .scroll_to_item(cursor, gpui::ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    fn dropdown_up(&mut self, _: &DropdownUp, _: &mut Window, cx: &mut Context<Self>) {
        self.dropdown_move(false, cx);
    }

    fn dropdown_down(&mut self, _: &DropdownDown, _: &mut Window, cx: &mut Context<Self>) {
        self.dropdown_move(true, cx);
    }

    fn dropdown_accept(&mut self, _: &DropdownAccept, _: &mut Window, cx: &mut Context<Self>) {
        let Some(dropdown) = self.settings_panel.as_mut().and_then(|p| p.dropdown.take()) else {
            return;
        };
        (dropdown.apply)(dropdown.cursor, cx);
        cx.notify();
    }

    /// Whether the active tab is showing Settings.
    pub(super) fn settings_open(&self) -> bool {
        self.settings_panel
            .as_ref()
            .is_some_and(|p| self.shows(&p.owner))
    }

    /// Called before paint: closes Settings once its tab is gone or has navigated elsewhere.
    pub(super) fn settings_follow_navigation(&mut self, cx: &App) {
        let Some(page) = &self.settings_panel else {
            return;
        };
        // Only closing the tab or navigating counts, not switching to another tab.
        if !self.owner_alive(&page.owner, cx) {
            self.settings_panel = None;
        }
    }

    /// Sidebar Settings button at the bottom; clicking it again closes Settings. While open its
    /// text darkens but it gets no accent bar: the category list on the page is the one place
    /// that shows where you are, and the tab already says Settings.
    pub(super) fn render_settings_button(
        &self,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let open = self.settings_open();
        div()
            .id("open-settings")
            .a11y(gpui::Role::Link, t!("settings.title"))
            .relative()
            .flex_none()
            .h(theme::h_row())
            .mx(theme::s_8())
            .mb(theme::s_8())
            .pl(theme::s_8())
            .flex()
            .items_center()
            .gap(theme::s_8())
            .rounded(theme::r_8())
            .cursor_pointer()
            .when(open, |d| d.child(self.sidebar_highlight(std::path::Path::new(":settings"))))
            .text_color(if open { theme::text() } else { theme::text_muted() })
            .hover(|s| {
                let s = s.text_color(theme::text());
                if crate::liquid_glass::enabled() { s } else { s.bg(theme::wash()) }
            })
            .children(crate::liquid_glass::shortcut_hover(theme::r_8()))
            .map(|d| crate::icon_motion::attach(
                d, Icon::Settings, theme::icon(),
                if open { theme::text() } else { theme::text_subtle() }, None,
            ))
            .child(t!("settings.title").into_owned())
            // Update badge when a new version is available.
            .children(super::update_page::sidebar_badge(cx))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                if open {
                    this.close_settings(&CloseSettings, window, cx);
                } else {
                    this.open_settings(&OpenSettings, window, cx);
                }
            }))
    }

    /// Settings page for the content area, or `None` when closed.
    #[allow(
        clippy::too_many_lines,
        reason = "The whole page layout (categories, content, scrollbar) is kept together so the structure is visible"
    )]
    pub(super) fn render_settings_page(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let page = self
            .settings_panel
            .as_ref()
            .filter(|p| self.shows(&p.owner))?;
        let _area = crate::liquid_glass::Area::Settings.enter();
        let s = SettingsStore::global(cx).read(cx).settings.clone();
        let top_bar = self.render_settings_top_bar(window, page, cx);
        let compact = self.last_viewport_width < nav_compact_below();
        let section_padding = if compact {
            theme::s_12()
        } else {
            theme::s_24()
        };
        let query = page.search.read(cx).text().trim().to_owned();
        let searching = !query.is_empty();
        page.nav_highlight.begin_frame();
        let selected = page.category;
        let (cards, results) = setting_search::collect(searching, page.search_jump.as_ref(), || {
            let mut build = |category| {
                setting_search::category(category);
                Self::category_cards(category, &s, page, window, cx)
            };
            if searching {
                // Only recorded for the results; nothing of it is drawn.
                for (category, ..) in NAV {
                    build(category);
                }
                Vec::new()
            } else {
                build(selected)
            }
        });
        // Sections without a name (the first card of a category) are its top.
        let named: Vec<(usize, SharedString)> = cards
            .iter()
            .enumerate()
            .filter_map(|(ix, section)| Some((ix, section.title.clone()?)))
            .collect();
        let at = section_at(&page.section_tops.borrow(), &page.scroll, page.section_picked);
        let links = (named.len() > 1).then(|| {
            let current = named
                .iter()
                .rfind(|(ix, _)| *ix <= at)
                .or(named.first())
                .map(|(ix, _)| *ix);
            div()
                .flex()
                .flex_wrap()
                .gap(theme::s_2())
                .children(named.into_iter().map(|(ix, title)| {
                    let on = current == Some(ix);
                    div()
                        .id(("settings-section-link", ix))
                        .debug_selector(move || format!("settings-section:{ix}"))
                        .a11y_button(title.clone())
                        .h(theme::h_ctl_sm())
                        .px(theme::s_12())
                        .flex()
                        .flex_none()
                        .items_center()
                        .rounded(theme::R_FULL)
                        .cursor_pointer()
                        .text_size(theme::fs_13())
                        .when(on, |d| d.bg(theme::signal_wash()).text_color(theme::text()))
                        .when(!on, |d| {
                            d.text_color(theme::text_muted())
                                .hover(|d| d.bg(theme::wash()).text_color(theme::text()))
                        })
                        .child(title)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let owner = cx.entity_id();
                            if let Some(page) = &mut this.settings_panel {
                                page.show_section(ix, owner, window);
                            }
                            cx.notify();
                        }))
                }))
        });
        // Stays put while the page scrolls under it.
        let header = div()
            .flex_none()
            .px(section_padding)
            .pt(theme::s_16())
            .pb(theme::s_12())
            .flex()
            .flex_col()
            .items_center()
            .child(
                div()
                    .w_full()
                    .max_w(page_max_w())
                    .flex()
                    .flex_col()
                    .gap(theme::s_12())
                    .child(
                        div()
                            .px(theme::s_4())
                            .text_size(theme::fs_20())
                            .font_weight(theme::FW_STRONG)
                            .child(setting_search::category_name(selected).into_owned()),
                    )
                    .children(links),
            );
        let category_buttons = NAV
            .into_iter()
            .map(|(ix, icon, tint)| {
                let title = setting_search::category_name(ix);
                let on = ix == selected && !searching;
                let color = theme::own_place_tint(tint).map_or_else(theme::text_muted, |(line, _)| line);
                let group = match ix {
                    APPEARANCE => Some(t!("settings.nav_look")),
                    FILES => Some(t!("settings.nav_files")),
                    SHORTCUTS => Some(t!("settings.nav_app")),
                    _ => None,
                };
                let button = div()
                    .id(("settings-category", ix))
                    .debug_selector(move || format!("settings-category:{ix}"))
                    .flex_none()
                    .a11y_lazy(gpui::Role::Tab, || title.to_string())
                    .aria_selected(on)
                    .relative()
                    .h(nav_row_h())
                    .px(theme::s_12())
                    .flex()
                    .items_center()
                    .gap(theme::s_12())
                    .rounded(theme::r_8())
                    .cursor_pointer()
                    .when(compact && matches!(ix, FILES | SHORTCUTS), |d| d.mt(theme::s_12()))
                    .when(on, |d| {
                        // Without a hover style GPUI stops tracking the mouse here, and the label
                        // would stay bright after leaving for another category.
                        d.hover(|s| s).child(page.nav_highlight.draw(
                            std::path::Path::new(&*title),
                            theme::signal_wash(),
                            Some(theme::signal()),
                            true,
                        ))
                    })
                    .when(!on, |d| {
                        d.text_color(theme::text_muted()).hover(|s| {
                            let s = s.text_color(theme::text());
                            if crate::liquid_glass::enabled() {
                                s
                            } else {
                                s.bg(theme::wash())
                            }
                        })
                    })
                    .when(crate::liquid_glass::enabled(), |d| {
                        d.children(crate::liquid_glass::button(theme::r_8()))
                    })
                    .when(compact, |d| d.tooltip(super::tooltip(title.to_string())))
                    .map(|d| crate::icon_motion::attach(
                        d, icon, theme::icon(), color, None,
                    ))
                    .when(!compact, |d| {
                        d.child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(theme::fs_14())
                                .font_weight(theme::FW_STRONG)
                                .child(title.into_owned()),
                        )
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(page) = &mut this.settings_panel {
                            page.search.update(cx, |input, cx| input.set_text("", cx));
                            page.show_category(ix);
                        }
                        cx.notify();
                    }));
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .when_some(group.filter(|_| !compact), |d, group| {
                        d.child(
                            div()
                                .px(theme::s_12())
                                .pt(if ix == APPEARANCE { theme::s_4() } else { theme::s_16() })
                                .pb(theme::s_6())
                                .text_size(theme::fs_12())
                                .font_weight(theme::FW_STRONG)
                                .text_color(theme::text_subtle())
                                .child(group.into_owned()),
                        )
                    })
                    .child(button)
                    .into_any_element()
            })
            .collect::<Vec<_>>();
        let footer = (!compact && window.viewport_size().height >= nav_footer_from())
            .then(|| nav_footer(cx));
        let nav = div()
            .id("settings-nav")
            .a11y(gpui::Role::TabList, t!("settings.title"))
            .flex_none()
            .w(if compact { nav_w_compact() } else { nav_w() })
            // A panel of its own down the whole page, so the list never ends in nothing.
            .my(theme::s_8())
            .ml(theme::s_8())
            .p(theme::s_8())
            .flex()
            .flex_col()
            .gap(theme::s_12())
            .rounded(theme::r_8())
            .bg(theme::tile())
            .when(!compact, |d| d.child(setting_search::bar(page, searching, cx)))
            .child(
                div()
                    .id("settings-categories")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(theme::s_2())
                    .children(category_buttons),
            )
            .children(footer);
        let workspace = cx.entity().downgrade();
        let body = div()
            .id("settings-scroll")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&page.scroll)
            .px(section_padding)
            .pt(theme::s_8())
            .pb(theme::s_32())
            .flex()
            .flex_col()
            .items_center()
            .child(
                div()
                    .flex_none()
                    .w_full()
                    .max_w(page_max_w())
                    .flex()
                    .flex_col()
                    .gap(theme::s_24())
                    .children(cards.into_iter().enumerate().map(|(ix, section)| {
                        div()
                            .relative()
                            .child(section_mark(
                                ix,
                                Rc::clone(&page.section_tops),
                                page.scroll.clone(),
                            ))
                            .child(VisibleSetting(section.body))
                    }))
                    // Keyed by category: a new one eases in, changing a setting doesn't.
                    .with_animation(("settings-section", selected), anim(), |el, t| {
                        crate::motion::slide_in(el, t, 0., ANIM_SLIDE)
                    }),
            );
        let body = page.wheel.attach(body, page.scroll.clone());
        let body = if searching {
            setting_search::results(page, &query, results, section_padding, cx)
        } else {
            div()
                .size_full()
                .flex()
                .flex_col()
                .child(header)
                .child(body)
                .into_any_element()
        };
        let jump = page
            .search_jump
            .as_ref()
            .map(|jump| jump.marker(page.scroll.clone(), workspace.clone()));
        Some(
            div()
                .id("settings-page")
                .a11y(gpui::Role::Group, t!("settings.title"))
                .key_context("SettingsPage")
                .track_focus(&page.focus)
                .on_action(cx.listener(Self::close_settings))
                .on_action(cx.listener(Self::dropdown_up))
                .on_action(cx.listener(Self::dropdown_down))
                .on_action(cx.listener(Self::dropdown_accept))
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                // The title row is drawn last, over the paper's edge (see `render_panes`).
                .flex_col_reverse()
                .child(
                    // Same paper surface as the file list.
                    div()
                        .relative()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .mr(theme::s_8())
                        .mb(theme::s_8())
                        .rounded(theme::r_12())
                        .bg(theme::paper())
                        .shadow(theme::elev_2())
                        .overflow_hidden()
                        .child(
                            div().size_full().flex().child(nav).child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w_0()
                                    .h_full()
                                    .when(compact, |d| {
                                        d.child(
                                            div()
                                                .flex_none()
                                                .px(section_padding)
                                                .pt(theme::s_12())
                                                .child(setting_search::bar(page, searching, cx)),
                                        )
                                    })
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .flex_1()
                                            .min_h_0()
                                            .relative()
                                            .child(body),
                                    ),
                            ),
                        )
                        .child(crate::scrollbar::scrollbar(
                            if searching {
                                page.search_scroll.clone()
                            } else {
                                page.scroll.clone()
                            },
                            Rc::clone(&page.scrollbar_drag),
                        ))
                        .when(!searching, |d| d.children(jump))
                        .children(self.render_uninstall_dialog(cx)),
                )
                .child(top_bar)
                .into_any_element(),
        )
    }

    /// Settings top bar: title, drag area, caption buttons.
    fn render_settings_top_bar(
        &self,
        window: &Window,
        page: &SettingsPage,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let tabs = self.render_tab_strip(window, cx);
        let show_title = !page.owner.own_tab();
        div()
            .h(theme::h_bar())
            .flex_none()
            .flex()
            .items_center()
            .gap(theme::s_2())
            .when(show_title, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(theme::s_8())
                        .px(theme::s_8())
                        .child(
                            svg()
                                .path(Icon::Settings.path())
                                .size(theme::icon())
                                .text_color(theme::text_muted()),
                        )
                        .child(
                            div()
                                .font_weight(theme::FW_STRONG)
                                .child(t!("settings.title").into_owned()),
                        ),
                )
            })
            .child(tabs)
            .children(self.page_signal(window, cx))
            .child(crate::explorer::caption_buttons(window))
    }

    /// The sections of one category.
    #[allow(
        clippy::too_many_lines,
        reason = "each category and its settings, in the order shown"
    )]
    fn category_cards(
        category: usize,
        s: &Settings,
        page: &SettingsPage,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<Section> {
        let ui = Ui {
            open: page
                .dropdown
                .as_ref()
                .map(|d| (d.id, d.keyboard.then_some(d.cursor))),
            workspace: cx.entity().downgrade(),
            viewport: window.viewport_size(),
            list_scroll: page.list_scroll.clone(),
            panel: Rc::clone(&page.dropdown_panel),
            buttons: Rc::clone(&page.dropdown_buttons),
        };
        let ui = &ui;
        match category {
            APPEARANCE => vec![
                theme_section(s, page, window, cx),
                group(Some(t!("settings.group_colors")), color_rows(s, page, window, cx)),
                group(
                    Some(t!("settings.group_text")),
                    vec![
                        font_card(s, page, ui, cx),
                        card(
                            t!("settings.ui_scale"),
                            None,
                            choice(
                                "ui-scale",
                                &theme::SCALES.map(|pct| (pct, Cow::Owned(format!("{pct}%")))),
                                s.ui_scale,
                                |st, v: u32| st.ui_scale = v,
                                ui,
                            ),
                        ),
                        card(
                            t!("settings.list_density"),
                            None,
                            segmented(
                                "density",
                                &[
                                    (Density::Compact, t!("density.compact")),
                                    (Density::Standard, t!("density.standard")),
                                    (Density::Comfortable, t!("density.comfortable")),
                                ],
                                s.density,
                                |st, v| st.density = v,
                            ),
                        ),
                        details_icons(s, page, window),
                    ],
                ),
                group(Some(t!("settings.group_frame")), {
                    let mut rows = vec![toggle(
                        "blur-enabled",
                        t!("settings.blur_enabled"),
                        Some(if crate::win_blur::effects_on() {
                            t!("settings.blur_enabled_desc")
                        } else {
                            t!("settings.blur_enabled_windows_off")
                        }),
                        s.blur_enabled,
                        |st| st.blur_enabled = !st.blur_enabled,
                    )];
                    if s.blur_enabled {
                        rows.push(frame_slider(s, page, false, window));
                        rows.push(frame_slider(s, page, true, window));
                        rows.push(blur_color_row(s));
                    }
                    rows
                }),
                group_with(
                    Some(t!("settings.glass")),
                    Some(t!("settings.glass_desc")),
                    glass_rows(&s.glass, page, window),
                ),
            ],
            LAYOUT => vec![
                group(
                    Some(t!("settings.group_sidebar")),
                    vec![
                        sidebar_icons(s, page, window),
                        toggle(
                            "show-workspaces",
                            t!("settings.show_workspaces"),
                            None,
                            s.show_workspaces,
                            |st| st.show_workspaces = !st.show_workspaces,
                        ),
                        toggle(
                            "show-network-sidebar",
                            t!("settings.show_network_sidebar"),
                            None,
                            s.show_network_sidebar,
                            |st| st.show_network_sidebar = !st.show_network_sidebar,
                        ),
                    ],
                ),
                group(
                    Some(t!("home.title")),
                    vec![toggle(
                        "home-recent",
                        t!("home.recent"),
                        Some(t!("settings.home_recent_desc")),
                        s.home_recent,
                        |st| st.home_recent = !st.home_recent,
                    )],
                ),
                group(
                    Some(t!("settings.group_tabs")),
                    vec![
                        card(
                            t!("settings.new_tab"),
                            None,
                            choice(
                                "new-tab",
                                &[
                                    (NewTabAction::GoToFolder, t!("settings.new_tab_box")),
                                    (NewTabAction::Home, t!("settings.new_tab_home")),
                                    (NewTabAction::CurrentFolder, t!("settings.new_tab_here")),
                                ],
                                s.new_tab,
                                |st, v| st.new_tab = v,
                                ui,
                            ),
                        ),
                        toggle(
                            "one-tab-per-folder",
                            t!("settings.one_tab_per_folder"),
                            Some(t!("settings.one_tab_per_folder_desc")),
                            s.one_tab_per_folder,
                            |st| st.one_tab_per_folder = !st.one_tab_per_folder,
                        ),
                        card(
                            t!("settings.nav_scope"),
                            Some(match s.nav_scope {
                                NavScope::AcrossTabs => t!("settings.nav_scope_desc"),
                                NavScope::WithinTab => t!("settings.nav_scope_within_desc"),
                            }),
                            segmented(
                                "nav-scope",
                                &[
                                    (NavScope::AcrossTabs, t!("settings.nav_scope_across")),
                                    (NavScope::WithinTab, t!("settings.nav_scope_within")),
                                ],
                                s.nav_scope,
                                |st, v| st.nav_scope = v,
                            ),
                        ),
                    ],
                ),
            ],
            FILES => vec![
                group(
                    Some(t!("settings.group_shown")),
                    vec![
                        toggle(
                            "show-extensions",
                            t!("settings.show_extensions"),
                            None,
                            s.show_extensions,
                            |st| st.show_extensions = !st.show_extensions,
                        ),
                        toggle(
                            "show-hidden",
                            t!("settings.show_hidden"),
                            None,
                            s.show_hidden,
                            |st| st.show_hidden = !st.show_hidden,
                        ),
                        toggle(
                            "hide-dotfiles",
                            t!("settings.hide_dotfiles"),
                            Some(t!("settings.hide_dotfiles_desc")),
                            s.hide_dotfiles,
                            |st| st.hide_dotfiles = !st.hide_dotfiles,
                        ),
                        toggle(
                            "show-protected",
                            t!("settings.show_protected"),
                            Some(t!("settings.show_protected_desc")),
                            s.show_protected,
                            |st| st.show_protected = !st.show_protected,
                        ),
                        toggle(
                            "folder-sizes",
                            t!("settings.folder_sizes"),
                            Some(t!("settings.folder_sizes_desc")),
                            s.folder_sizes,
                            |st| st.folder_sizes = !st.folder_sizes,
                        ),
                    ],
                ),
                group(
                    Some(t!("settings.browsing")),
                    vec![
                        toggle(
                            "show-thumbnails",
                            t!("settings.show_thumbnails"),
                            None,
                            s.show_thumbnails,
                            |st| st.show_thumbnails = !st.show_thumbnails,
                        ),
                        toggle(
                            "network-thumbnails",
                            t!("settings.network_thumbnails"),
                            Some(t!("settings.network_thumbnails_desc")),
                            s.network_thumbnails,
                            |st| st.network_thumbnails = !st.network_thumbnails,
                        ),
                        preview_row(s),
                    ],
                ),
                group(
                    Some(t!("settings.group_opening")),
                    vec![
                        toggle(
                            "single-click",
                            t!("settings.single_click"),
                            Some(t!("settings.single_click_desc")),
                            s.single_click,
                            |st| st.single_click = !st.single_click,
                        ),
                        toggle(
                            "show-checkboxes",
                            t!("settings.checkboxes"),
                            Some(t!("settings.checkboxes_desc")),
                            s.show_checkboxes,
                            |st| st.show_checkboxes = !st.show_checkboxes,
                        ),
                        toggle(
                            "double-click-up",
                            t!("settings.double_click_up"),
                            None,
                            s.double_click_up,
                            |st| st.double_click_up = !st.double_click_up,
                        ),
                        toggle(
                            "swipe-nav",
                            t!("settings.swipe_nav"),
                            Some(t!("settings.swipe_nav_desc")),
                            s.swipe_nav,
                            |st| st.swipe_nav = !st.swipe_nav,
                        ),
                    ],
                ),
                group(Some(t!("settings.group_transfers")), file_ops_rows(s)),
                group(
                    Some(t!("settings.group_deleting")),
                    vec![
                        toggle(
                            "confirm-recycle",
                            t!("settings.confirm_recycle"),
                            Some(t!("settings.confirm_recycle_desc")),
                            s.confirm_recycle,
                            |st| st.confirm_recycle = !st.confirm_recycle,
                        ),
                        toggle(
                            "fast-recycle",
                            t!("settings.fast_recycle"),
                            Some(t!("settings.fast_recycle_desc")),
                            s.fast_recycle,
                            |st| st.fast_recycle = !st.fast_recycle,
                        ),
                        toggle(
                            "warn-extension",
                            t!("settings.warn_extension"),
                            None,
                            s.warn_extension_change,
                            |st| st.warn_extension_change = !st.warn_extension_change,
                        ),
                    ],
                ),
            ],
            STARTUP => vec![
                group(
                    Some(t!("settings.integration")),
                    vec![
                        toggle(
                            "takeover",
                            t!("settings.takeover"),
                            Some(t!("settings.takeover_desc")),
                            s.open_folders_in_arke,
                            |st| st.open_folders_in_arke = !st.open_folders_in_arke,
                        ),
                        needs(
                            s.open_folders_in_arke,
                            toggle(
                                "win-e",
                                t!("settings.win_e"),
                                Some(if crate::win_e_hook::needs_gho_running() {
                                    t!("settings.win_e_running_desc")
                                } else {
                                    t!("settings.win_e_desc")
                                }),
                                s.win_e_opens_arke,
                                |st| {
                                    crate::win_e_hook::switch(
                                        st,
                                        crate::win_e_hook::needs_gho_running(),
                                    );
                                },
                            ),
                        ),
                        toggle(
                            "pick-files",
                            t!("settings.pick_files"),
                            Some(t!("settings.pick_files_desc")),
                            s.pick_files_in_gho,
                            |st| st.pick_files_in_gho = !st.pick_files_in_gho,
                        ),
                    ],
                ),
                group(
                    Some(t!("settings.launch")),
                    vec![
                        card(
                            t!("settings.start"),
                            None,
                            choice(
                                "start",
                                &[
                                    (StartLocation::HomePage, t!("home.title")),
                                    (StartLocation::Home, t!("settings.start_home")),
                                    (StartLocation::Desktop, t!("place.desktop")),
                                    (StartLocation::LastFolder, t!("settings.start_last")),
                                    (StartLocation::LastSession, t!("settings.start_session")),
                                ],
                                s.start_location,
                                |st, v| st.start_location = v,
                                ui,
                            ),
                        ),
                        toggle(
                            "single-window",
                            t!("settings.single_window"),
                            Some(t!("settings.single_window_desc")),
                            s.single_window,
                            |st| st.single_window = !st.single_window,
                        ),
                    ],
                ),
                group(Some(t!("settings.group_background")), {
                    let mut rows = vec![
                        toggle(
                            "keep-running",
                            t!("settings.keep_running"),
                            Some(t!("settings.keep_running_desc")),
                            s.keep_running,
                            |st| st.keep_running = !st.keep_running,
                        ),
                        toggle(
                            "autostart",
                            t!("settings.autostart"),
                            Some(t!("settings.autostart_desc")),
                            s.autostart,
                            |st| st.autostart = !st.autostart,
                        ),
                        toggle(
                            "tray-icon",
                            t!("settings.tray"),
                            None,
                            s.tray_icon,
                            |st| st.tray_icon = !st.tray_icon,
                        ),
                    ];
                    if !crate::update::installed_by_setup() {
                        rows.push(toggle(
                            "start-menu",
                            t!("settings.start_menu"),
                            Some(t!("settings.start_menu_desc")),
                            s.start_menu,
                            |st| {
                                st.start_menu = !st.start_menu;
                                st.start_menu_offered = true;
                            },
                        ));
                    }
                    rows
                }),
            ],
            ABOUT => vec![
                about_header(super::update_page::header_action(s, cx)).into(),
                group(
                    Some(t!("settings.group_updates")),
                    {
                        let mut rows = super::update_page::update_rows(s, cx);
                        rows.extend([
                        card(
                            t!("whats_new.title"),
                            Some(t!("whats_new.desc")),
                            text_button(
                                "whats-new-show",
                                t!("whats_new.open"),
                                cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.open_whats_new(
                                        super::whats_new_page::Mode::Browse,
                                        window,
                                        cx,
                                    );
                                }),
                            ),
                        ),
                        toggle(
                            "whats-new-auto",
                            t!("whats_new.auto"),
                            Some(t!("whats_new.auto_desc")),
                            s.whats_new_auto,
                            |st| st.whats_new_auto = !st.whats_new_auto,
                        ),
                        ]);
                        rows
                    },
                ),
                group(Some(t!("settings.group_your_settings")), {
                    let open = page.expanded.contains("backup");
                    let body = if open {
                        super::backup::backup_body(
                            page.backup.as_ref(),
                            &page.import_input,
                            window,
                            cx,
                        )
                    } else {
                        div().into_any_element()
                    };
                    vec![
                        expander(
                            "backup",
                            t!("backup.title"),
                            t!("backup.desc"),
                            super::backup::backup_summary(),
                            open,
                            body,
                            cx,
                        ),
                        row(
                            None,
                            t!("settings.settings_file").into_owned().into(),
                            crate::settings::default_path().map(|p| {
                                div()
                                    .truncate()
                                    .child(row_desc(p.display().to_string().into()))
                                    .into_any_element()
                            }),
                            text_button(
                                "reveal-settings",
                                t!("settings.open_folder"),
                                cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.reveal_settings_file(window, cx);
                                }),
                            ),
                        ),
                    ]
                }),
                group(
                    Some(t!("settings.group_help")),
                    vec![
                        super::report_page::report_card(
                            page.expanded.contains("report"),
                            &page.report_scroll,
                            &page.report_scrollbar,
                            cx,
                        ),
                        super::uninstall_page::uninstall_card(cx),
                    ],
                ),
            ],
            SORTING => vec![
                group(
                    Some(t!("settings.group_new_tabs")),
                    vec![
                        card(
                            t!("settings.default_view"),
                            None,
                            segmented(
                                "default-view",
                                &[
                                    (ViewMode::Details, t!("settings.view_details")),
                                    (ViewMode::Icons, t!("view.icons")),
                                    (ViewMode::Pictures, t!("view.pictures")),
                                    (ViewMode::Columns, t!("settings.view_columns")),
                                ][..3 + usize::from(s.columns_view)],
                                s.default_view,
                                |st, v| st.default_view = v,
                            ),
                        ),
                        toggle(
                            "columns-view",
                            t!("settings.columns_view"),
                            Some(t!("settings.columns_view_desc")),
                            s.columns_view,
                            |st| {
                                st.columns_view = !st.columns_view;
                                if !st.columns_view && st.default_view == ViewMode::Columns {
                                    st.default_view = ViewMode::Details;
                                }
                            },
                        ),
                        card(
                            t!("settings.sort_by"),
                            // With per-folder memory on, the default reaches folders, not tabs
                            Some(if s.remember_folder_views {
                                t!("settings.sort_by_desc_folders")
                            } else {
                                t!("settings.sort_by_desc")
                            }),
                            choice(
                                "sort-by",
                                &[
                                    (SortBy::Name, t!("col.name")),
                                    (SortBy::Modified, t!("col.modified")),
                                    (SortBy::Type, t!("col.type")),
                                    (SortBy::Size, t!("col.size")),
                                    (SortBy::Created, t!("col.created")),
                                ],
                                s.sort_by,
                                |st, v| st.sort_by = v,
                                ui,
                            ),
                        ),
                        card(
                            t!("settings.sort_direction"),
                            None,
                            segmented(
                                "sort-direction",
                                &[
                                    (false, t!("settings.ascending")),
                                    (true, t!("settings.descending")),
                                ],
                                s.sort_descending,
                                |st, v| st.sort_descending = v,
                            ),
                        ),
                        card(
                            t!("settings.folders"),
                            None,
                            segmented(
                                "folders",
                                &[
                                    (FolderOrder::First, t!("settings.folders_first")),
                                    (FolderOrder::Mixed, t!("settings.folders_mixed")),
                                ],
                                s.folders,
                                |st, v| st.folders = v,
                            ),
                        ),
                        folder_views_card(s, cx),
                    ],
                ),
                group(
                    Some(t!("settings.grouping")),
                    vec![
                        toggle(
                            "group-downloads",
                            t!("settings.group_downloads"),
                            None,
                            s.group_downloads,
                            |st| st.group_downloads = !st.group_downloads,
                        ),
                        toggle(
                            "group-rows",
                            t!("settings.group_rows"),
                            Some(t!("settings.group_rows_desc")),
                            s.group_rows,
                            |st| st.group_rows = !st.group_rows,
                        ),
                    ],
                ),
                group(
                    Some(t!("settings.group_details")),
                    vec![
                        columns_row(s),
                        toggle(
                            "details-tree",
                            t!("settings.details_tree"),
                            Some(t!("settings.details_tree_desc")),
                            s.details_tree,
                            |st| st.details_tree = !st.details_tree,
                        ),
                        card(
                            t!("settings.dates"),
                            Some(if s.full_dates {
                                t!("settings.dates_full_example")
                            } else {
                                t!("settings.dates_short_example")
                            }),
                            segmented(
                                "dates",
                                &[
                                    (false, t!("settings.dates_short")),
                                    (true, t!("settings.dates_full")),
                                ],
                                s.full_dates,
                                |st, v| st.full_dates = v,
                            ),
                        ),
                        card(
                            t!("settings.size_units"),
                            Some(if s.decimal_sizes {
                                t!("settings.size_units_decimal_desc")
                            } else {
                                t!("settings.size_units_binary_desc")
                            }),
                            segmented(
                                "size-units",
                                &[
                                    (false, t!("settings.size_units_binary")),
                                    (true, t!("settings.size_units_decimal")),
                                ],
                                s.decimal_sizes,
                                |st, v| st.decimal_sizes = v,
                            ),
                        ),
                        card(
                            t!("settings.selection_summary"),
                            None,
                            segmented(
                                "selection-summary-location",
                                &[
                                    (false, t!("settings.selection_top")),
                                    (true, t!("settings.selection_bottom")),
                                ],
                                s.selection_bottom_right,
                                |st, value| st.selection_bottom_right = value,
                            ),
                        ),
                    ],
                ),
            ],
            SEARCH => search_page(s, cx),
            MENU => super::menuprefs::menu_section(s, &page.app_input, window, cx),
            SHORTCUTS => super::shortcuts::section(&s.shortcuts, &page.shortcuts, window, cx),
            _ => unreachable!("invalid settings category"),
        }
    }

    /// Checks again whether QuickLook is running or installed, in the background, and redraws if
    /// that changes what Settings offers. Cheap (see `quicklook.rs`), so it runs on every window
    /// activation.
    pub(super) fn recheck_quicklook(cx: &mut Context<Self>) {
        // A thread of its own: the search may set up COM to read shortcuts.
        let (tx, rx) = flume::bounded(1);
        crate::explorer::spawn_thread("quicklook-recheck", move || {
            let _ = tx.send(crate::quicklook::recheck());
        });
        cx.spawn(async move |this, cx| {
            if rx.recv_async().await.unwrap_or(false) {
                let _ = this.update(cx, |_, cx| cx.notify());
            }
        })
        .detach();
    }

    /// Closes Settings and shows the settings file, selected, in the active tab (not in File
    /// Explorer: someone who opens folders in Gho expects Gho here too).
    fn reveal_settings_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = crate::settings::default_path() else {
            return;
        };
        let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
            return;
        };
        self.close_settings(&super::settings_panel::CloseSettings, window, cx);
        let name = Arc::from(name.to_string_lossy().as_ref());
        let dir = dir.to_path_buf();
        self.active_view().clone().update(cx, |v, cx| {
            v.navigate_selecting(dir, arke_core::NavKind::New, Some(name), cx);
        });
    }
}

/// The preview pane switch, and when QuickLook (QL-Win) is running or installed, a chip beside it
/// that hands Space to QuickLook (kept in this row rather than a row of its own).
fn preview_row(s: &Settings) -> AnyElement {
    let chip = crate::quicklook::available().then(|| {
        let tip = match crate::quicklook::exe() {
            Some(exe) => t!("settings.space_quicklook_tip", path = exe.display()).into_owned(),
            None => t!("settings.space_quicklook_tip_running").into_owned(),
        };
        chip(
            "space-quicklook",
            t!("settings.space_quicklook"),
            s.space_quicklook,
            |cx| set(cx, |st| st.space_quicklook = !st.space_quicklook),
        )
        .tooltip(super::tooltip(tip))
        .into_any_element()
    });
    toggle_with(
        "preview",
        None,
        t!("settings.preview"),
        Some(t!("settings.preview_desc")),
        s.preview_pane,
        chip,
        |st| st.preview_pane = !st.preview_pane,
    )
}

/// A choice of its own in a row of several: accent colored while it is on.
fn chip(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    on: bool,
    flip: impl Fn(&mut App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let label = label.into();
    div()
        .id(id)
        .a11y_toggle(label.clone(), on)
        .h(theme::s_24())
        .px(theme::s_12())
        .flex()
        .items_center()
        .rounded(theme::R_FULL)
        .border_1()
        .cursor_pointer()
        .text_size(theme::fs_12())
        .when(on, |d| {
            d.bg(theme::signal_wash())
                .border_color(theme::signal_line())
                .text_color(theme::text())
        })
        .when(!on, |d| {
            theme::soft_button(d)
                .border_color(theme::clear())
                .text_color(theme::text_muted())
        })
        .child(label)
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            flip(cx);
        })
}

/// Gho's version and update status under the category list; opens About.
fn nav_footer(cx: &mut Context<Workspace>) -> AnyElement {
    let (status, news) = super::update_page::short_status(cx);
    let name = format!("Gho {}", crate::build_info::VERSION);
    div()
        .id("settings-version")
        .debug_selector(|| "settings-version".to_owned())
        .a11y_button(name.clone())
        .flex_none()
        .relative()
        .p(theme::s_12())
        .flex()
        .items_center()
        .gap(theme::s_12())
        .rounded(theme::r_8())
        .bg(theme::tile())
        .cursor_pointer()
        .map(|d| crate::liquid_glass::hover(d, theme::r_8()))
        .child(crate::brand::mark(theme::scaled_px(30.)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .truncate()
                        .text_size(theme::fs_13())
                        .font_weight(theme::FW_STRONG)
                        .child(name),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(theme::fs_12())
                        .text_color(if news { theme::signal() } else { theme::text_subtle() })
                        .child(status),
                ),
        )
        .on_click(cx.listener(|this, _, _, cx| {
            if let Some(page) = &mut this.settings_panel {
                page.search.update(cx, |input, cx| input.set_text("", cx));
                page.show_category(ABOUT);
            }
            cx.notify();
        }))
        .into_any_element()
}

/// About header: the app mark, the name and the full version, and across from them the update
/// button, which goes under them in a narrow window.
fn about_header(update: Option<AnyElement>) -> AnyElement {
    div()
        .pt(theme::s_8())
        .pb(theme::s_16())
        .px(theme::s_4())
        .flex()
        .items_center()
        .gap(theme::s_16())
        .child(crate::brand::about_mark())
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(theme::s_2())
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_x(theme::s_24())
                        .gap_y(theme::s_12())
                        .child(about_version())
                        .children(update),
                )
                .child(about_legal()),
        )
        .into_any_element()
}

fn about_version() -> gpui::Div {
    div()
        .flex_1()
        .min_w(theme::scaled_px(210.))
        .flex()
        .flex_col()
        .gap(theme::s_2())
        .child(
            div()
                .text_size(theme::fs_20())
                .font_weight(theme::FW_STRONG)
                .child("Gho"),
        )
        .child(
            div()
                .text_size(theme::fs_13())
                .child(t!("settings.about_tagline").into_owned()),
        )
        .child(
            div()
                .text_size(theme::fs_13())
                .text_color(theme::text_muted())
                .child(
                    t!(
                        "settings.version_line",
                        version = crate::build_info::describe()
                    )
                    .into_owned(),
                ),
        )
}

/// The license line under the version, with links to the source code and the license texts.
fn about_legal() -> AnyElement {
    div()
        .pt(theme::s_4())
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(theme::s_12())
        .text_size(theme::fs_12())
        .text_color(theme::text_muted())
        .child(t!("settings.about_legal").into_owned())
        .child(
            div()
                .id("about-github")
                .debug_selector(|| "about-github".to_owned())
                .a11y_button(t!("settings.github"))
                .tooltip(super::tooltip(t!("settings.github").into_owned()))
                .flex()
                .items_center()
                .justify_center()
                .size(theme::h_ctl_sm())
                .rounded(theme::r_8())
                .hover(|d| d.bg(theme::wash()))
                .cursor_pointer()
                .map(|d| row_icon(d, Icon::GitHub, theme::signal()))
                .on_click(|_, _, cx| {
                    super::update_page::open_url("https://github.com/woguh/Gho", cx)
                }),
        )
        .child(about_link(
            "about-licenses",
            t!("settings.licenses"),
            |_| open_licenses(),
        ))
        .into_any_element()
}

fn about_link(
    id: &'static str,
    label: Cow<'static, str>,
    on_click: impl Fn(&mut App) + 'static,
) -> AnyElement {
    let name = label.to_string();
    div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .a11y(gpui::Role::Link, name)
        .cursor_pointer()
        .text_color(theme::signal())
        .hover(Styled::underline)
        .child(label.into_owned())
        .on_click(move |_, _, cx| on_click(cx))
        .into_any_element()
}

/// "Licenses": writes the embedded license texts to `%LOCALAPPDATA%\Gho` as a `.txt`, which every
/// PC can open (Notepad by default), and opens it. On a background thread.
fn open_licenses() {
    crate::explorer::spawn_thread("open-licenses", || {
        let Some(dir) = std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Gho"))
        else {
            return;
        };
        let path = dir.join("THIRD_PARTY_LICENSES.txt");
        let written = std::fs::create_dir_all(&dir)
            .and_then(|()| std::fs::write(&path, crate::build_info::THIRD_PARTY_LICENSES));
        match written {
            Ok(()) => {
                let _ = std::process::Command::new("rundll32.exe")
                    .arg("url.dll,FileProtocolHandler")
                    .arg(&path)
                    .spawn();
            }
            Err(err) => log::warn!("writing {}: {err}", path.display()),
        }
    });
}

/// The arrow at the end of a row that opens: down when closed, up when open.
fn expand_arrow(id: &'static str, open: bool) -> impl IntoElement {
    crate::motion::open_arrow((id, 3usize), open, theme::icon_sm(), theme::text_subtle())
}

/// Copy and move engine: the same-drive queue, verify after copy, and TeraCopy (only offered when
/// it is installed; found in the background at startup).
fn file_ops_rows(s: &Settings) -> Vec<AnyElement> {
    let mut rows = vec![
        toggle("fast-copy", t!("settings.fast_copy"), None, s.fast_copy, |st| {
            st.fast_copy = !st.fast_copy;
        }),
        toggle(
            "queue-same-drive",
            t!("settings.queue_same_drive"),
            Some(t!("settings.queue_same_drive_desc")),
            s.queue_same_drive,
            |st| st.queue_same_drive = !st.queue_same_drive,
        ),
        toggle(
            "verify-copies",
            t!("settings.verify_copies"),
            Some(t!("settings.verify_copies_desc")),
            s.verify_copies,
            |st| st.verify_copies = !st.verify_copies,
        ),
    ];
    if let Some(exe) = crate::teracopy::found() {
        rows.push(toggle(
            "use-teracopy",
            t!("settings.use_teracopy"),
            Some(t!("settings.use_teracopy_desc", path = exe.display())),
            s.use_teracopy,
            |st| st.use_teracopy = !st.use_teracopy,
        ));
    }
    rows
}

/// One section of a category: what the links at the top call it, and its heading and card.
pub(super) struct Section {
    title: Option<SharedString>,
    body: AnyElement,
}

impl Section {
    pub(super) fn new(title: Cow<'static, str>, body: AnyElement) -> Self {
        Self { title: Some(title.into_owned().into()), body }
    }
}

impl From<AnyElement> for Section {
    fn from(body: AnyElement) -> Self {
        Self { title: None, body }
    }
}

/// Where each section of the shown category starts on the page, as last laid out.
type SectionTops = Rc<std::cell::RefCell<Vec<gpui::Pixels>>>;

/// Notes where section `ix` starts, unscrolled. Outside [`VisibleSetting`], so sections further
/// down the page are known as well.
fn section_mark(ix: usize, tops: SectionTops, scroll: ScrollHandle) -> AnyElement {
    canvas(
        move |bounds, _, _| {
            let top = bounds.top() - scroll.bounds().top() - scroll.offset().y;
            let mut tops = tops.borrow_mut();
            if tops.len() <= ix {
                tops.resize(ix + 1, px(0.));
            }
            tops[ix] = top;
        },
        |_, (), _, _| {},
    )
    .absolute()
    .top_0()
    .size_0()
    .into_any_element()
}

/// The section at the top of the page: the last one that has reached it, or the one just picked
/// while the page is too short to bring it up there.
fn section_at(tops: &[gpui::Pixels], scroll: &ScrollHandle, picked: Option<usize>) -> usize {
    let offset = -scroll.offset().y;
    if let Some(picked) = picked
        && tops
            .get(picked)
            .is_some_and(|top| section_offset(*top).min(scroll.max_offset().y) == offset)
    {
        return picked;
    }
    tops.iter()
        .rposition(|top| section_offset(*top) <= offset + theme::s_24())
        .unwrap_or(0)
}

/// How far the page scrolls to put a section that starts at `top` under its upper edge.
fn section_offset(top: gpui::Pixels) -> gpui::Pixels {
    (top - theme::s_8()).max(px(0.))
}

/// A settings group: a heading and one card of rows.
pub(super) fn group(title: Option<Cow<'static, str>>, rows: Vec<AnyElement>) -> Section {
    group_with(title, None, rows)
}

/// [`group`] with a one-line note under the heading.
pub(super) fn group_with(
    title: Option<Cow<'static, str>>,
    note: Option<Cow<'static, str>>,
    rows: Vec<AnyElement>,
) -> Section {
    let body = div()
        .flex()
        .flex_col()
        .children(title.clone().map(|title| heading(title, note, None)))
        .child(rows_card(rows))
        .into_any_element();
    match title {
        Some(title) => Section::new(title, body),
        None => body.into(),
    }
}

/// A section's heading: its name, an optional note under it and an optional button at the end.
pub(super) fn heading(
    title: Cow<'static, str>,
    note: Option<Cow<'static, str>>,
    action: Option<AnyElement>,
) -> AnyElement {
    div()
        .pb(theme::s_8())
        .px(theme::s_4())
        .flex()
        .items_center()
        .gap(theme::s_12())
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(theme::s_2())
                .child(
                    div()
                        .text_size(theme::fs_14())
                        .font_weight(theme::FW_STRONG)
                        .child(SharedString::from(title.into_owned())),
                )
                .children(note.map(row_desc)),
        )
        .children(action)
        .into_any_element()
}

/// The card around a section's rows. Rows keep a little distance from its edge, so the light
/// behind the one under the pointer stays inside the rounded corners.
pub(super) fn rows_card(rows: Vec<AnyElement>) -> AnyElement {
    div()
        .p(theme::s_4())
        .flex()
        .flex_col()
        .rounded(theme::r_12())
        .bg(theme::tile())
        .children(rows.into_iter().map(VisibleSetting))
        .into_any_element()
}

/// A settings row: name (and short description), control on the right. Used inside [`group`].
pub(super) fn card(
    title: impl Into<SharedString>,
    desc: Option<Cow<'static, str>>,
    control: AnyElement,
) -> AnyElement {
    let title = title.into();
    let target = setting_search::record(&title, desc.as_deref().unwrap_or_default(), None);
    setting_search::anchor(
        row_body(title.clone(), None, title, desc.map(row_desc), control).into_any_element(),
        target,
    )
}

/// A row that turns something on and off: a click anywhere on it works its switch.
pub(super) fn toggle(
    id: &'static str,
    title: impl Into<SharedString>,
    desc: Option<Cow<'static, str>>,
    on: bool,
    flip: impl Fn(&mut Settings) + 'static,
) -> AnyElement {
    toggle_with(id, None, title, desc, on, None, flip)
}

/// [`toggle`] with an icon in front, or something `beside` the switch.
pub(super) fn toggle_with(
    id: &'static str,
    icon: Option<Icon>,
    title: impl Into<SharedString>,
    desc: Option<Cow<'static, str>>,
    on: bool,
    beside: Option<AnyElement>,
    flip: impl Fn(&mut Settings) + 'static,
) -> AnyElement {
    let title = title.into();
    let target = setting_search::record(&title, desc.as_deref().unwrap_or_default(), None);
    let flip = Rc::new(flip);
    let knob = switch(id, on, {
        let flip = Rc::clone(&flip);
        move |st| flip(st)
    });
    let control = match beside {
        Some(beside) => div()
            .flex()
            .items_center()
            .gap(theme::s_12())
            .child(beside)
            .child(knob)
            .into_any_element(),
        None => knob,
    };
    let row = row_body((id, 9usize), icon, title, desc.map(row_desc), control)
        .cursor_pointer()
        .hover(|d| d.bg(theme::wash()))
        .on_click(move |_, _, cx| flip_switch(id, &*flip, cx));
    setting_search::anchor(row.into_any_element(), target)
}

/// The one row layout every settings page uses: title over an optional second line, control on the
/// right; at least [`card_min_h()`] tall and vertically centered. `icon` is for rows that stand
/// for a thing with one (a drive, a menu command).
pub(super) fn row(
    icon: Option<Icon>,
    title: SharedString,
    desc: Option<AnyElement>,
    control: AnyElement,
) -> AnyElement {
    let target = setting_search::record(&title, "", None);
    let row = row_body(title.clone(), icon, title, desc, control);
    setting_search::anchor(row.into_any_element(), target)
}

fn row_body(
    id: impl Into<gpui::ElementId>,
    icon: Option<Icon>,
    title: SharedString,
    desc: Option<AnyElement>,
    control: AnyElement,
) -> gpui::Stateful<gpui::Div> {
    // The switch or dropdown on the right is named after the row for screen readers.
    let a11y = crate::a11y::active();
    row_frame()
        .id(id)
        .when(a11y, |d| d.child(crate::a11y::label_scope(title.clone())))
        .when_some(icon, |d, icon| row_icon(d, icon, theme::text_muted()))
        .child(row_text(title, desc))
        .child(div().flex_none().child(control))
        .when(a11y, |d| d.child(crate::a11y::end_label_scope()))
}

/// The box every row is laid out in.
pub(super) fn row_frame() -> gpui::Div {
    div()
        .min_h(card_min_h())
        .px(theme::s_12())
        .py(theme::s_8())
        .flex()
        .items_center()
        .gap(theme::s_16())
        .rounded(theme::r_8())
}

/// Picks one of a few options that fit side by side, all of them in sight.
fn segmented<T: Copy + PartialEq + 'static>(
    id: &'static str,
    options: &[(T, Cow<'static, str>)],
    current: T,
    apply: impl Fn(&mut Settings, T) + Clone + 'static,
) -> AnyElement {
    segmented_with(id, options, current, move |value, cx| {
        let apply = apply.clone();
        set(cx, move |st| apply(st, value));
    })
}

/// [`segmented`] where picking runs `pick`.
pub(super) fn segmented_with<T: Copy + PartialEq + 'static>(
    id: &'static str,
    options: &[(T, Cow<'static, str>)],
    current: T,
    pick: impl Fn(T, &mut App) + Clone + 'static,
) -> AnyElement {
    let chosen = options.iter().position(|(value, _)| *value == current).unwrap_or(0);
    let gap = theme::s_2();
    div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .a11y_lazy(gpui::Role::RadioGroup, String::new)
        .relative()
        .w(theme::scaled_px(112.) * options.len() as f32)
        .h(theme::h_ctl())
        .p(gap)
        .flex()
        .gap(gap)
        .rounded(theme::r_8())
        .bg(theme::segment_track())
        .child(crate::motion::segment_pill(
            (id, 1usize),
            chosen,
            options.len(),
            gap,
            gap,
            theme::r_8() - gap,
        ))
        .children(options.iter().enumerate().map(|(ix, (value, label))| {
            let (value, on) = (*value, ix == chosen);
            let pick = pick.clone();
            let label = SharedString::from(label.to_string());
            div()
                .id((id, ix + 2))
                .debug_selector(move || format!("{id}-{ix}"))
                .a11y_lazy(gpui::Role::RadioButton, || label.to_string())
                .aria_toggled(crate::a11y::toggled(on))
                .relative()
                .flex_1()
                .min_w_0()
                .h_full()
                .px(theme::s_4())
                .flex()
                .items_center()
                .justify_center()
                .rounded(theme::r_8() - gap)
                .cursor_pointer()
                .text_size(theme::fs_13())
                .when(!on, |d| {
                    d.text_color(theme::text_muted())
                        .hover(|d| d.text_color(theme::text()))
                })
                .child(div().truncate().child(label))
                .on_click(move |_, _, cx| pick(value, cx))
        }))
        .into_any_element()
}

/// A round color to pick, ringed while it is the chosen one.
fn swatch(
    id: (&'static str, usize),
    name: String,
    color: gpui::Rgba,
    selected: bool,
    pick: impl Fn(&mut App) + 'static,
) -> AnyElement {
    div()
        .id(id)
        .a11y_lazy(gpui::Role::RadioButton, || name.clone())
        .aria_toggled(crate::a11y::toggled(selected))
        .tooltip(super::tooltip(name))
        .size(theme::scaled_px(28.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(theme::R_FULL)
        .border_2()
        .border_color(if selected { theme::text() } else { theme::clear() })
        .cursor_pointer()
        .when(!selected, |d| d.hover(|d| d.border_color(theme::line_strong())))
        .child(
            div()
                .size(theme::scaled_px(20.))
                .rounded(theme::R_FULL)
                .border_1()
                .border_color(theme::line())
                .bg(color),
        )
        .on_click(move |_, _, cx| pick(cx))
        .into_any_element()
}

/// A row of [`swatch`]es, named after the chosen one.
fn swatch_row(title: Cow<'static, str>, chosen: String, swatches: Vec<AnyElement>) -> AnyElement {
    card(
        title,
        Some(chosen.into()),
        div()
            .flex()
            .gap(theme::s_2())
            .children(swatches)
            .into_any_element(),
    )
}

/// The preset colors as [`swatch`]es, numbered after the `first` ones of the row.
fn preset_swatches(
    id: &'static str,
    first: usize,
    chosen: Option<u32>,
    preview: fn(u32) -> gpui::Rgba,
    pick: impl Fn(u32, &mut App) + Clone + 'static,
) -> impl Iterator<Item = AnyElement> {
    theme::ACCENT_PRESETS.iter().enumerate().map(move |(ix, &(name, color))| {
        let pick = pick.clone();
        swatch(
            (id, first + ix),
            accent_name(name).into_owned(),
            preview(color),
            chosen == Some(color),
            move |cx| pick(color, cx),
        )
    })
}

/// Accent, a custom accent and the background tint.
fn color_rows(s: &Settings, page: &SettingsPage, window: &Window, cx: &App) -> Vec<AnyElement> {
    let color = |accent| match accent {
        Accent::Color(color) => Some(color),
        _ => None,
    };
    let accent = |accent: Accent, cx: &mut App| set(cx, move |st| st.accent = accent);
    let mut accents = vec![swatch(
        ("accent", 0),
        t!("accent.arke").into_owned(),
        theme::accent_default(),
        s.accent == Accent::Gho,
        move |cx| accent(Accent::Gho, cx),
    )];
    accents.extend(preset_swatches(
        "accent",
        1,
        color(s.accent),
        theme::accent_preview,
        move |color, cx| accent(Accent::Color(color), cx),
    ));
    if let Some(system) = crate::win::system_accent() {
        accents.push(swatch(
            ("accent-windows", 0),
            t!("settings.accent_windows").into_owned(),
            theme::accent_preview(system),
            s.accent == Accent::Windows,
            move |cx| accent(Accent::Windows, cx),
        ));
    }
    let tint = |tint: Tint, cx: &mut App| set(cx, move |st| st.tint = tint);
    let mut tints = vec![
        swatch(
            ("tint", 0),
            t!("tint.none").into_owned(),
            theme::tint_preview(None),
            s.tint == Tint::None,
            move |cx| tint(Tint::None, cx),
        ),
        swatch(
            ("tint", 1),
            t!("tint.accent").into_owned(),
            theme::signal(),
            s.tint == Tint::Accent,
            move |cx| tint(Tint::Accent, cx),
        ),
    ];
    let tinted = match s.tint {
        Tint::Color(color) => Some(color),
        _ => None,
    };
    tints.extend(preset_swatches(
        "tint",
        2,
        tinted,
        theme::accent_preview,
        move |color, cx| tint(Tint::Color(color), cx),
    ));
    vec![
        swatch_row(t!("settings.accent"), accent_label(s.accent), accents),
        card(
            t!("settings.accent_custom"),
            None,
            custom_accent(&page.accent_input, window, cx),
        ),
        swatch_row(t!("settings.tint"), tint_label(s.tint), tints),
    ]
}

/// Any other accent: a strip of hues and a hex field.
fn custom_accent(input: &Entity<TextInput>, window: &Window, cx: &App) -> AnyElement {
    let focused = input.focus_handle(cx).is_focused(window);
    let code = div()
        .w(theme::scaled_px(96.))
        .h(theme::h_ctl_sm())
        .px(theme::s_8())
        .flex()
        .items_center()
        .rounded(theme::r_8())
        .border_1()
        .text_size(theme::fs_12())
        .when(focused, |d| {
            d.bg(theme::surface()).border_color(theme::signal_line())
        })
        .when(!focused, |d| {
            d.bg(theme::wash()).border_color(theme::clear())
        })
        .child(input.clone());
    div()
        .flex()
        .items_center()
        .gap(theme::s_12())
        .child(hue_strip())
        .child(code)
        .into_any_element()
}

/// The color of the glass behind the window frame, while the blur is on.
fn blur_color_row(s: &Settings) -> AnyElement {
    let pick = |color: Option<u32>, cx: &mut App| {
        set_frame(cx, crate::settings::FrameControl::Tint(color));
    };
    let mut swatches = vec![swatch(
        ("blur-color", 0),
        t!("tint.none").into_owned(),
        theme::frame_solid(),
        s.window_blur_color.is_none(),
        move |cx| pick(None, cx),
    )];
    swatches.extend(preset_swatches(
        "blur-color",
        1,
        s.window_blur_color,
        theme::accent_preview,
        move |color, cx| pick(Some(color), cx),
    ));
    let chosen = s.window_blur_color.map_or_else(|| t!("tint.none").into_owned(), color_label);
    swatch_row(t!("settings.blur_color"), chosen, swatches)
}

/// Puts an icon at the start of a row; it moves when the pointer comes onto the row.
pub(super) fn row_icon(
    row: gpui::Stateful<gpui::Div>,
    icon: Icon,
    color: gpui::Rgba,
) -> gpui::Stateful<gpui::Div> {
    crate::icon_motion::attach(row, icon, theme::icon(), color, None)
}

/// Title and an optional second line.
pub(super) fn row_text(title: SharedString, desc: Option<AnyElement>) -> gpui::Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(theme::s_2())
        .text_size(theme::fs_14())
        .font_weight(theme::FW_STRONG)
        .child(title)
        .children(desc)
}

/// Second line of a row: a short description or status.
pub(super) fn row_desc(text: Cow<'static, str>) -> AnyElement {
    div()
        .font_weight(gpui::FontWeight::NORMAL)
        .text_size(theme::fs_12())
        .text_color(theme::text_subtle())
        .child(SharedString::from(text.into_owned()))
        .into_any_element()
}

/// Dropdown for picking one of a few options. The button shows the current value; the list checks the selected one.
/// While open, an invisible layer covers the rest so an outside click only closes the menu.
pub(super) fn choice<T: Copy + PartialEq + 'static>(
    id: &'static str,
    options: &[(T, Cow<'static, str>)],
    current: T,
    apply: impl Fn(&mut Settings, T) + Clone + 'static,
    ui: &Ui,
) -> AnyElement {
    choice_with(
        id,
        options,
        current,
        move |value, cx| {
            let apply = apply.clone();
            set(cx, move |st| apply(st, value));
        },
        None,
        ui,
    )
}

/// [`choice`] where picking runs `pick` (not necessarily a setting), and `fonts` optionally gives
/// each option's label its own font.
#[allow(
    clippy::too_many_lines,
    reason = "Button, list and outside layer are parts of one control; splitting them makes it harder to read"
)]
pub(super) fn choice_with<T: Copy + PartialEq + 'static>(
    id: &'static str,
    options: &[(T, Cow<'static, str>)],
    current: T,
    pick: impl Fn(T, &mut App) + Clone + 'static,
    fonts: Option<OptionFont>,
    ui: &Ui,
) -> AnyElement {
    let (open, cursor) = match ui.open {
        Some((open, cursor)) if open == id => (true, cursor),
        _ => (false, None),
    };
    let selected = options.iter().position(|(value, _)| *value == current);
    let at = selected.unwrap_or(0);
    let label = selected.map_or_default(|i| options[i].1.to_string());
    let label_font = fonts.as_ref().and_then(|font| font(at));
    let workspace = ui.workspace.clone();
    let long = options.len() > LONG_LIST;
    let button = div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .a11y_combo(label.clone(), open)
        .h(theme::h_ctl())
        .min_w(dropdown_min_w())
        .pl(theme::s_12())
        .pr(theme::s_8())
        .flex()
        .items_center()
        .justify_between()
        .gap(theme::s_12())
        .rounded(theme::r_8())
        .cursor_pointer()
        .when(open, |d| d.bg(theme::wash_strong()))
        .when(!open, |d| {
            d.bg(theme::wash()).hover(|s| s.bg(theme::wash_strong()))
        })
        .when(crate::liquid_glass::enabled(), |d| {
            d.relative()
                .children(crate::liquid_glass::button(theme::r_8()))
        })
        .child(
            div()
                .when_some(label_font, gpui::Styled::font_family)
                .child(label),
        )
        .child(
            svg()
                .path(Icon::ChevronRight.path())
                .flex_none()
                .size(theme::icon_sm())
                .text_color(theme::text_subtle())
                .with_transformation(gpui::Transformation::rotate(gpui::radians(
                    std::f32::consts::FRAC_PI_2,
                ))),
        )
        .on_click({
            let workspace = workspace.clone();
            let scroll = ui.list_scroll.clone();
            // Keep one compact list of values per button. Only allocate the keyboard
            // handler when the dropdown opens, never one closure per option per frame.
            let values: Vec<T> = options.iter().map(|(value, _)| *value).collect();
            let pick = pick.clone();
            move |_, _, cx| {
                let values = values.clone();
                let pick = pick.clone();
                // A long list opens scrolled to the current choice.
                if long {
                    scroll.scroll_to_item(at, gpui::ScrollStrategy::Center);
                }
                set_dropdown(
                    &workspace,
                    Some(Dropdown {
                        id,
                        cursor: at,
                        keyboard: false,
                        option_count: values.len(),
                        apply: std::rc::Rc::new(move |i, cx| {
                            if let Some(&value) = values.get(i) {
                                pick(value, cx);
                            }
                        }),
                        popup: crate::popup::Single::new(),
                    }),
                    cx,
                );
            }
        });
    // Where each button is, for its list to open under it.
    let buttons = std::rc::Rc::clone(&ui.buttons);
    let button = div().relative().child(button).child(
        canvas(
            move |bounds, _, _| {
                buttons.borrow_mut().insert(id, bounds);
            },
            |_, (), _, _| {},
        )
        // Pinned to the corner: without insets an absolute child sits where it would flow, here
        // below the button, and the list opened a button's height too low.
        .absolute()
        .top_0()
        .left_0()
        .size_full(),
    );
    if !open {
        return div().child(button).into_any_element();
    }
    let rows: std::rc::Rc<Vec<(T, SharedString)>> = std::rc::Rc::new(
        options
            .iter()
            .map(|(value, label)| (*value, SharedString::from(label.to_string())))
            .collect(),
    );
    let row = {
        let workspace = workspace.clone();
        move |ix: usize| {
            let (value, label) = rows[ix].clone();
            let on = value == current;
            let font = fonts.as_ref().and_then(|font| font(ix));
            let workspace = workspace.clone();
            let pick = pick.clone();
            div()
                .id((id, ix))
                .debug_selector(move || format!("{id}-{ix}"))
                .a11y(gpui::Role::ListBoxOption, label.clone())
                .aria_selected(on)
                .aria_position_in_set(ix)
                // Keep row height fixed when the list scrolls.
                .flex_none()
                .h(theme::h_ctl())
                .pl(theme::s_8())
                .pr(theme::s_16())
                .flex()
                .items_center()
                .gap(theme::s_8())
                .rounded(theme::r_4())
                .cursor_pointer()
                .hover(|s| s.bg(theme::wash()))
                // Keyboard cursor.
                .when(cursor == Some(ix), |d| d.bg(theme::wash_strong()))
                .when(on, |d| d.font_weight(theme::FW_STRONG))
                .child(
                    svg()
                        .path(Icon::Check.path())
                        .flex_none()
                        .size(theme::icon())
                        .text_color(if on { theme::signal() } else { theme::clear() }),
                )
                .child(match font {
                    // Font list: the name and a sample, both in that font.
                    Some(font) => div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(theme::s_16())
                        .font_family(font)
                        .child(div().min_w_0().truncate().child(label))
                        .child(
                            div()
                                .flex_none()
                                .text_color(theme::text_subtle())
                                .child(t!("settings.font_sample").into_owned()),
                        ),
                    None => div().child(label),
                })
                .on_click(move |_, _, cx| {
                    pick(value, cx);
                    set_dropdown(&workspace, None, cx);
                })
        }
    };
    let count = options.len();
    let row = std::rc::Rc::new(row);
    let list_scroll = ui.list_scroll.clone();
    // At least as wide as its button, like a Windows combo box, so the edges it is lined up with
    // match.
    let min_w = ui
        .buttons
        .borrow()
        .get(id)
        .map_or_else(dropdown_min_w, |b| b.size.width.max(dropdown_min_w()));
    // The list is drawn in a window of its own (`popup.rs`), under the button and past the
    // window's edge when it has to be; `Workspace::sync_dropdown_popup` opens it.
    *ui.panel.borrow_mut() = Some(std::rc::Rc::new(move |_: &mut Window, _: &mut App| {
        let row = std::rc::Rc::clone(&row);
        let list = if long {
            // Only the rows in view are built, each in its own font.
            let height = (theme::h_ctl() * count as f32).min(dropdown_max_h() - theme::s_8());
            div()
                .w(font_list_w())
                .child(
                    uniform_list((id, usize::MAX - 3), count, move |range, _, _| {
                        range.map(|ix| row(ix)).collect::<Vec<_>>()
                    })
                    .track_scroll(&list_scroll)
                    .h(height),
                )
                .into_any_element()
        } else {
            // Scrolls inside the panel: its background would count as content.
            div()
                .id((id, usize::MAX - 4))
                .max_h(dropdown_max_h() - theme::s_8())
                .overflow_y_scroll()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(theme::s_2())
                        .children((0..count).map(|ix| row(ix))),
                )
                .into_any_element()
        };
        div()
            .id((id, usize::MAX - 1))
            .role(gpui::Role::ListBox)
            .aria_size_of_set(count)
            .occlude()
            .max_h(dropdown_max_h())
            .min_w(min_w)
            .p(theme::s_4())
            .rounded(theme::r_8())
            .shadow(theme::elev_2())
            .child(crate::liquid_glass::popup_pane(theme::r_8()))
            .ui_font()
            .text_size(theme::fs_14())
            .text_color(theme::text())
            .child(list)
            .with_animation(
                (id, usize::MAX - 2),
                crate::liquid_glass::popup_animation(anim()),
                |el, t| {
                    let progress = crate::liquid_glass::popup_motion(t);
                    crate::motion::slide_in(el, progress, 0., -ANIM_SLIDE)
                },
            )
            .into_any_element()
    }));
    let scrim = deferred(
        anchored().position(point(px(0.), px(0.))).child(
            div()
                .id((id, usize::MAX))
                .w(ui.viewport.width)
                .h(ui.viewport.height)
                .occlude()
                .on_mouse_down(gpui::MouseButton::Left, move |_, _, cx| {
                    cx.stop_propagation();
                    set_dropdown(&workspace, None, cx);
                }),
        ),
    )
    .with_priority(1);
    div().child(button).child(scrim).into_any_element()
}

/// Expandable row. The whole header (name, description, current value, chevron) is clickable;
/// options appear below when expanded.
#[allow(
    clippy::too_many_arguments,
    reason = "an expander takes its title, state and body parts"
)]
pub(super) fn expander(
    id: &'static str,
    title: impl Into<SharedString>,
    desc: Cow<'static, str>,
    summary: AnyElement,
    open: bool,
    body: AnyElement,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let title: SharedString = title.into();
    let target = setting_search::record(&title, &desc, Some(id));
    let element = div()
        .flex()
        .flex_col()
        .child(
            row_frame()
                .id(id)
                .debug_selector(move || id.to_owned())
                .a11y_lazy(gpui::Role::Button, || title.to_string())
                .aria_expanded(open)
                .cursor_pointer()
                .hover(|d| d.bg(theme::wash()))
                .child(row_text(title, Some(row_desc(desc))))
                .child(div().flex_none().child(summary))
                .child(expand_arrow(id, open))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(page) = &mut this.settings_panel
                        && !page.expanded.remove(id)
                    {
                        page.expanded.insert(id);
                    }
                    cx.notify();
                })),
        )
        .child(crate::motion::smooth_height(
            (id, 2usize),
            div().when(open, |d| {
                d.child(
                div()
                    .px(theme::s_12())
                    .pt(theme::s_8())
                    .pb(theme::s_12())
                    .child(body)
                    .with_animation((id, 0usize), anim(), |el, t| {
                        crate::motion::slide_in(el, t, 0., -ANIM_SLIDE)
                    }),
                )
            }),
        ))
        .into_any_element();
    setting_search::anchor(element, target)
}

/// Colors of a preview tile's mini window.
#[derive(Clone, Copy)]
struct TileLook {
    frame: gpui::Rgba,
    paper: gpui::Rgba,
    /// Selected row label.
    ink: gpui::Rgba,
    /// Sidebar and secondary lines.
    faint: gpui::Rgba,
    accent: gpui::Rgba,
}

impl TileLook {
    /// The custom theme in this color, always a dark one.
    fn custom(rgb: u32) -> Self {
        let (frame, paper) = theme::custom_preview(rgb);
        Self { frame, paper, ..Self::mode(Some(DarkShade::Dark), false) }
    }

    /// The light or dark theme, whatever the current one is.
    fn mode(shade: Option<DarkShade>, show_tint: bool) -> Self {
        let look = theme::mode_preview(shade, show_tint);
        Self {
            frame: look.frame,
            paper: look.paper,
            ink: look.ink,
            faint: look.ink_faint,
            accent: look.accent,
        }
    }
}

/// A mini window (frame, sidebar, paper with a selected row, text lines and an on switch) that
/// fills the tile's preview area.
fn mini_window(look: TileLook) -> gpui::Div {
    let bar = |width: f32, color: gpui::Rgba| {
        div()
            .h(crate::theme::scaled_px(3.))
            .w(gpui::relative(width))
            .rounded(theme::R_FULL)
            .bg(color)
    };
    div()
        .size_full()
        .p(theme::s_6())
        .flex()
        .gap(theme::s_6())
        .bg(look.frame)
        // Sidebar.
        .child(
            div()
                .w(gpui::relative(0.2))
                .pt(theme::s_4())
                .flex()
                .flex_col()
                .gap(theme::s_4())
                .child(bar(0.9, look.faint))
                .child(bar(0.65, look.faint))
                .child(bar(0.8, look.faint)),
        )
        // Paper: selected row, two text lines, and an on switch in the corner.
        .child(
            div()
                .flex_1()
                .p(theme::s_6())
                .flex()
                .flex_col()
                .gap(theme::s_4())
                .rounded(theme::r_4())
                .bg(look.paper)
                // Selected row: the accent wash, as in the file list.
                .child(
                    div()
                        .flex()
                        .px(theme::s_4())
                        .py(theme::s_2())
                        .rounded(theme::r_4())
                        .bg(gpui::Rgba {
                            a: 0.2,
                            ..look.accent
                        })
                        .child(bar(0.6, look.ink)),
                )
                .child(bar(0.75, look.faint))
                .child(bar(0.5, look.faint))
                .child(
                    div().flex().justify_end().child(
                        div()
                            .w(crate::theme::scaled_px(16.))
                            .h(crate::theme::scaled_px(8.))
                            .rounded(theme::R_FULL)
                            .bg(look.accent),
                    ),
                ),
        )
}

/// A theme to pick: its picture, ringed in the accent while it is in use, and its name.
fn tile(
    id: (&'static str, usize),
    label: String,
    selected: bool,
    preview: gpui::Div,
    pick: impl Fn(&mut App) + 'static,
) -> AnyElement {
    div()
        .id(id)
        .a11y_lazy(gpui::Role::RadioButton, || label.clone())
        .aria_toggled(crate::a11y::toggled(selected))
        .min_w_0()
        .flex()
        .flex_col()
        .gap(theme::s_6())
        .cursor_pointer()
        .group("theme-tile")
        .child(
            div()
                .h(theme::scaled_px(104.))
                .p(theme::s_2())
                .rounded(theme::r_12())
                .border_2()
                .border_color(if selected { theme::signal() } else { theme::clear() })
                .when(!selected, |d| {
                    d.group_hover("theme-tile", |d| d.border_color(theme::line_strong()))
                })
                .child(preview.rounded(theme::r_8()).border_1().border_color(theme::line())),
        )
        .child(
            div()
                .truncate()
                .text_center()
                .text_size(theme::fs_12())
                .when(selected, |d| d.font_weight(theme::FW_STRONG))
                .when(!selected, |d| d.text_color(theme::text_muted()))
                .child(label),
        )
        .on_click(move |_, _, cx| pick(cx))
        .into_any_element()
}

/// Every theme as a picture of itself: follow Windows (half light, half dark), light, the dark
/// ones and the custom color, whose picker shows below while it is in use.
fn theme_section(
    s: &Settings,
    page: &SettingsPage,
    host: &Window,
    cx: &mut Context<Workspace>,
) -> Section {
    let title = t!("settings.theme");
    let target = setting_search::record(
        &SharedString::from(title.to_string()),
        &t!("settings.theme_desc"),
        None,
    );
    let window = |shade| mini_window(TileLook::mode(shade, s.theme != ThemeMode::Custom));
    // The dark half shows the right side of the same window, so the two halves line up.
    let half = |right: bool, look| {
        div().relative().w_1_2().h_full().overflow_hidden().child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .w(gpui::relative(2.))
                .map(|d| if right { d.right_0() } else { d.left_0() })
                .child(window(look).map(|d| {
                    let round = theme::r_8();
                    if right { theme::round_right(d, round) } else { theme::round_left(d, round) }
                })),
        )
    };
    let system = div()
        .size_full()
        .flex()
        .child(half(false, None))
        .child(half(true, Some(s.dark_shade)));
    let mut options = vec![
        (ThemeMode::System, None, system),
        (ThemeMode::Light, None, window(None)),
    ];
    options.extend(
        [
            DarkShade::Dark,
            DarkShade::DarkGray,
            DarkShade::Midnight,
            DarkShade::Pine,
            DarkShade::Plum,
        ]
        .map(|shade| (ThemeMode::Dark, Some(shade), window(Some(shade)))),
    );
    let custom = page.theme_picker.rgb();
    let workspace = cx.entity().downgrade();
    options.push((
        ThemeMode::Custom,
        None,
        mini_window(TileLook::custom(custom)),
    ));
    let tiles = options.into_iter().enumerate().map(|(ix, (mode, shade, preview))| {
        let selected = s.theme == mode && shade.is_none_or(|shade| s.dark_shade == shade);
        tile(
            ("theme", ix),
            theme_label(mode, shade.unwrap_or_default()),
            selected,
            preview,
            {
                let workspace = workspace.clone();
                move |cx| {
                    set(cx, |st| {
                        st.theme = mode;
                        if let Some(shade) = shade {
                            st.dark_shade = shade;
                        }
                        if mode == ThemeMode::Custom {
                            st.custom_theme_color.get_or_insert(custom);
                        }
                    });
                    if mode == ThemeMode::Custom {
                        // Straight to its color.
                        let _ = workspace.update(cx, |this, cx| {
                            if let Some(page) = &mut this.settings_panel {
                                page.expanded.insert("theme-color");
                            }
                            cx.notify();
                        });
                    }
                }
            },
        )
    });
    let grid = div()
        .id("theme")
        .debug_selector(|| "theme".to_owned())
        .a11y_lazy(gpui::Role::RadioGroup, || title.to_string())
        .grid()
        .grid_cols(4)
        .gap(theme::s_12())
        .children(tiles)
        .into_any_element();
    let color = (s.theme == ThemeMode::Custom).then(|| {
        let open = page.expanded.contains("theme-color");
        rows_card(vec![expander(
            "theme-color",
            t!("settings.theme_color"),
            t!("settings.theme_color_desc"),
            color_summary(gpui::rgb(custom), Accent::hex(custom)),
            open,
            if open {
                theme_color_control(page, host, cx)
            } else {
                div().into_any_element()
            },
            cx,
        )])
    });
    let body = div()
        .flex()
        .flex_col()
        .child(heading(title.clone(), None, None))
        .child(setting_search::anchor(grid, target))
        .child(crate::motion::smooth_height(
            "theme-custom",
            div().when_some(color, |d, color| d.pt(theme::s_12()).child(color)),
        ))
        .into_any_element();
    Section::new(title, body)
}

fn parse_theme_color(value: &str) -> Option<u32> {
    if !value.contains(',') {
        return Accent::parse_hex(value);
    }
    let mut parts = value.split(',');
    let mut rgb = 0;
    for _ in 0..3 {
        rgb = (rgb << 8) | u32::from(parts.next()?.trim().parse::<u8>().ok()?);
    }
    parts.next().is_none().then_some(rgb)
}

#[test]
fn custom_theme_color_accepts_rgb_and_hex() {
    assert_eq!(parse_theme_color("64, 128, 128"), Some(0x408080));
    assert_eq!(parse_theme_color("#408080"), Some(0x408080));
    assert_eq!(parse_theme_color("256, 0, 0"), None);
    assert_eq!(parse_theme_color("12, 34"), None);
    assert_eq!(parse_theme_color("12, 34, 56, 78"), None);
}

fn theme_color_control(
    page: &SettingsPage,
    window: &Window,
    cx: &Context<Workspace>,
) -> AnyElement {
    let input = &page.theme_color_input;
    let focused = input.focus_handle(cx).is_focused(window);
    let error = page.theme_color_error && parse_theme_color(input.read(cx).text()).is_none();
    let swatch = gpui::rgb(page.theme_picker.rgb());
    div()
        .flex()
        .flex_col()
        .gap(theme::s_12())
        .child(page.theme_picker.render(input, cx.entity_id()))
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(theme::s_8())
                .child(
                    div()
                        .w(theme::scaled_px(204.))
                        .h(theme::h_ctl_sm())
                        .px(theme::s_8())
                        .flex()
                        .items_center()
                        .gap(theme::s_8())
                        .rounded(theme::r_8())
                        .border_1()
                        .border_color(if error {
                            theme::danger()
                        } else if focused {
                            theme::signal_line()
                        } else {
                            theme::line_strong()
                        })
                        .bg(theme::surface())
                        .child(
                            div()
                                .flex_none()
                                .w(theme::s_12())
                                .h(theme::s_12())
                                .rounded(theme::R_FULL)
                                .bg(swatch),
                        )
                        .child(div().flex_1().min_w_0().child(input.clone())),
                )
                .child(text_button(
                    "apply-theme-color",
                    "Apply color",
                    cx.listener(|this, _, window, cx| this.apply_theme_color(window, cx)),
                )),
        )
        .when(error, |d| {
            d.child(
                div()
                    .text_size(theme::fs_12())
                    .text_color(theme::danger())
                    .child("Enter a hex color or three numbers from 0 to 255."),
            )
        })
        .into_any_element()
}

/// Right side of an expander header: the current color and its name.
fn color_summary(color: gpui::Rgba, label: String) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(theme::s_8())
        .text_size(theme::fs_12())
        .text_color(theme::text_muted())
        .child(
            div()
                .size(theme::icon())
                .rounded(theme::R_FULL)
                .border_1()
                .border_color(theme::line_strong())
                .bg(color),
        )
        .child(label)
        .into_any_element()
}

/// The name of a theme.
fn theme_label(mode: ThemeMode, shade: DarkShade) -> String {
    match (mode, shade) {
        (ThemeMode::System, _) => t!("settings.theme_system"),
        (ThemeMode::Light, _) => t!("settings.theme_light"),
        (ThemeMode::Custom, _) => t!("settings.theme_custom"),
        (ThemeMode::Dark, DarkShade::Dark) => t!("settings.theme_dark"),
        (ThemeMode::Dark, DarkShade::DarkGray) => t!("settings.theme_gray"),
        (ThemeMode::Dark, DarkShade::Midnight) => t!("settings.theme_midnight"),
        (ThemeMode::Dark, DarkShade::Pine) => t!("settings.theme_pine"),
        (ThemeMode::Dark, DarkShade::Plum) => t!("settings.theme_plum"),
    }
    .into_owned()
}

/// Name of the current accent: the swatch name, or the hex value for a custom color.
fn accent_label(accent: Accent) -> String {
    match accent {
        Accent::Gho => t!("accent.arke").into_owned(),
        Accent::Windows => t!("settings.accent_windows").into_owned(),
        Accent::Color(color) => color_label(color),
    }
}

fn color_label(color: u32) -> String {
    theme::ACCENT_PRESETS
        .iter()
        .find(|&&(_, preset)| preset == color)
        .map_or_else(
            || Accent::hex(color),
            |&(name, _)| accent_name(name).into_owned(),
        )
}

fn tint_label(tint: Tint) -> String {
    match tint {
        Tint::None => t!("tint.none").into_owned(),
        Tint::Accent => t!("tint.accent").into_owned(),
        Tint::Color(color) => color_label(color),
    }
}

/// The short font list contains the built-ins and fonts the user has saved.
fn font_card(s: &Settings, page: &SettingsPage, ui: &Ui, cx: &App) -> AnyElement {
    let current = theme::ui_font_label(&s.font);
    let (family, weight) = theme::ui_font_choice(current);
    let sample = div()
        .text_size(theme::fs_13())
        .text_color(theme::text_muted())
        .font_family(family.to_owned())
        .font_weight(weight)
        .child(t!("settings.font_sample").into_owned())
        .into_any_element();
    let workspace = ui.workspace.clone();
    let toggle = div()
        .id("font")
        .a11y_combo(current.to_owned(), page.font_picker_open)
        .flex()
        .items_center()
        .justify_between()
        .gap(theme::s_12())
        .min_w(dropdown_min_w())
        .px(theme::s_12())
        .h(theme::h_ctl())
        .rounded(theme::r_8())
        .bg(theme::wash())
        .hover(|d| d.bg(theme::wash_strong()))
        .cursor_pointer()
        .child(current.to_owned())
        .child(
            svg()
                .path(Icon::ChevronRight.path())
                .size(theme::icon_sm())
                .text_color(theme::text_muted()),
        )
        .on_click(move |_, window, cx| {
            let _ = workspace.update(cx, |this, cx| {
                let Some(page) = &mut this.settings_panel else {
                    return;
                };
                page.font_picker_open = !page.font_picker_open;
                page.browsing_fonts = false;
                page.font_search
                    .update(cx, |input, cx| input.set_text("", cx));
                if page.font_picker_open {
                    window.focus(&page.font_search.focus_handle(cx), cx);
                }
                cx.notify();
            });
        });
    let header = row(
        None,
        t!("settings.font").into_owned().into(),
        Some(sample),
        toggle.into_any_element(),
    );
    if !page.font_picker_open {
        return header;
    }

    let mut saved: Vec<_> = theme::bundled_font_labels().map(str::to_owned).collect();
    saved.push("Arial".to_owned());
    for name in &s.added_fonts {
        if !saved.iter().any(|item| item.eq_ignore_ascii_case(name)) {
            saved.push(name.clone());
        }
    }
    let query = page.font_search.read(cx).text().trim().to_lowercase();
    let options: Rc<Vec<String>> = Rc::new(if page.browsing_fonts {
        page.fonts
            .iter()
            .filter(|name| name.to_lowercase().contains(&query))
            .map(ToString::to_string)
            .collect()
    } else {
        saved
            .into_iter()
            .filter(|name| name.to_lowercase().contains(&query))
            .collect()
    });
    let count = options.len();
    let browsing = page.browsing_fonts;
    let workspace = ui.workspace.clone();
    let current = current.to_owned();
    let rows = uniform_list("font-choices", count, move |range, _, _| {
        range
            .map(|ix| {
                let name = options[ix].clone();
                let on = name.eq_ignore_ascii_case(&current);
                let (family, weight) = theme::ui_font_choice(&name);
                let family = family.to_owned();
                let workspace = workspace.clone();
                div()
                    .id(("font-choice", ix))
                    .a11y(gpui::Role::ListBoxOption, name.clone())
                    .aria_selected(on)
                    .w_full()
                    .h(theme::h_ctl())
                    .px(theme::s_8())
                    .flex()
                    .items_center()
                    .justify_between()
                    .rounded(theme::r_8())
                    .cursor_pointer()
                    .when(on, |d| d.bg(theme::wash_strong()))
                    .hover(|d| d.bg(theme::wash_strong()))
                    .child(
                        div()
                            .truncate()
                            .font_family(family)
                            .font_weight(weight)
                            .child(name.clone()),
                    )
                    .children(on.then(|| {
                        svg()
                            .path(Icon::Check.path())
                            .size(theme::icon_sm())
                            .text_color(theme::signal())
                    }))
                    .on_click(move |_, window, cx| {
                        set(cx, |settings| {
                            if browsing
                                && !theme::bundled_font_labels()
                                    .chain(["Allo", "Arial"])
                                    .any(|old| old.eq_ignore_ascii_case(&name))
                                && !settings
                                    .added_fonts
                                    .iter()
                                    .any(|old| old.eq_ignore_ascii_case(&name))
                            {
                                settings.added_fonts.push(name.clone());
                            }
                            settings.font = if name == theme::DEFAULT_UI_FONT_LABEL {
                                String::new()
                            } else {
                                theme::ui_font_label(&name).to_owned()
                            };
                        });
                        let _ = workspace.update(cx, |this, cx| {
                            if let Some(page) = &mut this.settings_panel {
                                page.font_picker_open = false;
                                window.focus(&page.focus, cx);
                            }
                            cx.notify();
                        });
                    })
            })
            .collect::<Vec<_>>()
    })
    .track_scroll(&page.font_scroll)
    .h(theme::h_ctl() * count.clamp(1, 8) as f32)
    .flex_none();
    let workspace = ui.workspace.clone();
    let add = div()
        .id("font-add")
        .a11y_button(t!("settings.font_add"))
        .h(theme::h_ctl())
        .px(theme::s_8())
        .flex()
        .items_center()
        .rounded(theme::r_8())
        .text_color(theme::signal())
        .hover(|d| d.bg(theme::wash()))
        .cursor_pointer()
        .child(if browsing {
            t!("settings.font_saved").into_owned()
        } else {
            t!("settings.font_add").into_owned()
        })
        .on_click(move |_, window, cx| {
            let _ = workspace.update(cx, |this, cx| {
                if let Some(page) = &mut this.settings_panel {
                    page.browsing_fonts = !page.browsing_fonts;
                    page.font_scroll
                        .scroll_to_item(0, gpui::ScrollStrategy::Top);
                    page.font_search
                        .update(cx, |input, cx| input.set_text("", cx));
                    window.focus(&page.font_search.focus_handle(cx), cx);
                }
                cx.notify();
            });
        });
    div()
        .child(header)
        .child(
            div()
                .flex()
                .justify_end()
                .px(theme::s_16())
                .pb(theme::s_12())
                .child(
                    div()
                        .w(font_list_w())
                        .max_w_full()
                        .flex()
                        .flex_col()
                        .gap(theme::s_4())
                        .p(theme::s_8())
                        .bg(theme::overlay())
                        .border_1()
                        .border_color(theme::line())
                        .rounded(theme::r_12())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(theme::s_8())
                                .id("font-query-icon")
                                .px(theme::s_8())
                                .h(theme::h_ctl())
                                .border_b_1()
                                .border_color(theme::line())
                                .map(|d| crate::icon_motion::attach(d, Icon::Search, theme::icon_sm(), theme::text_muted(), None))
                                .child(div().flex_1().min_w_0().child(page.font_search.clone())),
                        )
                        .when(count != 0, |d| {
                            d.child(crate::scrollbar::nested(
                                rows,
                                &page.font_scroll.0.borrow().base_handle,
                                Rc::clone(&page.font_scrollbar),
                            ))
                        })
                        .when(count == 0, |d| {
                            d.child(
                                div()
                                    .px(theme::s_8())
                                    .text_color(theme::text_muted())
                                    .child(t!("settings.font_no_results").into_owned()),
                            )
                        })
                        .child(add),
                ),
        )
        .into_any_element()
}

fn sidebar_icons(s: &Settings, page: &SettingsPage, window: &Window) -> AnyElement {
    size_slider(
        ("sidebar-icon-size", "reset-sidebar-icons"),
        (t!("settings.sidebar_icons"), t!("settings.sidebar_reset")),
        s.sidebar_icon_size,
        (16, 36),
        crate::settings::SIDEBAR_DEFAULT,
        &page.icon_drag,
        |size, cx| {
            SettingsStore::global(cx).update(cx, |store, cx| store.set_sidebar_icon_size(size, cx));
        },
        window,
    )
}

/// Size of file and folder icons in the Details view.
fn details_icons(s: &Settings, page: &SettingsPage, window: &Window) -> AnyElement {
    size_slider(
        ("details-icon-size", "reset-details-icons"),
        (t!("settings.details_icons"), t!("settings.details_icons_reset")),
        s.details_icon_size,
        crate::settings::DETAILS_ICON_RANGE,
        crate::settings::DETAILS_ICON_DEFAULT,
        &page.details_icon_drag,
        |size, cx| {
            SettingsStore::global(cx)
                .update(cx, |store, cx| store.update(|s| s.details_icon_size = size, cx));
        },
        window,
    )
}

/// A row with a slider for an icon size in pixels, marked at its default. The number beside it
/// puts the default back. `ids` and `texts` are the slider's and the number's.
#[allow(clippy::too_many_arguments, reason = "two callers, each argument named there")]
fn size_slider(
    ids: (&'static str, &'static str),
    texts: (Cow<'static, str>, Cow<'static, str>),
    value: u8,
    (low, high): (u8, u8),
    default: u8,
    drag: &Rc<std::cell::Cell<bool>>,
    set: fn(u8, &mut App),
    window: &Window,
) -> AnyElement {
    let value = value.clamp(low, high);
    let span = f32::from(high - low);
    let (title, reset) = texts;
    let slider = crate::slider::slider_with_mark(
        f32::from(value - low) / span,
        Some(f32::from(default - low) / span),
        Rc::clone(drag),
        Rc::new(move |fraction, _, cx| {
            set(low + (fraction.clamp(0., 1.) * span).round() as u8, cx);
        }),
    )
    .w((window.viewport_size().width * 0.20).clamp(theme::scaled_px(96.), slider_w()));
    card(
        title.clone(),
        None,
        div()
            .id(ids.0)
            .debug_selector(move || ids.0.to_owned())
            .a11y(gpui::Role::Slider, format!("{title} {value} px"))
            .flex()
            .items_center()
            .gap(theme::s_12())
            .child(slider)
            .child(
                div()
                    .id(ids.1)
                    .debug_selector(move || ids.1.to_owned())
                    .a11y_button(reset.clone())
                    .tooltip(super::tooltip(reset.into_owned()))
                    .w(theme::scaled_px(50.))
                    .py(theme::s_4())
                    .rounded(theme::r_4())
                    .text_center()
                    .text_size(theme::fs_13())
                    .text_color(theme::text())
                    .cursor_pointer()
                    .hover(|d| d.bg(theme::wash()))
                    .on_click(move |_, _, cx| set(default, cx))
                    .child(format!("{value} px")),
            )
            .into_any_element(),
    )
}

fn set_frame(cx: &mut App, change: crate::settings::FrameControl) {
    SettingsStore::global(cx).update(cx, |store, cx| store.set_frame(change, cx));
}

fn frame_slider(s: &Settings, page: &SettingsPage, blur: bool, window: &Window) -> AnyElement {
    use crate::settings::FrameControl;
    let (id, title, hint, value, drag) = if blur {
        (
            "window-blur",
            t!("settings.window_blur"),
            if s.window_transparency == 0 {
                t!("settings.window_blur_hidden")
            } else {
                t!("settings.window_blur_desc")
            },
            s.window_blur,
            &page.blur_drag,
        )
    } else {
        (
            "window-transparency",
            t!("settings.window_transparency"),
            t!("settings.window_transparency_desc"),
            s.window_transparency,
            &page.transparency_drag,
        )
    };
    let value = value.min(100);
    let slider = crate::slider::slider(
        f32::from(value) / 100.,
        Rc::clone(drag),
        Rc::new(move |fraction, _, cx| {
            let percent = (fraction * 100.).round() as u8;
            let change = if blur {
                FrameControl::Blur(percent)
            } else {
                FrameControl::Transparency(percent)
            };
            set_frame(cx, change);
        }),
    )
    .w((window.viewport_size().width * 0.20)
        .clamp(theme::scaled_px(96.), slider_w()));
    card(
        title.clone(),
        Some(hint),
        div()
            .id(id)
            .debug_selector(move || id.to_owned())
            .a11y(gpui::Role::Slider, format!("{title} {value}%"))
            .flex()
            .items_center()
            .gap(theme::s_8())
            .child(slider)
            .child(slider_value(format!("{value}%")))
            .into_any_element(),
    )
}

/// One slider for each part of Gho, with a mark where it is by default.
fn glass_rows(levels: &GlassLevels, page: &SettingsPage, window: &Window) -> Vec<AnyElement> {
    use crate::liquid_glass::Area;
    let width = (window.viewport_size().width * 0.20).clamp(theme::scaled_px(96.), slider_w());
    let mut rows: Vec<_> = Area::ALL
        .into_iter()
        .zip(&page.glass_drag)
        .map(|(area, drag)| {
            let (id, label) = match area {
                Area::General => ("glass-general", t!("settings.glass_general")),
                Area::Sidebar => ("glass-sidebar", t!("settings.glass_sidebar")),
                Area::QuickLook => ("glass-quick-look", t!("settings.glass_quick_look")),
                Area::Settings => ("glass-settings", t!("settings.glass_settings")),
                Area::Menus => ("glass-menus", t!("settings.glass_menus")),
            };
            let value = levels.get(area);
            let slider = crate::slider::slider_with_mark(
                f32::from(value) / 100.,
                Some(f32::from(GlassLevels::default().get(area)) / 100.),
                Rc::clone(drag),
                Rc::new(move |fraction, _, cx| {
                    let percent = (fraction * 100.).round() as u8;
                    set_frame(cx, crate::settings::FrameControl::Glass(area, percent));
                }),
            )
            .w(width);
            let control = div()
                .id(id)
                .debug_selector(move || id.to_owned())
                .a11y(gpui::Role::Slider, format!("{label} {value}%"))
                .flex()
                .items_center()
                .gap(theme::s_8())
                .child(slider)
                .child(slider_value(if value == 0 {
                    t!("settings.glass_off").into_owned()
                } else {
                    format!("{value}%")
                }));
            card(label, None, control.into_any_element())
        })
        .collect();
    if *levels != GlassLevels::default() {
        rows.push(card(
            t!("settings.glass_reset_title"),
            None,
            text_button("glass-reset", t!("settings.glass_reset"), |_, _, cx| {
                set_frame(cx, crate::settings::FrameControl::ResetGlass);
            }),
        ));
    }
    rows
}

/// The number at the end of a slider, as wide for every value.
fn slider_value(text: String) -> gpui::Div {
    div()
        .w(theme::scaled_px(46.))
        .whitespace_nowrap()
        .text_right()
        .text_size(theme::fs_13())
        .text_color(theme::text_muted())
        .child(text)
}

/// Visible columns: a [`chip`] for each. The header's right-click menu flips the same settings.
fn columns_row(s: &Settings) -> AnyElement {
    use crate::prefs::Col;
    let title = SharedString::from(t!("settings.columns").into_owned());
    let desc = t!("settings.columns_desc");
    let target = setting_search::record(&title, &desc, None);
    let chips = Col::ALL.into_iter().filter(|&col| col != Col::Name).map(|col| {
        chip(
            ("col-chip", col as usize),
            col.label().into_owned(),
            col.enabled_in(s),
            move |cx| {
                set(cx, |st| {
                    if let Some(on) = col.setting(st) {
                        *on = !*on;
                    }
                });
            },
        )
    });
    // Under the name rather than beside it: there are too many for one line.
    let row = row_frame()
        .flex_col()
        .items_start()
        .gap(theme::s_8())
        .child(row_text(title, Some(row_desc(desc))).flex_none())
        .child(div().flex().flex_wrap().gap(theme::s_6()).children(chips))
        .into_any_element();
    setting_search::anchor(row, target)
}

/// Swatch name, shown as the hover tooltip.
fn accent_name(name: &str) -> Cow<'static, str> {
    match name {
        "blue" => t!("accent.blue"),
        "indigo" => t!("accent.indigo"),
        "purple" => t!("accent.purple"),
        "pink" => t!("accent.pink"),
        "red" => t!("accent.red"),
        "amber" => t!("accent.amber"),
        "green" => t!("accent.green"),
        "teal" => t!("accent.teal"),
        _ => t!("accent.graphite"),
    }
}

/// Hue strip: 36 cells, click to pick that hue.
fn hue_strip() -> impl IntoElement {
    div()
        .flex()
        .children((0..HUE_STEPS).map(|ix| {
            let color = theme::accent_from_hue(ix as f32 * HUE_STEP);
            div()
                .id(("accent-hue", ix))
                .w(crate::theme::scaled_px(8.))
                .h(crate::theme::scaled_px(16.))
                .when(ix == 0, |d| theme::round_left(d, theme::r_4()))
                .when(ix + 1 == HUE_STEPS, |d| theme::round_right(d, theme::r_4()))
                .bg(theme::accent_preview(color))
                .cursor_pointer()
                .on_click(move |_, _, cx| set(cx, |s| s.accent = Accent::Color(color)))
        }))
}

/// Switch: accent track with the thumb on the right when on. The one just clicked animates its thumb and color.
pub(crate) fn switch(
    id: &'static str,
    on: bool,
    toggle: impl Fn(&mut Settings) + 'static,
) -> AnyElement {
    // Track inner width is 32 (40 minus border and padding) and the thumb is 14, so it travels 18.
    const TRAVEL: f32 = 18.;
    let track_color = |on: bool| {
        if on {
            theme::signal()
        } else {
            theme::wash_strong()
        }
    };
    let thumb_color = |on: bool| {
        if on {
            theme::on_signal()
        } else {
            theme::text_muted()
        }
    };
    let playing = LAST_TOGGLE
        .get()
        .filter(|(last, _)| *last == id && crate::motion::enabled())
        .map(|(_, serial)| serial);
    // Animation progress 0 to 1; on moves right (0 to 1), off moves left (1 to 0).
    let place = move |t: f32| if on { t } else { 1. - t };
    let glass = crate::liquid_glass::enabled();
    let area = crate::liquid_glass::Area::current();
    let diameter = theme::scaled_px(14.);
    let knob = div().size(diameter).rounded(theme::R_FULL);
    let draw_thumb = move |el: gpui::Div, t: f32| {
        let _area = area.enter();
        let progress = if glass {
            crate::liquid_glass::spring(t).clamp(0., 1.05)
        } else {
            t
        };
        let at = place(progress);
        let color = theme::blend(thumb_color(false), thumb_color(true), at.clamp(0., 1.));
        let el = el.ml(theme::scaled_px(TRAVEL) * at);
        if glass {
            el.relative().children(crate::liquid_glass::surface(
                diameter / 2.,
                crate::liquid_glass::tint(color, 0.69),
                1.2,
                0.55,
            ))
        } else {
            el.bg(color)
        }
    };
    let thumb = match playing {
        Some(serial) => knob
            .with_animation(
                ("switch-thumb", serial),
                if glass {
                    Animation::new(std::time::Duration::from_millis(230))
                } else {
                    crate::motion::fast()
                },
                draw_thumb,
            )
            .into_any_element(),
        None => draw_thumb(knob, 1.).into_any_element(),
    };
    let track = div()
        .id(id)
        .a11y_switch(on)
        .debug_selector(|| id.to_owned())
        .w(crate::theme::scaled_px(40.))
        .h(crate::theme::scaled_px(20.))
        .flex()
        .items_center()
        .px(crate::theme::scaled_px(3.))
        .rounded(theme::R_FULL)
        .cursor_pointer()
        .border_1()
        .border_color(if on {
            theme::clear()
        } else {
            theme::line_strong()
        })
        .child(thumb)
        .on_click(move |_, _, cx| {
            // The row around it would switch back.
            cx.stop_propagation();
            flip_switch(id, &toggle, cx);
        });
    match playing {
        Some(serial) => track
            .with_animation(
                ("switch-track", serial),
                crate::motion::fast(),
                move |el, t| {
                    el.bg(theme::blend(
                        track_color(false),
                        track_color(true),
                        place(t),
                    ))
                },
            )
            .into_any_element(),
        None => track.bg(track_color(on)).into_any_element(),
    }
}

/// Switches `id`, which slides to its other side.
fn flip_switch(id: &'static str, flip: &dyn Fn(&mut Settings), cx: &mut App) {
    let serial = LAST_TOGGLE.get().map_or(0, |(_, serial)| serial + 1);
    LAST_TOGGLE.set(Some((id, serial)));
    set(cx, |st| flip(st));
}

/// "Remember view for each folder": the switch, and next to it a way to forget every folder.
/// The button only shows while something is remembered, so pressing it visibly does something.
fn folder_views_card(s: &Settings, cx: &mut App) -> AnyElement {
    let remembered = crate::folder_views::FolderViewStore::global(cx)
        .read(cx)
        .len();
    let reset = (remembered > 0).then(|| {
        text_button(
            "reset-folder-views",
            t!("settings.folder_views_reset"),
            |_: &ClickEvent, _, cx: &mut App| {
                let store = crate::folder_views::FolderViewStore::global(cx);
                store.update(cx, crate::folder_views::FolderViewStore::clear);
                // The settings page doesn't observe the memory; redraw so the button goes away
                cx.refresh_windows();
            },
        )
    });
    toggle_with(
        "folder-views",
        None,
        t!("settings.folder_views"),
        Some(t!("settings.folder_views_desc")),
        s.remember_folder_views,
        reset,
        |st| st.remember_folder_views = !st.remember_folder_views,
    )
}

/// "Rank by what you open": the switch, and a way to forget the history (only while there is
/// one, so pressing it visibly does something).
fn search_history_card(s: &Settings, cx: &mut App) -> AnyElement {
    let remembered = crate::search_history::SearchHistory::global(cx)
        .read(cx)
        .len();
    let clear = (remembered > 0
        || !crate::search_history::SearchHistory::recent_queries(cx).is_empty())
    .then(|| {
        text_button(
            "clear-search-history",
            t!("settings.search_history_clear"),
            |_: &ClickEvent, _, cx: &mut App| {
                let store = crate::search_history::SearchHistory::global(cx);
                store.update(cx, crate::search_history::SearchHistory::clear);
                // The settings page doesn't observe the history; redraw so the button goes away
                cx.refresh_windows();
            },
        )
    });
    toggle_with(
        "search-history",
        None,
        t!("settings.search_history"),
        Some(t!("settings.search_history_desc")),
        s.search_history,
        clear,
        |st| st.search_history = !st.search_history,
    )
}

pub(crate) fn text_button(
    id: &'static str,
    label: impl std::fmt::Display,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let label = SharedString::from(label.to_string());
    div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .a11y_button(label.clone())
        .h(theme::h_ctl_sm())
        .px(theme::s_12())
        .flex()
        .items_center()
        .rounded(theme::r_8())
        .bg(theme::wash())
        .cursor_pointer()
        .text_size(theme::fs_12())
        .map(|d| crate::liquid_glass::hover(d, theme::r_8()))
        .child(label)
        .on_click(move |event, window, cx| {
            // Not also a click on the row around it.
            cx.stop_propagation();
            on_click(event, window, cx);
        })
        .into_any_element()
}

/// "Live updates" button: installs or removes the background service (UAC prompt); shows text only while waiting.
/// Same action as the lightning button in the search scope bar, placed here so it is easier to find.
fn service_control(cx: &App) -> AnyElement {
    let (installed, outdated, busy) = crate::global_search::GlobalSearch::global(cx)
        .map_or_default(|g| {
            let g = g.read(cx);
            (
                g.service_installed == Some(true),
                g.service_outdated.is_some(),
                g.service_busy,
            )
        });
    if busy {
        return div()
            .text_size(theme::fs_12())
            .text_color(theme::text_muted())
            .child(t!("search.service_busy").to_string())
            .into_any_element();
    }
    let toggle = text_button(
        "search-service",
        if installed {
            t!("settings.service_remove")
        } else {
            t!("settings.service_install")
        },
        move |_: &ClickEvent, _, cx: &mut App| {
            if let Some(global) = crate::global_search::GlobalSearch::global(cx) {
                global.update(cx, |g, cx| g.set_service(!installed, cx));
                cx.refresh_windows();
            }
        },
    );
    if !(installed && outdated) {
        return toggle;
    }
    // Installing again copies this Gho's program over the service's and keeps its settings.
    let update = text_button(
        "search-service-update",
        t!("settings.service_update"),
        |_: &ClickEvent, _, cx: &mut App| {
            if let Some(global) = crate::global_search::GlobalSearch::global(cx) {
                global.update(cx, |g, cx| g.set_service(true, cx));
                cx.refresh_windows();
            }
        },
    );
    div()
        .flex()
        .gap(theme::s_8())
        .child(update)
        .child(toggle)
        .into_any_element()
}

/// The service row's description: what it does, or that it's from another version of Gho.
fn service_desc(cx: &App) -> Cow<'static, str> {
    let outdated = crate::global_search::GlobalSearch::global(cx).and_then(|g| {
        let g = g.read(cx);
        (g.service_installed == Some(true))
            .then(|| g.service_outdated.clone())
            .flatten()
    });
    if outdated.is_some() {
        t!("settings.service_outdated")
    } else {
        t!("settings.service_desc")
    }
}

/// Above this many indexed items, suggest adding only frequently used subfolders.
const LARGE_NETWORK_INDEX: usize = 1_000_000;

/// Settings › Search. The whole-PC switch comes first; all but the history only matters while it
/// is on, so it is dimmed and can't be clicked otherwise.
fn search_page(s: &Settings, cx: &mut Context<Workspace>) -> Vec<Section> {
    let on = s.global_search;
    let main = group(
        None,
        vec![toggle(
            "global-search",
            t!("settings.global_search"),
            Some(t!("settings.global_search_desc")),
            on,
            |st| st.global_search = !st.global_search,
        )],
    );
    let index = group(
        Some(t!("settings.search_index")),
        vec![
            toggle(
                "search-skip-build",
                t!("settings.skip_build_dirs"),
                Some(t!("settings.skip_build_dirs_desc")),
                s.search_skip_build_dirs,
                |st| st.search_skip_build_dirs = !st.search_skip_build_dirs,
            ),
            card(t!("settings.service"), Some(service_desc(cx)), service_control(cx)),
        ],
    );
    let ranking = group(
        Some(t!("settings.search_ranking")),
        vec![search_history_card(s, cx)],
    );
    let scope = group_with(
        Some(t!("settings.search_scope")),
        Some(t!("settings.search_scope_desc")),
        search_scope_rows(s, crate::win::fixed_drive_roots()),
    );
    let network = group_with(
        Some(t!("settings.search_network")),
        Some(t!("settings.search_network_desc")),
        network_search_rows(s, cx),
    );
    let mut out = vec![main];
    let [index, scope, network] = [index, scope, network].map(|section| Section {
        body: needs(on, section.body),
        ..section
    });
    // The history also fills Recent files on Home, so it can be cleared and switched off either way.
    out.extend([index, ranking, scope, network]);
    out
}

/// A section that only matters while `on`: otherwise dimmed, and a cover takes the clicks. The
/// wheel still goes through, so the page scrolls with the pointer over it.
fn needs(on: bool, section: AnyElement) -> AnyElement {
    if on {
        return section;
    }
    div()
        .relative()
        .child(div().opacity(0.45).child(section))
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .block_mouse_except_scroll()
                .cursor_default(),
        )
        .into_any_element()
}

/// Network locations: auto-add, then each searched or excluded location with its status.
/// Locations are added from the sidebar network context menu.
fn network_search_rows(s: &crate::settings::Settings, cx: &App) -> Vec<AnyElement> {
    let global = crate::global_search::GlobalSearch::global(cx);
    let drives = crate::win::network_drive_roots();
    let searched = s.searched_network(&drives);
    let state_of = |root: &PathBuf| -> Option<String> {
        let g = global.as_ref()?.read(cx);
        let n = g.net.iter().find(|n| n.root == *root)?;
        let count = n
            .status
            .count
            .map(|c| tn!("search.index_network_items", c).into_owned());
        Some(match (n.awake, count) {
            (false, Some(count)) => {
                format!(
                    "{count}{}{}",
                    t!("ops.separator"),
                    t!("search.index_network_dormant")
                )
            }
            (false, None) => t!("search.index_network_waiting").into_owned(),
            (true, None) => t!("search.index_network_building").into_owned(),
            (true, Some(count)) if n.offline => {
                format!("{count}{}", t!("search.index_network_unreachable"))
            }
            (true, Some(count)) => count,
        })
        .map(|text| {
            // Very large share: suggest excluding it and adding only common subfolders.
            if n.status.count.is_some_and(|c| c >= LARGE_NETWORK_INDEX) {
                format!(
                    "{text}{}{}",
                    t!("ops.separator"),
                    t!("search.index_network_large")
                )
            } else {
                text
            }
        })
    };
    let mut rows: Vec<AnyElement> = vec![toggle(
        "search-net-auto",
        t!("settings.search_network_auto"),
        None,
        s.search_network_auto,
        |st| st.search_network_auto = !st.search_network_auto,
    )];
    for (ix, root) in searched.iter().enumerate() {
        let target = root.clone();
        rows.push(network_row(
            ("search-net-remove", ix),
            Icon::NetDrive,
            root,
            state_of(root),
            false,
            t!("settings.search_network_skip").into_owned(),
            move |st| {
                st.search_network.retain(|p| *p != target);
                // Auto-added locations go on the exclusion list, otherwise they come back next time.
                if st.search_network_auto && !st.search_network_excluded.contains(&target) {
                    st.search_network_excluded.push(target.clone());
                }
            },
        ));
    }
    for (ix, root) in s.search_network_excluded.iter().enumerate() {
        let target = root.clone();
        rows.push(network_row(
            ("search-net-readd", ix),
            Icon::NetDrive,
            root,
            Some(t!("settings.search_network_excluded").into_owned()),
            true,
            t!("settings.search_network_readd").into_owned(),
            move |st| {
                st.search_network_excluded.retain(|p| *p != target);
                if !st.search_network_auto && !st.search_network.contains(&target) {
                    st.search_network.push(target.clone());
                }
            },
        ));
    }
    if rows.len() == 1 {
        rows.push(row(
            Some(Icon::NetDrive),
            SharedString::from(t!("settings.search_network_empty").into_owned()),
            None,
            div().into_any_element(),
        ));
    }
    rows
}

/// Element ids (must be `'static`), one per drive letter.
macro_rules! drive_ids {
    ($prefix:literal) => {
        [
            concat!($prefix, "A"),
            concat!($prefix, "B"),
            concat!($prefix, "C"),
            concat!($prefix, "D"),
            concat!($prefix, "E"),
            concat!($prefix, "F"),
            concat!($prefix, "G"),
            concat!($prefix, "H"),
            concat!($prefix, "I"),
            concat!($prefix, "J"),
            concat!($prefix, "K"),
            concat!($prefix, "L"),
            concat!($prefix, "M"),
            concat!($prefix, "N"),
            concat!($prefix, "O"),
            concat!($prefix, "P"),
            concat!($prefix, "Q"),
            concat!($prefix, "R"),
            concat!($prefix, "S"),
            concat!($prefix, "T"),
            concat!($prefix, "U"),
            concat!($prefix, "V"),
            concat!($prefix, "W"),
            concat!($prefix, "X"),
            concat!($prefix, "Y"),
            concat!($prefix, "Z"),
        ]
    };
}

/// Search scope switches, one per drive letter.
const DRIVE_SWITCH_IDS: [&str; 26] = drive_ids!("search-drive-");

/// The `'static` id for `root`'s drive letter from `ids`.
fn drive_id(ids: &[&'static str; 26], root: &std::path::Path) -> Option<&'static str> {
    let letter = root.to_string_lossy().chars().next()?.to_ascii_uppercase();
    letter
        .is_ascii_uppercase()
        .then(|| ids[(letter as u8 - b'A') as usize])
}

/// Search scope: a switch per local disk, plus excluded folders (added via the context menu) that can be restored.
fn search_scope_rows(s: &crate::settings::Settings, drives: Vec<PathBuf>) -> Vec<AnyElement> {
    use crate::global_search::same_path;
    let mut rows: Vec<AnyElement> = Vec::new();
    for root in drives {
        let Some(id) = drive_id(&DRIVE_SWITCH_IDS, &root) else {
            continue;
        };
        let on = !s.search_skipped_drives.iter().any(|d| same_path(d, &root));
        let target = root.clone();
        rows.push(toggle_with(
            id,
            Some(Icon::Drive),
            root.display().to_string(),
            None,
            on,
            None,
            move |st| {
                let before = st.search_skipped_drives.len();
                st.search_skipped_drives.retain(|d| !same_path(d, &target));
                if st.search_skipped_drives.len() == before {
                    st.search_skipped_drives.push(target.clone());
                }
            },
        ));
    }
    for (ix, folder) in s.search_excluded.iter().enumerate() {
        let target = folder.clone();
        rows.push(network_row(
            ("search-excluded-readd", ix),
            Icon::Folder,
            folder,
            Some(t!("settings.search_network_excluded").into_owned()),
            true,
            t!("settings.search_network_readd").into_owned(),
            move |st| st.search_excluded.retain(|p| !same_path(p, &target)),
        ));
    }
    rows
}

/// Location row in the settings row format: icon, path and status, and an action button (stop
/// searching / restore).
fn network_row(
    id: (&'static str, usize),
    icon: Icon,
    root: &std::path::Path,
    state: Option<String>,
    dimmed: bool,
    action: String,
    apply: impl Fn(&mut Settings) + 'static,
) -> AnyElement {
    let apply = std::rc::Rc::new(apply);
    let button = div()
        .id(id)
        .h(theme::h_ctl_sm())
        .px(theme::s_12())
        .flex()
        .items_center()
        .rounded(theme::r_8())
        .cursor_pointer()
        .text_size(theme::fs_12())
        .map(theme::soft_button)
        .child(action)
        .on_click(move |_: &ClickEvent, _, cx: &mut App| {
            let apply = Rc::clone(&apply);
            set(cx, move |st| apply(st));
        });
    let color = if dimmed {
        theme::text_disabled()
    } else {
        theme::text_muted()
    };
    let name = SharedString::from(root.display().to_string());
    row_icon(row_frame().id(name.clone()), icon, color)
        .child(
            row_text(
                name,
                state.map(|text| row_desc(Cow::Owned(text))),
            )
            .when(dimmed, |d| d.text_color(theme::text_muted())),
        )
        .child(div().flex_none().child(button))
        .into_any_element()
}
