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

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use crate::hostmem::Pool;

pub(crate) mod growth;
pub(crate) mod placeline;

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
        // V3.0 (T8, `BOGDY_CORE_V3`): the core's soft limit, the one budget
        // every reader goes by; the launcher's texture room still bounds it.
        if crate::core3::on() {
            return self.core_limits().soft;
        }
        // VIctory Bogdy (AMD path, V2.1): the launcher's texture room
        // (BOGDY_VRAM_TARGET_PCT, held at 88% with the guard on) or the AMD
        // card's own share (BOGDY_AMD_VRAM_PCT, 88% by default). Other cards:
        // upstream's target, unless BOGDY_VRAM_TARGET_PCT asks.
        let asked = target_percent().map(|pct| if guard_on() { pct.min(GUARD_TARGET_MOST) } else { pct });
        // V3.0 (T1): less the room frame generation will take, while it is
        // asked for and not made yet ([`fg_reserve`]).
        self.target_at(asked.or_else(amd_target_percent)).saturating_sub(FG_RESERVE.load(Relaxed))
    }

    /// V3.0 (T8): the core's limits of this budget (`crate::core3::budget`),
    /// with the launcher's texture room (`BOGDY_VRAM_TARGET_PCT`) if asked.
    pub(crate) fn core_limits(&self) -> crate::core3::budget::Limits {
        crate::core3::budget::now(self.budget, target_percent())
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

    /// The free space the streamed textures' heaps are held at while the
    /// use is near the target (`crate::mips` `Store::trim`): what the
    /// textures of the next frames take with no heap made. A sixteenth of
    /// the budget, between [`RESERVE_LEAST`] and [`RESERVE_MOST`].
    pub(crate) fn reserve(&self) -> u64 {
        (self.budget / 16).clamp(RESERVE_LEAST, RESERVE_MOST)
    }

    /// The reserve the kept textures' trim goes by (`crate::mips`
    /// `Store::trim`): [`Self::reserve`], or less where
    /// `BOGDY_AMD_TRIM_RESERVE_MB` bounds it ([`trim_reserve_cap`]). The
    /// other readers of the reserve (`crate::poolheap`) keep
    /// [`Self::reserve`].
    pub(crate) fn trim_reserve(&self) -> u64 {
        trim_reserve_of(self.reserve(), trim_reserve_cap())
    }

    /// The free space the trim asks of the streamed textures' heaps: the
    /// use and [`Self::trim_reserve`] past the target.
    pub(crate) fn trim_asked(&self) -> u64 {
        trim_asked_of(self.used, self.trim_reserve(), self.target())
    }
}

/// [`Figures::trim_reserve`]'s rule: the reserve, bounded by `cap` if any.
fn trim_reserve_of(reserve: u64, cap: Option<u64>) -> u64 {
    cap.map_or(reserve, |cap| reserve.min(cap))
}

/// [`Figures::trim_asked`]'s rule.
fn trim_asked_of(used: u64, reserve: u64, target: u64) -> u64 {
    used.saturating_add(reserve).saturating_sub(target)
}

/// V2.7 (AMD card only; off by default, for an A/B in play):
/// `BOGDY_AMD_TRIM_RESERVE_MB=<0-1024>` bounds the reserve the kept textures'
/// trim asks free in the streamed textures' heaps to that many MB. On a 16 GB
/// card the reserve is a sixteenth of the budget (843 MB of 13486); with the
/// use above the target that free space is never reached, and the trim drops
/// kept textures the title then reads again. Unset, empty, out of range or
/// on another card: the reserve as before. Read once.
fn trim_reserve_cap() -> Option<u64> {
    static CAP: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    *CAP.get_or_init(|| {
        let raw = bogdy_core::switches::var("BOGDY_AMD_TRIM_RESERVE_MB");
        let cap = parse_trim_reserve(crate::vendor::card_vendor(), raw.as_deref());
        match (cap, raw.as_deref().map(str::trim).filter(|v| !v.is_empty())) {
            (Some(cap), _) => tracing::info!(
                cap_mb = cap >> 20,
                "card memory: the kept textures' trim asks at most {} MB free in the texture heaps \
                 (BOGDY_AMD_TRIM_RESERVE_MB; unset: a sixteenth of the budget, 256-1024 MB)",
                cap >> 20
            ),
            (None, Some(value)) => tracing::warn!(
                value,
                "card memory: BOGDY_AMD_TRIM_RESERVE_MB takes 0 to 1024 on an AMD card; the reserve stays as before"
            ),
            (None, None) => {}
        }
        cap
    })
}

/// [`trim_reserve_cap`]'s rule: the card's vendor and the switch's value.
fn parse_trim_reserve(vendor: Option<u32>, raw: Option<&str>) -> Option<u64> {
    if vendor != Some(crate::vendor::AMD) {
        return None;
    }
    raw?.trim().parse::<u64>().ok().filter(|&mb| mb <= RESERVE_MOST >> 20).map(|mb| mb << 20)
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
/// gave, and the bytes of the streamed textures' heaps then.
struct Look {
    frame: u64,
    at: Option<Instant>,
    figures: Option<Figures>,
    heaps: u64,
    placed: u64,
}

static LOOK: Mutex<Look> = Mutex::new(Look { frame: 0, at: None, figures: None, heaps: 0, placed: 0 });

/// The most the card's use was at any look (the closing line's).
static USED_PEAK: AtomicU64 = AtomicU64::new(0);

/// The most the system counted in use on the card at any look, in bytes.
pub(crate) fn used_peak() -> u64 {
    USED_PEAK.load(Relaxed)
}

/// The figures of this frame and the streamed textures' heaps' bytes at the
/// look that gave them; the system is asked at the first call of a frame
/// (and after [`HELD`] where none begins). `None`: the system reports none.
fn look() -> (Option<Figures>, u64) {
    let mut l = LOOK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    refresh_look(&mut l);
    (l.figures, l.heaps)
}

fn refresh_look(l: &mut Look) {
    let frame = crate::frame::current();
    if l.at.is_some_and(|at| l.frame == frame && at.elapsed() < HELD) {
        return;
    }
    l.figures = fresh_figures();
    if let Some(f) = l.figures {
        USED_PEAK.fetch_max(f.used, Relaxed);
    }
    l.heaps = crate::texheap::bytes().map_or(0, |[heaps, _]| heaps);
    l.placed = 0;
    // V3.0 (T1): the frame generation reserve, once a look.
    FG_RESERVE.store(fg_reserve_of(fg_reserve_bytes(), crate::dlssfg::generation_pending()), Relaxed);
    let now = Instant::now();
    FIRST_LOOK.get_or_init(|| now);
    (l.frame, l.at) = (frame, Some(now));
    add(LOOKS, 1);
    if l.figures.is_some_and(|f| f.used > f.target()) {
        add(LOOKS_OVER, 1);
    }
}

/// V3.0 (T1, FidelityFX #197): the card memory held back from the target for
/// frame generation while it is asked for and not made yet; 0 otherwise
/// (once made, its memory is in the use). Set at each look.
static FG_RESERVE: AtomicU64 = AtomicU64::new(0);

/// The default of [`fg_reserve_bytes`]: AMD's FSR 4 manual gives 410 MB for
/// frame generation at 4K; one run at 2560x1440 measured 129 MB in its pool
/// plus what AMD's runtime makes outside the layer's pools (its swap chain's
/// own surfaces); 256 MB covers 1440p with margin and most of 4K.
pub(crate) const FG_RESERVE_DEFAULT: u64 = 256 << 20;

/// [`FG_RESERVE`]'s rule: `bytes` while frame generation is `pending`.
fn fg_reserve_of(bytes: u64, pending: bool) -> u64 {
    if pending { bytes } else { 0 }
}

/// V3.0 (T1) `BOGDY_FG_VRAM_RESERVE_MB` (FidelityFX #197): what the target
/// holds back for frame generation before it is made, so that the kept
/// textures and the streamed ones do not fill the card first and leave it
/// short (on a full card AMD's generation ran slower than none). Unset:
/// [`FG_RESERVE_DEFAULT`]; `0`: off; at most 1024. Read once, said once.
/// V3.0 B/C: also the memory core's reserve (`crate::core3::budget`), the
/// one value with `BOGDY_CORE_V3=1` (there it is taken off the soft limit
/// less what frame generation holds, and [`FG_RESERVE`] is not used).
pub(crate) fn fg_reserve_bytes() -> u64 {
    static BYTES: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *BYTES.get_or_init(|| {
        let bytes = parse_fg_reserve(bogdy_core::switches::var("BOGDY_FG_VRAM_RESERVE_MB").as_deref());
        tracing::info!(
            reserve_mb = bytes >> 20,
            "card memory: {} MB of the target held for frame generation while it is asked for and not made yet \
             (BOGDY_FG_VRAM_RESERVE_MB; 0 = off)",
            bytes >> 20
        );
        bytes
    })
}

/// Audit A #4: the card budget above which the three T1 switches that let
/// the layer keep more on the card (`BOGDY_PRESSURE_REUSABLE`,
/// `BOGDY_PRESSURE_KEEP_NEAR`, `BOGDY_TRIM_REACTIVE`) are on by default.
/// They were measured on a 16 GB card only; at 10 GB or less (an 8 GB card
/// has a budget of about 7) each one, unset, stays off as V2.8, so the card
/// is not run past its budget into WDDM paging. Set to anything but `0` it
/// is on whatever the card; `0` is off.
pub(crate) const FILLING_TRIO_OVER: u64 = 10 << 30;

/// [`filling_switch`]'s rule: `raw` the switch's value, `budget` the card's
/// budget when known. `None`: not decided yet (unset, no budget read).
pub(crate) fn filling_switch_on(raw: Option<&str>, budget: Option<u64>) -> Option<bool> {
    match raw.map(str::trim).filter(|v| !v.is_empty()) {
        Some(v) => Some(v != "0"),
        None => budget.map(|b| b > FILLING_TRIO_OVER),
    }
}

/// Audit A #4: one of the VRAM-filling trio ([`FILLING_TRIO_OVER`]),
/// decided once (with the card's budget, or the switch alone) and said once
/// with why; `what` names what it does on and off, for the line. Off (not
/// kept) while the budget is not known yet and the switch is unset.
pub(crate) fn filling_switch(name: &str, cell: &std::sync::OnceLock<bool>, what: (&str, &str)) -> bool {
    if let Some(&on) = cell.get() {
        return on;
    }
    let raw = bogdy_core::switches::var(name);
    let budget = if raw.as_deref().is_some_and(|v| !v.trim().is_empty()) { None } else { fresh_figures().map(|f| f.budget) };
    let Some(on) = filling_switch_on(raw.as_deref(), budget) else {
        return false;
    };
    *cell.get_or_init(|| {
        let why = match (raw.as_deref().map(str::trim).filter(|v| !v.is_empty()), budget) {
            (Some(v), _) => format!("{name}={v} set"),
            (None, Some(b)) => format!(
                "unset, card budget {} MB {} {} MB (audit A #4: on by default only above it)",
                b >> 20,
                if b > FILLING_TRIO_OVER { "above" } else { "at or below" },
                FILLING_TRIO_OVER >> 20
            ),
            (None, None) => String::from("unset"),
        };
        tracing::info!(on, switch = name, "{}: {} ({why}; {name}=1 on, 0 off)", if on { "on" } else { "off" }, if on { what.0 } else { what.1 });
        on
    })
}

/// [`fg_reserve_bytes`]'s rule.
fn parse_fg_reserve(raw: Option<&str>) -> u64 {
    match raw.map(str::trim).filter(|v| !v.is_empty()) {
        None => FG_RESERVE_DEFAULT,
        Some(v) => v.parse::<u64>().ok().filter(|&mb| mb <= 1024).map_or(FG_RESERVE_DEFAULT, |mb| mb << 20),
    }
}

/// Sample after a large allocation without resetting this frame's placement accounting.
pub(crate) fn fresh_figures() -> Option<Figures> {
    let asked = ASKED.load(Relaxed);
    crate::host::host().and_then(|h| h.video_memory()).map(|[system, used, ..]| Figures {
        budget: if asked == 0 { system } else { system.min(asked) },
        system,
        used,
    })
}

/// The figures of a system budget and use read by the caller (the start's
/// line, `crate::host`), with the launch's budget where it is lower.
pub(crate) fn figures_of(system: u64, used: u64) -> Figures {
    let asked = ASKED.load(Relaxed);
    Figures { budget: if asked == 0 { system } else { system.min(asked) }, system, used }
}

/// The card's memory as the layer goes by it this frame; `None`: the
/// system reports no figures.
pub(crate) fn figures() -> Option<Figures> {
    look().0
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
    let level = PRESSURE_LEVEL.load(Relaxed) as u32;
    let drop = if keep_near() { kept_near_drop(level, band) } else { adaptive_drop(level, band) };
    if drop < adaptive_drop(level, band) {
        KEPT_NEAR_BANDS.fetch_add(1, Relaxed);
    }
    texture_drop().max(drop)
}

/// V3.0 (T1): bands the pressure would have thinned and [`keep_near`] kept
/// whole, since the start (the closing line's).
static KEPT_NEAR_BANDS: AtomicU64 = AtomicU64::new(0);

/// [`KEPT_NEAR_BANDS`].
pub(crate) fn kept_near_bands() -> u64 {
    KEPT_NEAR_BANDS.load(Relaxed)
}

/// V3.0 (T1) `BOGDY_PRESSURE_KEEP_NEAR` (on unless `0`): the streaming
/// pressure never thins the near and middle bands (2 and 3, where the trees
/// and the foliage in view are) below [`MOST_PRESSURE`]. The band choice
/// (`apps/bogdy` `hooks.rs` `stream_band`) gets a distance and thresholds,
/// never the texture: the title's class of a texture (tree, foliage) is not
/// known there, so the exemption goes by screen use, as the near bands are
/// what the player looks at. The far bands are thinned as before. At
/// [`MOST_PRESSURE`] (the card past the system's budget, or the title's
/// pool refusing without end: paging or missing models) every band is
/// thinned as before. The player's own texture detail
/// ([`ask_texture_drop`]) is not touched. Audit A #4: on by default only on
/// a card whose budget is above [`FILLING_TRIO_OVER`] ([`filling_switch`]).
fn keep_near() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    filling_switch(
        "BOGDY_PRESSURE_KEEP_NEAR",
        &ON,
        (
            "streaming pressure: near and middle streamed textures (trees and foliage in view) keep their detail below the last level",
            "streaming pressure: near and middle streamed textures are thinned by distance, as V2.8",
        ),
    )
}

/// [`adaptive_drop`] with the near bands kept ([`keep_near`]):
///
/// | level | bands 0-1 (far) | band 2 | band 3 (near) |
/// |-------|-----------------|--------|---------------|
/// | 0     | 0               | 0      | 0             |
/// | 1     | 1               | 0      | 0             |
/// | 2     | 1               | 0      | 0             |
/// | 3     | 2               | 0      | 0             |
/// | 4     | 2               | 2      | 2             |
pub(crate) fn kept_near_drop(level: u32, band: u32) -> u32 {
    if level >= MOST_PRESSURE || band <= 1 { adaptive_drop(level, band) } else { 0 }
}

/// Bands chosen since the start, for the pressure's periodic line.
static BAND_CALLS: AtomicU64 = AtomicU64::new(0);

/// The levels the streaming pressure `level` takes off a texture in `band`:
/// the farthest bands first, the nearest last, so what is in front of the
/// camera keeps its detail longest.
///
/// | level | bands 0-1 (far) | band 2 | band 3 (near) |
/// |-------|-----------------|--------|---------------|
/// | 0     | 0               | 0      | 0             |
/// | 1     | 1               | 0      | 0             |
/// | 2     | 1               | 1      | 0             |
/// | 3     | 2               | 1      | 1             |
/// | 4     | 2               | 2      | 2             |
/// (upstream PR #5691.)
pub(crate) fn adaptive_drop(level: u32, band: u32) -> u32 {
    let far = band <= 1;
    match level {
        0 => 0,
        1 => u32::from(far),
        2 => u32::from(band <= 2),
        3 => 1 + u32::from(far),
        _ => MOST_TEXTURE_DROP,
    }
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
/// with refusals the elastic budget cannot absorb or the card's use past its target;
/// down one after a calm of [`LOWER_FRAMES`] frames (no refusals, the pool
/// under nine tenths of its budget, the card under its target), the calm
/// asked for doubling each time a lowering is undone soon after
/// ([`BOUNCE_FRAMES`]), up to [`MOST_BOUNCES`] doublings. A card with room
/// stays at level 0: nothing changes there.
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
}

/// One frame's figures for [`Pressure::step`].
/// (upstream PR #5691.)
#[derive(Debug, Clone, Copy)]
pub(crate) struct Sample {
    /// Refusals remaining after accounting for an increase in the pool budget.
    pub(crate) refused: u64,
    /// The pool's use in thousandths of its budget.
    pub(crate) pool_milli: u64,
    /// The card's use is past the layer's target.
    pub(crate) card_over: bool,
    /// The card's use is past the system's VRAM budget (Windows paging risk).
    pub(crate) card_over_budget: bool,
}

pub(crate) const MOST_PRESSURE: u32 = 4;
/// The most the card past its target (but still within the OS budget) raises
/// the pressure to (far and middle bands thinned, the nearest whole).
const CARD_OVER_MOST: u32 = 2;
const RAISE_FRAMES: u32 = 8;
const LOWER_FRAMES: u32 = 450;
const BOUNCE_FRAMES: u32 = 300;
const MOST_BOUNCES: u32 = 3;

impl Default for Pressure {
    fn default() -> Self {
        Self::NEW
    }
}

impl Pressure {
    /// At level 0, with no lowering behind it.
    const NEW: Pressure = Pressure { level: 0, hot: 0, calm: 0, bounces: 0, since_lower: u32::MAX };

    /// Steps by one frame's figures; the new level if it changed.
    pub(crate) fn step(&mut self, s: Sample) -> Option<u32> {
        self.since_lower = self.since_lower.saturating_add(1);
        // The card past its target (but under the OS budget) raises only to
        // CARD_OVER_MOST and holds there so near textures stay sharp. Once
        // VRAM use actually exceeds the OS budget (`card_over_budget`), paging
        // into system RAM causes multi-second hitches, so allow stepping all
        // the way to MOST_PRESSURE (even when the user already set 1 level down).
        let card_cap = if s.card_over_budget { MOST_PRESSURE } else { CARD_OVER_MOST };
        let card_pressed = (s.card_over || s.card_over_budget) && self.level < card_cap;
        let pressed = s.refused > 0 || card_pressed;
        if pressed {
            self.calm = 0;
            self.hot += 1;
            if self.hot >= RAISE_FRAMES && self.level < MOST_PRESSURE {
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
        if s.pool_milli >= 900 || ((s.card_over || s.card_over_budget) && self.level <= card_cap) {
            // Full but taking what it asks: hold.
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
/// The frame the pressure was last stepped in.
static PRESSURE_FRAME: AtomicU64 = AtomicU64::new(u64::MAX);
/// The pressure, cumulative refusal counts and observations since the last summary.
static PRESSURE: Mutex<(Pressure, Refusals, BudgetWindow)> =
    Mutex::new((Pressure::NEW, Refusals { budget: 0, space: 0 }, BudgetWindow::EMPTY));

/// A brief spike or budget cut can be gone by the next summary (#1236, #1239).
/// Adapted from hodenbaer's BOGDY #1201 (1d8e69f1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BudgetWindow {
    samples: u64,
    over_target: u64,
    at_budget: u64,
    min_headroom_mb: Option<i64>,
    refused: u64,
}

impl BudgetWindow {
    const EMPTY: Self = Self { samples: 0, over_target: 0, at_budget: 0, min_headroom_mb: None, refused: 0 };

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
    growth::tick(card);
    // Only this function accesses PRESSURE, always by try_lock. Serialize
    // the sample and elastic step so two ticks cannot consume the same event.
    let Ok(mut g) = PRESSURE.try_lock() else { return };
    let Some((budget_total, space_total, used, budget)) = crate::pager::pressure_sample() else { return };
    let (p, seen, window) = &mut *g;
    let delta = seen.sample(budget_total, space_total);
    let refused = delta.budget.saturating_add(delta.space);
    let next_budget = card.and_then(|f| crate::pager::elastic_tick(f.used, texture_heap_room(), f.target(), delta.budget));
    let card_over = card.is_some_and(|f| {
        if crate::core3::on() {
            // V3.0 (T8, audit H1): the cache and the free space of the layer's
            // heaps are given up before any texture is thinned. The core
            // governs; T1's reusable room is not added on top.
            crate::core3::budget::presses(f.used, reclaimable(), f.core_limits())
        } else {
            // V3.0 (T1, `BOGDY_PRESSURE_REUSABLE`): the kept textures and the
            // free space of the buffer heaps are reusable too, not occupied.
            let room = texture_heap_room().saturating_add(reusable_room());
            card_presses(&f, room, guard_on() && !pressure_at_target())
        }
    });
    let pool_milli = if budget == 0 { 0 } else { (u128::from(used) * 1000 / u128::from(budget)) as u64 };
    let shortage = shortage(refused, delta.space, budget, next_budget);
    let card_over_budget = card.is_some_and(|f| f.used > f.budget);
    let stepped = p.step(Sample { refused: shortage, pool_milli, card_over, card_over_budget });
    // V2.7: frames at each level, for the closing line; the player is told
    // once a run when textures start to be thinned (log only).
    PRESSURE_FRAMES[p.level.min(MOST_PRESSURE) as usize].fetch_add(1, Relaxed);
    if p.level >= 1 {
        // (V2.7: under pressure `BOGDY_RETIRE_HOLD` keeps nothing past V2.6's own condition.)
        crate::host::drain_held();
    }
    if let Some(level) = stepped {
        say_thinning(level);
        PRESSURE_LEVEL.store(u64::from(level), Relaxed);
        tracing::info!(
            level,
            pool_mb = used >> 20,
            budget_mb = budget >> 20,
            refused,
            shortage,
            card_over,
            card_over_budget,
            "streaming pressure: far streamed textures thinned to level {level} of {MOST_PRESSURE} (0: as the title \
             chooses); the nearest keep their detail longest"
        );
    }
    if let Some((f, interval)) = window.observe(frame, card, refused) {
        let level = p.level;
        drop(g);
        summary(level, used, budget, refused, f, interval);
    }
}

/// Whether the card's use presses the streaming pressure. V2.3, with the
/// VRAM guard on (AMD): the free room of the texture heaps, where the next
/// textures go, is not counted as used, and the line is the guard's enter
/// line (90%) where the target is lower. At the 88% target a 16 GB card
/// thinned far and middle textures (level 2) with the title's pool at 40%
/// of its budget: they sharpened in front of the player.
fn card_presses(f: &Figures, room: u64, guarded: bool) -> bool {
    if !guarded {
        return f.used > f.target();
    }
    f.used.saturating_sub(room) > f.target().max(f.budget / 100 * GUARD_ENTER_PCT)
}

/// V3.0 (T1) `BOGDY_PRESSURE_REUSABLE` (on unless `0`): what the card's use
/// holds that the layer can reuse without thinning a texture, besides the
/// texture heaps' free room ([`texture_heap_room`], counted as before): the
/// kept mip textures (a cache, `crate::mips::kept_bytes`, dropped first by
/// the trim and the guard) and the free space of the buffer heaps
/// (`crate::hostmem::buffer_heaps_free_on_card`). In the runs of 19-12 these
/// were 1.2-1.5 GB and 250-640 MB counted as occupied, and the pressure
/// thinned far textures (trees with them) 450-920 frames a run with them
/// there. 0 with the switch off. The brake past the system's budget
/// (`card_over_budget`) is the same either way.
fn reusable_room() -> u64 {
    reusable_room_of(pressure_reusable(), crate::mips::kept_bytes(), crate::hostmem::buffer_heaps_free_on_card())
}

/// [`reusable_room`]'s rule.
fn reusable_room_of(on: bool, kept: u64, buffer_free: u64) -> u64 {
    if on { kept.saturating_add(buffer_free) } else { 0 }
}

/// [`reusable_room`]'s switch, decided once and said once (audit A #4: on by
/// default only above [`FILLING_TRIO_OVER`], [`filling_switch`]).
fn pressure_reusable() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    filling_switch(
        "BOGDY_PRESSURE_REUSABLE",
        &ON,
        (
            "streaming pressure: kept mip textures and free buffer heap space count as reusable room, not as occupied",
            "streaming pressure: kept mip textures and free buffer heap space count as occupied, as V2.8",
        ),
    )
}

/// V3.0 (T8): what the layer can give up without thinning a texture: the
/// kept mip textures and the free space of the layer's heaps on the card,
/// less one texture heap (the allocator keeps one empty).
pub(crate) fn reclaimable() -> u64 {
    let free = crate::hostmem::now().free[crate::hostmem::Place::Card as usize];
    crate::mips::kept_bytes().saturating_add(free.saturating_sub(crate::texheap::block()))
}

/// `BOGDY_PRESSURE_AT_TARGET=1`: the card presses past the target, as before
/// V2.3.
fn pressure_at_target() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("BOGDY_PRESSURE_AT_TARGET").is_ok_and(|v| v.trim() == "1"))
}

/// Free space in the texture heaps the pool's next textures are placed in,
/// less one heap (the allocator keeps one empty): room under the card's
/// target for the elastic budget (`crate::pager`).
/// (upstream PR #5691.)
pub(crate) fn texture_heap_room() -> u64 {
    crate::texheap::bytes().map_or(0, |[heaps, taken]| {
        heaps.saturating_sub(taken).saturating_sub(crate::texheap::block())
    })
}

/// Frames between two [`summary`] lines (about half a minute at 30).
const SUMMARY_FRAMES: u64 = 900;

/// The card's memory in one line, in every build: the use against the
/// budget and target, the streamed textures' heaps and what they hold, the
/// compaction (`crate::mips` `compact`), the pool and the pressure. The
/// figures a run on a small card is judged by.
/// (upstream #5691.)
fn summary(level: u32, pool: u64, pool_budget: u64, refused: u64, f: Figures, interval: BudgetWindow) {
    let mb = |b: u64| b >> 20;
    let (heaps, taken) = crate::texheap::blocks()
        .zip(crate::texheap::bytes())
        .map_or((0, 0), |([_, pooled, all], [_, taken])| (pooled, taken.saturating_sub(all.saturating_sub(pooled))));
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
    // V2.7: the required class split, at the end of the fields (the scripts
    // read `card_mb` and `budget_mb` in this order).
    let s = split(&a, &f);
    say_floor(s.engine + s.outside, s.engine, &f);
    // 3.1 Deluxe: the base rate, the PC's memory in use by the card, what waits
    // for title lists, and what has grown most ([`growth`]).
    let (base_fps, shared, grew) = growth::said(&f);
    tracing::info!(
        pools = %pools,
        free_in_layer_heaps_mb = free,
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
        // (Each host pipeline's code lies in the card's memory in no pool:
        // what the driver holds grows with them.)
        pipelines = { let [made, loaded, ..] = crate::pipeline::host_counts(); made + loaded },
        required_engine_mb = mb(s.engine),
        required_outside_mb = mb(s.outside),
        allocated_mb = mb(s.allocated),
        texture_heaps_free_mb = mb(texture_heap_room()),
        buffer_heaps_free_mb = mb(crate::hostmem::buffer_heaps_free_on_card()),
        guard_trips = GUARD_EVENTS.load(Relaxed),
        guard_spared = GUARD_SPARED.load(Relaxed),
        base_fps = format_args!("{base_fps:.1}"),
        shared_mb = mb(shared),
        waiting_objects = crate::host::list_fence_counts()[1],
        grew_most = %grew,
        "card memory summary"
    );
    #[cfg(feature = "diagnostics")]
    placeline::pressure_log::summary();
}

/// V3.0: the room a live upscaler change must leave under the card's target. Its
/// new resources (alias pool, history, outputs) come before the old ones go: an RX
/// 9070 XT went 1,373 -> 2,391 MB of alias pool, up to 3,609 MB, and lost the
/// device (skuza-oss/vodka issue #3340).
const UPSCALER_CHANGE_ROOM: u64 = 1 << 30;

/// `BOGDY_UPSCALER_VRAM_REFUSE` (on by default; `0` lets every live change
/// through, as before V3.0). Read once.
fn upscaler_vram_refuse_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("BOGDY_UPSCALER_VRAM_REFUSE").is_ok_and(|v| matches!(v.trim(), "0" | "off")))
}

/// Whether a live upscaler change is refused for these figures: the use and
/// [`UPSCALER_CHANGE_ROOM`] past the target, the card over its budget, or the
/// streaming pressure already raised. No figures: let it through. Pure.
pub(crate) fn upscaler_change_too_tight(f: Option<Figures>, pressure: u32) -> bool {
    pressure >= 1 || f.is_some_and(|f| f.budget != 0 && (f.over_budget() || f.used.saturating_add(UPSCALER_CHANGE_ROOM) > f.target()))
}

/// V3.0 (`BOGDY_UPSCALER_VRAM_REFUSE`, on by default): whether a live change of the
/// upscaler or its scale (F10) is refused now because the card's memory is near its
/// target; the change is saved and taken at the next start instead. Idea from
/// skuza-oss/vodka issue #3340 (hodenbaer: refuse the live change near the budget).
/// Logs each refusal with the figures.
pub fn refuse_live_upscaler_change() -> bool {
    if !upscaler_vram_refuse_on() {
        return false;
    }
    let f = fresh_figures();
    let level = pressure_level();
    let refused = upscaler_change_too_tight(f, level);
    if refused {
        let (used, target) = f.map_or((0, 0), |f| (f.used >> 20, f.target() >> 20));
        tracing::info!(
            card_mb = used,
            target_mb = target,
            pressure = level,
            "upscaler: live change refused, the card's memory is near its target; it applies at the next start \
             (BOGDY_UPSCALER_VRAM_REFUSE=0 applies it now)"
        );
    }
    refused
}

/// The streaming pressure's level now, for the menu and the panel.
/// (upstream PR #5691.)
pub fn pressure_level() -> u32 {
    PRESSURE_LEVEL.load(Relaxed) as u32
}

/// V2.7: frames the pressure was stepped at each level (0 to
/// [`MOST_PRESSURE`]) since the start, for the closing line.
static PRESSURE_FRAMES: [AtomicU64; MOST_PRESSURE as usize + 1] = [const { AtomicU64::new(0) }; MOST_PRESSURE as usize + 1];

/// [`PRESSURE_FRAMES`].
pub(crate) fn pressure_frames() -> [u64; MOST_PRESSURE as usize + 1] {
    std::array::from_fn(|i| PRESSURE_FRAMES[i].load(Relaxed))
}

/// V2.7 (candidate 10, text only): the notices said so far, a bit each
/// ([`thinning_notice`]).
static THINNING_SAID: AtomicU64 = AtomicU64::new(0);

/// The notice for the pressure raised to `level`, once a run each: the
/// first thinning, and the nearest textures thinned too. Its bit and text.
fn thinning_notice(level: u32) -> Option<(u64, &'static str)> {
    match level {
        0 => None,
        MOST_PRESSURE => Some((
            2,
            "card memory: the card's memory is past its budget and every streamed texture, the nearest too, is drawn \
             at lower detail; lowering the texture detail, ray tracing, frame generation or the resolution gives the \
             card room (said once a run)",
        )),
        _ => Some((
            1,
            "card memory: far streamed textures are drawn at lower detail to stay within the card's memory; the \
             nearest keep theirs; lowering the texture detail, ray tracing, frame generation or the resolution gives \
             the card room (said once a run)",
        )),
    }
}

/// Says [`thinning_notice`] for `level` if it was not said yet (a warning in
/// the log; nothing else changes). AMD card only: the other paths are left
/// as they were.
fn say_thinning(level: u32) {
    if let Some((bit, text)) = thinning_notice(level)
        && crate::vendor::card_vendor() == Some(crate::vendor::AMD)
        && THINNING_SAID.fetch_or(bit, Relaxed) & bit == 0
    {
        tracing::warn!(level, "{text}");
    }
}

/// Whether the memory the title's frame cannot do without (`required`, the
/// layer's own and what no pool names) is past the target: then no cache
/// dropped makes room, and textures are thinned whatever the scene. Said
/// once a run (candidate 10, text only), on an AMD card only.
fn say_floor(required: u64, engine: u64, f: &Figures) {
    static SAID: std::sync::Once = std::sync::Once::new();
    if required > f.target() && crate::vendor::card_vendor() == Some(crate::vendor::AMD) {
        SAID.call_once(|| {
            tracing::warn!(
                required_mb = required >> 20,
                engine_mb = engine >> 20,
                outside_mb = required.saturating_sub(engine) >> 20,
                target_mb = f.target() >> 20,
                budget_mb = f.budget >> 20,
                "card memory: what the frame cannot do without is past the target (the layer's own and what no pool \
                 names, as the driver's and the pipelines'); textures will be thinned whatever the scene; a lower \
                 resolution, ray tracing or frame generation off gives the card room (said once a run)"
            );
        });
    }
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
        "not in effect: the title's band choice is not the layer's on this build".to_owned()
    }
}

/// Whether the streamed textures' heaps may grow by `bytes`: the use, with
/// what those heaps grew by since the frame's look, stays at or under the
/// target. With no figures, they may.
pub(crate) fn may_grow(bytes: u64) -> bool {
    let (Some(f), at_look) = look() else { return true };
    let grown = crate::texheap::bytes().map_or(0, |[heaps, _]| heaps.saturating_sub(at_look));
    f.used + grown + bytes <= f.target()
}

/// Whether a copy of title memory of `bytes` may be made in the card's
/// memory instead of the PC's (`crate::shadow`): with it the use stays
/// under four fifths of the budget ([`placement_cap`]). Copies are made as
/// the world loads, before its textures and targets are on the card: the
/// fifth is theirs.
/// With no figures, it may. What was allowed since the frame's look is
/// counted with the use: a load makes many copies between two looks.
pub(crate) fn may_place(bytes: u64) -> bool {
    let mut look = LOOK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    refresh_look(&mut look);
    let Some(f) = look.figures else { return true };
    if bytes > placement_room_since(f, look.placed, upscaler_on()) {
        return false;
    }
    look.placed += bytes;
    true
}

fn placement_room_since(f: Figures, placed: u64, upscaler: bool) -> u64 {
    placement_room_at(f, copies_at_target(), placed, upscaler)
}

/// [`placement_room_since`] with [`copies_at_target`] given.
fn placement_room_at(f: Figures, at_target: bool, placed: u64, upscaler: bool) -> u64 {
    let bound = at_target.then(|| f.target());
    placement_cap_at(f.budget, bound, upscaler).saturating_sub(f.used.saturating_add(placed))
}

/// [`placement_cap`], never past the target (`bound`; none: as V3.1). The
/// target can be under four fifths of the budget: asked for by the player
/// (50% and up), by the texture preset for 8 GB cards (75%) or by the start
/// script's retreat after a hang (75%); the copies are placed up to the four
/// fifths there (#456). At the default 88% nothing changes. The copies past
/// the bound go to the PC's memory, where the card reads them over the bus:
/// that can cost frame rate, on the cards with least memory first.
fn placement_cap_at(budget: u64, bound: Option<u64>, upscaler: bool) -> u64 {
    let cap = placement_cap(budget, upscaler);
    bound.map_or(cap, |target| cap.min(target))
}

/// 3.1 Deluxe `BOGDY_COPIES_AT_TARGET` (off unless `1`, not measured in
/// play): whether the copies of title memory placed on the card stop at the
/// target too, where that is under four fifths of the budget; off: at the
/// four fifths, as V3.1. Read once, said once.
fn copies_at_target() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = copies_at_target_of(bogdy_core::switches::var("BOGDY_COPIES_AT_TARGET").as_deref());
        if on {
            tracing::info!(
                "card memory: copies of title memory placed on the card stop at the memory target where it is under 80% \
                 of the budget (BOGDY_COPIES_AT_TARGET=1); the rest is read from the PC's memory"
            );
        }
        on
    })
}

fn copies_at_target_of(raw: Option<&str>) -> bool {
    parse_guard(raw) == Some(true)
}

/// What the copies leave on a card under [`SHARE_UNDER`] for Ray
/// Reconstruction or frame generation, past the fifth: their own targets
/// and input copies, and what NGX and Streamline make for themselves, which
/// no pool names. An estimate, not a measurement: at a 1440p render the
/// guides are about 100 MB and frame generation's input copies 30 to 45 MB
/// a frame held, and the runtimes' own share is not reported.
const UPSCALER_ROOM: u64 = 512 << 20;

/// The use the copies placed on the card may bring the card's to: four
/// fifths of the budget, less [`UPSCALER_ROOM`] on a card under
/// [`SHARE_UNDER`] with frame generation on. A copy
/// past it is placed in the PC's memory, which costs reads over the bus;
/// past the budget the system pages and the device is removed.
fn placement_cap(budget: u64, upscaler: bool) -> u64 {
    let cap = budget / 10 * 8;
    if upscaler && budget < SHARE_UNDER { cap.saturating_sub(UPSCALER_ROOM) } else { cap }
}

/// Whether frame generation is on, so takes card memory of its own
/// ([`placement_cap`]).
fn upscaler_on() -> bool {
    crate::dlssfg::generated_each() > 0
}

/// Start checking for stranded texture memory once sampled use passes the
/// copy placement cap, or sooner if the card is within 256 MiB of its target.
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
    look.figures.map_or(0, |f| placement_room_since(f, look.placed, upscaler_on()))
}

/// Whether the host copies of the title's alias pool share memory as the
/// title's resources share pages (`crate::poolheap`): on a card whose
/// budget is under [`SHARE_UNDER`]. Sharing saves memory and nothing else,
/// so a card with room keeps a host copy of its own for each resource.
/// `BOGDY_ALIAS_SHARE=1` or `0` says it for the run, whatever the card.
pub(crate) fn share_pool() -> bool {
    by_card()
}

/// What `BOGDY_ALIAS_SHARE` says (`1` or `0`), if anything.
fn share_asked() -> Option<bool> {
    static ASKED: std::sync::LazyLock<Option<bool>> = std::sync::LazyLock::new(|| {
        let asked = match std::env::var("BOGDY_ALIAS_SHARE").as_deref() {
            Ok("1") => Some(true),
            Ok("0") => Some(false),
            _ => None,
        };
        // Once a run, so a tester sees the switch was taken: the pool's own
        // lines do not name it when it decides.
        if let Some(share) = asked {
            let said = if share {
                "BOGDY_ALIAS_SHARE=1 asked, the host copies share memory whatever the card"
            } else {
                "BOGDY_ALIAS_SHARE=0 asked, each host copy keeps memory of its own whatever the card"
            };
            tracing::info!("alias pool: {said}");
        }
        asked
    });
    *ASKED
}

/// [`share_pool`] by the card alone: the switch, else the budget under
/// [`SHARE_UNDER`].
fn by_card() -> bool {
    // By the first figures there are, and then for the run: the budget
    // moves while the title runs, and a pool laid out is not taken apart.
    static BY_BUDGET: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    // V2.6: a large AMD card asked to be lean shares as a small one does.
    share_asked().or_else(|| crate::perf_flags::amd_vram_lean().then_some(true)).unwrap_or_else(|| match BY_BUDGET.get() {
        Some(&share) => share,
        None => figures().is_some_and(|f| *BY_BUDGET.get_or_init(|| f.budget < SHARE_UNDER)),
    })
}

/// Whether the card's budget is under [`SHARE_UNDER`] (e.g. 8 GB GPUs),
/// independent of `BOGDY_ALIAS_SHARE`: used to pick smaller streamed-texture
/// pool blocks to curb heap slack and WDDM paging near the VRAM budget.
pub(crate) fn tight_budget() -> bool {
    static TIGHT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    match TIGHT.get() {
        Some(&tight) => tight,
        None => figures().is_some_and(|f| *TIGHT.get_or_init(|| f.budget < SHARE_UNDER)),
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
/// V2.7: the same counts since the start, for the closing line ([`run_counts`]).
static RUN: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];
/// V2.7: when the system was first looked at, for the closing line's rates.
static FIRST_LOOK: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

/// Counts `n` of `what` (one of the constants above).
pub(crate) fn add(what: usize, n: u64) {
    COUNT[what].fetch_add(n, Relaxed);
    RUN[what].fetch_add(n, Relaxed);
}

/// V2.7, for the closing line: since the start, the looks at the system and
/// those over the target, the kept textures dropped for the target and
/// their bytes, and the minutes since the first look.
pub(crate) fn run_counts() -> ([u64; 4], f64) {
    let minutes = FIRST_LOOK.get().map_or(0.0, |at| at.elapsed().as_secs_f64() / 60.0);
    ([LOOKS, LOOKS_OVER, KEPT_DROPPED, KEPT_DROPPED_BYTES].map(|i| RUN[i].load(Relaxed)), minutes)
}

/// The card's use by [`Class`] (in [`Class`]'s order), as the account's line
/// gives it: what no pool names is counted with the required. `kept` only
/// moves bytes between the title's streaming and the cache, so the required
/// figure does not depend on it.
pub(crate) fn by_class(a: &crate::hostmem::Account, f: &Figures, kept: u64) -> [u64; CLASSES.len()] {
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
    by
}

/// V2.7: the card's use as the memory lines split it. The required class of
/// [`by_class`] is `engine + outside`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Split {
    /// The pools of the required class: the layer's own memory the title's
    /// frame cannot do without (texture objects, ray tracing, the fed heap,
    /// frame generation and the like).
    pub(crate) engine: u64,
    /// The system's count past every pool and the layer's heaps' free space:
    /// memory no pool names (the runtime's and the driver's, pipelines, the
    /// swap chain, the upscaler's own, descriptor heaps).
    pub(crate) outside: u64,
    /// What the layer took on the card: its pools and the free space of its
    /// heaps there (allocated, used or not).
    pub(crate) allocated: u64,
    /// The system's count of the card's memory in use (resident: DXGI's
    /// `CurrentUsage` of the local segment).
    pub(crate) resident: u64,
}

/// [`Split`] of the account `a` and the figures `f`.
pub(crate) fn split(a: &crate::hostmem::Account, f: &Figures) -> Split {
    let card = crate::hostmem::Place::Card;
    let engine = a.largest(card).iter().filter(|&&(pool, _)| class(pool) == Class::Required).map(|&(_, b)| b).sum();
    let allocated = a.total(card);
    Split { engine, outside: f.used.saturating_sub(allocated), allocated, resident: f.used }
}

/// V2.7: the layer's buffer heaps of `kinds` (`crate::heaps`, by kind) as
/// "name alive of heaps (empty spares, their MB)", in MB; `None`: the heaps'
/// lock was held (the line does not wait).
pub(crate) fn heaps_text(occupancy: Option<&[crate::heaps::Occupancy; crate::heaps::KINDS]>, on_card: bool) -> String {
    const CARD_KINDS: [usize; 3] = [0, 4, 5];
    let Some(occupancy) = occupancy else {
        return "not read (their lock was held)".to_owned();
    };
    let shown: Vec<String> = occupancy
        .iter()
        .enumerate()
        .filter(|&(k, o)| o.heaps > 0 && CARD_KINDS.contains(&k) == on_card)
        .map(|(k, o)| {
            format!(
                "{} {} of {} ({} empty, {})",
                crate::heaps::KIND_NAMES[k],
                o.taken >> 20,
                o.bytes >> 20,
                o.empty,
                o.empty_bytes >> 20
            )
        })
        .collect();
    if shown.is_empty() { "none".to_owned() } else { shown.join(", ") }
}

/// V2.7: the periodic line's part for [`Split`] and the caches that only
/// grow, in MB.
fn split_line(s: &Split) -> String {
    let ([placed, placed_bytes], _) = crate::resource::placed_counts(false);
    let [sets, sets_bytes, never, never_bytes, _] = crate::resource::twin_counts();
    format!(
        "; V2.7 split: required = the layer's own {} + in no pool {} (driver, pipelines, swap chain, upscaler, \
         descriptor heaps); allocated by the layer {}, resident by the system's count {}; alive in the layer's buffer \
         heaps on the card: {}; placed textures kept for the run {placed} ({} of title memory); depth twin sets {sets} \
         ({}), never asked for {never} ({})",
        s.engine >> 20,
        s.outside >> 20,
        s.allocated >> 20,
        s.resident >> 20,
        heaps_text(crate::heaps::occupancy().as_ref(), true),
        placed_bytes >> 20,
        sets_bytes >> 20,
        never_bytes >> 20,
    )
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
    let by = by_class(a, &f, kept);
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
         placed {} on 4 KiB, {} MB less than at 64 KiB{}",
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
        split_line(&split(a, &f)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1 << 30;

    #[test]
    fn should_refuse_a_live_upscaler_change_when_the_card_is_near_its_target() {
        let f = |used: u64| Some(Figures { budget: 16 * GIB, system: 16 * GIB, used });
        assert!(!upscaler_change_too_tight(None, 0), "no figures: let it through");
        assert!(!upscaler_change_too_tight(f(8 * GIB), 0), "plenty of room");
        let target = f(0).unwrap().target();
        assert!(upscaler_change_too_tight(f(target - GIB / 2), 0), "less than the change's room left");
        assert!(upscaler_change_too_tight(f(17 * GIB), 0), "over the budget");
        assert!(upscaler_change_too_tight(f(8 * GIB), 1), "the streaming pressure is already raised");
        assert!(!upscaler_change_too_tight(Some(Figures { budget: 0, system: 0, used: 9 * GIB }), 0), "a zero budget is no limit");
    }
    /// A Series S-like budget: what the system gives an 8 GB card.
    const EIGHT_GB_BUDGET: u64 = 71 * GIB / 10;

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
        let f = Figures { budget: EIGHT_GB_BUDGET, system: EIGHT_GB_BUDGET, used: 4 * GIB };
        assert_eq!(placement_room_since(f, 0, true), upscaled - 4 * GIB);
        assert_eq!(placement_room_since(f, 0, false), plain - 4 * GIB);
        // A placement that fits under four fifths but eats the upscaler's room is refused.
        let f = Figures { used: upscaled, ..f };
        assert_eq!(placement_room_since(f, 0, true), 0);
        assert!(placement_room_since(f, 0, false) >= UPSCALER_ROOM);
    }

    #[test]
    fn should_place_no_copy_past_the_target_the_player_asked_for() {
        let budget = 10 * GIB;
        let asked = |pct: u64| Some(budget / 100 * pct);
        assert_eq!(placement_cap_at(budget, asked(75), false), budget / 100 * 75);
        assert_eq!(placement_cap_at(budget, asked(88), false), placement_cap(budget, false));
        assert_eq!(
            placement_cap_at(EIGHT_GB_BUDGET, Some(EIGHT_GB_BUDGET / 100 * 88), true),
            placement_cap(EIGHT_GB_BUDGET, true)
        );
        assert_eq!(placement_cap_at(budget, None, false), placement_cap(budget, false), "off: as V3.1");
        assert!(copies_at_target_of(Some("1")) && copies_at_target_of(Some(" on ")));
        for off in [None, Some(""), Some(" 0 "), Some("off"), Some("maybe")] {
            assert!(!copies_at_target_of(off), "{off:?}: as V3.1");
        }
    }

    /// Through the figures' own target: a budget so small that the least
    /// margin alone puts the target under four fifths of it (no share asked,
    /// so no state of the process is touched).
    #[test]
    fn should_bound_the_room_for_copies_by_the_figures_own_target() {
        let f = Figures { budget: 600 << 20, system: 600 << 20, used: 100 << 20 };
        assert!(f.target() < placement_cap(f.budget, false), "{}", f.target() >> 20);
        assert_eq!(placement_room_at(f, true, 0, false), f.target() - f.used);
        assert_eq!(placement_room_at(f, true, 50 << 20, false), f.target() - f.used - (50 << 20));
        let full = Figures { used: f.target(), ..f };
        assert_eq!(placement_room_at(full, true, 0, false), 0);
        // With the switch unset the copies keep the room up to the four fifths, as V3.1.
        assert_eq!(placement_room_since(f, 0, false), placement_cap(f.budget, false) - f.used);
        assert_eq!(placement_room_since(full, 0, false), placement_cap(f.budget, false) - f.target());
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
        // The AMD share (88%) lowers it; the same on every host.
        assert_eq!(f.target_at(Some(88)), EIGHT_GB_BUDGET / 100 * 88);
    }

    #[test]
    fn a_guarded_card_presses_only_past_the_guards_line_less_the_heaps_room() {
        let f = |used: u64| Figures { budget: 1000 << 20, system: 1000 << 20, used: used << 20 };
        assert!(!card_presses(&f(895), 0, true));
        assert!(card_presses(&f(905), 0, true));
        assert!(!card_presses(&f(950), 60 << 20, true));
        // Unguarded (other cards, or BOGDY_PRESSURE_AT_TARGET=1): past the target, as before.
        assert!(card_presses(&f(1000), 500 << 20, false));
    }

    #[test]
    fn should_keep_the_vram_filling_trio_on_by_default_only_above_ten_gb() {
        // Audit A #4: unset, by the budget; a 16 GB card (budget ~14.5 GB) on, an 8 GB one (~7 GB) and 10 GB itself off.
        assert_eq!(filling_switch_on(None, Some(14_827 << 20)), Some(true));
        assert_eq!(filling_switch_on(None, Some(FILLING_TRIO_OVER)), Some(false), "10 GB: off");
        assert_eq!(filling_switch_on(None, Some(FILLING_TRIO_OVER + 1)), Some(true));
        assert_eq!(filling_switch_on(None, Some(7_000 << 20)), Some(false));
        assert_eq!(filling_switch_on(Some("  "), Some(7_000 << 20)), Some(false), "blank: unset");
        assert_eq!(filling_switch_on(None, None), None, "no budget yet: decided later");
        // Set: whatever the card.
        assert_eq!(filling_switch_on(Some("1"), Some(7_000 << 20)), Some(true));
        assert_eq!(filling_switch_on(Some("0"), Some(14_827 << 20)), Some(false));
        assert_eq!(filling_switch_on(Some("1"), None), Some(true));
    }

    /// V3.0 (T1): with 1.4 GB of kept textures and 400 MB free in the buffer heaps (the runs of
    /// 19-12), a 16 GB card at 13.9 GB in use no longer thins far textures; with the switch off,
    /// or with nothing reusable, it does as before; past the system's budget the pressure's own
    /// brake (`card_over_budget`, not this) still holds.
    #[test]
    fn should_not_count_kept_textures_and_free_buffer_heap_space_as_occupied() {
        let f = Figures { budget: 14_827 << 20, system: 14_827 << 20, used: 13_900 << 20 };
        let tex_room = 400u64 << 20;
        let reusable = reusable_room_of(true, 1_400 << 20, 400 << 20);
        assert_eq!(reusable, 1_800 << 20);
        assert!(card_presses(&f, tex_room, true), "V2.8: the cache and the holes counted as occupied");
        assert!(!card_presses(&f, tex_room + reusable, true), "V3.0: they are room");
        assert_eq!(reusable_room_of(false, 1_400 << 20, 400 << 20), 0, "switch off: as V2.8");
        assert!(card_presses(&f, tex_room + reusable_room_of(true, 0, 0), true), "nothing reusable: presses");
        let full = Figures { used: 16_000 << 20, ..f };
        assert!(card_presses(&full, tex_room + reusable, true), "with the room taken it still presses");
    }

    /// V3.0 (T1, FidelityFX #197): frame generation's room is held back from the target only
    /// while it is asked for and not made; the switch's bounds.
    #[test]
    fn should_hold_frame_generation_room_back_only_until_it_is_made() {
        assert_eq!(parse_fg_reserve(None), FG_RESERVE_DEFAULT);
        assert_eq!(parse_fg_reserve(Some(" ")), FG_RESERVE_DEFAULT);
        assert_eq!(parse_fg_reserve(Some("0")), 0, "off");
        assert_eq!(parse_fg_reserve(Some("410")), 410 << 20);
        assert_eq!(parse_fg_reserve(Some("5000")), FG_RESERVE_DEFAULT, "out of range: the default");
        assert_eq!(fg_reserve_of(256 << 20, true), 256 << 20);
        assert_eq!(fg_reserve_of(256 << 20, false), 0, "made (its memory is in the use) or not asked for");
        // The test process asks for no frame generation: nothing held back.
        assert!(!crate::dlssfg::generation_pending());
    }

    /// V3.0 (T1): the near and middle bands (trees and foliage in view) are never thinned by the
    /// pressure below its last level; the far ones as before; at the last level, all as before.
    #[test]
    fn should_keep_near_and_middle_bands_whole_below_the_last_pressure_level() {
        for level in 0..MOST_PRESSURE {
            for band in 2..=3 {
                assert_eq!(kept_near_drop(level, band), 0, "level {level} band {band}");
            }
            for band in 0..=1 {
                assert_eq!(kept_near_drop(level, band), adaptive_drop(level, band), "far: as before");
            }
        }
        for band in 0..=3 {
            assert_eq!(kept_near_drop(MOST_PRESSURE, band), adaptive_drop(MOST_PRESSURE, band));
        }
        assert_eq!(adaptive_drop(2, 2), 1, "V2.8 thinned the middle band at level 2");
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

    // upstream #5691: the streaming pressure.
    const PRESSED: Sample = Sample { refused: 1000, pool_milli: 1000, card_over: false, card_over_budget: false };
    const CALM: Sample = Sample { refused: 0, pool_milli: 700, card_over: false, card_over_budget: false };

    fn run(p: &mut Pressure, s: Sample, frames: u32) -> Vec<u32> {
        (0..frames).filter_map(|_| p.step(s)).collect()
    }

    #[test]
    fn far_bands_are_thinned_first_and_the_nearest_last() {
        for level in 0..=MOST_PRESSURE {
            for band in 0..3 {
                assert!(adaptive_drop(level, band) >= adaptive_drop(level, band + 1), "level {level} band {band}");
            }
            if level < MOST_PRESSURE {
                for band in 0..=3 {
                    assert!(adaptive_drop(level, band) <= adaptive_drop(level + 1, band));
                }
            }
        }
        assert_eq!((0..=3).map(|b| adaptive_drop(0, b)).collect::<Vec<_>>(), [0, 0, 0, 0]);
        assert_eq!((0..=3).map(|b| adaptive_drop(1, b)).collect::<Vec<_>>(), [1, 1, 0, 0]);
        assert_eq!((0..=3).map(|b| adaptive_drop(MOST_PRESSURE, b)).collect::<Vec<_>>(), [2, 2, 2, 2]);
    }

    #[test]
    fn a_card_with_room_is_never_thinned() {
        let mut p = Pressure::default();
        assert!(run(&mut p, CALM, 10_000).is_empty());
        assert!(run(&mut p, Sample { refused: 0, pool_milli: 950, card_over: false, card_over_budget: false }, 10_000).is_empty());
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
        let over = Sample { refused: covered, card_over: true, ..PRESSED };
        assert_eq!(run(&mut p, over, RAISE_FRAMES * MOST_PRESSURE), [CARD_OVER_MOST]);
    }

    #[test]
    fn refusals_raise_fast_and_calm_lowers_slowly() {
        let mut p = Pressure::default();
        assert_eq!(run(&mut p, PRESSED, RAISE_FRAMES * MOST_PRESSURE), [1, 2, 3, 4]);
        // Held at the most.
        assert!(run(&mut p, PRESSED, 1000).is_empty());
        // A full pool that takes what it asks for holds the level.
        assert!(run(&mut p, Sample { refused: 0, pool_milli: 990, card_over: false, card_over_budget: false }, 10_000).is_empty());
        assert_eq!(run(&mut p, CALM, LOWER_FRAMES - 1), Vec::<u32>::new());
        assert_eq!(run(&mut p, CALM, 1), [3]);
        // The card past its target presses as refusals do.
        let mut q = Pressure::default();
        assert_eq!(run(&mut q, Sample { refused: 0, pool_milli: 500, card_over: true, card_over_budget: false }, RAISE_FRAMES), [1]);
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
        const OVER: Sample = Sample { refused: 0, pool_milli: 500, card_over: true, card_over_budget: false };
        let mut p = Pressure::default();
        // Raised to the card's most and held there, however long.
        assert_eq!(run(&mut p, OVER, 100_000), (1..=CARD_OVER_MOST).collect::<Vec<_>>());
        // Refusals raise past it; the card past its target alone then
        // lowers back to its most, not below.
        let hot = Sample { refused: 5, pool_milli: 1000, card_over: true, card_over_budget: false };
        assert_eq!(run(&mut p, hot, RAISE_FRAMES * 2), [3, 4]);
        let levels = run(&mut p, OVER, 1_000_000);
        assert_eq!(levels.last(), Some(&CARD_OVER_MOST));
        assert!(levels.iter().all(|&l| l >= CARD_OVER_MOST));
    }

    #[test]
    fn the_card_past_its_os_budget_steps_to_max_pressure_and_recovers() {
        const OVER_BUDGET: Sample = Sample { refused: 0, pool_milli: 500, card_over: true, card_over_budget: true };
        const OVER_TARGET: Sample = Sample { refused: 0, pool_milli: 500, card_over: true, card_over_budget: false };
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

    // V2.7: the trim's reserve and `BOGDY_AMD_TRIM_RESERVE_MB`.
    #[test]
    fn should_keep_the_reserve_formula_when_the_switch_is_unset() {
        let mb = |n: u64| n << 20;
        // The measured 16 GB run: budget 13486, target 11868, use 12175.
        let f = Figures { budget: mb(13486), system: mb(13486), used: mb(12175) };
        assert_eq!(f.reserve(), mb(13486) / 16);
        assert_eq!(trim_reserve_of(f.reserve(), None), f.reserve());
        let asked = trim_asked_of(f.used, trim_reserve_of(f.reserve(), None), mb(11868));
        assert_eq!(asked, f.used + f.reserve() - mb(11868));
        assert_eq!(asked >> 20, 1149);
        // Under the target by more than the reserve: nothing is asked.
        assert_eq!(trim_asked_of(mb(10000), f.reserve(), mb(11868)), 0);
    }

    #[test]
    fn should_bound_only_the_reserve_when_the_switch_names_a_cap() {
        let mb = |n: u64| n << 20;
        let reserve = mb(13486) / 16;
        assert_eq!(trim_reserve_of(reserve, Some(mb(256))), mb(256));
        assert_eq!(trim_asked_of(mb(12175), trim_reserve_of(reserve, Some(mb(256))), mb(11868)), mb(563));
        assert_eq!(trim_asked_of(mb(12175), trim_reserve_of(reserve, Some(0)), mb(11868)), mb(307));
        // A cap above the reserve changes nothing (it never raises it).
        assert_eq!(trim_reserve_of(reserve, Some(mb(1024))), reserve);
        assert_eq!(trim_asked_of(u64::MAX, reserve, 0), u64::MAX);
    }

    #[test]
    fn should_read_the_trim_reserve_switch_on_an_amd_card_only() {
        let amd = Some(crate::vendor::AMD);
        assert_eq!(parse_trim_reserve(amd, None), None);
        assert_eq!(parse_trim_reserve(amd, Some("")), None);
        assert_eq!(parse_trim_reserve(amd, Some(" 384 ")), Some(384 << 20));
        assert_eq!(parse_trim_reserve(amd, Some("0")), Some(0));
        assert_eq!(parse_trim_reserve(amd, Some("1024")), Some(1 << 30));
        assert_eq!(parse_trim_reserve(amd, Some("1025")), None);
        assert_eq!(parse_trim_reserve(amd, Some("-1")), None);
        assert_eq!(parse_trim_reserve(amd, Some("lots")), None);
        assert_eq!(parse_trim_reserve(Some(0x10de), Some("384")), None);
        assert_eq!(parse_trim_reserve(None, Some("384")), None);
    }

    #[test]
    fn should_leave_the_trim_reserve_as_before_in_a_run_that_does_not_ask() {
        // The test process sets no switch and reports no card.
        let f = Figures { budget: 13486 << 20, system: 13486 << 20, used: 12175 << 20 };
        assert_eq!(f.trim_reserve(), f.reserve());
        assert_eq!(f.trim_asked(), trim_asked_of(f.used, f.reserve(), f.target()));
    }

    #[test]
    fn should_split_required_into_the_layers_own_and_what_no_pool_names() {
        let mb = |n: u64| n << 20;
        let mut pools = [[0u64; 2]; crate::hostmem::POOLS.len()];
        pools[Pool::Textures as usize][0] = mb(2665);
        pools[Pool::RayTracing as usize][0] = mb(442);
        pools[Pool::Streamed as usize][0] = mb(2249);
        pools[Pool::Copies as usize][0] = mb(1401);
        pools[Pool::Upload as usize][1] = mb(208);
        let a = crate::hostmem::Account { pools, free: [mb(891), mb(680)], streamed_free: mb(342) };
        let f = Figures { budget: mb(13486), system: mb(13486), used: mb(12175) };
        let s = split(&a, &f);
        assert_eq!(s.engine, mb(2665 + 442));
        assert_eq!(s.allocated, mb(2665 + 442 + 2249 + 1401 + 891));
        assert_eq!(s.outside, f.used - s.allocated);
        assert_eq!(s.resident, f.used);
        for kept in [0, mb(1227)] {
            assert_eq!(by_class(&a, &f, kept)[Class::Required as usize], s.engine + s.outside);
        }
        // The system counting less than the layer took: nothing is outside.
        assert_eq!(split(&a, &Figures { used: mb(100), ..f }).outside, 0);
    }

    #[test]
    fn should_name_the_buffer_heaps_by_where_they_lie() {
        use crate::heaps::Occupancy;
        let mut o = [Occupancy::default(); crate::heaps::KINDS];
        o[0] = Occupancy { heaps: 3, bytes: 384 << 20, taken: 100 << 20, empty: 1, empty_bytes: 128 << 20 };
        o[1] = Occupancy { heaps: 2, bytes: 256 << 20, taken: 0, empty: 2, empty_bytes: 256 << 20 };
        assert_eq!(heaps_text(Some(&o), true), "card 100 of 384 (1 empty, 128)");
        assert_eq!(heaps_text(Some(&o), false), "upload 0 of 256 (2 empty, 256)");
        assert_eq!(heaps_text(Some(&[Occupancy::default(); crate::heaps::KINDS]), true), "none");
        assert_eq!(heaps_text(None, true), "not read (their lock was held)");
    }

    #[test]
    fn should_tell_the_first_thinning_and_the_nearest_textures_once_each() {
        assert_eq!(thinning_notice(0), None);
        for level in 1..MOST_PRESSURE {
            assert_eq!(thinning_notice(level).map(|(bit, _)| bit), Some(1));
        }
        assert_eq!(thinning_notice(MOST_PRESSURE).map(|(bit, _)| bit), Some(2));
    }
}

// ---- VIctory Bogdy V2.1/V2.2 (AMD path): texture room, AMD target share and the VRAM guard ----

/// A lower target as a share of the budget (`BOGDY_VRAM_TARGET_PCT`, 50 to
/// 95; AMD advises staying under 80%). Unset: the target above (on AMD,
/// [`amd_target_percent`]'s). A lower target drops the kept mip textures sooner.
fn target_percent() -> Option<u64> {
    match ASKED_TARGET.load(Relaxed) {
        ASKED_NONE => env_target_percent(),
        pct => Some(pct),
    }
}

/// V3.0: the settings file's card memory target (`vram_target`), in percent;
/// [`ASKED_NONE`] while the file leaves it at default (the variable's, else none).
static ASKED_TARGET: AtomicU64 = AtomicU64::new(ASKED_NONE);
const ASKED_NONE: u64 = 0;

/// V3.0: the settings file's (or F10's, or Bogdy Menu's) card memory target,
/// live: the next target asked for uses it. `None`: the variable's, else none.
pub fn ask_vram_target(pct: Option<u64>) {
    let pct = pct.map(|p| p.clamp(50, 95));
    let was = ASKED_TARGET.swap(pct.unwrap_or(ASKED_NONE), Relaxed);
    if was != pct.unwrap_or(ASKED_NONE) {
        tracing::info!(pct = ?pct, guard_most = GUARD_TARGET_MOST, "card memory: target from the settings (vram_target), live");
    }
}

/// The row's status line in the menus: the share asked for and the one in force.
pub fn vram_target_status() -> String {
    let asked = target_percent();
    match asked {
        Some(p) if guard_on() && p > GUARD_TARGET_MOST => format!("{p}% asked; {GUARD_TARGET_MOST}% at most with the VRAM guard on."),
        Some(p) => format!("Target {p}% of the card's budget."),
        None => amd_target_percent().map_or_else(String::new, |p| format!("Engine default: {p}% of the card's budget.")),
    }
}

/// `BOGDY_VRAM_TARGET_PCT`, read once (an old launcher's texture room).
fn env_target_percent() -> Option<u64> {
    static PCT: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    *PCT.get_or_init(|| {
        let pct = std::env::var("BOGDY_VRAM_TARGET_PCT").ok()?.trim().parse::<u64>().ok().map(|p| p.clamp(50, 95));
        if let Some(pct) = pct {
            tracing::info!(pct, "card memory: texture room from the launcher, target {pct}% of the budget (BOGDY_VRAM_TARGET_PCT)");
        }
        pct
    })
}

/// V2.1 VRAM guard (`BOGDY_VRAM_GUARD`): on by default on an AMD card, `=0`
/// off, `=1` on any card. Players' crashes (DEVICE_HUNG on RX 9070 XT at 97%
/// with shared-memory spill, RX 6800 XT at 95-96%) came with the card's
/// memory at the edge of the system's budget. With the guard on, a use above
/// [`GUARD_ENTER_PCT`] of the budget drops the kept mip textures (a cache:
/// they are read again when needed) to [`GUARD_FLOOR`] and gives back empty
/// texture heaps until the use is under [`GUARD_LEAVE_PCT`]
/// (`crate::mips` `Store::trim`); and `BOGDY_VRAM_TARGET_PCT` (the
/// launcher's texture room) cannot ask for more than [`GUARD_TARGET_MOST`].
pub(crate) fn guard_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        // The card is the one `crate::vendor::card` settles on once (the
        // adapter's pick, then the device's: the same card).
        let asked = parse_guard(bogdy_core::switches::var("BOGDY_VRAM_GUARD").as_deref());
        let on = asked.unwrap_or_else(|| crate::vendor::card_vendor() == Some(crate::vendor::AMD));
        tracing::info!(
            on,
            enter_pct = GUARD_ENTER_PCT,
            leave_pct = GUARD_LEAVE_PCT,
            floor_mb = GUARD_FLOOR >> 20,
            "card memory: VRAM guard (BOGDY_VRAM_GUARD; default on on AMD) - over the enter line the kept mip \
             textures drop to the floor and empty texture heaps are given back"
        );
        
        on
    })
}

/// `BOGDY_VRAM_GUARD`: `0`/`off` off, `1`/`on` on; anything else (or unset): by the card (AMD on).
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
/// The highest `BOGDY_VRAM_TARGET_PCT` with the guard on.
pub(crate) const GUARD_TARGET_MOST: u64 = 88;
/// Guard events (entries over the line) so far.
pub(crate) static GUARD_EVENTS: AtomicU64 = AtomicU64::new(0);

/// Looks at which `BOGDY_VRAM_GUARD_ROOM` kept the guard from acting though
/// the raw use was over its line, since the start.
pub(crate) static GUARD_SPARED: AtomicU64 = AtomicU64::new(0);

/// 3.1 Deluxe `BOGDY_VRAM_GUARD_ROOM` (off unless `1`, not measured in play):
/// the guard does not count the free room of the texture heaps
/// ([`texture_heap_room`]), where the next textures go, as used
/// ([`guard_decides`]), as the streaming pressure already does
/// ([`card_presses`]). Counted as used, a card with its heaps half empty was
/// over the guard's line and its kept textures were dropped again and again,
/// though what is dropped only leaves more free room in those same heaps
/// (#435: 105 GB dropped in one session). Under a budget of 12 GiB the rule
/// stays (`crate::mips`). AMD cards only. Read once, said once.
pub(crate) fn guard_room_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = guard_room_of(bogdy_core::switches::var("BOGDY_VRAM_GUARD_ROOM").as_deref(), crate::vendor::is_amd());
        if on {
            tracing::info!(
                "card memory: the VRAM guard decides with the free room of the texture heaps not counted as used, but for \
                 its emergency line (BOGDY_VRAM_GUARD_ROOM=1; budgets of 12 GiB and more)"
            );
        }
        on
    })
}

/// [`guard_room_on`]'s rule: the switch's value and whether the card is AMD's.
fn guard_room_of(raw: Option<&str>, amd: bool) -> bool {
    amd && parse_guard(raw) == Some(true)
}

/// The use the guard decides by: `used` less `room`, but the raw use from
/// `hard_pct` of the budget on, and while the guard acts until the raw use
/// is [`GUARD_HARD_LEAVE`] points under that (so that one emergency does not
/// come and go at each look).
pub(crate) fn guard_decides(active: bool, used: u64, room: u64, budget: u64, hard_pct: u64) -> u64 {
    let raw = u128::from(used) * 100 / u128::from(budget.max(1));
    let line = if active { hard_pct - GUARD_HARD_LEAVE } else { hard_pct };
    if raw >= u128::from(line) { used } else { used.saturating_sub(room) }
}

/// [`guard_decides`]: the points under the emergency line at which an acting
/// guard goes by the use less the room again.
const GUARD_HARD_LEAVE: u64 = 2;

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

/// VIctory Bogdy V2.1 (GPU hangs #127/#138/#123: AMD cards hung with the
/// use at 89-98% of the budget and GBs demoted to the PC's memory): on an
/// AMD card, where no other target is asked for, the target is 88% of the
/// budget instead of 93.75%. `BOGDY_AMD_VRAM_PCT=<50-95>` names another
/// share, `=0` keeps 93.75%. Other vendors: unchanged.
fn amd_target_percent() -> Option<u64> {
    static PCT: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    *PCT.get_or_init(|| {
        let pct = amd_percent_of(
            crate::vendor::card_vendor(),
            bogdy_core::switches::var("BOGDY_AMD_VRAM_PCT").as_deref(),
        );
        if let Some(pct) = pct {
            tracing::info!(pct, "card memory: AMD card, target {pct}% of the budget (BOGDY_AMD_VRAM_PCT, 0 = 93.75%)");
        }
        pct
    })
}

/// [`amd_target_percent`]'s rule: the card's vendor and the switch's value.
fn amd_percent_of(vendor: Option<u32>, asked: Option<&str>) -> Option<u64> {
    if vendor != Some(crate::vendor::AMD) {
        return None;
    }
    match asked.map(str::trim).and_then(|v| v.parse::<u64>().ok()) {
        Some(0) => None,
        Some(p) => Some(p.clamp(50, 95)),
        None => Some(AMD_TARGET_PCT),
    }
}

/// The AMD card's default target share ([`amd_target_percent`]).
const AMD_TARGET_PCT: u64 = 88;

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
    fn should_leave_the_heaps_room_out_only_when_asked_on_an_amd_card() {
        assert!(guard_room_of(Some("1"), true));
        assert!(!guard_room_of(Some("1"), false));
        assert!(!guard_room_of(None, true) && !guard_room_of(Some("0"), true));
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

