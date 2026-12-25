//! `BOGDY_POOL_FULL_RETURN` (off by default; `1`/`on` turns it on, AMD cards
//! only): a take from one of the title's element pools that finds it full
//! comes back empty instead of ending the title. Ported from larp-more-better
//! (`poolfull.rs`, GPL-3.0-or-later, see NOTICE.md).
//!
//! The take (`+0xc32580`) pops the pool's lock-free free list and makes an
//! element in the slot. With the list empty (head 0x1fffe), or the pool's
//! storage never made, it runs the `int3` at `+0xc32642`. Its other way out,
//! for a key it does not know, returns 0 seven bytes before that, and its four
//! callers (`+0x665418`, `+0x6655f4`, `+0x549d228`, and `+0x1bd8ccd` through
//! its own caller) check for it. So the `int3` becomes a jump to that return, and the
//! take is detoured to count the takes a full pool sent back empty.

use std::sync::atomic::Ordering::{Acquire, Relaxed};
use std::sync::atomic::{AtomicU64, AtomicUsize};

use super::Site;
use crate::patched::Patched;

const SWITCH: &str = "BOGDY_POOL_FULL_RETURN";

/// `push r15; push r14; push rsi; push rdi; push rbp; push rbx`.
const TAKE: Site = Site {
    at: 0xc3_2580,
    what: "the element pool's take",
    bytes: &[0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x55, 0x53],
};
/// `xor edi, edi; jmp <the return>; int3; xor edi, edi`: the last is only
/// reached through the `int3`.
const TRAP: Site = Site {
    at: 0xc3_263b,
    what: "the element pool's trap",
    bytes: &[0x31, 0xff, 0xe9, 0xa6, 0x00, 0x00, 0x00, 0xcc, 0x31, 0xff],
};
/// The `int3` as `jmp -9`, back to the `xor edi, edi` of the empty return.
const TURNED: [u8; 10] = [0x31, 0xff, 0xe9, 0xa6, 0x00, 0x00, 0x00, 0xeb, 0xf7, 0xcc];

/// The global that names the pool.
const POOL: usize = 0xa9e_c960;
/// The head of an empty free list.
const EMPTY: u32 = 0x1_fffe;

/// The head of the title's pool object.
#[repr(C)]
#[derive(Clone, Copy)]
struct Pool {
    storage: usize,
    _stride: u32,
    count: u32,
    taken: u32,
    _pad: [u32; 3],
    head: u32,
}

static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static GLOBAL: AtomicUsize = AtomicUsize::new(0);
static SENT_BACK: AtomicU64 = AtomicU64::new(0);

type Take = extern "system" fn(u32, usize, *const u64, usize, u32) -> usize;

/// The pool, if it is why a take came back empty: full, or without storage.
///
/// # Safety
/// `global` is a readable word that is null or names a pool of the title's.
unsafe fn full(global: usize) -> Option<Pool> {
    // SAFETY: the caller's.
    let pool = unsafe { (global as *const *const Pool).read_volatile() };
    if pool.is_null() {
        return None;
    }
    // SAFETY: the caller's.
    let pool = unsafe { pool.read_volatile() };
    (pool.storage == 0 || pool.head == EMPTY).then_some(pool)
}

extern "system" fn take(
    kind: u32,
    source: usize,
    key: *const u64,
    flag: usize,
    extra: u32,
) -> usize {
    // SAFETY: `detour` stored the function as it was before the hook could be reached.
    let original = unsafe { std::mem::transmute::<usize, Take>(ORIGINAL.load(Acquire)) };
    let got = original(kind, source, key, flag, extra);
    // A take with no key was never for a slot. The title has read the key already.
    // SAFETY: that key; the global is in the mapped image, and the pool it names is the title's.
    if got == 0
        && unsafe { key.read_unaligned() } != 0
        && let Some(pool) = unsafe { full(GLOBAL.load(Relaxed)) }
    {
        let sent_back = SENT_BACK.fetch_add(1, Relaxed) + 1;
        if sent_back.is_power_of_two() {
            tracing::warn!(
                sent_back,
                taken = pool.taken,
                count = pool.count,
                storage = pool.storage != 0,
                "full pool ({SWITCH}): a take came back empty; the title would have ended at +{:#x} \
                 (said at 1, 2, 4, 8, ...)",
                TRAP.at + 7
            );
        }
    }
    got
}

/// What [`install`] writes over.
pub(crate) fn patched() -> Vec<Patched> {
    vec![TAKE.whole(), TRAP.whole()]
}

/// # Safety
/// The image of `size` bytes at `base` is the supported title build, stays
/// mapped for the rest of the process, and no title thread runs yet.
pub(crate) unsafe fn install(base: usize, size: usize) {
    if !super::on_if_asked(super::guard(SWITCH).as_deref()) {
        tracing::info!("full pool ({SWITCH}): off");
        return;
    }
    // SAFETY: the caller's.
    let bad = unsafe { super::differing(base, size, &[&TAKE, &TRAP]) };
    if !bad.is_empty() || POOL + 8 > size {
        tracing::warn!(
            "full pool ({SWITCH}): left as it is, the title's bytes differ: {}",
            bad.join("; ")
        );
        return;
    }
    // SAFETY: as many bytes, compared above and again by `patch`; nothing runs the title yet.
    if let Err(e) = unsafe { bogdy_loader::patch(base + TRAP.at, TRAP.bytes, &TURNED) } {
        tracing::warn!("full pool ({SWITCH}): the trap not turned: {e}");
        return;
    }
    GLOBAL.store(base + POOL, Relaxed);
    let hook = take as *const () as usize;
    // SAFETY: whole instructions with no relative operand, compared above; `take` has the
    // function's arguments; nothing runs the title yet.
    match unsafe { bogdy_loader::detour(base + TAKE.at, TAKE.bytes, &[], hook, &ORIGINAL) } {
        Ok(()) => tracing::info!("full pool ({SWITCH}): a take from a full pool comes back empty"),
        // The turned trap stands alone.
        Err(e) => {
            tracing::warn!("full pool ({SWITCH}): placed, but its takes are not counted: {e}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_turn_the_trap_and_nothing_else_that_runs() {
        assert_eq!(TURNED.len(), TRAP.bytes.len());
        assert_eq!(TURNED[..7], TRAP.bytes[..7]);
        assert_eq!((TRAP.bytes[7], TURNED[7]), (0xcc, 0xeb));
        // The jump ends at the empty return's first byte.
        assert_eq!(9 + TURNED[8] as i8 as isize, 0);
    }

    #[test]
    fn should_tell_a_full_pool_from_an_unknown_key() {
        assert_eq!(std::mem::offset_of!(Pool, head), 0x20);
        assert_eq!(std::mem::offset_of!(Pool, count), 0xc);
        let pool = Pool {
            storage: 0x1000,
            _stride: 0x130,
            count: 8,
            taken: 8,
            _pad: [0; 3],
            head: EMPTY,
        };
        let seen = |pool: &Pool| {
            let global = pool as *const Pool;
            // SAFETY: a global and a pool of ours.
            unsafe { full(&raw const global as usize) }.is_some()
        };
        assert!(seen(&pool));
        assert!(!seen(&Pool { head: 3, ..pool }), "room left");
        assert!(
            seen(&Pool {
                head: 3,
                storage: 0,
                ..pool
            }),
            "no storage"
        );
        let none = 0usize;
        // SAFETY: a null global of ours.
        assert!(unsafe { full(&raw const none as usize) }.is_none());
    }

    /// Code of ours in a page of its own.
    fn code(bytes: &[u8]) -> usize {
        use windows_sys::Win32::System::Memory::{
            MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc,
        };
        let kind = MEM_COMMIT | MEM_RESERVE;
        // SAFETY: a fresh page, filled within its size.
        unsafe {
            let page = VirtualAlloc(std::ptr::null(), 4096, kind, PAGE_EXECUTE_READWRITE);
            assert!(!page.is_null());
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), page.cast(), bytes.len());
            page as usize
        }
    }

    /// `(enter at the trap?) -> rdi`, around the site: what follows it answers 7
    /// (it must not be reached), the empty return answers `rdi`.
    #[test]
    fn should_come_back_with_zero_where_it_trapped() {
        const SITE: usize = 0x20;
        let mut all = vec![0xcc; SITE + 7 + 0xa6 + 8];
        // push rdi; mov edi, 5; jmp <the site's int3>
        let head = [0x57, 0xbf, 5, 0, 0, 0, 0xeb, (SITE + 7 - 8) as u8];
        all[..head.len()].copy_from_slice(&head);
        all[SITE..SITE + 10].copy_from_slice(TRAP.bytes);
        // mov rax, rdi; pop rdi; ret
        all[SITE + 7 + 0xa6..][..5].copy_from_slice(&[0x48, 0x89, 0xf8, 0x5f, 0xc3]);
        let at = code(&all);
        // SAFETY: the site's bytes in a page of ours that nothing runs yet.
        unsafe { bogdy_loader::patch(at + SITE, TRAP.bytes, &TURNED) }.unwrap();
        // SAFETY: the function above: no arguments, one word back.
        let run = unsafe { std::mem::transmute::<usize, extern "system" fn() -> usize>(at) };
        assert_eq!(run(), 0);
    }
}
