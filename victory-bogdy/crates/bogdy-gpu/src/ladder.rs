//! VIctory Bogdy V2.6: the step-down ladder for AMD cards of 8 GB.
//!
//! `BOGDY_VRAM_LADDER`: `1` on, `0` off; unset: on only on an AMD card whose
//! system budget is at most 8.5 GiB (the hosts V2.5 already gives the
//! deferred config to; the ladder does not change that config). Other
//! vendors are never touched, even with `=1`.
//!
//! The ladder reads the budget the layer already reads each frame
//! (`crate::cardmem::figures`) and keeps a level from 0 (nothing given up)
//! to 7. Over the ceiling (88% of the budget) it climbs one step; it climbs
//! again only after [`CLIMB_GAP`] frames, so one frame's peak cannot run it
//! to the top. It comes down one step after [`CALM_FRAMES`] frames in a row
//! under the leave line (ceiling minus [`LEAVE_GAP_PCT`] of the budget), so
//! it does not swing between two steps.
//!
//! Trees, foliage and tree level of detail are never on the ladder: the
//! steps are listed in [`Step`] and none names them (hard rule: sharp trees).
//!
//! The core ([`Ladder`], [`Watch`]) is pure and tested without a card. Each
//! step is logged with its reason and figures; the level is read through
//! [`level`] by whoever acts on it.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};

const MIB: u64 = 1 << 20;

/// The ceiling as a share of the budget (the V2.5 AMD target).
pub(crate) const CEILING_PCT: u64 = 88;
/// The stricter ceiling for a slow link (PCIe 3.0 or x8), where a spill costs
/// more. Only used once the layer knows the link ([`ceiling_pct`]).
pub(crate) const SLOW_LINK_CEILING_PCT: u64 = 80;
/// How far under the ceiling (share of the budget) the use must stay to come
/// down a step.
pub(crate) const LEAVE_GAP_PCT: u64 = 6;
/// Frames between two climbs.
pub(crate) const CLIMB_GAP: u64 = 30;
/// Frames in a row under the leave line before coming down a step.
pub(crate) const CALM_FRAMES: u64 = 300;
/// The system budget at or under which the ladder is on by default (AMD).
pub(crate) const AUTO_BUDGET_MOST: u64 = 17 * (1 << 30) / 2;

/// The steps, in the order they are taken. Level N means steps 1..=N are taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Step {
    None = 0,
    /// Give back what is optional (kept mip textures, empty heaps, caches).
    ReleaseOptional = 1,
    /// Read less ahead (texture prefetch).
    LowerPrefetch = 2,
    /// One resolution step down on the far shadow cascades (never the near one).
    FarShadows = 3,
    /// Frame generation off.
    FrameGenOff = 4,
    /// Cap the top mip of low-priority categories (never vegetation).
    Mip0CapLowPriority = 5,
    /// One upscaler mode down.
    UpscalerDown = 6,
    /// Ray tracing and anisotropy down.
    RtAndAniso = 7,
}

impl Step {
    pub const TOP: u32 = 7;

    pub fn from_level(level: u32) -> Step {
        match level {
            0 => Step::None,
            1 => Step::ReleaseOptional,
            2 => Step::LowerPrefetch,
            3 => Step::FarShadows,
            4 => Step::FrameGenOff,
            5 => Step::Mip0CapLowPriority,
            6 => Step::UpscalerDown,
            _ => Step::RtAndAniso,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Step::None => "nothing given up",
            Step::ReleaseOptional => "release optional memory",
            Step::LowerPrefetch => "lower texture prefetch",
            Step::FarShadows => "far shadow cascades one step down",
            Step::FrameGenOff => "frame generation off",
            Step::Mip0CapLowPriority => "top mip capped on low-priority categories",
            Step::UpscalerDown => "upscaler one mode down",
            Step::RtAndAniso => "ray tracing and anisotropy down",
        }
    }
}

/// A change of level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Change {
    pub from: u32,
    pub to: u32,
    pub used: u64,
    pub ceiling: u64,
}

/// The ladder's state (pure).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ladder {
    pub level: u32,
    /// Frame of the last climb (`None`: never).
    last_climb: Option<u64>,
    /// Frames in a row under the leave line.
    calm: u64,
}

impl Ladder {
    /// One frame: the use, the budget, the ceiling share. A budget of 0 is
    /// no figures: nothing changes.
    pub fn step(&mut self, frame: u64, used: u64, budget: u64, ceiling_pct: u64) -> Option<Change> {
        if budget == 0 {
            return None;
        }
        let ceiling = share(budget, ceiling_pct);
        let leave = share(budget, ceiling_pct.saturating_sub(LEAVE_GAP_PCT));
        if used > ceiling {
            self.calm = 0;
            let may = self
                .last_climb
                .is_none_or(|at| frame.saturating_sub(at) >= CLIMB_GAP);
            if self.level < Step::TOP && may {
                let from = self.level;
                self.level += 1;
                self.last_climb = Some(frame);
                return Some(Change {
                    from,
                    to: self.level,
                    used,
                    ceiling,
                });
            }
            return None;
        }
        if used < leave {
            self.calm += 1;
            if self.level > 0 && self.calm >= CALM_FRAMES {
                let from = self.level;
                self.level -= 1;
                self.calm = 0;
                return Some(Change {
                    from,
                    to: self.level,
                    used,
                    ceiling,
                });
            }
        } else {
            // Between the lines: hold.
            self.calm = 0;
        }
        None
    }
}

fn share(budget: u64, pct: u64) -> u64 {
    (u128::from(budget) * u128::from(pct) / 100) as u64
}

/// The ceiling share: stricter on a slow link.
pub fn ceiling_pct(slow_link: bool) -> u64 {
    if slow_link {
        SLOW_LINK_CEILING_PCT
    } else {
        CEILING_PCT
    }
}

/// Whether the ladder runs: the switch, the vendor (AMD only) and the budget.
pub fn enabled(asked: Option<bool>, amd: bool, system_budget: u64) -> bool {
    amd && asked.unwrap_or(system_budget > 0 && system_budget <= AUTO_BUDGET_MOST)
}

/// `BOGDY_VRAM_LADDER`: `1`/`on` on, `0`/`off` off; else by the card.
pub fn parse_switch(value: Option<&str>) -> Option<bool> {
    match value?.trim().to_ascii_lowercase().as_str() {
        "0" | "off" | "false" | "no" => Some(false),
        "1" | "on" | "true" | "yes" => Some(true),
        _ => None,
    }
}

/// What the telemetry tells the log (pure).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Note {
    /// The use went past the system budget (over-commit: the excess spills).
    OverBegan { used: u64, budget: u64 },
    /// Back under the budget after `frames` frames over; `peak` the most over.
    OverEnded { frames: u64, peak: u64 },
    /// The budget fell this far under the highest seen: other processes
    /// (browser, recorder, overlay) hold card memory.
    OthersHold { held: u64, budget: u64 },
    /// The budget is back near the highest seen.
    OthersLeft,
}

/// Over-commit and other processes' memory, watched from the budget.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Watch {
    over_frames: u64,
    over_peak: u64,
    best_budget: u64,
    others: bool,
}

/// The budget drop that counts as other processes holding memory.
pub(crate) const OTHERS_ENTER: u64 = 512 * MIB;
/// The drop under which that note ends.
pub(crate) const OTHERS_LEAVE: u64 = 256 * MIB;

impl Watch {
    pub fn step(&mut self, used: u64, budget: u64) -> Option<Note> {
        if budget == 0 {
            return None;
        }
        self.best_budget = self.best_budget.max(budget);
        if used > budget {
            let over = used - budget;
            self.over_peak = self.over_peak.max(over);
            self.over_frames += 1;
            if self.over_frames == 1 {
                return Some(Note::OverBegan { used, budget });
            }
        } else if self.over_frames > 0 {
            let note = Note::OverEnded {
                frames: self.over_frames,
                peak: self.over_peak,
            };
            self.over_frames = 0;
            self.over_peak = 0;
            return Some(note);
        }
        let held = self.best_budget - budget;
        if !self.others && held >= OTHERS_ENTER {
            self.others = true;
            return Some(Note::OthersHold { held, budget });
        }
        if self.others && held < OTHERS_LEAVE {
            self.others = false;
            return Some(Note::OthersLeft);
        }
        None
    }
}

// ---- what each step does (pure) --------------------------------------------
//
// Connected: step 1 only. From level 1 the kept mip textures (a cache, read
// again when needed) are held to the V2.1 guard's floor and nothing is held
// for being recent: the same action as the guard, taken at the ladder's 88%
// instead of the guard's 90%. The guard stays as it is (on by default on AMD,
// whatever this switch says) and still acts on its own at 90/85%; the two
// ask for the same floor, so they never fight. The limit is worked out again
// every frame (`crate::mips` `Store::trim`), so stepping back to level 0
// lifts it on the next frame.
//
// Steps 2-7 are log only: the layer has no hot, reversible hook for them
// (the prefetch warms the PC's file cache, not the card; shadow cascade
// sizes, frame generation, the upscaler mode, ray tracing and anisotropy are
// the title's or the player's resources and settings, made at start).
//
// What step 1 saves on an 8 GB card, stated plainly: next to nothing. The
// kept side's default ceiling is `(target / 24)` clamped to 128..512 MiB,
// which for a 7 GiB budget (target 88%) is about 263 MiB, and the guard's
// floor it is held to is 256 MiB: about 7 MiB. Below 12 GiB of budget the
// recent-hold is off as well, so that part does nothing either. Step 1 was
// left as it is (it is safe and reversible, and a lower ceiling would give
// back card memory at the price of reading more textures again, which no
// 8 GB measurement here supports); so in V2.6 the ladder decides and logs,
// and does not lower the card's use on its own on 8 GB.

/// Whether the step at `level` acts (not only logged).
pub fn connected(level: u32) -> bool {
    level == Step::ReleaseOptional as u32
}

/// Whether `level` takes step 1.
pub fn releases_optional(level: u32) -> bool {
    level >= Step::ReleaseOptional as u32
}

/// The kept mip textures' limit at `level`, from the limit worked out for the frame.
pub fn kept_limit_at(limit: u64, level: u32) -> u64 {
    if releases_optional(level) {
        limit.min(crate::cardmem::GUARD_FLOOR)
    } else {
        limit
    }
}

// ---- the engine side -------------------------------------------------------

static LEVEL: AtomicU32 = AtomicU32::new(0);
static CHANGES: AtomicU64 = AtomicU64::new(0);
static STATE: Mutex<Option<(Ladder, Watch)>> = Mutex::new(None);

/// The ladder's level now (0: nothing given up). Consumers act on
/// `level() >= Step::X as u32`.
pub fn level() -> u32 {
    LEVEL.load(Relaxed)
}

/// Whether `step` is taken now.
pub fn taken(step: Step) -> bool {
    step != Step::None && level() >= step as u32
}

/// Level changes so far.
pub fn changes() -> u64 {
    CHANGES.load(Relaxed)
}

fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let asked = parse_switch(bogdy_core::switches::var("BOGDY_VRAM_LADDER").as_deref());
        let amd = crate::vendor::card_vendor() == Some(crate::vendor::AMD);
        let system = crate::cardmem::figures().map_or(0, |f| f.system);
        let on = enabled(asked, amd, system);
        tracing::info!(
            on,
            amd,
            system_mb = system / MIB,
            ceiling_pct = CEILING_PCT,
            "card memory: 8 GB step-down ladder (BOGDY_VRAM_LADDER; default on only on AMD with a budget of 8.5 GiB \
             or less; trees and foliage are never stepped down)"
        );
        on
    })
}

/// Once a frame, after `crate::cardmem::pressure_tick`.
pub(crate) fn tick(frame: u64) {
    let Some(f) = crate::cardmem::figures() else {
        return;
    };
    if f.system == 0 || !on() {
        return;
    }
    let Ok(mut g) = STATE.try_lock() else { return };
    let (ladder, watch) = g.get_or_insert_with(Default::default);
    // The link is not known to the layer yet: the normal ceiling.
    if let Some(c) = ladder.step(frame, f.used, f.system, ceiling_pct(false)) {
        LEVEL.store(c.to, Relaxed);
        CHANGES.fetch_add(1, Relaxed);
        let up = c.to > c.from;
        tracing::warn!(
            frame,
            from = c.from,
            to = c.to,
            used_mb = c.used / MIB,
            ceiling_mb = c.ceiling / MIB,
            budget_mb = f.system / MIB,
            "card memory ladder: {} to level {} ({}{}{}): use {} MiB {} ceiling {} MiB",
            if up { "up" } else { "down" },
            c.to,
            if up { "" } else { "undo " },
            Step::from_level(c.to.max(c.from)).name(),
            if connected(c.to.max(c.from)) {
                ""
            } else {
                ", log only"
            },
            c.used / MIB,
            if up { "over" } else { "well under" },
            c.ceiling / MIB,
        );
    }
    match watch.step(f.used, f.system) {
        Some(Note::OverBegan { used, budget }) => tracing::warn!(
            used_mb = used / MIB,
            budget_mb = budget / MIB,
            "card memory: over-commit, use past the system budget (the excess spills to PC memory)"
        ),
        Some(Note::OverEnded { frames, peak }) => {
            tracing::info!(
                frames,
                peak_mb = peak / MIB,
                "card memory: over-commit ended"
            )
        }
        Some(Note::OthersHold { held, budget }) => tracing::warn!(
            held_mb = held / MIB,
            budget_mb = budget / MIB,
            "card memory: other programs hold about {} MiB of the card (budget fell); closing them gives it back",
            held / MIB
        ),
        Some(Note::OthersLeft) => {
            tracing::info!("card memory: the budget is back (other programs let go)")
        }
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1 << 30;
    const BUDGET: u64 = 7 * GIB; // about what an 8 GB card gets
    fn over() -> u64 {
        share(BUDGET, 90)
    }
    fn mid() -> u64 {
        share(BUDGET, 85)
    } // between leave (82%) and ceiling (88%)
    fn low() -> u64 {
        share(BUDGET, 70)
    }

    #[test]
    fn should_stay_at_zero_when_under_the_ceiling() {
        let mut l = Ladder::default();
        for f in 0..1000 {
            assert_eq!(l.step(f, low(), BUDGET, CEILING_PCT), None);
        }
        assert_eq!(l.level, 0);
    }

    #[test]
    fn should_climb_one_step_then_wait_the_gap() {
        let mut l = Ladder::default();
        assert_eq!(
            l.step(0, over(), BUDGET, CEILING_PCT).map(|c| c.to),
            Some(1)
        );
        for f in 1..CLIMB_GAP {
            assert_eq!(l.step(f, over(), BUDGET, CEILING_PCT), None);
        }
        assert_eq!(
            l.step(CLIMB_GAP, over(), BUDGET, CEILING_PCT).map(|c| c.to),
            Some(2)
        );
    }

    #[test]
    fn should_stop_at_the_top_step() {
        let mut l = Ladder::default();
        for f in 0..100 * CLIMB_GAP {
            l.step(f, over(), BUDGET, CEILING_PCT);
        }
        assert_eq!(l.level, Step::TOP);
        assert_eq!(Step::from_level(l.level), Step::RtAndAniso);
    }

    #[test]
    fn should_hold_between_the_lines_without_swinging() {
        let mut l = Ladder::default();
        l.step(0, over(), BUDGET, CEILING_PCT);
        for f in 1..10_000 {
            assert_eq!(l.step(f, mid(), BUDGET, CEILING_PCT), None);
        }
        assert_eq!(l.level, 1);
    }

    #[test]
    fn should_come_down_only_after_calm_frames_in_a_row() {
        let mut l = Ladder::default();
        l.step(0, over(), BUDGET, CEILING_PCT);
        for f in 1..CALM_FRAMES {
            assert_eq!(l.step(f, low(), BUDGET, CEILING_PCT), None);
        }
        // A frame between the lines resets the count.
        assert_eq!(l.step(CALM_FRAMES, mid(), BUDGET, CEILING_PCT), None);
        for f in 0..CALM_FRAMES - 1 {
            assert_eq!(
                l.step(CALM_FRAMES + 1 + f, low(), BUDGET, CEILING_PCT),
                None
            );
        }
        let c = l.step(2 * CALM_FRAMES, low(), BUDGET, CEILING_PCT).unwrap();
        assert_eq!((c.from, c.to), (1, 0));
    }

    #[test]
    fn should_not_oscillate_on_a_use_bouncing_around_the_ceiling() {
        let mut l = Ladder::default();
        let mut changes = 0;
        for f in 0..3000u64 {
            let used = if f % 2 == 0 { over() } else { mid() };
            if l.step(f, used, BUDGET, CEILING_PCT).is_some() {
                changes += 1;
            }
        }
        // Only climbs (one per gap, up to the top), never a climb-fall pair.
        assert_eq!(changes, Step::TOP);
        assert_eq!(l.level, Step::TOP);
    }

    #[test]
    fn should_ignore_a_frame_without_figures() {
        let mut l = Ladder::default();
        assert_eq!(l.step(0, over(), 0, CEILING_PCT), None);
        assert_eq!(l.level, 0);
    }

    #[test]
    fn should_climb_sooner_with_the_slow_link_ceiling() {
        let used = share(BUDGET, 84);
        let mut fast = Ladder::default();
        let mut slow = Ladder::default();
        assert_eq!(fast.step(0, used, BUDGET, ceiling_pct(false)), None);
        assert!(slow.step(0, used, BUDGET, ceiling_pct(true)).is_some());
    }

    #[test]
    fn should_enable_only_on_amd_and_by_default_only_at_8_5_gib_or_less() {
        assert!(enabled(None, true, 8 * GIB));
        assert!(enabled(None, true, AUTO_BUDGET_MOST));
        assert!(!enabled(None, true, AUTO_BUDGET_MOST + 1));
        assert!(!enabled(None, true, 0));
        assert!(enabled(Some(true), true, 16 * GIB));
        assert!(!enabled(Some(false), true, 8 * GIB));
        assert!(!enabled(Some(true), false, 8 * GIB));
        assert!(!enabled(None, false, 8 * GIB));
    }

    #[test]
    fn should_parse_the_switch() {
        assert_eq!(parse_switch(None), None);
        assert_eq!(parse_switch(Some(" ON ")), Some(true));
        assert_eq!(parse_switch(Some("0")), Some(false));
        assert_eq!(parse_switch(Some("x")), None);
    }

    #[test]
    fn should_never_name_trees_or_foliage_in_a_step() {
        for lvl in 0..=Step::TOP {
            let n = Step::from_level(lvl).name().to_ascii_lowercase();
            for word in ["tree", "foliage", "vegetation", "lod"] {
                assert!(!n.contains(word), "{n}");
            }
        }
    }

    #[test]
    fn should_hold_kept_mips_to_the_guard_floor_at_step_one_and_lift_it_on_the_way_down() {
        let floor = crate::cardmem::GUARD_FLOOR;
        let limit = 2 * GIB;
        let mut l = Ladder::default();
        assert_eq!(kept_limit_at(limit, l.level), limit);
        l.step(0, over(), BUDGET, CEILING_PCT);
        assert!(releases_optional(l.level));
        assert_eq!(kept_limit_at(limit, l.level), floor);
        // A limit already under the floor is left as it is.
        assert_eq!(kept_limit_at(floor / 2, l.level), floor / 2);
        for f in 1..=CALM_FRAMES {
            l.step(f, low(), BUDGET, CEILING_PCT);
        }
        assert_eq!(l.level, 0);
        assert_eq!(kept_limit_at(limit, l.level), limit);
    }

    #[test]
    fn should_save_next_to_nothing_at_step_one_on_an_8_gb_card() {
        // The default ceiling of the kept side (`mips::kept_limit`) for the
        // 8 GB budget: (target / 24) clamped to 128..512 MiB.
        let default_limit = (share(BUDGET, CEILING_PCT) / 24).clamp(128 * MIB, 512 * MIB);
        let saved = default_limit - kept_limit_at(default_limit, 1);
        // Documented in the module's comment: step 1 does not lower the card's
        // use on 8 GB in any way that matters. If this fails because step 1
        // was made to act, update that comment and ESCALERA-8GB.md.
        assert!(saved < 16 * MIB, "saved {} MiB", saved / MIB);
    }

    #[test]
    fn should_keep_step_one_through_higher_steps() {
        for lvl in 1..=Step::TOP {
            assert_eq!(kept_limit_at(4 * GIB, lvl), crate::cardmem::GUARD_FLOOR);
        }
    }

    #[test]
    fn should_connect_only_step_one_and_log_the_rest() {
        assert!(!connected(0));
        assert!(connected(1));
        for lvl in 2..=Step::TOP {
            assert!(!connected(lvl));
        }
    }

    #[test]
    fn should_note_over_commit_begin_and_end_with_its_peak() {
        let mut w = Watch::default();
        assert_eq!(
            w.step(BUDGET + GIB, BUDGET),
            Some(Note::OverBegan {
                used: BUDGET + GIB,
                budget: BUDGET
            })
        );
        assert_eq!(w.step(BUDGET + 2 * GIB, BUDGET), None);
        assert_eq!(
            w.step(low(), BUDGET),
            Some(Note::OverEnded {
                frames: 2,
                peak: 2 * GIB
            })
        );
        assert_eq!(w.step(low(), BUDGET), None);
    }

    #[test]
    fn should_note_others_holding_memory_with_hysteresis() {
        let mut w = Watch::default();
        assert_eq!(w.step(low(), BUDGET), None);
        let fallen = BUDGET - 600 * MIB;
        assert_eq!(
            w.step(low(), fallen),
            Some(Note::OthersHold {
                held: 600 * MIB,
                budget: fallen
            })
        );
        // Partly back, still over the leave line: no note.
        assert_eq!(w.step(low(), BUDGET - 300 * MIB), None);
        assert_eq!(w.step(low(), BUDGET - 100 * MIB), Some(Note::OthersLeft));
    }
}
