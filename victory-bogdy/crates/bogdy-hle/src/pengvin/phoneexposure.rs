//! `BOGDY_PHONE_EXPOSURE` (off by default; `1`/`on` turns it on, AMD cards
//! only): taking the phone out or putting it away leaves the scene's exposure
//! easing. Ported from PengVIn (`phone_exposure.rs`, GPL-3.0-or-later, see
//! NOTICE.md).
//!
//! The phone's script sets a timecycle modifier as the phone comes up (the
//! blur behind it, through `+0x3c23680`) and clears it as it goes
//! (`+0x3c35f40`). Both end by writing 3 to a counter (`+0x7659800`, through
//! `+0x5b7d8f0`): while it is above 0 the auto exposure (`+0x55530a0`) drops
//! its history and takes its target at once, one frame per count. With the
//! phone in view the target is about half a stop away, so the scene steps
//! brighter or darker on the frame the phone comes or goes.
//!
//! Around the phone's own set and clear the counter gets back what it held.
//! The modifier and its blur stay, and every other set, clear and reset
//! (camera cuts) is the title's.

use std::sync::atomic::Ordering::{Acquire, Relaxed};
use std::sync::atomic::{AtomicI32, AtomicU32, AtomicUsize};

use super::Site;
use crate::patched::Patched;

const SWITCH: &str = "BOGDY_PHONE_EXPOSURE";

/// The set by hash, whole: the modifier looked up, stored with no transition, a reset asked.
const SET: Site = Site {
    at: 0x3c2_3680,
    what: "the timecycle modifier's set",
    bytes: &[
        0x48, 0x83, 0xec, 0x28, 0x89, 0xca, 0x48, 0x8d, 0x0d, 0x33, 0x32, 0xf2, 0x06, 0xe8, 0xae,
        0xe9,
    ],
};
/// `sub rsp, 0x28; mov edx, ecx`.
const SET_HEAD: usize = 6;
const CLEAR: Site = Site {
    at: 0x3c3_5f40,
    what: "the timecycle modifier's clear",
    bytes: &[
        0x48, 0xb8, 0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x80, 0x3f, 0xb9, 0x03, 0x00, 0x00, 0x00,
        0x48,
    ],
};
/// `movabs rax, <none, strength 1>`.
const CLEAR_HEAD: usize = 10;
/// `mov [counter], ecx; ret`.
const REQUEST: Site = Site {
    at: 0x5b7_d8f0,
    what: "the exposure reset's request",
    bytes: &[0x89, 0x0d, 0x0a, 0xbf, 0xad, 0x01, 0xc3],
};
/// The three functions whole and the counter's reader: where, how long, and their FNV-1a.
const WHOLE: [(usize, usize, u64); 3] = [
    (SET.at, 0x30, 0x2ed4_31b6_379c_cea2),
    (CLEAR.at, 0x2c, 0xac2b_57c5_5cde_c7c1),
    (0x555_30a0, 0x1a5, 0x9e59_3af1_0098_09ac),
];

const COUNTER: usize = 0x765_9800;
/// The script's modifier, by index (-1 for none).
const MODIFIER: usize = 0xab4_bb04;
/// What a set and a clear write in the counter.
const ASKED: u32 = 3;
/// The phone's modifier, by hash.
const PHONE: u32 = 0x89fc_4a95;

static TITLES_SET: AtomicUsize = AtomicUsize::new(0);
static TITLES_CLEAR: AtomicUsize = AtomicUsize::new(0);
static BASE: AtomicUsize = AtomicUsize::new(0);
/// The phone's modifier by index, once its set has run.
static PHONE_INDEX: AtomicI32 = AtomicI32::new(-1);

fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
    })
}

/// Runs `call`; for the phone's, `counter` gets back what it held if it now
/// holds the call's own request (a frame that counted in between keeps its count).
fn keeping<T>(counter: &AtomicU32, phone: bool, call: impl FnOnce() -> T) -> T {
    let before = counter.load(Relaxed);
    let got = call();
    if phone {
        let _ = counter.compare_exchange(ASKED, before, Relaxed, Relaxed);
    }
    got
}

/// Whether the modifier `current` is the phone's, whose index is `phone` once known.
fn is_phone(current: i32, phone: i32) -> bool {
    current >= 0 && current == phone
}

fn counter() -> &'static AtomicU32 {
    // SAFETY: the title's aligned word in its mapped data, for the process.
    unsafe { AtomicU32::from_ptr((BASE.load(Relaxed) + COUNTER) as *mut u32) }
}

fn modifier() -> i32 {
    // SAFETY: the title's word in its mapped data.
    unsafe { ((BASE.load(Relaxed) + MODIFIER) as *const i32).read_volatile() }
}

extern "system" fn set(hash: u32) -> u64 {
    type Set = extern "system" fn(u32) -> u64;
    // SAFETY: `detour` stored the function as it was before the hook could be reached.
    let title = unsafe { std::mem::transmute::<usize, Set>(TITLES_SET.load(Acquire)) };
    let got = keeping(counter(), hash == PHONE, || title(hash));
    if hash == PHONE {
        PHONE_INDEX.store(modifier(), Relaxed);
    }
    got
}

extern "system" fn clear() -> u64 {
    type Clear = extern "system" fn() -> u64;
    // SAFETY: as in `set`.
    let title = unsafe { std::mem::transmute::<usize, Clear>(TITLES_CLEAR.load(Acquire)) };
    let phone = is_phone(modifier(), PHONE_INDEX.load(Relaxed));
    keeping(counter(), phone, || title())
}

/// What [`install`] writes over.
pub(crate) fn patched() -> Vec<Patched> {
    vec![SET.first(SET_HEAD), CLEAR.first(CLEAR_HEAD)]
}

/// # Safety
/// The image of `size` bytes at `base` is the supported title build, stays
/// mapped for the rest of the process, and no title thread runs yet.
pub(crate) unsafe fn install(base: usize, size: usize) {
    if !super::on_if_asked(bogdy_core::switches::var(SWITCH).as_deref()) {
        return;
    }
    // SAFETY: the caller's.
    let mut bad = unsafe { super::differing(base, size, &[&SET, &CLEAR, &REQUEST]) };
    for (at, len, hash) in WHOLE {
        // SAFETY: inside the mapped image (checked first).
        if at + len > size
            || fnv(unsafe { std::slice::from_raw_parts((base + at) as *const u8, len) }) != hash
        {
            bad.push(format!("+{at:#x}: not the function expected"));
        }
    }
    if !bad.is_empty() || MODIFIER + 4 > size {
        tracing::warn!(
            "phone exposure ({SWITCH}): left to the title, its bytes differ: {}",
            bad.join("; ")
        );
        return;
    }
    BASE.store(base, Relaxed);
    let hooks = [
        (&SET, SET_HEAD, set as *const () as usize, &TITLES_SET),
        (
            &CLEAR,
            CLEAR_HEAD,
            clear as *const () as usize,
            &TITLES_CLEAR,
        ),
    ];
    for (site, head, hook, original) in hooks {
        // SAFETY: whole instructions with no relative operand, compared above; the hooks have
        // the functions' arguments; nothing runs the title yet.
        if let Err(e) = unsafe {
            bogdy_loader::detour(base + site.at, &site.bytes[..head], &[], hook, original)
        } {
            // The set alone still does its half; the clear steps as the title's.
            tracing::warn!("phone exposure ({SWITCH}): {} not hooked: {e}", site.what);
            return;
        }
    }
    tracing::info!("phone exposure ({SWITCH}): the phone leaves the exposure easing");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_give_the_counter_back_what_it_held_for_the_phone() {
        for (what, phone, before, after, want) in [
            ("nothing pending", true, 0, ASKED, 0),
            ("a cut's reset pending", true, 2, ASKED, 2),
            ("another modifier", false, 0, ASKED, ASKED),
            ("a frame counted it down", true, 0, 2, 2),
        ] {
            let counter = AtomicU32::new(before);
            let got = keeping(&counter, phone, || {
                counter.store(after, Relaxed);
                7
            });
            assert_eq!((got, counter.load(Relaxed)), (7, want), "{what}");
        }
    }

    #[test]
    fn should_know_the_phone_s_modifier_once_it_was_set() {
        assert!(is_phone(3553, 3553));
        assert!(!is_phone(63, 3553), "another modifier");
        assert!(!is_phone(-1, -1), "none set, the phone's not known");
    }

    #[test]
    fn should_read_the_counter_the_request_writes() {
        let rel = i32::from_le_bytes(REQUEST.bytes[2..6].try_into().unwrap());
        assert_eq!((REQUEST.at + 6).wrapping_add_signed(rel as isize), COUNTER);
        assert_eq!(
            fnv(REQUEST.bytes),
            0x6479_7bed_5051_5227,
            "PengVIn's hash of it"
        );
    }
}
