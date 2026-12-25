//! The place of what a thread records in the order the title submits it,
//! and what rests on it: the pass over the view heap's buffer views, taken
//! once a frame by the first list *recorded* that needs it
//! (`crate::draw::State::heap_buffers`).
//!
//! The pass brings the memory those views read up to date when the list that
//! took it is *submitted*. The title submits its recording threads' tasks by
//! their number, so a task started ahead of its turn
//! (`SUSPECT_PHASES_LONG_FIRST`, `apps/bogdy` `subrender/longfirst.rs`) that
//! took the pass would leave every list of a lower number that reads such a
//! buffer with the memory of the frame before. So:
//!
//! - who records task `n` of a run of the title's render phases says so
//!   ([`recording`]);
//! - the pass is taken again, into the asking list, when the task that asks
//!   has a lower number than every task that took it in this run
//!   ([`Gate::take`]). Every task that asks then has the pass in a list
//!   submitted no later than its own, whatever the order they were recorded
//!   in;
//! - but not behind a task that took it at its turn: every lower task had
//!   been started by then, as in the title's own order, where one that asks
//!   after a higher one has the pass a list late (the shortcut
//!   `heap_buffers` names).
//!
//! The frame's stamp is published only when the pass's copies are asked in
//! its list ([`Pass::finish`]), as before (bogdy #5504): a list recorded at
//! the same time never goes on without the pass while it is being made.
//!
//! Recording ray-tracing structures also goes by the order of recording: a
//! build reads the layer's map of structures (`crate::rt`) as the builds
//! recorded so far left it. Which tasks build is noted here
//! ([`Recording::noted`]), for the order to keep builders behind builders.
//!
//! Where no thread says what it records (long phases first is off, or the
//! thread is not a recording thread) nothing is taken again: the pass is as
//! it was.
//!
//! Adapted from Mandy `crates/leonida-gpu/src/phaseorder.rs` (fb4f0f469,
//! 8eb89cf36, f34ee7d0a; GPL-3.0), without its whole-copy turn, which this
//! layer's pass does not have (every span is brought up to date at every
//! pass), and with the stamp published at the end of the pass.

use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, TryLockError};

/// Runs of the title's render phases begun.
static RUN: AtomicU64 = AtomicU64::new(0);
/// The pass over the view heap's buffer views.
pub(crate) static PASS: Gate = Gate::new();
/// Passes taken again for a lower task, since [`taken_again`] was asked.
static AGAIN: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy)]
struct Task {
    run: u64,
    number: u16,
    /// It was started ahead of its turn: lower ones wait to be.
    ahead: bool,
    noted: Noted,
}

/// What a task did that rests on the order of recording.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Noted {
    /// It asked for the pass (whether or not it took it).
    pub asked: bool,
    /// It recorded a build or a copy of a ray-tracing structure.
    pub built: bool,
}

thread_local! {
    static TASK: Cell<Option<Task>> = const { Cell::new(None) };
}

/// Task `number` of run `run` (from 1), as [`Gate`] keeps it.
const fn packed(run: u64, number: u16) -> u64 {
    run << 16 | number as u64
}

/// Whether task `number` of run `run` is submitted before `carrier`, a task
/// of the same run that took the pass.
const fn precedes(carrier: u64, run: u64, number: u16) -> bool {
    carrier != 0 && carrier >> 16 == run && number < (carrier & 0xFFFF) as u16
}

/// The carrier to keep when task `number` of run `run` takes the pass.
const fn kept(carrier: u64, run: u64, number: u16) -> u64 {
    if carrier >> 16 == run && carrier != 0 && (carrier & 0xFFFF) as u16 <= number { carrier } else { packed(run, number) }
}

/// The title's render thread begins to run a frame's render phases: the
/// tasks are numbered from 0 again.
pub fn run_started() {
    RUN.fetch_add(1, Ordering::AcqRel);
}

/// A task being recorded by this thread, until it is dropped.
pub struct Recording {
    before: Option<Task>,
}

/// This thread records task `number` of the run under way, started `ahead`
/// of its turn or not.
pub fn recording(number: u32, ahead: bool) -> Recording {
    let run = RUN.load(Ordering::Acquire);
    let task = u16::try_from(number).ok().filter(|_| run != 0).map(|number| Task { run, number, ahead, noted: Noted::default() });
    Recording { before: TASK.replace(task) }
}

impl Recording {
    /// What the task did since it began.
    pub fn noted(&self) -> Noted {
        TASK.get().map_or_else(Noted::default, |t| t.noted)
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        TASK.set(self.before);
    }
}

/// Whether no list took the pass yet for the frame under way.
pub fn pass_due() -> bool {
    !PASS.taken(crate::frame::current())
}

fn note(what: impl FnOnce(&mut Noted)) {
    if let Some(mut task) = TASK.get() {
        what(&mut task.noted);
        TASK.set(Some(task));
    }
}

/// A list of this thread builds or copies a ray-tracing structure.
pub(crate) fn builds() {
    note(|n| n.built = true);
}

/// Who takes the pass: once a frame, and again for a task submitted before
/// every one that took it.
pub(crate) struct Gate {
    /// Held while the pass is made: a later frame's copies do not overtake
    /// an earlier frame's, and no list goes on without a pass being made.
    whole: Mutex<()>,
    /// The last frame it was made for, plus one (0: none yet), published at
    /// [`Pass::finish`].
    frame: AtomicU64,
    /// The lowest task that took it in a run ([`packed`]; 0: none yet).
    carrier: AtomicU64,
}

/// What a list finds when it asks for the pass without waiting ([`Gate::try_take`]).
pub(crate) enum Turn<'a> {
    /// The pass it needs is made, in a list submitted no later than its own.
    Served,
    /// Another list is making one: owed at the asking list's close.
    Busy,
    /// This list makes it.
    Take(Pass<'a>),
}

/// The pass, taken by this thread's list until it is finished or dropped.
pub(crate) struct Pass<'a> {
    gate: &'a Gate,
    stamp: u64,
    _whole: MutexGuard<'a, ()>,
}

impl Gate {
    const fn new() -> Self {
        Self { whole: Mutex::new(()), frame: AtomicU64::new(0), carrier: AtomicU64::new(0) }
    }

    /// Whether a list made the pass for `frame`.
    fn taken(&self, frame: u64) -> bool {
        self.frame.load(Ordering::Acquire) >= frame.saturating_add(1)
    }

    /// Whether the list this thread records has the pass for `frame` in a
    /// list submitted no later: it was made, and not only by tasks behind
    /// the one this thread records.
    fn served(&self, frame: u64) -> bool {
        self.taken(frame) && !TASK.get().is_some_and(|t| precedes(self.carrier.load(Ordering::Acquire), t.run, t.number))
    }

    /// A list of this thread needs the pass for `frame`: `None` if it is
    /// served, else the list is to make it and then [`Pass::finish`] it. A
    /// pass being made by another list is waited for (the wait counted,
    /// `crate::cpuwork`).
    pub(crate) fn take(&self, frame: u64) -> Option<Pass<'_>> {
        note(|n| n.asked = true);
        if self.served(frame) {
            return None;
        }
        let whole = match self.whole.try_lock() {
            Ok(whole) => whole,
            Err(TryLockError::Poisoned(p)) => p.into_inner(),
            Err(TryLockError::WouldBlock) => {
                let waited = std::time::Instant::now();
                let whole = self.whole.lock().unwrap_or_else(|e| e.into_inner());
                crate::cpuwork::note_wait(&crate::cpuwork::HEAP_PASS_WAITS, &crate::cpuwork::HEAP_PASS_WAIT_US, waited);
                whole
            }
        };
        self.locked(frame, whole)
    }

    /// As [`Gate::take`], but a pass another list is making is not waited
    /// for: [`Turn::Busy`], and the asking list owes it at its close, where it
    /// calls [`Gate::take`] (`SUSPECT_HEAP_PASS_DEFER_WAIT`; after VODKA 976bcc1,
    /// NOTICE.md).
    pub(crate) fn try_take(&self, frame: u64) -> Turn<'_> {
        note(|n| n.asked = true);
        if self.served(frame) {
            return Turn::Served;
        }
        let whole = match self.whole.try_lock() {
            Ok(whole) => whole,
            Err(TryLockError::Poisoned(p)) => p.into_inner(),
            Err(TryLockError::WouldBlock) => return Turn::Busy,
        };
        self.locked(frame, whole).map_or(Turn::Served, Turn::Take)
    }

    /// The pass for `frame`, `whole` held: `None` if it is served by now.
    fn locked<'a>(&'a self, frame: u64, whole: MutexGuard<'a, ()>) -> Option<Pass<'a>> {
        if self.served(frame) {
            return None;
        }
        let again = self.taken(frame);
        // The carrier before the stamp: who finds the frame's pass made finds by whom.
        if let Some(t) = TASK.get() {
            // (One at its turn counts as the lowest: no task is to be started that is behind it and submitted before it.)
            let number = if t.ahead { t.number } else { 0 };
            self.carrier.store(kept(self.carrier.load(Ordering::Relaxed), t.run, number), Ordering::Release);
        }
        if again {
            AGAIN.fetch_add(1, Ordering::Relaxed);
        }
        Some(Pass { gate: self, stamp: frame.saturating_add(1), _whole: whole })
    }
}

impl Pass<'_> {
    /// The pass's copies are asked in its list: the frame's pass is made.
    pub(crate) fn finish(self) {
        self.gate.frame.fetch_max(self.stamp, Ordering::AcqRel);
    }
}

/// How often the pass was taken again for a lower task since the last call.
pub fn taken_again() -> u64 {
    AGAIN.swap(0, Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What this thread records: a task of a run of the test's own, started
    /// ahead of its turn.
    fn records(run: u64, number: u16) {
        TASK.set(Some(Task { run, number, ahead: true, noted: Noted::default() }));
    }

    /// Takes the pass for `frame` and makes it; whether this list took it.
    fn made(gate: &Gate, frame: u64) -> bool {
        gate.take(frame).map(Pass::finish).is_some()
    }

    #[test]
    fn behind_a_task_at_its_turn_the_pass_is_not_taken_again() {
        // Tasks that ask, in this order: the number, and whether it was started ahead.
        let takes = |asked: &[(u16, bool)]| {
            let gate = Gate::new();
            let took: Vec<u16> = asked
                .iter()
                .filter(|&&(number, ahead)| {
                    TASK.set(Some(Task { run: 3, number, ahead, noted: Noted::default() }));
                    made(&gate, 10)
                })
                .map(|t| t.0)
                .collect();
            TASK.set(None);
            took
        };
        // All at their turn, however they ask: once, as before.
        assert_eq!(takes(&[(6, false), (4, false), (5, false)]), [6]);
        // One started ahead took it: the first lower one that asks takes it again, and if that one was at its turn no other.
        assert_eq!(takes(&[(40, true), (9, false), (4, false)]), [40, 9]);
        assert_eq!(takes(&[(40, true), (9, true), (4, false), (2, false)]), [40, 9, 4]);
        // One ahead behind one at its turn: served.
        assert_eq!(takes(&[(9, false), (3, true)]), [9]);
    }

    /// The tasks that take the pass when tasks ask in this order in run
    /// `run`, for frame `frame`, each twice (a task has several lists).
    fn carriers(gate: &Gate, run: u64, frame: u64, asked: &[u16]) -> Vec<u16> {
        let mut out = Vec::new();
        for &number in asked {
            records(run, number);
            let before = AGAIN.load(Ordering::Relaxed);
            if made(gate, frame) {
                assert!(out.is_empty() || AGAIN.load(Ordering::Relaxed) > before, "again after the frame's first");
                out.push(number);
            }
            assert!(!made(gate, frame), "a task takes it once");
        }
        TASK.set(None);
        out
    }

    #[test]
    fn in_the_titles_order_the_pass_is_taken_once() {
        let gate = Gate::new();
        assert_eq!(carriers(&gate, 3, 10, &[4, 5, 9, 40]), [4]);
        assert_eq!(carriers(&gate, 4, 11, &[9, 12, 40]), [9], "the carrier of the run before counts for nothing");
    }

    #[test]
    fn a_lower_task_that_asks_later_takes_it_again() {
        assert_eq!(carriers(&Gate::new(), 3, 10, &[40, 4, 9, 2, 3]), [40, 4, 2]);
    }

    #[test]
    fn every_task_that_asks_has_the_pass_no_later_than_itself() {
        // Every order of six tasks.
        fn orders(left: Vec<u16>, so_far: Vec<u16>, each: &mut impl FnMut(&[u16])) {
            if left.is_empty() {
                each(&so_far);
            }
            for i in 0..left.len() {
                let (mut l, mut s) = (left.clone(), so_far.clone());
                s.push(l.remove(i));
                orders(l, s, each);
            }
        }
        let mut seen = 0;
        let gate = Gate::new();
        orders(vec![0, 1, 5, 17, 40, 60], Vec::new(), &mut |asked| {
            seen += 1;
            let took = carriers(&gate, seen, seen, asked);
            for (at, n) in asked.iter().enumerate() {
                // Taken by the time it has asked, by itself or a lower one.
                assert!(took.iter().any(|c| c <= n && asked[..=at].contains(c)), "{asked:?}: {took:?}");
            }
            assert_eq!(*took.last().unwrap(), 0, "the lowest has it");
        });
        assert_eq!(seen, 720);
    }

    #[test]
    fn a_thread_that_says_nothing_never_takes_it_again() {
        let gate = Gate::new();
        records(3, 40);
        assert!(made(&gate, 10));
        TASK.set(None);
        assert!(!made(&gate, 10));
        assert!(TASK.get().is_none());
        assert!(made(&gate, 11), "but the next frame's");
    }

    #[test]
    fn the_frame_counts_as_served_only_once_the_pass_is_made() {
        let gate = Gate::new();
        let pass = gate.take(10).unwrap();
        assert!(!gate.taken(10), "not while its copies are being asked");
        drop(pass);
        // Dropped before its end (a list that unwound): the next list makes it.
        let pass = gate.take(10).expect("made by none yet");
        pass.finish();
        assert!(gate.taken(10) && gate.take(10).is_none());
        // An older frame is served by it, and its stamp would not go back.
        assert!(gate.take(9).is_none());
        Pass { gate: &gate, stamp: 10, _whole: gate.whole.lock().unwrap() }.finish();
        assert!(gate.taken(10));
    }

    #[test]
    fn who_waited_for_the_pass_looks_again() {
        let gate = Gate::new();
        let whole = gate.whole.lock().unwrap();
        std::thread::scope(|s| {
            let waits = s.spawn(|| gate.take(10).is_none());
            std::thread::sleep(std::time::Duration::from_millis(50));
            // Made for the frame while the other waits for the lock.
            gate.frame.fetch_max(11, Ordering::AcqRel);
            drop(whole);
            assert!(waits.join().unwrap());
        });
    }

    #[test]
    fn a_recording_ends_with_its_guard_even_by_a_panic() {
        run_started();
        {
            let outer = recording(12, false);
            assert_eq!(outer.noted(), Noted::default());
            note(|n| n.asked = true);
            assert_eq!(outer.noted(), Noted { asked: true, built: false });
            let unwound = std::panic::catch_unwind(|| {
                let inner = recording(3, true);
                assert_eq!(inner.noted(), Noted::default(), "another task did not ask");
                builds();
                assert_eq!(inner.noted(), Noted { asked: false, built: true });
                panic!("a task that unwinds");
            });
            assert!(unwound.is_err());
            assert_eq!(TASK.get().map(|t| (t.number, t.noted.asked, t.noted.built)), Some((12, true, false)));
        }
        assert!(TASK.get().is_none());
        // A number no batch has is not kept.
        let _odd = recording(70_000, false);
        assert!(TASK.get().is_none());
    }

    // The pass owed instead of waited for (SUSPECT_HEAP_PASS_DEFER_WAIT), after VODKA 976bcc1's tests.

    #[test]
    fn a_pass_being_made_is_owed_not_waited_for() {
        let gate = Gate::new();
        let maker = gate.take(1).expect("the frame's first");
        std::thread::scope(|scope| {
            scope.spawn(|| assert!(matches!(gate.try_take(1), Turn::Busy)));
        });
        assert!(!gate.taken(1));
        maker.finish();
        assert!(matches!(gate.try_take(1), Turn::Served));
    }

    #[test]
    fn the_close_waits_until_the_pass_being_made_is_finished() {
        use std::sync::Barrier;
        let gate = Gate::new();
        let ready = Barrier::new(2);
        std::thread::scope(|scope| {
            let maker = gate.take(7).expect("the frame's first");
            let closer = scope.spawn(|| {
                assert!(matches!(gate.try_take(7), Turn::Busy));
                ready.wait();
                // At the close: the pass made by the other list serves it.
                assert!(gate.take(7).is_none());
                assert!(gate.taken(7));
            });
            ready.wait();
            assert!(!closer.is_finished());
            maker.finish();
        });
    }

    #[test]
    fn the_close_makes_the_pass_a_list_that_unwound_left() {
        let gate = Gate::new();
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _maker = gate.take(5).expect("the frame's first");
            std::thread::scope(|scope| {
                scope.spawn(|| assert!(matches!(gate.try_take(5), Turn::Busy)));
            });
            panic!("the maker unwinds");
        }));
        assert!(unwound.is_err());
        assert!(!gate.taken(5));
        gate.take(5).expect("left to the close").finish();
        assert!(matches!(gate.try_take(5), Turn::Served));
    }

    #[test]
    fn eight_recorders_that_owe_it_make_each_frames_pass_once() {
        use std::sync::atomic::AtomicUsize;
        let gate = Gate::new();
        let made: Vec<_> = (0..5_000).map(|_| AtomicUsize::new(0)).collect();
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    for (frame, count) in made.iter().enumerate() {
                        let frame = frame as u64;
                        let pass = match gate.try_take(frame) {
                            Turn::Busy => gate.take(frame),
                            Turn::Take(pass) => Some(pass),
                            Turn::Served => None,
                        };
                        if let Some(pass) = pass {
                            count.fetch_add(1, Ordering::Relaxed);
                            pass.finish();
                        }
                        assert!(gate.taken(frame));
                    }
                });
            }
        });
        assert!(made.iter().all(|n| n.load(Ordering::Relaxed) == 1));
    }
}