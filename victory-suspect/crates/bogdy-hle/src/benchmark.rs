//! The 60-second benchmark of the F10 menu: counts down, records the title's
//! frame times with the same counters the F9 monitor reads
//! (`bogdy_gpu::metrics`), and writes the result beside the settings
//! (`benchmarks\`), as a text to read and a JSON to compare. Nothing is sent
//! anywhere and nothing of the player's is written: no name, path or account.
//!
//! The countdown and the menu are not in the figures: recording starts at the
//! first whole frame after the countdown. Nothing is drawn while it records.
//! Its 60 seconds are of play, as the F9 monitor's statistics: a loading
//! screen or menu (under 20 draws), a load (a frame of 500 ms or more beside
//! one) and the two seconds after them are left out and counted apart. A
//! freeze in play (a frame of 500 ms or more between two frames of the world)
//! is counted as any frame, and said apart too (`bogdy_gpu::metrics::Play`).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use bogdy_core::i18n::{format as say, text as tr};
use bogdy_gpu::metrics::{self, Stats};
use bogdy_gpu::overlay::{self, scene::{Align, Scene, Weight, area}, theme};

/// How long it records, in milliseconds of the title's own frames of play.
const RECORD_MS: f64 = 60_000.0;
const COUNTDOWN: u32 = 5;
/// With no new frame of play for this long (a load, a loading screen, the
/// game's own pause of its presents) the run is given up: its figures would
/// not be of one scene.
const STUCK: Duration = Duration::from_secs(8);
/// The results kept; the oldest go past them.
const KEPT: usize = 60;
const FORMAT: u32 = 1;

// ---- The run ----------------------------------------------------------------

const IDLE: u8 = 0;
const RUNNING: u8 = 1;
const CANCELLED: u8 = 2;
static STATE: AtomicU8 = AtomicU8::new(IDLE);

/// What the last run came to, for the menu: a file's stem or what went wrong.
static LAST: Mutex<Option<Result<String, &'static str>>> = Mutex::new(None);

pub(crate) fn running() -> bool {
    STATE.load(Ordering::Acquire) != IDLE
}

/// Ends the run without a result.
pub(crate) fn cancel() {
    let _ = STATE.compare_exchange(RUNNING, CANCELLED, Ordering::AcqRel, Ordering::Acquire);
}

/// The last run's outcome, once.
pub(crate) fn take_last() -> Option<Result<String, &'static str>> {
    LAST.lock().unwrap_or_else(|e| e.into_inner()).take()
}

pub(crate) fn folder(settings: &Path) -> PathBuf {
    settings.with_file_name("benchmarks")
}

/// Starts a run named `scene`, written into `folder`. `conditions` are the
/// menu's share of what the result says of the run.
pub(crate) fn start(folder: PathBuf, scene: String, conditions: Vec<(String, Value)>) -> bool {
    if STATE.compare_exchange(IDLE, RUNNING, Ordering::AcqRel, Ordering::Acquire).is_err() {
        return false;
    }
    let spawned = std::thread::Builder::new().name("suspect-benchmark".into()).spawn(move || {
        let end = run(&folder, &scene, conditions);
        metrics::cancel_recording();
        metrics::want(metrics::BENCHMARK, false);
        bogdy_gpu::sensors::want(metrics::BENCHMARK, false);
        STATE.store(IDLE, Ordering::Release);
        match &end {
            Ok((stem, stats)) => {
                tracing::info!(avg = stats.avg_fps, p99_ms = stats.p99_ms, frames = stats.frames, "benchmark: written as {stem}");
                card(tr("bench.done"), &summary_line(stats), theme::GREEN);
            }
            Err(why) => {
                tracing::info!("benchmark: no result ({why})");
                card(tr("bench.none"), tr(why), theme::AMBER);
            }
        }
        *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some(end.map(|e| e.0));
        std::thread::sleep(Duration::from_secs(5));
        // (Not a menu opened meanwhile, nor another run's countdown.)
        if !running() && !crate::settings::menu_open() {
            overlay::hide();
        }
    });
    if spawned.is_err() {
        STATE.store(IDLE, Ordering::Release);
    }
    spawned.is_ok()
}

fn summary_line(s: &Stats) -> String {
    say("bench.summary", &[&one(s.avg_fps), &s.low1_fps.map_or_else(|| "-".into(), one), &one(s.p99_ms)])
}

fn one(v: f64) -> String {
    format!("{v:.1}")
}

/// A small card in the middle; not while the menu is open.
fn card(title: &str, line: &str, colour: theme::Rgb) {
    if crate::settings::menu_open() {
        return;
    }
    overlay::show_scene(card_scene(title, line, colour));
}

fn card_scene(title: &str, line: &str, colour: theme::Rgb) -> Scene {
    let mut s = Scene::new(560.0, 116.0);
    s.rect(area(0.0, 0.0, 560.0, 116.0), 0.0, theme::GROUND);
    s.rect(area(0.0, 0.0, 4.0, 116.0), 0.0, colour);
    s.text(280.0, 42.0, title, 24.0, Weight::Semibold, theme::WHITE, Align::Center);
    s.text(280.0, 80.0, line, 16.0, Weight::Regular, theme::TEXT, Align::Center);
    s.border(area(0.0, 0.0, 560.0, 116.0), 0.0, 1.0, theme::LINE);
    s
}

/// Waits `ms`; an error when the run was cancelled meanwhile.
fn wait(ms: u64) -> Result<(), &'static str> {
    let until = Instant::now() + Duration::from_millis(ms);
    loop {
        if STATE.load(Ordering::Acquire) == CANCELLED {
            return Err("bench.cancelled");
        }
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(());
        }
        std::thread::sleep(left.min(Duration::from_millis(50)));
    }
}

/// The figures sampled twice a second beside the frame times.
#[derive(Debug, Default)]
struct Samples {
    vram_peak: Option<u64>,
    budget_least: Option<u64>,
    ram_peak: u64,
    prepare: Mean,
    wait: Mean,
    card: Mean,
    busy: Mean,
    cpu: Mean,
    thread: Mean,
    power: Mean,
    clock: Mean,
    heat: Option<u32>,
}

#[derive(Debug, Default, Clone, Copy)]
struct Mean {
    sum: f64,
    n: u32,
}

impl Mean {
    fn add(&mut self, v: impl Into<f64>) {
        (self.sum, self.n) = (self.sum + v.into(), self.n + 1);
    }

    fn get(self) -> Value {
        if self.n == 0 { Value::None } else { Value::Number(self.sum / f64::from(self.n)) }
    }
}

impl Samples {
    fn take(&mut self) {
        let now = metrics::now();
        if let Some((used, budget)) = now.vram {
            self.vram_peak = Some(self.vram_peak.unwrap_or(0).max(used));
            self.budget_least = Some(self.budget_least.unwrap_or(u64::MAX).min(budget));
        }
        self.ram_peak = self.ram_peak.max(now.ram);
        if let Some(s) = now.second {
            self.prepare.add(s.prepare_ms);
            self.wait.add(s.wait_ms);
            self.card.add(s.card_ms());
            self.busy.add(s.busy_pct);
        }
        if let Some((own, _, thread)) = now.cpu {
            self.cpu.add(own);
            if let Some(thread) = thread {
                self.thread.add(thread);
            }
        }
        if let Some(r) = now.sensors {
            if let Some(w) = r.power_w {
                self.power.add(w);
            }
            if let Some(mhz) = r.core_mhz {
                self.clock.add(mhz);
            }
            self.heat = self.heat.max(r.temperature_c);
        }
    }
}

fn run(folder: &Path, scene: &str, conditions: Vec<(String, Value)>) -> Result<(String, Stats), &'static str> {
    metrics::want(metrics::BENCHMARK, true);
    bogdy_gpu::sensors::want(metrics::BENCHMARK, true);
    // (The hardware is asked before the countdown: the first time loads the driver's library.)
    let pc = bogdy_gpu::hardware::now();
    let key = crate::settings::menu_key_name();
    for left in (1..=COUNTDOWN).rev() {
        card(&say("bench.countdown", &[&left]), &say("bench.cancel_with", &[&key]), theme::GREEN);
        wait(1000)?;
    }
    card(tr("bench.recording"), &say("bench.cancel_with", &[&key]), theme::GREEN);
    wait(1200)?;
    overlay::hide();
    // The card's last frame and what hiding it costs are not recorded.
    wait(400)?;

    metrics::start_recording();
    let mut samples = Samples::default();
    let (mut before, mut moved) = (0.0, Instant::now());
    loop {
        wait(500)?;
        let ms = metrics::recorded_ms().unwrap_or(0.0);
        if ms >= RECORD_MS {
            break;
        }
        if ms > before {
            (before, moved) = (ms, Instant::now());
        } else if moved.elapsed() > STUCK {
            return Err("bench.stuck");
        }
        samples.take();
    }
    let recorded = metrics::take_recording().ok_or("bench.stuck")?;
    let stats = Stats::of(&recorded.times).ok_or("bench.stuck")?;
    let sizes = bogdy_gpu::dlss::dispatch_sizes();
    let at = now_local();
    let left_out = (recorded.left_out, recorded.left_out_seconds, recorded.stalls);
    let run = Run { at: &at, scene, pc: &pc, sizes, stats: &stats, samples: &samples, presented: recorded.presented_fps, left_out };
    let result = result(&run, conditions);
    let stem = write(folder, &at, &result, &recorded.times).map_err(|e| {
        tracing::warn!(%e, "benchmark: the result is not written");
        "bench.not_written"
    })?;
    Ok((stem, stats))
}

// ---- A result ----------------------------------------------------------------

/// One value of a result.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value {
    Number(f64),
    Text(String),
    Bool(bool),
    /// No reliable figure: never a zero.
    None,
}

impl Value {
    fn json(&self) -> String {
        match self {
            Value::Number(v) if v.is_finite() => {
                let t = format!("{v:.3}");
                t.trim_end_matches('0').trim_end_matches('.').to_owned()
            }
            Value::Number(_) | Value::None => "null".into(),
            Value::Bool(b) => b.to_string(),
            Value::Text(t) => quoted(t),
        }
    }

    /// As the menu and the text file say it.
    pub(crate) fn shown(&self) -> String {
        match self {
            Value::Text(t) => t.clone(),
            Value::Bool(b) => tr(if *b { "menu.choice.on" } else { "menu.choice.off" }).to_owned(),
            Value::None => tr("perf.no_data").to_owned(),
            Value::Number(_) => self.json(),
        }
    }

    fn number(&self) -> Option<f64> {
        match self {
            Value::Number(v) => Some(*v),
            _ => None,
        }
    }
}

impl From<Option<f64>> for Value {
    fn from(v: Option<f64>) -> Value {
        v.map_or(Value::None, Value::Number)
    }
}

impl From<&str> for Value {
    fn from(t: &str) -> Value {
        if t.is_empty() { Value::None } else { Value::Text(t.to_owned()) }
    }
}

fn quoted(t: &str) -> String {
    let mut out = String::from('"');
    for c in t.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A run's values by key, in the order they are written.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Bench {
    /// The file's name without its ending.
    pub(crate) stem: String,
    pub(crate) values: Vec<(String, Value)>,
}

impl Bench {
    pub(crate) fn get(&self, key: &str) -> &Value {
        self.values.iter().find(|v| v.0 == key).map_or(&Value::None, |v| &v.1)
    }
}

struct Run<'a> {
    at: &'a str,
    scene: &'a str,
    pc: &'a bogdy_gpu::hardware::Hardware,
    sizes: Option<[u32; 4]>,
    stats: &'a Stats,
    samples: &'a Samples,
    presented: Option<f64>,
    /// Frames not of play, their seconds, and of them those of 500 ms or more
    /// (loads; the freezes in play are in `stats`).
    left_out: (u64, f64, u64),
}

fn mb(bytes: Option<u64>) -> Value {
    Value::from(bytes.filter(|&b| b > 0).map(|b| (b >> 20) as f64))
}

fn result(r: &Run, conditions: Vec<(String, Value)>) -> Bench {
    use bogdy_gpu::branding;
    let (pc, s, m) = (r.pc, r.stats, r.samples);
    let size = |w: u32, h: u32| Value::Text(format!("{w}x{h}"));
    let mut values: Vec<(String, Value)> = Vec::new();
    let mut put = |key: &str, value: Value| values.push((key.to_owned(), value));
    put("format", Value::Number(f64::from(FORMAT)));
    put("engine", branding::LABEL.into());
    put("version", branding::VERSION.into());
    put("commit", branding::commit().map_or(Value::None, Value::from));
    put("date", r.at.into());
    put("scene", r.scene.into());
    put("gpu", pc.gpu.as_str().into());
    put("vram_mb", mb(Some(pc.vram)));
    put("driver", pc.driver.as_deref().unwrap_or_default().into());
    put("gpu_power_limit_w", Value::from(pc.power_limit_w.map(f64::from)));
    put("resizable_bar", pc.resizable_bar.map_or(Value::None, Value::Bool));
    put("cpu", pc.cpu.trim().into());
    put("cpu_threads", Value::Number(f64::from(pc.threads)));
    put("ram_mb", mb(Some(pc.ram)));
    put("laptop", Value::Bool(pc.laptop));
    put("on_battery", Value::Bool(pc.on_battery));
    put("internal_resolution", r.sizes.map_or(Value::None, |z| size(z[0], z[1])));
    put("output_resolution", r.sizes.map(|z| (z[2], z[3])).or(pc.screen.map(|z| (z.0, z.1))).map_or(Value::None, |z| size(z.0, z.1)));
    put("screen_hz", Value::from(pc.screen.map(|z| f64::from(z.2))));
    put("generated_per_frame", Value::Number(f64::from(bogdy_gpu::dlssfg::generated_each())));
    values.extend(conditions);
    let mut put = |key: &str, value: Value| values.push((key.to_owned(), value));
    put("seconds", Value::Number(s.seconds));
    put("frames", Value::Number(s.frames as f64));
    put("avg_fps", Value::Number(s.avg_fps));
    put("min_fps", s.min_fps.into());
    put("low_1pct_fps", s.low1_fps.into());
    put("low_01pct_fps", s.low01_fps.into());
    put("mean_ms", Value::Number(s.mean_ms));
    put("median_ms", Value::Number(s.median_ms));
    put("p95_ms", Value::Number(s.p95_ms));
    put("p99_ms", Value::Number(s.p99_ms));
    put("longest_ms", Value::Number(s.longest_ms));
    put("frames_over_16_67_ms", Value::Number(s.over_16 as f64));
    put("frames_over_33_3_ms", Value::Number(s.over_33 as f64));
    put("frames_over_50_ms", Value::Number(s.over_50 as f64));
    put("frames_over_100_ms", Value::Number(s.over_100 as f64));
    put("over_60fps_budget_pct", Value::Number(s.over_budget_pct()));
    put("stutters", Value::Number(s.stutters as f64));
    put("hitches_50ms_per_min", s.per_minute(s.hitches_50).into());
    put("hitches_100ms_per_min", s.per_minute(s.hitches_100).into());
    put("frames_left_out", Value::Number(r.left_out.0 as f64));
    put("seconds_left_out", Value::Number(r.left_out.1));
    put("freezes_500ms", Value::Number(s.freezes as f64));
    put("stalls_500ms", Value::Number(r.left_out.2 as f64));
    put("presented_fps", r.presented.into());
    put("vram_peak_mb", mb(m.vram_peak));
    put("vram_budget_least_mb", mb(m.budget_least));
    put("ram_peak_mb", mb(Some(m.ram_peak)));
    put("cpu_prepare_ms", m.prepare.get());
    put("cpu_wait_for_gpu_ms", m.wait.get());
    put("gpu_busy_estimate_ms", m.card.get());
    put("gpu_busy_estimate_pct", m.busy.get());
    put("cpu_game_pct", m.cpu.get());
    put("cpu_busiest_thread_pct", m.thread.get());
    put("gpu_power_mean_w", m.power.get());
    put("gpu_clock_mean_mhz", m.clock.get());
    put("gpu_temperature_max_c", Value::from(m.heat.map(f64::from)));
    // Nothing here measures it from the input to the screen.
    put("latency_ms", Value::None);
    Bench { stem: String::new(), values }
}

/// `2026-12-17 18:04:09`.
fn now_local() -> String {
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    // SAFETY: a plain query into our structure.
    let t = unsafe {
        let mut t = std::mem::zeroed();
        GetLocalTime(&mut t);
        t
    };
    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

// ---- Files ---------------------------------------------------------------------

fn write(folder: &Path, at: &str, bench: &Bench, times: &[f32]) -> std::io::Result<String> {
    std::fs::create_dir_all(folder)?;
    let stem = at.replace([':', '-'], "").replace(' ', "-");
    let put = |ending: &str, text: &str| {
        let new = folder.join(format!("{stem}.{ending}.new"));
        std::fs::write(&new, text)?;
        std::fs::rename(&new, folder.join(format!("{stem}.{ending}")))
    };
    put("json", &json(bench, times))?;
    put("txt", &readable(bench))?;
    let mut all = stems(folder);
    while all.len() > KEPT {
        let old = all.remove(0);
        for ending in ["json", "txt"] {
            let _ = std::fs::remove_file(folder.join(format!("{old}.{ending}")));
        }
    }
    Ok(stem)
}

fn json(bench: &Bench, times: &[f32]) -> String {
    let mut out = String::from("{\n");
    for (key, value) in &bench.values {
        out.push_str(&format!("  {}: {},\n", quoted(key), value.json()));
    }
    let times: Vec<String> = times.iter().map(|t| format!("{t:.2}")).collect();
    out.push_str(&format!("  \"frame_times_ms\": [{}]\n}}\n", times.join(",")));
    out
}

/// The names of the results in `folder`, the oldest first (they are dates).
fn stems(folder: &Path) -> Vec<String> {
    let Ok(files) = std::fs::read_dir(folder) else { return Vec::new() };
    let mut out: Vec<String> = files
        .flatten()
        .filter_map(|f| f.file_name().to_str()?.strip_suffix(".json").map(str::to_owned))
        .filter(|stem| stem.len() == 15 && stem.chars().all(|c| c.is_ascii_digit() || c == '-'))
        .collect();
    out.sort();
    out
}

/// The results of `folder`, the newest first.
pub(crate) fn results(folder: &Path) -> Vec<Bench> {
    stems(folder)
        .into_iter()
        .rev()
        .filter_map(|stem| {
            let text = std::fs::read_to_string(folder.join(format!("{stem}.json"))).ok()?;
            let mut bench = read(&text)?;
            bench.stem = stem;
            Some(bench)
        })
        .collect()
}

/// A result's values from its own file (one value a line, as [`json`] writes
/// them); `None` for a format this engine does not know.
fn read(text: &str) -> Option<Bench> {
    let mut values = Vec::new();
    for line in text.lines() {
        let Some((key, rest)) = line.trim().strip_prefix('"').and_then(|l| l.split_once("\": ")) else { continue };
        if key == "frame_times_ms" {
            continue;
        }
        let raw = rest.trim().trim_end_matches(',');
        let value = match raw {
            "null" => Value::None,
            "true" => Value::Bool(true),
            "false" => Value::Bool(false),
            _ => match raw.strip_prefix('"').and_then(|t| t.strip_suffix('"')) {
                Some(t) => Value::Text(unquoted(t)),
                None => Value::Number(raw.parse().ok()?),
            },
        };
        values.push((key.to_owned(), value));
    }
    let bench = Bench { stem: String::new(), values };
    (bench.get("format").number() == Some(f64::from(FORMAT))).then_some(bench)
}

fn unquoted(t: &str) -> String {
    let mut out = String::with_capacity(t.len());
    let mut chars = t.chars();
    while let Some(c) = chars.next() {
        out.extend(if c == '\\' { chars.next() } else { Some(c) });
    }
    out
}

/// The text to read: every value by its name, then the formulas.
fn readable(bench: &Bench) -> String {
    let mut out = format!("VIctory Suspect {}  -  {}\r\n\r\n", bogdy_gpu::branding::LABEL, tr("bench.title"));
    for (key, value) in bench.values.iter().filter(|v| v.0 != "format") {
        out.push_str(&format!("{:<34} {}\r\n", name(key), value.shown()));
    }
    out.push_str("\r\n");
    out.push_str(&tr("bench.formulas").replace('\n', "\r\n"));
    out.push_str("\r\n");
    out
}

/// A value's name in the player's language; its key where it has none (a
/// setting's own row gives its label).
pub(crate) fn name(key: &str) -> String {
    if let Some(row) = key.strip_prefix("setting.") {
        return bogdy_core::i18n::lookup(&format!("setting.{row}.label")).unwrap_or(row).to_owned();
    }
    bogdy_core::i18n::lookup(&format!("bench.value.{key}")).unwrap_or(key).to_owned()
}

// ---- Two results side by side -------------------------------------------------

/// What is compared, and whether more of it is better.
const COMPARED: [(&str, bool); 13] = [
    ("avg_fps", true),
    ("min_fps", true),
    ("low_1pct_fps", true),
    ("low_01pct_fps", true),
    ("p95_ms", false),
    ("p99_ms", false),
    ("over_60fps_budget_pct", false),
    ("frames_over_50_ms", false),
    ("hitches_100ms_per_min", false),
    ("freezes_500ms", false),
    ("vram_peak_mb", false),
    ("ram_peak_mb", false),
    ("gpu_power_mean_w", false),
];

/// What makes two runs the same test. The settings are added to them.
const CONDITIONS: [&str; 17] = [
    "version", "commit", "scene", "gpu", "driver", "cpu", "ram_mb", "gpu_power_limit_w", "resizable_bar", "on_battery",
    "internal_resolution", "output_resolution", "screen_hz", "generated_per_frame", "profile", "fps_limit", "vsync",
];

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Compared {
    pub(crate) key: &'static str,
    pub(crate) a: Value,
    pub(crate) b: Value,
    /// B against A in percent, and whether it is better; `None` without both.
    pub(crate) change: Option<(f64, bool)>,
}

/// The figures of `a` and `b`, and the conditions that are not the same in
/// both: with any of them the change is not the one thing tried.
pub(crate) fn compare(a: &Bench, b: &Bench) -> (Vec<Compared>, Vec<String>) {
    let rows = COMPARED
        .iter()
        .map(|&(key, more)| {
            let (x, y) = (a.get(key).clone(), b.get(key).clone());
            let change = match (x.number(), y.number()) {
                (Some(x), Some(y)) if x != 0.0 => Some(((y / x - 1.0) * 100.0, (y > x) == more)),
                _ => None,
            };
            Compared { key, a: x, b: y, change }
        })
        .collect();
    let mut keys: Vec<&str> = CONDITIONS.to_vec();
    for (key, _) in a.values.iter().chain(&b.values) {
        if key.starts_with("setting.") && !keys.contains(&key.as_str()) {
            keys.push(key);
        }
    }
    (rows, keys.into_iter().filter(|k| a.get(k) != b.get(k)).map(str::to_owned).collect())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A result of simulated frames (the tests' and the snapshots').
    pub(crate) fn simulated(ms: f32, scene: &str) -> (Bench, Vec<f32>) {
        let times: Vec<f32> = (0..3000).map(|i| if i % 100 == 0 { ms * 2.0 } else { ms }).collect();
        let stats = Stats::of(&times).unwrap();
        let mut samples = Samples { vram_peak: Some(6100 << 20), budget_least: Some(7200 << 20), ram_peak: 9 << 30, ..Samples::default() };
        samples.card.add(ms * 0.9);
        let pc = bogdy_gpu::hardware::Hardware { gpu: "NVIDIA GeForce RTX 3070".into(), vram: 8 << 30, threads: 12, ..Default::default() };
        let sizes = Some([1114, 626, 1920, 1080]);
        let run = Run { at: "2026-12-17 18:04:09", scene, pc: &pc, sizes, stats: &stats, samples: &samples, presented: None, left_out: (240, 4.5, 1) };
        let set = vec![("setting.upscaler_mode".to_owned(), Value::from(if ms > 20.0 { "quality" } else { "balanced" }))];
        (result(&run, set), times)
    }

    #[test]
    fn should_write_a_result_and_read_the_same_back() {
        let root = std::env::temp_dir().join(format!("suspect-bench-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (bench, times) = simulated(16.0, "Ruta \"norte\" \\ noche");
        let stem = write(&root, "2026-12-17 18:04:09", &bench, &times).unwrap();
        assert_eq!(stem, "20261217-180409");
        let read = results(&root);
        assert_eq!(read.len(), 1);
        assert_eq!(read[0].get("scene"), &Value::Text("Ruta \"norte\" \\ noche".into()));
        assert_eq!(read[0].values.len(), bench.values.len());
        assert_eq!(read[0].get("vram_peak_mb"), &Value::Number(6100.0));
        // What was left out of play is said, and the hitches a minute of it.
        assert_eq!((read[0].get("frames_left_out"), read[0].get("seconds_left_out")), (&Value::Number(240.0), &Value::Number(4.5)));
        assert_eq!(read[0].get("stalls_500ms"), &Value::Number(1.0));
        assert_eq!(read[0].get("freezes_500ms"), &Value::Number(0.0));
        assert_eq!(read[0].get("hitches_50ms_per_min"), &Value::Number(0.0));
        assert_eq!(read[0].get("hitches_100ms_per_min"), &Value::Number(0.0));
        // No figure is no figure, not a zero.
        assert_eq!(read[0].get("gpu_temperature_max_c"), &Value::None);
        assert_eq!(read[0].get("latency_ms"), &Value::None);
        let text = std::fs::read_to_string(root.join("20261217-180409.txt")).unwrap();
        assert!(text.contains("RTX 3070") && !text.contains("null"), "{text}");
        // A file that is not ours, or of a later format, is left out.
        std::fs::write(root.join("20261217-190000.json"), "{\n  \"format\": 9,\n}\n").unwrap();
        std::fs::write(root.join("notes.json"), "{}").unwrap();
        assert_eq!(results(&root).len(), 1);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn should_keep_only_the_newest_results() {
        let root = std::env::temp_dir().join(format!("suspect-bench-kept-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (bench, times) = simulated(16.0, "x");
        for i in 0..KEPT + 3 {
            write(&root, &format!("2026-12-17 18:{:02}:{:02}", i / 60, i % 60), &bench, &times[..200]).unwrap();
        }
        let all = stems(&root);
        assert_eq!((all.len(), all[0].as_str()), (KEPT, "20261217-180003"));
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), KEPT * 2);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// The freezes in play and the loads are named in both languages, and
    /// the freezes are compared.
    #[test]
    fn freezes_and_loads_have_their_words_in_english_and_spanish() {
        let text = |language: &str, key: &str| {
            let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../locales/{language}.json"));
            let all = std::fs::read_to_string(&path).unwrap();
            let start = format!("\n    \"bench.value.{key}\": \"");
            let rest = &all[all.find(&start).unwrap_or_else(|| panic!("{key} not in {language}")) + start.len()..];
            rest[..rest.find('"').unwrap()].to_owned()
        };
        assert_eq!((text("en", "freezes_500ms"), text("es", "freezes_500ms")), ("Freezes \u{2265}500 ms".into(), "Congelones \u{2265}500 ms".into()));
        assert_eq!((text("en", "stalls_500ms"), text("es", "stalls_500ms")), ("Loads \u{2265}500 ms (left out)".into(), "Cargas \u{2265}500 ms (excluidas)".into()));
        assert!(COMPARED.iter().any(|&(key, more)| key == "freezes_500ms" && !more));
    }

    #[test]
    fn should_say_what_changed_and_what_was_not_the_same() {
        let (a, _) = simulated(25.0, "Playa");
        let (b, _) = simulated(20.0, "Playa");
        let (rows, differ) = compare(&a, &b);
        let row = |key: &str| rows.iter().find(|r| r.key == key).unwrap();
        let (pct, better) = row("avg_fps").change.unwrap();
        assert!((pct - 25.0).abs() < 0.01 && better, "{pct}");
        let (pct, better) = row("p95_ms").change.unwrap();
        assert!((pct + 20.0).abs() < 0.01 && better, "{pct}");
        assert_eq!(row("gpu_power_mean_w").change, None);
        assert_eq!(differ, ["setting.upscaler_mode"]);
        assert!(compare(&a, &a).1.is_empty());
    }

    #[test]
    fn should_hold_no_name_or_path_of_the_player() {
        let (bench, times) = simulated(16.0, "Playa");
        let text = json(&bench, &times) + &readable(&bench);
        for word in ["USERNAME", "COMPUTERNAME", "USERPROFILE"] {
            if let Ok(value) = std::env::var(word)
                && value.len() > 2
            {
                assert!(!text.to_lowercase().contains(&value.to_lowercase()), "{word}");
            }
        }
        assert!(!text.contains(":\\") && !text.contains('@'));
    }
}
