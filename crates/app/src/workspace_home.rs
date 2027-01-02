//! Home page. Opened from the top of the sidebar and replaces the panes, like the Recycle Bin page.
//! The page itself is in `home.rs`; this handles open/close, the top bar, and yielding on navigation.

use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, Subscription, Window, div, prelude::*,
};
use rust_i18n::t;
use std::sync::Arc;

use super::Workspace;
use super::sidebar::SidebarAction;
use crate::a11y::A11yExt as _;
use crate::assets::Icon;
use crate::home::{HomeEvent, HomePage};
use crate::settings::SettingsStore;
use crate::theme;

pub(super) struct HomeView {
    view: Entity<HomePage>,
    /// Tab that owns the page.
    pub(super) owner: super::pages::Owner,
    /// Home is where the tab started (a new window or tab, or Home at startup): nothing was
    /// shown before it, so back stops here. Otherwise back closes Home and shows the folder
    /// under it, the one it was opened from.
    start: bool,
    _events: Subscription,
}

impl Workspace {
    /// Whether the active tab is showing Home.
    pub(super) fn home_open(&self) -> bool {
        self.home_page
            .as_ref()
            .is_some_and(|p| self.shows(&p.owner))
    }

    /// A new window opened for a folder another program (File Explorer) was asked to show: the
    /// folder is already loading; select what it was asked to select, or show Home / the Recycle Bin.
    pub(crate) fn show_taken_over(
        &mut self,
        target: arke_core::takeover::Target,
        select: Vec<std::sync::Arc<str>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use arke_core::takeover::Target;
        match target {
            Target::Folder(_) => {
                self.active_view()
                    .update(cx, |explorer, _| explorer.select_on_arrival(select));
            }
            Target::Home => self.open_home_as(false, true, window, cx),
            Target::RecycleBin => self.open_recycle(false, window, cx),
        }
    }

    pub(super) fn home_focus(&self, cx: &App) -> Option<gpui::FocusHandle> {
        use gpui::Focusable as _;
        self.home_page.as_ref().map(|p| p.view.focus_handle(cx))
    }

    /// Switches to the tab that already has it open, otherwise opens it in a new or the current tab.
    pub(super) fn open_home(&mut self, new_tab: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.open_home_as(new_tab, new_tab, window, cx);
    }

    pub(super) fn park_home(&mut self) {
        if let Some(page) = self.home_page.take() {
            self.parked_homes.insert(page.owner.view, page);
        }
    }

    pub(super) fn restore_home(&mut self, cx: &mut App) {
        let id = self.active_view().entity_id();
        if let Some(page) = self.parked_homes.remove(&id) {
            self.park_home();
            self.home_page = Some(page);
            // Files may have been opened in other tabs meanwhile.
            self.home_refresh(cx);
        }
    }

    pub(super) fn tab_has_home(&self, ix: usize) -> bool {
        self.tabs[ix].panes.iter().any(|pane| {
            let id = pane.view.entity_id();
            self.home_page.as_ref().is_some_and(|p| p.owner.view == id)
                || self.parked_homes.contains_key(&id)
        })
    }

    /// Each new Home tab keeps its own page, focus and scroll position.
    pub(super) fn open_home_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.park_home();
        self.open_home_as(true, true, window, cx);
    }

    /// [`Self::open_home`]; `start`: Home is where the tab starts (see [`HomeView::start`]).
    pub(super) fn open_home_as(
        &mut self,
        new_tab: bool,
        start: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let existing = self.home_page.as_ref().map(|p| p.owner.clone());
        if self.go_to_page(existing.as_ref(), window, cx) {
            return;
        }
        if new_tab {
            self.page_opener = Some(self.active_view().entity_id());
            self.insert_pane_tab(self.current_dir(cx), self.active + 1, true, true, window, cx);
        } else {
            self.clear_pages_here();
        }
        let shell = Arc::clone(&self.services.shell);
        let places = self.active_view().read(cx).places.clone();
        let shares = SettingsStore::global(cx)
            .read(cx)
            .settings
            .net_places
            .clone();
        let view = cx.new(|cx| HomePage::new(shell, places, shares, cx));
        let events = cx.subscribe_in(&view, window, Self::on_home_event);
        self.home_page = Some(HomeView {
            view,
            owner: self.owner_here(new_tab, cx),
            start,
            _events: events,
        });
        self.focus_active(window, cx);
        cx.notify();
    }

    /// Use the same navigation for card clicks and the drive menu.
    pub(super) fn home_opens_folder(
        &mut self,
        path: std::path::PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(page) = &self.home_page {
            let view = page.view.clone();
            self.on_home_event(&view, &HomeEvent::OpenFolder(path), window, cx);
        }
    }

    /// Back left a folder opened from Home in `view`'s tab: Home comes back over the folder
    /// before it, leaving other Home pages untouched.
    pub(super) fn back_to_home(
        &mut self,
        view: &Entity<crate::explorer::Explorer>,
        start: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_view().entity_id() != view.entity_id() {
            return;
        }
        self.park_home();
        self.open_home_as(false, start, window, cx);
    }

    /// Back while Home shows: Home opened over a folder closes and shows that folder again.
    /// Returns whether it did; at the start of the tab there is nothing before Home.
    pub(super) fn back_closes_home(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.home_open() || self.home_page.as_ref().is_some_and(|p| p.start) {
            return false;
        }
        self.close_home(window, cx);
        true
    }

    pub(super) fn close_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(page) = self.home_page.take() {
            self.dismiss_page(&page.owner, window, cx);
        }
    }

    /// A recent file's menu: opens it, or goes to its folder (`reveal`).
    pub(super) fn home_file(&mut self, path: &std::path::Path, reveal: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self.home_page.as_ref().map(|p| p.view.clone()) else {
            return;
        };
        if reveal {
            self.on_home_event(&view, &HomeEvent::Reveal(path.to_path_buf()), window, cx);
        } else {
            view.update(cx, |home, cx| home.open_file(path.to_path_buf(), cx));
        }
    }

    fn on_home_event(
        &mut self,
        source: &Entity<HomePage>,
        event: &HomeEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.home_open() || !self.home_page.as_ref().is_some_and(|p| &p.view == source) {
            return;
        }
        // Right click on a drive or network card: its menu, Home stays.
        if let HomeEvent::PlaceMenu { path, position } = event {
            self.open_place_menu(*position, path, 0, cx);
            return;
        }
        if let HomeEvent::RecycleMenu(position) = event {
            self.open_recycle_menu(*position, cx);
            return;
        }
        if let HomeEvent::FileMenu { path, position } = event {
            let row = |label: std::borrow::Cow<'static, str>, action| (label.into_owned().into(), action);
            let items = vec![
                row(t!("menu.open"), SidebarAction::OpenFile(path.clone())),
                row(t!("menu.choose_app"), SidebarAction::ChooseApp(path.clone())),
                row(t!("menu.open_file_location"), SidebarAction::RevealFile(path.clone())),
                row(t!("menu.copy_path"), SidebarAction::CopyDrivePath(path.clone())),
                row(t!("menu.reveal_in_explorer"), SidebarAction::FileInExplorer(path.clone())),
                row(t!("menu.properties"), SidebarAction::ItemProperties(path.clone(), false)),
            ];
            self.open_sidebar_menu(*position, items, cx);
            return;
        }
        // Middle click: a new tab in the background; Home stays.
        if let HomeEvent::OpenInNewTab(path) = event {
            self.open_in_background(path.clone(), window, cx);
            return;
        }
        if self.home_opens_elsewhere(event, window, cx) {
            return;
        }
        // Home yields and the folder opens in the same tab, even if the tab was created for Home.
        // Back from that folder brings Home back.
        let start = self.home_page.take().is_some_and(|p| p.start);
        self.focus_active(window, cx);
        let view = self.active_view().clone();
        match event {
            HomeEvent::OpenFolder(path) => {
                let path = path.clone();
                view.update(cx, |e, cx| {
                    e.navigate(path, arke_core::NavKind::New, cx);
                    e.opened_from_home(start);
                });
            }
            HomeEvent::OpenRecycle => self.open_recycle(false, window, cx),
            HomeEvent::OpenInNewTab(_)
            | HomeEvent::PlaceMenu { .. }
            | HomeEvent::RecycleMenu(_)
            | HomeEvent::FileMenu { .. } => {}
            HomeEvent::Reveal(path) => {
                let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
                    return;
                };
                let (parent, name) = (parent.to_path_buf(), name.to_string_lossy().into());
                view.update(cx, |e, cx| {
                    e.navigate_selecting(parent, arke_core::NavKind::New, Some(name), cx);
                    e.opened_from_home(start);
                });
            }
        }
    }

    /// A folder picked on Home that doesn't open under it: in a pinned tab, which keeps Home, it
    /// opens in a new tab; on Home in a tab of its own (Ctrl+T), a tab already showing it comes
    /// forward and the Home tab closes (one tab per folder). Returns whether it was handled.
    fn home_opens_elsewhere(
        &mut self,
        event: &HomeEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let (folder, select) = match event {
            HomeEvent::OpenFolder(path) => (path.clone(), Vec::new()),
            HomeEvent::Reveal(path) => match (path.parent(), path.file_name()) {
                (Some(parent), Some(name)) => (
                    parent.to_path_buf(),
                    vec![std::sync::Arc::from(name.to_string_lossy().as_ref())],
                ),
                _ => return false,
            },
            HomeEvent::OpenRecycle
            | HomeEvent::OpenInNewTab(_)
            | HomeEvent::PlaceMenu { .. }
            | HomeEvent::RecycleMenu(_)
            | HomeEvent::FileMenu { .. } => {
                return false;
            }
        };
        if self.active_pinned_elsewhere(&folder, cx) {
            let at = self.active + 1;
            self.open_folder_tab(folder.clone(), at, true, window, cx);
        } else {
            let own_tab = self.home_page.as_ref().is_some_and(|p| p.owner.own_tab());
            let Some(view) = self
                .tab_showing(&folder, cx)
                .filter(|&(tab, _)| own_tab && tab != self.active && Self::one_tab_per_folder(cx))
                .map(|(tab, pane)| self.tabs[tab].panes[pane].view.clone())
            else {
                return false;
            };
            if let Some(page) = self.home_page.take() {
                self.dismiss_page(&page.owner, window, cx);
            }
            if let Some((tab, pane)) = self.locate(&view) {
                self.activate_pane(tab, pane, window, cx);
            }
        }
        if !select.is_empty() {
            self.active_view()
                .update(cx, |e, cx| e.select_in_folder(&folder, select, cx));
        }
        true
    }

    /// Called before paint: closes Home once its tab is gone or has navigated elsewhere.
    /// Also follows drive changes.
    pub(super) fn home_follow_navigation(&mut self, cx: &mut App) {
        let mut parked = std::mem::take(&mut self.parked_homes);
        parked.retain(|_, p| self.owner_alive(&p.owner, cx));
        self.parked_homes = parked;
        let Some(page) = &self.home_page else {
            return;
        };
        if !self.owner_alive(&page.owner, cx) {
            self.home_page = None;
            return;
        }
        if !self.shows(&page.owner) {
            return;
        }
        let places = self.active_view().read(cx).places.clone();
        let shares = SettingsStore::global(cx)
            .read(cx)
            .settings
            .net_places
            .clone();
        let names = SettingsStore::global(cx)
            .read(cx)
            .settings
            .place_names
            .clone();
        let rename = self
            .sidebar_ui
            .place_rename
            .as_ref()
            .map(|r| (r.path.clone(), r.input.clone()));
        page.view.update(cx, |home, _| {
            home.set_locations(places, shares);
            home.set_names(names, rename);
        });
    }

    /// Reloads on window activation; recent files may have changed.
    pub(super) fn home_refresh(&self, cx: &mut App) {
        if let Some(page) = &self.home_page {
            page.view.update(cx, HomePage::reload);
        }
    }

    /// Recent files the Home page lists (`None` while loading or closed).
    #[cfg(test)]
    pub(crate) fn home_recent_for_test(&self, cx: &App) -> Option<Vec<std::path::PathBuf>> {
        self.home_page.as_ref()?.view.read(cx).recent_for_test()
    }

    /// Sidebar Home button. Shows as selected while open; clicking again closes it.
    pub(super) fn render_home_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let open = self.home_open();
        div()
            .id("open-home")
            .a11y(gpui::Role::Link, t!("home.title"))
            .relative()
            .flex_none()
            .h(theme::h_row())
            .mx(theme::s_8())
            .mb(theme::s_4())
            .pl(theme::s_8())
            .flex()
            .items_center()
            .gap(theme::s_8())
            .rounded(theme::r_8())
            .cursor_pointer()
            .when(open, |d| d.child(self.sidebar_highlight(std::path::Path::new(":home"))).text_color(theme::text()))
            .when(!open, |d| {
                d.text_color(theme::text_muted())
                    .hover(|s| {
                        let s = s.text_color(theme::text());
                        if crate::liquid_glass::enabled() { s } else { s.bg(theme::wash()) }
                    })
            })
            .when(crate::liquid_glass::enabled(), |d| d.relative().children(crate::liquid_glass::button(theme::r_8())))
            .map(|d| crate::icon_motion::attach(
                d, Icon::KfHome, theme::icon(), if open { theme::text() } else { theme::text_muted() }, None,
            ))
            .child(t!("home.title").into_owned())
            .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                if open {
                    this.close_home(window, cx);
                } else {
                    this.open_home(e.modifiers().control, window, cx);
                }
            }))
            // Middle click opens it in a new tab.
            .on_mouse_down(
                gpui::MouseButton::Middle,
                cx.listener(|this, _: &gpui::MouseDownEvent, window, cx| {
                    this.open_home(true, window, cx);
                }),
            )
    }

    /// Home page for the content area, or `None` when closed.
    pub(super) fn render_home_page(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let page = self.home_page.as_ref().filter(|p| self.shows(&p.owner))?;
        let top_bar = div()
            .h(theme::h_bar())
            .flex_none()
            .flex()
            .items_center()
            .gap(theme::s_2())
            .child(self.render_tab_strip(window, cx))
            .children(self.page_signal(window, cx))
            .child(crate::explorer::caption_buttons(window));
        Some(
            div()
                .id("home-page")
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                // The title row is drawn last, over the paper's edge (see `render_panes`).
                .flex_col_reverse()
                .child(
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
