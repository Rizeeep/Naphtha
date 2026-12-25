//! After the card was lost: what the report says in short, and one start with
//! the safest settings known (`BOGDY_SAFE_AFTER_LOSS`, on unless `0`).
//!
//! A run that loses the device, or that the title's own watchdog ends after
//! 30 s with no frame, leaves a note in the pipeline cache's folder
//! ([`note_loss`]). The next start takes it ([`begin`]) and runs once with
//! [`SAFE`] over whatever the scripts, the environment or the settings say:
//! queue calls on the title's own threads, card memory never placed twice
//! and let go late. None of them changes the picture. If the loss was a call
//! D3D12 refused (`DXGI_ERROR_INVALID_CALL`, #350, #535: each at the first
//! generated frame) and not a hang, frame generation is off for that start
//! too. The start after it has the switches it had before; nothing is written
//! to the settings.
//!
//! DRED is on for that start, and for one more if the loss was not named by
//! DRED itself (`crate::host`'s note): a safe start that does not hang would
//! else use up the one start that could have named the program. That second
//! start may run slower for it, and [`begin`] says so.

use std::path::Path;
use std::sync::Mutex;

/// The note's file, in the pipeline cache's folder.
const NOTE: &str = "safe-next-start";
const SWITCH: &str = "BOGDY_SAFE_AFTER_LOSS";
/// `DXGI_ERROR_INVALID_CALL`.
const INVALID_CALL: u32 = 0x887A_0001;

/// What a safe start runs with. None of it changes a pixel or a prepared
/// pipeline (`pipeline/manifest.rs`, `RUNTIME_ONLY`); together they cost speed.
const SAFE: [(&str, &str); 6] = [
    // The title's submissions on the thread that makes them, in its order
    // (`BOGDY_SUBMIT_EARLY` needs submit ahead: off with it).
    ("BOGDY_SUBMIT_AHEAD", "0"),
    ("BOGDY_CPU_PROFILE", "safe"),
    // A freed range of a copies' heap is not placed again (V2.5).
    ("BOGDY_COPY_SLAB_REUSE", "0"),
    // What is let go waits for 16 more submissions.
    ("BOGDY_RETIRE_HOLD", "1"),
    // One kind of queue, as without the switch on AMD; `BOGDY_ASYNC_OVERLAP`
    // does nothing without it.
    ("BOGDY_ASYNC_COMPUTE", "0"),
    ("BOGDY_TITLE_ASYNC", "0"),
];

/// Programs that were on the card in players' reports of it hanging, and what
/// they are. A program named here is a suspect and not a proof.
const KNOWN: [(&str, &str); 6] = [
    ("3592426e3e9142d8", "ray tracing of the world's tiles"),
    ("a5650efaef2741c6", "a G-buffer pixel program that discards"),
    ("b5640b1075483a54", "a G-buffer pixel program that discards"),
    ("6590393ed93ff071", "a G-buffer pixel program that discards"),
    ("271a87c54ac648a5", "a G-buffer pixel program that discards"),
    ("d42a2d8a9d2c954a", "a G-buffer pixel program that discards"),
];

/// Where DRED says the card stopped, once read ([`stopped_at`]).
static STOPPED: Mutex<Option<String>> = Mutex::new(None);

/// The menu's settings in force, as one line; `None` if they cannot be read
/// without waiting (`bogdy-hle`).
static SETTINGS: std::sync::OnceLock<fn() -> Option<String>> = std::sync::OnceLock::new();

/// Sets what gives the settings line of a loss's report.
pub fn settings_with(line: fn() -> Option<String>) {
    let _ = SETTINGS.set(line);
}

/// `BOGDY_SAFE_AFTER_LOSS`: on unless `0`/`off`/`false`/`no`.
fn on() -> bool {
    on_for(bogdy_core::switches::var(SWITCH).as_deref())
}

fn on_for(value: Option<&str>) -> bool {
    !value.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"))
}

/// DRED: a list stopped at command `done` of `of`, which runs `program`. The
/// first one said is kept: DRED gives the oldest list first.
pub(crate) fn stopped_at(program: &str, done: usize, of: usize) {
    let mut stopped = STOPPED.lock().unwrap_or_else(|e| e.into_inner());
    if stopped.is_none() {
        *stopped = Some(format!("{program} (command {done} of {of} of its list; DRED)"));
    }
}

/// Whether DRED named the program of this run's loss so far. Does not wait
/// without a limit: an exception's report asks it too.
pub(crate) fn named() -> bool {
    crate::host::lock_soon(&STOPPED).is_some_and(|stopped| stopped.is_some())
}

/// The program noted last at or before command `done`: `markers` are the
/// places of the marker commands and their texts, in order.
pub(crate) fn program_at(markers: &[(u32, String)], done: usize) -> Option<&str> {
    markers.iter().rev().find(|(at, _)| *at as usize <= done).map(|(_, text)| text.as_str())
}

/// The [`KNOWN`] programs among `names`, once each.
fn suspects<'a>(names: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for name in names {
        for (hash, what) in KNOWN {
            if name.contains(hash) && !found.iter().any(|f| f.starts_with(hash)) {
                found.push(format!("{hash}, {what}"));
            }
        }
    }
    found
}

/// The piece of a report's summary that begins with `from`, up to its `;`.
fn piece<'a>(summary: &'a str, from: &str) -> Option<&'a str> {
    let at = summary.find(from)?;
    summary[at..].split(';').next().map(str::trim)
}

/// The short block of a loss's report: the reason, the program, the card's
/// memory, the settings that matter and what the next start does. `summary`
/// is the report's long line, `names` the pipelines of the lists that were on
/// the card, oldest first, `unnamed` why there is no program where DRED gave
/// none, `dred_next` whether the next start records it.
pub(crate) fn in_short(reason: &str, summary: &str, names: &[String], unnamed: &str, dred_next: bool) -> String {
    let stopped = STOPPED.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let settings = SETTINGS.get().and_then(|line| line()).unwrap_or_else(|| "not read".to_owned());
    let switches: Vec<String> = SAFE
        .iter()
        .map(|(name, _)| format!("{name}={}", bogdy_core::switches::var(name).as_deref().unwrap_or("default")))
        .collect();
    let next = next(on(), stopped.is_some(), dred_next);
    let program = stopped.as_deref().ok_or(unnamed);
    short(reason, program, names, piece(summary, "card memory"), &settings, &switches.join(" "), next)
}

/// What the next start does, for the report.
fn next(safe: bool, named: bool, dred: bool) -> &'static str {
    match (safe, named, dred) {
        (true, true, true) => "the safest settings once, with DRED",
        (true, false, true) => "the safest settings once, and DRED for two starts to name the program",
        (true, _, false) => "the safest settings once, without DRED's breadcrumbs (BOGDY_AMD_DRED or BOGDY_D3D12_DRED)",
        (false, _, true) => "as this one, with DRED (BOGDY_SAFE_AFTER_LOSS=0)",
        (false, _, false) => "as this one (BOGDY_SAFE_AFTER_LOSS=0)",
    }
}

/// `stopped`: the program DRED named, or why none has a name.
fn short(
    reason: &str,
    stopped: Result<&str, &str>,
    names: &[String],
    memory: Option<&str>,
    settings: &str,
    switches: &str,
    next: &str,
) -> String {
    let mut program = stopped.map_or_else(
        |why| match names.first() {
            Some(first) => format!("not known ({why}); the oldest list on the card began with {first}"),
            None => format!("not known ({why}; no list of ours seen on the card)"),
        },
        str::to_owned,
    );
    let suspects = suspects(stopped.ok().into_iter().chain(names.iter().map(String::as_str)));
    if !suspects.is_empty() {
        program.push_str(&format!("; on the card, and known from other reports: {}", suspects.join("; ")));
    }
    format!(
        "\n  in short:\n    reason: {reason}\n    last program: {program}\n    {}\n    settings: {settings}; {switches}\n    next start: {next}",
        memory.unwrap_or("card memory not read")
    )
}

/// Leaves the note for the next start. `code`: the removal reason, 0 for a
/// run that stopped with no loss said. Best effort.
pub(crate) fn note_loss(dir: &Path, code: u32) {
    if on() {
        let _ = std::fs::write(dir.join(NOTE), format!("{code:#010x}\n"));
    }
}

/// Takes the note in `dir`: the code it holds (0 where it cannot be read). The
/// loss's note for submit ahead goes with it: a safe start has submit ahead off
/// and would not take that note, which would turn it off in the next one too.
fn take(dir: &Path) -> Option<u32> {
    let path = dir.join(NOTE);
    let text = std::fs::read_to_string(&path).ok()?;
    // A note that cannot be deleted would make every start a safe one.
    std::fs::remove_file(&path).ok()?;
    let _ = std::fs::remove_file(dir.join(crate::host::SUBMIT_AHEAD_NOTE));
    Some(u32::from_str_radix(text.trim().trim_start_matches("0x"), 16).unwrap_or(0))
}

/// Whether the loss of `code` also takes frame generation out of the safe start.
fn without_generation(code: u32) -> bool {
    code == INVALID_CALL
}

/// What is said of the start after the safe one. `dred`: the loss had no
/// name, so that start has its share of the note too.
fn after(dred: bool) -> &'static str {
    if dred {
        "The next one has your settings again, but may run slower too: DRED can stay on in it, as the loss could not be tied to a program"
    } else {
        "The next one is as before"
    }
}

/// Before anything reads a switch: if the last run left a note in the pipeline
/// cache's folder `dir`, this start runs with the safest settings. Returns
/// what is said of it.
pub fn begin(dir: &Path) -> Option<String> {
    if !on() {
        return None;
    }
    let code = take(dir)?;
    for (name, value) in SAFE {
        bogdy_core::switches::force(name, value);
    }
    let mut set: Vec<String> = SAFE.iter().map(|(name, value)| format!("{name}={value}")).collect();
    if without_generation(code) {
        // SAFETY: Windows' environment calls take a lock of their own.
        unsafe {
            std::env::set_var("VICTORY_FORCE_FRAME_GENERATION", "off");
            std::env::set_var("BOGDY_FRAME_GENERATION", "off");
        }
        set.push("frame generation off".to_owned());
    }
    let why = if code == 0 { "stopped with no frame for a long time".to_owned() } else { format!("lost the graphics card ({code:#010X})") };
    let said = format!(
        "safe start: the last run {why}; this start only, with the safest settings: {}. The picture's quality is the \
         same; it may run slower. {} ({SWITCH}=0: no safe starts)",
        set.join(", "),
        after(crate::host::removal_note_holds_two(dir))
    );
    tracing::warn!("{said}");
    Some(said)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("bogdy-safestart-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn should_take_a_note_once() {
        let dir = folder("once");
        assert_eq!(take(&dir), None);
        note_loss(&dir, 0x887A_0006);
        assert_eq!(take(&dir), Some(0x887A_0006));
        assert_eq!(take(&dir), None, "one safe start for a loss");
        std::fs::write(dir.join(NOTE), b"\0\0torn").unwrap();
        assert_eq!(take(&dir), Some(0), "a torn note still says that something was lost");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn should_run_a_safe_start_without_the_compute_queue_a_test_asked_for() {
        for name in ["BOGDY_ASYNC_COMPUTE", "BOGDY_TITLE_ASYNC"] {
            assert!(SAFE.contains(&(name, "0")), "{name}");
        }
        // `force` reaches only what is read through `switches`.
        assert!(!include_str!("queues.rs").contains("env::var(\"BOGDY_ASYNC_COMPUTE"));
    }

    #[test]
    fn should_leave_frame_generation_alone_after_a_hang() {
        assert!(without_generation(INVALID_CALL));
        assert!(!without_generation(0x887A_0006));
        assert!(!without_generation(0x887A_0005));
        assert!(!without_generation(0));
    }

    #[test]
    fn should_be_on_unless_turned_off() {
        assert!(on_for(None) && on_for(Some("1")) && on_for(Some("")));
        assert!(!on_for(Some("0")) && !on_for(Some(" OFF ")) && !on_for(Some("no")));
    }

    #[test]
    fn should_name_the_program_whose_marker_is_last_before_the_stop() {
        let markers = [(0, "indirect a".to_owned()), (2, "dispatch b".to_owned()), (9, "mesh c".to_owned())];
        assert_eq!(program_at(&markers, 1), Some("indirect a"));
        assert_eq!(program_at(&markers, 3), Some("dispatch b"));
        assert_eq!(program_at(&markers, 8), Some("dispatch b"));
        assert_eq!(program_at(&markers[1..], 1), None);
        assert_eq!(program_at(&[], 5), None);
    }

    #[test]
    fn should_say_the_named_program_and_what_is_known_of_it() {
        let text = short(
            "0x887A0006 DXGI_ERROR_DEVICE_HUNG",
            Ok("indirect [compute 3592426e3e9142d8] (command 114 of 230 of its list; DRED)"),
            &["[vertex 1, pixel 2]".to_owned()],
            Some("card memory 7 of 9 MB budget (77%), 1 MB in shared memory"),
            "frame_generation=2x",
            "BOGDY_SUBMIT_AHEAD=default",
            next(true, true, true),
        );
        assert!(text.contains("last program: indirect [compute 3592426e3e9142d8] (command 114 of 230"), "{text}");
        assert!(text.contains("3592426e3e9142d8, ray tracing"), "{text}");
        assert!(text.contains("\n    card memory 7 of 9 MB"), "{text}");
        assert!(text.contains("frame_generation=2x; BOGDY_SUBMIT_AHEAD=default"), "{text}");
        assert_eq!(text.trim().lines().count(), 6, "{text}");
    }

    #[test]
    fn should_not_call_a_program_the_last_one_without_dred() {
        let names = ["[vertex 1]".to_owned(), "[pixel a5650efaef2741c6]".to_owned(), "[pixel a5650efaef2741c6]".to_owned()];
        let text = short("r", Err("no DRED in this run"), &names, None, "s", "w", next(true, false, true));
        assert!(text.contains("last program: not known (no DRED in this run); the oldest list on the card began with [vertex 1]"), "{text}");
        assert_eq!(text.matches("a5650efaef2741c6").count(), 1, "{text}");
        assert!(text.contains("DRED for two starts"), "{text}");
        let text = short("r", Err("DRED was on and named no program"), &[], None, "s", "w", next(true, false, false));
        assert!(text.contains("last program: not known (DRED was on and named no program; no list of ours"), "{text}");
        assert!(!text.contains("two starts") && !text.contains("no DRED in this run"), "{text}");
    }

    #[test]
    fn should_leave_the_start_after_the_safe_one_as_it_was() {
        let dir = folder("after");
        note_loss(&dir, 0x887A_0006);
        let ahead = dir.join(crate::host::SUBMIT_AHEAD_NOTE);
        std::fs::write(&ahead, b"x").unwrap();
        assert!(take(&dir).is_some());
        assert!(!ahead.exists(), "submit ahead is off in one start, not in two");
        std::fs::write(&ahead, b"x").unwrap();
        assert!(take(&dir).is_none());
        assert!(ahead.exists(), "with no safe start the note is submit ahead's own to take");
        assert_eq!(after(false), "The next one is as before");
        assert!(after(true).contains("may run slower"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn should_cut_the_memory_out_of_the_summary() {
        let summary = "reason x; card Radeon, 8146 MB own memory; driver 1; card memory 6 of 7 MB budget (93%), 7 MB in shared memory; settings: a";
        assert_eq!(piece(summary, "card memory"), Some("card memory 6 of 7 MB budget (93%), 7 MB in shared memory"));
        assert_eq!(piece("nothing", "card memory"), None);
    }
}
