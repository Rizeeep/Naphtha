//! V3.0 (T2, CPU): how often the layer's own code allocates.
//!
//! - `BOGDY_ALLOC_COUNT=1` (opt-in, log only): the release binary's global
//!   allocator ([`Tally`], around mimalloc) counts allocations and their bytes
//!   in per-thread shards, and the 5 s frame line says how many a frame. Off,
//!   an allocation costs one relaxed load more. (A diagnostics build has its
//!   own counting allocator, `Counting`; this one stays at zero there.)
//! - At the end of the run (`crate::exitreport::line`) the allocator's own
//!   figures are logged once ([`set_end_stats`], given by the binary: mimalloc's
//!   `mi_process_info`, and its full statistics with `BOGDY_MIMALLOC_STATS=1`).
//!   `BOGDY_ALLOC_END_STATS=0` leaves that line out. The title ends the
//!   process with `TerminateProcess`, so `MIMALLOC_SHOW_STATS` never prints.
//!
//! Only Rust's global allocator is seen: the title's CRT heap, D3D12 and the
//! driver allocate elsewhere.

use std::cell::Cell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};

const SHARDS: usize = 16;

/// One shard of the counters, on a cache line of its own.
#[repr(align(64))]
struct Shard {
    allocs: AtomicU64,
    bytes: AtomicU64,
}

static COUNTS: [Shard; SHARDS] = [const { Shard { allocs: AtomicU64::new(0), bytes: AtomicU64::new(0) } }; SHARDS];
static ON: AtomicBool = AtomicBool::new(false);
static NEXT_SLOT: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    /// The thread's shard (`usize::MAX`: not given yet). Constant, no destructor:
    /// reading it never allocates, which an allocator needs.
    static SLOT: Cell<usize> = const { Cell::new(usize::MAX) };
}

#[inline]
fn note(size: usize) {
    if !ON.load(Relaxed) {
        return;
    }
    let slot = SLOT
        .try_with(|s| {
            let v = s.get();
            if v != usize::MAX {
                v
            } else {
                let n = NEXT_SLOT.fetch_add(1, Relaxed) % SHARDS;
                s.set(n);
                n
            }
        })
        .unwrap_or(0);
    COUNTS[slot].allocs.fetch_add(1, Relaxed);
    COUNTS[slot].bytes.fetch_add(size as u64, Relaxed);
}

/// The release binary's global allocator around `A`, counting with
/// `BOGDY_ALLOC_COUNT=1` (see the module comment).
pub struct Tally<A>(pub A);

// SAFETY: every call goes to the inner allocator unchanged; only counters are kept beside it.
unsafe impl<A: std::alloc::GlobalAlloc> std::alloc::GlobalAlloc for Tally<A> {
    #[inline]
    unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
        note(layout.size());
        // SAFETY: the caller's contract, passed on.
        unsafe { self.0.alloc(layout) }
    }

    #[inline]
    unsafe fn alloc_zeroed(&self, layout: std::alloc::Layout) -> *mut u8 {
        note(layout.size());
        // SAFETY: the caller's contract, passed on.
        unsafe { self.0.alloc_zeroed(layout) }
    }

    #[inline]
    unsafe fn dealloc(&self, at: *mut u8, layout: std::alloc::Layout) {
        // SAFETY: the caller's contract, passed on.
        unsafe { self.0.dealloc(at, layout) }
    }

    #[inline]
    unsafe fn realloc(&self, at: *mut u8, layout: std::alloc::Layout, size: usize) -> *mut u8 {
        note(size);
        // SAFETY: the caller's contract, passed on.
        unsafe { self.0.realloc(at, layout, size) }
    }
}

/// Whether counting is on (`BOGDY_ALLOC_COUNT`, read at the first frame line).
fn enabled() -> bool {
    static ASKED: OnceLock<bool> = OnceLock::new();
    *ASKED.get_or_init(|| {
        let on = crate::cpuprofile::level_switch(bogdy_core::switches::var("BOGDY_ALLOC_COUNT").as_deref(), false);
        if on {
            ON.store(true, Relaxed);
            tracing::info!("allocations: counted on the frame line (BOGDY_ALLOC_COUNT=1; release binary only)");
        }
        on
    })
}

/// The counts since the last take, summed over the shards, and reset.
fn take() -> (u64, u64) {
    COUNTS.iter().fold((0, 0), |(a, b), s| (a + s.allocs.swap(0, Relaxed), b + s.bytes.swap(0, Relaxed)))
}

/// What a frame line says of `allocs` and `bytes` over `frames` frames.
fn per_frame_text(allocs: u64, bytes: u64, frames: f64) -> String {
    let frames = frames.max(1.0);
    format!(
        "allocations: {:.0} a frame, {:.1} KB a frame over {frames:.0} frames (BOGDY_ALLOC_COUNT)",
        allocs as f64 / frames,
        bytes as f64 / 1024.0 / frames
    )
}

/// On the 5 s frame line: allocations a frame, with `BOGDY_ALLOC_COUNT=1`.
pub(crate) fn line(frames: f64) {
    if !enabled() || frames <= 0.0 {
        return;
    }
    let (allocs, bytes) = take();
    tracing::info!("{}", per_frame_text(allocs, bytes, frames));
}

static END_STATS: OnceLock<fn() -> String> = OnceLock::new();

/// The binary gives the text of its allocator's figures for the end of the run.
pub fn set_end_stats(stats: fn() -> String) {
    let _ = END_STATS.set(stats);
}

/// Once, at the end of the run (`crate::exitreport::line`): the allocator's figures.
pub(crate) fn end_line() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        if !crate::cpuprofile::safe_switch("BOGDY_ALLOC_END_STATS") {
            return;
        }
        if let Some(stats) = END_STATS.get() {
            tracing::info!("allocator at the end of the run (BOGDY_ALLOC_END_STATS=0 leaves this out): {}", stats());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_count_only_while_on_and_reset_on_take() {
        let tally = Tally(std::alloc::System);
        let layout = std::alloc::Layout::from_size_align(100, 8).unwrap();
        // Other tests allocate on other threads meanwhile: only lower bounds are certain.
        ON.store(true, Relaxed);
        // SAFETY: a fresh block of the layout, released with it.
        unsafe {
            use std::alloc::GlobalAlloc;
            let at = tally.alloc(layout);
            assert!(!at.is_null());
            let at = tally.realloc(at, layout, 200);
            tally.dealloc(at, std::alloc::Layout::from_size_align(200, 8).unwrap());
        }
        let (allocs, bytes) = take();
        assert!(allocs >= 2 && bytes >= 300, "{allocs} {bytes}");
        ON.store(false, Relaxed);
        let _ = take();
        // SAFETY: as above.
        unsafe {
            use std::alloc::GlobalAlloc;
            let at = tally.alloc(layout);
            tally.dealloc(at, layout);
        }
        assert_eq!(take(), (0, 0), "off: nothing counted");
    }

    #[test]
    fn should_say_allocations_per_frame() {
        assert_eq!(
            per_frame_text(3000, 3 * 1024 * 1024, 300.0),
            "allocations: 10 a frame, 10.2 KB a frame over 300 frames (BOGDY_ALLOC_COUNT)"
        );
        assert!(per_frame_text(5, 5, 0.0).contains("over 1 frames"));
    }
}
