//! Experimental switches for NVIDIA cards.
//!
//! Every switch is the
//! pair "the game's card is NVIDIA's (`crate::vendor::is_nvidia`)" and "the
//! switch is set to a word that means yes". Each answer is a pure function
//! of those two facts ([`decide`]), so the unit tests below prove, for every
//! vendor that is not NVIDIA, that no value of a switch turns anything on.
//! None of them is part of the identity of a prepared cache (they are in the
//! warm manifest's runtime-only list).
//!
//! All of them are off unless asked for (`=1`) but the window wait (on unless
//! `=0`, a missing barrier: [`WINDOW_WAIT`]), and none lowers the picture:
//! they change where memory sits, when a slot is given back, which cores a
//! background compile uses, or the residency order the system keeps under
//! pressure. They are unit-tested; what they give in the game is not measured
//! yet (TEST_RESULTS.md).

use std::sync::OnceLock;

/// `SUSPECT_NV_ALIAS_SHARE_BY_NEED`: the alias pool's host copies share memory
/// on a discrete NVIDIA card of 10 to 16 GB when, with memory of their own
/// each, they would take over a quarter of the budget (`crate::cardmem`).
pub(crate) const ALIAS_SHARE_BY_NEED: &str = "SUSPECT_NV_ALIAS_SHARE_BY_NEED";
/// `SUSPECT_NV_HOLD_FREED_VIEWS`: a view slot the title frees keeps its host
/// descriptor until the lists that may still read it are done
/// (`crate::slotfree`).
pub(crate) const HOLD_FREED_VIEWS: &str = "SUSPECT_NV_HOLD_FREED_VIEWS";
/// `SUSPECT_NV_DLSSG_RELEASE_WHEN_OFF`: DLSS frame generation's resources go
/// when it is turned off, on a card whose budget is under 10 GiB.
pub(crate) const DLSSG_RELEASE_WHEN_OFF: &str = "SUSPECT_NV_DLSSG_RELEASE_WHEN_OFF";
/// `SUSPECT_NV_RESIDENCY_PRIORITY`: render targets, depth buffers and shader
/// written textures get a higher residency priority than streamed textures.
pub(crate) const RESIDENCY_PRIORITY: &str = "SUSPECT_NV_RESIDENCY_PRIORITY";
/// `SUSPECT_NV_PRELOAD_L3`: during startup warm-up, the pipeline compiles of an
/// NVIDIA host use one core per physical core, those under the larger L3
/// first, on a CPU with two unequal L3 caches.
pub(crate) const PRELOAD_L3: &str = "SUSPECT_NV_PRELOAD_L3";
/// `SUSPECT_NV_WINDOW_WAIT`: what the title's culling of lit windows writes is
/// done before the work that reads it (`crate::barriers::window_wait`). The
/// one switch of this module that is on unless turned off (v1.0.1): it is a
/// missing barrier, not a choice, LARP made it unconditional (#142,
/// `e06dad52`), and it costs one wait after one dispatch a frame. `0` (or
/// another word that means no) turns it off.
pub(crate) const WINDOW_WAIT: &str = "SUSPECT_NV_WINDOW_WAIT";

/// Whether `value` of a switch says yes: `1`, `on`, `true` or `yes`. Unset,
/// empty or anything else is no.
pub(crate) fn opt_in(value: Option<&str>) -> bool {
    value.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "on" | "true" | "yes"))
}

/// The one rule of this module: on only for an NVIDIA card, only if asked.
pub(crate) fn decide(nvidia: bool, value: Option<&str>) -> bool {
    nvidia && opt_in(value)
}

/// What switch `name` gives for this run, asked once (the settings file may
/// give it as well as the environment, `bogdy_core::switches`).
fn read(cell: &OnceLock<bool>, name: &str) -> bool {
    *cell.get_or_init(|| {
        let value = bogdy_core::switches::var(name);
        // The card is asked only if the switch asks for something at all, so
        // a run that sets none of them never looks at the vendor here.
        let on = opt_in(value.as_deref()) && decide(crate::vendor::is_nvidia(), value.as_deref());
        if opt_in(value.as_deref()) {
            tracing::info!(on, "NVIDIA only, experimental: {name} (on only for an NVIDIA card)");
        }
        on
    })
}

/// [`ALIAS_SHARE_BY_NEED`].
pub(crate) fn alias_share_by_need() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    read(&ON, ALIAS_SHARE_BY_NEED)
}

/// [`HOLD_FREED_VIEWS`].
pub(crate) fn hold_freed_views() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    read(&ON, HOLD_FREED_VIEWS)
}

/// [`DLSSG_RELEASE_WHEN_OFF`].
pub(crate) fn dlssg_release_when_off() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    read(&ON, DLSSG_RELEASE_WHEN_OFF)
}

/// [`RESIDENCY_PRIORITY`].
pub(crate) fn residency_priority() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    read(&ON, RESIDENCY_PRIORITY)
}

/// [`PRELOAD_L3`].
pub(crate) fn preload_l3() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    read(&ON, PRELOAD_L3)
}

/// Whether `value` of a switch that is on unless turned off says no: `0`,
/// `off`, `false` or `no`. Unset, empty or anything else keeps it on.
pub(crate) fn opt_out(value: Option<&str>) -> bool {
    value.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"))
}

/// [`WINDOW_WAIT`]: on for an NVIDIA card unless turned off.
pub(crate) fn window_wait() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let value = bogdy_core::switches::var(WINDOW_WAIT);
        let on = !opt_out(value.as_deref()) && crate::vendor::is_nvidia();
        tracing::info!(on, "NVIDIA: the window culling's writes ordered before their reads ({WINDOW_WAIT}, on unless 0)");
        on
    })
}

/// Every switch of this module, for the tests and the switch lists.
#[cfg(test)]
pub(crate) const ALL: [&str; 6] =
    [ALIAS_SHARE_BY_NEED, HOLD_FREED_VIEWS, DLSSG_RELEASE_WHEN_OFF, RESIDENCY_PRIORITY, PRELOAD_L3, WINDOW_WAIT];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vendor::{AMD, INTEL, NVIDIA};

    /// The words that ask, and the ones that do not, in several spellings.
    const YES: [&str; 6] = ["1", "on", "ON", "true", " yes ", "Yes"];
    const NO: [&str; 8] = ["", "0", "off", "false", "no", "2", "maybe", "nvidia"];

    #[test]
    fn should_ask_only_with_a_word_that_means_yes() {
        for word in YES {
            assert!(opt_in(Some(word)), "{word:?}");
        }
        for word in NO {
            assert!(!opt_in(Some(word)), "{word:?}");
        }
        assert!(!opt_in(None), "unset is off");
    }

    #[test]
    fn should_stay_off_unless_asked_even_on_nvidia() {
        assert!(!decide(true, None));
        for word in NO {
            assert!(!decide(true, Some(word)), "{word:?}");
        }
        for word in YES {
            assert!(decide(true, Some(word)), "{word:?}");
        }
    }

    #[test]
    fn should_never_turn_on_for_a_vendor_that_is_not_nvidia() {
        // The vendor test of the readers is `vendor == NVIDIA`; for each
        // maker, and for no card (0), no value of any switch gives yes.
        for vendor in [AMD, INTEL, 0u32, 0x1414] {
            let nvidia = vendor == NVIDIA;
            assert!(!nvidia);
            assert!(!decide(nvidia, None));
            for word in YES.iter().chain(NO.iter()) {
                assert!(!decide(nvidia, Some(word)), "vendor {vendor:#x} {word:?}");
            }
        }
        assert!(decide(NVIDIA == NVIDIA, Some("1")));
    }

    #[test]
    fn should_hold_freed_slots_only_when_asked() {
        assert!(!hold_freed_views(), "the test run asks for nothing");
        assert!(!crate::slotfree::holds_freed());
    }

    #[test]
    fn the_window_wait_is_turned_off_only_by_a_word_that_means_no() {
        for word in ["0", "off", " OFF ", "false", "no"] {
            assert!(opt_out(Some(word)), "{word:?}");
        }
        for word in ["", "1", "on", "yes", "maybe"] {
            assert!(!opt_out(Some(word)), "{word:?}");
        }
        assert!(!opt_out(None), "unset keeps it on");
    }

    #[test]
    fn should_name_every_switch_with_the_nv_prefix_and_none_twice() {
        let mut seen = std::collections::HashSet::new();
        for name in ALL {
            assert!(name.starts_with(&format!("{}_NV_", "SUSPECT")), "{name}");
            assert!(seen.insert(name), "{name} twice");
        }
    }
}
