//! A small crash dump beside the crash log, written from the
//! unhandled-exception report (`BOGDY_CRASH_MINIDUMP`, on unless `0`/`off`).
//!
//! Only what a stack trace needs: the thread list with their registers and
//! stacks cut to the frame pointers (`MiniDumpFilterMemory`), the module list
//! with the paths cut to their file names (`MiniDumpFilterModulePaths`), and
//! no optional data (`MiniDumpWithoutOptionalData`). No heap, no title memory,
//! no environment, no handle data. The file is `crash.dmp` next to the crash
//! log, one only (the next crash replaces it), and one larger than
//! [`MAX_BYTES`] is deleted instead of kept.

use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use windows_sys::Win32::System::Diagnostics::Debug::{
    EXCEPTION_POINTERS, MINIDUMP_EXCEPTION_INFORMATION, MINIDUMP_TYPE, MiniDumpFilterMemory,
    MiniDumpFilterModulePaths, MiniDumpNormal, MiniDumpWithoutOptionalData, MiniDumpWriteDump,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetCurrentProcessId, GetCurrentThreadId};

/// The most the faulting thread waits for the dump (a hung dump must not keep
/// the process from ending).
pub(crate) const WAIT_LIMIT: std::time::Duration = std::time::Duration::from_secs(10);

/// The most a kept dump may weigh.
pub(crate) const MAX_BYTES: u64 = 24 << 20;

/// What the dump holds (see the module's note).
pub(crate) const DUMP_TYPE: MINIDUMP_TYPE =
    MiniDumpNormal | MiniDumpFilterMemory | MiniDumpFilterModulePaths | MiniDumpWithoutOptionalData;

/// Whether `value` of `BOGDY_CRASH_MINIDUMP` leaves the dump on: unset or
/// anything but `0` / `off`.
pub(crate) fn switch_on(value: Option<&str>) -> bool {
    value.map(str::trim).is_none_or(|v| v != "0" && !v.eq_ignore_ascii_case("off"))
}

fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| switch_on(std::env::var("BOGDY_CRASH_MINIDUMP").ok().as_deref()))
}

/// Whether `size` bytes of dump are kept.
pub(crate) fn size_kept(size: u64) -> bool {
    size > 0 && size <= MAX_BYTES
}

/// Writes a dump of this process to `path`, for the exception at `info` (null:
/// no exception, the calling thread's state). `thread` is the faulting thread.
/// Returns the size kept, or why not.
///
/// # Safety
/// `info`, if not null, points at the exception being dispatched on `thread`,
/// which stays blocked while this runs.
pub(crate) unsafe fn write_dump(path: &Path, info: *const EXCEPTION_POINTERS, thread: u32) -> Result<u64, String> {
    let file = std::fs::File::create(path).map_err(|e| format!("cannot create the file: {e}"))?;
    let exception = MINIDUMP_EXCEPTION_INFORMATION {
        ThreadId: thread,
        ExceptionPointers: info.cast_mut(),
        ClientPointers: 0,
    };
    // SAFETY: our own process, a file we hold open, and an exception record
    // that lives in the blocked faulting thread's stack.
    let ok = unsafe {
        MiniDumpWriteDump(
            GetCurrentProcess(),
            GetCurrentProcessId(),
            file.as_raw_handle(),
            DUMP_TYPE,
            if info.is_null() { std::ptr::null() } else { &raw const exception },
            std::ptr::null(),
            std::ptr::null(),
        )
    };
    if ok == 0 {
        drop(file);
        let _ = std::fs::remove_file(path);
        return Err(format!("MiniDumpWriteDump failed ({})", std::io::Error::last_os_error()));
    }
    let size = file.metadata().map_or(0, |m| m.len());
    drop(file);
    if !size_kept(size) {
        let _ = std::fs::remove_file(path);
        return Err(format!("{size} bytes, not kept (limit {MAX_BYTES})"));
    }
    Ok(size)
}

/// The dump's file beside the crash log.
pub(crate) fn dump_file(log: &Path) -> std::path::PathBuf {
    log.with_file_name("crash.dmp")
}

/// For an unhandled exception: writes the dump once per process, on a helper
/// thread (the faulting thread may have no stack left), and says what it did
/// as a line for the crash log. `None`: the switch is off or it was done.
///
/// # Safety
/// `info` is the exception being dispatched on the calling thread.
pub(crate) unsafe fn for_unhandled(log: &Path, info: *const EXCEPTION_POINTERS) -> Option<String> {
    static DONE: AtomicBool = AtomicBool::new(false);
    if !enabled() || DONE.swap(true, Ordering::SeqCst) {
        return None;
    }
    let path = dump_file(log);
    // SAFETY: the calling thread's own id.
    let thread = unsafe { GetCurrentThreadId() };
    let info = info as usize;
    // SAFETY: the faulting thread waits below for `WAIT_LIMIT`, so the exception
    // stays alive while the helper works; after the limit the process is
    // already going down and no dump is better than a hang.
    let result = crate::crash::bounded("crash-dump", WAIT_LIMIT, {
        let path = path.clone();
        move || unsafe { write_dump(&path, info as *const EXCEPTION_POINTERS, thread) }
    })
    .unwrap_or_else(|| Err(format!("no answer in {} s or the dump thread failed; going on without a dump", WAIT_LIMIT.as_secs())));
    Some(match result {
        Ok(size) => format!(
            "  minimal dump: {} ({} KiB; stacks cut to their frame pointers, module paths cut to file names; BOGDY_CRASH_MINIDUMP=0 skips it)",
            path.file_name().and_then(|n| n.to_str()).unwrap_or("crash.dmp"),
            size.div_ceil(1024)
        ),
        Err(why) => format!("  minimal dump: none ({why})"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// DbgHelp is single-threaded: two `MiniDumpWriteDump` calls of the test
    /// threads at once hung the test binary now and then. The tests that
    /// write a dump take this first, so they run one at a time.
    static DUMPING: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn one_dump_at_a_time() -> std::sync::MutexGuard<'static, ()> {
        DUMPING.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    #[test]
    fn the_switch_is_on_unless_off() {
        assert!(switch_on(None));
        assert!(switch_on(Some("1")));
        assert!(switch_on(Some("")));
        assert!(!switch_on(Some("0")));
        assert!(!switch_on(Some(" off ")));
        assert!(!switch_on(Some("OFF")));
    }

    #[test]
    fn a_dump_over_the_limit_or_empty_is_not_kept() {
        assert!(!size_kept(0));
        assert!(size_kept(1));
        assert!(size_kept(MAX_BYTES));
        assert!(!size_kept(MAX_BYTES + 1));
    }

    #[test]
    fn the_dump_type_filters_memory_and_module_paths() {
        // Exactly these three on a normal dump: nothing that adds data
        // segments, full memory, handles, the environment (process thread
        // data), private memory or code.
        assert_eq!(MiniDumpFilterMemory, 0x8);
        assert_eq!(MiniDumpFilterModulePaths, 0x80);
        assert_eq!(MiniDumpWithoutOptionalData, 0x400);
        assert_eq!(DUMP_TYPE, 0x8 | 0x80 | 0x400);
    }

    /// The unhandled-exception path: a dump written by a helper thread for an
    /// exception record of the thread that waits for it, as the filter does.
    #[test]
    fn a_dump_for_an_exception_is_written_from_a_helper_thread() {
        use windows_sys::Win32::System::Diagnostics::Debug::{CONTEXT, EXCEPTION_RECORD, RtlCaptureContext};
        let _one = one_dump_at_a_time();
        let dir = std::env::temp_dir().join(format!("bogdy-minidump-exc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("crash.dmp");
        #[repr(align(16))]
        struct Aligned(CONTEXT);
        // SAFETY: plain data for which all zeros is a value.
        let mut context = Aligned(unsafe { std::mem::zeroed() });
        // SAFETY: fills our context with this thread's state.
        unsafe { RtlCaptureContext(&mut context.0) };
        // SAFETY: as above.
        let mut record: EXCEPTION_RECORD = unsafe { std::mem::zeroed() };
        record.ExceptionCode = 0xC000_0005_u32 as i32;
        let pointers = EXCEPTION_POINTERS { ExceptionRecord: &mut record, ContextRecord: &mut context.0 };
        let (address, thread) = (&raw const pointers as usize, unsafe { GetCurrentThreadId() });
        let helper = {
            let path = path.clone();
            // SAFETY: this thread waits in `join`, so `pointers` lives.
            std::thread::spawn(move || unsafe { write_dump(&path, address as *const EXCEPTION_POINTERS, thread) })
        };
        let size = helper.join().unwrap().expect("a dump");
        eprintln!("exception dump: {size} bytes");
        assert!(size_kept(size), "{size} bytes");
        assert_eq!(&std::fs::read(&path).unwrap()[..4], b"MDMP");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A real dump of this process: small, and without the user's profile
    /// folder in it (module paths and stacks are cut).
    #[test]
    fn a_dump_is_small_and_holds_no_personal_path() {
        let _one = one_dump_at_a_time();
        let dir = std::env::temp_dir().join(format!("bogdy-minidump-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("crash.dmp");
        // SAFETY: no exception, the calling thread.
        let size = unsafe { write_dump(&path, std::ptr::null(), GetCurrentThreadId()) }.expect("a dump");
        assert!(size_kept(size), "{size} bytes");
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[..4], b"MDMP");
        // The profile folder, as ASCII and as UTF-16, in any case.
        let profile = std::env::var("USERPROFILE").unwrap_or_default().to_ascii_lowercase();
        if !profile.is_empty() {
            let wide: Vec<u8> = profile.encode_utf16().flat_map(u16::to_le_bytes).collect();
            let lower: Vec<u8> = bytes.iter().map(u8::to_ascii_lowercase).collect();
            let has = |needle: &[u8]| lower.windows(needle.len()).any(|w| w == needle);
            assert!(!has(profile.as_bytes()), "the profile folder is in the dump (ASCII)");
            // UTF-16 text has a zero after each ASCII letter: lower-case it on the wide form too.
            let wide_lower: Vec<u8> = wide.iter().map(u8::to_ascii_lowercase).collect();
            assert!(!has(&wide_lower), "the profile folder is in the dump (UTF-16)");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
