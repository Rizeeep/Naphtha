//! `BOGDY_HEAP_PASS_HELPERS` (V2.8, AMD only, off by default): helper
//! threads for the heap buffer views pass (`crate::draw` `heap_buffers`).
//!
//! The pass walks the view heap's slots one by one on the list thread that
//! comes first in a frame, under a lock every other list thread of that
//! frame waits on. When the title draws a weapon, or a burst of streaming
//! lands, thousands of slots need their host descriptor made again
//! (`HostHeap::mirror_for_heap_pass`), each a host view and often a new host
//! copy of its memory: the whole frame's translation stalls on one thread.
//!
//! Making a slot is already safe from any thread: draw translators make
//! slots concurrently, every making holds the slot's own lock (the view
//! stripes, `crate::renderopt::Made`) and publishes the slot's key only once
//! the descriptor is written. So, when this is on and a pass has at least
//! [`min_views`] slots to look at, a small persistent pool makes them in
//! parallel first, the pass thread taking its own share of chunks, and the
//! pass's own loop then runs exactly as before: it finds every slot made (a
//! key match, nothing made twice) and only keeps its per-slot bookkeeping,
//! which stays on the pass thread. A slot a helper is still making is waited
//! for on the slot's lock, so no half-written descriptor is ever used; and
//! the pass does not go on before every helper has left the batch.
//!
//! - Unset, `0`, a word that is not a number or `on`: off. Nothing changes.
//! - `1`..`6`: that many helper threads (more is held to 6); with the pass
//!   thread itself, one more thread works. 3 suits a 6-core/12-thread Ryzen.
//! - `on`, `true`, `yes`: half the physical cores, 1 to 6.
//! - `BOGDY_HEAP_PASS_MIN`: the fewest slots for which the helpers are woken
//!   (default 64; below that the pass makes them itself, as before).
//!
//! Idea from vodka-rdna c5764df (VGLALALA, v1.4.1-pre.4, GPL-3.0): helper
//! threads for a heap pass with 64 or more buffer views to rebuild. This is
//! an own implementation on this engine's pass.

use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};

/// The most helper threads.
const MOST: usize = 6;
/// The fewest slots a pass must look at before the helpers are woken.
const DEFAULT_MIN: usize = 64;
/// The most slots a chunk claims: a chunk a helper has begun is what the
/// pass thread may still wait for at the end.
const MOST_CHUNK: usize = 16;

/// Helper threads `BOGDY_HEAP_PASS_HELPERS` asks for (0: off), given the
/// PC's physical cores.
fn parse_helpers(value: Option<&str>, physical: usize) -> usize {
    let Some(v) = value.map(str::trim) else {
        return 0;
    };
    if v.eq_ignore_ascii_case("on") || v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("yes") {
        return (physical / 2).clamp(1, MOST);
    }
    v.parse::<usize>().map_or(0, |n| n.min(MOST))
}

/// The fewest slots `BOGDY_HEAP_PASS_MIN` asks for (default 64, at least 1).
fn parse_min(value: Option<&str>) -> usize {
    value
        .and_then(|v| v.trim().parse::<usize>().ok())
        .filter(|&n| n >= 1)
        .unwrap_or(DEFAULT_MIN)
}

/// Helper threads in use: 0 when off, on another vendor's card, or when no
/// thread could be started.
pub(crate) fn helpers() -> usize {
    pool().map_or(0, |p| p.threads)
}

/// Whether the helpers are on (the pass asks before it does anything new).
pub(crate) fn enabled() -> bool {
    helpers() != 0
}

/// The fewest slots for which the helpers are woken.
pub(crate) fn min_views() -> usize {
    static MIN: OnceLock<usize> = OnceLock::new();
    *MIN.get_or_init(|| parse_min(std::env::var("BOGDY_HEAP_PASS_MIN").ok().as_deref()))
}

fn pool() -> Option<&'static Arc<Pool>> {
    static POOL: OnceLock<Option<Arc<Pool>>> = OnceLock::new();
    POOL.get_or_init(|| {
        // AMD only: the other vendors' path is never touched.
        if crate::vendor::card_vendor() != Some(crate::vendor::AMD) {
            return None;
        }
        let asked = parse_helpers(
            std::env::var("BOGDY_HEAP_PASS_HELPERS").ok().as_deref(),
            crate::threadcap::physical_cores(),
        );
        if asked == 0 {
            return None;
        }
        let threads = crate::threadcap::cap(asked);
        let pool = Pool::start(threads, "heap pass helper")?;
        crate::threadcap::report("heap pass helpers", pool.threads);
        tracing::info!(
            helpers = pool.threads,
            min = min_views(),
            "heap buffer views pass: helper threads make the slots first (BOGDY_HEAP_PASS_HELPERS)"
        );
        Some(pool)
    })
    .as_ref()
}

/// Runs `make(i)` for every `i` in `0..len` on the helpers and the calling
/// thread, and returns once all of them have run and no helper holds the
/// batch any more. False (nothing run) when the helpers are off, `len` is
/// under [`min_views`], or another batch is under way: the caller's own
/// loop then does the work, as it always does.
pub(crate) fn premake(len: usize, make: &(dyn Fn(usize) + Sync)) -> bool {
    if len < min_views() {
        return false;
    }
    pool().is_some_and(|p| p.run(len, make))
}

/// Slots per claimed chunk: about eight chunks per worker, 1 to
/// [`MOST_CHUNK`].
fn chunk_size(len: usize, workers: usize) -> usize {
    (len / (workers.max(1) * 8)).clamp(1, MOST_CHUNK)
}

/// The items of chunk `chunk`, if it lies in `0..len`.
fn chunk_range(chunk: usize, size: usize, len: usize) -> Option<std::ops::Range<usize>> {
    let start = chunk.checked_mul(size)?;
    (start < len).then(|| start..(start + size).min(len))
}

/// One batch: the claim counter and the work, on the caller's stack.
struct Batch<'a> {
    next: AtomicUsize,
    size: usize,
    len: usize,
    make: &'a (dyn Fn(usize) + Sync),
}

impl Batch<'_> {
    /// Claims chunks until none is left; returns how many this thread ran.
    fn work(&self) -> usize {
        let mut ran = 0;
        while let Some(range) = chunk_range(self.next.fetch_add(1, Ordering::Relaxed), self.size, self.len) {
            range.for_each(self.make);
            ran += 1;
        }
        ran
    }
}

/// A batch posted to the helpers, its lifetime erased. It stays valid while
/// it is posted and while any helper that took it is active: the poster
/// takes it back and waits for `active` to reach 0 before the batch goes.
#[derive(Clone, Copy)]
struct Posted(*const Batch<'static>);
// SAFETY: the batch is shared read-only (its counter is atomic, its work
// `Sync`) and outlives every use (see `Posted`).
unsafe impl Send for Posted {}

struct State {
    job: Option<Posted>,
    /// Batches posted so far: a helper joins each one once.
    epoch: u64,
    /// Helpers inside the posted batch.
    active: usize,
    closed: bool,
}

/// What the helpers and the poster share. The helpers hold no other state:
/// nothing of a batch outlives it on their side.
struct Shared {
    state: Mutex<State>,
    wake: Condvar,
    idle: Condvar,
}

struct Pool {
    shared: Arc<Shared>,
    /// Helper threads started (sizes the chunks; logged).
    threads: usize,
}

fn lock(m: &Mutex<State>) -> MutexGuard<'_, State> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Pool {
    /// A pool of up to `threads` helpers; `None` if none could be started.
    fn start(threads: usize, name: &str) -> Option<Arc<Self>> {
        let shared = Arc::new(Shared {
            state: Mutex::new(State { job: None, epoch: 0, active: 0, closed: false }),
            wake: Condvar::new(),
            idle: Condvar::new(),
        });
        let mut started = 0;
        for i in 0..threads {
            let s = Arc::clone(&shared);
            if std::thread::Builder::new().name(format!("{name} {i}")).spawn(move || s.helper()).is_ok() {
                started += 1;
            }
        }
        if started == 0 {
            return None;
        }
        if started < threads {
            tracing::warn!(started, threads, "heap pass helpers: not every thread could be started");
        }
        Some(Arc::new(Self { shared, threads: started }))
    }

    /// Posts a batch, works it too, then takes it back and waits for the
    /// helpers inside it. False if another batch is under way.
    fn run(&self, len: usize, make: &(dyn Fn(usize) + Sync)) -> bool {
        let batch = Batch { next: AtomicUsize::new(0), size: chunk_size(len, self.threads + 1), len, make };
        {
            let mut s = lock(&self.shared.state);
            if s.job.is_some() || s.closed {
                return false;
            }
            s.job = Some(Posted(std::ptr::from_ref(&batch).cast()));
            s.epoch = s.epoch.wrapping_add(1);
        }
        self.shared.wake.notify_all();
        // Dropped before `batch`, also when the work panics on this thread.
        let _retire = Retire(&self.shared);
        batch.work();
        true
    }

    #[cfg(test)]
    fn close(&self) {
        lock(&self.shared.state).closed = true;
        self.shared.wake.notify_all();
    }
}

impl Shared {
    fn helper(&self) {
        let mut seen = 0;
        loop {
            let posted = {
                let mut s = lock(&self.state);
                loop {
                    if s.closed {
                        return;
                    }
                    if let Some(p) = s.job
                        && s.epoch != seen
                    {
                        seen = s.epoch;
                        s.active += 1;
                        break p;
                    }
                    s = self.wake.wait(s).unwrap_or_else(std::sync::PoisonError::into_inner);
                }
            };
            let _leave = Leave(self);
            // SAFETY: valid while this helper is counted active (`Posted`).
            let batch = unsafe { &*posted.0 };
            // A panic in the work ends this batch for this helper only; the
            // thread stays for the next one.
            // (The rest of its chunk is skipped: the pass's own loop makes
            // every slot it looks at in any case.)
            let _ = std::panic::catch_unwind(AssertUnwindSafe(|| batch.work()));
        }
    }
}

/// A helper leaves the batch it took.
struct Leave<'a>(&'a Shared);

impl Drop for Leave<'_> {
    fn drop(&mut self) {
        let mut s = lock(&self.0.state);
        s.active -= 1;
        if s.active == 0 {
            self.0.idle.notify_all();
        }
    }
}

/// The poster takes its batch back: no helper joins any more, and those
/// inside are waited for.
struct Retire<'a>(&'a Shared);

impl Drop for Retire<'_> {
    fn drop(&mut self) {
        let mut s = lock(&self.0.state);
        s.job = None;
        while s.active != 0 {
            s = self.0.idle.wait(s).unwrap_or_else(std::sync::PoisonError::into_inner);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU32;

    #[test]
    fn helpers_are_off_unless_a_count_is_given() {
        assert_eq!(parse_helpers(None, 6), 0);
        for v in ["", "0", " 0 ", "off", "false", "no", "x", "-1", "2.5"] {
            assert_eq!(parse_helpers(Some(v), 6), 0, "{v:?}");
        }
    }

    #[test]
    fn a_count_is_held_to_six_and_on_means_half_the_cores() {
        assert_eq!(parse_helpers(Some("1"), 6), 1);
        assert_eq!(parse_helpers(Some(" 3 "), 6), 3);
        assert_eq!(parse_helpers(Some("6"), 6), 6);
        assert_eq!(parse_helpers(Some("7"), 6), 6);
        assert_eq!(parse_helpers(Some("64"), 6), 6);
        assert_eq!(parse_helpers(Some("on"), 6), 3);
        assert_eq!(parse_helpers(Some("TRUE"), 16), 6);
        assert_eq!(parse_helpers(Some("yes"), 1), 1);
    }

    #[test]
    fn the_threshold_defaults_to_64() {
        assert_eq!(parse_min(None), 64);
        assert_eq!(parse_min(Some("0")), 64);
        assert_eq!(parse_min(Some("x")), 64);
        assert_eq!(parse_min(Some(" 128 ")), 128);
        assert_eq!(parse_min(Some("1")), 1);
    }

    #[test]
    fn helpers_are_off_in_a_process_without_the_variable() {
        // The test process has no AMD card in `crate::vendor` and normally
        // no variable: the pass's path stays the old one.
        if std::env::var_os("BOGDY_HEAP_PASS_HELPERS").is_none() {
            assert!(!enabled());
            assert!(!premake(10_000, &|_| panic!("off must run nothing")));
        }
    }

    #[test]
    fn chunks_cover_every_item_once_in_order() {
        for len in [0, 1, 15, 16, 17, 63, 64, 1000, 2500] {
            for workers in [1, 2, 4, 7] {
                let size = chunk_size(len, workers);
                assert!((1..=MOST_CHUNK).contains(&size));
                let mut covered = Vec::new();
                let mut chunk = 0;
                while let Some(r) = chunk_range(chunk, size, len) {
                    assert!(!r.is_empty() && r.len() <= size);
                    covered.extend(r);
                    chunk += 1;
                }
                assert_eq!(covered, (0..len).collect::<Vec<_>>(), "len {len} workers {workers}");
                assert!(chunk_range(chunk + 5, size, len).is_none());
            }
        }
        assert!(chunk_range(usize::MAX, 16, 10).is_none(), "no overflow");
    }

    #[test]
    fn a_batch_alone_runs_every_item_once() {
        let counts: Vec<AtomicU32> = (0..1000).map(|_| AtomicU32::new(0)).collect();
        let make = |i: usize| {
            counts[i].fetch_add(1, Ordering::Relaxed);
        };
        let batch = Batch { next: AtomicUsize::new(0), size: chunk_size(1000, 1), len: 1000, make: &make };
        assert_eq!(batch.work(), 1000usize.div_ceil(batch.size));
        assert_eq!(batch.work(), 0, "nothing is left to claim");
        assert!(counts.iter().all(|c| c.load(Ordering::Relaxed) == 1));
    }

    #[test]
    fn the_pool_runs_every_item_exactly_once_and_returns_after_all() {
        let pool = Pool::start(3, "test heap pass helper").expect("threads");
        assert_eq!(pool.threads, 3);
        for len in [1, 64, 2500, 10_000] {
            let counts: Vec<AtomicU32> = (0..len).map(|_| AtomicU32::new(0)).collect();
            let make = |i: usize| {
                counts[i].fetch_add(1, Ordering::Relaxed);
                if i.is_multiple_of(97) {
                    std::thread::yield_now();
                }
            };
            assert!(pool.run(len, &make));
            // Every item ran once, and none runs after `run` returned.
            assert!(counts.iter().all(|c| c.load(Ordering::Relaxed) == 1), "len {len}");
            let s = lock(&pool.shared.state);
            assert!(s.job.is_none() && s.active == 0);
        }
        pool.close();
    }

    #[test]
    fn a_second_batch_while_one_is_under_way_is_refused() {
        let pool = Pool::start(1, "test heap pass helper").expect("threads");
        let inner = Mutex::new(None);
        let make = |i: usize| {
            if i == 0 {
                *inner.lock().unwrap() = Some(pool.run(100, &|_| {}));
            }
        };
        assert!(pool.run(100, &make));
        assert_eq!(*inner.lock().unwrap(), Some(false));
        // And the pool takes the next batch.
        let ran = AtomicU32::new(0);
        assert!(pool.run(100, &|_| {
            ran.fetch_add(1, Ordering::Relaxed);
        }));
        assert_eq!(ran.load(Ordering::Relaxed), 100);
        pool.close();
    }

    #[test]
    fn a_panicking_item_on_a_helper_does_not_hang_the_poster() {
        let pool = Pool::start(2, "test heap pass helper").expect("threads");
        let poster = std::thread::current().id();
        let ran = AtomicU32::new(0);
        let make = |_: usize| {
            ran.fetch_add(1, Ordering::Relaxed);
            if std::thread::current().id() != poster {
                panic!("helper item fails");
            }
            std::thread::sleep(std::time::Duration::from_micros(50));
        };
        assert!(pool.run(400, &make));
        assert!(ran.load(Ordering::Relaxed) >= 1);
        // The helpers are still there for the next batch.
        let counts: Vec<AtomicU32> = (0..500).map(|_| AtomicU32::new(0)).collect();
        assert!(pool.run(500, &|i| {
            counts[i].fetch_add(1, Ordering::Relaxed);
        }));
        assert!(counts.iter().all(|c| c.load(Ordering::Relaxed) == 1));
        pool.close();
    }
}
