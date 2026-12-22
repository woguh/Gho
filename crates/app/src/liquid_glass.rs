//! Small, native optical surfaces. The GPUI canvas only emits a quad while enabled.
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::atomic::{AtomicBool, AtomicU8, Ordering},
    time::{Duration, Instant},
};

use crate::motion::{Tween, tween_to};
use gpui::{
    AnyElement, Bounds, DispatchPhase, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, Point, Rgba, Window, canvas, point, prelude::*, px, size,
};

static ENABLED: AtomicBool = AtomicBool::new(false);
/// How strong the reflections are in each [`Area`], in percent.
static LEVELS: [AtomicU8; Area::ALL.len()] = [const { AtomicU8::new(100) }; Area::ALL.len()];

thread_local! {
    static DRAWING: Cell<Area> = const { Cell::new(Area::General) };
}

/// The parts of Gho whose glass is set apart from the rest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Area {
    General,
    Sidebar,
    QuickLook,
    Settings,
    Menus,
}

impl Area {
    pub(crate) const ALL: [Self; 5] =
        [Self::General, Self::Sidebar, Self::QuickLook, Self::Settings, Self::Menus];

    /// How strong its reflections are, from 0 to 1. At 0 it has flat controls in place of glass.
    fn level(self) -> f32 {
        f32::from(LEVELS[self as usize].load(Ordering::Relaxed)) / 100.
    }

    /// The area being drawn.
    pub(crate) fn current() -> Self {
        DRAWING.get()
    }

    /// Glass made until the result is dropped belongs to this area. What is made later, such as by
    /// an animation's closure, has to enter it again.
    pub(crate) fn enter(self) -> Entered {
        Entered(DRAWING.replace(self))
    }
}

/// Puts back the area around it.
#[must_use]
pub(crate) struct Entered(Area);

impl Drop for Entered {
    fn drop(&mut self) {
        DRAWING.set(self.0);
    }
}

pub(crate) fn set_levels(levels: crate::settings::GlassLevels) {
    for area in Area::ALL {
        LEVELS[area as usize].store(levels.get(area), Ordering::Relaxed);
    }
}

const SETTLE: Duration = Duration::from_millis(230);
/// The light of a lens that does not follow the pointer: on its top edge, left of the middle.
#[cfg(windows)]
const STILL_LIGHT: Point<f32> = Point { x: 0.32, y: 0. };

pub(crate) fn set_enabled(enabled: bool) {
    ENABLED.store(enabled, Ordering::Relaxed);
    #[cfg(windows)]
    gpui_windows::set_liquid_glass_enabled(enabled);
}

/// Whether the area being drawn has glass.
pub(crate) fn enabled() -> bool {
    enabled_in(Area::current())
}

pub(crate) fn enabled_in(area: Area) -> bool {
    cfg!(windows) && ENABLED.load(Ordering::Relaxed) && area.level() > 0.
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
    // The lens needs its real radius: "fully round" is a number larger than the pane.
    let radius = radius.min(bounds.size.width.min(bounds.size.height) / 2.);
    #[cfg(windows)]
    window.paint_quad(gpui_windows::liquid_glass_quad(
        bounds, radius, tint, strength, frost, STILL_LIGHT, Area::current().level(),
    ));
    #[cfg(not(windows))]
    {
        let _ = (strength, frost);
        window.paint_quad(gpui::fill(bounds, tint).corner_radii(radius));
    }
}

/// The pane of a popup, as its first child. Owned popups are separate swap chains: Windows blurs what
/// is behind them, and this lays the tint and the light on the rim over it.
pub(crate) fn popup_pane(radius: Pixels) -> AnyElement {
    canvas(
        |_, _, _| (),
        move |mut bounds, _, window, _| {
            // In a list that scrolls, the pane stays where the list is.
            let mask = window.content_mask().bounds;
            if (mask.size.height - bounds.size.height).abs() < px(1.) {
                bounds.origin.y = mask.top();
            }
            #[cfg(windows)]
            if enabled_in(Area::Menus) {
                let shine = Area::Menus.level();
                let pane = crate::theme::popup_glass();
                window.paint_quad(gpui_windows::liquid_glass_sheet(bounds, radius, pane, 1., shine));
                return;
            }
            window.paint_quad(gpui::fill(bounds, crate::theme::overlay()).corner_radii(radius));
        },
    )
    .absolute()
    .inset_0()
    .into_any_element()
}

pub(crate) fn popup_animation(fallback: gpui::Animation) -> gpui::Animation {
    if enabled_in(Area::Menus) {
        gpui::Animation::new(crate::motion::FAST)
    } else {
        fallback
    }
}

pub(crate) fn popup_motion(t: f32) -> f32 {
    if enabled_in(Area::Menus) {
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
        let area = Area::current();
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let _area = area.enter();
                paint(bounds, radius, tint, strength, frost, window);
            },
        )
        .absolute()
        .inset_0()
        .into_any_element()
    })
}

#[derive(Default)]
struct LensState {
    hover: Cell<bool>,
    light: Cell<Option<Light>>,
    pressed: Cell<bool>,
    transition: RefCell<Option<Tween>>,
    pressure: RefCell<Option<Tween>>,
    settling: Cell<bool>,
}

/// The light on a lens glides after the pointer instead of jumping with it.
#[derive(Clone, Copy)]
struct Light {
    at: Point<f32>,
    since: Instant,
}

impl Light {
    /// Where the light is now on its way to the pointer, and whether it still has some way to go.
    /// It comes on right under a pointer that has just arrived.
    fn follow(light: &Cell<Option<Self>>, pointer: Point<f32>, now: Instant) -> (Point<f32>, bool) {
        let mut at = pointer;
        if let Some(last) = light.get() {
            // A long gap is a pointer that rested and moves again, not a slow frame.
            let step = now.saturating_duration_since(last.since).as_secs_f32().min(0.034);
            let left = (-step / 0.045).exp();
            at.x += (last.at.x - pointer.x) * left;
            at.y += (last.at.y - pointer.y) * left;
        }
        let moving = (at.x - pointer.x).abs().max((at.y - pointer.y).abs()) > 0.75;
        if !moving {
            at = pointer;
        }
        light.set(Some(Self { at, since: now }));
        (at, moving)
    }
}

/// A toolbar lens renders only on hover and while settling after hover or press.
pub(crate) fn button(radius: Pixels) -> Option<AnyElement> {
    hover_surface(radius, 3., Some((1., 0.48)), crate::motion::FAST)
}

/// The search box: the lens is as large as the box, so its lit rim takes the place of the outline.
pub(crate) fn search_hover(radius: Pixels) -> Option<AnyElement> {
    hover_surface(radius, 1., Some((1.12, 0.4)), crate::motion::FAST)
}

pub(crate) fn navigation_hover(radius: Pixels) -> Option<AnyElement> {
    hover_surface(radius, 4., Some((1.12, 0.4)), crate::motion::FAST)
}

pub(crate) fn shortcut_hover(radius: Pixels) -> Option<AnyElement> {
    hover_surface(radius, 2., Some((1., 0.34)), Duration::from_millis(48))
}

/// How a button in a bar answers the pointer: with a lens under its content, or a wash where glass is
/// off. Goes before the content.
pub(crate) fn hover<E: InteractiveElement + ParentElement + Styled>(el: E, radius: Pixels) -> E {
    hover_with(el, radius, |s| s)
}

/// [`hover`] with more to change under the pointer, such as the text color.
pub(crate) fn hover_with<E: InteractiveElement + ParentElement + Styled>(
    el: E,
    radius: Pixels,
    style: impl FnOnce(gpui::StyleRefinement) -> gpui::StyleRefinement,
) -> E {
    match button(radius) {
        Some(lens) => el.child(lens).hover(style),
        None => el.hover(|s| style(s.bg(crate::theme::wash()))),
    }
}

/// A flat highlight for small controls where refraction would obscure nearby text.
pub(crate) fn soft_hover(radius: Pixels) -> Option<AnyElement> {
    hover_surface(radius, 4., None, crate::motion::FAST)
}

fn hover_surface(
    radius: Pixels,
    press_inset: f32,
    optics: Option<(f32, f32)>,
    duration: Duration,
) -> Option<AnyElement> {
    (optics.is_none() || enabled()).then(|| {
        let shine = Area::current().level();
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
                let on_lens = move |position: Point<Pixels>| {
                    let at = position - bounds.origin;
                    point(f32::from(at.x), f32::from(at.y))
                };
                if !inside {
                    state.pressed.set(false);
                }
                // A quick click can start before hover has settled. Track pressure separately
                // so it reacts immediately and releases from its current position.
                let (hover, pressed) = if !inside && !state.settling.get() {
                    // The next visit lights up where the pointer comes in.
                    state.light.set(None);
                    (0., 0.)
                } else {
                    let now = Instant::now();
                    if !state.settling.get() {
                        state.transition.replace(Some(Tween { from: 0., to: 0., since: now }));
                    }
                    let (hover, moving) = tween_to(
                        &mut state.transition.borrow_mut(),
                        if inside { 1. } else { 0. },
                        now,
                        crate::motion::ease_out,
                        duration,
                    );
                    // It gives way at once, and springs back when let go.
                    let (target, curve, time): (f32, fn(f32) -> f32, _) = if state.pressed.get() {
                        (1., crate::motion::ease_out, crate::motion::PRESS)
                    } else {
                        (0., spring, SETTLE)
                    };
                    let (pressed, pressing) =
                        tween_to(&mut state.pressure.borrow_mut(), target, now, curve, time);
                    state.settling.set(inside || moving || pressing);
                    if moving || pressing {
                        window.request_animation_frame();
                    }
                    (hover, pressed)
                };
                let held = pressed.clamp(0., 1.);
                let level = hover * (0.8 + 0.2 * held);
                if level > 0.015 {
                    // A lens swells to its size as it appears.
                    let grow = if optics.is_some() { 2. * (1. - hover) } else { 0. };
                    let inset = crate::theme::scaled_px(grow + pressed * press_inset * 0.3)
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
                        // The fainter the reflections, the more a plain wash says what is pointed at.
                        let wash = crate::theme::wash_strong();
                        window.paint_quad(
                            gpui::fill(lens, tint(wash, wash.a * level * (1. - shine)))
                                .corner_radii(radius),
                        );
                        let color = tint(crate::theme::surface(), level * (0.29 + held * 0.12));
                        #[cfg(windows)]
                        {
                            let light = if tracking {
                                let at = if inside {
                                    let pointer = on_lens(window.mouse_position());
                                    let (at, gliding) =
                                        Light::follow(&state.light, pointer, Instant::now());
                                    if gliding {
                                        window.request_animation_frame();
                                    }
                                    at
                                } else {
                                    state.light.get().map_or_else(Point::default, |light| light.at)
                                };
                                point(
                                    at.x / f32::from(bounds.size.width),
                                    at.y / f32::from(bounds.size.height),
                                )
                            } else {
                                STILL_LIGHT
                            };
                            window.paint_quad(gpui_windows::liquid_glass_quad(
                                lens, radius, color, level * strength, level * frost, light, shine,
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
                            && motion.light.get().is_some_and(|light| {
                                let to = on_lens(e.position);
                                (to.x - light.at.x).abs().max((to.y - light.at.y).abs()) >= 2.
                            });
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
        let area = Area::current();
        canvas(
            |_, window, cx| {
                window
                    .use_keyed_state("glass-selection", cx, |_, _| {
                        Rc::new(RefCell::new(None::<Tween>))
                    })
                    .read(cx)
                    .clone()
            },
            move |bounds, state: Rc<RefCell<Option<Tween>>>, window, _| {
                let (position, moving) = tween_to(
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
                let _area = area.enter();
                window.paint_drop_shadows(lens, radius.into(), &crate::theme::elev_thumb());
                paint(
                    lens,
                    radius,
                    tint(crate::theme::segment_thumb(), 0.6),
                    1.1,
                    0.45,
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
    let mut sample = |ms, target| tween_to(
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

#[cfg(test)]
#[test]
fn the_light_glides_to_the_pointer_and_rests_there() {
    let light = Cell::new(None);
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    assert_eq!(Light::follow(&light, point(10., 5.), at(0)), (point(10., 5.), false));
    let (halfway, moving) = Light::follow(&light, point(90., 5.), at(16));
    assert!(moving && halfway.x > 10. && halfway.x < 90.);
    let frames = (2..60).take_while(|n| Light::follow(&light, point(90., 5.), at(n * 16)).1);
    assert!(frames.count() < 30, "it stops asking for frames");
    assert_eq!(light.get().map(|light| light.at), Some(point(90., 5.)));
}

#[cfg(test)]
#[test]
fn an_area_ends_with_what_draws_it() {
    assert_eq!(Area::current(), Area::General);
    {
        let _settings = Area::Settings.enter();
        assert_eq!(Area::current(), Area::Settings);
        {
            let _menus = Area::Menus.enter();
            assert_eq!(Area::current(), Area::Menus);
        }
        assert_eq!(Area::current(), Area::Settings);
    }
    assert_eq!(Area::current(), Area::General);
}
