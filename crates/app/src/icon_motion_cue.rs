//! What the top right button shows when a file operation ends: an icon that acts out what happened,
//! once, and then rests. A file drops into the bin, a sheet splits off a copy, a box is squeezed
//! shut. All of it is drawn with the icons' own parts.

use std::time::{Duration, Instant};

use gpui::{AnyElement, Pixels, Rgba, Window, canvas, prelude::*};

use super::{Pose, STILL, beats, keys, paint_pose, pulse};
use crate::assets::Icon;
use crate::motion::{self, ease_in, ease_in_out as smooth, ease_out};
use crate::op_center::JobState;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Cue {
    /// To the Recycle Bin.
    Recycled,
    /// Gone for good.
    Deleted,
    Moved,
    Copied,
    /// Cut to the clipboard.
    Cut,
    Undone,
    Redone,
    /// Compressed into a zip.
    Packed,
    /// Extracted.
    Unpacked,
    Cancelled,
    Failed,
    /// Any other message.
    Note,
}

impl Cue {
    /// For a finished job: `verb` is its `op.*` key.
    pub(crate) fn of(verb: &str, state: &JobState) -> Self {
        match (state, verb) {
            (JobState::Failed(_), _) => Self::Failed,
            (JobState::Cancelled, _) => Self::Cancelled,
            (_, "op.recycle") => Self::Recycled,
            (_, "op.delete_permanently") => Self::Deleted,
            (_, "op.move") => Self::Moved,
            (_, "op.undo") => Self::Undone,
            (_, "op.compress") => Self::Packed,
            (_, "op.extract") => Self::Unpacked,
            _ => Self::Copied,
        }
    }

    const fn duration(self) -> Duration {
        Duration::from_millis(match self {
            Self::Recycled => 900,
            Self::Deleted => 850,
            Self::Moved => 650,
            Self::Undone | Self::Redone | Self::Failed => 550,
            Self::Copied | Self::Cut | Self::Packed | Self::Unpacked => 500,
            Self::Cancelled | Self::Note => 300,
        })
    }

    /// The icon's parts at `t` (0 to 1, linear): path and pose, back to front. At 1 they make up
    /// the resting icon.
    fn parts(self, t: f32) -> Vec<(&'static str, Pose)> {
        let whole = |icon: Icon, pose: Pose| vec![(icon.path(), pose)];
        let scaled = |s: f32| Pose { sx: s, sy: s, ..STILL };
        match self {
            // The lid opens, the file drops in, the lid closes and the bin takes the weight.
            Self::Recycled => {
                let lid = keys(t, [0.2, 0.55], [0., 1., 1., 0.], smooth);
                let land = keys(t, [0.55, 0.72], [0., 0., 1., 0.], ease_out);
                let fall = span(t, 0.12, 0.52);
                vec![
                    file(fall, 0.),
                    (Icon::TrashBars.path(), Pose { alpha: span(t, 0.5, 0.62), ..STILL }),
                    (
                        Icon::TrashBody.path(),
                        Pose { y: 22., dy: land * 0.8, sy: 1. - 0.1 * land, ..STILL },
                    ),
                    (
                        Icon::TrashLid.path(),
                        Pose { x: 3., y: 6., angle: -38. * lid, dy: -1.5 * lid + 0.8 * land, ..STILL },
                    ),
                ]
            }
            // Same way in, but the bin shakes it to pieces.
            Self::Deleted => {
                let lid = keys(t, [0.16, 0.42], [0., 1., 1., 0.], smooth);
                let shake = beats(span(t, 0.45, 1.), 7., -7., 4.);
                let bin = Pose { y: 22., angle: shake, ..STILL };
                vec![
                    file(span(t, 0.08, 0.42), 14.),
                    (Icon::TrashBars.path(), Pose { alpha: span(t, 0.4, 0.5), ..bin }),
                    (Icon::TrashBody.path(), bin),
                    (
                        Icon::TrashLid.path(),
                        Pose { angle: shake - 24. * lid, dy: -2.5 * lid, ..bin },
                    ),
                ]
            }
            // An arrow slides into the folder, which gives a little.
            Self::Moved => {
                let nudge = keys(t, [0.5, 0.72], [0., 0., 1.6, 0.], ease_out);
                let go = ease_out(span(t, 0., 0.55));
                vec![
                    (
                        Icon::ArrowRight.path(),
                        Pose {
                            dx: -16. * (1. - go),
                            dy: 1.,
                            sx: 0.55,
                            sy: 0.55,
                            alpha: span(t, 0., 0.15) * (1. - span(t, 0.6, 0.8)),
                            ..STILL
                        },
                    ),
                    (Icon::Folder.path(), Pose { dx: nudge, ..STILL }),
                ]
            }
            // One sheet becomes two.
            Self::Copied => {
                let apart = keys(t, [0.15, 0.7], [0., 0., 1.15, 1.], smooth);
                let [front, back] = [Icon::Copy.parts()[0], Icon::Copy.parts()[1]];
                let off = 3. * (1. - apart);
                vec![
                    (back, Pose { dx: off, dy: off, alpha: span(t, 0.1, 0.4), ..STILL }),
                    (front, Pose { dx: -off, dy: -off, ..STILL }),
                ]
            }
            Self::Cut => Icon::Cut
                .parts()
                .iter()
                .enumerate()
                .map(|(i, path)| (*path, super::pose(Icon::Cut, i, t)))
                .collect(),
            // All the way around, the way the arrow points.
            Self::Undone => whole(Icon::Undo, Pose { angle: 360. * (1. - ease_out(t)), ..STILL }),
            Self::Redone => whole(Icon::Redo, Pose { angle: -360. * (1. - ease_out(t)), ..STILL }),
            // The lid comes down on the box; or springs off it.
            Self::Packed => {
                let [lid, side, latch] = zip();
                let down = ease_in(span(t, 0., 0.45));
                let press = keys(t, [0.45, 0.65], [0., 0., 1., 0.], ease_out);
                vec![
                    (side, Pose { y: 21., sy: 1. - 0.14 * press, ..STILL }),
                    (
                        lid,
                        Pose { dy: -7. * (1. - down) + 2. * press, alpha: span(t, 0., 0.25), ..STILL },
                    ),
                    (latch, Pose { alpha: span(t, 0.6, 0.85), dy: press, ..STILL }),
                ]
            }
            Self::Unpacked => {
                let [lid, side, latch] = zip();
                let up = keys(t, [0.35, 0.75], [0., 1., -0.12, 0.], smooth);
                vec![
                    (side, STILL),
                    (lid, Pose { x: 21., y: 9., dy: -4.5 * up, angle: 14. * up, ..STILL }),
                    (latch, Pose { alpha: 1. - pulse(t), ..STILL }),
                ]
            }
            Self::Cancelled => whole(Icon::Close, scaled(keys(t, [0.55, 0.8], [0.4, 1.12, 1., 1.], smooth))),
            // Upside down, the "i" is an exclamation mark. It shakes its head.
            Self::Failed => whole(
                Icon::Info,
                Pose { angle: 180., dx: beats(t, -3., 3., -1.5), ..STILL },
            ),
            Self::Note => whole(Icon::Info, scaled(keys(t, [0.55, 0.8], [0.6, 1.1, 1., 1.], smooth))),
        }
    }
}

/// How far `t` is from `from` to `to`, clamped to 0 to 1.
fn span(t: f32, from: f32, to: f32) -> f32 {
    ((t - from) / (to - from)).clamp(0., 1.)
}

/// A file on its way into the bin (`t`: 0 above it, 1 inside and out of sight).
fn file(t: f32, spin: f32) -> (&'static str, Pose) {
    (
        Icon::PageLine.path(),
        Pose {
            dy: -13. + 17. * ease_in(t),
            angle: spin * t,
            sx: 0.5,
            sy: 0.5,
            alpha: if t >= 1. { 0. } else { span(t, 0., 0.2) },
            ..STILL
        },
    )
}

fn zip() -> [&'static str; 3] {
    [Icon::Zip.parts()[0], Icon::Zip.parts()[1], Icon::Zip.parts()[2]]
}

/// The icon for `cue`, playing since `started`.
pub(crate) fn cue_icon(cue: Cue, started: Instant, edge: Pixels, color: Rgba) -> AnyElement {
    canvas(
        |_, _, _| {},
        move |bounds, (), window: &mut Window, cx| {
            let t = started.elapsed().as_secs_f32() / cue.duration().as_secs_f32();
            let playing = t < 1. && motion::enabled() && !cx.reduce_motion();
            if playing {
                window.request_animation_frame();
            }
            for (path, pose) in cue.parts(if playing { t } else { 1. }) {
                paint_pose(bounds, path, pose, color.into(), window, cx);
            }
        },
    )
    .size(edge)
    .flex_none()
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Cue; 12] = [
        Cue::Recycled,
        Cue::Deleted,
        Cue::Moved,
        Cue::Copied,
        Cue::Cut,
        Cue::Undone,
        Cue::Redone,
        Cue::Packed,
        Cue::Unpacked,
        Cue::Cancelled,
        Cue::Failed,
        Cue::Note,
    ];

    /// Every one moves, and ends as the plain icon: nothing left shifted, turned or stretched.
    #[test]
    fn cues_move_and_end_at_rest() {
        for cue in ALL {
            assert!(
                (1..10).any(|i| cue.parts(i as f32 / 10.) != cue.parts(1.)),
                "{cue:?} moves"
            );
            for (path, p) in cue.parts(1.).into_iter().filter(|(_, p)| p.alpha > 0.) {
                assert!((p.alpha - 1.).abs() < 1e-3, "{cue:?} {path} {p:?}");
                assert!(p.dx.abs() + p.dy.abs() < 1e-3, "{cue:?} {path} {p:?}");
                assert!((p.sx - 1.).abs() + (p.sy - 1.).abs() < 1e-3, "{cue:?} {path} {p:?}");
                assert!((p.angle % 180.).abs() < 1e-3, "{cue:?} {path} {p:?}");
            }
            for i in 0..=50 {
                for (path, p) in cue.parts(i as f32 / 50.) {
                    assert!((0.0..=1.).contains(&p.alpha) && p.sx > 0. && p.sy > 0., "{cue:?} {path} {p:?}");
                }
            }
        }
    }

    #[test]
    fn each_operation_has_its_own_cue() {
        let done = JobState::Done { took: Duration::ZERO };
        let of = |verb| Cue::of(verb, &done);
        assert_eq!(of("op.recycle"), Cue::Recycled);
        assert_eq!(of("op.delete_permanently"), Cue::Deleted);
        assert_eq!(of("op.move"), Cue::Moved);
        assert_eq!(of("op.copy"), Cue::Copied);
        assert_eq!(of("op.undo"), Cue::Undone);
        assert_eq!(Cue::of("op.move", &JobState::Cancelled), Cue::Cancelled);
        assert_eq!(Cue::of("op.move", &JobState::Failed("x".into())), Cue::Failed);
    }
}
