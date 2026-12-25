//! The title's SysDependency job workers' sleep and wake, as LARP More
//! Better v0.7.0 changed them (`LARP_JOB_FUTEX` and the switches around it,
//! on there; credits in NOTICE.md), behind `SUSPECT_JOB_FUTEX` (on; `0` = the
//! title's own, as in 1.0.0).
//!
//! The title's wake claims a sleeping worker's slot (its awake word 0 to 1)
//! and sets the slot's event; the worker sleeps on that event with no time
//! limit. Here:
//!
//! - the wake claims only as many sleepers as the work asked for minus the
//!   workers already awake, after a full fence (`SUSPECT_SYSDEP_EXACT_WAKE`,
//!   on; a pool of more than 64 slots keeps the title's scan), and tells
//!   each claimed worker through an event of ours or its awake word;
//! - the worker spins briefly on its awake word (16 times; with
//!   `SUSPECT_PHASE_AWARE_SPIN`, 128 in the update half and none in the render
//!   half, once the render phases are tracked), then sleeps on an event of
//!   ours (`SUSPECT_SYSDEP_WAIT_MODE`, `event` by default) or on its awake
//!   word (`WaitOnAddress`), at most 50 ms at a time;
//! - before it sleeps, a worker whose pool is linked to another looks for a
//!   job queued there, and stays awake for it (`SUSPECT_SYSDEP_LINKED_RECHECK`,
//!   on);
//! - opt-in, off as in LMB: a worker woken for queued work the ask does not
//!   cover (`SUSPECT_SYSDEP_QUEUE_WAKE`), and no spin in the render half
//!   without the phase-aware spin (`SUSPECT_SYSDEP_RENDER_PARK`).
//!
//! No thread's priority changes.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering, fence};

use crate::titlesync::{COUNTS, default_on};

const SYSDEP_WAIT_TIMEOUT_MS: u32 = 50;
const SYSDEP_SPIN_ITERS: u32 = 16;
const UPDATE_SPIN_ITERS: u32 = 128;
const MAX_EXACT_SLOTS: usize = 64;
const SLOT_STRIDE: usize = 0x40;
const SLOT_POOL: usize = 0x08;
const SLOT_AWAKE: usize = 0x10;
const POOL_QUEUES: usize = 0x08;
const POOL_MAIN: usize = 0x10;
const POOL_COUNT: usize = 0x14;
const POOL_TOP_PRIORITY: usize = 0x18;
const POOL_LINKED: usize = 0x30;
const QUEUE_STRIDE: usize = 0x6008;
const QUEUE_DEQUEUE: usize = 0x04;
const QUEUE_SEQS: usize = 0x08;
const QUEUE_MASK: u32 = 0x7FF;

static ORIG_WAKE: AtomicUsize = AtomicUsize::new(0);
static READY: AtomicBool = AtomicBool::new(false);

/// The host's own kernel calls (not the title's, which go to the HLE).
mod win {
    pub(super) type Handle = *mut std::ffi::c_void;
    pub(super) const WAIT_OBJECT_0: u32 = 0;
    pub(super) const WAIT_TIMEOUT: u32 = 0x102;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub(super) fn CreateEventW(attributes: *const std::ffi::c_void, manual: i32, initial: i32, name: *const u16) -> Handle;
        pub(super) fn SetEvent(event: Handle) -> i32;
        pub(super) fn WaitForSingleObject(handle: Handle, milliseconds: u32) -> u32;
        pub(super) fn CloseHandle(handle: Handle) -> i32;
    }

    #[link(name = "api-ms-win-core-synch-l1-2-0", kind = "raw-dylib")]
    unsafe extern "system" {
        pub(super) fn WaitOnAddress(
            address: *const std::ffi::c_void,
            compare: *const std::ffi::c_void,
            size: usize,
            milliseconds: u32,
        ) -> i32;
        pub(super) fn WakeByAddressSingle(address: *const std::ffi::c_void);
    }
}

/// `SUSPECT_JOB_FUTEX` (on).
fn job_futex_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| default_on(std::env::var("SUSPECT_JOB_FUTEX").ok().as_deref()))
}

/// `SUSPECT_SYSDEP_EXACT_WAKE` (on).
fn exact_wake_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| default_on(std::env::var("SUSPECT_SYSDEP_EXACT_WAKE").ok().as_deref()))
}

/// `SUSPECT_SYSDEP_LINKED_RECHECK` (on).
fn linked_recheck_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| default_on(std::env::var("SUSPECT_SYSDEP_LINKED_RECHECK").ok().as_deref()))
}

/// `SUSPECT_PHASE_AWARE_SPIN` (on).
fn phase_aware_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| default_on(std::env::var("SUSPECT_PHASE_AWARE_SPIN").ok().as_deref()))
}

/// `SUSPECT_SYSDEP_RENDER_PARK`: only `1` or `on`.
fn parse_render_park(raw: Option<&str>) -> bool {
    raw.is_some_and(|value| {
        let value = value.trim();
        value == "1" || value.eq_ignore_ascii_case("on")
    })
}

fn render_park_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| parse_render_park(std::env::var("SUSPECT_SYSDEP_RENDER_PARK").ok().as_deref()))
}

/// `SUSPECT_SYSDEP_QUEUE_WAKE`: off unless `1` (one worker), `cap2` or `exact`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum QueueWake {
    Off,
    One,
    Cap2,
    Exact,
}

fn parse_queue_wake(raw: Option<&str>) -> QueueWake {
    match raw.unwrap_or_default().trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "on" | "yes" => QueueWake::One,
        "cap2" => QueueWake::Cap2,
        "exact" => QueueWake::Exact,
        _ => QueueWake::Off,
    }
}

fn queue_wake() -> QueueWake {
    static MODE: OnceLock<QueueWake> = OnceLock::new();
    *MODE.get_or_init(|| parse_queue_wake(std::env::var("SUSPECT_SYSDEP_QUEUE_WAKE").ok().as_deref()))
}

// The render half (`frame_run_render_phases`), process-wide: LMB's
// `phase::run_phases_enter` / `run_phases_exit`, without its thread
// priority change. Until a caller says it is inside, nothing is tracked and
// the spin is the title's 16.
static TRACK_RUN_PHASES: AtomicBool = AtomicBool::new(false);
static RUN_PHASES_WIRED: AtomicBool = AtomicBool::new(false);
static RUN_PHASES_DEPTH: AtomicU32 = AtomicU32::new(0);

struct LocalPhaseDepth(std::cell::Cell<u32>);

impl Drop for LocalPhaseDepth {
    fn drop(&mut self) {
        if self.0.get() > 0 {
            self.0.set(0);
            let _ = RUN_PHASES_DEPTH.fetch_update(Ordering::AcqRel, Ordering::Relaxed, |d| Some(d.saturating_sub(1)));
        }
    }
}

thread_local! {
    static LOCAL_RUN_PHASES_DEPTH: LocalPhaseDepth = const { LocalPhaseDepth(std::cell::Cell::new(0)) };
}

/// The render thread enters `frame_run_render_phases`. To be called from
/// its detour (`subrender.rs` `run_phases`), with [`run_phases_exit`] after
/// the original returns.
pub(crate) fn run_phases_enter() {
    RUN_PHASES_WIRED.store(true, Ordering::Relaxed);
    let became_active = TRACK_RUN_PHASES.load(Ordering::Relaxed)
        && LOCAL_RUN_PHASES_DEPTH.with(|d| {
            let cur = d.0.get();
            match cur.checked_add(1) {
                Some(next) => {
                    d.0.set(next);
                    cur == 0
                }
                None => false,
            }
        });
    if became_active {
        RUN_PHASES_DEPTH.fetch_add(1, Ordering::Release);
    }
}

/// The render thread leaves `frame_run_render_phases`.
pub(crate) fn run_phases_exit() {
    let became_inactive = TRACK_RUN_PHASES.load(Ordering::Relaxed)
        && LOCAL_RUN_PHASES_DEPTH.with(|d| {
            let cur = d.0.get();
            if cur > 0 {
                d.0.set(cur - 1);
                cur == 1
            } else {
                false
            }
        });
    if became_inactive {
        let _ = RUN_PHASES_DEPTH.fetch_update(Ordering::AcqRel, Ordering::Relaxed, |d| Some(d.saturating_sub(1)));
    }
}

#[inline]
fn in_run_phases() -> bool {
    RUN_PHASES_DEPTH.load(Ordering::Acquire) != 0
}

/// LMB `spin_iters`.
fn spin_iters(phase_aware: bool, render_park: bool, in_run_phases: bool) -> u32 {
    match (phase_aware, in_run_phases) {
        (true, true) => 0,
        (true, false) => UPDATE_SPIN_ITERS,
        (false, true) if render_park => 0,
        _ => SYSDEP_SPIN_ITERS,
    }
}

#[inline]
fn sysdep_spin_iters() -> u32 {
    if !RUN_PHASES_WIRED.load(Ordering::Relaxed) {
        return SYSDEP_SPIN_ITERS;
    }
    let phase_aware = phase_aware_enabled();
    let render_park = render_park_enabled();
    spin_iters(phase_aware, render_park, (phase_aware || render_park) && in_run_phases())
}

/// # Safety
/// `queue` is one of a pool's job rings.
unsafe fn queue_head_published(queue: usize) -> bool {
    // SAFETY: by contract.
    let dequeue = unsafe { &*((queue + QUEUE_DEQUEUE) as *const AtomicU32) }.load(Ordering::Acquire);
    // SAFETY: by contract; the index is masked to the ring.
    let seq = unsafe { &*((queue + QUEUE_SEQS + 4 * (dequeue & QUEUE_MASK) as usize) as *const AtomicU32) };
    seq.load(Ordering::Acquire) == dequeue.wrapping_add(1)
}

/// Whether a job is published at the head of any of the pool's rings.
///
/// # Safety
/// `pool` is 0 or a SysDependency pool.
unsafe fn pool_has_published_job(pool: usize) -> bool {
    if pool == 0 {
        return false;
    }
    // SAFETY: by contract.
    let top = unsafe { ((pool + POOL_TOP_PRIORITY) as *const i32).read_volatile() };
    // SAFETY: by contract.
    let queues = unsafe { ((pool + POOL_QUEUES) as *const usize).read_volatile() };
    if top < 0 || queues == 0 {
        return false;
    }
    // SAFETY: rings up to the pool's top priority.
    (0..=top as usize).rev().any(|priority| unsafe { queue_head_published(queues + priority * QUEUE_STRIDE) })
}

/// A reserved tail says nothing about how much work a consumer can take:
/// only a contiguous published prefix of each stable ring counts.
///
/// # Safety
/// `pool` is 0 or a SysDependency pool.
unsafe fn published_prefix(pool: usize, limit: usize) -> usize {
    if pool == 0 || limit == 0 {
        return 0;
    }
    // SAFETY: by contract.
    let top = unsafe { ((pool + POOL_TOP_PRIORITY) as *const i32).read_volatile() };
    // SAFETY: by contract.
    let queues = unsafe { ((pool + POOL_QUEUES) as *const usize).read_volatile() };
    if top < 0 || queues == 0 {
        return 0;
    }
    let mut total = 0;
    for level in (0..=top as usize).rev() {
        let q = queues + level * QUEUE_STRIDE;
        // SAFETY: a ring of the pool.
        let d = unsafe { &*((q + QUEUE_DEQUEUE) as *const AtomicU32) };
        total += stable_prefix(d, limit - total, |pos| {
            let offset = QUEUE_SEQS + 4 * (pos & QUEUE_MASK) as usize;
            // SAFETY: masked into the ring.
            unsafe { &*((q + offset) as *const AtomicU32) }.load(Ordering::Acquire)
        });
        if total == limit {
            break;
        }
    }
    total
}

#[inline]
fn stable_prefix(d: &AtomicU32, limit: usize, seq: impl Fn(u32) -> u32) -> usize {
    let start = d.load(Ordering::Acquire);
    let mut k = 0;
    while k < limit {
        let pos = start.wrapping_add(k as u32);
        if seq(pos) != pos.wrapping_add(1) {
            break;
        }
        k += 1;
    }
    if d.load(Ordering::Acquire) == start { k } else { 0 }
}

/// Whether the pool linked to the slot's has a job published.
///
/// # Safety
/// `slot` is a SysDependency worker slot.
unsafe fn linked_job_waiting(slot: usize) -> bool {
    fence(Ordering::SeqCst);
    // SAFETY: by contract.
    let pool = unsafe { ((slot + SLOT_POOL) as *const usize).read_volatile() };
    if pool == 0 {
        return false;
    }
    // SAFETY: the slot's pool.
    let linked = unsafe { &*((pool + POOL_LINKED) as *const AtomicUsize) }.load(Ordering::Acquire);
    // SAFETY: 0 or a pool.
    unsafe { pool_has_published_job(linked) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct WakeStats {
    woken: u32,
    awake: usize,
    sleepers: usize,
    published: usize,
    extra: u32,
    failed: u32,
}

#[cfg(test)]
fn wake_exact<'a>(n: usize, ask: i32, slot: impl Fn(usize) -> &'a AtomicU32, wake: impl FnMut(usize)) -> Option<u32> {
    wake_exact_with_stats(n, ask, QueueWake::Off, slot, wake, |_| unreachable!()).map(|stats| stats.woken)
}

/// LMB `wake_exact_with_stats` (without its trace): claims `ask` minus the
/// awake slots of the `n` (at most 64), after a full fence; with a queue
/// wake policy, a few more for published work.
fn wake_exact_with_stats<'a>(
    n: usize,
    ask: i32,
    policy: QueueWake,
    slot: impl Fn(usize) -> &'a AtomicU32,
    mut wake: impl FnMut(usize),
    snapshot: impl FnOnce(usize) -> usize,
) -> Option<WakeStats> {
    if n > MAX_EXACT_SLOTS {
        return None;
    }
    fence(Ordering::SeqCst);
    let mut need = i64::from(ask).min(n as i64);
    let mut asleep = [0u8; MAX_EXACT_SLOTS];
    let mut sleepers = 0;
    for i in 0..n {
        if slot(i).load(Ordering::SeqCst) != 0 {
            need -= 1;
        } else {
            asleep[sleepers] = i as u8;
            sleepers += 1;
        }
    }
    // A notified worker can take the last job before the producer counts it.
    let covered = need <= 0;
    let limit = match policy {
        QueueWake::Cap2 if covered => sleepers.min(2),
        QueueWake::Exact if covered => sleepers,
        QueueWake::Off => 0,
        _ => sleepers.min(1),
    };
    let published = if limit == 0 { 0 } else { snapshot(limit).min(limit) };
    let mut failed = 0;
    let mut claim = |i: u8| {
        let i = usize::from(i);
        let claimed = slot(i).compare_exchange(0, 1, Ordering::SeqCst, Ordering::Relaxed).is_ok();
        if claimed {
            wake(i);
        } else {
            failed += 1;
        }
        claimed
    };
    let mut woken = 0u32;
    for &i in &asleep[..sleepers] {
        if need <= 0 {
            break;
        }
        if claim(i) {
            woken += 1;
        }
        need -= 1;
    }
    let extra = match policy {
        // One worker: contested slots are skipped until one claim wins.
        QueueWake::One if covered && woken == 0 && published != 0 => u32::from(asleep[..sleepers].iter().any(|&i| claim(i))),
        // Here another producer's claim spends one unit of the budget.
        QueueWake::Cap2 | QueueWake::Exact if covered => asleep[..published].iter().filter(|&&i| claim(i)).count() as u32,
        _ => 0,
    };
    Some(WakeStats { woken: woken + extra, awake: n - sleepers, sleepers, published, extra, failed })
}

/// The title's every-slot wake, kept for pools of more than 64 slots and
/// for `SUSPECT_SYSDEP_EXACT_WAKE=0`: as many claims as the ask minus the
/// awake slots.
fn fallback_wake<'a>(n: usize, ask: i32, event: bool, word: impl Fn(usize) -> &'a AtomicU32, mut notify: impl FnMut(usize)) -> u32 {
    let mut need = i64::from(ask).min(n as i64);
    fence(Ordering::SeqCst);
    for i in 0..n {
        need -= i64::from(word(i).load(if event { Ordering::SeqCst } else { Ordering::Acquire }));
    }
    let mut woken = 0;
    for i in 0..n {
        if need <= 0 {
            break;
        }
        let a = word(i);
        if a.load(if event { Ordering::SeqCst } else { Ordering::Relaxed }) == 0
            && a.compare_exchange(0, 1, Ordering::SeqCst, Ordering::Relaxed).is_ok()
        {
            notify(i);
            woken += 1;
            need -= 1;
        }
    }
    woken
}

/// How a claimed worker was told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Told {
    /// Its armed event was set.
    Event,
    /// Its awake word's waiters were woken.
    Address,
    /// Nothing: it had not armed its event yet and sees the claim itself.
    Not,
}

mod worker_events {
    use super::win::{self, Handle};
    use super::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, COUNTS, Ordering, SYSDEP_WAIT_TIMEOUT_MS, Told};
    use std::sync::atomic::Ordering::{Relaxed, SeqCst};
    use std::time::{Duration, Instant};

    static ACTIVE: AtomicBool = AtomicBool::new(false);
    static RECORDS: [Record; 256] = [const { Record::new() }; 256];
    static WAIT_ERRORS: AtomicU64 = AtomicU64::new(0);
    static SIGNAL_ERRORS: AtomicU64 = AtomicU64::new(0);

    /// A worker slot's event of ours, found by the slot's address.
    #[repr(align(64))]
    pub(super) struct Record {
        key: AtomicUsize,
        handle: AtomicUsize,
        ticket: AtomicU64,
        generation: AtomicU64,
    }

    impl Record {
        pub(super) const fn new() -> Self {
            Self { key: AtomicUsize::new(0), handle: AtomicUsize::new(0), ticket: AtomicU64::new(0), generation: AtomicU64::new(0) }
        }

        fn handle(&self) -> Handle {
            self.handle.load(Relaxed) as Handle
        }

        // Only the worker owning this slot advances its generation.
        fn next_nonzero(&self) -> u64 {
            let t = self.generation.load(Relaxed).wrapping_add(1).max(1);
            self.generation.store(t, Relaxed);
            t
        }
    }

    /// `SUSPECT_SYSDEP_WAIT_MODE`: events (empty, `event`, `1`, `on`, `true`,
    /// `yes`) only for this build with the futex and the linked recheck on;
    /// `0`, `off`, `false`, `no`, `address`, `futex`, `default` = waits on
    /// the awake word.
    pub(super) fn requested(raw: Option<&str>, known: bool, futex: bool, linked: bool) -> bool {
        let value = raw.unwrap_or_default().trim();
        let is = |w: &str| value.eq_ignore_ascii_case(w);
        let reason = if ["0", "off", "false", "no", "address", "futex", "default"].into_iter().any(is) {
            return false;
        } else if value.is_empty() || ["event", "1", "on", "true", "yes"].into_iter().any(is) {
            if !known {
                "unverified image"
            } else if !futex {
                "job futex disabled"
            } else if !linked {
                "linked recheck disabled"
            } else {
                return true;
            }
        } else {
            "unknown mode"
        };
        tracing::warn!(
            value = if value.is_empty() { "event (default)" } else { value },
            reason,
            "SUSPECT_SYSDEP_WAIT_MODE: waits on the awake word instead"
        );
        false
    }

    pub(super) fn prepare(records: &[Record], mut create: impl FnMut() -> Handle, close: impl Fn(Handle)) -> bool {
        for (i, record) in records.iter().enumerate() {
            let handle = create();
            if handle.is_null() {
                let error = std::io::Error::last_os_error();
                for prior in &records[..i] {
                    close(prior.handle.swap(0, Relaxed) as Handle);
                }
                tracing::warn!(%error, "SysDependency waits: CreateEventW failed, waits on the awake word instead");
                return false;
            }
            record.handle.store(handle as usize, Relaxed);
        }
        true
    }

    pub(super) fn create_event() -> Handle {
        // SAFETY: an unnamed auto-reset event, not set.
        unsafe { win::CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) }
    }

    pub(super) fn init(known: bool) {
        static INIT: std::sync::Once = std::sync::Once::new();
        INIT.call_once(|| {
            if requested(
                std::env::var("SUSPECT_SYSDEP_WAIT_MODE").ok().as_deref(),
                known,
                super::job_futex_enabled(),
                super::linked_recheck_enabled(),
            ) && prepare(&RECORDS, create_event, |handle| unsafe {
                win::CloseHandle(handle);
            }) {
                // Published handles and keys stay valid even for a late sender.
                ACTIVE.store(true, Ordering::Release);
            }
        });
    }

    pub(super) fn active() -> bool {
        ACTIVE.load(Ordering::Acquire)
    }

    pub(super) fn lookup(records: &[Record], slot: usize, insert: bool) -> Option<&Record> {
        if slot == 0 {
            return None;
        }
        let mask = records.len() - 1;
        let start = (slot >> 6) & mask;
        for i in 0..records.len() {
            let r = &records[(start + i) & mask];
            match r.key.load(SeqCst) {
                0 if !insert => return None,
                0 => match r.key.compare_exchange(0, slot, SeqCst, Relaxed) {
                    Ok(_) => return Some(r),
                    Err(key) if key == slot => return Some(r),
                    _ => {}
                },
                key if key == slot => return Some(r),
                _ => {}
            }
        }
        None
    }

    pub(super) fn signal(r: &Record, a: &AtomicU32, set: impl FnOnce(Handle) -> i32) -> bool {
        let t = r.ticket.load(SeqCst);
        if t != 0 && a.load(SeqCst) == 1 && r.ticket.compare_exchange(t, 0, SeqCst, Relaxed).is_ok() {
            if set(r.handle()) == 0 {
                let errors = SIGNAL_ERRORS.fetch_add(1, Relaxed) + 1;
                tracing::error!(errors, "SysDependency waits: SetEvent failed");
                return false;
            }
            return true;
        }
        false
    }

    /// Only the winner of the awake claim may tell. A registered worker
    /// without an armed ticket sees the claim before it sleeps.
    pub(super) fn notify_claim(slot: usize, a: &AtomicU32) -> Told {
        if active()
            && let Some(r) = lookup(&RECORDS, slot, false)
        {
            // SAFETY: the record's own event.
            return if signal(r, a, |handle| unsafe { win::SetEvent(handle) }) { Told::Event } else { Told::Not };
        }
        // SAFETY: the slot's awake word.
        unsafe { win::WakeByAddressSingle(a.as_ptr().cast()) };
        Told::Address
    }

    /// # Safety
    /// `slot` is a SysDependency worker slot and `a` its awake word.
    pub(super) unsafe fn park_if_registered(slot: usize, a: &AtomicU32) -> bool {
        if !active() {
            return false;
        }
        let Some(r) = lookup(&RECORDS, slot, true) else {
            return false;
        };
        // SAFETY: by contract; the record's own event.
        unsafe { event_park(slot, a, r, |handle, ms| win::WaitForSingleObject(handle, ms)) };
        true
    }

    /// # Safety
    /// As [`park_if_registered`].
    pub(super) unsafe fn event_park(slot: usize, a: &AtomicU32, r: &Record, mut wait: impl FnMut(Handle, u32) -> u32) {
        let end = Instant::now() + Duration::from_millis(SYSDEP_WAIT_TIMEOUT_MS.into());
        loop {
            // The ticket store and the predicate load are ordered against
            // the producer's claim and ticket load on separate words.
            r.ticket.store(r.next_nonzero(), SeqCst);
            if a.load(SeqCst) != 0 {
                r.ticket.store(0, SeqCst);
                COUNTS.job_spin_hit();
                return;
            }
            // SAFETY: by contract.
            if unsafe { super::linked_job_waiting(slot) } {
                a.store(1, SeqCst);
                r.ticket.store(0, SeqCst);
                COUNTS.job_linked_hit();
                return;
            }
            if a.load(SeqCst) != 0 {
                r.ticket.store(0, SeqCst);
                COUNTS.job_spin_hit();
                return;
            }
            let left = end.saturating_duration_since(Instant::now()).as_nanos().div_ceil(1_000_000) as u32;
            let rc = if left == 0 { win::WAIT_TIMEOUT } else { wait(r.handle(), left) };
            r.ticket.store(0, SeqCst);
            if a.load(SeqCst) != 0 {
                COUNTS.job_parked(false);
                return;
            }
            if rc == win::WAIT_OBJECT_0 {
                // A late sender left a token from an earlier park.
                continue;
            }
            if rc != win::WAIT_TIMEOUT {
                let errors = WAIT_ERRORS.fetch_add(1, Relaxed) + 1;
                tracing::error!(errors, rc, "SysDependency waits: event wait failed");
            }
            COUNTS.job_parked(true);
            return;
        }
    }

    #[cfg(test)]
    mod tests {
        use super::super::fake::Worker;
        use super::*;

        // LMB v0.7.0 `event_requires_verified_futex_and_linked_recheck`.
        #[test]
        fn event_requires_verified_futex_and_linked_recheck() {
            for raw in [
                Some("0"),
                Some("off"),
                Some("OFF"),
                Some("false"),
                Some("no"),
                Some("address"),
                Some("ADDRESS"),
                Some("futex"),
                Some(" futex "),
                Some("default"),
                Some("DEFAULT"),
                Some("unknown"),
            ] {
                assert!(!requested(raw, true, true, true), "{raw:?}");
            }
            for raw in [None, Some(""), Some("  "), Some("event"), Some(" EVENT "), Some("1"), Some("on")] {
                for flags in 0..8 {
                    assert_eq!(requested(raw, flags & 1 != 0, flags & 2 != 0, flags & 4 != 0), flags == 7, "{raw:?} flags={flags}");
                }
            }
        }

        // LMB v0.7.0 `collision_wrap_reuse_and_capacity`.
        #[test]
        fn collision_wrap_reuse_and_capacity() {
            let table = [const { Record::new() }; 2];
            assert!(lookup(&table, 0, true).is_none());
            assert!(lookup(&table, 64, false).is_none());
            for (slot, index) in [(64, 1), (192, 0), (64, 1)] {
                assert!(std::ptr::eq(lookup(&table, slot, true).unwrap(), &table[index]));
                assert!(std::ptr::eq(lookup(&table, slot, false).unwrap(), &table[index]));
            }
            assert!(lookup(&table, 320, true).is_none());
            assert!(lookup(&table, 320, false).is_none());
            table[1].generation.store(u64::MAX, Relaxed);
            assert_eq!(table[1].next_nonzero(), 1);
        }

        // LMB v0.7.0 `failed_creation_only_closes_unpublished_handles`.
        #[test]
        fn failed_creation_only_closes_unpublished_handles() {
            let table = [const { Record::new() }; 4];
            let mut n = 0;
            let closed = std::cell::RefCell::new(vec![]);
            assert!(!prepare(
                &table,
                || {
                    n += 1;
                    if n == 3 { std::ptr::null_mut() } else { n as Handle }
                },
                |h| closed.borrow_mut().push(h as usize)
            ));
            assert_eq!(*closed.borrow(), [1, 2]);
            assert!(table.iter().all(|r| r.handle().is_null()));
        }

        // LMB v0.7.0 `stale_token_rearms_and_timeout_preserves_concurrent_claim`.
        #[test]
        fn stale_token_rearms_and_timeout_preserves_concurrent_claim() {
            let worker = Worker::of(None);
            let r = Record::new();
            let a = AtomicU32::new(0);
            let mut first = 0;
            let mut calls = 0;
            // SAFETY: the fake slot above.
            unsafe {
                event_park(worker.at(), &a, &r, |_, ms| {
                    calls += 1;
                    assert!((1..=50).contains(&ms));
                    let t = r.ticket.load(SeqCst);
                    assert_ne!(t, 0);
                    if calls == 1 {
                        first = t;
                        return win::WAIT_OBJECT_0;
                    }
                    assert_ne!(first, t);
                    a.compare_exchange(0, 1, SeqCst, Relaxed).unwrap();
                    win::WAIT_TIMEOUT
                });
            }
            assert_eq!(calls, 2);
            assert_eq!(a.load(SeqCst), 1);
            assert_eq!(r.ticket.load(SeqCst), 0);
            // SAFETY: as above.
            unsafe { event_park(worker.at(), &a, &r, |_, _| unreachable!()) };
            assert!(!signal(&r, &a, |_| unreachable!()));
        }

        // LMB v0.7.0 `failed_calls_disarm_without_fabricating_claims`.
        #[test]
        fn failed_calls_disarm_without_fabricating_claims() {
            let r = Record::new();
            let a = AtomicU32::new(0);
            let worker = Worker::of(None);
            let before = WAIT_ERRORS.load(Relaxed);
            // SAFETY: the fake slot above.
            unsafe { event_park(worker.at(), &a, &r, |_, _| u32::MAX) };
            assert!(WAIT_ERRORS.load(Relaxed) > before);
            assert_eq!(a.load(SeqCst), 0);
            assert_eq!(r.ticket.load(SeqCst), 0);
            r.ticket.store(42, SeqCst);
            a.compare_exchange(0, 1, SeqCst, Relaxed).unwrap();
            let before = SIGNAL_ERRORS.load(Relaxed);
            assert!(!signal(&r, &a, |_| 0));
            assert!(SIGNAL_ERRORS.load(Relaxed) > before);
            assert_eq!(r.ticket.load(SeqCst), 0);
            assert_eq!(a.load(SeqCst), 1);
        }

        // LMB v0.7.0 `real_auto_reset_token_and_single_deadline`.
        #[test]
        fn real_auto_reset_token_and_single_deadline() {
            let _timed = crate::titlesync::timed_test();
            let r = Record::new();
            let a = AtomicU32::new(0);
            let worker = Worker::of(None);
            let handle = create_event();
            assert!(!handle.is_null());
            r.handle.store(handle as usize, Relaxed);
            let mut calls = 0;
            let start = Instant::now();
            // SAFETY: the fake slot and the event above.
            unsafe {
                assert_ne!(win::SetEvent(handle), 0);
                event_park(worker.at(), &a, &r, |h, ms| {
                    calls += 1;
                    win::WaitForSingleObject(h, ms)
                });
                assert_eq!(calls, 2);
                assert!(start.elapsed() >= Duration::from_millis(35));
                assert_eq!(a.load(SeqCst), 0);
                std::thread::scope(|scope| {
                    let (tx, rx) = std::sync::mpsc::channel();
                    let (r, a) = (&r, &a);
                    scope.spawn(move || {
                        rx.recv_timeout(Duration::from_secs(2)).unwrap();
                        a.compare_exchange(0, 1, SeqCst, Relaxed).unwrap();
                        assert!(signal(r, a, |h| win::SetEvent(h)));
                        assert!(!signal(r, a, |_| unreachable!()));
                    });
                    event_park(worker.at(), a, r, |h, ms| {
                        tx.send(()).unwrap();
                        let rc = win::WaitForSingleObject(h, ms);
                        assert_eq!(rc, win::WAIT_OBJECT_0);
                        rc
                    });
                });
                assert_eq!(a.load(SeqCst), 1);
                assert_eq!(win::WaitForSingleObject(handle, 0), win::WAIT_TIMEOUT);
                win::CloseHandle(handle);
            }
        }

        // LMB v0.7.0 `startup_wait_mode_uses_environment_and_real_pair`.
        #[test]
        fn startup_wait_mode_uses_environment_and_real_pair() {
            let _timed = crate::titlesync::timed_test();
            init(true);
            let event = requested(
                std::env::var("SUSPECT_SYSDEP_WAIT_MODE").ok().as_deref(),
                true,
                super::super::job_futex_enabled(),
                super::super::linked_recheck_enabled(),
            );
            assert_eq!(active(), event);
            if event {
                assert!(RECORDS.iter().all(|r| !r.handle().is_null()));
            }
            let worker = Worker::of(None);
            let slot = worker.at();
            super::super::sysdep_worker_wait(slot);
            assert_eq!(worker.awake(), 0);
            assert_eq!(lookup(&RECORDS, slot, false).is_some(), event);
            if event {
                let r = lookup(&RECORDS, slot, false).unwrap();
                // SAFETY: the fake slot's awake word.
                let a = unsafe { &*((slot + 0x10) as *const AtomicU32) };
                std::thread::scope(|scope| {
                    let sender = scope.spawn(|| {
                        let end = Instant::now() + Duration::from_secs(2);
                        while r.ticket.load(SeqCst) == 0 {
                            assert!(Instant::now() < end);
                            std::thread::yield_now();
                        }
                        a.compare_exchange(0, 1, SeqCst, Relaxed).unwrap();
                        notify_claim(slot, a);
                    });
                    super::super::sysdep_worker_wait(slot);
                    sender.join().unwrap();
                });
                assert_eq!(worker.awake(), 1);
                assert_eq!(r.ticket.load(SeqCst), 0);
            }
        }

        // LMB v0.7.0 `startup_wait_mode_defaults_to_event_and_honors_opt_out`.
        #[test]
        fn startup_wait_mode_defaults_to_event_and_honors_opt_out() {
            const CHILD: &str = "SUSPECT_TEST_SYSDEP_WAIT_MODE_CHILD";
            if let Ok(expect) = std::env::var(CHILD) {
                init(true);
                assert_eq!(active(), expect == "1", "SUSPECT_SYSDEP_WAIT_MODE={:?}", std::env::var("SUSPECT_SYSDEP_WAIT_MODE").ok());
                return;
            }
            let cases: &[(Option<&str>, &str)] = &[
                (None, "1"),
                (Some("event"), "1"),
                (Some("futex"), "0"),
                (Some("default"), "0"),
                (Some("address"), "0"),
                (Some("0"), "0"),
                (Some("off"), "0"),
            ];
            for &(mode, expect) in cases {
                let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
                cmd.args(["--exact", std::thread::current().name().unwrap()])
                    .env(CHILD, expect)
                    .env_remove("SUSPECT_SYSDEP_WAIT_MODE")
                    .env_remove("SUSPECT_JOB_FUTEX")
                    .env_remove("SUSPECT_SYSDEP_LINKED_RECHECK");
                if let Some(mode) = mode {
                    cmd.env("SUSPECT_SYSDEP_WAIT_MODE", mode);
                }
                let out = cmd.output().unwrap();
                assert!(out.status.success() && String::from_utf8_lossy(&out.stdout).contains("1 passed"), "mode={mode:?} out={out:?}");
            }
        }
    }
}

/// In place of `Job_PoolWakeWorkers(pool, count)`.
extern "system" fn sysdep_wake_workers(pool: usize, count: i32) {
    if !READY.load(Ordering::Acquire) || pool == 0 {
        // SAFETY: the function as it was.
        let orig: extern "system" fn(usize, i32) = unsafe { std::mem::transmute(ORIG_WAKE.load(Ordering::Acquire)) };
        orig(pool, count);
        return;
    }
    // SAFETY: `pool` is the title's SysDependency pool.
    unsafe {
        let n = ((pool + POOL_COUNT) as *const u32).read() as usize;
        if n == 0 {
            return;
        }
        let slots = (pool as *const usize).read();
        if slots == 0 {
            return;
        }
        let slot = |i: usize| slots + i * SLOT_STRIDE;
        let word = |i| &*((slot(i) + SLOT_AWAKE) as *const AtomicU32);
        let mut events = 0u64;
        let mut tell = |i: usize| {
            if worker_events::notify_claim(slot(i), word(i)) == Told::Event {
                events += 1;
            }
        };
        if exact_wake_enabled() && n <= MAX_EXACT_SLOTS {
            let policy = queue_wake();
            let main = policy != QueueWake::Off && ((pool + POOL_MAIN) as *const u32).read_unaligned() == 0;
            if let Some(stats) = wake_exact_with_stats(
                n,
                count,
                if main { policy } else { QueueWake::Off },
                word,
                &mut tell,
                |limit| published_prefix(pool, limit),
            ) {
                COUNTS.job_woke(stats.woken, events, false, stats.extra);
                return;
            }
        }
        let woken = fallback_wake(n, count, worker_events::active(), word, &mut tell);
        COUNTS.job_woke(woken, events, true, 0);
    }
}

/// In place of `mov rcx, [rsi+18h]; call wait_thunk` in the worker's loop:
/// a short spin on the awake word, then a park of at most 50 ms.
extern "system" fn sysdep_worker_wait(slot: usize) {
    // SAFETY: the stub passes the worker's slot (`rsi`).
    unsafe {
        let awake = &*((slot + SLOT_AWAKE) as *const AtomicU32);
        for _ in 0..sysdep_spin_iters() {
            if awake.load(Ordering::Acquire) != 0 {
                COUNTS.job_spin_hit();
                return;
            }
            std::hint::spin_loop();
        }
        if worker_events::park_if_registered(slot, awake) {
            return;
        }
        if linked_recheck_enabled() && linked_job_waiting(slot) {
            awake.store(1, Ordering::SeqCst);
            COUNTS.job_linked_hit();
            return;
        }
        let zero: u32 = 0;
        let _ = win::WaitOnAddress((awake as *const AtomicU32).cast(), (&zero as *const u32).cast(), 4, SYSDEP_WAIT_TIMEOUT_MS);
        COUNTS.job_parked(awake.load(Ordering::Relaxed) == 0);
    }
}

/// The stub put at the wait site: `mov rcx, rsi; jmp [rip+0]` and the
/// address of the wait.
fn wait_stub(wait: usize) -> Vec<u8> {
    let mut stub = vec![0x48, 0x89, 0xF1, 0xFF, 0x25, 0, 0, 0, 0];
    stub.extend((wait as u64).to_le_bytes());
    stub
}

/// Places the wake's detour and the wait's stub for a build that has them,
/// unless `SUSPECT_JOB_FUTEX=0`. Call after `bogdy_hle::joinwake::install`
/// (it checks the wake's entry bytes) and before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    let Some(s) = bogdy_game::hooks::hooks(blake3_hex).and_then(|h| h.sysdep) else {
        tracing::debug!("SysDependency waits: none for this build");
        return;
    };
    if !job_futex_enabled() {
        tracing::info!("SysDependency waits: the title's events (SUSPECT_JOB_FUTEX=0)");
        return;
    }
    let phase_aware = phase_aware_enabled();
    let render_park = render_park_enabled();
    if phase_aware || render_park {
        TRACK_RUN_PHASES.store(true, Ordering::Relaxed);
    }
    worker_events::init(true);
    let stub = wait_stub(sysdep_worker_wait as *const () as usize);
    // SAFETY: the mapped image of this build, before the title runs; each
    // call compares the bytes it replaces. The wake forwards to the title's
    // until both are placed.
    unsafe {
        if let Err(e) = bogdy_loader::detour(base + s.wake.rva, s.wake.entry, s.wake.rip_relative, sysdep_wake_workers as *const () as usize, &ORIG_WAKE) {
            tracing::warn!("SysDependency waits: the wake at title+{:#x} not placed: {e}; the title's events", s.wake.rva);
            return;
        }
        if let Err(e) = bogdy_loader::call_stub(base + s.wait_site.rva, s.wait_site.old, &stub) {
            tracing::warn!("SysDependency waits: the wait at title+{:#x} not placed: {e}; the title's events", s.wait_site.rva);
            return;
        }
    }
    READY.store(true, Ordering::Release);
    tracing::info!(
        exact_wake = exact_wake_enabled(),
        linked_recheck = linked_recheck_enabled(),
        phase_aware_spin = phase_aware,
        render_park,
        queue_wake = ?queue_wake(),
        wait = if worker_events::active() { "event" } else { "address" },
        "SysDependency waits: placed (SUSPECT_JOB_FUTEX); 16 spins until the render phases are tracked"
    );
    crate::titlesync::start_report();
}

#[cfg(test)]
pub(crate) mod fake {
    //! LMB v0.7.0 `sysdep_fake`: a pool and a worker slot laid out as the
    //! title's.
    use std::cell::UnsafeCell;

    const SLOT_POOL: usize = 0x08;
    const SLOT_AWAKE: usize = 0x10;
    const POOL_QUEUES: usize = 0x08;
    const POOL_TOP_PRIORITY: usize = 0x18;
    const POOL_LINKED: usize = 0x30;
    const QUEUE_STRIDE: usize = 0x6008;
    const QUEUE_DEQUEUE: usize = 0x04;
    const QUEUE_SEQS: usize = 0x08;
    const QUEUE_ITEMS: usize = 0x2008;
    pub(crate) const QUEUE_SLOTS: u32 = 2048;

    struct Words(Box<[UnsafeCell<u64>]>);

    impl Words {
        fn new(count: usize) -> Self {
            Self((0..count).map(|_| UnsafeCell::new(0)).collect())
        }

        fn at(&self) -> usize {
            UnsafeCell::raw_get(self.0.as_ptr()) as usize
        }
    }

    fn read_u32(at: usize) -> u32 {
        // SAFETY: inside the fake's words.
        unsafe { (at as *const u32).read_volatile() }
    }

    fn write_u32(at: usize, value: u32) {
        // SAFETY: inside the fake's words.
        unsafe { (at as *mut u32).write_volatile(value) }
    }

    fn write_u64(at: usize, value: u64) {
        // SAFETY: inside the fake's words.
        unsafe { (at as *mut u64).write_volatile(value) }
    }

    fn seq_at(queue: usize, pos: u32) -> usize {
        queue + QUEUE_SEQS + 4 * (pos % QUEUE_SLOTS) as usize
    }

    fn item_at(queue: usize, pos: u32) -> usize {
        queue + QUEUE_ITEMS + 8 * (pos % QUEUE_SLOTS) as usize
    }

    pub(crate) struct Pool {
        words: Words,
        queues: Words,
    }

    impl Pool {
        pub(crate) fn new(top: i32) -> Self {
            let count = usize::try_from(top + 1).unwrap_or(0).max(1);
            let pool = Self { words: Words::new(8), queues: Words::new(count * QUEUE_STRIDE / 8) };
            for queue in 0..count {
                for i in 0..QUEUE_SLOTS {
                    write_u32(seq_at(pool.queue(queue), i), i);
                }
            }
            write_u64(pool.at() + POOL_QUEUES, pool.queues.at() as u64);
            pool.set_top(top);
            pool
        }

        pub(crate) fn at(&self) -> usize {
            self.words.at()
        }

        fn queue(&self, priority: usize) -> usize {
            self.queues.at() + priority * QUEUE_STRIDE
        }

        pub(crate) fn set_top(&self, top: i32) {
            write_u32(self.at() + POOL_TOP_PRIORITY, top as u32);
        }

        pub(crate) fn clear_queues(&self) {
            write_u64(self.at() + POOL_QUEUES, 0);
        }

        pub(crate) fn link_to(&self, other: Option<&Pool>) {
            write_u64(self.at() + POOL_LINKED, other.map_or(0, |p| p.at() as u64));
        }

        pub(crate) fn reserve(&self, priority: usize) -> u32 {
            let queue = self.queue(priority);
            let pos = read_u32(queue);
            assert_eq!(read_u32(seq_at(queue, pos)), pos);
            write_u32(queue, pos.wrapping_add(1));
            pos
        }

        pub(crate) fn publish(&self, priority: usize, pos: u32, job: u64) {
            let queue = self.queue(priority);
            write_u64(item_at(queue, pos), job);
            write_u32(seq_at(queue, pos), pos.wrapping_add(1));
        }

        pub(crate) fn push(&self, priority: usize, job: u64) {
            let pos = self.reserve(priority);
            self.publish(priority, pos, job);
        }

        pub(crate) fn pop(&self, priority: usize) -> Option<u64> {
            let queue = self.queue(priority);
            let pos = read_u32(queue + QUEUE_DEQUEUE);
            if read_u32(seq_at(queue, pos)) != pos.wrapping_add(1) {
                return None;
            }
            write_u32(queue + QUEUE_DEQUEUE, pos.wrapping_add(1));
            // SAFETY: inside the fake's ring.
            let job = unsafe { (item_at(queue, pos) as *const u64).read_volatile() };
            write_u32(seq_at(queue, pos), pos.wrapping_add(QUEUE_SLOTS));
            Some(job)
        }
    }

    pub(crate) struct Worker {
        words: Words,
    }

    impl Worker {
        pub(crate) fn of(pool: Option<&Pool>) -> Self {
            let worker = Self { words: Words::new(8) };
            write_u64(worker.at() + SLOT_POOL, pool.map_or(0, |p| p.at() as u64));
            worker
        }

        pub(crate) fn at(&self) -> usize {
            self.words.at()
        }

        pub(crate) fn awake(&self) -> u32 {
            read_u32(self.at() + SLOT_AWAKE)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::time::Duration;

    fn linked_pair(top: i32) -> (fake::Pool, fake::Pool, fake::Worker) {
        let local = fake::Pool::new(top);
        let linked = fake::Pool::new(top);
        local.link_to(Some(&linked));
        let worker = fake::Worker::of(Some(&local));
        (local, linked, worker)
    }

    // The LMB v0.7.0 `thread_policy` tests, each by its name.

    #[test]
    fn linked_recheck_sees_a_published_linked_job_at_every_priority() {
        for priority in 0..=3usize {
            let (_local, linked, worker) = linked_pair(3);
            assert!(!unsafe { linked_job_waiting(worker.at()) });
            linked.push(priority, 0x1000 + priority as u64);
            assert!(unsafe { linked_job_waiting(worker.at()) }, "priority {priority}");
            assert_eq!(linked.pop(priority), Some(0x1000 + priority as u64));
            assert!(!unsafe { linked_job_waiting(worker.at()) }, "priority {priority} after pop");
        }
    }

    #[test]
    fn linked_recheck_ignores_a_reserved_slot_the_guest_pop_cannot_take_yet() {
        let (_local, linked, worker) = linked_pair(2);
        let pos = linked.reserve(1);
        assert!(!unsafe { linked_job_waiting(worker.at()) });
        assert_eq!(linked.pop(1), None);
        linked.publish(1, pos, 7);
        assert!(unsafe { linked_job_waiting(worker.at()) });
        assert_eq!(linked.pop(1), Some(7));
    }

    #[test]
    fn linked_recheck_looks_only_at_the_linked_pool_while_linked() {
        let (local, linked, worker) = linked_pair(1);
        local.push(0, 1);
        assert!(!unsafe { linked_job_waiting(worker.at()) });
        linked.push(0, 2);
        local.link_to(None);
        assert!(!unsafe { linked_job_waiting(worker.at()) });
        local.link_to(Some(&linked));
        assert!(unsafe { linked_job_waiting(worker.at()) });
        let orphan = fake::Worker::of(None);
        assert!(!unsafe { linked_job_waiting(orphan.at()) });
    }

    #[test]
    fn linked_recheck_follows_the_queue_across_its_ring_wrap() {
        let (_local, linked, worker) = linked_pair(0);
        for job in 0..(3 * u64::from(fake::QUEUE_SLOTS) + 5) {
            linked.push(0, job);
            assert!(unsafe { linked_job_waiting(worker.at()) }, "job {job}");
            assert_eq!(linked.pop(0), Some(job));
            assert!(!unsafe { linked_job_waiting(worker.at()) }, "job {job} after pop");
        }
    }

    #[test]
    fn linked_recheck_scans_every_queue_up_to_the_pool_top_priority() {
        let (_local, linked, worker) = linked_pair(19);
        linked.push(19, 5);
        assert!(unsafe { linked_job_waiting(worker.at()) });
        assert_eq!(linked.pop(19), Some(5));
        assert!(!unsafe { linked_job_waiting(worker.at()) });
    }

    #[test]
    fn linked_recheck_declines_a_pool_without_queues() {
        let (_local, linked, worker) = linked_pair(1);
        linked.push(1, 9);
        linked.set_top(0);
        assert!(!unsafe { linked_job_waiting(worker.at()) });
        linked.set_top(-1);
        assert!(!unsafe { linked_job_waiting(worker.at()) });
        linked.set_top(1);
        assert!(unsafe { linked_job_waiting(worker.at()) });
        linked.clear_queues();
        assert!(!unsafe { linked_job_waiting(worker.at()) });
        assert!(!unsafe { pool_has_published_job(0) });
    }

    #[test]
    fn render_park_is_opt_in() {
        for value in [None, Some(""), Some("0"), Some("off"), Some("typo")] {
            assert!(!parse_render_park(value), "{value:?}");
        }
        for value in [Some("1"), Some("on"), Some(" ON ")] {
            assert!(parse_render_park(value), "{value:?}");
        }
    }

    #[test]
    fn phase_aware_and_exact_wake_default_on_with_zero_fallback() {
        for value in [None, Some(""), Some("1"), Some("on"), Some("typo")] {
            assert!(default_on(value), "{value:?}");
        }
        for value in [Some("0"), Some(" OFF "), Some("false"), Some("no")] {
            assert!(!default_on(value), "{value:?}");
        }
    }

    #[test]
    fn queue_wake_is_opt_in() {
        for value in [None, Some(""), Some("0"), Some("off"), Some("no"), Some("typo")] {
            assert_eq!(parse_queue_wake(value), QueueWake::Off, "{value:?}");
        }
        for value in [Some("1"), Some("true"), Some(" ON "), Some("Yes")] {
            assert_eq!(parse_queue_wake(value), QueueWake::One, "{value:?}");
        }
        assert_eq!(parse_queue_wake(Some("cap2")), QueueWake::Cap2);
        assert_eq!(parse_queue_wake(Some("exact")), QueueWake::Exact);
    }

    #[test]
    fn legacy_spin_budget_changes_only_during_render_with_render_park() {
        for active in [false, true, false] {
            assert_eq!(spin_iters(false, false, active), 16);
            assert_eq!(spin_iters(false, true, active), if active { 0 } else { 16 });
        }
    }

    #[test]
    fn phase_aware_spin_is_long_in_update_and_zero_in_render() {
        for render_park in [false, true] {
            assert_eq!(spin_iters(true, render_park, false), UPDATE_SPIN_ITERS);
            assert_eq!(spin_iters(true, render_park, true), 0);
        }
        assert!((64..=128).contains(&UPDATE_SPIN_ITERS));
    }

    fn slots(awake: &[u32]) -> Vec<AtomicU32> {
        awake.iter().map(|&a| AtomicU32::new(a)).collect()
    }

    fn woken_by(awake: &[u32], ask: i32) -> (Option<u32>, Vec<usize>, Vec<u32>) {
        let s = slots(awake);
        let mut hit = Vec::new();
        let r = wake_exact(s.len(), ask, |i| &s[i], |i| hit.push(i));
        (r, hit, s.iter().map(|a| a.load(Ordering::SeqCst)).collect())
    }

    #[test]
    fn exact_wake_claims_only_ask_minus_awake_sleepers() {
        assert_eq!(woken_by(&[1, 0, 0, 1, 0], 2), (Some(0), vec![], vec![1, 0, 0, 1, 0]));
        assert_eq!(woken_by(&[1, 0, 0, 1, 0], 4), (Some(2), vec![1, 2], vec![1, 1, 1, 1, 0]));
        assert_eq!(woken_by(&[1, 0, 0, 1, 0], 99), (Some(3), vec![1, 2, 4], vec![1; 5]));
        assert_eq!(woken_by(&[0, 0, 0], 0), (Some(0), vec![], vec![0, 0, 0]));
        assert_eq!(woken_by(&[0, 0, 0], -3), (Some(0), vec![], vec![0, 0, 0]));
        assert_eq!(woken_by(&[], 5), (Some(0), vec![], vec![]));
    }

    #[test]
    fn snapshot_precedes_claim_and_last_job_consumption() {
        let pool = fake::Pool::new(0);
        pool.push(0, 123);
        let word = AtomicU32::new(0);
        let sampled = std::cell::Cell::new(false);
        let stats = wake_exact_with_stats(
            1,
            1,
            QueueWake::One,
            |_| &word,
            |_| {
                assert!(sampled.get());
                assert_eq!(pool.pop(0), Some(123));
            },
            |limit| {
                assert_eq!(word.load(Ordering::SeqCst), 0);
                assert!(!sampled.replace(true));
                unsafe { published_prefix(pool.at(), limit) }
            },
        )
        .unwrap();
        assert_eq!(stats.published, 1);
        assert_eq!(unsafe { published_prefix(pool.at(), 8) }, 0);
    }

    #[test]
    fn published_prefix_respects_holes_priorities_and_ring_wrap() {
        let pool = fake::Pool::new(19);
        for i in 0..2047 {
            pool.push(19, i);
            assert_eq!(pool.pop(19), Some(i));
        }
        pool.push(19, 1);
        pool.push(19, 2);
        let hole = pool.reserve(19);
        pool.push(19, 4);
        pool.push(2, 5);
        assert_eq!(unsafe { published_prefix(pool.at(), 8) }, 3);
        pool.publish(19, hole, 3);
        assert_eq!(unsafe { published_prefix(pool.at(), 4) }, 4);
        assert_eq!(unsafe { published_prefix(pool.at(), 8) }, 5);
        let d = AtomicU32::new(u32::MAX);
        assert_eq!(stable_prefix(&d, 3, |p| p.wrapping_add(1)), 3);
        assert_eq!(
            stable_prefix(&d, 3, |p| {
                d.store(1, Ordering::Release);
                p.wrapping_add(1)
            }),
            0
        );
    }

    #[test]
    fn covered_extras_are_bounded_even_under_contention() {
        for (policy, cap) in [(QueueWake::One, 1), (QueueWake::Cap2, 2), (QueueWake::Exact, 8)] {
            for ready in [0, 1, 5, 49] {
                let s = slots(&[0; 8]);
                let mut hit = vec![];
                let stats = wake_exact_with_stats(8, i32::MIN, policy, |i| &s[i], |i| hit.push(i), |limit| ready.min(limit)).unwrap();
                assert_eq!(hit, (0..ready.min(cap)).collect::<Vec<_>>());
                assert_eq!(stats.extra as usize, hit.len());
            }
            for ask in [0, 1] {
                let s = slots(&[0; 8]);
                let mut hit = vec![];
                let stats = wake_exact_with_stats(
                    8,
                    ask,
                    policy,
                    |i| &s[i],
                    |i| hit.push(i),
                    |limit| {
                        s[0].store(1, Ordering::SeqCst);
                        limit
                    },
                )
                .unwrap();
                let expected = if ask > 0 {
                    0
                } else if policy == QueueWake::One {
                    1
                } else {
                    cap - 1
                };
                assert_eq!(hit, (1..=expected).collect::<Vec<_>>());
                assert_eq!(stats.extra as usize, expected);
                assert!(stats.failed >= 1);
            }
        }
    }

    fn queue_woken_by(awake: &[u32], ask: i32, queue_wake: bool, published: bool) -> (WakeStats, Vec<usize>, Vec<u32>, u32) {
        let s = slots(awake);
        let mut hit = Vec::new();
        let asked = std::cell::Cell::new(0);
        let stats = wake_exact_with_stats(
            s.len(),
            ask,
            if queue_wake { QueueWake::One } else { QueueWake::Off },
            |i| &s[i],
            |i| hit.push(i),
            |_| {
                asked.set(asked.get() + 1);
                usize::from(published)
            },
        )
        .unwrap();
        let after = s.iter().map(|a| a.load(Ordering::SeqCst)).collect();
        (stats, hit, after, asked.get())
    }

    fn stats(woken: u32, awake: usize, sleepers: usize, published: usize, extra: u32) -> WakeStats {
        WakeStats { woken, awake, sleepers, published, extra, failed: 0 }
    }

    #[test]
    fn queue_wake_off_never_wakes_when_the_ask_is_covered() {
        for ask in [-1, 0, 1, 2] {
            assert_eq!(queue_woken_by(&[1, 0, 0, 1, 0], ask, false, true), (stats(0, 2, 3, 0, 0), vec![], vec![1, 0, 0, 1, 0], 0));
        }
    }

    #[test]
    fn queue_wake_wakes_exactly_the_lowest_sleeper_for_a_published_job() {
        for ask in [-1, 0, 1, 2] {
            assert_eq!(queue_woken_by(&[1, 0, 0, 1, 0], ask, true, true), (stats(1, 2, 3, 1, 1), vec![1], vec![1, 1, 0, 1, 0], 1));
        }
        assert_eq!(queue_woken_by(&[0, 0, 1], 1, true, true), (stats(1, 1, 2, 1, 1), vec![0], vec![1, 0, 1], 1));
    }

    #[test]
    fn queue_wake_wakes_nothing_without_a_published_job() {
        assert_eq!(queue_woken_by(&[1, 0, 0, 1, 0], 2, true, false), (stats(0, 2, 3, 0, 0), vec![], vec![1, 0, 0, 1, 0], 1));
    }

    #[test]
    fn queue_wake_adds_nothing_once_the_exact_wake_woke_a_sleeper() {
        assert_eq!(queue_woken_by(&[1, 0, 0, 1, 0], 3, true, true), (stats(1, 2, 3, 1, 0), vec![1], vec![1, 1, 0, 1, 0], 1));
        assert_eq!(queue_woken_by(&[1, 0, 0, 1, 0], 4, true, true), (stats(2, 2, 3, 1, 0), vec![1, 2], vec![1, 1, 1, 1, 0], 1));
    }

    #[test]
    fn queue_wake_wakes_nothing_when_every_slot_is_awake() {
        for ask in [0, 1, 3, 9] {
            assert_eq!(queue_woken_by(&[1, 1, 1], ask, true, true), (stats(0, 3, 0, 0, 0), vec![], vec![1, 1, 1], 0));
        }
        assert_eq!(queue_woken_by(&[], 1, true, true), (stats(0, 0, 0, 0, 0), vec![], vec![], 0));
    }

    #[test]
    fn queue_wake_skips_a_sleeper_claimed_after_the_scan_and_stops_after_one() {
        let s = slots(&[1, 0, 0, 0]);
        let mut hit = Vec::new();
        let woke = wake_exact_with_stats(
            s.len(),
            1,
            QueueWake::One,
            |i| &s[i],
            |i| hit.push(i),
            |_| {
                s[1].store(1, Ordering::SeqCst);
                1
            },
        );
        assert_eq!(woke, Some(WakeStats { failed: 1, ..stats(1, 1, 3, 1, 1) }));
        assert_eq!(hit, [2]);
        assert_eq!([1u32, 1, 1, 0], [0, 1, 2, 3].map(|i| s[i].load(Ordering::SeqCst)));
    }

    #[test]
    fn exact_wake_counts_a_slot_that_woke_after_the_scan_toward_the_ask() {
        let s = slots(&[0, 0, 0]);
        let calls = std::cell::Cell::new(0);
        let mut hit = Vec::new();
        let woken = wake_exact(
            s.len(),
            1,
            |i| {
                if calls.replace(calls.get() + 1) == s.len() {
                    s[i].store(1, Ordering::SeqCst);
                }
                &s[i]
            },
            |i| hit.push(i),
        );
        assert_eq!(woken, Some(0));
        assert!(hit.is_empty());
        assert_eq!([1u32, 0, 0], [0, 1, 2].map(|i| s[i].load(Ordering::SeqCst)));
    }

    #[test]
    fn exact_wake_declines_pools_larger_than_its_table() {
        let s = slots(&[0; MAX_EXACT_SLOTS + 1]);
        let mut calls = 0;
        assert_eq!(wake_exact(s.len(), 1, |i| &s[i], |_| calls += 1), None);
        assert_eq!(calls, 0);
        assert!(s.iter().all(|a| a.load(Ordering::SeqCst) == 0));
    }

    #[test]
    fn exact_wake_with_dekker_fence_never_loses_a_wake_under_contention() {
        let _timed = crate::titlesync::timed_test();
        const WORKERS: usize = 12;
        const BATCHES: usize = 4000;
        let awake = Arc::new((0..WORKERS).map(|_| AtomicU32::new(1)).collect::<Vec<_>>());
        let signaled = Arc::new((0..WORKERS).map(|_| AtomicBool::new(false)).collect::<Vec<_>>());
        let pushed = Arc::new(AtomicUsize::new(0));
        let taken = Arc::new(AtomicUsize::new(0));
        let lost = Arc::new(AtomicUsize::new(0));
        let done = Arc::new(AtomicBool::new(false));
        let take = |pushed: &AtomicUsize, taken: &AtomicUsize| loop {
            let t = taken.load(Ordering::SeqCst);
            if t >= pushed.load(Ordering::SeqCst) {
                return false;
            }
            if taken.compare_exchange(t, t + 1, Ordering::SeqCst, Ordering::SeqCst).is_ok() {
                return true;
            }
        };
        let signaled_before_done = |flag: &AtomicBool, done: &AtomicBool| {
            while !flag.load(Ordering::SeqCst) && !done.load(Ordering::SeqCst) {
                std::thread::yield_now();
            }
            flag.load(Ordering::SeqCst)
        };
        let handles: Vec<_> = (0..WORKERS)
            .map(|i| {
                let (awake, signaled, pushed, taken, lost, done) =
                    (Arc::clone(&awake), Arc::clone(&signaled), Arc::clone(&pushed), Arc::clone(&taken), Arc::clone(&lost), Arc::clone(&done));
                std::thread::spawn(move || {
                    while !done.load(Ordering::SeqCst) {
                        if take(&pushed, &taken) {
                            continue;
                        }
                        signaled[i].store(false, Ordering::SeqCst);
                        awake[i].swap(0, Ordering::SeqCst);
                        if take(&pushed, &taken) {
                            awake[i].store(1, Ordering::SeqCst);
                            continue;
                        }
                        let mut pushed_before = None;
                        let mut gave_up = false;
                        while awake[i].load(Ordering::SeqCst) == 0 && !done.load(Ordering::SeqCst) {
                            std::thread::park_timeout(Duration::from_millis(200));
                            if awake[i].load(Ordering::SeqCst) != 0 {
                                break;
                            }
                            if pushed_before.is_some_and(|p| taken.load(Ordering::SeqCst) < p) {
                                lost.fetch_add(1, Ordering::SeqCst);
                                awake[i].store(1, Ordering::SeqCst);
                                gave_up = true;
                                break;
                            }
                            pushed_before = Some(pushed.load(Ordering::SeqCst));
                        }
                        if !gave_up && awake[i].load(Ordering::SeqCst) != 0 && !signaled_before_done(&signaled[i], &done) {
                            lost.fetch_add(1, Ordering::SeqCst);
                        }
                    }
                })
            })
            .collect();
        let threads: Vec<_> = handles.iter().map(|h| h.thread().clone()).collect();
        for batch in 0..BATCHES {
            let k = 1 + batch % 5;
            let p = pushed.load(Ordering::Relaxed);
            pushed.store(p + k, Ordering::Relaxed);
            let woken = wake_exact(WORKERS, k as i32, |i| &awake[i], |i| {
                signaled[i].store(true, Ordering::SeqCst);
                threads[i].unpark();
            })
            .unwrap();
            assert!(woken as usize <= k);
            if batch % 64 == 0 {
                std::thread::yield_now();
            }
        }
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while taken.load(Ordering::SeqCst) < pushed.load(Ordering::SeqCst) && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
        done.store(true, Ordering::SeqCst);
        for t in &threads {
            t.unpark();
        }
        for h in handles {
            h.join().unwrap();
        }
        assert_eq!(taken.load(Ordering::SeqCst), pushed.load(Ordering::SeqCst));
        assert_eq!(lost.load(Ordering::SeqCst), 0, "a sleeping worker missed queued work");
    }

    // LMB v0.7.0 `fallback_handles_large_pools_and_minimum_ask`.
    #[test]
    fn fallback_handles_large_pools_and_minimum_ask() {
        for event in [true, false] {
            let words = [const { AtomicU32::new(0) }; 65];
            words[0].store(1, Ordering::SeqCst);
            let mut calls = vec![];
            for ask in [i32::MIN, 3] {
                fallback_wake(65, ask, event, |i| &words[i], |i| calls.push(i));
            }
            assert_eq!(calls, [1, 2]);
        }
    }

    #[test]
    fn the_wait_stub_passes_the_slot_and_jumps_to_the_wait() {
        let stub = wait_stub(0x1122_3344_5566_7788);
        assert_eq!(stub[..3], [0x48, 0x89, 0xF1], "mov rcx, rsi");
        assert_eq!(stub[3..9], [0xFF, 0x25, 0, 0, 0, 0], "jmp [rip+0]");
        assert_eq!(stub[9..], 0x1122_3344_5566_7788u64.to_le_bytes());
    }

    #[test]
    fn the_render_half_counts_each_thread_once_and_only_while_tracked() {
        // Untracked: nothing changes.
        TRACK_RUN_PHASES.store(false, Ordering::Relaxed);
        run_phases_enter();
        assert!(!in_run_phases());
        run_phases_exit();
        TRACK_RUN_PHASES.store(true, Ordering::Relaxed);
        run_phases_enter();
        run_phases_enter();
        assert!(in_run_phases());
        run_phases_exit();
        assert!(in_run_phases(), "nested: still inside");
        run_phases_exit();
        assert!(!in_run_phases());
        run_phases_exit();
        assert!(!in_run_phases(), "an extra exit does not go below zero");
        // A thread that ends inside gives its count back.
        std::thread::spawn(run_phases_enter).join().unwrap();
        assert!(!in_run_phases());
        assert!(RUN_PHASES_WIRED.load(Ordering::Relaxed));
    }
}
