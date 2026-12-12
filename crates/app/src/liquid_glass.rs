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
        bounds, radius, tint, strength, frost, 0.32,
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
        gpui::Animation::new(crate::motion::FAST)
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
    focus: Cell<f32>,
    pressed: Cell<bool>,
    transition: RefCell<Option<Transition>>,
    pressure: RefCell<Option<Transition>>,
    settling: Cell<bool>,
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
    if transition.from == target && transition.to == target {
        return (target, false);
    }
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
    if t >= 1. {
        transition.from = target;
        return (target, false);
    }
    (value, transition.from != transition.to)
}

/// A toolbar lens renders only on hover and while settling after hover or press.
pub(crate) fn button(radius: Pixels) -> Option<AnyElement> {
    hover_surface(radius, 0., 3., Some((1., 0.48)), crate::motion::FAST)
}

pub(crate) fn search_hover(radius: Pixels) -> Option<AnyElement> {
    hover_surface(radius, 1., 1., Some((0.92, 0.28)), crate::motion::FAST)
}

pub(crate) fn navigation_hover(radius: Pixels) -> Option<AnyElement> {
    hover_surface(radius, 0., 4., Some((1.18, 0.34)), crate::motion::FAST)
}

pub(crate) fn shortcut_hover(radius: Pixels) -> Option<AnyElement> {
    hover_surface(radius, 0., 2., Some((0.94, 0.30)), Duration::from_millis(48))
}

/// A flat highlight for small controls where refraction would obscure nearby text.
pub(crate) fn soft_hover(radius: Pixels) -> Option<AnyElement> {
    hover_surface(radius, 0., 4., None, crate::motion::FAST)
}

fn hover_surface(
    radius: Pixels,
    edge_inset: f32,
    press_inset: f32,
    optics: Option<(f32, f32)>,
    duration: Duration,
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
                let tracking = optics.is_some() && crate::motion::enabled();
                if inside && tracking {
                    state.focus.set(f32::from(window.mouse_position().x - bounds.left()));
                }
                if !inside {
                    state.pressed.set(false);
                }
                // A quick click can start before hover has settled. Track pressure separately
                // so it reacts immediately and releases from its current position.
                let (hover, pressed) = if !inside && !state.settling.get() {
                    (0., 0.)
                } else {
                    let now = Instant::now();
                    if !state.settling.get() {
                        state.transition.replace(Some(Transition { from: 0., to: 0., since: now }));
                    }
                    let (hover, moving) = motion_to(
                        &mut state.transition.borrow_mut(),
                        if inside { 1. } else { 0. },
                        now,
                        crate::motion::ease_out,
                        duration,
                    );
                    let (pressed, pressing) = motion_to(
                        &mut state.pressure.borrow_mut(),
                        if state.pressed.get() { 1. } else { 0. },
                        now,
                        crate::motion::ease_out,
                        duration.min(if state.pressed.get() { crate::motion::PRESS } else { crate::motion::FAST }),
                    );
                    state.settling.set(inside || moving || pressing);
                    if moving || pressing {
                        window.request_animation_frame();
                    }
                    (hover, pressed)
                };
                let level = hover * (0.76 + 0.24 * pressed);
                if level > 0.015 {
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
                        let color = tint(crate::theme::surface(), level * (0.29 + pressed * 0.12));
                        #[cfg(windows)]
                        {
                            let focus = if tracking {
                                (state.focus.get() / f32::from(bounds.size.width)).clamp(0.06, 0.94)
                            } else {
                                0.32
                            };
                            window.paint_quad(gpui_windows::liquid_glass_quad(
                                lens, radius, color, level * strength, level * frost, focus,
                            ));
                        }
                        #[cfg(not(windows))]
                        paint(lens, radius, color, level * strength, level * frost, window);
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
                        // Only the hovered lens follows the pointer. Avoid refreshing
                        // for tiny movements or while the pointer is stationary.
                        let moved = inside && tracking
                            && (f32::from(e.position.x - bounds.left()) - motion.focus.get()).abs() >= 3.;
                        if motion.hover.replace(inside) != inside || moved {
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

#[cfg(test)]
#[test]
fn reversing_hover_keeps_the_current_level_and_stops() {
    crate::motion::force_for_test(true);
    let mut state = None;
    let start = Instant::now();
    let mut sample = |ms, target| motion_to(
        &mut state,
        target,
        start + Duration::from_millis(ms),
        crate::motion::ease_out,
        crate::motion::FAST,
    );
    assert_eq!(sample(0, 0.), (0., false));
    assert_eq!(sample(5, 1.), (0., true));
    let midway = sample(45, 1.);
    assert!(midway.0 > 0. && midway.0 < 1.);
    assert_eq!(sample(45, 0.), midway);
    assert_eq!(sample(170, 0.), (0., false));
    crate::motion::force_for_test(false);
    assert_eq!(sample(171, 1.), (1., false));
}

#[cfg(test)]
#[test]
fn spring_starts_at_rest_and_settles() {
    assert_eq!(spring(0.), 0.);
    assert_eq!(spring(1.), 1.);
    assert!(spring(0.3) > 1.);
    assert!((spring(0.9) - 1.).abs() < 0.01);
}
