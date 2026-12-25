//! `BOGDY_CARD_TIMES`: why the graphics queue had nothing to run before a
//! submission came ("a submission not yet sent", [`crate::cardzones`]).
//!
//! A submission of the title passes these moments, noted on the thread that
//! does each ([`Marks`]): the title calls `ExecuteCommandLists`; its lists
//! are all recorded (`crate::list::thin` waits for the translators); they
//! are taken from the title's and queued; `bogdy-submit-ahead` begins with
//! them; they are sent. The stretch the card stood still before the send is
//! laid over those moments ([`split`]): what the frame waited for then.
//! What lies before the title's call is the title's own time, but where it
//! stood inside its present, and of that in AMD's frame generation (needs
//! `BOGDY_FRAME_BREAKDOWN` too: [`fg_waited`]).
//!
//! Log only; nothing is noted without the switch.

use std::cell::Cell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

/// The moments of a submission, in [`now`]'s nanoseconds (0: not noted).
#[derive(Clone, Copy)]
pub(crate) struct Marks {
    from: From,
    called: u64,
    ready: u64,
    queued: u64,
    begun: u64,
    sent: u64,
    /// The title's last present before the call, and in it the last wait for
    /// frame generation: begin and end.
    present: [u64; 2],
    generation: [u64; 2],
}

/// Who sends.
#[derive(Clone, Copy, PartialEq, Eq)]
enum From {
    /// The layer: the present's copy, a list of its own.
    Layer,
    /// A submission of the title's, sent as it came.
    Title,
    /// One a title queue held at a wait.
    Held,
}

impl Marks {
    pub(crate) const NONE: Marks = Marks {
        from: From::Layer,
        called: 0,
        ready: 0,
        queued: 0,
        begun: 0,
        sent: 0,
        present: [0; 2],
        generation: [0; 2],
    };
}

impl Default for Marks {
    fn default() -> Self {
        Self::NONE
    }
}

const RECORDING: usize = 0;
const TAKING: usize = 1;
const LINE: usize = 2;
const PREPARING: usize = 3;
const PRESENT: usize = 4;
const GENERATION: usize = 5;
const TITLE: usize = 6;
const HELD: usize = 7;
const LAYER: usize = 8;
const CAUSES: usize = 9;
const NAMES: [&str; CAUSES] = [
    "its lists not all translated (ExecuteCommandLists waits for the list translators)",
    "its lists being taken from the title's",
    "behind earlier calls on bogdy-submit-ahead",
    "being prepared",
    "not called yet, the title's thread inside its present",
    "not called yet, the title's thread inside its present, waiting for frame generation",
    "not called yet by the title",
    "held by a title queue at a wait",
    "the layer's own (the present's copy)",
];

/// Nanoseconds since the first look at the clock here, never 0.
fn now() -> u64 {
    static FIRST: OnceLock<Instant> = OnceLock::new();
    FIRST.get_or_init(Instant::now).elapsed().as_nanos() as u64 + 1
}

static PRESENT_AT: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
static GENERATION_AT: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

thread_local! {
    /// The submission this thread is handling.
    static AT: Cell<Marks> = const { Cell::new(Marks::NONE) };
}

fn on() -> bool {
    crate::cardzones::times()
}

/// The title's present, until dropped.
pub(crate) struct Presenting(bool);

pub(crate) fn presenting() -> Presenting {
    let on = on();
    if on {
        PRESENT_AT[1].store(0, Relaxed);
        PRESENT_AT[0].store(now(), Relaxed);
    }
    Presenting(on)
}

impl Drop for Presenting {
    fn drop(&mut self) {
        if self.0 {
            PRESENT_AT[1].store(now(), Relaxed);
        }
    }
}

/// The present stood `us` microseconds for AMD's frame generation, until now.
pub(crate) fn fg_waited(us: u64) {
    if on() {
        let end = now();
        GENERATION_AT[0].store(end.saturating_sub(us * 1_000).max(1), Relaxed);
        GENERATION_AT[1].store(end, Relaxed);
    }
}

/// The title called `ExecuteCommandLists` on this thread.
pub(crate) fn called() {
    if on() {
        let at = now();
        // (Another thread may be inside a present: it lasts until now.)
        let span = |s: &[AtomicU64; 2]| match [s[0].load(Relaxed), s[1].load(Relaxed)] {
            [0, _] => [0; 2],
            [a, 0] => [a, at],
            both => both,
        };
        AT.set(Marks {
            from: From::Title,
            called: at,
            present: span(&PRESENT_AT),
            generation: span(&GENERATION_AT),
            ..Marks::NONE
        });
    }
}

/// The lists about to be sent (all of the call's, or its first ones) are recorded.
pub(crate) fn ready() {
    if on() {
        AT.set(Marks { ready: now(), ..AT.get() });
    }
}

/// They are taken from the title's and about to be queued: what goes with them.
pub(crate) fn queued() -> Marks {
    if on() { Marks { queued: now(), ..AT.get() } } else { Marks::NONE }
}

/// This thread begins with the submission `marks` came with.
pub(crate) fn begin(marks: Marks) {
    if on() {
        AT.set(Marks { begun: now(), ..marks });
    }
}

/// From here this thread sends what the title's queues held.
pub(crate) fn held() {
    if on() {
        AT.set(Marks { from: From::Held, ..Marks::NONE });
    }
}

/// This thread's submission is over: what it sends next is the layer's.
pub(crate) fn over() {
    if on() {
        AT.set(Marks::NONE);
    }
}

/// The submission this thread sends now, for [`crate::cardzones`].
pub(crate) fn sent() -> Marks {
    if on() { Marks { sent: now(), ..AT.get() } } else { Marks::NONE }
}

/// How much of `[a, b]` lies in `[from, to]`.
fn meets([a, b]: [u64; 2], [from, to]: [u64; 2]) -> u64 {
    b.min(to).saturating_sub(a.max(from))
}

/// The `gap` nanoseconds before a send by what was waited for, which add up to it.
fn split(gap: u64, m: &Marks) -> [u64; CAUSES] {
    let mut out = [0; CAUSES];
    match m.from {
        From::Layer => out[LAYER] = gap,
        From::Held => out[HELD] = gap,
        From::Title => {
            let from = m.sent.saturating_sub(gap);
            let whole = [from, m.sent];
            for (cause, step) in [
                (RECORDING, [m.called, m.ready]),
                (TAKING, [m.ready, m.queued]),
                (LINE, [m.queued, m.begun]),
                (PREPARING, [m.begun, m.sent]),
            ] {
                out[cause] = meets(whole, step);
            }
            let before = [from, m.called.min(m.sent)];
            let present = [before[0].max(m.present[0]), before[1].min(m.present[1])];
            let inside = present[1].saturating_sub(present[0]);
            out[GENERATION] = meets(present, m.generation);
            out[PRESENT] = inside - out[GENERATION];
            // (Also what lies before the clock's first look.)
            out[TITLE] = gap - out.iter().sum::<u64>();
        }
    }
    out
}

/// Behind the card's time by what ran: the stretches before submissions sent
/// late (`(ticks, how it was sent)`, the queue's clock at `hz`), by cause.
pub(crate) fn report(queue: usize, gaps: &[(u64, Marks)], hz: u64, frames: f64) {
    if gaps.is_empty() || hz == 0 {
        return;
    }
    let mut sums = [(0u64, 0u64, 0u64); CAUSES];
    for (ticks, marks) in gaps {
        let gap = (u128::from(*ticks) * 1_000_000_000 / u128::from(hz)) as u64;
        for (sum, ns) in sums.iter_mut().zip(split(gap, marks)) {
            if ns > 0 {
                *sum = (sum.0 + ns, sum.1 + 1, sum.2.max(ns));
            }
        }
    }
    let mut by: Vec<_> = sums.iter().zip(NAMES).filter(|((ns, ..), _)| *ns > 0).collect();
    by.sort_by_key(|((ns, ..), _)| std::cmp::Reverse(*ns));
    let by: Vec<String> = by
        .iter()
        .map(|((ns, n, most), name)| {
            format!("{name} {:.3} ({:.1}, {:.3})", *ns as f64 / 1e6 / frames, *n as f64 / frames, *most as f64 / 1e6)
        })
        .collect();
    tracing::info!(
        "why the card had nothing to run (BOGDY_CARD_TIMES), {} queue, per frame over {frames:.0} frames: the time before \
         a submission was sent, by where that submission was meanwhile, as ms a frame (stretches a frame, the longest in ms): {}",
        ["graphics", "compute"][queue],
        by.join("; ")
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    const SENT: Marks = Marks {
        from: From::Title,
        called: 1_000,
        ready: 1_400,
        queued: 1_450,
        begun: 1_500,
        sent: 1_800,
        present: [600, 900],
        generation: [700, 850],
    };

    #[test]
    fn should_lay_the_whole_gap_over_the_submission_moments() {
        // From 500: 100 of the title's, 300 in its present (150 of them for
        // frame generation), 100 of the title's, then the submission's own.
        let by = split(1_300, &SENT);
        assert_eq!(by, [400, 50, 50, 300, 150, 150, 200, 0, 0]);
        assert_eq!(by.iter().sum::<u64>(), 1_300);
    }

    #[test]
    fn should_count_only_what_lies_in_the_gap() {
        assert_eq!(split(100, &SENT), [0, 0, 0, 100, 0, 0, 0, 0, 0]);
        assert_eq!(split(500, &SENT), [100, 50, 50, 300, 0, 0, 0, 0, 0]);
        // More than the clock has seen: the title's.
        assert_eq!(split(3_000, &SENT).iter().sum::<u64>(), 3_000);
    }

    #[test]
    fn should_name_a_send_that_is_no_title_call() {
        assert_eq!(split(70, &Marks::NONE)[LAYER], 70);
        assert_eq!(split(70, &Marks { from: From::Held, ..SENT })[HELD], 70);
    }
}
