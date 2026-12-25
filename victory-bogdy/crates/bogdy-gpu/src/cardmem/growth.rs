//! 3.1 Deluxe: what grows while a session gets slow, and the ordered retreat.
//!
//! Players see the frame rate fall to a third after hours or after a cutscene
//! (#524, #89, #149, #167, #271), and no log so far said which memory had
//! grown by then. Here the title's frames are counted in windows of
//! [`WINDOW_S`] (the base rate: generated frames are not in it) with what each
//! pool holds on the card, the free room of the layer's heaps, what no pool
//! names and the PC's memory the card uses. The memory summary then names what
//! grew most ([`said`]), and a warning is written when the base rate stays at
//! half of the session's first ten minutes for a minute ([`Watch`]), with what
//! grew and what seems to limit. All of that is log only.
//!
//! **The retreat** (`BOGDY_MEMORY_RETREAT=1`, off by default, not measured in
//! play): with the card's use past the system's budget for [`OVER_FOR_S`], one
//! step every [`STEP_EVERY_S`] while it stays past it, in [`STEPS`]' order. No
//! step touches the resolution or the detail of anything.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Instant;

use super::Figures;
use crate::hostmem::{POOLS, Place};

/// A window's seconds; one more than [`GAP`] times as long is a load or a
/// stop, not a slow stretch, and is left out.
const WINDOW_S: f64 = 10.0;
const GAP: f64 = 3.0;
/// The stretch in the world the later ones are measured against.
const FIRST_S: f64 = 600.0;
/// Windows in a row at half the first rate or less for the warning (a minute),
/// and the share of the first rate from which another may be written.
const SLOW_WINDOWS: u32 = 6;
const RECOVERED: f64 = 0.75;
/// The card's busy share from which it is said to be the limit.
const CARD_BUSY: f32 = 90.0;
/// Growth of the PC's memory the card uses that counts as the card spilling.
const SPILL: u64 = 512 << 20;

const OVER_FOR_S: f64 = 30.0;
const STEP_EVERY_S: f64 = 5.0;

/// Past [`POOLS`]: the free room of the layer's heaps, what no pool names, and
/// the PC's memory the card uses.
const FREE: usize = POOLS.len();
const OUTSIDE: usize = POOLS.len() + 1;
const SHARED: usize = POOLS.len() + 2;
const KINDS: usize = POOLS.len() + 3;

/// Bytes by [`POOLS`] on the card, then [`FREE`], [`OUTSIDE`] and [`SHARED`].
type Held = [u64; KINDS];

fn name(kind: usize) -> &'static str {
    match kind {
        FREE => "free room inside the layer's heaps",
        OUTSIDE => "in no pool (driver, pipelines, swap chain, upscaler)",
        SHARED => "the PC's memory used by the card",
        _ => POOLS[kind].name(),
    }
}

fn held_now(used: u64) -> Held {
    let a = crate::hostmem::now();
    let mut held = [0; KINDS];
    for (h, p) in held.iter_mut().zip(&a.pools) {
        *h = p[Place::Card as usize];
    }
    held[FREE] = a.free[Place::Card as usize];
    held[OUTSIDE] = used.saturating_sub(a.total(Place::Card));
    held[SHARED] = crate::host::host().and_then(|h| h.video_memory()).map_or(0, |[_, _, _, shared]| shared);
    held
}

/// What grew most from `from` to `to` and by how much; `None`: nothing did.
fn grew_most(from: &Held, to: &Held) -> Option<(usize, u64)> {
    (0..KINDS)
        .map(|k| (k, to[k].saturating_sub(from[k])))
        .filter(|&(_, grew)| grew >> 20 != 0)
        // (The first of equals: `max_by_key` gives the last.)
        .rev()
        .max_by_key(|&(_, grew)| grew)
}

fn grew_text(from: &Held, to: &Held) -> String {
    grew_most(from, to).map_or_else(|| "nothing".to_owned(), |(k, grew)| format!("{} +{} MB", name(k), grew >> 20))
}

/// What seems to limit the frame rate, from the figures there are: memory
/// past the budget or spilled to the PC's, else the card if it is busy, else
/// the processor or a wait. `busy` in percent, NaN: not known.
fn limit(over_budget: bool, spilled: u64, busy: f32) -> &'static str {
    if over_budget || spilled >= SPILL {
        "memory"
    } else if busy >= CARD_BUSY {
        "the card"
    } else if busy.is_nan() {
        "not known"
    } else {
        "the processor or a wait"
    }
}

/// The windows of the session.
struct Watch {
    /// When the first window in the world ended, and the rates of the first
    /// [`FIRST_S`] from there.
    began: Option<f64>,
    rates: Vec<f64>,
    /// The middle rate of those, once they are over.
    first: Option<f64>,
    /// What growth is measured from: the first window, then the end of the
    /// first [`FIRST_S`].
    from: Held,
    slow: u32,
    warned: bool,
}

impl Watch {
    const NEW: Watch = Watch { began: None, rates: Vec::new(), first: None, from: [0; KINDS], slow: 0, warned: false };

    /// A window that ended at `now` with `rate` frames a second. True: warn.
    fn window(&mut self, now: f64, rate: f64, held: &Held) -> bool {
        let began = *self.began.get_or_insert_with(|| {
            self.from = *held;
            now
        });
        let Some(first) = self.first else {
            self.rates.push(rate);
            if now - began >= FIRST_S {
                self.rates.sort_by(f64::total_cmp);
                self.first = Some(self.rates[self.rates.len() / 2]);
                self.rates = Vec::new();
                self.from = *held;
            }
            return false;
        };
        if rate <= first / 2.0 {
            self.slow += 1;
        } else {
            self.slow = 0;
            self.warned &= rate < first * RECOVERED;
        }
        let warn = self.slow >= SLOW_WINDOWS && !self.warned;
        self.warned |= warn;
        warn
    }
}

/// A step of the retreat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    /// What waits in the layer's hold goes as soon as the card is done with
    /// it. (Lists opened and never sent are given up by the list fence itself
    /// at the pressure level this use has raised by now.)
    Waiting,
    /// Every empty heap on the card goes back.
    EmptyHeaps,
    /// A turn for the compaction, which already works by itself at this use:
    /// the heaps it empties go back in the meantime.
    Compaction,
    /// The kept mip textures, a cache, down to the guard's floor.
    Caches,
}

const STEPS: [Step; 4] = [Step::Waiting, Step::EmptyHeaps, Step::Compaction, Step::Caches];

/// Where the retreat is.
struct Retreat {
    over_since: Option<f64>,
    stepped_at: f64,
    next: usize,
}

impl Retreat {
    const NEW: Retreat = Retreat { over_since: None, stepped_at: 0.0, next: 0 };

    /// The step to take at `now`, if any. `over`: past the system's budget;
    /// `under_target`: back under the layer's target, which ends the retreat
    /// (between the two it stands where it is).
    fn look(&mut self, now: f64, over: bool, under_target: bool) -> Option<Step> {
        if !over {
            self.over_since = None;
            if under_target {
                self.next = 0;
            }
            return None;
        }
        let since = *self.over_since.get_or_insert(now);
        if now - since < OVER_FOR_S || (self.next != 0 && now - self.stepped_at < STEP_EVERY_S) {
            return None;
        }
        let step = STEPS.get(self.next).copied()?;
        self.next += 1;
        self.stepped_at = now;
        Some(step)
    }
}

struct State {
    start: Option<Instant>,
    /// The window under way: since when, and its frames.
    window: (f64, u32),
    rate: f64,
    watch: Watch,
    retreat: Retreat,
}

static STATE: Mutex<State> =
    Mutex::new(State { start: None, window: (0.0, 0), rate: 0.0, watch: Watch::NEW, retreat: Retreat::NEW });

/// [`Step::Caches`] was taken and the retreat is not over.
static CACHES: AtomicBool = AtomicBool::new(false);

/// Whether the kept mip textures are held at the guard's floor by the retreat
/// (`crate::mips` `Store::trim`); never with the switch off.
fn caches_asked() -> bool {
    CACHES.load(Relaxed)
}

/// The most the kept mip textures may take: `limit`, or the guard's floor
/// where that is less and the retreat's last step was taken; and whether it
/// was. For both trims (`crate::mips` `Store::trim`, and `Store::trim_v3`
/// with `BOGDY_CORE_V3`, which still protects what was kept a moment ago).
pub(crate) fn kept_limit(limit: u64) -> (u64, bool) {
    kept_limit_of(limit, caches_asked())
}

fn kept_limit_of(limit: u64, asked: bool) -> (u64, bool) {
    (if asked { limit.min(super::GUARD_FLOOR) } else { limit }, asked)
}

fn retreat_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = super::parse_guard(bogdy_core::switches::var("BOGDY_MEMORY_RETREAT").as_deref()) == Some(true);
        if on {
            tracing::info!(
                "card memory: past the system's budget for {OVER_FOR_S} s, the layer gives back memory in order: what \
                 waits, empty heaps, compaction, kept textures; never resolution (BOGDY_MEMORY_RETREAT=1)"
            );
        }
        on
    })
}

/// One of the title's frames begins, with the card's `figures`.
pub(super) fn tick(figures: Option<Figures>) {
    let Some(f) = figures.filter(|f| f.budget != 0) else { return };
    let Ok(mut s) = STATE.try_lock() else { return };
    let now = s.start.get_or_insert_with(Instant::now).elapsed().as_secs_f64();
    s.window.1 += 1;
    if now - s.window.0 >= WINDOW_S {
        window_ended(&mut s, now, &f);
    }
    if !retreat_on() {
        return;
    }
    let step = s.retreat.look(now, f.over_budget(), f.used <= f.target());
    CACHES.store(s.retreat.next == STEPS.len(), Relaxed);
    drop(s);
    if let Some(step) = step {
        take(step, &f);
    }
}

fn window_ended(s: &mut State, now: f64, f: &Figures) {
    let (since, frames) = std::mem::replace(&mut s.window, (now, 0));
    let long = now - since;
    s.rate = f64::from(frames) / long;
    if long > WINDOW_S * GAP || !crate::heaps::in_world() {
        s.watch.slow = 0;
        return;
    }
    let held = held_now(f.used);
    if s.watch.window(now, s.rate, &held) {
        let from = &s.watch.from;
        let [_, waiting, ..] = crate::host::list_fence_counts();
        tracing::warn!(
            base_fps = format_args!("{:.1}", s.rate),
            first_minutes_fps = format_args!("{:.1}", s.watch.first.unwrap_or_default()),
            limit = limit(f.over_budget(), held[SHARED].saturating_sub(from[SHARED]), crate::overlay::perf::card_busy()),
            grew_most = %grew_text(from, &held),
            card_mb = f.used >> 20,
            budget_mb = f.budget >> 20,
            shared_mb = held[SHARED] >> 20,
            waiting_objects = waiting,
            minutes = format_args!("{:.0}", now / 60.0),
            "card memory: the base frame rate has stayed at half of the session's first ten minutes, or less, for a minute"
        );
    }
}

fn take(step: Step, f: &Figures) {
    let (heaps, bytes) = match step {
        Step::Waiting => {
            crate::host::drain_held();
            (0, 0)
        }
        Step::EmptyHeaps => crate::heaps::shed_empty_card_heaps(),
        // (`tick` holds the cache at the floor from the last step on.)
        Step::Compaction | Step::Caches => (0, 0),
    };
    tracing::warn!(
        ?step,
        card_mb = f.used >> 20,
        budget_mb = f.budget >> 20,
        empty_heaps = heaps,
        empty_heaps_mb = bytes >> 20,
        kept_mb = crate::mips::kept_bytes() >> 20,
        "card memory: past the system's budget, a step of the retreat (BOGDY_MEMORY_RETREAT)"
    );
}

/// For the memory summary: the base rate of the last window, the PC's memory
/// the card uses in bytes, and what grew most since the session's reference.
pub(super) fn said(f: &Figures) -> (f64, u64, String) {
    let s = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let held = held_now(f.used);
    let grew = if s.watch.began.is_some() { grew_text(&s.watch.from, &held) } else { "not in the world yet".to_owned() };
    (s.rate, held[SHARED], grew)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1 << 20;

    /// Ten minutes of windows at `rate`, then where the clock stands.
    fn first_minutes(w: &mut Watch, rate: f64) -> f64 {
        for i in 0..=60 {
            assert!(!w.window(f64::from(i) * WINDOW_S, rate, &[0; KINDS]));
        }
        assert_eq!(w.first, Some(rate));
        FIRST_S
    }

    #[test]
    fn should_warn_once_after_a_minute_at_half_the_first_rate_and_again_only_after_a_recovery() {
        let mut w = Watch::NEW;
        let mut now = first_minutes(&mut w, 40.0);
        let mut run = |w: &mut Watch, rate: f64, windows: u32| {
            (0..windows)
                .filter(|_| {
                    now += WINDOW_S;
                    w.window(now, rate, &[0; KINDS])
                })
                .count()
        };
        assert_eq!(run(&mut w, 21.0, 20), 0, "slower, not half");
        assert_eq!(run(&mut w, 13.0, 5), 0, "50 s");
        assert_eq!(run(&mut w, 38.0, 1), 0);
        assert_eq!(run(&mut w, 13.0, 30), 1, "once");
        assert_eq!(run(&mut w, 25.0, 3), 0);
        assert_eq!(run(&mut w, 13.0, 10), 0, "it had not come back");
        assert_eq!(run(&mut w, 35.0, 1), 0);
        assert_eq!(run(&mut w, 13.0, 10), 1);
    }

    #[test]
    fn should_name_what_grew_most_since_the_first_minutes() {
        let mut from = [100 * MB; KINDS];
        let mut to = from;
        assert_eq!(grew_text(&from, &to), "nothing");
        to[0] += 50 * MB;
        to[OUTSIDE] += 900 * MB;
        from[1] += 2000 * MB;
        assert_eq!(grew_most(&from, &to), Some((OUTSIDE, 900 * MB)));
        assert!(grew_text(&from, &to).ends_with("+900 MB"));
        to[SHARED] += 1000 * MB;
        assert_eq!(grew_text(&from, &to), "the PC's memory used by the card +1000 MB");
        // The growth is measured from the end of the first ten minutes.
        let mut w = Watch::NEW;
        for i in 0..=60u64 {
            w.window(i as f64 * WINDOW_S, 30.0, &[i * MB; KINDS]);
        }
        assert_eq!(w.from, [60 * MB; KINDS]);
    }

    #[test]
    fn should_say_what_limits_from_memory_down() {
        assert_eq!(limit(true, 0, 99.0), "memory");
        assert_eq!(limit(false, SPILL, 50.0), "memory");
        assert_eq!(limit(false, 0, 97.0), "the card");
        assert_eq!(limit(false, 0, 60.0), "the processor or a wait");
        assert_eq!(limit(false, 0, f32::NAN), "not known");
    }

    #[test]
    fn should_retreat_in_order_only_after_thirty_seconds_past_the_budget() {
        let mut r = Retreat::NEW;
        assert_eq!(r.look(0.0, true, false), None);
        assert_eq!(r.look(29.0, true, false), None);
        assert_eq!(r.look(29.5, false, false), None, "back under it: the clock starts again");
        assert_eq!(r.look(30.0, true, false), None);
        assert_eq!(r.look(59.0, true, false), None);
        let taken: Vec<_> = (60..120).filter_map(|t| r.look(f64::from(t), true, false).map(|s| (t, s))).collect();
        assert_eq!(
            taken,
            [(60, Step::Waiting), (65, Step::EmptyHeaps), (70, Step::Compaction), (75, Step::Caches)]
        );
        assert_eq!(r.look(121.0, false, false), None);
        assert_eq!(r.next, STEPS.len(), "under the budget but not the target: the cache stays at its floor");
        assert_eq!(r.look(122.0, false, true), None);
        assert_eq!(r.next, 0);
    }

    #[test]
    fn should_hold_no_cache_back_with_the_switch_unset() {
        assert!(!retreat_on());
        assert!(!caches_asked());
        assert_eq!(kept_limit(2048 * MB), (2048 * MB, false));
    }

    #[test]
    fn should_hold_the_kept_textures_at_the_floor_once_the_last_step_was_taken() {
        assert_eq!(kept_limit_of(2048 * MB, true), (crate::cardmem::GUARD_FLOOR, true));
        assert_eq!(kept_limit_of(100 * MB, true), (100 * MB, true), "never up");
        assert_eq!(kept_limit_of(2048 * MB, false), (2048 * MB, false));
    }
}
