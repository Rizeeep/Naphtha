//! `BOGDY_PIPELINE_UNSEEN=release` (AMD, off unless asked for): a graphics pipeline V3.1 keeps from
//! the start although no run of this PC has drawn with it yet is still made at the start, so the
//! driver has it compiled, but is let go at once instead of being kept for the whole run; the first
//! draw with it makes it again from its blob, on the drawing thread, and waits for it.
//!
//! Why: the start keeps every listed pipeline (107,918 on the reference PC, 5,109 of them drawn
//! in earlier runs). The driver holds each one's code on the card: while they load and nothing
//! else changes, the card memory in no pool grows by about 2.2 GB, and the PC's grows with it.
//! That the driver gives that memory back once they are let go is expected, not measured.
//!
//! What it costs: a first draw stalls the drawing thread. The earlier ways to keep fewer
//! (`BOGDY_PIPELINE_HOLD=drawn`, `BOGDY_CORE_V3_PIPELINES`) lost picture: world geometry whose
//! pipeline is not made is not drawn until a worker made it, and a fading draw takes the plain
//! pipeline meanwhile (trees popped in). Here such a draw waits (made from its blob with the
//! driver's cache warm, a pipeline took 0.23 ms (vertex) and 0.49 ms (mesh) on average with 12
//! threads at it, up to 247 ms), but only up to [`FRAME_MOST`] of such waits in one frame: past it
//! world geometry goes to the workers and is not drawn until it is made. The others (shadows,
//! lighting, effects, the interface) have no such limit: V3.1 waits for them however long, and so
//! does this; their waits are counted apart ([`waited_other`]). A pipeline drawn once is in the
//! drawn list and is kept from the next start on. What V3.1 itself passes over at the start (a PC
//! where not everything is kept) is left exactly as V3.1 has it.
//!
//! `release` (or `1`): as above. Unset, `keep`, `auto`, `0` or anything else: every one kept, as
//! V3.1, whatever the card and the PC, until a measured round shows that the memory falls and that
//! the picture and the slowest frames hold. With fewer than [`DRAWN_LEAST`] drawn pipelines known
//! (the first runs) everything is kept too.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Duration;

/// The switch.
pub(super) const SWITCH: &str = "BOGDY_PIPELINE_UNSEEN";

/// Drawn pipelines the earlier runs must have recorded: fewer, and the first
/// minutes of play would make most of what they draw on the drawing threads.
const DRAWN_LEAST: usize = 1_000;

/// What one frame's waits for released world geometry may take together.
const FRAME_MOST: Duration = Duration::from_millis(24);

/// Whether the letting go is asked for; anything not understood is not.
fn asked(value: Option<&str>) -> bool {
    matches!(value.map(|v| v.trim().to_ascii_lowercase()).as_deref(), Some("release" | "1" | "on" | "true" | "yes"))
}

/// Whether the unseen ones are let go: asked for, on AMD, with enough drawn
/// ones known.
fn releases(asked: bool, amd: bool, drawn: usize) -> bool {
    asked && amd && drawn >= DRAWN_LEAST
}

/// Whether one V3.1 keeps may be let go: neither asked ahead for a draw
/// (`kin`) nor `drawn` by an earlier run.
pub(super) fn may_go(kin: bool, drawn: bool) -> bool {
    !kin && !drawn
}

/// Decided once, at the first pipeline made.
pub(super) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        if !asked(bogdy_core::switches::var(SWITCH).as_deref()) {
            return false;
        }
        let amd = crate::vendor::is_amd();
        let drawn = super::prior_draws().len();
        let on = releases(true, amd, drawn);
        tracing::info!(
            on,
            amd,
            drawn,
            drawn_least = DRAWN_LEAST,
            "pipelines: those never drawn on this PC are made at the start and let go, a first draw makes them again and \
             waits ({SWITCH}=release; unset = all kept, as V3.1)"
        );
        on
    })
}

/// The frame, and the microseconds its waits took so far.
static SPENT: [AtomicU64; 2] = [AtomicU64::new(u64::MAX), AtomicU64::new(0)];
/// A kind of waits: how many, the microseconds of all of them, the longest.
type Waits = [AtomicU64; 3];
/// World geometry that waited for a released pipeline.
static WAITS: Waits = [const { AtomicU64::new(0) }; 3];
/// Everything else that did (no limit a frame, as V3.1 waits for them).
static OTHER: Waits = [const { AtomicU64::new(0) }; 3];
/// Asks of world geometry left to the workers past [`FRAME_MOST`].
static LEFT: AtomicU64 = AtomicU64::new(0);

fn room(spent: &[AtomicU64; 2], frame: u64) -> bool {
    if spent[0].swap(frame, Relaxed) != frame {
        spent[1].store(0, Relaxed);
    }
    spent[1].load(Relaxed) < FRAME_MOST.as_micros() as u64
}

/// Whether a draw of `frame` waits for released world geometry.
pub(super) fn waits(frame: u64) -> bool {
    let room = room(&SPENT, frame);
    if !room {
        LEFT.fetch_add(1, Relaxed);
    }
    room
}

fn count(waits: &Waits, took: Duration) -> u64 {
    let us = took.as_micros() as u64;
    waits[0].fetch_add(1, Relaxed);
    waits[1].fetch_add(us, Relaxed);
    waits[2].fetch_max(us, Relaxed);
    us
}

/// A draw of world geometry waited `took` for one.
pub(super) fn waited(took: Duration) {
    SPENT[1].fetch_add(count(&WAITS, took), Relaxed);
}

/// A draw of anything else waited `took` for one: outside the frame's share.
pub(super) fn waited_other(took: Duration) {
    count(&OTHER, took);
}

/// For the closing line; `None` when off.
pub(crate) fn text() -> Option<String> {
    on().then(|| text_of(&WAITS, &OTHER, LEFT.load(Relaxed)))
}

fn text_of(geometry: &Waits, other: &Waits, left: u64) -> String {
    let said = |w: &Waits| {
        let [n, us, longest] = w.each_ref().map(|c| c.load(Relaxed));
        format!("{n} ({:.1} ms in all, longest {:.1} ms)", us as f64 / 1000.0, longest as f64 / 1000.0)
    };
    format!(
        "pipelines never drawn before were let go after the start ({SWITCH}); made again by the draw that waited: world \
         geometry {}, everything else {}; {left} asks of world geometry left to the workers, not drawn meanwhile (more \
         than {} ms of such waits in the frame)",
        said(geometry),
        said(other),
        FRAME_MOST.as_millis()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_keep_everything_as_v31_unless_release_is_asked_for() {
        for value in [Some(" Release "), Some("1"), Some("on")] {
            assert!(asked(value), "{value:?}");
        }
        for value in [None, Some(""), Some("auto"), Some("keep"), Some("0"), Some("maybe")] {
            assert!(!asked(value), "{value:?}");
        }
        assert!(!releases(false, true, 5_000));
        assert!(!on(), "unset");
    }

    #[test]
    fn should_release_when_asked_but_never_in_the_first_runs_or_off_amd() {
        assert!(releases(true, true, DRAWN_LEAST));
        assert!(!releases(true, true, DRAWN_LEAST - 1));
        assert!(!releases(true, false, 5_000));
        assert!(may_go(false, false));
        assert!(!may_go(true, false), "asked ahead for a draw");
        assert!(!may_go(false, true), "drawn in an earlier run");
    }

    #[test]
    fn should_stop_waiting_past_the_frames_share_and_start_again_with_the_next() {
        let spent = [AtomicU64::new(u64::MAX), AtomicU64::new(0)];
        assert!(room(&spent, 7));
        spent[1].fetch_add(FRAME_MOST.as_micros() as u64, Relaxed);
        assert!(!room(&spent, 7));
        assert!(room(&spent, 8));
    }

    #[test]
    fn should_say_the_waits_of_everything_else_apart_from_the_geometrys() {
        let (geometry, other): (Waits, Waits) = Default::default();
        count(&geometry, Duration::from_millis(2));
        count(&other, Duration::from_millis(30));
        count(&other, Duration::from_millis(10));
        let said = text_of(&geometry, &other, 4);
        assert!(said.contains("world geometry 1 (2.0 ms in all, longest 2.0 ms)"), "{said}");
        assert!(said.contains("everything else 2 (40.0 ms in all, longest 30.0 ms)"), "{said}");
        assert!(said.contains("4 asks"), "{said}");
    }
}
