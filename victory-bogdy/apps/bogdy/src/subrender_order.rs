//! `BOGDY_SUBRENDER_ORDER` (V2.8, CPU, opt-in, off by default): which
//! parallel render phase each recording thread takes next.
//!
//! The title queues a frame's parallel render phases in its own order and
//! each recording thread (`subrender`) takes the next one. When a long phase
//! sits late in that order, the frame waits for it after the short ones are
//! done. The policy here lets most threads take the long phases first:
//!
//! - With the batch queued, the phases whose measured duration (an average
//!   over earlier frames, by phase number) is at least [`LONG_FIRST_NS`]
//!   are taken first, longest to shortest; the rest follow in the title's
//!   order.
//! - On each later take, a phase at least [`JUMP_NS`] longer than the head of
//!   that order is taken instead of the head (it was queued late, or its
//!   estimate grew).
//! - Two threads ([`GUARD_THREADS`], the highest-numbered ones) always take
//!   in the title's order: the earliest phase not yet taken. The title's
//!   descriptor ring is consumed in its order; with every thread taking out
//!   of order the ring's next consumer may never be taken and every thread
//!   waits (a hang seen where this was first tried).
//!
//! Command lists are still submitted in the title's order, so the picture
//! does not change; only which thread records which phase, and when.
//!
//! State of the integration: the policy is complete and tested here, and the
//! durations are measured live in `frame_render_phase_invoke` (`hooks.rs`)
//! when the switch is on. The take itself (the pop from the title's phase
//! queue by a recording thread, inside `frame_run_render_phases` and the
//! workers' task function) has no site in our build tables yet, so the
//! title's order is not changed: with the switch on, the engine measures
//! and logs the order it would use. What is left is noted above the tests.
//!
//! Idea from clancy-larp c36dc89 and 43b986f (GPL-3.0-or-later); own
//! implementation (see NOTICE.md).

// `Batch` has no caller outside the tests until the take site is known.
#![cfg_attr(not(test), allow(dead_code))]

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

/// A phase measured at least this long goes to the front of the batch.
pub const LONG_FIRST_NS: u32 = 1_200_000;
/// A phase at least this much longer than the head is taken instead of it.
pub const JUMP_NS: u32 = 3_000_000;
/// Threads that always take in the title's order.
pub const GUARD_THREADS: usize = 2;
/// Phase numbers kept (the title's are below 64; the record's field is 32
/// bits, a larger number is folded and only shares an estimate).
const IDS: usize = 256;

/// Whether `BOGDY_SUBRENDER_ORDER` asks for the policy: `1` (or `on`,
/// `true`, `yes`); anything else, and unset, is off.
#[must_use]
pub fn parse_switch(value: Option<&str>) -> bool {
    matches!(value.map(str::trim), Some("1" | "on" | "true" | "yes"))
}

/// The switch, read once.
pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = parse_switch(std::env::var("BOGDY_SUBRENDER_ORDER").ok().as_deref());
        if on {
            tracing::info!(
                "subrender order (BOGDY_SUBRENDER_ORDER): measuring render phases; the take site is not known for \
                 this build, so the title's order is kept"
            );
        }
        on
    })
}

/// Average duration of each phase number, in nanoseconds (0: never seen).
/// Written by every recording thread without locks.
pub struct Durations {
    ns: [AtomicU32; IDS],
    samples: AtomicU64,
}

impl Default for Durations {
    fn default() -> Self {
        Self::new()
    }
}

impl Durations {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            ns: [const { AtomicU32::new(0) }; IDS],
            samples: AtomicU64::new(0),
        }
    }

    /// Adds a measured duration of phase `id`: the first sets the estimate,
    /// later ones move it an eighth of the way (an EMA that follows a scene
    /// change within a few dozen frames and ignores a single spike).
    /// Returns the phases measured so far, this one included.
    pub fn record(&self, id: u32, ns: u64) -> u64 {
        let sample = u32::try_from(ns).unwrap_or(u32::MAX).max(1);
        let cell = &self.ns[id as usize % IDS];
        let _ = cell.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |old| {
            Some(if old == 0 { sample } else { ema(old, sample) })
        });
        self.samples.fetch_add(1, Ordering::Relaxed) + 1
    }

    /// The estimate of phase `id` in nanoseconds, 0 if never measured.
    #[must_use]
    pub fn estimate(&self, id: u32) -> u32 {
        self.ns[id as usize % IDS].load(Ordering::Relaxed)
    }

    /// Phases measured so far.
    #[must_use]
    pub fn samples(&self) -> u64 {
        self.samples.load(Ordering::Relaxed)
    }

    /// The phases at least [`LONG_FIRST_NS`] long, longest first: what the
    /// policy would move to the front of a batch.
    #[must_use]
    pub fn long_phases(&self) -> Vec<(u32, u32)> {
        let mut long: Vec<(u32, u32)> = (0..IDS as u32)
            .map(|id| (id, self.estimate(id)))
            .filter(|&(_, ns)| ns >= LONG_FIRST_NS)
            .collect();
        long.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        long
    }
}

/// `old + (sample - old) / 8`, without overflow.
fn ema(old: u32, sample: u32) -> u32 {
    let (old, sample) = (i64::from(old), i64::from(sample));
    u32::try_from(old + (sample - old) / 8)
        .unwrap_or(u32::MAX)
        .max(1)
}

/// The live estimates, fed by `frame_render_phase_invoke`.
pub static DURATIONS: Durations = Durations::new();

/// Phases between two log lines of what the policy would move forward.
const LOG_EVERY: u64 = 20_000;

/// A phase the title just recorded (`id`, `ns`), from the phase hook while
/// the switch is on; now and then logs the phases the policy would take
/// first.
pub fn measured(id: u32, ns: u64) {
    if DURATIONS.record(id, ns).is_multiple_of(LOG_EVERY) {
        let long: Vec<String> = DURATIONS
            .long_phases()
            .iter()
            .map(|&(id, ns)| format!("{id}: {:.2} ms", f64::from(ns) / 1e6))
            .collect();
        tracing::info!(
            "subrender order: phases >= 1.2 ms (would be taken first): [{}]",
            long.join(", ")
        );
    }
}

/// Whether recording thread `thread` of `threads` always takes in the
/// title's order.
#[must_use]
pub const fn is_guard(thread: usize, threads: usize) -> bool {
    thread + GUARD_THREADS >= threads
}

/// One frame's queue of parallel phases as the policy sees it. Positions
/// are the title's order (0 first); estimates are in nanoseconds.
#[derive(Debug, Clone)]
pub struct Batch {
    on: bool,
    est: Vec<u32>,
    taken: Vec<bool>,
    /// The policy's order of positions, made at the first take.
    order: Vec<usize>,
    sorted: bool,
    /// First index of `order` that may be not taken.
    cursor: usize,
    /// First position (title's order) that may be not taken.
    next: usize,
}

impl Batch {
    /// An empty batch; with `on` false every take is in the title's order.
    #[must_use]
    pub const fn new(on: bool) -> Self {
        Self {
            on,
            est: Vec::new(),
            taken: Vec::new(),
            order: Vec::new(),
            sorted: false,
            cursor: 0,
            next: 0,
        }
    }

    /// A batch of phases with these estimates, queued in this order.
    #[must_use]
    pub fn with_estimates(on: bool, est: &[u32]) -> Self {
        let mut batch = Self::new(on);
        for &ns in est {
            batch.push(ns);
        }
        batch
    }

    /// Queues a phase behind the others; its position.
    pub fn push(&mut self, est_ns: u32) -> usize {
        let at = self.est.len();
        self.est.push(est_ns);
        self.taken.push(false);
        if self.sorted {
            // Queued after the batch was ordered: behind everything, in the
            // title's order; the jump rule can still bring it forward.
            self.order.push(at);
        }
        at
    }

    /// Phases not yet taken.
    #[must_use]
    pub fn remaining(&self) -> usize {
        self.taken.iter().filter(|&&t| !t).count()
    }

    /// The position recording thread `thread` (0-based, of `threads`) takes,
    /// or `None` when every phase is taken.
    pub fn take(&mut self, thread: usize, threads: usize) -> Option<usize> {
        let at = if !self.on || is_guard(thread, threads) {
            self.in_order()?
        } else {
            self.by_policy()?
        };
        self.taken[at] = true;
        Some(at)
    }

    /// The earliest position not taken.
    fn in_order(&mut self) -> Option<usize> {
        while self.next < self.taken.len() && self.taken[self.next] {
            self.next += 1;
        }
        (self.next < self.taken.len()).then_some(self.next)
    }

    fn by_policy(&mut self) -> Option<usize> {
        if !self.sorted {
            self.sort_long_first();
        }
        while self.cursor < self.order.len() && self.taken[self.order[self.cursor]] {
            self.cursor += 1;
        }
        let head = *self.order.get(self.cursor)?;
        // The longest phase not taken; on a tie the earliest.
        let longest = (0..self.est.len())
            .filter(|&p| !self.taken[p])
            .max_by(|&a, &b| self.est[a].cmp(&self.est[b]).then(b.cmp(&a)))?;
        Some(
            if self.est[longest] >= self.est[head].saturating_add(JUMP_NS) {
                longest
            } else {
                head
            },
        )
    }

    /// Long phases first, longest to shortest (the title's order on a tie),
    /// then the rest in the title's order.
    fn sort_long_first(&mut self) {
        let mut long: Vec<usize> = (0..self.est.len())
            .filter(|&p| self.est[p] >= LONG_FIRST_NS)
            .collect();
        long.sort_by(|&a, &b| self.est[b].cmp(&self.est[a]).then(a.cmp(&b)));
        self.order = long;
        self.order
            .extend((0..self.est.len()).filter(|&p| self.est[p] < LONG_FIRST_NS));
        self.sorted = true;
        self.cursor = 0;
    }
}

// What is left to make the policy change the title's order:
//
//
// 1. Find, in `frame_run_render_phases` (`Subrender::run_phases`) and in the
//    recording workers' task function (the caller of
//    `frame_render_phase_invoke` on a worker, `RenderPhases::invoke`), the
//    instruction sequence where a worker takes the next phase record from
//    the batch (an index or pointer load and its interlocked increment).
// 2. Record in `bogdy_game` per build hash: the site's RVA and its exact
//    bytes (a `Site`), the batch's base and count registers, and which
//    worker is taking (its number: the TLS index byte at
//    `Subrender::index_at`).
// 3. Replace the take with a call stub (`bogdy_loader::call_stub`, which
//    compares the old bytes) into a routine that keeps a `Batch` for the
//    frame (reset where `frame_run_render_phases` starts) and returns
//    `Batch::take` for that worker. Guard threads, and the switch off, keep
//    the title's order.
// 4. Check that submission still follows the title's order and that the
//    title's wait for each phase is by record, not by take count; play with
//    six and eight recording threads, the switch on and off.

#[cfg(test)]
mod tests {
    use super::*;

    const MS: u32 = 1_000_000;

    /// Every take until the batch is empty, threads taking round robin.
    fn drain(batch: &mut Batch, threads: usize) -> Vec<(usize, usize)> {
        let mut takes = Vec::new();
        let mut thread = 0;
        while let Some(at) = batch.take(thread, threads) {
            takes.push((thread, at));
            thread = (thread + 1) % threads;
        }
        takes
    }

    #[test]
    fn switch_parses_one_and_defaults_off() {
        assert!(parse_switch(Some("1")));
        assert!(parse_switch(Some(" on ")));
        assert!(!parse_switch(Some("0")));
        assert!(!parse_switch(Some("")));
        assert!(!parse_switch(Some("2")));
        assert!(!parse_switch(None));
    }

    #[test]
    fn off_takes_in_title_order_for_every_thread() {
        let mut batch = Batch::with_estimates(false, &[MS / 2, 9 * MS, 2 * MS, 7 * MS, 0]);
        let order: Vec<usize> = drain(&mut batch, 8).into_iter().map(|(_, at)| at).collect();
        assert_eq!(order, [0, 1, 2, 3, 4]);
    }

    #[test]
    fn long_phases_first_longest_to_shortest_then_title_order() {
        // Positions: 0 short, 1 long 2 ms, 2 short, 3 long 5 ms, 4 exactly
        // 1.2 ms (counts as long), 5 short.
        let mut batch = Batch::with_estimates(
            true,
            &[MS / 2, 2 * MS, MS / 4, 5 * MS, LONG_FIRST_NS, MS / 10],
        );
        // Thread 0 of 8 is never a guard.
        let order: Vec<usize> = std::iter::from_fn(|| batch.take(0, 8)).collect();
        assert_eq!(order, [3, 1, 4, 0, 2, 5]);
    }

    #[test]
    fn guard_threads_take_the_earliest_left() {
        let mut batch = Batch::with_estimates(true, &[MS / 2, MS / 2, 9 * MS, 4 * MS]);
        assert!(is_guard(6, 8) && is_guard(7, 8) && !is_guard(5, 8));
        assert_eq!(batch.take(0, 8), Some(2));
        assert_eq!(batch.remaining(), 3);
        assert_eq!(batch.take(7, 8), Some(0));
        assert_eq!(batch.take(6, 8), Some(1));
        assert_eq!(batch.take(1, 8), Some(3));
        assert_eq!(batch.take(6, 8), None);
    }

    #[test]
    fn two_threads_or_fewer_are_all_guards() {
        let mut batch = Batch::with_estimates(true, &[0, 9 * MS, 5 * MS]);
        let order: Vec<usize> = drain(&mut batch, 2).into_iter().map(|(_, at)| at).collect();
        assert_eq!(order, [0, 1, 2]);
    }

    #[test]
    fn late_long_phase_jumps_ahead_of_the_head() {
        let mut batch = Batch::with_estimates(true, &[MS / 2, MS / 2, MS / 2]);
        assert_eq!(batch.take(0, 8), Some(0));
        // Queued after the batch was ordered: 3.5 ms is >= 0.5 + 3 ms.
        let late = batch.push(MS * 7 / 2);
        assert_eq!(batch.take(0, 8), Some(late));
        // 3.4 ms is not 3 ms longer than a 0.5 ms head: stays behind.
        let short_late = batch.push(MS * 34 / 10);
        assert_eq!(batch.take(0, 8), Some(1));
        assert_eq!(batch.take(0, 8), Some(2));
        assert_eq!(batch.take(0, 8), Some(short_late));
        assert_eq!(batch.take(0, 8), None);
    }

    #[test]
    fn every_phase_taken_once_guards_in_order_deterministic() {
        // A small deterministic generator: many batch shapes and thread counts.
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for _ in 0..500 {
            let len = (next() % 40) as usize;
            let est: Vec<u32> = (0..len)
                .map(|_| (next() % u64::from(8 * MS)) as u32)
                .collect();
            let threads = 1 + (next() % 8) as usize;
            let picks: Vec<usize> = (0..len + 1)
                .map(|_| (next() % threads as u64) as usize)
                .collect();
            let run = || {
                let mut batch = Batch::with_estimates(true, &est);
                let mut takes = Vec::new();
                for &thread in &picks {
                    let left: Vec<usize> = (0..len).filter(|&p| !batch.taken[p]).collect();
                    match batch.take(thread, threads) {
                        Some(at) => {
                            if is_guard(thread, threads) {
                                assert_eq!(
                                    Some(&at),
                                    left.first(),
                                    "a guard thread took out of order"
                                );
                            }
                            takes.push(at);
                        }
                        None => assert!(left.is_empty()),
                    }
                }
                takes
            };
            let takes = run();
            let mut sorted = takes.clone();
            sorted.sort_unstable();
            assert_eq!(sorted, (0..len).collect::<Vec<_>>(), "not a permutation");
            assert_eq!(run(), takes, "not deterministic");
        }
    }

    #[test]
    fn durations_average_and_fold() {
        let d = Durations::new();
        assert_eq!(d.estimate(3), 0);
        d.record(3, 1_600_000);
        assert_eq!(d.estimate(3), 1_600_000);
        d.record(3, 800_000);
        assert_eq!(d.estimate(3), 1_500_000);
        d.record(9, u64::MAX);
        assert_eq!(d.estimate(9), u32::MAX);
        d.record(5, 0);
        assert_eq!(d.estimate(5), 1, "a measured phase never reads as unseen");
        assert_eq!(d.long_phases(), [(9, u32::MAX), (3, 1_500_000)]);
        assert_eq!(d.samples(), 4);
    }
}
