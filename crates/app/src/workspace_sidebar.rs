//! Sidebar: favorite tiles, pins, This PC (an expandable folder tree), and tabs.
//!
//! Tree children are listed on a background thread (`Fs::read_dir`); the UI thread only renders results.
//! The context menu is the sidebar's own small menu (open in new tab, pin, favorites, ...).

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use arke_core::filetype::FileKind;
use gpui::{
    AnimationExt, AnyElement, App, ClickEvent, Context, Div, DragMoveEvent, Entity, ExternalPaths,
    MouseButton, MouseDownEvent, Pixels, Point, ScrollHandle, SharedString, Stateful, Window, div,
    prelude::*, px, relative, svg,
};
use rust_i18n::t;

use super::pindrop::{self, PinArea, PinDrops as _};
use super::{DraggedTab, Tab, Workspace};
use crate::a11y::A11yExt as _;
use crate::assets::Icon;
use crate::explorer::{DraggedFiles, Explorer, drop_external_into, drop_into, kind_icon};
use crate::settings::{FAVORITES_MAX, PinSlot, SettingsStore};
use crate::shell::{KnownFolder, Place, PlaceKind};
use crate::theme::{self, UiFont as _};
use crate::workspace::{Tooltip, TooltipBelowExt as _};

/// A single highlight per window. Only the selected row records geometry.
#[derive(Default)]
pub(super) struct SidebarHighlight {
    used: Cell<bool>,
    state: Rc<std::cell::RefCell<Option<HighlightFrame>>>,
}

struct HighlightFrame {
    key: PathBuf,
    from: gpui::Bounds<Pixels>,
    drawn: gpui::Bounds<Pixels>,
    target: gpui::Bounds<Pixels>,
    start: std::time::Instant,
}

impl SidebarHighlight {
    pub(super) fn begin_frame(&self) {
        if !self.used.replace(false) {
            self.state.borrow_mut().take();
        }
    }

    /// The highlight behind the chosen row `key`, moving there from the last one. `mark`: a short
    /// line in that color at its left edge, which moves along. `far`: it slides any distance.
    pub(super) fn draw(
        &self,
        key: &Path,
        fill: gpui::Rgba,
        mark: Option<gpui::Rgba>,
        far: bool,
    ) -> AnyElement {
        let paint = move |bounds: gpui::Bounds<Pixels>, window: &mut Window| {
            window.paint_quad(gpui::fill(bounds, fill).corner_radii(theme::r_8()));
            if let Some(mark) = mark {
                let line = gpui::Bounds::new(
                    bounds.origin + gpui::point(gpui::px(0.), theme::s_8()),
                    gpui::size(theme::s_2(), bounds.size.height - theme::s_8() * 2.),
                );
                window.paint_quad(gpui::fill(line, mark).corner_radii(theme::s_2() / 2.));
            }
        };
        // The same directory can be pinned and also visible in the tree.
        if self.used.replace(true) || !crate::motion::enabled() {
            return gpui::canvas(|_, _, _| (), move |bounds, (), window, _| paint(bounds, window))
                .absolute()
                .inset_0()
                .into_any_element();
        }
        let state = Rc::clone(&self.state);
        let key = key.to_owned();
        gpui::canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let now = std::time::Instant::now();
                let mut last = state.borrow_mut();
                let frame = last.get_or_insert_with(|| HighlightFrame {
                    key: key.clone(), from: bounds, drawn: bounds, target: bounds, start: now,
                });
                if frame.key != key {
                    frame.key.clone_from(&key);
                    // Nearby items slide. Distant destinations such as Settings
                    // settle locally instead of crossing unrelated sidebar rows.
                    let dy = frame.drawn.origin.y - bounds.origin.y;
                    frame.from = if !far && dy.abs() > theme::h_row() * 1.6 {
                        let mut local = bounds;
                        local.origin.y += dy.clamp(-theme::s_4(), theme::s_4());
                        local
                    } else {
                        frame.drawn
                    };
                    frame.target = bounds;
                    frame.start = now;
                } else if frame.target != bounds {
                    // Resizing, tree expansion and scrolling follow the layout immediately.
                    frame.from = bounds;
                    frame.target = bounds;
                }
                let duration = if (frame.from.origin.y - bounds.origin.y).abs() <= theme::s_4() {
                    crate::motion::MENU
                } else {
                    crate::motion::FAST
                };
                let t = now.duration_since(frame.start).as_secs_f32() / duration.as_secs_f32();
                let mut drawn = bounds;
                if frame.from != bounds && t < 1. {
                    let p = crate::motion::ease_out(t);
                    let mix = |a: Pixels, b: Pixels| a + (b - a) * p;
                    drawn.origin.x = mix(frame.from.origin.x, bounds.origin.x);
                    drawn.origin.y = mix(frame.from.origin.y, bounds.origin.y);
                    drawn.size.width = mix(frame.from.size.width, bounds.size.width);
                    drawn.size.height = mix(frame.from.size.height, bounds.size.height);
                    window.request_animation_frame();
                }
                frame.drawn = drawn;
                paint(drawn, window);
            },
        ).absolute().inset_0().into_any_element()
    }
}

impl Workspace {
    pub(super) fn sidebar_highlight(&self, key: &Path) -> AnyElement {
        self.sidebar_ui.highlight.draw(key, theme::selection(), None, false)
    }
}

/// One tree indent level.
fn tree_indent() -> gpui::Pixels {
    (theme::sidebar_width() * 0.08).clamp(theme::s_12(), theme::s_20())
}
/// Drive usage bar: thin, between the drive's name and its free space.
fn usage_bar_h() -> gpui::Pixels {
    crate::theme::scaled_px(4.)
}
/// Used share above which the usage bar turns red.
const USAGE_DANGER: f32 = 0.9;

/// Free space shown on a drive row: the text on the right and the used share for the bar.
struct DriveSpace {
    free: String,
    total: u64,
    used: f32,
}
/// Max subfolders listed per folder; past that a tree is not useful.
const TREE_MAX_CHILDREN: usize = 500;

/// Subfolders of a tree node; `None` while listing.
pub(super) type TreeChildren = Option<Vec<PathBuf>>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum SidebarAction {
    OpenDrive(PathBuf),
    OpenInNewWindow(PathBuf),
    CopyDrivePath(PathBuf),
    /// Gho's own Properties window; whether the item is a folder.
    ItemProperties(PathBuf, bool),
    TerminalHere(PathBuf),
    /// A recent file on Home: open it, go to its folder, pick a program, show it in Explorer.
    OpenFile(PathBuf),
    RevealFile(PathBuf),
    ChooseApp(PathBuf),
    FileInExplorer(PathBuf),
    DriveInExplorer(PathBuf),
    DriveProperties(PathBuf),
    OpenInNewTab(PathBuf),
    TogglePin(PathBuf),
    /// Move a tile down to the pinned list.
    MoveToList(PathBuf),
    /// Move a pinned list entry up to the tiles.
    MoveToTiles(PathBuf),
    /// A folder picked in the back or forward button's menu: `steps` down that pane's history,
    /// where `path` was when the menu opened.
    HistoryJump {
        pane: gpui::EntityId,
        back: bool,
        steps: usize,
        path: PathBuf,
    },
    /// The top row of a back or forward menu when the button goes to another tab first: one
    /// step across tabs, to pane `to` (showing `path`).
    TimelineStep {
        back: bool,
        to: gpui::EntityId,
        path: PathBuf,
    },
    CloseTab(usize),
    DuplicateTab(usize),
    CloseOtherTabs(usize),
    CloseAllTabs,
    CloseTabsRight(usize),
    /// The tab moves to a window of its own, as when dragged out.
    TabToWindow(usize),
    /// A new tab on Home.
    NewTab,
    TogglePinTab(usize),
    ReopenClosedTab,
    Unsplit(usize),
    /// Close a split tab's active side (Ctrl+W).
    CloseSide(usize),
    /// Windows "Map network drive" dialog.
    MapDrive,
    /// Windows "Disconnect network drive" dialog.
    DisconnectDrive(PathBuf),
    /// Eject a removable drive.
    EjectDrive(PathBuf),
    /// Rename a mapped drive or network place in place (the name is Gho's own).
    RenamePlace(PathBuf),
    /// Remove from the sidebar Network section.
    ForgetShare(PathBuf),
    /// Remove a saved SFTP/WebDAV location (and its saved password).
    ForgetRemote(PathBuf),
    /// Add to or remove from global search's network locations.
    ToggleSearchNetwork(PathBuf),
    /// Window menu (right click on the title bar).
    WindowMinimize,
    WindowMaximize,
    WindowRestore,
    WindowClose,
    OpenSettings,
    OpenRecycle,
    OpenRecycleInNewTab,
    /// Opens the page and asks there before anything is deleted.
    EmptyRecycle,
    SetRecyclePinned(bool),
    SetRecycleTile(bool),
}

/// A pinned folder being dragged, from the tiles or the list.
#[derive(Clone)]
pub(super) struct DraggedPin {
    pub(super) path: PathBuf,
    label: SharedString,
    icon: Icon,
    look: crate::folder_look::FolderLook,
    /// Dragged from the tiles: reorders them live while over other tiles (`workspace_tabdrag.rs`).
    pub(super) from_tile: bool,
}

impl Render for DraggedPin {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .h(theme::h_row())
            .px(theme::s_8())
            .flex()
            .items_center()
            .gap(theme::s_8())
            .rounded(theme::r_8())
            .bg(theme::overlay())
            .shadow(theme::elev_float())
            .ui_font()
            .text_size(theme::fs_14())
            .text_color(theme::text())
            .child(match self.icon {
                Icon::Folder => self.look.draw(theme::icon()),
                icon => crate::assets::tinted(icon, theme::icon(), theme::text_muted()),
            })
            .child(self.label.clone())
    }
}

struct DraggedDevice {
    path: PathBuf,
    label: String,
}

impl Render for DraggedDevice {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(theme::s_12())
            .py(theme::s_8())
            .rounded(theme::r_8())
            .bg(theme::overlay())
            .text_color(theme::text())
            .child(self.label.clone())
    }
}

fn this_pc_place(place: &Place) -> bool {
    matches!(
        place.kind,
        PlaceKind::Folder(KnownFolder::Profile)
            | PlaceKind::Cloud
            | PlaceKind::Drive { remote: false, .. }
            | PlaceKind::Wsl
    )
}

fn ordered_devices<'a>(places: &'a [Place], order: &[PathBuf]) -> Vec<&'a Place> {
    let mut devices: Vec<_> = places.iter().filter(|place| this_pc_place(place)).collect();
    devices.sort_by_key(|place| {
        order
            .iter()
            .position(|path| *path == place.path)
            .unwrap_or(usize::MAX)
    });
    devices
}

/// Starts a pin drag: records it (an empty list needs a drop target) and returns the drag preview.
fn start_pin_drag(
    workspace: &gpui::WeakEntity<Workspace>,
    dragged: &DraggedPin,
    cx: &mut App,
) -> Entity<DraggedPin> {
    let _ = workspace.update(cx, |ws, cx| {
        ws.dragging_pin = true;
        ws.tab_drag
            .start_tile(dragged.from_tile.then(|| dragged.path.clone()));
        cx.notify();
    });
    cx.new(|_| dragged.clone())
}

/// What the last rows of a place's menu change.
#[derive(Clone)]
enum MenuLook {
    /// A folder: its color and its symbol.
    Folder(PathBuf),
    /// Desktop, Downloads and the like: the color of their icon.
    Place(KnownFolder),
}

pub(super) struct SidebarMenu {
    position: Point<Pixels>,
    items: Vec<(SharedString, SidebarAction)>,
    /// The tabs when it opened: rows name tabs by index, so a tab opened or closed meanwhile
    /// would make them act on the wrong one; the menu closes instead.
    tabs: Vec<u64>,
    /// Whose look the menu's last rows set.
    look: Option<MenuLook>,
    /// The window it is drawn in (`popup.rs`).
    popup: crate::popup::Single,
    scroll: ScrollHandle,
    wheel: crate::wheel_scroll::WheelScroll,
}

/// Whether `dir` has at least one non-hidden subfolder. Stops at the first one.
fn has_subfolder(fs: &dyn arke_core::Fs, dir: &Path) -> bool {
    fs.read_dir(dir).is_ok_and(|iter| {
        iter.filter_map(Result::ok)
            .any(|e| e.is_dir_like() && !e.is_hidden())
    })
}

/// Display name: the folder name, or the full path for a drive root (C:\).
pub(super) fn display_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// Rows that belong together: a line is drawn where this changes from one row to the next.
const fn menu_group(action: &SidebarAction) -> u8 {
    use SidebarAction as A;
    match action {
        A::OpenDrive(_)
        | A::OpenInNewWindow(_)
        | A::OpenInNewTab(_)
        | A::OpenRecycle
        | A::OpenRecycleInNewTab
        | A::OpenFile(_)
        | A::RevealFile(_)
        | A::ChooseApp(_) => 1,
        A::TogglePin(_)
        | A::MoveToList(_)
        | A::MoveToTiles(_)
        | A::SetRecyclePinned(_)
        | A::SetRecycleTile(_) => 2,
        A::CopyDrivePath(_)
        | A::DriveInExplorer(_)
        | A::FileInExplorer(_)
        | A::TerminalHere(_) => 3,
        A::RenamePlace(_)
        | A::DisconnectDrive(_)
        | A::EjectDrive(_)
        | A::ToggleSearchNetwork(_)
        | A::ForgetShare(_)
        | A::ForgetRemote(_) => 4,
        A::DriveProperties(_) | A::ItemProperties(..) => 5,
        A::EmptyRecycle => 6,
        A::NewTab
        | A::DuplicateTab(_)
        | A::TogglePinTab(_)
        | A::TabToWindow(_)
        | A::ReopenClosedTab => 7,
        A::Unsplit(_) | A::CloseSide(_) => 8,
        A::CloseTab(_) | A::CloseOtherTabs(_) | A::CloseTabsRight(_) | A::CloseAllTabs => 9,
        A::WindowMinimize | A::WindowMaximize | A::WindowRestore | A::WindowClose => 10,
        A::OpenSettings => 11,
        _ => 0,
    }
}

/// The icon of a menu row, the same ones the file menu uses. Rows that close several tabs have
/// none: a column of crosses would say nothing.
const fn menu_icon(action: &SidebarAction) -> Option<Icon> {
    use SidebarAction as A;
    Some(match action {
        A::OpenDrive(_) | A::OpenRecycle | A::OpenFile(_) => Icon::Open,
        A::OpenInNewTab(_) | A::OpenRecycleInNewTab => Icon::TabOpen,
        A::OpenInNewWindow(_) | A::TabToWindow(_) => Icon::External,
        A::RevealFile(_) => Icon::Folder,
        A::ChooseApp(_) => Icon::OpenWith,
        A::TogglePin(_) | A::TogglePinTab(_) | A::SetRecyclePinned(_) => Icon::Pin,
        A::MoveToList(_) | A::SetRecycleTile(false) => Icon::ViewList,
        A::MoveToTiles(_) | A::SetRecycleTile(true) => Icon::ViewGrid,
        A::CopyDrivePath(_) => Icon::CopyPath,
        A::DriveInExplorer(_) | A::FileInExplorer(_) => Icon::Explorer,
        A::TerminalHere(_) => Icon::Terminal,
        A::RenamePlace(_) => Icon::Rename,
        A::MapDrive => Icon::NetDrive,
        A::EjectDrive(_) => Icon::Drive,
        A::ToggleSearchNetwork(_) => Icon::Search,
        A::DisconnectDrive(_)
        | A::ForgetShare(_)
        | A::ForgetRemote(_)
        | A::CloseTab(_)
        | A::CloseSide(_)
        | A::WindowClose => Icon::Close,
        A::DriveProperties(_) | A::ItemProperties(..) => Icon::Info,
        A::EmptyRecycle => Icon::Trash,
        A::NewTab => Icon::Plus,
        A::DuplicateTab(_) => Icon::Copy,
        A::ReopenClosedTab => Icon::Undo,
        A::Unsplit(_) => Icon::Split,
        A::WindowMinimize => Icon::WinMin,
        A::WindowMaximize => Icon::WinMax,
        A::WindowRestore => Icon::WinRestore,
        A::OpenSettings => Icon::Settings,
        _ => return None,
    })
}

/// The second, dimmer text of a menu row: the folder a history entry is in.
fn menu_detail(action: &SidebarAction) -> Option<SharedString> {
    match action {
        SidebarAction::HistoryJump { path, .. } | SidebarAction::TimelineStep { path, .. } => {
            arke_core::path::parent(path).map(|p| p.display().to_string().into())
        }
        _ => None,
    }
}

/// Icon for known folders and drives, shared by the sidebar and Ctrl+T.
pub(crate) const fn place_icon(kind: PlaceKind) -> Icon {
    match kind {
        PlaceKind::Folder(kf) => known_icon(kf),
        PlaceKind::Drive { remote: true, .. } => Icon::NetDrive,
        PlaceKind::Drive { .. } => Icon::Drive,
        PlaceKind::Wsl => Icon::Terminal,
        PlaceKind::Cloud => Icon::Cloud,
    }
}

pub(super) const fn known_icon(kf: KnownFolder) -> Icon {
    match kf {
        // A person, not the house: the house is the Home page.
        KnownFolder::Profile => Icon::KfUser,
        KnownFolder::Desktop => Icon::KfDesktop,
        KnownFolder::Downloads => Icon::KfDownload,
        KnownFolder::Documents => Icon::KfDocuments,
        KnownFolder::Pictures => Icon::KfPictures,
        KnownFolder::Music => Icon::KfMusic,
        KnownFolder::Videos => Icon::KfVideos,
    }
}

pub(super) fn scrolling(
    list: Stateful<Div>,
    items: Vec<AnyElement>,
    scroll: &ScrollHandle,
    wheel: &crate::wheel_scroll::WheelScroll,
    frame: Div,
) -> Div {
    let (list, capture) = wheel.bind(
        list.flex_initial()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(scroll)
            .children(items),
        scroll.clone(),
        false,
    );
    frame
        .relative()
        .flex()
        .flex_col()
        .child(list)
        .child(capture)
}

fn sidebar_group(items: Vec<AnyElement>) -> AnyElement {
    div()
        .flex_none()
        .flex()
        .flex_col()
        .gap(theme::s_4())
        .px(theme::s_4())
        .py(theme::s_2())
        .children(items)
        .into_any_element()
}

fn section_label(text: impl Into<SharedString>) -> impl IntoElement {
    let text: SharedString = text.into();
    div()
        .flex_none()
        .h(theme::h_row())
        .flex()
        .items_end()
        .px(theme::s_8())
        .pb(theme::s_4())
        .text_size(theme::fs_12())
        .font_weight(theme::FW_STRONG)
        .text_color(theme::text_muted())
        .child(text)
}

/// Context menu for folders in the tree or pinned list. `in_list` adds "Move to tiles"
/// unless the tiles are full.
fn folder_menu(
    path: &Path,
    pinned: bool,
    in_list: bool,
    tiles_full: bool,
) -> Vec<(SharedString, SidebarAction)> {
    let mut items = vec![
        (
            t!("sidebar.open_in_new_tab").to_string().into(),
            SidebarAction::OpenInNewTab(path.to_path_buf()),
        ),
        (
            if pinned {
                t!("sidebar.remove_favorite")
            } else {
                t!("sidebar.add_favorite")
            }
            .to_string()
            .into(),
            SidebarAction::TogglePin(path.to_path_buf()),
        ),
    ];
    if in_list && !tiles_full {
        items.push((
            t!("sidebar.move_to_tiles").to_string().into(),
            SidebarAction::MoveToTiles(path.to_path_buf()),
        ));
    }
    items
}

fn share_label(share: &Path) -> String {
    let s = share.to_string_lossy();
    let mut parts = s.trim_start_matches('\\').splitn(2, '\\');
    match (parts.next(), parts.next()) {
        (Some(server), Some(name)) => {
            t!("sidebar.share_label", share = name, server = server).into_owned()
        }
        _ => s.into_owned(),
    }
}

/// Sidebar label of a saved remote location: the folder and its server, or just the server.
fn remote_label(url: &Path) -> String {
    let Some(url) = arke_core::remote::RemoteUrl::from_path(url) else {
        return url.display().to_string();
    };
    match url.name() {
        Some(name) => t!(
            "sidebar.share_label",
            share = name,
            server = url.host_port()
        )
        .into_owned(),
        None => url.host_port(),
    }
}

/// What a place that can be renamed is called without a custom name: a mapped drive (its name
/// without the letter), a recently opened share or a saved remote location. `None` for the rest.
pub(super) fn place_default_name(
    settings: &crate::settings::Settings,
    places: &[Place],
    path: &Path,
) -> Option<String> {
    use crate::place_names::{drive_default_name, key};
    let same = |other: &Path| key(other) == key(path);
    if let Some(drive) = places
        .iter()
        .find(|p| matches!(p.kind, PlaceKind::Drive { remote: true, .. }) && same(&p.path))
    {
        return Some(drive_default_name(drive));
    }
    if settings.net_places.iter().any(|p| same(p)) {
        return Some(share_label(path));
    }
    settings
        .remote_places
        .iter()
        .any(|p| same(&p.url))
        .then(|| remote_label(path))
}

/// Button next to the Network header: opens Gho's "Add network location" dialog.
fn map_drive_button(cx: &mut Context<Workspace>) -> impl IntoElement + use<> {
    div()
        .id("map-network-drive")
        .a11y_button(t!("sidebar.add_location"))
        .size(theme::s_24())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(theme::r_8())
        .cursor_pointer()
        .map(|d| crate::liquid_glass::hover(d, theme::r_8()))
        .child(
            svg()
                .path(Icon::Plus.path())
                .size(theme::icon())
                .text_color(theme::text_subtle()),
        )
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            this.run_sidebar_action(SidebarAction::MapDrive, window, cx);
        }))
        .tooltip_below(t!("sidebar.add_location"))
}

/// Placeholder row while a tree node is listing its children.
fn loading_row(indent: Pixels) -> AnyElement {
    div()
        .flex_none()
        .h(theme::h_row())
        .flex()
        .items_center()
        .pl(indent)
        .text_size(theme::fs_12())
        .text_color(theme::text_subtle())
        .child(t!("info.loading").to_string())
        .into_any_element()
}

/// Lets sidebar items accept dropped files, from Gho or from Windows Explorer.
trait FileDropTarget: Sized {
    fn with_file_drop(self, dest: PathBuf, cx: &mut Context<Workspace>) -> Self;
}

impl FileDropTarget for gpui::Stateful<gpui::Div> {
    fn with_file_drop(self, dest: PathBuf, cx: &mut Context<Workspace>) -> Self {
        let external = dest.clone();
        let check = dest.clone();
        let hovered = dest.clone();
        // Hovering this folder during a drag opens it in the current tab after a countdown (see `spring.rs`).
        let spring_key = format!("side:{}", dest.display());
        let spring_bar = crate::spring::bar(&spring_key, cx);
        let workspace = cx.entity().downgrade();
        // Near the edge of a favorite or pinned folder, dragged folders are added to the sidebar
        // there instead (`workspace_pindrop.rs`), not dropped into this one. That is handled here:
        // GPUI ends the drag at the first target of its kind, even one that turns it down.
        self.relative()
            .children(spring_bar)
            .can_drop(move |value, window, cx| {
                pindrop::inserting(window, cx) || crate::explorer::accepts_drop(value, &check, cx)
            })
            .on_drag_move(move |e: &gpui::DragMoveEvent<DraggedFiles>, window, cx| {
                let inserting = pindrop::inserting(window, cx);
                if !inserting {
                    crate::explorer::report_drop_target(&hovered, e, cx);
                }
                crate::spring::hover_at(
                    spring_key.clone(),
                    crate::spring::Action::Open(hovered.clone()),
                    crate::spring::Target::Workspace(workspace.clone()),
                    !inserting && e.bounds.contains(&e.event.position),
                    e.event.position,
                    window,
                    cx,
                );
            })
            .drag_over::<DraggedFiles>(|s, _, window, cx| {
                if pindrop::inserting(window, cx) {
                    return s;
                }
                s.bg(theme::signal_wash())
                    .border_color(theme::signal_line())
            })
            .drag_over::<ExternalPaths>(|s, _, window, cx| {
                if pindrop::inserting(window, cx) {
                    return s;
                }
                s.bg(theme::signal_wash())
            })
            .on_drop(
                cx.listener(move |this, dragged: &DraggedFiles, window, cx| {
                    if !this.drop_files_to_pin(dragged, window, cx) {
                        drop_into(dragged, dest.clone(), window, cx);
                    }
                }),
            )
            .on_drop(cx.listener(move |this, paths: &ExternalPaths, window, cx| {
                if !this.drop_external_to_pin(paths, window, cx) {
                    let target = this.active_view().clone();
                    drop_external_into(paths, external.clone(), &target, window, cx);
                }
            }))
    }
}

/// Full labels already read on hover. Show a tooltip only for a clipped label.
fn tab_label(title: SharedString, pinned: bool) -> impl IntoElement {
    let width = Rc::new(Cell::new(px(0.)));
    let measured = Rc::clone(&width);
    div()
        .id("tab-label")
        .relative()
        .flex_1()
        .min_w_0()
        .truncate()
        .child(
            gpui::canvas(
                move |bounds, _, _| measured.set(bounds.size.width),
                |_, (), _, _| {},
            )
            .absolute()
            .inset_0(),
        )
        .child(title.clone())
        .tooltip_show_delay(Duration::from_millis(650))
        .tooltip(move |window, cx| {
            let size = if pinned {
                theme::fs_13()
            } else {
                theme::fs_14()
            };
            let weight = theme::FW_STRONG;
            let text = if crate::explorer::text_width(title.as_ref(), size, weight, window)
                > width.get() + px(1.)
            {
                title.clone()
            } else {
                SharedString::default()
            };
            // Longer names appear below the header and path row, away from the tab controls.
            let pad = (theme::h_bar() + theme::h_row() + theme::s_8() - window.mouse_position().y)
                .max(px(0.));
            cx.new(|_| super::TooltipBelow { text, pad }).into()
        })
}

pub(super) fn tooltip_text(
    text: String,
) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView + 'static {
    move |_, cx| cx.new(|_| Tooltip(text.clone().into())).into()
}

impl Workspace {
    /// Drops a dragged pin: reorders or moves it between tiles and list depending on the slot.
    fn place_pin(&mut self, path: &Path, slot: crate::settings::PinSlot, cx: &mut Context<Self>) {
        self.dragging_pin = false;
        self.tab_drag.end_tile();
        self.move_pin(path, slot, cx);
    }

    /// A pin dropped in a gap of the tile grid. A list entry goes in the last slot; a tile keeps the
    /// slot it reached while dragging.
    fn drop_pin_between_tiles(
        &mut self,
        dragged: &DraggedPin,
        last: usize,
        cx: &mut Context<Self>,
    ) {
        if dragged.from_tile {
            self.dragging_pin = false;
            self.tab_drag.end_tile();
            cx.notify();
        } else {
            self.place_pin(&dragged.path, crate::settings::PinSlot::Tile(last), cx);
        }
    }

    /// Moves a pin to `slot` and saves the new order, without ending the drag.
    pub(super) fn move_pin(
        &mut self,
        path: &Path,
        slot: crate::settings::PinSlot,
        cx: &mut Context<Self>,
    ) {
        let places = self.active_view().read(cx).places.clone();
        SettingsStore::global(cx).update(cx, |s, cx| {
            s.update(|st| st.place_pin(path, slot, &places), cx);
        });
        cx.notify();
    }

    /// Pinned list row: draggable, flashes when just added. A folder or tab dragged over its top or
    /// bottom edge goes in above or below it (`workspace_pindrop.rs`).
    fn pin_list_row(
        &self,
        ix: usize,
        path: &Path,
        row: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let workspace = cx.entity().downgrade();
        let dragged = DraggedPin {
            path: path.to_path_buf(),
            label: display_name(path).into(),
            icon: Icon::Folder,
            look: crate::folder_look::shown(path, cx),
            from_tile: false,
        };
        // Over this row, or over the "Pinned" heading (first in the list).
        let mark = match (self.pin_shown, self.pin_mark) {
            (Some(_), Some(m)) if m.area == PinArea::List && m.ix == ix => {
                Some(pindrop::insertion_mark(false, m.before))
            }
            (Some(PinSlot::List(0)), None) if ix == 0 => Some(pindrop::insertion_mark(false, true)),
            _ => None,
        };
        let row = div()
            .id(SharedString::from(format!("pin-row-{}", path.display())))
            .debug_selector(move || format!("pin-row-{ix}"))
            .relative()
            .rounded(theme::r_8())
            .child(row)
            .children(mark)
            .on_drag_move(
                cx.listener(move |this, e: &DragMoveEvent<DraggedTab>, _, cx| {
                    this.pin_hover(PinArea::List, ix, e, cx);
                }),
            )
            .on_drag_move(
                cx.listener(move |this, e: &DragMoveEvent<DraggedFiles>, _, cx| {
                    this.pin_hover(PinArea::List, ix, e, cx);
                }),
            )
            .on_drag_move(
                cx.listener(move |this, e: &DragMoveEvent<ExternalPaths>, _, cx| {
                    this.pin_hover(PinArea::List, ix, e, cx);
                }),
            )
            .with_pin_drops(cx)
            .on_drag(dragged, move |dragged, _, _, cx| {
                start_pin_drag(&workspace, dragged, cx)
            })
            .drag_over::<DraggedPin>(|s, _, _, _| s.bg(theme::signal_wash()))
            .on_drop(cx.listener(move |this, dragged: &DraggedPin, _, cx| {
                this.place_pin(&dragged.path, crate::settings::PinSlot::List(ix), cx);
            }));
        match crate::workspace::pin_flash(path) {
            // Just pinned here: background fades out from the accent color.
            Some(serial) => row
                .with_animation(
                    ("pin-flash", serial as usize),
                    gpui::Animation::new(crate::motion::FLASH),
                    |el, t| el.bg(theme::blend(theme::signal_wash(), theme::clear(), t)),
                )
                .into_any_element(),
            None => row.into_any_element(),
        }
    }

    /// Favorite tiles: the user's list, or six common folders by default.
    pub(super) fn favorites(&self, cx: &mut Context<Self>) -> Vec<(PathBuf, String, Icon)> {
        let places = self.active_view().read(cx).places.clone();
        let icon_for = |path: &Path| {
            match places.iter().find(|p| p.path == path) {
                Some(p) => place_icon(p.kind),
                // Neither a known folder nor a listed drive: drive roots (e.g. an unplugged USB
                // stick) get the drive icon, the rest a folder.
                None if path.parent().is_none() => Icon::Drive,
                None => Icon::Folder,
            }
        };
        let names = SettingsStore::global(cx)
            .read(cx)
            .settings
            .place_names
            .clone();
        let label_for = |path: &Path| {
            places.iter().find(|p| p.path == path).map_or_else(
                || display_name(path),
                |p| crate::place_names::place_label(&names, p),
            )
        };
        SettingsStore::global(cx)
            .read(cx)
            .settings
            .tiles(&places)
            .into_iter()
            .map(|p| {
                let (label, icon) = (label_for(&p), icon_for(&p));
                (p, label, icon)
            })
            .collect()
    }

    /// Sidebar shortcuts: draggable tiles and the row list below.
    #[allow(
        clippy::too_many_lines,
        reason = "tile and list drop targets are rendered together"
    )]
    fn render_pins(&self, current: Option<&Path>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let settings = &SettingsStore::global(cx).read(cx).settings;
        let pinned = settings.pinned.clone();
        // Nothing can be picked from the Recycle Bin.
        let recycle_pinned = settings.recycle_pinned && !crate::choose::active(cx);
        let recycle_as_tile = settings.recycle_as_tile;
        let places = self.active_view().read(cx).places.clone();
        let size = settings.sidebar_size();
        let favorites = self.favorites(cx);
        let width = theme::sidebar_full_width();
        let columns = if width < theme::scaled_px(224.) {
            2
        } else if width < theme::scaled_px(300.) {
            3
        } else {
            4
        };
        let tile_count = favorites.len();
        let tiles: Vec<AnyElement> = favorites
            .into_iter()
            .enumerate()
            .map(|(ix, (path, label, icon))| {
                let here = current == Some(path.as_path());
                let tile = self.render_tile(ix, &path, label, icon, here, size, cx);
                self.tile_drag_shell(ix, &path, tile, cx)
            })
            .collect();
        let mut pinned_rows = Vec::new();
        for (ix, path) in pinned.iter().enumerate() {
            let row_at = pinned_rows.len();
            let place = places.iter().find(|place| place.path == *path);
            let label = place.map_or_else(
                || display_name(path),
                |place| {
                    crate::place_names::place_label(
                        &SettingsStore::global(cx).read(cx).settings.place_names,
                        place,
                    )
                },
            );
            self.render_tree(
                path,
                label,
                None,
                place.map(|place| place_icon(place.kind)),
                0,
                current,
                &mut pinned_rows,
                cx,
            );
            // The list row itself (not its expanded children) is draggable: reorder or drop onto tiles.
            let row = pinned_rows.remove(row_at);
            pinned_rows.insert(row_at, self.pin_list_row(ix, path, row, cx));
        }
        // With an empty list, a dragged tile still needs somewhere to drop.
        let list_drop = (pinned.is_empty() && self.dragging_pin).then(|| {
            div()
                .id("pin-list-drop")
                .h(theme::h_row())
                .mx(theme::s_4())
                .flex()
                .items_center()
                .justify_center()
                .rounded(theme::r_8())
                .border_1()
                .border_dashed()
                .border_color(theme::line_strong())
                .text_size(theme::fs_12())
                .text_color(theme::text_muted())
                .child(t!("sidebar.drop_to_list").into_owned())
                .drag_over::<DraggedPin>(|s, _, _, _| {
                    s.bg(theme::signal_wash())
                        .border_color(theme::signal_line())
                })
                .on_drop(cx.listener(|this, dragged: &DraggedPin, _, cx| {
                    this.place_pin(&dragged.path, crate::settings::PinSlot::List(0), cx);
                }))
        });
        // A folder or tab over the tiles: they wash over, and an "Add to favorites" slot follows
        // the last one (`workspace_pindrop.rs`).
        let add_slot = self.render_add_favorite_slot(tile_count, size, cx);
        let mut out = vec![
            div()
                .id("pin-tiles")
                .debug_selector(|| "pin-tiles".to_owned())
                .flex_none()
                .grid()
                .grid_cols(columns)
                .gap(theme::s_4())
                .rounded(theme::r_8())
                .when(add_slot.is_some(), |d| d.bg(theme::signal_wash()))
                .children(tiles)
                .children(add_slot)
                .when(recycle_pinned && recycle_as_tile, |d| {
                    d.child(self.render_recycle_favorite(true, cx))
                })
                .on_drag_move(cx.listener(|this, e: &DragMoveEvent<DraggedTab>, _, cx| {
                    this.tiles_hover(e, cx);
                }))
                .on_drag_move(cx.listener(|this, e: &DragMoveEvent<DraggedFiles>, _, cx| {
                    this.tiles_hover(e, cx);
                }))
                .on_drag_move(
                    cx.listener(|this, e: &DragMoveEvent<ExternalPaths>, _, cx| {
                        this.tiles_hover(e, cx);
                    }),
                )
                .with_pin_drops(cx)
                .on_drop(cx.listener(move |this, dragged: &DraggedPin, _, cx| {
                    this.drop_pin_between_tiles(dragged, tile_count, cx);
                }))
                .into_any_element(),
        ];
        // The Recycle Bin is pinned by default and always sits last; it cannot be dragged.
        if recycle_pinned && !recycle_as_tile {
            pinned_rows.push(self.render_recycle_favorite(false, cx));
        }
        // No pins, no section. "Pin to sidebar" makes it appear; no placeholder text.
        if (!pinned_rows.is_empty() || list_drop.is_some()) && cx.has_active_drag() {
            out.push(
                div()
                    .id("pin-list-label")
                    .debug_selector(|| "pin-list-label".to_owned())
                    .relative()
                    .rounded(theme::r_8())
                    .h(theme::s_8())
                    // A folder or tab goes first in the list; with no folder pinned yet, the
                    // heading itself shows it.
                    .when(
                        pinned.is_empty() && self.pin_shown == Some(PinSlot::List(0)),
                        |d| d.child(pindrop::insertion_mark(false, false)),
                    )
                    .on_drag_move(cx.listener(|this, e: &DragMoveEvent<DraggedTab>, _, cx| {
                        this.pin_hover_at(PinSlot::List(0), e, cx);
                    }))
                    .on_drag_move(cx.listener(|this, e: &DragMoveEvent<DraggedFiles>, _, cx| {
                        this.pin_hover_at(PinSlot::List(0), e, cx);
                    }))
                    .on_drag_move(cx.listener(|this, e: &DragMoveEvent<ExternalPaths>, _, cx| {
                        this.pin_hover_at(PinSlot::List(0), e, cx);
                    }))
                    .with_pin_drops(cx)
                    // Dropping on the "Pinned" header puts it first in the list.
                    .on_drop(cx.listener(|this, dragged: &DraggedPin, _, cx| {
                        this.place_pin(&dragged.path, crate::settings::PinSlot::List(0), cx);
                    }))
                    .into_any_element(),
            );
        }
        out.extend(list_drop.map(IntoElement::into_any_element));
        // A parent for each pinned row, so a folder pinned and also shown under This PC doesn't
        // repeat an element id (the screen reader tree needs them unique). Each row stays its own
        // item of the scrolling list, so one cut off at its bottom is dimmed alone.
        out.extend(pinned_rows.into_iter().enumerate().map(|(ix, row)| {
            div()
                .id(("pinned", ix))
                .flex()
                .flex_col()
                .child(row)
                .into_any_element()
        }));
        out
    }

    /// The folder the sidebar marks as the current location. None while a page (Home, Settings...)
    /// covers the active tab: the folder under it isn't where the user is (#98).
    fn sidebar_here(&self, cx: &App) -> Option<PathBuf> {
        if self.page_shown() {
            return None;
        }
        self.active_view()
            .read(cx)
            .display_path()
            .map(Path::to_path_buf)
    }

    pub(super) fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let current = self.sidebar_here(cx);
        let places = self.active_view().read(cx).places.clone();
        let pins = self.render_pins(current.as_deref(), cx);
        let order = &SettingsStore::global(cx).read(cx).settings.this_pc_order;
        let ordered = ordered_devices(&places, order);
        let device_paths: Rc<[PathBuf]> = ordered.iter().map(|place| place.path.clone()).collect();
        let devices = ordered
            .into_iter()
            .enumerate()
            .map(|(index, place)| {
                let mut rows = Vec::new();
                self.render_device(place, current.as_deref(), &mut rows, cx);
                Self::device_drop_target(
                    index,
                    Rc::clone(&device_paths),
                    place.path.clone(),
                    rows,
                    cx,
                )
            })
            .collect::<Vec<_>>();
        let mut items = vec![sidebar_group(pins)];
        let tags = &SettingsStore::global(cx).read(cx).settings.labels;
        if tags.sidebar {
            let mut rows = vec![
                div()
                    .id("tag-section")
                    .cursor_pointer()
                    .child(section_label(if tags.collapsed {
                        "Tags  ›"
                    } else {
                        "Tags  ⌄"
                    }))
                    .on_click(cx.listener(|_, _, _, cx| {
                        crate::explorer::studio::change_labels(cx, |b| b.collapsed = !b.collapsed)
                    }))
                    .into_any_element(),
            ];
            if !tags.collapsed {
                for (i, tag) in tags.list.iter().enumerate() {
                    let title = tag.name.clone();
                    rows.push(
                        div()
                            .id(("tag-link", i))
                            .flex()
                            .items_center()
                            .gap(theme::s_8())
                            .h(theme::h_ctl_sm())
                            .px(theme::s_12())
                            .cursor_pointer()
                            .rounded(theme::r_8())
                            .hover(|s| s.bg(theme::wash()))
                            .child(
                                div()
                                    .size(theme::s_8())
                                    .rounded(theme::R_FULL)
                                    .bg(gpui::rgb(tag.color)),
                            )
                            .child(div().truncate().child(title.clone()))
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.active_view()
                                    .clone()
                                    .update(cx, |v, cx| v.filter_label(&title, cx));
                                this.focus_active(w, cx);
                            }))
                            .into_any_element(),
                    );
                }
            }
            items.push(sidebar_group(rows));
        }
        items.push(sidebar_group(
            std::iter::once(section_label(t!("sidebar.this_pc")).into_any_element())
                .chain(devices)
                .collect(),
        ));
        if cx
            .try_global::<crate::settings::GlobalSettings>()
            .is_none_or(|global| global.0.read(cx).settings.show_network_sidebar)
        {
            items.push(sidebar_group(self.render_network(
                &places,
                current.as_deref(),
                cx,
            )));
        }
        let places = div()
            .id("sidebar-places")
            .flex()
            .flex_col()
            .gap(theme::s_12());
        let places_area = scrolling(
            places,
            items,
            &self.sidebar_ui.places_scroll,
            &self.sidebar_ui.places_wheel,
            div()
                .debug_selector(|| "sidebar-places-frame".to_owned())
                .flex_1()
                // At least two rows stay visible, so it's clear this part scrolls too.
                .min_h(theme::h_row() * 2.),
        );
        div()
            .id("sidebar")
            .a11y(gpui::Role::Tree, t!("a11y.sidebar"))
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .pl(theme::s_12())
            .pr(theme::s_8())
            .pb(theme::s_8())
            .gap(theme::s_2())
            .child(places_area)
    }

    /// How far the sidebar's places scroll past what is shown (tests).
    #[cfg(test)]
    pub(crate) fn places_overflow_for_test(&self) -> Pixels {
        self.sidebar_ui.places_scroll.max_offset().y
    }

    /// Drops a tab onto empty space in the tab strip or list: moves it to the end.
    pub(super) fn drop_tab_at_end(
        &mut self,
        dragged: &DraggedTab,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The tab may already have moved during the drag; use its current index.
        let from = self.dragging_tab.take().unwrap_or(dragged.ix);
        let last = self.tabs.len().saturating_sub(1);
        self.move_tab(from, last, cx);
    }

    /// Network section: header (with map drive button), network drives, and recently opened shares.
    /// Shares are not contacted until clicked.
    fn render_network(
        &self,
        places: &[Place],
        current: Option<&Path>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut out = vec![
            div()
                .flex()
                .items_end()
                .child(div().flex_1().child(section_label(t!("sidebar.network"))))
                .child(map_drive_button(cx))
                .into_any_element(),
        ];
        for place in places
            .iter()
            .filter(|p| matches!(p.kind, PlaceKind::Drive { remote: true, .. }))
        {
            self.render_device(place, current, &mut out, cx);
        }
        // Stored newest first (for eviction) but listed by name, so rows don't jump around as
        // shares are visited.
        let mut shares = SettingsStore::global(cx)
            .read(cx)
            .settings
            .net_places
            .clone();
        shares.sort_by_cached_key(|s| s.to_string_lossy().to_lowercase());
        let names = SettingsStore::global(cx)
            .read(cx)
            .settings
            .place_names
            .clone();
        for share in &shares {
            self.render_tree(
                share,
                crate::place_names::shown_name(&names, share).unwrap_or_else(|| share_label(share)),
                None,
                Some(Icon::NetDrive),
                0,
                current,
                &mut out,
                cx,
            );
        }
        // Saved SFTP and WebDAV locations; not contacted until expanded or opened.
        let remotes: Vec<PathBuf> = SettingsStore::global(cx)
            .read(cx)
            .settings
            .remote_places
            .iter()
            .map(|p| p.url.clone())
            .collect();
        for url in &remotes {
            self.render_tree(
                url,
                crate::place_names::shown_name(&names, url).unwrap_or_else(|| remote_label(url)),
                None,
                Some(Icon::NetDrive),
                0,
                current,
                &mut out,
                cx,
            );
        }
        out
    }

    /// Build on demand so rendering a drive row never needs to probe its device.
    pub(super) fn open_place_menu(
        &mut self,
        position: Point<Pixels>,
        path: &Path,
        depth: usize,
        cx: &mut Context<Self>,
    ) {
        let items = self.tree_menu(path, depth, cx);
        self.open_sidebar_menu(position, items, cx);
        // Drives have their own icons; Desktop, Downloads and the like too, but those can be recolored.
        let place = self
            .active_view()
            .read(cx)
            .places
            .iter()
            .find(|place| place.path == path)
            .map(|place| place.kind);
        let look = match place {
            Some(PlaceKind::Folder(place)) => Some(MenuLook::Place(place)),
            None if path.parent().is_some() && !arke_core::remote::is_remote(path) => {
                Some(MenuLook::Folder(path.to_path_buf()))
            }
            _ => None,
        };
        if let Some(menu) = self.sidebar_menu.as_mut() {
            menu.look = look;
        }
    }

    /// One choice in [`Self::look_rows`] or [`Self::place_color_row`]. It leaves the menu open, so
    /// the choice can be seen and changed at once.
    fn look_cell(
        id: (&'static str, usize),
        name: &str,
        picked: bool,
        owner: Option<gpui::AnyWindowHandle>,
        cx: &mut Context<Self>,
        pick: impl Fn(&mut crate::settings::Settings) + 'static,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .debug_selector(move || format!("{}-{}", id.0, id.1))
            .a11y_lazy(gpui::Role::RadioButton, || t!(name).into_owned())
            .aria_toggled(crate::a11y::toggled(picked))
            .size(theme::s_24())
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(theme::r_8())
            .cursor_pointer()
            .when(picked, |d| d.bg(theme::wash_strong()))
            .when(!picked, |d| d.hover(|s| s.bg(theme::wash())))
            .on_click(crate::popup::listener_in(owner, cx, move |_, _: &ClickEvent, _, cx| {
                SettingsStore::global(cx).update(cx, |store, cx| store.update(&pick, cx));
                cx.notify();
            }))
    }

    /// The rows under a menu's entries, below a line.
    fn look_block(rows: impl IntoIterator<Item = Vec<Stateful<Div>>>) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap(theme::s_2())
            .px(theme::s_8())
            .child(div().h(px(1.)).mx(theme::s_4()).my(theme::s_4()).bg(theme::line()))
            .children(
                rows.into_iter()
                    .map(|cells| div().flex().justify_between().children(cells)),
            )
            .into_any_element()
    }

    /// A row in the menu of Desktop, Downloads and the like: the color of its icon. The ring in
    /// front is the color the icon came with.
    fn place_color_row(
        place: KnownFolder,
        owner: Option<gpui::AnyWindowHandle>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use crate::folder_look::Color;
        let now = SettingsStore::global(cx).read(cx).settings.place_colors.get(&place).copied();
        let own = theme::own_place_tint(known_icon(place))
            .map_or_else(theme::text_muted, |(line, _)| line);
        let original = Self::look_cell(
            ("place-color", 0),
            "sidebar.color_original",
            now.is_none(),
            owner,
            cx,
            move |prefs| {
                prefs.place_colors.remove(&place);
            },
        )
        .child(div().size(theme::s_12()).rounded(theme::R_FULL).border_2().border_color(own));
        let mut cells = vec![original];
        for (ix, color) in Color::ALL.into_iter().enumerate() {
            let cell = Self::look_cell(
                ("place-color", ix + 1),
                color.name(),
                now == Some(color),
                owner,
                cx,
                move |prefs| {
                    prefs.place_colors.insert(place, color);
                },
            );
            cells.push(cell.child(div().size(theme::s_12()).rounded(theme::R_FULL).bg(color.dot())));
        }
        Self::look_block([cells])
    }

    /// Two rows in a folder's menu: its color and its symbol in the sidebar.
    fn look_rows(path: &Path, owner: Option<gpui::AnyWindowHandle>, cx: &mut Context<Self>) -> AnyElement {
        use crate::folder_look::{Color, FolderLook, Symbol, of, set};
        let look = of(&SettingsStore::global(cx).read(cx).settings.folder_looks, path);
        let mut cell = |id: (&'static str, usize), name: &str, new: FolderLook| {
            let path = path.to_path_buf();
            Self::look_cell(id, name, new == look, owner, cx, move |prefs| {
                set(&mut prefs.folder_looks, &path, new);
            })
        };
        let colors: Vec<_> = Color::ALL
            .into_iter()
            .enumerate()
            .map(|(ix, color)| {
                let dot = div().size(theme::s_12()).rounded(theme::R_FULL).bg(color.dot());
                cell(("look-color", ix), color.name(), FolderLook { color, ..look }).child(dot)
            })
            .collect();
        let symbols: Vec<_> = Symbol::ALL
            .into_iter()
            .enumerate()
            .map(|(ix, symbol)| {
                let new = FolderLook { symbol, ..look };
                new.place(cell(("look-symbol", ix), symbol.name(), new), theme::icon())
            })
            .collect();
        Self::look_block([colors, symbols])
    }

    fn tree_menu(
        &self,
        path: &Path,
        depth: usize,
        cx: &mut Context<Self>,
    ) -> Vec<(SharedString, SidebarAction)> {
        let places = self.active_view().read(cx).places.clone();
        let settings = &SettingsStore::global(cx).read(cx).settings;
        let in_list = depth == 0 && settings.pinned.iter().any(|p| p == path);
        let tiles = settings.tiles(&places);
        let tile = tiles.iter().any(|p| p == path);
        let pinned = tile || settings.pinned.iter().any(|p| p == path);
        let mut items = folder_menu(path, pinned, in_list, tiles.len() >= FAVORITES_MAX);
        // A server's folders (SFTP, WebDAV) are nothing Windows can open.
        let windows = !arke_core::remote::is_remote(path);
        let drive = places.iter().find_map(|p| match p.kind {
            PlaceKind::Drive { remote, .. } if depth == 0 && p.path == path => Some(remote),
            _ => None,
        });
        items.insert(0, (t!("menu.open").into_owned().into(), SidebarAction::OpenDrive(path.into())));
        if windows {
            items.insert(2, (t!("menu.open_new_window").into_owned().into(), SidebarAction::OpenInNewWindow(path.into())));
        }
        items.push((t!("menu.copy_path").into_owned().into(), SidebarAction::CopyDrivePath(path.into())));
        if windows {
            items.push((t!("menu.open_in_explorer").into_owned().into(), SidebarAction::DriveInExplorer(path.into())));
            // Turned off in Settings for folders' menus: off here too.
            if !settings.menu_hidden.iter().any(|k| k == "terminal") {
                items.push((t!("menu.open_terminal").into_owned().into(), SidebarAction::TerminalHere(path.into())));
            }
        }
        let properties = windows.then(|| (
            t!("menu.properties").into_owned().into(),
            // Windows' dialog has the drive's tools (cleanup, error checking).
            if drive.is_some() {
                SidebarAction::DriveProperties(path.into())
            } else {
                SidebarAction::ItemProperties(path.into(), true)
            },
        ));
        if depth > 0 {
            items.extend(properties);
            return items;
        }
        if tile {
            let at = items
                .iter()
                .position(|(_, a)| matches!(a, SidebarAction::TogglePin(_)))
                .unwrap_or(0);
            items.insert(at + 1, (
                t!("sidebar.move_to_list").to_string().into(),
                SidebarAction::MoveToList(path.to_path_buf()),
            ));
        }
        let net_place = settings.net_places.iter().any(|p| p == path);
        let mapped = drive == Some(true);
        if (!settings.sidebar_collapsed || self.home_open())
            && place_default_name(settings, &places, path).is_some()
        {
            items.push((
                t!("menu.rename").to_string().into(),
                SidebarAction::RenamePlace(path.to_path_buf()),
            ));
        }
        if mapped {
            items.push((
                t!("sidebar.disconnect_drive").to_string().into(),
                SidebarAction::DisconnectDrive(path.to_path_buf()),
            ));
        }
        if drive == Some(false) && self.services.shell.is_ejectable(path) {
            items.push((
                t!("sidebar.eject").to_string().into(),
                SidebarAction::EjectDrive(path.to_path_buf()),
            ));
        }
        if mapped || net_place {
            let searched = crate::global_search::is_searched(settings, path);
            items.push((
                if searched {
                    t!("sidebar.unsearch_network")
                } else {
                    t!("sidebar.search_network")
                }
                .to_string()
                .into(),
                SidebarAction::ToggleSearchNetwork(path.to_path_buf()),
            ));
        }
        if net_place {
            items.push((
                t!("sidebar.forget_share").to_string().into(),
                SidebarAction::ForgetShare(path.to_path_buf()),
            ));
        }
        if settings.remote_places.iter().any(|p| p.url == path) {
            items.push((
                t!("sidebar.forget_share").to_string().into(),
                SidebarAction::ForgetRemote(path.to_path_buf()),
            ));
        }
        items.extend(properties);
        items
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "a tile needs its place, label, icon and state"
    )]
    fn render_tile(
        &self,
        ix: usize,
        path: &Path,
        label: String,
        icon: Icon,
        here: bool,
        size: Pixels,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let open = path.to_path_buf();
        let tab_path = path.to_path_buf();
        let menu_path = path.to_path_buf();
        let workspace = cx.entity().downgrade();
        let dragged = DraggedPin {
            path: path.to_path_buf(),
            label: label.clone().into(),
            icon,
            look: crate::folder_look::shown(path, cx),
            from_tile: true,
        };
        div()
            .id(SharedString::from(format!("tile-{}", path.display())))
            .debug_selector(move || format!("favorite-tile-{ix}"))
            .a11y_lazy(gpui::Role::TreeItem, || label.clone())
            .aria_selected(here)
            // Taller for a name on two lines, with the other tiles in its row.
            .min_h(size + theme::scaled_px(36.))
            .w_full()
            .pt(theme::s_8())
            .pb(theme::s_6())
            .flex()
            .flex_col()
            .items_center()
            .gap(theme::s_4())
            .rounded(theme::r_8())
            .cursor_pointer()
            .text_size(theme::fs_12())
            .when(here, |d| {
                d.relative().child(self.sidebar_highlight(path)).text_color(theme::text())
            })
            // No background by default (six gray tiles look heavy), only on hover. The current location gets the paper surface.
            .when(!here, |d| {
                d.text_color(theme::text_muted())
                    .hover(|s| {
                        let s = s.text_color(theme::text());
                        if crate::liquid_glass::enabled() { s } else { s.bg(theme::wash()) }
                    })
            })
            .when(crate::liquid_glass::enabled(), |d| d.relative().children(crate::liquid_glass::navigation_hover(theme::r_8())))
            .map(|d| match icon {
                Icon::Folder => crate::folder_look::shown(path, cx).place(d, size),
                _ => crate::icon_motion::place(d, icon, size, if here { theme::signal() } else { theme::text_muted() }),
            })
            .child(
                div()
                    .w_full()
                    .px(theme::s_2())
                    .line_height(gpui::relative(1.25))
                    .child(crate::fit_name::place(label.clone().into())),
            )
            .with_file_drop(path.to_path_buf(), cx)
            // Drag to reorder (live, see `tile_drag_shell`) or onto the list below.
            .on_drag(dragged, move |dragged, _, _, cx| {
                start_pin_drag(&workspace, dragged, cx)
            })
            // Only a list entry highlights its target; tiles make room instead.
            .drag_over::<DraggedPin>(|s, dragged, _, _| {
                if dragged.from_tile {
                    s
                } else {
                    s.bg(theme::signal_wash())
                }
            })
            .on_drop(cx.listener(move |this, dragged: &DraggedPin, _, cx| {
                cx.stop_propagation();
                this.place_pin(&dragged.path, crate::settings::PinSlot::Tile(ix), cx);
            }))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.navigate_active(open.clone(), window, cx);
            }))
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    this.open_in_background(tab_path.clone(), window, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    this.open_place_menu(e.position, &menu_path, 0, cx);
                }),
            )
            .tooltip(tooltip_text(
                t!("sidebar.tile_tooltip", label = label, path = path.display()).to_string(),
            ))
    }

    fn render_device(
        &self,
        place: &Place,
        current: Option<&Path>,
        out: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        let (icon, space) = match place.kind {
            PlaceKind::Drive { remote, space } => {
                (if remote { Icon::NetDrive } else { Icon::Drive }, space)
            }
            PlaceKind::Folder(kf) => (known_icon(kf), None),
            PlaceKind::Wsl => (Icon::Terminal, None),
            PlaceKind::Cloud => (Icon::Cloud, None),
        };
        // Drives show available space beside the usage bar.
        let space = space.filter(|&(_, total)| total > 0).map(|(free, total)| {
            let used = 1. - free as f32 / total as f32;
            DriveSpace {
                free: arke_core::format::format_size(free),
                total,
                used: used.clamp(0., 1.),
            }
        });
        let label = crate::place_names::place_label(
            &SettingsStore::global(cx).read(cx).settings.place_names,
            place,
        );
        self.render_tree(&place.path, label, space, Some(icon), 0, current, out, cx);
    }

    /// An entire device group accepts the drop. Its insertion line follows the move direction,
    /// so a group with expanded folders shows the line outside the group.
    fn device_drop_target(
        index: usize,
        order: Rc<[PathBuf]>,
        target: PathBuf,
        rows: Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .id(("this-pc-drop-target", index))
            .mb(theme::s_4())
            .flex()
            .flex_col()
            .flex_none()
            .gap(theme::s_2())
            .children(rows)
            .drag_over::<DraggedDevice>(move |style, drag, _, _| {
                match order.iter().position(|path| path == &drag.path) {
                    Some(source) if source < index => {
                        style.border_b_2().border_color(theme::signal())
                    }
                    Some(source) if source > index => {
                        style.border_t_2().border_color(theme::signal())
                    }
                    _ => style,
                }
            })
            .on_drop(cx.listener(move |this, drag: &DraggedDevice, _, cx| {
                this.move_this_pc_device(&drag.path, &target, cx);
                cx.stop_propagation();
            }))
            .into_any_element()
    }

    fn move_this_pc_device(&self, source: &Path, target: &Path, cx: &mut Context<Self>) {
        let settings = SettingsStore::global(cx);
        let prefs = &settings.read(cx).settings;
        let explorer = self.active_view().read(cx);
        let mut order: Vec<_> = ordered_devices(&explorer.places, &prefs.this_pc_order)
            .into_iter()
            .map(|place| place.path.clone())
            .collect();
        let (Some(from), Some(to)) = (
            order.iter().position(|path| path == source),
            order.iter().position(|path| path == target),
        ) else {
            return;
        };
        if from == to {
            return;
        }
        let moved = order.remove(from);
        order.insert(to, moved);
        // Keep disconnected devices in the saved list so they can reappear on reconnect.
        order.extend(
            prefs
                .this_pc_order
                .iter()
                .filter(|path| !explorer.places.iter().any(|place| &place.path == *path))
                .cloned(),
        );
        settings.update(cx, |store, cx| {
            store.update(|prefs| prefs.this_pc_order = order, cx)
        });
    }

    /// An expandable folder; renders subfolders recursively when open.
    #[allow(
        clippy::too_many_arguments,
        reason = "a tree row needs its place, depth and state"
    )]
    fn render_tree(
        &self,
        path: &Path,
        label: String,
        space: Option<DriveSpace>,
        icon: Option<Icon>,
        depth: usize,
        current: Option<&Path>,
        out: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        let expanded = self.expanded.contains(path);
        // Just toggled: animate the chevron and the rows that appear.
        let cue = (self.tree_cue.0.as_deref() == Some(path)
            && self.tree_cue.1.live_at(std::time::Instant::now()))
        .then(|| self.tree_cue.1.serial());
        let here = current == Some(path);
        let children = self.tree_children.get(path);
        // No chevron when the node was listed with no children, or a background check found no subfolders,
        // so users do not expand a folder only to find it empty.
        let leaf = matches!(children, Some(Some(list)) if list.is_empty())
            || self.tree_leaf.contains(path);
        let open = path.to_path_buf();
        let tab_path = path.to_path_buf();
        let menu_path = path.to_path_buf();
        let renaming = self.sidebar_rename_box(path);
        // Keep room for the label and disclosure button even in a deep tree.
        let indent = (tree_indent() * depth as f32)
            .min((theme::sidebar_width() - theme::scaled_px(132.)).max(theme::s_12()));
        let draggable = depth == 0
            && renaming.is_none()
            && self
                .active_view()
                .read(cx)
                .places
                .iter()
                .any(|place| place.path == path && this_pc_place(place));
        let drag = DraggedDevice {
            path: path.to_path_buf(),
            label: label.clone(),
        };
        let icon_size = SettingsStore::global(cx).read(cx).settings.sidebar_row_size();
        let look = crate::folder_look::shown(path, cx);
        out.push(
            div()
                .id(SharedString::from(format!(
                    "tree-{depth}-{}",
                    path.display()
                )))
                .a11y_lazy(gpui::Role::TreeItem, || label.clone())
                .debug_selector({
                    let label = label.clone();
                    move || format!("sidebar {label}")
                })
                .when_some(space.as_ref(), |d, capacity| {
                    let summary = format!(
                        "{} free of {}",
                        capacity.free,
                        arke_core::format::format_size(capacity.total),
                    );
                    d.aria_description(summary.clone())
                        .tooltip_show_delay(Duration::from_millis(500))
                        .tooltip(tooltip_text(summary))
                })
                .aria_level(depth)
                .aria_selected(here)
                .when(!leaf, |d| d.aria_expanded(expanded))
                .relative()
                .map(|d| if space.is_some() {
                    // Name, usage bar and free space under each other; a long name takes two lines.
                    d.min_h(theme::scaled_px(52.)).py(theme::s_6())
                } else {
                    let row = theme::h_row() + if depth == 0 { theme::s_6() } else { px(0.) };
                    d.h(row.max(icon_size + theme::s_8()))
                })
                .flex()
                .flex_none()
                .items_center()
                .gap(theme::s_4())
                .pl(indent + theme::s_4())
                .pr(theme::s_8())
                .rounded(theme::r_8())
                .cursor_pointer()
                // Current location: neutral wash.
                .when(here, |d| {
                    d.child(self.sidebar_ui.highlight.draw(path, theme::selection(), Some(theme::signal()), false))
                })
                .when(!here && (depth != 0 || !crate::liquid_glass::enabled()), |d| d.hover(|s| s.bg(theme::wash())))
                .when(depth == 0, |d| d.when(crate::liquid_glass::enabled(), |d| d.relative().children(crate::liquid_glass::navigation_hover(theme::r_8()))))
                .child(Self::tree_chevron(path, depth, expanded, leaf, cue, cx))
                .map(|d| match icon {
                    Some(icon) => crate::icon_motion::place(d, icon, icon_size,
                        if here { theme::signal() } else { theme::text_muted() }),
                    None => look.place(d, icon_size),
                })
                .child(match renaming {
                    Some(input) => crate::place_names::rename_box(input),
                    None => tree_label(label, space).into_any_element(),
                })
                .with_file_drop(path.to_path_buf(), cx)
                .when(draggable, |d| {
                    d.on_drag(drag, |drag, _, _, cx| cx.new(|_| DraggedDevice {
                        path: drag.path.clone(), label: drag.label.clone(),
                    }))
                })
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.navigate_active(open.clone(), window, cx);
                }))
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                        this.open_in_background(tab_path.clone(), window, cx);
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                        this.open_place_menu(e.position, &menu_path, depth, cx);
                    }),
                )
                .into_any_element(),
        );
        if !expanded {
            return;
        }
        let start = out.len();
        match children {
            Some(Some(list)) => {
                for child in list {
                    self.render_tree(
                        child,
                        display_name(child),
                        None,
                        None,
                        depth + 1,
                        current,
                        out,
                        cx,
                    );
                }
            }
            _ => out.push(loading_row(indent + tree_indent() + theme::s_32())),
        }
        // One cue per branch, even for directories with hundreds of children.
        // Keep labels readable from the first frame and preserve the row spacing.
        if let Some(serial) = cue
            && start < out.len()
            && crate::motion::enabled()
        {
            let branch = div()
                .flex()
                .flex_col()
                .flex_none()
                .gap(theme::s_2())
                .children(out.drain(start..))
                .with_animation(
                    gpui::ElementId::Name(format!("tree-in-{serial}").into()),
                    crate::motion::fast(),
                    |el, t| el.opacity(0.72 + 0.28 * t.clamp(0., 1.)),
                );
            out.push(branch.into_any_element());
        }
    }

    /// Expand chevron: right when collapsed, down when expanded. `cue`: just toggled, so it turns.
    fn tree_chevron(
        path: &Path,
        depth: usize,
        expanded: bool,
        leaf: bool,
        cue: Option<u64>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let toggle = path.to_path_buf();
        let turn = move |t: f32| {
            gpui::Transformation::rotate(gpui::percentage(if expanded {
                0.25 * t
            } else {
                0.25 * (1. - t)
            }))
        };
        let glyph = svg()
            .path(Icon::ChevronRight.path())
            .size(theme::icon_sm())
            .text_color(theme::text_subtle());
        let glyph = match cue {
            Some(serial) => glyph
                .with_animation(
                    ("chev-turn", serial),
                    gpui::Animation::new(crate::motion::FAST)
                        .with_easing(crate::motion::ease_in_out),
                    move |s, t| s.with_transformation(turn(t)),
                )
                .into_any_element(),
            None => glyph.with_transformation(turn(1.)).into_any_element(),
        };
        div()
            .id(SharedString::from(format!(
                "chev-{depth}-{}",
                path.display()
            )))
            .size(theme::s_20())
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(theme::r_4())
            .when(!leaf, |d| {
                d.hover(|s| s.bg(theme::wash_strong()))
                    .child(glyph)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.toggle_expand(toggle.clone(), cx);
                    }))
            })
    }

    /// Expands or collapses. Expanding lists subfolders on a background thread.
    pub(super) fn toggle_expand(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.tree_cue.0 = Some(path.clone());
        self.tree_cue.1.fire();
        if self.expanded.remove(&path) {
            cx.notify();
            return;
        }
        self.expanded.insert(path.clone());
        // Relist on every expand since the folder may have changed; show the old result meanwhile.
        self.tree_children.entry(path.clone()).or_insert(None);
        let fs = Arc::clone(&self.services.fs);
        let shell = Arc::clone(&self.services.shell);
        let (tx, rx) = flume::bounded::<(Vec<PathBuf>, Vec<PathBuf>)>(1);
        let dir = path.clone();
        let spawned = std::thread::Builder::new()
            .name("tree".into())
            .spawn(move || {
                let mut dirs: Vec<PathBuf> = match fs.read_dir(&dir) {
                    Ok(iter) => iter
                        .filter_map(Result::ok)
                        .filter(|e| e.is_dir_like() && !e.is_hidden())
                        .map(|e| arke_core::remote::canonical(dir.join(&*e.name)))
                        .take(TREE_MAX_CHILDREN)
                        .collect(),
                    Err(_) => Vec::new(),
                };
                // Same case-insensitive natural order as the file list.
                dirs.sort_by(|a, b| {
                    arke_core::sort::natural_cmp(
                        &display_name(a).to_lowercase(),
                        &display_name(b).to_lowercase(),
                    )
                });
                // Check each subfolder for nested folders and hide the chevron when there are none.
                // Local disks only; network paths can be slow.
                let leaves = if shell.is_local_disk(&dir) {
                    dirs.iter()
                        .filter(|d| !has_subfolder(fs.as_ref(), d))
                        .cloned()
                        .collect()
                } else {
                    Vec::new()
                };
                let _ = tx.send((dirs, leaves));
            });
        if spawned.is_err() {
            return;
        }
        cx.spawn(async move |this, cx| {
            if let Ok((dirs, leaves)) = rx.recv_async().await {
                let _ = this.update(cx, |this, cx| {
                    for dir in &dirs {
                        this.tree_leaf.remove(dir);
                    }
                    this.tree_leaf.extend(leaves);
                    this.tree_children.insert(path, Some(dirs));
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    // --- Context menu ---

    /// Tests: the entries of the menu a right click on the place's row opens.
    #[cfg(test)]
    pub(crate) fn place_menu_labels_for_test(
        &self,
        path: &Path,
        cx: &mut Context<Self>,
    ) -> Vec<String> {
        self.tree_menu(path, 0, cx)
            .into_iter()
            .map(|(label, _)| label.to_string())
            .collect()
    }

    /// Tests: "Rename" picked from the place's menu.
    #[cfg(test)]
    pub(crate) fn rename_place_from_menu_for_test(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run_sidebar_action(SidebarAction::RenamePlace(path.to_path_buf()), window, cx);
    }

    #[cfg(test)]
    pub(super) fn sidebar_menu_labels_for_test(&self) -> Option<Vec<String>> {
        let menu = self.sidebar_menu.as_ref()?;
        Some(menu.items.iter().map(|(l, _)| l.to_string()).collect())
    }

    #[cfg(test)]
    pub(super) fn sidebar_menu_action_for_test(&self, ix: usize) -> Option<SidebarAction> {
        self.sidebar_menu
            .as_ref()
            .filter(|m| m.tabs == self.tab_ids())?
            .items
            .get(ix)
            .map(|(_, a)| a.clone())
    }

    /// The second line of each row of the open menu ("" for none).
    #[cfg(test)]
    pub(super) fn sidebar_menu_details_for_test(&self) -> Option<Vec<String>> {
        let menu = self.sidebar_menu.as_ref()?;
        Some(
            menu.items
                .iter()
                .map(|(_, a)| menu_detail(a).map_or_default(|d| d.to_string()))
                .collect(),
        )
    }

    pub(super) fn open_sidebar_menu(
        &mut self,
        position: Point<Pixels>,
        items: Vec<(SharedString, SidebarAction)>,
        cx: &mut Context<Self>,
    ) {
        let tabs = self.tab_ids();
        self.sidebar_menu = Some(SidebarMenu {
            position,
            items,
            tabs,
            look: None,
            popup: crate::popup::Single::new(),
            scroll: Default::default(),
            wheel: Default::default(),
        });
        cx.stop_propagation();
        cx.notify();
    }

    fn tab_ids(&self) -> Vec<u64> {
        self.tabs.iter().map(|t| t.id).collect()
    }

    /// Closes the open menu if tabs were opened or closed since it opened (before paint, and
    /// before running a row).
    pub(super) fn drop_stale_menu(&mut self) {
        if self
            .sidebar_menu
            .as_ref()
            .is_some_and(|m| m.tabs != self.tab_ids())
        {
            self.sidebar_menu = None;
        }
    }

    /// The open menu is a back or forward menu with `pane`'s folders.
    pub(super) fn menu_lists_history_of(&self, pane: gpui::EntityId) -> bool {
        self.sidebar_menu.as_ref().is_some_and(|m| {
            m.items
                .iter()
                .any(|(_, a)| matches!(a, SidebarAction::HistoryJump { pane: p, .. } if *p == pane))
        })
    }

    /// Removes a saved remote location, and its saved password unless another saved location
    /// uses the same account.
    fn forget_remote(&self, url: &Path, cx: &mut Context<Self>) {
        SettingsStore::global(cx).update(cx, |s, cx| {
            s.update(|st| st.forget_remote_place(url), cx);
        });
        let Some(gone) = arke_core::remote::RemoteUrl::from_path(url) else {
            return;
        };
        let still_used = SettingsStore::global(cx)
            .read(cx)
            .settings
            .remote_places
            .iter()
            .filter_map(|p| arke_core::remote::RemoteUrl::from_path(&p.url))
            .any(|u| u.same_origin(&gone));
        if !still_used {
            let remotes = Arc::clone(&self.services.remotes);
            crate::explorer::spawn_thread("remote-forget", move || remotes.forget(&gone));
        }
    }

    #[allow(clippy::too_many_lines, reason = "One arm per sidebar action")]
    pub(super) fn run_sidebar_action(
        &mut self,
        action: SidebarAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sidebar_menu = None;
        match action {
            SidebarAction::OpenRecycle => self.open_recycle(false, window, cx),
            SidebarAction::OpenRecycleInNewTab => self.open_recycle(true, window, cx),
            SidebarAction::EmptyRecycle => self.empty_recycle(window, cx),
            SidebarAction::ItemProperties(path, dir) => {
                self.active_view()
                    .update(cx, |e, cx| e.open_properties(vec![(path, dir)], window, cx));
            }
            SidebarAction::TerminalHere(path) => self.active_view().read(cx).open_terminal(&[(path, true)]),
            SidebarAction::OpenFile(path) => self.home_file(&path, false, window, cx),
            SidebarAction::RevealFile(path) => self.home_file(&path, true, window, cx),
            SidebarAction::ChooseApp(path) => self.active_view().read(cx).choose_app(path, window),
            SidebarAction::FileInExplorer(path) => self.active_view().read(cx).open_in_explorer(path, true),
            SidebarAction::CloseTabsRight(ix) => self.close_tabs_right(ix, window, cx),
            SidebarAction::TabToWindow(ix) => self.tab_to_window(ix, window, cx),
            SidebarAction::NewTab => self.open_home_tab(window, cx),
            SidebarAction::SetRecyclePinned(pinned) => Self::set_recycle_pinned(pinned, cx),
            SidebarAction::SetRecycleTile(tile) => {
                SettingsStore::global(cx).update(cx, |store, cx| {
                    store.update(|settings| settings.recycle_as_tile = tile, cx);
                });
            }
            SidebarAction::OpenDrive(path) => {
                if self.home_open() {
                    self.home_opens_folder(path, window, cx);
                } else {
                    self.navigate_active(path, window, cx);
                }
            }
            SidebarAction::OpenInNewWindow(path) => crate::instance::open_new_window(Some(path)),
            SidebarAction::CopyDrivePath(path) => self.active_view().read(cx).copy_paths(&[(path, true)]),
            SidebarAction::DriveInExplorer(path) => self.active_view().read(cx).open_in_explorer(path, false),
            SidebarAction::DriveProperties(path) => {
                self.active_view().read(cx).drive_properties(path, Explorer::owner_from(window));
            }
            SidebarAction::OpenInNewTab(path) => {
                let at = self.active + 1;
                self.open_folder_tab(path, at, true, window, cx);
            }
            SidebarAction::TogglePin(path) => {
                let places = self.active_view().read(cx).places.clone();
                let mut went = None;
                SettingsStore::global(cx).update(cx, |s, cx| {
                    s.update(|st| went = st.toggle_pin(&path, &places), cx);
                });
                if went == Some(crate::settings::PinPlace::List) {
                    crate::workspace::flash_pin(path);
                    self.active_view().update(cx, |e, cx| {
                        e.notice = Some(t!("sidebar.pinned_to_list").into_owned());
                        cx.notify();
                    });
                }
            }
            SidebarAction::MoveToList(path) => {
                let places = self.active_view().read(cx).places.clone();
                SettingsStore::global(cx).update(cx, |s, cx| {
                    s.update(|st| st.move_to_list(&path, &places), cx);
                });
            }
            SidebarAction::MoveToTiles(path) => {
                let places = self.active_view().read(cx).places.clone();
                SettingsStore::global(cx).update(cx, |s, cx| {
                    s.update(
                        |st| {
                            st.move_to_tiles(&path, &places);
                        },
                        cx,
                    );
                });
            }
            SidebarAction::HistoryJump {
                pane,
                back,
                steps,
                path,
            } => {
                self.jump_in_history(pane, back, steps, &path, window, cx);
            }
            SidebarAction::TimelineStep { back, to, .. } => {
                self.timeline_step_to(back, to, window, cx);
            }
            SidebarAction::CloseTab(ix) => self.close_tab(ix, window, cx),
            SidebarAction::DuplicateTab(ix) => self.duplicate_tab(ix, window, cx),
            SidebarAction::CloseOtherTabs(ix) => self.close_other_tabs(ix, window, cx),
            SidebarAction::CloseAllTabs => self.close_all_tabs(window, cx),
            SidebarAction::TogglePinTab(ix) => self.toggle_pin(ix, cx),
            SidebarAction::ReopenClosedTab => {
                self.reopen_closed_tab(&super::ReopenClosedTab, window, cx);
            }
            SidebarAction::Unsplit(ix) => {
                let keep = self.tabs.get(ix).map_or(0, |t| t.active_pane);
                self.unsplit(ix, keep, window, cx);
            }
            SidebarAction::CloseSide(ix) => self.close_side(ix, window, cx),
            SidebarAction::MapDrive => {
                // Free drive letters (D to Z), derived from the drives already listed instead of asking the system.
                let used: Vec<char> = self
                    .active_view()
                    .read(cx)
                    .places
                    .iter()
                    .filter(|p| matches!(p.kind, PlaceKind::Drive { .. }))
                    .filter_map(|p| p.path.to_string_lossy().chars().next())
                    .map(|c| c.to_ascii_uppercase())
                    .collect();
                let letters = ('D'..='Z').filter(|c| !used.contains(c)).collect();
                self.open_net_dialog(
                    crate::net_dialog::NetDialogKind::Map { letters },
                    None,
                    window,
                    cx,
                );
            }
            SidebarAction::DisconnectDrive(drive) => self.disconnect_drive(drive, cx),
            SidebarAction::EjectDrive(drive) => self.eject_drive(drive, cx),
            SidebarAction::ToggleSearchNetwork(path) => {
                crate::global_search::toggle_network(path, cx);
            }
            SidebarAction::RenamePlace(path) => self.start_place_rename(&path, window, cx),
            SidebarAction::ForgetShare(share) => {
                SettingsStore::global(cx).update(cx, |s, cx| {
                    s.update(|st| st.forget_share(&share), cx);
                });
            }
            SidebarAction::ForgetRemote(url) => self.forget_remote(&url, cx),
            SidebarAction::WindowMinimize => window.minimize_window(),
            SidebarAction::WindowMaximize => window.zoom_window(),
            SidebarAction::WindowRestore => {
                if let Some(hwnd) = Explorer::owner_from(window) {
                    crate::win::restore_window(hwnd);
                }
            }
            SidebarAction::WindowClose => window.remove_window(),
            SidebarAction::OpenSettings => {
                self.open_settings(&super::OpenSettings, window, cx);
            }
        }
        cx.notify();
    }

    /// Moves every tab showing a folder on `drive` to the user folder, so nothing in Gho keeps
    /// the drive busy. Used by Gho's own eject and when Windows asks to remove the drive.
    pub(crate) fn leave_drive(&mut self, drive: &Path, cx: &mut Context<Self>) {
        let home = super::home();
        let views: Vec<_> = self
            .tabs
            .iter()
            .flat_map(|t| t.panes.iter().map(|p| p.view.clone()))
            .collect();
        for view in views {
            let on_drive = view
                .read(cx)
                .display_path()
                .is_some_and(|p| on_drive(p, drive));
            if on_drive {
                let home = home.clone();
                // Pinned tabs too: nothing may keep the drive busy.
                view.update(cx, |v, cx| {
                    v.navigate_unlocked(home, arke_core::NavKind::New, cx);
                });
            }
        }
    }

    /// Moves tabs on this drive to the user folder first (Gho's own watchers must not block the eject),
    /// then asks Windows to eject. Reports who holds the drive if it is in use.
    fn eject_drive(&mut self, drive: PathBuf, cx: &mut Context<Self>) {
        self.leave_drive(&drive, cx);
        let shell = Arc::clone(&self.active_view().read(cx).services.shell);
        let view = self.active_view().clone();
        let (tx, rx) = flume::bounded(1);
        let target = drive.clone();
        crate::explorer::spawn_thread("eject", move || {
            // Give tabs time to drop their watchers on this drive.
            std::thread::sleep(std::time::Duration::from_millis(300));
            let _ = tx.send(shell.eject_drive(&target));
        });
        cx.spawn(async move |this, cx| {
            // Shown in the notice as is; no reply (thread gone) has no reason.
            let result = match rx.recv_async().await {
                Ok(result) => result.map_err(|e| e.to_string()),
                Err(_) => Err(String::new()),
            };
            let name = drive.display().to_string();
            let _ = this.update(cx, |this, cx| {
                let notice = match result {
                    Ok(()) => {
                        this.reload_all_places(cx);
                        t!("eject.done", name = name).into_owned()
                    }
                    Err(error) => {
                        log::info!("eject {name} failed: {error}");
                        t!("eject.failed", name = name, error = error).into_owned()
                    }
                };
                view.update(cx, |v, cx| {
                    v.notice = Some(notice);
                    cx.notify();
                });
            });
        })
        .detach();
    }

    fn disconnect_drive(&mut self, drive: PathBuf, cx: &mut Context<Self>) {
        let shell = Arc::clone(&self.active_view().read(cx).services.shell);
        let view = self.active_view().clone();
        let (tx, rx) = flume::bounded(1);
        let target = drive.clone();
        crate::explorer::spawn_thread("net-disconnect", move || {
            let _ = tx.send(shell.net_disconnect(&target));
        });
        cx.spawn(async move |this, cx| {
            let result = match rx.recv_async().await {
                Ok(result) => result.map_err(|e| e.to_string()),
                Err(_) => Err(String::new()),
            };
            let _ = this.update(cx, |this, cx| match result {
                Ok(()) => this.reload_all_places(cx),
                Err(error) => {
                    log::info!("disconnect {} failed: {error}", drive.display());
                    view.update(cx, |v, cx| {
                        v.notice = Some(
                            t!(
                                "net.disconnect_failed",
                                name = drive.display(),
                                error = error
                            )
                            .into_owned(),
                        );
                        cx.notify();
                    });
                }
            });
        })
        .detach();
    }

    /// Windows' own map/disconnect network drive dialog, used when chosen from Gho's dialog.
    /// It has "Reconnect at sign-in", which is left for the user to decide there.
    pub(super) fn system_drive_dialog(
        &mut self,
        map: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shell = Arc::clone(&self.active_view().read(cx).services.shell);
        let owner = Explorer::owner_from(window);
        let (tx, rx) = flume::bounded(1);
        crate::explorer::spawn_thread("net-drive-dialog", move || {
            let result = if map {
                shell.map_drive_dialog(owner)
            } else {
                shell.disconnect_drive_dialog(owner)
            };
            let _ = tx.send(result);
        });
        cx.spawn(async move |this, cx| match rx.recv_async().await {
            Ok(Ok(true)) => {
                let _ = this.update(cx, |this, cx| {
                    for tab in &this.tabs {
                        for pane in &tab.panes {
                            pane.view.read(cx).reload_places();
                        }
                    }
                });
            }
            Ok(Err(err)) => log::warn!("network drive dialog failed: {err}"),
            _ => {}
        })
        .detach();
    }

    /// While the tab, sidebar or history menu is open, what stays in the window: closing it on a
    /// press anywhere in the window. The menu is drawn in a window of its own (`popup.rs`).
    pub(super) fn render_sidebar_menu(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let menu = self.sidebar_menu.as_mut()?;
        let at = crate::popup::to_screen(window, menu.position);
        menu.popup.ensure(
            || crate::popup::Anchor::At(at.0, at.1),
            |this: &mut Self| this.sidebar_menu.as_mut().map(|m| &mut m.popup),
            Self::sidebar_menu_panel,
            |this, _, cx| {
                this.sidebar_menu = None;
                cx.notify();
            },
            window,
            cx,
        );
        Some(
            div()
                .absolute()
                .size_0()
                .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    this.sidebar_menu = None;
                    cx.notify();
                }))
                .into_any_element(),
        )
    }

    /// The key that does what a menu row does, as set in Settings.
    fn menu_shortcut(&self, action: &SidebarAction, cx: &App) -> Option<String> {
        let id = match action {
            SidebarAction::NewTab => "new_tab",
            SidebarAction::ReopenClosedTab => "reopen_closed_tab",
            SidebarAction::OpenSettings => "open_settings",
            // It closes the active tab, or only the active side of a split one.
            SidebarAction::CloseTab(ix)
                if *ix == self.active && !self.tabs.get(*ix).is_some_and(Tab::is_split) =>
            {
                "close_tab"
            }
            SidebarAction::CloseSide(ix) if *ix == self.active => "close_tab",
            _ => return None,
        };
        let command = crate::commands::find(id)?;
        let store = SettingsStore::try_global(cx)?.read(cx);
        crate::commands::shown_key(command, &store.settings.shortcuts)
    }

    /// The tab, sidebar or history menu's panel, drawn in its own window.
    fn sidebar_menu_panel(
        &mut self,
        max_h: Pixels,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let menu = self.sidebar_menu.as_ref()?;
        let owner = menu.popup.owner();
        let looks = menu.look.clone().map(|look| match look {
            MenuLook::Folder(path) => Self::look_rows(&path, owner, cx),
            MenuLook::Place(place) => Self::place_color_row(place, owner, cx),
        });
        let marks = menu.items.iter().any(|(_, a)| menu_icon(a).is_some());
        let rows: Vec<AnyElement> = menu
            .items
            .iter()
            .enumerate()
            .map(|(ix, (label, action))| {
                let action = action.clone();
                let folder = matches!(
                    action,
                    SidebarAction::HistoryJump { .. } | SidebarAction::TimelineStep { .. }
                );
                // Where a history folder is, so two folders of the same name tell apart.
                let detail = menu_detail(&action);
                let shortcut = self.menu_shortcut(&action, cx);
                div()
                    .id(("sidebar-menu-item", ix))
                    .h(theme::h_ctl_sm() + theme::s_4())
                    .mx(theme::s_4())
                    .px(theme::s_8())
                    .flex()
                    .items_center()
                    .gap(theme::s_8())
                    .when(folder, |d| {
                        d.child(kind_icon(FileKind::Folder, theme::icon()))
                    })
                    .when(marks && !folder, |d| match menu_icon(&action) {
                        Some(icon) => {
                            crate::icon_motion::menu(d, icon, theme::text_muted(), |_, _, _| {})
                        }
                        None => d.child(div().flex_none().size(theme::icon())),
                    })
                    .rounded(theme::r_8())
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::wash()))
                    .child(div().flex_none().child(label.clone()))
                    .when_some(detail, |d, detail| {
                        d.child(
                            div()
                                .min_w_0()
                                .max_w(crate::theme::scaled_px(320.))
                                .truncate()
                                .text_size(theme::fs_12())
                                .text_color(theme::text_muted())
                                .child(detail),
                        )
                    })
                    .children(shortcut.map(|keys| {
                        div()
                            .flex_none()
                            .ml_auto()
                            .pl(theme::s_16())
                            .text_size(theme::fs_12())
                            .text_color(theme::text_subtle())
                            .child(keys)
                    }))
                    .on_click(crate::popup::listener_in(
                        owner,
                        cx,
                        move |this, _: &ClickEvent, window, cx| {
                            this.drop_stale_menu();
                            if this.sidebar_menu.is_some() {
                                this.run_sidebar_action(action.clone(), window, cx);
                            }
                            cx.notify();
                        },
                    ))
                    .into_any_element()
            })
            .collect();
        let mut group = menu.items.first().map_or(0, |(_, a)| menu_group(a));
        let rows = menu.items.iter().zip(rows).flat_map(|((_, action), row)| {
            let before = std::mem::replace(&mut group, menu_group(action));
            let line = (before != group).then(|| {
                div()
                    .h(px(1.))
                    .mx(theme::s_12())
                    .my(theme::s_4())
                    .bg(theme::line())
                    .into_any_element()
            });
            line.into_iter().chain([row])
        });
        // Only the rows scroll: the background would count as content and leave room past the end.
        let list = div()
            .id("sidebar-menu-rows")
            .max_h(max_h)
            .overflow_y_scroll()
            .track_scroll(&menu.scroll)
            .py(theme::s_4())
            .children(rows)
            .children(looks);
        let (list, capture) = menu.wheel.bind(list, menu.scroll.clone(), false);
        let panel = div()
            .id("sidebar-menu")
            .relative()
            .occlude()
            .min_w(crate::theme::scaled_px(200.))
            .rounded(theme::r_12())
            .shadow(theme::elev_1())
            .child(crate::liquid_glass::popup_pane(theme::r_12()))
            .ui_font()
            .text_size(theme::fs_14())
            .text_color(theme::text())
            .child(list)
            .child(capture);
        Some(
            panel
                // Like the list's context menu: fades in, again for each new menu.
                .with_animation(
                    gpui::ElementId::Name(format!("sidebar-menu-{:?}", menu.position).into()),
                    crate::motion::menu_enter(),
                    crate::motion::fade_in,
                )
                .into_any_element(),
        )
    }

    /// Right click on the draggable title bar area: Gho's window menu instead of the Windows system menu.
    pub(crate) fn open_window_menu(
        &mut self,
        position: Point<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let size = if window.is_maximized() {
            (t!("window.restore"), SidebarAction::WindowRestore)
        } else {
            (t!("window.maximize"), SidebarAction::WindowMaximize)
        };
        let mut items = vec![(t!("cmd.new_tab").to_string().into(), SidebarAction::NewTab)];
        if !self.closed.is_empty() {
            items.push((
                t!("sidebar.reopen_closed_tab").to_string().into(),
                SidebarAction::ReopenClosedTab,
            ));
        }
        items.extend([
            (
                t!("window.minimize").to_string().into(),
                SidebarAction::WindowMinimize,
            ),
            (size.0.to_string().into(), size.1),
            (
                t!("window.close").to_string().into(),
                SidebarAction::WindowClose,
            ),
            (
                t!("settings.menu").to_string().into(),
                SidebarAction::OpenSettings,
            ),
        ]);
        self.open_sidebar_menu(position, items, cx);
    }

    // --- Tabs ---

    pub(super) fn tab_menu(&self, ix: usize, cx: &App) -> Vec<(SharedString, SidebarAction)> {
        let pinned = self.tabs.get(ix).is_some_and(|t| t.pinned);
        let split = self.tabs.get(ix).is_some_and(Tab::is_split);
        // The folder it shows, if not a page (Home, Settings...).
        let folder = self
            .tabs
            .get(ix)
            .map(Tab::view)
            .filter(|view| self.page_title(view.entity_id()).is_none())
            .and_then(|view| view.read(cx).display_path().map(Path::to_path_buf));
        let mut items: Vec<(SharedString, SidebarAction)> = Vec::new();
        let mut add = |label: std::borrow::Cow<'static, str>, action| {
            items.push((label.into_owned().into(), action));
        };
        add(t!("cmd.new_tab"), SidebarAction::NewTab);
        add(t!("sidebar.duplicate_tab"), SidebarAction::DuplicateTab(ix));
        add(
            if pinned {
                t!("sidebar.unpin_tab")
            } else {
                t!("sidebar.pin_tab")
            },
            SidebarAction::TogglePinTab(ix),
        );
        if folder.is_some() && self.tabs.len() > 1 {
            add(t!("sidebar.tab_to_window"), SidebarAction::TabToWindow(ix));
        }
        if !self.closed.is_empty() {
            add(t!("sidebar.reopen_closed_tab"), SidebarAction::ReopenClosedTab);
        }
        // The folder can go in the sidebar's favorites (the same as a folder's own menu: the
        // tiles, then the list below once they are full).
        if let Some(path) = folder {
            let places = &self.active_view().read(cx).places;
            let favorite = SettingsStore::try_global(cx)
                .is_some_and(|s| s.read(cx).settings.is_pinned(&path, places));
            add(
                if favorite {
                    t!("sidebar.remove_favorite")
                } else {
                    t!("sidebar.add_favorite")
                },
                SidebarAction::TogglePin(path.clone()),
            );
            add(t!("menu.copy_path"), SidebarAction::CopyDrivePath(path));
        }
        if split {
            add(t!("sidebar.unsplit"), SidebarAction::Unsplit(ix));
            add(t!("sidebar.close_side"), SidebarAction::CloseSide(ix));
        }
        add(t!("sidebar.close_tab"), SidebarAction::CloseTab(ix));
        // Pinned tabs are spared by these, so offer them only when they would close something.
        let closes = |from: usize| {
            self.tabs
                .iter()
                .enumerate()
                .skip(from)
                .any(|(i, t)| i != ix && !t.pinned)
        };
        if closes(0) {
            add(t!("sidebar.close_other_tabs"), SidebarAction::CloseOtherTabs(ix));
        }
        if closes(ix + 1) {
            add(t!("sidebar.close_tabs_right"), SidebarAction::CloseTabsRight(ix));
        }
        if self.tabs.iter().any(|t| !t.pinned) && self.tabs.len() > 1 {
            add(t!("sidebar.close_all_tabs"), SidebarAction::CloseAllTabs);
        }
        items
    }

    /// Dual-pane tab: one row split in half, the active half tinted; clicking a half focuses that pane.
    fn tab_halves(
        ix: usize,
        active_pane: Option<usize>,
        titles: Vec<super::TabCaption>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        titles
            .into_iter()
            .enumerate()
            .map(|(pane, title)| {
                div()
                    .id(("tab-half", ix * 2 + pane))
                    .map(|d| super::tabghost::tab_half(d, title, active_pane == Some(pane)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        this.activate_pane(ix, pane, window, cx);
                    }))
                    .into_any_element()
            })
            .collect()
    }

    fn tab_pin_button(ix: usize, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        div()
            .id(("tab-pin", ix))
            .a11y_button(t!("sidebar.unpin_tab"))
            .size(theme::s_20())
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(theme::r_4())
            .cursor_pointer()
            .relative()
            .children(crate::liquid_glass::soft_hover(theme::r_4()))
            .map(|d| crate::icon_motion::attach(
                d, Icon::Pin, theme::icon_sm(), theme::text_muted(), None,
            ))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                this.toggle_pin(ix, cx);
            }))
            .tooltip(crate::workspace::tooltip(
                t!("sidebar.unpin_tab").to_string(),
            ))
    }

    fn tab_close_button(ix: usize, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        div()
            .id(("tab-close", ix))
            .a11y_button(t!("sidebar.close_tab"))
            .tooltip(tooltip_text(t!("sidebar.close_tab").into_owned()))
            .size(theme::s_24())
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .active(|s| s.opacity(0.75))
            .map(crate::icon_motion::tab_close)
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                this.close_tab(ix, window, cx);
            }))
    }

    /// One tab in the title strip.
    #[allow(
        clippy::too_many_lines,
        reason = "one tab's look, drag and menu together"
    )]
    pub(super) fn render_tab(&self, ix: usize, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let tab: &Tab = &self.tabs[ix];
        let active = ix == self.active;
        let split = tab.is_split();
        let titles: Vec<_> = tab
            .panes
            .iter()
            .map(|p| self.tab_caption(&p.view, cx))
            .collect();
        // The other tabs show their close button under the pointer, except narrow ones, where the kept room would look like a gap.
        let hover_group = SharedString::from(format!("tab-hover-{}", tab.id));
        let close_button = div()
            .flex_none()
            .when(!active && !compact, |d| d.invisible().group_hover(hover_group.clone(), gpui::Styled::visible))
            .child(Self::tab_close_button(ix, cx));
        let row = div()
            .id(("tab", tab.id as usize))
            .debug_selector(|| format!("tab-{ix}"))
            .map(super::tabghost::tab_content_style)
            .when(compact, |d| d.pl(theme::s_8()).pr(theme::s_4()).gap(theme::s_4()))
            .when(tab.pinned, |d| d.text_size(theme::fs_13()))
            .flex_none()
            .rounded(theme::r_8())
            .group(hover_group.clone())
            .cursor_pointer()
            // Slides from the old position after a reorder (the offset is relative).
            .relative()
            // The active tab shares the paper surface with the list.
            .when(!active, |d| d.text_color(theme::text_muted()))
            .when(active, |d| {
                d.font_weight(theme::FW_STRONG).text_color(theme::text())
            })
            .when(!active, |d| d.child(super::tabghost::tab_hover_surface()))
            // Asked for again in the background (middle click): fades out from the accent color.
            .when_some(self.tab_flash(ix), |d, serial| {
                d.child(
                    div()
                        .absolute()
                        .left_0().right_0().top(theme::s_4()).bottom(theme::s_4())
                        .rounded(theme::r_8())
                        .with_animation(
                            ("tab-flash", serial as usize),
                            gpui::Animation::new(crate::motion::FLASH),
                            |el, t| el.bg(theme::blend(theme::signal_wash(), theme::clear(), t)),
                        ),
                )
            })
            .when(!active, |d| {
                d.text_color(theme::text_muted())
                    .hover(|s| s.text_color(theme::text()))
            })
            // Dragging another tab over this one reorders live (workspace_tabdrag.rs); dropping on the right half
            // of the content area opens it side by side. Files dropped on a tab go into its current folder (#32).
            .when_some(self.tab_drop_folder(ix, cx), |d, dest| {
                self.with_tab_file_drop(ix, dest, d)
            })
            // Position was already updated during the drag.
            .on_drop(cx.listener(move |this, _: &DraggedTab, _, cx| {
                this.dragging_tab = None;
                cx.notify();
            }))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.activate(ix, window, cx);
            }))
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    // Pinned tabs don't close by accident; unpin first.
                    if !this.tabs.get(ix).is_some_and(|t| t.pinned) {
                        this.close_tab(ix, window, cx);
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    let items = this.tab_menu(ix, cx);
                    this.open_sidebar_menu(e.position, items, cx);
                }),
            );
        // Title on the drag preview; both sides for dual pane.
        let drag_title = super::tabghost::drag_title(&titles);
        let icon = titles[tab.active_pane].icon;
        let workspace = cx.entity().downgrade();
        let row = row
            .a11y(gpui::Role::Tab, drag_title.clone())
            .aria_selected(active)
            .when(split, |d| {
                d.tooltip_below(drag_title.clone())
                    .tooltip_show_delay(Duration::from_millis(650))
            });
        let row = row.on_drag(
            DraggedTab {
                ix,
                title: drag_title,
                icon,
                pinned: tab.pinned,
                split_titles: split.then(|| titles.clone()),
                active_pane: tab.active_pane,
                width: None,
                strip_grab: None,
                snap_slots: Vec::new(),
            },
            move |dragged, grab, window, cx| {
                let mut preview = dragged.clone();
                let _ = workspace.update(cx, |ws, cx| {
                    if let Some(bounds) = ws.tab_slot_bounds(dragged.ix) {
                        preview.width = Some(bounds.size.width);
                        preview.strip_grab = Some((bounds, grab));
                        if crate::motion::enabled() {
                            preview.snap_slots = (0..ws.tabs.len())
                                .filter_map(|ix| ws.tab_slot_bounds(ix).map(|b| b.center().x))
                                .collect();
                        }
                    }
                    ws.sidebar_ui.strip_wheel.cancel();
                    ws.dragging_tab = Some(dragged.ix);
                    ws.activate(dragged.ix, window, cx);
                    cx.notify();
                });
                cx.new(|_| preview)
            },
        );
        let row = if split {
            row.children(Self::tab_halves(
                ix,
                active.then_some(tab.active_pane),
                titles,
                cx,
            ))
        } else {
            let title = titles[0].title.clone();
            row.child(super::tabghost::tab_icon(icon))
                .child(tab_label(title, tab.pinned))
        };
        let row = if tab.pinned {
            // Pinned: a pin instead of the close button, always shown; clicking it unpins.
            row.child(Self::tab_pin_button(ix, cx))
        } else {
            row.child(close_button)
        };
        // Behind the tab, so files dragged over it still tint it.
        let surface = active.then(|| {
            super::tabghost::joined_tab_surface(true, self.paper_edge_at(ix, cx))
        });
        self.tab_drag_shell(ix, div().relative().children(surface).child(row), cx)
    }

    /// The edge of the paper under tab `ix`: in a split, the active side's is in the accent color.
    fn paper_edge_at(&self, ix: usize, cx: &App) -> super::tabghost::PaperEdge {
        use super::tabghost::PaperEdge;
        if self.page_shown() {
            return PaperEdge::new(false);
        }
        let mut edge = PaperEdge::of_list(cx);
        let tab = &self.tabs[ix];
        if tab.is_split() {
            let middle = theme::sidebar_width() + self.panes_width_hint() * tab.ratio;
            edge.active_side = Some((middle, tab.active_pane));
        }
        edge
    }
}

#[cfg(test)]
impl Workspace {
    pub(crate) fn toggle_expand_for_test(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.toggle_expand(path, cx);
    }

    pub(crate) fn tree_children_for_test(&self, path: &Path) -> Option<Vec<PathBuf>> {
        self.tree_children.get(path).cloned().flatten()
    }

    pub(crate) fn sidebar_here_for_test(&self, cx: &App) -> Option<PathBuf> {
        self.sidebar_here(cx)
    }

    /// A quick access tile or tree row was clicked.
    pub(crate) fn sidebar_open_for_test(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.navigate_active(path, window, cx);
    }

    /// A sidebar folder's "Open in new tab" (also Ctrl+click on it).
    pub(crate) fn sidebar_open_in_new_tab_for_test(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run_sidebar_action(SidebarAction::OpenInNewTab(path), window, cx);
    }

    /// Labels of tab `ix`'s context menu.
    /// Opens tab `ix`'s context menu, as a right click on the tab does.
    pub(crate) fn open_tab_menu_for_test(&mut self, ix: usize, cx: &mut Context<Self>) {
        let items = self.tab_menu(ix, cx);
        self.open_sidebar_menu(
            gpui::point(crate::theme::scaled_px(100.), crate::theme::scaled_px(100.)),
            items,
            cx,
        );
    }

    /// The window the open tab, sidebar or history menu is drawn in.
    pub(crate) fn sidebar_menu_window_for_test(&self) -> Option<gpui::AnyWindowHandle> {
        self.sidebar_menu.as_ref()?.popup.window()
    }

    pub(crate) fn tab_menu_labels_for_test(&self, ix: usize, cx: &App) -> Vec<String> {
        self.tab_menu(ix, cx)
            .into_iter()
            .map(|(label, _)| label.to_string())
            .collect()
    }

    /// Picks the entry labeled `label` in tab `ix`'s context menu.
    pub(crate) fn run_tab_menu_for_test(
        &mut self,
        ix: usize,
        label: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((_, action)) = self
            .tab_menu(ix, cx)
            .into_iter()
            .find(|(l, _)| l.as_ref() == label)
        else {
            panic!("no {label:?} in the tab menu");
        };
        self.run_sidebar_action(action, window, cx);
    }

    pub(crate) fn tree_is_leaf_for_test(&self, path: &Path) -> bool {
        self.tree_leaf.contains(path)
    }
}

/// Tree row label. A drive has its name on a line of its own, then a usage bar as wide as the row,
/// then its letter and free space.
fn tree_label(label: String, space: Option<DriveSpace>) -> impl IntoElement {
    // "Removable Disk (D:)": the letter moves down, so the name has room and it is never cut.
    let letter = label.rfind(" (").filter(|_| space.is_some() && label.ends_with(":)"));
    let (name, letter) = label.split_at(letter.unwrap_or(label.len()));
    let letter = letter.trim_start_matches(" (").trim_end_matches(')').to_owned();
    let name = name.to_owned();
    div()
        .flex_1()
        .min_w_0()
        .pl(theme::s_4())
        .flex()
        .flex_col()
        .justify_center()
        .gap(theme::s_4())
        .line_height(gpui::relative(1.1))
        .child(if space.is_some() {
            div().w_full().child(crate::fit_name::place(name.into()).left())
        } else {
            div().min_w_0().truncate().child(name)
        })
        .when_some(space, |d, space| {
            d.child(
                div()
                    .debug_selector(|| "drive-usage".to_owned())
                    .w_full()
                    .flex_none()
                    .h(usage_bar_h())
                    .rounded(theme::R_FULL)
                    .bg(theme::line_strong())
                    .overflow_hidden()
                    .child(
                        div()
                            .h_full()
                            .w(relative(space.used))
                            .rounded(theme::R_FULL)
                            .bg(if space.used > USAGE_DANGER {
                                theme::danger()
                            } else {
                                theme::text_muted()
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .justify_between()
                    .gap(theme::s_4())
                    .text_size(theme::fs_11())
                    .line_height(gpui::relative(1.0))
                    .text_color(theme::text_muted())
                    .child(div().flex_none().child(letter))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .child(t!("sidebar.free", size = space.free).into_owned()),
                    ),
            )
        })
}

/// Whether `path` is on the drive whose root is `drive` (letters in any case).
fn on_drive(path: &Path, drive: &Path) -> bool {
    arke_core::watches::volume_key(path)
        .is_some_and(|v| arke_core::watches::volume_key(drive) == Some(v))
}

/// Windows is removing or dismounting `drive` (from the taskbar or another app): every window moves
/// its tabs off it.
pub(crate) fn reload_places_everywhere(cx: &mut App) {
    for window in cx.windows() {
        if let Some(workspace) = window.downcast::<Workspace>() {
            let _ = workspace.update(cx, |ws, _, cx| ws.reload_all_places(cx));
        }
    }
}

pub(crate) fn leave_drive_everywhere(drive: &Path, cx: &mut App) {
    for window in cx.windows() {
        if let Some(workspace) = window.downcast::<Workspace>() {
            let _ = workspace.update(cx, |ws, _, cx| ws.leave_drive(drive, cx));
        }
    }
}
