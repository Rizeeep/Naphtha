//! `SUSPECT_JOIN_WAKE=0|off|report|1|on|all` (default `1`, as LARP More
//! Better v0.7.0 ships `LARP_JOIN_WAKE`; `0` places nothing, as in 1.0.0):
//! when the title's main thread enters a task-graph join
//! (`TaskGraph_WaitAndReset`, title+0x5098940) with the graph not done, job
//! workers sleeping while work sits queued in pools 0 and 1 are woken by the
//! title's own wake loop (`Job_PoolWakeWorkers`, title+0x4da4240), instead
//! of waiting for whatever next signals them.
//!
//! From LMB v0.7.0 as well, each with its switch:
//! - `SUSPECT_JOIN_WAKE_SPILL` (on): with `1`, the work in pool 0 beyond its
//!   workers wakes workers of the pool it spills to;
//! - `SUSPECT_JOIN_WAKE_DESC` (on): the same wake when the main thread is
//!   about to block in the descriptor wait (title+0x5df600, its call at
//!   title+0x5df640);
//! - `SUSPECT_JOIN_WAKE_LEAN` (`1` only): no counts, and the queues read only
//!   as far as the wake needs.
//!
//! Not ported: LMB's raise of the main thread's priority (`LARP_MAIN_PRIO`),
//! and its timing of each join's end (a hook in the middle of the function,
//! through a thunk made for function entries).
//!
//! Only the main thread acts (learned at its world join, title+0x67b774);
//! every site is compared byte for byte before any hook goes in. Ported for
//! VIctory Bogdy V2.2 and brought up to LMB v0.7.0 for VIctory Suspect
//! v1.0.1 (credits in NOTICE.md).

use std::sync::atomic::Ordering::Relaxed;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize};
use std::time::Duration;

use bogdy_loader::callhook::{self, Regs};

/// The one build whose code these are.
const KNOWN_BLAKE3: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Off = 0,
    Report = 1,
    Queued = 2,
    All = 3,
}

impl Mode {
    fn text(self) -> &'static str {
        match self {
            Mode::Off => "0",
            Mode::Report => "report",
            Mode::Queued => "1",
            Mode::All => "all",
        }
    }

    fn wakes(self) -> bool {
        matches!(self, Mode::Queued | Mode::All)
    }
}

// ---- places (image offsets of the retail build b99f876b74d4a77f) ----

const WAIT_RESET: usize = 0x0509_8940;
const WAIT_RESET_PROLOGUE: [u8; 5] = [0x56, 0x48, 0x83, 0xec, 0x20];
/// The join's end (`mov dword [rcx+48h], 0`), compared only: LMB times it.
const WAIT_END: usize = 0x0509_8990;
const WAIT_END_BYTES: [u8; 9] = [0xc7, 0x41, 0x48, 0x00, 0x00, 0x00, 0x00, 0xeb, 0xb3];

const CREATE_POOL: usize = 0x0582_cab0;
const CREATE_POOL_BYTES: [u8; 21] =
    [0x89, 0xc8, 0x49, 0x89, 0xd0, 0x89, 0xca, 0x48, 0x8d, 0x0d, 0x42, 0x32, 0x99, 0x01, 0x48, 0xc1, 0xe0, 0x06, 0x48, 0x01, 0xc1];
const POOL_POP: usize = 0x04d9_d9f0;
const POOL_POP_BYTES: [u8; 33] = [
    0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x20, 0x48, 0x63, 0x79, 0x18, 0x48, 0x85, 0xff, 0x78, 0x44, 0x48, 0x69, 0xdf, 0x08, 0x60, 0x00,
    0x00, 0x48, 0x89, 0xce, 0x48, 0xff, 0xc7, 0x48, 0x8b, 0x4e, 0x08,
];
const QUEUE_EMPTY: usize = 0x04d9_da50;
const QUEUE_EMPTY_BYTES: [u8; 11] = [0x8b, 0x01, 0x8b, 0x49, 0x04, 0x39, 0xc8, 0x0f, 0x94, 0xc0, 0xc3];
const QUEUE_POP: usize = 0x04d9_da60;
const QUEUE_POP_BYTES: [u8; 15] = [0x8b, 0x41, 0x04, 0x41, 0x89, 0xc0, 0x89, 0xc2, 0x41, 0x81, 0xe0, 0xff, 0x07, 0x00, 0x00];
const SIGNAL_PENDING: usize = 0x04da_4200;
const SIGNAL_BYTES: [u8; 60] = [
    0x56, 0x57, 0x48, 0x83, 0xec, 0x28, 0x89, 0xd6, 0x48, 0x89, 0xcf, 0x83, 0xc6, 0x0f, 0xc1, 0xee, 0x04, 0x89, 0xf2, 0xe8, 0x28, 0x00,
    0x00, 0x00, 0x2b, 0x77, 0x14, 0x85, 0xf6, 0x7e, 0x09, 0x48, 0x8b, 0x4f, 0x28, 0x48, 0x85, 0xc9, 0x75, 0x07, 0x48, 0x83, 0xc4, 0x28,
    0x5f, 0x5e, 0xc3, 0x89, 0xf2, 0x48, 0x83, 0xc4, 0x28, 0x5f, 0x5e, 0xe9, 0x04, 0x00, 0x00, 0x00,
];
/// `Job_PoolWakeWorkers` (rcx = pool, edx = workers asked for, busy ones
/// included), compared whole.
const WAKE_WORKERS: usize = 0x04da_4240;
const WAKE_BYTES: [u8; 150] = [
    0x41, 0x56, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xec, 0x20, 0x8b, 0x71, 0x14, 0x48, 0x85, 0xf6, 0x74, 0x79, 0x48, 0x8b, 0x01, 0x39,
    0xf2, 0x49, 0x89, 0xf0, 0x0f, 0x4d, 0xd6, 0x49, 0xc1, 0xe0, 0x06, 0x45, 0x31, 0xc9, 0x66, 0x66, 0x66, 0x2e, 0x0f, 0x1f, 0x84, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x46, 0x8b, 0x54, 0x08, 0x10, 0x49, 0x83, 0xc1, 0x40, 0x44, 0x29, 0xd2, 0x4d, 0x39, 0xc8, 0x75, 0xef, 0x85,
    0xd2, 0x7e, 0x46, 0xbf, 0x01, 0x00, 0x00, 0x00, 0xbb, 0x10, 0x00, 0x00, 0x00, 0x48, 0x8b, 0x01, 0x44, 0x8b, 0x04, 0x18, 0x45, 0x85,
    0xc0, 0x75, 0x20, 0xc7, 0x04, 0x18, 0x01, 0x00, 0x00, 0x00, 0xff, 0xca, 0x49, 0x89, 0xce, 0x48, 0x8b, 0x44, 0x18, 0x08, 0x89, 0xd5,
    0x48, 0x89, 0xc1, 0xe8, 0x7a, 0x16, 0x26, 0xfb, 0x4c, 0x89, 0xf1, 0x89, 0xea, 0x48, 0x39, 0xf7, 0x73, 0x0b, 0x48, 0xff, 0xc7, 0x48,
    0x83, 0xc3, 0x40, 0x85, 0xd2, 0x7f, 0xc4, 0x48, 0x83, 0xc4, 0x20, 0x5b, 0x5d, 0x5f, 0x5e, 0x41, 0x5e, 0xc3,
];

/// The four pool objects (0x40 each) from title+0x71bfd00.
const POOLS: usize = 0x071b_fd00;
const POOL_STRIDE: usize = 0x40;
/// The world join's return address (its call at title+0x67b774): the main thread.
const MAIN_JOIN_RET: u64 = 0x0067_b779;

const DESC_WAIT_FN: usize = 0x005d_f600;
const DESC_WAIT_BODY: [u8; 81] = [
    0x56, 0x48, 0x83, 0xec, 0x20, 0x41, 0x0f, 0xb6, 0xc0, 0x48, 0x8d, 0x04, 0x80, 0x83, 0x7c, 0x81, 0x08, 0x00, 0x78, 0x37, 0x8a, 0x44,
    0x81, 0x10, 0x84, 0xc0, 0x78, 0x2f, 0x0f, 0xb6, 0xc0, 0x48, 0x89, 0xd6, 0xc1, 0xe0, 0x04, 0x8b, 0x0c, 0x02, 0x85, 0xc9, 0x74, 0x1f,
    0x48, 0x01, 0xc6, 0xb9, 0x00, 0x00, 0x00, 0x80, 0xf0, 0x0f, 0xc1, 0x0e, 0x85, 0xc9, 0x74, 0x09, 0x48, 0x8b, 0x4e, 0x08, 0xe8, 0x8b,
    0x8e, 0xb9, 0xff, 0xc7, 0x06, 0x00, 0x00, 0x00, 0x00, 0x48, 0x83, 0xc4, 0x20, 0x5e, 0xc3,
];
const DESC_WAIT_CALL: usize = 0x005d_f640;
const DESC_WAIT_CALL_BYTES: [u8; 5] = [0xe8, 0x8b, 0x8e, 0xb9, 0xff];
/// `WaitForSingleObject(rcx, INFINITE)` through the import table.
const WAIT_THUNK: usize = 0x0017_84d0;
const WAIT_THUNK_BYTES: [u8; 12] = [0xba, 0xff, 0xff, 0xff, 0xff, 0x48, 0xff, 0x25, 0x44, 0xb6, 0x61, 0x06];
/// The known build's image reaches at least past its pool objects.
const IMAGE_AT_LEAST: usize = POOLS + 4 * POOL_STRIDE;

// ---- state ----

static MODE: AtomicU32 = AtomicU32::new(0);
static LEAN: AtomicBool = AtomicBool::new(false);
static SPILL: AtomicBool = AtomicBool::new(false);
static ACTIVE: AtomicBool = AtomicBool::new(false);
static POOLS_OK: AtomicBool = AtomicBool::new(false);
static DESC_ACTIVE: AtomicBool = AtomicBool::new(false);
static BASE: AtomicUsize = AtomicUsize::new(0);
static MAIN_TID: AtomicU32 = AtomicU32::new(0);
static SEEN_MADE: [AtomicBool; 2] = [AtomicBool::new(false), AtomicBool::new(false)];

/// The counts of the 5 s line, in its order.
#[derive(Clone, Copy)]
enum N {
    Joins,
    Queued0,
    QueuedAny,
    CouldHelp,
    WakeCalls,
    Woken0,
    Woken1,
    WokenSpill,
    WouldWake,
    BadPool,
    BadLink,
    BeforeMain,
    DescWaits,
    DescWakeCalls,
}
const COUNT: usize = 14;
static C: [AtomicU64; COUNT] = [const { AtomicU64::new(0) }; COUNT];

fn add(n: N, v: u64) {
    C[n as usize].fetch_add(v, Relaxed);
}

fn mode() -> Mode {
    match MODE.load(Relaxed) {
        1 => Mode::Report,
        2 => Mode::Queued,
        3 => Mode::All,
        _ => Mode::Off,
    }
}

fn parse_mode(raw: Option<&str>) -> Result<Mode, String> {
    match raw.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        None | Some("") | Some("1" | "on" | "true" | "yes") => Ok(Mode::Queued),
        Some("0" | "off" | "false" | "no") => Ok(Mode::Off),
        Some("report") => Ok(Mode::Report),
        Some("all") => Ok(Mode::All),
        Some(other) => Err(other.to_owned()),
    }
}

fn default_on(raw: Option<&str>) -> bool {
    !matches!(raw.map(|v| v.trim().to_ascii_lowercase()).as_deref(), Some("0" | "off" | "false" | "no"))
}

/// `SUSPECT_JOIN_WAKE_LEAN`: only `1`, and only in a mode that wakes.
fn lean_requested(mode: Mode, raw: Option<&str>) -> bool {
    mode.wakes() && raw.map(str::trim) == Some("1")
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct PoolState {
    n: u32,
    busy: u32,
    queued: u32,
}

fn pool_addr(i: usize) -> usize {
    BASE.load(Relaxed) + POOLS + i * POOL_STRIDE
}

/// # Safety
/// `addr` is a readable, aligned u32.
unsafe fn live_u32(addr: usize) -> u32 {
    // SAFETY: by contract.
    unsafe { (*(addr as *const AtomicU32)).load(Relaxed) }
}

struct Header {
    workers: usize,
    queues: usize,
    n: u32,
    levels: usize,
}

fn header(i: usize) -> Option<Header> {
    if !POOLS_OK.load(Relaxed) || i > 3 {
        return None;
    }
    let p = pool_addr(i);
    // SAFETY: the pool objects are in the image's data (compared at
    // install); the arrays they point to are made once at start and kept.
    unsafe {
        let workers = (p as *const usize).read_volatile();
        let queues = ((p + 8) as *const usize).read_volatile();
        let index = ((p + 0x10) as *const u32).read_volatile();
        let n = ((p + 0x14) as *const u32).read_volatile();
        let levels = ((p + 0x18) as *const i32).read_volatile();
        if workers == 0 || queues == 0 || index as usize != i || !(1..=64).contains(&n) || !(0..16).contains(&levels) {
            return None;
        }
        Some(Header { workers, queues, n, levels: levels as usize + 1 })
    }
}

impl Header {
    fn busy(&self) -> u32 {
        // SAFETY: the pool's worker slots (0x40 each, awake word at +0x10).
        (0..self.n as usize).map(|k| unsafe { live_u32(self.workers + k * 0x40 + 0x10) }.min(1)).sum()
    }

    fn snapshot(&self, limit: impl FnOnce(u32) -> u32) -> PoolState {
        let busy = self.busy();
        let queued = queued_from(
            (0..self.levels).map(|l| {
                let q = self.queues + l * 0x6008;
                // SAFETY: the pool's rings (push, pop cursors first).
                unsafe { (live_u32(q), live_u32(q + 4)) }
            }),
            limit(self.n - busy),
        );
        PoolState { n: self.n, busy, queued }
    }
}

/// The cursors' distance counts reserved slots too: the join counts them,
/// unlike the published-prefix check on the wake's side.
fn queued_from(cursors: impl Iterator<Item = (u32, u32)>, limit: u32) -> u32 {
    if limit == 0 {
        return 0;
    }
    let mut total = 0;
    for (push, pop) in cursors {
        let d = push.wrapping_sub(pop);
        if d <= 2048 {
            total += d;
            if total >= limit {
                return limit;
            }
        }
    }
    total
}

fn cursor_limit(m: Mode, lean: bool, i: usize, idle: u32) -> u32 {
    match (lean, m, i) {
        (false, _, _) => u32::MAX,
        (_, Mode::Queued, 0) => idle + 64,
        (_, Mode::Queued, _) => idle,
        _ => 0,
    }
}

type WakeFn = unsafe extern "C" fn(u64, u32);

fn title_wake(pool: usize, ask: u32) {
    // SAFETY: `Job_PoolWakeWorkers` compared whole at install (a later
    // detour of it, `SUSPECT_JOB_FUTEX`, keeps its signature); `pool` passed
    // `header()`.
    unsafe {
        let f: WakeFn = std::mem::transmute::<usize, WakeFn>(BASE.load(Relaxed) + WAKE_WORKERS);
        f(pool as u64, ask);
    }
}

fn thread_id() -> u32 {
    // SAFETY: a plain query.
    unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() }
}

fn cached_tid() -> u32 {
    thread_local! { static OS_TID: u32 = thread_id(); }
    OS_TID.try_with(|&tid| tid).unwrap_or_else(|_| thread_id())
}

fn eligible(main: &AtomicU32, ret_off: u64, tid: impl FnOnce() -> u32, identify: impl FnOnce(u32)) -> bool {
    let learned = main.load(Relaxed);
    if learned != 0 {
        return learned == tid();
    }
    let tid = tid();
    if ret_off != MAIN_JOIN_RET || main.compare_exchange(0, tid, Relaxed, Relaxed).is_err() {
        return false;
    }
    identify(tid);
    true
}

#[cold]
#[inline(never)]
fn identify_main(tid: u32) {
    // LMB raises the thread's priority here (`LARP_MAIN_PRIO`); not ported.
    tracing::info!(tid, "join wake: the title's main thread found at its world join");
}

fn acts_on(main: u32, tid: u32) -> bool {
    main != 0 && main == tid
}

fn lean_wake() {
    let m = mode();
    let plan = std::panic::catch_unwind(|| pool_plan::<true>(m)).unwrap_or_default();
    for (pool, ask) in plan {
        if pool != 0 {
            title_wake(pool, ask);
        }
    }
}

unsafe extern "C" fn lean_entered(regs: *mut Regs) {
    // SAFETY: `callhook`'s saved registers.
    let (graph, ret) = unsafe { ((*regs).rcx, (*regs).ret) };
    if graph == 0 || !ACTIVE.load(Relaxed) {
        return;
    }
    let ret_off = ret.wrapping_sub(BASE.load(Relaxed) as u64);
    // Even an empty world join identifies the main thread.
    if !eligible(&MAIN_TID, ret_off, cached_tid, identify_main) {
        return;
    }
    // SAFETY: the graph the title is about to read +0x48 of; +0xb0 is in the same object.
    if unsafe { ((graph + 0x48) as *const u32).read_unaligned() } != 0 && unsafe { ((graph + 0xb0) as *const u32).read_unaligned() } != 0 {
        lean_wake();
    }
}

unsafe extern "C" fn wait_entered(regs: *mut Regs) {
    if !ACTIVE.load(Relaxed) {
        return;
    }
    // SAFETY: `callhook`'s saved registers.
    let (graph, ret) = unsafe { ((*regs).rcx, (*regs).ret) };
    if graph == 0 {
        return;
    }
    // SAFETY: the title's task graph; +0x48 and +0xb0 are u32 fields of it.
    let (count, nodes) = unsafe { (((graph + 0x48) as *const u32).read_unaligned(), ((graph + 0xb0) as *const u32).read_unaligned()) };
    let ret_off = ret.wrapping_sub(BASE.load(Relaxed) as u64);
    let main = MAIN_TID.load(Relaxed);
    if main == 0 && ret_off != MAIN_JOIN_RET {
        if count != 0 && nodes != 0 {
            add(N::BeforeMain, 1);
        }
        return;
    }
    if !eligible(&MAIN_TID, ret_off, cached_tid, identify_main) || count == 0 || nodes == 0 {
        return;
    }
    let m = mode();
    let plan = std::panic::catch_unwind(|| {
        add(N::Joins, 1);
        pool_plan::<false>(m)
    })
    .unwrap_or_default();
    run_plan(m, &plan, N::WakeCalls);
}

fn merge_spill(plan: &mut [(usize, u32); 3], link: usize, busy: u32, n: u32, excess: u32) -> u32 {
    let ask = (busy + excess).min(n);
    if ask > busy {
        if plan[1].0 == link {
            plan[1].1 = plan[1].1.max(ask);
        } else {
            plan[2] = (link, ask);
        }
    }
    ask.saturating_sub(busy)
}

fn pool_plan<const LEAN_MODE: bool>(m: Mode) -> [(usize, u32); 3] {
    let mut plan = [(0usize, 0u32); 3];
    let s = [0, 1].map(|i| header(i).map(|h| h.snapshot(|idle| cursor_limit(m, LEAN_MODE, i, idle))));
    if !LEAN_MODE {
        for i in 0..2 {
            if s[i].is_some() {
                SEEN_MADE[i].store(true, Relaxed);
            } else if SEEN_MADE[i].load(Relaxed) {
                add(N::BadPool, 1);
            }
        }
        if s[0].is_some_and(|p| p.queued > 0) {
            add(N::Queued0, 1);
        }
        if s.iter().flatten().any(|p| p.queued > 0) {
            add(N::QueuedAny, 1);
        }
        if s.iter().flatten().any(|p| p.queued > 0 && p.busy < p.n) {
            add(N::CouldHelp, 1);
        }
    }
    for i in 0..2 {
        if let Some(p) = s[i] {
            let ask = match m {
                Mode::All => p.n,
                _ => (p.busy + p.queued).min(p.n),
            };
            let wake = ask.saturating_sub(p.busy);
            if m == Mode::Report {
                add(N::WouldWake, u64::from((p.busy + p.queued).min(p.n).saturating_sub(p.busy)));
            } else if wake > 0 {
                plan[i] = (pool_addr(i), ask);
                if !LEAN_MODE {
                    add(if i == 0 { N::Woken0 } else { N::Woken1 }, u64::from(wake));
                }
            }
        }
    }
    if m == Mode::Queued
        && SPILL.load(Relaxed)
        && let Some(p) = s[0]
    {
        let excess = (p.busy + p.queued).saturating_sub(p.n);
        if excess > 0 {
            // SAFETY: pool 0 passed `header()`.
            let link = unsafe { ((pool_addr(0) + 0x28) as *const usize).read_volatile() };
            if link != 0 {
                match (0..4).find(|&k| pool_addr(k) == link) {
                    Some(k) if k != 0 => {
                        // Even a pool sampled above needs its capacity read afresh.
                        if let Some(q) = header(k) {
                            let wake = merge_spill(&mut plan, link, q.busy(), q.n, excess);
                            if !LEAN_MODE && wake > 0 {
                                add(N::WokenSpill, u64::from(wake));
                            }
                        } else if !LEAN_MODE {
                            add(N::BadPool, 1);
                        }
                    }
                    Some(_) => {}
                    None => {
                        static WARNED: AtomicBool = AtomicBool::new(false);
                        if !WARNED.swap(true, Relaxed) {
                            tracing::warn!("join wake: pool 0 spills to an address that is not a pool; ignored");
                        }
                        if !LEAN_MODE {
                            add(N::BadLink, 1);
                        }
                    }
                }
            }
        }
    }
    plan
}

fn run_plan(m: Mode, plan: &[(usize, u32); 3], calls: N) -> bool {
    if !m.wakes() {
        return false;
    }
    let mut woke = false;
    for &(pool, ask) in plan.iter().filter(|p| p.0 != 0) {
        add(calls, 1);
        title_wake(pool, ask);
        woke = true;
    }
    woke
}

/// The wait thunk's signature.
pub type WaitThunk = unsafe extern "system" fn(usize) -> u32;

/// Whether the descriptor wait's call goes through [`desc_wait`].
pub fn descriptor_wait_installed() -> bool {
    DESC_ACTIVE.load(Relaxed)
}

/// In place of the descriptor wait's `call WAIT_THUNK`: the join's wake
/// first, on the main thread only.
///
/// # Safety
/// Placed at the descriptor wait's call; `handle` is the title's.
unsafe extern "system" fn desc_wait(handle: usize) -> u32 {
    if DESC_ACTIVE.load(Relaxed) {
        desc_entered();
    }
    // SAFETY: the thunk compared at install.
    unsafe {
        let wait = std::mem::transmute::<usize, WaitThunk>(BASE.load(Relaxed) + WAIT_THUNK);
        wait(handle)
    }
}

fn desc_entered() {
    if !acts_on(MAIN_TID.load(Relaxed), cached_tid()) {
        return;
    }
    if LEAN.load(Relaxed) {
        lean_wake();
        return;
    }
    let m = mode();
    let plan = std::panic::catch_unwind(|| {
        add(N::DescWaits, 1);
        pool_plan::<false>(m)
    })
    .unwrap_or_default();
    run_plan(m, &plan, N::DescWakeCalls);
}

/// Both the descriptor wait's body and the wait thunk are as known.
///
/// # Safety
/// `base..base + size` is the readable mapped image.
unsafe fn validate_descriptor_site(base: usize, size: usize) -> bool {
    if base == 0 || base.checked_add(size).is_none() {
        return false;
    }
    [(DESC_WAIT_FN, &DESC_WAIT_BODY[..]), (WAIT_THUNK, &WAIT_THUNK_BYTES[..])].into_iter().all(|(off, expected)| {
        // SAFETY: inside the range, checked first.
        off + expected.len() <= size && unsafe { std::slice::from_raw_parts((base + off) as *const u8, expected.len()) } == expected
    })
}

/// # Safety
/// As [`install`].
unsafe fn install_desc_wait(base: usize) {
    // SAFETY: the caller's image.
    if !unsafe { validate_descriptor_site(base, IMAGE_AT_LEAST) } {
        tracing::warn!("join wake (SUSPECT_JOIN_WAKE_DESC): the descriptor wait at title+{DESC_WAIT_FN:#x} is not as known; not placed");
        return;
    }
    // SAFETY: compared above; no title code runs yet.
    if let Err(e) = unsafe { bogdy_loader::call_site(base + DESC_WAIT_CALL, &DESC_WAIT_CALL_BYTES, desc_wait as *const () as usize) } {
        tracing::warn!("join wake (SUSPECT_JOIN_WAKE_DESC): the descriptor wait's call not placed ({e})");
        return;
    }
    DESC_ACTIVE.store(true, Relaxed);
    tracing::info!("join wake (SUSPECT_JOIN_WAKE_DESC): also before the main thread's descriptor wait (title+{DESC_WAIT_CALL:#x}; 0 disables)");
}

/// # Safety
/// `base` is the mapped title image.
unsafe fn verify_sites(base: usize) -> Result<(), String> {
    let checks: [(&str, usize, &[u8]); 8] = [
        ("TaskGraph_WaitAndReset", WAIT_RESET, &WAIT_RESET_PROLOGUE),
        ("its end", WAIT_END, &WAIT_END_BYTES),
        ("Job_CreatePoolN", CREATE_POOL, &CREATE_POOL_BYTES),
        ("Job_PoolPop", POOL_POP, &POOL_POP_BYTES),
        ("the queue-empty test", QUEUE_EMPTY, &QUEUE_EMPTY_BYTES),
        ("Job_QueuePop", QUEUE_POP, &QUEUE_POP_BYTES),
        ("Job_PoolSignalPending", SIGNAL_PENDING, &SIGNAL_BYTES),
        ("Job_PoolWakeWorkers", WAKE_WORKERS, &WAKE_BYTES),
    ];
    for (what, off, want) in checks {
        // SAFETY: inside the mapped image (the caller's promise).
        let found = unsafe { std::slice::from_raw_parts((base + off) as *const u8, want.len()) };
        if found != want {
            return Err(format!("{what} at title+{off:#x} is not as known"));
        }
    }
    Ok(())
}

fn report() {
    let _ = std::thread::Builder::new().name("bogdy-join-wake".into()).spawn(|| {
        let mut before = [0u64; COUNT];
        loop {
            std::thread::sleep(Duration::from_secs(5));
            let now: [u64; COUNT] = std::array::from_fn(|i| C[i].load(Relaxed));
            let d: [u64; COUNT] = std::array::from_fn(|i| now[i].wrapping_sub(before[i]));
            before = now;
            if d[N::Joins as usize] == 0 && d[N::DescWaits as usize] == 0 && d[N::BeforeMain as usize] == 0 {
                continue;
            }
            tracing::info!("{}", line(&d));
        }
    });
}

fn line(d: &[u64; COUNT]) -> String {
    let g = |n: N| d[n as usize];
    format!(
        "join wake per 5 s: main joins={} (queued pool0={} any={} could_help={}) wake_calls={} woken pool0={} pool1={} spill={} would_wake={} | descriptor waits={} wake_calls={} | bad_pool={} bad_link={} before_main={}",
        g(N::Joins),
        g(N::Queued0),
        g(N::QueuedAny),
        g(N::CouldHelp),
        g(N::WakeCalls),
        g(N::Woken0),
        g(N::Woken1),
        g(N::WokenSpill),
        g(N::WouldWake),
        g(N::DescWaits),
        g(N::DescWakeCalls),
        g(N::BadPool),
        g(N::BadLink),
        g(N::BeforeMain),
    )
}

/// Places the join-entry hook for `SUSPECT_JOIN_WAKE` (default `1`) and the
/// descriptor wait's (`SUSPECT_JOIN_WAKE_DESC`), if the build hash and every
/// site match.
///
/// # Safety
/// `base` is the mapped title image and no title code runs yet.
pub unsafe fn install(blake3_hex: &str, base: usize) {
    let m = match parse_mode(std::env::var("SUSPECT_JOIN_WAKE").ok().as_deref()) {
        Ok(Mode::Off) => {
            tracing::info!("join wake (SUSPECT_JOIN_WAKE=0): nothing placed");
            return;
        }
        Ok(m) => m,
        Err(other) => {
            tracing::warn!("join wake (SUSPECT_JOIN_WAKE={other}): not 0, report, 1 or all; nothing placed");
            return;
        }
    };
    if !blake3_hex.eq_ignore_ascii_case(KNOWN_BLAKE3) {
        tracing::debug!("join wake: not the known build; nothing placed");
        return;
    }
    // SAFETY: the caller's mapped image.
    if let Err(why) = unsafe { verify_sites(base) } {
        tracing::warn!("join wake (SUSPECT_JOIN_WAKE): refused: {why}; nothing placed");
        return;
    }
    BASE.store(base, Relaxed);
    POOLS_OK.store(true, Relaxed);
    let lean = lean_requested(m, std::env::var("SUSPECT_JOIN_WAKE_LEAN").ok().as_deref());
    let spill = default_on(std::env::var("SUSPECT_JOIN_WAKE_SPILL").ok().as_deref());
    let entry = if lean { lean_entered } else { wait_entered };
    // SAFETY: `WAIT_RESET` is a function entry (`rsp ≡ 8 mod 16`), compared above.
    if let Err(e) = unsafe { callhook::hook_entry(base + WAIT_RESET, &WAIT_RESET_PROLOGUE, entry) } {
        tracing::warn!("join wake (SUSPECT_JOIN_WAKE): refused: the join's entry not hooked ({e}); nothing placed");
        return;
    }
    MODE.store(m as u32, Relaxed);
    LEAN.store(lean, Relaxed);
    SPILL.store(spill, Relaxed);
    ACTIVE.store(true, Relaxed);
    tracing::info!(
        mode = m.text(),
        lean,
        spill = spill && m == Mode::Queued,
        "join wake (SUSPECT_JOIN_WAKE): placed at the title's task-graph join (main thread only; 0 disables)"
    );
    if default_on(std::env::var("SUSPECT_JOIN_WAKE_DESC").ok().as_deref()) {
        // SAFETY: the caller's promise.
        unsafe { install_desc_wait(base) };
    } else {
        tracing::info!("join wake (SUSPECT_JOIN_WAKE_DESC=0): the descriptor wait as the title's");
    }
    if !lean {
        report();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn join_wake_defaults_to_queued_as_lmb_and_honors_overrides() {
        assert_eq!(parse_mode(None), Ok(Mode::Queued));
        assert_eq!(parse_mode(Some("")), Ok(Mode::Queued));
        assert_eq!(parse_mode(Some(" ON ")), Ok(Mode::Queued));
        assert_eq!(parse_mode(Some("1")), Ok(Mode::Queued));
        assert_eq!(parse_mode(Some("0")), Ok(Mode::Off));
        assert_eq!(parse_mode(Some("off")), Ok(Mode::Off));
        assert_eq!(parse_mode(Some("no")), Ok(Mode::Off));
        assert_eq!(parse_mode(Some("all")), Ok(Mode::All));
        assert_eq!(parse_mode(Some("report")), Ok(Mode::Report));
        assert!(parse_mode(Some("bogus")).is_err());
    }

    #[test]
    fn spill_and_descriptor_switches_default_on_and_zero_turns_them_off() {
        for raw in [None, Some(""), Some("1"), Some("on")] {
            assert!(default_on(raw), "{raw:?}");
        }
        for raw in ["0", " off ", "false", "no", "OFF"] {
            assert!(!default_on(Some(raw)), "{raw}");
        }
    }

    // LMB v0.7.0 `lean_requires_explicit_wake_mode_and_one`.
    #[test]
    fn lean_requires_explicit_wake_mode_and_one() {
        for m in [Mode::Off, Mode::Report, Mode::Queued, Mode::All] {
            assert_eq!(lean_requested(m, Some("1")), m.wakes());
            for raw in [None, Some("0"), Some("on"), Some("2")] {
                assert!(!lean_requested(m, raw));
            }
        }
    }

    // LMB v0.7.0 `cached_identity_tracks_each_thread_and_late_learning`.
    #[test]
    fn cached_identity_tracks_each_thread_and_late_learning() {
        let main = AtomicU32::new(0);
        assert!(!eligible(&main, 0, thread_id, |_| unreachable!()));
        assert_eq!(cached_tid(), thread_id());
        assert!(!acts_on(main.load(Relaxed), cached_tid()));
        let learned = Cell::new(0);
        assert!(eligible(&main, MAIN_JOIN_RET, cached_tid, |tid| learned.set(tid)));
        assert_eq!(learned.get(), thread_id());
        assert!(eligible(&main, 0, cached_tid, |_| unreachable!()));
        std::thread::scope(|scope| {
            scope.spawn(|| {
                assert_eq!(cached_tid(), thread_id());
                assert!(!eligible(&main, MAIN_JOIN_RET, cached_tid, |_| unreachable!()));
            });
        });
    }

    // LMB v0.7.0 `lean_cursor_limits_preserve_capacity_and_spill`.
    #[test]
    fn lean_cursor_limits_preserve_capacity_and_spill() {
        for idle in [0, 1, 8, 64] {
            for i in 0..2 {
                let never = std::iter::from_fn(|| panic!("unexpected cursor load"));
                assert_eq!(queued_from(never, cursor_limit(Mode::All, true, i, idle)), 0);
                let limit = cursor_limit(Mode::Queued, true, i, idle);
                let reads = Cell::new(0);
                let queues = [(1, u32::MAX), (0, 1), (2049, 0), (2048, 0), (10, 0)];
                let full = queued_from(queues.into_iter(), cursor_limit(Mode::Queued, false, i, idle));
                assert_eq!(full, 2060);
                let lean = queued_from(queues.into_iter().inspect(|_| reads.set(reads.get() + 1)), limit);
                assert_eq!(lean.min(idle), full.min(idle));
                if i == 0 {
                    assert_eq!(lean.saturating_sub(idle), 64);
                }
                assert_eq!(reads.get(), if limit == 0 { 0 } else if limit <= 2 { 1 } else { 4 });
            }
        }
        let mut plan = [(10, 8), (20, 4), (0, 0)];
        assert_eq!(merge_spill(&mut plan, 20, 1, 8, 2), 2);
        assert_eq!(plan[1], (20, 4));
        assert_eq!(merge_spill(&mut plan, 20, 6, 8, 64), 2);
        assert_eq!(plan[1], (20, 8));
        assert_eq!(merge_spill(&mut plan, 30, 2, 2, 1), 0);
        assert_eq!(plan[2], (0, 0));
        assert_eq!(merge_spill(&mut plan, 30, 0, 2, 1), 1);
        assert_eq!(plan[2], (30, 1));
    }

    // LMB v0.7.0 `descriptor_requires_whole_body_and_wait_thunk`.
    #[test]
    fn descriptor_requires_whole_body_and_wait_thunk() {
        let size = DESC_WAIT_FN + DESC_WAIT_BODY.len();
        let mut image = vec![0u8; size];
        image[DESC_WAIT_FN..].copy_from_slice(&DESC_WAIT_BODY);
        image[WAIT_THUNK..WAIT_THUNK + WAIT_THUNK_BYTES.len()].copy_from_slice(&WAIT_THUNK_BYTES);
        let base = image.as_ptr() as usize;
        assert!(unsafe { validate_descriptor_site(base, size) });
        assert!(!unsafe { validate_descriptor_site(base, size - 1) });
        for off in [DESC_WAIT_FN, DESC_WAIT_CALL, size - 1, WAIT_THUNK, WAIT_THUNK + 11] {
            image[off] ^= 1;
            assert!(!unsafe { validate_descriptor_site(base, size) });
            image[off] ^= 1;
        }
    }

    // LMB v0.7.0 `descriptor_wait_acts_only_on_the_learned_main_thread`.
    #[test]
    fn descriptor_wait_acts_only_on_the_learned_main_thread() {
        assert!(!acts_on(0, 0));
        assert!(!acts_on(0, 7));
        assert!(!acts_on(7, 8));
        assert!(acts_on(7, 7));
    }

    // LMB v0.7.0 `descriptor_wait_call_is_inside_the_verified_body`.
    #[test]
    fn descriptor_wait_call_is_inside_the_verified_body() {
        let at = DESC_WAIT_CALL - DESC_WAIT_FN;
        assert_eq!(DESC_WAIT_BODY[at..at + 5], DESC_WAIT_CALL_BYTES);
        let rel = i32::from_le_bytes(DESC_WAIT_CALL_BYTES[1..].try_into().unwrap());
        assert_eq!((DESC_WAIT_CALL as i64 + 5 + i64::from(rel)) as usize, WAIT_THUNK);
    }

    #[test]
    fn the_wake_bytes_start_with_the_entry_the_job_futex_detours() {
        // `SUSPECT_JOB_FUTEX` replaces these 16 bytes after this check runs.
        assert_eq!(WAKE_BYTES[..16], [0x41, 0x56, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x8B, 0x71, 0x14, 0x48, 0x85, 0xF6]);
        // And the 1.0.0 prologue check is the head of the whole compare.
        assert_eq!(QUEUE_EMPTY_BYTES[..7], [0x8b, 0x01, 0x8b, 0x49, 0x04, 0x39, 0xc8]);
        assert_eq!(CREATE_POOL_BYTES[..7], [0x89, 0xc8, 0x49, 0x89, 0xd0, 0x89, 0xca]);
    }

    #[test]
    fn the_5_s_line_says_each_count() {
        let d: [u64; COUNT] = std::array::from_fn(|i| i as u64 + 1);
        assert_eq!(
            line(&d),
            "join wake per 5 s: main joins=1 (queued pool0=2 any=3 could_help=4) wake_calls=5 woken pool0=6 pool1=7 spill=8 would_wake=9 | descriptor waits=13 wake_calls=14 | bad_pool=10 bad_link=11 before_main=12"
        );
    }
}
