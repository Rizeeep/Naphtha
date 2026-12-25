//! The title's `Sleep`, passed to the host with the call's place in the
//! title noted for the frame's waits (`bogdy_gpu::framewaits`): its
//! polls sleep where its render thread ends a frame and where one of its
//! pools has run out, and only the place tells those apart.
#![allow(non_snake_case)]

use windows_sys::Win32::System::Threading::{
    WaitForSingleObject as host_wait_for_single_object,
    WaitForSingleObjectEx as host_wait_for_single_object_ex,
};
use std::hint::spin_loop;
use std::sync::OnceLock;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{HANDLE, WAIT_TIMEOUT};

use super::apu::workers;
use crate::{HleModule, hle_export, runtime};

/// `Sleep(ms)`: the return address is the place, and it is on the stack
/// only here, before any frame of ours.
#[unsafe(naked)]
extern "system" fn Sleep(_ms: u32) {
    core::arch::naked_asm!("mov rdx, [rsp]", "jmp {from}", from = sym sleep_from::<false>)
}

// Choose the entry point when registering imports. Regular Sleep calls
// have no audio bookkeeping, TLS lookups or extra timing checks.
#[unsafe(naked)]
extern "system" fn timed_Sleep(_ms: u32) {
    core::arch::naked_asm!("mov rdx, [rsp]", "jmp {from}", from = sym sleep_from::<true>)
}

/// `Sleep(ms)` called from `caller`.
extern "system" fn sleep_from<const TIMED: bool>(ms: u32, caller: usize) {
    // An offset past the image's end is a caller above the title, and
    // reads as one.
    let place = runtime::main_image()
        .and_then(|base| caller.checked_sub(base))
        .unwrap_or(0);
    // `BOGDY_HIRES_SLEEP` (off): one relaxed load when off, then the plain
    // `Sleep` as in V2.6.
    let sleep = || {
        if HIRES.load(Relaxed) && hires_wanted(ms) {
            hires_sleep(place, ms);
        } else {
            // SAFETY: plain wait.
            unsafe { windows_sys::Win32::System::Threading::Sleep(ms) };
        }
    };
    // `BOGDY_LOG_SLEEP_REPORT` (off): one relaxed load when off.
    let began = SLEEP_REPORT.load(Relaxed).then(Instant::now);
    bogdy_gpu::framewaits::title_sleep(place, ms, || {
        if TIMED {
            workers::timed_sleep(place, ms, sleep);
        } else {
            sleep();
        }
    });
    if let Some(began) = began {
        SLEEP_PLACES.record(place, ms, began.elapsed());
    }
}

/// V2.7 (audit C1, measuring only): `BOGDY_LOG_SLEEP_REPORT=1` (off by
/// default) counts the title's `Sleep` calls by the place that called (the
/// return address's offset in the title's image) and a thread of ours writes
/// one INFO line every [`SLEEP_REPORT_EVERY`]: per place the calls, the
/// milliseconds asked for and the milliseconds really slept. The call itself
/// is the same `Sleep`; only two clock reads and a few relaxed atomic adds
/// are added while the switch is on, none when it is off.
static SLEEP_REPORT: AtomicBool = AtomicBool::new(false);
static SLEEP_PLACES: SleepPlaces = SleepPlaces::new();
const SLEEP_REPORT_EVERY: Duration = Duration::from_secs(30);
const SLEEP_REPORT_VAR: &str = "BOGDY_LOG_SLEEP_REPORT";

/// Places that call `Sleep` kept apart; one more sums any further place.
const SLEEP_PLACE_SLOTS: usize = 256;

/// One place's sums since the last report.
struct SleepPlace {
    /// The place plus one; 0: the slot is free.
    at: AtomicUsize,
    calls: AtomicU64,
    asked_ms: AtomicU64,
    slept_us: AtomicU64,
    most_ms: AtomicU64,
}

/// What a report says of one place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SleepSums {
    /// The offset in the title's image; `None`: the further places.
    place: Option<usize>,
    calls: u64,
    asked_ms: u64,
    slept_us: u64,
    most_ms: u64,
}

struct SleepPlaces {
    slots: [SleepPlace; SLEEP_PLACE_SLOTS + 1],
}

impl SleepPlaces {
    const fn new() -> Self {
        Self {
            slots: [const {
                SleepPlace {
                    at: AtomicUsize::new(0),
                    calls: AtomicU64::new(0),
                    asked_ms: AtomicU64::new(0),
                    slept_us: AtomicU64::new(0),
                    most_ms: AtomicU64::new(0),
                }
            }; SLEEP_PLACE_SLOTS + 1],
        }
    }

    /// The slot of `place`, taken the first time (open addressing from a
    /// hash of the place); the last slot once all are taken.
    fn slot(&self, place: usize) -> &SleepPlace {
        let key = place + 1;
        let start = key.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 56;
        for i in 0..SLEEP_PLACE_SLOTS {
            let slot = &self.slots[(start + i) % SLEEP_PLACE_SLOTS];
            let at = match slot.at.load(Relaxed) {
                0 => slot.at.compare_exchange(0, key, Relaxed, Relaxed).err().unwrap_or(key),
                at => at,
            };
            if at == key {
                return slot;
            }
        }
        &self.slots[SLEEP_PLACE_SLOTS]
    }

    fn record(&self, place: usize, ms: u32, slept: Duration) {
        let slot = self.slot(place);
        slot.calls.fetch_add(1, Relaxed);
        slot.asked_ms.fetch_add(u64::from(ms), Relaxed);
        slot.slept_us.fetch_add(u64::try_from(slept.as_micros()).unwrap_or(u64::MAX), Relaxed);
        slot.most_ms.fetch_max(u64::from(ms), Relaxed);
    }

    /// Whether `place` has a slot, without taking one: open addressing with
    /// no removal, so the probe ends at the first free slot.
    fn holds(&self, place: usize) -> bool {
        let key = place + 1;
        let start = key.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 56;
        for i in 0..SLEEP_PLACE_SLOTS {
            match self.slots[(start + i) % SLEEP_PLACE_SLOTS].at.load(Relaxed) {
                0 => return false,
                at if at == key => return true,
                _ => {}
            }
        }
        false
    }

    /// Takes `place`'s slot (or the last one) and counts one call there.
    fn learn(&self, place: usize) {
        self.slot(place).calls.fetch_add(1, Relaxed);
    }

    /// How many places have a slot of their own.
    fn places(&self) -> usize {
        self.slots[..SLEEP_PLACE_SLOTS].iter().filter(|s| s.at.load(Relaxed) != 0).count()
    }

    /// The sums since the last call, each place that called, the most
    /// milliseconds asked for first; the sums start again from zero.
    fn take(&self) -> Vec<SleepSums> {
        let mut places: Vec<SleepSums> = self
            .slots
            .iter()
            .enumerate()
            .filter_map(|(i, slot)| {
                let calls = slot.calls.swap(0, Relaxed);
                let sums = SleepSums {
                    place: (i < SLEEP_PLACE_SLOTS).then(|| slot.at.load(Relaxed).saturating_sub(1)),
                    calls,
                    asked_ms: slot.asked_ms.swap(0, Relaxed),
                    slept_us: slot.slept_us.swap(0, Relaxed),
                    most_ms: slot.most_ms.swap(0, Relaxed),
                };
                (calls > 0).then_some(sums)
            })
            .collect();
        places.sort_by_key(|p| (std::cmp::Reverse(p.asked_ms), std::cmp::Reverse(p.calls)));
        places
    }
}

/// The report's line, or `None` when no `Sleep` was called in `seconds`.
fn sleep_report_line(places: &[SleepSums], seconds: f64) -> Option<String> {
    if places.is_empty() {
        return None;
    }
    let calls: u64 = places.iter().map(|p| p.calls).sum();
    let asked: u64 = places.iter().map(|p| p.asked_ms).sum();
    let named: Vec<String> = places
        .iter()
        .take(16)
        .map(|p| {
            let place = p.place.map_or_else(|| "further places".to_owned(), |at| format!("+{at:#x}"));
            format!(
                "{place}: {} calls, {} ms asked (Sleep({}) at most), {:.1} ms slept",
                p.calls,
                p.asked_ms,
                p.most_ms,
                p.slept_us as f64 / 1000.0
            )
        })
        .collect();
    Some(format!(
        "sleep report ({SLEEP_REPORT_VAR}): the title's Sleep calls over the last {seconds:.0} s by the place in its \
         image that called (the return address; +0x0: from outside the image), {calls} calls and {asked} ms asked in \
         {} places, threads added up; the heaviest: {}",
        places.len(),
        named.join("; ")
    ))
}

/// Whether `value` of the switch asks for the report.
fn sleep_report_on(value: Option<&str>) -> bool {
    matches!(
        value.map(|v| v.trim().to_ascii_lowercase()).as_deref(),
        Some("1" | "on" | "true" | "yes")
    )
}

/// Turns the report on and starts its thread (once), if the switch asks for it.
fn start_sleep_report() {
    static START: std::sync::Once = std::sync::Once::new();
    START.call_once(|| {
        if sleep_report_on(std::env::var(SLEEP_REPORT_VAR).ok().as_deref()) {
            spawn_sleep_report();
        }
    });
}

fn spawn_sleep_report() {
    let started = std::thread::Builder::new().name("bogdy-sleep-report".into()).spawn(|| {
        let mut last = Instant::now();
        loop {
            std::thread::sleep(SLEEP_REPORT_EVERY);
            let now = Instant::now();
            let seconds = now.duration_since(last).as_secs_f64();
            last = now;
            if let Some(line) = sleep_report_line(&SLEEP_PLACES.take(), seconds) {
                tracing::info!("{line}");
            }
        }
    });
    match started {
        Ok(_) => {
            SLEEP_REPORT.store(true, Relaxed);
            tracing::info!(
                "sleep report: on ({SLEEP_REPORT_VAR}): the title's Sleep calls by calling place, one line every {} s; \
                 log only, the calls are not changed",
                SLEEP_REPORT_EVERY.as_secs()
            );
        }
        Err(error) => tracing::warn!(%error, "sleep report: its thread did not start, no report ({SLEEP_REPORT_VAR})"),
    }
}

/// V2.7 (audit C1, priority 3): `BOGDY_HIRES_SLEEP=1` (off by default, AMD
/// only). The title polls with `Sleep(1)` where its render thread ends a
/// frame and where a pool has run out; with the process's 1 ms timer
/// resolution each such sleep lasts 1 to 2 ms. With the switch a title
/// `Sleep` of 1 or 2 ms waits on a high-resolution waitable timer of the
/// thread's (`CREATE_WAITABLE_TIMER_HIGH_RESOLUTION`) for that long, never
/// less. Left to the plain `Sleep`, as in V2.6: every other length (the
/// audio mixer's ~4 ms block sleeps among them), any sleep on a thread that
/// feeds the audio workers or the audio coprocessor ([`note_audio_thread`]),
/// and any sleep from a place in the title where such a thread was seen
/// sleeping (learned, by the return address). Where the timer cannot be
/// made (Windows before 10 1803), the plain `Sleep`, counted.
static HIRES: AtomicBool = AtomicBool::new(false);
const HIRES_VAR: &str = "BOGDY_HIRES_SLEEP";
/// The longest title `Sleep` (ms) the timer takes.
const HIRES_MOST_MS: u32 = 2;
/// Since the last report: calls on the timer, their ms asked, their us
/// slept; calls left to the plain `Sleep` on an audio thread, at a place
/// learned from one; timer failures.
static HIRES_COUNTS: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];
const HIRES_CALLS: usize = 0;
const HIRES_ASKED_MS: usize = 1;
const HIRES_SLEPT_US: usize = 2;
const HIRES_AUDIO_THREAD: usize = 3;
const HIRES_AUDIO_PLACE: usize = 4;
const HIRES_FAILED: usize = 5;
/// Places in the title where a thread that feeds audio slept.
static AUDIO_PLACES: SleepPlaces = SleepPlaces::new();

thread_local! {
    /// This thread fed the audio workers or the coprocessor ([`note_audio_thread`]).
    static AUDIO_THREAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// This thread's high-resolution timer, made at its first use.
    static TIMER: HiresTimer = const { HiresTimer(std::cell::Cell::new(TIMER_NOT_MADE)) };
}

/// [`HiresTimer`]'s states besides a handle.
const TIMER_NOT_MADE: usize = 0;
const TIMER_FAILED: usize = usize::MAX;

/// A thread's high-resolution waitable timer (its handle as an address).
struct HiresTimer(std::cell::Cell<usize>);

impl HiresTimer {
    /// Waits `ms` milliseconds on the timer; false (nothing waited) if it
    /// cannot be made or set.
    fn sleep(&self, ms: u32) -> bool {
        use windows_sys::Win32::System::Threading::{
            CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateWaitableTimerExW, INFINITE, SetWaitableTimer, TIMER_ALL_ACCESS,
        };
        let mut handle = self.0.get();
        if handle == TIMER_NOT_MADE {
            // SAFETY: no attributes, no name; the handle is this thread's.
            let made = unsafe {
                CreateWaitableTimerExW(
                    std::ptr::null(),
                    std::ptr::null(),
                    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                    TIMER_ALL_ACCESS,
                )
            };
            handle = if made.is_null() { TIMER_FAILED } else { made as usize };
            self.0.set(handle);
        }
        if handle == TIMER_FAILED {
            return false;
        }
        let timer = handle as HANDLE;
        // Relative, in 100 ns units.
        let due = -i64::from(ms) * 10_000;
        // SAFETY: our live timer; no completion routine.
        if unsafe { SetWaitableTimer(timer, &due, 0, None, std::ptr::null(), 0) } == 0 {
            return false;
        }
        // SAFETY: our live timer; not alertable, as `Sleep` is not.
        unsafe { host_wait_for_single_object(timer, INFINITE) == windows_sys::Win32::Foundation::WAIT_OBJECT_0 }
    }
}

impl Drop for HiresTimer {
    fn drop(&mut self) {
        let handle = self.0.get();
        if handle != TIMER_NOT_MADE && handle != TIMER_FAILED {
            // SAFETY: our timer, closed once at the thread's end.
            unsafe { windows_sys::Win32::Foundation::CloseHandle(handle as HANDLE) };
        }
    }
}

/// Whether a title `Sleep(ms)` is one the timer may take.
fn hires_wanted(ms: u32) -> bool {
    (1..=HIRES_MOST_MS).contains(&ms)
}

/// How a title `Sleep` the timer may take is made ([`hires_wanted`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SleepWay {
    Timer,
    /// The plain `Sleep`: the thread feeds audio (its place is learned).
    AudioThread,
    /// The plain `Sleep`: a thread that feeds audio slept at this place.
    AudioPlace,
}

fn sleep_way(audio_thread: bool, audio_place: bool) -> SleepWay {
    if audio_thread {
        SleepWay::AudioThread
    } else if audio_place {
        SleepWay::AudioPlace
    } else {
        SleepWay::Timer
    }
}

/// A title `Sleep(ms)` from `place` with the switch on and `ms` wanted.
fn hires_sleep(place: usize, ms: u32) {
    let audio_thread = AUDIO_THREAD.get();
    let way = sleep_way(audio_thread, !audio_thread && AUDIO_PLACES.holds(place));
    let plain = || {
        // SAFETY: plain wait.
        unsafe { windows_sys::Win32::System::Threading::Sleep(ms) }
    };
    match way {
        SleepWay::AudioThread => {
            AUDIO_PLACES.learn(place);
            HIRES_COUNTS[HIRES_AUDIO_THREAD].fetch_add(1, Relaxed);
            plain();
        }
        SleepWay::AudioPlace => {
            HIRES_COUNTS[HIRES_AUDIO_PLACE].fetch_add(1, Relaxed);
            plain();
        }
        SleepWay::Timer => {
            let began = Instant::now();
            if TIMER.with(|t| t.sleep(ms)) {
                HIRES_COUNTS[HIRES_CALLS].fetch_add(1, Relaxed);
                HIRES_COUNTS[HIRES_ASKED_MS].fetch_add(u64::from(ms), Relaxed);
                HIRES_COUNTS[HIRES_SLEPT_US].fetch_add(began.elapsed().as_micros() as u64, Relaxed);
            } else {
                HIRES_COUNTS[HIRES_FAILED].fetch_add(1, Relaxed);
                plain();
            }
        }
    }
}

/// The calling thread feeds the audio workers or the audio coprocessor:
/// its title sleeps stay plain, and their places are learned. One relaxed
/// load with `BOGDY_HIRES_SLEEP` off.
pub(crate) fn note_audio_thread() {
    if HIRES.load(Relaxed) {
        AUDIO_THREAD.set(true);
    }
}

/// The report's line, or `None` when no title sleep the timer may take came.
fn hires_report_line(c: [u64; 6], places: usize, seconds: f64) -> Option<String> {
    let plain = c[HIRES_AUDIO_THREAD] + c[HIRES_AUDIO_PLACE] + c[HIRES_FAILED];
    if c[HIRES_CALLS] + plain == 0 {
        return None;
    }
    Some(format!(
        "high-resolution sleeps ({HIRES_VAR}): over the last {seconds:.0} s, {} title Sleep(1..{HIRES_MOST_MS}) calls \
         on the timer, {} ms asked, {:.1} ms slept ({:.3} ms each on average); left to the plain Sleep: {} on threads \
         that feed audio, {} at places learned from them ({places} places), {} where the timer failed",
        c[HIRES_CALLS],
        c[HIRES_ASKED_MS],
        c[HIRES_SLEPT_US] as f64 / 1000.0,
        if c[HIRES_CALLS] == 0 { 0.0 } else { c[HIRES_SLEPT_US] as f64 / 1000.0 / c[HIRES_CALLS] as f64 },
        c[HIRES_AUDIO_THREAD],
        c[HIRES_AUDIO_PLACE],
        c[HIRES_FAILED],
    ))
}

/// Turns the high-resolution sleeps on (once) where the switch asks for
/// them and the card is AMD; the card is not asked when the switch is unset.
fn start_hires_sleep() {
    static START: std::sync::Once = std::sync::Once::new();
    START.call_once(|| {
        if !sleep_report_on(std::env::var(HIRES_VAR).ok().as_deref()) {
            return;
        }
        if !bogdy_gpu::vendor::is_amd() {
            tracing::info!("high-resolution sleeps: {HIRES_VAR} acts on an AMD card only; the title's Sleep is unchanged");
            return;
        }
        HIRES.store(true, Relaxed);
        tracing::info!(
            "high-resolution sleeps: on ({HIRES_VAR}): the title's Sleep(1..{HIRES_MOST_MS}) waits on a high-resolution \
             timer for as long as asked, except on threads that feed audio and at the places they sleep; one line every \
             {} s",
            SLEEP_REPORT_EVERY.as_secs()
        );
        let started = std::thread::Builder::new().name("bogdy-hires-sleep".into()).spawn(|| {
            let mut last = Instant::now();
            loop {
                std::thread::sleep(SLEEP_REPORT_EVERY);
                let now = Instant::now();
                let seconds = now.duration_since(last).as_secs_f64();
                last = now;
                let counts = std::array::from_fn(|i| HIRES_COUNTS[i].swap(0, Relaxed));
                if let Some(line) = hires_report_line(counts, AUDIO_PLACES.places(), seconds) {
                    tracing::info!("{line}");
                }
            }
        });
        if let Err(error) = started {
            tracing::warn!(%error, "high-resolution sleeps: the report's thread did not start (the sleeps stay on)");
        }
    });
}

/// Maximum spin window accepted from the environment.
const MAX_WAIT_SPIN_US: u32 = 200;

/// Poll cadence while the title's wait is in its short spin window.
const WAIT_POLL_INTERVAL: Duration = Duration::from_micros(1);

/// Opt-in by default (`0`); set `BOGDY_WAIT_SPIN_US=<us>` (e.g. `50`) to enable.
fn default_wait_spin_us(_logical_threads: usize) -> u32 {
    0
}

/// Parse the spin window, falling back to `default_us` when unset and 0 on malformed values.
fn parse_wait_spin_us(raw: Option<&str>, default_us: u32) -> u32 {
    match raw {
        None => default_us.min(MAX_WAIT_SPIN_US),
        Some(value) if value.trim().is_empty() => default_us.min(MAX_WAIT_SPIN_US),
        Some(value) => value
            .trim()
            .parse::<u32>()
            .unwrap_or(0)
            .min(MAX_WAIT_SPIN_US),
    }
}

/// The spin window is fixed at module initialization, before title imports are resolved.
fn wait_spin_us() -> u32 {
    static SPIN_US: OnceLock<u32> = OnceLock::new();
    *SPIN_US.get_or_init(|| {
        let raw = std::env::var("BOGDY_WAIT_SPIN_US").ok();
        parse_wait_spin_us(raw.as_deref(), default_wait_spin_us(0))
    })
}

/// Poll a waitable object briefly before making the requested blocking wait.
#[inline]
fn wait_with_spin(timeout_ms: u32, spin_us: u32, mut wait: impl FnMut(u32) -> u32) -> u32 {
    if timeout_ms == 0 || spin_us == 0 {
        return wait(timeout_ms);
    }

    let deadline = Instant::now() + Duration::from_micros(u64::from(spin_us));
    let mut first_poll = true;
    loop {
        if !first_poll && Instant::now() >= deadline {
            break;
        }
        first_poll = false;

        let result = wait(0);
        if result != WAIT_TIMEOUT {
            return result;
        }

        let now = Instant::now();
        if now >= deadline {
            break;
        }

        let next_poll = now + WAIT_POLL_INTERVAL;
        while {
            let now = Instant::now();
            now < next_poll && now < deadline
        } {
            spin_loop();
        }
    }

    wait(timeout_ms)
}

/// Alertable waits are passed straight through so APC delivery remains the host API's responsibility.
#[inline]
fn wait_ex_with_spin(
    timeout_ms: u32,
    spin_us: u32,
    alertable: i32,
    mut wait: impl FnMut(u32, i32) -> u32,
) -> u32 {
    if alertable != 0 {
        return wait(timeout_ms, alertable);
    }

    wait_with_spin(timeout_ms, spin_us, |timeout| wait(timeout, alertable))
}

extern "system" fn WaitForSingleObject(handle: HANDLE, timeout_ms: u32) -> u32 {
    wait_with_spin(timeout_ms, wait_spin_us(), |timeout| unsafe {
        host_wait_for_single_object(handle, timeout)
    })
}

extern "system" fn WaitForSingleObjectEx(handle: HANDLE, timeout_ms: u32, alertable: i32) -> u32 {
    wait_ex_with_spin(
        timeout_ms,
        wait_spin_us(),
        alertable,
        |timeout, alertable| unsafe { host_wait_for_single_object_ex(handle, timeout, alertable) },
    )
}

pub(crate) fn module() -> HleModule {
    start_sleep_report();
    start_hires_sleep();
    let mut export = hle_export!(Sleep);
    if workers::timing_enabled() {
        export.address = timed_Sleep as *const () as usize;
    }
    let mut exports = vec![export];
    if wait_spin_us() != 0 {
        exports.push(hle_export!(WaitForSingleObject));
        exports.push(hle_export!(WaitForSingleObjectEx));
    }
    HleModule {
        name: "waits",
        dlls: &["kernel32.dll", "kernelbase.dll", "api-ms-win-core-synch-*"],
        exports,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Foundation::WAIT_OBJECT_0;

    #[test]
    fn spin_setting_is_opt_in_and_bounded() {
        assert_eq!(default_wait_spin_us(8), 0);
        assert_eq!(default_wait_spin_us(12), 0);
        assert_eq!(default_wait_spin_us(32), 0);

        assert_eq!(parse_wait_spin_us(None, 0), 0);
        assert_eq!(parse_wait_spin_us(None, 50), 50);
        assert_eq!(parse_wait_spin_us(Some(""), 50), 50);
        assert_eq!(parse_wait_spin_us(Some("0"), 50), 0);
        assert_eq!(parse_wait_spin_us(Some(" 50 "), 0), 50);
        assert_eq!(parse_wait_spin_us(Some("200"), 0), 200);
        assert_eq!(parse_wait_spin_us(Some("201"), 0), MAX_WAIT_SPIN_US);
        assert_eq!(parse_wait_spin_us(Some("not-a-number"), 50), 0);
    }

    #[test]
    fn should_keep_the_sleep_report_off_unless_asked() {
        assert!(!sleep_report_on(None));
        assert!(!sleep_report_on(Some("")));
        assert!(!sleep_report_on(Some("0")));
        assert!(!sleep_report_on(Some("off")));
        assert!(sleep_report_on(Some(" 1 ")));
        assert!(sleep_report_on(Some("ON")));
        assert!(sleep_report_on(Some("yes")));
    }

    #[test]
    fn should_sum_sleep_calls_by_place_and_start_again_after_a_report() {
        let places = SleepPlaces::new();
        for _ in 0..3 {
            places.record(0x1234, 1, Duration::from_micros(1_900));
        }
        places.record(0x40, 4, Duration::from_micros(4_100));
        places.record(0, 0, Duration::from_micros(10));

        let sums = places.take();
        assert_eq!(
            sums,
            [
                SleepSums { place: Some(0x40), calls: 1, asked_ms: 4, slept_us: 4_100, most_ms: 4 },
                SleepSums { place: Some(0x1234), calls: 3, asked_ms: 3, slept_us: 5_700, most_ms: 1 },
                SleepSums { place: Some(0), calls: 1, asked_ms: 0, slept_us: 10, most_ms: 0 },
            ]
        );
        let line = sleep_report_line(&sums, 30.0).expect("a line when there were calls");
        assert!(line.contains("+0x1234: 3 calls, 3 ms asked (Sleep(1) at most), 5.7 ms slept"), "{line}");
        assert!(line.contains("5 calls and 7 ms asked in 3 places"), "{line}");

        assert!(places.take().is_empty());
        assert_eq!(sleep_report_line(&[], 30.0), None);
    }

    #[test]
    fn should_sum_further_places_in_the_last_slot_once_all_are_taken() {
        let places = SleepPlaces::new();
        for place in 0..SLEEP_PLACE_SLOTS + 5 {
            places.record(place * 16, 1, Duration::ZERO);
        }
        let sums = places.take();
        assert_eq!(sums.len(), SLEEP_PLACE_SLOTS + 1);
        let further = sums.iter().find(|s| s.place.is_none()).expect("the further places' sums");
        assert_eq!(further.calls, 5);
        assert_eq!(sums.iter().map(|s| s.calls).sum::<u64>(), (SLEEP_PLACE_SLOTS + 5) as u64);
    }

    #[test]
    fn should_give_the_timer_only_sleeps_of_one_or_two_ms() {
        for (ms, wanted) in [(0, false), (1, true), (2, true), (3, false), (4, false), (u32::MAX, false)] {
            assert_eq!(hires_wanted(ms), wanted, "Sleep({ms})");
        }
    }

    #[test]
    fn should_leave_audio_threads_and_their_places_to_the_plain_sleep() {
        assert_eq!(sleep_way(false, false), SleepWay::Timer);
        assert_eq!(sleep_way(true, false), SleepWay::AudioThread);
        assert_eq!(sleep_way(true, true), SleepWay::AudioThread);
        assert_eq!(sleep_way(false, true), SleepWay::AudioPlace);
        // A place an audio thread slept at is held; others are not, and
        // asking takes no slot.
        let places = SleepPlaces::new();
        assert!(!places.holds(0x1234));
        places.learn(0x1234);
        assert!(places.holds(0x1234));
        assert!(!places.holds(0x1235));
        assert_eq!(places.places(), 1);
    }

    #[test]
    fn should_keep_the_switch_off_unless_asked() {
        assert!(!HIRES.load(Relaxed), "unset: the plain Sleep");
        // The switch reads like the report's: only 1/on/true/yes.
        assert!(!sleep_report_on(None));
        assert!(!sleep_report_on(Some("0")));
        assert!(sleep_report_on(Some("1")));
    }

    #[test]
    fn should_say_what_the_timer_took_and_what_stayed_plain() {
        assert_eq!(hires_report_line([0; 6], 0, 30.0), None);
        let line = hires_report_line([10, 12, 12_500, 3, 2, 1], 4, 30.0).expect("a line");
        assert!(line.contains("10 title Sleep(1..2) calls on the timer, 12 ms asked, 12.5 ms slept (1.250 ms each"), "{line}");
        assert!(line.contains("3 on threads that feed audio, 2 at places learned from them (4 places), 1 where"), "{line}");
    }

    #[test]
    fn should_wait_on_the_timer_at_least_as_long_as_asked() {
        let timer = HiresTimer(std::cell::Cell::new(TIMER_NOT_MADE));
        for ms in [1, 2] {
            let began = Instant::now();
            assert!(timer.sleep(ms), "the timer is made on Windows 10 1803 or later");
            assert!(began.elapsed() >= Duration::from_millis(ms.into()), "Sleep({ms}) on the timer was short");
        }
    }

    /// Micro-benchmark (not a frame rate): what a title `Sleep(1)` lasts with
    /// the process's timers as the game sets them (1 ms resolution, out of
    /// power throttling: `runtime::use_console_timers`), the plain `Sleep`
    /// against the high-resolution timer. Run by name with
    /// `--ignored --nocapture`.
    #[test]
    #[ignore = "micro-benchmark: about 2 s of sleeps; run by name"]
    fn bench_sleep_one_ms_plain_against_timer() {
        crate::runtime::use_console_timers();
        let timer = HiresTimer(std::cell::Cell::new(TIMER_NOT_MADE));
        let measure = |f: &dyn Fn()| {
            let mut us: Vec<u64> = (0..500)
                .map(|_| {
                    let began = Instant::now();
                    f();
                    began.elapsed().as_micros() as u64
                })
                .collect();
            us.sort_unstable();
            let mean = us.iter().sum::<u64>() as f64 / us.len() as f64;
            (mean, us[us.len() / 2], us[us.len() * 99 / 100])
        };
        // SAFETY: plain wait.
        let plain = measure(&|| unsafe { windows_sys::Win32::System::Threading::Sleep(1) });
        let hires = measure(&|| assert!(timer.sleep(1)));
        let plain_again = measure(&|| unsafe { windows_sys::Win32::System::Threading::Sleep(1) });
        eprintln!("plain Sleep(1) measured again after the timer: mean {:.0} us, p50 {} us", plain_again.0, plain_again.1);
        eprintln!(
            "Sleep(1), 500 calls: plain mean {:.0} us, p50 {} us, p99 {} us; high-resolution timer mean {:.0} us, p50 {} \
             us, p99 {} us",
            plain.0, plain.1, plain.2, hires.0, hires.1, hires.2
        );
    }

    #[test]
    fn signaled_poll_result_is_returned_without_a_second_wait() {
        let mut calls = Vec::new();
        let result = wait_with_spin(100, 50, |timeout| {
            calls.push(timeout);
            WAIT_OBJECT_0
        });
        assert_eq!(result, WAIT_OBJECT_0);
        assert_eq!(calls, [0]);
    }

    #[test]
    fn zero_timeout_is_not_extended_by_the_spin_window() {
        let mut calls = Vec::new();
        let result = wait_with_spin(0, 50, |timeout| {
            calls.push(timeout);
            WAIT_TIMEOUT
        });
        assert_eq!(result, WAIT_TIMEOUT);
        assert_eq!(calls, [0]);
    }

    #[test]
    fn alertable_waits_bypass_polling() {
        let mut calls = Vec::new();
        let result = wait_ex_with_spin(25, 50, 1, |timeout, alertable| {
            calls.push((timeout, alertable));
            WAIT_OBJECT_0
        });
        assert_eq!(result, WAIT_OBJECT_0);
        assert_eq!(calls, [(25, 1)]);
    }
}
