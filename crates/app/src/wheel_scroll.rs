//! Frame-paced wheel easing shared by Settings and the virtualized file lists.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

use gpui::{
    Along as _, AnyElement, Axis, DispatchPhase, Div, EntityId, InteractiveElement, IntoElement, ParentElement,
    Pixels, ScrollDelta, ScrollEvent, ScrollHandle, Styled, Window, canvas, div, px,
};

#[derive(Clone, Default)]
pub(crate) struct WheelScroll(Rc<WheelState>);

#[derive(Default)]
struct WheelState {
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

    /// Reuse the frame scheduler so a wheel event or scrollbar drag can interrupt a jump.
    pub(crate) fn reveal_section(
        &self, scroll: &ScrollHandle, index: usize, owner: EntityId, window: &Window,
    ) {
        self.cancel();
        let Some(item) = scroll.bounds_for_item(index).filter(|_| crate::motion::enabled()) else {
            scroll.scroll_to_top_of_item(index);
            return;
        };
        let position = scroll.offset().y;
        let target = (scroll.bounds().top() - item.top()).clamp(-scroll.max_offset().y, px(0.));
        if position != target {
            let now = Instant::now();
            self.0.motion.set(Some(WheelMotion {
                position, target, last_frame: now, reveal: Some((position, now)),
            }));
            self.schedule(scroll.clone(), Axis::Vertical, owner, window);
        }
    }

    pub(crate) fn revealing(&self) -> bool {
        self.0.motion.get().is_some_and(|motion| motion.reveal.is_some())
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
            cx.notify(owner);
            wheel.0.motion.set((!done).then_some(motion));
            if !done {
                wheel.schedule(scroll, axis, owner, window);
            }
        });
    }
}
