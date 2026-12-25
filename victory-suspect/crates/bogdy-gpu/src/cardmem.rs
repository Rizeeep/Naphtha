//! The card's memory as one budget for the whole layer: what the system
//! allows, what the layer aims to stay under, and what each pool may be
//! asked to give up for it.
//!
//! The system accounts a budget of the card's own memory to the process and
//! does not refuse what goes past it: it moves the excess to the PC's
//! memory, the card then reads it from there, and frames take seconds until
//! the device is removed (two release runs on a card with a budget of
//! 7.1 GB, as a Series S: 11.8 and 13.6 GB in use at the removal). Nothing
//! of the title's sizes itself by the host's card (its budgets are constants
//! by console), so the bound is the layer's to keep. `crate::hostmem` is
//! the account of what each pool holds; this module is what is done with it.
//!
//! **The figures.** The system's budget and use ([`figures`]) are asked once
//! a frame and held: every reader in a frame goes by the same figures, and
//! a copy made on a title thread costs no call into the system. The launch
//! may name a lower budget (`bogdy run --card-budget`, [`ask`]): for a
//! card other programs share, and for a run on a large card that is to
//! behave as a small one.
//!
//! **The target** is the budget less a margin ([`Figures::target`]): the
//! system's budget moves by hundreds of MB while a title runs, and what no
//! pool names (the runtime's and the driver's own) grows with it. The layer
//! aims to keep the use at or under the target.
//!
//! **The classes.** A pool is of one class ([`Class`]), which says what is
//! done with it when the use nears the target, in this order:
//! - a cache is dropped (the kept mip textures, `crate::mips` `Store::trim`;
//!   free space of the layer's heaps);
//! - what can be placed in the PC's memory instead is placed there
//!   ([`may_place`], asked when a copy is made);
//! - the title's own demand is left to the title, which bounds it by its
//!   stream budget: that budget stepped down while the world ran had the
//!   title retry refused loads tens of thousands of times a frame and shed
//!   slowly, so nothing here moves it; the player can ask for coarser
//!   streamed textures (the texture detail, [`ask_texture_drop`]), and the
//!   streaming pressure ([`Pressure`]) thins far textures first while the
//!   pool refuses or the card is past its target, which the title then
//!   streams by its own level choice;
//! - the rest is required and is never refused.
//!
//! What was given up is counted in every build and said with the account's
//! line ([`line`]).

use std::sync::{Mutex, OnceLock};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use crate::hostmem::Pool;

pub(crate) mod placeline;
mod observed;
pub use observed::observe_settings;
pub(crate) use observed::observe_adapter;

/// What may be done with a pool's memory when the use nears the target
/// (module comment), in the order it is done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum Class {
    /// Held to save work, made again from what the title or the layer still
    /// has: dropped first.
    Cache = 0,
    /// On the card for speed, with a variant in the PC's memory.
    Placeable,
    /// What the title streams, bounded by its own stream budget.
    TitleDemand,
    /// What the title's frame cannot do without.
    Required,
}

/// Every class, in [`Class`]'s order, with its name in the line.
pub(crate) const CLASSES: [(Class, &str); 4] = [
    (Class::Cache, "cache"),
    (Class::Placeable, "placeable"),
    (Class::TitleDemand, "the title's streaming"),
    (Class::Required, "required"),
];

/// The class of `pool`'s memory on the card. The streamed textures are two
/// classes in one pool: the kept ones are a cache, counted apart by the
/// caller (`crate::mips::kept_bytes`).
pub(crate) fn class(pool: Pool) -> Class {
    match pool {
        Pool::Streamed | Pool::Geometry => Class::TitleDemand,
        Pool::Copies | Pool::Bind => Class::Placeable,
        Pool::Textures
        | Pool::FedHeap
        | Pool::RayTracing
        | Pool::FrameGen
        | Pool::Sharpen
        | Pool::RayReconstruction
        | Pool::Upload
        | Pool::ReadBack
        | Pool::Diagnostics
        | Pool::AliasPool => Class::Required,
    }
}

/// The budget the launch asked for, in bytes; 0: the system's.
static ASKED: AtomicU64 = AtomicU64::new(0);

/// The launch names a budget of the card's memory (`bogdy run
/// --card-budget`), in bytes: it takes the place of the system's where it
/// is lower. Call before the title runs.
pub fn ask(budget: Option<u64>) {
    ASKED.store(budget.unwrap_or(0), Relaxed);
    if let Some(b) = budget {
        tracing::info!("card memory: budget {} MB (--card-budget); the lower of it and the system's holds", b >> 20);
    }
    say_memory_fixes();
    say_mem8_switches();
}

/// The card's memory as the layer goes by it, in bytes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Figures {
    /// The budget: the system's, or the launch's where that is lower.
    pub(crate) budget: u64,
    /// The system's own budget.
    pub(crate) system: u64,
    /// The card's own memory in use, by the system's count.
    pub(crate) used: u64,
}

impl Figures {
    /// What the layer aims to stay under: the budget less a thirty-second
    /// of it, at least [`MARGIN_LEAST`].
    /// (upstream PR #5691.)
    pub(crate) fn target(&self) -> u64 {
        // The launcher's texture room (SUSPECT_VRAM_TARGET_PCT, held at 88% with
        // the guard on); unset, upstream's target.
        let asked = target_percent().map(|pct| if guard_on() { pct.min(GUARD_TARGET_MOST) } else { pct });
        self.target_at(asked)
    }

    /// [`Self::target`] with the share of the budget asked for (none: upstream's margin alone).
    pub(crate) fn target_at(&self, share: Option<u64>) -> u64 {
        let target = self.budget.saturating_sub((self.budget / 32).max(MARGIN_LEAST));
        match share {
            Some(pct) => target.min(self.budget / 100 * pct),
            None => target,
        }
    }

    /// Respect a lower launch budget. A zero DXGI budget gives no usable limit.
    pub(crate) fn over_budget(&self) -> bool {
        self.budget != 0 && self.used > self.budget
    }

    /// Adapted from Testgithub-cpu's VODKA #1377. Keep the nearest band
    /// whole within the margin. Sustained overruns can reach level 4
    /// even without refusals (VGLALALA's vodka-rdna 9cd83d07).
    #[cfg(test)]
    fn pressure_floor(&self) -> u32 {
        self.pressure_floor_with(card_presses(self, 0, false))
    }

    /// [`Self::pressure_floor`] where `presses` says whether the card's use
    /// presses ([`card_presses`], with the VRAM guard's room and line).
    fn pressure_floor_with(&self, presses: bool) -> u32 {
        if self.over_budget() {
            MOST_PRESSURE
        } else if presses {
            CARD_OVER_MOST
        } else {
            0
        }
    }

    /// The free space the streamed textures' heaps are held at while the
    /// use is near the target (`crate::mips` `Store::trim`): what the
    /// textures of the next frames take with no heap made. A sixteenth of
    /// the budget, between [`RESERVE_LEAST`] and [`RESERVE_MOST`].
    pub(crate) fn reserve(&self) -> u64 {
        (self.budget / 16).clamp(RESERVE_LEAST, RESERVE_MOST)
    }
}

/// The least margin between the budget and the target. (A sixteenth of the
/// budget, at least 256 MB, held a 6 GB card at 4.7-4.8 GB of a budget of
/// 5226 MB that never moved, with streamed textures thinned for want of
/// room.)
/// (upstream PR #5691.)
const MARGIN_LEAST: u64 = 160 << 20;
/// The bounds of [`Figures::reserve`].
const RESERVE_LEAST: u64 = 256 << 20;
const RESERVE_MOST: u64 = 1 << 30;

/// How long figures are held when no frame begins (a load).
const HELD: Duration = Duration::from_millis(50);

/// The last look at the system: the frame and the time of it, what it
/// gave, and the published texture and copy heap bytes then.
#[derive(Clone, Copy, Default)]
struct Look {
    frame: u64,
    at: Option<Instant>,
    figures: Option<Figures>,
    heaps: u64,
    slabs: u64,
    placed: u64,
    over_since: Option<u64>,
}

static LOOK: Mutex<Look> = Mutex::new(Look {
    frame: 0, at: None, figures: None, heaps: 0, slabs: 0, placed: 0, over_since: None,
});

/// The figures of this frame and the streamed textures' heaps' bytes at the
/// look that gave them, plus copies admitted since. Ask the system on the
/// first call of a frame and after [`HELD`] where none begins.
fn look() -> Look {
    let mut l = LOOK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    refresh_look(&mut l);
    *l
}

fn refresh_look(l: &mut Look) {
    let frame = crate::frame::current();
    if l.at.is_some_and(|at| l.frame == frame && at.elapsed() < HELD) {
        return;
    }
    // Only published slabs may be absorbed by this sample. Reservations
    // still in CreateHeap remain charged across a frame boundary.
    l.slabs = crate::ownedslab::stats().1;
    l.record(frame, fresh_figures());
    l.heaps = crate::texheap::bytes().map_or(0, |[heaps, _]| heaps);
    l.placed = 0;
    l.at = Some(Instant::now());
    add(LOOKS, 1);
    if pressure_figures(l.figures).is_some_and(|f| f.used > f.target()) {
        add(LOOKS_OVER, 1);
    }
}

/// A zero budget gives no pressure signal. Keep the raw sample for accounting.
/// (VODKA 19c68e6.)
pub(crate) fn pressure_figures(card: Option<Figures>) -> Option<Figures> {
    card.filter(|f| f.budget != 0)
}

/// The system's local-memory budget as limited by the launch setting.
pub(crate) fn effective_budget(system: u64) -> u64 {
    capped_budget(system, ASKED.load(Relaxed))
}

fn capped_budget(system: u64, asked: u64) -> u64 {
    if asked == 0 { system } else { system.min(asked) }
}

/// Sample after a large allocation without resetting this frame's placement accounting.
pub(crate) fn fresh_figures() -> Option<Figures> {
    crate::host::host().and_then(|h| h.video_memory()).map(|[system, used, ..]| Figures {
        budget: effective_budget(system),
        system,
        used,
    })
}

/// The card's memory as the layer goes by it this frame; `None`: the
/// system reports no figures.
pub(crate) fn figures() -> Option<Figures> {
    look().figures
}

/// The texture detail the player asked for (`bogdy_game` `settings.rs`
/// `Target::TextureDetail`): how many levels below the title's choice every
/// streamed texture is asked for, 0 to 2. The title's own band choice is
/// replaced whole by one that takes this many bands off its answer
/// (`apps/bogdy` `hooks.rs` `stream_band`); the title then drops the
/// levels through its own jobs and sets its own views. Textures loaded
/// whole with their resource have no bands and keep every level.
static TEXTURE_DROP: AtomicU64 = AtomicU64::new(0);

/// Whether the title's band choice is the layer's (`stream_band` placed).
static TEXTURE_DROP_PLACED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The player's texture detail: `levels` below the title's choice.
pub fn ask_texture_drop(levels: u32) {
    let levels = levels.min(MOST_TEXTURE_DROP);
    if TEXTURE_DROP.swap(u64::from(levels), Relaxed) != u64::from(levels) {
        tracing::info!("card memory: streamed textures {levels} levels below the title's choice");
    }
}

/// The most levels [`ask_texture_drop`] takes: the bands are four, and the
/// coarsest stays.
const MOST_TEXTURE_DROP: u32 = 2;

/// The levels below the title's choice; read at every band the title
/// chooses.
pub fn texture_drop() -> u32 {
    TEXTURE_DROP.load(Relaxed) as u32
}

/// The levels below the title's choice for a texture the title put in
/// `band` (0 the coarsest, 3 the finest and nearest): the player's texture
/// detail, or the streaming pressure's where that asks for more
/// ([`Pressure`]). Called at every band the title chooses; the pressure is
/// stepped by the frame ([`pressure_tick`]), not here: the title chooses
/// bands only when it looks at a texture again, which may be seldom.
/// (upstream PR #5691.)
pub fn band_drop(band: u32) -> u32 {
    BAND_CALLS.fetch_add(1, Relaxed);
    texture_drop().max(adaptive_drop(pressure_level(), band))
}

/// Bands chosen since the start, for the pressure's periodic line.
static BAND_CALLS: AtomicU64 = AtomicU64::new(0);

/// The levels the streaming pressure `level` takes off a texture in `band`:
/// the farthest bands first, the nearest last, so what is in front of the
/// camera keeps its detail longest.
///
/// Each step changes the request by at most one mip per band. The
/// stream_band hook saturates at band 0. Only emergency pressure takes
/// two mips off band 3 (#1905).
/// (upstream PR #5691.)
pub(crate) fn adaptive_drop(level: u32, band: u32) -> u32 {
    const DROPS: [[u32; 4]; MOST_PRESSURE as usize + 1] = [
        [0, 0, 0, 0],
        [1, 1, 0, 0],
        [2, 1, 1, 0],
        [3, 2, 1, 1],
        [3, 2, 2, 2],
    ];
    DROPS[level.min(MOST_PRESSURE) as usize][band.min(3) as usize]
}

/// The streaming pressure: how far the streamed textures are thinned below
/// the title's choice, by distance ([`adaptive_drop`]), so the title's
/// streamed pool and the card hold what is near and needed now.
///
/// The title's streaming is sized for a console's memory. On a small card
/// its pool fills, and the title then retries the loads refused at the
/// pool's budget without end: tens of millions of refusals a minute, each
/// under its pager's lock, the CPU spent on them and the refused models
/// (roads, faces) and their lighting left out (#3080). Thinning far textures
/// gives that room back to what is near, which the title then streams by its
/// own jobs; its own priorities and prefetch by motion stay its own.
///
/// Stepped once a frame: up one level after [`RAISE_FRAMES`] frames in a row
/// with refusals the elastic budget cannot absorb or below the card's
/// [pressure floor](Figures::pressure_floor). Down one after a calm of
/// [`LOWER_FRAMES`] frames without uncovered refusals above the card's
/// floor. A pool at least 90% full needs a valid card sample at or below
/// target to recover (VODKA's rule; here only with
/// `SUSPECT_PRESSURE_FULL_POOL_CALM=0`, see below). The calm doubles when a
/// lowering is undone soon after
/// ([`BOUNCE_FRAMES`]), up to [`MOST_BOUNCES`] doublings. A card with room
/// stays at level 0: nothing changes there.
///
/// The title keeps its streamed pool full as a cache, so a full pool that
/// takes what it asks is calm ([`full_pool_calm`], LARP PR #6865). Before,
/// a pool at nine tenths of its budget held the level too: after a burst of
/// loads the far textures stayed thinned for as long as the pool stayed
/// full, which it does while driving (`SUSPECT_PRESSURE_FULL_POOL_CALM=0`
/// gives VODKA 0.8.1's rule instead: a full pool recovers only when a valid
/// card sample is at or below its target).
/// (upstream PR #5691.)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Pressure {
    pub(crate) level: u32,
    /// Frames in a row under pressure, and calm.
    hot: u32,
    calm: u32,
    /// Lowerings undone soon after, which lengthen the calm asked for.
    bounces: u32,
    /// Frames since the last lowering (saturating).
    since_lower: u32,
    /// A full pool holds the level unless the card is known at or below its
    /// target, as VODKA 0.8.1 does (`SUSPECT_PRESSURE_FULL_POOL_CALM=0`).
    pub(crate) full_holds: bool,
    /// Frames with far textures thinned, the pool at nine tenths of its
    /// budget or more and nothing else pressing or holding: counted calm,
    /// or held with [`Self::full_holds`]. Taken by the summary.
    pub(crate) full_frames: u64,
}

/// One frame's figures for [`Pressure::step`].
/// (upstream PR #5691.)
#[derive(Debug, Clone, Copy)]
pub(crate) struct Sample {
    /// Refusals remaining after accounting for an increase in the pool budget.
    pub(crate) refused: u64,
    /// The pool's use in thousandths of its budget.
    pub(crate) pool_milli: u64,
    /// None without a usable budget. Only Some(0) confirms room to recover.
    pub(crate) card_floor: Option<u32>,
}

pub(crate) const MOST_PRESSURE: u32 = 4;
/// The most the card past its target but within budget asks for (the
/// nearest band stays whole).
const CARD_OVER_MOST: u32 = 2;
const RAISE_FRAMES: u32 = 8;
const LOWER_FRAMES: u32 = 150;
const BOUNCE_FRAMES: u32 = 300;
const MOST_BOUNCES: u32 = 3;

impl Default for Pressure {
    fn default() -> Self {
        Self::NEW
    }
}

impl Pressure {
    /// At level 0, with no lowering behind it.
    const NEW: Pressure =
        Pressure { level: 0, hot: 0, calm: 0, bounces: 0, since_lower: u32::MAX, full_holds: false, full_frames: 0 };

    /// Steps by one frame's figures; the new level if it changed.
    pub(crate) fn step(&mut self, s: Sample) -> Option<u32> {
        self.since_lower = self.since_lower.saturating_add(1);
        // Use the same floor for raising and recovery. A return to the
        // margin allows levels 4 and 3 to unwind while still holding 2.
        let floor = if s.refused > 0 { MOST_PRESSURE } else { s.card_floor.unwrap_or(0) };
        if self.level < floor {
            self.calm = 0;
            self.hot += 1;
            if self.hot >= RAISE_FRAMES {
                self.hot = 0;
                if self.since_lower <= BOUNCE_FRAMES {
                    self.bounces = (self.bounces + 1).min(MOST_BOUNCES);
                }
                self.level += 1;
                return Some(self.level);
            }
            return None;
        }
        self.hot = 0;
        // The card holds what it raised to: its floor, not below it.
        let card_holds = self.level == floor;
        // Full but taking what it asks: calm. Held (`full_holds`) as VODKA
        // 0.8.1 does: a full pool recovers only on a valid card sample at or
        // below its target (`card_floor == Some(0)`).
        let full = s.pool_milli >= 900 && !card_holds && self.level > 0;
        self.full_frames = self.full_frames.saturating_add(u64::from(full));
        if card_holds || (full && self.full_holds && s.card_floor != Some(0)) {
            self.calm = 0;
            return None;
        }
        self.calm += 1;
        if self.level > 0 && self.calm >= LOWER_FRAMES << self.bounces {
            self.calm = 0;
            self.level -= 1;
            self.since_lower = 0;
            if self.level == 0 {
                self.bounces = self.bounces.saturating_sub(1);
            }
            return Some(self.level);
        }
        None
    }
}

/// [`Pressure::level`], read at every band.
static PRESSURE_LEVEL: AtomicU64 = AtomicU64::new(0);
/// Whether the pressure thins textures (the player's `texture_thinning`).
static THINNING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Lets the pressure thin far textures, or not: the level is still told in
/// the log, and nothing the player chose changes.
pub fn ask_thinning(on: bool) {
    THINNING.store(on, Relaxed);
}
/// The frame the pressure was last stepped in.
static PRESSURE_FRAME: AtomicU64 = AtomicU64::new(u64::MAX);
/// The pressure, cumulative refusal counts and observations since the last summary.
static PRESSURE: Mutex<(Pressure, Refusals, BudgetWindow)> =
    Mutex::new((Pressure::NEW, Refusals { budget: 0, space: 0 }, BudgetWindow::EMPTY));

/// A brief spike or budget cut can be gone by the next summary (#1236, #1239).
/// Adapted from hodenbaer's BOGDY #1201 (1d8e69f1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BudgetWindow {
    world: observed::Window,
    samples: u64,
    over_target: u64,
    at_budget: u64,
    min_headroom_mb: Option<i64>,
    refused: u64,
}

impl BudgetWindow {
    const EMPTY: Self = Self { world: observed::Window::EMPTY, samples: 0, over_target: 0, at_budget: 0, min_headroom_mb: None, refused: 0 };

    fn observe(&mut self, frame: u64, card: Option<Figures>, refused: u64) -> Option<(Figures, Self)> {
        // Count all pool refusals, including ones the elastic budget can absorb.
        // Keep the interval if DXGI has no usable budget on the summary frame.
        self.refused = self.refused.saturating_add(refused);
        let f = card.filter(|f| f.budget != 0)?;
        self.samples += 1;
        self.over_target += u64::from(f.used > f.target());
        self.at_budget += u64::from(f.used >= f.budget);
        // Pair usage with this sample's effective budget. Subtract before
        // rounding down to MiB so even a one-byte overrun stays negative.
        let room = ((i128::from(f.budget) - i128::from(f.used)) >> 20) as i64;
        self.min_headroom_mb = Some(self.min_headroom_mb.map_or(room, |min| min.min(room)));
        frame.is_multiple_of(SUMMARY_FRAMES).then(|| (f, std::mem::replace(self, Self::EMPTY)))
    }
}

#[derive(Default)]
struct Refusals {
    budget: u64,
    space: u64,
}

impl Refusals {
    // The same budget delta drives the elastic step and its pressure decision.
    fn sample(&mut self, budget: u64, space: u64) -> Self {
        let delta = Self { budget: budget.saturating_sub(self.budget), space: space.saturating_sub(self.space) };
        *self = Self { budget, space };
        delta
    }
}

/// A budget refusal while the pool is growing can be retried with more room.
/// An allocation that did not fit the arena still needs relief. Use the actual
/// increase, including the last step to the ceiling (adapted from Ki4o112's
/// BOGDY #1174 and #1199 for #962).
fn shortage(refused: u64, space: u64, budget: u64, next_budget: Option<u64>) -> u64 {
    if next_budget.is_some_and(|next| next > budget) { space } else { refused }
}

/// Steps the pressure once for the title's frame `frame`; called as the
/// frame begins (`crate::frame`). A second call for the same frame does
/// nothing.
/// (upstream PR #5691: compaction cadence hook.)
pub(crate) fn pressure_tick(frame: u64) {
    let last = PRESSURE_FRAME.load(Relaxed);
    if last == frame || PRESSURE_FRAME.compare_exchange(last, frame, Relaxed, Relaxed).is_err() {
        return;
    }
    let card = figures();
    crate::vramzones::tick(card.map(|f| (f.used, f.system)));
    // Only this function accesses PRESSURE, always by try_lock. Serialize
    // the sample and elastic step so two ticks cannot consume the same event.
    let Ok(mut g) = PRESSURE.try_lock() else { return };
    let Some((budget_total, space_total, used, budget)) = crate::pager::pressure_sample() else { return };
    let (p, seen, window) = &mut *g;
    let delta = seen.sample(budget_total, space_total);
    let refused = delta.budget.saturating_add(delta.space);
    // No budget from the system is no sign of a full card: the pool keeps its
    // size and counts real refusals (VODKA 19c68e6).
    let valid_card = pressure_figures(card);
    let next_budget = valid_card
        .and_then(|f| crate::pager::elastic_tick(f.used, texture_heap_room(), f.target(), delta.budget));
    let card_floor = valid_card.map(|f| {
        f.pressure_floor_with(card_presses(&f, texture_heap_room(), guard_on() && !pressure_at_target()))
    });
    let pool_milli = if budget == 0 { 0 } else { (u128::from(used) * 1000 / u128::from(budget)) as u64 };
    let shortage = shortage(refused, delta.space, budget, next_budget);
    p.full_holds = !full_pool_calm();
    if let Some(level) = p.step(Sample { refused: shortage, pool_milli, card_floor }) {
        PRESSURE_LEVEL.store(u64::from(level), Relaxed);
        tracing::info!(
            level,
            pool_mb = used >> 20,
            budget_mb = budget >> 20,
            refused,
            shortage,
            card_over = card_floor.is_some_and(|floor| floor != 0),
            card_over_budget = card_floor == Some(MOST_PRESSURE),
            "streaming pressure: far streamed textures thinned to level {level} of {MOST_PRESSURE} (0: as the title \
             chooses); the nearest keep their detail longest"
        );
    }
    if let Some(f) = card {
        window.world.sample(f, p.level);
    }
    if let Some((f, interval)) = window.observe(frame, card, refused) {
        let level = p.level;
        let full_pool_frames = std::mem::take(&mut p.full_frames);
        drop(g);
        interval.world.publish();
        summary(level, full_pool_frames, used, budget, refused, f, interval);
        mem8_line(frame, f, interval, used, budget, budget_total, space_total);
    }
}

// ---------------------------------------------------------------------------
// The 8 GB levers of v1.0.1: their switches said once at the start, and one
// line beside each summary with the figures an A/B of them is judged by.

/// `SUSPECT_DSTORAGE_IO_HINT` as the storage workers (`bogdy_hle` dstorage) and
/// the start line read it: opt-in, never under Wine (which maps the hint to
/// nothing useful).
pub fn storage_io_hint() -> bool {
    crate::perf_flags::opt_in_env("SUSPECT_DSTORAGE_IO_HINT") && !crate::host::on_wine()
}

/// `SUSPECT_DSTORAGE_FEW_WORKERS` as the storage workers and the start line read it.
pub fn storage_few_workers() -> bool {
    crate::perf_flags::opt_in_env("SUSPECT_DSTORAGE_FEW_WORKERS")
}

/// The storage workers' I/O priority counts since the start ([`storage_counts`]):
/// handles hinted low, hints refused, reads at low and at normal priority.
static STORAGE_COUNTS: std::sync::OnceLock<fn() -> [u64; 4]> = std::sync::OnceLock::new();

/// The storage workers (`bogdy_hle` dstorage) give the 8 GB line their counts.
pub fn storage_counts(counts: fn() -> [u64; 4]) {
    let _ = STORAGE_COUNTS.set(counts);
}

/// The 8 GB levers' effective values, one line at the start ([`ask`]).
fn say_mem8_switches() {
    tracing::info!(
        stream_budget_fifths = crate::pager::stream_budget_fifths(),
        compact_tight_pct = crate::mips::compact_tight_pct().unwrap_or(0),
        kept_mips_tight = crate::mips::kept_mips_tight(),
        upload_spares_two = crate::heaps::upload_spares_two(),
        dstorage_few_workers = storage_few_workers(),
        dstorage_io_hint = storage_io_hint(),
        rt_sanitize = crate::rt::sanitize(),
        "8 GB levers: SUSPECT_STREAM_BUDGET_FIFTHS, SUSPECT_COMPACT_TIGHT (percent, 0: off), SUSPECT_KEPT_MIPS_TIGHT, \
         SUSPECT_UPLOAD_SPARES_TWO, SUSPECT_DSTORAGE_FEW_WORKERS, SUSPECT_DSTORAGE_IO_HINT (off by default, for an A/B); \
         SUSPECT_RT_SANITIZE (on by default)"
    );
}

/// What the last 8 GB line counted from, since the start: the frame, refusals for the
/// budget and for room, mip copies, the ray-tracing checks ([`crate::rt::sanitize_counts`])
/// and the storage counts ([`storage_counts`]).
static MEM8_LAST: Mutex<[u64; 13]> = Mutex::new([0; 13]);

/// The 8 GB line, beside each [`summary`]: the window's frames, loads the title's streamed
/// pool refused (for its budget and for room) and mip copies, each a frame; the card's use
/// against its budget and target and the least room seen; the pool against its budget and
/// the category target; the kept ceiling and the compaction's moves; the bottom levels'
/// checks; the storage reads at each priority. Every switch's value is in the start line.
fn mem8_line(frame: u64, f: Figures, interval: BudgetWindow, pool: u64, pool_budget: u64, refused: u64, space: u64) {
    let rt = crate::rt::sanitize_counts();
    let storage = STORAGE_COUNTS.get().map_or([0; 4], |counts| counts());
    let now = [
        frame,
        refused,
        space,
        crate::mips::mip_copies_total(),
        rt[0],
        rt[1],
        rt[2],
        rt[3],
        rt[4],
        storage[0],
        storage[1],
        storage[2],
        storage[3],
    ];
    let before = std::mem::replace(&mut *MEM8_LAST.lock().unwrap_or_else(std::sync::PoisonError::into_inner), now);
    let d: [u64; 13] = std::array::from_fn(|i| now[i].saturating_sub(before[i]));
    let frames = d[0].max(1);
    let per_frame = |n: u64| format!("{:.2}", n as f64 / frames as f64);
    let mb = |b: u64| b >> 20;
    tracing::info!(
        frames = d[0],
        refused_budget_per_frame = %per_frame(d[1]),
        refused_room_per_frame = %per_frame(d[2]),
        mip_copies_per_frame = %per_frame(d[3]),
        card_mb = mb(f.used),
        budget_mb = mb(f.budget),
        target_mb = mb(f.target()),
        min_headroom_mb = interval.min_headroom_mb,
        over_target_samples = interval.over_target,
        pool_mb = mb(pool),
        pool_budget_mb = mb(pool_budget),
        category_target_mb = mb(crate::pager::category_target()),
        kept_ceiling_mb = mb(crate::mips::kept_limit_now()),
        compaction_moved_total = crate::mips::compacted()[0],
        rt_vertices_checked = d[4],
        rt_triangles_checked = d[5],
        rt_kept_from_update = d[6],
        rt_updates_rebuilt = d[7],
        rt_rebuilt_with_own_scratch = d[8],
        io_hints_refused_total = storage[1],
        io_reads_low = d[11],
        io_reads_normal = d[12],
        "8 GB check (since the last one, _total: since the start; compare runs with each lever on and off)"
    );
}

/// `SUSPECT_PRESSURE_FULL_POOL_CALM` (default on; `0` or `off`: as before):
/// a frame with the title's streamed pool full, no refusal left and the
/// card under its target counts toward the calm that lowers the pressure
/// ([`Pressure`], LARP PR #6865). It only lowers a thinning already made:
/// far textures get their detail back after the calm instead of staying
/// thinned while the pool stays full. Refusals and the card past its
/// target raise and hold as before.
pub(crate) fn full_pool_calm() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| crate::perf_flags::default_on("SUSPECT_PRESSURE_FULL_POOL_CALM"))
}

/// The v1.0.1 memory fixes, each with its own switch, said once at the
/// start ([`ask`]).
fn say_memory_fixes() {
    tracing::info!(
        full_pool_calm = full_pool_calm(),
        kept_mips_scaled = crate::mips::kept_scaled(),
        tex_retry = crate::texevents::tex_retry(),
        "card memory fixes: a full streamed pool counts as calm and lets far textures sharpen again \
         (SUSPECT_PRESSURE_FULL_POOL_CALM); the kept mip ceiling grows on a card of more than 12 GiB of target \
         with 30 GiB of RAM and room in it (SUSPECT_KEPT_MIPS_SCALED); a texture the card had no memory for is \
         tried again, 3 times at most (SUSPECT_TEX_RETRY)"
    );
}

/// Whether the card's use presses the streaming pressure. With the
/// VRAM guard on: the free room of the texture heaps, where the next
/// textures go, is not counted as used, and the line is the guard's enter
/// line (90%) where the target is lower. At the 88% target a 16 GB card
/// thinned far and middle textures (level 2) with the title's pool at 40%
/// of its budget: they sharpened in front of the player.
/// A budget of 0 (the system gives none) presses nothing.
fn card_presses(f: &Figures, room: u64, guarded: bool) -> bool {
    if f.budget == 0 {
        return false;
    }
    if !guarded {
        return f.used > f.target();
    }
    f.used.saturating_sub(room) > f.target().max(f.budget / 100 * GUARD_ENTER_PCT)
}

/// `SUSPECT_PRESSURE_AT_TARGET=1`: the card presses past the target, as before
/// V2.3.
fn pressure_at_target() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("SUSPECT_PRESSURE_AT_TARGET").is_ok_and(|v| v.trim() == "1"))
}

/// Free space in the texture heaps the pool's next textures are placed in,
/// less one heap (the allocator keeps one empty): room under the card's
/// target for the elastic budget (`crate::pager`).
/// (upstream PR #5691.)
fn texture_heap_room() -> u64 {
    crate::texheap::bytes().map_or(0, |[heaps, taken]| {
        heaps.saturating_sub(taken).saturating_sub(crate::texheap::block())
    })
}

/// Frames between two [`summary`] lines (about half a minute at 30).
const SUMMARY_FRAMES: u64 = 900;

// Adapted from readmet3xt-lab/Beer-by-Foxhound 8605958 (GPL-3.0-or-later).
// Sample only for the periodic summary. Missing counters must not look like
// zero headroom when a query is unsupported.
#[cfg(windows)]
fn host_memory_mb() -> [Option<u64>; 4] {
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    let mut process = PROCESS_MEMORY_COUNTERS {
        cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        ..Default::default()
    };
    let mut system = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    // SAFETY: our current process and two writable structures of the declared sizes.
    let process_ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut process, process.cb) } != 0;
    // SAFETY: dwLength names the size of the provided output structure.
    let system_ok = unsafe { GlobalMemoryStatusEx(&mut system) } != 0;
    [
        process_ok.then_some(process.WorkingSetSize as u64 >> 20),
        process_ok.then_some(process.PagefileUsage as u64 >> 20),
        system_ok.then_some(system.ullAvailPhys >> 20),
        system_ok.then_some(system.ullAvailPageFile >> 20),
    ]
}

// Includes holes and retained capacity. This is neither a placement limit
// nor a pressure input. Keep this out of refresh_look and the LOOK lock.
fn pool_free_mb(pools: crate::texheap::PoolBytes) -> [u64; 5] {
    pools.map(|[heap, taken]| heap.saturating_sub(taken) >> 20)
}

/// The card's memory in one line, in every build: the use against the
/// budget and target, the streamed textures' heaps and what they hold, the
/// compaction (`crate::mips` `compact`), the pool and the pressure. The
/// figures a run on a small card is judged by.
/// (upstream #5691.)
fn summary(level: u32, full_pool_frames: u64, pool: u64, pool_budget: u64, refused: u64, f: Figures, interval: BudgetWindow) {
    let mb = |b: u64| b >> 20;
    let (heaps, taken, pool_free_mb) = crate::texheap::block_usage()
        .map_or((0, 0, None), |([_, pooled, all, taken], pools)| {
            (pooled, taken.saturating_sub(all.saturating_sub(pooled)), Some(pool_free_mb(pools)))
        });
    let [moved, moved_bytes, dropped, no_room] = crate::mips::compacted();
    let [kept_reused, kept_missed, kept_gone, kept_held] = crate::mips::kept_counts();
    let a = crate::hostmem::now();
    let pools = a
        .largest(crate::hostmem::Place::Card)
        .iter()
        .map(|(pool, bytes)| format!("{pool:?} {}", mb(*bytes)))
        .collect::<Vec<_>>()
        .join(", ");
    let free = mb(a.free[crate::hostmem::Place::Card as usize]);
    let [placed_card_free_mb, placed_fixed_tiles_free_mb, placed_geometry_tiles_free_mb] =
        crate::heaps::card_free_mb();
    let (slab_live, slab_kept) = crate::ownedslab::stats();
    let rt = crate::rt::memory();
    #[cfg(windows)]
    let [ram_mb, committed_mb, pc_ram_free_mb, pc_commit_free_mb] = host_memory_mb();
    #[cfg(not(windows))]
    let [ram_mb, committed_mb, pc_ram_free_mb, pc_commit_free_mb] = [None::<u64>; 4];
    tracing::info!(
        pools = %pools,
        ram_mb,
        committed_mb,
        pc_ram_free_mb,
        pc_commit_free_mb,
        free_in_layer_heaps_mb = free,
        placed_card_free_mb,
        placed_fixed_tiles_free_mb,
        placed_geometry_tiles_free_mb,
        pool_free_mb = ?pool_free_mb,
        pool_order = "medium,targets,4KiB,large,huge",
        card_mb = mb(f.used),
        budget_mb = mb(f.budget),
        target_mb = mb(f.target()),
        budget_samples = interval.samples,
        over_target_samples = interval.over_target,
        at_budget_samples = interval.at_budget,
        min_headroom_mb = interval.min_headroom_mb,
        window_refused = interval.refused,
        heaps_mb = mb(heaps),
        taken_mb = mb(taken),
        kept_mb = mb(crate::mips::kept_bytes()),
        // The ceiling at the last look, with the zones and the guard
        // (SUSPECT_KEPT_MIPS_SCALED raises it on a large card with room).
        kept_ceiling_mb = mb(crate::mips::kept_limit_now()),
        kept_reused,
        kept_missed,
        kept_gone,
        kept_held,
        moved,
        moved_mb = mb(moved_bytes),
        dropped,
        no_room,
        pool_mb = mb(pool),
        pool_budget_mb = mb(pool_budget),
        refused,
        level,
        // Frames thinned with the pool full and nothing else pressing:
        // counted calm (SUSPECT_PRESSURE_FULL_POOL_CALM on) or held.
        full_pool_frames,
        // (Each host pipeline's code lies in the card's memory in no pool:
        // what the driver holds grows with them.)
        pipelines = { let [made, loaded, ..] = crate::pipeline::host_counts(); made + loaded },
        // Logical copies overlap their physical heaps. Never add these gauges.
        copies_owned_mb = mb(crate::shadow::owned_copies()[1] + crate::shadow::uploaded_copies()[1]),
        copies_mapped_win_mb = mb(crate::shadow::MAPPED[0].load(Relaxed)),
        copies_slab_live_mb = mb(slab_live),
        copies_slab_kept_mb = mb(slab_kept),
        rt_slabs = mb(rt.slabs),
        rt_leased = mb(rt.leased),
        rt_slab_count = rt.slab_count,
        rt_own_slabs = rt.own_slabs,
        rt_title_in_slabs = mb(rt.title_in_slabs),
        rt_positions_held = mb(rt.positions_held),
        rt_positions_used = mb(rt.positions_used),
        rt_blocks_held = mb(rt.blocks_held),
        rt_transient = mb(rt.transient),
        rt_live_tables = mb(rt.live_tables),
        compact_unread = rt.compact_unread,
        title_compacted = rt.title_compacted,
        prebuilt_compacted = rt.prebuilt_compacted,
        compacted_from_mb = mb(rt.compacted_from),
        compacted_to_mb = mb(rt.compacted_to),
        compactions_abandoned = rt.compactions_abandoned,
        "card memory summary"
    );
    if crate::vendor::card_vendor() == Some(crate::vendor::NVIDIA) {
        nv_shared_line();
    }
    // SUSPECT_LOG_STREAM_PRESSURE=1 adds placement counters to the regular
    // pressure diagnostics without changing the pressure policy.
    #[cfg(feature = "diagnostics")]
    placeline::pressure_log::summary();
}

/// NVIDIA path (diagnostic, changes nothing): beside each [`summary`] line,
/// the PC's memory the system lends the card's work (where what does not fit
/// on the card goes: #199 had 1751 MB there at 97% of the budget), and once
/// the card's generation. Other cards: no line.
fn nv_shared_line() {
    static ARCH: std::sync::Once = std::sync::Once::new();
    ARCH.call_once(|| tracing::info!(arch = ?crate::vendor::nvidia_arch(), "card memory: NVIDIA card generation"));
    if let Some([_, _, shared_budget, shared]) = crate::host::host().and_then(|h| h.video_memory()) {
        tracing::info!(
            shared_mb = shared >> 20,
            shared_budget_mb = shared_budget >> 20,
            "card memory: the PC's shared memory in use (NVIDIA)"
        );
    }
}

/// The card's own memory in MiB (DXGI `DedicatedVideoMemory`), once the
/// host device is made and where it can be asked.
pub fn card_mb() -> Option<u64> {
    crate::host::host().map(|h| h.adapter_memory() >> 20).filter(|&mb| mb != 0)
}

/// The streaming pressure's level in force (0 with the thinning off).
/// (upstream PR #5691.)
pub fn pressure_level() -> u32 {
    if THINNING.load(Relaxed) { PRESSURE_LEVEL.load(Relaxed) as u32 } else { 0 }
}

/// The title's band choice is the layer's: [`ask_texture_drop`] reaches it.
pub fn texture_drop_placed() {
    TEXTURE_DROP_PLACED.store(true, Relaxed);
}

/// The texture detail's line for the menu: empty when it takes effect.
pub fn texture_drop_status() -> String {
    if TEXTURE_DROP_PLACED.load(Relaxed) {
        String::new()
    } else {
        bogdy_core::i18n::text("status.texture_drop_inactive").to_owned()
    }
}

/// Whether the streamed textures' heaps may grow by `bytes`: the use, with
/// what those heaps grew by and the copies placed since the frame's look,
/// stays at or under the target. With no figures, they may. Price both texture
/// and DEFAULT copy heap growth since the DXGI sample; published and in-flight
/// slab capacity are counted once in `ownedslab::reserved()`. (The copies from
/// skuza-oss/vodka v0.7.7, `larp-gpu/src/cardmem.rs`, GPL-3.0: a load makes
/// hundreds of MB of them between two looks.)
pub(crate) fn may_grow(bytes: u64) -> bool {
    may_grow_after(look(), crate::texheap::bytes().map(|[heaps, _]| heaps), crate::ownedslab::reserved(), bytes)
}

fn may_grow_after(l: Look, heaps: Option<u64>, slabs: u64, bytes: u64) -> bool {
    let Some(f) = l.figures else { return true };
    let grown = heaps.map_or(0, |heaps| heaps.saturating_sub(l.heaps));
    fits_growth(f.target(), f.used, l.placed, grown, slabs.saturating_sub(l.slabs), bytes)
}

fn fits_growth(target: u64, used: u64, placed: u64, grown: u64, slabs: u64, bytes: u64) -> bool {
    u128::from(used) + u128::from(placed) + u128::from(grown) + u128::from(slabs) + u128::from(bytes)
        <= u128::from(target)
}

/// [`fits_growth`] for `f` and what has to fit beside its use: the heaps'
/// growth, the copies placed and the bytes asked for.
#[cfg(test)]
fn fits(f: Figures, [grown, placed, bytes]: [u64; 3]) -> bool {
    fits_growth(f.target(), f.used, placed, grown, 0, bytes)
}

/// Whether a copy of title memory of `bytes` may be made in the card's
/// memory instead of the PC's (`crate::shadow`): with it the use stays
/// under the copy admission limit ([`copy_placement_cap`]). Copies are made as
/// the world loads, before its textures and targets are on the card: the
/// fifth is theirs.
/// With no figures, it may. What was allowed since the frame's look is
/// counted with the use: a load makes many copies between two looks.
pub(crate) fn may_place(bytes: u64) -> bool {
    if !crate::vramzones::may_place() {
        return false;
    }
    let mut look = LOOK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    refresh_look(&mut look);
    let Some(f) = look.figures else { return true };
    if bytes > look.room(f) {
        return false;
    }
    look.placed += bytes;
    true
}

impl Look {
    fn record(&mut self, frame: u64, figures: Option<Figures>) {
        if frame < self.frame || frame > self.frame.saturating_add(1) {
            self.over_since = None;
        }
        if pressure_figures(figures).is_some_and(|f| f.used > f.target()) {
            self.over_since.get_or_insert(frame);
        } else {
            self.over_since = None;
        }
        self.frame = frame;
        self.figures = figures;
    }

    fn demote_due(&self, pending: u64, force: bool) -> bool {
        let Some(f) = pressure_figures(self.figures) else { return false };
        let sustained = self.over_since.is_some_and(|first| self.frame.saturating_sub(first) >= 2);
        (force || f.budget < SHARE_UNDER)
            && (f.used >= f.budget || sustained)
            && f.used.saturating_sub(pending) > f.target().saturating_sub(128 << 20)
    }

    fn room(&self, f: Figures) -> u64 {
        static RESERVE: std::sync::LazyLock<Option<u64>> = std::sync::LazyLock::new(|| {
            std::env::var("SUSPECT_COPY_ADMIT_RESERVE_MB").ok()?.trim().parse::<u64>().ok()
                .map(|mib| mib.saturating_mul(1 << 20))
        });
        let upscaler = upscaler_on() || (*RESERVE != Some(0) && crate::xefg::presents());
        let cap = copy_placement_cap(f.budget, upscaler, *RESERVE);
        let slabs = crate::ownedslab::reserved().saturating_sub(self.slabs);
        cap.saturating_sub(f.used).saturating_sub(self.placed).saturating_sub(slabs)
    }
}

/// Keep the placement reserve separate from texture pressure and compaction.
/// An explicit zero restores the original cap, including its RR/FG allowance.
fn copy_placement_cap(budget: u64, upscaler: bool, reserve: Option<u64>) -> u64 {
    let room = match reserve {
        Some(0) => return placement_cap(budget, upscaler),
        Some(bytes) => bytes,
        None if budget >= SHARE_UNDER => 0,
        None if upscaler => 768 << 20,
        None => 512 << 20,
    };
    (budget / 10 * 8).saturating_sub(room).max(budget / 2)
}

/// Nonblocking recheck for the shadow owner. The caller owns the mode
/// switch and supplies bytes already scheduled for release.
#[allow(dead_code)]
pub(crate) fn demote_due(pending: u64, force: bool) -> bool {
    LOOK.try_lock().is_ok_and(|l| {
        l.frame == crate::frame::current() && l.at.is_some_and(|at| at.elapsed() < HELD) && l.demote_due(pending, force)
    })
}

/// Arm the promotion cooldown after publishing a cold mirror demotion.
#[allow(dead_code)]
pub(crate) fn note_demotion(frame: u64) {
    placeline::COOLDOWN_UNTIL.fetch_max(frame.saturating_add(600), Relaxed);
}

/// What the copies leave on a card under [`SHARE_UNDER`] for Ray
/// Reconstruction or frame generation, past the fifth: their own targets
/// and input copies, and what NGX and Streamline make for themselves, which
/// no pool names. An estimate, not a measurement: at a 1440p render the
/// guides are about 100 MB and frame generation's input copies 30 to 45 MB
/// a frame held, and the runtimes' own share is not reported.
const UPSCALER_ROOM: u64 = 512 << 20;

/// The legacy placement limit, still used for texture compaction: four
/// fifths of the budget, less [`UPSCALER_ROOM`] on a card under
/// [`SHARE_UNDER`] with Ray Reconstruction or frame generation on. A copy
/// past it is placed in the PC's memory, which costs reads over the bus;
/// past the budget the system pages and the device is removed.
fn placement_cap(budget: u64, upscaler: bool) -> u64 {
    let cap = budget / 10 * 8;
    if upscaler && budget < SHARE_UNDER { cap.saturating_sub(UPSCALER_ROOM) } else { cap }
}

/// Whether Ray Reconstruction or frame generation is on, so takes card
/// memory of its own ([`placement_cap`]).
fn upscaler_on() -> bool {
    crate::rr::ready() || crate::dlssfg::generated_each() > 0
}

/// Start checking for stranded texture memory once sampled use passes the
/// legacy placement cap, or sooner if the card is within 256 MiB of its target.
/// A copy can still spill earlier because [`may_place`] also counts the
/// request and placements since the sample. Adapted from Arkenoz's BOGDY #1008.
pub(crate) fn compaction_threshold(f: Figures) -> u64 {
    compaction_threshold_for(f, upscaler_on())
}

pub(crate) fn compaction_threshold_for(f: Figures, upscaler: bool) -> u64 {
    f.target().saturating_sub(256 << 20).min(placement_cap(f.budget, upscaler))
}

fn placement_room() -> u64 {
    let mut look = LOOK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    refresh_look(&mut look);
    look.figures.map_or(0, |f| look.room(f))
}

/// Whether the host copies of the title's alias pool share memory as the
/// title's resources share pages (`crate::poolheap`): on a card whose
/// budget is under [`SHARE_UNDER`]. Sharing saves memory and nothing else,
/// so a card with room keeps a host copy of its own for each resource.
/// `SUSPECT_ALIAS_SHARE=1` or `0` says it for the run, whatever the card.
pub(crate) fn share_pool() -> bool {
    by_card() || BY_NEED.get().is_some()
}

/// What `SUSPECT_ALIAS_SHARE` says (`1` or `0`), if anything.
fn share_asked() -> Option<bool> {
    static ASKED: std::sync::LazyLock<Option<bool>> =
        std::sync::LazyLock::new(|| match std::env::var("SUSPECT_ALIAS_SHARE").as_deref() {
            Ok("1") => Some(true),
            Ok("0") => Some(false),
            _ => None,
        });
    *ASKED
}

/// [`share_pool`] by the card alone: the switch, else the budget under
/// [`SHARE_UNDER`]. The rule of every card and of every run that does not
/// ask for [`share_pool_of`]'s.
fn by_card() -> bool {
    // By the first usable figures, and then for the run: the budget
    // moves while the title runs, and a pool laid out is not taken apart.
    static BY_BUDGET: OnceLock<bool> = OnceLock::new();
    share_asked().unwrap_or_else(|| cached_tight_budget(&BY_BUDGET, figures))
}

/// V2.5, NVIDIA only, experimental (`SUSPECT_NV_ALIAS_SHARE_BY_NEED=1`, off by
/// default): whether [`share_pool`] may still become true by what a
/// placement of the pool needs ([`share_pool_of`]). On a card of 10 to 16 GB
/// the host copies of the pool's members, with memory of their own each, can
/// take half of the budget at native 4K. False for every card but a discrete
/// NVIDIA one on Windows's own driver, and false unless the switch is on:
/// the first test is that switch, so a run that does not ask never gets past
/// it.
pub(crate) fn may_share_by_need() -> bool {
    crate::nvonly::alias_share_by_need()
        && by_need_allowed(
            true,
            share_asked().is_none(),
            crate::host::on_wine(),
            by_need_on_wine(),
            crate::host::host().is_some_and(|h| h.adapter_memory() > 0),
            figures().is_some(),
        )
}

/// [`may_share_by_need`]'s rule: the switch is on, `SUSPECT_ALIAS_SHARE` says
/// nothing, the host is native Windows (or Wine and Proton with
/// [`by_need_on_wine`]) with a discrete card, and the system reports figures.
fn by_need_allowed(switch: bool, not_asked: bool, wine: bool, wine_asked: bool, discrete: bool, figures: bool) -> bool {
    switch && not_asked && (!wine || wine_asked) && discrete && figures
}

/// v1.0.1, experimental (`SUSPECT_ALIAS_SHARE_WINE=1`, off by default): the
/// rule by need ([`may_share_by_need`]) also under Wine and Proton, to be
/// tried there on its own. Without it Wine shares by the card's rule only,
/// as before (`SUSPECT_ALIAS_SHARE=1` still shares on any host).
fn by_need_on_wine() -> bool {
    static ON: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
        let on = crate::perf_flags::opt_in_env("SUSPECT_ALIAS_SHARE_WINE");
        if on {
            tracing::info!("memory: the alias pool may share by need under Wine and Proton (SUSPECT_ALIAS_SHARE_WINE)");
        }
        on
    });
    *ON
}

/// Whether the members of a placement of the pool share memory, whose host
/// copies come to `own` bytes with memory of their own each: the reason, if
/// they do. Asked once for a placement, before any host copy of it is made.
/// Once one shares, every later one does.
pub(crate) fn share_pool_of(own: u64, budget: Option<u64>) -> Option<&'static str> {
    if by_card() {
        return Some("the card's own rule (budget under 10 GB, or SUSPECT_ALIAS_SHARE=1)");
    }
    if let Some(why) = BY_NEED.get() {
        return Some(why);
    }
    let why = shares_by_need(may_share_by_need(), budget?, own)?;
    Some(*BY_NEED.get_or_init(|| why))
}

/// Set by the first placement of the pool that shares by its need
/// ([`share_pool_of`]).
static BY_NEED: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();

/// [`share_pool_of`]'s rule past the card's own: why a pool shares whose
/// members come to `own` bytes with memory of their own each, on a card with
/// `budget`. `by_need`: [`may_share_by_need`]. Only under
/// [`SHARE_BY_NEED_UNDER`]: a card above it has room for the pool.
fn shares_by_need(by_need: bool, budget: u64, own: u64) -> Option<&'static str> {
    shares_by_need_over(by_need, budget, own, share_over())
}

/// [`shares_by_need`] with `over` per cent of the budget as its line.
fn shares_by_need_over(by_need: bool, budget: u64, own: u64, over: u64) -> Option<&'static str> {
    (by_need && budget < SHARE_BY_NEED_UNDER && u128::from(own) * 100 > u128::from(budget) * u128::from(over))
        .then_some("memory of their own each would take too much of the card's budget")
}

/// The percentage of the budget past which the members of the alias pool
/// share memory on a larger NVIDIA card ([`shares_by_need`]).
const SHARE_OVER: u64 = 25;

/// v1.0.1: [`SHARE_OVER`], or what `SUSPECT_ALIAS_SHARE_OVER` says (a whole
/// percentage from 5 to 50), for the rule by need only. On a 16 GB card the
/// pool with memory of its own each came to about 2.5 to 3 GB in one Linux
/// tester's runs (17 to 20 % of the budget), under the 25 % line: a lower
/// line is how a test makes that card share by need.
fn share_over() -> u64 {
    static OVER: std::sync::LazyLock<u64> =
        std::sync::LazyLock::new(|| share_over_of(std::env::var("SUSPECT_ALIAS_SHARE_OVER").ok().as_deref()));
    *OVER
}

/// [`share_over`] of a value: 5 to 50, else [`SHARE_OVER`].
fn share_over_of(value: Option<&str>) -> u64 {
    value.and_then(|v| v.trim().parse::<u64>().ok()).filter(|v| (5..=50).contains(v)).unwrap_or(SHARE_OVER)
}

/// The budget from which the alias pool no longer shares by what it needs
/// ([`shares_by_need`]). A budget is under its card's size, so a card of
/// 16 GB is under this line and one of 20 GB or more is not: on a card of
/// 24 GB the pool at native 4K comes to about a quarter of the budget, so by
/// [`SHARE_OVER`] alone it would share in one run and not in the next.
const SHARE_BY_NEED_UNDER: u64 = 16 << 30;

/// Whether the card's budget is under [`SHARE_UNDER`] (e.g. 8 GB GPUs),
/// independent of `SUSPECT_ALIAS_SHARE`: used to pick smaller streamed-texture
/// pool blocks to curb heap slack and WDDM paging near the VRAM budget.
pub(crate) fn tight_budget() -> bool {
    static TIGHT: OnceLock<bool> = OnceLock::new();
    cached_tight_budget(&TIGHT, figures)
}

fn cached_tight_budget(cache: &OnceLock<bool>, sample: impl FnOnce() -> Option<Figures>) -> bool {
    match cache.get() {
        Some(&tight) => tight,
        None => pressure_figures(sample()).is_some_and(|f| *cache.get_or_init(|| f.budget < SHARE_UNDER)),
    }
}

/// The budget under which the alias pool's host copies share memory
/// ([`share_pool`]): as a Series S, with a host copy each, the layer held
/// 9.4 to 9.7 GB on the card. (The system's budget is under the card's
/// size: a card of 10 GB has about 9.)
const SHARE_UNDER: u64 = 10 << 30;

// What was given up and what went past the target, since the last line.
const LOOKS: usize = 0;
const LOOKS_OVER: usize = 1;
/// Kept textures dropped for the target, and their bytes.
pub(crate) const KEPT_DROPPED: usize = 2;
pub(crate) const KEPT_DROPPED_BYTES: usize = 3;
/// Textures placed in a heap made past the target (no room in the heaps
/// there were), and textures larger than a heap, given one of their own.
pub(crate) const PAST_TARGET: usize = 4;
pub(crate) const OWN_HEAP: usize = 5;
/// Streamed textures placed; those of them placed on 4 KiB, and the bytes
/// that took less than the default alignment would have
/// (`crate::texheap`).
pub(crate) const PLACED: usize = 6;
pub(crate) const PLACED_SMALL: usize = 7;
pub(crate) const PLACED_SMALL_SAVED: usize = 8;
const COUNTS: usize = 9;

static COUNT: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];

/// Counts `n` of `what` (one of the constants above).
pub(crate) fn add(what: usize, n: u64) {
    COUNT[what].fetch_add(n, Relaxed);
}

/// The budget's part of the account's line (`crate::hostmem` `line`), with
/// `kept` bytes of kept textures and the account `a`; the counts are since
/// the last call.
pub(crate) fn line(a: &crate::hostmem::Account, kept: u64) -> String {
    let c: [u64; COUNTS] = std::array::from_fn(|i| COUNT[i].swap(0, Relaxed));
    let mb = |b: u64| b >> 20;
    let Some(f) = figures() else {
        return "; the card's budget: the system reports no figures, so nothing is bounded".to_owned();
    };
    let mut by = [0u64; CLASSES.len()];
    for (pool, bytes) in a.largest(crate::hostmem::Place::Card) {
        by[class(pool) as usize] += bytes;
    }
    // The kept textures are the streamed pool's cache; the heaps' free
    // space is nobody's.
    let kept = kept.min(by[Class::TitleDemand as usize]);
    by[Class::TitleDemand as usize] -= kept;
    by[Class::Cache as usize] += kept + a.free[crate::hostmem::Place::Card as usize];
    let named: u64 = by.iter().sum();
    by[Class::Required as usize] += f.used.saturating_sub(named);
    let classes = CLASSES.iter().map(|&(class, name)| format!("{name} {}", mb(by[class as usize]))).collect::<Vec<_>>().join(", ");
    let heaps = crate::texheap::blocks().map_or(String::new(), |[blocks, pooled, all]| {
        let taken = crate::texheap::bytes().map_or(0, |[_, taken]| taken.saturating_sub(all.saturating_sub(pooled)));
        let [moved, moved_bytes, dropped, no_room] = crate::mips::compacted();
        format!(
            "; the streamed textures' heaps: {blocks} blocks ({} MB pooled, {} MB of them taken), {} MB in heaps of one \
             texture; compacted since the start: {moved} textures moved ({} MB), {dropped} kept ones dropped from \
             sparse heaps, {no_room} moves with no room",
            mb(pooled),
            mb(taken),
            mb(all.saturating_sub(pooled)),
            mb(moved_bytes)
        )
    });
    format!(
        "; the card's budget: target {} of a budget of {}{}, the use {} it by {}; by class: {classes} (what no pool names \
         is with the required){heaps}; since the last line: {} of {} looks over the target, {} kept textures dropped for \
         it ({} MB), {} textures placed in a heap made past it, {} given a heap of their own; of {} streamed textures \
         placed {} on 4 KiB, {} MB less than at 64 KiB",
        mb(f.target()),
        mb(f.budget),
        if f.budget < f.system { " (--card-budget)" } else { "" },
        if f.used > f.target() { "over" } else { "under" },
        mb(f.used.abs_diff(f.target())),
        c[LOOKS_OVER],
        c[LOOKS],
        c[KEPT_DROPPED],
        mb(c[KEPT_DROPPED_BYTES]),
        c[PAST_TARGET],
        c[OWN_HEAP],
        c[PLACED],
        c[PLACED_SMALL],
        mb(c[PLACED_SMALL_SAVED]),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pool_free_space_preserves_all_five_indices_and_saturates() {
        let mib = 1 << 20;
        let pools = [[2 * mib, 1], [4 * mib, 2 * mib], [3 * mib, 0], [mib, mib + 1], [7 * mib, 2 * mib]];
        assert_eq!(pool_free_mb(pools), [1, 2, 3, 0, 5]);
        assert_eq!(pool_free_mb([[0, 0]; 5]), [0; 5]);
    }

    const GIB: u64 = 1 << 30;
    /// A Series S-like budget: what the system gives an 8 GB card.
    const EIGHT_GB_BUDGET: u64 = 71 * GIB / 10;

    // VODKA 19c68e6.
    #[test]
    fn zero_budget_skips_pressure_sampling_but_keeps_refusals() {
        let invalid = Figures { budget: 0, system: 0, used: 4 * GIB };
        let sample = pressure_figures(Some(invalid));
        assert!(sample.is_none());
        assert_eq!(shortage(7, 2, GIB, sample.map(|f| f.target())), 7);
        let valid = Figures { budget: 3 * GIB, system: 3 * GIB, ..invalid };
        assert!(pressure_figures(Some(valid)).is_some_and(|f| f.used > f.target()));
    }

    #[test]
    fn launch_cap_can_only_lower_a_known_budget() {
        assert_eq!(capped_budget(0, 7 * GIB), 0);
        assert_eq!(capped_budget(14 * GIB, 0), 14 * GIB);
        assert_eq!(capped_budget(14 * GIB, 7 * GIB), 7 * GIB);
        assert_eq!(capped_budget(7 * GIB, 14 * GIB), 7 * GIB);
    }

    #[test]
    fn caches_only_the_first_usable_budget() {
        let roomy = Figures { budget: 14 * GIB, system: 14 * GIB, used: 4 * GIB };
        let unknown = Figures { budget: 0, system: 0, ..roomy };
        let tight = Figures { budget: 7 * GIB, system: 7 * GIB, ..roomy };
        for (initial, expected) in [(roomy, false), (tight, true)] {
            let cache = OnceLock::new();
            assert!(!cached_tight_budget(&cache, || None));
            assert!(!cached_tight_budget(&cache, || Some(unknown)));
            assert_eq!(cache.get(), None);
            assert_eq!(cached_tight_budget(&cache, || Some(initial)), expected);
            assert_eq!(cached_tight_budget(&cache, || panic!("valid budget already latched")), expected);
        }
    }

    #[test]
    fn growth_counts_copies_since_sample() {
        assert!(fits_growth(100, 70, 10, 15, 0, 5));
        assert!(!fits_growth(100, 70, 10, 15, 0, 6));
        assert!(fits_growth(100, 70, 0, 15, 0, 6));
        assert!(!fits_growth(u64::MAX, u64::MAX, 1, 0, 0, 1));
    }

    #[test]
    fn heap_growth_check_counts_copies_admitted_since_the_look() {
        let f = Figures { budget: 8 * GIB, system: 8 * GIB, used: 6 * GIB };
        let room = f.target() - f.used;
        // 64 MiB of heap growth since the look, and copies admitted since.
        let grown = 64 << 20;
        let at_look = GIB;
        let heaps = Some(at_look + grown);
        let mut l = Look { figures: Some(f), heaps: at_look, ..Look::default() };
        assert!(may_grow_after(l, heaps, 0, room - grown));
        l.placed = 1;
        assert!(!may_grow_after(l, heaps, 0, room - grown));
        assert!(may_grow_after(l, heaps, 0, room - grown - 1));
        assert!(may_grow_after(Look::default(), heaps, u64::MAX, u64::MAX));
    }

    #[test]
    fn slab_growth_and_in_flight_capacity_are_priced_once() {
        let slab = 16 << 20;
        let mut f = Figures { budget: 8 * GIB, system: 8 * GIB, used: 0 };
        f.used = f.target() - slab - 3;
        let l = Look { figures: Some(f), slabs: GIB, heaps: GIB, placed: 1, ..Look::default() };
        assert!(may_grow_after(l, Some(GIB + 2), GIB, slab));
        assert!(!may_grow_after(l, Some(GIB + 2), GIB + slab, slab));
        assert!(may_grow_after(l, Some(GIB + 2), GIB + slab, 0));
        assert!(!may_grow_after(l, Some(GIB + 2), GIB + slab, 1));
        assert!(may_grow_after(l, Some(GIB + 2), 0, slab));
    }

    /// Heaps and copies of the same frame come out of the same room.
    #[test]
    fn should_count_the_frames_copies_before_a_heap_grows() {
        let f = Figures { budget: EIGHT_GB_BUDGET, system: EIGHT_GB_BUDGET, used: EIGHT_GB_BUDGET - GIB };
        let room = f.target() - f.used;
        assert!(fits(f, [0, 0, room]) && fits(f, [room / 2, room / 4, room / 4]));
        assert!(!fits(f, [0, 1, room]), "a copy placed since the look");
        assert!(!fits(f, [u64::MAX, 1, 1]));
    }

    /// Windows gives no budget (some hybrid laptops, Wine): not the same as a full card.
    #[test]
    fn should_not_press_for_a_budget_that_is_not_known() {
        let f = Figures { budget: 0, system: 0, used: 3 * GIB };
        assert!(!card_presses(&f, 0, true) && !card_presses(&f, 0, false) && !f.over_budget());
    }

    #[cfg(windows)]
    #[test]
    fn summary_samples_process_and_system_memory() {
        let [ram, committed, ram_free, commit_free] = host_memory_mb();
        assert!(ram.is_some_and(|mb| mb > 0));
        assert!(committed.is_some());
        assert!(ram_free.is_some());
        assert!(commit_free.is_some());
    }

    #[test]
    fn budget_window_pairs_each_use_with_its_effective_budget_and_resets_after_reporting() {
        let mut window = BudgetWindow::EMPTY;
        let f = Figures { budget: 7 * GIB, system: 8 * GIB, used: 7 * GIB - (16 << 20) };
        assert!(window.observe(1, Some(f), 2).is_none());
        assert_eq!(window.min_headroom_mb, Some(16));
        let capped = Figures { budget: 5 * GIB, used: 5 * GIB, ..f };
        assert!(window.observe(2, Some(capped), 0).is_none());
        assert_eq!(window.min_headroom_mb, Some(0));
        assert!(window.observe(3, Some(Figures { used: capped.used + 1, ..capped }), 4).is_none());
        let recovered = Figures { used: f.target(), ..f };
        let (last, report) = window.observe(SUMMARY_FRAMES, Some(recovered), 1).unwrap();
        assert_eq!(last.used, f.target());
        assert_eq!(report.min_headroom_mb, Some(-1));
        assert_eq!((report.samples, report.over_target, report.at_budget, report.refused), (4, 3, 2, 7));
        assert_eq!(window, BudgetWindow::EMPTY);
        let (_, next) = window.observe(2 * SUMMARY_FRAMES, Some(f), 0).unwrap();
        assert_eq!((next.samples, next.min_headroom_mb, next.refused), (1, Some(16), 0));
    }

    #[test]
    fn budget_window_retains_refusals_and_prior_samples_until_a_valid_summary() {
        let mut window = BudgetWindow::EMPTY;
        let f = Figures { budget: 7 * GIB, system: 8 * GIB, used: 7 * GIB + 1 };
        assert!(window.observe(1, Some(f), 0).is_none());
        assert!(window.observe(SUMMARY_FRAMES, None, 12).is_none());
        assert!(window.observe(2 * SUMMARY_FRAMES, Some(Figures { budget: 0, ..f }), 3).is_none());
        let (_, report) = window.observe(3 * SUMMARY_FRAMES, Some(Figures { used: 0, ..f }), 0).unwrap();
        assert_eq!((report.samples, report.over_target, report.at_budget, report.refused), (2, 1, 1, 15));
        assert_eq!(report.min_headroom_mb, Some(-1));
    }

    #[test]
    fn an_eight_gb_card_keeps_room_for_the_upscaler_and_frame_generation() {
        let plain = placement_cap(EIGHT_GB_BUDGET, false);
        let upscaled = placement_cap(EIGHT_GB_BUDGET, true);
        assert_eq!(plain, EIGHT_GB_BUDGET / 10 * 8, "with neither on, as before");
        assert_eq!(plain - upscaled, UPSCALER_ROOM);
        assert_eq!(copy_placement_cap(EIGHT_GB_BUDGET, true, Some(0)), upscaled);
        assert_eq!(copy_placement_cap(EIGHT_GB_BUDGET, false, Some(0)), plain);
    }

    #[test]
    fn demotion_needs_consecutive_samples_and_stops_at_projected_headroom() {
        let mut l = Look::default();
        let mut f = Figures { budget: 6 * GIB, system: 6 * GIB, used: 0 };
        f.used = f.target() + 1;
        for frame in [1, 1, 2, 4, 5] {
            l.record(frame, Some(f));
            assert!(!l.demote_due(0, false));
        }
        l.record(6, Some(f));
        assert!(l.demote_due(128 << 20, false));
        assert!(!l.demote_due((128 << 20) + 1, false));
        l.record(7, None);
        assert!(!l.demote_due(0, true));
        l.record(8, Some(Figures { used: f.budget, ..f }));
        assert!(l.demote_due(0, false));
        l.record(9, Some(Figures { used: SHARE_UNDER, budget: SHARE_UNDER, ..f }));
        assert!(!l.demote_due(0, false));
        assert!(l.demote_due(0, true));
        l.record(10, Some(Figures { budget: 0, ..f }));
        assert!(!l.demote_due(0, true));
    }

    #[test]
    fn tight_copy_reserve_does_not_move_pressure_or_compaction() {
        for budget in [5226 << 20, 7064 << 20, SHARE_UNDER, 11500 << 20] {
            let f = Figures { budget, system: budget, used: 0 };
            let base = budget / 10 * 8;
            for upscaler in [false, true] {
                let tight = budget < SHARE_UNDER;
                let reserve = if !tight { 0 } else if upscaler { 768 << 20 } else { 512 << 20 };
                let legacy = base - if tight && upscaler { UPSCALER_ROOM } else { 0 };
                assert_eq!(copy_placement_cap(budget, upscaler, None), base - reserve);
                assert_eq!(copy_placement_cap(budget, upscaler, Some(0)), legacy);
                assert_eq!(copy_placement_cap(budget, upscaler, Some(u64::MAX)), budget / 2);
                assert_eq!(copy_placement_cap(budget, upscaler, Some(1 << 20)), base - (1 << 20));
                assert_eq!(compaction_threshold_for(f, upscaler), legacy);
                assert_eq!(f.target(), budget - budget / 32);
            }
        }
        assert_eq!(copy_placement_cap(GIB, true, None), GIB / 2);
    }

    #[test]
    fn cards_with_room_place_as_before_with_the_upscaler_on() {
        for budget in [SHARE_UNDER, 15 * GIB, 16 * GIB, 22 * GIB, 24 * GIB] {
            assert_eq!(placement_cap(budget, true), budget / 10 * 8, "budget {} MB", budget >> 20);
            assert_eq!(placement_cap(budget, false), budget / 10 * 8);
        }
    }

    #[test]
    fn the_target_is_unchanged_by_the_upscaler_room() {
        // (upstream PR #5691: the margin is a thirty-second now.)
        let f = Figures { budget: EIGHT_GB_BUDGET, system: EIGHT_GB_BUDGET, used: 0 };
        assert_eq!(f.target_at(None), EIGHT_GB_BUDGET - EIGHT_GB_BUDGET / 32);
        // A share asked for lowers it.
        assert_eq!(f.target_at(Some(88)), EIGHT_GB_BUDGET / 100 * 88);
    }

    #[test]
    fn a_guarded_card_presses_only_past_the_guards_line_less_the_heaps_room() {
        let f = |used: u64| Figures { budget: 1000 << 20, system: 1000 << 20, used: used << 20 };
        assert!(!card_presses(&f(895), 0, true));
        assert!(card_presses(&f(905), 0, true));
        assert!(!card_presses(&f(950), 60 << 20, true));
        // Unguarded (other cards, or SUSPECT_PRESSURE_AT_TARGET=1): past the target, as before.
        assert!(card_presses(&f(1000), 500 << 20, false));
    }

    #[test]
    fn compaction_threshold_aligns_with_placement_cap() {
        let card = |budget| Figures { budget, system: budget, used: 0 };
        let f = card(EIGHT_GB_BUDGET);
        let plain = compaction_threshold_for(f, false);
        assert_eq!(plain, placement_cap(f.budget, false));
        assert!(plain < f.target() - (256 << 20));
        assert_eq!(compaction_threshold_for(f, true), plain - UPSCALER_ROOM);
        for budget in [SHARE_UNDER, 16 * GIB] {
            assert_eq!(compaction_threshold_for(card(budget), true), placement_cap(budget, false));
        }
        // On a small budget the existing target margin can be tighter.
        let tiny = card(2 * GIB);
        assert_eq!(compaction_threshold_for(tiny, false), tiny.target() - (256 << 20));
        assert_eq!(compaction_threshold_for(card(256 << 20), false), 0);
    }

    // V2.5, NVIDIA only: the alias pool shares by what its members need.
    #[test]
    fn a_larger_nvidia_card_shares_its_pool_only_where_the_pool_takes_much_of_it() {
        let mb = |n: u64| n << 20;
        // A 12 GB card, at native 4K and at 1440p as a Series X.
        assert!(shares_by_need(true, mb(11323), mb(5500)).is_some());
        assert!(shares_by_need(true, mb(11323), mb(3400)).is_some());
        assert!(shares_by_need(true, mb(12200), mb(3400)).is_some());
        // Room for it: the pool as a Series S at 1080p.
        assert!(shares_by_need(true, mb(11323), mb(1800)).is_none());
        // Exactly a quarter does not share, one byte over does.
        assert!(shares_by_need(true, 4000, 1000).is_none());
        assert!(shares_by_need(true, 4000, 1001).is_some());
        // 24 GB has room whatever the quarter; 16 GB is under no line.
        assert!(shares_by_need(true, mb(23400), mb(5855)).is_none());
        assert!(shares_by_need(true, mb(16383), mb(5855)).is_some());
        assert!(shares_by_need(true, mb(16384), mb(5855)).is_none());
        assert!(shares_by_need(true, mb(16384), u64::MAX).is_none());
        // Not allowed (switch off, another vendor, Wine): never.
        assert!(shares_by_need(false, mb(11323), mb(5500)).is_none());
        assert!(shares_by_need(false, mb(15500), mb(15000)).is_none());
    }

    #[test]
    fn the_pool_shares_by_need_only_with_every_condition_and_never_on_the_default_run() {
        assert!(by_need_allowed(true, true, false, false, true, true));
        assert!(!by_need_allowed(false, true, false, false, true, true), "the switch is off");
        assert!(!by_need_allowed(true, false, false, false, true, true), "SUSPECT_ALIAS_SHARE is set");
        assert!(!by_need_allowed(true, true, true, false, true, true), "Wine");
        assert!(!by_need_allowed(true, true, false, false, false, true), "not a discrete card");
        assert!(!by_need_allowed(true, true, false, false, true, false), "no figures yet");
        // v1.0.1: Wine and Proton only with their own switch, and still every other condition.
        assert!(by_need_allowed(true, true, true, true, true, true));
        assert!(!by_need_allowed(false, true, true, true, true, true), "Wine asked, the switch off");
        assert!(!by_need_allowed(true, false, true, true, true, true), "Wine asked, SUSPECT_ALIAS_SHARE set");
        // The test process sets neither.
        assert!(!by_need_on_wine());
    }

    /// v1.0.1: the line by need, by `SUSPECT_ALIAS_SHARE_OVER`: 25 % unless a
    /// whole 5 to 50 is given. A 16 GB card's pool of a Linux tester's runs
    /// (about 2.5 to 3 GB of a 15.5 GB budget) shares at 15 %, not at 25 %.
    #[test]
    fn the_line_by_need_is_a_quarter_unless_a_test_gives_another() {
        assert_eq!(share_over(), SHARE_OVER);
        for (value, over) in [(None, 25), (Some("15"), 15), (Some(" 5 "), 5), (Some("50"), 50)] {
            assert_eq!(share_over_of(value), over, "{value:?}");
        }
        for value in ["", "4", "51", "0", "-10", "15.5", "abc"] {
            assert_eq!(share_over_of(Some(value)), SHARE_OVER, "{value}");
        }
        let mb = |n: u64| n << 20;
        assert!(shares_by_need_over(true, mb(15500), mb(2800), 25).is_none());
        assert!(shares_by_need_over(true, mb(15500), mb(2800), 15).is_some());
        assert!(shares_by_need_over(false, mb(15500), mb(2800), 15).is_none());
        // Still never at 16 GiB or more.
        assert!(shares_by_need_over(true, mb(16384), mb(9000), 5).is_none());
    }

    #[test]
    fn a_run_that_does_not_ask_never_shares_by_need() {
        // The test process sets no switch: whatever the card, the pool does
        // not share by need, and `share_pool_of` is the card's own rule.
        assert!(!crate::nvonly::alias_share_by_need());
        assert!(!may_share_by_need());
        assert!(BY_NEED.get().is_none());
    }

    // upstream #5691: the streaming pressure.
    const PRESSED: Sample = Sample { refused: 1000, pool_milli: 1000, card_floor: Some(0) };
    const CALM: Sample = Sample { refused: 0, pool_milli: 700, card_floor: Some(0) };
    const OVER_TARGET: Sample = Sample { card_floor: Some(CARD_OVER_MOST), ..CALM };

    fn run(p: &mut Pressure, s: Sample, frames: u32) -> Vec<u32> {
        (0..frames).filter_map(|_| p.step(s)).collect()
    }

    #[test]
    fn far_bands_are_thinned_first_and_the_nearest_last() {
        let bands = [0_u32, 1, 2, 3];
        for (level, expected, effective) in [
            (0, [0, 0, 0, 0], [0, 1, 2, 3]),
            (1, [1, 1, 0, 0], [0, 0, 2, 3]),
            (2, [2, 1, 1, 0], [0, 0, 1, 3]),
            (3, [3, 2, 1, 1], [0, 0, 1, 2]),
            (4, [3, 2, 2, 2], [0, 0, 0, 1]),
        ] {
            let drops = bands.map(|band| adaptive_drop(level, band));
            assert_eq!(drops, expected, "level {level}");
            assert!(drops.windows(2).all(|pair| pair[0].abs_diff(pair[1]) <= 1));
            if level > 0 {
                for band in bands {
                    let previous = adaptive_drop(level - 1, band);
                    assert!((previous..=previous + 1).contains(&drops[band as usize]));
                }
            }
            // Mirror stream_band's saturating subtraction at the call site.
            assert_eq!(bands.map(|band| band.saturating_sub(drops[band as usize])), effective);
        }
    }

    #[test]
    fn a_card_with_room_is_never_thinned() {
        let mut p = Pressure::default();
        assert!(run(&mut p, CALM, 10_000).is_empty());
        assert!(run(&mut p, Sample { pool_milli: 950, ..CALM }, 10_000).is_empty());
        assert_eq!(p.level, 0);
    }

    #[test]
    fn budget_growth_prevents_thinning_until_the_pool_stops_growing() {
        let mut p = Pressure::default();
        let mut budget = 3977 << 20;
        for _ in 0..RAISE_FRAMES * MOST_PRESSURE {
            let next = budget + (32 << 20);
            let refused = shortage(102, 0, budget, Some(next));
            assert_eq!(p.step(Sample { refused, ..PRESSED }), None);
            budget = next;
        }
        assert_eq!(p.level, 0);
        let refused = shortage(102, 0, budget, None);
        assert_eq!(run(&mut p, Sample { refused, ..PRESSED }, RAISE_FRAMES), [1]);
        assert_eq!(shortage(102, 0, budget, Some(budget)), 102);
        assert_eq!(shortage(102, 0, budget, Some(budget - 1)), 102);
    }

    #[test]
    fn a_space_refusal_is_counted_once_across_growing_and_steady_frames() {
        for grows_first in [true, false] {
            let mut seen = Refusals::default();
            for delayed in [false, true] {
                let mut charges = 0;
                for i in 0..2 {
                    let grows = grows_first == (i == 0);
                    let budget = seen.budget + u64::from(grows);
                    let space = seen.space + u64::from(delayed == (i == 1));
                    let d = seen.sample(budget, space);
                    let next = (d.budget > 0).then_some(2);
                    charges += shortage(d.budget + d.space, d.space, 1, next);
                }
                assert_eq!(charges, 1);
            }
        }
    }

    #[test]
    fn pool_growth_does_not_hide_arena_or_card_pressure() {
        let mut p = Pressure::default();
        let mixed = shortage(102, 2, 4 * GIB, Some(4 * GIB + (32 << 20)));
        assert_eq!(mixed, 2);
        assert_eq!(run(&mut p, Sample { refused: mixed, ..PRESSED }, RAISE_FRAMES), [1]);
        let covered = shortage(102, 0, 4 * GIB, Some(4 * GIB + (32 << 20)));
        let over = Sample { refused: covered, card_floor: Some(CARD_OVER_MOST), ..PRESSED };
        assert_eq!(run(&mut p, over, RAISE_FRAMES * MOST_PRESSURE), [CARD_OVER_MOST]);
    }

    #[test]
    fn refusals_raise_fast_and_calm_lowers_slowly() {
        for full_holds in [false, true] {
            let mut p = Pressure { full_holds, ..Pressure::default() };
            assert_eq!(run(&mut p, PRESSED, RAISE_FRAMES * MOST_PRESSURE), [1, 2, 3, 4]);
            // Held at the most.
            assert!(run(&mut p, PRESSED, 1000).is_empty());
            assert_eq!(run(&mut p, CALM, LOWER_FRAMES - 1), Vec::<u32>::new());
            assert_eq!(run(&mut p, CALM, 1), [3]);
            // The card past its target presses as refusals do.
            let mut q = Pressure { full_holds, ..Pressure::default() };
            assert_eq!(run(&mut q, OVER_TARGET, RAISE_FRAMES), [1]);
        }
    }

    // LARP PR #6865: a full pool that takes what it asks is calm.
    const FULL: Sample = Sample { pool_milli: 990, ..CALM };

    #[test]
    fn calm_lowers_one_level_per_calm_down_to_zero() {
        for calm in [CALM, FULL] {
            let mut p = Pressure::default();
            assert_eq!(run(&mut p, PRESSED, RAISE_FRAMES * MOST_PRESSURE), [1, 2, 3, 4]);
            for level in (0..MOST_PRESSURE).rev() {
                assert!(run(&mut p, calm, LOWER_FRAMES - 1).is_empty(), "lowered early to {}", p.level);
                assert_eq!(run(&mut p, calm, 1), [level]);
            }
            assert!(run(&mut p, calm, 10_000).is_empty());
            assert_eq!(p.level, 0);
        }
    }

    #[test]
    fn a_full_pool_holds_the_level_only_when_asked() {
        // SUSPECT_PRESSURE_FULL_POOL_CALM=0: as before LARP PR #6865.
        let mut p = Pressure { full_holds: true, ..Pressure::default() };
        assert_eq!(run(&mut p, PRESSED, RAISE_FRAMES * MOST_PRESSURE), [1, 2, 3, 4]);
        // Without a usable card budget a full pool holds the level (VODKA 0.8.1).
        let unknown = Sample { card_floor: None, ..FULL };
        assert!(run(&mut p, unknown, 10_000).is_empty());
        assert_eq!((p.level, p.full_frames), (MOST_PRESSURE, 10_000));
        // A full frame breaks the calm: it starts again after it.
        assert!(run(&mut p, CALM, LOWER_FRAMES - 1).is_empty());
        assert!(run(&mut p, unknown, 1).is_empty());
        assert!(run(&mut p, CALM, LOWER_FRAMES - 1).is_empty());
        assert_eq!(run(&mut p, CALM, 1), [3]);
        // On (the default) the same frames are calm and counted alike.
        let mut q = Pressure::default();
        run(&mut q, PRESSED, RAISE_FRAMES);
        assert_eq!(run(&mut q, FULL, LOWER_FRAMES), [0]);
        assert_eq!(q.full_frames, u64::from(LOWER_FRAMES));
        // At level 0 there is nothing to lower: not counted.
        run(&mut q, FULL, 100);
        assert_eq!(q.full_frames, u64::from(LOWER_FRAMES));
        // The card past its target still holds what it raised to.
        let over = Sample { card_floor: Some(CARD_OVER_MOST), ..FULL };
        let levels = run(&mut q, over, 100_000);
        assert_eq!(levels.last(), Some(&CARD_OVER_MOST));
        assert_eq!(q.level, CARD_OVER_MOST);
    }

    #[test]
    fn a_busy_pool_recovers_every_150_calm_frames_at_or_below_target() {
        let card = Figures { budget: EIGHT_GB_BUDGET, system: EIGHT_GB_BUDGET, used: 0 };
        let sample = |used| Sample {
            pool_milli: 920,
            card_floor: Some(Figures { used, ..card }.pressure_floor()),
            ..CALM
        };
        // VODKA's rule: the full pool is held (`SUSPECT_PRESSURE_FULL_POOL_CALM=0`).
        for used in [card.target(), card.target() - 1] {
            let mut p = Pressure { full_holds: true, ..Pressure::default() };
            assert_eq!(run(&mut p, sample(card.budget + 1), RAISE_FRAMES * MOST_PRESSURE), [1, 2, 3, 4]);
            assert_eq!(adaptive_drop(p.level, 3), 2);
            assert!(run(&mut p, sample(card.target() + 1), 600).is_empty());
            for (level, near_drop) in [(3, 1), (2, 0), (1, 0), (0, 0)] {
                assert!(run(&mut p, sample(used), 149).is_empty());
                assert_eq!(p.step(sample(used)), Some(level));
                assert_eq!(adaptive_drop(p.level, 3), near_drop);
            }
        }
        // By default (Suspect's calm full pool) the card past its target
        // recovers down to its floor as well, never held longer than VODKA.
        let mut p = Pressure::default();
        assert_eq!(run(&mut p, sample(card.budget + 1), RAISE_FRAMES * MOST_PRESSURE), [1, 2, 3, 4]);
        assert_eq!(run(&mut p, sample(card.target() + 1), LOWER_FRAMES * 2), [3, 2]);
    }

    #[test]
    fn a_small_cards_target_leaves_a_thirty_second_of_its_budget() {
        let f = |budget: u64| Figures { budget, system: budget, used: 0 };
        // A 6 GB laptop's budget: 5226 MB, the target 163 MB under it.
        assert_eq!(f(5226 << 20).target_at(None) >> 20, 5226 - 5226 / 32 - 1);
        // A small budget keeps the least margin.
        assert_eq!(f(4096 << 20).target_at(None), (4096 - 160) << 20);
        // A large one a thirty-second.
        assert_eq!(f(16 << 30).target_at(None), (16 << 30) - (512 << 20));
    }

    #[test]
    fn the_card_past_its_target_thins_far_bands_only_and_holds() {
        let mut p = Pressure::default();
        // Raised to the card's most and held there, however long.
        assert_eq!(run(&mut p, OVER_TARGET, 100_000), (1..=CARD_OVER_MOST).collect::<Vec<_>>());
        // Refusals raise past it; the card past its target alone then
        // lowers back to its most, not below.
        let hot = Sample { refused: 5, pool_milli: 1000, ..OVER_TARGET };
        assert_eq!(run(&mut p, hot, RAISE_FRAMES * 2), [3, 4]);
        let levels = run(&mut p, OVER_TARGET, 1_000_000);
        assert_eq!(levels.last(), Some(&CARD_OVER_MOST));
        assert!(levels.iter().all(|&l| l >= CARD_OVER_MOST));
    }

    #[test]
    fn the_card_past_its_os_budget_steps_to_max_pressure_and_recovers() {
        const OVER_BUDGET: Sample = Sample { card_floor: Some(MOST_PRESSURE), ..CALM };
        let mut p = Pressure::default();
        assert_eq!(run(&mut p, OVER_BUDGET, RAISE_FRAMES * MOST_PRESSURE), [1, 2, 3, 4]);
        assert!(run(&mut p, OVER_BUDGET, 10_000).is_empty());
        // Dropping back under the OS budget (still over target) relaxes to CARD_OVER_MOST.
        let levels = run(&mut p, OVER_TARGET, 1_000_000);
        assert_eq!(levels.last(), Some(&CARD_OVER_MOST));
        // Dropping under target relaxes all the way to 0.
        let levels = run(&mut p, CALM, 1_000_000);
        assert_eq!(levels.last(), Some(&0));
    }

    #[test]
    fn only_usage_past_a_valid_budget_can_thin_near_bands_without_refusals() {
        for budget in [EIGHT_GB_BUDGET, 16 * GIB] {
            let f = Figures { budget, system: budget, used: 0 };
            for (used, floor) in [
                (0, 0),
                (f.target(), 0),
                (f.target() + 1, 2),
                (budget, 2),
                (budget + 1, 4),
            ] {
                assert_eq!(Figures { used, ..f }.pressure_floor(), floor);
            }
        }
        assert_eq!(Figures { budget: 0, system: 0, used: GIB }.pressure_floor(), 0);
    }

    #[test]
    fn sustained_card_overruns_raise_to_four_then_recover_through_the_margin() {
        // #1905: both the moving DXGI budget and a lower launch cap.
        for (budget, used) in [(6629_u64, 6813_u64), (5800, 6377)] {
            let f = Figures { budget: budget << 20, system: 6629 << 20, used: used << 20 };
            let over = Sample { card_floor: Some(f.pressure_floor()), ..CALM };
            let mut p = Pressure::default();
            for level in 1..=4 {
                assert!(run(&mut p, over, RAISE_FRAMES - 1).is_empty());
                assert_eq!(p.step(over), Some(level));
            }
            assert!(run(&mut p, over, 10_000).is_empty());
            let margin = Sample { card_floor: Some(Figures { used: f.budget, ..f }.pressure_floor()), ..CALM };
            assert_eq!(run(&mut p, margin, LOWER_FRAMES * 3), [3, 2]);
            assert_eq!(run(&mut p, CALM, LOWER_FRAMES * 2), [1, 0]);
        }
    }

    #[test]
    fn brief_budget_crossings_reset_the_raise_and_recovery_timers() {
        let mut p = Pressure::default();
        assert_eq!(run(&mut p, OVER_TARGET, RAISE_FRAMES * 2), [1, 2]);
        let over = Sample { card_floor: Some(MOST_PRESSURE), ..CALM };
        for _ in 0..10 {
            assert!(run(&mut p, over, RAISE_FRAMES - 1).is_empty());
            assert_eq!(p.step(OVER_TARGET), None);
        }
        assert_eq!(run(&mut p, over, RAISE_FRAMES * 2), [3, 4]);
        assert!(run(&mut p, OVER_TARGET, LOWER_FRAMES - 1).is_empty());
        assert_eq!(p.step(over), None);
        assert!(run(&mut p, OVER_TARGET, LOWER_FRAMES - 1).is_empty());
        assert_eq!(p.step(OVER_TARGET), Some(3));
        assert_eq!(run(&mut p, over, RAISE_FRAMES), [4]);
        assert!(run(&mut p, OVER_TARGET, LOWER_FRAMES * 2 - 1).is_empty());
        assert_eq!(p.step(OVER_TARGET), Some(3));
    }

    #[test]
    fn a_lowering_undone_soon_after_asks_for_a_longer_calm() {
        let mut p = Pressure::default();
        run(&mut p, PRESSED, RAISE_FRAMES * 2);
        assert_eq!(p.level, 2);
        assert_eq!(run(&mut p, CALM, LOWER_FRAMES), [1]);
        // Pressed again at once: a bounce.
        assert_eq!(run(&mut p, PRESSED, RAISE_FRAMES), [2]);
        assert_eq!(p.bounces, 1);
        assert!(run(&mut p, CALM, LOWER_FRAMES * 2 - 1).is_empty());
        assert_eq!(run(&mut p, CALM, 1), [1]);
        // Bounces are bounded.
        for _ in 0..10 {
            run(&mut p, PRESSED, RAISE_FRAMES);
            run(&mut p, CALM, LOWER_FRAMES << MOST_BOUNCES);
        }
        assert!(p.bounces <= MOST_BOUNCES);
    }
}

// ---- The texture room asked for and the VRAM guard (from VIctory Bogdy V2.1/V2.2) ----

/// A lower target as a share of the budget (`SUSPECT_VRAM_TARGET_PCT`, 50 to
/// 95). Unset: the target above. A lower target drops the kept mip textures sooner.
fn target_percent() -> Option<u64> {
    static PCT: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    *PCT.get_or_init(|| {
        let pct = std::env::var("SUSPECT_VRAM_TARGET_PCT").ok()?.trim().parse::<u64>().ok().map(|p| p.clamp(50, 95));
        if let Some(pct) = pct {
            tracing::info!(pct, "card memory: texture room from the launcher, target {pct}% of the budget (SUSPECT_VRAM_TARGET_PCT)");
        }
        pct
    })
}

/// The VRAM guard (`SUSPECT_VRAM_GUARD`: `=0` off, `=1` on). With it on, a use above
/// [`GUARD_ENTER_PCT`] of the budget drops the kept mip textures (a cache:
/// they are read again when needed) to [`GUARD_FLOOR`] and gives back empty
/// texture heaps until the use is under [`GUARD_LEAVE_PCT`]
/// (`crate::mips` `Store::trim`); and `SUSPECT_VRAM_TARGET_PCT` (the
/// launcher's texture room) cannot ask for more than [`GUARD_TARGET_MOST`].
/// With `SUSPECT_VRAM_GUARD` unset it follows `SUSPECT_NV_VRAM_GUARD`
/// ([`guard_rule`]; unset: off), which the launcher's adaptive profile sets.
pub(crate) fn guard_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if let Some(&on) = ON.get() {
        return on;
    }
    // The card is the one `crate::vendor::card` settles on once (the
    // adapter's pick, then the device's: the same card).
    let asked = parse_guard(bogdy_core::switches::var("SUSPECT_VRAM_GUARD").as_deref());
    let vendor = crate::vendor::card_vendor();
    let nv = (asked.is_none() && vendor == Some(crate::vendor::NVIDIA))
        .then(|| bogdy_core::switches::var("SUSPECT_NV_VRAM_GUARD"))
        .flatten();
    let (on, by_budget) = match guard_rule(asked, vendor, nv.as_deref()) {
        Some(on) => (on, None),
        // `auto`: by the first budget the system gives, then for the run (as
        // `share_pool`); off until there is one. (`fresh_figures` takes no
        // lock: `Figures::target` asks for the guard under the look's.)
        None => match fresh_figures() {
            Some(f) => (f.budget < SHARE_UNDER, Some(f.budget)),
            None => return false,
        },
    };
    *ON.get_or_init(|| {
        if nv.is_some() {
            tracing::info!(
                on,
                asked = nv.as_deref().unwrap_or_default(),
                budget_mb = by_budget.map(|b| b >> 20),
                "card memory: NVIDIA card, VRAM guard by SUSPECT_NV_VRAM_GUARD (experimental; auto: on under 10 GiB of \
                 budget)"
            );
        }
        tracing::info!(
            on,
            enter_pct = GUARD_ENTER_PCT,
            leave_pct = GUARD_LEAVE_PCT,
            floor_mb = GUARD_FLOOR >> 20,
            "card memory: VRAM guard (SUSPECT_VRAM_GUARD) - over the enter line the kept mip \
             textures drop to the floor and empty texture heaps are given back"
        );
        
        on
    })
}

/// [`guard_on`]'s rule from `SUSPECT_VRAM_GUARD` (`asked`), the card's vendor
/// and, on an NVIDIA card, `SUSPECT_NV_VRAM_GUARD` (`nv`): the asked value on
/// any card; else on NVIDIA `1`/`on` on, `auto` by the budget (`None`: on
/// under [`SHARE_UNDER`]), anything else (or unset) off; on other cards off.
fn guard_rule(asked: Option<bool>, vendor: Option<u32>, nv: Option<&str>) -> Option<bool> {
    if let Some(on) = asked {
        return Some(on);
    }
    match vendor {
        Some(crate::vendor::NVIDIA) => match nv.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
            Some("auto") => None,
            Some("1" | "on" | "true" | "yes") => Some(true),
            _ => Some(false),
        },
        _ => Some(false),
    }
}

#[cfg(test)]
#[test]
fn should_guard_an_nvidia_card_only_when_its_own_switch_asks() {
    use crate::vendor::{INTEL, NVIDIA};
    // NVIDIA: off unless its switch asks; `SUSPECT_VRAM_GUARD` still rules.
    assert_eq!(guard_rule(None, Some(NVIDIA), None), Some(false));
    assert_eq!(guard_rule(None, Some(NVIDIA), Some("0")), Some(false));
    assert_eq!(guard_rule(None, Some(NVIDIA), Some("maybe")), Some(false));
    assert_eq!(guard_rule(None, Some(NVIDIA), Some(" On ")), Some(true));
    assert_eq!(guard_rule(None, Some(NVIDIA), Some("AUTO")), None);
    assert_eq!(guard_rule(Some(true), Some(NVIDIA), None), Some(true));
    assert_eq!(guard_rule(Some(false), Some(NVIDIA), Some("1")), Some(false));
    // Other cards: as before.
    assert_eq!(guard_rule(None, Some(INTEL), Some("1")), Some(false));
    assert_eq!(guard_rule(None, None, Some("auto")), Some(false));
    assert_eq!(guard_rule(Some(true), Some(INTEL), None), Some(true));
}

/// `SUSPECT_VRAM_GUARD`: `0`/`off` off, `1`/`on` on; anything else (or unset): [`guard_rule`]'s.
fn parse_guard(value: Option<&str>) -> Option<bool> {
    match value?.trim().to_ascii_lowercase().as_str() {
        "0" | "off" | "false" | "no" => Some(false),
        "1" | "on" | "true" | "yes" => Some(true),
        _ => None,
    }
}

/// The use, as a share of the budget, over which the guard acts.
pub(crate) const GUARD_ENTER_PCT: u64 = 90;
/// The use under which the guard stops.
pub(crate) const GUARD_LEAVE_PCT: u64 = 85;
/// The most kept mip textures the guard leaves.
pub(crate) const GUARD_FLOOR: u64 = 256 << 20;
/// The highest `SUSPECT_VRAM_TARGET_PCT` with the guard on.
pub(crate) const GUARD_TARGET_MOST: u64 = 88;
/// Guard events (entries over the line) so far.
pub(crate) static GUARD_EVENTS: AtomicU64 = AtomicU64::new(0);

/// The guard's next state from `active` and the figures: (active now,
/// entered just now). Enters above [`GUARD_ENTER_PCT`], leaves below
/// [`GUARD_LEAVE_PCT`]; a budget of 0 leaves it as it was.
pub(crate) fn guard_step(active: bool, used: u64, budget: u64) -> (bool, bool) {
    if budget == 0 {
        return (active, false);
    }
    let pct = u128::from(used) * 100 / u128::from(budget);
    if !active && pct > u128::from(GUARD_ENTER_PCT) {
        (true, true)
    } else if active && pct < u128::from(GUARD_LEAVE_PCT) {
        (false, false)
    } else {
        (active, false)
    }
}

#[cfg(test)]
mod vram_guard_tests {
    use super::*;

    #[test]
    fn should_parse_the_guard_switch_and_leave_unset_to_the_card() {
        assert_eq!(parse_guard(None), None);
        assert_eq!(parse_guard(Some("")), None);
        assert_eq!(parse_guard(Some(" 0 ")), Some(false));
        assert_eq!(parse_guard(Some("off")), Some(false));
        assert_eq!(parse_guard(Some("1")), Some(true));
        assert_eq!(parse_guard(Some("maybe")), None);
    }

    #[test]
    fn should_enter_over_90_and_leave_under_85_percent() {
        assert_eq!(guard_step(false, 90, 100), (false, false));
        assert_eq!(guard_step(false, 91, 100), (true, true));
        assert_eq!(guard_step(true, 97, 100), (true, false));
        assert_eq!(guard_step(true, 85, 100), (true, false));
        assert_eq!(guard_step(true, 84, 100), (false, false));
        assert_eq!(guard_step(false, 5, 0), (false, false));
        assert_eq!(guard_step(true, 5, 0), (true, false));
        // 16 GB in bytes: no overflow.
        let budget = 15_400u64 << 20;
        assert_eq!(guard_step(false, budget / 100 * 97, budget), (true, true));
    }
}

