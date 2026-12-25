//! More recording threads than the title's build has: eight, or what
//! `BOGDY_SUBRENDER_WORKERS` asks (6 to 8; 5 leaves the title as it is).
//!
//! The title records its parallel render phases on five threads, a count
//! compiled into it: its per-thread data are static arrays of five (by the
//! index byte in the thread's TLS block) or six (by index + flag, the
//! render thread first), addressed from some four thousand instructions,
//! and a setter called off those threads changes all six elements with
//! code written out six times. What is done about each, before the title
//! runs (the arrays first, the count last):
//!
//! 1. Every such array is moved to memory near the image with room behind
//!    it, and every instruction that addresses it is aimed there
//!    (`bogdy_loader::move_data`, which finds them itself and refuses on
//!    a count the build's table does not give). The first elements stay as
//!    they are laid out, so the title's code for its own five is unchanged.
//! 2. An added thread gets an index byte the build never used
//!    (`bogdy_game::subrender`, `added`), so its elements lie in that
//!    room, and the title's indexed code serves it as written.
//! 3. The setters that change "all six" are detoured to a thunk that runs
//!    each again for every added element (`bogdy_loader`, `replay`), from
//!    the first start of the recording threads on.
//! 4. What the title counts or encodes by thread: the count itself, the
//!    index byte a thread is given, the waiter's tag in a task's budget
//!    word (the thread's number, so it stays in four bits), the ranks that
//!    have a page reservation, and the mask of slots its contexts take in
//!    the textures' state records (a byte: eight threads at most). A record
//!    has two pointers for each of five such slots; an added thread's are
//!    kept here, by the record's address (`track_cell`).
//! 5. Arrays inside objects (the particle manager's, the async queue's
//!    events, the render-phase objects' viewports): the object is made
//!    longer and the added elements lie behind its end, or the array is
//!    used at its end. Where the title builds or rewrites an array element
//!    by element, with code written out for five, the added elements are
//!    done right after its last (`bogdy_loader::call_after`): the same
//!    call, or a copy of the last element where the title makes them alike.
//!
//! Async compute is turned off by the title's own switch: each recording
//! thread would have a second context for it, and the title has twelve
//! track slots for all its contexts (the render thread's and five threads'
//! two each are eleven).
//! `BOGDY_TITLE_ASYNC=1` (3.1.1 Deluxe, off; ported, see NOTICE.md) leaves it on: the
//! title gets 24 of those slots and ten async slots instead of six
//! (`bogdy_game::subrender::TitleAsync`). With five threads
//! (`BOGDY_SUBRENDER_WORKERS=5`) the title keeps its own async as built.
//!
//! After the arrays are moved, a step that fails leaves the title's count
//! at five: the moved arrays alone change nothing it does.

use std::cell::Cell;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hash, Hasher};
use std::sync::{OnceLock, RwLock};
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};

use bogdy_game::subrender::{Act, ASYNC_FENCE_SLOTS, ASYNC_SLOT_BASE, ASYNC_SLOTS, By, CONTEXT_IDS, Fill, Subrender, Table, TitleAsync};

/// The build's recording threads, and the elements it has by slot.
const BUILT: usize = 5;

struct Live {
    table: &'static Subrender,
    base: usize,
    /// Where each of the table's arrays is now.
    homes: Vec<usize>,
    /// The index bytes of the threads added.
    added: &'static [u8],
    /// The title keeps its async compute: its arrays' homes are behind the
    /// table's.
    keeps_async: bool,
}

/// The arrays to move: the table's, then with `keeps_async` those of its
/// async compute.
fn arrays(s: &'static Subrender, keeps_async: bool) -> impl Iterator<Item = &'static Table> {
    s.tables.iter().chain(if keeps_async { s.title_async.tables } else { &[] })
}

static LIVE: OnceLock<Live> = OnceLock::new();

/// The element of an added thread (its number among the added ones, its
/// index byte) in an array addressed by `by`.
fn element(by: By, k: usize, index: u8) -> usize {
    match by {
        By::Slot => index as usize + 1,
        By::Worker => index as usize,
        By::Thread | By::Rank => BUILT + k,
        // (Not a recording thread's: [`Live::added_elements`] goes over them.)
        By::ContextId | By::AsyncSlot => elements(by, 0).0 + k,
    }
}

/// The elements the build has in an array, and the elements it gets.
fn elements(by: By, highest: u8) -> (usize, usize) {
    match by {
        By::Slot => (BUILT + 1, highest as usize + 2),
        By::Worker => (BUILT, highest as usize + 1),
        By::Thread | By::Rank => (BUILT, 16),
        By::ContextId => CONTEXT_IDS,
        By::AsyncSlot => ASYNC_FENCE_SLOTS,
    }
}

/// The bytes a moved array gets: every row where it is, and the last one
/// as long as the highest element needs.
fn room(t: &Table, highest: u8) -> usize {
    let (built, all) = elements(t.by, highest);
    t.len - built * t.stride + all * t.stride
}

impl Live {
    /// Calls `each` with the address of every added thread's element in
    /// every row of array `i`, and of the build's last element in that row.
    fn added_elements(&self, i: usize, mut each: impl FnMut(usize, usize)) {
        let t = arrays(self.table, self.keeps_async).nth(i).expect("an array moved");
        let (built, all) = elements(t.by, 0);
        for &row in t.rows {
            let first = self.homes[i] + row;
            if matches!(t.by, By::ContextId | By::AsyncSlot) {
                (built..all).for_each(|n| each(first + n * t.stride, first + (built - 1) * t.stride));
                continue;
            }
            for (k, &index) in self.added.iter().enumerate() {
                each(first + element(t.by, k, index) * t.stride, first + (built - 1) * t.stride);
            }
        }
    }
}

const SHARDS: usize = 64;
const TRACK_CACHE_LEN: usize = 256;
const VIEW_CACHE_LEN: usize = 64;

#[derive(Default)]
struct RecordHasher(u64);

impl Hasher for RecordHasher {
    fn finish(&self) -> u64 {
        self.0 ^ (self.0 >> 32)
    }

    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.write_usize(byte as usize);
        }
    }

    fn write_usize(&mut self, word: usize) {
        self.0 = (self.0.rotate_left(5) ^ word as u64).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

type RecordMap<K, V> = HashMap<K, V, BuildHasherDefault<RecordHasher>>;

#[repr(align(64))]
struct Shard<K, V>(RwLock<Option<RecordMap<K, V>>>);

impl<K: Copy + Eq + Hash, V: Copy> Shard<K, V> {
    const EMPTY: Self = Self(RwLock::new(None));

    fn get(&self, key: K) -> Option<V> {
        self.0.read().unwrap_or_else(|e| e.into_inner()).as_ref()?.get(&key).copied()
    }

    #[cold]
    fn get_or_make(&self, key: K, make: impl FnOnce() -> V) -> V {
        if let Some(value) = self.get(key) {
            return value;
        }
        let mut map = self.0.write().unwrap_or_else(|e| e.into_inner());
        *map.get_or_insert_with(Default::default).entry(key).or_insert_with(make)
    }
}

fn cache_slot(hash: u64, len: usize) -> usize {
    // Take high bits so regularly spaced records don't all hit one slot.
    (hash.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> (64 - len.ilog2())) as usize
}

type TrackCells = [AtomicU64; 6];
type ViewKey = (usize, usize, usize);

thread_local! {
    static TRACK_CACHE: [Cell<(usize, Option<&'static TrackCells>)>; TRACK_CACHE_LEN] =
        const { [const { Cell::new((0, None)) }; TRACK_CACHE_LEN] };
    static VIEW_CACHE: [Cell<(ViewKey, usize)>; VIEW_CACHE_LEN] =
        const { [const { Cell::new(((0, 0, 0), 0)) }; VIEW_CACHE_LEN] };
}

/// The pointers a texture's state record would hold for the queue slots
/// behind the build's five (two for each: `first_use_rec`, `worker_xrec`),
/// by the record's address. A record's cells are never taken away: the
/// title clears a record it allocates, and so are they then.
static TRACK: [Shard<usize, &'static TrackCells>; SHARDS] = [const { Shard::EMPTY }; SHARDS];

/// Where record `entry` keeps pointer `kind` (0, 1) of queue slot `slot`
/// (5 to 7).
extern "C" fn track_cell(entry: usize, slot: usize, kind: usize) -> *const AtomicU64 {
    let at = ((slot - BUILT) * 2 + kind).min(5);
    let cells = TRACK_CACHE.with(|cache| {
        let cached = &cache[cache_slot((entry >> 4) as u64, TRACK_CACHE_LEN)];
        let (key, cells) = cached.get();
        if key == entry && let Some(cells) = cells {
            return cells;
        }
        let cells = TRACK[(entry >> 6) & (SHARDS - 1)]
            .get_or_make(entry, || Box::leak(Box::new([const { AtomicU64::new(0) }; 6])));
        cached.set((entry, Some(cells)));
        cells
    });
    &cells[at]
}

/// After the title cleared a record it just allocated (`entry`).
fn track_made(entry: usize, _: usize) {
    if let Some(cells) = TRACK[(entry >> 6) & (SHARDS - 1)].get(entry) {
        for cell in cells {
            cell.store(0, Ordering::Relaxed);
        }
    }
}

/// A view as the title keeps it (`rage_tex_view`): the texture at +8, the
/// range of its last transition at +0x12, its descriptor at +0x18.
#[repr(C, align(16))]
struct View([u8; 32]);

/// An added thread's views of the shadow maps' depth targets, by the row,
/// the thread and the target.
static SHADOW_VIEWS: [Shard<ViewKey, usize>; SHARDS] = [const { Shard::EMPTY }; SHARDS];

/// The view of target `index` of the row at `row` for the thread whose
/// index byte is `scaled / 16`. The title's five views of a target differ
/// in nothing but the range each thread writes before it uses its own
/// (they have one descriptor), and a use begins and ends within one call
/// on one thread: an added thread's is a copy of the first thread's, taken
/// again at every use so that it follows the title's making the views anew.
extern "C" fn shadow_view(row: usize, scaled: usize, index: usize) -> usize {
    let key = (row, scaled >> 4, index);
    let view = VIEW_CACHE.with(|cache| {
        let mut hash = RecordHasher::default();
        hash.write_usize(row >> 3);
        hash.write_usize(key.1);
        hash.write_usize(index);
        let cached = &cache[cache_slot(hash.finish(), VIEW_CACHE_LEN)];
        let (known, view) = cached.get();
        if known == key && view != 0 {
            return view;
        }
        let shard = (hash.finish() >> 48) as usize & (SHARDS - 1);
        let view = SHADOW_VIEWS[shard].get_or_make(key, || Box::into_raw(Box::new(View([0; 32]))) as usize);
        cached.set((key, view));
        view
    });
    unsafe {
        let first = *((*(row as *const usize) + index * 8) as *const usize);
        std::ptr::copy_nonoverlapping(first as *const u8, view as *mut u8, 32);
    }
    view
}

/// The context numbers not given out ([`CONTEXT_IDS`]).
static CONTEXT_ID_MASK: AtomicU32 = AtomicU32::new((1 << CONTEXT_IDS.1) - 1);
/// The async slots not given out, from [`ASYNC_SLOT_BASE`] on.
static ASYNC_SLOT_MASK: AtomicU32 = AtomicU32::new((1 << ASYNC_SLOTS) - 1);

/// Takes the lowest bit of `mask`; `None` with none left.
fn take_bit(mask: &AtomicU32) -> Option<u32> {
    let mut now = mask.load(Ordering::Acquire);
    while now != 0 {
        match mask.compare_exchange_weak(now, now & (now - 1), Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => return Some(now.trailing_zeros()),
            Err(seen) => now = seen,
        }
    }
    None
}

/// Gives bit `bit` of the `bits` of `mask` back.
fn give_bit(mask: &AtomicU32, bit: u32, bits: usize) {
    if (bit as usize) < bits {
        mask.fetch_or(1 << bit, Ordering::Release);
    }
}

/// In place of the title's giving context `ctx` its number.
extern "system" fn context_id_alloc(ctx: usize) {
    let id = take_bit(&CONTEXT_ID_MASK).unwrap_or(u32::MAX);
    // SAFETY: the title's context, whose number is there.
    unsafe { ((ctx + 0x12190) as *mut u32).write(id) };
}

/// In place of the title's taking it back; the field is left as the title
/// leaves it.
extern "system" fn context_id_release(ctx: usize) {
    // SAFETY: as above.
    unsafe {
        let id = ((ctx + 0x12190) as *const u8).read();
        give_bit(&CONTEXT_ID_MASK, u32::from(id), CONTEXT_IDS.1);
        ((ctx + 0x12190) as *mut u32).write(0x8080_8080);
    }
}

/// An async slot; the one under the first where none is left, which is what
/// the title's own search gives then.
extern "system" fn async_slot_take() -> u8 {
    take_bit(&ASYNC_SLOT_MASK).map_or(ASYNC_SLOT_BASE - 1, |bit| ASYNC_SLOT_BASE + bit as u8)
}

extern "system" fn async_slot_give(slot: u8) {
    if let Some(bit) = slot.checked_sub(ASYNC_SLOT_BASE) {
        give_bit(&ASYNC_SLOT_MASK, u32::from(bit), ASYNC_SLOTS);
    }
}

/// `BOGDY_TITLE_ASYNC`: whether the title keeps its async compute with more
/// recording threads than its build has. Off unless asked for.
fn title_async_asked(value: Option<&str>) -> bool {
    value.is_some_and(|v| ["1", "on", "true", "yes"].iter().any(|on| v.trim().eq_ignore_ascii_case(on)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_async_is_off_unless_asked_for() {
        for v in [None, Some(""), Some("0"), Some("off"), Some("2")] {
            assert!(!title_async_asked(v), "{v:?}");
        }
        for v in ["1", " ON ", "true", "yes"] {
            assert!(title_async_asked(Some(v)), "{v:?}");
        }
    }

    #[test]
    fn numbers_are_given_once_and_again_after_they_come_back() {
        let mask = AtomicU32::new((1 << CONTEXT_IDS.1) - 1);
        let ids: Vec<_> = std::iter::from_fn(|| take_bit(&mask)).collect();
        assert_eq!(ids, (0..CONTEXT_IDS.1 as u32).collect::<Vec<_>>());
        give_bit(&mask, 13, CONTEXT_IDS.1);
        // The title's mark for a context without one is no number.
        give_bit(&mask, 0x80, CONTEXT_IDS.1);
        assert_eq!((take_bit(&mask), take_bit(&mask)), (Some(13), None));
    }

    #[test]
    fn every_context_of_eight_threads_has_a_number_and_an_async_slot() {
        // The render thread's and eight threads' two each.
        assert!(CONTEXT_IDS.1 >= 2 * 9);
        assert!(ASYNC_SLOTS >= 9);
        // The highest async slot is one the fences have a tag for.
        assert!(ASYNC_SLOT_BASE as usize + ASYNC_SLOTS <= ASYNC_FENCE_SLOTS.1);
    }

    #[test]
    fn moved_async_arrays_have_room_for_every_element() {
        let s = bogdy_game::subrender::SUBRENDER_TABLE;
        for t in s.title_async.tables {
            let (built, all) = elements(t.by, 25);
            assert_eq!((t.len, room(t, 25)), (built * t.stride, all * t.stride));
        }
        assert_eq!(arrays(s, true).count(), s.tables.len() + 13);
        assert_eq!(arrays(s, false).count(), s.tables.len());
    }

    #[test]
    fn clearing_reused_record_preserves_cached_cells() {
        let entry = 0x1234_5680;
        let cells: [&AtomicU64; 6] = std::array::from_fn(|n| {
            // SAFETY: track_cell returns a cell in the record's leaked allocation.
            unsafe { &*track_cell(entry, BUILT + n / 2, n % 2) }
        });
        for cell in cells {
            cell.store(17, Ordering::Relaxed);
        }
        std::thread::spawn(move || track_made(entry, 0)).join().unwrap();
        for (n, cell) in cells.into_iter().enumerate() {
            assert_eq!(cell.load(Ordering::Relaxed), 0);
            assert_eq!(std::ptr::from_ref(cell), track_cell(entry, BUILT + n / 2, n % 2));
        }
    }

    #[test]
    fn cached_shadow_view_is_copied_again_for_each_use() {
        let original = [1u8; 32];
        let replacement = [2u8; 32];
        let mut targets = [original.as_ptr() as usize];
        let target = targets.as_mut_ptr();
        let row = target as usize;
        let row = std::ptr::from_ref(&row) as usize;

        let view = shadow_view(row, BUILT * 16, 0);
        // SAFETY: shadow_view returns a live 32-byte view, read here by its owner.
        assert_eq!(unsafe { (view as *const [u8; 32]).read() }, original);
        // SAFETY: target points to the first slot of targets above.
        unsafe { target.write(replacement.as_ptr() as usize) };
        assert_eq!(shadow_view(row, BUILT * 16, 0), view);
        // SAFETY: the same view was refreshed by shadow_view.
        assert_eq!(unsafe { (view as *const [u8; 32]).read() }, replacement);
        assert_ne!(shadow_view(row, (BUILT + 1) * 16, 0), view);
    }

    #[test]
    fn default_recording_workers_scale_without_oversubscribing_six_core_cpus() {
        // <= 12T (4C/8T, 6C/12T, 6P+8E bound) -> 6 recording threads; 16T+ -> 8.
        assert_eq!(default_workers(8, 8), Some(6));
        assert_eq!(default_workers(8, 12), Some(6));
        assert_eq!(default_workers(8, 14), Some(7));
        assert_eq!(default_workers(8, 16), Some(8));
        assert_eq!(default_workers(8, 32), Some(8));
        assert_eq!(default_workers(5, 16), None);

        // Explicit BOGDY_SUBRENDER_WORKERS always overrides the default scaling.
        assert_eq!(resolve_workers(Some("8"), 8, 12), Some(8));
        assert_eq!(resolve_workers(Some("7"), 8, 12), Some(7));
        assert_eq!(resolve_workers(Some("5"), 8, 16), None);
        assert_eq!(resolve_workers(Some("4"), 8, 16), None);
        assert_eq!(resolve_workers(Some("12"), 8, 12), Some(8));
        assert_eq!(resolve_workers(Some("bad"), 8, 12), Some(6));
        assert_eq!(resolve_workers(None, 8, 12), Some(6));
    }
}

unsafe extern "C" {
    fn bogdy_shadow_view_r12();
    fn bogdy_shadow_view_r15();
    fn bogdy_track_load_first();
    fn bogdy_track_store_first();
    fn bogdy_track_clear_second();
    fn bogdy_track_load_second();
    fn bogdy_track_store_second();
    fn bogdy_track_clear_first();
    fn bogdy_track_epoch_load_1();
    fn bogdy_track_epoch_store_1();
    fn bogdy_track_epoch_load_2();
    fn bogdy_track_epoch_store_2();
    fn bogdy_track_epoch_store_3();
    fn bogdy_track_epoch_store_4();
    fn bogdy_async_slot_alloc();
    fn bogdy_async_slot_free();
}

// One routine for each of the six instructions (`track_slots`), called in
// its place: the instruction itself for a slot below five, else the same
// on the cell `track_cell` gives. `bogdy_track_cell` takes the record,
// the slot and the kind on the stack, returns the cell in rax and keeps
// every other register and the flags; the two that clear keep the flags
// themselves, the others stand before a `test` or a `cmp`.
std::arch::global_asm!(
    "
    .globl bogdy_track_cell
bogdy_track_cell:
    pushfq
    push rbp
    mov rbp, rsp
    push rcx
    push rdx
    push r8
    push r9
    push r10
    push r11
    lea rsp, [rsp - 0x80]
    and rsp, -16
    movups [rsp + 0x20], xmm0
    movups [rsp + 0x30], xmm1
    movups [rsp + 0x40], xmm2
    movups [rsp + 0x50], xmm3
    movups [rsp + 0x60], xmm4
    movups [rsp + 0x70], xmm5
    mov rcx, [rbp + 40]
    mov rdx, [rbp + 32]
    mov r8, [rbp + 24]
    call {cell}
    movups xmm0, [rsp + 0x20]
    movups xmm1, [rsp + 0x30]
    movups xmm2, [rsp + 0x40]
    movups xmm3, [rsp + 0x50]
    movups xmm4, [rsp + 0x60]
    movups xmm5, [rsp + 0x70]
    lea rsp, [rbp - 48]
    pop r11
    pop r10
    pop r9
    pop r8
    pop rdx
    pop rcx
    pop rbp
    popfq
    ret

    .globl bogdy_shadow_view
bogdy_shadow_view:
    pushfq
    push rbp
    mov rbp, rsp
    push rcx
    push rdx
    push r8
    push r9
    push r10
    push r11
    lea rsp, [rsp - 0x80]
    and rsp, -16
    movups [rsp + 0x20], xmm0
    movups [rsp + 0x30], xmm1
    movups [rsp + 0x40], xmm2
    movups [rsp + 0x50], xmm3
    movups [rsp + 0x60], xmm4
    movups [rsp + 0x70], xmm5
    mov rcx, [rbp + 40]
    mov rdx, [rbp + 32]
    mov r8, [rbp + 24]
    call {view}
    movups xmm0, [rsp + 0x20]
    movups xmm1, [rsp + 0x30]
    movups xmm2, [rsp + 0x40]
    movups xmm3, [rsp + 0x50]
    movups xmm4, [rsp + 0x60]
    movups xmm5, [rsp + 0x70]
    lea rsp, [rbp - 48]
    pop r11
    pop r10
    pop r9
    pop r8
    pop rdx
    pop rcx
    pop rbp
    popfq
    ret

    .globl bogdy_shadow_view_r12
bogdy_shadow_view_r12:
    pushfq
    cmp eax, 80
    jae 1f
    mov rax, [rax + rdx]
    mov r12, [rax + rcx*8]
    popfq
    ret
1:  push rdx
    push rax
    push rcx
    call bogdy_shadow_view
    lea rsp, [rsp + 24]
    mov r12, rax
    popfq
    ret

    .globl bogdy_shadow_view_r15
bogdy_shadow_view_r15:
    pushfq
    cmp eax, 80
    jae 1f
    mov rax, [rax + rdx]
    mov r15, [rax + rcx*8]
    popfq
    ret
1:  push rdx
    push rax
    push rcx
    call bogdy_shadow_view
    lea rsp, [rsp + 24]
    mov r15, rax
    popfq
    ret

    .globl bogdy_track_load_first
bogdy_track_load_first:
    cmp edi, 5
    jae 1f
    mov r12, [r13 + rdi*8]
    ret
1:  push rax
    push r13
    push rdi
    push 0
    call bogdy_track_cell
    lea rsp, [rsp + 24]
    mov r12, [rax]
    pop rax
    ret

    .globl bogdy_track_store_first
bogdy_track_store_first:
    cmp edi, 5
    jae 1f
    mov [r13 + rdi*8], r12
    ret
1:  push rax
    push r13
    push rdi
    push 0
    call bogdy_track_cell
    lea rsp, [rsp + 24]
    mov [rax], r12
    pop rax
    ret

    .globl bogdy_track_clear_second
bogdy_track_clear_second:
    pushfq
    cmp edi, 5
    jae 1f
    mov qword ptr [r13 + rdi*8 + 0x28], 0
    popfq
    ret
1:  push rax
    push r13
    push rdi
    push 1
    call bogdy_track_cell
    lea rsp, [rsp + 24]
    mov qword ptr [rax], 0
    pop rax
    popfq
    ret

    .globl bogdy_track_load_second
bogdy_track_load_second:
    cmp r12d, 5
    jae 1f
    mov rbx, [r14 + r12*8 + 0x28]
    ret
1:  push rax
    push r14
    push r12
    push 1
    call bogdy_track_cell
    lea rsp, [rsp + 24]
    mov rbx, [rax]
    pop rax
    ret

    .globl bogdy_track_store_second
bogdy_track_store_second:
    cmp r12d, 5
    jae 1f
    mov [r14 + r12*8 + 0x28], rbx
    ret
1:  push rax
    push r14
    push r12
    push 1
    call bogdy_track_cell
    lea rsp, [rsp + 24]
    mov [rax], rbx
    pop rax
    ret

    .globl bogdy_track_clear_first
bogdy_track_clear_first:
    pushfq
    cmp r12d, 5
    jae 1f
    mov qword ptr [r14 + r12*8], 0
    popfq
    ret
1:  push rax
    push r14
    push r12
    push 0
    call bogdy_track_cell
    lea rsp, [rsp + 24]
    mov qword ptr [rax], 0
    pop rax
    popfq
    ret

    .globl bogdy_track_epoch_load_1
bogdy_track_epoch_load_1:
    pushfq
    cmp ebp, 12
    jae 1f
    mov ebx, dword ptr [r13 + rbp*4 + 0x50]
    popfq
    ret
1:  push rcx
    movzx ecx, word ptr [r13 + 0x80]
    lea rcx, [rcx + rcx*2]
    shl rcx, 6
    lea rcx, [r13 + rcx + 0x64]
    mov ebx, dword ptr [rcx + rbp*4]
    pop rcx
    popfq
    ret

    .globl bogdy_track_epoch_store_1
bogdy_track_epoch_store_1:
    pushfq
    cmp ebp, 12
    jae 1f
    mov dword ptr [r13 + rbp*4 + 0x50], esi
    popfq
    ret
1:  push rcx
    movzx ecx, word ptr [r13 + 0x80]
    lea rcx, [rcx + rcx*2]
    shl rcx, 6
    lea rcx, [r13 + rcx + 0x64]
    mov dword ptr [rcx + rbp*4], esi
    pop rcx
    popfq
    ret

    .globl bogdy_track_epoch_load_2
bogdy_track_epoch_load_2:
    pushfq
    cmp r15d, 12
    jae 1f
    mov r13d, dword ptr [r14 + r15*4 + 0x50]
    popfq
    ret
1:  push rcx
    movzx ecx, word ptr [r14 + 0x80]
    lea rcx, [rcx + rcx*2]
    shl rcx, 6
    lea rcx, [r14 + rcx + 0x64]
    mov r13d, dword ptr [rcx + r15*4]
    pop rcx
    popfq
    ret

    .globl bogdy_track_epoch_store_2
bogdy_track_epoch_store_2:
    pushfq
    cmp r15d, 12
    jae 1f
    mov dword ptr [r14 + r15*4 + 0x50], ebp
    popfq
    ret
1:  push rcx
    movzx ecx, word ptr [r14 + 0x80]
    lea rcx, [rcx + rcx*2]
    shl rcx, 6
    lea rcx, [r14 + rcx + 0x64]
    mov dword ptr [rcx + r15*4], ebp
    pop rcx
    popfq
    ret

    .globl bogdy_track_epoch_store_3
bogdy_track_epoch_store_3:
    pushfq
    cmp eax, 12
    jae 1f
    mov dword ptr [r10 + rax*4 + 0x50], edx
    popfq
    ret
1:  push rcx
    movzx ecx, word ptr [r10 + 0x80]
    lea rcx, [rcx + rcx*2]
    shl rcx, 6
    lea rcx, [r10 + rcx + 0x64]
    mov dword ptr [rcx + rax*4], edx
    pop rcx
    popfq
    ret

    .globl bogdy_track_epoch_store_4
bogdy_track_epoch_store_4:
    pushfq
    cmp eax, 12
    jae 1f
    mov dword ptr [r8 + rax*4 + 0x50], edx
    popfq
    ret
1:  push rcx
    movzx ecx, word ptr [r8 + 0x80]
    lea rcx, [rcx + rcx*2]
    shl rcx, 6
    lea rcx, [r8 + rcx + 0x64]
    mov dword ptr [rcx + rax*4], edx
    pop rcx
    popfq
    ret

    .globl bogdy_async_slot_alloc
bogdy_async_slot_alloc:
    sub rsp, 0x28
    call {alloc_async}
    add rsp, 0x28
    movzx edx, al
    test rsi, rsi
    sete bl
    lea rcx, [rsi + 0x12300]
    ret

    .globl bogdy_async_slot_free
bogdy_async_slot_free:
    push rcx
    sub rsp, 0x20
    movzx ecx, byte ptr [rsi + 0x12300]
    call {free_async}
    add rsp, 0x20
    pop rcx
    ret
    ",
    cell = sym track_cell,
    view = sym shadow_view,
    alloc_async = sym async_slot_take,
    free_async = sym async_slot_give,
);

/// `frame_run_render_phases` as it was.
static RUN_PHASES: AtomicUsize = AtomicUsize::new(0);

/// In place of `frame_run_render_phases(list)`, whose first call makes the
/// recording threads: before that call, the added threads' elements of the
/// arrays marked so become copies of the build's last one (which no thread
/// has had for its own yet), their wait semaphores are made, and the
/// setters start to run for them too.
extern "system" fn run_phases(list: usize, b: usize, c: usize, d: usize) -> u64 {
    static FIRST: std::sync::Once = std::sync::Once::new();
    FIRST.call_once(|| {
        let Some(live) = LIVE.get() else { return };
        let s = live.table;
        for (i, t) in s.tables.iter().enumerate() {
            if t.fill == Fill::Copy {
                // SAFETY: elements of an array of ours, `stride` long each;
                // no thread has an added element's index yet.
                live.added_elements(i, |element, last| unsafe {
                    std::ptr::copy_nonoverlapping(last as *const u8, element as *mut u8, t.stride);
                    for &at in t.fix {
                        let pointer = (element + at) as *mut usize;
                        if let Some(inside) = pointer.read().checked_sub(last).filter(|&inside| inside < t.stride) {
                            pointer.write(element + inside);
                        }
                    }
                });
            }
        }
        // SAFETY: the title's own maker of these semaphores, on its render
        // thread; the table of handles is ours, 16 long.
        let create: extern "system" fn(u32) -> usize = unsafe { std::mem::transmute(live.base + s.semaphore_create) };
        live.added_elements(s.wait_semaphores, |element, _| unsafe { (element as *mut usize).write(create(0)) });
        bogdy_loader::replay_for(live.added);
    });
    // SAFETY: the address the detour stored, of the function's moved start.
    let original: extern "system" fn(usize, usize, usize, usize) -> u64 = unsafe { std::mem::transmute(RUN_PHASES.load(Ordering::Acquire)) };
    original(list, b, c, d)
}

/// The function of `reset` as it was.
static RESET: AtomicUsize = AtomicUsize::new(0);

/// In place of the function that sets every element of an array to -1: the
/// function, then the same for the added threads' elements.
extern "system" fn reset(a: usize, b: usize, c: usize, d: usize) -> u64 {
    // SAFETY: the address the detour stored, of the function's moved start.
    let original: extern "system" fn(usize, usize, usize, usize) -> u64 = unsafe { std::mem::transmute(RESET.load(Ordering::Acquire)) };
    let result = original(a, b, c, d);
    if let Some(live) = LIVE.get() {
        let i = live.table.reset.1;
        let stride = live.table.tables[i].stride;
        // SAFETY: elements of an array of ours.
        live.added_elements(i, |element, _| unsafe { std::ptr::write_bytes(element as *mut u8, 0xFF, stride) });
    }
    result
}

/// After call `k` of `built`, whose rcx was `first`: the same for each
/// added thread's element, which lies as far behind the build's last as
/// its index says.
fn built(first: usize, k: usize) {
    let Some(live) = LIVE.get() else { return };
    let built = &live.table.built[k];
    let (count, _) = elements(built.by, 0);
    let rel = i32::from_le_bytes([built.call.bytes[1], built.call.bytes[2], built.call.bytes[3], built.call.bytes[4]]);
    let callee = (live.base + built.call.rva + 5).wrapping_add_signed(rel as isize);
    for &row in built.rows {
        let last = first.wrapping_add_signed(row);
        for (k, &index) in live.added.iter().enumerate() {
            let added = match built.into {
                Some(table) => live.homes[table] + element(built.by, k, index) * built.stride,
                None => last + (element(built.by, k, index) - (count - 1)) * built.stride,
            };
            // SAFETY: an element of an array of ours, or of an object the
            // title allocated as long as `grown` says; the function is the
            // one the title's call names, which takes the element only.
            unsafe {
                match built.act {
                    Act::Call => {
                        let call: extern "system" fn(usize) -> usize = std::mem::transmute(callee);
                        call(added);
                    }
                    Act::Copy => std::ptr::copy_nonoverlapping(last as *const u8, added as *mut u8, built.stride),
                }
            }
        }
    }
}

/// The functions that make and that refresh the slots' viewports, as they
/// were.
static VIEWPORTS_CREATE: AtomicUsize = AtomicUsize::new(0);
static VIEWPORTS_REFRESH: AtomicUsize = AtomicUsize::new(0);

/// The added threads' viewports of the table of seven: allocated if the
/// build's last is and they are not, and its bytes.
fn slot_viewports() {
    let Some(live) = LIVE.get() else { return };
    let v = &live.table.slot_viewports;
    let table = live.homes[v.table] as *mut usize;
    // SAFETY: the table of ours, as long as the highest index needs; the
    // title's allocator, on a thread of the title's.
    unsafe {
        let last = table.add(BUILT + 1).read();
        if last == 0 {
            return;
        }
        let allocate: extern "system" fn(usize) -> usize = std::mem::transmute(live.base + v.allocate);
        for &index in live.added {
            // A thread's slot, and the one after it.
            for entry in [index as usize + 1, index as usize + 2] {
                let mut viewport = table.add(entry).read();
                if viewport == 0 {
                    viewport = allocate(v.size);
                    if viewport == 0 {
                        continue;
                    }
                }
                std::ptr::copy_nonoverlapping(last as *const u8, viewport as *mut u8, v.size);
                table.add(entry).write(viewport);
            }
        }
    }
}

extern "system" fn viewports_create(a: usize, b: usize, c: usize, d: usize) -> u64 {
    // SAFETY: the address the detour stored, of the function's moved start.
    let original: extern "system" fn(usize, usize, usize, usize) -> u64 = unsafe { std::mem::transmute(VIEWPORTS_CREATE.load(Ordering::Acquire)) };
    let result = original(a, b, c, d);
    slot_viewports();
    result
}

extern "system" fn viewports_refresh(a: usize, b: usize, c: usize, d: usize) -> u64 {
    // SAFETY: the address the detour stored, of the function's moved start.
    let original: extern "system" fn(usize, usize, usize, usize) -> u64 = unsafe { std::mem::transmute(VIEWPORTS_REFRESH.load(Ordering::Acquire)) };
    let result = original(a, b, c, d);
    slot_viewports();
    result
}

/// The particle manager's three arrays at its end: (offset, bytes, fill).
fn particle_arrays(s: &Subrender) -> ([(usize, usize, u8); 3], usize) {
    let all = *s.added.iter().max().unwrap_or(&0) as usize + 1;
    let mut at = s.particles.size;
    let arrays = s.particles.arrays.map(|(_, stride, fill)| {
        let array = (at, all * stride, fill);
        at += (all * stride).next_multiple_of(8);
        array
    });
    (arrays, at.next_multiple_of(16))
}

/// The particle manager's constructor as it was.
static PARTICLES: AtomicUsize = AtomicUsize::new(0);

/// In place of the particle manager's constructor: the constructor, then
/// the arrays at the object's end filled as it fills the build's.
extern "system" fn particles(this: usize, b: usize, c: usize, d: usize) -> usize {
    // SAFETY: the address the detour stored, of the function's moved start.
    let original: extern "system" fn(usize, usize, usize, usize) -> usize = unsafe { std::mem::transmute(PARTICLES.load(Ordering::Acquire)) };
    let result = original(this, b, c, d);
    if let Some(live) = LIVE.get() {
        for (at, bytes, fill) in particle_arrays(live.table).0 {
            // SAFETY: the object is allocated as long as these arrays need.
            unsafe { std::ptr::write_bytes((this + at) as *mut u8, fill, bytes) };
        }
    }
    result
}

/// The async queue's length with an event for every slot.
fn async_queue_size(s: &Subrender) -> usize {
    (s.async_queue.events_at + (*s.added.iter().max().unwrap_or(&0) as usize + 2) * 8).next_multiple_of(16)
}

/// In place of the call of the async queue's constructor: the call, then
/// an event for every slot behind the build's six.
extern "system" fn async_queue(this: usize, b: usize, c: usize, d: usize) -> usize {
    let Some(live) = LIVE.get() else { return 0 };
    let q = &live.table.async_queue;
    let rel = i32::from_le_bytes([q.construct.bytes[1], q.construct.bytes[2], q.construct.bytes[3], q.construct.bytes[4]]);
    let target = (live.base + q.construct.rva + 5).wrapping_add_signed(rel as isize);
    // SAFETY: the constructor the title's call names, and its own maker of
    // these events; the object is allocated as long as the events need.
    unsafe {
        let constructor: extern "system" fn(usize, usize, usize, usize) -> usize = std::mem::transmute(target);
        let result = constructor(this, b, c, d);
        let create: extern "system" fn() -> usize = std::mem::transmute(live.base + q.event_create);
        for slot in BUILT + 1..(async_queue_size(live.table) - q.events_at) / 8 {
            ((this + q.events_at + slot * 8) as *mut usize).write(create());
        }
        if live.keeps_async {
            async_rings(this, live.base, &live.table.title_async);
        }
        result
    }
}

/// The async queue object `this` just constructed gets a ring for each of
/// [`ASYNC_SLOTS`], as its constructor makes them for its own six.
///
/// # Safety
/// The object is the title's, on the thread that constructs it.
unsafe fn async_rings(this: usize, base: usize, t: &TitleAsync) {
    // SAFETY: the title's own allocator and release, and memory of theirs as
    // long as the rings; by contract for the object.
    unsafe {
        let allocate: extern "system" fn(usize) -> usize = std::mem::transmute(base + t.allocate);
        let release: extern "system" fn(usize) = std::mem::transmute(base + t.release);
        let rings = allocate(ASYNC_SLOTS * t.ring_stride);
        if rings == 0 {
            tracing::error!("recording threads: no memory for the async queue's rings; the title keeps its six and may stop");
            return;
        }
        for ring in (0..ASYNC_SLOTS).map(|r| rings + r * t.ring_stride) {
            for entry in 0..64 {
                ((ring + entry * 8) as *mut u64).write(t.ring_empty);
            }
            ((ring + 0x200) as *mut u64).write(u64::MAX);
            ((ring + 0x208) as *mut u64).write(0);
        }
        let old = ((this + t.rings_at) as *const usize).read();
        ((this + t.rings_at) as *mut usize).write(rings);
        ((this + t.ring_count_at) as *mut u32).write(ASYNC_SLOTS as u32);
        if old != 0 {
            release(old);
        }
    }
}

/// `jmp [rip]` and `target`: code that goes on there.
fn jump_to(target: usize) -> [u8; 14] {
    let mut code = [0; 14];
    code[..2].copy_from_slice(&[0xFF, 0x25]);
    code[6..].copy_from_slice(&(target as u64).to_le_bytes());
    code
}

/// Whether every place [`place_async`] changes holds the build's bytes: asked
/// before anything of the title is changed.
///
/// # Safety
/// The image is mapped at `base`.
unsafe fn async_sites_known(base: usize, t: &TitleAsync) -> bool {
    // SAFETY: by contract; the places are inside the image's code.
    t.sites().all(|s| unsafe { std::slice::from_raw_parts((base + s.rva) as *const u8, s.old.len()) } == s.old)
}

/// The title's contexts get 24 numbers and ten async slots.
///
/// # Safety
/// As [`place`]'s calls.
unsafe fn place_async(base: usize, t: &TitleAsync) -> Result<(), String> {
    let patch = |what: &str, site: &bogdy_game::subrender::Site, new: &[u8]| {
        // SAFETY: by contract; the bytes replaced are compared.
        unsafe { bogdy_loader::patch(base + site.rva, site.old, new) }
            .map_err(|e| format!("{what} at title+{:#x} not patched: {e}", site.rva))
    };
    // A call takes the place's first five bytes; a longer place is made
    // nothing behind it first (no title code runs yet).
    let stub = |what: &str, site: &bogdy_game::subrender::Site, routine: unsafe extern "C" fn()| {
        let (head, tail) = site.old.split_at(5);
        if !tail.is_empty() {
            // SAFETY: as above.
            unsafe { bogdy_loader::patch(base + site.rva + 5, tail, &vec![0x90; tail.len()]) }
                .map_err(|e| format!("{what} at title+{:#x} not patched: {e}", site.rva + 5))?;
        }
        // SAFETY: as above.
        unsafe { bogdy_loader::call_stub(base + site.rva, head, &jump_to(routine as usize)) }
            .map_err(|e| format!("{what} at title+{:#x} not patched: {e}", site.rva))
    };
    let with_last = |site: &bogdy_game::subrender::Site, last: &[u8]| {
        let mut new = site.old.to_vec();
        let at = new.len() - last.len();
        new[at..].copy_from_slice(last);
        new
    };
    let (c, a, r) = (&t.context_ids, &t.async_slots, &t.track_record);
    patch("the giving of a context's number", &c.alloc, &jump_to(context_id_alloc as *const () as usize))?;
    patch("the taking of a context's number", &c.release, &jump_to(context_id_release as *const () as usize))?;
    // `lea eax, [rdi*4]` becomes `[rdi*8]`, and the records start later.
    let mut scale = r.alloc_scale.old.to_vec();
    scale[2] = 0xFD;
    patch("a state record's scale", &r.alloc_scale, &scale)?;
    patch("a state record's size", &r.alloc_base_a, &with_last(&r.alloc_base_a, &0xC4u32.to_le_bytes()))?;
    patch("a state record's size", &r.alloc_base_b, &with_last(&r.alloc_base_b, &0xC7u32.to_le_bytes()))?;
    for site in &r.shift_sites {
        patch("a state record's row", site, &with_last(site, &[6]))?;
    }
    let epochs: [unsafe extern "C" fn(); 6] = [
        bogdy_track_epoch_load_1,
        bogdy_track_epoch_store_1,
        bogdy_track_epoch_load_2,
        bogdy_track_epoch_store_2,
        bogdy_track_epoch_store_3,
        bogdy_track_epoch_store_4,
    ];
    for (site, routine) in r.epoch_sites.iter().zip(epochs) {
        stub("a state record's epoch", site, routine)?;
    }
    stub("the giving of an async slot", &a.alloc, bogdy_async_slot_alloc)?;
    stub("the taking of an async slot", &a.free, bogdy_async_slot_free)?;
    for site in &a.fence_ranges {
        // `lea ecx, [rax - 15]; cmp ecx, -11`.
        patch("the range of async fence tags", site, &[0x8D, 0x48, 0xF1, 0x83, 0xF9, 0xF5])?;
    }
    Ok(())
}

/// `mov byte [rax + flag], 1` as the title has it, then the index byte:
/// the thread's number (sil) for the build's five, an added one's from
/// `added`, which are consecutive.
fn index_store_stub(s: &Subrender) -> Vec<u8> {
    let mut stub = s.index_store.old.to_vec();
    stub.extend([0x40, 0x80, 0xFE, BUILT as u8, 0x72, 0x04]); // cmp sil, 5; jb +4
    stub.extend([0x40, 0x80, 0xC6, s.added[0] - BUILT as u8]); // add sil, first - 5
    stub.extend([0x40, 0x88, 0xB0]); // mov [rax + index], sil
    stub.extend((s.index_at as u32).to_le_bytes());
    stub.push(0xC3);
    stub
}

/// `movzx r10d, byte [rax + index]` as the title has it, then the
/// thread's number from an added thread's index byte.
fn tag_stub(s: &Subrender) -> Vec<u8> {
    let mut stub = s.tag_index.old.to_vec();
    stub.extend([0x41, 0x80, 0xFA, s.added[0], 0x72, 0x04]); // cmp r10b, first; jb +4
    stub.extend([0x41, 0x83, 0xEA, s.added[0] - BUILT as u8]); // sub r10d, first - 5
    stub.push(0xC3);
    stub
}

/// Default recording-thread count when `BOGDY_SUBRENDER_WORKERS` is unset.
///
/// Scales with half the effective title/frame logical processors (`6` on 6C/12T
/// or 6P+8E bound pools, `7` on 14T, `8` on 8C/16T+): avoids oversubscribing
/// 6 physical cores with 8 recording threads alongside 6 deferred-list
/// translators and trims added-slot thunk/setter-replay work from 3 threads
/// down to 1, while staying above [`BUILT`] (`5`) so the title's async-compute
/// switch remains unchanged unless the user explicitly asks for `5`.
fn default_workers(most: usize, logical_frame_threads: usize) -> Option<usize> {
    if most <= BUILT {
        return None;
    }
    Some((logical_frame_threads / 2).clamp(BUILT + 1, most))
}

/// Parses `BOGDY_SUBRENDER_WORKERS` if set, otherwise returns [`default_workers`].
fn resolve_workers(asked: Option<&str>, most: usize, logical_frame_threads: usize) -> Option<usize> {
    let Some(text) = asked else {
        return default_workers(most, logical_frame_threads);
    };
    match text.trim().parse::<usize>() {
        Ok(n) if n <= BUILT => {
            if n < BUILT {
                tracing::warn!("recording threads: BOGDY_SUBRENDER_WORKERS={text} is below {BUILT}; clamping to {BUILT}");
            }
            None
        }
        Ok(n) if n > most => {
            tracing::warn!("recording threads: BOGDY_SUBRENDER_WORKERS={text} exceeds max {most}; clamping to {most}");
            (most > BUILT).then_some(most)
        }
        Ok(n) => Some(n),
        Err(_) => {
            let fallback = default_workers(most, logical_frame_threads);
            let shown = fallback.unwrap_or(BUILT);
            tracing::warn!("recording threads: BOGDY_SUBRENDER_WORKERS={text} is not a number ({BUILT} to {most}); using {shown}");
            fallback
        }
    }
}

/// The recording threads to run, if more than the build's: what
/// `BOGDY_SUBRENDER_WORKERS` asks for, else [`default_workers`] for the
/// effective title/frame processor pool.
fn asked(most: usize) -> Option<usize> {
    let logical = bogdy_hle::modules::placement::effective_frame_threads();
    let explicit = std::env::var("BOGDY_SUBRENDER_WORKERS").ok();
    let mut threads = resolve_workers(explicit.as_deref(), most, logical);
    // `BOGDY_THREAD_CAP` (off): the default count is held to the physical
    // cores, but not under the first count the title's switch needs.
    if explicit.is_none() {
        threads = threads.map(|n| bogdy_gpu::threadcap::cap_at_least(n, BUILT + 1));
    }
    bogdy_gpu::threadcap::report("subrender recording", threads.unwrap_or(BUILT));
    threads
}

/// Gives the title in the image at `base` the recording threads
/// [`asked`] says, if it is a build we have the table
/// for. Call before any other hook is placed (a detour's moved
/// instructions would keep an address this aims elsewhere) and before the
/// title runs.
pub fn recording_threads(blake3_hex: &str, base: usize) {
    let Some(s) = bogdy_game::hooks::hooks(blake3_hex).and_then(|h| h.subrender) else {
        tracing::warn!("hook: none for this build (recording threads); the title keeps its {BUILT}");
        return;
    };
    // Eight at most: a recording thread's context takes a bit of a byte.
    let Some(threads) = asked((BUILT + s.added.len().min(bogdy_loader::MAX_ADDED)).min(8)) else { return };
    let added = &s.added[..threads - BUILT];
    let Some(tls) = bogdy_loader::title_tls_index() else {
        tracing::warn!("recording threads: the title's TLS index is not known; the title keeps its {BUILT}");
        return;
    };
    let highest = *s.added.iter().max().unwrap_or(&0);

    // SAFETY: the table is for this exact image, mapped at `base`.
    let mut keeps_async = title_async_asked(bogdy_core::switches::var("BOGDY_TITLE_ASYNC").as_deref());
    if keeps_async && !unsafe { async_sites_known(base, &s.title_async) } {
        tracing::warn!("recording threads: BOGDY_TITLE_ASYNC: the title's code is not what is known; its async compute goes off");
        keeps_async = false;
    }

    // 1. The arrays.
    let move_arrays = |keeps_async: bool| {
        let moved: Vec<bogdy_loader::Moved> = arrays(s, keeps_async)
            .map(|t| bogdy_loader::Moved { rva: t.rva as u32, len: t.len as u32, room: room(t, highest) as u32, sites: t.sites, extra: t.extra, fields: t.fields })
            .collect();
        // SAFETY: the table is for this exact image (its hash), mapped at
        // `base`; no title code has run and no hook is placed.
        unsafe { bogdy_loader::move_data(base, &moved) }
    };
    let mut homes = move_arrays(keeps_async);
    if keeps_async && let Err(e) = &homes {
        // (Nothing is changed by a move that does not find what it knows.)
        tracing::warn!("recording threads: BOGDY_TITLE_ASYNC: the arrays of the title's async compute not moved: {e}; it goes off");
        keeps_async = false;
        homes = move_arrays(false);
    }
    let homes = match homes {
        Ok(homes) => homes,
        Err(e) => {
            tracing::warn!("recording threads: the title's arrays not moved: {e}; the title keeps its {BUILT}");
            return;
        }
    };
    let sites: u32 = arrays(s, keeps_async).map(|t| t.sites).sum();
    tracing::debug!("hook: recording threads: {} arrays moved, {sites} instructions aimed at them", homes.len());
    let live = LIVE.get_or_init(|| Live { table: s, base, homes, added, keeps_async });
    for (i, t) in arrays(s, keeps_async).enumerate() {
        if t.fill == Fill::Ones {
            // SAFETY: elements of an array of ours.
            live.added_elements(i, |element, _| unsafe { std::ptr::write_bytes(element as *mut u8, 0xFF, t.stride) });
        }
    }

    match place(s, base, tls, threads, keeps_async) {
        Ok(replayed) => tracing::info!(
            "recording threads: {threads} (index bytes {added:?} for the added ones), {replayed} setters reach each; async compute {}",
            if keeps_async { "on (BOGDY_TITLE_ASYNC=1)" } else { "off" }
        ),
        Err(e) => tracing::warn!("recording threads: {e}; the title keeps its {BUILT}"),
    }
}

/// Steps 3 to 5, the count last: with any of them missing the title keeps
/// its five threads.
fn place(s: &'static Subrender, base: usize, tls: u32, threads: usize, keeps_async: bool) -> Result<usize, String> {
    // SAFETY (every call below): the table is for this exact image (its
    // hash), mapped at `base`; each patch compares the bytes it replaces,
    // each detour decodes the function it is placed in, and no title code
    // runs yet.
    let patch = |what: &str, rva: usize, old: &[u8], new: &[u8]| unsafe {
        bogdy_loader::patch(base + rva, old, new).map_err(|e| format!("{what} at title+{rva:#x} not patched: {e}"))
    };
    let ends = |starts: &[usize]| -> Result<Vec<(usize, usize)>, String> {
        let rvas: Vec<u32> = starts.iter().map(|&f| f as u32).collect();
        unsafe { bogdy_loader::function_ends(base, &rvas) }
            .iter()
            .zip(starts)
            .map(|(end, &start)| end.map(|end| (base + start, base + end as usize)).ok_or(format!("title+{start:#x} is no function of the image")))
            .collect()
    };
    let detour = |what: &str, rva: usize, hook: usize, original: &AtomicUsize| -> Result<(), String> {
        let (start, end) = ends(&[rva])?[0];
        unsafe { bogdy_loader::detour_found(start, end, hook, original) }.map_err(|e| format!("{what} at title+{rva:#x} not placed: {e}"))
    };
    let with_last = |site: &bogdy_game::subrender::Site, last: &[u8]| -> Vec<u8> {
        let mut new = site.old.to_vec();
        let at = new.len() - last.len();
        new[at..].copy_from_slice(last);
        new
    };

    // 3. The setters.
    bogdy_loader::replay_bytes(tls, s.flag_at, s.index_at);
    let dirty = LIVE.get().map_or(0, |live| live.homes[s.dirty_words]);
    bogdy_loader::replay_dirty(std::array::from_fn(|row| dirty + s.tables[s.dirty_words].rows[row]));
    let starts: Vec<usize> = s.replay.iter().map(|&(start, _)| start).collect();
    let functions: Vec<(usize, usize, u32)> = ends(&starts)?.iter().zip(s.replay).map(|(&(start, end), &(_, dirty))| (start, end, dirty)).collect();
    let failed = unsafe { bogdy_loader::replay_install(&functions) };
    if let Some((at, e)) = failed.first() {
        return Err(format!("{} of {} setters not detoured, the first at {at:#x}: {e}", failed.len(), s.replay.len()));
    }

    // 5. Arrays inside objects, and elements the title constructs.
    let p = &s.particles;
    let (arrays, size) = particle_arrays(s);
    patch("the particle manager's size", p.alloc.rva, p.alloc.old, &with_last(&p.alloc, &(size as u32).to_le_bytes()))?;
    patch("the particle manager's size", p.free.rva, p.free.old, &with_last(&p.free, &(size as u32).to_le_bytes()))?;
    detour("the particle manager's constructor", p.constructor, particles as *const () as usize, &PARTICLES)?;
    for &(rva, array) in p.uses {
        patch("a particle array's offset", rva, &(p.arrays[array].0 as u32).to_le_bytes(), &(arrays[array].0 as u32).to_le_bytes())?;
    }
    let q = &s.async_queue;
    let size = (async_queue_size(s) as u32).to_le_bytes();
    patch("the async queue's size", q.alloc.rva, q.alloc.old, &with_last(&q.alloc, &size))?;
    patch("the async queue's size", q.free.rva, q.free.old, &with_last(&q.free, &size))?;
    unsafe { bogdy_loader::call_site(base + q.construct.rva, &q.construct.bytes, async_queue as *const () as usize) }
        .map_err(|e| format!("the async queue's constructor call not replaced: {e}"))?;
    for (k, b) in s.built.iter().enumerate() {
        unsafe { bogdy_loader::call_after(base + b.call.rva, &b.call.bytes, built, k) }
            .map_err(|e| format!("the call at title+{:#x} not replaced: {e}", b.call.rva))?;
    }
    for (site, size) in s.grown {
        patch("an object's size", site.rva, site.old, &with_last(site, &size.to_le_bytes()))?;
    }
    detour("the slot viewports' maker", s.slot_viewports.create, viewports_create as *const () as usize, &VIEWPORTS_CREATE)?;
    detour("the slot viewports' refresh", s.slot_viewports.refresh, viewports_refresh as *const () as usize, &VIEWPORTS_REFRESH)?;
    detour("the reset of an array", s.reset.0, reset as *const () as usize, &RESET)?;

    // 4. Counted or encoded by thread.
    unsafe { bogdy_loader::call_stub(base + s.tag_index.rva, s.tag_index.old, &tag_stub(s)) }
        .map_err(|e| format!("the waiter's tag at title+{:#x} not patched: {e}", s.tag_index.rva))?;
    unsafe { bogdy_loader::call_stub(base + s.index_store.rva, s.index_store.old, &index_store_stub(s)) }
        .map_err(|e| format!("the index byte's store at title+{:#x} not patched: {e}", s.index_store.rva))?;
    // Every rank the table of ours has an entry for; the title fills as
    // many as it has threads and the rest stay 0, which is what a rank
    // without an entry gets.
    for bound in &s.rank_bounds {
        patch("a rank bound", bound.rva, bound.old, &with_last(bound, &[(BUILT + s.added.len() - 1) as u8]))?;
    }
    let routines: [unsafe extern "C" fn(); 6] = [
        bogdy_track_load_first,
        bogdy_track_store_first,
        bogdy_track_clear_second,
        bogdy_track_load_second,
        bogdy_track_store_second,
        bogdy_track_clear_first,
    ];
    for (site, routine) in s.track_slots.iter().zip(routines) {
        // `jmp [rip]` and the routine's address: the title's call of the
        // stub goes on into the routine, which returns to the title.
        let mut stub = vec![0xFF, 0x25, 0, 0, 0, 0];
        stub.extend((routine as usize as u64).to_le_bytes());
        unsafe { bogdy_loader::call_stub(base + site.rva, site.old, &stub) }
            .map_err(|e| format!("a state record's slot at title+{:#x} not patched: {e}", site.rva))?;
    }
    let views: [unsafe extern "C" fn(); 2] = [bogdy_shadow_view_r12, bogdy_shadow_view_r15];
    for (site, routine) in s.shadow_views.iter().zip(views) {
        let mut stub = vec![0xFF, 0x25, 0, 0, 0, 0];
        stub.extend((routine as usize as u64).to_le_bytes());
        unsafe { bogdy_loader::call_stub(base + site.rva, site.old, &stub) }
            .map_err(|e| format!("a shadow map's view at title+{:#x} not patched: {e}", site.rva))?;
    }
    unsafe { bogdy_loader::call_after(base + s.track_made.rva, &s.track_made.bytes, track_made, 0) }
        .map_err(|e| format!("the state record's clearing at title+{:#x} not replaced: {e}", s.track_made.rva))?;
    patch("the contexts' slot mask", s.context_slots.rva, s.context_slots.old, &with_last(&s.context_slots, &[((1u32 << threads) - 1) as u8]))?;
    detour("frame_run_render_phases", s.run_phases, run_phases as *const () as usize, &RUN_PHASES)?;
    if keeps_async {
        // SAFETY: as above.
        unsafe { place_async(base, &s.title_async) }?;
    } else {
        patch("async compute's switch", s.async_compute.rva, s.async_compute.old, &with_last(&s.async_compute, &[0]))?;
    }
    patch("the count", s.count.rva, s.count.old, &with_last(&s.count, &(threads as u32).to_le_bytes()))?;
    Ok(s.replay.len())
}
