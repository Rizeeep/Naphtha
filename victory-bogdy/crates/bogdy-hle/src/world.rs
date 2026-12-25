//! When the world came up: the title's first in-game tick (the hook of
//! `frame_game_state_ingame_tick_q` in `apps/bogdy` `hooks::frame_ticks`,
//! which loading screens do not run). The input script's `w<seconds>` times
//! count from it, so a route's steps land at the same moment of play however
//! long compiling and loading took. With the hook placed and no script, this
//! is one atomic load per tick.
//!
//! Ported from vodka-rdna c3326b5 (GPL-3.0).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

static FIRST: OnceLock<Instant> = OnceLock::new();
static HOOKED: AtomicBool = AtomicBool::new(false);

/// An in-game tick begins (the hook in front of the title's tick).
#[inline]
pub fn ticked() {
    if FIRST.get().is_some() {
        return;
    }
    if FIRST.set(Instant::now()).is_ok() {
        tracing::info!("world: first in-game tick; the input script's w times count from here");
        // Long over by now; never in the way of play.
        bogdy_gpu::overlay::splash::end("the world is up");
    }
}

/// Time since the first in-game tick; `None` before it.
pub fn since() -> Option<Duration> {
    FIRST.get().map(Instant::elapsed)
}

/// The in-game tick is hooked in this build: [`since`] will become `Some`.
pub fn set_hooked() {
    HOOKED.store(true, Ordering::Release);
}

/// Whether [`set_hooked`] was called.
pub fn hooked() -> bool {
    HOOKED.load(Ordering::Acquire)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn since_is_none_until_the_first_tick_then_grows() {
        assert_eq!(since(), None);
        ticked();
        let a = since().expect("ticked");
        std::thread::sleep(Duration::from_millis(5));
        ticked();
        let b = since().expect("ticked");
        assert!(b >= a + Duration::from_millis(5), "a second tick does not restart the clock");
    }
}
