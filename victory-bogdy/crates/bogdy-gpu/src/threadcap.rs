//! `BOGDY_THREAD_CAP`: a common limit for the engine's worker pools by the
//! PC's physical cores (V2.5, off by default).
//!
//! The pools are sized one by one: DirectStorage decompression (12 on a
//! 6C/12T PC), pipeline workers (12 while the title is held), subrender
//! recording (6), list translators (6), with the title's own threads over
//! them. Together they can be several times the physical cores, which may
//! show as uneven frame times; this is a hypothesis to measure, not a finding.
//!
//! - Unset, `0`, `off`: nothing changes. Every pool keeps the size it had.
//! - `1`, `on`, `true`, `yes`: each pool the engine sizes by itself is held
//!   to the physical cores (at least 2).
//! - A number from 2 to 64: each such pool is held to that many.
//! - V3.0 `auto`: as `1`, but only on a PC of six physical cores or fewer.
//!   Unset, the aggressive CPU profile (`BOGDY_CPU_PROFILE=aggressive`,
//!   candidate B) reads it as `auto`; the safe one (candidate A) as off.
//!
//! A pool whose own variable is set (`BOGDY_DSTORAGE_WORKERS`,
//! `BOGDY_PIPELINE_WORKERS`, `BOGDY_THIN_THREADS`, `BOGDY_SUBRENDER_WORKERS`)
//! keeps that count: what the user asks for is not capped. Whether or not
//! the cap is on, each pool says how many threads it has when it starts
//! ([`report`]).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

/// The most threads a pool may be given by number (`BOGDY_THREAD_CAP=<n>`).
const MOST: usize = 64;

/// Physical cores of the PC (logical processors of the current group over
/// two when the host does not say).
pub fn physical_cores() -> usize {
    static CORES: OnceLock<usize> = OnceLock::new();
    *CORES.get_or_init(|| {
        let logical = std::thread::available_parallelism().map_or(4, |n| n.get());
        host_cores().filter(|&n| n >= 1).unwrap_or_else(|| (logical / 2).max(1))
    })
}

/// One `SYSTEM_LOGICAL_PROCESSOR_INFORMATION`: the processors' mask, what the
/// entry describes (0: a core), and 16 bytes of what it says.
#[repr(C)]
#[derive(Clone, Copy)]
struct LogicalProcessor {
    mask: usize,
    relationship: u32,
    rest: [u64; 2],
}

/// `RelationProcessorCore`.
const CORE: u32 = 0;

fn host_cores() -> Option<usize> {
    unsafe extern "system" {
        fn GetLogicalProcessorInformation(buffer: *mut LogicalProcessor, length: *mut u32) -> i32;
    }
    let size = size_of::<LogicalProcessor>();
    let mut length = 0u32;
    // SAFETY: a null buffer with a zero length asks for the size needed.
    unsafe { GetLogicalProcessorInformation(std::ptr::null_mut(), &mut length) };
    if length == 0 || length as usize % size != 0 {
        return None;
    }
    let mut entries = vec![LogicalProcessor { mask: 0, relationship: u32::MAX, rest: [0; 2] }; length as usize / size];
    // SAFETY: the buffer holds `length` bytes of entries, as asked for.
    if unsafe { GetLogicalProcessorInformation(entries.as_mut_ptr(), &mut length) } == 0 {
        return None;
    }
    let told = (length as usize / size).min(entries.len());
    Some(count_cores(entries[..told].iter().map(|e| e.relationship)))
}

/// How many of the entries describe a core.
fn count_cores(relationships: impl Iterator<Item = u32>) -> usize {
    relationships.filter(|&r| r == CORE).count()
}

/// V3.0 (T2): the most physical cores a PC may have for `BOGDY_THREAD_CAP=auto`
/// to hold its pools (a 6C/12T processor such as the Ryzen 5 3600X).
const AUTO_MOST_CORES: usize = 6;

/// What `BOGDY_THREAD_CAP` asks for, given the PC's physical cores: `None`
/// for no cap. V3.0: `auto` holds the pools to the physical cores only on a
/// PC of [`AUTO_MOST_CORES`] cores or fewer (none on a larger one).
fn parse_cap(value: Option<&str>, physical: usize) -> Option<usize> {
    let v = value?.trim();
    if v.eq_ignore_ascii_case("auto") {
        return (physical <= AUTO_MOST_CORES).then_some(physical.max(2));
    }
    if crate::perf_flags::opt_in(Some(v)) {
        return Some(physical.max(2));
    }
    v.parse::<usize>().ok().filter(|n| (2..=MOST).contains(n))
}

/// The value `BOGDY_THREAD_CAP` is read as: its own where set; unset, `auto`
/// at the aggressive level (the default since the V3.0 final), else none
/// (`BOGDY_CPU_PROFILE=safe`: no cap, as before).
fn cap_value(own: Option<String>, aggressive: bool) -> Option<String> {
    own.or_else(|| aggressive.then(|| "auto".to_owned()))
}

/// The cap on the pools the engine sizes by itself, if one is asked for.
pub fn pool_cap() -> Option<usize> {
    static CAP: OnceLock<Option<usize>> = OnceLock::new();
    *CAP.get_or_init(|| {
        let own = std::env::var("BOGDY_THREAD_CAP").ok().filter(|v| !v.trim().is_empty());
        let by_profile = own.is_none() && crate::cpuprofile::aggressive();
        let value = cap_value(own, by_profile);
        let cap = parse_cap(value.as_deref(), physical_cores());
        match cap {
            Some(cap) => tracing::info!(
                cap,
                physical = physical_cores(),
                by_profile,
                "threads: pools are held to {cap} threads each (BOGDY_THREAD_CAP={}; auto: only on {AUTO_MOST_CORES} \
                 cores or fewer; the aggressive CPU profile sets auto when unset)",
                value.as_deref().unwrap_or("")
            ),
            None => tracing::info!(
                physical = physical_cores(),
                by_profile,
                "threads: no cap on the pools (BOGDY_THREAD_CAP is off, or auto on more than {AUTO_MOST_CORES} cores)"
            ),
        }
        cap
    })
}

/// `size` held to the cap, if there is one.
pub fn cap(size: usize) -> usize {
    cap_with(size, pool_cap(), 1)
}

/// `size` held to the cap, if there is one, but not under `least`.
pub fn cap_at_least(size: usize, least: usize) -> usize {
    cap_with(size, pool_cap(), least)
}

fn cap_with(size: usize, cap: Option<usize>, least: usize) -> usize {
    match cap {
        Some(cap) => size.min(cap.max(least)),
        None => size,
    }
}

/// Threads said so far, over all pools.
static REPORTED: AtomicUsize = AtomicUsize::new(0);

/// Says in the log how many threads `pool` has, and with them all that have
/// said so far, against the PC's cores. Always, whether the cap is on or not.
pub fn report(pool: &str, threads: usize) {
    let total = REPORTED.fetch_add(threads, Ordering::Relaxed) + threads;
    tracing::info!(
        pool,
        threads,
        total_so_far = total,
        physical_cores = physical_cores(),
        logical = std::thread::available_parallelism().map_or(0, |n| n.get()),
        cap = ?pool_cap(),
        "threads: a pool of the engine started"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cap_is_off_unless_asked_for() {
        assert_eq!(parse_cap(None, 6), None);
        for v in ["", "0", "off", "false", "no", "x", "-1", "65", "1000"] {
            assert_eq!(parse_cap(Some(v), 6), None, "{v:?}");
        }
    }

    #[test]
    fn on_means_the_physical_cores_and_a_number_means_that_many() {
        for v in ["1", "on", "ON", "true", " yes "] {
            assert_eq!(parse_cap(Some(v), 6), Some(6), "{v:?}");
        }
        // Never under two threads, whatever the host says.
        assert_eq!(parse_cap(Some("on"), 1), Some(2));
        assert_eq!(parse_cap(Some("2"), 6), Some(2));
        assert_eq!(parse_cap(Some(" 8 "), 6), Some(8));
        assert_eq!(parse_cap(Some("64"), 6), Some(64));
    }

    /// V3.0 (T2): `auto` holds the pools only on six cores or fewer; the
    /// aggressive profile reads an unset cap as `auto`, a set one as it is.
    #[test]
    fn auto_caps_only_small_processors_and_the_profile_only_fills_an_unset_cap() {
        assert_eq!(parse_cap(Some("auto"), 6), Some(6), "a 6C/12T PC: its six cores");
        assert_eq!(parse_cap(Some(" AUTO "), 4), Some(4));
        assert_eq!(parse_cap(Some("auto"), 1), Some(2), "never under two");
        assert_eq!(parse_cap(Some("auto"), 8), None, "an 8-core PC keeps its pools");
        assert_eq!(parse_cap(Some("auto"), 16), None);
        assert_eq!(cap_value(None, false), None, "safe profile: no cap, as before");
        assert_eq!(cap_value(None, true).as_deref(), Some("auto"));
        assert_eq!(cap_value(Some("0".into()), true).as_deref(), Some("0"), "a set cap wins over the profile");
        assert_eq!(parse_cap(cap_value(Some("0".into()), true).as_deref(), 6), None);
        assert_eq!(parse_cap(cap_value(Some("8".into()), false).as_deref(), 6), Some(8));
        // The pools of a 6C/12T PC under `auto`: decompression 12 -> 6, pipelines 12 -> 6,
        // translators (6) and subrender (floor 6) as they were.
        let cap = parse_cap(Some("auto"), 6);
        assert_eq!(cap_with(12, cap, 1), 6);
        assert_eq!(cap_with(6, cap, 2), 6);
        assert_eq!(cap_with(6, cap, 6), 6);
    }

    #[test]
    fn a_pool_is_held_to_the_cap_but_never_grown_by_it() {
        assert_eq!(cap_with(12, None, 1), 12, "no cap leaves the pool as it was");
        assert_eq!(cap_with(12, Some(6), 1), 6);
        assert_eq!(cap_with(4, Some(6), 1), 4);
        // A pool with a floor (the recording threads' 6) keeps it.
        assert_eq!(cap_with(8, Some(4), 6), 6);
        assert_eq!(cap_with(5, Some(4), 6), 5);
    }

    #[test]
    fn only_core_entries_are_counted() {
        // A 6-core PC lists its cores, caches (2), packages (3) and NUMA nodes (1).
        let listed = [0, 0, 2, 0, 0, 3, 2, 0, 0, 1];
        assert_eq!(count_cores(listed.into_iter()), 6);
        assert_eq!(count_cores(std::iter::empty()), 0);
    }

    #[test]
    fn the_host_reports_at_least_one_core() {
        assert!(physical_cores() >= 1);
    }

    #[test]
    fn the_cap_is_auto_in_a_process_without_the_variable() {
        // The cases above cover the values; here only the default of the reader: since the V3.0 final the
        // aggressive CPU profile is the default, so an unset cap reads as `auto` (a cap only on few cores).
        if std::env::var_os("BOGDY_THREAD_CAP").is_none() && std::env::var_os("BOGDY_CPU_PROFILE").is_none() {
            let expected = parse_cap(Some("auto"), physical_cores());
            assert_eq!(pool_cap(), expected);
            assert_eq!(cap(12), cap_with(12, expected, 1));
        }
    }
}
