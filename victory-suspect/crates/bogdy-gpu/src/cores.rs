//! Optional CPU-set placement. Title workers register when they start.
//! The watcher leaves short-lived threads and title-managed affinities alone.
use std::sync::OnceLock;

/// One processor set of the system, as `GetSystemCpuSetInformation` says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Set {
    id: u32,
    group: u16,
    core: u8,
    class: u8,
    /// `LastLevelCacheIndex`: sets under one L3 share it.
    llc: u8,
}
/// `GetThreadSelectedCpuSets` / `SetThreadSelectedCpuSets`, looked up at run time:
/// Wine lacks the first, and a static import of a missing name aborts the process
/// at load. Without them, [`api::available`] is false and the placement stays off.
mod api {
    use std::ffi::c_void;
    use std::sync::OnceLock;

    type GetFn = unsafe extern "system" fn(*mut c_void, *mut u32, u32, *mut u32) -> i32;
    type SetFn = unsafe extern "system" fn(*mut c_void, *const u32, u32) -> i32;

    fn table() -> &'static (Option<GetFn>, Option<SetFn>) {
        static TABLE: OnceLock<(Option<GetFn>, Option<SetFn>)> = OnceLock::new();
        TABLE.get_or_init(|| {
            use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
            let mut get = None;
            let mut set = None;
            for module in [c"kernelbase.dll", c"kernel32.dll"] {
                // SAFETY: plain lookups in modules that are always loaded; the
                // signatures are the documented ones.
                unsafe {
                    let m = GetModuleHandleA(module.as_ptr().cast());
                    if m.is_null() {
                        continue;
                    }
                    if get.is_none() {
                        get = GetProcAddress(m, c"GetThreadSelectedCpuSets".as_ptr().cast())
                            .map(|p| std::mem::transmute::<_, GetFn>(p));
                    }
                    if set.is_none() {
                        set = GetProcAddress(m, c"SetThreadSelectedCpuSets".as_ptr().cast())
                            .map(|p| std::mem::transmute::<_, SetFn>(p));
                    }
                }
            }
            (get, set)
        })
    }

    /// Both calls exist on this system.
    pub fn available() -> bool {
        let t = table();
        t.0.is_some() && t.1.is_some()
    }

    /// # Safety
    /// `handle` a thread handle with query rights; `ids` valid for `len` ids.
    pub unsafe fn get(handle: *mut c_void, ids: *mut u32, len: u32, count: *mut u32) -> bool {
        match table().0 {
            // SAFETY: the caller's contract.
            Some(f) => unsafe { f(handle, ids, len, count) != 0 },
            None => false,
        }
    }

    /// # Safety
    /// `handle` a thread handle with set rights; `ids` valid for `len` ids.
    pub unsafe fn set(handle: *mut c_void, ids: *const u32, len: u32) -> bool {
        match table().1 {
            // SAFETY: the caller's contract.
            Some(f) => unsafe { f(handle, ids, len) != 0 },
            None => false,
        }
    }
}
fn select(ids: &[u32]) -> bool {
    use windows_sys::Win32::System::Threading::GetCurrentThread;
    // SAFETY: our own thread (pseudo handle) and the system's own set ids.
    unsafe { api::set(GetCurrentThread(), ids.as_ptr(), ids.len() as u32) }
}

fn main_core(sets: &[Set]) -> Option<usize> {
    let best = sets.iter().map(|s| s.class).max()?;
    let mut cores: Vec<_> = sets
        .iter()
        .filter(|s| s.group == 0 && s.class == best)
        .map(|s| (s.llc, s.core))
        .collect();
    cores.sort_unstable();
    let logical = cores.len();
    cores.dedup();
    if cores.len() < 6 || logical == cores.len() {
        return None;
    }
    let (_, core) = cores
        .windows(2)
        .rev()
        .find(|pair| pair[0].0 == pair[1].0)
        .map(|pair| pair[1])
        .or_else(|| cores.last().copied())?;
    Some(core.into())
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Off,
    Main,
    Busiest,
}

/// NVIDIA path, experimental: `SUSPECT_NV_CORE_THREADS` on an NVIDIA card,
/// `1`/`main` or `busiest` (unset: off).
fn requested_nv(word: &str, vendor: Option<u32>) -> Mode {
    if vendor != Some(crate::vendor::NVIDIA) {
        return Mode::Off;
    }
    parse_mode(word)
}

fn parse_mode(word: &str) -> Mode {
    match word.trim().to_ascii_lowercase().as_str() {
        "1" | "main" => Mode::Main,
        "busiest" => Mode::Busiest,
        _ => Mode::Off,
    }
}

fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| {
        let vendor = crate::vendor::card_vendor();
        let mode = bogdy_core::switches::var("SUSPECT_NV_CORE_THREADS").map_or(Mode::Off, |w| requested_nv(&w, vendor));
        if mode != Mode::Off && !api::available() {
            tracing::info!("SUSPECT_NV_CORE_THREADS: this system has no thread processor-set calls; placement off");
            return Mode::Off;
        }
        if mode != Mode::Off {
            tracing::info!(?mode, "cores: the title's main thread on a core of its own (SUSPECT_NV_CORE_THREADS, NVIDIA, experimental)");
        }
        mode
    })
}

pub fn core_threads_main() -> bool {
    mode() != Mode::Off
}

fn core_threads_busiest() -> bool {
    mode() == Mode::Busiest
}

/// Open only a thread of this process. Windows can reuse an exited thread's ID.
fn local_thread(access: u32, id: u32) -> *mut std::ffi::c_void {
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcessId, GetProcessIdOfThread, OpenThread,
    };
    // SAFETY: the handle grants query rights. The caller closes a successful lookup.
    unsafe {
        let h = OpenThread(access, 0, id);
        if !h.is_null() && GetProcessIdOfThread(h) != GetCurrentProcessId() {
            windows_sys::Win32::Foundation::CloseHandle(h);
            return std::ptr::null_mut();
        }
        h
    }
}
/// Watcher passes (2 s each) over which `busiest` measures title threads.
const BUSIEST_WINDOW: u32 = 5;
/// How much more CPU (as a fraction) a title thread must have used over a
/// window than the core's holder to take the core over.
const BUSIEST_MARGIN: f64 = 0.15;
/// The least CPU over a window (100 ns units: 10 % of one processor for
/// 10 s) for a thread to take the core over.
const BUSIEST_LEAST: u64 = 10_000_000;

/// Of the title threads' CPU over a window (`(thread, 100 ns used)`), the
/// one that takes the core from `holder`, if one does
/// (`SUSPECT_CORE_THREADS=busiest`).
fn busiest_pick(used: &[(u32, u64)], holder: u32) -> Option<u32> {
    let &(top, most) = used
        .iter()
        .max_by_key(|&&(t, n)| (n, std::cmp::Reverse(t)))?;
    let held = used
        .iter()
        .find(|&&(t, _)| t == holder)
        .map_or(0, |&(_, n)| n);
    (top != holder && most >= BUSIEST_LEAST && most as f64 > held as f64 * (1.0 + BUSIEST_MARGIN))
        .then_some(top)
}

/// CPU a thread used since it started (kernel + user, 100 ns units).
fn thread_cpu(handle: *mut std::ffi::c_void) -> Option<u64> {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::GetThreadTimes;
    let zero = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
    // SAFETY: a thread handle with query rights; four FILETIMEs to fill.
    if unsafe { GetThreadTimes(handle, &mut created, &mut exited, &mut kernel, &mut user) } == 0 {
        return None;
    }
    let n = |t: FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
    Some(n(kernel) + n(user))
}

/// Threads the title made (or ours that run its code), never placed.
static TITLE_THREADS: std::sync::Mutex<Vec<u32>> = std::sync::Mutex::new(Vec::new());
/// A thread the title made, or one of ours that runs title code
/// (`placement::title_thread`). Nothing unless `SUSPECT_CORE_THREADS=main`.
pub fn core_threads_title(thread: u32) {
    if thread == 0 || !core_threads_main() {
        return;
    }
    let mut known = TITLE_THREADS.lock().unwrap_or_else(|e| e.into_inner());
    if !known.contains(&thread) {
        known.push(thread);
    }
}

/// Called first by the title's main thread. With `SUSPECT_CORE_THREADS=main`
/// it takes its core and the watcher starts.
pub fn core_threads_main_started() {
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    if !core_threads_main() {
        return;
    }
    // SAFETY: no arguments.
    let thread = unsafe { GetCurrentThreadId() };
    core_threads_title(thread);
    let sets = cpu_sets();
    let Some(core) = main_core(&sets) else {
        tracing::info!(
            "SUSPECT_CORE_THREADS=main: no core of its own on this processor (fewer than six cores or no SMT)"
        );
        return;
    };
    let Some((own, others)) = split_core(&sets, core) else {
        tracing::info!(
            core,
            "SUSPECT_CORE_THREADS=main: the plan's core is not among the processor sets; nothing placed"
        );
        return;
    };

    let ok = select(&own);
    if !ok {
        return;
    }
    tracing::info!(thread, core, own = ?own, ok, "SUSPECT_CORE_THREADS=main: the title's main thread has a core of its own");
    if core_threads_busiest() {
        tracing::info!(
            window_s = BUSIEST_WINDOW * WATCH_EVERY.as_secs() as u32,
            "SUSPECT_CORE_THREADS=busiest: the core moves to the busiest title thread after each window"
        );
    }
    if let Err(error) = std::thread::Builder::new()
        .name("bogdy-core-threads".into())
        .spawn(move || watch(thread, own, others))
    {
        tracing::warn!(%error, "SUSPECT_CORE_THREADS=main: no watcher thread; only the main thread is placed");
    }
}

/// The set ids of core `core` (fastest class, group 0) and all the others.
fn split_core(sets: &[Set], core: usize) -> Option<(Vec<u32>, Vec<u32>)> {
    let best = sets.iter().map(|s| s.class).max()?;
    let is_own = |s: &&Set| s.group == 0 && s.class == best && usize::from(s.core) == core;
    let own: Vec<u32> = sets.iter().filter(is_own).map(|s| s.id).collect();
    let others: Vec<u32> = sets.iter().filter(|s| !is_own(s)).map(|s| s.id).collect();
    (!own.is_empty() && !others.is_empty()).then_some((own, others))
}

/// A thread's selected CPU Set ids (empty: none, it may run anywhere).
fn selected(handle: *mut std::ffi::c_void) -> Option<Vec<u32>> {
    let mut ids = vec![0u32; 64];
    let mut count = 0u32;
    // SAFETY: a thread handle with query rights and a buffer of `ids.len()`.
    let ok = unsafe { api::get(handle, ids.as_mut_ptr(), ids.len() as u32, &mut count) };
    if !ok {
        return None;
    }
    ids.truncate(count as usize);
    Some(ids)
}

/// The set a thread of ours should have: `others` when it has none, its
/// own without `own` otherwise (`None`: as it is, or nothing would remain).
fn set_for_ours(current: &[u32], own: &[u32], others: &[u32]) -> Option<Vec<u32>> {
    if current.is_empty() {
        return Some(others.to_vec());
    }
    if !current.iter().any(|id| own.contains(id)) {
        return None;
    }
    let kept: Vec<u32> = current
        .iter()
        .copied()
        .filter(|id| !own.contains(id))
        .collect();
    (!kept.is_empty()).then_some(kept)
}

/// The process's threads now.
fn process_threads() -> Vec<u32> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    let mut threads = Vec::new();
    // SAFETY: a snapshot of the system's threads, walked with a sized entry
    // and closed.
    unsafe {
        let process = GetCurrentProcessId();
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return threads;
        }
        let mut entry: THREADENTRY32 = std::mem::zeroed();
        entry.dwSize = size_of::<THREADENTRY32>() as u32;
        let mut more = Thread32First(snapshot, &mut entry) != 0;
        while more {
            if entry.th32OwnerProcessID == process {
                threads.push(entry.th32ThreadID);
            }
            more = Thread32Next(snapshot, &mut entry) != 0;
        }
        CloseHandle(snapshot);
    }
    threads
}

const WATCH_EVERY: std::time::Duration = std::time::Duration::from_secs(2);
/// A report line at most every this many passes (30 s), when something changed.
const WATCH_REPORT_PASSES: u32 = 15;

/// The watcher of `SUSPECT_CORE_THREADS=main` (see [`core_threads_main`]).
fn watch(main: u32, own: Vec<u32>, others: Vec<u32>) {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        THREAD_QUERY_LIMITED_INFORMATION, THREAD_SET_LIMITED_INFORMATION,
    };
    let access = THREAD_QUERY_LIMITED_INFORMATION | THREAD_SET_LIMITED_INFORMATION;
    // SAFETY: a thread of this process; the handle is kept for its life.
    let mut main_handle = local_thread(access, main);
    if main_handle.is_null() {
        return;
    }
    // `busiest`: the thread holding the core, the set it had before, and
    // the title threads' CPU at the window's start.
    let busiest = core_threads_busiest();
    let mut holder = main;
    let mut holder_before: Vec<u32> = Vec::new();
    let mut window_start: Vec<(u32, u64)> = Vec::new();
    let mut moves = 0u64;
    // Threads seen once (placed at the second sighting) and those done.
    let mut seen_ids = Vec::new();
    let mut seen_once: Vec<u32> = Vec::new();
    let mut done: Vec<u32> = Vec::new();
    let (mut placed, mut refused, mut main_reset) = (0u64, 0u64, 0u64);
    let mut passes = 0u32;
    let mut said = (u64::MAX, u64::MAX, u64::MAX);
    loop {
        std::thread::sleep(WATCH_EVERY);
        passes += 1;
        // The main thread keeps its core (the title may have moved it).
        if !main_handle.is_null()
            && let Some(current) = selected(main_handle)
            && current != own
        {
            // SAFETY: the main thread's handle with set rights; system set ids.
            if unsafe { api::set(main_handle, own.as_ptr(), own.len() as u32) }
            {
                main_reset += 1;
            }
        }
        let now = process_threads();
        if now.is_empty() {
            continue;
        }
        let title = {
            let mut ids = TITLE_THREADS.lock().unwrap_or_else(|e| e.into_inner());
            ids.retain(|id| now.contains(id) || !seen_ids.contains(id));
            seen_ids = now.clone();
            ids.clone()
        };
        if busiest && passes.is_multiple_of(BUSIEST_WINDOW) {
            let at_end = title_cpu(&title, access);
            let used: Vec<(u32, u64)> = at_end
                .iter()
                .filter_map(|&(t, n)| {
                    window_start
                        .iter()
                        .find(|&&(s, _)| s == t)
                        .map(|&(_, m)| (t, n.saturating_sub(m)))
                })
                .collect();
            if let Some(next) = busiest_pick(&used, holder) {
                // SAFETY: a thread of this process; closed when it leaves the core.
                let next_handle = local_thread(access, next);
                if !next_handle.is_null() {
                    let next_before = selected(next_handle).unwrap_or_default();
                    // SAFETY: handles with set rights; system set ids (none: any processor).
                    let ok = unsafe {
                        api::set(next_handle, own.as_ptr(), own.len() as u32)
                    };
                    if ok {
                        if !main_handle.is_null() {
                            // SAFETY: as above.
                            unsafe {
                                api::set(
                                    main_handle,
                                    holder_before.as_ptr(),
                                    holder_before.len() as u32,
                                );
                                CloseHandle(main_handle);
                            }
                        }
                        let ms = |t: u32| {
                            used.iter()
                                .find(|&&(u, _)| u == t)
                                .map_or(0, |&(_, n)| n / 10_000)
                        };
                        moves += 1;
                        tracing::info!(
                            from = holder,
                            to = next,
                            from_ms = ms(holder),
                            to_ms = ms(next),
                            window_s = BUSIEST_WINDOW * WATCH_EVERY.as_secs() as u32,
                            moves,
                            "SUSPECT_CORE_THREADS=busiest: the core of its own moves to the busiest title thread"
                        );
                        (main_handle, holder, holder_before) = (next_handle, next, next_before);
                    } else {
                        // SAFETY: opened above.
                        unsafe { CloseHandle(next_handle) };
                    }
                }
            }
            window_start = at_end;
        } else if busiest && window_start.is_empty() {
            window_start = title_cpu(&title, access);
        }
        done.retain(|t| now.contains(t));
        let mut next_once = Vec::new();
        for &t in &now {
            if t == main || t == holder || done.contains(&t) || title.contains(&t) {
                continue;
            }
            if !seen_once.contains(&t) {
                next_once.push(t);
                continue;
            }
            done.push(t);
            // SAFETY: a thread of this process, closed below.
            let handle = local_thread(access, t);
            if handle.is_null() {
                refused += 1;
                continue;
            }
            if let Some(current) = selected(handle)
                && let Some(set) = set_for_ours(&current, &own, &others)
            {
                // SAFETY: the handle has set rights; system set ids.
                if unsafe { api::set(handle, set.as_ptr(), set.len() as u32) }
                {
                    placed += 1;
                } else {
                    refused += 1;
                }
            }
            // SAFETY: opened above.
            unsafe { CloseHandle(handle) };
        }
        seen_once = next_once;
        let state = (placed, refused, main_reset);
        // The first placements at once, then at most every 30 s.
        if state != said && (passes <= 2 || passes.is_multiple_of(WATCH_REPORT_PASSES)) {
            said = state;
            tracing::info!(
                placed,
                refused,
                main_reset,
                title_threads = title.len(),
                threads = now.len(),
                "SUSPECT_CORE_THREADS=main: our threads kept off the main thread's core"
            );
        }
    }
}

/// The CPU each of `threads` used so far (`busiest`): those that could be
/// opened.
fn title_cpu(threads: &[u32], access: u32) -> Vec<(u32, u64)> {
    use windows_sys::Win32::Foundation::CloseHandle;

    threads
        .iter()
        .filter_map(|&t| {
            // SAFETY: a thread of this process, closed below.
            let handle = local_thread(access, t);
            if handle.is_null() {
                return None;
            }
            let used = thread_cpu(handle);
            // SAFETY: opened above.
            unsafe { CloseHandle(handle) };
            used.map(|n| (t, n))
        })
        .collect()
}

/// The system's processor sets: each one's id, group, core and efficiency
/// class. (`cpu_sets` of ReVIctory's `cores.rs` at 190cc364, kept to what the
/// lane needs, all groups.)
fn cpu_sets() -> Vec<Set> {
    use windows_sys::Win32::System::SystemInformation::{
        GetSystemCpuSetInformation, SYSTEM_CPU_SET_INFORMATION,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut bytes = 0u32;
    // SAFETY: a size query, then the call into a buffer of that size.
    unsafe {
        GetSystemCpuSetInformation(std::ptr::null_mut(), 0, &mut bytes, GetCurrentProcess(), 0)
    };
    let mut buffer = vec![0u64; (bytes as usize).div_ceil(8).max(1)];
    // SAFETY: as above; the buffer holds `bytes` bytes, aligned for the records.
    let ok = unsafe {
        GetSystemCpuSetInformation(
            buffer.as_mut_ptr().cast(),
            bytes,
            &mut bytes,
            GetCurrentProcess(),
            0,
        )
    };
    let mut sets = Vec::new();
    let mut at = 0usize;
    while ok != 0 && at + size_of::<SYSTEM_CPU_SET_INFORMATION>() <= bytes as usize {
        // SAFETY: a record inside the buffer; each says its own size.
        let info = unsafe {
            &*(buffer
                .as_ptr()
                .cast::<u8>()
                .add(at)
                .cast::<SYSTEM_CPU_SET_INFORMATION>())
        };
        if info.Size == 0 {
            break;
        }
        // SAFETY: the record's type is CpuSet (the only one there is).
        let set = unsafe { &info.Anonymous.CpuSet };
        sets.push(Set {
            id: set.Id,
            group: set.Group,
            core: set.CoreIndex,
            class: set.EfficiencyClass,
            llc: set.LastLevelCacheIndex,
        });
        at += info.Size as usize;
    }
    sets
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_look_up_the_processor_set_calls_at_run_time() {
        // Windows 10+ has both; where one is missing (Wine) `mode()` falls to Off.
        assert!(api::available());
        let mut ids = [0u32; 64];
        let mut count = 0u32;
        // SAFETY: the current thread's pseudo handle and a buffer of 64 ids.
        let ok = unsafe {
            api::get(
                windows_sys::Win32::System::Threading::GetCurrentThread(),
                ids.as_mut_ptr(),
                ids.len() as u32,
                &mut count,
            )
        };
        assert!(ok);
    }

    #[test]
    fn should_move_the_core_to_a_much_busier_title_thread() {
        // title-main waits (0.4 s of 10 s), a worker runs 6 s.
        let used = [(1, 4_000_000), (2, 60_000_000), (3, 30_000_000)];
        assert_eq!(busiest_pick(&used, 1), Some(2));
    }

    #[test]
    fn should_keep_the_core_when_the_holder_is_about_as_busy() {
        let used = [(1, 55_000_000), (2, 60_000_000)];
        assert_eq!(busiest_pick(&used, 1), None, "within the margin");
        assert_eq!(busiest_pick(&used, 2), None, "the holder is the busiest");
        assert_eq!(
            busiest_pick(&[(1, 0), (2, 5_000_000)], 1),
            None,
            "below the least"
        );
        assert_eq!(busiest_pick(&[], 1), None);
    }

    #[test]
    fn should_take_the_core_from_a_holder_that_ended() {
        assert_eq!(busiest_pick(&[(2, 20_000_000)], 9), Some(2));
    }

    /// `cores` cores of two logical processors, one class, group 0.
    fn smt(cores: u8) -> Vec<Set> {
        (0..cores * 2)
            .map(|i| Set {
                id: 0x100 + u32::from(i),
                group: 0,
                core: i / 2,
                class: 0,
                llc: 0,
            })
            .collect()
    }

    /// A Ryzen 5 3600X: six cores of two processors, cores 0-2 under one L3
    /// (processors 0-5), 3-5 under the other (6-11).
    fn zen2_3600() -> Vec<Set> {
        (0..12u8)
            .map(|i| Set {
                id: 0x100 + u32::from(i),
                group: 0,
                core: i / 2,
                class: 0,
                llc: if i < 6 { 0 } else { 6 },
            })
            .collect()
    }
    #[test]
    fn should_split_the_main_core_from_the_rest() {
        let (own, others) = split_core(&zen2_3600(), 5).expect("a split");
        assert_eq!(own, vec![0x10A, 0x10B]);
        assert_eq!(others.len(), 10);
        assert!(split_core(&zen2_3600(), 9).is_none());
    }

    #[test]
    fn should_keep_ours_off_the_main_core() {
        let own = [0x10A, 0x10B];
        let others: Vec<u32> = (0x100..0x10A).collect();
        assert_eq!(set_for_ours(&[], &own, &others), Some(others.clone()));
        // A CCX-placed thread on the hot complex loses only the main core.
        assert_eq!(
            set_for_ours(&[0x106, 0x107, 0x10A, 0x10B], &own, &others),
            Some(vec![0x106, 0x107])
        );
        assert_eq!(set_for_ours(&[0x100, 0x101], &own, &others), None);
        assert_eq!(set_for_ours(&[0x10A], &own, &others), None);
    }

    #[test]
    fn should_place_the_main_thread_on_nvidia_only_by_its_own_switch() {
        use crate::vendor::{AMD, INTEL, NVIDIA};
        // The NVIDIA switch: NVIDIA only.
        assert_eq!(requested_nv("main", Some(NVIDIA)), Mode::Main);
        assert_eq!(requested_nv(" BUSIEST ", Some(NVIDIA)), Mode::Busiest);
        assert_eq!(requested_nv("off", Some(NVIDIA)), Mode::Off);
        assert_eq!(requested_nv("yes", Some(NVIDIA)), Mode::Off);
        for v in [None, Some(AMD), Some(INTEL)] {
            assert_eq!(requested_nv("main", v), Mode::Off);
        }
    }

    #[test]
    fn should_find_a_main_core_on_a_six_core_twelve_thread_ryzen() {
        // The test machine's kind of CPU (one L3, 6 cores, SMT): a core of its own.
        assert!(main_core(&smt(6)).is_some());
    }

    #[test]
    fn placement_requires_six_fast_cores_and_smt() {
        assert_eq!(main_core(&smt(5)), None);
        assert_eq!(main_core(&zen2_3600()), Some(5));
        assert_eq!(main_core(&smt(8)), Some(7));
        assert_eq!(
            main_core(&smt(6).into_iter().step_by(2).collect::<Vec<_>>()),
            None
        );
    }
}
