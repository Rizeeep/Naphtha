//! Host buffers cut from heaps of ours, for the buffers a frame makes and
//! lets go.
//!
//! A committed buffer is an allocation of the graphics kernel's on
//! Microsoft's runtime (`crate::made`): made and freed every frame by the
//! hundred, they keep the card at paging work. A placed buffer is a piece of
//! a heap that stays: making one maps nothing, and letting it go gives its
//! piece back for the next. vkd3d-proton cuts its buffers so by itself.
//!
//! A piece is whole multiples of 64 KiB, the alignment D3D12 places a
//! buffer on; it is given back when the host destroys the buffer, by a
//! private-data object of the buffer's that the host releases then (as
//! `crate::host`'s `Gone`). The layer lets a buffer go only once the
//! submissions that name it have finished (`crate::host::retire`, a list's
//! reset), so a piece is never taken again while the card may use it.
//!
//! What a piece holds when it is taken again is what the buffer before it
//! held: a committed buffer starts zeroed, a placed one does not. So only
//! buffers whose taker writes every byte it reads later are cut here: upload
//! memory the CPU fills, read-back buffers a copy fills, ray tracing's
//! structures, scratch, decoded inputs, instance arrays and compacted sizes
//! (zeroed by their maker), and a list's indirect arguments. Host copies of
//! title memory, which are read where nothing was written, stay committed
//! (the fed graphics heap's is placed over a heap of its own, new and
//! zeroed: `Host::uav_buffer_in_heap`).
//!
//! A piece may also be taken with no buffer in it ([`Tiles`]): the memory
//! that tiles of a reserved buffer are mapped to, ray tracing's structure
//! memory and positions' pool (`crate::sparse`), whose takers write every
//! byte before it is read too. Those two never move and lie in small card
//! heaps of their own ([`Kind::CardTilesFixed`], [`FIXED_TILE_HEAP`]).
//!
//! **Heaps go back.** A piece is taken from the fullest heap that has room
//! for it, so that pieces gather in few heaps and the others empty. A heap
//! with every piece free is released, but for one spare of each kind kept
//! empty for the next buffers (uploads keep a bounded burst reserve): made and let go every frame, they would
//! otherwise make and release a heap at the boundary. When memory use
//! reaches the target on a tight-budget card, the sweep can release a card
//! spare that has stayed empty for several seconds. A heap's number stays
//! its own while it lives (pieces name it); a released
//! one's number is taken by the next heap made. Releasing is safe once every
//! piece is free: a buffer's piece is given back when the host destroys the
//! buffer, and a [`Tiles`] only once no tile is mapped to it and no
//! submission may use it.
//!
//! **The lock.** `POOLS` protects the table of heaps and their free pieces.
//! The driver call that makes a heap is made outside the pool lock; the heap is
//! installed under the lock afterwards, its number looked for again there
//! ([`take`]). A heap is released after the lock is let go ([`put_back`]).

use std::collections::BTreeMap;
use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
use windows::core::{GUID, HRESULT, IUnknown, Interface};

/// A heap's size, and the largest buffer cut from one (larger ones are
/// committed, as before).
const HEAP: u64 = 128 << 20;
const MOST: u64 = 32 << 20;
/// What a buffer is placed on (`D3D12_DEFAULT_RESOURCE_PLACEMENT_ALIGNMENT`).
const STEP: u64 = 64 << 10;
/// Let buffers made every frame keep reusing the spare under pressure.
const SPARE_IDLE_MS: u64 = 5_000;

/// A heap's size for [`Kind::CardTilesFixed`]. Port of the standalone
/// fixed-heap sizing of upstream PR #5692 (commit `15e0c686`), without the
/// PR's chunk moves. Its chunks are the ray tracing structures' single
/// tiles (`crate::rt` `BLOCK_CHUNK`, 64 KiB) and the positions' pool's
/// 1 MiB (`crate::rt` `POOL_CHUNK`), let go in no order and never moved, so
/// a heap goes back only once its last chunk does. Among the frame's
/// buffers in the card's [`HEAP`]s they kept those from emptying; in heaps
/// of 16 MiB of their own a 6 GB card still kept 13 of them with 125-145 MB
/// free after the world loaded. In 4 MiB heaps: 39 heaps holding 15-38 MB
/// free, about 90 MB back to the texture streamer, fps unchanged (#5692).
const FIXED_TILE_HEAP: u64 = 4 << 20;

/// Where a buffer's memory is and how it is reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum Kind {
    /// The card's memory; shaders may write it.
    Card = 0,
    /// Upload memory, mapped for writing.
    Upload = 1,
    /// Read-back memory.
    ReadBack = 2,
    /// System memory the CPU maps (write-back) and shaders read and write
    /// (`Host::shared_buffer`'s).
    Shared = 3,
    /// The card's memory for [`Tiles`] of chunks that never move: ray
    /// tracing's structures and positions' pool (`crate::sparse`), in heaps
    /// of [`FIXED_TILE_HEAP`] apart from the buffers a frame makes (upstream
    /// #5692). Chosen by [`tiles`] only; callers ask for [`Kind::Card`].
    CardTilesFixed = 4,
    /// The card's memory the CPU can also write (a GPU upload heap, with
    /// resizable BAR): pieces for buffers that must start zeroed
    /// ([`zeroed_buffer`]), cleared through the heap's mapping as they are
    /// taken. Chosen by [`zeroed_buffer`] only.
    Zeroed = 5,
}

/// How many [`Kind`]s there are.
pub(crate) const KINDS: usize = 6;

/// A heap's size on a card with under [`SMALL_CARD`] of its own memory. A
/// heap goes back only when every piece of it is free, and the buffers a
/// frame makes come and go a few megabytes at a time: half the size lets a
/// heap empty sooner, and the spare kept empty is half as large.
/// (upstream PR #5691.)
const SMALL_CARD_HEAP: u64 = 64 << 20;
const SMALL_CARD: u64 = 10 << 30;

/// The heap size for a card of `dedicated` bytes of its own memory (0:
/// unknown).
/// (upstream PR #5691.)
fn heap_size_for(dedicated: u64) -> u64 {
    if dedicated != 0 && dedicated < SMALL_CARD { SMALL_CARD_HEAP } else { HEAP }
}

/// The heaps' size for the run, by the adapter's memory at the first heap.
/// (upstream PR #5691.)
fn heap_size() -> u64 {
    static SIZE: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    if let Some(&size) = SIZE.get() {
        return size;
    }
    // Before the host is made the default, not kept: each heap keeps its own size.
    let Some(host) = crate::host::host() else { return HEAP };
    *SIZE.get_or_init(|| heap_size_for(host.adapter_memory()))
}

// Isolate the buffer part of iguessrob's upstream #4574, following Fr4nzz's
// #5100. Preserve MOST even with a 32 MiB heap so the same buffers stay
// placed in both runs. Smaller heaps could not fit the largest piece.
fn card_heap_override(raw: &str) -> Option<u64> {
    match raw.trim() {
        "32" => Some(32 << 20),
        "64" => Some(64 << 20),
        "128" => Some(128 << 20),
        _ => None,
    }
}

fn selected_heap_size(kind: Kind, automatic: impl FnOnce() -> u64, card: Option<u64>) -> u64 {
    match kind {
        Kind::CardTilesFixed => FIXED_TILE_HEAP,
        Kind::Zeroed => ZEROED_HEAP,
        Kind::Card => card.unwrap_or_else(automatic),
        Kind::Upload | Kind::ReadBack | Kind::Shared => automatic(),
    }
}

fn heap_size_of(kind: Kind) -> u64 {
    static CARD: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    let card = if kind == Kind::Card {
        if let Some(&kept) = CARD.get() {
            kept
        } else {
            let raw = std::env::var("BOGDY_CARD_HEAP_MB").ok();
            // V2.6: a large AMD card asked to be lean takes 64 MiB heaps; not
            // kept while the host (and so the card) is not known yet.
            match crate::perf_flags::card_heap_choice(raw.as_deref(), crate::perf_flags::amd_vram_lean_known(), card_heap_override) {
                Err(()) => None,
                Ok(size) => *CARD.get_or_init(|| {
                    match (size, raw.is_some()) {
                        (Some(bytes), _) => tracing::info!("card buffer heap override: {} MiB", bytes >> 20),
                        (None, true) => tracing::warn!("BOGDY_CARD_HEAP_MB expects 32, 64 or 128, using automatic sizing"),
                        (None, false) => {}
                    }
                    size
                }),
            }
        }
    } else {
        None
    };
    selected_heap_size(kind, heap_size, card)
}

impl Kind {
    /// Where its heaps lie, for `crate::hostmem`.
    fn place(self) -> crate::hostmem::Place {
        if self.on_card() { crate::hostmem::Place::Card } else { crate::hostmem::Place::Pc }
    }

    /// Whether its heaps are in the card's own memory.
    fn on_card(self) -> bool {
        matches!(self, Kind::Card | Kind::CardTilesFixed | Kind::Zeroed)
    }

    /// V2.8 (#269): whether a title list may read a buffer placed in its
    /// heaps ([`title_lists_read`]): the card's and shared system memory.
    /// Upload and read-back pieces are the layer's staging for its own
    /// copies (`Host::upload_buffer`, `Host::read_back_buffer`), read and
    /// written by the layer's own lists of the submission that retires them.
    fn title_lists_read(self) -> bool {
        self.on_card() || self == Kind::Shared
    }
}

struct Heap {
    /// [`Kind::Zeroed`]: a buffer over the whole heap, mapped for writing,
    /// that pieces are cleared through; nothing on the card uses it.
    /// Declared before `heap` so the placed resource drops before its heap.
    span: Option<(ID3D12Resource, *mut u8)>,
    heap: ID3D12Heap,
    /// Its size ([`heap_size_of`] its kind).
    size: u64,
    /// Free pieces: offset to length, none touching another.
    free: BTreeMap<u64, u64>,
    /// Their bytes.
    free_bytes: u64,
    /// When a DEFAULT or upload heap became completely free, cleared on reuse.
    empty_since: Option<u64>,
    /// Its generation, as in its name ([`heap_name`]), for the diagnostics of
    /// a release (`crate::host::note_freed`).
    generation: u64,
}

impl Heap {
    fn empty(&self) -> bool {
        self.free_bytes == self.size
    }
}

#[derive(Default)]
struct Pool {
    /// By number; `None`: released, the number free for the next heap made.
    heaps: Vec<Option<Heap>>,
    growth: Growth,
    /// V2.7 `BOGDY_EMPTY_HEAP_RELEASE_S`: how long an empty heap of the kind
    /// waits before the switch releases it ([`Rehold`]); untouched with the
    /// switch off.
    rehold: Rehold,
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
enum Growth {
    #[default]
    Ready,
    RetryAfter(u64),
    Unsupported,
}

impl Growth {
    fn allowed(self, now: u64) -> bool {
        match self {
            Self::Ready => true,
            Self::RetryAfter(deadline) => now >= deadline,
            Self::Unsupported => false,
        }
    }

    fn failed(self, error: Option<HRESULT>, now: u64) -> Self {
        if self != Self::Unsupported && error == Some(HRESULT(crate::object::E_OUTOFMEMORY)) {
            Self::RetryAfter(now.saturating_add(1_000))
        } else {
            Self::Unsupported
        }
    }
}

// SAFETY: D3D12 heaps are free-threaded. A released heap has every piece free,
// so nothing writes through `span`'s mapping any more.
unsafe impl Send for Heap {}
// SAFETY: D3D12 heaps are free-threaded.
unsafe impl Send for Pool {}

static POOLS: Mutex<[Pool; KINDS]> =
    Mutex::new([const { Pool { heaps: Vec::new(), growth: Growth::Ready, rehold: Rehold::NEW } }; KINDS]);

/// Buffers placed, buffers given back, pieces lost (a buffer that took no
/// private data), heaps released.
static COUNT: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

fn pools() -> std::sync::MutexGuard<'static, [Pool; KINDS]> {
    POOLS.lock().unwrap_or_else(|e| e.into_inner())
}

// V2.6 TEST2, figures for the closing line only (`crate::exitreport`); nothing
// below changes what is made or when.

/// Heaps made by [`grow`], by kind: `[0]` loose (a buffer found no room and
/// asked for a heap) and `[1]` ahead (made with no buffer in them: the
/// premade ones and the upload growth ahead of need).
static MADE_BY: [[AtomicU64; 2]; KINDS] = [const { [const { AtomicU64::new(0) }; 2] }; KINDS];
/// Microseconds the loose heaps took to make.
static LOOSE_US: AtomicU64 = AtomicU64::new(0);
/// Heaps `BOGDY_PREMAKE_HEAPS` made: card, upload.
static PREMADE: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
/// The loose heaps and their time when the world was first seen drawing.
static WORLD_AT: std::sync::OnceLock<([u64; KINDS], u64)> = std::sync::OnceLock::new();
/// Bytes the 64 KiB rounding added to the placed buffers alive, by kind, and
/// the most they were at once.
static PAD_LIVE: [AtomicU64; KINDS] = [const { AtomicU64::new(0) }; KINDS];
static PAD_PEAK: [AtomicU64; KINDS] = [const { AtomicU64::new(0) }; KINDS];
/// Draws a frame from which the world counts as entered: the loose heaps made
/// before it are the loading's, those after it the play's.
const WORLD_DRAWS: f64 = 3000.0;

fn loose_now() -> [u64; KINDS] {
    std::array::from_fn(|k| MADE_BY[k][0].load(Ordering::Relaxed))
}

/// Called with each second's draws a frame: the first second at
/// [`WORLD_DRAWS`] or more keeps the loose heaps made so far.
pub(crate) fn world_seen(draws: f64) {
    if draws >= WORLD_DRAWS && WORLD_AT.get().is_none() {
        let _ = WORLD_AT.set((loose_now(), LOOSE_US.load(Ordering::Relaxed)));
    }
}

/// Whether the world was seen ([`world_seen`]).
pub(crate) fn in_world() -> bool {
    WORLD_AT.get().is_some()
}

/// What the closing line says of the heaps: counts since the start.
pub(crate) struct Tally {
    /// Loose heaps by kind, all run and since the world was first seen
    /// (`None`: it never was).
    pub(crate) loose: [u64; KINDS],
    pub(crate) loose_in_play: Option<[u64; KINDS]>,
    pub(crate) loose_ms: u64,
    pub(crate) loose_ms_in_play: Option<u64>,
    /// Heaps made ahead, by kind, and of them the premade ones (card, upload).
    pub(crate) ahead: [u64; KINDS],
    pub(crate) premade: [u64; 2],
    /// Bytes of 64 KiB rounding of the buffers alive now and at the most, by kind.
    pub(crate) pad_live: [u64; KINDS],
    pub(crate) pad_peak: [u64; KINDS],
}

pub(crate) fn tally() -> Tally {
    let loose = loose_now();
    let in_play = WORLD_AT.get().map(|(at, us)| {
        (std::array::from_fn::<u64, KINDS, _>(|k| loose[k].saturating_sub(at[k])), *us)
    });
    let loose_us = LOOSE_US.load(Ordering::Relaxed);
    Tally {
        loose,
        loose_in_play: in_play.map(|(n, _)| n),
        loose_ms: loose_us / 1000,
        loose_ms_in_play: in_play.map(|(_, us)| loose_us.saturating_sub(us) / 1000),
        ahead: std::array::from_fn(|k| MADE_BY[k][1].load(Ordering::Relaxed)),
        premade: [0, 1].map(|i| PREMADE[i].load(Ordering::Relaxed)),
        pad_live: std::array::from_fn(|k| PAD_LIVE[k].load(Ordering::Relaxed)),
        pad_peak: std::array::from_fn(|k| PAD_PEAK[k].load(Ordering::Relaxed)),
    }
}

/// The names of the kinds, in [`Kind`]'s order, for the closing line.
pub(crate) const KIND_NAMES: [&str; KINDS] = ["card", "upload", "readback", "shared", "card-tiles", "zeroed"];

/// V2.7, figures for the memory lines only (`crate::cardmem`,
/// `crate::exitreport`); nothing is made, moved or released here. One kind's
/// heaps as they stand.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Occupancy {
    /// Heaps alive and their bytes.
    pub(crate) heaps: u64,
    pub(crate) bytes: u64,
    /// Bytes of their pieces taken: what lives in them.
    pub(crate) taken: u64,
    /// Heaps with every piece free (kept as spares) and their bytes.
    pub(crate) empty: u64,
    pub(crate) empty_bytes: u64,
}

/// [`Occupancy`] by kind, in [`Kind`]'s order. `None` while another thread
/// holds the pools' lock: a log line does not wait for it (a heap may be
/// being made under it).
pub(crate) fn occupancy() -> Option<[Occupancy; KINDS]> {
    let pools = match POOLS.try_lock() {
        Ok(pools) => pools,
        Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => return None,
    };
    Some(std::array::from_fn(|k| occupancy_of(pools[k].heaps.iter().flatten().map(|h| (h.size, h.free_bytes)))))
}

/// [`Occupancy`] of heaps given as (size, free bytes).
fn occupancy_of(heaps: impl Iterator<Item = (u64, u64)>) -> Occupancy {
    heaps.fold(Occupancy::default(), |mut o, (size, free)| {
        o.heaps += 1;
        o.bytes += size;
        o.taken += size.saturating_sub(free);
        if free == size {
            o.empty += 1;
            o.empty_bytes += size;
        }
        o
    })
}

// Adapted from iPixzl/bogdy's upload burst handling. Keep BOGDY's
// five independent heap kinds, variable sizes and card pressure policy.
static GROWTH: [Mutex<()>; KINDS] = [const { Mutex::new(()) }; KINDS];
// Foreground uploads and the speculative worker share one bounded gate.
// It is independent of the texture arena, which itself needs upload heaps.
static UPLOAD_GROWTH: crate::refill::Refill = crate::refill::Refill::new();
const UPLOAD_WAIT: std::time::Duration = std::time::Duration::from_secs(2);
const UPLOAD_LIMIT: usize = 8;
const UPLOAD_IDLE_MS: u64 = 10_000;
static PRESSURE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn needs_room(pool: &Pool) -> bool {
    pool.growth == Growth::Ready && !PRESSURE.load(Ordering::Relaxed)
        && pool.heaps.iter().flatten().flat_map(|h| h.free.values()).map(|n| n / MOST).sum::<u64>() < 2
}

fn request_growth(device: &ID3D12Device) {
    use std::sync::{OnceLock, mpsc};
    static WORKER: OnceLock<Option<mpsc::SyncSender<()>>> = OnceLock::new();
    let worker = WORKER.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel(1);
        let device = device.clone();
        let work = move || {
            while rx.recv().is_ok() {
                let Some(_growth) = UPLOAD_GROWTH.begin(UPLOAD_WAIT) else { continue };
                let needed = needs_room(&pools()[Kind::Upload as usize]);
                if needed {
                    let _ = grow(&device, Kind::Upload, 0);
                }
            }
        };
        std::thread::Builder::new().name("bogdy-upload-heaps".into()).spawn(work).ok().map(|_| tx)
    });
    if let Some(tx) = worker {
        let _ = tx.try_send(());
    }
}

/// Whether one more heap of `size` bytes fits in the card's memory under the
/// layer's target (`used` and `target` as [`crate::cardmem::Figures`]).
fn premake_room(used: u64, target: u64, size: u64) -> bool {
    used.saturating_add(size) <= target
}

/// Upload heaps the premake keeps from the idle trim: the number it made.
/// 0 (the switch off): the trim keeps the two empty ones it always kept.
static UPLOAD_FLOOR: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// `BOGDY_PREMAKE_HEAPS` (AMD, opt-in; [`crate::perf_flags::premake_heaps_for`]):
/// the first second the host exists, a thread of ours makes that many empty card
/// heaps, one at a time and below normal priority, so that the first frames of
/// the world take their buffers from heaps already made. It stops at the first
/// heap that does not fit under the card's target or that the driver refuses.
///
/// V2.6 TEST2: the same number of empty upload heaps (the PC's memory), kept
/// from the idle trim ([`trim_upload`]). The test1 logs put the heaps made in
/// play (52 to 122 ms each) beside a rise of the PC's memory of one heap,
/// while the card's memory stayed flat, so card heaps alone could not take
/// those away.
fn premake_start() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    let Some(host) = crate::host::host() else { return };
    ONCE.call_once(|| {
        let value = bogdy_core::switches::var(crate::perf_flags::PREMAKE_HEAPS_VAR);
        let count = crate::perf_flags::premake_heaps_for(value.as_deref(), host.is_amd(), host.adapter_memory());
        if count == 0 {
            return;
        }
        let device = host.device.clone();
        let size = heap_size_of(Kind::Card);
        // Upload heaps only while they stay under half of the PC's memory shared with the card.
        let upload_size = heap_size_of(Kind::Upload);
        let upload_room = host
            .video_memory()
            .is_some_and(|[_, _, budget, used]| used.saturating_add(upload_size * count as u64) <= budget / 2);
        let work = move || {
            use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
            // SAFETY: this thread's pseudo-handle, used at once.
            unsafe {
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
            }
            let began = std::time::Instant::now();
            let mut made = 0usize;
            for _ in 0..count {
                let room = crate::cardmem::figures().is_some_and(|f| premake_room(f.used, f.target(), size));
                let grown = room && {
                    // With one creation per kind at a time (`BOGDY_HEAP_GROW_ONE`), as the buffers' own growth.
                    let _turn = crate::perf_flags::heap_grow_one()
                        .then(|| GROWTH[Kind::Card as usize].lock().unwrap_or_else(|e| e.into_inner()));
                    grow(&device, Kind::Card, 0).is_some()
                };
                if !grown {
                    break;
                }
                PREMADE[0].fetch_add(1, Ordering::Relaxed);
                made += 1;
                // One heap at a time, with a breath between them.
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            let card_ms = began.elapsed().as_millis() as u64;
            let mut uploads = 0usize;
            for _ in 0..if upload_room { count } else { 0 } {
                // The upload growth's own gate, so that a buffer asking for a heap waits for it, not the other way.
                let turn = crate::perf_flags::heap_grow_one().then(|| UPLOAD_GROWTH.begin(UPLOAD_WAIT));
                if matches!(turn, Some(None)) || grow(&device, Kind::Upload, 0).is_none() {
                    break;
                }
                drop(turn);
                PREMADE[1].fetch_add(1, Ordering::Relaxed);
                uploads += 1;
                // Kept as they are made: the trim sees the floor before the heaps are idle.
                UPLOAD_FLOOR.store(uploads, Ordering::Relaxed);
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            tracing::info!(
                asked = count,
                made,
                uploads,
                heap_mb = size >> 20,
                card_ms,
                ms = began.elapsed().as_millis() as u64,
                "memory: card buffer heaps and upload heaps made ahead of the first frames of the world (BOGDY_PREMAKE_HEAPS, opt-in)"
            );
        };
        let _ = std::thread::Builder::new().name("bogdy-heap-premake".into()).spawn(work);
    });
}

/// Whether the budget is under pressure: more than three quarters of it used.
fn under_pressure(budget: u64, used: u64) -> bool {
    budget > 0 && used > budget / 4 * 3
}

/// V2.8 (`BOGDY_VRAM_BUDGET_EVENT=1`, off by default): DXGI signals an event
/// when the card memory budget of the process changes
/// (`RegisterVideoMemoryBudgetChangeNotificationEvent`); a thread of ours
/// waits on it and looks at the memory at once, so a budget that falls
/// (another program, the driver) sets the pressure that holds heap growth
/// back now, not at the next second. The once-a-second look stays: the
/// memory in use moves without any budget change, and nothing tells of that.
/// Budget changes are counted and the first 16 said.
fn budget_event_start() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        if !budget_event_switch(bogdy_core::switches::var("BOGDY_VRAM_BUDGET_EVENT").as_deref()) {
            return;
        }
        let Some(host) = crate::host::host() else { return };
        // SAFETY: an auto-reset event of ours, never closed (it lives for the run).
        let Ok(event) = (unsafe { windows::Win32::System::Threading::CreateEventW(None, false, false, None) }) else {
            return;
        };
        let Some(cookie) = host.register_budget_event(event) else {
            tracing::warn!("memory: the budget change event could not be registered (BOGDY_VRAM_BUDGET_EVENT)");
            return;
        };
        let raw = event.0 as usize;
        let spawned = std::thread::Builder::new().name("bogdy-vram-budget".into()).spawn(move || {
            let event = windows::Win32::Foundation::HANDLE(raw as *mut _);
            let mut said = 0u32;
            loop {
                // SAFETY: our event, open for the run.
                unsafe { windows::Win32::System::Threading::WaitForSingleObject(event, windows::Win32::System::Threading::INFINITE) };
                let Some([_, _, budget, used]) = crate::host::host().and_then(|h| h.video_memory()) else { continue };
                let pressure = under_pressure(budget, used);
                PRESSURE.store(pressure, Ordering::Relaxed);
                BUDGET_EVENTS.fetch_add(1, Ordering::Relaxed);
                if said < 16 {
                    said += 1;
                    tracing::info!(
                        budget_mb = budget >> 20,
                        used_mb = used >> 20,
                        pressure,
                        "memory: the card budget changed (BOGDY_VRAM_BUDGET_EVENT; {said} of the first 16 said)"
                    );
                }
            }
        });
        match spawned {
            Ok(_) => tracing::info!(cookie, "memory: budget changes are told by DXGI's event (BOGDY_VRAM_BUDGET_EVENT=1)"),
            Err(e) => tracing::warn!(error = %e, "memory: no thread for the budget change event"),
        }
    });
}

/// Budget change events since the start (`BOGDY_VRAM_BUDGET_EVENT`).
static BUDGET_EVENTS: AtomicU64 = AtomicU64::new(0);

fn budget_event_switch(value: Option<&str>) -> bool {
    matches!(value.map(str::trim), Some("1" | "on" | "true" | "yes"))
}

/// Whether an empty upload heap goes: under memory pressure, or when more than
/// `keep` stay empty (two, or the premade ones: [`UPLOAD_FLOOR`]) and this one
/// has been for [`UPLOAD_IDLE_MS`].
fn trim_upload(empty: usize, keep: usize, since: Option<u64>, now: u64, pressure: bool) -> bool {
    pressure || (empty > keep.max(2) && since.is_some_and(|t| now.saturating_sub(t) >= UPLOAD_IDLE_MS))
}

/// Trim one cold spare per tick, or all empty uploads under memory pressure.
/// Freeing a heap can enter the driver, so release after unlocking the table.
pub(crate) fn second() {
    premake_start();
    budget_event_start();
    crate::detile_gpu::trim_idle();
    trim_spare_secs();
    trim_empty_release();
    if !crate::perf_flags::upload_heap_retain() && !crate::perf_flags::heap_grow_one() {
        return;
    }
    let pressure = crate::host::host().and_then(|h| h.video_memory())
        .is_some_and(|[_, _, budget, used]| under_pressure(budget, used));
    PRESSURE.store(pressure, Ordering::Relaxed);
    if !crate::perf_flags::upload_heap_retain() {
        return;
    }
    let now = crate::host::now_ms();
    let mut retired = Vec::new();
    {
        let mut pools = pools();
        let pool = &mut pools[Kind::Upload as usize];
        let empty = pool.heaps.iter().flatten().filter(|h| h.empty()).count();
        let keep = UPLOAD_FLOOR.load(Ordering::Relaxed);
        for slot in &mut pool.heaps {
            if slot.as_ref().is_some_and(|h| h.empty() && trim_upload(empty, keep, h.empty_since, now, pressure)) {
                retired.extend(slot.take());
                if !pressure {
                    break;
                }
            }
        }
    }
    if !retired.is_empty() {
        retire_uploads(retired);
    }
}

/// Releasing a 128 MiB heap may block in the driver. Keep the sweep off the
/// presentation thread, with a bounded backlog and a synchronous fallback.
fn retire_uploads(heaps: Vec<Heap>) {
    reap(ReleaseBatch { heaps: heaps.into_iter().map(|h| (Kind::Upload, h)).collect(), charged: 0 });
}

/// The most bytes of card heaps that may wait for the release thread.
const MAX_DEFERRED_BYTES: u64 = 256 << 20;
/// Card bytes waiting for the release thread or inside its driver call.
static DEFERRED: AtomicU64 = AtomicU64::new(0);

/// Whether an emptied card heap is released on the release thread
/// (upstream vodka 0.7.3); `BOGDY_HEAP_RELEASE_THREAD=0`: at once, as before.
fn release_thread() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("BOGDY_HEAP_RELEASE_THREAD").is_ok_and(|v| v.trim() == "0"))
}

/// Charges `bytes` to `pending` if a release may wait: not at or past the
/// card's target, and not beyond [`MAX_DEFERRED_BYTES`] in all.
fn defer_card(bytes: u64, pending: &AtomicU64, card: Option<crate::cardmem::Figures>) -> bool {
    if card.is_some_and(|f| f.budget != 0 && f.used >= f.target()) {
        return false;
    }
    pending
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |used| {
            used.checked_add(bytes).filter(|&total| total <= MAX_DEFERRED_BYTES)
        })
        .is_ok()
}

struct ReleaseBatch {
    heaps: Vec<(Kind, Heap)>,
    /// Bytes to take off [`DEFERRED`] once they are gone.
    charged: u64,
}

impl Drop for ReleaseBatch {
    fn drop(&mut self) {
        for (kind, heap) in self.heaps.drain(..) {
            release(kind, Some(heap));
        }
        DEFERRED.fetch_sub(self.charged, Ordering::Relaxed);
    }
}

/// V2.8 (#269): a released heap on its way out, fenced like any retired
/// host object (`crate::host::retire`): it goes only once the submissions
/// running when it was released, and the title lists open then, have run.
/// Dropping it hands the heap to the release thread ([`Gone`]).
struct Fenced(Option<Heap>);

impl Drop for Fenced {
    fn drop(&mut self) {
        if let Some(heap) = self.0.take() {
            reap_gone(Gone(Some(heap)));
        }
    }
}

/// V2.8 (#269): whether `object` is a released heap of ours on its way out
/// ([`Fenced`]): a title list out may name a buffer that lay in it, so
/// `crate::host::retire` fences it against the title lists out wherever it
/// is retired, a submission's own window included (`crate::host::list_nameable`).
pub(crate) fn is_released_heap(object: &dyn std::any::Any) -> bool {
    object.is::<Fenced>()
}

/// V2.8's third round: the size of the released heap `object` is
/// ([`Fenced`]), `None` if it is none; for the retire hold's bound in bytes
/// (`crate::host`), reckoned when it is retired.
pub(crate) fn released_heap_bytes(object: &dyn std::any::Any) -> Option<u64> {
    object.downcast_ref::<Fenced>().map(|fenced| fenced.0.as_ref().map_or(0, |heap| heap.size))
}

/// V3.0 (T8, the quarantine of `crate::core3::lifetime`): the card heap a
/// released heap of ours holds, with its size, as a reference of the
/// caller's; `None` for anything else, a heap in the PC's memory, or one with
/// a buffer mapped over it (a zeroed kind's span: never evicted while mapped).
pub(crate) fn released_card_heap(object: &dyn std::any::Any) -> Option<(ID3D12Heap, u64)> {
    let heap = object.downcast_ref::<Fenced>()?.0.as_ref()?;
    if heap.span.is_some() {
        return None;
    }
    crate::core3::osmem::on_card(&heap.heap).then(|| (heap.heap.clone(), heap.size))
}

/// A released heap with nothing in it, for tests elsewhere (`crate::host`).
#[cfg(test)]
pub(crate) fn a_released_heap() -> Box<dyn std::any::Any> {
    Box::new(Fenced(None))
}

/// A heap whose fence has passed: dropping it is the driver's release.
struct Gone(#[allow(dead_code)] Option<Heap>);

/// Hands `gone` to the release thread (its driver call off the thread that
/// buried it); dropped here if the thread's queue is full or there is none.
fn reap_gone(gone: Gone) {
    use std::sync::{OnceLock, mpsc};
    static DROPPER: OnceLock<Option<mpsc::SyncSender<Gone>>> = OnceLock::new();
    let worker = DROPPER.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel::<Gone>(16);
        std::thread::Builder::new()
            .name("bogdy-heap-drop".into())
            .spawn(move || {
                // SAFETY: lowers only this thread's priority (driver teardown).
                unsafe {
                    use windows::Win32::System::Threading::{
                        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
                    };
                    let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
                }
                rx.into_iter().for_each(drop);
            })
            .ok()
            .map(|_| tx)
    });
    match worker {
        Some(tx) => drop(tx.try_send(gone)),
        None => drop(gone),
    }
}

/// Hands `batch` to the release thread; released here if there is no thread
/// or its queue is full.
fn reap(batch: ReleaseBatch) {
    use std::sync::{OnceLock, mpsc};
    static REAPER: OnceLock<Option<mpsc::SyncSender<ReleaseBatch>>> = OnceLock::new();
    let worker = REAPER.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel::<ReleaseBatch>(8);
        std::thread::Builder::new()
            .name("bogdy-heap-release".into())
            .spawn(move || {
                // SAFETY: lowers only this thread's priority, so that driver
                // teardown never preempts the title's or the translators'.
                // With the switch off the thread only takes uploads, at the
                // priority it had before.
                if release_thread() {
                    unsafe {
                    use windows::Win32::System::Threading::{
                        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
                    };
                    let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
                    }
                }
                rx.into_iter().for_each(drop);
            })
            .ok()
            .map(|_| tx)
    });
    match worker {
        // A batch that is not taken is dropped, which releases it.
        Some(tx) => drop(tx.try_send(batch)),
        None => drop(batch),
    }
}

/// An emptied heap, released without holding the pools' lock: a card heap on
/// the release thread while there is headroom.
fn retire_returned(kind: Kind, released: Option<Heap>) {
    let Some(heap) = released else { return };
    let size = heap.size;
    if kind.on_card() && release_thread() && defer_card(size, &DEFERRED, crate::cardmem::figures()) {
        reap(ReleaseBatch { heaps: vec![(kind, heap)], charged: size });
    } else {
        release(kind, Some(heap));
    }
}

/// A piece of `len` bytes of a heap of `kind`: the heap, its number and the
/// offset. Taken from the fullest heap with a free piece that long (module
/// comment, "Heaps go back"), first fit within it; a heap is made when none
/// has room.
///
/// `POOLS` protects the table only: the heap is made outside the pool lock, so
/// that a creation (a driver call of 128 MiB) never holds up the buffers the
/// host gives back ([`put_back`]) or another take that finds room. The made
/// heap is then installed under the lock, in a free number looked for again
/// (one may have been released meanwhile), with its first piece cut from it.
/// A heap is in `POOLS` only once installed, so nothing cuts from it or
/// releases it before. Only misses serialize, and only within the same kind.
#[track_caller]
fn take(device: &ID3D12Device, kind: Kind, len: u64) -> Option<(ID3D12Heap, usize, u64)> {
    let one = crate::perf_flags::heap_grow_one();
    // Some(None) is a refusal, not a request for more space.
    let available = || {
        let mut pools = pools();
        let pool = &mut pools[kind as usize];
        let fullest = pool
            .heaps
            .iter()
            .enumerate()
            .filter_map(|(i, h)| {
                let h = h.as_ref()?;
                let (&at, &n) = h.free.iter().find(|&(_, &n)| n >= len)?;
                Some((h.free_bytes, i, at, n))
            })
            .min_by_key(|&(free, ..)| free);
        if let Some((_, i, at, n)) = fullest
            && let Some(h) = pool.heaps[i].as_mut()
        {
            h.free.remove(&at);
            if n > len {
                h.free.insert(at + len, n - len);
            }
            h.free_bytes -= len;
            h.empty_since = None;
            let result = (h.heap.clone(), i, at);
            let ahead = one && kind == Kind::Upload && len >= MOST / 2 && needs_room(pool);
            return Some(Some((result, ahead)));
        }
        (pool.growth != Growth::Ready && !pool.growth.allowed(crate::host::now_ms())).then_some(None)
    };
    let make = || {
        let made = grow(device, kind, len)?;
        let ahead = one && kind == Kind::Upload && len >= MOST / 2 && heap_size_of(kind) - len < 2 * MOST;
        Some((made, ahead))
    };
    let (piece, ahead) = take_or_grow(kind, one, available, make)?;
    if ahead {
        request_growth(device);
    }
    // V2.7 `BOGDY_CARD_HEAP_AHEAD` (one load with it off).
    if kind == Kind::Card && card_ahead_on() {
        request_card_ahead(device);
    }
    Some(piece)
}

/// V2.7, log only (`BOGDY_HEAP_GROW_ONE`): takes of a kind other than upload
/// that found no room, waited for the kind's growth lock and then found room
/// (a heap made meanwhile by another thread), since the start.
static ROOM_ON_RECHECK: AtomicU64 = AtomicU64::new(0);

/// [`ROOM_ON_RECHECK`] for the closing line; `None` with `BOGDY_HEAP_GROW_ONE` off.
pub(crate) fn recheck_text() -> Option<String> {
    crate::perf_flags::heap_grow_one().then(|| recheck_text_of(ROOM_ON_RECHECK.load(Ordering::Relaxed)))
}

fn recheck_text_of(found: u64) -> String {
    format!(
        "buffer takes that found room after waiting for another heap's creation (BOGDY_HEAP_GROW_ONE): {found}"
    )
}

fn take_or_grow<T>(
    kind: Kind,
    one: bool,
    available: impl Fn() -> Option<Option<T>>,
    make: impl FnOnce() -> Option<T>,
) -> Option<T> {
    if !one {
        available().unwrap_or_else(make)
    } else if kind == Kind::Upload {
        UPLOAD_GROWTH.get_or_grow(UPLOAD_WAIT, available, make)
    } else {
        available().unwrap_or_else(|| {
            let _growth = GROWTH[kind as usize].lock().unwrap_or_else(|e| e.into_inner());
            match available() {
                Some(Some(found)) => {
                    // V2.7, log only: another thread's heap gave room while this one waited.
                    ROOM_ON_RECHECK.fetch_add(1, Ordering::Relaxed);
                    Some(found)
                }
                Some(None) => None,
                None => make(),
            }
        })
    }
}

/// Heaps made so far by the layer's pools, and the time the driver took to
/// make them (`CreateHeap` of 128 MiB and more can take milliseconds): read by
/// the slow-submission line (`BOGDY_THIN_SLOW_MS`) as a difference, to tell
/// whether a wait coincided with heap creation.
static MADE_COUNT: AtomicU64 = AtomicU64::new(0);
static MADE_US: AtomicU64 = AtomicU64::new(0);

/// Runs one creation of a heap of `bytes` for `what`, counts it, and names
/// it in the log if it was slow ([`slow_make`]).
#[track_caller]
pub(crate) fn timed_make<T>(what: &'static str, bytes: u64, make: impl FnOnce() -> T) -> T {
    let start = std::time::Instant::now();
    let made = make();
    let took = start.elapsed();
    MADE_US.fetch_add(took.as_micros() as u64, Ordering::Relaxed);
    MADE_COUNT.fetch_add(1, Ordering::Relaxed);
    slow_make(what, bytes, took);
    made
}

/// 3.1 Deluxe, log only: a creation from this long on is named in the log.
/// The hitches of 98 to 115 ms the slow-submission line saw held one heap's
/// making each, and nothing said which heap it was.
const SLOW_MAKE: std::time::Duration = std::time::Duration::from_millis(20);
/// The most lines [`slow_make`] writes a run; past it only counted.
const SLOW_MAKE_LINES: u64 = 300;

/// The slow creations of one kind: how many, and how many of them since the
/// world was first seen, their microseconds and the longest's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct SlowMade {
    all: u64,
    in_play: u64,
    in_play_us: u64,
    longest_us: u64,
}

static SLOW_MADE: Mutex<BTreeMap<&'static str, SlowMade>> = Mutex::new(BTreeMap::new());

/// Names a creation of `bytes` for `what` that took [`SLOW_MAKE`] or more:
/// the thread, the title's frame, and where in the layer it was asked for
/// (log only; a quicker one costs one comparison). For what [`timed_make`]
/// does not count, call this alone.
#[track_caller]
pub(crate) fn slow_make(what: &'static str, bytes: u64, took: std::time::Duration) {
    if took < SLOW_MAKE {
        return;
    }
    let at = std::panic::Location::caller();
    let in_play = in_world();
    let lines = {
        let mut made = SLOW_MADE.lock().unwrap_or_else(|e| e.into_inner());
        count_slow(&mut made, what, in_play, took);
        made.values().map(|m| m.all).sum::<u64>()
    };
    if lines <= SLOW_MAKE_LINES {
        let thread = std::thread::current();
        tracing::info!(
            what,
            mb = format_args!("{:.2}", bytes as f64 / (1u64 << 20) as f64),
            ms = format_args!("{:.1}", took.as_secs_f64() * 1e3),
            frame = crate::frame::current(),
            in_play,
            // SAFETY: a plain query of this thread.
            thread = unsafe { windows::Win32::System::Threading::GetCurrentThreadId() },
            thread_name = thread.name().unwrap_or("the title's"),
            at = format_args!("{}:{}", at.file().rsplit(['/', '\\']).next().unwrap_or("?"), at.line()),
            "memory: slow heap creation (20 ms or more)"
        );
    }
}

fn count_slow(made: &mut BTreeMap<&'static str, SlowMade>, what: &'static str, in_play: bool, took: std::time::Duration) {
    let us = took.as_micros() as u64;
    let m = made.entry(what).or_default();
    m.all += 1;
    if in_play {
        m.in_play += 1;
        m.in_play_us += us;
        m.longest_us = m.longest_us.max(us);
    }
}

/// [`slow_make`]'s closing line; `None`: none was slow.
pub(crate) fn slow_make_text() -> Option<String> {
    slow_text_of(&SLOW_MADE.lock().unwrap_or_else(|e| e.into_inner()))
}

fn slow_text_of(made: &BTreeMap<&'static str, SlowMade>) -> Option<String> {
    let mut kinds: Vec<_> = made.iter().collect();
    kinds.sort_by_key(|(_, m)| std::cmp::Reverse((m.in_play_us, m.all)));
    let said: Vec<String> = kinds
        .iter()
        .map(|(what, m)| {
            format!(
                "{what} {} in play ({:.0} ms in all, longest {:.0} ms), {} before the world",
                m.in_play,
                m.in_play_us as f64 / 1e3,
                m.longest_us as f64 / 1e3,
                m.all - m.in_play
            )
        })
        .collect();
    (!said.is_empty()).then(|| format!("slow heap creations (20 ms or more each), most time in play first: {}", said.join("; ")))
}

/// `(heaps made, microseconds spent making them)` since the start.
pub(crate) fn made_totals() -> (u64, u64) {
    (MADE_COUNT.load(Ordering::Relaxed), MADE_US.load(Ordering::Relaxed))
}

// DRED can report released heaps alongside live ones. Pool slots are reused,
// so give each named heap a generation shared across all kinds and devices.
#[cfg(test)]
fn heap_name(kind: Kind, size: u64) -> String {
    named_heap(kind, size).1
}

/// A new generation and the name that carries it ([`heap_name`]).
fn named_heap(kind: Kind, size: u64) -> (u64, String) {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let generation = NEXT.fetch_add(1, Ordering::Relaxed);
    (generation, format!("placed buffer heap {kind:?} gen={generation} bytes={size}"))
}

/// A kind's name, as in a heap's name, for `crate::host::note_freed`.
fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Card => "Card",
        Kind::Upload => "Upload",
        Kind::ReadBack => "ReadBack",
        Kind::Shared => "Shared",
        Kind::CardTilesFixed => "CardTilesFixed",
        Kind::Zeroed => "Zeroed",
    }
}

/// What [`slow_make`] calls a heap of `kind`: made `ahead` of need, or while a
/// buffer waited for it.
fn slow_name(kind: Kind, ahead: bool) -> &'static str {
    match (kind, ahead) {
        (Kind::Card, false) => "card buffers",
        (Kind::Card, true) => "card buffers, ahead",
        (Kind::Upload, false) => "upload buffers",
        (Kind::Upload, true) => "upload buffers, ahead",
        (Kind::ReadBack, _) => "read-back buffers",
        (Kind::Shared, _) => "shared buffers",
        (Kind::CardTilesFixed, _) => "ray tracing tiles",
        (Kind::Zeroed, _) => "zeroed card buffers",
    }
}

/// V2.8 (`BOGDY_HEAP_NOT_ZEROED=1`, off by default): this module's heaps are
/// made with `D3D12_HEAP_FLAG_CREATE_NOT_ZEROED`, but for [`Kind::Zeroed`]. The
/// module's rule (its comment) already is that a piece holds what the buffer
/// before it held and only takers that write every byte they read are cut
/// here; so the zeroing at a heap's making (128 MiB and more, on the thread
/// that needs the buffer) protects nothing of ours. Off: as before.
fn not_zeroed() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = not_zeroed_switch(bogdy_core::switches::var("BOGDY_HEAP_NOT_ZEROED").as_deref());
        if on {
            tracing::info!("memory: buffer heaps are made without zeroing, but the zeroed kind (BOGDY_HEAP_NOT_ZEROED=1)");
        }
        on
    })
}

fn not_zeroed_switch(value: Option<&str>) -> bool {
    matches!(value.map(str::trim), Some("1" | "on" | "true" | "yes"))
}

/// The flags of a heap of `kind` made by [`grow`].
fn heap_flags(kind: Kind, not_zeroed: bool) -> D3D12_HEAP_FLAGS {
    if not_zeroed && kind != Kind::Zeroed {
        D3D12_HEAP_FLAGS(D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS.0 | D3D12_HEAP_FLAG_CREATE_NOT_ZEROED.0)
    } else {
        D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS
    }
}

// A zero reservation installs a whole spare. Failure to make a speculative
// heap must never blacklist normal allocations.
fn grow(device: &ID3D12Device, kind: Kind, len: u64) -> Option<(ID3D12Heap, usize, u64)> {
    let size = heap_size_of(kind);
    let free_bytes = size.checked_sub(len)?;
    let desc = D3D12_HEAP_DESC {
        SizeInBytes: size,
        Properties: match kind {
            Kind::Card | Kind::CardTilesFixed => {
                D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() }
            }
            Kind::Zeroed => D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_GPU_UPLOAD, ..Default::default() },
            Kind::Upload => D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_UPLOAD, ..Default::default() },
            Kind::ReadBack => D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_READBACK, ..Default::default() },
            Kind::Shared => D3D12_HEAP_PROPERTIES {
                Type: D3D12_HEAP_TYPE_CUSTOM,
                CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_WRITE_BACK,
                MemoryPoolPreference: D3D12_MEMORY_POOL_L0,
                ..Default::default()
            },
        },
        Alignment: 0,
        Flags: heap_flags(kind, not_zeroed()),
    };
    let mut heap: Option<ID3D12Heap> = None;
    // SAFETY: plain creation.
    let took = std::time::Instant::now();
    let made = timed_make(slow_name(kind, len == 0), size, || unsafe { device.CreateHeap(&desc, &mut heap) });
    let took = took.elapsed();
    let error = made.as_ref().err().map(|e| e.code());
    let Some(heap) = made.ok().and(heap) else {
        if len == 0 {
            return None;
        }
        let mut pools = pools();
        let pool = &mut pools[kind as usize];
        let previous = pool.growth;
        pool.growth = previous.failed(error, crate::host::now_ms());
        let state = pool.growth;
        drop(pools);
        // (V2.7: what `BOGDY_RETIRE_HOLD` keeps past V2.6's own condition goes now.)
        crate::host::drain_held();
        if previous == Growth::Ready || (previous != state && state == Growth::Unsupported) {
            tracing::warn!(kind = kind as usize, ?error, ?state, "heap growth failed, falling back to committed buffers");
        }
        return None;
    };
    // Loose (a buffer waits for it) or ahead (no buffer asked), for the closing line.
    MADE_BY[kind as usize][usize::from(len == 0)].fetch_add(1, Ordering::Relaxed);
    if len != 0 {
        LOOSE_US.fetch_add(took.as_micros() as u64, Ordering::Relaxed);
    }
    crate::made::at("heap of placed buffers", size);
    crate::hostmem::heap_of_pieces(kind.place(), size);
    let (generation, name) = named_heap(kind, size);
    crate::host::name(&heap, || name);
    let span = if kind == Kind::Zeroed {
        let Some(span) = span_of(device, &heap, size) else {
            crate::hostmem::heap_of_pieces_gone(kind.place(), size);
            if len != 0 {
                pools()[kind as usize].growth = Growth::Unsupported;
                tracing::warn!("zeroed placed buffers: a heap could not be mapped: committed from now on");
            }
            return None;
        };
        Some(span)
    } else {
        None
    };
    let mut free = BTreeMap::new();
    if free_bytes > 0 {
        free.insert(len, free_bytes);
    }
    let made = Heap {
        span,
        heap: heap.clone(),
        size,
        free,
        free_bytes,
        empty_since: (len == 0).then(crate::host::now_ms),
        generation,
    };
    // V2.7 `BOGDY_EMPTY_HEAP_RELEASE_S` (0 with it off): read before the pools' lock.
    let release_ms = if len != 0 { empty_release_ms() } else { 0 };
    let mut pools = pools();
    let pool = &mut pools[kind as usize];
    if len != 0 && matches!(pool.growth, Growth::RetryAfter(_)) {
        pool.growth = Growth::Ready;
    }
    // A buffer waited for this heap: soon after the switch released one of the
    // kind, the next release waits twice as long (`Rehold`).
    if release_ms != 0 && pool.rehold.made(crate::host::now_ms(), Rehold::window(release_ms)) {
        EMPTY_RELEASE[EMPTY_REMADE].fetch_add(1, Ordering::Relaxed);
    }
    let number = match pool.heaps.iter().position(Option::is_none) {
        Some(i) => {
            pool.heaps[i] = Some(made);
            i
        }
        None => {
            pool.heaps.push(Some(made));
            pool.heaps.len() - 1
        }
    };
    Some((heap, number, 0))
}

/// Gives a placed buffer's piece back ([`put_back`]), counted.
fn give(kind: Kind, heap: usize, at: u64, len: u64) {
    put_back(kind, heap, at, len);
    COUNT[1].fetch_add(1, Ordering::Relaxed);
}

/// A piece free again: joined with the free pieces beside it. A heap it
/// leaves empty is released unless it is its kind's spare (module comment,
/// "Heaps go back").
fn put_back(kind: Kind, heap: usize, mut at: u64, mut len: u64) {
    let retain = kind == Kind::Upload && crate::perf_flags::upload_heap_retain();
    let released = {
        let mut pools = pools();
        let pool = &mut pools[kind as usize];
        let Some(Some(h)) = pool.heaps.get_mut(heap) else { return };
        h.free_bytes += len;
        if let Some((&before, &n)) = h.free.range(..at).next_back()
            && before + n == at
        {
            h.free.remove(&before);
            at = before;
            len += n;
        }
        if let Some(&n) = h.free.get(&(at + len)) {
            h.free.remove(&(at + len));
            len += n;
        }
        h.free.insert(at, len);
        if !h.empty() {
            return;
        }
        if kind.on_card() || retain {
            h.empty_since = Some(crate::host::now_ms());
        }
        if retain && pool.heaps.iter().flatten().filter(|h| h.empty()).count() <= UPLOAD_LIMIT {
            return;
        }
        if pool.heaps.iter().enumerate().any(|(i, h)| i != heap && h.as_ref().is_some_and(Heap::empty)) {
            pool.heaps[heap].take()
        } else {
            None
        }
    };
    // Dropped outside the lock: the host's release of the heap.
    retire_returned(kind, released);
}

fn release(kind: Kind, released: Option<Heap>) {
    if let Some(h) = released {
        crate::hostmem::heap_of_pieces_gone(kind.place(), h.size);
        COUNT[3].fetch_add(1, Ordering::Relaxed);
        // Diagnostics only: when the heap went, against the submissions.
        crate::host::note_freed("placed buffer heap released", kind_name(kind), h.generation, h.size);
        // V2.8 (#269): not at once. Every piece is free, but a piece is given
        // back when its buffer is destroyed, and a submission running now or
        // a title list not yet submitted may still reach the heap's memory
        // (the DRED of #269: a page fault in a card heap released 134.8 ms
        // before, from a later submission). The heap goes once those have
        // run, as a retired object does.
        crate::host::retire(Fenced(Some(h)));
    }
}

/// Shorter idle threshold for empty card heaps once VRAM exceeds the OS budget.
const OVER_BUDGET_IDLE_MS: u64 = 1_000;

fn spare_idle_for(empty_since: Option<u64>, now: u64, idle_ms: u64) -> bool {
    empty_since.is_some_and(|since| now.saturating_sub(since) >= idle_ms)
}

#[cfg(test)]
fn spare_idle(empty_since: Option<u64>, now: u64) -> bool {
    spare_idle_for(empty_since, now, SPARE_IDLE_MS)
}

/// Releases cold, fully empty DEFAULT heaps (`Card` and `CardTilesFixed`)
/// under local memory pressure. The pool lock covers the age check and
/// removal, so a racing allocation either gets the heap and clears its age
/// or searches for another one.
pub(crate) fn trim_idle_card_spare() {
    let Some(f) = crate::cardmem::figures() else { return };
    let over_budget = f.used > f.budget;
    if !over_budget && (!crate::cardmem::tight_budget() || f.used < f.target()) {
        return;
    }
    let now = crate::host::now_ms();
    let idle_ms = if over_budget { OVER_BUDGET_IDLE_MS } else { SPARE_IDLE_MS };
    let mut released: Vec<(Kind, Heap)> = Vec::new();
    {
        let mut pools = pools();
        for kind in [Kind::Card, Kind::CardTilesFixed, Kind::Zeroed] {
            for slot in &mut pools[kind as usize].heaps {
                if slot.as_ref().is_some_and(|h| spare_idle_for(h.empty_since, now, idle_ms))
                    && let Some(h) = slot.take()
                {
                    released.push((kind, h));
                    if !over_budget {
                        break;
                    }
                }
            }
        }
    }
    for (kind, h) in released {
        release(kind, Some(h));
    }
}

/// V2.8 `BOGDY_PAGING_SHED` (`crate::residency::take_shed`): every fully
/// empty card heap goes now, whatever its idle age, released outside the
/// pools' lock. How many went and their bytes.
pub(crate) fn shed_empty_card_heaps() -> (usize, u64) {
    let mut released: Vec<(Kind, Heap)> = Vec::new();
    {
        let mut pools = pools();
        for kind in [Kind::Card, Kind::CardTilesFixed, Kind::Zeroed] {
            for slot in &mut pools[kind as usize].heaps {
                if slot.as_ref().is_some_and(Heap::empty)
                    && let Some(h) = slot.take()
                {
                    released.push((kind, h));
                }
            }
        }
    }
    let count = released.len();
    let bytes = released.iter().map(|(_, h)| h.size).sum();
    for (kind, h) in released {
        release(kind, Some(h));
    }
    (count, bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_say_the_slow_heaps_of_the_play_first_and_nothing_when_none_was_slow() {
        let ms = std::time::Duration::from_millis;
        let mut made = BTreeMap::new();
        assert_eq!(slow_text_of(&made), None);
        count_slow(&mut made, "upload buffers", false, ms(300));
        count_slow(&mut made, "ray tracing tiles", true, ms(98));
        count_slow(&mut made, "ray tracing tiles", true, ms(30));
        let said = slow_text_of(&made).unwrap();
        assert!(said.contains("ray tracing tiles 2 in play (128 ms in all, longest 98 ms), 0 before the world; upload"), "{said}");
        assert!(said.contains("upload buffers 0 in play (0 ms in all, longest 0 ms), 1 before the world"), "{said}");
        assert_ne!(slow_name(Kind::Card, true), slow_name(Kind::Card, false));
    }

    /// V2.8 (#269): a released heap is retired as `Fenced`, which `crate::host::retire` knows
    /// as a thing a title list may name (fenced against the lists out in a submission's own
    /// window too: `crate::host`'s tests drive it through the fence), and nothing else is.
    #[test]
    fn a_released_heap_is_known_as_one() {
        assert!(is_released_heap(&Fenced(None)));
        assert!(is_released_heap(&*a_released_heap()));
        assert!(!is_released_heap(&Gone(None)));
        assert!(!is_released_heap(&std::sync::Arc::new(())));
    }

    /// Buffers placed in the card's and shared heaps are marked as read by title lists; the
    /// layer's upload and read-back staging is not.
    #[test]
    fn title_lists_read_the_card_and_shared_heaps_only() {
        for kind in [Kind::Card, Kind::CardTilesFixed, Kind::Zeroed, Kind::Shared] {
            assert!(kind.title_lists_read(), "{kind:?}");
        }
        for kind in [Kind::Upload, Kind::ReadBack] {
            assert!(!kind.title_lists_read(), "{kind:?}");
        }
    }

    #[test]
    fn a_premade_heap_is_made_only_while_it_fits_under_the_target() {
        assert!(premake_room(10 << 30, 14 << 30, 128 << 20));
        assert!(premake_room((14 << 30) - (128 << 20), 14 << 30, 128 << 20));
        assert!(!premake_room((14 << 30) - (64 << 20), 14 << 30, 128 << 20));
        assert!(!premake_room(u64::MAX, 14 << 30, 128 << 20));
    }

    #[test]
    fn deferred_card_releases_stop_at_256_mib_and_under_pressure() {
        use crate::cardmem::Figures;
        let pending = AtomicU64::new(0);
        let f = Figures { budget: 8 << 30, system: 12 << 30, used: 0 };
        assert!(defer_card(128 << 20, &pending, Some(f)));
        assert!(defer_card(128 << 20, &pending, None));
        assert!(!defer_card(1, &pending, Some(f)));
        assert!(!defer_card(u64::MAX, &pending, None));
        pending.store(0, Ordering::Relaxed);
        assert!(!defer_card(1, &pending, Some(Figures { used: f.target(), ..f })));
        assert_eq!(pending.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn heap_names_distinguish_kinds_and_reused_slots() {
        let mut generations = std::collections::HashSet::new();
        for (kind, label, size) in [
            (Kind::Card, "Card", HEAP),
            (Kind::Upload, "Upload", HEAP),
            (Kind::ReadBack, "ReadBack", HEAP),
            (Kind::Shared, "Shared", HEAP),
            (Kind::CardTilesFixed, "CardTilesFixed", FIXED_TILE_HEAP),
            (Kind::Zeroed, "Zeroed", ZEROED_HEAP),
            (Kind::Card, "Card", HEAP), // A replacement in the same slot.
        ] {
            let name = heap_name(kind, size);
            let (prefix, rest) = name.split_once(" gen=").unwrap();
            assert_eq!(prefix, format!("placed buffer heap {label}"));
            // The release's diagnostics name the kind as the heap's name does.
            assert_eq!(kind_name(kind), label);
            let (generation, bytes) = rest.split_once(" bytes=").unwrap();
            assert_eq!(bytes.parse::<u64>().unwrap(), size);
            assert!(generations.insert(generation.parse::<u64>().unwrap()));
        }
    }

    #[test]
    fn upload_growth_does_not_gate_other_heap_kinds_or_uncoordinated_requests() {
        let result = take_or_grow(Kind::Upload, true, || None, || {
            // Simulate a driver callback while the upload heap is being created.
            assert_eq!(take_or_grow(Kind::Upload, true, || None, || Some(0)), None);
            assert_eq!(take_or_grow(Kind::Upload, false, || None, || Some(1)), Some(1));
            for kind in [Kind::ReadBack, Kind::Card, Kind::Shared, Kind::CardTilesFixed, Kind::Zeroed] {
                assert_eq!(take_or_grow(kind, true, || None, || Some(2)), Some(2));
            }
            Some(3)
        });
        assert_eq!(result, Some(3));
    }

    #[test]
    fn should_count_live_bytes_and_empty_spares_when_heaps_are_summed() {
        let mb = |n: u64| n << 20;
        let o = occupancy_of([(mb(128), mb(128)), (mb(128), mb(28)), (mb(64), 0)].into_iter());
        assert_eq!(o, Occupancy { heaps: 3, bytes: mb(320), taken: mb(164), empty: 1, empty_bytes: mb(128) });
        assert_eq!(occupancy_of(std::iter::empty()), Occupancy::default());
    }

    #[test]
    fn transient_memory_pressure_does_not_disable_a_pool_for_the_session() {
        let oom = Some(HRESULT(crate::object::E_OUTOFMEMORY));
        let cooling = Growth::Ready.failed(oom, 100);
        assert!(!cooling.allowed(1099));
        assert!(cooling.allowed(1100));
        let unsupported = cooling.failed(None, 1100);
        assert!(!unsupported.allowed(u64::MAX));
        assert_eq!(unsupported.failed(oom, 1200), Growth::Unsupported);
    }

    #[test]
    fn upload_bursts_hold_spares_only_while_useful() {
        assert!(!trim_upload(3, 0, Some(20), UPLOAD_IDLE_MS + 19, false));
        assert!(trim_upload(3, 0, Some(20), UPLOAD_IDLE_MS + 20, false));
        assert!(!trim_upload(2, 0, Some(20), UPLOAD_IDLE_MS + 20, false));
        assert!(trim_upload(1, 0, Some(20), 20, true));
    }

    #[test]
    fn premade_upload_heaps_are_kept_from_the_idle_trim_but_not_from_pressure() {
        let late = UPLOAD_IDLE_MS + 20;
        // Two premade (or none): the two spares of always.
        assert!(trim_upload(3, 2, Some(20), late, false));
        // Four premade: four empty heaps stay, the fifth goes.
        assert!(!trim_upload(4, 4, Some(20), late, false));
        assert!(trim_upload(5, 4, Some(20), late, false));
        // Memory pressure still releases them all.
        assert!(trim_upload(4, 4, Some(20), 20, true));
    }

    #[test]
    fn zeroed_buffers_are_small_unprioritised_and_zero_sized_heaps_hold_them() {
        assert!(zeroed_fits(64 << 10, false));
        assert!(zeroed_fits(ZEROED_MOST, false));
        assert!(!zeroed_fits(ZEROED_MOST + STEP, false));
        assert!(!zeroed_fits(64 << 10, true));
        assert!(ZEROED_HEAP >= ZEROED_MOST && ZEROED_HEAP.is_multiple_of(STEP));
        assert!(Kind::Zeroed.on_card());
        assert!(matches!(Kind::Zeroed.place(), crate::hostmem::Place::Card));
        assert_eq!(heap_size_of(Kind::Zeroed), ZEROED_HEAP);
    }

    #[test]
    fn spare_heaps_go_after_five_seconds_only_on_a_small_card_unless_told() {
        assert_eq!(spare_secs_for(None, true), 5);
        assert_eq!(spare_secs_for(None, false), 0);
        assert_eq!(spare_secs_for(Some("0"), true), 0);
        assert_eq!(spare_secs_for(Some(" 12 "), false), 12);
        assert_eq!(spare_secs_for(Some("x"), true), 5);
    }

    #[test]
    fn trim_requires_a_continuously_empty_spare() {
        assert!(!spare_idle(None, 20_000));
        assert!(!spare_idle(Some(1_000), 999));
        assert!(!spare_idle(Some(1_000), 1_000 + SPARE_IDLE_MS - 1));
        assert!(spare_idle(Some(1_000), 1_000 + SPARE_IDLE_MS));
        assert!(!spare_idle(Some(6_001), 6_001));
        assert!(!spare_idle_for(Some(1_000), 1_000 + OVER_BUDGET_IDLE_MS - 1, OVER_BUDGET_IDLE_MS));
        assert!(spare_idle_for(Some(1_000), 1_000 + OVER_BUDGET_IDLE_MS, OVER_BUDGET_IDLE_MS));
    }

    #[test]
    fn fixed_chunks_have_small_card_heaps_of_their_own() {
        assert!(Kind::CardTilesFixed.on_card() && Kind::Card.on_card());
        assert!(!Kind::Upload.on_card() && !Kind::ReadBack.on_card() && !Kind::Shared.on_card());
        assert!(matches!(Kind::CardTilesFixed.place(), crate::hostmem::Place::Card));
        assert_eq!(Kind::Zeroed as usize, KINDS - 1);
        assert_eq!(heap_size_of(Kind::CardTilesFixed), FIXED_TILE_HEAP);
        assert_eq!(selected_heap_size(Kind::Card, heap_size, None), heap_size());
        // (upstream #5691: HEAP on a large card, SMALL_CARD_HEAP under 10 GiB.)
        assert!(heap_size() == HEAP || heap_size() == SMALL_CARD_HEAP);
        // The fixed chunks (a structure's 64 KiB tile, the positions' pool's 1 MiB) fit,
        // several of the largest to a heap.
        assert!(FIXED_TILE_HEAP < HEAP && FIXED_TILE_HEAP.is_multiple_of(STEP));
        assert!(FIXED_TILE_HEAP >= 4 * (1 << 20));
        assert_eq!(fixed_kind(Kind::Card, crate::hostmem::Pool::RayTracing, 1 << 20), Kind::CardTilesFixed);
        assert_eq!(fixed_kind(Kind::Card, crate::hostmem::Pool::RayTracing, 64 << 10), Kind::CardTilesFixed);
        // Geometry's chunks keep the card's buffer heaps (they are not fixed upstream either),
        // and so does anything larger than a fixed heap.
        assert_eq!(fixed_kind(Kind::Card, crate::hostmem::Pool::Geometry, 4 << 20), Kind::Card);
        assert_eq!(fixed_kind(Kind::Card, crate::hostmem::Pool::RayTracing, 8 << 20), Kind::Card);
        assert_eq!(fixed_kind(Kind::Upload, crate::hostmem::Pool::RayTracing, 1 << 20), Kind::Upload);
    }

    #[test]
    fn buffer_heap_override_preserves_placement_and_other_pools() {
        for automatic in [heap_size_for(0), heap_size_for(6 << 30), heap_size_for(12 << 30)] {
            for (raw, mb) in [(" 32 ", 32), ("64", 64), ("128", 128)] {
                let card = card_heap_override(raw);
                assert_eq!(card, Some(mb << 20));
                let size = selected_heap_size(Kind::Card, || panic!("no adapter query needed"), card);
                assert_eq!(size, mb << 20);
                assert!(size >= MOST && size.is_multiple_of(STEP));
                assert_eq!(selected_heap_size(Kind::CardTilesFixed, || unreachable!(), card), FIXED_TILE_HEAP);
                for kind in [Kind::Upload, Kind::ReadBack, Kind::Shared] {
                    assert_eq!(selected_heap_size(kind, || automatic, card), automatic);
                }
            }
        }
        assert_eq!(card_heap_override("32"), Some(MOST));
    }

    #[test]
    #[ignore = "requires a D3D12 device and a fresh process for the global heap pool"]
    fn card_heap_places_largest_buffer_and_reuses_its_space() {
        use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: create the default device with a live output slot.
        unsafe { D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device) }.expect("D3D12 device");
        let device = device.expect("device");
        let place = |bytes| {
            buffer(
                &device, Kind::Card, crate::hostmem::Pool::Geometry, bytes,
                D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_FLAG_NONE,
            )
        };
        let snapshot = || {
            let pools = pools();
            let mut heaps = pools[Kind::Card as usize].heaps.iter().flatten();
            let h = heaps.next().expect("one card heap");
            assert!(heaps.next().is_none());
            (h.heap.clone(), h.size, h.free_bytes, h.free.clone())
        };
        let size = heap_size_of(Kind::Card);
        eprintln!("card heap {} MiB, placement {} MiB", size >> 20, MOST >> 20);
        assert!(place(MOST + 1).is_none());
        let first = place(MOST).expect("largest placed buffer");
        let occupied = snapshot();
        assert_eq!((occupied.1, occupied.2), (size, size - MOST));
        if size == MOST {
            assert!(occupied.3.is_empty());
        }
        drop(first);
        let free = snapshot();
        assert_eq!(free.2, size);
        assert_eq!(free.3, BTreeMap::from([(0, size)]));
        let second = place(MOST).expect("reuse");
        assert_eq!(snapshot(), occupied);
        drop(second);
        assert_eq!(snapshot(), free);
    }

    #[test]
    fn unsafe_or_invalid_buffer_heap_sizes_keep_automatic_sizing() {
        for raw in ["", "0", "16", "31", "33", "129", "-32", "32MB", "18446744073709551616"] {
            let card = card_heap_override(raw);
            assert_eq!(card, None);
            for dedicated in [0, 6 << 30, 12 << 30] {
                let auto = heap_size_for(dedicated);
                assert_eq!(selected_heap_size(Kind::Card, || auto, card), auto);
            }
        }
    }

    #[test]
    fn small_cards_get_smaller_buffer_heaps_that_still_hold_the_largest_buffer() {
        // (upstream PR #5691.)
        assert_eq!(heap_size_for(6 << 30), SMALL_CARD_HEAP);
        assert_eq!(heap_size_for(12 << 30), HEAP);
        assert_eq!(heap_size_for(0), HEAP);
        assert!(SMALL_CARD_HEAP >= 2 * MOST);
        assert_eq!(SMALL_CARD_HEAP % STEP, 0);
    }

    #[test]
    fn should_release_empty_heaps_only_on_amd_when_asked_for_1_to_600_seconds() {
        assert_eq!(parse_empty_release(true, None), 0);
        assert_eq!(parse_empty_release(true, Some("")), 0);
        assert_eq!(parse_empty_release(true, Some("0")), 0);
        assert_eq!(parse_empty_release(true, Some("601")), 0);
        assert_eq!(parse_empty_release(true, Some("x")), 0);
        assert_eq!(parse_empty_release(true, Some("-5")), 0);
        assert_eq!(parse_empty_release(true, Some(" 20 ")), 20_000);
        assert_eq!(parse_empty_release(true, Some("600")), 600_000);
        // Another card, or the card not known: never.
        assert_eq!(parse_empty_release(false, Some("20")), 0);
        // The test process sets no switch and has no host: off.
        assert_eq!(empty_release_ms(), 0);
        assert!(empty_release_text().is_none());
    }

    #[test]
    fn should_release_only_heaps_that_stayed_empty_for_the_whole_hold() {
        let heaps = [(true, Some(1_000)), (false, Some(1_000)), (true, Some(25_000)), (true, None), (true, Some(0))];
        assert_eq!(empty_to_release(heaps.into_iter(), 21_000, 20_000), vec![0, 4]);
        assert_eq!(empty_to_release(heaps.into_iter(), 20_999, 20_000), vec![4]);
        assert!(empty_to_release(std::iter::empty(), 21_000, 20_000).is_empty());
    }

    #[test]
    fn should_double_the_hold_when_a_heap_is_made_again_soon_after_a_release_and_halve_it_when_it_holds() {
        let base = 20_000;
        let window = Rehold::window(base);
        assert_eq!(window, 20_000);
        assert_eq!(Rehold::window(1_000), REMADE_WITHIN_LEAST_MS);
        let mut r = Rehold::NEW;
        assert_eq!(r.hold(base), base);
        // A heap made with no release watched changes nothing.
        assert!(!r.made(5_000, window));
        assert_eq!(r, Rehold::NEW);
        // Released, then made again within the window: twice as long, up to eight times.
        for (i, expected) in [2, 4, 8, 8].into_iter().enumerate() {
            let at = 100_000 * (i as u64 + 1);
            r.released(at);
            assert!(r.made(at + window - 1, window));
            assert_eq!(r.hold(base), base * expected);
            assert_eq!(r.released_at, None);
        }
        // A release that stands the window halves it at the next look, once.
        r.released(1_000_000);
        r.settle(1_000_000 + window - 1, window);
        assert_eq!(r.hold(base), base * 8);
        r.settle(1_000_000 + window, window);
        assert_eq!(r.hold(base), base * 4);
        r.settle(2_000_000, window);
        assert_eq!(r.hold(base), base * 4);
        // A heap made after the window without a look between: halves as well, not counted.
        r.released(3_000_000);
        assert!(!r.made(3_000_000 + window, window));
        assert_eq!(r.hold(base), base * 2);
        // Never under the base.
        for _ in 0..5 {
            r.released(0);
            r.settle(u64::MAX, window);
        }
        assert_eq!(r.hold(base), base);
        assert_eq!(Rehold { released_at: None, shift: REHOLD_MOST_SHIFT }.hold(u64::MAX), u64::MAX);
    }

    #[test]
    fn should_say_what_the_empty_heap_release_did_when_the_run_ends() {
        let text = empty_release_text_of(20_000, [3, 3 * (128 << 20) + (16 << 20), 1, 2], Some([40, 20]));
        assert_eq!(
            text,
            "empty card heaps released by BOGDY_EMPTY_HEAP_RELEASE_S=20: 3 (400 MB), 1 of them with the card at its \
             target; heaps made again for a buffer soon after a release 2; the wait now card 40 s, zeroed 20 s"
        );
        assert!(empty_release_text_of(20_000, [0; 4], None).ends_with("the wait now not read (the pools' lock was held)"));
        // The ray tracing tiles' heaps are not the switch's.
        assert!(!EMPTY_RELEASE_KINDS.contains(&Kind::CardTilesFixed));
        assert!(EMPTY_RELEASE_KINDS.iter().all(|k| k.on_card()));
    }

    #[test]
    fn should_make_card_heaps_ahead_only_on_amd_when_asked_for() {
        for raw in ["1", "on", " ON ", "true", "yes"] {
            assert!(parse_card_ahead(true, Some(raw)), "{raw:?}");
        }
        for raw in [None, Some(""), Some("0"), Some("off"), Some("2")] {
            assert!(!parse_card_ahead(true, raw), "{raw:?}");
        }
        assert!(!parse_card_ahead(false, Some("1")));
        // The test process sets no switch and has no host: off.
        assert!(!card_ahead_on());
        assert!(card_ahead_text().is_none());
    }

    #[test]
    fn should_want_a_heap_ahead_only_when_no_room_for_two_of_the_largest_buffers_is_left() {
        let mb = |n: u64| n << 20;
        assert!(needs_ahead_of(true, false, std::iter::empty()));
        assert!(needs_ahead_of(true, false, [mb(31), mb(20), mb(32)].into_iter()));
        assert!(!needs_ahead_of(true, false, [mb(32), mb(32)].into_iter()));
        assert!(!needs_ahead_of(true, false, [mb(64)].into_iter()));
        // An empty heap is the spare already; a pool that may not grow makes none.
        assert!(!needs_ahead_of(true, true, std::iter::empty()));
        assert!(!needs_ahead_of(false, false, std::iter::empty()));
    }

    #[test]
    fn should_keep_the_spare_made_ahead_unless_other_empty_heaps_go_with_it() {
        let mut going = vec![2];
        keep_one_empty(&mut going, 1);
        assert!(going.is_empty(), "the only empty heap stays");
        let mut going = vec![2, 5];
        keep_one_empty(&mut going, 3);
        assert_eq!(going, vec![2, 5], "a third empty heap stays anyway");
        let mut going = vec![2, 5];
        keep_one_empty(&mut going, 2);
        assert_eq!(going, vec![2]);
        let mut going = Vec::new();
        keep_one_empty(&mut going, 0);
        assert!(going.is_empty());
    }

    #[test]
    fn should_count_a_take_that_finds_room_after_waiting_for_the_growth_lock() {
        let before = ROOM_ON_RECHECK.load(Ordering::Relaxed);
        let looks = std::cell::Cell::new(0);
        // No room at the first look, room at the second (another thread's heap).
        let found = take_or_grow(Kind::Card, true, || { looks.set(looks.get() + 1); (looks.get() == 2).then_some(Some(7)) }, || {
            panic!("no heap is made when the second look finds room")
        });
        assert_eq!(found, Some(7));
        assert!(ROOM_ON_RECHECK.load(Ordering::Relaxed) > before);
        // A refusal at the second look is still a refusal, not counted as room.
        let looks = std::cell::Cell::new(0);
        let refused = take_or_grow(Kind::Card, true, || { looks.set(looks.get() + 1); (looks.get() == 2).then_some(None::<u32>) }, || Some(9));
        assert_eq!(refused, None);
        // No room at either look: made, as before.
        assert_eq!(take_or_grow(Kind::Card, true, || None, || Some(3)), Some(3));
        assert_eq!(
            recheck_text_of(5),
            "buffer takes that found room after waiting for another heap's creation (BOGDY_HEAP_GROW_ONE): 5"
        );
    }

    #[test]
    fn should_say_what_was_made_ahead_when_the_run_ends() {
        assert_eq!(
            card_ahead_text_of([4, 2, 0]),
            "card buffer heaps made ahead on their own thread (BOGDY_CARD_HEAP_AHEAD): 4, not made for want of room \
             under the target 2, refused by the driver 0"
        );
    }
}

/// The piece a placed buffer lies in, given back when the host destroys the
/// buffer: private data of the buffer, a minimal COM object (its first
/// field the table of `IUnknown`'s three methods). Its bytes are counted in
/// `pool` (`crate::hostmem`) while it is taken.
#[repr(C)]
struct Piece {
    methods: &'static Methods,
    refs: AtomicU32,
    pool: crate::hostmem::Pool,
    kind: Kind,
    heap: usize,
    at: u64,
    len: u64,
    /// Bytes the 64 KiB rounding added to the buffer's size ([`PAD_LIVE`]).
    pad: u64,
}

#[repr(C)]
struct Methods {
    query: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
}

static METHODS: Methods = Methods { query: Piece::query, add_ref: Piece::add_ref, release: Piece::release };

/// The key of a [`Piece`] in a buffer's private data.
const KEY: GUID = GUID::from_u128(0x8f3a_2c51_6d0b_4e7a_9c14_5b2e_71d8_a6f3);

/// V2.8 (#269): the key of the one byte a buffer placed in a heap a title
/// list reads ([`Kind::title_lists_read`]) carries ([`title_lists_read`]).
const TITLE_READS_KEY: GUID = GUID::from_u128(0x3c7e_91a4_0b2d_4f68_8e15_d4a9_62c0_7b31);

/// V2.8 (#269): whether host buffer `resource` was placed in a heap of ours
/// that a title list reads (the card's, shared system memory: indirect
/// arguments, ray tracing's structures, host copies shaders read). A title
/// list may name such a buffer by its address without holding it, so
/// `crate::host::retire` fences it against the title lists out even in a
/// submission's own window. A size query only: no data is copied and no
/// reference is taken.
pub(crate) fn title_lists_read(resource: &ID3D12Resource) -> bool {
    use windows::Win32::Graphics::Dxgi::DXGI_ERROR_MORE_DATA;
    let mut size = 0u32;
    // SAFETY: a plain query on a live object; no data is asked for, only its size.
    let asked = unsafe { resource.GetPrivateData(&TITLE_READS_KEY, &mut size, None) };
    size != 0 && asked.map_or_else(|e| e.code() == DXGI_ERROR_MORE_DATA, |()| true)
}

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
        unsafe { &*this.cast::<Piece>() }.refs.fetch_add(1, Ordering::Relaxed) + 1
    }

    unsafe extern "system" fn release(this: *mut c_void) -> u32 {
        // SAFETY: a live `Piece`.
        let left = unsafe { &*this.cast::<Piece>() }.refs.fetch_sub(1, Ordering::AcqRel) - 1;
        if left == 0 {
            // SAFETY: the last reference: made by `Box::into_raw` in `buffer`.
            let piece = unsafe { Box::from_raw(this.cast::<Piece>()) };
            crate::hostmem::piece_back(piece.pool, piece.kind.place(), piece.len);
            PAD_LIVE[piece.kind as usize].fetch_sub(piece.pad, Ordering::Relaxed);
            give(piece.kind, piece.heap, piece.at, piece.len);
        }
        left
    }
}

/// A buffer of `size` bytes of `kind` for `pool`, placed in a heap of ours,
/// starting in `state` with `flags`; `None` where it is too large for one
/// or no heap can be made (the caller makes a committed one, as before).
/// Its bytes are not zeroed.
#[track_caller]
pub(crate) fn buffer(
    device: &ID3D12Device,
    kind: Kind,
    pool: crate::hostmem::Pool,
    size: u64,
    state: D3D12_RESOURCE_STATES,
    flags: D3D12_RESOURCE_FLAGS,
) -> Option<ID3D12Resource> {
    let len = size.max(1).next_multiple_of(STEP);
    if len > MOST {
        return None;
    }
    let (heap, number, at) = take(device, kind, len)?;
    place_in(device, kind, pool, size, len, heap, number, at, state, flags)
}

/// Places a buffer of `size` in the piece `at`, `len` long, of heap `number`
/// of `kind`, with its [`Piece`]; the piece is given back where it cannot be.
#[allow(clippy::too_many_arguments)]
fn place_in(
    device: &ID3D12Device,
    kind: Kind,
    pool: crate::hostmem::Pool,
    size: u64,
    len: u64,
    heap: ID3D12Heap,
    number: usize,
    at: u64,
    state: D3D12_RESOURCE_STATES,
    flags: D3D12_RESOURCE_FLAGS,
) -> Option<ID3D12Resource> {
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: size.max(1),
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: flags,
        ..Default::default()
    };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: a heap of ours and a piece of it nothing else lies in.
    let placed = unsafe { device.CreatePlacedResource(&heap, at, &desc, state, None, &mut made) };
    let Some(buffer) = placed.as_ref().ok().and(made) else {
        give(kind, number, at, len);
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            tracing::warn!(
                error = ?placed.err(),
                size,
                kind = kind as usize,
                "a buffer could not be placed in a heap of ours: committed instead (said once)"
            );
        });
        return None;
    };
    let pad = len.saturating_sub(size.max(1));
    let piece = Box::into_raw(Box::new(Piece {
        methods: &METHODS,
        refs: AtomicU32::new(1),
        pool,
        kind,
        heap: number,
        at,
        len,
        pad,
    }));
    let live = PAD_LIVE[kind as usize].fetch_add(pad, Ordering::Relaxed) + pad;
    PAD_PEAK[kind as usize].fetch_max(live, Ordering::Relaxed);
    // SAFETY: a COM object of ours, its first field its method table; the
    // `IUnknown` made here owns the reference it was made with.
    let unknown = unsafe { IUnknown::from_raw(piece.cast()) };
    // SAFETY: a plain call on a live buffer; the host takes a reference of
    // its own, and releases it when it destroys the buffer.
    if unsafe { buffer.SetPrivateDataInterface(&KEY, &unknown) }.is_err() {
        // The piece is given back when `unknown` goes, right here: keep it
        // out of the heap instead, so that nothing else is placed in it
        // while this buffer lives.
        std::mem::forget(unknown);
        COUNT[2].fetch_add(1, Ordering::Relaxed);
    }
    if kind.title_lists_read() {
        // V2.8 (#269): marked, for `crate::host::retire` ([`title_lists_read`]).
        // SAFETY: a plain call on a live buffer; one byte of ours, copied.
        let _ = unsafe { buffer.SetPrivateData(&TITLE_READS_KEY, 1, Some(std::ptr::from_ref(&1u8).cast())) };
    }
    // Counted while taken; a lost piece stays counted, as it stays taken.
    crate::hostmem::piece(pool, kind.place(), len);
    COUNT[0].fetch_add(1, Ordering::Relaxed);
    Some(buffer)
}

/// A heap's size for [`Kind::Zeroed`]: small, as its pieces are at most
/// [`ZEROED_MOST`] and many live long, so one left in a heap holds little.
const ZEROED_HEAP: u64 = 16 << 20;

/// The sizes [`zeroed_buffer`] takes: on an RDNA card the driver gives a
/// committed buffer of over 60 and up to 256 KiB 256 KiB of the card's
/// memory, and one up to 512 KiB 512; placed, it takes its size on 64 KiB.
/// Larger ones cost their size committed.
const ZEROED_MOST: u64 = 512 << 10;

/// A buffer over the whole of `heap` (a GPU upload heap), mapped for
/// writing: what [`Kind::Zeroed`] pieces are cleared through.
fn span_of(device: &ID3D12Device, heap: &ID3D12Heap, size: u64) -> Option<(ID3D12Resource, *mut u8)> {
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: size,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        ..Default::default()
    };
    let mut made: Option<ID3D12Resource> = None;
    let mut data = std::ptr::null_mut();
    // SAFETY: a heap of ours; the buffer is only mapped, never used on the card.
    unsafe {
        device.CreatePlacedResource(heap, 0, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut made).ok()?;
        let span = made?;
        // An empty read range: the CPU only writes through it.
        span.Map(0, Some(&D3D12_RANGE { Begin: 0, End: 0 }), Some(&mut data)).ok()?;
        (!data.is_null()).then_some((span, data.cast()))
    }
}

/// Whether a buffer of `len` bytes (whole 64 KiB) of a pool that keeps a
/// residency priority only committed (`prio`) is placed in a zeroed heap:
/// not where it would lose that priority.
fn zeroed_fits(len: u64, prioritised: bool) -> bool {
    len <= ZEROED_MOST && !prioritised
}

/// Whether [`zeroed_buffer`] places (`BOGDY_ZEROED_HEAPS`): on by itself on
/// an AMD card of 8 GiB or less, `1` on any AMD card, `0`/`off` never;
/// and the host has GPU upload heaps.
fn zeroed_on(host: &crate::host::Host) -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let asked = crate::perf_flags::env_small_card(&ON, "BOGDY_ZEROED_HEAPS", "buffers of 64 to 512 KiB that start zeroed placed in GPU upload heaps");
    asked && host.is_amd() && host.card_mapped_supported()
}

/// A buffer of `size` bytes in the card's memory for `pool`, unordered
/// access, starting in the common state and zeroed as a committed one is:
/// placed in a [`Kind::Zeroed`] heap, its piece cleared through the heap's
/// mapping before it is placed. `None` outside [`ZEROED_MOST`], where the
/// switch is off, or where no heap can be made (the caller makes a committed
/// one). Its piece was a buffer's that the host destroyed, so no submission
/// uses it; a later one sees the cleared bytes (`ExecuteCommandLists` orders
/// what the CPU wrote before it). The same image as the committed buffer: only
/// the 256 KiB alignment of a committed one is saved.
#[track_caller]
pub(crate) fn zeroed_buffer(host: &crate::host::Host, pool: crate::hostmem::Pool, size: u64) -> Option<ID3D12Resource> {
    let len = size.max(1).next_multiple_of(STEP);
    if !zeroed_fits(len, crate::prio::wants(pool)) || !zeroed_on(host) {
        return None;
    }
    let device = &host.device;
    let (heap, number, at) = take(device, Kind::Zeroed, len)?;
    let data = {
        let pools = pools();
        pools[Kind::Zeroed as usize].heaps.get(number).and_then(Option::as_ref).and_then(|h| h.span.as_ref()).map(|&(_, d)| d)
    };
    let Some(data) = data else {
        give(Kind::Zeroed, number, at, len);
        return None;
    };
    // SAFETY: the piece's bytes in the heap's mapping, ours alone now.
    unsafe { std::ptr::write_bytes(data.add(at as usize), 0, len as usize) };
    // The write-combined stores done before the buffer is handed out.
    std::sync::atomic::fence(Ordering::SeqCst);
    place_in(device, Kind::Zeroed, pool, size, len, heap, number, at, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)
}

/// How long an empty heap may stay empty before `second` releases it
/// (`BOGDY_HEAP_SPARE_SECS`; 0: not, as before). On a small AMD card
/// 5 s by itself: the spare of each kind then does not hold card memory the
/// streamed textures could use.
fn spare_secs() -> u64 {
    static SECS: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *SECS.get_or_init(|| {
        let value = std::env::var("BOGDY_HEAP_SPARE_SECS").ok();
        spare_secs_for(value.as_deref(), crate::perf_flags::small_amd_host())
    })
}

fn spare_secs_for(value: Option<&str>, small: bool) -> u64 {
    match value.and_then(|v| v.trim().parse::<u64>().ok()) {
        Some(secs) => secs,
        None if small => 5,
        None => 0,
    }
}

/// Releases the card heaps (every on-card kind) that have stayed completely
/// empty for [`spare_secs`]. The pool lock covers the age check and the
/// removal, so a racing take either gets the heap and clears its age or
/// looks for another.
fn trim_spare_secs() {
    if crate::host::host().is_none() {
        return;
    }
    let secs = spare_secs();
    if secs == 0 {
        return;
    }
    let now = crate::host::now_ms();
    let mut released: Vec<(Kind, Heap)> = Vec::new();
    // V2.7: with `BOGDY_EMPTY_HEAP_RELEASE_S` on, its own rule (with the hold
    // that grows when heaps are made again) releases the card and zeroed
    // heaps; this one keeps the ray tracing tiles' heaps only.
    let owned_by_release = empty_release_ms() != 0;
    // `BOGDY_CARD_HEAP_AHEAD`: the card heap made ahead (one empty card heap)
    // is not let go by age here either (it would be made again at once); the
    // other empty card heaps go by age as without it, and the pressure trims
    // still take the spare too.
    let ahead = card_ahead_on();
    {
        let mut pools = pools();
        for kind in [Kind::Card, Kind::CardTilesFixed, Kind::Zeroed] {
            if owned_by_release && EMPTY_RELEASE_KINDS.contains(&kind) {
                continue;
            }
            let heaps = &mut pools[kind as usize].heaps;
            let mut going: Vec<usize> = heaps
                .iter()
                .enumerate()
                .filter(|(_, slot)| {
                    slot.as_ref().is_some_and(|h| h.empty() && spare_idle_for(h.empty_since, now, secs * 1000))
                })
                .map(|(i, _)| i)
                .collect();
            if ahead && kind == Kind::Card {
                let empties = heaps.iter().flatten().filter(|h| h.empty()).count();
                keep_one_empty(&mut going, empties);
            }
            released.extend(going.into_iter().filter_map(|i| Some((kind, heaps[i].take()?))));
        }
    }
    for (kind, h) in released {
        retire_returned(kind, Some(h));
    }
}

// ---------------------------------------------------------------------------
// V2.7 `BOGDY_EMPTY_HEAP_RELEASE_S` (AMD card only, off by default).
//
// A card heap whose every piece is free is released at once unless it is its
// kind's only empty one: that spare stays so that the buffers a frame makes
// and lets go do not make and release a heap at the boundary ("Heaps go
// back"). On a 16 GB card nothing else lets that spare go (the idle trims act
// on small or over-budget cards only), so a card buffer heap of 128 MiB (and
// a zeroed one of 16 MiB where those are on) stays empty for the run. The
// switch releases them once they have stayed empty `<secs>` seconds, or one
// second with the card's use at or over the layer's target; each time a
// buffer has a heap of the kind made for it soon after such a release, the
// next one waits twice as long (up to eight times), and a release that holds
// halves it again ([`Rehold`]). The ray tracing tiles' 4 MiB heaps are left
// as they are (their spares were named by the V2.6 hang report). Only empty
// heaps go: no buffer, texture or level of detail changes.

/// The kinds the switch releases.
const EMPTY_RELEASE_KINDS: [Kind; 2] = [Kind::Card, Kind::Zeroed];
/// The emptiness asked with the card's use at or over the target (before
/// [`Rehold`]'s doubling): one second, so that a heap a frame empties and the
/// next takes again is not released between them.
const PRESSED_HOLD_MS: u64 = 1_000;
/// The least time after a release within which a heap made again for a buffer
/// counts as made again for it ([`Rehold::window`]).
const REMADE_WITHIN_LEAST_MS: u64 = 10_000;
/// The most doublings of the hold.
const REHOLD_MOST_SHIFT: u32 = 3;

/// [`EMPTY_RELEASE`]'s fields: heaps released, their bytes, those released
/// with the card's use at or over the target, and heaps made for a buffer
/// within [`Rehold::window`] of a release of their kind.
const EMPTY_RELEASED: usize = 0;
const EMPTY_RELEASED_BYTES: usize = 1;
const EMPTY_PRESSED: usize = 2;
const EMPTY_REMADE: usize = 3;
/// Since the start, for the closing line and the line every ten seconds.
static EMPTY_RELEASE: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// The hold of one kind: when the switch last released a heap of it (while
/// that release is watched) and how many times the hold has doubled.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Rehold {
    released_at: Option<u64>,
    shift: u32,
}

impl Rehold {
    const NEW: Rehold = Rehold { released_at: None, shift: 0 };

    /// How long an empty heap waits, for a base of `base_ms`.
    fn hold(self, base_ms: u64) -> u64 {
        base_ms.saturating_mul(1 << self.shift)
    }

    /// The time after a release within which a heap made again counts.
    fn window(base_ms: u64) -> u64 {
        base_ms.max(REMADE_WITHIN_LEAST_MS)
    }

    /// The switch released a heap of the kind at `now`.
    fn released(&mut self, now: u64) {
        self.released_at = Some(now);
    }

    /// A buffer had a heap of the kind made for it at `now`: true (and the
    /// hold doubles) if that is within `window` of the watched release.
    fn made(&mut self, now: u64, window: u64) -> bool {
        match self.released_at.take() {
            Some(at) if now.saturating_sub(at) < window => {
                self.shift = (self.shift + 1).min(REHOLD_MOST_SHIFT);
                true
            }
            Some(_) => {
                self.shift = self.shift.saturating_sub(1);
                false
            }
            None => false,
        }
    }

    /// At each look: a release that stood `window` with no heap made again
    /// halves the hold.
    fn settle(&mut self, now: u64, window: u64) {
        if self.released_at.is_some_and(|at| now.saturating_sub(at) >= window) {
            self.released_at = None;
            self.shift = self.shift.saturating_sub(1);
        }
    }
}

/// `BOGDY_EMPTY_HEAP_RELEASE_S`'s rule: on an AMD card, 1 to 600 seconds (in
/// milliseconds); anything else, unset or another card: 0 (off).
fn parse_empty_release(amd: bool, raw: Option<&str>) -> u64 {
    if !amd {
        return 0;
    }
    raw.and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|s| (1..=600).contains(s))
        .map_or(0, |s| s * 1000)
}

/// The switch's base hold in milliseconds; 0: off. Read once the host is known.
fn empty_release_ms() -> u64 {
    static MS: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    if let Some(&ms) = MS.get() {
        return ms;
    }
    let Some(host) = crate::host::host() else { return 0 };
    *MS.get_or_init(|| {
        let raw = bogdy_core::switches::var("BOGDY_EMPTY_HEAP_RELEASE_S");
        let ms = parse_empty_release(host.is_amd(), raw.as_deref());
        match (ms, raw.as_deref().map(str::trim).filter(|v| !v.is_empty())) {
            (0, Some(value)) => tracing::warn!(
                value,
                "memory: BOGDY_EMPTY_HEAP_RELEASE_S takes 1 to 600 seconds on an AMD card; the empty card heaps stay \
                 as before"
            ),
            (0, None) => {}
            (ms, _) => tracing::info!(
                secs = ms / 1000,
                "memory: empty card buffer heaps are released after {} s empty (1 s with the card at its target), \
                 the wait doubling when heaps are made again soon after (BOGDY_EMPTY_HEAP_RELEASE_S, opt-in)",
                ms / 1000
            ),
        }
        ms
    })
}

/// Which empty heaps of a kind go at `now`: their numbers, given each heap's
/// (empty, empty since) by number and the hold.
fn empty_to_release(heaps: impl Iterator<Item = (bool, Option<u64>)>, now: u64, hold: u64) -> Vec<usize> {
    heaps
        .enumerate()
        .filter(|&(_, (empty, since))| empty && spare_idle_for(since, now, hold))
        .map(|(i, _)| i)
        .collect()
}

/// The switch's look, once a second ([`second`]): releases the empty card and
/// zeroed heaps that have waited their hold, once the world has been seen
/// drawing (the loading's bursts and `BOGDY_PREMAKE_HEAPS`' heaps are left).
fn trim_empty_release() {
    let base = empty_release_ms();
    if base == 0 || WORLD_AT.get().is_none() {
        return;
    }
    let now = crate::host::now_ms();
    // Read before the pools' lock (it takes the card's figures' own).
    let pressed = crate::cardmem::figures().is_some_and(|f| f.budget != 0 && f.used >= f.target());
    let ahead = card_ahead_on();
    let window = Rehold::window(base);
    let mut released: Vec<(Kind, Heap)> = Vec::new();
    {
        let mut pools = pools();
        for kind in EMPTY_RELEASE_KINDS {
            let pool = &mut pools[kind as usize];
            pool.rehold.settle(now, window);
            let hold = pool.rehold.hold(if pressed { PRESSED_HOLD_MS.min(base) } else { base });
            let states = pool.heaps.iter().map(|h| h.as_ref().map_or((false, None), |h| (h.empty(), h.empty_since)));
            let mut going = empty_to_release(states, now, hold);
            // `BOGDY_CARD_HEAP_AHEAD`: under the target the spare made ahead stays.
            if kind == Kind::Card && !pressed && ahead {
                let empties = pool.heaps.iter().flatten().filter(|h| h.empty()).count();
                keep_one_empty(&mut going, empties);
            }
            if going.is_empty() {
                continue;
            }
            pool.rehold.released(now);
            released.extend(going.into_iter().filter_map(|i| Some((kind, pool.heaps[i].take()?))));
        }
    }
    for (kind, h) in released {
        EMPTY_RELEASE[EMPTY_RELEASED].fetch_add(1, Ordering::Relaxed);
        EMPTY_RELEASE[EMPTY_RELEASED_BYTES].fetch_add(h.size, Ordering::Relaxed);
        if pressed {
            EMPTY_RELEASE[EMPTY_PRESSED].fetch_add(1, Ordering::Relaxed);
        }
        retire_returned(kind, Some(h));
    }
    empty_release_line(now);
}

/// Every ten seconds while the counts move: what the switch did since the start.
fn empty_release_line(now: u64) {
    static LAST: std::sync::Mutex<(u64, [u64; 4])> = std::sync::Mutex::new((0, [0; 4]));
    let counts: [u64; 4] = std::array::from_fn(|i| EMPTY_RELEASE[i].load(Ordering::Relaxed));
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if counts == last.1 || now.saturating_sub(last.0) < 10_000 {
        return;
    }
    *last = (now, counts);
    drop(last);
    if let Some(text) = empty_release_text() {
        tracing::info!("memory: {text}");
    }
}

/// The switch's figures since the start, for the closing line
/// (`crate::exitreport`) and the line every ten seconds; `None` with it off.
pub(crate) fn empty_release_text() -> Option<String> {
    let base = empty_release_ms();
    if base == 0 {
        return None;
    }
    let counts: [u64; 4] = std::array::from_fn(|i| EMPTY_RELEASE[i].load(Ordering::Relaxed));
    let holds = POOLS
        .try_lock()
        .ok()
        .map(|pools| EMPTY_RELEASE_KINDS.map(|k| pools[k as usize].rehold.hold(base) / 1000));
    Some(empty_release_text_of(base, counts, holds))
}

fn empty_release_text_of(base_ms: u64, counts: [u64; 4], holds: Option<[u64; 2]>) -> String {
    let [released, bytes, pressed, remade] = counts;
    let holds = holds.map_or_else(
        || "not read (the pools' lock was held)".to_owned(),
        |[card, zeroed]| format!("card {card} s, zeroed {zeroed} s"),
    );
    format!(
        "empty card heaps released by BOGDY_EMPTY_HEAP_RELEASE_S={}: {released} ({} MB), {pressed} of them with the \
         card at its target; heaps made again for a buffer soon after a release {remade}; the wait now {holds}",
        base_ms / 1000,
        bytes >> 20
    )
}

/// Leaves one heap of `going` where it would take every one of the `empties`
/// empty heaps of the kind.
fn keep_one_empty(going: &mut Vec<usize>, empties: usize) {
    if !going.is_empty() && going.len() >= empties {
        going.pop();
    }
}

// ---------------------------------------------------------------------------
// V2.7 `BOGDY_CARD_HEAP_AHEAD` (AMD card only, off by default).
//
// A buffer that finds no room in the card's buffer heaps waits for a heap to
// be made (`grow`): a driver call of 128 MiB that can take milliseconds on the
// thread that records the frame (the closing line counts them, "heaps made
// loose ... in play"). Microsoft's advice is to make heaps on a thread of
// their own, ahead of need. With the switch, after a buffer is cut from the
// card's heaps, a thread of ours below normal priority makes one more empty
// card heap when none is empty and the free pieces would not hold two of the
// largest buffers, but only while the card's use plus the heap stays under the
// layer's target (`premake_room`): over it, nothing is made ahead and a
// buffer makes its heap as before. That heap is the spare a frame's buffers
// take next; `BOGDY_EMPTY_HEAP_RELEASE_S` keeps it under the target and
// releases it at the target. Nothing is drawn differently.

/// The least time between two looks of the thread (ms): a frame cuts hundreds
/// of buffers, the look is asked at most this often.
const AHEAD_EVERY_MS: u64 = 100;

/// [`AHEAD`]'s fields: heaps made ahead, looks that found a heap needed but no
/// room under the target, heaps the driver refused.
const AHEAD_MADE: usize = 0;
const AHEAD_NO_ROOM: usize = 1;
const AHEAD_FAILED: usize = 2;
static AHEAD: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// `BOGDY_CARD_HEAP_AHEAD`'s rule: `1`/`on`/`true`/`yes` on an AMD card.
fn parse_card_ahead(amd: bool, raw: Option<&str>) -> bool {
    amd && raw.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "on" | "true" | "yes"))
}

/// Whether the switch is on; false before the host is known (not kept).
fn card_ahead_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if let Some(&on) = ON.get() {
        return on;
    }
    let Some(host) = crate::host::host() else { return false };
    *ON.get_or_init(|| {
        let on = parse_card_ahead(host.is_amd(), bogdy_core::switches::var("BOGDY_CARD_HEAP_AHEAD").as_deref());
        if on {
            tracing::info!(
                "memory: the next card buffer heap is made ahead on a thread of its own while it fits under the \
                 target (BOGDY_CARD_HEAP_AHEAD, opt-in)"
            );
        }
        on
    })
}

/// Whether the card's pool wants a heap made ahead: it may grow, no heap is
/// empty, and its free pieces would not hold two of the largest buffers.
fn card_needs_ahead(pool: &Pool) -> bool {
    let heaps = || pool.heaps.iter().flatten();
    needs_ahead_of(pool.growth == Growth::Ready, heaps().any(Heap::empty), heaps().flat_map(|h| h.free.values().copied()))
}

/// [`card_needs_ahead`]'s rule: the pool may grow, has no empty heap, and its
/// free pieces (`free`, bytes) would not hold two of the largest buffers.
fn needs_ahead_of(ready: bool, any_empty: bool, free: impl Iterator<Item = u64>) -> bool {
    ready && !any_empty && free.map(|n| n / MOST).sum::<u64>() < 2
}

/// Asks the thread to look, at most every [`AHEAD_EVERY_MS`].
fn request_card_ahead(device: &ID3D12Device) {
    use std::sync::{OnceLock, mpsc};
    static LAST: AtomicU64 = AtomicU64::new(0);
    static WORKER: OnceLock<Option<mpsc::SyncSender<()>>> = OnceLock::new();
    let now = crate::host::now_ms();
    let last = LAST.load(Ordering::Relaxed);
    if now.saturating_sub(last) < AHEAD_EVERY_MS
        || LAST.compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed).is_err()
    {
        return;
    }
    let worker = WORKER.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel::<()>(1);
        let device = device.clone();
        let work = move || {
            use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
            // SAFETY: this thread's pseudo-handle, used at once.
            unsafe {
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
            }
            while rx.recv().is_ok() {
                make_card_ahead(&device);
            }
        };
        std::thread::Builder::new().name("bogdy-card-heap-ahead".into()).spawn(work).ok().map(|_| tx)
    });
    if let Some(tx) = worker {
        let _ = tx.try_send(());
    }
}

/// The thread's look: one empty card heap made if the pool wants it and it
/// fits under the target.
fn make_card_ahead(device: &ID3D12Device) {
    // With one creation per kind at a time (`BOGDY_HEAP_GROW_ONE`), as the buffers' own growth.
    let _turn = crate::perf_flags::heap_grow_one()
        .then(|| GROWTH[Kind::Card as usize].lock().unwrap_or_else(|e| e.into_inner()));
    if !card_needs_ahead(&pools()[Kind::Card as usize]) {
        return;
    }
    let size = heap_size_of(Kind::Card);
    if !crate::cardmem::figures().is_some_and(|f| premake_room(f.used, f.target(), size)) {
        AHEAD[AHEAD_NO_ROOM].fetch_add(1, Ordering::Relaxed);
        return;
    }
    let made = if grow(device, Kind::Card, 0).is_some() { AHEAD_MADE } else { AHEAD_FAILED };
    AHEAD[made].fetch_add(1, Ordering::Relaxed);
}

/// The switch's figures since the start, for the closing line; `None` with it off.
pub(crate) fn card_ahead_text() -> Option<String> {
    card_ahead_on().then(|| card_ahead_text_of(std::array::from_fn(|i| AHEAD[i].load(Ordering::Relaxed))))
}

fn card_ahead_text_of([made, no_room, failed]: [u64; 3]) -> String {
    format!(
        "card buffer heaps made ahead on their own thread (BOGDY_CARD_HEAP_AHEAD): {made}, not made for want of \
         room under the target {no_room}, refused by the driver {failed}"
    )
}

/// A piece of a heap of ours with no buffer placed in it: memory that tiles of a reserved
/// resource are mapped to (`crate::sparse`). Counted in its pool (`crate::hostmem`) while it is
/// held, and given back when it is dropped: its holder drops it only once no tile is mapped to
/// it and no submission that may use it is running, so a piece is never another buffer's while
/// the card may reach it through a mapping.
/// A piece that was one buffer's is another's only in a later submission: D3D12 needs no
/// aliasing barrier there ("the synchronization definition of ExecuteCommandLists is equivalent
/// to an aliasing barrier", `CreatePlacedResource`), and a buffer needs no initialization.
pub(crate) struct Tiles {
    heap: ID3D12Heap,
    number: usize,
    at: u64,
    len: u64,
    kind: Kind,
    pool: crate::hostmem::Pool,
}

// SAFETY: D3D12 heaps are free-threaded.
unsafe impl Send for Tiles {}
// SAFETY: as above.
unsafe impl Sync for Tiles {}

impl Tiles {
    /// The heap it lies in.
    pub(crate) fn heap(&self) -> &ID3D12Heap {
        &self.heap
    }

    /// Its offset in the heap, in bytes (on 64 KiB, a tile's size).
    pub(crate) fn at(&self) -> u64 {
        self.at
    }
}

impl Drop for Tiles {
    fn drop(&mut self) {
        #[cfg(test)]
        TILES_BACK.with(|n| n.set(n.get() + 1));
        crate::hostmem::piece_back(self.pool, self.kind.place(), self.len);
        put_back(self.kind, self.number, self.at, self.len);
    }
}

#[cfg(test)]
thread_local! {
    /// Tests: the [`Tiles`] given back on this thread ([`put_back`]), so a
    /// test sees when a piece goes back to its heap.
    pub(crate) static TILES_BACK: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// A piece of `len` bytes (whole 64 KiB tiles, at most the largest piece a buffer is cut from)
/// of a heap of `kind` for `pool`, with no buffer in it; `None` where it is larger or no heap
/// has room and none can be made.
pub(crate) fn tiles(device: &ID3D12Device, kind: Kind, pool: crate::hostmem::Pool, len: u64) -> Option<Tiles> {
    if len == 0 || !len.is_multiple_of(STEP) || len > MOST {
        return None;
    }
    let kind = fixed_kind(kind, pool, len);
    let (heap, number, at) = take(device, kind, len)?;
    crate::hostmem::piece(pool, kind.place(), len);
    Some(Tiles { heap, number, at, len, kind, pool })
}

/// The kind a chunk of `len` bytes for `pool` asked of `kind` is taken from: the card's
/// chunks of ray tracing (the structures' and positions' pool's, `crate::sparse`, which never
/// move) go to heaps of their own of [`FIXED_TILE_HEAP`] (upstream #5692, `15e0c686`); the
/// rest as asked.
fn fixed_kind(kind: Kind, pool: crate::hostmem::Pool, len: u64) -> Kind {
    match kind {
        Kind::Card if matches!(pool, crate::hostmem::Pool::RayTracing) && len <= FIXED_TILE_HEAP => {
            Kind::CardTilesFixed
        }
        kind => kind,
    }
}

/// For the line of `crate::made`: buffers placed and given back since the
/// start, pieces lost, heaps held, heaps released since the start.
pub(crate) fn counts() -> [u64; 5] {
    let heaps = pools().iter().map(|p| p.heaps.iter().flatten().count() as u64).sum();
    [
        COUNT[0].load(Ordering::Relaxed),
        COUNT[1].load(Ordering::Relaxed),
        COUNT[2].load(Ordering::Relaxed),
        heaps,
        COUNT[3].load(Ordering::Relaxed),
    ]
}

#[cfg(test)]
#[test]
fn should_skip_zeroing_only_when_asked_and_never_for_the_zeroed_kind() {
    use windows::Win32::Graphics::Direct3D12::{D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS, D3D12_HEAP_FLAG_CREATE_NOT_ZEROED};
    assert!(!not_zeroed_switch(None));
    assert!(!not_zeroed_switch(Some("0")));
    assert!(not_zeroed_switch(Some("1")));
    assert_eq!(heap_flags(Kind::Upload, false), D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS);
    assert_eq!(heap_flags(Kind::Zeroed, true), D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS);
    for kind in [Kind::Card, Kind::Upload, Kind::ReadBack, Kind::Shared, Kind::CardTilesFixed] {
        let f = heap_flags(kind, true);
        assert!(f.contains(D3D12_HEAP_FLAG_CREATE_NOT_ZEROED) && f.contains(D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS));
    }
}

#[cfg(test)]
#[test]
fn should_take_three_quarters_of_the_budget_as_pressure_and_the_event_as_opt_in() {
    assert!(!under_pressure(0, 10));
    assert!(!under_pressure(1000, 750));
    assert!(under_pressure(1000, 751));
    assert!(!budget_event_switch(None));
    assert!(budget_event_switch(Some("1")));
    assert_eq!(BUDGET_EVENTS.load(Ordering::Relaxed), 0);
}
