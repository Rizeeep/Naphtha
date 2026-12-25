//! V3.0 C ("a tope"): FSR frame generation past 2x, experimental, off by
//! default (`bogdy_core::fgmulti` reads the switches; nothing here runs while
//! both are off: [`begin`] gives `None` and [`crate::dlssfg`] goes the way it
//! always went).
//!
//! Two ways, never both (the own one wins where both are asked for):
//!
//! - **FSR's own count** (`BOGDY_FSR_FG_GENERATED=2|3`): the generation is
//!   dispatched with `numGeneratedFrames` 2 or 3 and as many outputs
//!   (`ffx_framegeneration.h`, `outputs[4]`). AMD documents one frame, so
//!   whether its runtime honours more is found out in the run ([`Native`]):
//!   a call it refuses is made again with one output at once and the count
//!   drops to one for the run; a call it accepts is checked on the card for a
//!   while (the extra outputs are filled with the title's picture first, and a
//!   small pass counts, on a 64x36 grid, where they differ from it and from the
//!   first output). Only frames with movement in them decide. Until it is
//!   decided only the first output is shown (2x).
//! - **The engine's own 3x/4x** (`BOGDY_FG_OWN_MULTI=1`): FSR generates the
//!   frame in the middle as always, and the frames at 1/3 and 2/3 (3x) or 1/4
//!   and 3/4 (4x) are warped by a compute pass of ours from FSR's middle frame
//!   (towards the older frame) and from the title's own picture (towards the
//!   newer one) with the title's motion vectors (the ones FSR is given, as it
//!   reads them: from the newer frame to the older). The interface: where the
//!   title presents it as a plane of its own, the planes are drawn over every
//!   picture shown anyway; where not, the colour without the interface
//!   (`crate::hudless`, `BOGDY_FSR_HUDLESS=1`) is warped and the interface is
//!   kept where the title's picture has it. With neither, or under the base
//!   rate (`BOGDY_FG_OWN_MULTI_MIN_FPS`, 30; back on 10 % above going off), only
//!   FSR's middle frame is shown (2x). Depth is not used (no disocclusion
//!   handling: the warp takes the older side's sample where a place is hidden).
//!   The engine's `MVFG` of other forks (GPL-3.0, `references\larp`) was read for
//!   the vectors' convention; none of its code is used.
//!
//! Measured and logged every 5 s while either is on: pictures of ours made and
//! shown, shown more than 2 ms after their time, let go before shown, frames
//! held at 2x by the base rate or for no interface path, and the card's time of
//! FSR's dispatch and of our passes (timestamps).

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use crate::host::transition;

/// The switches, read once.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Config {
    pub fsr_generated: u32,
    pub own: bool,
    pub min_fps: f32,
}

impl Config {
    fn from_text(fsr: Option<&str>, own: Option<&str>, min_fps: Option<&str>) -> Config {
        use bogdy_core::fgmulti as m;
        Config {
            fsr_generated: m::parse_fsr_generated(fsr),
            own: m::parse_own_multi(own),
            min_fps: m::parse_min_fps(min_fps),
        }
    }

    /// Either way is asked for.
    fn active(&self) -> bool {
        self.own || self.fsr_generated > 1
    }

    /// The most frames generated per frame of the title FSR is offered with.
    fn offer(&self) -> u32 {
        bogdy_core::fgmulti::most_generated(self.fsr_generated, self.own)
    }
}

/// The switches as they stand now: [`base_config`], with the own way on while
/// the "Bogdy" generator (V3.1 C, experimental) is chosen and runs
/// ([`crate::dlssfg::bogdy_runs`]). Without Bogdy it is [`base_config`], as in V3.0.
fn config() -> Config {
    let mut c = base_config();
    if !c.own && crate::dlssfg::bogdy_runs() {
        c.own = true;
    }
    c
}

/// Whether the own way runs for the "Bogdy" generator (not the V3.0 C switch).
fn bogdy() -> bool {
    !base_config().own && crate::dlssfg::bogdy_runs()
}

/// The multiplier the last frame showed (0: none of ours yet).
static SHOWN_NOW: AtomicU32 = AtomicU32::new(0);

/// For the overlay and the menu: what the last frame showed, e.g. `4x Bogdy`
/// or `2x FSR (Bogdy, base under 30 fps)`.
pub(crate) fn shown_label() -> String {
    label_for(SHOWN_NOW.load(Relaxed), bogdy(), config().min_fps)
}

fn label_for(shown: u32, bogdy: bool, min_fps: f32) -> String {
    match shown {
        0 | 1 | 2 if bogdy => bogdy_core::i18n::format("status.fg_bogdy_2x", &[&min_fps.round()]),
        0 | 1 | 2 => "2x FSR".to_owned(),
        n if bogdy => format!("{n}x Bogdy"),
        n => format!("{n}x FSR"),
    }
}

fn base_config() -> Config {
    static CONFIG: OnceLock<Config> = OnceLock::new();
    *CONFIG.get_or_init(|| {
        use bogdy_core::fgmulti as m;
        let var = |name| bogdy_core::switches::var(name);
        let c = Config::from_text(
            var(m::FSR_GENERATED_VAR).as_deref(),
            var(m::OWN_MULTI_VAR).as_deref(),
            var(m::OWN_MIN_FPS_VAR).as_deref(),
        );
        if c.active() {
            tracing::warn!(
                fsr_generated = c.fsr_generated,
                own = c.own,
                min_fps = c.min_fps,
                "frame generation past 2x (V3.0 C, experimental; BOGDY_FSR_FG_GENERATED, BOGDY_FG_OWN_MULTI, \
                 BOGDY_FG_OWN_MULTI_MIN_FPS): up to {}x offered. {}",
                c.offer() + 1,
                m::warning(false)
            );
        } else {
            tracing::info!("frame generation past 2x: off (BOGDY_FSR_FG_GENERATED=1, BOGDY_FG_OWN_MULTI off)");
        }
        c
    })
}

/// The most frames FSR is offered with per frame of the title (1 by default).
pub(crate) fn fsr_offer() -> u32 {
    config().offer()
}

/// The most taken now of `offer`: 1 once FSR's runtime was found not to
/// honour more than one output (and the own way is not on).
pub(crate) fn live_most(offer: u32) -> u32 {
    let c = config();
    if bogdy() {
        // V3.1 C: FSR's offer may have been taken before the choice was read.
        return offer.max(c.offer());
    }
    if !c.active() || c.own {
        return offer;
    }
    if state().native == Native::Refused {
        offer.min(1)
    } else {
        offer
    }
}

/// The settings menu's note while more than one frame is asked for.
pub(crate) fn status_note(asked: u32) -> String {
    use bogdy_core::i18n::format as say;
    let c = config();
    if asked < 2 || !c.active() {
        return String::new();
    }
    let how = if bogdy() {
        say("status.fg_past_bogdy", &[&c.min_fps.round(), &shown_label()])
    } else if c.own {
        say("status.fg_past_own", &[&c.min_fps.round()])
    } else {
        match state().native {
            Native::Testing { .. } => {
                say("status.fg_past_testing", &[])
            }
            Native::Honoured => say("status.fg_past_honoured", &[]),
            Native::Refused => say("status.fg_past_refused", &[]),
        }
    };
    let spanish = bogdy_core::i18n::language() == "es";
    format!(" {} {}", say("status.fg_past", &[&how]), bogdy_core::fgmulti::warning(spanish))
}

// ---------------------------------------------------------------- the check of FSR's count

/// Probe frames with movement in them that decide, and how many of them must
/// show the extra output written.
const PROBE_DECIDE: u32 = 8;
const PROBE_HONOURED: u32 = 6;
/// Probe readings after which, still undecided (a still picture all along), the
/// count is taken as not honoured.
const PROBE_MOST: u32 = 600;
/// The probe's grid and the samples that must differ for "differs" (1 %).
const GRID: [u32; 2] = [64, 36];
const DIFFERS: u32 = GRID[0] * GRID[1] / 100;

/// Whether FSR's runtime honours more than one generated frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Native {
    /// Probe readings so far, of them with movement, and of those with the
    /// extra output written and unlike the first.
    Testing {
        readings: u32,
        moving: u32,
        written: u32,
    },
    Honoured,
    Refused,
}

impl Native {
    const START: Native = Native::Testing {
        readings: 0,
        moving: 0,
        written: 0,
    };

    /// One probe reading: samples where the first output differs from the
    /// title's picture (`first`), where the second differs from the title's
    /// picture it was filled with (`second`) and from the first (`apart`).
    fn observe(self, first: u32, second: u32, apart: u32) -> Native {
        let Native::Testing {
            mut readings,
            mut moving,
            mut written,
        } = self
        else {
            return self;
        };
        readings += 1;
        if first > DIFFERS {
            moving += 1;
            if second > DIFFERS && apart > DIFFERS {
                written += 1;
            }
        }
        if moving >= PROBE_DECIDE {
            if written >= PROBE_HONOURED {
                Native::Honoured
            } else {
                Native::Refused
            }
        } else if readings >= PROBE_MOST {
            Native::Refused
        } else {
            Native::Testing {
                readings,
                moving,
                written,
            }
        }
    }
}

/// FSR's runtime refused a dispatch with more than one output (`why`): one for
/// the rest of the run. Called by [`crate::fsrfg`], which dispatches again
/// with one at once.
pub(crate) fn native_refused(why: &str) {
    let mut s = state();
    if s.native != Native::Refused {
        s.native = Native::Refused;
        tracing::warn!(
            "frame generation past 2x: FSR's runtime refused more than one generated frame ({why}); one for the rest of the run (2x)"
        );
    }
}

// ---------------------------------------------------------------- the plan of a frame

/// Where a warp reads from: one of our generated pictures, or the title's own
/// picture (its colour without the interface where there is one).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Source {
    Slot(usize),
    Title,
}

/// One picture warped by us into generated slot `to`, from `from` at time `s`
/// to time `t` (0 the older frame of the title, 1 the newer).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Extra {
    pub to: usize,
    pub from: Source,
    pub s: f32,
    pub t: f32,
}

/// What a frame of the title generates and shows.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Plan {
    /// The generated slot FSR writes its (first) frame into.
    pub fsr_slot: usize,
    /// More FSR outputs, in the slots after `fsr_slot`.
    pub native: usize,
    /// The extra outputs are filled with the title's picture first and checked.
    pub probe: bool,
    /// Our warps, in order.
    pub extras: Vec<Extra>,
    /// The generated pictures shown, in time order: (time as numerator,
    /// denominator, slot).
    pub shown: Vec<(u32, u32, usize)>,
}

impl Plan {
    /// As always: FSR's one frame, in the middle.
    pub(crate) fn standard() -> Plan {
        Plan {
            fsr_slot: 0,
            native: 0,
            probe: false,
            extras: Vec::new(),
            shown: vec![(1, 2, 0)],
        }
    }

    fn middle_only(each: u32) -> Plan {
        let slot = usize::from(each >= 2);
        Plan {
            fsr_slot: slot,
            shown: vec![(1, 2, slot)],
            ..Plan::standard()
        }
    }
}

/// How a frame goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Standard,
    Native(Native),
    /// `ready`: over the base rate, with a path for the interface and our pass made.
    Own {
        ready: bool,
    },
}

/// The plan of a frame with `each` generated slots (1 to 3).
pub(crate) fn plan_for(each: u32, mode: Mode) -> Plan {
    let each = each.clamp(1, 3);
    match mode {
        Mode::Native(native) if each >= 2 && native != Native::Refused => {
            let probe = native != Native::Honoured;
            let shown = if probe {
                vec![(1, 2, 0)]
            } else {
                (0..each).map(|k| (k + 1, each + 1, k as usize)).collect()
            };
            Plan {
                fsr_slot: 0,
                native: (each - 1) as usize,
                probe,
                extras: Vec::new(),
                shown,
            }
        }
        Mode::Own { ready: true } if each == 2 => Plan {
            fsr_slot: 1,
            native: 0,
            probe: false,
            // The 1/3 frame from FSR's middle one first, then the slot it was in
            // takes the 2/3 frame from the title's picture.
            extras: vec![
                Extra {
                    to: 0,
                    from: Source::Slot(1),
                    s: 0.5,
                    t: 1.0 / 3.0,
                },
                Extra {
                    to: 1,
                    from: Source::Title,
                    s: 1.0,
                    t: 2.0 / 3.0,
                },
            ],
            shown: vec![(1, 3, 0), (2, 3, 1)],
        },
        Mode::Own { ready: true } if each == 3 => Plan {
            fsr_slot: 1,
            native: 0,
            probe: false,
            extras: vec![
                Extra {
                    to: 0,
                    from: Source::Slot(1),
                    s: 0.5,
                    t: 0.25,
                },
                Extra {
                    to: 2,
                    from: Source::Title,
                    s: 1.0,
                    t: 0.75,
                },
            ],
            shown: vec![(1, 4, 0), (2, 4, 1), (3, 4, 2)],
        },
        Mode::Own { .. } => Plan::middle_only(each),
        _ => Plan::standard(),
    }
}

/// When the generated pictures `shown` (time order) and the title's own are
/// shown, for frames of the title `interval` apart: the first's time from the
/// older frame (the step an even start waits), each one's offset from the
/// first, and the title's own picture's offset from the first.
pub(crate) fn timeline(
    interval: Duration,
    shown: &[(u32, u32, usize)],
) -> (Duration, Vec<(Duration, usize)>, Duration) {
    let nanos = interval.as_nanos();
    let at = |n: u32, d: u32| nanos * u128::from(n) / u128::from(d.max(1));
    let dur = |n: u128| Duration::from_nanos(u64::try_from(n).unwrap_or(u64::MAX));
    let Some(&(n0, d0, _)) = shown.first() else {
        return (Duration::ZERO, Vec::new(), interval);
    };
    let first = at(n0, d0);
    let offsets = shown
        .iter()
        .map(|&(n, d, slot)| (dur(at(n, d).saturating_sub(first)), slot))
        .collect();
    (dur(first), offsets, dur(nanos.saturating_sub(first)))
}

/// The own way's base-rate gate, with a 10 % band so it does not flicker.
fn gate(on: bool, base_fps: f64, min_fps: f32) -> bool {
    let min = f64::from(min_fps);
    if on {
        base_fps >= min * 0.9
    } else {
        base_fps >= min
    }
}

// ---------------------------------------------------------------- state and measures

const SLOTS: usize = 8;
const STAMPS: u32 = 4;
/// Bytes of a slot's read-back: four timestamps and four counts.
const SLOT_BYTES: u64 = 8 * STAMPS as u64 + 16;

#[derive(Clone, Copy)]
struct Pending {
    value: u64,
    probe: bool,
    own: bool,
}

#[derive(Default)]
struct Stats {
    frames: u64,
    made: u64,
    shown: u64,
    late: u64,
    dropped: u64,
    held_fps: u64,
    held_hud: u64,
    fsr_us: Vec<u32>,
    own_us: Vec<u32>,
    /// How late our pictures were shown, and how long showing one took (microseconds).
    late_us: Vec<u32>,
    present_us: Vec<u32>,
}

struct State {
    native: Native,
    own_on: bool,
    slots: [Option<Pending>; SLOTS],
    next: usize,
    stats: Stats,
    since: Option<Instant>,
    decided_said: bool,
}

fn state() -> MutexGuard<'static, State> {
    static STATE: Mutex<State> = Mutex::new(State {
        native: Native::START,
        own_on: false,
        slots: [None; SLOTS],
        next: 0,
        stats: Stats {
            frames: 0,
            made: 0,
            shown: 0,
            late: 0,
            dropped: 0,
            held_fps: 0,
            held_hud: 0,
            fsr_us: Vec::new(),
            own_us: Vec::new(),
            late_us: Vec::new(),
            present_us: Vec::new(),
        },
        since: None,
        decided_said: false,
    });
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// A picture of slot `slot` waiting to be shown was let go (the title's next
/// frame came first).
pub(crate) fn note_dropped(slot: usize) {
    let _ = slot;
    if config().active() {
        state().stats.dropped += 1;
    }
}

/// A waiting picture (`slot`: generated, `None`: the title's) was shown `late`
/// after its time.
pub(crate) fn note_shown(slot: Option<usize>, late: Duration) {
    if slot.is_none() || !config().active() {
        return;
    }
    let mut s = state();
    s.stats.shown += 1;
    s.stats.late_us.push(u32::try_from(late.as_micros()).unwrap_or(u32::MAX));
    if late > Duration::from_millis(2) {
        s.stats.late += 1;
    }
}

/// How long showing one of our pictures took (the present call).
pub(crate) fn note_present(slot: Option<usize>, took: Duration) {
    if slot.is_none() || !config().active() {
        return;
    }
    state().stats.present_us.push(u32::try_from(took.as_micros()).unwrap_or(u32::MAX));
}

/// The 5 s line, from `s` (its counts are reset).
fn report(s: &mut State, now: Instant) {
    let since = *s.since.get_or_insert(now);
    if now.saturating_duration_since(since) < Duration::from_secs(5) {
        return;
    }
    s.since = Some(now);
    let st = std::mem::take(&mut s.stats);
    if st.frames == 0 {
        return;
    }
    let median = |mut v: Vec<u32>| {
        if v.is_empty() {
            return 0.0;
        }
        let at = v.len() / 2;
        f64::from(*v.select_nth_unstable(at).1) / 1e3
    };
    tracing::info!(
        frames = st.frames,
        made = st.made,
        shown = st.shown,
        late = st.late,
        dropped = st.dropped,
        held_for_base_rate = st.held_fps,
        held_for_no_interface_path = st.held_hud,
        fsr_gpu_ms = median(st.fsr_us),
        own_gpu_ms = median(st.own_us),
        late_ms = median(st.late_us),
        present_ms = median(st.present_us),
        native = ?s.native,
        ring_waits = RING_WAITS.load(Relaxed),
        "frame generation past 2x, last 5 s: pictures of ours made / shown / late (>2 ms) / let go; frames held at 2x; \
         card time (median) of FSR's dispatch and of our passes; median lateness of ours and of a present call; waits for a set of views still on the card (since the start)"
    );
}

/// Audit B/C 10: waits for a set of views whose frame was still on the card
/// ([`Gpu::views`]), since the start.
static RING_WAITS: AtomicU64 = AtomicU64::new(0);

/// Reads the finished slots' timestamps and counts.
fn collect(s: &mut State, gpu: &Gpu, completed: u64) {
    for i in 0..SLOTS {
        let Some(p) = s.slots[i] else { continue };
        if p.value > completed {
            continue;
        }
        s.slots[i] = None;
        // SAFETY: a mapped read-back buffer the card wrote before `completed`.
        let read = |offset: u64| unsafe {
            gpu.mapped
                .add((i as u64 * SLOT_BYTES + offset) as usize)
                .cast::<u64>()
                .read_volatile()
        };
        let ticks = |a: u64, b: u64| {
            let (ta, tb) = (read(a * 8), read(b * 8));
            let us = tb.saturating_sub(ta).saturating_mul(1_000_000) / gpu.frequency.max(1);
            u32::try_from(us).unwrap_or(u32::MAX)
        };
        s.stats.fsr_us.push(ticks(0, 1));
        if p.own {
            s.stats.own_us.push(ticks(2, 3));
        }
        if p.probe {
            let counts = read(8 * u64::from(STAMPS));
            let counts2 = read(8 * u64::from(STAMPS) + 8);
            let first = (counts & 0xffff_ffff) as u32;
            let (second, apart) = ((counts2 & 0xffff_ffff) as u32, (counts2 >> 32) as u32);
            let was = s.native;
            s.native = s.native.observe(first, second, apart);
            if was != s.native && !matches!(s.native, Native::Testing { .. }) && !s.decided_said {
                s.decided_said = true;
                if s.native == Native::Honoured {
                    tracing::warn!(
                        first,
                        second,
                        apart,
                        "frame generation past 2x: FSR's runtime writes the extra generated frames; they are shown"
                    );
                } else {
                    tracing::warn!(
                        first,
                        second,
                        apart,
                        ?was,
                        "frame generation past 2x: FSR's runtime does not write the extra generated frames (or no \
                         movement was seen to tell); one for the rest of the run (2x)"
                    );
                }
            }
        }
    }
}

// ---------------------------------------------------------------- a frame

/// A frame's part of ours, from [`begin`] to [`finish`].
pub(crate) struct Frame {
    pub plan: Plan,
    slot: Option<usize>,
    value: u64,
    gpu: Option<&'static Gpu>,
    /// The fence `value` is signalled on: a set of views is reused only once
    /// the frame that last used it has run ([`Gpu::views`], audit B/C 10).
    fence: Option<ID3D12Fence>,
}

/// What our passes read.
pub(crate) struct Inputs<'a> {
    /// The title's picture (ours, kept), read by shaders outside the pixel stage.
    pub kept: &'a ID3D12Resource,
    /// Our generated pictures, at `rest`.
    pub generated: &'a [ID3D12Resource],
    pub rest: D3D12_RESOURCE_STATES,
    /// The colour without the interface, read by shaders outside the pixel stage.
    pub hudless: Option<&'a ID3D12Resource>,
    /// Our copy of the motion vectors (read outside the pixel stage), the part
    /// used, and their scale to pixels of that part.
    pub vectors: &'a ID3D12Resource,
    pub vectors_size: [u32; 2],
    pub vectors_scale: [f32; 2],
}

/// The start of a frame given to FSR with `each` generated slots, at a base
/// rate of `base_fps`; `interface`: the interface is a plane apart or there is
/// a colour without it; `vectors`: the motion vectors' format; `completed`: our
/// fence's value now; `value`: the value the frame's list will signal on
/// `fence`. None while both ways are off (the default): the frame goes as always.
pub(crate) fn begin(
    each: u32,
    base_fps: f64,
    interface: bool,
    vectors: DXGI_FORMAT,
    completed: u64,
    value: u64,
    fence: Option<&ID3D12Fence>,
) -> Option<Frame> {
    let c = config();
    if !c.active() {
        return None;
    }
    let gpu = Gpu::get();
    let mut s = state();
    if let Some(gpu) = gpu {
        collect(&mut s, gpu, completed);
    }
    report(&mut s, Instant::now());
    s.stats.frames += 1;
    let mode = if c.own {
        let was = s.own_on;
        let by_bogdy = bogdy();
        s.own_on = if by_bogdy {
            bogdy_core::fgmulti::bogdy_full(was, base_fps, c.min_fps)
        } else {
            gate(was, base_fps, c.min_fps)
        };
        if by_bogdy && was != s.own_on && each >= 2 {
            // V3.1 C: one clear line at each change, so a run's log shows it.
            if s.own_on {
                tracing::warn!(
                    base_fps = format_args!("{base_fps:.1}"),
                    "frame generation, Bogdy: base rate {base_fps:.1} fps, back over {:.0}: {}x",
                    c.min_fps * 1.1,
                    each + 1
                );
            } else {
                tracing::warn!(
                    base_fps = format_args!("{base_fps:.1}"),
                    "frame generation, Bogdy: base rate {base_fps:.1} fps, under {:.0}: 2x (FSR's frame) until it is back over {:.0}",
                    c.min_fps,
                    c.min_fps * 1.1
                );
            }
        }
        let vectors_ok = typed(vectors).is_some();
        if each >= 2 && !s.own_on {
            s.stats.held_fps += 1;
        } else if each >= 2 && !interface {
            s.stats.held_hud += 1;
        }
        if each >= 2 && !vectors_ok {
            static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if !SAID.swap(true, Relaxed) {
                tracing::warn!(
                    format = vectors.0,
                    "frame generation past 2x: the motion vectors' format is not read by our warp; 2x"
                );
            }
        }
        Mode::Own {
            ready: s.own_on && interface && vectors_ok && gpu.is_some(),
        }
    } else {
        if gpu.is_none() && s.native != Native::Refused {
            s.native = Native::Refused;
            tracing::warn!(
                "frame generation past 2x: our check pass could not be made, FSR's extra frames cannot be checked; 2x"
            );
        }
        Mode::Native(s.native)
    };
    let plan = plan_for(each, mode);
    SHOWN_NOW.store(plan.shown.len() as u32 + 1, Relaxed);
    // A read-back slot whose last frame has run (else this frame is not measured).
    let slot = gpu.and_then(|_| {
        let i = s.next % SLOTS;
        s.next = s.next.wrapping_add(1);
        s.slots[i].is_none().then_some(i)
    });
    if let Some(i) = slot {
        s.slots[i] = Some(Pending {
            value,
            probe: plan.probe,
            own: !plan.extras.is_empty(),
        });
    }
    Some(Frame {
        plan,
        slot,
        value,
        gpu,
        fence: fence.cloned(),
    })
}

impl Frame {
    /// The extra FSR outputs, in `generated`.
    pub(crate) fn native_outputs<'a>(
        &self,
        generated: &'a [ID3D12Resource],
    ) -> &'a [ID3D12Resource] {
        let from = (self.plan.fsr_slot + 1).min(generated.len());
        let to = (from + self.plan.native).min(generated.len());
        &generated[from..to]
    }

    /// Before the generation: under the check, the extra outputs (at `rest`)
    /// take the title's picture (`kept`, read outside the pixel stage), so an
    /// output the runtime does not write is told apart.
    pub(crate) fn before_generate(
        &self,
        list: &ID3D12GraphicsCommandList,
        kept: &ID3D12Resource,
        generated: &[ID3D12Resource],
        rest: D3D12_RESOURCE_STATES,
    ) {
        if !self.plan.probe {
            return;
        }
        let outputs = self.native_outputs(generated);
        // SAFETY: an open list of ours; textures in the states named.
        unsafe {
            list.ResourceBarrier(&[transition(
                kept,
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
            )]);
            for o in outputs {
                list.ResourceBarrier(&[transition(o, rest, D3D12_RESOURCE_STATE_COPY_DEST)]);
                list.CopyResource(o, kept);
                list.ResourceBarrier(&[transition(o, D3D12_RESOURCE_STATE_COPY_DEST, rest)]);
            }
            list.ResourceBarrier(&[transition(
                kept,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
            )]);
        }
    }

    /// A timestamp (`0`/`1` around FSR's dispatch).
    pub(crate) fn stamp(&self, list: &ID3D12GraphicsCommandList, which: u32) {
        if let (Some(gpu), Some(slot)) = (self.gpu, self.slot) {
            // SAFETY: an open list; our query heap.
            unsafe {
                list.EndQuery(
                    &gpu.queries,
                    D3D12_QUERY_TYPE_TIMESTAMP,
                    slot as u32 * STAMPS + which.min(STAMPS - 1),
                )
            };
        }
    }

    /// After the generation, with the generated pictures back at rest: the
    /// check's counts, our warps, the timestamps resolved. Every texture is
    /// left in the state it came in.
    pub(crate) fn after_generate(
        &self,
        host: &crate::host::Host,
        list: &ID3D12GraphicsCommandList,
        i: &Inputs,
    ) {
        let Some(gpu) = self.gpu else { return };
        let size = dims(i.kept);
        let npsr = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
        let float = matches!(
            format_of(i.kept),
            DXGI_FORMAT_R16G16B16A16_FLOAT | DXGI_FORMAT_R32G32B32A32_FLOAT
        );
        let (ui_min, differs_min) = if float {
            (0.02f32, 0.01f32)
        } else {
            (2.5 / 255.0, 1.5 / 255.0)
        };
        // SAFETY: an open list of ours; live textures in the states named,
        // our heap, pipelines and buffers.
        unsafe {
            list.SetDescriptorHeaps(&[Some(gpu.heap.clone())]);
            list.SetComputeRootSignature(&gpu.root);
            list.SetComputeRootUnorderedAccessView(2, gpu.counts.GetGPUVirtualAddress());
            if let (true, Some(slot)) = (self.plan.probe, self.slot) {
                let outputs = self.native_outputs(i.generated);
                let first = &i.generated[self.plan.fsr_slot];
                if let Some(second) = outputs.first() {
                    let at = slot as u64 * 16;
                    // (Buffers rest in the common state and are promoted by the copy.)
                    list.CopyBufferRegion(&gpu.counts, at, &gpu.zeros, 0, 16);
                    list.ResourceBarrier(&[transition(
                        &gpu.counts,
                        D3D12_RESOURCE_STATE_COPY_DEST,
                        D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                    )]);
                    list.ResourceBarrier(&[
                        transition(first, i.rest, npsr),
                        transition(second, i.rest, npsr),
                    ]);
                    list.SetPipelineState(&gpu.probe);
                    for (src, prev, field) in [(first, first, 0u64), (second, first, 8)] {
                        let table = gpu.views(host, [src, i.kept, prev, i.vectors], first, self.value, self.fence.as_ref());
                        list.SetComputeRootDescriptorTable(0, table);
                        let c = constants(
                            size,
                            i.vectors_size,
                            i.vectors_scale,
                            0.0,
                            0.0,
                            0,
                            (at + field) as u32,
                            ui_min,
                            differs_min,
                        );
                        list.SetComputeRoot32BitConstants(1, c.len() as u32, c.as_ptr().cast(), 0);
                        list.Dispatch(GRID[0].div_ceil(8), GRID[1].div_ceil(8), 1);
                    }
                    list.ResourceBarrier(&[
                        transition(first, npsr, i.rest),
                        transition(second, npsr, i.rest),
                    ]);
                    list.ResourceBarrier(&[transition(
                        &gpu.counts,
                        D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                        D3D12_RESOURCE_STATE_COPY_SOURCE,
                    )]);
                    list.CopyBufferRegion(
                        &gpu.back,
                        slot as u64 * SLOT_BYTES + 8 * u64::from(STAMPS),
                        &gpu.counts,
                        at,
                        16,
                    );
                }
            }
            self.stamp(list, 2);
            if !self.plan.extras.is_empty() {
                list.SetPipelineState(&gpu.warp);
                // Where the interface is no plane: the title's colour without it is warped.
                let plain = i.hudless.unwrap_or(i.kept);
                let flags = u32::from(i.hudless.is_some());
                for e in &self.plan.extras {
                    let (Some(to), from) = (i.generated.get(e.to), e.from) else {
                        continue;
                    };
                    let src = match from {
                        Source::Slot(k) => match i.generated.get(k) {
                            Some(t) => t,
                            None => continue,
                        },
                        Source::Title => plain,
                    };
                    let from_slot = matches!(from, Source::Slot(_));
                    let mut before = vec![transition(
                        to,
                        i.rest,
                        D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                    )];
                    if from_slot {
                        before.push(transition(src, i.rest, npsr));
                    }
                    list.ResourceBarrier(&before);
                    let table = gpu.views(host, [src, i.kept, plain, i.vectors], to, self.value, self.fence.as_ref());
                    list.SetComputeRootDescriptorTable(0, table);
                    let c = constants(
                        size,
                        i.vectors_size,
                        i.vectors_scale,
                        e.s,
                        e.t,
                        flags,
                        0,
                        ui_min,
                        differs_min,
                    );
                    list.SetComputeRoot32BitConstants(1, c.len() as u32, c.as_ptr().cast(), 0);
                    list.Dispatch(size[0].div_ceil(8), size[1].div_ceil(8), 1);
                    let mut after = vec![transition(
                        to,
                        D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                        i.rest,
                    )];
                    if from_slot {
                        after.push(transition(src, npsr, i.rest));
                    }
                    list.ResourceBarrier(&after);
                }
            }
            self.stamp(list, 3);
            if let Some(slot) = self.slot {
                list.ResolveQueryData(
                    &gpu.queries,
                    D3D12_QUERY_TYPE_TIMESTAMP,
                    slot as u32 * STAMPS,
                    STAMPS,
                    &gpu.back,
                    slot as u64 * SLOT_BYTES,
                );
            }
        }
    }
}

/// The frame's list ran (`ran`) with FSR writing `written` outputs (0: the
/// generation failed): the generated pictures to show (time order). A frame
/// whose list did not run or whose generation failed frees its read-back slot.
pub(crate) fn finish(frame: Frame, ran: bool, written: u32) -> Vec<(u32, u32, usize)> {
    let mut s = state();
    if !ran || written == 0 {
        if let Some(i) = frame.slot
            && s.slots[i].is_some_and(|p| p.value == frame.value)
        {
            s.slots[i] = None;
        }
        return Plan::standard().shown;
    }
    s.stats.made += frame.plan.extras.len() as u64;
    let wanted = 1 + frame.plan.native as u32;
    if frame.plan.native > 0 && written < wanted {
        // Refused and done again with one: only that one is there.
        if let Some(i) = frame.slot {
            s.slots[i] = s.slots[i].map(|p| Pending { probe: false, ..p });
        }
        return vec![(1, 2, frame.plan.fsr_slot)];
    }
    if frame.plan.native > 0 && !frame.plan.probe {
        s.stats.made += u64::from(written.saturating_sub(1));
    }
    frame.plan.shown
}

// ---------------------------------------------------------------- the card's part

const SOURCE: &str = r#"
// V3.0 C (crate::fgmulti): frames between the title's, warped with its motion vectors; and the check of FSR's extra
// outputs. Motion vectors point from the newer frame B (t = 1) to the older A (t = 0): A(p + m(p)) = B(p).
Texture2D<float4> src : register(t0);    // the picture warped (FSR's middle frame, or B) / checked
Texture2D<float4> titleB : register(t1); // B with its interface
Texture2D<float4> plainB : register(t2); // B without its interface (or B) / the first output
Texture2D<float4> mv : register(t3);
RWTexture2D<float4> dst : register(u0);
RWByteAddressBuffer counts : register(u1);
SamplerState lin : register(s0);
cbuffer C : register(b0) {
    uint2 osz;      // the pictures' size
    uint2 vsz;      // the part of the motion vectors used
    float2 vscale;  // motion vectors to pixels of that part
    float2 to_out;  // those pixels to the pictures'
    float s;        // the source's time
    float t;        // the time made
    uint flags;
    uint at;        // the check: the counts' byte offset
    float ui_min;   // B against B without the interface: the interface where they differ more
    float differs_min;
    uint2 pad;
};
#define F_UI 1u
float2 motion(float2 q) {
    const int2 i = clamp(int2(q * float2(vsz) / float2(osz)), int2(0, 0), int2(vsz) - 1);
    return mv.Load(int3(i, 0)).xy * vscale * to_out;
}
float most(float3 d) { return max(d.x, max(d.y, d.z)); }
bool on_ui(float2 q) {
    const int2 i = clamp(int2(q), int2(0, 0), int2(osz) - 1);
    return most(abs(titleB.Load(int3(i, 0)).rgb - plainB.Load(int3(i, 0)).rgb)) > ui_min;
}
float4 sampled(Texture2D<float4> tex, float2 q) { return tex.SampleLevel(lin, q / float2(osz), 0.0); }

[numthreads(8, 8, 1)] void warp(uint3 id : SV_DispatchThreadID) {
    if (id.x >= osz.x || id.y >= osz.y)
        return;
    const float2 q = float2(id.xy) + 0.5;
    // The interface stays where B has it.
    if ((flags & F_UI) != 0u && on_ui(q)) {
        dst[id.xy] = titleB.Load(int3(id.xy, 0));
        return;
    }
    // The texel p of B that is at q at time t: q = p + m(p) (1 - t), two steps.
    float2 p = q - motion(q) * (1.0 - t);
    p = q - motion(p) * (1.0 - t);
    // Where p's point is at the source's time.
    const float2 from = p + motion(p) * (1.0 - s);
    const bool inside = all(from >= 0.0) && all(from < float2(osz));
    float4 c;
    // Outside the source, or on the interface FSR's frame carries: B's own colour at p.
    if (!inside || ((flags & F_UI) != 0u && s < 1.0 && on_ui(from)))
        c = sampled(plainB, clamp(p, 0.5, float2(osz) - 0.5));
    else
        c = sampled(src, from);
    dst[id.xy] = c;
}

[numthreads(8, 8, 1)] void probe(uint3 id : SV_DispatchThreadID) {
    if (id.x >= 64u || id.y >= 36u)
        return;
    const int2 i = int2((float2(id.xy) + 0.5) * float2(osz) / float2(64.0, 36.0));
    const float3 o = src.Load(int3(i, 0)).rgb;
    uint was;
    if (most(abs(o - titleB.Load(int3(i, 0)).rgb)) > differs_min)
        counts.InterlockedAdd(at, 1u, was);
    if (most(abs(o - plainB.Load(int3(i, 0)).rgb)) > differs_min)
        counts.InterlockedAdd(at + 4u, 1u, was);
}
"#;

/// The passes' root constants (16).
#[allow(clippy::too_many_arguments)]
fn constants(
    size: [u32; 2],
    vsz: [u32; 2],
    vscale: [f32; 2],
    s: f32,
    t: f32,
    flags: u32,
    at: u32,
    ui_min: f32,
    differs_min: f32,
) -> [u32; 16] {
    let vsz = [vsz[0].max(1), vsz[1].max(1)];
    let vscale = vscale.map(|v| if v == 0.0 { 1.0 } else { v });
    let to_out = [
        size[0] as f32 / vsz[0] as f32,
        size[1] as f32 / vsz[1] as f32,
    ];
    [
        size[0],
        size[1],
        vsz[0],
        vsz[1],
        vscale[0].to_bits(),
        vscale[1].to_bits(),
        to_out[0].to_bits(),
        to_out[1].to_bits(),
        s.to_bits(),
        t.to_bits(),
        flags,
        at,
        ui_min.to_bits(),
        differs_min.to_bits(),
        0,
        0,
    ]
}

/// A format a shader can read a texture of `format` in (typeless to its float
/// kind); None for one our passes do not read.
fn typed(format: DXGI_FORMAT) -> Option<DXGI_FORMAT> {
    Some(match format {
        DXGI_FORMAT_R16G16_TYPELESS => DXGI_FORMAT_R16G16_FLOAT,
        DXGI_FORMAT_R32G32_TYPELESS => DXGI_FORMAT_R32G32_FLOAT,
        DXGI_FORMAT_R16G16B16A16_TYPELESS => DXGI_FORMAT_R16G16B16A16_FLOAT,
        DXGI_FORMAT_R32G32B32A32_TYPELESS => DXGI_FORMAT_R32G32B32A32_FLOAT,
        DXGI_FORMAT_R8G8B8A8_TYPELESS => DXGI_FORMAT_R8G8B8A8_UNORM,
        DXGI_FORMAT_B8G8R8A8_TYPELESS => DXGI_FORMAT_B8G8R8A8_UNORM,
        DXGI_FORMAT_R10G10B10A2_TYPELESS => DXGI_FORMAT_R10G10B10A2_UNORM,
        DXGI_FORMAT_R16G16_FLOAT
        | DXGI_FORMAT_R32G32_FLOAT
        | DXGI_FORMAT_R16G16_SNORM
        | DXGI_FORMAT_R16G16_UNORM
        | DXGI_FORMAT_R16G16B16A16_FLOAT
        | DXGI_FORMAT_R32G32B32A32_FLOAT
        | DXGI_FORMAT_R8G8B8A8_UNORM
        | DXGI_FORMAT_B8G8R8A8_UNORM
        | DXGI_FORMAT_R10G10B10A2_UNORM
        | DXGI_FORMAT_R11G11B10_FLOAT => format,
        _ => return None,
    })
}

fn format_of(texture: &ID3D12Resource) -> DXGI_FORMAT {
    // SAFETY: a live resource.
    unsafe { texture.GetDesc() }.Format
}

fn dims(texture: &ID3D12Resource) -> [u32; 2] {
    // SAFETY: a live resource.
    let desc = unsafe { texture.GetDesc() };
    [u32::try_from(desc.Width).unwrap_or(u32::MAX), desc.Height]
}

/// Sets of views a pass uses (four textures, one target), in a ring: a set
/// lasts until its list has run (at most a few passes a frame), and is
/// written again only once the fence says so ([`Gpu::views`], audit B/C 10).
const SETS: u32 = 64;
const PER_SET: u32 = 5;
/// The most passes one frame records (two checks and three warps): the ring
/// never comes round within one frame, whose list has not run yet.
const MOST_PASSES: u32 = 8;
const _: () = assert!(SETS >= 2 * MOST_PASSES);

/// Audit B/C 10: whether a set last used by the frame signalling `last` may
/// be written again by the frame signalling `this`, with the fence at
/// `completed`.
#[derive(Debug, PartialEq, Eq)]
enum Reuse {
    /// Its frame has run (or it was never used).
    Free,
    /// Its frame is still on the card: wait for `last` first.
    Wait(u64),
    /// Used by this very frame (not reached: [`MOST_PASSES`]); waiting would
    /// never end, as this frame's list has not been sent.
    ThisFrame,
}

fn reuse(last: u64, completed: u64, this: u64) -> Reuse {
    if last <= completed {
        Reuse::Free
    } else if last >= this {
        Reuse::ThisFrame
    } else {
        Reuse::Wait(last)
    }
}

/// What our passes run with.
struct Gpu {
    root: ID3D12RootSignature,
    warp: ID3D12PipelineState,
    probe: ID3D12PipelineState,
    heap: ID3D12DescriptorHeap,
    cpu: usize,
    gpu: u64,
    step: u32,
    next: AtomicU32,
    /// Per set: the fence value of the frame that last used it (audit B/C 10).
    used: [AtomicU64; SETS as usize],
    queries: ID3D12QueryHeap,
    /// The check's counts (rests common), sixteen zero bytes, the read-back.
    counts: ID3D12Resource,
    zeros: ID3D12Resource,
    back: ID3D12Resource,
    mapped: *const u8,
    frequency: u64,
}

// SAFETY: D3D12 objects are free-threaded; the mapping is read under the state's lock.
unsafe impl Send for Gpu {}
// SAFETY: as above.
unsafe impl Sync for Gpu {}

impl Gpu {
    fn get() -> Option<&'static Gpu> {
        static GPU: OnceLock<Option<Gpu>> = OnceLock::new();
        GPU.get_or_init(|| {
            let host = crate::host::host()?;
            match Gpu::new(host) {
                Ok(gpu) => {
                    tracing::info!("frame generation past 2x: our warp and check passes made");
                    Some(gpu)
                }
                Err(e) => {
                    tracing::warn!(error = %e, "frame generation past 2x: our passes could not be made; 2x");
                    None
                }
            }
        })
        .as_ref()
    }

    fn new(host: &crate::host::Host) -> windows::core::Result<Gpu> {
        use windows::core::s;
        let device = &host.device;
        let ranges = [
            D3D12_DESCRIPTOR_RANGE {
                RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SRV,
                NumDescriptors: 4,
                BaseShaderRegister: 0,
                RegisterSpace: 0,
                OffsetInDescriptorsFromTableStart: 0,
            },
            D3D12_DESCRIPTOR_RANGE {
                RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_UAV,
                NumDescriptors: 1,
                BaseShaderRegister: 0,
                RegisterSpace: 0,
                OffsetInDescriptorsFromTableStart: 4,
            },
        ];
        let params = [
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                        NumDescriptorRanges: 2,
                        pDescriptorRanges: ranges.as_ptr(),
                    },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    Constants: D3D12_ROOT_CONSTANTS {
                        ShaderRegister: 0,
                        RegisterSpace: 0,
                        Num32BitValues: 16,
                    },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_UAV,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    Descriptor: D3D12_ROOT_DESCRIPTOR {
                        ShaderRegister: 1,
                        RegisterSpace: 0,
                    },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
        ];
        let sampler = D3D12_STATIC_SAMPLER_DESC {
            Filter: D3D12_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressV: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressW: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            ComparisonFunc: D3D12_COMPARISON_FUNC_NEVER,
            MaxLOD: f32::MAX,
            ShaderRegister: 0,
            RegisterSpace: 0,
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            ..Default::default()
        };
        let desc = D3D12_ROOT_SIGNATURE_DESC {
            NumParameters: params.len() as u32,
            pParameters: params.as_ptr(),
            NumStaticSamplers: 1,
            pStaticSamplers: &sampler,
            Flags: D3D12_ROOT_SIGNATURE_FLAG_NONE,
        };
        let warp_code = crate::host::compile(SOURCE, s!("warp"), s!("cs_5_1"))?;
        let probe_code = crate::host::compile(SOURCE, s!("probe"), s!("cs_5_1"))?;
        let frequency = host
            .queue_clock(crate::queues::GRAPHICS)
            .map_or(0, |(_, f)| f);
        let buffer = |width: u64| D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: width,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        };
        let default = D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_DEFAULT,
            ..Default::default()
        };
        let readback = D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_READBACK,
            ..Default::default()
        };
        // SAFETY: descriptions that point at live data through each call; the
        // blobs' bytes used before they go; plain creation and queries; a
        // read-back buffer may stay mapped.
        unsafe {
            let mut blob: Option<windows::Win32::Graphics::Direct3D::ID3DBlob> = None;
            D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, None)?;
            let blob = blob.ok_or_else(windows::core::Error::empty)?;
            let bytes = std::slice::from_raw_parts(
                blob.GetBufferPointer().cast::<u8>(),
                blob.GetBufferSize(),
            );
            let root: ID3D12RootSignature = device.CreateRootSignature(0, bytes)?;
            let pso = |code: &[u8]| -> windows::core::Result<ID3D12PipelineState> {
                device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                    pRootSignature: std::mem::transmute_copy(&root),
                    CS: D3D12_SHADER_BYTECODE {
                        pShaderBytecode: code.as_ptr().cast(),
                        BytecodeLength: code.len(),
                    },
                    ..Default::default()
                })
            };
            let warp = pso(&warp_code)?;
            let probe = pso(&probe_code)?;
            let kind = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
            let heap: ID3D12DescriptorHeap =
                device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: kind,
                    NumDescriptors: SETS * PER_SET,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    NodeMask: 0,
                })?;
            let mut queries: Option<ID3D12QueryHeap> = None;
            device.CreateQueryHeap(
                &D3D12_QUERY_HEAP_DESC {
                    Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP,
                    Count: SLOTS as u32 * STAMPS,
                    NodeMask: 0,
                },
                &mut queries,
            )?;
            let mut counts: Option<ID3D12Resource> = None;
            let mut uav = buffer(SLOTS as u64 * 16);
            uav.Flags = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
            device.CreateCommittedResource(
                &default,
                D3D12_HEAP_FLAG_NONE,
                &uav,
                D3D12_RESOURCE_STATE_COMMON,
                None,
                &mut counts,
            )?;
            // Committed memory comes zeroed (no CREATE_NOT_ZEROED).
            let mut zeros: Option<ID3D12Resource> = None;
            device.CreateCommittedResource(
                &default,
                D3D12_HEAP_FLAG_NONE,
                &buffer(16),
                D3D12_RESOURCE_STATE_COMMON,
                None,
                &mut zeros,
            )?;
            let mut back: Option<ID3D12Resource> = None;
            device.CreateCommittedResource(
                &readback,
                D3D12_HEAP_FLAG_NONE,
                &buffer(SLOTS as u64 * SLOT_BYTES),
                D3D12_RESOURCE_STATE_COPY_DEST,
                None,
                &mut back,
            )?;
            let (counts, zeros, back) = (
                counts.ok_or_else(windows::core::Error::empty)?,
                zeros.ok_or_else(windows::core::Error::empty)?,
                back.ok_or_else(windows::core::Error::empty)?,
            );
            crate::hostmem::committed(crate::hostmem::Pool::FrameGen, &default, &counts);
            crate::hostmem::committed(crate::hostmem::Pool::FrameGen, &default, &zeros);
            crate::hostmem::committed(crate::hostmem::Pool::FrameGen, &readback, &back);
            let mut at = std::ptr::null_mut();
            back.Map(0, None, Some(&mut at))?;
            Ok(Gpu {
                cpu: heap.GetCPUDescriptorHandleForHeapStart().ptr,
                gpu: heap.GetGPUDescriptorHandleForHeapStart().ptr,
                step: device.GetDescriptorHandleIncrementSize(kind),
                heap,
                next: AtomicU32::new(0),
                used: [const { AtomicU64::new(0) }; SETS as usize],
                root,
                warp,
                probe,
                queries: queries.ok_or_else(windows::core::Error::empty)?,
                counts,
                zeros,
                back,
                mapped: at.cast::<u8>().cast_const(),
                frequency,
            })
        }
    }

    /// A set of views: `read` as t0..t3, `target` as u0; its table's address.
    /// For the frame signalling `value` on `fence`: a set whose last frame is
    /// still on the card is waited for before it is written (audit B/C 10).
    fn views(
        &self,
        host: &crate::host::Host,
        read: [&ID3D12Resource; 4],
        target: &ID3D12Resource,
        value: u64,
        fence: Option<&ID3D12Fence>,
    ) -> D3D12_GPU_DESCRIPTOR_HANDLE {
        let set = self.next.fetch_add(1, Relaxed) % SETS;
        let last = self.used[set as usize].swap(value, Relaxed);
        if let Some(fence) = fence {
            // SAFETY: our live fence.
            let completed = unsafe { fence.GetCompletedValue() };
            match reuse(last, completed, value) {
                Reuse::Free => {}
                Reuse::Wait(last) => {
                    RING_WAITS.fetch_add(1, Relaxed);
                    // SAFETY: our live fence; no event: returns once it reaches `last`.
                    if let Err(e) = unsafe { fence.SetEventOnCompletion(last, windows::Win32::Foundation::HANDLE::default()) } {
                        tracing::warn!(error = %e, "frame generation past 2x: waiting for a set of views failed");
                    }
                }
                Reuse::ThisFrame => {
                    static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
                    if !SAID.swap(true, Relaxed) {
                        tracing::warn!("frame generation past 2x: the ring of views came round within one frame (said once)");
                    }
                }
            }
        }
        let at = |k: u32| (set * PER_SET + k) * self.step;
        for (k, texture) in read.iter().enumerate() {
            let format = typed(format_of(texture)).unwrap_or_else(|| format_of(texture));
            let view = D3D12_SHADER_RESOURCE_VIEW_DESC {
                Format: format,
                ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
                Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                    Texture2D: D3D12_TEX2D_SRV {
                        MostDetailedMip: 0,
                        MipLevels: 1,
                        ..Default::default()
                    },
                },
            };
            let cpu = D3D12_CPU_DESCRIPTOR_HANDLE {
                ptr: self.cpu + at(k as u32) as usize,
            };
            // SAFETY: a slot of our heap; a live texture.
            unsafe {
                host.device
                    .CreateShaderResourceView(*texture, Some(&view), cpu);
            }
            crate::shows::wrote(cpu, Some(texture), "as a view of frame generation past 2x");
        }
        let target_view = D3D12_UNORDERED_ACCESS_VIEW_DESC {
            Format: typed(format_of(target)).unwrap_or_else(|| format_of(target)),
            ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
            Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                Texture2D: D3D12_TEX2D_UAV {
                    MipSlice: 0,
                    PlaneSlice: 0,
                },
            },
        };
        let cpu = D3D12_CPU_DESCRIPTOR_HANDLE {
            ptr: self.cpu + at(4) as usize,
        };
        // SAFETY: as above; a texture made with unordered access.
        unsafe {
            host.device.CreateUnorderedAccessView(
                target,
                None::<&ID3D12Resource>,
                Some(&target_view),
                cpu,
            );
        }
        crate::shows::wrote(cpu, Some(target), "as a target of frame generation past 2x");
        D3D12_GPU_DESCRIPTOR_HANDLE {
            ptr: self.gpu + u64::from(at(0)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_do_nothing_past_2x_when_both_switches_are_off() {
        let c = Config::from_text(None, None, None);
        assert!(!c.active());
        assert_eq!(c.offer(), 1);
        // (The test process sets neither switch.)
        assert!(!config().active());
        assert_eq!(fsr_offer(), 1);
        assert_eq!(live_most(1), 1);
        assert!(begin(1, 120.0, true, DXGI_FORMAT_R16G16_FLOAT, 0, 1, None).is_none());
        assert_eq!(status_note(3), "");
        // Audit B/C 10: a set of views is written again only once its frame has run.
        assert_eq!(reuse(0, 0, 1), Reuse::Free, "never used");
        assert_eq!(reuse(40, 40, 57), Reuse::Free, "its frame has run");
        assert_eq!(reuse(41, 40, 57), Reuse::Wait(41), "its frame is on the card: wait for it");
        assert_eq!(reuse(57, 40, 57), Reuse::ThisFrame, "never waited for: this frame's list is not sent");
        assert!(SETS >= 2 * MOST_PASSES);
        let on = Config::from_text(Some("3"), None, Some("60"));
        assert!(on.active() && on.offer() == 3 && on.min_fps == 60.0);
        assert_eq!(Config::from_text(Some("2"), Some("1"), None).offer(), 3);
    }

    #[test]
    fn should_show_only_the_first_output_until_fsr_is_seen_writing_the_others() {
        let testing = plan_for(3, Mode::Native(Native::START));
        assert_eq!(
            (testing.fsr_slot, testing.native, testing.probe),
            (0, 2, true)
        );
        assert_eq!(testing.shown, [(1, 2, 0)]);
        let honoured = plan_for(3, Mode::Native(Native::Honoured));
        assert!(!honoured.probe);
        assert_eq!(honoured.shown, [(1, 4, 0), (2, 4, 1), (3, 4, 2)]);
        assert_eq!(plan_for(2, Mode::Native(Native::Refused)), Plan::standard());
        assert_eq!(plan_for(1, Mode::Native(Native::START)), Plan::standard());
        assert_eq!(plan_for(1, Mode::Standard), Plan::standard());
    }

    #[test]
    fn should_decide_fsrs_count_only_from_frames_with_movement() {
        let mut n = Native::START;
        // A still picture tells nothing.
        for _ in 0..100 {
            n = n.observe(0, 0, 0);
        }
        assert!(matches!(
            n,
            Native::Testing {
                readings: 100,
                moving: 0,
                ..
            }
        ));
        // Moving, extra output written and unlike the first: honoured after 8.
        for _ in 0..7 {
            n = n.observe(500, 400, 300);
        }
        assert!(matches!(n, Native::Testing { .. }));
        assert_eq!(n.observe(500, 400, 300), Native::Honoured);
        // The extra output left as the title's picture (not written): refused.
        let mut r = Native::START;
        for _ in 0..PROBE_DECIDE {
            r = r.observe(500, 0, 500);
        }
        assert_eq!(r, Native::Refused);
        // A copy of the first output is not another frame.
        let mut c = Native::START;
        for _ in 0..PROBE_DECIDE {
            c = c.observe(500, 500, 0);
        }
        assert_eq!(c, Native::Refused);
        // Undecided for too long: refused; decided states stay.
        let mut u = Native::START;
        for _ in 0..PROBE_MOST {
            u = u.observe(0, 0, 0);
        }
        assert_eq!(u, Native::Refused);
        assert_eq!(Native::Honoured.observe(0, 0, 0), Native::Honoured);
    }

    #[test]
    fn should_warp_from_the_nearest_frame_and_fall_back_to_the_middle_when_not_ready() {
        let three = plan_for(2, Mode::Own { ready: true });
        assert_eq!(three.fsr_slot, 1);
        assert_eq!(three.shown, [(1, 3, 0), (2, 3, 1)]);
        // FSR's slot is read before it is written over.
        assert_eq!(three.extras[0].from, Source::Slot(1));
        assert_eq!(three.extras[1].to, 1);
        let four = plan_for(3, Mode::Own { ready: true });
        assert_eq!(four.shown, [(1, 4, 0), (2, 4, 1), (3, 4, 2)]);
        for e in three.extras.iter().chain(&four.extras) {
            assert!((e.t - e.s).abs() <= 0.34, "{e:?}");
        }
        assert_eq!(plan_for(3, Mode::Own { ready: false }).shown, [(1, 2, 1)]);
        assert_eq!(plan_for(1, Mode::Own { ready: true }), Plan::standard());
    }

    #[test]
    fn should_pace_pictures_at_their_times_and_the_titles_last() {
        let i = Duration::from_millis(20);
        let (first, at, kept) = timeline(i, &[(1, 2, 0)]);
        assert_eq!(
            (first, kept),
            (Duration::from_millis(10), Duration::from_millis(10))
        );
        assert_eq!(at, [(Duration::ZERO, 0)]);
        let (first, at, kept) = timeline(i, &[(1, 4, 0), (2, 4, 1), (3, 4, 2)]);
        assert_eq!(first, Duration::from_millis(5));
        assert_eq!(
            at,
            [
                (Duration::ZERO, 0),
                (Duration::from_millis(5), 1),
                (Duration::from_millis(10), 2)
            ]
        );
        assert_eq!(kept, Duration::from_millis(15));
        // Held at 2x within a 4x slot set: the middle frame, then the title's half a frame later.
        let (_, at, kept) = timeline(i, &[(1, 2, 1)]);
        assert_eq!(
            (at, kept),
            (vec![(Duration::ZERO, 1)], Duration::from_millis(10))
        );
        // The same as the old even steps (interval / (each + 1)).
        let i = Duration::from_micros(33_333);
        let (_, at, kept) = timeline(i, &[(1, 3, 0), (2, 3, 1)]);
        let step = i / 3;
        assert!(
            at[1].0.abs_diff(step) <= Duration::from_nanos(2)
                && kept.abs_diff(step * 2) <= Duration::from_nanos(2)
        );
    }

    #[test]
    fn should_label_what_is_shown_for_the_overlay() {
        assert_eq!(label_for(4, true, 30.0), "4x Bogdy");
        assert_eq!(label_for(3, true, 30.0), "3x Bogdy");
        assert_eq!(label_for(2, true, 30.0), "2x FSR (Bogdy, base under 30 fps)");
        assert_eq!(label_for(2, false, 30.0), "2x FSR");
    }

    #[test]
    fn should_offer_nothing_past_2x_without_a_switch() {
        let off = Config::from_text(None, None, None);
        assert!(!off.active() && off.offer() == 1 && off.min_fps == 30.0);
    }

    #[test]
    fn should_gate_the_own_way_on_the_base_rate_with_a_band() {
        assert!(!gate(false, 49.0, 50.0));
        assert!(gate(false, 50.0, 50.0));
        assert!(gate(true, 46.0, 50.0));
        assert!(!gate(true, 44.0, 50.0));
    }

    #[test]
    fn should_compile_the_warp_and_check_passes() {
        use windows::core::s;
        crate::host::compile(SOURCE, s!("warp"), s!("cs_5_1")).expect("warp compiles");
        crate::host::compile(SOURCE, s!("probe"), s!("cs_5_1")).expect("check compiles");
    }

    #[test]
    fn should_read_the_motion_vectors_in_a_typed_format() {
        assert_eq!(
            typed(DXGI_FORMAT_R16G16_TYPELESS),
            Some(DXGI_FORMAT_R16G16_FLOAT)
        );
        assert_eq!(
            typed(DXGI_FORMAT_R16G16_FLOAT),
            Some(DXGI_FORMAT_R16G16_FLOAT)
        );
        assert_eq!(typed(DXGI_FORMAT_R32_TYPELESS), None);
        let c = constants(
            [2560, 1440],
            [1712, 960],
            [0.0, 2.0],
            0.5,
            0.25,
            1,
            8,
            0.01,
            0.005,
        );
        assert_eq!(f32::from_bits(c[4]), 1.0);
        assert!((f32::from_bits(c[6]) - 2560.0 / 1712.0).abs() < 1e-6);
        assert_eq!((c[10], c[11]), (1, 8));
    }
}
