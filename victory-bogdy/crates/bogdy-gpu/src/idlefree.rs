//! V2.7, AMD only, opt-in `BOGDY_IDLE_SCRATCH_FREE=1` (unset: nothing here runs and nothing is stamped):
//! under memory pressure, what no list holds and the card has finished with goes back to the system.
//!
//! Idea of the RDNA fork (#260, list buffers trimmed under VRAM pressure); own implementation.
//!
//! What goes:
//! - the lists' scratch chunks kept for the next list (`crate::host` `SPARE`, up to 128 MiB; in the card's
//!   memory where the host has GPU upload heaps, the default on a Radeon with a large BAR);
//! - command allocators reset and kept for the next thread (`crate::allocators` `FREE`): their driver command
//!   memory.
//!
//! Only what has waited unused for [`IDLE_MS`] or more, and only once the host fences prove the card ran every
//! submission sent before it was given back ([`Stamp`]): a chunk is given back only after its list's
//! submissions ran and an allocator is reset only once no list on it may run, so the fence check is a second,
//! independent proof. Nothing that a list holds, records into or the card may still read is touched.
//!
//! Pressure is the signal the texture trim and the streaming pressure go by (`crate::cardmem`): the card's use
//! over the layer's target, or the streaming pressure at level 1 or more. A thread of its own looks once a
//! second (an atomic load and the cached figures) and frees on itself at below-normal priority, so the title's
//! threads never wait for a driver release.
//!
//! The closing line (`crate::exitreport`) says what was freed, only with the switch on.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// How long a kept chunk or allocator has waited unused before it may go.
pub(crate) const IDLE_MS: u64 = 10_000;
/// How often the worker looks at the pressure.
const LOOK_MS: u64 = 1_000;

/// When something was given back and the host fence values signalled by then: graphics queue, compute queue,
/// copy queue (`crate::host::Host::fence_stamp`). All zero when the switch is off (never looked at then).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Stamp {
    pub(crate) ms: u64,
    pub(crate) fences: [u64; 3],
}

/// Whether `v` turns the switch on (`1`, `on`, `true`, `yes`).
fn opted(v: &str) -> bool {
    let v = v.trim();
    v == "1"
        || ["on", "true", "yes"]
            .iter()
            .any(|w| v.eq_ignore_ascii_case(w))
}

/// Whether the switch is set and acts: set, and the host's card is an AMD one. Before the host is made it says
/// no without deciding; once decided the answer is kept for the run.
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    if let Some(&on) = ON.get() {
        return on;
    }
    // Never makes the host (the closing line asks too).
    let Some(amd) = crate::host::made_is_amd() else {
        return false;
    };
    *ON.get_or_init(|| {
        let asked = std::env::var("BOGDY_IDLE_SCRATCH_FREE").is_ok_and(|v| opted(&v));
        if !asked {
            return false;
        }
        if !amd {
            tracing::info!("idle scratch free (BOGDY_IDLE_SCRATCH_FREE): AMD cards only; off on this card");
            return false;
        }
        match std::thread::Builder::new().name("bogdy-idle-free".into()).spawn(worker) {
            Ok(_) => {
                tracing::info!(
                    idle_s = IDLE_MS / 1000,
                    "idle scratch free (BOGDY_IDLE_SCRATCH_FREE=1): under memory pressure, list scratch chunks and \
                     command allocators unused for this long, past the host fences, go back to the system"
                );
                true
            }
            Err(e) => {
                tracing::warn!(error = %e, "idle scratch free (BOGDY_IDLE_SCRATCH_FREE): no thread; off");
                false
            }
        }
    })
}

/// The stamp for something given back now. Call only with [`on`] true.
pub(crate) fn stamp() -> Stamp {
    Stamp {
        ms: crate::host::now_ms(),
        fences: crate::host::host().map_or([u64::MAX; 3], |h| h.fence_stamp()),
    }
}

/// Whether what carries `stamp` may go at `now_ms`, with the host fences' completed values `completed`: it
/// waited [`IDLE_MS`] or more and the card has run, on every queue, all that was signalled when it was given
/// back. A stamp of zeros (given back with the switch off) waits like any other: its fences are passed but its
/// time is the run's start, so it goes only after the run's first [`IDLE_MS`].
pub(crate) fn may_go(stamp: &Stamp, now_ms: u64, completed: &[u64; 3]) -> bool {
    now_ms.saturating_sub(stamp.ms) >= IDLE_MS
        && stamp
            .fences
            .iter()
            .zip(completed)
            .all(|(sent, done)| done >= sent)
}

/// Pressure looks made, looks that found pressure, passes that freed something, chunks and their bytes freed,
/// allocators let go.
static STATS: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];
const LOOKS: usize = 0;
const PRESSED: usize = 1;
const PASSES: usize = 2;
const CHUNKS: usize = 3;
const CHUNK_BYTES: usize = 4;
const ALLOCATORS: usize = 5;

/// The memory pressure the texture trim and the streaming pressure go by.
fn pressed() -> bool {
    crate::cardmem::pressure_level() >= 1
        || crate::cardmem::figures().is_some_and(|f| f.budget != 0 && f.used > f.target())
}

fn worker() {
    // A background thread: off the frame cores (E-cores on Intel hybrid CPUs, nothing elsewhere).
    crate::host::background_thread(true);
    // SAFETY: lowers only this thread's priority: its driver releases never preempt the title's threads.
    unsafe {
        use windows::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
        };
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
    loop {
        std::thread::sleep(std::time::Duration::from_millis(LOOK_MS));
        STATS[LOOKS].fetch_add(1, Relaxed);
        if !pressed() {
            continue;
        }
        STATS[PRESSED].fetch_add(1, Relaxed);
        let Some(host) = crate::host::host() else {
            continue;
        };
        // The fences first, the clock second: a stamp taken after this read is younger than `now`.
        let completed = host.fence_completed();
        let now = crate::host::now_ms();
        let go = |s: &Stamp| may_go(s, now, &completed);
        let (chunks, bytes, chunk_items) = crate::host::take_idle_scratch(&go);
        let (allocators, allocator_items) = crate::allocators::take_idle(&go);
        // Released here, with no lock of the layer's held.
        drop(chunk_items);
        drop(allocator_items);
        if chunks == 0 && allocators == 0 {
            continue;
        }
        let passes = STATS[PASSES].fetch_add(1, Relaxed) + 1;
        STATS[CHUNKS].fetch_add(chunks, Relaxed);
        STATS[CHUNK_BYTES].fetch_add(bytes, Relaxed);
        STATS[ALLOCATORS].fetch_add(allocators, Relaxed);
        if passes <= 8 || passes.is_power_of_two() {
            tracing::info!(
                chunks,
                mb = bytes >> 20,
                allocators,
                passes,
                "idle scratch free (BOGDY_IDLE_SCRATCH_FREE): under memory pressure, idle list scratch and command \
                 allocators went back to the system"
            );
        }
    }
}

/// The closing line's part (`crate::exitreport`): empty with the switch off, so the line is as before.
pub(crate) fn run_end_text() -> String {
    if !on() {
        return String::new();
    }
    text(std::array::from_fn(|i| STATS[i].load(Relaxed)))
}

fn text(s: [u64; 6]) -> String {
    format!(
        "; idle scratch free (BOGDY_IDLE_SCRATCH_FREE): list scratch freed {:.1} MB ({} chunks), command allocators \
         let go {}, in {} passes; looks under memory pressure {} of {} (unused {} s or more and past the host fences)",
        s[CHUNK_BYTES] as f64 / (1u64 << 20) as f64,
        s[CHUNKS],
        s[ALLOCATORS],
        s[PASSES],
        s[PRESSED],
        s[LOOKS],
        IDLE_MS / 1000,
    )
}

#[cfg(test)]
mod tests {
    use super::{IDLE_MS, Stamp, may_go, opted, text};

    #[test]
    fn should_turn_on_only_for_the_opt_in_values() {
        for v in ["1", " 1 ", "on", "ON", "true", "Yes"] {
            assert!(opted(v), "{v}");
        }
        for v in ["", "0", "off", "false", "no", "2", "maybe"] {
            assert!(!opted(v), "{v}");
        }
    }

    #[test]
    fn should_free_only_after_the_idle_time_and_every_fence() {
        let s = Stamp {
            ms: 1_000,
            fences: [10, 20, 30],
        };
        let done = [10, 20, 30];
        assert!(
            !may_go(&s, 1_000 + IDLE_MS - 1, &done),
            "not idle long enough"
        );
        assert!(may_go(&s, 1_000 + IDLE_MS, &done));
        for behind in 0..3 {
            let mut late = done;
            late[behind] -= 1;
            assert!(
                !may_go(&s, u64::MAX, &late),
                "queue {behind} has not run what was sent"
            );
        }
        // A clock read before the stamp (another thread stamped after the look) never frees.
        assert!(!may_go(&s, 0, &[u64::MAX; 3]));
        // A device removed reads every fence at u64::MAX: idle things may go.
        assert!(may_go(&s, 1_000 + IDLE_MS, &[u64::MAX; 3]));
    }

    #[test]
    fn should_say_the_freed_figures_at_the_end_of_the_closing_line() {
        let line = text([120, 30, 4, 12, 3 << 22, 2]);
        assert!(line.starts_with(
            "; idle scratch free (BOGDY_IDLE_SCRATCH_FREE): list scratch freed 12.0 MB (12 chunks)"
        ));
        assert!(line.contains(
            "command allocators let go 2, in 4 passes; looks under memory pressure 30 of 120"
        ));
    }
}
