//! V2.5, NVIDIA only, EXPERIMENTAL (`SUSPECT_NV_PRELOAD_L3=1`, off by default):
//! temporary placement of the pipeline workers during the startup warm-up, on
//! a CPU with two unequal L3 caches (a dual-chiplet X3D part).
//!
//! The title waits for the warm-up's compiles, so for those compiles the
//! workers take one logical processor per physical core, those under the
//! larger L3 first and the smaller L3's after, and give the mask back as soon
//! as each compile is done: pipelines a draw asked for, and every later job,
//! keep the placement they had. Nothing is placed on a host that is not
//! NVIDIA's (the compiles of an NVIDIA driver are the ones this was meant
//! for), under Wine, with a processor group count other than one, or with a
//! process that was started with a narrower mask or CPU sets. An empty plan
//! leaves every worker to the scheduler.
//!
//! The cores come from the thread placement (`bogdy-hle`'s `placement`),
//! which reads the CPU's topology once ([`set_preload_cores`]).

use std::cell::Cell;
use std::ptr::null_mut;
use std::sync::OnceLock;

use windows_sys::Win32::System::Threading::{
    GetActiveProcessorGroupCount, GetCurrentProcess, GetCurrentThread, GetProcessAffinityMask, GetProcessDefaultCpuSets,
    GetThreadSelectedCpuSets, SetThreadAffinityMask,
};

struct PreloadCores {
    system: usize,
    large: usize,
    small: usize,
}

static PRELOAD: OnceLock<PreloadCores> = OnceLock::new();

/// Whether `SUSPECT_NV_PRELOAD_L3` is on for this run: asked for, and the card
/// is NVIDIA's. `bogdy-hle` reads the CPU's topology only then.
pub fn preload_l3_wanted() -> bool {
    crate::nvonly::preload_l3()
}

/// The processors the preload workers may take: one logical processor per
/// physical core, `large` those under the larger L3, `small` the smaller's;
/// `system` is the process's mask at the start (a changed mask cancels the
/// placement). Called once, before any worker starts.
pub fn set_preload_cores(system: usize, large: usize, small: usize) {
    let _ = PRELOAD.set(PreloadCores { system, large, small });
}

fn take_bits(mut mask: usize, count: usize, out: &mut Vec<usize>) {
    for _ in 0..count {
        if mask == 0 {
            break;
        }
        let cpu = mask & mask.wrapping_neg();
        mask ^= cpu;
        out.push(cpu);
    }
}

/// One processor for each of `workers`: the larger L3's cores first, then
/// the smaller's. Empty if there is no larger L3's core or more workers than
/// cores (then no worker is placed).
fn placement(large: usize, small: usize, workers: usize) -> Vec<usize> {
    if workers == 0 || large == 0 {
        return Vec::new();
    }
    let large_count = large.count_ones() as usize;
    let total = large_count + small.count_ones() as usize;
    if workers > total {
        return Vec::new();
    }
    let mut plan = Vec::with_capacity(workers);
    let from_large = workers.min(large_count);
    take_bits(large, from_large, &mut plan);
    take_bits(small, workers - from_large, &mut plan);
    plan
}

/// The process runs on every processor it was started with (one group, no
/// narrower mask, no default CPU sets).
fn unrestricted_process(system_at_start: usize) -> bool {
    let (mut process, mut system, mut sets) = (0usize, 0usize, 0u32);
    // SAFETY: the current-process pseudo handle needs no close. Both masks
    // and the count are writable; the zero-capacity query reads no ids.
    unsafe {
        let handle = GetCurrentProcess();
        if GetActiveProcessorGroupCount() != 1
            || GetProcessAffinityMask(handle, &mut process, &mut system) == 0
            || process != system
            || system != system_at_start
            || GetProcessDefaultCpuSets(handle, null_mut(), 0, &mut sets) == 0
            || sets != 0
        {
            return false;
        }
    }
    true
}

/// Whether the placement is asked for and fits this host: the switch is on
/// for an NVIDIA card, native Windows.
fn wanted(switch: bool, wine: bool) -> bool {
    switch && !wine
}

/// The processor for each of `workers`, once, before they start; empty where
/// nothing is placed.
pub(crate) fn plan(workers: usize) -> Vec<usize> {
    // The switch first: a run that does not ask does nothing else here.
    if !wanted(crate::nvonly::preload_l3(), false) {
        return Vec::new();
    }
    let Some(cores) = PRELOAD.get() else { return Vec::new() };
    if !wanted(true, crate::host::on_wine()) || !unrestricted_process(cores.system) {
        return Vec::new();
    }
    placement(cores.large, cores.small, workers)
}

thread_local! {
    /// The processor of this worker's warm-up compiles, if it has one.
    static CPU: Cell<Option<usize>> = const { Cell::new(None) };
}

/// The calling worker takes `cpu` ([`plan`]) for its warm-up compiles, if its
/// own CPU sets are none.
pub(crate) fn assign(cpu: Option<usize>) {
    let Some(cpu) = cpu else { return };
    let mut sets = 0u32;
    // SAFETY: current-thread pseudo handle and a writable count, for a
    // zero-capacity query.
    let free = unsafe { GetThreadSelectedCpuSets(GetCurrentThread(), null_mut(), 0, &mut sets) != 0 && sets == 0 };
    if free {
        CPU.set(Some(cpu));
    }
}

struct AffinityGuard<F: Fn(usize) -> usize> {
    set: F,
    previous: usize,
    process_mask: fn() -> usize,
}

impl<F: Fn(usize) -> usize> Drop for AffinityGuard<F> {
    fn drop(&mut self) {
        if (self.set)(self.previous) == 0 {
            // A narrower process mask may have invalidated the previous mask:
            // keep any still-allowed part of the original restriction.
            let allowed = (self.process_mask)();
            if allowed != 0 {
                let overlap = self.previous & allowed;
                (self.set)(if overlap == 0 { allowed } else { overlap });
            }
        }
    }
}

fn process_mask() -> usize {
    let (mut allowed, mut system) = (0usize, 0usize);
    // SAFETY: current-process pseudo handle and two writable masks.
    if unsafe { GetProcessAffinityMask(GetCurrentProcess(), &mut allowed, &mut system) } == 0 {
        return 0;
    }
    allowed
}

/// Takes `cpu` for the guard's life, if the compile is warm-up work no draw
/// has asked for (`asked == u64::MAX`), and gives the previous mask back when
/// the guard drops, also when the compile unwinds. `None`: nothing was
/// changed (not warm-up, asked for by a draw, or the host refused).
fn enter(
    cpu: usize,
    warming: bool,
    asked: u64,
    process_mask: fn() -> usize,
    set: impl Fn(usize) -> usize,
) -> Option<impl Drop> {
    if !warming || asked != u64::MAX {
        return None;
    }
    let previous = set(cpu);
    if previous == 0 {
        return None;
    }
    Some(AffinityGuard { set, previous, process_mask })
}

/// Pins the calling worker's current compile to its processor, if it has one
/// ([`assign`]). A worker with none, which is every worker unless the switch
/// is on for an NVIDIA host, does nothing and costs one thread-local read.
pub(crate) fn pin_current(warming: bool, asked: u64) -> Option<impl Drop> {
    let cpu = CPU.get()?;
    // SAFETY: the pseudo handle is valid on the calling thread; no close.
    let thread = unsafe { GetCurrentThread() };
    enter(cpu, warming, asked, process_mask, move |mask| {
        // SAFETY: `thread` is the calling worker; the mask is a plain value.
        unsafe { SetThreadAffinityMask(thread, mask) }
    })
}

/// The cores of the larger L3 and of the smaller from a CPU's topology:
/// `cores` are each core's (efficiency class, processors) and `caches` each
/// third-level cache's (size, processors). One processor per physical core
/// of each, and only for exactly two caches of different sizes that do not
/// overlap, cover every core, and keep each core under one of them: anything
/// else is `None` (no placement).
pub fn preload_cores(cores: &[(u8, u64)], caches: &[(u64, u64)]) -> Option<(u64, u64)> {
    let &[(a, first), (b, second)] = caches else { return None };
    if a == b || a == 0 || b == 0 || first & second != 0 || first == 0 || second == 0 {
        return None;
    }
    let (large, small) = if a > b { (first, second) } else { (second, first) };
    let (mut seen, mut large_cpus, mut small_cpus) = (0u64, 0u64, 0u64);
    for &(_, core) in cores {
        let in_large = core & large != 0;
        let in_small = core & small != 0;
        if core == 0
            || core & seen != 0
            || (in_large && core & large != core)
            || (in_small && core & small != core)
            || (in_large && in_small)
        {
            return None;
        }
        seen |= core;
        let first_sibling = core & core.wrapping_neg();
        if in_large {
            large_cpus |= first_sibling;
        } else if in_small {
            small_cpus |= first_sibling;
        }
    }
    (seen == (first | second) && large_cpus != 0).then_some((large_cpus, small_cpus))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    const FIRST: u64 = 0x0000_ffff;
    const SECOND: u64 = 0xffff_0000;

    #[test]
    fn prefers_large_l3_physical_cores_first_and_spills_to_small_physical_cores() {
        let large = 0x5555;
        let small = 0x5555_0000;
        let large_cpus = [1, 4, 16, 64, 256, 1024, 4096, 16384];
        let small_cpus = large_cpus.map(|cpu| cpu << 16);

        assert_eq!(placement(large, small, 8), large_cpus);
        assert_eq!(placement(large, small, 3), [1, 4, 16]);

        let mut all_16 = Vec::with_capacity(16);
        all_16.extend_from_slice(&large_cpus);
        all_16.extend_from_slice(&small_cpus);
        assert_eq!(placement(large, small, 16), all_16);
        assert_eq!(placement(large, small, 10), [1, 4, 16, 64, 256, 1024, 4096, 16384, 1 << 16, 1 << 18]);

        for workers in [0, 17, 24, 32] {
            assert!(placement(large, small, workers).is_empty(), "{workers}");
        }
        assert!(placement(0, small, 1).is_empty());
    }

    #[test]
    fn restore_retries_with_the_current_process_mask_after_a_restriction() {
        let current = Cell::new(0xff);
        let set = |mask| {
            if mask == 0xff { 0 } else { current.replace(mask) }
        };
        drop(enter(4, true, u64::MAX, || 0x0f, set).unwrap());
        assert_eq!(current.get(), 0x0f);
    }

    #[test]
    fn restored_after_normal_exit_early_return_and_unwind() {
        let current = Cell::new(0x55);
        let work = |fail| -> Result<(), ()> {
            let _guard = enter(4, true, u64::MAX, || unreachable!(), |m| current.replace(m)).unwrap();
            assert_eq!(current.get(), 4);
            if fail {
                return Err(());
            }
            Ok(())
        };
        assert_eq!(work(false), Ok(()));
        assert_eq!(current.get(), 0x55);
        assert_eq!(work(true), Err(()));
        assert_eq!(current.get(), 0x55);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = enter(4, true, u64::MAX, || unreachable!(), |m| current.replace(m)).unwrap();
            panic!("compile unwound");
        }));
        assert!(result.is_err());
        assert_eq!(current.get(), 0x55);
    }

    #[test]
    fn no_calls_for_draws_or_after_warmup_and_no_restore_on_failure() {
        let calls = Cell::new(0);
        let fail = |mask| {
            assert_eq!(mask, 4);
            calls.set(calls.get() + 1);
            0
        };
        assert!(enter(4, true, 0, || unreachable!(), fail).is_none());
        assert!(enter(4, false, u64::MAX, || unreachable!(), fail).is_none());
        assert_eq!(calls.get(), 0);
        assert!(enter(4, true, u64::MAX, || unreachable!(), fail).is_none());
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn a_worker_with_no_processor_never_touches_the_mask() {
        // The test thread was given none: nothing is pinned, nothing called.
        assert!(pin_current(true, u64::MAX).is_none());
    }

    #[test]
    fn nothing_is_placed_unless_the_switch_is_on_and_the_host_is_native() {
        assert!(!wanted(false, false));
        assert!(!wanted(false, true));
        assert!(!wanted(true, true), "Wine");
        assert!(wanted(true, false));
        // The run of the tests asks for nothing: no plan, whatever was set.
        set_preload_cores(0xffff_ffff, 0x5555, 0x5555_0000);
        assert!(plan(4).is_empty());
    }

    #[test]
    fn picks_the_larger_l3_in_either_cache_order_with_one_processor_per_core() {
        let cores: Vec<_> = (0..16).map(|i| (0u8, 3u64 << (2 * i))).collect();
        let big = (96 << 20, FIRST);
        let small = (32 << 20, SECOND);
        for caches in [[big, small], [small, big]] {
            assert_eq!(preload_cores(&cores, &caches), Some((0x5555, 0x5555_0000)));
        }
        // Swapped sizes: the second domain is the larger one.
        let big = (96 << 20, SECOND);
        let small = (32 << 20, FIRST);
        assert_eq!(preload_cores(&cores, &[small, big]), Some((0x5555_0000, 0x5555)));
    }

    #[test]
    fn has_no_processors_for_an_incomplete_overlapping_or_uniform_topology() {
        let cores = [(0u8, FIRST), (0, SECOND)];
        let a = (96 << 20, FIRST);
        let b = (32 << 20, SECOND);
        assert_eq!(preload_cores(&cores, &[a, b]), Some((1, 1 << 16)));
        for caches in [
            &[a][..],
            &[a, b, b],
            &[a, (a.0, SECOND)],
            &[a, (0, SECOND)],
            &[a, (b.0, SECOND | 1)],
            &[a, (b.0, SECOND & !(1 << 16))],
        ] {
            assert_eq!(preload_cores(&cores, caches), None);
        }
        assert_eq!(preload_cores(&cores[..1], &[a, b]), None);
        assert_eq!(preload_cores(&[(0, FIRST | SECOND)], &[a, b]), None);
        assert_eq!(preload_cores(&[(0, FIRST), (0, SECOND), (0, 1)], &[a, b]), None);
    }
}
