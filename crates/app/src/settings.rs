//! User settings: pins, favorite tiles, recent folders, tab behavior, density, and the Settings page toggles.
//!
//! Stored in `%APPDATA%\Gho\settings.json`, never the registry. Reads and writes happen on background
//! threads. Startup renders with defaults and updates once the file is read. Writes are debounced to
//! coalesce bursts, and go to a temp file that is then renamed so a crash cannot leave a broken file.
//!
//! One app-wide copy (`Global`) shared by all windows.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use arke_core::sort::{SortColumn, SortSpec};
use gpui::{App, AppContext, Context, Entity, Global, Subscription, Task};
use serde::{Deserialize, Serialize};

use crate::explorer::ViewMode;
use crate::liquid_glass::Area;

/// Debounce for coalescing consecutive changes into one write.
const SAVE_DELAY: Duration = Duration::from_millis(500);
/// How long startup waits for the settings file (read in the background, usually 1-2 ms). If it arrives
/// in time the first window opens with the saved size, tabs and language; otherwise defaults are used
/// and the file is applied when it arrives (e.g. %APPDATA% on a slow network).
const STARTUP_WAIT: Duration = Duration::from_millis(60);
/// Most windows a restored session opens: each takes a moment to open, and many at once would
/// keep a second `gho.exe` waiting.
pub(crate) const RESTORED_WINDOWS_MAX: usize = 20;
/// Number of recent folders to remember.
pub(crate) const RECENT_MAX: usize = 50;
/// Max favorite tiles; further pins go to the list below.
pub(crate) const FAVORITES_MAX: usize = 12;
/// Default quick access tile size. List and compact icons sit four pixels below it.
pub(crate) const SIDEBAR_DEFAULT: u8 = 21;
/// Default size of file and folder icons in the Details view, and the sizes the slider goes to.
pub(crate) const DETAILS_ICON_DEFAULT: u8 = 21;
pub(crate) const DETAILS_ICON_RANGE: (u8, u8) = (12, 40);

/// Where a pin ended up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PinPlace {
    Tiles,
    /// Tiles were full, so it went to the list below.
    List,
    /// Already pinned; nothing changed.
    Already,
}

/// Drop target for a dragged pin: an index in the tiles or the list (past the end means last).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PinSlot {
    Tile(usize),
    List(usize),
}

/// What Ctrl+T does. The tab strip plus always opens Home.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum NewTabAction {
    /// The "Go to folder" box.
    #[default]
    GoToFolder,
    /// A new tab with Home.
    Home,
    /// A new tab on the current folder, as in File Explorer.
    CurrentFolder,
}

/// Dark, light, or follow the system.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
    Custom,
}

/// Accent color for selection, focus and buttons. Stored as a string: `"arke"` (default orange),
/// `"windows"` (system accent) or `"#rrggbb"`. Anything else falls back to the default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub(crate) enum Accent {
    #[default]
    Gho,
    Windows,
    /// 0xRRGGBB
    Color(u32),
}

impl Accent {
    /// Parses `#rrggbb`, `rrggbb` or `#rgb`, case-insensitive.
    pub(crate) fn parse_hex(text: &str) -> Option<u32> {
        let digits = text.trim().trim_start_matches('#');
        if !digits.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let value = u32::from_str_radix(digits, 16).ok()?;
        match digits.len() {
            6 => Some(value),
            3 => {
                let (r, g, b) = ((value >> 8) & 0xf, (value >> 4) & 0xf, value & 0xf);
                Some(((r * 17) << 16) | ((g * 17) << 8) | (b * 17))
            }
            _ => None,
        }
    }

    pub(crate) fn hex(color: u32) -> String {
        format!("#{:06X}", color & 0x00ff_ffff)
    }
}

impl From<String> for Accent {
    fn from(text: String) -> Self {
        match text.trim().to_ascii_lowercase().as_str() {
            "windows" => Self::Windows,
            other => Self::parse_hex(other).map_or(Self::Gho, Self::Color),
        }
    }
}

impl From<Accent> for String {
    fn from(accent: Accent) -> Self {
        match accent {
            Accent::Gho => "arke".into(),
            Accent::Windows => "windows".into(),
            Accent::Color(color) => Accent::hex(color).to_ascii_lowercase(),
        }
    }
}

/// Tint applied to the frame (sidebar, top bar). Stored as a string: `"none"` (neutral gray),
/// `"accent"` (follow accent) or `"#rrggbb"`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub(crate) enum Tint {
    #[default]
    None,
    Accent,
    Color(u32),
}

impl From<String> for Tint {
    fn from(text: String) -> Self {
        match text.trim().to_ascii_lowercase().as_str() {
            "accent" => Self::Accent,
            other => Accent::parse_hex(other).map_or(Self::None, Self::Color),
        }
    }
}

impl From<Tint> for String {
    fn from(tint: Tint) -> Self {
        match tint {
            Tint::None => "none".into(),
            Tint::Accent => "accent".into(),
            Tint::Color(color) => Accent::hex(color).to_ascii_lowercase(),
        }
    }
}

/// Palette used whenever the window is in dark mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DarkShade {
    /// Near black. Stored as "gray", the name it had before 2.1.1, so saved choices keep their color.
    #[default]
    #[serde(rename = "gray")]
    Dark,
    /// A gray file pane in a darker frame. Stored as "black" for the same reason.
    #[serde(rename = "black")]
    DarkGray,
    Midnight,
    Pine,
    Plum,
}

/// Where a new window opens when no path is given.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StartLocation {
    /// User profile folder.
    #[default]
    Home,
    /// The Windows Desktop, including a redirected Desktop folder.
    Desktop,
    /// The last folder visited.
    LastFolder,
    /// Every window open when Gho last quit, with all its tabs and splits, like a browser. If a
    /// window is already open, new windows open Home.
    LastSession,
    /// Home page (recent files, drives, network locations).
    HomePage,
}

/// A saved tab: the folder of each of its one or two panes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct SessionTab {
    pub(crate) panes: Vec<PathBuf>,
    #[serde(default)]
    pub(crate) active_pane: usize,
    #[serde(default = "half")]
    pub(crate) ratio: f32,
    /// Pinned tabs stay at the top of the list and are spared by "Close other tabs".
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) pinned: bool,
    /// Dual pane: browsing in one side repeats in the other.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) synced: bool,
    /// Home was shown over this tab's folder, so it comes back on Home (#98).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) home: bool,
}

const fn half() -> f32 {
    0.5
}

/// How long reading a drive's whole file table through the index service took (Properties).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct TableTime {
    pub(crate) ms: u64,
    /// Read to the end. Otherwise it was stopped: a walk that had run `ms` (the read starting
    /// part way through) was done first, so the table isn't worth starting before `ms`. That is
    /// under twice the table's time: the read started no later than the table takes, and hadn't
    /// ended.
    pub(crate) done: bool,
}

impl TableTime {
    /// Keeps what is known best: a read to the end replaces anything, a stopped read only raises
    /// a lower bound.
    pub(crate) fn learn(
        times: &mut std::collections::BTreeMap<String, Self>,
        volume: String,
        new: Self,
    ) {
        let known = times.get(&volume);
        if new.done || known.is_none_or(|k| !k.done && new.ms > k.ms) {
            times.insert(volume, new);
        }
    }
}

/// The tabs of one window.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Session {
    pub(crate) tabs: Vec<SessionTab>,
    pub(crate) active: usize,
}

/// One window of the last session: its tabs and where it was.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct SessionWindow {
    #[serde(flatten)]
    pub(crate) session: Session,
    pub(crate) place: Option<WindowPlace>,
}

impl SessionWindow {
    /// The folder its first tab opens on; `None` for a window with nothing to restore.
    pub(crate) fn first_folder(&self) -> Option<&PathBuf> {
        self.session.tabs.first().and_then(|t| t.panes.first())
    }
}

/// Where the Properties window was last, in logical pixels. The height is only kept when the user
/// sized the window; otherwise it fits its content.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct PropertiesPlace {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) width: f32,
    #[serde(default)]
    pub(crate) height: Option<f32>,
}

/// Last window position and size in logical pixels. When maximized this is the restored size.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct WindowPlace {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) width: f32,
    pub(crate) height: f32,
    #[serde(default)]
    pub(crate) maximized: bool,
}

/// What back and forward move through.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum NavScope {
    /// Every step in the order it happened, switching tabs when needed (`core::timeline`).
    #[default]
    AcrossTabs,
    /// Only the current tab's folders, as in File Explorer.
    WithinTab,
}

/// Default sort column.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SortBy {
    #[default]
    Name,
    Modified,
    Type,
    Size,
    Created,
    Extension,
    Attributes,
}

impl SortBy {
    /// The list column this sorts by.
    pub(crate) const fn column(self) -> SortColumn {
        match self {
            Self::Name => SortColumn::Name,
            Self::Modified => SortColumn::Modified,
            Self::Type => SortColumn::Type,
            Self::Size => SortColumn::Size,
            Self::Created => SortColumn::Created,
            Self::Extension => SortColumn::Extension,
            Self::Attributes => SortColumn::Attributes,
        }
    }

    /// The stored name for a list column (`SortColumn` lives in core and has no serde).
    pub(crate) const fn from_column(column: SortColumn) -> Self {
        match column {
            SortColumn::Name => Self::Name,
            SortColumn::Modified => Self::Modified,
            SortColumn::Type => Self::Type,
            SortColumn::Size => Self::Size,
            SortColumn::Created => Self::Created,
            SortColumn::Extension => Self::Extension,
            SortColumn::Attributes => Self::Attributes,
        }
    }
}

/// A saved SFTP or WebDAV location.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct RemotePlace {
    /// Canonical URL (`sftp://user@host:port/path`, `https://host/path`).
    pub(crate) url: PathBuf,
    /// SFTP private key file; `None` signs in with a password or an SSH agent.
    pub(crate) key_file: Option<PathBuf>,
}

/// User-resized column widths in pixels (`None` is the default). For Name this is a cap; it still shrinks in narrow windows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct ColumnWidths {
    pub(crate) name: Option<u16>,
    pub(crate) modified: Option<u16>,
    pub(crate) created: Option<u16>,
    #[serde(rename = "type")]
    pub(crate) kind: Option<u16>,
    pub(crate) size: Option<u16>,
    pub(crate) extension: Option<u16>,
    pub(crate) attributes: Option<u16>,
    pub(crate) link_target: Option<u16>,
}

impl ColumnWidths {
    pub(crate) const fn get(&self, col: crate::prefs::Col) -> Option<u16> {
        use crate::prefs::Col;
        match col {
            Col::Name => self.name,
            Col::Modified => self.modified,
            Col::Created => self.created,
            Col::Type => self.kind,
            Col::Size => self.size,
            Col::Extension => self.extension,
            Col::Attributes => self.attributes,
            Col::LinkTarget => self.link_target,
        }
    }

    pub(crate) const fn set(&mut self, col: crate::prefs::Col, width: Option<u16>) {
        use crate::prefs::Col;
        let slot = match col {
            Col::Name => &mut self.name,
            Col::Modified => &mut self.modified,
            Col::Created => &mut self.created,
            Col::Type => &mut self.kind,
            Col::Size => &mut self.size,
            Col::Extension => &mut self.extension,
            Col::Attributes => &mut self.attributes,
            Col::LinkTarget => &mut self.link_target,
        };
        *slot = width;
    }
}

/// Column view widths the user dragged or fitted, in pixels (`None`: the default). One set for
/// every folder, so the columns don't jump while browsing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct ColumnViewWidths {
    /// The parent folder's column.
    pub(crate) parent: Option<u16>,
    /// The current folder's column; the preview takes the rest. `None`: it fills what the
    /// preview leaves.
    pub(crate) current: Option<u16>,
}

/// Where folders sort.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FolderOrder {
    /// Folders always first, as in Windows Explorer.
    #[default]
    First,
    /// Mixed with files.
    Mixed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Density {
    Compact,
    #[default]
    Standard,
    Comfortable,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "one bool per on/off setting in settings.json"
)]
pub(crate) struct Settings {
    /// Pinned folders that do not fit on the tiles: the list under the tiles, in user order.
    pub(crate) pinned: Vec<PathBuf>,
    /// Pinned folders on the tiles (at most [`FAVORITES_MAX`]). `None` means the defaults
    /// (Desktop, Downloads, Documents, Pictures, Music, Videos).
    pub(crate) favorites: Option<Vec<PathBuf>>,
    /// Recycle Bin row at the end of the pinned list.
    pub(crate) recycle_pinned: bool,
    pub(crate) recycle_as_tile: bool,
    pub(crate) recycle_large_icons: bool,
    /// Recent folders, newest first (for Ctrl+T).
    pub(crate) recent: Vec<PathBuf>,
    pub(crate) show_network_sidebar: bool,
    /// Home lists the files opened in Gho (from `search_history.rs`). Off hides the list; what is
    /// remembered is up to `search_history`.
    pub(crate) home_recent: bool,
    pub(crate) icon_grid_size: Option<crate::explorer::IconSize>,
    /// Opening a folder in a new tab switches to a tab already showing it instead.
    pub(crate) one_tab_per_folder: bool,
    /// What Ctrl+T does (#90).
    pub(crate) new_tab: NewTabAction,
    pub(crate) density: Density,
    /// Preview pane on the right.
    pub(crate) preview_pane: bool,
    /// Space hands the item to QuickLook (QL-Win) instead of Gho's Quick Look (offered only
    /// when it is installed).
    pub(crate) space_quicklook: bool,
    /// Last audible Quick Look level, in percent. Muting keeps this value.
    pub(crate) audio_volume: u8,
    pub(crate) audio_muted: bool,
    /// Ctrl+T searches the whole PC. Needs an index, off by default.
    pub(crate) global_search: bool,
    /// Global search skips build and package cache folders (`node_modules`, Rust `target`, ...).
    pub(crate) search_skip_build_dirs: bool,
    /// Remember opened files and visited folders to rank "This PC" results
    /// (`search_history.rs`). Local only.
    pub(crate) search_history: bool,
    /// Network locations added to global search by the user. One index each; the last index is used when offline.
    pub(crate) search_network: Vec<PathBuf>,
    /// Also add network drives and recently opened shares to global search automatically.
    pub(crate) search_network_auto: bool,
    /// Auto-added network locations the user removed.
    pub(crate) search_network_excluded: Vec<PathBuf>,
    /// Local drives global search does not index (`D:\`).
    pub(crate) search_skipped_drives: Vec<PathBuf>,
    /// Folders global search does not index. The folder itself is still found, its contents are not.
    pub(crate) search_excluded: Vec<PathBuf>,
    /// Recently opened network shares (`\\server\share`), newest first (sidebar Network section).
    pub(crate) net_places: Vec<PathBuf>,
    /// Saved SFTP and WebDAV locations (sidebar Network section). Never holds a password: those
    /// stay in Windows Credential Manager.
    pub(crate) remote_places: Vec<RemotePlace>,
    /// Names the user gave mapped drives, network places and saved remote locations, shown
    /// instead of the default ones (`place_names.rs`). Windows' own labels are never changed.
    pub(crate) place_names: crate::place_names::Names,
    /// Colors and symbols of folders in the sidebar (`folder_look.rs`).
    pub(crate) folder_looks: crate::folder_look::Looks,
    /// Colors picked for the icons of Desktop, Downloads and the like (`folder_look.rs`).
    pub(crate) place_colors: crate::folder_look::PlaceColors,
    pub(crate) this_pc_order: Vec<PathBuf>,
    pub(crate) theme: ThemeMode,
    pub(crate) custom_theme_color: Option<u32>,
    /// Background of the dark theme.
    pub(crate) dark_shade: DarkShade,
    /// The sidebar is collapsed to a column of icons (Ctrl+B).
    pub(crate) sidebar_collapsed: bool,
    pub(crate) accent: Accent,
    pub(crate) tint: Tint,
    /// Off for new installs. A file from before this switch existed had the blur on, and keeps it.
    #[serde(default = "yes")]
    pub(crate) blur_enabled: bool,
    pub(crate) window_transparency: u8,
    #[serde(deserialize_with = "deserialize_window_blur")]
    pub(crate) window_blur: u8,
    pub(crate) window_blur_color: Option<u32>,
    pub(crate) glass: GlassLevels,
    /// UI font name; empty means default.
    pub(crate) font: String,
    /// Fonts explicitly added to the short font picker.
    pub(crate) added_fonts: Vec<String>,
    /// Favorite tile size in logical pixels, independent of the pin count.
    pub(crate) sidebar_icon_size: u8,
    /// Size of file and folder icons in the Details view, in logical pixels.
    pub(crate) details_icon_size: u8,
    pub(crate) labels: std::sync::Arc<crate::explorer::studio::Labels>,
    pub(crate) show_workspaces: bool,
    /// Interface scale in percent (80..=150), on top of the Windows DPI scale.
    pub(crate) ui_scale: u32,
    /// Dragged sidebar width at 100% scale; 0 is the default width.
    pub(crate) sidebar_width: f32,
    /// Show hidden items (Ctrl+H, applies to all tabs).
    pub(crate) show_hidden: bool,
    pub(crate) start_location: StartLocation,
    /// Show file extensions. When off the list shows only the stem; rename still edits the full name.
    pub(crate) show_extensions: bool,
    /// Thumbnails for images in grid view; type icons when off.
    pub(crate) show_thumbnails: bool,
    /// Thumbnails on network locations too. Reads images from the server, off by default.
    pub(crate) network_thumbnails: bool,
    /// Default sort for new tabs; changes also apply to tabs that have not picked their own sort.
    pub(crate) sort_by: SortBy,
    pub(crate) sort_descending: bool,
    pub(crate) folders: FolderOrder,
    /// View mode for new tabs.
    pub(crate) default_view: ViewMode,
    /// Remember the view and sort for each folder (`folder_views.rs`), like Windows File Explorer.
    /// Off: every tab keeps its own view and sort, following the defaults until changed.
    pub(crate) remember_folder_views: bool,
    /// Keep running in the background after the last window closes, for faster reopening.
    pub(crate) keep_running: bool,
    /// Register the per-user folder verb. Windows can launch Gho on demand.
    pub(crate) open_folders_in_arke: bool,
    /// With `open_folders_in_arke`, Win+E and File Explorer started from the taskbar or Start
    /// (the same verb) open Gho too. Off: File Explorer started on purpose stays File Explorer.
    pub(crate) win_e_opens_arke: bool,
    /// Other programs' "Open" window is Gho's (`file_dialog.rs`).
    pub(crate) pick_files_in_gho: bool,
    /// One window: folders from other programs (#11), Win+E and Gho started again open as a tab
    /// in the window used last instead of a window of their own. "Open in new window" still opens
    /// one. Before 0.7 `open_external_in_tab` (see [`Settings::migrate_single_window`]).
    pub(crate) single_window: bool,
    /// What back and forward move through.
    pub(crate) nav_scope: NavScope,
    /// A two-finger swipe left or right on a precision touchpad goes back or forward (#70).
    pub(crate) swipe_nav: bool,
    /// Same-drive Recycle Bin moves done directly instead of through the Windows
    /// engine (`win_fast_recycle.rs`).
    pub(crate) fast_copy: bool,
    pub(crate) fast_recycle: bool,
    /// Ask before moving to the Recycle Bin. Permanent deletes are always confirmed by Windows.
    pub(crate) confirm_recycle: bool,
    /// Ask when a rename changes the extension.
    pub(crate) warn_extension_change: bool,
    /// Copies, moves and deletes on the same physical drive run one after another.
    pub(crate) queue_same_drive: bool,
    /// Read copies back and compare them with their sources.
    pub(crate) verify_copies: bool,
    /// Hand copies and moves to TeraCopy (offered only when it is installed).
    pub(crate) use_teracopy: bool,
    /// Double click on empty list space goes up one level.
    pub(crate) double_click_up: bool,
    /// Compute folder sizes in the background (local disks only).
    pub(crate) folder_sizes: bool,
    /// Treat dot-prefixed items (`.git`, `.vscode`) as hidden.
    pub(crate) hide_dotfiles: bool,
    /// Show protected system files (hidden + system). Hidden by default even when hidden items are shown.
    pub(crate) show_protected: bool,
    /// Open with a single click instead of double.
    pub(crate) single_click: bool,
    /// Selection checkboxes to the left of items.
    pub(crate) show_checkboxes: bool,
    /// Group rows in details view by the sort column.
    pub(crate) group_rows: bool,
    pub(crate) group_downloads: bool,
    /// Offer the Columns view beside Details, Icons and Pictures.
    pub(crate) columns_view: bool,
    /// Details view: folders get an expand arrow and list their contents indented below them.
    pub(crate) details_tree: bool,
    /// Full date and time for modified dates instead of the short form ("Today 07:49").
    pub(crate) full_dates: bool,
    /// Put the selection summary in the footer of the active file pane.
    pub(crate) selection_bottom_right: bool,
    /// Visible columns in details view.
    pub(crate) show_modified: bool,
    /// Created column in details view, hidden by default.
    pub(crate) show_created: bool,
    /// Resized column widths, shared app-wide.
    pub(crate) column_widths: ColumnWidths,
    /// Width the preview pane was dragged to, app-wide (`None`: follows the window).
    pub(crate) preview_split: Option<u16>,
    pub(crate) preview_width: Option<u16>,
    /// Column view: the parent and current folder columns' widths.
    pub(crate) column_view_widths: ColumnViewWidths,
    pub(crate) show_type: bool,
    pub(crate) show_size: bool,
    /// Extension, Attributes (R/H/S/A) and Link target columns, hidden by default.
    pub(crate) show_extension: bool,
    pub(crate) show_attributes: bool,
    pub(crate) show_link_target: bool,
    /// Details columns after Name, left to right, as dragged in the header (`prefs::Col` keys).
    /// Unknown keys are ignored and missing columns keep their default place, so files from
    /// other versions still load.
    pub(crate) column_order: Vec<String>,
    /// Sizes in base 1000 instead of 1024 (the Windows default).
    pub(crate) decimal_sizes: bool,
    /// Notification area icon while running in the background.
    pub(crate) tray_icon: bool,
    /// Gho context menu entries turned off (keys from `workspace_menuprefs.rs`).
    pub(crate) menu_hidden: Vec<String>,
    /// Windows commands pinned to the main menu from "More options" (`explorer_menu::pin_key` keys, in pin order).
    pub(crate) menu_pinned: Vec<String>,
    /// Where pinned commands dragged to another place in the main menu go; the others are right
    /// above "More options".
    pub(crate) menu_pin_places: crate::explorer::PinPlaces,
    /// Which extension (COM class) each pinned command comes from, learned from the menus seen;
    /// empty when none has it. Lets a pinned command show before the whole Windows menu is read.
    pub(crate) menu_pin_owners: std::collections::BTreeMap<String, String>,
    pub(crate) menu_pin_types: std::collections::BTreeMap<String, Vec<String>>,
    pub(crate) menu_pin_seen: std::collections::BTreeMap<String, Vec<String>>,
    /// Shortcuts changed in Settings: command id (`commands.rs`) to its keys, empty when the
    /// command has none. Only changes are stored; a command that is absent keeps its defaults.
    pub(crate) mft_list: std::collections::BTreeMap<String, TableTime>,
    pub(crate) shortcuts: std::collections::BTreeMap<String, Vec<String>>,
    /// Commands run from the command palette, newest first.
    pub(crate) recent_commands: Vec<String>,
    /// Auto update: channel (`None` follows this build's channel), whether to check automatically,
    /// and the last check time (Unix seconds).
    pub(crate) update_channel_choice: Option<crate::build_info::Channel>,
    pub(crate) update_auto: bool,
    pub(crate) update_check_schedule: Option<UpdateCheckSchedule>,
    pub(crate) update_checked: Option<u64>,
    /// The update whose notice bar was closed (`Some("0.4.0")`): it doesn't come back for that
    /// version, only for a newer one.
    pub(crate) update_dismissed: Option<String>,
    /// The card offering to remove the old copy in Program Files was closed (`old_install.rs`);
    /// Settings > About > Updates still offers it.
    pub(crate) old_install_dismissed: bool,
    /// What's new (`whats_new.rs`): open it after an update, and the version it last saw (`None`
    /// before Gho 0.4 recorded it).
    pub(crate) whats_new_auto: bool,
    pub(crate) whats_new_seen: Option<String>,
    /// "Open with": custom apps (exe paths) and detected editors to hide.
    pub(crate) open_with_extra: Vec<PathBuf>,
    pub(crate) open_with_hidden: Vec<PathBuf>,
    /// Start in the background at Windows sign-in, via a shortcut in the Startup folder (no registry).
    pub(crate) autostart: bool,
    /// A shortcut in the Start menu (`%APPDATA%\Microsoft\Windows\Start Menu\Programs\Gho.lnk`),
    /// rewritten at every start so it follows a moved exe. No registry.
    pub(crate) start_menu: bool,
    /// The first-run card offering the Start menu shortcut was answered or dismissed.
    pub(crate) start_menu_offered: bool,
    /// The tabs of the window used last (the first of `session_windows`), which versions before
    /// 0.7 read as the whole last session.
    pub(crate) session: Session,
    /// Every window open when Gho last quit, the one used last first, for "New windows open to:
    /// Last tabs" (`session.rs`).
    pub(crate) session_windows: Vec<SessionWindow>,
    /// Last window position and size.
    pub(crate) window: Option<WindowPlace>,
    /// Last position and size of the Properties window.
    pub(crate) properties_window: Option<PropertiesPlace>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            pinned: Vec::new(),
            favorites: None,
            recycle_pinned: true,
            recycle_as_tile: false,
            recycle_large_icons: true,
            recent: Vec::new(),
            show_network_sidebar: false,
            home_recent: true,
            icon_grid_size: Some(crate::explorer::IconSize::from_px(120.)),
            one_tab_per_folder: true,
            new_tab: NewTabAction::default(),
            density: Density::default(),
            preview_pane: false,
            space_quicklook: false,
            audio_volume: 80,
            audio_muted: false,
            global_search: false,
            search_network: Vec::new(),
            search_network_auto: true,
            search_network_excluded: Vec::new(),
            search_skipped_drives: Vec::new(),
            search_excluded: Vec::new(),
            search_skip_build_dirs: false,
            search_history: true,
            net_places: Vec::new(),
            remote_places: Vec::new(),
            place_names: crate::place_names::Names::new(),
            folder_looks: crate::folder_look::Looks::new(),
            place_colors: crate::folder_look::PlaceColors::new(),
            this_pc_order: Vec::new(),
            theme: ThemeMode::Dark,
            custom_theme_color: None,
            accent: Accent::Color(0x0e_8a_8a),
            tint: Tint::default(),
            blur_enabled: false,
            window_transparency: 35,
            window_blur: DEFAULT_WINDOW_BLUR,
            window_blur_color: None,
            glass: GlassLevels::default(),
            dark_shade: DarkShade::Dark,
            sidebar_collapsed: false,
            font: String::new(),
            added_fonts: Vec::new(),
            sidebar_icon_size: SIDEBAR_DEFAULT,
            details_icon_size: DETAILS_ICON_DEFAULT,
            labels: Default::default(),
            show_workspaces: true,
            ui_scale: 100,
            sidebar_width: 246.,
            show_hidden: true,
            start_location: StartLocation::default(),
            show_extensions: true,
            show_thumbnails: true,
            network_thumbnails: false,
            sort_by: SortBy::default(),
            sort_descending: false,
            folders: FolderOrder::default(),
            default_view: ViewMode::default(),
            remember_folder_views: true,
            keep_running: false,
            open_folders_in_arke: false,
            win_e_opens_arke: false,
            pick_files_in_gho: false,
            single_window: true,
            nav_scope: NavScope::AcrossTabs,
            swipe_nav: true,
            fast_copy: true,
            fast_recycle: true,
            confirm_recycle: false,
            warn_extension_change: true,
            queue_same_drive: true,
            verify_copies: false,
            use_teracopy: false,
            double_click_up: false,
            folder_sizes: true,
            hide_dotfiles: true,
            show_protected: false,
            single_click: false,
            full_dates: false,
            selection_bottom_right: true,
            show_modified: true,
            show_created: false,
            column_widths: ColumnWidths {
                name: Some(crate::prefs::STARTING_NAME),
                modified: Some(crate::prefs::STARTING_MODIFIED),
                ..ColumnWidths::default()
            },
            preview_split: None,
            preview_width: None,
            column_view_widths: ColumnViewWidths {
                parent: Some(162),
                current: Some(576),
            },
            show_type: true,
            show_size: true,
            show_extension: false,
            show_attributes: false,
            show_link_target: false,
            column_order: [
                "modified",
                "created",
                "type",
                "size",
                "extension",
                "attributes",
                "link_target",
            ]
            .map(str::to_owned)
            .to_vec(),
            decimal_sizes: false,
            tray_icon: true,
            menu_hidden: ["open_with", "search_folder", "terminal"]
                .map(str::to_owned)
                .to_vec(),
            menu_pinned: Vec::new(),
            menu_pin_places: crate::explorer::PinPlaces::new(),
            menu_pin_owners: std::collections::BTreeMap::new(),
            menu_pin_types: std::collections::BTreeMap::new(),
            menu_pin_seen: std::collections::BTreeMap::new(),
            mft_list: std::collections::BTreeMap::new(),
            shortcuts: std::collections::BTreeMap::new(),
            recent_commands: Vec::new(),
            update_channel_choice: None,
            update_auto: false,
            update_check_schedule: None,
            update_checked: None,
            update_dismissed: None,
            old_install_dismissed: false,
            whats_new_auto: true,
            whats_new_seen: None,
            open_with_extra: Vec::new(),
            open_with_hidden: Vec::new(),
            show_checkboxes: false,
            group_rows: false,
            group_downloads: true,
            columns_view: false,
            details_tree: true,
            autostart: false,
            start_menu: false,
            start_menu_offered: false,
            session: Session::default(),
            session_windows: Vec::new(),
            window: None,
            properties_window: None,
        }
    }
}

/// Max entries in the sidebar Network section.
const NET_PLACES_MAX: usize = 6;

impl Settings {
    pub(crate) fn sidebar_size(&self) -> gpui::Pixels {
        crate::theme::scaled_px(f32::from(self.sidebar_icon_size.clamp(16, 36)))
    }

    pub(crate) fn sidebar_row_size(&self) -> gpui::Pixels {
        crate::theme::scaled_px(f32::from(self.sidebar_icon_size.clamp(16, 36) - 4))
    }

    /// Default sort from settings.
    pub(crate) fn default_sort(&self) -> SortSpec {
        SortSpec::by(
            self.sort_by.column(),
            !self.sort_descending,
            self.folders == FolderOrder::Mixed,
        )
    }

    pub(crate) fn remember(&mut self, path: &Path) {
        if self.recent.first().map(PathBuf::as_path) == Some(path) {
            return;
        }
        self.recent.retain(|p| p != path);
        self.recent.insert(0, path.to_path_buf());
        self.recent.truncate(RECENT_MAX);
    }

    /// Records the share root of a network location that was opened. Only real SMB servers: WSL
    /// distros and localhost already have their own place under This PC.
    pub(crate) fn remember_share(&mut self, path: &Path) {
        if arke_core::net::server_of(path).is_none() {
            return;
        }
        let Some(share) = arke_core::net::share_root(path) else {
            return;
        };
        if self.net_places.first() == Some(&share) {
            return;
        }
        self.net_places
            .retain(|p| !p.as_os_str().eq_ignore_ascii_case(share.as_os_str()));
        self.net_places.insert(0, share);
        self.net_places.truncate(NET_PLACES_MAX);
    }

    pub(crate) fn forget_share(&mut self, share: &Path) {
        self.net_places.retain(|p| p != share);
        self.place_names.remove(&crate::place_names::key(share));
    }

    /// Adds or updates a saved remote location (same URL replaces), newest first.
    pub(crate) fn save_remote_place(&mut self, place: RemotePlace) {
        self.remote_places.retain(|p| p.url != place.url);
        self.remote_places.insert(0, place);
    }

    pub(crate) fn forget_remote_place(&mut self, url: &Path) {
        self.remote_places.retain(|p| p.url != url);
        self.place_names.remove(&crate::place_names::key(url));
    }

    /// Folders on the tiles: the custom list, or the known folders (excluding the profile folder itself).
    pub(crate) fn tiles(&self, places: &[crate::shell::Place]) -> Vec<PathBuf> {
        use crate::shell::{KnownFolder, PlaceKind};
        match &self.favorites {
            Some(list) => list.clone(),
            None => places
                .iter()
                .filter(|p| matches!(p.kind, PlaceKind::Folder(kf) if kf != KnownFolder::Profile))
                .map(|p| p.path.clone())
                .take(FAVORITES_MAX)
                .collect(),
        }
    }

    /// Whether the folder is pinned, on the tiles or in the list.
    pub(crate) fn is_pinned(&self, path: &Path, places: &[crate::shell::Place]) -> bool {
        self.pinned.iter().any(|p| p == path) || self.tiles(places).iter().any(|p| p == path)
    }

    /// Pins to the tiles if there is room, otherwise to the list. Already pinned folders stay put. Returns where it went.
    pub(crate) fn pin(&mut self, path: &Path, places: &[crate::shell::Place]) -> PinPlace {
        if self.is_pinned(path, places) {
            return PinPlace::Already;
        }
        let mut tiles = self.tiles(places);
        if tiles.len() < FAVORITES_MAX {
            tiles.push(path.to_path_buf());
            self.favorites = Some(tiles);
            PinPlace::Tiles
        } else {
            self.pinned.push(path.to_path_buf());
            PinPlace::List
        }
    }

    /// Drags a pinned folder to `slot`: reorders within an area, moves across areas.
    /// Dropping a list entry on full tiles swaps it with that tile (the displaced tile takes its list slot).
    pub(crate) fn place_pin(&mut self, path: &Path, slot: PinSlot, places: &[crate::shell::Place]) {
        let mut tiles = self.tiles(places);
        let mut list = self.pinned.clone();
        let in_tiles = tiles.iter().position(|p| p == path);
        let in_list = list.iter().position(|p| p == path);
        match (slot, in_tiles, in_list) {
            (PinSlot::Tile(to), Some(from), _) => {
                let moved = tiles.remove(from);
                tiles.insert(to.min(tiles.len()), moved);
            }
            (PinSlot::Tile(to), None, Some(from)) => {
                let moved = list.remove(from);
                if tiles.len() >= FAVORITES_MAX {
                    let to = to.min(tiles.len() - 1);
                    let bumped = std::mem::replace(&mut tiles[to], moved);
                    list.insert(from, bumped);
                } else {
                    tiles.insert(to.min(tiles.len()), moved);
                }
            }
            (PinSlot::List(to), _, Some(from)) => {
                let moved = list.remove(from);
                list.insert(to.min(list.len()), moved);
            }
            (PinSlot::List(to), Some(from), None) => {
                let moved = tiles.remove(from);
                list.insert(to.min(list.len()), moved);
            }
            // Unpinned folders cannot be added by dragging.
            _ => return,
        }
        self.favorites = Some(tiles);
        self.pinned = list;
    }

    /// Puts a folder in at `slot`, an insertion point (a tile or list index, past the end means
    /// last), whether or not it was pinned: one already on the tiles or in the list moves there.
    /// On full tiles the last other tile makes room, going to the top of the list. Returns where
    /// the folder ended up.
    pub(crate) fn insert_pin(
        &mut self,
        path: &Path,
        slot: PinSlot,
        places: &[crate::shell::Place],
    ) -> PinSlot {
        let mut tiles = self.tiles(places);
        let mut list = self.pinned.clone();
        // Takes the folder out of `items`; `at` counted with it still there.
        let take = |items: &mut Vec<PathBuf>, at: usize| -> usize {
            match items.iter().position(|p| p == path) {
                Some(from) => {
                    items.remove(from);
                    if from < at { at - 1 } else { at }
                }
                None => at,
            }
        };
        let landed = match slot {
            PinSlot::Tile(at) => {
                let at = take(&mut tiles, at).min(tiles.len());
                list.retain(|p| p != path);
                tiles.insert(at, path.to_path_buf());
                if tiles.len() > FAVORITES_MAX
                    && let Some(last) = tiles.iter().rposition(|p| p != path)
                {
                    list.insert(0, tiles.remove(last));
                }
                PinSlot::Tile(tiles.iter().position(|p| p == path).unwrap_or(at))
            }
            PinSlot::List(at) => {
                let at = take(&mut list, at).min(list.len());
                tiles.retain(|p| p != path);
                list.insert(at, path.to_path_buf());
                PinSlot::List(at)
            }
        };
        self.favorites = Some(tiles);
        self.pinned = list;
        landed
    }

    /// Unpins, from the tiles or the list.
    pub(crate) fn unpin(&mut self, path: &Path, places: &[crate::shell::Place]) {
        let tiles = self.tiles(places);
        if tiles.iter().any(|p| p == path) {
            self.favorites = Some(tiles.into_iter().filter(|p| p != path).collect());
        }
        self.pinned.retain(|p| p != path);
    }

    /// Pins or unpins. Returns where the pin went, or `None` when unpinned.
    pub(crate) fn toggle_pin(
        &mut self,
        path: &Path,
        places: &[crate::shell::Place],
    ) -> Option<PinPlace> {
        if self.is_pinned(path, places) {
            self.unpin(path, places);
            None
        } else {
            Some(self.pin(path, places))
        }
    }

    /// Moves a tile to the front of the list below.
    pub(crate) fn move_to_list(&mut self, path: &Path, places: &[crate::shell::Place]) {
        let tiles = self.tiles(places);
        if !tiles.iter().any(|p| p == path) {
            return;
        }
        self.favorites = Some(tiles.into_iter().filter(|p| p != path).collect());
        self.pinned.retain(|p| p != path);
        self.pinned.insert(0, path.to_path_buf());
    }

    /// Moves a list entry to the last tile. Returns `false` and does nothing if the tiles are full.
    pub(crate) fn move_to_tiles(&mut self, path: &Path, places: &[crate::shell::Place]) -> bool {
        let mut tiles = self.tiles(places);
        if tiles.iter().any(|p| p == path) {
            return true;
        }
        if tiles.len() >= FAVORITES_MAX {
            return false;
        }
        self.pinned.retain(|p| p != path);
        tiles.push(path.to_path_buf());
        self.favorites = Some(tiles);
        true
    }
}

/// Slider changes affect workspace chrome only. Leave file lists and folder watchers alone.
pub(crate) struct SidebarChanged;
impl gpui::EventEmitter<SidebarChanged> for SettingsStore {}

/// Only the outer frame needs to update while a material slider moves.
pub(crate) struct FrameChanged;
impl gpui::EventEmitter<FrameChanged> for SettingsStore {}

#[derive(Clone, Copy)]
pub(crate) enum FrameControl {
    Transparency(u8),
    Blur(u8),
    Tint(Option<u32>),
    Glass(Area, u8),
    ResetGlass,
}

/// How strong the Liquid Glass reflections are in each part of Gho, in percent. Read through
/// [`Self::get`], which keeps a hand-edited file in range.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct GlassLevels {
    general: u8,
    sidebar: u8,
    quick_look: u8,
    settings: u8,
    menus: u8,
}

impl Default for GlassLevels {
    fn default() -> Self {
        // Many panes at once, or panes over a picture, need less to look the same.
        Self { general: 50, sidebar: 100, quick_look: 45, settings: 40, menus: 40 }
    }
}

impl GlassLevels {
    pub(crate) fn get(self, area: Area) -> u8 {
        match area {
            Area::General => self.general,
            Area::Sidebar => self.sidebar,
            Area::QuickLook => self.quick_look,
            Area::Settings => self.settings,
            Area::Menus => self.menus,
        }
        .min(100)
    }

    fn slot(&mut self, area: Area) -> &mut u8 {
        match area {
            Area::General => &mut self.general,
            Area::Sidebar => &mut self.sidebar,
            Area::QuickLook => &mut self.quick_look,
            Area::Settings => &mut self.settings,
            Area::Menus => &mut self.menus,
        }
    }
}

pub(crate) struct SettingsStore {
    pub(crate) settings: Settings,
    /// The settings file has been read; defaults are used until then.
    pub(crate) loaded: bool,
    /// Last folder before the previous exit (first recent entry at load time), for "Open at last location".
    pub(crate) last_session_folder: Option<PathBuf>,
    /// There was no settings file at startup: Gho runs for the first time with this profile.
    pub(crate) first_run: bool,
    path: Option<PathBuf>,
    save_task: Option<Task<()>>,
    /// Changes made so far; each write says which change it holds (see [`save_change`]).
    changes: u64,
    /// The newest change written to the file so far (see [`save_change`]).
    written: Arc<parking_lot::Mutex<u64>>,
    _quit: Option<Subscription>,
}

pub(crate) struct GlobalSettings(pub(crate) Entity<SettingsStore>);

impl Global for GlobalSettings {}

impl SettingsStore {
    /// Creates the global settings and reads the file in the background. With `path` `None` it is memory only (tests).
    pub(crate) fn init(path: Option<PathBuf>, cx: &mut App) -> Entity<Self> {
        let store = Self::unread(path.clone(), cx);
        if let Some(path) = path {
            let (tx, rx) = flume::bounded::<(Settings, bool)>(1);
            let spawned = std::thread::Builder::new()
                .name("settings-load".into())
                .spawn(move || {
                    // Nothing is saved until this reports, so a file that can't be read yet is
                    // never replaced with the defaults.
                    let Some(bytes) = read_when_free(&path, || tx.is_disconnected()) else {
                        return;
                    };
                    // No file (first run) still has to report "loaded" with defaults, otherwise nothing is saved until the next launch.
                    let Some(bytes) = bytes else {
                        let _ = tx.send((first_run_settings(&path), true));
                        return;
                    };
                    let read = parse_settings(&bytes, &path);
                    let good = read.is_some();
                    let _ = tx.send((read.unwrap_or_else(|| recover(&bytes, &path)), false));
                    if good {
                        keep_copy(&path, &bytes);
                    }
                });
            if spawned.is_ok() {
                // Wait briefly. The UI thread does not touch the file, it only waits for the background result.
                if let Ok((loaded, first_run)) = rx.recv_timeout(STARTUP_WAIT) {
                    store.update(cx, |store, cx| {
                        store.first_run = first_run;
                        store.merge_loaded(loaded, cx);
                    });
                    return store;
                }
                let weak = store.downgrade();
                cx.spawn(async move |cx| {
                    if let Ok((loaded, first_run)) = rx.recv_async().await {
                        let _ = weak.update(cx, |store, cx| {
                            store.first_run = first_run;
                            store.merge_loaded(loaded, cx);
                        });
                    }
                })
                .detach();
            }
        }
        store
    }

    /// The global settings on `path`, at the defaults until the file is read.
    fn unread(path: Option<PathBuf>, cx: &mut App) -> Entity<Self> {
        let store = cx.new(|cx| Self {
            settings: Settings::default(),
            loaded: false,
            last_session_folder: None,
            first_run: false,
            _quit: path
                .is_some()
                .then(|| cx.on_app_quit(Self::save_before_quit)),
            path,
            save_task: None,
            changes: 0,
            written: Arc::default(),
        });
        cx.set_global(GlobalSettings(store.clone()));
        store
    }

    /// Settings on `path` whose file is read only when the test calls [`Self::finish_reading`]
    /// (a slow disk).
    #[cfg(test)]
    pub(crate) fn reading_slowly(path: PathBuf, cx: &mut App) -> Entity<Self> {
        Self::unread(Some(path), cx)
    }

    /// The file read at last for [`Self::reading_slowly`].
    #[cfg(test)]
    pub(crate) fn finish_reading(&mut self, path: &Path, cx: &mut Context<Self>) {
        let bytes = std::fs::read(path).unwrap_or_default();
        let loaded = parse_settings(&bytes, path).unwrap_or_else(|| recover(&bytes, path));
        self.merge_loaded(loaded, cx);
    }

    /// Global settings. Creates a memory-only copy when not initialized (unit tests).
    pub(crate) fn global(cx: &mut App) -> Entity<Self> {
        match cx.try_global::<GlobalSettings>() {
            Some(g) => g.0.clone(),
            None => Self::init(None, cx),
        }
    }

    /// From here on nothing is written: this process only reads the user's settings.
    pub(crate) fn read_only(&mut self) {
        self.path = None;
        self._quit = None;
    }

    /// Global settings if they were set up, for callers that can't create them.
    pub(crate) fn try_global(cx: &App) -> Option<Entity<Self>> {
        cx.try_global::<GlobalSettings>().map(|g| g.0.clone())
    }

    /// Applies the loaded file, keeping folders visited in the few milliseconds since startup, and
    /// writes it if that added any.
    fn merge_loaded(&mut self, mut loaded: Settings, cx: &mut Context<Self>) {
        self.loaded = true;
        self.last_session_folder = loaded.recent.first().cloned();
        let file = loaded.clone();
        for path in self.settings.recent.iter().rev() {
            loaded.remember(path);
        }
        let merged = loaded != file;
        self.settings = loaded;
        cx.notify();
        if merged {
            self.schedule_save(cx);
        }
    }

    /// Pretends the settings file was read (tests use memory-only settings).
    #[cfg(test)]
    pub(crate) fn mark_loaded(&mut self, cx: &mut Context<Self>) {
        self.loaded = true;
        cx.notify();
    }

    /// Changes settings: applies now, writes the file in the background shortly after. Until the
    /// file is read only memory changes: a write then would replace the user's settings with the
    /// defaults (the folders visited meanwhile are kept by [`Self::merge_loaded`]).
    pub(crate) fn update(&mut self, f: impl FnOnce(&mut Settings), cx: &mut Context<Self>) {
        let before = self.settings.clone();
        f(&mut self.settings);
        if self.settings == before {
            return;
        }
        if before.search_history && !self.settings.search_history {
            crate::search_history::SearchHistory::forget_queries(cx);
        }
        cx.notify();
        if self.loaded {
            self.schedule_save(cx);
        }
    }

    /// Audio updates its own controls. Avoid cloning all preferences and
    /// invalidating every window on each step of a volume drag.
    pub(crate) fn set_audio_volume(&mut self, percent: u8, muted: bool, cx: &mut Context<Self>) {
        let level = percent.clamp(1, 100);
        if (self.settings.audio_volume, self.settings.audio_muted) == (level, muted) {
            return;
        }
        self.settings.audio_volume = level;
        self.settings.audio_muted = muted;
        if self.loaded {
            self.schedule_save(cx);
        }
    }

    pub(crate) fn set_sidebar_icon_size(&mut self, value: u8, cx: &mut Context<Self>) {
        let size = value.clamp(16, 36);
        if self.settings.sidebar_icon_size == size {
            return;
        }
        self.settings.sidebar_icon_size = size;
        cx.emit(SidebarChanged);
        if self.loaded {
            self.schedule_save(cx);
        }
    }

    pub(crate) fn set_frame(&mut self, control: FrameControl, cx: &mut Context<Self>) {
        fn replace<T: PartialEq>(slot: &mut T, value: T) -> bool {
            if *slot == value {
                return false;
            }
            *slot = value;
            true
        }
        let s = &mut self.settings;
        let changed = match control {
            FrameControl::Transparency(p) => replace(&mut s.window_transparency, p.min(100)),
            FrameControl::Blur(p) => replace(&mut s.window_blur, p.min(100)),
            FrameControl::Tint(color) => replace(&mut s.window_blur_color, color),
            FrameControl::Glass(area, p) => replace(s.glass.slot(area), p.min(100)),
            FrameControl::ResetGlass => replace(&mut s.glass, GlassLevels::default()),
        };
        if changed {
            crate::liquid_glass::set_levels(self.settings.glass);
            cx.emit(FrameChanged);
            if self.loaded {
                self.schedule_save(cx);
            }
        }
    }

    /// Writes the settings shortly, as one write with any change that follows.
    fn schedule_save(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.path.clone() else {
            return;
        };
        self.changes += 1;
        let written = Arc::clone(&self.written);
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_DELAY).await;
            let Ok((snapshot, change)) =
                this.read_with(cx, |store, _| (store.settings.clone(), store.changes))
            else {
                return;
            };
            let _ = std::thread::Builder::new()
                .name("settings-save".into())
                .spawn(move || save_change(&path, &snapshot, change, &written));
        });
        // A newer change replaces the pending write.
        self.save_task = Some(task);
    }

    /// Quitting (the notification area's Quit, the last window closing) within the write delay of
    /// a change, such as a window closed just before: write it now instead of losing it. Nothing
    /// before the file is read, which would write the defaults.
    fn save_before_quit(&mut self, cx: &mut Context<Self>) -> impl Future<Output = ()> + use<> {
        let pending = self
            .path
            .clone()
            .filter(|_| self.loaded && self.save_task.take().is_some())
            .map(|path| (path, self.settings.clone(), self.changes));
        let written = Arc::clone(&self.written);
        let background = cx.background_executor().clone();
        async move {
            if let Some((path, settings, change)) = pending {
                background
                    .spawn(async move { save_change(&path, &settings, change, &written) })
                    .await;
            }
        }
    }
}

/// Writes the settings as of change number `change`, unless a newer change is already written
/// (`written`): a write of an older one that finishes later is skipped, so the write at quit is
/// never overwritten by one that started before it.
fn save_change(path: &Path, settings: &Settings, change: u64, written: &parking_lot::Mutex<u64>) {
    let mut written = written.lock();
    if change <= *written {
        return;
    }
    match save(path, settings) {
        Ok(()) => *written = change,
        Err(err) => log::warn!("failed to write settings {}: {err}", path.display()),
    }
}

/// `%APPDATA%\Gho\settings.json` (string handling only).
pub(crate) fn default_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|dir| PathBuf::from(dir).join("Gho").join("settings.json"))
}

/// Turns "Open folders in Gho" and "Pick files with Gho" off in the settings file (for `--restore-explorer`, which runs
/// without the UI). A missing file counts as off; an unreadable one is left untouched.
pub(crate) fn turn_off_takeover(path: &Path) -> bool {
    if !path.exists() {
        return true;
    }
    let Some(mut settings) = load(path) else {
        return false;
    };
    if !settings.open_folders_in_arke && !settings.pick_files_in_gho {
        return true;
    }
    settings.open_folders_in_arke = false;
    settings.pick_files_in_gho = false;
    save(path, &settings).is_ok()
}

/// The "Win+E and the File Explorer icon open Gho too" switch, read straight from the settings
/// file before anything else starts (the folder handler deciding where Home goes). Off when the
/// file is missing or unreadable; nothing is written.
pub(crate) fn home_opens_arke() -> bool {
    default_path()
        .and_then(|path| std::fs::read(path).ok())
        .is_some_and(|bytes| win_e_switch(&bytes))
}

fn win_e_switch(bytes: &[u8]) -> bool {
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    serde_json::from_slice::<serde_json::Value>(bytes)
        .ok()
        .and_then(|v| {
            v.get("win_e_opens_arke")
                .and_then(serde_json::Value::as_bool)
        })
        .unwrap_or(false)
}

fn load(path: &Path) -> Option<Settings> {
    let bytes = std::fs::read(path).ok()?;
    parse_settings(&bytes, path)
}

/// The settings file's contents, `Some(None)` when there is none. While another program has it
/// locked (a backup, a virus scanner) this waits; `None` once nobody needs the answer (`gone`).
#[allow(
    clippy::option_option,
    reason = "no file and no answer are different things"
)]
fn read_when_free(path: &Path, gone: impl Fn() -> bool) -> Option<Option<Vec<u8>>> {
    let mut pause = std::time::Duration::from_millis(50);
    loop {
        match std::fs::read(path) {
            Ok(bytes) => return Some(Some(bytes)),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Some(None),
            Err(err) => log::warn!("can't read settings {} yet: {err}", path.display()),
        }
        if gone() {
            return None;
        }
        std::thread::sleep(pause);
        pause = (pause * 2).min(std::time::Duration::from_secs(10));
    }
}

/// The last settings file that could be read, kept next to it.
fn copy_path(path: &Path) -> PathBuf {
    path.with_extension("backup.json")
}

/// Keeps the contents of a settings file that could be read, for [`recover`].
fn keep_copy(path: &Path, bytes: &[u8]) {
    let copy = copy_path(path);
    if std::fs::read(&copy).is_ok_and(|kept| kept == bytes) {
        return;
    }
    if let Err(err) = write_whole(&copy, bytes) {
        log::warn!("can't keep a copy of the settings: {err}");
    }
}

/// Settings for a file that can't be read as it is. The file is put aside first
/// (`settings.broken.json`), as the next change writes a new one over it. Then: what can still be
/// read of it, when only some values are wrong; else the last good copy; else the defaults.
fn recover(bytes: &[u8], path: &Path) -> Settings {
    let aside = path.with_extension("broken.json");
    if let Err(err) = std::fs::write(&aside, bytes) {
        log::warn!("can't put the broken settings aside: {err}");
    }
    let text = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    if let Ok(serde_json::Value::Object(values)) = serde_json::from_slice(text) {
        let mut kept = serde_json::Map::new();
        for (key, value) in values {
            kept.insert(key.clone(), value);
            if let Err(err) = Settings::deserialize(serde_json::Value::Object(kept.clone())) {
                log::warn!("setting {key} can't be read, using its default: {err}");
                kept.remove(&key);
            }
        }
        if let Some(settings) = serde_json::to_vec(&kept)
            .ok()
            .and_then(|bytes| parse_settings(&bytes, path))
        {
            return settings;
        }
    }
    load(&copy_path(path)).unwrap_or_default()
}

/// Opt new profiles into checks only. Keep the serde default unset so older
/// profiles still honor their original update_auto preference.
fn first_run_settings(path: &Path) -> Settings {
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct LegacyPreferences {
        favorites: Option<Vec<PathBuf>>,
        update_auto: bool,
        update_check_schedule: Option<UpdateCheckSchedule>,
        update_checked: Option<u64>,
    }

    let mut settings = Settings {
        update_check_schedule: Some(UpdateCheckSchedule::Weekly),
        ..Settings::default()
    };
    if default_path().as_deref() != Some(path) {
        return settings;
    }
    let Some(legacy) = std::env::var_os("LOCALAPPDATA")
        .map(|dir| PathBuf::from(dir).join("Gho").join("settings.json"))
        .filter(|legacy| legacy != path)
    else {
        return settings;
    };
    let bytes = match std::fs::read(legacy) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return settings,
        Err(_) => return Settings::default(),
    };
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes);
    let Ok(previous) = serde_json::from_slice::<LegacyPreferences>(bytes) else {
        return Settings::default();
    };
    settings.update_auto = previous.update_auto;
    settings.update_check_schedule = previous.update_check_schedule;
    settings.update_checked = previous.update_checked;
    for pin in previous.favorites.unwrap_or_default() {
        if pin.is_absolute() && !settings.pinned.contains(&pin) {
            settings.pinned.push(pin);
        }
    }
    settings
}

/// Parses the settings file. Strips a leading BOM first: Notepad and PowerShell add one for UTF-8 and
/// serde_json rejects it, which would fall back to defaults and overwrite the user's settings on next save.
fn parse_settings(bytes: &[u8], path: &Path) -> Option<Settings> {
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    match serde_json::from_slice::<Settings>(bytes) {
        Ok(mut settings) => {
            // Older versions also remembered WSL paths as network shares.
            settings
                .net_places
                .retain(|p| arke_core::net::server_of(p).is_some());
            settings.migrate_session();
            settings.migrate_single_window(bytes);
            settings.migrate_pin_owners(bytes);
            Some(settings)
        }
        Err(err) => {
            // A broken file must not stop startup: see `recover`.
            log::warn!("invalid settings file {}: {err}", path.display());
            None
        }
    }
}

fn save(path: &Path, settings: &Settings) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let json = serde_json::to_vec_pretty(settings).map_err(std::io::Error::other)?;
    write_whole(path, &json)
}

/// Replaces `path` with `bytes`. They are on the disk before the old file goes: a power cut leaves
/// one or the other, not an empty file.
fn write_whole(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    let tmp = path.with_extension("json.tmp");
    let mut file = std::fs::File::create(&tmp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&tmp, path)
}

impl Settings {
    /// Settings from before 0.7 kept one window's tabs (`session`) and the last placement: they
    /// become the one window of the last session.
    fn migrate_pin_owners(&mut self, bytes: &[u8]) {
        const SINCE: &str = "menu_pin_seen";
        if bytes.windows(SINCE.len()).any(|w| w == SINCE.as_bytes()) {
            return;
        }
        for owner in self.menu_pin_owners.values_mut() {
            if owner == "-" {
                owner.clear();
            }
        }
    }

    fn migrate_session(&mut self) {
        if self.session_windows.is_empty() && !self.session.tabs.is_empty() {
            self.session_windows = vec![SessionWindow {
                session: self.session.clone(),
                place: self.window,
            }];
        }
    }

    /// "Open folders from other apps in a tab" (`open_external_in_tab`, before 0.7) became single
    /// window mode: a file that has only the old switch keeps its choice. The old key is read here
    /// rather than as an alias, which would fail the whole file (and so fall back to the defaults)
    /// when both keys are in it.
    fn migrate_single_window(&mut self, bytes: &[u8]) {
        const OLD: &str = "open_external_in_tab";
        if !bytes.windows(OLD.len()).any(|w| w == OLD.as_bytes()) {
            return;
        }
        let Ok(serde_json::Value::Object(map)) = serde_json::from_slice(bytes) else {
            return;
        };
        if !map.contains_key("single_window")
            && let Some(old) = map.get(OLD).and_then(serde_json::Value::as_bool)
        {
            self.single_window = old;
        }
    }

    /// The windows of the last session that have something to restore, the one used last first;
    /// at most [`RESTORED_WINDOWS_MAX`].
    pub(crate) fn last_pinned_tabs(&self) -> Session {
        let mut tabs: Vec<SessionTab> = Vec::new();
        for tab in self
            .last_windows()
            .iter()
            .flat_map(|w| w.session.tabs.iter())
            .filter(|t| t.pinned)
        {
            if !tabs.iter().any(|t| t.panes == tab.panes) {
                tabs.push(SessionTab {
                    home: false,
                    ..tab.clone()
                });
            }
        }
        Session { tabs, active: 0 }
    }

    pub(crate) fn last_windows(&self) -> Vec<SessionWindow> {
        self.session_windows
            .iter()
            .filter(|w| w.first_folder().is_some())
            .take(RESTORED_WINDOWS_MAX)
            .cloned()
            .collect()
    }

    /// Network locations global search actually indexes: user-added ones plus, when auto is on, network
    /// drives `drives` and recent shares, minus exclusions.
    pub(crate) fn searched_network(&self, drives: &[PathBuf]) -> Vec<PathBuf> {
        let mut out = self.search_network.clone();
        if self.search_network_auto {
            for p in drives.iter().chain(&self.net_places) {
                if !out.contains(p) {
                    out.push(p.clone());
                }
            }
        }
        out.retain(|p| !self.search_network_excluded.contains(p));
        out
    }

    pub(crate) fn update_schedule(&self) -> UpdateCheckSchedule {
        self.update_check_schedule.unwrap_or(if self.update_auto {
            UpdateCheckSchedule::Daily
        } else {
            UpdateCheckSchedule::Off
        })
    }

    pub(crate) fn update_channel(&self) -> crate::build_info::Channel {
        self.update_channel_choice
            .or_else(crate::build_info::built_channel)
            .unwrap_or_default()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum UpdateCheckSchedule {
    Off,
    Daily,
    Weekly,
}

// --- Export and import ---

/// Why exporting or importing a settings backup failed. Display is the reason shown in the
/// Backup card.
#[derive(Debug, thiserror::Error)]
pub(crate) enum BackupError {
    /// Settings could not be serialized.
    #[error("{0}")]
    Serialize(#[source] serde_json::Error),
    /// The file to import does not exist.
    #[error("{}", rust_i18n::t!("backup.missing"))]
    Missing {
        /// The file that was asked for.
        path: PathBuf,
    },
    /// The file to import could not be read.
    #[error("{source}")]
    Read {
        /// The file being read.
        path: PathBuf,
        /// Underlying error.
        #[source]
        source: std::io::Error,
    },
    /// The export could not be written.
    #[error("{source}")]
    Write {
        /// The file being written.
        path: PathBuf,
        /// Underlying error.
        #[source]
        source: std::io::Error,
    },
    /// The file is not JSON.
    #[error("{}", rust_i18n::t!("backup.not_json"))]
    NotJson(#[source] serde_json::Error),
    /// The file is JSON but not Gho settings.
    #[error("{}", rust_i18n::t!("backup.not_arke"))]
    NotArke,
    /// The file looks like Gho settings but a field does not fit.
    #[error("{}", rust_i18n::t!("backup.broken", error = .0))]
    Broken(#[source] serde_json::Error),
}

/// Marker in exported files so import only accepts Gho settings, not arbitrary JSON.
const EXPORT_MARK: &str = "arke_settings_export";

impl Settings {
    /// Strips per-machine, per-session state for export (tabs, window placement, recent folders).
    fn for_export(&self) -> Self {
        let mut out = self.clone();
        out.session = Session::default();
        out.session_windows.clear();
        out.window = None;
        out.recent.clear();
        std::sync::Arc::make_mut(&mut out.labels).files.clear();
        out
    }

    /// Applies imported settings while keeping this machine's tabs, window placement and recent folders.
    pub(crate) fn imported(&self, mut from: Self) -> Self {
        from.session.clone_from(&self.session);
        from.session_windows.clone_from(&self.session_windows);
        from.window = self.window;
        from.recent.clone_from(&self.recent);
        from.labels.clone_from(&self.labels);
        from
    }
}

/// Serializes settings for export (pure).
pub(crate) fn export_json(settings: &Settings) -> Result<Vec<u8>, BackupError> {
    let mut value = serde_json::to_value(settings.for_export()).map_err(BackupError::Serialize)?;
    if let Some(object) = value.as_object_mut() {
        object.insert(EXPORT_MARK.into(), serde_json::Value::from(1));
    }
    serde_json::to_vec_pretty(&value).map_err(BackupError::Serialize)
}

/// Parses an exported file (pure). Also accepts Gho's own `settings.json` (marker present, or settings-only fields).
pub(crate) fn parse_export(bytes: &[u8]) -> Result<Settings, BackupError> {
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let value: serde_json::Value = serde_json::from_slice(bytes).map_err(BackupError::NotJson)?;
    let arke = value.get(EXPORT_MARK).is_some()
        || (value.get("one_tab_per_folder").is_some() && value.get("density").is_some())
        || (value.get("tab_layout").is_some() && value.get("density").is_some());
    if !value.is_object() || !arke {
        return Err(BackupError::NotArke);
    }
    serde_json::from_value(value).map_err(BackupError::Broken)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weekly_checks_only_for_new_profiles() {
        let path = Path::new("first-run-test.json");
        let fresh = first_run_settings(path);
        assert_eq!(fresh.update_schedule(), UpdateCheckSchedule::Weekly);
        assert!(!fresh.update_auto, "no unattended downloads");
        for (json, expected) in [
            (r#"{}"#, UpdateCheckSchedule::Off),
            (r#"{"update_auto":false}"#, UpdateCheckSchedule::Off),
            (r#"{"update_auto":true}"#, UpdateCheckSchedule::Daily),
            (r#"{"update_check_schedule":"off"}"#, UpdateCheckSchedule::Off),
            (r#"{"update_check_schedule":"daily"}"#, UpdateCheckSchedule::Daily),
            (r#"{"update_check_schedule":"weekly"}"#, UpdateCheckSchedule::Weekly),
        ] {
            let loaded = parse_settings(json.as_bytes(), path).unwrap();
            assert_eq!(loaded.update_schedule(), expected);
            let saved = serde_json::to_vec(&loaded).unwrap();
            assert_eq!(parse_settings(&saved, path).unwrap().update_schedule(), expected);
        }
    }

    #[test]
    fn blur_toggle_preserves_existing_profiles_and_slider_values() {
        let mut settings: Settings = serde_json::from_str(r#"{"window_blur":64,"window_transparency":42}"#).unwrap();
        assert!(settings.blur_enabled);
        settings.blur_enabled = false;
        let saved = serde_json::to_string(&settings).unwrap();
        let restored: Settings = serde_json::from_str(&saved).unwrap();
        assert!(!restored.blur_enabled);
        assert_eq!((restored.window_blur, restored.window_transparency), (64, 42));
    }

    #[test]
    fn new_installs_start_without_blur_and_with_calm_menus() {
        let new = Settings::default();
        assert!(!new.blur_enabled);
        assert_eq!(new.glass.get(Area::Menus), 40);
        // What someone already has stays.
        let theirs = r#"{"blur_enabled":true,"glass":{"menus":100}}"#;
        let theirs: Settings = serde_json::from_str(theirs).unwrap();
        assert!(theirs.blur_enabled);
        assert_eq!(theirs.glass.get(Area::Menus), 100);
    }

    #[test]
    fn glass_levels_fill_in_what_a_file_leaves_out_and_stay_in_range() {
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(old.glass, GlassLevels::default());
        let edited: Settings =
            serde_json::from_str(r#"{"glass":{"sidebar":20,"menus":250}}"#).unwrap();
        assert_eq!(edited.glass.get(Area::Sidebar), 20);
        assert_eq!(edited.glass.get(Area::Menus), 100);
        assert_eq!(edited.glass.get(Area::Settings), GlassLevels::default().get(Area::Settings));
    }

    #[gpui::test]
    fn frame_controls_keep_their_values_when_opaque(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let store = SettingsStore::init(None, cx);
            store.update(cx, |store, cx| {
                store.set_frame(FrameControl::Blur(255), cx);
                store.set_frame(FrameControl::Tint(Some(0x176881)), cx);
                store.set_frame(FrameControl::Transparency(0), cx);
                assert_eq!(store.settings.window_transparency, 0);
                store.set_frame(FrameControl::Transparency(55), cx);
                assert_eq!(store.settings.window_blur, 100);
                assert_eq!(store.settings.window_blur_color, Some(0x176881));
                assert_eq!(store.settings.window_transparency, 55);
            });
        });
    }

    /// Global search network locations: user-added plus, when auto is on, network drives and recent shares,
    /// minus exclusions, without duplicates.
    #[test]
    fn searched_network_merges_auto_and_exclusions() {
        let p = PathBuf::from;
        let mut s = Settings {
            search_network: vec![p(r"\\nas\manual")],
            net_places: vec![p(r"\\nas\recent"), p(r"\\nas\manual")],
            search_network_excluded: vec![p(r"\\nas\recent")],
            ..Settings::default()
        };
        assert_eq!(
            s.searched_network(&[p(r"X:\"), p(r"Y:\")]),
            [p(r"\\nas\manual"), p(r"X:\"), p(r"Y:\")]
        );
        s.search_network_auto = false;
        assert_eq!(s.searched_network(&[p(r"X:\")]), [p(r"\\nas\manual")]);
    }

    /// A UTF-8 BOM from Notepad or PowerShell still loads instead of falling back to defaults,
    /// which would overwrite the settings on the next save.
    #[test]
    fn settings_with_a_byte_order_mark_still_load() {
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice(br#"{"global_search": true, "show_hidden": true}"#);
        let s = parse_settings(&bytes, Path::new("settings.json")).unwrap();
        assert!(s.global_search && s.show_hidden);
    }

    #[gpui::test]
    fn quick_look_volume_survives_save_and_older_settings(cx: &mut gpui::TestAppContext) {
        let path = Path::new("settings.json");
        let old = parse_settings(b"{}", path).unwrap();
        assert_eq!((old.audio_volume, old.audio_muted), (80, false));
        cx.update(|cx| {
            let store = SettingsStore::init(None, cx);
            store.update(cx, |store, cx| {
                for muted in [false, true] {
                    store.set_audio_volume(37, muted, cx);
                    let bytes = serde_json::to_vec(&store.settings).unwrap();
                    let saved = parse_settings(&bytes, path).unwrap();
                    assert_eq!((saved.audio_volume, saved.audio_muted), (37, muted));
                }
            });
        });
    }

    /// Changed shortcuts are written to the file and read back; files from before have none.
    #[test]
    fn changed_shortcuts_survive_a_save() {
        let mut s = Settings::default();
        s.shortcuts
            .insert("go_up".to_owned(), vec!["ctrl-alt-u".to_owned()]);
        s.shortcuts.insert("refresh".to_owned(), Vec::new());
        s.recent_commands = vec!["refresh".to_owned()];
        let bytes = serde_json::to_vec(&s).unwrap();
        let back = parse_settings(&bytes, Path::new("settings.json")).unwrap();
        assert_eq!(back.shortcuts, s.shortcuts);
        assert_eq!(back.recent_commands, s.recent_commands);
        let old = parse_settings(br#"{"show_hidden": true}"#, Path::new("settings.json")).unwrap();
        assert!(old.shortcuts.is_empty() && old.recent_commands.is_empty());
    }

    /// A missing shade means Dark, and saved choices keep the color they had under their old names.
    #[test]
    fn dark_shade_defaults_to_dark() {
        let old = parse_settings(br#"{"theme": "dark"}"#, Path::new("settings.json")).unwrap();
        assert_eq!(old.dark_shade, DarkShade::Dark);
        let gray =
            parse_settings(br#"{"dark_shade": "gray"}"#, Path::new("settings.json")).unwrap();
        assert_eq!(gray.dark_shade, DarkShade::Dark);
        let black =
            parse_settings(br#"{"dark_shade": "black"}"#, Path::new("settings.json")).unwrap();
        assert_eq!(black.dark_shade, DarkShade::DarkGray);
    }

    /// Settings from before 0.7 kept one window's tabs and the last placement: they become the one
    /// window of the last session. A file with every window keeps them as they are.
    #[test]
    fn an_old_single_window_session_becomes_the_first_window() {
        let old = br#"{
            "session": {"tabs": [{"panes": ["C:\\a", "C:\\b"]}, {"panes": ["C:\\c"]}], "active": 1},
            "window": {"x": 10, "y": 20, "width": 900, "height": 700}
        }"#;
        let s = parse_settings(old, Path::new("settings.json")).unwrap();
        let windows = s.last_windows();
        assert_eq!(windows.len(), 1);
        assert_eq!(windows[0].session, s.session);
        assert_eq!(windows[0].session.active, 1);
        assert_eq!(windows[0].place, s.window);
        assert_eq!(windows[0].first_folder(), Some(&PathBuf::from(r"C:\a")));

        let tab = |path: &str| SessionTab {
            panes: vec![PathBuf::from(path)],
            active_pane: 0,
            ratio: 0.5,
            pinned: false,
            synced: false,
            home: false,
        };
        let window = |path: &str| SessionWindow {
            session: Session {
                tabs: vec![tab(path)],
                active: 0,
            },
            place: None,
        };
        let new = Settings {
            session: window(r"C:\front").session,
            session_windows: vec![window(r"C:\front"), window(r"C:\behind")],
            ..Settings::default()
        };
        let bytes = serde_json::to_vec(&new).unwrap();
        let back = parse_settings(&bytes, Path::new("settings.json")).unwrap();
        assert_eq!(back.session_windows, new.session_windows);
        // Nothing to restore in an empty session.
        assert!(Settings::default().last_windows().is_empty());
    }

    /// "Open folders from other apps in a tab" turned off before 0.7 keeps single window mode off.
    #[test]
    fn the_old_tab_switch_carries_over_to_single_window() {
        let off = parse_settings(
            br#"{"open_external_in_tab": false}"#,
            Path::new("settings.json"),
        )
        .unwrap();
        assert!(!off.single_window);
        let default = parse_settings(b"{}", Path::new("settings.json")).unwrap();
        assert!(default.single_window);
        // The old key isn't written back.
        let json = serde_json::to_string(&off).unwrap();
        assert!(!json.contains("open_external_in_tab"), "{json}");
    }

    /// A file with both the old switch and single window mode (an older Gho ran after 0.7 and
    /// kept the key it knew) is read, not replaced by the defaults; the new key wins.
    #[test]
    fn both_tab_switches_in_one_file_still_read() {
        let both =
            br#"{"single_window": false, "open_external_in_tab": true, "show_hidden": true}"#;
        let s = parse_settings(both, Path::new("settings.json")).expect("read");
        assert!(!s.single_window);
        assert!(s.show_hidden, "the rest of the file too");
        let both = br#"{"open_external_in_tab": false, "single_window": true}"#;
        assert!(
            parse_settings(both, Path::new("settings.json"))
                .unwrap()
                .single_window
        );
    }

    /// Writes finishing out of order: a write of an older change that ends after a newer one
    /// leaves the newer one in the file.
    #[test]
    fn an_older_write_never_replaces_a_newer_one() {
        let dir = std::env::temp_dir().join(format!("gho-save-order-{}", std::process::id()));
        let path = dir.join("settings.json");
        let written = parking_lot::Mutex::new(0);
        let with_recent = |p: &str| Settings {
            recent: vec![PathBuf::from(p)],
            ..Settings::default()
        };
        save_change(&path, &with_recent(r"C:\new"), 2, &written);
        save_change(&path, &with_recent(r"C:\old"), 1, &written);
        assert_eq!(load(&path).unwrap().recent, [PathBuf::from(r"C:\new")]);
        // The same change again is no newer either.
        save_change(&path, &with_recent(r"C:\again"), 2, &written);
        assert_eq!(load(&path).unwrap().recent, [PathBuf::from(r"C:\new")]);
        save_change(&path, &with_recent(r"C:\newer"), 3, &written);
        assert_eq!(load(&path).unwrap().recent, [PathBuf::from(r"C:\newer")]);
        assert_eq!(*written.lock(), 3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Settings saved before the Recycle Bin moved into the pinned list keep it pinned.
    #[test]
    fn recycle_bin_is_pinned_unless_unpinned() {
        let old = parse_settings(br#"{"pinned": []}"#, Path::new("settings.json")).unwrap();
        assert!(old.recycle_pinned);
        let unpinned =
            parse_settings(br#"{"recycle_pinned": false}"#, Path::new("settings.json")).unwrap();
        assert!(!unpinned.recycle_pinned);
    }

    #[test]
    fn export_and_import_round_trip() {
        let mut mine = Settings {
            density: Density::Compact,
            show_hidden: true,
            recent: vec![PathBuf::from(r"C:\work")],
            ..Settings::default()
        };
        mine.session.tabs.push(SessionTab {
            panes: vec![PathBuf::from(r"C:\tab")],
            active_pane: 0,
            ratio: 0.5,
            pinned: false,
            synced: false,
            home: false,
        });
        mine.session_windows.push(SessionWindow {
            session: mine.session.clone(),
            place: None,
        });
        let bytes = export_json(&mine).unwrap();
        let text = String::from_utf8(bytes.clone()).unwrap();
        assert!(text.contains(EXPORT_MARK));
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            value["recent"],
            serde_json::json!([]),
            "recent folders are not exported"
        );
        assert_eq!(
            value["session"]["tabs"],
            serde_json::json!([]),
            "tabs are not exported"
        );
        assert_eq!(value["session_windows"], serde_json::json!([]));
        let back = parse_export(&bytes).unwrap();
        assert_eq!(back.density, Density::Compact);
        assert!(back.show_hidden);
        assert!(back.session.tabs.is_empty() && back.recent.is_empty());

        let other = Settings {
            recent: vec![PathBuf::from(r"D:\other")],
            ..Settings::default()
        };
        let applied = other.imported(back);
        assert_eq!(applied.density, Density::Compact);
        assert_eq!(applied.recent, vec![PathBuf::from(r"D:\other")]);

        assert!(matches!(
            parse_export(b"{\"name\": \"package\"}"),
            Err(BackupError::NotArke)
        ));
        assert!(matches!(
            parse_export(b"not json"),
            Err(BackupError::NotJson(_))
        ));
        assert!(matches!(parse_export(b"[1, 2]"), Err(BackupError::NotArke)));
    }

    /// Pinning fills the tiles first, then the list. Unpinning works from either. Entries can move
    /// between the two, but not onto full tiles.
    #[test]
    fn pin_fills_tiles_then_the_list() {
        use crate::shell::{KnownFolder, Place, PlaceKind};
        let places = vec![
            Place {
                label: "User".into(),
                path: PathBuf::from(r"C:\home"),
                kind: PlaceKind::Folder(KnownFolder::Profile),
            },
            Place {
                label: "Desktop".into(),
                path: PathBuf::from(r"C:\home\Desktop"),
                kind: PlaceKind::Folder(KnownFolder::Desktop),
            },
        ];
        let p = |n: usize| PathBuf::from(format!(r"D:\p{n}"));
        let mut s = Settings::default();
        // Default tiles (Desktop) count as pinned; the profile folder is not a tile.
        assert!(s.is_pinned(Path::new(r"C:\home\Desktop"), &places));
        assert!(!s.is_pinned(Path::new(r"C:\home"), &places));

        for n in 1..FAVORITES_MAX {
            s.pin(&p(n), &places);
        }
        assert_eq!(s.tiles(&places).len(), FAVORITES_MAX);
        assert!(s.pinned.is_empty());
        // Tiles full: further pins go to the list; pinning twice changes nothing.
        s.pin(&p(100), &places);
        s.pin(&p(100), &places);
        s.pin(&p(1), &places);
        assert_eq!(s.pinned, [p(100)]);
        assert_eq!(s.tiles(&places).len(), FAVORITES_MAX);
        assert!(s.is_pinned(&p(100), &places));

        // Tiles full, so a list entry cannot move up.
        assert!(!s.move_to_tiles(&p(100), &places));
        assert_eq!(s.pinned, [p(100)]);
        // Moving a tile down (to the front of the list) frees a slot, then the list entry can move up.
        s.move_to_list(&p(3), &places);
        assert_eq!(s.pinned, [p(3), p(100)]);
        assert!(s.move_to_tiles(&p(100), &places));
        assert_eq!(s.pinned, [p(3)]);
        assert_eq!(s.tiles(&places).last(), Some(&p(100)));

        // Unpinning works for tiles, list entries and defaults.
        s.toggle_pin(&p(3), &places);
        s.toggle_pin(&p(100), &places);
        s.unpin(Path::new(r"C:\home\Desktop"), &places);
        assert!(s.pinned.is_empty());
        assert!(!s.is_pinned(&p(100), &places));
        assert!(!s.is_pinned(Path::new(r"C:\home\Desktop"), &places));
        // Removed from the tiles: p100 and Desktop (p3 was in the list at that point).
        assert_eq!(s.tiles(&places).len(), FAVORITES_MAX - 2);
    }

    /// Dragging reorders within an area and moves across areas; onto full tiles a list entry swaps.
    #[test]
    fn dragging_pins_reorders_and_moves_between_areas() {
        let p = |n: usize| PathBuf::from(format!(r"D:\p{n}"));
        let mut s = Settings {
            favorites: Some(vec![p(0), p(1), p(2)]),
            pinned: vec![p(10), p(11)],
            ..Settings::default()
        };
        // Dragging forward within the tiles lands on that slot.
        s.place_pin(&p(0), PinSlot::Tile(2), &[]);
        assert_eq!(s.favorites, Some(vec![p(1), p(2), p(0)]));
        // List entry onto tiles with room: inserted before that slot.
        s.place_pin(&p(11), PinSlot::Tile(0), &[]);
        assert_eq!(s.favorites, Some(vec![p(11), p(1), p(2), p(0)]));
        assert_eq!(s.pinned, [p(10)]);
        // Tile to the end of the list.
        s.place_pin(&p(1), PinSlot::List(usize::MAX), &[]);
        assert_eq!(s.favorites, Some(vec![p(11), p(2), p(0)]));
        assert_eq!(s.pinned, [p(10), p(1)]);
        // Reorder within the list.
        s.place_pin(&p(1), PinSlot::List(0), &[]);
        assert_eq!(s.pinned, [p(1), p(10)]);
        // Dragging does not add unpinned folders.
        s.place_pin(&p(99), PinSlot::Tile(0), &[]);
        assert!(!s.is_pinned(&p(99), &[]));

        // Tiles full: a list entry dragged onto them swaps with that tile.
        let mut full = Settings {
            favorites: Some((0..FAVORITES_MAX).map(p).collect()),
            pinned: vec![p(50), p(51)],
            ..Settings::default()
        };
        full.place_pin(&p(51), PinSlot::Tile(3), &[]);
        let tiles = full.favorites.clone().unwrap();
        assert_eq!(tiles.len(), FAVORITES_MAX);
        assert_eq!(tiles[3], p(51));
        assert_eq!(full.pinned, [p(50), p(3)]);
    }

    /// Folders dragged onto the sidebar go in at an insertion point, whether pinned before or not.
    #[test]
    fn inserting_pins_adds_or_moves_them_to_the_insertion_point() {
        let p = |n: usize| PathBuf::from(format!(r"D:\p{n}"));
        let mut s = Settings {
            favorites: Some(vec![p(0), p(1), p(2)]),
            pinned: vec![p(10)],
            ..Settings::default()
        };
        // A new folder between the first two tiles.
        assert_eq!(s.insert_pin(&p(5), PinSlot::Tile(1), &[]), PinSlot::Tile(1));
        assert_eq!(s.favorites, Some(vec![p(0), p(5), p(1), p(2)]));
        // A tile moved forward: the point is counted with it still there.
        assert_eq!(s.insert_pin(&p(0), PinSlot::Tile(3), &[]), PinSlot::Tile(2));
        assert_eq!(s.favorites, Some(vec![p(5), p(1), p(0), p(2)]));
        // A list entry onto the tiles leaves the list; a tile into the list leaves the tiles.
        s.insert_pin(&p(10), PinSlot::Tile(0), &[]);
        assert_eq!(s.favorites, Some(vec![p(10), p(5), p(1), p(0), p(2)]));
        assert!(s.pinned.is_empty());
        s.insert_pin(&p(1), PinSlot::List(usize::MAX), &[]);
        assert_eq!(s.pinned, [p(1)]);

        // Full tiles: the last other tile makes room, to the top of the list.
        let mut full = Settings {
            favorites: Some((0..FAVORITES_MAX).map(p).collect()),
            pinned: vec![p(50)],
            ..Settings::default()
        };
        full.insert_pin(&p(99), PinSlot::Tile(usize::MAX), &[]);
        let tiles = full.favorites.clone().unwrap();
        assert_eq!(tiles.len(), FAVORITES_MAX);
        assert_eq!(tiles.last(), Some(&p(99)));
        assert_eq!(full.pinned, [p(FAVORITES_MAX - 1), p(50)]);
    }

    #[test]
    fn round_trips_and_tolerates_missing_fields() {
        let dir = std::env::temp_dir().join(format!("gho-settings-test-{}", std::process::id()));
        let path = dir.join("settings.json");
        let mut s = Settings::default();
        s.toggle_pin(Path::new(r"C:\a"), &[]);
        s.remember(Path::new(r"C:\b"));
        s.remember(Path::new(r"C:\c"));
        s.remember(Path::new(r"C:\b"));
        s.density = Density::Compact;
        save(&path, &s).unwrap();
        assert_eq!(load(&path), Some(s.clone()));
        assert_eq!(
            s.recent,
            [PathBuf::from(r"C:\b"), PathBuf::from(r"C:\c")],
            "most recent first, no duplicates"
        );
        // Old settings files with missing fields get defaults.
        std::fs::write(&path, br#"{"pinned":["D:\\x"]}"#).unwrap();
        let old = load(&path).unwrap();
        assert_eq!(old.pinned, [PathBuf::from(r"D:\x")]);
        assert!(
            old.show_extensions && old.show_thumbnails && !old.keep_running && old.fast_recycle,
            "new switches default to on"
        );
        assert!(
            !old.open_folders_in_arke,
            "taking over Explorer is opt-in, never on by default"
        );
        // `--restore-explorer` flips only that switch in the file.
        std::fs::write(
            &path,
            br#"{"pinned":["D:\\x"],"open_folders_in_arke":true}"#,
        )
        .unwrap();
        assert!(turn_off_takeover(&path));
        let off = load(&path).unwrap();
        assert!(!off.open_folders_in_arke);
        assert_eq!(off.pinned, [PathBuf::from(r"D:\x")], "other settings stay");
        std::fs::write(&path, b"{ broken").unwrap();
        assert!(
            !turn_off_takeover(&path),
            "an unreadable file is left alone"
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"{ broken");
        // Accent is a string; unknown values fall back to the default and other settings still load.
        std::fs::write(&path, br##"{"accent":"#0078D4","density":"compact"}"##).unwrap();
        let blue = load(&path).unwrap();
        assert_eq!(blue.accent, Accent::Color(0x0078d4));
        assert_eq!(blue.density, Density::Compact);
        std::fs::write(&path, br#"{"accent":"sparkly","density":"compact"}"#).unwrap();
        let odd = load(&path).unwrap();
        assert_eq!(odd.accent, Accent::Gho);
        assert_eq!(odd.density, Density::Compact);
        let windows = Settings {
            accent: Accent::Windows,
            ..Settings::default()
        };
        save(&path, &windows).unwrap();
        assert_eq!(load(&path).unwrap().accent, Accent::Windows);
        std::fs::write(&path, br#"{"tint":"accent","material":"mica_alt"}"#).unwrap();
        let look = load(&path).unwrap();
        assert_eq!(
            (look.tint, look.window_transparency),
            (Tint::Accent, Settings::default().window_transparency)
        );
        std::fs::write(&path, br##"{"tint":"#102030"}"##).unwrap();
        assert_eq!(load(&path).unwrap().tint, Tint::Color(0x10_2030));
        assert_eq!(Accent::parse_hex("#0af"), Some(0x00aaff));
        assert_eq!(Accent::parse_hex("0078d4"), Some(0x0078d4));
        assert_eq!(Accent::parse_hex("#0078d"), None);
        assert_eq!(Accent::parse_hex("zzzzzz"), None);
        // A corrupt file does not panic.
        std::fs::write(&path, b"{not json").unwrap();
        assert_eq!(load(&path), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A settings file that can't be read as it is keeps what can be, else the last good copy is
    /// used; the file itself is put aside.
    #[test]
    fn a_damaged_settings_file_is_recovered() {
        let dir = std::env::temp_dir().join(format!("gho-damaged-settings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        let broken = |bytes: &[u8]| {
            assert_eq!(parse_settings(bytes, &path), None);
            let settings = recover(bytes, &path);
            assert_eq!(std::fs::read(dir.join("settings.broken.json")).unwrap(), bytes);
            settings
        };
        assert_eq!(broken(b""), Settings::default(), "no copy yet");

        // One wrong value costs only that setting.
        let one = broken(br#"{"show_hidden":"maybe","pinned":["D:\\x"],"density":"compact"}"#);
        assert_eq!(one.show_hidden, Settings::default().show_hidden);
        assert_eq!(one.pinned, [PathBuf::from(r"D:\x")]);
        assert_eq!(one.density, Density::Compact);

        // Cut short, or empty after a power cut: the copy from the last start.
        let good = Settings {
            pinned: vec![PathBuf::from(r"D:\kept")],
            ..Settings::default()
        };
        save(&path, &good).unwrap();
        keep_copy(&path, &std::fs::read(&path).unwrap());
        assert_eq!(broken(b"{\"pinned\": [\"D:"), good);
        assert_eq!(broken(&[0; 64]), good);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A locked settings file is waited for; a missing one is a first run.
    #[test]
    fn a_locked_settings_file_is_waited_for() {
        use std::os::windows::fs::OpenOptionsExt as _;
        let dir = std::env::temp_dir().join(format!("gho-locked-settings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        assert_eq!(read_when_free(&path, || false), Some(None));
        std::fs::write(&path, b"{}").unwrap();
        let lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
        assert_eq!(read_when_free(&path, || true), None, "nobody waits");
        let reader = std::thread::spawn({
            let path = path.clone();
            move || read_when_free(&path, || false)
        });
        std::thread::sleep(std::time::Duration::from_millis(120));
        assert!(!reader.is_finished());
        drop(lock);
        assert_eq!(reader.join().unwrap(), Some(Some(b"{}".to_vec())));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn saved_remote_places_replace_by_url_and_hold_no_password() {
        let mut s = Settings::default();
        let place = |url: &str, key: Option<&str>| RemotePlace {
            url: PathBuf::from(url),
            key_file: key.map(PathBuf::from),
        };
        s.save_remote_place(place("sftp://a@nas", None));
        s.save_remote_place(place("https://dav.example.com/files", None));
        s.save_remote_place(place("sftp://a@nas", Some(r"C:\k\id_ed25519")));
        assert_eq!(s.remote_places.len(), 2, "same URL replaces");
        assert_eq!(
            s.remote_places[0],
            place("sftp://a@nas", Some(r"C:\k\id_ed25519"))
        );
        let json = serde_json::to_string(&s).unwrap();
        assert!(json.contains("remote_places") && !json.contains("password"));
        let back: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(back.remote_places, s.remote_places);
        s.forget_remote_place(Path::new("sftp://a@nas"));
        assert_eq!(
            s.remote_places,
            [place("https://dav.example.com/files", None)]
        );
    }

    #[test]
    fn remembers_the_shares_of_network_folders() {
        let mut s = Settings::default();
        s.remember_share(Path::new(r"C:\Users"));
        s.remember_share(Path::new(r"\\?\C:\x"));
        s.remember_share(Path::new(r"\\wsl.localhost\Ubuntu\home"));
        s.remember_share(Path::new(r"\\wsl$\Ubuntu"));
        assert!(
            s.net_places.is_empty(),
            "local and WSL paths are not remembered"
        );
        s.remember_share(Path::new(r"\\nas\docs\2026\report"));
        s.remember_share(Path::new(r"\\nas\media"));
        s.remember_share(Path::new(r"\\NAS\DOCS\other"));
        assert_eq!(
            s.net_places,
            [PathBuf::from(r"\\NAS\DOCS"), PathBuf::from(r"\\nas\media")],
            "the share itself, case-insensitive, newest first"
        );
        for i in 0..10 {
            s.remember_share(Path::new(&format!(r"\\server{i}\share")));
        }
        assert_eq!(s.net_places.len(), NET_PLACES_MAX);
        assert!(s.net_places.contains(&PathBuf::from(r"\\server9\share")));
        s.forget_share(Path::new(r"\\server9\share"));
        assert!(!s.net_places.contains(&PathBuf::from(r"\\server9\share")));
    }

    #[test]
    fn the_win_e_switch_is_read_without_loading_the_rest() {
        assert!(win_e_switch(br#"{"win_e_opens_arke":true,"pinned":[]}"#));
        assert!(win_e_switch(b"\xEF\xBB\xBF{\"win_e_opens_arke\":true}"));
        assert!(!win_e_switch(br#"{"win_e_opens_arke":false}"#));
        assert!(
            !win_e_switch(br#"{"open_folders_in_arke":true}"#),
            "off unless set"
        );
        assert!(!win_e_switch(b"{ broken"));
    }

    #[test]
    fn uninstall_keeps_settings_but_turns_takeover_off() {
        let dir = std::env::temp_dir().join(format!("gho-test-takeover-{}", std::process::id()));
        let path = dir.join("settings.json");
        let _ = std::fs::remove_dir_all(&dir);
        assert!(turn_off_takeover(&path), "no file, nothing to do");
        let settings = Settings {
            open_folders_in_arke: true,
            show_hidden: true,
            ..Settings::default()
        };
        save(&path, &settings).unwrap();
        assert!(turn_off_takeover(&path));
        let kept = load(&path).unwrap();
        assert!(!kept.open_folders_in_arke);
        assert!(kept.show_hidden, "other settings stay");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

const fn yes() -> bool {
    true
}

const DEFAULT_WINDOW_BLUR: u8 = 60;

fn deserialize_window_blur<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u8, D::Error> {
    #[derive(serde::Deserialize)]
    #[serde(untagged)]
    enum Blur {
        Percent(u8),
        Enabled(bool),
    }
    use serde::Deserialize as _;
    Ok(match Blur::deserialize(d)? {
        Blur::Percent(percent) => percent.min(100),
        Blur::Enabled(true) => DEFAULT_WINDOW_BLUR,
        Blur::Enabled(false) => 0,
    })
}
