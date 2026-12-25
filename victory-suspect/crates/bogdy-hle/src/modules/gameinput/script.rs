//! Scripted gamepad input, `SUSPECT_INPUT_SCRIPT=<path>`: timed steps that
//! press host pad slot 0's buttons, sticks and triggers, for runs nobody
//! plays. Slot 0 is then always connected: the script's state on top of the
//! host pad there (buttons added, a stick or trigger the script sets taking
//! its value), or the script's alone with none there. The steps run in the
//! poll thread, so a reading is made per change of the merged state.
//!
//! One step a line, `#` starts a comment:
//!
//! ```text
//! <when> [every <seconds>s] [until <when>] <what>
//! <when>: <seconds>s since the process started | f<frame> (frames begun)
//!         | world[+<seconds>s]: after the game first drew its world (a
//!           one-second sample averaging 500 or more draws per frame,
//!           including cutscenes). This is a heuristic.
//! every:  the step happens again that long after each time, until the
//!         `until` moment comes (or for ever)
//! <what>: press <button> [<ms>]   down, held <ms> (150), up
//!         down <button> | up <button>
//!         stick <l|r> <x> <y>     -1 to 1, up positive; held until the
//!                                 next; 0 0 hands it back to the host
//!         trigger <l|r> <v>       0 to 1; 0 hands it back to the host
//! ```
//!
//! Buttons: A, B, X, Y, MENU, VIEW, UP, DOWN, LEFT, RIGHT, LEFT_SHOULDER,
//! RIGHT_SHOULDER, LEFT_STICK, RIGHT_STICK (any case). Each step happens
//! initially at the first poll at or after its moment; steps due at the same
//! poll happen in file order. A bad line refuses the whole script.

use std::fmt;
use std::time::{Duration, Instant};

use super::{
    PadState, Source, A, B, DOWN, LEFT, LEFT_SHOULDER, LEFT_STICK, MENU, RIGHT, RIGHT_SHOULDER,
    RIGHT_STICK, UP, VIEW, X, Y,
};

const BUTTONS: [(&str, u32); 14] = [
    ("A", A),
    ("B", B),
    ("X", X),
    ("Y", Y),
    ("MENU", MENU),
    ("VIEW", VIEW),
    ("UP", UP),
    ("DOWN", DOWN),
    ("LEFT", LEFT),
    ("RIGHT", RIGHT),
    ("LEFT_SHOULDER", LEFT_SHOULDER),
    ("RIGHT_SHOULDER", RIGHT_SHOULDER),
    ("LEFT_STICK", LEFT_STICK),
    ("RIGHT_STICK", RIGHT_STICK),
];

const PRESS: Duration = Duration::from_millis(150);

#[derive(Clone, Copy, Debug, PartialEq)]
enum When {
    Seconds(Duration),
    Frame(u64),
    /// This long after the game first drew its world.
    World(Duration),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum What {
    Press(u32, Duration),
    Down(u32),
    Up(u32),
    /// Left (0) or right (1), x, y.
    Stick(usize, f32, f32),
    Trigger(usize, f32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Step {
    when: When,
    what: What,
    /// Again this long after each time.
    every: Option<Duration>,
    /// No more once this comes (before `when` too).
    until: Option<When>,
}

fn button_name(bit: u32) -> &'static str {
    BUTTONS.iter().find(|b| b.1 == bit).map_or("?", |b| b.0)
}

fn side_name(side: usize) -> &'static str {
    if side == 0 {
        "l"
    } else {
        "r"
    }
}

impl fmt::Display for What {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            What::Press(b, held) => write!(f, "press {} {} ms", button_name(b), held.as_millis()),
            What::Down(b) => write!(f, "down {}", button_name(b)),
            What::Up(b) => write!(f, "up {}", button_name(b)),
            What::Stick(s, x, y) => write!(f, "stick {} {x} {y}", side_name(s)),
            What::Trigger(s, v) => write!(f, "trigger {} {v}", side_name(s)),
        }
    }
}

/// `<seconds>s`, as a duration.
fn seconds(word: &str) -> Option<Duration> {
    word.strip_suffix('s')?
        .parse::<f64>()
        .ok()
        .filter(|s| *s >= 0.0)
        .and_then(|s| Duration::try_from_secs_f64(s).ok())
}

fn when(word: &str) -> Result<When, String> {
    if let Some(after) = word.strip_prefix("world") {
        match after.strip_prefix('+') {
            None if after.is_empty() => Ok(When::World(Duration::ZERO)),
            Some(s) => seconds(s)
                .map(When::World)
                .ok_or_else(|| format!("bad time after the world `{word}`")),
            None => Err(format!(
                "`{word}` is no time (`world` or `world+<seconds>s`)"
            )),
        }
    } else if let Some(frame) = word.strip_prefix('f') {
        frame
            .parse()
            .map(When::Frame)
            .map_err(|_| format!("bad frame `{word}`"))
    } else if let Some(seconds) = word.strip_suffix('s') {
        seconds
            .parse::<f64>()
            .ok()
            .filter(|s| *s >= 0.0)
            .and_then(|s| Duration::try_from_secs_f64(s).ok())
            .map(When::Seconds)
            .ok_or_else(|| format!("bad time `{word}`"))
    } else {
        Err(format!("`{word}` is no time (`<seconds>s` or `f<frame>`)"))
    }
}

fn button(word: &str) -> Result<u32, String> {
    BUTTONS
        .iter()
        .find(|b| b.0.eq_ignore_ascii_case(word))
        .map(|b| b.1)
        .ok_or_else(|| format!("unknown button `{word}`"))
}

fn side(word: &str) -> Result<usize, String> {
    match word {
        "l" | "L" => Ok(0),
        "r" | "R" => Ok(1),
        _ => Err(format!("`{word}` is neither l nor r")),
    }
}

fn level(word: &str, low: f32) -> Result<f32, String> {
    word.parse::<f32>()
        .ok()
        .filter(|v| (low..=1.0).contains(v))
        .ok_or_else(|| format!("`{word}` is not a number from {low} to 1"))
}

fn what(words: &[&str]) -> Result<What, String> {
    Ok(match words {
        ["press", b] => What::Press(button(b)?, PRESS),
        ["press", b, ms] => {
            let ms = ms
                .parse::<u32>()
                .ok()
                .filter(|&ms| ms > 0)
                .ok_or_else(|| format!("`{ms}` is no hold in milliseconds"))?;
            What::Press(button(b)?, Duration::from_millis(ms.into()))
        }
        ["down", b] => What::Down(button(b)?),
        ["up", b] => What::Up(button(b)?),
        ["stick", s, x, y] => What::Stick(side(s)?, level(x, -1.0)?, level(y, -1.0)?),
        ["trigger", s, v] => What::Trigger(side(s)?, level(v, 0.0)?),
        _ => return Err("not a step (press, down, up, stick, trigger)".into()),
    })
}

/// The steps of a script, or the first bad line (from 1) and what is wrong.
fn parse(text: &str) -> Result<Vec<Step>, (usize, String)> {
    let mut steps = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or_default();
        let words: Vec<&str> = line.split_whitespace().collect();
        let Some((first, rest)) = words.split_first() else {
            continue;
        };
        let step = when(first).and_then(|at| {
            let (mut every, mut until, mut rest) = (None, None, rest);
            loop {
                match rest {
                    ["every", period, more @ ..] if every.is_none() => {
                        every =
                            Some(seconds(period).filter(|p| !p.is_zero()).ok_or_else(|| {
                                format!("`{period}` is no period (`<seconds>s`)")
                            })?);
                        rest = more;
                    }
                    ["until", end, more @ ..] if until.is_none() => {
                        until = Some(when(end)?);
                        rest = more;
                    }
                    _ => break,
                }
            }
            what(rest).map(|what| Step {
                when: at,
                what,
                every,
                until,
            })
        });
        steps.push(step.map_err(|e| (i + 1, e))?);
    }
    Ok(steps)
}

/// The host's input with the script's pad on host slot 0.
struct Scripted {
    host: Box<dyn Source>,
    started: Instant,
    /// When the game first drew its world (`When::World`).
    world: Option<Instant>,
    sample: Option<(Instant, u64, u64)>,
    /// Steps still to happen, in file order.
    pending: Vec<Step>,
    buttons: u32,
    /// A press's release: when, and the button.
    releases: Vec<(Instant, u32)>,
    sticks: [Option<(f32, f32)>; 2],
    triggers: [Option<f32>; 2],
}

/// Only scripts call this. A one-second average of at least 500 draws per
/// frame is a world or cutscene estimate, never a specific UI prompt.
fn world_window(previous: &mut Option<(Instant, u64, u64)>, now: Instant, frame: u64) -> bool {
    if previous.is_some_and(|(at, _, _)| now.saturating_duration_since(at) < Duration::from_secs(1)) {
        return false;
    }
    let draws = bogdy_gpu::frame::draw_count();
    previous.replace((now, frame, draws)).is_some_and(|(_, first, before)| {
        world_draws(frame.saturating_sub(first), draws.saturating_sub(before))
    })
}

fn world_draws(frames: u64, draws: u64) -> bool {
    frames > 0 && draws / frames >= 500
}

fn press(releases: &mut Vec<(Instant, u32)>, buttons: &mut u32, now: Instant, bit: u32, held: Duration) {
    let Some(end) = now.checked_add(held) else { return };
    *buttons |= bit;
    if let Some((at, _)) = releases.iter_mut().find(|(_, b)| *b == bit) {
        *at = (*at).max(end);
    } else {
        releases.push((end, bit));
    }
}

impl Scripted {
    /// Brings the script up to now: releases first, so a press made in this
    /// poll is seen down by at least one reading.
    fn advance(&mut self) {
        let now = Instant::now();
        let buttons = &mut self.buttons;
        self.releases.retain(|&(at, bit)| {
            let due = at <= now;
            if due {
                *buttons &= !bit;
            }
            !due
        });
        if self.pending.is_empty() {
            return;
        }
        let elapsed = now.saturating_duration_since(self.started);
        let frame = bogdy_gpu::frame::current();
        if self.world.is_none() && world_window(&mut self.sample, now, frame) {
            self.world = Some(now);
            tracing::info!(
                "input script: the world is drawn, frame {frame}, {:.1} s",
                elapsed.as_secs_f64()
            );
        }
        let world = self.world;
        let come = |w: When| match w {
            When::Seconds(at) => elapsed >= at,
            When::Frame(at) => frame >= at,
            When::World(after) => {
                world.is_some_and(|t| t.checked_add(after).is_some_and(|at| now >= at))
            }
        };
        let mut due = Vec::new();
        let mut left = Vec::new();
        for step in std::mem::take(&mut self.pending) {
            if step.until.is_some_and(come) {
                continue;
            }
            if !come(step.when) {
                left.push(step);
                continue;
            }
            due.push(step);
            if let Some(period) = step.every {
                left.push(Step {
                    when: When::Seconds(elapsed.saturating_add(period)),
                    ..step
                });
            }
        }
        self.pending = left;
        for step in due {
            tracing::debug!(
                "input script: frame {frame}, {:.1} s: {}",
                elapsed.as_secs_f64(),
                step.what
            );
            match step.what {
                What::Press(bit, held) => {
                    press(&mut self.releases, &mut self.buttons, now, bit, held);
                }
                What::Down(bit) | What::Up(bit) => {
                    self.releases.retain(|&(_, b)| b != bit);
                    if matches!(step.what, What::Down(_)) {
                        self.buttons |= bit;
                    } else {
                        self.buttons &= !bit;
                    }
                }
                What::Stick(s, x, y) => self.sticks[s] = (x != 0.0 || y != 0.0).then_some((x, y)),
                What::Trigger(s, v) => self.triggers[s] = (v != 0.0).then_some(v),
            }
        }
    }

    /// The host pad with the script's state on top.
    fn over(&self, pad: PadState) -> PadState {
        let [(left_x, left_y), (right_x, right_y)] = [
            self.sticks[0].unwrap_or((pad.left_x, pad.left_y)),
            self.sticks[1].unwrap_or((pad.right_x, pad.right_y)),
        ];
        PadState {
            buttons: pad.buttons | self.buttons,
            left_trigger: self.triggers[0].unwrap_or(pad.left_trigger),
            right_trigger: self.triggers[1].unwrap_or(pad.right_trigger),
            left_x,
            left_y,
            right_x,
            right_y,
        }
    }
}

impl Source for Scripted {
    fn pad(&mut self, slot: usize) -> Option<(PadState, u32)> {
        self.host.pad(slot)
    }
    fn pad_is_playstation(&self, slot: usize) -> bool {
        self.host.pad_is_playstation(slot)
    }
    fn apply_script(&mut self, slot_zero: &mut Option<PadState>) -> bool {
        self.advance();
        *slot_zero = Some(self.over(slot_zero.unwrap_or_default()));
        self.buttons & B != 0
    }
    fn keys(&mut self) -> Vec<super::KeyState> {
        self.host.keys()
    }
    fn rumbler(&self) -> super::Rumbler {
        self.host.rumbler()
    }
}

/// When the process was created; the script's seconds count from it.
fn process_start() -> Instant {
    use std::time::{SystemTime, UNIX_EPOCH};
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let zero = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
    // SAFETY: our own process and four valid out pointers.
    let ok = unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut created,
            &mut exited,
            &mut kernel,
            &mut user,
        )
    };
    let now = Instant::now();
    // FILETIME: 100 ns units since 1601, 11,644,473,600 s before 1970.
    let created = (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime);
    let created = Duration::from_nanos(created.saturating_mul(100));
    let since_1601 = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        + Duration::from_secs(11_644_473_600);
    let start = since_1601
        .checked_sub(created)
        .filter(|_| ok != 0 && created != Duration::ZERO)
        .and_then(|age| now.checked_sub(age));
    match start {
        Some(start) => start,
        None => {
            tracing::warn!("input script: no process start time; seconds count from now");
            now
        }
    }
}

/// The host's input, with the script `SUSPECT_INPUT_SCRIPT` names played on
/// slot 0; the host's alone when it is unset, unreadable or has a bad line.
pub(super) fn wrap(host: Box<dyn Source>) -> Box<dyn Source> {
    let Some(path) = std::env::var_os("SUSPECT_INPUT_SCRIPT").filter(|p| !p.is_empty()) else {
        return host;
    };
    let path = std::path::PathBuf::from(path);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) => {
            tracing::warn!(path = %path.display(), %e, "input script: not read, none is played");
            return host;
        }
    };
    match parse(&text) {
        Ok(steps) => {
            let started = process_start();
            tracing::info!(
                path = %path.display(),
                steps = steps.len(),
                process_age_s = format_args!("{:.1}", started.elapsed().as_secs_f64()),
                "input script: played on pad slot 0, which is connected from now on"
            );
            Box::new(Scripted {
                host,
                started,
                world: None,
                sample: None,
                pending: steps,
                buttons: 0,
                releases: Vec::new(),
                sticks: [None; 2],
                triggers: [None; 2],
            })
        }
        Err((line, e)) => {
            tracing::warn!(path = %path.display(), line, "input script: refused, none is played: {e}");
            host
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn world_steps_and_repeats_parse() {
        let steps = parse(
            "10s every 3s until world press A 200\nworld+2s down A # hold\nworld up A\nf30 press B\n",
        )
        .expect("parses");
        assert_eq!(steps.len(), 4);
        assert_eq!(steps[0].when, When::Seconds(Duration::from_secs(10)));
        assert_eq!(steps[0].every, Some(Duration::from_secs(3)));
        assert_eq!(steps[0].until, Some(When::World(Duration::ZERO)));
        assert_eq!(steps[0].what, What::Press(A, Duration::from_millis(200)));
        assert_eq!(steps[1].when, When::World(Duration::from_secs(2)));
        assert_eq!((steps[1].every, steps[1].until), (None, None));
        assert_eq!(steps[2].what, What::Up(A));
        assert_eq!(steps[3].when, When::Frame(30));
    }

    #[test]
    fn bad_repeats_are_refused() {
        assert_eq!(parse("1s every 0s press A").map_err(|e| e.0), Err(1));
        assert_eq!(parse("world+x press A").map_err(|e| e.0), Err(1));
        assert_eq!(parse("2s until worlds press A").map_err(|e| e.0), Err(1));
    }

    #[test]
    fn world_draws_need_a_frame_and_enough_draws() {
        assert!(!world_draws(0, u64::MAX));
        assert!(!world_draws(24, 11_999));
        assert!(world_draws(24, 12_000));
        assert!(!world_draws(u64::MAX, u64::MAX));
    }

    #[test]
    fn rejects_invalid_periods_and_unrepresentable_holds() {
        for line in [
            "0s every NaNs press A",
            "world+infs press B",
            "1s every 1s every 2s down A",
            "1s until f1 until f2 down A",
            "1s press A 18446744073709551615",
        ] {
            assert!(parse(line).is_err(), "{line}");
        }
    }

    #[test]
    fn repeated_holds_do_not_grow_or_release_early() {
        let now = Instant::now();
        let mut releases = Vec::new();
        let mut buttons = 0;
        press(&mut releases, &mut buttons, now, A, Duration::MAX);
        assert!(releases.is_empty());
        assert_eq!(buttons, 0);
        for n in 1..=1000 {
            press(&mut releases, &mut buttons, now, A, Duration::from_millis(n));
        }
        press(&mut releases, &mut buttons, now, A, PRESS);
        assert_eq!(releases, vec![(now + Duration::from_secs(1), A)]);
        assert_eq!(buttons, A);
    }
}
