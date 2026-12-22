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
use crate::{assets::Icon, explorer::Explorer, theme};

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
    sampling: Cell<Duration>,
}

// MFPlay expects 100 ns units. Stay inside the final frame even on a right-edge click.
fn seek_target(duration: i64, fraction: f32) -> Option<i64> {
    if duration <= 0 || !fraction.is_finite() {
        return None;
    }
    Some(((duration as f64 * f64::from(fraction.clamp(0., 1.))).round() as i64).min(duration - 1))
}

// MFPlay presents the actual frames independently. For long clips, the thumb
// moves only a few pixels a second. Poll just often enough for quarter-pixel
// movement, bounded so the elapsed time label stays responsive.
fn clock_interval(duration: i64, card_width: f32) -> Duration {
    let millis =
        (duration as f64 / TICKS_PER_SECOND as f64) * 250.0 / f64::from(card_width.max(1.));
    Duration::from_millis((millis as u64).clamp(33, 125))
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
    volume: Cell<Option<f32>>,
    restore_volume: Cell<f32>,
    volume_drag: Rc<Cell<bool>>,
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
            volume: Cell::new(None),
            restore_volume: Cell::new(1.),
            volume_drag: Rc::default(),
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
                        if let Some(host) = self.host.borrow().as_ref() {
                            // SAFETY: the event belongs to this live player on the UI thread.
                            if let Ok(gain) = unsafe { host.player.GetVolume() }
                                && (0.0..=1.0).contains(&gain)
                            {
                                self.volume.set(Some(gain));
                                if gain > 0. {
                                    self.restore_volume.set(gain);
                                }
                            }
                        }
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
            let mut interval = Duration::from_millis(33);
            loop {
                cx.background_executor().timer(interval).await;
                let Some(session) = session.upgrade() else {
                    break;
                };
                if session.status.get() != Status::Playing {
                    session.timeline.clock_running.set(false);
                    break;
                }
                interval = session
                    .timeline
                    .sampling
                    .get()
                    .max(Duration::from_millis(33));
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

    fn scrub(&self, fraction: f32) -> bool {
        let Some(position) = seek_target(self.timeline.duration.get(), fraction) else {
            return false;
        };
        if self.timeline.position.replace(position) == position {
            return false;
        }
        self.timeline.pending.set(Some(position));
        self.flush_seek();
        true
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
        width: Pixels,
        cx: &Context<Explorer>,
    ) -> AnyElement {
        let duration = self.timeline.duration.get();
        let position = self.timeline.position.get().clamp(0, duration);
        self.timeline
            .sampling
            .set(clock_interval(duration, f32::from(width)));
        let owner = cx.entity_id();
        let narrow = width < theme::scaled_px(510.);
        let compact = width < theme::scaled_px(365.);
        let weak = Rc::downgrade(self);
        let seek = div()
            .id("video-timeline")
            .debug_selector(|| "video-timeline".into())
            .a11y_lazy(gpui::Role::Slider, || {
                format!(
                    "Video timeline, {} of {}",
                    timestamp(position),
                    timestamp(duration)
                )
            })
            .min_w_0()
            .when(narrow, |d| d.w_full().flex_none())
            .when(!narrow, |d| d.flex_1())
            .when(duration > 0, |d| {
                d.child(
                    crate::slider::slider(
                        (position as f64 / duration as f64) as f32,
                        Rc::clone(&self.timeline.dragging),
                        Rc::new(move |fraction, _, cx| {
                            if let Some(session) = weak.upgrade()
                                && session.scrub(fraction)
                            {
                                cx.notify(owner);
                            }
                        }),
                    )
                    .w_full(),
                )
            });
        let time = div()
            .flex_none()
            .min_w(theme::scaled_px(if compact {
                36.
            } else if duration >= 3600 * TICKS_PER_SECOND {
                122.
            } else {
                92.
            }))
            .text_center()
            .whitespace_nowrap()
            .text_size(theme::fs_12())
            .text_color(theme::text_muted())
            .child(if duration == 0 {
                "—".to_owned()
            } else if compact {
                timestamp(position)
            } else {
                format!("{} / {}", timestamp(position), timestamp(duration))
            });
        let volume = self.volume.get().map(|gain| {
            let mute = Rc::downgrade(self);
            let slide = Rc::downgrade(self);
            div()
                .min_w_0()
                .flex()
                .items_center()
                .gap(theme::s_4())
                .when(narrow, |d| d.flex_1().justify_end())
                .child(icon_control(
                    "video-mute",
                    if gain == 0. { "Unmute" } else { "Mute" },
                    if gain == 0. { Icon::Muted } else { Icon::Speaker },
                    move |_, _, cx| {
                        if let Some(session) = mute.upgrade() {
                            let gain = if session.volume.get() == Some(0.) {
                                session.restore_volume.get()
                            } else {
                                0.
                            };
                            if session.set_volume(gain) {
                                cx.notify(owner);
                            }
                        }
                    },
                ))
                .child(
                    div()
                        .id("video-volume")
                        .debug_selector(|| "video-volume".into())
                        .a11y_lazy(gpui::Role::Slider, || {
                            format!("Video volume {:.0}%", gain * 100.)
                        })
                        .min_w_0()
                        .w(theme::scaled_px(102.))
                        .child(
                            crate::slider::slider(
                                gain,
                                Rc::clone(&self.volume_drag),
                                Rc::new(move |gain, _, cx| {
                                    if let Some(session) = slide.upgrade()
                                        && session.set_volume(gain)
                                    {
                                        cx.notify(owner);
                                    }
                                }),
                            )
                            .w_full(),
                        ),
                )
                .when(width >= theme::scaled_px(680.), |d| {
                    d.child(
                        div()
                            .flex_none()
                            .w(theme::scaled_px(40.))
                            .text_right()
                            .text_size(theme::fs_12())
                            .text_color(theme::text_muted())
                            .child(format!("{:.0}%", gain * 100.)),
                    )
                })
        });
        let mut row = div()
            .flex()
            .items_center()
            .w_full()
            .gap(if compact { theme::s_4() } else { theme::s_8() })
            .child(div().flex_none().child(button));
        let bar = div()
            .w_full()
            .px(if compact { theme::s_8() } else { theme::s_12() });
        if narrow {
            row = row.when(width >= theme::scaled_px(265.), |d| d.child(time));
            bar.flex()
                .flex_col()
                .when(duration > 0, |d| d.child(seek))
                .child(row.children(volume))
                .into_any_element()
        } else {
            bar.child(row.child(seek).child(time).children(volume))
                .into_any_element()
        }
    }

    fn set_volume(&self, gain: f32) -> bool {
        let gain = gain.clamp(0., 1.);
        if !gain.is_finite() || self.volume.get() == Some(gain) {
            return false;
        }
        let host = self.host.borrow();
        let Some(host) = host.as_ref() else {
            return false;
        };
        // SAFETY: apply to the current MFPlay session only, on its owning thread.
        if unsafe { host.player.SetVolume(gain) }.is_err() {
            return false;
        }
        if gain > 0. {
            self.restore_volume.set(gain);
        }
        self.volume.set(Some(gain));
        true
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

    /// The play button's icon.
    pub(crate) fn icon(&self) -> Icon {
        match self.status.get() {
            Status::Playing => Icon::Pause,
            Status::Ended => Icon::Refresh,
            _ => Icon::Play,
        }
    }

    pub(crate) fn label(&self) -> &'static str {
        match self.status.get() {
            Status::Ready | Status::Paused => "Play",
            Status::Playing => "Pause",
            Status::Ended => "Replay",
            Status::Loading => "Loading",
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

/// The player's play and mute buttons: an icon, with its name on hover.
pub(crate) fn icon_control(
    id: &'static str,
    label: &'static str,
    icon: Icon,
    action: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .a11y_button(label)
        .tooltip(crate::explorer::tooltip(label))
        .size(theme::h_ctl())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(theme::R_FULL)
        .cursor_pointer()
        .map(|d| crate::liquid_glass::hover(d, theme::R_FULL))
        .child(gpui::svg().path(icon.path()).size(theme::s_20()).text_color(theme::text()))
        .on_click(action)
}

/// A labeled button in the preview pane.
pub(crate) fn control(
    id: &'static str,
    label: &'static str,
    action: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .a11y_button(label)
        .h(theme::h_ctl_sm())
        .px(theme::s_8())
        .flex()
        .items_center()
        .justify_center()
        .rounded(theme::r_8())
        .bg(theme::card())
        .map(|d| crate::liquid_glass::hover(d, theme::r_8()))
        .text_size(theme::fs_12())
        .text_color(theme::text())
        .cursor_pointer()
        .whitespace_nowrap()
        .child(label)
        .on_click(action)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seeking_is_bounded_and_preserves_subsecond_precision() {
        assert_eq!(seek_target(0, 0.5), None);
        assert_eq!(seek_target(8, f32::NAN), None);
        assert_eq!(seek_target(8, -0.1), Some(0));
        assert_eq!(seek_target(1, 1.), Some(0));
        assert_eq!(seek_target(8, 1.2), Some(7));
        assert_eq!(seek_target(3 * TICKS_PER_SECOND, 0.125), Some(3_750_000));
    }

    #[test]
    fn polling_backoff_preserves_short_clip_motion_and_limits_long_clip_wakeups() {
        assert_eq!(clock_interval(0, 0.), Duration::from_millis(33));
        assert_eq!(
            clock_interval(30 * TICKS_PER_SECOND, 800.),
            Duration::from_millis(33)
        );
        assert_eq!(
            clock_interval(300 * TICKS_PER_SECOND, 1000.),
            Duration::from_millis(75)
        );
        assert_eq!(
            clock_interval(3600 * TICKS_PER_SECOND, 800.),
            Duration::from_millis(125)
        );
    }

    #[test]
    fn time_labels_include_hours_for_long_clips() {
        assert_eq!(timestamp(59 * TICKS_PER_SECOND), "0:59");
        assert_eq!(timestamp(3601 * TICKS_PER_SECOND), "1:00:01");
    }
}
