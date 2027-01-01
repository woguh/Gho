//! GPUI tests for picking files for another program (`choose.rs`, `workspace_choose.rs`).

use gpui::{Modifiers, px};

use super::*;
use crate::choose::{Ask, Choosing, begin};

fn choosing<'a>(
    cx: &'a mut TestAppContext,
    ask: Ask,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    let fs = FakeFs::new();
    fs.insert_dir(
        r"C:\up",
        vec![dir("sub"), file("a.png", 1), file("b.png", 1)],
    );
    fs.insert_dir(r"C:\up\sub", vec![file("c.png", 1)]);
    cx.update(|cx| begin(ask, Arc::new(FakeShell::default()), cx));
    let (ws, cx) = setup_workspace(cx, fs, r"C:\up");
    cx.run_until_parked();
    (ws, cx)
}

fn picked(cx: &mut VisualTestContext) -> Vec<PathBuf> {
    cx.run_until_parked();
    cx.update(|_, cx| cx.global::<Choosing>().picked.clone())
}

fn name(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> String {
    ws.update(cx, |ws, cx| ws.choose_name_for_test(cx)).unwrap()
}

/// The name follows the selection, and Open hands over the file.
#[gpui::test]
fn open_takes_the_selected_file(cx: &mut TestAppContext) {
    let (ws, cx) = choosing(cx, Ask::for_test(false));
    assert!(cx.debug_bounds("choose-bar").is_some());
    assert_eq!(name(&ws, cx), "");
    ws.update_in(cx, |ws, window, cx| ws.confirm_choice(window, cx));
    assert!(picked(cx).is_empty(), "nothing selected");

    cx.simulate_keystrokes("down down");
    cx.run_until_parked();
    let shown = name(&ws, cx);
    assert!(shown.ends_with(".png"), "{shown}");
    ws.update_in(cx, |ws, window, cx| ws.confirm_choice(window, cx));
    assert_eq!(picked(cx), [PathBuf::from(r"C:\up").join(shown)]);
}

/// Several files only where the program takes several.
#[gpui::test]
fn several_files_when_allowed(cx: &mut TestAppContext) {
    let (ws, cx) = choosing(cx, Ask::for_test(false));
    cx.simulate_keystrokes("down down shift-down");
    cx.run_until_parked();
    assert_eq!(name(&ws, cx), r#""a.png" "b.png""#);
    ws.update_in(cx, |ws, window, cx| ws.confirm_choice(window, cx));
    assert!(picked(cx).is_empty());
    assert!(cx.update(|_, cx| cx.global::<Choosing>().message.is_some()));
    cx.update(|_, cx| cx.global_mut::<Choosing>().ask = Ask::for_test(true));
    ws.update_in(cx, |ws, window, cx| ws.confirm_choice(window, cx));
    assert_eq!(picked(cx).len(), 2);
}

/// Enter on a file picks it instead of opening it; on a folder it goes in.
#[gpui::test]
fn enter_picks_files_and_enters_folders(cx: &mut TestAppContext) {
    let (ws, cx) = choosing(cx, Ask::for_test(false));
    cx.simulate_keystrokes("down enter");
    cx.run_until_parked();
    let here = ws.update(cx, |ws, cx| {
        ws.active_view()
            .read(cx)
            .display_path()
            .map(Path::to_path_buf)
    });
    assert_eq!(here, Some(PathBuf::from(r"C:\up\sub")));
    assert!(picked(cx).is_empty());
    // The answer comes through a real thread that looks shortcuts up.
    cx.executor().allow_parking();
    cx.simulate_keystrokes("down enter");
    for _ in 0..200 {
        if !picked(cx).is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(picked(cx), [PathBuf::from(r"C:\up\sub\c.png")]);
}

/// The heading stands where a single tab would, and gives way to the tabs when there are more.
#[gpui::test]
fn the_heading_takes_the_place_of_one_tab(cx: &mut TestAppContext) {
    let (ws, cx) = choosing(cx, Ask::for_test(false));
    assert!(cx.debug_bounds("choose-heading").is_some());
    ws.update_in(cx, |ws, window, cx| {
        ws.open_tab(PathBuf::from(r"C:\up\sub"), 1, false, window, cx);
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("choose-heading").is_none());
}

/// The tray is under the list, as wide as it; the list's buttons stay the same when a file is
/// selected, as it is not there to be cut or deleted.
#[gpui::test]
fn the_tray_says_what_is_selected(cx: &mut TestAppContext) {
    let (_, cx) = choosing(cx, Ask::for_test(false));
    let tray = cx.debug_bounds("choose-bar").unwrap();
    let list = cx.debug_bounds("pane-row").unwrap();
    assert_eq!((tray.left(), tray.right()), (list.left(), list.right()));
    assert!(tray.top() > list.bottom());
    cx.simulate_keystrokes("down down");
    cx.run_until_parked();
    assert!(cx.debug_bounds("selection-actions").is_none());
    assert!(cx.debug_bounds("new-folder").is_some());
}

/// A click anywhere in the name's box puts the caret in it, and what is typed there counts.
#[gpui::test]
fn the_name_can_be_typed(cx: &mut TestAppContext) {
    let (ws, cx) = choosing(cx, Ask::for_test(false));
    let place = cx.debug_bounds("choose-name").unwrap();
    // On the picture's place, left of the text.
    let at = gpui::point(place.left() + px(20.), place.center().y);
    cx.simulate_click(at, Modifiers::none());
    cx.simulate_input("sub");
    cx.run_until_parked();
    assert_eq!(name(&ws, cx), "sub");
}

/// The list of file types opens over its button, and a press beside it closes it.
#[gpui::test]
fn the_file_types_open_and_close(cx: &mut TestAppContext) {
    let (_, cx) = choosing(cx, Ask::for_test(false));
    click_drawn(cx, "choose-type");
    cx.run_until_parked();
    assert!(cx.debug_bounds("choose-types").is_none(), "one type is no choice");
    cx.update(|window, cx| {
        let ask = &mut cx.global_mut::<Choosing>().ask;
        ask.types.push(("*.txt".into(), "Text (*.txt)".into()));
        window.refresh();
    });
    cx.run_until_parked();
    click_drawn(cx, "choose-type");
    cx.run_until_parked();
    let list = cx.debug_bounds("choose-types").unwrap();
    assert!(list.bottom() <= cx.debug_bounds("choose-type").unwrap().top());
    cx.simulate_click(gpui::point(list.left() - px(40.), list.top()), Modifiers::none());
    cx.run_until_parked();
    assert!(cx.debug_bounds("choose-types").is_none());
}

/// Without the question Gho has no such bar.
#[gpui::test]
fn a_normal_window_has_no_bar(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\up", vec![file("a.png", 1)]);
    let (_, cx) = setup_workspace(cx, fs, r"C:\up");
    cx.run_until_parked();
    assert!(cx.debug_bounds("choose-bar").is_none());
}
