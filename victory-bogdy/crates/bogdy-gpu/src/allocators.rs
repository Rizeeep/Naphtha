//! The host's command allocators, shared by the lists a thread records one
//! after another in a frame.
//!
//! D3D12's rules: an allocator backs any number of lists, but only one of
//! them may be recording at a time; it may be reset only once the card
//! runs no list recorded from it; a list may be reset onto any allocator of
//! its type once it is closed, its earlier submission still running or
//! not. Its memory grows with what is recorded and is reused, not given
//! back, at its reset.
//!
//! So an allocator is taken by a thread for the frame (`crate::queue`'s
//! presents) it is taken in, and every list that thread opens in that frame
//! records from it while no other list is recording from it (a second list
//! the thread has open at the same time takes a second allocator). Each
//! list opened on it holds a [`Lease`] until its recording is done with:
//! the list is opened again (its submission has finished by then), given
//! back once its flight has landed, or dropped. When the frame has moved on
//! and every lease is back, the allocator is reset and kept for the next
//! thread that needs one. The lists the card may still run hold their
//! leases, and only those: that is what keeps an allocator from being reset
//! under them, whichever thread recorded, submitted or landed them.

use std::cell::RefCell;
use std::sync::atomic::{
    AtomicBool, AtomicU32, AtomicU64,
    Ordering::{Acquire, Relaxed, Release},
};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;

/// The kinds of allocator: direct lists, copy queue lists, and compute queue lists.
pub(crate) const DIRECT: usize = 0;
pub(crate) const COPY: usize = 1;
pub(crate) const COMPUTE: usize = 2;
const KINDS: [D3D12_COMMAND_LIST_TYPE; 3] = [
    D3D12_COMMAND_LIST_TYPE_DIRECT,
    D3D12_COMMAND_LIST_TYPE_COPY,
    D3D12_COMMAND_LIST_TYPE_COMPUTE,
];

/// One allocator and what it is used for.
struct Pooled {
    allocator: ID3D12CommandAllocator,
    kind: usize,
    /// An exclusive native recording. Check busy allocators without
    /// acquiring their lease-state locks.
    recording: AtomicBool,
    state: Mutex<State>,
    /// Resets since it was made ([`recycle_after`]).
    resets: AtomicU32,
}

/// After how many resets an allocator is let go instead of kept; 0: kept for good.
/// `BOGDY_ALLOCATOR_RECYCLE`: the count, `0` never. Not set: 2048 under Wine (Linux, Proton),
/// never on Windows (unchanged there).
///
/// Under vkd3d-proton an allocator is a `VkCommandPool`: its reset keeps every command buffer it ever
/// had, each at the largest size it reached, and only destroying the pool gives that memory back.
/// Kept for good, the allocators then hold more and more card memory (issue #41: RADV, about 4 GB more
/// in an hour). Making one again costs little there, about one a second at 2048.
fn recycle_after() -> u32 {
    static AFTER: OnceLock<u32> = OnceLock::new();
    *AFTER.get_or_init(|| {
        let after =
            recycle_after_for(bogdy_core::switches::var("BOGDY_ALLOCATOR_RECYCLE").as_deref(), crate::host::on_wine());
        if after > 0 {
            tracing::info!(after, "command allocators: let go after this many resets (BOGDY_ALLOCATOR_RECYCLE)");
        }
        after
    })
}

/// [`recycle_after`] of the switch as set, under Wine or not.
fn recycle_after_for(asked: Option<&str>, wine: bool) -> u32 {
    match asked.map(str::trim).and_then(|s| s.parse::<u32>().ok()) {
        Some(n) => n,
        None if wine => 2048,
        None => 0,
    }
}

// SAFETY: D3D12 allocators may be used from any thread; every use of this
// one (a list opened on it, its reset) is claimed under `state` first, so
// two threads never use it at once.
unsafe impl Send for Pooled {}
// SAFETY: as above.
unsafe impl Sync for Pooled {}

#[derive(Default)]
struct State {
    /// Leases out: lists recorded from it since its reset whose recording
    /// is not done with.
    leases: u32,
    /// In a thread's allocators for the frame ([`Taken`]): lists may still
    /// be opened on it.
    taken: bool,
    /// The last frame a list was opened on it, for the counts.
    frame: u64,
}

impl Drop for Pooled {
    fn drop(&mut self) {
        COUNTS[ALIVE].fetch_sub(1, Relaxed);
    }
}

/// What a list holds of the allocator it was opened on, until its recording
/// is done with: dropped, it gives the allocator back.
pub(crate) struct Lease {
    pooled: Arc<Pooled>,
    /// The list is recording (opened and not closed yet).
    recording: AtomicBool,
}

impl Lease {
    /// The list was closed: the allocator may take another list.
    pub(crate) fn closed(&self) {
        if self.recording.swap(false, Relaxed) {
            self.pooled.recording.store(false, Release);
        }
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let mut state = lock(&self.pooled);
        if *self.recording.get_mut() {
            self.pooled.recording.store(false, Release);
        }
        state.leases -= 1;
        if state.leases == 0 && !state.taken {
            drop(state);
            free(self.pooled.clone());
        }
    }
}

fn lock(pooled: &Pooled) -> std::sync::MutexGuard<'_, State> {
    pooled.state.lock().unwrap_or_else(|e| e.into_inner())
}

/// Allocators reset, with no list recorded from them, by kind.
/// Each with when it was kept and the host fences then (V2.7 `BOGDY_IDLE_SCRATCH_FREE`, `crate::idlefree`;
/// zeros with the switch off).
static FREE: Mutex<[Vec<(Arc<Pooled>, crate::idlefree::Stamp)>; 3]> = Mutex::new([Vec::new(), Vec::new(), Vec::new()]);

/// Resets an allocator no lease and no thread holds and keeps it for reuse.
/// (Nothing else can reach it: no thread takes it, no list is on it.)
fn free(pooled: Arc<Pooled>) {
    // SAFETY: every list recorded from it since its reset gave its lease
    // back: none is recording, and none the card may still run.
    if let Err(e) = unsafe { pooled.allocator.Reset() } {
        crate::host::fail(format_args!("a command allocator did not reset ({e})"));
    }
    COUNTS[RESET].fetch_add(1, Relaxed);
    let after = recycle_after();
    if after > 0 && pooled.resets.fetch_add(1, Relaxed) + 1 >= after {
        // Let go: no thread takes it and no list is on it, so once the caller's lease is gone
        // this is its last reference; its pool and the driver's command memory are freed with it
        // (`Drop` counts it out of ALIVE). Made again at the next need.
        return;
    }
    let kind = pooled.kind;
    let kept = if crate::idlefree::on() { crate::idlefree::stamp() } else { crate::idlefree::Stamp::default() };
    FREE.lock().unwrap_or_else(|e| e.into_inner())[kind].push((pooled, kept));
}

/// V2.7 `BOGDY_IDLE_SCRATCH_FREE` (`crate::idlefree`): the reset allocators kept longest that `may_go` lets
/// go, taken out of [`FREE`]: how many, and the allocators, to be dropped by the caller with no lock held
/// (each one's driver command memory goes with it, as with `BOGDY_ALLOCATOR_RECYCLE`). Only allocators no
/// thread takes and no list is on are ever in `FREE`.
pub(crate) fn take_idle(may_go: &dyn Fn(&crate::idlefree::Stamp) -> bool) -> (u64, Box<dyn Send>) {
    let mut taken = Vec::new();
    {
        let mut free = FREE.lock().unwrap_or_else(|e| e.into_inner());
        for kind in free.iter_mut() {
            take_kept_prefix(kind, |(_, kept)| may_go(kept), &mut taken);
        }
    }
    (taken.len() as u64, Box::new(taken))
}

/// Moves the front of `kept` (the longest kept: the stack gives its last first) to `out` while `may_go`; stops
/// at the first that may not go.
fn take_kept_prefix<T>(kept: &mut Vec<T>, may_go: impl Fn(&T) -> bool, out: &mut Vec<T>) {
    let n = kept.iter().take_while(|k| may_go(k)).count();
    out.extend(kept.drain(..n));
}

/// A thread's allocators for the frame, by kind.
struct Taken {
    frame: u64,
    by_kind: [Vec<Arc<Pooled>>; 3],
}

fn drain_preserving_capacity<T>(items: &mut Vec<T>, mut consume: impl FnMut(T)) {
    for item in items.drain(..) {
        consume(item);
    }
}

#[cfg(test)]
mod tests {
    use super::{drain_preserving_capacity, recycle_after_for, take_kept_prefix};

    /// V2.7 `BOGDY_IDLE_SCRATCH_FREE`: only the longest kept allocators go, and never past one that may not.
    #[test]
    fn idle_take_moves_only_the_longest_kept_prefix() {
        // (id, kept at), in the order they were kept.
        let mut kept = vec![(1, 0), (2, 1), (3, 9), (4, 0)];
        let mut out = Vec::new();
        take_kept_prefix(&mut kept, |&(_, at)| at <= 1, &mut out);
        assert_eq!(out, [(1, 0), (2, 1)]);
        assert_eq!(kept, [(3, 9), (4, 0)]);
        take_kept_prefix(&mut kept, |_| false, &mut out);
        assert_eq!(kept.len(), 2);
    }

    #[test]
    fn should_recycle_allocators_only_under_wine_unless_asked() {
        assert_eq!(recycle_after_for(None, false), 0, "Windows keeps them as before");
        assert_eq!(recycle_after_for(None, true), 2048);
        assert_eq!(recycle_after_for(Some("0"), true), 0);
        assert_eq!(recycle_after_for(Some(" 512 "), false), 512);
        assert_eq!(recycle_after_for(Some("many"), true), 2048, "an unreadable value is the default");
        assert_eq!(recycle_after_for(Some("many"), false), 0);
    }

    #[test]
    fn draining_allocators_keeps_the_per_kind_vector_allocation() {
        let mut allocators = Vec::with_capacity(8);
        allocators.extend([1, 2, 3]);
        let allocation = allocators.as_ptr();
        let capacity = allocators.capacity();
        let mut released = Vec::new();

        drain_preserving_capacity(&mut allocators, |allocator| released.push(allocator));

        assert_eq!(released, [1, 2, 3]);
        assert!(allocators.is_empty());
        assert_eq!(allocators.as_ptr(), allocation);
        assert_eq!(allocators.capacity(), capacity);
    }
}

impl Taken {
    /// The frame moved on (or the thread ends): its allocators take no
    /// more lists, and those with no lease out are reset.
    fn let_go(&mut self) {
        for kind in &mut self.by_kind {
            drain_preserving_capacity(kind, |pooled| {
                let mut state = lock(&pooled);
                state.taken = false;
                if state.leases == 0 {
                    drop(state);
                    free(pooled);
                }
            });
        }
    }
}

impl Drop for Taken {
    fn drop(&mut self) {
        self.let_go();
    }
}

thread_local! {
    static TAKEN: RefCell<Taken> = const { RefCell::new(Taken { frame: 0, by_kind: [Vec::new(), Vec::new(), Vec::new()] }) };
}

/// Opens a list on an allocator of `kind` of this thread's (`with` resets a
/// list onto it, or makes one on it): the lease it holds, and what `with`
/// gave.
fn open_with<T>(
    kind: usize,
    with: impl FnOnce(&ID3D12CommandAllocator) -> windows::core::Result<T>,
) -> windows::core::Result<(Lease, T)> {
    let frame = crate::queue::presented();
    let pooled = if per_list() {
        // Intel Arc (Battlemage) under Windows: one allocator a list keeps each within the first
        // piece of its command memory (page faults otherwise; larp 1.4).
        let p = take(kind, false)?;
        claim(&p, frame);
        Ok(p)
    } else {
        TAKEN
        .try_with(|taken| -> windows::core::Result<Arc<Pooled>> {
            let mut taken = taken.borrow_mut();
            if taken.frame != frame {
                taken.let_go();
                taken.frame = frame;
            }
            let found = taken.by_kind[kind].iter().rev().find(|p| claim(p, frame)).cloned();
            match found {
                Some(p) => Ok(p),
                None => {
                    let p = take(kind, true)?;
                    claim(&p, frame);
                    taken.by_kind[kind].push(p.clone());
                    Ok(p)
                }
            }
        })
        .unwrap_or_else(|_| {
            // The thread is ending: one allocator for this list alone.
            let p = take(kind, false)?;
            claim(&p, frame);
            Ok(p)
        })
    }?;
    let lease = Lease { pooled, recording: AtomicBool::new(true) };
    COUNTS[LISTS].fetch_add(1, Relaxed);
    let made = with(&lease.pooled.allocator)?;
    Ok((lease, made))
}

/// Whether each host list takes its own allocator (`BOGDY_ALLOCATOR_PER_LIST`): on by default on an
/// Intel card under Windows that is not Alchemist, off on every other host.
fn per_list_for(env: Option<&str>, intel: bool, xe_hpg: bool) -> bool {
    match env.map(str::trim) {
        Some("0" | "off" | "false") => false,
        Some("1" | "on" | "true") => true,
        _ => intel && !xe_hpg,
    }
}

fn per_list() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        per_list_for(
            std::env::var("BOGDY_ALLOCATOR_PER_LIST").ok().as_deref(),
            crate::intel::is_windows(),
            crate::intel::is_xe_hpg(),
        )
    })
}

#[cfg(test)]
#[test]
fn only_a_battlemage_host_takes_an_allocator_a_list() {
    assert!(!per_list_for(None, true, true));
    assert!(per_list_for(None, true, false));
    assert!(!per_list_for(None, false, false));
    assert!(per_list_for(Some("1"), false, false));
    assert!(!per_list_for(Some("0"), true, false));
}

/// Claims `pooled` for a list to record on, if none is recording on it.
fn claim(pooled: &Pooled, frame: u64) -> bool {
    if pooled.recording.load(Relaxed) || pooled.recording.swap(true, Acquire) {
        return false;
    }
    let mut state = lock(pooled);
    state.leases += 1;
    if state.frame != frame {
        state.frame = frame;
        COUNTS[USED].fetch_add(1, Relaxed);
    }
    true
}

/// A reset allocator of `kind`, kept or made, taken by a thread (`taken`)
/// or by one list alone.
fn take(kind: usize, taken: bool) -> windows::core::Result<Arc<Pooled>> {
    let kept = FREE.lock().unwrap_or_else(|e| e.into_inner())[kind].pop().map(|(p, _)| p);
    let pooled = match kept {
        Some(p) => p,
        None => {
            let Some(host) = crate::host::host() else {
                return Err(windows::core::Error::empty());
            };
            crate::made::at(if kind == COPY { "copy command allocator" } else { "command allocator" }, 0);
            // SAFETY: plain object creation.
            let allocator: ID3D12CommandAllocator = unsafe { host.device.CreateCommandAllocator(KINDS[kind]) }?;
            COUNTS[ALIVE].fetch_add(1, Relaxed);
            Arc::new(Pooled {
                allocator,
                kind,
                recording: AtomicBool::new(false),
                state: Mutex::default(),
                resets: AtomicU32::new(0),
            })
        }
    };
    lock(&pooled).taken = taken;
    Ok(pooled)
}

/// Opens the closed list `list`, of `kind`, for recording on one of this
/// thread's allocators: the lease it holds until its recording is done
/// with. The list's earlier submission need not have finished.
pub(crate) fn open(kind: usize, list: &ID3D12GraphicsCommandList) -> windows::core::Result<Lease> {
    // SAFETY: a closed list of ours, onto an allocator of its type no other
    // list is recording on.
    open_with(kind, |allocator| unsafe { list.Reset(allocator, None) }).map(|(lease, ())| lease)
}

/// A new list of `kind`, open for recording on one of this thread's
/// allocators, and its lease.
pub(crate) fn create(kind: usize, device: &ID3D12Device) -> windows::core::Result<(Lease, ID3D12GraphicsCommandList)> {
    // SAFETY: plain object creation, on an allocator of its type no other
    // list is recording on.
    open_with(kind, |allocator| unsafe { device.CreateCommandList(0, KINDS[kind], allocator, None) })
}

/// A new list of `kind`, closed, on no allocator ([`open`] opens it).
pub(crate) fn closed_list(kind: usize, device: &ID3D12Device) -> windows::core::Result<ID3D12GraphicsCommandList> {
    use windows::core::Interface;
    // SAFETY: plain object creation.
    unsafe { device.cast::<ID3D12Device4>()?.CreateCommandList1(0, KINDS[kind], D3D12_COMMAND_LIST_FLAG_NONE) }
}

const USED: usize = 0;
const RESET: usize = 1;
const LISTS: usize = 2;
const SKIPPED: usize = 3;
const ALIVE: usize = 4;
/// Since the last report: allocators a list was opened on in a frame
/// (counted once a frame each), allocator resets, lists opened on them,
/// host lists a submission did not send as they held nothing
/// ([`skipped`]); and allocators alive.
static COUNTS: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];

/// A submission did not send a host list: it was given back with nothing
/// recorded since (a title list submitted again with no reset).
pub(crate) fn skipped() {
    COUNTS[SKIPPED].fetch_add(1, Relaxed);
    NOT_SENT.fetch_add(1, Relaxed);
}

/// As [`skipped`]'s count, taken by the frame line (`crate::emptywork::report`) on its own
/// clock: the allocator report above is a debug line and empties its own.
static NOT_SENT: AtomicU64 = AtomicU64::new(0);

/// Host lists not sent since the last call.
pub(crate) fn take_skipped_lists() -> u64 {
    NOT_SENT.swap(0, Relaxed)
}

/// Since the last report (diagnostics): host lists sent that hold no work
/// by `crate::host::HostList::untouched` (no draw, dispatch, copy, clear,
/// texture state or bottom-of-pipe write; barriers on no texture and state
/// alone do not count).
#[cfg(feature = "diagnostics")]
static UNTOUCHED: AtomicU64 = AtomicU64::new(0);

/// A host list with no work by that measure was sent (diagnostics).
#[cfg(feature = "diagnostics")]
pub(crate) fn sent_untouched() {
    UNTOUCHED.fetch_add(1, Relaxed);
}

/// The report's line, per frame (every build, beside the host objects
/// made).
pub(crate) fn log(frames: f64) {
    let [used, reset, lists, skipped] = [USED, RESET, LISTS, SKIPPED].map(|i| COUNTS[i].swap(0, Relaxed));
    let free = FREE.lock().unwrap_or_else(|e| e.into_inner()).iter().map(Vec::len).sum::<usize>();
    #[cfg(feature = "diagnostics")]
    let untouched = format!(
        "; host lists sent that hold no work (no draw, dispatch, copy, clear, texture state or bottom-of-pipe write) {:.1}",
        UNTOUCHED.swap(0, Relaxed) as f64 / frames
    );
    #[cfg(not(feature = "diagnostics"))]
    let untouched = "";
    tracing::debug!(
        "command allocators a frame: {:.1} recorded into, {:.1} lists opened on them ({:.1} an allocator), {:.1} reset; \
         {} alive, {free} of them reset and free; host lists not sent as they held nothing {:.1}{untouched}",
        used as f64 / frames,
        lists as f64 / frames,
        lists as f64 / used.max(1) as f64,
        reset as f64 / frames,
        COUNTS[ALIVE].load(Relaxed),
        skipped as f64 / frames,
    );
}
