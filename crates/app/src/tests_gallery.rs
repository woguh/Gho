//! GPUI tests for the Pictures view (`explorer_gallery.rs`) and the Columns view being optional.

use std::time::SystemTime;

use gpui::{Bounds, Modifiers, MouseButton, Pixels, ScrollDelta, ScrollEvent, point, px};

use super::*;
use crate::explorer::{IconSize, ViewMode};
use crate::settings::SettingsStore;

const DIR: &str = r"C:\photos";

/// `count` pictures, wide and tall in turn, after a folder and a text file.
fn photos(count: usize) -> Arc<FakeFs> {
    let fs = FakeFs::new();
    let shapes = [png_bytes(80, 40), png_bytes(40, 80), png_bytes(60, 60)];
    let mut entries = vec![dir("Album"), file("0-notes.txt", 5)];
    for n in 0..count {
        let name = format!("p{n:04}.png");
        fs.set_content(Path::new(DIR).join(&name), shapes[n % 3].clone());
        entries.push(file(&name, 100));
    }
    fs.insert_dir(DIR, entries);
    fs
}

fn at(cx: &mut VisualTestContext, name: &str) -> Option<Bounds<Pixels>> {
    cx.debug_bounds(Box::leak(format!("picture:{name}").into_boxed_str()))
}

fn open<'a>(
    cx: &'a mut TestAppContext,
    fs: Arc<FakeFs>,
) -> (Entity<Explorer>, &'a mut VisualTestContext) {
    let (view, cx) = setup(cx, fs, Arc::default(), DIR);
    wait_until(cx, &view, "load", loaded(DIR));
    cx.simulate_keystrokes("ctrl-shift-5");
    assert_eq!(view.update(cx, |v, _| v.view_mode), ViewMode::Pictures);
    (view, cx)
}

/// Waits until the tile is drawn with this width over height.
fn wait_shape(cx: &mut VisualTestContext, name: &str, ratio: f32) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        let shape = at(cx, name).map(|b| b.size.width / b.size.height);
        if shape.is_some_and(|s| (s - ratio).abs() < 0.03) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "{name} is {shape:?}, not {ratio}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[gpui::test]
fn pictures_keep_their_shape_and_everything_else_stays_reachable(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, photos(9));
    wait_shape(cx, "p0000.png", 2.);
    wait_shape(cx, "p0001.png", 0.5);
    wait_shape(cx, "p0002.png", 1.);
    let (album, notes) = (at(cx, "Album").unwrap(), at(cx, "0-notes.txt").unwrap());
    assert_eq!(album.top(), notes.top());
    assert!(album.size.height < px(60.), "folders are low tiles");

    // A click selects, a double click opens.
    let middle = at(cx, "p0001.png").unwrap().center();
    cx.simulate_click(middle, Modifiers::none());
    assert_eq!(view.update(cx, |v, _| selected_names(v)), ["p0001.png"]);

    // A box drawn over part of the wall selects what it touches.
    let (first, second) = (at(cx, "p0000.png").unwrap(), at(cx, "p0001.png").unwrap());
    let list = view.update(cx, |v, _| v.list_bounds_for_test());
    let start = point(list.left() + px(2.), first.center().y);
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
    let end = point(
        second.right().min(first.right()) - px(4.),
        first.center().y + px(6.),
    );
    cx.simulate_mouse_move(end, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::none());
    assert!(
        view.update(cx, |v, _| selected_names(v))
            .contains(&"p0000.png".to_owned())
    );
}

#[gpui::test]
fn keys_walk_the_wall_and_bring_the_picture_into_view(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, photos(300));
    wait_shape(cx, "p0001.png", 0.5);
    cx.simulate_keystrokes("home end");
    cx.run_until_parked();
    let last = "p0299.png";
    assert_eq!(view.update(cx, |v, _| selected_names(v)), [last]);
    wait_shape(cx, last, 1.);
    let list = view.update(cx, |v, _| v.list_bounds_for_test());
    let tile = at(cx, last).unwrap();
    assert!(tile.top() >= list.top() - px(1.) && tile.bottom() <= list.bottom() + px(1.));
    let before = tile.left();
    cx.simulate_keystrokes("up");
    cx.run_until_parked();
    let up = view.update(cx, |v, _| selected_names(v)).remove(0);
    assert_ne!(up, last);
    assert_eq!(
        at(cx, &up).unwrap().left(),
        before,
        "up stays in the column"
    );
}

/// Sizes of pictures above the view that become known later don't push the visible ones around.
#[gpui::test]
fn resizing_keeps_the_place_and_never_leaves_the_view(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, photos(300));
    wait_shape(cx, "p0001.png", 0.5);
    view.update(cx, |v, cx| {
        v.set_list_scroll_for_test(px(3000.));
        cx.notify();
    });
    cx.run_until_parked();
    let list = view.update(cx, |v, _| v.list_bounds_for_test());
    let top = (0..300)
        .map(|n| format!("p{n:04}.png"))
        .find(|name| at(cx, name).is_some_and(|b| b.bottom() > list.top() + px(6.)))
        .unwrap();
    let wheel = |cx: &mut VisualTestContext, notches: f32| {
        cx.simulate_event(ScrollEvent {
            position: list.center(),
            delta: ScrollDelta::Lines(point(0., notches)),
            modifiers: Modifiers::control(),
            ..ScrollEvent::default()
        });
        cx.run_until_parked();
    };
    let width = at(cx, &top).unwrap().size.width;
    wheel(cx, 3.);
    let deadline = Instant::now() + Duration::from_secs(5);
    while at(cx, &top).is_none_or(|b| b.size.width <= width) {
        assert!(Instant::now() < deadline, "{top} left the view");
        std::thread::sleep(Duration::from_millis(10));
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
    }
    // Far down, the smallest size is the end; Details is a view to pick.
    wheel(cx, -30.);
    assert_eq!(
        view.update(cx, |v, _| (v.view_mode, v.icon_size)),
        (ViewMode::Pictures, IconSize::SMALL)
    );
}

#[gpui::test]
fn by_date_the_wall_has_months(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    let day = |n: u64| Some(SystemTime::UNIX_EPOCH + Duration::from_secs(n * 86_400));
    // 15 March 2024, 14 March 2024, 10 January 2023.
    let entries = [("a.png", 19_797), ("b.png", 19_796), ("c.png", 19_367)]
        .map(|(name, n)| Entry::new(name, EntryKind::File, 100, day(n), 0));
    for name in ["a.png", "b.png", "c.png"] {
        fs.set_content(Path::new(DIR).join(name), png_bytes(40, 40));
    }
    fs.insert_dir(DIR, entries.to_vec());
    let (view, cx) = open(cx, fs);
    wait_shape(cx, "a.png", 1.);
    let sections = |view: &Entity<Explorer>, cx: &mut VisualTestContext| {
        view.update(cx, |v, _| v.wall_headings_for_test())
    };
    assert!(
        sections(&view, cx).is_empty(),
        "by name there is nothing to head"
    );
    view.update(cx, |v, cx| {
        v.set_sort(SortSpec::by(SortColumn::Modified, false, false), cx)
    });
    cx.run_until_parked();
    assert_eq!(
        sections(&view, cx),
        [
            ("March 2024".to_owned(), 0, 2),
            ("January 2023".to_owned(), 2, 1)
        ]
    );
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    let (b, c) = (at(cx, "b.png").unwrap(), at(cx, "c.png").unwrap());
    assert!(c.top() > b.bottom(), "January starts below March");
}

/// Columns is off at first: nothing opens in it. Turned on, everything about it is back.
#[gpui::test]
fn columns_view_is_optional(cx: &mut TestAppContext) {
    let (view, cx) = setup(cx, photos(3), Arc::default(), DIR);
    wait_until(cx, &view, "load", loaded(DIR));
    let mode =
        |view: &Entity<Explorer>, cx: &mut VisualTestContext| view.update(cx, |v, _| v.view_mode);
    cx.dispatch_action(crate::explorer::ViewColumns);
    assert_eq!(mode(&view, cx), ViewMode::Details);
    let columns = crate::commands::find("view_columns").unwrap();
    let offered = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| columns.offered(&SettingsStore::global(cx).read(cx).settings))
    };
    assert!(!offered(cx));
    columns_view_on(cx);
    assert!(offered(cx));
    cx.dispatch_action(crate::explorer::ViewColumns);
    assert_eq!(mode(&view, cx), ViewMode::Columns);
    cx.update(|_, cx| {
        SettingsStore::global(cx).update(cx, |s, cx| s.update(|st| st.columns_view = false, cx));
    });
    cx.run_until_parked();
    assert_eq!(
        mode(&view, cx),
        ViewMode::Details,
        "turned off, it is left at once"
    );
}
