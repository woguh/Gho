//! What the top right button says besides its progress ring: for a moment after a file operation
//! (or anything else worth a word) it opens into "Recycled 3 items · Undo" next to an icon that
//! acts out what happened, and closes again. The icon stays where the button is; the words unfold
//! to its left. What doesn't fit there, and errors, which stay until dismissed, hang below it.
//!
//! One place for all of it, whatever pane or page it comes from: the window gathers a [`Report`]
//! from what it shows, and keeps one [`Signal`].

use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, Context, Pixels, SharedString, WeakEntity, Window, anchored, deferred, div,
    prelude::*, px, svg,
};
use rust_i18n::t;

use super::{ErrorAction, Explorer, text_width};
use crate::a11y::A11yExt as _;
use crate::assets::Icon;
use crate::icon_motion::Cue;
use crate::op_center::{JobState, OpCenter};
use crate::theme;

/// How long the words take to unfold and to fold away
const UNFOLD: Duration = Duration::from_millis(220);

/// Widest the words get inside the button.
fn note_max() -> Pixels {
    theme::scaled_px(340.)
}
/// What the title row keeps for its tabs and the search box; with less left the words hang below.
fn title_keeps() -> Pixels {
    theme::scaled_px(360.)
}

type Act = Rc<dyn Fn(&mut Window, &mut App)>;

/// A few words about something that just happened.
#[derive(Clone)]
pub(crate) struct Note {
    /// Tells two notes with the same words apart, so the second one plays too.
    key: u64,
    pub(crate) cue: Cue,
    pub(crate) text: String,
    /// Undoes what it is about.
    undo: Option<Act>,
    close: Act,
}

/// Something that failed: stays until closed.
#[derive(Clone)]
pub(crate) struct Failure {
    pub(crate) text: String,
    action: Option<(SharedString, Act)>,
    close: Act,
}

impl Failure {
    pub(crate) fn new(text: String, close: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        Self { text, action: None, close: Rc::new(close) }
    }
}

/// What the window's panes and page have to say now.
#[derive(Clone, Default)]
pub(crate) struct Report {
    pub(crate) note: Option<Note>,
    pub(crate) failure: Option<Failure>,
}

impl Report {
    /// This, or else `other`, for each part.
    pub(crate) fn or(self, other: Self) -> Self {
        Self { note: self.note.or(other.note), failure: self.failure.or(other.failure) }
    }
}

/// The button between frames.
#[derive(Default)]
pub(crate) struct Signal {
    /// The words in the button, kept while they fold away.
    note: Option<Note>,
    /// When the icon started to play.
    since: Option<Instant>,
    /// The failure below the button, and when it came.
    failed: Option<(String, Instant)>,
    /// The width it is changing from and to, and since when.
    width: Option<(Pixels, Pixels, Instant)>,
    /// A finished job that was told in a pane's own words: not told again.
    told: Option<u64>,
}

/// What to draw this frame.
pub(super) struct SignalFrame {
    pub(super) width: Pixels,
    /// The words in the button, and how far they have unfolded (0 to 1).
    pub(super) note: Option<(Note, f32)>,
    /// The icon in place of the resting one, and since when it plays.
    pub(super) cue: Option<(Cue, Instant)>,
    /// Hangs below the button.
    below: Vec<Below>,
}

enum Below {
    Note(Note),
    Failure(Failure),
}

impl Signal {
    /// The width at `now` on its way to `target`, and whether it is still moving.
    fn ease(&mut self, target: Pixels, now: Instant) -> (Pixels, bool) {
        if !crate::motion::enabled() {
            self.width = Some((target, target, now));
            return (target, false);
        }
        let at = |(from, to, start): (Pixels, Pixels, Instant)| {
            let t = now.saturating_duration_since(start).as_secs_f32() / UNFOLD.as_secs_f32();
            (from + (to - from) * crate::motion::ease_out(t.min(1.)), t < 1. && from != to)
        };
        match self.width {
            // The first frame of a window opens nothing.
            None => self.width = Some((target, target, now)),
            Some(slide) if (slide.1 - target).abs() > px(0.5) => {
                self.width = Some((at(slide).0, target, now));
            }
            Some(_) => {}
        }
        self.width.map_or((target, false), at)
    }

    /// `note` is what there is to say now, `room` what the row can spare for it, `rest` the
    /// button's width without words.
    #[allow(clippy::too_many_arguments, reason = "the button's whole state for one frame")]
    pub(super) fn frame(
        &mut self,
        note: Option<Note>,
        failure: Option<Failure>,
        room: Pixels,
        rest: Pixels,
        now: Instant,
        window: &Window,
    ) -> SignalFrame {
        let mut below = Vec::new();
        let same = |a: &Note, b: &Note| (a.key, &a.text) == (b.key, &b.text);
        if let Some(note) = &note
            && !(self.note.as_ref().is_some_and(|last| same(last, note)) && self.since.is_some())
        {
            self.since = Some(now);
        }
        match &failure {
            Some(f) if self.failed.as_ref().is_none_or(|(text, _)| *text != f.text) => {
                self.failed = Some((f.text.clone(), now));
            }
            Some(_) => {}
            None => self.failed = None,
        }
        let mut target = rest;
        let mut cue = None;
        if let Some(note) = note {
            let since = self.since.unwrap_or(now);
            cue = Some((note.cue, since));
            let full = note_width(&note, window);
            self.note = Some(note.clone());
            if full <= note_max() && full <= room {
                target = full;
            } else {
                below.push(Below::Note(note));
            }
        } else if let Some((_, since)) = &self.failed {
            cue = Some((Cue::Failed, *since));
        }
        if let Some(failure) = failure {
            below.push(Below::Failure(failure));
        }
        let saying = target > rest;
        let (width, moving) = self.ease(target, now);
        if moving {
            window.request_animation_frame();
        } else if !saying && cue.is_none_or(|(cue, _)| cue == Cue::Failed) {
            self.note = None;
            self.since = None;
        }
        let extra = (width - rest).max(px(0.));
        let words = self
            .note
            .clone()
            .filter(|_| saying || moving)
            .filter(|_| extra > px(0.5));
        let words = words.map(|note| {
            let full = (note_width(&note, window) - rest).max(px(1.));
            (note, (extra / full).clamp(0., 1.))
        });
        // Folding away: its icon goes with the words.
        if cue.is_none()
            && let (Some((note, _)), Some(since)) = (&words, self.since)
        {
            cue = Some((note.cue, since));
        }
        SignalFrame { width, note: words, cue, below }
    }

    /// The latest job's words, unless a pane has its own for it or already had.
    fn latest(
        &mut self,
        report: &Report,
        me: &WeakEntity<Explorer>,
        cx: &App,
    ) -> Option<Note> {
        let job = OpCenter::latest(cx)?;
        let id = job.id;
        // An error says more than "Copy failed", and stays.
        if report.note.is_some()
            || (report.failure.is_some() && matches!(job.state, JobState::Failed(_)))
        {
            self.told = Some(id);
        }
        if self.told == Some(id) {
            return None;
        }
        let undo = job
            .undo
            .filter(|undo| super::UndoHistory::has(cx, *undo))
            .map(|undo| {
                let me = me.clone();
                let act: Act = Rc::new(move |_, cx| {
                    let _ = me.update(cx, |e, cx| e.undo_op(undo, cx));
                });
                act
            });
        Some(Note {
            key: id,
            cue: Cue::of(job.verb, &job.state),
            text: job.headline(),
            undo,
            close: Rc::new(move |_, cx| OpCenter::forget_latest(cx, id)),
        })
    }
}

/// Room the note takes with the icon: its padding, the words and Undo.
fn note_width(note: &Note, window: &Window) -> Pixels {
    let mut width = theme::s_12()
        + text_width(&note.text, theme::fs_12(), gpui::FontWeight::NORMAL, window).ceil()
        + theme::h_ctl();
    if note.undo.is_some() {
        width += theme::s_4() + undo_width(window);
    }
    width
}

fn undo_width(window: &Window) -> Pixels {
    text_width(&t!("toast.undo"), theme::fs_12(), theme::FW_STRONG, window).ceil()
        + theme::s_8() * 2.
}

impl Explorer {
    /// Shows `text` for a few seconds with the icon for `cue`.
    pub(crate) fn say(&mut self, cue: Cue, text: String) {
        self.notice_serial += 1;
        self.notice_timer = None;
        self.notice_cue = Some((text.clone(), cue));
        self.notice = Some(text);
    }

    /// What this pane has to say now. `me` is its own handle.
    pub(crate) fn report(&self, me: &WeakEntity<Self>, cx: &App) -> Report {
        // While an operation runs, the ring takes the place of the last message.
        let note = self.notice.as_ref().filter(|_| self.ops_running == 0).map(|text| {
            let undo = self
                .notice_undo
                .as_ref()
                .filter(|(about, id)| about == text && super::UndoHistory::has(cx, *id))
                .map(|(_, id)| {
                    let (me, id) = (me.clone(), *id);
                    let act: Act = Rc::new(move |_, cx| {
                        let _ = me.update(cx, |e, cx| e.undo_op(id, cx));
                    });
                    act
                });
            let me = me.clone();
            Note {
                // Never a job's id.
                key: u64::MAX - self.notice_serial,
                cue: self
                    .notice_cue
                    .as_ref()
                    .filter(|(about, _)| about == text)
                    .map_or(Cue::Note, |(_, cue)| *cue),
                text: text.clone(),
                undo,
                close: Rc::new(move |_, cx| {
                    let _ = me.update(cx, |e, cx| {
                        e.notice = None;
                        cx.notify();
                    });
                }),
            }
        });
        let failure = self.error.as_ref().map(|text| Failure {
            text: text.clone(),
            action: self.error_action.as_ref().map(|action| {
                let label = match action {
                    ErrorAction::Retry(_) | ErrorAction::RetryOp(_) => t!("toast.retry"),
                    ErrorAction::OpenDefault(_) => t!("toast.open_default"),
                    ErrorAction::Login(_) => t!("toast.login"),
                };
                let me = me.clone();
                let act: Act = Rc::new(move |window, cx| {
                    let _ = me.update(cx, |e, cx| e.run_error_action(window, cx));
                });
                (label.into_owned().into(), act)
            }),
            close: {
                let me = me.clone();
                Rc::new(move |_, cx| {
                    let _ = me.update(cx, |e, cx| {
                        e.error = None;
                        e.error_action = None;
                        cx.notify();
                    });
                })
            },
        });
        Report { note, failure }
    }

    /// The top right button for a page covering the panes, which has a top row of its own.
    pub(crate) fn render_page_signal(
        &mut self,
        title: &super::TitleLayout,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.schedule_notice_dismiss(cx);
        let signal = self.signal_frame(title, window, cx);
        self.render_op_center(&signal, window, cx)
    }

    /// The top right button's state for this frame.
    pub(super) fn signal_frame(
        &self,
        title: &super::TitleLayout,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> SignalFrame {
        let mut signal = title.signal.borrow_mut();
        let report = title.report.clone();
        let jobs = OpCenter::jobs(cx);
        let busy = jobs.iter().any(crate::op_center::Job::running);
        let latest = signal.latest(&report, &cx.weak_entity(), cx);
        let note = report.note.or(latest.filter(|_| !busy));
        let shown = !jobs.is_empty() || note.is_some() || report.failure.is_some();
        let rest = if shown { theme::h_ctl() } else { px(0.) };
        // What the row has, less the window buttons, the tabs and the search box.
        let row = window.viewport_size().width - theme::sidebar_width() - theme::h_ctl() * 3.;
        let speed = jobs
            .iter()
            .rev()
            .filter(|job| job.running())
            .find_map(crate::op_center::Job::speed_text);
        // The speed changes several times a second: in steps, so the button doesn't fidget.
        let rest = speed.map_or(rest, |speed| {
            let text = text_width(&speed, theme::fs_12(), gpui::FontWeight::NORMAL, window);
            rest + (((text + theme::s_12()) / px(12.)).ceil()) * px(12.)
        });
        signal.frame(note, report.failure, row - title_keeps(), rest, Instant::now(), window)
    }
}

/// The words and Undo, to the left of the icon.
pub(super) fn words(note: &Note, unfolded: f32) -> impl IntoElement + use<> {
    let undo = note.undo.clone().map(|undo| {
        let close = Rc::clone(&note.close);
        link("signal-undo", t!("toast.undo").into_owned().into(), true, move |window, cx| {
            close(window, cx);
            undo(window, cx);
        })
    });
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(theme::s_4())
        .pl(theme::s_12())
        .opacity(unfolded * unfolded)
        .text_size(theme::fs_12())
        .text_color(theme::text_muted())
        .child(
            div()
                .id("signal-note")
                .debug_selector(|| "signal-note".to_owned())
                .a11y_live(gpui::Role::Status, note.text.clone())
                .flex_none()
                .whitespace_nowrap()
                .child(note.text.clone()),
        )
        .children(undo)
}

/// A small text button of the signal.
fn link(
    id: &'static str,
    label: SharedString,
    main: bool,
    act: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .a11y_button(label.clone())
        .flex_none()
        .px(theme::s_8())
        .py(theme::s_4())
        .rounded(theme::r_4())
        .cursor_pointer()
        .text_size(theme::fs_12())
        .font_weight(if main { theme::FW_STRONG } else { gpui::FontWeight::NORMAL })
        .text_color(if main { theme::text() } else { theme::text_muted() })
        .hover(|s| s.bg(theme::wash_strong()).text_color(theme::text()))
        .child(label)
        .on_click(move |_, window, cx| {
            // Not a click on the button around it.
            cx.stop_propagation();
            act(window, cx);
        })
        .into_any_element()
}

impl SignalFrame {
    /// What the button takes from the title row, with the gap before it.
    pub(super) fn room(&self) -> Pixels {
        // The gap comes with the first pixels of the button.
        self.width + theme::s_8().min(self.width)
    }

    /// The cards below the button.
    pub(super) fn cards(&self) -> Option<AnyElement> {
        if self.below.is_empty() {
            return None;
        }
        let cards = div()
            .w(theme::scaled_px(360.))
            .flex()
            .flex_col()
            .gap(theme::s_8())
            .children(self.below.iter().map(card));
        Some(
            div()
                .absolute()
                .top(theme::h_ctl() + theme::s_4())
                .right_0()
                .child(
                    deferred(
                        anchored()
                            .anchor(gpui::Anchor::TopRight)
                            .snap_to_window_with_margin(theme::s_8())
                            .child(cards),
                    )
                    .with_priority(1),
                )
                .into_any_element(),
        )
    }
}

fn card(below: &Below) -> AnyElement {
    let (id, text, danger) = match below {
        Below::Note(note) => ("signal-note", &note.text, false),
        Below::Failure(failure) => ("signal-error", &failure.text, true),
    };
    let mut actions: Vec<AnyElement> = Vec::new();
    let close = match below {
        Below::Note(note) => {
            if let Some(undo) = note.undo.clone() {
                let close = Rc::clone(&note.close);
                let label = t!("toast.undo").into_owned().into();
                actions.push(link("signal-undo", label, true, move |window, cx| {
                    close(window, cx);
                    undo(window, cx);
                }));
            }
            Rc::clone(&note.close)
        }
        Below::Failure(failure) => {
            if let Some((label, act)) = failure.action.clone() {
                actions.push(link("signal-action", label, true, move |window, cx| act(window, cx)));
            }
            Rc::clone(&failure.close)
        }
    };
    let label = t!("toast.close").into_owned().into();
    actions.push(link("signal-close", label, false, move |window, cx| close(window, cx)));
    // Errors read like a WinUI InfoBar (critical): a soft red fill, the message in regular ink and
    // only the icon in the danger color. A red paragraph is hard to read and looks alarming.
    let card = div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .a11y_live(
            if danger { gpui::Role::Alert } else { gpui::Role::Status },
            text.clone(),
        )
        .occlude()
        .relative()
        .flex()
        .flex_col()
        .gap(theme::s_4())
        .pl(theme::s_16())
        .pr(theme::s_8())
        .pt(theme::s_12())
        .pb(theme::s_8())
        .rounded(theme::r_12())
        .bg(if danger { theme::danger_surface() } else { theme::overlay() })
        .shadow(theme::elev_3())
        .text_size(theme::fs_14())
        .text_color(theme::text())
        .child(
            div()
                .flex()
                .gap(theme::s_8())
                .pr(theme::s_8())
                .when(danger, |d| {
                    d.child(
                        // The "i" upside down is an exclamation mark in a circle.
                        svg()
                            .path(Icon::Info.path())
                            .with_transformation(gpui::Transformation::rotate(gpui::radians(
                                std::f32::consts::PI,
                            )))
                            .size(theme::icon())
                            .mt(theme::s_2())
                            .flex_none()
                            .text_color(theme::danger()),
                    )
                })
                .child(div().flex_1().min_w_0().line_clamp(5).child(text.clone())),
        )
        .child(div().flex().justify_end().gap(theme::s_4()).children(actions));
    crate::motion::appear(
        card,
        gpui::ElementId::Name(format!("{id}-appear").into()),
        0.,
        -crate::motion::NUDGE,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_button_opens_and_closes_smoothly_and_turns_back_midway() {
        crate::motion::force_for_test(true);
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut signal = Signal::default();
        assert_eq!(signal.ease(px(32.), at(0)), (px(32.), false), "at rest in the first frame");
        assert_eq!(signal.ease(px(232.), at(0)).0, px(32.));
        let (half, moving) = signal.ease(px(232.), at(80));
        assert!(moving && half > px(32.) && half < px(232.));
        // Told to close while still opening: from where it is, without a jump.
        let (turned, _) = signal.ease(px(32.), at(80));
        assert!((turned - half).abs() < px(0.5));
        assert_eq!(signal.ease(px(32.), at(80 + 220)), (px(32.), false));
        crate::motion::force_for_test(false);
    }

    #[test]
    fn without_motion_it_jumps() {
        let mut signal = Signal::default();
        let now = Instant::now();
        signal.ease(px(32.), now);
        assert_eq!(signal.ease(px(232.), now), (px(232.), false));
    }
}
