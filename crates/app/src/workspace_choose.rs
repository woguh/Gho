//! The bar under the panes while Gho picks files for another program (`choose.rs`): the name, the
//! file type, Open and Cancel.

use gpui::{
    AnyElement, ClickEvent, Context, Entity, MouseButton, Subscription, Window, div, prelude::*,
};
use rust_i18n::t;

use super::Workspace;
use crate::a11y::A11yExt as _;
use crate::assets::Icon;
use crate::choose::{self, Choosing, Typed};
use crate::net_dialog::{button, field};
use crate::text_input::{InputEvent, TextInput};
use crate::theme;

/// More selected files than this show as a count.
const NAMED: usize = 12;

pub(super) struct ChooseBar {
    name: Entity<TextInput>,
    /// The name was typed, so it counts and not the selection.
    typed: bool,
    /// The selection last put in the box.
    seen: String,
    types_open: bool,
    _input: Subscription,
}

pub(super) fn bar_height() -> gpui::Pixels {
    theme::h_ctl() + theme::s_24()
}

impl ChooseBar {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Workspace>) -> Option<Self> {
        let name = cx.try_global::<Choosing>()?.ask.name.clone();
        let input = cx.new(|cx| {
            let mut input = TextInput::new("", cx);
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

    pub(super) fn render_choose_bar(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let bar = self.choose_bar.as_ref()?;
        let choosing = cx.global::<Choosing>();
        let (label, ok) = (choosing.ask.name_text(), choosing.ask.ok_text());
        let kind = choosing
            .ask
            .types
            .get(choosing.type_ix)
            .map(|t| t.1.clone());
        let message = choosing.message.clone();
        let types_open = bar.types_open;
        Some(
            div()
                .id("choose-bar")
                .debug_selector(|| "choose-bar".to_owned())
                .a11y(gpui::Role::Toolbar, ok.clone())
                .relative()
                .flex_none()
                .h(bar_height())
                .px(theme::s_16())
                .pb(theme::s_8())
                .flex()
                .items_center()
                .gap(theme::s_12())
                .child(
                    div()
                        .flex_none()
                        .text_size(theme::fs_12())
                        .text_color(theme::text_muted())
                        .child(label),
                )
                .child(
                    field(&bar.name, window, cx)
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden(),
                )
                .children(message.map(|text| {
                    div()
                        .flex_none()
                        .max_w(theme::scaled_px(280.))
                        .truncate()
                        .text_size(theme::fs_12())
                        .text_color(theme::danger())
                        .child(text)
                }))
                .children(kind.map(|kind| {
                    theme::soft_button(
                        div()
                            .id("choose-type")
                            .a11y_combo(kind.clone(), types_open)
                            .flex_none()
                            .max_w(theme::scaled_px(240.))
                            .h(theme::h_ctl())
                            .px(theme::s_12())
                            .flex()
                            .items_center()
                            .gap(theme::s_8())
                            .rounded(theme::r_8())
                            .cursor_pointer(),
                    )
                    .child(div().min_w_0().truncate().child(kind))
                    .child(
                        gpui::svg()
                            .path(Icon::ChevronRight.path())
                            .with_transformation(gpui::Transformation::rotate(gpui::percentage(
                                0.75,
                            )))
                            .size(theme::icon_sm())
                            .flex_none()
                            .text_color(theme::text_muted()),
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        if let Some(bar) = &mut this.choose_bar {
                            bar.types_open = !bar.types_open;
                        }
                        cx.notify();
                    }))
                }))
                .child(button("choose-ok", ok, true).flex_none().on_click(
                    cx.listener(|this, _: &ClickEvent, window, cx| this.confirm_choice(window, cx)),
                ))
                .child(
                    button("choose-cancel", t!("confirm.cancel").into_owned(), false)
                        .flex_none()
                        .on_click(|_, _, _| choose::cancel()),
                )
                .into_any_element(),
        )
    }

    /// The list of file types, over the bar.
    pub(super) fn render_choose_types(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.choose_bar.as_ref().filter(|bar| bar.types_open)?;
        let choosing = cx.global::<Choosing>();
        let current = choosing.type_ix;
        let types: Vec<String> = choosing.ask.types.iter().map(|t| t.1.clone()).collect();
        let list = div()
            .id("choose-types")
            .a11y(gpui::Role::ListBox, t!("choose.types"))
            .occlude()
            .absolute()
            .right(theme::s_16())
            .bottom(bar_height())
            .w(theme::scaled_px(300.))
            .max_h(theme::scaled_px(320.))
            .overflow_y_scroll()
            .p(theme::s_4())
            .rounded(theme::r_12())
            .bg(theme::overlay())
            .shadow(theme::elev_float())
            .children(types.into_iter().enumerate().map(|(ix, name)| {
                div()
                    .id(("choose-type", ix))
                    .a11y(gpui::Role::ListBoxOption, name.clone())
                    .h(theme::h_ctl())
                    .px(theme::s_8())
                    .flex()
                    .items_center()
                    .rounded(theme::r_8())
                    .cursor_pointer()
                    .when(ix == current, |d| d.bg(theme::wash_strong()))
                    .hover(|s| s.bg(theme::wash()))
                    .child(div().min_w_0().truncate().child(name))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if let Some(bar) = &mut this.choose_bar {
                            bar.types_open = false;
                        }
                        choose::set_type(ix, cx);
                        cx.notify();
                    }))
            }));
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
                .child(list)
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
