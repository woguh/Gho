use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, Element, Focusable, LayoutId, ScrollHandle, SharedString, Window,
    div, point, prelude::*, px, svg,
};
use rust_i18n::t;

use super::{SettingsPage, Workspace};
use crate::a11y::A11yExt as _;
use crate::assets::Icon;
use crate::theme;

#[derive(Clone, PartialEq, Eq)]
struct Key {
    category: usize,
    title: SharedString,
}

pub(super) struct Jump {
    key: Key,
    anchor: Rc<Cell<Option<LayoutId>>>,
    pending: Rc<Cell<bool>>,
}

impl Jump {
    fn new(key: Key) -> Self {
        Self {
            key,
            anchor: Rc::default(),
            pending: Rc::new(Cell::new(true)),
        }
    }

    pub(super) fn marker(
        &self,
        scroll: ScrollHandle,
        workspace: gpui::WeakEntity<Workspace>,
    ) -> AnyElement {
        let anchor = self.anchor.clone();
        let pending = self.pending.clone();
        gpui::canvas(
            move |_, window, cx| {
                if !pending.get() {
                    return;
                }
                let Some(id) = anchor.take() else { return };
                let y = window.layout_bounds(id).top() - scroll.bounds().top();
                let offset = point(px(0.), -(y - theme::s_8()).max(px(0.)));
                pending.set(false);
                let workspace = workspace.clone();
                let scroll = scroll.clone();
                cx.defer(move |cx| {
                    let _ = workspace.update(cx, |_, cx| {
                        scroll.set_offset(offset);
                        cx.notify();
                    });
                });
            },
            |_, (), _, _| {},
        )
        .absolute()
        .size_0()
        .into_any_element()
    }
}

pub(super) struct ResultRow {
    key: Key,
    description: String,
    expand: Option<&'static str>,
    disclosure: Option<&'static str>,
}

struct Capture {
    category: usize,
    searching: bool,
    disclosure: Option<&'static str>,
    rows: Vec<ResultRow>,
    jump: Option<(Key, Rc<Cell<Option<LayoutId>>>)>,
}
thread_local! {
    static CAPTURE: RefCell<Option<Capture>> = const { RefCell::new(None) };
}

pub(super) fn collect<T>(
    searching: bool,
    jump: Option<&Jump>,
    build: impl FnOnce() -> T,
) -> (T, Vec<ResultRow>) {
    if !searching && jump.is_none() {
        return (build(), Vec::new());
    }
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            CAPTURE.with_borrow_mut(|slot| {
                slot.take();
            });
        }
    }
    let _reset = Reset;
    CAPTURE.with_borrow_mut(|slot| {
        *slot = Some(Capture {
            category: 0,
            searching,
            disclosure: None,
            rows: Vec::new(),
            jump: jump.map(|jump| (jump.key.clone(), jump.anchor.clone())),
        })
    });
    let output = build();
    let rows = CAPTURE.with_borrow_mut(|slot| slot.take().map_or_else(Vec::new, |s| s.rows));
    (output, rows)
}

pub(super) fn disclosure(id: Option<&'static str>) {
    CAPTURE.with_borrow_mut(|slot| {
        if let Some(capture) = slot {
            capture.disclosure = id;
        }
    });
}

pub(super) fn category(index: usize) {
    CAPTURE.with_borrow_mut(|slot| {
        if let Some(capture) = slot {
            capture.category = index;
        }
    });
}

pub(in crate::workspace) fn record(
    title: &SharedString,
    description: &str,
    expand: Option<&'static str>,
) -> Option<Rc<Cell<Option<LayoutId>>>> {
    CAPTURE.with_borrow_mut(|slot| {
        let c = slot.as_mut()?;
        let key = Key {
            category: c.category,
            title: title.clone(),
        };
        if c.searching && !c.rows.iter().any(|row| row.key == key) {
            c.rows.push(ResultRow {
                key: key.clone(),
                description: description.into(),
                expand,
                disclosure: c.disclosure,
            });
        }
        c.jump
            .as_ref()
            .filter(|(wanted, _)| *wanted == key)
            .map(|(_, anchor)| anchor.clone())
    })
}

pub(in crate::workspace) fn anchor(
    row: AnyElement,
    target: Option<Rc<Cell<Option<LayoutId>>>>,
) -> AnyElement {
    let Some(target) = target else { return row };
    Anchor {
        row: div()
            .bg(theme::selection())
            .rounded(theme::r_8())
            .child(row)
            .into_any_element(),
        target,
    }
    .into_any_element()
}

struct Anchor {
    row: AnyElement,
    target: Rc<Cell<Option<LayoutId>>>,
}

impl IntoElement for Anchor {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}
impl Element for Anchor {
    type RequestLayoutState = ();
    type PrepaintState = ();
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
    ) -> (LayoutId, ()) {
        let id = self.row.request_layout(window, cx);
        self.target.set(Some(id));
        (id, ())
    }
    fn prepaint(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        _: gpui::Bounds<gpui::Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.row.prepaint(window, cx);
    }
    fn paint(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        _: gpui::Bounds<gpui::Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.row.paint(window, cx);
    }
}

fn category_name(index: usize) -> String {
    match index {
        0 => t!("settings.appearance"),
        1 => t!("settings.files"),
        2 => t!("settings.startup"),
        3 => t!("settings.about"),
        4 => t!("settings.sorting"),
        5 => t!("settings.search"),
        6 => t!("settings.context_menu"),
        7 => t!("settings.shortcuts"),
        _ => unreachable!("invalid settings section"),
    }
    .into_owned()
}

fn synonyms(term: &str) -> &[&str] {
    match term {
        "translucent" | "opacity" | "glass" => &["transparen", "blur", "background"],
        "zoom" | "scaling" => &["scale", "size"],
        "startup" | "launch" | "boot" => &["start", "new windows", "open to"],
        "trash" | "undelete" => &["recycle bin", "delete"],
        "typeface" | "typography" => &["font"],
        "hotkey" | "keybind" | "keyboard" => &["shortcut"],
        "right-click" | "rightclick" => &["context menu"],
        "accent" | "colour" => &["accent", "color", "tint"],
        "cache" => &["memory", "thumbnail", "index"],
        _ => &[],
    }
}

fn matches(haystack: &str, query: &str) -> bool {
    query.split_whitespace().all(|word| {
        haystack.contains(word) || synonyms(word).iter().any(|alias| haystack.contains(alias))
    })
}

fn highlighted(text: &str, query: &str) -> AnyElement {
    let terms: Vec<_> = query.split_whitespace().collect();
    let mut line = div().flex().flex_wrap();
    let mut last = 0;
    let mut start = 0;
    while start < text.len() {
        let end = terms
            .iter()
            .filter_map(|term| {
                let end = start + term.len();
                text.get(start..end)
                    .filter(|part| part.eq_ignore_ascii_case(term))
                    .map(|_| end)
            })
            .max();
        if let Some(end) = end {
            if last < start {
                line = line.child(text[last..start].to_owned());
            }
            line = line.child(
                div()
                    .text_color(theme::signal())
                    .font_weight(theme::FW_STRONG)
                    .child(text[start..end].to_owned()),
            );
            last = end;
            start = end;
        } else {
            start += text[start..].chars().next().unwrap().len_utf8();
        }
    }
    if last < text.len() {
        line = line.child(text[last..].to_owned());
    }
    line.into_any_element()
}

pub(super) fn bar(
    page: &SettingsPage,
    searching: bool,
    padding: gpui::Pixels,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    div()
        .px(padding)
        .pt(theme::s_12())
        .flex_none()
        .child(
            div()
                .id("settings-query")
                .debug_selector(|| "settings-query".into())
                .h(theme::h_ctl())
                .px(theme::s_8())
                .rounded(theme::r_8())
                .bg(theme::card())
                .border_1()
                .border_color(theme::line())
                .flex()
                .items_center()
                .gap(theme::s_8())
                .when(crate::liquid_glass::enabled(), |d| {
                    d.relative()
                        .children(crate::liquid_glass::button(theme::r_8()))
                })
                .child(
                    svg()
                        .path(Icon::Search.path())
                        .size(theme::icon_sm())
                        .flex_none()
                        .text_color(theme::text_muted()),
                )
                .child(div().flex_1().min_w_0().child(page.search.clone()))
                .when(searching, |d| {
                    d.child(
                        div()
                            .id("clear-settings-search")
                            .a11y_button("Clear settings search")
                            .cursor_pointer()
                            .p(theme::s_4())
                            .rounded(theme::r_4())
                            .hover(|d| d.bg(theme::wash()))
                            .when(crate::liquid_glass::enabled(), |d| {
                                d.relative()
                                    .children(crate::liquid_glass::button(theme::r_4()))
                            })
                            .child(svg().path(Icon::Close.path()).size(theme::icon_sm()))
                            .on_click(cx.listener(|this, _, window, cx| {
                                if let Some(page) = &this.settings_panel {
                                    let input = page.search.clone();
                                    input.update(cx, |input, cx| input.set_text("", cx));
                                    window.focus(&input.focus_handle(cx), cx);
                                }
                                cx.notify();
                            })),
                    )
                }),
        )
        .into_any_element()
}

pub(super) fn results(
    page: &SettingsPage,
    query: &str,
    rows: Vec<ResultRow>,
    padding: gpui::Pixels,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let query = query.to_lowercase();
    let mut list = div()
        .id("settings-search-results")
        .size_full()
        .overflow_y_scroll()
        .track_scroll(&page.search_scroll)
        .px(padding)
        .py(theme::s_12())
        .flex()
        .flex_col()
        .gap(theme::s_4());
    let mut found = false;
    for (ix, row) in rows.into_iter().enumerate() {
        let category = category_name(row.key.category);
        let haystack = format!("{} {} {}", row.key.title, row.description, category).to_lowercase();
        if !matches(&haystack, &query) {
            continue;
        }
        found = true;
        let title = row.key.title.clone();
        list = list.child(
            div()
                .id(("settings-search-result", ix))
                .debug_selector({
                    let title = title.clone();
                    move || format!("settings-search-result:{title}")
                })
                .a11y_button(title.clone())
                .flex_none()
                .px(theme::s_12())
                .py(theme::s_8())
                .rounded(theme::r_8())
                .cursor_pointer()
                .hover(|d| d.bg(theme::wash()))
                .flex()
                .flex_col()
                .gap(theme::s_4())
                .child(
                    div()
                        .text_size(theme::fs_12())
                        .text_color(theme::text_muted())
                        .child(highlighted(&category, &query)),
                )
                .child(
                    div()
                        .font_weight(theme::FW_STRONG)
                        .child(highlighted(&title, &query)),
                )
                .when(!row.description.is_empty(), |d| {
                    d.child(
                        div()
                            .text_color(theme::text_muted())
                            .child(highlighted(&row.description, &query)),
                    )
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    let Some(page) = &mut this.settings_panel else {
                        return;
                    };
                    page.search.update(cx, |input, cx| input.set_text("", cx));
                    page.scroll_to_category(row.key.category);
                    page.show_advanced |= row.key.category >= super::BASIC_SETTINGS_SECTIONS;
                    if let Some(id) = row.disclosure {
                        page.expanded.insert(id);
                    }
                    if let Some(id) = row.expand {
                        page.expanded.insert(id);
                    }
                    page.search_jump = Some(Jump::new(row.key.clone()));
                    window.focus(&page.focus, cx);
                    cx.notify();
                })),
        );
    }
    if !found {
        list = list.child(
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(theme::s_12())
                .child(
                    div()
                        .font_weight(theme::FW_STRONG)
                        .child("No settings match your search."),
                )
                .child(
                    div()
                        .id("settings-search-clear")
                        .a11y_button("Clear search")
                        .px(theme::s_12())
                        .h(theme::h_ctl())
                        .flex()
                        .items_center()
                        .rounded(theme::r_8())
                        .bg(theme::wash())
                        .hover(|style| style.bg(theme::wash_strong()))
                        .cursor_pointer()
                        .child("Clear search")
                        .on_click(cx.listener(|this, _, window, cx| {
                            if let Some(page) = &this.settings_panel {
                                page.search.update(cx, |input, cx| input.set_text("", cx));
                                window.focus(&page.search.focus_handle(cx), cx);
                            }
                        })),
                ),
        );
    }
    page.wheel
        .attach(list, page.search_scroll.clone())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    #[test]
    fn search_reveals_only_the_matching_disclosure_and_card() {
        let (_, rows) = super::collect(true, None, || {
            super::category(super::super::ABOUT);
            super::disclosure(Some("more-maintenance"));
            super::record(&"Backup".into(), "", Some("backup"));
            super::disclosure(None);
            super::record(&"Updates".into(), "", Some("update"));
        });
        assert_eq!(rows[0].key.category, 3);
        assert_eq!(rows[0].disclosure, Some("more-maintenance"));
        assert_eq!(rows[0].expand, Some("backup"));
        assert_eq!(rows[1].disclosure, None);
        assert_eq!(rows[1].expand, Some("update"));
        let (_, idle) = super::collect(false, None, || {
            super::record(&"Backup".into(), "", Some("backup"));
        });
        assert!(idle.is_empty());
    }

    #[test]
    fn partial_terms_and_synonyms_are_matched() {
        assert!(super::matches(
            "background transparency appearance",
            "back opacity"
        ));
        assert!(super::matches("recycle bin file operations", "trash"));
        assert!(!super::matches("background opacity", "search shortcuts"));
    }
}
