//! Quick Look ZIP selections. Keep temporary members private until extraction
//! succeeds; copies then go through the usual conflict and undo path.
use super::Explorer;
use crate::{text_input::TextInput, theme};
use arke_core::archive::{self, ArchiveError, ArchiveListing};
use gpui::{
    AnyElement, ClickEvent, Context, Entity, MouseButton, MouseDownEvent, MouseMoveEvent, div,
    prelude::*, uniform_list,
};
use std::{
    collections::BTreeSet,
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    },
    time::Duration,
};

pub(super) struct Stage {
    dir: PathBuf,
    paths: Vec<PathBuf>,
}
impl Drop for Stage {
    fn drop(&mut self) {
        let dir = std::mem::take(&mut self.dir);
        let _ = std::thread::Builder::new()
            .name("zip-cleanup".into())
            .spawn(move || {
                let _ = std::fs::remove_dir_all(dir);
            });
    }
}
#[derive(Default)]
struct Progress {
    cancel: AtomicBool,
    done: AtomicU64,
    total: AtomicU64,
}
#[derive(Default)]
pub(super) struct Pick {
    indices: BTreeSet<usize>,
    anchor: usize,
    press: Option<gpui::Point<gpui::Pixels>>,
    busy: Option<Arc<Progress>>,
    ready: Option<Arc<Stage>>,
    message: String,
    password: Option<Entity<TextInput>>,
    menu: Option<usize>,
}
impl Drop for Pick {
    fn drop(&mut self) {
        if let Some(task) = &self.busy {
            task.cancel.store(true, Relaxed);
        }
    }
}
impl Pick {
    fn select(&mut self, i: usize, e: &MouseDownEvent) {
        if self.busy.is_some() {
            return;
        }
        let right = e.button == MouseButton::Right;
        self.menu = right.then_some(i);
        self.press = (!right).then_some(e.position);
        if self.indices.contains(&i) && (right || (!e.modifiers.control && !e.modifiers.shift)) {
            return;
        }
        self.ready = None;
        self.password = None;
        self.message.clear();
        if e.modifiers.shift && !self.indices.is_empty() {
            self.indices.clear();
            self.indices.extend(i.min(self.anchor)..=i.max(self.anchor));
        } else {
            self.anchor = i;
            if !e.modifiers.control {
                self.indices.clear();
            }
            if !self.indices.insert(i) {
                self.indices.remove(&i);
            }
        }
    }
}
fn prepare(
    path: PathBuf,
    paths: Vec<String>,
    password: Option<String>,
    progress: &Progress,
    shell: &dyn crate::shell::Shell,
) -> Result<Stage, ArchiveError> {
    let dir = std::env::temp_dir().join(format!(
        "Gho-Zip-{:016x}",
        std::collections::hash_map::RandomState::new().hash_one(std::process::id())
    ));
    std::fs::create_dir(&dir).map_err(|source| ArchiveError::Create {
        path: dir.clone(),
        source,
    })?;
    let mut stage = Stage { dir, paths: vec![] };
    let result = archive::extract_selected_zip(
        &path,
        &stage.dir,
        &paths,
        &archive::ExtractOptions {
            cancel: &progress.cancel,
            progress: &|p| {
                progress.total.store(p.total, Relaxed);
                progress.done.store(p.done, Relaxed);
            },
            decode_legacy: &|data| shell.decode_ansi(data),
            password: password.as_deref(),
        },
    )?;
    if result.cancelled {
        return Ok(stage);
    }
    if result.skipped_existing > 0 || result.skipped_unsafe > 0 {
        return Err(ArchiveError::Read {
            path,
            source: std::io::Error::other("Selection contains conflicting names or links"),
        });
    }
    stage.paths = std::fs::read_dir(&stage.dir)
        .and_then(|items| items.map(|e| e.map(|e| e.path())).collect())
        .map_err(|source| ArchiveError::Read { path, source })?;
    Ok(stage)
}
use std::hash::BuildHasher as _;
impl Explorer {
    fn zip_start(&mut self, drag: bool, cx: &mut Context<Self>) {
        let Some(pick) = self.zip_pick.as_deref_mut() else {
            return;
        };
        pick.menu = None;
        pick.press = None;
        if pick.indices.is_empty() || pick.busy.is_some() {
            return;
        }
        if let Some(stage) = pick.ready.take() {
            self.zip_finish(stage, drag, cx);
            return;
        }
        let Some(preview) = &self.preview else { return };
        let super::preview::PreviewBody::Archive(list) = &preview.body else {
            return;
        };
        let path = preview.path.clone();
        let paths = pick
            .indices
            .iter()
            .filter_map(|&i| list.items.get(i).map(|item| item.path.clone()))
            .collect();
        let password = pick.password.take().map(|i| i.read(cx).text().to_owned());
        let progress = Arc::new(Progress::default());
        pick.busy = Some(progress.clone());
        pick.message.clear();
        let shell = self.services.shell.clone();
        // File IO must run off the window thread, even with an inline GPUI executor.
        let (send, recv) = flume::bounded(1);
        let job = progress.clone();
        super::spawn_thread("zip-members", move || {
            let _ = send.send(prepare(path, paths, password, &job, &*shell));
        });
        cx.spawn(async move |this, cx| {
            let result = recv.recv_async().await;
            let _ = this.update(cx, |this, cx| {
                let Some(pick) = this.zip_pick.as_deref_mut() else {
                    return;
                };
                if !pick
                    .busy
                    .as_ref()
                    .is_some_and(|task| Arc::ptr_eq(task, &progress))
                {
                    return;
                }
                pick.busy = None;
                if let Ok(result) = result {
                    if progress.cancel.load(Relaxed) {
                        pick.message = "Cancelled".into();
                    } else {
                        match result {
                            Ok(stage) if stage.paths.is_empty() => {
                                pick.message = "No safe files to extract".into()
                            }
                            Ok(stage) => this.zip_finish(Arc::new(stage), drag, cx),
                            Err(e @ (ArchiveError::Encrypted | ArchiveError::WrongPassword)) => {
                                pick.password = Some(cx.new(|cx| {
                                    let mut i = TextInput::new("ZIP password", cx);
                                    i.set_masked(true, cx);
                                    i
                                }));
                                pick.message = e.to_string();
                            }
                            Err(e) => pick.message = e.to_string(),
                        }
                    }
                } else {
                    pick.message = "Extraction worker stopped".into();
                }
                cx.notify();
            });
        })
        .detach();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                if !this
                    .update(cx, |this, cx| {
                        let running = this.zip_pick.as_ref().is_some_and(|p| p.busy.is_some());
                        if running {
                            cx.notify();
                        }
                        running
                    })
                    .unwrap_or(false)
                {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }
    fn zip_finish(&mut self, stage: Arc<Stage>, drag: bool, cx: &mut Context<Self>) {
        if drag {
            if let Some(pick) = self.zip_pick.as_deref_mut() {
                pick.ready = Some(stage.clone());
                pick.message = "Ready · drag selection to a folder".into();
                // Enter Windows' drag loop from a task. A deferred callback still holds the app, so
                // nothing in the window could draw or react until the drop.
                if crate::win_fileops::left_down() {
                    cx.spawn(async move |_, _| {
                        if crate::win_fileops::left_down()
                            && let Err(err) = crate::win_fileops::drag_zip_members(&stage.paths)
                        {
                            log::warn!("dragging files out of a ZIP failed: {err}");
                        }
                    })
                    .detach();
                }
            }
        } else if let Some(dir) = self.current_path().map(Path::to_owned) {
            self.close_quick_look(cx);
            self.transfer_with_stage(stage.paths.clone(), dir, false, Some(stage), cx);
        }
        cx.notify();
    }
    pub(super) fn zip_list(
        &self,
        listing: &Arc<ArchiveListing>,
        zoom: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let pick = self.zip_pick.as_deref();
        let n = pick.map_or(0, |p| p.indices.len());
        let busy = pick.and_then(|p| p.busy.as_ref());
        let popup = pick.and_then(|p| p.menu);
        let mut status = if n == 0 {
            "Select files or folders · Ctrl or Shift for multiple".to_owned()
        } else {
            format!("{n} selected · drag to extract")
        };
        if let Some(job) = busy {
            status = format!(
                "Preparing · {}%",
                (job.done.load(Relaxed).saturating_mul(100) / job.total.load(Relaxed).max(1)).min(100)
            );
        } else if let Some(p) = pick.filter(|p| !p.message.is_empty()) {
            status = p.message.clone();
        }
        let list = listing.clone();
        let rows = uniform_list(
            "zip-members",
            list.items.len(),
            cx.processor(move |this, range: Range<usize>, _, cx| {
                range
                    .map(|i| {
                        let item = &list.items[i];
                        let selected = this
                            .zip_pick
                            .as_ref()
                            .is_some_and(|p| p.indices.contains(&i));
                        let ext = Path::new(&item.path)
                            .extension()
                            .and_then(|v| v.to_str())
                            .unwrap_or("")
                            .to_ascii_lowercase();
                        let kind = if item.is_dir {
                            arke_core::filetype::FileKind::Folder
                        } else {
                            arke_core::filetype::kind_for_extension(&ext)
                        };
                        let mut row = div()
                            .id(("archive-row", i))
                            .debug_selector(move || format!("zip-row-{i}"))
                            .flex()
                            .items_center()
                            .gap(theme::s_8())
                            .px(theme::s_8())
                            .rounded(theme::r_8())
                            .h(theme::h_ctl_sm() * zoom)
                            .text_size(theme::fs_12() * zoom)
                            .when_else(
                                selected,
                                |d| d.bg(theme::signal_wash()),
                                |d| d.hover(|s| s.bg(theme::wash())),
                            )
                            .child(super::view::kind_icon_for_extension(
                                kind,
                                &ext,
                                theme::icon() * zoom,
                            ))
                            .child(div().flex_1().min_w_0().truncate().child(item.path.clone()))
                            .when(!item.is_dir, |d| {
                                d.child(
                                    div()
                                        .text_color(theme::text_muted())
                                        .child(arke_core::format::format_size(item.size)),
                                )
                            });
                        for b in [MouseButton::Left, MouseButton::Right] {
                            row = row.on_mouse_down(
                                b,
                                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.zip_pick
                                        .get_or_insert_with(Default::default)
                                        .select(i, e);
                                    cx.notify();
                                }),
                            );
                        }
                        // Preserve a multi-selection for dragging. A plain click
                        // that ends on this row should select just this item.
                        if selected && n > 1 {
                            row = row.on_mouse_up(
                                MouseButton::Left,
                                cx.listener(move |this, e: &gpui::MouseUpEvent, _, cx| {
                                    if !e.modifiers.control && !e.modifiers.shift
                                        && let Some(p) = this.zip_pick.as_deref_mut()
                                        && p.press.take().is_some()
                                        && p.busy.is_none()
                                    {
                                        p.indices.clear();
                                        p.indices.insert(i);
                                        p.anchor = i;
                                        p.ready = None;
                                        p.password = None;
                                        p.message.clear();
                                        cx.notify();
                                    }
                                }),
                            );
                        }
                        if popup == Some(i) {
                            row = row.child(
                                div()
                                    .id("zip-here")
                                    .bg(theme::overlay())
                                    .cursor_pointer()
                                    .rounded(theme::r_8())
                                    .px(theme::s_8())
                                    .shadow(theme::elev_1())
                                    .text_color(theme::text())
                                    .hover(|s| s.text_color(theme::signal()))
                                    .child("Extract here")
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation()
                                    })
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.zip_start(false, cx)
                                    })),
                            );
                        }
                        row.into_any_element()
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .flex_1()
        .min_h_0();
        let running = busy.is_some();
        div()
            .flex()
            .flex_col()
            .size_full()
            .p(theme::s_8())
            .gap(theme::s_8())
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                if let Some(p) = this.zip_pick.as_deref_mut()
                    && let Some(at) = p.press
                {
                    if e.pressed_button != Some(MouseButton::Left) {
                        p.press = None;
                    } else if (e.position.x - at.x).abs() + (e.position.y - at.y).abs()
                        > theme::s_6()
                    {
                        this.zip_start(true, cx);
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    if let Some(p) = this.zip_pick.as_deref_mut() {
                        p.press = None;
                    }
                }),
            )
            .child(rows)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(theme::s_8())
                    .text_size(theme::fs_12())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(theme::text_muted())
                            .child(status),
                    )
                    .when_some(pick.and_then(|p| p.password.clone()), |d, i| {
                        d.child(
                            div()
                                .w(theme::scaled_px(152.))
                                .p(theme::s_6())
                                .bg(theme::wash())
                                .rounded(theme::r_8())
                                .child(i),
                        )
                    })
                    .when(n > 0, |d| {
                        d.child(
                            div()
                                .id("zip-extract")
                                .debug_selector(|| "zip-extract".into())
                                .cursor_pointer()
                                .rounded(theme::r_8())
                                .px(theme::s_12())
                                .py(theme::s_6())
                                .bg(theme::signal())
                                .text_color(theme::on_signal())
                                .child(if running {
                                    "Cancel"
                                } else if popup.is_some() {
                                    "Extract selection here"
                                } else {
                                    "Extract selected"
                                })
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    if let Some(job) =
                                        this.zip_pick.as_ref().and_then(|p| p.busy.as_ref())
                                    {
                                        job.cancel.store(true, Relaxed);
                                    } else {
                                        this.zip_start(false, cx);
                                    }
                                })),
                        )
                    }),
            )
            .into_any_element()
    }
}
