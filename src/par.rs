//! Doing independent work at once, with results in a fixed order: what a
//! run prints never depends on which thread finished first. Used where the
//! work is pure (formatting, analyzing files that share nothing) or a read
//! (git), so running it earlier or alongside changes nothing it finds.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::thread::JoinHandle;

/// How many threads [`map`] uses at most: the machine's parallelism, asked
/// once (it can be slow to answer, and doesn't change during a run), 1
/// when it can't say, and never more than [`MAX_THREADS`].
pub fn threads() -> usize {
    static N: OnceLock<usize> = OnceLock::new();
    *N.get_or_init(|| std::thread::available_parallelism().map_or(1, |n| n.get().min(MAX_THREADS)))
}

/// The work spread over threads here allocates a lot, and the system
/// allocator keeps memory per thread: formatting 20 files (540 KB) took
/// 16.5 ms on 1 thread, 9.5 on 4 and 11.1 on 18, at 4.8, 10.5 and 27 MB
/// (an 18-core Apple Silicon Mac). Past four, more threads mostly cost
/// memory.
pub const MAX_THREADS: usize = 4;

/// Work begun on another thread, for its result later: waited for by
/// [`Self::wait`], or when dropped, so no thread (and no child process one
/// started) outlives the run. When a thread can't be started, the work is
/// done right away instead.
pub struct Pending<T: Send + 'static>(Option<Inner<T>>);

enum Inner<T> {
    /// Always `Some` once joined: the thread takes the work it was given.
    Running(JoinHandle<Option<T>>),
    Done(T),
}

impl<T: Send + 'static> Pending<T> {
    /// Start `work` on a thread of its own.
    pub fn start<F: FnOnce() -> T + Send + 'static>(work: F) -> Self {
        // Handed over through a slot, so that when the system refuses a
        // thread the work is still here to do.
        let slot = Arc::new(Mutex::new(Some(work)));
        let theirs = Arc::clone(&slot);
        let spawned = std::thread::Builder::new().spawn(move || take(&theirs).map(|w| w()));
        Pending(Some(match spawned {
            Ok(handle) => Inner::Running(handle),
            Err(_) => Inner::Done(take(&slot).expect("no thread took the work")()),
        }))
    }

    /// A result already at hand, as a [`Pending`].
    pub fn ready(value: T) -> Self {
        Pending(Some(Inner::Done(value)))
    }

    /// The result. A panic in the work panics here.
    pub fn wait(mut self) -> T {
        match self.0.take().expect("waited once") {
            Inner::Done(v) => v,
            Inner::Running(h) => h
                .join()
                .unwrap_or_else(|p| std::panic::resume_unwind(p))
                .expect("the thread did the work"),
        }
    }
}

impl<T: Send + 'static> Drop for Pending<T> {
    fn drop(&mut self) {
        if let Some(Inner::Running(h)) = self.0.take() {
            let _ = h.join();
        }
    }
}

/// Whether work over `bytes` of spec text is worth more threads: below
/// this, starting one costs about as much as it saves.
pub fn worth(bytes: usize) -> bool {
    bytes >= PARALLEL_BYTES && threads() > 1
}

/// See [`worth`]: about 16 KiB of spec takes a millisecond to compile, a
/// thread some tens of microseconds to start.
pub const PARALLEL_BYTES: usize = 16 * 1024;

/// Work for a scope: on a thread of its own with `parallel`, else done
/// here when [`Later::get`] asks for it (so in the order it was before).
pub fn later<'scope, T, F>(
    s: &'scope std::thread::Scope<'scope, '_>,
    parallel: bool,
    work: F,
) -> Later<'scope, T, F>
where
    T: Send + 'scope,
    F: FnOnce() -> T + Send + 'scope,
{
    // Handed over through a slot, so that when the system refuses a
    // thread the work is still here to do.
    let slot = Arc::new(Mutex::new(Some(work)));
    let mut thread = None;
    if parallel {
        let theirs = Arc::clone(&slot);
        thread = std::thread::Builder::new()
            .spawn_scoped(s, move || take(&theirs).map(|w| w()))
            .ok();
    }
    Later { thread, slot }
}

/// See [`later`].
pub struct Later<'scope, T, F> {
    thread: Option<std::thread::ScopedJoinHandle<'scope, Option<T>>>,
    slot: Arc<Mutex<Option<F>>>,
}

impl<T, F: FnOnce() -> T> Later<'_, T, F> {
    /// The result. A panic in the work panics here.
    pub fn get(self) -> T {
        if let Some(h) = self.thread {
            return h
                .join()
                .unwrap_or_else(|p| std::panic::resume_unwind(p))
                .expect("the thread did the work");
        }
        take(&self.slot).expect("no thread took the work")()
    }
}

/// What `slot` holds, taken out.
fn take<F>(slot: &Mutex<Option<F>>) -> Option<F> {
    slot.lock().unwrap_or_else(PoisonError::into_inner).take()
}

/// `f` of each of `items`, in their order. With `parallel`, on up to
/// [`threads`] threads, each taking the next item not yet taken, this one
/// taking the first (put the biggest first: on a machine with efficiency
/// cores, this thread is likelier on a fast one); without, or for fewer
/// than two items, here, one after another.
pub fn map<T: Sync, U: Send>(items: &[T], parallel: bool, f: impl Fn(&T) -> U + Sync) -> Vec<U> {
    let n = threads().min(items.len());
    if !parallel || n < 2 {
        return items.iter().map(f).collect();
    }
    let next = AtomicUsize::new(1);
    let work = |mut i: usize| {
        let mut done = Vec::new();
        while let Some(item) = items.get(i) {
            done.push((i, f(item)));
            i = next.fetch_add(1, Ordering::Relaxed);
        }
        done
    };
    let mut all: Vec<(usize, U)> = std::thread::scope(|s| {
        let others: Vec<_> = (1..n)
            .filter_map(|_| {
                std::thread::Builder::new()
                    .spawn_scoped(s, || work(next.fetch_add(1, Ordering::Relaxed)))
                    .ok()
            })
            .collect();
        let mut all = work(0);
        for h in others {
            all.extend(h.join().unwrap_or_else(|p| std::panic::resume_unwind(p)));
        }
        all
    });
    all.sort_unstable_by_key(|(i, _)| *i);
    all.into_iter().map(|(_, u)| u).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn map_keeps_the_order() {
        let items: Vec<usize> = (0..1000).collect();
        for parallel in [false, true] {
            let out = map(&items, parallel, |i| {
                if i % 7 == 0 {
                    std::thread::yield_now();
                }
                i * 2
            });
            assert_eq!(out, items.iter().map(|i| i * 2).collect::<Vec<_>>());
        }
        assert!(map(&[] as &[u8], true, |_| 0).is_empty());
    }

    #[test]
    fn pending_gives_its_result_and_joins_when_dropped() {
        assert_eq!(Pending::start(|| 6 * 7).wait(), 42);
        assert_eq!(Pending::ready("x").wait(), "x");
        let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let set = flag.clone();
        drop(Pending::start(move || {
            std::thread::sleep(std::time::Duration::from_millis(20));
            set.store(true, Ordering::SeqCst);
        }));
        assert!(flag.load(Ordering::SeqCst), "dropping waits for the work");
    }

    #[test]
    fn later_runs_on_a_thread_or_when_asked() {
        let here = std::thread::current().id();
        std::thread::scope(|s| {
            let away = later(s, true, || std::thread::current().id());
            let near = later(s, false, || std::thread::current().id());
            assert_ne!(away.get(), here);
            assert_eq!(near.get(), here);
        });
    }

    #[test]
    fn a_panic_in_the_work_panics_where_it_is_waited_for() {
        let r = std::panic::catch_unwind(|| Pending::start(|| panic!("boom")).wait());
        assert!(r.is_err());
    }
}
