//! Small, native optical surfaces. The GPUI canvas only emits a quad while enabled.
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use gpui::{
    AnyElement, Bounds, DispatchPhase, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, Rgba, Window, canvas, point, prelude::*, px, size,
};

static ENABLED: AtomicBool = AtomicBool::new(false);
const SETTLE: Duration = Duration::from_millis(230);

pub(crate) fn set_enabled(enabled: bool) {
    ENABLED.store(enabled, Ordering::Relaxed);
    #[cfg(windows)]
    gpui_windows::set_liquid_glass_enabled(enabled);
}

pub(crate) fn enabled() -> bool {
    cfg!(windows) && ENABLED.load(Ordering::Relaxed)
}

/// An analytical damped spring. It is stopped at the endpoint to avoid idle frames.
pub(crate) fn spring(t: f32) -> f32 {
    if t >= 1. {
        return 1.;
    }
    let t = t.max(0.);
    let phase = t * 11.;
    1. - (-7. * t).exp() * (phase.cos() + (7. / 11.) * phase.sin())
}

pub(crate) fn paint(
    bounds: Bounds<Pixels>,
    radius: Pixels,
    tint: Rgba,
    strength: f32,
    frost: f32,
    window: &mut Window,
) {
    #[cfg(windows)]
    window.paint_quad(gpui_windows::liquid_glass_quad(
        bounds, radius, tint, strength, frost,
    ));
    #[cfg(not(windows))]
    {
        let _ = (strength, frost);
        window.paint_quad(gpui::fill(bounds, tint).corner_radii(radius));
    }
}

/// Owned popups are separate swap chains. Windows supplies their backdrop blur.
pub(crate) fn popup_tint() -> Rgba {
    if enabled() {
        tint(crate::theme::overlay(), 0.79)
    } else {
        crate::theme::overlay()
    }
}

pub(crate) fn popup_animation(fallback: gpui::Animation) -> gpui::Animation {
    if enabled() {
        gpui::Animation::new(Duration::from_millis(150))
    } else {
        fallback
    }
}

pub(crate) fn popup_motion(t: f32) -> f32 {
    if enabled() {
        crate::motion::ease_out(t)
    } else {
        t
    }
}

pub(crate) fn tint(mut color: Rgba, opacity: f32) -> Rgba {
    color.a = opacity;
    color
}

pub(crate) fn surface(radius: Pixels, tint: Rgba, strength: f32, frost: f32) -> Option<AnyElement> {
    enabled().then(|| {
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| paint(bounds, radius, tint, strength, frost, window),
        )
        .absolute()
        .inset_0()
        .into_any_element()
    })
}

#[derive(Default)]
struct LensState {
    hover: Cell<bool>,
    pressed: Cell<bool>,
    transition: RefCell<Option<Transition>>,
}

struct Transition {
    from: f32,
    to: f32,
    since: Instant,
}

fn motion_to(
    state: &mut Option<Transition>,
    target: f32,
    now: Instant,
    curve: fn(f32) -> f32,
    duration: Duration,
) -> (f32, bool) {
    let transition = state.get_or_insert(Transition {
        from: target,
        to: target,
        since: now,
    });
    let t = (now
        .saturating_duration_since(transition.since)
        .as_secs_f32()
        / duration.as_secs_f32())
    .min(1.);
    let value = transition.from + (transition.to - transition.from) * curve(t);
    if !crate::motion::enabled() {
        *transition = Transition {
            from: target,
            to: target,
            since: now,
        };
        return (target, false);
    }
    if transition.to != target {
        *transition = Transition {
            from: value,
            to: target,
            since: now,
        };
        return (value, true);
    }
    (value, t < 1. && transition.from != transition.to)
}

fn hover_curve(t: f32) -> f32 {
    t * t * (3. - 2. * t)
}

/// A toolbar lens renders only on hover and while settling after hover or press.
pub(crate) fn button(radius: Pixels) -> Option<AnyElement> {
    hover_surface(radius, 0., 3., Some((1., 0.48)))
}

pub(crate) fn search_hover(radius: Pixels) -> Option<AnyElement> {
    hover_surface(radius, 2., 0., Some((1.03, 0.22)))
}

pub(crate) fn navigation_hover(radius: Pixels) -> Option<AnyElement> {
    hover_surface(radius, 0., 5., Some((1.42, 0.23)))
}

pub(crate) fn tab_hover(radius: Pixels) -> Option<AnyElement> {
    hover_surface(radius, 0., 4., None)
}

fn hover_surface(
    radius: Pixels,
    edge_inset: f32,
    press_inset: f32,
    optics: Option<(f32, f32)>,
) -> Option<AnyElement> {
    (optics.is_none() || enabled()).then(|| {
        canvas(
            |_, window, cx| {
                window
                    .use_keyed_state("glass-button", cx, |_, _| Rc::new(LensState::default()))
                    .read(cx)
                    .clone()
            },
            move |bounds, state: Rc<LensState>, window, _| {
                let hit_bounds = bounds.intersect(&window.content_mask().bounds);
                if hit_bounds.size.width <= px(0.) || hit_bounds.size.height <= px(0.) {
                    return;
                }
                let inside =
                    window.is_window_active() && hit_bounds.contains(&window.mouse_position());
                state.hover.set(inside);
                if !inside {
                    state.pressed.set(false);
                }
                let goal = if !inside {
                    0.
                } else if state.pressed.get() {
                    1.
                } else {
                    0.76
                };
                let (value, moving) = motion_to(
                    &mut state.transition.borrow_mut(),
                    goal,
                    Instant::now(),
                    hover_curve,
                    Duration::from_millis(150),
                );
                if moving {
                    window.request_animation_frame();
                }
                let level = value.clamp(0., 1.);
                if level > 0.015 {
                    let pressed = ((level - 0.76) / 0.24).clamp(0., 1.);
                    let inset = crate::theme::scaled_px(edge_inset + pressed * press_inset * 0.24)
                        .min(bounds.size.width.min(bounds.size.height) / 4.);
                    let lens = Bounds::new(
                        bounds.origin + point(inset, inset),
                        size(
                            bounds.size.width - inset * 2.,
                            bounds.size.height - inset * 2.,
                        ),
                    );
                    let radius = radius.min(lens.size.height.min(lens.size.width) / 2.);
                    if let Some((strength, frost)) = optics {
                        paint(
                            lens,
                            radius,
                            tint(crate::theme::surface(), level * (0.39 + pressed * 0.15)),
                            level * strength,
                            level * frost,
                            window,
                        );
                    } else {
                        let wash = crate::theme::wash_strong();
                        window.paint_quad(
                            gpui::fill(lens, tint(wash, wash.a * level)).corner_radii(radius),
                        );
                    }
                }
                let motion = Rc::clone(&state);
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, _| {
                    if phase == DispatchPhase::Capture {
                        let inside = window.is_window_active() && hit_bounds.contains(&e.position);
                        if motion.hover.replace(inside) != inside {
                            window.refresh();
                        }
                    }
                });
                let down = Rc::clone(&state);
                window.on_mouse_event(move |e: &MouseDownEvent, phase, window, _| {
                    if phase == DispatchPhase::Capture
                        && e.button == MouseButton::Left
                        && window.is_window_active()
                        && hit_bounds.contains(&e.position)
                    {
                        down.pressed.set(true);
                        window.refresh();
                    }
                });
                window.on_mouse_event(move |e: &MouseUpEvent, phase, window, _| {
                    if phase == DispatchPhase::Capture
                        && e.button == MouseButton::Left
                        && state.pressed.replace(false)
                    {
                        window.refresh();
                    }
                });
            },
        )
        .absolute()
        .inset_0()
        .into_any_element()
    })
}

/// One moving lens underneath a row of equal-width segmented buttons.
pub(crate) fn selection(
    selected: usize,
    width: Pixels,
    gap: Pixels,
    padding: Pixels,
    radius: Pixels,
) -> Option<AnyElement> {
    enabled().then(|| {
        canvas(
            |_, window, cx| {
                window
                    .use_keyed_state("glass-selection", cx, |_, _| {
                        Rc::new(RefCell::new(None::<Transition>))
                    })
                    .read(cx)
                    .clone()
            },
            move |bounds, state: Rc<RefCell<Option<Transition>>>, window, _| {
                let (position, moving) = motion_to(
                    &mut state.borrow_mut(),
                    selected as f32,
                    Instant::now(),
                    spring,
                    SETTLE,
                );
                if moving {
                    window.request_animation_frame();
                }
                let slide = position.clamp(0., 2.);
                let stretch = (slide.fract() * std::f32::consts::PI).sin();
                let swell = width * (0.08 * stretch);
                let lift = padding * (0.25 * stretch);
                let left = padding + (width + gap) * slide - swell / 2.;
                let lens = Bounds::new(
                    bounds.origin + point(left, padding - lift),
                    size(width + swell, bounds.size.height - (padding - lift) * 2.),
                );
                paint(
                    lens,
                    radius,
                    tint(crate::theme::segment_thumb(), 0.66),
                    0.95,
                    0.52,
                    window,
                );
            },
        )
        .absolute()
        .inset_0()
        .into_any_element()
    })
}

/// Benchmarks use memory-only settings, so explicitly opt in through the benchmark process.
#[cfg(test)]
#[test]
fn spring_starts_at_rest_and_settles() {
    assert_eq!(spring(0.), 0.);
    assert_eq!(spring(1.), 1.);
    assert!(spring(0.3) > 1.);
    assert!((spring(0.9) - 1.).abs() < 0.01);
}
