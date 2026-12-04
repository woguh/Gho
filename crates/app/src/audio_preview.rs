use std::cell::Cell;
use std::collections::VecDeque;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{
    Arc, LazyLock, Weak,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, SystemTime};

use arke_core::{Entry, EntryKind};
use gpui::{
    AnyElement, Bounds, Context, DispatchPhase, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, canvas, div, fill, point, prelude::*, px, size,
};
use parking_lot::Mutex;
use rodio::{Decoder, OutputStreamBuilder, Sink, Source};

use crate::a11y::A11yExt as _;
use crate::explorer::{Explorer, spawn_thread};
use crate::theme;

const BUCKETS: usize = 512;
const CACHED_FILES: usize = 16;
const POSITION_INTERVAL: Duration = Duration::from_millis(33);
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

#[derive(Clone, Default)]
struct Status {
    waveform: Option<Arc<Waveform>>,
    rate: u32,
    channels: u16,
    duration: Duration,
    position: Duration,
    ready: bool,
    playing: bool,
    muted: bool,
    volume: f32,
    message: Option<&'static str>,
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
    Mute,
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

    fn jump(&self, fraction: f32) {
        let mut status = self.status.lock();
        if !status.ready || status.duration.is_zero() {
            return;
        }
        let duration = status.duration.mul_f32(fraction.clamp(0., 0.9999));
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
        let state = Arc::new(AudioState {
            cancelled: AtomicBool::new(false),
            status: Mutex::new(Status {
                volume: 0.8,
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
                    read_state.status.lock().message = Some("Unable to read the audio waveform.");
                    read_state.notify();
                }
            });
        }
        Self {
            key,
            state,
            waveform_drag: Rc::default(),
            volume_drag: Rc::default(),
        }
    }

    pub(crate) fn toggle(&self) {
        let _ = self.state.wake.send(Command::Toggle);
    }

    pub(crate) fn render(&self) -> AnyElement {
        let status = self.state.status.lock().clone();
        let title = self
            .key
            .path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let ext = self
            .key
            .path
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_uppercase();
        let info = if status.rate == 0 {
            ext
        } else {
            let channels = match status.channels {
                1 => "Mono".to_owned(),
                2 => "Stereo".to_owned(),
                n => format!("{n} channels"),
            };
            format!("{ext}  ·  {} Hz  ·  {channels}", status.rate)
        };
        let wave = chart(
            self.state.clone(),
            self.waveform_drag.clone(),
            &status,
            true,
        );
        let volume = chart(self.state.clone(), self.volume_drag.clone(), &status, false);
        div()
            .id("quick-look-audio")
            .debug_selector(|| "quick-look-audio".into())
            .a11y_lazy(gpui::Role::Group, || FEATURES.to_owned())
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .justify_center()
            .gap(theme::s_12())
            .bg(theme::paper())
            .px(theme::s_24())
            .py(theme::s_12())
            .child(
                div()
                    .text_size(theme::fs_24())
                    .font_weight(theme::FW_STRONG)
                    .truncate()
                    .child(title),
            )
            .child(
                div()
                    .text_size(theme::fs_12())
                    .text_color(theme::text_muted())
                    .child(info),
            )
            .child(
                div()
                    .id("audio-waveform")
                    .flex_1()
                    .min_h_0()
                    .occlude()
                    .relative()
                    .rounded(theme::r_8())
                    .overflow_hidden()
                    .bg(theme::card())
                    .when(status.ready, |d| d.cursor_pointer())
                    .child(wave)
                    .when(status.waveform.is_none(), |d| {
                        d.child(
                            div()
                                .absolute()
                                .top_0()
                                .left_0()
                                .size_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_color(theme::text_muted())
                                .child(status.message.unwrap_or("Reading waveform…")),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(theme::s_8())
                    .min_w_0()
                    .child(button(
                        "audio-play",
                        if status.playing { "Pause" } else { "Play" },
                        &self.state,
                        Command::Toggle,
                        status.ready,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(theme::fs_12())
                            .text_color(theme::text_muted())
                            .child(format!(
                                "{} / {}",
                                time(status.position),
                                time(status.duration)
                            )),
                    )
                    .child(button(
                        "audio-mute",
                        if status.muted { "Unmute" } else { "Mute" },
                        &self.state,
                        Command::Mute,
                        status.ready,
                    ))
                    .child(
                        div()
                            .id("audio-volume")
                            .flex_none()
                            .w(theme::scaled_px(84.))
                            .h(theme::h_ctl_sm())
                            .a11y_lazy(gpui::Role::Group, || "Volume".into())
                            .cursor_pointer()
                            .occlude()
                            .child(volume),
                    ),
            )
            .when(status.waveform.is_some(), |d| {
                d.children(status.message.map(|text| {
                    div()
                        .text_size(theme::fs_12())
                        .text_color(theme::text_muted())
                        .child(text)
                }))
            })
            .into_any_element()
    }
}

fn button(
    id: &'static str,
    label: &'static str,
    state: &Arc<AudioState>,
    cmd: Command,
    enabled: bool,
) -> AnyElement {
    let state = state.clone();
    div()
        .id(id)
        .a11y_button(label)
        .h(theme::h_ctl_sm())
        .px(theme::s_8())
        .rounded(theme::r_8())
        .flex()
        .items_center()
        .justify_center()
        .bg(theme::card())
        .child(label)
        .when(enabled, |d| {
            d.cursor_pointer()
                .hover(|d| d.bg(theme::wash()))
                .on_click(move |_, _, _| {
                    let _ = state.wake.send(cmd);
                })
        })
        .when(!enabled, |d| d.text_color(theme::text_muted()))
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

fn chart(
    state: Arc<AudioState>,
    drag: Rc<Cell<bool>>,
    status: &Status,
    waveform: bool,
) -> AnyElement {
    let data = status.waveform.clone();
    let ready = status.ready;
    let progress = if waveform {
        if status.duration.is_zero() {
            0.
        } else {
            (status.position.as_secs_f64() / status.duration.as_secs_f64()) as f32
        }
    } else if status.muted {
        0.
    } else {
        status.volume
    };
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let x = bounds.left();
            let y = bounds.center().y;
            let width = bounds.size.width;
            let track_height = px(4.);
            if waveform {
                if let Some(data) = &data {
                    let step = width / data.peaks.len().max(1) as f32;
                    let bar = (step * 0.62).clamp(px(1.), px(3.));
                    for (ix, peak) in data.peaks.iter().enumerate() {
                        let center = step * (ix as f32 + 0.5);
                        let height =
                            (bounds.size.height * (peak.sqrt().min(1.) * 0.79)).max(px(2.));
                        let color = if center <= width * progress {
                            theme::signal()
                        } else {
                            theme::text_subtle()
                        };
                        let bar_bounds = Bounds::new(
                            point(x + center - bar / 2., y - height / 2.),
                            size(bar, height),
                        );
                        window.paint_quad(fill(bar_bounds, color).corner_radii(bar / 2.));
                    }
                    if ready {
                        let cursor = Bounds::new(
                            point(x + width * progress.clamp(0., 1.) - px(1.), bounds.top()),
                            size(px(2.), bounds.size.height),
                        );
                        window.paint_quad(fill(cursor, theme::signal()).corner_radii(px(1.)));
                    }
                }
            } else {
                let origin = point(x, y - track_height / 2.);
                window.paint_quad(
                    fill(
                        Bounds::new(origin, size(width, track_height)),
                        theme::line_strong(),
                    )
                    .corner_radii(px(2.)),
                );
                window.paint_quad(
                    fill(
                        Bounds::new(origin, size(width * progress, track_height)),
                        theme::signal(),
                    )
                    .corner_radii(px(2.)),
                );
            }
            if !ready {
                return;
            }
            let update = move |mouse: Pixels, state: &AudioState| {
                let fraction = (f32::from(mouse - x) / f32::from(width).max(1.)).clamp(0., 1.);
                if waveform {
                    state.jump(fraction);
                } else {
                    let first = state.gain.lock().replace(fraction).is_none();
                    if first {
                        let _ = state.wake.send(Command::Gain);
                    }
                }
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
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Bubble && drag_move.get() {
                    if event.pressed_button == Some(MouseButton::Left) {
                        update(event.position.x, &state_move);
                        cx.stop_propagation();
                    } else {
                        drag_move.set(false);
                    }
                }
            });
            let drag_up = drag.clone();
            let state_up = state.clone();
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

fn run_playback(path: &Path, state: &AudioState, commands: flume::Receiver<Command>) {
    // The preceding preview stops before we open another device stream.
    let _active_device = PLAYBACK_DEVICE.lock();
    if state.cancelled.load(Ordering::Acquire) {
        return;
    }
    let opened = (|| {
        let decoder = Decoder::try_from(File::open(path).ok()?).ok()?;
        if state.cancelled.load(Ordering::Acquire) {
            return None;
        }
        let mut output = OutputStreamBuilder::open_default_stream().ok()?;
        output.log_on_drop(false);
        let sink = Sink::connect_new(output.mixer());
        Some((decoder, output, sink))
    })();
    let Some((decoder, _output, sink)) = opened else {
        if !state.cancelled.load(Ordering::Acquire) {
            state.status.lock().message =
                Some("Audio playback is unavailable for this file or output device.");
            state.notify();
        }
        return;
    };
    {
        let mut status = state.status.lock();
        status.duration = decoder.total_duration().unwrap_or_default().max(
            status
                .waveform
                .as_ref()
                .map_or(Duration::ZERO, |w| w.duration),
        );
        status.rate = decoder.sample_rate();
        status.channels = decoder.channels();
        status.ready = true;
        status.playing = true;
        sink.set_volume(status.volume);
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
                    status.position = if result.is_ok() { to } else { sink.get_pos() };
                    status.message = result
                        .err()
                        .map(|_| "Seeking is unavailable for this audio stream.");
                }
            }
            Ok(Command::Gain) => {
                if let Some(gain) = state.gain.lock().take() {
                    let mut status = state.status.lock();
                    status.volume = gain;
                    status.muted = false;
                    sink.set_volume(gain);
                }
            }
            Ok(Command::Mute) => {
                let mut status = state.status.lock();
                status.muted = !status.muted;
                sink.set_volume(if status.muted { 0. } else { status.volume });
            }
            Err(flume::RecvTimeoutError::Timeout) => {
                let mut status = state.status.lock();
                if state.seek.lock().is_none() {
                    status.position = sink.get_pos();
                }
                if sink.empty() {
                    status.playing = false;
                    status.position = status.duration;
                }
            }
        }
        state.notify();
    }
    sink.stop();
}

struct Waveform {
    peaks: Vec<f32>,
    duration: Duration,
    rate: u32,
    channels: u16,
}

fn read_waveform(key: AudioKey, state: Arc<AudioState>) {
    let Some(wave) = File::open(&key.path)
        .ok()
        .and_then(|file| Decoder::try_from(file).ok())
        .and_then(|source| waveform(source, &state.cancelled))
    else {
        if !state.cancelled.load(Ordering::Acquire) {
            state.status.lock().message = Some("Unable to read the audio waveform.");
            state.notify();
        }
        return;
    };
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
    if status.duration.is_zero() {
        status.duration = wave.duration;
    }
    if status.rate == 0 {
        status.rate = wave.rate;
        status.channels = wave.channels;
    }
    status.waveform = Some(wave);
    drop(status);
    state.notify();
}

fn waveform(source: impl Source, cancelled: &AtomicBool) -> Option<Waveform> {
    let rate = source.sample_rate();
    let channels = source.channels();
    let mut peaks = [0.0_f32; BUCKETS];
    let mut width = 64 * u64::from(channels).max(1);
    let mut count = 0_u64;
    for sample in source {
        if count % 4096 == 0 && cancelled.load(Ordering::Acquire) {
            return None;
        }
        if count / width >= BUCKETS as u64 {
            for bucket in 0..BUCKETS / 2 {
                peaks[bucket] = peaks[bucket * 2].max(peaks[bucket * 2 + 1]);
            }
            peaks[BUCKETS / 2..].fill(0.);
            width *= 2;
        }
        let bucket = (count / width) as usize;
        if sample.is_finite() {
            peaks[bucket] = peaks[bucket].max(sample.abs().min(1.));
        }
        count += 1;
    }
    if count == 0 || cancelled.load(Ordering::Acquire) {
        return None;
    }
    let used = count.div_ceil(width) as usize;
    let duration =
        Duration::from_secs_f64(count as f64 / (f64::from(rate) * f64::from(channels)).max(1.));
    Some(Waveform {
        peaks: peaks[..used].to_vec(),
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
    fn waveform_is_bounded_keeps_endpoints_and_uses_real_samples() {
        let mut samples = vec![0.0_f32; 100_000];
        samples[1] = -0.75;
        samples[99_999] = 0.25;
        let wave = waveform(
            SamplesBuffer::new(1, 10_000, samples),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert!(wave.peaks.len() <= BUCKETS);
        assert_eq!(wave.peaks[0], 0.75);
        assert_eq!(*wave.peaks.last().unwrap(), 0.25);
        assert_eq!(wave.duration, Duration::from_secs(10));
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
