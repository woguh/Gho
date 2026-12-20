//! GPUI tests for Quick Look's wheel and zoom, and for handing Space to QuickLook (QL-Win).

use super::*;
use crate::explorer::PreviewBody;
use gpui::{Modifiers, ScrollDelta, ScrollEvent, point, px};

#[gpui::test]
fn photo_strip_is_bounded_clickable_and_closes(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    let mut entries = vec![file("00.txt", 5)];
    for n in 1..=12 {
        let name = format!("{n:02}.png");
        entries.push(file(&name, 100));
        fs.set_content(PathBuf::from(r"C:\photos").join(name), png_bytes(120, 80));
    }
    fs.insert_dir(r"C:\photos", entries);
    let (view, cx) = setup(cx, fs, Arc::default(), r"C:\photos");
    wait_until(cx, &view, "load", loaded(r"C:\photos"));
    view.update(cx, |v, cx| v.select_index(1, cx));
    cx.simulate_keystrokes("space");
    wait_until(cx, &view, "preview", previewed);
    assert!(cx.debug_bounds("photo-strip").is_some());
    assert!(cx.debug_bounds("photo-thumb-0").is_none());
    assert!(cx.debug_bounds("photo-thumb-8").is_none());
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        cx.run_until_parked();
        let loaded = loaded_media(&view, cx);
        let photos = loaded.iter().filter(|(_, kind)| *kind == MediaKind::Thumbnail).count();
        assert!(photos <= 5, "strip requested too many photos");
        if loaded.iter().any(|(path, kind)| path.ends_with("02.png") && *kind == MediaKind::Thumbnail) {
            break;
        }
        assert!(Instant::now() < deadline, "neighbor did not decode: {loaded:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
    click_drawn(cx, "photo-thumb-2");
    wait_until(cx, &view, "next photo", |v| {
        v.preview.as_ref().is_some_and(|p| p.entry.name.as_ref() == "02.png")
    });
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(cx.debug_bounds("photo-strip").is_none());
}

#[gpui::test]
fn photo_zoom_shares_one_decode_and_resets_on_navigation(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\photos", vec![file("a.png", 100), file("b.png", 100)]);
    fs.set_content(PathBuf::from(r"C:\photos\a.png"), png_bytes(2048, 80));
    fs.set_content(PathBuf::from(r"C:\photos\b.png"), png_bytes(120, 80));
    let (view, cx) = setup(cx, fs, Arc::default(), r"C:\photos");
    wait_until(cx, &view, "load", loaded(r"C:\photos"));
    cx.simulate_resize(gpui::size(px(980.), px(700.)));
    view.update(cx, |v, cx| v.select_index(0, cx));
    cx.simulate_keystrokes("space");
    wait_until(cx, &view, "preview", previewed);
    let state = |cx: &mut VisualTestContext| view.update(cx, |v, _| v.zoom.photo_state());
    let (level, generation) = state(cx);
    assert!(level.is_none());
    let stage = cx.debug_bounds("ql-image").unwrap();
    let controls = cx.debug_bounds("ql-zoom").unwrap();
    assert!(stage.contains(&controls.center()));
    assert!(controls.right() < cx.debug_bounds("photo-strip").unwrap().left());
    click_drawn(cx, "ql-zoom");
    assert_eq!(state(cx), (Some(1.), generation + 1));
    for _ in 0..4 {
        wheel(cx, 3., Modifiers::none());
    }
    let (level, reads) = state(cx);
    assert!(level.unwrap() > 2.);
    assert_eq!(reads, generation + 1);
    assert!(cx.debug_bounds("ql-zoom").is_none());
    assert!(cx.debug_bounds("photo-strip").is_none());
    assert_eq!(cx.debug_bounds("ql-image").unwrap(), stage);
    // A moving touchpad must not flash the controls between scroll events.
    cx.simulate_mouse_move(controls.center(), None, Modifiers::none());
    cx.run_until_parked();
    assert!(cx.debug_bounds("ql-zoom").is_none());
    for _ in 0..2 {
        cx.executor().advance_clock(Duration::from_millis(500));
        cx.run_until_parked();
    }
    click_drawn(cx, "ql-zoom-out");
    assert!(state(cx).0 < level);
    cx.simulate_keystrokes("ctrl-0");
    assert!(state(cx).0.is_none());
    click_drawn(cx, "ql-zoom-in");
    assert!(state(cx).0.is_some());
    click_drawn(cx, "photo-thumb-1");
    wait_until(cx, &view, "second photo", previewed);
    assert!(state(cx).0.is_none());
    click_drawn(cx, "ql-image");
    assert_eq!(state(cx).0, Some(2.));
    click_drawn(cx, "ql-zoom");
    assert!(state(cx).0.is_none());
}

#[gpui::test]
fn quick_look_photo_tools_idle_expand_rotate_and_reset(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\photos", vec![file("a.png", 100), file("b.png", 100)]);
    for name in ["a.png", "b.png"] {
        fs.set_content(PathBuf::from(r"C:\photos").join(name), png_bytes(120, 80));
    }
    let (view, cx) = setup(cx, fs, Arc::default(), r"C:\photos");
    wait_until(cx, &view, "load", loaded(r"C:\photos"));
    cx.simulate_keystrokes("down space");
    wait_until(cx, &view, "preview", previewed);
    cx.simulate_resize(gpui::size(px(1920.), px(1080.)));
    cx.run_until_parked();
    let initial = cx.debug_bounds("quick-look").unwrap();
    assert_eq!(initial.size.width, crate::theme::ql_max_w());
    for width in [1024., 860., 780., 660., 520., 360.] {
        cx.simulate_resize(gpui::size(px(width), px(520.)));
        cx.run_until_parked();
        let tools = cx.debug_bounds("ql-zoom-pill").unwrap();
        let strip = cx.debug_bounds("photo-strip").unwrap();
        let info = cx.debug_bounds("ql-file-details").unwrap();
        assert!(tools.right() < info.left());
        assert!(strip.bottom() < tools.top() || (tools.right() < strip.left() && strip.right() < info.left()));
    }
    let stage = cx.debug_bounds("ql-image").unwrap();
    cx.executor().advance_clock(Duration::from_secs(3));
    cx.run_until_parked();
    assert!(cx.debug_bounds("ql-zoom").is_none());
    cx.simulate_mouse_move(stage.center(), None, Modifiers::none());
    cx.run_until_parked();
    click_drawn(cx, "ql-expand");
    assert!(cx.debug_bounds("ql-image").unwrap().size.height > stage.size.height);
    click_drawn(cx, "ql-expand");
    assert_eq!(cx.debug_bounds("ql-image").unwrap(), stage);
    click_drawn(cx, "ql-rotate-right");
    wait_until(cx, &view, "clockwise", |v| v.zoom.photo_turns() == 1);
    click_drawn(cx, "ql-rotate-left");
    assert_eq!(view.update(cx, |v, _| v.zoom.photo_turns()), 0);
    click_drawn(cx, "ql-rotate-left");
    wait_until(cx, &view, "counterclockwise", |v| v.zoom.photo_turns() == 3);
    click_drawn(cx, "ql-next-item");
    wait_until(cx, &view, "new photo", |v| v.preview.as_ref().is_some_and(|p| p.entry.name.as_ref() == "b.png"));
    assert_eq!(view.update(cx, |v, _| v.zoom.photo_turns()), 0);
}

#[gpui::test]
fn quick_look_audio_transport_stays_centered(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\music", vec![file("long-song-name-123456789.wav", 100), file("b.wav", 110)]);
    let (view, cx) = setup(cx, fs, Arc::default(), r"C:\music");
    wait_until(cx, &view, "load", loaded(r"C:\music"));
    cx.simulate_keystrokes("down space");
    for width in [1280., 585., 440., 340.] {
        cx.simulate_resize(gpui::size(px(width), px(540.)));
        cx.run_until_parked();
        let card = cx.debug_bounds("quick-look").unwrap();
        let wave = cx.debug_bounds("audio-waveform").unwrap();
        let play = cx.debug_bounds("audio-play").unwrap();
        let sound = cx.debug_bounds("audio-volume").unwrap();
        assert!(card.size.height < px(320.));
        assert!(wave.size.height > px(60.) && wave.bottom() < play.top());
        assert!((play.center().x - card.center().x).abs() < px(1.5));
        assert!(card.contains(&sound.center()) && sound.size.width > px(48.));
        assert!(sound.left() > play.right() || sound.top() >= play.bottom());
        assert!(cx.debug_bounds("audio-back").unwrap().right() < play.left());
        assert!(cx.debug_bounds("audio-forward").unwrap().left() > play.right());
    }
    click_drawn(cx, "ql-next-item");
    assert!(view.update(cx, |v, _| v.cursor == Some(1)));
}

fn previewed(v: &Explorer) -> bool {
    v.preview
        .as_ref()
        .is_some_and(|p| !matches!(p.body, PreviewBody::Loading(_)))
}

/// A folder with a long text file and enough other items for the list to scroll.
fn long_text_folder() -> Arc<FakeFs> {
    let fs = FakeFs::new();
    let mut entries = vec![file("a.txt", 4000)];
    entries.extend((0..200).map(|i| file(&format!("z{i:03}.bin"), 1)));
    fs.insert_dir(r"C:\q", entries);
    let text = (0..400)
        .map(|i| format!("line {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    fs.set_content(Path::new(r"C:\q\a.txt"), text.into_bytes());
    fs
}

/// Quick Look open on the long text file.
fn long_text(cx: &mut TestAppContext) -> (Entity<Explorer>, &mut VisualTestContext) {
    let (view, cx) = setup(
        cx,
        long_text_folder(),
        Arc::new(FakeShell::default()),
        r"C:\q",
    );
    wait_until(cx, &view, "load", loaded(r"C:\q"));
    cx.simulate_resize(gpui::size(px(1200.), px(800.)));
    cx.simulate_keystrokes("down space");
    wait_until(cx, &view, "text previewed", previewed);
    cx.run_until_parked();
    (view, cx)
}

/// The wheel over Quick Look's stage: `lines` (negative = down), with `modifiers`.
fn wheel(cx: &mut VisualTestContext, lines: f32, modifiers: Modifiers) {
    let center = cx
        .debug_bounds("ql-stage")
        .expect("Quick Look should be drawn")
        .center();
    cx.simulate_event(ScrollEvent {
        position: center,
        delta: ScrollDelta::Lines(point(0., lines)),
        modifiers,
        ..ScrollEvent::default()
    });
    cx.run_until_parked();
}

fn ctrl() -> Modifiers {
    Modifiers {
        control: true,
        ..Modifiers::default()
    }
}

/// The wheel over a text file scrolls it, and only it: the list behind stays put.
#[gpui::test]
fn wheel_scrolls_text_in_quick_look(cx: &mut TestAppContext) {
    let (view, cx) = long_text(cx);
    let list_before = view.update(cx, |v, _| v.list_scroll_for_test().y);
    wheel(cx, -5., Modifiers::none());
    let offset = view.update(cx, |v, _| v.look_scroll.offset().y);
    assert!(offset < px(0.), "the text should scroll, offset {offset:?}");
    assert_eq!(
        view.update(cx, |v, _| v.list_scroll_for_test().y),
        list_before,
        "the list scrolled behind Quick Look"
    );
}

/// Ctrl+wheel makes the text larger (it doesn't scroll it, and the list's icons stay as they
/// are); Ctrl+- and Ctrl+0 step back, and the zoom is dropped when Quick Look closes.
#[gpui::test]
fn ctrl_wheel_zooms_text_in_quick_look(cx: &mut TestAppContext) {
    let (view, cx) = long_text(cx);
    let tall = |cx: &mut VisualTestContext| view.update(cx, |v, _| v.look_scroll.max_offset().y);
    let before = tall(cx);
    let icons = view.update(cx, |v, _| v.icon_size);
    assert!((view.update(cx, |v, _| v.doc_zoom()) - 1.).abs() < f32::EPSILON);

    wheel(cx, 3., ctrl());
    wheel(cx, 3., ctrl());
    let zoom = view.update(cx, |v, _| v.doc_zoom());
    assert!(zoom > 1.2, "two notches in, zoom {zoom}");
    assert_eq!(view.update(cx, |v, _| v.look_scroll.offset().y), px(0.));
    assert!(tall(cx) > before, "larger text makes the page longer");
    assert_eq!(view.update(cx, |v, _| v.icon_size), icons);
    assert!(cx.debug_bounds("ql-doc-zoom").is_some(), "zoom chip shown");

    cx.simulate_keystrokes("ctrl--");
    assert!(view.update(cx, |v, _| v.doc_zoom()) < zoom);
    cx.simulate_keystrokes("ctrl-0");
    assert!((view.update(cx, |v, _| v.doc_zoom()) - 1.).abs() < f32::EPSILON);
    cx.run_until_parked();
    assert!(cx.debug_bounds("ql-doc-zoom").is_none(), "no chip at 100%");
    cx.simulate_keystrokes("ctrl-=");
    assert!(view.update(cx, |v, _| v.doc_zoom()) > 1.);

    // Esc and Space still close it; reopened, it starts at 100%.
    cx.simulate_keystrokes("escape");
    assert!(!view.update(cx, |v, _| v.quick_look));
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    cx.simulate_keystrokes("space");
    assert!(view.update(cx, |v, _| v.quick_look));
    assert!((view.update(cx, |v, _| v.doc_zoom()) - 1.).abs() < f32::EPSILON);
    cx.simulate_keystrokes("space");
    assert!(!view.update(cx, |v, _| v.quick_look));
}

/// Zoomed pages remain in the same continuous PDF list.
#[gpui::test]
fn zoomed_pdf_scrolls_across_page_breaks(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\p", vec![file("a.pdf", 100)]);
    let shell = Arc::new(FakeShell::default());
    let (view, cx) = setup(cx, fs, Arc::clone(&shell), r"C:\p");
    wait_until(cx, &view, "load", loaded(r"C:\p"));
    cx.simulate_resize(gpui::size(px(1200.), px(800.)));
    cx.simulate_keystrokes("down space");
    wait_until(cx, &view, "first PDF page", |v| {
        v.quick_look_pdf_page_for_test() == Some(0)
    });
    cx.run_until_parked();

    let fitted = cx.debug_bounds("ql-pdf-page-1").expect("fitted first page");
    wheel(cx, 3., ctrl());
    let list = cx.debug_bounds("ql-pdf-pages").expect("continuous PDF list");
    let zoomed = cx.debug_bounds("ql-pdf-page-1").expect("zoomed first page");
    assert!(zoomed.size.height > fitted.size.height);
    cx.simulate_event(ScrollEvent {
        position: list.center(),
        delta: ScrollDelta::Pixels(point(px(0.), -zoomed.size.height + list.size.height / 2.)),
        ..ScrollEvent::default()
    });
    cx.run_until_parked();

    let first = cx.debug_bounds("ql-pdf-page-1").expect("end of page one");
    let second = cx.debug_bounds("ql-pdf-page-2").expect("start of page two");
    assert!(first.top() < list.top() && first.bottom() > list.top());
    assert!(second.top() > list.top() && second.top() < list.bottom());
}

fn quicklook_on(cx: &mut VisualTestContext, on: bool) {
    cx.update(|_, cx| {
        crate::settings::SettingsStore::global(cx).update(cx, |s, cx| {
            s.update(|st| st.space_quicklook = on, cx);
        });
    });
}

/// With the setting off Space opens Gho's Quick Look; on (and QuickLook installed), Space runs
/// QuickLook with the item every time, which toggles its own preview, and Gho's stays closed.
#[gpui::test]
fn space_hands_the_item_to_quicklook_when_asked(cx: &mut TestAppContext) {
    let exe = PathBuf::from(r"C:\Users\u\AppData\Local\Programs\QuickLook\QuickLook.exe");
    crate::quicklook::pretend_installed(exe.clone());
    let exe = Some(exe);
    let shell = Arc::new(FakeShell::default());
    let (view, cx) = setup(cx, long_text_folder(), Arc::clone(&shell), r"C:\q");
    wait_until(cx, &view, "load", loaded(r"C:\q"));

    cx.simulate_keystrokes("down space");
    assert!(
        view.update(cx, |v, _| v.quick_look),
        "off: Gho's Quick Look"
    );
    cx.simulate_keystrokes("space");
    assert!(!view.update(cx, |v, _| v.quick_look));
    cx.run_until_parked();
    assert!(shell.quicklook_runs.lock().is_empty());

    quicklook_on(cx, true);
    cx.simulate_keystrokes("space");
    assert!(!view.update(cx, |v, _| v.quick_look), "on: not Gho's");
    let item = PathBuf::from(r"C:\q\a.txt");
    let wait_runs = |cx: &mut VisualTestContext, n: usize| {
        let deadline = Instant::now() + Duration::from_secs(5);
        while shell.quicklook_runs.lock().len() < n && Instant::now() < deadline {
            cx.run_until_parked();
            std::thread::yield_now();
        }
    };
    wait_runs(cx, 1);
    assert_eq!(*shell.quicklook_runs.lock(), [(exe.clone(), item.clone())]);
    // Space again: the same command, which closes QuickLook's preview.
    cx.simulate_keystrokes("space");
    wait_runs(cx, 2);
    assert_eq!(
        *shell.quicklook_runs.lock(),
        [(exe.clone(), item.clone()), (exe, item)]
    );
    assert!(!view.update(cx, |v, _| v.quick_look));
}

/// A QuickLook that isn't where Gho looks for the exe (portable, Microsoft Store) still gets
/// Space while it's running; with no QuickLook at all, Space stays Gho's even with the setting on.
#[gpui::test]
fn space_goes_to_a_running_quicklook_without_its_exe(cx: &mut TestAppContext) {
    let shell = Arc::new(FakeShell::default());
    let (view, cx) = setup(cx, long_text_folder(), Arc::clone(&shell), r"C:\q");
    wait_until(cx, &view, "load", loaded(r"C:\q"));
    quicklook_on(cx, true);

    cx.simulate_keystrokes("down space");
    assert!(
        view.update(cx, |v, _| v.quick_look),
        "no QuickLook: Gho's Quick Look"
    );
    cx.simulate_keystrokes("space");
    assert!(!view.update(cx, |v, _| v.quick_look));
    cx.run_until_parked();
    assert!(shell.quicklook_runs.lock().is_empty());

    crate::quicklook::pretend_running();
    cx.simulate_keystrokes("space");
    assert!(!view.update(cx, |v, _| v.quick_look), "running: not Gho's");
    let deadline = Instant::now() + Duration::from_secs(5);
    while shell.quicklook_runs.lock().is_empty() && Instant::now() < deadline {
        cx.run_until_parked();
        std::thread::yield_now();
    }
    assert_eq!(
        *shell.quicklook_runs.lock(),
        [(None, PathBuf::from(r"C:\q\a.txt"))]
    );
}
