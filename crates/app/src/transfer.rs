//! Per-job pause gate, and the aggregate progress shown on Windows taskbar buttons.
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::App;
use parking_lot::{Condvar, Mutex};
use windows::Win32::{
    Foundation::HWND,
    System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
    UI::Shell::{
        ITaskbarList3, TBPF_INDETERMINATE, TBPF_NOPROGRESS, TBPF_NORMAL, TBPF_PAUSED, TaskbarList,
    },
};

use crate::{explorer::Explorer, op_center::Job, shell::OpProgress, workspace::Workspace};

pub(crate) struct Conflict {
    pub(crate) summary: String,
    pub(crate) replace: bool,
    pub(crate) reply: flume::Sender<Choice>,
}

pub(crate) enum Choice { Shown, KeepBoth, Skip, Replace, Windows, Cancel }

#[derive(Default)]
pub(crate) struct Control {
    pub(crate) events: std::sync::OnceLock<flume::Sender<crate::explorer::AppEvent>>,
    active: AtomicBool,
    paused: AtomicBool,
    lock: Mutex<()>,
    resume: Condvar,
}

impl Control {
    pub(crate) fn start(&self) {
        self.active.store(true, Ordering::Release);
    }

    pub(crate) fn is_active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }

    pub(crate) fn paused(&self) -> bool {
        self.paused.load(Ordering::Acquire)
    }

    fn set_paused(&self, pause: bool) {
        let _guard = self.lock.lock();
        self.paused.store(pause, Ordering::Release);
        if !pause {
            self.resume.notify_all();
        }
    }
}

impl OpProgress {
    /// Worker only. No locks or allocation on the hot path. All workers on a parallel
    /// copy share this gate and resume or cancel together without spinning.
    #[inline]
    pub(crate) fn checkpoint(&self) -> bool {
        if self.transfer.paused() {
            let mut guard = self.transfer.lock.lock();
            while self.transfer.paused() && !self.cancel.load(Ordering::Acquire) {
                self.transfer.resume.wait(&mut guard);
            }
        }
        self.cancel.load(Ordering::Acquire)
    }

    pub(crate) fn can_pause(&self) -> bool {
        self.transfer.is_active()
            && !self.queued.load(Ordering::Relaxed)
            && !self.cancel.load(Ordering::Relaxed)
    }

    pub(crate) fn pause_label(&self) -> &'static str {
        if self.transfer.paused() { "Resume" } else { "Pause" }
    }

    pub(crate) fn toggle_pause(&self) {
        if self.can_pause() {
            self.transfer.set_paused(!self.transfer.paused());
        }
    }

    pub(crate) fn request_cancel(&self) {
        self.cancel.store(true, Ordering::Release);
        self.transfer.set_paused(false);
        crate::op_queue::wake();
    }
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
enum Status {
    #[default]
    Off,
    Busy,
    Progress { percent: u32, paused: bool },
}

fn aggregate(jobs: &[Job]) -> Status {
    let mut count = 0;
    let mut sum = 0.;
    let mut all_paused = true;
    let mut unknown = false;
    for job in jobs.iter().filter(|j| j.running() && !j.queued()) {
        count += 1;
        all_paused &= job.progress.transfer.paused();
        match job.fraction() {
            Some(fraction) => sum += fraction,
            None => unknown = true,
        }
    }
    if count == 0 {
        Status::Off
    } else if unknown && !all_paused {
        Status::Busy
    } else {
        Status::Progress {
            percent: ((sum * 100. / count as f32) as u32).min(99),
            paused: all_paused,
        }
    }
}

/// Lives on GPUI's COM-initialized thread only. Never hold a window handle between ticks.
#[derive(Default)]
pub(crate) struct Taskbar {
    shown: Status,
    list: Option<ITaskbarList3>,
}

impl Taskbar {
    /// Called from the existing progress tick, so brief jobs never create COM objects.
    pub(crate) fn sync(&mut self, jobs: &[Job], cx: &mut App) {
        let wanted = aggregate(jobs);
        let changed = self.shown != wanted;
        if !changed && !matches!(wanted, Status::Progress { paused: true, .. }) {
            return;
        }
        self.shown = wanted;
        let mut any = false;
        for handle in cx.windows().into_iter().filter_map(|w| w.downcast::<Workspace>()) {
            any = true;
            if !changed {
                break;
            }
            let _ = handle.update(cx, |_, window, _| {
                if let Some(owner) = Explorer::owner_from(window) {
                    let _ = self.show(HWND(owner as *mut _), wanted);
                }
            });
        }
        if !any {
            // A resident instance can outlive every window. Never strand a paused worker.
            for job in jobs.iter().filter(|j| j.running() && j.progress.transfer.paused()) {
                job.progress.transfer.set_paused(false);
            }
        }
        if wanted == Status::Off {
            self.list = None;
        }
    }

    fn show(&mut self, window: HWND, status: Status) -> windows::core::Result<()> {
        // SAFETY: called synchronously on the window's UI apartment, with its live HWND.
        unsafe {
            let list = match self.list.as_ref() {
                Some(list) => list,
                None => {
                    let list: ITaskbarList3 =
                        CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER)?;
                    list.HrInit()?;
                    self.list.insert(list)
                }
            };
            let state = match status {
                Status::Off => TBPF_NOPROGRESS,
                Status::Busy => TBPF_INDETERMINATE,
                Status::Progress { percent, paused } => {
                    list.SetProgressValue(window, u64::from(percent), 100)?;
                    if paused { TBPF_PAUSED } else { TBPF_NORMAL }
                }
            };
            list.SetProgressState(window, state)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paused_workers_block_then_resume_or_cancel_together() {
        for cancel in [false, true] {
            let p = OpProgress::default();
            p.transfer.start();
            p.toggle_pause();
            let (tx, rx) = flume::unbounded();
            std::thread::scope(|scope| {
                for _ in 0..3 {
                    scope.spawn(|| tx.send(p.checkpoint()).unwrap());
                }
                assert!(rx.recv_timeout(std::time::Duration::from_millis(20)).is_err());
                if cancel { p.request_cancel(); } else { p.toggle_pause(); }
                for _ in 0..3 {
                    assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap(), cancel);
                }
            });
            assert!(!p.transfer.paused());
        }
    }
}
