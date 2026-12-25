//! V3.0 (T8): the list fence's quarantine on the device
//! (`crate::core3::lifetime`, its module comment): driven by the fence's
//! router ([`tick`]) and told of every title list closed ([`closed`]).
//! With the core off (`BOGDY_CORE_V3=0`, `BOGDY_CORE_V3_QUARANTINE=0`):
//! one atomic load per closed list and nothing else.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use windows::Win32::Graphics::Direct3D12::{ID3D12Heap, ID3D12Pageable};
use windows::core::Interface;

use crate::core3::lifetime::{Act, Phase, QUARANTINE_AFTER, Quarantine};

static Q: Mutex<Option<Quarantine<ID3D12Pageable>>> = Mutex::new(None);

/// Whether a quarantine is planned or evicted: a closed list takes the lock
/// only then.
static WATCHING: AtomicBool = AtomicBool::new(false);

fn q() -> std::sync::MutexGuard<'static, Option<Quarantine<ID3D12Pageable>>> {
    Q.lock().unwrap_or_else(|e| e.into_inner())
}

/// `BOGDY_CORE_V3_QUARANTINE_AFTER` (submissions; 0 never; unset
/// [`QUARANTINE_AFTER`]). Read once.
fn after() -> u64 {
    static AFTER: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *AFTER.get_or_init(|| {
        bogdy_core::switches::var("BOGDY_CORE_V3_QUARANTINE_AFTER")
            .and_then(|v| v.trim().parse::<u64>().ok())
            .unwrap_or(QUARANTINE_AFTER)
    })
}

/// Audit B/C 9: the quarantine's look ([`tick`]) runs at most this often
/// (its plans wait for hundreds of submissions anyway), not at every wake of
/// the router (each hand-off: about one a submission).
const TICK_MS: u64 = 250;

/// The core's clock at the last look ([`tick_due`]); `u64::MAX`: none yet.
static LAST_TICK: AtomicU64 = AtomicU64::new(u64::MAX);

/// Whether a look is due at `now` (ms), `every` ms after the last one kept
/// in `last`; if so, `now` is kept. The first call is always due.
fn tick_due(last: &AtomicU64, now: u64, every: u64) -> bool {
    let at = last.load(Ordering::Relaxed);
    if at != u64::MAX && now < at.saturating_add(every) {
        return false;
    }
    last.compare_exchange(at, now, Ordering::Relaxed, Ordering::Relaxed).is_ok()
}

/// A card heap among what waits, as a reference of ours, with its size: a
/// released heap of ours, or a heap retired as such; `None` otherwise.
fn pageable(object: &dyn std::any::Any) -> Option<(ID3D12Pageable, u64)> {
    let (heap, size) = crate::heaps::released_card_heap(object).or_else(|| {
        let heap = object.downcast_ref::<ID3D12Heap>()?;
        // SAFETY: a plain query of a live heap.
        crate::core3::osmem::on_card(heap).then(|| (heap.clone(), unsafe { heap.GetDesc() }.SizeInBytes))
    })?;
    heap.cast::<ID3D12Pageable>().ok().map(|p| (p, size))
}

/// On the fence's router, every few seconds: plans, evicts once the card has
/// finished what ran at the plan, and lets our references go behind their
/// fence. Holds the quarantine's lock across an eviction, so that a stale
/// list submitted meanwhile waits for it and then makes everything resident.
pub(super) fn tick() {
    if !crate::core3::quarantine_on() {
        return;
    }
    // Audit B/C 9: the router wakes at every hand-off (each submission);
    // the quarantine looks at most every [`TICK_MS`].
    if !tick_due(&LAST_TICK, crate::core3::now_ms(), TICK_MS) {
        return;
    }
    let fence = &super::LIST_FENCE;
    let mut guard = q();
    let q = guard.get_or_insert_with(Quarantine::default);
    let gone = q.reap(super::finished());
    if matches!(q.phase, Phase::Idle) && !fence.any_waiting() {
        drop(guard);
        drop(gone);
        return;
    }
    let started = super::started();
    // (The lists' ages are of the title's calls, `super::title_count`.)
    let (lists, next) = fence.lists.snapshot(super::title_started());
    let act = q.step(&lists, next, fence.any_waiting(), started, super::finished(), after());
    if let Act::Evict { from, cut } = act {
        let (kept, bytes) = fence.with_waiting(|waiting| {
            let (mut kept, mut bytes) = (Vec::new(), 0u64);
            waiting.visit_between(from, cut, |f| {
                if let Some((p, size)) = pageable(&*f.object.0) {
                    kept.push(p);
                    bytes += size;
                }
            });
            (kept, bytes)
        });
        let result = crate::core3::osmem::evict(&kept);
        let n = kept.len();
        q.evicted(kept, bytes);
        match result {
            Ok(()) if n == 0 => {}
            Ok(()) => tracing::warn!(
                heaps = n,
                mb = bytes >> 20,
                from,
                cut,
                "memory core V3: a title list kept open and unsent; {n} card heaps ({} MB) waiting only for it \
                 evicted, not freed (made resident again if it is sent; freed once it is closed; `from` > 0: one \
                 more eviction past the last cut while it stays open)",
                bytes >> 20
            ),
            Err(e) => tracing::warn!(error = %e, heaps = n, "memory core V3: the quarantine's eviction failed; they stay held"),
        }
    }
    WATCHING.store(q.watching(), Ordering::Release);
    drop(guard);
    drop(gone);
}

/// The title list of `token` was closed: `sent` (submitted, at its
/// submission's start, before its lists run) or discarded. One atomic load
/// unless a quarantine is planned or evicted.
pub(super) fn closed(token: u64, sent: bool) {
    if token == 0 || !WATCHING.load(Ordering::Acquire) {
        return;
    }
    let mut guard = q();
    let Some(q) = guard.as_mut() else { return };
    // What to make resident, taken before the quarantine may end.
    let refs: Vec<ID3D12Pageable> = match &q.phase {
        Phase::Evicted { kept, stale, resident: false, .. } if sent && stale.contains(&token) => kept.clone(),
        _ => Vec::new(),
    };
    // (The fallback: a stale list on its way is made resident by
    // [`before_submit`], off the submission's lock; this is reached only by a
    // list evicted between that look and its submission's start.)
    if q.closed(token, sent, super::started()) == Act::MakeResident {
        match make_resident_or_retry(&refs) {
            Ok(()) => tracing::warn!(
                heaps = refs.len(),
                "memory core V3: a quarantined title list was sent after all; its heaps were made resident before it runs"
            ),
            Err(e) => {
                UNRESIDENT_RUNS.fetch_add(1, Ordering::Relaxed);
                tracing::error!(
                    error = %e,
                    heaps = refs.len(),
                    "memory core V3: a quarantined title list was sent after all, at its submission's start, and its \
                     heaps could not be made resident even after the cache gave room (counted in the closing line)"
                );
            }
        }
    }
    WATCHING.store(q.watching(), Ordering::Release);
}

/// Audit B/C 5: makes resident a quarantine's lists may not run without
/// failed, and lists not run for it (`before_submit`); lists that ran at a
/// submission's start without (`closed`'s fallback).
static RESIDENT_FAILED: AtomicU64 = AtomicU64::new(0);
static SKIPPED: AtomicU64 = AtomicU64::new(0);
static UNRESIDENT_RUNS: AtomicU64 = AtomicU64::new(0);

/// Whether a closed list or a list on its way must take the quarantine's
/// lock (one atomic load).
pub(super) fn watching() -> bool {
    WATCHING.load(Ordering::Acquire)
}

/// Audit B/C 5: the title lists of `tokens` are on their way to a
/// submission, before its lock where the caller can (`Host::execute`,
/// `Host::execute_late_group`). If one of them is stale in an eviction,
/// everything evicted is made resident now, early and off the submission's
/// lock; if that fails, the cache gives room and it is tried again, and if
/// it still fails the stale lists among `tokens` come back: the caller does
/// not run them (a page fault, DEVICE_REMOVED, otherwise), says so loudly and
/// discards their numbers. One atomic load unless a quarantine is planned or
/// evicted.
pub(super) fn before_submit(tokens: &[u64]) -> Vec<u64> {
    if tokens.is_empty() || !WATCHING.load(Ordering::Acquire) {
        return Vec::new();
    }
    let mut guard = q();
    let Some(q) = guard.as_mut() else { return Vec::new() };
    let mut skip = Vec::new();
    if q.sending(tokens) == Act::MakeResident {
        let refs: Vec<ID3D12Pageable> = match &q.phase {
            Phase::Evicted { kept, .. } => kept.clone(),
            _ => Vec::new(),
        };
        match make_resident_or_retry(&refs) {
            Ok(()) => {
                q.made_resident(true);
                tracing::warn!(
                    heaps = refs.len(),
                    "memory core V3: a quarantined title list is being sent after all; its heaps were made resident \
                     before its submission"
                );
            }
            Err(e) => {
                q.made_resident(false);
                skip = q.stale_among(tokens);
                let n = SKIPPED.fetch_add(skip.len() as u64, Ordering::Relaxed) + skip.len() as u64;
                tracing::error!(
                    error = %e,
                    heaps = refs.len(),
                    lists = skip.len(),
                    skipped = n,
                    "memory core V3: a quarantined title list is being sent after all and its heaps could not be made \
                     resident even after the cache gave room; THE LIST IS NOT RUN (a frame may miss some drawing; \
                     running it would read evicted memory and remove the device). Counted in the closing line."
                );
            }
        }
    }
    WATCHING.store(q.watching(), Ordering::Release);
    skip
}

/// `MakeResident` of `refs`; if it fails (the card is full), the cache and
/// the empty card heaps give room and it is tried once more.
fn make_resident_or_retry(refs: &[ID3D12Pageable]) -> windows::core::Result<()> {
    let Err(first) = crate::core3::osmem::make_resident(refs) else { return Ok(()) };
    RESIDENT_FAILED.fetch_add(1, Ordering::Relaxed);
    let (heaps, bytes) = crate::heaps::shed_empty_card_heaps();
    // The texture cache gives up as much at its next look.
    crate::core3::budget::ask_trim(bytes.max(crate::core3::residency::ROOM_PENDING_MOST));
    tracing::warn!(
        error = %first,
        shed_heaps = heaps,
        shed_mb = bytes >> 20,
        "memory core V3: making a quarantine's heaps resident failed; empty card heaps given back and the texture \
         cache asked for room, trying once more"
    );
    crate::core3::osmem::make_resident(refs).inspect_err(|_| {
        RESIDENT_FAILED.fetch_add(1, Ordering::Relaxed);
    })
}

/// Audit B/C 5's figures for the closing line: makes resident that failed,
/// lists not run for it, lists run without.
pub(crate) fn troubles() -> [u64; 3] {
    [RESIDENT_FAILED.load(Ordering::Relaxed), SKIPPED.load(Ordering::Relaxed), UNRESIDENT_RUNS.load(Ordering::Relaxed)]
}

/// The quarantine's figures for the core's lines: planned, evicted, made
/// resident again, heaps evicted, MB evicted, heaps evicted now, references
/// waiting for their fence.
pub(crate) fn counts() -> [u64; 7] {
    let guard = q();
    guard.as_ref().map_or([0; 7], |q| {
        [q.counts[0], q.counts[1], q.counts[2], q.counts[3], q.bytes >> 20, q.evicted_now() as u64, q.after.len() as u64]
    })
}

#[cfg(test)]
mod tests {
    use super::super::listfence::{Lists, Opener, Opening, Waiting};
    use super::*;

    /// Audit B/C 9: the look runs at most every `every` ms, the first call always.
    #[test]
    fn should_look_at_most_every_tick() {
        let last = AtomicU64::new(u64::MAX);
        assert!(tick_due(&last, 0, TICK_MS), "the first look");
        assert!(!tick_due(&last, TICK_MS - 1, TICK_MS));
        assert!(tick_due(&last, TICK_MS, TICK_MS));
        assert!(!tick_due(&last, TICK_MS + 10, TICK_MS));
        assert!(tick_due(&last, 10 * TICK_MS, TICK_MS));
    }

    /// The core's ON path end to end on the ledger, without a device (audit B/C 1, 2, 5): the
    /// run of 19-12, a list opened at the start and never sent while thousands of lists are
    /// opened and sent and objects retired every submission. The quarantine, driven as `tick`
    /// drives it (snapshot, step, the objects between two cuts), keeps evicting the new tail:
    /// at the end almost nothing retired is left resident; nothing evicted was retired while a
    /// young list was out; and once the stale list is sent, everything is made resident first.
    #[test]
    fn should_keep_the_memory_of_a_list_never_sent_evicted_over_a_long_run() {
        let lists = Lists::new();
        let mut waiting: Waiting<u64> = Waiting::new();
        let mut q: Quarantine<u64> = Quarantine::default();
        let stale = lists.opened(Opener::own(0), Opening::Recording, 0);
        // Each retired object is its own mark (the next number when it was retired).
        let mut evicted: Vec<u64> = Vec::new();
        let mut busy = std::collections::VecDeque::new();
        let busy_opener = Opener::own(1);
        let mut started = 0u64;
        for submission in 1..=20_000u64 {
            started = submission;
            // Lists in use: each opened, kept out for three submissions, then sent; an object
            // retired every submission while they are out.
            busy.push_back(lists.opened(busy_opener, Opening::Recording, started));
            let mark = {
                let (_, next) = lists.snapshot(started);
                next
            };
            assert!(waiting.hold(&lists, mark, 1).is_none());
            if busy.len() > 3 {
                lists.closed(busy.pop_front().unwrap());
            }
            if submission % 64 == 0 {
                // The card runs two submissions behind.
                let finished = started.saturating_sub(2);
                let (out, next) = lists.snapshot(started);
                let young = out.iter().filter(|l| l.age <= QUARANTINE_AFTER).map(|l| l.number).min().unwrap();
                if let Act::Evict { from, cut } = q.step(&out, next, !waiting.is_empty(), started, finished, QUARANTINE_AFTER) {
                    let mut new = Vec::new();
                    waiting.visit_between(from, cut, |o| new.push(*o));
                    // Only what waits for lists older than every list in use (never what a list
                    // in use may name: retired with it out, marked past its number).
                    assert!(new.iter().all(|&m| m <= young), "evicted under a list in use (young {young})");
                    evicted.extend(new.iter().copied());
                    q.evicted(new, 0);
                }
            }
        }
        let retired = waiting.counts()[0];
        assert_eq!(retired, 20_000, "all of it waits for the list never sent");
        // Evicted once each.
        let mut once = evicted.clone();
        once.sort_unstable();
        once.dedup();
        assert_eq!(once.len(), evicted.len(), "each evicted once");
        // The tail left resident is bounded by the quarantine's age and the look's period,
        // not by the run's length.
        let left = retired - evicted.len() as u64;
        assert!(left <= 2 * QUARANTINE_AFTER + 2 * 64, "left resident: {left}");
        assert!(q.counts[1] > 10, "evicted again and again: {:?}", q.counts);
        // Sent after all: made resident on its way, before its submission.
        assert_eq!(q.sending(&[stale]), Act::MakeResident);
        q.made_resident(true);
        assert_eq!(q.closed(stale, true, started + 1), Act::Nothing);
        assert_eq!(q.reap(started + 1).len(), evicted.len());
    }
}
