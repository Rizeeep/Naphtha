//! `SUSPECT_PHASES_LONG_FIRST`: the recording threads start the longest render
//! phases ahead of their turn; and, whatever it says, every 10 s a line of
//! what the render phases cost (`render phases, per frame`), for an A/B.
//!
//! The title's render thread makes one task for each parallel phase, in the
//! order of its phase list, and puts it at the end of a ring; a recording
//! thread takes the ring's head, waits for what the phase waits for, records
//! it, and takes the next. The render thread waits for the tasks one by one
//! in the order they were made and submits each one's lists. A phase of 13
//! to 15 ms (lighting) that is taken late is recorded by one thread while the
//! others have nothing left, and the frame waits for it.
//!
//! **What changes.** Only which task a thread takes: under the ring's lock,
//! right before it takes the head, a long phase further back may be moved to
//! the head ([`Order::choose`]). The rest keep their order, and so do the
//! tasks' records, which the render thread goes by: what is submitted, and
//! in which order, is the title's (`the_lists_are_submitted_in_the_titles_order`).
//!
//! **Which phase** ([`pick`]): the one that took longest in the last frames
//! ([`Times`]: a moving average by phase number and function; the earlier one
//! stays first unless the later is longer by more than an eighth, so that
//! near equals do not trade places from frame to frame). A phase not measured
//! yet weighs what [`guess`] says, nothing for most, and is taken to do all
//! that holds a phase back.
//!
//! **What holds it back** (on any doubt, the title's order):
//!
//! - *What a phase waits for.* A phase may name a semaphore that a job of the
//!   title's or an earlier phase releases. One not released yet is never
//!   moved: in its turn its thread waits for it as before.
//! - *The batch.* The title ends a batch of tasks with one null per thread
//!   and begins the next (and any phase its render thread records itself)
//!   after every task is recorded and submitted. Nothing is moved past a
//!   null.
//! - *A ring this is not written for*: an entry that is no task record, or
//!   numbers that do not go up, and nothing is moved.
//! - *Command memory.* The title shares its transient pages among its oldest
//!   tasks, as many as there are recording threads, and keeps a fifth for
//!   all. A younger task has only that fifth: with it used up the task sleeps
//!   until it is among the oldest. So none is moved while few of the fifth's
//!   pages are left ([`floor`]). At most [`most_ahead`] tasks run ahead of
//!   their turn at once, and at least two threads always take the head.
//! - *The distance.* No task is moved ahead of one [`REACH`] or more numbers
//!   older.
//! - *The view heap's buffer pass*, which the layer takes once a frame in the
//!   first list recorded that needs it, and which must not be submitted
//!   after a list that reads those buffers. `bogdy_gpu::phaseorder` takes it
//!   again for a lower task, so the picture does not rest on this rule; but
//!   the pass is better not taken in the longest phase, nor twice: while it
//!   is due, a phase that asked for it in the frame before is not moved ahead
//!   of an earlier one that did.
//! - *Ray-tracing structures.* A top level is recorded from the layer's map
//!   of the bottom levels recorded so far: a phase that ever built structures
//!   is not moved ahead of an earlier one that ever did, in the ring or being
//!   recorded.
//!
//! No thread's priority or cores change here (Darner 6eeff73e: its record
//! threads held at highest made the title's sound crackle).
//!
//! **Default.** With the switch unset, on where the card has at most
//! [`LARGEST_CARD_MB`] of its own memory, once the card is known; the title's
//! order until then and above.
//!
//! Adapted from Mandy `apps/leonida/src/subrender/longfirst.rs` (fb4f0f469,
//! 8eb89cf36, fcee90ad8, f34ee7d0a; GPL-3.0), itself adapted from
//! skuza-oss/vodka v0.7.6 `lpt_worker_lock_and_pick`, `ema_blend`,
//! `hoist_room` (0f331e0, GPL-3.0-or-later). Without Mandy's
//! `LEONIDA_PHASE_PRIORITY` and `LEONIDA_PHASE_CORES`; the measurement line
//! is ours.

use std::cell::Cell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::time::Instant;

use bogdy_game::subrender::{PhaseQueue, Subrender};
use bogdy_gpu::phaseorder::Noted;

/// Tasks in the title's ring.
const PLACES: usize = 128;
/// A phase shorter than this is never moved.
const LONG_US: u32 = 3_000;
/// How many numbers ahead of the oldest task in the ring one is moved at
/// most: near the most tasks a batch was seen to have (61, Mandy's count).
const REACH: u32 = 60;
/// Long phases ahead of their turn at once, unless a count is given.
const FEW: usize = 4;
/// A measured time above this counts as this in the average: a stall, not
/// the phase.
const MOST_US: u32 = 50_000;
/// Seconds between two lines of what the render phases cost.
const EVERY_S: u64 = 10;
/// Recording threads whose last end is kept, for the line's tail.
const WORKERS: usize = 16;
/// Phases named in the line.
const COSTLIEST: usize = 5;

/// `SUSPECT_PHASES_LONG_FIRST` (`text`): how many long phases may run ahead
/// of their turn at once; 0 is off. Unset, `1` and the words that turn a
/// switch on are [`FEW`], a count from 2 to 6 is that many.
fn few(text: Option<&str>) -> usize {
    let Some(text) = text.map(str::trim).filter(|t| !t.is_empty()) else { return FEW };
    match text.to_ascii_lowercase().as_str() {
        "0" | "off" | "false" | "no" => 0,
        "1" | "on" | "true" | "yes" => FEW,
        other => match other.parse::<usize>() {
            Ok(n @ 2..=6) => n,
            _ => {
                tracing::warn!("long phases first: SUSPECT_PHASES_LONG_FIRST={text} is not 0, 1 or a count from 2 to 6; read as 1");
                FEW
            }
        },
    }
}

/// The largest card, in MiB of its own memory, the long phases go first on by default.
///
/// Mandy's measurements (16 December 2026; theirs, not ours): an RTX 4060, an RTX 4070 Laptop (8 GB) and an
/// RTX 5070 Ti (16 GB) gained 4 to 9 % in 1080p, where the recording is the limit, and lost no frame rate in 1440p;
/// an RTX 5090 (32 GB) in 4K gained nothing and its frames came less evenly (p95 21.4 ms for 20.2).
const LARGEST_CARD_MB: u64 = 17_000;

/// Whether the default stands on a card with `mb` MiB of its own memory.
fn stands_on(mb: u64) -> bool {
    mb <= LARGEST_CARD_MB
}

/// Whether `SUSPECT_PHASES_LONG_FIRST` (`text`) says nothing, so that the card decides ([`stands_on`]).
fn by_card(text: Option<&str>) -> bool {
    text.is_none_or(|t| t.trim().is_empty())
}

/// How many of `threads` recording threads may run a task ahead of its turn
/// at once: two always take the oldest.
fn most_ahead(few: usize, threads: usize) -> usize {
    few.min(threads.saturating_sub(2))
}

/// The fewest transient pages that must be left for all tasks for one to be
/// moved, with `pages` in the title's pool (0: not made yet): a third of what
/// the title leaves for all at a frame's start ([`PhaseQueue::reserve`]), 8
/// at most.
fn floor(pages: u32) -> u32 {
    const MOST: u32 = 8;
    if pages == 0 { MOST } else { (pages.saturating_sub(4) / 5 / 3).min(MOST) }
}

/// Whether a phase of `a` microseconds is longer than one of `b` by more
/// than an eighth.
fn longer(a: u32, b: u32) -> bool {
    a > b.saturating_add(b / 8)
}

/// A task in the ring, as a thread about to take one sees it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Queued {
    /// Its number among the frame's tasks.
    number: u32,
    /// What its phase waits for is there (or it waits for nothing).
    ready: bool,
    /// Its phase's time.
    us: u32,
    /// Its phase asked for the view heap's buffer pass the last time.
    asks: bool,
    /// Its phase built ray-tracing structures once.
    builds: bool,
}

/// What the tasks being recorded, and the frame so far, hold back.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Now {
    /// The view heap's buffer pass is not taken yet this frame.
    pass_due: bool,
    /// A task that will ask for it, or that builds, is being recorded.
    asking: bool,
    building: bool,
}

/// What [`pick`] says: the place of the task to take (0: the head), and
/// whether a longer one was left for the buffer pass.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Pick {
    at: usize,
    left: bool,
}

/// Which of `queue` (the ring from its head, up to the batch's end) to take:
/// the longest phase that is ready, at least [`LONG_US`] long, less than
/// [`REACH`] numbers behind the head and, if the head is ready too, longer
/// than it; else the head.
fn pick(queue: &[Queued], now: Now) -> Pick {
    let Some(head) = queue.first() else { return Pick::default() };
    let mut best = (0, if head.ready { head.us } else { 0 });
    let mut asked_before = now.asking || head.asks;
    let mut built_before = now.building || head.builds;
    let mut left = false;
    for (at, q) in queue.iter().enumerate().skip(1) {
        if q.number.saturating_sub(head.number) >= REACH {
            break;
        }
        if q.ready && q.us >= LONG_US && longer(q.us, best.1) && !(q.builds && built_before) {
            if now.pass_due && q.asks && asked_before {
                left = true;
            } else {
                best = (at, q.us);
            }
        }
        asked_before |= q.asks;
        built_before |= q.builds;
    }
    Pick { at: best.0, left }
}

/// A phase, for [`Times`]: its function's place in the title and its number
/// (several phases carry the same number). Never 0.
fn key(function: usize, id: u32) -> u64 {
    (function as u64) << 16 | u64::from(id & 0x7FFF) << 1 | 1
}

/// The phase number in a [`key`].
fn id_of(key: u64) -> u32 {
    (key >> 1 & 0x7FFF) as u32
}

/// What a phase not measured yet weighs, by its number: the long ones of
/// two runs Mandy recorded on 12 December (RTX 4070 Laptop, Core Ultra 7
/// 155H). Number 67 is several phases and left out. Used in the first frame
/// only.
fn guess(id: u32) -> u32 {
    match id {
        1 => 13_300,
        78 => 9_500,
        65 => 8_200,
        11 => 6_900,
        69 => 6_200,
        25 => 5_300,
        _ => 0,
    }
}

/// An eighth of `us` into the average `old` (0: none yet, `us` is taken
/// whole).
fn blend(old: u32, us: u32) -> u32 {
    let us = us.clamp(1, MOST_US);
    if old == 0 { us } else { ((u64::from(old) * 7 + u64::from(us)) >> 3).max(1) as u32 }
}

const SLOTS: usize = 256;
/// In [`Slot::time`]: the phase asked for the buffer pass; the average.
const ASKS: u32 = 1 << 31;
const TIME: u32 = ASKS - 1;

struct Slot {
    /// [`key`]; 0: free. Written once.
    key: AtomicU64,
    /// The average in microseconds, and [`ASKS`].
    time: AtomicU32,
    /// It built ray-tracing structures once: kept, as a phase that builds
    /// only now and then is not known to before it does.
    built: AtomicBool,
    /// Its microseconds and its runs since the last line.
    sum: AtomicU64,
    runs: AtomicU32,
}

/// The phases' times over the last frames, by [`key`].
struct Times {
    slots: [Slot; SLOTS],
}

impl Times {
    const fn new() -> Self {
        Self {
            slots: [const {
                Slot { key: AtomicU64::new(0), time: AtomicU32::new(0), built: AtomicBool::new(false), sum: AtomicU64::new(0), runs: AtomicU32::new(0) }
            }; SLOTS],
        }
    }

    /// `key`'s slot, taken for it if it has none (`make`) and one is free.
    fn slot(&self, key: u64, make: bool) -> Option<&Slot> {
        let home = (key.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 56) as usize;
        for n in 0..SLOTS {
            let slot = &self.slots[(home + n) % SLOTS];
            let mut held = slot.key.load(Ordering::Acquire);
            if held == 0 {
                if !make {
                    return None;
                }
                held = match slot.key.compare_exchange(0, key, Ordering::AcqRel, Ordering::Acquire) {
                    Ok(_) => key,
                    Err(other) => other,
                };
            }
            if held == key {
                return Some(slot);
            }
        }
        None
    }

    /// The phase's average, whether it asked for the buffer pass the last
    /// time and whether it ever built; `None` before its first time.
    fn get(&self, key: u64) -> Option<(u32, Noted)> {
        let slot = self.slot(key, false)?;
        let time = slot.time.load(Ordering::Relaxed);
        (time != 0).then_some((time & TIME, Noted { asked: time & ASKS != 0, built: slot.built.load(Ordering::Relaxed) }))
    }

    /// The phase took `us`. (Two threads on one phase at once: the last
    /// one's average stays.) Whether it built for the first time.
    fn add(&self, key: u64, us: u32, noted: Noted) -> bool {
        let Some(slot) = self.slot(key, true) else { return false };
        // First: who finds the time finds this.
        let first = noted.built && !slot.built.swap(true, Ordering::AcqRel);
        let old = slot.time.load(Ordering::Relaxed) & TIME;
        slot.time.store(blend(old, us) | if noted.asked { ASKS } else { 0 }, Ordering::Release);
        slot.sum.fetch_add(u64::from(us), Ordering::Relaxed);
        slot.runs.fetch_add(1, Ordering::Relaxed);
        first
    }

    /// The `n` phases that took longest in all since the last call, longest
    /// first: (number, microseconds, runs). Their sums start again.
    fn costliest(&self, n: usize) -> Vec<(u32, u64, u32)> {
        let mut all: Vec<(u32, u64, u32)> = self
            .slots
            .iter()
            .filter_map(|s| {
                let key = s.key.load(Ordering::Acquire);
                (key != 0).then(|| (id_of(key), s.sum.swap(0, Ordering::Relaxed), s.runs.swap(0, Ordering::Relaxed)))
            })
            .filter(|t| t.2 != 0)
            .collect();
        all.sort_unstable_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        all.truncate(n);
        all
    }
}

/// Where the title's ring and tasks are.
struct Places {
    /// [`PLACES`] task pointers; the index of the last one taken; how many
    /// are in it.
    ring: *mut usize,
    read: *const u32,
    count: *const u32,
    /// The tasks' records, one behind the other.
    tasks: usize,
    task_size: usize,
    /// In a task: its phase's record, and its number among the frame's.
    phase_at: usize,
    number_at: usize,
    /// In a phase's record: the semaphore it waits for (0: none; its first
    /// word is its count, below 0 when released ahead), its function, its
    /// number.
    waits_at: usize,
    function_at: usize,
    id_at: usize,
}

// SAFETY: addresses of the title's image (or a test's memory), used under
// the ring's lock.
unsafe impl Send for Places {}
// SAFETY: as above.
unsafe impl Sync for Places {}

/// A task's phase, read from the title's records.
struct Phase {
    ready: bool,
    function: usize,
    id: u32,
}

impl Places {
    fn of(q: &PhaseQueue, base: usize) -> Self {
        Self {
            ring: (base + q.ring) as *mut usize,
            read: (base + q.read) as *const u32,
            count: (base + q.count) as *const u32,
            tasks: base + q.tasks,
            task_size: q.task_size,
            phase_at: q.phase_at,
            number_at: q.number_at,
            waits_at: q.waits_at,
            function_at: q.function_at,
            id_at: q.id_at,
        }
    }

    /// Whether `task` is one of the records.
    fn is_task(&self, task: usize) -> bool {
        task.checked_sub(self.tasks).is_some_and(|at| at % self.task_size == 0 && at / self.task_size < PLACES)
    }

    /// # Safety
    /// `task` is a task made and not done yet.
    unsafe fn number(&self, task: usize) -> u32 {
        // SAFETY: by contract.
        unsafe { ((task + self.number_at) as *const u32).read() }
    }

    /// # Safety
    /// `task` is a task made and not done yet.
    unsafe fn phase(&self, task: usize) -> Option<Phase> {
        // SAFETY: by contract; a phase's record lives as long as the title's
        // phase list, and its semaphore as long as the record.
        unsafe {
            let phase = ((task + self.phase_at) as *const usize).read();
            if phase == 0 {
                return None;
            }
            let waits = ((phase + self.waits_at) as *const usize).read();
            let ready = waits == 0 || (*(waits as *const AtomicI32)).load(Ordering::Acquire) < 0;
            let function = ((phase + self.function_at) as *const usize).read();
            let id = ((phase + self.id_at) as *const u32).read();
            Some(Phase { ready, function, id })
        }
    }
}

/// What a thread took, until its task is done.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Taken {
    /// It was moved to the head.
    ahead: bool,
    /// Its phase asked for the buffer pass the last time, or built once.
    asks: bool,
    builds: bool,
}

/// The state behind the two replaced calls, apart from where they are.
struct Order {
    places: Places,
    /// The title's image, for a phase function's place in it.
    base: usize,
    times: Times,
    /// Tasks taken ahead of their turn that are not done, and tasks being
    /// recorded that are expected to ask for the buffer pass or to build.
    ahead: AtomicU32,
    asking: AtomicU32,
    building: AtomicU32,
    /// Counted since the last line: taken ahead of a ready head, past a head
    /// that still waits, takes that left a longer one for the pass, and takes
    /// that left one for want of transient pages.
    counts: [AtomicU64; 4],
}

impl Order {
    const fn new(places: Places, base: usize) -> Self {
        Self {
            places,
            base,
            times: Times::new(),
            ahead: AtomicU32::new(0),
            asking: AtomicU32::new(0),
            building: AtomicU32::new(0),
            counts: [const { AtomicU64::new(0) }; 4],
        }
    }

    fn weight(&self, phase: &Phase) -> (u32, Noted) {
        let key = key(phase.function.wrapping_sub(self.base), phase.id);
        self.times.get(key).unwrap_or_else(|| (guess(phase.id), Noted { asked: true, built: true }))
    }

    /// The ring's head made the task to take now, with fewer than `most`
    /// tasks ahead of their turn; `pass_due` is asked only if one may be
    /// moved, `few_pages` (too few transient pages are left to move one) only
    /// if one is to be. What the thread takes next is counted as being
    /// recorded until [`Order::until_done`]'s guard goes.
    ///
    /// # Safety
    /// The ring's lock is held by the thread that takes the head next, and
    /// [`Places`] names the title's ring.
    unsafe fn choose(&self, most: u32, pass_due: impl FnOnce() -> bool, few_pages: impl FnOnce() -> bool) -> Taken {
        let p = &self.places;
        // SAFETY: the ring and its indices, under its lock; every entry is a
        // null or a task made and not taken.
        unsafe {
            let (read, count) = (p.read.read_volatile() as usize, p.count.read_volatile() as usize);
            if count == 0 || count > PLACES || read >= PLACES {
                return Taken::default();
            }
            let place = |k: usize| p.ring.add((read + 1 + k) % PLACES);
            let head = place(0).read();
            if head == 0 || !p.is_task(head) {
                return Taken::default();
            }
            let mut tasks = [0usize; PLACES];
            let mut queue = [Queued::default(); PLACES];
            let mut n = 0;
            let look = if self.ahead.load(Ordering::Relaxed) < most { count } else { 1 };
            while n < look {
                let task = place(n).read();
                if task == 0 {
                    break;
                }
                let number = if p.is_task(task) { p.number(task) } else { 0 };
                if n > 0 && number <= queue[n - 1].number {
                    // Not the ring this is written for: the title's order.
                    n = 1;
                    break;
                }
                let Some(phase) = p.phase(task) else { break };
                let (us, noted) = self.weight(&phase);
                (tasks[n], queue[n]) = (task, Queued { number, ready: phase.ready, us, asks: noted.asked, builds: noted.built });
                n += 1;
            }
            if n == 0 {
                return Taken::default();
            }
            let under_way = |c: &AtomicU32| c.load(Ordering::Relaxed) != 0;
            let Pick { mut at, left } = if n > 1 {
                pick(&queue[..n], Now { pass_due: pass_due(), asking: under_way(&self.asking), building: under_way(&self.building) })
            } else {
                Pick::default()
            };
            if at > 0 && few_pages() {
                at = 0;
                self.counts[3].fetch_add(1, Ordering::Relaxed);
            }
            if at > 0 {
                // The rest keep their order.
                for k in (1..=at).rev() {
                    place(k).write(tasks[k - 1]);
                }
                place(0).write(tasks[at]);
                self.ahead.fetch_add(1, Ordering::Relaxed);
                self.counts[usize::from(!queue[0].ready)].fetch_add(1, Ordering::Relaxed);
            }
            if left {
                self.counts[2].fetch_add(1, Ordering::Relaxed);
            }
            let Queued { asks, builds, .. } = queue[at];
            self.asking.fetch_add(u32::from(asks), Ordering::Relaxed);
            self.building.fetch_add(u32::from(builds), Ordering::Relaxed);
            Taken { ahead: at > 0, asks, builds }
        }
    }

    /// A task's end, as a guard: counted however it ends.
    fn until_done(&self, taken: Taken) -> Running<'_> {
        Running { order: self, taken }
    }
}

struct Running<'a> {
    order: &'a Order,
    taken: Taken,
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.order.ahead.fetch_sub(u32::from(self.taken.ahead), Ordering::Relaxed);
        self.order.asking.fetch_sub(u32::from(self.taken.asks), Ordering::Relaxed);
        self.order.building.fetch_sub(u32::from(self.taken.builds), Ordering::Relaxed);
    }
}

/// Of the recording threads' last ends (`ends`, from a fixed instant) and a
/// run of the render phases that began at `began` and ended at `end`: how
/// long after `began` the last of those that ended in it ended, and how long
/// after the one before it (none with fewer than two).
fn tail(ends: impl IntoIterator<Item = u64>, began: u64, end: u64) -> Option<(u64, Option<u64>)> {
    let (mut last, mut second): (Option<u64>, Option<u64>) = (None, None);
    for e in ends.into_iter().filter(|&e| e >= began) {
        if last.is_none_or(|l| e > l) {
            second = last;
            last = Some(e);
        } else if second.is_none_or(|s| e > s) {
            second = Some(e);
        }
    }
    let last = last?;
    Some((last.min(end).saturating_sub(began), second.map(|s| last - s)))
}

/// What the render thread's runs of the render phases took since the last
/// line ([`Live::run_ended`]).
#[derive(Default)]
struct Runs {
    frames: u64,
    /// Microseconds in `frame_run_render_phases`, and the longest one.
    run: u64,
    run_max: u64,
    /// Microseconds from a run's start to the end of its last task.
    until: u64,
    /// Microseconds between the last two recording threads' ends, the
    /// longest one, and in how many frames two threads ended.
    gap: u64,
    gap_max: u64,
    gaps: u64,
}

struct Live {
    order: Order,
    /// The functions the two replaced calls named.
    lock: usize,
    exec: usize,
    /// Tasks ahead of their turn at most (0: the order is the title's).
    most: u32,
    /// [`Live::most`], or 0 until the card says the default stands on it
    /// ([`Live::ask_card`]) and where it does not.
    now: AtomicU32,
    /// The card is still to be asked.
    asks_card: AtomicBool,
    /// The call that records a task is replaced: there is something to measure.
    placed: AtomicBool,
    /// The transient pages left for every task, and those of the pool.
    reserve: *const u32,
    pages: *const u32,
    /// The fewest pages left for all while a task ran ahead of its turn
    /// (looked at whenever a task is taken, and at the end of each that ran
    /// ahead), since the last line.
    fewest_pages: AtomicU32,
    /// Times are counted from this.
    epoch: Instant,
    /// The start of the run under way (nanoseconds from `epoch`).
    run_began: AtomicU64,
    /// Each recording thread's last task's end (nanoseconds from `epoch`),
    /// and how many threads have a place here.
    ends: [AtomicU64; WORKERS],
    workers: AtomicUsize,
    /// Microseconds recorded on all threads since the last line.
    busy: AtomicU64,
    /// The render thread's alone.
    runs: std::sync::Mutex<(Runs, Option<Instant>)>,
}

// SAFETY: `reserve` and `pages` are words of the title's image, read only.
unsafe impl Send for Live {}
// SAFETY: as above.
unsafe impl Sync for Live {}

static LIVE: OnceLock<Live> = OnceLock::new();

thread_local! {
    /// What this thread took and has not begun.
    static TAKEN: Cell<Taken> = const { Cell::new(Taken { ahead: false, asks: false, builds: false }) };
    /// This recording thread's place in [`Live::ends`], plus one (0: none yet).
    static WORKER: Cell<usize> = const { Cell::new(0) };
}

/// In place of the recording threads' lock of the ring before they take its
/// head: the lock, then the choice of the head.
extern "system" fn lock_and_choose(mutex: usize) -> usize {
    // Placed only with the state there.
    let Some(live) = LIVE.get() else { std::process::abort() };
    // SAFETY: the function the title's call named.
    let lock: extern "system" fn(usize) -> usize = unsafe { std::mem::transmute(live.lock) };
    let locked = lock(mutex);
    let most = live.now.load(Ordering::Relaxed);
    if most == 0 {
        // The title's order (off by the card, or not known yet).
        TAKEN.set(Taken::default());
        return locked;
    }
    // SAFETY: this thread holds the ring's lock and takes its head next.
    let taken = unsafe { live.order.choose(most, bogdy_gpu::phaseorder::pass_due, || live.few_pages()) };
    if live.order.ahead.load(Ordering::Relaxed) != 0 {
        live.see_pages();
    }
    TAKEN.set(taken);
    locked
}

/// In place of the recording threads' call that records a task: the same
/// call, timed, and its place in the order told to the layer.
extern "system" fn exec(task: usize, context: usize, compute: usize) -> u64 {
    let Some(live) = LIVE.get() else { std::process::abort() };
    let order = &live.order;
    // SAFETY: the function the title's call named.
    let original: extern "system" fn(usize, usize, usize) -> u64 = unsafe { std::mem::transmute(live.exec) };
    let taken = TAKEN.take();
    let _running = order.until_done(taken);
    let known = order.places.is_task(task);
    // SAFETY: the title's task, which it is about to read.
    let (number, phase) = if known { unsafe { (order.places.number(task), order.places.phase(task)) } } else { (0, None) };
    let key = phase.map(|p| key(p.function.wrapping_sub(order.base), p.id));
    // Told only where the order changes: else the layer's once a frame work
    // stays as it was.
    let recording = (known && live.now.load(Ordering::Relaxed) > 0).then(|| bogdy_gpu::phaseorder::recording(number, taken.ahead));
    let began = Instant::now();
    let result = original(task, context, compute);
    let end = Instant::now();
    let us = u32::try_from(end.duration_since(began).as_micros()).unwrap_or(u32::MAX);
    live.busy.fetch_add(u64::from(us), Ordering::Relaxed);
    live.ended(end);
    if let Some(key) = key {
        let noted = recording.as_ref().map_or_else(Noted::default, |r| r.noted());
        if order.times.add(key, us, noted) {
            tracing::info!(
                "long phases first: phase {} builds ray-tracing structures; from now on it starts after earlier ones that do",
                id_of(key)
            );
        }
    }
    if taken.ahead {
        live.see_pages();
    }
    result
}

/// The render thread begins a frame's render phases.
pub(super) fn run_started() {
    let Some(live) = LIVE.get().filter(|l| l.placed.load(Ordering::Relaxed)) else { return };
    live.ask_card(bogdy_gpu::cardmem::card_mb);
    if live.now.load(Ordering::Relaxed) > 0 {
        bogdy_gpu::phaseorder::run_started();
    }
    live.run_began.store(live.nanos(Instant::now()), Ordering::Relaxed);
}

/// The render thread's run of the render phases returned.
pub(super) fn run_ended() {
    let Some(live) = LIVE.get().filter(|l| l.placed.load(Ordering::Relaxed)) else { return };
    live.run_ended(Instant::now());
}

impl Live {
    /// What `threads` recording threads do in the image at `base`, with `few`
    /// long phases ahead of their turn at once if the threads allow it.
    fn new(q: &PhaseQueue, base: usize, few: usize, threads: usize) -> Self {
        let named = |site: &bogdy_game::mips::CallSite| {
            let rel = i32::from_le_bytes([site.bytes[1], site.bytes[2], site.bytes[3], site.bytes[4]]);
            (base + site.rva + 5).wrapping_add_signed(rel as isize)
        };
        Self {
            order: Order::new(Places::of(q, base), base),
            lock: named(&q.lock_to_take),
            exec: named(&q.exec),
            most: most_ahead(few, threads) as u32,
            now: AtomicU32::new(most_ahead(few, threads) as u32),
            asks_card: AtomicBool::new(false),
            placed: AtomicBool::new(false),
            reserve: (base + q.reserve) as *const u32,
            pages: (base + q.pages) as *const u32,
            fewest_pages: AtomicU32::new(u32::MAX),
            epoch: Instant::now(),
            run_began: AtomicU64::new(0),
            ends: [const { AtomicU64::new(0) }; WORKERS],
            workers: AtomicUsize::new(0),
            busy: AtomicU64::new(0),
            runs: std::sync::Mutex::new((Runs::default(), None)),
        }
    }

    /// The title's order until the card is known, then the long phases first
    /// only where that stands by default: for a switch that says nothing.
    fn left_to_the_card(self) -> Self {
        Self { now: AtomicU32::new(0), asks_card: AtomicBool::new(self.most > 0), ..self }
    }

    /// Between two runs of the render phases, on the render thread: `card`
    /// (the card's memory in MiB) is asked until it is known, once.
    fn ask_card(&self, card: impl FnOnce() -> Option<u64>) {
        if !self.asks_card.load(Ordering::Relaxed) {
            return;
        }
        let Some(mb) = card() else { return };
        self.asks_card.store(false, Ordering::Relaxed);
        let on = stands_on(mb);
        self.now.store(if on { self.most } else { 0 }, Ordering::Relaxed);
        tracing::info!(
            "long phases first: {} by default on this card (card_mb={mb}, on up to {LARGEST_CARD_MB} MB; SUSPECT_PHASES_LONG_FIRST=1 or 0 chooses)",
            if on { "on" } else { "off" },
        );
    }

    /// Whether too few transient pages are left for all to move a task.
    fn few_pages(&self) -> bool {
        // SAFETY: words of the title's image.
        unsafe { self.reserve.read_volatile() < floor(self.pages.read_volatile()) }
    }

    fn see_pages(&self) {
        // SAFETY: a word of the title's image.
        self.fewest_pages.fetch_min(unsafe { self.reserve.read_volatile() }, Ordering::Relaxed);
    }

    fn nanos(&self, at: Instant) -> u64 {
        u64::try_from(at.saturating_duration_since(self.epoch).as_nanos()).unwrap_or(u64::MAX)
    }

    /// This recording thread's task ended at `end`.
    fn ended(&self, end: Instant) {
        let mut worker = WORKER.get();
        if worker == 0 {
            worker = self.workers.fetch_add(1, Ordering::Relaxed) + 1;
            WORKER.set(worker);
        }
        if let Some(last) = self.ends.get(worker - 1) {
            last.store(self.nanos(end), Ordering::Relaxed);
        }
    }

    /// The render thread's run of the render phases ended at `end`.
    fn run_ended(&self, end: Instant) {
        let Ok(mut runs) = self.runs.try_lock() else { return };
        let (runs, last_line) = &mut *runs;
        let began = self.run_began.load(Ordering::Relaxed);
        let end_ns = self.nanos(end);
        let run = end_ns.saturating_sub(began) / 1000;
        runs.frames += 1;
        runs.run += run;
        runs.run_max = runs.run_max.max(run);
        if let Some((until, gap)) = tail(self.ends.iter().map(|e| e.load(Ordering::Relaxed)), began, end_ns) {
            runs.until += until / 1000;
            if let Some(gap) = gap {
                runs.gap += gap / 1000;
                runs.gap_max = runs.gap_max.max(gap / 1000);
                runs.gaps += 1;
            }
        }
        let due = last_line.is_some_and(|at| end.saturating_duration_since(at).as_secs() >= EVERY_S);
        if last_line.is_none() || due {
            *last_line = Some(end);
        }
        if due {
            let line = self.line(std::mem::take(runs));
            tracing::info!("{line}");
        }
    }

    /// One line of what the render phases cost per frame since the last one,
    /// and what the order did.
    fn line(&self, runs: Runs) -> String {
        let frames = runs.frames.max(1) as f64;
        let per_frame = |n: u64| n as f64 / frames;
        let ms = |us: u64| us as f64 / 1000.0;
        let [ahead, past, left, short] = self.order.counts.each_ref().map(|c| per_frame(c.swap(0, Ordering::Relaxed)));
        let pages = self.fewest_pages.swap(u32::MAX, Ordering::Relaxed);
        let costliest: Vec<String> = self
            .order
            .times
            .costliest(COSTLIEST)
            .into_iter()
            .map(|(id, us, runs)| {
                let each = per_frame(u64::from(runs));
                let ms = ms(us) / frames;
                if each > 1.5 { format!("[{id}] {ms:.2} ({each:.0} runs)") } else { format!("[{id}] {ms:.2}") }
            })
            .collect();
        format!(
            "render phases, per frame over {} frames: {:.2} ms in frame_run_render_phases on the render thread (longest {:.1}), \
             {:.2} ms of it until the last task was recorded (its wait for recording is at most that); the last recording thread \
             ends {:.2} ms after the one before it (longest {:.1}); {:.2} ms recorded on {} threads; costliest phases (ms per \
             frame): {}; long phases first {}: {:.2} started ahead of their turn ({ahead:.2} before a shorter one, {past:.2} past \
             one still waiting), {left:.2} left for the view heap's buffer pass, that pass taken again {:.2} times, {short:.2} \
             left for want of transient pages (under {} for all), fewest left while one ran ahead: {}",
            runs.frames,
            ms(runs.run) / frames,
            ms(runs.run_max),
            ms(runs.until) / frames,
            if runs.gaps == 0 { 0.0 } else { ms(runs.gap) / runs.gaps as f64 },
            ms(runs.gap_max),
            ms(self.busy.swap(0, Ordering::Relaxed)) / frames,
            self.workers.load(Ordering::Relaxed).min(WORKERS),
            if costliest.is_empty() { "none".to_string() } else { costliest.join(", ") },
            if self.now.load(Ordering::Relaxed) > 0 { "on" } else { "off" },
            ahead + past,
            per_frame(bogdy_gpu::phaseorder::taken_again()),
            // SAFETY: a word of the title's image.
            floor(unsafe { self.pages.read_volatile() }),
            if pages == u32::MAX { "none ran ahead".to_string() } else { pages.to_string() },
        )
    }
}

/// Replaces the recording threads' two calls in the image at `base` where
/// `threads` of them run: the one that records a task always (it is timed,
/// for the line), the lock before a task is taken unless the switch is off.
/// Before the title runs, and with `frame_run_render_phases` detoured
/// ([`run_started`], [`run_ended`]).
pub(super) fn install(s: &Subrender, base: usize, threads: usize) {
    let text = std::env::var("SUSPECT_PHASES_LONG_FIRST").ok();
    let few = few(text.as_deref());
    let q = &s.phase_queue;
    let live = Live::new(q, base, few, threads);
    let card = by_card(text.as_deref());
    let live = if card { live.left_to_the_card() } else { live };
    let most = live.most;
    // Both calls are looked at before one is replaced: a task moved and not
    // counted when done would be ahead of its turn for good.
    // SAFETY: the table is for this exact image (its hash), mapped at `base`.
    let there = |site: &bogdy_game::mips::CallSite| unsafe {
        std::slice::from_raw_parts((base + site.rva) as *const u8, 5) == site.bytes
    };
    if !there(&q.exec) || !there(&q.lock_to_take) {
        tracing::warn!("long phases first: the recording threads' calls are not this build's; the title's order stays, nothing is measured");
        return;
    }
    if LIVE.set(live).is_err() {
        return;
    }
    // SAFETY: as above; `call_site` compares the bytes again, and no title
    // code runs yet.
    unsafe {
        if let Err(e) = bogdy_loader::call_site(base + q.exec.rva, &q.exec.bytes, exec as *const () as usize) {
            tracing::warn!("long phases first: the call that records a task not replaced: {e}; the title's order stays, nothing is measured");
            return;
        }
        if let Some(live) = LIVE.get() {
            live.placed.store(true, Ordering::Relaxed);
        }
        if most > 0
            && let Err(e) = bogdy_loader::call_site(base + q.lock_to_take.rva, &q.lock_to_take.bytes, lock_and_choose as *const () as usize)
        {
            if let Some(live) = LIVE.get() {
                live.now.store(0, Ordering::Relaxed);
                live.asks_card.store(false, Ordering::Relaxed);
            }
            tracing::warn!("long phases first: the lock before a task is taken not replaced: {e}; the title's order stays");
            return;
        }
    }
    let state = match (most, card) {
        (0, _) => "off".to_string(),
        (most, true) => format!("by the card's memory once it is known (on up to {LARGEST_CARD_MB} MB), at most {most} ahead of their turn at once"),
        (most, false) => format!("on, at most {most} ahead of their turn at once"),
    };
    tracing::info!(
        "long phases first: {state} (SUSPECT_PHASES_LONG_FIRST={}, {threads} recording threads); the render phases' times every {EVERY_S} s (`render phases, per frame`)",
        text.as_deref().map(str::trim).filter(|t| !t.is_empty()).unwrap_or("unset"),
    );
}

#[cfg(test)]
mod tests;
