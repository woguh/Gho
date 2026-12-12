use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    App, Bounds, DispatchPhase, Entity, EntityId, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Rgba, canvas, div, fill, linear_color_stop, linear_gradient, point,
    prelude::*, px, rgb, rgba, size,
};

use crate::{settings::Accent, text_input::TextInput, theme};

const DEFAULT_COLOR: u32 = 0x408080;

#[derive(Clone, Copy)]
struct Hsv {
    hue: f32,
    saturation: f32,
    value: f32,
}

impl Hsv {
    fn from_rgb(rgb: u32, previous: Self) -> Self {
        let color = gpui::rgb(rgb);
        let value = color.r.max(color.g).max(color.b);
        let chroma = value - color.r.min(color.g).min(color.b);
        let hue = if chroma == 0. {
            previous.hue
        } else {
            let sector = if color.r == value {
                (color.g - color.b) / chroma
            } else if color.g == value {
                2. + (color.b - color.r) / chroma
            } else {
                4. + (color.r - color.g) / chroma
            };
            sector.rem_euclid(6.) / 6.
        };
        Self {
            hue,
            saturation: if value == 0. {
                previous.saturation
            } else {
                chroma / value
            },
            value,
        }
    }

    fn rgb(self) -> u32 {
        let channel = |offset: f32| {
            let sector = (offset + self.hue * 6.).rem_euclid(6.);
            let component =
                self.value * (1. - self.saturation * sector.min(4. - sector).clamp(0., 1.));
            (component * 255.).round() as u32
        };
        (channel(5.) << 16) | (channel(3.) << 8) | channel(1.)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Surface {
    Color,
    Hue,
}

#[derive(Clone)]
pub(super) struct ThemePicker {
    color: Rc<Cell<Hsv>>,
    drag: Rc<Cell<Option<Surface>>>,
}

impl ThemePicker {
    pub(super) fn new(rgb: Option<u32>) -> Self {
        let color = Hsv::from_rgb(
            rgb.unwrap_or(DEFAULT_COLOR),
            Hsv {
                hue: 0.,
                saturation: 0.,
                value: 0.,
            },
        );
        Self {
            color: Rc::new(Cell::new(color)),
            drag: Rc::new(Cell::new(None)),
        }
    }

    pub(super) fn set_rgb(&self, rgb: u32) {
        self.color.set(Hsv::from_rgb(rgb, self.color.get()));
    }

    pub(super) fn rgb(&self) -> u32 {
        self.color.get().rgb()
    }

    pub(super) fn render(&self, input: &Entity<TextInput>, owner: EntityId) -> gpui::Div {
        div()
            .flex()
            .gap(theme::s_8())
            .w(theme::scaled_px(268.))
            .max_w_full()
            .h(theme::scaled_px(192.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .rounded(theme::r_4())
                    .overflow_hidden()
                    .child(self.surface(Surface::Color, input, owner)),
            )
            .child(
                div()
                    .w(theme::s_16())
                    .flex_none()
                    .rounded(theme::r_4())
                    .overflow_hidden()
                    .child(self.surface(Surface::Hue, input, owner)),
            )
    }

    fn surface(
        &self,
        part: Surface,
        input: &Entity<TextInput>,
        owner: EntityId,
    ) -> impl IntoElement + Styled {
        let picker = self.clone();
        let input = input.clone();
        canvas(
            |bounds, _, _| bounds,
            move |_, bounds, window, _| {
                if bounds.size.width < px(10.) || bounds.size.height < px(10.) {
                    return;
                }
                let color = picker.color.get();
                match part {
                    Surface::Color => {
                        let hue = Hsv {
                            hue: color.hue,
                            saturation: 1.,
                            value: 1.,
                        };
                        window
                            .paint_quad(fill(bounds, gradient(90., theme::media_white(), rgb(hue.rgb()))));
                        window.paint_quad(fill(bounds, gradient(180., rgba(0), rgb(0))));
                        let marker = point(
                            (bounds.left() + bounds.size.width * color.saturation)
                                .clamp(bounds.left() + px(5.), bounds.right() - px(5.)),
                            (bounds.top() + bounds.size.height * (1. - color.value))
                                .clamp(bounds.top() + px(5.), bounds.bottom() - px(5.)),
                        );
                        let dot =
                            Bounds::new(marker - point(px(5.), px(5.)), size(px(10.), px(10.)));
                        window.paint_quad(
                            fill(dot, rgb(color.rgb()))
                                .corner_radii(px(5.))
                                .border_widths(px(1.5))
                                .border_color(theme::media_white()),
                        );
                    }
                    Surface::Hue => {
                        let height = bounds.size.height / 6.;
                        for segment in 0..6 {
                            let hue = |index| {
                                rgb(Hsv {
                                    hue: 1. - index as f32 / 6.,
                                    saturation: 1.,
                                    value: 1.,
                                }
                                .rgb())
                            };
                            let row = Bounds::new(
                                point(bounds.left(), bounds.top() + height * segment as f32),
                                size(bounds.size.width, height),
                            );
                            window.paint_quad(fill(
                                row,
                                gradient(180., hue(segment), hue(segment + 1)),
                            ));
                        }
                        let y = (bounds.top() + bounds.size.height * (1. - color.hue))
                            .clamp(bounds.top() + px(2.), bounds.bottom() - px(2.));
                        let tick = Bounds::new(
                            point(bounds.left(), y - px(2.)),
                            size(bounds.size.width, px(4.)),
                        );
                        window.paint_quad(
                            fill(tick, theme::media_white())
                                .border_widths(px(1.))
                                .border_color(rgb(0)),
                        );
                    }
                }
                let update = {
                    let picker = picker.clone();
                    move |position: gpui::Point<Pixels>, cx: &mut App| {
                        let x = ((position.x - bounds.left()) / bounds.size.width.max(px(1.)))
                            .clamp(0., 1.);
                        let y = ((position.y - bounds.top()) / bounds.size.height.max(px(1.)))
                            .clamp(0., 1.);
                        let mut color = picker.color.get();
                        match part {
                            Surface::Color => {
                                color.saturation = x;
                                color.value = 1. - y;
                            }
                            Surface::Hue => color.hue = 1. - y,
                        }
                        picker.color.set(color);
                        input.update(cx, |input, cx| input.set_text(Accent::hex(color.rgb()), cx));
                        cx.notify(owner);
                    }
                };
                let update = Rc::new(update);
                let drag = Rc::clone(&picker.drag);
                let on_down = Rc::clone(&update);
                window.on_mouse_event(move |event: &MouseDownEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble
                        && event.button == MouseButton::Left
                        && bounds.contains(&event.position)
                    {
                        drag.set(Some(part));
                        on_down(event.position, cx);
                        cx.stop_propagation();
                    }
                });
                let drag = Rc::clone(&picker.drag);
                let on_move = Rc::clone(&update);
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && drag.get() == Some(part) {
                        if event.pressed_button == Some(MouseButton::Left) {
                            on_move(event.position, cx);
                            cx.stop_propagation();
                        } else {
                            drag.set(None);
                        }
                    }
                });
                let drag = Rc::clone(&picker.drag);
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble
                        && event.button == MouseButton::Left
                        && drag.get() == Some(part)
                    {
                        drag.set(None);
                        update(event.position, cx);
                        cx.stop_propagation();
                    }
                });
            },
        )
        .size_full()
        .cursor_crosshair()
    }
}

fn gradient(angle: f32, from: Rgba, to: Rgba) -> gpui::Background {
    linear_gradient(
        angle,
        linear_color_stop(from, 0.),
        linear_color_stop(to, 1.),
    )
}

#[test]
fn color_picker_round_trips_rgb() {
    for rgb in [
        0, 0xffffff, 0xff0000, 0x00ff00, 0x0000ff, 0x408080, 0x9d26cf,
    ] {
        assert_eq!(ThemePicker::new(Some(rgb)).rgb(), rgb);
    }
}
