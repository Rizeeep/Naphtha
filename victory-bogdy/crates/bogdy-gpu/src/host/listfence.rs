//! V2.8 (#269, #268, #273, #266, #224, #242): what [`super::retire`] lets go
//! waits for the title lists that were open when it was let go.
//!
//! `retire` fenced an object against the submissions *started* at that
//! moment: dropped at once with none running, or after the running ones. A
//! title list opened (or closed) before that moment and not yet submitted is
//! in none of them, and it may name the object (a buffer of
//! `crate::heaps`, a ray tracing structure, a list's indirect arguments).
//! The object went, its piece of a heap went back and, with every piece of
//! the heap free, the heap was released (V2.7 made that release far more
//! frequent: the card heap made ahead, `BOGDY_CARD_HEAP_AHEAD`, is an empty
//! spare, so any other heap that empties goes at once). The list was then
//! submitted and the card read memory that was gone: the DRED of #269 names a
//! page fault in a `Card` heap released 134.8 ms before, in a submission that
//! started after the release. The removal report already counted those drops
//! ("objects let go at once while a title list closed after the last
//! submission started may have been unsubmitted").
//!
//! The ledger: each title list, when it is opened for recording, takes a
//! number (an epoch, in order). Its number is given back when the list is
//! submitted, discarded (reset, given back or dropped without a
//! submission). An object retired while numbers are out waits here, under
//! the next number to be handed out; at the start of each submission (once
//! that submission's lists have given their numbers back) what waits under a
//! number no list still out is older than goes to the usual retired queue,
//! fenced by that submission: every list that was open when it was retired
//! has been submitted by then, in that submission or an earlier one.
//!
//! A list counts for as long as it is out, however long that is: it is
//! never dropped for its age. (Until V2.8's second round a list out for
//! more than 512 submissions, counted from its opening, was dropped: what
//! waited for it went at once and later retirements skipped the ledger while
//! it was still open, so a list the title split over a few host submissions
//! and kept open for one or two seconds could meet #269 again.) A list
//! still out after [`LONG_OPEN_SUBMISSIONS`] with something waiting for it
//! is only said ([`Ledger::long_open`]): what waits for it grows, and the
//! log and the removal report say so, rather than memory a list may still
//! name being let go early.
//!
//! V2.8's fifth round: the run of 19-12 had one list out from the start
//! (number 5) and never back: a written-down recording (`crate::list`'s
//! `thin`) let go of without a submission left its list of ours in the pool
//! with its number out, and everything retired from then on waited for it
//! (the card's memory 9.6 -> 15.5 GB in 90 s). That list now gives its
//! number back when it goes to the pool (`discard_unsubmitted` there). As the
//! last resort, a list still out after [`GIVE_UP_SUBMISSIONS`] with
//! something waiting and the card's memory under pressure is given up
//! ([`give_up`], its trade-off there).
//!
//! V2.8's third round, the cost: the lists out are kept apart from what
//! waits. [`Lists`] holds the numbers out in [`SHARDS`] shards, each under a
//! lock of its own that the opening thread picks ([`this_opener`]), with the
//! count out and the next number in atomics: a title list's opening or
//! closing (about 660 of each per frame) takes one shard's lock, never one
//! lock for the whole process. [`Waiting`] holds what waits, under a lock its
//! owner keeps (`super::ListFence`). The ledger's semantics are the same:
//! - a number is taken under its shard's lock, so whoever reads the next
//!   number past it (a retirement, under the waiting lock) and later scans
//!   the shards (a submission, under that same lock) finds it there;
//! - the count out is lowered only after a number left its shard, and a
//!   submission closes its lists only after it counted itself started, so a
//!   retirement that reads the count at 0 also reads that submission started.
//!
//! [`Ledger`] is the two together for one thread, as the tests drive them.
//!
//! Pure bookkeeping, generic over what waits, so that it is testable without
//! a device.

use std::collections::{BTreeMap, VecDeque};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

/// The submissions after which a list still out, with something waiting for
/// it, is said in the log (once per run) and counted for the removal report:
/// about two seconds of play. Diagnostics only: it lets nothing go.
pub(super) const LONG_OPEN_SUBMISSIONS: u64 = 512;

/// The bits of a list's token ([`Lists::opened`]) that name its shard.
const SHARD_BITS: u32 = 4;

/// The shards of [`Lists`].
pub(super) const SHARDS: usize = 1 << SHARD_BITS;

/// A thread that opens title lists ([`this_opener`]): the shard it opens
/// them in (one per thread, handed out in turn, so that recording threads
/// rarely meet on one lock) and (V3.0, audit A #1) the count of recordings
/// it has started, its own: more than [`SHARDS`] recording threads share
/// shards, so a shard's count is no thread's.
#[derive(Clone, Copy)]
pub(super) struct Opener {
    shard: usize,
    recordings: &'static AtomicU64,
}

impl Opener {
    /// An opener of its own on `shard`, as another recording thread (tests).
    #[cfg(test)]
    pub(super) fn own(shard: usize) -> Opener {
        Opener { shard: shard & (SHARDS - 1), recordings: Box::leak(Box::new(AtomicU64::new(0))) }
    }
}

/// This thread as an [`Opener`]. Its count lives for the process (8 bytes a
/// recording thread; the title keeps a handful).
pub(super) fn this_opener() -> Opener {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    thread_local! {
        static OPENER: Opener = Opener {
            shard: NEXT.fetch_add(1, Ordering::Relaxed) % SHARDS,
            recordings: Box::leak(Box::new(AtomicU64::new(0))),
        };
    }
    OPENER.with(|o| *o)
}

/// V3.0 (audit A #1): what a list's opening is ([`Lists::opened`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Opening {
    /// A new recording (a title list made open, or reset): its thread moves on.
    Recording,
    /// The next part of the recording its thread is in (a cut at a value
    /// wait or a bottom-of-pipe write): the same recording, not moving on.
    Part,
}

/// One list out in its shard: the submissions started when it was opened,
/// its thread's count of recordings (with its own) and that count's place,
/// and (audit A #1) whether a submission has claimed it ([`Lists::pin`]).
struct Entry {
    at: u64,
    seq: u64,
    recordings: &'static AtomicU64,
    pinned: bool,
}

/// The oldest list out ([`Lists::oldest`]): its number, its token, the
/// submissions started when it was opened, (V3.0) the recordings its own
/// thread has started since, and whether a submission has claimed it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Oldest {
    number: u64,
    token: u64,
    at: u64,
    moved_on: u64,
    pinned: bool,
}

impl Oldest {
    /// Its token ([`Lists::opened`]).
    pub(super) fn token(&self) -> u64 {
        self.token
    }

    /// The submissions started since it was opened, with `started` started.
    pub(super) fn age(&self, started: u64) -> u64 {
        started.saturating_sub(self.at)
    }

    /// V3.0 (audit A #1): the recordings its own thread started since its
    /// own (the parts of its own recording not counted).
    pub(super) fn moved_on(&self) -> u64 {
        self.moved_on
    }
}

/// V2.8's fifth round: the submissions after which the oldest list out, with
/// something waiting for it and the card's memory under pressure at
/// [`GIVE_UP_PRESSURE`] or more, is given up ([`give_up`]): about forty
/// seconds of play. `BOGDY_LIST_FENCE_GIVE_UP` sets it (0: never).
pub(super) const GIVE_UP_SUBMISSIONS: u64 = 4096;

/// V2.8's fifth round: the card memory pressure level
/// (`crate::cardmem::pressure_level`, 0 to 4) from which [`give_up`] may
/// give up a list: the streamed textures already thinned to their third
/// level, the title's memory no longer fitting.
pub(super) const GIVE_UP_PRESSURE: u32 = 3;

/// V2.8's fifth round, the last resort: whether the oldest list out
/// (`oldest`, with `started` submissions started) is to be given up, its
/// token if so. Only if something waits for it (`waiting`), the card's
/// memory is under pressure at [`GIVE_UP_PRESSURE`] or more (`pressure`), and
/// it has been out for more than `after` submissions (0: never).
///
/// The trade-off: a list given up no longer holds back what is retired; if
/// the title did submit it after all, what it names may be gone (#269's page
/// fault). Every list the layer can see will never be submitted already
/// gives its number back (a reset, a drop, a written-down recording let go
/// of), so a list still out after that long, with the card's memory full,
/// is one the title has kept, closed and unsent, for tens of seconds; left
/// alone, everything retired since stays in the card's memory until the
/// game is unplayable. Said in the log each time, counted, and a list given
/// up and then submitted is said too.
pub(super) fn give_up(oldest: Option<Oldest>, started: u64, waiting: bool, pressure: u32, after: u64) -> Option<u64> {
    let oldest = oldest?;
    // Audit A #1: a list a submission has claimed is about to be sent.
    (after != 0 && waiting && !oldest.pinned && pressure >= GIVE_UP_PRESSURE && oldest.age(started) > after)
        .then_some(oldest.token)
}

/// V3.0 (T1), the early path's defaults (`BOGDY_LIST_FENCE_EARLY`): the
/// submissions a list must have been out for (about two seconds of play, the
/// bound at which [`Waiting::long_open`] already says it) and the recordings
/// its own recording thread must have started since.
pub(super) const EARLY_SUBMISSIONS: u64 = LONG_OPEN_SUBMISSIONS;
pub(super) const EARLY_MOVED_ON: u64 = 256;

/// V3.0 (audit A #1): the bytes alarm is off unless
/// `BOGDY_LIST_FENCE_ALARM_MB` sets it: by default the early path needs the
/// card's memory pressed ([`EARLY_PRESSURE`]).
pub(super) const EARLY_ALARM_BYTES: u64 = u64::MAX;

/// V3.0 (T1; audit A #1 raised it from 1 to 3, the last resort's level;
/// fix/v30-fence-batches lowered it to 2): the card memory pressure level
/// from which the early path gives a list up
/// (`BOGDY_LIST_FENCE_EARLY_PRESSURE`, 1 to 4). The run of 20-12 (03-D) sat
/// at level 2 for minutes with 6 million objects waiting and jumped from 2 to
/// 4 between two of the router's looks (every five seconds): at 3 the early
/// path never had its turn and the last resort let 7.2 million go at once.
pub(super) const EARLY_PRESSURE: u32 = 2;

/// fix/v30-fence-batches (`BOGDY_LIST_FENCE_EARLY_STALE`, 0 off): the
/// submissions after which the early path no longer needs the list's own
/// thread to have moved on (a list opened by a thread that records nothing
/// again, as list 16 of 03-D, out for 42949 submissions). About eight
/// seconds of play, half the last resort's bound. Safe as the rest of the
/// early path: a list claimed by a submission is never given up, and a list
/// given up and submitted later is dropped (`BOGDY_LIST_FENCE_LATE_SKIP`).
pub(super) const EARLY_STALE_SUBMISSIONS: u64 = 2048;

/// fix/v30-fence-batches (`BOGDY_LIST_FENCE_RELEASE_BATCH`, 0: all at once
/// as before): the most objects the list fence lets go at one submission's
/// start ([`Waiting::due_at_most`]); the rest stays waiting (always safe:
/// kept longer, never let go early) and goes at the next submissions', a
/// few batches per frame. 03-D let 7.2 million go at once: 820 ms waiting
/// for the card, a 887 ms frame.
pub(super) const RELEASE_BATCH: usize = 4096;

/// V3.1 (T3, `BOGDY_LIST_FENCE_CAP_OBJECTS`, 0 off): the objects waiting
/// from which the early path no longer needs the card memory pressed. #400
/// held 5.8 million objects and #342 6.8 GB at 28 s while the pressure level
/// lagged behind; a cap on the count (not on the MB estimate, whose counter is
/// T1's) lets the abandoned list go long before that. Everything else of the
/// early path still holds: out for its bound, its thread moved on (or stale),
/// never a list claimed by a submission, a late submission dropped; and what
/// is let go leaves in [`RELEASE_BATCH`] batches.
pub(super) const CAP_OBJECTS: u64 = 1_000_000;

/// 3.1 Deluxe (`BOGDY_LIST_FENCE_CAP_MB`, off unless asked for): the least submissions a
/// list must have been out for the bytes cap to give it up, whatever
/// `early.after` says. In every measured run of 23-12 the same few lists,
/// opened in the menu and never sent, held what the world's loading retired
/// (3.8 to 4.9 GB for 20 to 45 s) until [`CAP_OBJECTS`] was reached; they were
/// out for 13,666 submissions and more. With this many a list a loading
/// thread is still at is left alone.
pub(super) const CAP_BYTES_SUBMISSIONS: u64 = EARLY_STALE_SUBMISSIONS;

/// The bytes cap that goes with a card budget of `budget` bytes: a sixteenth
/// of it, from 384 MB to 1 GB (0: not known, 1 GB). In play 180 to 280 MB
/// wait for lists the title does send.
pub(super) fn cap_bytes_for(budget: u64) -> u64 {
    if budget == 0 { 1 << 30 } else { (budget / 16).clamp(384 << 20, 1 << 30) }
}

/// V3.0 (T1): the early path's bounds ([`give_up_early`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Early {
    /// Submissions out (0: the early path is off).
    pub(super) after: u64,
    /// Recordings its own thread started since.
    pub(super) moved_on: u64,
    /// Estimated card memory waiting from which pressure is not needed
    /// (`u64::MAX`: never, the default).
    pub(super) alarm_bytes: u64,
    /// The card memory pressure level needed otherwise.
    pub(super) pressure: u32,
    /// Submissions out past which its thread need not have moved on (0: it
    /// always must, as before).
    pub(super) stale: u64,
    /// V3.1 (T3): objects waiting from which pressure is not needed (0: never).
    pub(super) cap_objects: u64,
    /// 3.1 Deluxe: card memory waiting from which pressure is not needed for
    /// a list out for [`CAP_BYTES_SUBMISSIONS`] whose thread moved on (0: never).
    pub(super) cap_bytes: u64,
}

impl Early {
    pub(super) const DEFAULT: Early = Early {
        after: EARLY_SUBMISSIONS,
        moved_on: EARLY_MOVED_ON,
        alarm_bytes: EARLY_ALARM_BYTES,
        pressure: EARLY_PRESSURE,
        stale: EARLY_STALE_SUBMISSIONS,
        cap_objects: CAP_OBJECTS,
        cap_bytes: 0,
    };
}

/// V3.0 (T1), the early path: whether the oldest list out (`oldest`, with
/// `started` submissions started) is a list the title has abandoned, its
/// token if so, well before the last resort ([`give_up`]) and before the
/// card's memory is full.
///
/// The signal, all of it at once:
/// - something waits for it (`waiting`);
/// - it has been out for more than `early.after` submissions;
/// - the title moved on: the thread that opened it (its own thread, not its
///   shard: audit A #1) has started at least `early.moved_on` recordings
///   since ([`Oldest::moved_on`]; the parts of its own recording, cut at
///   value waits and writes, are not counted);
/// - nothing has claimed it for a submission (audit A #1, [`Lists::pin`]);
/// - and the card's memory is under pressure at `early.pressure` or more
///   (3 by default), or the card memory estimated waiting for it
///   (`waiting_bytes`) has reached `early.alarm_bytes` (off by default), or
///   the objects waiting (`waiting_objects`) have reached `early.cap_objects`
///   (V3.1 T3), or, for a list out for [`CAP_BYTES_SUBMISSIONS`] or more whose
///   own thread moved on, the card memory waiting has reached `early.cap_bytes`.
///
/// The trade-off is [`give_up`]'s, made safe since audit A #1: a list given
/// up that the title submits after all is never sent to the card (the
/// caller drops it from the submission, says it and counts it), so what it
/// names going early costs a missing list, never a page fault.
pub(super) fn give_up_early(
    oldest: Option<Oldest>,
    started: u64,
    waiting: bool,
    waiting_bytes: u64,
    waiting_objects: u64,
    pressure: u32,
    early: Early,
) -> Option<u64> {
    let oldest = oldest?;
    let capped = early.cap_objects != 0 && waiting_objects >= early.cap_objects;
    let age = oldest.age(started);
    let heavy = early.cap_bytes != 0
        && waiting_bytes >= early.cap_bytes
        && age > CAP_BYTES_SUBMISSIONS
        && oldest.moved_on >= early.moved_on;
    let costly = pressure >= early.pressure || waiting_bytes >= early.alarm_bytes || capped || heavy;
    // fix/v30-fence-batches: a list out past `early.stale` is abandoned even
    // if its own thread never recorded again.
    let moved_on = oldest.moved_on >= early.moved_on || (early.stale != 0 && age > early.stale);
    (early.after != 0 && waiting && !oldest.pinned && age > early.after && moved_on && costly)
        .then_some(oldest.token)
}

/// One shard of [`Lists`]: its numbers out.
struct Shard {
    numbers: BTreeMap<u64, Entry>,
}

/// The title lists out: their numbers, in [`SHARDS`] shards. Shared by every
/// thread (`&self`).
pub(super) struct Lists {
    /// The next number to hand out (0 is never handed out: "none").
    next: AtomicU64,
    /// The numbers out, over every shard.
    out: AtomicU64,
    /// Each shard's numbers out. Within a shard the numbers come in order
    /// (each is taken under the shard's lock).
    shards: [Mutex<Shard>; SHARDS],
}

impl Lists {
    pub(super) const fn new() -> Self {
        Lists {
            next: AtomicU64::new(1),
            out: AtomicU64::new(0),
            shards: [const { Mutex::new(Shard { numbers: BTreeMap::new() }) }; SHARDS],
        }
    }

    fn shard(&self, shard: usize) -> std::sync::MutexGuard<'_, Shard> {
        self.shards[shard & (SHARDS - 1)].lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A title list is opened by `opener` ([`this_opener`]), as `opening`,
    /// with `started` submissions started: its token (its number and its
    /// shard; never 0). The number is taken under the shard's lock (see the
    /// module's text).
    pub(super) fn opened(&self, opener: Opener, opening: Opening, started: u64) -> u64 {
        let shard = opener.shard & (SHARDS - 1);
        // Only this thread raises its own count: no other opening between.
        let seq = match opening {
            Opening::Recording => opener.recordings.fetch_add(1, Ordering::AcqRel) + 1,
            Opening::Part => opener.recordings.load(Ordering::Acquire),
        };
        let mut s = self.shard(shard);
        let number = self.next.fetch_add(1, Ordering::AcqRel);
        s.numbers.insert(number, Entry { at: started, seq, recordings: opener.recordings, pinned: false });
        self.out.fetch_add(1, Ordering::AcqRel);
        (number << SHARD_BITS) | shard as u64
    }

    /// V3.0 (audit A #1): a submission claims the list of token `token`
    /// before it goes anywhere (`crate::queue`'s execute): from here no give
    /// up takes it ([`Lists::give_up_close`]), so whatever the list names is
    /// still fenced by it when it is sent. False if the list was given up
    /// meanwhile (its number is no longer out): the caller must not send it.
    /// True for 0 (no number: a list of ours).
    pub(super) fn pin(&self, token: u64) -> bool {
        if token == 0 {
            return true;
        }
        match self.shard(token as usize).numbers.get_mut(&(token >> SHARD_BITS)) {
            Some(entry) => {
                entry.pinned = true;
                true
            }
            None => false,
        }
    }

    /// A give up's [`Lists::closed`] (audit A #1): only if the number is out
    /// and no submission has claimed it ([`Lists::pin`]).
    pub(super) fn give_up_close(&self, token: u64) -> bool {
        if token == 0 {
            return false;
        }
        let removed = {
            let mut s = self.shard(token as usize);
            let number = token >> SHARD_BITS;
            match s.numbers.get(&number) {
                Some(entry) if !entry.pinned => s.numbers.remove(&number).is_some(),
                _ => false,
            }
        };
        if removed {
            self.out.fetch_sub(1, Ordering::AcqRel);
        }
        removed
    }

    /// The list of token `token` was submitted or discarded (0: none). The
    /// count out is lowered after the number left its shard. True if the
    /// number was still out (false for 0, and for a list given up
    /// ([`give_up`]) or closed before).
    pub(super) fn closed(&self, token: u64) -> bool {
        if token == 0 {
            return false;
        }
        let removed = self.shard(token as usize).numbers.remove(&(token >> SHARD_BITS)).is_some();
        if removed {
            self.out.fetch_sub(1, Ordering::AcqRel);
        }
        removed
    }

    /// Lists out. Read without a lock: a list opened by another thread at
    /// the same moment may be missed (it was opened after what is retired
    /// now went, and could not name it).
    pub(super) fn out(&self) -> u64 {
        self.out.load(Ordering::Acquire)
    }

    /// The next number to hand out: what is retired now waits for every list
    /// numbered below it.
    fn next(&self) -> u64 {
        self.next.load(Ordering::Acquire)
    }

    /// The oldest list out, over every shard (each shard's lock in turn).
    pub(super) fn oldest(&self) -> Option<Oldest> {
        let mut oldest: Option<Oldest> = None;
        for shard in 0..SHARDS {
            let first = self.shard(shard).numbers.first_key_value().map(|(&number, entry)| {
                let moved_on = entry.recordings.load(Ordering::Acquire).saturating_sub(entry.seq);
                (number, entry.at, moved_on, entry.pinned)
            });
            if let Some((number, at, moved_on, pinned)) = first
                && oldest.is_none_or(|o| number < o.number)
            {
                oldest = Some(Oldest { number, token: (number << SHARD_BITS) | shard as u64, at, moved_on, pinned });
            }
        }
        oldest
    }

    /// V3.0 (T8, `crate::core3::lifetime`'s quarantine): every list out, its
    /// number, token and age with `started` submissions started (each shard's
    /// lock in turn), and the next number to hand out.
    ///
    /// Audit B/C 2: the next number is read *before* the shards. A number is
    /// taken and put in its shard under that shard's lock, so every list
    /// numbered under the value read is found in the walk (or was closed);
    /// a list opened during the walk has a number at or past it, so the cut
    /// (never past that value less one) stays under it and under everything
    /// retired after it. Read after the walk, a young list opened in a shard
    /// already walked could be missed while its number was under the cut.
    pub(super) fn snapshot(&self, started: u64) -> (Vec<crate::core3::lifetime::Out>, u64) {
        let next = self.next();
        let mut out = Vec::new();
        for shard in 0..SHARDS {
            out.extend(self.shard(shard).numbers.iter().map(|(&number, entry)| crate::core3::lifetime::Out {
                number,
                token: (number << SHARD_BITS) | shard as u64,
                age: started.saturating_sub(entry.at),
            }));
        }
        (out, next)
    }

    /// Every shard's lock, for a test that proves a path takes none.
    #[cfg(test)]
    pub(super) fn lock_all(&self) -> Vec<std::sync::MutexGuard<'_, impl Sized>> {
        (0..SHARDS).map(|shard| self.shard(shard)).collect()
    }
}

/// What waits for the title lists out, oldest first, with its counts. Kept
/// under a lock by its owner.
pub(super) struct Waiting<T> {
    /// What waits, each under the number that was next when it was retired
    /// (non-decreasing from front to back), with its estimated card memory.
    waiting: VecDeque<(u64, u64, usize, T)>,
    /// V3.0 (T1): the estimated card memory of what waits.
    bytes: u64,
    /// V3.1 (T1, `BOGDY_FENCE_BYTES_UNIQUE`): the objects waiting by identity
    /// (a COM pointer, never 0), each with how many references to it wait and
    /// its bytes, counted once in `bytes` however many wait. The same buffer
    /// retired once per list that named it was counted once per reference:
    /// "5.83 M objects waiting (~56.6 M MB)" on a 16 GB card (#400).
    unique: BTreeMap<usize, (u64, u64)>,
    /// Objects that waited here since the start, and lists found out past
    /// [`LONG_OPEN_SUBMISSIONS`] with something waiting.
    held: u64,
    long_open: u64,
    /// The newest list number [`Waiting::long_open`] has counted.
    long_said: u64,
}

impl<T> Waiting<T> {
    pub(super) const fn new() -> Self {
        Waiting { waiting: VecDeque::new(), bytes: 0, unique: BTreeMap::new(), held: 0, long_open: 0, long_said: 0 }
    }

    /// `object` is retired with `lists` out: back if none is (the caller
    /// fences it as before), kept here otherwise, under the next number,
    /// with `bytes` its estimated card memory (V3.0). The next number is
    /// read here, under the owner's lock (see the module's text).
    pub(super) fn hold(&mut self, lists: &Lists, object: T, bytes: u64) -> Option<T> {
        self.hold_keyed(lists, object, bytes, 0)
    }

    /// [`Waiting::hold`], with `key` the object's identity (0: none): the
    /// bytes of an object already waiting under the same key are not counted
    /// again (V3.1, `BOGDY_FENCE_BYTES_UNIQUE`). Only the count changes:
    /// what is kept and when it goes are the same.
    pub(super) fn hold_keyed(&mut self, lists: &Lists, object: T, bytes: u64, key: usize) -> Option<T> {
        if lists.out() == 0 {
            return Some(object);
        }
        self.held += 1;
        if key == 0 {
            self.bytes = self.bytes.saturating_add(bytes);
        } else {
            let entry = self.unique.entry(key).or_insert((0, bytes));
            if entry.0 == 0 {
                self.bytes = self.bytes.saturating_add(entry.1);
            }
            entry.0 += 1;
        }
        self.waiting.push_back((lists.next(), bytes, key, object));
        None
    }

    /// V3.0 (T1): the estimated card memory of what waits.
    pub(super) fn bytes(&self) -> u64 {
        self.bytes
    }

    /// V3.1 (T3): how many objects wait.
    pub(super) fn len(&self) -> usize {
        self.waiting.len()
    }

    /// Whether nothing waits.
    pub(super) fn is_empty(&self) -> bool {
        self.waiting.is_empty()
    }

    /// With `oldest` the oldest list out (read after this lock was taken):
    /// what may now wait for the submission starting alone, oldest first,
    /// into `due`. Only lists given back let anything go: a list's age never
    /// does.
    pub(super) fn due(&mut self, oldest: Option<Oldest>, due: &mut Vec<T>) {
        self.due_at_most(oldest, due, 0);
    }

    /// [`Waiting::due`], at most `batch` objects (0: all), oldest first
    /// (fix/v30-fence-batches): the rest of what is due stays here, still
    /// due, and goes at the next calls. Keeping it longer is always safe.
    pub(super) fn due_at_most(&mut self, oldest: Option<Oldest>, due: &mut Vec<T>, batch: usize) {
        // What was retired with no older list out may go.
        let floor = oldest.map_or(u64::MAX, |o| o.number);
        // V2.8's fourth round: the numbers are non-decreasing from front to
        // back, so the part due is found by a binary search and moved out in
        // one pass into room made once (it runs on the submitting thread,
        // under this lock).
        let mut n = self.waiting.partition_point(|(next, _, _, _)| *next <= floor);
        if batch != 0 {
            n = n.min(batch);
        }
        due.reserve(n);
        let mut gone = 0u64;
        let unique = &mut self.unique;
        due.extend(self.waiting.drain(..n).map(|(_, bytes, key, object)| {
            if key == 0 {
                gone = gone.saturating_add(bytes);
            } else if let Some(entry) = unique.get_mut(&key) {
                entry.0 = entry.0.saturating_sub(1);
                if entry.0 == 0 {
                    gone = gone.saturating_add(entry.1);
                    unique.remove(&key);
                }
            }
            object
        }));
        if self.waiting.is_empty() {
            self.bytes = 0;
            self.unique.clear();
        } else {
            self.bytes = self.bytes.saturating_sub(gone);
        }
    }

    /// V3.0 (T8): runs `f` on everything waiting under a number past `from`
    /// and up to `cut`, oldest first (the quarantine's look, `from` the cut
    /// it evicted before or 0; nothing is taken out).
    pub(super) fn visit_between(&self, from: u64, cut: u64, mut f: impl FnMut(&T)) {
        let start = self.waiting.partition_point(|(next, _, _, _)| *next <= from);
        let end = self.waiting.partition_point(|(next, _, _, _)| *next <= cut);
        self.waiting.range(start..end.max(start)).for_each(|(_, _, _, object)| f(object));
    }

    /// At the start of submission `started`, with `oldest` the oldest list
    /// out: its token and the submissions since it was opened, if it has
    /// been out for more than [`LONG_OPEN_SUBMISSIONS`] while something
    /// waits; each list once. Counts, says nothing, lets nothing go.
    pub(super) fn long_open(&mut self, oldest: Option<Oldest>, started: u64) -> Option<(u64, u64)> {
        if self.waiting.is_empty() {
            return None;
        }
        let oldest = oldest?;
        let age = started.saturating_sub(oldest.at);
        if age <= LONG_OPEN_SUBMISSIONS || oldest.number <= self.long_said {
            return None;
        }
        self.long_said = oldest.number;
        self.long_open += 1;
        Some((oldest.token, age))
    }

    /// Objects waiting, objects held since the start, lists found out for
    /// long ([`Waiting::long_open`]).
    pub(super) fn counts(&self) -> [u64; 3] {
        [self.waiting.len() as u64, self.held, self.long_open]
    }
}

/// The lists out and what waits for them, for one thread: [`Lists`] and
/// [`Waiting`] as their owner drives them.
#[cfg(test)]
pub(super) struct Ledger<T> {
    lists: Lists,
    waiting: Waiting<T>,
}

#[cfg(test)]
impl<T> Ledger<T> {
    pub(super) const fn new() -> Self {
        Ledger { lists: Lists::new(), waiting: Waiting::new() }
    }

    /// A title list is opened, with `started` submissions started: its token.
    pub(super) fn opened(&mut self, started: u64) -> u64 {
        self.lists.opened(this_opener(), Opening::Recording, started)
    }

    /// The list of token `token` was submitted or discarded (0: none).
    pub(super) fn closed(&mut self, token: u64) {
        self.lists.closed(token);
    }

    /// [`give_up`] at the start of submission `started`, with `pressure`:
    /// the list given up, its number taken out of the ledger.
    pub(super) fn give_up(&mut self, started: u64, pressure: u32, after: u64) -> Option<u64> {
        let token = give_up(self.lists.oldest(), started, !self.waiting.is_empty(), pressure, after)?;
        self.lists.give_up_close(token).then_some(token)
    }

    /// [`give_up_early`] at the start of submission `started`, with
    /// `pressure`: the list given up, its number taken out of the ledger.
    pub(super) fn give_up_early(&mut self, started: u64, pressure: u32, early: Early) -> Option<u64> {
        let oldest = self.lists.oldest();
        let token = give_up_early(
            oldest,
            started,
            !self.waiting.is_empty(),
            self.waiting.bytes(),
            self.waiting.len() as u64,
            pressure,
            early,
        )?;
        self.lists.give_up_close(token).then_some(token)
    }

    /// `object` is retired ([`Waiting::hold`]), with no card memory.
    pub(super) fn hold(&mut self, object: T) -> Option<T> {
        self.waiting.hold(&self.lists, object, 0)
    }

    /// `object` is retired ([`Waiting::hold`]) with `bytes` of card memory.
    pub(super) fn hold_sized(&mut self, object: T, bytes: u64) -> Option<T> {
        self.waiting.hold(&self.lists, object, bytes)
    }

    /// The opening of a list by another thread (`opener`), for the tests of
    /// the early path.
    pub(super) fn opened_by(&mut self, opener: Opener, opening: Opening, started: u64) -> u64 {
        self.lists.opened(opener, opening, started)
    }

    /// The estimated card memory waiting.
    pub(super) fn bytes(&self) -> u64 {
        self.waiting.bytes()
    }

    /// At the start of submission `started` (its own lists closed): what may
    /// now wait for that submission alone ([`Waiting::due`]).
    pub(super) fn due(&mut self, _started: u64) -> Vec<T> {
        let mut due = Vec::new();
        self.waiting.due(self.lists.oldest(), &mut due);
        due
    }

    /// [`Waiting::long_open`].
    pub(super) fn long_open(&mut self, started: u64) -> Option<(u64, u64)> {
        let oldest = self.lists.oldest();
        self.waiting.long_open(oldest, started)
    }

    /// Lists out, objects waiting, objects held since the start, lists found
    /// out for long.
    pub(super) fn counts(&self) -> [u64; 4] {
        let [waiting, held, long] = self.waiting.counts();
        [self.lists.out(), waiting, held, long]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_let_go_at_once_when_no_title_list_is_open() {
        let mut ledger = Ledger::new();
        assert_eq!(ledger.hold("buffer"), Some("buffer"));
        let n = ledger.opened(10);
        ledger.closed(n);
        assert_eq!(ledger.hold("buffer"), Some("buffer"));
    }

    /// #269: a list recorded before the heap's last buffer was let go, and
    /// submitted after, must find the buffer (and so its heap) still there.
    #[test]
    fn should_keep_what_an_unsubmitted_list_may_name_until_the_submission_that_carries_it() {
        let mut ledger = Ledger::new();
        let list = ledger.opened(16353);
        // The buffer goes while the list is out (started 16353 = finished 16353).
        assert_eq!(ledger.hold("indirect arguments"), None);
        // A submission of other lists starts: the list is still out.
        assert!(ledger.due(16354).is_empty());
        // The list is submitted in 16355: the buffer now waits for 16355 alone.
        ledger.closed(list);
        assert_eq!(ledger.due(16355), vec!["indirect arguments"]);
        assert_eq!(ledger.counts()[1], 0);
    }

    #[test]
    fn should_not_wait_for_lists_opened_after_the_object_went() {
        let mut ledger = Ledger::new();
        let older = ledger.opened(1);
        assert_eq!(ledger.hold("a"), None);
        let newer = ledger.opened(1);
        assert_eq!(ledger.hold("b"), None);
        ledger.closed(older);
        // `a` was retired before `newer` was opened: only `older` could name it.
        assert_eq!(ledger.due(2), vec!["a"]);
        ledger.closed(newer);
        assert_eq!(ledger.due(3), vec!["b"]);
    }

    #[test]
    fn should_keep_the_order_of_what_waits() {
        let mut ledger = Ledger::new();
        let l = ledger.opened(0);
        for i in 0..5 {
            assert_eq!(ledger.hold(i), None);
        }
        ledger.closed(l);
        assert_eq!(ledger.due(1), vec![0, 1, 2, 3, 4]);
    }

    /// P2 of V2.8's second round: a list kept open far past the old bound of 512 submissions
    /// (counted from its opening) keeps fencing what was retired while it was out, and what is
    /// retired later still waits for it; it is said once, not dropped.
    #[test]
    fn should_keep_waiting_for_a_list_kept_open_however_long() {
        let mut ledger = Ledger::new();
        let long = ledger.opened(100);
        assert_eq!(ledger.long_open(100 + 4 * LONG_OPEN_SUBMISSIONS), None, "nothing waits: not said");
        assert_eq!(ledger.hold("x"), None);
        assert!(ledger.due(101 + LONG_OPEN_SUBMISSIONS).is_empty());
        assert!(ledger.due(100 + 10 * LONG_OPEN_SUBMISSIONS).is_empty());
        // Retired long after the list was opened: still kept.
        assert_eq!(ledger.hold("y"), None);
        assert!(ledger.due(100 + 20 * LONG_OPEN_SUBMISSIONS).is_empty());
        assert_eq!(ledger.long_open(100 + LONG_OPEN_SUBMISSIONS), None, "not past the bound yet");
        assert_eq!(ledger.long_open(101 + LONG_OPEN_SUBMISSIONS), Some((long, LONG_OPEN_SUBMISSIONS + 1)));
        assert_eq!(ledger.long_open(102 + LONG_OPEN_SUBMISSIONS), None, "each list once");
        assert_eq!(ledger.counts(), [1, 2, 2, 1]);
        // Only its submission (or its discard) lets them go.
        ledger.closed(long);
        assert_eq!(ledger.due(100 + 20 * LONG_OPEN_SUBMISSIONS), vec!["x", "y"]);
        assert_eq!(ledger.counts()[..2], [0, 0]);
    }

    /// V2.8's fifth round, the test run of 19-12 (VRAM 9.6 -> 15.5 GB in 90 s): a list opened
    /// early (number 5, token 82) and never submitted, nor reset, nor dropped (a written-down
    /// recording let go of, its list of ours kept in the pool with its number still out) pins
    /// the floor: every later retirement waits for it, whatever other lists open and close, and
    /// nothing is ever due. Once that list is discarded (what the pool now does on taking it
    /// back), everything retired since is due at the next submission.
    #[test]
    fn should_pin_everything_while_a_list_never_submitted_is_out_and_free_it_once_discarded() {
        let mut ledger = Ledger::new();
        for _ in 0..4 {
            let early = ledger.opened(0);
            ledger.closed(early);
        }
        let abandoned = ledger.opened(0);
        let mut retired = 0u64;
        for submission in 1..=1000u64 {
            let list = ledger.opened(submission);
            assert_eq!(ledger.hold(submission), None, "kept for the lists out");
            retired += 1;
            ledger.closed(list);
            assert!(ledger.due(submission).is_empty(), "nothing due while the abandoned list is out");
        }
        assert_eq!(ledger.counts()[..2], [1, retired], "one list out pins all that was retired");
        assert_eq!(ledger.long_open(1000).map(|(token, _)| token), Some(abandoned));
        // The pool gives the abandoned recording's number back.
        ledger.closed(abandoned);
        assert_eq!(ledger.due(1001).len() as u64, retired);
        assert_eq!(ledger.counts()[..2], [0, 0]);
        assert_eq!(ledger.hold(1), Some(1), "no list out: let go as before");
    }

    /// V2.8's fifth round, the last resort: the oldest list out is given up only with
    /// something waiting, the card's memory under pressure and past the bound; then what waited
    /// only for it is due, and a list opened after it is still waited for.
    #[test]
    fn should_give_up_a_list_kept_out_only_under_pressure_past_the_bound_with_something_waiting() {
        const AFTER: u64 = 100;
        let mut ledger = Ledger::new();
        let kept = ledger.opened(10);
        assert_eq!(ledger.give_up(10 + 10 * AFTER, GIVE_UP_PRESSURE, AFTER), None, "nothing waits");
        assert_eq!(ledger.hold("a"), None);
        assert_eq!(ledger.give_up(10 + AFTER, GIVE_UP_PRESSURE, AFTER), None, "not past the bound");
        assert_eq!(ledger.give_up(11 + AFTER, GIVE_UP_PRESSURE - 1, AFTER), None, "no pressure enough");
        assert_eq!(ledger.give_up(10 + 10 * AFTER, 4, 0), None, "0: never");
        let newer = ledger.opened(11 + AFTER);
        assert_eq!(ledger.hold("b"), None);
        assert_eq!(ledger.give_up(11 + AFTER, GIVE_UP_PRESSURE, AFTER), Some(kept));
        assert_eq!(ledger.due(12 + AFTER), vec!["a"], "what waited for the given-up list alone");
        // The list given up, submitted or reset later, gives back nothing more.
        assert!(!ledger.lists.closed(kept));
        assert_eq!(ledger.give_up(12 + AFTER, 4, AFTER), None, "the newer list is young");
        ledger.closed(newer);
        assert_eq!(ledger.due(13 + AFTER), vec!["b"]);
    }

    /// V3.0 (T1), the test run of 19-12 (02-A): the first list of a recording thread opened at
    /// the start and never sent while that thread went on recording and sending thousands; what
    /// waited for it reached 2.77 million objects before the last resort let it go at pressure 4.
    /// The early path gives it up as soon as it is out past its bound, its thread has moved on,
    /// and the bytes waiting reach the alarm, with no pressure at all; what waited for it alone is
    /// due, and a list opened after it is still waited for.
    #[test]
    fn should_give_up_an_abandoned_list_early_once_its_thread_moved_on_and_the_bytes_alarm() {
        const EARLY: Early = Early { after: 100, moved_on: 10, alarm_bytes: 1 << 30, pressure: EARLY_PRESSURE, stale: 0, cap_objects: 0, cap_bytes: 0 };
        let mut ledger = Ledger::new();
        let (a, b) = (Opener::own(0), Opener::own(1));
        let abandoned = ledger.opened_by(a, Opening::Recording, 1);
        assert_eq!(ledger.hold_sized("old texture", 600 << 20), None);
        // Its thread records and sends nine more: not moved on enough yet.
        for s in 2..11 {
            let l = ledger.opened_by(a, Opening::Recording, s);
            ledger.closed(l);
        }
        assert_eq!(ledger.give_up_early(500, 0, Early { alarm_bytes: 1, ..EARLY }), None, "not moved on");
        let l = ledger.opened_by(a, Opening::Recording, 11);
        ledger.closed(l);
        assert_eq!(ledger.give_up_early(101, 0, Early { alarm_bytes: 1, ..EARLY }), None, "not past the bound");
        assert_eq!(ledger.give_up_early(500, 0, EARLY), None, "under the alarm and no pressure");
        assert_eq!(ledger.give_up_early(500, 4, Early { after: 0, ..EARLY }), None, "0: off");
        let newer = ledger.opened_by(b, Opening::Recording, 400);
        assert_eq!(ledger.hold_sized("new texture", 600 << 20), None);
        assert_eq!(ledger.bytes(), 1200 << 20);
        assert_eq!(ledger.give_up_early(500, 0, EARLY), Some(abandoned), "the bytes alarm, no pressure");
        assert_eq!(ledger.due(501), vec!["old texture"]);
        assert_eq!(ledger.bytes(), 600 << 20, "what is still waiting");
        assert!(!ledger.lists.closed(abandoned), "a late submission finds it given up (counted by the caller)");
        assert_eq!(ledger.give_up_early(501, 4, EARLY), None, "the newer list is young, its thread has not moved on");
        ledger.closed(newer);
        assert_eq!(ledger.due(502), vec!["new texture"]);
        assert_eq!(ledger.bytes(), 0);
    }

    /// V3.0 (T1): with the card's memory under pressure the early path needs no bytes alarm,
    /// but still its bound and its thread moved on; a list kept by a thread that records nothing
    /// else (the title's long recording) is never given up early.
    #[test]
    fn should_give_up_early_under_pressure_only_a_list_whose_thread_moved_on() {
        const EARLY: Early = Early { after: 100, moved_on: 4, alarm_bytes: u64::MAX, pressure: EARLY_PRESSURE, stale: 0, cap_objects: 0, cap_bytes: 0 };
        let mut ledger = Ledger::new();
        let (keeper, other) = (Opener::own(3), Opener::own(5));
        let long_recording = ledger.opened_by(keeper, Opening::Recording, 0);
        assert_eq!(ledger.hold_sized("x", 1), None);
        // Other threads send many lists: its own thread opened none.
        for s in 0..50 {
            let l = ledger.opened_by(other, Opening::Recording, s);
            ledger.closed(l);
        }
        assert_eq!(ledger.give_up_early(1000, EARLY_PRESSURE, EARLY), None, "its own thread did not move on");
        for s in 50..54 {
            let l = ledger.opened_by(keeper, Opening::Recording, s);
            ledger.closed(l);
        }
        assert_eq!(ledger.give_up_early(1000, EARLY_PRESSURE - 1, EARLY), None, "no pressure, no alarm");
        assert_eq!(ledger.give_up_early(1000, EARLY_PRESSURE, EARLY), Some(long_recording));
        assert_eq!(ledger.due(1001), vec!["x"]);
    }

    /// Audit A #1: more recording threads than shards share a shard; one thread's recordings
    /// never count as another's moving on, whatever shard they share.
    #[test]
    fn should_count_moving_on_per_thread_not_per_shard() {
        const EARLY: Early = Early { after: 10, moved_on: 4, alarm_bytes: u64::MAX, pressure: 1, stale: 0, cap_objects: 0, cap_bytes: 0 };
        let mut ledger = Ledger::new();
        // Two threads on the same shard (thread 0 and thread 16 of the process).
        let (slow, busy) = (Opener::own(2), Opener::own(2 + SHARDS));
        let kept = ledger.opened_by(slow, Opening::Recording, 0);
        assert_eq!(ledger.hold_sized("x", 1), None);
        for s in 0..500 {
            let l = ledger.opened_by(busy, Opening::Recording, s);
            ledger.closed(l);
        }
        assert_eq!(ledger.lists.oldest().map(|o| o.moved_on()), Some(0), "the shard's other thread moved on, not it");
        assert_eq!(ledger.give_up_early(1000, 4, EARLY), None);
        for s in 0..4 {
            let l = ledger.opened_by(slow, Opening::Recording, 500 + s);
            ledger.closed(l);
        }
        assert_eq!(ledger.give_up_early(1000, 4, EARLY), Some(kept));
    }

    /// Audit A #1: the parts of one recording (cut at value waits and writes, each a host list
    /// with a number of its own) are the same recording: never its thread moving on.
    #[test]
    fn should_not_count_the_parts_of_one_recording_as_moving_on() {
        const EARLY: Early = Early { after: 10, moved_on: 4, alarm_bytes: u64::MAX, pressure: 1, stale: 0, cap_objects: 0, cap_bytes: 0 };
        let mut ledger = Ledger::new();
        let t = Opener::own(7);
        let first = ledger.opened_by(t, Opening::Recording, 0);
        assert_eq!(ledger.hold_sized("x", 1), None);
        let parts: Vec<u64> = (0..300).map(|s| ledger.opened_by(t, Opening::Part, s)).collect();
        assert_eq!(ledger.lists.oldest().map(|o| o.moved_on()), Some(0));
        assert_eq!(ledger.give_up_early(1000, 4, EARLY), None, "one long recording, cut 300 times");
        // Its parts are of a recording it started before any later one.
        let next = ledger.opened_by(t, Opening::Recording, 400);
        assert_eq!(ledger.lists.oldest().map(|o| o.moved_on()), Some(1));
        ledger.closed(first);
        assert_eq!(ledger.lists.oldest().map(|o| o.moved_on()), Some(1), "a part counts from its recording");
        for p in parts {
            ledger.closed(p);
        }
        ledger.closed(next);
    }

    /// fix/v30-fence-batches (audit A #1 had 3): by default the early path needs pressure 2
    /// (no bytes alarm unless set).
    #[test]
    fn should_need_pressure_two_for_the_early_path_by_default() {
        let mut ledger = Ledger::new();
        let t = Opener::own(9);
        let kept = ledger.opened_by(t, Opening::Recording, 0);
        assert_eq!(ledger.hold_sized("x", u64::MAX / 2), None);
        for s in 0..EARLY_MOVED_ON {
            let l = ledger.opened_by(t, Opening::Recording, s);
            ledger.closed(l);
        }
        let past = EARLY_SUBMISSIONS + 1;
        assert_eq!(EARLY_PRESSURE, 2);
        for pressure in 0..2 {
            assert_eq!(ledger.give_up_early(past, pressure, Early::DEFAULT), None, "pressure {pressure}, huge bytes");
        }
        assert_eq!(ledger.give_up_early(past, 2, Early::DEFAULT), Some(kept));
    }

    /// V3.1 (T3) `BOGDY_LIST_FENCE_CAP_OBJECTS`: past the object cap an abandoned list goes
    /// with no pressure (#400: 5.8 M objects at a lagging level); under it, or with the cap off,
    /// pressure is still needed; and a claimed list never goes, cap or not.
    #[test]
    fn should_give_up_an_abandoned_list_without_pressure_past_the_object_cap() {
        let cap = Early { cap_objects: 3, ..Early::DEFAULT };
        let mut ledger = Ledger::new();
        let t = Opener::own(11);
        let kept = ledger.opened_by(t, Opening::Recording, 0);
        for s in 0..EARLY_MOVED_ON {
            let l = ledger.opened_by(t, Opening::Recording, s);
            ledger.closed(l);
        }
        let past = EARLY_SUBMISSIONS + 1;
        assert_eq!(ledger.hold("a"), None);
        assert_eq!(ledger.hold("b"), None);
        assert_eq!(ledger.give_up_early(past, 0, cap), None, "2 objects, cap 3, no pressure");
        assert_eq!(ledger.hold("c"), None);
        assert_eq!(ledger.give_up_early(past, 0, Early { cap_objects: 0, ..cap }), None, "cap off");
        assert_eq!(ledger.give_up_early(EARLY_SUBMISSIONS, 0, cap), None, "not out long enough");
        assert_eq!(ledger.give_up_early(past, 0, cap), Some(kept), "3 objects reach the cap");
        assert_eq!(CAP_OBJECTS, 1_000_000);
    }

    /// 3.1 Deluxe `BOGDY_LIST_FENCE_CAP_MB`: past the bytes cap a list out for long whose thread
    /// moved on goes with no pressure; one out for less, or still at work, or claimed, stays.
    #[test]
    fn should_give_up_an_abandoned_list_without_pressure_past_the_bytes_cap() {
        let cap = Early { cap_objects: 0, cap_bytes: 1 << 20, ..Early::DEFAULT };
        let long = CAP_BYTES_SUBMISSIONS + 1;
        let mut ledger = Ledger::new();
        let t = Opener::own(12);
        let kept = ledger.opened_by(t, Opening::Recording, 0);
        assert_eq!(ledger.hold_sized("a", (1 << 20) - 1), None);
        for s in 0..EARLY_MOVED_ON - 1 {
            let l = ledger.opened_by(t, Opening::Recording, s);
            ledger.closed(l);
        }
        assert_eq!(ledger.hold_sized("b", 1), None);
        assert_eq!(ledger.give_up_early(long, 0, cap), None, "its thread has not moved on, not stale without a cost");
        let l = ledger.opened_by(t, Opening::Recording, EARLY_MOVED_ON);
        ledger.closed(l);
        assert_eq!(ledger.give_up_early(long - 1, 0, cap), None, "not out long enough");
        assert_eq!(ledger.give_up_early(long, 0, Early { cap_bytes: 0, ..cap }), None, "off");
        assert_eq!(ledger.give_up_early(long, 0, Early { cap_bytes: 2 << 20, ..cap }), None, "under the cap");
        assert!(ledger.lists.pin(kept));
        assert_eq!(ledger.give_up_early(long, 0, cap), None, "claimed by a submission");
        assert!(ledger.lists.closed(kept));
        let mut ledger = Ledger::new();
        let kept = ledger.opened_by(t, Opening::Recording, 0);
        for s in 0..EARLY_MOVED_ON {
            let l = ledger.opened_by(t, Opening::Recording, s);
            ledger.closed(l);
        }
        assert_eq!(ledger.hold_sized("a", 1 << 20), None);
        assert_eq!(ledger.give_up_early(long, 0, cap), Some(kept));
        assert_eq!(ledger.due(long + 1), vec!["a"]);
    }

    #[test]
    fn should_size_the_bytes_cap_by_the_cards_budget() {
        assert_eq!(cap_bytes_for(0), 1 << 30);
        assert_eq!(cap_bytes_for(5 << 30), 384 << 20);
        assert_eq!(cap_bytes_for(8 << 30), 512 << 20);
        assert_eq!(cap_bytes_for(24 << 30), 1 << 30);
    }

    /// fix/v30-fence-batches, the run of 20-12 (03-D): list 16 was out for 42949 submissions at
    /// pressure 2 and its own thread never recorded again. Past `stale` the early path gives it
    /// up without its thread moving on; with `stale` 0 (as before) never; and still never while
    /// a submission has claimed it.
    #[test]
    fn should_give_up_a_stale_list_early_even_if_its_thread_never_moved_on() {
        let mut ledger = Ledger::new();
        let (loader, other) = (Opener::own(4), Opener::own(6));
        let stale = ledger.opened_by(loader, Opening::Recording, 0);
        assert_eq!(ledger.hold_sized("x", 1), None);
        for s in 0..50 {
            let l = ledger.opened_by(other, Opening::Recording, s);
            ledger.closed(l);
        }
        let d = Early::DEFAULT;
        assert_eq!(d.stale, EARLY_STALE_SUBMISSIONS);
        assert!(d.stale > d.after && d.stale < GIVE_UP_SUBMISSIONS, "between the early bound and the last resort");
        assert_eq!(ledger.give_up_early(d.stale, 2, d), None, "not past stale, its thread did not move on");
        assert_eq!(ledger.give_up_early(42949, 2, Early { stale: 0, ..d }), None, "0: as before the fix");
        assert_eq!(ledger.give_up_early(42949, 1, d), None, "pressure under the bound");
        assert!(ledger.lists.pin(stale));
        assert_eq!(ledger.give_up_early(42949, 2, d), None, "claimed by a submission");
        // Sent after all: given back; a new stale one is given up.
        assert!(ledger.lists.closed(stale));
        assert_eq!(ledger.due(42950), vec!["x"]);
        let again = ledger.opened_by(loader, Opening::Recording, 43000);
        assert_eq!(ledger.hold_sized("y", 1), None);
        assert_eq!(ledger.give_up_early(43001 + d.stale, 2, d), Some(again));
        assert_eq!(ledger.due(43002 + d.stale), vec!["y"]);
    }

    /// V3.1 (T1, `BOGDY_FENCE_BYTES_UNIQUE`): references to one object waiting count its bytes
    /// once; the bytes go when its last reference goes, not with its first.
    #[test]
    fn should_count_the_bytes_of_one_object_once_however_many_references_wait() {
        let lists = Lists::new();
        let mut waiting = Waiting::new();
        let l = lists.opened(Opener::own(0), Opening::Recording, 0);
        for i in 0..1000u32 {
            assert!(waiting.hold_keyed(&lists, i, 174 << 20, 0xABC0).is_none());
        }
        assert!(waiting.hold_keyed(&lists, 5000, 10 << 20, 0xDEF0).is_none());
        assert!(waiting.hold(&lists, 6000, 1 << 20).is_none(), "no key: counted as before");
        assert_eq!(waiting.bytes(), (174 + 10 + 1) << 20, "not 1000 x 174 MB");
        let young = lists.opened(Opener::own(1), Opening::Recording, 0);
        assert!(waiting.hold_keyed(&lists, 7000, 174 << 20, 0xABC0).is_none());
        assert_eq!(waiting.bytes(), (174 + 10 + 1) << 20);
        lists.closed(l);
        let mut due = Vec::new();
        waiting.due_at_most(lists.oldest(), &mut due, 0);
        assert_eq!(due.len(), 1002);
        assert_eq!(waiting.bytes(), 174 << 20, "a reference of the young list's still waits");
        lists.closed(young);
        due.clear();
        waiting.due_at_most(lists.oldest(), &mut due, 0);
        assert_eq!(waiting.bytes(), 0);
        assert!(waiting.unique.is_empty());
    }

    /// fix/v30-fence-batches: what is due goes at most `batch` at a time, oldest first, the
    /// rest kept (still due) for the next calls; its bytes follow; 0 lets it all go at once.
    #[test]
    fn should_let_go_at_most_a_batch_of_what_is_due_oldest_first() {
        let lists = Lists::new();
        let mut waiting = Waiting::new();
        let l = lists.opened(Opener::own(0), Opening::Recording, 0);
        for i in 0..10u32 {
            assert!(waiting.hold(&lists, i, 10).is_none());
        }
        let young = lists.opened(Opener::own(1), Opening::Recording, 0);
        assert!(waiting.hold(&lists, 99, 10).is_none(), "waits for the young list too");
        lists.closed(l);
        let mut due = Vec::new();
        waiting.due_at_most(lists.oldest(), &mut due, 4);
        assert_eq!(due, vec![0, 1, 2, 3]);
        assert_eq!(waiting.bytes(), 70);
        due.clear();
        waiting.due_at_most(lists.oldest(), &mut due, 4);
        assert_eq!(due, vec![4, 5, 6, 7]);
        due.clear();
        waiting.due_at_most(lists.oldest(), &mut due, 4);
        assert_eq!(due, vec![8, 9], "never what the young list still fences");
        due.clear();
        waiting.due_at_most(lists.oldest(), &mut due, 4);
        assert!(due.is_empty());
        lists.closed(young);
        waiting.due_at_most(lists.oldest(), &mut due, 0);
        assert_eq!(due, vec![99]);
        assert_eq!(waiting.bytes(), 0);
    }

    /// Audit A #1: a list a submission has claimed is never given up, by either path; a list
    /// given up first can no longer be claimed (the submission must drop it).
    #[test]
    fn should_never_give_up_a_claimed_list_and_refuse_to_claim_a_given_up_one() {
        const EARLY: Early = Early { after: 10, moved_on: 1, alarm_bytes: u64::MAX, pressure: 1, stale: 0, cap_objects: 0, cap_bytes: 0 };
        let mut ledger = Ledger::new();
        let t = Opener::own(11);
        let claimed = ledger.opened_by(t, Opening::Recording, 0);
        assert_eq!(ledger.hold("x"), None);
        let l = ledger.opened_by(t, Opening::Recording, 1);
        ledger.closed(l);
        assert!(ledger.lists.pin(claimed));
        assert!(ledger.lists.pin(claimed), "claimed twice (the same list twice in one call)");
        assert_eq!(ledger.give_up_early(1000, 4, EARLY), None, "claimed: not the early path's");
        assert_eq!(ledger.give_up(100_000, 4, 100), None, "claimed: not the last resort's");
        assert!(!ledger.lists.give_up_close(claimed));
        assert!(ledger.due(1001).is_empty(), "still fenced by it");
        // Sent: given back as usual.
        assert!(ledger.lists.closed(claimed));
        assert_eq!(ledger.due(1002), vec!["x"]);
        // Given up first: no claim.
        let abandoned = ledger.opened_by(t, Opening::Recording, 2000);
        assert_eq!(ledger.hold("y"), None);
        let l = ledger.opened_by(t, Opening::Recording, 2001);
        ledger.closed(l);
        assert_eq!(ledger.give_up_early(3000, 4, EARLY), Some(abandoned));
        assert!(!ledger.lists.pin(abandoned), "given up: the submission drops it");
        assert!(ledger.lists.pin(0), "no number (a list of ours): nothing to claim");
    }

    #[test]
    fn should_ignore_the_none_number() {
        let mut ledger: Ledger<u8> = Ledger::new();
        let n = ledger.opened(0);
        ledger.closed(0);
        assert_eq!(ledger.counts()[0], 1);
        ledger.closed(n);
        assert_eq!(ledger.counts()[0], 0);
    }

    /// Round 3: lists opened in different shards; the oldest out is found over all of them,
    /// with its token, and a token closed twice counts once.
    #[test]
    fn should_find_the_oldest_list_out_across_shards() {
        let lists = Lists::new();
        let (three, seven) = (Opener::own(3), Opener::own(7));
        let a = lists.opened(three, Opening::Recording, 10);
        let b = lists.opened(seven, Opening::Recording, 11);
        let c = lists.opened(three, Opening::Recording, 12);
        assert_eq!(lists.out(), 3);
        assert_eq!(lists.oldest().map(|o| (o.token, o.at)), Some((a, 10)));
        lists.closed(a);
        lists.closed(a);
        assert_eq!(lists.out(), 2);
        assert_eq!(lists.oldest().map(|o| (o.token, o.at)), Some((b, 11)));
        lists.closed(b);
        assert_eq!(lists.oldest().map(|o| o.token), Some(c));
        lists.closed(c);
        assert_eq!((lists.out(), lists.oldest()), (0, None));
        assert!([a, b, c].iter().all(|&t| t != 0));
    }

    /// Round 3, across threads: openers in their own shards open and close lists while a
    /// retirer holds objects under the waiting lock and a submitter lets go what is due (the
    /// shards scanned under that lock, as `super::ListFence`). Nothing may be let go while a list
    /// numbered below its mark is out: every list is marked closed before it is given back.
    #[test]
    fn should_never_let_go_while_a_list_numbered_below_is_out_across_threads() {
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
        use std::sync::Arc;
        const LISTS_EACH: usize = 3000;
        const OPENERS: usize = 3;
        let lists = Arc::new(Lists::new());
        let waiting: Arc<Mutex<Waiting<u64>>> = Arc::new(Mutex::new(Waiting::new()));
        // Closed marks by number (numbers start at 1).
        let closed: Arc<Vec<AtomicBool>> = Arc::new((0..=OPENERS * LISTS_EACH + 1).map(|_| AtomicBool::new(false)).collect());
        let done = Arc::new(AtomicBool::new(false));
        let openers: Vec<_> = (0..OPENERS)
            .map(|i| {
                let (lists, closed) = (Arc::clone(&lists), Arc::clone(&closed));
                std::thread::spawn(move || {
                    let opener = Opener::own(i);
                    for _ in 0..LISTS_EACH {
                        let token = lists.opened(opener, Opening::Recording, 0);
                        std::thread::yield_now();
                        closed[(token >> SHARD_BITS) as usize].store(true, SeqCst);
                        lists.closed(token);
                    }
                })
            })
            .collect();
        let retirer = {
            let (lists, waiting, done) = (Arc::clone(&lists), Arc::clone(&waiting), Arc::clone(&done));
            std::thread::spawn(move || {
                while !done.load(SeqCst) {
                    let mut w = waiting.lock().unwrap();
                    // Each object is its own mark, at or below the one `hold` gives it.
                    let mark = lists.next();
                    let _ = w.hold(&lists, mark, 1);
                    drop(w);
                    std::thread::yield_now();
                }
            })
        };
        let submitter = {
            let (lists, waiting, closed, done) = (Arc::clone(&lists), Arc::clone(&waiting), Arc::clone(&closed), Arc::clone(&done));
            std::thread::spawn(move || {
                let (mut early, mut let_go) = (0u64, 0u64);
                // The lowest number not marked closed (marks only ever turn on).
                let mut low = 1usize;
                let mut due = Vec::new();
                while !done.load(SeqCst) {
                    due.clear();
                    let mut w = waiting.lock().unwrap();
                    w.due(lists.oldest(), &mut due);
                    drop(w);
                    while low < closed.len() && closed[low].load(SeqCst) {
                        low += 1;
                    }
                    let_go += due.len() as u64;
                    early += due.iter().filter(|&&mark| (low as u64) < mark).count() as u64;
                    std::thread::yield_now();
                }
                (early, let_go)
            })
        };
        for o in openers {
            o.join().unwrap();
        }
        done.store(true, SeqCst);
        retirer.join().unwrap();
        let (early, let_go) = submitter.join().unwrap();
        assert_eq!(early, 0, "let go while a list numbered below its mark was out (of {let_go} let go)");
        assert_eq!(lists.out(), 0);
    }

    /// V3.0 (T8): a list never submitted, and lists in use after it. The
    /// quarantine's cut, from the ledger's own snapshot, takes only what waits
    /// for the stale list alone: never what a list in use may still name.
    #[test]
    fn should_quarantine_only_what_waits_for_lists_never_submitted() {
        use crate::core3::lifetime::{QUARANTINE_AFTER, plan};
        let lists = Lists::new();
        let mut waiting = Waiting::new();
        let stale = lists.opened(Opener::own(0), Opening::Recording, 0);
        // Retired while only the stale list is out.
        assert!(waiting.hold(&lists, "old heap", 0).is_none());
        // Thousands of submissions later lists come and go; one is out now.
        let busy = lists.opened(Opener::own(1), Opening::Recording, 5_000);
        assert!(waiting.hold(&lists, "heap a busy list may name", 0).is_none());
        let (out, next) = lists.snapshot(5_000 + 3);
        let p = plan(&out, next, !waiting.is_empty(), QUARANTINE_AFTER).expect("a plan");
        assert_eq!(p.stale, vec![stale]);
        let mut seen = Vec::new();
        waiting.visit_between(0, p.cut, |o| seen.push(*o));
        assert_eq!(seen, vec!["old heap"]);
        assert_eq!(waiting.counts()[0], 2, "the look takes nothing out");
        lists.closed(busy);
        lists.closed(stale);
    }

    /// Audit B/C 2: lists are opened in every shard while snapshots are taken, and none
    /// closes. Every list numbered under the snapshot's next number must be in the snapshot:
    /// the next number is read before the shards are walked, so no young list under the cut
    /// can be missed.
    #[test]
    fn should_find_every_list_under_the_snapshots_next_number_while_lists_open() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
        let lists = Arc::new(Lists::new());
        let done = Arc::new(AtomicBool::new(false));
        let openers: Vec<_> = (0..3)
            .map(|i| {
                let (lists, done) = (Arc::clone(&lists), Arc::clone(&done));
                std::thread::spawn(move || {
                    let mut shard = i;
                    let openers: Vec<Opener> = (0..SHARDS).map(Opener::own).collect();
                    while !done.load(SeqCst) {
                        lists.opened(openers[shard], Opening::Recording, 0);
                        shard = (shard + 5) % SHARDS;
                        if lists.out() > 8_000 {
                            break;
                        }
                    }
                })
            })
            .collect();
        let mut missed = 0;
        for _ in 0..300 {
            let (out, next) = lists.snapshot(0);
            let mut numbers: Vec<u64> = out.iter().map(|o| o.number).filter(|&n| n < next).collect();
            numbers.sort_unstable();
            // Numbers start at 1 and none was closed: exactly 1..next.
            if numbers.len() as u64 != next - 1 {
                missed += 1;
            }
        }
        done.store(true, SeqCst);
        for o in openers {
            o.join().unwrap();
        }
        assert_eq!(missed, 0, "a snapshot missed a list numbered under its next number");
    }

    /// Audit B/C 1: the quarantine's later evictions look only past the cut
    /// evicted before, never at what is evicted already.
    #[test]
    fn should_visit_only_what_waits_between_two_cuts() {
        let lists = Lists::new();
        let mut waiting = Waiting::new();
        let _stale = lists.opened(Opener::own(0), Opening::Recording, 0);
        for name in ["a", "b", "c"] {
            assert!(waiting.hold(&lists, name, 0).is_none());
            let l = lists.opened(Opener::own(1), Opening::Recording, 0);
            lists.closed(l);
        }
        // Marks: a under 2, b under 3, c under 4.
        let mut seen = Vec::new();
        waiting.visit_between(2, 4, |o| seen.push(*o));
        assert_eq!(seen, vec!["b", "c"]);
        seen.clear();
        waiting.visit_between(4, 4, |o| seen.push(*o));
        assert!(seen.is_empty());
        waiting.visit_between(9, 3, |o| seen.push(*o));
        assert!(seen.is_empty(), "an empty range");
    }
}
