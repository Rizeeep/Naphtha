//! V2.8, AMD cards, FSR frame generation (`BOGDY_FSR_FG_HOLD_FRAMES`, off by default): no
//! context is made and nothing is generated for that many frames of the world after the start
//! and after each loading screen. A loading screen is a stretch of more than [`GAP`] presents
//! with no upscaler dispatch (no inputs for the generation: the title draws its loading
//! screens without its upscaler). Held frames are presented as they are, the same road as a
//! frame without inputs; the first frame after the hold starts the generation anew.
//!
//! Why: on AMD the device was seen lost about 40 ms after the first world frame with frame
//! generation on. Under AMD's swap chain (`BOGDY_FSR_FG_PROXY`) the hold delays the making of
//! the generation context and its first frames the same way; the swap chain itself is made
//! with the window, as before. Idea of a GPL-3.0 fork credited in NOTICE.md (clancy-larp
//! 7ec7b57, from vodka-AMD 80ed268); this is our own code.
//!
//! Cost: about two seconds without generated frames after each loading screen. Unset, empty,
//! `0` or not a number: off, as V2.7.

use std::sync::Mutex;
use std::sync::OnceLock;

/// The switch.
pub(super) const SWITCH: &str = "BOGDY_FSR_FG_HOLD_FRAMES";
/// Presents in a row without inputs that make a loading screen.
pub(super) const GAP: u32 = 30;
/// The most frames a setting holds.
const MOST: u32 = 1200;

/// The frames a setting asks for; 0: off.
pub(super) fn parse(value: Option<&str>) -> u32 {
    value.and_then(|v| v.trim().parse::<u32>().ok()).map_or(0, |n| n.min(MOST))
}

/// The frames of this run, read once.
pub(super) fn frames() -> u32 {
    static FRAMES: OnceLock<u32> = OnceLock::new();
    *FRAMES.get_or_init(|| {
        let n = parse(bogdy_core::switches::var(SWITCH).as_deref());
        if n > 0 {
            tracing::info!(
                frames = n,
                gap = GAP,
                "FSR frame generation: held for the first world frames after the start and after each loading \
                 screen ({SWITCH}, AMD cards)"
            );
        }
        n
    })
}

/// Where the hold stands: world frames since the last loading screen, and presents in a row
/// without inputs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct State {
    world: u32,
    without: u32,
}

impl State {
    /// A present with or without inputs: whether a present with inputs is held for a hold of
    /// `frames` frames (one without is never generated anyway).
    pub(super) fn step(&mut self, frames: u32, inputs: bool) -> bool {
        if !inputs {
            self.without = self.without.saturating_add(1);
            if self.without > GAP {
                self.world = 0;
            }
            return false;
        }
        self.without = 0;
        self.world = self.world.saturating_add(1);
        self.world <= frames
    }
}

static STATE: Mutex<State> = Mutex::new(State { world: 0, without: 0 });

/// [`State::step`] for this present, when the hold is on (`frames` over 0).
pub(super) fn step(frames: u32, inputs: bool) -> bool {
    STATE.lock().unwrap_or_else(|e| e.into_inner()).step(frames, inputs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_read_frames_and_stay_off_when_unset_or_not_a_number() {
        assert_eq!(parse(None), 0);
        assert_eq!(parse(Some("no")), 0);
        assert_eq!(parse(Some(" 120 ")), 120);
        assert_eq!(parse(Some("99999")), MOST);
    }

    #[test]
    fn should_hold_the_first_world_frames_after_the_start() {
        let mut s = State::default();
        for _ in 0..500 {
            assert!(!s.step(120, false), "the start screen generates nothing anyway");
        }
        for _ in 0..120 {
            assert!(s.step(120, true));
        }
        assert!(!s.step(120, true));
    }

    #[test]
    fn should_hold_again_after_a_loading_screen_but_not_after_a_short_gap() {
        let mut s = State::default();
        for _ in 0..121 {
            s.step(120, true);
        }
        for _ in 0..GAP {
            s.step(120, false);
        }
        assert!(!s.step(120, true), "a gap of GAP presents is no loading screen");
        for _ in 0..=GAP {
            s.step(120, false);
        }
        assert!(s.step(120, true), "a loading screen holds again");
    }
}
