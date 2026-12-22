//! Pieces of a window that a wheel glide draws once and then reuses.
//!
//! While the wheel eases the file list, only the list changes, at up to the display's refresh
//! rate. The sidebar, the title row, the pane's own bar and the column header each are a [`Part`]:
//! drawn as always in any other frame, and replayed from the last frame while the list glides.
//!
//! A replayed part can miss a change, so three things keep it right: it watches the view it belongs
//! to, the glide redraws everything a few times a second, and so does its last frame
//! ([`crate::wheel_scroll::WheelScroll::for_list`]).

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, IntoElement, Render, StyleRefinement,
    Subscription, Window,
};

pub(crate) struct Part {
    draw: Box<dyn Fn(&mut Window, &mut App) -> AnyElement>,
    _owner: Subscription,
}

impl Part {
    /// A part of the view `cx` belongs to, drawn by `draw`. What it draws must fill the size given
    /// to [`Self::element`] by itself, as a replayed part isn't measured.
    pub(crate) fn new<T: 'static>(
        cx: &mut Context<T>,
        draw: fn(&mut T, &mut Window, &mut Context<T>) -> AnyElement,
    ) -> Entity<Self> {
        let owner = cx.entity();
        let weak = owner.downgrade();
        cx.new(|cx| Self {
            draw: Box::new(move |window, cx| {
                weak.update(cx, |owner, cx| draw(owner, window, cx))
                    .unwrap_or_else(|_| gpui::Empty.into_any_element())
            }),
            _owner: cx.observe(&owner, |_, _, cx| cx.notify()),
        })
    }

    /// `reuse`: replay what was drawn last, unless the owner changed; `style` is its size then.
    pub(crate) fn element(part: &Entity<Self>, style: StyleRefinement, reuse: bool) -> AnyElement {
        if reuse {
            part.clone().cached(style).into_any_element()
        } else {
            part.clone().into_any_element()
        }
    }

    /// Whether a frame may replay parts at all: a drag marks drop targets anywhere, and a screen
    /// reader's tree is built from what is drawn.
    pub(crate) fn reusable(cx: &App) -> bool {
        !cx.has_active_drag() && !crate::a11y::active()
    }
}

impl Render for Part {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        (self.draw)(window, cx)
    }
}

#[cfg(test)]
mod tests {
    use gpui::{ParentElement as _, Styled as _, TestAppContext, div, px};

    use super::*;

    struct Owner {
        part: Entity<Part>,
        reuse: bool,
        drawn: usize,
    }

    impl Owner {
        fn new(cx: &mut Context<Self>) -> Self {
            let part = Part::new(cx, |this: &mut Self, _, _| {
                this.drawn += 1;
                div().size_full().into_any_element()
            });
            Self { part, reuse: false, drawn: 0 }
        }
    }

    impl Render for Owner {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let style = StyleRefinement::default().w_full().h(px(20.));
            div().size_full().child(Part::element(&self.part, style, self.reuse))
        }
    }

    /// Another view in the same window asks for a frame.
    fn frame(cx: &mut gpui::VisualTestContext, other: &Entity<()>) {
        cx.update(|_, cx| cx.notify(other.entity_id()));
        cx.run_until_parked();
        cx.update(|window, cx| drop(window.draw(cx)));
    }

    /// A reused part isn't drawn again by frames that aren't about its owner, is drawn again once
    /// the owner changes, and is always drawn when it isn't reused.
    #[gpui::test]
    fn a_reused_part_is_drawn_again_only_when_its_owner_changes(cx: &mut TestAppContext) {
        let (owner, cx) = cx.add_window_view(|_, cx| Owner::new(cx));
        let other = cx.update(|_, cx| cx.new(|_| ()));
        let drawn = |cx: &mut gpui::VisualTestContext| owner.update(cx, |o, _| o.drawn);
        cx.run_until_parked();

        let before = drawn(cx);
        frame(cx, &other);
        assert!(drawn(cx) > before, "drawn with every frame");

        owner.update(cx, |o, cx| {
            o.reuse = true;
            cx.notify();
        });
        cx.run_until_parked();
        frame(cx, &other);
        let before = drawn(cx);
        frame(cx, &other);
        frame(cx, &other);
        assert_eq!(drawn(cx), before, "replayed");

        owner.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        assert!(drawn(cx) > before, "its owner changed");
    }
}
