//! Streamed mip levels held on the card only, under handles.
//!
//! The title's mip streaming kept the address of a range of its memory in a
//! texture's memory field (+0x18) and in a job entry, read the levels' bytes
//! into that range and made its views at the address. Its functions that did
//! so are replaced whole (`apps/bogdy` `mips.rs`) and ask this module for a
//! handle where they asked the pager for a range: the levels' bytes pass
//! through a buffer of this module's for the time of their read, are detiled
//! into upload memory and copied into a host texture, and the title's views
//! of the texture are host views of the handle's texture.
//!
//! A mip handle is one range of the title's: a level set the title loads whole
//! into a range of its own ([`Kind::Whole`]: one handle per load), or a
//! texture's in-place memory from its first in-place residency to its
//! release ([`Kind::InPlace`]: the handle stays while the level set changes
//! under it, [`set_levels`]). A piece of a range is named by its offset from
//! the value the title's memory field held for the range; nothing is added
//! to a handle.
//!
//! Every function here may be called on any thread and takes no lock of the
//! title's; none calls into the title. The title's mip functions call them
//! on the stream tick's thread under `g_tex_mip_lock`, the view writers on
//! whatever thread makes or views a texture.
//!
//! **Handles.** Bit 62 ([`HANDLE`]), a generation of 16 bits and an index of
//! 24 bits (bits 24-39 and 0-23); the bits between are 0, as a view's
//! record carries the 40 below them where a placed view has its address
//! (`crate::descriptor` `MIP`). An index goes back to the end of a queue at
//! its handle's release and its generation moves on (never to 0), so a
//! handle used after its release names no record (counted), and generation
//! 0 names none ever: a value of another shape is recorded so.
//!
//! **Changes.** A handle's level set changes only through a change: the
//! hand-out's (the levels from `first`), or one [`set_levels`] opens. Each
//! has a host texture of its own (`crate::texevents::Hosted`, made by the
//! first that needs it) of the levels from its first on, and the new levels
//! (those the handle did not hold before it: all of a hand-out's). A read
//! of the change ([`read_into`]) gets a buffer of the read's size; when all
//! its bytes have landed, the levels of the change whose bytes lie whole in
//! it (by the class layout's offsets, slice after slice) are detiled into
//! upload memory and their uploads into the change's texture queued, on the
//! thread that landed the last bytes. A change is complete when it was
//! [`issued`] and all its buffers are detiled, and the changes of a handle
//! complete in the order they were opened (the first waits for none; a
//! later one for the one before): at completion the levels it keeps are
//! copied on the card from the texture the handle shows (the one before
//! it), its texture becomes the handle's (the registry's entry at the
//! handle, `crate::texevents::handle_shows`), and the slots showing the
//! handle are made again at the next drain, after its copies.
//! An incomplete change never displaces a complete texture. A volume
//! additionally needs complete coverage even for the first publication.
//! A whole read can bridge missing retained levels without changing the reads
//! the title issues or the order in which changes complete.
//!
//! A texture per change, where the console mapped pages into one range: a
//! host texture whose levels come and go in place would be a reserved
//! (tiled) one, which Direct3D 12 guarantees at this layer's floor only for
//! a single 2D texture (an array or cube with a full chain needs tier 4, a
//! volume tier 3; vkd3d-proton refuses the same). One path serves every
//! kind. The bytes are detiled on the CPU: detiling on the card would save
//! the CPU's second pass over them, not the buffer.
//!
//! **Completion.** A buffer's bytes land in pieces (a read is cut into
//! requests that finish on several workers in any order): each request
//! that names memory in a buffer says so when it ends ([`landed`], with the
//! bytes of its destination), and the buffer is complete when every byte of
//! it has landed. A byte two requests bring (requests that overlap, or one
//! said twice) counts once, and is said: the sizes said adding up to the
//! buffer's is no completion, as bytes no request has written yet would be
//! detiled. The storage queue writes a request's status entry after that
//! call, so a change is complete, and its copies queued, before the title's
//! poll can see its reads done.
//!
//! **Order.** The uploads, card copies and exchanges are one list in the
//! order they were queued (`Host::texture_send`, ahead of the submission's
//! lists): a change's uploads come before its completion, which comes after
//! the completion of the change before it, so a card copy follows its
//! source's uploads. Until the drain that sends a new texture's copies, a
//! making of a slot showing the handle finds the texture before it
//! (`crate::texevents::handle_shows`), whose copies are ahead of every list
//! sent since; a slot made again is held on its old texture until the
//! new one's copies run before every list that can read it
//! (`crate::texevents::hold`).
//!
//! **Locks.** One lock over the handles and their buffers, taken before the
//! registry's and the upload queue's, never under either. The detiling runs
//! with no lock; what it made is queued under the handles' lock, with the
//! completion that may follow.
//!
//! **Release.** The record goes, and the entry with it
//! (`crate::texevents::handle_released`): the slots showing its texture keep
//! it until their lists have finished (`crate::texevents::linger`), and the
//! texture is retired when no list, slot or queued copy holds it
//! (`crate::host::retire`). Buffers of a released handle are kept until
//! their bytes have landed, and dropped then.
//!
//! A buffer's memory is not dropped with the buffer: what holds it is the
//! buffer (until every byte has landed) and each storage request that names
//! memory in it, from the request's enqueue, where its destination is asked
//! ([`destination`], a [`Hold`]), to its end ([`landed`], or the request
//! dropped unrun). It is freed with the last of them, so a request still to
//! start or still writing never writes memory that is gone, whatever the
//! bytes said landed; and while a request holds it no other buffer is made
//! at its address, so a request's end names its own buffer.
//!
//! **Kept textures.** A mip handle's texture is named by its content
//! ([`Name`]): the hash of its mip file's path (the file record's +36), the
//! texinfo's index in that file, and the first title level it holds; what
//! names the bytes of a level set for the whole run.
//! Not the file's index or the texinfo's address (reused
//! after an unregister), not the texture's key alone (two files may hold
//! it). The name has no kind: a level's texels on the card are the same
//! whichever read brought them, whole or in place, shifted or not (the
//! host texture of a description and first level is one shape,
//! `crate::texevents::handle_shape`; the kind and `shifted` change only
//! where the read's bytes lie, which the detiling undoes). That is a
//! premise, checked by `BOGDY_KEPT_CHECK` ([`kept_check`]).
//!
//! The store ([`Store`], under the handles' lock) indexes every complete
//! such texture on the card by its name, with its users: the handles that
//! show it and the open changes that took it. A texture enters it when a
//! change that made it completes with every piece of its levels in it (its
//! own reads and the card copies of the levels it keeps, from a texture
//! that was whole too); one of a name whose texture a handle shows already
//! is shown, not indexed, and retired as before. A texture whose users are
//! gone is kept (the kept side): where it was retired before, at its
//! handle's release and when a completed change puts another texture in
//! its place. One the host never made is not kept; one the title's CPU
//! reads (`cpu_read`) is never named. Loaded handles have no name.
//!
//! Where a change is opened ([`hand_out`], [`set_levels`]) the store is
//! asked for the name at the change's first level. Found (shown, or kept:
//! the kept one goes back to the shown side), the change takes that
//! texture as a user: no buffer, no read, no detiling, no upload, no card
//! copy, and it is complete when it is [`issued`] (in its turn among the
//! handle's changes, as a drop in place is). The front end asks
//! ([`wants_reads`]) and makes no storage read for such a change; the
//! job's stamp, lists and the pool's count stay the title's. Not found, the
//! change is as before.
//!
//! The order that makes a found texture safe to show: a texture is in the
//! store only once the change that made it completed, and that change
//! queued every op that writes the texture (its uploads, the card copies
//! into it) before its own exchange, under the queue's lock; nothing writes
//! a texture after that. The found change's exchange is queued after them,
//! so the drain sends the texture's copies (if they are still queued: a
//! texture shown, or kept, before its first drain) ahead of the exchange
//! and of the slots it makes again; the texture's `sent` is its first
//! drain's, kept (`crate::texevents::Hosted::set_sent`), so a slot made
//! to show a texture drained long ago is not held, and one drained in the
//! same submission is held until that submission's lists are behind it, as
//! any new texture. A texture shown by two handles is two registry entries
//! of one `Hosted` (`crate::texevents::handle_shows`): the `Arc` is the
//! card resource and its drain state, shared; what is per entry (its
//! slots, their holds and lingers) is the registry's, by handle.
//!
//! **The limit.** The kept textures are a cache of the card's budget
//! (`crate::cardmem`): they may hold what the target leaves. While the
//! card's use is far under the target nothing is dropped, and the host
//! textures' heaps grow as they fill (`crate::texheap`). Near it they stop
//! growing, and the kept side is dropped least recently kept first until
//! the heaps' free space is the budget's reserve and what the use is past
//! the target less the reserve: `free >= use + reserve - target`, so that
//! what is in use and not free space fits under the target with the
//! reserve, which the next textures take. With the use past the target
//! from other pools that asks for more free space than the reserve, down
//! to nothing kept: a heap all of whose textures went is given back to the
//! system by the allocator. The measure is the heaps' free space and not
//! the system's figure alone, because a dropped texture's piece goes back
//! to its heap and the heap stays while a texture is in it: the memory in
//! use does not fall at once, and dropping while it is above a limit
//! emptied the store (in a driven run with a limit of 15 GB, 3.4 GB of kept
//! textures went in six seconds with the use unchanged, and nothing was
//! kept after). Looked
//! at once a frame, where a texture is kept or a submission is sent
//! ([`submission`]); the bytes dropped count as free until their textures
//! can have gone. Nothing a user holds is dropped. The title's pool count never holds a kept texture: the release
//! counts as before.
//!
//! **Loaded handles.** A third kind beside the two above: a loaded
//! texture's (one whose place constructor is `tex_init_loaded_q`, replaced
//! whole in the front end), from its place to its release. Its bytes come
//! with its resource's physical chunk, read into the arena before the place,
//! so the handle is handed out with them ([`hand_out_loaded`]): they are
//! detiled from a snapshot on a worker or inline on the placing thread,
//! the upload queued with the handle's exchange, and the handle
//! is complete at once and never changes its level set (the mip handles'
//! calls refuse it, counted). Its views are the handle's as for the other
//! kinds. Its texture rests in the shader-read and copy-source states
//! (`crate::texevents::Hosted::for_loaded`): a view and a copy out of it
//! both read it there with no move.
//!
//! The handle lives while the texture's memory field or a resource object
//! of the layer's names it: the field by the front end's word
//! ([`field_names`]: once `tex_create_d3d_resource` returned, and at the
//! replaced `tex_release`), an object from its making at the handle
//! ([`object_asked`], `crate::resource` `at_handle`: its texture is the
//! handle's, which a list moves for a use its resting state does not hold
//! and back before it closes, `HostList::own_use`) to its last Release
//! ([`object_gone`]). One that nothing names when the field is first said
//! is released there, counted.
//!
//! A CPU reader's image of a level ([`level_image`]) is made when it
//! asks, since which textures are read is known only then: from the
//! upload memory while the upload has not gone to the queue, else by a copy
//! on the card into a read-back buffer that the asking thread waits for.
//! During compaction the old texture stays readable until the queue has
//! received the copy to its replacement. A texture with an object is
//! refused there (said): its state between lists
//! is the title's lists' to change. The linear CPU row reader instead
//! needs the original placed bytes, including padding. [`memory_start`]
//! uses a bounded prefix saved at placement until a resource object can
//! change it, then falls back to rebuilding from the level images.
//!
//! The arena pages that hold nothing but loaded textures' bytes are given
//! up at the end of the place ([`placed_pages`], `crate::streamed::placed`):
//! the ranges handed out on the placing thread are noted until then.
//!
//! **Premises.** What the design takes from the title and could be wrong is
//! counted and said once per kind in every build, with the counts in the
//! periodic line ([`line`]): a handle not known, or used after its release;
//! a view or object of another description than the handle's; bytes
//! landing past a buffer, at a handle, or twice in a buffer (requests that
//! overlap); a buffer never completed (a view naming levels whose
//! reads have not landed, a release with reads still to land, a read that
//! failed); a level's place in the layout disagreeing with a read's or a
//! loaded texture's bytes or size; a read with no change open; a handle of
//! one kind used as the other; an object at a loaded handle in a layout
//! that writes, or mapped; a texture view or object in a resource's chunk
//! of the streaming arena;
//! a CPU reader's texture with an object; a level not read back; pages the
//! system would not take back; of the kept textures: a mip texture with no
//! name; a name found with another description than the change's (the name
//! does not name one texture); a read made for a change answered from the
//! store; levels detiled again that differ from what filled the found
//! texture (`BOGDY_KEPT_CHECK`); no budget reported for the card.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, OnceLock, RwLock, mpsc};

use windows::Win32::Graphics::Direct3D12::*;

use crate::descriptor::View;
use crate::texevents::{Hosted, Shape};

/// The bit every handle has set and no address has.
pub const HANDLE: u64 = 1 << 62;

/// Whether `value`, read where the title keeps a texture's memory, is a
/// handle (of this module's making or not: [`view`] and the others count one
/// they do not know).
pub const fn is_handle(value: u64) -> bool {
    value & HANDLE != 0
}

/// Bits of a handle's index, and of its generation above it.
const INDEX_BITS: u32 = 24;
const GENERATION_BITS: u32 = 16;
/// The bits of a handle a view's record carries (`crate::descriptor`).
pub(crate) const RECORD_BITS: u32 = INDEX_BITS + GENERATION_BITS;
const RECORD_MASK: u64 = (1 << RECORD_BITS) - 1;

fn handle_of(index: u32, generation: u16) -> u64 {
    HANDLE | u64::from(generation) << INDEX_BITS | u64::from(index)
}

/// The index and generation of `value`, if it has a handle's shape.
fn parts(value: u64) -> Option<(u32, u16)> {
    if !is_handle(value) || value & !(HANDLE | RECORD_MASK) != 0 {
        return None;
    }
    Some(((value & ((1 << INDEX_BITS) - 1)) as u32, (value >> INDEX_BITS) as u16))
}

/// The bits a view's record carries for `value` (a handle where a view's
/// address was): a value of another shape is recorded with generation 0,
/// which no handle has.
pub(crate) fn to_record(value: u64) -> u64 {
    match parts(value) {
        Some(_) => value & RECORD_MASK,
        None => value & ((1 << INDEX_BITS) - 1),
    }
}

/// The handle a view's record names by [`to_record`]'s bits.
pub(crate) fn from_record(bits: u64) -> u64 {
    HANDLE | bits & RECORD_MASK
}

/// What a handle stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A level set read whole into a range of its own (the title's fresh
    /// range): the levels from `first` on, laid out from offset 0.
    Whole,
    /// A texture's in-place memory: every level at its place in the full
    /// layout, per slice, of which the levels from `first` on are resident.
    InPlace,
}

/// A range the title asks for.
#[derive(Clone, Copy, Debug)]
pub struct Range {
    pub kind: Kind,
    /// The title's texinfo (its address: a name for the diagnostics).
    pub texinfo: usize,
    /// The class's key (the class table entry's first qword).
    pub class: u64,
    /// The console description of the class's full texture, as the title's
    /// `tex_desc_to_d3d_desc_thunk(class + 8, bind 8, allow_swizzle 1)`
    /// writes it and as the title's views of the texture carry it.
    pub desc: [u32; 14],
    /// The first title level (of `desc`'s levels) the range will hold when
    /// its reads have landed.
    pub first: u32,
    /// The bytes the title asked its allocator for.
    pub size: u64,
    /// The title's CPU reads this texture's finest level
    /// ([`cpu_image`]): a plain image of level 0 is kept when it is detiled.
    pub cpu_read: bool,
    /// A whole range whose bytes are the image of the description shifted
    /// to start at `first` (width and height halved `first` times, `first`
    /// levels fewer), not a prefix of the full description's image: the
    /// title's cube view of a whole range (`desc_rewrite_texture_srv_mip_range`
    /// 0x144ECC6C6), whose faces lie one such image apart.
    pub shifted: bool,
    /// What names its content but the first level ([`Name`]); none where
    /// the front end found no file record for the texinfo.
    pub content: Option<Content>,
}

/// A mip texture's content but its first level: the hash of its mip file's
/// path (the file record's +36) and the texinfo's index in that file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Content {
    pub path: u32,
    pub index: u32,
}

/// What names a mip handle's texture: its content and the first title level
/// it holds (module comment, "Kept textures").
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Name {
    path: u32,
    index: u32,
    first: u32,
}

/// With [`kept_check`]: a hash of the detiled bytes of each (level, slice)
/// piece of a texture, with the kind and `shifted` of the handle whose read
/// brought it.
type Hashes = BTreeMap<(u32, u32), (u64, Kind, bool)>;

/// A change of a handle's level set ([`hand_out`], [`set_levels`]).
struct Change {
    /// Its number in the handle's changes.
    id: u64,
    /// The first title level the handle holds once it is complete.
    first: u32,
    /// The title levels it brings, `[from, to)`: those the handle did not
    /// hold before it (none for a drop), or the full requested suffix for
    /// a volume recovering from a missing or uncertain source.
    new: (u32, u32),
    /// The texture of its levels; none where the layout library does not
    /// know the description, or the host makes no such texture.
    shape: Option<Arc<Shape>>,
    hosted: Option<Arc<Hosted>>,
    /// Buffers not yet landed and detiled. After the last one, a pending
    /// allocation can retain one outstanding unit until publication.
    open: u32,
    issued: bool,
    /// The new levels' pieces detiled from its buffers, (level, slice).
    done: PieceMasks,
    /// The name of its texture, if the handle's content has one.
    name: Option<Name>,
    /// Its texture was found in the store ([`Store::find`]): the change is
    /// one of its users and reads nothing (but with [`kept_check`]); with
    /// the texture's hashes.
    found: bool,
    found_hashes: Option<Arc<Hashes>>,
    /// With [`kept_check`]: the hashes of the pieces its reads brought.
    hashes: Hashes,
}

/// A handle's record.
struct Record {
    range: Range,
    /// `range.desc` as the views' descriptions are compared
    /// (`crate::resource::placed_desc_key`).
    key: [u32; 14],
    /// The texture the handle shows (the registry's entry at the handle):
    /// its first title level, shape and texture. None before the first
    /// change is complete.
    shown: Option<(u32, Arc<Shape>, Arc<Hosted>)>,
    /// The name under which the store has the texture shown, if it is the
    /// store's (the handle is one of its users); whether it holds every
    /// piece of its levels; with [`kept_check`], its pieces' hashes.
    shown_name: Option<Name>,
    shown_whole: bool,
    shown_hashes: Option<Arc<Hashes>>,
    /// The first level of the last change opened.
    target: u32,
    /// Changes not complete, oldest first.
    changes: VecDeque<Change>,
    next_change: u64,
    /// With `range.cpu_read`: level 0's slices detiled so far, and the
    /// image once they all are.
    cpu_slices: BTreeMap<u32, Vec<u8>>,
    cpu_image: Option<CpuImage>,
    /// A loaded handle's own ([`hand_out_loaded`]); none for a mip handle.
    /// A loaded handle's `range` is its texture as one load: the texture
    /// object for the texinfo, no class, kind [`Kind::Whole`] from level 0,
    /// its bytes' size; it has no changes, and shows its one texture from
    /// its hand-out on.
    loaded: Option<Box<Loading>>,
}

/// A transient buffer: the destination of one read of a handle.
struct Buffer {
    handle: u64,
    /// The change it was asked for; none: its bytes are dropped (a handle
    /// not known, or with no change open).
    change: Option<u64>,
    /// Its place in the range's image (from the value of the memory field).
    offset: u64,
    /// Its bytes: the map's reference, given up when every byte has landed
    /// (module comment, "Release").
    memory: Arc<Memory>,
    /// The pieces said landed ([`landed`]): disjoint ranges from its start,
    /// start to end, those that meet or touch joined; the bytes they cover;
    /// whether a request into it failed.
    landed: BTreeMap<usize, usize>,
    covered: usize,
    failed: bool,
    /// With [`kept_check`], a read of a change answered from the store:
    /// what its bytes are compared with.
    check: Option<Box<Check>>,
}

/// A transient buffer's bytes, freed with the last reference to them: the
/// map's, and one per storage request that names memory in them, from the
/// request's enqueue to its end ([`Hold`]).
///
/// With the pool ([`read_pool`], `BOGDY_MIPS_READ_POOL`, default on) the bytes
/// are a block of a power-of-two size class, taken from the blocks earlier
/// buffers gave back where there is one, and given back to them at the end
/// (up to [`POOL_BYTES`]); reused blocks need no clearing: the storage queue writes
/// every byte of a request's destination, those its decode does not reach
/// as zeros (`bogdy_hle` dstorage `into_destination`), and a buffer is read
/// only once every byte of it has landed from requests that did not fail.
/// The read's thread then neither zeroes nor faults pages in (14 ms in one
/// frame of a trace, under the handles' lock). Off: zeroed bytes of their
/// own, freed at the end, as before.
struct Memory {
    at: *mut u8,
    len: usize,
    /// The block's size: a class's ([`class_of`]) for a pooled one, else
    /// `len`.
    cap: usize,
    pooled: bool,
}

// SAFETY: plain heap memory, written by the storage workers through their
// requests' destinations (each request its own bytes) and read by the
// detiling once every byte has landed.
unsafe impl Send for Memory {}
unsafe impl Sync for Memory {}

/// The alignment of a buffer's bytes.
const MEMORY_ALIGN: usize = 64;
/// The smallest size class of the pool: 4 KiB.
const POOL_MIN_SHIFT: u32 = 12;
/// The classes, 4 KiB to 2 GiB; a larger buffer is not pooled.
const POOL_CLASSES: usize = 20;
/// The most bytes the pool keeps for later buffers.
const POOL_BYTES: usize = 128 << 20;

/// The class of a buffer of `len` bytes and its block's size; None past
/// the largest.
fn class_of(len: usize) -> Option<(usize, usize)> {
    let cap = len.max(1).checked_next_power_of_two()?.max(1 << POOL_MIN_SHIFT);
    let class = (cap.trailing_zeros() - POOL_MIN_SHIFT) as usize;
    (class < POOL_CLASSES).then_some((class, cap))
}

/// Blocks given back, by class (their addresses), and their bytes.
struct Pool {
    free: [Vec<usize>; POOL_CLASSES],
    bytes: usize,
}

impl Pool {
    const fn new() -> Pool {
        Pool { free: [const { Vec::new() }; POOL_CLASSES], bytes: 0 }
    }

    /// A block of `class` given back before.
    fn take(&mut self, class: usize, cap: usize) -> Option<usize> {
        let at = self.free.get_mut(class)?.pop()?;
        self.bytes -= cap;
        Some(at)
    }

    /// Keeps the block at `at` of `class` for a later buffer; false (the
    /// caller frees it) when the pool holds [`POOL_BYTES`] already.
    fn give(&mut self, class: usize, cap: usize, at: usize) -> bool {
        if self.bytes + cap > POOL_BYTES {
            return false;
        }
        let Some(free) = self.free.get_mut(class) else { return false };
        free.push(at);
        self.bytes += cap;
        true
    }
}

static POOL: Mutex<Pool> = Mutex::new(Pool::new());
/// Buffers given a block from the pool, and given one of their own
/// (diagnostics).
static POOL_HITS: AtomicU64 = AtomicU64::new(0);
static POOL_MISSES: AtomicU64 = AtomicU64::new(0);

/// Whether read buffers come from the pool ([`Memory`]).
fn read_pool() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    crate::perf_flags::env_bool(&ON, "BOGDY_MIPS_READ_POOL", "pooled mip read buffers")
}

impl Memory {
    /// `len` bytes (not 0) for a read: a pooled block ([`read_pool`]) or
    /// zeroed bytes of their own. Call with no lock of this module's held.
    fn for_read(len: usize) -> Arc<Memory> {
        if read_pool()
            && let Some((class, cap)) = class_of(len)
        {
            let reused = POOL.lock().unwrap_or_else(|e| e.into_inner()).take(class, cap);
            let at = match reused {
                Some(at) => {
                    POOL_HITS.fetch_add(1, Relaxed);
                    at as *mut u8
                }
                None => {
                    POOL_MISSES.fetch_add(1, Relaxed);
                    let layout = std::alloc::Layout::from_size_align(cap, MEMORY_ALIGN).expect("a class's layout");
                    // SAFETY: a layout of non-zero size.
                    let at = unsafe { std::alloc::alloc_zeroed(layout) };
                    if at.is_null() {
                        std::alloc::handle_alloc_error(layout);
                    }
                    at
                }
            };
            let n = POOL_HITS.load(Relaxed) + POOL_MISSES.load(Relaxed);
            if n.is_power_of_two() && n >= 1024 {
                tracing::debug!(
                    hits = POOL_HITS.load(Relaxed),
                    misses = POOL_MISSES.load(Relaxed),
                    "mips: read buffers from the pool"
                );
            }
            return Arc::new(Memory { at, len, cap, pooled: true });
        }
        Memory::zeroed(len)
    }

    /// `len` zeroed bytes.
    fn zeroed(len: usize) -> Arc<Memory> {
        let layout = std::alloc::Layout::from_size_align(len.max(1), MEMORY_ALIGN).expect("a buffer's layout");
        // SAFETY: a layout of non-zero size.
        let at = unsafe { std::alloc::alloc_zeroed(layout) };
        if at.is_null() {
            std::alloc::handle_alloc_error(layout);
        }
        Arc::new(Memory { at, len, cap: len.max(1), pooled: false })
    }

    /// The bytes, to read.
    ///
    /// # Safety
    /// Every byte has landed: no request writes them but one that brings
    /// bytes already landed again (said, [`OUTSIDE`]).
    unsafe fn bytes(&self) -> &[u8] {
        // SAFETY: the allocation lives as long as self. The caller guarantees completion.
        unsafe { std::slice::from_raw_parts(self.at, self.len) }
    }
}

impl Drop for Memory {
    fn drop(&mut self) {
        // No request holds the bytes any more (this was the last reference):
        // a pooled block goes back for a later buffer.
        if self.pooled
            && let Some((class, cap)) = class_of(self.len)
            && POOL.lock().unwrap_or_else(|e| e.into_inner()).give(class, cap, self.at as usize)
        {
            return;
        }
        let layout = std::alloc::Layout::from_size_align(self.cap, MEMORY_ALIGN).expect("a buffer's layout");
        // SAFETY: the block `for_read` or `zeroed` allocated with this layout,
        // freed only here.
        unsafe { std::alloc::dealloc(self.at, layout) };
    }
}

/// What a storage request whose destination lies in a transient buffer
/// holds, from its enqueue ([`destination`]) to its end ([`landed`], or the
/// request dropped unrun): the buffer's memory, and the bytes of it the
/// request writes, `[from, from + len)` from its start.
pub struct Hold {
    memory: Arc<Memory>,
    from: usize,
    len: usize,
}

/// A read made only for [`kept_check`]: the found texture and what filled
/// it, and what the read brings had the change not been found.
struct Check {
    name: Name,
    key: [u32; 14],
    kind: Kind,
    shifted: bool,
    first: u32,
    new: (u32, u32),
    shape: Arc<Shape>,
    hosted: Arc<Hosted>,
    expected: Option<Arc<Hashes>>,
}

/// An index of handles: its next handle's generation and its record.
struct Slot {
    generation: u16,
    record: Option<Record>,
}

#[derive(Default)]
pub(crate) struct Mips {
    slots: Vec<Slot>,
    free: VecDeque<u32>,
    /// By the address of their bytes.
    buffers: BTreeMap<usize, Buffer>,
    store: Store,
}

static MIPS: RwLock<Option<Mips>> = RwLock::new(None);
/// Lock-free mirror of `MIPS.store.kept_bytes` for frame-thread and worker checks.
static KEPT_BYTES: AtomicU64 = AtomicU64::new(0);

fn sync_kept_bytes(m: &Mips) {
    KEPT_BYTES.store(m.store.kept_bytes, Relaxed);
}

fn with_mips<R>(f: impl FnOnce(&mut Mips) -> R) -> R {
    let mut g = MIPS.write().unwrap_or_else(|e| e.into_inner());
    let m = g.get_or_insert_with(Mips::default);
    let r = f(m);
    sync_kept_bytes(m);
    r
}

fn with_mips_read<R>(f: impl FnOnce(Option<&Mips>) -> R) -> R {
    let g = MIPS.read().unwrap_or_else(|e| e.into_inner());
    f(g.as_ref())
}

/// Buffers registered and not landed: with none, a request's destination
/// is title memory, with no look at the map ([`destination`]).
static BUFFERS: AtomicU64 = AtomicU64::new(0);

/// What a drain puts on the queue for the handles (`Host::texture_send`),
/// in the order queued.
pub(crate) enum Op {
    /// Detiled levels into a change's texture: per subresource, the
    /// footprint of its bytes in `buffer`.
    Upload { into: Arc<Hosted>, buffer: ID3D12Resource, copies: Vec<(u32, D3D12_PLACED_SUBRESOURCE_FOOTPRINT)> },
    /// Raw tiled bytes detiled by compute into a copy-ready footprint.
    GpuUpload { into: Arc<Hosted>, subresource: u32, prepared: crate::detile_gpu::Prepared },
    /// Levels a change keeps, from the texture the handle showed into the
    /// change's: (source subresource, destination subresource).
    Copy { from: Arc<Hosted>, into: Arc<Hosted>, subresources: Vec<(u32, u32)> },
    /// `hosted` is the handle's texture from now on: the copies before
    /// this go ahead of the submission whose drain has it, and the slots
    /// showing the handle are made again after them.
    Shows { handle: u64, hosted: Arc<Hosted> },
}
// SAFETY: D3D12 resources are free-threaded.
unsafe impl Send for Op {}

static OPS: Mutex<Vec<Op>> = Mutex::new(Vec::new());

fn queue(ops: impl IntoIterator<Item = Op>) {
    OPS.lock().unwrap_or_else(|e| e.into_inner()).extend(ops);
}

/// What waits for the submission about to start, in order.
pub(crate) fn take() -> Vec<Op> {
    std::mem::take(&mut *OPS.lock().unwrap_or_else(|e| e.into_inner()))
}

/// The record of `handle`, or the premise its use breaks: not of a
/// handle's shape or never handed out ([`UNKNOWN`]), released ([`STALE`]).
fn record(m: &mut Mips, handle: u64) -> Result<&mut Record, usize> {
    record_in(&mut m.slots, handle)
}

fn record_ref(m: &Mips, handle: u64) -> Result<&Record, usize> {
    let (index, generation) = parts(handle).ok_or(UNKNOWN)?;
    let slot = m.slots.get(index as usize).ok_or(UNKNOWN)?;
    if generation == 0 {
        return Err(UNKNOWN);
    }
    if slot.generation != generation {
        return Err(STALE);
    }
    slot.record.as_ref().ok_or(STALE)
}

fn mip_record_ref(m: &Mips, handle: u64) -> Result<&Record, usize> {
    record_ref(m, handle).and_then(|r| if r.loaded.is_some() { Err(OTHER_KIND) } else { Ok(r) })
}

/// [`record`], in the handles' slots alone (beside the store).
fn record_in(slots: &mut [Slot], handle: u64) -> Result<&mut Record, usize> {
    let (index, generation) = parts(handle).ok_or(UNKNOWN)?;
    let slot = slots.get_mut(index as usize).ok_or(UNKNOWN)?;
    if generation == 0 {
        return Err(UNKNOWN);
    }
    if slot.generation != generation {
        return Err(STALE);
    }
    slot.record.as_mut().ok_or(STALE)
}

/// Opens a change of `r` to the levels from `first` on, bringing `new`:
/// with the store's texture of its name if it has one (no read), else a
/// texture of its own.
fn open_change(store: &mut Store, r: &mut Record, first: u32, new: (u32, u32)) {
    let shape = crate::texevents::handle_shape(&r.key, first);
    let name = r.range.content.filter(|_| !r.range.cpu_read).map(|c| Name { path: c.path, index: c.index, first });
    let found = match (&shape, name) {
        (Some(_), Some(name)) => store.find(name, &r.key, r.range.texinfo),
        _ => None,
    };
    let (hosted, found, found_hashes) = match found {
        Some((hosted, hashes)) => (Some(hosted), true, hashes),
        None => {
            let h = shape.as_deref().and_then(Hosted::for_handle);
            // Pre-create the D3D12 host texture on `bogdy-mips-textures` immediately
            // while dstorage reads + detiles (5-20 ms head start) so Host::mips_send
            // does not stall on D3D12MA::CreateResource (upstream #3092).
            // A drop has no reads to overlap. Queue only its mandatory
            // confirmation at issue time so it never needs two queue slots.
            if new.0 < new.1 && let Some(ref hosted) = h {
                made_ahead(hosted);
            }
            (h, false, None)
        }
    };
    if shape.is_none() {
        premise(PLACE, || {
            format!(
                "the layout library knows no console layout of texinfo {:#x}'s description (class {:#x}): its levels \
                 are not uploaded",
                r.range.texinfo, r.range.class
            )
        });
    }
    let id = r.next_change;
    r.next_change += 1;
    r.target = first;
    r.changes.push_back(Change {
        id,
        first,
        new,
        shape,
        hosted,
        open: 0,
        issued: false,
        done: PieceMasks::new(),
        name,
        found,
        found_hashes,
        hashes: Hashes::new(),
    });
}

/// The levels of `r`'s description.
fn levels_of(r: &Record) -> u32 {
    crate::texevents::handle_shape(&r.key, 0).map_or(0, |s| s.layout().desc.mips)
}

/// A handle for `range`, with a host texture of its levels being filled: the
/// change is open until [`issued`]. Never 0.
pub fn hand_out(range: &Range) -> u64 {
    add(if range.kind == Kind::Whole { HANDED_WHOLE } else { HANDED_IN_PLACE }, 1);
    let key = crate::resource::placed_desc_key(&range.desc);
    if range.content.is_none() && !range.cpu_read {
        let texinfo = range.texinfo;
        premise(KEPT_UNNAMED, || format!("texinfo {texinfo:#x} handed out with no name: its textures are not kept"));
    }
    let mut record = Record {
        range: *range,
        key,
        shown: None,
        shown_name: None,
        shown_whole: false,
        shown_hashes: None,
        target: range.first,
        changes: VecDeque::new(),
        next_change: 0,
        cpu_slices: BTreeMap::new(),
        cpu_image: None,
        loaded: None,
    };
    let mips = levels_of(&record);
    with_mips(|m| {
        open_change(&mut m.store, &mut record, range.first, (range.first, mips.max(range.first)));
        insert(m, record)
    })
}

/// `record` under a handle of its own: [`HANDLE`] (no record's) when every
/// index is in use.
fn insert(m: &mut Mips, record: Record) -> u64 {
    let index = match m.free.pop_front() {
        Some(i) => i,
        None if m.slots.len() < 1 << INDEX_BITS => {
            m.slots.push(Slot { generation: 1, record: None });
            m.slots.len() as u32 - 1
        }
        None => {
            premise(UNKNOWN, || "every handle index is in use: a handle of no record is handed out".into());
            let_go(&mut m.store, &record);
            return HANDLE;
        }
    };
    let slot = &mut m.slots[index as usize];
    slot.record = Some(record);
    handle_of(index, slot.generation)
}

/// The record of a mip handle, or the premise its use breaks ([`record`]'s,
/// or [`OTHER_KIND`] for a loaded handle).
fn mip_record(m: &mut Mips, handle: u64) -> Result<&mut Record, usize> {
    record(m, handle).and_then(|r| if r.loaded.is_some() { Err(OTHER_KIND) } else { Ok(r) })
}

/// `handle`'s record goes and its index is free: a handle used from now on
/// names no record. Its registry entry leaves with it
/// (`crate::texevents::handle_released`, under the handles' lock: a change
/// that completes on a worker finds the record gone, and shows nothing at
/// the handle again).
fn free(m: &mut Mips, handle: u64) {
    let Some((index, _)) = parts(handle) else { return };
    let Some(slot) = m.slots.get_mut(index as usize) else { return };
    slot.record = None;
    slot.generation = slot.generation.wrapping_add(1).max(1);
    m.free.push_back(index);
    crate::texevents::handle_released(handle);
}

/// A volume growth normally copies the levels from the previous target.
/// A refused change leaves the shown texture coarser (or absent), and any
/// earlier queued change could still be the last one to succeed. If that
/// leaves a gap, use the whole requested suffix from the growth's own read.
/// Detiling a partial volume is still refused. Drops bring no bytes.
fn level_delta(r: &Record, first: u32) -> (u32, u32) {
    let before = r.target;
    if first < before
        && r.key[0] == D3D12_RESOURCE_DIMENSION_TEXTURE3D.0 as u32
        && (!r.shown_whole
            || r.shown.as_ref().is_none_or(|(base, ..)| *base > before)
            || r.changes.iter().any(|c| c.first > before))
    {
        return (first, levels_of(r).max(first));
    }
    (first, before.max(first))
}

// A failed growth leaves target ahead of the actual source for retained
// copies. Only a complete, unshifted 2D read can supply extra levels here.
// A queued predecessor can still fail while we detile. Keep the normal
// delta until every replacement piece is accounted for at publication.
fn read_levels(r: &Record, c: &Change, shape: &Shape, offset: u64, len: usize) -> (u32, u32) {
    let layout = shape.layout();
    if offset == 0 && len as u64 >= layout.size && r.range.kind == Kind::InPlace
        && !r.range.shifted && !c.found && c.new.0 < c.new.1 && c.new.1 < layout.desc.mips
        && layout.desc.dimension == bogdy_formats::texture::Dimension::Tex2d
        && (r.shown.as_ref().is_none_or(|(base, ..)| *base > c.new.1)
            || r.changes.front().is_some_and(|front| front.id != c.id))
    {
        return (c.first, layout.desc.mips);
    }
    c.new
}

/// Layouts have at most 16 mip levels: a mask of the detiled title levels per
/// slice, four slices inline (a volume uses slice 0). Instead of a set of
/// (level, slice) pairs: no allocation and no tree walk per completion.
type PieceMasks = smallvec::SmallVec<[u16; 4]>;

fn mark_pieces(done: &mut PieceMasks, pieces: impl IntoIterator<Item = (u32, u32)>) {
    for (level, slice) in pieces {
        let Some(bit) = 1u16.checked_shl(level) else {
            continue;
        };
        let slice = slice as usize;
        if slice >= done.len() {
            done.resize(slice + 1, 0);
        }
        done[slice] |= bit;
    }
}

/// The bits of levels start..end. A title range can run past the layout:
/// an exclusive end of 16 keeps the top bit without wrapping to 0.
fn level_mask((start, end): (u32, u32)) -> u16 {
    let from = |level| u16::MAX.checked_shl(level).unwrap_or(0);
    from(start) & !from(end)
}

fn missing_in_range(done: &[u16], levels: (u32, u32), slices: u32) -> usize {
    let mask = level_mask(levels);
    let expected = levels.1.saturating_sub(levels.0) as usize * slices as usize;
    let present: usize = done.iter().take(slices as usize).map(|bits| (bits & mask).count_ones() as usize).sum();
    expected.saturating_sub(present)
}

fn record_pieces(c: &mut Change, new: (u32, u32), slices: u32, pieces: Vec<(u32, u32)>) {
    // Only a slice of this layout can grow the masks or count toward the
    // levels asked for.
    mark_pieces(&mut c.done, pieces.into_iter().filter(|&(_, slice)| slice < slices));
    if new.1 > c.new.1 && missing_in_range(&c.done, new, slices) == 0 {
        c.new = new;
    }
}

/// The in-place handle's level set becomes the levels from `first` on
/// (fewer than it holds: a growth, whose new levels' reads follow; more: a
/// drop, with no read). The change is open until [`issued`]; the handle
/// shows its levels as before until the change is complete. A change may be
/// opened while an earlier one of the handle still waits for its reads: they
/// complete in the order they were opened.
pub fn set_levels(handle: u64, first: u32) {
    with_mips(|m| {
        if let Err(kind) = mip_record(m, handle).map(|_| ()) {
            return premise(kind, || format!("set_levels({handle:#x}, {first})"));
        }
        let Ok(r) = record_in(&mut m.slots, handle) else { return };
        add(if first < r.target { GROWN } else { SHRUNK }, 1);
        let new = level_delta(r, first);
        open_change(&mut m.store, r, first, new);
    });
}

/// Whether the front end makes the storage reads of the handle's open
/// change: not for one whose texture was found in the store (but with
/// [`kept_check`], which reads it to compare). A handle not known reads, as
/// before ([`read_into`] counts it).
pub fn wants_reads(handle: u64) -> bool {
    with_mips_read(|m| match m.map(|m| mip_record_ref(m, handle)) {
        Some(Ok(r)) => kept_check() || !r.changes.back().is_some_and(|c| !c.issued && c.found),
        _ => true,
    })
}

/// The front end made no read of `len` bytes for a change answered from
/// the store (counted).
pub fn not_read(len: u64) {
    add(READS_SAVED, 1);
    add(READ_BYTES_SAVED, len);
}

/// The destination of one read of the handle's open change: real memory of
/// `len` bytes, for the bytes the title's memory held from `offset` (from
/// the value of the memory field) on. The title's read is issued with this
/// address; the bytes that land in it are this module's. Never null: for a
/// handle not known, or with no open change, the bytes are dropped when they
/// have landed (counted, said once).
pub fn read_into(handle: u64, offset: u64, len: u64) -> *mut u8 {
    if len == 0 {
        return std::ptr::NonNull::<u8>::dangling().as_ptr();
    }
    add(READS, 1);
    add(READ_BYTES, len);
    // Made before the handles' lock is taken: other threads wait for that.
    let memory = Memory::for_read(len as usize);
    with_mips(|m| {
        let mut check = None;
        let change = match mip_record(m, handle) {
            Err(kind) => {
                premise(kind, || format!("read_into({handle:#x}, {offset:#x}, {len:#x})"));
                None
            }
            Ok(r) => {
                if offset.saturating_add(len) > r.range.size {
                    let size = r.range.size;
                    premise(PLACE, || {
                        format!("a read {offset:#x}+{len:#x} of handle {handle:#x} runs past its range of {size:#x} bytes")
                    });
                }
                let (key, kind, shifted) = (r.key, r.range.kind, r.range.shifted);
                match r.changes.back_mut().filter(|c| !c.issued) {
                    // A change answered from the store: read only for the
                    // check, which the change does not wait for.
                    Some(c) if c.found => {
                        if let (true, Some(name), Some(shape), Some(hosted)) =
                            (kept_check(), c.name, c.shape.clone(), c.hosted.clone())
                        {
                            check = Some(Box::new(Check {
                                name,
                                key,
                                kind,
                                shifted,
                                first: c.first,
                                new: c.new,
                                shape,
                                hosted,
                                expected: c.found_hashes.clone(),
                            }));
                        } else {
                            premise(KEPT_READ, || {
                                format!("read_into({handle:#x}, {offset:#x}, {len:#x}) of a change answered from the store")
                            });
                        }
                        None
                    }
                    Some(c) => {
                        c.open += 1;
                        Some(c.id)
                    }
                    None => {
                        premise(NO_CHANGE, || format!("read_into({handle:#x}, {offset:#x}, {len:#x}) with no change open"));
                        None
                    }
                }
            }
        };
        let at = memory.at;
        m.buffers.insert(
            at as usize,
            Buffer { handle, change, offset, memory, landed: BTreeMap::new(), covered: 0, failed: false, check },
        );
        BUFFERS.fetch_add(1, Relaxed);
        at
    })
}

/// Every read of the handle's open change has been asked for
/// ([`read_into`]). Publication also waits for a usable host texture. A
/// read-free drop may finish on the creation worker after this returns.
pub fn issued(handle: u64) {
    let mut pending = None;
    with_mips(|m| {
        if let Err(kind) = mip_record(m, handle).map(|_| ()) {
            return premise(kind, || format!("issued({handle:#x})"));
        }
        let Ok(r) = record_in(&mut m.slots, handle) else { return };
        match r.changes.iter_mut().rev().find(|c| !c.issued) {
            Some(c) => c.issued = true,
            None => return premise(NO_CHANGE, || format!("issued({handle:#x}) with no change open")),
        }
        pending = advance_ready(&mut m.store, handle, r);
    });
    if let Some(job) = pending {
        // An in-place drop is issued immediately, without a storage read
        // to hide resource creation. Keep that work off the title thread.
        if job.drop_only && texture_maker().is_some_and(|maker| {
            maker.give(TextureJob::Confirm(job.clone())) == Given::Queued
        }) {
            return;
        }
        // The bounded worker may be full or unavailable. A confirmation
        // is mandatory, unlike speculative creation.
        confirm_allocations(Some(job));
    }
}

/// Whether a read or its allocation confirmation is pending (the title's question
/// before it releases or drops: `tex_mip_release_ready_q`,
/// `tex_mip_drop_ready_q` are true when this is false).
pub fn reads_pending(handle: u64) -> bool {
    with_mips_read(|m| match m.map_or(Err(UNKNOWN), |m| mip_record_ref(m, handle)) {
        Ok(r) => r.changes.iter().any(|c| c.open > 0),
        Err(kind) => {
            premise(kind, || format!("reads_pending({handle:#x})"));
            false
        }
    })
}

/// The handle is the title's no longer. Its texture is freed when no
/// submission in flight can read it and no slot shows it.
pub fn release(handle: u64) {
    with_mips(|m| {
        let pending = match mip_record(m, handle) {
            Ok(r) => r.changes.iter().any(|c| c.open > 0),
            Err(kind) => return premise(kind, || format!("release({handle:#x})")),
        };
        if pending {
            premise(UNLANDED, || format!("handle {handle:#x} released with reads still to land (dropped as they land)"));
        }
        add(RELEASED, 1);
        if let Ok(r) = record_in(&mut m.slots, handle) {
            let_go(&mut m.store, r);
        }
        free(m, handle);
    });
}

/// The store's textures `r` uses (its found changes', the one it shows) are
/// let go: those no other user holds are kept ([`Store::release`]).
fn let_go(store: &mut Store, r: &Record) {
    for c in r.changes.iter().filter(|c| c.found) {
        if let (Some(name), Some(hosted)) = (c.name, &c.hosted) {
            store.release(name, hosted);
        }
    }
    if let (Some(name), Some((_, _, hosted))) = (r.shown_name, &r.shown) {
        store.release(name, hosted);
    }
}

/// The title's view write for a texture whose memory field is a handle: the
/// arguments of the console's device method 0x230 as the title's view writer
/// built them (`resource` the texture's description, `desc` the view's, with
/// the handle where the address was: words 10 and 11), and the slot. The
/// slot is made at the next submission after the texture's copies; a handle
/// with no texture yet, or not known, gets a null slot.
///
/// # Safety
/// `resource` and `desc` are readable for the call; `slot` is a descriptor
/// slot the title owns, or 0.
pub unsafe extern "system" fn view(resource: *const [u32; 14], desc: *const [u32; 16], slot: u64) {
    if resource.is_null() || desc.is_null() {
        premise(UNKNOWN, || "a view of a handle with no description".into());
        return;
    }
    // SAFETY: the caller's descriptions.
    let (resource, desc) = unsafe { (resource.read_unaligned(), desc.read_unaligned()) };
    view_of(&resource, &desc, slot, false);
}

/// [`view`], also for device method 0x230 called with a handle
/// (`via_device`: a view writer the front end does not replace; counted).
pub(crate) fn view_of(resource: &[u32; 14], desc: &[u32; 16], slot: u64, via_device: bool) {
    let _zone = bogdy_tracy::zone_fine!("mips: a view of a handle");
    let handle = u64::from(desc[10]) | u64::from(desc[11]) << 32;
    add(if via_device { VIEWS_DEVICE } else { VIEWS }, 1);
    let first = crate::resource::first_mip(desc);
    with_mips_read(|m| match m.map_or(Err(UNKNOWN), |m| record_ref(m, handle)) {
        Err(kind) => premise(kind, || format!("a view of {handle:#x} at slot {slot:#x}")),
        Ok(r) => {
            if crate::resource::placed_desc_key(resource) != r.key {
                let (texinfo, class) = (r.range.texinfo, r.range.class);
                premise(OTHER_DESC, || {
                    format!(
                        "a view of handle {handle:#x} (texinfo {texinfo:#x}, class {class:#x}) with description \
                         {resource:x?}, not the handle's {:x?}",
                        r.key
                    )
                });
            }
            // Levels below those shown that a change still on its way
            // brings: the title swapped them in before their reads landed.
            if let Some((shown, ..)) = r.shown
                && first < shown
                && r.changes.iter().any(|c| c.first <= first)
            {
                premise(UNLANDED, || {
                    format!("a view of handle {handle:#x} from level {first}, whose reads have not all landed (shown from {shown})")
                });
            }
        }
    });
    if slot != 0 {
        crate::descriptor::write_mip_view(slot, View::Placed(false, *resource, *desc));
    }
}


/// Where a storage request's destination `[at, at + len)` lies.
pub enum Destination {
    /// In title memory (none of this module's).
    Title,
    /// Inside a transient buffer ([`read_into`]): written there, in the
    /// memory the hold keeps until the request has ended ([`landed`]).
    Buffer(Hold),
    /// At a handle, or partly inside a buffer: no memory to write (counted,
    /// said once).
    Refused,
}

/// Where the storage queue writes a request's bytes, asked when the request
/// is enqueued and kept with it to its end (`bogdy_hle` dstorage
/// `enqueue_request`, `into_destination`, [`landed`]): from then on the
/// request names the memory, so a buffer's memory is held from then on.
pub fn destination(at: usize, len: usize) -> Destination {
    if is_handle(at as u64) {
        premise(OUTSIDE, || format!("a read names {at:#x}+{len:#x}: a handle, as its destination"));
        return Destination::Refused;
    }
    if BUFFERS.load(Relaxed) == 0 {
        return Destination::Title;
    }
    let end = at.saturating_add(len);
    let found = with_mips_read(|m| {
        let Some(m) = m else {
            return Some(Destination::Title);
        };
        let before = m.buffers.range(..=at).next_back().filter(|&(&a, b)| a + b.memory.len > at);
        let after = m.buffers.range(at..end).next().filter(|&(&a, _)| a > at);
        match (before, after) {
            (Some((&a, b)), None) if end <= a + b.memory.len => {
                Some(Destination::Buffer(Hold { memory: b.memory.clone(), from: at - a, len }))
            }
            (None, None) => Some(Destination::Title),
            _ => None,
        }
    });
    found.unwrap_or_else(|| {
        premise(OUTSIDE, || format!("a read into {at:#x}+{len:#x} runs past a mip handle's buffer"));
        Destination::Refused
    })
}

/// Adds `[from, to)` to `landed` (a buffer's pieces landed: disjoint ranges,
/// start to end), joined with those it meets or touches: the bytes it adds
/// to those covered, and whether it meets bytes already landed.
fn cover(landed: &mut BTreeMap<usize, usize>, from: usize, to: usize) -> (usize, bool) {
    let joined: Vec<(usize, usize)> =
        landed.range(..=to).rev().take_while(|&(_, &end)| end >= from).map(|(&s, &e)| (s, e)).collect();
    let (mut start, mut end, mut before, mut twice) = (from, to, 0, false);
    for (s, e) in joined {
        landed.remove(&s);
        twice |= s < to && e > from;
        before += e - s;
        start = start.min(s);
        end = end.max(e);
    }
    landed.insert(start, end);
    (end - start - before, twice)
}

/// A storage request into `into` ended, `ok` or failed (`bogdy_hle`
/// dstorage, on the worker, before the status entry after it is written).
/// If that lies in a transient buffer, the bytes it names are landed; the
/// buffer whose every byte has then landed is detiled here and its uploads
/// queued, and the changes this completes are completed here. The request's
/// hold on the buffer's memory goes at the end.
pub fn landed(into: Destination, ok: bool) {
    let Destination::Buffer(hold) = into else { return };
    if hold.len == 0 {
        return;
    }
    // The buffer, once all its bytes have landed, with what its change
    // needs for the detiling (or, a read for the check, the found texture).
    enum Work {
        Change { id: u64, shape: Arc<Shape>, hosted: Arc<Hosted>, new: (u32, u32), cpu: bool, image: Image, origin: (Kind, bool) },
        Check(Box<Check>, Image),
    }
    type Image = Option<(Option<bogdy_formats::texture::Layout>, u32)>;
    let mut pending = None;
    let complete = with_mips(|m| {
        // The hold keeps the memory, so no other buffer starts at its
        // address: the entry there, if any, is the hold's buffer. None: every
        // byte of it had landed before, all this request's among them.
        let start = hold.memory.at as usize;
        let (from, len) = (hold.from, hold.len);
        let Some(b) = m.buffers.get_mut(&start) else {
            premise(OUTSIDE, || {
                format!("a request of {len:#x} bytes at {from:#x} of a buffer at {start:#x} landed after all its bytes had")
            });
            return None;
        };
        let size = b.memory.len;
        if from + len > size {
            // (Not by `destination`, which refuses it: its bytes are not
            // counted.)
            let handle = b.handle;
            premise(OUTSIDE, || {
                format!("a request of {len:#x} bytes at {from:#x} of handle {handle:#x}'s buffer of {size:#x} runs past it")
            });
            return None;
        }
        let (added, twice) = cover(&mut b.landed, from, from + len);
        b.covered += added;
        b.failed |= !ok;
        if twice {
            let handle = b.handle;
            premise(OUTSIDE, || {
                format!(
                    "a request of {len:#x} bytes at {from:#x} of handle {handle:#x}'s buffer of {size:#x} brings bytes \
                     that had landed (requests that overlap): counted once"
                )
            });
        }
        if b.covered < size {
            return None;
        }
        let mut b = m.buffers.remove(&start)?;
        BUFFERS.fetch_sub(1, Relaxed);
        let handle = b.handle;
        if b.failed {
            premise(UNLANDED, || format!("a read into handle {handle:#x}'s buffer failed: its levels are not uploaded"));
        }
        // A read for the check alone: compared whether the handle lives or
        // not, with no change to wait for it.
        if let Some(check) = b.check.take() {
            if b.failed {
                return None;
            }
            let image = (check.shifted && check.first > 0).then(|| (shifted_layout(&check.key, check.first), check.first));
            return Some((b, Work::Check(check, image)));
        }
        let Ok(r) = record_in(&mut m.slots, handle) else { return None };
        let id = b.change?;
        let cpu = r.range.cpu_read;
        let origin = (r.range.kind, r.range.shifted);
        let pos = r.changes.iter().position(|c| c.id == id)?;
        let c = &r.changes[pos];
        if let (Some(shape), Some(hosted), false) = (c.shape.clone(), c.hosted.clone(), b.failed) {
            let image = (r.range.shifted && c.first > 0).then(|| (shifted_layout(&r.key, c.first), c.first));
            let new = read_levels(r, c, &shape, b.offset, b.memory.len);
            return Some((b, Work::Change { id, shape, hosted, new, cpu, image, origin }));
        }
        // (Nothing to detile: the change goes on without it.)
        r.changes[pos].open -= 1;
        pending = advance_ready(&mut m.store, handle, r);
        None
    });
    confirm_allocations(pending);
    let Some((b, work)) = complete else { return };
    let handle = b.handle;
    let shifted_image = |image: Image| match image {
        Some((Some(layout), first)) => Some((layout, first)),
        Some((None, first)) => {
            premise(PLACE, || {
                format!(
                    "the layout library knows no console layout of handle {handle:#x}'s description shifted to level \
                     {first}: its read is detiled by the full one"
                )
            });
            None
        }
        None => None,
    };
    // SAFETY: every byte of it has landed.
    let bytes = unsafe { b.memory.bytes() };
    let (id, d, shape, new, origin) = match work {
        Work::Check(check, image) => {
            let image = shifted_image(image);
            let d = detile(&check.shape, &check.hosted, check.new, b.offset, bytes, false, image.as_ref(), DETILED_BYTES, true, false);
            // (Its upload is not queued: the found texture stays as it is.)
            compare(&check, handle, &d.hashes);
            return;
        }
        Work::Change { id, shape, hosted, new, cpu, image, origin } => {
            let image = shifted_image(image);
            let d = detile(&shape, &hosted, new, b.offset, bytes, cpu, image.as_ref(), DETILED_BYTES, kept_check(), true);
            if d.upload.is_some() || !d.gpu.is_empty() {
                made_ahead(&hosted);
            }
            (id, d, shape, new, origin)
        }
    };
    if d.misplaced {
        let (offset, size) = (b.offset, b.memory.len);
        premise(PLACE, || {
            format!(
                "a read {offset:#x}+{size:#x} of handle {handle:#x} does not hold whole the levels {}..{} it brings where \
                 the layout puts them (size {:#x}, slice size {:#x}, {} slices, {:?}, thick {}, {} samples): what it \
                 does not hold whole is not uploaded",
                new.0,
                new.1,
                shape.layout().size,
                shape.layout().slice_size,
                shape.layout().slices,
                shape.layout().desc.dimension,
                shape.layout().thick,
                shape.layout().desc.samples,
            )
        });
    }
    // The buffer goes here, its bytes in upload memory: the map's reference
    // to its memory with it, which the memory outlives while a request still
    // holds it.
    drop(b);
    let mut pending = None;
    with_mips(|m| {
        let Ok(r) = record_in(&mut m.slots, handle) else { return };
        // Queued under the handles' lock, before a completion it allows.
        if let Some(upload) = d.upload {
            queue([upload]);
        }
        queue(d.gpu);
        for (slice, image) in d.cpu {
            r.cpu_slices.insert(slice, image);
        }
        if r.range.cpu_read && r.cpu_image.is_none() {
            r.cpu_image = cpu_image_of(r, &shape);
        }
        let Some(c) = r.changes.iter_mut().find(|c| c.id == id) else { return };
        record_pieces(c, new, shape.layout().slices, d.done);
        c.hashes.extend(d.hashes.into_iter().map(|(piece, hash)| (piece, (hash, origin.0, origin.1))));
        c.open -= 1;
        pending = advance_ready(&mut m.store, handle, r);
    });
    confirm_allocations(pending);
}

/// Help the drain resolve large bursts without waiting for a single
/// worker to create every texture. The drain visits ops front to back,
/// so the helpers work from the back. Hosted::texture uses a OnceLock.
/// The drain still resolves every reference and owns the command order.
/// Adapted from upstream#5698, including BOGDY's GPU detile ops.
pub(crate) fn prepare_burst(ops: &[Op]) {
    const MIN_BATCH: usize = 64;
    if ops.len() < MIN_BATCH {
        return;
    }
    let mut seen = crate::host::FastSet::default();
    let mut pending = Vec::new();
    let mut note = |h: &Arc<Hosted>| {
        if h.made().is_none() && !h.unmade() && seen.insert(Arc::as_ptr(h) as usize) {
            pending.push(h.clone());
        }
    };
    for op in ops.iter().rev() {
        match op {
            Op::Copy { from, into, .. } => {
                note(into);
                note(from);
            }
            Op::GpuUpload { into, .. } | Op::Upload { into, .. } => note(into),
            Op::Shows { hosted, .. } => note(hosted),
        }
    }
    if pending.len() < MIN_BATCH {
        return;
    }

    // One bounded queue per helper. On a small CPU, a full queue or a
    // failed thread start, normal inline resolution covers the remainder.
    static HELPERS: OnceLock<Vec<Ahead<Vec<Arc<Hosted>>>>> = OnceLock::new();
    let helpers = HELPERS.get_or_init(|| {
        let cpus = std::thread::available_parallelism().map_or(1, |n| n.get());
        (0..burst_workers(cpus))
            .filter_map(|_| Ahead::start("bogdy-mips-burst", 1, |batch: Vec<Arc<Hosted>>| {
                for h in batch {
                    let _ = h.texture(crate::texevents::Maker::Drain);
                }
            }))
            .collect()
    });
    let share = pending.len().div_ceil(helpers.len() + 1);
    for (helper, chunk) in helpers.iter().zip(pending.chunks(share)) {
        let _ = helper.give(chunk.to_vec());
    }
}

fn burst_workers(cpus: usize) -> usize {
    (cpus / 2).saturating_sub(1).min(3)
}

#[test]
fn burst_workers_leave_capacity_for_gameplay_and_the_drain() {
    assert_eq!(burst_workers(1), 0);
    assert_eq!(burst_workers(2), 0);
    assert_eq!(burst_workers(4), 1);
    assert_eq!(burst_workers(6), 2);
    assert_eq!(burst_workers(12), 3);
    assert_eq!(burst_workers(64), 3);
}

enum TextureJob {
    Early(Arc<Hosted>),
    Confirm(Allocation),
    #[cfg(test)]
    Hold(std::sync::mpsc::Receiver<()>),
}

fn texture_maker() -> Option<&'static Ahead<TextureJob>> {
    static MAKER: OnceLock<Option<Ahead<TextureJob>>> = OnceLock::new();
    MAKER.get_or_init(|| {
        Ahead::start("bogdy-mips-textures", EARLY_MOST as usize, |job| match job {
            #[cfg(test)]
            TextureJob::Hold(release) => {
                let _ = release.recv_timeout(std::time::Duration::from_secs(5));
            }
            TextureJob::Early(hosted) => make_early(hosted),
            TextureJob::Confirm(job) => {
                // The title can release a handle while this job is queued.
                // Check again after allocation in case it races that release.
                if with_mips_read(|m| m.is_some_and(|m| record_ref(m, job.handle).is_ok_and(|r| job.reserved(r)))) {
                    confirm_allocations(Some(job));
                }
            }
        })
    }).as_ref()
}

/// Has `hosted`'s host texture made ahead of the drain that records its
/// upload (`Host::mips_send`), on one dedicated thread (`Ahead`).
fn made_ahead(hosted: &Arc<Hosted>) {
    if hosted.made().is_some() || hosted.unmade() || !hosted.give_early() {
        return;
    }
    let given = texture_maker().map_or(Given::Stopped, |maker| maker.give(TextureJob::Early(hosted.clone())));
    if given != Given::Queued {
        add(if given == Given::Full { EARLY_FULL } else { EARLY_NO_THREAD }, 1);
        hosted.not_given_early();
    }
}

fn make_early(hosted: Arc<Hosted>) {
    use crate::texevents::MadeEarly;
    if Arc::strong_count(&hosted) <= 1 {
        add(EARLY_UNHELD, 1);
        hosted.early_dealt_with();
        return;
    }
    if crate::texevents::early_undrained().0 >= EARLY_MOST {
        add(EARLY_HELD_BACK, 1);
        hosted.not_given_early();
        return;
    }
    let made = hosted.make_early();
    add(
        match made {
            MadeEarly::Made => EARLY_MADE,
            MadeEarly::NotMade => EARLY_NOT_MADE,
            MadeEarly::Already => EARLY_ALREADY,
        },
        1,
    );
    hosted.early_dealt_with();
}

const EARLY_MOST: u64 = 512;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Given {
    Queued,
    Full,
    Stopped,
}

struct Ahead<T> {
    to: std::sync::mpsc::SyncSender<T>,
    name: &'static str,
    stop_said: std::sync::atomic::AtomicBool,
}

impl<T: Send + 'static> Ahead<T> {
    fn start(name: &'static str, most: usize, work: impl Fn(T) + Send + 'static) -> Option<Ahead<T>> {
        let (to, from) = std::sync::mpsc::sync_channel::<T>(most);
        let run = move || {
            bogdy_tracy::thread_name(name);
            let mut panics = 0u64;
            while let Ok(thing) = from.recv() {
                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(thing))).is_err() {
                    panics += 1;
                    if panics == 1 {
                        tracing::error!("{name}: its work panicked; it goes on with the next (said once; counted)");
                    }
                    add(EARLY_PANICKED, 1);
                }
            }
        };
        match std::thread::Builder::new().name(name.into()).spawn(run) {
            Ok(_) => Some(Ahead { to, name, stop_said: Default::default() }),
            Err(e) => {
                tracing::warn!(error = %e, "{name}: no thread of its own: its work is left undone");
                None
            }
        }
    }

    fn give(&self, thing: T) -> Given {
        match self.to.try_send(thing) {
            Ok(()) => Given::Queued,
            Err(std::sync::mpsc::TrySendError::Full(_)) => Given::Full,
            Err(std::sync::mpsc::TrySendError::Disconnected(_)) => {
                if !self.stop_said.swap(true, Relaxed) {
                    let name = self.name;
                    tracing::error!("{name}: its thread stopped: its work is left undone from here on (said once)");
                }
                Given::Stopped
            }
        }
    }
}

/// `D3D12_TEXTURE_DATA_PLACEMENT_ALIGNMENT`.
const PLACEMENT: u64 = 512;

/// What a buffer's detiling made.
struct Detiled {
    upload: Option<Op>,
    gpu: Vec<Op>,
    /// The upload memory's mapping, from the start of its buffer (the
    /// footprints' offsets are from there): null with no upload.
    base: *const u8,
    /// The pieces detiled, (level, slice).
    done: Vec<(u32, u32)>,
    /// A level the change brings lies partly in the buffer, or none whole.
    misplaced: bool,
    /// Level 0's slices as plain images, for [`cpu_image`].
    cpu: Vec<(u32, Vec<u8>)>,
    /// Asked for ([`kept_check`]): a hash of each piece detiled, (level,
    /// slice).
    hashes: Vec<((u32, u32), u64)>,
}

/// A hash of a piece detiled into upload memory at `data` (its footprint's
/// offset from there): the bytes of its rows, not the rows' padding.
///
/// # Safety
/// `data` holds the footprint.
unsafe fn piece_hash(data: *const u8, f: &D3D12_PLACED_SUBRESOURCE_FOOTPRINT, rows: u32, row_bytes: u64) -> u64 {
    let mut h = blake3::Hasher::new();
    let (rows, pitch) = (rows as usize, f.Footprint.RowPitch as usize);
    for row in 0..f.Footprint.Depth as usize * rows {
        // SAFETY: the caller's.
        h.update(unsafe { std::slice::from_raw_parts(data.add(f.Offset as usize + row * pitch), row_bytes as usize) });
    }
    let bytes = h.finalize();
    u64::from_le_bytes(bytes.as_bytes()[..8].try_into().expect("eight bytes"))
}

/// The console layout of the description `key` shifted to start at level
/// `first`, as the title shifts it (`desc_rewrite_texture_srv_mip_range`
/// 0x144ECC6C6: the width and the height shifted right by `first`, `first`
/// levels fewer).
fn shifted_layout(key: &[u32; 14], first: u32) -> Option<bogdy_formats::texture::Layout> {
    let mut k = *key;
    let width = ((u64::from(k[5]) << 32) | u64::from(k[4])) >> (first & 0x3F);
    k[4] = width as u32;
    k[5] = (width >> 32) as u32;
    k[6] >>= first & 0x1F;
    let levels = ((k[7] >> 16) as u16).wrapping_sub(first as u16);
    k[7] = (k[7] & 0xFFFF) | (u32::from(levels) << 16);
    crate::resource::placed_layout(&k)
}

/// Where the layout puts level `level` of slice `slice` in the range's
/// image: `[start, end)`.
fn place(layout: &bogdy_formats::texture::Layout, level: u32, slice: u32) -> (u64, u64) {
    let m = &layout.mips[level as usize];
    let start = u64::from(slice) * layout.slice_size + m.offset;
    let extent = match m.tail {
        Some(_) => layout.alignment,
        None => u64::from(m.pitch) * u64::from(m.rows) * u64::from(layout.desc.element_bytes),
    };
    (start, start + extent)
}

/// A volume's depth slices share one subresource per mip.
fn subresource_grid(d: &D3D12_RESOURCE_DESC) -> (u32, u32) {
    let mips = u32::from(d.MipLevels).max(1);
    let slices = if d.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D { 1 } else { u32::from(d.DepthOrArraySize).max(1) };
    (mips, slices)
}

/// The subresource of `hosted` (of `shape`) that holds title level `level`
/// of slice `slice`, if it holds it.
fn subresource(shape: &Shape, hosted: &Hosted, level: u32, slice: u32) -> Option<u32> {
    let (base, held) = shape.levels();
    if level < held.max(base) {
        return None;
    }
    let (mips, slices) = subresource_grid(hosted.desc());
    (level - base < mips && slice < slices).then_some(slice * mips + level - base)
}

/// The footprint of subresource `sub` of a texture of description `d`, its
/// rows, the bytes of a row with no padding, and its bytes.
fn footprint(d: &D3D12_RESOURCE_DESC, sub: u32) -> Option<(D3D12_PLACED_SUBRESOURCE_FOOTPRINT, u32, u64, u64)> {
    let host = crate::host::host()?;
    let mut footprint = D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default();
    let (mut rows, mut row_bytes, mut bytes) = (0u32, 0u64, 0u64);
    // SAFETY: outputs for one subresource.
    unsafe {
        host.device.GetCopyableFootprints(
            d,
            sub,
            1,
            0,
            Some(&mut footprint),
            Some(&mut rows),
            Some(&mut row_bytes),
            Some(&mut bytes),
        );
    }
    (bytes != u64::MAX && bytes > 0).then_some((footprint, rows, row_bytes, bytes))
}

/// `layout` with the levels `pieces` names of slice `slice` placed where they
/// lie in a buffer that holds the range's image from `offset`, `len` bytes:
/// one slice of the buffer's size, those levels at their offsets in it (the
/// others at 0, never detiled from it). Its detiling of a level reads the
/// level's bytes where the full layout's would read them in the image.
fn relocated(
    layout: &bogdy_formats::texture::Layout,
    slice: u32,
    offset: u64,
    len: u64,
    pieces: &[(u32, u32)],
    shift: u32,
) -> bogdy_formats::texture::Layout {
    let mut r = layout.clone();
    r.slices = 1;
    r.slice_size = len;
    r.size = len;
    for (level, m) in r.mips.iter_mut().enumerate() {
        m.offset = if pieces.contains(&(level as u32 + shift, slice)) { place(layout, level as u32, slice).0 - offset } else { 0 };
    }
    r
}

/// Whether a CPU-read level 0 is detiled once per slice and its rows copied
/// to the upload footprint ([`cpu_mip0`]), instead of detiled twice (once for
/// the upload, once for the CPU's plain image): `BOGDY_MIP0_ONCE`, default on
/// (`0`/`off`: twice, as before). The same bytes either way.
fn mip0_once() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    crate::perf_flags::env_bool(&ON, "BOGDY_MIP0_ONCE", "CPU-read mip 0 detiled once per slice")
}

/// A CPU reader needs tight element rows (block rows for BC): level 0 is
/// detiled once into cached memory, and the same rows are written to the
/// upload footprint. The CPU image holds one plane only: volumes,
/// multisampled textures and footprints that do not match are left to the
/// regular detile (`None`).
fn cpu_mip0(
    layout: &bogdy_formats::texture::Layout,
    tiled: &[u8],
    part: &crate::texture::Part,
    row_bytes: u64,
    upload: &mut [std::mem::MaybeUninit<u8>],
) -> Option<Vec<u8>> {
    let m = layout.mips.first()?;
    let f = part.footprint.Footprint;
    let pitch = f.RowPitch as usize;
    let row = m.width as usize * layout.desc.element_bytes as usize;
    if layout.desc.dimension == bogdy_formats::texture::Dimension::Tex3d
        || layout.desc.samples != 1
        || f.Depth != 1
        || part.rows != m.height
        || row_bytes != row as u64
        || pitch < row
        || m.height == 0
    {
        return None;
    }
    // A copyable footprint need not include the padding after the last row.
    let rows = m.height as usize;
    let span = (rows - 1).checked_mul(pitch)?.checked_add(row)?;
    let dst = upload.get_mut(..span)?;
    let len = row.checked_mul(rows)?;
    let mut image = vec![0; len];
    layout.detile(tiled, 0, part.slice, &mut image, row, len).ok()?;
    if pitch == row {
        dst.write_copy_of_slice(&image);
    } else {
        for (out, src) in dst.chunks_mut(pitch).zip(image.chunks_exact(row)) {
            out[..row].write_copy_of_slice(src);
        }
    }
    Some(image)
}

#[cfg(test)]
mod cpu_mip_tests;

/// Detiles the levels of `new` whose bytes lie whole in a buffer holding the
/// range's image from `offset` (`bytes`) into upload memory, as uploads into
/// `hosted`, of `shape`. A buffer that holds the whole image is detiled by
/// the layout as it is, whatever its kind (a volume's one level set, read
/// whole). A buffer that holds a part of it is cut by the levels' places,
/// for which the layout's slices must be the title's: one after the other,
/// every level of a slice in it (not 3D, thick or several samples).
///
/// `image`: the layout the range's bytes are in and the title level its
/// level 0 is, where that is not the texture's own ([`Range::shifted`]).
/// The bytes detiled are counted in `count`. With `hashes`, each piece
/// detiled is hashed ([`Detiled::hashes`]).
#[allow(clippy::too_many_arguments)]
fn detile(
    shape: &Shape,
    hosted: &Arc<Hosted>,
    new: (u32, u32),
    offset: u64,
    bytes: &[u8],
    cpu: bool,
    image: Option<&(bogdy_formats::texture::Layout, u32)>,
    count: usize,
    hashes: bool,
    gpu: bool,
) -> Detiled {
    let _zone = bogdy_tracy::zone!("mips: detile a read");
    let mut d = Detiled {
        upload: None,
        gpu: Vec::new(),
        base: std::ptr::null(),
        done: Vec::new(),
        misplaced: false,
        cpu: Vec::new(),
        hashes: Vec::new(),
    };
    let (layout, shift) = match image {
        Some((layout, shift)) => (layout, *shift),
        None => (shape.layout(), 0),
    };
    let three_d = layout.desc.dimension == bogdy_formats::texture::Dimension::Tex3d;
    let len = bytes.len() as u64;
    let end = offset + len;
    let whole = offset == 0 && len >= layout.size;
    if !whole && (layout.thick || three_d || layout.desc.samples != 1) {
        d.misplaced = true;
        return d;
    }
    let slices = if three_d { 1 } else { layout.slices };
    let mut pieces = Vec::new();
    for level in new.0.max(shift)..new.1.min(layout.desc.mips + shift) {
        for slice in 0..slices {
            if whole {
                pieces.push((level, slice));
                continue;
            }
            let (a, b) = place(layout, level - shift, slice);
            if a >= offset && b <= end {
                pieces.push((level, slice));
            } else if a < end && b > offset {
                d.misplaced = true;
            }
        }
    }
    if pieces.is_empty() {
        d.misplaced = true;
        return d;
    }
    // Each piece's footprint in the upload memory, from its start.
    let mut parts = Vec::with_capacity(pieces.len());
    let mut total = 0u64;
    for &(level, slice) in &pieces {
        let Some(sub) = subresource(shape, hosted, level, slice) else {
            d.misplaced = true;
            continue;
        };
        let Some((mut f, rows, row_bytes, n)) = footprint(hosted.desc(), sub) else {
            d.misplaced = true;
            continue;
        };
        total = total.next_multiple_of(PLACEMENT);
        f.Offset = total;
        total += n;
        parts.push((level, slice, sub, f, rows, row_bytes, n));
    }
    if parts.is_empty() {
        return d;
    }
    // Loaded textures retain CPU pointers into their upload buffer. Streamed
    // changes need those pointers only for CPU reads or kept-texture hashes.
    // Every other eligible piece is detiled by compute instead; a piece whose
    // GPU preparation declines (kill-switch, no pass, no scratch) stays here
    // and is detiled by the CPU as before.
    let mut cpu_parts = Vec::new();
    for (level, slice, sub, f, rows, row_bytes, n) in parts {
        let source = (|| {
            if !gpu || cpu || hashes { return None; }
            let m = &layout.mips[(level - shift) as usize];
            if rows != m.height || row_bytes != u64::from(m.width) * u64::from(layout.desc.element_bytes)
                || f.Footprint.Depth != 1
            {
                return None;
            }
            let (start, end) = place(layout, level - shift, slice);
            let start = usize::try_from(start.checked_sub(offset)?).ok()?;
            let end = usize::try_from(end.checked_sub(offset)?).ok()?;
            let source = bytes.get(start..end)?;
            crate::detile_gpu::prepare(layout, level - shift, source, f, n)
        })();
        if let Some(prepared) = source {
            d.done.push((level, slice));
            add(count, u64::from(f.Footprint.RowPitch) * u64::from(rows) * u64::from(f.Footprint.Depth));
            d.gpu.push(Op::GpuUpload { into: hosted.clone(), subresource: sub, prepared });
        } else {
            cpu_parts.push((level, slice, sub, f, rows, row_bytes, n));
        }
    }
    if cpu_parts.is_empty() {
        return d;
    }
    total = 0;
    for p in &mut cpu_parts {
        total = total.next_multiple_of(PLACEMENT);
        p.3.Offset = total;
        total += p.6;
    }
    let Some((buffer, at, data)) = crate::texevents::upload_memory(total) else {
        add(NO_UPLOAD, 1);
        return d;
    };
    let mut copies = Vec::with_capacity(cpu_parts.len());
    let slices: BTreeSet<u32> = cpu_parts.iter().map(|p| p.1).collect();
    for slice in slices {
        // (The title's slice in the layout as it is; the one slice of a
        // relocated one.)
        let (r, in_layout) = if whole { (layout.clone(), slice) } else { (relocated(layout, slice, offset, len, &pieces, shift), 0) };
        let these: Vec<&(u32, u32, u32, D3D12_PLACED_SUBRESOURCE_FOOTPRINT, u32, u64, u64)> =
            cpu_parts.iter().filter(|p| p.1 == slice).collect();
        let mut cpu_image = None;
        let mut detile_parts = Vec::with_capacity(these.len());
        for &&(level, _, _, footprint, rows, row_bytes, n) in &these {
            let part = crate::texture::Part { mip: level - shift, slice: in_layout, footprint, rows };
            if cpu && level == 0 && shift == 0 && mip0_once() {
                // SAFETY: the upload memory holds `n` bytes at this part's
                // offset (`total` above), and no other part overlaps them.
                let upload = unsafe {
                    std::slice::from_raw_parts_mut(data.add(footprint.Offset as usize).cast(), n as usize)
                };
                cpu_image = cpu_mip0(&r, bytes, &part, row_bytes, upload);
                if cpu_image.is_some() {
                    continue;
                }
            }
            detile_parts.push(part);
        }
        if !detile_parts.is_empty() && !crate::texture::detile_into(&r, bytes, data, &detile_parts) {
            add(NOT_DETILED, 1);
            continue;
        }
        for &&(level, slice, sub, f, rows, row_bytes, _) in &these {
            d.done.push((level, slice));
            if hashes {
                // SAFETY: the upload memory holds the footprint, written by
                // the detiling just now.
                d.hashes.push(((level, slice), unsafe { piece_hash(data, &f, rows, row_bytes) }));
            }
            add(count, u64::from(f.Footprint.RowPitch) * u64::from(rows) * u64::from(f.Footprint.Depth));
            let mut f = f;
            f.Offset += at;
            copies.push((sub, f));
        }
        // The title's CPU reads level 0: a plain image of it, tight rows.
        // One detiled once above for the upload is published only now, after
        // every other level of the slice was detiled.
        if let Some(image) = cpu_image {
            d.cpu.push((slice, image));
        } else if cpu && these.iter().any(|p| p.0 == 0) {
            let m = &layout.mips[0];
            let row_bytes = m.width as usize * layout.desc.element_bytes as usize;
            let mut image = vec![0u8; row_bytes * m.height as usize];
            let slice_bytes = image.len();
            if r.detile(bytes, 0, in_layout, &mut image, row_bytes, slice_bytes).is_ok() {
                d.cpu.push((slice, image));
            }
        }
    }
    if !copies.is_empty() {
        d.upload = Some(Op::Upload { into: hosted.clone(), buffer, copies });
        d.base = data.wrapping_sub(at as usize).cast_const();
    }
    d
}

/// The plain image of level 0 of `r` (of `shape`'s layout), once each of its
/// slices was detiled.
fn cpu_image_of(r: &mut Record, shape: &Shape) -> Option<CpuImage> {
    let layout = shape.layout();
    let m = layout.mips.first()?;
    // A volume is detiled as one piece holding all its depth slices, however
    // many slabs its layout has.
    let three_d = layout.desc.dimension == bogdy_formats::texture::Dimension::Tex3d;
    let (pieces, depth) = if three_d { (1, m.depth) } else { (layout.slices, layout.slices) };
    if (r.cpu_slices.len() as u32) < pieces {
        return None;
    }
    let slices = std::mem::take(&mut r.cpu_slices);
    let bytes: Vec<u8> = slices.into_values().flatten().collect();
    Some(CpuImage {
        bytes: bytes.into(),
        width: layout.desc.width,
        height: layout.desc.height,
        depth,
        row_bytes: m.width * layout.desc.element_bytes,
        rows: m.height,
    })
}

// The drain can resolve an upload before or after its Shows operation is
// queued. Confirm the actual resource before giving up the old store hold.
// The normal case (already made ahead) stays inside the original lock.
#[derive(Clone)]
struct Allocation {
    handle: u64,
    id: u64,
    hosted: Arc<Hosted>,
    drop_only: bool,
}

impl Allocation {
    fn reserved(&self, r: &Record) -> bool {
        r.changes.front().is_some_and(|c| {
            c.id == self.id && c.issued && c.open == 1
                && c.hosted.as_ref().is_some_and(|h| Arc::ptr_eq(h, &self.hosted))
        })
    }

    fn resume(&self, r: &mut Record) -> bool {
        if !self.reserved(r) {
            return false;
        }
        r.changes[0].open = 0;
        true
    }
}

fn confirm_allocations(mut pending: Option<Allocation>) {
    while let Some(job) = pending {
        // A concurrent drain or the creation worker may already be making
        // this texture. Never allocate or wait for it under the handle lock.
        // Ahead catches panics and continues. Release this reservation even
        // if creation panics, or all subsequent changes would remain queued.
        let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = job.hosted.texture(crate::texevents::Maker::Thread);
        })).is_err();
        pending = with_mips(|m| {
            let r = record_in(&mut m.slots, job.handle).ok()?;
            if !job.resume(r) {
                return None;
            }
            if failed {
                add(EARLY_PANICKED, 1);
                if let Some(c) = r.changes.pop_front()
                    && c.found && let Some(name) = c.name
                {
                    m.store.release(name, &job.hosted);
                }
            }
            advance_ready(&mut m.store, job.handle, r)
        });
    }
}

fn advance_ready(store: &mut Store, handle: u64, r: &mut Record) -> Option<Allocation> {
    advance_until(store, handle, r, exchange, true)
}

// Device-free fixtures supply inert Hosted identities for successful copies.
#[cfg(test)]
fn advance(store: &mut Store, handle: u64, r: &mut Record) {
    advance_with(store, handle, r, exchange);
}

#[cfg(test)]
fn advance_with(
    store: &mut Store,
    handle: u64,
    r: &mut Record,
    show: impl FnMut(u64, &Record, u32, Arc<Shape>, Arc<Hosted>, Vec<Op>),
) {
    assert!(advance_until(store, handle, r, show, false).is_none());
}

fn advance_until(
    store: &mut Store,
    handle: u64,
    r: &mut Record,
    mut show: impl FnMut(u64, &Record, u32, Arc<Shape>, Arc<Hosted>, Vec<Op>),
    confirm: bool,
) -> Option<Allocation> {
    while let Some(c) = r.changes.front_mut().filter(|c| c.issued && c.open == 0) {
        let drop_only = c.new.0 == c.new.1;
        if !c.found {
            let shown = r.shown.as_ref().map(|(base, ..)| *base);
            // A failed growth can leave the actual source coarser than the
            // target. A delta relying on missing levels cannot replace it.
            let gap = c.shape.as_ref().is_some_and(|shape| c.new.1 < shape.layout().desc.mips)
                && shown.is_none_or(|base| base > c.new.1);
            // A widened recovery read can supply extra retained pieces
            // while failing to detile any of the requested new levels.
            let requested = level_mask(c.new);
            let no_new = !drop_only && !c.done.iter().any(|bits| bits & requested != 0);
            if gap || (drop_only && shown == Some(c.first)) || no_new {
                r.changes.pop_front();
                continue;
            }
        }
        if confirm && let Some(hosted) = &c.hosted
            && hosted.made().is_none() && !hosted.unmade()
        {
            // A failed slice has already ruled this change out. Do not
            // wait for or initiate allocation on the storage thread.
            if !c.found && let Some(shape) = &c.shape {
                let layout = shape.layout();
                let volume = layout.desc.dimension == bogdy_formats::texture::Dimension::Tex3d;
                if (volume || r.shown_whole)
                    && (c.first >= layout.desc.mips
                        || missing_pieces(shape, c.new, &c.done) != 0)
                {
                    r.changes.pop_front();
                    continue;
                }
            }
            // Keep reads_pending true and this FIFO head exclusively ours
            // while the lock is released. Later changes cannot pass it.
            c.open = 1;
            return Some(Allocation { handle, id: c.id, hosted: hosted.clone(), drop_only });
        }
        let Some(c) = r.changes.pop_front() else { break };
        complete(store, handle, r, c, &mut show);
    }
    None
}

fn missing_pieces(shape: &Shape, new: (u32, u32), done: &[u16]) -> usize {
    let layout = shape.layout();
    let volume = layout.desc.dimension == bogdy_formats::texture::Dimension::Tex3d;
    let slices = if volume { 1 } else { layout.slices };
    missing_in_range(done, (new.0, new.1.min(layout.desc.mips)), slices)
}

/// The change `c` of `handle` is complete: the levels it keeps are copied on
/// the card from the texture the handle shows into its own, which the
/// handle shows from now on, and the drain makes the slots showing the
/// handle again after those copies. Its texture enters the store if it
/// holds every piece of its levels; the texture shown before is let go
/// ([`Store::release`]). A change found in the store shows its texture with
/// no copy (module comment, "Kept textures": the order).
fn complete(
    store: &mut Store,
    handle: u64,
    r: &mut Record,
    c: Change,
    show: impl FnOnce(u64, &Record, u32, Arc<Shape>, Arc<Hosted>, Vec<Op>),
) {
    let (Some(shape), Some(hosted)) = (c.shape, c.hosted) else { return };
    if hosted.unmade() {
        if c.found && let Some(name) = c.name {
            store.release(name, &hosted);
        }
        return;
    }
    if c.found {
        let Some(name) = c.name else { return };
        // The texture it shows already: the change's hold is let go.
        if r.shown.as_ref().is_some_and(|(_, _, h)| Arc::ptr_eq(h, &hosted)) {
            store.release(name, &hosted);
            return;
        }
        show(handle, r, c.first, shape.clone(), hosted.clone(), Vec::new());
        if let (Some(old_name), Some((_, _, old))) = (r.shown_name, &r.shown) {
            store.release(old_name, old);
        }
        r.shown = Some((c.first, shape, hosted));
        (r.shown_name, r.shown_whole, r.shown_hashes) = (Some(name), true, c.found_hashes);
        return;
    }
    let layout = shape.layout();
    let three_d = layout.desc.dimension == bogdy_formats::texture::Dimension::Tex3d;
    let slices = if three_d { 1 } else { layout.slices };
    let missing = missing_pieces(&shape, c.new, &c.done);
    if missing > 0 {
        premise(PLACE, || {
            format!(
                "handle {handle:#x}: {missing} of the (level, slice) pieces of levels {}..{} it brings were in no read \
                 whole: not uploaded",
                c.new.0, c.new.1
            )
        });
    }
    // Whether it will hold every piece of its levels, and their hashes.
    let mut whole = missing == 0;
    let mut hashes = c.hashes;
    let mut copy = None;
    let kept: Vec<u32> = (c.first..layout.desc.mips).filter(|l| !(c.new.0..c.new.1).contains(l)).collect();
    if !kept.is_empty() {
        match &r.shown {
            Some((_, old_shape, old)) => {
                whole &= r.shown_whole;
                let mut subresources = Vec::new();
                let mut lacking = 0;
                let mut bytes = 0;
                for &level in &kept {
                    for slice in 0..slices {
                        match (subresource(old_shape, old, level, slice), subresource(&shape, &hosted, level, slice)) {
                            (Some(from), Some(to)) => {
                                subresources.push((from, to));
                                bytes += footprint(hosted.desc(), to).map_or(0, |f| f.3);
                                if let Some(&h) = r.shown_hashes.as_ref().and_then(|h| h.get(&(level, slice))) {
                                    hashes.insert((level, slice), h);
                                }
                            }
                            _ => lacking += 1,
                        }
                    }
                }
                if lacking > 0 {
                    whole = false;
                    premise(PLACE, || format!("handle {handle:#x}: {lacking} pieces of the levels it keeps are not in its texture"));
                }
                if !subresources.is_empty() {
                    copy = Some((old, subresources, bytes));
                }
            }
            None => {
                whole = false;
                premise(PLACE, || {
                    format!("handle {handle:#x} keeps levels {kept:?} it never held (its first change brought none): not uploaded")
                });
            }
        }
    }
    // The view exposes every array slice. A failed read of one slice
    // must not displace the complete source for later retained copies.
    // Preserve the initial 2D fallback when only some pieces are present.
    if (three_d || r.shown_whole) && (!whole || c.first >= layout.desc.mips) {
        return;
    }
    let mut ops = Vec::new();
    if let Some((old, subresources, bytes)) = copy {
        add(CARD_COPIES, subresources.len() as u64);
        add(CARD_BYTES, bytes);
        ops.push(Op::Copy { from: old.clone(), into: hosted.clone(), subresources });
    }
    show(handle, r, c.first, shape.clone(), hosted.clone(), ops);
    let hashes = kept_check().then(|| Arc::new(hashes));
    let indexed = match c.name {
        Some(name) if whole => store.enter(name, r.key, &hosted, hashes.clone()).then_some(name),
        _ => None,
    };
    if let (Some(old_name), Some((_, _, old))) = (r.shown_name, &r.shown) {
        store.release(old_name, old);
    }
    r.shown = Some((c.first, shape, hosted));
    (r.shown_name, r.shown_whole, r.shown_hashes) = (indexed, whole, hashes);
}

/// `hosted` (of `shape`, from title level `first`) is `handle`'s texture
/// from now on, after `ops`: the registry's entry and the ops under the
/// queue's lock, so a drain takes both or neither (its making of the
/// handle's slots finds the new entry). A texture no drain has sent waits
/// behind the handle's entry until the drain that takes these ops has
/// sent them (`crate::texevents::handle_shows`, `handles_sent`): that drain
/// finds it waiting, as the registry has it before the ops are queued.
fn exchange(handle: u64, r: &Record, first: u32, shape: Arc<Shape>, hosted: Arc<Hosted>, mut ops: Vec<Op>) {
    ops.push(Op::Shows { handle, hosted: hosted.clone() });
    add(EXCHANGED, 1);
    let mut queued = OPS.lock().unwrap_or_else(|e| e.into_inner());
    crate::texevents::handle_shows(handle, r.key, first, shape, hosted);
    queued.extend(ops);
}

/// A plain image of a texture's level ([`cpu_image`]: level 0;
/// [`level_image`]: the level asked for): tight rows (of blocks for a
/// block-compressed format), slices in order.
#[derive(Clone, Debug)]
pub struct CpuImage {
    pub bytes: std::sync::Arc<[u8]>,
    /// The level's width and height in texels, and its depth (a volume's)
    /// or slices.
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    /// The bytes of one row (of blocks) in `bytes`, and the rows of a slice.
    pub row_bytes: u32,
    pub rows: u32,
}

/// The plain image of level 0 kept for a handle handed out with
/// [`Range::cpu_read`]; none while level 0 has not been detiled for it.
pub fn cpu_image(handle: u64) -> Option<CpuImage> {
    with_mips_read(|m| match m.map_or(Err(UNKNOWN), |m| mip_record_ref(m, handle)) {
        Ok(r) => r.cpu_image.clone(),
        Err(kind) => {
            premise(kind, || format!("cpu_image({handle:#x})"));
            None
        }
    })
}

// ---------------------------------------------------------------------------
// Kept textures (module comment).

/// Frames after a drop when its bytes are taken to be free space of the
/// heaps by the allocator's own count: the slots that showed the texture keep it for up to
/// `crate::texevents`' two frames of linger, and its memory goes when the
/// submissions running at the drop have finished (`crate::host::retire`).
const GOING_FRAMES: u64 = 3;

/// A texture of the store.
struct Stored {
    hosted: Arc<Hosted>,
    /// The description it is of: a name found with another is not taken.
    key: [u32; 14],
    /// The handles that show it and the open changes that took it; none:
    /// kept, at `since` in [`Store::kept`], of `bytes`.
    users: u32,
    since: u64,
    bytes: u64,
    /// The frame it was last kept at (V2.2 #168, [`KeepRecent`]).
    kept_frame: u64,
    /// V2.6 ([`KeepHot`]): the times it was taken back from the kept side
    /// while in the store ([`KEPT_REUSED`] by texture).
    reuses: u32,
    /// With [`kept_check`]: its pieces' hashes.
    hashes: Option<Arc<Hashes>>,
    /// V3.0 (T8, `crate::core3::residency`): when it was last kept, by the
    /// core's clock (`crate::core3::now_ms`); 0 with the core off.
    kept_ms: u64,
}

/// Every complete mip texture on the card by its name (module comment,
/// "Kept textures"). Under the handles' lock.
#[derive(Default)]
struct Store {
    by_name: HashMap<Name, Stored>,
    /// The kept side, least recently kept first: by when, the name.
    kept: BTreeMap<u64, Name>,
    tick: u64,
    kept_bytes: u64,
    /// Bytes dropped that the system may count still: submissions started
    /// and the frame at the drop, the bytes.
    going: VecDeque<(u64, u64, u64)>,
    /// The frame of the last look at the card's memory ([`Store::trim`]).
    looked: Option<u64>,
    /// The kept-side ceiling at that look (zero without a budget).
    limit: u64,
    /// VIctory Bogdy V2.1 VRAM guard (`crate::cardmem::guard_on`, AMD by default): the use
    /// went over its enter line and has not come under its leave line.
    guarding: bool,
    /// V2.2 (#168): recent kept textures and a floor are held back from the
    /// trims ([`KeepRecent`]); none: as before.
    keep: Option<KeepRecent>,
    /// The use is at the hard line ([`KeepRecent::emergency_pct`]) or no
    /// budget is reported: nothing is held back.
    emergency: bool,
    /// V2.6 ([`KeepHot`]): the bytes the V2.2 hold would hold.
    held_bytes: HeldBytes,
    /// V2.6 ([`KeepHot`] with steps): the guard's ceiling of the kept side
    /// while it acts ([`guard_ceiling`]), and the frame it last moved at.
    guard_ceiling: Option<u64>,
    guard_moved: u64,
    /// V2.6 ([`KeepHot`] steps): the frame and time since when the guard
    /// acts with the use over its enter line at every look ([`GUARD_OVER_FRAMES`]).
    guard_over: Option<(u64, std::time::Instant)>,
    /// V2.7 ([`Ghosts`], `BOGDY_AMD_KEPT_GHOSTS`): the names the kept side
    /// dropped lately; empty with the switch off.
    ghosts: Ghosts,
    /// V3.0 B/C (audit 3, [`Store::trim_v3`]): bytes given up past the hard
    /// limit with nothing protected in the frame of [`Store::looked`].
    forced_this_frame: u64,
}

impl Store {
    /// The texture of `name` for a change of a handle of description `key`
    /// (texinfo `texinfo`, for the premise), now one of its users, with its
    /// hashes; none: not on the card (counted).
    fn find(&mut self, name: Name, key: &[u32; 14], texinfo: usize) -> Option<(Arc<Hosted>, Option<Arc<Hashes>>)> {
        let Some(s) = self.by_name.get_mut(&name) else {
            KEPT_MISSED.fetch_add(1, Relaxed);
            add(NOT_FOUND, 1);
            return None;
        };
        if s.key != *key {
            let other = s.key;
            premise(KEPT_OTHER_DESC, || {
                format!("{name:?} (texinfo {texinfo:#x}) asked for with description {key:x?}; the store's is of {other:x?}")
            });
            add(NOT_FOUND, 1);
            return None;
        }
        if s.hosted.unmade() {
            add(NOT_FOUND, 1);
            return None;
        }
        if s.users == 0 {
            self.kept.remove(&s.since);
            self.kept_bytes = self.kept_bytes.saturating_sub(s.bytes);
            add(FROM_KEPT, 1);
            KEPT_REUSED.fetch_add(1, Relaxed);
            if keep_hot().is_some() {
                // Taken back: no longer held by the V2.2 rule either.
                self.held_bytes.taken(s.kept_frame, s.bytes);
                if s.since >= HOT_BIT {
                    KEPT_HOT_REUSED.fetch_add(1, Relaxed);
                }
            }
            s.reuses = s.reuses.saturating_add(1);
        } else {
            add(FROM_SHOWN, 1);
        }
        s.users += 1;
        Some((s.hosted.clone(), s.hashes.clone()))
    }

    /// `hosted`, a complete texture of `name` that a handle shows from now
    /// on, made by a change that was not found: the store's, with that
    /// handle its user, unless a texture of the name has users already (it
    /// was read again while another was on its way: shown, not indexed). A
    /// kept one of the name is dropped for it.
    fn enter(&mut self, name: Name, key: [u32; 14], hosted: &Arc<Hosted>, hashes: Option<Arc<Hashes>>) -> bool {
        if let Some(s) = self.by_name.get(&name) {
            if s.users > 0 {
                add(NOT_INDEXED, 1);
                return false;
            }
            self.kept.remove(&s.since);
            self.kept_bytes = self.kept_bytes.saturating_sub(s.bytes);
            if keep_hot().is_some() {
                self.held_bytes.taken(s.kept_frame, s.bytes);
            }
            add(SUPERSEDED, 1);
        }
        // V2.7 ([`Ghosts`]): read again after the kept side dropped it: kept on
        // the hot side when it is kept next, as one taken back is. Off: 0.
        let reuses = u32::from(self.ghosts.returned(name));
        self.by_name.insert(
            name,
            Stored { hosted: hosted.clone(), key, users: 1, since: 0, bytes: 0, kept_frame: 0, reuses, hashes, kept_ms: 0 },
        );
        true
    }

    /// One user of `name`'s texture `hosted` lets it go (a handle released,
    /// another texture shown in its place, a found change discarded). With
    /// none left it is kept, if the host made it; else it leaves the store.
    fn release(&mut self, name: Name, hosted: &Arc<Hosted>) {
        let Some(s) = self.by_name.get_mut(&name).filter(|s| Arc::ptr_eq(&s.hosted, hosted)) else { return };
        s.users = s.users.saturating_sub(1);
        if s.users > 0 {
            return;
        }
        let Some(bytes) = s.hosted.bytes() else {
            self.by_name.remove(&name);
            return;
        };
        self.tick += 1;
        let frame = crate::frame::current();
        // V2.6 ([`KeepHot`]): a texture taken back before is kept on the hot
        // side of the keys, dropped after the others.
        // V3.0 (T8): with the core on, the kept side is in plain order of
        // keeping (least recently used first); the reuses weigh in the core's pick.
        let v3 = crate::core3::on();
        let hot = !v3 && keep_hot().is_some();
        let since = if hot && s.reuses > 0 { self.tick | HOT_BIT } else { self.tick };
        (s.since, s.bytes, s.kept_frame) = (since, bytes, frame);
        if v3 {
            s.kept_ms = crate::core3::now_ms();
        }
        self.kept.insert(since, name);
        self.kept_bytes += bytes;
        if hot {
            self.held_bytes.kept(frame, bytes);
        }
        add(KEPT_ENTERED, 1);
        self.trim();
    }

    /// VIctory Bogdy V2.1 VRAM guard (`crate::cardmem::guard_step`): while it
    /// acts, the kept side's ceiling is at most `GUARD_FLOOR`. Logs each
    /// event once (entry and leave).
    /// V2.6: with [`KeepHot`]'s steps the ceiling goes down by steps
    /// ([`guard_ceiling`]) instead of to `GUARD_FLOOR` at once, within
    /// three limits: only with a budget of [`KEEP_DEFAULT_BUDGET`] or more
    /// (else at once, as V2.5); never over `GUARD_FLOOR` plus the room left
    /// to [`GUARD_HARD_PCT`] ([`guard_room`]); at `GUARD_FLOOR` once the use
    /// has stayed over the enter line [`GUARD_OVER_FRAMES`] frames or
    /// [`GUARD_OVER_TIME`] in a row.
    fn guard(&mut self, used: u64, budget: u64, frame: u64) {
        let steps = keep_hot().is_some_and(|h| h.steps);
        // 3.1 Deluxe `BOGDY_VRAM_GUARD_ROOM` (off: 0, as V3.1).
        let room = if crate::cardmem::guard_room_on() && budget >= KEEP_DEFAULT_BUDGET {
            crate::cardmem::texture_heap_room()
        } else {
            0
        };
        self.guard_less(used, room, budget, frame, std::time::Instant::now(), steps);
    }

    /// [`Store::guard_less`] with no room given, as V3.1.
    #[cfg(test)]
    fn guard_with(&mut self, used: u64, budget: u64, frame: u64, now: std::time::Instant, asked_steps: bool) {
        self.guard_less(used, 0, budget, frame, now, asked_steps);
    }

    /// [`Store::guard`] with the time and [`KeepHot`]'s steps given, and the
    /// free `room` of the texture heaps that is not to count as used
    /// (`crate::cardmem::guard_decides`; 0: the raw use decides, as V3.1).
    /// The room left to the hard line goes by the raw use either way.
    fn guard_less(&mut self, used: u64, room: u64, budget: u64, frame: u64, now: std::time::Instant, asked_steps: bool) {
        let floor = crate::cardmem::GUARD_FLOOR;
        let decides = crate::cardmem::guard_decides(self.guarding, used, room, budget, GUARD_HARD_PCT);
        let (active, entered) = crate::cardmem::guard_step(self.guarding, decides, budget);
        if room != 0 && !active && crate::cardmem::guard_step(false, used, budget).0 {
            crate::cardmem::GUARD_SPARED.fetch_add(1, Relaxed);
        }
        let pct = u128::from(decides) * 100 / u128::from(budget.max(1));
        let shares = guard_shares(used, decides, room, budget);
        // Under a 12 GiB budget (cards of 12 GB or less, not measured) there
        // is no room for the steps: at once, as V2.5.
        let steps = asked_steps && budget >= KEEP_DEFAULT_BUDGET;
        let over = active && pct > u128::from(crate::cardmem::GUARD_ENTER_PCT);
        if over {
            self.guard_over.get_or_insert((frame, now));
        } else {
            self.guard_over = None;
        }
        let over_long = self.guard_over.is_some_and(|(f, t)| {
            frame.saturating_sub(f) > GUARD_OVER_FRAMES || now.saturating_duration_since(t) >= GUARD_OVER_TIME
        });
        let ceiling = if active && steps {
            let prev = self.guard_ceiling.filter(|_| !entered);
            let due = frame.saturating_sub(self.guard_moved) >= GUARD_STEP_FRAMES;
            let stepped =
                if over_long { floor } else { guard_ceiling(prev, self.kept_bytes.min(self.limit), pct as u64, due) };
            if prev != Some(stepped) {
                self.guard_moved = frame;
                if let Some(p) = prev {
                    GUARD_STEPS.fetch_add(1, Relaxed);
                    if over_long && p > floor {
                        tracing::info!(
                            "card memory: VRAM guard: {} of {} MB budget{shares}, over {}% for {GUARD_OVER_FRAMES} frames or \
                             {} s: kept mip textures {} MB -> at most {} MB (BOGDY_TEX_KEEP_HOT)",
                            used >> 20,
                            budget >> 20,
                            crate::cardmem::GUARD_ENTER_PCT,
                            GUARD_OVER_TIME.as_secs(),
                            self.kept_bytes >> 20,
                            floor >> 20,
                        );
                    }
                }
            }
            // The room left to the hard line trims the ceiling without being
            // a step (the steps' clock is not reset by it); never up.
            let ceiling = stepped.min(guard_room(used, budget));
            self.guard_ceiling = Some(ceiling);
            ceiling
        } else {
            self.guard_ceiling = None;
            floor
        };
        if entered {
            let n = crate::cardmem::GUARD_EVENTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
            let by_steps = if steps {
                format!(
                    ", by steps of a quarter every {GUARD_STEP_FRAMES} frames down to {} MB while over {}%, never over \
                     the room left to {GUARD_HARD_PCT}% (at once from {GUARD_HARD_PCT}% or after {GUARD_OVER_FRAMES} \
                     frames or {} s over {}%; BOGDY_TEX_KEEP_HOT)",
                    floor >> 20,
                    crate::cardmem::GUARD_ENTER_PCT,
                    GUARD_OVER_TIME.as_secs(),
                    crate::cardmem::GUARD_ENTER_PCT,
                )
            } else if asked_steps {
                format!(
                    " (budget under {} GiB: at once, BOGDY_TEX_KEEP_HOT steps only from there)",
                    KEEP_DEFAULT_BUDGET >> 30
                )
            } else {
                String::new()
            };
            tracing::warn!(
                "card memory: VRAM guard #{n}: {} of {} MB budget{shares} ({}%, over {}%; free in the texture heaps {} MB, in the \
                 buffer heaps {} MB): kept mip textures {} MB -> at most {} MB{by_steps} (BOGDY_VRAM_GUARD=0: off)",
                used >> 20,
                budget >> 20,
                pct,
                crate::cardmem::GUARD_ENTER_PCT,
                crate::cardmem::texture_heap_room() >> 20,
                crate::hostmem::buffer_heaps_free_on_card() >> 20,
                self.kept_bytes >> 20,
                ceiling >> 20,
            );
        } else if self.guarding && !active {
            tracing::info!(
                "card memory: VRAM guard: {} of {} MB budget{shares}, under {}%: kept mip textures may grow again",
                used >> 20,
                budget >> 20,
                crate::cardmem::GUARD_LEAVE_PCT,
            );
        }
        self.guarding = active;
        if active {
            self.limit = self.limit.min(ceiling);
            // Over the guard's line nothing is held for being recent, and no
            // more than the guard's own floor (or step) is held.
            self.keep = self.keep.map(|k| k.guarded_to(ceiling));
        }
    }
    /// Drops kept textures, least recently kept first, until the host
    /// textures' heaps have the free space the card's budget asks for
    /// (module comment, "The limit"; the bytes dropped whose textures may
    /// not have gone yet count as free). With no budget reported, nothing
    /// is kept. The card is queried once a frame. The ceiling is enforced
    /// at every keep because a frame can release tens of textures.
    fn trim(&mut self) {
        if crate::core3::on() {
            self.trim_v3();
            return;
        }
        if self.kept.is_empty() {
            // (V3.0: nothing to drop for what did not fit; not owed later.)
            if GROW_DEBT.load(Relaxed) != 0 {
                GROW_DEBT.store(0, Relaxed);
            }
            return;
        }
        let frame = crate::frame::current();
        if self.looked == Some(frame) {
            self.trim_to_limit(frame);
            return;
        }
        self.looked = Some(frame);
        let finished = crate::host::finished();
        self.going.retain(|&(started, at, _)| finished < started || frame < at + GOING_FRAMES);
        let Some(f) = crate::cardmem::figures() else {
            premise(KEPT_NO_BUDGET, || "the system reports no budget for the card's memory: nothing is kept".into());
            self.limit = 0;
            self.emergency = true;
            self.trim_to_limit(frame);
            return;
        };
        self.limit = kept_limit(f.target(), kept_cap());
        self.keep = keep_recent().filter(|k| f.budget >= k.min_budget);
        self.emergency = self.keep.is_some_and(|k| k.emergency(f.used, f.budget));
        if crate::cardmem::guard_on() {
            self.guard(f.used, f.budget, frame);
        }
        // V2.6 8 GB ladder step 1 (`crate::ladder`): from 88% the guard's
        // floor applies before the guard itself (90%). Recomputed each frame,
        // so it lifts as soon as the ladder steps back down.
        let level = crate::ladder::level();
        self.limit = crate::ladder::kept_limit_at(self.limit, level);
        if crate::ladder::releases_optional(level) {
            self.keep = self.keep.map(KeepRecent::guarded);
        }
        // 3.1 Deluxe `BOGDY_MEMORY_RETREAT` (off: never): its last step.
        let (limit, retreating) = crate::cardmem::growth::kept_limit(self.limit);
        self.limit = limit;
        if retreating {
            self.keep = self.keep.map(KeepRecent::guarded);
        }
        self.trim_to_limit(frame);
        // V3.0 (T1, `BOGDY_TRIM_REACTIVE`): kept textures are dropped only
        // for streamed textures that did not fit (a heap made past the
        // target for them), not for a reserve held free ahead.
        if trim_reactive() {
            let debt = GROW_DEBT.swap(0, Relaxed).min(REACTIVE_MOST);
            if debt != 0 {
                let dropped = self.drop_for(frame, debt);
                count_reactive(dropped, debt);
            }
            return;
        }
        let going: u64 = self.going.iter().map(|g| g.2).sum();
        // V2.7: `BOGDY_AMD_TRIM_RESERVE_MB` may bound the reserve (unset: the
        // reserve as before, `Figures::reserve`).
        let asked = f.trim_asked();
        if asked == 0 {
            return;
        }
        let Some([heaps, taken]) = crate::texheap::bytes() else { return };
        let mut free = heaps.saturating_sub(taken) + going;
        RESERVE_TRIM[RESERVE_ASKED].fetch_add(1, Relaxed);
        while free < asked {
            let Some(bytes) = self.drop_unheld(frame) else { break };
            free += bytes;
            RESERVE_TRIM[RESERVE_DROPPED].fetch_add(1, Relaxed);
            RESERVE_TRIM[RESERVE_DROPPED_BYTES].fetch_add(bytes, Relaxed);
        }
        if free < asked {
            RESERVE_TRIM[RESERVE_UNMET].fetch_add(1, Relaxed);
        }
    }

    /// V3.0 (T1): kept textures dropped (as [`Store::drop_unheld`], the
    /// hold's rules kept) until `bytes` are freed in the texture heaps for
    /// what did not fit, or nothing more may go: the bytes freed.
    fn drop_for(&mut self, frame: u64, bytes: u64) -> u64 {
        let mut freed = 0u64;
        while freed < bytes {
            let Some(b) = self.drop_unheld(frame) else { break };
            freed += b;
        }
        freed
    }

    /// V3.0 (T8, `BOGDY_CORE_V3`): [`Store::trim`] by the core's rule
    /// (`crate::core3::residency`) in place of the ceiling, the reserve, the
    /// guard, the hold, the hot order and the ladder: one size (what the soft
    /// limit leaves, looked at once a frame and kept at every keep), room
    /// asked by a texture that did not fit and trims asked by the system,
    /// given up by idle time and reuse; nothing recent is given up unless the
    /// card is past its hard limit.
    fn trim_v3(&mut self) {
        use crate::core3::residency::{self, COUNTS};
        let frame = crate::frame::current();
        if self.looked != Some(frame) {
            self.looked = Some(frame);
            self.forced_this_frame = 0;
            let finished = crate::host::finished();
            self.going.retain(|&(started, at, _)| finished < started || frame < at + GOING_FRAMES);
            match crate::cardmem::figures() {
                Some(f) => {
                    let l = f.core_limits();
                    // Audit B/C 3: what was let go and may still be counted is
                    // not owed again (the use falls only once it has left).
                    let going: u64 = self.going.iter().map(|g| g.2).sum();
                    let used = f.used.saturating_sub(going);
                    // (3.1 Deluxe `BOGDY_MEMORY_RETREAT`, off: the core's own size.)
                    self.limit = crate::cardmem::growth::kept_limit(crate::core3::budget::cache_cap(used, self.kept_bytes, l)).0;
                    self.emergency = used > l.hard;
                }
                None => {
                    premise(KEPT_NO_BUDGET, || "the system reports no budget for the card's memory: nothing is kept".into());
                    (self.limit, self.emergency) = (0, true);
                }
            }
        }
        // Taken even with nothing kept: an ask is about now, not later.
        let asked = residency::take_room().saturating_add(crate::core3::budget::take_trim());
        let cold = crate::core3::osmem::take_cold_sweep();
        if self.kept.is_empty() {
            return;
        }
        let now = crate::core3::now_ms();
        if cold {
            // A periodic trim of the system's: every texture idle for the cold time goes.
            let by_name = &self.by_name;
            let old: Vec<u64> = self
                .kept
                .iter()
                .filter(|(_, n)| by_name.get(n).is_none_or(|s| now.saturating_sub(s.kept_ms) >= residency::COLD_MS))
                .map(|(&since, _)| since)
                .collect();
            for since in old {
                if let Some(name) = self.kept.remove(&since)
                    && let Some(bytes) = self.drop_named(frame, name)
                {
                    COUNTS[residency::DROP_COLD].fetch_add(1, Relaxed);
                    COUNTS[residency::DROP_BYTES].fetch_add(bytes, Relaxed);
                }
            }
        }
        let mut need = residency::need(self.kept_bytes, self.limit, asked, self.emergency);
        while need.any() && !self.kept.is_empty() {
            let by_name = &self.by_name;
            let cands = self.kept.values().map(|n| {
                by_name.get(n).map_or(residency::Cand { idle_ms: u64::MAX, reuses: 0 }, |s| residency::Cand {
                    idle_ms: now.saturating_sub(s.kept_ms),
                    reuses: s.reuses,
                })
            });
            // Audit B/C 3: recent textures only up to the frame's cap past the hard limit.
            let force = residency::may_force(need.emergency, self.forced_this_frame);
            let Some(i) = residency::pick(cands, force) else {
                COUNTS[residency::PROTECTED_STOPS].fetch_add(1, Relaxed);
                break;
            };
            let Some(&since) = self.kept.keys().nth(i) else { break };
            let idle = self.kept.get(&since).and_then(|n| self.by_name.get(n)).map_or(u64::MAX, |s| now.saturating_sub(s.kept_ms));
            let Some(name) = self.kept.remove(&since) else { break };
            let Some(bytes) = self.drop_named(frame, name) else { continue };
            let why = if idle >= residency::COLD_MS {
                residency::DROP_COLD
            } else if need.over_cap > 0 {
                residency::DROP_CAP
            } else {
                residency::DROP_ASKED
            };
            COUNTS[why].fetch_add(1, Relaxed);
            if force && idle < residency::PROTECT_MS {
                // A protected texture given up: counted against the frame's cap.
                COUNTS[residency::DROP_EMERGENCY].fetch_add(1, Relaxed);
                self.forced_this_frame = self.forced_this_frame.saturating_add(bytes);
            }
            COUNTS[residency::DROP_BYTES].fetch_add(bytes, Relaxed);
            need.gave(bytes);
        }
    }

    fn trim_to_limit(&mut self, frame: u64) {
        while self.limit == 0 || self.kept_bytes > self.limit {
            if self.drop_unheld(frame).is_none() {
                break;
            }
        }
    }

    /// [`Store::drop_oldest`] unless the hold ([`KeepRecent`]) keeps the
    /// oldest kept texture (counted as a stop).
    fn drop_unheld(&mut self, frame: u64) -> Option<u64> {
        if let Some(hot) = keep_hot() {
            return self.drop_coldest(frame, hot);
        }
        if let Some(k) = self.keep.filter(|_| !self.emergency) {
            let oldest = self.kept.first_key_value().and_then(|(_, n)| self.by_name.get(n)).map(|s| s.kept_frame);
            if oldest.is_some_and(|at| k.holds(frame, at, self.kept_bytes)) {
                KEPT_HELD_STOPS.fetch_add(1, Relaxed);
                return None;
            }
        }
        self.drop_oldest(frame)
    }

    /// The least recently kept texture leaves the store (counted): its
    /// bytes, none with nothing kept.
    /// The kept textures `which` picks leave the store (counted, as
    /// [`Store::drop_oldest`]'s): how many.
    /// (upstream PR #5691: heap compaction.)
    fn drop_where(&mut self, frame: u64, which: impl Fn(&Stored) -> bool) -> u64 {
        // V2.3: a compaction does not drop what was kept a moment ago either
        // ([`KeepRecent`]); those heaps are emptied later.
        let keep = self.keep.filter(|_| !self.emergency);
        // V3.0 (T8): with the core on, what was kept in the core's protection
        // time is not dropped by a compaction either (unless past the hard limit).
        let v3_now = (crate::core3::on() && !self.emergency).then(crate::core3::now_ms);
        let picked: Vec<u64> = self
            .kept
            .iter()
            .filter(|(_, name)| {
                self.by_name.get(name).is_some_and(|s| {
                    !keep.is_some_and(|k| k.recent(frame, s.kept_frame))
                        && !v3_now.is_some_and(|now| now.saturating_sub(s.kept_ms) < crate::core3::residency::PROTECT_MS)
                        && which(s)
                })
            })
            .map(|(&since, _)| since)
            .collect();
        let mut dropped = 0;
        for since in picked {
            if let Some(name) = self.kept.remove(&since) {
                self.drop_named(frame, name);
                dropped += 1;
            }
        }
        dropped
    }

    fn drop_oldest(&mut self, frame: u64) -> Option<u64> {
        let (_, name) = self.kept.pop_first()?;
        self.drop_named(frame, name)
    }

    /// V2.6 ([`KeepHot`]): [`Store::drop_unheld`] with the hot order. The
    /// hold keeps as many bytes as the V2.2 rule would ([`HeldBytes`]: the
    /// floor, or what was kept in its last seconds), but not the same
    /// textures: one never taken back goes before one taken back
    /// ([`victim`]). A recent texture dropped while the hold acts goes in
    /// place of a taken-back one that rule would have dropped, so its bytes
    /// stay counted as held until they are as old as the hold's seconds.
    fn drop_coldest(&mut self, frame: u64, hot: KeepHot) -> Option<u64> {
        let keep = self.keep.filter(|_| !self.emergency);
        if let Some(k) = keep {
            let held = k.floor.max(self.held_bytes.within(frame, k.recent_frames));
            if self.kept_bytes <= held {
                KEPT_HELD_STOPS.fetch_add(1, Relaxed);
                return None;
            }
        }
        let recent_frames = keep.map_or(0, |k| k.recent_frames);
        let by_name = &self.by_name;
        let (since, recent) = victim(&self.kept, |n| by_name.get(n).map(|s| s.kept_frame), frame, recent_frames, hot.frames)?;
        let name = self.kept.remove(&since)?;
        if since >= HOT_BIT {
            KEPT_HOT_DROPPED.fetch_add(1, Relaxed);
        } else if recent {
            KEPT_DROPPED_FOR_HOT.fetch_add(1, Relaxed);
        }
        self.drop_named_held(frame, name, recent)
    }

    /// Kept texture `name`, out of [`Store::kept`] already, leaves the store
    /// (counted): its bytes.
    /// (upstream PR #5691: heap compaction.)
    fn drop_named(&mut self, frame: u64, name: Name) -> Option<u64> {
        self.drop_named_held(frame, name, false)
    }

    /// [`Store::drop_named`]; `still_held`: its bytes stay in
    /// [`Store::held_bytes`] ([`Store::drop_coldest`]).
    fn drop_named_held(&mut self, frame: u64, name: Name, still_held: bool) -> Option<u64> {
        let s = self.by_name.remove(&name)?;
        if !still_held && keep_hot().is_some() {
            self.held_bytes.taken(s.kept_frame, s.bytes);
        }
        // V2.7 ([`Ghosts`]): remembered while the switch is on; nothing with it off.
        // V3.0 (T8): always with the core on (a texture read again after a drop is
        // kept longest next time, and the reads again are counted).
        self.ghosts.dropped(name, if crate::core3::on() { GHOSTS_DEFAULT } else { kept_ghosts() });
        self.kept_bytes = self.kept_bytes.saturating_sub(s.bytes);
        // (V2.7: with `BOGDY_RETIRE_HOLD` on the texture goes that many submissions later;
        // 0 with it off, as V2.6.)
        self.going.push_back((crate::host::started() + crate::host::retire_hold_now(), frame, s.bytes));
        KEPT_GONE.fetch_add(1, Relaxed);
        add(DROPPED, 1);
        add(DROPPED_BYTES, s.bytes);
        crate::cardmem::add(crate::cardmem::KEPT_DROPPED, 1);
        crate::cardmem::add(crate::cardmem::KEPT_DROPPED_BYTES, s.bytes);
        Some(s.bytes)
    }
}

/// An explicit launch limit takes precedence over the target-based ceiling.
fn kept_limit(target: u64, cap: Option<u64>) -> u64 {
    cap.unwrap_or_else(|| (target / 24).clamp(128 << 20, 512 << 20))
}

/// `BOGDY_KEPT_MIPS_MB=<n>`: an optional override of [`kept_limit`], in MiB.
fn kept_cap() -> Option<u64> {
    static CAP: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    *CAP.get_or_init(|| {
        std::env::var("BOGDY_KEPT_MIPS_MB")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .and_then(|mb| mb.checked_shl(20))
    })
}

/// Trims stopped by [`KeepRecent`] since the last line.
static KEPT_HELD_STOPS: AtomicU64 = AtomicU64::new(0);

/// V2.3: since the start, in every build (the card memory summary line):
/// textures taken back from the kept side, names not on the card (read and
/// decoded again, or new), and kept textures dropped. A drive with late
/// textures shows `missed` and `gone` rising together.
static KEPT_REUSED: AtomicU64 = AtomicU64::new(0);
static KEPT_MISSED: AtomicU64 = AtomicU64::new(0);
static KEPT_GONE: AtomicU64 = AtomicU64::new(0);

/// V3.0 (T8): kept textures read again after a drop (`Ghosts`), since the start.
pub(crate) fn rereads() -> u64 {
    GHOSTS_RETURNED.load(Relaxed)
}

/// [`KEPT_REUSED`], [`KEPT_MISSED`], [`KEPT_GONE`], [`KEPT_HELD_STOPS`].
pub(crate) fn kept_counts() -> [u64; 4] {
    [&KEPT_REUSED, &KEPT_MISSED, &KEPT_GONE, &KEPT_HELD_STOPS].map(|c| c.load(Relaxed))
}

/// V2.7, since the start, in every build (the closing line,
/// `crate::exitreport`): the looks at which [`Store::trim`] asked free space
/// of the textures' heaps for the reserve (`Figures::trim_asked` over 0 with
/// kept textures), those it left short of it after dropping all it could,
/// and the kept textures it dropped for it and their bytes. A reserve that
/// is never reached shows `unmet` close to `asked`.
static RESERVE_TRIM: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// V3.0 (T1): the bytes of streamed textures placed in a heap made past the
/// card's target since the trim last looked (`crate::texheap::texture`):
/// what did not fit, for which [`Store::trim`] drops kept textures with
/// `BOGDY_TRIM_REACTIVE` on.
static GROW_DEBT: AtomicU64 = AtomicU64::new(0);

/// The most one look drops for what did not fit.
const REACTIVE_MOST: u64 = 1 << 30;

/// V3.0 (T1): a streamed texture of `bytes` did not fit under the card's
/// target and took a heap made past it (`crate::texheap::texture`).
pub(crate) fn grew_past(bytes: u64) {
    GROW_DEBT.fetch_add(bytes, Relaxed);
}

/// V3.0 (T1), since the start (the closing line's): the looks at which the
/// reactive trim dropped for what did not fit, those left short, the kept
/// textures' bytes dropped for it and the bytes that did not fit.
static REACTIVE_TRIM: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

fn count_reactive(dropped: u64, debt: u64) {
    REACTIVE_TRIM[0].fetch_add(1, Relaxed);
    REACTIVE_TRIM[1].fetch_add(u64::from(dropped < debt), Relaxed);
    REACTIVE_TRIM[2].fetch_add(dropped, Relaxed);
    REACTIVE_TRIM[3].fetch_add(debt, Relaxed);
}

/// [`REACTIVE_TRIM`].
pub(crate) fn reactive_trim_counts() -> [u64; 4] {
    std::array::from_fn(|i| REACTIVE_TRIM[i].load(Relaxed))
}

/// The guard's lines' part for the use with `room` left out of it
/// (`BOGDY_VRAM_GUARD_ROOM`): both shares of the budget and which one
/// `decides`; empty with no room left out, as V3.1.
fn guard_shares(used: u64, decides: u64, room: u64, budget: u64) -> String {
    let share = |b: u64| b as f64 * 100.0 / budget.max(1) as f64;
    if room == 0 {
        String::new()
    } else if decides == used {
        format!(" [{:.1}% in use; it decides, whatever is free in the texture heaps]", share(used))
    } else {
        format!(
            " [{:.1}% in use, {:.1}% with the texture heaps' free room left out; the second decides]",
            share(used),
            share(decides)
        )
    }
}

/// V3.0 (T1) `BOGDY_TRIM_REACTIVE` (on unless `0`): the kept textures' trim
/// drops them for streamed textures that did not fit under the target, and
/// no longer to hold a reserve free in the texture heaps (`0`: V2.8's
/// reserve, `crate::cardmem::Figures::trim_asked`). That reserve, a sixteenth
/// of the budget, was out of reach with the use near the target (dropping a
/// kept texture leaves its hole in its heap: the use does not fall), and was
/// 76-96% of the kept textures dropped in the runs of 19-12, read again by
/// the thousands (6,413-33,417 a run) and blurred until they came back. The
/// ceiling of the kept textures (`kept_limit`, `BOGDY_KEPT_MIPS_MB`), their
/// hold and the VRAM guard are the same either way. Audit A #4: on by
/// default only on a card whose budget is above
/// `crate::cardmem::FILLING_TRIO_OVER` (`crate::cardmem::filling_switch`).
pub(crate) fn trim_reactive() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    crate::cardmem::filling_switch(
        "BOGDY_TRIM_REACTIVE",
        &ON,
        (
            "kept textures: dropped only for streamed textures that did not fit under the card's target",
            "kept textures: dropped to hold a reserve free in the texture heaps, as V2.8",
        ),
    )
}

/// [`trim_reactive`]'s rule, with the card's budget `budget` when known.
#[cfg(test)]
fn parse_trim_reactive(raw: Option<&str>, budget: Option<u64>) -> Option<bool> {
    crate::cardmem::filling_switch_on(raw, budget)
}
const RESERVE_ASKED: usize = 0;
const RESERVE_UNMET: usize = 1;
const RESERVE_DROPPED: usize = 2;
const RESERVE_DROPPED_BYTES: usize = 3;

/// [`RESERVE_TRIM`]: looks that asked, looks left short, textures dropped
/// for the reserve and their bytes.
pub(crate) fn reserve_trim_counts() -> [u64; 4] {
    std::array::from_fn(|i| RESERVE_TRIM[i].load(Relaxed))
}

/// V2.7 (AMD card only, off by default, with [`KeepHot`] on):
/// `BOGDY_AMD_KEPT_GHOSTS` (`1`/`on`: [`GHOSTS_DEFAULT`] names; `<n>` from
/// [`GHOSTS_LEAST`] to [`GHOSTS_MOST`]). With the card's use over the target
/// the kept side is held small and a kept texture lasts seconds; one the title
/// asks for again a moment after it was dropped is read and decoded again,
/// and [`KeepHot`] puts it with the textures never taken back, the first to go
/// at the next trim, so the same textures go round. The switch remembers the
/// names of the last textures the kept side dropped (the "ghost" list of the
/// ARC and 2Q caches) and puts one read again after its drop on the hot side
/// when it is kept next, as if it had been taken back ([`victim`]'s order).
/// Only the order of what goes changes: the kept side's ceiling, the hold's
/// bytes and the VRAM guard are as before, a kept texture is one no handle
/// shows, and no texture is drawn at another level. A name is 12 bytes: at
/// most a few MB of the PC's memory.
#[derive(Default)]
struct Ghosts {
    /// A count of drops, the latest of each name kept, by name.
    seq: u64,
    by_name: HashMap<Name, u64>,
    /// Drops in order; an entry whose count is no longer its name's is stale.
    order: VecDeque<(u64, Name)>,
}

impl Ghosts {
    /// `name` left the kept side; `cap`: the most names remembered (0: off,
    /// nothing remembered).
    fn dropped(&mut self, name: Name, cap: usize) {
        if cap == 0 {
            return;
        }
        self.seq += 1;
        self.by_name.insert(name, self.seq);
        self.order.push_back((self.seq, name));
        while self.by_name.len() > cap || self.order.len() > 2 * cap {
            let Some((seq, n)) = self.order.pop_front() else { break };
            if self.by_name.get(&n) == Some(&seq) {
                self.by_name.remove(&n);
            }
        }
    }

    /// Whether `name` is read again after a drop remembered (counted); it is
    /// forgotten then.
    fn returned(&mut self, name: Name) -> bool {
        let back = self.by_name.remove(&name).is_some();
        if back {
            GHOSTS_RETURNED.fetch_add(1, Relaxed);
            GHOSTS_RETURNED_LINE.fetch_add(1, Relaxed);
        }
        back
    }
}

/// [`Ghosts`]' names with `1`/`on`, and the bounds of a number.
const GHOSTS_DEFAULT: usize = 16_384;
const GHOSTS_LEAST: usize = 256;
const GHOSTS_MOST: usize = 65_536;

/// Kept textures read again after a drop [`Ghosts`] remembered: since the
/// start (the closing line) and since the last line every ten seconds.
static GHOSTS_RETURNED: AtomicU64 = AtomicU64::new(0);
static GHOSTS_RETURNED_LINE: AtomicU64 = AtomicU64::new(0);

/// `BOGDY_AMD_KEPT_GHOSTS`' rule: the names remembered on an AMD card with
/// [`KeepHot`] on; 0 (off) unset, `0`/`off`, out of range or anywhere else.
fn parse_kept_ghosts(amd: bool, hot: bool, raw: Option<&str>) -> usize {
    if !amd || !hot {
        return 0;
    }
    match raw.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("1" | "on" | "true" | "yes") => GHOSTS_DEFAULT,
        Some(n) => n.parse::<usize>().ok().filter(|n| (GHOSTS_LEAST..=GHOSTS_MOST).contains(n)).unwrap_or(0),
        None => 0,
    }
}

/// [`Ghosts`]' names for the run; 0: off. Read once.
fn kept_ghosts() -> usize {
    static CAP: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *CAP.get_or_init(|| {
        let raw = bogdy_core::switches::var("BOGDY_AMD_KEPT_GHOSTS");
        let amd = crate::vendor::card_vendor() == Some(crate::vendor::AMD);
        let cap = parse_kept_ghosts(amd, keep_hot().is_some(), raw.as_deref());
        match (cap, raw.as_deref().map(str::trim).filter(|v| !v.is_empty())) {
            (0, Some(value)) if !matches!(value.to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no") => tracing::warn!(
                value,
                "kept mip textures: BOGDY_AMD_KEPT_GHOSTS takes 1/on or {GHOSTS_LEAST} to {GHOSTS_MOST} on an AMD card \
                 with BOGDY_TEX_KEEP_HOT on; the order stays as before"
            ),
            (0, _) => {}
            (cap, _) => tracing::info!(
                cap,
                "kept mip textures: the last {cap} names dropped are remembered, and one read again goes on the hot \
                 side when kept (BOGDY_AMD_KEPT_GHOSTS, opt-in; the kept side's size is unchanged)"
            ),
        }
        cap
    })
}

/// [`Ghosts`]' figures since the start for the closing line
/// (`crate::exitreport`); `None` with the switch off.
pub(crate) fn ghosts_text() -> Option<String> {
    let cap = kept_ghosts();
    (cap != 0).then(|| ghosts_text_of(cap, GHOSTS_RETURNED.load(Relaxed), KEPT_MISSED.load(Relaxed)))
}

fn ghosts_text_of(cap: usize, returned: u64, missed: u64) -> String {
    format!(
        "kept mip textures read again after a drop (BOGDY_AMD_KEPT_GHOSTS={cap}): {returned} of {missed} names not \
         on the card, each put on the hot side when kept"
    )
}

/// The budget from which the hold is on without being asked: 16 GB cards
/// (V2.3; smaller cards have no room to spare for it, and are not measured).
const KEEP_DEFAULT_BUDGET: u64 = 12 << 30;

/// VIctory Bogdy V2.2 (issue #168: on a 16 GB AMD card thousands of kept
/// textures were dropped every few seconds and asked again by the title, so
/// UI atlases and faces loaded late). AMD card only.
/// `BOGDY_TEX_KEEP_RECENT=<seconds>` (`1`/`on`: 10; `0`/`off`: off; unset,
/// V2.3: 10 with a budget of [`KEEP_DEFAULT_BUDGET`] or more, under the VRAM
/// guard's line only): the trims ([`Store::trim`], the guard's ceiling) stop at a
/// kept texture kept less than that ago (60 frames a second), and leave the
/// kept side at `BOGDY_TEX_KEEP_FLOOR_MB` (default 512) at least, unless the
/// use is at 95% of the budget (then as before).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct KeepRecent {
    recent_frames: u64,
    floor: u64,
    emergency_pct: u64,
    /// The hold acts only with a budget at least this.
    min_budget: u64,
}

impl KeepRecent {
    /// The use is at the hard line: nothing is held back.
    fn emergency(&self, used: u64, budget: u64) -> bool {
        u128::from(used) * 100 >= u128::from(budget) * u128::from(self.emergency_pct)
    }

    /// Whether the oldest kept texture (kept at frame `at`) stays, with
    /// `kept_bytes` on the kept side.
    fn holds(&self, frame: u64, at: u64, kept_bytes: u64) -> bool {
        kept_bytes <= self.floor || self.recent(frame, at)
    }

    /// Whether a texture kept at frame `at` was kept a moment ago.
    fn recent(&self, frame: u64, at: u64) -> bool {
        frame.saturating_sub(at) < self.recent_frames
    }

    /// The hold while the VRAM guard acts (the default one only; a player
    /// who asked for the hold keeps it up to [`Self::emergency_pct`]).
    fn guarded(self) -> KeepRecent {
        self.guarded_to(crate::cardmem::GUARD_FLOOR)
    }

    /// [`Self::guarded`] with the guard's ceiling at `ceiling`: above
    /// `GUARD_FLOOR` (a step of [`guard_ceiling`]) the ceiling is held, so
    /// the trims for the budget stop there too; at it, as [`Self::guarded`].
    fn guarded_to(self, ceiling: u64) -> KeepRecent {
        if self.min_budget == 0 {
            return self;
        }
        let floor = if ceiling > crate::cardmem::GUARD_FLOOR {
            ceiling
        } else {
            self.floor.min(crate::cardmem::GUARD_FLOOR)
        };
        KeepRecent { recent_frames: 0, floor, ..self }
    }
}

/// V2.6 ([`KeepHot`]): the keys of [`Store::kept`] at or over this are of
/// textures taken back at least once (hot), under it of the others
/// (cold); each side in the order they were kept.
const HOT_BIT: u64 = 1 << 63;

/// V2.6 ([`KeepHot`]), since the last line: kept textures taken back from
/// the hot side, hot ones dropped, recent cold ones dropped in place of a
/// hot one the V2.2 rule would have dropped, and steps of the guard's
/// ceiling.
static KEPT_HOT_REUSED: AtomicU64 = AtomicU64::new(0);
static KEPT_HOT_DROPPED: AtomicU64 = AtomicU64::new(0);
static KEPT_DROPPED_FOR_HOT: AtomicU64 = AtomicU64::new(0);
static GUARD_STEPS: AtomicU64 = AtomicU64::new(0);

/// VIctory Bogdy V2.6 (AMD card only; on by default, `0` gives V2.5). With a budget
/// 1.5 GB smaller (a driver update) every look at the card was over the
/// target, the trims emptied the kept side down to what was kept in the
/// hold's last seconds, and the textures the title asks for again and
/// again were read and decoded again each time; the VRAM guard then took
/// the kept side from 1365 MB to its floor at once.
/// `BOGDY_TEX_KEEP_HOT`: `1`/`on` (the default on AMD since V2.6, also
/// unset or empty): the trims drop a kept texture never taken back before
/// one taken back (one kept up to 60 s ago), and hold no more bytes than the
/// V2.2 hold ([`HeldBytes`]); the guard steps the kept side down
/// ([`guard_ceiling`]) instead of to its floor at once (still at once from
/// [`GUARD_HARD_PCT`], under a budget of [`KEEP_DEFAULT_BUDGET`] or after
/// [`GUARD_OVER_FRAMES`] over the enter line; never over [`guard_room`],
/// see [`Store::guard`]). `order`: the order only, the guard as before.
/// `<seconds>` (1-600): as `1`, with that long for a taken-back texture.
/// `0`/`off`/`false`/`no`: as V2.5. Any other value: the default.
///
/// It was made opt-in for a while after the V2.6 FINAL build (f34683c9)
/// hung the card on entering the world; the logs do not tie that hang to
/// it (the guard never ran there, two TEST3 runs with it on did not hang,
/// and the crash report names a ray-tracing tile heap this switch does not
/// touch). On by default again on AMD.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct KeepHot {
    /// A texture taken back goes after the cold ones while kept less
    /// than this many frames ago (60 a second).
    frames: u64,
    /// The guard's ceiling goes down by steps.
    steps: bool,
}

/// [`KeepHot`]'s default time for a taken-back texture, in seconds.
const KEEP_HOT_SECS: u64 = 60;

/// [`KeepHot`]'s default (`1`): hot order and guard steps.
const KEEP_HOT_DEFAULT: KeepHot = KeepHot { frames: KEEP_HOT_SECS * 60, steps: true };

fn parse_keep_hot(value: Option<&str>) -> Option<KeepHot> {
    let Some(value) = value else { return Some(KEEP_HOT_DEFAULT) };
    match value.trim().to_ascii_lowercase().as_str() {
        "0" | "off" | "false" | "no" => None,
        "" | "1" | "on" | "true" | "yes" => Some(KEEP_HOT_DEFAULT),
        "order" => Some(KeepHot { steps: false, ..KEEP_HOT_DEFAULT }),
        n => match n.parse::<u64>() {
            Ok(0) => None,
            Ok(s) => Some(KeepHot { frames: s.min(600) * 60, steps: true }),
            // Anything not understood: the default.
            Err(_) => Some(KEEP_HOT_DEFAULT),
        },
    }
}

fn keep_hot() -> Option<KeepHot> {
    static HOT: std::sync::OnceLock<Option<KeepHot>> = std::sync::OnceLock::new();
    *HOT.get_or_init(|| {
        if crate::vendor::card_vendor() != Some(crate::vendor::AMD) {
            return None;
        }
        let value = bogdy_core::switches::var("BOGDY_TEX_KEEP_HOT");
        let h = parse_keep_hot(value.as_deref());
        if let Some(h) = h {
            tracing::info!(
                hot_frames = h.frames,
                guard_steps = h.steps,
                asked = value.is_some(),
                "kept mip textures: the ones taken back are dropped last, holding no more bytes than before \
                 (BOGDY_TEX_KEEP_HOT; on by default, 0 = V2.5)"
            );
        } else {
            tracing::info!("kept mip textures: dropped in the V2.5 order (BOGDY_TEX_KEEP_HOT=0)");
        }
        h
    })
}

/// V2.6 ([`KeepHot`]): the key of the kept texture to drop next, and
/// whether it was kept less than `recent_frames` ago (the hold's). Keys
/// under [`HOT_BIT`] are cold, the rest hot ([`HOT_BIT`]); `kept_at` gives
/// the frame a texture was kept at. In this order: the oldest cold one
/// kept `recent_frames` ago or more, the oldest hot one kept `hot_frames`
/// ago or more, the oldest cold one, the oldest hot one.
fn victim<V>(
    kept: &BTreeMap<u64, V>,
    kept_at: impl Fn(&V) -> Option<u64>,
    frame: u64,
    recent_frames: u64,
    hot_frames: u64,
) -> Option<(u64, bool)> {
    let age = |(since, v): (&u64, &V)| (*since, kept_at(v).map_or(u64::MAX, |at| frame.saturating_sub(at)));
    let cold = kept.range(..HOT_BIT).next().map(age);
    let hot = kept.range(HOT_BIT..).next().map(age);
    let hot_frames = hot_frames.max(recent_frames);
    let (since, age) = match (cold, hot) {
        (Some(c), _) if c.1 >= recent_frames => c,
        (_, Some(h)) if h.1 >= hot_frames => h,
        (Some(c), _) => c,
        (None, Some(h)) => h,
        (None, None) => return None,
    };
    Some((since, age < recent_frames))
}

/// The most frames [`HeldBytes`] remembers (the longest hold of
/// [`KeepRecent`]: 600 s).
const HELD_MOST_FRAMES: u64 = 600 * 60;

/// V2.6 ([`KeepHot`]): the bytes of the kept side the V2.2 hold
/// ([`KeepRecent`]) would hold, by the frame they were kept at. Added when
/// a texture is kept; taken off when it leaves the kept side as it would
/// under that rule (taken back, replaced, dropped), but not when the hot
/// order drops a recent texture in place of a taken-back one.
#[derive(Default)]
struct HeldBytes {
    /// The frame kept at and the bytes, oldest first.
    by_frame: VecDeque<(u64, u64)>,
    total: u64,
    /// The longest hold asked for so far, in frames.
    window: u64,
}

impl HeldBytes {
    fn kept(&mut self, frame: u64, bytes: u64) {
        match self.by_frame.back_mut() {
            Some((at, b)) if *at >= frame => *b += bytes,
            _ => self.by_frame.push_back((frame, bytes)),
        }
        self.total += bytes;
        self.forget_before(frame.saturating_sub(HELD_MOST_FRAMES));
    }

    /// `bytes` kept at `frame` are no longer held (nothing if that frame is
    /// forgotten already).
    fn taken(&mut self, frame: u64, bytes: u64) {
        let i = self.by_frame.partition_point(|&(at, _)| at < frame);
        if let Some((at, b)) = self.by_frame.get_mut(i)
            && *at == frame
        {
            let off = bytes.min(*b);
            *b -= off;
            self.total -= off;
        }
    }

    /// The bytes held of textures kept less than `frames` ago at `frame`.
    fn within(&mut self, frame: u64, frames: u64) -> u64 {
        if frames == 0 {
            return 0;
        }
        self.window = self.window.max(frames).min(HELD_MOST_FRAMES);
        self.forget_before((frame + 1).saturating_sub(self.window));
        if frames >= self.window {
            return self.total;
        }
        let from = (frame + 1).saturating_sub(frames);
        self.by_frame.iter().rev().take_while(|&&(at, _)| at >= from).map(|&(_, b)| b).sum()
    }

    fn forget_before(&mut self, frame: u64) {
        while let Some(&(at, b)) = self.by_frame.front()
            && at < frame
        {
            self.total -= b;
            self.by_frame.pop_front();
        }
    }
}

/// V2.6 ([`KeepHot`] steps): frames between two steps of the guard's
/// ceiling (half a second at 60 a second).
const GUARD_STEP_FRAMES: u64 = 30;
/// The least step of the guard's ceiling.
const GUARD_STEP_LEAST: u64 = 64 << 20;
/// The use, as a share of the budget, from which the guard's ceiling is
/// at its floor at once (as [`KeepRecent::emergency_pct`]).
const GUARD_HARD_PCT: u64 = 95;
/// Looks in a row with the use over the guard's enter line after which the
/// ceiling is at `GUARD_FLOOR` (two seconds at 60 a second; with fewer frames a
/// second [`GUARD_OVER_TIME`] comes first).
const GUARD_OVER_FRAMES: u64 = 120;
/// [`GUARD_OVER_FRAMES`] as a time, for slow frames (the use is high when
/// the frames are slow).
const GUARD_OVER_TIME: std::time::Duration = std::time::Duration::from_secs(2);

/// V2.6 ([`KeepHot`] steps): the most the guard's ceiling may be with `used`
/// of `budget` in use: `GUARD_FLOOR` plus the room left to [`GUARD_HARD_PCT`]
/// (the kept textures above the floor never take more than that room).
fn guard_room(used: u64, budget: u64) -> u64 {
    crate::cardmem::GUARD_FLOOR + (budget / 100 * GUARD_HARD_PCT).saturating_sub(used)
}

/// V2.6 ([`KeepHot`] steps): the kept side's ceiling while the VRAM guard
/// acts. `prev`: the ceiling of the look before (none: the guard enters
/// now, with `kept` bytes kept); `pct`: the use as a share of the budget;
/// `due`: [`GUARD_STEP_FRAMES`] since it last moved. On entry a quarter
/// under `kept`; a quarter less (at least [`GUARD_STEP_LEAST`]) at each
/// due step while the use is still over the guard's enter line; held
/// between its leave and enter lines; at `GUARD_FLOOR` at once from
/// [`GUARD_HARD_PCT`]. Never under `GUARD_FLOOR`, never up.
fn guard_ceiling(prev: Option<u64>, kept: u64, pct: u64, due: bool) -> u64 {
    let floor = crate::cardmem::GUARD_FLOOR;
    let step = |c: u64| c.saturating_sub((c / 4).max(GUARD_STEP_LEAST)).max(floor);
    if pct >= GUARD_HARD_PCT {
        return floor;
    }
    match prev {
        None => step(kept.max(floor)),
        Some(c) if due && pct > crate::cardmem::GUARD_ENTER_PCT => step(c),
        Some(c) => c,
    }
}

fn parse_keep_recent(on: Option<&str>, floor_mb: Option<&str>) -> Option<KeepRecent> {
    let asked = on.map(|v| v.trim().to_ascii_lowercase());
    let min_budget = if asked.is_some() { 0 } else { KEEP_DEFAULT_BUDGET };
    let secs = match asked.as_deref().unwrap_or("on") {
        "" | "0" | "off" | "false" | "no" => return None,
        "1" | "on" | "true" | "yes" => 10,
        n => n.parse::<u64>().ok()?.min(600),
    };
    let floor_mb = floor_mb.and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(512).min(8192);
    Some(KeepRecent { recent_frames: secs * 60, floor: floor_mb << 20, emergency_pct: 95, min_budget })
}

fn keep_recent() -> Option<KeepRecent> {
    static KEEP: std::sync::OnceLock<Option<KeepRecent>> = std::sync::OnceLock::new();
    *KEEP.get_or_init(|| {
        if crate::vendor::card_vendor() != Some(crate::vendor::AMD) {
            return None;
        }
        let k = parse_keep_recent(
            std::env::var("BOGDY_TEX_KEEP_RECENT").ok().as_deref(),
            std::env::var("BOGDY_TEX_KEEP_FLOOR_MB").ok().as_deref(),
        );
        if let Some(k) = k {
            tracing::info!(
                recent_frames = k.recent_frames,
                floor_mb = k.floor >> 20,
                "kept mip textures: recent ones and a floor are held back from the trims (BOGDY_TEX_KEEP_RECENT)"
            );
        }
        k
    })
}

/// The bytes of the kept textures (`crate::hostmem`'s line), read lock-free.
pub(crate) fn kept_bytes() -> u64 {
    KEPT_BYTES.load(Relaxed)
}

/// The store's look at the card's memory once per frame (`Host::mips_send`,
/// upstream #3035): avoids acquiring the global `MIPS` mutex on every split
/// submission within the same frame. Check the pools at most once a frame,
/// and only walk their heaps under memory pressure (upstream PR #5691).
///
/// NOTE: Do NOT call `ID3D12Device1::SetResidencyPriority` on `Hosted::made()`
/// resources — they are placed resources (`CreatePlacedResource` inside D3D12MA
/// heaps), and the D3D12 spec forbids `SetResidencyPriority` on placed resources
/// (triggers `DXGI_ERROR_INVALID_CALL` 0x887A0001 when VRAM crosses threshold).
pub(crate) fn submission() {
    maintenance::submit(crate::frame::current());
}

mod maintenance;

/// Never queue the submission behind a storage worker just to trim the
/// cache (the contention described in MrHumanRebel's BOGDY #947). A split
/// submission can retry this frame. Store::release still enforces the cap
/// on every insertion, and taking the required upload ops is independent.
fn try_trim(mips: &RwLock<Option<Mips>>, last: &AtomicU64, frame: u64) -> bool {
    if last.load(Relaxed) == frame {
        return false;
    }
    let mut guard = match mips.try_write() {
        Ok(guard) => guard,
        Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => return false,
    };
    if last.swap(frame, Relaxed) == frame {
        return false;
    }
    if let Some(m) = guard.as_mut() {
        m.store.trim();
        if std::ptr::eq(mips, &MIPS) {
            sync_kept_bytes(m);
        }
    }
    true
}

// ---------------------------------------------------------------------------
// Compaction. (upstream PR #5691.)
//
// A heap of the host textures' pools goes back to the system only when it is
// empty (`crate::texheap`), and the title's streamed textures come and go a
// few megabytes at a time: after a while of streaming most heaps hold a few
// textures each, and the free space between them is the card's memory held
// for nothing. So while the pools' free space is past their slack
// (`crate::texheap::compaction_wanted`), the textures of the heaps that hold
// least (at most half their size, `crate::texheap::sparse`) are moved into
// the free space of fuller heaps, a few each frame: kept ones
// (`Store::kept`) are dropped, shown ones copied on the card into a texture
// placed there (`crate::texheap::relocate`, never a new heap) which the
// handles showing them show from then on, as a change's texture is (the
// copy and the exchange are one with a change's: [`exchange`],
// `Host::mips_send`). The texture left is retired as any texture a handle
// stops showing: the slots showing it keep it until their lists have
// finished. A heap whose textures are all gone is the allocator's to give
// back.
//
// What is moved: a handle's shown texture once its first drain's copy is
// behind every list (`Hosted::settled`), with no change of the handle open (a
// change copies from the texture shown at its completion), and every user of
// it a handle that shows it (the store's count): an open change of another
// handle that took it from the store would show it later. A loaded handle's
// texture is moved only while no resource object of the layer's holds it
// (`object_asked`: the object has the texture itself) and its upload has
// gone. Textures of several planes are left where they are.
//
// By default, submit places textures under pressure, outside the handles
// lock. BOGDY_COMPACT_TEXTURES=worker tests background placement under the
// same pressure policy. Both publish on submit. 0 disables compaction,
// and always forces fragmentation checks even without pressure.

/// The most bytes and textures moved at one look under VRAM pressure.
const COMPACT_MOST_BYTES: u64 = 32 << 20;
const COMPACT_MOST_TEXTURES: usize = 48;
/// Smaller preventive work slices when VRAM is healthy (under target, level 0),
/// keeping per-frame copy & descriptor-remake bursts off the frame-time tail.
const COMPACT_CALM_BYTES: u64 = 8 << 20;
const COMPACT_CALM_TEXTURES: usize = 12;
/// Sparse heaps per allocator page, and what a heap holds at most to be one
/// (thousandths of its size).
const COMPACT_HEAPS: usize = 64;
const SPARSE_MILLI: u64 = 500;
/// Relocations refused in a look before it ends (no room in fuller heaps).
const COMPACT_MOST_REFUSED: u32 = 4;

/// Since the start: textures moved and their bytes, kept ones dropped from
/// sparse heaps, moves refused.
static COMPACTED: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CompactionMode {
    Off,
    UnderPressure,
    Always,
    Worker,
}

fn compaction_mode(value: Option<&str>) -> CompactionMode {
    match value.map(str::trim) {
        Some("0") => CompactionMode::Off,
        Some(v) if v.eq_ignore_ascii_case("off") => CompactionMode::Off,
        Some("1") => CompactionMode::UnderPressure,
        Some(v) if v.eq_ignore_ascii_case("sync") => CompactionMode::UnderPressure,
        Some(v) if v.eq_ignore_ascii_case("always") => CompactionMode::Always,
        Some(v) if v.eq_ignore_ascii_case("worker") => CompactionMode::Worker,
        _ => CompactionMode::Worker,
    }
}

/// The subresources of a texture of `desc` with one plane; none for a format
/// of several planes (depth with stencil, video).
fn single_plane_subresources(desc: &D3D12_RESOURCE_DESC) -> Option<u32> {
    use windows::Win32::Graphics::Dxgi::Common::*;
    const PLANES: [DXGI_FORMAT; 13] = [
        DXGI_FORMAT_R32G8X24_TYPELESS,
        DXGI_FORMAT_D32_FLOAT_S8X24_UINT,
        DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS,
        DXGI_FORMAT_X32_TYPELESS_G8X24_UINT,
        DXGI_FORMAT_R24G8_TYPELESS,
        DXGI_FORMAT_D24_UNORM_S8_UINT,
        DXGI_FORMAT_R24_UNORM_X8_TYPELESS,
        DXGI_FORMAT_X24_TYPELESS_G8_UINT,
        DXGI_FORMAT_NV12,
        DXGI_FORMAT_P010,
        DXGI_FORMAT_P016,
        DXGI_FORMAT_420_OPAQUE,
        DXGI_FORMAT_NV11,
    ];
    if PLANES.contains(&desc.Format) || desc.SampleDesc.Count != 1 {
        return None;
    }
    let slices = if desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D { 1 } else { u32::from(desc.DepthOrArraySize) };
    Some(u32::from(desc.MipLevels) * slices)
}

fn current_compaction_mode() -> CompactionMode {
    static MODE: OnceLock<CompactionMode> = OnceLock::new();
    *MODE.get_or_init(|| compaction_mode(std::env::var("BOGDY_COMPACT_TEXTURES").ok().as_deref()))
}

// Same-thread supplements to texheap::sparse and texheap::relocate.
// Read immediately after the respective synchronous call. The shim
// returns owned values only, never pointers into its heap table.
unsafe extern "C" {
    fn bogdy_d3d12ma_sparse_stats(pooled: *mut u64, taken: *mut u64, page: *mut u64, revisions: *mut u64, count: u64) -> i32;
    #[cfg(test)]
    fn bogdy_d3d12ma_sparse_page(scan: u64, count: u64, cap: u64) -> u64;
    fn bogdy_d3d12ma_last_refusal() -> u32;
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Pressure {
    level: u32,
    over_target: bool,
    at_budget: bool,
}

struct SparseHeaps {
    ids: Vec<u64>,
    page: usize,
    // Indexed by candidate rank. Changes whenever a piece in that
    // candidate's pool is allocated, moved or actually returned.
    revisions: [u64; COMPACT_HEAPS],
    pressure: Pressure,
}

fn movable_pools(pooled: u64, taken: u64, block: u64, destination_free: u64, over: bool) -> bool {
    destination_free != 0 && crate::texheap::compaction_wanted(pooled, taken, block, over)
}

/// Heap statistics take allocator locks. Check pressure first and sample
/// fragmentation without holding up streaming workers on the handles lock.
fn sparse_heaps() -> Option<SparseHeaps> {
    let always = match current_compaction_mode() {
        CompactionMode::Off => return None,
        CompactionMode::UnderPressure | CompactionMode::Worker => false,
        CompactionMode::Always => true,
    };
    let figures = crate::cardmem::figures().map(|f| (f, crate::cardmem::compaction_threshold(f)));
    let card_over = compaction_pressure(figures, always)?;
    let (ids, free) = crate::texheap::sparse(SPARSE_MILLI, COMPACT_HEAPS)?;
    if ids.is_empty() || free == 0 {
        return None;
    }
    let (mut pooled, mut taken, mut page) = (0, 0, 0);
    let mut revisions = [0; COMPACT_HEAPS];
    // SAFETY: sparse returns at most COMPACT_HEAPS ids. The shim checks
    // its own capacity before copying one revision per returned id.
    let ok = unsafe { bogdy_d3d12ma_sparse_stats(&mut pooled, &mut taken, &mut page, revisions.as_mut_ptr(), ids.len() as u64) };
    if ok == 0 || !movable_pools(pooled, taken, crate::texheap::block(), free, card_over) {
        return None;
    }
    let pressure = Pressure {
        level: crate::cardmem::pressure_level(),
        over_target: card_over,
        at_budget: figures.is_some_and(|(f, _)| f.used >= f.budget),
    };
    Some(SparseHeaps { ids, page: page as usize, revisions, pressure })
}

/// Arkenoz's BOGDY #1008 moves the scan earlier. Only crossing the actual
/// target relaxes the allocator's fragmentation requirement.
fn compaction_pressure(figures: Option<(crate::cardmem::Figures, u64)>, always: bool) -> Option<bool> {
    match figures {
        Some((f, threshold)) if always || f.used > threshold => Some(f.used > f.target()),
        _ if always => Some(false),
        _ => None,
    }
}

/// The compaction since the start (the budget's line, `crate::cardmem`):
/// textures moved, their bytes, kept textures dropped from sparse heaps,
/// moves refused for room.
pub(crate) fn compacted() -> [u64; 4] {
    std::array::from_fn(|i| COMPACTED[i].load(Relaxed))
}

/// Diagnostics builds with `BOGDY_KEPT_CHECK=1` (read once): a change
/// answered from the store is still read and detiled as before, and the
/// hash of each piece it detiles is compared with the hash of what filled
/// the found texture there ([`Stored::hashes`], made at its fill and
/// carried through the card copies of the levels a change keeps). The
/// found texture is the one shown all the same.
fn kept_check() -> bool {
    #[cfg(feature = "diagnostics")]
    {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ON.get_or_init(|| std::env::var_os("BOGDY_KEPT_CHECK").is_some_and(|v| v == "1"))
    }
    #[cfg(not(feature = "diagnostics"))]
    false
}

/// How many differences [`compare`] says, each with its piece.
const DIFFERENCES_SAID: u64 = 8;
static DIFFERENCES: AtomicU64 = AtomicU64::new(0);

/// The pieces a read for the check detiled (`hashes`) against what filled
/// the found texture: counted compared and different, the first few said.
fn compare(check: &Check, handle: u64, hashes: &[((u32, u32), u64)]) {
    for &((level, slice), hash) in hashes {
        let Some(&(expected, kind, shifted)) = check.expected.as_ref().and_then(|e| e.get(&(level, slice))) else {
            add(CHECK_UNCOMPARED, 1);
            continue;
        };
        add(CHECK_COMPARED, 1);
        if expected == hash {
            continue;
        }
        add(CHECK_DIFFERENT, 1);
        let what = || {
            format!(
                "{:?}: level {level} slice {slice} read by handle {handle:#x} ({:?}, shifted {}) differs from what filled \
                 the found texture there (read by a handle {kind:?}, shifted {shifted})",
                check.name, check.kind, check.shifted
            )
        };
        if DIFFERENCES.fetch_add(1, Relaxed) < DIFFERENCES_SAID {
            tracing::debug!("kept mip textures: the check: {}", what());
        }
        premise(KEPT_DIFFERENT, what);
    }
}

// ---------------------------------------------------------------------------
// Loaded handles.

/// A loaded texture at its place (`tex_init_loaded_q`, replaced whole in
/// the front end): what [`hand_out_loaded`] takes.
#[derive(Clone, Copy, Debug)]
pub struct Loaded {
    /// The title's texture object (its address: a name for the
    /// diagnostics).
    pub texture: usize,
    /// The console description as it stands when the title creates the
    /// texture's resource (the level count cut to what its bytes hold).
    pub desc: [u32; 14],
    /// The texture's bytes in title memory, whole there (a resource's
    /// chunks are read before its place), and their size.
    pub memory: usize,
    pub size: u64,
    /// Maximum prefix the title's CPU row reader can address for this width.
    pub row_prefix_len: usize,
}

/// A loaded handle's own part of its record.
struct Loading {
    /// The texture's memory field names the handle ([`field_names`]), and
    /// whether the front end has said so once (before that the handle lives
    /// whatever names it: the title is creating its resource).
    field: bool,
    told: bool,
    /// The layer's resource objects at the handle that live
    /// (`crate::resource` `at_handle`).
    objects: u32,
    /// Original placed bytes (including padding), or a later reconstruction.
    row_prefix: Option<Arc<[u8]>>,
    /// Detect an object published and released during a readback.
    row_epoch: u64,
    /// The source visible to [`level_image`], advanced only by [`sent`].
    readback: Readback<Hosted, Unsent>,
    /// A loaded level reader waits here until the worker publishes its upload.
    landing: Option<Arc<Landing>>,
}

/// Compaction changes `Record::shown` when it queues the copy. A CPU reader
/// can submit its own list before that copy reaches ExecuteCommandLists, so
/// it must hold the last submitted texture until the drain publishes the new one.
enum Readback<T, U> {
    Unavailable,
    Upload(U, Option<Box<[u32]>>),
    Card(Arc<T>, Option<Box<[u32]>>),
}

impl<T, U> Readback<T, U> {
    /// Detile visits each (level, slice) once. Only successful pieces reach
    /// `copies`, each with a distinct ID from the same grid that `plan` uses.
    /// Keep just those IDs after submission for a short placement or a failed
    /// slice. A complete upload needs no extra allocation or scan.
    fn from_upload(upload: U, copies: &[(u32, D3D12_PLACED_SUBRESOURCE_FOOTPRINT)], desc: &D3D12_RESOURCE_DESC) -> Self {
        if copies.is_empty() {
            return Self::Unavailable;
        }
        let (mips, slices) = subresource_grid(desc);
        let partial = (copies.len() != (mips * slices) as usize)
            .then(|| copies.iter().map(|c| c.0).collect());
        Self::Upload(upload, partial)
    }

    /// A CPU image needs every slice of the requested level, whether its
    /// source is upload memory, the original texture or a compacted copy.
    fn for_parts(&self, parts: &[(u32, D3D12_PLACED_SUBRESOURCE_FOOTPRINT)]) -> Result<&Self, u32> {
        if let Self::Upload(_, Some(ids)) | Self::Card(_, Some(ids)) = self
            && let Some(&(sub, _)) = parts.iter().find(|p| !ids.contains(&p.0))
        {
            return Err(sub);
        }
        Ok(self)
    }

    fn submitted(&mut self, shown: &Arc<T>) {
        // A failed detile can still queue Shows. It supplied no readable bytes.
        match self {
            Self::Unavailable => {}
            Self::Upload(_, partial) => *self = Self::Card(shown.clone(), partial.take()),
            Self::Card(source, _) => *source = shown.clone(),
        }
    }

    fn on_card(&self, shown: &Arc<T>) -> bool {
        matches!(self, Self::Card(source, _) if Arc::ptr_eq(source, shown))
    }
}

impl Loading {
    fn invalidate_rows(&mut self) {
        self.row_prefix = None;
        self.row_epoch = self.row_epoch.wrapping_add(1);
    }
}

/// Completion of a queued detile. Readers wait without the handles' lock.
#[derive(Default)]
struct Landing {
    done: Mutex<bool>,
    woke: Condvar,
}

impl Landing {
    fn finish(&self) {
        *self.done.lock().unwrap_or_else(|e| e.into_inner()) = true;
        self.woke.notify_all();
    }

    fn wait(&self) {
        let done = self.done.lock().unwrap_or_else(|e| e.into_inner());
        drop(self.woke.wait_while(done, |done| !*done).unwrap_or_else(|e| e.into_inner()));
    }
}

/// A loaded handle's upload memory, kept until its upload is on the queue.
struct Unsent {
    /// Keeps the memory mapped.
    _buffer: ID3D12Resource,
    /// The mapping's start: the footprints' offsets are from there.
    base: *const u8,
    copies: Vec<(u32, D3D12_PLACED_SUBRESOURCE_FOOTPRINT)>,
}
// SAFETY: the mapping of a live upload buffer the card only reads; bytes are
// immutable after detile and only read while the handles' lock keeps `_buffer`
// alive (drop requires the write lock in `sent()`).
unsafe impl Send for Unsent {}
unsafe impl Sync for Unsent {}

thread_local! {
    /// The loaded textures handed out on this thread since its last place
    /// ended ([`placed_pages`]): handle, memory, bytes.
    static NOTES: std::cell::RefCell<Vec<(u64, usize, usize)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Gives a loaded texture a handle at its place. Its full level set shows at
/// once; a worker detiles a snapshot and queues the upload for a later drain.
/// At the end of the place the title's source pages may be given up, so the
/// worker owns the snapshot. If it cannot be staged, detiling runs inline.
/// The texture rests in shader-read and copy-source states. Never returns 0.
pub fn hand_out_loaded(l: &Loaded) -> u64 {
    let _zone = bogdy_tracy::zone!("mips: a loaded texture handed out");
    add(LOADED_HANDED, 1);
    let key = crate::resource::placed_desc_key(&l.desc);
    let shape = crate::texevents::handle_shape(&key, 0);
    let hosted = shape.as_deref().and_then(Hosted::for_loaded);
    if let Some(ref h) = hosted {
        made_ahead(h);
    }
    let texture = l.texture;
    let bytes: &[u8] = if l.memory == 0 || l.size == 0 {
        &[]
    } else {
        // SAFETY: the title's storage read filled this range before placement.
        unsafe { std::slice::from_raw_parts(l.memory as *const u8, l.size as usize) }
    };
    let prefix_len = l.row_prefix_len.min(bytes.len());
    let row_prefix = (prefix_len != 0).then(|| Arc::from(&bytes[..prefix_len]));
    let range = Range {
        kind: Kind::Whole,
        texinfo: l.texture,
        class: 0,
        desc: l.desc,
        first: 0,
        size: l.size,
        cpu_read: false,
        shifted: false,
        content: None,
    };
    let mut record = Record {
        range,
        key,
        shown: None,
        shown_name: None,
        shown_whole: false,
        shown_hashes: None,
        target: 0,
        changes: VecDeque::new(),
        next_change: 0,
        cpu_slices: BTreeMap::new(),
        cpu_image: None,
        loaded: Some(Box::new(Loading {
            field: false,
            told: false,
            objects: 0,
            row_prefix,
            row_epoch: 0,
            readback: Readback::Unavailable,
            landing: None,
        })),
    };
    let mut job = None;
    let mut upload = None;
    let has_bytes = !bytes.is_empty();
    if let (Some(shape), Some(hosted)) = (&shape, &hosted)
        && has_bytes
    {
        let loading = record.loaded.as_mut().expect("new loaded record");
        record.shown = Some((0, shape.clone(), hosted.clone()));
        if let Some(snapshot) = Snapshot::reserve(bytes) {
            let landing = Arc::new(Landing::default());
            loading.landing = Some(landing.clone());
            job = Some(LoadedDetile { texture, shape: shape.clone(), hosted: hosted.clone(), snapshot, landing });
        } else {
            add(FALLBACK, 1);
            (upload, loading.readback) = loaded_detile(texture, shape, hosted, bytes);
        }
    } else {
        premise(PLACE, || {
            format!(
                "the layout library knows no console layout of loaded texture {texture:#x}'s description, or it has \
                 no bytes: it is not uploaded"
            )
        });
    }
    let handle = with_mips(|m| {
        let handle = insert(m, record);
        if handle != HANDLE
            && has_bytes
            && let (Some(shape), Some(hosted)) = (shape, hosted)
        {
            if job.is_some() {
                crate::texevents::handle_shows(handle, key, 0, shape, hosted);
            } else {
                // The entry and the inline detile's ops publish together.
                let mut queued = OPS.lock().unwrap_or_else(|e| e.into_inner());
                crate::texevents::handle_shows(handle, key, 0, shape, hosted.clone());
                queued.extend(upload.into_iter().chain([Op::Shows { handle, hosted }]));
            }
        }
        handle
    });
    if handle != HANDLE {
        if let Some(job) = job {
            match send_loaded_detile(handle, job) {
                Ok(()) => add(DEFERRED, 1),
                Err(job) => {
                    add(FALLBACK, 1);
                    run_loaded_detile(handle, job);
                }
            }
        }
        NOTES.with(|n| n.borrow_mut().push((handle, l.memory, l.size as usize)));
    }
    handle
}

/// Staged snapshots may use at most an eighth of the measured free RAM
/// or commit headroom, whichever is lower, up to 256 MiB.
const STAGED_MAX: u64 = 256 << 20;
static STAGED: AtomicUsize = AtomicUsize::new(0);

fn staged_cap() -> usize {
    crate::host::available_physical_ram()
        .into_iter()
        .chain(crate::host::available_commit_headroom())
        .min()
        .map_or(0, |free| (free / 8).min(STAGED_MAX) as usize)
}

struct Snapshot(Vec<u8>);

impl Snapshot {
    fn reserve(bytes: &[u8]) -> Option<Self> {
        let cap = staged_cap();
        STAGED
            .fetch_update(Relaxed, Relaxed, |used| used.checked_add(bytes.len()).filter(|&next| next <= cap))
            .ok()?;
        let mut snapshot = Vec::new();
        if snapshot.try_reserve_exact(bytes.len()).is_err() {
            STAGED.fetch_sub(bytes.len(), Relaxed);
            return None;
        }
        snapshot.extend_from_slice(bytes);
        Some(Self(snapshot))
    }
}

impl Drop for Snapshot {
    fn drop(&mut self) {
        let len = self.0.len();
        drop(std::mem::take(&mut self.0));
        STAGED.fetch_sub(len, Relaxed);
    }
}

struct LoadedDetile {
    texture: usize,
    shape: Arc<Shape>,
    hosted: Arc<Hosted>,
    snapshot: Snapshot,
    landing: Arc<Landing>,
}

fn send_loaded_detile(handle: u64, job: LoadedDetile) -> Result<(), LoadedDetile> {
    static WORKER: OnceLock<Option<mpsc::Sender<(u64, LoadedDetile)>>> = OnceLock::new();
    let sender = WORKER.get_or_init(|| {
        let (send, receive) = mpsc::channel();
        match std::thread::Builder::new().name("bogdy-detile".into()).spawn(move || {
            if std::panic::catch_unwind(crate::host::frame_thread).is_err() {
                tracing::warn!("mips: detile worker frame-thread setup panicked");
            }
            for (handle, job) in receive {
                run_loaded_detile(handle, job);
            }
        }) {
            Ok(_) => Some(send),
            Err(error) => {
                tracing::warn!(%error, "mips: loaded texture detiling falls back to the placing thread");
                None
            }
        }
    });
    match sender {
        Some(sender) => sender.send((handle, job)).map_err(|mpsc::SendError((_, job))| job),
        None => Err(job),
    }
}

fn run_loaded_detile(handle: u64, job: LoadedDetile) {
    let finished = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if with_mips_read(|m| m.is_some_and(|m| record_ref(m, handle).is_ok())) {
            let (upload, readback) = loaded_detile(job.texture, &job.shape, &job.hosted, &job.snapshot.0);
            publish_loaded_detile(handle, &job.hosted, upload, readback);
        }
    }));
    if finished.is_err() {
        tracing::warn!(handle, "mips: loaded texture detiling panicked");
        publish_loaded_detile(handle, &job.hosted, None, Readback::Unavailable);
    }
    job.landing.finish();
}

fn publish_loaded_detile(handle: u64, hosted: &Arc<Hosted>, upload: Option<Op>, readback: Readback<Hosted, Unsent>) {
    with_mips(|m| {
        if let Ok(r) = record(m, handle)
            && let Some(loading) = r.loaded.as_mut()
            && loading.landing.is_some()
        {
            loading.readback = readback;
            loading.landing = None;
            queue(upload.into_iter().chain([Op::Shows { handle, hosted: hosted.clone() }]));
        }
    });
}

fn loaded_detile(texture: usize, shape: &Arc<Shape>, hosted: &Arc<Hosted>, bytes: &[u8]) -> (Option<Op>, Readback<Hosted, Unsent>) {
    let layout = shape.layout();
    let mips = layout.desc.mips;
    let d = detile(shape, hosted, (0, mips), 0, bytes, false, None, LOADED_BYTES, false, false);
    let slices = if layout.desc.dimension == bogdy_formats::texture::Dimension::Tex3d { 1 } else { layout.slices };
    let missing = ((mips * slices) as usize).saturating_sub(d.done.len());
    if d.misplaced || missing > 0 {
        premise(PLACE, || {
            format!(
                "loaded texture {texture:#x}: {missing} of its (level, slice) pieces are not in its {:#x} bytes \
                 where the layout puts them (size {:#x}): not uploaded",
                bytes.len(), layout.size
            )
        });
    }
    let readback = if let Some(Op::Upload { buffer, copies, .. }) = &d.upload {
        made_ahead(hosted);
        let upload = Unsent { _buffer: buffer.clone(), base: d.base, copies: copies.clone() };
        Readback::from_upload(upload, copies, hosted.desc())
    } else {
        Readback::Unavailable
    };
    (d.upload, readback)
}

/// Whether `handle` is a loaded handle that lives.
pub fn is_loaded(handle: u64) -> bool {
    with_mips_read(|m| m.is_some_and(|m| record_ref(m, handle).is_ok_and(|r| r.loaded.is_some())))
}

/// Whether the texture's memory field names loaded handle `handle`: true
/// when `tex_create_d3d_resource` has returned and kept it there, false
/// when it has not (it kept 0, or took a committed way) and from the
/// replaced `tex_release`. The handle is released when neither the field
/// nor an object of the layer's names it any more; one that nothing names
/// when the front end first says is counted. Idempotent; a handle of the
/// other kind, or one not known, is left alone.
pub fn field_names(handle: u64, names: bool) {
    with_mips(|m| {
        let Ok(r) = record(m, handle) else { return };
        let Some(l) = r.loaded.as_mut() else { return };
        let first = !l.told;
        l.told = true;
        l.field = names;
        if l.field || l.objects > 0 {
            return;
        }
        if first {
            add(UNNAMED, 1);
        }
        add(LOADED_RELEASED, 1);
        free(m, handle);
    });
}

/// The answer to an object asked for at a handle (`crate::resource`
/// `create_at_address`, device method 0x428).
pub(crate) enum AtHandle {
    /// A mip handle, or one not known: success with no object, as before.
    Mip,
    /// A loaded handle: an object whose texture is this one, in this
    /// resting state (a host resource state).
    Loaded(ID3D12Resource, u32),
    /// Refused (said).
    Refused,
}

/// An object of description `words` in initial layout `layout` (the title's
/// barrier layout) asked for at `handle`. At a loaded handle the object
/// names the handle from here until [`object_gone`] (also when its texture
/// cannot be made: then it is gone here).
pub(crate) fn object_asked(handle: u64, words: &[u32; 14], layout: u32) -> AtHandle {
    let hosted = with_mips(|m| {
        let r = match record(m, handle) {
            Ok(r) => r,
            Err(kind) => {
                add(OBJECTS_ASKED, 1);
                premise(kind, || format!("a resource object asked for at {handle:#x}"));
                return Err(AtHandle::Mip);
            }
        };
        if r.loaded.is_none() {
            add(OBJECTS_ASKED, 1);
            return Err(AtHandle::Mip);
        }
        let texinfo = r.range.texinfo;
        // The description's layout word (11) names how the memory at the
        // address is tiled. The title leaves it 0 where the place named
        // one, in the place's own tracked path (`tex_create_d3d_resource`,
        // its description made with no swizzle allowed, 0x14193E066) and in
        // the promotion of a placed texture
        // (`tex_ensure_d3d_resource_at_address` 0x1456F7FC0): the object is
        // of the same texels, which the handle's texture holds detiled, so
        // a 0 there is the handle's own.
        let mut asked = crate::resource::placed_desc_key(words);
        if asked[11] == 0 {
            asked[11] = r.key[11];
        }
        if asked != r.key {
            premise(OTHER_DESC, || {
                format!(
                    "a resource object asked for at loaded handle {handle:#x} (texture {texinfo:#x}) with description \
                     {words:x?}, not the handle's {:x?}: refused",
                    r.key
                )
            });
            return Err(AtHandle::Refused);
        }
        // The layouts that write: render target, unordered access, depth
        // write, copy and resolve destination, and the queue-specific
        // unordered access and copy destination ones.
        const WRITES: [u32; 9] = [2, 3, 4, 8, 10, 20, 23, 26, 29];
        if WRITES.contains(&layout) {
            premise(LAYOUT, || {
                format!(
                    "a resource object asked for at loaded handle {handle:#x} (texture {texinfo:#x}) in layout {layout}, \
                     which writes"
                )
            });
        }
        let Some((_, _, hosted)) = r.shown.clone() else {
            premise(PLACE, || format!("a resource object asked for at loaded handle {handle:#x}, which has no texture: refused"));
            return Err(AtHandle::Refused);
        };
        if let Some(l) = r.loaded.as_mut() {
            l.objects += 1;
        }
        Ok(hosted)
    });
    let hosted = match hosted {
        Ok(hosted) => hosted,
        Err(answer) => return answer,
    };
    // Made outside the handles' lock (the object names the handle already,
    // so it lives meanwhile).
    match hosted.texture(crate::texevents::Maker::Slot) {
        Some(texture) => {
            // The reference acquired above pins the record. Invalidate before
            // publishing the object, even if it starts in a read-only layout.
            with_mips(|m| {
                if let Ok(r) = record(m, handle)
                    && let Some(l) = r.loaded.as_mut()
                {
                    l.invalidate_rows();
                }
            });
            add(OBJECTS_MADE, 1);
            AtHandle::Loaded(texture.clone(), hosted.rest().0 as u32)
        }
        None => {
            premise(PLACE, || format!("a resource object asked for at loaded handle {handle:#x}, whose texture the host did not make: refused"));
            object_gone(handle);
            AtHandle::Refused
        }
    }
}

/// The layer's object at loaded handle `handle` is gone (the title's last
/// Release landed, or the object was refused): it names the handle no
/// more.
pub(crate) fn object_gone(handle: u64) {
    with_mips(|m| {
        let Ok(r) = record(m, handle) else { return };
        let Some(l) = r.loaded.as_mut() else { return };
        l.objects = l.objects.saturating_sub(1);
        if !l.told || l.field || l.objects > 0 {
            return;
        }
        add(LOADED_RELEASED, 1);
        free(m, handle);
    });
}

/// The title mapped the layer's object at loaded handle `handle`: it is
/// given the handle, which faults where it is used as an address.
pub(crate) fn object_mapped(handle: u64) {
    premise(MAPPED, || format!("the resource object at loaded handle {handle:#x} was mapped: given the handle"));
}

/// A texture view (`view`) or object of the title's, of description `desc`,
/// at `address` in the streaming arena. A resource's texture there is a
/// loaded texture, at its handle; the title's kind-3 external allocations
/// are in the arena too and hold textures of their own at their address
/// (the video planes, the composed sets, the render targets made in them),
/// which no place
/// covers. So the premise is broken by a texture in a resource's physical
/// chunk: one already placed (a streamed final range,
/// `crate::streamed::placed`), or one this thread's place is making, which
/// is known only at its end ([`placed_arena_textures`]): the texture is
/// noted for this thread until then.
pub(crate) fn arena_texture(address: u64, view: bool, desc: &[u32; 14]) {
    if crate::finals::in_class(crate::finals::Class::Streamed, address as usize) {
        in_chunk(address, view, desc);
        return;
    }
    ARENA_NOTES.with(|n| {
        let mut n = n.borrow_mut();
        if n.len() == ARENA_NOTED {
            n.pop_front();
        }
        n.push_back((address, view, *desc));
    });
}

/// At the end of a place on this thread (`crate::streamed::placed`, with
/// the place's physical chunks): the arena textures noted on this thread
/// since its last place that lie in one of them break the premise; the
/// notes go, whatever they were.
pub(crate) fn placed_arena_textures(chunks: &[(usize, usize)]) {
    let notes = ARENA_NOTES.with(|n| std::mem::take(&mut *n.borrow_mut()));
    for (address, view, desc) in notes {
        let at = address as usize;
        if chunks.iter().any(|&(c, n)| at >= c && at - c < n) {
            in_chunk(address, view, &desc);
        }
    }
}

/// A texture of the title's in a resource's chunk ([`arena_texture`]).
/// Beside the premise's count, each kind and description is said the first
/// time it is seen, so a run names what the title makes there (the first
/// [`ARENA_SAID`] of them).
fn in_chunk(address: u64, view: bool, desc: &[u32; 14]) {
    let kind = if view { "view" } else { "object" };
    premise(ARENA, || format!("a texture {kind} at {address:#x}, in a resource's chunk, of description {desc:x?}"));
    let mut seen = ARENA_SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if seen.len() < ARENA_SAID && seen.insert((view, *desc)) {
        tracing::debug!(
            "mip handles: a texture {kind} in a resource's chunk of a description not seen there before \
             (number {} of at most {ARENA_SAID} said): at {address:#x}, description {desc:x?}",
            seen.len()
        );
    }
}

/// How many distinct textures in a resource's chunk [`in_chunk`] says.
const ARENA_SAID: usize = 64;
static ARENA_SEEN: Mutex<BTreeSet<(bool, [u32; 14])>> = Mutex::new(BTreeSet::new());

/// The arena textures a thread notes at most until its next place ends:
/// the oldest go first (a thread that never places, a view writer, holds
/// no more).
const ARENA_NOTED: usize = 256;

thread_local! {
    /// The arena textures not in a placed chunk made on this thread since
    /// its last place ended ([`arena_texture`]): address, view, description.
    static ARENA_NOTES: std::cell::RefCell<VecDeque<(u64, bool, [u32; 14])>> =
        const { std::cell::RefCell::new(VecDeque::new()) };
}

/// Uploaded levels can be read on the card after their command list
/// is submitted. Apply the exchanges in order under one lock per batch
/// (upstream#5698), without deferring a mark past a later upload.
pub(crate) fn sent(handles: &[u64]) {
    if handles.is_empty() {
        return;
    }
    with_mips(|m| {
        for &handle in handles {
            if let Ok(r) = record(m, handle)
                && let Some(l) = r.loaded.as_mut()
                && let Some((_, _, shown)) = &r.shown
            {
                l.readback.submitted(shown);
            }
        }
    });
}

/// A reader's plain image of title level `level` of loaded handle
/// `handle`'s texture: tight rows (of blocks), slices in order. From its
/// upload memory after any deferred detile finishes and while the drain
/// has not sent its upload; else copied into a read-back buffer by the
/// layer's own list on the graphics queue, behind the upload, which this
/// thread waits for (`Host::read_now`). The texture is in its resting
/// state, which a copy reads, as no list moves a texture with no object.
/// None, with the premise said: not a live loaded handle, a texture with a
/// resource object (its state is the title's lists'), a level not held.
pub fn level_image(handle: u64, level: u32) -> Option<CpuImage> {
    read_level(handle, level, false).ok()
}

/// Row reconstruction needs the failure reason for its per-handle warning.
/// Other CPU readers only need the existing per-kind diagnostic.
fn read_level(handle: u64, level: u32, detail: bool) -> Result<CpuImage, String> {
    let _zone = bogdy_tracy::zone!("mips: a loaded level's image");
    enum Got {
        Image(CpuImage),
        Card(Arc<Hosted>, Plan),
        Wait(Arc<Landing>),
    }
    let look = || with_mips(|m| {
        let r = record(m, handle).map_err(|kind| unread(kind, detail, || format!("level_image({handle:#x}, {level})")))?;
        let texinfo = r.range.texinfo;
        let Some(l) = r.loaded.as_ref() else {
            return Err(unread(OTHER_KIND, detail, || format!("level_image({handle:#x}, {level}) of a mip handle")));
        };
        if l.objects > 0 {
            return Err(unread(READ_OBJECT, detail, || {
                format!("level {level} of loaded texture {texinfo:#x} (handle {handle:#x}) asked for: it has a resource object")
            }));
        }
        let Some((_, shape, hosted)) = r.shown.clone() else {
            return Err(unread(NOT_READ, detail, || format!("level {level} of loaded handle {handle:#x} asked for: it has no texture")));
        };
        if let Some(landing) = &l.landing {
            return Ok(Got::Wait(landing.clone()));
        }
        let Some(plan) = plan(&shape, &hosted, level) else {
            return Err(unread(NOT_READ, detail, || format!("level {level} of loaded handle {handle:#x} asked for: it does not hold it")));
        };
        let missing = |sub| unread(NOT_READ, detail, || {
            format!("level {level} of loaded handle {handle:#x} asked for: subresource {sub} was not detiled")
        });
        match l.readback.for_parts(&plan.parts).map_err(missing)? {
            Readback::Upload(u, _) => {
                // Each piece where the detiling put it.
                let mut at = Vec::with_capacity(plan.parts.len());
                for &(sub, _) in &plan.parts {
                    let Some(&(_, f)) = u.copies.iter().find(|c| c.0 == sub) else {
                        return Err(missing(sub));
                    };
                    at.push((sub, f));
                }
                // SAFETY: the upload memory's mapping holds each footprint
                // (the buffer is kept under the lock held here).
                let bytes = unsafe { tight_upload(u.base, &at, plan.rows, plan.row_bytes) };
                add(IMAGES_UPLOAD, 1);
                Ok(Got::Image(plan.image(bytes)))
            }
            // The replacement has identical footprints. The source is the
            // one whose copy is already on the graphics queue.
            Readback::Card(source, _) => Ok(Got::Card(source.clone(), plan)),
            Readback::Unavailable => Err(unread(NOT_READ, detail, || {
                format!("level {level} of loaded handle {handle:#x} asked for: it had no upload memory")
            })),
        }
    });
    let (hosted, plan) = loop {
        match look()? {
            Got::Image(image) => return Ok(image),
            Got::Card(hosted, plan) => break (hosted, plan),
            Got::Wait(landing) => {
                let began = std::time::Instant::now();
                landing.wait();
                add(LANDING_US, began.elapsed().as_micros() as u64);
            }
        }
    };
    let began = std::time::Instant::now();
    let host = crate::host::host();
    let texture = hosted.made();
    let read = host.zip(texture).and_then(|(host, texture)| host.read_now(texture, &plan.parts, plan.total));
    add(WAIT_US, began.elapsed().as_micros() as u64);
    let Some(bytes) = read else {
        let cause = if host.is_none() {
            "there is no host"
        } else if texture.is_none() && hosted.unmade() {
            "host texture creation failed"
        } else if texture.is_none() {
            "its texture is not made"
        } else {
            "the copy or its wait failed"
        };
        return Err(unread(NOT_READ, detail, || {
            format!("level {level} of loaded handle {handle:#x} could not be read back from the card ({cause})")
        }));
    };
    add(IMAGES_CARD, 1);
    // SAFETY: the read-back buffer's bytes hold each footprint.
    let bytes = unsafe { tight(bytes.as_ptr(), &plan.parts, plan.rows, plan.row_bytes) };
    Ok(plan.image(bytes))
}

/// The start of a loaded texture's memory for the linear CPU row reader.
/// A short placement can still contain a complete row terminated early.
/// Otherwise, if the prefix is unavailable, rebuild the requested levels
/// with their original layout. Only successful reads are cached.
pub fn memory_start(handle: u64, len: usize) -> Result<Arc<[u8]>, String> {
    enum Source {
        Saved(Arc<[u8]>),
        Rebuild(Arc<Shape>, u64),
    }
    let source = with_mips(|m| {
        let r = record(m, handle).map_err(|kind| unread(kind, true, || format!("reading rows of handle {handle:#x}")))?;
        let Some(l) = &r.loaded else {
            return Err(unread(OTHER_KIND, true, || format!("reading rows of mip handle {handle:#x}")));
        };
        if let Some(bytes) = &l.row_prefix
            && bytes.len() >= len.min(r.range.size as usize)
        {
            return Ok(Source::Saved(bytes.clone()));
        }
        if l.objects > 0 {
            return Err(unread(READ_OBJECT, true, || format!("loaded handle {handle:#x} has a resource object")));
        }
        let Some((_, shape, _)) = &r.shown else {
            return Err(unread(NOT_READ, true, || format!("loaded handle {handle:#x} has no texture")));
        };
        Ok(Source::Rebuild(shape.clone(), l.row_epoch))
    })?;
    let (shape, epoch) = match source {
        Source::Saved(bytes) => return Ok(bytes),
        Source::Rebuild(shape, epoch) => (shape, epoch),
    };
    let _zone = bogdy_tracy::zone!("mips: a loaded texture's memory rebuilt");
    let layout = shape.layout();
    let len = len.min(layout.size as usize);
    let three_d = layout.desc.dimension == bogdy_formats::texture::Dimension::Tex3d;
    let slices = if three_d { 1 } else { layout.slices };
    let mut tiled = vec![0u8; layout.size as usize];
    for level in 0..layout.desc.mips.min(layout.mips.len() as u32) {
        let mut image = None;
        for slice in 0..slices {
            if place(layout, level, slice).0 >= len as u64 {
                continue;
            }
            let i: &CpuImage = match image {
                Some(ref i) => i,
                None => image.insert(read_level(handle, level, true)?),
            };
            let slice_bytes = i.row_bytes as usize * i.rows as usize;
            let rows = if three_d { i.bytes.get(..) } else { i.bytes.get(slice as usize * slice_bytes..) };
            let put = rows.map(|rows| layout.tile(&mut tiled, level, slice, rows, i.row_bytes as usize, slice_bytes));
            if !matches!(put, Some(Ok(()))) {
                return Err(unread(NOT_READ, true, || {
                    format!("the memory of loaded handle {handle:#x} asked for: level {level} of slice {slice} is not put back by its layout ({put:?})")
                }));
            }
        }
    }
    let bytes: Arc<[u8]> = Arc::from(&tiled[..len]);
    // Readback ran without the handles' lock. Never repopulate the cache
    // if an object could have changed the texture in the meantime.
    with_mips(|m| {
        let r = record(m, handle).map_err(|kind| unread(kind, true, || format!("finishing row read of handle {handle:#x}")))?;
        let Some(l) = &mut r.loaded else {
            return Err(unread(OTHER_KIND, true, || format!("finishing row read of mip handle {handle:#x}")));
        };
        if l.row_epoch != epoch {
            return Err(unread(READ_OBJECT, true, || format!("loaded handle {handle:#x} changed during row readback")));
        }
        if l.row_prefix.as_ref().is_none_or(|old| old.len() < bytes.len()) {
            l.row_prefix = Some(bytes.clone());
        }
        Ok(bytes)
    })
}

/// A level's subresources, one per slice, and their footprints packed in a
/// read-back buffer of `total` bytes; the rows of each depth slice of a
/// subresource and the bytes of a row with no padding; the level's size.
struct Plan {
    parts: Vec<(u32, D3D12_PLACED_SUBRESOURCE_FOOTPRINT)>,
    total: u64,
    rows: u32,
    row_bytes: u32,
    width: u32,
    height: u32,
    depth: u32,
}

impl Plan {
    fn image(&self, bytes: Vec<u8>) -> CpuImage {
        CpuImage {
            bytes: bytes.into(),
            width: self.width,
            height: self.height,
            depth: self.depth,
            row_bytes: self.row_bytes,
            rows: self.rows,
        }
    }
}

/// The [`Plan`] of title level `level` of `hosted` (of `shape`).
fn plan(shape: &Shape, hosted: &Hosted, level: u32) -> Option<Plan> {
    let host = crate::host::host()?;
    let d = hosted.desc();
    let three_d = d.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D;
    let (_, slices) = subresource_grid(d);
    let (base, _) = shape.levels();
    let mut parts = Vec::with_capacity(slices as usize);
    let (mut total, mut rows, mut row_bytes) = (0u64, 0u32, 0u64);
    for slice in 0..slices {
        let sub = subresource(shape, hosted, level, slice)?;
        let mut f = D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default();
        let mut bytes = 0u64;
        total = total.next_multiple_of(PLACEMENT);
        // SAFETY: outputs for one subresource.
        unsafe {
            host.device.GetCopyableFootprints(d, sub, 1, total, Some(&mut f), Some(&mut rows), Some(&mut row_bytes), Some(&mut bytes));
        }
        if bytes == u64::MAX || bytes == 0 {
            return None;
        }
        total += bytes;
        parts.push((sub, f));
    }
    let host_level = level.checked_sub(base)?;
    let depth = if three_d { (u32::from(d.DepthOrArraySize) >> host_level).max(1) } else { slices };
    Some(Plan {
        parts,
        total,
        rows,
        row_bytes: u32::try_from(row_bytes).ok()?,
        width: u32::try_from((d.Width >> host_level).max(1)).ok()?,
        height: (d.Height >> host_level).max(1),
        depth,
    })
}

/// Packs unsent rows directly from the write-combined upload mapping.
///
/// # Safety
/// `base` holds every footprint in `parts`, the rows are immutable for the
/// duration of the read, and the upload producer's writes are ordered before
/// this call.
unsafe fn tight_upload(
    base: *const u8,
    parts: &[(u32, D3D12_PLACED_SUBRESOURCE_FOOTPRINT)],
    rows: u32,
    row_bytes: u32,
) -> Vec<u8> {
    #[cfg(target_arch = "x86_64")]
    if row_bytes >= 32
        && std::arch::is_x86_feature_detected!("avx2")
        && parts.iter().all(|(_, f)| {
            base.wrapping_add(f.Offset as usize).addr().is_multiple_of(32)
                && f.Footprint.RowPitch.is_multiple_of(32)
        })
    {
        // SAFETY: AVX2 is available and every row starts on a 32-byte boundary.
        return unsafe { tight_upload_avx2(base, parts, rows, row_bytes) };
    }
    // SAFETY: the caller guarantees every footprint is mapped and immutable.
    unsafe { tight(base, parts, rows, row_bytes) }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn tight_upload_avx2(
    base: *const u8,
    parts: &[(u32, D3D12_PLACED_SUBRESOURCE_FOOTPRINT)],
    rows: u32,
    row_bytes: u32,
) -> Vec<u8> {
    use std::arch::x86_64::{_mm_mfence, _mm256_storeu_si256, _mm256_stream_load_si256};

    let (rows, row_bytes) = (rows as usize, row_bytes as usize);
    let capacity = parts
        .iter()
        .map(|(_, f)| f.Footprint.Depth as usize * rows * row_bytes)
        .sum();
    let mut out = Vec::with_capacity(capacity);

    // SAFETY: the MIPS lock hand-off orders the producer's writes; MFENCE
    // drains pending write-combined stores before MOVNTDQA reads them.
    // Each aligned vector stays within its row; the scalar tail completes it.
    unsafe {
        _mm_mfence();
        for (_, f) in parts {
            let pitch = f.Footprint.RowPitch as usize;
            for row in 0..f.Footprint.Depth as usize * rows {
                let src = base.add(f.Offset as usize + row * pitch);
                let end = row_bytes - row_bytes % 32;
                let dst = out.spare_capacity_mut().as_mut_ptr().cast::<u8>();
                for at in (0..end).step_by(32) {
                    _mm256_storeu_si256(
                        dst.add(at).cast(),
                        _mm256_stream_load_si256(src.add(at).cast()),
                    );
                }
                std::ptr::copy_nonoverlapping(src.add(end), dst.add(end), row_bytes - end);
                out.set_len(out.len() + row_bytes);
            }
        }
        _mm_mfence();
    }
    out
}

/// The pieces `parts` (footprints from `base`) as one plain image: per
/// piece, per depth slice, `rows` rows of `row_bytes`.
///
/// # Safety
/// `base` holds every footprint.
unsafe fn tight(base: *const u8, parts: &[(u32, D3D12_PLACED_SUBRESOURCE_FOOTPRINT)], rows: u32, row_bytes: u32) -> Vec<u8> {
    let (rows, row_bytes) = (rows as usize, row_bytes as usize);
    let mut out = Vec::with_capacity(parts.iter().map(|(_, f)| f.Footprint.Depth as usize * rows * row_bytes).sum());
    for (_, f) in parts {
        let pitch = f.Footprint.RowPitch as usize;
        for row in 0..f.Footprint.Depth as usize * rows {
            // SAFETY: the caller's.
            let from = unsafe { std::slice::from_raw_parts(base.add(f.Offset as usize + row * pitch), row_bytes) };
            out.extend_from_slice(from);
        }
    }
    out
}

#[cfg(test)]
mod upload_row_tests {
    use super::*;

    #[test]
    fn upload_rows_keep_slice_order_and_exclude_padding() {
        #[repr(align(32))]
        struct Mapped([u8; 512]);
        let mapped = Mapped(std::array::from_fn(|i| (i ^ (i >> 4)) as u8));
        for (offset, pitch) in [(32, 96), (33, 96), (32, 97)] {
            let footprint = |at| D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                Offset: at as u64,
                Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                    RowPitch: pitch as u32,
                    Depth: 2,
                    ..Default::default()
                },
                ..Default::default()
            };
            let parts = [(5, footprint(256 + offset)), (1, footprint(offset))];
            for width in [31, 32, 49, 64, 81] {
                // SAFETY: both footprints hold two rows wholly inside the mapping.
                let got = unsafe { tight_upload(mapped.0.as_ptr(), &parts, 1, width) };
                let expected: Vec<_> = [
                    256 + offset,
                    256 + offset + pitch,
                    offset,
                    offset + pitch,
                ]
                .into_iter()
                .flat_map(|at| {
                    let at = at as usize;
                    mapped.0[at..at + width as usize].iter().copied()
                })
                .collect();
                assert_eq!(
                    got,
                    expected,
                    "offset={offset}, pitch={pitch}, width={width}"
                );

                #[cfg(target_arch = "x86_64")]
                if offset == 32
                    && pitch == 96
                    && width == 81
                    && std::arch::is_x86_feature_detected!("avx2")
                {
                    // SAFETY: the CPU supports AVX2 and the mapped rows are 32-byte aligned.
                    let avx2 = unsafe { tight_upload_avx2(mapped.0.as_ptr(), &parts, 1, width) };
                    assert_eq!(avx2, expected);
                }
            }
        }
    }
}

/// At the end of a place on this thread (`crate::streamed::placed`, with
/// the place's chunks, title addresses and bytes): the 4 KiB pages of the
/// streaming arena that lie wholly inside the ranges of the loaded
/// textures handed out on this thread since its last place, ranges that
/// touch taken as one, sorted and apart. A range is taken only while its
/// handle lives and when it lies inside one of the chunks and the arena;
/// the thread's notes go here whatever they were.
pub(crate) fn placed_pages(chunks: &[(usize, usize)]) -> Vec<(usize, usize)> {
    const SMALL: usize = 4096;
    let notes = NOTES.with(|n| std::mem::take(&mut *n.borrow_mut()));
    if notes.is_empty() {
        return Vec::new();
    }
    let live: Vec<bool> = with_mips_read(|m| {
        notes
            .iter()
            .map(|&(h, ..)| m.is_some_and(|m| record_ref(m, h).is_ok_and(|r| r.loaded.is_some())))
            .collect()
    });
    let mut ranges = Vec::with_capacity(notes.len());
    for (&(_, at, len), live) in notes.iter().zip(live) {
        if !crate::pager::in_arena(at, len.max(1)) {
            add(OUTSIDE_ARENA, 1);
            add(OUTSIDE_BYTES, len as u64);
            continue;
        }
        if !live || !chunks.iter().any(|&(c, n)| at >= c && at + len <= c + n) {
            add(NOTES_UNUSED, 1);
            continue;
        }
        ranges.push((at, at + len));
    }
    ranges.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(ranges.len());
    for (a, b) in ranges {
        match merged.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => merged.push((a, b)),
        }
    }
    let noted: usize = merged.iter().map(|&(a, b)| b - a).sum();
    let pages: Vec<(usize, usize)> = merged
        .into_iter()
        .filter_map(|(a, b)| {
            let (a, b) = (a.next_multiple_of(SMALL), b / SMALL * SMALL);
            (a < b).then_some((a, b))
        })
        .collect();
    let given: usize = pages.iter().map(|&(a, b)| b - a).sum();
    add(SHARED_BYTES, (noted - given) as u64);
    pages
}

/// Bytes of loaded textures' pages given up since the start ([`given_up`]),
/// in every build.
static GIVEN_UP: AtomicU64 = AtomicU64::new(0);

/// The pages [`placed_pages`] gave were given up to the system: `discarded`
/// bytes by `DiscardVirtualMemory`, `reset` by `MEM_RESET`, `refused` by
/// neither (said once).
pub(crate) fn given_up(discarded: u64, reset: u64, refused: u64) {
    GIVEN_UP.fetch_add(discarded + reset, Relaxed);
    add(DISCARDED_BYTES, discarded);
    add(RESET_BYTES, reset);
    if refused > 0 {
        premise(NOT_GIVEN, || format!("{refused:#x} bytes of loaded textures' pages the system would not take back"));
    }
}

/// [`GIVEN_UP`].
pub(crate) fn given_up_bytes() -> u64 {
    GIVEN_UP.load(Relaxed)
}

/// The premises ([`premise`]): a handle not known (not of a handle's
/// shape, or never handed out); used after its release; a view or object
/// of another description than the handle's; bytes landing past a
/// buffer, at a handle, or twice in a buffer (requests that overlap); a
/// buffer never completed; a level's place in the layout disagreeing with a read
/// or a loaded texture's bytes; a read or issue with no change open; a
/// handle of one kind used as the other; an object at a loaded handle in a
/// layout that writes; a loaded handle's object mapped; a texture view or
/// object in the streaming arena; a CPU reader's texture with an object; a
/// level not read back; pages the system would not take back; of the kept
/// textures (module comment): a mip texture with no name; a name found
/// with another description; a read of a change answered from the store; a
/// piece detiled again that differs from what filled the found texture; no
/// budget reported for the card.
const UNKNOWN: usize = 0;
const STALE: usize = 1;
const OTHER_DESC: usize = 2;
const OUTSIDE: usize = 3;
const UNLANDED: usize = 4;
const PLACE: usize = 5;
const NO_CHANGE: usize = 6;
const OTHER_KIND: usize = 7;
const LAYOUT: usize = 8;
const MAPPED: usize = 9;
const ARENA: usize = 10;
const READ_OBJECT: usize = 11;
const NOT_READ: usize = 12;
const NOT_GIVEN: usize = 13;
const KEPT_UNNAMED: usize = 14;
const KEPT_OTHER_DESC: usize = 15;
const KEPT_READ: usize = 16;
const KEPT_DIFFERENT: usize = 17;
const KEPT_NO_BUDGET: usize = 18;
const PREMISES: usize = 19;
const PREMISE_NAMES: [&str; PREMISES] = [
    "a handle not known",
    "a handle used after its release",
    "a view or an object of another description than the handle's",
    "bytes landing past a transient buffer, at a handle, or twice in a buffer",
    "a buffer never completed (a view of levels whose reads have not landed, a release with reads to land, a failed read)",
    "a level's place in the layout disagreeing with a read's or a loaded texture's bytes or size",
    "a read or an issue with no change open",
    "a handle of one kind used as the other (a mip handle's call with a loaded handle, or the reverse)",
    "a resource object at a loaded handle asked for in a layout that writes",
    "a loaded handle's resource object mapped",
    "a texture view or object in a resource's chunk of the streaming arena (must be none: loaded textures are at their handles)",
    "a CPU reader's loaded texture with a resource object (its state is the title's lists')",
    "a loaded texture's level not read back",
    "loaded textures' pages the system would not take back",
    "a mip texture with no name (no file record for its texinfo, or the texinfo before its file's table): never kept",
    "a name found in the store with another description than the change's (the name does not name one texture)",
    "a read made for a change answered from the store",
    "a piece of a found texture detiled again differs from what filled it (BOGDY_KEPT_CHECK; expected 0)",
    "no budget reported for the card's memory (nothing is kept)",
];
/// Since the start, in every build.
static WRONG: [AtomicU64; PREMISES] = [const { AtomicU64::new(0) }; PREMISES];

/// A premise of the design found wrong: counted, said once per kind (with
/// `what`), in every build.
fn premise(kind: usize, what: impl FnOnce() -> String) {
    if WRONG[kind].fetch_add(1, Relaxed) == 0 {
        tracing::warn!(
            "mip handles: a premise is wrong: {}: {} (said once; counted in the line \"mip handles: premises\")",
            PREMISE_NAMES[kind],
            what()
        );
    }
}

/// Always count and report the premise. Format repeated failures only
/// when the caller needs the reason for a specific handle.
fn unread(kind: usize, detail: bool, what: impl FnOnce() -> String) -> String {
    if !detail {
        premise(kind, what);
        return String::new();
    }
    let what = what();
    let whole = format!("{}: {what}", PREMISE_NAMES[kind]);
    premise(kind, || what);
    whole
}

// Per-frame counts (diagnostics builds).
const HANDED_WHOLE: usize = 0;
const HANDED_IN_PLACE: usize = 1;
const GROWN: usize = 2;
const SHRUNK: usize = 3;
const RELEASED: usize = 4;
const READS: usize = 5;
const READ_BYTES: usize = 6;
const DETILED_BYTES: usize = 7;
const CARD_COPIES: usize = 8;
const CARD_BYTES: usize = 9;
const VIEWS: usize = 10;
const VIEWS_DEVICE: usize = 11;
const EXCHANGED: usize = 12;
const SLOTS_REMADE: usize = 13;
const OBJECTS_ASKED: usize = 14;
const NO_UPLOAD: usize = 15;
const NOT_DETILED: usize = 16;
const LOADED_HANDED: usize = 17;
const LOADED_RELEASED: usize = 18;
const LOADED_BYTES: usize = 19;
const UNNAMED: usize = 20;
const OBJECTS_MADE: usize = 21;
const IMAGES_UPLOAD: usize = 22;
const IMAGES_CARD: usize = 23;
const WAIT_US: usize = 24;
const DISCARDED_BYTES: usize = 25;
const RESET_BYTES: usize = 26;
const SHARED_BYTES: usize = 27;
const OUTSIDE_ARENA: usize = 28;
const OUTSIDE_BYTES: usize = 29;
const NOTES_UNUSED: usize = 30;
const FROM_SHOWN: usize = 31;
const FROM_KEPT: usize = 32;
const NOT_FOUND: usize = 33;
const READS_SAVED: usize = 34;
const READ_BYTES_SAVED: usize = 35;
const KEPT_ENTERED: usize = 36;
const DROPPED: usize = 37;
const DROPPED_BYTES: usize = 38;
const SUPERSEDED: usize = 39;
const NOT_INDEXED: usize = 40;
const CHECK_COMPARED: usize = 41;
const CHECK_DIFFERENT: usize = 42;
const CHECK_UNCOMPARED: usize = 43;
const EARLY_MADE: usize = 44;
const EARLY_NOT_MADE: usize = 45;
const EARLY_ALREADY: usize = 46;
const EARLY_UNHELD: usize = 47;
const EARLY_HELD_BACK: usize = 48;
const EARLY_FULL: usize = 49;
const EARLY_NO_THREAD: usize = 50;
const EARLY_PANICKED: usize = 51;
const DEFERRED: usize = 52;
const FALLBACK: usize = 53;
const LANDING_US: usize = 54;
const COUNTS: usize = 55;

static FRAME: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];

#[inline]
fn add(i: usize, n: u64) {
    #[cfg(feature = "diagnostics")]
    FRAME[i].fetch_add(n, Relaxed);
    #[cfg(not(feature = "diagnostics"))]
    let _ = (i, n, &FRAME);
}

/// The drain made `n` slots showing a handle again (`Host::texture_send`).
pub(crate) fn remade(n: u64) {
    add(SLOTS_REMADE, n);
}

/// The periodic line, beside the allocator's (`crate::host`): in a
/// diagnostics build the handles' counts per frame; in every build the
/// premises found wrong since the start, when one of the counts moved since
/// the line last said them.
pub(crate) fn line(frames: f64) {
    #[cfg(feature = "diagnostics")]
    {
        let c: [f64; COUNTS] = std::array::from_fn(|i| FRAME[i].swap(0, Relaxed) as f64 / frames);
        let mb = |i: usize| c[i] / 1e6;
        if c.iter().any(|&n| n > 0.0) {
            let (live, buffers) = with_mips_read(|m| {
                m.map_or((0, 0), |m| (m.slots.iter().filter(|s| s.record.is_some()).count(), m.buffers.len()))
            });
            tracing::debug!(
                "mip handles per frame: handed out {:.2} whole, {:.2} in place; level sets grown {:.2}, shrunk {:.2}; \
                 released {:.2}; reads into transient buffers {:.2}, {:.2} MB; detiled {:.2} MB (reads with no upload \
                 memory {:.2}, slices not detiled {:.2}); card copies {:.1} subresources, {:.2} MB; views of handles \
                 {:.1}, through device 0x230 {:.2}; textures exchanged {:.2}, slots made again {:.1}; resource \
                 objects asked for at a handle {:.2}; now {live} handles, {buffers} buffers waiting for bytes",
                c[HANDED_WHOLE],
                c[HANDED_IN_PLACE],
                c[GROWN],
                c[SHRUNK],
                c[RELEASED],
                c[READS],
                mb(READ_BYTES),
                mb(DETILED_BYTES),
                c[NO_UPLOAD],
                c[NOT_DETILED],
                c[CARD_COPIES],
                mb(CARD_BYTES),
                c[VIEWS],
                c[VIEWS_DEVICE],
                c[EXCHANGED],
                c[SLOTS_REMADE],
                c[OBJECTS_ASKED],
            );
            let images = c[IMAGES_CARD].max(f64::MIN_POSITIVE);
            tracing::debug!(
                "loaded handles per frame: handed out {:.2}, released {:.2} ({:.2} named by nothing when made); detiled {:.2} MB ({:.2} queued, {:.2} inline, {:.3} ms waiting); {:.2} MB staged; resource objects made at a handle {:.2}; level images from upload memory {:.2}, read back from the card {:.2} (waited {:.3} ms each); pages given up {:.3} MB (discarded {:.3}, reset {:.3}); texture bytes on shared pages {:.3} MB; textures outside the arena {:.2} ({:.3} MB); noted textures not taken (released, or outside the place's chunks) {:.2}",
                c[LOADED_HANDED],
                c[LOADED_RELEASED],
                c[UNNAMED],
                mb(LOADED_BYTES),
                c[DEFERRED],
                c[FALLBACK],
                c[LANDING_US] / 1e3,
                STAGED.load(Relaxed) as f64 / 1e6,
                c[OBJECTS_MADE],
                c[IMAGES_UPLOAD],
                c[IMAGES_CARD],
                c[WAIT_US] / 1e3 / images,
                mb(DISCARDED_BYTES) + mb(RESET_BYTES),
                mb(DISCARDED_BYTES),
                mb(RESET_BYTES),
                mb(SHARED_BYTES),
                c[OUTSIDE_ARENA],
                mb(OUTSIDE_BYTES),
                c[NOTES_UNUSED],
            );
        }
        if (EARLY_MADE..=EARLY_PANICKED).any(|i| c[i] > 0.0) {
            let (undrained, most) = crate::texevents::early_undrained();
            tracing::debug!(
                "mip handles' textures made early per frame: made {:.2}, no memory {:.2}, already {:.2}, unheld {:.2}; held back {:.2}, full {:.2}, no thread {:.2}, panics {:.2}; undrained {undrained}, most {most}",
                c[EARLY_MADE],
                c[EARLY_NOT_MADE],
                c[EARLY_ALREADY],
                c[EARLY_UNHELD],
                c[EARLY_HELD_BACK],
                c[EARLY_FULL],
                c[EARLY_NO_THREAD],
                c[EARLY_PANICKED],
            );
        }
        let (kept, kept_bytes, stored) = with_mips_read(|m| {
            m.map_or((0, 0, 0), |m| (m.store.kept.len(), m.store.kept_bytes, m.store.by_name.len()))
        });
        let found = [FROM_SHOWN, FROM_KEPT, NOT_FOUND, KEPT_ENTERED, DROPPED, CHECK_COMPARED, CHECK_UNCOMPARED];
        if kept > 0 || found.iter().any(|&i| c[i] > 0.0) {
            let card = crate::cardmem::figures().map_or("not reported".to_owned(), |f| {
                let heaps = crate::texheap::bytes().map_or(String::new(), |[heaps, taken]| {
                    format!(
                        "; the host textures' heaps: {} MB, {} MB of them free ({} MB asked free by the budget now)",
                        heaps >> 20,
                        heaps.saturating_sub(taken) >> 20,
                        f.trim_asked() >> 20
                    )
                });
                format!(
                    "{} MB in use against a target of {} MB (a budget of {} MB, the reserve {} MB){heaps}",
                    f.used >> 20,
                    f.target() >> 20,
                    f.budget >> 20,
                    f.trim_reserve() >> 20
                )
            });
            tracing::debug!(
                "kept mip textures per frame: changes answered from a shown texture {:.2}, from a kept one {:.2}, not \
                 found {:.2}; reads not made {:.2}, {:.2} MB; textures kept {:.2}, dropped for the limit {:.2} ({:.2} \
                 MB), kept ones replaced by a new texture of their name {:.2}, new textures of a name shown elsewhere \
                 (not indexed) {:.2}; the check: pieces compared {:.1}, different {:.2} (expected 0), with nothing to \
                 compare {:.1}; now {kept} kept textures, {:.1} MB, {} shown; the card: {card}",
                c[FROM_SHOWN],
                c[FROM_KEPT],
                c[NOT_FOUND],
                c[READS_SAVED],
                mb(READ_BYTES_SAVED),
                c[KEPT_ENTERED],
                c[DROPPED],
                mb(DROPPED_BYTES),
                c[SUPERSEDED],
                c[NOT_INDEXED],
                c[CHECK_COMPARED],
                c[CHECK_DIFFERENT],
                c[CHECK_UNCOMPARED],
                kept_bytes as f64 / 1e6,
                stored - kept,
            );
        }
    }
    #[cfg(not(feature = "diagnostics"))]
    let _ = frames;
    // V2.2 #168: trims stopped by the hold ([`KeepRecent`]), in every build.
    let held = KEPT_HELD_STOPS.swap(0, Relaxed);
    if held > 0 {
        tracing::info!(held, "kept mip textures: trims stopped at a recent texture or the floor (BOGDY_TEX_KEEP_RECENT)");
    }
    // V2.6 ([`KeepHot`]): what the hot order did since the last line.
    if keep_hot().is_some() {
        let [taken_back, hot_dropped, recent_dropped, guard_steps] =
            [&KEPT_HOT_REUSED, &KEPT_HOT_DROPPED, &KEPT_DROPPED_FOR_HOT, &GUARD_STEPS].map(|c| c.swap(0, Relaxed));
        if taken_back + hot_dropped + recent_dropped + guard_steps > 0 {
            let (hot, kept) =
                with_mips_read(|m| m.map_or((0, 0), |m| (m.store.kept.range(HOT_BIT..).count(), m.store.kept.len())));
            tracing::info!(
                taken_back,
                hot_dropped,
                recent_dropped,
                guard_steps,
                hot,
                kept,
                "kept mip textures (BOGDY_TEX_KEEP_HOT) since the last line: taken back from the hot side, hot ones \
                 dropped, recent ones dropped in place of a hot one, steps of the VRAM guard's ceiling; now hot of kept"
            );
        }
    }
    // V2.7 ([`Ghosts`], `BOGDY_AMD_KEPT_GHOSTS`): nothing with the switch off.
    let read_again = GHOSTS_RETURNED_LINE.swap(0, Relaxed);
    if read_again > 0 {
        let remembered = with_mips_read(|m| m.map_or(0, |m| m.store.ghosts.by_name.len()));
        tracing::info!(
            read_again,
            remembered,
            "kept mip textures (BOGDY_AMD_KEPT_GHOSTS) since the last line: read again after the kept side dropped \
             them (each goes on the hot side when kept); names remembered now"
        );
    }
    // Said when a count moved since the line last said them: the counts
    // only rise, so their sum tells.
    static SAID: AtomicU64 = AtomicU64::new(0);
    let wrong: [u64; PREMISES] = std::array::from_fn(|i| WRONG[i].load(Relaxed));
    let sum: u64 = wrong.iter().sum();
    if sum != SAID.swap(sum, Relaxed) {
        let all: Vec<String> =
            wrong.iter().zip(PREMISE_NAMES).filter(|(n, _)| **n > 0).map(|(n, name)| format!("{name} {n}")).collect();
        tracing::warn!("mip handles: premises found wrong since the start (each said once): {}", all.join("; "));
    }
}

#[cfg(test)]
mod allocation_tests;

#[cfg(test)]
mod read_tests;

#[cfg(test)]
mod volume_tests;

#[cfg(test)]
mod row_tests {
    use super::*;

    fn piece(sub: u32) -> (u32, D3D12_PLACED_SUBRESOURCE_FOOTPRINT) {
        (sub, D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default())
    }

    #[test]
    fn a_short_placement_keeps_only_the_detiled_level_readable_after_submission_and_compaction() {
        use bogdy_formats::texture::{Desc, Dimension, Layout, Swizzle};
        let layout = Layout::new(&Desc {
            dimension: Dimension::Tex2d,
            width: 64,
            height: 64,
            depth: 1,
            mips: 2,
            element_bytes: 4,
            block: 1,
            samples: 1,
            swizzle: Swizzle::LINEAR,
        }).unwrap();
        // Linear levels are placed smallest first. End exactly before mip 0.
        let placed = place(&layout, 0, 0).0;
        assert_eq!(place(&layout, 1, 0), (0, placed));
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            MipLevels: 2,
            DepthOrArraySize: 1,
            ..Default::default()
        };
        let mut readback = Readback::from_upload((), &[piece(1)], &desc);
        assert!(matches!(readback.for_parts(&[piece(0)]), Err(0)));
        assert!(matches!(readback.for_parts(&[piece(1)]), Ok(Readback::Upload(..))));
        for texture in [Arc::new(1), Arc::new(2)] {
            readback.submitted(&texture);
            assert!(matches!(readback.for_parts(&[piece(0)]), Err(0)));
            assert!(readback.for_parts(&[piece(1)]).unwrap().on_card(&texture));
        }
    }

    #[test]
    fn a_missing_array_slice_rejects_the_whole_level_but_volume_depth_is_one_piece() {
        let mut desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            MipLevels: 2,
            DepthOrArraySize: 2,
            ..Default::default()
        };
        let texture = Arc::new(1);
        let mut readback = Readback::from_upload((), &[piece(0), piece(1), piece(2)], &desc);
        let check = |source: &Readback<i32, ()>| {
            assert!(source.for_parts(&[piece(0), piece(2)]).is_ok());
            assert!(matches!(source.for_parts(&[piece(1), piece(3)]), Err(3)));
        };
        check(&readback);
        readback.submitted(&texture);
        check(&readback);
        desc.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE3D;
        let mut volume = Readback::from_upload((), &[piece(0), piece(1)], &desc);
        assert!(matches!(volume, Readback::Upload(_, None)));
        volume.submitted(&texture);
        assert!(matches!(volume, Readback::Card(_, None)));
    }

    #[test]
    fn compaction_keeps_the_submitted_texture_readable_until_the_copy_is_sent() {
        let old = Arc::new(1);
        let replacement = Arc::new(2);
        let mut readback = Readback::from_upload((), &[piece(0)], &D3D12_RESOURCE_DESC::default());
        assert!(!readback.on_card(&old));
        readback.submitted(&old);
        // The handle now shows the replacement but the coalesced list is pending.
        assert!(!readback.on_card(&replacement));
        let Readback::Card(source, None) = &readback else { panic!("lost the original texture") };
        let reader = source.clone();
        assert!(Arc::ptr_eq(&reader, &old));
        readback.submitted(&replacement);
        assert!(readback.on_card(&replacement));
        assert!(!readback.on_card(&old));
        assert_eq!(Arc::strong_count(&old), 2, "only the in-flight reader retains the old texture");
    }

    #[test]
    fn an_exchange_without_an_upload_cannot_publish_uninitialized_bytes() {
        let mut readback = Readback::from_upload((), &[], &D3D12_RESOURCE_DESC::default());
        readback.submitted(&Arc::new(1));
        assert!(matches!(readback, Readback::Unavailable));
    }

    #[test]
    fn an_object_invalidates_saved_bytes_even_after_release() {
        let bytes = [42u8; 32];
        let handle = hand_out_loaded(&Loaded {
            texture: 0,
            desc: [0; 14],
            memory: bytes.as_ptr() as usize,
            size: bytes.len() as u64,
            row_prefix_len: bytes.len(),
        });
        field_names(handle, true);
        let held = memory_start(handle, bytes.len()).unwrap();
        // Simulate publication without requiring a D3D device.
        with_mips(|m| {
            let l = record(m, handle).unwrap().loaded.as_mut().unwrap();
            l.objects += 1;
            l.invalidate_rows();
        });
        let why = memory_start(handle, bytes.len()).unwrap_err();
        assert!(why.starts_with(PREMISE_NAMES[READ_OBJECT]), "{why}");
        object_gone(handle);
        let why = memory_start(handle, bytes.len()).unwrap_err();
        assert!(why.contains("no texture"), "{why}");
        field_names(handle, false);
        assert_eq!(&*held, &bytes);
    }

    #[test]
    fn an_unknown_handle_reports_its_address_and_reason() {
        let why = memory_start(0x1234, 64).expect_err("no handle");
        assert!(why.starts_with(PREMISE_NAMES[UNKNOWN]), "{why}");
        assert!(why.contains("0x1234"), "{why}");
        assert!(level_image(0x1234, 0).is_none());
    }
}

#[cfg(test)]
mod kept_limit_tests {
    use super::{AtomicU64, CompactionMode, Mips, Relaxed, RwLock, compaction_mode, compaction_pressure, kept_limit, try_trim};
    use crate::cardmem::{Figures, compaction_threshold_for};

    #[test]
    fn contended_trim_leaves_the_frame_available_for_a_split_submission() {
        let mips = RwLock::new(Some(Mips::default()));
        let last = AtomicU64::new(10);
        let worker = mips.write().unwrap();
        assert!(!try_trim(&mips, &last, 11));
        assert_eq!(last.load(Relaxed), 10);
        drop(worker);
        assert!(try_trim(&mips, &last, 11));
        assert!(!try_trim(&mips, &last, 11));
        assert!(try_trim(&mips, &last, 12));
    }

    #[test]
    fn heap_scans_require_pressure_or_an_explicit_override() {
        assert_eq!(compaction_mode(None), CompactionMode::Worker);
        for value in [" WoRkEr ", "unknown"] {
            assert_eq!(compaction_mode(Some(value)), CompactionMode::Worker);
        }
        for value in ["1", " SyNc "] {
            assert_eq!(compaction_mode(Some(value)), CompactionMode::UnderPressure);
        }
        assert_eq!(compaction_mode(Some("0")), CompactionMode::Off);
        assert_eq!(compaction_mode(Some(" Off ")), CompactionMode::Off);
        assert_eq!(compaction_mode(Some(" Always ")), CompactionMode::Always);
        assert_eq!(compaction_pressure(None, false), None);
        assert_eq!(compaction_pressure(None, true), Some(false));
        let f = Figures { budget: 16 << 30, system: 16 << 30, used: 8 << 30 };
        let threshold = compaction_threshold_for(f, false);
        assert_eq!(compaction_pressure(Some((f, threshold)), false), None);
        assert_eq!(compaction_pressure(Some((f, threshold)), true), Some(false));
        let busy = Figures { used: 13 << 30, ..f };
        assert_eq!(compaction_pressure(Some((busy, threshold)), false), Some(false));
    }

    #[test]
    fn compaction_needs_both_movable_slack_and_compatible_destinations() {
        use super::movable_pools;
        const B: u64 = 32 << 20;
        assert!(!movable_pools(8 * B, 4 * B, B, 0, true));
        assert!(!movable_pools(8 * B, 6 * B, B, B, true));
        assert!(!movable_pools(40 * B, 37 * B, B, B, false));
        assert!(movable_pools(40 * B, 37 * B, B, B, true));
        assert!(movable_pools(8 * B, 4 * B, B, B, false));
    }

    #[test]
    fn compaction_wakes_past_the_placement_cap_but_still_requires_fragmentation() {
        const B: u64 = 32 << 20;
        let budget = 71 * (1 << 30) / 10;
        let f = Figures { budget, system: budget, used: 0 };
        let scan = |used, upscaler| {
            compaction_pressure(Some((Figures { used, ..f }, compaction_threshold_for(f, upscaler))), false)
        };
        for upscaler in [false, true] {
            let cap = compaction_threshold_for(f, upscaler);
            assert_eq!(scan(cap, upscaler), None);
            let over = scan(cap + 1, upscaler).unwrap();
            assert!(!over);
            assert!(!crate::texheap::compaction_wanted(40 * B, 37 * B, B, over));
            assert!(crate::texheap::compaction_wanted(40 * B, 30 * B, B, over));
        }
        assert_eq!(scan(compaction_threshold_for(f, true) + 1, false), None);
        assert_eq!(scan(f.target(), false), Some(false));
        let over = scan(f.target() + 1, false).unwrap();
        assert!(over);
        assert!(crate::texheap::compaction_wanted(40 * B, 37 * B, B, over));
    }

    #[test]
    fn the_mip_ceiling_scales_with_the_target_and_honours_explicit_limits() {
        assert_eq!(kept_limit(0, None), 128 << 20);
        assert_eq!(kept_limit(7680 << 20, None), 320 << 20);
        assert_eq!(kept_limit(u64::MAX, None), 512 << 20);
        assert_eq!(kept_limit(7680 << 20, Some(0)), 0);
        assert_eq!(kept_limit(7680 << 20, Some(1024 << 20)), 1024 << 20);
    }
}

#[cfg(test)]
mod read_pool_tests {
    use super::{POOL_BYTES, POOL_CLASSES, Pool, class_of};

    #[test]
    fn a_read_takes_the_power_of_two_class_that_holds_it() {
        assert_eq!(class_of(1), Some((0, 4096)));
        assert_eq!(class_of(4096), Some((0, 4096)));
        assert_eq!(class_of(4097), Some((1, 8192)));
        assert_eq!(class_of(3 << 20), Some((10, 4 << 20)));
        assert_eq!(class_of(1 << (12 + POOL_CLASSES - 1)), Some((POOL_CLASSES - 1, 1 << (12 + POOL_CLASSES - 1))));
        assert_eq!(class_of((1 << (12 + POOL_CLASSES - 1)) + 1), None);
    }

    #[test]
    fn blocks_given_back_are_taken_again_by_their_class_up_to_the_cap() {
        let mut pool = Pool::new();
        assert_eq!(pool.take(3, 32 << 10), None);
        assert!(pool.give(3, 32 << 10, 0x1000));
        assert!(pool.give(3, 32 << 10, 0x2000));
        assert_eq!(pool.bytes, 64 << 10);
        // Another class has none.
        assert_eq!(pool.take(4, 64 << 10), None);
        assert_eq!(pool.take(3, 32 << 10), Some(0x2000));
        assert_eq!(pool.take(3, 32 << 10), Some(0x1000));
        assert_eq!(pool.take(3, 32 << 10), None);
        assert_eq!(pool.bytes, 0);
        // Past the cap, the caller frees the block.
        let big = POOL_BYTES / 2;
        assert!(pool.give(15, big, 0x10_0000));
        assert!(pool.give(15, big, 0x20_0000));
        assert!(!pool.give(0, 4096, 0x3000));
        assert_eq!(pool.bytes, POOL_BYTES);
    }

    /// A buffer's bytes outlive the map's reference while a request holds
    /// them, and go back to the pool only with the last.
    #[test]
    fn a_pooled_block_goes_back_with_its_last_reference() {
        let memory = super::Memory::for_read(10_000);
        assert_eq!(memory.len, 10_000);
        let held = memory.clone();
        drop(memory);
        // SAFETY: the held reference keeps the block; it is ours to write.
        unsafe { std::ptr::write_bytes(held.at, 0x5A, held.len) };
        drop(held);
        // A second buffer of the class works whether it reuses the block or not.
        let next = super::Memory::for_read(9_000);
        // SAFETY: as above.
        unsafe { std::ptr::write_bytes(next.at, 0, next.len) };
        assert!(next.cap >= next.len);
    }
}

#[cfg(test)]
mod keep_recent_tests {
    use super::{KeepRecent, parse_keep_recent as p};

    #[test]
    fn should_read_the_keep_switches() {
        // Unset (V2.3): on, for 16 GB budgets only.
        let k = p(None, None).unwrap();
        assert_eq!((k.recent_frames, k.floor, k.min_budget), (600, 512 << 20, super::KEEP_DEFAULT_BUDGET));
        assert_eq!(p(Some("on"), None).unwrap().min_budget, 0);
        assert_eq!(p(Some("0"), None), None);
        assert_eq!(p(Some("lots"), None), None);
        let k = p(Some("on"), None).unwrap();
        assert_eq!((k.recent_frames, k.floor), (600, 512 << 20));
        let k = p(Some(" 30 "), Some("128")).unwrap();
        assert_eq!((k.recent_frames, k.floor), (1800, 128 << 20));
    }

    #[test]
    fn should_hold_recent_textures_and_the_floor_until_the_hard_line() {
        let k = KeepRecent { recent_frames: 600, floor: 256 << 20, emergency_pct: 95, min_budget: 0 };
        assert!(k.holds(700, 200, 1 << 30), "recent");
        assert!(!k.holds(900, 200, 1 << 30), "old, over the floor");
        assert!(k.holds(900, 200, 256 << 20), "at the floor");
        assert!(!k.emergency(94, 100));
        assert!(k.emergency(95, 100));
    }

    #[test]
    fn should_hold_only_the_guards_floor_while_the_guard_acts() {
        let k = p(None, None).unwrap().guarded();
        assert_eq!((k.recent_frames, k.floor), (0, crate::cardmem::GUARD_FLOOR));
        assert!(!k.holds(10, 10, crate::cardmem::GUARD_FLOOR + 1));
        // Asked for by the player: kept up to the hard line.
        let asked = p(Some("10"), None).unwrap();
        assert_eq!(asked.guarded(), asked);
    }
}

#[cfg(test)]
mod keep_hot_tests {
    use super::{
        BTreeMap, GUARD_OVER_FRAMES, GUARD_OVER_TIME, HOT_BIT, HeldBytes, KEEP_DEFAULT_BUDGET, KeepHot, KeepRecent,
        Store, guard_ceiling, guard_room, parse_keep_hot, victim,
    };
    use crate::cardmem::GUARD_FLOOR;
    use std::time::Instant;

    const MB: u64 = 1 << 20;

    #[test]
    fn should_read_the_hot_switch_on_by_default_and_off_when_turned_off() {
        // V2.6 default on AMD (the card check is in `keep_hot`): unset is `1`.
        let on = Some(KeepHot { frames: 3600, steps: true });
        assert_eq!(parse_keep_hot(None), on);
        for v in ["", "1", "true", "yes", "lots", "-5"] {
            assert_eq!(parse_keep_hot(Some(v)), on, "{v:?}");
        }
        // 0/off/false/no: the V2.5 order and guard.
        for off in ["0", "00", "off", " OFF ", "false", " No "] {
            assert_eq!(parse_keep_hot(Some(off)), None, "{off:?}");
        }
        assert_eq!(parse_keep_hot(Some(" ON ")), Some(KeepHot { frames: 3600, steps: true }));
        assert_eq!(parse_keep_hot(Some("order")), Some(KeepHot { frames: 3600, steps: false }));
        assert_eq!(parse_keep_hot(Some("30")), Some(KeepHot { frames: 1800, steps: true }));
        assert_eq!(parse_keep_hot(Some("9999")), Some(KeepHot { frames: 600 * 60, steps: true }));
    }

    /// Kept textures by key: (frame kept at, bytes).
    fn kept(entries: &[(u64, u64, u64)]) -> BTreeMap<u64, (u64, u64)> {
        entries.iter().map(|&(since, at, bytes)| (since, (at, bytes))).collect()
    }

    #[test]
    fn should_drop_old_cold_then_stale_hot_then_recent_cold_and_hot_last() {
        let at = |v: &(u64, u64)| Some(v.0);
        let pick = |k: &BTreeMap<u64, (u64, u64)>| victim(k, at, 1000, 600, 3600);
        // An old cold one goes first, even before an older hot one.
        let k = kept(&[(HOT_BIT | 1, 10, 1), (2, 300, 1), (3, 900, 1)]);
        assert_eq!(pick(&k), Some((2, false)));
        // No old cold one: a stale hot one (kept 3600 frames ago or more) next.
        let k = kept(&[(HOT_BIT | 1, 0, 1), (3, 3900, 1)]);
        assert_eq!(victim(&k, at, 4000, 600, 3600), Some((HOT_BIT | 1, false)));
        // A hot one inside its time: the recent cold one goes in its place.
        let k = kept(&[(HOT_BIT | 1, 200, 1), (3, 900, 1)]);
        assert_eq!(pick(&k), Some((3, true)));
        // Only hot ones: the oldest.
        let k = kept(&[(HOT_BIT | 1, 200, 1), (HOT_BIT | 4, 950, 1)]);
        assert_eq!(pick(&k), Some((HOT_BIT | 1, false)));
        assert_eq!(pick(&BTreeMap::new()), None);
        // Without a hold (no recent time) every cold one goes before the hot.
        let k = kept(&[(HOT_BIT | 1, 200, 1), (3, 999, 1)]);
        assert_eq!(victim(&k, at, 1000, 0, 3600), Some((3, false)));
    }

    #[test]
    fn should_count_the_held_bytes_by_the_frame_they_were_kept_at() {
        let mut h = HeldBytes::default();
        h.kept(100, 10);
        h.kept(100, 5);
        h.kept(500, 20);
        h.kept(900, 40);
        assert_eq!(h.within(1000, 600), 60, "kept at 500 and 900");
        h.taken(900, 15);
        assert_eq!(h.within(1000, 600), 45);
        // A frame forgotten already, or never kept at: nothing changes.
        h.taken(100, 15);
        h.taken(700, 15);
        assert_eq!(h.within(1000, 600), 45);
        // A shorter hold (none while the guard acts) and a frame later.
        assert_eq!(h.within(1000, 200), 25);
        assert_eq!(h.within(1000, 0), 0);
        assert_eq!(h.within(1200, 600), 25);
        assert_eq!(h.within(1600, 600), 0);
        assert!(h.by_frame.is_empty());
    }

    /// The held bytes of `k`, kept in the order of their frames (as the
    /// store keeps them: the frame never goes back).
    fn held_in_frame_order(k: &BTreeMap<u64, (u64, u64)>) -> HeldBytes {
        let mut by_frame: Vec<(u64, u64)> = k.values().copied().collect();
        by_frame.sort_unstable();
        let mut held = HeldBytes::default();
        for (at, b) in by_frame {
            held.kept(at, b);
        }
        held
    }

    /// The trims for the budget with nothing else to stop them, as
    /// `Store::drop_coldest` does them; returns the bytes left kept.
    fn drain(k: &mut BTreeMap<u64, (u64, u64)>, held: &mut HeldBytes, frame: u64, floor: u64) -> u64 {
        loop {
            let bytes: u64 = k.values().map(|v| v.1).sum();
            if bytes <= floor.max(held.within(frame, 600)) {
                return bytes;
            }
            let Some((since, recent)) = victim(k, |v| Some(v.0), frame, 600, 3600) else { return bytes };
            let (at, b) = k.remove(&since).unwrap();
            if !recent {
                held.taken(at, b);
            }
        }
    }

    #[test]
    fn should_keep_the_taken_back_textures_with_no_more_bytes_than_the_recent_hold() {
        // Three old cold, two hot (kept 700 and 800 frames ago), three
        // recent cold: the V2.2 rule keeps the three recent ones, 30 bytes.
        let mut k = kept(&[
            (1, 100, 10),
            (2, 110, 10),
            (3, 120, 10),
            (HOT_BIT | 4, 300, 10),
            (HOT_BIT | 5, 200, 10),
            (6, 900, 10),
            (7, 910, 10),
            (8, 920, 10),
        ]);
        let mut held = held_in_frame_order(&k);
        let left = drain(&mut k, &mut held, 1000, 0);
        assert_eq!(left, 30, "no more bytes than the V2.2 rule");
        assert!(k.contains_key(&(HOT_BIT | 4)) && k.contains_key(&(HOT_BIT | 5)), "{k:?}");
        assert!(k.contains_key(&8), "the newest recent one stays: {k:?}");
        // A frame later nothing more goes: the dropped recent ones still count.
        assert_eq!(drain(&mut k, &mut held, 1001, 0), 30);
        // When the recent ones are as old as the hold, the hot ones go too.
        assert_eq!(drain(&mut k, &mut held, 1600, 0), 0);
    }

    #[test]
    fn should_drop_nothing_when_all_is_recent_as_the_v22_hold() {
        let mut k = kept(&[(1, 900, 10), (HOT_BIT | 2, 950, 10)]);
        let mut held = held_in_frame_order(&k);
        assert_eq!(drain(&mut k, &mut held, 1000, 0), 20);
        assert_eq!(k.len(), 2);
    }

    #[test]
    fn should_step_the_guards_ceiling_down_and_not_drop_to_the_floor_at_once() {
        // The measured run: 1365 MB kept when the guard entered at 91%.
        let mut c = guard_ceiling(None, 1365 * MB, 91, false);
        assert_eq!(c, 1365 * MB - 1365 * MB / 4);
        let mut seen = vec![c];
        while c > GUARD_FLOOR {
            // Not due: held.
            assert_eq!(guard_ceiling(Some(c), 0, 91, false), c);
            c = guard_ceiling(Some(c), 0, 91, true);
            seen.push(c);
        }
        assert_eq!(c, GUARD_FLOOR);
        assert!(seen.len() >= 5, "{seen:?}");
        assert!(seen.windows(2).all(|w| w[1] < w[0]), "{seen:?}");
        // Between the leave and enter lines: held even when due.
        assert_eq!(guard_ceiling(Some(900 * MB), 0, 88, true), 900 * MB);
        // At the hard line: the floor at once.
        assert_eq!(guard_ceiling(Some(900 * MB), 0, 95, false), GUARD_FLOOR);
        assert_eq!(guard_ceiling(None, 1365 * MB, 97, false), GUARD_FLOOR);
        // Little kept: the floor.
        assert_eq!(guard_ceiling(None, 100 * MB, 91, false), GUARD_FLOOR);
    }

    #[test]
    fn should_hold_the_guards_step_as_the_floor_of_the_default_hold() {
        let k = KeepRecent { recent_frames: 600, floor: 512 * MB, emergency_pct: 95, min_budget: 12 << 30 };
        let stepped = k.guarded_to(1023 * MB);
        assert_eq!((stepped.recent_frames, stepped.floor), (0, 1023 * MB));
        assert_eq!(k.guarded_to(GUARD_FLOOR), k.guarded());
        assert_eq!(k.guarded().floor, GUARD_FLOOR);
        // Asked for by the player: as before.
        let asked = KeepRecent { min_budget: 0, ..k };
        assert_eq!(asked.guarded_to(1023 * MB), asked);
    }

    /// A store with `kept` MB kept under the launcher's 2048 MB kept limit.
    fn store_with(kept: u64) -> Store {
        Store { kept_bytes: kept * MB, limit: 2048 * MB, ..Store::default() }
    }

    /// `per_mille` thousandths of `budget` (the use).
    fn used_at(budget: u64, per_mille: u64) -> u64 {
        budget / 1000 * per_mille
    }

    #[test]
    fn should_drop_to_the_floor_at_once_under_a_12_gib_budget() {
        let budget = 11 << 30;
        assert!(budget < KEEP_DEFAULT_BUDGET);
        let mut s = store_with(2048);
        s.guard_with(used_at(budget, 912), budget, 1000, Instant::now(), true);
        assert!(s.guarding);
        assert_eq!(s.limit, GUARD_FLOOR, "as V2.5");
        assert_eq!(s.guard_ceiling, None);
    }

    #[test]
    fn should_step_from_12_gib_but_never_over_the_room_left_to_95_percent() {
        let budget = 14 << 30;
        let mut s = store_with(2048);
        let now = Instant::now();
        let used = used_at(budget, 912);
        s.guard_with(used, budget, 1000, now, true);
        // A quarter under 2048 MB would be 1536 MB; the room left to 95% is less.
        let room = guard_room(used, budget);
        assert!(room > GUARD_FLOOR && room < 1536 * MB, "{}", room >> 20);
        assert_eq!(s.guard_ceiling, Some(room));
        assert_eq!(s.limit, room);
        // Between the lines with less in use: held, never up.
        s.guard_with(used_at(budget, 880), budget, 1010, now, true);
        assert_eq!(s.guard_ceiling, Some(room));
        // More in use, not due: the room trims it, and the steps' clock stays.
        let more = used_at(budget, 925);
        s.guard_with(more, budget, 1020, now, true);
        assert_eq!(s.guard_ceiling, Some(guard_room(more, budget)));
        assert_eq!(s.guard_moved, 1000);
        // At 95%: the floor.
        s.guard_with(used_at(budget, 951), budget, 1021, now, true);
        assert_eq!(s.guard_ceiling, Some(GUARD_FLOOR));
        // Without the steps (`0` or `order`) at 14 GiB: as V2.5.
        let mut v25 = store_with(2048);
        v25.guard_with(used, budget, 1000, now, false);
        assert_eq!((v25.limit, v25.guard_ceiling), (GUARD_FLOOR, None));
    }

    #[test]
    fn should_say_both_shares_of_the_budget_when_the_heaps_room_is_left_out() {
        let (used, room, budget) = (13_000 * MB, 260 * MB, 14_000 * MB);
        assert_eq!(
            super::guard_shares(used, used - room, room, budget),
            " [92.9% in use, 91.0% with the texture heaps' free room left out; the second decides]"
        );
        assert_eq!(
            super::guard_shares(13_400 * MB, 13_400 * MB, room, budget),
            " [95.7% in use; it decides, whatever is free in the texture heaps]"
        );
        assert_eq!(super::guard_shares(used, used, 0, budget), "", "off: the line as before");
    }

    /// 3.1 Deluxe `BOGDY_VRAM_GUARD_ROOM`: the free room of the texture heaps
    /// is not counted as used, but from 95% of the raw use the guard acts
    /// whatever is free, and the rest goes by what decides.
    #[test]
    fn should_not_empty_the_kept_textures_while_the_heaps_have_room() {
        let mb = |gb: f64| (gb * 1024.0) as u64 * MB;
        let (budget, now) = (mb(14.0), Instant::now());
        // 12.8 of 14.0 GB (91%) with 1.8 GB free in the heaps: V3.1 enters, with the room it does not.
        let (used, room) = (mb(12.8), mb(1.8));
        let mut v31 = store_with(2048);
        v31.guard_less(used, 0, budget, 1000, now, true);
        assert!(v31.guarding && v31.limit < 2048 * MB);
        let mut s = store_with(2048);
        s.guard_less(used, room, budget, 1000, now, true);
        assert!(!s.guarding);
        assert_eq!((s.limit, s.guard_ceiling, s.guard_over), (2048 * MB, None, None));
        // The same use with nothing free: enters.
        s.guard_less(used, 0, budget, 1001, now, true);
        assert!(s.guarding);
        // 13.4 of 14.0 GB (95%): at the floor at once whatever is free ...
        let mut s = store_with(2048);
        s.guard_less(mb(13.4), mb(3.0), budget, 1000, now, true);
        assert!(s.guarding);
        assert_eq!(s.limit, GUARD_FLOOR);
        // ... it still acts a little under the line, and stops once well under it.
        s.guard_less(mb(13.2), mb(3.0), budget, 1001, now, true);
        assert!(s.guarding, "94%");
        s.guard_less(mb(12.8), mb(3.0), budget, 1002, now, true);
        assert!(!s.guarding, "91% with room");
    }

    #[test]
    fn should_enter_under_811_mb_on_the_measured_rx_9060_xt_run() {
        // 02-V.log: 12646 of 13896 MB (91%), 1190 MB kept -> 892 MB by the step alone.
        let mut s = store_with(1190);
        s.guard_with(12646 * MB, 13896 * MB, 1000, Instant::now(), true);
        assert_eq!(s.guard_ceiling.map(|c| c >> 20), Some(811));
    }

    #[test]
    fn should_drop_to_the_floor_after_120_frames_or_2_s_over_90_percent() {
        let budget = 14 << 30;
        let now = Instant::now();
        // 91% by whole percent: over the enter line.
        let used = used_at(budget, 912);
        // By frames: at 120 frames over 90% one step (not the floor) ...
        let mut s = store_with(2048);
        s.guard_with(used, budget, 1000, now, true);
        let entry = s.guard_ceiling.unwrap();
        s.guard_with(used, budget, 1000 + GUARD_OVER_FRAMES, now, true);
        let stepped = s.guard_ceiling.unwrap();
        assert!(stepped < entry && stepped > GUARD_FLOOR, "{} -> {}", entry >> 20, stepped >> 20);
        // ... and the floor a frame later, though no step is due.
        s.guard_with(used, budget, 1001 + GUARD_OVER_FRAMES, now, true);
        assert_eq!(s.guard_ceiling, Some(GUARD_FLOOR));
        // A look at 90% or under breaks the run.
        let mut s = store_with(2048);
        s.guard_with(used, budget, 1000, now, true);
        s.guard_with(used_at(budget, 895), budget, 1100, now, true);
        s.guard_with(used, budget, 1101 + GUARD_OVER_FRAMES, now, true);
        assert!(s.guard_ceiling.unwrap() > GUARD_FLOOR, "a new run from frame 1100");
        // By time: slow frames, 2 s over 90% in 10 frames.
        let mut s = store_with(2048);
        s.guard_with(used, budget, 1000, now, true);
        s.guard_with(used, budget, 1010, now + GUARD_OVER_TIME, true);
        assert_eq!(s.guard_ceiling, Some(GUARD_FLOOR));
    }
}

#[cfg(test)]
mod reactive_trim_tests {
    use super::*;

    const MB: u64 = 1 << 20;

    fn name(n: u32) -> Name {
        Name { path: n, index: 0, first: 0 }
    }

    /// A store with `n` kept textures of 100 MB each, oldest first, and no hold.
    fn kept(n: u32) -> Store {
        let mut s = Store { limit: 4096 * MB, ..Store::default() };
        for i in 0..n {
            let since = u64::from(i) + 1;
            s.by_name.insert(
                name(i),
                Stored {
                    hosted: Hosted::for_compaction_test(0),
                    key: [0; 14],
                    users: 0,
                    since,
                    bytes: 100 * MB,
                    kept_frame: 0,
                    reuses: 0,
                    hashes: None,
                    kept_ms: 0,
                },
            );
            s.kept.insert(since, name(i));
            s.kept_bytes += 100 * MB;
        }
        s
    }

    /// V3.0 (T1): for 150 MB that did not fit, the reactive trim drops two kept textures
    /// (200 MB), not every one a reserve would ask for; nothing kept: nothing to drop.
    #[test]
    fn should_drop_only_what_did_not_fit() {
        let mut s = kept(5);
        assert_eq!(s.drop_for(10, 150 * MB), 200 * MB);
        assert_eq!(s.kept_bytes, 300 * MB, "three of five stay");
        assert_eq!(s.kept.len(), 3);
        assert_eq!(s.drop_for(10, 10_000 * MB), 300 * MB, "at most what is kept");
        assert_eq!(s.drop_for(10, 1), 0);
    }

    #[test]
    fn should_read_the_reactive_switch_and_count_short_looks() {
        // Audit A #4: unset, by the card's budget (on above 10 GB only); set, whatever the card.
        assert_eq!(parse_trim_reactive(None, Some(16 << 30)), Some(true));
        assert_eq!(parse_trim_reactive(None, Some(7 << 30)), Some(false), "an 8 GB card: off unless set");
        assert_eq!(parse_trim_reactive(None, None), None, "not decided before the budget is known");
        assert_eq!(parse_trim_reactive(Some("1"), Some(7 << 30)), Some(true));
        assert_eq!(parse_trim_reactive(Some(" 0 "), Some(16 << 30)), Some(false));
        let before = reactive_trim_counts();
        count_reactive(50 * MB, 100 * MB);
        count_reactive(200 * MB, 100 * MB);
        let after = reactive_trim_counts();
        // (Other tests may count too: at least these.)
        assert!(after[0] >= before[0] + 2 && after[1] > before[1]);
        assert!(after[2] >= before[2] + 250 * MB && after[3] >= before[3] + 200 * MB);
    }
}

#[cfg(test)]
mod ghost_tests {
    use super::{
        GHOSTS_DEFAULT, GHOSTS_LEAST, GHOSTS_MOST, Ghosts, HOT_BIT, Hosted, Name, Store, ghosts_text, ghosts_text_of,
        kept_ghosts, parse_kept_ghosts, victim,
    };
    use std::collections::BTreeMap;

    fn name(n: u32) -> Name {
        Name { path: n, index: 0, first: 0 }
    }

    #[test]
    fn should_remember_ghosts_only_on_amd_with_the_hot_order_when_asked_for() {
        for raw in [None, Some(""), Some("0"), Some("off"), Some("x"), Some("255"), Some("65537"), Some("-1")] {
            assert_eq!(parse_kept_ghosts(true, true, raw), 0, "{raw:?}");
        }
        for raw in ["1", "on", " ON ", "true", "yes"] {
            assert_eq!(parse_kept_ghosts(true, true, Some(raw)), GHOSTS_DEFAULT, "{raw:?}");
        }
        assert_eq!(parse_kept_ghosts(true, true, Some("256")), GHOSTS_LEAST);
        assert_eq!(parse_kept_ghosts(true, true, Some("65536")), GHOSTS_MOST);
        assert_eq!(parse_kept_ghosts(true, true, Some(" 4096 ")), 4096);
        // Another card, or the hot order off (BOGDY_TEX_KEEP_HOT=0): never.
        assert_eq!(parse_kept_ghosts(false, true, Some("1")), 0);
        assert_eq!(parse_kept_ghosts(true, false, Some("1")), 0);
        // The test process sets no switch and has no AMD card: off.
        assert_eq!(kept_ghosts(), 0);
        assert!(ghosts_text().is_none());
    }

    #[test]
    fn should_remember_nothing_when_the_switch_is_off() {
        let mut g = Ghosts::default();
        g.dropped(name(1), 0);
        assert!(g.by_name.is_empty() && g.order.is_empty());
        assert!(!g.returned(name(1)));
    }

    #[test]
    fn should_remember_the_last_names_dropped_and_forget_one_read_again() {
        let mut g = Ghosts::default();
        for n in 0..10 {
            g.dropped(name(n), 4);
        }
        // The four latest only.
        assert_eq!(g.by_name.len(), 4);
        assert!(!g.returned(name(5)));
        assert!(g.returned(name(6)));
        assert!(!g.returned(name(6)), "forgotten once read again");
        // A name dropped again is remembered by its latest drop: the stale entry
        // does not take the fresh one out.
        let mut g = Ghosts::default();
        g.dropped(name(1), 2);
        g.dropped(name(2), 2);
        g.dropped(name(1), 2);
        g.dropped(name(3), 2);
        assert!(g.returned(name(1)) && g.returned(name(3)) && !g.returned(name(2)));
        // Bounded whatever the pattern.
        let mut g = Ghosts::default();
        for n in 0..10_000 {
            g.dropped(name(n % 7), 3);
            assert!(g.by_name.len() <= 3 && g.order.len() <= 6);
        }
    }

    #[test]
    fn should_put_a_texture_read_again_after_its_drop_on_the_hot_side() {
        let mut s = Store::default();
        s.ghosts.dropped(name(7), 16);
        let hosted = Hosted::for_compaction_test(0);
        assert!(s.enter(name(7), [0; 14], &hosted, None));
        assert_eq!(s.by_name[&name(7)].reuses, 1, "kept on the hot side next time");
        assert!(s.ghosts.by_name.is_empty());
        // One never dropped, or with the switch off, as before.
        assert!(s.enter(name(8), [0; 14], &Hosted::for_compaction_test(0), None));
        assert_eq!(s.by_name[&name(8)].reuses, 0);
        // On the hot side, the trims take every cold one first while it is young.
        let mut kept = BTreeMap::new();
        kept.insert(5u64, 0u64);
        kept.insert(6 | HOT_BIT, 0);
        assert_eq!(victim(&kept, |&at| Some(at), 100, 0, 3600), Some((5, false)));
    }

    #[test]
    fn should_say_what_the_ghosts_did_when_the_run_ends() {
        assert_eq!(
            ghosts_text_of(16_384, 120, 4000),
            "kept mip textures read again after a drop (BOGDY_AMD_KEPT_GHOSTS=16384): 120 of 4000 names not on the \
             card, each put on the hot side when kept"
        );
    }
}
