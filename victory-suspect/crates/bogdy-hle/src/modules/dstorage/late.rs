// SPDX-License-Identifier: GPL-3.0-or-later
//! Reads of the title and how long they took, said in the log of every build: a player who drives
//! fast into blurred roads, or whose car stands still while the map arrives, sends a log that
//! shows whether the storage side was behind, and where (waiting for a free worker, or in the
//! read and its decoding). One line at most every [`EVERY`], and only for a window with a late
//! read, a late batch or [`BUSY`] reads: two sessions on the same route then have the same busy
//! windows to compare, whatever is switched on.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// A read (or a batch) later than this from Submit to its end is counted as late.
const LATE: Duration = Duration::from_millis(250);
/// At most one line in this time.
const EVERY: Duration = Duration::from_secs(5);
/// A window with this many reads is said even when all were in time.
const BUSY: u32 = 2000;
/// Whole milliseconds kept for the median and the 95th percentile; a longer read counts in
/// the last one.
const SPREAD: usize = 2048;

#[derive(Debug, Clone, Copy, PartialEq)]
struct Window {
    reads: u32,
    bytes: u64,
    late: u32,
    worst: Duration,
    /// Of the worst read: its wait for a worker.
    worst_wait: Duration,
    worst_bytes: u64,
    deepest: usize,
    /// The workers' time on requests, all together.
    busy: Duration,
    /// Batches of the streaming ring, from Submit until the title can use them (it uses only
    /// the oldest open one).
    batches: u32,
    batches_late: u32,
    batch_sum: Duration,
    batch_worst: Duration,
    /// Each read's time from Submit to its end, by whole milliseconds.
    spread: [u32; SPREAD],
}

impl Window {
    const EMPTY: Window = Window {
        reads: 0,
        bytes: 0,
        late: 0,
        worst: Duration::ZERO,
        worst_wait: Duration::ZERO,
        worst_bytes: 0,
        deepest: 0,
        busy: Duration::ZERO,
        batches: 0,
        batches_late: 0,
        batch_sum: Duration::ZERO,
        batch_worst: Duration::ZERO,
        spread: [0; SPREAD],
    };

    /// A window is said with a late read, a late batch, or [`BUSY`] reads.
    fn said(&self) -> bool {
        self.late != 0 || self.batches_late != 0 || self.reads >= BUSY
    }

    /// The milliseconds by which `num / den` of the reads had ended.
    fn quantile_ms(&self, num: u64, den: u64) -> usize {
        let want = (u64::from(self.reads) * num).div_ceil(den).max(1);
        let mut seen = 0;
        for (ms, &n) in self.spread.iter().enumerate() {
            seen += u64::from(n);
            if seen >= want {
                return ms;
            }
        }
        SPREAD - 1
    }
}

/// Counts made outside the scheduler's lock (file reads, joins), taken when a window ends.
struct Counters {
    file_requests: AtomicU64,
    disk_reads: AtomicU64,
    disk_bytes: AtomicU64,
    disk_ns: AtomicU64,
    adjacent: AtomicU64,
    joins: AtomicU64,
    joined: AtomicU64,
    joined_bytes: AtomicU64,
    split: AtomicU64,
    again: AtomicU64,
    retries: AtomicU64,
}

/// [`Counters`] of one window.
#[derive(Default, Debug, Clone, Copy, PartialEq)]
struct Taken {
    file_requests: u64,
    disk_reads: u64,
    disk_bytes: u64,
    disk_ns: u64,
    adjacent: u64,
    joins: u64,
    joined: u64,
    joined_bytes: u64,
    split: u64,
    again: u64,
    retries: u64,
}

impl Counters {
    const fn new() -> Self {
        Self {
            file_requests: AtomicU64::new(0),
            disk_reads: AtomicU64::new(0),
            disk_bytes: AtomicU64::new(0),
            disk_ns: AtomicU64::new(0),
            adjacent: AtomicU64::new(0),
            joins: AtomicU64::new(0),
            joined: AtomicU64::new(0),
            joined_bytes: AtomicU64::new(0),
            split: AtomicU64::new(0),
            again: AtomicU64::new(0),
            retries: AtomicU64::new(0),
        }
    }

    fn take(&self) -> Taken {
        let take = |a: &AtomicU64| a.swap(0, Relaxed);
        Taken {
            file_requests: take(&self.file_requests),
            disk_reads: take(&self.disk_reads),
            disk_bytes: take(&self.disk_bytes),
            disk_ns: take(&self.disk_ns),
            adjacent: take(&self.adjacent),
            joins: take(&self.joins),
            joined: take(&self.joined),
            joined_bytes: take(&self.joined_bytes),
            split: take(&self.split),
            again: take(&self.again),
            retries: take(&self.retries),
        }
    }
}

static COUNTS: Counters = Counters::new();

struct Late {
    since: Option<Instant>,
    window: Window,
}

impl Late {
    /// A read ended: `waited` for a worker, then `ran`. The window that ended with it, when it
    /// is to be said ([`Window::said`]), with the counts of `counts` it covered; those start
    /// again at every window's end, said or not.
    fn add(
        &mut self,
        now: Instant,
        waited: Duration,
        ran: Duration,
        bytes: u64,
        waiting: usize,
        counts: &Counters,
    ) -> Option<(Duration, Window, Taken)> {
        let since = *self.since.get_or_insert(now);
        let w = &mut self.window;
        w.reads += 1;
        w.bytes += bytes;
        w.deepest = w.deepest.max(waiting);
        w.busy += ran;
        let whole = waited + ran;
        w.late += u32::from(whole >= LATE);
        if whole > w.worst {
            (w.worst, w.worst_wait, w.worst_bytes) = (whole, waited, bytes);
        }
        w.spread[usize::try_from(whole.as_millis()).unwrap_or(SPREAD).min(SPREAD - 1)] += 1;
        let lasted = now.saturating_duration_since(since);
        if lasted < EVERY {
            return None;
        }
        self.since = Some(now);
        let ended = std::mem::replace(&mut self.window, Window::EMPTY);
        let taken = counts.take();
        ended.said().then_some((lasted, ended, taken))
    }

    /// A batch of the ring became usable `took` after its Submit.
    fn batch(&mut self, took: Duration) {
        let w = &mut self.window;
        w.batches += 1;
        w.batches_late += u32::from(took >= LATE);
        w.batch_sum += took;
        w.batch_worst = w.batch_worst.max(took);
    }
}

static STATE: Mutex<Late> = Mutex::new(Late { since: None, window: Window::EMPTY });

fn state() -> std::sync::MutexGuard<'static, Late> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// A worker ended a read of `bytes` that waited `waited` for it and ran `ran`, with `waiting`
/// reads still in the queues.
pub(super) fn read(waited: Duration, ran: Duration, bytes: u64, waiting: usize) {
    let ended = state().add(Instant::now(), waited, ran, bytes, waiting, &COUNTS);
    let Some((lasted, w, t)) = ended else { return };
    let ms = |d: Duration| d.as_millis() as u64;
    tracing::info!(
        late = w.late,
        reads = w.reads,
        mb = w.bytes >> 20,
        seconds = format_args!("{:.1}", lasted.as_secs_f32()),
        worst_ms = ms(w.worst),
        worst_waited_ms = ms(w.worst_wait),
        worst_kb = w.worst_bytes >> 10,
        most_waiting = w.deepest,
        p50_ms = w.quantile_ms(1, 2),
        p95_ms = w.quantile_ms(19, 20),
        file_requests = t.file_requests,
        disk_reads = t.disk_reads,
        disk_mb = t.disk_bytes >> 20,
        disk_ms = t.disk_ns / 1_000_000,
        busy_ms = ms(w.busy),
        adjacent = t.adjacent,
        joins = t.joins,
        joined = t.joined,
        per_join = format_args!("{:.1}", t.joined as f64 / t.joins.max(1) as f64),
        joined_mb = t.joined_bytes >> 20,
        split = t.split,
        again = t.again,
        retries = t.retries,
        batches = w.batches,
        batches_late = w.batches_late,
        batch_mean_ms = ms(w.batch_sum) / u64::from(w.batches.max(1)),
        batch_worst_ms = ms(w.batch_worst),
        "dstorage: reads of the title (late: over 250 ms from its Submit)"
    );
}

/// A batch of the streaming ring became usable by the title `took` after its Submit. Called
/// under the scheduler's lock, as [`read`] is.
pub(super) fn batch(took: Duration) {
    state().batch(took);
}

/// One read call to the game's files, of `bytes`, that took `took` (whatever its result).
pub(super) fn disk(bytes: u64, took: Duration) {
    COUNTS.disk_reads.fetch_add(1, Relaxed);
    COUNTS.disk_bytes.fetch_add(bytes, Relaxed);
    COUNTS.disk_ns.fetch_add(u64::try_from(took.as_nanos()).unwrap_or(u64::MAX), Relaxed);
}

/// A request continues the one before it in its queue, in the same file.
pub(super) fn adjacent() {
    COUNTS.adjacent.fetch_add(1, Relaxed);
    #[cfg(test)]
    ADJACENT.set(ADJACENT.get() + 1);
}

#[cfg(test)]
thread_local! {
    /// [`adjacent`] on this thread, for the joining tests.
    pub(super) static ADJACENT: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// One read served `pieces` requests with `bytes` of the file.
pub(super) fn joined(pieces: usize, bytes: u64) {
    COUNTS.joins.fetch_add(1, Relaxed);
    COUNTS.joined.fetch_add(pieces as u64, Relaxed);
    COUNTS.joined_bytes.fetch_add(bytes, Relaxed);
}

/// A joined read failed: its requests read their own bytes.
pub(super) fn split() {
    COUNTS.split.fetch_add(1, Relaxed);
}

/// A file read refused for want of system resources (1450) is tried again,
/// in smaller pieces or after a wait.
pub(super) fn retried() {
    COUNTS.retries.fetch_add(1, Relaxed);
}

/// Two bits per place read (2^23 bits, 1 MiB): with 150,000 places about 0.1 % are taken for
/// places already read.
const SEEN_WORDS: usize = 1 << 17;
static SEEN: [AtomicU64; SEEN_WORDS] = [const { AtomicU64::new(0) }; SEEN_WORDS];

/// A request's bytes came from the game's files, alone or in a joined read; `place` is its
/// file's path hash and offset (none: the file is not known, it is not checked for repeats).
pub(super) fn from_disk(place: Option<(u64, u64)>) {
    COUNTS.file_requests.fetch_add(1, Relaxed);
    if let Some((path, offset)) = place
        && seen_before(&SEEN, path, offset)
    {
        COUNTS.again.fetch_add(1, Relaxed);
    }
}

/// Marks `(path, offset)` in `bits`; whether both its bits were set already.
fn seen_before(bits: &[AtomicU64], path: u64, offset: u64) -> bool {
    let mask = (bits.len() as u64 * 64) - 1;
    let h = mix(path ^ mix(offset));
    let mut before = true;
    for bit in [h & mask, (h >> 32) & mask] {
        let flag = 1 << (bit & 63);
        before &= bits[(bit >> 6) as usize].fetch_or(flag, Relaxed) & flag != 0;
    }
    before
}

/// SplitMix64's finalizer.
fn mix(mut x: u64) -> u64 {
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn a_window_is_said_once_and_only_with_a_late_read() {
        let counts = Counters::new();
        let start = Instant::now();
        let mut l = Late { since: None, window: Window::EMPTY };
        assert_eq!(l.add(start, ms(1), ms(2), 100, 3, &counts), None);
        assert_eq!(l.add(start + EVERY, ms(1), ms(2), 100, 0, &counts), None, "all in time");
        assert_eq!(l.window, Window::EMPTY, "and the next window starts empty");
        assert_eq!(l.add(start + EVERY + ms(10), ms(700), ms(300), 4096, 40, &counts), None, "not yet");
        let (lasted, w, _) = l.add(start + EVERY * 2, ms(1), ms(2), 100, 5, &counts).unwrap();
        assert_eq!(lasted, EVERY);
        assert_eq!((w.reads, w.late, w.deepest, w.bytes), (2, 1, 40, 4196));
        assert_eq!((w.worst, w.worst_wait, w.worst_bytes), (ms(1000), ms(700), 4096));
        assert_eq!(w.busy, ms(302));
    }

    /// A busy window is said without a late read, a quiet one is not, and the counts start
    /// again from zero at every window's end.
    #[test]
    fn a_busy_window_without_late_reads_is_said_and_a_quiet_one_is_not() {
        let counts = Counters::new();
        let start = Instant::now();
        let mut l = Late { since: None, window: Window::EMPTY };
        counts.disk_reads.fetch_add(7, Relaxed);
        for _ in 0..10 {
            assert_eq!(l.add(start, ms(1), ms(2), 10, 0, &counts), None);
        }
        assert_eq!(l.add(start + EVERY, ms(1), ms(2), 10, 0, &counts), None, "quiet");
        assert_eq!(counts.take(), Taken::default(), "taken even when not said");

        counts.joins.fetch_add(3, Relaxed);
        for i in 0..BUSY - 1 {
            let took = if i < BUSY / 2 { 4 } else { 30 };
            assert_eq!(l.add(start + EVERY, ms(took), ms(0), 10, 0, &counts), None);
        }
        let (_, w, t) = l.add(start + EVERY * 2, ms(30), ms(0), 10, 0, &counts).unwrap();
        assert_eq!((w.reads, w.late), (BUSY, 0));
        assert_eq!((w.quantile_ms(1, 2), w.quantile_ms(19, 20)), (4, 30));
        assert_eq!((t.joins, t.disk_reads), (3, 0));
        assert_eq!(counts.take(), Taken::default());
    }

    #[test]
    fn a_late_batch_is_said_and_a_long_read_falls_in_the_last_millisecond() {
        let counts = Counters::new();
        let start = Instant::now();
        let mut l = Late { since: None, window: Window::EMPTY };
        assert_eq!(l.add(start, ms(1), ms(0), 10, 0, &counts), None);
        l.batch(ms(100));
        l.batch(ms(300));
        let (_, w, _) = l.add(start + EVERY, ms(9000), ms(0), 10, 0, &counts).unwrap();
        assert_eq!((w.batches, w.batches_late, w.batch_sum, w.batch_worst), (2, 1, ms(400), ms(300)));
        assert_eq!(w.spread[SPREAD - 1], 1);
        assert_eq!(w.quantile_ms(19, 20), SPREAD - 1);
    }

    #[test]
    fn the_repeat_counter_sees_a_second_read_of_the_same_place() {
        let bits: Vec<AtomicU64> = (0..SEEN_WORDS).map(|_| AtomicU64::new(0)).collect();
        assert!(!seen_before(&bits, 11, 4096));
        assert!(seen_before(&bits, 11, 4096), "the same place again");
        assert!(!seen_before(&bits, 11, 8192), "another offset");
        assert!(!seen_before(&bits, 12, 4096), "another file");
        let marked: u32 = bits.iter().map(|w| w.load(Relaxed).count_ones()).sum();
        assert!(marked <= 6, "two bits a place");
    }
}
