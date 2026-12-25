//! V3.0 (T8): the card's one budget (module comment of `crate::core3`).
//!
//! From the system's budget `B` (DXGI, or the launch's lower one):
//! - margin `M` = a thirty-second of `B`, at least [`MARGIN_LEAST`]
//!   (upstream's, as V2.8's target);
//! - the frame generation reserve: [`FG_RESERVE`] less what frame generation
//!   holds already ([`set_frame_gen_bytes`]), so that turning it on in play
//!   finds its room taken by no texture (#197); only while frame generation
//!   is asked for or made ([`fg_reserve_for`], audit B/C 6, as A);
//! - **soft** = `B - M - reserve`, at most [`SOFT_PCT`] of `B` (V2.1's
//!   lesson: AMD cards hung with the use at 89-98% and GBs demoted), and at
//!   most the launcher's texture room (`BOGDY_VRAM_TARGET_PCT`) where asked;
//!   the target every reader goes by;
//! - **hard** = [`HARD_PCT`] of `B`, never under soft: past it the cache's
//!   protection of recent textures is lifted and the pressure thins textures.
//!
//! The streaming pressure ([`presses`]) counts the cache and the free space
//! of the layer's heaps as given up first, not as used (audit H1): far
//! textures are thinned only when what cannot be given up passes the soft
//! limit, or the use passes the hard one.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// The least margin between the budget and the soft limit (as V2.8's).
pub(crate) const MARGIN_LEAST: u64 = 160 << 20;
/// The highest share of the budget the soft limit may be.
pub(crate) const SOFT_PCT: u64 = 90;
/// The hard limit, as a share of the budget.
pub(crate) const HARD_PCT: u64 = 94;
/// The room kept for frame generation until it holds that much itself.
pub(crate) const FG_RESERVE: u64 = 256 << 20;
// V3.0 B/C: the core's reserve is T1's one value (`BOGDY_FG_VRAM_RESERVE_MB`), same default.
const _: () = assert!(FG_RESERVE == crate::cardmem::FG_RESERVE_DEFAULT);
/// The least the texture cache may keep under the soft limit.
pub(crate) const CACHE_FLOOR: u64 = 192 << 20;

/// The two limits of a budget, in bytes (zero with no budget reported).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Limits {
    pub(crate) budget: u64,
    pub(crate) soft: u64,
    pub(crate) hard: u64,
    /// The frame generation reserve taken off the soft limit.
    pub(crate) fg_reserve: u64,
}

/// The limits of `budget` with `fg_reserve` still kept for frame generation
/// and the launcher's texture room `asked_pct` (a share of the budget), if any.
pub(crate) fn limits(budget: u64, fg_reserve: u64, asked_pct: Option<u64>) -> Limits {
    if budget == 0 {
        return Limits { budget, soft: 0, hard: 0, fg_reserve };
    }
    let margin = (budget / 32).max(MARGIN_LEAST);
    let hard = budget / 100 * HARD_PCT;
    let mut soft = budget.saturating_sub(margin).saturating_sub(fg_reserve).min(budget / 100 * SOFT_PCT);
    if let Some(pct) = asked_pct {
        soft = soft.min(budget / 100 * pct.clamp(50, 95));
    }
    Limits { budget, soft: soft.min(hard), hard: hard.max(soft), fg_reserve }
}

/// The frame generation reserve left: [`FG_RESERVE`] (or the asked one)
/// less what frame generation holds already.
pub(crate) fn fg_reserve_left(reserve: u64, frame_gen_holds: u64) -> u64 {
    reserve.saturating_sub(frame_gen_holds)
}

/// Whether the card's use presses the streaming pressure: what cannot be
/// given up (the use less the cache and the free space of the layer's heaps,
/// `reclaimable`) past the soft limit, or the use past the hard one.
pub(crate) fn presses(used: u64, reclaimable: u64, l: Limits) -> bool {
    l.budget != 0 && (used > l.hard || used.saturating_sub(reclaimable) > l.soft)
}

/// The texture cache's one size: what the soft limit leaves once everything
/// else in use is counted, at least [`CACHE_FLOOR`]. Past the hard limit
/// (audit B/C 3) only the use past the soft limit is owed: the cache keeps
/// `kept` less that, never emptied whole for it (the use falls only once
/// what was let go has left the card, and every texture let go meanwhile
/// would be dropped and read again). `used` is best given less what was let
/// go and may still be counted (`crate::mips`' going bytes).
pub(crate) fn cache_cap(used: u64, kept: u64, l: Limits) -> u64 {
    if l.budget == 0 {
        return 0;
    }
    if used > l.hard {
        return kept.saturating_sub(used - l.soft);
    }
    l.soft.saturating_sub(used.saturating_sub(kept)).max(CACHE_FLOOR)
}

/// Audit B/C 3: the most the cache gives up in one frame past the hard limit
/// with nothing protected (`crate::core3::residency::may_force`): the store's
/// lock is not held for the whole cache at once, and what was let go has time
/// to leave the card's use before more goes.
pub(crate) const EMERGENCY_FRAME_MOST: u64 = 96 << 20;

/// The memory reservation asked of the system: what the frame cannot do
/// without (`required`), at most what the system says is available for one.
pub(crate) fn reservation(required: u64, available: u64) -> u64 {
    required.min(available)
}

/// What frame generation holds on the card, kept by the core's tick
/// ([`set_frame_gen_bytes`]) so that the target is reckoned with atomics only.
static FRAME_GEN_BYTES: AtomicU64 = AtomicU64::new(0);

/// The frame generation pool's bytes on the card (`crate::core3::status`).
pub(crate) fn set_frame_gen_bytes(bytes: u64) {
    FRAME_GEN_BYTES.store(bytes, Relaxed);
}

/// The frame generation reserve asked: the one value of the layer,
/// `BOGDY_FG_VRAM_RESERVE_MB` (T1's switch and settings row
/// `fg_vram_reserve_mb`; unset: [`FG_RESERVE`], `0` off, at most 1024), read
/// once by `crate::cardmem`. V3.0 B/C: the core has no reserve switch of its
/// own, so that with `BOGDY_CORE_V3=1` the reserve is never kept twice; the
/// core only takes off what frame generation already holds.
fn fg_reserve_asked() -> u64 {
    crate::cardmem::fg_reserve_bytes()
}

/// Audit B/C 6: the reserve taken off the soft limit, as A's rule
/// (`crate::cardmem`'s `fg_reserve_of`): only while frame generation is
/// asked for and not made (`pending`) or made (it holds `frame_gen_holds`),
/// less what it holds. With frame generation off (the default) nothing is
/// held back from the textures.
pub(crate) fn fg_reserve_for(reserve: u64, frame_gen_holds: u64, pending: bool) -> u64 {
    if pending || frame_gen_holds > 0 { fg_reserve_left(reserve, frame_gen_holds) } else { 0 }
}

/// The limits of `budget` now (the target of `crate::cardmem::Figures`),
/// with the launcher's texture room `asked_pct` if any.
pub(crate) fn now(budget: u64, asked_pct: Option<u64>) -> Limits {
    let reserve = fg_reserve_for(fg_reserve_asked(), FRAME_GEN_BYTES.load(Relaxed), crate::dlssfg::generation_pending());
    limits(budget, reserve, asked_pct)
}

/// Bytes the system asked to trim (`crate::core3::osmem`'s trim callback) or
/// that a fall of the budget took away, not yet given up by the cache.
static TRIM_ASKED: AtomicU64 = AtomicU64::new(0);
/// Trims asked since the start, and their bytes.
pub(crate) static TRIMS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// The system asks for `bytes` of the card's memory back.
pub(crate) fn ask_trim(bytes: u64) {
    TRIM_ASKED.fetch_add(bytes, Relaxed);
    TRIMS[0].fetch_add(1, Relaxed);
    TRIMS[1].fetch_add(bytes, Relaxed);
}

/// The bytes asked to trim, taken (the cache gives them up).
pub(crate) fn take_trim() -> u64 {
    if TRIM_ASKED.load(Relaxed) == 0 {
        return 0;
    }
    TRIM_ASKED.swap(0, Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1 << 30;
    const MB: u64 = 1 << 20;

    #[test]
    fn should_keep_the_soft_limit_at_90_percent_of_a_16_gb_cards_budget() {
        // The budget of the run of 19-12 (14,827 MB).
        let b = 14_827 * MB;
        let l = limits(b, FG_RESERVE, None);
        assert_eq!(l.soft, b / 100 * 90);
        assert_eq!(l.hard, b / 100 * 94);
        assert!(l.soft < l.hard && l.hard < b);
    }

    #[test]
    fn should_take_the_margin_and_the_frame_generation_reserve_off_a_small_budget() {
        let b = 7 * GB;
        let l = limits(b, FG_RESERVE, None);
        assert_eq!(l.soft, (b - b / 32 - FG_RESERVE).min(b / 100 * 90));
        assert!(l.soft <= b - b / 32 - FG_RESERVE);
    }

    #[test]
    fn should_obey_the_launchers_texture_room_when_lower() {
        let b = 16 * GB;
        assert_eq!(limits(b, 0, Some(80)).soft, b / 100 * 80);
        // Higher than the core's own: the core's stays.
        assert_eq!(limits(b, 0, Some(95)).soft, b / 100 * 90);
    }

    #[test]
    fn should_report_no_limits_without_a_budget() {
        let l = limits(0, FG_RESERVE, None);
        assert_eq!((l.soft, l.hard), (0, 0));
        assert!(!presses(10 * GB, 0, l));
        assert_eq!(cache_cap(GB, GB, l), 0);
    }

    #[test]
    fn should_shrink_the_frame_generation_reserve_as_it_takes_its_memory() {
        assert_eq!(fg_reserve_left(FG_RESERVE, 0), FG_RESERVE);
        assert_eq!(fg_reserve_left(FG_RESERVE, 129 * MB), FG_RESERVE - 129 * MB);
        assert_eq!(fg_reserve_left(FG_RESERVE, GB), 0);
    }

    /// Audit B/C 6: frame generation off (the default): no reserve, the soft
    /// limit keeps its room for textures; asked for and not made: the whole
    /// reserve; made: the reserve less what it holds.
    #[test]
    fn should_keep_the_frame_generation_reserve_only_while_it_is_asked_for_or_made() {
        assert_eq!(fg_reserve_for(FG_RESERVE, 0, false), 0, "off: nothing held back");
        assert_eq!(fg_reserve_for(FG_RESERVE, 0, true), FG_RESERVE, "asked for, not made");
        assert_eq!(fg_reserve_for(FG_RESERVE, 129 * MB, false), FG_RESERVE - 129 * MB, "made");
        assert_eq!(fg_reserve_for(FG_RESERVE, GB, false), 0);
        // Where the 90% bound does not already decide (a 4 GB budget), the room comes back.
        let b = 4 * GB;
        assert!(limits(b, fg_reserve_for(FG_RESERVE, 0, false), None).soft > limits(b, FG_RESERVE, None).soft);
    }

    /// Audit H1: 12.6 GB in use with 1.46 GB of cache and 1 GB of free heap
    /// space on the run's 14.8 GB budget is no reason to thin textures.
    #[test]
    fn should_not_press_while_the_cache_and_free_heap_space_cover_the_excess() {
        let l = limits(14_827 * MB, FG_RESERVE, None);
        let used = 13_500 * MB;
        assert!(used > l.soft);
        assert!(!presses(used, 2_500 * MB, l));
        assert!(presses(used, 100 * MB, l));
    }

    #[test]
    fn should_press_past_the_hard_limit_whatever_can_be_given_up() {
        let l = limits(14_827 * MB, FG_RESERVE, None);
        assert!(presses(l.hard + 1, l.hard, l));
    }

    #[test]
    fn should_size_the_cache_by_what_the_soft_limit_leaves() {
        let l = limits(16 * GB, 0, None);
        let others = 10 * GB;
        let kept = GB;
        assert_eq!(cache_cap(others + kept, kept, l), l.soft - others);
        // Everything else past the soft limit (under the hard one): the floor stays.
        let small = 100 << 20;
        assert_eq!(cache_cap(l.soft + 2 * small, small, l), CACHE_FLOOR);
        // Past the hard limit: only the use past the soft limit is owed.
        assert_eq!(cache_cap(l.hard + 1, kept, l), kept - (l.hard + 1 - l.soft));
    }

    /// Audit B/C 3: on an 8 GB card the soft and hard limits are ~300 MB
    /// apart. Past the hard limit the cache gives up what puts the use back
    /// under the soft limit, not everything it keeps; with less kept than the
    /// excess it gives up all it has.
    #[test]
    fn should_owe_only_the_excess_over_the_soft_limit_past_the_hard_one() {
        let l = limits(8 * GB, FG_RESERVE, None);
        let kept = 1_500 * MB;
        let used = l.hard + 50 * MB;
        let cap = cache_cap(used, kept, l);
        assert_eq!(kept - cap, used - l.soft, "exactly the excess over the soft limit");
        assert!(cap > 0, "never the whole cache for it");
        assert_eq!(cache_cap(used, 100 * MB, l), 0, "less kept than owed: all of it");
    }

    #[test]
    fn should_reserve_no_more_than_the_system_has_available() {
        assert_eq!(reservation(9 * GB, 6 * GB), 6 * GB);
        assert_eq!(reservation(5 * GB, 6 * GB), 5 * GB);
    }

    #[test]
    fn should_hand_trimmed_bytes_once() {
        let before = take_trim();
        ask_trim(64 * MB);
        ask_trim(64 * MB);
        assert_eq!(take_trim(), 128 * MB);
        assert_eq!(take_trim(), 0);
        let _ = before;
    }
}
