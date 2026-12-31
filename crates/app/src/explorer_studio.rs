//! On-demand file tools. Nothing is polled while a dialog is closed.
use super::Explorer;
use crate::a11y::A11yExt as _;
use crate::assets::Icon;
use crate::{
    settings::SettingsStore,
    text_input::{InputEvent, TextInput},
    theme::{self, UiFont as _},
};
use arke_core::Entry;
use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, FocusHandle, Focusable, SharedString, Window,
    deferred, div, prelude::*, uniform_list,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    ops::Range,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Label {
    pub name: String,
    pub color: u32,
    id: u32,
}
const PALETTE: [u32; 8] = [
    0xf87171, 0xfb923c, 0x4ade80, 0x60a5fa, 0xb794f6, 0xfacc15, 0x2dd4bf, 0xf472b6,
];
/// What screen readers call the palette's colors.
const COLOR_NAMES: [&str; 8] = [
    "Red", "Orange", "Green", "Blue", "Purple", "Yellow", "Teal", "Pink",
];
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Labels {
    pub list: Vec<Label>,
    pub files: BTreeMap<PathBuf, Vec<u32>>,
    pub sidebar: bool,
    pub collapsed: bool,
    hide_marks: bool,
}
impl Default for Labels {
    fn default() -> Self {
        Self {
            list: [
                "Important",
                "In Progress",
                "Completed",
                "Personal",
                "Work",
                "Review",
            ]
            .into_iter()
            .enumerate()
            .map(|(i, name)| Label {
                name: name.into(),
                color: PALETTE[i],
                id: i as u32,
            })
            .collect(),
            files: BTreeMap::new(),
            sidebar: false,
            collapsed: false,
            hide_marks: false,
        }
    }
}
fn labels(cx: &App) -> Option<&Arc<Labels>> {
    Some(
        &cx.try_global::<crate::settings::GlobalSettings>()?
            .0
            .read(cx)
            .settings
            .labels,
    )
}
pub(crate) fn change_labels(cx: &mut App, f: impl FnOnce(&mut Labels)) {
    SettingsStore::global(cx).update(cx, |s, cx| {
        s.update(|st| f(Arc::make_mut(&mut st.labels)), cx)
    });
}
impl Labels {
    /// The color a new tag starts with: the first one no tag has yet.
    fn next_color(&self) -> u32 {
        PALETTE
            .into_iter()
            .find(|c| self.list.iter().all(|l| l.color != *c))
            .unwrap_or(PALETTE[self.list.len() % PALETTE.len()])
    }
    fn remap(&mut self, old: &Path, new: &Path) {
        // BTreeMap groups paths by component. Visit only this subtree.
        let moved: Vec<_> = self
            .files
            .range(old.to_owned()..)
            .take_while(|(p, _)| p.starts_with(old))
            .map(|(p, _)| p.clone())
            .collect();
        for path in moved {
            if let Some(ids) = self.files.remove(&path) {
                let key = if path == old {
                    new.to_owned()
                } else {
                    new.join(path.strip_prefix(old).unwrap())
                };
                self.files.insert(key, ids);
            }
        }
    }
    fn remove(&mut self, id: u32) {
        self.list.retain(|l| l.id != id);
        self.files.retain(|_, ids| {
            ids.retain(|i| *i != id);
            !ids.is_empty()
        });
    }
    fn toggle(&mut self, paths: &[PathBuf], id: u32) {
        let remove = paths
            .iter()
            .all(|p| self.files.get(p).is_some_and(|ids| ids.contains(&id)));
        for p in paths {
            if remove {
                if let Some(ids) = self.files.get_mut(p) {
                    ids.retain(|i| *i != id);
                    if ids.is_empty() {
                        self.files.remove(p);
                    }
                }
            } else {
                let ids = self.files.entry(p.clone()).or_default();
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
        }
    }
}
/// Items were renamed or moved (`reverse`: put back): their tags and sidebar pins go with them.
pub(super) fn follow_changes(items: &[crate::shell::PutBack], reverse: bool, cx: &mut App) {
    follow_pins(items, reverse, cx);
    let Some(book) = labels(cx).filter(|b| !b.files.is_empty()) else {
        return;
    };
    let mut moves = Vec::new();
    for i in items {
        let original = i.parent.join(&i.name);
        let (old, new) = if reverse {
            (PathBuf::from(&i.now), original.as_path())
        } else {
            (original.clone(), Path::new(&i.now))
        };
        if new.is_absolute()
            && book
                .files
                .range(old.clone()..)
                .next()
                .is_some_and(|(p, _)| p.starts_with(&old))
        {
            moves.push((old, new.to_owned()));
        }
    }
    if !moves.is_empty() {
        change_labels(cx, |book| {
            for (old, new) in moves {
                book.remap(&old, &new);
            }
        });
    }
}

/// Folders in the sidebar's favorites keep working when they, or a folder they are in, are renamed
/// or moved. Not into the Recycle Bin: put back from there, they are where the pin says.
fn follow_pins(items: &[crate::shell::PutBack], reverse: bool, cx: &mut App) {
    let Some(store) = SettingsStore::try_global(cx) else {
        return;
    };
    let in_bin = |p: &Path| {
        p.components()
            .any(|c| c.as_os_str().eq_ignore_ascii_case("$Recycle.Bin"))
    };
    let moves: Vec<(PathBuf, PathBuf)> = items
        .iter()
        .map(|i| (i.parent.join(&i.name), PathBuf::from(&i.now)))
        .filter(|(_, now)| now.is_absolute() && !in_bin(now))
        .map(|(was, now)| if reverse { (now, was) } else { (was, now) })
        .collect();
    let moved = |pin: &Path| {
        moves.iter().find_map(|(old, new)| {
            let rest = pin.strip_prefix(old).ok()?;
            Some(if rest.as_os_str().is_empty() { new.clone() } else { new.join(rest) })
        })
    };
    let settings = &store.read(cx).settings;
    let pins = settings.pinned.iter().chain(settings.favorites.iter().flatten());
    let mut looks = settings.folder_looks.clone();
    let recolored = crate::folder_look::follow(&mut looks, &moves);
    if !recolored && !pins.clone().any(|pin| moved(pin).is_some()) {
        return;
    }
    store.update(cx, |store, cx| {
        store.update(
            |st| {
                for pin in st.pinned.iter_mut().chain(st.favorites.iter_mut().flatten()) {
                    if let Some(now) = moved(pin) {
                        *pin = now;
                    }
                }
                st.folder_looks = looks;
            },
            cx,
        );
    });
}

pub(super) struct TagMarks {
    book: Arc<Labels>,
    dir: PathBuf,
}

impl TagMarks {
    pub(super) fn render(&self, entry: &Entry, grid: bool) -> Option<AnyElement> {
        let book = &self.book;
        let ids = book.files.get(&self.dir.join(&*entry.name))?;
        let marks = book
            .list
            .iter()
            .filter(|l| ids.contains(&l.id))
            .take(3)
            .map(|l| dot(l.color));
        Some(
            div()
                .flex()
                .gap(theme::s_2())
                .items_center()
                .when(grid, |d| {
                    d.absolute().right(theme::s_6()).bottom(theme::s_4())
                })
                .children(marks)
                .into_any_element(),
        )
    }
}

impl Explorer {
    /// Check once per viewport. Tags elsewhere should cost no per-item path joins.
    pub(super) fn tag_marks(&self, cx: &App) -> Option<TagMarks> {
        use std::ops::Bound::{Excluded, Unbounded};
        let book = labels(cx).filter(|b| !b.hide_marks && !b.files.is_empty())?;
        let dir = self.current_path()?;
        let (first, _) = book.files.range::<Path, _>((Excluded(dir), Unbounded)).next()?;
        first.starts_with(dir).then(|| TagMarks {
            book: Arc::clone(book),
            dir: dir.to_owned(),
        })
    }

    pub(crate) fn filter_label(&mut self, name: &str, cx: &mut Context<Self>) {
        self.reset_filter(cx);
        self.query = format!("tag:\"{name}\"");
        self.filter_input
            .update(cx, |i, cx| i.set_text(self.query.clone(), cx));
        self.on_query_changed(cx);
    }
}
pub(super) struct TagQuery {
    book: Arc<Labels>,
    dir: PathBuf,
    id: Option<u32>,
}

impl TagQuery {
    pub(super) fn large(&self) -> bool {
        self.book.files.len() > 1024
    }

    // Run on the filter worker for large libraries. Borrow the existing names
    // from the snapshot rather than allocating a string for every matching file.
    pub(super) fn select(&self, entries: &[Entry]) -> Vec<Entry> {
        use std::ops::Bound::{Excluded, Unbounded};
        let Some(id) = self.id else { return Vec::new() };
        let dir = self.dir.as_path();
        let names: HashSet<_> = self.book.files
            .range::<Path, _>((Excluded(dir), Unbounded))
            .take_while(|(path, _)| path.starts_with(dir))
            .filter(|(path, ids)| path.parent() == Some(dir) && ids.contains(&id))
            .filter_map(|(path, _)| path.file_name().and_then(|s| s.to_str()))
            .collect();
        entries.iter().filter(|e| names.contains(&*e.name)).cloned().collect()
    }
}

pub(super) fn tag_query<'a>(
    q: &'a str,
    dir: Option<&Path>,
    cx: &App,
) -> Option<(TagQuery, &'a str)> {
    let q = q.trim().strip_prefix("tag:")?.trim();
    let (name, rest) = if let Some(q) = q.strip_prefix('"') {
        q.split_once('"').unwrap_or((q, ""))
    } else {
        (q, "")
    };
    let book = labels(cx)?;
    let id = book.list.iter().find(|l| l.name.eq_ignore_ascii_case(name)).map(|l| l.id);
    Some((TagQuery { book: Arc::clone(book), dir: dir?.to_owned(), id }, rest.trim()))
}

struct Rename {
    dir: PathBuf,
    entries: Arc<Vec<Entry>>,
    selected: Arc<Vec<usize>>,
    collision_index: Arc<CollisionIndex>,
    file: bool,
    case: usize,
    preview: Option<Plan>,
    task: Option<gpui::Task<()>>,
    pending: bool,
}
/// Shared by all edits to the same dialog. A filtered view can omit real
/// siblings, so validate against the original directory as well as tree rows.
struct CollisionIndex {
    directory: Arc<Vec<Entry>>,
    names: std::sync::OnceLock<HashSet<String>>,
}

impl CollisionIndex {
    fn new(directory: Arc<Vec<Entry>>) -> Self {
        Self { directory, names: std::sync::OnceLock::new() }
    }

    fn names(&self, view: &[Entry]) -> &HashSet<String> {
        self.names.get_or_init(|| {
            let mut names: HashSet<_> = self.directory.iter().map(|e| e.name.to_lowercase()).collect();
            if !std::ptr::eq(view, self.directory.as_slice()) {
                names.extend(view.iter().filter(|e| arke_core::tree::parent(&e.name).is_some())
                    .map(|e| e.name.to_lowercase()));
            }
            names
        })
    }
}

struct Plan {
    rows: Vec<(String, bool)>,
    error: Option<String>,
    changed: usize,
}
fn plan(
    index: &CollisionIndex,
    entries: &[Entry],
    selected: &[usize],
    file: bool,
    inputs: &[String],
    case: usize,
    shell: &dyn crate::shell::Shell,
) -> Plan {
    let mut result = Plan {
        rows: Vec::with_capacity(selected.len()),
        error: None,
        changed: 0,
    };
    let [pattern, first, digits, find, replace, prefix, suffix] = inputs else {
        unreachable!()
    };
    let (Ok(start), Ok(width)) = (first.parse::<u32>(), digits.parse::<usize>()) else {
        result.error = Some("Use numbers for Start and Digits.".into());
        return result;
    };
    if width > 10 || pattern.is_empty() || inputs.iter().any(|s| s.len() > 512) {
        result.error = Some("Enter a name pattern and use 0–10 digits.".into());
        return result;
    }
    let plain = !pattern.contains('{');
    let pattern = if plain && file {
        Path::new(pattern)
            .file_stem()
            .and_then(|x| x.to_str())
            .unwrap_or(pattern)
    } else {
        pattern.as_str()
    };
    let taken = index.names(entries);
    let mut proposed = HashSet::with_capacity(selected.len());
    for (offset, &ix) in selected.iter().enumerate() {
        let e = &entries[ix];
        let old = arke_core::tree::leaf(&e.name);
        let split = arke_core::path::rename_selection(old, e.is_dir_like()).end;
        let (stem, ext) = old.split_at(split);
        let num = format!("{:0width$}", u64::from(start) + offset as u64);
        let mut name = if plain {
            format!("{pattern} ({num})")
        } else {
            let mut p = pattern.replace("{n}", &num);
            for (token, time) in [("{date}", e.modified), ("{created}", e.created)] {
                if p.contains(token) {
                    if let Some([y, m, d, ..]) = time.and_then(|v| shell.local_parts(v)) {
                        p = p.replace(token, &format!("{y:04}-{m:02}-{d:02}"));
                    } else {
                        result.error = Some(format!("Missing date for {old}"));
                    }
                }
            }
            p.replace("{name}", stem)
        };
        if !find.is_empty() {
            if replace.len() > find.len()
                && name.len() + name.matches(find).count() * (replace.len() - find.len()) > 1020
            {
                result.error = Some(format!("Replacement too long for {old}"));
                return result;
            }
            name = name.replace(find, replace);
        }
        let name = format!("{prefix}{name}{suffix}");
        let mut new = match case {
            1 => name.to_lowercase(),
            2 => name.to_uppercase(),
            _ => name,
        };
        new.push_str(ext);
        if new.encode_utf16().take(256).count() > 255 {
            result.error = Some(format!("Name too long for {old}"));
            return result;
        }
        let key = arke_core::tree::join(arke_core::tree::parent(&e.name), &new).to_lowercase();
        let invalid = arke_core::path::validate_file_name(&new).is_err()
            || (taken.contains(&key) && key != e.name.to_lowercase())
            || !proposed.insert(key);
        if invalid && result.error.is_none() {
            result.error = Some(format!("Invalid or conflicting name · {new}"));
        }
        if old != new {
            result.changed += 1
        }
        result.rows.push((new, invalid));
    }
    result
}

enum Kind {
    Rename(Rename),
    Tags {
        paths: Vec<PathBuf>,
        editing: Option<u32>,
        color: u32,
        deleting: bool,
    },
}
pub(super) struct Panel {
    kind: Kind,
    focus: FocusHandle,
    fields: Vec<Entity<TextInput>>,
}
fn dot(color: u32) -> gpui::Div {
    div()
        .flex_none()
        .size(theme::scaled_px(10.))
        .rounded(theme::R_FULL)
        .bg(gpui::rgb(color))
}
fn row() -> gpui::Div {
    div().flex().items_center().gap(theme::s_8()).min_w_0()
}
fn button(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    active: bool,
) -> gpui::Stateful<gpui::Div> {
    let label = label.into();
    row()
        .id(id)
        .a11y_button(label.clone())
        .child(label)
        .rounded(theme::r_8())
        .px(theme::s_8())
        .h(theme::h_ctl_sm())
        .cursor_pointer()
        .when_else(
            active,
            |d| theme::solid_button(d, theme::signal()),
            theme::soft_button,
        )
}
fn field(p: &Panel, i: usize) -> gpui::Div {
    row()
        .flex_1()
        .bg(theme::wash())
        .rounded(theme::r_8())
        .px(theme::s_8())
        .h(theme::h_ctl_sm())
        .child(p.fields[i].clone())
}

impl Explorer {
    fn show_panel(
        &mut self,
        kind: Kind,
        fields: &[(&'static str, &str)],
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let fields: Vec<_> = fields
            .iter()
            .map(|&(hint, value)| {
                let input = cx.new(|cx| {
                    let mut i = TextInput::new(hint, cx);
                    i.set_text(value.to_owned(), cx);
                    i.select_all_text(cx);
                    i
                });
                cx.subscribe_in(&input, w, |this, _, ev: &InputEvent, w, cx| match ev {
                    InputEvent::Cancel => this.cancel_panel(w, cx),
                    InputEvent::Changed => this.update_plan(w, cx),
                    InputEvent::Confirm => this.submit_panel(w, cx),
                })
                .detach();
                input
            })
            .collect();
        let focus = cx.focus_handle();
        w.focus(
            &fields
                .first()
                .map_or_else(|| focus.clone(), |f| f.read(cx).focus_handle(cx)),
            cx,
        );
        self.studio = Some(Box::new(Panel {
            kind,
            focus,
            fields,
        }));
        self.update_plan(w, cx);
    }
    fn dismiss_panel(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.studio = None;
        w.focus(&self.list_focus, cx);
        cx.notify();
    }
    /// Escape: leaves the tag being changed first, then the dialog.
    fn cancel_panel(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(Panel {
            kind: Kind::Tags {
                editing: Some(_), ..
            },
            ..
        }) = self.studio.as_deref()
        {
            self.stop_tag_edit(cx);
        } else {
            self.dismiss_panel(w, cx);
        }
    }
    /// Back to the empty "New tag" field.
    fn stop_tag_edit(&mut self, cx: &mut Context<Self>) {
        let next = labels(cx).map_or(PALETTE[0], |b| b.next_color());
        if let Some(Panel {
            kind:
                Kind::Tags {
                    editing,
                    color,
                    deleting,
                    ..
                },
            fields,
            ..
        }) = self.studio.as_deref_mut()
        {
            *editing = None;
            *color = next;
            *deleting = false;
            fields[0].update(cx, |f, cx| f.set_text("", cx));
        }
        cx.notify();
    }
    pub(super) fn open_tags(
        &mut self,
        paths: Vec<PathBuf>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let color = labels(cx).map_or(PALETTE[0], |b| b.next_color());
        self.show_panel(
            Kind::Tags {
                paths,
                editing: None,
                color,
                deleting: false,
            },
            &[("New tag", "")],
            w,
            cx,
        );
    }
    pub(super) fn open_smart_rename(&mut self, name: &str, w: &mut Window, cx: &mut Context<Self>) {
        let (Some(entries), Some(model)) = (self.view(), &self.model) else {
            return;
        };
        let selected: Vec<_> = entries
            .iter()
            .enumerate()
            .filter(|(_, e)| self.selection.contains(&e.name))
            .map(|(i, _)| i)
            .collect();
        let file = selected
            .iter()
            .any(|&i| &*entries[i].name == name && !entries[i].is_dir_like());
        let kind = Kind::Rename(Rename {
            dir: model.path.clone(),
            collision_index: Arc::new(CollisionIndex::new(Arc::clone(&model.entries))),
            entries,
            selected: Arc::new(selected),
            file,
            case: 0,
            preview: None,
            task: None,
            pending: false,
        });
        self.show_panel(
            kind,
            &[
                ("Pattern", "{name} ({n})"),
                ("Start", "1"),
                ("Digits", "1"),
                ("Find", ""),
                ("Replace with", ""),
                ("Prefix", ""),
                ("Suffix", ""),
            ],
            w,
            cx,
        );
    }
    fn update_plan(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        let Some(p) = self.studio.as_deref_mut() else {
            return;
        };
        let Kind::Rename(r) = &mut p.kind else { return };
        let inputs: Vec<_> = p
            .fields
            .iter()
            .map(|f| f.read(cx).text().to_owned())
            .collect();
        let shell = self.services.shell.clone();
        let (entries, selected, file, case) =
            (r.entries.clone(), r.selected.clone(), r.file, r.case);
        let index = Arc::clone(&r.collision_index);
        let large = selected.len() > 128 || (index.names.get().is_none()
            && entries.len().max(index.directory.len()) > 1024);
        let compute = move || plan(&index, &entries, &selected, file, &inputs, case, &*shell);
        r.task = None;
        r.pending = false;
        if !large {
            r.preview = Some(compute());
            return;
        }
        r.preview = None;
        r.task = Some(cx.spawn_in(w, async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(65))
                .await;
            let preview = cx
                .background_executor()
                .spawn(async move { compute() })
                .await;
            let _ = this.update_in(cx, |this, w, cx| {
                if let Some(Panel {
                    kind: Kind::Rename(r),
                    ..
                }) = this.studio.as_deref_mut()
                {
                    r.preview = Some(preview);
                    if r.pending && this.commit_plan(cx) {
                        w.focus(&this.list_focus, cx);
                    }
                    cx.notify();
                }
            });
        }));
    }
    fn commit_plan(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(Panel {
            kind: Kind::Rename(r),
            ..
        }) = self.studio.as_deref_mut()
        else {
            return false;
        };
        let Some(plan) = r.preview.as_ref() else {
            r.pending = true;
            return false;
        };
        if plan.error.is_some() || plan.changed == 0 {
            return false;
        }
        let dir = r.dir.clone();
        let items = r
            .selected
            .iter()
            .zip(&plan.rows)
            .filter_map(|(&i, (name, _))| {
                let old = &r.entries[i].name;
                (name != arke_core::tree::leaf(old)).then(|| (dir.join(&**old), name.clone()))
            })
            .collect();
        self.studio = None;
        self.apply_smart_rename(&dir, items, cx);
        true
    }
    fn submit_panel(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.studio.as_deref_mut() else {
            return;
        };
        match &mut p.kind {
            Kind::Rename(_) => {
                if self.commit_plan(cx) {
                    w.focus(&self.list_focus, cx);
                    cx.notify();
                }
            }
            Kind::Tags {
                editing,
                color,
                paths,
                ..
            } => {
                let name = p.fields[0].read(cx).text().trim().to_owned();
                // Nothing being typed: Enter is done with the dialog.
                if name.is_empty() && editing.is_none() {
                    self.dismiss_panel(w, cx);
                    return;
                }
                if !valid_label(&name, *editing, cx) {
                    return;
                }
                change_labels(cx, |book| {
                    if let Some(id) = *editing {
                        if let Some(l) = book.list.iter_mut().find(|l| l.id == id) {
                            l.name = name;
                            l.color = *color;
                        }
                    } else {
                        let Some(id) = book
                            .list
                            .iter()
                            .map(|l| l.id)
                            .max()
                            .unwrap_or(0)
                            .checked_add(1)
                        else {
                            return;
                        };
                        book.list.push(Label {
                            id,
                            name,
                            color: *color,
                        });
                        book.toggle(paths, id);
                    }
                });
                self.stop_tag_edit(cx);
                self.refresh_tag_query(cx);
            }
        }
    }
    pub(super) fn refresh_tag_query(&mut self, cx: &mut Context<Self>) {
        if self.query.trim().starts_with("tag:") {
            self.filtered = None;
            self.filter_inflight = None;
            self.filter_task = None;
            self.on_query_changed(cx);
        }
        cx.notify();
    }
    pub(super) fn render_studio(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.studio.as_deref()?;
        let (title, width, body) = match &p.kind {
            Kind::Tags {
                paths,
                editing,
                color,
                deleting,
            } => (
                "Tags",
                340.,
                tags_view(p, paths, *editing, *color, *deleting, cx),
            ),
            Kind::Rename(r) => ("Smart rename", 640., rename_view(p, r, cx)),
        };
        // What the tags are for, under the title.
        let subject = match &p.kind {
            Kind::Tags { paths, .. } => Some(match &paths[..] {
                [] => "Click a tag to show only its files".to_owned(),
                [one] => one
                    .file_name()
                    .unwrap_or(one.as_os_str())
                    .to_string_lossy()
                    .into_owned(),
                more => format!("{} items", more.len()),
            }),
            Kind::Rename(_) => None,
        };
        let fields = p.fields.clone();
        let dialog = div()
            .id("studio-dialog")
            .a11y(gpui::Role::Dialog, title)
            .track_focus(&p.focus)
            .w(theme::scaled_px(width))
            .max_w_full()
            .max_h_full()
            .overflow_y_scroll()
            .p(theme::s_16())
            .flex()
            .flex_col()
            .gap(theme::s_12())
            .rounded(theme::r_12())
            .bg(theme::overlay())
            .shadow(theme::elev_3())
            .ui_font()
            .text_color(theme::text())
            .text_size(theme::fs_12())
            .on_click(cx.listener(|this, _: &ClickEvent, w, cx| {
                cx.stop_propagation();
                // The tags card has one field: it stays ready for typing after any click.
                if let Some(Panel {
                    kind: Kind::Tags { .. },
                    fields,
                    ..
                }) = this.studio.as_deref()
                {
                    w.focus(&fields[0].read(cx).focus_handle(cx), cx);
                }
            }))
            .on_key_down(cx.listener(move |this, e: &gpui::KeyDownEvent, w, cx| {
                match e.keystroke.key.as_str() {
                    "escape" => this.cancel_panel(w, cx),
                    "tab" if !fields.is_empty() => {
                        let at = fields
                            .iter()
                            .position(|f| f.read(cx).focus_handle(cx).is_focused(w))
                            .unwrap_or(0);
                        let step = if e.keystroke.modifiers.shift {
                            fields.len() - 1
                        } else {
                            1
                        };
                        w.focus(
                            &fields[(at + step) % fields.len()].read(cx).focus_handle(cx),
                            cx,
                        );
                    }
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(
                row()
                    .justify_between()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(theme::fs_14())
                                    .font_weight(theme::FW_STRONG)
                                    .child(title),
                            )
                            .children(subject.map(|s| caption(s).truncate())),
                    )
                    .child(
                        if matches!(p.kind, Kind::Rename(_)) {
                            button("studio-close", "Cancel", false)
                        } else {
                            icon_button("studio-close", Icon::Close, "Close")
                        }
                        .on_click(cx.listener(|this, _, w, cx| this.dismiss_panel(w, cx))),
                    ),
            )
            .child(body);
        Some(
            deferred(
                div()
                    .id("studio-veil")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .bg(theme::veil())
                    .flex()
                    .items_center()
                    .justify_center()
                    .p(theme::s_12())
                    .on_click(cx.listener(|this, _: &ClickEvent, w, cx| this.dismiss_panel(w, cx)))
                    .child(dialog),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }
}
fn stack() -> gpui::Div {
    div().flex().flex_col().flex_none().gap(theme::s_8())
}
fn caption(s: impl Into<SharedString>) -> gpui::Div {
    div().text_color(theme::text_muted()).child(s.into())
}
fn rename_view(p: &Panel, r: &Rename, cx: &mut Context<Explorer>) -> AnyElement {
    let count = r.preview.as_ref().map_or(0, |v| v.rows.len());
    let list = uniform_list(
        "rename-list",
        count,
        cx.processor(|this, range: Range<usize>, _, _| {
            let Some(Panel {
                kind: Kind::Rename(r),
                ..
            }) = this.studio.as_deref()
            else {
                return Vec::new();
            };
            let Some(plan) = &r.preview else {
                return Vec::new();
            };
            range
                .filter_map(|i| {
                    let (new, bad) = plan.rows.get(i)?;
                    Some(
                        row()
                            .h(theme::h_ctl_sm())
                            .child(
                                caption(r.entries[r.selected[i]].name.to_string())
                                    .flex_1()
                                    .min_w_0()
                                    .truncate(),
                            )
                            .child(caption("→"))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .when(*bad, |d| d.text_color(theme::danger()))
                                    .child(new.clone()),
                            ),
                    )
                })
                .collect::<Vec<_>>()
        }),
    )
    .h(theme::scaled_px(164.))
    .w_full();
    let status = r.preview.as_ref().map_or_else(
        || "Updating preview…".to_owned(),
        |v| {
            v.error
                .clone()
                .unwrap_or_else(|| match v.changed {
                    0 => "No changes yet".to_owned(),
                    1 => "1 change · extensions preserved".to_owned(),
                    n => format!("{n} changes · extensions preserved"),
                })
        },
    );
    let ok = r
        .preview
        .as_ref()
        .is_some_and(|v| v.error.is_none() && v.changed > 0);
    stack()
        .child(caption(
            "Pattern   ·   {name} original    {n} number    {date} modified    {created} created",
        ))
        .child(
            row()
                .child(field(p, 0).flex_grow(2.0))
                .child(caption("Start"))
                .child(field(p, 1).max_w(theme::scaled_px(68.)))
                .child(caption("Digits"))
                .child(field(p, 2).max_w(theme::scaled_px(48.))),
        )
        .child(row().child(field(p, 3)).child(field(p, 4)))
        .child(row().child(field(p, 5)).child(field(p, 6)))
        .child(
            row().children(
                ["Keep case", "lowercase", "UPPERCASE"]
                    .into_iter()
                    .enumerate()
                    .map(|(i, title)| {
                        button(("case", i), title, r.case == i).on_click(cx.listener(
                            move |this, _, w, cx| {
                                if let Some(Panel {
                                    kind: Kind::Rename(r),
                                    ..
                                }) = this.studio.as_deref_mut()
                                {
                                    r.case = i;
                                    this.update_plan(w, cx);
                                }
                            },
                        ))
                    }),
            ),
        )
        .child(list)
        .child(row().child(caption(status).flex_1().truncate()).child(
            button("rename-apply", "Rename", ok).when(ok, |d| {
                d.on_click(cx.listener(|this, _, w, cx| this.submit_panel(w, cx)))
            }),
        ))
        .into_any_element()
}

fn valid_label(name: &str, editing: Option<u32>, cx: &App) -> bool {
    !name.is_empty()
        && !name.contains('"')
        && name.chars().count() <= 40
        && labels(cx).is_some_and(|b| {
            !b.list
                .iter()
                .any(|l| Some(l.id) != editing && l.name.eq_ignore_ascii_case(name))
        })
}
/// A small button showing only an icon.
fn icon_button(
    id: impl Into<gpui::ElementId>,
    icon: Icon,
    label: impl Into<SharedString>,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .a11y_button(label)
        .flex_none()
        .size(theme::s_24())
        .flex()
        .items_center()
        .justify_center()
        .rounded(theme::r_8())
        .cursor_pointer()
        .hover(|s| s.bg(theme::wash_strong()))
        .active(|s| s.opacity(0.8))
        .child(glyph(icon, theme::text_muted()))
}
fn glyph(icon: Icon, color: gpui::Rgba) -> gpui::Svg {
    gpui::svg()
        .path(icon.path())
        .flex_none()
        .size(theme::icon_sm())
        .text_color(color)
}

/// The tag being made or changed: its color, and what to do with it.
fn tag_editor(
    p: &Panel,
    editing: Option<u32>,
    color: u32,
    deleting: bool,
    cx: &mut Context<Explorer>,
) -> gpui::Div {
    let text = p.fields[0].read(cx).text().trim().to_owned();
    let ok = valid_label(&text, editing, cx);
    let taken = !ok
        && labels(cx).is_some_and(|b| b.list.iter().any(|l| l.name.eq_ignore_ascii_case(&text)));
    let swatches = PALETTE.iter().zip(COLOR_NAMES).enumerate().map(|(i, (&c, name))| {
        div()
            .id(("color", i))
            .a11y_button(name)
            .aria_selected(color == c)
            .flex_none()
            .size(theme::s_24())
            .flex()
            .items_center()
            .justify_center()
            .rounded(theme::R_FULL)
            .border_2()
            .border_color(if color == c { gpui::rgb(c) } else { theme::clear() })
            .cursor_pointer()
            .child(
                div()
                    .size(theme::s_16())
                    .rounded(theme::R_FULL)
                    .bg(gpui::rgb(c)),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(Panel {
                    kind: Kind::Tags { color, .. },
                    ..
                }) = this.studio.as_deref_mut()
                {
                    *color = c;
                    cx.notify();
                }
            }))
    });
    stack()
        .p(theme::s_8())
        .rounded(theme::r_8())
        .bg(theme::wash())
        .child(
            row()
                .h(theme::h_ctl_sm())
                .px(theme::s_4())
                .child(dot(color))
                .child(div().flex_1().min_w_0().child(p.fields[0].clone())),
        )
        .child(row().justify_between().gap(theme::s_2()).children(swatches))
        .when(!ok && !text.is_empty(), |d| {
            d.child(caption(if taken {
                "You already have a tag with this name."
            } else {
                "Use up to 40 characters, without quotes."
            }))
        })
        .child(
            row()
                .when_some(editing, |d, id| {
                    d.child(
                        button(
                            "remove-label",
                            if deleting { "Delete for good?" } else { "Delete" },
                            false,
                        )
                        .text_color(theme::danger())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(Panel {
                                kind: Kind::Tags { deleting, .. },
                                ..
                            }) = this.studio.as_deref_mut()
                            {
                                if !*deleting {
                                    *deleting = true;
                                    cx.notify();
                                    return;
                                }
                                change_labels(cx, |b| b.remove(id));
                                this.stop_tag_edit(cx);
                                this.refresh_tag_query(cx);
                            }
                        })),
                    )
                })
                .child(div().flex_1())
                .child(
                    button("cancel-label", "Cancel", false)
                        .on_click(cx.listener(|this, _, _, cx| this.stop_tag_edit(cx))),
                )
                .child(
                    button(
                        "save-label",
                        if editing.is_some() { "Save" } else { "Add tag" },
                        ok,
                    )
                    .when(!ok, |d| d.opacity(0.5))
                    .when(ok, |d| {
                        d.on_click(cx.listener(|this, _, w, cx| this.submit_panel(w, cx)))
                    }),
                ),
        )
}

fn tags_view(
    p: &Panel,
    paths: &[PathBuf],
    editing: Option<u32>,
    color: u32,
    deleting: bool,
    cx: &mut Context<Explorer>,
) -> AnyElement {
    let Some(book) = labels(cx).cloned() else {
        return div().into_any_element();
    };
    let mut list = div()
        .id("tag-list")
        .flex()
        .flex_col()
        .gap(theme::s_2())
        .max_h(theme::scaled_px(320.))
        .overflow_y_scroll();
    for l in &book.list {
        let id = l.id;
        if editing == Some(id) {
            list = list.child(tag_editor(p, editing, color, deleting, cx));
            continue;
        }
        let n = paths
            .iter()
            .filter(|p| book.files.get(*p).is_some_and(|v| v.contains(&id)))
            .count();
        let all = n > 0 && n == paths.len();
        let name = l.name.clone();
        let hue = l.color;
        let title = name.clone();
        let group = SharedString::from(format!("tag-row-{id}"));
        list = list.child(
            row()
                .id(("label", id as usize))
                .group(group.clone())
                .a11y_button(name.clone())
                .aria_selected(all)
                .flex_none()
                .rounded(theme::r_8())
                .cursor_pointer()
                .h(theme::s_32())
                .pl(theme::s_12())
                .pr(theme::s_4())
                // On every selected item: the row takes the tag's color.
                .when(all, |d| {
                    d.bg(crate::liquid_glass::tint(gpui::rgb(hue), 0.16))
                        .hover(move |s| s.bg(crate::liquid_glass::tint(gpui::rgb(hue), 0.24)))
                })
                .when(!all, |d| d.hover(|s| s.bg(theme::wash())))
                .child(dot(hue))
                .child(div().truncate().flex_1().child(name.clone()))
                .child(
                    icon_button(("edit", id as usize), Icon::Rename, format!("Edit {title}"))
                        .invisible()
                        .group_hover(group, |s| s.visible())
                        .on_click(cx.listener(move |this, _, w, cx| {
                            cx.stop_propagation();
                            if let Some(Panel {
                                kind:
                                    Kind::Tags {
                                        editing,
                                        color,
                                        deleting,
                                        ..
                                    },
                                fields,
                                ..
                            }) = this.studio.as_deref_mut()
                            {
                                *editing = Some(id);
                                *color = hue;
                                *deleting = false;
                                fields[0].update(cx, |f, cx| {
                                    f.set_text(title.clone(), cx);
                                    f.select_all_text(cx);
                                });
                                w.focus(&fields[0].read(cx).focus_handle(cx), cx);
                                cx.notify();
                            }
                        })),
                )
                // A fixed place for the mark, so the names and pencils line up.
                .child(
                    div()
                        .flex_none()
                        .size(theme::s_24())
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(all, |d| d.child(glyph(Icon::Check, theme::text())))
                        // Only on some of the selected items.
                        .when(n > 0 && !all, |d| d.child(caption("–"))),
                )
                .on_click(cx.listener(move |this, _, w, cx| {
                    if let Some(Panel {
                        kind: Kind::Tags { paths, .. },
                        ..
                    }) = this.studio.as_deref()
                    {
                        if paths.is_empty() {
                            this.dismiss_panel(w, cx);
                            this.filter_label(&name, cx);
                        } else {
                            change_labels(cx, |b| b.toggle(paths, id));
                            this.refresh_tag_query(cx);
                        }
                    }
                })),
        );
    }
    let typing = !p.fields[0].read(cx).text().is_empty();
    let option = |title: &'static str, control: AnyElement| {
        row()
            .h(theme::h_ctl_sm())
            .px(theme::s_4())
            .child(caption(title).flex_1())
            .child(control)
    };
    stack()
        .child(list)
        .when(editing.is_none() && typing, |d| {
            d.child(tag_editor(p, None, color, false, cx))
        })
        .when(editing.is_none() && !typing, |d| {
            d.child(
                row()
                    .h(theme::s_32())
                    .px(theme::s_12())
                    .rounded(theme::r_8())
                    .bg(theme::wash())
                    .child(glyph(Icon::Plus, theme::text_muted()))
                    .child(div().flex_1().min_w_0().child(p.fields[0].clone())),
            )
        })
        .child(div().h(gpui::px(1.)).bg(theme::line()))
        .child(option(
            "Show colored dots on files",
            crate::workspace::switch("tag-dots", !book.hide_marks, |st| {
                let book = Arc::make_mut(&mut st.labels);
                book.hide_marks = !book.hide_marks;
            }),
        ))
        .child(option(
            "Show tags in the sidebar",
            crate::workspace::switch("tag-sidebar", book.sidebar, |st| {
                let book = Arc::make_mut(&mut st.labels);
                book.sidebar = !book.sidebar;
            }),
        ))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[gpui::test]
    fn sidebar_pins_follow_renamed_folders(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let store = SettingsStore::init(None, cx);
            let set = |cx: &mut App, pin: &str| {
                store.update(cx, |s, cx| s.update(|st| st.pinned = vec![pin.into()], cx));
            };
            let pins = |cx: &App| store.read(cx).settings.pinned.clone();
            let moved = |now: &str| {
                [crate::shell::PutBack {
                    now: now.into(),
                    parent: r"C:\w".into(),
                    name: "old".into(),
                }]
            };
            set(cx, r"C:\w\old\sub");
            follow_changes(&moved(r"C:\w\new"), false, cx);
            assert_eq!(pins(cx), [PathBuf::from(r"C:\w\new\sub")]);
            follow_changes(&moved(r"C:\w\new"), true, cx);
            assert_eq!(pins(cx), [PathBuf::from(r"C:\w\old\sub")]);
            // Deleted: the pin stays for when it is put back.
            follow_changes(&moved(r"C:\$Recycle.Bin\S-1\$RABC"), false, cx);
            assert_eq!(pins(cx), [PathBuf::from(r"C:\w\old\sub")]);
        });
    }

    #[test]
    fn a_new_tag_starts_with_an_unused_color() {
        let mut book = Labels::default();
        assert_eq!(book.next_color(), PALETTE[6]);
        book.remove(2);
        assert_eq!(book.next_color(), PALETTE[2]);
        book.list.clear();
        assert_eq!(book.next_color(), PALETTE[0]);
    }

    #[test]
    fn rename_keeps_extensions_and_rejects_conflicts() {
        let items: Vec<_> = ["a.jpg", "b.png", "taken.jpg"]
            .into_iter()
            .map(|n| Entry::new(n, arke_core::EntryKind::File, 1, None, 0))
            .collect();
        let shell = crate::tests::FakeShell::default();
        let mut inputs = ["{name}-{n}", "7", "3", "a", "new", "pre-", "-post"].map(String::from);
        let index = CollisionIndex::new(Arc::new(items.clone()));
        let result = plan(&index, &items, &[0, 1], true, &inputs, 2, &shell);
        assert_eq!(result.rows[0].0, "PRE-NEW-007-POST.jpg");
        assert!(result.error.is_none());
        inputs = ["{name}", "1", "1", "a", "taken", "", ""].map(String::from);
        assert!(
            plan(&index, &items[..2], &[0, 1], true, &inputs, 0, &shell)
                .error
                .is_some()
        );
    }
    #[test]
    fn tags_follow_subtree_only_and_do_not_export() {
        let mut st = crate::settings::Settings::default();
        let labels = Arc::make_mut(&mut st.labels);
        let files = [
            PathBuf::from("a"),
            PathBuf::from("a/child"),
            PathBuf::from("also"),
        ];
        labels.toggle(&files, 1);
        labels.toggle(&files, 3);
        labels.toggle(&files, 1);
        labels.remap(Path::new("a"), Path::new("b"));
        assert_eq!(labels.files[Path::new("b/child")], vec![3]);
        assert!(labels.files.contains_key(Path::new("also")));
        assert!(!labels.files.contains_key(Path::new("a")));
        assert!(
            crate::settings::parse_export(&crate::settings::export_json(&st).unwrap())
                .unwrap()
                .labels
                .files
                .is_empty()
        );
        Arc::make_mut(&mut st.labels).remove(3);
        assert!(st.labels.files.is_empty());
    }
}
