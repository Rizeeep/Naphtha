//! Opt-in `BOGDY_SUBMIT_AHEAD=1`: offloads the title's queue submissions and
//! subsequent queue `Signal`/`Wait` calls onto a dedicated layer thread
//! (`bogdy-submit-ahead`), preserving strict call order while letting the
//! title's `ExecuteCommandLists` return as soon as host-side command lists are
//! detached.
//!
//! Ported code (see NOTICE.md), adapted to BOGDY's queue (`VecDeque<Held>`, `WAITING_LEN` mirror,
//! `Releaser::Queue` pass accounting).
//!
//! What runs where:
//! - On the title's thread, at `ExecuteCommandLists`: what touches the title's
//!   lists (`crate::list::detach`, `detach_parts` from the first list cut at a
//!   memory-value wait, and frame-generation's note of an upscaler dispatch).
//!   The title may reset its lists immediately once the call returns: the
//!   detached host sides (`crate::list::Detached`: its `HostList`, upload
//!   memory and draw state) are owned by the queued call, exactly as with a
//!   submission a waiting queue holds (`Held::Run`, "the title may reset the
//!   list meanwhile").
//! - On `bogdy-submit-ahead`, in the order of the title's calls across all
//!   queues: submission preparation and host `ExecuteCommandLists`
//!   (`crate::queue::Ahead::run`), plus any queue `Signal` or `Wait` made while
//!   queued calls are still pending.
//!
//! Drain points ([`drain`]) where the title thread waits until every call
//! queued so far has executed: `PresentX`, final queue `Release`, blocking
//! `SetEventOnCompletion` with no event handle, and a null-queue
//! `ExecuteCommandLists`. (Upstream also drains on queue `Suspend`; this tree
//! has no queue suspend method, so there is no such drain point here.)
//! Fences still signal when their flights land after the worker submits them,
//! so title fence waits remain ordered.
//!
//! Lease lifetimes are thread-independent: [`keep_small`](crate::host)'s
//! `(lease, list)` holds and `Deferred::copies_held` travel with the
//! detached lists and are kept until the flight the worker's `execute_late`
//! starts lands, whichever thread started it. `cardzones::frame()` runs on
//! the title's present after the present drain, so no detached list can race
//! it.
//!
//! Disabled automatically when `BOGDY_GPU_TIMING` is enabled (no late flights).
//! Logs a periodic summary line alongside the frame line ([`line`]).

use std::cell::Cell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed, Ordering::SeqCst};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::Instant;

/// Maximum queued calls before the title thread waits for room (counted).
const MOST_QUEUED: usize = 64;

/// Whether an opt-in switch value enables the feature (`1`, `on`, `true`).
/// (V3.0: [`on`] reads the switch through [`wanted`]; kept for its test.)
#[cfg(test)]
fn opted_value(v: &str) -> bool {
    let v = v.trim();
    v == "1" || v.eq_ignore_ascii_case("on") || v.eq_ignore_ascii_case("true")
}

/// V3.0 (T2): whether submit ahead is wanted: `BOGDY_SUBMIT_AHEAD` where set
/// to on or off, else the aggressive CPU profile (`BOGDY_CPU_PROFILE=aggressive`,
/// candidate B). The safe profile (candidate A) leaves it off, as before: the
/// path's static review found its order and drains sound (V30-T2-NOTES.md), but
/// it has never run in a play on the user's PC, and an older build hung once.
fn wanted(value: Option<&str>, aggressive: bool) -> bool {
    crate::cpuprofile::level_switch(value, aggressive)
}

/// Whether submit ahead is active (opt-in; V3.0: on at the aggressive level).
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        // V3.1 (T1): read as every other switch (the environment, else the settings file); V3.0
        // read only the environment, so `BOGDY_SUBMIT_AHEAD=0` in the settings did nothing.
        let value = bogdy_core::switches::var("BOGDY_SUBMIT_AHEAD");
        let mut by_profile = value.as_deref().is_none_or(|v| v.trim().is_empty()) && crate::cpuprofile::aggressive();
        // V3.1 (T1): the start after a device removal runs without the profile's submit ahead
        // (tequila b7b8288 turned it off for traces over bottom levels not built yet; the V3.0
        // hangs at ~30 s, #342/#330/#339, are not explained yet): a set switch still wins.
        if by_profile && after_tdr_off() && crate::host::take_submit_ahead_note() {
            tracing::warn!(
                "submit ahead: the last run lost the device; off for this start (BOGDY_SUBMIT_AHEAD=1 keeps it, \
                 BOGDY_SUBMIT_AHEAD_AFTER_TDR=keep leaves the profile's default)"
            );
            by_profile = false;
        }
        if !wanted(value.as_deref(), by_profile) {
            return false;
        }
        if !crate::host::late() {
            tracing::warn!("submit ahead (BOGDY_SUBMIT_AHEAD): requires late submission, and BOGDY_GPU_TIMING is set; off");
            return false;
        }
        tracing::info!(
            by_profile,
            "submit ahead (BOGDY_SUBMIT_AHEAD=1, or the aggressive CPU profile): title queue calls run in order on \
             bogdy-submit-ahead; ExecuteCommandLists returns once host lists are detached"
        );
        true
    })
}

/// V3.1 (T1) `BOGDY_SUBMIT_AHEAD_AFTER_TDR` (`keep`: off): whether the start after a device
/// removal drops the aggressive profile's submit ahead.
fn after_tdr_off() -> bool {
    !bogdy_core::switches::var("BOGDY_SUBMIT_AHEAD_AFTER_TDR").is_some_and(|v| v.trim().eq_ignore_ascii_case("keep"))
}

/// A call queued for `bogdy-submit-ahead`.
enum Work {
    /// A detached title submission.
    Lists(crate::queue::Ahead),
    /// A queue `Signal` or `Wait`.
    Call(Box<dyn FnOnce() + Send>),
}

/// Pending calls in FIFO order, plus monotonic pushed/done counters.
struct Line {
    queue: VecDeque<(Work, Instant)>,
    pushed: u64,
    done: u64,
}

static LINE: Mutex<Line> = Mutex::new(Line { queue: VecDeque::new(), pushed: 0, done: 0 });
/// Signalled when work is pushed to [`LINE`].
static GIVEN: Condvar = Condvar::new();
/// Signalled when the worker completes work (wakes drains and full-queue waiters).
static RAN: Condvar = Condvar::new();
/// Lock-free mirror of [`Line::pushed`] and [`Line::done`] for [`busy`] (updated under [`LINE`]).
static PUSHED: AtomicU64 = AtomicU64::new(0);
static DONE: AtomicU64 = AtomicU64::new(0);

thread_local! {
    /// True on the `bogdy-submit-ahead` worker thread.
    static WORKER: Cell<bool> = const { Cell::new(false) };
}

/// Whether the caller runs on the `bogdy-submit-ahead` worker thread.
pub(crate) fn on_worker() -> bool {
    WORKER.get()
}

fn lock() -> std::sync::MutexGuard<'static, Line> {
    LINE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether any queued calls have not yet finished running. False when off.
pub(crate) fn busy() -> bool {
    on() && pending()
}

/// The lock-free snapshot behind [`busy`]: whether some pushed call has not finished running.
///
/// V2.7 audit (FORKS_ANALYSIS A8, a derived fork's "harden concurrent pending work snapshot"): this reads two
/// counters without [`LINE`], and it is sound here. Both only grow, both are stored under [`LINE`]
/// (`PUSHED` after the call is in the queue, `DONE` only after it ran), and `DONE <= PUSHED` at every point
/// of the sequentially consistent order. `PUSHED` is read first: `p == d` with `d` read later means
/// everything pushed by the time of the first read had run by the second, so a thread that pushed before
/// asking never sees "idle" while its own call is queued or running. A spurious "busy" only queues a signal
/// or wait behind the worker, which keeps the order. The test
/// `a_thread_never_sees_idle_while_its_own_call_is_pending` hammers exactly this.
fn pending() -> bool {
    PUSHED.load(SeqCst) != DONE.load(SeqCst)
}

/// Reason the title thread drained the worker ([`drain`]).
#[derive(Clone, Copy)]
pub(crate) enum Drain {
    Present = 0,
    Fence = 1,
    Release = 2,
    Other = 3,
}

// Per-interval telemetry counters.
const CALLS: usize = 0;
const LISTS: usize = 1;
const OTHER: usize = 2;
const TAKE_US: usize = 3;
const RUN_US: usize = 4;
const DELAY_US: usize = 5;
const DELAY_MOST_US: usize = 6;
const QUEUED_MOST: usize = 7;
const FULL: usize = 8;
const FULL_US: usize = 9;
const RUNS: usize = 10;
/// Drains that waited, and their microseconds, by [`Drain`] (2 slots each).
const DRAINS: usize = 11;
/// Runs begun more than [`LATE_US`] after enqueue.
const LATE: usize = DRAINS + 8;
const N: usize = LATE + 1;

/// Threshold (8 ms, half a 60 FPS frame) past which a queued run is counted late ([`LATE`]).
const LATE_US: u64 = 8_000;

static STATS: [AtomicU64; N] = [const { AtomicU64::new(0) }; N];

fn add(i: usize, n: u64) {
    STATS[i].fetch_add(n, Relaxed);
}

/// Spawns `bogdy-submit-ahead` once; returns false if spawning failed (calls run inline).
fn started() -> bool {
    static STARTED: OnceLock<bool> = OnceLock::new();
    *STARTED.get_or_init(|| match std::thread::Builder::new().name("bogdy-submit-ahead".into()).spawn(worker) {
        Ok(_) => true,
        Err(e) => {
            tracing::warn!(error = %e, "submit ahead (BOGDY_SUBMIT_AHEAD): failed to spawn worker thread; running inline");
            false
        }
    })
}

/// Enqueues `work` in FIFO order behind previously queued calls.
fn push(work: Work) {
    if !started() {
        run(work);
        return;
    }
    let mut line = lock();
    if line.queue.len() >= MOST_QUEUED {
        let began = Instant::now();
        while line.queue.len() >= MOST_QUEUED {
            line = RAN.wait(line).unwrap_or_else(|e| e.into_inner());
        }
        add(FULL, 1);
        add(FULL_US, began.elapsed().as_micros() as u64);
    }
    line.queue.push_back((work, Instant::now()));
    line.pushed += 1;
    PUSHED.store(line.pushed, SeqCst);
    STATS[QUEUED_MOST].fetch_max(line.queue.len() as u64, Relaxed);
    drop(line);
    GIVEN.notify_one();
}

/// Enqueues a detached title submission (taken starting at `began`).
pub(crate) fn push_lists(ahead: crate::queue::Ahead, began: Instant) {
    add(CALLS, 1);
    add(LISTS, ahead.lists() as u64);
    push(Work::Lists(ahead));
    add(TAKE_US, began.elapsed().as_micros() as u64);
}

/// Enqueues a queue `Signal` or `Wait` behind pending calls ([`busy`]).
pub(crate) fn push_call(call: impl FnOnce() + Send + 'static) {
    add(OTHER, 1);
    push(Work::Call(Box::new(call)));
}

/// Waits until every call enqueued before this point has run.
/// No-op on the worker thread itself or when the switch is off.
pub(crate) fn drain(why: Drain) {
    if !busy() || WORKER.get() {
        return;
    }
    wait_all(why);
}

fn wait_all(why: Drain) {
    let began = Instant::now();
    let mut line = lock();
    let target = line.pushed;
    if line.done >= target {
        return;
    }
    while line.done < target {
        line = RAN.wait(line).unwrap_or_else(|e| e.into_inner());
    }
    drop(line);
    add(DRAINS + 2 * why as usize, 1);
    add(DRAINS + 2 * why as usize + 1, began.elapsed().as_micros() as u64);
}

fn run(work: Work) {
    match work {
        Work::Lists(ahead) => ahead.run(),
        Work::Call(call) => call(),
    }
}

/// Worker loop for `bogdy-submit-ahead`: executes queued calls in strict FIFO order.
fn worker() {
    WORKER.set(true);
    crate::host::frame_thread();
    // Match the title's submit thread priority so queued submissions are not delayed behind bulk workers.
    // SAFETY: GetCurrentThread returns a valid pseudo-handle for this thread.
    unsafe {
        use windows::Win32::System::Threading::*;
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
    }
    loop {
        let (work, at) = {
            let mut line = lock();
            while line.queue.is_empty() {
                line = GIVEN.wait(line).unwrap_or_else(|e| e.into_inner());
            }
            let Some((work, at)) = line.queue.pop_front() else { continue };
            (work, at)
        };
        let delay = at.elapsed().as_micros() as u64;
        add(RUNS, 1);
        add(DELAY_US, delay);
        STATS[DELAY_MOST_US].fetch_max(delay, Relaxed);
        if delay > LATE_US {
            add(LATE, 1);
        }
        let began = Instant::now();
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(work))).is_err() {
            // Mirror the title-thread FFI boundary where unwinding is impossible.
            tracing::error!("submit ahead (BOGDY_SUBMIT_AHEAD): a queued title call panicked on bogdy-submit-ahead; aborting");
            std::process::abort();
        }
        add(RUN_US, began.elapsed().as_micros() as u64);
        {
            let mut line = lock();
            line.done += 1;
            DONE.store(line.done, SeqCst);
        }
        RAN.notify_all();
    }
}

/// Logs per-frame `BOGDY_SUBMIT_AHEAD` telemetry alongside the periodic frame line.
pub(crate) fn line(frames: f64) {
    if !on() || frames <= 0.0 {
        return;
    }
    crate::submitearly::line(frames);
    let s: [u64; N] = std::array::from_fn(|i| STATS[i].swap(0, Relaxed));
    let per = |v: u64| v as f64 / frames;
    let ms = |us: u64| us as f64 / 1e3 / frames;
    let runs = s[RUNS].max(1);
    let drain = |d: Drain| (per(s[DRAINS + 2 * d as usize]), ms(s[DRAINS + 2 * d as usize + 1]));
    let (present, fence, release, other) =
        (drain(Drain::Present), drain(Drain::Fence), drain(Drain::Release), drain(Drain::Other));
    tracing::info!(
        "submit ahead (BOGDY_SUBMIT_AHEAD), a frame over {frames:.0} frames: {:.1} title submissions ({:.1} lists) \
         and {:.1} signals and waits behind them; on the title's threads {:.3} ms taking the lists, {:.3} ms waiting \
         at present ({:.1}), {:.3} at a fence ({:.1}), {:.3} at queue release ({:.1}), {:.3} elsewhere ({:.1}), \
         {:.3} for room in a full line ({:.1}); on bogdy-submit-ahead {:.3} ms running them, begun {:.3} ms after \
         enqueue on average and {:.3} at most, {} runs over 8 ms late; at most {} calls waiting",
        per(s[CALLS]),
        per(s[LISTS]),
        per(s[OTHER]),
        ms(s[TAKE_US]),
        present.1,
        present.0,
        fence.1,
        fence.0,
        release.1,
        release.0,
        other.1,
        other.0,
        ms(s[FULL_US]),
        per(s[FULL]),
        ms(s[RUN_US]),
        s[DELAY_US] as f64 / 1e3 / runs as f64,
        s[DELAY_MOST_US] as f64 / 1e3,
        s[LATE],
        s[QUEUED_MOST],
    );
}

#[cfg(test)]
mod tests {
    use super::{DONE, Drain, PUSHED, Work, opted_value, pending, push, wait_all};
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    use std::sync::{Arc, Mutex};

    /// V2.7 audit A8: four title threads push calls while the worker runs them and an observer reads the
    /// counters. A thread that pushed a call and then reads the lock-free snapshot "idle" must find its call
    /// run (its flag set); the counters must never show more done than pushed. A snapshot read in the other
    /// order, or a counter stored before the queue or the run it stands for, fails this within a few rounds.
    #[test]
    fn a_thread_never_sees_idle_while_its_own_call_is_pending() {
        const THREADS: usize = 4;
        const ROUNDS: usize = 400;
        let stop = Arc::new(AtomicBool::new(false));
        let observer = {
            let stop = Arc::clone(&stop);
            std::thread::spawn(move || {
                let mut looks = 0u64;
                while !stop.load(SeqCst) {
                    let done = DONE.load(SeqCst);
                    let pushed = PUSHED.load(SeqCst);
                    assert!(done <= pushed, "done {done} > pushed {pushed}");
                    looks += 1;
                }
                looks
            })
        };
        let producers: Vec<_> = (0..THREADS)
            .map(|t| {
                std::thread::spawn(move || {
                    let mut seen_idle = 0u32;
                    for round in 0..ROUNDS {
                        let ran = Arc::new(AtomicBool::new(false));
                        let flag = Arc::clone(&ran);
                        push(Work::Call(Box::new(move || {
                            if (round + t) % 7 == 0 {
                                std::thread::yield_now();
                            }
                            flag.store(true, SeqCst);
                        })));
                        // Ask until the snapshot says idle (or the call is seen run), as `signal` and `wait` do.
                        loop {
                            if !pending() {
                                assert!(ran.load(SeqCst), "thread {t} round {round}: idle while its call is pending");
                                seen_idle += 1;
                                break;
                            }
                            if ran.load(SeqCst) {
                                break;
                            }
                            std::hint::spin_loop();
                        }
                    }
                    seen_idle
                })
            })
            .collect();
        for p in producers {
            p.join().expect("a producer failed");
        }
        wait_all(Drain::Other);
        stop.store(true, SeqCst);
        assert!(observer.join().expect("the observer failed") > 0);
    }

    /// V3.0 (T2): off at the safe level unless asked for; on at the aggressive
    /// level unless turned off.
    #[test]
    fn should_follow_the_profile_only_where_the_switch_is_unset() {
        use super::wanted;
        assert!(!wanted(None, false), "candidate A: off, as before");
        assert!(wanted(Some("1"), false));
        assert!(wanted(None, true), "candidate B: on");
        assert!(!wanted(Some("0"), true), "a set switch wins over the profile");
        assert!(!wanted(Some("off"), true));
    }

    #[test]
    fn opt_in_parsing_accepts_expected_values() {
        assert!(opted_value("1"));
        assert!(opted_value(" 1 "));
        assert!(opted_value("on"));
        assert!(opted_value("ON"));
        assert!(opted_value("true"));
        assert!(!opted_value("0"));
        assert!(!opted_value("off"));
        assert!(!opted_value("false"));
        assert!(!opted_value(""));
        assert!(!opted_value("2"));
    }

    /// Calls run in strict FIFO order even past a full line, and `wait_all` waits for completion.
    #[test]
    fn calls_run_in_order_and_a_drain_waits_for_them() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        for i in 0..200u32 {
            let seen = Arc::clone(&seen);
            push(Work::Call(Box::new(move || {
                if i % 50 == 0 {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                seen.lock().unwrap().push(i);
            })));
        }
        wait_all(Drain::Other);
        assert_eq!(*seen.lock().unwrap(), (0..200).collect::<Vec<_>>());
    }
}
