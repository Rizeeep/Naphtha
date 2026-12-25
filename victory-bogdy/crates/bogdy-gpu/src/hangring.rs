//! V2.7, the card's hangs (`DXGI_ERROR_DEVICE_HUNG`): the hold of what
//! `crate::host::retire` lets go, and what the layer itself remembers for the
//! report of a device removal, with no DRED.
//!
//! **The hold** (`BOGDY_RETIRE_HOLD`, AMD cards only, off unless asked for).
//! `retire` fences an object against the submissions *started*: it goes at
//! once when none runs, else when those running have finished. A title list
//! recorded, or closed, and not yet submitted is in none of them. That is
//! right while every list holds what it names (`HostList::keep`/`hold`, the
//! staged views' order of lists, a span of a reserved buffer), and the layer
//! counts on it; it is also the one thing nothing checks (`crate::rt`'s
//! module notes name a list that traces structures it holds no span of).
//! With the hold on, what is retired outside a submission's own window waits
//! for [`HOLD_DEFAULT`] more submissions than those started when it was
//! retired: the idiom of `BOGDY_BURY_LAG` (the sweep) and of
//! `crate::ownedslab`'s `REUSE_GRACE`. It only ever lengthens a life: an
//! entry never goes before V2.6 would have let it go ([`HoldQueue::take`],
//! its floor).
//!
//! What a submission retires *for itself* is left exactly as in V2.6
//! ([`own_submission`]): its upload buffers and copies, which no title list
//! names, and the steps a list runs when it is submitted, some of which use
//! `retire` to run work when that submission has finished (`crate::rt`'s
//! `Remake` and `SwapShown`): holding those back would show a stale top
//! level for that many submissions, and sending some of them one way and
//! some another could run them out of their order. They go to the retired
//! queue behind their own submission: never into this hold, and not into
//! V2.8's list fence (`crate::host`'s `listfence`) either. The window alone
//! does not decide that: what a title list may name (a released heap of
//! ours, a buffer placed in a heap a title list reads) is fenced against
//! the title lists out wherever it is retired (`crate::host::list_nameable`),
//! and in its own window it then goes to the retired queue behind the
//! submission carrying the last such list, still never into this hold.
//!
//! Retiring only queues ([`Hold::push`]): the thread that retires may hold
//! locks of its own, and runs nobody else's drops. What is due is dropped
//! where V2.6 drops what waited, at a submission's burial, and by a keeper
//! thread that looks every [`HOLD_TICK_MS`] while anything waits (submissions
//! can stop: a load, a pause, a PREPARE with no window) and sleeps otherwise.
//!
//! The queue is bounded four ways, each of which falls back to V2.6's own
//! condition and never below it: [`HOLD_MOST`] entries, [`HOLD_MOST_BYTES`]
//! of estimated card memory, [`HOLD_MOST_US`] of age, and memory pressure
//! ([`Hold::pressed`]: a heap that could not be made, the pressure level).
//!
//! **The rings** (AMD cards only: one load and a compare elsewhere,
//! [`rings_on`]): the last lists submitted with the last pipelines each
//! bound ([`list_sent`]: their names kept by reference, nothing parsed), and
//! the last objects retired with the submissions started and finished then
//! ([`note_retired`]: relaxed stores into a fixed array). They are read once,
//! at a removal ([`removal_text`]).

use std::cell::Cell;
use std::collections::VecDeque;
use std::fmt::Write;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};

/// The switch of [`hold`].
pub(crate) const HOLD_VAR: &str = "BOGDY_RETIRE_HOLD";
/// Submissions past those started that a retired object waits for, with the
/// switch on and no number given (as `crate::ownedslab`'s `REUSE_GRACE`).
pub(crate) const HOLD_DEFAULT: u64 = 16;
/// The most submissions the switch may ask for.
const HOLD_MOST_SUBMISSIONS: u64 = 256;
/// Entries past which the oldest go on V2.6's condition alone.
pub(crate) const HOLD_MOST: usize = 4096;
/// Estimated bytes of card memory held past which the oldest go on V2.6's
/// condition alone.
pub(crate) const HOLD_MOST_BYTES: u64 = 128 << 20;
/// The age, in microseconds, past which an entry goes on V2.6's condition
/// alone: submissions can stop (a load, a pause) while objects are retired.
pub(crate) const HOLD_MOST_US: u64 = 500_000;
/// How often the keeper thread looks while anything waits, in milliseconds.
pub(crate) const HOLD_TICK_MS: u64 = 250;

/// The submissions `value` of `BOGDY_RETIRE_HOLD` holds a retired object
/// for, on a card that is AMD's or not; 0: V2.6's `retire`, unchanged. Opt-in:
/// unset is 0. Never on another card, whatever the value.
/// `1`/`on`/`true`/`yes` is [`HOLD_DEFAULT`], a number from 2 to
/// [`HOLD_MOST_SUBMISSIONS`] (more is that most) is that many, anything else
/// is 0.
pub(crate) fn hold_for(value: Option<&str>, is_amd: bool) -> u64 {
    if !is_amd {
        return 0;
    }
    let Some(value) = value.map(str::trim) else {
        return 0;
    };
    if ["1", "on", "true", "yes"]
        .iter()
        .any(|on| value.eq_ignore_ascii_case(on))
    {
        return HOLD_DEFAULT;
    }
    match value.parse::<u64>() {
        Ok(n) if n >= 2 => n.min(HOLD_MOST_SUBMISSIONS),
        _ => 0,
    }
}

/// [`hold_for`] of this run, said once. 0 while the host is not made (the
/// card is not known), and not kept then: this never makes the host
/// (`crate::host::made_is_amd`), so a retirement before it, or while it is
/// being made, is V2.6's.
pub(crate) fn hold() -> u64 {
    static HOLD: OnceLock<u64> = OnceLock::new();
    if let Some(hold) = HOLD.get() {
        return *hold;
    }
    let Some(amd) = crate::host::made_is_amd() else {
        return 0;
    };
    *HOLD.get_or_init(|| {
        let value = bogdy_core::switches::var(HOLD_VAR);
        let hold = hold_for(value.as_deref(), amd);
        if hold > 0 || value.is_some() {
            tracing::info!(
                submissions = hold,
                amd,
                "retire hold: host objects let go outside a submission's own window wait for that many more \
                 submissions than those started, at most {HOLD_MOST} of them, {} MB estimated and {} ms each, and \
                 not under memory pressure (BOGDY_RETIRE_HOLD; AMD only, off by default: 1 = {HOLD_DEFAULT} \
                 submissions, 0 = V2.6)",
                HOLD_MOST_BYTES >> 20,
                HOLD_MOST_US / 1000
            );
        }
        hold
    })
}

thread_local! {
    /// Whether the thread is inside the window of a submission of its own
    /// ([`own_submission`]).
    static OWN: Cell<bool> = const { Cell::new(false) };
    /// Whether the thread is dropping what the hold let go ([`draining`]).
    static DRAINING: Cell<bool> = const { Cell::new(false) };
}

/// A thread's [`OWN`] as it was, put back when this goes.
pub(crate) struct Own(bool);

impl Drop for Own {
    fn drop(&mut self) {
        let _ = OWN.try_with(|own| own.set(self.0));
    }
}

/// From now until what it returns goes, the thread prepares and sends a
/// submission it has counted started: what it retires is that submission's
/// own, and waits as in V2.6.
pub(crate) fn own_submission() -> Own {
    Own(OWN.try_with(|own| own.replace(true)).unwrap_or(false))
}

/// From now until what it returns goes, the thread is outside any
/// submission's own window, whatever called it (the burial of what waited:
/// what those drops retire is not the submission's own).
pub(crate) fn outside_submission() -> Own {
    Own(OWN.try_with(|own| own.replace(false)).unwrap_or(false))
}

/// Whether the thread is inside a submission's own window.
pub(crate) fn in_own_submission() -> bool {
    OWN.try_with(Cell::get).unwrap_or(false)
}

/// A thread's [`DRAINING`], cleared when this goes.
pub(crate) struct Draining(());

impl Drop for Draining {
    fn drop(&mut self) {
        let _ = DRAINING.try_with(|d| d.set(false));
    }
}

/// `Some` if the thread is not already dropping what the hold let go: a
/// burial asked for from inside one of those drops would take and drop more
/// from inside the last, one stack frame deeper every time.
pub(crate) fn draining() -> Option<Draining> {
    let was = DRAINING.try_with(|d| d.replace(true)).unwrap_or(true);
    (!was).then_some(Draining(()))
}

/// One object held ([`HoldQueue`]).
struct Held<T> {
    /// The submissions started when it was retired: V2.6 lets it go once
    /// they have finished.
    floor: u64,
    /// The submission the hold waits for, and the parts sent early
    /// ([`HoldQueue::parts`]) when it was retired: those started since are
    /// waited for besides.
    due: u64,
    parts: u64,
    /// When it was retired (`crate::host::now_us`).
    at: u64,
    /// Its card memory, estimated (0: not known).
    bytes: u64,
    object: T,
}

/// Why [`HoldQueue::take`] let entries go, and the queue's size: counts
/// since the start.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct HoldStats {
    /// Entries pushed.
    pub(crate) held: u64,
    /// Let go with the submissions they waited for finished.
    pub(crate) due: u64,
    /// Let go before those: past [`HOLD_MOST_US`]; past [`HOLD_MOST`]
    /// entries or [`HOLD_MOST_BYTES`]; under memory pressure.
    pub(crate) aged: u64,
    pub(crate) forced: u64,
    pub(crate) pressed: u64,
    /// The most entries waiting at once, and those waiting now.
    pub(crate) most: u64,
    pub(crate) waiting: u64,
    /// The most estimated bytes waiting at once, and those waiting now.
    pub(crate) most_bytes: u64,
    pub(crate) bytes: u64,
}

/// What `retire` holds back, oldest first. An entry goes, from the front
/// only, once the submissions started when it was retired have finished
/// (V2.6's own condition, never waived) and one of: the submission it waits
/// for has finished, memory presses, it is older than [`HOLD_MOST_US`], or
/// more than [`HOLD_MOST`] entries or [`HOLD_MOST_BYTES`] wait. Two threads
/// can push out of the order of their stamps: the later-stamped entry in
/// front then makes the other wait for it, which only holds it longer.
pub(crate) struct HoldQueue<T> {
    entries: VecDeque<Held<T>>,
    stats: HoldStats,
    /// The submissions started that were parts of a call
    /// (`crate::host::early_parts`; a stand-in in the tests): they do not
    /// count towards the hold.
    parts: fn() -> u64,
}

impl<T> HoldQueue<T> {
    pub(crate) const fn new() -> Self {
        Self::with_parts(crate::host::early_parts)
    }

    const fn with_parts(parts: fn() -> u64) -> Self {
        Self {
            parts,
            entries: VecDeque::new(),
            stats: HoldStats {
                held: 0,
                due: 0,
                aged: 0,
                forced: 0,
                pressed: 0,
                most: 0,
                waiting: 0,
                most_bytes: 0,
                bytes: 0,
            },
        }
    }

    /// `object` of `bytes` estimated, retired at `now` with `started`
    /// submissions started, waits for `hold` more than those.
    pub(crate) fn push(&mut self, started: u64, hold: u64, now: u64, bytes: u64, object: T) {
        self.push_from(started, (self.parts)(), hold, now, bytes, object);
    }

    /// [`HoldQueue::push`] of what was let go earlier than now, when `parts`
    /// of the `started` submissions were parts sent early.
    fn push_from(&mut self, started: u64, parts: u64, hold: u64, now: u64, bytes: u64, object: T) {
        self.entries.push_back(Held {
            floor: started,
            due: started.saturating_add(hold),
            parts,
            at: now,
            bytes,
            object,
        });
        self.stats.held += 1;
        self.stats.waiting = self.entries.len() as u64;
        self.stats.most = self.stats.most.max(self.stats.waiting);
        self.stats.bytes = self.stats.bytes.saturating_add(bytes);
        self.stats.most_bytes = self.stats.most_bytes.max(self.stats.bytes);
    }

    /// Whether the queue is past one of its bounds.
    fn over(&self) -> bool {
        self.entries.len() > HOLD_MOST || self.stats.bytes > HOLD_MOST_BYTES
    }

    /// Moves to `out`, oldest first, what may go with `finished` submissions
    /// finished at `now`; with memory `pressed`, all that V2.6 would have
    /// let go.
    pub(crate) fn take(&mut self, finished: u64, now: u64, pressed: bool, out: &mut Vec<T>) {
        let parts = (self.parts)();
        while let Some(front) = self.entries.front() {
            if front.floor > finished {
                break;
            }
            if front.due.saturating_add(parts.saturating_sub(front.parts)) <= finished {
                self.stats.due += 1;
            } else if pressed {
                self.stats.pressed += 1;
            } else if now.saturating_sub(front.at) >= HOLD_MOST_US {
                self.stats.aged += 1;
            } else if self.over() {
                self.stats.forced += 1;
            } else {
                break;
            }
            if let Some(held) = self.entries.pop_front() {
                self.stats.bytes = self.stats.bytes.saturating_sub(held.bytes);
                out.push(held.object);
            }
        }
        self.stats.waiting = self.entries.len() as u64;
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub(crate) fn stats(&self) -> HoldStats {
        self.stats
    }
}

/// A [`HoldQueue`] any thread retires into: its lock, whether it holds
/// anything (read before the lock), and whether memory presses.
pub(crate) struct Hold<T> {
    queue: Mutex<HoldQueue<T>>,
    any: AtomicBool,
    pressure: AtomicBool,
}

impl<T> Hold<T> {
    pub(crate) const fn new() -> Self {
        Self {
            queue: Mutex::new(HoldQueue::new()),
            any: AtomicBool::new(false),
            pressure: AtomicBool::new(false),
        }
    }

    fn queue(&self) -> std::sync::MutexGuard<'_, HoldQueue<T>> {
        self.queue.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Queues `object` ([`HoldQueue::push`]) and drops nothing: the caller
    /// may hold locks of its own. True if something should look at the queue
    /// soon: it was empty (nothing was looking), or it is past a bound.
    pub(crate) fn push(&self, started: u64, hold: u64, now: u64, bytes: u64, object: T) -> bool {
        let mut queue = self.queue();
        let was_empty = queue.is_empty();
        queue.push(started, hold, now, bytes, object);
        self.any.store(true, Relaxed);
        was_empty || queue.over()
    }

    /// Queues each of `objects` (its hold and its estimated bytes with it),
    /// retired with `started` submissions started, `parts` of them parts sent
    /// early, under one lock: what the list fence lets go at a submission's
    /// start (`crate::host`), queued by its router once more may have
    /// started. As [`Hold::push`]: drops nothing, true if something should look.
    pub(crate) fn push_all(&self, started: u64, parts: u64, now: u64, objects: Vec<(u64, u64, T)>) -> bool {
        if objects.is_empty() {
            return false;
        }
        let mut queue = self.queue();
        let was_empty = queue.is_empty();
        for (hold, bytes, object) in objects {
            queue.push_from(started, parts, hold, now, bytes, object);
        }
        self.any.store(true, Relaxed);
        was_empty || queue.over()
    }

    /// Whether anything waits.
    pub(crate) fn any(&self) -> bool {
        self.any.load(Relaxed)
    }

    /// Memory presses: the next [`Hold::drain`] lets go of all that V2.6
    /// would have let go. Drops nothing here. False if nothing waits.
    pub(crate) fn pressed(&self) -> bool {
        if !self.any() {
            return false;
        }
        self.pressure.store(true, Relaxed);
        true
    }

    /// Hands `sink` what may go with `finished` submissions finished at
    /// `now`, taken under the lock and handed over outside it. Nothing from
    /// a thread already inside a `sink` of the hold's ([`draining`]).
    pub(crate) fn drain(&self, finished: u64, now: u64, sink: impl FnOnce(Vec<T>)) {
        if !self.any() {
            return;
        }
        let Some(_draining) = draining() else { return };
        let mut due = Vec::new();
        {
            let mut queue = self.queue();
            let pressed = self.pressure.swap(false, Relaxed);
            queue.take(finished, now, pressed, &mut due);
            self.any.store(!queue.is_empty(), Relaxed);
        }
        if !due.is_empty() {
            sink(due);
        }
    }

    pub(crate) fn stats(&self) -> HoldStats {
        self.queue().stats()
    }
}

/// The hold's figures, for the removal's report and the closing line.
pub(crate) fn hold_text(hold: u64, stats: HoldStats) -> String {
    if hold == 0 && stats.held == 0 {
        return "retire hold off (BOGDY_RETIRE_HOLD)".to_owned();
    }
    format!(
        "retire hold {hold} submissions (BOGDY_RETIRE_HOLD): held {}, let go when due {}, by age {}, by count or \
         bytes {}, under memory pressure {}, most waiting {} ({} MB estimated), waiting now {} ({} MB)",
        stats.held,
        stats.due,
        stats.aged,
        stats.forced,
        stats.pressed,
        stats.most,
        stats.most_bytes >> 20,
        stats.waiting,
        stats.bytes >> 20,
    )
}

/// Dispatches the night barrier followed (`BOGDY_AMD_NIGHT_BARRIER`,
/// `crate::draw`), since the start.
static NIGHT_BARRIERS: AtomicU64 = AtomicU64::new(0);

/// Counts one application of the night barrier (AMD only by its switch).
pub(crate) fn night_barrier() {
    NIGHT_BARRIERS.fetch_add(1, Relaxed);
}

/// Whether the rings are written: 0 not known yet (the host is not made), 1
/// no, 2 yes.
static RINGS: AtomicU8 = AtomicU8::new(0);

/// Whether the rings are written, and the hold may be on: on an AMD card
/// only. On another card this is one load and a compare, and it is all of
/// this module that runs when an object is retired or a list is sent.
#[inline]
pub(crate) fn rings_on() -> bool {
    match RINGS.load(Relaxed) {
        2 => true,
        1 => false,
        _ => rings_look(),
    }
}

#[cold]
fn rings_look() -> bool {
    let Some(amd) = crate::host::made_is_amd() else {
        return false;
    };
    // (A test may have turned them on already: never back off.)
    let _ = RINGS.compare_exchange(0, if amd { 2 } else { 1 }, Relaxed, Relaxed);
    RINGS.load(Relaxed) == 2
}

/// The lists kept ([`list_sent`]) and the pipelines kept of each: its last.
const LISTS: usize = 256;
const PAIRS: usize = 6;

/// One list sent.
struct ListSent {
    submission: u64,
    at: u64,
    queue: usize,
    list: usize,
    /// The pipelines it bound, and the names of the last of them: held by
    /// reference (the list's own, `HostList::used_pipeline`).
    count: usize,
    names: [Option<Arc<str>>; PAIRS],
}

/// The last [`LISTS`] lists sent, and how many were noted.
struct ListRing {
    next: u64,
    slots: Vec<ListSent>,
}

/// Written by the submitting thread alone (under the submission lock), read
/// at a removal: neither waits for the other ([`list_sent`] tries the lock).
static LIST_RING: Mutex<ListRing> = Mutex::new(ListRing {
    next: 0,
    slots: Vec::new(),
});

/// Notes list `list` of submission `submission` on host queue `queue` with
/// the pipelines it bound, `names` (the last [`PAIRS`] are kept, by
/// reference), for the report of a removal. Called by the submitting thread
/// where [`rings_on`]. No name is read: per list, the clock once (before the
/// lock), one uncontended lock, and a reference count raised and one lowered
/// for each name kept. No allocation past the ring's own, made once.
pub(crate) fn list_sent(submission: u64, queue: usize, list: usize, names: &[Arc<str>]) {
    let at = crate::host::now_us();
    let kept = &names[names.len().saturating_sub(PAIRS)..];
    let sent = ListSent {
        submission,
        at,
        queue,
        list,
        count: names.len(),
        names: std::array::from_fn(|i| kept.get(i).cloned()),
    };
    let replaced = {
        let Ok(mut ring) = LIST_RING.try_lock() else {
            return;
        };
        if ring.slots.is_empty() {
            ring.slots.reserve_exact(LISTS);
        }
        let slot = (ring.next % LISTS as u64) as usize;
        ring.next += 1;
        match ring.slots.get_mut(slot) {
            Some(old) => Some(std::mem::replace(old, sent)),
            None => {
                ring.slots.push(sent);
                None
            }
        }
    };
    // (The names it replaced go outside the lock.)
    drop(replaced);
}

/// The objects kept ([`note_retired`]).
const RETIRES: usize = 1024;
/// An object's slot: when, its type's name ([`pack_name`]), the submissions
/// started and finished then, and `how | thread << 8`.
const RETIRE_WORDS: usize = 5;
static RETIRE_RING: [AtomicU64; RETIRES * RETIRE_WORDS] =
    [const { AtomicU64::new(0) }; RETIRES * RETIRE_WORDS];
static RETIRE_NEXT: AtomicU64 = AtomicU64::new(0);

/// How `retire` took an object: let go at once (no submission ran), kept
/// for the submissions running, or held ([`HoldQueue`]).
pub(crate) const AT_ONCE: u64 = 1;
pub(crate) const AFTER_RUNNING: u64 = 2;
pub(crate) const HELD: u64 = 3;

/// A static name in one word, so that one store writes it whole: its
/// address in the low 48 bits and its length above; 0 where either does not
/// fit.
fn pack_name(name: &'static str) -> u64 {
    let (at, len) = (name.as_ptr().expose_provenance() as u64, name.len() as u64);
    if at >> 48 != 0 || len >> 16 != 0 {
        0
    } else {
        at | (len << 48)
    }
}

/// The name [`pack_name`] packed.
fn unpack_name(word: u64) -> &'static str {
    if word == 0 {
        return "?";
    }
    let (at, len) = ((word & ((1 << 48) - 1)) as usize, (word >> 48) as usize);
    // SAFETY: `word` is a whole word written by `pack_name` from a `&'static str` (one atomic
    // store: never half of one name and half of another), so the address and the length are
    // those of a string that lives for the whole run.
    unsafe {
        std::str::from_utf8_unchecked(std::slice::from_raw_parts(
            std::ptr::with_exposed_provenance::<u8>(at),
            len,
        ))
    }
}

/// Notes an object of type `what` retired at `now` (`crate::host::now_us`,
/// read once by the caller, outside any lock) with `started` submissions
/// started and `finished` finished, taken `how` ([`AT_ONCE`],
/// [`AFTER_RUNNING`], [`HELD`]). From any thread, where [`rings_on`] (the
/// caller's check: nothing of this runs on a card that is not AMD's). A slot
/// of its own by a count, five relaxed stores.
pub(crate) fn note_retired(what: &'static str, started: u64, finished: u64, how: u64, now: u64) {
    let slot = (RETIRE_NEXT.fetch_add(1, Relaxed) as usize % RETIRES) * RETIRE_WORDS;
    let ring = &RETIRE_RING[slot..slot + RETIRE_WORDS];
    ring[0].store(now + 1, Relaxed);
    ring[1].store(pack_name(what), Relaxed);
    ring[2].store(started, Relaxed);
    ring[3].store(finished, Relaxed);
    ring[4].store(how | (u64::from(crate::host::thread_id()) << 8), Relaxed);
}

/// V2.8 diagnostics: the dynamic descriptor slot ranges given back
/// (`crate::descriptor::host::HostHeap::release`), for the hang report: a
/// page fault at a junk address soon after slots went back while
/// submissions ran names this as the likely cause (hypothesis H1b).
const SLOT_FREES: usize = 256;
/// A free's slot: when (+1), `first | n << 32`, the submissions started
/// and finished then, and whether it was held (`BOGDY_SLOT_HOLD_INFLIGHT`).
const SLOT_FREE_WORDS: usize = 5;
static SLOT_FREE_RING: [AtomicU64; SLOT_FREES * SLOT_FREE_WORDS] =
    [const { AtomicU64::new(0) }; SLOT_FREES * SLOT_FREE_WORDS];
static SLOT_FREE_NEXT: AtomicU64 = AtomicU64::new(0);

/// Notes `n` descriptor slots from `first` given back (or `held`) with
/// `started` and `finished` submissions. From any thread; nothing where
/// [`rings_on`] is false. Five relaxed stores and the clock.
pub(crate) fn note_slots_freed(first: u32, n: u32, started: u64, finished: u64, held: bool) {
    if !rings_on() {
        return;
    }
    let now = crate::host::now_us();
    let slot = (SLOT_FREE_NEXT.fetch_add(1, Relaxed) as usize % SLOT_FREES) * SLOT_FREE_WORDS;
    let ring = &SLOT_FREE_RING[slot..slot + SLOT_FREE_WORDS];
    ring[0].store(now + 1, Relaxed);
    ring[1].store(u64::from(first) | u64::from(n) << 32, Relaxed);
    ring[2].store(started, Relaxed);
    ring[3].store(finished, Relaxed);
    ring[4].store(u64::from(held), Relaxed);
}

/// The slot frees said one by one at a removal (the newest).
const SLOT_FREES_SAID: usize = 32;

/// The slot frees of [`removal_text`]: how many while submissions ran, and the newest.
fn slot_frees_text(text: &mut String, ms: &impl Fn(u64) -> f64) {
    let next = SLOT_FREE_NEXT.load(Relaxed);
    let entries: Vec<[u64; SLOT_FREE_WORDS]> = ring_order(next, SLOT_FREES)
        .map(|slot| std::array::from_fn(|i| SLOT_FREE_RING[slot * SLOT_FREE_WORDS + i].load(Relaxed)))
        .filter(|e| e[0] != 0)
        .collect();
    let running = entries.iter().filter(|e| e[3] < e[2] && e[4] == 0).count();
    let held = entries.iter().filter(|e| e[4] != 0).count();
    let _ = write!(
        text,
        "\n  descriptor slots: the last {} of {next} ranges given back, {running} of them at once while submissions \
         ran, {held} held for them (BOGDY_SLOT_HOLD_INFLIGHT); newest last:",
        entries.len()
    );
    let said = entries.len().min(SLOT_FREES_SAID);
    for e in &entries[entries.len() - said..] {
        let _ = write!(
            text,
            "\n  {:.1} ms before: slots {}+{}, submissions started {} finished {}{}",
            ms(e[0] - 1),
            e[1] & 0xffff_ffff,
            e[1] >> 32,
            e[2],
            e[3],
            if e[4] != 0 { ", held" } else { "" }
        );
    }
}

/// V2.8 diagnostics: further counts for the hang report from other modules,
/// each `name value`.
fn extra_counts() -> [(&'static str, u64); 7] {
    let [busy, late] = crate::heapfeed::writers_busy();
    let [stalls, stall_ms] = crate::residency::stalls();
    let [held, forced] = crate::descriptor::slothold::counts();
    [
        ("copies that found a writer still writing", busy),
        ("writers found still writing after the wait (should be 0)", late),
        ("paging stalls", stalls),
        ("paging stall ms", stall_ms),
        ("full-line waits without the submission lock", crate::host::line_waits_unlocked()),
        ("descriptor ranges held for running submissions", held),
        ("held ranges given back early (ring short)", forced),
    ]
}

/// The slots of a ring of `len` whose count stands at `next`, oldest first.
fn ring_order(next: u64, len: usize) -> impl Iterator<Item = usize> {
    let filled = next.min(len as u64) as usize;
    let first = if next > len as u64 {
        (next % len as u64) as usize
    } else {
        0
    };
    (0..filled).map(move |i| (first + i) % len)
}

/// The retirements said one by one at a removal (the newest), and the lists.
const RETIRES_SAID: usize = 96;
const LISTS_SAID: usize = 96;

/// What the layer remembers at a device removal, with no DRED: how long the
/// run lasted, the night barrier's count, the hold's figures (`hold`, the
/// submissions it holds for and its queue's counts), and on an AMD card the
/// last lists submitted that bound a pipeline with their last pipelines, and
/// the last objects retired, by type and then the newest one by one.
pub(crate) fn removal_text(hold: u64, stats: HoldStats) -> String {
    let now = crate::host::now_us();
    let ms = |at: u64| now.saturating_sub(at) as f64 / 1000.0;
    let mut text = format!(
        "hang ring: {:.1} s into the run, frame {}; card memory's peak use {} MB; night barrier followed {} dispatches \
         (BOGDY_AMD_NIGHT_BARRIER); {}",
        now as f64 / 1e6,
        crate::frame::current(),
        crate::cardmem::used_peak() >> 20,
        NIGHT_BARRIERS.load(Relaxed),
        hold_text(hold, stats),
    );
    for (name, value) in extra_counts() {
        let _ = write!(text, "; {name} {value}");
    }
    if !rings_on() {
        text.push_str("; the rings of lists and retirements are kept on AMD cards only");
        return text;
    }
    lists_text(&mut text, &ms);
    retires_text(&mut text, &ms);
    slot_frees_text(&mut text, &ms);
    text
}

/// The lists of [`removal_text`].
fn lists_text(text: &mut String, ms: &impl Fn(u64) -> f64) {
    let ring = match LIST_RING.try_lock() {
        Ok(ring) => ring,
        Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => {
            text.push_str("\n  the ring of lists submitted was being written: not said");
            return;
        }
    };
    let slots: Vec<usize> = ring_order(ring.next, LISTS).collect();
    let said = slots.len().min(LISTS_SAID);
    let _ = write!(
        text,
        "\n  the last {said} of {} lists submitted that bound a pipeline, newest last, each with its last {PAIRS} \
         pipelines at most:",
        ring.next
    );
    for &slot in &slots[slots.len() - said..] {
        let Some(sent) = ring.slots.get(slot) else {
            continue;
        };
        let _ = write!(
            text,
            "\n  {:.1} ms before: submission {} (queue {}), list {}: {} pipelines",
            ms(sent.at),
            sent.submission,
            sent.queue,
            sent.list,
            sent.count
        );
        for name in sent.names.iter().flatten() {
            let _ = write!(text, " {}", name.chars().take(96).collect::<String>());
        }
    }
}

/// The retirements of [`removal_text`].
fn retires_text(text: &mut String, ms: &impl Fn(u64) -> f64) {
    let next = RETIRE_NEXT.load(Relaxed);
    let entries: Vec<[u64; RETIRE_WORDS]> = ring_order(next, RETIRES)
        .map(|slot| std::array::from_fn(|i| RETIRE_RING[slot * RETIRE_WORDS + i].load(Relaxed)))
        .filter(|e| e[0] != 0)
        .collect();
    // By type: how many, of them at once, after running submissions and held, and the newest.
    let mut types: Vec<(&'static str, [u64; 4], u64)> = Vec::new();
    for e in &entries {
        let name = unpack_name(e[1]);
        let at = match types.iter().position(|t| std::ptr::eq(t.0, name)) {
            Some(at) => at,
            None => {
                types.push((name, [0; 4], 0));
                types.len() - 1
            }
        };
        types[at].1[0] += 1;
        types[at].1[(e[4] & 0xff).clamp(1, 3) as usize] += 1;
        types[at].2 = types[at].2.max(e[0]);
    }
    types.sort_by(|a, b| b.1[0].cmp(&a.1[0]));
    let oldest = entries.first().map_or(0.0, |e| ms(e[0] - 1));
    let _ = write!(
        text,
        "\n  the last {} of {next} host objects retired, over {oldest:.1} ms, by type (at once / after the running \
         submissions / held):",
        entries.len()
    );
    for (name, counts, newest) in &types {
        let _ = write!(
            text,
            "\n  {name} x{} ({} / {} / {}), the newest {:.1} ms before",
            counts[0],
            counts[1],
            counts[2],
            counts[3],
            ms(newest - 1)
        );
    }
    let said = entries.len().min(RETIRES_SAID);
    let _ = write!(text, "\n  the newest {said} of them, newest last:");
    for e in &entries[entries.len() - said..] {
        let how = match e[4] & 0xff {
            AT_ONCE => "at once",
            AFTER_RUNNING => "after the running submissions",
            _ => "held",
        };
        let _ = write!(
            text,
            "\n  {:.1} ms before, thread {}: {} {how}; submissions started {} finished {}",
            ms(e[0] - 1),
            e[4] >> 8,
            unpack_name(e[1]),
            e[2],
            e[3]
        );
    }
}

/// Tests write the rings whatever the card.
#[cfg(test)]
pub(crate) fn rings_for_test() {
    RINGS.store(2, Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn taken(queue: &mut HoldQueue<Arc<u32>>, finished: u64, now: u64) -> Vec<u32> {
        let mut out = Vec::new();
        queue.take(finished, now, false, &mut out);
        out.into_iter().map(|o| *o).collect()
    }

    #[test]
    fn should_hold_only_when_asked_and_only_on_an_amd_card() {
        assert_eq!(hold_for(None, true), 0);
        for on in ["1", "on", "ON", "true", "yes", " 1 "] {
            assert_eq!(hold_for(Some(on), true), HOLD_DEFAULT, "{on:?}");
        }
        for off in ["0", "off", "false", "no", "", "what", "-3"] {
            assert_eq!(hold_for(Some(off), true), 0, "{off:?}");
        }
        assert_eq!(hold_for(Some("2"), true), 2);
        assert_eq!(hold_for(Some("64"), true), 64);
        assert_eq!(hold_for(Some("256"), true), 256);
        assert_eq!(hold_for(Some("100000"), true), HOLD_MOST_SUBMISSIONS);
        for any in [None, Some("1"), Some("on"), Some("64"), Some("0")] {
            assert_eq!(hold_for(any, false), 0, "{any:?}");
        }
    }

    #[test]
    fn should_not_hold_and_not_make_the_host_while_the_card_is_not_known() {
        // (As `crate::host`'s own test of its crash context: only while no other test of this
        // run has made the hardware host.)
        if !crate::host::hardware_host_attempted() {
            assert_eq!(hold(), 0);
            assert!(!rings_look());
            assert!(
                !crate::host::hardware_host_attempted(),
                "asking for the hold made the host"
            );
        }
    }

    /// `BOGDY_SUBMIT_EARLY`: parts of a call started after the object was let go do not count
    /// towards its hold; those started before do not lengthen it.
    #[test]
    fn should_hold_for_as_many_calls_of_the_title_when_they_go_in_parts() {
        thread_local! {
            static PARTS: Cell<u64> = const { Cell::new(0) };
        }
        let mut queue = HoldQueue::with_parts(|| PARTS.get());
        PARTS.set(40);
        queue.push(100, 16, 0, 0, Arc::new(7));
        // Sixteen calls of four submissions each: 64 submissions, 48 of them parts.
        for call in 1..=16u64 {
            PARTS.set(40 + 3 * call);
            assert!(taken(&mut queue, 100 + 4 * call - 1, 1).is_empty(), "let go inside call {call}");
            if call < 16 {
                assert!(taken(&mut queue, 100 + 4 * call, 1).is_empty(), "let go after call {call}");
            }
        }
        assert_eq!(taken(&mut queue, 164, 1), [7]);
    }

    /// The list fence's router queues later than the submission that let the object go: parts
    /// started in between are waited for besides, as if it had been queued at once.
    #[test]
    fn should_wait_for_the_parts_started_before_the_router_queues_what_was_let_go() {
        thread_local! {
            static PARTS: Cell<u64> = const { Cell::new(0) };
        }
        let held = Hold { queue: Mutex::new(HoldQueue::with_parts(|| PARTS.get())), ..Hold::new() };
        // Let go at submission 100 with 40 parts started; two more start before the router runs.
        PARTS.set(42);
        assert!(held.push_all(100, 40, 0, vec![(16, 0, 7)]));
        let taken = |finished| {
            let mut out = Vec::new();
            held.drain(finished, 1, |due| out = due);
            out
        };
        assert!(taken(117).is_empty(), "let go two calls too soon");
        assert_eq!(taken(118), [7]);
    }

    #[test]
    fn should_keep_an_object_let_go_with_nothing_running_until_the_submissions_held_for_have_finished()
     {
        // Retired with 5 started and 5 finished: V2.6 dropped it at once. A list closed before
        // that goes in submission 6 or later.
        let mut queue = HoldQueue::new();
        let object = Arc::new(7);
        let alive = Arc::downgrade(&object);
        queue.push(5, HOLD_DEFAULT, 0, 0, object);
        assert!(taken(&mut queue, 5, 1).is_empty());
        for finished in 6..5 + HOLD_DEFAULT {
            assert!(
                taken(&mut queue, finished, 1).is_empty(),
                "let go with submission {finished} finished"
            );
            assert_eq!(alive.strong_count(), 1);
        }
        assert_eq!(taken(&mut queue, 5 + HOLD_DEFAULT, 1), [7]);
        assert_eq!(alive.strong_count(), 0);
        assert!(queue.is_empty());
        assert_eq!(
            queue.stats(),
            HoldStats {
                held: 1,
                due: 1,
                most: 1,
                ..HoldStats::default()
            }
        );
    }

    #[test]
    fn should_let_go_in_the_order_retired_and_only_what_is_due() {
        let mut queue = HoldQueue::new();
        queue.push(3, 2, 0, 0, Arc::new(1));
        queue.push(3, 2, 0, 0, Arc::new(2));
        queue.push(4, 2, 0, 0, Arc::new(3));
        queue.push(9, 2, 0, 0, Arc::new(4));
        assert!(taken(&mut queue, 4, 1).is_empty());
        assert_eq!(taken(&mut queue, 5, 1), [1, 2]);
        assert_eq!(taken(&mut queue, 6, 1), [3]);
        assert!(taken(&mut queue, 10, 1).is_empty());
        assert_eq!(taken(&mut queue, 11, 1), [4]);
    }

    #[test]
    fn should_never_let_go_before_the_submissions_running_at_the_retirement_have_finished() {
        // Retired with 8 started and 6 finished: V2.6 kept it until 8 finished. Neither age, the
        // count of entries, their bytes nor memory pressure lets it go before that.
        let mut queue = HoldQueue::new();
        for n in 0..=HOLD_MOST as u32 + 3 {
            queue.push(8, HOLD_DEFAULT, 0, HOLD_MOST_BYTES, Arc::new(n));
        }
        let late = 10 * HOLD_MOST_US;
        let mut out = Vec::new();
        queue.take(6, late, true, &mut out);
        queue.take(7, late, true, &mut out);
        assert!(out.is_empty());
        assert_eq!(queue.stats().waiting, HOLD_MOST as u64 + 4);
        // With 8 finished the age lets all of them go, oldest first.
        let out = taken(&mut queue, 8, late);
        assert_eq!(out.len(), HOLD_MOST + 4);
        assert!(out.windows(2).all(|w| w[0] < w[1]));
        assert_eq!(queue.stats().aged, HOLD_MOST as u64 + 4);
        assert_eq!(queue.stats().bytes, 0);
    }

    #[test]
    fn should_let_the_oldest_go_past_the_most_entries_and_past_the_most_age() {
        let mut queue = HoldQueue::new();
        for n in 0..HOLD_MOST as u32 + 10 {
            queue.push(2, HOLD_DEFAULT, 0, 0, Arc::new(n));
        }
        // Not due (2 + 16 > 2) and young: only the entries past the most go, the oldest.
        let out = taken(&mut queue, 2, 1);
        assert_eq!(out, (0..10).collect::<Vec<u32>>());
        assert_eq!(queue.stats().forced, 10);
        assert_eq!(queue.stats().waiting, HOLD_MOST as u64);
        assert_eq!(queue.stats().most, HOLD_MOST as u64 + 10);
        // Submissions stopped: past the most age the rest goes too.
        assert!(taken(&mut queue, 2, HOLD_MOST_US - 1).is_empty());
        assert_eq!(taken(&mut queue, 2, HOLD_MOST_US).len(), HOLD_MOST);
    }

    #[test]
    fn should_let_the_oldest_go_past_the_most_bytes_and_all_that_may_go_under_memory_pressure() {
        let mut queue = HoldQueue::new();
        let quarter = HOLD_MOST_BYTES / 4;
        for n in 0..6 {
            queue.push(2, HOLD_DEFAULT, 0, quarter, Arc::new(n));
        }
        assert_eq!(queue.stats().bytes, 6 * quarter);
        // Six quarters held: the two oldest go, and what is left is not past the most.
        assert_eq!(taken(&mut queue, 2, 1), [0, 1]);
        assert_eq!(queue.stats().forced, 2);
        assert_eq!(queue.stats().bytes, HOLD_MOST_BYTES);
        assert_eq!(queue.stats().most_bytes, 6 * quarter);
        // Under pressure the rest goes, but for one retired while submission 3 runs.
        queue.push(3, HOLD_DEFAULT, 0, 1, Arc::new(9));
        let mut out = Vec::new();
        queue.take(2, 1, true, &mut out);
        assert_eq!(out.iter().map(|o| **o).collect::<Vec<_>>(), [2, 3, 4, 5]);
        assert_eq!(queue.stats().pressed, 4);
        assert_eq!(queue.stats().waiting, 1);
        assert_eq!(queue.stats().bytes, 1);
    }

    #[test]
    fn should_make_an_entry_behind_a_later_stamped_one_wait_for_it_and_never_go_early() {
        // Two threads read `started` as 5 and 6 and push in the other order.
        let mut queue = HoldQueue::new();
        queue.push(6, 2, 0, 0, Arc::new(6));
        queue.push(5, 2, 0, 0, Arc::new(5));
        assert!(taken(&mut queue, 7, 1).is_empty());
        assert_eq!(taken(&mut queue, 8, 1), [6, 5]);
    }

    /// An object that counts its drop and, like a host object whose drop retires another,
    /// retires `inner` into the hold it came from and asks for a burial from inside its drop.
    struct Nested {
        hold: &'static Hold<Nested>,
        dropped: &'static AtomicU64,
        inner: Option<Box<Nested>>,
    }

    impl Drop for Nested {
        fn drop(&mut self) {
            self.dropped.fetch_add(1, Relaxed);
            if let Some(inner) = self.inner.take() {
                // Due at once (`hold` 0): only the guard keeps the burial below from taking it.
                self.hold.push(1, 0, 0, 0, *inner);
                self.hold.drain(u64::MAX, 0, drop);
            }
        }
    }

    /// A hold and a count of drops of this test's own (nothing shared with another test).
    fn nested() -> (&'static Hold<Nested>, &'static AtomicU64) {
        (
            Box::leak(Box::new(Hold::new())),
            Box::leak(Box::new(AtomicU64::new(0))),
        )
    }

    #[test]
    fn should_only_queue_when_retiring_and_drop_where_it_is_buried() {
        let (hold, dropped) = nested();
        let object = || Nested {
            hold,
            dropped,
            inner: None,
        };
        assert!(!hold.any());
        assert!(!hold.pressed());
        // The first push asks for a look (nothing was looking); the next ones do not.
        assert!(hold.push(4, 2, 0, 0, object()));
        assert!(!hold.push(4, 2, 0, 0, object()));
        assert!(hold.any());
        // Retiring drops nothing, due or not, pressed or not.
        assert!(hold.pressed());
        assert!(!hold.push(4, 0, 0, 0, object()));
        assert_eq!(dropped.load(Relaxed), 0);
        // Not before the submissions started then have finished, even pressed.
        hold.drain(3, 0, drop);
        assert_eq!(dropped.load(Relaxed), 0);
        assert!(hold.pressed());
        hold.drain(4, 0, drop);
        assert_eq!(dropped.load(Relaxed), 3);
        assert!(!hold.any());
        let stats = hold.stats();
        assert_eq!(
            (stats.held, stats.pressed, stats.due, stats.waiting),
            (3, 2, 1, 0)
        );
    }

    #[test]
    fn should_ask_for_a_look_when_a_push_takes_the_queue_past_its_bytes() {
        let (hold, dropped) = nested();
        let object = || Nested {
            hold,
            dropped,
            inner: None,
        };
        assert!(hold.push(4, 2, 0, HOLD_MOST_BYTES, object()));
        assert!(hold.push(4, 2, 0, 1, object()));
        // The look lets the oldest go on V2.6's condition, and only it.
        hold.drain(4, 0, drop);
        assert_eq!(dropped.load(Relaxed), 1);
        assert!(!hold.push(4, 2, 0, 1, object()));
    }

    #[test]
    fn should_not_bury_from_inside_a_drop_of_what_it_buried() {
        let (hold, dropped) = nested();
        let inner = Box::new(Nested {
            hold,
            dropped,
            inner: None,
        });
        hold.push(
            1,
            0,
            0,
            0,
            Nested {
                hold,
                dropped,
                inner: Some(inner),
            },
        );
        // The outer object's drop retires the inner one and asks for a burial: it must neither
        // deadlock on the queue's lock nor drop the inner one from inside the outer drop.
        hold.drain(1, 0, drop);
        assert_eq!(dropped.load(Relaxed), 1);
        assert!(hold.any());
        // The guard is gone with the burial: the next one takes the inner object.
        hold.drain(1, 0, drop);
        assert_eq!(dropped.load(Relaxed), 2);
        assert!(!hold.any());
    }

    #[test]
    fn should_drop_on_the_burying_thread_what_other_threads_retired() {
        let (hold, dropped) = nested();
        let retiring: Vec<_> = (0..4)
            .map(|_| {
                std::thread::spawn(move || {
                    for _ in 0..100 {
                        hold.push(
                            1,
                            0,
                            0,
                            0,
                            Nested {
                                hold,
                                dropped,
                                inner: None,
                            },
                        );
                    }
                })
            })
            .collect();
        for thread in retiring {
            thread.join().unwrap();
        }
        assert_eq!(dropped.load(Relaxed), 0);
        hold.drain(1, 0, drop);
        assert_eq!(dropped.load(Relaxed), 400);
    }

    #[test]
    fn should_tell_a_submissions_own_window_from_the_burial_inside_it() {
        assert!(!in_own_submission());
        {
            let _own = own_submission();
            assert!(in_own_submission());
            {
                let _outside = outside_submission();
                assert!(!in_own_submission());
            }
            assert!(in_own_submission());
        }
        assert!(!in_own_submission());
        // Another thread is in no window of this one's.
        let _own = own_submission();
        assert!(!std::thread::spawn(in_own_submission).join().unwrap());
        let first = draining();
        assert!(first.is_some());
        assert!(draining().is_none());
        assert!(std::thread::spawn(|| draining().is_some()).join().unwrap());
        drop(first);
        assert!(draining().is_some());
    }

    #[test]
    fn should_say_the_lists_sent_and_the_objects_retired_at_a_removal() {
        rings_for_test();
        let names: Vec<Arc<str>> = vec![
            Arc::from("[vertex 81749e9de9a48b7b, pixel a09dcf112c9345a7]"),
            Arc::from("[compute ce684a9201818f3f]"),
        ];
        list_sent(41, 0, 3, &names);
        // The ring holds the names: they outlive the list's own.
        drop(names);
        let now = crate::host::now_us();
        note_retired("a test's object", 41, 40, AFTER_RUNNING, now);
        note_retired("a test's object", 41, 41, HELD, now);
        night_barrier();
        let stats = HoldStats {
            held: 9,
            due: 8,
            waiting: 1,
            most: 4,
            bytes: 3 << 20,
            ..HoldStats::default()
        };
        let text = removal_text(HOLD_DEFAULT, stats);
        assert!(
            text.contains(
                "retire hold 16 submissions (BOGDY_RETIRE_HOLD): held 9, let go when due 8"
            ),
            "{text}"
        );
        assert!(text.contains("waiting now 1 (3 MB)"), "{text}");
        assert!(
            text.contains("submission 41 (queue 0), list 3: 2 pipelines"),
            "{text}"
        );
        assert!(
            text.contains(
                "[vertex 81749e9de9a48b7b, pixel a09dcf112c9345a7] [compute ce684a9201818f3f]"
            ),
            "{text}"
        );
        assert!(
            text.contains("a test's object held; submissions started 41 finished 41"),
            "{text}"
        );
        assert!(text.contains("a test's object x"), "{text}");
        assert!(
            !text.contains("night barrier followed 0 dispatches"),
            "{text}"
        );
        assert!(
            removal_text(0, HoldStats::default()).contains("retire hold off (BOGDY_RETIRE_HOLD)")
        );
    }

    #[test]
    fn should_keep_only_the_newest_lists_and_objects_in_their_order() {
        assert_eq!(ring_order(0, 4).count(), 0);
        assert_eq!(ring_order(3, 4).collect::<Vec<_>>(), [0, 1, 2]);
        assert_eq!(ring_order(4, 4).collect::<Vec<_>>(), [0, 1, 2, 3]);
        assert_eq!(ring_order(6, 4).collect::<Vec<_>>(), [2, 3, 0, 1]);
        assert_eq!(unpack_name(pack_name("ID3D12Resource")), "ID3D12Resource");
        assert_eq!(unpack_name(0), "?");
    }
}
