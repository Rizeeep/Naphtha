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

/// Whether a flag's value leaves its optimization on: unset, or anything but
/// `0` / `off`. The value is trimmed first: `set BOGDY_UPLOAD_ARENA_SHARED=0 ` in a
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

/// Whether a default-on switch is turned off: only `0`, `off`, `false` or
/// `no` (trimmed, any case). Unset, empty and anything else leave it ON: the
/// opposite of [`opt_in`], for work measured and made the default.
pub(crate) fn opt_out(value: Option<&str>) -> bool {
    value.map(str::trim).is_some_and(|v| {
        v == "0" || v.eq_ignore_ascii_case("off") || v.eq_ignore_ascii_case("false") || v.eq_ignore_ascii_case("no")
    })
}

/// [`opt_in`] of the environment variable `var`.
pub(crate) fn opt_in_env(var: &str) -> bool {
    opt_in(std::env::var(var).ok().as_deref())
}

/// A switch that is on by itself only on a small AMD card: `0` / `off` turn it
/// off, `1` / `on` turn it on whatever the card, anything else (unset) follows
/// `auto` (the card's own answer). The value is trimmed.
pub(crate) fn flag_auto(value: Option<&std::ffi::OsStr>, auto: bool) -> bool {
    match value.and_then(|v| v.to_str()).map(str::trim) {
        Some(v) if v == "0" || v.eq_ignore_ascii_case("off") => false,
        Some(v) if v == "1" || v.eq_ignore_ascii_case("on") => true,
        _ => auto,
    }
}

/// The most dedicated video memory a card has to count as small for the
/// memory switches that are on by themselves there (8 GiB).
pub(crate) const SMALL_CARD_MOST: u64 = 8 << 30;

/// Whether a host adapter is AMD's with `dedicated` bytes of its own memory
/// (0: unknown, not small) at most [`SMALL_CARD_MOST`].
pub(crate) fn small_amd(is_amd: bool, dedicated: u64) -> bool {
    is_amd && dedicated != 0 && dedicated <= SMALL_CARD_MOST
}

/// Whether the host is a small AMD card ([`small_amd`]). False before the host exists.
pub(crate) fn small_amd_host() -> bool {
    crate::host::host().is_some_and(|h| small_amd(h.is_amd(), h.adapter_memory()))
}

/// A memory switch read once: `var` per [`flag_auto`], automatic on a small AMD card.
pub(crate) fn env_small_card(cell: &OnceLock<bool>, var: &str, label: &str) -> bool {
    if let Some(on) = cell.get() {
        return *on;
    }
    // Not kept while the host does not exist yet: the card is not known.
    let value = std::env::var_os(var);
    let explicit = value.as_deref().and_then(|v| v.to_str()).map(str::trim).is_some_and(|v| {
        v == "0" || v == "1" || v.eq_ignore_ascii_case("on") || v.eq_ignore_ascii_case("off")
    });
    if !explicit && crate::host::host().is_none() {
        return false;
    }
    *cell.get_or_init(|| {
        let on = flag_auto(value.as_deref(), small_amd_host());
        tracing::info!(on, "memory: {label} ({var}; by itself on an AMD card of 8 GiB or less)");
        on
    })
}

/// V2.6, AMD only, opt-in: `BOGDY_AMD_VRAM_LEAN=1` on an AMD card of more than
/// 8 GiB gives it the small cards' memory layout where no variable of its own
/// says otherwise: the alias pool's host copies share pages
/// (`BOGDY_ALIAS_SHARE`), card buffer heaps of 64 MiB (`BOGDY_CARD_HEAP_MB`)
/// and texture blocks of 64 MiB (`BOGDY_TEX_BLOCK_MB`). The same picture:
/// only where the memory lies changes.
pub(crate) const AMD_VRAM_LEAN_VAR: &str = "BOGDY_AMD_VRAM_LEAN";

/// [`AMD_VRAM_LEAN_VAR`]'s rule: asked for, an AMD card, and more than 8 GiB
/// (a card of 8 GiB or less already has the layout; 0: unknown, never).
pub(crate) fn amd_vram_lean_for(value: Option<&str>, is_amd: bool, dedicated: u64) -> bool {
    is_amd && dedicated > SMALL_CARD_MOST && opt_in(value)
}

/// [`amd_vram_lean_for`] of this host (false before the host exists).
pub(crate) fn amd_vram_lean() -> bool {
    amd_vram_lean_known().unwrap_or(false)
}

/// [`amd_vram_lean_for`] of this host, kept for the run once the host
/// exists; `None` before (not known yet: a caller that keeps its own answer
/// must not keep one made from it).
pub(crate) fn amd_vram_lean_known() -> Option<bool> {
    static ON: OnceLock<bool> = OnceLock::new();
    if let Some(on) = ON.get() {
        return Some(*on);
    }
    let host = crate::host::host()?;
    Some(*ON.get_or_init(|| {
        let value = bogdy_core::switches::var(AMD_VRAM_LEAN_VAR);
        let on = amd_vram_lean_for(value.as_deref(), host.is_amd(), host.adapter_memory());
        tracing::info!(on, "memory: lean layout on a large AMD card ({AMD_VRAM_LEAN_VAR}, opt-in)");
        on
    }))
}

/// V2.6, AMD only, opt-in: `BOGDY_PREMAKE_HEAPS=N` makes N empty card buffer
/// heaps (one at a time, on a thread of its own, from the first second the
/// host exists) so that the first frames of the world find them made instead
/// of asking the driver for 128 MiB at a time while the title waits for its
/// lists. `1`/`on`/`true`/`yes`: [`PREMAKE_DEFAULT`]; a number: that many, at
/// most [`PREMAKE_MOST`]; anything else, none.
pub(crate) const PREMAKE_HEAPS_VAR: &str = "BOGDY_PREMAKE_HEAPS";
const PREMAKE_DEFAULT: usize = 4;
const PREMAKE_MOST: usize = 8;
/// Only a card with at least this much memory of its own makes them: a card
/// sold as 12 GB. Windows reports less than 12 GiB for some of them (DXGI's
/// `DedicatedVideoMemory` less what the firmware keeps: an RX 6750 XT says
/// 12,242 MiB), so the floor is 12 GiB less 192 MiB (12,096 MiB). Cards sold
/// as 8 or 10 GB (10,240 MiB and below) stay out, and so does anything else
/// under the floor, 12,000 MiB included.
const PREMAKE_CARD_LEAST: u64 = (12 << 30) - (192 << 20);

/// [`PREMAKE_HEAPS_VAR`]'s rule: how many heaps to make for `value`, on an AMD
/// card of `dedicated` bytes (0: unknown, none).
pub(crate) fn premake_heaps_for(value: Option<&str>, is_amd: bool, dedicated: u64) -> usize {
    if !is_amd || dedicated < PREMAKE_CARD_LEAST {
        return 0;
    }
    match value.map(str::trim) {
        Some(v) if opt_in(Some(v)) => PREMAKE_DEFAULT,
        Some(v) => v.parse::<usize>().map_or(0, |n| n.min(PREMAKE_MOST)),
        None => 0,
    }
}

/// A card heap size asked by the variable (`raw`), else by the lean layout
/// (`lean`: [`amd_vram_lean_known`]). `Err` while the answer cannot be kept
/// yet (no variable, the host not known).
pub(crate) fn card_heap_choice(raw: Option<&str>, lean: Option<bool>, parse: impl Fn(&str) -> Option<u64>) -> Result<Option<u64>, ()> {
    match (raw, lean) {
        (Some(r), _) => Ok(parse(r)),
        (None, Some(l)) => Ok(l.then_some(64 << 20)),
        (None, None) => Err(()),
    }
}

/// Texture events' upload arenas (`crate::texevents`): one thread makes the
/// next arena while the others wait for it, arenas made and not needed are
/// kept as spares, and the next is made in the background while the current
/// one is in use (`BOGDY_UPLOAD_ARENA_SHARED`, default on). Off: every
/// thread short of room makes an arena of its own and all but one are let go.
#[inline]
pub(crate) fn upload_arena_shared() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool(&ON, "BOGDY_UPLOAD_ARENA_SHARED", "shared texture upload arenas")
}

/// Heaps of placed buffers (`crate::heaps`): one thread at a time makes a
/// heap of a kind and the others short of room wait for it; upload heaps are
/// made ahead in the background when their room runs low
/// (`BOGDY_HEAP_GROW_ONE`, default on).
#[inline]
pub(crate) fn heap_grow_one() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool(
        &ON,
        "BOGDY_HEAP_GROW_ONE",
        "one heap creation per kind at a time, upload heaps ahead",
    )
}

/// Read-only title textures committed not resident and made resident by the
/// paging queue, the host queues waiting for it (`crate::residency`,
/// `BOGDY_ASYNC_RESIDENT`, default on).
#[inline]
pub(crate) fn async_resident() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool(&ON, "BOGDY_ASYNC_RESIDENT", "asynchronous residency of new read-only textures")
}

/// Refill spares in the background once a quarter of the arena is used.
#[inline]
pub(crate) fn upload_arena_ahead() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool(&ON, "BOGDY_UPLOAD_ARENA_AHEAD", "background texture upload arena refill")
}

/// A root view the title never set or whose address has no host copy, and the
/// tables of a view heap that is not set, read zeros instead of being left
/// unbound (`BOGDY_ZERO_UNSET_VIEWS`, opt-in, default off; a view left unbound is
/// undefined on the host). Off: as before.
#[inline]
pub(crate) fn zero_unset_views() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = opt_in_env("BOGDY_ZERO_UNSET_VIEWS");
        tracing::info!(on, "perf: zeros for root views and heap tables left unset (BOGDY_ZERO_UNSET_VIEWS, opt-in)");
        on
    })
}

/// A vertex or index buffer view longer than its host copy is cut to the
/// bytes the copy has from the view's address (`BOGDY_CUT_INPUT_VIEWS`, opt-in,
/// default off; a longer view is invalid on the host). A valid view is not changed.
#[inline]
pub(crate) fn cut_input_views() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = opt_in_env("BOGDY_CUT_INPUT_VIEWS");
        tracing::info!(on, "perf: vertex and index views cut to their host copy (BOGDY_CUT_INPUT_VIEWS, opt-in)");
        on
    })
}

/// Retain bounded upload capacity across bursts, subject to memory pressure.
#[inline]
pub(crate) fn upload_heap_retain() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool(&ON, "BOGDY_UPLOAD_HEAP_RETAIN", "bounded upload heap reserve")
}

#[cfg(test)]
mod tests {
    use super::{amd_vram_lean_for, card_heap_choice, flag_auto, flag_on, opt_in, opt_out, small_amd};
    use std::ffi::OsStr;

    #[test]
    fn lean_heap_is_not_kept_before_the_host_and_the_variable_wins() {
        let parse = |r: &str| (r == "128").then_some(128u64 << 20);
        assert_eq!(card_heap_choice(None, None, parse), Err(()), "unknown yet: nothing kept");
        assert_eq!(card_heap_choice(None, Some(true), parse), Ok(Some(64 << 20)));
        assert_eq!(card_heap_choice(None, Some(false), parse), Ok(None));
        assert_eq!(card_heap_choice(Some("128"), None, parse), Ok(Some(128 << 20)));
        assert_eq!(card_heap_choice(Some("128"), Some(true), parse), Ok(Some(128 << 20)));
    }

    #[test]
    fn premade_heaps_are_amd_on_12_gb_cards_or_more_and_opt_in_only() {
        use super::premake_heaps_for;
        assert_eq!(premake_heaps_for(None, true, 16 << 30), 0);
        assert_eq!(premake_heaps_for(Some(""), true, 16 << 30), 0);
        assert_eq!(premake_heaps_for(Some("0"), true, 16 << 30), 0);
        assert_eq!(premake_heaps_for(Some("junk"), true, 16 << 30), 0);
        assert_eq!(premake_heaps_for(Some("1"), true, 16 << 30), 4, "1 is the default count");
        assert_eq!(premake_heaps_for(Some(" ON "), true, 12 << 30), 4);
        assert_eq!(premake_heaps_for(Some("3"), true, 16 << 30), 3);
        assert_eq!(premake_heaps_for(Some("99"), true, 16 << 30), 8, "bounded");
        assert_eq!(premake_heaps_for(Some("4"), false, 16 << 30), 0, "never on NVIDIA or Intel");
        assert_eq!(premake_heaps_for(Some("4"), true, 8 << 30), 0, "not on a small card");
        assert_eq!(premake_heaps_for(Some("4"), true, 0), 0, "unknown memory: none");
        // 12 GB cards as Windows reports them (MiB of DedicatedVideoMemory).
        const MIB: u64 = 1 << 20;
        assert_eq!(premake_heaps_for(Some("4"), true, 12_242 * MIB), 4, "RX 6750 XT as reported");
        assert_eq!(premake_heaps_for(Some("4"), true, 12_272 * MIB), 4, "between the floor and 12 GiB");
        assert_eq!(premake_heaps_for(Some("4"), true, 12_096 * MIB), 4, "the floor itself");
        assert_eq!(premake_heaps_for(Some("4"), true, 12_095 * MIB), 0, "just under the floor");
        assert_eq!(premake_heaps_for(Some("4"), true, 12_000 * MIB), 0, "12,000 MiB: out");
        assert_eq!(premake_heaps_for(Some("4"), true, 11_776 * MIB), 0, "11.5 GiB: out");
        assert_eq!(premake_heaps_for(Some("4"), true, 10 << 30), 0, "10 GB card: out");
        assert_eq!(premake_heaps_for(None, true, 12_242 * MIB), 0, "still opt-in on a 12 GB card");
    }

    #[test]
    fn amd_vram_lean_is_amd_above_8_gib_and_opt_in_only() {
        assert!(amd_vram_lean_for(Some("1"), true, 16 << 30));
        assert!(amd_vram_lean_for(Some("on"), true, 12 << 30));
        assert!(!amd_vram_lean_for(None, true, 16 << 30));
        assert!(!amd_vram_lean_for(Some("0"), true, 16 << 30));
        assert!(!amd_vram_lean_for(Some("1"), false, 16 << 30), "never on NVIDIA or Intel");
        assert!(!amd_vram_lean_for(Some("1"), true, 8 << 30), "8 GiB already has the layout");
        assert!(!amd_vram_lean_for(Some("1"), true, 0));
    }

    #[test]
    fn the_view_switches_are_off_until_asked_for() {
        // BOGDY_ZERO_UNSET_VIEWS and BOGDY_CUT_INPUT_VIEWS read with opt_in_env.
        assert!(!opt_in(None));
        assert!(!opt_in(Some("")));
        assert!(!opt_in(Some("off")));
        assert!(opt_in(Some("1")));
        assert!(opt_in(Some(" on ")));
        assert!(flag_on(None));
    }

    #[test]
    fn small_card_switches_follow_the_card_unless_told() {
        for auto in [false, true] {
            assert!(!flag_auto(Some(OsStr::new("0")), auto));
            assert!(!flag_auto(Some(OsStr::new(" off ")), auto));
            assert!(flag_auto(Some(OsStr::new("1")), auto));
            assert!(flag_auto(Some(OsStr::new("ON")), auto));
            assert_eq!(flag_auto(None, auto), auto);
            assert_eq!(flag_auto(Some(OsStr::new("")), auto), auto);
        }
    }

    #[test]
    fn only_an_amd_card_of_8_gib_or_less_is_small() {
        assert!(small_amd(true, 8 << 30));
        assert!(small_amd(true, (8 << 30) - (16 << 20)));
        assert!(!small_amd(true, (8 << 30) + 1));
        assert!(!small_amd(true, 0));
        assert!(!small_amd(false, 4 << 30));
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
    fn opt_out_switches_are_on_unless_turned_off() {
        for v in ["0", " 0 ", "off", "OFF", "false", "False", "no", "\tno\r\n"] {
            assert!(opt_out(Some(v)), "{v:?} must turn a default-on switch off");
        }
        assert!(!opt_out(None));
        for v in ["", " ", "1", "on", "true", "yes", "2", "x"] {
            assert!(!opt_out(Some(v)), "{v:?} must leave a default-on switch on");
        }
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
