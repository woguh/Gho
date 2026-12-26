//! GPUI tests for which item a command works on: the one it was opened for, whatever happened to
//! the selection, the cursor or the results since.

use super::*;

fn select(view: &Entity<Explorer>, cx: &mut VisualTestContext, name: &str) {
    view.update(cx, |v, cx| {
        let ix = v.view().unwrap().iter().position(|e| &*e.name == name);
        v.select_index(ix.unwrap(), cx);
    });
}

/// A paste that finishes while the menu is open selects what it pasted; Delete still deletes the
/// item the menu was opened on.
#[gpui::test]
fn menu_commands_work_on_what_the_menu_was_opened_for(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    let folder = Path::new(r"C:\t");
    fs.insert_dir(folder, vec![file("a.txt", 1), file("b.txt", 1), file("c.txt", 1)]);
    let shell = Arc::new(FakeShell::default());
    let (view, cx) = setup(cx, fs, Arc::clone(&shell), r"C:\t");
    wait_until(cx, &view, "load", loaded(r"C:\t"));
    right_click(&view, cx, Some(0));
    assert!(menu_labels(&view, cx).is_some());
    select(&view, cx, "c.txt");
    run_command(&view, cx, MenuCommand::Delete);
    wait_until(cx, &view, "deleted", |v| v.ops_running == 0);
    assert_eq!(
        shell.ops(),
        [FileOp::Delete {
            paths: vec![folder.join("a.txt")],
            recycle: true,
        }]
    );

    // The item is gone by the time the command is picked: nothing else takes its place.
    right_click(&view, cx, Some(1));
    view.update(cx, |v, _| {
        let menu = v.context_menu.as_mut().unwrap();
        menu.set_targets_for_test(vec![(folder.join("gone.txt"), false)]);
    });
    run_command(&view, cx, MenuCommand::Delete);
    assert_eq!(shell.ops().len(), 1);
}

/// Ctrl+click takes an item out of the selection and leaves the cursor on it. Enter and F2 are
/// for what is still selected, or for nothing.
#[gpui::test]
fn enter_and_f2_leave_an_item_alone_that_is_not_selected(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    let folder = Path::new(r"C:\t");
    fs.insert_dir(folder, vec![file("a.txt", 1), file("b.txt", 1)]);
    let shell = Arc::new(FakeShell::default());
    let (view, cx) = setup(cx, fs, Arc::clone(&shell), r"C:\t");
    wait_until(cx, &view, "load", loaded(r"C:\t"));
    let deselect_b = |v: &mut Explorer| {
        v.cursor = Some(1);
        assert_eq!(selected_name(v).as_deref(), Some("b.txt"), "the cursor is on b");
    };
    select(&view, cx, "a.txt");
    view.update(cx, |v, _| deselect_b(v));
    assert_eq!(view.update(cx, |v, _| selected_names(v)), ["a.txt"]);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    wait_shell("file opened", || !shell.opened.lock().is_empty());
    assert_eq!(*shell.opened.lock(), [folder.join("a.txt")]);
    cx.simulate_keystrokes("f2");
    cx.run_until_parked();
    assert!(view.update(cx, |v, _| v.renaming.is_some()));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();

    view.update(cx, |v, _| {
        v.selection.clear();
        deselect_b(v);
    });
    cx.simulate_keystrokes("enter f2");
    cx.run_until_parked();
    // Files open on a thread of their own.
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(shell.opened.lock().len(), 1);
    assert!(view.update(cx, |v, _| v.renaming.is_none()));
}

/// While results still come in, the highlight stays on the item the user went to, also when a
/// better match takes its row; before that it is on the best match.
#[gpui::test]
fn the_search_highlight_stays_on_its_item(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    fs.insert_dir(
        r"C:\sr",
        vec![file("report_a.txt", 1), file("report_b.txt", 1), file("report_c.txt", 1)],
    );
    let (view, cx) = setup(cx, fs, Arc::default(), r"C:\sr");
    wait_until(cx, &view, "load", loaded(r"C:\sr"));
    cx.dispatch_action(FocusSearch);
    cx.simulate_input("report");
    wait_until(cx, &view, "search results", |v| final_hits(v).len() == 3);

    let on = |v: &Explorer| {
        let results = v.search_results.as_ref()?;
        Some(results.hits.get(v.search_cursor?)?.rel.to_string())
    };
    // The same results again, in this order.
    let deliver = |view: &Entity<Explorer>, cx: &mut VisualTestContext, order: &[&str]| {
        view.update(cx, |v, cx| {
            let mut results = v.search_results.clone().unwrap();
            let hits = order.iter().map(|name| {
                Arc::new(arke_core::SearchHit {
                    rel: (*name).into(),
                    entry: file(name, 1),
                    snippet: None,
                })
            });
            results.hits = Arc::new(hits.collect());
            v.handle_search(results, cx);
        });
    };
    let (a, b, c) = ("report_a.txt", "report_b.txt", "report_c.txt");
    deliver(&view, cx, &[a, b]);
    deliver(&view, cx, &[c, a, b]);
    assert_eq!(view.update(cx, |v, _| on(v)).as_deref(), Some(c), "the best match");

    view.update(cx, |v, cx| v.select_index(1, cx));
    assert_eq!(view.update(cx, |v, _| on(v)).as_deref(), Some(a));
    deliver(&view, cx, &[c, b, a]);
    assert_eq!(view.update(cx, |v, _| on(v)).as_deref(), Some(a), "it moved with a");
    deliver(&view, cx, &[c, b]);
    assert_eq!(view.update(cx, |v, _| on(v)), None, "never on another file");
}

/// "Import as Gho settings" is for the files Gho exports, not for every `.json`.
#[gpui::test]
fn only_settings_backups_offer_to_be_imported(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    fs.insert_dir(
        r"C:\j",
        vec![file("Gho settings 2026-12-26.json", 1), file("package.json", 1)],
    );
    let (view, cx) = setup(cx, fs, Arc::default(), r"C:\j");
    wait_until(cx, &view, "load", loaded(r"C:\j"));
    let import = t!("menu.import_settings").into_owned();
    right_click(&view, cx, Some(0));
    assert!(menu_labels(&view, cx).unwrap().contains(&import));
    right_click(&view, cx, Some(1));
    assert!(!menu_labels(&view, cx).unwrap().contains(&import));
}
