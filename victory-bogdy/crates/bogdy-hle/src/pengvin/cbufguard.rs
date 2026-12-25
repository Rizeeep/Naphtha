//! `BOGDY_CBUF_GUARD` (on by default on AMD cards; `0`/`off` turns it off):
//! no constant upload from ring pool 1 before the title has made that pool.
//! On before a round in the game, unlike the other two that
//! `BOGDY_TITLE_GUARDS` turns on or off where they have no switch of their own
//! (`jobcontexts.rs`, `poolfull.rs`): it acts only while that pool is missing,
//! where the title closed for a player.
//! Ported from PengVIn (`x3d_fixes.rs`, GPL-3.0-or-later, see NOTICE.md).
//!
//! The title's upload of its global constants (`+0x4e310f0`, called with a
//! context, a descriptor table and a buffer) takes its bytes from ring pool 1
//! when it is given a table and no buffer. The render loop of the loading
//! screen can call it while the job that makes the pool still waits its turn:
//! the pool's words are zero, the allocator (`+0x31e30`) finds no room in
//! them and the title ends at its `int3` at `+0x31f50`. Player report #289 (an
//! RX 9060 XT) is this case by its registers: pool 1 in `r12`, a pool word of
//! 0 in `r14`, and in `r15` where 0x7fc bytes from the end of nothing would go.
//!
//! Until the pool is there such a call does nothing and returns, as the
//! title's own does when nothing is dirty. Its dirty bit stays set, so the
//! next call uploads the constants. Every other call goes through, and once
//! the pool was seen made nothing is looked at again.

use std::sync::atomic::Ordering::{Acquire, Relaxed, Release};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize};

use super::Site;
use crate::patched::Patched;

const SWITCH: &str = "BOGDY_CBUF_GUARD";

/// `push r14; push rsi; push rdi; push rbp; push rbx; sub rsp, 0x70`.
const UPLOAD: Site = Site {
    at: 0x4e3_10f0,
    what: "the upload of the global constants",
    bytes: &[0x41, 0x56, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xec, 0x70],
};
/// Pool 1's base, stored last as the pool is made, and its two ends, stored before.
const POOL_BASE: usize = 0x77a_e318;
const POOL_ENDS: usize = 0x77a_e348;
/// The trap the call ends at without the guard.
const TRAP: usize = 0x3_1f50;

static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static BASE: AtomicUsize = AtomicUsize::new(0);
static MADE: AtomicBool = AtomicBool::new(false);
static SKIPPED: AtomicU64 = AtomicU64::new(0);

type Upload = extern "system" fn(u64, u64, u64) -> u64;

/// Whether a call takes from pool 1: a table, and no buffer of its own.
fn from_pool(table: u64, buffer: u64) -> bool {
    table != 0 && buffer == 0
}

/// Whether the pool whose base word is at `base` and whose ends are at `ends` is made.
///
/// # Safety
/// Both are readable, aligned words that live as long as the process.
unsafe fn made(base: usize, ends: usize) -> bool {
    // The base first: the title stores it last, so with it there the ends are too.
    // SAFETY: the caller's.
    let (base, ends) = unsafe {
        (
            AtomicU64::from_ptr(base as *mut u64).load(Acquire),
            AtomicU64::from_ptr(ends as *mut u64).load(Relaxed),
        )
    };
    base != 0 && ends != 0
}

extern "system" fn upload(context: u64, table: u64, buffer: u64) -> u64 {
    // SAFETY: `detour` stored the function as it was before the hook could be reached.
    let original = unsafe { std::mem::transmute::<usize, Upload>(ORIGINAL.load(Acquire)) };
    if !from_pool(table, buffer) || MADE.load(Acquire) {
        return original(context, table, buffer);
    }
    let base = BASE.load(Relaxed);
    // SAFETY: words of the mapped image, checked to lie in it at install.
    if unsafe { made(base + POOL_BASE, base + POOL_ENDS) } {
        MADE.store(true, Release);
        return original(context, table, buffer);
    }
    let skipped = SKIPPED.fetch_add(1, Relaxed) + 1;
    if skipped.is_power_of_two() {
        tracing::warn!(
            skipped,
            "constant upload guard ({SWITCH}): an upload before ring pool 1 is made was skipped; the title would \
             have ended at +{TRAP:#x} if its constants were dirty (said at 1, 2, 4, 8, ...)"
        );
    }
    0
}

/// What [`install`] writes over.
pub(crate) fn patched() -> Vec<Patched> {
    vec![UPLOAD.whole()]
}

/// # Safety
/// The image of `size` bytes at `base` is the supported title build, stays
/// mapped for the rest of the process, and no title thread runs yet.
pub(crate) unsafe fn install(base: usize, size: usize) {
    if !super::on_unless_off(super::guard(SWITCH).as_deref()) {
        tracing::info!("constant upload guard ({SWITCH}): off");
        return;
    }
    // SAFETY: the caller's.
    let bad = unsafe { super::differing(base, size, &[&UPLOAD]) };
    if !bad.is_empty() || POOL_ENDS + 8 > size {
        tracing::warn!(
            "constant upload guard ({SWITCH}): not placed, the title's bytes differ: {}",
            bad.join("; ")
        );
        return;
    }
    BASE.store(base, Relaxed);
    let hook = upload as *const () as usize;
    // SAFETY: whole instructions with no relative operand, compared above and again by
    // `detour`; `upload` has the function's three arguments; nothing runs the title yet.
    match unsafe { bogdy_loader::detour(base + UPLOAD.at, UPLOAD.bytes, &[], hook, &ORIGINAL) } {
        Ok(()) => tracing::info!("constant upload guard ({SWITCH}): placed"),
        Err(e) => tracing::warn!("constant upload guard ({SWITCH}): not placed: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Mutex, PoisonError};

    /// Held by the tests that use the hook's statics.
    static HOOK: Mutex<()> = Mutex::new(());

    #[test]
    fn should_skip_uploads_only_until_the_pool_is_made() {
        static CALLS: AtomicU64 = AtomicU64::new(0);
        extern "system" fn title(context: u64, table: u64, buffer: u64) -> u64 {
            CALLS.fetch_add(1, Relaxed);
            context + table + buffer
        }
        let _held = HOOK.lock().unwrap_or_else(PoisonError::into_inner);
        // The base word first, the ends word `POOL_ENDS - POOL_BASE` after it.
        let words: [AtomicU64; 7] = std::array::from_fn(|_| AtomicU64::new(0));
        let ends = &words[(POOL_ENDS - POOL_BASE) / 8];
        BASE.store((words.as_ptr() as usize).wrapping_sub(POOL_BASE), Relaxed);
        MADE.store(false, Relaxed);
        SKIPPED.store(0, Relaxed);
        ORIGINAL.store(title as *const () as usize, Release);

        assert_eq!(upload(1, 0x10, 0), 0, "no pool yet");
        assert_eq!((CALLS.load(Relaxed), SKIPPED.load(Relaxed)), (0, 1));
        assert_eq!(upload(1, 0, 0), 1, "an inline upload");
        assert_eq!(upload(1, 0x10, 0x200), 0x211, "a buffer of its own");
        assert!(!MADE.load(Relaxed));
        ends.store(0x0120_0000 << 32, Relaxed);
        assert_eq!(upload(1, 0x10, 0), 0, "half made");
        assert_eq!((CALLS.load(Relaxed), SKIPPED.load(Relaxed)), (2, 2));

        words[0].store(0x2000_0000, Release);
        assert_eq!(upload(1, 0x10, 0), 0x11, "made");
        assert_eq!((CALLS.load(Relaxed), SKIPPED.load(Relaxed)), (3, 2));
        assert!(MADE.load(Relaxed));
        // Once seen made, the words are not looked at again.
        words[0].store(0, Relaxed);
        assert_eq!(upload(2, 0x10, 0), 0x12);
        assert_eq!((CALLS.load(Relaxed), SKIPPED.load(Relaxed)), (4, 2));

        MADE.store(false, Relaxed);
        SKIPPED.store(0, Relaxed);
        BASE.store(0, Relaxed);
        ORIGINAL.store(0, Relaxed);
    }

    #[test]
    fn should_guard_only_uploads_out_of_the_pool() {
        assert!(from_pool(0x1000, 0));
        assert!(!from_pool(0, 0), "an inline upload");
        assert!(!from_pool(0x1000, 0x2000), "a buffer of its own");
    }

    #[test]
    fn should_take_the_pool_as_made_only_with_both_words() {
        for (base, ends, want) in [
            (0u64, 0u64, false),
            (0, 0x0120_0000 << 32, false),
            (0x2000_0000, 0, false),
            (0x2000_0000, 0x0120_0000 << 32, true),
        ] {
            let words = [AtomicU64::new(base), AtomicU64::new(ends)];
            // SAFETY: two words of ours.
            let got = unsafe { made(words[0].as_ptr() as usize, words[1].as_ptr() as usize) };
            assert_eq!(got, want, "{base:#x} {ends:#x}");
        }
    }

    #[test]
    fn should_read_the_second_pool_of_the_title_s_tables() {
        // Pool 0's words are at +0x77ae310 and +0x77ae340 (`bogdy_game`'s transient pool).
        assert_eq!((POOL_BASE, POOL_ENDS), (0x77a_e310 + 8, 0x77a_e340 + 8));
    }

    #[test]
    fn should_leave_another_build_untouched() {
        let _held = HOOK.lock().unwrap_or_else(PoisonError::into_inner);
        let image = vec![0u8; 64];
        // SAFETY: a buffer of ours, too small for the site.
        unsafe { install(image.as_ptr() as usize, image.len()) };
        assert!(image.iter().all(|&b| b == 0));
        assert_eq!(ORIGINAL.load(Relaxed), 0);
    }
}
