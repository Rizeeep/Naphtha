//! What the thread that presents and the whole process did between two
//! presents, for the `hitch:` line (`BOGDY_HITCH_MS`). The line's other
//! counters say where our own layers waited; when all of them are about 0
//! (the stop between the menu and the world: 650-830 ms), these say whether
//! the presenting thread was running (`thread_cpu_ms` close to `dt_ms`),
//! blocked or not scheduled (`thread_cpu_ms` far below), whether the rest of
//! the process was busy meanwhile (`proc_cpu_ms`) and whether the title was
//! reading files (`io_read_mb`, `io_reads`). Read only; one call of each
//! query per presented frame, nothing changes without a hitch to report.

/// What a thread and its process had used when read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Reading {
    /// The thread's user + kernel time, in 100 ns units.
    thread: u64,
    /// The process's user + kernel time, in 100 ns units.
    process: u64,
    /// Bytes and operations of reads the process has made.
    read_bytes: u64,
    reads: u64,
    /// The thread this was read on: a delta across two threads means nothing.
    tid: u32,
}

/// What was used between two readings, in microseconds and bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Used {
    pub thread_us: u64,
    pub process_us: u64,
    pub read_bytes: u64,
    pub reads: u64,
}

impl Reading {
    /// The use since `before`. None when the readings come from different
    /// threads or `before` is not a reading (the thread's own time is then
    /// not comparable).
    pub(crate) fn since(self, before: Reading) -> Option<Used> {
        if before == Reading::default() || self.tid != before.tid {
            return None;
        }
        Some(Used {
            thread_us: self.thread.saturating_sub(before.thread) / 10,
            process_us: self.process.saturating_sub(before.process) / 10,
            read_bytes: self.read_bytes.saturating_sub(before.read_bytes),
            reads: self.reads.saturating_sub(before.reads),
        })
    }
}

#[cfg(windows)]
pub(crate) fn read() -> Reading {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetCurrentThread, GetCurrentThreadId, GetProcessIoCounters,
        GetProcessTimes, GetThreadTimes, IO_COUNTERS,
    };
    let ticks = |kernel: FILETIME, user: FILETIME| {
        (u64::from(kernel.dwHighDateTime) << 32 | u64::from(kernel.dwLowDateTime))
            + (u64::from(user.dwHighDateTime) << 32 | u64::from(user.dwLowDateTime))
    };
    let zero = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
    // SAFETY: pseudo-handles of this thread and process, outputs writable for
    // the duration of the synchronous queries.
    unsafe {
        let thread = if GetThreadTimes(
            GetCurrentThread(),
            &mut created,
            &mut exited,
            &mut kernel,
            &mut user,
        ) != 0
        {
            ticks(kernel, user)
        } else {
            return Reading::default();
        };
        let process = if GetProcessTimes(
            GetCurrentProcess(),
            &mut created,
            &mut exited,
            &mut kernel,
            &mut user,
        ) != 0
        {
            ticks(kernel, user)
        } else {
            0
        };
        let mut io: IO_COUNTERS = std::mem::zeroed();
        let have_io = GetProcessIoCounters(GetCurrentProcess(), &mut io) != 0;
        Reading {
            thread,
            process,
            read_bytes: if have_io { io.ReadTransferCount } else { 0 },
            reads: if have_io { io.ReadOperationCount } else { 0 },
            tid: GetCurrentThreadId(),
        }
    }
}

#[cfg(not(windows))]
pub(crate) fn read() -> Reading {
    Reading::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(tid: u32, thread: u64, process: u64, bytes: u64, reads: u64) -> Reading {
        Reading {
            thread,
            process,
            read_bytes: bytes,
            reads,
            tid,
        }
    }

    #[test]
    fn should_report_the_use_between_two_readings_of_one_thread() {
        let before = reading(7, 1_000, 50_000, 4_096, 3);
        let after = reading(7, 11_000, 450_000, 4_096 + 8_388_608, 13);
        let used = after.since(before).expect("same thread");
        assert_eq!(used.thread_us, 1_000);
        assert_eq!(used.process_us, 40_000);
        assert_eq!(used.read_bytes, 8_388_608);
        assert_eq!(used.reads, 10);
    }

    #[test]
    fn should_report_nothing_when_the_thread_changed() {
        let before = reading(7, 1_000, 50_000, 0, 0);
        let after = reading(8, 2_000, 60_000, 0, 0);
        assert_eq!(after.since(before), None);
    }

    #[test]
    fn should_report_nothing_without_a_first_reading() {
        let after = reading(7, 2_000, 60_000, 0, 0);
        assert_eq!(after.since(Reading::default()), None);
    }

    #[test]
    fn should_not_wrap_when_a_counter_goes_back() {
        let before = reading(7, 9_000, 9_000, 100, 10);
        let after = reading(7, 1_000, 1_000, 50, 5);
        assert_eq!(after.since(before), Some(Used::default()));
    }
}
