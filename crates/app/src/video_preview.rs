//! Local video playback in Quick Look, backed by the Windows media pipeline.
use std::cell::{Cell, RefCell};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use arke_core::{Entry, EntryKind};
use gpui::{AnyElement, Bounds, Context, Pixels, Window, canvas, div, prelude::*};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::Media::MediaFoundation::{
    IMFPMediaPlayer, IMFPMediaPlayerCallback, IMFPMediaPlayerCallback_Impl, MFP_EVENT_HEADER,
    MFP_EVENT_TYPE_MEDIAITEM_SET, MFP_EVENT_TYPE_PAUSE, MFP_EVENT_TYPE_PLAY,
    MFP_EVENT_TYPE_PLAYBACK_ENDED, MFP_EVENT_TYPE_POSITION_SET, MFP_EVENT_TYPE_STOP,
    MFP_OPTION_FREE_THREADED_CALLBACK, MFP_POSITIONTYPE_100NS, MFPCreateMediaPlayer,
};
use windows::Win32::System::Com::StructuredStorage::{
    PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0, PropVariantClear,
    PropVariantToInt64,
};
use windows::Win32::System::Variant::VT_I8;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, HWND_TOP, SWP_NOACTIVATE, SWP_SHOWWINDOW, SetWindowPos,
    WS_DISABLED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::{PCWSTR, implement, w};

use crate::a11y::A11yExt as _;
use crate::{explorer::Explorer, theme};

pub(crate) fn supports(path: &Path, entry: &Entry) -> bool {
    entry.kind == EntryKind::File
        && !entry.is_cloud_placeholder()
        && !arke_core::remote::is_remote(path)
        && path.is_absolute()
        && arke_core::filetype::file_kind(entry) == arke_core::filetype::FileKind::Video
}

#[implement(IMFPMediaPlayerCallback)]
struct MediaEvents(flume::Sender<PlaybackEvent>);

enum PlaybackEvent {
    Status(Status),
    Seeked,
}

impl IMFPMediaPlayerCallback_Impl for MediaEvents_Impl {
    fn OnMediaPlayerEvent(&self, header: *const MFP_EVENT_HEADER) {
        // SAFETY: MFPlay supplies the event header for the lifetime of this callback.
        let Some(event) = (unsafe { header.as_ref() }) else {
            return;
        };
        if event.eEventType == MFP_EVENT_TYPE_POSITION_SET {
            let _ = self.0.send(PlaybackEvent::Seeked);
            return;
        }
        let status = if event.hrEvent.is_err() {
            Status::Failed
        } else {
            match event.eEventType {
                MFP_EVENT_TYPE_MEDIAITEM_SET => Status::Ready,
                MFP_EVENT_TYPE_PLAY => Status::Playing,
                MFP_EVENT_TYPE_PAUSE | MFP_EVENT_TYPE_STOP => Status::Paused,
                MFP_EVENT_TYPE_PLAYBACK_ENDED => Status::Ended,
                _ => return,
            }
        };
        let _ = self.0.send(PlaybackEvent::Status(status));
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    Loading,
    Ready,
    Playing,
    Paused,
    Ended,
    Failed,
}

type Placement = (i32, i32, i32, i32);

struct Host {
    hwnd: HWND,
    owner: HWND,
    player: IMFPMediaPlayer,
    placement: Cell<Option<Placement>>,
}

impl Drop for Host {
    fn drop(&mut self) {
        // SAFETY: Both objects are created and dropped on the UI thread. Stop the renderer before
        // destroying its owned window.
        unsafe {
            let _ = self.player.Shutdown();
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

impl Host {
    fn open(
        parent: HWND,
        path: &Path,
        events: flume::Sender<PlaybackEvent>,
    ) -> windows::core::Result<Self> {
        let mut path: Vec<_> = path.as_os_str().encode_wide().collect();
        path.push(0);
        let receiver: IMFPMediaPlayerCallback = MediaEvents(events).into();
        // SAFETY: The intrinsic Static class requires no instance or create data. The path is
        // NUL-terminated and lives for the duration of the call. MFPlay retains its callback.
        unsafe {
            // GPUI’s DirectComposition surface paints above child HWNDs. Use an owned
            // popup clipped to the media stage so the frames sit above that surface.
            let hwnd = CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                w!("STATIC"),
                w!(""),
                WS_POPUP | WS_DISABLED,
                0,
                0,
                1,
                1,
                Some(parent),
                None,
                None,
                None,
            )?;
            let mut player = None;
            let result = MFPCreateMediaPlayer(
                PCWSTR(path.as_ptr()),
                false,
                MFP_OPTION_FREE_THREADED_CALLBACK,
                &receiver,
                Some(hwnd),
                Some(&mut player),
            );
            match result.and_then(|()| {
                player.ok_or_else(|| {
                    windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL)
                })
            }) {
                Ok(player) => Ok(Self {
                    hwnd,
                    owner: parent,
                    player,
                    placement: Cell::new(None),
                }),
                Err(error) => {
                    let _ = DestroyWindow(hwnd);
                    Err(error)
                }
            }
        }
    }

    fn times(&self, read_duration: bool) -> (Option<i64>, Option<i64>) {
        // SAFETY: The player is live on the UI thread and the calls return owned variants.
        unsafe {
            let duration = read_duration
                .then(|| self.player.GetDuration(&MFP_POSITIONTYPE_100NS))
                .and_then(|result| result.ok().and_then(media_time));
            let position = self
                .player
                .GetPosition(&MFP_POSITIONTYPE_100NS)
                .ok()
                .and_then(media_time);
            (duration, position)
        }
    }

    fn seek(&self, ticks: i64) -> windows::core::Result<()> {
        let time = PROPVARIANT {
            Anonymous: PROPVARIANT_0 {
                Anonymous: std::mem::ManuallyDrop::new(PROPVARIANT_0_0 {
                    vt: VT_I8,
                    Anonymous: PROPVARIANT_0_0_0 { hVal: ticks },
                    ..Default::default()
                }),
            },
        };
        // SAFETY: MFPlay accepts a VT_I8 value in 100 ns units and copies it for the async seek.
        unsafe { self.player.SetPosition(&MFP_POSITIONTYPE_100NS, &time) }
    }

    fn place(&self, bounds: Bounds<Pixels>, scale: f32) {
        let device = |v: Pixels| (f32::from(v) * scale).round() as i32;
        let mut origin = POINT {
            x: device(bounds.origin.x),
            y: device(bounds.origin.y),
        };
        // SAFETY: Translate the live owner's client coordinates into desktop coordinates.
        if !unsafe { ClientToScreen(self.owner, &raw mut origin).as_bool() } {
            return;
        }
        let rect = (
            origin.x,
            origin.y,
            device(bounds.size.width).max(1),
            device(bounds.size.height).max(1),
        );
        if self.placement.get() == Some(rect) {
            return;
        }
        // SAFETY: The owned window belongs to the current UI thread and the player targets it.
        unsafe {
            if SetWindowPos(
                self.hwnd,
                Some(HWND_TOP),
                rect.0,
                rect.1,
                rect.2,
                rect.3,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )
            .is_ok()
            {
                self.placement.set(Some(rect));
                let _ = self.player.UpdateVideo();
            }
        }
    }
}

fn media_time(mut value: PROPVARIANT) -> Option<i64> {
    // SAFETY: The Media Foundation result owns this PROPVARIANT, including any allocated data.
    unsafe {
        let result = PropVariantToInt64(&raw const value).ok();
        let _ = PropVariantClear(&raw mut value);
        result.filter(|ticks| *ticks >= 0)
    }
}

const TICKS_PER_SECOND: i64 = 10_000_000;

#[derive(Default)]
struct Timeline {
    duration: Cell<i64>,
    position: Cell<i64>,
    pending: Cell<Option<i64>>,
    seeking: Cell<bool>,
    dragging: Rc<Cell<bool>>,
    clock_running: Cell<bool>,
}

fn timestamp(ticks: i64) -> String {
    crate::audio_preview::time(Duration::from_secs((ticks / TICKS_PER_SECOND) as u64))
}

pub(crate) struct VideoPreview {
    path: PathBuf,
    size: u64,
    modified: Option<SystemTime>,
    status: Cell<Status>,
    host: RefCell<Option<Host>>,
    events: flume::Sender<PlaybackEvent>,
    play_when_ready: Cell<bool>,
    timeline: Timeline,
}

impl VideoPreview {
    pub(crate) fn start(
        path: PathBuf,
        entry: &Entry,
        autoplay: bool,
        cx: &mut Context<Explorer>,
    ) -> Rc<Self> {
        let (events, incoming) = flume::unbounded();
        let session = Rc::new(Self {
            path,
            size: entry.size,
            modified: entry.modified,
            status: Cell::new(Status::Loading),
            host: RefCell::new(None),
            events,
            play_when_ready: Cell::new(autoplay),
            timeline: Timeline::default(),
        });
        let weak = Rc::downgrade(&session);
        cx.spawn(async move |owner, cx| {
            while let Ok(event) = incoming.recv_async().await {
                let Some(session) = weak.upgrade() else { break };
                if owner
                    .update(cx, |_, cx| session.on_event(event, cx))
                    .is_err()
                    || session.failed()
                {
                    break;
                }
            }
        })
        .detach();
        session
    }

    pub(crate) fn is_for(&self, path: &Path, entry: &Entry) -> bool {
        self.path == path && self.size == entry.size && self.modified == entry.modified
    }

    fn on_event(self: &Rc<Self>, event: PlaybackEvent, cx: &mut Context<Explorer>) {
        match event {
            PlaybackEvent::Seeked => {
                self.timeline.seeking.set(false);
                self.flush_seek();
                self.sample_clock();
            }
            PlaybackEvent::Status(status) => {
                self.status.set(status);
                match status {
                    Status::Failed => {
                        self.host.borrow_mut().take();
                    }
                    Status::Ready => {
                        self.sample_clock();
                        if self.play_when_ready.replace(false) {
                            self.toggle();
                        }
                    }
                    Status::Playing => {
                        self.sample_clock();
                        self.start_clock(cx);
                    }
                    Status::Ended => {
                        if !self.timeline.seeking.get() && !self.timeline.dragging.get() {
                            self.timeline.position.set(self.timeline.duration.get());
                        }
                    }
                    _ => {
                        self.sample_clock();
                    }
                }
            }
        }
        cx.notify();
    }

    fn sample_clock(&self) {
        if self.timeline.seeking.get() || self.timeline.dragging.get() {
            return;
        }
        let host = self.host.borrow();
        let Some(host) = host.as_ref() else { return };
        let (duration, position) = host.times(self.timeline.duration.get() == 0);
        if let Some(duration) = duration {
            self.timeline.duration.set(duration);
        }
        if let Some(position) = position {
            self.timeline.position.set(position);
        }
    }

    fn start_clock(self: &Rc<Self>, cx: &mut Context<Explorer>) {
        if self.timeline.clock_running.replace(true) {
            return;
        }
        let session = Rc::downgrade(self);
        cx.spawn(async move |owner, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(33))
                    .await;
                let Some(session) = session.upgrade() else {
                    break;
                };
                if session.status.get() != Status::Playing {
                    session.timeline.clock_running.set(false);
                    break;
                }
                let previous = (
                    session.timeline.position.get(),
                    session.timeline.duration.get(),
                );
                session.sample_clock();
                if previous
                    != (
                        session.timeline.position.get(),
                        session.timeline.duration.get(),
                    )
                    && owner.update(cx, |_, cx| cx.notify()).is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    fn scrub(&self, fraction: f32) {
        let duration = self.timeline.duration.get();
        if duration == 0 {
            return;
        }
        let position = ((duration as f64 * f64::from(fraction)).round() as i64).min(duration - 1);
        self.timeline.position.set(position);
        self.timeline.pending.set(Some(position));
        self.flush_seek();
    }

    fn flush_seek(&self) {
        // Keep one seek in flight. Pointer motion replaces the pending position until it finishes.
        if self.timeline.seeking.get() {
            return;
        }
        let Some(position) = self.timeline.pending.take() else {
            return;
        };
        if let Some(host) = self.host.borrow().as_ref() {
            match host.seek(position) {
                Ok(()) => self.timeline.seeking.set(true),
                Err(error) => log::debug!("Video seek unavailable: {error}"),
            }
        }
    }

    pub(crate) fn started(&self) -> bool {
        matches!(
            self.status.get(),
            Status::Playing | Status::Paused | Status::Ended
        )
    }

    pub(crate) fn toolbar(
        self: &Rc<Self>,
        button: impl IntoElement,
        cx: &Context<Explorer>,
    ) -> AnyElement {
        let duration = self.timeline.duration.get();
        let position = self.timeline.position.get().clamp(0, duration);
        let weak = Rc::downgrade(self);
        let owner = cx.entity_id();
        div()
            .flex()
            .items_center()
            .gap(theme::s_12())
            .px(theme::s_16())
            .w_full()
            .child(div().flex_none().w(theme::scaled_px(125.)).child(button))
            .child(div().flex_1().min_w_0().when(duration > 0, |d| {
                d.child(
                    div()
                        .id("video-timeline")
                        .a11y(gpui::Role::Slider, "Video timeline")
                        .child(
                            crate::slider::slider(
                                (position as f64 / duration as f64) as f32,
                                Rc::clone(&self.timeline.dragging),
                                Rc::new(move |fraction, _, cx| {
                                    if let Some(session) = weak.upgrade() {
                                        session.scrub(fraction);
                                        cx.notify(owner);
                                    }
                                }),
                            )
                            .w_full(),
                        ),
                )
            }))
            .child(
                div()
                    .flex_none()
                    .min_w(theme::scaled_px(88.))
                    .text_right()
                    .whitespace_nowrap()
                    .text_size(theme::fs_12())
                    .text_color(theme::text_muted())
                    .child(if duration > 0 {
                        format!("{} / {}", timestamp(position), timestamp(duration))
                    } else {
                        "— / —".to_owned()
                    }),
            )
            .into_any_element()
    }

    pub(crate) fn toggle(&self) {
        if self.status.get() == Status::Loading {
            self.play_when_ready.set(true);
            return;
        }
        if let Some(host) = self.host.borrow().as_ref() {
            // SAFETY: The player is live on the UI thread.
            unsafe {
                let result = match self.status.get() {
                    Status::Playing => host.player.Pause(),
                    Status::Ready | Status::Paused | Status::Ended => host.player.Play(),
                    _ => return,
                };
                if result.is_err() {
                    let _ = self.events.send(PlaybackEvent::Status(Status::Failed));
                }
            }
        }
    }

    pub(crate) fn failed(&self) -> bool {
        self.status.get() == Status::Failed
    }

    pub(crate) fn render(self: &Rc<Self>) -> AnyElement {
        let weak = Rc::downgrade(self);
        canvas(
            |bounds, _, _| bounds,
            move |_, bounds, window, _| {
                if let Some(session) = weak.upgrade() {
                    session.mount(bounds, window);
                }
            },
        )
        .flex_1()
        .w_full()
        .into_any_element()
    }

    pub(crate) fn label(&self) -> &'static str {
        match self.status.get() {
            Status::Ready => "Play video",
            Status::Playing => "Pause video",
            Status::Paused => "Resume video",
            Status::Ended => "Replay video",
            Status::Loading => "Loading video…",
            Status::Failed => "Windows couldn’t play this video",
        }
    }

    fn mount(&self, bounds: Bounds<Pixels>, window: &Window) {
        let mut host = self.host.borrow_mut();
        if host.is_none() {
            let Some(parent) = Explorer::owner_from(window) else {
                return;
            };
            match Host::open(HWND(parent as *mut _), &self.path, self.events.clone()) {
                Ok(new) => *host = Some(new),
                Err(error) => {
                    log::debug!("Video preview could not start: {error}");
                    let _ = self.events.send(PlaybackEvent::Status(Status::Failed));
                    return;
                }
            }
        }
        if let Some(host) = host.as_ref()
            && self.started()
        {
            host.place(bounds, window.scale_factor());
        }
    }
}

pub(crate) fn control(
    id: &'static str,
    label: &'static str,
    action: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .a11y_button(label)
        .h(theme::h_ctl_sm())
        .px(theme::s_12())
        .flex()
        .items_center()
        .justify_center()
        .rounded(theme::r_8())
        .border_1()
        .border_color(theme::line())
        .bg(theme::overlay())
        .hover(|style| style.bg(theme::wash_strong()))
        .text_size(theme::fs_12())
        .text_color(theme::text())
        .cursor_pointer()
        .child(label)
        .on_click(action)
}
