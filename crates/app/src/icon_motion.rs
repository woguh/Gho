//! Native, one-shot motion for controls. File rows keep their static SVGs.
//! Adapted from AnimateIcons (see licenses/AnimateIcons-LICENSE.txt).
use crate::{assets::Icon, motion, theme};
use gpui::{
    App, Bounds, Div, Entity, HitboxBehavior, Hsla, Pixels, Rgba, Stateful, TransformationMatrix as Matrix, Window, canvas,
    point, prelude::*, radians, size, svg,
};
use std::{
    cell::{Cell, OnceCell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

#[path = "icon_motion_cue.rs"]
mod cue;
pub(crate) use cue::{Cue, cue_icon};

const fn duration_ms(icon: Icon) -> u64 {
    use Icon::*;
    match icon {
        Trash => 900,
        Settings | KfDownload | Cut => 600,
        Refresh | Copy | KfMusic | Drive | Theme | Terminal | Cloud | Info
        | SymStar | SymHeart | SymGame | SymWork | SymBook | SymRocket => 450,
        FolderFront | SymCode => 400,
        ArrowLeft | ArrowRight | ArrowUp | Plus => 280,
        Search | Pin | Rename | ViewGrid | ViewPictures | ViewList | KfDocuments | KfVideos | More | Menu | Bolt | Power
        | OpenWith | GitHub => 400,
        Sidebar | FolderPlus | Paste | CopyPath | Undo | Redo | ViewColumns | Preview | Split
        | Sort | Filter | KfHome | KfDesktop | KfPictures | Folder
        | External | TabOpen | Zip | Explorer | NetDrive => 350,
        _ => 0,
    }
}

#[derive(Default, Clone, Copy)]
struct Hover {
    inside: bool,
    start: Option<Instant>,
}

impl Hover {
    fn change(&mut self, inside: bool) {
        if self.inside != inside {
            self.inside = inside;
            self.start = inside.then(Instant::now);
        }
    }

    fn progress(&mut self, icon: Icon, now: Instant) -> Option<f32> {
        let duration = Duration::from_millis(duration_ms(icon));
        let elapsed = now.saturating_duration_since(self.start?);
        if elapsed >= duration {
            self.start = None;
            return None;
        }
        Some(elapsed.as_secs_f32() / duration.as_secs_f32())
    }
}

type Button = Stateful<Div>;

pub(crate) fn place(button: Button, icon: Icon, edge: Pixels, color: Rgba) -> Button {
    // A plain folder is drawn with the file list's artwork, which stays still.
    if !motion::enabled() || duration_ms(icon) == 0 || icon == Icon::Folder {
        return button.child(crate::assets::tinted(icon, edge, color));
    }
    let (line, fill) = match (theme::place_tint(icon), icon.tint_layer()) {
        (Some((line, tint)), Some(mask)) => (line, Some((mask, tint))),
        _ => (color, None),
    };
    control(button, icon, edge, line, None, fill, |_, _, _| {})
}

/// The folder artwork in a folder's own colors, back and front: its front half opens.
pub(crate) fn folder(button: Button, edge: Pixels, (back, front): (Rgba, Rgba)) -> Button {
    control(button, Icon::FolderFront, edge, front, None, Some((Icon::FolderBack, back)), |_, _, _| {})
}

pub(crate) fn attach(
    button: Button,
    icon: Icon,
    edge: Pixels,
    color: Rgba,
    hover_color: Option<Rgba>,
) -> Button {
    let icon = if icon == Icon::Link {
        Icon::CopyPath
    } else {
        icon
    };
    if !motion::enabled() || duration_ms(icon) == 0 {
        return button.child(
            svg()
                .path(icon.path())
                .size(edge)
                .flex_none()
                .text_color(color),
        );
    }
    control(button, icon, edge, color, hover_color, None, |_, _, _| {})
}

/// Menu hover and motion share the button's existing hitbox.
pub(crate) fn menu(
    button: Button,
    icon: Icon,
    color: Rgba,
    listener: impl Fn(&bool, &mut Window, &mut App) + 'static,
) -> Button {
    if !motion::enabled() || duration_ms(icon) == 0 {
        return button.on_hover(listener).child(
            svg()
                .path(icon.path())
                .size(theme::icon())
                .flex_none()
                .text_color(color),
        );
    }
    control(button, icon, theme::icon(), color, None, None, listener)
}

fn control(
    button: Button,
    icon: Icon,
    edge: Pixels,
    color: Rgba,
    hover_color: Option<Rgba>,
    fill: Option<(Icon, Rgba)>,
    listener: impl Fn(&bool, &mut Window, &mut App) + 'static,
) -> Button {
    let slot = Rc::new(OnceCell::<Entity<Cell<Hover>>>::new());
    let input = slot.clone();
    button
        .on_hover(move |inside, window, cx| {
            if let Some(entity) = input.get() {
                let cell = entity.read(cx);
                let mut state = cell.get();
                let repaint = *inside || state.start.is_some() || hover_color.is_some();
                state.change(*inside);
                cell.set(state);
                if repaint {
                    cx.notify(entity.entity_id());
                }
            }
            listener(inside, window, cx);
        })
        .child(
            canvas(
                move |_, window, cx| {
                    let entity =
                        window.use_keyed_state(("icon-motion", icon as usize), cx, |_, _| {
                            Cell::new(Hover::default())
                        });
                    let _ = slot.set(entity.clone());
                    entity
                },
                move |bounds, entity, window, cx| {
                    let cell = entity.read(cx);
                    let mut state = cell.get();
                    let ink: Hsla = if state.inside {
                        hover_color.unwrap_or(color)
                    } else {
                        color
                    }
                    .into();
                    // No clock queries, transforms, or frame requests for resting icons.
                    let progress = state.start.and_then(|_| {
                        if cx.reduce_motion() || !in_use(window, cx) {
                            state.start = None;
                            None
                        } else {
                            state.progress(icon, Instant::now())
                        }
                    });
                    if state.start.is_none() && cell.get().start.is_some() {
                        cell.set(state);
                    }
                    let Some(t) = progress else {
                        if let Some((mask, tint)) = fill {
                            let _ = window.paint_svg(
                                bounds,
                                mask.path().into(),
                                None,
                                Matrix::unit(),
                                tint.into(),
                                cx,
                            );
                        }
                        let _ = window.paint_svg(
                            bounds,
                            icon.path().into(),
                            None,
                            Matrix::unit(),
                            ink,
                            cx,
                        );
                        return;
                    };
                    window.request_animation_frame();
                    let mut paint = |path: &'static str, p: Pose, tint: Hsla| {
                        paint_pose(bounds, path, p, tint, window, cx);
                    };
                    if let Some((mask, tint)) = fill {
                        let pose = match icon {
                            Icon::KfDownload
                            | Icon::KfDesktop
                            | Icon::KfDocuments
                            | Icon::KfHome
                            | Icon::KfMusic
                            | Icon::Cloud
                            | Icon::NetDrive => pose(icon, 0, t),
                            _ => STILL,
                        };
                        paint(mask.path(), pose, tint.into());
                    }
                    if matches!(icon, Icon::Settings | Icon::Trash | Icon::Refresh) {
                        layers(icon, t, |layer, x, y, angle, sx, sy, dy, alpha| {
                            paint(
                                layer.path(),
                                Pose {
                                    x,
                                    y,
                                    angle,
                                    sx,
                                    sy,
                                    dy,
                                    alpha,
                                    ..STILL
                                },
                                ink,
                            );
                        });
                    } else if icon.parts().is_empty() {
                        paint(icon.path(), pose(icon, 0, t), ink);
                    } else {
                        for (index, path) in icon.parts().iter().enumerate() {
                            paint(path, pose(icon, index, t), ink);
                        }
                    }
                },
            )
            .size(edge)
            .flex_none(),
        )
}

/// The X on a tab. Under the pointer a faint red disc grows out of it while it turns red and makes a
/// quarter turn, which leaves it looking the same; it all folds back when the pointer leaves.
pub(crate) fn tab_close(button: Button) -> Button {
    #[derive(Default)]
    struct State {
        tween: Option<motion::Tween>,
        painted: bool,
    }
    let slot = Rc::new(OnceCell::<Entity<RefCell<State>>>::new());
    let input = slot.clone();
    button
        .on_hover(move |_, _, cx| {
            if let Some(entity) = input.get() {
                cx.notify(entity.entity_id());
            }
        })
        .child(
            canvas(
                move |bounds, window, cx| {
                    let entity = window.use_keyed_state("tab-close-motion", cx, |_, _| {
                        RefCell::new(State::default())
                    });
                    let _ = slot.set(entity.clone());
                    let mut state = entity.read(cx).borrow_mut();
                    // Laid out but not painted last time: the tab hid its button. It starts over
                    // from rest instead of showing the end of the last hover.
                    if !std::mem::take(&mut state.painted) {
                        state.tween = None;
                        let _ = motion::tween_to(
                            &mut state.tween, 0., Instant::now(), motion::ease_out, motion::FAST,
                        );
                    }
                    drop(state);
                    (entity, window.insert_hitbox(bounds, HitboxBehavior::Normal))
                },
                |bounds, (entity, hitbox), window, cx| {
                    let over = hitbox.is_hovered(window) && !cx.has_active_drag();
                    let target = f32::from(u8::from(over));
                    let moves = motion::enabled() && !cx.reduce_motion();
                    let mut state = entity.read(cx).borrow_mut();
                    state.painted = true;
                    if !moves {
                        state.tween = None;
                    }
                    let (t, moving) = motion::tween_to(
                        &mut state.tween, target, Instant::now(), motion::ease_out, motion::FAST,
                    );
                    drop(state);
                    if moving {
                        window.request_animation_frame();
                    }
                    let at = |edge: Pixels| {
                        Bounds::centered_at(bounds.center(), size(edge, edge))
                    };
                    if t > 0. {
                        let edge = theme::scaled_px(18.) * (0.5 + 0.5 * t);
                        let mut red = Hsla::from(theme::TAB_CLOSE_DISC);
                        red.a *= t;
                        window.paint_quad(gpui::fill(at(edge), red).corner_radii(edge / 2.));
                    }
                    let ink = theme::blend(theme::text_muted(), theme::on_tab_close(), t);
                    let pose = Pose { angle: if moves { 90. * t } else { 0. }, ..STILL };
                    paint_pose(at(theme::icon()), Icon::TabClose.path(), pose, ink.into(), window, cx);
                },
            )
            .size_full(),
        )
}

/// Whether Gho is the program in use. A menu's window is never the active one itself: it is open
/// only while the window it belongs to is.
fn in_use(window: &Window, cx: &App) -> bool {
    window.is_window_active() || cx.active_window().is_some()
}

/// One layer of an icon drawn in `bounds`, moved, turned and scaled by `p`.
fn paint_pose(
    bounds: Bounds<Pixels>,
    path: &'static str,
    p: Pose,
    mut tint: Hsla,
    window: &mut Window,
    cx: &mut App,
) {
    if p.alpha <= 0. {
        return;
    }
    let scale = window.scale_factor();
    let origin = bounds.origin.scale(scale);
    let unit = (bounds.size.width / 24.).scale(scale);
    let mut m = Matrix::unit().translate(point(unit * p.dx, unit * p.dy));
    if p.angle != 0. || p.sx != 1. || p.sy != 1. {
        let pivot = origin + point(unit * p.x, unit * p.y);
        m = m.translate(pivot);
        if p.angle != 0. {
            m = m.rotate(radians(p.angle.to_radians()));
        }
        m = m
            .scale(size(p.sx, p.sy))
            .translate(point(pivot.x * -1., pivot.y * -1.));
    }
    tint.a *= p.alpha;
    let _ = window.paint_svg(bounds, path.into(), None, m, tint, cx);
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Pose {
    x: f32,
    y: f32,
    dx: f32,
    dy: f32,
    angle: f32,
    sx: f32,
    sy: f32,
    alpha: f32,
}
const STILL: Pose = Pose {
    x: 12.,
    y: 12.,
    dx: 0.,
    dy: 0.,
    angle: 0.,
    sx: 1.,
    sy: 1.,
    alpha: 1.,
};

fn pulse(t: f32) -> f32 {
    motion::ease_in_out(1. - (2. * t - 1.).abs())
}
fn offset(t: f32, index: usize, step: f32, count: usize) -> f32 {
    ((t - step * index as f32) / (1. - step * (count - 1) as f32)).clamp(0., 1.)
}
fn beats(t: f32, a: f32, b: f32, c: f32) -> f32 {
    let values = [0., a, b, c, 0.];
    let i = ((4. * t) as usize).min(3);
    values[i] + (values[i + 1] - values[i]) * motion::ease_in_out(4. * t - i as f32)
}
/// How far the scissors are shut (1) in one snip: they open a little wider first (below 0), snap
/// shut, stay so for a moment, and ease open again just past where they rest.
fn snip(t: f32) -> f32 {
    const STOPS: [(f32, f32); 6] = [(0., 0.), (0.26, -0.24), (0.48, 1.), (0.56, 1.), (0.86, -0.08), (1., 0.)];
    let i = STOPS[1..5].iter().filter(|(at, _)| t >= *at).count();
    let ((from, a), (to, b)) = (STOPS[i], STOPS[i + 1]);
    a + (b - a) * motion::ease_in_out(((t - from) / (to - from)).clamp(0., 1.))
}
fn pose(icon: Icon, i: usize, t: f32) -> Pose {
    use Icon::*;
    use motion::ease_in_out as smooth;
    let mut p = STILL;
    let bump = |a, b| keys(t, [0.35, 0.7], [0., a, b, 0.], smooth);
    match icon {
        ArrowLeft | ArrowRight | ArrowUp => {
            let d = keys(t, [0.2, 0.6], [0., 2., -4., 0.], smooth);
            if icon == ArrowUp {
                p.dy = d;
            } else {
                p.dx = if icon == ArrowLeft { d } else { -d };
            }
        }
        Plus | FolderPlus => {
            if icon == FolderPlus {
                p.dy = bump(-1.2, 0.4);
                p.y = 13.;
            }
            if icon == Plus || i == 1 {
                p.angle = 90. * smooth(t);
                p.sx = 1. + 0.2 * pulse(t);
                p.sy = p.sx;
            }
        }
        Search => {
            p.dx = beats(t, 2., -2., 1.);
            p.dy = beats(t, -1., 2., -1.);
            p.angle = beats(t, 6., -6., 4.);
        }
        Sidebar if i > 0 => {
            p.dx = if i == 1 {
                3. * pulse(offset(t, 0, 0.08, 2))
            } else {
                1.5 * pulse(offset(t, 1, 0.08, 2))
            };
        }
        Pin => {
            p.y = 22.;
            p.angle = beats(t, -9., 7., -3.);
            p.dy = bump(1., 0.3);
        }
        More => {
            p.dy = keys(
                offset(t, i, 0.14, 3),
                [0.4, 0.75],
                [0., -3., 0.6, 0.],
                smooth,
            )
        }
        Copy => {
            p.dx = if i == 0 {
                p.x = 15.;
                p.y = 15.;
                p.angle = 360. * smooth(t);
                -3. * pulse(t)
            } else {
                3. * pulse(t)
            };
            p.dy = p.dx;
        }
        // Handle and blade by turns, all around the screw. The blades shut all the way; the
        // handles, which would run into each other, only squeeze.
        Cut => {
            let reach = if i % 2 == 0 { 15. } else { 40. };
            p.angle = snip(t) * if i < 2 { -reach } else { reach };
        }
        Paste if i == 0 => {
            p.dx = keys(t, [0.4, 0.75], [0., -3., 0.8, 0.], smooth);
            p.alpha = keys(t, [0.4, 0.75], [1., 0.4, 1., 1.], smooth);
        }
        Paste if i == 2 => p.dy = -1.5 * pulse(t),
        Rename => {
            p.x = 3.;
            p.y = 21.;
            p.angle = beats(t, -4.5, 4., -2.);
        }
        CopyPath => {
            let d = if i == 0 { pulse(t) } else { -pulse(t) };
            p.dx = 2. * d;
            p.angle = 3. * d;
        }
        Undo | Redo => {
            p.y = 17.;
            p.angle = if icon == Undo {
                bump(-12., 3.)
            } else {
                bump(10., -3.)
            };
        }
        ViewGrid => {
            p.x = if i == 0 || i == 3 { 6.5 } else { 17.5 };
            p.y = if i < 2 { 6.5 } else { 17.5 };
            p.sx = keys(
                offset(t, i, 0.125, 4),
                [0.35, 0.7],
                [1., 0.85, 1.05, 1.],
                smooth,
            );
            p.sy = p.sx;
        }
        ViewPictures => {
            // The tiles settle into place one after another, from above and below.
            let v = pulse(offset(t, i, 0.14, 4));
            p.dy = if i == 0 || i == 2 { -1.6 * v } else { 1.6 * v };
            p.alpha = 1. - 0.35 * v;
        }
        ViewList => {
            p.x = 2.;
            p.sx = 1. - 0.45 * pulse(offset(t, i, 0.16, 3));
        }
        // The two panes part a little and come back.
        Split => {
            let out = keys(t, [0.4, 0.8], [0., 1.5, -0.4, 0.], smooth);
            p.dx = if i == 0 { -out } else { out };
        }
        ViewColumns if i > 0 => {
            p.dx = keys(
                offset(t, i - 1, 0.12, icon.parts().len() - 1),
                [0.35, 0.7],
                [0., 2., -0.5, 0.],
                smooth,
            )
        }
        Preview if i == 1 => p.dx = keys(t, [0.45, 0.8], [0., 4., -1., 0.], smooth),
        Sort => {
            p.dy = if i == 0 {
                3. * pulse(t)
            } else {
                -3. * pulse(t)
            }
        }
        Filter => {
            let v = pulse(offset(t, i, 0.13, 3));
            p.sx = 1. - 0.65 * v;
            p.alpha = 1. - 0.4 * v;
        }
        KfHome => {
            p.y = 21.;
            p.sx = keys(t, [0.35, 0.75], [1., 0.8, 1.06, 1.], smooth);
            p.sy = p.sx;
            if i == 1 {
                p.alpha = 1. - keys(t, [0.17, 0.35], [0., 1., 1., 0.], smooth);
            }
        }
        KfDesktop if i == 0 => {
            p.y = 17.;
            p.angle = beats(t, -5., 4., -2.);
        }
        KfDownload if i == 0 => {
            p.sx = keys(t, [0.35, 0.7], [1., 1.1, 0.96, 1.], smooth);
            p.sy = p.sx;
        }
        KfDownload => p.dy = bump(2., -0.5),
        KfDocuments => {
            p.sx = keys(t, [0.4, 0.75], [1., 1.08, 0.98, 1.], smooth);
            p.sy = p.sx;
            if i > 0 {
                let v = pulse(offset(t, i - 1, 0.16, 3));
                p.alpha = 1. - v;
                p.sx *= 1. - 0.85 * v;
            }
        }
        KfPictures if i == 1 => {
            p.x = 9.;
            p.y = 9.;
            p.sx = 1. + bump(0.35, -0.1);
            p.sy = p.sx;
        }
        KfPictures if i == 2 => {
            p.y = 21.;
            p.sy = keys(
                offset(t, 1, 0.1, 2),
                [0.35, 0.7],
                [1., 1.15, 0.97, 1.],
                smooth,
            );
        }
        KfMusic => {
            p.angle = beats(t, -6., 0., 5.);
            p.dy = beats(t, -2., 0., -1.2);
            if i > 0 {
                let (x, y) = if i == 1 { (6., 18.) } else { (18., 16.) };
                let (sin, cos) = p.angle.to_radians().sin_cos();
                p.x = x;
                p.y = y;
                p.dx = (x - 12.) * (cos - 1.) - (y - 12.) * sin;
                p.dy += (y - 12.) * (cos - 1.) + (x - 12.) * sin;
                p.sx = 1.
                    + if i == 1 {
                        beats(t, 0.2, 0., 0.)
                    } else {
                        beats(t, 0., 0., 0.2)
                    };
                p.sy = p.sx;
            }
        }
        KfVideos if i == 0 => p.sy = 1. - beats(t, 0.9, 0., 0.9),
        Drive if i != 1 => {
            p.alpha = 1. - beats(offset(t, usize::from(i == 0), 0.15, 2), 0.85, 0., 0.85)
        }
        Theme => p.angle = 360. * smooth(t),
        Folder => {
            p.y = 21.;
            p.dy = bump(-2., 0.4);
            p.sy = keys(t, [0.35, 0.7], [1., 1.06, 0.95, 1.], smooth);
        }
        // The front half tips open, hinged at the bottom.
        FolderFront => {
            p.y = 20.;
            p.sy = keys(t, [0.4, 0.75], [1., 0.72, 1.04, 1.], smooth);
        }
        SymStar => {
            p.y = 12.4;
            p.angle = 360. * smooth(t);
            p.sx = keys(t, [0.35, 0.7], [1., 0.8, 1.12, 1.], smooth);
            p.sy = p.sx;
        }
        // Two beats, the second one softer.
        SymHeart => {
            p.sx = 1. + beats(t, 0.2, -0.04, 0.12);
            p.sy = p.sx;
        }
        // The controller rocks, and its two buttons blink one after the other.
        SymGame => {
            p.angle = beats(t, -10., 8., -4.);
            if i > 1 {
                p.alpha = 1. - pulse(offset(t, i - 2, 0.35, 2));
            }
        }
        SymCode if i > 0 => {
            let out = bump(1.8, -0.5);
            p.dx = if i == 1 { -out } else { out };
        }
        // Swings from its handle.
        SymWork => {
            p.y = 4.;
            p.angle = beats(t, -12., 9., -4.);
        }
        // Closes toward the spine and falls open again.
        SymBook => p.sx = keys(t, [0.4, 0.75], [1., 0.45, 1.06, 1.], smooth),
        SymRocket => {
            p.dy = keys(t, [0.45, 0.8], [0., -2.6, 0.5, 0.], smooth);
            if i == 1 {
                p.y = 18.;
                p.sy = keys(t, [0.45, 0.8], [1., 2., 0.8, 1.], smooth);
            }
        }
        Menu if i > 0 => {
            p.x = 7.5;
            p.sx = 1. - 0.6 * pulse(offset(t, i - 1, 0.16, 3));
        }
        Bolt => {
            p.angle = beats(t, -10., 8., -4.);
            p.sx = 1. + 0.15 * pulse(t);
            p.sy = p.sx;
        }
        Power if i == 0 => p.dy = bump(3., -0.8),
        Power => p.angle = beats(t, -14., 8., -4.),
        // The "i" is too small to move by itself: the whole badge turns over like a coin.
        Info => {
            let turn = (std::f32::consts::PI * smooth(t)).cos().abs().max(0.06);
            p.sy = 1. + 0.14 * pulse(t);
            p.sx = turn * p.sy;
        }
        // The arrow sets off and comes back.
        External if i == 0 => {
            p.dx = bump(2.5, -0.6);
            p.dy = -p.dx;
        }
        TabOpen if i == 1 => {
            p.dx = bump(1.8, -0.5);
            p.dy = -p.dx;
        }
        Terminal if i == 1 => p.dx = bump(2., -0.5),
        Terminal if i == 2 => p.alpha = 1. - beats(t, 0.9, 0., 0.9),
        Zip if i == 0 => p.dy = bump(-2., 0.4),
        Zip if i == 2 => p.dy = bump(2.5, -0.5),
        OpenWith if i < 3 => {
            p.x = if i == 1 { 16.9 } else { 7.1 };
            p.y = if i == 2 { 16.9 } else { 7.1 };
            p.sx = keys(
                offset(t, i, 0.125, 3),
                [0.35, 0.7],
                [1., 0.85, 1.05, 1.],
                smooth,
            );
            p.sy = p.sx;
        }
        OpenWith => {
            p.dx = bump(1.8, -0.5);
            p.dy = -p.dx;
        }
        Explorer if i == 1 => p.dy = bump(-2., 0.5),
        NetDrive if i == 0 => p.dy = bump(-1.6, 0.4),
        Cloud => p.dx = beats(t, -1.5, 1.5, -0.8),
        GitHub => p.angle = beats(t, -10., 8., -4.),
        _ => {}
    }
    p
}

// The supplied curves use easing within each interval, including the lid's hold.
fn keys(t: f32, stops: [f32; 2], values: [f32; 4], ease: fn(f32) -> f32) -> f32 {
    let times = [0., stops[0], stops[1], 1.];
    let i = usize::from(t >= stops[0]) + usize::from(t >= stops[1]);
    let local = ((t - times[i]) / (times[i + 1] - times[i])).clamp(0., 1.);
    values[i] + (values[i + 1] - values[i]) * ease(local)
}

// Pivot and translation use the original 24-unit view box, independent of DPI.
fn layers(icon: Icon, t: f32, mut draw: impl FnMut(Icon, f32, f32, f32, f32, f32, f32, f32)) {
    use motion::ease_in_out as smooth;
    match icon {
        Icon::Settings => {
            let angle = 60. * smooth(t);
            let hub = keys(t * 1.2, [0.35, 0.7], [1., 0.8, 1.1, 1.], smooth);
            draw(Icon::SettingsRing, 12., 12., angle, 1., 1., 0., 1.);
            draw(Icon::SettingsHub, 12., 12., 0., hub, hub, 0., 1.);
        }
        Icon::Trash => {
            let drop = keys(t, [0.35, 0.6], [0., 1., 1., 0.], smooth);
            let bounce = keys(t, [0.55, 0.75], [0., 0., 1., 0.], motion::ease_out);
            let lid = keys(t, [0.2, 0.55], [0., -24., -24., 0.], smooth);
            draw(Icon::TrashBars, 12., 12., 0., 1., 1., 5. * drop, 1. - drop);
            draw(
                Icon::TrashBody,
                12.,
                22.,
                0.,
                1.,
                1. - 0.06 * bounce,
                bounce,
                1.,
            );
            draw(Icon::TrashLid, 3., 6., lid, 1., 1., 0., 1.);
        }
        Icon::Refresh => {
            let zoom = 0.9 + 0.1 * smooth((2. * t - 1.).abs());
            draw(icon, 12., 12., 360. * smooth(t), zoom, zoom, 0., 1.);
        }
        _ => draw(icon, 12., 12., 0., 1., 1., 0., 1.),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NEW: &[Icon] = &[
        Icon::ArrowLeft,
        Icon::ArrowRight,
        Icon::ArrowUp,
        Icon::Plus,
        Icon::Search,
        Icon::Sidebar,
        Icon::FolderPlus,
        Icon::Pin,
        Icon::More,
        Icon::Copy,
        Icon::Cut,
        Icon::Paste,
        Icon::Rename,
        Icon::CopyPath,
        Icon::Undo,
        Icon::Redo,
        Icon::ViewGrid,
        Icon::ViewList,
        Icon::ViewColumns,
        Icon::ViewPictures,
        Icon::Preview,
        Icon::Split,
        Icon::Sort,
        Icon::Filter,
        Icon::KfHome,
        Icon::KfDesktop,
        Icon::KfDownload,
        Icon::KfDocuments,
        Icon::KfPictures,
        Icon::KfMusic,
        Icon::KfVideos,
        Icon::Drive,
        Icon::Theme,
        Icon::Folder,
        Icon::Menu,
        Icon::Bolt,
        Icon::Power,
        Icon::Info,
        Icon::External,
        Icon::TabOpen,
        Icon::Terminal,
        Icon::Zip,
        Icon::OpenWith,
        Icon::Explorer,
        Icon::NetDrive,
        Icon::Cloud,
        Icon::GitHub,
        Icon::FolderFront,
        Icon::SymStar,
        Icon::SymHeart,
        Icon::SymGame,
        Icon::SymCode,
        Icon::SymWork,
        Icon::SymBook,
        Icon::SymRocket,
    ];

    #[test]
    fn new_controls_move_once_and_finish_at_rest() {
        for &icon in NEW {
            let mut state = Hover::default();
            state.change(true);
            let start = state.start.unwrap();
            let ms = duration_ms(icon);
            if matches!(icon, Icon::KfDownload | Icon::Cut) {
                assert_eq!(ms, 600);
            } else {
                assert!((250..=450).contains(&ms));
            }
            assert!(
                state
                    .progress(icon, start + Duration::from_millis(ms - 1))
                    .is_some()
            );
            assert!(
                state
                    .progress(icon, start + Duration::from_millis(ms))
                    .is_none()
            );
            assert!(state.start.is_none());
            assert!(
                (0..icon.parts().len().max(1)).any(|i| pose(icon, i, 0.33) != pose(icon, i, 0.)),
                "{icon:?}"
            );
            for i in 0..icon.parts().len().max(1) {
                for step in 0..=100 {
                    let p = pose(icon, i, step as f32 / 100.);
                    assert!(
                        p.sx > 0. && p.sy > 0. && (0.0..=1.0).contains(&p.alpha),
                        "{icon:?} {p:?}"
                    );
                    if step == 0 || step == 100 {
                        assert!(
                            p.dx.abs()
                                + p.dy.abs()
                                + (1. - p.alpha).abs()
                                + (1. - p.sx).abs()
                                + (1. - p.sy).abs()
                                < 0.001,
                            "{icon:?} {p:?}"
                        );
                        assert!((p.angle % 90.).abs() < 0.001);
                    }
                }
            }
        }
    }

    #[test]
    fn all_motion_masks_load_and_render() {
        use crate::assets::Assets;
        use gpui::{AssetSource, DevicePixels, SvgRenderer, SvgSize};
        let renderer = SvgRenderer::new(std::sync::Arc::new(Assets));
        for &icon in NEW {
            for path in std::iter::once(icon.path())
                .chain(icon.parts().iter().copied())
                .chain(icon.tint_layer().map(Icon::path))
            {
                let data = Assets
                    .load(path)
                    .unwrap()
                    .unwrap_or_else(|| panic!("missing {path}"));
                let svg = renderer.parse_svg(&data).unwrap();
                for width in [16, 21, 32, 72] {
                    let w = DevicePixels(width);
                    let image = renderer
                        .render_parsed(&svg, SvgSize::Size(size(w, w)))
                        .unwrap();
                    assert!(
                        image.as_bytes(0).unwrap().chunks_exact(4).any(|p| p[3] > 0),
                        "{path} at {width}"
                    );
                }
            }
        }
    }

    #[test]
    fn hover_plays_once_and_stops_on_leave() {
        for (icon, ms) in [
            (Icon::Refresh, 450),
            (Icon::Settings, 600),
            (Icon::Trash, 900),
        ] {
            let mut state = Hover::default();
            state.change(true);
            let start = state.start.unwrap();
            assert_eq!(state.progress(icon, start), Some(0.));
            assert!(
                state
                    .progress(icon, start + Duration::from_millis(ms - 1))
                    .is_some()
            );
            assert!(
                state
                    .progress(icon, start + Duration::from_millis(ms))
                    .is_none()
            );
            state.change(true);
            assert!(state.start.is_none());
            state.change(false);
            state.change(true);
            assert!(state.start.is_some());
            state.change(false);
            assert!(state.start.is_none());
        }
    }

    #[test]
    fn layers_render_at_sidebar_and_toolbar_sizes() {
        use crate::assets::Assets;
        use gpui::{AssetSource, DevicePixels, SvgRenderer, SvgSize};
        let renderer = SvgRenderer::new(std::sync::Arc::new(Assets));
        for icon in [
            Icon::Settings,
            Icon::SettingsRing,
            Icon::SettingsHub,
            Icon::Trash,
            Icon::TrashBody,
            Icon::TrashBars,
            Icon::TrashLid,
            Icon::Refresh,
        ] {
            let data = Assets.load(icon.path()).unwrap().unwrap();
            let svg = renderer.parse_svg(&data).unwrap();
            for px in [16, 21, 32, 72] {
                let side = DevicePixels(px);
                let image = renderer
                    .render_parsed(&svg, SvgSize::Size(size(side, side)))
                    .unwrap();
                let bytes = image.as_bytes(0).unwrap();
                assert!(
                    bytes.chunks_exact(4).any(|p| p[3] > 128),
                    "{icon:?} at {px}"
                );
                assert_eq!(bytes[3], 0);
            }
        }
    }

    #[test]
    fn independent_keyframes_and_pivots() {
        let sample = |icon, t, target| {
            let mut part = None;
            layers(icon, t, |layer, x, y, r, sx, sy, dy, a| {
                if layer == target {
                    part = Some([x, y, r, sx, sy, dy, a]);
                }
            });
            part.unwrap()
        };
        assert_eq!(
            sample(Icon::Refresh, 0.5, Icon::Refresh),
            [12., 12., 180., 0.9, 0.9, 0., 1.]
        );
        assert_eq!(sample(Icon::Settings, 0.5, Icon::SettingsRing)[2], 30.);
        assert_eq!(sample(Icon::Settings, 1., Icon::SettingsRing)[2], 60.);
        assert_eq!(sample(Icon::Settings, 0.9, Icon::SettingsHub)[3], 1.);
        assert_eq!(pose(Icon::KfDownload, 0, 0.35).sx, 1.1);
        assert_eq!(pose(Icon::KfDownload, 1, 0.35).dy, 2.);
        assert_eq!(pose(Icon::KfDownload, 1, 0.7).dy, -0.5);
        assert_eq!(
            sample(Icon::Trash, 0.5, Icon::TrashLid),
            [3., 6., -24., 1., 1., 0., 1.]
        );
        assert_eq!(sample(Icon::Trash, 0.5, Icon::TrashBars)[6], 0.);
        assert_eq!(
            sample(Icon::Trash, 0.75, Icon::TrashBody),
            [12., 22., 0., 1., 0.94, 1., 1.]
        );
    }
}
