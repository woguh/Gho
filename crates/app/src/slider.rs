//! Horizontal slider: a thin track, filled in the accent color up to a round knob. Press anywhere on
//! it to jump there, or grab the knob and drag; the value follows while dragging. Used by the background
//! opacity setting and the icon size in the view options flyout.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    App, Bounds, DispatchPhase, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    Window, canvas, point, prelude::*, px, size,
};

use crate::theme;

const TRACK_H: f32 = 4.;
const KNOB: f32 = 18.;

/// Called with the new position, 0 (left) to 1 (right), on press and while dragging.
pub(crate) type OnSlide = Rc<dyn Fn(f32, &mut Window, &mut App)>;

/// The one drag there can be at a time.
#[derive(Clone, Copy, Default)]
struct Grab {
    /// Where the knob is. The value may move in whole steps; the knob stays with the pointer.
    fraction: f32,
    /// From the middle of the knob to where it was grabbed.
    offset: Pixels,
}

thread_local! {
    static GRAB: Cell<Grab> = const { Cell::new(Grab { fraction: 0., offset: px(0.) }) };
}

/// Slider at `fraction` (0 to 1). `dragging` lives with the owner so a drag survives redraws.
/// Height is fixed; the caller sets the width.
pub(crate) fn slider(
    fraction: f32,
    dragging: Rc<Cell<bool>>,
    on_slide: OnSlide,
) -> impl IntoElement + Styled {
    draw(fraction, None, theme::signal(), dragging, on_slide)
}

/// A slider in a color of its own in place of the accent.
pub(crate) fn slider_in(
    color: gpui::Rgba,
    fraction: f32,
    dragging: Rc<Cell<bool>>,
    on_slide: OnSlide,
) -> impl IntoElement + Styled {
    draw(fraction, None, color, dragging, on_slide)
}

/// Optional reference mark uses the same inset and travel as the thumb.
pub(crate) fn slider_with_mark(
    fraction: f32,
    mark: Option<f32>,
    dragging: Rc<Cell<bool>>,
    on_slide: OnSlide,
) -> impl IntoElement + Styled {
    draw(fraction, mark, theme::signal(), dragging, on_slide)
}

fn draw(
    fraction: f32,
    mark: Option<f32>,
    color: gpui::Rgba,
    dragging: Rc<Cell<bool>>,
    on_slide: OnSlide,
) -> impl IntoElement + Styled {
    let fraction = if fraction.is_finite() {
        fraction.clamp(0., 1.)
    } else {
        0.
    };
    let fraction = if dragging.get() { GRAB.get().fraction } else { fraction };
    let area = crate::liquid_glass::Area::current();
    canvas(
        |bounds, _, _| bounds,
        move |_, bounds: Bounds<Pixels>, window, _| {
            let _area = area.enter();
            let mid = bounds.origin.y + bounds.size.height / 2.;
            let left = bounds.origin.x + px(KNOB / 2.);
            let width = (bounds.size.width - px(KNOB)).max(px(1.));
            let track = Bounds::new(
                point(left, mid - px(TRACK_H / 2.)),
                size(width, px(TRACK_H)),
            );
            window
                .paint_quad(gpui::fill(track, theme::wash_strong()).corner_radii(px(TRACK_H / 2.)));
            let filled = Bounds::new(track.origin, size(width * fraction, px(TRACK_H)));
            window.paint_quad(gpui::fill(filled, color).corner_radii(px(TRACK_H / 2.)));
            if let Some(mark) = mark {
                let tick = Bounds::new(
                    point(left + width * mark - px(1.), mid - px(6.)),
                    size(px(2.), px(12.)),
                );
                window.paint_quad(gpui::fill(tick, theme::text_muted()).corner_radii(px(1.)));
            }
            let x = left + width * fraction;
            let knob = Bounds::new(
                point(x - px(KNOB / 2.), mid - px(KNOB / 2.)),
                size(px(KNOB), px(KNOB)),
            );
            if crate::liquid_glass::enabled() {
                crate::liquid_glass::paint(
                    knob,
                    px(KNOB / 2.),
                    crate::liquid_glass::tint(theme::overlay(), 0.62),
                    if dragging.get() { 1.55 } else { 1.05 },
                    0.55,
                    window,
                );
            } else {
                window.paint_quad(
                    gpui::fill(knob, theme::overlay())
                        .corner_radii(px(KNOB / 2.))
                        .border_widths(px(1.))
                        .border_color(theme::line_strong()),
                );
            }
            let dot = px(if dragging.get() { 8. } else { 10. });
            let center = Bounds::new(point(x - dot / 2., mid - dot / 2.), size(dot, dot));
            window.paint_quad(gpui::fill(center, color).corner_radii(dot / 2.));

            let at = move |x: Pixels| ((x - GRAB.get().offset - left) / width).clamp(0., 1.);
            let (d, slide) = (Rc::clone(&dragging), Rc::clone(&on_slide));
            window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble
                    || e.button != MouseButton::Left
                    || !bounds.contains(&e.position)
                {
                    return;
                }
                cx.stop_propagation();
                // On the knob it stays where it is until the pointer moves.
                let on_knob = (e.position.x - x).abs() <= px(KNOB / 2.);
                let offset = if on_knob { e.position.x - x } else { px(0.) };
                GRAB.set(Grab { fraction, offset });
                d.set(true);
                if !on_knob {
                    let to = at(e.position.x);
                    GRAB.set(Grab { fraction: to, offset });
                    slide(to, window, cx);
                }
                window.refresh();
            });
            let (d, slide) = (Rc::clone(&dragging), on_slide);
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble || !d.get() {
                    return;
                }
                if e.pressed_button == Some(MouseButton::Left) {
                    cx.stop_propagation();
                    let to = at(e.position.x);
                    let grab = GRAB.get();
                    if to == grab.fraction {
                        return;
                    }
                    GRAB.set(Grab { fraction: to, ..grab });
                    slide(to, window, cx);
                } else {
                    d.set(false);
                }
                window.refresh();
            });
            let d = dragging;
            window.on_mouse_event(move |_: &MouseUpEvent, phase, window, cx| {
                if phase == DispatchPhase::Bubble && d.replace(false) {
                    cx.stop_propagation();
                    window.refresh();
                }
            });
        },
    )
    .h(crate::theme::scaled_px(24.))
    .cursor_pointer()
}
