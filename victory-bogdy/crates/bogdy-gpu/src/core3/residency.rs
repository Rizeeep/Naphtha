//! V3.0 (T8): the texture cache's rule (module comment of `crate::core3`).
//!
//! The cache is the kept side of `crate::mips`' store: complete mip textures
//! no handle shows. A texture a handle shows is never in it, so what the
//! title draws now (near textures, the trees in view) is never dropped by
//! it. The rule here says *when* it gives up memory and *what* goes:
//!
//! **When** ([`need`]): only if the cache is past its one size
//! (`crate::core3::budget::cache_cap`), if a new texture did not fit in the
//! texture heaps without one being made past the soft limit ([`want_room`]),
//! or if the system asked to trim (`crate::core3::budget::take_trim`). There
//! is no proactive reserve: V2.8's (a sixteenth of the budget) was never
//! reached and caused 76-96% of the drops and up to 33,417 reads again a run.
//!
//! **What** ([`pick`]), scanning at most [`SCAN`] from the least recently
//! kept: the first idle for [`COLD_MS`] or more (Xenia's rule for its texture
//! cache); else the first never taken back nor read again after a drop that
//! is idle for [`PROTECT_MS`] or more; else the first idle for
//! [`PROTECT_MS`] or more; else, past the hard limit only, the least recently
//! kept. Otherwise nothing: what was just let go stays (it is the texture
//! most likely to be asked for again in the next seconds).

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// Idle for this long, a cached texture goes first (Xenia: 30 s).
pub(crate) const COLD_MS: u64 = 30_000;
/// Idle for less than this, a cached texture is kept unless the card is past
/// its hard limit.
pub(crate) const PROTECT_MS: u64 = 2_000;
/// The most entries one pick looks at, from the least recently kept.
pub(crate) const SCAN: usize = 256;
/// The most room one texture that did not fit asks of the cache.
pub(crate) const ROOM_MOST: u64 = 64 << 20;
/// The most room asked and not yet given up, all asks together (a burst of
/// textures in one frame never empties the cache at once).
pub(crate) const ROOM_PENDING_MOST: u64 = 256 << 20;

/// A cached texture as the rule sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Cand {
    /// Milliseconds since it was let go into the cache.
    pub(crate) idle_ms: u64,
    /// Times taken back from the cache, or read again after a drop.
    pub(crate) reuses: u32,
}

/// Why the cache gives up memory now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Need {
    /// Bytes past the cache's one size.
    pub(crate) over_cap: u64,
    /// Bytes asked: room a new texture did not find, and trims.
    pub(crate) asked: u64,
    /// The card is past its hard limit: nothing is protected.
    pub(crate) emergency: bool,
}

impl Need {
    /// Whether anything is to be given up.
    pub(crate) fn any(&self) -> bool {
        self.over_cap > 0 || self.asked > 0
    }

    /// `bytes` given up.
    pub(crate) fn gave(&mut self, bytes: u64) {
        let bytes = bytes.max(1);
        self.over_cap = self.over_cap.saturating_sub(bytes);
        self.asked = self.asked.saturating_sub(bytes);
    }
}

/// What the cache owes: `kept` bytes against its size `cap`, `asked` bytes
/// of room and trims, `emergency` past the hard limit.
pub(crate) fn need(kept: u64, cap: u64, asked: u64, emergency: bool) -> Need {
    Need { over_cap: kept.saturating_sub(cap), asked, emergency }
}

/// The candidate to give up among `cands`, least recently kept first (the
/// module comment's order): its index, or `None` to keep everything.
pub(crate) fn pick(cands: impl IntoIterator<Item = Cand>, emergency: bool) -> Option<usize> {
    let (mut cold_never, mut idle_any, mut first) = (None, None, None);
    for (i, c) in cands.into_iter().take(SCAN).enumerate() {
        first.get_or_insert(i);
        if c.idle_ms >= COLD_MS {
            return Some(i);
        }
        if c.idle_ms >= PROTECT_MS {
            if c.reuses == 0 && cold_never.is_none() {
                cold_never = Some(i);
            }
            idle_any.get_or_insert(i);
        }
    }
    cold_never.or(idle_any).or(if emergency { first } else { None })
}

/// Audit B/C 3: whether a pick may take a protected texture now: only past
/// the hard limit (`emergency`), and only while what this frame gave up so
/// far (`gave_this_frame`) is under `crate::core3::budget::EMERGENCY_FRAME_MOST`.
/// Past that, the frame gives up only idle textures, as under the hard limit.
pub(crate) fn may_force(emergency: bool, gave_this_frame: u64) -> bool {
    emergency && gave_this_frame < super::budget::EMERGENCY_FRAME_MOST
}

/// Room asked by new textures that did not fit, not yet given up.
static ROOM_WANTED: AtomicU64 = AtomicU64::new(0);

/// A new texture of the streamed pool did not fit in the texture heaps
/// without a heap made past the soft limit (`crate::texheap::texture`): the
/// cache gives up `bytes` (at most [`ROOM_MOST`]) at its next look, so that
/// the next ones fit where cached ones were. Never on the caller's lock.
pub(crate) fn want_room(bytes: u64) {
    let add = bytes.min(ROOM_MOST);
    let _ = ROOM_WANTED.fetch_update(Relaxed, Relaxed, |r| Some(r.saturating_add(add).min(ROOM_PENDING_MOST)));
    COUNTS[ROOM_ASKS].fetch_add(1, Relaxed);
}

/// The room asked, taken.
pub(crate) fn take_room() -> u64 {
    if ROOM_WANTED.load(Relaxed) == 0 {
        return 0;
    }
    ROOM_WANTED.swap(0, Relaxed)
}

/// Counts since the start, for the core's lines.
pub(crate) static COUNTS: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];
/// Room asked by textures that did not fit.
pub(crate) const ROOM_ASKS: usize = 0;
/// Textures given up: for the cache's size, for room or trims, cold ones.
pub(crate) const DROP_CAP: usize = 1;
pub(crate) const DROP_ASKED: usize = 2;
pub(crate) const DROP_COLD: usize = 3;
/// Bytes given up.
pub(crate) const DROP_BYTES: usize = 4;
/// Looks that owed something and found everything protected.
pub(crate) const PROTECTED_STOPS: usize = 5;
/// Drops past the hard limit (nothing protected).
pub(crate) const DROP_EMERGENCY: usize = 6;

/// [`COUNTS`].
pub(crate) fn counts() -> [u64; 8] {
    std::array::from_fn(|i| COUNTS[i].load(Relaxed))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(idle_ms: u64, reuses: u32) -> Cand {
        Cand { idle_ms, reuses }
    }

    #[test]
    fn should_drop_nothing_when_nothing_is_owed() {
        let n = need(100, 200, 0, false);
        assert!(!n.any());
    }

    #[test]
    fn should_owe_what_passes_the_cap_and_what_was_asked() {
        let mut n = need(300, 200, 50, false);
        assert!(n.any());
        n.gave(60);
        assert_eq!((n.over_cap, n.asked), (40, 0));
        n.gave(40);
        assert!(!n.any());
    }

    #[test]
    fn should_give_up_the_first_texture_idle_for_thirty_seconds() {
        let cands = [c(5_000, 0), c(31_000, 4), c(40_000, 0)];
        assert_eq!(pick(cands, false), Some(1));
    }

    #[test]
    fn should_prefer_one_never_reused_over_the_least_recent() {
        let cands = [c(9_000, 2), c(8_000, 0), c(3_000, 0)];
        assert_eq!(pick(cands, false), Some(1));
    }

    #[test]
    fn should_take_a_reused_texture_only_when_no_other_is_idle() {
        let cands = [c(9_000, 2), c(500, 0)];
        assert_eq!(pick(cands, false), Some(0));
    }

    /// No churn: what was let go a moment ago is kept, whatever is owed,
    /// unless the card is past its hard limit.
    #[test]
    fn should_keep_textures_let_go_a_moment_ago_unless_past_the_hard_limit() {
        let cands = [c(1_500, 0), c(200, 0)];
        assert_eq!(pick(cands, false), None);
        assert_eq!(pick(cands, true), Some(0));
        assert_eq!(pick([], true), None);
    }

    /// Audit B/C 3: past the hard limit a frame gives up recent textures only
    /// up to its cap; after that only idle ones, so a texture let go in that
    /// frame is not dropped at once (no storm of reads again).
    #[test]
    fn should_force_drops_past_the_hard_limit_only_up_to_the_frames_cap() {
        use super::super::budget::EMERGENCY_FRAME_MOST;
        assert!(may_force(true, 0));
        assert!(may_force(true, EMERGENCY_FRAME_MOST - 1));
        assert!(!may_force(true, EMERGENCY_FRAME_MOST));
        assert!(!may_force(false, 0), "never under the hard limit");
        let recent = [c(300, 0), c(100, 0)];
        assert_eq!(pick(recent, may_force(true, EMERGENCY_FRAME_MOST)), None, "the cap reached: kept");
        assert_eq!(pick(recent, may_force(true, 0)), Some(0));
    }

    #[test]
    fn should_look_at_a_bounded_number_of_entries() {
        let mut cands = vec![c(100, 0); SCAN];
        cands.push(c(60_000, 0));
        assert_eq!(pick(cands, false), None);
    }

    /// The least recently used order with idle times: a cache of 1,000
    /// textures let go one a millisecond, asked for 300 drops, gives up the
    /// oldest ones first and never one younger than the protection.
    #[test]
    fn should_give_up_in_least_recently_used_order() {
        let mut idle: Vec<u64> = (0..1000).rev().map(|i| 10_000 + i * 10).collect();
        idle.extend([100, 200, 300]);
        let mut cands: Vec<Cand> = idle.iter().map(|&ms| c(ms, 0)).collect();
        let mut gone = Vec::new();
        for _ in 0..300 {
            let i = pick(cands.iter().copied(), false).expect("an idle texture");
            gone.push(cands.remove(i).idle_ms);
        }
        assert!(gone.windows(2).all(|w| w[0] >= w[1]), "oldest first");
        assert!(gone.iter().all(|&ms| ms >= PROTECT_MS));
    }

    #[test]
    fn should_bound_and_hand_the_room_asked_once() {
        let _ = take_room();
        want_room(10 << 20);
        want_room(1 << 30);
        assert_eq!(take_room(), (10 << 20) + ROOM_MOST);
        assert_eq!(take_room(), 0);
        for _ in 0..100 {
            want_room(1 << 30);
        }
        assert_eq!(take_room(), ROOM_PENDING_MOST);
    }
}
