//! V2.8 (`BOGDY_RT_HOLD_FRAMES`, off by default): the dispatches that trace are held back
//! (dropped, as before the host side is ready) for that many frames from the first frame that
//! traces, and again from the first frame that traces after a stretch of [`GAP`] frames with
//! none, but only when the title built or rehydrated at least [`WORLD_LOAD_BOTTOMS`] bottom
//! levels in that stretch: a world load, not a menu or a pause.
//!
//! Why: on RDNA 3 the device hung (`DXGI_ERROR_DEVICE_HUNG`) at the first frames that traced
//! on entering the world, with structures built or empty alike, which the rule for unbuilt
//! structures (`BOGDY_DROP_UNBUILT_RT`) does not cover. Holding the first second of tracing
//! back kept the device there. Re-arming after any gap left patches of colour after menus;
//! re-arming only after a world load does not. Idea of GPL-3.0 forks credited in NOTICE.md
//! (vodka-rdna aa1e59c and 55f401a, from port-gellhorn 387dc775); this is our own code.
//!
//! Cost while held: about a second without traced lighting (no sun shadow, flat light) right
//! after a loading screen. Unset, empty, `0` or not a number: off, as V2.7.

use std::sync::Mutex;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

/// The switch.
pub(super) const SWITCH: &str = "BOGDY_RT_HOLD_FRAMES";
/// Frames with no dispatch that traces after which tracing again may be a world load.
pub(super) const GAP: u64 = 30;
/// Bottom levels built or rehydrated within a gap that make it a world load.
pub(super) const WORLD_LOAD_BOTTOMS: u64 = 256;
/// The most frames a setting holds (ten seconds at 60 fps).
const MOST: u64 = 600;

/// Bottom levels built or rehydrated since the start (counted where the builds are recorded).
pub(super) static BOTTOMS: AtomicU64 = AtomicU64::new(0);

/// The frames a setting asks for; 0: off.
pub(super) fn parse(value: Option<&str>) -> u64 {
    value.and_then(|v| v.trim().parse::<u64>().ok()).map_or(0, |n| n.min(MOST))
}

/// The frames of this run, read once.
fn frames() -> u64 {
    static FRAMES: OnceLock<u64> = OnceLock::new();
    *FRAMES.get_or_init(|| {
        let n = parse(std::env::var(SWITCH).ok().as_deref());
        if n > 0 {
            tracing::info!(
                frames = n,
                gap = GAP,
                bottoms = WORLD_LOAD_BOTTOMS,
                "host ray tracing: the first frames that trace after the start and after a world load are held back \
                 ({SWITCH})"
            );
        }
        n
    })
}

/// Where the hold stands: the frame it last started at, the last frame that traced, and the
/// bottom levels counted then.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct State {
    start: u64,
    last: Option<u64>,
    bottoms: u64,
}

impl State {
    /// A dispatch that traces at frame `now`, with `bottoms` bottom levels counted so far:
    /// whether it is held back for a hold of `frames` frames, and whether the hold started now.
    pub(super) fn step(&mut self, frames: u64, now: u64, bottoms: u64) -> (bool, bool) {
        let loaded = bottoms.saturating_sub(self.bottoms) >= WORLD_LOAD_BOTTOMS;
        let started = match self.last {
            None => true,
            Some(last) => now > last.saturating_add(GAP) && loaded,
        };
        if started {
            self.start = now;
        }
        if self.last != Some(now) {
            // The count restarts at every frame that traces: a gap counts only its own builds.
            self.bottoms = bottoms;
        }
        self.last = Some(now);
        (now < self.start.saturating_add(frames), started)
    }
}

static STATE: Mutex<State> = Mutex::new(State { start: 0, last: None, bottoms: 0 });

/// Whether a dispatch that traces is held back now ([`State::step`] at this frame).
pub(super) fn held() -> bool {
    let frames = frames();
    if frames == 0 {
        return false;
    }
    let now = crate::frame::current();
    let bottoms = BOTTOMS.load(Ordering::Relaxed);
    let (held, started) = STATE.lock().unwrap_or_else(|e| e.into_inner()).step(frames, now, bottoms);
    if started {
        static SAID: AtomicU64 = AtomicU64::new(0);
        if SAID.fetch_add(1, Ordering::Relaxed) < 16 {
            tracing::info!(frame = now, frames, "host ray tracing: tracing held back ({SWITCH})");
        }
    }
    held
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_read_frames_and_stay_off_when_unset_or_not_a_number() {
        assert_eq!(parse(None), 0);
        assert_eq!(parse(Some("")), 0);
        assert_eq!(parse(Some("off")), 0);
        assert_eq!(parse(Some(" 60 ")), 60);
        assert_eq!(parse(Some("100000")), MOST);
    }

    #[test]
    fn should_hold_the_first_frames_that_trace() {
        let mut s = State::default();
        assert_eq!(s.step(60, 1000, 0), (true, true));
        assert_eq!(s.step(60, 1000, 0), (true, false));
        assert_eq!(s.step(60, 1059, 0), (true, false));
        assert_eq!(s.step(60, 1060, 0), (false, false));
        assert_eq!(s.step(60, 2000, 10), (false, false));
    }

    #[test]
    fn should_hold_again_only_after_a_gap_with_a_world_load() {
        let mut s = State::default();
        s.step(60, 0, 0);
        s.step(60, 100, 50);
        // A menu: a long gap, few builds. Not held.
        assert_eq!(s.step(60, 500, 60), (false, false));
        // A loading screen: a gap with a world's bottom levels built. Held again.
        assert_eq!(s.step(60, 900, 60 + WORLD_LOAD_BOTTOMS), (true, true));
        assert_eq!(s.step(60, 959, 60 + WORLD_LOAD_BOTTOMS + 5), (true, false));
        assert_eq!(s.step(60, 960, 60 + WORLD_LOAD_BOTTOMS + 5), (false, false));
    }

    #[test]
    fn should_not_hold_again_for_builds_without_a_gap() {
        let mut s = State::default();
        s.step(60, 0, 0);
        // Tracing every frame while the title streams in thousands of bottom levels.
        for frame in 1..=100 {
            assert_eq!(s.step(60, frame, frame * 1000), (frame < 60, false));
        }
        // A gap of exactly GAP frames is no loading screen, whatever was built.
        assert_eq!(s.step(60, 100 + GAP, 1_000_000), (false, false));
    }
}
