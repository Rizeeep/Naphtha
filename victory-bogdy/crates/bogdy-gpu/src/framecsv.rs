//! VIctory Bogdy V2.7: measuring the frame, opt-in and off by default
//! (with neither switch set, nothing here runs past one cached boolean).
//!
//! - `BOGDY_FRAME_CSV=<path>` (or `1`: `<log>.frames.csv` beside the log,
//!   `%TEMP%\bogdy-frames-<pid>.csv` without `BOGDY_LOG_FILE`): one row per
//!   present of the title that the layer shows, with the time between
//!   presents and the layer's frame counters (`crate::host::HITCH_*`) of that
//!   frame, which the `hitch:` line only says for frames of 65 ms or more.
//!   `scripts\FRAME_STATS.ps1` reads it (FPS, 1 % and 0.1 % lows, percentiles).
//! - `BOGDY_FRAME_BREAKDOWN=1`: the means per frame of the same counters at
//!   the end of the periodic frame line (`N fps, ... ms/frame ...`), over the
//!   same frames as its FPS, as `key=value` fields after the existing ones.
//!
//! Either one also splits the present with frame generation under AMD's swap
//! chain (`dlssfg_ms`) into its wait for AMD's presents (`fg_wait`), AMD's
//! `Present` call (`fg_call`) and the rest, and counts graphics pipelines made
//! again from their blob on a drawing thread (`pso_blob`), which
//! `pso_wait_ms` leaves out when the wait was within a frame's budget.
//!
//! The presenting thread only fills a row in memory; about once a second
//! the rows go to a thread of ours that formats and writes them. Nothing is
//! written to disk on the thread that presents. Rows of the last second
//! before the process ends can be missing.

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::mpsc;
use std::time::Instant;

/// The layer's frame counters, as `crate::host::HITCH_*` numbers them: the
/// names in the CSV's header (with `_ms`) and in the frame line.
pub(crate) const COUNTER_NAMES: [&str; COUNTERS] = [
    "present",
    "dlssfg",
    "prep",
    "pre_prep",
    "gpu_wait",
    "thin_wait",
    "reflex",
    "frame_wait",
    "heapfeed",
    "pso_wait",
    "fg_wait",
    "fg_call",
    "pso_blob",
];
pub(crate) const COUNTERS: usize = 13;
const DLSSFG: usize = 1;
const FG_WAIT: usize = 10;
const FG_CALL: usize = 11;

/// Draws a frame from which the world counts as entered (as `crate::heaps`
/// counts it for the closing line).
const WORLD_DRAWS: f64 = 3000.0;
/// Rows handed to the writer at once at the most, else once a second.
const BATCH: usize = 512;

fn switch_on(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "1" | "on" | "true" | "yes"
    )
}

fn switch_off(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "" | "0" | "off" | "false" | "no"
    )
}

/// Where `BOGDY_FRAME_CSV` (`value`) asks the rows to go; `log` is
/// `BOGDY_LOG_FILE`.
fn csv_target(value: Option<&str>, log: Option<&std::ffi::OsStr>, pid: u32) -> Option<PathBuf> {
    let value = value?;
    if switch_off(value) {
        return None;
    }
    if !switch_on(value) {
        return Some(PathBuf::from(value.trim()));
    }
    Some(match log.filter(|l| !l.is_empty()) {
        Some(log) => PathBuf::from(log).with_extension("frames.csv"),
        None => std::env::temp_dir().join(format!("bogdy-frames-{pid}.csv")),
    })
}

/// `BOGDY_FRAME_CSV`'s file, if rows are asked for.
fn csv_path() -> Option<&'static PathBuf> {
    static PATH: OnceLock<Option<PathBuf>> = OnceLock::new();
    PATH.get_or_init(|| {
        let value = std::env::var("BOGDY_FRAME_CSV").ok();
        let log = std::env::var_os("BOGDY_LOG_FILE");
        csv_target(value.as_deref(), log.as_deref(), std::process::id())
    })
    .as_ref()
}

/// `BOGDY_FRAME_BREAKDOWN=1`: the window means in the frame line.
fn breakdown_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("BOGDY_FRAME_BREAKDOWN").is_ok_and(|v| switch_on(&v)))
}

/// Whether the frame is measured at all (`BOGDY_FRAME_CSV` or
/// `BOGDY_FRAME_BREAKDOWN`): the layer's frame counters are kept then even
/// with `BOGDY_HITCH_MS=0`, and the extra timings are taken.
#[inline]
pub(crate) fn measuring() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = csv_path().is_some() || breakdown_on();
        if on {
            tracing::info!(
                csv = ?csv_path(),
                breakdown = breakdown_on(),
                "frame measuring: on (BOGDY_FRAME_CSV / BOGDY_FRAME_BREAKDOWN; log and file only, nothing else changes)"
            );
        }
        on
    })
}

/// One present of the title, as the layer saw it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Row {
    /// Since the first row, from the monotonic clock.
    pub t_us: u64,
    /// The time since the present before (0 for the first one).
    pub dt_us: u32,
    /// Shown through frame generation's path (pictures generated around it).
    pub fg: bool,
    pub in_world: bool,
    /// Of this frame, in microseconds, by [`COUNTER_NAMES`].
    pub counters_us: [u64; COUNTERS],
    /// Copies title to host and back, in microseconds.
    pub copies_us: u64,
    pub copyback_us: u64,
    pub draws: u64,
    /// CPU the presenting thread and the whole process used since the present before.
    pub thread_cpu_us: u64,
    pub proc_cpu_us: u64,
    pub io_read_bytes: u64,
}

/// The CSV's first line.
pub(crate) fn header() -> String {
    let mut line = String::from("frame,t_us,frame_ms,fg,in_world");
    for name in COUNTER_NAMES {
        let _ = write!(line, ",{name}_ms");
    }
    line.push_str(",copies_ms,copyback_ms,draws,thread_cpu_ms,proc_cpu_ms,io_read_mb\n");
    line
}

fn ms(out: &mut String, us: u64) {
    let _ = write!(out, ",{}.{:03}", us / 1000, us % 1000);
}

/// Row `frame` as a line of the CSV (milliseconds to the microsecond).
pub(crate) fn write_row(out: &mut String, frame: u64, row: &Row) {
    let _ = write!(out, "{frame},{}", row.t_us);
    ms(out, u64::from(row.dt_us));
    let _ = write!(out, ",{},{}", u8::from(row.fg), u8::from(row.in_world));
    for us in row.counters_us {
        ms(out, us);
    }
    ms(out, row.copies_us);
    ms(out, row.copyback_us);
    let _ = write!(out, ",{}", row.draws);
    ms(out, row.thread_cpu_us);
    ms(out, row.proc_cpu_us);
    let _ = writeln!(out, ",{:.3}", row.io_read_bytes as f64 / 1e6);
}

/// The writer thread's end of the rows, started at the first batch.
fn writer() -> Option<&'static mpsc::Sender<Vec<Row>>> {
    static SEND: OnceLock<Option<mpsc::Sender<Vec<Row>>>> = OnceLock::new();
    SEND.get_or_init(|| {
        let path = csv_path()?.clone();
        let (send, receive) = mpsc::channel::<Vec<Row>>();
        let spawned = std::thread::Builder::new()
            .name("bogdy-frame-csv".into())
            .spawn(move || write_rows(&path, &receive));
        match spawned {
            Ok(_) => Some(send),
            Err(e) => {
                tracing::warn!(error = %e, "frame csv: the writer thread could not start; no rows are written");
                None
            }
        }
    })
    .as_ref()
}

/// The writer thread: the header, then each batch as it comes, flushed.
fn write_rows(path: &std::path::Path, receive: &mpsc::Receiver<Vec<Row>>) {
    let file = match std::fs::File::create(path) {
        Ok(file) => file,
        Err(e) => {
            tracing::warn!(path = %path.display(), error = %e, "frame csv: the file could not be made; no rows are written");
            return;
        }
    };
    tracing::info!(path = %path.display(), "frame csv: one row per present of the title (BOGDY_FRAME_CSV)");
    let mut out = std::io::BufWriter::with_capacity(1 << 16, file);
    let mut text = header();
    let mut frame = 0u64;
    loop {
        if out
            .write_all(text.as_bytes())
            .and_then(|()| out.flush())
            .is_err()
        {
            tracing::warn!(path = %path.display(), "frame csv: a write failed; no more rows are written");
            return;
        }
        text.clear();
        let Ok(rows) = receive.recv() else { return };
        for row in &rows {
            write_row(&mut text, frame, row);
            frame += 1;
        }
    }
}

/// Sums over the frames of one frame line ([`Window::line`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Window {
    frames: u64,
    counters_us: [u64; COUNTERS],
    thread_cpu_us: u64,
    proc_cpu_us: u64,
}

impl Window {
    pub(crate) fn add(&mut self, row: &Row) {
        self.frames += 1;
        for (sum, us) in self.counters_us.iter_mut().zip(row.counters_us) {
            *sum += us;
        }
        self.thread_cpu_us += row.thread_cpu_us;
        self.proc_cpu_us += row.proc_cpu_us;
    }

    /// The means per frame as fields to append to the frame line, and the
    /// sums taken back to zero; empty with no frames.
    pub(crate) fn line(&mut self) -> String {
        let window = std::mem::take(self);
        if window.frames == 0 {
            return String::new();
        }
        let per_frame = |us: u64| us as f64 / 1e3 / window.frames as f64;
        let mut text = String::from("; layer ms/frame (BOGDY_FRAME_BREAKDOWN):");
        for (name, us) in COUNTER_NAMES.iter().zip(window.counters_us) {
            let _ = write!(text, " {name}={:.2}", per_frame(us));
        }
        // The rest of the present with frame generation: neither the wait
        // nor AMD's call (the parts nest inside `dlssfg`).
        let rest = window.counters_us[DLSSFG]
            .saturating_sub(window.counters_us[FG_WAIT] + window.counters_us[FG_CALL]);
        let _ = write!(
            text,
            " fg_rest={:.2} thread_cpu={:.2} proc_cpu={:.2} frames={}",
            per_frame(rest),
            per_frame(window.thread_cpu_us),
            per_frame(window.proc_cpu_us),
            window.frames
        );
        text
    }
}

/// The first row's time and whether the world was entered, for the run
/// (a swap chain made again starts a new `Meter`, not a new file).
static START: OnceLock<Instant> = OnceLock::new();
static IN_WORLD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// `row` with its time since `start` and the world flag.
fn stamped(start: Instant, now: Instant, in_world: bool, mut row: Row) -> Row {
    row.t_us = now.saturating_duration_since(start).as_micros() as u64;
    row.in_world = in_world;
    row
}

/// Whether a second of `draws` per frame enters the world (or it was already).
fn world_after(was: bool, draws: f64) -> bool {
    was || draws >= WORLD_DRAWS
}

/// What the presenting thread keeps for the measuring (in `Meter`).
#[derive(Default)]
pub(crate) struct Measure {
    rows: Vec<Row>,
    window: Window,
    /// The writer is gone: rows are not kept any more.
    lost: bool,
}

impl Measure {
    /// A present: `row` without its time and world flag, which are filled here.
    pub(crate) fn frame(&mut self, now: Instant, row: Row) {
        let start = *START.get_or_init(|| now);
        let row = stamped(
            start,
            now,
            IN_WORLD.load(std::sync::atomic::Ordering::Relaxed),
            row,
        );
        if breakdown_on() {
            self.window.add(&row);
        }
        if csv_path().is_some() && !self.lost {
            self.rows.push(row);
            if self.rows.len() >= BATCH {
                self.send();
            }
        }
    }

    /// Once a second, with the second's draws per frame: the rows go to the
    /// writer; the frame line's fields (empty without `BOGDY_FRAME_BREAKDOWN`).
    pub(crate) fn second(&mut self, draws: f64) -> String {
        use std::sync::atomic::Ordering::Relaxed;
        if world_after(IN_WORLD.load(Relaxed), draws) {
            IN_WORLD.store(true, Relaxed);
        }
        if !self.rows.is_empty() {
            self.send();
        }
        self.window.line()
    }

    fn send(&mut self) {
        let rows = std::mem::replace(&mut self.rows, Vec::with_capacity(128));
        if writer().is_none_or(|send| send.send(rows).is_err()) {
            self.lost = true;
            self.rows = Vec::new();
        }
    }
}

/// Where the segment marks of `BOGDY_FRAME_CSV`'s file go: `<csv stem>.marks.csv` beside it.
fn marks_path(csv: &std::path::Path) -> PathBuf {
    csv.with_extension("marks.csv")
}

/// V2.8 (the input script's `mark`, idea of vodka-rdna 14f0cd4): a line `t_us,label` in the marks file beside
/// the CSV, on the rows' clock (`t_us` since the first row), so a run splits into segments (walk, drive...)
/// without touching the CSV that `FRAME_STATS.ps1` and `Comparar-V28.ps1` read. Logged either way; nothing is
/// written without `BOGDY_FRAME_CSV`. Called from the input thread, a few times per run.
pub fn mark(label: &str) {
    let start = *START.get_or_init(Instant::now);
    let t_us = start.elapsed().as_micros() as u64;
    tracing::info!(t_us, label, "frame csv: mark");
    let Some(csv) = csv_path() else { return };
    let path = marks_path(csv);
    let new = !path.exists();
    let written = std::fs::OpenOptions::new().create(true).append(true).open(&path).and_then(|mut f| {
        if new {
            f.write_all(b"t_us,label\n")?;
        }
        writeln!(f, "{t_us},{label}")
    });
    if let Err(e) = written {
        tracing::warn!(path = %path.display(), error = %e, "frame csv: the mark was not written");
    }
}

/// For the extra hitch line while measuring, the parts the `hitch:` line does
/// not say, in ms: the wait for AMD's presents, AMD's `Present` call, the rest
/// of the present with frame generation, and pipelines made from their blob.
pub(crate) fn hitch_parts(counters_us: &[u64; COUNTERS]) -> [f64; 4] {
    let rest = counters_us[DLSSFG].saturating_sub(counters_us[FG_WAIT] + counters_us[FG_CALL]);
    [
        counters_us[FG_WAIT],
        counters_us[FG_CALL],
        rest,
        counters_us[COUNTERS - 1],
    ]
    .map(|us| us as f64 / 1e3)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(dt_us: u32, counters: [u64; COUNTERS]) -> Row {
        Row {
            dt_us,
            counters_us: counters,
            ..Row::default()
        }
    }

    #[test]
    fn the_header_names_every_counter_once_and_matches_a_row() {
        let header = header();
        assert!(header.starts_with("frame,t_us,frame_ms,fg,in_world,present_ms,dlssfg_ms,"));
        assert!(header.contains(",pso_wait_ms,fg_wait_ms,fg_call_ms,pso_blob_ms,copies_ms,"));
        assert!(header.ends_with(",proc_cpu_ms,io_read_mb\n"));
        let mut line = String::new();
        write_row(&mut line, 0, &Row::default());
        assert_eq!(header.split(',').count(), line.split(',').count());
    }

    #[test]
    fn a_row_is_written_in_milliseconds_to_the_microsecond() {
        let mut counters = [0; COUNTERS];
        counters[0] = 412;
        counters[DLSSFG] = 7_501;
        counters[COUNTERS - 1] = 1_000_000;
        let r = Row {
            t_us: 1_234_567,
            dt_us: 33_334,
            fg: true,
            in_world: true,
            counters_us: counters,
            copies_us: 100,
            copyback_us: 5,
            draws: 5921,
            thread_cpu_us: 10_250,
            proc_cpu_us: 95_000,
            io_read_bytes: 2_500_000,
        };
        let mut line = String::new();
        write_row(&mut line, 7, &r);
        assert_eq!(
            line,
            "7,1234567,33.334,1,1,0.412,7.501,0.000,0.000,0.000,0.000,0.000,0.000,0.000,0.000,0.000,0.000,\
             1000.000,0.100,0.005,5921,10.250,95.000,2.500\n"
        );
    }

    #[test]
    fn the_window_line_gives_means_per_frame_and_starts_again() {
        let mut window = Window::default();
        let mut a = [0; COUNTERS];
        a[DLSSFG] = 10_000;
        a[FG_WAIT] = 6_000;
        a[FG_CALL] = 2_000;
        a[2] = 7_000;
        let mut b = a;
        b[DLSSFG] = 2_000;
        b[FG_WAIT] = 0;
        b[FG_CALL] = 1_000;
        b[2] = 5_000;
        window.add(&Row {
            thread_cpu_us: 9_000,
            proc_cpu_us: 90_000,
            ..row(33_000, a)
        });
        window.add(&Row {
            thread_cpu_us: 11_000,
            proc_cpu_us: 110_000,
            ..row(33_000, b)
        });
        let line = window.line();
        assert!(
            line.starts_with(
                "; layer ms/frame (BOGDY_FRAME_BREAKDOWN): present=0.00 dlssfg=6.00 prep=6.00 "
            ),
            "{line}"
        );
        assert!(
            line.contains(" fg_wait=3.00 fg_call=1.50 pso_blob=0.00 fg_rest=1.50 "),
            "{line}"
        );
        assert!(
            line.ends_with(" thread_cpu=10.00 proc_cpu=100.00 frames=2"),
            "{line}"
        );
        assert_eq!(window, Window::default());
        assert_eq!(window.line(), "");
    }

    #[test]
    fn the_rest_of_the_frame_generation_present_never_goes_below_zero() {
        let mut c = [0; COUNTERS];
        c[DLSSFG] = 1_000;
        c[FG_WAIT] = 900;
        c[FG_CALL] = 300;
        c[COUNTERS - 1] = 2_500;
        assert_eq!(hitch_parts(&c), [0.9, 0.3, 0.0, 2.5]);
    }

    #[test]
    fn the_csv_switch_takes_a_path_or_a_place_beside_the_log() {
        let log = std::ffi::OsStr::new(r"C:\logs\bogdy.log");
        assert_eq!(csv_target(None, Some(log), 1), None);
        for off in ["", "0", "off", " false "] {
            assert_eq!(csv_target(Some(off), Some(log), 1), None, "{off:?}");
        }
        assert_eq!(
            csv_target(Some("1"), Some(log), 1),
            Some(PathBuf::from(r"C:\logs\bogdy.frames.csv"))
        );
        assert_eq!(
            csv_target(Some("on"), None, 42),
            Some(std::env::temp_dir().join("bogdy-frames-42.csv"))
        );
        assert_eq!(
            csv_target(Some(r" D:\runs\a.csv "), Some(log), 1),
            Some(PathBuf::from(r"D:\runs\a.csv"))
        );
    }

    #[test]
    fn rows_get_their_time_since_the_first_and_the_world_flag() {
        let t0 = Instant::now();
        let later = t0 + std::time::Duration::from_micros(33_334);
        let r = stamped(t0, later, true, row(33_334, [0; COUNTERS]));
        assert_eq!((r.t_us, r.in_world, r.dt_us), (33_334, true, 33_334));
        // A clock read before the first row's never goes below zero.
        assert_eq!(stamped(later, t0, false, Row::default()).t_us, 0);
    }

    #[test]
    fn marks_go_beside_the_csv() {
        assert_eq!(
            marks_path(std::path::Path::new(r"C:\logs\run.frames.csv")),
            PathBuf::from(r"C:\logs\run.frames.marks.csv")
        );
    }

    #[test]
    fn the_world_is_entered_once_and_a_menu_does_not_leave_it() {
        assert!(!world_after(false, 2999.0));
        assert!(world_after(false, WORLD_DRAWS));
        assert!(world_after(true, 10.0));
    }

    #[test]
    fn the_counter_names_follow_the_host_slots() {
        assert_eq!(COUNTER_NAMES[crate::host::HITCH_PRESENT], "present");
        assert_eq!(COUNTER_NAMES[crate::host::HITCH_DLSSFG], "dlssfg");
        assert_eq!(COUNTER_NAMES[crate::host::HITCH_PSO_WAIT], "pso_wait");
        assert_eq!(COUNTER_NAMES[crate::host::HITCH_FG_WAIT], "fg_wait");
        assert_eq!(COUNTER_NAMES[crate::host::HITCH_FG_CALL], "fg_call");
        assert_eq!(COUNTER_NAMES[crate::host::HITCH_PSO_BLOB], "pso_blob");
        assert_eq!(crate::host::HITCH_PSO_BLOB + 1, COUNTERS);
    }
}
