//! Recycle Bin page. Opened from its row in the sidebar's pinned list; replaces the panes, like Settings.
//! The page itself is in `recycle_bin.rs`; this handles open/close, the top bar, and yielding on navigation.

use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, MouseButton, MouseDownEvent, Subscription,
    Window, div, prelude::*,
};
use rust_i18n::t;

use super::Workspace;
use super::sidebar::SidebarAction;
use crate::a11y::A11yExt as _;
use crate::assets::Icon;
use crate::recycle_bin::{RecycleBin, RecycleEvent};
use crate::settings::SettingsStore;
use crate::theme;

pub(super) struct RecyclePage {
    view: Entity<RecycleBin>,
    /// Tab that owns the page.
    pub(super) owner: super::pages::Owner,
    _events: Subscription,
}

impl Workspace {
    /// Whether the active tab is showing the Recycle Bin.
    pub(super) fn recycle_open(&self) -> bool {
        self.recycle_page
            .as_ref()
            .is_some_and(|p| self.shows(&p.owner))
    }

    /// Switches to the tab that already has it open, otherwise opens it in a new or the current tab.
    pub(super) fn open_recycle(
        &mut self,
        new_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let existing = self.recycle_page.as_ref().map(|p| p.owner.clone());
        if self.go_to_page(existing.as_ref(), window, cx) {
            return;
        }
        if new_tab {
            self.open_page_tab(window, cx);
        } else {
            self.clear_pages_here();
        }
        let view = cx.new(|cx| RecycleBin::new(&self.services, window, cx));
        let events = cx.subscribe_in(&view, window, Self::on_recycle_event);
        self.recycle_page = Some(RecyclePage {
            view,
            owner: self.owner_here(new_tab, cx),
            _events: events,
        });
        cx.notify();
    }

    /// "Empty Recycle Bin" from a menu: shows the page, which asks before deleting.
    pub(super) fn empty_recycle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_recycle(false, window, cx);
        if let Some(page) = &self.recycle_page {
            page.view.update(cx, RecycleBin::ask_empty);
        }
    }

    /// The menu of the Recycle Bin's card on Home, where it isn't in the sidebar.
    pub(super) fn open_recycle_menu(&mut self, position: gpui::Point<gpui::Pixels>, cx: &mut Context<Self>) {
        let items = vec![
            (t!("menu.open").into_owned().into(), SidebarAction::OpenRecycle),
            (t!("sidebar.open_in_new_tab").into_owned().into(), SidebarAction::OpenRecycleInNewTab),
            (t!("sidebar.add_favorite").into_owned().into(), SidebarAction::SetRecyclePinned(true)),
            (t!("recycle.empty_bin").into_owned().into(), SidebarAction::EmptyRecycle),
        ];
        self.open_sidebar_menu(position, items, cx);
    }

    pub(super) fn recycle_focus(&self, cx: &App) -> Option<gpui::FocusHandle> {
        use gpui::Focusable as _;
        self.recycle_page.as_ref().map(|p| p.view.focus_handle(cx))
    }

    /// What failed on the Recycle Bin page, if that is on screen.
    pub(super) fn recycle_failure(&self, cx: &App) -> Option<crate::explorer::Failure> {
        let page = self.recycle_page.as_ref().filter(|_| self.recycle_open())?;
        page.view.read(cx).failure(&page.view)
    }

    pub(super) fn close_recycle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(page) = self.recycle_page.take() {
            self.dismiss_page(&page.owner, window, cx);
        }
    }

    fn on_recycle_event(
        &mut self,
        _: &Entity<RecycleBin>,
        event: &RecycleEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            RecycleEvent::Close => self.close_recycle(window, cx),
            RecycleEvent::Changed => self.refresh_disk_space(cx),
            RecycleEvent::OpenFolder(path) => {
                self.close_recycle(window, cx);
                let path = path.clone();
                self.active_view().update(cx, |explorer, cx| {
                    explorer.navigate(path, arke_core::NavKind::New, cx);
                });
            }
        }
    }

    /// Called before paint: closes the page once its tab is gone or has navigated elsewhere.
    pub(super) fn recycle_follow_navigation(&mut self, cx: &App) {
        let Some(page) = &self.recycle_page else {
            return;
        };
        if !self.owner_alive(&page.owner, cx) {
            self.recycle_page = None;
        }
    }

    /// Reloads on window activation; another program may have changed the bin.
    pub(super) fn recycle_refresh(&self, cx: &mut App) {
        if let Some(page) = &self.recycle_page {
            page.view.update(cx, RecycleBin::reload);
        }
    }

    #[cfg(test)]
    pub(crate) fn recycle_for_test(&self) -> Option<Entity<RecycleBin>> {
        self.recycle_page.as_ref().map(|page| page.view.clone())
    }

    #[cfg(test)]
    pub(crate) fn open_recycle_for_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_recycle(false, window, cx);
    }

    #[cfg(test)]
    pub(crate) fn close_recycle_for_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_recycle(window, cx);
    }

    /// Pinned Recycle Bin shortcut, laid out as a tile or row.
    pub(super) fn render_recycle_favorite(&self, tile: bool, cx: &mut Context<Self>) -> AnyElement {
        let open = self.recycle_open();
        let settings = &SettingsStore::global(cx).read(cx).settings;
        let size = if tile {
            settings.sidebar_size()
        } else {
            settings.sidebar_row_size()
        };
        let menu = vec![
            (t!("menu.open").into_owned().into(), SidebarAction::OpenRecycle),
            (
                t!("sidebar.open_in_new_tab").to_string().into(),
                SidebarAction::OpenRecycleInNewTab,
            ),
            (
                if tile {
                    t!("sidebar.move_to_list")
                } else {
                    t!("sidebar.move_to_tiles")
                }
                .into_owned()
                .into(),
                SidebarAction::SetRecycleTile(!tile),
            ),
            (
                t!("sidebar.remove_favorite").to_string().into(),
                SidebarAction::SetRecyclePinned(false),
            ),
            (t!("recycle.empty_bin").into_owned().into(), SidebarAction::EmptyRecycle),
        ];
        div()
            .id("open-recycle")
            .a11y(gpui::Role::TreeItem, t!("recycle.title"))
            .aria_selected(open)
            .flex()
            .flex_none()
            .items_center()
            .when(tile, |d| d.min_h(size + theme::scaled_px(36.)).flex_col().pt(theme::s_8()).pb(theme::s_6()).gap(theme::s_4()).px(theme::s_2()).text_size(theme::fs_12()))
            .when(!tile, |d| d.h(theme::h_row().max(size + theme::s_8())).gap(theme::s_8()).px(theme::s_8()))
            .rounded(theme::r_8())
            .cursor_pointer()
            // Shown in the active tab: marked like the current folder in the tree above.
            .relative()
            .when(open, |d| d.child(self.sidebar_highlight(std::path::Path::new(":recycle"))))
            .when(!open && !crate::liquid_glass::enabled(), |d| d.hover(|s| s.bg(theme::wash())))
            .when(crate::liquid_glass::enabled(), |d| d.relative().children(crate::liquid_glass::shortcut_hover(theme::r_8())))
            .map(|d| crate::icon_motion::attach(d, Icon::Trash, size, theme::text_muted(), None))
            .child(
                div()
                    .when(!tile, |d| d.flex_1())
                    .max_w_full()
                    .min_w_0()
                    .truncate()
                    .child(t!("recycle.title").into_owned()),
            )
            .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                this.open_recycle(e.modifiers().control, window, cx);
            }))
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    this.open_recycle(true, window, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    this.open_sidebar_menu(e.position, menu.clone(), cx);
                }),
            )
            .into_any_element()
    }

    /// Settings changes repaint the workspace, so no notify is needed.
    pub(super) fn set_recycle_pinned(pinned: bool, cx: &mut App) {
        SettingsStore::global(cx).update(cx, |s, cx| s.update(|st| st.recycle_pinned = pinned, cx));
    }

    /// Recycle Bin page for the content area, or `None` when closed.
    pub(super) fn render_recycle_page(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let page = self
            .recycle_page
            .as_ref()
            .filter(|p| self.shows(&p.owner))?;
        page.view.update(cx, |view, cx| {
            view.set_pane_width(self.panes_width_hint(), cx);
        });
        let pinned = SettingsStore::global(cx).read(cx).settings.recycle_pinned;
        let top_bar = div()
            .h(theme::h_bar())
            .flex_none()
            .flex()
            .items_center()
            .gap(theme::s_2())
            .child(self.render_tab_strip(window, cx))
            // Unpinned from the sidebar: offer to pin it back.
            .when(!pinned, |d| {
                d.child(crate::explorer::ghost_button(
                    "recycle-pin",
                    Icon::Pin,
                    true,
                    t!("sidebar.add_favorite"),
                    |_: &ClickEvent, _: &mut Window, cx: &mut App| Self::set_recycle_pinned(true, cx),
                ))
            })
            .children(self.page_signal(window, cx))
            .child(crate::explorer::caption_buttons(window));
        Some(
            div()
                .id("recycle-page")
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
                            self.page_swap
                                .apply(div(), window)
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_h_0()
                                .child(page.view.clone()),
                        ),
                )
                .child(top_bar)
                .into_any_element(),
        )
    }
}
