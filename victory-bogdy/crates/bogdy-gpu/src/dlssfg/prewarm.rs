//! `BOGDY_FG_PREWARM` (off): FSR's frame generation
//! context made before the first frame of the world instead of inside it.
//!
//! The first present with the title's inputs makes the context while the
//! title waits (199-291 ms in the first frame of the world, see `make_feature`'s
//! "the context's making took" line). What the runtime needs to make one is
//! only four things, none of them a swap chain: the pictures' size and format
//! (known from the title's first present, in its menus: the window's under
//! AMD's swap chain, the title's picture size with the layer's own FSR
//! generation on an AMD card) and the
//! largest inputs and creation flags (the title's own, the same run after
//! run for one setting of its resolution). So the last run's are kept in a
//! note beside the pipeline cache; the next run, at its first present, makes
//! the context on a thread of its own for them. The first frame with inputs
//! takes it if it was made for exactly what the frame needs ([`Made`] equal);
//! if not it is let go and the frame makes its own, as before. A context made
//! early is configured onto the swap chain by its first generation, as a new
//! one is; nothing generates before.
//!
//! Costs: the context's card memory (about 118 MB) from the menus, and a
//! first run with the switch on makes no context ahead (it has no note yet).

use super::{Feature, Made, make_feature};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Once};
use std::time::{Duration, Instant};

enum State {
    Idle,
    Making,
    Ready(Arc<Feature>),
    /// Taken, let go, or not made: nothing is waiting.
    Gone,
}

type Slot = (Mutex<State>, Condvar);

static SLOT: Slot = (Mutex::new(State::Idle), Condvar::new());
static STARTED: Once = Once::new();
const NOTE: &str = "fg-context.txt";

/// The longest the title's thread waits for a context still being made. A
/// making takes a fraction of a second; this only bounds a thread that is
/// stuck, so that the title is never held for good.
const PATIENCE: Duration = Duration::from_secs(10);

/// Largest picture side a note may ask for.
const MOST_SIDE: u32 = 16384;
/// Whether `value` of the switch asks for it.
fn asked(value: Option<&str>) -> bool {
    crate::perf_flags::opt_in(value)
}

fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| asked(bogdy_core::switches::var("BOGDY_FG_PREWARM").as_deref()))
}

/// The note's text for `made`.
fn write(made: &Made) -> String {
    format!(
        "v1 {} {} {} {} {} {}\n",
        made.picture.0, made.picture.1, made.picture.2, made.render[0], made.render[1], made.flags
    )
}

/// What a note says, if it is one of ours.
fn read(text: &str) -> Option<Made> {
    let mut parts = text.split_whitespace();
    if parts.next()? != "v1" {
        return None;
    }
    let mut next = || parts.next()?.parse::<i64>().ok();
    let (w, h, f, rw, rh, flags) = (next()?, next()?, next()?, next()?, next()?, next()?);
    if parts.next().is_some() {
        return None;
    }
    let made = Made {
        picture: (
            u32::try_from(w).ok()?,
            u32::try_from(h).ok()?,
            i32::try_from(f).ok()?,
        ),
        render: [u32::try_from(rw).ok()?, u32::try_from(rh).ok()?],
        flags: u32::try_from(flags).ok()?,
    };
    sane(&made).then_some(made)
}

/// Whether a note's figures are ones a context could be made for: the inputs
/// are not empty and no larger than the pictures, the pictures no larger than
/// any window, and the flags only ones the runtime's creation takes from us.
/// A note that is not is ignored, as a damaged one is.
fn sane(made: &Made) -> bool {
    let (w, h, _) = made.picture;
    let [rw, rh] = made.render;
    (1..=MOST_SIDE).contains(&w)
        && (1..=MOST_SIDE).contains(&h)
        && (1..=w).contains(&rw)
        && (1..=h).contains(&rh)
        && made.flags & !crate::fsrfg::KNOWN_FLAGS == 0
}

/// Whether a context made for `made` has pictures of `pictures` (the
/// window's under AMD's swap chain, the title's picture size with the layer's
/// own FSR generation) and swap chain format `format` (what a present knows
/// before it has the title's inputs).
fn fits_window(made: &Made, pictures: [u32; 2], format: i32) -> bool {
    made.picture == (pictures[0], pictures[1], format)
}

/// A context was made for `made`: kept as the note for the next run.
pub(super) fn remember(made: &Made) {
    if !on() {
        return;
    }
    let Some(dir) = crate::pipeline::cache_dir() else {
        return;
    };
    let path = dir.join(NOTE);
    let text = write(made);
    if std::fs::read_to_string(&path).is_ok_and(|old| old == text) {
        return;
    }
    // Written whole beside the note and moved over it: never half a note.
    let part = dir.join(format!("{NOTE}.part"));
    if std::fs::write(&part, &text)
        .and_then(|()| std::fs::rename(&part, &path))
        .is_err()
    {
        let _ = std::fs::remove_file(&part);
    }
}

/// The title presented pictures of `pictures` with swap chain format
/// `format` (see [`fits_window`]): once, makes the context the last run's note says if
/// it is for these pictures.
pub(super) fn start(pictures: [u32; 2], format: i32) {
    if !on() {
        return;
    }
    STARTED.call_once(|| {
        let Some(dir) = crate::pipeline::cache_dir() else { return };
        let Some(made) = std::fs::read_to_string(dir.join(NOTE)).ok().and_then(|text| read(&text)) else { return };
        if !fits_window(&made, pictures, format) {
            tracing::info!(
                note = ?made.picture,
                pictures = ?pictures,
                "FSR frame generation: the last run's context is for other pictures; none is made ahead (BOGDY_FG_PREWARM)"
            );
            return;
        }
        *lock() = State::Making;
        let work = move || make_into(&SLOT, || make_feature(made).map(Arc::new));
        if std::thread::Builder::new().name("bogdy-fg-prewarm".into()).spawn(work).is_err() {
            *lock() = State::Gone;
        }
    });
}

fn lock() -> MutexGuard<'static, State> {
    lock_of(&SLOT)
}

fn lock_of(slot: &Slot) -> MutexGuard<'_, State> {
    slot.0.lock().unwrap_or_else(|e| e.into_inner())
}

/// Settles a slot that is still `Making` when the thread making for it ends,
/// however it ends: a panic in the making unwinds through this, so the
/// title's thread is never left waiting for a context that will not come.
struct Settle<'a>(&'a Slot);

impl Drop for Settle<'_> {
    fn drop(&mut self) {
        let mut state = lock_of(self.0);
        if matches!(*state, State::Making) {
            *state = State::Gone;
        }
        drop(state);
        self.0.1.notify_all();
    }
}

/// Runs `make` and publishes its context in `slot`. If the title's thread
/// stopped waiting meanwhile (the slot is no longer `Making`) the context is
/// let go instead of kept for good.
fn make_into(slot: &Slot, make: impl FnOnce() -> Option<Arc<Feature>>) {
    let _settle = Settle(slot);
    let feature = make();
    let mut state = lock_of(slot);
    if matches!(*state, State::Making) {
        *state = feature.map_or(State::Gone, State::Ready);
    }
}

/// The first frame with inputs, which needs a context for `wanted` and has
/// none: the one made ahead if it is for exactly this, else none (and the one
/// made ahead goes). Waits for it if it is still being made: one context is
/// being made at a time.
pub(super) fn take(wanted: &Made) -> Option<Arc<Feature>> {
    if !on() {
        return None;
    }
    take_from(&SLOT, wanted, PATIENCE)
}

/// [`take`] on `slot`, waiting at most `patience` for a context being made:
/// if it has not come by then there is none (and one that comes later is let
/// go by [`make_into`]).
fn take_from(slot: &Slot, wanted: &Made, patience: Duration) -> Option<Arc<Feature>> {
    let deadline = Instant::now() + patience;
    let mut state = lock_of(slot);
    while matches!(*state, State::Making) {
        let Some(left) = deadline.checked_duration_since(Instant::now()).filter(|d| !d.is_zero()) else {
            tracing::warn!("FSR frame generation: the context made ahead did not come in time; made anew (BOGDY_FG_PREWARM)");
            break;
        };
        state = slot.1.wait_timeout(state, left).unwrap_or_else(|e| e.into_inner()).0;
    }
    match std::mem::replace(&mut *state, State::Gone) {
        State::Ready(feature) if feature.made_for == *wanted => {
            tracing::info!(
                "FSR frame generation: the context made ahead is used (BOGDY_FG_PREWARM)"
            );
            Some(feature)
        }
        State::Ready(feature) => {
            drop(state);
            tracing::info!(
                made = ?feature.made_for,
                wanted = ?wanted,
                "FSR frame generation: the context made ahead is not for this frame; made anew (BOGDY_FG_PREWARM)"
            );
            drop(feature);
            None
        }
        State::Idle => {
            *state = State::Idle;
            None
        }
        State::Making | State::Gone => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn made() -> Made {
        Made {
            picture: (2560, 1440, 24),
            render: [1706, 960],
            flags: crate::fsrfg::KNOWN_FLAGS & 0xC,
        }
    }

    #[test]
    fn the_switch_is_off_unless_asked_for() {
        for v in [
            None,
            Some(""),
            Some("0"),
            Some("off"),
            Some("false"),
            Some("2"),
        ] {
            assert!(!asked(v));
        }
        for v in ["1", "on", " TRUE ", "yes"] {
            assert!(asked(Some(v)));
        }
    }

    #[test]
    fn a_note_reads_back_what_was_written() {
        assert_eq!(read(&write(&made())), Some(made()));
    }

    #[test]
    fn a_note_that_is_not_ours_or_is_damaged_is_not_read() {
        for text in [
            "",
            "v2 1 2 3 4 5 6",
            "v1 1 2 3 4 5",
            "v1 1 2 3 4 5 6 7",
            "v1 a 2 3 4 5 6",
            "v1 -1 2 3 4 5 6",
            "v1 1 2 3 4 5 99999999999",
        ] {
            assert_eq!(read(text), None, "{text:?}");
        }
    }

    #[test]
    fn a_note_with_figures_a_context_could_not_be_made_for_is_not_read() {
        let known = crate::fsrfg::KNOWN_FLAGS;
        assert_ne!(known, 0);
        assert_eq!(read(&format!("v1 2560 1440 24 1706 960 {known}")).map(|m| m.flags), Some(known));
        for text in [
            // inputs larger than the pictures, or empty
            "v1 2560 1440 24 2561 960 0",
            "v1 2560 1440 24 1706 1441 0",
            "v1 2560 1440 24 0 960 0",
            "v1 2560 1440 24 1706 0 0",
            // pictures of nothing or absurdly large
            "v1 0 1440 24 0 960 0",
            "v1 2560 0 24 1706 0 0",
            "v1 4000000000 4000000000 24 4000000000 4000000000 0",
            "v1 16385 1440 24 1706 960 0",
            // a flag no creation of ours sets
            // (V2.8: bit 0, async workloads, is ours now; 64 is the debug check, never set.)
            "v1 2560 1440 24 1706 960 64",
            "v1 2560 1440 24 1706 960 4294967295",
        ] {
            assert_eq!(read(text), None, "{text:?}");
        }
        assert!(read("v1 16384 16384 24 16384 16384 0").is_some());
    }

    fn making_slot() -> Slot {
        (Mutex::new(State::Making), Condvar::new())
    }

    #[test]
    fn a_making_that_panics_does_not_leave_the_title_waiting() {
        let slot = making_slot();
        std::thread::scope(|scope| {
            let maker = scope.spawn(|| make_into(&slot, || panic!("the making failed (test)")));
            assert!(maker.join().is_err(), "the making was to panic");
        });
        assert!(matches!(*lock_of(&slot), State::Gone));
        // A generous patience: it must not be needed.
        let started = Instant::now();
        assert!(take_from(&slot, &made(), Duration::from_secs(60)).is_none());
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_waiting_title_is_woken_when_the_making_panics() {
        let slot = making_slot();
        let started = Instant::now();
        std::thread::scope(|scope| {
            let waiter = scope.spawn(|| take_from(&slot, &made(), Duration::from_secs(60)).is_none());
            std::thread::sleep(Duration::from_millis(50));
            let _ = scope
                .spawn(|| make_into(&slot, || panic!("the making failed (test)")))
                .join();
            assert!(waiter.join().unwrap());
        });
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_making_that_never_ends_is_waited_for_only_so_long() {
        let slot = making_slot();
        let started = Instant::now();
        assert!(take_from(&slot, &made(), Duration::from_millis(100)).is_none());
        assert!(started.elapsed() >= Duration::from_millis(100));
        assert!(started.elapsed() < Duration::from_secs(5));
        // What comes after the title stopped waiting is let go, not kept.
        assert!(matches!(*lock_of(&slot), State::Gone));
        make_into(&slot, || None);
        assert!(matches!(*lock_of(&slot), State::Gone));
    }

    #[test]
    fn a_context_ahead_is_only_for_the_window_and_format_of_the_present() {
        assert!(fits_window(&made(), [2560, 1440], 24));
        assert!(!fits_window(&made(), [1920, 1080], 24));
        assert!(!fits_window(&made(), [2560, 1440], 10));
    }
}
