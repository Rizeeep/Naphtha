//! HDR10 presentation (`BOGDY_HDR=1` or `hdr = on` in `settings.ini`): queries
//! the host display's HDR luminance via `IDXGIOutput6::GetDesc1` for
//! `XDisplayTryEnableHdrMode` and configures the swap chain color space
//! (`DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020`).
//!
//! Ported code: see NOTICE.md.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020, DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
    DXGI_FORMAT, DXGI_FORMAT_R10G10B10A2_UNORM,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_HDR_METADATA_HDR10, DXGI_HDR_METADATA_TYPE_HDR10, DXGI_OUTPUT_DESC1,
    IDXGIFactory1, IDXGIOutput6, IDXGISwapChain3, IDXGISwapChain4,
};
use windows::core::Interface;

static HDR_ACTIVE: AtomicBool = AtomicBool::new(false);
/// Setting from `settings.ini` (`0` = unset: auto, `1` = off, `2` = on, `3` = auto).
static HDR_ASKED: AtomicU8 = AtomicU8::new(0);

/// Sets the HDR10 preference from `settings.ini` (before the first HDR
/// query): `Some(true)` on, `Some(false)` off, `None` auto (on only where
/// Windows reports HDR on the output, [`hdr_supported_output`]).
pub fn ask_hdr(choice: Option<bool>) {
    HDR_ASKED.store(
        match choice {
            Some(true) => 2,
            Some(false) => 1,
            None => 3,
        },
        Ordering::Release,
    );
}

/// Whether HDR10 output is asked for: what the settings gave ([`ask_hdr`]: this
/// start's forced value, else `settings.ini`'s, else `BOGDY_HDR` as a
/// suggestion), auto by default; `BOGDY_HDR` (`1`/`on`, `auto`, or `0`/`off`)
/// alone where no settings were read. `BOGDY_SETTINGS_SINGLE_SOURCE=0`: the
/// variable first, as before.
/// Auto and on both still need Windows HDR on the display: DXGI decides
/// (falls back to SDR cleanly otherwise).
pub fn hdr_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| hdr_asked() != 1)
}

/// Whether HDR was asked for as automatic (not forced on).
fn hdr_auto() -> bool {
    matches!(hdr_asked(), 0 | 3)
}

/// What is asked for now, in [`HDR_ASKED`]'s numbers.
fn hdr_asked() -> u8 {
    let variable = std::env::var("BOGDY_HDR").ok();
    asked_from(crate::dlss::single_source(), HDR_ASKED.load(Ordering::Acquire), variable.as_deref())
}

fn asked_from(one_source: bool, settings: u8, variable: Option<&str>) -> u8 {
    if one_source && settings != 0 {
        return settings;
    }
    match variable {
        Some(v) if asked_on(v) => 2,
        Some(v) if asked_auto(v) => 3,
        Some(_) => 1,
        None => settings,
    }
}

fn asked_on(value: &str) -> bool {
    matches!(value.trim().to_ascii_lowercase().as_str(), "1" | "on" | "true" | "yes")
}

fn asked_auto(value: &str) -> bool {
    matches!(value.trim().to_ascii_lowercase().as_str(), "2" | "auto" | "automatic" | "")
}

/// Whether the swap chain is currently presenting in HDR10 (PQ / BT.2020).
pub fn hdr_active() -> bool {
    HDR_ACTIVE.load(Ordering::Relaxed)
}

/// Status string for the in-game F10 settings menu.
pub fn status() -> String {
    if hdr_active() {
        bogdy_core::i18n::format("status.hdr_active", &[&paper_white().round()])
    } else if hdr_enabled() && hdr_auto() {
        bogdy_core::i18n::text("status.hdr_auto_off").into()
    } else if hdr_enabled() {
        bogdy_core::i18n::text("status.hdr_wanted_off").into()
    } else {
        String::new()
    }
}

/// SDR UI paper white brightness in nits on an HDR10 output (`BOGDY_HDR_PAPER_WHITE`, 80..=500, default 150).
/// V3.0: also `hdr_paper_white` in settings.ini (F10, launcher); the variable wins.
pub fn paper_white() -> f32 {
    static NITS: OnceLock<f32> = OnceLock::new();
    *NITS.get_or_init(|| {
        let nits = paper_white_of(bogdy_core::switches::var(PAPER_WHITE_SWITCH).as_deref());
        tracing::info!("HDR: paper white {nits:.0} nits (BOGDY_HDR_PAPER_WHITE / hdr_paper_white; 150 default)");
        nits
    })
}

/// The HDR calibration switches (V3.0: also rows of settings.ini).
pub const PAPER_WHITE_SWITCH: &str = "BOGDY_HDR_PAPER_WHITE";
pub const PEAK_SWITCH: &str = "BOGDY_HDR_MAX_NITS";

/// Paper white from its text: 80 to 500 nits, 150 unset or unreadable.
fn paper_white_of(text: Option<&str>) -> f32 {
    text.and_then(|s| s.trim().parse::<f32>().ok()).filter(|v| v.is_finite()).unwrap_or(150.0).clamp(80.0, 500.0)
}

/// The peak brightness asked for (`None`: the display's own, as DXGI reports
/// it): 200 to 10000 nits; `display`, empty or unreadable is none.
fn peak_of(text: Option<&str>) -> Option<f32> {
    text.and_then(|v| v.trim().parse::<f32>().ok()).filter(|n| n.is_finite()).map(|n| n.clamp(200.0, 10_000.0))
}

/// SMPTE ST 2084 constants.
const PQ_M1: f64 = 2610.0 / 16384.0;
const PQ_M2: f64 = 2523.0 / 4096.0 * 128.0;
const PQ_C1: f64 = 3424.0 / 4096.0;
const PQ_C2: f64 = 2413.0 / 4096.0 * 32.0;
const PQ_C3: f64 = 2392.0 / 4096.0 * 32.0;

/// Linear BT.709 to linear BT.2020 (rows applied to a column r, g, b).
const P709_TO_P2020: [[f64; 3]; 3] = [
    [0.6274039, 0.3292830, 0.0433131],
    [0.0690973, 0.9195404, 0.0113623],
    [0.0163914, 0.0880133, 0.8955953],
];

/// SMPTE ST 2084 inverse EOTF: nits (0 to 10000) to the 0 to 1 PQ signal.
pub(crate) fn pq_encode(nits: f64) -> f64 {
    let y = if nits.is_finite() { nits.clamp(0.0, 10000.0) / 10000.0 } else { 0.0 };
    let p = y.powf(PQ_M1);
    ((PQ_C1 + PQ_C2 * p) / (1.0 + PQ_C3 * p)).powf(PQ_M2)
}

/// An SDR colour (8-bit, gamma 2.2, BT.709) as an R10G10B10A2 word on an
/// HDR10 output: BT.2020 in PQ, its white at `white` nits.
pub(crate) fn pq_word([r, g, b]: [u8; 3], white: f32) -> u32 {
    let lin = [r, g, b].map(|c| (f64::from(c) / 255.0).powf(2.2));
    let code = |row: &[f64; 3]| {
        let l = row[0] * lin[0] + row[1] * lin[1] + row[2] * lin[2];
        (pq_encode(l * f64::from(white)) * 1023.0).round() as u32
    };
    let [cr, cg, cb] = P709_TO_P2020.each_ref().map(code);
    cr | cg << 10 | cb << 20 | 3 << 30
}

/// The display to go by: the first output (of any card) in HDR, else the first.
fn output_desc() -> Option<DXGI_OUTPUT_DESC1> {
    let mut all = Vec::new();
    // SAFETY: DXGI calls on interfaces we own.
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        for a in 0.. {
            let Ok(adapter) = factory.EnumAdapters1(a) else { break };
            for o in 0.. {
                let Ok(output) = adapter.EnumOutputs(o) else { break };
                all.extend(output.cast::<IDXGIOutput6>().ok().and_then(|o6| o6.GetDesc1().ok()));
            }
        }
    }
    let picked = pick_output(&all, |d| d.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020)?;
    Some(all[picked])
}

fn pick_output<T>(all: &[T], hdr: impl Fn(&T) -> bool) -> Option<usize> {
    all.iter().position(hdr).or((!all.is_empty()).then_some(0))
}

fn metadata([min, max, max_full]: [f32; 3]) -> DXGI_HDR_METADATA_HDR10 {
    let xy = |x: f64, y: f64| [(x * 50000.0).round() as u16, (y * 50000.0).round() as u16];
    let nits = |n: f32| n.clamp(0.0, 10000.0).round() as u16;
    DXGI_HDR_METADATA_HDR10 {
        RedPrimary: xy(0.708, 0.292),
        GreenPrimary: xy(0.170, 0.797),
        BluePrimary: xy(0.131, 0.046),
        WhitePoint: xy(0.3127, 0.3290),
        MaxMasteringLuminance: max.clamp(0.0, 10000.0).round() as u32,
        MinMasteringLuminance: (min.clamp(0.0, 1.0) * 10000.0).round() as u32,
        MaxContentLightLevel: nits(max),
        MaxFrameAverageLightLevel: nits(max_full),
    }
}

/// Host display HDR luminance `[min, max, max_full_frame]` in nits when
/// HDR10 is opted in and the Windows display is in HDR mode.
pub fn display_info() -> Option<[f32; 3]> {
    static INFO: OnceLock<Option<[f32; 3]>> = OnceLock::new();
    *INFO.get_or_init(|| {
        if !hdr_enabled() {
            return None;
        }
        let Some(d) = output_desc() else {
            tracing::warn!("HDR: could not query DXGI output; falling back to SDR");
            return None;
        };
        tracing::info!(
            color_space = d.ColorSpace.0,
            min_nits = d.MinLuminance,
            max_nits = d.MaxLuminance,
            max_full_nits = d.MaxFullFrameLuminance,
            "HDR display output queried via DXGI"
        );
        if d.ColorSpace != DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020 {
            tracing::warn!(
                color_space = d.ColorSpace.0,
                "HDR: Windows display is not in HDR mode; falling back to SDR"
            );
            return None;
        }
        // V3.0: `hdr_peak_nits` in settings.ini too (the variable wins).
        let override_max = peak_of(bogdy_core::switches::var(PEAK_SWITCH).as_deref());
        tracing::info!(
            "HDR: peak brightness {} (BOGDY_HDR_MAX_NITS / hdr_peak_nits)",
            override_max.map_or_else(|| "the display's own".to_owned(), |n| format!("{n:.0} nits, asked"))
        );
        let min = if d.MinLuminance > 0.0 && d.MinLuminance.is_finite() {
            d.MinLuminance
        } else {
            0.001
        };
        let mut max = if d.MaxLuminance > 100.0 && d.MaxLuminance.is_finite() {
            d.MaxLuminance
        } else {
            1000.0
        };
        let mut max_full = if d.MaxFullFrameLuminance > 100.0 && d.MaxFullFrameLuminance.is_finite() {
            d.MaxFullFrameLuminance
        } else {
            max
        };
        if let Some(m) = override_max {
            max = m;
            max_full = max_full.min(m);
        }
        Some([min, max, max_full])
    })
}

/// Configures the swap chain color space for HDR10 when HDR10 is active
/// and the back buffer is 10-bit (`DXGI_FORMAT_R10G10B10A2_UNORM`).
pub(crate) fn apply_swap_chain(swap_chain: &IDXGISwapChain3, format: DXGI_FORMAT) {
    let want_hdr = display_info().is_some() && format == DXGI_FORMAT_R10G10B10A2_UNORM;
    let cs = if want_hdr {
        DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020
    } else {
        DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709
    };
    let ok = unsafe { swap_chain.SetColorSpace1(cs) }.is_ok();
    HDR_ACTIVE.store(want_hdr && ok, Ordering::Relaxed);
    if want_hdr {
        if ok {
            if let (Some(info), Ok(sc4)) = (display_info(), swap_chain.cast::<IDXGISwapChain4>()) {
                let m = metadata(info);
                // SAFETY: our live swap chain; the struct's own bytes (plain integers).
                let set = unsafe {
                    let bytes = std::slice::from_raw_parts(
                        std::ptr::from_ref(&m).cast::<u8>(),
                        std::mem::size_of_val(&m),
                    );
                    sc4.SetHDRMetaData(DXGI_HDR_METADATA_TYPE_HDR10, Some(bytes))
                };
                if let Err(e) = set {
                    tracing::debug!(error = %e, "swap chain: HDR10 metadata not set");
                }
            }
            tracing::info!(
                paper_white = paper_white(),
                "swap chain: HDR10 (DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020) active"
            );
        } else {
            tracing::warn!("swap chain: SetColorSpace1(HDR10) failed; presenting SDR");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pq_ends_and_order() {
        assert!(pq_encode(0.0) < 1e-5);
        assert!((pq_encode(10000.0) - 1.0).abs() < 1e-9);
        let mut last = -1.0;
        for n in [0.0, 0.1, 1.0, 80.0, 203.0, 1000.0, 4000.0, 10000.0] {
            let v = pq_encode(n);
            assert!(v > last);
            last = v;
        }
        assert_eq!(pq_encode(f64::NAN), pq_encode(0.0));
        assert_eq!(pq_encode(20000.0), pq_encode(10000.0));
    }

    #[test]
    fn pq_matches_st_2084() {
        for (nits, code) in [(80.0, 497), (100.0, 520), (203.0, 594), (400.0, 668), (1000.0, 769), (10000.0, 1023)] {
            assert_eq!((pq_encode(nits) * 1023.0).round() as u32, code, "{nits} nits");
        }
    }

    #[test]
    fn panel_white_is_paper_white_and_black_is_black() {
        let white = pq_word([255, 255, 255], 203.0);
        assert_eq!(white >> 30, 3);
        for channel in [white & 1023, (white >> 10) & 1023, (white >> 20) & 1023] {
            assert_eq!(channel, 594);
        }
        assert_eq!(pq_word([0, 0, 0], 203.0), 3 << 30);
    }

    #[test]
    fn an_hdr_display_is_picked_before_the_first() {
        assert_eq!(pick_output(&[false, true, true], |&h| h), Some(1));
        assert_eq!(pick_output(&[false, false], |&h| h), Some(0));
        assert_eq!(pick_output::<bool>(&[], |&h| h), None);
    }

    #[test]
    fn hdr_is_asked_for_by_1_or_on() {
        for v in ["1", "1 ", " 1", "on", "ON", "true"] {
            assert!(asked_on(v), "{v:?} asks for HDR");
        }
        for v in ["", "0", " 0 ", "off", "false"] {
            assert!(!asked_on(v), "{v:?} does not");
        }
    }

    #[test]
    fn should_read_the_hdr_calibration_within_its_range() {
        assert_eq!(paper_white_of(None), 150.0);
        assert_eq!(paper_white_of(Some("203")), 203.0);
        assert_eq!(paper_white_of(Some(" 40 ")), 80.0);
        assert_eq!(paper_white_of(Some("9000")), 500.0);
        assert_eq!(paper_white_of(Some("NaN")), 150.0);
        assert_eq!(paper_white_of(Some("display")), 150.0);
        assert_eq!(peak_of(None), None);
        assert_eq!(peak_of(Some("display")), None);
        assert_eq!(peak_of(Some("1000")), Some(1000.0));
        assert_eq!(peak_of(Some("50")), Some(200.0));
        assert_eq!(peak_of(Some("99999")), Some(10_000.0));
        assert_eq!(peak_of(Some("inf")), None);
    }

    #[test]
    fn should_take_hdr_from_the_settings_before_the_variable() {
        // (0 no settings read, 1 off, 2 on, 3 auto.)
        assert_eq!(asked_from(true, 1, Some("1")), 1, "a forced or saved off beats an old launcher's 1");
        assert_eq!(asked_from(true, 2, Some("0")), 2);
        assert_eq!(asked_from(true, 3, None), 3);
        assert_eq!(asked_from(true, 0, Some("1")), 2, "no settings read: the variable");
        assert_eq!(asked_from(true, 0, Some("0")), 1);
        assert_eq!(asked_from(true, 0, None), 0);
        // BOGDY_SETTINGS_SINGLE_SOURCE=0: the variable first.
        assert_eq!(asked_from(false, 1, Some("1")), 2);
        assert_eq!(asked_from(false, 2, Some("auto")), 3);
        assert_eq!(asked_from(false, 2, Some("nonsense")), 1);
        assert_eq!(asked_from(false, 1, None), 1);
    }

    #[test]
    fn hdr_auto_is_its_own_word() {
        for v in ["auto", "AUTO", " 2 ", "automatic"] {
            assert!(asked_auto(v) && !asked_on(v), "{v:?} is auto");
        }
        for v in ["0", "off", "1", "on"] {
            assert!(!asked_auto(v), "{v:?} is not auto");
        }
    }
}
