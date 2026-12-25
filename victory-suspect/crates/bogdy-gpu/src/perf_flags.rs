//! Environment-variable feature flags for GPU CPU-overhead optimizations.
//! Optimizations default to ON; set `<FLAG>=0` or `<FLAG>=off` to
//! disable them for A/B testing without rebuilding. Switches read with
//! [`opt_in`] are the opposite: OFF unless asked for.

use std::sync::OnceLock;

#[inline]
pub(crate) fn env_bool(cell: &OnceLock<bool>, var: &str, label: &str) -> bool {
    *cell.get_or_init(|| {
        let on = flag_on(std::env::var_os(var).as_deref());
        tracing::info!(on, "perf: {label} ({var})");
        on
    })
}

/// [`flag_on`] of the environment variable `var`, not said in the log: for a
/// switch its caller says with others in one line.
pub(crate) fn default_on(var: &str) -> bool {
    flag_on(std::env::var_os(var).as_deref())
}

/// Whether a flag's value leaves its optimization on: unset, or anything but
/// `0` / `off`. The value is trimmed first: `set SUSPECT_UPLOAD_ARENA_SHARED=0 ` in a
/// `.cmd` keeps the space, and the switch must still turn the path off.
fn flag_on(value: Option<&std::ffi::OsStr>) -> bool {
    value
        .and_then(|v| v.to_str())
        .map(str::trim)
        .is_none_or(|v| v != "0" && !v.eq_ignore_ascii_case("off"))
}

/// Whether an opt-in switch is asked for: only `1`, `on`, `true` or `yes`
/// (trimmed, any case). Unset, empty, `0`, `off` and anything else leave the
/// switch OFF: the opposite default of [`flag_on`], for performance and memory
/// work that is not measured yet.
pub(crate) fn opt_in(value: Option<&str>) -> bool {
    value.map(str::trim).is_some_and(|v| {
        v == "1" || v.eq_ignore_ascii_case("on") || v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("yes")
    })
}

/// A memory switch read once and said in the log: [`opt_in`] of `var`.
pub(crate) fn env_opt_in(cell: &OnceLock<bool>, var: &str, label: &str) -> bool {
    *cell.get_or_init(|| {
        let on = opt_in_env(var);
        tracing::info!(on, "memory: {label} ({var})");
        on
    })
}

/// [`opt_in`] of the environment variable `var`.
pub(crate) fn opt_in_env(var: &str) -> bool {
    opt_in(std::env::var(var).ok().as_deref())
}

/// Texture events' upload arenas (`crate::texevents`): one thread makes the
/// next arena while the others wait for it, arenas made and not needed are
/// kept as spares, and the next is made in the background while the current
/// one is in use (`SUSPECT_UPLOAD_ARENA_SHARED`, default on). Off: every
/// thread short of room makes an arena of its own and all but one are let go.
#[inline]
pub(crate) fn upload_arena_shared() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool(&ON, "SUSPECT_UPLOAD_ARENA_SHARED", "shared texture upload arenas")
}

/// Heaps of placed buffers (`crate::heaps`): one thread at a time makes a
/// heap of a kind and the others short of room wait for it; upload heaps are
/// made ahead in the background when their room runs low
/// (`SUSPECT_HEAP_GROW_ONE`, default on).
#[inline]
pub(crate) fn heap_grow_one() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool(
        &ON,
        "SUSPECT_HEAP_GROW_ONE",
        "one heap creation per kind at a time, upload heaps ahead",
    )
}

/// Read-only title textures committed not resident and made resident by the
/// paging queue, the host queues waiting for it (`crate::residency`,
/// `SUSPECT_ASYNC_RESIDENT`, default on).
#[inline]
pub(crate) fn async_resident() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool(&ON, "SUSPECT_ASYNC_RESIDENT", "asynchronous residency of new read-only textures")
}

/// Refill spares in the background once a quarter of the arena is used.
#[inline]
pub(crate) fn upload_arena_ahead() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool(&ON, "SUSPECT_UPLOAD_ARENA_AHEAD", "background texture upload arena refill")
}

/// A root view the title never set or whose address has no host copy, and the
/// tables of a view heap that is not set, read zeros instead of being left
/// unbound (`SUSPECT_ZERO_UNSET_VIEWS`, opt-in, default off; a view left unbound is
/// undefined on the host). Off: as before.
#[inline]
pub(crate) fn zero_unset_views() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = opt_in_env("SUSPECT_ZERO_UNSET_VIEWS");
        tracing::info!(on, "perf: zeros for root views and heap tables left unset (SUSPECT_ZERO_UNSET_VIEWS, opt-in)");
        on
    })
}

/// A vertex or index buffer view longer than its host copy is cut to the
/// bytes the copy has from the view's address (`SUSPECT_CUT_INPUT_VIEWS`, opt-in,
/// default off; a longer view is invalid on the host). A valid view is not changed.
#[inline]
pub(crate) fn cut_input_views() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = opt_in_env("SUSPECT_CUT_INPUT_VIEWS");
        tracing::info!(on, "perf: vertex and index views cut to their host copy (SUSPECT_CUT_INPUT_VIEWS, opt-in)");
        on
    })
}

/// The indirect dispatches of the programs that can ask more than 65,535
/// groups in one dimension run in as many parts as the largest picture can
/// fill, one part being the title's record as it made it, with no clamp and no
/// wait for one (`crate::indirect::parts_of`), in place of four always
/// (`SUSPECT_SMART_SPLIT`, opt-in, default off). From Mandy 1ea657128, after
/// LARP More Better's `LARP_SMART_SPLIT` (NOTICE.md).
#[inline]
pub(crate) fn smart_split() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = opt_in_env("SUSPECT_SMART_SPLIT");
        tracing::info!(
            on,
            "perf: large indirect dispatches in as many parts as the largest picture fills, one as the title made it \
             (SUSPECT_SMART_SPLIT, opt-in; off: four parts always)"
        );
        on
    })
}

/// Retain bounded upload capacity across bursts, subject to memory pressure.
#[inline]
pub(crate) fn upload_heap_retain() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool(&ON, "SUSPECT_UPLOAD_HEAP_RETAIN", "bounded upload heap reserve")
}

#[cfg(test)]
mod tests {
    use super::{flag_on, opt_in};
    use std::ffi::OsStr;

    #[test]
    fn the_view_switches_are_off_until_asked_for() {
        // SUSPECT_ZERO_UNSET_VIEWS and SUSPECT_CUT_INPUT_VIEWS read with opt_in_env.
        assert!(!opt_in(None));
        assert!(!opt_in(Some("")));
        assert!(!opt_in(Some("off")));
        assert!(opt_in(Some("1")));
        assert!(opt_in(Some(" on ")));
        assert!(flag_on(None));
    }

    #[test]
    fn opt_in_switches_are_off_unless_asked_for() {
        assert!(!opt_in(None));
        for v in ["", " ", "0", "off", "false", "no", "2", "all", "x"] {
            assert!(!opt_in(Some(v)), "{v:?} must leave an opt-in switch off");
        }
        for v in ["1", " 1 ", "on", "ON", "true", "True", "yes", "\ton\r\n"] {
            assert!(opt_in(Some(v)), "{v:?} must turn an opt-in switch on");
        }
        // The two readers disagree on an unset variable: that is the point.
        assert!(flag_on(None) && !opt_in(None));
    }

    #[test]
    fn unset_or_other_values_leave_the_optimization_on() {
        assert!(flag_on(None));
        assert!(flag_on(Some(OsStr::new("1"))));
        assert!(flag_on(Some(OsStr::new("on"))));
        assert!(flag_on(Some(OsStr::new(""))));
    }

    #[test]
    fn zero_or_off_turn_it_off_even_with_spaces() {
        for v in ["0", "off", "OFF", "Off", "0 ", " 0", "off ", "\t0\r\n"] {
            assert!(!flag_on(Some(OsStr::new(v))), "{v:?} should turn the flag off");
        }
    }
}
