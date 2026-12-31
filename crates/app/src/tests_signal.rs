//! The top right button tells what file operations did (`explorer_signal.rs`): in words next to
//! its icon, for any pane on screen, without moving what's left of it. Errors, and words that
//! don't fit, hang below it.

use gpui::{px, size};

use super::*;
use crate::op_center::OpCenter;
use crate::shell::Undo;

fn settle(cx: &mut VisualTestContext) {
    for _ in 0..4 {
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
    }
}

fn open(
    cx: &mut TestAppContext,
    width: f32,
) -> (Arc<FakeShell>, Entity<Workspace>, Entity<Explorer>, &mut VisualTestContext) {
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\s", vec![file("a.txt", 1), file("b.txt", 1), file("c.txt", 1)]);
    fs.insert_dir(r"C:\t", vec![file("z.txt", 1)]);
    let shell = Arc::new(FakeShell::default());
    apply_to_fake_fs(&fs, &shell);
    let (ws, cx) = setup_workspace_with(cx, fs, Arc::clone(&shell), r"C:\s");
    let view = ws.update(cx, |ws, _| ws.active_view().clone());
    wait_until(cx, &view, "load", loaded(r"C:\s"));
    cx.simulate_resize(size(px(width), px(700.)));
    settle(cx);
    (shell, ws, view, cx)
}

fn recycle_two(view: &Entity<Explorer>, cx: &mut VisualTestContext) {
    let focus = view.update(cx, |v, cx| gpui::Focusable::focus_handle(v, cx));
    cx.update(|window, cx| window.focus(&focus, cx));
    cx.simulate_keystrokes("home shift-down delete");
    wait_until(cx, view, "recycled", |v| v.ops_running == 0 && v.notice.is_some());
    settle(cx);
}

/// Deleting is told once, in the title row. The search box makes the room: its left edge, and all
/// that is left of it, stay where they were. Undo there undoes it, and says so in the same place.
#[gpui::test]
fn deleting_is_told_in_the_top_right_button_only(cx: &mut TestAppContext) {
    let (shell, _, view, cx) = open(cx, 1400.);
    let search = cx.debug_bounds("title-search").expect("search box");
    assert!(cx.debug_bounds("op-center").is_none(), "nothing to tell yet");

    recycle_two(&view, cx);
    let button = cx.debug_bounds("op-center").expect("the button");
    let words = cx.debug_bounds("signal-note").expect("what happened");
    assert!(button.contains(&words.center()), "the words are in the button");
    assert!(button.bottom() < px(60.), "in the title row");
    let now = cx.debug_bounds("title-search").expect("search box");
    assert!((now.left() - search.left()).abs() < px(1.), "{search:?} {now:?}");
    assert!(now.right() < button.left());

    click_drawn(cx, "signal-undo");
    wait_until(cx, &view, "undone", |v| {
        v.ops_running == 0 && v.notice.as_deref() == Some("Put back 2 items")
    });
    assert!(matches!(shell.undone.lock().as_slice(), [Undo::PutBack(items)] if items.len() == 2));
}

/// After a while the words go, and the button stays for its list.
#[gpui::test]
fn the_words_go_after_a_while(cx: &mut TestAppContext) {
    let (_, _, view, cx) = open(cx, 1400.);
    recycle_two(&view, cx);
    assert!(cx.debug_bounds("signal-note").is_some());
    cx.executor().advance_clock(Duration::from_secs(11));
    settle(cx);
    assert!(cx.debug_bounds("signal-note").is_none());
    let button = cx.debug_bounds("op-center").expect("still there");
    assert_eq!(button.size.width, crate::theme::h_ctl());
    assert!(cx.update(|_, cx| OpCenter::latest(cx).is_none()));
}

/// A window too narrow for the words shows them on a card below the button, with Undo.
#[gpui::test]
fn in_a_narrow_window_the_words_hang_below(cx: &mut TestAppContext) {
    let (_, _, view, cx) = open(cx, 640.);
    recycle_two(&view, cx);
    let button = cx.debug_bounds("op-center").expect("the button");
    let words = cx.debug_bounds("signal-note").expect("what happened");
    assert!(words.top() >= button.bottom(), "{button:?} {words:?}");
    assert!(cx.debug_bounds("signal-undo").is_some());
    click_drawn(cx, "signal-close");
    assert!(cx.debug_bounds("signal-note").is_none());
}

/// An error stays below the button until it is closed, also one from the other pane of a split.
#[gpui::test]
fn errors_hang_below_until_closed_from_either_pane(cx: &mut TestAppContext) {
    let (_, ws, view, cx) = open(cx, 1400.);
    view.update(cx, |_, cx| cx.emit(ExplorerEvent::ToggleSplit));
    settle(cx);
    let other = ws.update(cx, |ws, _| {
        let active = ws.active_view().entity_id();
        ws.pane_views().into_iter().find(|v| v.entity_id() != active).expect("two panes")
    });
    other.update(cx, |v, cx| {
        v.error = Some("Copy failed: the disk is full".into());
        cx.notify();
    });
    cx.executor().advance_clock(Duration::from_secs(60));
    settle(cx);
    let button = cx.debug_bounds("op-center").expect("the button");
    let card = cx.debug_bounds("signal-error").expect("the error");
    assert!(card.top() >= button.bottom());
    click_drawn(cx, "signal-close");
    settle(cx);
    assert!(other.update(cx, |v, _| v.error.is_none()));
    assert!(cx.debug_bounds("signal-error").is_none());
    assert!(cx.debug_bounds("op-center").is_none(), "nothing left to show");
}

/// With animations on the words fold away instead of vanishing.
#[gpui::test]
fn the_words_fold_away(cx: &mut TestAppContext) {
    let (_, _, view, cx) = open(cx, 1400.);
    crate::motion::force_for_test(true);
    let say = |cx: &mut VisualTestContext, text: Option<&str>| {
        view.update(cx, |v, cx| {
            v.notice = text.map(str::to_owned);
            cx.notify();
        });
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
    };
    say(cx, Some("Nothing to undo"));
    std::thread::sleep(Duration::from_millis(260));
    settle(cx);
    let open = cx.debug_bounds("op-center").expect("open").size.width;
    say(cx, None);
    let folding = cx.debug_bounds("op-center").expect("folding").size.width;
    assert!(folding <= open);
    assert!(cx.debug_bounds("signal-note").is_some(), "still folding");
    std::thread::sleep(Duration::from_millis(260));
    settle(cx);
    crate::motion::force_for_test(false);
    assert!(cx.debug_bounds("signal-note").is_none());
}
