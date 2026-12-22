//! Background load queue that favors visible items (shared by thumbnails and system icons).
//!
//! - Each frame the UI calls [`Loader::set_wanted`] with what it needs, in priority order
//!   (visible first). Requests no longer wanted are dropped from the queue, so we never
//!   decode images that have scrolled away.
//! - Several workers, so one stuck item (e.g. a file on a dead drive) doesn't block the rest.
//!   They start when there is work for them and leave after [`IDLE`] without any, taking their
//!   stacks and decoders along: a window with nothing to load has none.
//! - Items in progress are not queued again. `work` delivers results itself (usually a channel).
//! - Items done but not yet received by the UI are not queued again either; the UI calls
//!   [`Loader::acknowledge`] once it takes them. Otherwise a wanted-list change in between
//!   would do the same item twice.

use parking_lot::{Condvar, Mutex};
use std::collections::{HashSet, VecDeque};
use std::hash::Hash;
use std::sync::Arc;
use std::time::Duration;

/// How long a worker waits for more before it leaves. Longer than a pause while scrolling.
#[cfg(not(test))]
const IDLE: Duration = Duration::from_secs(20);
#[cfg(test)]
const IDLE: Duration = Duration::from_millis(150);

struct State<K> {
    queue: VecDeque<K>,
    /// Reserved from dispatch until the UI takes the result, even if it
    /// receives the message before the worker returns.
    pending: HashSet<K>,
    /// Running worker threads, and how many of them wait for work.
    workers: usize,
    waiting: usize,
    /// Workers ever started, for their names.
    started: usize,
    shutdown: bool,
}

type Start<K> = dyn Fn(Arc<Shared<K>>, usize) -> std::io::Result<()> + Send + Sync;

struct Shared<K> {
    state: Mutex<State<K>>,
    ready: Condvar,
    /// Most workers at a time.
    most: usize,
    /// Starts a worker thread with this number.
    start: Box<Start<K>>,
}

impl<K> Shared<K> {
    /// Starts one more worker if there is more work than workers waiting for it. That worker does
    /// the same once it has its first item, so the UI thread never starts more than one.
    fn grow(self: &Arc<Self>) {
        let number = {
            let mut state = self.state.lock();
            if state.shutdown
                || state.queue.len() <= state.waiting
                || state.workers >= self.most
            {
                return;
            }
            state.workers += 1;
            state.started += 1;
            state.started - 1
        };
        if let Err(err) = (self.start)(Arc::clone(self), number) {
            self.state.lock().workers -= 1;
            log::error!("failed to spawn a loader thread: {err}");
        }
    }
}

/// Priority load queue served by a pool of worker threads; dropping it stops the workers.
pub struct Loader<K> {
    shared: Arc<Shared<K>>,
}

impl<K> Loader<K>
where
    K: Clone + Eq + Hash + Send + 'static,
{
    /// Uses up to `threads` workers. `work` runs on a background thread and may block.
    pub fn new(name: &str, threads: usize, work: impl Fn(&K) + Send + Sync + 'static) -> Self {
        Self::with_worker_state(name, threads, move |_: &(), key| work(key))
    }

    /// State is constructed and dropped inside each worker, so thread-affine
    /// resources can be reused without locks or thread-local destructors.
    pub fn with_worker_state<S: Default + 'static>(
        name: &str,
        threads: usize,
        work: impl Fn(&S, &K) + Send + Sync + 'static,
    ) -> Self {
        let name = name.to_owned();
        let work = Arc::new(work);
        let start = move |shared: Arc<Shared<K>>, number: usize| {
            let work = Arc::clone(&work);
            std::thread::Builder::new()
                .name(format!("{name}-{number}"))
                .spawn(move || {
                    let state = S::default();
                    worker(&shared, &|key| work(&state, key));
                })
                .map(|_| ())
        };
        Self {
            shared: Arc::new(Shared {
                state: Mutex::new(State {
                    queue: VecDeque::new(),
                    pending: HashSet::new(),
                    workers: 0,
                    waiting: 0,
                    started: 0,
                    shutdown: false,
                }),
                ready: Condvar::new(),
                most: threads.max(1),
                start: Box::new(start),
            }),
        }
    }

    /// Replaces the wanted items (in priority order). Returns immediately.
    pub fn set_wanted(&self, keys: Vec<K>) {
        let mut state = self.shared.state.lock();
        state.queue = keys.into_iter().filter(|k| !state.pending.contains(k)).collect();
        let count = state.queue.len();
        drop(state);
        if count == 1 {
            self.shared.ready.notify_one();
        } else if count > 1 {
            self.shared.ready.notify_all();
        }
        self.shared.grow();
    }

    /// The UI took the result for `key`; wanting it again later (e.g. after cache eviction) redoes
    /// it.
    pub fn acknowledge(&self, key: &K) {
        self.shared.state.lock().pending.remove(key);
    }

    /// Number of queued items not yet started.
    pub fn queued(&self) -> usize {
        self.shared.state.lock().queue.len()
    }
}

impl<K> Drop for Loader<K> {
    fn drop(&mut self) {
        let mut state = self.shared.state.lock();
        state.shutdown = true;
        state.queue.clear();
        drop(state);
        // No join: a stuck worker must not make drop hang too. Workers exit after their current
        // item.
        self.shared.ready.notify_all();
    }
}

fn worker<K: Clone + Eq + Hash>(shared: &Arc<Shared<K>>, work: &dyn Fn(&K)) {
    loop {
        let key = {
            let mut state = shared.state.lock();
            loop {
                if state.shutdown {
                    state.workers -= 1;
                    return;
                }
                if let Some(key) = state.queue.pop_front() {
                    if state.pending.insert(key.clone()) {
                        drop(state);
                        break key;
                    }
                    continue;
                }
                state.waiting += 1;
                let idle = shared.ready.wait_for(&mut state, IDLE).timed_out();
                state.waiting -= 1;
                if idle && state.queue.is_empty() {
                    state.workers -= 1;
                    return;
                }
            }
        };
        shared.grow();
        // A panic in `work` fails only this item; the thread survives.
        let ok = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&key))).is_ok();
        if !ok {
            shared.state.lock().pending.remove(&key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn acknowledge_before_worker_returns_allows_reload() {
        let (tx, rx) = flume::unbounded();
        let (release, gate) = flume::unbounded();
        let loader = Loader::new("test", 1, move |key: &u32| {
            let _ = tx.send(*key);
            let _ = gate.recv();
        });
        loader.set_wanted(vec![42]);
        assert_eq!(rx.recv_timeout(Duration::from_secs(3)), Ok(42));
        loader.acknowledge(&42);
        loader.set_wanted(vec![42]);
        release.send(()).unwrap();
        assert_eq!(rx.recv_timeout(Duration::from_secs(3)), Ok(42));
        release.send(()).unwrap();
    }

    #[test]
    fn workers_come_with_work_and_leave_without() {
        let (gate_tx, gate_rx) = flume::unbounded::<()>();
        let (done, record) = recorder();
        let loader = Loader::new("t", 3, move |k: &u32| {
            let _ = gate_rx.recv();
            record(k);
        });
        let workers = || loader.shared.state.lock().workers;
        assert_eq!(workers(), 0, "nothing to load yet");
        loader.set_wanted(vec![1]);
        wait_for(|| loader.queued() == 0);
        assert_eq!(workers(), 1, "one item takes one worker");
        loader.set_wanted((2..8).collect());
        wait_for(|| workers() == 3 && loader.queued() == 4);
        for _ in 0..7 {
            gate_tx.send(()).unwrap();
        }
        wait_for(|| done.lock().len() == 7);
        wait_for(|| workers() == 0);
        // And one starts again for the next item.
        gate_tx.send(()).unwrap();
        loader.set_wanted(vec![9]);
        wait_for(|| done.lock().contains(&9));
    }

    fn recorder() -> (Arc<Mutex<Vec<u32>>>, impl Fn(&u32) + Send + Sync + 'static) {
        let done = Arc::new(Mutex::new(Vec::new()));
        let d = Arc::clone(&done);
        (done, move |k: &u32| d.lock().push(*k))
    }

    fn wait_for(pred: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !pred() {
            assert!(Instant::now() < deadline, "timed out");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn processes_in_priority_order_and_drops_unwanted() {
        // A gate keeps the single worker stuck on the first item.
        let (gate_tx, gate_rx) = flume::unbounded::<()>();
        let (done, record) = recorder();
        let loader = Loader::new("t", 1, move |k: &u32| {
            if *k == 0 {
                let _ = gate_rx.recv();
            }
            record(k);
        });
        loader.set_wanted(vec![0]);
        wait_for(|| loader.queued() == 0);
        // While stuck: want 1..=5, then scroll so only 9 and 4 remain (visible first).
        loader.set_wanted(vec![0, 1, 2, 3, 4, 5]);
        loader.set_wanted(vec![9, 4]);
        gate_tx.send(()).unwrap();
        wait_for(|| done.lock().len() == 3);
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(*done.lock(), [0, 9, 4]);
    }

    #[test]
    fn hung_item_does_not_block_other_workers() {
        let (_gate_tx, gate_rx) = flume::unbounded::<()>();
        let (done, record) = recorder();
        let loader = Loader::new("t", 2, move |k: &u32| {
            if *k == 666 {
                let _ = gate_rx.recv(); // never arrives
            }
            record(k);
        });
        loader.set_wanted(vec![666, 1, 2, 3]);
        wait_for(|| done.lock().len() == 3);
        // The stuck item is still in progress and is not queued again.
        loader.set_wanted(vec![666, 4]);
        wait_for(|| done.lock().len() == 4);
        assert_eq!(loader.queued(), 0);
    }

    #[test]
    fn delivered_items_wait_for_acknowledge() {
        let (done, record) = recorder();
        let loader = Loader::new("t", 1, record);
        loader.set_wanted(vec![7]);
        wait_for(|| done.lock().len() == 1);
        // Result not taken yet: wanting it again does not redo it.
        loader.set_wanted(vec![8, 7]);
        wait_for(|| done.lock().len() == 2);
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(*done.lock(), [7, 8]);
        // After acknowledging (e.g. evicted from cache), wanting it again redoes it.
        loader.acknowledge(&7);
        loader.set_wanted(vec![7]);
        wait_for(|| done.lock().len() == 3);
    }

    #[test]
    fn panicking_work_only_fails_that_item() {
        let (done, record) = recorder();
        let loader = Loader::new("t", 1, move |k: &u32| {
            assert!(*k != 1, "broken image");
            record(k);
        });
        loader.set_wanted(vec![1, 2]);
        wait_for(|| done.lock().len() == 1);
        assert_eq!(*done.lock(), [2]);
    }
}
