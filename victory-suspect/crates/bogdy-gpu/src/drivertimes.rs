//! `SUSPECT_DRIVER_TIMES` (on; `0` turns it off): the driver's own times of
//! each frame, from Reflex's latency reports (`NvAPI_D3D_GetLatency`).
//!
//! Why: the frame line's "card busy" share counts the time the card had work
//! of ours queued (fences), not the time it was working, so it cannot say
//! whether a frame waits on the card or on the processor. The driver times
//! every frame Reflex marks (`crate::reflex`: the title's simulation, the
//! submission, the present) and the card's own work on it: how long the card
//! was really rendering the frame (`gpuActiveRenderTimeUs`, idle gaps left
//! out) and how far apart two frames ended on the card (`gpuFrameTimeUs`).
//! Their ratio is the card's real load.
//!
//! What it costs: once a second, on the thread that writes the frame line,
//! one NVAPI call that copies the last 64 frames' reports (15 KiB, into a
//! buffer kept for the run). Nothing per frame. It reads; it changes nothing
//! the driver, the card or a pipeline does, so it is in the warm manifest's
//! runtime-only list.
//!
//! What it needs: Reflex's markers, so the low latency mode on, or DLSS frame
//! generation (Streamline gives the markers then). With neither, or a driver
//! that refuses, there are no figures (`None`), never zeros. Above 64 frames
//! a second the figures are of the last 64 frames of each second: a sample.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use windows::core::Interface;

/// `NvAPI_D3D_GetLatency`'s number for `nvapi_QueryInterface`.
const GET_LATENCY: u32 = 0x1A58_7F9C;

/// One frame of `NV_LATENCY_RESULT_PARAMS` (NVAPI's header): times in
/// microseconds of the driver's clock, 0 where the stage was not marked.
#[repr(C)]
#[derive(Clone, Copy)]
struct FrameReport {
    frame: u64,
    input_sample: u64,
    simulation_start: u64,
    simulation_end: u64,
    submit_start: u64,
    submit_end: u64,
    present_start: u64,
    present_end: u64,
    driver_start: u64,
    driver_end: u64,
    os_queue_start: u64,
    os_queue_end: u64,
    gpu_start: u64,
    gpu_end: u64,
    gpu_active_us: u32,
    gpu_frame_us: u32,
    reserved: [u8; 120],
}

/// `NV_LATENCY_RESULT_PARAMS_V1`: the last 64 frames, a ring.
#[repr(C)]
struct LatencyResult {
    version: u32,
    frames: [FrameReport; 64],
    reserved: [u8; 32],
}

const _: () = assert!(size_of::<FrameReport>() == 240 && size_of::<LatencyResult>() == 15_400);

/// One stage's middle and 95th percentile, microseconds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Spread {
    pub p50_us: u64,
    pub p95_us: u64,
}

impl Spread {
    fn of(values: &mut [u64]) -> Option<Spread> {
        if values.is_empty() {
            return None;
        }
        values.sort_unstable();
        let last = values.len() - 1;
        let at = |q: f64| values[((last as f64) * q).round() as usize];
        Some(Spread { p50_us: at(0.50), p95_us: at(0.95) })
    }

    pub fn p50_ms(self) -> f64 {
        self.p50_us as f64 / 1e3
    }

    pub fn p95_ms(self) -> f64 {
        self.p95_us as f64 / 1e3
    }
}

/// What the driver says of the frames of a stretch.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DriverTimes {
    /// Frames the figures are of.
    pub frames: usize,
    /// The card actually rendering a frame, idle gaps left out.
    pub card: Spread,
    /// Between the ends of two frames on the card.
    pub card_interval: Spread,
    /// The card's real load: its rendering time over the time between
    /// frames, summed over the stretch, 0 to 1.
    pub card_load: f64,
    /// The title's simulation (its update thread's game tick, which also
    /// waits for its render thread).
    pub simulation: Option<Spread>,
    /// The submission: from the submit thread's start of a frame to its
    /// present (the title's submit thread and the layer's translation).
    pub submit: Option<Spread>,
    /// The present call.
    pub present: Option<Spread>,
    /// The driver's own work on the frame.
    pub driver: Option<Spread>,
    /// The frame waiting in the system's queue for the card.
    pub os_queue: Option<Spread>,
    /// From the simulation's start to the card's end of the frame.
    pub latency: Option<Spread>,
}

/// What a stretch's figures say limits the frame rate. A reading, not a
/// measurement of its own: the card's real load decides it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Limit {
    /// The card is rendering almost all the time (90 % or more).
    Card,
    /// The card waits for frames (under 75 %): the processor's side (the
    /// title's threads, ours, or a wait between them) sets the pace.
    Processor,
    /// In between.
    Both,
}

impl DriverTimes {
    pub fn limit(&self) -> Limit {
        if self.card_load >= 0.90 {
            Limit::Card
        } else if self.card_load < 0.75 {
            Limit::Processor
        } else {
            Limit::Both
        }
    }
}

/// The figures of the frames of `reports` above `after` (frames already
/// counted), and the highest frame among them; `None` where none is whole.
fn summarize(reports: &[FrameReport], after: u64) -> Option<(DriverTimes, u64)> {
    let mut card = Vec::with_capacity(reports.len());
    let mut interval = Vec::with_capacity(reports.len());
    let (mut simulation, mut submit, mut present, mut driver, mut os_queue, mut latency) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let (mut busy, mut between) = (0u64, 0u64);
    let mut highest = after;
    let span = |start: u64, end: u64, into: &mut Vec<u64>| {
        if start != 0 && end >= start {
            into.push(end - start);
        }
    };
    for r in reports {
        // A frame the card has not finished yet has no end: next time.
        if r.frame <= after || r.gpu_end == 0 || r.gpu_end < r.gpu_start {
            continue;
        }
        highest = highest.max(r.frame);
        let active = if r.gpu_active_us != 0 { u64::from(r.gpu_active_us) } else { r.gpu_end - r.gpu_start };
        card.push(active);
        if r.gpu_frame_us != 0 {
            interval.push(u64::from(r.gpu_frame_us));
            busy += active.min(u64::from(r.gpu_frame_us));
            between += u64::from(r.gpu_frame_us);
        }
        span(r.simulation_start, r.simulation_end, &mut simulation);
        span(r.submit_start, r.submit_end, &mut submit);
        span(r.present_start, r.present_end, &mut present);
        span(r.driver_start, r.driver_end, &mut driver);
        span(r.os_queue_start, r.os_queue_end, &mut os_queue);
        span(r.simulation_start, r.gpu_end, &mut latency);
    }
    // Without the card's times nothing can be said of the limit.
    let card_spread = Spread::of(&mut card)?;
    let interval_spread = Spread::of(&mut interval)?;
    Some((
        DriverTimes {
            frames: card.len(),
            card: card_spread,
            card_interval: interval_spread,
            card_load: if between > 0 { busy as f64 / between as f64 } else { 0.0 },
            simulation: Spread::of(&mut simulation),
            submit: Spread::of(&mut submit),
            present: Spread::of(&mut present),
            driver: Spread::of(&mut driver),
            os_queue: Spread::of(&mut os_queue),
            latency: Spread::of(&mut latency),
        },
        highest,
    ))
}

/// The switch, read once.
pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let off = bogdy_core::switches::var("SUSPECT_DRIVER_TIMES")
            .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"));
        if off {
            tracing::info!("driver times: off (SUSPECT_DRIVER_TIMES=0)");
        }
        !off
    })
}

type GetLatency = unsafe extern "C" fn(*mut c_void, *mut LatencyResult) -> i32;

/// NVAPI's `NvAPI_D3D_GetLatency`, or why there is none.
fn function() -> Result<GetLatency, String> {
    static FUNCTION: OnceLock<Result<usize, String>> = OnceLock::new();
    FUNCTION
        .get_or_init(|| {
            if !bogdy_shader::emit::host_nvidia() {
                return Err("not an NVIDIA card".into());
            }
            let query = crate::reflex::interface()?;
            // SAFETY: NVAPI's export (`crate::reflex::Query`).
            let f = unsafe { query(GET_LATENCY) };
            if f.is_null() { Err("NVAPI has no NvAPI_D3D_GetLatency".into()) } else { Ok(f as usize) }
        })
        .clone()
        // SAFETY: NVAPI's function of that number, with its header's signature.
        .map(|f| unsafe { std::mem::transmute::<usize, GetLatency>(f) })
}

struct State {
    /// The reports' buffer, kept for the run (15 KiB).
    buffer: Box<LatencyResult>,
    /// The highest frame counted so far.
    counted: u64,
    /// The last second's figures, and when they were taken.
    last: Option<(DriverTimes, Instant)>,
    /// The frames since the log's last line, for its figures.
    pending: Vec<FrameReport>,
    logged: Instant,
}

fn state() -> std::sync::MutexGuard<'static, State> {
    static STATE: OnceLock<Mutex<State>> = OnceLock::new();
    STATE
        .get_or_init(|| {
            // SAFETY: plain integers and arrays, valid when all zero.
            let buffer = unsafe { Box::<LatencyResult>::new_zeroed().assume_init() };
            Mutex::new(State { buffer, counted: 0, last: None, pending: Vec::new(), logged: Instant::now() })
        })
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// Calls the driver refused in a row; past a few it is no longer asked.
static REFUSED: AtomicU32 = AtomicU32::new(0);
const REFUSED_MOST: u32 = 5;
/// The log's line said once why there are no figures.
static SAID_NONE: AtomicBool = AtomicBool::new(false);
/// The log's line every this long.
const LOG_EVERY: Duration = Duration::from_secs(5);
/// Figures older than this are not shown.
const FRESH: Duration = Duration::from_secs(3);

/// Once a second, from the thread that writes the frame line: the reports
/// since the last call.
pub(crate) fn second() {
    if !enabled() || REFUSED.load(Relaxed) >= REFUSED_MOST {
        return;
    }
    if !crate::reflex::markers_given() {
        if !SAID_NONE.swap(true, Relaxed) {
            tracing::info!(
                "driver times: none while Reflex gives the driver no markers (low latency mode off and no DLSS frame generation)"
            );
        }
        return;
    }
    let get = match function() {
        Ok(get) => get,
        Err(why) => {
            if !SAID_NONE.swap(true, Relaxed) {
                tracing::info!("driver times: not available: {why}");
            }
            REFUSED.store(REFUSED_MOST, Relaxed);
            return;
        }
    };
    let Some(host) = crate::host::host() else { return };
    let mut s = state();
    s.buffer.version = crate::reflex::version::<LatencyResult>();
    // SAFETY: the host device (it lives as long as the process) and a
    // structure of the version it names.
    let status = unsafe { get(host.device.as_raw(), &raw mut *s.buffer) };
    if status != 0 {
        let refused = REFUSED.fetch_add(1, Relaxed) + 1;
        tracing::warn!(
            status,
            refused,
            through_streamline = crate::reflex::through_streamline(),
            "driver times: NvAPI_D3D_GetLatency refused{}",
            if refused >= REFUSED_MOST { "; no longer asked this run" } else { "" }
        );
        return;
    }
    REFUSED.store(0, Relaxed);
    let after = s.counted;
    let fresh: Vec<FrameReport> =
        s.buffer.frames.iter().copied().filter(|r| r.frame > after && r.gpu_end != 0 && r.gpu_end >= r.gpu_start).collect();
    if let Some((times, highest)) = summarize(&fresh, after) {
        s.counted = highest;
        s.last = Some((times, Instant::now()));
        s.pending.extend_from_slice(&fresh);
    }
    if s.logged.elapsed() >= LOG_EVERY {
        s.logged = Instant::now();
        let pending = std::mem::take(&mut s.pending);
        drop(s);
        line(&pending);
    }
}

/// The log's line: the stretch's figures by stage, middle and 95th
/// percentile in milliseconds.
fn line(reports: &[FrameReport]) {
    let Some((t, _)) = summarize(reports, 0) else {
        tracing::info!("driver times: no whole frame reported in the last {} s", LOG_EVERY.as_secs());
        return;
    };
    let f = |s: Option<Spread>| s.map_or_else(|| "-".to_owned(), |s| format!("{:.1}/{:.1}", s.p50_ms(), s.p95_ms()));
    tracing::info!(
        "driver times (Reflex reports, ms middle/95th over {} frames): card rendering {} between frames on the card {} \
         card_load_pct={:.0} limit={:?}; simulation {} submission {} present {} driver {} system queue {}; \
         simulation start to card end {}{}",
        t.frames,
        f(Some(t.card)),
        f(Some(t.card_interval)),
        t.card_load * 100.0,
        t.limit(),
        f(t.simulation),
        f(t.submit),
        f(t.present),
        f(t.driver),
        f(t.os_queue),
        f(t.latency),
        if crate::reflex::through_streamline() { " (through Streamline)" } else { "" },
    );
}

/// The last second's figures, for the monitor; `None` when there are none or
/// they are more than a few seconds old.
pub fn last() -> Option<DriverTimes> {
    if !enabled() {
        return None;
    }
    let s = state();
    s.last.filter(|(_, at)| at.elapsed() <= FRESH).map(|(t, _)| t)
}

/// Why [`last`] has nothing, for the monitor; `None` when it has figures.
pub fn why_none() -> Option<&'static str> {
    if !enabled() {
        Some("monitor.driver_times_off")
    } else if REFUSED.load(Relaxed) >= REFUSED_MOST {
        Some("monitor.driver_times_refused")
    } else if !crate::reflex::markers_given() {
        Some("monitor.driver_times_need_reflex")
    } else if last().is_none() {
        Some("monitor.driver_times_waiting")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(frame: u64, start: u64, active: u32, interval: u32) -> FrameReport {
        // SAFETY: plain integers and arrays, valid when all zero.
        let mut r: FrameReport = unsafe { std::mem::zeroed() };
        r.frame = frame;
        r.simulation_start = start;
        r.simulation_end = start + 4_000;
        r.submit_start = start + 4_000;
        r.submit_end = start + 9_000;
        r.present_start = start + 9_000;
        r.present_end = start + 9_500;
        r.gpu_start = start + 10_000;
        r.gpu_end = start + 10_000 + u64::from(active) + 1_000;
        r.gpu_active_us = active;
        r.gpu_frame_us = interval;
        r
    }

    #[test]
    fn the_layout_is_nvapis() {
        assert_eq!(size_of::<LatencyResult>(), 15_400);
        assert_eq!(std::mem::offset_of!(LatencyResult, frames), 8);
        assert_eq!(std::mem::offset_of!(FrameReport, gpu_active_us), 112);
        assert_eq!(std::mem::offset_of!(FrameReport, gpu_frame_us), 116);
        assert_eq!(crate::reflex::version::<LatencyResult>(), 15_400 | 1 << 16);
    }

    #[test]
    fn a_card_rendering_most_of_the_time_is_the_limit() {
        let reports: Vec<_> = (1..=10).map(|i| report(i, i * 20_000, 19_000, 20_000)).collect();
        let (t, highest) = summarize(&reports, 0).unwrap();
        assert_eq!((t.frames, highest), (10, 10));
        assert!((t.card_load - 0.95).abs() < 1e-9);
        assert_eq!(t.limit(), Limit::Card);
        assert_eq!(t.simulation.unwrap().p50_us, 4_000);
        assert_eq!(t.submit.unwrap().p50_us, 5_000);
    }

    #[test]
    fn a_card_waiting_for_frames_points_at_the_processor() {
        let reports: Vec<_> = (1..=10).map(|i| report(i, i * 33_000, 12_000, 33_000)).collect();
        let (t, _) = summarize(&reports, 0).unwrap();
        assert_eq!(t.limit(), Limit::Processor);
        assert_eq!(t.card.p50_us, 12_000);
        assert_eq!(t.card_interval.p50_us, 33_000);
    }

    #[test]
    fn frames_counted_or_unfinished_are_left_out() {
        let mut reports: Vec<_> = (1..=6).map(|i| report(i, i * 20_000, 10_000, 20_000)).collect();
        reports[5].gpu_end = 0;
        let (t, highest) = summarize(&reports, 2).unwrap();
        assert_eq!((t.frames, highest), (3, 5));
        assert!(summarize(&reports, 5).is_none());
    }

    #[test]
    fn no_card_times_means_no_figures_not_zeros() {
        // SAFETY: as above.
        let empty: [FrameReport; 4] = unsafe { std::mem::zeroed() };
        assert!(summarize(&empty, 0).is_none());
    }
}
