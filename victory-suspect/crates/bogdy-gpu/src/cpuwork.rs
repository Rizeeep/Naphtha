//! CPU frame work meter: one log line every 5 s with the per-frame time the
//! submission thread spent preparing (`prep_ms`), waiting for deferred lists
//! (`thin_wait_ms`) and for pipelines (`pso_wait_ms`), the deferred-list
//! recording time of the translator workers, and the waits of recording
//! threads on shared locks. For A/B runs of the CPU switches: the same route
//! with a switch on and off shows its effect in these numbers even on frames
//! below the hitch threshold (`SUSPECT_HITCH_MS`).

use std::sync::atomic::{AtomicU64, Ordering};

/// Microseconds the deferred-list workers spent translating chunks, and the
/// chunks (`crate::list::thin`).
pub(crate) static RECORD_US: AtomicU64 = AtomicU64::new(0);
pub(crate) static RECORD_CHUNKS: AtomicU64 = AtomicU64::new(0);
/// Recorders that waited for another's heap buffer pass, and the
/// microseconds they waited (`crate::draw`, at a draw or at the list's close).
pub(crate) static HEAP_PASS_WAITS: AtomicU64 = AtomicU64::new(0);
pub(crate) static HEAP_PASS_WAIT_US: AtomicU64 = AtomicU64::new(0);
/// Recorders that met a running heap pass and kept recording, owing it at
/// the list's close.
pub(crate) static HEAP_PASS_OWED: AtomicU64 = AtomicU64::new(0);
/// Takes of a kept staged view whose entry lock was held by another thread:
/// waits, the microseconds spent in them, and those that gave up and made the
/// view directly (`crate::descriptor::stage`).
pub(crate) static ENTRY_WAITS: AtomicU64 = AtomicU64::new(0);
pub(crate) static ENTRY_WAIT_US: AtomicU64 = AtomicU64::new(0);
pub(crate) static ENTRY_BUSY: AtomicU64 = AtomicU64::new(0);
/// Descriptor record reads that found a writer in their stripe and parked
/// until it finished (`crate::descriptor::read_record`).
pub(crate) static RECORD_PARKS: AtomicU64 = AtomicU64::new(0);
/// Deferred lists of state alone closed with nothing translated nor
/// submitted (`crate::list::thin`, `SUSPECT_THIN_SKIP_EMPTY`).
pub(crate) static EMPTY_LISTS_SKIPPED: AtomicU64 = AtomicU64::new(0);
/// Transient tables' lists found again in the draw states' cache, and those
/// built (`crate::draw`, `SUSPECT_TRANSIENT_TABLE_CACHE`).
pub(crate) static TRANSIENT_TABLES_FOUND: AtomicU64 = AtomicU64::new(0);
pub(crate) static TRANSIENT_TABLES_BUILT: AtomicU64 = AtomicU64::new(0);
/// Holds of a resource by a list's own views spared, the list holding it
/// already (`crate::draw`, `SUSPECT_HELD_DEDUP`).
pub(crate) static HELD_SPARED: AtomicU64 = AtomicU64::new(0);
/// Pins of an object a deferred recording had pinned already, spared
/// (`crate::list::thin`, `SUSPECT_THIN_RETAIN_ONCE`; not counting repeats of
/// the last object, which 1.0.0 spared too).
pub(crate) static RETAINS_SPARED: AtomicU64 = AtomicU64::new(0);

/// Binds of draws and dispatches timed (`crate::draw::State::bind`, with
/// `SUSPECT_CARD_TIMES` only): how many, and the nanoseconds of all of them, of
/// the part before the stages (heaps, root signature, pipeline) and of the
/// stages' tables' lists. The rest is the stages' root views, user data and
/// title memory. Summed over every recording thread.
pub(crate) static BIND_COUNT: AtomicU64 = AtomicU64::new(0);
pub(crate) static BIND_NS: AtomicU64 = AtomicU64::new(0);
pub(crate) static BIND_SETUP_NS: AtomicU64 = AtomicU64::new(0);
pub(crate) static BIND_LISTS_NS: AtomicU64 = AtomicU64::new(0);

/// The submission thread's waits for deferred lists, split (`crate::list::thin::submitted`, with
/// `SUSPECT_CARD_TIMES` only): microseconds closing the batch's lists, translating queued ones on
/// the submission thread itself, asleep on a list a translator is still translating, and the
/// rest; the lists translated there, the sleeps, and the submissions.
pub(crate) static THIN_CLOSE_US: AtomicU64 = AtomicU64::new(0);
pub(crate) static THIN_INLINE_US: AtomicU64 = AtomicU64::new(0);
pub(crate) static THIN_SLEEP_US: AtomicU64 = AtomicU64::new(0);
pub(crate) static THIN_OTHER_US: AtomicU64 = AtomicU64::new(0);
pub(crate) static THIN_INLINE_LISTS: AtomicU64 = AtomicU64::new(0);
pub(crate) static THIN_SLEEPS: AtomicU64 = AtomicU64::new(0);
pub(crate) static THIN_SUBMITS: AtomicU64 = AtomicU64::new(0);
/// Microseconds the list translators spent parked with nothing to take, summed over them, and how
/// many there are (`crate::list::thin`, with `SUSPECT_CARD_TIMES` only). Little parked time while the
/// submission thread sleeps on them: they are too few or not scheduled. Much: one long list is the
/// tail.
pub(crate) static TRANSLATOR_PARKED_US: AtomicU64 = AtomicU64::new(0);
pub(crate) static TRANSLATORS: AtomicU64 = AtomicU64::new(0);

/// What a wait of `total_us` holds besides its closing, inline and asleep parts (never below zero:
/// the parts are read at other moments than the total).
fn thin_rest(close_us: u64, inline_us: u64, sleep_us: u64, total_us: u64) -> u64 {
    total_us.saturating_sub(close_us.saturating_add(inline_us).saturating_add(sleep_us))
}

/// The split of one submission's wait, in microseconds: closing, inline, asleep, all of it.
pub(crate) fn note_thin(close_us: u64, inline_us: u64, sleep_us: u64, total_us: u64, inline_lists: u64, sleeps: u64) {
    THIN_CLOSE_US.fetch_add(close_us, Ordering::Relaxed);
    THIN_INLINE_US.fetch_add(inline_us, Ordering::Relaxed);
    THIN_SLEEP_US.fetch_add(sleep_us, Ordering::Relaxed);
    THIN_OTHER_US.fetch_add(thin_rest(close_us, inline_us, sleep_us, total_us), Ordering::Relaxed);
    THIN_INLINE_LISTS.fetch_add(inline_lists, Ordering::Relaxed);
    THIN_SLEEPS.fetch_add(sleeps, Ordering::Relaxed);
    THIN_SUBMITS.fetch_add(1, Ordering::Relaxed);
}

/// What the deferred lists' waits were made of over `frames` frames, when they were timed.
fn thin_line(frames: f64) {
    let take = |c: &AtomicU64| c.swap(0, Ordering::Relaxed) as f64 / frames;
    let submits = take(&THIN_SUBMITS);
    let [close, inline, sleep, other] = [&THIN_CLOSE_US, &THIN_INLINE_US, &THIN_SLEEP_US, &THIN_OTHER_US].map(|c| take(c) / 1e3);
    let (lists, sleeps) = (take(&THIN_INLINE_LISTS), take(&THIN_SLEEPS));
    let parked = take(&TRANSLATOR_PARKED_US) / 1e3;
    if submits == 0.0 {
        return;
    }
    tracing::info!(
        "deferred list waits a frame (SUSPECT_CARD_TIMES), on the submission thread in {submits:.1} submissions: closing \
         {close:.2} ms, translating queued lists itself {inline:.2} ms ({lists:.1} lists), asleep on translators \
         {sleep:.2} ms ({sleeps:.1} sleeps), other {other:.2} ms; translators parked with nothing to take {parked:.2} ms \
         summed over {} threads",
        TRANSLATORS.load(Ordering::Relaxed),
    );
}

/// The time of one bind, taken only with `SUSPECT_CARD_TIMES` (two clock reads
/// a draw and two more a stage that reads tables through lists).
pub(crate) struct BindTimer(Option<std::time::Instant>);

#[inline]
fn add_ns(to: &AtomicU64, since: std::time::Instant) {
    to.fetch_add(since.elapsed().as_nanos().min(u128::from(u64::MAX)) as u64, Ordering::Relaxed);
}

impl BindTimer {
    #[inline]
    pub(crate) fn start() -> Self {
        Self(crate::cardzones::times().then(std::time::Instant::now))
    }

    /// The heaps, root signature and pipeline are set.
    #[inline]
    pub(crate) fn setup_done(&self) {
        if let Some(start) = self.0 {
            add_ns(&BIND_SETUP_NS, start);
        }
    }

    /// A clock read, when the bind is timed: the start of a stage's lists.
    #[inline]
    pub(crate) fn mark(&self) -> Option<std::time::Instant> {
        self.0.map(|_| std::time::Instant::now())
    }

    /// A stage's tables' lists made since `from` ([`BindTimer::mark`]).
    #[inline]
    pub(crate) fn lists(&self, from: Option<std::time::Instant>) {
        if let Some(from) = from {
            add_ns(&BIND_LISTS_NS, from);
        }
    }
}

impl Drop for BindTimer {
    #[inline]
    fn drop(&mut self) {
        if let Some(start) = self.0 {
            BIND_COUNT.fetch_add(1, Ordering::Relaxed);
            add_ns(&BIND_NS, start);
        }
    }
}

/// Per frame, in ms: all of the binds, the part before the stages, the
/// lists, and the rest (never below zero).
fn bind_parts(frames: f64, total_ns: u64, setup_ns: u64, lists_ns: u64) -> [f64; 4] {
    let ms = |ns: u64| ns as f64 / 1e6 / frames;
    [ms(total_ns), ms(setup_ns), ms(lists_ns), ms(total_ns.saturating_sub(setup_ns).saturating_sub(lists_ns))]
}

/// What the binds cost over `frames` frames, when they were timed.
fn bind_line(frames: f64) {
    let binds = BIND_COUNT.swap(0, Ordering::Relaxed);
    let total = BIND_NS.swap(0, Ordering::Relaxed);
    let setup = BIND_SETUP_NS.swap(0, Ordering::Relaxed);
    let lists = BIND_LISTS_NS.swap(0, Ordering::Relaxed);
    if binds == 0 {
        return;
    }
    let [total_ms, setup_ms, lists_ms, rest_ms] = bind_parts(frames, total, setup, lists);
    tracing::info!(
        "binds a frame (SUSPECT_CARD_TIMES), summed over the recording threads: {:.0} draws and dispatches in \
         {total_ms:.2} ms ({:.2} us each): heaps, root signature and pipeline {setup_ms:.2} ms, tables' lists \
         {lists_ms:.2} ms, root views, user data and title memory {rest_ms:.2} ms",
        binds as f64 / frames,
        total as f64 / 1e3 / binds as f64,
    );
}

/// Adds `start.elapsed()` in microseconds to `us` and one to `count`.
#[inline]
pub(crate) fn note_wait(count: &AtomicU64, us: &AtomicU64, start: std::time::Instant) {
    count.fetch_add(1, Ordering::Relaxed);
    us.fetch_add(start.elapsed().as_micros() as u64, Ordering::Relaxed);
}

/// Per-frame samples of the submission thread's prep, thin and pipeline
/// waits, in microseconds, since the last line.
#[derive(Default)]
pub(crate) struct CpuWork {
    prep: Vec<u32>,
    thin: Vec<u32>,
    pso: Vec<u32>,
}

/// Average, 99th percentile and largest of `samples` in milliseconds; sorts.
fn spread(samples: &mut [u32]) -> [f64; 3] {
    if samples.is_empty() {
        return [0.0; 3];
    }
    samples.sort_unstable();
    let sum: u64 = samples.iter().map(|&v| u64::from(v)).sum();
    let p99 = samples[(samples.len() * 99).div_ceil(100).saturating_sub(1)];
    [sum as f64 / samples.len() as f64 / 1e3, f64::from(p99) / 1e3, f64::from(samples[samples.len() - 1]) / 1e3]
}

impl CpuWork {
    pub(crate) fn frame(&mut self, prep_us: u64, thin_us: u64, pso_us: u64) {
        let clamp = |v: u64| v.min(u64::from(u32::MAX)) as u32;
        self.prep.push(clamp(prep_us));
        self.thin.push(clamp(thin_us));
        self.pso.push(clamp(pso_us));
    }

    /// The line, and a fresh start. Nothing when no frame was counted.
    pub(crate) fn line(&mut self) {
        let frames = self.prep.len();
        if frames == 0 {
            return;
        }
        let [prep, thin, pso] = [&mut self.prep, &mut self.thin, &mut self.pso].map(|v| spread(v));
        let n = frames as f64;
        let take = |c: &AtomicU64| c.swap(0, Ordering::Relaxed) as f64 / n;
        let record_ms = take(&RECORD_US) / 1e3;
        let chunks = take(&RECORD_CHUNKS);
        let pass_waits = take(&HEAP_PASS_WAITS);
        let pass_ms = take(&HEAP_PASS_WAIT_US) / 1e3;
        let owed = take(&HEAP_PASS_OWED);
        let entry_waits = take(&ENTRY_WAITS);
        let entry_ms = take(&ENTRY_WAIT_US) / 1e3;
        let busy = take(&ENTRY_BUSY);
        let parks = take(&RECORD_PARKS);
        tracing::info!(
            "cpu frame work over {frames} frames: prep_ms avg {:.2} p99 {:.1} max {:.1}; thin_wait_ms avg {:.2} p99 {:.1} \
             max {:.1}; pso_wait_ms avg {:.2} p99 {:.1} max {:.1}; recording_ms {record_ms:.2} a frame in {chunks:.1} \
             chunks; lock waits a frame: heap pass {pass_ms:.3} ms in {pass_waits:.2} waits ({owed:.2} owed to the \
             close), view entries {entry_ms:.3} ms in {entry_waits:.2} waits ({busy:.2} made directly), descriptor \
             reads {parks:.2} parks",
            prep[0], prep[1], prep[2], thin[0], thin[1], thin[2], pso[0], pso[1], pso[2],
        );
        self.prep.clear();
        self.thin.clear();
        self.pso.clear();
        caches_line(n);
        more_line(n);
        bind_line(n);
        thin_line(n);
    }
}

/// The second pass of VODKA's CPU frame work over `frames` frames: how often
/// each piece found something to save.
fn more_line(frames: f64) {
    let take = |c: &AtomicU64| c.swap(0, Ordering::Relaxed) as f64 / frames;
    let skipped = take(&EMPTY_LISTS_SKIPPED);
    let (found, built) = (take(&TRANSIENT_TABLES_FOUND), take(&TRANSIENT_TABLES_BUILT));
    let spared = take(&HELD_SPARED);
    let pins = take(&RETAINS_SPARED);
    tracing::info!(
        "cpu frame work more a frame: empty deferred lists skipped {skipped:.2}; transient table lists found again \
         {found:.1} built {built:.1}; held resources spared {spared:.1}; object pins spared {pins:.1}"
    );
}

/// The draw states' caches of table entries over `frames` frames: lookups
/// that found their answer, and those that did not.
fn caches_line(frames: f64) {
    let take = |c: &AtomicU64| c.swap(0, Ordering::Relaxed) as f64 / frames;
    let [memo_hits, memo_misses] = crate::draw::STAGED_MEMO_COUNTS.each_ref().map(take);
    let [raw_hits, raw_made] = crate::draw::TABLE_RAW_COUNTS.each_ref().map(take);
    if memo_hits + memo_misses + raw_hits + raw_made == 0.0 {
        return;
    }
    let share = |a: f64, b: f64| if a + b > 0.0 { 100.0 * a / (a + b) } else { 0.0 };
    tracing::info!(
        "draw caches a frame: staged slot memo {memo_hits:.0} hits {memo_misses:.0} misses ({:.0}% found); raw views \
         of constants {raw_hits:.0} reused {raw_made:.0} made ({:.0}% reused)",
        share(memo_hits, memo_misses),
        share(raw_hits, raw_made),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spread_gives_average_p99_and_largest_in_ms() {
        let mut v: Vec<u32> = (1..=100).map(|i| i * 1000).collect();
        let [avg, p99, max] = spread(&mut v);
        assert!((avg - 50.5).abs() < 1e-9);
        assert!((p99 - 99.0).abs() < 1e-9);
        assert!((max - 100.0).abs() < 1e-9);
        assert_eq!(spread(&mut []), [0.0; 3]);
        assert_eq!(spread(&mut [2500]), [2.5, 2.5, 2.5]);
    }

    #[test]
    fn bind_parts_are_per_frame_ms_and_the_rest_never_below_zero() {
        let [total, setup, lists, rest] = bind_parts(2.0, 10_000_000, 2_000_000, 4_000_000);
        assert!((total - 5.0).abs() < 1e-9 && (setup - 1.0).abs() < 1e-9 && (lists - 2.0).abs() < 1e-9);
        assert!((rest - 2.0).abs() < 1e-9);
        // Parts read at other moments than the total can add up past it.
        assert_eq!(bind_parts(1.0, 1_000_000, 900_000, 900_000)[3], 0.0);
    }

    #[test]
    fn an_untimed_bind_reads_no_clock() {
        let timer = BindTimer(None);
        assert!(timer.mark().is_none());
        timer.setup_done();
        timer.lists(None);
        let timed = BindTimer(Some(std::time::Instant::now()));
        assert!(timed.mark().is_some());
    }

    #[test]
    fn the_rest_of_a_thin_wait_is_never_below_zero() {
        // Pure: the statics are shared with every test that writes a line.
        assert_eq!(thin_rest(1_000, 2_000, 3_000, 10_000), 4_000);
        assert_eq!(thin_rest(500, 500, 500, 1_000), 0);
        assert_eq!(thin_rest(u64::MAX, 1, 1, 5), 0);
    }

    #[test]
    fn a_line_starts_the_next_window_empty() {
        let mut work = CpuWork::default();
        work.frame(1000, 2000, u64::MAX);
        assert_eq!(work.pso, [u32::MAX]);
        work.line();
        assert!(work.prep.is_empty() && work.thin.is_empty() && work.pso.is_empty());
    }
}
