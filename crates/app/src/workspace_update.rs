//! Settings > About > Updates: automatic check frequency, current state and the next action.
//! Also the "update available" badge on the sidebar Settings entry. Logic lives in `update.rs`.

use std::borrow::Cow;

use gpui::{
    AnimationExt as _, AnyElement, App, ClickEvent, Context, SharedString, Window, div, prelude::*,
    svg,
};
use rust_i18n::t;

use super::Workspace;
use super::settings_panel::{card, row, segmented_with, set};
use crate::a11y::A11yExt as _;
use crate::assets::Icon;
use crate::{build_info, old_install};
use crate::settings::{Settings, UpdateCheckSchedule};
use crate::theme;
use crate::update::{self, UpdateState};

/// The rows of the Updates card: where things stand with the next step, and how often to look.
pub(super) fn update_rows(s: &Settings, cx: &mut Context<Workspace>) -> Vec<AnyElement> {
    let muted = theme::text_subtle();
    // Scoop or winget owns the exe: channels and checks don't apply, point at its command instead.
    if let Some(manager) = update::package_manager() {
        let text = t!(
            "update.managed",
            manager = manager.name(),
            command = manager.update_command()
        );
        return vec![status_row(text.into_owned(), muted, None)];
    }
    let frequency = card(
        t!("update.frequency"),
        None,
        segmented_with(
            "update-schedule",
            &[
                (UpdateCheckSchedule::Daily, t!("update.daily")),
                (UpdateCheckSchedule::Weekly, t!("update.weekly")),
                (UpdateCheckSchedule::Off, t!("update.off")),
            ],
            s.update_schedule(),
            |schedule, cx| {
                set(cx, |st| {
                    st.update_auto = false;
                    st.update_check_schedule = Some(schedule);
                });
                if schedule != UpdateCheckSchedule::Off {
                    update::auto_check(cx);
                }
            },
        ),
    );
    let status = if build_info::RELEASES_REPO.is_empty() {
        status_row(t!("update.no_source").into_owned(), muted, None)
    } else {
        status(s, UpdateState::get(cx), cx.weak_entity())
    };
    let mut rows = vec![status, frequency];
    rows.extend(old_install_row(cx));
    rows
}

/// The old copy in Program Files, while there is one (`old_install.rs`).
fn old_install_row(cx: &App) -> Option<AnyElement> {
    let (desc, action) = match old_install::State::get(cx) {
        old_install::State::None => return None,
        old_install::State::Removing => (t!("old_install.removing"), None),
        old_install::State::Found => (t!("old_install.row_desc"), Some(())),
        old_install::State::Failed => (t!("old_install.failed"), Some(())),
    };
    Some(card(
        t!("old_install.row"),
        Some(desc),
        action.map_or_else(
            || div().into_any_element(),
            |()| remove_old_button("old-install-row-remove", false),
        ),
    ))
}

fn remove_old_button(id: &'static str, primary: bool) -> AnyElement {
    button(id, t!("old_install.remove"), primary, |_, _, cx| {
        old_install::remove(cx);
    })
}

/// Corner card after Gho moved out of Program Files, offering to remove the old copy. Closing it
/// is for good; Settings › About › Updates keeps the offer. Waits its turn behind an update.
pub(super) fn old_install_notice(cx: &mut Context<Workspace>) -> Option<AnyElement> {
    let dismissed = crate::settings::SettingsStore::global(cx)
        .read(cx)
        .settings
        .old_install_dismissed;
    if dismissed || super::welcome::welcome_due(cx) || crate::choose::active(cx) {
        return None;
    }
    let (body, offer) = match old_install::State::get(cx) {
        old_install::State::None => return None,
        old_install::State::Removing => (t!("old_install.removing"), false),
        old_install::State::Found => (t!("old_install.body"), true),
        old_install::State::Failed => (t!("old_install.failed"), true),
    };
    let actions = offer
        .then(|| remove_old_button("old-install-remove", true))
        .into_iter()
        .collect();
    Some(notice_card(
        "old-install-notice",
        "old-install-close",
        t!("old_install.title").into_owned(),
        body.into_owned(),
        |cx| {
            crate::settings::SettingsStore::global(cx).update(cx, |s, cx| {
                s.update(|st| st.old_install_dismissed = true, cx);
            });
        },
        actions,
    ))
}

/// Where the update stands, with the button for the next step.
fn status(s: &Settings, state: UpdateState, workspace: gpui::WeakEntity<Workspace>) -> AnyElement {
    let muted = theme::text_subtle();
    let channel = s.update_channel();
    let check = || {
        Some(button(
            "update-check",
            t!("update.check"),
            true,
            move |_, _, cx| {
                update::start_check(channel, cx);
            },
        ))
    };
    match state {
        UpdateState::Idle => status_row(t!("update.never_checked").into_owned(), muted, check()),
        UpdateState::UpToDate => status_row(
            t!("update.up_to_date").into_owned(),
            theme::signal(),
            check(),
        ),
        UpdateState::Failed(e) => status_row(
            t!("update.failed", error = e).into_owned(),
            theme::danger(),
            check(),
        ),
        UpdateState::Checking => status_row(t!("update.checking").into_owned(), muted, None),
        UpdateState::Available(release) => {
            let notes = release.clone();
            let text = t!("update.available", version = release.version).into_owned();
            let actions = div()
                .flex()
                .gap(theme::s_8())
                .child(button(
                    "update-notes",
                    t!("update.notes"),
                    false,
                    move |_, window, cx| {
                        let notes = notes.clone();
                        let _ = workspace.update(cx, |ws, cx| {
                            ws.open_whats_new(
                                super::whats_new_page::Mode::Available(notes),
                                window,
                                cx,
                            );
                        });
                    },
                ))
                .child(button(
                    "update-install",
                    t!("update.install"),
                    true,
                    move |_, _, cx| {
                        update::start_download(release.clone(), cx);
                    },
                ))
                .into_any_element();
            status_row(text, theme::signal(), Some(actions))
        }
        UpdateState::Downloading(release, got, total) => {
            status_row(downloading_text(&release.version, got, total), muted, None)
        }
        UpdateState::Ready(release, exe) => status_row(
            t!("update.ready", version = release.version).into_owned(),
            theme::signal(),
            Some(button(
                "update-restart",
                t!("update.restart"),
                true,
                move |_, _, cx| {
                    update::restart(&exe, cx);
                },
            )),
        ),
        UpdateState::Canceled(release, exe) => status_row(
            t!("update.canceled", version = release.version).into_owned(),
            theme::danger(),
            Some(button(
                "update-retry",
                t!("update.retry"),
                true,
                move |_, _, cx| {
                    update::restart(&exe, cx);
                },
            )),
        ),
    }
}

fn status_row(text: String, color: gpui::Rgba, action: Option<AnyElement>) -> AnyElement {
    let text = div()
        .font_weight(gpui::FontWeight::NORMAL)
        .text_size(theme::fs_12())
        .text_color(color)
        .child(SharedString::from(text))
        .into_any_element();
    row(
        None,
        t!("update.title").into_owned().into(),
        Some(text),
        action.unwrap_or_else(|| div().into_any_element()),
    )
}

/// "Downloading 0.4.0: 12.3 / 35.2 MB".
pub(super) fn downloading_text(version: &str, got: u64, total: u64) -> String {
    let mb = |b: u64| b as f64 / 1_048_576.0;
    t!(
        "update.downloading",
        version = version,
        got = format!("{:.1}", mb(got)),
        total = format!("{:.1}", mb(total))
    )
    .into_owned()
}

/// Opens a URL in the default browser on a background thread.
pub(crate) fn open_url(url: &str, cx: &mut App) {
    if url.is_empty() {
        return;
    }
    let _ = cx;
    let url = url.to_string();
    crate::explorer::spawn_thread("open-url", move || {
        let _ = std::process::Command::new("rundll32.exe")
            .args(["url.dll,FileProtocolHandler", &url])
            .spawn();
    });
}

pub(super) fn button(
    id: &'static str,
    label: Cow<'static, str>,
    primary: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .a11y_lazy(gpui::Role::Button, || label.to_string())
        .h(theme::h_ctl_sm())
        .px(theme::s_12())
        .flex()
        .flex_none()
        .items_center()
        .rounded(theme::r_8())
        .cursor_pointer()
        .text_size(theme::fs_12())
        .when(primary, |d| {
            theme::solid_button(d, theme::signal())
        })
        .when(!primary, |d| {
            theme::soft_button(d)
        })
        .child(label.into_owned())
        .on_click(on_click)
        .into_any_element()
}

/// Where the update stands in a few words, and whether there is something to do about it.
pub(super) fn short_status(cx: &App) -> (String, bool) {
    let text = match UpdateState::get(cx) {
        UpdateState::Idle | UpdateState::Failed(_) | UpdateState::Canceled(..) => {
            t!("update.title").into_owned()
        }
        UpdateState::Checking => t!("update.checking").into_owned(),
        UpdateState::UpToDate => t!("update.up_to_date").into_owned(),
        UpdateState::Available(release) | UpdateState::Downloading(release, ..) => {
            t!("update.available", version = release.version).into_owned()
        }
        UpdateState::Ready(..) => t!("update.ready_short").into_owned(),
    };
    (text, UpdateState::has_news(cx))
}

/// "Update available" badge next to the sidebar Settings entry. For an update downloaded in the
/// background it is the one place that says so: "Restart to update", which restarts on click.
pub(super) fn sidebar_badge(cx: &App) -> Option<AnyElement> {
    if !UpdateState::has_news(cx) {
        return None;
    }
    let badge = div()
        .ml_auto()
        .mr(theme::s_8())
        .px(theme::s_6())
        .h(theme::s_20())
        .flex()
        .items_center()
        .rounded(theme::R_FULL)
        .bg(theme::signal_wash())
        .text_size(theme::fs_12())
        .text_color(theme::text());
    if !crate::update_quiet::ready_quietly(cx) {
        return Some(
            badge
                .child(t!("update.badge").to_string())
                .into_any_element(),
        );
    }
    let label = if crate::update_quiet::restart_waiting(cx) {
        t!("update.restart_after_ops")
    } else {
        t!("update.ready_short")
    };
    Some(
        badge
            .id("update-badge-restart")
            .debug_selector(|| "update-badge-restart".to_owned())
            .a11y_lazy(gpui::Role::Button, {
                let label = label.to_string();
                move || label
            })
            .cursor_pointer()
            .hover(|s| s.bg(theme::signal()).text_color(theme::on_signal()))
            .child(label.into_owned())
            .on_click(|_, _, cx| {
                cx.stop_propagation();
                crate::update_quiet::restart_now(cx);
            })
            .into_any_element(),
    )
}

/// Corner card for a new version found by the check (automatic or by hand), with What's new
/// and Download; then the download's progress and Restart. Closing it hides it until a newer
/// version comes (`update_dismissed`); the sidebar badge and Settings › About stay.
pub(super) fn update_notice(cx: &mut Context<Workspace>) -> Option<AnyElement> {
    // A background download says nothing while it runs, and once ready only the sidebar badge.
    if super::welcome::welcome_due(cx)
        || update::package_manager().is_some()
        || crate::update_quiet::hidden(cx)
        || crate::update_quiet::ready_quietly(cx)
    {
        return None;
    }
    let state = UpdateState::get(cx);
    let release = match &state {
        UpdateState::Available(r)
        | UpdateState::Downloading(r, ..)
        | UpdateState::Ready(r, _)
        | UpdateState::Canceled(r, _) => r.clone(),
        _ => return None,
    };
    let dismissed = crate::settings::SettingsStore::global(cx)
        .read(cx)
        .settings
        .update_dismissed
        .clone();
    if dismissed.as_deref() == Some(release.version.as_str()) {
        return None;
    }
    let body = match &state {
        UpdateState::Downloading(r, got, total) => downloading_text(&r.version, *got, *total),
        UpdateState::Ready(r, _) => t!("update.ready", version = r.version).into_owned(),
        UpdateState::Canceled(r, _) => t!("update.canceled", version = r.version).into_owned(),
        _ => t!("update.notice_body").into_owned(),
    };
    let workspace = cx.weak_entity();
    let actions = match state {
        UpdateState::Available(release) => {
            let notes = release.clone();
            vec![
                button(
                    "update-notice-notes",
                    t!("update.notes"),
                    false,
                    move |_, window, cx| {
                        let notes = notes.clone();
                        let _ = workspace.update(cx, |ws, cx| {
                            ws.open_whats_new(
                                super::whats_new_page::Mode::Available(notes),
                                window,
                                cx,
                            );
                        });
                    },
                ),
                button(
                    "update-notice-install",
                    t!("update.install"),
                    true,
                    move |_, _, cx| update::start_download(release.clone(), cx),
                ),
            ]
        }
        UpdateState::Ready(_, exe) => vec![button(
            "update-notice-restart",
            t!("update.restart"),
            true,
            move |_, _, cx| update::restart(&exe, cx),
        )],
        UpdateState::Canceled(_, exe) => vec![button(
            "update-notice-retry",
            t!("update.retry"),
            true,
            move |_, _, cx| update::restart(&exe, cx),
        )],
        _ => Vec::new(),
    };
    let dismiss = release.version.clone();
    Some(notice_card(
        "update-notice",
        "update-notice-close",
        t!("update.available", version = release.version).into_owned(),
        body,
        move |cx| {
            let version = dismiss.clone();
            crate::settings::SettingsStore::global(cx).update(cx, |s, cx| {
                s.update(|st| st.update_dismissed = Some(version), cx);
            });
        },
        actions,
    ))
}

/// The notice's card: icon, title and text, a close button, and the actions underneath.
fn notice_card(
    id: &'static str,
    close_id: &'static str,
    title: String,
    body: String,
    on_close: impl Fn(&mut App) + 'static,
    actions: Vec<AnyElement>,
) -> AnyElement {
    let close = div()
        .id(close_id)
        .debug_selector(move || close_id.to_owned())
        .a11y(gpui::Role::Button, t!("palette.hint_close"))
        .flex_none()
        .size(theme::h_ctl_sm())
        .flex()
        .items_center()
        .justify_center()
        .rounded(theme::r_8())
        .cursor_pointer()
        .hover(|s| s.bg(theme::wash()))
        .child(
            svg()
                .path(Icon::Close.path())
                .size(theme::icon_sm())
                .text_color(theme::text_muted()),
        )
        .on_click(move |_, _, cx| on_close(cx));
    crate::motion::corner_card(
        div()
            .id(id)
            .debug_selector(move || id.to_owned())
            .a11y(gpui::Role::Dialog, title.clone())
            .occlude()
            .w_full()
            .p(theme::s_16())
            .flex()
            .flex_col()
            .gap(theme::s_12())
            .rounded(theme::r_12())
            .bg(theme::overlay())
            .shadow(theme::elev_float())
            .text_size(theme::fs_13())
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(theme::s_12())
                    .child(
                        svg()
                            .path(Icon::Bolt.path())
                            .flex_none()
                            .mt(theme::s_2())
                            .size(theme::icon())
                            .text_color(theme::signal()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(theme::s_4())
                            .child(
                                div()
                                    .text_size(theme::fs_14())
                                    .font_weight(theme::FW_STRONG)
                                    .child(title),
                            )
                            .child(div().text_color(theme::text_muted()).child(body)),
                    )
                    .child(close),
            )
            .when(!actions.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(theme::s_8())
                        .children(actions),
                )
            })
            .with_animation("update-notice-appear", crate::motion::enter(), |el, t| {
                crate::motion::slide_in(el, t, 0., crate::motion::SLIDE)
            }),
    )
}
