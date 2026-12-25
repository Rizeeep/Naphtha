//! `BOGDY_TITLE_GUARDS` (off until a round in the game has passed; `1`/`on`
//! turns all of them on, AMD cards only): three places where the title reads a null, although its own code
//! beside them has an answer for "nothing there". Each guard gives that
//! answer, and does nothing else: with the object there, the title runs the
//! instructions it always ran.
//!
//! 1. **A null interior bounds pointer** (`+0x50E7329`): the slot is given
//!    an empty box, which the title's next compare passes over. PengVIn.
//! 2. **A cleared object among 36** (`+0x4E5984B`, `0xc0000005` reading
//!    `0x40`, #514 after a pause of 30 minutes): a test of whether every
//!    part is done passes over an empty slot; a slot whose object has been
//!    cleared (a null vtable) is passed over too. The same update reads the
//!    vtable again (`+0x4E59BCA`, `+0x4E5978C`), and so do the removal of a
//!    slot (`+0x7ACF6`) and the four commands to one part (`+0x4EEE4EC`,
//!    `+0x4EEE543`, the loop's `+0x4EEE65A`/`+0x4EEE682`, `+0x4EEE6ED`): each
//!    treats it as the empty slot it has an answer for. Eight places,
//!    #514's written last. Our own.
//! 3. **A list with no storage** (`+0x4DB9AD6`, `0xc0000005` writing `0x4`,
//!    #481): the entry is not added and the list's count is left as it was,
//!    so that its reader finds it empty. The same function adds an entry in a
//!    second place, for a list with a filter (`+0x4DB9B52`), written first. Our own.
//!
//! The bytes of all the places of 2, and of 3, are compared before the first of
//! them is written: on other bytes none goes in. If a write itself fails, those
//! after it are left out and the ones before it stay, each right on its own; the
//! log then says `not placed whole` and at which place.
//!
//! 2 and 3 come from two reports and the disassembly of the build; neither
//! was seen to happen here. The places of 2 are every read of the vtable through
//! the 36 slots that a search of the title's code found (`[object+8*i+0x508]`).
//! Not known: what cleared the object, and whether the title keeps its address
//! anywhere else; a cleared part is passed over, not repaired. How often each
//! guard acted is in the log (`title guards: ...`).
//!
//! The `int3`s of a full element pool, of too few parallel-for contexts and of
//! constants uploaded before their ring have files and switches of their own
//! (`poolfull.rs`, `jobcontexts.rs`, `cbufguard.rs`). This switch at `1` or `0`
//! turns on or off those of them that have no value set (`super::guard`).

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use super::Site;
use crate::patched::Patched;

pub(super) const SWITCH: &str = "BOGDY_TITLE_GUARDS";

/// From the load of the slot's pointer to the jump on the compare's result.
const BOUNDS: Site = Site {
    at: 0x50e_7321,
    what: "the scan of the interior bounds",
    bytes: &[
        0x4a, 0x8b, 0x8c, 0x2b, 0x88, 0x01, 0x00, 0x00, 0xe8, 0xe2, 0x02, 0x00, 0x00, 0xc5, 0xf8, 0x28, 0x08, 0xc5,
        0xf8, 0x28, 0x50, 0x10, 0xc5, 0xf0, 0xc2, 0xc2, 0x02, 0xc5, 0xf8, 0x50, 0xc0, 0xf6, 0xd0, 0xa8, 0x07, 0x0f,
        0x85, 0x9c, 0x00, 0x00, 0x00,
    ],
};
const BOUNDS_CALL: usize = BOUNDS.at + 8;
/// `lea rax, [rcx+0x70]; ret`.
const BOUNDS_OF: Site = Site {
    at: 0x50e_7610,
    what: "the bounds of a slot's object",
    bytes: &[0x48, 0x8d, 0x41, 0x70, 0xc3],
};

/// `mov rax, [rcx]; mov rax, [rax+0x40]`: the test each of 36 objects answers.
const PART: Site = Site {
    at: 0x4e5_9848,
    what: "the test of one of 36 parts",
    bytes: &[0x48, 0x8b, 0x01, 0x48, 0x8b, 0x40, 0x40],
};
/// The update of the 36 parts: `mov edx, [rbx+0x14]; cmp edx, [rsp+0x18c]`, on a slot that is not
/// empty, before the call whose callee reads the vtable (`+0x4E59BCA`).
const UPDATE: Site = Site {
    at: 0x4e5_9ab6,
    what: "the update of one of 36 parts",
    bytes: &[0x8b, 0x53, 0x14, 0x3b, 0x94, 0x24, 0x8c, 0x01, 0x00, 0x00],
};
/// Where that loop goes on: `inc r14; cmp r14, 0x24`.
const UPDATE_NEXT: Site =
    Site { at: 0x4e5_9aa0, what: "the next of 36 parts", bytes: &[0x49, 0xff, 0xc6, 0x49, 0x83, 0xfe, 0x24] };
/// Once all are done: `mov rax, [rcx]; call [rax+0x18]`.
const IDLE: Site =
    Site { at: 0x4e5_9789, what: "the rest of one of 36 parts", bytes: &[0x48, 0x8b, 0x01, 0xff, 0x50, 0x18] };
/// `mov rax, [rcx]; call [rax+0x20]`: the removal of a slot asks its object first.
const REMOVE: Site =
    Site { at: 0x7_acf3, what: "the removal of one of 36 parts", bytes: &[0x48, 0x8b, 0x01, 0xff, 0x50, 0x20] };
/// `mov qword [rsi+rdi*8+0x508], 0`: the removal of a slot that needs nothing more.
const REMOVE_EMPTY: Site = Site {
    at: 0x7_ad3d,
    what: "the emptying of a slot",
    bytes: &[0x48, 0xc7, 0x84, 0xfe, 0x08, 0x05, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
};
/// `mov rax, [rcx]; vmovss xmm2, [rsi+8]`: a command with a number for one part.
const SET_FLOAT: Site = Site {
    at: 0x4ee_e4da,
    what: "a number's command to one of 36 parts",
    bytes: &[0x48, 0x8b, 0x01, 0xc5, 0xfa, 0x10, 0x56, 0x08],
};
/// `mov rax, [rcx]; mov edx, [rsi+4]`: the same with a whole number.
const SET_WHOLE: Site = Site {
    at: 0x4ee_e532,
    what: "a whole number's command to one of 36 parts",
    bytes: &[0x48, 0x8b, 0x01, 0x8b, 0x56, 0x04],
};
/// `cmp qword [rdi+rax*8+0x508], 0`, before the loop over a command's many values.
const SET_MANY: Site = Site {
    at: 0x4ee_e60a,
    what: "a command of many values to one of 36 parts",
    bytes: &[0x48, 0x83, 0xbc, 0xc7, 0x08, 0x05, 0x00, 0x00, 0x00],
};
/// `test rcx, rcx; jz` to [`SET_DONE`]: a command with data.
const SET_DATA: Site = Site {
    at: 0x4ee_e6da,
    what: "a command with data to one of 36 parts",
    bytes: &[0x48, 0x85, 0xc9, 0x0f, 0x84, 0xeb, 0xfe, 0xff, 0xff],
};
/// Where a command to an empty slot goes: the function's end.
const SET_DONE: Site = Site {
    at: 0x4ee_e5ce,
    what: "the end of the commands",
    bytes: &[0x90, 0x48, 0x81, 0xc4, 0x90, 0x00, 0x00, 0x00],
};
/// `lea rax, [r8+r8*2]; mov [rdx+rax*4+4], edi`: an entry's first write.
const ENTRY: Site = Site {
    at: 0x4db_9ad2,
    what: "the write of a list's new entry",
    bytes: &[0x4b, 0x8d, 0x04, 0x40, 0x89, 0x7c, 0x82, 0x04],
};
/// Where the loop over the entries goes on.
const ENTRY_NEXT: usize = 0x4db_9ae7;
/// `lea rax, [rdx+rdx*2]; mov [rcx+rax*4+4], edi`: the same write, for a list with a filter.
const FILTERED: Site = Site {
    at: 0x4db_9b4e,
    what: "the write of a filtered list's new entry",
    bytes: &[0x48, 0x8d, 0x04, 0x52, 0x89, 0x7c, 0x81, 0x04],
};
/// `mov rcx, r12`, and back to [`ENTRY_NEXT`].
const FILTERED_NEXT: Site = Site {
    at: 0x4db_9b63,
    what: "the end of a filtered list's new entry",
    bytes: &[0x4c, 0x89, 0xe1, 0xe9, 0x7c, 0xff, 0xff, 0xff],
};

/// The places a guard answers at, in the order of [`NAMES`].
const PLACES: usize = 10;
/// How often each acted.
static ACTED: [AtomicU64; PLACES] = [const { AtomicU64::new(0) }; PLACES];
const NAMES: [&str; PLACES] = [
    "null interior bounds passed over (+0x50e7329)",
    "cleared parts passed over (+0x4e5984b)",
    "entries of a list with no storage left out (+0x4db9ad6)",
    "cleared parts not updated (+0x4e59bca)",
    "cleared parts passed over once all were done (+0x4e5978c)",
    "cleared parts taken out of their slot (+0x7acf6)",
    "numbers for a cleared part left out (+0x4eee4ec, +0x4eee543)",
    "many values for a cleared part left out (+0x4eee65a, +0x4eee682)",
    "data for a cleared part left out (+0x4eee6ed)",
    "entries of a filtered list with no storage left out (+0x4db9b52)",
];
const NO_BOUNDS: usize = 0;
const CLEARED_PART: usize = 1;
const NO_STORAGE: usize = 2;
const CLEARED_UPDATE: usize = 3;
const CLEARED_IDLE: usize = 4;
const CLEARED_REMOVE: usize = 5;
const CLEARED_NUMBER: usize = 6;
const CLEARED_MANY: usize = 7;
const CLEARED_DATA: usize = 8;
const NO_FILTERED_STORAGE: usize = 9;

/// A box whose least is above its most: the title's compare refuses it.
#[repr(C, align(16))]
struct EmptyBox([[f32; 4]; 2]);
static EMPTY_BOX: EmptyBox = EmptyBox([[1.0, 1.0, 1.0, 0.0], [-1.0, -1.0, -1.0, 0.0]]);

extern "system" fn bounds(object: usize) -> usize {
    if object != 0 {
        return object + 0x70;
    }
    ACTED[NO_BOUNDS].fetch_add(1, Ordering::Relaxed);
    (&raw const EMPTY_BOX) as usize
}

/// ```text
/// mov rax, [rcx]; test rax, rax; jz none
/// mov rax, [rax+0x40]; ret
/// none: mov rax, <count>; lock inc qword [rax]; mov rax, rbx; ret
/// ```
/// `rbx` is the method the title compares the answer with next, and which
/// says "nothing to do": the slot is passed over by the title's own code.
fn part_stub(count: usize) -> Vec<u8> {
    let mut code = vec![0x48, 0x8b, 0x01, 0x48, 0x85, 0xc0, 0x74, 0x05, 0x48, 0x8b, 0x40, 0x40, 0xc3, 0x48, 0xb8];
    code.extend((count as u64).to_le_bytes());
    code.extend([0xf0, 0x48, 0xff, 0x00, 0x48, 0x89, 0xd8, 0xc3]);
    code
}

/// ```text
/// test rdx, rdx; jz none
/// lea rax, [r8+r8*2]; mov [rdx+rax*4+4], edi; ret
/// none: mov rax, [rcx+8]; mov [rax+0x30], r8d       ; the count as it was
///       mov rax, <count>; lock inc qword [rax]
///       add qword [rsp], <to the next entry>; ret
/// ```
/// `rax` is written by the title's next instruction on both ways out.
fn entry_stub(count: usize) -> Vec<u8> {
    let mut code = vec![0x48, 0x85, 0xd2, 0x74, 0x09];
    code.extend(ENTRY.bytes);
    code.push(0xc3);
    code.extend([0x48, 0x8b, 0x41, 0x08, 0x44, 0x89, 0x40, 0x30, 0x48, 0xb8]);
    code.extend((count as u64).to_le_bytes());
    code.extend([0xf0, 0x48, 0xff, 0x00]);
    code.extend([0x48, 0x83, 0x04, 0x24, (ENTRY_NEXT - (ENTRY.at + 5)) as u8, 0xc3]);
    code
}

/// `mov rax, <count>; lock inc qword [rax]`.
fn counted(count: usize) -> Vec<u8> {
    let mut code = vec![0x48, 0xb8];
    code.extend((count as u64).to_le_bytes());
    code.extend([0xf0, 0x48, 0xff, 0x00]);
    code
}

/// `add qword [rsp], <from the call at `site` to `to`>; ret`: the stub called over `site`'s
/// first five bytes goes back to `to`.
fn back_to(site: &Site, to: usize) -> Vec<u8> {
    let by = to as i64 - (site.at + 5) as i64;
    let mut code = vec![0x48, 0x81, 0x04, 0x24];
    code.extend(i32::try_from(by).expect("a place of the same function").to_le_bytes());
    code.push(0xc3);
    code
}

/// `cmp qword [rbx], 0; je none; <the title's two>; ret; none: ...`, on to the next part. The
/// stack is eight bytes lower in the stub, and the title's next jump is on the compare's flags.
fn update_stub(count: usize) -> Vec<u8> {
    let mut code = vec![0x48, 0x83, 0x3b, 0x00, 0x74, 0x0b];
    code.extend([0x8b, 0x53, 0x14, 0x3b, 0x94, 0x24, 0x94, 0x01, 0x00, 0x00, 0xc3]);
    code.extend(counted(count));
    code.extend(back_to(&UPDATE, UPDATE_NEXT.at));
    code
}

/// `mov rax, [rcx]; test rax, rax; jz none; jmp [rax+<method>]; none: ...; ret`: the
/// method returns to the title itself.
fn idle_stub(count: usize) -> Vec<u8> {
    let mut code = vec![0x48, 0x8b, 0x01, 0x48, 0x85, 0xc0, 0x74, 0x03, 0xff, 0x60, 0x18];
    code.extend(counted(count));
    code.push(0xc3);
    code
}

/// As [`idle_stub`]; with nothing there, on to where the title empties the slot. The object is not
/// freed: whoever cleared it has done with it, and a second time would be worse than a leak.
fn remove_stub(count: usize) -> Vec<u8> {
    let mut code = vec![0x48, 0x8b, 0x01, 0x48, 0x85, 0xc0, 0x74, 0x03, 0xff, 0x60, 0x20];
    code.extend(counted(count));
    code.extend(back_to(&REMOVE, REMOVE_EMPTY.at));
    code
}

/// `mov rax, [rcx]; test rax, rax; jz none; <the rest of the site>; ret; none: ...`, on to
/// [`SET_DONE`], where the title goes for an empty slot.
fn number_stub(site: &Site, count: usize) -> Vec<u8> {
    let rest = &site.bytes[3..];
    let mut code = vec![0x48, 0x8b, 0x01, 0x48, 0x85, 0xc0, 0x74, rest.len() as u8 + 1];
    code.extend(rest);
    code.push(0xc3);
    code.extend(counted(count));
    code.extend(back_to(site, SET_DONE.at));
    code
}

/// ```text
/// mov rax, [rdi+rax*8+0x508]; test rax, rax; jz out
/// cmp qword [rax], 0; jne out
/// mov rax, <count>; lock inc qword [rax]; xor eax, eax
/// out: ret
/// ```
/// The title's next jump is on the zero flag, set for an empty slot; it writes `rax` before it reads it.
fn many_stub(count: usize) -> Vec<u8> {
    let mut code = vec![0x48, 0x8b, 0x84, 0xc7, 0x08, 0x05, 0x00, 0x00, 0x48, 0x85, 0xc0, 0x74, 0x16];
    code.extend([0x48, 0x83, 0x38, 0x00, 0x75, 0x10]);
    code.extend(counted(count));
    code.extend([0x31, 0xc0, 0xc3]);
    code
}

/// `test rcx, rcx; jz empty; cmp qword [rcx], 0; je none; ret; none: ...; empty: ...`, both on
/// to [`SET_DONE`].
fn data_stub(count: usize) -> Vec<u8> {
    let mut code = vec![0x48, 0x85, 0xc9, 0x74, 0x15, 0x48, 0x83, 0x39, 0x00, 0x74, 0x01, 0xc3];
    code.extend(counted(count));
    code.extend(back_to(&SET_DATA, SET_DONE.at));
    code
}

/// ```text
/// test rcx, rcx; jz none
/// lea rax, [rdx+rdx*2]; mov [rcx+rax*4+4], edi; ret
/// none: mov rax, [r12+8]; mov [rax+0x30], edx       ; the count as it was
///       ...                                         ; on to the next entry
/// ```
/// `rax`, `rcx` and `rdx` are written by the title before it reads them again.
fn filtered_stub(count: usize) -> Vec<u8> {
    let mut code = vec![0x48, 0x85, 0xc9, 0x74, 0x09];
    code.extend(FILTERED.bytes);
    code.push(0xc3);
    code.extend([0x49, 0x8b, 0x44, 0x24, 0x08, 0x89, 0x50, 0x30]);
    code.extend(counted(count));
    code.extend(back_to(&FILTERED, FILTERED_NEXT.at));
    code
}

/// The stubs of a cleared part's eight places, `count(i)` the address of `ACTED[i]`. The test #514
/// stopped at is the last: if one before it cannot be written, it is not put in either (those already in stay).
fn cleared_part(count: impl Fn(usize) -> usize) -> [(&'static Site, Vec<u8>); 8] {
    [
        (&UPDATE, update_stub(count(CLEARED_UPDATE))),
        (&IDLE, idle_stub(count(CLEARED_IDLE))),
        (&REMOVE, remove_stub(count(CLEARED_REMOVE))),
        (&SET_FLOAT, number_stub(&SET_FLOAT, count(CLEARED_NUMBER))),
        (&SET_WHOLE, number_stub(&SET_WHOLE, count(CLEARED_NUMBER))),
        (&SET_MANY, many_stub(count(CLEARED_MANY))),
        (&SET_DATA, data_stub(count(CLEARED_DATA))),
        (&PART, part_stub(count(CLEARED_PART))),
    ]
}

/// The same for the two writes of a list's new entry.
fn no_storage(count: impl Fn(usize) -> usize) -> [(&'static Site, Vec<u8>); 2] {
    [
        (&FILTERED, filtered_stub(count(NO_FILTERED_STORAGE))),
        (&ENTRY, entry_stub(count(NO_STORAGE))),
    ]
}

/// What the guards did since the last look, for the log; `None`: nothing.
fn line(now: [u64; PLACES], before: [u64; PLACES]) -> Option<String> {
    let said: Vec<String> = NAMES
        .iter()
        .zip(now.iter().zip(before))
        .filter(|(_, (now, before))| **now != *before)
        .map(|(name, (now, _))| format!("{now} {name}"))
        .collect();
    (!said.is_empty()).then(|| said.join("; "))
}

fn acted() -> [u64; PLACES] {
    std::array::from_fn(|i| ACTED[i].load(Ordering::Relaxed))
}

/// What [`install`] writes over.
pub(crate) fn patched() -> Vec<Patched> {
    let mut all = vec![Patched::new(BOUNDS_CALL, 5, BOUNDS.what)];
    all.extend(cleared_part(|_| 0).iter().map(|(site, _)| site.whole()));
    all.extend(no_storage(|_| 0).iter().map(|(site, _)| site.whole()));
    all
}

/// # Safety
/// The image of `size` bytes at `base` is the supported title build, stays
/// mapped, and no title thread runs yet.
pub(crate) unsafe fn install(base: usize, len: usize) {
    if !super::on_if_asked(bogdy_core::switches::var(SWITCH).as_deref()) {
        tracing::info!("title guards ({SWITCH}): off");
        return;
    }
    let whole = |sites: &[&Site]| {
        // SAFETY: the caller's.
        let bad = unsafe { super::differing(base, len, sites) };
        if bad.is_empty() { Ok(()) } else { Err(format!("the title's bytes differ: {}", bad.join("; "))) }
    };
    let count = |i: usize| (&raw const ACTED[i]) as usize;
    let text = |e: bogdy_loader::DetourError| e.to_string();
    // Every site's bytes and those where a stub goes on are compared before the first is written;
    // a write that fails leaves the earlier ones in.
    let stubs = |sites: &[(&Site, Vec<u8>)], landings: &[&Site]| {
        whole(&sites.iter().map(|(site, _)| *site).chain(landings.iter().copied()).collect::<Vec<_>>())?;
        for (site, stub) in sites {
            // SAFETY: the caller's; whole instructions that no branch enters but at their first (read in
            // the title's code), and the stub does what they did.
            unsafe { bogdy_loader::call_stub(base + site.at, site.bytes, stub) }
                .map_err(|e| format!("+{:#x} ({}): {e}", site.at, site.what))?;
        }
        Ok(())
    };
    let placed: [(&str, Result<(), String>); 3] = [
        ("interior bounds", whole(&[&BOUNDS, &BOUNDS_OF]).and_then(|()| {
            // SAFETY: the caller's; the bytes are compared above and again by the loader.
            unsafe {
                bogdy_loader::call_site(base + BOUNDS_CALL, &[0xe8, 0xe2, 0x02, 0x00, 0x00], bounds as *const () as usize)
            }
            .map_err(text)
        })),
        ("a cleared part", stubs(&cleared_part(count), &[&UPDATE_NEXT, &REMOVE_EMPTY, &SET_DONE])),
        ("a list with no storage", stubs(&no_storage(count), &[&FILTERED_NEXT])),
    ];
    let mut on = Vec::new();
    for (name, result) in &placed {
        match result {
            Ok(()) => on.push(*name),
            Err(why) => tracing::warn!("title guards ({SWITCH}): not placed whole for {name}: {why}"),
        }
    }
    if on.is_empty() {
        return;
    }
    tracing::info!("title guards ({SWITCH}): placed for {}", on.join(", "));
    let spawned = std::thread::Builder::new().name("bogdy-guards".into()).spawn(|| {
        let mut told = [0; PLACES];
        loop {
            std::thread::sleep(Duration::from_secs(30));
            let now = acted();
            if let Some(said) = line(now, told) {
                tracing::warn!("title guards: since the start {said}; the title would have closed at the first of them");
                told = now;
            }
        }
    });
    if let Err(e) = spawned {
        tracing::warn!("title guards: no thread to say what they do: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc,
    };

    /// `code` on a page of its own that runs (kept: a test's page).
    fn runnable(code: &[u8]) -> usize {
        // SAFETY: a fresh page of ours, larger than the code.
        unsafe {
            let page = VirtualAlloc(std::ptr::null(), 4096, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE).cast::<u8>();
            assert!(!page.is_null() && code.len() < 4096);
            std::ptr::copy_nonoverlapping(code.as_ptr(), page, code.len());
            page as usize
        }
    }

    #[test]
    fn should_give_a_null_object_a_box_the_compare_refuses() {
        assert_eq!(bounds(0x1000), 0x1070);
        let empty = bounds(0);
        assert_eq!(empty, (&raw const EMPTY_BOX) as usize);
        assert_eq!(empty % 16, 0);
        assert!((0..3).all(|i| EMPTY_BOX.0[0][i] > EMPTY_BOX.0[1][i]));
        let to = i32::from_le_bytes(BOUNDS.bytes[9..13].try_into().unwrap()) as i64;
        assert_eq!((BOUNDS_CALL + 5) as i64 + to, BOUNDS_OF.at as i64);
    }

    #[test]
    fn should_answer_for_a_cleared_part_with_the_method_the_title_passes_over() {
        let count = AtomicU64::new(0);
        // f(object, method): rbx = method, as in the title's loop.
        let mut code = vec![0x53, 0x48, 0x89, 0xd3, 0xe8, 2, 0, 0, 0, 0x5b, 0xc3];
        code.extend(part_stub((&raw const count) as usize));
        // SAFETY: the code above, which follows the calling convention.
        let f: extern "system" fn(*const usize, usize) -> usize = unsafe { std::mem::transmute(runnable(&code)) };
        let mut vtable = [0usize; 9];
        vtable[8] = 0x1234;
        let live = [vtable.as_ptr() as usize];
        let cleared = [0usize];
        assert_eq!(f(live.as_ptr(), 0x77), 0x1234, "the title's own answer");
        assert_eq!(count.load(Ordering::Relaxed), 0);
        assert_eq!(f(cleared.as_ptr(), 0x77), 0x77);
        assert_eq!(count.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn should_leave_out_an_entry_with_nowhere_to_go_and_put_the_count_back() {
        assert_eq!(ENTRY.at + 5 + 0x10, ENTRY_NEXT);
        let count = AtomicU64::new(0);
        // f(owner, storage, index, value) -> 1 written, 2 left out: the call
        // returns to `mov eax, 1`, or 0x10 further on to `mov eax, 2`.
        let mut code = vec![0x57, 0x44, 0x89, 0xcf]; // push rdi; mov edi, r9d
        let after_call = code.len() + 5;
        let written = [0xb8, 1, 0, 0, 0, 0x5f, 0xc3];
        let left_out = [0xb8, 2, 0, 0, 0, 0x5f, 0xc3];
        let mut rest = vec![0xcc; 0x10 + left_out.len()];
        rest[..written.len()].copy_from_slice(&written);
        rest[0x10..].copy_from_slice(&left_out);
        code.push(0xe8);
        code.extend((rest.len() as u32).to_le_bytes());
        assert_eq!(code.len(), after_call);
        code.extend(&rest);
        code.extend(entry_stub((&raw const count) as usize));
        // SAFETY: the code above, which follows the calling convention.
        let f: extern "system" fn(*const usize, *mut u32, u32, u32) -> u32 =
            unsafe { std::mem::transmute(runnable(&code)) };
        let mut list = [0u32; 16];
        let mut storage = [0u32; 12];
        let owner = [0usize, list.as_mut_ptr() as usize];
        // The title has already counted the new entry.
        list[12] = 3;
        assert_eq!(f(owner.as_ptr(), storage.as_mut_ptr(), 2, 0xabcd), 1);
        assert_eq!((storage[7], list[12], count.load(Ordering::Relaxed)), (0xabcd, 3, 0));
        assert_eq!(f(owner.as_ptr(), std::ptr::null_mut(), 2, 0xabcd), 2);
        assert_eq!((list[12], count.load(Ordering::Relaxed)), (2, 1));
    }

    /// The registers and the stack's one word a stub is entered with, and what it left.
    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct Regs {
        rbx: usize,
        rsi: usize,
        rdi: usize,
        r12: usize,
        rcx: usize,
        /// `[rsp+0x18c]` of the title's frame.
        word: u64,
        rdx: u64,
        rax: u64,
        out_rax: u64,
        out_zero: u64,
        out_rdx: u64,
        out_xmm2: u64,
    }

    /// Runs `stub` as the call over `site` does: 1, it came back behind the call; 2, at `to`.
    fn run(site: &Site, stub: &[u8], to: Option<usize>, regs: &mut Regs) -> u32 {
        const CALL: usize = 0x400;
        const STUB: usize = 0x800;
        const END: [usize; 2] = [0xa00, 0xb00];
        let mut code = vec![0xcc; 0xc00];
        let mut put = |at: usize, bytes: &[u8]| code[at..at + bytes.len()].copy_from_slice(bytes);
        let to_rel = |from: usize, to: usize| (to as i32 - (from + 5) as i32).to_le_bytes();
        let jump = |from: usize, to: usize| [&[0xe9][..], &to_rel(from, to)].concat();
        // push rbx, rsi, rdi, r12, r15; sub rsp, 0x200; r15 = the registers; load them.
        let enter = [
            &[0x53, 0x56, 0x57, 0x41, 0x54, 0x41, 0x57, 0x48, 0x81, 0xec, 0, 2, 0, 0, 0x49, 0x89, 0xcf][..],
            &[0x49, 0x8b, 0x1f, 0x49, 0x8b, 0x77, 0x08, 0x49, 0x8b, 0x7f, 0x10, 0x4d, 0x8b, 0x67, 0x18],
            &[0x41, 0x8b, 0x47, 0x28, 0x89, 0x84, 0x24, 0x8c, 0x01, 0, 0],
            &[0x49, 0x8b, 0x4f, 0x20, 0x49, 0x8b, 0x57, 0x30, 0x49, 0x8b, 0x47, 0x38],
        ]
        .concat();
        put(0, &enter);
        put(enter.len(), &jump(enter.len(), CALL));
        put(CALL, &[&[0xe8][..], &to_rel(CALL, STUB)].concat());
        put(CALL + 5, &jump(CALL + 5, END[0]));
        if let Some(to) = to {
            let at = CALL + to - site.at;
            put(at, &jump(at, END[1]));
        }
        for (i, at) in END.into_iter().enumerate() {
            // sete [r15+0x48]; keep rax, rdx and xmm2; mov eax, i + 1; undo.
            let leave = [
                &[0x41, 0x0f, 0x94, 0x47, 0x48, 0x49, 0x89, 0x47, 0x40, 0x49, 0x89, 0x57, 0x50][..],
                &[0xf3, 0x41, 0x0f, 0x11, 0x57, 0x58, 0xb8, i as u8 + 1, 0, 0, 0],
                &[0x48, 0x81, 0xc4, 0, 2, 0, 0, 0x41, 0x5f, 0x41, 0x5c, 0x5f, 0x5e, 0x5b, 0xc3],
            ]
            .concat();
            put(at, &leave);
        }
        put(STUB, stub);
        // SAFETY: the code above, which follows the calling convention.
        let f: extern "system" fn(*mut Regs) -> u32 = unsafe { std::mem::transmute(runnable(&code)) };
        f(regs)
    }

    /// An object of the title's with a vtable that has `method` in every place, and a cleared one.
    fn objects(method: usize) -> (Vec<usize>, [usize; 8], [usize; 8]) {
        let vtable = vec![method; 16];
        let mut live = [0; 8];
        live[0] = vtable.as_ptr() as usize;
        (vtable, live, [0; 8])
    }

    extern "system" fn answers(object: *const usize) -> usize {
        // SAFETY: the test's object.
        0x100 + unsafe { *object.add(1) }
    }

    #[test]
    fn should_update_a_live_part_and_go_on_past_a_cleared_one() {
        let count = AtomicU64::new(0);
        let stub = update_stub((&raw const count) as usize);
        let (_vtable, mut live, cleared) = objects(1);
        live[2] = 7 << 32; // [rbx+0x14]
        for (word, zero) in [(7, 1), (8, 0)] {
            let mut regs = Regs { rbx: live.as_ptr() as usize, word, ..Regs::default() };
            assert_eq!(run(&UPDATE, &stub, Some(UPDATE_NEXT.at), &mut regs), 1);
            assert_eq!((regs.out_rdx, regs.out_zero, count.load(Ordering::Relaxed)), (7, zero, 0));
        }
        let mut regs = Regs { rbx: cleared.as_ptr() as usize, ..Regs::default() };
        assert_eq!(run(&UPDATE, &stub, Some(UPDATE_NEXT.at), &mut regs), 2);
        assert_eq!(count.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn should_call_a_live_parts_method_and_no_cleared_ones() {
        let count = AtomicU64::new(0);
        let at = (&raw const count) as usize;
        let (_vtable, mut live, cleared) = objects(answers as *const () as usize);
        live[1] = 5;
        // Cleared: behind the call when all are done, at the slot's emptying when it is removed.
        for (site, stub, to, end) in
            [(&IDLE, idle_stub(at), None, 1), (&REMOVE, remove_stub(at), Some(REMOVE_EMPTY.at), 2)]
        {
            count.store(0, Ordering::Relaxed);
            let mut regs = Regs { rcx: live.as_ptr() as usize, ..Regs::default() };
            assert_eq!(run(site, &stub, to, &mut regs), 1, "{}", site.what);
            assert_eq!((regs.out_rax, count.load(Ordering::Relaxed)), (0x105, 0), "{}", site.what);
            let mut regs = Regs { rcx: cleared.as_ptr() as usize, ..Regs::default() };
            assert_eq!(run(site, &stub, to, &mut regs), end, "{}", site.what);
            assert_eq!(count.load(Ordering::Relaxed), 1, "{}", site.what);
        }
    }

    #[test]
    fn should_leave_out_a_command_to_a_cleared_part_as_to_an_empty_slot() {
        let count = AtomicU64::new(0);
        let at = (&raw const count) as usize;
        let done = Some(SET_DONE.at);
        let (vtable, live, cleared) = objects(1);
        let command = [0u32, 0x1234, 2.5f32.to_bits(), 0];
        let regs = |object: *const usize| Regs {
            rcx: object as usize,
            rsi: command.as_ptr() as usize,
            ..Regs::default()
        };
        for site in [&SET_FLOAT, &SET_WHOLE] {
            let stub = number_stub(site, at);
            count.store(0, Ordering::Relaxed);
            let mut r = regs(live.as_ptr());
            assert_eq!(run(site, &stub, done, &mut r), 1, "{}", site.what);
            assert_eq!((r.out_rax as usize, count.load(Ordering::Relaxed)), (vtable.as_ptr() as usize, 0));
            if site.at == SET_WHOLE.at {
                assert_eq!(r.out_rdx, 0x1234);
            } else {
                assert_eq!(r.out_xmm2 as u32, command[2]);
            }
            assert_eq!(run(site, &stub, done, &mut regs(cleared.as_ptr())), 2, "{}", site.what);
            assert_eq!(count.load(Ordering::Relaxed), 1);
        }
        // With data: an empty slot leaves too, and is not counted.
        let stub = data_stub(at);
        count.store(0, Ordering::Relaxed);
        assert_eq!(run(&SET_DATA, &stub, done, &mut regs(live.as_ptr())), 1);
        assert_eq!(run(&SET_DATA, &stub, done, &mut regs(std::ptr::null())), 2);
        assert_eq!(count.load(Ordering::Relaxed), 0);
        assert_eq!(run(&SET_DATA, &stub, done, &mut regs(cleared.as_ptr())), 2);
        assert_eq!(count.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn should_say_a_slot_is_empty_when_its_part_is_cleared() {
        let count = AtomicU64::new(0);
        let stub = many_stub((&raw const count) as usize);
        let (_vtable, live, cleared) = objects(1);
        let mut owner = vec![0usize; 0x508 / 8 + 36];
        owner[0x508 / 8 + 3] = live.as_ptr() as usize;
        owner[0x508 / 8 + 35] = cleared.as_ptr() as usize;
        for (slot, zero, counted) in [(3, 0, 0), (4, 1, 0), (35, 1, 1)] {
            let mut regs = Regs { rdi: owner.as_ptr() as usize, rax: slot, ..Regs::default() };
            assert_eq!(run(&SET_MANY, &stub, None, &mut regs), 1);
            assert_eq!((regs.out_zero, count.load(Ordering::Relaxed)), (zero, counted), "slot {slot}");
        }
    }

    #[test]
    fn should_leave_out_a_filtered_entry_with_nowhere_to_go() {
        let count = AtomicU64::new(0);
        let stub = filtered_stub((&raw const count) as usize);
        let next = Some(FILTERED_NEXT.at);
        let mut list = [0u32; 16];
        let mut storage = [0u32; 12];
        let owner = [0usize, list.as_mut_ptr() as usize];
        // The title has already counted the new entry.
        list[12] = 3;
        let mut regs = Regs {
            r12: owner.as_ptr() as usize,
            rcx: storage.as_mut_ptr() as usize,
            rdi: 0xabcd,
            rdx: 2,
            ..Regs::default()
        };
        assert_eq!(run(&FILTERED, &stub, next, &mut regs), 1);
        assert_eq!((storage[7], regs.out_rax, list[12]), (0xabcd, 6, 3));
        regs.rcx = 0;
        assert_eq!(run(&FILTERED, &stub, next, &mut regs), 2);
        assert_eq!((list[12], count.load(Ordering::Relaxed)), (2, 1));
    }

    #[test]
    fn should_go_on_where_the_title_goes_for_an_empty_slot() {
        // The title's own jump for an empty slot, in the bytes of its command with data.
        let own = i32::from_le_bytes(SET_DATA.bytes[5..].try_into().unwrap()) as i64;
        assert_eq!((SET_DATA.at + SET_DATA.bytes.len()) as i64 + own, SET_DONE.at as i64);
        let own = i32::from_le_bytes(FILTERED_NEXT.bytes[4..].try_into().unwrap()) as i64;
        assert_eq!((FILTERED_NEXT.at + FILTERED_NEXT.bytes.len()) as i64 + own, ENTRY_NEXT as i64);
    }

    /// Each place is told by its bytes, fits a stub's slot, and #514's own test goes in last.
    #[test]
    fn should_find_every_place_by_its_bytes() {
        let parts = cleared_part(|_| 0);
        let lists = no_storage(|_| 0);
        assert_eq!(parts.last().unwrap().0.at, PART.at);
        assert_eq!(patched().len(), 1 + parts.len() + lists.len());
        for (site, stub) in parts.iter().chain(&lists) {
            assert!(site.bytes.len() >= 5 && stub.len() <= 48, "{}: {} bytes", site.what, stub.len());
            // SAFETY: the site's own bytes, seen as an image that starts at the site.
            let here = Site { at: 0, ..**site };
            let mut bytes = site.bytes.to_vec();
            assert!(unsafe { super::super::differing(bytes.as_ptr() as usize, bytes.len(), &[&here]) }.is_empty());
            bytes[4] ^= 1;
            assert_eq!(unsafe { super::super::differing(bytes.as_ptr() as usize, bytes.len(), &[&here]) }.len(), 1);
        }
    }

    static CALLED: AtomicU64 = AtomicU64::new(0);
    /// Every method of the live part below: says yes, and is counted.
    extern "system" fn method(_object: usize) -> usize {
        CALLED.fetch_add(1, Ordering::Relaxed);
        1
    }

    /// The title's own functions, of a copy of its image in memory, with the guards in: nothing of
    /// the game runs but these four, on objects made here.
    #[test]
    #[ignore = "BOGDY_TITLE_IMAGE names the prepared image b99f876b74d4a77f"]
    fn the_titles_own_functions_pass_over_a_cleared_part_and_a_list_with_no_storage() {
        let file = std::fs::read(std::env::var_os("BOGDY_TITLE_IMAGE").expect("BOGDY_TITLE_IMAGE")).unwrap();
        let word = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap()) as usize;
        let pe = word(0x3c);
        let (sections, table, size) = (word(pe + 6) & 0xffff, pe + 24 + (word(pe + 20) & 0xffff), word(pe + 24 + 56));
        // SAFETY: fresh memory of the image's size, its sections copied inside it.
        let base = unsafe {
            let base = VirtualAlloc(std::ptr::null(), size, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE).cast::<u8>();
            assert!(!base.is_null());
            for section in (0..sections).map(|i| table + i * 40) {
                let (at, len, from) = (word(section + 12), word(section + 16), word(section + 20));
                std::ptr::copy_nonoverlapping(file[from..from + len].as_ptr(), base.add(at), len);
            }
            base as usize
        };
        // SAFETY: the supported build's bytes (compared), and no thread runs them.
        unsafe { install(base, size) };
        let sites = cleared_part(|_| 0).into_iter().chain(no_storage(|_| 0)).map(|(site, _)| site);
        for site in sites {
            // SAFETY: inside the copy.
            assert_eq!(unsafe { *((base + site.at) as *const u8) }, 0xe8, "{} not placed", site.what);
        }
        // SAFETY (each): the title's functions, by the arguments their code reads.
        let update: extern "system" fn(*mut u8) = unsafe { std::mem::transmute(base + 0x4e5_9680) };
        let remove: extern "system" fn(*mut u8, i32, u8) = unsafe { std::mem::transmute(base + 0x7_acd0) };
        let command: extern "system" fn(*mut u8, *const u32) = unsafe { std::mem::transmute(base + 0x4ee_e490) };
        let add: extern "system" fn(*const usize) -> u8 = unsafe { std::mem::transmute(base + 0x4db_9a80) };
        let since = |before: [u64; PLACES]| -> [u64; PLACES] {
            let now = acted();
            std::array::from_fn(|i| now[i] - before[i])
        };
        let calls = || CALLED.swap(0, Ordering::Relaxed);

        let vtable = [method as *const () as usize; 16];
        let mut live = [0usize; 128];
        live[0] = vtable.as_ptr() as usize;
        let cleared = [0usize; 128];
        let mut object = vec![0usize; 0x900 / 8].into_boxed_slice();
        let slot = |i: usize| 0x508 / 8 + i;
        object[slot(3)] = cleared.as_ptr() as usize;
        object[slot(4)] = live.as_ptr() as usize;
        let at = object.as_mut_ptr().cast::<u8>();
        // SAFETY (each below): inside the object.
        let (byte, dword) = (|o: usize| unsafe { at.add(o) }, |o: usize| unsafe { at.add(o).cast::<u32>() });
        unsafe { *byte(0x80c) = 1 };

        // Not idle yet: the live part is asked, updated, and gives its number; the cleared one is passed over.
        unsafe { *dword(0x7c4) = 100 };
        let before = acted();
        update(at);
        let did = since(before);
        assert_eq!((did[CLEARED_PART], did[CLEARED_UPDATE], did[CLEARED_IDLE], calls()), (1, 1, 0, 3));
        assert_eq!(unsafe { (*byte(0x804), *byte(0x80a)) }, (1, 0), "the update went to its end");
        // Idle long enough: the rest of each part is told once.
        unsafe { *dword(0x7c4) = 0 };
        let before = acted();
        update(at);
        let did = since(before);
        assert_eq!((did[CLEARED_PART], did[CLEARED_UPDATE], did[CLEARED_IDLE], calls()), (1, 0, 1, 2));
        assert_eq!(unsafe { *byte(0x80a) }, 1);

        // Commands: whole number, number, many of both, data; to the live part and the cleared one.
        for (part, reach) in [(4u32, [1, 1, 2, 1]), (3, [0; 4])] {
            let before = acted();
            let messages: [[u32; 8]; 4] = [
                [3 << 3, 7, 8, part, 0, 0, 0, 0],
                [4 << 3, 7, 0x3f80_0000, part, 0, 0, 0, 0],
                // Two values (the byte at 5), the first a number (the bit), then (name, value) twice.
                [5 << 3, part | 2 << 8, 1, 7, 0x3f80_0000, 7, 8, 0],
                [6 << 3, 0, part, 0, 0, 0, 0, 0],
            ];
            for (message, reached) in messages.iter().zip(reach) {
                command(at, message.as_ptr());
                assert_eq!(calls(), reached, "command {} to part {part}", message[0] >> 3);
            }
            let did = since(before);
            let left_out = u64::from(part == 3);
            assert_eq!(
                (did[CLEARED_NUMBER], did[CLEARED_MANY], did[CLEARED_DATA]),
                (2 * left_out, left_out, left_out)
            );
        }

        // The removal of both, with their objects.
        let before = acted();
        remove(at, 3, 1);
        assert_eq!((since(before)[CLEARED_REMOVE], calls()), (1, 0));
        remove(at, 4, 1);
        assert_eq!((since(before)[CLEARED_REMOVE], calls()), (1, 3));
        assert!((0..36).all(|i| unsafe { *at.add(0x508 + 8 * i).cast::<usize>() } == 0));

        // Two entries added to a list, with a filter and without, with storage and without.
        let entries: [u32; 6] = [0x11, 0x22, 0x0403, 0x33, 0x44, 0x0605];
        for (filter, which) in [(0, NO_STORAGE), (live.as_ptr() as usize, NO_FILTERED_STORAGE)] {
            for stored in [true, false] {
                let before = acted();
                let mut storage = [0u32; 6];
                let mut list = [0usize; 8];
                list[0] = if stored { storage.as_mut_ptr() as usize } else { 0 };
                let owner = [0, list.as_mut_ptr() as usize, filter, 0, 0, 0, 2, entries.as_ptr() as usize];
                add(owner.as_ptr());
                // SAFETY: the list the title just wrote.
                let held = unsafe { list.as_ptr().cast::<u32>().add(12).read_volatile() };
                let storage = unsafe { storage.as_ptr().cast::<[u32; 6]>().read_volatile() };
                assert_eq!(held, if stored { 2 } else { 0 }, "filter {filter:#x}");
                assert_eq!(since(before)[which], if stored { 0 } else { 2 });
                if stored {
                    // (the title writes an entry's second word first)
                    assert_eq!((storage[1], storage[0], storage[4], storage[3]), (0x11, 0x22, 0x33, 0x44));
                }
            }
        }
    }

    #[test]
    fn should_say_only_the_guards_that_acted() {
        let with = |at: &[(usize, u64)]| {
            let mut all = [0; PLACES];
            at.iter().for_each(|&(i, n)| all[i] = n);
            all
        };
        assert_eq!(line(with(&[]), with(&[])), None);
        assert_eq!(line(with(&[(NO_BOUNDS, 2)]), with(&[(NO_BOUNDS, 2)])), None);
        let said = line(with(&[(NO_BOUNDS, 2), (CLEARED_PART, 1)]), with(&[(NO_BOUNDS, 2)])).unwrap();
        assert!(said.starts_with("1 cleared parts") && !said.contains("interior bounds"), "{said}");
    }
}
