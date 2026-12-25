//! V3.0 (T2, CPU): the level of the CPU work changes, `BOGDY_CPU_PROFILE`.
//!
//! - `aggressive` (unset, the default since the V3.0 final, measured best in
//!   play): the changes that move work between threads or size the pools
//!   differently are on as well as the safe ones. Each of them still has its
//!   own switch, and a set switch always wins over the profile
//!   (`1`/`on`/`true`/`yes` on, `0`/`off`/`false`/`no` off).
//! - `safe` (or `a`, `1`): only the changes that do the same work in less
//!   time are on (each with its own switch to turn it off).
//!
//! What each level holds is listed in `V30-T2-NOTES.md` at the root of the tree.

use std::sync::OnceLock;

/// What `BOGDY_CPU_PROFILE` says: false only for `safe` (or `a`, `1`);
/// unset, empty or anything else is the aggressive default.
pub(crate) fn aggressive_for(value: Option<&str>) -> bool {
    !value.map(str::trim).is_some_and(|v| v.eq_ignore_ascii_case("safe") || v.eq_ignore_ascii_case("a") || v == "1")
}

/// Whether the aggressive level is asked for (read once, logged once).
pub fn aggressive() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = aggressive_for(bogdy_core::switches::var("BOGDY_CPU_PROFILE").as_deref());
        tracing::info!(
            profile = if on { "aggressive" } else { "safe" },
            "cpu: profile of the CPU changes (BOGDY_CPU_PROFILE=safe|aggressive; a switch of its own always wins)"
        );
        on
    })
}

/// A switch of one change: its own value where set to on or off, else `profile`.
pub(crate) fn level_switch(value: Option<&str>, profile: bool) -> bool {
    match value.map(str::trim) {
        Some(v) if v == "1" || ["on", "true", "yes"].iter().any(|w| v.eq_ignore_ascii_case(w)) => true,
        Some(v) if v == "0" || ["off", "false", "no"].iter().any(|w| v.eq_ignore_ascii_case(w)) => false,
        _ => profile,
    }
}

/// A change of the aggressive level: on unless `BOGDY_CPU_PROFILE=safe` or
/// its own switch `var` says otherwise.
pub fn aggressive_switch(var: &str) -> bool {
    level_switch(bogdy_core::switches::var(var).as_deref(), aggressive())
}

/// A change of the safe level: on unless its own switch `var` turns it off.
pub fn safe_switch(var: &str) -> bool {
    level_switch(bogdy_core::switches::var(var).as_deref(), true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_be_aggressive_unless_safe_is_named() {
        for v in ["safe", " SAFE ", "a", "A", "1"] {
            assert!(!aggressive_for(Some(v)), "{v:?}");
        }
        for v in [None, Some(""), Some("aggressive"), Some(" AGGRESSIVE "), Some("b"), Some("B"), Some("2"), Some("x")] {
            assert!(aggressive_for(v), "{v:?}");
        }
    }

    #[test]
    fn should_let_a_set_switch_win_over_the_profile() {
        for profile in [false, true] {
            assert!(level_switch(Some("1"), profile));
            assert!(level_switch(Some(" on "), profile));
            assert!(!level_switch(Some("0"), profile));
            assert!(!level_switch(Some("OFF"), profile));
            assert_eq!(level_switch(None, profile), profile);
            assert_eq!(level_switch(Some(""), profile), profile);
            assert_eq!(level_switch(Some("junk"), profile), profile);
        }
    }
}
