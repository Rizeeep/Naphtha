//! 3.1 Deluxe, AMD only: a title submission's first lists go to the card
//! while the last ones are still being translated.
//!
//! `BOGDY_SUBMIT_EARLY` (on with submit ahead, `0` off): the title gives some 33
//! lists to one `ExecuteCommandLists`, and `crate::list::thin` waits there
//! until every one is translated, so the card stands still although the
//! first ones could run. With this on, the thread that waits looks, each
//! time a list is done, whether the card has nothing left of what it was
//! sent ([`crate::host::Host::dry`]), and then sends the lists done from the front on as a
//! submission of their own. The order is the title's: always a run of lists
//! from the first not sent yet, on the thread that made the call, through
//! the same line (`crate::submitahead`), before the call returns and so
//! before any signal behind it.
//!
//! Kept whole: calls to another queue than the graphics queue, calls that
//! name a list twice (the second naming runs the first's recording), parts
//! with a wait for a memory value, and parts that write a texture the title
//! reads back without waiting (its copy belongs behind the whole call, as in
//! `crate::host::sendprep`). Nor is anything sent early while the title's
//! queue stands at a wait. At most [`MOST_PARTS`] a call.
//!
//! What waits for a number of submissions (the ages of title lists out, the
//! sweep's lag, the grace of reused ranges, the hold) counts the title's
//! calls and not the parts (`crate::host::title_count`), so that it lasts as
//! long as with every call sent whole. Writes in place into the title's heap
//! and buffer objects (`crate::heapfeed::direct`, `crate::shadow`) likewise
//! take a call for finished with its last part ([`finished_calls`]).
//!
//! The check of itself: each part runs in its place in its call and its fence
//! value is above the part's before ([`Call`]), and no title list given up as
//! abandoned is sent afterwards. If either ever shows, this turns itself off
//! for the run and the log says so ([`alarm`]).
//!
//! What cannot be known before the last lists are translated is whether
//! preparing them reads what the first ones write: then that preparing waits
//! for the card, as between any two submissions of the title's. It is
//! counted ([`blocked`]); where it happens to more than one part in four the
//! switch turns itself off for the run.
//!
//! With `BOGDY_CARD_TIMES` and the switch off, nothing is sent early but
//! counted: how long lists stood done at the front with the card dry.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::Acquire, Ordering::Relaxed, Ordering::Release};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Instant;

use crate::object::This;

/// Parts sent early in one call, at most: each costs a submission's fixed work.
const MOST_PARTS: u32 = 3;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Off,
    Count,
    Send,
}

fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| {
        let asked = !crate::perf_flags::opt_out(bogdy_core::switches::var("BOGDY_SUBMIT_EARLY").as_deref());
        let can = crate::submitahead::on() && crate::vendor::card_vendor() == Some(crate::vendor::AMD);
        let mode = mode_for(asked, can, crate::cardzones::times());
        SENDS.store(mode == Mode::Send, Relaxed);
        if can {
            tracing::info!(
                on = mode == Mode::Send,
                "submit early (BOGDY_SUBMIT_EARLY, 0 = off): the first lists of a submission go to a card with nothing to run \
                 while the others are translated (AMD cards, with submit ahead)"
            );
        }
        mode
    })
}

fn mode_for(asked: bool, can: bool, times: bool) -> Mode {
    match (can, asked, times) {
        (true, true, _) => Mode::Send,
        (true, false, true) => Mode::Count,
        _ => Mode::Off,
    }
}

/// [`Mode::Send`], once known: for who must not be the first to ask.
static SENDS: AtomicBool = AtomicBool::new(false);

/// Turned off for the run ([`too_often`], [`alarm`]).
static GIVEN_UP: AtomicBool = AtomicBool::new(false);

// Since the last line.
const CALLS: usize = 0;
const SENT: usize = 1;
const LISTS: usize = 2;
const LEAD_US: usize = 3;
const COULD: usize = 4;
const COULD_US: usize = 5;
const KEPT_READ: usize = 6;
const KEPT_WAIT: usize = 7;
const BLOCKED: usize = 8;
const N: usize = 9;
static STATS: [AtomicU64; N] = [const { AtomicU64::new(0) }; N];
/// Early parts, and later parts of the same calls that waited, since the start.
static ALL: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

fn add(i: usize, n: u64) {
    STATS[i].fetch_add(n, Relaxed);
}

/// Whether waiting for the card costs more than the early parts can bring.
fn too_often(sent: u64, blocked: u64) -> bool {
    sent >= 64 && blocked * 4 > sent
}

/// Why [`alarm`] turned this off.
pub(crate) const OUT_OF_ORDER: &str = "a part of a call did not run in its place";
pub(crate) const LIST_GIVEN_UP: &str = "the title sent a list that had been given up as abandoned";

/// Something that must never happen with parts sent early was seen: no more
/// of them in this run. Nothing where none are sent.
pub(crate) fn alarm(why: &str) {
    if turn_off(&SENDS, &GIVEN_UP) {
        tracing::error!(
            sent = ALL[0].load(Relaxed),
            "submit early (BOGDY_SUBMIT_EARLY): {why}; off for the rest of this run, every submission goes whole (please report it)"
        );
    }
}

/// Whether `given_up` was set by this call: only while parts are sent.
fn turn_off(sends: &AtomicBool, given_up: &AtomicBool) -> bool {
    sends.load(Relaxed) && !given_up.swap(true, Relaxed)
}

/// A title's call sent in parts: how many have run, and the last one's value
/// of the graphics queue's fence.
#[derive(Default)]
struct Call {
    ran: AtomicU32,
    fence: AtomicU64,
}

impl Call {
    /// A part with `before` ahead of it runs now: whether that is its place.
    fn runs(&self, before: u32) -> bool {
        self.ran.fetch_add(1, Relaxed) == before
    }

    /// Lists of the part were sent with `fence` signalled behind them:
    /// whether that is above what was sent before.
    fn sent(&self, fence: u64) -> bool {
        self.fence.fetch_max(fence, Relaxed) < fence
    }
}

/// A call sent in parts whose submissions have not all finished.
struct Out {
    first: u64,
    /// The newest of its submissions so far.
    last: u64,
    /// Gone once the call is over and its last part has run: no more come,
    /// also where the last lists were dropped.
    call: Weak<Call>,
}

/// The calls sent in parts that are out.
struct CallsOut {
    /// How many (read before the lock).
    n: AtomicUsize,
    calls: Mutex<Vec<Out>>,
}

static CALLS_OUT: CallsOut = CallsOut::new();

impl CallsOut {
    const fn new() -> CallsOut {
        CallsOut { n: AtomicUsize::new(0), calls: Mutex::new(Vec::new()) }
    }

    /// Without the calls that have finished whole with `finished`.
    fn look(&self, finished: u64) -> std::sync::MutexGuard<'_, Vec<Out>> {
        let mut calls = self.calls.lock().unwrap_or_else(|e| e.into_inner());
        calls.retain(|out| out.last > finished || out.call.strong_count() != 0);
        self.n.store(calls.len(), Release);
        calls
    }

    /// Submission `number` of `call` has started, and `finished` have finished.
    fn started(&self, call: &Arc<Call>, number: u64, finished: u64) {
        let mut calls = self.look(finished);
        match calls.iter_mut().find(|out| std::ptr::eq(out.call.as_ptr(), Arc::as_ptr(call))) {
            Some(out) => out.last = number,
            None => calls.push(Out { first: number, last: number, call: Arc::downgrade(call) }),
        }
        self.n.store(calls.len(), Release);
    }

    /// The last submission up to `finished` with no call open at it: the one
    /// before the first part of a call that has not finished whole.
    fn finished(&self, finished: u64) -> u64 {
        if self.n.load(Acquire) == 0 {
            return finished;
        }
        self.look(finished).iter().map(|out| out.first - 1).fold(finished, u64::min)
    }
}

/// Submission `number`, which this thread runs, was counted started and has
/// not gone to the card.
pub(crate) fn started(number: u64) {
    RUNS.with_borrow(|place| {
        if let Some(call) = &place.call {
            CALLS_OUT.started(call, number, crate::host::finished());
        }
    });
}

/// `finished` submissions (read before this call) as if every call had gone
/// whole: see [`crate::host::finished_calls`].
pub(crate) fn finished_calls(finished: u64) -> u64 {
    CALLS_OUT.finished(finished)
}

/// Which part of its call a submission is.
#[derive(Clone, Default)]
pub(crate) struct Place {
    /// `None`: the call is sent whole so far.
    call: Option<Arc<Call>>,
    /// Parts of the call sent before it.
    before: u32,
    /// Sent early: more of its call comes behind it.
    part: bool,
}

thread_local! {
    /// On the title's thread, the place of what it queues next.
    static QUEUES: RefCell<Place> = RefCell::default();
    /// On the thread that sends, the place of the submission it runs.
    static RUNS: RefCell<Place> = RefCell::default();
}

/// The place of the submission this thread is queueing.
pub(crate) fn place() -> Place {
    QUEUES.with_borrow(Place::clone)
}

/// This thread runs the submission of `place`, until [`ran`].
pub(crate) fn running(place: Place) {
    if place.call.as_ref().is_some_and(|call| !call.runs(place.before)) {
        alarm(OUT_OF_ORDER);
    }
    RUNS.set(place);
}

pub(crate) fn ran() {
    RUNS.set(Place::default());
}

/// Whether the submission this thread runs is a part sent early.
pub(crate) fn is_part() -> bool {
    RUNS.with_borrow(|place| place.part)
}

/// The submission this thread runs went to host queue `queue`, `fence`
/// signalled behind it.
pub(crate) fn sent(queue: usize, fence: u64) {
    if queue == crate::queues::GRAPHICS
        && RUNS.with_borrow(|place| place.call.as_ref().is_some_and(|call| !call.sent(fence)))
    {
        alarm(OUT_OF_ORDER);
    }
}

/// Preparing the submission this thread runs waits for the card.
pub(crate) fn blocked() {
    if RUNS.with_borrow(|place| place.before == 0) {
        return;
    }
    add(BLOCKED, 1);
    let (sent, blocked) = (ALL[0].load(Relaxed), ALL[1].fetch_add(1, Relaxed) + 1);
    if too_often(sent, blocked) && !GIVEN_UP.swap(true, Relaxed) {
        tracing::warn!(
            sent,
            blocked,
            "submit early (BOGDY_SUBMIT_EARLY): the lists behind the early ones wait for the card too often; off for this run"
        );
    }
}

/// A call of the title's whose lists are being translated.
pub(crate) struct Early {
    queue: This,
    send: bool,
    /// When the first part went, or (counting) could have gone.
    since: Option<Instant>,
}

/// For the title's call `lists` on `queue`: `None` where it stays whole.
pub(crate) fn begin(queue: This, lists: &[This]) -> Option<Early> {
    let mode = mode();
    if mode == Mode::Off || queue.is_null() || lists.len() < 2 || GIVEN_UP.load(Relaxed) {
        return None;
    }
    if !crate::queue::on_graphics(queue) || !each_once(lists) {
        return None;
    }
    add(CALLS, 1);
    Some(Early { queue, send: mode == Mode::Send, since: None })
}

/// A call on `queue` whose first lists a test sends early, and whether
/// nothing turned that off so far.
#[cfg(test)]
pub(crate) fn begin_in_test(queue: This) -> Early {
    SENDS.store(true, Relaxed);
    Early { queue, send: true, since: None }
}

#[cfg(test)]
pub(crate) fn still_on() -> bool {
    !GIVEN_UP.load(Relaxed)
}

fn each_once(lists: &[This]) -> bool {
    let mut seen = crate::host::FastSet::<This>::default();
    lists.iter().all(|&l| seen.insert(l))
}

impl Early {
    /// Whether the thread that waits should look at the lists in their order.
    pub(crate) fn sends(&self) -> bool {
        self.send
    }

    /// Whether the card would take a part now. Cheap: asked at every wake.
    pub(crate) fn wanted(&self) -> bool {
        (if self.send { QUEUES.with_borrow(|place| place.before < MOST_PARTS) } else { self.since.is_none() })
            && !GIVEN_UP.load(Relaxed)
            && !crate::submitahead::busy()
            && !crate::queue::stands(self.queue)
            && crate::host::host().is_some_and(|h| h.dry(crate::queues::GRAPHICS))
    }

    /// `part`: the lists behind those sent already that are translated, in the
    /// title's order. Whether they were sent.
    pub(crate) fn offer(&mut self, part: &[This]) -> bool {
        if !crate::host::sendprep::has_work(part) {
            return false;
        }
        if part.iter().any(|&l| crate::list::cut_list(l)) {
            add(KEPT_WAIT, 1);
            return false;
        }
        if crate::host::sendprep::reads_back(part) {
            add(KEPT_READ, 1);
            return false;
        }
        self.since.get_or_insert_with(Instant::now);
        if self.send {
            self.send_part(part);
        }
        self.send
    }

    /// Sends `part` as a submission of its own, in its place in the call.
    pub(crate) fn send_part(&self, part: &[This]) {
        QUEUES.with_borrow_mut(|place| {
            place.call.get_or_insert_default();
            place.part = true;
        });
        let sent = crate::queue::send_ready(self.queue, part);
        QUEUES.with_borrow_mut(|place| {
            place.before += u32::from(sent);
            place.part = false;
        });
        if !sent {
            // All dropped (said, and [`alarm`] raised).
            return;
        }
        ALL[0].fetch_add(1, Relaxed);
        add(SENT, 1);
        add(LISTS, part.len() as u64);
    }
}

impl Early {
    /// Every list of the call is translated.
    pub(crate) fn translated(&self) {
        if let Some(since) = self.since {
            let us = since.elapsed().as_micros() as u64;
            if self.send {
                add(LEAD_US, us);
            } else {
                add(COULD, 1);
                add(COULD_US, us);
            }
        }
    }
}

impl Drop for Early {
    /// The call is over (its last lists are queued).
    fn drop(&mut self) {
        QUEUES.set(Place::default());
    }
}

/// Beside submit ahead's line.
pub(crate) fn line(frames: f64) {
    let s: [u64; N] = std::array::from_fn(|i| STATS[i].swap(0, Relaxed));
    if s[CALLS] == 0 || frames <= 0.0 {
        return;
    }
    let per = |n: u64| n as f64 / frames;
    let ms = |us: u64| us as f64 / 1e3 / frames;
    let kept = format!(
        "kept whole at a look: {:.2} for a read-back, {:.2} for a wait for a memory value",
        per(s[KEPT_READ]),
        per(s[KEPT_WAIT])
    );
    if mode() == Mode::Send {
        tracing::info!(
            "submit early (BOGDY_SUBMIT_EARLY), a frame over {frames:.0} frames: of {:.1} calls {:.2} parts ({:.1} lists) sent \
             to a card with nothing to run, {:.3} ms before the last list of their calls was translated; later parts that \
             waited for the card {:.2}; {kept}",
            per(s[CALLS]),
            per(s[SENT]),
            per(s[LISTS]),
            ms(s[LEAD_US]),
            per(s[BLOCKED]),
        );
    } else {
        tracing::info!(
            "submit early (BOGDY_SUBMIT_EARLY off, counted only), a frame over {frames:.0} frames: in {:.2} of {:.1} calls the \
             card had nothing to run while the first lists were translated, {:.3} ms before the last one was; {kept}",
            per(s[COULD]),
            per(s[CALLS]),
            ms(s[COULD_US]),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_send_only_when_asked_and_possible() {
        let asked = |value| !crate::perf_flags::opt_out(value);
        assert!(asked(None) && asked(Some("1")) && !asked(Some("0")) && !asked(Some(" off ")), "on unless turned off");
        assert!(mode_for(false, true, false) == Mode::Off);
        assert!(mode_for(false, true, true) == Mode::Count);
        assert!(mode_for(true, true, false) == Mode::Send);
        assert!(mode_for(true, false, true) == Mode::Off, "another card, or no submit ahead (the safe start)");
    }

    #[test]
    fn should_keep_a_call_whole_that_names_a_list_twice() {
        let [a, b] = [0x10 as This, 0x20 as This];
        assert!(each_once(&[a, b]));
        assert!(!each_once(&[a, b, a]));
    }

    #[test]
    fn should_turn_off_once_and_only_where_parts_are_sent() {
        let [sends, given_up] = [AtomicBool::new(false), AtomicBool::new(false)];
        assert!(!turn_off(&sends, &given_up) && !given_up.load(Relaxed), "nothing sent early: nothing to turn off");
        sends.store(true, Relaxed);
        assert!(turn_off(&sends, &given_up), "off, and said");
        assert!(!turn_off(&sends, &given_up), "said once");
        assert!(given_up.load(Relaxed));
    }

    #[test]
    fn should_see_a_part_that_runs_out_of_its_place() {
        let call = Call::default();
        assert!(call.runs(0) && call.sent(10));
        assert!(call.runs(1) && call.sent(11) && call.sent(12), "a part in two groups");
        assert!(!call.sent(12), "a fence value not above the last");
        assert!(!call.runs(3), "the third part in the fourth's place");
        assert!(!Call::default().runs(1), "the last part ahead of the first");
    }

    #[test]
    fn should_take_a_call_for_finished_only_with_its_last_part() {
        let out = CallsOut::new();
        assert_eq!(out.finished(9), 9, "no call in parts");
        let call = Arc::<Call>::default();
        out.started(&call, 10, 8);
        assert_eq!(out.finished(9), 9);
        assert_eq!(out.finished(10), 9, "its first part has finished, the next is not started");
        out.started(&call, 12, 10);
        // The next call, in parts too, while this one runs.
        let next = Arc::<Call>::default();
        out.started(&next, 13, 10);
        drop(call);
        assert_eq!(out.finished(11), 9, "its last part runs");
        assert_eq!(out.finished(12), 12, "all of it has finished");
        assert_eq!(out.finished(13), 12);
        // Its last lists were dropped: nothing more comes.
        drop(next);
        assert_eq!(out.finished(13), 13);
        assert_eq!(out.n.load(Relaxed), 0);
    }

    /// A stripe of the title's heap first read by a call's first part is not written in place
    /// until the last part has finished, as with the call sent whole.
    #[test]
    fn should_not_write_in_place_what_a_later_part_may_read() {
        let out = CallsOut::new();
        let call = Arc::<Call>::default();
        out.started(&call, 7, 6);
        out.started(&call, 8, 6);
        drop(call);
        let may = |finished| crate::heapfeed::direct_may_write(0, 7, out.finished(finished), 8);
        assert!(!may(6) && !may(7), "a part of the call still runs");
        assert!(may(8));
    }

    #[test]
    fn should_know_a_part_only_while_it_runs() {
        assert!(!is_part());
        running(Place { call: Some(Arc::default()), before: 0, part: true });
        assert!(is_part());
        ran();
        assert!(!is_part());
        running(Place { call: None, before: 0, part: false });
        assert!(!is_part(), "a call sent whole");
        ran();
    }

    #[test]
    fn should_give_up_only_when_one_part_in_four_waits() {
        assert!(!too_often(63, 63));
        assert!(!too_often(64, 16));
        assert!(too_often(64, 17));
    }
}
