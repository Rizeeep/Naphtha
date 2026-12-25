//! The console's DirectStorage (`XCRDAPI.dll`): a factory that opens files
//! and creates request queues and status arrays the title polls. Its
//! interfaces have grown since 2020 (new interface ids, new slots); the
//! slots here are the ones the title calls, read from its call
//! sites. Slots nobody has needed yet log their offset.
//!
//! Submitted requests of every queue run on one pool of workers, as the
//! console's hardware runs them: in parallel, started in queue order,
//! queues served by weighted round robin over their priorities (about 10x
//! per level, counted in bytes). Decodes and large reads share staging.
//! One oversized read can run alone. Each request reads its source (a file or
//! memory), inflates zlib data and/or unpacks BCPack data, and writes the
//! destination, an address (a request whose destination is physical pages
//! fails, [`execute`]). Completion is what stays
//! in order: a status entry is written once every request enqueued before
//! it on its queue has finished, with the first failure (in queue order)
//! since the previous status entry, or success.
//!
//! File-backed BCPack and large plain zlib requests can reuse decoded bytes
//! across runs ([`store`]). Plain zlib first checks a working set in RAM.
//! Diagnostics builds count the requests and their time ([`stats`]).
#![allow(non_snake_case)]
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::ffi::{CStr, c_char, c_void};
use std::os::windows::fs::FileExt;
use std::os::windows::io::FromRawHandle;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use bogdy_formats::bcpack::{self, Tables};
use bogdy_gpu::mips::Destination;
use windows_sys::Win32::System::Threading::{
    THREAD_PRIORITY_ABOVE_NORMAL, THREAD_PRIORITY_BELOW_NORMAL, THREAD_PRIORITY_NORMAL,
};

mod inflate_cache;
mod late;
mod scratch;
mod stats;
mod store;

use scratch::Scratch;

use stats::{Phase, Served, Stamp};

use super::xasync::{E_INVALIDARG, E_NOTIMPL, E_PENDING};
use super::xgameruntime::{Guid, HRESULT, Methods, Object, S_OK, add_ref, missing, put};
use crate::{HleModule, hle_export};

/// The factory interface the title asks for.
const FACTORY: Guid = Guid::new(
    0x6295_9d11,
    0xd45f,
    0x4884,
    [0xa0, 0xa3, 0xf7, 0x86, 0x2e, 0xa2, 0x43, 0xae],
);
const E_NOINTERFACE: HRESULT = 0x8000_4002_u32 as i32;
const E_OUTOFMEMORY: HRESULT = 0x8007_000E_u32 as i32;
/// `HRESULT_FROM_WIN32(ERROR_HANDLE_EOF)`: the source ends early.
const END_OF_FILE: HRESULT = 0x8007_0026_u32 as i32;
/// `HRESULT_FROM_WIN32(ERROR_INVALID_DATA)`: a bad compressed stream.
const INVALID_DATA: HRESULT = 0x8007_000D_u32 as i32;

type Out = *mut *mut c_void;

static FACTORY_OBJECT: Object = Object::new("dstorage factory", &FACTORY_VTABLE);

pub extern "system" fn DStorageGetFactory(iid: *const Guid, out: Out) -> HRESULT {
    // SAFETY: the title passes a GUID (null tolerated).
    match unsafe { iid.as_ref() } {
        Some(&iid) if iid == FACTORY => {
            put(out, std::ptr::from_ref(&FACTORY_OBJECT).cast_mut().cast())
        }
        iid => {
            tracing::warn!(iid = ?iid.map(Guid::to_string), "DStorageGetFactory: unknown interface");
            E_NOINTERFACE
        }
    }
}

/// One of our objects with state: the runtime's object header (method
/// table first), a reference count, then `T`.
#[repr(C)]
struct Instance<T> {
    base: Object,
    refs: AtomicU32,
    state: T,
}

impl<T> Instance<T> {
    fn create(base: Object, state: T) -> *mut c_void {
        Box::into_raw(Box::new(Instance {
            base,
            refs: AtomicU32::new(1),
            state,
        }))
        .cast()
    }
}

extern "system" fn add_ref_instance<T>(this: *const Instance<T>) -> u32 {
    // SAFETY: an instance we created and the title still holds.
    unsafe { &*this }.refs.fetch_add(1, Ordering::Relaxed) + 1
}

extern "system" fn release<T>(this: *mut Instance<T>) -> u32 {
    // SAFETY: as above.
    let left = unsafe { &*this }.refs.fetch_sub(1, Ordering::AcqRel) - 1;
    if left == 0 {
        // SAFETY: the last reference; created by `Instance::create`.
        drop(unsafe { Box::from_raw(this) });
    }
    left
}

fn iid_text(iid: *const Guid) -> String {
    // SAFETY: the title passes a GUID (null tolerated).
    unsafe { iid.as_ref() }.map_or_else(|| "null".into(), Guid::to_string)
}

/// `HRESULT_FROM_WIN32` of a host error.
fn from_win32(error: &std::io::Error) -> HRESULT {
    error
        .raw_os_error()
        .map_or(E_INVALIDARG, |e| (0x8007_0000 | (e as u32 & 0xffff)) as i32)
}

// The factory.

type Factory = *const Object;

/// Opens `path` for reading; the file object owns the handle.
extern "system" fn open_file(_: Factory, path: *const u16, iid: *const Guid, out: Out) -> HRESULT {
    const GENERIC_READ: u32 = 0x8000_0000;
    const FILE_SHARE_READ: u32 = 1;
    const OPEN_EXISTING: u32 = 3;
    if path.is_null() {
        return E_INVALIDARG;
    }
    // Goes through `files`, so paths on our virtual drives work too.
    let handle = super::files::CreateFileW(
        path,
        GENERIC_READ,
        FILE_SHARE_READ,
        std::ptr::null(),
        OPEN_EXISTING,
        0,
        std::ptr::null_mut(),
    );
    // SAFETY: the title passes a NUL-terminated path.
    let name = unsafe {
        let len = (0..).take_while(|&i| *path.add(i) != 0).count();
        String::from_utf16_lossy(std::slice::from_raw_parts(path, len))
    };
    if handle as isize == -1 {
        let error = std::io::Error::last_os_error();
        tracing::warn!(archive = basename(&name), %error, "dstorage: opening a file failed");
        return from_win32(&error);
    }
    tracing::debug!(archive = basename(&name), iid = iid_text(iid), "dstorage: file opened");
    // SAFETY: a handle we just opened and nobody else owns.
    let file = unsafe { std::fs::File::from_raw_handle(handle) };
    let id = store::FileId::of(&name, &file);
    let file = Instance::create(Object::new("dstorage file", &FILE_VTABLE), File::new(file, id));
    put(out, file)
}

/// `(capacity, name, iid, out)`.
extern "system" fn create_status_array(
    _: Factory,
    capacity: u32,
    name: *const c_char,
    iid: *const Guid,
    out: Out,
) -> HRESULT {
    tracing::debug!(
        capacity,
        name = text(name),
        iid = iid_text(iid),
        "dstorage: status array"
    );
    let entries = (0..capacity).map(|_| AtomicI32::new(S_OK)).collect();
    let array = Instance::create(
        Object::new("dstorage status array", &STATUS_VTABLE),
        StatusArray { entries },
    );
    put(out, array)
}

/// The queue's description: as in 2020 (source type, capacity, priority,
/// name), plus a field the title sets to 1.
#[repr(C)]
struct QueueDesc {
    source_type: u64,
    capacity: u16,
    priority: i8,
    name: *const c_char,
    unknown: u64,
}

extern "system" fn create_queue(
    _: Factory,
    desc: *const QueueDesc,
    iid: *const Guid,
    out: Out,
) -> HRESULT {
    // SAFETY: the title passes its description (null tolerated).
    let Some(desc) = (unsafe { desc.as_ref() }) else {
        return E_INVALIDARG;
    };
    let name = text(desc.name);
    // In every build's log: which queues are the streaming ring (capacity [`RING`] or more)
    // tells the batch figures of the reads' line ([`late`]) apart from the other queues.
    tracing::info!(capacity = desc.capacity, priority = desc.priority, "dstorage: queue");
    tracing::debug!(
        source = desc.source_type,
        name,
        unknown = desc.unknown,
        iid = iid_text(iid),
        "dstorage: queue description"
    );
    let Some(scheduler) = scheduler() else {
        return E_OUTOFMEMORY;
    };
    let mut lanes = scheduler.lock();
    let id = lanes.next_id;
    lanes.next_id += 1;
    let lane = Lane::new(desc.priority, desc.capacity);
    let queue = Queue {
        id,
        unsubmitted: Arc::clone(&lane.unsubmitted),
    };
    lanes.lanes.insert(id, lane);
    drop(lanes);
    put(
        out,
        Instance::create(Object::new("dstorage queue", &QUEUE_VTABLE), queue),
    )
}

/// VIctory Bogdy V2.2 `SUSPECT_DSTORAGE_ADAPTIVE` (on here; `0`: as the title
/// asks): a staging floor by RAM ([`staging_floor`]) so area-load decode
/// bursts are not throttled to the console's 32 MiB, and default workers
/// capped at 8. On by default as in VODKA (vodka-rdna#80, @ddxsuperman, and
/// VictoryX-dev/Revive#107; NOTICE.md).
fn adaptive() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("SUSPECT_DSTORAGE_ADAPTIVE")
            .map_or(true, |v| !matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"))
    })
}

/// `SUSPECT_DSTORAGE_STAGING_MB` (16-1024): the staging size, whatever the
/// title asks for; unset as before (or [`adaptive`]'s floor).
fn staging_override() -> Option<u64> {
    static OVERRIDE: OnceLock<Option<u64>> = OnceLock::new();
    *OVERRIDE.get_or_init(|| parse_staging_mb(std::env::var("SUSPECT_DSTORAGE_STAGING_MB").ok().as_deref()))
}

fn parse_staging_mb(raw: Option<&str>) -> Option<u64> {
    raw.and_then(|v| v.trim().parse::<u64>().ok()).filter(|&mb| mb > 0).map(|mb| mb.clamp(16, 1024) << 20)
}

/// `SUSPECT_DSTORAGE_ORDER` (`oldest` here; `share`: as before): which read of
/// the streaming ring starts first. The title can use a batch only once it
/// and every earlier one have ended (it asks for the oldest open batch
/// alone), yet bytes shared out among the ring's queues advance all its
/// batches at once. `oldest` serves the ring's batches in submit order, with
/// the same work for the disk, class weights and staging; a smaller queue
/// still has its own share against the ring.
fn oldest_first() -> bool {
    static OLDEST: OnceLock<bool> = OnceLock::new();
    *OLDEST.get_or_init(|| order_is_oldest(std::env::var("SUSPECT_DSTORAGE_ORDER").ok().as_deref()))
}

fn order_is_oldest(raw: Option<&str>) -> bool {
    !raw.is_some_and(|v| v.trim().eq_ignore_ascii_case("share"))
}

/// `SUSPECT_DSTORAGE_JOIN_KB` (unset: 512; `0`: off, as before; else 64-1024):
/// reads of a queue that continue each other in one file are read at once,
/// up to this span with the gaps between them and [`MAX_PIECES`], and each
/// decoded by the worker that read them. A SATA SSD is limited by its number
/// of reads more than by their bytes: one of 512 KB takes about as long as
/// five of 34 KB, the title's average.
fn join_bytes() -> u64 {
    static BYTES: OnceLock<u64> = OnceLock::new();
    *BYTES.get_or_init(|| parse_join_kb(std::env::var("SUSPECT_DSTORAGE_JOIN_KB").ok().as_deref()))
}

fn parse_join_kb(raw: Option<&str>) -> u64 {
    match raw.map(|v| v.trim().parse::<u64>()) {
        Some(Ok(0)) => 0,
        Some(Ok(kb)) => kb.clamp(64, 1024) << 10,
        _ => 512 << 10,
    }
}

/// The staging floor by RAM (bytes) with [`adaptive`] on. Adapted from
/// VGLALALA/vodka-rdna#80 (@ddxsuperman) and VictoryX-dev/Revive#107. Keep
/// the console budget for low or unknown RAM.
fn staging_floor(ram_gib: Option<u64>) -> u64 {
    match ram_gib {
        Some(20..) => 96 << 20,
        Some(14..) => 64 << 20,
        _ => STAGING,
    }
}

/// The staging the scheduler uses when the title asks for `asked` bytes.
fn effective_staging(asked: u64) -> u64 {
    staging_override().unwrap_or_else(|| if adaptive() { asked.max(staging_floor(total_ram_gib())) } else { asked })
}

/// The title asks for 32 MiB and stops if this fails.
extern "system" fn set_staging_buffer_size(_: Factory, size: u32) -> HRESULT {
    let effective = effective_staging(u64::from(size));
    tracing::debug!(size, effective, "dstorage: staging buffer size");
    if let Some(scheduler) = scheduler() {
        scheduler.set_staging(effective);
    }
    S_OK
}

fn text(name: *const c_char) -> String {
    if name.is_null() {
        return String::new();
    }
    // SAFETY: a NUL-terminated name from the title.
    unsafe { CStr::from_ptr(name) }
        .to_string_lossy()
        .into_owned()
}

static FACTORY_VTABLE: Methods<16> = Methods([
    missing::<0> as *const (),
    add_ref as *const (),
    add_ref as *const (),
    missing::<3> as *const (),            // 0x18 (2020: queue creation)
    open_file as *const (),               // 0x20
    create_status_array as *const (),     // 0x28
    missing::<6> as *const (),            // 0x30 (2020: CPU affinity)
    missing::<7> as *const (),            // 0x38 (2020: debug flags)
    set_staging_buffer_size as *const (), // 0x40
    missing::<9> as *const (),
    create_queue as *const (), // 0x50
    missing::<11> as *const (),
    missing::<12> as *const (),
    missing::<13> as *const (),
    missing::<14> as *const (),
    missing::<15> as *const (),
]);

// Files.

// A pool slot is unique for the lifetime of each worker. Keeping the
// handles in File lets the last request release Windows sharing restrictions
// immediately, even when the worker stays parked indefinitely.
thread_local! {
    static READER_SLOT: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 1)) };
}

struct File {
    generation: u64,
    file: std::fs::File,
    // FILE_SHARE_READ excludes writers for this open. Keep the length off
    // the workers' hot path along with the store's file identity.
    length: Option<u64>,
    /// Per-worker reopened handles so concurrent `seek_read` calls don't
    /// serialize on Windows' kernel `FILE_OBJECT` lock (#3951, ~4x faster).
    slots: OnceLock<Box<[OnceLock<Option<std::fs::File>>]>>,
    // inflate_cache tests inject a damaged first read and retry on the original.
    #[cfg(test)]
    readers: Mutex<Vec<std::fs::File>>,
    /// With `SUSPECT_DSTORAGE_IO_HINT` ([`io_hint`]): the workers' reopened
    /// handles hinted `IoPriorityHintLow`, for the reads that are not mips
    /// ([`READ_FOREGROUND`]).
    bulk_slots: OnceLock<Box<[OnceLock<Option<std::fs::File>>]>>,
    #[cfg(test)]
    bulk_readers: Mutex<Vec<std::fs::File>>,
    no_readers: AtomicBool,
    /// What the decoded-result store knows it by (`None`: its size and
    /// time could not be read; nothing of it is stored).
    id: Option<store::FileId>,
}

impl File {
    fn new(file: std::fs::File, id: Option<store::FileId>) -> Self {
        static NEXT_OPEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Self {
            generation: NEXT_OPEN.fetch_add(1, Ordering::Relaxed),
            length: file.metadata().ok().map(|m| m.len()),
            file,
            slots: OnceLock::new(),
            #[cfg(test)]
            readers: Mutex::new(Vec::new()),
            bulk_slots: OnceLock::new(),
            #[cfg(test)]
            bulk_readers: Mutex::new(Vec::new()),
            no_readers: AtomicBool::new(false),
            id,
        }
    }

    /// The pool of reopened handles the tests inject: `bulk` ([`io_hint`]) the
    /// low-priority one.
    #[cfg(test)]
    fn pool(&self, bulk: bool) -> &Mutex<Vec<std::fs::File>> {
        if bulk { &self.bulk_readers } else { &self.readers }
    }

    /// This worker's reopened handle; with `bulk` ([`io_hint`]) the one hinted
    /// low I/O priority.
    fn reader(&self, bulk: bool) -> &std::fs::File {
        let (slot, count) = READER_SLOT.get();
        let slots = if bulk { &self.bulk_slots } else { &self.slots }
            .get_or_init(|| (0..count).map(|_| OnceLock::new()).collect());
        slots
            .get(slot)
            .and_then(|reader| reader.get_or_init(|| self.reopen(bulk)).as_ref())
            .unwrap_or(&self.file)
    }

    fn reopen(&self, bulk: bool) -> Option<std::fs::File> {
        #[cfg(test)]
        if let Some(reader) = self.pool(bulk).lock().unwrap_or_else(|e| e.into_inner()).pop() {
            return Some(reader);
        }
        if self.no_readers.load(Ordering::Relaxed) {
            return None;
        }
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
        use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, ReOpenFile};
        const GENERIC_READ: u32 = 0x8000_0000;
        // SAFETY: `self.file` is an open handle; the reopened handle is owned by us.
        let handle = unsafe { ReOpenFile(self.file.as_raw_handle(), GENERIC_READ, FILE_SHARE_READ, 0) };
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            if !self.no_readers.swap(true, Ordering::Relaxed) {
                tracing::debug!(error = %std::io::Error::last_os_error(), "dstorage: ReOpenFile failed; using shared handle");
            }
            return None;
        }
        // SAFETY: freshly opened handle owned exclusively by this `File`.
        let reader = unsafe { std::fs::File::from_raw_handle(handle) };
        if bulk {
            hint_low_io_priority(&reader);
        }
        Some(reader)
    }
}

// `SUSPECT_DSTORAGE_IO_HINT`: background reads at low I/O priority, mips at
// normal. After Tequila's `ae01ee1` (`LARP_DSTORAGE_LOW_IO_PRIO`,
// `LARP_DSTORAGE_MIP_NORMAL_PRIO`), itself from larp-more-better v0.6.1
// (both GPL-3.0-or-later; NOTICE.md). Each file keeps a second pool of
// reopened handles, each hinted `IoPriorityHintLow` once when made: a read
// that is not a mip and not of a High/Realtime queue goes through one of
// them, so the disk serves the mips a fast drive waits for first. No read
// pays a call of its own; the title's own handle is never hinted.

/// `SUSPECT_DSTORAGE_IO_HINT` (opt-in: `1`, `on`, `true`, `yes`; never under Wine,
/// which maps the hint to nothing useful). Read once.
fn io_hint() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(bogdy_gpu::cardmem::storage_io_hint)
}

thread_local! {
    /// The worker's current read is a mip (into a mip handle's transient
    /// buffer) or of a High/Realtime queue: with [`io_hint`] it reads through a
    /// normal-priority handle. Set around a read by [`serve`].
    static READ_FOREGROUND: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether a read goes at normal I/O priority with [`io_hint`]: a mip (its
/// destination a mip handle's buffer) or a read of a High/Realtime queue.
fn read_is_foreground(high: bool, into: Option<&Destination>) -> bool {
    foreground(high, matches!(into, Some(Destination::Buffer(_))))
}

/// [`read_is_foreground`] of a read of a High/Realtime queue (`high`) or a mip (`mip`).
fn foreground(high: bool, mip: bool) -> bool {
    high || mip
}

/// Since the start: bulk handles hinted low, and hints the system refused (the
/// handle then reads at normal priority); reads through each kind of handle.
static IO_HINT: [std::sync::atomic::AtomicU64; 4] = [const { std::sync::atomic::AtomicU64::new(0) }; 4];
const HINT_ACCEPTED: usize = 0;
const HINT_REFUSED: usize = 1;
const READS_BULK: usize = 2;
const READS_FOREGROUND: usize = 3;

/// [`IO_HINT`]: handles hinted low, hints refused, reads at low and at normal
/// priority, since the start (for the 8 GB line, `bogdy_gpu::cardmem`).
fn io_hint_counts() -> [u64; 4] {
    std::array::from_fn(|i| IO_HINT[i].load(Ordering::Relaxed))
}

/// `FILE_IO_PRIORITY_HINT_INFO` at an eight-byte-aligned address.
#[repr(C, align(8))]
struct AlignedHint(windows_sys::Win32::Storage::FileSystem::FILE_IO_PRIORITY_HINT_INFO);

/// Hints a reopened bulk handle `IoPriorityHintLow`; a refusal leaves it at
/// normal priority (counted, said once).
fn hint_low_io_priority(reader: &std::fs::File) {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_IO_PRIORITY_HINT_INFO, FileIoPriorityHintInfo, IoPriorityHintLow, SetFileInformationByHandle,
    };
    let hint = AlignedHint(FILE_IO_PRIORITY_HINT_INFO { PriorityHint: IoPriorityHintLow });
    // SAFETY: the handle and the aligned input live through this synchronous call.
    let accepted = unsafe {
        SetFileInformationByHandle(
            reader.as_raw_handle(),
            FileIoPriorityHintInfo,
            (&raw const hint.0).cast(),
            size_of::<FILE_IO_PRIORITY_HINT_INFO>() as u32,
        )
    } != 0;
    IO_HINT[if accepted { HINT_ACCEPTED } else { HINT_REFUSED }].fetch_add(1, Ordering::Relaxed);
    if !accepted {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            tracing::warn!(
                error = %std::io::Error::last_os_error(),
                "dstorage: a low I/O priority hint was refused; that handle reads at normal priority \
                 (SUSPECT_DSTORAGE_IO_HINT)"
            );
        });
    }
}

static FILE_VTABLE: Methods<8> = Methods([
    missing::<0> as *const (),
    add_ref_instance::<File> as *const (),
    release::<File> as *const (),
    missing::<3> as *const (),
    missing::<4> as *const (),
    missing::<5> as *const (),
    missing::<6> as *const (),
    missing::<7> as *const (),
]);

// Status arrays.

struct StatusArray {
    entries: Box<[AtomicI32]>,
}

type Array = *mut Instance<StatusArray>;

/// The result of the requests before entry `index`: pending, the first
/// failure, or success.
extern "system" fn status_result(this: Array, index: u32) -> HRESULT {
    // SAFETY: an array we created and the title still holds.
    let entries = &unsafe { &*this }.state.entries;
    entries
        .get(index as usize)
        .map_or(E_INVALIDARG, |e| e.load(Ordering::Acquire))
}

/// The title polls this (entry 0, a `Sleep(1)` loop) and never
/// reads the result itself.
extern "system" fn is_complete(this: Array, index: u32) -> bool {
    status_result(this, index) != E_PENDING
}

static STATUS_VTABLE: Methods<5> = Methods([
    missing::<0> as *const (),
    add_ref_instance::<StatusArray> as *const (),
    release::<StatusArray> as *const (),
    is_complete as *const (),   // 0x18
    status_result as *const (), // 0x20
]);

// Queues.

/// A queue object: its lane in the scheduler.
struct Queue {
    id: u64,
    unsubmitted: Arc<Mutex<Batch>>,
}

/// Enqueue only takes this queue's lock. Submit, close and the pager take
/// lanes first, then this lock. Never wait for lanes while holding a batch.
struct Batch {
    commands: Vec<Command>,
    destinations: Destinations,
    // Upper bound on the batch size at last submit or capacity check.
    // Completions only make more room, so workers never need this lock.
    limit: usize,
    closed: bool,
}

impl Batch {
    fn push(&mut self, command: Command) {
        self.destinations.push(match &command {
            Command::Read(r, _) => r.address_destination(),
            Command::Status(_) => None,
        });
        self.commands.push(command);
    }
}

const GROUP_SIZE: usize = 32;

struct DestinationGroup {
    count: usize,
    min_start: usize,
    max_end: usize,
}

#[derive(Default)]
struct Destinations {
    groups: VecDeque<DestinationGroup>,
    len: usize,
    // Never refill popped positions: a steady queue of 32 reads must
    // eventually lose the bounds of every completed read.
    tail_room: usize,
}

impl Destinations {
    fn push(&mut self, destination: Option<(usize, usize)>) {
        if self.tail_room == 0 || self.groups.is_empty() {
            self.tail_room = GROUP_SIZE;
            // The empty bounds exclude groups containing only statuses or pages.
            self.groups.push_back(DestinationGroup {
                count: 0,
                min_start: usize::MAX,
                max_end: 0,
            });
        }
        self.tail_room -= 1;
        let group = self.groups.back_mut().unwrap();
        group.count += 1;
        self.len += 1;
        if let Some((at, len)) = destination {
            group.min_start = group.min_start.min(at);
            group.max_end = group.max_end.max(at.saturating_add(len.max(1)));
        }
    }

    fn pop_front(&mut self) {
        // Removed prefixes may widen the bounds until this group drains.
        let first = self.groups.front_mut().unwrap();
        first.count -= 1;
        self.len -= 1;
        if first.count == 0 {
            self.groups.pop_front();
        }
    }

    fn clear(&mut self) {
        self.groups.clear();
        self.len = 0;
        self.tail_room = 0;
    }

    fn any(
        &self,
        len: usize,
        at: usize,
        end: usize,
        mut scan: impl FnMut(std::ops::Range<usize>) -> bool,
    ) -> bool {
        if len < GROUP_SIZE || len != self.len {
            return scan(0..len);
        }
        // Logical ranges let VecDeque handle wrap in constant time per group.
        let mut start = 0;
        for group in &self.groups {
            let next = start + group.count;
            if group.min_start < end && at < group.max_end && scan(start..next) {
                return true;
            }
            start = next;
        }
        false
    }
}

// SAFETY: the same retained requests and status references as in Lane,
// transferred under the queue mutex and never accessed concurrently.
unsafe impl Send for Batch {}

impl Drop for Queue {
    fn drop(&mut self) {
        close_lane(self.id);
    }
}

type QueueRef = *const Instance<Queue>;

/// Every queue's requests, run by a pool of workers.
struct Scheduler {
    lanes: Mutex<Lanes>,
    /// Requests to start, or staging space freed.
    work: Condvar,
    /// A request finished (for full queues and `close`).
    finished: Condvar,
}

/// Priority weights per class (low, normal, high and real-time), as the
/// console's: about 10x per level, counted against request sizes.
const COST: [u64; 4] = [1000, 100, 10, 1];
/// The console's default staging buffer.
const STAGING: u64 = 32 << 20;
/// Maximum smaller requests that may bypass a blocked minimum-virtual-time
/// winner before `Lanes::start_read` pauses bypasses so in-flight staging drains.
const MAX_HOL_BYPASS: usize = 4;
/// Queues this large or larger are the title's streaming ring: 16 queues of
/// 4,159 entries (0x1428CB81A-0x1428CB868 makes them, 0x1000 each plus 0x3F)
/// that it fills one batch at a time, in turn, and retires in ring order: it
/// asks only for the oldest open batch (0x1400065C0) and, with the ring full,
/// waits on the oldest (0x1428C8C90).
const RING: usize = 4096;

/// The ring's batches in the order they were submitted. A batch is of use to
/// the title only once it and every earlier one have ended, since it looks at
/// the oldest one alone; the time until then is what the reads' line reports
/// ([`late::batch`]).
#[derive(Default)]
struct Batches(VecDeque<LateBatch>);

struct LateBatch {
    /// The sequence number of the status entry that ends it, and its lane.
    status: u64,
    lane: u64,
    submitted: std::time::Instant,
    ended: bool,
}

impl Batches {
    fn push(&mut self, status: u64, lane: u64, submitted: std::time::Instant) {
        self.0.push_back(LateBatch { status, lane, submitted, ended: false });
    }

    /// Its status entry was written.
    fn end(&mut self, status: u64) {
        // Sequence numbers rise in submit order, so the list is sorted by them.
        if let Ok(i) = self.0.binary_search_by_key(&status, |b| b.status) {
            self.0[i].ended = true;
        }
    }

    /// A lane closed: the batches whose status entries it clears never end,
    /// and are not reported.
    fn forget(&mut self, lane: u64) {
        self.0.retain(|b| b.lane != lane || b.ended);
    }

    /// Reports, oldest first, the batches the title can now use.
    fn ready(&mut self, now: std::time::Instant, mut report: impl FnMut(std::time::Duration)) {
        while self.0.front().is_some_and(|b| b.ended) {
            if let Some(b) = self.0.pop_front() {
                report(now.saturating_duration_since(b.submitted));
            }
        }
    }
}

struct Lanes {
    lanes: HashMap<u64, Lane>,
    next_id: u64,
    /// Submission order over all queues.
    next_seq: u64,
    /// Bytes of staging held by running requests, and the limit.
    staged: u64,
    staging: u64,
    /// A worker waited for staging space since the last wake.
    starved: bool,
    /// Weighted round robin: each class's virtual time (bytes × cost), and
    /// the time of the last start; within a class, the lane clock of the
    /// last start.
    clock: [u64; 4],
    now: u64,
    lane_now: [u64; 4],
    /// `SUSPECT_DSTORAGE_ORDER` ([`oldest_first`]): the ring's lanes of a class
    /// share `ring_clock` instead of a clock each, so among them the oldest
    /// read, of the oldest batch, starts first; other lanes keep their own
    /// clock and their share against the ring as a whole.
    oldest: bool,
    ring_clock: [u64; 4],
    /// `SUSPECT_DSTORAGE_JOIN_KB` ([`join_bytes`]): the widest joined read in
    /// bytes, gaps included; 0: every request reads alone.
    join: u64,
    /// Only primary jobs count toward urgent-read contention.
    primary_workers: usize,
    busy_primaries: usize,
    /// No backlog probes when no burst worker started.
    burst_threshold: Option<usize>,
    /// Threads currently waiting on `Scheduler::finished` (`queue` full / `close_lane`).
    finished_waiters: usize,
    batches: Batches,
}

/// A queue's requests in the scheduler.
struct Lane {
    class: usize,
    capacity: usize,
    /// Bytes started, for round robin among the lanes of a class.
    clock: u64,
    /// Later reads admitted while the front read could not fit.
    bypasses: usize,
    /// Enqueued, not yet submitted.
    unsubmitted: Arc<Mutex<Batch>>,
    /// Submitted, by sequence number: reads not started (with when they
    /// were submitted, and their destination: [`Command::Read`]), status
    /// entries not written, reads running, and failures not yet reported.
    reads: VecDeque<(u64, QueuedRequest, Submission, Option<Destination>)>,
    destinations: Destinations,
    statuses: VecDeque<(u64, Status)>,
    /// Reads running, each with its destination range if it names an
    /// address ([`Request::address_destination`]).
    running: BTreeMap<u64, Option<(usize, usize)>>,
    failures: BTreeMap<u64, HRESULT>,
    /// Reads submitted since its last status entry: a ring lane's batch.
    since_status: usize,
}

// SAFETY: requests point into title memory and our own objects, which stay
// valid until the title has seen them complete; status arrays count their
// references atomically.
unsafe impl Send for Lane {}

/// The diagnostics stamp is empty in ordinary builds. Keep a real clock
/// for queue age in both builds, sampled once per batch.
#[derive(Clone, Copy)]
struct Submission {
    stamp: Stamp,
    at: Instant,
}

/// A read a worker runs.
struct Job {
    lane: u64,
    seq: u64,
    burst: bool,
    request: QueuedRequest,
    /// Its destination ([`Command::Read`]), taken when it has run.
    into: Option<Destination>,
    staging: u64,
    queued: Stamp,
    /// When the title submitted it, for the late reads' line ([`late`]).
    submitted: std::time::Instant,
    /// The reads of its queue that continue it in its file, joined to it
    /// ([`Lanes::start_read`]): the worker reads them all at once and decodes
    /// each ([`serve`]). Empty for a read alone and in the pieces themselves.
    with: Vec<Job>,
    /// Another piece of the same start follows: only the last one frees its
    /// worker ([`Lanes::finish`]).
    more: bool,
    /// Its queue is of the High or Realtime class (`class >= 2`): a
    /// foreground read for `SUSPECT_DSTORAGE_IO_HINT` ([`read_is_foreground`]).
    high: bool,
    /// How far its worker raises its priority for it ([`active_priority`]).
    boost: ReadBoost,
}

// SAFETY: as for `Lane`.
unsafe impl Send for Job {}

/// At most this many requests in a joined read: at the title's 33 KB on
/// average about 528 KB, which matches the span's default.
const MAX_PIECES: usize = 16;
/// At most this much decoded in a group, about 6 ms of decoding: the longest
/// an urgent read waits behind one worker because of joining.
const MAX_DECODED: u64 = 2 << 20;

#[cfg(windows)]
fn total_ram_gib() -> Option<u64> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut mem = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: `dwLength` is initialized to the struct size and Windows fills the buffer.
    (unsafe { GlobalMemoryStatusEx(&mut mem) } != 0).then_some(mem.ullTotalPhys >> 30)
}

#[cfg(not(windows))]
fn total_ram_gib() -> Option<u64> {
    None
}

/// Physical-RAM worker tiers matching `bogdy_gpu::pipeline::make::memory_cap`.
///
/// RAM shared with pipeline compilation, staging and per-worker decode
/// buffers limits the default worker pool. Explicit worker overrides
/// still take precedence.
fn memory_cap(ram_gib: Option<u64>) -> usize {
    match ram_gib {
        Some(gb) if gb <= 16 => 4,
        Some(gb) if gb <= 24 => 6,
        Some(gb) if gb <= 32 => 12,
        Some(gb) if gb <= 64 => 16,
        Some(_) => 24,
        None => 8,
    }
}

fn dstorage_workers_for(ram_gib: Option<u64>, parallelism: usize) -> usize {
    parallelism.max(1).min(memory_cap(ram_gib))
}

// On smaller CPUs a burst of ordinary reads can occupy every logical
// processor alongside title recording and list translation. Leave dedicated E-core
// placement and explicit worker overrides alone. Two workers on a 6C/12T
// host kept the camera transition smooth even on the initial cache miss.
fn streaming_workers(base: usize, parallelism: usize, ecores: usize, few: bool) -> usize {
    if ecores >= 4 {
        base.min(ecores)
    } else if parallelism <= if few { 16 } else { 12 } {
        base.min(2)
    } else if few && parallelism <= 24 {
        base.min(4)
    } else {
        base
    }
}

/// Opt in to matching the list translators on busy CPUs (@marquezinii, #1276).
/// Unset and unknown values keep normal priority without reading translator settings.
#[cfg(any(windows, test))]
fn worker_priority(asked: Option<&str>, translators: impl FnOnce() -> i32) -> i32 {
    let opt_in = ["match", "above", "1", "on"];
    if asked.map(str::trim).is_some_and(|v| opt_in.iter().any(|s| v.eq_ignore_ascii_case(s))) {
        translators().max(0)
    } else {
        0
    }
}

/// `SUSPECT_DSTORAGE_FEW_WORKERS` (opt-in: `1`, `on`, `true`, `yes`; unset, `0`, `off`: as
/// before): on a CPU without E-cores set aside, two primary workers up to 16 logical
/// processors (not 12) and four up to 24, the rest as low-priority helpers that wake only in
/// a burst ([`burst_workers_for`], at most 2). An 8-core, 16-thread CPU then runs 2 primaries
/// and up to 2 helpers where it ran up to 4 primaries (16 GB of RAM) or 12 (32 GB): fewer
/// threads beside the title's in calm streaming. `SUSPECT_DSTORAGE_WORKERS` still overrides it.
/// After Tequila's `7adc418` (GPL-3.0-or-later; NOTICE.md). Read once.
fn few_workers() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(bogdy_gpu::cardmem::storage_few_workers)
}

/// Low-priority overflow workers on smaller non-hybrid CPUs (<=12 threads,
/// e.g. 6C/12T) where `streaming_workers` caps primary workers to 2. They stay
/// asleep during light streaming and only assist during
/// cold-driving bursts or when High/Realtime lanes wait behind busy primaries.
fn burst_workers_for(base: usize, primary: usize, ecores: usize) -> usize {
    if ecores >= 4 {
        0
    } else {
        base.saturating_sub(primary).min(2)
    }
}

/// `SUSPECT_DSTORAGE_BURST=N` (unset: as [`burst_workers_for`] says, 2 on a
/// 6C/12T PC with 16 GB; `0`: none; else at most 14): how many low-priority
/// helpers start, also on a CPU with E-cores, for an A/B of more threads that
/// give way to the title's. Anything else reads as unset.
fn asked_burst(raw: Option<&str>) -> Option<usize> {
    raw?.trim().parse::<usize>().ok().map(|n| n.min(14))
}

/// The primary and helper workers before `SUSPECT_THREAD_CAP`: `explicit` is
/// `SUSPECT_DSTORAGE_WORKERS` (no helpers then), `burst` [`asked_burst`], `few`
/// [`few_workers`].
fn worker_counts(
    explicit: Option<usize>,
    burst: Option<usize>,
    ram_gib: Option<u64>,
    parallelism: usize,
    ecores: usize,
    adaptive: bool,
    few: bool,
) -> (usize, usize) {
    if let Some(n) = explicit {
        return (n.clamp(1, 64), 0);
    }
    let base = dstorage_workers_for(ram_gib, parallelism);
    // `SUSPECT_DSTORAGE_ADAPTIVE`: at most 8 default workers.
    let base = if adaptive { base.min(8) } else { base };
    let primary = streaming_workers(base, parallelism, ecores, few);
    (primary, burst.unwrap_or_else(|| burst_workers_for(base, primary, ecores)))
}

/// Spend the available spawn attempts on primaries first. A failed attempt
/// must never leave a surviving worker gated on burst demand or priority.
fn spawn_workers(
    primary: usize,
    burst: usize,
    mut spawn: impl FnMut(usize, bool) -> bool,
) -> Option<(usize, usize)> {
    let mut started = 0;
    for i in 0..primary + burst {
        if spawn(i, started >= primary) {
            started += 1;
        }
    }
    (started != 0).then_some((started.min(primary), started.saturating_sub(primary)))
}

/// Requests waiting for a worker and running, over every queue (the
/// diagnostics build's waits line, `stats.rs`).
#[cfg(feature = "diagnostics")]
fn depth_now() -> (usize, usize) {
    let Some(scheduler) = scheduler() else {
        return (0, 0);
    };
    let lanes = scheduler.lock();
    lanes.lanes.values().fold((0, 0), |(w, r), l| (w + l.reads.len(), r + l.running.len()))
}

/// The scheduler, with its workers started on first use; `None` if not
/// even one worker could start.
fn scheduler() -> Option<&'static Scheduler> {
    static SCHEDULER: OnceLock<Scheduler> = OnceLock::new();
    static STARTED: OnceLock<Option<&'static Scheduler>> = OnceLock::new();
    *STARTED.get_or_init(|| {
        let scheduler = SCHEDULER.get_or_init(|| Scheduler {
            lanes: Mutex::new(Lanes {
                lanes: HashMap::new(),
                next_id: 0,
                next_seq: 0,
                staged: 0,
                staging: effective_staging(STAGING),
                starved: false,
                clock: [0; 4],
                now: 0,
                lane_now: [0; 4],
                oldest: oldest_first(),
                ring_clock: [0; 4],
                join: join_bytes(),
                primary_workers: 0,
                busy_primaries: 0,
                burst_threshold: None,
                finished_waiters: 0,
                batches: Batches::default(),
            }),
            work: Condvar::new(),
            finished: Condvar::new(),
        });
        let parallelism = std::thread::available_parallelism().map_or(4, |n| n.get());
        let ecores = crate::modules::placement::background_ecores_count();
        let explicit = std::env::var("SUSPECT_DSTORAGE_WORKERS")
            .ok()
            .and_then(|n| n.trim().parse::<usize>().ok());
        let asked = asked_burst(std::env::var("SUSPECT_DSTORAGE_BURST").ok().as_deref());
        let (workers, burst) =
            worker_counts(explicit, asked, total_ram_gib(), parallelism, ecores, adaptive(), few_workers());
        // `SUSPECT_THREAD_CAP` (off): primary and burst workers together are
        // held to the physical cores; an explicit count is not.
        let (workers, burst) = if explicit.is_some() {
            (workers, burst)
        } else {
            let primary = bogdy_gpu::threadcap::cap(workers);
            let burst = match bogdy_gpu::threadcap::pool_cap() {
                Some(cap) => burst.min(cap.saturating_sub(primary)),
                None => burst,
            };
            (primary, burst)
        };
        // The automatic shared-core pool's priority escape (VODKA 16e2d10).
        let guard = starvation_guard(
            std::env::var("SUSPECT_DSTORAGE_STARVATION_GUARD").ok().as_deref(),
            parallelism,
            ecores,
            explicit.is_some(),
        );
        // Each started worker's place among them (and their count): its own
        // archive reader ([`READER_SLOT`]) and, for the first two primaries,
        // the lead ([`work`]; VODKA 24c529a and 19c68e6).
        let mut slot = 0;
        let (started, burst_started) = spawn_workers(workers, burst, |i, helper| {
            let name = if helper { format!("dstorage burst {i}") } else { format!("dstorage {i}") };
            let reader = (slot, workers + burst);
            let started = std::thread::Builder::new()
                .name(name)
                .spawn(move || {
                    READER_SLOT.set(reader);
                    work(scheduler, helper, reader.0, guard && guard_reader(helper, reader.0, workers));
                })
                .is_ok();
            slot += usize::from(started);
            started
        })?;
        bogdy_gpu::threadcap::report("dstorage decompression", started + burst_started);
        bogdy_gpu::cardmem::storage_counts(io_hint_counts);
        {
            let mut lanes = scheduler.lock();
            lanes.primary_workers = started;
            lanes.burst_threshold = (burst_started > 0).then_some((started * 2).max(4));
        }
        tracing::info!(
            workers = started,
            requested = workers,
            burst = burst_started,
            burst_asked = %asked.map_or_else(|| "unset".to_owned(), |n| n.to_string()),
            order = if oldest_first() { "oldest" } else { "share" },
            join_kb = join_bytes() >> 10,
            resource_retry = resource_retry(),
            few_workers = few_workers(),
            io_hint = io_hint(),
            "dstorage: decompression workers (SUSPECT_DSTORAGE_WORKERS, SUSPECT_DSTORAGE_BURST, SUSPECT_DSTORAGE_ORDER, \
             SUSPECT_DSTORAGE_JOIN_KB, SUSPECT_DSTORAGE_RESOURCE_RETRY, SUSPECT_DSTORAGE_FEW_WORKERS, SUSPECT_DSTORAGE_IO_HINT)"
        );
        #[cfg(feature = "diagnostics")]
        bogdy_gpu::on_report(stats::report);
        Some(scheduler)
    })
}

impl Scheduler {
    fn lock(&self) -> MutexGuard<'_, Lanes> {
        self.lanes.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn set_staging(&self, size: u64) {
        let mut lanes = self.lock();
        let previous = std::mem::replace(&mut lanes.staging, size);
        if size > previous {
            self.wake_staging(&mut lanes);
        }
    }

    fn wake_staging(&self, lanes: &mut Lanes) {
        if std::mem::take(&mut lanes.starved) {
            self.work.notify_all();
        }
    }
}

/// Keeps file-backed BCPack results (and, with `SUSPECT_DSTORAGE_STORE_ZLIB`,
/// large plain zlib ones) in the cache directory across runs ([`store`]).
pub fn use_cache(dir: std::path::PathBuf) {
    static START: std::sync::Once = std::sync::Once::new();
    START.call_once(|| store::open(dir));
}

/// `SUSPECT_NV_DSTORAGE_PRIORITY` (experimental; unset: normal): the workers'
/// thread priority, `normal`, `above`, `below` or `lowest`, for an A/B of
/// objects that appear late.
#[cfg(windows)]
fn asked_worker_priority() -> Option<i32> {
    static ASKED: std::sync::OnceLock<Option<i32>> = std::sync::OnceLock::new();
    *ASKED.get_or_init(|| {
        let p = nv_worker_priority(std::env::var("SUSPECT_NV_DSTORAGE_PRIORITY").ok().as_deref());
        if let Some(p) = p {
            tracing::info!(priority = p, "dstorage: worker thread priority (SUSPECT_NV_DSTORAGE_PRIORITY)");
        }
        p
    })
}

/// The thread priority `SUSPECT_NV_DSTORAGE_PRIORITY` asks for; anything else: none.
#[cfg(windows)]
fn nv_worker_priority(asked: Option<&str>) -> Option<i32> {
    use windows_sys::Win32::System::Threading::{
        THREAD_PRIORITY_ABOVE_NORMAL, THREAD_PRIORITY_BELOW_NORMAL, THREAD_PRIORITY_LOWEST, THREAD_PRIORITY_NORMAL,
    };
    match asked.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("normal") => Some(THREAD_PRIORITY_NORMAL),
        Some("above" | "above_normal") => Some(THREAD_PRIORITY_ABOVE_NORMAL),
        Some("below" | "below_normal") => Some(THREAD_PRIORITY_BELOW_NORMAL),
        Some("lowest") => Some(THREAD_PRIORITY_LOWEST),
        _ => None,
    }
}

/// How far a worker raises its priority for a read ([`active_priority`]):
/// not at all, to normal, or (only the first primary on a shared CPU, with
/// the translators' streaming switch on) to above normal for a read that has
/// waited long. (VODKA 19c68e6, #1896.)
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ReadBoost {
    None,
    Normal,
    Urgent,
}

// The automatic shared-core pool alone needs a priority escape. Respect
// configured worker counts and dedicated background placement.
fn starvation_guard(value: Option<&str>, threads: usize, ecores: usize, explicit: bool) -> bool {
    !explicit && threads <= 12 && ecores == 0
        && !value.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"))
}

// Reader slots count successful spawns, so the first helper always follows
// the last primary even if an earlier spawn failed.
fn guard_reader(burst: bool, reader: usize, primaries: usize) -> bool {
    reader == if burst { primaries } else { 0 }
}

impl ReadBoost {
    fn for_read(burst: bool, waiting: usize, class: usize, age: Duration, stream_yield: bool, guard: bool) -> Self {
        // Preserve the legacy opt-in thresholds and both of its helpers.
        // Queue depth alone must never put a reader above normal.
        let urgent = if stream_yield {
            age >= Duration::from_millis(30) || class >= 2 && age >= Duration::from_millis(10)
        } else {
            guard && (age >= Duration::from_millis(25) || class >= 2 && age >= Duration::from_millis(8))
        };
        if urgent {
            Self::Urgent
        } else if burst || waiting >= 8 || age >= Duration::from_millis(4) {
            Self::Normal
        } else {
            Self::None
        }
    }
}

// On shared CPUs only reader zero may match the frame threads, and only
// for an aged read. Preserve the two leading primaries on larger hosts.
// (VODKA 19c68e6, on the adaptive priority of its 24c529a.)
fn active_priority(base: i32, burst: bool, adaptive: bool, boost: ReadBoost, large: bool, reader: usize) -> i32 {
    // Shared CPUs keep ordinary burst work below normal. Urgent streaming
    // may reach normal, but burst workers never get the primary boost.
    if !adaptive || boost == ReadBoost::None || (burst && !large && boost == ReadBoost::Normal) {
        return base;
    }
    if !burst && (large && reader < 2 || reader == 0 && boost == ReadBoost::Urgent) {
        base.max(THREAD_PRIORITY_ABOVE_NORMAL)
    } else {
        base.max(THREAD_PRIORITY_NORMAL)
    }
}

fn set_worker_priority(priority: i32, burst: bool) -> bool {
    use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority};
    // SAFETY: the pseudo-handle refers to this worker.
    if unsafe { SetThreadPriority(GetCurrentThread(), priority) } == 0 {
        let error = std::io::Error::last_os_error();
        tracing::warn!(priority, burst, %error, "dstorage: setting worker priority failed");
        false
    } else {
        true
    }
}

/// A worker: runs the next read of the most deserving queue; `reader` is its
/// place among the workers started (the primaries first); `guard` is the
/// shared-core starvation escape for it ([`starvation_guard`]).
/// `burst` workers run at below-normal priority and only wake under backlog or
/// high-priority contention so light streaming keeps primary-only CPU usage.
///
/// With no explicit priority (`SUSPECT_NV_DSTORAGE_PRIORITY`, `SUSPECT_DSTORAGE_PRIORITY` unset), the two
/// leading primaries and the helpers raise their priority for a read that has
/// waited or a deep queue while they run it ([`active_priority`]), and go back
/// to their own when idle (VODKA 24c529a, the prerequisite of 19c68e6's
/// urgent read).
fn work(scheduler: &'static Scheduler, burst: bool, reader: usize, guard: bool) {
    crate::modules::placement::bind_background_ecores(true);
    static PRIORITY: OnceLock<(i32, bool)> = OnceLock::new();
    let (primary, auto) = *PRIORITY.get_or_init(|| {
        // The card's `SUSPECT_NV_DSTORAGE_PRIORITY` switch comes first, and like
        // any explicit priority keeps the fixed policy.
        if let Some(priority) = asked_worker_priority() {
            return (priority, false);
        }
        // `SUSPECT_DSTORAGE_PRIORITY` (VODKA's `LARP_DSTORAGE_PRIORITY`, opt-in):
        // match the translators; unset: normal, with the adaptive boost.
        let asked = std::env::var("SUSPECT_DSTORAGE_PRIORITY").ok();
        (
            worker_priority(asked.as_deref(), bogdy_gpu::list::translator_priority),
            asked.is_none(),
        )
    });
    // Primary workers stay at normal priority (or the chosen one) so
    // streaming is never starved behind the title's threads; the overflow
    // ones give way to them.
    let base = if burst { THREAD_PRIORITY_BELOW_NORMAL } else { primary };
    let adaptive = auto && (burst || reader < 2);
    let allow_above_normal = crate::modules::placement::effective_frame_threads() > 16;
    let mut current = base;
    let _ = set_worker_priority(base, burst);
    let mut lanes = scheduler.lock();
    loop {
        let job = match lanes.start_for(burst, guard, &scheduler.work) {
            Some(job) => job,
            None => {
                if current != base {
                    // Don't hold lanes across a priority change. Recheck the
                    // predicate before sleeping so Submit cannot lose a wake.
                    drop(lanes);
                    let restored = set_worker_priority(base, burst);
                    lanes = scheduler.lock();
                    if restored {
                        current = base;
                        continue;
                    }
                    // Avoid spinning when the OS rejects demotion; retry on the
                    // next wake/job while keeping `current` accurate.
                    if let Some(next) = lanes.start_for(burst, guard, &scheduler.work) {
                        next
                    } else {
                        lanes = scheduler.work.wait(lanes).unwrap_or_else(|e| e.into_inner());
                        continue;
                    }
                } else {
                    lanes = scheduler.work.wait(lanes).unwrap_or_else(|e| e.into_inner());
                    continue;
                }
            }
        };
        drop(lanes);
        let priority = active_priority(base, burst, adaptive, job.boost, allow_above_normal, reader);
        if priority != current && set_worker_priority(priority, burst) {
            current = priority;
        }
        lanes = serve(scheduler, job, &mut || {
            // Only the shared-core starvation escape ends here. On larger hosts
            // both leading primaries keep their boost through staging and landing.
            if !allow_above_normal && adaptive && current > base && current > THREAD_PRIORITY_NORMAL
                && set_worker_priority(base, burst)
            {
                current = base;
            }
        });
        // The read (of a group, the last) is finished and published; before
        // the next one a primary worker leaves the processors to the
        // translators a submission waits for (`SUSPECT_DSTORAGE_YIELD_MS`, off
        // by default).
        if !burst && yield_cap_ms() != 0 && bogdy_gpu::thin_submitting() {
            drop(lanes);
            yield_to_translators();
            lanes = scheduler.lock();
        }
    }
}

/// Runs a started read and the reads joined to it ([`Job::with`]), each
/// finished on its own as soon as it is written, so the title sees it as
/// early as alone. Neighbours not held in RAM or the store are read from the
/// file at once ([`read_run`]); this worker decodes each, so the joined bytes
/// never leave its thread. Returns the scheduler's lock, taken for the last
/// one's end. `read_done` is called as each read's bytes are in, before its
/// landing ([`work`]'s priority).
fn serve<'a>(scheduler: &'a Scheduler, mut job: Job, read_done: &mut dyn FnMut()) -> MutexGuard<'a, Lanes> {
    let joined = std::mem::take(&mut job.with);
    if joined.is_empty() {
        stats::started(job.queued);
        let (waited, begun) = (job.submitted.elapsed(), std::time::Instant::now());
        READ_FOREGROUND.set(read_is_foreground(job.high, job.into.as_ref()));
        let result = execute(&job.request, job.into.as_ref(), None);
        READ_FOREGROUND.set(false);
        read_done();
        return complete(scheduler, job, result, waited, begun);
    }
    // A group read at once is a foreground read if any of its pieces is
    // (`SUSPECT_DSTORAGE_IO_HINT`): a mip never waits behind a low-priority read.
    let foreground = read_is_foreground(job.high, job.into.as_ref())
        || joined.iter().any(|piece| read_is_foreground(piece.high, piece.into.as_ref()));
    let pieces: Vec<Job> = std::iter::once(job).chain(joined).collect();
    // A piece already held needs no bytes of the file: it is served from
    // there, and the run of neighbours read at once ends before it.
    let cached: Vec<bool> = pieces.iter().map(|piece| held(&piece.request)).collect();
    let n = pieces.len();
    let mut pieces = pieces.into_iter();
    let mut lanes = None;
    let mut at = 0;
    READ_FOREGROUND.set(foreground);
    while at < n {
        let end = if cached[at] { at + 1 } else { (at..n).find(|&k| cached[k]).unwrap_or(n) };
        let run: Vec<Job> = pieces.by_ref().take(end - at).collect();
        at = end;
        // The lock is never held across a file read or a decode.
        drop(lanes.take());
        // The read at once is the first piece's running time; the others
        // wait until their own decoding starts.
        let Some(first) = run.first() else { break };
        stats::started(first.queued);
        let first = (first.submitted.elapsed(), std::time::Instant::now());
        let mut bytes = if run.len() > 1 { read_run(&run) } else { None };
        let last = run.len() - 1;
        for (k, piece) in run.into_iter().enumerate() {
            drop(lanes.take());
            let (waited, begun) = if k == 0 {
                first
            } else {
                stats::started(piece.queued);
                (piece.submitted.elapsed(), std::time::Instant::now())
            };
            let given = bytes.as_ref().and_then(|(buf, base)| piece_bytes(buf, *base, &piece.request));
            let result = execute(&piece.request, piece.into.as_ref(), given);
            read_done();
            if k == last {
                // Freed before the group's last piece gives its staging back,
                // so `staged` is never below the memory held.
                bytes = None;
            }
            lanes = Some(complete(scheduler, piece, result, waited, begun));
        }
    }
    READ_FOREGROUND.set(false);
    lanes.unwrap_or_else(|| scheduler.lock())
}

/// A read's end once it ran: its staging and mip buffer, its file reference,
/// then under the scheduler's lock its place in the status order, the reads'
/// line and the wakes. Returns the lock.
fn complete(
    scheduler: &Scheduler,
    mut job: Job,
    result: Result<Served, HRESULT>,
    waited: std::time::Duration,
    begun: std::time::Instant,
) -> MutexGuard<'_, Lanes> {
    // Release source staging budget before synchronous mip landing so another
    // queued read can enter staging without waiting on GPU upload scheduling.
    if matches!(job.into, Some(Destination::Buffer(_))) && job.staging > 0 {
        let mut lanes = scheduler.lock();
        lanes.release_staging(&mut job);
        scheduler.wake_staging(&mut lanes);
    }
    // A read into a mip handle's transient buffer: its bytes are in
    // (or failed), and the buffer it completes is detiled and its copy
    // queued here, before the status entry after it is written
    // (`Lanes::finish`): a view the title writes after the status never
    // names a level whose copy is not queued. Its hold on the buffer's
    // memory goes with it.
    if let Some(into) = job.into.take() {
        bogdy_gpu::mips::landed(into, result.is_ok());
    }
    stats::finished(&job.request, *result.as_ref().unwrap_or(&Served::Failed));
    let (ran, bytes) = (begun.elapsed(), u64::from(job.request.destination_size));
    // Release the file handle before taking the scheduler lock and before
    // `Lanes::finish` publishes status completion (bogdy #5461).
    job.request.release_file();
    let mut lanes = scheduler.lock();
    lanes.finish(&job, result.map(drop));
    late::read(waited, ran, bytes, lanes.lanes.values().map(|l| l.reads.len()).sum());
    scheduler.wake_staging(&mut lanes);
    if lanes.finished_waiters > 0 {
        scheduler.finished.notify_all();
    }
    lanes
}

/// Whether the RAM cache or the store holds a request's decoded bytes, so
/// bytes read for it would go unused. Only looks: no counter and no
/// second-chance mark, so asking changes nothing [`execute`] decides after.
fn held(request: &Request) -> bool {
    inflate_cache::holds(request) || store::holds(request, file_id(request))
}

/// Reads a run of neighbouring requests of one file at once, the gaps between
/// them included; with where in the file the bytes start. `None` if the run
/// passes the file's recorded end, or if the read fails (counted: `split`):
/// each request then reads its own bytes, and fails alone, as alone.
fn read_run(run: &[Job]) -> Option<(Scratch, u64)> {
    let (first, last) = (&run.first()?.request, &run.last()?.request);
    let file = first.file_source()?;
    // SAFETY: every request of the run holds a reference on the file until
    // its own end, after this read.
    let entry = &unsafe { &*file }.state;
    let start = first.offset;
    let end = last.offset.checked_add(u64::from(last.source_size))?;
    if entry.length.is_none_or(|len| end > len) {
        return None;
    }
    let span = end.checked_sub(start)?;
    let bytes = usize::try_from(span).ok().and_then(|n| Scratch::read(n).ok()).and_then(|mut bytes| {
        read_at(entry, &mut bytes, start).ok()?;
        Some(bytes)
    });
    match bytes {
        Some(bytes) => {
            late::joined(run.len(), span);
            Some((bytes, start))
        }
        None => {
            late::split();
            None
        }
    }
}

/// A request's own bytes in a run's read starting at `base` in the file.
fn piece_bytes<'a>(bytes: &'a [u8], base: u64, request: &Request) -> Option<&'a [u8]> {
    let from = usize::try_from(request.offset.checked_sub(base)?).ok()?;
    bytes.get(from..from.checked_add(request.source_size as usize)?)
}

/// `SUSPECT_NV_DSTORAGE_YIELD_MS=N` (experimental; unset or 0: off): after each
/// read, a decompression worker waits (in 0.25 ms steps, at most N ms, 20 at
/// most) while a submission of the title is waiting for the translators of its
/// lists, so the twelve workers do not share the processors with the six threads
/// the frame is waiting for. Reads are only delayed, never dropped or reordered.
fn yield_cap_ms() -> u64 {
    static CAP: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *CAP.get_or_init(|| {
        let ms = yield_ms_for(std::env::var("SUSPECT_NV_DSTORAGE_YIELD_MS").ok().as_deref());
        if ms != 0 {
            tracing::info!(ms, "dstorage: workers yield to the list translators while a submission waits (SUSPECT_NV_DSTORAGE_YIELD_MS)");
        }
        ms
    })
}

fn yield_ms_for(asked: Option<&str>) -> u64 {
    asked.and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(0).min(20)
}

fn yield_to_translators() {
    let end = std::time::Instant::now() + std::time::Duration::from_millis(yield_cap_ms());
    while bogdy_gpu::thin_submitting() && std::time::Instant::now() < end {
        std::thread::sleep(std::time::Duration::from_micros(250));
    }
}

impl Lanes {
    /// Burst workers only admit work when queued reads build up past the burst
    /// threshold or a High/Realtime lane (`class >= 2`) is waiting while the
    /// primary workers are occupied. Declining due to low load must not mark
    /// staging as starved or count a refusal.
    fn start_for(&mut self, burst: bool, guard: bool, work: &Condvar) -> Option<Job> {
        if burst && !self.burst_needed() {
            return None;
        }
        let job = self.start_read(burst, guard)?;
        if !burst {
            self.busy_primaries += 1;
            // A helper can wake on submit, see an idle primary, and sleep
            // again. Taking the last primary changes that predicate too.
            if self.busy_primaries == self.primary_workers && self.burst_needed() {
                work.notify_all();
            }
        }
        Some(job)
    }

    fn burst_needed(&self) -> bool {
        let Some(threshold) = self.burst_threshold else { return false };
        let busy = self.busy_primaries >= self.primary_workers;
        let mut waiting = 0;
        self.lanes.values().any(|lane| {
            waiting += lane.reads.len();
            waiting >= threshold || (busy && lane.class >= 2 && !lane.reads.is_empty())
        })
    }

    #[cfg(test)]
    fn start(&mut self) -> Option<Job> {
        self.start_for(false, false, &Condvar::new())
    }

    /// Starts the next read of the class with the least virtual time, from
    /// its lane that has started the fewest bytes, if the staging buffer
    /// has room for it (or nothing else holds any). If the winning lane's
    /// front request exceeds remaining staging, allows up to `MAX_HOL_BYPASS`
    /// smaller front requests from other lanes to bypass, then pauses bypasses
    /// until in-flight staging drains enough for the blocked winner (or
    /// `staged == 0` for oversized requests).
    fn start_read(&mut self, burst: bool, guard: bool) -> Option<Job> {
        let clock = self.clock;
        let staged = self.staged;
        let staging = self.staging;
        let turn = self.turns();
        // Ring lanes of a class tie on their shared clock with `oldest`, so
        // the sequence number puts the oldest batch first.
        let key = |l: &Lane, seq: u64| (clock[l.class], l.class, turn(l), seq);
        let fits = |bytes: u64| staged == 0 || staged.saturating_add(bytes) <= staging;

        // A full worker probe must never transfer one request's wait to a
        // different lane. Serve fronts at the bypass bound first, breaking
        // ties by the same weighted order as ordinary work.
        let ((can_bypass, _), winner, bytes) = self
            .lanes
            .iter()
            .filter_map(|(&id, l)| {
                let (seq, req, ..) = l.reads.front()?;
                let order = (l.bypasses < MAX_HOL_BYPASS, key(l, *seq));
                Some((order, id, staging_bytes(req)))
            })
            .min_by_key(|&(k, ..)| k)?;

        let id = if fits(bytes) {
            winner
        } else {
            let next = if can_bypass {
                self.lanes
                    .iter()
                    .filter_map(|(&id, l)| {
                        let (seq, req, ..) = l.reads.front()?;
                        fits(staging_bytes(req)).then_some((key(l, *seq), id))
                    })
                    .min_by_key(|&(k, _)| k)
            } else {
                None
            };
            let Some((admitted, id)) = next else {
                if !can_bypass {
                    stats::capped_probe();
                }
                self.starved = true;
                self.publish_pressure();
                stats::refused();
                return None;
            };

            // Every earlier front was skipped for lack of space. Count only
            // actual starts, never failed probes or a priority change.
            for lane in self.lanes.values_mut() {
                if let Some((seq, ..)) = lane.reads.front()
                    && key(lane, *seq) < admitted
                {
                    lane.bypasses += 1;
                    stats::bypassed(lane.bypasses);
                }
            }
            id
        };
        let lane = self.lanes.get_mut(&id)?;
        let class = lane.class;
        let (seq, request, submitted, into) = lane.reads.pop_front()?;
        lane.destinations.pop_front();
        if lane.bypasses >= MAX_HOL_BYPASS {
            stats::capped_start();
        }
        lane.bypasses = 0;
        let mut taken = staging_bytes(&request);
        lane.running.insert(seq, request.address_destination());
        let mut size = charge(&request);
        // The reads that continue this one in its file join it, so the disk,
        // limited by its number of reads more than by their bytes, gets one
        // read for them all. Each enters `running` here, as a read alone, so
        // status order, closing and the pager's question see it until its
        // own end. A start that overtakes a blocked front takes one read only,
        // so the bypass limit keeps its meaning.
        let mut with = Vec::new();
        let (start, mut last, mut decoded) = (request.offset, *request, u64::from(request.destination_size));
        while let Some((_, next, ..)) = lane.reads.front() {
            let Some(gap) = last.gap_after(next) else { break };
            // Counted with joining off too: what joining could save.
            late::adjacent();
            let grow = gap + u64::from(next.source_size);
            // `gap_after` checked that the end fits in `u64`.
            let span = next.offset + u64::from(next.source_size) - start;
            if self.join == 0
                || id != winner
                || with.len() + 1 >= MAX_PIECES
                || span > self.join
                || decoded + u64::from(next.destination_size) > MAX_DECODED
                || staged + taken + grow > staging
            {
                break;
            }
            let Some((seq, next, submitted, into)) = lane.reads.pop_front() else { break };
            lane.running.insert(seq, next.address_destination());
            taken += grow;
            size += charge(&next);
            decoded += u64::from(next.destination_size);
            last = *next;
            with.push(Job {
                lane: id,
                seq,
                burst,
                request: next,
                into,
                staging: 0,
                queued: submitted.stamp,
                submitted: submitted.at,
                with: Vec::new(),
                more: true,
                high: class >= 2,
                boost: ReadBoost::None,
            });
        }
        // The whole span, gaps included, is held until the last piece gives
        // it back, after the group's buffer is gone ([`serve`]).
        self.staged += taken;
        let staging = match with.last_mut() {
            Some(last) => {
                (last.staging, last.more) = (taken, false);
                0
            }
            None => taken,
        };
        self.now = self.clock[class];
        self.clock[class] += size * COST[class];
        // The clock its turn came from (`turns`) is the one charged.
        if self.oldest && lane.capacity >= RING {
            self.lane_now[class] = self.ring_clock[class];
            self.ring_clock[class] += size;
        } else {
            self.lane_now[class] = lane.clock;
            lane.clock += size;
        }
        // No other lane can change under the scheduler lock. The queue
        // depth before this pop is exactly one above the published depth.
        let (remaining, stream_yield) = self.publish_pressure();
        Some(Job {
            lane: id,
            seq,
            burst,
            request,
            into,
            staging,
            queued: submitted.stamp,
            submitted: submitted.at,
            more: !with.is_empty(),
            with,
            high: class >= 2,
            boost: ReadBoost::for_read(burst, remaining + 1, class, submitted.at.elapsed(), stream_yield, guard),
        })
    }

    /// A lane's turn within its class: the bytes it has started, or with
    /// `oldest` for a ring lane the bytes the ring's lanes of the class have.
    fn turns(&self) -> impl Fn(&Lane) -> u64 + use<> {
        let (oldest, ring) = (self.oldest, self.ring_clock);
        move |l: &Lane| if oldest && l.capacity >= RING { ring[l.class] } else { l.clock }
    }

    fn release_staging(&mut self, job: &mut Job) {
        self.staged -= std::mem::take(&mut job.staging);
    }

    fn finish(&mut self, job: &Job, result: Result<(), HRESULT>) {
        // A group holds its worker once, until its last piece.
        if !job.burst && !job.more {
            self.busy_primaries -= 1;
        }
        self.staged -= job.staging;
        if let Some(lane) = self.lanes.get_mut(&job.lane) {
            lane.running.remove(&job.seq);
            if let Err(hr) = result {
                lane.failures.insert(job.seq, hr);
            }
            lane.flush(&mut self.batches);
        }
        self.publish_pressure();
    }

    /// Moves a queue's enqueued commands to the workers (on the title's
    /// Submit, or because the queue fills). Returns whether any lane has
    /// reads waiting, including the ones just added. Status entries are
    /// completed here or by a finishing read.
    fn submit(&mut self, id: u64) -> bool {
        let Some((class, capacity)) = self.lanes.get(&id).map(|l| (l.class, l.capacity)) else {
            return self.reads_waiting();
        };
        // A class that had nothing waiting starts from now, not from the
        // credit it left behind.
        if !self
            .lanes
            .values()
            .any(|l| l.class == class && !l.reads.is_empty())
        {
            self.clock[class] = self.clock[class].max(self.now);
        }
        // So does the ring as a whole when it shares one clock.
        let shared = self.oldest && capacity >= RING;
        if shared && !self.lanes.values().any(|l| l.class == class && l.capacity >= RING && !l.reads.is_empty()) {
            self.ring_clock[class] = self.ring_clock[class].max(self.lane_now[class]);
        }
        let Some(lane) = self.lanes.get_mut(&id) else {
            return self.reads_waiting();
        };
        if !shared && lane.reads.is_empty() {
            lane.clock = lane.clock.max(self.lane_now[class]);
        }
        let submitted = Submission {
            stamp: Stamp::now(),
            at: Instant::now(),
        };
        let ring = lane.capacity >= RING;
        // Reuse the lane's allocation across batches (upstream #1984).
        let mut batch = lane.unsubmitted.lock().unwrap_or_else(|e| e.into_inner());
        tracing::trace!(commands = batch.commands.len(), "dstorage: submit");
        for command in batch.commands.drain(..) {
            let seq = self.next_seq;
            self.next_seq += 1;
            match command {
                Command::Read(request, into) => {
                    lane.since_status += 1;
                    lane.destinations.push(request.address_destination());
                    lane.reads.push_back((seq, request, submitted, into));
                }
                Command::Status(mut status) => {
                    // A status after no reads ends no batch of the title's.
                    if ring && std::mem::take(&mut lane.since_status) != 0 {
                        self.batches.push(seq, id, submitted.at);
                    }
                    status.submitted = submitted.stamp;
                    lane.statuses.push_back((seq, status));
                }
            }
        }
        batch.destinations.clear();
        batch.limit = lane.room();
        drop(batch);
        lane.flush(&mut self.batches);
        let (waiting, _) = self.publish_pressure();
        stats::depth(waiting);
        waiting != 0
    }

    /// Whether any lane has a submitted read no worker has started: work a
    /// woken worker could take (or, short of staging, record as starved).
    fn reads_waiting(&self) -> bool {
        self.lanes.values().any(|l| !l.reads.is_empty())
    }

    // The scheduler lock already serializes lane fronts. Publish only scalars,
    // never call into the GPU device or take a second queue lock here.
    // Always forward pressure. The GPU owns its publication policy and
    // returns the legacy yield switch. The reader guard never enables shedding.
    fn publish_pressure(&self) -> (usize, bool) {
        let mut waiting = 0;
        let mut oldest: Option<std::time::Instant> = None;
        let mut urgent = false;
        for lane in self.lanes.values() {
            if let Some((_, _, submitted, _)) = lane.reads.front() {
                waiting += lane.reads.len();
                oldest = Some(submitted.at.min(oldest.unwrap_or(submitted.at)));
                urgent |= lane.class >= 2;
            }
        }
        let enabled = bogdy_gpu::list::update_dstorage_pressure(waiting, oldest, urgent);
        (waiting, enabled)
    }
}

impl Lane {
    fn new(priority: i8, capacity: u16) -> Lane {
        let capacity = usize::from(capacity.max(2)) - 1;
        Lane {
            // 4 priority classes: -1=Low(0), 0=Normal(1), 1=High(2), 2=Realtime(3) (upstream #4014).
            class: priority.clamp(-1, 2).wrapping_add(1) as usize,
            capacity,
            clock: 0,
            bypasses: 0,
            unsubmitted: Arc::new(Mutex::new(Batch {
                commands: Vec::new(),
                destinations: Destinations::default(),
                limit: capacity,
                closed: false,
            })),
            reads: VecDeque::new(),
            destinations: Destinations::default(),
            statuses: VecDeque::new(),
            running: BTreeMap::new(),
            failures: BTreeMap::new(),
            since_status: 0,
        }
    }

    /// Space for unsubmitted commands, keeping one console slot free.
    fn room(&self) -> usize {
        self.capacity
            .saturating_sub(self.reads.len() + self.statuses.len() + self.running.len())
    }

    /// Writes the status entries whose earlier reads have all finished; a
    /// ring lane's ends its batch in `batches`.
    fn flush(&mut self, batches: &mut Batches) {
        let mut ended = false;
        while let Some(&(seq, _)) = self.statuses.front() {
            let waiting = self.reads.front().map(|r| r.0);
            if waiting.into_iter().chain(self.running.first_key_value().map(|r| *r.0)).any(|s| s < seq) {
                break;
            }
            let Some((_, status)) = self.statuses.pop_front() else {
                break;
            };
            let later = self.failures.split_off(&seq);
            let first = std::mem::replace(&mut self.failures, later)
                .into_values()
                .next();
            status
                .entry()
                .store(first.unwrap_or(S_OK), Ordering::Release);
            stats::status_written(status.submitted);
            if self.capacity >= RING {
                batches.end(seq);
                ended = true;
            }
        }
        if ended {
            batches.ready(std::time::Instant::now(), late::batch);
        }
    }
}

/// Memory sources are borrowed. Ordinary plain reads use the worker's
/// bounded scratch allowance. Larger bounce buffers still need admission
/// control because Scratch's retention cap does not bound allocations.
fn staging_bytes(request: &Request) -> u64 {
    if request.options & MEMORY_SOURCE != 0
        || (request.options & (ZLIB | BCPACK) == 0
            && request.source_size as usize <= scratch::RETAIN_CAP)
    {
        0
    } else {
        u64::from(request.source_size)
    }
}

/// What a read costs in the round robin: its larger side, at least 1.
fn charge(request: &Request) -> u64 {
    u64::from(request.destination_size.max(request.source_size)).max(1)
}

/// Notifies `bogdy_gpu::mips` that an unrun read's transient mip buffer failed
/// so its buffer and open mip-change counter are released. Must be called
/// without holding the scheduler lock.
fn drop_unrun(command: Command) {
    if let Command::Read(_, Some(into)) = command {
        bogdy_gpu::mips::landed(into, false);
    }
}

/// Ends a queue: what was not started is dropped, and this waits for the
/// reads already running (they write title memory).
fn close_lane(id: u64) {
    let Some(scheduler) = scheduler() else {
        return;
    };
    scheduler.close_lane(id);
}

impl Scheduler {
    fn close_lane(&self, id: u64) {
        let mut dropped = Vec::new();
        let mut dropped_requests = Vec::new();
        let mut lanes = self.lock();
        let Some(lane) = lanes.lanes.get_mut(&id) else {
            return;
        };
        let pending = {
            let mut batch = lane.unsubmitted.lock().unwrap_or_else(|e| e.into_inner());
            batch.closed = true;
            batch.destinations.clear();
            std::mem::take(&mut batch.commands)
        };
        for command in pending {
            if let Command::Read(r, into) = command {
                dropped_requests.push(r);
                if let Some(into) = into {
                    dropped.push(into);
                }
            }
        }
        let had_reads = !lane.reads.is_empty();
        for (_, r, _, into) in lane.reads.drain(..) {
            dropped_requests.push(r);
            if let Some(into) = into {
                dropped.push(into);
            }
        }
        lane.destinations.clear();
        lane.statuses.clear(); // releases their arrays
        // Its open batches never end: they must not hold back the later ones.
        lanes.batches.forget(id);
        lanes.batches.ready(std::time::Instant::now(), late::batch);
        if had_reads {
            lanes.publish_pressure();
            // A removed front may have been holding back other lanes. Wake
            // them before waiting for this lane's own outstanding reads.
            self.wake_staging(&mut lanes);
        }
        while lanes.lanes.get(&id).is_some_and(|l| !l.running.is_empty()) {
            lanes.finished_waiters += 1;
            lanes = self
                .finished
                .wait(lanes)
                .unwrap_or_else(|e| e.into_inner());
            lanes.finished_waiters -= 1;
        }
        lanes.lanes.remove(&id);
        if lanes.finished_waiters > 0 {
            self.finished.notify_all();
        }
        drop(lanes);
        drop(dropped_requests);
        for into in dropped {
            bogdy_gpu::mips::landed(into, false);
        }
    }
}

/// A read request as the title builds it, 0x48 bytes.
#[repr(C)]
#[derive(Clone, Copy)]
struct Request {
    options: u64,
    /// An address, or with `PAGE_DESTINATION` an array of 64 KiB page
    /// numbers (such a request fails, [`execute`]).
    destination: *mut c_void,
    /// With `PAGE_DESTINATION`, the low 16 bits are where in the first page
    /// the destination starts.
    _page_offset: u64,
    destination_size: u32,
    /// Our file object, or with `MEMORY_SOURCE` an address.
    source: *const c_void,
    offset: u64,
    source_size: u32,
    /// Compressed size between two decompression stages; unused here.
    intermediate_size: u32,
    /// Matched by cancellation; the title leaves it 0.
    tag: u64,
    name: *const c_char,
}

impl Request {
    /// The range of title memory the read writes, if it names it by address
    /// (not with `PAGE_DESTINATION`).
    fn address_destination(&self) -> Option<(usize, usize)> {
        (self.options & PAGE_DESTINATION == 0).then_some((self.destination as usize, self.destination_size as usize))
    }

    /// Our file object for a file-backed request (`None` for memory sources,
    /// unsupported options that never dereference `source`, or null; bogdy #5461).
    fn file_source(&self) -> Option<*mut Instance<File>> {
        (self.options & !(ZLIB | BCPACK) == 0 && !self.source.is_null())
            .then(|| self.source.cast_mut().cast())
    }

    /// How far `next` starts past the end of this request's source, when it
    /// reads on in the same file at most [`MAX_GAP`] later. `None` for another
    /// file, a memory source, a page destination or unsupported options
    /// ([`Request::file_source`]), an empty source, an end past `u64`, a
    /// repeat, an overlap or a step back.
    fn gap_after(&self, next: &Request) -> Option<u64> {
        let (Some(file), Some(other)) = (self.file_source(), next.file_source()) else {
            return None;
        };
        if file != other || self.source_size == 0 || next.source_size == 0 {
            return None;
        }
        let end = self.offset.checked_add(u64::from(self.source_size))?;
        next.offset.checked_add(u64::from(next.source_size))?;
        next.offset.checked_sub(end).filter(|&gap| gap <= MAX_GAP)
    }
}

/// The widest gap between two neighbouring requests: the title's enqueue
/// loop sizes a source as the distance to the next entry less a 12-bit pad
/// (0x144FFD6DC-0x144FFD6FB), so its neighbours are never further apart.
const MAX_GAP: u64 = 4096;

/// A queued read request, holding a reference on its file source (if any) so
/// releasing an `IDStorageFile` after enqueueing cannot free it while the
/// request is still queued or running (bogdy #5461).
struct QueuedRequest {
    request: Request,
}

impl QueuedRequest {
    fn new(request: Request) -> Self {
        if let Some(file) = request.file_source() {
            add_ref_instance(file);
        }
        Self { request }
    }

    /// Releases the held file reference early (outside the scheduler lock and
    /// before status completion is published).
    fn release_file(&mut self) {
        if let Some(file) = self.request.file_source() {
            self.request.source = std::ptr::null();
            release(file);
        }
    }
}

impl Drop for QueuedRequest {
    fn drop(&mut self) {
        self.release_file();
    }
}

impl std::ops::Deref for QueuedRequest {
    type Target = Request;

    fn deref(&self) -> &Request {
        &self.request
    }
}

/// Whether a read the layer serves, enqueued and not finished or dropped,
/// writes title memory in `[at, at + len)` by address: the streaming
/// allocator's question before it hands a released block out again
/// (`bogdy_gpu::pager` `install`).
pub fn destination_in_flight(at: usize, len: usize) -> bool {
    let Some(scheduler) = scheduler() else {
        return false;
    };
    in_flight(&scheduler.lock(), at, len)
}

fn in_flight(lanes: &Lanes, at: usize, len: usize) -> bool {
    let end = at.saturating_add(len.max(1));
    let meets = |d: Option<(usize, usize)>| d.is_some_and(|(a, n)| a < end && at < a.saturating_add(n.max(1)));
    lanes.lanes.values().any(|l| {
        let pending = {
            let batch = l.unsubmitted.lock().unwrap_or_else(|e| e.into_inner());
            batch.destinations.any(batch.commands.len(), at, end, |range| {
                batch.commands[range]
                    .iter()
                    .any(|c| matches!(c, Command::Read(r, _) if meets(r.address_destination())))
            })
        };
        pending
            || l.destinations.any(l.reads.len(), at, end, |range| {
                l.reads.range(range).any(|r| meets(r.1.address_destination()))
            })
            || l.running.values().any(|&d| meets(d))
    })
}

// Request options.
/// Inflate zlib (RFC 1950) data.
const ZLIB: u64 = 1;
/// Bits 1-4: decode BCPack data of this BC format number (0: none).
const BCPACK: u64 = 0xf << 1;
/// The destination is physical pages: the title's streaming pager's pool
/// named its pages so, and it does not run (`bogdy_gpu::pager`), so every
/// read names its destination by address. A request with it fails, said
/// once ([`execute`]).
const PAGE_DESTINATION: u64 = 1 << 21;
const MEMORY_SOURCE: u64 = 1 << 22;
// Bits 5-20 select a further transform, bit 23 a source in physical pages;
// The title's packages need neither, so requests with them fail.

enum Command {
    /// A read, with where its address destination lies, asked at its
    /// enqueue (`bogdy_gpu::mips::destination`; none for page
    /// destinations): from then on the request names that memory, and one
    /// in a mip handle's transient buffer holds the buffer's memory until
    /// the request has run (`bogdy_gpu::mips::landed`) or is dropped
    /// unrun (a queue closed).
    Read(QueuedRequest, Option<Destination>),
    Status(Status),
}


/// A status entry to write, holding a reference on its array.
struct Status {
    array: Array,
    index: u32,
    /// When the title submitted it.
    submitted: Stamp,
}

impl Drop for Status {
    fn drop(&mut self) {
        release(self.array);
    }
}

impl Status {
    fn entry(&self) -> &AtomicI32 {
        // SAFETY: we hold a reference; the index was checked when enqueued.
        &unsafe { &*self.array }.state.entries[self.index as usize]
    }
}

extern "system" fn enqueue_request(this: QueueRef, request: *const Request) {
    // SAFETY: the title passes its request (null tolerated).
    let Some(&request) = (unsafe { request.as_ref() }) else {
        return;
    };
    let into = request
        .address_destination()
        .map(|(at, len)| bogdy_gpu::mips::destination(at, len));
    queue(this, Command::Read(QueuedRequest::new(request), into));
}

extern "system" fn enqueue_status(this: QueueRef, array: Array, index: u32) {
    // SAFETY: the title passes an array we created (null tolerated).
    let Some(entries) = (unsafe { array.as_ref() }).map(|a| &a.state.entries) else {
        return;
    };
    let Some(entry) = entries.get(index as usize) else {
        tracing::warn!(index, "dstorage: status entry out of range");
        return;
    };
    entry.store(E_PENDING, Ordering::Release);
    add_ref_instance(array);
    queue(
        this,
        Command::Status(Status {
            array,
            index,
            submitted: Stamp::now(),
        }),
    );
}

/// Adds a command to the queue; blocks while the queue is full. A queue's
/// requests start at the title's Submit and not before.
///
/// The title fills a batch of up to 4,095 requests into a queue of 4,159
/// (`g_xmem_stream_batch_request_limit` 4095, set by sub_1428CB7D0; the
/// queue line in the log says its capacity) and only at its own Submit
/// (`xmem_pager_submit_vfn` 0x1400E88F0) makes their destinations: first
/// `xmem_pager_flush` 0x140F2C470 maps the batch's pages in its CPU window
/// (`XMemMapPhysicalPagesScatter`) and its GPU window (the page-mapping
/// copies) and writes each mapped page's physical frame into
/// `g_xmem_pager_page_frames` (`xmem_pager_set_page_frame` 0x1455AA6A0,
/// called only there), the array a page-destination request names; then
/// it enqueues the status entry and submits. A request started before
/// that reads the page array of the last mapping of those pages (no code
/// clears an entry when a page is unmapped: `xmem_pager_take_page_frame`
/// 0x14221BA60 leaves it) or zeros (`filled`), and an address destination
/// in the CPU window is written before its pages are mapped there: the
/// bytes go to the pages of the range's previous owner, and the pages the
/// title's resource gets keep what they held. The title sees the request
/// complete all the same and places the resource.
///
/// A queue submits on its own only when it is full and the title could
/// otherwise wait for room forever (never with the title's batches, which
/// fit).
fn queue(this: QueueRef, command: Command) {
    // SAFETY: a queue we created and the title still holds.
    let queue = &unsafe { &*this }.state;
    let Some(scheduler) = scheduler() else {
        drop_unrun(command);
        return;
    };
    scheduler.enqueue(queue.id, &queue.unsubmitted, command);
}

impl Scheduler {
    fn enqueue(&self, id: u64, pending: &Mutex<Batch>, command: Command) {
        {
            let mut batch = pending.lock().unwrap_or_else(|e| e.into_inner());
            if !batch.closed && batch.commands.len() < batch.limit {
                batch.push(command);
                return;
            }
        }
        let mut lanes = self.lock();
        loop {
            let Some(lane) = lanes.lanes.get(&id) else {
                break;
            };
            let mut batch = pending.lock().unwrap_or_else(|e| e.into_inner());
            if batch.closed {
                break;
            }
            // A completion since the last submit may have freed slots.
            // Never flush a batch early against a stale capacity estimate.
            batch.limit = lane.room();
            if batch.commands.len() < batch.limit {
                batch.push(command);
                return;
            }
            let submit = !batch.commands.is_empty();
            drop(batch);
            if submit {
                lanes.submit(id);
                self.work.notify_all();
                continue;
            }
            lanes.finished_waiters += 1;
            lanes = self.finished.wait(lanes).unwrap_or_else(|e| e.into_inner());
            lanes.finished_waiters -= 1;
        }
        drop(lanes);
        drop_unrun(command);
    }
}

extern "system" fn submit(this: QueueRef) {
    let _zone = bogdy_tracy::zone!("dstorage: the title submits");
    // SAFETY: as above.
    let id = unsafe { &*this }.state.id;
    let Some(scheduler) = scheduler() else {
        return;
    };
    scheduler.submit_explicit(id);
}

impl Scheduler {
    /// The title's own Submit: the batch goes to the workers through
    /// [`Lanes::submit`] (flush, clocks and pressure as for any submit),
    /// and the workers are woken unless the batch added no read and no
    /// read waits on any lane. Returns whether it woke them.
    ///
    /// Skipping that empty wake is adapted from recompdev/tequila v0.3.0
    /// (49973e7, GPL-3.0), after larp-more-better (GPL-3.0-or-later),
    /// narrowed to the explicit Submit: a full queue's automatic submit
    /// ([`Scheduler::enqueue`]) always wakes. A status-only batch has
    /// nothing for a worker to start: its entries are written by
    /// [`Lane::flush`] here or by the finish of an earlier read, which has
    /// its own wakes. A backlog keeps the broadcast.
    fn submit_explicit(&self, id: u64) -> bool {
        let mut lanes = self.lock();
        let wake = lanes.submit(id);
        // Workers recheck the lane predicate under this lock. Release it first
        // so a woken worker can start a read without contending with Submit.
        drop(lanes);
        if wake {
            self.work.notify_all();
        }
        wake
    }
}

/// Ends the queue whatever its reference count: what was not started never
/// completes, and this returns once the reads already running have
/// finished. The title calls this, not `Release`.
extern "system" fn close(this: QueueRef) {
    // SAFETY: as above.
    close_lane(unsafe { &*this }.state.id);
}

fn basename(path: &str) -> &str {
    path.rsplit(['/', '\\', ':']).next().unwrap_or_default()
}

/// Says why a request failed; its result.
#[cold]
fn fail(request: &Request, hr: HRESULT, why: &str) -> HRESULT {
    fail_with_read(request, hr, why, None)
}

#[cold]
fn fail_with_read(request: &Request, hr: HRESULT, why: &str, read: Option<usize>) -> HRESULT {
    tracing::warn!(
        options = format_args!("{:#x}", request.options),
        archive = request
            .file_source()
            .and_then(|_| file_id(request))
            .and_then(store::FileId::basename),
        offset = request.offset,
        source_size = request.source_size,
        read,
        destination_size = request.destination_size,
        intermediate_size = request.intermediate_size,
        tag = request.tag,
        name = basename(&text(request.name)),
        hr = format_args!("{:#010x}", hr as u32),
        "dstorage: request failed: {why}"
    );
    hr
}

/// Reads, inflates and/or unpacks, and writes one request; how it was
/// served. `given`: its source bytes, read with its neighbours ([`serve`]).
fn execute<'a>(request: &'a Request, into: Option<&Destination>, given: Option<&'a [u8]>) -> Result<Served, HRESULT> {
    let _zone = bogdy_tracy::zone!("dstorage: request", "{} B", request.destination_size);
    let options = request.options;
    let fail = |hr: HRESULT, why: &str| fail(request, hr, why);
    if options & PAGE_DESTINATION != 0 {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            tracing::error!(
                options = format_args!("{options:#x}"),
                destination_size = request.destination_size,
                name = basename(&text(request.name)),
                "dstorage: requests that name their destination by physical pages are not supported: they fail \
                 with their destinations unwritten"
            );
        });
        return Err(E_NOTIMPL);
    }
    if options & !(ZLIB | BCPACK | MEMORY_SOURCE) != 0 {
        return Err(fail(E_NOTIMPL, "unsupported options"));
    }
    if request.source.is_null() || request.destination.is_null() {
        return Err(fail(E_INVALIDARG, "no source or destination"));
    }
    let bc = ((options & BCPACK) >> 1) as u8;
    let size = request.destination_size as usize;
    if options & (ZLIB | BCPACK) == 0 {
        if request.source_size > request.destination_size {
            return Err(fail(E_INVALIDARG, "source larger than destination"));
        }
        let size = request.source_size as usize;
        if matches!(into, None | Some(Destination::Refused)) {
            return Err(fail(E_INVALIDARG, "copying"));
        }
        // A mip hold pins private, unguarded memory until landed(). A
        // failed read may write a prefix, but landed(false) discards the
        // entire buffer. Keep range validation and the exact-read retries.
        // Bytes read with their neighbours ([`serve`]) are copied from `given`.
        if options & MEMORY_SOURCE == 0 && given.is_none() && matches!(into, Some(Destination::Buffer(_))) {
            check_file_range(request)?;
            return stats::timed(Phase::Write, || {
                into_destination(request, into, size, |out| {
                    if !out.is_empty() {
                        read_into(request, out)?;
                    }
                    Ok(size)
                })
            })
            .map(|()| Served::Plain);
        }
        // A file read into a title address is the kernel's write, and the
        // kernel does not fault into the GPU side's guard: a block guarded
        // again between `kernel_write_begins` and the read (the guard over all
        // the views of a page protects other views from other threads) made
        // the read fail with ERROR_INVALID_USER_BUFFER, and the title stops
        // at the failed request (runs amd-C and amd-C2, seconds after the
        // world's first frame). It is read beside and copied in: our copy
        // faults into the guard like the title's own writes.
        let bytes = if options & MEMORY_SOURCE == 0 {
            Some(read_source(request, given)?)
        } else {
            None
        };
        return stats::timed(Phase::Write, || {
            into_destination(request, into, size, |out| {
                if let Some(data) = &bytes {
                    out.copy_from_slice(data);
                    return Ok(size);
                }
                read_into(request, out).map(|()| size)
            })
        })
        .map(|()| Served::Plain)
        .map_err(|hr| fail(hr, "copying"));
    }
    let miss = match inflate_cache::lookup(request) {
        inflate_cache::Lookup::Hit(bytes) => {
            let entry = inflate_cache::Entry::Decoded(bytes);
            return write_decoded(request, into, None, |out| entry.fill(request, out));
        }
        inflate_cache::Lookup::Miss(miss) => Some(miss),
        inflate_cache::Lookup::Direct => None,
    };
    let tables = if bc != 0 { Some(bcpack_tables()?) } else { None };
    // Probe the store before reading the archive or allocating decode space.
    let wanted = store::wanted(request, file_id(request));
    let stored = wanted.as_ref().and_then(|w| stats::timed(Phase::Store, || w.get()));
    if let (Some(wanted), Some(stored)) = (&wanted, stored) {
        let bytes = stored.bytes();
        if store::check() {
            let mut decoded = vec![0; size];
            let n = unpacked_source(request, bc, given)
                .and_then(|source| unpack(request, bc, tables, &source, &mut decoded))
                .ok();
            wanted.checked(request, bytes, n.map(|n| &decoded[..n]));
        }
        let n = bytes.len().min(size);
        stats::timed(Phase::Write, || {
            into_destination(request, into, size, |out| {
                out[..n].copy_from_slice(&bytes[..n]);
                Ok(n)
            })
        })?;
        if let Some(miss) = miss {
            miss.remember_stored(bytes);
        }
        return Ok(Served::Stored);
    }
    let source = unpacked_source(request, bc, given)?;
    if let Some(miss) = miss {
        let entry = miss.serve(request, source)?;
        if let inflate_cache::Entry::Decoded(bytes) = &entry {
            // The RAM cache already owns the verified prefix. Give the
            // disk writer a share only after the destination succeeded.
            let result = write_decoded(request, into, None, |out| entry.fill(request, out))?;
            if let Some(store) = wanted
                && let Some(kept) = stats::timed(Phase::Store, || store.keep_shared(bytes))
            {
                store.put(kept);
            }
            return Ok(result);
        }
        return write_decoded(request, into, wanted, |out| entry.fill(request, out));
    }
    write_decoded(request, into, wanted, |out| unpack(request, bc, tables, &source, out))
}

fn write_decoded(
    request: &Request,
    into: Option<&Destination>,
    wanted: Option<store::Wanted<'_>>,
    fill: impl FnOnce(&mut [u8]) -> Result<usize, HRESULT>,
) -> Result<Served, HRESULT> {
    let size = request.destination_size as usize;
    let mut kept = None;
    stats::timed(Phase::Write, || {
        into_destination(request, into, size, |out| {
            let n = fill(out)?;
            if let Some(wanted) = &wanted {
                kept = stats::timed(Phase::Store, || wanted.keep(&out[..n]));
            }
            Ok(n)
        })
    })?;
    if let (Some(wanted), Some(kept)) = (wanted, kept) {
        wanted.put(kept);
    }
    tracing::trace!(
        options = format_args!("{:#x}", request.options),
        offset = request.offset,
        size,
        "dstorage: request done"
    );
    Ok(Served::Decoded)
}

/// The store's name for a request's file (none for a memory source).
fn file_id(request: &Request) -> Option<&store::FileId> {
    if request.options & MEMORY_SOURCE != 0 {
        return None;
    }
    // SAFETY: a file object we created; the title keeps it open until the
    // request completes.
    unsafe { &*request.source.cast::<Instance<File>>() }
        .state
        .id
        .as_ref()
}

enum SourceBytes<'a> {
    Memory(&'a [u8]),
    Buffered(Scratch),
}

impl std::ops::Deref for SourceBytes<'_> {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        match self {
            Self::Memory(bytes) => bytes,
            Self::Buffered(buf) => buf,
        }
    }
}

/// A compressed request's source as the last stage takes it: read (or
/// `given`), and with zlib before BCPack (the console's order) inflated.
fn unpacked_source<'a>(request: &'a Request, bc: u8, given: Option<&'a [u8]>) -> Result<SourceBytes<'a>, HRESULT> {
    let source = read_source(request, given)?;
    if bc != 0 && request.options & ZLIB != 0 {
        let mut packed = Scratch::intermediate(request.intermediate_size as usize)
            .map_err(|_| fail(request, E_OUTOFMEMORY, "allocating zlib intermediate"))?;
        let n = inflate(&source, &mut packed)
            .map_err(|hr| fail_with_read(request, hr, "zlib before BCPack", Some(source.len())))?;
        packed.truncate(n);
        return Ok(SourceBytes::Buffered(packed));
    }
    Ok(source)
}

/// The last stage into `out` (the destination's size): BCPack with
/// `tables`, else zlib. Returns the bytes it produced.
fn unpack(request: &Request, bc: u8, tables: Option<&Tables>, source: &[u8], out: &mut [u8]) -> Result<usize, HRESULT> {
    match tables {
        Some(tables) => stats::timed(Phase::Unpack, || bcpack::decode(bc, source, out, tables))
            .map(|()| out.len())
            .map_err(|e| fail(request, INVALID_DATA, &e.to_string())),
        None => inflate(source, out).or_else(|hr| {
            // A failed recovery must not replace the original decoder HRESULT.
            inflate_cache::recover(request, source, out)
                .map_err(|why| fail_with_read(request, hr, &format!("zlib ({why})"), Some(source.len())))
        }),
    }
}

/// Inflates a zlib stream into `out`, returning the bytes written. A stream
/// that ends short of `out` passes: the title's chunks fill it exactly, and
/// nothing says that is required.
fn inflate(source: &[u8], out: &mut [u8]) -> Result<usize, HRESULT> {
    let _zone = bogdy_tracy::zone!("dstorage: inflate");
    stats::timed(Phase::Inflate, || inflate_into(source, out))
}

/// Whether `libdeflate` is used for whole-buffer zlib decompression (default ON;
/// set `SUSPECT_INFLATE=zlib` to fall back to `zlib-rs`).
fn use_libdeflate() -> bool {
    static USE: OnceLock<bool> = OnceLock::new();
    *USE.get_or_init(|| {
        let on = !matches!(
            std::env::var("SUSPECT_INFLATE").as_deref().map(str::trim),
            Ok("zlib") | Ok("zlib-rs") | Ok("0")
        );
        if on {
            tracing::info!("dstorage: zlib streams inflated with libdeflate 1.27 (set SUSPECT_INFLATE=zlib for zlib-rs)");
        }
        on
    })
}

fn inflate_into(source: &[u8], out: &mut [u8]) -> Result<usize, HRESULT> {
    if use_libdeflate() {
        return inflate_libdeflate(source, out);
    }
    inflate_zlib(source, out).map_err(|_| INVALID_DATA)
}

thread_local! {
    static DECOMP: std::cell::RefCell<Option<bogdy_deflate::Decompressor>> =
        std::cell::RefCell::new(bogdy_deflate::Decompressor::new());
}

fn inflate_libdeflate(source: &[u8], out: &mut [u8]) -> Result<usize, HRESULT> {
    DECOMP.with_borrow_mut(|slot| {
        let Some(d) = slot.as_mut() else {
            return inflate_zlib(source, out).map_err(|_| INVALID_DATA);
        };
        let out_len = out.len();
        let mut scratch = [0u8; 1];
        let dest = if out_len == 0 { &mut scratch[..] } else { out };
        match d.zlib(source, dest) {
            Ok(written) if written <= out_len => Ok(written),
            other => {
                tracing::debug!(?other, "dstorage: libdeflate zlib stream");
                Err(INVALID_DATA)
            }
        }
    })
}

fn inflate_zlib(source: &[u8], out: &mut [u8]) -> Result<usize, &'static str> {
    thread_local! {
        static INFLATE: std::cell::RefCell<zlib_rs::Inflate> =
            std::cell::RefCell::new(zlib_rs::Inflate::new(true, 15));
    }
    INFLATE.with_borrow_mut(|state| {
        state.reset(true);
        // `Inflate::decompress` cannot distinguish a valid empty stream from
        // an insufficient buffer when `avail_out == 0`, so use a 1-byte scratch
        // destination and verify `written <= out_len` afterward.
        let out_len = out.len();
        let mut scratch = [0u8; 1];
        let dest = if out_len == 0 { &mut scratch[..] } else { out };
        let (mut in_pos, mut out_pos) = (0usize, 0usize);
        let status = loop {
            match state.decompress(
                &source[in_pos..],
                &mut dest[out_pos..],
                zlib_rs::InflateFlush::NoFlush,
            ) {
                Ok(zlib_rs::Status::StreamEnd) => break Ok(zlib_rs::Status::StreamEnd),
                Ok(zlib_rs::Status::Ok) => {
                    let next_in = state.total_in() as usize;
                    let next_out = state.total_out() as usize;
                    if next_in == in_pos && next_out == out_pos {
                        break Ok(zlib_rs::Status::BufError);
                    }
                    in_pos = next_in;
                    out_pos = next_out;
                }
                other => break other,
            }
        };
        let written = state.total_out() as usize;
        match status {
            Ok(zlib_rs::Status::StreamEnd) if written <= out_len => Ok(written),
            other => {
                tracing::debug!(?other, "dstorage: zlib stream");
                Err(state.error_message().unwrap_or(match other {
                    Ok(zlib_rs::Status::BufError) => "incomplete stream or insufficient output space",
                    Ok(zlib_rs::Status::StreamEnd) => "output exceeds destination",
                    Err(error) => error.as_str(),
                    _ => "zlib stream did not end",
                }))
            }
        }
    })
}

/// The BCPack format's constant tables, parsed once for the process. If
/// they do not parse every BCPack request fails: one warning, then debug.
fn bcpack_tables() -> Result<&'static Tables, HRESULT> {
    static TABLES: OnceLock<Result<Tables, String>> = OnceLock::new();
    static WARNED: AtomicBool = AtomicBool::new(false);
    match TABLES.get_or_init(load_bcpack_tables) {
        Ok(tables) => Ok(tables),
        Err(why) if !WARNED.swap(true, Ordering::Relaxed) => {
            tracing::warn!("dstorage: BCPack requests fail: {why}");
            Err(E_NOTIMPL)
        }
        Err(_) => {
            tracing::trace!("dstorage: BCPack request failed: no tables");
            Err(E_NOTIMPL)
        }
    }
}

/// The tables bogdy ships with.
fn load_bcpack_tables() -> Result<Tables, String> {
    Tables::builtin().map_err(|e| format!("the built-in BCPack tables: {e}"))
}

/// Reject past-EOF and overflowing ranges before writing mip memory or
/// allocating scratch (a title request can be as large as u32::MAX).
fn check_file_range(request: &Request) -> Result<(), HRESULT> {
    if request.source_size == 0 {
        return Ok(());
    }
    // SAFETY: a file object we created; the title keeps it open.
    let state = &unsafe { &*request.source.cast::<Instance<File>>() }.state;
    let file_len = match state.length {
        Some(len) => len,
        None => state
            .file
            .metadata()
            .map_err(|error| fail_with_read(request, from_win32(&error), "querying file length", Some(0)))?
            .len(),
    };
    if request
        .offset
        .checked_add(u64::from(request.source_size))
        .is_none_or(|end| end > file_len)
    {
        return Err(fail_with_read(request, END_OF_FILE, "source range past EOF", Some(0)));
    }
    Ok(())
}

/// Reads `request.source`'s file for `source_size` bytes at `offset`.
fn read_file_bytes(request: &Request) -> Result<Scratch, HRESULT> {
    check_file_range(request)?;
    let size = request.source_size as usize;
    if size == 0 {
        return Scratch::read(0).map_err(|_| E_OUTOFMEMORY);
    }
    let mut bytes = Scratch::read(size)
        .map_err(|_| fail_with_read(request, E_OUTOFMEMORY, "allocating source", Some(0)))?;
    read_into(request, &mut bytes)?;
    Ok(bytes)
}

/// A request's source: borrowed from memory, `given` (its bytes from a read
/// of its neighbours, exactly `source_size` of them), or read from the file.
fn read_source<'a>(request: &'a Request, given: Option<&'a [u8]>) -> Result<SourceBytes<'a>, HRESULT> {
    let _zone = bogdy_tracy::zone!("dstorage: read the source");
    let size = request.source_size as usize;
    if request.options & MEMORY_SOURCE != 0 {
        // SAFETY: the title's source holds `size` bytes until completion.
        let bytes = unsafe { std::slice::from_raw_parts(request.source.cast(), size) };
        return Ok(SourceBytes::Memory(bytes));
    }
    if let Some(bytes) = given.filter(|bytes| bytes.len() == size) {
        late::from_disk(place(request));
        return Ok(SourceBytes::Memory(bytes));
    }
    let bytes = read_file_bytes(request)?;
    late::from_disk(place(request));
    Ok(SourceBytes::Buffered(bytes))
}

/// Fills `out` (the source size) from the request's file or memory.
fn read_into(request: &Request, out: &mut [u8]) -> Result<(), HRESULT> {
    let _zone = bogdy_tracy::zone!("dstorage: read");
    stats::timed(Phase::Read, || read_from(request, out))
}

fn read_from(request: &Request, out: &mut [u8]) -> Result<(), HRESULT> {
    if request.options & MEMORY_SOURCE != 0 {
        // SAFETY: the title's source holds `out.len()` bytes until completion.
        out.copy_from_slice(unsafe { std::slice::from_raw_parts(request.source.cast(), out.len()) });
        return Ok(());
    }
    // SAFETY: a file object we created; the title keeps it open.
    let entry = &unsafe { &*request.source.cast::<Instance<File>>() }.state;
    read_at(entry, out, request.offset)
        .map_err(|(done, hr)| fail_with_read(request, hr, "reading the source", Some(done)))
}

/// One read of a game file: `out.len()` bytes at `offset`, through a handle
/// of the file's pool of reopened ones. Each call is counted and timed for
/// the reads' line ([`late::disk`]), as the disk's limit is the number of
/// reads more than their bytes.
fn read_at(entry: &File, out: &mut [u8], offset: u64) -> Result<(), (usize, HRESULT)> {
    // With `SUSPECT_DSTORAGE_IO_HINT`, a read that is not a mip goes through a
    // handle hinted low ([`io_hint`]).
    let bulk = io_hint() && !READ_FOREGROUND.get();
    if io_hint() {
        IO_HINT[if bulk { READS_BULK } else { READS_FOREGROUND }].fetch_add(1, Ordering::Relaxed);
    }
    let file = entry.reader(bulk);
    let begun = std::time::Instant::now();
    let result = read_exact_at(file, out, offset);
    late::disk(out.len() as u64, begun.elapsed());
    #[cfg(test)]
    DISK_READS.set(DISK_READS.get() + 1);
    result
}

#[cfg(test)]
thread_local! {
    /// [`read_at`] calls on this thread, for the joining tests.
    static DISK_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Where a request reads in its file, for the repeat count ([`late::from_disk`]).
fn place(request: &Request) -> Option<(u64, u64)> {
    file_id(request).map(|id| (id.path_hash(), request.offset))
}

/// The range has already been checked against the file length. Report the
/// actual prefix read on error, never the size of the allocated buffer.
#[inline]
fn read_exact_at(file: &std::fs::File, out: &mut [u8], offset: u64) -> Result<(), (usize, HRESULT)> {
    read_whole(
        out,
        offset,
        resource_retry(),
        reclaiming(|buf, at| file.seek_read(buf, at), inflate_cache::release_decoded),
        std::thread::sleep,
        std::time::Instant::now,
    )
}

/// `read`, where its first refusal for want of system resources sheds the
/// decoded cache once and tries the same unread bytes again at once: even
/// sub-KiB archive reads can fail at the Windows commit limit. A second
/// refusal goes to [`read_whole`] (which, with `SUSPECT_DSTORAGE_RESOURCE_RETRY`
/// off, fails the request then, as VODKA does).
// Recovery and regression cases adapted from Elijah-J, vodka PR #2619
// (VODKA 19c68e6, `read_exact_with`).
fn reclaiming(
    mut read: impl FnMut(&mut [u8], u64) -> std::io::Result<usize>,
    release: impl FnOnce(),
) -> impl FnMut(&mut [u8], u64) -> std::io::Result<usize> {
    let mut reclaim = Some(release);
    move |buf, at| match read(buf, at) {
        Err(error) if error.raw_os_error() == Some(ERROR_NO_SYSTEM_RESOURCES) => match reclaim.take() {
            Some(release) => {
                release();
                read(buf, at)
            }
            None => Err(error),
        },
        other => other,
    }
}

/// `SUSPECT_DSTORAGE_RESOURCE_RETRY` (unset: on; `0`/`off`: a read fails at
/// its first error, as before): a file read refused for want of kernel
/// resources is split and retried ([`read_whole`]) instead of failing the
/// request, which stops the title.
fn resource_retry() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| retry_is_on(std::env::var("SUSPECT_DSTORAGE_RESOURCE_RETRY").ok().as_deref()))
}

fn retry_is_on(raw: Option<&str>) -> bool {
    !raw.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"))
}

/// Win32 `ERROR_NO_SYSTEM_RESOURCES` (1450): the kernel's pool or the pages
/// to lock for a large or concurrent read ran short for a moment.
const ERROR_NO_SYSTEM_RESOURCES: i32 = 1450;
/// The smallest piece a refused read is split to: small enough for a
/// fragmented mapping, large enough to keep a read of MiBs to few calls.
const MIN_READ_CHUNK: usize = 64 << 10;
/// The waits before a refused read at [`MIN_READ_CHUNK`] or less is tried
/// again (260 ms in all).
const RESOURCE_RETRY_BACKOFFS: [std::time::Duration; 3] = [
    std::time::Duration::from_millis(10),
    std::time::Duration::from_millis(50),
    std::time::Duration::from_millis(200),
];
/// At most this long is spent on refused reads and waits in one read.
const RESOURCE_RETRY_DEADLINE: std::time::Duration = std::time::Duration::from_millis(500);
const E_FAIL: HRESULT = 0x8000_4005_u32 as i32;

/// Fills `out` from `offset` with `read`; on error, how much was read. A
/// failed request stops the title, so with `retry` a read refused with
/// [`ERROR_NO_SYSTEM_RESOURCES`] goes on from its first unread byte: one
/// above [`MIN_READ_CHUNK`] halves its piece, one at or below it waits
/// ([`RESOURCE_RETRY_BACKOFFS`]), all within [`RESOURCE_RETRY_DEADLINE`]
/// (upstream #255; NOTICE.md). Any other error, an early end, an offset past
/// `u64` or a spent budget fails at once.
fn read_whole(
    out: &mut [u8],
    offset: u64,
    retry: bool,
    mut read: impl FnMut(&mut [u8], u64) -> std::io::Result<usize>,
    mut wait: impl FnMut(std::time::Duration),
    mut now: impl FnMut() -> std::time::Instant,
) -> Result<(), (usize, HRESULT)> {
    let mut done = 0usize;
    let mut piece = out.len();
    let mut backoffs = RESOURCE_RETRY_BACKOFFS.into_iter();
    let mut spent = std::time::Duration::ZERO;
    let mut retrying = false;
    let (mut splits, mut waits) = (0u32, 0u32);
    while done < out.len() {
        let Some(at) = u64::try_from(done).ok().and_then(|n| offset.checked_add(n)) else {
            return Err((done, END_OF_FILE));
        };
        let want = (out.len() - done).min(piece);
        let tried = retrying.then(&mut now);
        match read(&mut out[done..done + want], at) {
            Ok(0) => return Err((done, END_OF_FILE)),
            Ok(n) if n > want => return Err((done, E_FAIL)),
            Ok(n) => {
                done += n;
                retrying = false;
            }
            Err(error) => {
                if !retry || error.raw_os_error() != Some(ERROR_NO_SYSTEM_RESOURCES) {
                    return Err((done, from_win32(&error)));
                }
                if let Some(start) = tried {
                    spent = spent.saturating_add(now().saturating_duration_since(start));
                }
                if spent >= RESOURCE_RETRY_DEADLINE {
                    return Err((done, from_win32(&error)));
                }
                retrying = true;
                late::retried();
                if want > MIN_READ_CHUNK {
                    piece = (want / 2).max(MIN_READ_CHUNK);
                    splits += 1;
                    continue;
                }
                let Some(delay) = backoffs.next() else {
                    return Err((done, from_win32(&error)));
                };
                let delay = delay.min(RESOURCE_RETRY_DEADLINE.saturating_sub(spent));
                let slept = now();
                wait(delay);
                spent = spent.saturating_add(now().saturating_duration_since(slept).max(delay));
                waits += 1;
            }
        }
    }
    if splits > 0 || waits > 0 {
        tracing::debug!(
            offset,
            bytes = out.len(),
            piece,
            splits,
            waits,
            "dstorage: a file read refused for want of system resources (1450) went through"
        );
    }
    Ok(())
}

/// Runs `fill` on the destination's first `len` bytes; `fill` returns how
/// many it produced. GPU-visible destinations are host memory like the
/// rest (GPU address = CPU address), so the address is written in place.
/// `into` is where the destination lies, asked at the request's enqueue
/// ([`Command::Read`]). One inside a mip handle's transient buffer
/// (`bogdy_gpu::mips::read_into`) is the layer's own memory: written
/// there, with nothing announced. One that is a handle, or that runs past
/// such a buffer, is no memory to write: the request fails.
fn into_destination(
    request: &Request,
    into: Option<&Destination>,
    len: usize,
    fill: impl FnOnce(&mut [u8]) -> Result<usize, HRESULT>,
) -> Result<(), HRESULT> {
    let _zone = bogdy_tracy::zone!("dstorage: into the destination");
    match into {
        Some(Destination::Title) => {}
        Some(Destination::Buffer(_)) => {
            // SAFETY: the buffer holds the request's `destination_size`
            // bytes, at least `len`, and the request's hold keeps them until
            // it has run.
            let whole = request.destination_size as usize;
            let out = unsafe { std::slice::from_raw_parts_mut(request.destination.cast::<u8>(), whole) };
            let written = fill(&mut out[..len])?;
            // Every byte of the destination is written: those the request
            // does not bring are zeros. The buffer's bytes are not zeroed
            // when it is made (`bogdy_gpu::mips`, a pooled buffer holds an
            // earlier read's), and its detiling reads every byte.
            zero_rest(out, written);
            return Ok(());
        }
        // (None: a page destination, which `execute` fails before.)
        Some(Destination::Refused) | None => return Err(E_INVALIDARG),
    }
    // Opens the guarded blocks. `fill` writes from user mode (a file read is
    // read beside first, see `execute`), so a block guarded again meanwhile
    // faults into the guard instead of failing the write.
    bogdy_gpu::kernel_write_begins(request.destination as usize, len);
    // SAFETY: the title's destination holds `destination_size` bytes, at
    // least `len`, and nothing else writes it until completion.
    let out = unsafe { std::slice::from_raw_parts_mut(request.destination.cast::<u8>(), len) };
    let done = fill(out);
    // The GPU side is told the bytes changed once they are in: `fill` reads
    // the file and decodes, and told before it a submission or a texture
    // drain that began meanwhile took the destination half written, with
    // nothing to tell it again. (After a failure too: part may be written.)
    bogdy_gpu::kernel_wrote(request.destination as usize, len);
    #[cfg(test)]
    inflate_cache::tests::NOTIFIED.set(Some((request.destination as usize, len)));
    done.map(drop)
}

/// Zeroes `out` from `written` on (nothing when the bytes written fill it).
fn zero_rest(out: &mut [u8], written: usize) {
    if let Some(rest) = out.get_mut(written..) {
        rest.fill(0);
    }
}

/// Slots by the 2020 order, which the argument shapes at
/// the title's call sites match (0x18, 0x20, 0x30 and 0x40 are called).
static QUEUE_VTABLE: Methods<12> = Methods([
    missing::<0> as *const (),
    add_ref_instance::<Queue> as *const (),
    release::<Queue> as *const (),
    enqueue_request as *const (), // 0x18
    enqueue_status as *const (),  // 0x20
    missing::<5> as *const (),    // 0x28 (2020: fence signal)
    submit as *const (),          // 0x30
    missing::<7> as *const (),    // 0x38 (2020: cancel by tag)
    close as *const (),           // 0x40
    missing::<9> as *const (),    // 0x48 (2020: error event)
    missing::<10> as *const (),   // 0x50 (2020: error record)
    missing::<11> as *const (),   // 0x58 (2020: queue info)
]);

pub(crate) fn module() -> HleModule {
    HleModule {
        name: "dstorage",
        dlls: &["xcrdapi.dll"],
        exports: vec![hle_export!(DStorageGetFactory)],
    }
}

#[cfg(test)]
mod queue_tests {
    use super::*;

    #[test]
    fn should_read_the_worker_priority_switch() {
        use windows_sys::Win32::System::Threading::{THREAD_PRIORITY_ABOVE_NORMAL, THREAD_PRIORITY_LOWEST};
        assert_eq!(nv_worker_priority(None), None);
        assert_eq!(nv_worker_priority(Some("fast")), None);
        assert_eq!(nv_worker_priority(Some(" Above ")), Some(THREAD_PRIORITY_ABOVE_NORMAL));
        assert_eq!(nv_worker_priority(Some("lowest")), Some(THREAD_PRIORITY_LOWEST));
    }

    #[test]
    fn should_read_the_yield_switch() {
        assert_eq!(yield_ms_for(None), 0);
        assert_eq!(yield_ms_for(Some("no")), 0);
        assert_eq!(yield_ms_for(Some(" 4 ")), 4);
        assert_eq!(yield_ms_for(Some("500")), 20);
    }

    #[test]
    fn worker_priority_defaults_to_normal() {
        for asked in [None, Some("normal"), Some("0"), Some("off"), Some(""), Some("unknown")] {
            assert_eq!(worker_priority(asked, || panic!("no opt-in")), 0);
        }
    }

    #[test]
    fn worker_priority_opt_in_matches_translators_with_a_normal_floor() {
        for asked in ["match", "above", "1", "on", " MATCH ", "Above"] {
            for translators in [-1, 0, 1] {
                assert_eq!(worker_priority(Some(asked), || translators), translators.max(0));
            }
        }
    }

    /// A mip buffer's destination is written whole: what the request does
    /// not bring is zeros, whatever the buffer held before.
    #[test]
    fn the_rest_of_a_buffer_destination_is_zeroed() {
        let mut out = [0xA5u8; 16];
        zero_rest(&mut out, 10);
        assert_eq!(out[..10], [0xA5; 10]);
        assert_eq!(out[10..], [0; 6]);
        let mut full = [0xA5u8; 4];
        zero_rest(&mut full, 4);
        assert_eq!(full, [0xA5; 4]);
        zero_rest(&mut full, 9);
        assert_eq!(full, [0xA5; 4]);
    }

    #[test]
    fn dstorage_workers_are_capped_by_installed_memory() {
        assert_eq!(streaming_workers(12, 12, 0, false), 2);
        assert_eq!(streaming_workers(4, 8, 0, false), 2);
        assert_eq!(streaming_workers(1, 1, 0, false), 1);
        assert_eq!(streaming_workers(2, 2, 0, false), 2);
        assert_eq!(streaming_workers(12, 12, 6, false), 6);
        assert_eq!(streaming_workers(12, 16, 0, false), 12);
        assert_eq!(dstorage_workers_for(Some(15), 16), 4);
        assert_eq!(dstorage_workers_for(Some(16), 16), 4);
        assert_eq!(dstorage_workers_for(Some(17), 16), 6);
        assert_eq!(dstorage_workers_for(Some(23), 16), 6);
        assert_eq!(dstorage_workers_for(Some(24), 16), 6);
        assert_eq!(dstorage_workers_for(Some(25), 16), 12);
        assert_eq!(dstorage_workers_for(Some(31), 24), 12);
        assert_eq!(dstorage_workers_for(Some(32), 16), 12);
        assert_eq!(dstorage_workers_for(Some(33), 32), 16);
        assert_eq!(dstorage_workers_for(Some(63), 32), 16);
        assert_eq!(dstorage_workers_for(Some(64), 32), 16);
        assert_eq!(dstorage_workers_for(Some(65), 32), 24);
        assert_eq!(dstorage_workers_for(Some(128), 32), 24);
        assert_eq!(dstorage_workers_for(None, 12), 8);
        assert_eq!(dstorage_workers_for(Some(32), 4), 4);
        assert_eq!(dstorage_workers_for(Some(16), 0), 1);

        assert_eq!(staging_floor(Some(8)), 32 << 20);
        assert_eq!(staging_floor(Some(15)), 64 << 20);
        assert_eq!(staging_floor(Some(31)), 96 << 20);
        assert_eq!(parse_staging_mb(None), None);
        assert_eq!(parse_staging_mb(Some("0")), None);
        assert_eq!(parse_staging_mb(Some("8")), Some(16 << 20));
        assert_eq!(parse_staging_mb(Some(" 96 ")), Some(96 << 20));
    }

    thread_local! {
        /// Every lane a test makes is a ring lane, with `oldest` on.
        static AS_RING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    fn test_lane(priority: i8, capacity: u16) -> Lane {
        let mut lane = Lane::new(priority, capacity);
        if AS_RING.get() {
            lane.capacity = lane.capacity.max(4159);
        }
        lane
    }

    fn test_lanes(staging: u64) -> Lanes {
        Lanes {
            lanes: HashMap::new(),
            next_id: 0,
            next_seq: 0,
            staged: 0,
            staging,
            starved: false,
            clock: [0; 4],
            now: 0,
            lane_now: [0; 4],
            oldest: AS_RING.get(),
            ring_clock: [0; 4],
            // On, as by default: requests without a file source never join.
            join: 512 << 10,
            primary_workers: 2,
            busy_primaries: 0,
            burst_threshold: Some(4),
            finished_waiters: 0,
            batches: Batches::default(),
        }
    }

    #[test]
    fn failed_primary_spawns_leave_a_worker_for_small_queues_or_fail_startup() {
        assert_eq!(spawn_workers(2, 2, |_, _| false), None);
        let mut roles = Vec::new();
        let counts = spawn_workers(2, 2, |i, burst| {
            if i == 3 {
                roles.push(burst);
                true
            } else {
                false
            }
        });
        assert_eq!(counts, Some((1, 0)));
        assert_eq!(roles, [false]);
        let mut lanes = test_lanes(STAGING);
        lanes.lanes.insert(1, test_lane(0, 8));
        push_read(&mut lanes, 1, 4096);
        let job = lanes.start_for(roles[0], false, &Condvar::new()).expect("one ordinary read must run");
        lanes.finish(&job, Ok(()));

        roles.clear();
        let counts = spawn_workers(2, 2, |i, burst| {
            roles.push(burst);
            i != 0
        });
        assert_eq!(counts, Some((2, 1)));
        assert_eq!(roles, [false, false, false, true]);
    }

    #[test]
    fn last_busy_primary_wakes_sleeping_helper_for_third_urgent_read() {
        use std::time::{Duration, Instant};
        const LIMIT: Duration = Duration::from_secs(5);
        let mut lanes = test_lanes(STAGING);
        lanes.lanes.insert(1, test_lane(1, 8));
        for _ in 0..3 {
            push_read(&mut lanes, 1, 4096);
        }
        let scheduler = Scheduler {
            lanes: Mutex::new(lanes),
            work: Condvar::new(),
            finished: Condvar::new(),
        };
        std::thread::scope(|scope| {
            let (ready, waiting) = std::sync::mpsc::channel();
            let s = &scheduler;
            let helper = scope.spawn(move || {
                let mut lanes = s.lock();
                assert!(lanes.start_for(true, false, &s.work).is_none());
                // The primaries cannot acquire the lock until the helper waits.
                ready.send(()).unwrap();
                let deadline = Instant::now() + LIMIT;
                loop {
                    let left = deadline.saturating_duration_since(Instant::now());
                    let (guard, timeout) = s.work.wait_timeout(lanes, left).unwrap();
                    lanes = guard;
                    assert!(!timeout.timed_out() && Instant::now() < deadline, "helper stayed asleep");
                    if let Some(job) = lanes.start_for(true, false, &s.work) {
                        lanes.finish(&job, Ok(()));
                        return job.seq;
                    }
                }
            });
            waiting.recv_timeout(LIMIT).unwrap();
            let mut lanes = scheduler.lock();
            let first = lanes.start_for(false, false, &scheduler.work).unwrap();
            assert!(!lanes.burst_needed());
            let second = lanes.start_for(false, false, &scheduler.work).unwrap();
            drop(lanes);
            assert_eq!(helper.join().unwrap(), 2);
            let mut lanes = scheduler.lock();
            assert_eq!(lanes.busy_primaries, 2);
            lanes.finish(&first, Ok(()));
            lanes.finish(&second, Ok(()));
            assert_eq!(lanes.busy_primaries, 0);
        });
    }

    #[test]
    fn burst_workers_stay_idle_on_light_load_and_wake_on_backlog_or_urgent_lanes() {
        assert_eq!(burst_workers_for(4, 2, 0), 2);
        assert_eq!(burst_workers_for(12, 2, 0), 2);
        assert_eq!(burst_workers_for(12, 12, 0), 0);
        assert_eq!(burst_workers_for(12, 4, 4), 0);

        let mut lanes = test_lanes(STAGING);
        lanes.lanes.insert(1, test_lane(0, 16)); // Normal
        lanes.lanes.insert(2, test_lane(1, 16)); // High

        // Light normal backlog (< burst_threshold=4): burst worker stays idle
        // without marking staging as starved.
        for _ in 0..3 {
            push_read(&mut lanes, 1, 1 << 20);
        }
        assert!(lanes.start_for(true, false, &Condvar::new()).is_none());
        assert!(!lanes.starved);

        // Once backlog hits threshold (4 queued), burst worker assists.
        push_read(&mut lanes, 1, 1 << 20);
        let assisted = lanes.start_for(true, false, &Condvar::new()).expect("burst wakes on backlog");
        assert_eq!(assisted.lane, 1);
        lanes.finish(&assisted, Ok(()));
        // Drain remaining 3 normal reads back to 0.
        for _ in 0..3 {
            let job = lanes.start().unwrap();
            lanes.finish(&job, Ok(()));
        }

        // Two primary workers busy on normal reads + 1 High-priority read waiting:
        // burst worker wakes immediately so urgent work is not starved behind
        // slow normal decodes.
        push_read(&mut lanes, 1, 2 << 20);
        push_read(&mut lanes, 1, 2 << 20);
        let p1 = lanes.start().unwrap();
        let p2 = lanes.start().unwrap();
        push_read(&mut lanes, 2, 1 << 20);
        let urgent = lanes.start_for(true, false, &Condvar::new()).expect("burst wakes for urgent lane");
        assert_eq!(urgent.lane, 2);
        lanes.finish(&urgent, Ok(()));
        lanes.finish(&p1, Ok(()));
        lanes.finish(&p2, Ok(()));
    }

    fn test_req(source_size: u32, options: u64) -> Request {
        Request {
            options,
            destination: std::ptr::null_mut(),
            _page_offset: 0,
            destination_size: source_size,
            source: std::ptr::null(),
            offset: 0,
            source_size,
            intermediate_size: 0,
            tag: 0,
            name: std::ptr::null(),
        }
    }

    fn push_read(lanes: &mut Lanes, id: u64, source_size: u32) {
        lanes
            .lanes
            .get_mut(&id)
            .unwrap()
            .unsubmitted.lock().unwrap()
            .push(Command::Read(QueuedRequest::new(test_req(source_size, ZLIB)), None));
        lanes.submit(id);
    }

    #[test]
    fn staging_floor_respects_ram_and_bounds_uncharged_plain_buffers() {
        assert_eq!(staging_floor(None), STAGING);
        assert_eq!(staging_floor(Some(13)), STAGING);
        assert_eq!(staging_floor(Some(14)), 64 << 20);
        assert_eq!(staging_floor(Some(19)), 64 << 20);
        assert_eq!(staging_floor(Some(20)), 96 << 20);
        let limit = scratch::RETAIN_CAP as u32;
        assert_eq!(staging_bytes(&test_req(limit, 0)), 0);
        assert_eq!(staging_bytes(&test_req(limit + 1, 0)), u64::from(limit + 1));
        assert_eq!(staging_bytes(&test_req(limit, BCPACK)), u64::from(limit));
    }

    #[test]
    fn plain_reads_do_not_block_decode_and_large_reads_release_staging_on_failure() {
        let mut lanes = test_lanes(8 << 20);
        lanes.lanes.insert(1, test_lane(0, 8));
        let lane = lanes.lanes.get_mut(&1).unwrap();
        for (size, options) in [(6, 0), (6, ZLIB), (9, 0)] {
            lane.unsubmitted.lock().unwrap().push(Command::Read(
                QueuedRequest::new(test_req(size << 20, options)),
                None,
            ));
        }
        lanes.submit(1);
        let plain = lanes.start().unwrap();
        assert_eq!(plain.staging, 0);
        let mut compressed = lanes.start().unwrap();
        assert_eq!(lanes.staged, 6 << 20);
        assert!(lanes.start().is_none());
        lanes.release_staging(&mut compressed);
        let large = lanes.start().unwrap();
        assert_eq!(lanes.staged, 9 << 20);
        lanes.finish(&large, Err(END_OF_FILE));
        lanes.finish(&plain, Ok(()));
        lanes.finish(&compressed, Ok(()));
        assert_eq!(lanes.staged, 0);
        assert_eq!(staging_bytes(&test_req(6 << 20, MEMORY_SOURCE)), 0);
        assert_eq!(staging_bytes(&test_req(6 << 20, MEMORY_SOURCE | ZLIB)), 0);
    }

    // VODKA 16e2d10 (the shared-core starvation guard) and 19c68e6 (#1896); 24c529a.
    #[test]
    fn priority_guard_is_limited_to_the_automatic_shared_pool() {
        assert!(starvation_guard(None, 12, 0, false));
        assert!(starvation_guard(Some("1"), 8, 0, false));
        for off in ["0", " off ", "FALSE", "no"] {
            assert!(!starvation_guard(Some(off), 12, 0, false));
        }
        assert!(!starvation_guard(None, 13, 0, false));
        assert!(!starvation_guard(None, 12, 4, false));
        assert!(!starvation_guard(None, 12, 0, true));
        for (class, ms, urgent) in [(1, 24, false), (1, 25, true), (2, 7, false), (2, 8, true), (3, 8, true)] {
            let age = Duration::from_millis(ms);
            for reader in 0..4 {
                let burst = reader >= 2;
                let guard = guard_reader(burst, reader, 2);
                let boost = ReadBoost::for_read(burst, 32, class, age, false, guard);
                assert_eq!(boost == ReadBoost::Urgent, urgent && matches!(reader, 0 | 2));
                let base = if burst { -1 } else { 0 };
                let expected = base + i32::from(urgent && matches!(reader, 0 | 2));
                assert_eq!(active_priority(base, burst, true, boost, false, reader), expected);
                assert_eq!(active_priority(base, burst, false, boost, false, reader), base);
            }
        }
        assert_eq!(ReadBoost::for_read(false, 1, 3, Duration::ZERO, false, true), ReadBoost::None);
        assert_eq!(ReadBoost::for_read(false, 32, 3, Duration::ZERO, false, true), ReadBoost::Normal);
        assert_eq!(ReadBoost::for_read(false, 32, 3, Duration::from_millis(8), true, true), ReadBoost::Normal);
    }

    #[test]
    fn aged_high_backlog_boosts_the_primary_and_first_helper() {
        let mut lanes = test_lanes(STAGING);
        lanes.lanes.insert(1, Lane::new(1, 16));
        for _ in 0..8 {
            push_read(&mut lanes, 1, 4096);
            lanes.lanes.get_mut(&1).unwrap().reads.back_mut().unwrap().2.at -= Duration::from_millis(50);
        }
        for reader in [0, 2] {
            let burst = reader == 2;
            let job = lanes.start_for(burst, guard_reader(burst, reader, 2), &Condvar::new()).unwrap();
            assert_eq!(job.boost, ReadBoost::Urgent);
            lanes.finish(&job, Ok(()));
        }
    }

    #[test]
    fn only_the_first_primary_escapes_starvation_on_shared_cores() {
        for (class, ms, urgent) in [(1, 5, false), (1, 29, false), (1, 30, true),
            (2, 9, false), (2, 10, true), (3, 12, true), (0, 35, true)]
        {
            let boost = ReadBoost::for_read(false, 32, class, Duration::from_millis(ms), true, false);
            assert_eq!(boost == ReadBoost::Urgent, urgent);
            assert_eq!(active_priority(0, false, true, boost, false, 0), i32::from(urgent));
            assert_eq!(active_priority(0, false, true, boost, false, 1), 0);
            assert_eq!(active_priority(-1, true, true, boost, false, 2), if urgent { 0 } else { -1 });
            assert_eq!(active_priority(-1, false, false, boost, false, 0), -1);
        }
    }

    #[test]
    fn only_urgent_bursts_reach_normal_on_shared_cpus() {
        let base = THREAD_PRIORITY_BELOW_NORMAL;
        for large in [false, true] {
            for boost in [ReadBoost::None, ReadBoost::Normal, ReadBoost::Urgent] {
                let expected = match boost {
                    ReadBoost::None => base,
                    ReadBoost::Normal if !large => base,
                    _ => THREAD_PRIORITY_NORMAL,
                };
                assert_eq!(active_priority(base, true, true, boost, large, 2), expected);
                assert_eq!(active_priority(base, true, false, boost, large, 2), base);
            }
        }
    }

    #[test]
    fn disabling_both_policies_keeps_only_the_original_large_host_boost() {
        for (class, ms) in [(1, 30), (2, 10), (3, 40)] {
            let boost = ReadBoost::for_read(false, 1, class, Duration::from_millis(ms), false, false);
            assert_eq!(boost, ReadBoost::Normal);
            for reader in 0..3 {
                assert_eq!(active_priority(0, false, true, boost, false, reader), 0);
                assert_eq!(active_priority(0, false, true, boost, true, reader), i32::from(reader < 2));
            }
        }
    }

    #[test]
    fn priority_boost_is_bounded_by_work_and_explicit_settings() {
        let mut lanes = test_lanes(STAGING);
        lanes.lanes.insert(1, Lane::new(0, 16));
        for _ in 0..8 {
            push_read(&mut lanes, 1, 4096);
        }
        let first = lanes.start().unwrap();
        assert_ne!(first.boost, ReadBoost::None);
        assert_eq!(active_priority(0, false, true, first.boost, true, 1), 1);
        assert_eq!(active_priority(0, false, true, first.boost, false, 1), 0);
        assert_eq!(active_priority(0, false, false, first.boost, true, 1), 0);
        assert_eq!(active_priority(2, false, false, first.boost, true, 1), 2);
        let helper = lanes.start_for(true, false, &Condvar::new()).unwrap();
        assert_eq!(active_priority(-1, true, true, helper.boost, true, 2), 0);
        let shared = if helper.boost == ReadBoost::Urgent { 0 } else { -1 };
        assert_eq!(active_priority(-1, true, true, helper.boost, false, 2), shared);
        assert_eq!(active_priority(-1, true, false, helper.boost, true, 2), -1);
        lanes.finish(&helper, Ok(()));
        lanes.finish(&first, Ok(()));
        let front = lanes.lanes.get_mut(&1).unwrap().reads.front_mut().unwrap();
        front.2.at -= Duration::from_millis(5);
        assert_ne!(lanes.start().unwrap().boost, ReadBoost::None);
        assert_eq!(active_priority(-1, true, true, ReadBoost::None, true, 2), -1);
        assert_eq!(active_priority(0, false, true, ReadBoost::None, true, 0), 0);
    }

    #[test]
    fn enqueue_is_local_and_pager_sees_every_stage_until_finish_or_close() {
        let mut lanes = test_lanes(STAGING);
        let lane = Lane::new(0, 4);
        let pending = Arc::clone(&lane.unsubmitted);
        lanes.lanes.insert(1, lane);
        let scheduler = Scheduler {
            lanes: Mutex::new(lanes),
            work: Condvar::new(),
            finished: Condvar::new(),
        };
        let read = |at: usize| {
            let request = Request {
                destination: at as *mut c_void,
                ..test_req(64, 0)
            };
            Command::Read(QueuedRequest::new(request), None)
        };
        // Holding lanes must not block an ordinary enqueue.
        std::thread::scope(|scope| {
            let mut lanes = scheduler.lock();
            let (tx, rx) = std::sync::mpsc::channel();
            let s = &scheduler;
            let batch = &pending;
            scope.spawn(move || {
                s.enqueue(1, batch, read(0x1000));
                tx.send(()).unwrap();
            });
            rx.recv_timeout(Duration::from_secs(5)).unwrap();
            assert!(lanes.start().is_none());
            assert!(in_flight(&lanes, 0x103f, 1));
            assert!(!in_flight(&lanes, 0x1040, 1));
            lanes.submit(1);
            assert!(in_flight(&lanes, 0x1000, 64));
            let job = lanes.start().unwrap();
            assert!(in_flight(&lanes, 0x1000, 64));
            lanes.finish(&job, Ok(()));
            assert!(!in_flight(&lanes, 0x1000, 64));
        });
        // Last submit left a conservative limit of two. Completion made
        // room for a third command, so the slow path must not auto-submit.
        for at in [0x2000, 0x3000, 0x4000] {
            scheduler.enqueue(1, &pending, read(at));
        }
        assert!(scheduler.lock().start().is_none());
        scheduler.close_lane(1);
        scheduler.enqueue(1, &pending, read(0x5000));
        assert!(pending.lock().unwrap().commands.is_empty());
        assert!(!in_flight(&scheduler.lock(), 0x2000, 0x4000));
    }

    fn compare_destination_scans(lanes: &Lanes) {
        let probes = (0..100).map(|i| (i * 256, 0)).chain([
            (0, usize::MAX), (1, 255), (255, 2), (4097, 1), (0x10000, 64),
            (usize::MAX - 8, 32), (usize::MAX - 1, 1), (usize::MAX, 0),
        ]);
        for (at, len) in probes {
            let end = at.saturating_add(len.max(1));
            let meets = |d: Option<(usize, usize)>| {
                d.is_some_and(|(a, n)| a < end && at < a.saturating_add(n.max(1)))
            };
            let expected = lanes.lanes.values().any(|lane| {
                let batch = lane.unsubmitted.lock().unwrap();
                assert_eq!(batch.destinations.len, batch.commands.len());
                assert_eq!(lane.destinations.len, lane.reads.len());
                batch.commands.iter().any(|c| matches!(c, Command::Read(r, _) if meets(r.address_destination())))
                    || lane.reads.iter().any(|r| meets(r.1.address_destination()))
                    || lane.running.values().any(|&d| meets(d))
            });
            assert_eq!(in_flight(lanes, at, len), expected, "at={at} len={len}");
        }
    }

    #[test]
    fn grouped_destination_scans_follow_enqueue_submit_wrap_finish_and_close() {
        let mut lanes = test_lanes(STAGING);
        let lane = Lane::new(0, 66);
        let pending = lane.unsubmitted.clone();
        lanes.lanes.insert(1, lane);
        lanes.lanes.insert(2, Lane::new(0, 4));
        let other = lanes.lanes[&2].unsubmitted.clone();
        let scheduler = Scheduler {
            lanes: Mutex::new(lanes),
            work: Condvar::new(),
            finished: Condvar::new(),
        };
        let read = |i: usize| {
            let (at, size, options) = match i % 17 {
                0 => (usize::MAX - 4, 16, 0),
                1 => (usize::MAX, 0, 0),
                2 => (0x10000, 64, PAGE_DESTINATION),
                3 | 4 => (4096, 0, 0),
                _ => ((i % 100) * 256, 1, 0),
            };
            Command::Read(QueuedRequest::new(Request {
                destination: at as *mut c_void,
                ..test_req(size, options)
            }), None)
        };
        // The leading status frees a slot when enqueue auto-submits the full batch.
        let array = Instance::create(
            Object::new("dstorage status array", &STATUS_VTABLE),
            StatusArray { entries: Box::new([AtomicI32::new(E_PENDING)]) },
        ).cast();
        scheduler.enqueue(1, &pending, Command::Status(Status { array, index: 0, submitted: Stamp::now() }));
        compare_destination_scans(&scheduler.lock());
        for i in 0..65 {
            scheduler.enqueue(1, &pending, read(i));
            compare_destination_scans(&scheduler.lock());
        }
        assert_eq!(scheduler.lock().lanes[&1].reads.len(), 64);
        scheduler.lock().submit(1);
        compare_destination_scans(&scheduler.lock());
        let capacity = scheduler.lock().lanes[&1].reads.capacity();
        let mut wrapped = false;
        for i in 0..capacity {
            let mut lanes = scheduler.lock();
            let job = lanes.start().unwrap();
            compare_destination_scans(&lanes);
            lanes.finish(&job, Ok(()));
            compare_destination_scans(&lanes);
            drop(lanes);
            scheduler.enqueue(1, &pending, read(i + 65));
            let mut lanes = scheduler.lock();
            compare_destination_scans(&lanes);
            lanes.submit(1);
            wrapped |= !lanes.lanes[&1].reads.as_slices().1.is_empty();
            compare_destination_scans(&lanes);
        }
        assert!(wrapped);
        scheduler.enqueue(2, &other, read(76));
        let mut lanes = scheduler.lock();
        compare_destination_scans(&lanes);
        lanes.submit(2);
        compare_destination_scans(&lanes);
        while lanes.lanes[&1].reads.len() > 29 || !lanes.lanes[&2].reads.is_empty() {
            let job = lanes.start().unwrap();
            compare_destination_scans(&lanes);
            lanes.finish(&job, Err(END_OF_FILE));
            compare_destination_scans(&lanes);
        }
        drop(lanes);
        for i in 0..33 {
            scheduler.enqueue(1, &pending, read(i));
            compare_destination_scans(&scheduler.lock());
        }
        scheduler.close_lane(1);
        assert_eq!(pending.lock().unwrap().destinations.len, 0);
        compare_destination_scans(&scheduler.lock());
        scheduler.close_lane(2);
        compare_destination_scans(&scheduler.lock());
    }

    #[test]
    fn destination_groups_only_visit_candidates_and_fall_back_for_short_or_missing_summaries() {
        let mut groups = Destinations::default();
        for i in 0..96 {
            groups.push((i >= 32).then_some((i * 8, 1)));
        }
        let mut scans = Vec::new();
        assert!(!groups.any(96, 400, 401, |range| { scans.push(range); false }));
        assert_eq!(scans, [32..64]);
        assert!(!groups.any(96, 0, 1, |_| panic!("disjoint")));
        assert!(groups.any(95, 0, 1, |range| range == (0..95)));
        for _ in 0..65 {
            groups.pop_front();
        }
        assert!(groups.any(31, 0, 1, |range| range == (0..31)));

        groups.clear();
        for _ in 0..32 {
            groups.push(Some((0, 64)));
        }
        for _ in 0..32 {
            groups.pop_front();
            groups.push(Some((1024, 64)));
        }
        assert!(!groups.any(32, 0, 1, |_| panic!("stale bounds after a full turnover")));
    }

    #[test]
    fn full_queue_submits_only_the_previous_batch() {
        let mut lanes = test_lanes(STAGING);
        let lane = Lane::new(0, 2); // One usable slot.
        let pending = Arc::clone(&lane.unsubmitted);
        lanes.lanes.insert(1, lane);
        let scheduler = Scheduler {
            lanes: Mutex::new(lanes),
            work: Condvar::new(),
            finished: Condvar::new(),
        };
        let array: Array = Instance::create(
            Object::new("dstorage status array", &STATUS_VTABLE),
            StatusArray {
                entries: Box::new([AtomicI32::new(E_PENDING)]),
            },
        )
        .cast();
        let status = || Status {
            array,
            index: 0,
            submitted: Stamp::now(),
        };
        let observer = status();
        add_ref_instance(array);
        scheduler.enqueue(1, &pending, Command::Status(status()));
        assert_eq!(observer.entry().load(Ordering::Acquire), E_PENDING);
        scheduler.enqueue(
            1,
            &pending,
            Command::Read(QueuedRequest::new(test_req(64, 0)), None),
        );
        assert_eq!(observer.entry().load(Ordering::Acquire), S_OK);
        assert_eq!(pending.lock().unwrap().commands.len(), 1);
        assert!(scheduler.lock().start().is_none());
        scheduler.close_lane(1);
    }

    #[test]
    fn submit_reuses_the_lane_allocation_without_reordering_reads() {
        let mut lanes = test_lanes(STAGING);
        lanes.lanes.insert(1, test_lane(0, 8));
        let mut allocation = None;
        for batch in 0..2 {
            let lane = lanes.lanes.get_mut(&1).unwrap();
            for tag in (batch * 3)..(batch * 3 + 3) {
                let request = Request { tag, ..test_req(1, 0) };
                lane.unsubmitted.lock().unwrap().push(Command::Read(QueuedRequest::new(request), None));
            }
            let before = {
                let batch = lane.unsubmitted.lock().unwrap();
                (batch.commands.as_ptr(), batch.commands.capacity())
            };
            assert_eq!(*allocation.get_or_insert(before), before);
            lanes.submit(1);
            let commands = &lanes.lanes[&1].unsubmitted.lock().unwrap().commands;
            assert!(commands.is_empty());
            assert_eq!((commands.as_ptr(), commands.capacity()), before);
        }
        for seq in 0..6 {
            let job = lanes.start().unwrap();
            assert_eq!((job.seq, job.request.tag), (seq, seq));
            lanes.finish(&job, Ok(()));
        }
    }

    #[test]
    fn start_bypasses_head_of_line_blocking_across_lanes_and_allows_first_large_request() {
        let mut lanes = test_lanes(16 << 20);
        lanes.lanes.insert(1, test_lane(1, 8));
        lanes.lanes.insert(2, test_lane(0, 8));

        // First large request (> staging) is still allowed when staged == 0.
        push_read(&mut lanes, 1, 20 << 20);
        let mut large = lanes.start().expect("first large request allowed");
        assert_eq!(large.lane, 1);
        assert_eq!(lanes.staged, 20 << 20);
        lanes.release_staging(&mut large);
        assert_eq!(lanes.staged, 0);
        assert_eq!(large.staging, 0);
        lanes.finish(&large, Ok(()));
        assert_eq!(lanes.staged, 0);

        // Hold 10 MiB in flight; high-priority lane 1 wants 12 MiB (doesn't fit),
        // normal-priority lane 2 wants 4 MiB (fits) -> lane 2 starts instead of HoL blocking.
        push_read(&mut lanes, 2, 10 << 20);
        let hold = lanes.start().expect("10 MiB request fits");
        assert_eq!(lanes.staged, 10 << 20);

        push_read(&mut lanes, 1, 12 << 20);
        push_read(&mut lanes, 2, 4 << 20);

        let small = lanes.start().expect("smaller lane 2 request bypasses HoL");
        assert_eq!(small.lane, 2);
        assert_eq!(lanes.staged, 14 << 20);
        assert!(!lanes.starved);

        // Now only lane 1's 12 MiB remains and doesn't fit -> starved.
        assert!(lanes.start().is_none());
        assert!(lanes.starved);

        lanes.finish(&hold, Ok(()));
        lanes.finish(&small, Ok(()));
        assert_eq!(lanes.staged, 0);
        let now_fits = lanes.start().expect("lane 1 fits once staging freed");
        assert_eq!(now_fits.lane, 1);
        lanes.finish(&now_fits, Ok(()));
    }

    #[test]
    fn start_prevents_hol_starvation_under_sustained_small_requests() {
        // 1. Sustained stream of small requests while a holding job keeps staging > 0.
        let mut lanes = test_lanes(16 << 20);
        lanes.lanes.insert(1, test_lane(1, 32));
        lanes.lanes.insert(2, test_lane(0, 64));

        push_read(&mut lanes, 2, 10 << 20);
        let hold = lanes.start().expect("10 MiB hold starts");
        assert_eq!(lanes.staged, 10 << 20);

        push_read(&mut lanes, 1, 12 << 20);
        for _ in 0..8 {
            push_read(&mut lanes, 2, 2 << 20);
        }

        let mut bypasses = 0usize;
        for _ in 0..(MAX_HOL_BYPASS + 4) {
            if let Some(job) = lanes.start() {
                assert_eq!(job.lane, 2, "only small fitting requests may bypass hold");
                bypasses += 1;
                lanes.finish(&job, Ok(()));
                push_read(&mut lanes, 2, 2 << 20);
            } else {
                assert!(lanes.starved);
                break;
            }
        }
        assert_eq!(bypasses, MAX_HOL_BYPASS);

        lanes.finish(&hold, Ok(()));
        assert_eq!(lanes.staged, 0);
        let large = lanes
            .start()
            .expect("blocked large winner starts immediately after drain");
        assert_eq!(large.lane, 1);
        assert_eq!(large.staging, 12 << 20);
        lanes.finish(&large, Ok(()));

        // 2. Partial drain where hold finishes while a 6 MiB bypass stays in flight:
        //    subsequent 6 MiB requests cannot keep staged >= 6 MiB forever.
        let mut lanes = test_lanes(16 << 20);
        lanes.lanes.insert(1, test_lane(1, 32));
        lanes.lanes.insert(2, test_lane(0, 64));

        push_read(&mut lanes, 2, 8 << 20);
        let hold = lanes.start().expect("8 MiB hold starts");
        push_read(&mut lanes, 1, 12 << 20);
        push_read(&mut lanes, 2, 6 << 20);
        push_read(&mut lanes, 2, 6 << 20);

        let mut in_flight = lanes.start().expect("first 6 MiB bypasses hold");
        assert_eq!(in_flight.lane, 2);
        lanes.finish(&hold, Ok(()));
        assert_eq!(lanes.staged, 6 << 20);

        let mut total_bypasses = 1usize;
        for _ in 0..MAX_HOL_BYPASS {
            push_read(&mut lanes, 2, 6 << 20);
            if let Some(next) = lanes.start() {
                assert_eq!(next.lane, 2);
                total_bypasses += 1;
                lanes.finish(&in_flight, Ok(()));
                in_flight = next;
            } else {
                assert!(lanes.starved);
                break;
            }
        }
        assert_eq!(total_bypasses, MAX_HOL_BYPASS);
        assert!(lanes.start().is_none());
        assert!(lanes.starved);

        lanes.finish(&in_flight, Ok(()));
        assert_eq!(lanes.staged, 0);
        let large = lanes
            .start()
            .expect("12 MiB winner starts once remaining bypass drains");
        assert_eq!(large.lane, 1);
        lanes.finish(&large, Ok(()));

        // 3. Oversized winner (> staging) still starts at staged == 0 even with small stream.
        let mut lanes = test_lanes(16 << 20);
        lanes.lanes.insert(1, test_lane(1, 32));
        lanes.lanes.insert(2, test_lane(0, 64));

        push_read(&mut lanes, 2, 10 << 20);
        let hold = lanes.start().expect("10 MiB hold starts");
        push_read(&mut lanes, 1, 20 << 20);
        for _ in 0..8 {
            push_read(&mut lanes, 2, 2 << 20);
        }

        for _ in 0..MAX_HOL_BYPASS {
            let job = lanes.start().expect("bypass within budget");
            assert_eq!(job.lane, 2);
            lanes.finish(&job, Ok(()));
            push_read(&mut lanes, 2, 2 << 20);
        }
        assert!(lanes.start().is_none());
        assert!(lanes.starved);

        lanes.finish(&hold, Ok(()));
        assert_eq!(lanes.staged, 0);
        let oversized = lanes
            .start()
            .expect("oversized request starts when staged == 0");
        assert_eq!(oversized.lane, 1);
        assert_eq!(lanes.staged, 20 << 20);
        lanes.finish(&oversized, Ok(()));

        let resumed = lanes
            .start()
            .expect("small stream resumes once oversized finishes");
        assert_eq!(resumed.lane, 2);
        lanes.finish(&resumed, Ok(()));
    }

    #[test]
    fn start_bounds_high_lane_wait_with_full_probe() {
        check_high_lane_wait(true);
    }

    #[test]
    fn start_bounds_high_lane_wait_without_full_probe() {
        check_high_lane_wait(false);
    }

    fn check_high_lane_wait(probe_full: bool) {
        const NORMAL: u64 = 1;
        const HIGH_A: u64 = 2;
        const HIGH_B: u64 = 3;
        let mut lanes = test_lanes(10 << 20);
        lanes.lanes.insert(NORMAL, test_lane(0, 32));
        lanes.lanes.insert(HIGH_A, test_lane(1, 32));
        lanes.lanes.insert(HIGH_B, test_lane(1, 32));

        // Keep both streams queued past the bound so exhaustion cannot rescue A.
        for _ in 0..MAX_HOL_BYPASS + 2 {
            push_read(&mut lanes, NORMAL, 6 << 20);
        }
        push_read(&mut lanes, HIGH_A, 6 << 20);
        let array: Array = Instance::create(
            Object::new("dstorage status array", &STATUS_VTABLE),
            StatusArray { entries: Box::new([AtomicI32::new(E_PENDING)]) },
        )
        .cast();
        let status = || Status { array, index: 0, submitted: Stamp::now() };
        // The observer and queued status each own a reference, including on panic.
        let observer = status();
        add_ref_instance(array);
        lanes
            .lanes
            .get_mut(&HIGH_A)
            .unwrap()
            .unsubmitted
            .lock()
            .unwrap()
            .push(Command::Status(status()));
        lanes.submit(HIGH_A);
        let lane = lanes.lanes.get_mut(&HIGH_B).unwrap();
        for _ in 0..MAX_HOL_BYPASS + 2 {
            let request = Request { destination_size: 60 << 20, ..test_req(4 << 20, ZLIB) };
            lane.unsubmitted.lock().unwrap().push(Command::Read(QueuedRequest::new(request), None));
        }
        lanes.submit(HIGH_B);

        let mut normal = lanes.start().expect("normal wins the initial class tie");
        assert_eq!(normal.lane, NORMAL);
        for _ in 0..=MAX_HOL_BYPASS {
            // Only B fits beside normal. Its 60 MiB output costs as much at high
            // priority as 6 MiB at normal priority, restoring the class tie.
            let bypass = lanes.start();
            if let Some(b) = &bypass {
                assert_eq!(b.lane, HIGH_B);
                assert_eq!(lanes.staged, lanes.staging);
                if probe_full {
                    // A third worker finding no space must not erase A's wait.
                    assert!(lanes.start().is_none());
                }
            }

            lanes.finish(&normal, Ok(()));
            // Give the finishing worker a turn before B releases its 4 MiB.
            let mut next = lanes.start();
            if let Some(b) = bypass {
                lanes.finish(&b, Ok(()));
                if next.is_none() {
                    next = lanes.start();
                }
            }
            let job = next.expect("a read must start after staging drains");
            assert_eq!(status_result(observer.array, 0), E_PENDING);
            if job.lane == HIGH_A {
                lanes.finish(&job, Ok(()));
                assert_eq!(status_result(observer.array, 0), S_OK);
                return;
            }
            assert_eq!(job.lane, NORMAL);
            normal = job;
        }
        panic!("high A never started within the bypass bound (probe_full={probe_full})");
    }

    #[test]
    fn two_workers_cannot_starve_a_normal_read_across_staging_drains() {
        const HIGH: u64 = 1;
        const A: u64 = 2;
        const B: u64 = 3;
        let mut lanes = test_lanes(STAGING);
        lanes.lanes.insert(HIGH, test_lane(1, 8));
        lanes.lanes.insert(A, test_lane(0, 8));
        lanes.lanes.insert(B, test_lane(0, 8));
        push_read(&mut lanes, HIGH, 16 << 20);
        let mut high = lanes.start().unwrap();
        push_read(&mut lanes, A, 18 << 20);

        // In weighted MiB, (high, normal) goes from (160, 0) to (160, 200)
        // after B, then (360, 200) after the next high. Both clocks advance
        // by 200 per cycle, so A wins while blocked and loses on every drain.
        for _ in 0..(2 * MAX_HOL_BYPASS + 2) {
            push_read(&mut lanes, HIGH, 20 << 20);
            if lanes.lanes[&B].reads.is_empty() {
                push_read(&mut lanes, B, 2 << 20);
            }

            // Only B fits alongside high. Worker two may also wait for A.
            if let Some(small) = lanes.start() {
                assert_eq!(small.lane, B);
                lanes.finish(&small, Ok(()));
                // Worker two retries before worker one releases staging.
                assert!(lanes.start().is_none());
            }
            lanes.finish(&high, Ok(()));
            let next = lanes.start().expect("pending work after a full drain");
            if next.lane == A {
                lanes.finish(&next, Ok(()));
                return;
            }
            assert_eq!(next.lane, HIGH);
            high = next;
        }
        panic!("the 18 MiB normal read never started despite repeated full drains");
    }

    #[test]
    fn removing_one_blocked_front_preserves_the_other_fronts_turn() {
        let (first, second, small, high) = (1, 2, 3, 4);
        let mut lanes = test_lanes(10 << 20);
        for id in [first, second, small] {
            lanes.lanes.insert(id, test_lane(0, 8));
        }
        lanes.lanes.insert(high, test_lane(1, 8));
        push_read(&mut lanes, small, 6 << 20);
        let hold = lanes.start().unwrap();
        push_read(&mut lanes, first, 8 << 20);
        push_read(&mut lanes, second, 8 << 20);
        push_read(&mut lanes, second, 8 << 20);

        // Both zero-clock fronts precede small. Only actual starts age them.
        for _ in 0..MAX_HOL_BYPASS {
            for _ in 0..=MAX_HOL_BYPASS {
                assert!(lanes.start().is_none());
            }
            push_read(&mut lanes, small, 4 << 20);
            let job = lanes.start().expect("failed probes spent the bypass budget");
            assert_eq!(job.lane, small);
            lanes.finish(&job, Ok(()));
        }

        lanes.lanes.remove(&first).unwrap();
        push_read(&mut lanes, high, 1 << 20);
        assert!(lanes.clock[lanes.lanes[&high].class] < lanes.clock[lanes.lanes[&second].class]);
        assert!(
            lanes.start().is_none(),
            "second must keep its turn while staging drains"
        );
        lanes.finish(&hold, Ok(()));
        let aged = lanes.start().unwrap();
        assert_eq!(aged.lane, second);
        lanes.finish(&aged, Ok(()));

        // Both fit again. The next front must inherit no priority boost.
        for expected in [high, second] {
            let job = lanes.start().unwrap();
            assert_eq!(job.lane, expected);
            lanes.finish(&job, Ok(()));
        }
    }

    #[test]
    fn growing_staging_wakes_a_blocked_read_before_completion() {
        check_staging_wake(false);
    }

    #[test]
    fn closing_a_blocked_winner_wakes_other_lanes_before_close_returns() {
        check_staging_wake(true);
    }

    fn check_staging_wake(close: bool) {
        use std::sync::mpsc;
        use std::time::{Duration, Instant};

        const LIMIT: Duration = Duration::from_secs(2);
        let mut lanes = test_lanes(16 << 20);
        lanes.lanes.insert(1, test_lane(0, 8));
        if close {
            // Tie the lane clocks after the hold so the earlier 12 MiB read wins.
            lanes.lanes.insert(2, test_lane(0, 8));
            push_read(&mut lanes, 2, 10 << 20);
            let warmup = lanes.start().unwrap();
            lanes.finish(&warmup, Ok(()));
        }
        push_read(&mut lanes, 1, 10 << 20);
        let hold = lanes.start().unwrap();
        push_read(&mut lanes, 1, 12 << 20);
        if close {
            for _ in 0..=MAX_HOL_BYPASS {
                push_read(&mut lanes, 2, 1 << 20);
            }
            for _ in 0..MAX_HOL_BYPASS {
                let small = lanes.start().unwrap();
                assert_eq!(small.lane, 2);
                lanes.finish(&small, Ok(()));
            }
            assert_eq!(lanes.lanes[&1].bypasses, MAX_HOL_BYPASS);
        }
        assert_eq!(lanes.staged, 10 << 20);
        let scheduler = Scheduler {
            lanes: Mutex::new(lanes),
            work: Condvar::new(),
            finished: Condvar::new(),
        };
        std::thread::scope(|scope| {
            let (ready, waiting) = mpsc::channel();
            let s = &scheduler;
            let worker = scope.spawn(move || {
                let mut lanes = s.lock();
                assert!(lanes.start().is_none());
                // The mutator cannot acquire lanes until wait atomically unlocks it.
                ready.send(()).unwrap();
                let deadline = Instant::now() + LIMIT;
                loop {
                    let left = deadline.saturating_duration_since(Instant::now());
                    let (guard, timeout) = s.work.wait_timeout(lanes, left).unwrap();
                    lanes = guard;
                    if timeout.timed_out() || Instant::now() >= deadline {
                        return None;
                    }
                    if let Some(job) = lanes.start() {
                        lanes.finish(&job, Ok(()));
                        return Some((job.lane, job.staging));
                    }
                }
            });
            waiting.recv_timeout(LIMIT).unwrap();
            let closer = if close {
                Some(scope.spawn(move || s.close_lane(1)))
            } else {
                s.set_staging(22 << 20);
                None
            };

            // Even on timeout or worker panic, let close finish before asserting.
            let progress = worker.join();
            let mut lanes = s.lock();
            let closing = lanes.lanes.get(&1).is_some_and(|lane| {
                lane.unsubmitted.lock().unwrap().closed
                    && lane.reads.is_empty()
                    && lane.running.contains_key(&hold.seq)
            });
            lanes.finish(&hold, Ok(()));
            drop(lanes);
            s.finished.notify_all();
            if let Some(closer) = closer {
                closer.join().unwrap();
                assert!(closing);
                assert!(!s.lock().lanes.contains_key(&1));
            }
            let expected = if close { (2, 1 << 20) } else { (1, 12 << 20) };
            assert_eq!(progress.unwrap(), Some(expected), "no progress before hold finished");
        });
    }

    #[test]
    fn cold_bcpack_file_requests_match_gdk_and_reject_bad_lane_ends() {
        use std::io::Write;

        // Start with an unopened store and fresh process-wide BCPack tables.
        const CHILD: &str = "SUSPECT_TEST_DSTORAGE_COLD_BCPACK";
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", std::thread::current().name().unwrap(), "--nocapture"])
                .env(CHILD, "1")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && stdout.contains("1 passed;"),
                "{stdout}{}",
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }

        // Synthetic GDK vectors from @wish131400 (upstream #1855) via @SergeAx
        // (upstream #470, GPL-3.0-or-later). See bogdy-formats/src/bcpack/tests.rs.
        const BC1: [u8; 72] = [
            0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x03, 0x03, 0x03, 0x03, 0x03, 0x03, 0x03,
            0x03, 0x01, 0x01, 0x20, 0x40, 0x20, 0x20, 0x40, 0x20, 0x01, 0x01, 0x04, 0x10, 0x04, 0x04,
            0x10, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x02, 0x05, 0x11, 0x05,
            0x05, 0x11, 0x05, 0x10, 0x10, 0x10, 0x10, 0x03, 0x03, 0x03, 0x03, 0x01, 0x01, 0x01, 0x01,
            0x01, 0x01, 0x01, 0x01, 0x00, 0x00, 0x00, 0x00, 0x02, 0x02, 0x02, 0x02,
        ];
        const BC4: [u8; 72] = [
            0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x03, 0x03, 0x03, 0x03, 0x03, 0x03, 0x03,
            0x03, 0x01, 0x01, 0x01, 0x01, 0x40, 0x40, 0x40, 0x40, 0x01, 0x01, 0x01, 0x01, 0x10, 0x10,
            0x10, 0x10, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x02, 0x02, 0x02, 0x11,
            0x11, 0x11, 0x11, 0x10, 0x10, 0x10, 0x10, 0x03, 0x03, 0x03, 0x03, 0x40, 0x40, 0x40, 0x40,
            0x10, 0x10, 0x10, 0x10, 0x00, 0x00, 0x00, 0x00, 0x11, 0x11, 0x11, 0x11,
        ];

        struct Fixture(std::path::PathBuf);
        impl Drop for Fixture {
            fn drop(&mut self) {
                let removed = std::fs::remove_file(&self.0);
                if !std::thread::panicking() {
                    removed.unwrap();
                }
            }
        }

        let run = |case: &str, bc: u64, packed: &[u8]| {
            let path = std::env::temp_dir().join(format!("bogdy-bcpack-{}-{case}.bin", std::process::id()));
            let mut writer = std::fs::File::create_new(&path).unwrap();
            let fixture = Fixture(path);
            let written = writer.write_all(packed);
            drop(writer);
            written.unwrap();

            let handle = std::fs::File::open(&fixture.0).unwrap();
            let id = store::FileId::of(&fixture.0.to_string_lossy(), &handle).unwrap();
            let file = Instance::create(Object::new("dstorage file", &FILE_VTABLE), File::new(handle, Some(id)));
            let mut out = [0xa5u8; 8];
            let request = QueuedRequest::new(Request {
                source: file.cast_const(),
                destination: out.as_mut_ptr().cast(),
                destination_size: out.len() as u32,
                ..test_req(packed.len() as u32, bc << 1)
            });
            release::<File>(file.cast()); // The queue owns the remaining reference.
            let result = execute(&request, Some(&Destination::Title), None);
            drop(request);
            (result, out)
        };

        let (result, out) = run("bc4", 4, &BC4);
        assert!(matches!(result, Ok(Served::Decoded)));
        assert_eq!(out, [0x80, 0x80, 0x49, 0x92, 0x24, 0x49, 0x92, 0x24]);
        let (result, out) = run("bc1", 1, &BC1);
        assert!(matches!(result, Ok(Served::Decoded)));
        assert_eq!(out, [0, 0, 0, 0, 0xaa, 0xaa, 0xaa, 0xaa]);

        // Request exactly the bytes on disk so truncation reaches the decoder.
        let mut damaged = BC4;
        *damaged.last_mut().unwrap() ^= 1;
        for (case, bytes) in [("truncated", &BC4[..BC4.len() - 1]), ("damaged", &damaged[..])] {
            let (result, out) = run(case, 4, bytes);
            assert_eq!(result.map(drop), Err(INVALID_DATA), "{case}");
            assert_eq!(out, [0xa5; 8], "{case}");
        }
    }

    #[test]
    fn archive_readers_are_reused_per_worker_and_released_with_the_file() {
        use std::os::windows::io::AsRawHandle;
        let path =
            std::env::temp_dir().join(format!("bogdy-dstorage-pool-{}.bin", std::process::id()));
        std::fs::write(&path, b"hello").unwrap();
        let file = File::new(std::fs::File::open(&path).unwrap(), None);
        std::thread::scope(|scope| {
            let worker = |slot| {
                READER_SLOT.set((slot, 2));
                let reader = file.reader(false);
                assert!(std::ptr::eq(reader, file.reader(false)));
                assert_ne!(reader.as_raw_handle(), file.file.as_raw_handle());
                reader.as_raw_handle() as usize
            };
            let first = scope.spawn(move || worker(0));
            let second = scope.spawn(move || worker(1));
            assert_ne!(first.join().unwrap(), second.join().unwrap());
        });
        drop(file);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn plain_file_reads_use_the_mip_hold_directly_and_clear_the_tail() {
        use bogdy_gpu::mips;

        let path = std::env::temp_dir().join(format!("bogdy-dstorage-mip-{}.bin", std::process::id()));
        std::fs::write(&path, b"hello").unwrap();
        let mut state = File::new(std::fs::File::open(&path).unwrap(), None);
        // Simulate a short read after a successful range check.
        state.length = Some(8);
        let file = Instance::create(Object::new("dstorage file", &FILE_VTABLE), state);
        for (offset, size, expected) in [
            (2, 3, Ok(())),
            (0, 8, Err(END_OF_FILE)),
            (u64::MAX, 3, Err(END_OF_FILE)),
            (u64::MAX, 0, Ok(())),
        ] {
            // A detached read has a real pooled buffer and hold but drops
            // the bytes at landing without creating a GPU texture.
            let at = mips::read_into(mips::HANDLE, 0, 8);
            let into = mips::destination(at as usize, 8);
            assert!(matches!(into, Destination::Buffer(_)));
            // SAFETY: our hold covers all eight bytes, with no other writer.
            unsafe { at.write_bytes(0xa5, 8) };
            let request = Request {
                destination: at.cast(),
                destination_size: 8,
                source: file.cast_const(),
                offset,
                ..test_req(size, 0)
            };
            Scratch::read(8).unwrap().fill(0xcc);
            inflate_cache::tests::NOTIFIED.set(None);
            let result = execute(&request, Some(&into), None);
            assert_eq!(result.map(drop), expected);
            assert_eq!(inflate_cache::tests::NOTIFIED.take(), None);
            assert_eq!(&*Scratch::read(8).unwrap(), &[0xcc; 8]);
            // SAFETY: execution is complete and the hold remains live.
            let out = unsafe { std::slice::from_raw_parts(at, 8) };
            match size {
                0 => assert_eq!(out, &[0; 8]),
                3 if offset == 2 => assert_eq!(out, b"llo\0\0\0\0\0"),
                3 => assert_eq!(out, &[0xa5; 8]),
                8 => assert_eq!(out, b"hello\xa5\xa5\xa5"),
                _ => unreachable!(),
            }
            mips::landed(into, expected.is_ok());
        }
        release::<File>(file.cast());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_short_file_read_cannot_publish_an_earlier_requests_bytes() {
        let path = std::env::temp_dir().join(format!("bogdy-dstorage-short-{}.bin", std::process::id()));
        std::fs::write(&path, b"hello").unwrap();
        let mut state = File::new(std::fs::File::open(&path).unwrap(), None);
        // Simulate an unexpected short read after the original range check.
        state.length = Some(8);
        let file = Instance::create(Object::new("dstorage file", &FILE_VTABLE), state);
        let mut out = [0xa5u8; 8];
        let request = Request {
            destination: out.as_mut_ptr().cast(),
            source: file.cast_const(),
            ..test_req(8, 0)
        };
        Scratch::read(8).unwrap().fill(0xcc);
        inflate_cache::tests::NOTIFIED.set(None);
        assert!(matches!(execute(&request, Some(&Destination::Title), None), Err(END_OF_FILE)));
        assert_eq!(inflate_cache::tests::NOTIFIED.take(), None);
        assert_eq!(out, [0xa5; 8]);
        let short = Request { source_size: 3, offset: 2, ..request };
        assert!(matches!(execute(&short, Some(&Destination::Title), None), Ok(Served::Plain)));
        assert_eq!(inflate_cache::tests::NOTIFIED.take(), Some((out.as_ptr() as usize, 3)));
        assert_eq!(&out, b"llo\xa5\xa5\xa5\xa5\xa5");
        release::<File>(file.cast());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn short_reread_counts_only_the_prefix_and_preserves_the_decode_error() {
        let path = std::env::temp_dir().join(format!("bogdy-dstorage-retry-{}.rpf", std::process::id()));
        std::fs::write(&path, b"hello").unwrap();
        let handle = std::fs::File::open(&path).unwrap();
        let mut bytes = [0xa5; 4];
        assert_eq!(read_exact_at(&handle, &mut bytes, 2), Err((3, END_OF_FILE)));
        assert_eq!(&bytes, b"llo\xa5");
        let name = r"X:\private/folder\TEST.RPF";
        assert_eq!(basename(name), "TEST.RPF");
        let id = store::FileId::of(name, &handle).unwrap();
        assert_eq!(id.basename(), Some("test.rpf"));
        let file = Instance::create(Object::new("dstorage file", &FILE_VTABLE), File::new(handle, Some(id)));
        let request = Request {
            source: file.cast_const(),
            offset: 2,
            destination_size: 65536,
            ..test_req(4, ZLIB)
        };
        let mut out = vec![0xa5; 65536];
        assert_eq!(unpack(&request, 0, None, b"bad!", &mut out), Err(INVALID_DATA));
        assert!(out.iter().all(|&b| b == 0xa5));
        release::<File>(file.cast());
        std::fs::remove_file(path).unwrap();
    }

    /// A file read whose range runs past the file's end fails with
    /// `END_OF_FILE` before the request's size is allocated.
    #[test]
    fn a_past_eof_file_read_fails_without_allocating_source_size() {
        let path = std::env::temp_dir().join(format!("bogdy-dstorage-eof-{}.bin", std::process::id()));
        std::fs::write(&path, b"hello").unwrap();
        let state = File::new(std::fs::File::open(&path).unwrap(), None);
        let file = Instance::create(Object::new("dstorage file", &FILE_VTABLE), state);
        let mut out = [0xa5u8; 4];
        let request = Request {
            destination: out.as_mut_ptr().cast(),
            source: file.cast_const(),
            offset: 2,
            ..test_req(u32::MAX, 0)
        };
        assert!(matches!(read_file_bytes(&request), Err(END_OF_FILE)));
        assert!(matches!(read_source(&request, None), Err(END_OF_FILE)));
        let overflow = Request {
            offset: u64::MAX,
            source_size: 4,
            destination_size: 4,
            ..request
        };
        assert!(matches!(execute(&overflow, Some(&Destination::Title), None), Err(END_OF_FILE)));
        assert_eq!(out, [0xa5; 4]);
        let empty = Request { source_size: 0, ..overflow };
        assert!(read_file_bytes(&empty).unwrap().is_empty());
        // A range that fits is still read, and its bytes still come back.
        let in_range = Request { offset: 1, ..overflow };
        assert!(matches!(execute(&in_range, Some(&Destination::Title), None), Ok(Served::Plain)));
        assert_eq!(&out, b"ello");
        release::<File>(file.cast());
        std::fs::remove_file(&path).unwrap();
    }

    fn new_array(entries: usize) -> Array {
        Instance::create(
            Object::new("dstorage status array", &STATUS_VTABLE),
            StatusArray { entries: (0..entries).map(|_| AtomicI32::new(E_PENDING)).collect() },
        )
        .cast()
    }

    /// Enqueues a status entry (holding its own reference), not submitted.
    fn push_status(lanes: &mut Lanes, id: u64, array: Array, index: u32) {
        add_ref_instance(array);
        let status = Status { array, index, submitted: Stamp::now() };
        lanes.lanes.get_mut(&id).unwrap().unsubmitted.lock().unwrap().commands.push(Command::Status(status));
    }

    /// Enqueues a read, not submitted.
    fn enqueue(lanes: &mut Lanes, id: u64, request: Request) {
        let read = Command::Read(QueuedRequest::new(request), None);
        lanes.lanes.get_mut(&id).unwrap().unsubmitted.lock().unwrap().commands.push(read);
    }

    /// Only a request that reads on in the same file, at most [`MAX_GAP`]
    /// after the end of the one before, is its neighbour.
    #[test]
    fn neighbours_read_on_in_the_same_file_within_the_gap() {
        let (a, b) = (0x1000 as *const c_void, 0x2000 as *const c_void);
        let at = |source, offset, size, options| Request { source, offset, ..test_req(size, options) };
        let first = at(a, 1000, 100, ZLIB);
        for gap in [0, 100, MAX_GAP] {
            assert_eq!(first.gap_after(&at(a, 1100 + gap, 50, 1 << 1)), Some(gap));
            assert_eq!(first.gap_after(&at(a, 1100 + gap, 50, 0)), Some(gap), "a plain copy too");
        }
        for (why, next) in [
            ("past the gap", at(a, 1100 + MAX_GAP + 1, 50, ZLIB)),
            ("another file", at(b, 1100, 50, ZLIB)),
            ("a repeat", at(a, 1000, 100, ZLIB)),
            ("an overlap", at(a, 1050, 100, ZLIB)),
            ("a step back", at(a, 0, 10, ZLIB)),
            ("a memory source", at(a, 1100, 50, ZLIB | MEMORY_SOURCE)),
            ("a page destination", at(a, 1100, 50, PAGE_DESTINATION)),
            ("an empty source", at(a, 1100, 0, ZLIB)),
            ("an end past u64", at(a, u64::MAX - 10, 50, ZLIB)),
        ] {
            assert_eq!(first.gap_after(&next), None, "{why}");
        }
        assert_eq!(at(a, 1000, 0, ZLIB).gap_after(&at(a, 1000, 50, ZLIB)), None, "after an empty source");
    }

    /// Starts reads until `n` have run, each finished at once; their lanes.
    fn run_lanes(lanes: &mut Lanes, n: usize) -> Vec<u64> {
        (0..n)
            .map(|_| {
                let job = lanes.start().expect("a read to start");
                lanes.finish(&job, Ok(()));
                job.lane
            })
            .collect()
    }

    #[test]
    fn should_read_the_order_switch() {
        assert!(order_is_oldest(None));
        assert!(order_is_oldest(Some("oldest")));
        assert!(order_is_oldest(Some("whatever")));
        assert!(!order_is_oldest(Some(" Share ")));
    }

    /// Two batches in the ring: with `oldest` the first runs to its end
    /// before the second starts; with `share` they alternate, as before.
    #[test]
    fn oldest_batch_goes_first_in_the_ring() {
        for oldest in [false, true] {
            let mut lanes = test_lanes(STAGING);
            lanes.oldest = oldest;
            lanes.lanes.insert(1, test_lane(0, 4159));
            lanes.lanes.insert(2, test_lane(0, 4159));
            for id in [1, 2] {
                for _ in 0..3 {
                    enqueue(&mut lanes, id, test_req(32 << 10, ZLIB));
                }
                lanes.submit(id);
            }
            let expected = if oldest { [1, 1, 1, 2, 2, 2] } else { [1, 2, 1, 2, 1, 2] };
            assert_eq!(run_lanes(&mut lanes, 6), expected, "oldest={oldest}");
        }
    }

    /// A queue outside the ring keeps its share against the ring as a whole:
    /// it waits at most one read behind a batch of 1,000.
    #[test]
    fn a_small_queue_is_not_starved_by_the_ring() {
        let mut lanes = test_lanes(STAGING);
        lanes.oldest = true;
        lanes.lanes.insert(1, test_lane(0, 4159));
        lanes.lanes.insert(2, test_lane(0, 64));
        for _ in 0..1000 {
            enqueue(&mut lanes, 1, test_req(32 << 10, ZLIB));
        }
        lanes.submit(1);
        assert_eq!(run_lanes(&mut lanes, 10), [1; 10]);
        for _ in 0..3 {
            enqueue(&mut lanes, 2, test_req(32 << 10, ZLIB));
        }
        lanes.submit(2);
        assert_eq!(run_lanes(&mut lanes, 6), [2, 1, 2, 1, 2, 1]);
    }

    /// The staging, bypass and helper tests give the same results when every
    /// lane is a ring lane served oldest first.
    #[test]
    fn oldest_first_keeps_class_weights_and_the_bypass_limit() {
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                AS_RING.set(false);
            }
        }
        AS_RING.set(true);
        let _reset = Reset;
        assert!(test_lanes(STAGING).oldest && test_lane(0, 8).capacity >= RING);
        plain_reads_do_not_block_decode_and_large_reads_release_staging_on_failure();
        submit_reuses_the_lane_allocation_without_reordering_reads();
        start_bypasses_head_of_line_blocking_across_lanes_and_allows_first_large_request();
        start_prevents_hol_starvation_under_sustained_small_requests();
        check_high_lane_wait(true);
        check_high_lane_wait(false);
        two_workers_cannot_starve_a_normal_read_across_staging_drains();
        removing_one_blocked_front_preserves_the_other_fronts_turn();
        check_staging_wake(false);
        check_staging_wake(true);
        burst_workers_stay_idle_on_light_load_and_wake_on_backlog_or_urgent_lanes();
        failed_primary_spawns_leave_a_worker_for_small_queues_or_fail_startup();
    }

    #[test]
    fn a_batch_is_timed_until_all_earlier_ones_end() {
        use std::time::{Duration, Instant};
        let ms = Duration::from_millis;
        let t0 = Instant::now();
        let mut batches = Batches::default();
        let mut seen = Vec::new();
        batches.push(1, 10, t0);
        batches.push(3, 11, t0 + ms(5));
        batches.push(6, 12, t0 + ms(7));
        batches.end(3);
        batches.ready(t0 + ms(20), |d| seen.push(d));
        assert!(seen.is_empty(), "the oldest has not ended");
        batches.end(1);
        batches.ready(t0 + ms(30), |d| seen.push(d));
        assert_eq!(seen, [ms(30), ms(25)], "both, oldest first, at the oldest's end");
        // A closed queue's open batch never ends and is not reported.
        batches.push(8, 13, t0 + ms(31));
        batches.end(8);
        batches.forget(12);
        batches.ready(t0 + ms(40), |d| seen.push(d));
        assert_eq!(seen, [ms(30), ms(25), ms(9)]);
        assert!(batches.0.is_empty());
    }

    #[test]
    fn a_ring_batch_ends_with_its_status_and_a_status_without_reads_is_none() {
        let array = new_array(3);
        let mut lanes = test_lanes(STAGING);
        lanes.lanes.insert(1, test_lane(0, 4159));
        lanes.lanes.insert(2, test_lane(0, 64));
        push_status(&mut lanes, 1, array, 0);
        lanes.submit(1);
        assert!(lanes.batches.0.is_empty(), "a status after no reads");
        assert_eq!(status_result(array, 0), S_OK);
        for id in [1, 2] {
            enqueue(&mut lanes, id, test_req(4096, ZLIB));
            push_status(&mut lanes, id, array, id as u32);
            lanes.submit(id);
        }
        assert_eq!(lanes.batches.0.len(), 1, "only the ring lane's");
        let ring = lanes.start().unwrap();
        assert_eq!(ring.lane, 1);
        let other = lanes.start().unwrap();
        lanes.finish(&other, Ok(()));
        assert_eq!(lanes.batches.0.len(), 1);
        lanes.finish(&ring, Ok(()));
        assert!(lanes.batches.0.is_empty(), "ended and reported");
        assert_eq!((status_result(array, 1), status_result(array, 2)), (S_OK, S_OK));

        // Closing a ring lane with an open batch leaves nothing behind.
        enqueue(&mut lanes, 1, test_req(4096, ZLIB));
        push_status(&mut lanes, 1, array, 1);
        lanes.submit(1);
        assert_eq!(lanes.batches.0.len(), 1);
        let scheduler = Scheduler { lanes: Mutex::new(lanes), work: Condvar::new(), finished: Condvar::new() };
        scheduler.close_lane(1);
        assert!(scheduler.lock().batches.0.is_empty());
        release(array);
    }

    const NO_SYSTEM_RESOURCES_HR: HRESULT = 0x8007_05AA_u32 as i32;

    fn refused() -> std::io::Error {
        std::io::Error::from_raw_os_error(ERROR_NO_SYSTEM_RESOURCES)
    }

    fn pattern_byte(at: u64) -> u8 {
        (at.wrapping_mul(31) ^ (at >> 8)) as u8
    }

    /// [`read_whole`] with retries on and a clock that moves only by its
    /// waits and by `took` per read; the result and the waits.
    fn read_with_clock(
        out: &mut [u8],
        offset: u64,
        took: std::time::Duration,
        mut read: impl FnMut(&mut [u8], u64) -> std::io::Result<usize>,
    ) -> (Result<(), (usize, HRESULT)>, Vec<std::time::Duration>) {
        let clock = std::cell::Cell::new(std::time::Instant::now());
        let mut waits = Vec::new();
        let result = read_whole(
            out,
            offset,
            true,
            |buf, at| {
                clock.set(clock.get() + took);
                read(buf, at)
            },
            |d| {
                waits.push(d);
                clock.set(clock.get() + d);
            },
            || clock.get(),
        );
        (result, waits)
    }

    #[test]
    fn should_read_the_resource_retry_switch() {
        assert!(retry_is_on(None));
        assert!(retry_is_on(Some("1")));
        assert!(!retry_is_on(Some(" Off ")));
        assert!(!retry_is_on(Some("0")));
    }

    /// A refused small read waits and goes on from its first unread byte.
    #[test]
    fn transient_no_system_resources_retries_and_resumes_at_unread_offset() {
        let run = |refusals: std::ops::Range<usize>, out: &mut [u8]| {
            let (mut calls, mut retried_at) = (0, Vec::new());
            let (result, waits) = read_with_clock(out, 40, std::time::Duration::ZERO, |buf, at| {
                calls += 1;
                if refusals.contains(&(calls - 1)) {
                    retried_at.push(at);
                    return Err(refused());
                }
                buf[..2].copy_from_slice(&[at as u8, at.wrapping_add(1) as u8]);
                Ok(2)
            });
            (result, calls, retried_at, waits)
        };
        let mut clean = [0u8; 6];
        assert_eq!(run(0..0, &mut clean), (Ok(()), 3, Vec::new(), Vec::new()));
        assert_eq!(clean, [40, 41, 42, 43, 44, 45]);
        let mut recovered = [0u8; 6];
        assert_eq!(run(1..4, &mut recovered), (Ok(()), 6, vec![42, 42, 42], RESOURCE_RETRY_BACKOFFS.to_vec()));
        assert_eq!(recovered, [40, 41, 42, 43, 44, 45]);
        assert_eq!(run(0..0, &mut []), (Ok(()), 0, Vec::new(), Vec::new()));
    }

    /// A refused large read halves its piece, without waiting, and every
    /// byte lands at its offset, after a short read and an uneven rest too.
    #[test]
    fn large_no_system_resources_splits_chunk_size_and_preserves_offsets() {
        let fill = |buf: &mut [u8], at: u64| {
            for (i, byte) in buf.iter_mut().enumerate() {
                *byte = pattern_byte(at + i as u64);
            }
        };
        let mut out = vec![0u8; 512 << 10];
        let mut calls = Vec::new();
        let (result, waits) = read_with_clock(&mut out, 0x10_0000, std::time::Duration::ZERO, |buf, at| {
            calls.push((at, buf.len()));
            if buf.len() > (128 << 10) {
                return Err(refused());
            }
            fill(buf, at);
            Ok(buf.len())
        });
        assert_eq!((result, waits), (Ok(()), Vec::new()));
        let pieces = [(0x10_0000, 512 << 10), (0x10_0000, 256 << 10), (0x10_0000, 128 << 10)];
        let rest = [(0x12_0000, 128 << 10), (0x14_0000, 128 << 10), (0x16_0000, 128 << 10)];
        assert_eq!(calls, [pieces, rest].concat());
        assert!(out.iter().enumerate().all(|(i, &b)| b == pattern_byte(0x10_0000 + i as u64)));

        let mut out = vec![0u8; 204_837];
        let mut calls = Vec::new();
        let (result, waits) = read_with_clock(&mut out, 777, std::time::Duration::ZERO, |buf, at| {
            calls.push((at, buf.len()));
            match calls.len() {
                1 => {
                    fill(&mut buf[..30_000], at);
                    Ok(30_000)
                }
                2..=4 => Err(refused()),
                _ => {
                    fill(buf, at);
                    Ok(buf.len())
                }
            }
        });
        assert_eq!((result, waits), (Ok(()), vec![std::time::Duration::from_millis(10)]));
        assert_eq!(
            calls,
            [
                (777, 204_837),
                (30_777, 174_837),
                (30_777, 87_418),
                (30_777, MIN_READ_CHUNK),
                (30_777, MIN_READ_CHUNK),
                (96_313, MIN_READ_CHUNK),
                (161_849, 43_765),
            ]
        );
        assert!(out.iter().enumerate().all(|(i, &b)| b == pattern_byte(777 + i as u64)));
    }

    /// A read refused for good fails after its waits, or at the deadline.
    #[test]
    fn persistent_no_system_resources_fails_closed_on_attempt_and_deadline_bounds() {
        let zero = std::time::Duration::ZERO;
        let mut calls = 0;
        let (result, waits) = read_with_clock(&mut [0u8; 16], 0, zero, |_, _| {
            calls += 1;
            Err(refused())
        });
        assert_eq!((result, calls), (Err((0, NO_SYSTEM_RESOURCES_HR)), 4));
        assert_eq!(waits, RESOURCE_RETRY_BACKOFFS);

        let mut lengths = Vec::new();
        let (result, waits) = read_with_clock(&mut vec![0u8; 256 << 10], 0, zero, |buf, _| {
            lengths.push(buf.len());
            Err(refused())
        });
        assert_eq!(result, Err((0, NO_SYSTEM_RESOURCES_HR)));
        assert_eq!(lengths, [256 << 10, 128 << 10, MIN_READ_CHUNK, MIN_READ_CHUNK, MIN_READ_CHUNK, MIN_READ_CHUNK]);
        assert_eq!(waits, RESOURCE_RETRY_BACKOFFS);

        let mut calls = 0;
        let slow = std::time::Duration::from_millis(200);
        let (result, waits) = read_with_clock(&mut vec![0u8; 256 << 10], 0, slow, |_, _| {
            calls += 1;
            Err(refused())
        });
        assert_eq!((result, calls), (Err((0, NO_SYSTEM_RESOURCES_HR)), 4));
        assert_eq!(waits, [std::time::Duration::from_millis(10)]);
    }

    /// Any other error, an early end, an offset past `u64` and a read that
    /// says it read more than asked fail at once; with the switch off, so
    /// does a refused read, as before.
    #[test]
    fn other_errors_and_eof_fail_immediately_without_retry_or_split() {
        let zero = std::time::Duration::ZERO;
        let mut out = vec![0u8; 256 << 10];
        let mut calls = 0;
        let (result, waits) = read_with_clock(&mut out, 10, zero, |buf, at| {
            calls += 1;
            if calls == 1 {
                buf[..2].copy_from_slice(&[at as u8, (at + 1) as u8]);
                return Ok(2);
            }
            Err(std::io::Error::from_raw_os_error(5))
        });
        assert_eq!((result, calls, waits), (Err((2, 0x8007_0005_u32 as i32)), 2, Vec::new()));
        assert_eq!(out[..2], [10, 11]);

        let mut calls = 0;
        let (result, waits) = read_with_clock(&mut vec![0u8; 256 << 10], 0, zero, |_, _| {
            calls += 1;
            Err(if calls == 1 { refused() } else { std::io::Error::from_raw_os_error(23) })
        });
        assert_eq!((result, calls, waits), (Err((0, 0x8007_0017_u32 as i32)), 2, Vec::new()));

        let synthetic = read_with_clock(&mut [0u8; 4], 0, zero, |_, _| Err(std::io::Error::other("synthetic")));
        assert_eq!(synthetic, (Err((0, E_INVALIDARG)), Vec::new()));
        assert_eq!(read_with_clock(&mut [0u8; 4], 0, zero, |_, _| Ok(0)), (Err((0, END_OF_FILE)), Vec::new()));
        let past = read_with_clock(&mut [0u8; 8], u64::MAX - 3, zero, |_, _| Ok(4));
        assert_eq!(past, (Err((4, END_OF_FILE)), Vec::new()));
        let more = read_with_clock(&mut [0u8; 8], 0, zero, |buf, _| Ok(buf.len() + 1));
        assert_eq!(more, (Err((0, E_FAIL)), Vec::new()));

        let mut calls = 0;
        let off = read_whole(
            &mut [0u8; 16],
            0,
            false,
            |_, _| {
                calls += 1;
                Err(refused())
            },
            |_| panic!("no wait with the switch off"),
            std::time::Instant::now,
        );
        assert_eq!((off, calls), (Err((0, NO_SYSTEM_RESOURCES_HR)), 1));
    }

    // VODKA 19c68e6: the worker tiers it relies on (`few` off, as there).
    #[test]
    fn streaming_keeps_the_full_ram_tier_above_twelve_threads() {
        let pool = |ram, threads, ecores| {
            let base = dstorage_workers_for(Some(ram), threads);
            let primary = streaming_workers(base, threads, ecores, false);
            (primary, burst_workers_for(base, primary, ecores))
        };
        assert_eq!(pool(32, 12, 0), (2, 2));
        assert_eq!(pool(32, 13, 0), (12, 0));
        assert_eq!(pool(32, 15, 0), (12, 0));
        assert_eq!(pool(32, 16, 0), (12, 0));
        assert_eq!(pool(64, 16, 0), (16, 0));
        assert_eq!(pool(16, 16, 0), (4, 0));
        assert_eq!(pool(32, 16, 6), (6, 0));
        assert_eq!(pool(32, 17, 0), (12, 0));
    }

    // VODKA 19c68e6 (#2619): `read_exact_with`'s cases, on [`reclaiming`]
    // with the retry switch off, as VODKA reads.
    #[test]
    fn archive_pressure_reclaims_once_and_resumes_at_the_unread_suffix() {
        let released = std::cell::Cell::new(false);
        let mut out = [0; 4];
        let mut calls = 0;
        let read = |buf: &mut [u8], at: u64| {
            calls += 1;
            match calls {
                1 => {
                    assert_eq!(at, 17);
                    buf[..2].copy_from_slice(b"ab");
                    Ok(2)
                }
                2 => Err(std::io::Error::from_raw_os_error(1450)),
                3 => {
                    assert!(released.get());
                    assert_eq!(at, 19);
                    buf.copy_from_slice(b"cd");
                    Ok(2)
                }
                _ => unreachable!(),
            }
        };
        let result = read_whole(
            &mut out,
            17,
            false,
            reclaiming(read, || released.set(true)),
            |_| panic!("no wait with the switch off"),
            std::time::Instant::now,
        );
        assert_eq!(result, Ok(()));
        assert_eq!(&out, b"abcd");
    }

    #[test]
    fn archive_pressure_is_bounded_and_other_errors_pass_through() {
        let pressure = 0x8007_05aau32 as i32;
        let denied = 0x8007_0005u32 as i32;
        for (first, last, expected, done, reclaims) in [
            (5, Ok(0), denied, 2, 0),
            (1450, Err(1450), pressure, 3, 1),
            (1450, Err(5), denied, 3, 1),
            (1450, Ok(0), END_OF_FILE, 3, 1),
        ] {
            let mut out = [0; 4];
            let mut steps = [Ok(2), Err(first), Ok(1), last].into_iter();
            let mut releases = 0;
            let result = read_whole(
                &mut out,
                17,
                false,
                reclaiming(
                    |buf, at| {
                        assert_eq!(at + buf.len() as u64, 21);
                        match steps.next().unwrap() {
                            Ok(n) => {
                                buf[..n].fill(1);
                                Ok(n)
                            }
                            Err(code) => Err(std::io::Error::from_raw_os_error(code)),
                        }
                    },
                    || releases += 1,
                ),
                |_| panic!("no wait with the switch off"),
                std::time::Instant::now,
            );
            assert_eq!(result, Err((done, expected)));
            assert_eq!(releases, reclaims);
            assert_eq!(out, if done == 2 { [1, 1, 0, 0] } else { [1, 1, 1, 0] });
        }
    }

    /// Unset, the helpers are as before (2 on 12 threads and 16 GB); the
    /// switch sets them, 14 at most; an explicit worker count has none.
    #[test]
    fn helper_count() {
        let counts =
            |explicit, burst: Option<&str>| worker_counts(explicit, asked_burst(burst), Some(16), 12, 0, true, false);
        assert_eq!(counts(None, None), (2, 2));
        assert_eq!(counts(None, Some("many")), (2, 2));
        assert_eq!(counts(None, Some(" 0 ")), (2, 0));
        assert_eq!(counts(None, Some("6")), (2, 6));
        assert_eq!(counts(None, Some("40")), (2, 14));
        assert_eq!(counts(Some(8), Some("6")), (8, 0));
        assert_eq!(counts(Some(0), None), (1, 0));
        // E-cores: no helpers unless asked.
        assert_eq!(worker_counts(None, None, Some(32), 20, 8, true, false), (8, 0));
        assert_eq!(worker_counts(None, Some(2), Some(32), 20, 8, true, false), (8, 2));
    }

    /// `SUSPECT_DSTORAGE_FEW_WORKERS` (Tequila 7adc418): 2 primaries up to 16 threads, 4 up to
    /// 24, the rest helpers (at most 2); E-cores and an explicit count as before.
    #[test]
    fn few_workers_bound_the_primaries_of_a_16_thread_cpu() {
        assert_eq!(streaming_workers(12, 16, 0, true), 2);
        assert_eq!(streaming_workers(12, 12, 0, true), 2);
        assert_eq!(streaming_workers(16, 24, 0, true), 4);
        assert_eq!(streaming_workers(16, 32, 0, true), 16);
        assert_eq!(streaming_workers(12, 16, 6, true), 6);
        assert_eq!(streaming_workers(1, 16, 0, true), 1);
        // 8C/16T: 16 GB gave 4 primaries and no helpers, 32 GB 12; now 2 and 2.
        assert_eq!(worker_counts(None, None, Some(16), 16, 0, false, false), (4, 0));
        assert_eq!(worker_counts(None, None, Some(32), 16, 0, false, false), (12, 0));
        assert_eq!(worker_counts(None, None, Some(16), 16, 0, false, true), (2, 2));
        assert_eq!(worker_counts(None, None, Some(32), 16, 0, false, true), (2, 2));
        assert_eq!(worker_counts(None, None, Some(64), 24, 0, false, true), (4, 2));
        assert_eq!(worker_counts(Some(6), None, Some(16), 16, 0, false, true), (6, 0));
        assert_eq!(worker_counts(None, None, Some(32), 20, 8, true, true), (8, 0));
    }

    /// `SUSPECT_DSTORAGE_IO_HINT` (Tequila ae01ee1): mips and High/Realtime reads at normal
    /// priority, the rest low.
    #[test]
    fn mips_and_high_queues_read_in_the_foreground() {
        assert!(foreground(false, true) && foreground(true, false) && foreground(true, true));
        assert!(!foreground(false, false));
        assert!(read_is_foreground(true, None));
        assert!(read_is_foreground(true, Some(&Destination::Title)));
        assert!(!read_is_foreground(false, Some(&Destination::Title)));
        assert!(!read_is_foreground(false, None));
        // A worker's flag is off between reads; off, every read takes the normal pool.
        assert!(!READ_FOREGROUND.get());
        assert_eq!(std::mem::align_of::<AlignedHint>(), 8);
    }

    #[test]
    fn should_read_the_join_switch() {
        assert_eq!(parse_join_kb(None), 512 << 10);
        assert_eq!(parse_join_kb(Some("big")), 512 << 10);
        assert_eq!(parse_join_kb(Some(" 0 ")), 0);
        assert_eq!(parse_join_kb(Some("8")), 64 << 10);
        assert_eq!(parse_join_kb(Some("256")), 256 << 10);
        assert_eq!(parse_join_kb(Some("4096")), 1024 << 10);
    }

    /// A file of the temp folder opened as the title opens one, for the
    /// joining tests; removed once every request on it has ended.
    struct TestFile {
        path: std::path::PathBuf,
        file: *mut c_void,
    }

    impl TestFile {
        fn new(name: &str, bytes: &[u8]) -> Self {
            Self::with(name, bytes, |_| {})
        }

        /// With its state changed by `edit` before any read.
        fn with(name: &str, bytes: &[u8], edit: impl FnOnce(&mut File)) -> Self {
            let path = std::env::temp_dir().join(format!("bogdy-dstorage-join-{}-{name}.bin", std::process::id()));
            std::fs::write(&path, bytes).unwrap();
            let handle = std::fs::File::open(&path).unwrap();
            let id = store::FileId::of(&path.to_string_lossy(), &handle);
            let mut state = File::new(handle, id);
            edit(&mut state);
            let file = Instance::create(Object::new("dstorage file", &FILE_VTABLE), state);
            Self { path, file }
        }

        /// `size` bytes at `offset`, as many decoded, into nowhere.
        fn at(&self, offset: u64, size: u32, options: u64) -> Request {
            Request { source: self.file.cast_const(), offset, ..test_req(size, options) }
        }

        fn state(&self) -> &File {
            // SAFETY: the test's own reference keeps the file.
            &unsafe { &*self.file.cast::<Instance<File>>() }.state
        }
    }

    impl Drop for TestFile {
        fn drop(&mut self) {
            release::<File>(self.file.cast());
            let removed = std::fs::remove_file(&self.path);
            if !std::thread::panicking() {
                removed.unwrap();
            }
        }
    }

    /// The pieces of a started group: the read that started, then the
    /// reads joined to it.
    fn pieces(mut job: Job) -> Vec<Job> {
        let with = std::mem::take(&mut job.with);
        std::iter::once(job).chain(with).collect()
    }

    /// Neighbours within the gap join the read that starts; the first past it
    /// waits for its own start. Every piece runs on its own (status order,
    /// closing, the pager's question), the clocks are charged with the sum,
    /// the whole span is staged until the last piece ends, and the group
    /// holds one primary worker.
    #[test]
    fn a_run_of_neighbours_is_taken_with_the_front() {
        let file = TestFile::new("run", &[0; 16]);
        let mut lanes = test_lanes(STAGING);
        lanes.lanes.insert(1, test_lane(0, 64));
        let class = lanes.lanes[&1].class;
        // Gaps of 0, 100, 4096 and 4097 bytes.
        let reads = [0, 1000, 2100, 7196, 12293];
        for (k, offset) in reads.into_iter().enumerate() {
            let destination = (0x10000 * (k + 1)) as *mut c_void;
            enqueue(&mut lanes, 1, Request { destination, ..file.at(offset, 1000, ZLIB) });
        }
        lanes.submit(1);
        let adjacent = late::ADJACENT.get();
        let group = pieces(lanes.start().unwrap());
        assert_eq!(late::ADJACENT.get() - adjacent, 3, "the read past the gap is no neighbour");
        let offsets: Vec<u64> = group.iter().map(|j| j.request.offset).collect();
        assert_eq!(offsets, reads[..4]);
        let flags: Vec<(u64, bool)> = group.iter().map(|j| (j.staging, j.more)).collect();
        assert_eq!(flags, [(0, true), (0, true), (0, true), (8196, false)]);
        assert_eq!(lanes.staged, 8196, "the span, gaps included");
        assert_eq!(lanes.clock[class], 4000 * COST[class]);
        assert_eq!(lanes.lanes[&1].clock, 4000);
        assert_eq!((lanes.lanes[&1].reads.len(), lanes.lanes[&1].running.len()), (1, 4));
        assert_eq!(lanes.busy_primaries, 1);
        for (k, piece) in group.iter().enumerate() {
            let at = 0x10000 * (k + 1);
            assert!(in_flight(&lanes, at + 999, 1), "piece {k} is in flight");
            lanes.finish(piece, Ok(()));
            assert!(!in_flight(&lanes, at, 1000), "piece {k} has ended");
            let last = k == group.len() - 1;
            assert_eq!(lanes.busy_primaries, usize::from(!last));
            assert_eq!(lanes.staged, if last { 0 } else { 8196 });
        }
        assert!(lanes.lanes[&1].running.is_empty());
        let rest = pieces(lanes.start().unwrap());
        assert_eq!((rest.len(), rest[0].request.offset), (1, 12293));
    }

    /// A group ends at the span, at 16 pieces, at 2 MiB decoded, at the
    /// staging budget and at anything that is not a neighbour; with joining
    /// off a read starts alone, and its neighbour is still counted.
    #[test]
    fn a_run_stops_at_every_limit() {
        let file = TestFile::new("limits", &[0; 16]);
        let other = TestFile::new("limits-other", &[0; 16]);
        let started = |mut lanes: Lanes, requests: Vec<Request>| {
            lanes.lanes.insert(1, test_lane(0, 64));
            for request in requests {
                enqueue(&mut lanes, 1, request);
            }
            lanes.submit(1);
            pieces(lanes.start().unwrap()).len()
        };
        let run = |n: u32, size: u32| (0..n).map(|k| file.at(u64::from(k * size), size, ZLIB)).collect::<Vec<_>>();
        let joining = |join: u64| Lanes { join, ..test_lanes(STAGING) };
        assert_eq!(started(joining(64 << 10), run(3, 32 << 10)), 2, "the span");
        assert_eq!(started(test_lanes(STAGING), run(20, 1024)), MAX_PIECES);
        let decoding = run(3, 1024).into_iter().map(|r| Request { destination_size: 1 << 20, ..r }).collect();
        assert_eq!(started(test_lanes(STAGING), decoding), 2, "2 MiB decoded");
        assert_eq!(started(test_lanes(10 << 10), run(3, 4096)), 2, "the staging budget");
        let memory = [0u8; 4096];
        let first = file.at(4096, 4096, ZLIB);
        for (why, next) in [
            ("another file", other.at(8192, 4096, ZLIB)),
            ("a step back", file.at(0, 1024, ZLIB)),
            ("a repeat", first),
            ("a memory source", Request { source: memory.as_ptr().cast(), ..test_req(4096, ZLIB | MEMORY_SOURCE) }),
            ("a page destination", file.at(8192, 4096, PAGE_DESTINATION)),
        ] {
            assert_eq!(started(test_lanes(STAGING), vec![first, next]), 1, "{why}");
        }
        let adjacent = late::ADJACENT.get();
        assert_eq!(started(joining(0), run(2, 4096)), 1, "off");
        assert_eq!(late::ADJACENT.get() - adjacent, 1, "counted with joining off");
    }

    /// A read that starts because the winner's front does not fit takes no
    /// neighbours, so the bypass limit counts reads as before.
    #[test]
    fn a_start_that_overtakes_a_blocked_front_takes_one_read_only() {
        let file = TestFile::new("bypass", &[0; 16]);
        let mut lanes = test_lanes(64 << 10);
        for id in 1..=3 {
            lanes.lanes.insert(id, test_lane(0, 64));
        }
        enqueue(&mut lanes, 3, file.at(0, 40 << 10, ZLIB));
        lanes.submit(3);
        let holding = lanes.start().unwrap();
        enqueue(&mut lanes, 1, file.at(100 << 10, 32 << 10, ZLIB));
        lanes.submit(1);
        enqueue(&mut lanes, 2, file.at(200 << 10, 4096, ZLIB));
        enqueue(&mut lanes, 2, file.at(204 << 10, 4096, ZLIB));
        lanes.submit(2);
        let overtaking = lanes.start().unwrap();
        assert_eq!((overtaking.lane, overtaking.with.len()), (2, 0));
        assert_eq!(lanes.lanes[&2].reads.len(), 1);
        assert_eq!(lanes.lanes[&1].bypasses, 1);
        lanes.finish(&overtaking, Ok(()));
        lanes.finish(&holding, Ok(()));
        assert_eq!(lanes.staged, 0);
    }

    /// The status after a group is written once its last piece has ended,
    /// with the first failure among them.
    #[test]
    fn a_status_waits_for_every_piece() {
        let file = TestFile::new("status", &[0; 16]);
        let array = new_array(1);
        let mut lanes = test_lanes(STAGING);
        lanes.lanes.insert(1, test_lane(0, 64));
        for k in 0..3 {
            enqueue(&mut lanes, 1, file.at(k * 1024, 1024, ZLIB));
        }
        push_status(&mut lanes, 1, array, 0);
        lanes.submit(1);
        let group = pieces(lanes.start().unwrap());
        assert_eq!(group.len(), 3);
        lanes.finish(&group[0], Ok(()));
        lanes.finish(&group[1], Err(END_OF_FILE));
        assert_eq!(status_result(array, 0), E_PENDING);
        lanes.finish(&group[2], Ok(()));
        assert_eq!(status_result(array, 0), END_OF_FILE);
        drop(group);
        drop(lanes);
        release(array);
    }

    /// Closing a queue waits for every piece of a group that is running.
    #[test]
    fn closing_a_queue_waits_for_every_piece_of_a_running_group() {
        let file = TestFile::new("close", &[0; 16]);
        let mut lanes = test_lanes(STAGING);
        lanes.lanes.insert(1, test_lane(0, 64));
        for k in 0..3 {
            enqueue(&mut lanes, 1, file.at(k * 1024, 1024, ZLIB));
        }
        lanes.submit(1);
        let group = pieces(lanes.start().unwrap());
        let scheduler = Scheduler { lanes: Mutex::new(lanes), work: Condvar::new(), finished: Condvar::new() };
        std::thread::scope(|scope| {
            let closer = scope.spawn(|| scheduler.close_lane(1));
            while scheduler.lock().finished_waiters == 0 {
                std::thread::yield_now();
            }
            for piece in &group[..2] {
                scheduler.lock().finish(piece, Ok(()));
                scheduler.finished.notify_all();
            }
            assert_eq!(scheduler.lock().lanes.get(&1).map(|l| l.running.len()), Some(1));
            scheduler.lock().finish(&group[2], Ok(()));
            scheduler.finished.notify_all();
            closer.join().unwrap();
        });
        assert!(scheduler.lock().lanes.is_empty());
    }

    /// A zlib stream of `bytes`.
    fn deflated(bytes: &[u8]) -> Vec<u8> {
        let mut output = vec![0; zlib_rs::compress_bound(bytes.len())];
        let (stream, code) = zlib_rs::compress_slice(&mut output, bytes, Default::default());
        assert_eq!(code, zlib_rs::ReturnCode::Ok);
        stream.to_vec()
    }

    /// A file of neighbouring requests (plain and zlib, with gaps between
    /// them); each request with the bytes it must write.
    fn neighbours_file(name: &str, gaps: &[u64], edit: impl FnOnce(&mut File)) -> (TestFile, Vec<(Request, Vec<u8>)>) {
        let mut bytes = Vec::new();
        let mut parts = Vec::new();
        for (k, &gap) in gaps.iter().enumerate() {
            bytes.resize(bytes.len() + gap as usize, 0xee);
            let decoded: Vec<u8> = (0..4096 * (k + 1)).map(|i| (i * 7 + k * 13) as u8).collect();
            let (stored, options) = if k % 2 == 0 { (deflated(&decoded), ZLIB) } else { (decoded.clone(), 0) };
            parts.push((bytes.len() as u64, stored.len() as u32, options, decoded));
            bytes.extend_from_slice(&stored);
        }
        let file = TestFile::with(name, &bytes, edit);
        let requests = parts
            .into_iter()
            .map(|(offset, size, options, decoded)| {
                let request = Request { destination_size: decoded.len() as u32, ..file.at(offset, size, options) };
                (request, decoded)
            })
            .collect();
        (file, requests)
    }

    /// Runs `requests` and a status after them on one queue, each started
    /// group served as a worker serves it; what each wrote, the status, and
    /// the file reads this thread made.
    fn serve_all(join: u64, requests: &[(Request, Vec<u8>)]) -> (Vec<Vec<u8>>, HRESULT, usize) {
        let array = new_array(1);
        let mut outs: Vec<Vec<u8>> = requests.iter().map(|(_, d)| vec![0xa5; d.len()]).collect();
        let mut lanes = Lanes { join, ..test_lanes(STAGING) };
        lanes.lanes.insert(1, test_lane(0, 64));
        for ((request, _), out) in requests.iter().zip(&mut outs) {
            let request = Request { destination: out.as_mut_ptr().cast(), ..*request };
            let read = Command::Read(QueuedRequest::new(request), Some(Destination::Title));
            lanes.lanes.get_mut(&1).unwrap().unsubmitted.lock().unwrap().commands.push(read);
        }
        push_status(&mut lanes, 1, array, 0);
        lanes.submit(1);
        let scheduler = Scheduler { lanes: Mutex::new(lanes), work: Condvar::new(), finished: Condvar::new() };
        let reads = DISK_READS.get();
        loop {
            let job = scheduler.lock().start();
            let Some(job) = job else { break };
            drop(serve(&scheduler, job, &mut || {}));
        }
        let reads = DISK_READS.get() - reads;
        let lanes = scheduler.lock();
        assert!(lanes.lanes[&1].reads.is_empty() && lanes.lanes[&1].running.is_empty());
        assert_eq!((lanes.staged, lanes.busy_primaries), (0, 0));
        drop(lanes);
        let status = status_result(array, 0);
        release(array);
        (outs, status, reads)
    }

    /// Without the RAM cache, so every zlib request is decoded.
    fn uncached<T>(run: impl FnOnce() -> T) -> T {
        inflate_cache::tests::LIMIT.set(Some(0));
        let result = run();
        inflate_cache::tests::LIMIT.set(None);
        result
    }

    /// Plain and zlib neighbours with gaps of 0, 100 and 4096 bytes write
    /// what they write alone, from one read of the file instead of four.
    #[test]
    fn joined_pieces_match_single_reads() {
        let (_file, requests) = neighbours_file("match", &[0, 100, 0, 4096], |_| {});
        let wanted: Vec<Vec<u8>> = requests.iter().map(|(_, d)| d.clone()).collect();
        let (joined, status, reads) = uncached(|| serve_all(512 << 10, &requests));
        assert!(joined == wanted);
        assert_eq!((status, reads), (S_OK, 1));
        let (single, status, reads) = uncached(|| serve_all(0, &requests));
        assert!(single == wanted);
        assert_eq!((status, reads), (S_OK, 4));
    }

    /// A piece the RAM cache holds is served from there; the neighbours
    /// before and after it are read without it.
    #[test]
    fn a_held_piece_gets_no_bytes_and_splits_the_run() {
        // Four zlib requests, each right after the other.
        let mut bytes = Vec::new();
        let mut parts = Vec::new();
        for k in 0..4 {
            let decoded: Vec<u8> = (0..8192).map(|i| (i * 3 + k * 5) as u8).collect();
            let stored = deflated(&decoded);
            parts.push((bytes.len() as u64, stored.len() as u32, decoded));
            bytes.extend_from_slice(&stored);
        }
        let file = TestFile::new("held-zlib", &bytes);
        let requests: Vec<(Request, Vec<u8>)> = parts
            .into_iter()
            .map(|(offset, size, decoded)| {
                (Request { destination_size: decoded.len() as u32, ..file.at(offset, size, ZLIB) }, decoded)
            })
            .collect();
        inflate_cache::tests::LIMIT.set(Some(1 << 20));
        let mut out = vec![0; 8192];
        let second = Request { destination: out.as_mut_ptr().cast(), ..requests[1].0 };
        assert!(!inflate_cache::holds(&second));
        assert!(matches!(execute(&second, Some(&Destination::Title), None), Ok(Served::Decoded)));
        assert!(inflate_cache::holds(&second));
        let (outs, status, reads) = serve_all(512 << 10, &requests);
        inflate_cache::tests::LIMIT.set(None);
        assert!(outs.iter().zip(&requests).all(|(out, (_, decoded))| out == decoded));
        // The first alone, the second from RAM, the last two at once.
        assert_eq!((status, reads), (S_OK, 2));
    }

    /// A joined read that fails (here the file is shorter than its recorded
    /// length) is read again request by request: only the request past the
    /// real end fails, and its destination is left as it was.
    #[test]
    fn a_failed_joined_read_fails_only_the_bad_piece() {
        let longer = |state: &mut File| state.length = state.length.map(|len| len + 500);
        let (_file, mut requests) = neighbours_file("short", &[0, 0, 0], longer);
        let last = requests.len() - 1;
        // The last request (zlib) runs 500 bytes past the real end.
        requests[last].0.source_size += 500;
        let (outs, status, reads) = uncached(|| serve_all(512 << 10, &requests));
        assert_eq!(reads, 1 + 3, "the failed joined read, then each alone");
        assert_eq!(status, END_OF_FILE);
        assert!(outs[0] == requests[0].1 && outs[1] == requests[1].1);
        assert!(outs[last].iter().all(|&b| b == 0xa5));
    }

    /// A piece whose joined bytes do not decode is read again from the file's
    /// original handle, as a request read alone is.
    #[test]
    fn a_damaged_piece_in_a_run_is_retried_from_the_original_handle() {
        let (file, requests) = neighbours_file("damaged", &[0, 0, 0], |_| {});
        // The pooled handle the joined read takes reads a copy whose last
        // zlib stream is damaged.
        let (last, _) = &requests[2];
        let mut damaged = std::fs::read(&file.path).unwrap();
        damaged[(last.offset + u64::from(last.source_size) - 1) as usize] ^= 1;
        let copy = file.path.with_extension("damaged");
        std::fs::write(&copy, &damaged).unwrap();
        file.state().readers.lock().unwrap().push(std::fs::File::open(&copy).unwrap());
        let (outs, status, reads) = uncached(|| serve_all(512 << 10, &requests));
        assert_eq!((status, reads), (S_OK, 1));
        assert!(outs.iter().zip(&requests).all(|(out, (_, decoded))| out == decoded));
        drop(file);
        std::fs::remove_file(copy).unwrap();
    }

    /// Three workers serve two queues of zlib neighbours as `work` does:
    /// every byte is right, both statuses succeed, and nothing stays staged
    /// or busy.
    #[test]
    fn workers_end_to_end() {
        let mut bytes = Vec::new();
        let mut parts = Vec::new();
        for k in 0..80usize {
            let decoded: Vec<u8> = (0..4096 + k * 64).map(|i| (i * 11 + k) as u8).collect();
            let stored = deflated(&decoded);
            parts.push((bytes.len() as u64, stored.len() as u32, decoded));
            bytes.extend_from_slice(&stored);
        }
        let file = TestFile::new("workers", &bytes);
        let array = new_array(2);
        let mut outs: Vec<Vec<u8>> = parts.iter().map(|(.., d)| vec![0xa5; d.len()]).collect();
        let mut lanes = test_lanes(STAGING);
        for id in [1, 2] {
            lanes.lanes.insert(id, test_lane(0, 64));
        }
        for (k, ((offset, size, decoded), out)) in parts.iter().zip(&mut outs).enumerate() {
            let request = Request {
                destination: out.as_mut_ptr().cast(),
                destination_size: decoded.len() as u32,
                ..file.at(*offset, *size, ZLIB)
            };
            let id = if k < 40 { 1 } else { 2 };
            let read = Command::Read(QueuedRequest::new(request), Some(Destination::Title));
            lanes.lanes.get_mut(&id).unwrap().unsubmitted.lock().unwrap().commands.push(read);
        }
        for id in [1, 2] {
            push_status(&mut lanes, id, array, id as u32 - 1);
            lanes.submit(id);
        }
        let scheduler = Scheduler { lanes: Mutex::new(lanes), work: Condvar::new(), finished: Condvar::new() };
        std::thread::scope(|scope| {
            for _ in 0..3 {
                scope.spawn(|| {
                    let mut lanes = scheduler.lock();
                    loop {
                        if let Some(job) = lanes.start_for(false, false, &scheduler.work) {
                            drop(lanes);
                            lanes = serve(&scheduler, job, &mut || {});
                        } else if lanes.lanes.values().all(|l| l.reads.is_empty()) {
                            break;
                        } else {
                            let wait = std::time::Duration::from_millis(1);
                            lanes = scheduler.work.wait_timeout(lanes, wait).unwrap().0;
                        }
                    }
                });
            }
        });
        let lanes = scheduler.lock();
        assert!(lanes.lanes.values().all(|l| l.reads.is_empty() && l.running.is_empty()));
        assert_eq!((lanes.staged, lanes.busy_primaries), (0, 0));
        drop(lanes);
        assert!(outs.iter().zip(&parts).all(|(out, (.., decoded))| out == decoded));
        assert_eq!((status_result(array, 0), status_result(array, 1)), (S_OK, S_OK));
        release(array);
    }

    #[test]
    fn closed_queue_submit_still_wakes_for_another_lanes_backlog() {
        let mut lanes = test_lanes(STAGING);
        lanes.lanes.insert(1, Lane::new(0, 8));
        let s = test_scheduler(lanes);
        assert!(!s.submit_explicit(2));
        s.lock().lanes[&1]
            .unsubmitted
            .lock()
            .unwrap()
            .push(Command::Read(QueuedRequest::new(test_req(64, 0)), None));
        assert!(s.submit_explicit(1));
        assert!(s.submit_explicit(2));
        let job = s.lock().start().unwrap();
        assert!(!s.submit_explicit(2));
        s.lock().finish(&job, Ok(()));
    }

    fn test_scheduler(lanes: Lanes) -> Scheduler {
        Scheduler { lanes: Mutex::new(lanes), work: Condvar::new(), finished: Condvar::new() }
    }

    #[test]
    fn an_empty_explicit_submit_skips_the_wake_but_still_submits() {
        let mut lanes = test_lanes(STAGING);
        lanes.lanes.insert(1, Lane::new(0, 8));
        let s = test_scheduler(lanes);
        // Nothing enqueued, nothing waiting anywhere: no wake.
        assert!(!s.submit_explicit(1));
        // The lane's batch was still taken through `Lanes::submit`: its room
        // is republished as the batch limit.
        {
            let lanes = s.lock();
            let lane = &lanes.lanes[&1];
            assert_eq!(lane.unsubmitted.lock().unwrap().limit, lane.room());
        }
        // A batch with a read wakes, and the read is there for a worker.
        s.lock().lanes[&1]
            .unsubmitted
            .lock()
            .unwrap()
            .push(Command::Read(QueuedRequest::new(test_req(64, 0)), None));
        assert!(s.submit_explicit(1));
        assert!(s.lock().reads_waiting());
        // While that read waits, even an empty Submit keeps the broadcast.
        assert!(s.submit_explicit(1));
        let job = s.lock().start().expect("the submitted read runs");
        assert!(!s.lock().reads_waiting());
        // Running is not waiting: an empty Submit now wakes nobody.
        assert!(!s.submit_explicit(1));
        s.lock().finish(&job, Ok(()));
        assert!(!s.submit_explicit(1));
        // A Submit for a queue already closed adds nothing and wakes nobody.
        s.close_lane(1);
        assert!(!s.submit_explicit(1));
    }

    #[test]
    fn a_status_only_submit_completes_without_a_wake_and_a_backlog_keeps_it() {
        let mut lanes = test_lanes(STAGING);
        lanes.lanes.insert(1, Lane::new(0, 8));
        lanes.lanes.insert(2, Lane::new(1, 8));
        let s = test_scheduler(lanes);
        let array = new_array(1);
        let status = || Status { array, index: 0, submitted: Stamp::now() };
        let observer = status();
        // Status alone with nothing before it: written by the flush in Submit.
        add_ref_instance(array);
        s.lock().lanes[&1].unsubmitted.lock().unwrap().push(Command::Status(status()));
        assert!(!s.submit_explicit(1));
        assert_eq!(observer.entry().load(Ordering::Acquire), S_OK);

        // A status behind a running read: no wake, and the read's finish
        // writes it.
        observer.entry().store(E_PENDING, Ordering::Release);
        s.lock().lanes[&1]
            .unsubmitted
            .lock()
            .unwrap()
            .push(Command::Read(QueuedRequest::new(test_req(64, 0)), None));
        assert!(s.submit_explicit(1));
        let job = s.lock().start().unwrap();
        add_ref_instance(array);
        s.lock().lanes[&1].unsubmitted.lock().unwrap().push(Command::Status(status()));
        assert!(!s.submit_explicit(1));
        assert_eq!(observer.entry().load(Ordering::Acquire), E_PENDING);
        s.lock().finish(&job, Ok(()));
        assert_eq!(observer.entry().load(Ordering::Acquire), S_OK);

        // A status-only Submit while another lane has a backlog: the
        // broadcast stays.
        observer.entry().store(E_PENDING, Ordering::Release);
        s.lock().lanes[&2]
            .unsubmitted
            .lock()
            .unwrap()
            .push(Command::Read(QueuedRequest::new(test_req(64, 0)), None));
        assert!(s.submit_explicit(2));
        add_ref_instance(array);
        s.lock().lanes[&1].unsubmitted.lock().unwrap().push(Command::Status(status()));
        assert!(s.submit_explicit(1));
        assert_eq!(observer.entry().load(Ordering::Acquire), S_OK);
        let job = s.lock().start().unwrap();
        assert_eq!(job.lane, 2);
        s.lock().finish(&job, Ok(()));
        s.close_lane(1);
        s.close_lane(2);
    }

    #[test]
    fn a_read_blocked_on_staging_keeps_the_explicit_submit_wake() {
        // Staging for one large read: the second waits, and a worker that
        // found no room recorded the starvation.
        let mut lanes = test_lanes(4 << 20);
        lanes.lanes.insert(1, Lane::new(0, 8));
        push_read(&mut lanes, 1, 4 << 20);
        push_read(&mut lanes, 1, 4 << 20);
        let s = test_scheduler(lanes);
        let first = s.lock().start().expect("the first read fits");
        assert!(s.lock().start().is_none());
        assert!(s.lock().reads_waiting());
        // An empty Submit while a read waits for staging still wakes.
        assert!(s.submit_explicit(1));
        s.lock().finish(&first, Ok(()));
        let second = s.lock().start().expect("progress once staging returns");
        s.lock().finish(&second, Ok(()));
        assert!(!s.lock().reads_waiting());
        assert!(!s.submit_explicit(1));
        s.close_lane(1);
    }

    #[test]
    fn a_sleeping_worker_wakes_for_an_explicit_submit_with_a_read() {
        use std::time::{Duration, Instant};
        const LIMIT: Duration = Duration::from_secs(5);
        let mut lanes = test_lanes(STAGING);
        lanes.lanes.insert(1, Lane::new(0, 8));
        let s = test_scheduler(lanes);
        std::thread::scope(|scope| {
            let (ready, waiting) = std::sync::mpsc::channel();
            let s = &s;
            let worker = scope.spawn(move || {
                let mut lanes = s.lock();
                assert!(lanes.start_for(false, false, &s.work).is_none());
                ready.send(()).unwrap();
                let deadline = Instant::now() + LIMIT;
                loop {
                    let left = deadline.saturating_duration_since(Instant::now());
                    let (guard, timeout) = s.work.wait_timeout(lanes, left).unwrap();
                    lanes = guard;
                    assert!(!timeout.timed_out() && Instant::now() < deadline, "worker stayed asleep");
                    if let Some(job) = lanes.start_for(false, false, &s.work) {
                        lanes.finish(&job, Ok(()));
                        return job.seq;
                    }
                }
            });
            waiting.recv_timeout(LIMIT).unwrap();
            // The worker holds the lock until it waits: an empty Submit now
            // must not be what it depends on.
            assert!(!s.submit_explicit(1));
            s.lock().lanes[&1]
                .unsubmitted
                .lock()
                .unwrap()
                .push(Command::Read(QueuedRequest::new(test_req(64, 0)), None));
            assert!(s.submit_explicit(1));
            assert_eq!(worker.join().unwrap(), 0);
        });
        s.close_lane(1);
    }
}
