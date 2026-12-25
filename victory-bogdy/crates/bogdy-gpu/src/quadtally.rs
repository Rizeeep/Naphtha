//! Release counts of the title's quad sample mask (the 2 x 2 pattern its
//! fades draw with, `crate::draw::State::set_quad_mask`), on AMD cards only.
//!
//! Each title list counts in its own state ([`Tally`], plain integers, no
//! atomics per draw) what its draws did with the mask: drawn with the quad
//! mask variant, drawn whole because no variant is made yet, drawn whole
//! because the variant has another geometry stage, or not recorded (no pixel
//! enabled); and, by the pixels of the quad the mask enables, how many draws
//! had each one-pixel and two-pixel pattern (a title that turns its pattern
//! from frame to frame spreads them over the four, or six, values). A list
//! adds its counts to the totals when its submission has run, when it is
//! reset and when it goes ([`Tally::flush`]). One info line every 30 s, on a
//! clock of its own, says them per frame. Nothing here changes what is drawn.
//!
//! On any other card nothing is added up and no line is written.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

/// Seconds between two lines.
const EVERY_MS: u64 = 30_000;

/// Totals: the sixteen pixel patterns, then variant, no variant yet, another
/// geometry stage, not recorded.
const N: usize = 20;
const VARIANT: usize = 16;
const UNMADE: usize = 17;
const OTHER_STAGE: usize = 18;
const SKIPPED: usize = 19;

static TOTALS: [AtomicU64; N] = [const { AtomicU64::new(0) }; N];
/// Milliseconds since [`start`] at which the next line is due (0: not yet
/// armed), and the frame the last line (or the arming) was at.
static NEXT_AT_MS: AtomicU64 = AtomicU64::new(0);
static FRAME_AT: AtomicU64 = AtomicU64::new(0);

fn start() -> Instant {
    static START: OnceLock<Instant> = OnceLock::new();
    *START.get_or_init(Instant::now)
}

/// One title list's counts since they were last added to the totals.
#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Tally {
    counts: [u32; N],
}

impl Tally {
    fn add(&mut self, at: usize) {
        self.counts[at] = self.counts[at].saturating_add(1);
    }

    /// A draw whose mask enables the pixels of the quad `pixels` (bit 0 x even
    /// y even, 1 x odd y even, 2 x even y odd, 3 x odd y odd), not its
    /// pipeline's own mask.
    pub(crate) fn masked(&mut self, pixels: u32) {
        self.add((pixels & 15) as usize);
    }

    /// That draw ran with the quad mask variant.
    pub(crate) fn variant(&mut self) {
        self.add(VARIANT);
    }

    /// That draw ran whole: the variant is not made (yet, or it cannot be).
    pub(crate) fn unmade(&mut self) {
        self.add(UNMADE);
    }

    /// That draw ran whole: the variant has another geometry stage.
    pub(crate) fn other_stage(&mut self) {
        self.add(OTHER_STAGE);
    }

    /// A draw not recorded: its mask enables no pixel and its first stage
    /// stores nothing.
    pub(crate) fn skipped(&mut self) {
        self.add(SKIPPED);
    }

    /// Adds the counts to the totals (on an AMD card) and starts again; writes
    /// the line when it is due.
    pub(crate) fn flush(&mut self) {
        if self.counts.iter().all(|&c| c == 0) {
            return;
        }
        let counts = std::mem::take(&mut self.counts);
        if !crate::vendor::is_amd() {
            return;
        }
        for (total, &c) in TOTALS.iter().zip(&counts) {
            if c != 0 {
                total.fetch_add(u64::from(c), Relaxed);
            }
        }
        line_if_due();
    }
}

/// The line, if 30 s have gone by since the last one (the first flush only
/// arms the clock). One thread writes it.
fn line_if_due() {
    let now = u64::try_from(start().elapsed().as_millis())
        .unwrap_or(u64::MAX)
        .max(1);
    let next = NEXT_AT_MS.load(Relaxed);
    if next == 0 {
        if NEXT_AT_MS
            .compare_exchange(0, now + EVERY_MS, Relaxed, Relaxed)
            .is_ok()
        {
            FRAME_AT.store(crate::frame::current(), Relaxed);
        }
        return;
    }
    if now < next
        || NEXT_AT_MS
            .compare_exchange(next, now + EVERY_MS, Relaxed, Relaxed)
            .is_err()
    {
        return;
    }
    let frame = crate::frame::current();
    let frames = frame.saturating_sub(FRAME_AT.swap(frame, Relaxed)).max(1);
    let totals: [u64; N] = std::array::from_fn(|i| TOTALS[i].swap(0, Relaxed));
    tracing::info!("{}", line(&totals, frames));
}

/// The line's text for `totals` over `frames` frames.
fn line(totals: &[u64; N], frames: u64) -> String {
    let per = |i: usize| totals[i] as f64 / frames as f64;
    let masked: u64 = totals[..16].iter().sum();
    let list = |patterns: &[usize]| {
        patterns
            .iter()
            .map(|&p| format!("{p} {:.1}", per(p)))
            .collect::<Vec<_>>()
            .join(", ")
    };
    format!(
        "quad sample mask (the title's 2x2 fade pattern), per frame over the last {frames} frames: {:.1} draws with a \
         mask other than their pipeline's: {:.1} drawn with the variant, {:.1} drawn whole (no variant made yet), {:.1} \
         drawn whole (variant with another geometry stage); {:.1} not recorded (no pixel enabled); by the pixels \
         enabled (1 x even y even, 2 x odd y even, 4 x even y odd, 8 x odd y odd): one pixel: {}; two pixels: {}; three \
         pixels {:.1}; four with fewer samples {:.1}; none (drawn for its stores) {:.1}",
        masked as f64 / frames as f64,
        per(VARIANT),
        per(UNMADE),
        per(OTHER_STAGE),
        per(SKIPPED),
        list(&[1, 2, 4, 8]),
        list(&[3, 5, 6, 9, 10, 12]),
        per(7) + per(11) + per(13) + per(14),
        per(15),
        per(0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_count_each_case_and_pattern_apart() {
        let mut t = Tally::default();
        t.masked(1);
        t.masked(1);
        t.masked(6);
        t.masked(0x1F);
        t.variant();
        t.unmade();
        t.other_stage();
        t.skipped();
        assert_eq!(t.counts[1], 2);
        assert_eq!(t.counts[6], 1);
        assert_eq!(t.counts[15], 1, "only the four bits of the quad count");
        assert_eq!(
            [
                t.counts[VARIANT],
                t.counts[UNMADE],
                t.counts[OTHER_STAGE],
                t.counts[SKIPPED]
            ],
            [1; 4]
        );
    }

    #[test]
    #[rustfmt::skip]
    fn should_say_the_counts_per_frame_without_the_contract_words() {
        let mut totals = [0u64; N];
        totals[1] = 30;
        totals[2] = 30;
        totals[3] = 60;
        totals[VARIANT] = 90;
        totals[UNMADE] = 30;
        totals[SKIPPED] = 3;
        let text = line(&totals, 30);
        assert!(text.contains("4.0 draws with a mask"), "{text}");
        assert!(text.contains("3.0 drawn with the variant"), "{text}");
        assert!(
            text.contains("one pixel: 1 1.0, 2 1.0, 4 0.0, 8 0.0"),
            "{text}"
        );
        assert!(text.contains("two pixels: 3 2.0, 5 0.0"), "{text}");
        assert!(text.contains("0.1 not recorded"), "{text}");
        let lower = text.to_lowercase();
        let words: Vec<&str> = lower
            .split(|c: char| !c.is_alphanumeric() && c != '_')
            .collect();
        assert!(!words.iter().any(|w| ["lod", "lods", "tree", "trees", "foliage", "reflection", "mip_bias", "grass"].contains(w)), "{text}");
    }

    #[test]
    fn should_start_again_after_a_flush() {
        let mut t = Tally::default();
        t.variant();
        t.flush();
        assert_eq!(t, Tally::default());
    }
}
