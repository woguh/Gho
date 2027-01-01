//! What the window adds while Gho picks files for another program (`choose.rs`): a heading that
//! says what to choose and for which program, and a tray under the list with the file about to be
//! handed over, the file type, Open and Cancel.

use gpui::{
    AnyElement, ClickEvent, Context, Entity, Focusable as _, MouseButton, ObjectFit, SharedString,
    Subscription, Window, div, img, prelude::*,
};
use rust_i18n::t;

use super::Workspace;
use crate::a11y::A11yExt as _;
use crate::assets::Icon;
use crate::choose::{self, Choosing, Typed};
use crate::explorer::{Chosen, kind_icon_for_extension};
use crate::net_dialog::button;
use crate::text_input::{InputEvent, TextInput};
use crate::theme;

/// More selected files than this show as a count.
const NAMED: usize = 12;
/// Pictures stacked in the tray when several files are selected.
const STACK: usize = 3;

pub(super) struct ChooseBar {
    name: Entity<TextInput>,
    /// The name was typed, so it counts and not the selection.
    typed: bool,
    /// The selection last put in the box.
    seen: String,
    types_open: bool,
    _input: Subscription,
}

/// The tray with the space under it.
pub(super) fn tray_height() -> gpui::Pixels {
    theme::scaled_px(80.)
}

impl ChooseBar {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Workspace>) -> Option<Self> {
        let ask = &cx.try_global::<Choosing>()?.ask;
        let (name, label) = (ask.name.clone(), ask.name_text());
        let input = cx.new(|cx| {
            let mut input = TextInput::new(label, cx);
            input.set_text(name.clone(), cx);
            input
        });
        let events = cx.subscribe_in(&input, window, |this, _, event, window, cx| match event {
            InputEvent::Confirm => this.confirm_choice(window, cx),
            InputEvent::Cancel => choose::cancel(),
            InputEvent::Changed => {
                if let Some(bar) = &mut this.choose_bar {
                    bar.typed = true;
                }
                cx.global_mut::<Choosing>().message = None;
                cx.notify();
            }
        });
        Some(Self {
            typed: !name.is_empty(),
            name: input,
            seen: String::new(),
            types_open: false,
            _input: events,
        })
    }
}

impl Workspace {
    /// The files (or folders) selected in the list on screen.
    fn chosen(&self, cx: &gpui::App) -> Vec<std::path::PathBuf> {
        if self.page_shown() {
            return Vec::new();
        }
        let folders = cx.global::<Choosing>().ask.folders();
        self.active_view()
            .read(cx)
            .menu_targets()
            .into_iter()
            .filter(|(_, dir)| *dir == folders)
            .map(|(path, _)| path)
            .collect()
    }

    /// The folder on screen.
    fn choosing_in(&self, cx: &gpui::App) -> Option<std::path::PathBuf> {
        if self.page_shown() {
            return None;
        }
        self.active_view()
            .read(cx)
            .display_path()
            .map(std::path::Path::to_path_buf)
    }

    /// Keeps the name in step with the selection.
    pub(super) fn sync_choose_bar(&mut self, cx: &mut Context<Self>) {
        if self.choose_bar.is_none() {
            return;
        }
        let mut chosen = self.chosen(cx);
        if chosen.is_empty() && cx.global::<Choosing>().ask.folders() {
            chosen.extend(self.choosing_in(cx));
        }
        let name = |p: &std::path::PathBuf| {
            p.file_name()
                .unwrap_or(p.as_os_str())
                .to_string_lossy()
                .into_owned()
        };
        let text = match &chosen[..] {
            [] => String::new(),
            [one] => name(one),
            some if some.len() <= NAMED => some
                .iter()
                .map(|p| format!("\"{}\"", name(p)))
                .collect::<Vec<_>>()
                .join(" "),
            many => t!("choose.count", count = many.len()).into_owned(),
        };
        let Some(bar) = &mut self.choose_bar else {
            return;
        };
        if bar.seen != text {
            bar.seen.clone_from(&text);
            bar.typed = false;
            bar.name.update(cx, |input, cx| input.set_text(text, cx));
            cx.global_mut::<Choosing>().message = None;
        }
    }

    /// Open: what was typed, else what is selected.
    pub(crate) fn confirm_choice(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(bar) = &self.choose_bar else { return };
        if bar.typed {
            let names = choose::typed_names(bar.name.read(cx).text());
            if !names.is_empty() {
                self.confirm_typed(names, window, cx);
                return;
            }
        }
        let chosen = self.chosen(cx);
        if !chosen.is_empty() {
            choose::pick(chosen, cx);
            return;
        }
        if cx.global::<Choosing>().ask.folders() {
            match self.choosing_in(cx) {
                Some(folder) => choose::pick(vec![folder], cx),
                None => choose::say(t!("choose.no_folder").into_owned(), cx),
            }
            return;
        }
        // A folder is selected: Open goes into it, as in Windows' dialog.
        let view = self.active_view().clone();
        let targets = if self.page_shown() {
            Vec::new()
        } else {
            view.read(cx).menu_targets()
        };
        if let [(folder, true)] = &targets[..] {
            let folder = folder.clone();
            view.update(cx, |v, cx| v.navigate(folder, arke_core::NavKind::New, cx));
        } else {
            choose::say(t!("choose.no_file").into_owned(), cx);
        }
    }

    fn confirm_typed(&self, names: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let folder = self.choosing_in(cx);
        // "%USERPROFILE%" too, as in the path bar.
        let names: Vec<_> = names.iter().map(|n| self.services.shell.expand_env(n)).collect();
        let look = cx
            .background_executor()
            .spawn(async move { choose::look_up(names, folder.as_deref()) });
        cx.spawn_in(window, async move |this, cx| {
            let found = look.await;
            let _ = this.update_in(cx, |this, window, cx| match found {
                Typed::Files(files) if !cx.global::<Choosing>().ask.folders() => {
                    choose::pick(files, cx);
                }
                Typed::Folder(folder) if cx.global::<Choosing>().ask.folders() => {
                    choose::pick(vec![folder], cx);
                }
                Typed::Folder(folder) => {
                    if let Some(bar) = &mut this.choose_bar {
                        bar.typed = false;
                        bar.name.update(cx, |input, cx| input.set_text("", cx));
                    }
                    this.navigate_active(folder, window, cx);
                }
                Typed::Files(files) => {
                    let name = files.first().map_or_default(|f| f.display().to_string());
                    choose::say(t!("choose.missing", name = name).into_owned(), cx);
                }
                Typed::Missing(name) => {
                    choose::say(t!("choose.missing", name = name).into_owned(), cx);
                }
            });
        })
        .detach();
    }

    /// What to choose and for which program, where the tabs are otherwise. With a second tab open
    /// (a folder opened with the middle button) the tabs show.
    pub(super) fn render_choose_heading(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.choose_bar.as_ref().filter(|_| self.tabs.len() == 1)?;
        let choosing = cx.global::<Choosing>();
        let heading = choosing.ask.heading();
        let choose::Asker { name, icon } = choosing.asker.clone();
        Some(
            super::drag_area("choose-heading", cx)
                .debug_selector(|| "choose-heading".to_owned())
                .flex_1()
                .min_w_0()
                .h_full()
                .pl(theme::s_16())
                .pr(theme::s_12())
                .flex()
                .items_center()
                .gap(theme::s_6())
                .text_size(theme::fs_15())
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_weight(theme::FW_STRONG)
                        .child(heading),
                )
                .children(name.map(|name| {
                    let mut asker = div();
                    // In a narrow window the program's name gives way first.
                    asker.style().flex_shrink = Some(1000.);
                    asker
                        .flex()
                        .min_w_0()
                        .items_center()
                        .gap(theme::s_6())
                        .text_color(theme::text_muted())
                        .child(t!("choose.for").into_owned())
                        .children(icon.map(|icon| {
                            img(icon).size(theme::s_20()).flex_none().object_fit(ObjectFit::Contain)
                        }))
                        .child(div().min_w_0().truncate().child(name))
                }))
                .into_any_element(),
        )
    }

    /// `page` with the tray under it, as wide as the page's paper.
    pub(super) fn over_choose_tray(
        &self,
        page: AnyElement,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(tray) = self.render_choose_tray(window, cx) else {
            return page;
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(div().flex().flex_1().min_h_0().w_full().child(page))
            .child(tray)
            .into_any_element()
    }

    /// What is about to be handed over: its picture, name and size, then the file type and the
    /// two buttons.
    #[allow(clippy::too_many_lines, reason = "the tray reads from left to right")]
    fn render_choose_tray(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let bar = self.choose_bar.as_ref()?;
        let choosing = cx.global::<Choosing>();
        let (folders, several) = (choosing.ask.folders(), choosing.ask.several());
        let ok = choosing.ask.ok_text();
        let message = choosing.message.clone();
        let chosen = if self.page_shown() {
            Chosen::default()
        } else {
            let view = self.active_view().clone();
            view.update(cx, |view, cx| view.chosen(folders, STACK, cx))
        };
        let typed = bar.typed.then(|| bar.name.read(cx).text().trim().to_owned());
        let typed = typed.filter(|text| !text.is_empty());
        let too_many = typed.is_none() && chosen.count > 1 && !several;
        let ready = typed.is_some()
            || (chosen.count > 0 && !too_many)
            || if folders { self.choosing_in(cx).is_some() } else { self.folder_selected(cx) };

        let hint = if folders {
            t!("choose.hint_folder")
        } else if several {
            t!("choose.hint_files")
        } else {
            t!("choose.hint_file")
        };
        let detail: SharedString = match (&chosen.first[..], &typed) {
            (_, Some(_)) => hint.into_owned().into(),
            ([], None) => match self.choosing_in(cx).filter(|_| folders) {
                Some(folder) => folder.display().to_string().into(),
                None => hint.into_owned().into(),
            },
            ([one], None) if folders => one.path.display().to_string().into(),
            ([one], None) => {
                let kind = arke_core::format::type_label(&one.entry);
                format!("{kind}, {}", arke_core::format::format_size(chosen.bytes)).into()
            }
            (_, None) => {
                let count = t!(
                    if folders { "choose.count_folders" } else { "choose.count" },
                    count = arke_core::format::format_count(chosen.count)
                );
                if folders {
                    count.into_owned().into()
                } else {
                    format!("{count}, {}", arke_core::format::format_size(chosen.bytes)).into()
                }
            }
        };
        let wrong = message.or_else(|| too_many.then(|| t!("choose.only_one").into_owned().into()));
        let focused = bar.name.focus_handle(cx).is_focused(window);
        let input = bar.name.clone();
        let slot = self.render_choose_slot(&chosen, typed.as_deref(), cx);
        let name = div()
            .id("choose-name")
            .debug_selector(|| "choose-name".to_owned())
            .flex()
            .flex_1()
            .min_w(theme::scaled_px(140.))
            .h_full()
            .items_center()
            .gap(theme::s_12())
            .p(theme::s_6())
            .rounded(theme::r_8())
            .border_1()
            .border_color(if focused { theme::signal_line() } else { theme::clear() })
            .when(focused, |d| d.bg(theme::wash()))
            .when(!focused, |d| d.hover(|s| s.bg(theme::wash())))
            .cursor_text()
            // Anywhere beside the text: the box is one field.
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                let focus = input.focus_handle(cx);
                if !focus.is_focused(window) {
                    window.focus(&focus, cx);
                    window.prevent_default();
                }
            })
            .child(slot)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(theme::s_2())
                    .child(
                        div()
                            .w_full()
                            .overflow_hidden()
                            .font_weight(theme::FW_STRONG)
                            .child(bar.name.clone()),
                    )
                    .child(
                        div()
                            .id("choose-detail")
                            .when(wrong.is_some(), |d| {
                                d.a11y(gpui::Role::Status, wrong.clone().unwrap_or_default())
                            })
                            .w_full()
                            .truncate()
                            .text_size(theme::fs_12())
                            .text_color(if wrong.is_some() {
                                theme::danger()
                            } else {
                                theme::text_muted()
                            })
                            .child(wrong.unwrap_or(detail)),
                    ),
            );
        let tall = theme::scaled_px(36.);
        let open = button("choose-ok", ok.clone(), ready)
            .debug_selector(|| "choose-ok".to_owned())
            .flex_none()
            .h(tall)
            .min_w(theme::scaled_px(88.))
            .justify_center()
            .font_weight(theme::FW_STRONG)
            .a11y_disabled(!ready)
            .when(!ready, |d| d.text_color(theme::text_disabled()))
            .on_click(
                cx.listener(|this, _: &ClickEvent, window, cx| this.confirm_choice(window, cx)),
            );
        let cancel = button("choose-cancel", t!("confirm.cancel").into_owned(), false)
            .flex_none()
            .h(tall)
            .min_w(theme::scaled_px(88.))
            .justify_center()
            .on_click(|_, _, _| choose::cancel());
        Some(
            div()
                .id("choose-bar")
                .debug_selector(|| "choose-bar".to_owned())
                .a11y(gpui::Role::Toolbar, ok)
                .flex_none()
                .h(tray_height() - theme::s_8())
                .mr(theme::s_8())
                .mb(theme::s_8())
                .p(theme::s_6())
                .pr(theme::s_12())
                .flex()
                .items_center()
                .gap(theme::s_8())
                .rounded(theme::r_12())
                .bg(theme::paper())
                .shadow(theme::elev_2())
                .child(name)
                .children(self.render_choose_type(cx))
                .child(open)
                .child(cancel)
                .into_any_element(),
        )
    }

    /// Whether Open would go into the one folder that is selected.
    fn folder_selected(&self, cx: &gpui::App) -> bool {
        !self.page_shown()
            && matches!(self.active_view().read(cx).menu_targets()[..], [(_, true)])
    }

    /// Where the chosen file lands: an empty place, its picture, or the first few in a stack.
    fn render_choose_slot(
        &self,
        chosen: &Chosen,
        typed: Option<&str>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let side = theme::scaled_px(44.);
        let step = theme::scaled_px(10.);
        let slot = div().flex_none().size(side).flex().items_center().justify_center();
        if let Some(typed) = typed {
            let ending = std::path::Path::new(typed)
                .extension()
                .map(|e| e.to_string_lossy().to_lowercase());
            if let Some(ending) = ending {
                let kind = arke_core::filetype::kind_for_extension(&ending);
                return slot
                    .child(kind_icon_for_extension(kind, &ending, side * 0.8))
                    .into_any_element();
            }
        } else if chosen.first.is_empty() {
            let folder = self
                .choosing_in(cx)
                .filter(|_| cx.global::<Choosing>().ask.folders());
            if let Some(folder) = folder {
                let look = crate::folder_look::shown(&folder, cx);
                return slot.child(look.draw(side * 0.8)).into_any_element();
            }
        } else {
            let behind = chosen.first.len() - 1;
            // The first in front; the others look out to its right.
            let stack = chosen.first.iter().enumerate().rev().map(|(ix, item)| {
                let card = div()
                    .size(side)
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(theme::r_8())
                    .when(behind > 0, |d| {
                        d.bg(theme::overlay()).shadow(theme::elev_thumb())
                    })
                    .child(item.draw(side, cx));
                let id = gpui::ElementId::Name(format!("chosen {}", item.path.display()).into());
                div()
                    .absolute()
                    .top_0()
                    .left(step * ix as f32)
                    // It comes down from the list.
                    .child(crate::motion::appear(card, id, 0., -crate::motion::SLIDE))
            });
            return div()
                .flex_none()
                .relative()
                .h(side)
                .w(side + step * behind as f32)
                .children(stack.collect::<Vec<_>>())
                .into_any_element();
        }
        slot.rounded(theme::r_8())
            .border_1()
            .border_dashed()
            .border_color(theme::line_strong())
            .into_any_element()
    }

    /// The file type, with the list of them over it while that is open.
    fn render_choose_type(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.choose_bar.as_ref()?.types_open;
        let choosing = cx.global::<Choosing>();
        let types = &choosing.ask.types;
        let name = choose::type_name(&types.get(choosing.type_ix)?.1).to_owned();
        let label = div().min_w_0().truncate().child(name.clone());
        let base = div()
            .id("choose-type")
            .debug_selector(|| "choose-type".to_owned())
            .h(theme::scaled_px(36.))
            .max_w(theme::scaled_px(200.))
            .px(theme::s_12())
            .flex()
            .items_center()
            .gap(theme::s_8())
            .rounded(theme::r_8())
            .text_color(theme::text_muted());
        // Nothing to choose from: only says why other files aren't listed.
        if types.len() < 2 {
            return Some(base.child(label).into_any_element());
        }
        let button = base
            .a11y_combo(name, open)
            .cursor_pointer()
            .hover(|s| s.bg(theme::wash_strong()).text_color(theme::text()))
            .when(open, |d| d.bg(theme::wash_strong()).text_color(theme::text()))
            .child(label)
            .child(
                gpui::svg()
                    .path(Icon::ChevronRight.path())
                    .with_transformation(gpui::Transformation::rotate(gpui::percentage(0.75)))
                    .size(theme::icon_sm())
                    .flex_none()
                    .text_color(theme::text_muted()),
            )
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                if let Some(bar) = &mut this.choose_bar {
                    bar.types_open = !bar.types_open;
                }
                cx.notify();
            }));
        Some(
            div()
                .relative()
                .flex_shrink_1()
                .min_w_0()
                .child(button)
                .children(open.then(|| Self::render_choose_types(cx)))
                .into_any_element(),
        )
    }

    /// The file types, each with its endings, over the button.
    fn render_choose_types(cx: &mut Context<Self>) -> AnyElement {
        let choosing = cx.global::<Choosing>();
        let current = choosing.type_ix;
        let rows: Vec<(String, String)> = choosing
            .ask
            .types
            .iter()
            .map(|(patterns, name)| {
                (choose::type_name(name).to_owned(), choose::type_endings(patterns))
            })
            .collect();
        let list = div()
            .id("choose-types")
            .debug_selector(|| "choose-types".to_owned())
            .a11y(gpui::Role::ListBox, t!("choose.types"))
            .occlude()
            .absolute()
            .right_0()
            .bottom(theme::scaled_px(36.) + theme::s_12())
            .w(theme::scaled_px(320.))
            .max_h(theme::scaled_px(320.))
            .overflow_y_scroll()
            .p(theme::s_4())
            .rounded(theme::r_12())
            .bg(theme::overlay())
            .shadow(theme::elev_float())
            .children(rows.into_iter().enumerate().map(|(ix, (name, endings))| {
                let mark = gpui::svg()
                    .path(Icon::Check.path())
                    .size(theme::icon_sm())
                    .flex_none()
                    .text_color(if ix == current { theme::signal() } else { theme::clear() });
                div()
                    .id(("choose-type", ix))
                    .a11y(gpui::Role::ListBoxOption, name.clone())
                    .aria_selected(ix == current)
                    .h(theme::h_ctl())
                    .px(theme::s_8())
                    .flex()
                    .items_center()
                    .gap(theme::s_8())
                    .rounded(theme::r_8())
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::wash_strong()))
                    .child(mark)
                    .child(div().flex_none().max_w(theme::scaled_px(190.)).truncate().child(name))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_right()
                            .text_size(theme::fs_12())
                            .text_color(theme::text_subtle_raised())
                            .child(endings),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if let Some(bar) = &mut this.choose_bar {
                            bar.types_open = false;
                        }
                        choose::set_type(ix, cx);
                        cx.notify();
                    }))
            }));
        // Over the veil (`render_choose_veil`), which is drawn in the window itself.
        gpui::deferred(list).with_priority(1).into_any_element()
    }

    /// Under the open list of file types: a press anywhere else closes it.
    pub(super) fn render_choose_veil(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.choose_bar.as_ref().filter(|bar| bar.types_open)?;
        Some(
            div()
                .id("choose-types-veil")
                .occlude()
                .absolute()
                .inset_0()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        if let Some(bar) = &mut this.choose_bar {
                            bar.types_open = false;
                        }
                        cx.notify();
                    }),
                )
                .into_any_element(),
        )
    }

    /// Esc that nothing else took.
    pub(super) fn choose_escape(&mut self, cx: &mut Context<Self>) {
        match &mut self.choose_bar {
            Some(bar) if bar.types_open => {
                bar.types_open = false;
                cx.notify();
            }
            Some(_) => choose::cancel(),
            None => {}
        }
    }

    #[cfg(test)]
    pub(crate) fn choose_name_for_test(&self, cx: &gpui::App) -> Option<String> {
        Some(self.choose_bar.as_ref()?.name.read(cx).text().to_owned())
    }
}
