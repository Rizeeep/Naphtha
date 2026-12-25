//! Recording a route, `BOGDY_INPUT_RECORD=<path>`: from the title's first
//! in-game tick (`crate::world`) on, the pad the game reads (host pads joined,
//! the keyboard's presses on the pad from `mnk`, the gamepad remaps applied)
//! is written to the file as an input script (`super::script`) with `w`
//! times, so a route played once is replayed the same way by
//! `BOGDY_INPUT_SCRIPT` (`scripts/ROUTE_TEST.ps1`). The file is made anew; it
//! starts with the start screen's press a replay makes ([`HEADER`]). What does
//! not reach the game through the pad (mouse look, the F-keys' menus) is not
//! recorded. Unset: one cached check per poll and nothing else.
//!
//! Ported from vodka-rdna 9d43c75 and 8dda648 (GPL-3.0); ours records the
//! joined pad (so a keyboard route records too), not host slot 0 alone.

use std::fs::File;
use std::io::{BufWriter, Write as _};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use super::PadState;

/// Sticks and triggers are written in steps of this.
const STEP: f32 = 0.05;
/// A stick nearer its rest than this, or a trigger below it, is at rest: a
/// controller's drift writes nothing.
const REST: f32 = 0.1;

/// What a recording starts with: the start screen's press, as a replay makes
/// it, and the mark the runner measures from.
pub(super) const HEADER: &str = "# Recorded with BOGDY_INPUT_RECORD: the pad the game read, from the world's first tick.\n\
# Add `w<seconds> mark <label>` lines to split the frame times, and end with `w<seconds> done` for ROUTE_TEST.ps1.\n\
0s until-world a 1500\nw0 mark world\n";

fn round(v: f32) -> f32 {
    let r = (v / STEP).round() * STEP;
    if r == 0.0 {
        0.0
    } else {
        r
    }
}

fn stick(x: f32, y: f32) -> (f32, f32) {
    if x * x + y * y < REST * REST {
        (0.0, 0.0)
    } else {
        (round(x.clamp(-1.0, 1.0)), round(y.clamp(-1.0, 1.0)))
    }
}

fn trigger(v: f32) -> f32 {
    if v < REST {
        0.0
    } else {
        round(v.min(1.0))
    }
}

fn number(v: f32) -> String {
    if v == 0.0 {
        "0".into()
    } else {
        format!("{v:.2}")
    }
}

/// What was written last, to write only changes.
pub(super) struct Recorder {
    names: &'static [(&'static str, u32)],
    buttons: u32,
    sticks: [(f32, f32); 2],
    triggers: [f32; 2],
}

impl Recorder {
    pub(super) fn new(names: &'static [(&'static str, u32)]) -> Self {
        Self { names, buttons: 0, sticks: [(0.0, 0.0); 2], triggers: [0.0; 2] }
    }

    /// The lines for the pad as it is `at` since the world came up: buttons
    /// pressed or let go, then sticks and triggers that moved a step.
    pub(super) fn observe(&mut self, at: Duration, pad: &PadState) -> Vec<String> {
        let t = format!("w{:.3}", at.as_secs_f64());
        let mut lines = Vec::new();
        let changed = pad.buttons ^ self.buttons;
        for &(name, bit) in self.names {
            if changed & bit != 0 {
                let how = if pad.buttons & bit != 0 { "down" } else { "up" };
                lines.push(format!("{t} {how} {name}"));
            }
        }
        // Only the buttons a script can press are kept, so a bit it cannot
        // write is not "changed" at every poll.
        let known = self.names.iter().fold(0, |all, b| all | b.1);
        self.buttons = pad.buttons & known;
        for (i, (side, (x, y))) in [("l", (pad.left_x, pad.left_y)), ("r", (pad.right_x, pad.right_y))]
            .into_iter()
            .enumerate()
        {
            let now = stick(x, y);
            if now != self.sticks[i] {
                self.sticks[i] = now;
                lines.push(format!("{t} stick {side} {} {}", number(now.0), number(now.1)));
            }
        }
        for (i, (side, v)) in [("l", pad.left_trigger), ("r", pad.right_trigger)].into_iter().enumerate() {
            let now = trigger(v);
            if now != self.triggers[i] {
                self.triggers[i] = now;
                lines.push(format!("{t} trigger {side} {}", number(now)));
            }
        }
        lines
    }
}

struct Recording {
    file: BufWriter<File>,
    path: PathBuf,
    recorder: Recorder,
    failed: bool,
}

/// The recording `BOGDY_INPUT_RECORD` asks for, made at the first poll.
fn recording() -> Option<&'static Mutex<Recording>> {
    static REC: OnceLock<Option<Mutex<Recording>>> = OnceLock::new();
    REC.get_or_init(|| {
        let path = PathBuf::from(std::env::var_os("BOGDY_INPUT_RECORD").filter(|p| !p.is_empty())?);
        let made = File::create(&path).and_then(|f| {
            let mut file = BufWriter::new(f);
            file.write_all(HEADER.as_bytes())?;
            file.flush()?;
            Ok(file)
        });
        match made {
            Ok(file) => {
                if !crate::world::hooked() {
                    tracing::warn!("input record: no in-game tick hook for this build; nothing is recorded");
                }
                tracing::info!(path = %path.display(), "input record: the pad the game reads is recorded from the world's first tick");
                Some(Mutex::new(Recording { file, path, recorder: Recorder::new(&super::script::BUTTONS), failed: false }))
            }
            Err(e) => {
                tracing::warn!(path = %path.display(), %e, "input record: file not made, nothing is recorded");
                None
            }
        }
    })
    .as_ref()
}

/// A poll's pad, as the game is given it (`State::poll`).
#[inline]
pub(super) fn note(pad: &PadState) {
    let Some(rec) = recording() else { return };
    let Some(at) = crate::world::since() else { return };
    let mut rec = rec.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if rec.failed {
        return;
    }
    let lines = rec.recorder.observe(at, pad);
    if lines.is_empty() {
        return;
    }
    let Recording { file, path, failed, .. } = &mut *rec;
    let result = lines.iter().try_for_each(|line| writeln!(file, "{line}")).and_then(|()| file.flush());
    if let Err(e) = result {
        *failed = true;
        tracing::warn!(path = %path.display(), %e, "input record: not written; recording stops");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAMES: &[(&str, u32)] = &[("A", 1), ("X", 4)];

    fn at(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    fn pad(buttons: u32, axes: [f32; 6]) -> PadState {
        let [left_trigger, right_trigger, left_x, left_y, right_x, right_y] = axes;
        PadState { buttons, left_trigger, right_trigger, left_x, left_y, right_x, right_y }
    }

    const REST_AXES: [f32; 6] = [0.0; 6];

    #[test]
    fn buttons_are_written_down_and_up() {
        let mut r = Recorder::new(NAMES);
        assert_eq!(r.observe(at(1000), &pad(1, REST_AXES)), ["w1.000 down A"]);
        assert!(r.observe(at(1050), &pad(1, REST_AXES)).is_empty());
        assert_eq!(r.observe(at(1200), &pad(4, REST_AXES)), ["w1.200 up A", "w1.200 down X"]);
        // A bit no script can press is never written, nor seen as a change.
        assert!(r.observe(at(1300), &pad(4 | 0x8000, REST_AXES)).is_empty());
    }

    #[test]
    fn sticks_are_written_in_steps_and_drift_is_rest() {
        let mut r = Recorder::new(NAMES);
        assert!(r.observe(at(0), &pad(0, [0.0, 0.0, 0.04, -0.03, 0.0, 0.0])).is_empty());
        assert_eq!(r.observe(at(500), &pad(0, [0.0, 0.0, 0.52, 0.0, 0.0, 0.0])), ["w0.500 stick l 0.50 0"]);
        assert!(r.observe(at(516), &pad(0, [0.0, 0.0, 0.51, 0.01, 0.0, 0.0])).is_empty());
        assert_eq!(
            r.observe(at(700), &pad(0, [0.0, 0.0, 0.0, 0.0, -1.0, 0.31])),
            ["w0.700 stick l 0 0", "w0.700 stick r -1.00 0.30"]
        );
    }

    #[test]
    fn triggers_are_written_and_let_go() {
        let mut r = Recorder::new(NAMES);
        assert_eq!(r.observe(at(2000), &pad(0, [0.0, 1.0, 0.0, 0.0, 0.0, 0.0])), ["w2.000 trigger r 1.00"]);
        assert_eq!(r.observe(at(2500), &pad(0, REST_AXES)), ["w2.500 trigger r 0"]);
    }

    #[test]
    fn a_recording_is_a_script() {
        let mut r = Recorder::new(&crate::modules::gameinput::script::BUTTONS);
        let mut text = HEADER.to_owned();
        for l in r.observe(at(10), &pad(crate::modules::gameinput::A, [0.0, 1.0, 0.52, -0.5, -1.0, 0.31])) {
            text.push_str(&l);
            text.push('\n');
        }
        text.push_str("w60 done\n");
        assert!(crate::modules::gameinput::script::parses(&text), "{text}");
        assert!(HEADER.lines().any(|l| l == "0s until-world a 1500"));
        assert!(HEADER.lines().any(|l| l == "w0 mark world"));
    }

    #[test]
    fn the_example_route_parses() {
        let text = include_str!("../../../../../scripts/route-test-example.txt");
        assert!(crate::modules::gameinput::script::parses(text));
    }
}
