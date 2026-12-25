use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::System::Threading::{INFINITE, WaitForSingleObject};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Off,
    Report,
    Watchdog,
}

pub(super) fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(
        || match std::env::var("BOGDY_CARD_WAIT").as_deref().map(str::trim) {
            Ok("0" | "off") => Mode::Off,
            Ok("report") => Mode::Report,
            _ => Mode::Watchdog,
        },
    )
}

fn bound() -> Option<Duration> {
    static SECONDS: OnceLock<u64> = OnceLock::new();
    let seconds = *SECONDS.get_or_init(|| {
        std::env::var("BOGDY_CARD_WAIT_BOUND_S")
            .ok()
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(30)
    });
    (seconds != 0).then(|| Duration::from_secs(seconds))
}

/// `BOGDY_CARD_WAIT_RESUME_S` (V2.7, AMD cards).
const RESUME_VAR: &str = "BOGDY_CARD_WAIT_RESUME_S";
/// One gap between two looks longer than this is taken for a suspend of the
/// PC (the looks are 1 s apart), by default.
const RESUME_DEFAULT_S: u64 = 5;

/// The seconds a value of `BOGDY_CARD_WAIT_RESUME_S` names: a number (0: off,
/// as V2.6); unset, empty or unreadable: [`RESUME_DEFAULT_S`].
fn resume_parse(value: Option<&str>) -> u64 {
    value
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(RESUME_DEFAULT_S)
}

/// The gap taken for a suspend and resume on AMD cards (`None`: off, and on
/// every other card, as V2.6).
fn resume_gap() -> Option<Duration> {
    static SECONDS: OnceLock<u64> = OnceLock::new();
    if !crate::vendor::is_amd() {
        return None;
    }
    let seconds = *SECONDS.get_or_init(|| resume_parse(std::env::var(RESUME_VAR).ok().as_deref()));
    (seconds != 0).then(|| Duration::from_secs(seconds))
}

/// The time a card wait has lasted. V2.7 (S6): after a suspend and resume of
/// the PC the clock may have moved on by the whole time the PC slept, which
/// would read as a stuck card; one gap between two looks longer than
/// `resume` starts the count again, once per wait: a stuck card whose looks
/// are slow (paging, a stalling device query) still reaches the bound.
struct Stopwatch {
    start: Instant,
    last: Instant,
    restarted: bool,
}

impl Stopwatch {
    fn new(now: Instant) -> Self {
        Self {
            start: now,
            last: now,
            restarted: false,
        }
    }

    /// A look at `now`: the time the wait has lasted, and whether this look
    /// came after a gap taken for a suspend (the count then starts again;
    /// only the first such gap of the wait).
    fn look(&mut self, now: Instant, resume: Option<Duration>) -> (Duration, bool) {
        let gap = now.saturating_duration_since(self.last);
        self.last = now;
        if !self.restarted && resume.is_some_and(|resume| gap > resume) {
            self.restarted = true;
            self.start = now;
            return (Duration::ZERO, true);
        }
        (now.saturating_duration_since(self.start), false)
    }
}

/// Waits in one-second slices so removal and a stuck GPU are recognized
/// before the title's own watchdog times out.
pub(super) fn wait(event: HANDLE, what: &str, on_slow: impl FnOnce()) {
    let mode = mode();
    let start = Instant::now();
    let mut watch = Stopwatch::new(start);
    let resume = resume_gap();
    let bound = bound();
    let mut on_slow = Some(on_slow);
    loop {
        let slice = if mode == Mode::Watchdog {
            1000
        } else {
            INFINITE
        };
        // SAFETY: the caller owns this event for the duration of the wait.
        let result = unsafe { WaitForSingleObject(event, slice) };
        if result == WAIT_OBJECT_0 {
            let elapsed = start.elapsed();
            if elapsed >= Duration::from_secs(1) {
                tracing::warn!(what, ms = elapsed.as_millis() as u64, "card wait ended");
            }
            return;
        }
        if result != WAIT_TIMEOUT {
            super::fail(format_args!(
                "card wait for {what} failed ({:#x})",
                result.0
            ));
        }
        // SAFETY: a plain query on the live device.
        if let Some(host) = super::host()
            && unsafe { host.device.GetDeviceRemovedReason() }.is_err()
        {
            super::fail(format_args!(
                "host GPU device removed while waiting for {what}"
            ));
        }
        let (elapsed, resumed) = watch.look(Instant::now(), resume);
        if resumed {
            static SAID: AtomicBool = AtomicBool::new(false);
            if !SAID.swap(true, Ordering::Relaxed) {
                tracing::warn!(
                    what,
                    seconds = resume.map_or(0, |r| r.as_secs()),
                    "card wait: one look came long after the last (the PC was suspended?); the wait is counted \
                     again from now, not as a stuck card (BOGDY_CARD_WAIT_RESUME_S=0: as V2.6; said once)"
                );
            }
        }
        if bound.is_some_and(|bound| elapsed >= bound) {
            let context = format!(
                "card wait for {what} exceeded BOGDY_CARD_WAIT_BOUND_S after {} s, submissions started {}, finished {}",
                elapsed.as_secs(),
                super::started(),
                super::finished(),
            );
            crate::stall::say(&context);
            super::fail(format_args!("{context}"));
        }
        if elapsed >= Duration::from_secs(5)
            && let Some(on_slow) = on_slow.take()
        {
            on_slow();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_resume_gap_parses() {
        assert_eq!(resume_parse(None), RESUME_DEFAULT_S);
        assert_eq!(resume_parse(Some("")), RESUME_DEFAULT_S);
        assert_eq!(resume_parse(Some("soon")), RESUME_DEFAULT_S);
        assert_eq!(resume_parse(Some(" 0 ")), 0);
        assert_eq!(resume_parse(Some("20")), 20);
    }

    #[test]
    fn steady_one_second_looks_add_up() {
        let t0 = Instant::now();
        let mut w = Stopwatch::new(t0);
        let resume = Some(Duration::from_secs(5));
        for s in 1..=40u64 {
            let (elapsed, resumed) = w.look(t0 + Duration::from_secs(s), resume);
            assert_eq!((elapsed, resumed), (Duration::from_secs(s), false), "{s}");
        }
    }

    #[test]
    fn one_long_gap_after_a_suspend_starts_the_count_again() {
        let t0 = Instant::now();
        let mut w = Stopwatch::new(t0);
        let resume = Some(Duration::from_secs(5));
        assert_eq!(
            w.look(t0 + Duration::from_secs(1), resume),
            (Duration::from_secs(1), false)
        );
        assert_eq!(
            w.look(t0 + Duration::from_secs(2), resume),
            (Duration::from_secs(2), false)
        );
        // The PC slept 10 minutes between two looks: not a 600 s card wait.
        let woke = t0 + Duration::from_secs(602);
        assert_eq!(w.look(woke, resume), (Duration::ZERO, true));
        // Counted again from the resume.
        assert_eq!(
            w.look(woke + Duration::from_secs(1), resume),
            (Duration::from_secs(1), false)
        );
        // A second long gap in the same wait is not taken for a suspend.
        assert_eq!(
            w.look(woke + Duration::from_secs(31), resume),
            (Duration::from_secs(31), false)
        );
        // A slow look of 5 s exactly is not a suspend.
        let mut w = Stopwatch::new(t0);
        assert_eq!(
            w.look(t0 + Duration::from_secs(5), resume),
            (Duration::from_secs(5), false)
        );
    }

    #[test]
    fn a_stuck_card_with_slow_looks_still_reaches_the_bound() {
        // Every look 6 s apart (paging, a stalling device query): only the
        // first gap restarts the count, so 30 s is reached.
        let t0 = Instant::now();
        let mut w = Stopwatch::new(t0);
        let resume = Some(Duration::from_secs(5));
        let mut restarts = 0;
        let mut last = Duration::ZERO;
        for n in 1..=7u64 {
            let (elapsed, resumed) = w.look(t0 + Duration::from_secs(6 * n), resume);
            restarts += u32::from(resumed);
            last = elapsed;
        }
        assert_eq!(restarts, 1);
        assert_eq!(last, Duration::from_secs(36));
        assert!(
            last >= Duration::from_secs(30),
            "the bound of 30 s is reached"
        );
    }

    #[test]
    fn switched_off_a_long_gap_counts_as_before() {
        let t0 = Instant::now();
        let mut w = Stopwatch::new(t0);
        assert_eq!(
            w.look(t0 + Duration::from_secs(1), None),
            (Duration::from_secs(1), false)
        );
        assert_eq!(
            w.look(t0 + Duration::from_secs(602), None),
            (Duration::from_secs(602), false)
        );
    }
}
