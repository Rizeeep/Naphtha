//! Host copies of memory the GPU owns outside the title's alias pool
//! (`crate::shadow`'s owned copies), placed in heaps shared by many.
//!
//! Each such copy was a committed buffer of its own. Making one is a call
//! into the kernel, 1 to 3 ms on an RTX 5060, on the title's render thread
//! that binds the view asking for it. A frame reset made about 210 of them
//! in one frame (190 to 370 ms of the reset's stall), and the world's entry
//! 2,320 (640 ms). Placing a buffer in a heap made already takes
//! microseconds.
//!
//! A copy is placed at the next free offset of the heap made last, and a
//! range is never placed twice: a heap is zeroed when it is made, so a copy
//! starts with zeroed bytes, as a committed buffer did. When a copy does not
//! fit, a new heap is made and the last one is let go here: each placed copy
//! holds its heap (`crate::poolheap::hold`), so a heap goes with the last
//! copy in it, after the card is done with that copy. A copy larger than
//! [`LARGEST`] is committed as before, and so is one whose heap or placement
//! the host refuses.
//!
//! **What heaps keep.** A copy that lives on keeps its whole heap, with the
//! ranges of copies gone before it. So the bytes of the copies alive
//! (`Counts::live`) and of the heaps they keep (`Counts::kept`) are
//! counted, and a heap is made only while the heaps kept, with it, stay
//! within twice the copies alive and [`SLACK`] ([`may_grow`]). Past that a
//! copy is committed on its own until copies are let go. So the heaps
//! kept never pass twice the most bytes of copies alive at once, the slack
//! and the heap being filled; a committed buffer each kept the bytes alive.
//!
//! **Reusing freed ranges** (`BOGDY_COPY_SLAB_REUSE`, on by default on AMD
//! cards only, `0`/`off`/`false`/`no` gives the V2.5 heaps, [`reuse_on`];
//! it is what took the hitches of making copies away; opt-in for a while
//! after the V2.6 FINAL build hung the card in a start in a car, cause not
//! known). The heaps above never place a range twice, so a heap
//! is only given back once every copy in it is gone. With the switch, heaps
//! are of [`REUSE_HEAP`] and kept by this module ([`Reuse`]): a copy's range
//! goes back to its heap when the host destroys the copy's buffer (a
//! [`Piece`] in the buffer's private data), and is placed again only once
//! every submission started before that, and [`REUSE_GRACE`] more, have
//! finished (`crate::host::submissions`): no list the card may still run
//! reads it, also one closed before the buffer went and sent after it that
//! names the range by its address without holding the buffer.
//! A range placed again is cleared to zero by the CPU through a mapping of
//! the whole heap before the buffer is placed: a copy still starts zeroed,
//! as a committed buffer does. That is why the heaps are ones the CPU maps:
//! card memory of a GPU upload heap (where the host has them, else these
//! copies keep the heaps above) and the PC's memory for the shared ones.
//! Heaps left completely free are let go past a small spare.
//!
//! **Only copies the card never writes reuse ranges** ([`Writer`]). A copy
//! the card may write keeps the heaps above, as in V2.5, with the switch
//! on too: memory the GPU owns (a build's scratch, unordered-access
//! destinations, the indirect arguments and counts the title's compute
//! writes; all its bytes come from the card) and a copy in the PC's memory
//! that shaders may write. Only a copy the CPU writes and the card only
//! reads (a buffer object of `crate::bufobj`'s class) is placed in reused
//! ranges, in a GPU upload heap. With the switch on, every copy of the
//! card's memory had been in a GPU upload heap, also the ones the card
//! writes; both starts in a car that hung the card (V2.6 FINAL and TEST3)
//! had that and had placed no range again yet, and the starts in a car
//! without the switch did not hang. That the memory type is the cause is
//! not proven; the copies the card writes are taken out of it as a
//! precaution. Each kind keeps its own bound ([`Counts`]); the memory line
//! says how many copies went where ([`line`]).

use std::collections::BTreeMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::{
    D3D12_HEAP_DESC, D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS, D3D12_HEAP_PROPERTIES,
    D3D12_HEAP_TYPE_DEFAULT, ID3D12Heap, ID3D12Resource,
};
use windows::core::{GUID, HRESULT, IUnknown, Interface};

/// The bytes of a heap.
const HEAP: u64 = 16 << 20;
/// The largest copy placed: one heap holds 16 of them at least.
const LARGEST: u64 = 1 << 20;
/// A buffer's placement alignment.
const ALIGN: u64 = 1 << 16;
/// What the heaps kept may hold past twice the copies alive.
const SLACK: u64 = 64 << 20;
/// Tighter slack for small-VRAM cards (`cardmem::tight_budget`), avoiding
/// pinning extra 16 MiB slab heaps when local VRAM is tight.
const TIGHT_SLACK: u64 = 16 << 20;

/// The bytes of copies placed and alive, and of the heaps that hold them
/// (with the one placed in now).
#[derive(Default)]
struct Counts {
    live: AtomicU64,
    kept: AtomicU64,
}

static COUNTS: Counts = Counts {
    live: AtomicU64::new(0),
    kept: AtomicU64::new(0),
};

/// A heap's share of `Counts::kept`, given back when the last copy in it
/// and the heap's turn as the one placed in are over.
struct Book {
    counts: &'static Counts,
}

impl Drop for Book {
    fn drop(&mut self) {
        self.counts.kept.fetch_sub(HEAP, Relaxed);
    }
}

/// A copy's place: kept with the copy, it counts the copy's bytes as alive
/// and its heap as kept until the copy is let go. With reused ranges it also
/// holds the range until [`hold`] hands it to the copy's buffer; a range
/// still held here when the place goes (the buffer was never made or never
/// took it) is given back at once.
pub(crate) struct Placed {
    counts: &'static Counts,
    /// Its heap's share of `Counts::kept` (heaps that never place a range
    /// twice), held, not read.
    _book: Option<Arc<Book>>,
    range: Option<Range>,
    bytes: u64,
    /// In a heap whose freed ranges are placed again ([`Reuse`]).
    reused: bool,
}

impl Placed {
    /// Shaders wrote the copy placed here ([`Writer`]): one in a reused
    /// range is a copy only the CPU was to write (a buffer object that broke
    /// its class: this list's writes stay in it, then it is replaced). Counted
    /// for the memory line and said once, nothing else.
    pub(crate) fn card_wrote(&self) {
        if !self.reused {
            return;
        }
        if CARD_WROTE_REUSED.fetch_add(1, Relaxed) == 0 {
            tracing::warn!(
                bytes = self.bytes,
                "host copies: shaders wrote a copy in a reused range, one only the CPU was to write (a buffer object \
                 left its class); its next copy is another (said once, counted in the memory line)"
            );
        }
    }
}

/// Copies in reused ranges shaders wrote anyway ([`Placed::card_wrote`]).
static CARD_WROTE_REUSED: AtomicU64 = AtomicU64::new(0);

impl Drop for Placed {
    fn drop(&mut self) {
        self.counts.live.fetch_sub(self.bytes, Relaxed);
        if let Some(range) = self.range.take() {
            range.give_back();
        }
    }
}

/// Where in a heap whose next free offset is `next` a buffer of `size`
/// bytes goes (the offset, and the next free one after it); `None` if it
/// does not fit.
fn fit(next: u64, size: u64) -> Option<(u64, u64)> {
    let at = next.checked_next_multiple_of(ALIGN)?;
    let end = at.checked_add(size.checked_next_multiple_of(ALIGN)?)?;
    (end <= HEAP).then_some((at, end))
}

/// Whether one more heap may be made for a copy of `size` bytes, with
/// `live` bytes of copies alive, `kept` bytes of heaps kept, and `slack`.
fn may_grow_with_slack(live: u64, kept: u64, size: u64, slack: u64) -> bool {
    may_grow_by(live, kept, size, slack, HEAP)
}

/// [`may_grow_with_slack`] for a heap of `heap` bytes.
fn may_grow_by(live: u64, kept: u64, size: u64, slack: u64, heap: u64) -> bool {
    kept.saturating_add(heap)
        <= live
            .saturating_add(size)
            .saturating_mul(2)
            .saturating_add(slack)
}

/// The heap placed in now, and its next free offset.
struct Now<H> {
    heap: H,
    next: u64,
    book: Arc<Book>,
}

/// The heaps copies are placed in, of `H` (a host heap; a stand-in in the
/// tests).
struct Slabs<H> {
    counts: &'static Counts,
    now: Option<Now<H>>,
}

impl<H: Clone> Slabs<H> {
    /// A heap and an offset in it, never placed before, for a buffer of
    /// `size` bytes, made by `make` if the last does not hold it; `None`
    /// for a copy to commit on its own.
    #[cfg(test)]
    fn place(&mut self, size: u64, make: impl FnOnce() -> Option<H>) -> Option<(H, u64, Placed)> {
        self.place_with(size, true, SLACK, make)
    }

    fn place_with(
        &mut self,
        size: u64,
        allow_grow: bool,
        slack: u64,
        make: impl FnOnce() -> Option<H>,
    ) -> Option<(H, u64, Placed)> {
        if size == 0 || size > LARGEST {
            return None;
        }
        let bytes = size.next_multiple_of(ALIGN);
        let counts = self.counts;
        if let Some(n) = self.now.as_mut()
            && let Some((at, end)) = fit(n.next, bytes)
        {
            n.next = end;
            counts.live.fetch_add(bytes, Relaxed);
            let placed = Placed {
                counts,
                _book: Some(n.book.clone()),
                range: None,
                bytes,
                reused: false,
            };
            return Some((n.heap.clone(), at, placed));
        }
        // The last heap is let go here: the copies in it hold it.
        self.now = None;
        if !allow_grow || !may_grow_with_slack(counts.live.load(Relaxed), counts.kept.load(Relaxed), bytes, slack) {
            return None;
        }
        let heap = make()?;
        counts.kept.fetch_add(HEAP, Relaxed);
        let book = Arc::new(Book { counts });
        let (at, end) = fit(0, bytes)?;
        counts.live.fetch_add(bytes, Relaxed);
        let placed = Placed {
            counts,
            _book: Some(book.clone()),
            range: None,
            bytes,
            reused: false,
        };
        self.now = Some(Now {
            heap: heap.clone(),
            next: end,
            book,
        });
        Some((heap, at, placed))
    }
}

// The two heap types have different budgets and mapping requirements.
// Do not let system memory occupancy prevent a VRAM allocation or vice
// versa. A slab never reuses a range, so a partial copy still starts zeroed.
static SHARED_COUNTS: Counts = Counts {
    live: AtomicU64::new(0),
    kept: AtomicU64::new(0),
};
static SLABS: Mutex<Slabs<ID3D12Heap>> = Mutex::new(Slabs { counts: &COUNTS, now: None });
static SHARED: Mutex<Slabs<ID3D12Heap>> = Mutex::new(Slabs { counts: &SHARED_COUNTS, now: None });

/// Whether a new heap may be made now, and the slack past the copies alive: tighter
/// on a small-VRAM card, and no growth there past the card's target.
fn growth() -> (bool, u64) {
    let tight = crate::cardmem::tight_budget();
    let allow_grow = !(tight && crate::cardmem::figures().is_some_and(|f| f.used >= f.target()));
    (allow_grow, if tight { TIGHT_SLACK } else { SLACK })
}

/// Owned-copy slab placement defaults on (upstream#1634).
fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    crate::perf_flags::env_bool(&ON, "BOGDY_COPY_SLAB", "owned-copy slab heaps")
}

/// Who writes a copy's bytes, as its maker knows when it is made: where it
/// may be placed ([`reuses`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Writer {
    /// The card may write it: memory the GPU owns (`crate::shadow`'s owned
    /// copies: a build's scratch, unordered-access destinations, indirect
    /// arguments and counts; nothing but the card puts bytes in them), or a
    /// copy in the PC's memory that shaders may write. Always in heaps that
    /// never place a range twice, as in V2.5.
    Card,
    /// Only the CPU writes it and the card only reads it: a buffer object of
    /// `crate::bufobj`'s class, its bytes uploaded from title memory (one
    /// shaders write leaves the class and its next copy is another). In
    /// reused ranges with `BOGDY_COPY_SLAB_REUSE`.
    Cpu,
}

/// Whether a copy `writer` writes goes to reused ranges, with reuse `on`
/// for its memory: only one the card never writes.
fn reuses(on: bool, writer: Writer) -> bool {
    on && writer == Writer::Cpu
}

/// Copies placed while reuse is on, by where they went: the card may write
/// them, so in heaps that never place a range twice (the card's memory, the
/// PC's), and only the CPU writes them, in reused ranges (the card's, the
/// PC's); for the memory line ([`line`]).
static ROUTED: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// Counts a copy placed while reuse is on ([`ROUTED`]).
fn routed(reused: bool, shared: bool) {
    if reuse_on() {
        ROUTED[usize::from(reused) * 2 + usize::from(shared)].fetch_add(1, Relaxed);
    }
}

/// A range for a copy in the card's memory that `writer` writes, that
/// starts zeroed, or None to commit on its own. The caller hands it to the
/// buffer it places there with [`hold`].
pub(crate) fn place(size: u64, writer: Writer) -> Option<(ID3D12Heap, u64, Placed)> {
    if !enabled() {
        return None;
    }
    let (allow_grow, slack) = growth();
    let reused = reuses(card_reuse_on(), writer);
    let got = if reused {
        place_reused(&CARD_REUSE, size, allow_grow, slack, false)
    } else {
        SLABS.lock().unwrap_or_else(|e| e.into_inner()).place_with(size, allow_grow, slack, || make(false))
    };
    if got.is_some() {
        routed(reused, false);
    }
    got
}

/// `buffer`, placed in `heap` at a range of [`place`], holds the heap until
/// the host destroys it ([`crate::poolheap::hold`]) and, with reused ranges,
/// gives the range back then ([`Piece`]). `false` where it cannot be made
/// to: the caller lets the buffer and `placed` go (the range goes back at
/// once, no submission having named the buffer) and makes the copy on its
/// own.
pub(crate) fn hold(buffer: &ID3D12Resource, heap: &ID3D12Heap, placed: &mut Placed) -> bool {
    crate::poolheap::hold(buffer, heap) && arm(buffer, placed)
}

/// Hands the range `placed` holds (reused ranges only) to `buffer`'s private
/// data, to be given back when the host destroys the buffer.
fn arm(buffer: &ID3D12Resource, placed: &mut Placed) -> bool {
    let Some(range) = placed.range.as_ref() else { return true };
    let piece = Box::into_raw(Box::new(Piece {
        methods: &METHODS,
        refs: AtomicU32::new(1),
        returns: range.returns,
        heap: range.heap,
        at: range.at,
        len: range.len,
    }));
    // SAFETY: a COM object of ours, its first field its method table; the
    // `IUnknown` made here owns the reference it was made with.
    let unknown = unsafe { IUnknown::from_raw(piece.cast()) };
    // SAFETY: a plain call on a live buffer; the host takes a reference of
    // its own and releases it when it destroys the buffer.
    match unsafe { buffer.SetPrivateDataInterface(&PIECE_KEY, &unknown) } {
        Ok(()) => {
            // The host's reference gives the range back from now on.
            placed.range = None;
            true
        }
        Err(e) => {
            // `placed` gives the range back when the caller lets it go; the
            // piece must not do so too, so it is freed here without its
            // `release` (which would give the range back a second time).
            let raw = unknown.into_raw().cast::<Piece>();
            // SAFETY: `raw` is the box made above; nothing else holds it
            // unless the host kept a reference despite the error, and then
            // it stays alive (left alone, as before).
            if unsafe { &*raw }.refs.load(std::sync::atomic::Ordering::Acquire) == 1 {
                // SAFETY: the only reference, made by `Box::into_raw` above.
                drop(unsafe { Box::from_raw(raw) });
            }
            static SAID: std::sync::Once = std::sync::Once::new();
            SAID.call_once(|| {
                tracing::warn!(error = %e, "host copies: a copy placed in a reused range could not carry it: made on its own (said once)")
            });
            false
        }
    }
}

#[cfg(test)]
fn place_owned<H: Clone>(
    slabs: &Mutex<Slabs<H>>,
    size: u64,
    enabled: bool,
    make: impl FnOnce() -> Option<H>,
) -> Option<(H, u64, Placed)> {
    if !enabled {
        return None;
    }
    slabs.lock().unwrap_or_else(|e| e.into_inner()).place(size, make)
}

/// Adapted from upstream#5400. Retain the heap on the resource
/// itself before publishing it, including when it is a staging buffer
/// whose lifetime can extend past the shadow's.
///
/// `writer` writes the buffer: only one the card never writes goes to
/// reused ranges ([`Writer`]).
pub(crate) fn shadow_buffer(
    size: u64,
    shared: bool,
    writer: Writer,
) -> Option<(windows::Win32::Graphics::Direct3D12::ID3D12Resource, Placed)> {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if size == 0 || size > LARGEST || !crate::perf_flags::env_bool(&ON, "BOGDY_SHADOW_SLABS", "pool small shadow buffers") {
        return None;
    }
    let (heap, offset, mut placed) = if shared {
        let (allow_grow, slack) = growth();
        let reused = reuses(shared_reuse_on(), writer);
        let got = if reused {
            place_reused(&SHARED_REUSE, size, allow_grow, slack, true)?
        } else {
            SHARED.lock().unwrap_or_else(|e| e.into_inner()).place_with(size, allow_grow, slack, || make(true))?
        };
        routed(reused, true);
        got
    } else {
        place(size, writer)?
    };
    let buffer = crate::host::host()?.uav_buffer_from(&heap, offset, size)?;
    if !hold(&buffer, &heap, &mut placed) {
        return None;
    }
    crate::host::note_buffer(if shared { "shared" } else { "unordered access" }, &buffer, size);
    Some((buffer, placed))
}

fn properties(shared: bool) -> D3D12_HEAP_PROPERTIES {
    use windows::Win32::Graphics::Direct3D12::{
        D3D12_CPU_PAGE_PROPERTY_WRITE_BACK, D3D12_HEAP_TYPE_CUSTOM, D3D12_MEMORY_POOL_L0,
    };
    if shared {
        D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_CUSTOM,
            CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_WRITE_BACK,
            MemoryPoolPreference: D3D12_MEMORY_POOL_L0,
            ..Default::default()
        }
    } else {
        D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() }
    }
}

fn make(shared: bool) -> Option<ID3D12Heap> {
    let host = crate::host::host()?;
    let counts = if shared { &SHARED_COUNTS } else { &COUNTS };
    let desc = D3D12_HEAP_DESC {
        SizeInBytes: HEAP,
        Properties: properties(shared),
        Alignment: 0,
        Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
    };
    let mut heap: Option<ID3D12Heap> = None;
    // SAFETY: plain creation.
    let made = crate::heaps::timed_make(if shared { "shared buffer copies" } else { "card buffer copies" }, HEAP, || unsafe { host.device.CreateHeap(&desc, &mut heap) });
    let Some(heap) = made.as_ref().ok().and(heap) else {
        static SAID: [std::sync::Once; 2] = [const { std::sync::Once::new() }; 2];
        SAID[usize::from(shared)].call_once(|| {
            tracing::warn!(error = ?made.err(), shared, "host copies: no heap to place them in: each is made on its own (said once)")
        });
        return None;
    };
    crate::hostmem::heap(crate::hostmem::Pool::Copies, &heap);
    crate::host::name(&heap, || if shared { "shared buffer copies".to_owned() } else { "GPU buffer copies".to_owned() });
    tracing::debug!(
        shared,
        live_mb = counts.live.load(Relaxed) >> 20,
        kept_mb = (counts.kept.load(Relaxed) + HEAP) >> 20,
        "host copies: a heap made for buffer copies"
    );
    Some(heap)
}

// ---------------------------------------------------------------------------
// Reused ranges (`BOGDY_COPY_SLAB_REUSE`)

/// The bytes of a heap whose freed ranges are placed again: four of the
/// largest copy.
const REUSE_HEAP: u64 = 4 << 20;
/// Completely free heaps kept for the next copies (past it they are let go),
/// and the same on a small-VRAM card (`cardmem::tight_budget`).
const REUSE_SPARE: u64 = 16 << 20;
const TIGHT_REUSE_SPARE: u64 = 8 << 20;
/// Submissions a range given back waits for past those started when it
/// came back, before it is placed again ([`Returns::give`]). The stamp
/// counts the submissions started; a list closed before the buffer went is
/// in none of them yet, and it may name the range by its address without
/// holding the buffer (a ray-tracing list run behind a later fill's builds
/// traces structures it holds no span of, `crate::rt`'s module notes; the
/// title keeps a few frames of lists). The next submissions are where such
/// a list goes: about four frames of them at their usual count, tens of
/// milliseconds before a range is placed again.
const REUSE_GRACE: u64 = 16;

/// A free range of a heap: `dirty` where a copy's bytes may still be in it
/// (it is cleared before it is placed again); a heap starts clean, as the
/// host zeroes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Hole {
    at: u64,
    len: u64,
    dirty: bool,
}

/// A range given back: heap `heap`, `[at, at + len)`, free once the
/// submissions started when it was given back and [`REUSE_GRACE`] more
/// (`stamp`) have finished.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Back {
    heap: u64,
    at: u64,
    len: u64,
    stamp: u64,
}

/// The ranges given back since the allocator last looked, from any thread
/// (the host destroys buffers where their last reference goes). Its own
/// lock, never held with another: a buffer let go under the allocator's lock
/// does not wait on it.
struct Returns {
    list: Mutex<Vec<Back>>,
    /// The submissions started so far (`crate::host::title_started`: a call
    /// of the title's sent in parts is one; a stand-in in
    /// the tests).
    now: fn() -> u64,
}

impl Returns {
    /// Stamped with the submissions started now and [`REUSE_GRACE`] more:
    /// what a list closed before now and not yet sent names is covered too.
    fn give(&self, heap: u64, at: u64, len: u64) {
        let stamp = (self.now)().saturating_add(REUSE_GRACE);
        self.list.lock().unwrap_or_else(|e| e.into_inner()).push(Back { heap, at, len, stamp });
    }

    fn take(&self) -> Vec<Back> {
        std::mem::take(&mut *self.list.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

/// A placed range not yet handed to its buffer ([`arm`]).
struct Range {
    returns: &'static Returns,
    heap: u64,
    at: u64,
    len: u64,
}

impl Range {
    fn give_back(self) {
        self.returns.give(self.heap, self.at, self.len);
    }
}

/// What the memory line says of an allocator that reuses ranges.
#[derive(Default)]
struct Stats {
    /// Heaps kept now.
    heaps: AtomicU64,
    /// Bytes in free ranges the card is done with, and in ranges given back
    /// that may still be in use.
    free: AtomicU64,
    waiting: AtomicU64,
    /// Copies placed in a range never used, and in a range used before
    /// (with its bytes, all cleared first).
    fresh: AtomicU64,
    reused: AtomicU64,
    reused_bytes: AtomicU64,
    /// Heaps made and let go since the start, and copies left to commit on
    /// their own (no room and no heap allowed, or none made).
    made: AtomicU64,
    let_go: AtomicU64,
    refused: AtomicU64,
}

impl Stats {
    const fn new() -> Self {
        Stats {
            heaps: AtomicU64::new(0),
            free: AtomicU64::new(0),
            waiting: AtomicU64::new(0),
            fresh: AtomicU64::new(0),
            reused: AtomicU64::new(0),
            reused_bytes: AtomicU64::new(0),
            made: AtomicU64::new(0),
            let_go: AtomicU64::new(0),
            refused: AtomicU64::new(0),
        }
    }
}

/// A heap kept by [`Reuse`]: its free ranges on 64 KiB, sorted and merged,
/// and the bytes out of them (placed, or given back and not yet free).
struct Slab<H> {
    heap: H,
    holes: Vec<Hole>,
    taken: u64,
}

impl<H> Slab<H> {
    /// Frees `[at, at + len)`, merged with the free ranges beside it.
    fn free(&mut self, at: u64, len: u64) {
        let i = self.holes.partition_point(|h| h.at < at);
        let mut hole = Hole { at, len, dirty: true };
        if i < self.holes.len() && hole.at + hole.len == self.holes[i].at {
            let next = self.holes.remove(i);
            hole.len += next.len;
        }
        if i > 0 && self.holes[i - 1].at + self.holes[i - 1].len == hole.at {
            let prev = &mut self.holes[i - 1];
            prev.len += hole.len;
            prev.dirty = true;
        } else {
            self.holes.insert(i, hole);
        }
        self.taken -= len;
    }

    /// The first free range of `bytes`, taken from the front of the first
    /// hole that holds it: its offset and whether it must be cleared.
    fn take(&mut self, bytes: u64) -> Option<(u64, bool)> {
        let i = self.holes.iter().position(|h| h.len >= bytes)?;
        let hole = &mut self.holes[i];
        let got = (hole.at, hole.dirty);
        hole.at += bytes;
        hole.len -= bytes;
        if hole.len == 0 {
            self.holes.remove(i);
        }
        self.taken += bytes;
        Some(got)
    }
}

/// Heaps of [`REUSE_HEAP`] of `H` (a host heap with its mapping; a stand-in
/// in the tests) whose ranges are placed again once free.
struct Reuse<H> {
    counts: &'static Counts,
    returns: &'static Returns,
    stats: &'static Stats,
    heaps: BTreeMap<u64, Slab<H>>,
    /// Ranges given back that the card may still use.
    waiting: Vec<Back>,
    next: u64,
}

impl<H: Clone> Reuse<H> {
    const fn new(counts: &'static Counts, returns: &'static Returns, stats: &'static Stats) -> Self {
        Reuse { counts, returns, stats, heaps: BTreeMap::new(), waiting: Vec::new(), next: 0 }
    }

    /// Frees the ranges given back whose submissions have finished
    /// (`finished`, the submissions finished so far), and takes out of the
    /// heaps those left completely free past `spare` bytes of them: the
    /// caller lets them go, outside the lock.
    fn settle(&mut self, finished: u64, spare: u64) -> Vec<H> {
        let back = self.returns.take();
        for b in &back {
            self.stats.waiting.fetch_add(b.len, Relaxed);
        }
        self.waiting.extend(back);
        let stats = self.stats;
        let heaps = &mut self.heaps;
        self.waiting.retain(|b| {
            if b.stamp > finished {
                return true;
            }
            stats.waiting.fetch_sub(b.len, Relaxed);
            match heaps.get_mut(&b.heap) {
                Some(slab) => {
                    slab.free(b.at, b.len);
                    stats.free.fetch_add(b.len, Relaxed);
                }
                // A heap is let go only once nothing is out of it: never.
                None => debug_assert!(false, "a range given back to a heap let go"),
            }
            false
        });
        let mut kept_free = 0;
        let empty: Vec<u64> = heaps
            .iter()
            .filter(|(_, s)| s.taken == 0)
            .map(|(&id, _)| id)
            .filter(|_| {
                kept_free += REUSE_HEAP;
                kept_free > spare
            })
            .collect();
        let mut gone = Vec::with_capacity(empty.len());
        for id in empty {
            if let Some(slab) = heaps.remove(&id) {
                self.counts.kept.fetch_sub(REUSE_HEAP, Relaxed);
                stats.free.fetch_sub(REUSE_HEAP, Relaxed);
                stats.heaps.fetch_sub(1, Relaxed);
                stats.let_go.fetch_add(1, Relaxed);
                gone.push(slab.heap);
            }
        }
        gone
    }

    /// A range of `size` bytes (on 64 KiB) that starts zeroed: a free one,
    /// cleared by `zero` if a copy used it before, else the front of a heap
    /// made by `make` while the heaps kept stay within twice the copies
    /// alive and `slack` (as [`may_grow_with_slack`]); `None` for a copy to
    /// commit on its own.
    fn place(
        &mut self,
        size: u64,
        allow_grow: bool,
        slack: u64,
        make: impl FnOnce() -> Option<H>,
        mut zero: impl FnMut(&H, u64, u64),
    ) -> Option<(H, u64, Placed)> {
        if size == 0 || size > LARGEST {
            return None;
        }
        let bytes = size.next_multiple_of(ALIGN);
        let found = self.heaps.iter_mut().find_map(|(&id, slab)| slab.take(bytes).map(|(at, dirty)| (id, at, dirty)));
        let (id, at) = match found {
            Some((id, at, dirty)) => {
                let slab = &self.heaps[&id];
                self.stats.free.fetch_sub(bytes, Relaxed);
                if dirty {
                    zero(&slab.heap, at, bytes);
                    self.stats.reused.fetch_add(1, Relaxed);
                    self.stats.reused_bytes.fetch_add(bytes, Relaxed);
                } else {
                    self.stats.fresh.fetch_add(1, Relaxed);
                }
                (id, at)
            }
            None => {
                let grow = allow_grow
                    && may_grow_by(self.counts.live.load(Relaxed), self.counts.kept.load(Relaxed), bytes, slack, REUSE_HEAP);
                let Some(heap) = grow.then(make).flatten() else {
                    self.stats.refused.fetch_add(1, Relaxed);
                    return None;
                };
                let id = self.next;
                self.next += 1;
                self.counts.kept.fetch_add(REUSE_HEAP, Relaxed);
                self.stats.heaps.fetch_add(1, Relaxed);
                self.stats.made.fetch_add(1, Relaxed);
                self.stats.free.fetch_add(REUSE_HEAP - bytes, Relaxed);
                self.stats.fresh.fetch_add(1, Relaxed);
                let holes = vec![Hole { at: bytes, len: REUSE_HEAP - bytes, dirty: false }];
                self.heaps.insert(id, Slab { heap, holes, taken: bytes });
                (id, 0)
            }
        };
        self.counts.live.fetch_add(bytes, Relaxed);
        let placed = Placed {
            counts: self.counts,
            _book: None,
            range: Some(Range { returns: self.returns, heap: id, at, len: bytes }),
            bytes,
            reused: true,
        };
        Some((self.heaps[&id].heap.clone(), at, placed))
    }
}

/// The CPU's pointer to a heap's bytes ([`Mapped`]).
#[derive(Clone, Copy)]
struct Bytes(*mut u8);

// SAFETY: the mapping of a heap kept with it ([`Mapped`]); written only under
// the allocator's lock, in ranges no buffer the card may use lies in.
unsafe impl Send for Bytes {}

/// A heap whose freed ranges are placed again, with a buffer over the whole
/// of it that the CPU maps to clear them: never used on the card.
#[derive(Clone)]
struct Mapped {
    heap: ID3D12Heap,
    _span: ID3D12Resource,
    bytes: Bytes,
}

static RETURNS: [Returns; 2] = [const { Returns { list: Mutex::new(Vec::new()), now: crate::host::title_started } }; 2];
static STATS: [Stats; 2] = [const { Stats::new() }; 2];
/// The copies and heaps of reused ranges (the card's, the PC's), apart from
/// those of the heaps that never place a range twice ([`COUNTS`],
/// [`SHARED_COUNTS`]): with the switch on both kinds are in use at once
/// ([`Writer`]), each within its own bound.
static REUSE_COUNTS: [Counts; 2] = [const { Counts { live: AtomicU64::new(0), kept: AtomicU64::new(0) } }; 2];
static CARD_REUSE: Mutex<Reuse<Mapped>> = Mutex::new(Reuse::new(&REUSE_COUNTS[0], &RETURNS[0], &STATS[0]));
static SHARED_REUSE: Mutex<Reuse<Mapped>> = Mutex::new(Reuse::new(&REUSE_COUNTS[1], &RETURNS[1], &STATS[1]));

/// Whether opt-in `value` of `BOGDY_COPY_SLAB_REUSE` turns reuse on, on a
/// card that `is_amd` (never on another vendor's).
fn reuse_for(value: Option<&str>, is_amd: bool) -> bool {
    is_amd && !crate::perf_flags::opt_out(value)
}

/// `BOGDY_COPY_SLAB_REUSE` (on by default on AMD since V2.6; `0`/`off` gives
/// the V2.5 heaps): copies the card never writes in heaps whose freed
/// ranges are placed again ([`Reuse`], [`Writer`]). AMD cards only; nothing
/// changes on any other card, whatever the value. Not kept while the host
/// does not exist yet (the card is not known).
fn reuse_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    if let Some(on) = ON.get() {
        return *on;
    }
    let Some(host) = crate::host::host() else { return false };
    *ON.get_or_init(|| {
        let value = bogdy_core::switches::var("BOGDY_COPY_SLAB_REUSE");
        let on = reuse_for(value.as_deref(), host.is_amd());
        if on || value.is_some() {
            tracing::info!(
                on,
                amd = host.is_amd(),
                asked = value.is_some(),
                "host copies: heaps of 4 MiB whose freed ranges are placed again, cleared, only for copies the CPU writes \
                 and the card only reads; copies the card may write (memory the GPU owns: scratch, unordered access, \
                 indirect arguments and counts; and those in the PC's memory) keep heaps that never place a range twice, \
                 as V2.5; how many went where is in the memory line (BOGDY_COPY_SLAB_REUSE; AMD only, on by default, \
                 0 = V2.5)"
            );
        }
        on
    })
}

/// [`reuse_on`] for the copies in the card's memory: their heaps must be
/// ones the CPU maps (GPU upload heaps), else they keep the heaps that never
/// place a range twice (said once).
fn card_reuse_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    if let Some(on) = ON.get() {
        return *on;
    }
    if !reuse_on() {
        return false;
    }
    let Some(host) = crate::host::host() else { return false };
    *ON.get_or_init(|| {
        let mapped = host.card_mapped_supported();
        if !mapped {
            tracing::info!("host copies: no GPU upload heaps: the card's copies keep heaps that never place a range twice");
        }
        mapped
    })
}

/// [`reuse_on`] for the copies in the PC's memory (always mapped).
fn shared_reuse_on() -> bool {
    reuse_on()
}

/// The completely free heaps kept: fewer on a small-VRAM card.
fn spare() -> u64 {
    if crate::cardmem::tight_budget() { TIGHT_REUSE_SPARE } else { REUSE_SPARE }
}

/// A range of `size` bytes from `reuse` (the card's, or the PC's for
/// `shared`), the heaps let go meanwhile released outside its lock.
fn place_reused(reuse: &Mutex<Reuse<Mapped>>, size: u64, allow_grow: bool, slack: u64, shared: bool) -> Option<(ID3D12Heap, u64, Placed)> {
    let (got, gone) = {
        let mut r = reuse.lock().unwrap_or_else(|e| e.into_inner());
        let gone = r.settle(crate::host::title_finished(), spare());
        (r.place(size, allow_grow, slack, || make_mapped(shared), zero_mapped), gone)
    };
    let_go(gone, shared);
    got.map(|(m, at, placed)| (m.heap, at, placed))
}

/// Lets go of heaps [`Reuse::settle`] took out, noted for a removal's report
/// (`crate::host::note_freed`, diagnostics only).
fn let_go(gone: Vec<Mapped>, shared: bool) {
    if gone.is_empty() {
        return;
    }
    let n = gone.len() as u64;
    drop(gone);
    let kind = if shared { "shared buffer copies, reused ranges" } else { "GPU buffer copies, reused ranges" };
    crate::host::note_freed("copy heaps released", kind, n, n * REUSE_HEAP);
}

/// Clears `[at, at + len)` of `heap` through its mapping. The range is free:
/// the buffer that lay there is destroyed and every submission that could
/// name it has finished, and [`REUSE_GRACE`] more; a later submission sees
/// the zeros (`ExecuteCommandLists` orders what the CPU wrote before it).
fn zero_mapped(heap: &Mapped, at: u64, len: u64) {
    debug_assert!(at + len <= REUSE_HEAP);
    // SAFETY: a range inside the heap's mapping (REUSE_HEAP bytes), ours
    // alone under the allocator's lock.
    unsafe { std::ptr::write_bytes(heap.bytes.0.add(at as usize), 0, len as usize) };
    // The write-combined stores done before the buffer is handed out.
    std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst);
}

/// A heap of [`REUSE_HEAP`] for reused ranges: a GPU upload heap (the card's
/// memory, mapped) or, for `shared`, the PC's memory as [`properties`]; with
/// a buffer over it mapped for writing.
fn make_mapped(shared: bool) -> Option<Mapped> {
    use windows::Win32::Graphics::Direct3D12::{
        D3D12_HEAP_TYPE_GPU_UPLOAD, D3D12_RANGE, D3D12_RESOURCE_DESC, D3D12_RESOURCE_DIMENSION_BUFFER,
        D3D12_RESOURCE_STATE_COMMON, D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
    };
    use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
    let host = crate::host::host()?;
    let desc = D3D12_HEAP_DESC {
        SizeInBytes: REUSE_HEAP,
        Properties: if shared {
            properties(true)
        } else {
            D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_GPU_UPLOAD, ..Default::default() }
        },
        Alignment: 0,
        Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
    };
    let mut heap: Option<ID3D12Heap> = None;
    // SAFETY: plain creation.
    let made = crate::heaps::timed_make("reused ranges of buffer copies", REUSE_HEAP, || unsafe { host.device.CreateHeap(&desc, &mut heap) });
    let said = |what: &str, error: Option<windows::core::Error>| {
        static SAID: [std::sync::Once; 2] = [const { std::sync::Once::new() }; 2];
        SAID[usize::from(shared)].call_once(|| {
            tracing::warn!(?error, shared, "host copies: {what} for reused ranges: each copy is made on its own (said once)")
        });
    };
    let Some(heap) = made.as_ref().ok().and(heap) else {
        said("no heap", made.err());
        return None;
    };
    let span_desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: REUSE_HEAP,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        ..Default::default()
    };
    let mut span: Option<ID3D12Resource> = None;
    let mut data = std::ptr::null_mut();
    // SAFETY: a buffer over the whole of a heap of ours, only mapped (an
    // empty read range: the CPU only writes through it), never used on the
    // card.
    let mapped = unsafe {
        host.device.CreatePlacedResource(&heap, 0, &span_desc, D3D12_RESOURCE_STATE_COMMON, None, &mut span).and_then(|()| {
            let s = span.as_ref().ok_or_else(windows::core::Error::empty)?;
            s.Map(0, Some(&D3D12_RANGE { Begin: 0, End: 0 }), Some(&mut data))
        })
    };
    let (Ok(()), Some(span)) = (&mapped, span) else {
        said("no mapping of a heap", mapped.err());
        return None;
    };
    if data.is_null() {
        said("a null mapping of a heap", None);
        return None;
    }
    crate::hostmem::heap(crate::hostmem::Pool::Copies, &heap);
    crate::host::name(&heap, || {
        if shared { "shared buffer copies, reused ranges".to_owned() } else { "GPU buffer copies, reused ranges".to_owned() }
    });
    let counts = &REUSE_COUNTS[usize::from(shared)];
    tracing::debug!(
        shared,
        live_mb = counts.live.load(Relaxed) >> 20,
        kept_mb = (counts.kept.load(Relaxed) + REUSE_HEAP) >> 20,
        "host copies: a heap made for buffer copies whose freed ranges are placed again"
    );
    Some(Mapped { heap, _span: span, bytes: Bytes(data.cast()) })
}

/// Once a second, before a submission (`crate::host`'s sweep): frees the
/// ranges given back whose submissions have finished and lets go of the
/// completely free heaps past the spare, also while no copy is placed. Skips
/// an allocator busy placing (it does the same then).
pub(crate) fn trim() {
    if !reuse_on() {
        return;
    }
    let finished = crate::host::title_finished();
    for (reuse, shared) in [(&CARD_REUSE, false), (&SHARED_REUSE, true)] {
        let gone = match reuse.try_lock() {
            Ok(mut r) => r.settle(finished, spare()),
            Err(_) => continue,
        };
        let_go(gone, shared);
    }
}

/// For the memory line (`crate::hostmem`): what the heaps that reuse
/// ranges hold, empty while the switch is off.
pub(crate) fn line() -> String {
    if !reuse_on() {
        return String::new();
    }
    let mb = |b: u64| b >> 20;
    let one = |stats: &Stats, counts: &Counts| {
        let get = |a: &AtomicU64| a.load(Relaxed);
        format!(
            "{} heaps ({} MB), copies in them {} MB, free {} MB, given back and waiting for the card {} MB, placed fresh {}, \
             placed again {} ({} MB cleared), heaps made {} and let go {}, left to commit {}",
            get(&stats.heaps),
            mb(get(&counts.kept)),
            mb(get(&counts.live)),
            mb(get(&stats.free)),
            mb(get(&stats.waiting)),
            get(&stats.fresh),
            get(&stats.reused),
            mb(get(&stats.reused_bytes)),
            get(&stats.made),
            get(&stats.let_go),
            get(&stats.refused),
        )
    };
    let get = |a: &AtomicU64| a.load(Relaxed);
    let apart = |i: usize, counts: &Counts| {
        format!(
            "placed {}, copies {} MB in heaps of {} MB",
            get(&ROUTED[i]),
            mb(get(&counts.live)),
            mb(get(&counts.kept))
        )
    };
    format!(
        "; host copies reusing freed ranges: in the card's memory {}{}; in the PC's memory {}; copies placed since the \
         start, the CPU writes them and the card reads them, in reused ranges: card {}, PC {}; the card may write them \
         (memory the GPU owns, the PC's copies), in heaps that never place a range twice as V2.5: card {}; PC {}; \
         copies in reused ranges shaders wrote anyway {}",
        one(&STATS[0], &REUSE_COUNTS[0]),
        if card_reuse_on() { "" } else { " (off: no GPU upload heaps)" },
        one(&STATS[1], &REUSE_COUNTS[1]),
        get(&ROUTED[2]),
        get(&ROUTED[3]),
        apart(0, &COUNTS),
        apart(1, &SHARED_COUNTS),
        get(&CARD_WROTE_REUSED),
    )
}

/// A range given back when the host destroys the buffer placed in it:
/// private data of the buffer, a minimal COM object (its first field the
/// table of `IUnknown`'s three methods).
#[repr(C)]
struct Piece {
    methods: &'static Methods,
    refs: AtomicU32,
    returns: &'static Returns,
    heap: u64,
    at: u64,
    len: u64,
}

#[repr(C)]
struct Methods {
    query: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
}

static METHODS: Methods = Methods { query: Piece::query, add_ref: Piece::add_ref, release: Piece::release };

/// The key of a [`Piece`] in a buffer's private data.
const PIECE_KEY: GUID = GUID::from_u128(0x5b0d_93e2_7c4a_4f18_b6d1_0e8a_2f73_c945);

impl Piece {
    unsafe extern "system" fn query(this: *mut c_void, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
        if out.is_null() {
            return windows::Win32::Foundation::E_POINTER;
        }
        // SAFETY: the caller's pointers; `this` is a live `Piece`.
        unsafe {
            if !iid.is_null() && *iid == IUnknown::IID {
                Piece::add_ref(this);
                *out = this;
                return windows::Win32::Foundation::S_OK;
            }
            *out = std::ptr::null_mut();
        }
        windows::Win32::Foundation::E_NOINTERFACE
    }

    unsafe extern "system" fn add_ref(this: *mut c_void) -> u32 {
        // SAFETY: a live `Piece`.
        unsafe { &*this.cast::<Piece>() }.refs.fetch_add(1, Relaxed) + 1
    }

    unsafe extern "system" fn release(this: *mut c_void) -> u32 {
        // SAFETY: a live `Piece`.
        let left = unsafe { &*this.cast::<Piece>() }.refs.fetch_sub(1, std::sync::atomic::Ordering::AcqRel) - 1;
        if left == 0 {
            // SAFETY: the last reference: made by `Box::into_raw` in `arm`.
            let piece = unsafe { Box::from_raw(this.cast::<Piece>()) };
            piece.returns.give(piece.heap, piece.at, piece.len);
        }
        left
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counts() -> &'static Counts {
        Box::leak(Box::default())
    }

    #[test]
    fn disabled_copy_slabs_fall_back_without_allocating_or_consuming_a_range() {
        let c = counts();
        let slabs = Mutex::new(Slabs { counts: c, now: None });
        assert!(place_owned(&slabs, ALIGN, false, || unreachable!()).is_none());
        assert!(place_owned(&slabs, ALIGN, true, || None).is_none());
        let a = place_owned(&slabs, ALIGN, true, || Some(1u32)).unwrap();
        assert!(place_owned(&slabs, ALIGN, false, || unreachable!()).is_none());
        let b = place_owned(&slabs, ALIGN, true, || unreachable!()).unwrap();
        assert_eq!((a.0, a.1, b.0, b.1), (1, 0, 1, ALIGN));
        assert_eq!((c.live.load(Relaxed), c.kept.load(Relaxed)), (2 * ALIGN, HEAP));
    }

    #[test]
    fn shared_placements_match_the_committed_buffer_mapping_and_have_their_own_budget() {
        use windows::Win32::Graphics::Direct3D12::*;
        let shared = properties(true);
        assert_eq!(shared.Type, D3D12_HEAP_TYPE_CUSTOM);
        assert_eq!(shared.CPUPageProperty, D3D12_CPU_PAGE_PROPERTY_WRITE_BACK);
        assert_eq!(shared.MemoryPoolPreference, D3D12_MEMORY_POOL_L0);
        assert_eq!(properties(false).Type, D3D12_HEAP_TYPE_DEFAULT);
        assert!(!std::ptr::eq(&COUNTS, &SHARED_COUNTS));
        assert!(shadow_buffer(0, true, Writer::Card).is_none());
        assert!(shadow_buffer(LARGEST + 1, false, Writer::Cpu).is_none());
    }

    #[test]
    fn copies_are_placed_one_after_another_on_64_kib() {
        assert_eq!(fit(0, 1), Some((0, ALIGN)));
        assert_eq!(fit(ALIGN, 3 * ALIGN), Some((ALIGN, 4 * ALIGN)));
        assert_eq!(fit(ALIGN + 1, ALIGN), Some((2 * ALIGN, 3 * ALIGN)));
    }

    #[test]
    fn a_copy_that_does_not_fit_asks_for_a_new_heap() {
        assert_eq!(fit(HEAP - ALIGN, ALIGN), Some((HEAP - ALIGN, HEAP)));
        assert_eq!(fit(HEAP - ALIGN, ALIGN + 1), None);
        assert_eq!(fit(HEAP, 1), None);
        assert_eq!(fit(u64::MAX - 1, ALIGN), None);
    }

    #[test]
    fn the_largest_copy_fits_a_fresh_heap_many_times() {
        const { assert!(LARGEST <= HEAP / 16) };
        assert_eq!(fit(0, LARGEST), Some((0, LARGEST)));
    }

    #[test]
    fn copies_and_heaps_are_counted_until_let_go() {
        let c = counts();
        let mut slabs = Slabs::<u32> {
            counts: c,
            now: None,
        };
        let a = slabs.place(1, || Some(1)).unwrap();
        let b = slabs.place(ALIGN + 1, || unreachable!()).unwrap();
        assert_eq!((a.0, a.1, b.0, b.1), (1, 0, 1, ALIGN));
        assert_eq!(
            (c.live.load(Relaxed), c.kept.load(Relaxed)),
            (3 * ALIGN, HEAP)
        );
        assert!(slabs.place(LARGEST + 1, || unreachable!()).is_none());
        drop((a, b));
        assert_eq!(c.live.load(Relaxed), 0);
        // The heap placed in now is still kept.
        assert_eq!(c.kept.load(Relaxed), HEAP);
        slabs.now = None;
        assert_eq!(c.kept.load(Relaxed), 0);
    }

    /// Places 200,000 copies of 64 KiB, the `n`th let go `life(n)` copies
    /// later (never for `None`), and checks after each that the heaps kept
    /// stay within twice the most copies alive so far, the slack and the
    /// heap being filled. Returns the copies placed, those left to commit,
    /// and the bytes of copies alive and of heaps kept at the end.
    fn churn(life: impl Fn(u32) -> Option<u32>) -> (u32, u32, u64, u64) {
        let c = counts();
        let mut slabs = Slabs::<u32> {
            counts: c,
            now: None,
        };
        let mut alive: std::collections::BTreeMap<u32, Vec<Placed>> = Default::default();
        let mut forever = Vec::new();
        let (mut placed, mut committed, mut most) = (0, 0, 0);
        for n in 0..200_000u32 {
            alive.remove(&n);
            match slabs.place(ALIGN, || Some(n)) {
                Some((_, _, p)) => {
                    placed += 1;
                    match life(n) {
                        Some(l) => alive.entry(n + l.max(1)).or_default().push(p),
                        None => forever.push(p),
                    }
                }
                None => committed += 1,
            }
            let (live, kept) = (c.live.load(Relaxed), c.kept.load(Relaxed));
            most = most.max(live);
            assert!(
                kept <= 2 * most + SLACK + HEAP,
                "kept {kept} most alive {most} at {n}"
            );
        }
        (
            placed,
            committed,
            c.live.load(Relaxed),
            c.kept.load(Relaxed),
        )
    }

    /// Copies let go after a few hundred others, as a frame's are: all are
    /// placed.
    #[test]
    fn short_lived_copies_are_all_placed() {
        let (placed, committed, _, kept) = churn(|n| Some(200 + n % 300));
        assert_eq!((placed, committed), (200_000, 0));
        // The copies of about two heaps alive at the end.
        assert!(kept <= 3 * HEAP, "kept {kept}");
    }

    /// Lifetimes from one copy to about 100,000, spread: the heaps kept stay
    /// within the bound, and every copy is placed or committed.
    #[test]
    fn staggered_lifetimes_stay_within_the_bound() {
        let (placed, committed, _, _) = churn(|n| Some(n.wrapping_mul(2_654_435_761) % 100_000));
        assert_eq!(placed + committed, 200_000);
    }

    /// One copy in seven kept for good pins every heap: past the bound the
    /// rest are committed on their own, and the heaps kept stay within it.
    #[test]
    fn copies_kept_for_good_fall_back_to_their_own_buffers() {
        let (placed, committed, _, _) = churn(|n| (n % 7 != 0).then_some(300));
        assert!(
            placed > 0 && committed > 0,
            "placed {placed} committed {committed}"
        );
    }

    #[test]
    fn over_target_reuses_current_slab_without_growing_a_new_one() {
        let c = counts();
        let mut slabs = Slabs::<u32> { counts: c, now: None };
        let a = slabs.place_with(LARGEST, true, TIGHT_SLACK, || Some(1)).unwrap();
        // Existing slab still has space even when growth is disallowed.
        let b = slabs.place_with(LARGEST, false, TIGHT_SLACK, || unreachable!()).unwrap();
        assert_eq!((a.0, b.0), (1, 1));
        // Fill the rest of the first slab, then verify no new slab is created.
        let mut rest = Vec::new();
        for _ in 0..((HEAP / LARGEST) - 2) {
            rest.push(slabs.place_with(LARGEST, false, TIGHT_SLACK, || unreachable!()).unwrap());
        }
        assert!(slabs.place_with(LARGEST, false, TIGHT_SLACK, || unreachable!()).is_none());
        assert_eq!(c.kept.load(Relaxed), HEAP);
        drop((a, b, rest));
        assert_eq!(c.kept.load(Relaxed), 0);
    }

    // ---- reused ranges (`BOGDY_COPY_SLAB_REUSE`)

    thread_local! {
        /// The submissions started, as the test's own clock.
        static STARTED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    }

    fn started() -> u64 {
        STARTED.with(std::cell::Cell::get)
    }

    fn reuse() -> Reuse<u32> {
        let returns = Box::leak(Box::new(Returns { list: Mutex::new(Vec::new()), now: started }));
        Reuse::new(counts(), returns, Box::leak(Box::default()))
    }

    /// The ranges `zero` was asked to clear.
    type Cleared = std::rc::Rc<std::cell::RefCell<Vec<(u32, u64, u64)>>>;

    fn place(r: &mut Reuse<u32>, size: u64, make: impl FnOnce() -> Option<u32>, cleared: &Cleared) -> Option<(u32, u64, Placed)> {
        let cleared = cleared.clone();
        r.place(size, true, SLACK, make, move |&h, at, len| cleared.borrow_mut().push((h, at, len)))
    }

    #[test]
    fn should_be_on_by_default_only_on_an_amd_card_and_off_when_turned_off() {
        // V2.6 default on AMD: unset (or any value but an off word) is on.
        assert!(reuse_for(None, true));
        for v in ["1", "on", "true", "yes", "", "2"] {
            assert!(reuse_for(Some(v), true), "{v:?}");
        }
        // 0/off/false/no: the V2.5 heaps that never place a range twice.
        for v in ["0", "off", " OFF ", "false", "no"] {
            assert!(!reuse_for(Some(v), true), "{v:?}");
        }
        // Never on another vendor's card, whatever the value (unset included).
        assert!(!reuse_for(None, false));
        for v in ["1", "on", "true", "yes", "", "0", "off"] {
            assert!(!reuse_for(Some(v), false), "{v:?}");
        }
    }

    /// A copy the card may write (memory the GPU owns: a build's scratch,
    /// unordered-access destinations, indirect arguments and counts; a PC
    /// copy shaders may write) never goes to a reused range, reuse on or off;
    /// only one the CPU writes and the card reads does, and only with it on.
    #[test]
    fn should_place_only_copies_the_card_never_writes_in_reused_ranges() {
        assert!(!reuses(true, Writer::Card));
        assert!(!reuses(false, Writer::Card));
        assert!(reuses(true, Writer::Cpu));
        assert!(!reuses(false, Writer::Cpu));
    }

    /// With reuse on, both kinds of heaps are in use at once: the reused
    /// ranges' copies and heaps are counted apart from those of the heaps
    /// that never place a range twice, so neither kind's heaps spend the
    /// other's bound and the memory line says each one's bytes.
    #[test]
    fn should_count_reused_ranges_apart_from_the_heaps_that_never_place_a_range_twice() {
        assert!(!std::ptr::eq(&REUSE_COUNTS[0], &COUNTS));
        assert!(!std::ptr::eq(&REUSE_COUNTS[1], &SHARED_COUNTS));
        assert!(!std::ptr::eq(&REUSE_COUNTS[0], &REUSE_COUNTS[1]));
        let reuse_counts = counts();
        let slab_counts = counts();
        let returns = Box::leak(Box::new(Returns { list: Mutex::new(Vec::new()), now: started }));
        let mut r = Reuse::<u32>::new(reuse_counts, returns, Box::leak(Box::default()));
        let mut slabs = Slabs::<u32> { counts: slab_counts, now: None };
        let cleared = Cleared::default();
        let a = place(&mut r, ALIGN, || Some(1), &cleared).unwrap();
        let b = slabs.place(ALIGN, || Some(2)).unwrap();
        assert_eq!((reuse_counts.live.load(Relaxed), reuse_counts.kept.load(Relaxed)), (ALIGN, REUSE_HEAP));
        assert_eq!((slab_counts.live.load(Relaxed), slab_counts.kept.load(Relaxed)), (ALIGN, HEAP));
        // Only a copy in a reused range is one shaders were not to write.
        assert!(a.2.reused && !b.2.reused);
    }

    #[test]
    fn should_hold_four_of_the_largest_copy_in_a_heap() {
        const { assert!(REUSE_HEAP == 4 * LARGEST && REUSE_HEAP.is_multiple_of(ALIGN)) };
        const { assert!(REUSE_SPARE >= TIGHT_REUSE_SPARE && TIGHT_REUSE_SPARE >= REUSE_HEAP) };
    }

    #[test]
    fn should_not_clear_ranges_never_placed_and_should_count_the_heap() {
        let mut r = reuse();
        let cleared = Cleared::default();
        let a = place(&mut r, 1, || Some(7), &cleared).unwrap();
        let b = place(&mut r, ALIGN + 1, || unreachable!(), &cleared).unwrap();
        assert_eq!((a.0, a.1, b.0, b.1), (7, 0, 7, ALIGN));
        assert!(cleared.borrow().is_empty());
        assert_eq!((r.counts.live.load(Relaxed), r.counts.kept.load(Relaxed)), (3 * ALIGN, REUSE_HEAP));
        assert_eq!(r.stats.fresh.load(Relaxed), 2);
        assert_eq!(r.stats.free.load(Relaxed), REUSE_HEAP - 3 * ALIGN);
        assert!(place(&mut r, LARGEST + 1, || unreachable!(), &cleared).is_none());
        assert!(place(&mut r, 0, || unreachable!(), &cleared).is_none());
    }

    #[test]
    fn should_place_a_range_again_only_after_its_submissions_finished_and_cleared() {
        let mut r = reuse();
        let cleared = Cleared::default();
        STARTED.with(|s| s.set(5));
        let a = place(&mut r, ALIGN, || Some(1), &cleared).unwrap();
        let _b = place(&mut r, ALIGN, || unreachable!(), &cleared).unwrap();
        // Never handed to a buffer: given back as the place goes, at submission 5.
        drop(a);
        assert_eq!(r.counts.live.load(Relaxed), ALIGN);
        assert!(r.settle(4, REUSE_SPARE).is_empty());
        assert_eq!(r.stats.waiting.load(Relaxed), ALIGN);
        // Submission 5 may still run: the range is not placed again.
        let c = place(&mut r, ALIGN, || unreachable!(), &cleared).unwrap();
        assert_eq!(c.1, 2 * ALIGN);
        assert!(cleared.borrow().is_empty());
        // Nor while one of the next REUSE_GRACE submissions may run.
        assert!(r.settle(5 + REUSE_GRACE - 1, REUSE_SPARE).is_empty());
        assert_eq!(r.stats.waiting.load(Relaxed), ALIGN);
        assert!(r.settle(5 + REUSE_GRACE, REUSE_SPARE).is_empty());
        assert_eq!(r.stats.waiting.load(Relaxed), 0);
        let d = place(&mut r, ALIGN, || unreachable!(), &cleared).unwrap();
        assert_eq!((d.0, d.1), (1, 0));
        assert_eq!(*cleared.borrow(), [(1, 0, ALIGN)]);
        assert_eq!((r.stats.reused.load(Relaxed), r.stats.reused_bytes.load(Relaxed)), (1, ALIGN));
    }

    /// The window the stamp left open: a list closed before the copy's
    /// buffer went, sent in the next submission, names the range by its
    /// address without holding the buffer. Every submission started when the
    /// range came back has finished, the one with that list has not: the
    /// range must be neither cleared nor placed again under it.
    #[test]
    fn should_not_clear_or_place_a_range_again_while_a_list_closed_before_it_went_may_run() {
        let mut r = reuse();
        let cleared = Cleared::default();
        STARTED.with(|s| s.set(5));
        let a = place(&mut r, ALIGN, || Some(1), &cleared).unwrap();
        let _b = place(&mut r, ALIGN, || unreachable!(), &cleared).unwrap();
        // The buffer goes with submission 5 started; the list goes in 6.
        drop(a);
        STARTED.with(|s| s.set(6));
        assert!(r.settle(5, REUSE_SPARE).is_empty());
        let c = place(&mut r, ALIGN, || unreachable!(), &cleared).unwrap();
        assert_ne!((c.0, c.1), (1, 0), "placed again while submission 6 may read it");
        assert!(cleared.borrow().is_empty(), "cleared while submission 6 may read it");
        assert_eq!(r.stats.waiting.load(Relaxed), ALIGN);
        assert_eq!(r.stats.reused.load(Relaxed), 0);
        // Free once the submissions it may go in have finished.
        STARTED.with(|s| s.set(5 + REUSE_GRACE));
        assert!(r.settle(5 + REUSE_GRACE, REUSE_SPARE).is_empty());
        let d = place(&mut r, ALIGN, || unreachable!(), &cleared).unwrap();
        assert_eq!((d.0, d.1), (1, 0));
        assert_eq!(*cleared.borrow(), [(1, 0, ALIGN)]);
    }

    #[test]
    fn should_merge_freed_ranges_so_the_largest_copy_fits_again() {
        let mut r = reuse();
        let cleared = Cleared::default();
        let mut all: Vec<_> = (0..REUSE_HEAP / ALIGN).map(|_| place(&mut r, ALIGN, || Some(3), &cleared).unwrap()).collect();
        assert_eq!(r.heaps[&0].holes, []);
        // Sixteen neighbours, given back out of order, are one range of 1 MiB.
        let freed: Vec<_> = all.drain(20..36).rev().collect();
        drop(freed);
        assert!(r.settle(REUSE_GRACE, REUSE_SPARE).is_empty());
        assert_eq!(r.heaps[&0].holes, [Hole { at: 20 * ALIGN, len: LARGEST, dirty: true }]);
        let big = place(&mut r, LARGEST, || unreachable!(), &cleared).unwrap();
        assert_eq!((big.0, big.1), (3, 20 * ALIGN));
        assert_eq!(*cleared.borrow(), [(3, 20 * ALIGN, LARGEST)]);
        assert_eq!(r.counts.kept.load(Relaxed), REUSE_HEAP);
    }

    #[test]
    fn should_let_go_of_completely_free_heaps_past_the_spare() {
        let mut r = reuse();
        let cleared = Cleared::default();
        let mut id = 0;
        let all: Vec<_> = (0..3 * REUSE_HEAP / LARGEST)
            .map(|_| {
                place(&mut r, LARGEST, || {
                    id += 1;
                    Some(id)
                }, &cleared)
                .unwrap()
            })
            .collect();
        assert_eq!(r.counts.kept.load(Relaxed), 3 * REUSE_HEAP);
        // Nothing let go while a copy is out of each heap.
        assert!(r.settle(0, 0).is_empty());
        drop(all);
        // One heap kept as the spare (the first, where copies are placed first).
        assert_eq!(r.settle(REUSE_GRACE, REUSE_HEAP), [2, 3]);
        assert_eq!(r.counts.kept.load(Relaxed), REUSE_HEAP);
        assert_eq!((r.stats.heaps.load(Relaxed), r.stats.let_go.load(Relaxed)), (1, 2));
        assert_eq!(r.stats.free.load(Relaxed), REUSE_HEAP);
        // The spare is placed in again, cleared.
        let again = place(&mut r, ALIGN, || unreachable!(), &cleared).unwrap();
        assert_eq!((again.0, again.1), (1, 0));
        assert_eq!(cleared.borrow().len(), 1);
    }

    #[test]
    fn should_commit_on_its_own_past_the_bound_or_when_no_heap_is_made() {
        let mut r = reuse();
        let cleared = Cleared::default();
        assert!(place(&mut r, ALIGN, || None, &cleared).is_none());
        let a = place(&mut r, LARGEST, || Some(1), &cleared).unwrap();
        let cleared2 = cleared.clone();
        assert!(r.place(LARGEST, false, SLACK, || unreachable!(), move |&h, at, len| cleared2.borrow_mut().push((h, at, len))).is_some());
        let mut rest = Vec::new();
        for _ in 0..2 {
            rest.push(r.place(LARGEST, false, SLACK, || unreachable!(), |_, _, _| unreachable!()).unwrap());
        }
        // The heap is full and growth is not allowed.
        assert!(r.place(LARGEST, false, SLACK, || unreachable!(), |_, _, _| unreachable!()).is_none());
        assert_eq!(r.stats.refused.load(Relaxed), 2);
        drop((a, rest));
    }

    /// The bytes of copies alive, of heaps kept, and the most copies alive,
    /// over `n` copies of 64 KiB to 1 MiB, the `i`th let go `life(i)` copies
    /// later; given-back ranges are free after `lag` and [`REUSE_GRACE`]
    /// more placements (one submission each). Checks
    /// after each that no two copies alive share a byte and that the heaps
    /// kept stay within twice the most copies alive, the slack, a heap and
    /// the spare.
    fn churn_reused(n: u32, lag: u64, life: impl Fn(u32) -> u32) -> (u64, u64, u64) {
        let mut r = reuse();
        let mut alive: BTreeMap<u32, Vec<(u32, u64, Placed)>> = BTreeMap::new();
        let mut taken: std::collections::BTreeSet<(u32, u64, u64)> = Default::default();
        let mut most = 0;
        let mut made = 0;
        for i in 0..n {
            STARTED.with(|s| s.set(u64::from(i)));
            for (h, at, p) in alive.remove(&i).unwrap_or_default() {
                taken.remove(&(h, at, p.bytes));
                drop(p);
            }
            drop(r.settle(u64::from(i).saturating_sub(lag), REUSE_SPARE));
            let size = ALIGN << (i.wrapping_mul(2_654_435_761) % 5);
            let got = r.place(size, true, SLACK, || {
                made += 1;
                Some(made)
            }, |_, _, _| {});
            if let Some((h, at, p)) = got {
                let end = at + p.bytes;
                assert!(end <= REUSE_HEAP);
                // No copy alive in the same heap overlaps it.
                let overlaps = taken.range((h, 0, 0)..(h + 1, 0, 0)).any(|&(_, a, b)| at < a + b && a < end);
                assert!(!overlaps, "copy {i} at {at} of heap {h} overlaps another");
                taken.insert((h, at, p.bytes));
                alive.entry(i + life(i).max(1)).or_default().push((h, at, p));
            }
            let (live, kept) = (r.counts.live.load(Relaxed), r.counts.kept.load(Relaxed));
            most = most.max(live);
            assert!(kept <= 2 * most + SLACK + REUSE_HEAP + REUSE_SPARE, "kept {kept} most alive {most} at {i}");
        }
        (r.counts.live.load(Relaxed), r.counts.kept.load(Relaxed), most)
    }

    /// Copies of a frame, let go a few hundred copies later: the heaps kept
    /// stay close to the copies alive, as the freed ranges are placed again
    /// (the heaps that never place a range twice keep up to twice as much).
    #[test]
    fn should_keep_little_more_than_the_copies_alive_when_ranges_are_placed_again() {
        let (_, kept, most) = churn_reused(60_000, 3, |i| 200 + i % 300);
        assert!(kept <= most + most / 2 + REUSE_SPARE, "kept {kept} most alive {most}");
    }

    #[test]
    fn should_stay_within_the_bound_with_spread_lifetimes() {
        let (_, kept, most) = churn_reused(40_000, 10, |i| i.wrapping_mul(40_503) % 20_000);
        assert!(kept <= 2 * most + SLACK + REUSE_HEAP + REUSE_SPARE, "kept {kept} most alive {most}");
    }

    #[test]
    fn should_give_the_range_back_when_the_host_releases_the_last_reference() {
        let returns: &'static Returns = Box::leak(Box::new(Returns { list: Mutex::new(Vec::new()), now: started }));
        STARTED.with(|s| s.set(9));
        let piece = Box::into_raw(Box::new(Piece { methods: &METHODS, refs: AtomicU32::new(1), returns, heap: 4, at: ALIGN, len: 2 * ALIGN }));
        // SAFETY: a COM object of ours, made with one reference.
        let unknown = unsafe { IUnknown::from_raw(piece.cast()) };
        let other = unknown.clone();
        let asked = unknown.cast::<IUnknown>().unwrap();
        drop((unknown, asked));
        assert!(returns.take().is_empty());
        drop(other);
        assert_eq!(returns.take(), [Back { heap: 4, at: ALIGN, len: 2 * ALIGN, stamp: 9 + REUSE_GRACE }]);
    }
}
