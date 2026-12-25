//! V2.7 (A6): Windows' commit charge, watched for the log. Diagnostics only,
//! every card: nothing the game does changes.
//!
//! Windows ends a process that cannot commit memory any more, even with RAM
//! free, once the commit charge (memory promised to every process) reaches
//! the commit limit (RAM plus the paging file). On a 16 GB PC with a small
//! fixed paging file that is the usual "closed for lack of memory".
//!
//! - At the start: the limit, RAM and the paging file's share in one line,
//!   and a `notice:` line for the player when less than 8 GB of the limit
//!   comes from a paging file that Windows does not manage (a fixed size, or
//!   none).
//! - Every 5 s, on a thread of its own that sleeps in between: the charge
//!   against the limit. At 90 % or more a warning, once per episode (the
//!   episode ends below 85 %, which is said too).
//! - At the end of the run: the peak of the session in one line.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, Once};
use std::time::{Duration, Instant};

const PERIOD: Duration = Duration::from_secs(5);
/// From this share of the limit in use an episode of pressure starts.
const HIGH_PERCENT: u32 = 90;
/// Below this share an episode ends (hysteresis: one warning per episode).
const CLEAR_PERCENT: u32 = 85;
/// Less of the limit than this above RAM: the paging file is small.
const SMALL_PAGING: u64 = 8 << 30;
const GIB: f64 = (1u64 << 30) as f64;

/// One look at the system's memory, in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Sample {
    committed: u64,
    limit: u64,
    physical: u64,
}

impl Sample {
    fn percent(self) -> Option<u32> {
        (self.limit > 0).then(|| {
            (self.committed.saturating_mul(100) / self.limit).min(u64::from(u32::MAX)) as u32
        })
    }

    /// The part of the limit above RAM: about what the paging files give.
    fn paging(self) -> u64 {
        self.limit.saturating_sub(self.physical)
    }
}

fn gib(bytes: u64) -> f64 {
    bytes as f64 / GIB
}

fn sample() -> Option<Sample> {
    use windows_sys::Win32::System::ProcessStatus::{
        K32GetPerformanceInfo, PERFORMANCE_INFORMATION,
    };
    let mut info = PERFORMANCE_INFORMATION {
        cb: size_of::<PERFORMANCE_INFORMATION>() as u32,
        ..Default::default()
    };
    // SAFETY: the buffer and its size describe a writable PERFORMANCE_INFORMATION.
    if unsafe { K32GetPerformanceInfo(&mut info, info.cb) } == 0 {
        return None;
    }
    let page = info.PageSize as u64;
    Some(Sample {
        committed: (info.CommitTotal as u64).saturating_mul(page),
        limit: (info.CommitLimit as u64).saturating_mul(page),
        physical: (info.PhysicalTotal as u64).saturating_mul(page),
    })
}

/// This process's private commit (what it holds of the charge), in bytes.
fn own_commit() -> Option<u64> {
    use windows_sys::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut counters = PROCESS_MEMORY_COUNTERS {
        cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        ..Default::default()
    };
    // SAFETY: our own process; the buffer and its size describe the counters.
    let ok =
        unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb) } != 0;
    ok.then_some(counters.PagefileUsage as u64)
}

/// How Windows is told to keep its paging files (the registry's
/// `PagingFiles` under Memory Management).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Paging {
    /// Windows picks the size and grows it when needed ("?:\pagefile.sys"
    /// for all drives, or a file with no sizes or sizes `0 0`).
    Managed,
    /// Sizes the user set; the largest the files may grow to, in MB.
    Fixed { max_mb: u64 },
    /// No paging file at all.
    Off,
}

/// The value's entries, as `path [initial_mb max_mb]` each.
fn paging(entries: &[String]) -> Paging {
    let mut max_mb = 0u64;
    let mut files = 0;
    for entry in entries.iter().map(|e| e.trim()).filter(|e| !e.is_empty()) {
        files += 1;
        let mut parts = entry.split_whitespace();
        let path = parts.next().unwrap_or("");
        let sizes: Vec<u64> = parts.filter_map(|p| p.parse().ok()).collect();
        if path.starts_with("?:") || sizes.is_empty() || sizes.iter().all(|&s| s == 0) {
            return Paging::Managed;
        }
        max_mb = max_mb.saturating_add(sizes.last().copied().unwrap_or(0));
    }
    if files == 0 {
        Paging::Off
    } else {
        Paging::Fixed { max_mb }
    }
}

/// The registry's `PagingFiles` entries; `None` if it cannot be read.
fn paging_entries() -> Option<Vec<String>> {
    use windows_sys::Win32::System::Registry::{
        HKEY_LOCAL_MACHINE, RRF_RT_REG_MULTI_SZ, RegGetValueW,
    };
    use windows_sys::core::w;
    let key = w!("SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Memory Management");
    let name = w!("PagingFiles");
    let mut size = 0u32;
    // SAFETY: a size query (no buffer) of a value under a constant key.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key,
            name,
            RRF_RT_REG_MULTI_SZ,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut size,
        )
    };
    if status != 0 || size == 0 {
        return None;
    }
    let mut buffer = vec![0u16; (size as usize).div_ceil(2) + 2];
    let mut bytes = (buffer.len() * 2) as u32;
    // SAFETY: the buffer holds `bytes` bytes.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key,
            name,
            RRF_RT_REG_MULTI_SZ,
            std::ptr::null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    if status != 0 {
        return None;
    }
    buffer.truncate((bytes as usize / 2).min(buffer.len()));
    Some(
        buffer
            .split(|&c| c == 0)
            .filter(|s| !s.is_empty())
            .map(String::from_utf16_lossy)
            .collect(),
    )
}

/// What the start says: the line, and whether it is the player's notice.
fn start_line(s: Sample, paging: Option<Paging>) -> (bool, String) {
    let numbers = format!(
        "commit limit {:.1} GB = {:.1} GB of RAM + about {:.1} GB of paging file, {}% in use",
        gib(s.limit),
        gib(s.physical),
        gib(s.paging()),
        s.percent().unwrap_or(0)
    );
    if s.paging() >= SMALL_PAGING {
        return (false, format!("commit watch: {numbers}"));
    }
    match paging {
        Some(Paging::Managed) => (
            false,
            format!(
                "commit watch: {numbers}; the paging file is small now but Windows manages its size and grows it \
                 when memory runs short (with free disk space)"
            ),
        ),
        other => {
            let set = match other {
                Some(Paging::Off) => "there is no paging file".to_owned(),
                Some(Paging::Fixed { max_mb }) => {
                    format!(
                        "the paging file has a fixed size (at most {:.1} GB)",
                        max_mb as f64 / 1024.0
                    )
                }
                _ => "the paging file looks small".to_owned(),
            };
            (
                true,
                format!(
                    "notice: Windows' paging file is small ({numbers}; {set}). With less than 8 GB of paging file \
                     the game can close for lack of memory once RAM fills up, mostly on PCs with 16 GB or less and in \
                     long sessions. To fix it: Settings > System > About > Advanced system settings > Performance \
                     Settings > Advanced > Virtual memory > Change, tick \"Automatically manage paging file size for \
                     all drives\" (or set a custom size of at least 16384 MB), then restart the PC."
                ),
            )
        }
    }
}

/// What one look changes.
#[derive(Debug, PartialEq)]
enum Event {
    /// An episode starts at `percent`.
    High { percent: u32 },
    /// The episode that started `secs` ago ends at `percent`; its peak.
    Back { percent: u32, peak: u32, secs: u64 },
}

/// The episodes and the session's peak.
#[derive(Debug, Default)]
struct Watch {
    /// The running episode: when it started (seconds of the session) and its peak.
    episode: Option<(u64, u32)>,
    episodes: u32,
    /// The session's peak share, its sample and when (seconds of the session).
    peak: Option<(u32, Sample, u64)>,
}

impl Watch {
    fn look(&mut self, s: Sample, at_secs: u64) -> Option<Event> {
        let percent = s.percent()?;
        if self.peak.is_none_or(|(p, ..)| percent > p) {
            self.peak = Some((percent, s, at_secs));
        }
        match &mut self.episode {
            None if percent >= HIGH_PERCENT => {
                self.episode = Some((at_secs, percent));
                self.episodes += 1;
                Some(Event::High { percent })
            }
            Some((start, peak)) => {
                *peak = (*peak).max(percent);
                if percent < CLEAR_PERCENT {
                    let event = Event::Back {
                        percent,
                        peak: *peak,
                        secs: at_secs.saturating_sub(*start),
                    };
                    self.episode = None;
                    Some(event)
                } else {
                    None
                }
            }
            None => None,
        }
    }

    fn session_line(&self) -> Option<String> {
        let (percent, s, at) = self.peak?;
        Some(format!(
            "commit watch: session peak {percent}% of Windows' commit limit ({:.1} of {:.1} GB) at minute {}; {} \
             episode(s) at {HIGH_PERCENT}% or more",
            gib(s.committed),
            gib(s.limit),
            at / 60,
            self.episodes
        ))
    }
}

static WATCH: Mutex<Option<Watch>> = Mutex::new(None);

fn watch() -> std::sync::MutexGuard<'static, Option<Watch>> {
    WATCH.lock().unwrap_or_else(|e| e.into_inner())
}

/// Starts the watch (once): the start's line, then a look every 5 s.
pub fn start() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let Some(first) = sample() else {
            tracing::info!("commit watch: Windows' memory figures cannot be read; nothing is watched");
            return;
        };
        let paging = if first.paging() < SMALL_PAGING { paging_entries().map(|e| paging(&e)) } else { None };
        match start_line(first, paging) {
            (true, line) => tracing::warn!("{line}"),
            (false, line) => tracing::info!("{line}"),
        }
        *watch() = Some(Watch::default());
        let begun = Instant::now();
        let spawned = std::thread::Builder::new()
            .name("bogdy: commit watch".into())
            .spawn(move || {
                bogdy_tracy::thread_name("bogdy: commit watch");
                loop {
                    std::thread::sleep(PERIOD);
                    let Some(s) = sample() else { continue };
                    let event = watch().as_mut().and_then(|w| w.look(s, begun.elapsed().as_secs()));
                    report(event, s);
                }
            });
        if let Err(e) = spawned {
            tracing::info!(error = %e, "commit watch: its thread could not start; nothing is watched");
        }
    });
}

fn report(event: Option<Event>, s: Sample) {
    match event {
        Some(Event::High { percent }) => {
            let own =
                own_commit().map_or_else(|| "unknown".to_owned(), |b| format!("{:.1} GB", gib(b)));
            tracing::warn!(
                "commit pressure: {percent}% of Windows' commit limit in use ({:.1} of {:.1} GB; this game {own}). \
                 Near 100% Windows refuses memory and the game can close: close other programs, or let Windows \
                 manage the paging file size",
                gib(s.committed),
                gib(s.limit)
            );
        }
        Some(Event::Back {
            percent,
            peak,
            secs,
        }) => {
            tracing::info!("commit pressure: back to {percent}% after {secs} s (peak {peak}%)");
        }
        None => {}
    }
}

/// The session's peak, once, as the run ends (log only).
pub fn session_end() {
    static SAID: AtomicBool = AtomicBool::new(false);
    if SAID.swap(true, Ordering::Relaxed) {
        return;
    }
    if let Some(line) = watch().as_ref().and_then(Watch::session_line) {
        tracing::info!("{line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1 << 30;
    /// A hundredth of the limit of [`at`], so that shares are exact.
    const STEP: u64 = 1 << 28;

    fn at(percent: u64) -> Sample {
        Sample {
            committed: percent * STEP,
            limit: 100 * STEP,
            physical: 16 * GB,
        }
    }

    #[test]
    fn should_warn_once_per_episode_and_end_it_below_85_percent() {
        let mut w = Watch::default();
        assert_eq!(w.look(at(70), 0), None);
        assert_eq!(w.look(at(91), 5), Some(Event::High { percent: 91 }));
        assert_eq!(w.look(at(95), 10), None);
        assert_eq!(
            w.look(at(88), 15),
            None,
            "between 85 and 90 the episode goes on"
        );
        assert_eq!(w.look(at(92), 20), None);
        assert_eq!(
            w.look(at(80), 25),
            Some(Event::Back {
                percent: 80,
                peak: 95,
                secs: 20
            })
        );
        assert_eq!(w.look(at(90), 30), Some(Event::High { percent: 90 }));
        assert_eq!(w.episodes, 2);
        let line = w.session_line().unwrap();
        assert!(line.contains("session peak 95%"), "{line}");
        assert!(line.contains("2 episode(s)"), "{line}");
    }

    #[test]
    fn should_say_nothing_without_a_limit() {
        let mut w = Watch::default();
        assert_eq!(
            w.look(
                Sample {
                    committed: 5,
                    limit: 0,
                    physical: 0
                },
                0
            ),
            None
        );
        assert!(w.session_line().is_none());
    }

    #[test]
    fn should_tell_the_player_only_of_a_small_paging_file_windows_does_not_manage() {
        let big = Sample {
            committed: 10 * GB,
            limit: 32 * GB,
            physical: 16 * GB,
        };
        let small = Sample {
            committed: 10 * GB,
            limit: 20 * GB,
            physical: 16 * GB,
        };
        assert!(!start_line(big, None).0);
        assert!(!start_line(small, Some(Paging::Managed)).0);
        let (notice, line) = start_line(small, Some(Paging::Fixed { max_mb: 4096 }));
        assert!(
            notice && line.starts_with("notice:") && line.contains("fixed size (at most 4.0 GB)"),
            "{line}"
        );
        assert!(
            start_line(small, Some(Paging::Off))
                .1
                .contains("no paging file")
        );
        assert!(
            start_line(small, None).0,
            "an unreadable registry still warns from the figures"
        );
    }

    #[test]
    fn should_read_the_paging_files_value() {
        let v = |items: &[&str]| items.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(paging(&v(&["?:\\pagefile.sys"])), Paging::Managed);
        assert_eq!(paging(&v(&["C:\\pagefile.sys 0 0"])), Paging::Managed);
        assert_eq!(paging(&v(&["C:\\pagefile.sys"])), Paging::Managed);
        assert_eq!(
            paging(&v(&[
                "C:\\pagefile.sys 2048 4096",
                "D:\\pagefile.sys 1024 2048"
            ])),
            Paging::Fixed { max_mb: 6144 }
        );
        assert_eq!(paging(&v(&[])), Paging::Off);
        assert_eq!(paging(&v(&["", "  "])), Paging::Off);
    }
}
