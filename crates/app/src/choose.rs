//! Picking files for another program: `gho.exe --choose-files`.
//!
//! `gho_dialog.dll` (`dialog/gho_dialog.rs`), loaded into the program that wants a file, starts this
//! process and writes what it asks for to its input, one `key=value` a line up to `end`. A normal
//! Gho window opens with a bar at the bottom (`workspace_choose.rs`); what is picked goes back on
//! the output the same way: `filter=`, a `path=` for each file, `end`. No path: cancelled.
//!
//! The window stays until the input ends, so the program can enable its own window first and be
//! back in front when this one goes. The input also ends when that program does.
//!
//! The process lives for one question. It reads the user's settings and never writes them, and has
//! no notification icon, updates or index.

use std::collections::BTreeMap;
use std::io::{BufRead, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{
    App, Bounds, DisplayId, Global, Pixels, Point, RenderImage, SharedString, Size, WindowBounds, px,
};
use parking_lot::Mutex;
use rust_i18n::t;
use serde::{Deserialize, Serialize};

pub(crate) const ARG: &str = "--choose-files";

const FOS_PICKFOLDERS: u32 = 0x20;
const FOS_ALLOWMULTISELECT: u32 = 0x200;
const FOS_NODEREFERENCELINKS: u32 = 0x10_0000;

/// What the program asked for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Ask {
    /// The program's window.
    pub(crate) owner: isize,
    options: u32,
    /// The program's file name and, if it keeps several dialogs apart, which one this is.
    program: String,
    client: String,
    folder: Option<PathBuf>,
    default_folder: Option<PathBuf>,
    pub(crate) name: String,
    pub(crate) title: String,
    ok: String,
    label: String,
    /// File types to choose from: patterns (`*.png;*.jpg`) and name.
    pub(crate) types: Vec<(String, String)>,
    /// The type to start with, from 0.
    first_type: usize,
}

impl Ask {
    /// Reads up to the `end` line; `None` when the input stops before it.
    fn read(input: impl BufRead) -> Option<Self> {
        let mut ask = Self::default();
        for line in input.lines() {
            let line = line.ok()?;
            let Some((key, value)) = line.split_once('=') else {
                if line == "end" {
                    return Some(ask);
                }
                continue;
            };
            let text = || value.to_owned();
            match key {
                "owner" => ask.owner = value.parse().unwrap_or_default(),
                "options" => ask.options = value.parse().unwrap_or_default(),
                "program" => ask.program = value.to_lowercase(),
                "client" => ask.client = text(),
                "folder" => ask.folder = Some(value.into()),
                "default" => ask.default_folder = Some(value.into()),
                "name" => ask.name = text(),
                "title" => ask.title = text(),
                "ok" => ask.ok = without_access_key(value),
                "label" => ask.label = without_access_key(value),
                "type" => {
                    if let Some((patterns, name)) = value.split_once('|') {
                        ask.types.push((patterns.to_owned(), name.to_owned()));
                    }
                }
                "chosen" => {
                    ask.first_type = value.parse::<usize>().unwrap_or_default().saturating_sub(1);
                }
                _ => {}
            }
        }
        None
    }

    /// Folders are picked, not files.
    pub(crate) const fn folders(&self) -> bool {
        self.options & FOS_PICKFOLDERS != 0
    }

    pub(crate) const fn several(&self) -> bool {
        self.options & FOS_ALLOWMULTISELECT != 0
    }

    /// Text of the button that takes the choice.
    pub(crate) fn ok_text(&self) -> SharedString {
        if !self.ok.is_empty() {
            self.ok.clone().into()
        } else if self.folders() {
            t!("choose.select_folder").into_owned().into()
        } else {
            t!("choose.open").into_owned().into()
        }
    }

    /// What the window asks for. Programs mostly send the title every "Open" window has; one of
    /// their own ("Choose a profile picture") says more than Gho can.
    pub(crate) fn heading(&self) -> SharedString {
        const PLAIN: [&str; 6] = [
            "open",
            "open file",
            "open folder",
            "select file",
            "select folder",
            "browse for folder",
        ];
        let title = self.title.trim();
        let own = !title.is_empty()
            && title != self.ok
            && !PLAIN.contains(&title.to_lowercase().as_str());
        if own {
            title.to_owned().into()
        } else if self.folders() {
            t!("choose.head_folder").into_owned().into()
        } else if self.several() {
            t!("choose.head_files").into_owned().into()
        } else {
            t!("choose.head_file").into_owned().into()
        }
    }

    pub(crate) fn name_text(&self) -> SharedString {
        if !self.label.is_empty() {
            self.label.clone().into()
        } else if self.folders() {
            t!("choose.folder").into_owned().into()
        } else {
            t!("choose.name").into_owned().into()
        }
    }

    #[cfg(test)]
    pub(crate) fn for_test(several: bool) -> Self {
        Self {
            options: if several { FOS_ALLOWMULTISELECT } else { 0 },
            program: "paint.exe".into(),
            // Every file, as the names shown are the whole process's.
            types: vec![("*.*".into(), "All files".into())],
            ..Self::default()
        }
    }

    /// Which "last folder" this dialog has.
    fn memory_key(&self) -> String {
        format!("{} {}", self.program, self.client)
            .trim_end()
            .to_owned()
    }
}

/// `&Open` or `&File name:` as plain text.
fn without_access_key(text: &str) -> String {
    text.replace("&&", "\u{1}")
        .replace('&', "")
        .replace('\u{1}', "&")
        .trim_end_matches(':')
        .to_owned()
}

/// The question this process is answering.
pub(crate) struct Choosing {
    pub(crate) ask: Ask,
    pub(crate) asker: Asker,
    pub(crate) type_ix: usize,
    /// Why the choice wasn't taken.
    pub(crate) message: Option<SharedString>,
    shell: Arc<dyn crate::shell::Shell>,
    /// What was handed over, instead of writing it.
    #[cfg(test)]
    pub(crate) picked: Vec<PathBuf>,
}

impl Global for Choosing {}

/// The program that wants the files, as people know it.
#[derive(Clone, Default)]
pub(crate) struct Asker {
    pub(crate) name: Option<SharedString>,
    pub(crate) icon: Option<Arc<RenderImage>>,
}

impl Asker {
    /// From the file name alone, which comes in lower case.
    fn named_after(program: &str) -> Self {
        let mut letters = program.strip_suffix(".exe").unwrap_or(program).chars();
        let name = letters
            .next()
            .map(|first| first.to_uppercase().chain(letters).collect::<String>());
        Self {
            name: name.map(Into::into),
            icon: None,
        }
    }

    /// The name and icon in the program's own file. Blocking.
    fn look_up(ask: &Ask) -> Option<Self> {
        let exe = crate::win::window_exe(ask.owner)?;
        // The window can belong to another program, such as the frame around a Store app.
        let name = exe.file_name()?.to_string_lossy().to_lowercase();
        (name == ask.program).then(|| Self {
            name: crate::win::program_name(&exe).map(Into::into),
            icon: crate::win_icons::file_icon(&exe, crate::media::SYSTEM_ICON_SIZE)
                .and_then(crate::media::to_render_image),
        })
    }
}

/// Last folders and the window size, in `%LOCALAPPDATA%\Gho\choose.json`.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Memory {
    folders: BTreeMap<String, PathBuf>,
    size: Option<(f32, f32)>,
    maximized: bool,
}

/// The window's size (when not maximized) and whether it is maximized, for the next time.
static SIZE: Mutex<Option<((f32, f32), bool)>> = Mutex::new(None);
static ANSWERED: AtomicBool = AtomicBool::new(false);

impl Memory {
    fn path() -> Option<PathBuf> {
        Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"Gho\choose.json"))
    }

    fn load() -> Self {
        Self::path()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    /// Notes the folder picked from, for this program (none when cancelled), and the window's size.
    fn learn(picked: Option<(String, PathBuf)>) {
        let sized = *SIZE.lock();
        if picked.is_none() && sized.is_none() {
            return;
        }
        let mut memory = Self::load();
        memory.folders.extend(picked);
        if let Some((size, maximized)) = sized {
            memory.size = Some(size);
            memory.maximized = maximized;
        }
        if let (Some(path), Ok(bytes)) = (Self::path(), serde_json::to_vec_pretty(&memory))
            && let Err(err) = std::fs::write(&path, bytes)
        {
            log::warn!("cannot write {}: {err}", path.display());
        }
    }
}

/// How to open the window.
pub(crate) struct Start {
    pub(crate) ask: Ask,
    pub(crate) folder: Option<PathBuf>,
    pub(crate) size: Option<(f32, f32)>,
    pub(crate) maximized: bool,
}

/// Reads the question. Blocking; before the window. `None`: nobody asked.
pub(crate) fn start() -> Option<Start> {
    let ask = Ask::read(std::io::stdin().lock())?;
    DIALOG.store(true, Ordering::Relaxed);
    let memory = Memory::load();
    let last = memory.folders.get(&ask.memory_key());
    let folder = ask
        .folder
        .clone()
        // Deleted since, or on a drive that is gone: not worth an error to start with.
        .or_else(|| last.filter(|p| p.is_dir()).cloned())
        .or_else(|| ask.default_folder.clone());
    // Until the input ends: answered, or the program is gone.
    crate::explorer::spawn_thread("choose-input", || {
        let mut rest = [0u8; 64];
        while matches!(std::io::stdin().lock().read(&mut rest), Ok(n) if n > 0) {}
        crate::win::exit_now();
    });
    Some(Start {
        size: memory.size,
        maximized: memory.maximized,
        folder,
        ask,
    })
}

/// Makes this process the one answering `ask`.
pub(crate) fn begin(ask: Ask, shell: Arc<dyn crate::shell::Shell>, cx: &mut App) {
    let type_ix = ask.first_type.min(ask.types.len().saturating_sub(1));
    show_type(&ask, type_ix);
    let asker = Asker::named_after(&ask.program);
    if ask.owner != 0 {
        let ask = ask.clone();
        let look = cx
            .background_executor()
            .spawn(async move { Asker::look_up(&ask) });
        cx.spawn(async move |cx| {
            if let Some(found) = look.await {
                cx.update(|cx| {
                    let asker = &mut cx.global_mut::<Choosing>().asker;
                    asker.icon = found.icon;
                    asker.name = found.name.or_else(|| asker.name.take());
                    cx.refresh_windows();
                });
            }
        })
        .detach();
    }
    cx.set_global(Choosing {
        ask,
        asker,
        type_ix,
        message: None,
        shell,
        #[cfg(test)]
        picked: Vec::new(),
    });
}

/// Lists show only what fits the type (only folders when those are picked).
fn show_type(ask: &Ask, ix: usize) {
    let patterns = ask.types.get(ix).map(|t| t.0.as_str());
    arke_core::entry::set_shown_names(if ask.folders() { Some("") } else { patterns });
}

pub(crate) fn set_type(ix: usize, cx: &mut App) {
    let choosing = cx.global_mut::<Choosing>();
    choosing.type_ix = ix;
    show_type(&choosing.ask, ix);
    // Every pane looks at the rules for what is listed when the settings change.
    crate::settings::SettingsStore::global(cx).update(cx, |_, cx| cx.notify());
}

/// Set for good in a process that picks files.
static DIALOG: AtomicBool = AtomicBool::new(false);

/// [`active`] where there is no `App` at hand.
pub(crate) fn in_dialog() -> bool {
    DIALOG.load(Ordering::Relaxed)
}

/// Where the window goes: over the middle of the program's window, all of it on that screen.
pub(crate) fn place(
    owner: isize,
    size: Option<(f32, f32)>,
    cx: &App,
) -> (Bounds<Pixels>, Option<DisplayId>) {
    let want = size.map_or_else(
        || gpui::size(px(1000.), px(660.)),
        |(w, h)| gpui::size(px(w), px(h)),
    );
    let on = crate::win::on_screen(owner);
    let found = on.and_then(|on| {
        let display = cx
            .displays()
            .into_iter()
            .find(|d| u64::from(d.id()) == on.monitor)?;
        // Physical to logical pixels on that screen.
        let screen = display.bounds();
        let scale = (on.screen[2] - on.screen[0]) as f32 / f32::from(screen.size.width);
        let middle =
            |a: usize, b: usize| ((on.window[a] + on.window[b]) / 2 - on.screen[a]) as f32 / scale;
        let center = screen.origin + gpui::point(px(middle(0, 2)), px(middle(1, 3)));
        Some((
            over(center, want, display.visible_bounds()),
            Some(display.id()),
        ))
    });
    found.unwrap_or_else(|| (Bounds::centered(None, want, cx), None))
}

/// `size` around `center`, moved and shrunk to stay in `room`.
fn over(center: Point<Pixels>, size: Size<Pixels>, room: Bounds<Pixels>) -> Bounds<Pixels> {
    let size = size.min(&room.size.map(|side| side * 0.95));
    let fit = |at: Pixels, len: Pixels, from: Pixels, space: Pixels| {
        (at - len / 2.).min(from + space - len).max(from)
    };
    Bounds::new(
        gpui::point(
            fit(center.x, size.width, room.origin.x, room.size.width),
            fit(center.y, size.height, room.origin.y, room.size.height),
        ),
        size,
    )
}

/// Several items were opened together: the files (or folders) among them.
pub(crate) fn pick_among(targets: &[(PathBuf, bool)], cx: &mut App) {
    let folders = cx.global::<Choosing>().ask.folders();
    let paths = targets.iter().filter(|(_, dir)| *dir == folders);
    pick(paths.map(|(path, _)| path.clone()).collect(), cx);
}

pub(crate) fn active(cx: &App) -> bool {
    cx.has_global::<Choosing>()
}

pub(crate) fn say(message: impl Into<SharedString>, cx: &mut App) {
    cx.global_mut::<Choosing>().message = Some(message.into());
    cx.refresh_windows();
}

pub(crate) fn note_size(bounds: WindowBounds) {
    let maximized = !matches!(bounds, WindowBounds::Windowed(_));
    let size = bounds.get_bounds().size;
    // A minimized window has none.
    if size.width > px(100.) && size.height > px(100.) {
        *SIZE.lock() = Some(((size.width.into(), size.height.into()), maximized));
    }
}

/// Hands `paths` to the program that asked, or says why not.
pub(crate) fn pick(paths: Vec<PathBuf>, cx: &mut App) {
    let choosing = cx.global::<Choosing>();
    let ask = &choosing.ask;
    let refused = if paths.len() > 1 && !ask.several() {
        Some(t!("choose.only_one"))
    } else if paths.iter().any(|p| arke_core::remote::is_remote(p)) {
        Some(t!("choose.remote"))
    } else {
        None
    };
    if let Some(why) = refused {
        say(why.into_owned(), cx);
        return;
    }
    #[cfg(test)]
    if !paths.is_empty() {
        cx.global_mut::<Choosing>().picked = paths;
        return;
    }
    #[cfg(not(test))]
    hand_over(paths, choosing);
}

#[cfg_attr(test, allow(dead_code, reason = "tests look at `picked`"))]
fn hand_over(paths: Vec<PathBuf>, choosing: &Choosing) {
    let ask = &choosing.ask;
    if paths.is_empty() || ANSWERED.swap(true, Ordering::Relaxed) {
        return;
    }
    let shell = Arc::clone(&choosing.shell);
    let follow = ask.options & FOS_NODEREFERENCELINKS == 0 && !ask.folders();
    let folder = if ask.folders() {
        paths.first().cloned()
    } else {
        paths
            .first()
            .and_then(|p| p.parent())
            .map(Path::to_path_buf)
    };
    let (key, filter) = (ask.memory_key(), choosing.type_ix + 1);
    crate::explorer::spawn_thread("choose-answer", move || {
        let paths: Vec<PathBuf> = paths
            .into_iter()
            .map(|path| {
                let link = path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("lnk"));
                let target = (follow && link)
                    .then(|| shell.shortcut_target(&path))
                    .flatten();
                match target {
                    Some((target, false)) => target,
                    _ => path,
                }
            })
            .collect();
        Memory::learn(folder.map(|folder| (key, folder)));
        answer(&paths, filter);
    });
}

pub(crate) fn cancel() {
    if !ANSWERED.swap(true, Ordering::Relaxed) {
        // Before the answer: the process ends once it has arrived.
        Memory::learn(None);
        answer(&[], 0);
    }
}

/// Writes the answer; the other side ends the input once it has it.
fn answer(paths: &[PathBuf], filter: usize) {
    let sent = reply(paths, filter).and_then(|text| {
        let mut out = std::io::stdout().lock();
        out.write_all(text.as_bytes())?;
        out.flush()
    });
    if let Err(err) = sent {
        log::warn!("the answer did not arrive: {err}");
        crate::win::exit_now();
    }
}

fn reply(paths: &[PathBuf], filter: usize) -> std::io::Result<String> {
    use std::fmt::Write as _;
    let mut text = String::new();
    if !paths.is_empty() {
        let _ = writeln!(text, "filter={filter}");
    }
    for path in paths {
        let path = path
            .to_str()
            .ok_or_else(|| std::io::Error::other("a name that is not Unicode"))?;
        let _ = writeln!(text, "path={path}");
    }
    text.push_str("end\n");
    Ok(text)
}

/// A file type's name without the patterns many programs put behind it: "Images (*.png;*.jpg)".
pub(crate) fn type_name(name: &str) -> &str {
    match name.rsplit_once('(') {
        Some((name, patterns)) if patterns.contains('*') && !name.trim().is_empty() => name.trim(),
        _ => name,
    }
}

/// A file type's patterns as endings: "png, jpg". Empty when it takes every file.
pub(crate) fn type_endings(patterns: &str) -> String {
    let endings: Vec<&str> = patterns
        .split(';')
        .map(|p| p.trim().trim_start_matches("*."))
        .filter(|p| !p.is_empty() && *p != "*")
        .collect();
    endings.join(", ")
}

/// What was typed, as names: one, or several in quotes (`"a.png" "b.png"`).
pub(crate) fn typed_names(text: &str) -> Vec<String> {
    let text = text.trim();
    let names: Vec<String> = if text.contains('"') {
        text.split('"')
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map(str::to_owned)
            .collect()
    } else {
        vec![text.to_owned()]
    };
    names.into_iter().filter(|n| !n.is_empty()).collect()
}

/// What typed names turn out to be.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Typed {
    Files(Vec<PathBuf>),
    Folder(PathBuf),
    Missing(String),
}

/// Looks typed names up from `folder`. Blocking.
pub(crate) fn look_up(names: Vec<String>, folder: Option<&Path>) -> Typed {
    let mut files = Vec::new();
    for name in names {
        // As in the path bar: "..", "C:" and "a/b" work too.
        let path = arke_core::path::resolve_input(folder.unwrap_or_else(|| Path::new("")), &name)
            .unwrap_or_else(|| PathBuf::from(&name));
        match std::fs::metadata(&path) {
            Ok(meta) if meta.is_dir() => return Typed::Folder(path),
            Ok(_) if path.is_absolute() => files.push(path),
            _ => return Typed::Missing(name),
        }
    }
    Typed::Files(files)
}

#[cfg(test)]
#[path = "../dialog/gho_dialog.rs"]
#[allow(
    dead_code,
    unreachable_pub,
    clippy::pedantic,
    clippy::undocumented_unsafe_blocks,
    clippy::missing_const_for_fn,
    reason = "built by itself, without the app's lints"
)]
mod dialog;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_is_read() {
        let text = "owner=1234\noptions=512\nprogram=Chrome.exe\nfolder=C:\\a=b\nok=&Open\n\
                    label=File &name:\ntype=*.png;*.jpg|Images (*.png)\ntype=*.*|All\nchosen=2\nend\n";
        let ask = Ask::read(text.as_bytes()).unwrap();
        assert_eq!(
            (ask.owner, ask.several(), ask.folders()),
            (1234, true, false)
        );
        assert_eq!(ask.folder.as_deref(), Some(Path::new("C:\\a=b")));
        assert_eq!((ask.ok.as_str(), ask.label.as_str()), ("Open", "File name"));
        assert_eq!(
            ask.types[0],
            ("*.png;*.jpg".into(), "Images (*.png)".into())
        );
        assert_eq!((ask.types.len(), ask.first_type), (2, 1));
        assert_eq!(ask.memory_key(), "chrome.exe");
        assert_eq!(Ask::read(&b"owner=1\n"[..]), None, "cut off");
    }

    #[test]
    fn a_file_type_is_named_without_its_patterns() {
        assert_eq!(type_name("Images (*.png;*.jpg)"), "Images");
        assert_eq!(type_name("Photos (RAW)"), "Photos (RAW)");
        assert_eq!(type_name("(*.png)"), "(*.png)");
        assert_eq!(type_endings("*.png; *.jpg"), "png, jpg");
        assert_eq!(type_endings("*.*"), "");
    }

    #[test]
    fn the_heading_says_what_is_wanted() {
        let head = |title: &str, options: u32| {
            let ask = Ask {
                title: title.into(),
                options,
                ..Ask::default()
            };
            ask.heading().to_string()
        };
        assert_eq!(head("Open", 0), "Choose a file");
        assert_eq!(head("", FOS_ALLOWMULTISELECT), "Choose files");
        assert_eq!(head("Select Folder", FOS_PICKFOLDERS), "Choose a folder");
        assert_eq!(head("Choose a picture", 0), "Choose a picture");
        let paint = Asker::named_after("paint.exe");
        assert_eq!(paint.name.as_deref(), Some("Paint"));
        assert!(Asker::named_after("").name.is_none());
    }

    /// Both ends of the wire agree.
    #[test]
    fn the_answer_is_read_by_the_library() {
        let paths = [
            PathBuf::from(r"C:\a\相片 1.png"),
            PathBuf::from(r"D:\x=y.txt"),
        ];
        let got = dialog::Reply::read(&reply(&paths, 2).unwrap()).unwrap();
        assert_eq!(got.paths, [r"C:\a\相片 1.png", r"D:\x=y.txt"]);
        assert_eq!(got.filter, 2);
        assert_eq!(
            dialog::Reply::read(&reply(&[], 0).unwrap()),
            Some(dialog::Reply::default()),
            "cancelled"
        );
        assert_eq!(dialog::Reply::read("path=C:\\a\n"), None, "Gho went away");
    }

    #[test]
    fn typed_names_are_one_or_several() {
        assert_eq!(typed_names(" my file.txt "), ["my file.txt"]);
        assert_eq!(typed_names(r#""a b.png" "c.png""#), ["a b.png", "c.png"]);
        assert!(typed_names("  ").is_empty());
    }

    #[test]
    fn typed_names_are_looked_up() {
        let dir = std::env::temp_dir().join(format!("gho-choose-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("a.txt"), "x").unwrap();
        let look = |name: &str| look_up(vec![name.into()], Some(&dir));
        assert_eq!(look("a.txt"), Typed::Files(vec![dir.join("a.txt")]));
        assert_eq!(look("sub"), Typed::Folder(dir.join("sub")));
        assert_eq!(look("b.txt"), Typed::Missing("b.txt".into()));
        assert_eq!(look(".."), Typed::Folder(std::env::temp_dir().components().collect()));
        assert_eq!(look("sub/../a.txt"), Typed::Files(vec![dir.join("a.txt")]));
        assert_eq!(look("C:"), Typed::Folder("C:\\".into()));
        let full = dir.join("a.txt").to_str().unwrap().to_owned();
        assert_eq!(
            look_up(vec![full], None),
            Typed::Files(vec![dir.join("a.txt")])
        );
        assert_eq!(
            look_up(vec!["Cargo.toml".into()], None),
            Typed::Missing("Cargo.toml".into())
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
