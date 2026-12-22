//! Frame-paced wheel easing shared by Settings and the virtualized file lists.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

use gpui::{
    Along as _, AnyElement, App, Axis, DispatchPhase, Div, Entity, EntityId, InteractiveElement, IntoElement, ParentElement,
    Pixels, ScrollDelta, ScrollEvent, ScrollHandle, Styled, Window, canvas, div, px,
};

#[derive(Clone, Default)]
pub(crate) struct WheelScroll(Rc<WheelState>);

/// How often a glide still redraws the whole window ([`WheelScroll::for_list`]).
const FULL_FRAME: std::time::Duration = std::time::Duration::from_millis(150);

#[derive(Default)]
struct WheelState {
    /// Notified by the glide in place of the view the list is in, and when that view was last.
    tick: Option<Entity<()>>,
    full_frame: Cell<Option<Instant>>,
    motion: Cell<Option<WheelMotion>>,
    frame_pending: Cell<bool>,
    generation: Cell<u64>,
}

#[derive(Clone, Copy)]
struct WheelMotion {
    position: Pixels,
    target: Pixels,
    last_frame: Instant,
    // Keyboard tab reveals have a fixed duration, independent of the distance.
    reveal: Option<(Pixels, Instant)>,
}

impl WheelScroll {
    /// For a file list: most frames of a glide notify `tick` rather than the pane, so the parts
    /// around the list can be replayed ([`crate::part`]). The pane must read `tick` when it renders.
    pub(crate) fn for_list(tick: Entity<()>) -> Self {
        Self(Rc::new(WheelState { tick: Some(tick), ..WheelState::default() }))
    }

    /// Whether the wheel is easing the list right now.
    pub(crate) fn gliding(&self) -> bool {
        self.0.motion.get().is_some_and(|motion| motion.reveal.is_none())
    }

    pub(crate) fn cancel(&self) {
        self.0.motion.set(None);
        if self.0.frame_pending.replace(false) {
            self.0.generation.set(self.0.generation.get().wrapping_add(1));
        }
    }

    /// Capture the offset before GPUI scrolls, then ease toward its new offset. This keeps normal
    /// hit testing, wheel distances, nested scroll areas and precise touchpad input.
    pub(crate) fn attach(
        &self,
        list: impl InteractiveElement + IntoElement,
        scroll: ScrollHandle,
    ) -> Div {
        let (list, capture) = self.bind(list, scroll, false);
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .child(list)
            .child(capture)
    }

    /// Keep the list's existing sizing when it belongs to a pane with its own layout.
    pub(crate) fn bind<E: InteractiveElement>(
        &self,
        list: E,
        scroll: ScrollHandle,
        nested: bool,
    ) -> (E, AnyElement) {
        self.bind_axis(list, scroll, Axis::Vertical, nested)
    }

    pub(crate) fn bind_axis<E: InteractiveElement>(
        &self,
        list: E,
        scroll: ScrollHandle,
        axis: Axis,
        nested: bool,
    ) -> (E, AnyElement) {
        let before = Rc::new(Cell::new(None));
        let capture = {
            let before = Rc::clone(&before);
            let scroll = scroll.clone();
            canvas(
                |_, _, _| (),
                move |_, (), window, _| {
                    let owner = window.current_view();
                    window.on_mouse_event(move |_: &ScrollEvent, phase, _, _| {
                        if phase == DispatchPhase::Capture {
                            before.set(Some((scroll.offset().along(axis), owner)));
                        }
                    });
                },
            )
            .absolute()
            .size_0()
            .into_any_element()
        };
        let wheel = self.clone();
        (
            list.on_scroll(move |event, window, cx| {
                let Some((before, owner)) = before.get() else { return };
                let min = -scroll.max_offset().along(axis);
                let moved = before.clamp(min, px(0.)) != scroll.offset().along(axis).clamp(min, px(0.));
                wheel.on_wheel(event, before, &scroll, axis, owner, window);
                if nested && moved && event.delta.pixel_delta(px(1.)).y != px(0.) {
                    cx.stop_propagation();
                }
            }),
            capture,
        )
    }

    /// Bring a newly selected horizontal tab into view using the same easing as the wheel.
    pub(crate) fn reveal_tab(
        &self,
        scroll: &ScrollHandle,
        viewport: gpui::Bounds<Pixels>,
        tab: gpui::Bounds<Pixels>,
        owner: EntityId,
        window: &Window,
    ) {
        let from = scroll.offset().x;
        let left = viewport.left() - tab.left();
        let right = viewport.right() - tab.right();
        let target = if tab.size.width >= viewport.size.width || from > left {
            left
        } else {
            from.max(right)
        }
        .clamp(-scroll.max_offset().x, px(0.));
        self.cancel();
        if from != target {
            let now = Instant::now();
            self.0.motion.set(Some(WheelMotion {
                position: from,
                target,
                last_frame: now,
                reveal: Some((from, now)),
            }));
            self.schedule(scroll.clone(), Axis::Horizontal, owner, window);
        }
    }

    /// Glides vertically to `target`, an offset, with the same easing.
    pub(crate) fn reveal(
        &self,
        scroll: &ScrollHandle,
        target: Pixels,
        owner: EntityId,
        window: &Window,
    ) {
        let from = scroll.offset().y;
        let target = target.clamp(-scroll.max_offset().y, px(0.));
        self.cancel();
        if !crate::motion::enabled() {
            scroll.set_offset(gpui::point(scroll.offset().x, target));
        } else if from != target {
            let now = Instant::now();
            self.0.motion.set(Some(WheelMotion {
                position: from,
                target,
                last_frame: now,
                reveal: Some((from, now)),
            }));
            self.schedule(scroll.clone(), Axis::Vertical, owner, window);
        }
    }

    fn on_wheel(
        &self,
        event: &ScrollEvent,
        before: Pixels,
        scroll: &ScrollHandle,
        axis: Axis,
        owner: EntityId,
        window: &Window,
    ) {
        if !matches!(event.delta, ScrollDelta::Lines(_)) || !crate::motion::enabled() {
            self.cancel();
            return;
        }
        let min = -scroll.max_offset().along(axis);
        let from = before.clamp(min, px(0.));
        let offset = scroll.offset();
        let step = offset.along(axis).clamp(min, px(0.)) - from;
        if step == px(0.) {
            return;
        }
        let motion = self.0.motion.get().filter(|motion| {
            (motion.position - from).abs() <= px(0.5)
        });
        let pending = motion.filter(|m| m.reveal.is_none()).map(|motion| motion.target).filter(|target| {
            (*target - from > px(0.)) == (step > px(0.))
        });
        let target = (pending.unwrap_or(from) + step).clamp(min, px(0.));
        scroll.set_offset(offset.apply_along(axis, |_| from));
        self.0.motion.set(Some(WheelMotion {
            position: from,
            target,
            reveal: None,
            last_frame: motion.map_or_else(Instant::now, |motion| motion.last_frame),
        }));
        self.schedule(scroll.clone(), axis, owner, window);
    }

    /// Redraws after a glide step: only the list, or everything on the last one and now and then.
    fn notify(&self, owner: EntityId, done: bool, now: Instant, cx: &mut App) {
        let recent = self.0.full_frame.get().is_some_and(|at| now.duration_since(at) < FULL_FRAME);
        match &self.0.tick {
            Some(tick) if !done && recent => cx.notify(tick.entity_id()),
            _ => {
                self.0.full_frame.set(Some(now));
                cx.notify(owner);
            }
        }
    }

    fn schedule(&self, scroll: ScrollHandle, axis: Axis, owner: EntityId, window: &Window) {
        if self.0.frame_pending.replace(true) {
            return;
        }
        let wheel = self.clone();
        let generation = self.0.generation.get();
        window.on_next_frame(move |window, cx| {
            if wheel.0.generation.get() != generation {
                return;
            }
            wheel.0.frame_pending.set(false);
            let Some(mut motion) = wheel.0.motion.get() else {
                return;
            };
            let offset = scroll.offset();
            // Scrollbar dragging and programmatic jumps take precedence over wheel animation.
            if (offset.along(axis) - motion.position).abs() > px(0.5) {
                wheel.cancel();
                return;
            }
            let now = Instant::now();
            let seconds = now.duration_since(motion.last_frame).as_secs_f32().min(0.05);
            motion.last_frame = now;
            motion.target = motion.target.clamp(-scroll.max_offset().along(axis), px(0.));
            if let Some((start, since)) = motion.reveal {
                let t = now.duration_since(since).as_secs_f32() / crate::motion::BASE.as_secs_f32();
                motion.position = start + (motion.target - start) * crate::motion::ease_out(t.min(1.));
            } else {
                motion.position += (motion.target - motion.position) * (1. - (-seconds / 0.040).exp());
            }
            let done = (motion.target - motion.position).abs() <= px(0.5);
            if done {
                motion.position = motion.target;
            }
            scroll.set_offset(offset.apply_along(axis, |_| motion.position));
            wheel.notify(owner, done, now, cx);
            wheel.0.motion.set((!done).then_some(motion));
            if !done {
                wheel.schedule(scroll, axis, owner, window);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use gpui::{AppContext as _, TestAppContext};

    use super::*;

    /// A file list's glide redraws the pane on its first and last frame and every [`FULL_FRAME`];
    /// the frames between only ask for the list.
    #[gpui::test]
    fn a_list_glide_redraws_the_pane_now_and_then_and_at_its_end(cx: &mut TestAppContext) {
        let (tick, pane) = cx.update(|cx| (cx.new(|_| ()), cx.new(|_| ())));
        let counts = [&tick, &pane].map(|entity| {
            let count = Rc::new(Cell::new(0));
            let seen = Rc::clone(&count);
            cx.update(|cx| cx.observe(entity, move |_, _| seen.set(seen.get() + 1)).detach());
            count
        });
        let wheel = WheelScroll::for_list(tick.clone());
        let start = Instant::now();
        let step = |ms: u64, done: bool| {
            let now = start + Duration::from_millis(ms);
            cx.update(|cx| wheel.notify(pane.entity_id(), done, now, cx));
            cx.run_until_parked();
            (counts[0].get(), counts[1].get())
        };
        assert_eq!(step(0, false), (0, 1));
        assert_eq!(step(5, false), (1, 1));
        assert_eq!(step(10, false), (2, 1));
        assert_eq!(step(200, false), (2, 2));
        assert_eq!(step(205, false), (3, 2));
        assert_eq!(step(210, true), (3, 3));
    }
}
