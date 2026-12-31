//! Rendering for `Explorer`.
//!
//! - **Top bar** is drawn on the frame (transparent): back/forward/up, path, filter box, drag area,
//!   window buttons.
//! - **Paper** (`surface` + `elev_2`): context bar, column headers, list; toasts sit in the paper's
//!   bottom-right, with recycle confirmation centered at the bottom.
//!
//! Only `theme` tokens are allowed (enforced by `tests::ui_code_uses_theme_tokens`).

use gpui::Focusable as _;
use rust_i18n::t;
use std::fmt::Write as _;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use arke_core::Entry;
use arke_core::NavKind;
use arke_core::SortColumn;
use arke_core::filetype::{FileKind, file_kind};
use arke_core::format::{format_count, format_size};
use arke_core::path::NameError;
use arke_core::search::MAX_HITS;
use gpui::{
    AnimationExt, AnyElement, App, ClickEvent, Context, Entity, ExternalPaths, MouseButton, MouseDownEvent,
    NavigationDirection, ObjectFit, Pixels, RenderImage, SharedString, Window, WindowControlArea,
    anchored, deferred, div, img, prelude::*, px, svg, uniform_list,
};

use super::layout;
use super::{
    CopyFiles, CutFiles, DeleteFiles, ErrorAction, Escape, Explorer, ExplorerEvent, FocusOtherPane,
    GoBack, GoForward, GoUp, NewFolder, OpenSelected, PasteFiles, RenameFile, ViewColumns, ViewPictures,
    ViewDetails, ViewMode,
};
use super::sizes::FolderSize;
use super::{DragPreview, DraggedFiles, drop_external_into, drop_into};
use crate::a11y::A11yExt as _;
use crate::assets::Icon;
use crate::media::{MediaKey, MediaPage};
use crate::part::Part;
use crate::settings::GlobalSettings;
use crate::text_input::TextInput;
use crate::theme::{self, UiFont as _};
use crate::workspace::TooltipBelowExt as _;

/// Blank items after the last of `count` items of height `item`: one, so a long list scrolled to
/// its end still has a place to right-click for the folder menu, click to deselect or drop files,
/// clear of the selection summary in the corner. None while everything fits: a list never scrolls
/// into nothing.
///
/// A blank item, not bottom padding: `uniform_list` leaves out rows that start in its padding, so
/// that would show as a blank band at every scroll position, not just after the last row.
pub(super) fn tail_items(count: usize, item: Pixels, scroll: &gpui::UniformListScrollHandle) -> usize {
    // As laid out last; nothing is before the first frame.
    let room = scroll.0.borrow().base_handle.bounds().size.height;
    usize::from(room > px(0.) && item * count as f32 > room)
}

/// How long regular toasts stay before closing
const NOTICE_TTL: Duration = Duration::from_secs(5);
/// A notice with Undo stays longer, so there's time to reach the button.
const NOTICE_UNDO_TTL: Duration = Duration::from_secs(10);
/// Widest the rename problem message gets before wrapping.
fn rename_balloon_w() -> gpui::Pixels {
    crate::theme::scaled_px(440.)
}
/// Above this many selected items the total size isn't computed (avoids a long walk on every
/// render)
const SIZE_SUM_MAX: usize = 5_000;
/// Below this pane width context bar buttons show icons only
fn compact_bar() -> gpui::Pixels {
    crate::theme::scaled_px(860.)
}
/// Below this pane width "Copy to/Move to the other side" show icons only (split view)
fn peer_labels_min() -> gpui::Pixels {
    crate::theme::scaled_px(600.)
}

impl Explorer {
    // ───────────────────────── Top bar (on the frame) ─────────────────────────

    /// The search box at `width` (see [`super::top_bar`]). At the width of a button it shows only
    /// its magnifier until clicked (or Ctrl+F).
    pub(super) fn render_filter_box(
        &mut self,
        state: layout::SearchBox,
        width: Pixels,
        shortcut: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let focused = state == layout::SearchBox::Typing;
        let active = !self.query.is_empty() || self.search_mode;
        let collapsed = width <= theme::h_ctl();
        // Not in use but holding text: it shows from its start and ends in "…"; the tooltip has
        // all of it.
        let summary = !focused && !collapsed && !self.query.is_empty();
        let radius = if collapsed { theme::h_ctl() / 2. } else { theme::r_12() };
        let panel = self.render_search_panel(focused, width, window, cx);
        let filter_box = div()
            .id("filter-box")
            .debug_selector(|| "filter-box".to_owned())
            .key_context("FilterBar")
            .on_action(cx.listener(Self::filter_to_list))
            .w_full()
            .map(|d| Self::search_box_presses(d, collapsed, summary, cx))
            .overflow_hidden()
            .when(collapsed, |d| {
                d.tooltip_below(if self.query.is_empty() {
                    t!("filter.placeholder").into_owned()
                } else {
                    self.query.clone()
                })
            })
            .when(summary, |d| d.tooltip_below(self.query.clone()))
            .h(theme::h_ctl())
            .flex()
            .items_center()
            .gap(theme::s_8())
            .text_size(theme::fs_13())
            .when(collapsed, gpui::Styled::justify_center)
            .when(!collapsed, |d| d.pl(theme::s_12()).pr(theme::s_4()))
            .rounded(radius)
            .border_1()
            .when(focused, |d| {
                d.bg(theme::surface()).border_color(theme::signal())
            })
            .when(!focused, |d| {
                d.bg(theme::wash())
                    .border_color(if active { theme::line_strong() } else { theme::line() })
            })
            .relative()
            .when(!focused, |d| {
                d.when(!crate::liquid_glass::enabled(), |d| {
                    d.hover(|s| s.border_color(theme::line_strong()))
                })
            })
            .map(|d| crate::icon_motion::attach(
                d, Icon::Search, theme::scaled_px(16.), if focused { theme::signal() } else if active { theme::text_muted() } else { theme::text_subtle() }, None,
            ))
            // Clip overflowing text so it doesn't draw under the scope chip.
            .when(!collapsed, |d| {
                d.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .when(summary, |d| {
                            d.relative()
                                .truncate()
                                .text_color(theme::text())
                                .child(self.search_summary_measure())
                                .child(SharedString::from(self.query.clone()))
                        })
                        .when(!summary, |d| d.child(self.filter_input.clone())),
                )
            })
            .when(shortcut, |d| {
                d.child(
                    div()
                        .flex_none()
                        .mr(theme::s_2())
                        .px(theme::s_6())
                        .rounded(theme::r_4())
                        .bg(theme::wash_strong())
                        .text_size(theme::fs_11())
                        .text_color(theme::text_muted())
                        .child("Ctrl+F"),
                )
            })
            .when(!self.query.is_empty() && !collapsed, |d| {
                d.child(Self::filter_clear(cx))
            })
            // Scope other than "this folder": show it on the right.
            .when(!collapsed, |d| d.children(self.render_scope_chip(focused, cx)));
        let filter_box = Self::bind_scope_actions(filter_box, cx);
        div()
            .relative()
            .flex_none()
            .w(width)
            .min_w(theme::h_ctl())
            // Under the box and as large, so the two share one outline.
            .when(!focused, |d| {
                d.child(
                    div()
                        .id("search-lens")
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .children(crate::liquid_glass::search_hover(radius)),
                )
            })
            .child(filter_box)
            // Typing collapses the options into a single row of local completions.
            // Not while the box's edit menu is open (right-click on the empty box): the menu is
            // what was asked for.
            .children(panel)
    }

    /// The × in the filter box: clear the text and go back to "this folder".
    fn filter_clear(cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("filter-clear")
            .a11y_button(t!("a11y.clear_filter"))
            .tooltip_below(t!("a11y.clear_filter"))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .size(theme::s_24())
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(theme::R_FULL)
            .cursor_pointer()
            .hover(|s| s.bg(theme::wash_strong()))
            .active(|s| s.bg(theme::signal_wash()))
            .child(
                svg()
                    .path(Icon::Close.path())
                    .size(theme::icon_sm())
                    .text_color(theme::text_muted()),
            )
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                let editing = this
                    .filter_input
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window);
                this.reset_filter(cx);
                if editing {
                    this.focus_filter_input(window, cx);
                } else {
                    window.focus(&this.list_focus, cx);
                }
                cx.notify();
            }))
    }

    // ───────────────────────── Context bar ─────────────────────────

    /// Shorter texts in the pane row (in split view or when the pane is narrow).
    pub(super) fn compact_bar(&self) -> bool {
        self.pane.split || self.bar_width < compact_bar()
    }

    /// With nothing selected, the pane row's end before the view buttons: the folder's item count
    /// (or the search's), then paste and new folder. It gives way to the path bar: the count is
    /// cut off first.
    pub(super) fn render_folder_actions(
        &self,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // A server's share list takes no new items.
        let loaded = self.model.is_some() && !lists_shares(self.current_path());
        let can_paste = loaded && !self.search_mode && self.services.shell.clipboard_has_files();
        div()
            .flex()
            .min_w_0()
            // Squeezed past its buttons (a small window at a large scale): cut off, rather than
            // drawn over the view buttons.
            .overflow_hidden()
            .items_center()
            .gap(theme::s_4())
            .child(
                div()
                    .id("pane-info")
                    .debug_selector(|| "pane-info".to_owned())
                    .when(
                        !self.search_mode && !self.show_loading && self.model.is_some() && self.hidden_count > 0,
                        |d| {
                            let hidden = self.hidden_count;
                            d.tooltip(move |window, cx| {
                                tooltip(t!("info.hidden", count = format_count(hidden)).into_owned())(window, cx)
                            })
                        },
                    )
                    .min_w_0()
                    .truncate()
                    .text_size(theme::fs_12())
                    .text_color(theme::text_subtle())
                    .child(self.info_parts(cx).join(" · ")),
            )
            .children(self.render_compare_chip(cx))

            .when(can_paste, |d| {
                d.child(action_button(
                    "paste",
                    Icon::Paste,
                    t!("ctx.paste"),
                    Tone::Normal,
                    compact,
                    cx.listener(|this, _: &ClickEvent, w, cx| this.paste_files(&PasteFiles, w, cx)),
                ))
            })
            // Regular button, not accent: new folder isn't common enough to be the loudest thing on
            // screen.
            .when(loaded && !self.search_mode, |d| {
                d.child(action_button(
                    "new-folder",
                    Icon::FolderPlus,
                    t!("ctx.new_folder"),
                    Tone::Normal,
                    compact,
                    cx.listener(|this, _: &ClickEvent, w, cx| this.new_folder(&NewFolder, w, cx)),
                ))
            })
            .into_any_element()
    }

    /// View tools: details/icons/columns with the view options flyout, preview pane, split.
    pub(super) fn render_view_controls(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // All layouts remain available in the flyout, even in a narrow single pane.
        let fold = self.pane.split || (self.bar_width > px(0.) && self.bar_width < theme::scaled_px(680.));
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(if fold { theme::s_2() } else { theme::s_4() })
            .when(!fold, |d| {
                d.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(theme::s_2())
                    .p(theme::s_2())
                    .rounded(theme::r_8())
                    // Same segmented style as the search scope strip: a recessed track with the
                    // current view as a raised pill.
                    .bg(theme::segment_track())
                    .when(crate::liquid_glass::enabled(), |d| d.relative().children(crate::liquid_glass::selection(
                        super::viewopts::view_place(self.view_mode),
                        theme::scaled_px(28.), theme::s_2(), theme::s_2(), theme::r_4(),
                    )))
                    .child(segment(
                        "view-details",
                        Icon::ViewList,
                        self.view_mode == ViewMode::Details,
                        t!("ctx.view_details"),
                        cx.listener(|this, _: &ClickEvent, w, cx| {
                            this.view_details(&ViewDetails, w, cx);
                        }),
                    ))
                    .child(segment(
                        "view-icons",
                        Icon::ViewGrid,
                        self.view_mode == ViewMode::Icons,
                        self.icon_size.tooltip(),
                        cx.listener(|this, _: &ClickEvent, _, cx| this.show_icons(cx)),
                    ))
                    .child(segment(
                        "view-pictures",
                        Icon::ViewPictures,
                        self.view_mode == ViewMode::Pictures,
                        t!("ctx.view_pictures"),
                        cx.listener(|this, _: &ClickEvent, w, cx| {
                            this.view_pictures(&ViewPictures, w, cx);
                        }),
                    ))
                    .when(self.columns_on, |d| d.child(segment(
                        "view-columns",
                        Icon::ViewColumns,
                        self.view_mode == ViewMode::Columns,
                        t!("ctx.view_columns"),
                        cx.listener(|this, _: &ClickEvent, w, cx| {
                            this.view_columns(&ViewColumns, w, cx);
                        }),
                    )))
                    .child(self.render_view_options(true, window, cx)),
            )
            })
            .when(fold, |d| {
                d.child(self.render_view_options(false, window, cx))
            })
            .when(self.pane.pair_toggles, |d| d.child(self.render_dual_toggles(cx)))
            // These two change the panes, the buttons before them the list.
            .child(
                div()
                    .debug_selector(|| "pane-buttons-line".to_owned())
                    .flex_none()
                    .w(px(1.))
                    .h(theme::s_16())
                    .mx(if fold { theme::s_2() } else { theme::s_4() })
                    .bg(theme::line_strong()),
            )
            .child(preview_button(self.preview_pane, cx))
            .child(split_button(
                self.pane.split,
                cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(ExplorerEvent::ToggleSplit)),
            ))
    }

    // Keep the fixed commands in place. Only the final slot changes with the selection.
    fn suggested_action(&self) -> Option<SuggestedAction> {
        if self.search_mode || self.selection.is_empty() {
            return None;
        }
        if self.selection.len() > 1 {
            return Some(SuggestedAction::Compress);
        }
        let view = self.view()?;
        let entry = view.get(self.current_cursor()?)?;
        if !self.selection.contains(&entry.name) {
            return None;
        }
        Some(SuggestedAction::single(file_kind(entry), &entry.name))
    }

    fn smart_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        use SuggestedAction as A;
        let action = self.suggested_action()?;
        let (icon, label) = match action {
            A::Tab => (Icon::TabOpen, t!("menu.open_in_new_tab")),
            A::Preview => (Icon::Preview, t!("sel.quick_preview")),
            A::Extract => (Icon::Zip, t!("sel.extract_folder")),
            A::Compress => (Icon::Zip, t!("sel.zip_selection")),
            A::Properties => (Icon::Info, t!("menu.properties")),
        };
        Some(action_button(
            "sel-suggested", icon, label, Tone::Normal, true,
            cx.listener(move |this, _: &ClickEvent, w, cx| {
                if this.suggested_action() != Some(action) {
                    return;
                }
                match action {
                    A::Tab => this.open_in_new_tab(&super::OpenInNewTab, w, cx),
                    A::Preview => this.space_preview(cx),
                    A::Extract => {
                        if let Some((path, false)) = this.current_cursor().and_then(|ix| this.path_at(ix)) {
                            this.extract_archive(path, false, None, cx);
                        }
                    }
                    A::Compress => this.start_compress(&this.menu_targets(), cx),
                    A::Properties => this.show_properties(&super::ShowProperties, w, cx),
                }
            }),
        ).into_any_element())
    }

    pub(super) fn render_selection_actions(&self, cx: &mut Context<Self>) -> AnyElement {
        // Action buttons stay icon-only to leave room for the selection summary.
        let compact = true;
        let count = self.selection.len();
        let bottom = Self::selection_summary_at_bottom(cx);
        // Split view uses a shorter count label to leave room for file actions.
        let mut summary = if self.pane.split {
            t!("sel.count_short", count = format_count(count)).into_owned()
        } else {
            t!("sel.count", count = format_count(count)).into_owned()
        };
        // Split view with both sides on different folders: Copy to/Move to take the room of the
        // regular buttons. Same folder: they'd copy items onto themselves, so they're left out and
        // the regular buttons come back.
        if self.selection_folds() {
            return self.render_folded_selection(count, cx);
        }
        let total = (!bottom).then(|| self.selection_summary_size());
        if let Some(size) = total {
            let _ = write!(summary, " · {}", selection_size_label(size));
        }
        let peer_actions = self.render_peer_actions(cx);
        let crowded = peer_actions.is_some();
        div()
            .debug_selector(|| "selection-actions".to_owned())
            .flex()
            .min_w_0()
            .items_center()
            .gap(theme::s_4())
            .overflow_hidden()
            .when_some(total, |d, size| {
                d.child(
                    div()
                        .id("selection-summary")
                        .tooltip(move |window, cx| tooltip(selection_size_detail(size))(window, cx))
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(theme::s_8())
                        .mr(theme::s_4())
                        .font_weight(theme::FW_STRONG)
                        .child(div().size(theme::s_6()).rounded(theme::R_FULL).bg(theme::signal()))
                        .child(summary),
                )
                .child(vertical_divider())
            })
            .children(peer_actions)
            // Omitted next to Copy to/Move to at half width: Enter, Ctrl+X, Ctrl+C and the context
            // menu still work.
            .when(!crowded, |d| {
                d.child(action_button(
                    "sel-open",
                    Icon::ArrowRight,
                    t!("sel.open"),
                    Tone::Normal,
                    compact,
                    cx.listener(|this, _: &ClickEvent, w, cx| {
                        this.open_selected(&OpenSelected, w, cx);
                    }),
                ))
                .child(action_button(
                    "sel-cut",
                    Icon::Cut,
                    t!("sel.cut"),
                    Tone::Normal,
                    compact,
                    cx.listener(|this, _: &ClickEvent, w, cx| this.cut_files(&CutFiles, w, cx)),
                ))
                .child(action_button(
                    "sel-copy",
                    Icon::Copy,
                    t!("sel.copy"),
                    Tone::Normal,
                    compact,
                    cx.listener(|this, _: &ClickEvent, w, cx| this.copy_files(&CopyFiles, w, cx)),
                ))
            })
            // Omitted next to Copy to/Move to (F2 still works) to leave room for them.
            .when(count == 1 && !crowded, |d| {
                d.child(action_button(
                    "sel-rename",
                    Icon::Rename,
                    t!("sel.rename"),
                    Tone::Normal,
                    compact,
                    cx.listener(|this, _: &ClickEvent, w, cx| {
                        this.rename_file(&RenameFile, w, cx);
                    }),
                ))
            })
            .child(action_button(
                "sel-delete",
                Icon::Trash,
                t!("sel.delete"),
                Tone::Danger,
                compact,
                cx.listener(|this, _: &ClickEvent, w, cx| this.delete_files(&DeleteFiles, w, cx)),
            ))
            .when(!crowded && !self.pane.split && self.paper_width >= theme::scaled_px(800.), |d| {
                d.children(self.smart_button(cx))
            })
            .child(div().flex_1())
            .child(clear_selection_button(
                compact,
                cx.listener(|this, _: &ClickEvent, w, cx| this.escape(&Escape, w, cx)),
            ))
            .into_any_element()
    }

    /// Whether the pane is too narrow for the selection's buttons next to the path bar and the
    /// view buttons (a split pane in a small window, say): they fold into a "⋯" menu.
    pub(crate) fn selection_folds(&self) -> bool {
        let needs = if self.pane.split { 600. } else { 720. };
        self.paper_width < theme::scaled_px(needs)
    }

    /// The selection in a narrow pane: a compact count and size and "⋯", which
    /// opens the selection's context menu under it: open, cut, copy, rename, delete, copy or
    /// move to the other side are all there.
    fn render_folded_selection(&self, count: usize, cx: &mut Context<Self>) -> AnyElement {
        let bottom = Self::selection_summary_at_bottom(cx);
        let count_label = format_count(count);
        div()
            .debug_selector(|| "selection-actions".to_owned())
            .flex()
            .flex_none()
            .items_center()
            .gap(theme::s_2())
            .when(!bottom, |d| {
                let size = self.selection_summary_size();
                let summary = t!("sel.count", count = count_label.clone()).into_owned();
                d.child(
                    div()
                        .id("sel-count")
                        .debug_selector(|| "sel-count".to_owned())
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(theme::s_6())
                        .h(theme::h_ctl_sm())
                        .px(theme::s_6())
                        .font_weight(theme::FW_STRONG)
                        .child(
                            div()
                                .size(theme::s_6())
                                .rounded(theme::R_FULL)
                                .bg(theme::signal()),
                        )
                        .child(format!("{count_label} · {}", selection_size_label(size)))
                        .tooltip(move |window, cx| {
                            tooltip(format!("{summary} · {}", selection_size_detail(size)))(window, cx)
                        }),
                )
            })
            .child(
                div()
                    .id("sel-more")
                    .debug_selector(|| "sel-more".to_owned())
                    .a11y_button(t!("sel.more"))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(theme::h_ctl_sm())
                    .rounded(theme::r_8())
                    .cursor_pointer()
                    .map(|d| crate::liquid_glass::hover(d, theme::r_8()))
                    .map(|d| crate::icon_motion::attach(
                        d, Icon::More, theme::icon(), theme::text_muted(), None,
                    ))
                    .tooltip_below(t!("sel.more").to_string())
                    // Opens on press, like the other menus.
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            this.open_context_menu(event.position, window, cx);
                        }),
                    ),
            )
            .into_any_element()
    }

    /// The other pane's folder, when copying or moving there makes sense: split view with the other
    /// side somewhere else. Both sides on the same folder would copy items onto themselves.
    fn peer_target(&self) -> Option<&Path> {
        let peer = self.pane.peer.as_deref()?;
        (self.current_path() != Some(peer)).then_some(peer)
    }

    /// Split view: "Copy to/Move to the other side", naming the destination. In a narrow pane
    /// they show only their icons (the tooltip still names the destination), since a label cut
    /// down to "…" says nothing.
    fn render_peer_actions(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let peer = self.peer_target()?.to_path_buf();
        let labels = self.paper_width >= peer_labels_min();
        let name = peer.file_name().map_or_else(
            || peer.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        Some(
            div()
                .flex()
                .min_w_0()
                .items_center()
                .gap(theme::s_4())
                .child(peer_button(
                    "sel-copy-peer",
                    Icon::Copy,
                    t!("sel.copy_to", name = name),
                    "Alt+C",
                    labels,
                    cx.listener(|this, _: &ClickEvent, _, cx| this.transfer_to_peer(false, cx)),
                ))
                .child(peer_button(
                    "sel-move-peer",
                    Icon::Cut,
                    t!("sel.move_to", name = name),
                    "Alt+M",
                    labels,
                    cx.listener(|this, _: &ClickEvent, _, cx| this.transfer_to_peer(true, cx)),
                ))
                .child(vertical_divider()),
        )
    }

    /// Where a drop on item `ix` goes, and whether the item itself is that target (drawn as
    /// one). A folder takes drops itself. A file inside a folder expanded in the list passes them
    /// to that folder, which is where it sits (#260): dropped on the folder's own file, a file
    /// stays put instead of moving up a level. Other files take none (the list's folder does).
    pub(super) fn drop_dir(&self, ix: usize) -> Option<(PathBuf, bool)> {
        if self.search_mode {
            return None;
        }
        let model = self.model.as_ref()?;
        let entry = self.view()?.get(ix)?.clone();
        if entry.is_dir_like() {
            return Some((model.path.join(&*entry.name), true));
        }
        arke_core::tree::parent(&entry.name).map(|parent| (model.path.join(parent), false))
    }

    /// Total size of the selection (folders excluded). Skipped when too many are selected.
    pub(crate) fn selected_size(&self) -> Option<u64> {
        if self.selection.is_empty() || self.selection.len() > SIZE_SUM_MAX {
            return None;
        }
        // The list on screen, so items in expanded tree folders count too.
        let view = self.view()?;
        let mut total = 0u64;
        let mut any_file = false;
        for entry in view.iter().filter(|e| self.selection.contains(&e.name)) {
            if !entry.is_dir_like() {
                total += entry.size;
                any_file = true;
            } else if let super::sizes::FolderSize::Known { bytes, .. } =
                self.folder_size(&entry.name)
            {
                // Include folders whose size is known.
                total += bytes;
                any_file = true;
            }
        }
        any_file.then_some(total)
    }

    fn selection_summary_at_bottom(cx: &App) -> bool {
        cx.try_global::<GlobalSettings>()
            .is_some_and(|global| global.0.read(cx).settings.selection_bottom_right)
    }

    pub(crate) fn selection_summary_size(&self) -> FolderSize {
        let Some(entries) = self.view() else { return FolderSize::Unknown };
        let count = self.selection.len();
        // The cursor can diverge after Ctrl+click or sorting. Only trust a matching row.
        let candidates = self.cursor
            .filter(|_| count == 1)
            .and_then(|ix| entries.get(ix))
            .filter(|entry| self.selection.contains(&entry.name))
            .map(std::slice::from_ref)
            .unwrap_or(entries.as_slice());
        let mut bytes = 0u64;
        let mut fresh = true;
        let mut matched = 0;
        for entry in candidates.iter().filter(|e| self.selection.contains(&e.name)) {
            let size = if entry.is_dir_like() {
                match self.folder_size(&entry.name) {
                    FolderSize::Known { bytes, fresh: current } => {
                        fresh &= current;
                        bytes
                    }
                    pending => return pending,
                }
            } else {
                entry.size
            };
            bytes = bytes.saturating_add(size);
            matched += 1;
            if matched == count {
                return FolderSize::Known { bytes, fresh };
            }
        }
        FolderSize::Unknown
    }

    fn selection_footer(&self) -> Option<AnyElement> {
        if self.selection.is_empty() || (self.pane.split && !self.pane.active) {
            return None;
        }
        let label = t!("sel.count", count = format_count(self.selection.len())).into_owned();
        let size = self.selection_summary_size();
        let badge = div()
            .flex()
            .items_center()
            .gap(theme::s_8())
            .px(theme::s_16())
            .h_full()
            .id("selection-footer")
            .tooltip(move |window, cx| tooltip(selection_size_detail(size))(window, cx))
            .map(theme::footer_corners)
            .bg(theme::frame_solid())
            .text_size(theme::fs_13())
            .font_weight(theme::FW_STRONG)
            .whitespace_nowrap()
            .child(label)
            .child(div().text_color(theme::text_muted()).child(selection_size_label(size)));
        Some(crate::motion::appear(
            badge,
            "selection-footer-enter",
            0.,
            crate::motion::bottom_notice_rise(),
        ))
    }

    /// Info on the left of the context bar (replaces the old status bar).
    pub(crate) fn info_parts(&self, cx: &App) -> Vec<String> {
        let mut parts: Vec<String> = Vec::new();
        if self.search_global {
            return self.computer_info(cx);
        }
        if self.search_mode {
            if let Some(r) = &self.search_results {
                let mut s = tn!("info.matched", r.matched as usize).into_owned();
                if r.matched as usize > MAX_HITS {
                    s.push_str(&t!("info.showing_first", count = format_count(MAX_HITS)));
                }
                parts.push(s);
                let scanned = if r.contents {
                    tn!("info.content_read", r.read as usize).into_owned()
                } else {
                    t!("info.scanned", count = format_count(r.scanned as usize)).into_owned()
                };
                parts.push(if r.searching {
                    t!("info.searching", scanned = scanned).into_owned()
                } else {
                    scanned
                });
                if r.truncated {
                    parts.push(t!("info.truncated").into_owned());
                }
                if r.errors > 0 {
                    parts.push(tn!("info.unreadable", r.errors as usize).into_owned());
                }
            }
            return parts;
        }
        // Once the list says "Loading", the old folder's counts would read as the new one's.
        if let Some(model) = self.model.as_ref().filter(|_| !self.show_loading) {
            let total = format_count(model.entries.len());
            parts.push(if self.is_filtering() {
                let shown = self.view().map_or(0, |v| v.len());
                t!("info.filtered", shown = format_count(shown), total = total).into_owned()
            } else {
                tn!("info.items", model.entries.len()).into_owned()
            });
            if self.is_filtering() {
                parts.extend(self.content_info());
            }
            // Cached contents of a network folder: fresh data still loading or server unreachable.
            if self.showing_cached {
                parts.push(if self.error.is_some() {
                    t!("info.cached_offline").into_owned()
                } else {
                    t!("info.cached_refreshing").into_owned()
                });
            }
        }
        if self.pending.is_some() {
            parts.push(t!("info.loading").into_owned());
        }
        parts
    }

    // ───────────────────────── List ─────────────────────────

    /// Screen reader name of an item: name, type, size and date modified.
    pub(super) fn item_a11y_label(&self, entry: &Entry) -> String {
        use super::sizes::FolderSize;
        let size = if entry.is_dir_like() {
            match self.folder_size(&entry.name) {
                FolderSize::Known { bytes, .. } => format_size(bytes),
                FolderSize::Computing | FolderSize::Unknown => String::new(),
            }
        } else {
            format_size(entry.size)
        };
        let modified = entry
            .modified
            .map_or_default(|t| self.services.shell.format_time(t));
        // Nested tree rows are named by relative path; read the file name.
        let name = arke_core::tree::leaf(&entry.name);
        crate::a11y::item_label(
            name,
            &[&arke_core::format::type_label(entry), &size, &modified],
        )
    }

    /// Screen reader name of the file list: the folder shown, or the search.
    fn list_a11y_label(&self) -> String {
        if self.search_mode {
            return t!("filter.search_placeholder").into_owned();
        }
        self.display_path().map_or_default(|p| {
            p.file_name().map_or_else(
                || p.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            )
        })
    }

    fn row_shell(
        &self,
        ix: usize,
        is_selected: bool,
        is_cursor: bool,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let drop_dir = self.drop_dir(ix);
        let height = self.row_height();
        // Details rows end with their last column, like the header above (the list is blank past
        // it); the column view's rows span the list.
        let width = self.cols.map(|c| c.row);
        Self::item_shell(ix, is_selected, is_cursor, focused, drop_dir, cx)
            .relative()
            .map(|d| match width {
                Some(w) => d.w(w).flex_none(),
                None => d.w_full(),
            })
            .h(height)
            .flex()
            .items_center()
            .pl(layout::row_pad_l())
            .pr(layout::row_pad_r())
            .gap(layout::col_gap())
    }

    /// Shared by rows and tiles: selection background, cursor ring, mouse events.
    pub(super) fn item_shell(
        ix: usize,
        is_selected: bool,
        is_cursor: bool,
        focused: bool,
        drop_dir: Option<(PathBuf, bool)>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let source = cx.entity().downgrade();
        let target = cx.entity();
        div()
            .id(ix)
            // Drag: the selected items (or just this one)
            .on_drag(
                DraggedFiles::from_list(source, ix),
                |dragged, grab, _, cx| {
                    let preview = DragPreview::start(dragged, grab, cx);
                    cx.new(|_| preview)
                },
            )
            // Click without drag: in a multi-selection, select only this item.
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if this.on_row_click(ix, event, cx) {
                    return;
                }
                this.on_row_released(ix, event, window, cx);
                if this.click_select == Some(ix) && event.click_count() == 1 {
                    this.click_select = None;
                    if let Some(view) = this.view() {
                        this.selection.select_only(&view, ix);
                        cx.notify();
                    }
                }
            }))
            // Drop: folders, and files inside an expanded folder (into that folder).
            .when_some(drop_dir, move |d, (dir, own)| {
                let external = dir.clone();
                let check = dir.clone();
                d.can_drop(move |value, _, cx| super::accepts_drop(value, &check, cx))
                    .when(own, |d| {
                        d.drag_over::<DraggedFiles>(|s, _, _, _| {
                            s.bg(theme::signal_wash()).border_color(theme::signal_line())
                        })
                        .drag_over::<ExternalPaths>(|s, _, _, _| {
                            s.bg(theme::signal_wash()).border_color(theme::signal_line())
                        })
                    })
                    .on_drag_move({
                    let dir = dir.clone();
                    move |e: &gpui::DragMoveEvent<DraggedFiles>, _, cx| {
                        super::report_drop_target(&dir, e, cx);
                    }
                })
                .on_drop(move |dragged: &DraggedFiles, window, cx| {
                    drop_into(dragged, dir.clone(), window, cx);
                })
                .on_drop(move |paths: &ExternalPaths, window, cx| {
                    drop_external_into(paths, external.clone(), &target, window, cx);
                })
            })
            .rounded(theme::r_8())
            .border_1()
            .border_color(if is_cursor && focused {
                theme::signal_line()
            } else {
                theme::clear()
            })
            .when(is_selected, |d| d.bg(theme::list_selection(focused)))
            .when(!is_selected, |d| d.hover(|s| s.bg(theme::wash())))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.on_row_mouse_down(ix, event, window, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    this.on_row_middle_down(ix, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.on_row_right_down(ix, event, window, cx);
                }),
            )
            // The first moves of a right drag, before the window-wide listener exists.
            .on_mouse_move(cx.listener(move |this, event: &gpui::MouseMoveEvent, window, cx| {
                if this.right_press.is_some() {
                    this.right_press_moved(event, window, cx);
                }
            }))
            // Released on the item before the window-wide listener exists (a quick tap).
            .on_mouse_up(
                MouseButton::Right,
                cx.listener(move |this, event: &gpui::MouseUpEvent, window, cx| {
                    if !cx.has_global::<super::RightDrag>() {
                        this.right_press_released(event.position, window, cx);
                    }
                }),
            )
    }

    /// The name and badges in a Details row's Name column. The compare badge and the cloud glyph
    /// (OneDrive online-only, syncing) are part of this column so they don't push the later
    /// columns out of line. `cloud`: whether the folder is in a sync root, and the item's state.
    fn name_column(
        &self,
        ix: usize,
        entry: &Entry,
        rename_input: Option<(Entity<TextInput>, Option<NameError>)>,
        (in_cloud, sync): (bool, Option<arke_core::entry::CloudSync>),
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let press: NamePress =
            Box::new(cx.listener(move |this, _: &gpui::MouseDownEvent, _, _| {
                this.on_name_pressed(ix);
            }));
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(theme::s_12())
            .child(name_cell(
                entry,
                rename_input,
                self.show_extensions,
                true,
                Some(press),
            ))
            .children(super::compare::compare_badge(
                self.compare_mark(&entry.name),
            ))
            .children(cloud_badge(ix, entry, in_cloud, sync))
    }

    /// A row's Name column: checkbox, tree lead, icon and name, as wide as the header's Name
    /// (filling the row in the column view).
    fn name_block(&self) -> gpui::Div {
        div()
            .flex()
            .items_center()
            .gap(layout::col_gap())
            .map(|d| match self.cols {
                Some(c) => d.w(c.name).flex_none(),
                None => d.flex_1().min_w_0(),
            })
    }

    /// `tips`: which of the rows get a tooltip with their whole name (column view names cut off).
    pub(super) fn render_rows(
        &mut self,
        range: Range<usize>,
        focused: bool,
        tips: &[bool],
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let started = Instant::now();
        let Some(entries) = self.view() else {
            return Vec::new();
        };
        let shell = Arc::clone(&self.services.shell);
        let cursor = self.cursor;
        let in_cloud = self.current_path().is_some_and(|p| self.in_cloud(p));
        let sync = self.cloud.snapshot();
        let shares = lists_shares(self.current_path());
        // Skip the cursor ring when the only selected item is the cursor, to avoid doubling the
        // selection background.
        let single = self.selection.len() <= 1;
        let visible = names_in(&entries, range.clone());
        let cut = self.cut_flags(&visible, cx);
        let images = self.media_for(&entries, range.clone(), false, cx);
        let tags = self.tag_marks(cx);
        let renaming = self
            .renaming
            .as_ref()
            .map(|r| (Arc::clone(&r.name), (r.input.clone(), r.problem)));
        let columns = self.columns_active();
        let rows = range
            .filter_map(|ix| entries.get(ix).map(|entry| (ix, entry)))
            .enumerate()
            .map(|(k, (ix, entry))| {
                let image = images.get(k).cloned().flatten();
                let is_cut = cut.get(k).copied().unwrap_or(false);
                let rename_input = renaming
                    .as_ref()
                    .filter(|(name, _)| *name == entry.name)
                    .map(|(_, rename)| rename.clone());
                let is_selected = self.selection.contains(&entry.name);
                let is_cursor = cursor == Some(ix) && !(single && is_selected);
                let check = self
                    .show_checkboxes
                    .then(|| self.item_checkbox(ix, is_selected, cx));
                self.row_shell(ix, is_selected, is_cursor, focused, cx)
                    .when(tips.get(k).copied().unwrap_or(false), |d| {
                        d.tooltip(tooltip(SharedString::from(&*entry.name)))
                    })
                    .a11y_item(ix, is_selected, cursor == Some(ix), || {
                        self.item_a11y_label(entry)
                    })
                    .map(|row| self.tree_a11y(ix, entry, row))
                    .group(Self::check_group(ix))
                    .text_color(if entry.is_hidden() {
                        theme::text_subtle()
                    } else {
                        theme::text()
                    })
                    // Cut items pending paste are drawn semi-transparent, like Explorer.
                    .when(is_cut, |d| d.opacity(0.5))
                    .child(
                        self.name_block()
                            .children(check)
                            .child(self.tree_lead(
                                ix,
                                entry,
                                listed_visual(shares, entry, image, theme::icon(), theme::icon()),
                                cx,
                            ))
                            .children(tags.as_ref().and_then(|t| t.render(entry, false)))
                            .child(self.name_column(
                                ix,
                                entry,
                                rename_input,
                                (in_cloud, sync.get(&entry.name).copied()),
                                cx,
                            )),
                    )
                    .when(columns, |d| d.children(Self::column_row_tail(entry)))
                    .when(!columns, |d| {
                        d.children(self.detail_cells(entry, shell.as_ref()))
                    })
                    .into_any_element()
            })
            .collect();
        if let Some(bench) = self.bench.as_mut() {
            bench.record_rows(started.elapsed());
        }
        rows
    }

    /// Thumbnails or system icons for visible items (once loaded), and hand the visible range plus
    /// one page in the direction of travel to the media cache.
    pub(crate) fn media_for(
        &mut self,
        entries: &Arc<Vec<Entry>>,
        range: Range<usize>,
        thumbnails: bool,
        cx: &mut Context<Self>,
    ) -> Vec<Option<Arc<RenderImage>>> {
        self.folder_sizes_shown(entries, range.clone(), cx);
        if self.grid_first != range.start {
            self.grid_backwards = range.start < self.grid_first;
            self.grid_first = range.start;
        }
        let Some(dir) = self.current_path() else {
            return Vec::new();
        };
        let allowed = self.media_ok(dir, cx);
        let thumb_px = (thumbnails && self.show_thumbnails).then(|| self.thumbnail_px());
        let wall = thumb_px.filter(|_| self.gallery_active()).map(|_| self.wall_px());
        let media = self.media.read(cx);
        if let Some(page) = &media.page
            && page.entries.as_ptr() == Arc::as_ptr(entries)
            && page.range == range
            && page.px == thumb_px
            && page.wall == wall
            && page.backwards == self.grid_backwards
            && page.allowed == allowed
            && page.dir == dir
        {
            return media.page_images(page);
        }
        let dir = dir.to_owned();
        let key = |ix: usize| {
            entries.get(ix).and_then(|e| {
                if allowed {
                    MediaKey::folder_preview(&dir, e, thumb_px)
                        .or_else(|| {
                            let key = MediaKey::sized(&dir, e, thumb_px)?;
                            Some(match wall.filter(|_| arke_core::filetype::can_thumbnail(e)) {
                                Some(width) => key.on_wall(width),
                                None => key,
                            })
                        })
                } else {
                    MediaKey::type_icon(e)
                }
            })
        };
        // Keep only a slot per visible entry. The request owns each path once,
        // including when gaps in the list have no thumbnail or system icon.
        let mut wanted = Vec::with_capacity(range.len() * 2);
        let slots: Vec<_> = range.clone().map(|ix| {
            key(ix).map(|item| {
                let slot = wanted.len();
                wanted.push(item);
                slot
            })
        }).collect();
        // Already visited rows stay in the decoded cache. Only build keys
        // for the next page in the direction of travel, nearest rows first.
        let visible = wanted.len();
        if range.start > 0 && (self.grid_backwards || range.end >= entries.len()) {
            let start = range.start.saturating_sub(range.len());
            wanted.extend((start..range.start).rev().filter_map(key));
        } else {
            let end = (range.end + range.len()).min(entries.len());
            wanted.extend((range.end..end).filter_map(key));
        }
        let page = MediaPage {
            entries: Arc::downgrade(entries),
            dir,
            range,
            px: thumb_px,
            wall,
            allowed,
            backwards: self.grid_backwards,
            slots,
        };
        self.media.update(cx, |media, cx| {
            media.want_visible(wanted, visible, cx);
            let images = media.page_images(&page);
            media.page = Some(page);
            images
        })
    }

    /// Grid view: each uniform_list item is one row of tiles.
    fn render_grid_rows(
        &mut self,
        rows: Range<usize>,
        focused: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let len = self.view().map_or(0, |v| v.len());
        let cols = self.grid_cols.max(1);
        let rows: Vec<Range<usize>> = rows
            .map(|r| (r * cols).min(len)..((r + 1) * cols).min(len))
            .collect();
        self.render_tile_rows(rows, focused, window, cx)
    }

    /// A tile's name (two lines at most), or its rename box.
    fn tile_label(
        &self,
        ix: usize,
        entry: &Entry,
        rename_input: Option<(Entity<TextInput>, Option<NameError>)>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match rename_input {
            Some(rename) => name_cell(entry, Some(rename), true, false, None),
            None => div()
                .debug_selector({
                    let name = Arc::clone(&entry.name);
                    move || format!("name:{name}")
                })
                .w_full()
                .text_size(theme::fs_12())
                // Too long for two lines: cut in the middle, so names that start alike tell apart.
                .child(crate::fit_name::file(shown_name(entry, self.show_extensions)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &gpui::MouseDownEvent, _, _| {
                        this.on_name_pressed(ix);
                    }),
                )
                .into_any_element(),
        }
    }

    // One clock and one animation request per grid, including search and grouped
    // views. Fade the existing tile instead of painting a second icon under it.
    pub(super) fn grid_reveal<'a>(
        &'a self,
        window: &'a mut Window,
    ) -> impl FnMut(Option<&Arc<RenderImage>>, &App) -> Option<f32> + 'a {
        let now = Instant::now();
        let mut requested = false;
        move |image, cx| {
            let alpha = self.media.read(cx).reveal_opacity(image?, now)?;
            if !requested {
                window.request_animation_frame();
                requested = true;
            }
            Some(alpha)
        }
    }

    /// Each row covers a contiguous range of tiles, including partial group rows.
    pub(super) fn render_tile_rows(
        &mut self,
        rows: Vec<Range<usize>>,
        focused: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(entries) = self.view() else {
            return Vec::new();
        };
        let start = rows.first().map_or(0, |r| r.start).min(entries.len());
        let end = rows
            .last()
            .map_or(0, |r| r.end)
            .min(entries.len())
            .max(start);
        let names = names_in(&entries, start..end);
        let cut = self.cut_flags(&names, cx);
        let images = self.media_for(&entries, start..end, true, cx);
        let tags = self.tag_marks(cx);
        let mut reveal = self.grid_reveal(window);
        let cursor = self.cursor;
        let shares = lists_shares(self.current_path());
        let single = self.selection.len() <= 1;
        let renaming = self
            .renaming
            .as_ref()
            .map(|r| (Arc::clone(&r.name), (r.input.clone(), r.problem)));
        let tile = self.tile();
        rows.into_iter()
            .map(|row| {
                let tiles: Vec<AnyElement> = (row.start..row.end.min(entries.len()))
                    .map(|ix| {
                        let entry = &entries[ix];
                        let k = ix - start;
                        let is_selected = self.selection.contains(&entry.name);
                        let is_cursor = cursor == Some(ix) && !(single && is_selected);
                        let rename_input = renaming
                            .as_ref()
                            .filter(|(name, _)| *name == entry.name)
                            .map(|(_, rename)| rename.clone());
                        let image = images.get(k).cloned().flatten();
                        let opacity = reveal(image.as_ref(), cx);

                        let label = self.tile_label(ix, entry, rename_input, cx);
                        // Folder compare badge in the tile's top-right
                        let badge = super::compare::compare_badge(self.compare_mark(&entry.name))
                            .map(|badge| {
                                div()
                                    .absolute()
                                    .top(theme::s_4())
                                    .right(theme::s_4())
                                    .child(badge)
                            });
                        // Checkbox in the tile's top-left
                        let check = self.show_checkboxes.then(|| {
                            div()
                                .absolute()
                                .top(theme::s_6())
                                .left(theme::s_6())
                                .child(self.item_checkbox(ix, is_selected, cx))
                        });
                        Self::item_shell(ix, is_selected, is_cursor, focused, self.drop_dir(ix), cx)
                            .a11y_item(ix, is_selected, cursor == Some(ix), || {
                                self.item_a11y_label(entry)
                            })
                            .relative()
                            .group(Self::check_group(ix))
                            .children(check)
                            .children(badge)
                            .children(tags.as_ref().and_then(|t| t.render(entry, true)))
                            .h(tile.h)
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .items_center()
                            .pt(theme::s_4())
                            .px(theme::s_4())
                            .gap(theme::s_4())
                            .when(entry.is_hidden(), |d| d.text_color(theme::text_subtle()))
                            .when(cut.get(k).copied().unwrap_or(false), |d| d.opacity(0.5))
                            .child(
                                div()
                                    .size(tile.image)
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .when_some(opacity, |d, alpha| d.opacity(alpha))
                                    .child(listed_visual(
                                        shares, entry, image, tile.image, tile.icon,
                                    )),
                            )
                            .child(label)
                            .into_any_element()
                    })
                    .collect();
                let empty_slots = self.grid_cols.saturating_sub(tiles.len());
                div()
                    .w_full()
                    .flex()
                    .px(theme::s_8())
                    .children(tiles)
                    // The same padding and border as a tile, or the row's tiles come out wider.
                    .children((0..empty_slots).map(|_| {
                        div()
                            .flex_1()
                            .min_w_0()
                            .px(theme::s_4())
                            .border_1()
                            .border_color(theme::clear())
                    }))
                    .into_any_element()
            })
            .collect()
    }

    fn grid_list(&mut self, len: usize, focused: bool, cx: &mut Context<Self>) -> AnyElement {
        // Pane width (preview already excluded) minus the paper margin and both grid gutters.
        let avail = self.pane_width - theme::s_8() - theme::s_16();
        let tile = self.tile();
        self.grid_cols = ((avail / tile.w).floor() as usize).max(1);
        if std::mem::take(&mut self.recenter_grid)
            && let Some(ix) = self.cursor
        {
            self.scroll_to_index(ix, gpui::ScrollStrategy::Center);
        }
        // Grouped grid counts in cells (a header is one cell, a tile row several), see
        // explorer_groups.rs.
        let grouped = self.grid_groups().is_some();
        let (count, item_h) = self.grid_groups().map_or_else(
            || (len.div_ceil(self.grid_cols), tile.h),
            |g| (g.slots.len(), tile.h / super::groups::TILE_SLOTS as f32),
        );
        // A blank row of tiles would be a big hole. The small margin below is no taller than the
        // blank top of a tile, so no tile is missing while its row comes in.
        let tail = if grouped { tail_items(count, item_h, &self.scroll) } else { 0 };
        let list = uniform_list(
            "grid",
            count + tail,
            cx.processor(
                move |this, range: Range<usize>, window, cx| match this.grid_groups() {
                    Some(groups) => this.render_grouped_grid(&groups, range, focused, window, cx),
                    None => this.render_grid_rows(range, focused, window, cx),
                },
            ),
        )
        .track_scroll(&self.scroll)
        // A sideways swipe is back or forward (#70), not a scroll down the list.
        .map(sideways_is_not_down)
        .pt(theme::s_4())
        .when(!grouped, |list| list.pb(theme::s_12()))
        .flex_1();
        self.with_scrollbar(list, &self.scroll)
    }

    /// Details list (also the last column of the column view); when grouped, headers and items are
    /// laid out together.
    fn details_list(&mut self, len: usize, focused: bool, cx: &mut Context<Self>) -> AnyElement {
        let count = self.display_len(len);
        let list = uniform_list(
            "files",
            count + tail_items(count, self.row_height(), &self.scroll),
            cx.processor(
                move |this, range: Range<usize>, window, cx| {
                    if let Some(groups) = this.groups() {
                        return this.render_grouped_rows(&groups, range, focused, cx);
                    }
                    let tips = this.column_name_tips(range.clone(), window);
                    this.render_rows(range, focused, &tips, cx)
                },
            ),
        )
        .track_scroll(&self.scroll)
        // A sideways swipe is back or forward (#70), not a scroll down the list.
        .map(sideways_is_not_down)
        .pl(theme::s_8())
        .pr(theme::s_8() + layout::list_gutter())
        .flex_1();
        self.with_scrollbars(list, &self.scroll)
    }

    /// [`Self::with_scrollbar`] for Details rows and search results: columns wider than the pane
    /// scroll sideways (the header along), like Explorer, with a scrollbar along the bottom. The
    /// list's right padding keeps [`layout::list_gutter()`] blank after the last column even then.
    fn with_scrollbars(
        &self,
        list: gpui::UniformList,
        handle: &gpui::UniformListScrollHandle,
    ) -> AnyElement {
        if self.cols.is_none() {
            return self.with_scrollbar(list, handle);
        }
        let list =
            list.with_horizontal_sizing_behavior(gpui::ListHorizontalSizingBehavior::Unconstrained);
        let base = handle.0.borrow().base_handle.clone();
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .child(self.with_scrollbar(list, handle))
            .child(crate::scrollbar::hscrollbar(
                base,
                Rc::clone(&self.hscrollbar_drag),
            ))
            .into_any_element()
    }

    /// List with an overlay scrollbar (drawn only when content exceeds one page).
    pub(super) fn with_scrollbar(
        &self,
        list: gpui::UniformList,
        handle: &gpui::UniformListScrollHandle,
    ) -> AnyElement {
        let base = handle.0.borrow().base_handle.clone();
        let wheel = if self.search_mode {
            &self.search_wheel_scroll
        } else {
            &self.wheel_scroll
        };
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .child(wheel.attach(list, base.clone()))
            .child(crate::scrollbar::scrollbar(
                base,
                Rc::clone(&self.scrollbar_drag),
            ))
            .into_any_element()
    }

    /// Empty state: large icon, one sentence, and what to do next. No match: also offers buttons to
    /// widen the scope (subfolders, this PC).
    pub(super) fn no_match_state(
        &self,
        title: String,
        hint: Option<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let icon = svg()
            .path(Icon::Search.path())
            .size(theme::s_32())
            .text_color(theme::text_subtle())
            .into_any_element();
        let widen = if self.query.trim().is_empty() {
            None
        } else {
            self.widen_buttons(cx)
        };
        Self::empty_state_with(icon, title, hint, widen)
    }

    pub(crate) fn empty_state(icon: AnyElement, title: String, hint: Option<String>) -> AnyElement {
        Self::empty_state_with(icon, title, hint, None)
    }

    fn empty_state_with(
        icon: AnyElement,
        title: String,
        hint: Option<String>,
        extra: Option<AnyElement>,
    ) -> AnyElement {
        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(theme::s_8())
            .px(theme::s_16())
            .child(
                div()
                    .size(theme::scaled_px(48.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(theme::r_12())
                    .bg(theme::wash())
                    .child(icon),
            )
            .child(
                div()
                    .text_size(theme::fs_15())
                    .text_color(theme::text())
                    .font_weight(theme::FW_STRONG)
                    .text_center()
                    .child(title),
            )
            .children(hint.map(|h| {
                div()
                    .max_w(theme::scaled_px(320.))
                    .text_size(theme::fs_13())
                    .text_color(theme::text_muted())
                    .text_center()
                    .child(h)
            }))
            .children(extra)
            .with_animation("empty-state-enter", crate::motion::fast(), |el, t| {
                crate::motion::slide_in(el, t, 0., crate::motion::NUDGE)
            })
            .into_any_element()
    }

    /// Location that failed to open: say where and why, with retry, go up and edit path.
    fn render_failed(&self, failed: &super::FailedNav, cx: &mut Context<Self>) -> AnyElement {
        let name = failed.path.file_name().map_or_else(
            || failed.path.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        let has_parent = arke_core::path::parent(&failed.path).is_some();
        let login = matches!(self.error_action, Some(ErrorAction::Login(_)));
        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(theme::s_8())
            .px(theme::s_32())
            .child(
                // The same tile as an empty folder's, in the error color.
                div()
                    .size(theme::scaled_px(48.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(theme::r_12())
                    .bg(theme::danger_surface())
                    .child(
                        svg()
                            .path(Icon::Close.path())
                            .size(theme::s_24())
                            .text_color(theme::danger()),
                    ),
            )
            .child(
                div()
                    .text_size(theme::fs_15())
                    .font_weight(theme::FW_STRONG)
                    .text_center()
                    .child(t!("list.failed_title", name = name).into_owned()),
            )
            .child(
                div()
                    .text_color(theme::text_muted())
                    .text_center()
                    .child(failed.reason.clone()),
            )
            .child(
                div()
                    .max_w_full()
                    .text_size(theme::fs_12())
                    .text_color(theme::text_subtle())
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis_start()
                    .child(failed.path.display().to_string()),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .gap(theme::s_8())
                    .mt(theme::s_8())
                    .child(plain_button(
                        "failed-retry",
                        if login {
                            t!("toast.login")
                        } else {
                            t!("toast.retry")
                        },
                        cx.listener(|this, _: &ClickEvent, window, cx| {
                            if this.error_action.is_some() {
                                this.run_error_action(window, cx);
                            } else if let Some(path) = this.failed.as_ref().map(|f| f.path.clone())
                            {
                                this.navigate(path, NavKind::New, cx);
                            }
                        }),
                    ))
                    .when(has_parent, |d| {
                        d.child(plain_button(
                            "failed-up",
                            t!("nav.up"),
                            cx.listener(|this, _: &ClickEvent, w, cx| this.go_up(&GoUp, w, cx)),
                        ))
                    })
                    .child(plain_button(
                        "failed-edit",
                        t!("list.failed_edit"),
                        cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.start_edit_path(window, cx);
                        }),
                    )),
            )
            .into_any_element()
    }

    /// Empty subfolder search: what typing will search.
    fn search_prompt(&self) -> String {
        self.search_in_name().map_or_else(
            || t!("list.search_prompt").into_owned(),
            |name| t!("list.search_in_prompt", name = name).into_owned(),
        )
    }

    fn render_search_rows(
        &mut self,
        range: Range<usize>,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(results) = self.search_results.clone() else {
            return Vec::new();
        };
        let shell = Arc::clone(&self.services.shell);
        let cursor = self.search_cursor;
        // "Search in this folder": locations start at that folder, below the folder shown.
        let base = self.search_in_name().map(PathBuf::from);
        range
            .filter_map(|ix| results.hits.get(ix).map(|hit| (ix, hit)))
            .map(|(ix, hit)| {
                let entry = &hit.entry;
                let parent = Path::new(&*hit.rel)
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty());
                let location = match (&base, parent) {
                    (Some(base), Some(parent)) => base.join(parent).display().to_string(),
                    (Some(base), None) => base.display().to_string(),
                    (None, Some(parent)) => parent.display().to_string(),
                    (None, None) => t!("list.here").into_owned(),
                };
                self.row_shell(ix, cursor == Some(ix), false, focused, cx)
                    .a11y_item(ix, cursor == Some(ix), cursor == Some(ix), || {
                        let modified = entry.modified.map(|t| shell.format_time(t));
                        let content = hit
                            .snippet
                            .as_deref()
                            .map(|line| t!("search.content_match", line = line).into_owned());
                        crate::a11y::item_label(
                            &entry.name,
                            &[
                                content.as_deref().unwrap_or_default(),
                                location.as_str(),
                                modified.as_deref().unwrap_or_default(),
                            ],
                        )
                    })
                    // The Name column, as wide as the header's. A content match shows its line
                    // after the name.
                    .child(
                        self.name_block()
                            .child(entry_visual(entry, None, theme::icon(), theme::icon()))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap(theme::s_12())
                                    .child(
                                        div()
                                            .debug_selector({
                                                let name = Arc::clone(&entry.name);
                                                move || format!("name:{name}")
                                            })
                                            .when(hit.snippet.is_some(), |d| {
                                                d.flex_none().max_w(crate::theme::scaled_px(240.))
                                            })
                                            .min_w_0()
                                            .truncate()
                                            .child(SharedString::from(Arc::clone(&entry.name))),
                                    )
                                    .children(hit.snippet.clone().map(|line| {
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(theme::fs_12())
                                            .text_color(theme::text_muted())
                                            .child(SharedString::from(line))
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .w(theme::col_location())
                            .flex_none()
                            // Keep the end of long paths (the folders nearest the file).
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis_start()
                            .text_size(theme::fs_12())
                            .text_color(theme::text_muted())
                            .font_weight(gpui::FontWeight::NORMAL)
                            .child(location),
                    )
                    .child(
                        div()
                            .w(crate::prefs::modified_width())
                            .flex_none()
                            .text_size(theme::fs_12())
                            .text_color(theme::text_muted())
                            .child(
                                entry
                                    .modified
                                    .map_or_default(|t| shell.format_time(t)),
                            ),
                    )
                    .child(size_cell(entry, super::sizes::FolderSize::Unknown))
                    .into_any_element()
            })
            .collect()
    }

    fn search_grid(&mut self, len: usize, focused: bool, cx: &mut Context<Self>) -> AnyElement {
        let avail = self.pane_width - theme::s_8() - theme::s_16();
        let tile = self.tile();
        self.grid_cols = ((avail / tile.w).floor() as usize).max(1);
        if std::mem::take(&mut self.recenter_grid)
            && let Some(ix) = self.search_cursor
        {
            self.scroll_search_to_index(ix, gpui::ScrollStrategy::Center);
        }
        let list = uniform_list(
            "search-grid",
            len.div_ceil(self.grid_cols),
            cx.processor(move |this, rows: Range<usize>, window, cx| {
                this.render_search_tiles(rows, focused, window, cx)
            }),
        )
        .track_scroll(&self.search_scroll)
        .map(sideways_is_not_down)
        .pt(theme::s_4())
        .flex_1();
        self.with_scrollbar(list, &self.search_scroll)
    }

    fn render_search_tiles(
        &mut self,
        rows: Range<usize>,
        focused: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(results) = self.search_results.clone() else {
            return Vec::new();
        };
        let cols = self.grid_cols.max(1);
        let tile = self.tile();
        let thumb_px = self.show_thumbnails.then(|| self.thumbnail_px());
        let start = rows.start * cols;
        let end = (rows.end * cols).min(results.hits.len());
        // Keep the path built for the local-drive check. The request owns it
        // and tiles use the original slots, just as in the folder grid.
        let mut wanted = Vec::with_capacity(end.saturating_sub(start));
        let slots: Vec<_> = (start..end)
            .map(|ix| {
                let hit = &results.hits[ix];
                let path = results.root.join(&*hit.rel);
                let key = match path.parent() {
                    Some(dir) if self.media_ok(dir, cx) => MediaKey::at(path, &hit.entry, thumb_px),
                    _ => MediaKey::type_icon(&hit.entry),
                }?;
                let slot = wanted.len();
                wanted.push(key);
                Some(slot)
            })
            .collect();
        self.media.update(cx, |media, cx| media.want(wanted, cx));
        let mut reveal = self.grid_reveal(window);

        rows.map(|row| {
            let first = row * cols;
            let last = (first + cols).min(end);
            let tiles: Vec<_> = (first..last)
                .map(|ix| {
                    let hit = &results.hits[ix];
                    let entry = &hit.entry;
                    let selected = self.search_cursor == Some(ix);
                    let image = slots[ix - start].and_then(|i| self.media.read(cx).main_image(i));
                    let opacity = reveal(image.as_ref(), cx);
                    Self::item_shell(ix, selected, false, focused, None, cx)
                        .a11y_item(ix, selected, selected, || {
                            crate::a11y::item_label(&entry.name, &[&hit.rel])
                        })
                        .h(tile.h)
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .items_center()
                        .pt(theme::s_4())
                        .px(theme::s_4())
                        .gap(theme::s_4())
                        .tooltip_below(hit.rel.to_string())
                        .child(
                            div()
                                .debug_selector({
                                    let name = Arc::clone(&entry.name);
                                    move || format!("search-icon:{name}")
                                })
                                .size(tile.image)
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .when_some(opacity, |d, alpha| d.opacity(alpha))
                                .child(listed_visual(false, entry, image, tile.image, tile.icon)),
                        )
                        .child(self.tile_label(ix, entry, None, cx))
                        .into_any_element()
                })
                .collect();
            let empty = cols.saturating_sub(tiles.len());
            div()
                .w_full()
                .flex()
                .px(theme::s_8())
                .children(tiles)
                .children((0..empty).map(|_| div().flex_1().min_w_0()))
                .into_any_element()
        })
        .collect()
    }

    /// List content: rows, tiles, search results, or the empty/loading state.
    #[allow(clippy::too_many_lines, reason = "one match over every list state")]
    fn list_body(&mut self, focused: bool, cx: &mut Context<Self>) -> AnyElement {
        let message = |text: SharedString| {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(theme::text_subtle())
                .child(text)
                .into_any_element()
        };
        if self.search_global
            && let Some(placeholder) = self.computer_placeholder(cx)
        {
            return placeholder;
        }
        if self.search_mode {
            match &self.search_results {
                _ if self.nothing_to_search() => message(self.search_prompt().into()),
                Some(r) if r.hits.is_empty() && !r.searching => {
                    self.no_match_state(t!("list.no_match").into_owned(), None, cx)
                }
                Some(r) if self.grid_active() => self.search_grid(r.hits.len(), focused, cx),
                Some(r) => {
                    let list = uniform_list(
                        "search-results",
                        r.hits.len(),
                        cx.processor(move |this, range: Range<usize>, _window, cx| {
                            this.render_search_rows(range, focused, cx)
                        }),
                    )
                    .track_scroll(&self.search_scroll)
                    // A sideways swipe is back or forward (#70), not a scroll down the list.
                    .map(sideways_is_not_down)
                    .pl(theme::s_8())
                    .pr(theme::s_8() + layout::list_gutter())
                    .flex_1();
                    self.with_scrollbars(list, &self.search_scroll)
                }
                None => message(t!("list.searching").to_string().into()),
            }
        } else {
            let view_len = self.view().map(|v| v.len());
            match &self.model {
                _ if self.show_loading => message(t!("info.loading").to_string().into()),
                Some(_) if view_len == Some(0) && self.content_searching() => {
                    message(t!("list.searching_contents").to_string().into())
                }
                Some(_) if view_len == Some(0) && self.is_filtering() => self.no_match_state(
                    t!("list.no_filter_match").into_owned(),
                    Some(t!("list.no_filter_hint").into_owned()),
                    cx,
                ),
                // A server without (visible) shares takes no new folders.
                Some(model)
                    if view_len == Some(0) && model.complete && lists_shares(Some(&model.path)) =>
                {
                    Self::empty_state(
                        crate::assets::tinted(
                            Icon::NetDrive,
                            crate::theme::scaled_px(40.),
                            theme::text_muted(),
                        ),
                        t!("list.no_shares").into_owned(),
                        None,
                    )
                }
                Some(model) if view_len == Some(0) && model.complete => Self::empty_state_with(
                    kind_icon(FileKind::Folder, crate::theme::scaled_px(40.)),
                    t!("list.empty").into_owned(),
                    None,
                    Some(
                        plain_button(
                            "empty-new-folder",
                            t!("ctx.new_folder"),
                            cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.new_folder(&NewFolder, window, cx);
                            }),
                        )
                        .into_any_element(),
                    ),
                ),
                Some(_) if view_len == Some(0) => message(t!("info.loading").to_string().into()),
                Some(_) if self.view_mode == ViewMode::Icons => {
                    self.grid_list(view_len.unwrap_or(0), focused, cx)
                }
                Some(_) if self.gallery_active() => self.gallery_list(focused, cx),
                Some(_) => {
                    let list = self.details_list(view_len.unwrap_or(0), focused, cx);
                    if self.columns_active() {
                        div()
                            .relative()
                            .flex()
                            .flex_1()
                            .min_h_0()
                            .child(self.render_parent_column(cx))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w_0()
                                    .pt(theme::s_4())
                                    .child(list),
                            )
                            .child(self.render_parent_divider(cx))
                            .into_any_element()
                    } else {
                        list
                    }
                }
                None if self.failed.is_some() => match &self.failed {
                    Some(failed) => self.render_failed(failed, cx),
                    None => message(t!("list.cannot_show").to_string().into()),
                },
                None if self.error.is_some() => message(t!("list.cannot_show").to_string().into()),
                None => message(t!("info.loading").to_string().into()),
            }
        }
    }

    fn render_list(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.list_focus.is_focused(window);
        self.ui_scale = window.scale_factor();
        let body = self.list_body(focused, cx);
        let count = if self.search_mode {
            self.search_results.as_ref().map_or(0, |r| r.hits.len())
        } else {
            self.view().map_or(0, |v| v.len())
        };
        div()
            .id("file-list")
            .a11y_list(|| self.list_a11y_label(), count)
            .key_context("FileList")
            .track_focus(&self.list_focus)
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .pb(theme::s_8())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, window, cx| {
                    window.focus(&this.list_focus, cx);
                    // Double click on empty space goes up (setting, off by default); presses on
                    // items are handled by the row.
                    let up = e.click_count == 2
                        && !this.row_pressed
                        && crate::settings::SettingsStore::global(cx)
                            .read(cx)
                            .settings
                            .double_click_up;
                    if up {
                        this.marquee = None;
                        this.go_up(&GoUp, window, cx);
                        return;
                    }
                    this.on_list_left_down(e, cx);
                }),
            )
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_list_right_down))
            .when_some(self.current_path().map(Path::to_path_buf), |d, here| {
                accept_drops_into(d, here, cx)
            })
            .on_action(cx.listener(Self::open_context_menu_action))
            .on_key_down(cx.listener(Self::on_list_key_down))
            .on_action(cx.listener(Self::select_prev))
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_page_up))
            .on_action(cx.listener(Self::select_page_down))
            .on_action(cx.listener(Self::select_first))
            .on_action(cx.listener(Self::select_last))
            .on_action(cx.listener(Self::extend_prev))
            .on_action(cx.listener(Self::extend_next))
            .on_action(cx.listener(Self::extend_page_up))
            .on_action(cx.listener(Self::extend_page_down))
            .on_action(cx.listener(Self::extend_first))
            .on_action(cx.listener(Self::extend_last))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::toggle_cursor))
            .on_action(cx.listener(Self::escape))
            .on_action(cx.listener(Self::open_selected))
            .on_action(cx.listener(Self::open_in_new_tab))
            .on_action(cx.listener(Self::show_properties))
            .on_action(cx.listener(Self::open_location))
            .on_action(cx.listener(Self::move_left))
            .on_action(cx.listener(Self::move_right))
            .on_action(cx.listener(|this, _: &super::LookZoomIn, window, cx| {
                this.look_zoom_key(Some(1), window, cx);
            }))
            .on_action(cx.listener(|this, _: &super::LookZoomOut, window, cx| {
                this.look_zoom_key(Some(-1), window, cx);
            }))
            .on_action(cx.listener(|this, _: &super::LookZoomReset, window, cx| {
                this.look_zoom_key(None, window, cx);
            }))
            .child(body)
            .children(self.render_marquee(cx))
            .child(Self::render_zoom_capture(cx))
    }

    // ───────────────────────── Toasts ─────────────────────────

    /// Regular toasts close after a while; errors and progress don't.
    fn schedule_notice_dismiss(&mut self, cx: &mut Context<Self>) {
        let Some(notice) = self.notice.clone() else {
            return;
        };
        if self
            .notice_timer
            .as_ref()
            .is_some_and(|(n, _)| *n == notice)
        {
            return;
        }
        let shown = notice.clone();
        let ttl = if self
            .notice_undo
            .as_ref()
            .is_some_and(|(text, _)| *text == notice)
        {
            NOTICE_UNDO_TTL
        } else {
            NOTICE_TTL
        };
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(ttl).await;
            let _ = this.update(cx, |this, cx| {
                if this.notice.as_deref() == Some(shown.as_str()) {
                    this.notice = None;
                    cx.notify();
                }
            });
        });
        self.notice_timer = Some((notice, task));
    }

    /// Running file operation: current item, progress bar, cancel. Also drawn by other views
    /// that run an operation of their own (the Recycle Bin page).
    pub(crate) fn op_toast<V: 'static>(
        progress: &Arc<crate::shell::OpProgress>,
        verb: &'static str,
        cx: &mut Context<V>,
    ) -> AnyElement {
        use std::sync::atomic::Ordering;
        let done = progress.done.load(Ordering::Relaxed);
        let total = progress.work_total.load(Ordering::Relaxed);
        let so_far = progress.work_done.load(Ordering::Relaxed);
        let cancelling = progress.cancel.load(Ordering::Relaxed);
        let op = t!(verb);
        // If the operation center has this job, use its text (percent, speed, time left) and
        // progress so both match.
        let job = crate::op_center::OpCenter::jobs(cx)
            .iter()
            .find(|job| Arc::ptr_eq(&job.progress, progress))
            .map(|job| (job.detail(), job.fraction()));
        if let Some((detail, fraction)) = job.filter(|_| !cancelling) {
            let mut actions: Vec<(std::borrow::Cow<'static, str>, Listener)> = Vec::new();
            if progress.can_pause() {
                let pause = Arc::clone(progress);
                actions.push((
                    progress.pause_label().into(),
                    Box::new(cx.listener(move |_, _: &ClickEvent, _, cx| {
                        pause.toggle_pause();
                        cx.notify();
                    })),
                ));
            }
            let cancel = Arc::clone(progress);
            actions.push((
                t!("toast.cancel"),
                Box::new(cx.listener(move |_, _: &ClickEvent, _, cx| {
                    cancel.request_cancel();
                    cx.notify();
                })),
            ));
            return toast(
                "toast-ops",
                Icon::Copy,
                t!("toast.op_detail", op = op, detail = detail).into_owned(),
                Tone::Normal,
                fraction.map_or(Progress::Indeterminate, Progress::Fraction),
                actions,
            );
        }
        let text = if cancelling {
            t!("toast.op_cancelling", op = op).into_owned()
        } else if done == 0 {
            // Windows is still enumerating the items.
            t!("toast.op_preparing", op = op).into_owned()
        } else {
            t!(
                "toast.op_progress",
                op = op,
                done = arke_core::format::format_count(usize::try_from(done).unwrap_or(usize::MAX))
            )
            .into_owned()
        };
        let bar = if total > 0 && done > 0 {
            Progress::Fraction(so_far.min(total) as f32 / total as f32)
        } else {
            Progress::Indeterminate
        };
        let cancel = Arc::clone(progress);
        toast(
            "toast-ops",
            Icon::Copy,
            text,
            Tone::Normal,
            bar,
            (!cancelling)
                .then(|| {
                    (
                        t!("toast.cancel"),
                        Box::new(cx.listener(move |_, _: &ClickEvent, _, cx| {
                            cancel.request_cancel();
                            cx.notify();
                        })) as Listener,
                    )
                })
                .into_iter()
                .collect(),
        )
    }

    /// Short message with Close, plus Undo when it reports an operation that can still be undone.
    fn notice_toast(&self, notice: &str, cx: &mut Context<Self>) -> AnyElement {
        let mut actions: Vec<(_, Listener)> = Vec::new();
        if let Some((_, id)) = self
            .notice_undo
            .as_ref()
            .filter(|(text, id)| text == notice && super::UndoHistory::has(cx, *id))
        {
            let id = *id;
            actions.push((
                t!("toast.undo"),
                Box::new(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.notice = None;
                    this.undo_op(id, cx);
                })),
            ));
        }
        // Something that was done has a check; the rest just informs.
        let icon = if actions.is_empty() { Icon::Info } else { Icon::Check };
        actions.push((
            t!("toast.close"),
            Box::new(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.notice = None;
                cx.notify();
            })),
        ));
        let body = toast_body(
            "toast-notice",
            icon,
            notice.to_owned(),
            Tone::Normal,
            Progress::None,
            actions,
        );
        let card = div().child(body);
        if self.recycled_notice.as_deref() == Some(notice) && crate::motion::enabled() {
            return card
                .with_animation("toast-notice-appear", crate::motion::fast(), |el, t| {
                    crate::motion::slide_in(el, t, 0., notice_slide(true))
                })
                .into_any_element();
        }
        crate::motion::appear(card, "toast-notice-appear", 0., notice_slide(false))
    }

    fn render_toasts(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let mut toasts: Vec<AnyElement> = Vec::new();
        if let Some(job) = &self.extract_job {
            let p = job.progress;
            let progress = if p.total > 0 {
                Progress::Fraction(p.done.min(p.total) as f32 / p.total as f32)
            } else {
                Progress::Indeterminate
            };
            toasts.push(toast(
                "toast-extract",
                Icon::FolderPlus,
                if job.compress {
                    t!("toast.compressing", name = job.name).into_owned()
                } else {
                    t!("toast.extracting", name = job.name).into_owned()
                },
                Tone::Normal,
                progress,
                vec![(
                    t!("toast.cancel"),
                    Box::new(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.cancel_extract();
                        cx.notify();
                    })),
                )],
            ));
        }
        if let Some((progress, verb)) = self.op_progress.as_ref().filter(|_| self.ops_running > 0) {
            toasts.push(Self::op_toast(progress, verb, cx));
        } else if self.ops_running > 0 {
            toasts.push(toast(
                "toast-ops",
                Icon::Copy,
                t!("toast.ops_running").into_owned(),
                Tone::Normal,
                Progress::Indeterminate,
                Vec::new(),
            ));
        } else if let Some(notice) = &self.notice
            && self.recycled_notice.as_ref() != Some(notice)
        {
            toasts.push(self.notice_toast(notice, cx));
        }
        if let Some(error) = &self.error {
            let action: Option<(_, Listener)> = self.error_action.as_ref().map(|a| {
                let label = match a {
                    ErrorAction::Retry(_) | ErrorAction::RetryOp(_) => t!("toast.retry"),
                    ErrorAction::OpenDefault(_) => t!("toast.open_default"),
                    ErrorAction::Login(_) => t!("toast.login"),
                };
                let listener: Listener =
                    Box::new(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.run_error_action(window, cx);
                    }));
                (label, listener)
            });
            // Errors stay until dismissed (or the folder changes), so they can always be closed.
            let close: Listener = Box::new(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.error = None;
                this.error_action = None;
                cx.notify();
            }));
            toasts.push(toast(
                "toast-error",
                Icon::Close,
                error.clone(),
                Tone::Danger,
                Progress::None,
                action
                    .into_iter()
                    .chain(std::iter::once((t!("toast.close"), close)))
                    .collect(),
            ));
        }
        if toasts.is_empty() {
            return None;
        }
        Some(
            div()
                .absolute()
                .right(theme::s_16())
                .bottom(theme::s_16())
                .w(crate::theme::scaled_px(360.))
                .flex()
                .flex_col()
                .gap(theme::s_8())
                .children(toasts)
                .into_any_element(),
        )
    }
}

impl Explorer {
    /// The notice toast as drawn now: its text and whether it offers Undo. Only shown while no
    /// operation runs (the progress toast takes its place).
    fn shown_notice(&self, cx: &App) -> Option<(String, bool, bool)> {
        let notice = self.notice.as_ref().filter(|_| self.ops_running == 0)?;
        let undo = self
            .notice_undo
            .as_ref()
            .is_some_and(|(text, id)| text == notice && super::UndoHistory::has(cx, *id));
        Some((
            notice.clone(),
            undo,
            self.recycled_notice.as_ref() == Some(notice),
        ))
    }

    /// A notice that just went away (timed out, closed, replaced by nothing) fades out. Notices are
    /// cleared from many places, so this compares what is shown with the last frame instead.
    fn track_notice_exit(&mut self, cx: &mut Context<Self>) {
        if self.notice != self.recycled_notice {
            self.recycled_notice = None;
        }
        let shown = self.shown_notice(cx);
        if shown == self.notice_shown {
            return;
        }
        let gone = std::mem::replace(&mut self.notice_shown, shown);
        if self.notice_shown.is_some() {
            self.closing_notice = None;
        } else if let Some(gone) = gone {
            crate::motion::Leaving::start(self, gone, |this| &mut this.closing_notice, cx);
        }
    }

    fn render_toast_stack(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> [Option<AnyElement>; 2] {
        let centered_exit = self.closing_notice.as_ref().is_some_and(|g| g.value.2);
        let corner = self.render_toasts(cx).or_else(|| {
            (!centered_exit)
                .then(|| self.render_leaving_notice(window))
                .flatten()
        });
        let centered = match &self.notice {
            Some(notice)
                if self.ops_running == 0 && self.recycled_notice.as_ref() == Some(notice) =>
            {
                Some(center_recycle_toast(window, self.notice_toast(notice, cx)))
            }
            _ if centered_exit => self.render_leaving_notice(window),
            _ => None,
        };
        [corner, centered]
    }

    /// The leaving notice, anchored where it was. Its buttons are kept inert while it moves.
    fn render_leaving_notice(&self, window: &Window) -> Option<AnyElement> {
        let ghost = self.closing_notice.as_ref()?;
        let (text, undo, centered) = &ghost.value;
        let noop = || -> Listener { Box::new(|_, _, _| {}) };
        let mut actions: Vec<(std::borrow::Cow<'static, str>, Listener)> = Vec::new();
        if *undo {
            actions.push((t!("toast.undo"), noop()));
        }
        actions.push((t!("toast.close"), noop()));
        let toast = toast_body(
            "toast-notice",
            if *undo { Icon::Check } else { Icon::Info },
            text.clone(),
            Tone::Normal,
            Progress::None,
            actions,
        );
        let card = div().child(toast);
        let leaving = if *centered {
            crate::motion::inert(card.with_animation(
                ghost.id("toast-leave"),
                gpui::Animation::new(crate::motion::MENU),
                |el, t| crate::motion::slide_out(el, t, 0., notice_slide(true)),
            ))
        } else {
            crate::motion::leave(card, ghost.id("toast-leave"), 0., notice_slide(false))
        };
        Some(if *centered {
            center_recycle_toast(window, leaving)
        } else {
            crate::motion::corner_card(leaving)
        })
    }
}

/// Keep the confirmation close to its final position so Undo is easy to target.
fn notice_slide(centered: bool) -> f32 {
    if centered {
        f32::from(theme::scaled_px(16.))
    } else {
        crate::motion::bottom_notice_rise()
    }
}

fn center_recycle_toast(window: &Window, toast: AnyElement) -> AnyElement {
    let viewport = window.viewport_size();
    let width = theme::scaled_px(360.).min((viewport.width - theme::s_32()).max(px(0.)));
    deferred(
        anchored()
            .anchor(gpui::Anchor::BottomLeft)
            .position(gpui::point(
                (viewport.width - width) / 2.,
                viewport.height - theme::s_16(),
            ))
            .child(div().w(width).child(toast)),
    )
    .into_any_element()
}

// ───────────────────────── Shared components ─────────────────────────

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tone {
    Normal,
    Danger,
}

type Listener = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// Toast progress bar
#[derive(Clone, Copy)]
enum Progress {
    None,
    /// Unknown remaining time: draw a fixed-length segment
    Indeterminate,
    Fraction(f32),
}

/// An error toast with Close, for views outside the file list (the Recycle Bin page).
pub(crate) fn error_toast(
    id: &'static str,
    text: String,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    toast(
        id,
        Icon::Close,
        text,
        Tone::Danger,
        Progress::None,
        vec![(t!("toast.close"), Box::new(on_close) as Listener)],
    )
}

/// A toast that rises in when it first shows up.
fn toast(
    id: &'static str,
    icon: Icon,
    text: String,
    tone: Tone,
    progress: Progress,
    actions: Vec<(std::borrow::Cow<'static, str>, Listener)>,
) -> AnyElement {
    crate::motion::appear(
        div().child(toast_body(id, icon, text, tone, progress, actions)),
        gpui::ElementId::Name(format!("{id}-appear").into()),
        0.,
        crate::motion::bottom_notice_rise(),
    )
}

fn toast_body(
    id: &'static str,
    icon: Icon,
    text: String,
    tone: Tone,
    progress: Progress,
    actions: Vec<(std::borrow::Cow<'static, str>, Listener)>,
) -> AnyElement {
    let danger = tone == Tone::Danger;
    let a11y_role = if danger {
        gpui::Role::Alert
    } else {
        gpui::Role::Status
    };
    // Errors read like a WinUI InfoBar (critical): a soft red fill, the message in regular ink
    // and only the icon in the danger color. A red paragraph is hard to read and looks alarming.
    let glyph = if danger {
        // The "i" upside down is an exclamation mark in a circle, the error glyph.
        svg()
            .path(Icon::Info.path())
            .with_transformation(gpui::Transformation::rotate(gpui::radians(
                std::f32::consts::PI,
            )))
            .text_color(theme::danger())
    } else {
        svg().path(icon.path()).text_color(theme::text_muted())
    };
    // Messages are read out when they appear; progress text changes too often for that, so a
    // reader finds it by moving there (the bar below reports the percentage).
    let toast = div().id(id).debug_selector(move || id.to_owned());
    let toast = if matches!(progress, Progress::None) {
        toast.a11y_live(a11y_role, text.clone())
    } else {
        toast.a11y(a11y_role, text.clone())
    };
    toast
        .flex()
        .flex_col()
        .gap(theme::s_8())
        .px(theme::s_16())
        .py(theme::s_12())
        .rounded(theme::r_12())
        .bg(if danger {
            theme::danger_surface()
        } else {
            theme::overlay()
        })
        .shadow(theme::elev_float())
        .child(
            div()
                .flex()
                .items_center()
                .gap(theme::s_8())
                .child(glyph.size(theme::icon()).flex_none())
                .child(div().flex_1().min_w_0().line_clamp(4).child(text))
                .children(
                    actions
                        .into_iter()
                        .enumerate()
                        .map(|(ix, (label, on_click))| {
                            div()
                                .id(("toast-action", ix))
                                .debug_selector(move || format!("{id}-action-{ix}"))
                                .a11y_button(label.to_string())
                                .flex_none()
                                // Easier to hit, without making the card taller.
                                .px(theme::s_8())
                                .py(theme::s_4())
                                .my(-theme::s_4())
                                .rounded(theme::r_8())
                                .cursor_pointer()
                                .text_size(theme::fs_12())
                                .text_color(if ix == 0 { theme::text() } else { theme::text_muted() })
                                .hover(|s| s.bg(theme::wash_strong()).text_color(theme::text()))
                                .child(label.to_string())
                                .on_click(on_click)
                        }),
                ),
        )
        .children(
            match progress {
                Progress::None => None,
                Progress::Indeterminate => Some((0.3, None)),
                Progress::Fraction(f) => Some((f, Some(f))),
            }
            .map(|(fraction, known)| {
                div()
                    .id("toast-progress")
                    .a11y_progress(known)
                    .h(theme::s_4())
                    .w_full()
                    .rounded(theme::R_FULL)
                    .bg(theme::line())
                    .overflow_hidden()
                    .child(crate::motion::eased("toast-bar", fraction, |t| {
                        div()
                            .h_full()
                            .rounded(theme::R_FULL)
                            .bg(theme::signal())
                            .w(gpui::relative(t))
                            .into_any_element()
                    }))
            }),
        )
        .into_any_element()
}

fn selection_size_label(size: FolderSize) -> String {
    match size {
        FolderSize::Known { bytes, .. } => format_size(bytes),
        FolderSize::Computing => "…".to_owned(),
        FolderSize::Unknown => "—".to_owned(),
    }
}

// Format exact bytes only when the pointer rests over the summary.
fn selection_size_detail(size: FolderSize) -> String {
    match size {
        FolderSize::Known { bytes, fresh } => {
            let number = usize::try_from(bytes).map(format_count).unwrap_or_else(|_| bytes.to_string());
            let unit = if bytes == 1 { "byte" } else { "bytes" };
            let suffix = if fresh { "" } else { " (last calculated)" };
            format!("{number} {unit}{suffix}")
        }
        FolderSize::Computing => "Calculating folder size…".to_owned(),
        FolderSize::Unknown => "Size unavailable".to_owned(),
    }
}

pub(crate) fn tooltip(
    text: impl Into<SharedString>,
) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView + 'static {
    let text: SharedString = text.into();
    move |_, cx| cx.new(|_| crate::workspace::Tooltip(text.clone())).into()
}

pub(super) fn kbd(text: &'static str) -> impl IntoElement {
    div()
        .px(theme::s_4())
        .rounded(theme::r_4())
        .bg(theme::wash_strong())
        .text_size(theme::fs_11())
        .text_color(theme::text_subtle())
        .child(text)
}

/// Outlines the pane the search box is searching, while it's typed in. Drawn over the paper; it
/// takes no clicks.
/// Split view: the active pane's thin accent edge, drawn over the paper's border (a shadow would
/// show through the translucent paper and tint the whole pane).
fn active_outline() -> impl IntoElement {
    div()
        .debug_selector(|| "active-pane-outline".to_owned())
        .absolute()
        .inset_0()
        .rounded(theme::r_12())
        .border_1()
        .border_color(theme::signal_line())
}

pub(super) fn vertical_divider() -> impl IntoElement {
    div()
        .w(px(1.))
        .h(theme::s_16())
        .mx(theme::s_4())
        .flex_none()
        .bg(theme::line())
}

/// Top bar icon button: no background until hover.
pub(crate) fn ghost_button(
    id: &'static str,
    icon: Icon,
    enabled: bool,
    tip: impl std::fmt::Display,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let tip = SharedString::from(tip.to_string());
    div()
        .id(id)
        .a11y_button(tip.clone())
        .a11y_disabled(!enabled)
        .size(theme::h_ctl())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(theme::r_8())
        .when(enabled, |d| {
            d.cursor_pointer()
                .when(!crate::liquid_glass::enabled(), |d| {
                    d.hover(|s| s.bg(theme::wash()))
                        .active(|s| s.bg(theme::wash_strong()))
                })
                .when(crate::liquid_glass::enabled(), |d| {
                    d.relative()
                        .children(crate::liquid_glass::button(theme::r_8()))
                })
                .on_click(on_click)
        })
        .when_else(
            enabled && matches!(icon, Icon::Refresh | Icon::ArrowLeft | Icon::ArrowRight | Icon::ArrowUp | Icon::Pin),
            |d| crate::icon_motion::attach(d, icon, theme::icon(), theme::text_muted(), None),
            |d| d.child(
                svg()
                    .path(icon.path())
                    .size(theme::icon())
                    .text_color(if enabled {
                        theme::text_muted()
                    } else {
                        theme::text_disabled()
                    }),
            ),
        )
        .tooltip_below(tip)
}

/// Context bar action: icon plus label.
fn action_button(
    id: &'static str,
    icon: Icon,
    label: impl std::fmt::Display,
    tone: Tone,
    compact: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    // Destructive actions look like the others until pointed at: a red icon sitting in the bar
    // all the time draws the eye to the one button you least want to hit by accident.
    let danger = tone == Tone::Danger;
    let label = SharedString::from(label.to_string());
    div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .a11y_button(label.clone())
        .group(id)
        .h(theme::h_ctl_sm())
        .px(theme::s_8())
        .flex()
        .flex_none()
        .items_center()
        .gap(theme::s_6())
        .rounded(theme::r_8())
        .cursor_pointer()
        .text_size(theme::fs_12())
        .text_color(theme::text_muted())
        .map(|d| crate::liquid_glass::hover_with(d, theme::r_8(), |s| {
            if danger {
                s.text_color(theme::danger())
            } else {
                s.text_color(theme::text())
            }
        }))
        .when_else(
            crate::motion::enabled(),
            |d| crate::icon_motion::attach(d, icon, theme::icon(), theme::text_muted(), Some(if danger { theme::danger() } else { theme::text() })),
            |d| d.child(
                svg()
                    .path(icon.path())
                    .size(theme::icon())
                    .text_color(theme::text_muted())
                    .group_hover(id, move |s| {
                        s.text_color(if danger {
                            theme::danger()
                        } else {
                            theme::text()
                        })
                    }),
            ),
        )
        // At half width keep only the icon and move the label to the tooltip.
        .when(compact, |d| d.px(theme::s_6()).tooltip_below(label.clone()))
        .when(!compact, |d| d.child(label.clone()))
        .on_click(on_click)
}

/// "Clear selection Esc"; just × when narrow.
fn clear_selection_button(
    compact: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id("sel-clear")
        .a11y_button(t!("sel.clear"))
        .h(theme::h_ctl_sm())
        .px(theme::s_8())
        .flex()
        .flex_none()
        .items_center()
        .gap(theme::s_6())
        .rounded(theme::r_8())
        .cursor_pointer()
        .text_size(theme::fs_12())
        .text_color(theme::text_muted())
        .map(|d| crate::liquid_glass::hover_with(d, theme::r_8(), |s| s.text_color(theme::text())))
        .child(
            svg()
                .path(Icon::Close.path())
                .size(theme::icon_sm())
                .text_color(theme::text_subtle()),
        )
        .when(!compact, |d| {
            d.child(t!("sel.clear").to_string()).child(kbd("Esc"))
        })
        .tooltip_below(t!("sel.clear").to_string() + " (Esc)")
        .on_click(on_click)
}

/// Plain button ("Retry", "Up" on the error screen).
fn plain_button(
    id: &'static str,
    label: impl std::fmt::Display,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .a11y_lazy(gpui::Role::Button, || label.to_string())
        .h(theme::h_ctl_sm())
        .px(theme::s_12())
        .flex()
        .flex_none()
        .items_center()
        .rounded(theme::r_8())
        .bg(theme::wash())
        .cursor_pointer()
        .text_size(theme::fs_12())
        .map(|d| crate::liquid_glass::hover(d, theme::r_8()))
        .child(label.to_string())
        .on_click(on_click)
}

/// List background: drops into the current folder (from the other pane or from Explorer).
fn accept_drops_into(
    d: gpui::Stateful<gpui::Div>,
    here: PathBuf,
    cx: &mut Context<Explorer>,
) -> gpui::Stateful<gpui::Div> {
    let target = cx.entity();
    let external = here.clone();
    let hovered = here.clone();
    d.on_drag_move(move |e: &gpui::DragMoveEvent<DraggedFiles>, _, cx| {
        super::report_drop_target(&hovered, e, cx);
    })
    .on_drop(move |dragged: &DraggedFiles, window, cx| {
        drop_into(dragged, here.clone(), window, cx);
    })
    .on_drop(move |paths: &ExternalPaths, window, cx| {
        drop_external_into(paths, external.clone(), &target, window, cx);
    })
}

/// Toggle the side preview pane (setting shared by all tabs).
fn preview_button(on: bool, cx: &mut Context<Explorer>) -> impl IntoElement + use<> {
    use crate::settings::SettingsStore;
    div()
        .id("toggle-preview")
        .a11y_toggle(t!("ctx.preview"), on)
        .h(theme::h_ctl_sm())
        .px(theme::s_6())
        .flex()
        .flex_none()
        .items_center()
        .rounded(theme::r_8())
        .cursor_pointer()
        .when(on, |d| d.bg(theme::wash_strong()))
        .when(!on, |d| crate::liquid_glass::hover(d, theme::r_8()))
        .map(|d| crate::icon_motion::attach(
            d, Icon::Preview, theme::icon(), if on { theme::text() } else { theme::text_subtle() }, None,
        ))
        .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
            SettingsStore::global(cx).update(cx, |s, cx| s.update(|st| st.preview_pane = !on, cx));
        }))
        .tooltip_below(t!("ctx.preview"))
}

/// Split / unsplit.
fn split_button(
    split: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        // Different ids per state so the old tooltip ("Split into two panes") doesn't linger after
        // the click.
        .id(if split { "toggle-split-off" } else { "toggle-split" })
        .a11y_toggle(
            if split {
                t!("ctx.split_off")
            } else {
                t!("ctx.split_on")
            },
            split,
        )
        .h(theme::h_ctl_sm())
        .px(theme::s_6())
        .flex()
        .flex_none()
        .items_center()
        .rounded(theme::r_8())
        .cursor_pointer()
        .when(split, |d| d.bg(theme::wash_strong()))
        .when(!split, |d| crate::liquid_glass::hover(d, theme::r_8()))
        .on_click(on_click)
        .map(|d| crate::icon_motion::attach(
            d, Icon::Split, theme::icon(), if split { theme::text() } else { theme::text_subtle() }, None,
        ))
        .tooltip_below(if split {
            t!("ctx.split_off")
        } else {
            t!("ctx.split_on")
        })
}

/// Split view "Copy to/Move to the other side": thin accent outline naming the destination.
fn peer_button(
    id: &'static str,
    icon: Icon,
    label: impl std::fmt::Display,
    key: &'static str,
    show_label: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .h(theme::h_ctl_sm())
        .px(theme::s_8())
        .flex()
        // Truncate the folder name when space is short so the button isn't squeezed out.
        .when(show_label, |d| d.flex_shrink(1.).min_w(theme::s_32()))
        .when(!show_label, gpui::Styled::flex_none)
        .items_center()
        .gap(theme::s_6())
        .rounded(theme::r_8())
        .bg(theme::signal_wash())
        .cursor_pointer()
        .text_size(theme::fs_12())
        .text_color(theme::text())
        .hover(|s| s.bg(theme::selection()))
        .active(|s| s.opacity(0.8))
        .map(|d| crate::icon_motion::attach(d, icon, theme::icon(), theme::signal(), None))
        .when(show_label, |d| {
            d.child(div().min_w_0().truncate().child(label.to_string()))
        })
        .a11y_lazy(gpui::Role::Button, || label.to_string())
        .aria_keyshortcuts(key)
        .tooltip_below(format!("{label} ({key})"))
        .on_click(on_click)
}

/// One segment of a segmented toggle.
pub(crate) fn segment(
    id: &'static str,
    icon: Icon,
    active: bool,
    tip: impl std::fmt::Display,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .w(crate::theme::scaled_px(28.))
        .h(super::viewopts::segment_h())
        .flex()
        .items_center()
        .justify_center()
        .rounded(theme::r_4())
        .cursor_pointer()
        .when(active, |d| {
            d.when(!crate::liquid_glass::enabled(), |d| {
                d.bg(theme::segment_thumb()).shadow(theme::elev_thumb())
            })
        })
        .when(!active, |d| crate::liquid_glass::hover(d, theme::r_4()))
        .on_click(on_click)
        .map(|d| crate::icon_motion::attach(
            d, icon, theme::icon(), if active { theme::text() } else { theme::text_subtle() }, None,
        ))
        .a11y_lazy(gpui::Role::RadioButton, || tip.to_string())
        .aria_toggled(crate::a11y::toggled(active))
        .tooltip_below(tip.to_string())
}

/// Caption buttons sit at the top edge and use native Windows hit testing.
pub(crate) fn caption_buttons(window: &Window) -> impl IntoElement {
    caption_group(window).pl(theme::s_8())
}

/// [`caption_buttons`] without the space before them (the title row makes that space a drag
/// area).
pub(super) fn caption_group(window: &Window) -> gpui::Div {
    let maximized = window.is_maximized();
    let button = |id: &'static str, icon: Icon, area: WindowControlArea, close: bool| {
        div()
            .id(id)
            .a11y_button(match area {
                WindowControlArea::Min => t!("window.minimize"),
                WindowControlArea::Max if maximized => t!("window.restore"),
                WindowControlArea::Max => t!("window.maximize"),
                _ => t!("window.close"),
            })
            .group(id)
            .debug_selector(move || id.to_owned())
            .w(theme::h_ctl())
            .h_full()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .window_control_area(area)
            .when(!close, |d| d.hover(|s| s.bg(theme::wash_strong())))
            .when(close, |d| d.hover(|s| s.bg(theme::danger())))
            .child(
                svg()
                    .path(icon.path())
                    .size(theme::icon())
                    .text_color(theme::text_muted())
                    .when(close, |d| {
                        d.group_hover(id, |s| s.text_color(theme::media_white()))
                    }),
            )
    };
    div()
        .flex()
        .flex_none()
        .self_start()
        .h(theme::scaled_px(36.))
        .items_center()
        // A dialog of another program has nowhere to minimize to.
        .when(!crate::choose::in_dialog(), |d| {
            d.child(button(
                "win-min",
                Icon::WinMin,
                WindowControlArea::Min,
                false,
            ))
        })
        .child(button(
            "win-max",
            if maximized {
                Icon::WinRestore
            } else {
                Icon::WinMax
            },
            WindowControlArea::Max,
            false,
        ))
        .child(button(
            "win-close",
            Icon::Close,
            WindowControlArea::Close,
            true,
        ))
}

/// Name as displayed: the file name only (nested tree rows are named by their relative path),
/// without the extension unless `show_ext`.
pub(crate) fn shown_name(entry: &Entry, show_ext: bool) -> SharedString {
    let name = arke_core::tree::leaf(&entry.name);
    if show_ext || entry.is_dir_like() {
        return SharedString::from(name.to_owned());
    }
    match name.rfind('.') {
        Some(dot) if dot > 0 => SharedString::from(name[..dot].to_owned()),
        _ => SharedString::from(name.to_owned()),
    }
}

/// Space between the rename box's edge and its text: its padding plus the 1 px border.
fn rename_inset() -> gpui::Pixels {
    crate::theme::scaled_px(4. + 1.)
}

/// Names of the entries in `range` (indexes past the end are skipped).
fn names_in(entries: &[Entry], range: Range<usize>) -> Vec<Arc<str>> {
    range
        .filter_map(|ix| entries.get(ix).map(|e| Arc::clone(&e.name)))
        .collect()
}

/// Listener for a press on an item's name.
type NamePress = Box<dyn Fn(&gpui::MouseDownEvent, &mut Window, &mut App)>;

/// Name text, or the inline rename box with its problem message (if any) underneath.
///
/// `in_row`: Details rows pull the box left by its inset, so the text stays exactly where the
/// name was drawn instead of jumping right when renaming starts (grid tiles center the name, so
/// they don't need it). In a tile the box spans the tile's width: tiles center their children,
/// so without a width it would shrink to its border and hide the name (#38).
///
/// `on_press`: a press on the name itself (not the space after it), for click-to-rename (#89).
pub(super) fn name_cell(
    entry: &Entry,
    rename: Option<(Entity<TextInput>, Option<NameError>)>,
    show_ext: bool,
    in_row: bool,
    on_press: Option<NamePress>,
) -> AnyElement {
    match rename {
        Some((input, problem)) => div()
            .debug_selector(|| "rename-box".to_owned())
            .key_context("RenameBox")
            // Presses stay in the box: the row under it would take focus back to the list, which
            // commits the rename, and a double-click would open the file (#69).
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
            .relative()
            .map(|d| {
                if in_row {
                    d.flex_1().ml(-rename_inset())
                } else {
                    d.w_full().flex_none()
                }
            })
            .min_w_0()
            .h(theme::s_24())
            .px(rename_inset() - px(1.))
            .flex()
            .items_center()
            .rounded(theme::r_4())
            .bg(theme::surface())
            .border_1()
            .border_color(if problem.is_some() {
                theme::danger()
            } else {
                theme::signal_line()
            })
            // Screen readers name the box "Rename".
            .when(crate::a11y::active(), |d| {
                d.child(crate::a11y::label_scope(t!("menu.rename").into_owned().into()))
            })
            .child(input)
            .when(crate::a11y::active(), |d| {
                d.child(crate::a11y::end_label_scope())
            })
            .children(problem.map(rename_balloon))
            .into_any_element(),
        None => div()
            .flex_1()
            .min_w_0()
            .flex()
            .child(
                div()
                    .debug_selector({
                        let name = Arc::clone(&entry.name);
                        move || format!("name:{name}")
                    })
                    .min_w_0()
                    .truncate()
                    // The end of the name and its extension stay visible.
                    .text_overflow(gpui::TextOverflow::TruncateMiddle("…".into()))
                    .text_size(theme::fs_14())
                    .child(shown_name(entry, show_ext))
                    .when_some(on_press, |d, press| {
                        d.on_mouse_down(MouseButton::Left, press)
                    }),
            )
            .into_any_element(),
    }
}

/// Why the typed name can't be used, right under the rename box like Explorer's balloon. Deferred
/// so it draws over the rows below instead of being clipped by the list.
fn rename_balloon(problem: NameError) -> impl IntoElement {
    // Zero-size anchor at the box's bottom-left corner.
    div().absolute().left_0().bottom_0().child(
        deferred(
            anchored()
                .offset(gpui::point(px(0.), theme::s_4()))
                .snap_to_window_with_margin(theme::s_8())
                .child(
                    div()
                        .id("rename-problem")
                        .a11y_live(gpui::Role::Alert, problem.to_string())
                        .occlude()
                        .max_w(rename_balloon_w())
                        .px(theme::s_8())
                        .py(theme::s_6())
                        .rounded(theme::r_8())
                        .bg(theme::overlay())
                        .shadow(theme::elev_float())
                        .border_1()
                        .border_color(theme::danger())
                        .text_size(theme::fs_12())
                        .text_color(theme::text())
                        .whitespace_normal()
                        .child(problem.to_string()),
                ),
        )
        .with_priority(1),
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SuggestedAction {
    Tab,
    Preview,
    Extract,
    Compress,
    Properties,
}

impl SuggestedAction {
    fn single(kind: FileKind, name: &str) -> Self {
        match kind {
            FileKind::Folder => Self::Tab,
            FileKind::Image | FileKind::Video | FileKind::Audio | FileKind::Pdf
            | FileKind::Code | FileKind::Text | FileKind::Presentation => Self::Preview,
            _ if arke_core::archive::archive_kind(name).is_some() => Self::Extract,
            _ => Self::Properties,
        }
    }
}

#[cfg(test)]
#[test]
fn suggested_toolbar_matches_selection() {
    use SuggestedAction as A;
    assert_eq!(A::single(FileKind::Folder, "a.zip"), A::Tab);
    assert_eq!(A::single(FileKind::Image, "a.jpg"), A::Preview);
    assert_eq!(A::single(FileKind::Archive, "a.zip"), A::Extract);
    assert_eq!(A::single(FileKind::Archive, "a.unknown"), A::Properties);
    assert_eq!(A::single(FileKind::Executable, "a.exe"), A::Properties);
}

/// Item visual: thumbnail or system icon if available (thumbnails fill `image_size`), else the
/// layered kind icon (`icon_size`).
pub(crate) fn entry_visual(
    entry: &Entry,
    image: Option<Arc<RenderImage>>,
    image_size: Pixels,
    icon_size: Pixels,
) -> AnyElement {
    let visual = plain_visual(entry, image, image_size, icon_size);
    if entry.is_link() {
        // Symlinks and junctions get Explorer's shortcut arrow.
        return super::details::with_link_badge(visual, icon_size);
    }
    visual
}

/// [`entry_visual`], except that a server's shares (`share`: the folder listed is `\\nas`) get the
/// network share icon instead of a folder.
pub(crate) fn listed_visual(
    share: bool,
    entry: &Entry,
    image: Option<Arc<RenderImage>>,
    image_size: Pixels,
    icon_size: Pixels,
) -> AnyElement {
    if share {
        return crate::assets::tinted(Icon::NetDrive, icon_size, theme::text_muted());
    }
    entry_visual(entry, image, image_size, icon_size)
}

/// Whether `dir` is a server whose items are its shares (see [`listed_visual`]).
pub(crate) fn lists_shares(dir: Option<&Path>) -> bool {
    dir.and_then(arke_core::net::share_server).is_some()
}

fn plain_visual(
    entry: &Entry,
    image: Option<Arc<RenderImage>>,
    image_size: Pixels,
    icon_size: Pixels,
) -> AnyElement {
    if let Some(image) = image {
        match file_kind(entry) {
            FileKind::Folder => return folder_with_preview(image, image_size),
            FileKind::Video => return film_frame(image, image_size),
            _ => {}
        }
        // System icons are small squares and keep icon size; thumbnails fill the image area.
        let size = if image.size(0).width.0 <= 64 {
            icon_size
        } else {
            image_size
        };
        return img(image)
            .size(size)
            .flex_none()
            .rounded(theme::r_4())
            .object_fit(ObjectFit::Contain)
            .into_any_element();
    }
    let size = (icon_size * 1.30).min(image_size);
    kind_icon_for_extension(file_kind(entry), entry.extension(), size)
}

fn folder_with_preview(image: Arc<RenderImage>, size: Pixels) -> AnyElement {
    div()
        .relative()
        .size(size)
        .flex_none()
        .child(kind_icon(FileKind::Folder, size))
        .child(
            div()
                .absolute()
                .left(size * 0.14)
                .top(size * 0.28)
                .w(size * 0.72)
                .h(size * 0.40)
                .rounded(size * 0.035)
                .bg(theme::folder_liner())
                .overflow_hidden()
                .child(img(image).size_full().object_fit(ObjectFit::Contain)),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .child(file_art_image(crate::assets::folder_front_art(), size)),
        )
        .into_any_element()
}

fn film_frame(image: Arc<RenderImage>, size: Pixels) -> AnyElement {
    let decoded = image.size(0);
    let ratio = decoded.width.0.max(1) as f32 / decoded.height.0.max(1) as f32;
    let rail = size * 0.075;
    let width = (size - rail * 2.).min(size * ratio);
    let height = width / ratio;
    let strip = || {
        div()
            .w(rail)
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .items_center()
            .justify_evenly()
            .children((0..4).map(|_| {
                div()
                    .size(rail * 0.48)
                    .rounded(px(1.))
                    .bg(theme::film_hole())
            }))
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(height)
        .rounded(theme::r_4())
        .overflow_hidden()
        .bg(theme::film_edge())
        .child(strip())
        .child(
            img(image)
                .w(width)
                .h(height)
                .flex_none()
                .object_fit(ObjectFit::Contain),
        )
        .child(strip())
        .into_any_element()
}

/// The artwork for a file category when the extension is unavailable.
pub(crate) fn kind_icon(kind: FileKind, size: Pixels) -> AnyElement {
    kind_icon_for_extension(kind, "", size)
}

pub(crate) fn file_art_image(art: Arc<gpui::Image>, size: Pixels) -> AnyElement {
    img(move |window: &mut Window, cx: &mut App| {
        let width = crate::assets::file_art_device_size(size, window.scale_factor());
        window.use_asset::<crate::assets::FileArtAtSize>(&(art.clone(), width), cx)
    })
    .size(size)
    .flex_none()
    .object_fit(ObjectFit::Contain)
    .into_any_element()
}

pub(crate) fn kind_icon_for_extension(kind: FileKind, extension: &str, size: Pixels) -> AnyElement {
    file_art_image(crate::assets::file_art(kind, extension), size)
}

/// Size column: files show their own size; folders use the background result (a dim "…" or the last
/// value while computing).
pub(super) fn size_cell(entry: &Entry, folder: super::sizes::FolderSize) -> impl IntoElement {
    let (text, subtle) = size_text(entry, folder);
    div()
        .w(crate::prefs::size_width())
        .text_size(theme::fs_12())
        .font_weight(gpui::FontWeight::NORMAL)
        .flex_none()
        .flex()
        .justify_end()
        .text_color(if subtle {
            theme::text_subtle()
        } else {
            theme::text_muted()
        })
        .child(text)
}

/// The Size column's text, and whether it's dimmed (a folder's size still being computed).
pub(super) fn size_text(entry: &Entry, folder: super::sizes::FolderSize) -> (String, bool) {
    use super::sizes::FolderSize;
    if entry.is_dir_like() {
        match folder {
            FolderSize::Known { bytes, fresh } => (format_size(bytes), !fresh),
            FolderSize::Computing => ("…".to_owned(), true),
            FolderSize::Unknown => (String::new(), false),
        }
    } else {
        (format_size(entry.size), false)
    }
}

impl Explorer {
    /// Floating layers over the list: path bar menus, context menu, Quick Look.
    fn render_floating(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        [
            self.render_path_overlays(window, cx),
            self.render_context_menu(cx),
            self.render_quick_look(window, cx),
            self.render_studio(cx),
            self.render_confirm(cx),
        ]
        .into_iter()
        .flatten()
        .collect()
    }
}

impl Explorer {
    /// Before each render: measure widths, collect background results, start background work as
    /// needed (preview, parent, folder sizes).
    fn before_render(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.on_frame(window, cx);
        // Windows' type names arrive after the first sort: order by what the column shows.
        if self.sort.uses(SortColumn::Type)
            && self.type_order != Some(arke_core::format::type_names_version())
        {
            self.ensure_sorted(cx);
        }
        self.track_notice_exit(cx);
        self.screen = (window.viewport_size(), window.scale_factor());
        let window_w = window.viewport_size().width;
        // A split tab's shared preview takes its room first; the panes share the rest.
        self.paper_width =
            (window_w - theme::sidebar_width() - self.pane.reserve) * self.pane.share;
        self.bar_width = self.paper_width
            + if self.pane.trailing {
                self.pane.reserve
            } else {
                px(0.)
            };
        self.fit = self.compute_fit(self.paper_width, window_w);
        self.pane_width = self.paper_width
            - if self.preview_pane && self.fit.preview {
                self.fit.preview_w
            } else {
                px(0.)
            };
        // While a column divider is dragged, Name keeps its width: fitting it to the other
        // columns live would move the dragged column's left edge, which the drag measures from.
        // It fits again on release.
        let sizing = self.column_resized && cx.has_active_drag();
        let held_name = (sizing && self.sized_column != Some(crate::prefs::Col::Name))
            .then(|| self.cols.map(|c| c.name))
            .flatten();
        if !sizing {
            self.date_room = self.compute_date_room();
        }
        self.cols = self.compute_columns(held_name);
        self.header_x.set(None);
        // Preview pane edge released: save the width (app-wide).
        if self.preview_resized && !cx.has_active_drag() {
            let this = cx.entity().downgrade();
            cx.defer(move |cx| {
                let _ = this.update(cx, Self::save_preview_width);
            });
        }
        // Column view divider released: save the column widths (app-wide).
        if self.view_column_resized.is_some() && !cx.has_active_drag() {
            let this = cx.entity().downgrade();
            cx.defer(move |cx| {
                let _ = this.update(cx, Self::save_view_column_widths);
            });
        }
        self.poll_pending_create(cx);
        self.poll_pending_rename(window, cx);
        self.poll_copy_conflict(window, cx);
        self.schedule_notice_dismiss(cx);
        self.sync_preview(cx);
        self.sync_parent_column();
        self.sync_link_targets();
        self.sync_folder_sizes(cx);
        self.sync_cloud_states(cx);
    }
}

/// A bar across its container, `height` high.
pub(crate) fn bar_style(height: Pixels) -> gpui::StyleRefinement {
    gpui::StyleRefinement::default().flex().flex_col().flex_none().w_full().h(height)
}

/// `content` in a box laid out as [`bar_style`], which [`Part`] needs it to be.
pub(crate) fn bar(height: Pixels, content: impl IntoElement) -> AnyElement {
    div().flex().flex_col().flex_none().w_full().h(height).child(content).into_any_element()
}

impl Render for Explorer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.reveal_folder(cx);
        self.refresh_download_day(cx);
        self.advance_zoom(window);
        crate::a11y::sync(window);
        self.before_render(window, cx);
        // The wheel is easing the list: the rest of the pane is as it was ([`crate::part`]).
        self.glide_tick.read(cx);
        let still = self.gliding() && Part::reusable(cx);
        let bottom_summary = Self::selection_summary_at_bottom(cx);
        div()
            .id("explorer")
            .key_context("Explorer")
            .size_full()
            .flex()
            .flex_col()
            .text_color(theme::text())
            .ui_font()
            .text_size(theme::fs_14())
            .map(|d| Self::root_actions(d, cx))
            // Split view: clicking a side makes it active.
            .on_any_mouse_down(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                if this.pane.split && !this.pane.active {
                    cx.emit(ExplorerEvent::Activated);
                }
            }))
            .map(|d| Self::mouse_navigation(d, cx))
            .child(
                // The paper: the single sheet holding the list
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .mr(self.paper_margin_right())
                    .mb(theme::s_8())
                    .rounded(theme::r_12())
                    .bg(theme::paper())
                    .when(!bottom_summary, |d| d.shadow(theme::elev_2()))
                    .child(Part::element(&self.pane_row, bar_style(theme::h_ctx()), still))
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_h_0()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w_0()
                                    // Grid view has no columns, so no header. Also none while "this
                                    // PC" has no results (off, no text, still building).
                                    .when(
                                        self.failed.is_none()
                                            && !self.grid_active()
                                            && (self.search_mode
                                                || self.view_mode == ViewMode::Details)
                                            && !(self.search_global
                                                && self.search_results.is_none()),
                                        |d| d.child(Part::element(&self.header, bar_style(theme::h_header()), still)),
                                    )
                                    .child(self.render_list_appearing(window, cx)),
                            )
                            .children(self.render_preview_appearing(cx)),
                    )
                    // Anchor only the badge. The list's existing scroll tail lets the last item
                    // scroll clear of the corner even when the files fill the pane's width.
                    .when(bottom_summary && !self.search_mode, |d| {
                        d.when_some(self.selection_footer(), |d, badge| {
                            d.child(
                                div()
                                    .absolute()
                                    // On the list, not over the preview pane's details.
                                    .right(if self.preview_shown() { self.fit.preview_w } else { px(0.) })
                                    .bottom_0()
                                    .flex()
                                    .h(theme::h_ctl())
                                    .overflow_hidden()
                                    .child(badge),
                            )
                        })
                    })
                    .children((self.pane.split && self.pane.active).then(active_outline))
                    .children(self.render_toast_stack(window, cx).into_iter().flatten()),
            )
            .children(self.render_floating(window, cx))
            .children(self.render_right_drag_listener(cx))
    }
}

impl Explorer {
    /// Whether the wheel is easing this pane's list right now.
    pub(crate) fn gliding(&self) -> bool {
        self.wheel_scroll.gliding() || self.search_wheel_scroll.gliding()
    }

    pub(super) fn draw_pane_row(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        bar(theme::h_ctx(), self.render_pane_row(window, cx))
    }

    pub(super) fn draw_header(&mut self, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        bar(theme::h_header(), self.render_header(cx))
    }

    /// The pane's commands, reachable from anywhere in the pane and from its search box (which
    /// is drawn in the title row, outside the pane).
    pub(super) fn root_actions(
        el: gpui::Stateful<gpui::Div>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        el.on_action(cx.listener(Self::go_back))
            .on_action(cx.listener(Self::go_forward))
            .on_action(cx.listener(Self::go_up))
            .on_action(cx.listener(Self::refresh))
            .on_action(cx.listener(Self::focus_path_bar))
            .on_action(cx.listener(Self::focus_filter))
            .on_action(cx.listener(Self::focus_search))
            .on_action(cx.listener(Self::focus_computer_search))
            .on_action(cx.listener(Self::toggle_search_mode))
            .on_action(cx.listener(Self::copy_as_path))
            .on_action(cx.listener(Self::toggle_hidden))
            .on_action(cx.listener(Self::copy_files))
            .on_action(cx.listener(Self::cut_files))
            .on_action(cx.listener(Self::paste_files))
            .on_action(cx.listener(Self::delete_files))
            .on_action(cx.listener(Self::delete_permanently))
            .on_action(cx.listener(Self::undo_file_op))
            .on_action(cx.listener(Self::redo_file_op))
            .on_action(cx.listener(Self::rename_next))
            .on_action(cx.listener(Self::rename_prev))
            .on_action(cx.listener(Self::rename_file))
            .on_action(cx.listener(Self::new_folder))
            .map(|d| Self::view_actions(d, cx))
            .on_action(cx.listener(Self::copy_to_peer))
            .on_action(cx.listener(Self::move_to_peer))
            .on_action(cx.listener(|this, _: &FocusOtherPane, _, cx| {
                if this.pane.split {
                    cx.emit(ExplorerEvent::FocusOtherPane);
                } else {
                    cx.propagate();
                }
            }))
    }

    /// Tests: whether the preview pane fit at the last render, and its width.
    #[cfg(test)]
    pub(crate) fn fit_for_test(&self) -> (bool, f32) {
        (self.fit.preview, f32::from(self.fit.preview_w))
    }

    /// Space right of the paper: the window margin, and in a split tab's rightmost pane the
    /// shared preview too (the pane's box runs on under it).
    fn paper_margin_right(&self) -> Pixels {
        if self.pane.trailing {
            theme::s_8() + self.pane.reserve
        } else {
            theme::s_8()
        }
    }

    /// Tests: the paper's box and the top bar's width at the last render.
    #[cfg(test)]
    pub(crate) const fn widths_for_test(&self) -> (Pixels, Pixels) {
        (self.paper_width, self.bar_width)
    }

    /// Tests: how wide the preview pane may be dragged at the last render.
    #[cfg(test)]
    pub(crate) fn preview_room_for_test(&self) -> f32 {
        f32::from(layout::preview_room(
            &self.fit_input(self.paper_width, self.screen.0.width),
        ))
    }

    /// Decides whether the preview pane fits in `bar` (the pane's full width) in a window `window`
    /// wide. See [`layout::fit`].
    fn compute_fit(&self, bar: Pixels, window: Pixels) -> layout::Fit {
        layout::fit(&self.fit_input(bar, window))
    }

    /// This pane's narrowest list: a split tab's shared preview narrows before a side gets
    /// narrower than this.
    pub(crate) fn bare_list_width(&self) -> Pixels {
        layout::bare_list(&self.fit_input(self.paper_width, self.screen.0.width))
    }

    /// What [`layout::fit`] needs to know about this pane.
    pub(super) fn fit_input(&self, bar: Pixels, window: Pixels) -> layout::FitInput {
        let mut input = layout::FitInput {
            bar,
            window,
            details: self.view_mode == ViewMode::Details && !self.search_mode,
            checkboxes: self.show_checkboxes,
            columns_view: self.columns_active(),
            search: self.search_mode,
            // A split tab's preview pane is drawn once for the tab, not by each side.
            wants_preview: (self.preview_pane && !self.pane.split) || self.columns_active(),
            preview_user: crate::prefs::preview_width(),
            parent_w: Self::parent_column_width(),
            current_w: crate::prefs::view_column_width(crate::prefs::ViewColumn::Current),
            location_w: theme::col_location(),
            col_w: crate::prefs::Col::ALL.map(|col| {
                // Search results always show modified and size.
                let on = match col {
                    crate::prefs::Col::Modified | crate::prefs::Col::Size => {
                        col.shown() || self.search_mode
                    }
                    crate::prefs::Col::Created => col.shown() && !self.search_mode,
                    _ => col.shown(),
                };
                on.then(|| crate::prefs::width(col))
            }),
        };
        // The parent column's width is shared by all panes: never more than this one leaves it.
        input.parent_w = input.parent_w.min(layout::parent_room(&input));
        input
    }

    /// Preview pane slides in from the right when it is turned on (not when a tab showing it is
    /// drawn again). Turning it off is instant: the list takes the room back at once, and animating
    /// the width would relayout every row on every frame.
    fn render_preview_appearing(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pane = self.render_preview_pane(cx)?;
        let description = crate::a11y::active()
            .then(|| self.preview_a11y_description())
            .flatten();
        Some(
            self.preview_cue.wrap(
                div()
                .id("preview-pane")
                .debug_selector(|| "preview-pane".to_owned())
                // A click here leaves the search box (and the path being edited), as one on the
                // list does; the preview itself takes no focus.
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, window, cx| {
                        this.cancel_path_edit(window, cx);
                    }),
                )
                .a11y(gpui::Role::Region, t!("settings.preview"))
                .when_some(
                    description,
                    gpui::StatefulInteractiveElement::aria_description,
                )
                .relative()
                .flex()
                .flex_none()
                .h_full()
                .child(pane)
                .child(self.preview_resize_handle(false, cx))
                // Drops land in this pane's folder here too, not only over the list: dragging
                // to the other side of a split shouldn't depend on missing its preview pane.
                .when_some(self.current_path().map(Path::to_path_buf), |d, here| {
                    accept_drops_into(d, here, cx)
                })
                .on_drag_move(cx.listener(Self::drag_preview_edge)),
                "preview-pane-appear",
                crate::motion::SLIDE_LG,
                0.,
            ),
        )
    }

    /// Split tab: the tab's one preview, drawn by the workspace at the tab's right end, showing
    /// this pane's item (the active side). `None` when this pane isn't the one it follows.
    pub(crate) fn render_shared_preview(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let shared = self.pane.preview_host?;
        // The workspace draws this before the pane renders: catch up with the cursor now, so
        // switching sides never shows the other side's item for a frame.
        self.sync_preview(cx);
        let frame = Self::preview_frame(shared.width);
        let contents = if self.quick_look {
            // Quick Look shows the item; the paper stays so neither side moves meanwhile.
            None
        } else if self.preview_shown() {
            // The column view previews in its own last column (when it has room for one).
            Some(
                frame
                    .items_center()
                    .justify_center()
                    .text_size(theme::fs_12())
                    .text_color(theme::text_subtle())
                    .child(t!("preview.in_last_column").to_string())
                    .into_any_element(),
            )
        } else {
            Some(self.preview_column(frame, cx))
        };
        let description = crate::a11y::active()
            .then(|| self.preview_a11y_description())
            .flatten();
        Some(
            self.preview_cue.wrap(
                div()
                .id("shared-preview")
                .debug_selector(|| "shared-preview".to_owned())
                // A click here leaves the search box, as one in the single-pane preview does.
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, window, cx| {
                        this.cancel_path_edit(window, cx);
                    }),
                )
                .a11y(gpui::Role::Region, t!("settings.preview"))
                .when_some(
                    description,
                    gpui::StatefulInteractiveElement::aria_description,
                )
                // It covers the end of the right pane's box: no hover or clicks reach the pane.
                .occlude()
                .relative()
                .size_full()
                .flex()
                .rounded(theme::r_12())
                .bg(theme::paper())
                .shadow(theme::elev_2())
                .children(contents)
                .child(self.preview_resize_handle(true, cx))
                // Drops land in the folder of the side it shows.
                .when_some(self.current_path().map(Path::to_path_buf), |d, here| {
                    accept_drops_into(d, here, cx)
                })
                .on_drag_move(cx.listener(Self::drag_preview_edge)),
                "shared-preview-appear",
                crate::motion::SLIDE_LG,
                0.,
            ),
        )
    }

    /// The list. Choosing another layout brightens it in quickly from a dim start (never from
    /// blank, so no frame shows an empty pane). Coming to this tab settles it in from the side the tab
    /// is on. Opening a folder, search and refresh draw it at once.
    fn render_list_appearing(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        const FLOOR: f32 = 0.4;
        let list = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(self.render_list(window, cx));
        let list = self.tab_swap.apply(list, window);
        if !self.view_cue.live_at(std::time::Instant::now()) {
            return list.into_any_element();
        }
        gpui::AnimationExt::with_animation(
            list,
            ("list-view-switch", self.view_cue.serial()),
            crate::motion::enter(),
            |el, t| el.opacity(FLOOR + (1. - FLOOR) * t),
        )
        .into_any_element()
    }
}

/// Date column (modified, created); short or full format per settings.
pub(super) fn date_cell(
    time: Option<std::time::SystemTime>,
    width: Pixels,
    shell: &dyn crate::shell::Shell,
    full: bool,
) -> impl IntoElement {
    div()
        .w(width)
        .flex_none()
        .text_size(theme::fs_12())
        .text_color(theme::text_muted())
        .font_weight(gpui::FontWeight::NORMAL)
        .child(time.map_or_default(|t| {
            if full {
                shell.format_time(t)
            } else {
                shell.format_time_short(t)
            }
        }))
}

/// Cloud file state after the name, like Explorer: a cloud for online-only; inside sync roots a
/// check for local files, a filled one for "Always keep on this device", arrows while syncing and
/// a warning for files that aren't synced. Hover names the state. Reads attributes and
/// placeholder info only, never contents.
fn cloud_badge(
    ix: usize,
    entry: &Entry,
    in_cloud: bool,
    sync: Option<arke_core::entry::CloudSync>,
) -> Option<impl IntoElement> {
    use arke_core::entry::CloudStatus as S;
    let (icon, color, tip) = match entry.cloud_status(in_cloud, sync)? {
        S::OnlineOnly => (Icon::Cloud, theme::text_subtle(), t!("cloud.online_only")),
        S::Local => (Icon::CloudLocal, theme::synced(), t!("cloud.local")),
        S::Pinned => (Icon::CloudPinned, theme::synced(), t!("cloud.pinned")),
        S::Syncing => (Icon::CloudSyncing, theme::syncing(), t!("cloud.syncing")),
        S::NotSynced => (Icon::CloudError, theme::danger(), t!("cloud.not_synced")),
    };
    Some(
        div()
            .id(("cloud-badge", ix))
            .flex_none()
            .tooltip(tooltip(tip.into_owned()))
            .child(
                svg()
                    .path(icon.path())
                    .size(theme::icon())
                    .text_color(color),
            ),
    )
}

impl Explorer {
    /// Mouse back/forward over this pane go back in this pane; the window handles them everywhere
    /// else (sidebar, tab list, pages), so they stop here to move only once (#8).
    fn mouse_navigation(
        d: gpui::Stateful<gpui::Div>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        d.on_mouse_down(
            MouseButton::Navigate(NavigationDirection::Back),
            cx.listener(|this, _: &MouseDownEvent, w, cx| {
                cx.stop_propagation();
                this.go_back(&GoBack, w, cx);
            }),
        )
        .on_mouse_down(
            MouseButton::Navigate(NavigationDirection::Forward),
            cx.listener(|this, _: &MouseDownEvent, w, cx| {
                cx.stop_propagation();
                this.go_forward(&GoForward, w, cx);
            }),
        )
    }
}

/// Scrolls the list only along the axis of the gesture: a sideways swipe on a touchpad is back
/// or forward (#70), and without this GPUI turns it into a scroll down a list that only scrolls
/// vertically.
pub(super) fn sideways_is_not_down(mut list: gpui::UniformList) -> gpui::UniformList {
    list.style().restrict_scroll_to_axis = Some(true);
    list
}
