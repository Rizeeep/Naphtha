//! V2.6, AMD only: two switches over the exposure the title hands the FSR
//! upscaler ([`crate::fsr`]). Unset, the title's create flags and
//! pre-exposure pass on unchanged, except that under FSR 4 with HDR10
//! output the auto exposure flag is cleared (issue #36; `=on` keeps it).
//!
//! - `BOGDY_AMD_FSR_AUTOEXPOSURE=off` clears the public
//!   `FFX_UPSCALE_ENABLE_AUTO_EXPOSURE` create flag, so the upscaler stops
//!   measuring its own exposure from the colour and uses the one it is
//!   handed (the exposure resource of the dispatch; without one the
//!   runtime's documented default of 1.0).
//! - `BOGDY_AMD_FSR_PREEXPOSURE=<value|auto>` puts a fixed pre-exposure in
//!   each dispatch in place of the title's. `auto` (or unset) keeps the
//!   title's.
//!
//! The auto exposure switch is read at each context the title makes; the
//! pre-exposure one once (at the first dispatch), not at every dispatch.
//! Other upscalers and other vendors never reach this.

/// `FFX_UPSCALE_ENABLE_AUTO_EXPOSURE` (public FidelityFX upscale API).
pub(crate) const AUTO_EXPOSURE: u32 = 1 << 5;

/// Bounds a forced pre-exposure is clamped to.
pub(crate) const PRE_EXPOSURE_MIN: f32 = 1.0 / 64.0;
pub(crate) const PRE_EXPOSURE_MAX: f32 = 64.0;

pub(crate) const AUTOEXPOSURE_VAR: &str = "BOGDY_AMD_FSR_AUTOEXPOSURE";
pub(crate) const PREEXPOSURE_VAR: &str = "BOGDY_AMD_FSR_PREEXPOSURE";

/// The create flags to hand the runtime: the title's, without auto
/// exposure on an AMD card when the switch says off, or (issue #36) when
/// the context runs FSR 4 with HDR10 output (`fsr4_hdr`) and the switch
/// does not say on. The title asks
/// for auto exposure (flags 0x29); under FSR 4 with HDR10 output dark areas
/// were then crushed (RX 7800 XT, FSR 4.1.2; FSR 3.1, and FSR 4 with the
/// flag cleared, both looked right). `on`/`1`/`true`/`yes` keeps the
/// title's flag under FSR 4 too.
pub(crate) fn create_flags(title: u32, setting: Option<&str>, amd: bool, fsr4_hdr: bool) -> u32 {
    if amd && (autoexposure_off(setting) || (fsr4_hdr && !autoexposure_on(setting))) {
        title & !AUTO_EXPOSURE
    } else {
        title
    }
}

/// `on`, `1`, `true`, `yes` (any case, trimmed): the title's auto exposure
/// is kept even under FSR 4.
pub(crate) fn autoexposure_on(setting: Option<&str>) -> bool {
    setting.map(str::trim).is_some_and(|s| ["on", "1", "true", "yes"].iter().any(|w| s.eq_ignore_ascii_case(w)))
}

/// Whether a pick of the upscaler versions runs FSR 4: the version asked
/// for by its id, else (`None`, the runtime's own pick, the newest it
/// offers) any 4.x on offer.
pub(crate) fn runs_fsr4(offered: &[(u64, String)], pick: Option<u64>) -> bool {
    match pick {
        Some(id) => offered.iter().any(|(i, name)| *i == id && name.starts_with("4.")),
        None => offered.iter().any(|(_, name)| name.starts_with("4.")),
    }
}

/// `off`, `0`, `false`, `no` (any case, trimmed) turn the upscaler's own
/// auto exposure off; anything else leaves the title's choice.
pub(crate) fn autoexposure_off(setting: Option<&str>) -> bool {
    setting.map(str::trim).is_some_and(|s| {
        ["off", "0", "false", "no"]
            .iter()
            .any(|w| s.eq_ignore_ascii_case(w))
    })
}

/// The forced pre-exposure the switch names, if any: a finite positive
/// number, clamped to [`PRE_EXPOSURE_MIN`]..=[`PRE_EXPOSURE_MAX`]. Unset,
/// empty, `auto`, or not a positive number: None (the title's).
pub(crate) fn forced_pre_exposure(setting: Option<&str>) -> Option<f32> {
    let s = setting?.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("auto") {
        return None;
    }
    let v: f32 = s.parse().ok()?;
    (v.is_finite() && v > 0.0).then(|| v.clamp(PRE_EXPOSURE_MIN, PRE_EXPOSURE_MAX))
}

/// The pre-exposure to hand the runtime: the forced one on an AMD card,
/// else the title's. (The dispatch uses [`forced_pre_exposure_once`]; this is
/// the same rule per call, kept as its specification.)
#[cfg(test)]
pub(crate) fn pre_exposure(title: f32, setting: Option<&str>, amd: bool) -> f32 {
    if !amd {
        return title;
    }
    forced_pre_exposure(setting).unwrap_or(title)
}

/// The forced pre-exposure `var` (a switch reader) names, if any, on `amd`.
fn forced_from(var: impl Fn(&str) -> Option<String>, amd: impl FnOnce() -> bool) -> Option<f32> {
    if !amd() {
        return None;
    }
    forced_pre_exposure(var(PREEXPOSURE_VAR).as_deref())
}

/// What [`pre_exposure`] would force on this machine, worked out once: the
/// switch and the card's vendor do not change while the title runs, and a
/// dispatch is too hot a place to look them up (the vendor's card is cloned
/// by each lookup).
pub(crate) fn forced_pre_exposure_once() -> Option<f32> {
    static FORCED: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    *FORCED.get_or_init(|| forced_from(bogdy_core::switches::var, crate::vendor::is_amd))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_forced_pre_exposure_is_looked_up_only_on_amd_and_by_name() {
        let var = |name: &str| (name == "BOGDY_AMD_FSR_PREEXPOSURE").then(|| "2.5".to_owned());
        assert_eq!(forced_from(var, || true), Some(2.5));
        // Another vendor never even reads the switch.
        assert_eq!(forced_from(|_| panic!("read on another vendor"), || false), None);
        assert_eq!(forced_from(|_| None, || true), None);
        assert_eq!(forced_from(|_| Some("auto".to_owned()), || true), None);
        // Same result as the per-call form.
        assert_eq!(forced_from(var, || true), Some(pre_exposure(0.8, Some("2.5"), true)));
    }

    #[test]
    fn unset_keeps_the_titles_flags_and_pre_exposure() {
        let flags = AUTO_EXPOSURE | 0b1110;
        assert_eq!(create_flags(flags, None, true, false), flags);
        assert_eq!(pre_exposure(0.37, None, true), 0.37);
    }

    #[test]
    fn off_clears_only_auto_exposure_on_amd() {
        let flags = AUTO_EXPOSURE | 0b1110;
        for s in ["off", " OFF ", "0", "false", "No"] {
            assert_eq!(create_flags(flags, Some(s), true, false), 0b1110, "{s}");
        }
        assert_eq!(create_flags(0b1110, Some("off"), true, false), 0b1110);
    }

    #[test]
    fn other_values_leave_auto_exposure() {
        for s in ["on", "1", "auto", "", "of"] {
            assert_eq!(
                create_flags(AUTO_EXPOSURE, Some(s), true, false),
                AUTO_EXPOSURE,
                "{s}"
            );
        }
    }

    #[test]
    fn other_vendors_are_untouched() {
        assert_eq!(
            create_flags(AUTO_EXPOSURE, Some("off"), false, false),
            AUTO_EXPOSURE
        );
        assert_eq!(pre_exposure(0.5, Some("2.0"), false), 0.5);
    }

    #[test]
    fn fsr4_with_hdr_clears_auto_exposure_unless_on() {
        let flags = AUTO_EXPOSURE | 0x9;
        assert_eq!(create_flags(flags, None, true, true), 0x9, "issue #36: the title's 0x29 without auto exposure");
        assert_eq!(create_flags(flags, Some("auto"), true, true), 0x9);
        for s in ["on", " ON ", "1", "true", "yes"] {
            assert_eq!(create_flags(flags, Some(s), true, true), flags, "{s}");
        }
        assert_eq!(create_flags(flags, Some("off"), true, true), 0x9);
        // Another vendor, or FSR 3 / SDR: the title's.
        assert_eq!(create_flags(flags, None, false, true), flags);
        assert_eq!(create_flags(flags, None, true, false), flags);
    }

    #[test]
    fn fsr4_is_the_pick_or_the_newest_on_offer() {
        let offered = vec![(1u64, "4.1.2".to_owned()), (2, "3.1.5".to_owned())];
        assert!(runs_fsr4(&offered, Some(1)));
        assert!(!runs_fsr4(&offered, Some(2)));
        assert!(runs_fsr4(&offered, None));
        assert!(!runs_fsr4(&offered[1..], None));
    }

    #[test]
    fn auto_and_junk_keep_the_titles_pre_exposure() {
        for s in ["auto", "AUTO", "", "  ", "x", "0", "-1", "nan", "inf"] {
            assert_eq!(forced_pre_exposure(Some(s)), None, "{s}");
            assert_eq!(pre_exposure(0.8, Some(s), true), 0.8, "{s}");
        }
    }

    #[test]
    fn a_value_is_forced_and_clamped() {
        assert_eq!(pre_exposure(0.8, Some("1.0"), true), 1.0);
        assert_eq!(pre_exposure(0.8, Some(" 2.5 "), true), 2.5);
        assert_eq!(forced_pre_exposure(Some("1000")), Some(PRE_EXPOSURE_MAX));
        assert_eq!(forced_pre_exposure(Some("0.0001")), Some(PRE_EXPOSURE_MIN));
    }
}
