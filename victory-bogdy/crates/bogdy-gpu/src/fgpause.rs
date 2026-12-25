//! V2.7, AMD cards, the layer's FSR frame generation only (off by default):
//! no frame is generated while the camera moves faster than
//! `BOGDY_FG_PAUSE_SPEED` km/h, where generated frames show the most
//! artifacts (fast driving or flying at a base of ~30 fps). Idea of a
//! GPL-3.0 fork credited in NOTICE.md; this is our own code.
//!
//! The speed is the camera's: the distance between the positions of the
//! title's viewport record at two of its presents with a known camera
//! ([`crate::dlssfg`] already reads it for FSR), over the time between
//! those presents, the title's world units taken as metres. A frame above
//! the limit is presented as it is, the same road as a frame without
//! inputs; generation resumes, starting anew (a reset), once the camera
//! has been slower for a while. Hysteresis: the pause starts after
//! [`ENTER_FRAMES`] frames in a row at or above the limit and ends after
//! [`LEAVE_FRAMES`] frames in a row under [`LEAVE_SHARE`] of it. A jump
//! faster than [`CUT_KMH`] (a camera cut, a teleport) is no evidence
//! either way.
//!
//! Unset, empty, `0`, or not a number: off, the frames as before.

use std::sync::OnceLock;
use std::time::Duration;

/// The switch: km/h, `0` or unset off.
pub(crate) const SWITCH: &str = "BOGDY_FG_PAUSE_SPEED";

/// Frames in a row at or above the limit before the pause starts.
pub(crate) const ENTER_FRAMES: u32 = 2;
/// Frames in a row under [`LEAVE_SHARE`] of the limit before it ends
/// (about half a second at 30 fps).
pub(crate) const LEAVE_FRAMES: u32 = 15;
/// The share of the limit the camera must slow under to resume.
pub(crate) const LEAVE_SHARE: f64 = 0.8;
/// Faster than this between two presents: a cut, not motion.
pub(crate) const CUT_KMH: f64 = 3000.0;
/// The limits taken (km/h).
const LIMITS: (f64, f64) = (1.0, 2000.0);
/// A step shorter than this is taken as this long.
const SHORTEST_STEP: Duration = Duration::from_millis(4);

/// The limit a setting names: a finite number over 0 (clamped to
/// [`LIMITS`]); none: off.
pub(crate) fn parse(setting: Option<&str>) -> Option<f64> {
    let v: f64 = setting?.trim().parse().ok()?;
    (v.is_finite() && v > 0.0).then(|| v.clamp(LIMITS.0, LIMITS.1))
}

/// The limit of this run, read once; none: off.
pub(crate) fn limit() -> Option<f64> {
    static LIMIT: OnceLock<Option<f64>> = OnceLock::new();
    *LIMIT.get_or_init(|| {
        let limit = parse(bogdy_core::switches::var(SWITCH).as_deref());
        if let Some(kmh) = limit {
            tracing::info!(
                "FSR frame generation pauses while the camera moves faster than {kmh:.0} km/h ({SWITCH}; resumes under \
                 {:.0} km/h, AMD cards only)",
                kmh * LEAVE_SHARE
            );
        }
        limit
    })
}

/// What one frame's camera did to the pause.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Step {
    /// This frame is presented as it is.
    pub(crate) paused: bool,
    /// The pause started (`Some(true)`) or ended (`Some(false)`) here.
    pub(crate) changed: Option<bool>,
    /// The camera's speed since the last frame with a known camera, if known.
    pub(crate) kmh: Option<f64>,
}

/// The pause's state, kept by the presenting side.
#[derive(Debug, Default)]
pub(crate) struct Gate {
    last: Option<[f64; 3]>,
    paused: bool,
    run: u32,
}

impl Gate {
    pub(crate) const fn new() -> Self {
        Gate {
            last: None,
            paused: false,
            run: 0,
        }
    }

    /// The last position is no longer the frame before (a frame without a
    /// known camera came between); the pause itself stays as it is.
    pub(crate) fn forget(&mut self) {
        self.last = None;
    }

    /// A frame whose camera stands at `position`, `step` after the title's
    /// last present, with the limit `limit` km/h.
    pub(crate) fn observe(&mut self, position: [f64; 3], step: Duration, limit: f64) -> Step {
        let before = self.last.replace(position);
        let kmh = before.and_then(|b| {
            let d = (0..3)
                .map(|i| (position[i] - b[i]).powi(2))
                .sum::<f64>()
                .sqrt();
            let kmh = d / step.max(SHORTEST_STEP).as_secs_f64() * 3.6;
            kmh.is_finite().then_some(kmh)
        });
        let mut changed = None;
        if let Some(v) = kmh.filter(|v| *v <= CUT_KMH) {
            let toward = if self.paused {
                v < limit * LEAVE_SHARE
            } else {
                v >= limit
            };
            self.run = if toward { self.run + 1 } else { 0 };
            let needed = if self.paused {
                LEAVE_FRAMES
            } else {
                ENTER_FRAMES
            };
            if self.run >= needed {
                self.paused = !self.paused;
                self.run = 0;
                changed = Some(self.paused);
            }
        }
        Step {
            paused: self.paused,
            changed,
            kmh,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{CUT_KMH, ENTER_FRAMES, Gate, LEAVE_FRAMES, parse};
    use std::time::Duration;

    const STEP: Duration = Duration::from_micros(33_333);

    /// Metres moved in one 30 fps step at `kmh`.
    fn metres(kmh: f64) -> f64 {
        kmh / 3.6 * STEP.as_secs_f64()
    }

    fn drive(gate: &mut Gate, x: &mut f64, kmh: f64, frames: u32) -> Vec<bool> {
        (0..frames)
            .map(|_| {
                *x += metres(kmh);
                gate.observe([*x, 0.0, 0.0], STEP, 100.0).paused
            })
            .collect()
    }

    #[test]
    fn should_be_off_unless_a_positive_number() {
        assert_eq!(parse(None), None);
        assert_eq!(parse(Some("")), None);
        assert_eq!(parse(Some("0")), None);
        assert_eq!(parse(Some("-5")), None);
        assert_eq!(parse(Some("fast")), None);
        assert_eq!(parse(Some("NaN")), None);
        assert_eq!(parse(Some(" 120 ")), Some(120.0));
        assert_eq!(parse(Some("100000")), Some(2000.0));
    }

    #[test]
    fn should_pause_only_after_frames_in_a_row_above_the_limit() {
        let (mut gate, mut x) = (Gate::new(), 0.0);
        gate.observe([x, 0.0, 0.0], STEP, 100.0);
        assert!(drive(&mut gate, &mut x, 60.0, 30).iter().all(|p| !p));
        // One fast frame alone: no pause.
        assert_eq!(drive(&mut gate, &mut x, 150.0, 1), [false]);
        assert_eq!(drive(&mut gate, &mut x, 60.0, 1), [false]);
        let fast = drive(&mut gate, &mut x, 150.0, ENTER_FRAMES);
        assert_eq!(fast.last(), Some(&true));
        assert!(fast[..fast.len() - 1].iter().all(|p| !p));
    }

    #[test]
    fn should_resume_only_well_under_the_limit_for_a_while() {
        let (mut gate, mut x) = (Gate::new(), 0.0);
        gate.observe([x, 0.0, 0.0], STEP, 100.0);
        drive(&mut gate, &mut x, 150.0, 5);
        // Just under the limit: still paused (hysteresis).
        assert!(drive(&mut gate, &mut x, 90.0, 60).iter().all(|p| *p));
        let slow = drive(&mut gate, &mut x, 40.0, LEAVE_FRAMES);
        assert_eq!(slow.last(), Some(&false));
        assert!(slow[..slow.len() - 1].iter().all(|p| *p));
    }

    #[test]
    fn should_take_a_cut_and_a_forgotten_frame_as_no_evidence() {
        let mut gate = Gate::new();
        gate.observe([0.0, 0.0, 0.0], STEP, 100.0);
        let jump = CUT_KMH * 2.0 / 3.6 * STEP.as_secs_f64();
        for k in 1..10 {
            let step = gate.observe([jump * f64::from(k), 0.0, 0.0], STEP, 100.0);
            assert!(!step.paused);
        }
        gate.forget();
        let step = gate.observe([1.0e6, 0.0, 0.0], STEP, 100.0);
        assert_eq!(step.kmh, None);
        assert!(!step.paused);
    }

    #[test]
    fn should_report_the_change_once() {
        let (mut gate, mut x) = (Gate::new(), 0.0);
        gate.observe([x, 0.0, 0.0], STEP, 100.0);
        let mut changes = Vec::new();
        for kmh in [150.0; 4].into_iter().chain([20.0; 20]) {
            x += metres(kmh);
            if let Some(c) = gate.observe([x, 0.0, 0.0], STEP, 100.0).changed {
                changes.push(c);
            }
        }
        assert_eq!(changes, [true, false]);
    }
}
