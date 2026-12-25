//! The benchmark's page of the menu: where the player is, the start, and the
//! results, two of which can be put side by side.

use std::sync::Mutex;

use bogdy_gpu::overlay::theme;

use super::view::{Control, Fact, Help, RowView, View};
use super::{BENCH_PAGE, CONFIRM, LEFT, RIGHT, State, TOGGLE, close_with, frame, say, tr};
use crate::benchmark::{self, Bench, Value};

/// Places to repeat a run at; the last is the player's own words.
const SCENES: [(&str, &str); 6] = [
    ("bench.scene.drive_city", "Driving through Vice City"),
    ("bench.scene.walk_city", "Walking downtown"),
    ("bench.scene.beach", "Beach"),
    ("bench.scene.night_rain", "Night or rain"),
    ("bench.scene.indoors", "Indoors"),
    ("bench.scene.own", "My own name"),
];
const OWN: usize = SCENES.len() - 1;
/// The longest name typed.
const LONGEST: usize = 40;

/// What the page keeps while the game runs.
#[derive(Default)]
pub(super) struct Desk {
    scene: usize,
    own: String,
    typing: Option<Typing>,
    /// The results put side by side, by name.
    marks: [Option<String>; 2],
    results: Vec<Bench>,
    /// The run just finished, to be shown when the files are read.
    finished: Option<String>,
}

/// The results as a thread read them, until the menu takes them.
static READ: Mutex<Option<Vec<Bench>>> = Mutex::new(None);

impl Desk {
    pub(super) fn stop_typing(&mut self) {
        self.typing = None;
    }
}

/// A name being typed: its text and the keys down at the last poll.
struct Typing {
    text: String,
    held: Vec<u8>,
}

impl Typing {
    /// This poll's keys. `Some(true)`: done, `Some(false)`: left as it was.
    fn keys(&mut self, down: &[u8]) -> Option<bool> {
        let fresh: Vec<u8> = down.iter().copied().filter(|k| !self.held.contains(k)).collect();
        self.held = down.to_vec();
        for key in fresh {
            let c = match key {
                0x0D => return Some(true),
                0x1B => return Some(false),
                0x08 => {
                    self.text.pop();
                    continue;
                }
                b'A'..=b'Z' => char::from(key).to_ascii_lowercase(),
                b'0'..=b'9' => char::from(key),
                0x60..=0x69 => char::from(key - 0x60 + b'0'),
                0x20 if !self.text.is_empty() && !self.text.ends_with(' ') => ' ',
                0xBD | 0x6D => '-',
                _ => continue,
            };
            if self.text.chars().count() < LONGEST {
                self.text.push(if self.text.is_empty() { c.to_ascii_uppercase() } else { c });
            }
        }
        None
    }
}

/// Has the results read again, as the menu opens, by a thread of its own;
/// after a run, the menu opens on its result.
pub(super) fn look(s: &mut State) {
    match benchmark::take_last() {
        Some(Ok(stem)) => {
            s.menu.page = BENCH_PAGE;
            s.menu.note = Some(say("bench.written", &[&stem]));
            s.menu.bench.finished = Some(stem);
        }
        Some(Err(why)) => s.menu.note = Some(say(why, &[])),
        None => {}
    }
    if cfg!(test) {
        return;
    }
    let folder = benchmark::folder(&s.path);
    let read = std::thread::Builder::new().name("suspect-results".into()).spawn(move || {
        let found = benchmark::results(&folder);
        *READ.lock().unwrap_or_else(|e| e.into_inner()) = Some(found);
    });
    if let Err(e) = read {
        tracing::warn!(%e, "menu: the benchmark's results are not read");
    }
}

/// Takes the results that were read; `true` if there were any to take.
pub(super) fn arrived(s: &mut State) -> bool {
    let Some(found) = READ.try_lock().ok().and_then(|mut r| r.take()) else { return false };
    let desk = &mut s.menu.bench;
    desk.results = found;
    if let Some(stem) = desk.finished.take()
        && let Some(i) = desk.results.iter().position(|b| b.stem == stem)
    {
        s.menu.cursor[BENCH_PAGE] = i + 2;
    }
    true
}

/// The keys while a name is typed; `true` if they were taken.
pub(super) fn typing(s: &mut State, raw_vks: &[u8]) -> bool {
    let Some(t) = &mut s.menu.bench.typing else { return false };
    if let Some(done) = t.keys(raw_vks) {
        let text = t.text.trim().to_owned();
        s.menu.bench.typing = None;
        if done && !text.is_empty() {
            s.menu.bench.own = text;
        }
    }
    true
}

pub(super) fn is_typing(s: &State) -> bool {
    s.menu.bench.typing.is_some()
}

fn scene(s: &State) -> String {
    let b = &s.menu.bench;
    if b.scene == OWN && !b.own.is_empty() {
        return b.own.clone();
    }
    tr(SCENES[b.scene].0, SCENES[b.scene].1).to_owned()
}

#[derive(Clone, Copy)]
enum Row {
    Scene,
    Start,
    Result(usize),
}

fn rows(s: &State) -> Vec<Row> {
    let mut rows = vec![Row::Scene, Row::Start];
    rows.extend((0..s.menu.bench.results.len()).map(Row::Result));
    rows
}

pub(super) fn count(s: &State) -> usize {
    rows(s).len()
}

pub(super) fn act(s: &mut State, held: u32) {
    let Some(&row) = rows(s).get(s.menu.cursor[BENCH_PAGE]) else { return };
    let n = SCENES.len();
    match row {
        Row::Scene if held & LEFT != 0 => s.menu.bench.scene = (s.menu.bench.scene + n - 1) % n,
        Row::Scene if held & RIGHT != 0 => s.menu.bench.scene = (s.menu.bench.scene + 1) % n,
        Row::Scene if held & CONFIRM != 0 => {
            s.menu.bench.scene = OWN;
            // The Enter that starts it is not typed.
            s.menu.bench.typing = Some(Typing { text: String::new(), held: vec![0x0D] });
        }
        Row::Start if held & CONFIRM != 0 => start(s),
        Row::Result(i) if held & CONFIRM != 0 => {
            let stem = s.menu.bench.results[i].stem.clone();
            let marks = &mut s.menu.bench.marks;
            match marks.iter().position(|m| m.as_ref() == Some(&stem)) {
                Some(at) => marks[at] = None,
                None if marks[0].is_none() => marks[0] = Some(stem),
                None => marks[1] = Some(stem),
            }
        }
        _ => {}
    }
}

fn start(s: &mut State) {
    let refused = if !s.menu.draft.is_empty() {
        Some("bench.staged")
    } else if bogdy_gpu::metrics::last_second().is_none() {
        Some("bench.not_playing")
    } else if !benchmark::start(benchmark::folder(&s.path), scene(s), conditions(s)) {
        Some("bench.busy")
    } else {
        None
    };
    match refused {
        Some(why) => s.menu.note = Some(say(why, &[])),
        None => close_with(s, CONFIRM | TOGGLE),
    }
}

/// The menu's share of what a result says: the profile, the limits and every
/// option in force, by their own words.
fn conditions(s: &State) -> Vec<(String, Value)> {
    let in_force = crate::settings::in_force(s);
    let of = |key: &str| in_force.iter().find(|o| o.0 == key).map_or(Value::None, |o| Value::from(o.1.as_str()));
    let mut out = vec![
        ("profile".to_owned(), Value::from(super::optimize::current(s))),
        ("fps_limit".to_owned(), of("frame_rate")),
        ("vsync".to_owned(), of("vsync")),
    ];
    out.extend(in_force.iter().map(|(key, value)| (format!("setting.{key}"), Value::from(value.as_str()))));
    out
}

fn figure(b: &Bench, key: &str) -> String {
    match b.get(key) {
        Value::Number(v) if *v >= 1000.0 => format!("{v:.0}"),
        Value::Number(v) => format!("{v:.1}"),
        Value::Text(t) if key == "profile" => bogdy_core::i18n::lookup(&format!("profile.{t}")).unwrap_or(t).to_owned(),
        other => other.shown(),
    }
}

pub(super) fn view(s: &State) -> View {
    let list = rows(s);
    let mut view = frame(s, BENCH_PAGE, list.len());
    let desk = &s.menu.bench;
    for slot in 0..s.menu.layout().visible {
        let Some(&r) = list.get(view.first + slot) else { break };
        view.rows.push(match r {
            Row::Scene => RowView {
                label: tr("bench.scene", "Scene or route").to_owned(),
                value: desk.typing.as_ref().map_or_else(|| scene(s), |t| format!("{}_", t.text)),
                editing: desk.typing.is_some(),
                arrows: desk.typing.is_none(),
                ..RowView::default()
            },
            Row::Start => RowView {
                label: tr("bench.start", "60-second benchmark").to_owned(),
                value: tr("bench.start_now", "Start").to_owned(),
                control: Control::Button,
                ..RowView::default()
            },
            Row::Result(i) => {
                let b = &desk.results[i];
                let mark = desk.marks.iter().position(|m| m.as_ref() == Some(&b.stem));
                RowView {
                    label: format!("{}  {}", b.get("date").shown().get(5..16).unwrap_or_default(), b.get("scene").shown()),
                    group: (i == 0).then(|| tr("bench.results", "Saved results")),
                    value: say("bench.row", &[&figure(b, "avg_fps"), &figure(b, "p99_ms")]),
                    tag: mark.map(|m| [("A", theme::GREEN), ("B", theme::BRIGHT)][m]),
                    ..RowView::default()
                }
            }
        });
    }
    view.help = match list.get(s.menu.cursor[BENCH_PAGE]) {
        Some(&Row::Result(i)) if s.menu.bar.is_none() => result_help(s, i),
        _ => Help {
            name: tr("bench.title", "Benchmark").to_owned(),
            about: say("bench.about", &[]),
            effect: Some((say("bench.saved_in", &[]), theme::GREEN)),
            ..Help::default()
        },
    };
    view
}

fn result_help(s: &State, i: usize) -> Help {
    let desk = &s.menu.bench;
    let marked = |m: usize| desk.marks[m].as_ref().and_then(|stem| desk.results.iter().find(|r| &r.stem == stem));
    if let (Some(first), Some(second)) = (marked(0), marked(1)) {
        return compared_help(first, second);
    }
    let r = &desk.results[i];
    let fact = |key: &str| -> Fact { (benchmark::name(key), figure(r, key), theme::WHITE) };
    Help {
        name: r.get("scene").shown(),
        facts: [
            "avg_fps", "min_fps", "low_1pct_fps", "low_01pct_fps", "p95_ms", "p99_ms", "over_60fps_budget_pct", "frames_over_50_ms",
            "hitches_100ms_per_min", "freezes_500ms", "seconds_left_out", "vram_peak_mb", "gpu_busy_estimate_ms",
            "internal_resolution", "profile", "version", "commit",
        ]
        .map(fact)
        .into(),
        effect: Some((say(if desk.marks[0].is_some() { "bench.mark_second" } else { "bench.mark_first" }, &[]), theme::GREEN)),
        ..Help::default()
    }
}

fn compared_help(first: &Bench, second: &Bench) -> Help {
    let (rows, differ) = benchmark::compare(first, second);
    let mut h = Help { name: tr("bench.compare", "A against B").to_owned(), ..Help::default() };
    h.pairs.push((String::new(), "A".into(), "B".into(), String::new(), theme::DIM));
    for r in rows {
        let (change, colour) = match r.change {
            // Under one in a hundred says nothing in one run each.
            Some((pct, _)) if pct.abs() < 1.0 => (format!("{pct:+.1} %"), theme::DIM),
            Some((pct, better)) => (format!("{pct:+.1} %"), if better { theme::GREEN } else { theme::AMBER }),
            None => ("-".into(), theme::DIM),
        };
        let short = |b: &Bench| if b.get(r.key) == &Value::None { "-".to_owned() } else { figure(b, r.key) };
        h.pairs.push((benchmark::name(r.key), short(first), short(second), change, colour));
    }
    h.effect = Some(if differ.is_empty() {
        (say("bench.same", &[]), theme::GREEN)
    } else {
        let names: Vec<String> = differ.iter().map(|k| benchmark::name(k)).collect();
        (say("bench.differ", &[&names.join(", ")]), theme::AMBER)
    });
    h.status = Some((say("bench.one_run", &[]), theme::DIM));
    h
}

#[cfg(test)]
pub(super) fn pretend(s: &mut State, results: Vec<Bench>, marked: bool) {
    s.menu.bench.marks = if marked { [Some(results[0].stem.clone()), Some(results[1].stem.clone())] } else { [None, None] };
    s.menu.bench.results = results;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_type_a_name_with_the_keyboard_alone() {
        let mut t = Typing { text: String::new(), held: vec![0x0D] };
        // The Enter that began it is still down: it does not end it.
        assert_eq!(t.keys(&[0x0D]), None);
        for keys in [&b"R"[..], b"RU", b"U", &[], b"T", &[], b"A", &[0x20], &[], &[0x20], b"2", &[0x62], b"A", &[0x08]] {
            assert_eq!(t.keys(keys), None);
        }
        assert_eq!(t.text, "Ruta 22");
        assert_eq!(t.keys(&[0x0D]), Some(true));
        assert_eq!(Typing { text: "x".into(), held: vec![] }.keys(&[0x1B]), Some(false));
    }
}
