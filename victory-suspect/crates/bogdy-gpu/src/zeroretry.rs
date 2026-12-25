//! A buffer of zeros made once for the run, made again where it could not be.
//!
//! The small buffers of zeros (what a view at a null address reads, the
//! source of the alias pool's texture clears) are made at the first ask. Made
//! under memory pressure, a buffer the host could not allocate left the
//! run with none for good: every later ask got `None`. With `SUSPECT_ZERO_RETRY`
//! a failed make is tried again in a later frame (never twice in the frame it
//! failed in, as every draw of a frame asks).
//!
//! `SUSPECT_ZERO_RETRY=1` turns it on; by default the first failure is final.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

/// Whether failed makes are retried.
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    crate::perf_flags::env_opt_in(&ON, "SUSPECT_ZERO_RETRY", "failed buffers of zeros are made again in a later frame")
}

/// A value made at the first ask that succeeds.
pub(crate) struct Kept<T> {
    cell: OnceLock<T>,
    /// The frame (plus one) of the last failed make.
    failed: AtomicU64,
    /// A failed make was final (retrying off).
    gave_up: AtomicBool,
}

impl<T> Kept<T> {
    pub(crate) const fn new() -> Self {
        Self { cell: OnceLock::new(), failed: AtomicU64::new(0), gave_up: AtomicBool::new(false) }
    }

    /// The value, made by `make` at the first ask that can. A failed make is
    /// final unless `retry`; with it, it is not tried again within `frame`.
    /// Two asks racing may both make; one value is kept and the other dropped.
    pub(crate) fn get(&self, frame: u64, retry: bool, make: impl FnOnce() -> Option<T>) -> Option<&T> {
        if let Some(kept) = self.cell.get() {
            return Some(kept);
        }
        if self.gave_up.load(Relaxed) || self.failed.load(Relaxed) == frame.saturating_add(1) {
            return None;
        }
        let Some(made) = make() else {
            if retry {
                self.failed.store(frame.saturating_add(1), Relaxed);
            } else {
                self.gave_up.store(true, Relaxed);
            }
            return None;
        };
        Some(self.cell.get_or_init(|| made))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_retry_the_first_failure_is_final() {
        let k: Kept<u32> = Kept::new();
        assert_eq!(k.get(1, false, || None), None);
        assert_eq!(k.get(2, false, || panic!("not asked again")), None);
        assert_eq!(k.get(900, false, || panic!("not asked again")), None);
    }

    #[test]
    fn with_retry_a_failure_is_tried_again_in_a_later_frame_only() {
        let k: Kept<u32> = Kept::new();
        assert_eq!(k.get(5, true, || None), None);
        // Every draw of the frame asks: none makes again in frame 5.
        assert_eq!(k.get(5, true, || panic!("not asked again in the frame")), None);
        assert_eq!(k.get(6, true, || Some(7)), Some(&7));
        // Made: kept, never made again.
        assert_eq!(k.get(6, true, || panic!("kept")), Some(&7));
        assert_eq!(k.get(9, false, || panic!("kept")), Some(&7));
    }

    #[test]
    fn a_made_value_is_kept_whatever_the_switch() {
        let k: Kept<u32> = Kept::new();
        assert_eq!(k.get(0, false, || Some(1)), Some(&1));
        assert_eq!(k.get(1, true, || Some(2)), Some(&1));
    }

}
