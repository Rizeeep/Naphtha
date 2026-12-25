//! `SUSPECT_NO_SPEED_DROP=1` (V2.2, off by default): the title does not lower
//! the texture bands that are rising while the camera moves fast.
//!
//! The title's streaming tick (`tex_stream_band_motion_demote_q`) lowers a
//! rising band by one step whenever the camera speed
//! (`tex_stream_motion_state` +0x10) is at or over
//! `g_tex_stream_speed_threshold_q` (+0x30, f32). At driving speed the road
//! and the far ground are therefore asked for finer mips and then pushed back
//! down, and sharpen only when the car stops. Keeping that threshold at a
//! value no speed reaches turns the demotion off.
//!
//! Idea and offsets: see NOTICE.md (ported code); this is our own
//! implementation: a thread that holds the f32 and counts how many times the
//! title wrote it back (the count is logged every 30 s, so a play shows
//! whether the hold is enough or the title rewrites it before each tick).
//!
//! Neutral to the GPU vendor: it writes one title global and nothing else.
//! Not tried in the game yet.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Duration;

/// The threshold's value while held: no camera speed reaches it.
const HELD: f32 = 1.0e6;
/// Offset of the threshold inside the motion state.
const THRESHOLD: usize = 0x30;
/// How often the hold looks at the threshold.
const POLL: Duration = Duration::from_millis(2);
/// Seconds between the log lines.
const REPORT_EVERY: u64 = 30;

/// Whether the switch asks for the hold (default: no).
fn wanted(asked: Option<&str>) -> bool {
    matches!(asked.map(|v| v.trim().to_ascii_lowercase()).as_deref(), Some("1" | "on" | "true" | "yes"))
}

/// `value` is not the held one (the title wrote its own back).
fn rewritten(value: f32) -> bool {
    value.to_bits() != HELD.to_bits()
}

/// Starts the hold in the image at `base` if `SUSPECT_NO_SPEED_DROP=1` and
/// this build is one we have the motion state's address for.
///
/// # Safety
/// `base` is the base of the mapped title image of the build `blake3_hex`.
pub unsafe fn install(blake3_hex: &str, base: usize) {
    if !wanted(bogdy_core::switches::var("SUSPECT_NO_SPEED_DROP").as_deref()) {
        return;
    }
    let Some(m) = bogdy_game::hooks::hooks(blake3_hex).and_then(|h| h.mip_counts) else {
        tracing::info!("speed drop: none for this build, the title lowers rising bands at speed as before (SUSPECT_NO_SPEED_DROP)");
        return;
    };
    let at = base + m.motion + THRESHOLD;
    static REWRITES: AtomicU64 = AtomicU64::new(0);
    let started = std::thread::Builder::new().name("speed drop hold".into()).spawn(move || {
        let mut last_report = std::time::Instant::now();
        loop {
            // SAFETY: the title's f32 global, four-byte aligned, in its mapped image.
            let now = unsafe { (at as *const f32).read_volatile() };
            if rewritten(now) {
                REWRITES.fetch_add(1, Relaxed);
                // SAFETY: as above; a plain store of one f32, the title only reads it as a threshold.
                unsafe { (at as *mut f32).write_volatile(HELD) };
            }
            if last_report.elapsed().as_secs() >= REPORT_EVERY {
                last_report = std::time::Instant::now();
                tracing::info!(rewrites = REWRITES.swap(0, Relaxed), "speed drop: threshold held, the title wrote it back this many times (SUSPECT_NO_SPEED_DROP)");
            }
            std::thread::sleep(POLL);
        }
    });
    match started {
        Ok(_) => tracing::info!(at = format_args!("{at:#x}"), "speed drop: the title's speed threshold is held at 1e6 (SUSPECT_NO_SPEED_DROP)"),
        Err(error) => tracing::warn!(%error, "speed drop: the hold thread could not start"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_unless_asked() {
        assert!(!wanted(None));
        assert!(!wanted(Some("")));
        assert!(!wanted(Some("0")));
        assert!(!wanted(Some("off")));
        assert!(wanted(Some("1")));
        assert!(wanted(Some(" ON ")));
    }

    #[test]
    fn held_value_is_not_a_rewrite() {
        assert!(!rewritten(HELD));
        assert!(rewritten(30.0));
        assert!(rewritten(0.0));
    }
}
