//! V2.8, AMD cards under AMD's frame generation swap chain (`BOGDY_FSR_FG_PROXY`):
//! whether the conditions of the driver's frame pacing hold. With the swap
//! chain 4.0.0 on RX 9000 and Adrenalin 26.10.1 or newer, the driver paces
//! the real and generated frames itself (hardware flip metering, less CPU)
//! only when (FSR SDK 2.4.0, "Frame Generation (Swapchain)"):
//! - the window covers its monitor (exclusive full screen or borderless);
//! - presents do not wait for the refresh (VSync off, tearing allowed);
//! - the presents stay inside the display's variable refresh range.
//!
//! Otherwise AMD's runtime falls back, without saying so, to its own pacing
//! thread on the CPU (a busy wait unless `BOGDY_FG_HYBRID_SPIN`). There is no
//! query for which one runs: this module says which conditions hold, at the
//! first present and whenever one changes (the first 16 changes; looked at
//! every 5 s), so a log tells the two apart; PresentMon confirms it.
//! Log only: nothing is changed. On by default (a few queries every 5 s);
//! `BOGDY_FG_PACING_CHECK=0` turns it off.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// The conditions at one look.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Conditions {
    /// The window covers its monitor.
    pub(crate) covers_monitor: bool,
    /// Presents at interval 0 (no `BOGDY_VSYNC`).
    pub(crate) vsync_off: bool,
    /// Presents name `ALLOW_TEARING` (the system offers it, `BOGDY_NO_TEARING` unset).
    pub(crate) tearing: bool,
    /// Twice the base rate under the refresh (or unknown refresh).
    pub(crate) in_range: bool,
    /// The card has FSR 4's frame generation (RX 9000).
    pub(crate) fg4: bool,
}

impl Conditions {
    /// Every condition holds: the driver can pace.
    pub(crate) fn met(&self) -> bool {
        self.covers_monitor && self.vsync_off && self.tearing && self.in_range && self.fg4
    }

    /// The conditions that do not hold, in words.
    pub(crate) fn missing(&self) -> Vec<&'static str> {
        let mut out = Vec::new();
        if !self.fg4 {
            out.push("no FSR 4 frame generation (RX 9000 only)");
        }
        if !self.covers_monitor {
            out.push("the window does not cover the monitor (use borderless or full screen)");
        }
        if !self.vsync_off {
            out.push("VSync is on (BOGDY_VSYNC)");
        }
        if !self.tearing {
            out.push("presents without ALLOW_TEARING (BOGDY_NO_TEARING, a window larger than the monitor, or no system support)");
        }
        if !self.in_range {
            out.push("twice the base rate passes the refresh (out of the VRR range)");
        }
        out
    }
}

/// Whether the rectangle `window` covers `monitor` (left, top, right, bottom).
pub(crate) fn covers(window: [i32; 4], monitor: [i32; 4]) -> bool {
    window[0] <= monitor[0] && window[1] <= monitor[1] && window[2] >= monitor[2] && window[3] >= monitor[3]
}

/// Twice `base_fps` under `refresh_hz` (unknown refresh or base: taken as in range).
pub(crate) fn in_range(base_fps: f64, refresh_hz: f64) -> bool {
    refresh_hz <= 0.0 || base_fps <= 0.0 || 2.0 * base_fps <= refresh_hz
}

#[cfg(windows)]
fn window_and_monitor(hwnd: isize) -> Option<([i32; 4], [i32; 4])> {
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
    if hwnd == 0 {
        return None;
    }
    let hwnd = HWND(hwnd as *mut _);
    let mut w = RECT::default();
    let mut m = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    // SAFETY: plain queries on a window handle into structures of ours.
    unsafe {
        GetWindowRect(hwnd, &mut w).ok()?;
        if !GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut m).as_bool() {
            return None;
        }
    }
    let r = m.rcMonitor;
    Some(([w.left, w.top, w.right, w.bottom], [r.left, r.top, r.right, r.bottom]))
}

#[cfg(not(windows))]
fn window_and_monitor(_hwnd: isize) -> Option<([i32; 4], [i32; 4])> {
    None
}

/// At a present under AMD's swap chain, with the swap chain's window `hwnd`
/// and the averaged base rate `base_fps`: the conditions looked at every 5 s
/// and said at the first look and when they change.
pub(crate) fn look(hwnd: isize, base_fps: f64, fg4: bool) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let on = *ON.get_or_init(|| {
        !bogdy_core::switches::var("BOGDY_FG_PACING_CHECK").is_some_and(|v| matches!(v.trim(), "0" | "off" | "false" | "no"))
    });
    if !on {
        return;
    }
    static LAST: Mutex<Option<(Instant, Option<Conditions>)>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if last.as_ref().is_some_and(|(at, _)| at.elapsed() < Duration::from_secs(5)) {
        return;
    }
    cpu_line();
    let refresh = crate::fgadapt::monitor_refresh(hwnd);
    let covers_monitor = window_and_monitor(hwnd).is_some_and(|(w, m)| covers(w, m));
    let (interval, flags) = crate::host::present_params();
    let now = Conditions {
        covers_monitor,
        vsync_off: interval == 0,
        tearing: flags.contains(windows::Win32::Graphics::Dxgi::DXGI_PRESENT_ALLOW_TEARING),
        in_range: in_range(base_fps, refresh),
        fg4,
    };
    let before = last.as_ref().and_then(|(_, c)| *c);
    *last = Some((Instant::now(), Some(now)));
    drop(last);
    if before == Some(now) {
        return;
    }
    static SAID: AtomicU32 = AtomicU32::new(0);
    if SAID.fetch_add(1, Relaxed) >= 16 {
        return;
    }
    if now.met() {
        tracing::info!(
            refresh_hz = refresh,
            base_fps = format_args!("{base_fps:.1}"),
            "FSR frame generation: the conditions of the driver's frame pacing hold (full screen or borderless, VSync \
             off, tearing, inside the refresh); with Adrenalin 26.10.1 or newer the driver paces the frames (confirm \
             with PresentMon)"
        );
    } else {
        tracing::info!(
            refresh_hz = refresh,
            base_fps = format_args!("{base_fps:.1}"),
            missing = ?now.missing(),
            "FSR frame generation: the driver's frame pacing cannot run, AMD's swap chain paces on the CPU instead \
             (a busy wait unless BOGDY_FG_HYBRID_SPIN=1)"
        );
    }
}

/// The process's processor time so far (user + kernel), in 100 ns units.
#[cfg(windows)]
fn process_cpu_100ns() -> u64 {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
    // SAFETY: our own process and four valid out pointers.
    unsafe { GetProcessTimes(GetCurrentProcess(), &mut created, &mut exited, &mut kernel, &mut user) };
    let t = |f: FILETIME| (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime);
    t(user) + t(kernel)
}

#[cfg(not(windows))]
fn process_cpu_100ns() -> u64 {
    0
}

/// Processor use as cores busy (1.0 = one core all the time) over `wall`.
pub(crate) fn cores_busy(cpu_100ns: u64, wall: Duration) -> f64 {
    let wall = wall.as_secs_f64();
    if wall <= 0.0 { 0.0 } else { cpu_100ns as f64 / 1.0e7 / wall }
}

/// V2.8, a simple counter for the `BOGDY_FG_HYBRID_SPIN` A/B: every 30 s
/// under AMD's swap chain, the process's processor use in cores (the busy
/// wait of AMD's pacing thread is a whole core of it).
fn cpu_line() {
    static LAST: Mutex<Option<(Instant, u64)>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    let now = (Instant::now(), process_cpu_100ns());
    match *last {
        Some((at, _)) if at.elapsed() < Duration::from_secs(30) => {}
        Some((at, cpu)) => {
            let cores = cores_busy(now.1.saturating_sub(cpu), now.0.duration_since(at));
            *last = Some(now);
            drop(last);
            tracing::info!(
                cores = format_args!("{cores:.2}"),
                hybrid_spin = crate::fsrfg_proxy::hybrid_spin(),
                "FSR frame generation: the process used this many processor cores over the last 30 s (A/B of                  BOGDY_FG_HYBRID_SPIN; same place, same settings)"
            );
        }
        None => *last = Some(now),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn should_count_cores_busy() {
        use super::cores_busy;
        use std::time::Duration;
        assert_eq!(cores_busy(0, Duration::ZERO), 0.0);
        // 60 s of processor time over 30 s: two cores.
        assert!((cores_busy(600_000_000, Duration::from_secs(30)) - 2.0).abs() < 1e-9);
    }

    use super::{Conditions, covers, in_range};

    #[test]
    fn should_tell_a_covering_window_from_a_smaller_one() {
        let monitor = [0, 0, 2560, 1440];
        assert!(covers([0, 0, 2560, 1440], monitor));
        assert!(covers([-8, -8, 2568, 1448], monitor));
        assert!(!covers([100, 100, 1380, 820], monitor));
        // On a second monitor to the right.
        assert!(covers([2560, 0, 4480, 1080], [2560, 0, 4480, 1080]));
    }

    #[test]
    fn should_take_twice_the_base_against_the_refresh() {
        assert!(in_range(30.0, 144.0));
        assert!(!in_range(80.0, 144.0));
        assert!(in_range(80.0, 0.0));
        assert!(in_range(0.0, 60.0));
    }

    #[test]
    fn should_list_what_is_missing() {
        let all = Conditions { covers_monitor: true, vsync_off: true, tearing: true, in_range: true, fg4: true };
        assert!(all.met() && all.missing().is_empty());
        let windowed = Conditions { covers_monitor: false, vsync_off: false, ..all };
        assert!(!windowed.met());
        assert_eq!(windowed.missing().len(), 2);
    }
}
