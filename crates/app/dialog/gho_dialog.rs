//! `gho_dialog.dll`: lets other programs pick files in Gho.
//!
//! Programs ask Windows for its "Open" window by class id (`CLSID_FileOpenDialog`). With "Pick files
//! with Gho" on, that id points at this library for the current user (`file_dialog.rs`), so it is
//! loaded into browsers, chat programs and whatever else opens files. It therefore stays tiny: no
//! crates, no threads or windows of its own until a dialog is shown, and nothing it can't do ever
//! fails, it goes to Windows' own dialog instead.
//!
//! Every [`Dialog`] wraps a real Windows dialog. What the program sets goes to that one and is noted
//! here. `Show` starts `gho.exe --choose-files`, passes on what was noted, and waits (pumping the
//! program's messages) for the paths. Windows' dialog is shown instead when Gho is missing or does
//! not answer, and when the program uses something Gho has no counterpart for: controls of its own
//! in the dialog, or any interface but the three below.
//!
//! `build.rs` compiles this file by itself (`rustc --crate-type cdylib`) and `file_dialog.rs` embeds
//! the result; the app's tests include it as a module. The wire format is in [`Dialog::request`] and
//! [`Reply::read`]; `choose.rs` is the other end.

#![allow(non_snake_case, clippy::missing_safety_doc)]

use std::cell::{Cell, RefCell};
use std::ffi::{OsStr, OsString, c_void};
use std::io::{Read, Write};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU32, Ordering};

type Ptr = *mut c_void;
type Hr = i32;
type Wide = *const u16;

const S_OK: Hr = 0;
const S_FALSE: Hr = 1;
const E_POINTER: Hr = 0x8000_4003_u32 as i32;
const E_FAIL: Hr = 0x8000_4005_u32 as i32;
const E_NOINTERFACE: Hr = 0x8000_4002_u32 as i32;
const E_OUTOFMEMORY: Hr = 0x8007_000E_u32 as i32;
const CLASS_E_CLASSNOTAVAILABLE: Hr = 0x8004_0111_u32 as i32;
/// `HRESULT_FROM_WIN32(ERROR_CANCELLED)`
const CANCELLED: Hr = 0x8007_04C7_u32 as i32;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Guid(u32, u16, u16, [u8; 8]);

const OPEN_DIALOG: Guid = Guid(
    0xDC1C_5A9C,
    0xE88A,
    0x4DDE,
    [0xA5, 0xA1, 0x60, 0xF8, 0x2A, 0x20, 0xAE, 0xF7],
);
const IID_UNKNOWN: Guid = Guid(0, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_CLASS_FACTORY: Guid = Guid(1, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_MODAL_WINDOW: Guid = Guid(
    0xB4DB_1657,
    0x70D7,
    0x485E,
    [0x8E, 0x3E, 0x6F, 0xCB, 0x5A, 0x5C, 0x18, 0x02],
);
const IID_FILE_DIALOG: Guid = Guid(
    0x42F8_5136,
    0xDB7E,
    0x439C,
    [0x85, 0xF1, 0xE4, 0x07, 0x5D, 0x13, 0x5F, 0xC8],
);
const IID_OPEN_DIALOG: Guid = Guid(
    0xD57C_7288,
    0xD4AD,
    0x4768,
    [0xBE, 0x02, 0x9D, 0x96, 0x95, 0x32, 0xD9, 0x60],
);
const IID_SHELL_ITEM: Guid = Guid(
    0x4382_6D1E,
    0xE718,
    0x42EE,
    [0xBC, 0x55, 0xA1, 0xE2, 0x61, 0xC3, 0x7B, 0xFE],
);
/// Asked for by COM itself (marshaling, threading): "no" is a normal answer, not a feature the
/// program needs. `IMarshal`, `IAgileObject`, `INoMarshal`, `IStdMarshalInfo`, `IExternalConnection`.
const PLUMBING: [Guid; 5] = [
    Guid(3, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]),
    Guid(
        0x94EA_2B94,
        0xE9CC,
        0x49E0,
        [0xC0, 0xFF, 0xEE, 0x64, 0xCA, 0x8F, 0x5B, 0x90],
    ),
    Guid(
        0xECC8_691B,
        0xC1DB,
        0x4DC0,
        [0x85, 0x5E, 0x65, 0xF6, 0xC5, 0x51, 0xAF, 0x49],
    ),
    Guid(0x18, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]),
    Guid(0x19, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]),
];

const SIGDN_FILESYSPATH: u32 = 0x8005_8000;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[repr(C)]
struct Msg {
    hwnd: Ptr,
    message: u32,
    wparam: usize,
    lparam: isize,
    time: u32,
    point: [i32; 2],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct FilterSpec {
    name: Wide,
    spec: Wide,
}

#[link(name = "user32")]
unsafe extern "system" {
    fn EnableWindow(hwnd: Ptr, enable: i32) -> i32;
    fn IsWindowEnabled(hwnd: Ptr) -> i32;
    fn AllowSetForegroundWindow(pid: u32) -> i32;
    fn MsgWaitForMultipleObjectsEx(
        n: u32,
        handles: *const Ptr,
        ms: u32,
        wake: u32,
        flags: u32,
    ) -> u32;
    fn PeekMessageW(msg: *mut Msg, hwnd: Ptr, min: u32, max: u32, remove: u32) -> i32;
    fn TranslateMessage(msg: *const Msg) -> i32;
    fn DispatchMessageW(msg: *const Msg) -> isize;
    fn PostQuitMessage(code: i32);
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetSystemDirectoryW(buffer: *mut u16, len: u32) -> u32;
    fn LoadLibraryW(name: Wide) -> Ptr;
    fn GetProcAddress(module: Ptr, name: *const u8) -> Ptr;
    fn GetModuleHandleExW(flags: u32, address: *const c_void, module: *mut Ptr) -> i32;
    fn GetModuleFileNameW(module: Ptr, buffer: *mut u16, len: u32) -> u32;
    fn CreateEventW(security: Ptr, manual: i32, set: i32, name: Wide) -> Ptr;
    fn SetEvent(event: Ptr) -> i32;
    fn CloseHandle(handle: Ptr) -> i32;
}

#[link(name = "ole32")]
unsafe extern "system" {
    fn CoTaskMemAlloc(size: usize) -> Ptr;
    fn CoTaskMemFree(memory: Ptr);
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn SHCreateItemFromParsingName(path: Wide, context: Ptr, iid: *const Guid, out: *mut Ptr)
    -> Hr;
    fn SHParseDisplayName(
        path: Wide,
        context: Ptr,
        out: *mut Ptr,
        wanted: u32,
        got: *mut u32,
    ) -> Hr;
    fn SHCreateShellItemArrayFromIDLists(n: u32, lists: *const Ptr, out: *mut Ptr) -> Hr;
}

// ───────────────────────── Text ─────────────────────────

fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain(Some(0)).collect()
}

/// A NUL-terminated string from the program; empty for null.
unsafe fn text(from: Wide) -> String {
    if from.is_null() {
        return String::new();
    }
    let mut len = 0;
    // SAFETY: the caller passes a NUL-terminated string, read up to its end.
    unsafe {
        while *from.add(len) != 0 {
            len += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(from, len))
    }
}

/// `text` for the program to free, as COM strings are.
unsafe fn give_text(text: &str, out: *mut *mut u16) -> Hr {
    if out.is_null() {
        return E_POINTER;
    }
    let text = wide(text);
    // SAFETY: the block holds `text.len()` units; `out` is the program's pointer, checked above.
    unsafe {
        let copy = CoTaskMemAlloc(text.len() * 2).cast::<u16>();
        *out = copy;
        if copy.is_null() {
            return E_OUTOFMEMORY;
        }
        std::ptr::copy_nonoverlapping(text.as_ptr(), copy, text.len());
    }
    S_OK
}

// ───────────────────────── Calling COM objects ─────────────────────────

/// Entry `slot` of a COM object's method table, as the function type `F`.
unsafe fn method<F: Copy>(object: Ptr, slot: usize) -> F {
    const { assert!(size_of::<F>() == size_of::<Ptr>()) };
    // SAFETY: `object` is a live COM object whose table has `slot`, and `F` is that method's type.
    unsafe { std::mem::transmute_copy(&*(*object.cast::<*const Ptr>()).add(slot)) }
}

unsafe fn add_ref(object: Ptr) {
    if !object.is_null() {
        // SAFETY: `object` is a live COM object.
        unsafe { method::<unsafe extern "system" fn(Ptr) -> u32>(object, 1)(object) };
    }
}

unsafe fn release(object: Ptr) {
    if !object.is_null() {
        // SAFETY: `object` is a live COM object with a reference to give up.
        unsafe { method::<unsafe extern "system" fn(Ptr) -> u32>(object, 2)(object) };
    }
}

/// `IShellItem::GetDisplayName`.
unsafe fn item_name(item: Ptr, kind: u32) -> Option<String> {
    if item.is_null() {
        return None;
    }
    let mut name: *mut u16 = null_mut();
    // SAFETY: `item` is a live IShellItem; the string it returns is freed once.
    unsafe {
        let get: unsafe extern "system" fn(Ptr, u32, *mut *mut u16) -> Hr = method(item, 5);
        if get(item, kind, &raw mut name) < 0 || name.is_null() {
            return None;
        }
        let shown = text(name);
        CoTaskMemFree(name.cast());
        Some(shown)
    }
}

unsafe fn shell_item(path: &str, out: *mut Ptr) -> Hr {
    // SAFETY: a NUL-terminated string and the program's pointer, checked by the callers.
    unsafe { SHCreateItemFromParsingName(wide(path).as_ptr(), null_mut(), &IID_SHELL_ITEM, out) }
}

/// Windows' own dialog class.
unsafe fn windows_factory(iid: *const Guid, out: *mut Ptr) -> Hr {
    let mut dir = [0u16; 300];
    // SAFETY: `dir` has room for the length passed; the export has this signature.
    unsafe {
        let len = GetSystemDirectoryW(dir.as_mut_ptr(), 300) as usize;
        if len == 0 || len >= 280 {
            return E_FAIL;
        }
        let mut path = PathBuf::from(OsString::from_wide(&dir[..len]));
        path.push("comdlg32.dll");
        let module = LoadLibraryW(wide(path).as_ptr());
        if module.is_null() {
            return E_FAIL;
        }
        let get = GetProcAddress(module, c"DllGetClassObject".as_ptr().cast());
        if get.is_null() {
            return E_FAIL;
        }
        let get: unsafe extern "system" fn(*const Guid, *const Guid, *mut Ptr) -> Hr =
            std::mem::transmute(get);
        get(&OPEN_DIALOG, iid, out)
    }
}

// ───────────────────────── What Gho is asked and answers ─────────────────────────

/// Where Gho is and which settings it uses, written next to this library as `gho_dialog.txt`.
#[derive(Default, Debug, PartialEq, Eq)]
pub struct Home {
    pub exe: PathBuf,
    /// Environment for Gho (a test version keeps its settings in folders of its own).
    pub env: Vec<(String, String)>,
}

impl Home {
    pub fn parse(text: &str) -> Option<Self> {
        let mut home = Self::default();
        for line in text.lines() {
            match line.split_once('=') {
                Some(("exe", exe)) => home.exe = exe.into(),
                Some((name @ ("APPDATA" | "LOCALAPPDATA"), value)) => {
                    home.env.push((name.to_owned(), value.to_owned()));
                }
                _ => {}
            }
        }
        (!home.exe.as_os_str().is_empty()).then_some(home)
    }

    fn read() -> Option<Self> {
        let mut module = null_mut();
        let mut path = vec![0u16; 1024];
        // SAFETY: flags 4|2: the address is in this library, whose count stays as it is.
        let len = unsafe {
            if GetModuleHandleExW(6, (&raw const OBJECTS).cast(), &raw mut module) == 0 {
                return None;
            }
            GetModuleFileNameW(module, path.as_mut_ptr(), 1024) as usize
        };
        let library = PathBuf::from(OsString::from_wide(path.get(..len)?));
        Self::parse(&std::fs::read_to_string(library.with_file_name("gho_dialog.txt")).ok()?)
    }
}

#[derive(Default, Debug, PartialEq, Eq)]
pub struct Reply {
    pub paths: Vec<String>,
    /// The chosen file type, from 1; 0 when there are none.
    pub filter: u32,
}

impl Reply {
    /// `None`: not a whole answer (Gho went away). No paths: cancelled.
    pub fn read(text: &str) -> Option<Self> {
        let mut reply = Self::default();
        for line in text.lines() {
            match line.split_once('=') {
                Some(("path", path)) => reply.paths.push(path.to_owned()),
                Some(("filter", n)) => reply.filter = n.parse().ok()?,
                None if line == "end" => return Some(reply),
                _ => {}
            }
        }
        None
    }
}

/// What the program set, and the answer.
#[derive(Default)]
struct Notes {
    options: Option<u32>,
    filters: Vec<(String, String)>,
    filter: u32,
    folder: Option<String>,
    default_folder: Option<String>,
    name: String,
    title: String,
    ok: String,
    name_label: String,
    places: Vec<String>,
    client: String,
    /// `IFileDialogEvents` the program registered, each with a reference and Windows' cookie.
    sinks: Vec<(u32, Ptr)>,
    /// The paths picked in Gho.
    picked: Option<Vec<String>>,
}

#[repr(C)]
pub struct Dialog {
    table: *const DialogTable,
    count: AtomicU32,
    /// Windows' dialog.
    inner: Ptr,
    /// The program uses something only Windows' dialog has.
    windows: Cell<bool>,
    /// `Close` was called while Gho was showing.
    close: Cell<Option<Hr>>,
    notes: RefCell<Notes>,
}

/// A value on one line.
fn line(out: &mut String, key: &str, value: &str) {
    if !value.is_empty() {
        out.push_str(key);
        out.push('=');
        out.extend(value.chars().map(|c| if c.is_control() { ' ' } else { c }));
        out.push('\n');
    }
}

impl Notes {
    fn request(&self, owner: Ptr, options: u32) -> String {
        let mut out = String::new();
        line(&mut out, "owner", &(owner as isize).to_string());
        line(&mut out, "options", &options.to_string());
        let program = std::env::current_exe().ok();
        let program = program.as_deref().and_then(|p| p.file_name());
        line(
            &mut out,
            "program",
            &program.unwrap_or_default().to_string_lossy(),
        );
        line(&mut out, "client", &self.client);
        line(
            &mut out,
            "folder",
            self.folder.as_deref().unwrap_or_default(),
        );
        line(
            &mut out,
            "default",
            self.default_folder.as_deref().unwrap_or_default(),
        );
        line(&mut out, "name", &self.name);
        line(&mut out, "title", &self.title);
        line(&mut out, "ok", &self.ok);
        line(&mut out, "label", &self.name_label);
        for place in &self.places {
            line(&mut out, "place", place);
        }
        for (name, spec) in &self.filters {
            line(
                &mut out,
                "type",
                &format!("{}|{name}", spec.replace('|', " ")),
            );
        }
        line(&mut out, "chosen", &self.filter.to_string());
        out.push_str("end\n");
        out
    }
}

/// How asking Gho ended.
enum Asked {
    Picked(Reply),
    Cancelled(Hr),
    /// Gho did not answer: Windows' dialog takes over.
    Failed,
}

/// Disables the program's window while Gho shows, as Windows' dialog does.
struct Modal(Ptr);

impl Modal {
    fn new(owner: Ptr) -> Self {
        // SAFETY: plain calls on the window the program passed.
        unsafe {
            if owner.is_null() || IsWindowEnabled(owner) == 0 {
                return Self(null_mut());
            }
            EnableWindow(owner, 0);
        }
        Self(owner)
    }
}

impl Drop for Modal {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: as above.
            unsafe { EnableWindow(self.0, 1) };
        }
    }
}

struct Event(Ptr);
// SAFETY: an event handle works from any thread.
unsafe impl Send for Event {}
unsafe impl Sync for Event {}
impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: the handle this struct owns.
        unsafe { CloseHandle(self.0) };
    }
}

impl Dialog {
    fn start_gho(&self, request: &str) -> Option<Child> {
        let home = Home::read()?;
        let mut command = Command::new(&home.exe);
        command
            .arg("--choose-files")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .envs(home.env);
        // Not the program's folder, which Gho would keep in use.
        if let Some(dir) = home.exe.parent() {
            command.current_dir(dir);
        }
        let mut child = command.spawn().ok()?;
        // SAFETY: plain call; the program has the foreground and hands it on.
        unsafe { AllowSetForegroundWindow(child.id()) };
        if child.stdin.as_mut()?.write_all(request.as_bytes()).is_err() {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        Some(child)
    }

    /// Shows Gho and waits for its answer. The program keeps drawing: its messages are handled here.
    fn ask(&self, owner: Ptr, request: &str) -> Asked {
        let modal = Modal::new(owner);
        // SAFETY: an unnamed manual-reset event.
        let done = unsafe { CreateEventW(null_mut(), 1, 0, null()) };
        if done.is_null() {
            return Asked::Failed;
        }
        let done = std::sync::Arc::new(Event(done));
        let Some(mut child) = self.start_gho(request) else {
            return Asked::Failed;
        };
        let Some(mut out) = child.stdout.take() else {
            return Asked::Failed;
        };
        let signal = std::sync::Arc::clone(&done);
        let reader = std::thread::Builder::new().spawn(move || {
            // Gho leaves its end open until it is told to close: read up to the last line.
            let mut all = Vec::new();
            let mut part = [0u8; 4096];
            while !all.ends_with(b"end\n") {
                match out.read(&mut part) {
                    Ok(n) if n > 0 => all.extend_from_slice(&part[..n]),
                    _ => break,
                }
            }
            // SAFETY: the event lives as long as `signal`.
            unsafe { SetEvent(signal.0) };
            String::from_utf8(all).ok().as_deref().and_then(Reply::read)
        });
        let Ok(reader) = reader else {
            let _ = child.kill();
            return Asked::Failed;
        };
        let stopped = self.pump(done.0);
        if let Some(code) = stopped {
            let _ = child.kill();
            let _ = child.wait();
            return Asked::Cancelled(code);
        }
        let reply = reader.join().ok().flatten();
        // The program's window first, so it is there to take over when Gho's goes; then Gho, which
        // waits for its input to end.
        drop(modal);
        drop(child.stdin.take());
        match reply {
            Some(reply) if reply.paths.is_empty() => Asked::Cancelled(CANCELLED),
            Some(reply) => Asked::Picked(reply),
            None => {
                let _ = child.kill();
                let _ = child.wait();
                Asked::Failed
            }
        }
    }

    /// Handles the program's messages until `done` is set. `Some`: the dialog has to go now.
    fn pump(&self, done: Ptr) -> Option<Hr> {
        const INFINITE: u32 = u32::MAX;
        const QS_ALLINPUT: u32 = 0x04FF;
        const MWMO_INPUTAVAILABLE: u32 = 4;
        const WM_QUIT: u32 = 0x12;
        loop {
            // SAFETY: one live event handle.
            let woke = unsafe {
                MsgWaitForMultipleObjectsEx(
                    1,
                    &raw const done,
                    INFINITE,
                    QS_ALLINPUT,
                    MWMO_INPUTAVAILABLE,
                )
            };
            if woke != 1 {
                return None;
            }
            // SAFETY: a message for this thread, handled as every message loop does.
            unsafe {
                let mut msg: Msg = std::mem::zeroed();
                while PeekMessageW(&raw mut msg, null_mut(), 0, 0, 1) != 0 {
                    if msg.message == WM_QUIT {
                        // For the program's own loop.
                        PostQuitMessage(msg.wparam as i32);
                        return Some(CANCELLED);
                    }
                    TranslateMessage(&raw const msg);
                    DispatchMessageW(&raw const msg);
                    if let Some(code) = self.close.take() {
                        return Some(code);
                    }
                }
            }
        }
    }

    /// `IFileDialogEvents::OnFileOk` for everyone listening; false: a listener refused the choice.
    fn announce(&self, me: Ptr) -> bool {
        let sinks: Vec<Ptr> = self.notes.borrow().sinks.iter().map(|s| s.1).collect();
        sinks.into_iter().all(|sink| {
            // SAFETY: a live IFileDialogEvents, kept for the length of the call.
            unsafe {
                add_ref(sink);
                let ok: unsafe extern "system" fn(Ptr, Ptr) -> Hr = method(sink, 3);
                let answer = ok(sink, me);
                release(sink);
                answer != S_FALSE
            }
        })
    }

    fn show(&self, me: Ptr, owner: Ptr) -> Hr {
        // SAFETY: Windows' dialog, alive as long as this one.
        let windows = || unsafe {
            method::<unsafe extern "system" fn(Ptr, Ptr) -> Hr>(self.inner, 3)(self.inner, owner)
        };
        self.notes.borrow_mut().picked = None;
        self.close.set(None);
        while !self.windows.get() {
            let options = self.options();
            let request = self.notes.borrow().request(owner, options);
            match self.ask(owner, &request) {
                Asked::Failed => break,
                Asked::Cancelled(code) => return code,
                Asked::Picked(reply) => {
                    {
                        let mut notes = self.notes.borrow_mut();
                        if reply.filter > 0 {
                            notes.filter = reply.filter;
                        }
                        notes.folder = reply.paths.first().and_then(|p| parent(p));
                        notes.picked = Some(reply.paths);
                    }
                    if self.announce(me) {
                        return S_OK;
                    }
                    // The program did not take the file (and said why): choose again.
                    self.notes.borrow_mut().picked = None;
                }
            }
        }
        windows()
    }

    fn options(&self) -> u32 {
        if let Some(options) = self.notes.borrow().options {
            return options;
        }
        let mut options = 0;
        // SAFETY: Windows' dialog; IFileDialog::GetOptions is slot 10.
        unsafe {
            let get: unsafe extern "system" fn(Ptr, *mut u32) -> Hr = method(self.inner, 10);
            get(self.inner, &raw mut options);
        }
        options
    }

    fn picked(&self) -> Option<Vec<String>> {
        self.notes.borrow().picked.clone()
    }
}

/// The folder a picked file is in.
fn parent(path: &str) -> Option<String> {
    let parent = std::path::Path::new(path).parent()?;
    Some(parent.to_str()?.to_owned())
}

unsafe fn item_array(paths: &[String], out: *mut Ptr) -> Hr {
    if out.is_null() {
        return E_POINTER;
    }
    let mut lists: Vec<Ptr> = Vec::with_capacity(paths.len());
    let mut result = S_OK;
    // SAFETY: each list Windows makes is freed once, after the array has copied it.
    unsafe {
        *out = null_mut();
        for path in paths {
            let mut list = null_mut();
            result = SHParseDisplayName(
                wide(path).as_ptr(),
                null_mut(),
                &raw mut list,
                0,
                null_mut(),
            );
            if result < 0 {
                break;
            }
            lists.push(list);
        }
        if result >= 0 {
            result = SHCreateShellItemArrayFromIDLists(lists.len() as u32, lists.as_ptr(), out);
        }
        for list in lists {
            CoTaskMemFree(list);
        }
    }
    result
}

// ───────────────────────── IFileOpenDialog ─────────────────────────

/// Methods passed on to Windows' dialog as they are, with `$note` run on `(dialog, arguments)`.
macro_rules! forward {
    ($($name:ident = $slot:literal ($($arg:ident: $ty:ty),*) $note:expr;)*) => {
        $(unsafe extern "system" fn $name(this: Ptr $(, $arg: $ty)*) -> Hr {
            let note: fn(&Dialog $(, $ty)*) -> Option<Hr> = $note;
            // SAFETY: COM calls this with the object it got from `create`; slot and types are
            // IFileOpenDialog's.
            unsafe {
                let me = &*this.cast::<Dialog>();
                if let Some(done) = note(me $(, $arg)*) {
                    return done;
                }
                method::<unsafe extern "system" fn(Ptr $(, $ty)*) -> Hr>(me.inner, $slot)(me.inner $(, $arg)*)
            }
        })*
    };
}

forward! {
    set_file_types = 4 (n: u32, specs: *const FilterSpec) |me, n, specs| {
        // SAFETY: the program passes `n` filters.
        let filters = if specs.is_null() { Vec::new() } else {
            unsafe { std::slice::from_raw_parts(specs, n as usize) }
                .iter()
                .map(|f| unsafe { (text(f.name), text(f.spec)) })
                .collect()
        };
        me.notes.borrow_mut().filters = filters;
        None
    };
    set_file_type_index = 5 (n: u32) |me, n| { me.notes.borrow_mut().filter = n; None };
    get_file_type_index = 6 (out: *mut u32) |me, out| {
        me.picked()?;
        if out.is_null() { return Some(E_POINTER); }
        // SAFETY: the program's pointer.
        unsafe { *out = me.notes.borrow().filter };
        Some(S_OK)
    };
    set_options = 9 (options: u32) |me, options| { me.notes.borrow_mut().options = Some(options); None };
    get_options = 10 (out: *mut u32) |_, _| None;
    set_default_folder = 11 (item: Ptr) |me, item| {
        // SAFETY: a shell item from the program.
        me.notes.borrow_mut().default_folder = unsafe { item_name(item, SIGDN_FILESYSPATH) };
        None
    };
    set_folder = 12 (item: Ptr) |me, item| {
        // SAFETY: as above.
        me.notes.borrow_mut().folder = unsafe { item_name(item, SIGDN_FILESYSPATH) };
        None
    };
    get_folder = 13 (out: *mut Ptr) |me, out| {
        let folder = me.picked().and_then(|_| me.notes.borrow().folder.clone())?;
        if out.is_null() { return Some(E_POINTER); }
        // SAFETY: the program's pointer.
        Some(unsafe { shell_item(&folder, out) })
    };
    get_current_selection = 14 (out: *mut Ptr) |me, out| first_result(me, out);
    set_file_name = 15 (name: Wide) |me, name| {
        // SAFETY: the program's string.
        me.notes.borrow_mut().name = unsafe { text(name) };
        None
    };
    get_file_name = 16 (out: *mut *mut u16) |me, out| {
        let picked = me.picked()?;
        let name = std::path::Path::new(picked.first()?).file_name()?.to_str()?.to_owned();
        // SAFETY: the program's pointer, checked there.
        Some(unsafe { give_text(&name, out) })
    };
    set_title = 17 (title: Wide) |me, title| {
        // SAFETY: the program's string.
        me.notes.borrow_mut().title = unsafe { text(title) };
        None
    };
    set_ok_label = 18 (label: Wide) |me, label| {
        // SAFETY: as above.
        me.notes.borrow_mut().ok = unsafe { text(label) };
        None
    };
    set_name_label = 19 (label: Wide) |me, label| {
        // SAFETY: as above.
        me.notes.borrow_mut().name_label = unsafe { text(label) };
        None
    };
    get_result = 20 (out: *mut Ptr) |me, out| first_result(me, out);
    add_place = 21 (item: Ptr, at: u32) |me, item, _| {
        // SAFETY: a shell item from the program.
        me.notes.borrow_mut().places.extend(unsafe { item_name(item, SIGDN_FILESYSPATH) });
        None
    };
    set_default_extension = 22 (ext: Wide) |_, _| None;
    close = 23 (code: Hr) |me, code| { me.close.set(Some(code)); None };
    set_client_guid = 24 (guid: *const Guid) |me, guid| {
        if !guid.is_null() {
            // SAFETY: the program's GUID.
            let Guid(a, b, c, d) = unsafe { *guid };
            me.notes.borrow_mut().client = format!("{a:08x}{b:04x}{c:04x}{:016x}", u64::from_be_bytes(d));
        }
        None
    };
    clear_client_data = 25 () |_| None;
    // The program decides item by item what shows: only Windows' dialog can ask it.
    set_filter = 26 (filter: Ptr) |me, filter| {
        if !filter.is_null() { me.windows.set(true); }
        None
    };
    get_results = 27 (out: *mut Ptr) |me, out| {
        let picked = me.picked()?;
        // SAFETY: the program's pointer, checked there.
        Some(unsafe { item_array(&picked, out) })
    };
    get_selected_items = 28 (out: *mut Ptr) |me, out| {
        let picked = me.picked()?;
        // SAFETY: as above.
        Some(unsafe { item_array(&picked, out) })
    };
}

fn first_result(me: &Dialog, out: *mut Ptr) -> Option<Hr> {
    let picked = me.picked()?;
    if out.is_null() {
        return Some(E_POINTER);
    }
    // SAFETY: the program's pointer.
    Some(unsafe { shell_item(picked.first()?, out) })
}

unsafe extern "system" fn advise(this: Ptr, sink: Ptr, cookie: *mut u32) -> Hr {
    // SAFETY: as in `forward`; the sink gets a reference that `unadvise` or `release` gives back.
    unsafe {
        let me = &*this.cast::<Dialog>();
        let inner: unsafe extern "system" fn(Ptr, Ptr, *mut u32) -> Hr = method(me.inner, 7);
        let result = inner(me.inner, sink, cookie);
        if result >= 0 && !sink.is_null() && !cookie.is_null() {
            add_ref(sink);
            me.notes.borrow_mut().sinks.push((*cookie, sink));
        }
        result
    }
}

unsafe extern "system" fn unadvise(this: Ptr, cookie: u32) -> Hr {
    // SAFETY: as in `forward`.
    unsafe {
        let me = &*this.cast::<Dialog>();
        let gone = {
            let mut notes = me.notes.borrow_mut();
            let at = notes.sinks.iter().position(|s| s.0 == cookie);
            at.map(|at| notes.sinks.remove(at).1)
        };
        release(gone.unwrap_or(null_mut()));
        method::<unsafe extern "system" fn(Ptr, u32) -> Hr>(me.inner, 8)(me.inner, cookie)
    }
}

unsafe extern "system" fn show(this: Ptr, owner: Ptr) -> Hr {
    // SAFETY: as in `forward`. The dialog stays alive while it shows, whatever the program's
    // messages do to it meanwhile.
    unsafe {
        dialog_add_ref(this);
        let result = (*this.cast::<Dialog>()).show(this, owner);
        dialog_release(this);
        result
    }
}

unsafe extern "system" fn dialog_query(this: Ptr, iid: *const Guid, out: *mut Ptr) -> Hr {
    if iid.is_null() || out.is_null() {
        return E_POINTER;
    }
    // SAFETY: as in `forward`; both pointers were checked.
    unsafe {
        *out = null_mut();
        if [
            IID_UNKNOWN,
            IID_MODAL_WINDOW,
            IID_FILE_DIALOG,
            IID_OPEN_DIALOG,
        ]
        .contains(&*iid)
        {
            dialog_add_ref(this);
            *out = this;
            return S_OK;
        }
        if PLUMBING.contains(&*iid) {
            return E_NOINTERFACE;
        }
        // Controls of the program's own, its site, its window: all of it Windows' dialog from here.
        let me = &*this.cast::<Dialog>();
        let query: unsafe extern "system" fn(Ptr, *const Guid, *mut Ptr) -> Hr =
            method(me.inner, 0);
        let result = query(me.inner, iid, out);
        if result >= 0 {
            me.windows.set(true);
        }
        result
    }
}

unsafe extern "system" fn dialog_add_ref(this: Ptr) -> u32 {
    // SAFETY: as in `forward`.
    unsafe {
        (*this.cast::<Dialog>())
            .count
            .fetch_add(1, Ordering::Relaxed)
            + 1
    }
}

unsafe extern "system" fn dialog_release(this: Ptr) -> u32 {
    // SAFETY: as in `forward`; the last reference frees what `create` made.
    unsafe {
        let left = (*this.cast::<Dialog>())
            .count
            .fetch_sub(1, Ordering::AcqRel)
            - 1;
        if left == 0 {
            let me = Box::from_raw(this.cast::<Dialog>());
            for (_, sink) in me.notes.borrow_mut().sinks.drain(..) {
                release(sink);
            }
            release(me.inner);
        }
        left
    }
}

#[repr(C)]
struct DialogTable {
    query: unsafe extern "system" fn(Ptr, *const Guid, *mut Ptr) -> Hr,
    add_ref: unsafe extern "system" fn(Ptr) -> u32,
    release: unsafe extern "system" fn(Ptr) -> u32,
    show: unsafe extern "system" fn(Ptr, Ptr) -> Hr,
    set_file_types: unsafe extern "system" fn(Ptr, u32, *const FilterSpec) -> Hr,
    set_file_type_index: unsafe extern "system" fn(Ptr, u32) -> Hr,
    get_file_type_index: unsafe extern "system" fn(Ptr, *mut u32) -> Hr,
    advise: unsafe extern "system" fn(Ptr, Ptr, *mut u32) -> Hr,
    unadvise: unsafe extern "system" fn(Ptr, u32) -> Hr,
    set_options: unsafe extern "system" fn(Ptr, u32) -> Hr,
    get_options: unsafe extern "system" fn(Ptr, *mut u32) -> Hr,
    set_default_folder: unsafe extern "system" fn(Ptr, Ptr) -> Hr,
    set_folder: unsafe extern "system" fn(Ptr, Ptr) -> Hr,
    get_folder: unsafe extern "system" fn(Ptr, *mut Ptr) -> Hr,
    get_current_selection: unsafe extern "system" fn(Ptr, *mut Ptr) -> Hr,
    set_file_name: unsafe extern "system" fn(Ptr, Wide) -> Hr,
    get_file_name: unsafe extern "system" fn(Ptr, *mut *mut u16) -> Hr,
    set_title: unsafe extern "system" fn(Ptr, Wide) -> Hr,
    set_ok_label: unsafe extern "system" fn(Ptr, Wide) -> Hr,
    set_name_label: unsafe extern "system" fn(Ptr, Wide) -> Hr,
    get_result: unsafe extern "system" fn(Ptr, *mut Ptr) -> Hr,
    add_place: unsafe extern "system" fn(Ptr, Ptr, u32) -> Hr,
    set_default_extension: unsafe extern "system" fn(Ptr, Wide) -> Hr,
    close: unsafe extern "system" fn(Ptr, Hr) -> Hr,
    set_client_guid: unsafe extern "system" fn(Ptr, *const Guid) -> Hr,
    clear_client_data: unsafe extern "system" fn(Ptr) -> Hr,
    set_filter: unsafe extern "system" fn(Ptr, Ptr) -> Hr,
    get_results: unsafe extern "system" fn(Ptr, *mut Ptr) -> Hr,
    get_selected_items: unsafe extern "system" fn(Ptr, *mut Ptr) -> Hr,
}

static DIALOG: DialogTable = DialogTable {
    query: dialog_query,
    add_ref: dialog_add_ref,
    release: dialog_release,
    show,
    set_file_types,
    set_file_type_index,
    get_file_type_index,
    advise,
    unadvise,
    set_options,
    get_options,
    set_default_folder,
    set_folder,
    get_folder,
    get_current_selection,
    set_file_name,
    get_file_name,
    set_title,
    set_ok_label,
    set_name_label,
    get_result,
    add_place,
    set_default_extension,
    close,
    set_client_guid,
    clear_client_data,
    set_filter,
    get_results,
    get_selected_items,
};

// ───────────────────────── The class ─────────────────────────

/// `IClassFactory::CreateInstance`. COM never frees the factory: it is a static.
unsafe extern "system" fn create(_: Ptr, outer: Ptr, iid: *const Guid, out: *mut Ptr) -> Hr {
    if iid.is_null() || out.is_null() {
        return E_POINTER;
    }
    // SAFETY: the pointers were checked; Windows' factory is used and given back.
    unsafe {
        *out = null_mut();
        let mut factory = null_mut();
        let result = windows_factory(&IID_CLASS_FACTORY, &raw mut factory);
        if result < 0 {
            return result;
        }
        let make: unsafe extern "system" fn(Ptr, Ptr, *const Guid, *mut Ptr) -> Hr =
            method(factory, 3);
        if !outer.is_null() {
            // Part of a bigger object: Windows' dialog as it is.
            let result = make(factory, outer, iid, out);
            release(factory);
            return result;
        }
        let mut inner = null_mut();
        let result = make(factory, null_mut(), &IID_OPEN_DIALOG, &raw mut inner);
        release(factory);
        if result < 0 {
            return result;
        }
        let dialog = Box::into_raw(Box::new(Dialog {
            table: &raw const DIALOG,
            count: AtomicU32::new(1),
            inner,
            windows: Cell::new(false),
            close: Cell::new(None),
            notes: RefCell::default(),
        }))
        .cast();
        let result = dialog_query(dialog, iid, out);
        dialog_release(dialog);
        result
    }
}

unsafe extern "system" fn factory_query(this: Ptr, iid: *const Guid, out: *mut Ptr) -> Hr {
    if iid.is_null() || out.is_null() {
        return E_POINTER;
    }
    // SAFETY: both pointers were checked.
    unsafe {
        let known = [IID_UNKNOWN, IID_CLASS_FACTORY].contains(&*iid);
        *out = if known { this } else { null_mut() };
        if known { S_OK } else { E_NOINTERFACE }
    }
}

unsafe extern "system" fn factory_count(_: Ptr) -> u32 {
    1
}

unsafe extern "system" fn factory_lock(_: Ptr, _: i32) -> Hr {
    S_OK
}

#[repr(C)]
struct FactoryTable {
    query: unsafe extern "system" fn(Ptr, *const Guid, *mut Ptr) -> Hr,
    add_ref: unsafe extern "system" fn(Ptr) -> u32,
    release: unsafe extern "system" fn(Ptr) -> u32,
    create: unsafe extern "system" fn(Ptr, Ptr, *const Guid, *mut Ptr) -> Hr,
    lock: unsafe extern "system" fn(Ptr, i32) -> Hr,
}

static FACTORY: FactoryTable = FactoryTable {
    query: factory_query,
    add_ref: factory_count,
    release: factory_count,
    create,
    lock: factory_lock,
};
/// The factory object: a pointer to its table.
static OBJECTS: &FactoryTable = &FACTORY;

#[unsafe(no_mangle)]
pub unsafe extern "system" fn DllGetClassObject(
    class: *const Guid,
    iid: *const Guid,
    out: *mut Ptr,
) -> Hr {
    if class.is_null() || out.is_null() {
        return E_POINTER;
    }
    // SAFETY: the pointers were checked; the factory is a static that is only read.
    unsafe {
        *out = null_mut();
        if *class != OPEN_DIALOG {
            return CLASS_E_CLASSNOTAVAILABLE;
        }
        factory_query((&raw const OBJECTS).cast_mut().cast(), iid, out)
    }
}

/// Stays loaded: a thread may still be on its last instructions here.
#[unsafe(no_mangle)]
pub extern "system" fn DllCanUnloadNow() -> Hr {
    S_FALSE
}
