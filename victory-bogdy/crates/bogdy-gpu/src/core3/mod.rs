//! V3.0 (T8): the new memory core of the card.
//!
//! One owner of the card's memory decisions in place of the twelve switches
//! of V2.x that each patched the effect of the one before (the audit of
//! 19-12, `AUDIT-VRAM-TEXTURAS.md` section 3):
//! - **One budget** ([`budget`]): the system's budget (DXGI), less a margin
//!   and the room frame generation is still to take, gives a soft limit (the
//!   target every reader goes by: `crate::cardmem::Figures::target`) and a
//!   hard limit. What is a cache or free space of the layer's own heaps is
//!   not counted as "used" when the streaming pressure decides to thin
//!   textures: those are given up first.
//! - **The OS told and listened to** ([`osmem`]): a memory reservation
//!   (`IDXGIAdapter3::SetVideoMemoryReservation`) for what the frame cannot do
//!   without, and the trim notifications (`ID3D12Device15`), whose bytes the
//!   texture cache gives up.
//! - **A bounded texture cache** ([`residency`]): least recently used first,
//!   by idle time; what is idle for [`residency::COLD_MS`] goes first, a
//!   texture read again after a drop (or taken back from the cache) goes
//!   last, and nothing idle for less than [`residency::PROTECT_MS`] goes
//!   unless the card is past its hard limit. Drops happen only when the cache
//!   passes its one size (what the soft limit leaves), when a new texture did
//!   not fit in the heaps without making one past the limit, or when the OS
//!   asks to trim: never for a "reserve" that can never be reached.
//! - **Lifetimes by fence** ([`lifetime`]): what waits for a title list kept
//!   open and never submitted no longer holds the card's memory for ever, and
//!   is never freed early either: after [`lifetime::QUARANTINE_AFTER`]
//!   submissions, once the card has finished every submission started when
//!   it was decided, it is evicted (`ID3D12Device::Evict`: its memory goes,
//!   its address and contents stay); if that list is submitted after all,
//!   it is made resident again before the list runs.
//! - **Pipelines** (`BOGDY_CORE_V3_PIPELINES`, off by default): only the
//!   pipelines drawn in earlier runs are preloaded and kept (about 2 GB of
//!   the card's memory the driver holds for the rest); the rest are made when
//!   first drawn, from the driver's cache. V2.6 measured trees drawn worse
//!   with less retention, so it stays off until a run says otherwise.
//!
//! The core is experimental and off by default (V3.0 final): unset or
//! `BOGDY_CORE_V3=0` runs the V2.8 core whole, `1` runs this one.
//! Unit tests run the old core unless they ask for this one by its pure
//! functions (the old tests keep their numbers).

pub(crate) mod budget;
pub(crate) mod lifetime;
pub(crate) mod osmem;
pub(crate) mod residency;
pub(crate) mod status;

use std::sync::OnceLock;

/// A switch's value read as on/off: `1`/`on`/`true`/`yes` on, `0`/`off`/
/// `false`/`no` off, anything else (or unset) `default`.
pub(crate) fn parse_switch(raw: Option<&str>, default: bool) -> bool {
    match raw.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("1" | "on" | "true" | "yes") => true,
        Some("0" | "off" | "false" | "no") => false,
        _ => default,
    }
}

/// Whether the new core runs (`BOGDY_CORE_V3`, experimental). Off by default
/// since the V3.0 final: in play the V2.8 core measured better (the V3 core
/// held more of the card's memory and stuttered), so `1` asks for the new
/// one. Read once. The new core is tested by its pure parts.
pub(crate) const DEFAULT_ON: bool = false;

pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = parse_switch(bogdy_core::switches::var("BOGDY_CORE_V3").as_deref(), DEFAULT_ON);
        if !cfg!(test) {
            tracing::info!(
                on,
                "memory core V3: {} (BOGDY_CORE_V3, experimental; 1 = the V3 core, 0/unset = the V2.8 core)",
                if on {
                    "one budget, a bounded texture cache by idle time, drops only when something does not fit, \
                     lists never submitted evicted instead of held"
                } else {
                    "off, the V2.8 core runs"
                }
            );
        }
        on
    })
}

/// Whether only the pipelines drawn before are preloaded and kept
/// (`BOGDY_CORE_V3_PIPELINES`, off by default; only with the core on).
pub(crate) fn pipelines_lean() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = on() && parse_switch(bogdy_core::switches::var("BOGDY_CORE_V3_PIPELINES").as_deref(), false);
        if on {
            tracing::warn!(
                "memory core V3: only the pipelines drawn in earlier runs are preloaded and kept \
                 (BOGDY_CORE_V3_PIPELINES=1; the rest are made when first drawn: check trees and explosions)"
            );
        }
        on
    })
}

/// Whether what waits for a title list kept open too long is evicted
/// instead of held ([`lifetime`]; `BOGDY_CORE_V3_QUARANTINE`, on with the core).
pub(crate) fn quarantine_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| on() && parse_switch(bogdy_core::switches::var("BOGDY_CORE_V3_QUARANTINE").as_deref(), true))
}

/// The process clock in milliseconds since the first call (the texture
/// cache's idle times).
pub(crate) fn now_ms() -> u64 {
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_read_on_and_off_words_and_keep_the_default_otherwise() {
        for on in ["1", "on", " TRUE ", "yes"] {
            assert!(parse_switch(Some(on), false), "{on}");
        }
        for off in ["0", "off", "False", "no"] {
            assert!(!parse_switch(Some(off), true), "{off}");
        }
        assert!(parse_switch(None, true));
        assert!(!parse_switch(None, false));
        assert!(parse_switch(Some("maybe"), true));
    }

    #[test]
    fn should_run_the_old_core_in_unit_tests_unless_asked() {
        if std::env::var_os("BOGDY_CORE_V3").is_none() {
            assert!(!on());
            assert!(!pipelines_lean());
            assert!(!quarantine_on());
        }
    }
}
