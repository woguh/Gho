use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{
    Arc, LazyLock, Weak,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant, SystemTime};

use arke_core::{Entry, EntryKind};
use gpui::{
    AnyElement, Bounds, Context, DispatchPhase, ImageId, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, RenderImage, Rgba, SharedString, canvas, div, fill,
    point, prelude::*, px, size,
};
use parking_lot::Mutex;
use rodio::{Decoder, OutputStreamBuilder, Sink, Source};

use crate::a11y::A11yExt as _;
use crate::assets::Icon;
use crate::explorer::{Explorer, spawn_thread};
use crate::settings::SettingsStore;
use crate::theme;

const BUCKETS: usize = 512;
const CACHED_FILES: usize = 16;
const POSITION_INTERVAL: Duration = Duration::from_millis(33);
const NO_WAVEFORM: &str = "No waveform for this file";
/// How long the bars take to rise once the file has been read.
const RISE: Duration = Duration::from_millis(420);
const FEATURES: &str = "Audio preview";

#[derive(Clone, PartialEq, Eq)]
struct AudioKey {
    path: PathBuf,
    size: u64,
    modified: Option<SystemTime>,
}
impl AudioKey {
    fn new(path: PathBuf, entry: &Entry) -> Self {
        Self {
            path,
            size: entry.size,
            modified: entry.modified,
        }
    }
}

/// What the file says about itself; empty where it says nothing.
#[derive(Clone, Default)]
pub(crate) struct Tags {
    pub(crate) title: SharedString,
    pub(crate) artist: SharedString,
    pub(crate) album: SharedString,
}

#[derive(Clone, Default)]
struct Status {
    waveform: Option<Arc<Waveform>>,
    tags: Tags,
    info: SharedString,
    duration: Duration,
    position: Duration,
    ready: bool,
    playing: bool,
    muted: bool,
    volume: f32,
    message: Option<&'static str>,
}

impl Status {
    fn gain(&self) -> f32 {
        if self.muted { 0. } else { self.volume }
    }
}

struct AudioState {
    cancelled: AtomicBool,
    status: Mutex<Status>,
    seek: Mutex<Option<Duration>>,
    gain: Mutex<Option<f32>>,
    wake: flume::Sender<Command>,
    changed: flume::Sender<()>,
}

#[derive(Clone, Copy)]
enum Command {
    Toggle,
    Gain,
    Seek,
    Stop,
}

impl AudioState {
    fn stop(&self) {
        if !self.cancelled.swap(true, Ordering::AcqRel) {
            let _ = self.wake.send(Command::Stop);
            let mut state = self.status.lock();
            state.playing = false;
            state.ready = false;
            drop(state);
            self.notify();
        }
    }

    fn notify(&self) {
        let _ = self.changed.try_send(());
    }

    fn change_volume(&self, gain: f32, cx: &mut gpui::App) {
        if let Some((level, muted)) = self.set_gain(gain) {
            SettingsStore::global(cx)
                .update(cx, |store, cx| store.set_audio_volume(level, muted, cx));
        }
    }

    fn set_gain(&self, gain: f32) -> Option<(u8, bool)> {
        let mut status = self.status.lock();
        if !status.ready || !gain.is_finite() {
            return None;
        }
        let percent = (gain.clamp(0., 1.) * 100.).round() as u8;
        let gain = f32::from(percent) / 100.;
        if status.gain() == gain {
            return None;
        }
        // Dragging to zero and clicking mute have identical restore behavior.
        status.muted = percent == 0;
        if !status.muted {
            status.volume = gain;
        }
        let preference = ((status.volume * 100.).round() as u8, status.muted);
        let first = self.gain.lock().replace(gain).is_none();
        drop(status);
        if first {
            let _ = self.wake.send(Command::Gain);
        }
        self.notify();
        Some(preference)
    }

    fn jump(&self, fraction: f32) {
        if fraction.is_finite() {
            self.seek_to(|s| s.duration.mul_f64(f64::from(fraction.clamp(0., 1.))));
        }
    }

    fn skip(&self, forward: bool) {
        const STEP: Duration = Duration::from_secs(10);
        self.seek_to(|s| {
            if forward {
                s.position.saturating_add(STEP)
            } else {
                s.position.saturating_sub(STEP)
            }
        });
    }

    fn seek_to(&self, target: impl FnOnce(&Status) -> Duration) {
        let mut status = self.status.lock();
        if !status.ready || status.duration.is_zero() {
            return;
        }
        let duration =
            target(&status).min(status.duration.saturating_sub(Duration::from_micros(1)));
        if status.position == duration {
            return;
        }
        // A mouse drag can produce many events before a sound buffer is processed.
        let mut seek = self.seek.lock();
        let first = seek.is_none();
        *seek = Some(duration);
        status.position = duration;
        drop(seek);
        drop(status);
        if first {
            let _ = self.wake.send(Command::Seek);
        }
        self.notify();
    }
}

static PLAYBACK_DEVICE: Mutex<()> = Mutex::new(());
static ACTIVE: Mutex<Option<Weak<AudioState>>> = Mutex::new(None);
type Waveforms = VecDeque<(AudioKey, Arc<Waveform>)>;
static CACHE: LazyLock<Mutex<Waveforms>> = LazyLock::new(|| Mutex::new(VecDeque::new()));

pub(crate) fn supports(path: &Path, entry: &Entry) -> bool {
    entry.kind == EntryKind::File
        && !entry.is_cloud_placeholder()
        && !arke_core::remote::is_remote(path)
        && matches!(
            entry.extension(),
            "mp3" | "wav" | "flac" | "ogg" | "aac" | "m4a"
        )
}

pub(crate) struct AudioPreview {
    key: AudioKey,
    state: Arc<AudioState>,
    waveform_drag: Rc<Cell<bool>>,
    volume_drag: Rc<Cell<bool>>,
    /// The pointer over the waveform: how far in, and how wide the waveform is.
    hover: Rc<Cell<Option<(Pixels, Pixels)>>>,
    /// When the waveform took the place of the row of dots; `None` when it was there at once.
    arrived: Cell<Option<Instant>>,
    waited: Cell<bool>,
    cover_color: RefCell<Option<(ImageId, Option<Rgba>)>>,
}

impl Drop for AudioPreview {
    fn drop(&mut self) {
        self.state.stop();
    }
}

impl AudioPreview {
    pub(crate) fn is_for(&self, path: &Path, entry: &Entry) -> bool {
        self.key.path == path && self.key.size == entry.size && self.key.modified == entry.modified
    }

    pub(crate) fn start(path: PathBuf, entry: &Entry, cx: &mut Context<Explorer>) -> Self {
        let key = AudioKey::new(path, entry);
        let waveform = {
            let mut cache = CACHE.lock();
            let found = cache.iter().position(|(cached, _)| cached == &key);
            found.and_then(|ix| {
                let item = cache.remove(ix)?;
                let result = item.1.clone();
                cache.push_front(item);
                Some(result)
            })
        };
        let (wake, commands) = flume::unbounded();
        let (changed, updates) = flume::bounded(1);
        let preferences = SettingsStore::global(cx);
        let settings = &preferences.read(cx).settings;
        let state = Arc::new(AudioState {
            cancelled: AtomicBool::new(false),
            status: Mutex::new(Status {
                volume: f32::from(settings.audio_volume.clamp(1, 100)) / 100.,
                muted: settings.audio_muted || settings.audio_volume == 0,
                info: waveform
                    .as_ref()
                    .map(|w| properties(w.rate, w.channels))
                    .unwrap_or_default(),
                tags: waveform.as_ref().map(|w| w.tags.clone()).unwrap_or_default(),
                duration: waveform.as_ref().map_or(Duration::ZERO, |w| w.duration),
                waveform: waveform.clone(),
                ..Status::default()
            }),
            seek: Mutex::default(),
            gain: Mutex::default(),
            wake,
            changed,
        });
        let previous = ACTIVE.lock().replace(Arc::downgrade(&state));
        if let Some(old) = previous.and_then(|old| old.upgrade()) {
            old.stop();
        }
        let session = Arc::downgrade(&state);
        cx.spawn(async move |this, cx| {
            while updates.recv_async().await.is_ok() {
                let Some(state) = session.upgrade() else {
                    break;
                };
                if this.update(cx, |_, cx| cx.notify()).is_err()
                    || state.cancelled.load(Ordering::Acquire)
                {
                    break;
                }
            }
        })
        .detach();
        if !cfg!(test) {
            let (read_key, read_state) = (key.clone(), state.clone());
            spawn_thread("audio-playback", move || {
                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    run_playback(&read_key.path, &read_state, commands)
                }))
                .is_err()
                {
                    let mut status = read_state.status.lock();
                    status.ready = false;
                    status.playing = false;
                    status.message = Some("Audio playback stopped unexpectedly.");
                    drop(status);
                    read_state.notify();
                }
            });
        }
        if waveform.is_none() {
            let (read_key, read_state) = (key.clone(), state.clone());
            spawn_thread("audio-waveform", move || {
                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    read_waveform(read_key, read_state.clone())
                }))
                .is_err()
                {
                    read_state.status.lock().message.get_or_insert(NO_WAVEFORM);
                    read_state.notify();
                }
            });
        }
        Self {
            key,
            state,
            waveform_drag: Rc::default(),
            volume_drag: Rc::default(),
            hover: Rc::default(),
            arrived: Cell::default(),
            waited: Cell::new(waveform.is_none()),
            cover_color: RefCell::default(),
        }
    }

    pub(crate) fn toggle(&self) {
        let _ = self.state.wake.send(Command::Toggle);
    }

    /// The accent of this player: the cover's own color, or Gho's without one.
    fn color(&self, cover: Option<&RenderImage>) -> Rgba {
        let own = cover.and_then(|image| {
            let mut known = self.cover_color.borrow_mut();
            match &*known {
                Some((id, color)) if *id == image.id => *color,
                _ => {
                    let color = image.as_bytes(0).and_then(vivid_color);
                    *known = Some((image.id, color));
                    color
                }
            }
        });
        own.map_or_else(theme::signal, theme::accent_from)
    }

    /// The song's title, artist and album, then what is known about the file. Without tags the file
    /// name is the title.
    pub(crate) fn heading(&self, name: SharedString, entry: &Entry, small: bool) -> AnyElement {
        let status = self.state.status.lock().clone();
        let Tags { title, artist, album } = status.tags;
        let tagged = !title.is_empty();
        let (title, kind) = if tagged {
            (title, name)
        } else {
            (name, entry.extension().to_ascii_uppercase().into())
        };
        let row = || div().flex().min_w_0().gap(theme::s_12()).text_size(theme::fs_12());
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(theme::s_2())
            .child(
                div()
                    .id("ql-name")
                    // A long file name gets the room the artist would have had.
                    .map(|d| if tagged || small { d.truncate() } else { d.line_clamp(2) })
                    .text_size(if small { theme::fs_14() } else { theme::fs_20() })
                    .font_weight(theme::FW_STRONG)
                    .tooltip(crate::explorer::tooltip(title.clone()))
                    .child(title),
            )
            .when(!artist.is_empty() || !album.is_empty(), |d| {
                d.child(
                    row()
                        .text_size(theme::fs_13())
                        .when(!artist.is_empty(), |d| d.child(div().truncate().child(artist)))
                        .when(!album.is_empty(), |d| {
                            d.child(div().truncate().text_color(theme::text_muted()).child(album))
                        }),
                )
            })
            .child(
                row()
                    .text_color(theme::text_muted())
                    .child(div().truncate().child(kind))
                    .child(div().flex_none().child(arke_core::format::format_size(entry.size)))
                    .when(!small && !status.info.is_empty(), |d| {
                        d.child(div().flex_none().child(status.info))
                    }),
            )
            .into_any_element()
    }

    pub(crate) fn render(
        &self,
        card: gpui::Size<Pixels>,
        cover: Option<&RenderImage>,
    ) -> AnyElement {
        let status = self.state.status.lock().clone();
        let color = self.color(cover);
        let compact = card.width < theme::scaled_px(510.);
        let short = is_short(card);
        let volume = status.gain();
        let state = self.state.clone();
        let gain = crate::slider::slider_in(
            color,
            volume,
            self.volume_drag.clone(),
            Rc::new(move |gain, _, cx| state.change_volume(gain, cx)),
        );
        let elapsed = time(status.position);
        let total = if status.duration.is_zero() {
            // Not known (yet).
            String::new()
        } else {
            time(status.duration)
        };
        let seekable = status.ready && !status.duration.is_zero();
        let skip = |forward: bool| {
            let state = self.state.clone();
            let (id, label, icon) = if forward {
                ("audio-forward", "Forward 10 seconds", Icon::SkipAhead)
            } else {
                ("audio-back", "Back 10 seconds", Icon::SkipBack)
            };
            button(id, label, icon, seekable, None, move |_| state.skip(forward))
        };
        let playback = self.state.clone();
        let mute = self.state.clone();
        let transport = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(if compact { theme::s_8() } else { theme::s_16() })
            .child(skip(false))
            .child(button(
                "audio-play",
                if status.playing { "Pause" } else { "Play" },
                if status.playing {
                    Icon::Pause
                } else {
                    Icon::Play
                },
                status.ready,
                Some(color),
                move |_| {
                    let _ = playback.wake.send(Command::Toggle);
                },
            ))
            .child(skip(true));
        // Where nothing can be drawn the reason stands in for the waveform, else beside the times.
        let (stage_note, note) = match status.message {
            Some(message) if status.waveform.is_none() => (Some(message), None),
            message => (None, message),
        };
        let times = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(theme::s_6())
            // Digits of one width, so the times don't twitch as they count.
            .font_features(gpui::FontFeatures(Arc::new(vec![("tnum".to_owned(), 1)])))
            .map(|d| match note {
                Some(note) => d.child(
                    div()
                        .id("audio-note")
                        .truncate()
                        .text_color(theme::text_muted())
                        .tooltip(crate::explorer::tooltip(note))
                        .child(note),
                ),
                None if total.is_empty() => d,
                None => d
                    .child(
                        div()
                            .font_weight(theme::FW_STRONG)
                            .child(elapsed.clone()),
                    )
                    .child(div().text_color(theme::text_muted()).child(format!("/ {total}"))),
            });
        let sound = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .justify_end()
            .gap(theme::s_4())
            .child(button(
                "audio-mute",
                if status.muted { "Unmute" } else { "Mute" },
                if volume == 0. {
                    Icon::Muted
                } else {
                    Icon::Speaker
                },
                status.ready,
                None,
                move |cx| {
                    let gain = {
                        let status = mute.status.lock();
                        if status.muted { status.volume } else { 0. }
                    };
                    mute.change_volume(gain, cx);
                },
            ))
            .child(
                div()
                    .id("audio-volume")
                    .debug_selector(|| "audio-volume".into())
                    .a11y_lazy(gpui::Role::Slider, || {
                        format!("Volume {:.0}%", volume * 100.)
                    })
                    .a11y_disabled(!status.ready)
                    .occlude()
                    .min_w_0()
                    .w(theme::scaled_px(116.))
                    .child(gain.w_full()),
            );
        let controls = div().w_full().flex().flex_none().items_center();
        // Equal side columns keep play exactly centered, whatever stands beside it.
        let controls = if compact && !short {
            controls
                .flex_col()
                .gap(theme::s_4())
                .child(transport)
                .child(div().w_full().flex().items_center().child(times).child(sound))
        } else {
            controls.child(times).child(transport).child(sound)
        };
        // The time under the pointer, or under the playhead while it is dragged.
        let peek = self.hover.get().filter(|_| seekable).map(|(at, width)| {
            let half = theme::scaled_px(26.);
            let left = (at - half).min(width - half * 2.).max(px(0.));
            div()
                .absolute()
                .top_0()
                .left(left)
                .w(half * 2.)
                .py(theme::s_2())
                .flex()
                .justify_center()
                .rounded(theme::r_4())
                .bg(theme::overlay())
                .shadow(theme::elev_1())
                .text_size(theme::fs_11())
                .child(time(status.duration.mul_f64(f64::from((at / width).clamp(0., 1.)))))
        });
        if status.waveform.is_none() {
            self.waited.set(true);
        } else if self.waited.replace(false) {
            self.arrived.set(crate::motion::enabled().then(Instant::now));
        }
        theme::preview_corners(div())
            .id("quick-look-audio")
            .debug_selector(|| "quick-look-audio".into())
            .a11y_lazy(gpui::Role::Group, || FEATURES.to_owned())
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .px(pad(card))
            .pb(if short { theme::s_4() } else { theme::s_16() })
            .gap(if short { theme::s_2() } else { theme::s_12() })
            .text_size(theme::fs_13())
            .child(
                div()
                    .id("audio-waveform")
                    .debug_selector(|| "audio-waveform".into())
                    .a11y_lazy(gpui::Role::Slider, || format!("Seek, {elapsed} of {total}"))
                    .a11y_disabled(!seekable)
                    .occlude()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .when(seekable, |d| d.cursor_pointer())
                    .when(status.ready || stage_note.is_none(), |d| d.child(self.chart(&status, color)))
                    .children(peek)
                    .children(stage_note.map(|note| {
                        div()
                            .absolute()
                            .bottom_0()
                            .w_full()
                            .flex()
                            .justify_center()
                            // Without sound to show, the reason is all there is.
                            .when(!status.ready, |d| d.top_0().items_center())
                            .text_color(theme::text_muted())
                            .child(note)
                    })),
            )
            .child(controls)
            .into_any_element()
    }

    /// The waveform. Each bar is the loudest moment in its slice of the sound, with how loud that
    /// slice is as a whole drawn solid inside it.
    fn chart(&self, status: &Status, color: Rgba) -> AnyElement {
        let data = status.waveform.clone();
        let (state, drag, hover) = (self.state.clone(), self.waveform_drag.clone(), self.hover.clone());
        let ready = status.ready && !status.duration.is_zero();
        let progress = if ready {
            (status.position.as_secs_f64() / status.duration.as_secs_f64()).clamp(0., 1.) as f32
        } else {
            0.
        };
        let risen = self.arrived.get().map_or(1., |at| {
            (at.elapsed().as_secs_f32() / RISE.as_secs_f32()).min(1.)
        });
        canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                if risen < 1. {
                    window.request_animation_frame();
                }
                // Whole device pixels, so every bar and gap comes out equally wide.
                let scale = window.scale_factor();
                let snap = |v: Pixels| (f32::from(v) * scale).round().max(1.);
                let (bar, step) = (snap(theme::scaled_px(3.)), snap(theme::scaled_px(5.)));
                let count = ((f32::from(bounds.size.width) * scale + step - bar) / step) as usize;
                if count == 0 || bounds.size.height <= px(0.) {
                    return;
                }
                let (bar, step) = (px(bar / scale), px(step / scale));
                let x = px((f32::from(bounds.left()) * scale).round() / scale);
                let y = bounds.center().y;
                let width = step * count as f32 - (step - bar);
                let pointed = hover.get().filter(|_| ready).map(|(at, _)| at / width);
                let rest = theme::text();
                let shade = |c: Rgba, a: f32| Rgba { a: c.a * a, ..c };
                for ix in 0..count {
                    let (peak, body) = data.as_ref().map_or((0., 0.), |data| {
                        let level = |v: f32| (v / data.loudest).powf(0.7);
                        (level(bar_peak(&data.peaks, ix, count)), level(bar_peak(&data.body, ix, count)))
                    });
                    // Rises from the left.
                    let from = ix as f32 / count as f32;
                    let grown = ((risen * 1.6 - from * 0.6).clamp(0., 1.) - 1.).powi(3) + 1.;
                    let played = (progress * count as f32 - ix as f32).clamp(0., 1.);
                    // Between the playhead and the pointer: what a click would skip over.
                    let between = pointed.is_some_and(|to| {
                        let at = (ix as f32 + 0.5) / count as f32;
                        (at > progress) == (at < to)
                    });
                    let tone = theme::blend(rest, color, if between { 0.6 } else { played });
                    let full = if between { 0.75 } else { 0.5 + 0.5 * played };
                    for (level, strength) in [(peak, 0.42), (body, 1.)] {
                        let height = (bounds.size.height * (level * grown)).max(bar);
                        let rect = Bounds::new(
                            point(x + step * ix as f32, y - height / 2.),
                            size(bar, height),
                        );
                        window.paint_quad(
                            fill(rect, shade(tone, full * strength)).corner_radii(bar / 2.),
                        );
                    }
                }
                if !ready {
                    return;
                }
                let line = px(if drag.get() { 3. } else { 2. });
                let at = x + (width - line) * progress;
                let head = Bounds::new(
                    point(at, bounds.top()),
                    size(line, bounds.size.height),
                );
                window.paint_quad(fill(head, theme::text()).corner_radii(line / 2.));
                let point_at = {
                    let hover = hover.clone();
                    move |to: Option<Pixels>, window: &mut gpui::Window| {
                        let to = to.map(|mouse| ((mouse - x).clamp(px(0.), width), width));
                        if hover.replace(to) != to {
                            window.refresh();
                        }
                    }
                };
                let update = move |mouse: Pixels, state: &AudioState| {
                    state.jump((mouse - x) / width);
                };
                let (state_down, drag_down) = (state.clone(), drag.clone());
                window.on_mouse_event(move |event: &MouseDownEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble
                        && event.button == MouseButton::Left
                        && bounds.contains(&event.position)
                    {
                        drag_down.set(true);
                        update(event.position.x, &state_down);
                        cx.stop_propagation();
                    }
                });
                let (state_move, drag_move) = (state.clone(), drag.clone());
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble {
                        return;
                    }
                    let over = drag_move.get() || bounds.contains(&event.position);
                    point_at(over.then_some(event.position.x), window);
                    if drag_move.get() {
                        if event.pressed_button == Some(MouseButton::Left) {
                            update(event.position.x, &state_move);
                            cx.stop_propagation();
                        } else {
                            drag_move.set(false);
                        }
                    }
                });
                let drag_up = drag.clone();
                let state_up = state;
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble
                        && event.button == MouseButton::Left
                        && drag_up.replace(false)
                    {
                        update(event.position.x, &state_up);
                        cx.stop_propagation();
                    }
                });
            },
        )
        .size_full()
        .into_any_element()
    }
}

/// Too little height for a large cover and two rows of controls.
pub(crate) fn is_short(card: gpui::Size<Pixels>) -> bool {
    card.height < theme::scaled_px(230.)
}

/// The space at both sides of the player, the same above and below the waveform.
pub(crate) fn pad(card: gpui::Size<Pixels>) -> Pixels {
    if card.width < theme::scaled_px(510.) { theme::s_12() } else { theme::s_24() }
}

/// The color that stands out most in a cover (BGRA pixels), or `None` for one that is all grey.
fn vivid_color(pixels: &[u8]) -> Option<Rgba> {
    // Red, green, blue and weight for each of twelve hues.
    let mut hues = [[0_f32; 4]; 12];
    let mut seen = 0_f32;
    for pixel in pixels.chunks_exact(4).step_by(3) {
        let [b, g, r] = [pixel[0], pixel[1], pixel[2]].map(|v| f32::from(v) / 255.);
        let (max, min) = (r.max(g).max(b), r.min(g).min(b));
        let chroma = max - min;
        seen += 1.;
        if chroma < 0.15 {
            continue;
        }
        let hue = if max == r {
            ((g - b) / chroma).rem_euclid(6.)
        } else if max == g {
            (b - r) / chroma + 2.
        } else {
            (r - g) / chroma + 4.
        };
        // A small bright shape counts for more than a large dull ground.
        let weight = chroma * chroma;
        let slot = &mut hues[(hue * 2.) as usize % 12];
        for (sum, value) in slot.iter_mut().zip([r, g, b, 1.]) {
            *sum += value * weight;
        }
    }
    let [r, g, b, weight] = hues.into_iter().max_by(|a, b| a[3].total_cmp(&b[3]))?;
    (weight > seen * 0.01).then(|| Rgba { r: r / weight, g: g / weight, b: b / weight, a: 1. })
}

fn properties(rate: u32, channels: u16) -> SharedString {
    let channels = match channels {
        1 => "mono".to_owned(),
        2 => "stereo".to_owned(),
        n => format!("{n} channels"),
    };
    format!("{} kHz {channels}", f64::from(rate) / 1000.).into()
}

fn button(
    id: &'static str,
    label: &'static str,
    icon: Icon,
    enabled: bool,
    primary: Option<Rgba>,
    activate: impl Fn(&mut gpui::App) + 'static,
) -> AnyElement {
    let color = primary.map_or_else(theme::text, theme::on_color);
    let fill = primary;
    let primary = primary.is_some();
    div()
        .id(id)
        .debug_selector(move || id.into())
        .a11y_button(label)
        .a11y_disabled(!enabled)
        .tooltip(crate::explorer::tooltip(label))
        .size(if primary {
            theme::scaled_px(42.)
        } else {
            theme::h_ctl()
        })
        .rounded(theme::R_FULL)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .when_some(fill, |d, fill| d.bg(fill))
        .child(
            gpui::svg()
                .path(icon.path())
                .size(if primary {
                    theme::s_20()
                } else {
                    theme::scaled_px(22.)
                })
                .text_color(color),
        )
        .when(enabled, |d| {
            d.cursor_pointer()
                .when(primary, |d| d.hover(|s| s.opacity(0.9)))
                .when(!primary, |d| d.hover(|s| s.bg(theme::wash_strong())))
                .active(|s| s.opacity(0.72))
                .on_click(move |_, _, cx| activate(cx))
        })
        .when(!enabled, |d| d.opacity(0.48))
        .into_any_element()
}

pub(crate) fn time(value: Duration) -> String {
    let s = value.as_secs();
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

// Reduce to the available pixels without dropping a transient between bars.
fn bar_peak(peaks: &[f32], ix: usize, count: usize) -> f32 {
    let start = ix * peaks.len() / count;
    // A short sound has fewer slices than there are bars.
    let end = ((ix + 1) * peaks.len() / count).max(start + 1);
    peaks[start..end].iter().copied().fold(0., f32::max)
}

fn run_playback(path: &Path, state: &AudioState, commands: flume::Receiver<Command>) {
    // The preceding preview stops before we open another device stream.
    let _active_device = PLAYBACK_DEVICE.lock();
    if state.cancelled.load(Ordering::Acquire) {
        return;
    }
    let opened = (|| {
        let decoder = File::open(path)
            .ok()
            .and_then(|file| Decoder::try_from(file).ok())
            .ok_or("Gho can't play this file. Try opening it in another app.")?;
        let mut output = OutputStreamBuilder::open_default_stream()
            .map_err(|_| "Nothing to play on. Check your speakers or headphones.")?;
        output.log_on_drop(false);
        let sink = Sink::connect_new(output.mixer());
        Ok((decoder, output, sink))
    })();
    let (decoder, _output, sink) = match opened {
        Ok(opened) => opened,
        Err(message) => {
            if !state.cancelled.load(Ordering::Acquire) {
                let message: &'static str = message;
                state.status.lock().message = Some(message);
                state.notify();
            }
            return;
        }
    };
    {
        let mut status = state.status.lock();
        status.duration = status
            .waveform
            .as_ref()
            .map(|w| w.duration)
            .or_else(|| decoder.total_duration())
            .unwrap_or_default();
        status.info = properties(decoder.sample_rate(), decoder.channels());
        status.ready = true;
        status.playing = true;
        sink.set_volume(status.gain());
    }
    if state.cancelled.load(Ordering::Acquire) {
        return;
    }
    sink.append(decoder);
    state.notify();
    while !state.cancelled.load(Ordering::Acquire) {
        let playing = state.status.lock().playing;
        let received = if playing {
            commands.recv_timeout(POSITION_INTERVAL)
        } else {
            commands
                .recv()
                .map_err(|_| flume::RecvTimeoutError::Disconnected)
        };
        match received {
            Ok(Command::Stop) | Err(flume::RecvTimeoutError::Disconnected) => break,
            Ok(Command::Toggle) => {
                if sink.empty()
                    && let Some(source) = File::open(path)
                        .ok()
                        .and_then(|file| Decoder::try_from(file).ok())
                {
                    sink.append(source);
                    sink.play();
                    state.status.lock().playing = true;
                } else if playing {
                    sink.pause();
                    state.status.lock().playing = false;
                } else {
                    sink.play();
                    state.status.lock().playing = true;
                }
            }
            Ok(Command::Seek) => {
                let requested = state.seek.lock().take();
                if let Some(to) = requested {
                    if sink.empty()
                        && let Some(source) = File::open(path)
                            .ok()
                            .and_then(|file| Decoder::try_from(file).ok())
                    {
                        sink.append(source);
                        if !playing {
                            sink.pause();
                        }
                    }
                    let result = sink.try_seek(to);
                    let mut status = state.status.lock();
                    if state.seek.lock().is_some() {
                        continue;
                    }
                    status.position = if result.is_ok() { to } else { sink.get_pos() };
                    status.message = result
                        .err()
                        .map(|_| "Seeking is unavailable for this audio stream.");
                }
            }
            Ok(Command::Gain) => {
                if let Some(gain) = state.gain.lock().take() {
                    sink.set_volume(gain);
                }
            }
            Err(flume::RecvTimeoutError::Timeout) => {
                let mut status = state.status.lock();
                if state.seek.lock().is_some() {
                    continue;
                }
                let previous = status.position;
                status.position = sink.get_pos();
                if sink.empty() {
                    status.playing = false;
                    status.position = status.duration;
                } else if status.position == previous {
                    continue;
                }
            }
        }
        state.notify();
    }
    sink.stop();
}

struct Waveform {
    /// The loudest moment in each slice.
    peaks: Vec<f32>,
    /// How loud each slice is as a whole (root mean square).
    body: Vec<f32>,
    loudest: f32,
    tags: Tags,
    duration: Duration,
    rate: u32,
    channels: u16,
}

fn read_waveform(key: AudioKey, state: Arc<AudioState>) {
    let tags = crate::win::audio_tags(&key.path);
    state.status.lock().tags = tags.clone();
    state.notify();
    let Some(mut wave) = File::open(&key.path)
        .ok()
        .and_then(|file| Decoder::try_from(file).ok())
        .and_then(|source| waveform(source, &state.cancelled))
    else {
        if !state.cancelled.load(Ordering::Acquire) {
            // Why it won't play, when that is known, says more.
            state.status.lock().message.get_or_insert(NO_WAVEFORM);
            state.notify();
        }
        return;
    };
    wave.tags = tags;
    let wave = Arc::new(wave);
    if state.cancelled.load(Ordering::Acquire) {
        return;
    }
    {
        let mut cache = CACHE.lock();
        cache.retain(|(existing, _)| existing != &key);
        cache.push_front((key, wave.clone()));
        cache.truncate(CACHED_FILES);
    }
    let mut status = state.status.lock();
    // Prefer the measured sample count to a compressed stream’s estimated duration.
    status.duration = wave.duration;
    if status.info.is_empty() {
        status.info = properties(wave.rate, wave.channels);
    }
    status.waveform = Some(wave);
    drop(status);
    state.notify();
}

fn waveform(source: impl Source, cancelled: &AtomicBool) -> Option<Waveform> {
    let rate = source.sample_rate();
    let channels = source.channels();
    let mut peaks = [0.0_f32; BUCKETS];
    // Sums of squares until the end.
    let mut body = [0.0_f32; BUCKETS];
    let mut power = 0.0_f32;
    let mut width = 64 * u64::from(channels).max(1);
    let mut count = 0_u64;
    let mut remaining = width;
    let mut peak = 0.0_f32;
    let mut bucket = 0;
    for sample in source {
        if count % 4096 == 0 && cancelled.load(Ordering::Acquire) {
            return None;
        }
        if remaining == 0 {
            peaks[bucket] = peak;
            body[bucket] = power;
            peak = 0.;
            power = 0.;
            bucket += 1;
            if bucket == BUCKETS {
                for bucket in 0..BUCKETS / 2 {
                    peaks[bucket] = peaks[bucket * 2].max(peaks[bucket * 2 + 1]);
                    body[bucket] = body[bucket * 2] + body[bucket * 2 + 1];
                }
                peaks[BUCKETS / 2..].fill(0.);
                body[BUCKETS / 2..].fill(0.);
                width *= 2;
                bucket = BUCKETS / 2;
            }
            remaining = width;
        }
        remaining -= 1;
        if sample.is_finite() {
            peak = peak.max(sample.abs());
            power += sample * sample;
        }
        count += 1;
    }
    peaks[bucket] = peak;
    body[bucket] = power;
    let last = width - remaining;
    if count == 0 || cancelled.load(Ordering::Acquire) {
        return None;
    }
    let used = bucket + 1;
    let duration =
        Duration::from_secs_f64(count as f64 / (f64::from(rate) * f64::from(channels)).max(1.));
    let peaks: Vec<f32> = peaks[..used].iter().map(|p| p.min(1.)).collect();
    // The last slice is rarely full.
    let samples = |ix| if ix == bucket { last } else { width }.max(1) as f32;
    let body = body[..used]
        .iter()
        .zip(&peaks)
        .enumerate()
        .map(|(ix, (sum, peak))| (sum / samples(ix)).sqrt().min(*peak))
        .collect();
    Some(Waveform {
        // Quiet recordings fill the height too; silence stays flat.
        loudest: peaks.iter().copied().fold(0.02, f32::max),
        peaks,
        body,
        tags: Tags::default(),
        duration,
        rate,
        channels,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rodio::buffer::SamplesBuffer;
    #[test]
    fn narrow_waveform_keeps_every_transient() {
        let peaks = [0.1, 0.8, 0.2, 0.3, 0.9];
        assert_eq!(bar_peak(&peaks, 0, 2), 0.8);
        assert_eq!(bar_peak(&peaks, 1, 2), 0.9);
        assert_eq!(bar_peak(&peaks, 0, 1), 0.9);
    }

    #[test]
    fn rapid_input_coalesces_and_shows_latest_request() {
        let (wake, commands) = flume::unbounded();
        let (changed, updates) = flume::bounded(1);
        let state = AudioState {
            cancelled: AtomicBool::new(false),
            status: Mutex::new(Status {
                ready: true,
                muted: true,
                duration: Duration::from_secs(100),
                ..Status::default()
            }),
            seek: Mutex::default(),
            gain: Mutex::default(),
            wake,
            changed,
        };
        assert_eq!(state.set_gain(0.374), Some((37, false)));
        assert_eq!(state.set_gain(0.37), None);
        assert_eq!(state.set_gain(0.), Some((37, true)));
        assert_eq!(state.status.lock().gain(), 0.);
        let restore = state.status.lock().volume;
        assert_eq!(state.set_gain(restore), Some((37, false)));
        for i in 1..=1000 {
            state.set_gain(i as f32 / 1000.);
            state.jump(i as f32 / 1000.);
        }
        state.skip(false);
        assert_eq!(
            state.status.lock().position,
            Duration::from_micros(89_999_999)
        );
        state.jump(0.02);
        state.skip(false);
        assert_eq!(state.status.lock().position, Duration::ZERO);
        state.skip(true);
        assert_eq!(state.status.lock().position, Duration::from_secs(10));
        state.jump(0.99);
        state.skip(true);
        state.jump(f32::NAN);
        state.set_gain(f32::NAN);
        assert_eq!(commands.len(), 2);
        assert_eq!(updates.len(), 1);
        assert_eq!(*state.gain.lock(), Some(1.));
        let status = state.status.lock();
        assert!(!status.muted);
        assert_eq!(status.position, Duration::from_micros(99_999_999));
        assert_eq!(*state.seek.lock(), Some(status.position));
    }

    #[test]
    fn a_short_sound_fills_every_bar() {
        let peaks = [0.4, 0.6];
        assert_eq!([0, 1, 2, 3].map(|ix| bar_peak(&peaks, ix, 4)), [0.4, 0.4, 0.6, 0.6]);
    }

    #[test]
    fn the_solid_part_is_the_average_loudness_of_each_slice() {
        // Loud then quiet, long enough for slices to be merged; one lone spike in the quiet half.
        let mut samples = vec![0.5; 100_000];
        samples.extend(vec![0.1; 100_000]);
        samples[150_000] = 0.9;
        let wave = waveform(SamplesBuffer::new(1, 10_000, samples), &AtomicBool::new(false)).unwrap();
        assert_eq!(wave.peaks.len(), wave.body.len());
        assert_eq!(wave.loudest, 0.9);
        assert!((wave.body[0] - 0.5).abs() < 0.01);
        assert!((wave.body.last().unwrap() - 0.1).abs() < 0.01);
        assert!(wave.body.iter().zip(&wave.peaks).all(|(body, peak)| body <= peak));
    }

    #[test]
    fn a_cover_gives_its_brightest_hue_and_a_grey_one_none() {
        let mut navy_with_orange = [83, 43, 29, 255].repeat(700);
        navy_with_orange.extend([69, 122, 255, 255].repeat(300));
        let color = vivid_color(&navy_with_orange).unwrap();
        assert!(color.r > 0.95 && color.b < 0.35);
        assert!(vivid_color(&[120, 122, 121, 255].repeat(500)).is_none());
    }

    #[test]
    fn cancelled_decoding_does_not_produce_a_waveform() {
        assert!(
            waveform(
                SamplesBuffer::new(1, 10_000, vec![0.2; 4096]),
                &AtomicBool::new(true)
            )
            .is_none()
        );
    }
}

#[cfg(test)]
mod device_validation {
    use super::*;
    use std::io::Write as _;
    use std::time::Instant;

    #[test]
    #[ignore = "requires a Windows audio output endpoint"]
    fn windows_output_can_play_seek_pause_and_release() {
        let stamp = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "gho-audio-probe-{}-{stamp}.wav",
            std::process::id()
        ));
        struct Scratch(PathBuf);
        impl Drop for Scratch {
            fn drop(&mut self) {
                let _ = std::fs::remove_file(&self.0);
            }
        }
        let mut file = File::options()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        let _scratch = Scratch(path.clone());
        let rate = 8000_u32;
        let bytes = rate * 2 * 2;
        let mut header = Vec::new();
        header.extend_from_slice(b"RIFF");
        header.extend_from_slice(&(36 + bytes).to_le_bytes());
        header.extend_from_slice(b"WAVEfmt ");
        header.extend_from_slice(&16_u32.to_le_bytes());
        header.extend_from_slice(&1_u16.to_le_bytes());
        header.extend_from_slice(&1_u16.to_le_bytes());
        header.extend_from_slice(&rate.to_le_bytes());
        header.extend_from_slice(&(rate * 2).to_le_bytes());
        header.extend_from_slice(&2_u16.to_le_bytes());
        header.extend_from_slice(&16_u16.to_le_bytes());
        header.extend_from_slice(b"data");
        header.extend_from_slice(&bytes.to_le_bytes());
        file.write_all(&header).unwrap();
        file.write_all(&vec![0; bytes as usize]).unwrap();
        drop(file);
        let (wake, commands) = flume::unbounded();
        let (changed, updates) = flume::bounded(1);
        let state = Arc::new(AudioState {
            cancelled: AtomicBool::new(false),
            status: Mutex::new(Status {
                volume: 0.,
                ..Status::default()
            }),
            seek: Mutex::default(),
            gain: Mutex::default(),
            wake,
            changed,
        });
        let worker = {
            let state = state.clone();
            std::thread::spawn(move || run_playback(&path, &state, commands))
        };
        let wait_when = |predicate: &dyn Fn(&Status) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let status = state.status.lock().clone();
                if predicate(&status) {
                    return Ok::<(), &'static str>(());
                }
                if let Some(message) = status.message {
                    return Err(message);
                }
                if Instant::now() >= deadline {
                    return Err("Audio output timed out");
                }
                let _ = updates.recv_timeout(Duration::from_millis(60));
            }
        };
        let result =
            wait_when(&|status| status.ready && status.position >= Duration::from_millis(40))
                .and_then(|()| {
                    state.wake.send(Command::Toggle).unwrap();
                    wait_when(&|status| !status.playing)?;
                    state.jump(0.7);
                    wait_when(&|status| status.position >= Duration::from_secs_f32(1.39))?;
                    state.wake.send(Command::Toggle).unwrap();
                    wait_when(&|status| {
                        status.playing && status.position > Duration::from_secs_f32(1.41)
                    })
                });
        state.stop();
        worker.join().unwrap();
        result.unwrap();
        assert!(!state.status.lock().ready);
    }
}
