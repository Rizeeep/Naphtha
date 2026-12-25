//! V2.6, AMD only, opt-in: which of the title's two masks the FSR upscaler
//! ([`crate::fsr`]) is handed. The title writes a reactive mask and a
//! transparency and composition mask for its console FidelityFX upscaler and
//! names them in every dispatch (places 4 and 5 of the description); by
//! default both are passed on, as before.
//!
//! `BOGDY_AMD_FSR_MASKS`:
//! - unset, empty, `on`, `1`, `true`, `yes`, `all`: both (the default, as V2.5).
//! - `off`, `0`, `false`, `no`, `none`: neither; FSR works out its own
//!   (FSR 4 needs neither, by AMD's documents; FSR 3.1 then has no hint
//!   for particles and see-through surfaces).
//! - `reactive-only` (or `reactive`): the reactive mask alone.
//! - `tc-only` (or `tc`, `transparency-only`): the transparency and
//!   composition mask alone.
//!
//! A mask left out is not looked up at all: no copy of an aliased mask is
//! recorded for it, and it is not moved to a read state for the dispatch.
//! Read once, at the first FSR dispatch; other vendors never read it.

/// The places of the two masks in the dispatch description.
pub(crate) const REACTIVE: usize = 4;
pub(crate) const TRANSPARENCY: usize = 5;

pub(crate) const MASKS_VAR: &str = "BOGDY_AMD_FSR_MASKS";

/// Which of the title's masks FSR is handed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Masks {
    /// Both (the default).
    On,
    /// Neither.
    Off,
    /// The reactive mask alone.
    ReactiveOnly,
    /// The transparency and composition mask alone.
    TcOnly,
}

impl Masks {
    /// Whether the resource at `place` of the dispatch is handed to FSR:
    /// every place but the two masks always is.
    pub(crate) fn passes(self, place: usize) -> bool {
        match place {
            REACTIVE => matches!(self, Self::On | Self::ReactiveOnly),
            TRANSPARENCY => matches!(self, Self::On | Self::TcOnly),
            _ => true,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::On => "on (reactive and transparency/composition masks passed, as V2.5)",
            Self::Off => "off (neither mask passed)",
            Self::ReactiveOnly => "reactive-only (the transparency/composition mask not passed)",
            Self::TcOnly => "tc-only (the reactive mask not passed)",
        }
    }
}

/// What a value of the switch asks: `None` for a value it does not know
/// (kept as [`Masks::On`] by the caller, and said so).
pub(crate) fn parse(setting: Option<&str>) -> Option<Masks> {
    let Some(s) = setting.map(str::trim) else {
        return Some(Masks::On);
    };
    let is = |words: &[&str]| words.iter().any(|w| s.eq_ignore_ascii_case(w));
    if s.is_empty() || is(&["on", "1", "true", "yes", "all"]) {
        Some(Masks::On)
    } else if is(&["off", "0", "false", "no", "none"]) {
        Some(Masks::Off)
    } else if is(&["reactive-only", "reactive_only", "reactive"]) {
        Some(Masks::ReactiveOnly)
    } else if is(&[
        "tc-only",
        "tc_only",
        "tc",
        "transparency-only",
        "transparency",
    ]) {
        Some(Masks::TcOnly)
    } else {
        None
    }
}

/// The masks `var` (a switch reader) asks for on `amd`; another vendor
/// gets [`Masks::On`] without the switch being read. Says the mode once.
fn masks_from(var: impl Fn(&str) -> Option<String>, amd: impl FnOnce() -> bool) -> Masks {
    if !amd() {
        return Masks::On;
    }
    let setting = var(MASKS_VAR);
    let masks = parse(setting.as_deref());
    let mode = masks.unwrap_or(Masks::On);
    match masks {
        Some(_) => tracing::info!(
            mode = mode.label(),
            "FSR: the title's masks handed to the upscaler ({MASKS_VAR})"
        ),
        None => tracing::info!(
            value = setting.as_deref().unwrap_or(""),
            mode = mode.label(),
            "FSR: unknown value of {MASKS_VAR}; the title's masks handed to the upscaler as by default"
        ),
    }
    mode
}

/// [`masks_from`] of this machine, worked out at the first ask: the switch
/// and the card's vendor do not change while the title runs, and a dispatch
/// is too hot a place to look them up.
pub(crate) fn masks_once() -> Masks {
    static MASKS: std::sync::OnceLock<Masks> = std::sync::OnceLock::new();
    *MASKS.get_or_init(|| masks_from(bogdy_core::switches::var, crate::vendor::is_amd))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_pass_both_masks_when_unset_or_on() {
        for s in [
            None,
            Some(""),
            Some("on"),
            Some(" ON "),
            Some("1"),
            Some("true"),
            Some("yes"),
            Some("all"),
        ] {
            let m = parse(s).unwrap();
            assert_eq!(m, Masks::On, "{s:?}");
            assert!(m.passes(REACTIVE) && m.passes(TRANSPARENCY), "{s:?}");
        }
    }

    #[test]
    fn should_pass_neither_mask_when_off() {
        for s in ["off", "OFF", "0", "false", "no", "none"] {
            let m = parse(Some(s)).unwrap();
            assert_eq!(m, Masks::Off, "{s}");
            assert!(!m.passes(REACTIVE) && !m.passes(TRANSPARENCY), "{s}");
        }
    }

    #[test]
    fn should_pass_one_mask_when_asked_for_it_alone() {
        for s in ["reactive-only", "Reactive", "reactive_only"] {
            let m = parse(Some(s)).unwrap();
            assert!(m.passes(REACTIVE) && !m.passes(TRANSPARENCY), "{s}");
        }
        for s in [
            "tc-only",
            "TC",
            "tc_only",
            "transparency-only",
            "transparency",
        ] {
            let m = parse(Some(s)).unwrap();
            assert!(!m.passes(REACTIVE) && m.passes(TRANSPARENCY), "{s}");
        }
    }

    #[test]
    fn should_always_pass_the_other_resources() {
        for m in [Masks::On, Masks::Off, Masks::ReactiveOnly, Masks::TcOnly] {
            for place in [0, 1, 2, 3, 6] {
                assert!(m.passes(place), "{m:?} {place}");
            }
        }
    }

    #[test]
    fn should_keep_the_default_for_an_unknown_value() {
        assert_eq!(parse(Some("of")), None);
        assert_eq!(masks_from(|_| Some("junk".to_owned()), || true), Masks::On);
    }

    #[test]
    fn should_read_the_switch_only_on_amd_and_by_name() {
        let var = |name: &str| (name == "BOGDY_AMD_FSR_MASKS").then(|| "off".to_owned());
        assert_eq!(masks_from(var, || true), Masks::Off);
        // Another vendor never even reads the switch.
        assert_eq!(
            masks_from(|_| panic!("read on another vendor"), || false),
            Masks::On
        );
        assert_eq!(masks_from(|_| None, || true), Masks::On);
    }
}
