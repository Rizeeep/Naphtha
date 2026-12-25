//! The one source of the engine's figures: the F9 monitor, the F10 menu, the
//! 60 second benchmark and the support report all read them here, so that no
//! two of them can say different things of the same run.
//!
//! What is kept apart, because it is not the same thing:
//!
//! - the title's frames (`frame`): the time between two presents of the
//!   title's own. This is the real frame rate;
//! - the swap chain's presents (`presented`): the title's frames and those
//!   frame generation adds, counted as they are shown. Never the title's rate
//!   times a factor: where a runtime does not tell how many it showed, there
//!   is no figure;
//! - the processor's time preparing a frame's submissions and the card's time
//!   with work of ours queued (`second`), by the layer's own clocks.
//!
//! The statistics (the lows, P99, the hitches) are of play alone ([`Play`]):
//! a load, a menu and the two seconds after them are kept apart, so that a
//! minute with a loading screen in it says how smooth the play was. A freeze
//! in play (a long frame between two frames of the world) is play, and is
//! counted. The graph and the last second's rate still have every frame.
//!
//! Every time is monotonic (`Instant`). The windows are bounded. The thread
//! that presents counts each of the title's frames and each present (two
//! atomic adds) and reads one atomic while nobody asks for frame times; the
//! rest (statistics, sensors, files, frame generation's rates) is done by the
//! threads that show them. One record a second is always kept for the last
//! two minutes ([`Moment`]): what led to a failure, at the cost of one short
//! lock a second.
//!
//! A figure that is not there is `None`, never zero.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

// ---- Who asks --------------------------------------------------------------

/// The F9 monitor shows.
pub const MONITOR: u32 = 1;
/// The F10 menu shows.
pub const MENU: u32 = 2;
/// The benchmark counts down or records.
pub const BENCHMARK: u32 = 4;

static WANTED: AtomicU32 = AtomicU32::new(0);

/// `who` starts or stops asking for frame times. With nobody left, the frame
/// times kept are dropped.
pub fn want(who: u32, on: bool) {
    let before = if on { WANTED.fetch_or(who, Ordering::AcqRel) } else { WANTED.fetch_and(!who, Ordering::AcqRel) };
    let now = if on { before | who } else { before & !who };
    if now == 0 && before != 0 {
        let mut w = window();
        (w.minute, w.play) = (VecDeque::new(), VecDeque::new());
        (w.minute_ms, w.gap) = (0.0, true);
        // A warm-up begun before nobody looked is not one when they look
        // again, and a frame held then is not shown.
        w.filter.forget();
    }
}

/// Whether anybody asks for frame times.
pub fn wanted() -> u32 {
    WANTED.load(Ordering::Acquire)
}

// ---- The title's frames ----------------------------------------------------

/// The frame times kept for the monitor: the last minute's.
const WINDOW_MS: f64 = 60_000.0;
/// The most frame times kept, whatever the rate (a minute at 1000 FPS).
const WINDOW_MOST: usize = 60_000;
/// The most frame times one recording keeps (its minute, at 4000 FPS).
const RECORD_MOST: usize = 240_000;

struct Window {
    /// Milliseconds, oldest first.
    minute: VecDeque<f32>,
    /// Whether each frame of `minute` is of play ([`Play`]), in its order.
    play: VecDeque<bool>,
    minute_ms: f64,
    /// The next interval began before anybody asked: not kept.
    gap: bool,
    filter: Play,
    /// Whether the long frame [`Play`] holds for the one after it came whole
    /// (not begun before anybody asked or before the recording).
    held_whole: bool,
    record: Option<Recording>,
}

/// The frame times of a benchmark, from the first whole frame on: those of
/// play ([`Play`]); the rest only counted.
struct Recording {
    times: Vec<f32>,
    ms: f64,
    presents: (Instant, u64),
    /// Frames past [`RECORD_MOST`], not kept.
    dropped: u64,
    /// Frames that were not of play, and their milliseconds.
    left_out: u64,
    left_out_ms: f64,
    /// Of them, the frames of [`STALL_MS`] or more themselves: loads.
    stalls: u64,
}

static WINDOW: Mutex<Window> = Mutex::new(Window {
    minute: VecDeque::new(),
    play: VecDeque::new(),
    minute_ms: 0.0,
    gap: true,
    filter: Play::NEW,
    held_whole: false,
    record: None,
});

// ---- Play and what is not ---------------------------------------------------

/// A frame this long is a load, or a freeze in play: which, the frames
/// beside it say ([`Play`]).
pub const STALL_MS: f32 = 500.0;
/// A frame of fewer draws, once one has drawn the world, is a loading screen
/// or a menu; one of this many or more is a frame of the world.
pub const MENU_DRAWS: u64 = 20;
/// The frames this long after a load or a menu are not counted: the shaders
/// and the streaming warm up again.
pub const WARM_MS: f32 = 2000.0;

/// Which of the title's frames are of play: those the statistics count.
///
/// - A frame of fewer than [`MENU_DRAWS`] draws once a frame has drawn the
///   world is a loading screen or a menu: not play.
/// - A frame of [`STALL_MS`] or more between two frames of the world (of
///   [`MENU_DRAWS`] draws or more each) is a freeze in play: counted as any
///   other frame, and the worst thing play can have. Beside any other frame
///   (or the first after a start) it is a load: not play. It waits for the
///   frame after it to be told apart ([`Decided`]).
/// - Every frame of the [`WARM_MS`] after a load or a menu is not play.
///
/// The time after is counted in the frames' own time (the times between
/// presents follow one another), so the rule needs no clock.
/// Ported code: see NOTICE.md.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Play {
    /// Milliseconds of frames still to leave out after the last load or menu.
    warm_left: f32,
    /// A frame drew the world: from then on few draws mean a loading screen.
    seen_world: bool,
    /// The draws of the frame before; `None` at a start.
    before: Option<u64>,
    /// A frame of [`STALL_MS`] or more after a frame of the world, waiting for
    /// the frame after it: its milliseconds.
    held: Option<f32>,
}

/// What one frame decided: the long frame held before it, if one waited (its
/// milliseconds, and whether it is of play), and the frame itself (`None`:
/// held in its turn, for the frame after it).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Decided {
    pub held: Option<(f32, bool)>,
    pub now: Option<bool>,
}

impl Play {
    pub const NEW: Play = Play { warm_left: 0.0, seen_world: false, before: None, held: None };

    /// A frame of `ms` with `draws` draws on the host.
    pub fn take(&mut self, ms: f32, draws: u64) -> Decided {
        let world = draws >= MENU_DRAWS;
        // The long frame before this one: a freeze in play if this one is of
        // the world too (it opens no warm-up), a load if not.
        let held = self.held.take().map(|long| (long, if world { self.count_down(long) } else { self.stall() }));
        if world {
            self.seen_world = true;
        }
        let before = self.before.replace(draws);
        if ms >= STALL_MS {
            if before.is_some_and(|d| d >= MENU_DRAWS) {
                self.held = Some(ms);
                return Decided { held, now: None };
            }
            return Decided { held, now: Some(self.stall()) };
        }
        let menu = !world && self.seen_world;
        let now = if menu { self.stall() } else { self.count_down(ms) };
        Decided { held, now: Some(now) }
    }

    /// A load or a menu: not play, and the warm-up after it begins again.
    fn stall(&mut self) -> bool {
        self.warm_left = WARM_MS;
        false
    }

    /// A frame of the world: play, unless the warm-up still runs.
    fn count_down(&mut self, ms: f32) -> bool {
        if self.warm_left > 0.0 {
            // The frame that ends the warm-up is the first one counted again.
            self.warm_left -= ms;
            return self.warm_left <= 0.0;
        }
        true
    }

    /// Nobody looked for a while: no warm-up, no frame before, none held.
    pub fn forget(&mut self) {
        (self.warm_left, self.before, self.held) = (0.0, None, None);
    }
}

fn window() -> MutexGuard<'static, Window> {
    WINDOW.lock().unwrap_or_else(|e| e.into_inner())
}

/// The title's frames presented so far, counted whoever asks: frame
/// generation's rates ([`generation`]) take them against [`presents`] over the
/// same stretch.
static FRAMES: AtomicU64 = AtomicU64::new(0);

/// One of the title's frames was presented `us` microseconds after the one
/// before it, with `draws` draws run on the host since. On the thread that
/// presents: one atomic add, and one atomic read while nobody asks.
pub(crate) fn frame(us: u32, draws: u64) {
    FRAMES.fetch_add(1, Ordering::Relaxed);
    if wanted() != 0 {
        window().push(us as f32 / 1000.0, draws);
    }
}

/// The title's own frames presented so far.
pub fn frames() -> u64 {
    FRAMES.load(Ordering::Relaxed)
}

impl Window {
    fn push(&mut self, ms: f32, draws: u64) {
        // The filter sees the interval begun before anybody asked too: a load
        // in it still leaves the next two seconds out.
        let whole = !std::mem::take(&mut self.gap);
        let decided = self.filter.take(ms, draws);
        if let Some((long, play)) = decided.held
            && std::mem::take(&mut self.held_whole)
        {
            self.add(long, play);
        }
        match decided.now {
            Some(play) if whole => self.add(ms, play),
            Some(_) => {}
            None => self.held_whole = whole,
        }
    }

    /// A recording begins: from the next whole frame, and not with a frame
    /// held from before it.
    fn start(&mut self, recording: Recording) {
        (self.gap, self.held_whole) = (true, false);
        self.record = Some(recording);
    }

    fn add(&mut self, ms: f32, play: bool) {
        self.minute.push_back(ms);
        self.play.push_back(play);
        self.minute_ms += f64::from(ms);
        while self.minute.len() > 1
            && (self.minute_ms - f64::from(self.minute[0]) >= WINDOW_MS || self.minute.len() > WINDOW_MOST)
        {
            self.minute_ms -= f64::from(self.minute.pop_front().unwrap_or(0.0));
            self.play.pop_front();
        }
        if let Some(r) = &mut self.record {
            if !play {
                r.left_out += 1;
                r.left_out_ms += f64::from(ms);
                r.stalls += u64::from(ms >= STALL_MS);
            } else if r.times.len() < RECORD_MOST {
                r.times.push(ms);
                r.ms += f64::from(ms);
            } else {
                r.dropped += 1;
            }
        }
    }
}

/// The last minute's frame times in `all`, and those of play alone
/// ([`Play`]) in `play` (their room is used again), oldest first.
pub fn copy_minute(all: &mut Vec<f32>, play: &mut Vec<f32>) {
    let w = window();
    all.clear();
    let (a, b) = w.minute.as_slices();
    all.extend_from_slice(a);
    all.extend_from_slice(b);
    play.clear();
    play.extend(w.minute.iter().zip(&w.play).filter(|p| *p.1).map(|p| *p.0));
}

/// Starts a recording at the next whole frame.
pub fn start_recording() {
    window().start(Recording {
        times: Vec::with_capacity(16_384),
        ms: 0.0,
        presents: (Instant::now(), presents()),
        dropped: 0,
        left_out: 0,
        left_out_ms: 0.0,
        stalls: 0,
    });
}

/// How much of the recording there is, in milliseconds of the title's frames
/// of play.
pub fn recorded_ms() -> Option<f64> {
    window().record.as_ref().map(|r| r.ms)
}

/// What a recording holds.
#[derive(Debug, Clone, PartialEq)]
pub struct Recorded {
    /// The title's frame times of play ([`Play`]), milliseconds, in order.
    pub times: Vec<f32>,
    /// What the swap chain was given a second over the same stretch, with
    /// frame generation's frames; `None` where its runtime does not say.
    pub presented_fps: Option<f64>,
    /// Frames that did not fit (0 under 4000 FPS).
    pub dropped: u64,
    /// Frames that were not of play (loads, menus, the two seconds after),
    /// and their seconds: not in `times`.
    pub left_out: u64,
    pub left_out_seconds: f64,
    /// Of those, the frames of 500 ms or more themselves: loads. The freezes
    /// in play are in `times` (see [`Stats::freezes`]).
    pub stalls: u64,
}

/// Ends the recording and takes it.
pub fn take_recording() -> Option<Recorded> {
    let r = window().record.take()?;
    let now = (Instant::now(), presents());
    Some(Recorded {
        times: r.times,
        presented_fps: presents_counted().then(|| rate(r.presents, now)),
        dropped: r.dropped,
        left_out: r.left_out,
        left_out_seconds: r.left_out_ms / 1000.0,
        stalls: r.stalls,
    })
}

/// Drops the recording (cancelled).
pub fn cancel_recording() {
    window().record = None;
}

// ---- What reaches the screen -----------------------------------------------

/// Swap chain presents so far, on either path.
static PRESENTS: AtomicU64 = AtomicU64::new(0);

/// `n` more frames were handed to the screen.
pub(crate) fn presented(n: u64) {
    PRESENTS.fetch_add(n, Ordering::Relaxed);
}

pub fn presents() -> u64 {
    PRESENTS.load(Ordering::Relaxed)
}

/// Whether [`presents`] counts every frame shown. XeSS's frame generation
/// presents its own frames inside its runtime and does not say how many.
pub fn presents_counted() -> bool {
    crate::xefg::status().is_none()
}

/// Presents a second between two counts.
pub fn rate(before: (Instant, u64), now: (Instant, u64)) -> f64 {
    let seconds = now.0.saturating_duration_since(before.0).as_secs_f64();
    if seconds > 0.0 { now.1.saturating_sub(before.1) as f64 / seconds } else { 0.0 }
}

/// The rates' line of the log (every five seconds): what reaches the screen, generated frames
/// with the title's own, and the share of the last second in which the card had work of ours
/// queued (counted by the fences: a count, not the card's own clock).
pub(crate) fn rates_line() {
    static LAST: Mutex<Option<(Instant, u64)>> = Mutex::new(None);
    let now = (Instant::now(), presents());
    let Some(before) = LAST.lock().unwrap_or_else(|e| e.into_inner()).replace(now) else { return };
    let presented = rate(before, now);
    match last_second() {
        Some(s) => tracing::info!(
            "frame rates: presented_fps={presented:.1} card_busy_pct={:.0} card_busy_ms={:.1}",
            s.busy_pct,
            s.card_ms()
        ),
        None => tracing::info!("frame rates: presented_fps={presented:.1}"),
    }
}

// ---- Frame generation's rates ----------------------------------------------

/// The title's frames and the presents at one moment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Count {
    pub at: Instant,
    pub frames: u64,
    pub presents: u64,
}

/// The counts now. The presents are read first: the thread that presents
/// counts the present of one of the title's frames before the frame, so one
/// made between the two reads is a frame without its present (a generated
/// frame too few), not a present without its frame (one too many). Where a
/// pacer presents later ([`crate::dlssfg`]'s FSR), [`Generation::between`]
/// keeps the multiplier from going under 1.
pub fn count() -> Count {
    let presents = presents();
    Count { at: Instant::now(), frames: frames(), presents }
}

/// Frame generation's figures over one stretch: the title's frames and what
/// reached the screen, counted over the same time, so that the multiplier is
/// what was shown and not what was asked for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Generation {
    /// The stretch, seconds.
    pub seconds: f64,
    /// The title's own frames a second.
    pub real_fps: f64,
    /// What reached the screen a second, the title's and the generated;
    /// `None` where the runtime does not say how many it showed.
    pub shown_fps: Option<f64>,
    /// The frames frame generation added a second (shown less the title's);
    /// `None` as above.
    pub generated_fps: Option<f64>,
    /// Shown over the title's, over the same stretch; `None` as above or
    /// without a frame of the title's.
    pub multiplier: Option<f64>,
}

/// The stretch frame generation's figures are over: about a second, as the
/// monitor's rate.
const SPAN: Duration = Duration::from_secs(1);
/// The shortest stretch a figure is given for: fewer frames say nothing.
const LEAST: Duration = Duration::from_millis(200);
/// Counts closer than this are one (the monitor and the menu asking at once).
const STEP: Duration = Duration::from_millis(100);
/// A count older than this is of a time nobody looked: not one stretch with now.
const STALE: Duration = Duration::from_secs(3);

impl Generation {
    /// Between two counts (`counted`: [`presents_counted`]); `None` over less
    /// than [`LEAST`].
    pub fn between(before: Count, now: Count, counted: bool) -> Option<Generation> {
        let seconds = now.at.saturating_duration_since(before.at).as_secs_f64();
        if seconds < LEAST.as_secs_f64() {
            return None;
        }
        let frames = now.frames.saturating_sub(before.frames);
        let shown = now.presents.saturating_sub(before.presents);
        let per = |n: u64| n as f64 / seconds;
        Some(Generation {
            seconds,
            real_fps: per(frames),
            shown_fps: counted.then(|| per(shown)),
            generated_fps: counted.then(|| per(shown.saturating_sub(frames))),
            // Never under 1: a present missed at an end of the stretch is not
            // a frame taken away.
            multiplier: (counted && frames > 0).then(|| shown.max(frames) as f64 / frames as f64),
        })
    }
}

static COUNTS: Mutex<VecDeque<Count>> = Mutex::new(VecDeque::new());

/// Frame generation's figures over about the last second, for the monitor
/// and the menu: each call keeps a count (on the thread that shows them, never
/// the one that presents). `None` until two counts are far enough apart.
pub fn generation() -> Option<Generation> {
    let now = count();
    let mut counts = COUNTS.lock().unwrap_or_else(|e| e.into_inner());
    keep(&mut counts, now);
    Generation::between(*counts.front()?, now, presents_counted())
}

/// Keeps `now` among `counts`, oldest first: the newest that is at least
/// [`SPAN`] old and those after it, at most one each [`STEP`].
fn keep(counts: &mut VecDeque<Count>, now: Count) {
    if counts.back().is_some_and(|last| now.at.saturating_duration_since(last.at) > STALE) {
        counts.clear();
    }
    if counts.back().is_none_or(|last| now.at.saturating_duration_since(last.at) >= STEP) {
        counts.push_back(now);
    }
    while counts.len() > 2 && now.at.saturating_duration_since(counts[1].at) >= SPAN {
        counts.pop_front();
    }
}

// ---- The last second -------------------------------------------------------

/// The frame line's figures of one second, a frame's share of each.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Second {
    pub fps: f64,
    /// The mean interval between the title's presents.
    pub ms: f64,
    /// The processor preparing the frame's submissions (the layer's part; the
    /// title's own threads are not in it).
    pub prepare_ms: f64,
    /// The submitting thread waiting for the card.
    pub wait_ms: f64,
    /// The share of the second in which the card had work of ours queued, by
    /// the fences. Not the card's own clock.
    pub busy_pct: f64,
    /// Title memory copied.
    pub copied_mb: f64,
    pub draws: f64,
}

impl Second {
    /// The card's time a frame, by [`Second::busy_pct`].
    pub fn card_ms(&self) -> f64 {
        self.ms * self.busy_pct / 100.0
    }
}

/// One second of the run, kept for the last [`MOMENTS`]: the memory's history
/// in the monitor, and what a failure's report shows of the time before it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Moment {
    pub at: Instant,
    pub second: Second,
    /// The card's own memory this process uses and its budget, as DXGI counts
    /// them, bytes; `None` without a usable budget.
    pub vram: Option<(u64, u64)>,
    /// Pipelines being made or waiting.
    pub making: u64,
    /// The memory manager's zone ([`crate::vramzones`]).
    pub zone: u8,
}

/// Two minutes.
pub const MOMENTS: usize = 120;

static HISTORY: Mutex<VecDeque<Moment>> = Mutex::new(VecDeque::new());

fn history() -> MutexGuard<'static, VecDeque<Moment>> {
    HISTORY.lock().unwrap_or_else(|e| e.into_inner())
}

/// A second of the run was counted (`host`'s meter).
pub(crate) fn second(second: Second) {
    let vram = crate::cardmem::figures().filter(|f| f.system != 0).map(|f| (f.used, f.system));
    let moment = Moment {
        at: Instant::now(),
        second,
        vram,
        making: crate::pipeline::host_counts()[3] as u64,
        zone: crate::vramzones::now() as u8,
    };
    let mut h = history();
    if h.len() >= MOMENTS {
        h.pop_front();
    }
    h.push_back(moment);
}

/// The last second counted, if it is of the last three (a load presents
/// nothing for longer than that: an old figure is not a live one).
pub fn last_second() -> Option<Second> {
    history().back().filter(|m| m.at.elapsed().as_secs_f32() < 3.0).map(|m| m.second)
}

/// The last two minutes, one a second, oldest first.
pub fn moments() -> Vec<Moment> {
    history().iter().copied().collect()
}

/// The last `seconds` before now as lines of text, for a failure's report:
/// bounded, with nothing of the player's in it.
pub fn last_moments(seconds: usize) -> String {
    let h = history();
    let mut out = String::new();
    for m in h.iter().skip(h.len().saturating_sub(seconds)) {
        use std::fmt::Write;
        let _ = write!(
            out,
            "\n  -{:.0} s: {:.1} fps, {:.1} ms a frame, card busy {:.0}%, waiting for it {:.1} ms",
            m.at.elapsed().as_secs_f32(),
            m.second.fps,
            m.second.ms,
            m.second.busy_pct,
            m.second.wait_ms,
        );
        match m.vram {
            Some((used, budget)) => {
                let _ = write!(out, ", card memory {} of {} MB (zone {})", used >> 20, budget >> 20, m.zone);
            }
            None => out.push_str(", no card memory budget reported"),
        }
        if m.making > 0 {
            let _ = write!(out, ", {} pipelines being made", m.making);
        }
    }
    out
}

// ---- Everything now --------------------------------------------------------

/// The figures of this moment, each from its one source: what the menu's
/// header shows and the benchmark samples. Not for the thread that presents.
#[derive(Debug, Clone, Copy, Default)]
pub struct Now {
    pub second: Option<Second>,
    /// The card's own memory this process uses and its budget, bytes.
    pub vram: Option<(u64, u64)>,
    /// This process's memory, bytes.
    pub ram: u64,
    /// In percent: this process and the whole PC, of all processors; the
    /// busiest thread, of one.
    pub cpu: Option<(f32, f32, Option<f32>)>,
    pub sensors: Option<crate::sensors::Reading>,
}

pub fn now() -> Now {
    Now {
        second: last_second(),
        vram: crate::cardmem::figures().filter(|f| f.system != 0).map(|f| (f.used, f.system)),
        ram: crate::host::private_resident(),
        cpu: crate::cpuload::percent(),
        sensors: crate::sensors::latest(),
    }
}

/// The card's memory alone (the menu's header asks it every second).
pub fn vram() -> Option<(u64, u64)> {
    crate::cardmem::figures().filter(|f| f.system != 0).map(|f| (f.used, f.system))
}

// ---- Statistics ------------------------------------------------------------

/// A frame at 60 a second.
pub const BUDGET_60_MS: f32 = 1000.0 / 60.0;

/// The statistics of a stretch of the title's frames. The formulas are the
/// launcher's (`launcher/src-tauri/src/frametimes.rs`):
///
/// - average FPS: frames over time, not the mean of the rates;
/// - minimum FPS: the slowest whole second, frames over time;
/// - 1% and 0.1% low: the rate of the slowest 1% and 0.1% of the frames,
///   counted by frames (that many frames over their time). Not said under 100
///   and 1000 frames: there would be less than one frame;
/// - P95 and P99: the time 95% and 99% of the frames do not pass;
/// - the counts over a time are cumulative: a frame of 120 ms is in all;
/// - the hitches: frames of 50 ms or more and of 100 ms or more (cumulative
///   too), a minute of these frames ([`Stats::per_minute`]);
/// - the freezes: frames of [`STALL_MS`] or more. Of play, these are the
///   freezes in play ([`Play`]): they are in every figure above too.
///
/// What frames they are of is the caller's: the monitor and the benchmark
/// give those of play ([`Play`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Stats {
    pub frames: u64,
    pub seconds: f64,
    pub avg_fps: f64,
    pub min_fps: Option<f64>,
    pub low1_fps: Option<f64>,
    pub low01_fps: Option<f64>,
    pub mean_ms: f64,
    pub median_ms: f64,
    pub p95_ms: f64,
    pub p99_ms: f64,
    pub longest_ms: f64,
    /// Frames over 16.67 ms (the time of one at 60 FPS), 33.3, 50 and 100 ms.
    pub over_16: u64,
    pub over_33: u64,
    pub over_50: u64,
    pub over_100: u64,
    pub stutters: u64,
    /// Frames of 50 ms or more, and of 100 ms or more.
    pub hitches_50: u64,
    pub hitches_100: u64,
    /// Frames of [`STALL_MS`] or more.
    pub freezes: u64,
}

/// A hundredth of a millisecond past the mark, so that a frame held at
/// exactly 60 or 30 FPS is not one over it.
const SLACK_MS: f32 = 0.01;

/// The least seconds of frames a count a minute is given for: fewer would
/// make one hitch a dozen a minute.
pub const PER_MINUTE_LEAST_S: f64 = 10.0;

impl Stats {
    /// Of `times`, milliseconds in order; `None` of none.
    pub fn of(times: &[f32]) -> Option<Stats> {
        let n = times.len();
        if n == 0 {
            return None;
        }
        let mut sorted = times.to_vec();
        sorted.sort_unstable_by(f32::total_cmp);
        let total: f64 = sorted.iter().map(|&t| f64::from(t)).sum();
        if total <= 0.0 {
            return None;
        }
        let at = |share: f64| f64::from(sorted[((n - 1) as f64 * share).round() as usize]);
        let low = |one_in: usize| {
            (n >= one_in).then(|| {
                let count = n.div_ceil(one_in);
                count as f64 * 1000.0 / sorted[n - count..].iter().map(|&t| f64::from(t)).sum::<f64>()
            })
        };
        let over = |ms: f32| (n - sorted.partition_point(|&t| t <= ms + SLACK_MS)) as u64;
        let from = |ms: f32| (n - sorted.partition_point(|&t| t < ms)) as u64;
        Some(Stats {
            frames: n as u64,
            seconds: total / 1000.0,
            avg_fps: n as f64 * 1000.0 / total,
            min_fps: slowest_second(times),
            low1_fps: low(100),
            low01_fps: low(1000),
            mean_ms: total / n as f64,
            median_ms: at(0.5),
            p95_ms: at(0.95),
            p99_ms: at(0.99),
            longest_ms: at(1.0),
            over_16: over(BUDGET_60_MS),
            over_33: over(1000.0 / 30.0),
            over_50: over(50.0),
            over_100: over(100.0),
            stutters: stutters(times),
            hitches_50: from(50.0),
            hitches_100: from(100.0),
            freezes: from(STALL_MS),
        })
    }

    /// The share of frames over the time of one at 60 FPS, in percent.
    pub fn over_budget_pct(&self) -> f64 {
        if self.frames == 0 { 0.0 } else { self.over_16 as f64 * 100.0 / self.frames as f64 }
    }

    /// `count` of these frames as so many a minute of them; `None` under
    /// [`PER_MINUTE_LEAST_S`] seconds.
    pub fn per_minute(&self, count: u64) -> Option<f64> {
        (self.seconds >= PER_MINUTE_LEAST_S).then(|| count as f64 * 60.0 / self.seconds)
    }
}

/// The lowest rate of a whole second: the stretch is cut into pieces of a
/// second or more, each of whole frames; the last, cut short, does not count.
fn slowest_second(times: &[f32]) -> Option<f64> {
    let (mut least, mut n, mut ms) = (None::<f64>, 0u32, 0.0f64);
    for &t in times {
        (n, ms) = (n + 1, ms + f64::from(t));
        if ms >= 1000.0 {
            let rate = f64::from(n) * 1000.0 / ms;
            least = Some(least.map_or(rate, |l| l.min(rate)));
            (n, ms) = (0, 0.0);
        }
    }
    least
}

/// A frame is a stutter when it took half again as long as the frames before
/// it usually took (the median of the last 64) and 8 ms more than that: at a
/// high rate a short wobble is not seen, at a low one every frame is long.
pub fn is_stutter(ms: f32, usual: f32) -> bool {
    ms > 1.5 * usual && ms - usual > 8.0
}

/// How many of `times` are stutters ([`is_stutter`]). The median is taken
/// anew every 16 frames.
pub fn stutters(times: &[f32]) -> u64 {
    const BEFORE: usize = 64;
    const EVERY: usize = 16;
    let mut sorted = Vec::with_capacity(BEFORE);
    let (mut count, mut usual) = (0, 0.0);
    for (i, &ms) in times.iter().enumerate() {
        if i < EVERY {
            continue;
        }
        if i.is_multiple_of(EVERY) {
            sorted.clear();
            sorted.extend_from_slice(&times[i.saturating_sub(BEFORE)..i]);
            sorted.sort_unstable_by(f32::total_cmp);
            usual = sorted[sorted.len() / 2];
        }
        count += u64::from(is_stutter(ms, usual));
    }
    count
}

/// The rate and the mean time of the last second of `times`.
pub fn last_rate(times: &[f32]) -> Option<(f32, f32)> {
    let (mut n, mut sum) = (0u32, 0.0f32);
    for &ms in times.iter().rev() {
        if sum >= 1000.0 {
            break;
        }
        (n, sum) = (n + 1, sum + ms);
    }
    (n > 0 && sum > 0.0).then(|| (n as f32 * 1000.0 / sum, sum / n as f32))
}

// ---- What holds the rate back ----------------------------------------------

/// What probably holds the frame rate back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Limit {
    Card,
    /// One thread of the processor.
    Thread,
    /// The frame rate limit or V-Sync.
    Capped,
    /// The figures do not say.
    Unclear,
}

/// An estimate of what holds the rate back, and whether the figures are clear
/// about it. It goes by counts (work queued on the card, the busiest thread's
/// time), not by the card's own clock: the monitor says "probably".
pub fn limit(busy_pct: Option<f64>, thread_pct: Option<f32>, fps: f64, cap: Option<f64>) -> (Limit, bool) {
    let Some(busy) = busy_pct else { return (Limit::Unclear, false) };
    if cap.is_some_and(|c| c > 0.0 && fps >= 0.97 * c) && busy < 92.0 {
        return (Limit::Capped, true);
    }
    let thread = thread_pct.unwrap_or(0.0);
    match (busy, thread) {
        (b, _) if b >= 95.0 => (Limit::Card, true),
        (b, t) if t >= 90.0 && b < 80.0 => (Limit::Thread, true),
        (b, t) if b >= 88.0 && t < 90.0 => (Limit::Card, false),
        (b, t) if t >= 75.0 && b < 88.0 => (Limit::Thread, false),
        _ => (Limit::Unclear, false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a present costs the thread that makes it, with nobody asking and
    /// with the monitor on, a minute's frame times kept (`--ignored`, alone).
    #[test]
    #[ignore = "a measurement"]
    fn cost_of_a_frame() {
        const FRAMES: u32 = 1_000_000;
        for (name, on) in [("hidden", false), ("shown", true)] {
            want(MONITOR, on);
            let t = Instant::now();
            for _ in 0..FRAMES {
                frame(std::hint::black_box(16_667), 3000);
            }
            println!("{name}: {:.1} ns a frame", t.elapsed().as_nanos() as f64 / f64::from(FRAMES));
        }
        want(MONITOR, false);
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 0.05
    }

    /// The launcher's own examples (`frametimes.rs`) give the same figures here.
    #[test]
    fn should_agree_with_the_launchers_statistics() {
        let s = Stats::of(&[10.0, 10.0, 10.0, 110.0]).unwrap();
        assert!(near(s.avg_fps, 28.57) && s.longest_ms == 110.0 && (s.over_50, s.over_100) == (1, 1));
        assert_eq!((s.low1_fps, s.low01_fps, s.min_fps), (None, None, None));
        let mut times = vec![10.0f32; 990];
        times.extend([20.0; 9]);
        times.push(100.0);
        let s = Stats::of(&times).unwrap();
        assert!(near(s.low1_fps.unwrap(), 35.71) && near(s.low01_fps.unwrap(), 10.0));
        assert_eq!((s.p95_ms, s.p99_ms), (10.0, 10.0));
    }

    #[test]
    fn should_count_the_frames_over_a_time_cumulatively() {
        let s = Stats::of(&[16.6, 16.666, 20.0, 33.333, 34.0, 60.0, 120.0]).unwrap();
        assert_eq!((s.over_16, s.over_33, s.over_50, s.over_100), (5, 3, 2, 1));
        assert!(near(s.over_budget_pct(), 71.43));
    }

    #[test]
    fn should_take_the_minimum_from_the_slowest_whole_second() {
        // Two seconds at 100 FPS, one at 20, half a second at 2 that is not a whole one.
        let mut times = vec![10.0f32; 200];
        times.extend([50.0; 20]);
        times.push(500.0);
        assert!(near(slowest_second(&times).unwrap(), 20.0));
        assert_eq!(slowest_second(&[10.0; 50]), None);
    }

    #[test]
    fn should_call_a_stutter_only_what_stands_out() {
        let mut times = vec![33.3f32; 100];
        assert_eq!(stutters(&times), 0, "a slow steady game has none");
        times.extend([60.0, 33.3, 33.3, 120.0]);
        assert_eq!(stutters(&times), 2);
        let mut fast = vec![4.0f32; 100];
        fast.push(9.0);
        assert_eq!(stutters(&fast), 0, "5 ms more at 250 FPS");
        assert_eq!(stutters(&[500.0, 10.0]), 0, "nothing to compare the first frames with");
    }

    #[test]
    fn should_have_no_figure_of_nothing() {
        assert_eq!(Stats::of(&[]), None);
        assert_eq!(Stats::of(&[0.0]), None);
        assert_eq!(last_rate(&[]), None);
    }

    #[test]
    fn should_rate_the_last_second_alone() {
        let mut times = vec![100.0f32];
        times.extend([10.0; 40]);
        times.extend([5.0; 120]);
        let (rate, ms) = last_rate(&times).unwrap();
        assert_eq!((format!("{rate:.0}"), format!("{ms:.1}")), ("160".into(), "6.2".into()));
        assert_eq!(last_rate(&[20.0, 30.0]).unwrap().0.round(), 40.0);
    }

    fn empty(gap: bool) -> Window {
        Window { minute: VecDeque::new(), play: VecDeque::new(), minute_ms: 0.0, gap, filter: Play::NEW, held_whole: false, record: None }
    }

    fn recording() -> Recording {
        Recording { times: Vec::new(), ms: 0.0, presents: (Instant::now(), 0), dropped: 0, left_out: 0, left_out_ms: 0.0, stalls: 0 }
    }

    /// A world's frame: draws enough not to be a menu.
    const WORLD: u64 = 3000;

    #[test]
    fn should_keep_a_minute_and_record_from_the_next_whole_frame() {
        let mut w = empty(true);
        w.push(5000.0, WORLD);
        assert!(w.minute.is_empty(), "an interval begun before anybody asked");
        for _ in 0..7000 {
            w.push(10.0, WORLD);
        }
        assert_eq!((w.minute.len(), w.play.len()), (6000, 6000));
        w.record = Some(recording());
        w.gap = true;
        w.push(9.0, WORLD);
        w.push(10.0, WORLD);
        assert_eq!(w.record.as_ref().unwrap().times, [10.0]);
    }

    #[test]
    fn should_bound_the_window_at_any_rate() {
        let mut w = empty(false);
        for _ in 0..WINDOW_MOST + 50 {
            w.push(0.1, WORLD);
        }
        assert_eq!((w.minute.len(), w.play.len()), (WINDOW_MOST, WINDOW_MOST));
    }

    /// A load (a long frame), a loading screen (few draws) and the two
    /// seconds after them are not play; every frame stays in the minute.
    #[test]
    fn should_leave_loads_menus_and_their_warm_up_out_of_play() {
        let mut w = empty(false);
        let feed = |w: &mut Window, ms: f32, draws: u64, n: usize| (0..n).for_each(|_| w.push(ms, draws));
        feed(&mut w, 10.0, WORLD, 300);
        // A loading screen, then a 3 s stall, then hitches while it warms up.
        feed(&mut w, 16.0, 3, 200);
        feed(&mut w, 3000.0, 0, 1);
        feed(&mut w, 40.0, WORLD, 40);
        feed(&mut w, 10.0, WORLD, 300);
        let play: Vec<f32> = w.minute.iter().zip(&w.play).filter(|p| *p.1).map(|p| *p.0).collect();
        assert_eq!(w.minute.len(), 841);
        // Both stretches of play less the 2 s after the stall: the 40 hitches
        // (1600 ms) and the first 39 frames of 10 ms after them.
        assert_eq!(play.len(), 300 + 261, "{}", play.len());
        assert!(play.iter().all(|&ms| ms == 10.0));
        let s = Stats::of(&play).unwrap();
        assert_eq!((s.hitches_50, s.low1_fps.map(|v| v.round())), (0, Some(100.0)));
    }

    /// A frame decided at once, as play or not.
    fn now(p: &mut Play, ms: f32, draws: u64) -> bool {
        let d = p.take(ms, draws);
        assert_eq!(d.held, None, "nothing was held before a frame of {ms} ms");
        d.now.unwrap_or_else(|| panic!("a frame of {ms} ms was held"))
    }

    #[test]
    fn should_not_take_few_draws_for_a_menu_before_the_world_was_drawn() {
        let mut p = Play::NEW;
        assert!(now(&mut p, 16.0, 0), "a title that never says its draws is all play");
        assert!(now(&mut p, 16.0, 5));
        assert!(now(&mut p, 16.0, WORLD) && !now(&mut p, 16.0, 5), "after the world, few draws are a menu");
        // The warm-up after it, by the frames' own time: 2000 ms, then play.
        let kept: Vec<bool> = (0..130).map(|_| now(&mut p, 16.0, WORLD)).collect();
        assert_eq!(kept.iter().position(|&k| k), Some(124), "{kept:?}");
        let kept: Vec<bool> = (0..6).map(|_| now(&mut p, STALL_MS - 1.0, WORLD)).collect();
        assert_eq!(kept, [true; 6], "499 ms is no stall: play, and no warm-up");
    }

    /// A freeze of 1.2 s between frames of the world is play: in P99, the
    /// lows and both hitch rates, and no warm-up after it.
    #[test]
    fn should_count_a_freeze_in_play_and_open_no_warm_up() {
        let mut p = Play::NEW;
        assert!(now(&mut p, 16.0, WORLD));
        // Held until the frame after it says what it is.
        assert_eq!(p.take(1200.0, WORLD), Decided { held: None, now: None });
        assert_eq!(p.take(16.0, WORLD), Decided { held: Some((1200.0, true)), now: Some(true) }, "no warm-up");
        // A freeze's own draws do not matter, its neighbours' do.
        assert_eq!(p.take(1200.0, 3), Decided { held: None, now: None });
        assert_eq!(p.take(16.0, WORLD), Decided { held: Some((1200.0, true)), now: Some(true) });
        // Two long frames in a row between frames of the world: both freezes.
        assert_eq!(p.take(700.0, WORLD).now, None);
        assert_eq!(p.take(900.0, WORLD), Decided { held: Some((700.0, true)), now: None });
        assert_eq!(p.take(16.0, WORLD), Decided { held: Some((900.0, true)), now: Some(true) });
        // Through the window: every frame stays, all of play, recorded.
        let mut w = empty(false);
        w.record = Some(recording());
        (0..1000).for_each(|_| w.push(16.0, WORLD));
        w.push(1200.0, WORLD);
        assert_eq!(w.minute.len(), 1000, "held for the frame after it");
        (0..1000).for_each(|_| w.push(16.0, WORLD));
        assert_eq!((w.minute.len(), w.play.iter().filter(|&&p| p).count()), (2001, 2001));
        let r = w.record.as_ref().unwrap();
        assert_eq!((r.times.len(), r.left_out, r.stalls), (2001, 0, 0));
        let s = Stats::of(&r.times).unwrap();
        assert_eq!((s.freezes, s.hitches_50, s.hitches_100, s.stutters > 0), (1, 1, 1, true));
        assert_eq!(s.longest_ms, 1200.0);
        assert!(s.low1_fps.unwrap() < 30.0, "the freeze is among the slowest 1%: {:?}", s.low1_fps);
    }

    /// A long frame beside a frame of few draws (a loading screen, a menu) is
    /// a load: left out, and the 2 s after it with it.
    #[test]
    fn should_leave_a_long_frame_beside_a_loading_screen_out_and_warm_up_after() {
        // Before the world is drawn, few draws are play: the warm-up here is
        // the long frame's own.
        let mut p = Play::NEW;
        assert!(now(&mut p, 16.0, 5));
        assert!(!now(&mut p, 1200.0, 5), "after a frame of 5 draws: a load, decided at once");
        let kept: Vec<bool> = (0..130).map(|_| now(&mut p, 16.0, 5)).collect();
        assert_eq!(kept.iter().position(|&k| k), Some(124), "2000 ms left out after it: {kept:?}");
        // After a frame of the world, before one of 5 draws: a load too.
        let mut p = Play::NEW;
        assert!(now(&mut p, 16.0, WORLD));
        assert_eq!(p.take(1200.0, WORLD).now, None);
        assert_eq!(p.take(16.0, 5), Decided { held: Some((1200.0, false)), now: Some(false) });
        let kept: Vec<bool> = (0..130).map(|_| now(&mut p, 16.0, WORLD)).collect();
        assert_eq!(kept.iter().position(|&k| k), Some(124), "{kept:?}");
        // The first frame after a start has nothing before it: a load.
        let mut p = Play::NEW;
        assert!(!now(&mut p, 1200.0, WORLD));
    }

    /// A frame held when a recording starts began before it: not recorded.
    #[test]
    fn should_not_record_a_frame_held_from_before_the_start() {
        let mut w = empty(false);
        w.push(16.0, WORLD);
        w.push(1200.0, WORLD);
        w.start(recording());
        w.push(16.0, WORLD);
        w.push(16.0, WORLD);
        assert_eq!(w.record.as_ref().unwrap().times, [16.0]);
        assert_eq!(w.minute.iter().copied().collect::<Vec<_>>(), [16.0, 16.0], "nor kept in the minute");
    }

    #[test]
    fn should_record_only_play_and_count_the_rest() {
        let mut w = empty(false);
        w.record = Some(recording());
        w.push(10.0, WORLD);
        // A load: a long frame, then a loading screen's frame.
        w.push(800.0, WORLD);
        w.push(10.0, 5);
        for _ in 0..250 {
            w.push(10.0, WORLD);
        }
        // The load, the loading screen's frame and 199 frames of the warm-up
        // after it are counted apart.
        let r = w.record.as_ref().unwrap();
        assert_eq!((r.times.len(), r.left_out, r.stalls), (52, 201, 1));
        assert!((r.ms - 520.0).abs() < 1e-6 && (r.left_out_ms - 2800.0).abs() < 1e-6, "{} {}", r.ms, r.left_out_ms);
        // A menu's frames are left out too, but are no load of 500 ms.
        w.push(16.0, 5);
        assert_eq!(w.record.as_ref().map(|r| (r.left_out, r.stalls)), Some((202, 1)));
    }

    #[test]
    fn should_count_hitches_from_50_and_100_ms_and_give_them_a_minute() {
        let mut times = vec![16.0f32; 1000];
        times.extend([50.0, 70.0, 100.0, 130.0, 49.99]);
        let s = Stats::of(&times).unwrap();
        assert_eq!((s.hitches_50, s.hitches_100), (4, 2));
        assert_eq!((s.over_50, s.over_100), (3, 1), "the old counts stay strictly over");
        assert!((s.per_minute(s.hitches_50).unwrap() - 4.0 * 60.0 / s.seconds).abs() < 1e-9);
        assert_eq!(Stats::of(&[16.0; 100]).unwrap().per_minute(1), None, "1.6 s is too little");
    }

    #[test]
    fn should_count_presents_a_second() {
        let start = Instant::now();
        assert_eq!(rate((start, 100), (start + std::time::Duration::from_secs(5), 400)), 60.0);
        assert_eq!(rate((start, 100), (start, 400)), 0.0);
    }

    fn counted(at: Instant, ms: u64, frames: u64, presents: u64) -> Count {
        Count { at: at + Duration::from_millis(ms), frames, presents }
    }

    #[test]
    fn should_part_the_titles_frames_from_the_generated_over_one_stretch() {
        let t = Instant::now();
        let g = Generation::between(counted(t, 0, 1000, 5000), counted(t, 1000, 1041, 5122), true).unwrap();
        assert!(near(g.real_fps, 41.0) && near(g.shown_fps.unwrap(), 122.0) && near(g.generated_fps.unwrap(), 81.0));
        assert_eq!(format!("{:.1}", g.multiplier.unwrap()), "3.0");
        // Frame generation that shows nothing more is 1x, not the multiplier asked for.
        let g = Generation::between(counted(t, 0, 0, 0), counted(t, 500, 30, 30), true).unwrap();
        assert_eq!((g.generated_fps, g.multiplier), (Some(0.0), Some(1.0)));
    }

    #[test]
    fn should_give_no_generated_figure_where_the_runtime_does_not_count() {
        let t = Instant::now();
        let g = Generation::between(counted(t, 0, 0, 0), counted(t, 1000, 60, 60), false).unwrap();
        assert!(near(g.real_fps, 60.0));
        assert_eq!((g.shown_fps, g.generated_fps, g.multiplier), (None, None, None));
        assert_eq!(Generation::between(counted(t, 0, 0, 0), counted(t, 150, 9, 18), true), None, "too short");
        let g = Generation::between(counted(t, 0, 7, 7), counted(t, 1000, 7, 70), true).unwrap();
        assert_eq!(g.multiplier, None, "no frame of the title's to divide by");
        let g = Generation::between(counted(t, 0, 0, 0), counted(t, 1000, 61, 60), true).unwrap();
        assert_eq!((g.generated_fps, g.multiplier), (Some(0.0), Some(1.0)), "a present missed at an end");
    }

    #[test]
    fn should_keep_counts_of_about_a_second_and_drop_a_stale_stretch() {
        let t = Instant::now();
        let mut counts = VecDeque::new();
        for ms in (0..=2000).step_by(250) {
            keep(&mut counts, counted(t, ms, ms, ms));
        }
        assert_eq!(counts.front().unwrap().at, t + Duration::from_millis(1000), "the newest a second old");
        assert_eq!(counts.len(), 5);
        keep(&mut counts, counted(t, 2050, 0, 0));
        assert_eq!(counts.len(), 5, "two askers at once keep one count");
        keep(&mut counts, counted(t, 9000, 0, 0));
        assert_eq!(counts.len(), 1, "a count of seconds before is not one stretch with now");
    }

    #[test]
    fn should_say_what_holds_the_rate_back_only_as_far_as_the_figures_go() {
        assert_eq!(limit(None, Some(99.0), 30.0, None), (Limit::Unclear, false));
        assert_eq!(limit(Some(97.0), Some(99.0), 30.0, None), (Limit::Card, true));
        assert_eq!(limit(Some(60.0), Some(96.0), 30.0, None), (Limit::Thread, true));
        assert_eq!(limit(Some(82.0), Some(80.0), 30.0, None), (Limit::Thread, false));
        assert_eq!(limit(Some(90.0), Some(40.0), 30.0, None), (Limit::Card, false));
        assert_eq!(limit(Some(60.0), Some(40.0), 60.0, Some(60.0)), (Limit::Capped, true));
        assert_eq!(limit(Some(50.0), Some(40.0), 30.0, Some(60.0)), (Limit::Unclear, false));
    }
}
