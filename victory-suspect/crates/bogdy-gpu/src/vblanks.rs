//! A frame limit that divides the screen's rate, held for whole refreshes.
//!
//! With VSync and a limit of 30 on a 60 Hz screen, the title's clock and the
//! screen's drift apart: now and then a frame is shown for one refresh and the
//! next for three, which is seen as a stumble though the average stays at 30.
//! With `SUSPECT_VSYNC_HOLD=1` each present asks for the 2, 3 or 4 refreshes a
//! frame lasts, and the clock runs a thousandth faster than the screen, so that
//! the screen is the one that counts. Presents do not pile up: past one waiting,
//! the next frame waits for the screen first.
//!
//! Only with VSync on, no generator and no Frame Warp (they present on their
//! own), and a limit within half a percent of a whole part of the rate. A screen
//! whose rate varies with the game (G-SYNC) does not need it. Off by default:
//! not measured here yet.
//!
//! Adapted from larpcity/larp "More Better" v0.6.3 (af6892c),
//! `larp-gpu/src/host/vblanks.rs` and `outputrate.rs`, GPL-3.0.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dxgi::{DXGI_FRAME_STATISTICS, IDXGIOutput, IDXGISwapChain3};

/// A screen's rate as Windows states it: 60000/1001 is not 60.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Refresh {
    pub(crate) num: u32,
    pub(crate) den: u32,
}

const MOST: u32 = 4;
/// Presents that may wait to be shown; with more, the next frame waits.
const AHEAD: u32 = 1;
/// More than this is a count that cannot be trusted.
const BELIEVED: u32 = 16;

/// How many refreshes a frame of `interval` lasts, where it is a whole number
/// of them from 2 to [`MOST`]; else 1.
fn refreshes(rate: Refresh, interval: Duration) -> u32 {
    if rate.den == 0 || rate.num <= rate.den {
        return 1;
    }
    // Both in refreshes, times den * 1e9.
    let frame = u128::from(rate.num) * interval.as_nanos();
    let one = u128::from(rate.den) * 1_000_000_000;
    let n = (frame + one / 2) / one;
    if (2..=u128::from(MOST)).contains(&n) && frame.abs_diff(n * one) * 200 <= n * one { n as u32 } else { 1 }
}

/// The clock's interval for `n` refreshes: a thousandth under them.
fn clock_for(rate: Refresh, n: u32) -> Duration {
    let ns = u128::from(n) * u128::from(rate.den) * 999_000_000 / u128::from(rate.num.max(1));
    Duration::from_nanos(u64::try_from(ns).unwrap_or(u64::MAX))
}

fn asked() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = bogdy_core::switches::var("SUSPECT_VSYNC_HOLD").is_some_and(|v| v.trim() == "1");
        tracing::info!(on, "presents: a limit that divides the screen's rate held for whole refreshes (SUSPECT_VSYNC_HOLD; default off)");
        on
    })
}

/// The refreshes this present asks for (1: as without this). `alone`: nothing
/// else paces or makes frames.
pub(crate) fn before_present(window: HWND, alone: bool) -> u32 {
    if !asked() {
        return 1;
    }
    let found = (alone && crate::host::vsync_requested())
        .then(|| rate_of(window))
        .flatten()
        .map(|rate| (rate, refreshes(rate, crate::frame::title_interval())))
        .filter(|f| f.1 > 1);
    crate::frame::hold(found.map(|(rate, n)| clock_for(rate, n)));
    static SAID: AtomicU64 = AtomicU64::new(1);
    let n = found.map_or(1, |f| f.1);
    if SAID.swap(u64::from(n), Relaxed) != u64::from(n) {
        tracing::info!(refreshes = n, rate = ?found.map(|f| f.0), "presents: each frame held for this many refreshes");
    }
    n
}

/// After a present held for `n` refreshes: waits for the screen while more than
/// [`AHEAD`] are not shown yet, at most `n` refreshes.
pub(crate) fn after_present(chain: &IDXGISwapChain3, n: u32) {
    let mut output: Option<Option<IDXGIOutput>> = None;
    // SAFETY: calls on the swap chain the caller presents with, on its thread.
    unsafe {
        drain(
            n,
            || {
                let mut shown = DXGI_FRAME_STATISTICS::default();
                let sent = chain.GetLastPresentCount().ok()?;
                chain.GetFrameStatistics(&mut shown).ok()?;
                Some(sent.wrapping_sub(shown.PresentCount))
            },
            || output.get_or_insert_with(|| chain.GetContainingOutput().ok()).as_ref().is_some_and(|o| o.WaitForVBlank().is_ok()),
        );
    }
}

fn drain(n: u32, mut waiting: impl FnMut() -> Option<u32>, mut refresh: impl FnMut() -> bool) -> u32 {
    let mut waited = 0;
    while n > 1 && waited < n && waiting().is_some_and(|w| (AHEAD + 1..=BELIEVED).contains(&w)) && refresh() {
        waited += 1;
    }
    waited
}

/// The rate of the screen the window is on, asked again every two seconds.
fn rate_of(window: HWND) -> Option<Refresh> {
    static KEPT: std::sync::Mutex<Option<(Instant, Option<Refresh>)>> = std::sync::Mutex::new(None);
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    match *kept {
        Some((at, rate)) if at.elapsed() < Duration::from_secs(2) => rate,
        _ => {
            let rate = ask_rate(window);
            *kept = Some((Instant::now(), rate));
            rate
        }
    }
}

fn ask_rate(window: HWND) -> Option<Refresh> {
    use windows::Win32::Devices::Display::*;
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MONITORINFOEXW, MonitorFromWindow};
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    let (mut paths_len, mut modes_len) = (0u32, 0u32);
    // SAFETY: structures of ours with their sizes set; the arrays are as long as told.
    unsafe {
        let screen = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
        if !GetMonitorInfoW(screen, std::ptr::from_mut(&mut info).cast::<MONITORINFO>()).as_bool()
            || GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut paths_len, &mut modes_len).is_err()
        {
            return None;
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); paths_len as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); modes_len as usize];
        if QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut paths_len, paths.as_mut_ptr(), &mut modes_len, modes.as_mut_ptr(), None).is_err() {
            return None;
        }
        paths.truncate(paths_len as usize);
        paths.iter().find_map(|path| {
            let mut name = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                    size: size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                    adapterId: path.sourceInfo.adapterId,
                    id: path.sourceInfo.id,
                },
                ..Default::default()
            };
            let rate = path.targetInfo.refreshRate;
            (DisplayConfigGetDeviceInfo((&raw mut name).cast()) == 0
                && text(&name.viewGdiDeviceName).eq_ignore_ascii_case(&text(&info.szDevice))
                && rate.Denominator != 0
                && rate.Numerator > rate.Denominator)
                .then_some(Refresh { num: rate.Numerator, den: rate.Denominator })
        })
    }
}

fn text(name: &[u16]) -> String {
    String::from_utf16_lossy(&name[..name.iter().position(|&c| c == 0).unwrap_or(name.len())])
}

#[cfg(test)]
mod tests {
    use super::*;

    const NTSC: Refresh = Refresh { num: 60_000, den: 1001 };

    fn hz(num: u32) -> Refresh {
        Refresh { num, den: 1 }
    }
    fn fps(n: u64) -> Duration {
        Duration::from_micros((1_000_000 + n / 2) / n)
    }

    #[test]
    fn should_hold_only_a_limit_that_divides_the_screens_rate() {
        for (rate, limit, n) in [(hz(60), 30, 2), (NTSC, 30, 2), (hz(120), 60, 2), (hz(120), 40, 3), (hz(120), 30, 4)] {
            assert_eq!(refreshes(rate, fps(limit)), n, "{limit} at {rate:?}");
        }
        for (rate, limit) in [(hz(144), 30), (hz(60), 45), (hz(60), 60), (hz(280), 30), (hz(165), 40), (Refresh { num: 60, den: 0 }, 30)] {
            assert_eq!(refreshes(rate, fps(limit)), 1, "{limit} at {rate:?}");
        }
        assert_eq!(clock_for(hz(60), 2), Duration::from_nanos(33_300_000));
    }

    #[test]
    fn should_wait_for_the_screen_only_while_presents_pile_up() {
        let waits = |n, counts: &[Option<u32>]| {
            let mut counts = counts.iter().copied().chain(std::iter::repeat(Some(2)));
            drain(n, || counts.next().flatten(), || true)
        };
        assert_eq!((waits(2, &[Some(1)]), waits(4, &[Some(3), Some(2), Some(1)]), waits(3, &[])), (0, 2, 3));
        assert_eq!((waits(2, &[None]), waits(2, &[Some(BELIEVED + 1)]), waits(1, &[Some(3)])), (0, 0, 0));
        assert_eq!(drain(2, || Some(2), || false), 0);
    }

    /// 60 Hz and a limit of 30 for twenty minutes, with the PC's clock and the
    /// screen's a few millionths apart, as two crystals are.
    #[test]
    fn should_show_every_frame_for_two_refreshes_where_the_title_s_clock_alone_stumbles() {
        let shown = |clock_ns: u128, sync: u128, rate: Refresh| {
            let at = |v: u128| v * u128::from(rate.den) * 1_000_000_000 / u128::from(rate.num);
            let (mut last, mut odd, mut free) = (0u128, 0u32, 0u128);
            for frame in 1..36_000u128 {
                // A frame starts at its tick or when the one before is presented, and takes 9 ms.
                let done = free.max(frame * clock_ns) + 9_000_000;
                let next = (done * u128::from(rate.num)).div_ceil(u128::from(rate.den) * 1_000_000_000).max(last + sync);
                odd += u32::from(frame > 8 && next - last != 2);
                last = next;
                free = done.max(at(next.saturating_sub(sync)));
            }
            odd
        };
        for drift in [-300i64, -17, 17, 300] {
            let rate = Refresh { num: (60_000_000 + 60 * drift) as u32, den: 1_000_000 };
            let n = refreshes(rate, fps(30));
            assert_eq!((n, shown(clock_for(rate, n).as_nanos(), u128::from(n), rate)), (2, 0), "{drift}");
            assert!(shown(fps(30).as_nanos(), 1, rate) > 0, "the clocks alone drift: {drift}");
        }
    }

    /// The rate of the screen of the window in front (by hand: `--ignored`).
    #[test]
    #[ignore = "asks this PC's screen"]
    fn says_this_screens_rate() {
        // SAFETY: no arguments.
        let window = unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
        let t = Instant::now();
        println!("{:?} in {:?}", ask_rate(window), t.elapsed());
    }
}