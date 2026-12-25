//! How the monitor looks: the drawing of a [`Readout`] in its three sizes.
//! Every figure has a place of its own that does not depend on the others or
//! on its length, so nothing moves as the figures change.

use super::super::scene::{Align, Item, Part, Rgb, Scene, Weight, area};
use super::super::theme;
use super::alerts::Kind;
use super::readout::{Driver, GRAPH, HISTORY, Inside, Presented, Readout};
use super::{Mode, SHOW_CPU, SHOW_GPU, SHOW_GRAPH, SHOW_MEMORY, SHOW_MODES, SHOW_SENSORS, tr};
use crate::branding::{LABEL, PRODUCT_NAME};
use crate::metrics::{BUDGET_60_MS, Limit, is_stutter};

const PAD: f32 = 16.0;
const COMPACT: f32 = 432.0;
const ADVANCED: f32 = 440.0;
const DEVELOPER: f32 = 480.0;

const SMALL: f32 = 13.0;
const BODY: f32 = 14.0;

fn gb(bytes: u64) -> f64 {
    bytes as f64 / f64::from(1u32 << 30)
}

/// A size: GB with a decimal from 1 GB on, else MB.
fn size(bytes: u64) -> String {
    if bytes >= 1 << 30 { format!("{:.1} GB", gb(bytes)) } else { format!("{} MB", bytes >> 20) }
}

fn no_data() -> &'static str {
    tr("perf.no_data", "no data")
}

fn said(key: &str, figures: &[&dyn std::fmt::Display]) -> String {
    bogdy_core::i18n::format(key, figures)
}

/// The drawing's cursor: the scene and how far down it is.
struct Pen {
    s: Scene,
    y: f32,
}

impl Pen {
    fn width(&self) -> f32 {
        self.s.width
    }

    fn right(&self) -> f32 {
        self.s.width - PAD
    }

    fn inner(&self) -> f32 {
        self.s.width - 2.0 * PAD
    }

    fn rule(&mut self) {
        let w = self.width();
        self.s.rect(area(0.0, self.y, w, 1.0), 0.0, theme::LINE);
    }

    fn left(&mut self, dy: f32, text: &str, size: f32, weight: Weight, colour: Rgb) {
        self.s.text(PAD, self.y + dy, text, size, weight, colour, Align::Left);
    }

    fn at_right(&mut self, dy: f32, text: impl Into<String>, size: f32, weight: Weight, colour: Rgb) {
        let x = self.right();
        self.s.text(x, self.y + dy, text, size, weight, colour, Align::Right);
    }

    /// A label and its value at the two sides; the label is never cut by the value.
    fn row(&mut self, label: &str, value: impl Into<String>, colour: Rgb) {
        self.left(11.0, label, BODY, Weight::Regular, theme::TEXT);
        self.at_right(11.0, value, BODY, Weight::Semibold, colour);
        self.y += 22.0;
    }

    /// A share with its figure and bar.
    fn meter(&mut self, label: &str, value: String, share: f32, colour: Rgb) {
        self.left(10.0, label, BODY, Weight::Regular, theme::TEXT);
        self.at_right(10.0, value, BODY, Weight::Semibold, theme::WHITE);
        let (w, y) = (self.inner(), self.y + 21.0);
        self.s.rect(area(PAD, y, w, 4.0), 0.0, theme::TRACK);
        let done = w * share.clamp(0.0, 1.0);
        if done >= 1.0 {
            self.s.rect(area(PAD, y, done, 4.0), 0.0, colour);
        }
        self.y += 33.0;
    }
}

fn number(text: String, size: f32, colour: Rgb) -> Part {
    Part::Text { text, size, weight: Weight::Display, colour, spacing: 0.0 }
}

fn unit(text: impl Into<String>, size: f32, colour: Rgb) -> Part {
    Part::Text { text: text.into(), size, weight: Weight::Semibold, colour, spacing: 0.0 }
}

/// Green, amber from `from` on.
fn warn_from(value: f32, from: f32) -> Rgb {
    if value >= from { theme::AMBER } else { theme::GREEN }
}

/// The share of the budget in colour: what the memory manager's lines are.
fn budget_colour(share: f32) -> Rgb {
    match share {
        s if s >= 0.95 => theme::RED,
        s if s >= 0.85 => theme::AMBER,
        _ => theme::GREEN,
    }
}

/// The panel of `r`.
pub(super) fn draw(r: &Readout) -> Scene {
    let width = match r.mode {
        Mode::Developer => DEVELOPER,
        Mode::Advanced => ADVANCED,
        Mode::Hidden | Mode::Compact => COMPACT,
    };
    let mut p = Pen { s: Scene::new(width, 100.0), y: 0.0 };
    if r.mode < Mode::Advanced {
        compact(&mut p, r);
    } else {
        full(&mut p, r);
    }
    for &alert in &r.alerts {
        warning(&mut p, alert, r.mode >= Mode::Advanced);
    }
    framed(p)
}

/// The body on its ground, as high as it came out.
fn framed(p: Pen) -> Scene {
    let mut s = Scene::new(p.s.width, p.y.ceil());
    let all = area(0.0, 0.0, s.width, s.height);
    s.rect(all, 0.0, theme::GROUND);
    s.items.extend(p.s.items);
    s.border(all, 0.0, 1.0, theme::LINE);
    s
}

/// A warning: its mark, what it is and, with room, what to do.
fn warning(p: &mut Pen, alert: Kind, with_help: bool) {
    let colour = if alert.serious() { theme::RED } else { theme::AMBER };
    let (what, to_do) = alert.text();
    let h = if with_help { 44.0 } else { 26.0 };
    let w = p.width();
    p.s.rect(area(0.0, p.y, w, h), 0.0, theme::EDGE);
    p.s.rect(area(0.0, p.y, 4.0, h), 0.0, colour);
    p.s.text(PAD + 4.0, p.y + 13.0, "!", 17.0, Weight::Bold, colour, Align::Center);
    p.s.text_max(PAD + 16.0, p.y + 13.0, what, BODY, Weight::Semibold, colour, w - 2.0 * PAD - 16.0);
    if with_help {
        p.s.text_max(PAD + 16.0, p.y + 31.0, to_do, SMALL, Weight::Regular, theme::TEXT, w - 2.0 * PAD - 16.0);
    }
    p.y += h + 1.0;
}

/// A count a minute, as short as it can be said: "0", "1.3", "12", "999+".
fn per_minute(v: f64) -> String {
    if v == 0.0 {
        "0".to_owned()
    } else if v < 9.95 {
        format!("{v:.1}")
    } else if v < 999.5 {
        format!("{v:.0}")
    } else {
        "999+".to_owned()
    }
}

/// The hitches of 50 and of 100 ms or more a minute of play, and their
/// colours: a dash while there are too few seconds to say.
fn hitches(r: &Readout) -> [(String, Rgb); 2] {
    let stats = r.stats.as_ref();
    [stats.map(|s| s.hitches_50), stats.map(|s| s.hitches_100)].map(|count| {
        match count.and_then(|n| stats?.per_minute(n)) {
            Some(v) => (per_minute(v), if v > 0.0 { theme::AMBER } else { theme::WHITE }),
            None => ("-".to_owned(), theme::DIM),
        }
    })
}

/// The time 99% of the frames of play do not pass, and its colour: amber
/// past the time of a frame at 30 FPS.
fn p99(r: &Readout) -> (String, Rgb) {
    match r.stats.as_ref() {
        Some(s) => (format!("{:.1} ms", s.p99_ms), warn_from(s.p99_ms as f32, 1000.0 / 30.0 + 0.05)),
        None => ("-".to_owned(), theme::DIM),
    }
}

/// The freezes in play (frames of 500 ms or more between frames of the
/// world) in the last minute's play, and their colour: amber from the first.
fn freezes(r: &Readout) -> (String, Rgb) {
    match r.stats.as_ref() {
        Some(s) => (s.freezes.to_string(), if s.freezes > 0 { theme::AMBER } else { theme::WHITE }),
        None => ("-".to_owned(), theme::DIM),
    }
}

/// Three lines: the rate, its time, the P99 and the 1% low; the hitches a
/// minute and the freezes; the card, the processors and the memory. A fourth
/// with frame generation: what generates, the title's frames and those on
/// the screen.
fn compact(p: &mut Pen, r: &Readout) {
    let dim = |t: &'static str| unit(t, SMALL, theme::DIM);
    match r.rate {
        Some((fps, ms)) => {
            p.s.flow(PAD, 25.0, Align::Left, 6.0, vec![number(format!("{fps:.0}"), 34.0, theme::WHITE), unit("FPS", SMALL, theme::TEXT)]);
            p.s.text(206.0, 27.0, format!("{ms:.1} ms"), 17.0, Weight::Semibold, theme::TEXT, Align::Right);
        }
        None => p.s.text(PAD, 25.0, no_data(), 17.0, Weight::Semibold, theme::DIM, Align::Left),
    }
    // How smooth the last minute of play was.
    let low = r.stats.as_ref().and_then(|s| s.low1_fps);
    let low = low.map_or_else(|| "-".to_owned(), |v| format!("{v:.0}"));
    let (p99, p99_colour) = p99(r);
    p.s.flow(p.right(), 27.0, Align::Right, 6.0, vec![
        dim("P99"),
        unit(p99, BODY, p99_colour),
        Part::Gap(8.0),
        dim(tr("perf.low1", "1% low")),
        unit(low, 17.0, theme::WHITE),
    ]);
    p.y = 48.0;
    // Its hitches, and the freezes in it: what is felt while driving. The
    // thresholds' "ms" is left to the freezes' beside them, and the labels
    // are a size smaller, so that three-figure counts still fit in Spanish.
    let label = |t: &'static str| unit(t, 11.0, theme::DIM);
    let [(h50, c50), (h100, c100)] = hitches(r);
    p.s.flow(PAD, p.y + 10.0, Align::Left, 4.0, vec![
        label(tr("perf.hitches_per_minute", "Hitches/min")),
        label("\u{2265}50"),
        unit(h50, BODY, c50),
        Part::Gap(2.0),
        label("\u{2265}100"),
        unit(h100, BODY, c100),
    ]);
    let (frozen, frozen_colour) = freezes(r);
    p.s.flow(p.right(), p.y + 10.0, Align::Right, 4.0, vec![label(tr("perf.freezes", "Freezes \u{2265}500 ms")), unit(frozen, BODY, frozen_colour)]);
    p.y += 24.0;
    let mut cells = Vec::new();
    if r.show & SHOW_GPU != 0 {
        cells.push((PAD, "GPU", r.second.map(|s| format!("{:.0} %", s.busy_pct)), theme::WHITE));
    }
    if r.show & SHOW_CPU != 0 {
        cells.push((PAD + 100.0, "CPU", r.cpu.map(|c| format!("{:.0} %", c.1)), theme::WHITE));
    }
    if r.show & SHOW_MEMORY != 0 {
        let share = r.vram.map_or(0.0, |(used, budget)| used as f32 / budget.max(1) as f32);
        let colour = if share >= 0.85 { budget_colour(share) } else { theme::WHITE };
        cells.push((PAD + 200.0, "VRAM", r.vram.map(|(used, budget)| format!("{:.1} / {:.1} GB", gb(used), gb(budget))), colour));
    }
    if !cells.is_empty() {
        for (x, label, value, colour) in cells {
            let (value, colour) = value.map_or((no_data().to_owned(), theme::DIM), |v| (v, colour));
            p.s.flow(x, p.y + 10.0, Align::Left, 6.0, vec![dim(label), unit(value, BODY, colour)]);
        }
        p.y += 27.0;
    }
    if r.presented != Presented::Off {
        // The generator first, so that its frames never pass for the title's.
        let [real, _, shown, times] = generation(r.presented);
        let cell = |(label, value, colour): Cell| vec![dim(label), unit(value, BODY, colour)];
        let name = r.generator.clone().unwrap_or_else(|| tr("perf.fg_generic", "Frame generation").to_owned());
        p.s.text_max(PAD, p.y + 8.0, name, BODY, Weight::Bold, theme::BRIGHT, 88.0);
        p.s.flow(PAD + 96.0, p.y + 8.0, Align::Left, 6.0, cell(real));
        p.s.flow(PAD + 186.0, p.y + 8.0, Align::Left, 6.0, cell(shown));
        p.s.flow(p.right(), p.y + 8.0, Align::Right, 6.0, vec![unit(times.1, BODY, times.2)]);
        p.y += 24.0;
    }
}

/// A figure's label, its value and the value's colour.
type Cell = (&'static str, String, Rgb);

/// Frame generation's figures: the title's own frames, the generated ones,
/// all those shown (a second each) and shown over the title's. The
/// generated ones are a dash where the generator does not say how many it
/// shows: never a guess.
fn generation(p: Presented) -> [Cell; 4] {
    let labels = [
        tr("perf.fg_real", "Real"),
        tr("perf.fg_generated", "Generated"),
        tr("perf.fg_shown", "On screen"),
        tr("perf.fg_times", "Multiplier"),
    ];
    let colours = [theme::WHITE, theme::BRIGHT, theme::WHITE, theme::BRIGHT];
    let rate = |v: f64| format!("{v:.0}");
    // `None`: not counted yet; `Some(None)`: not counted by the generator.
    let values: [Option<Option<String>>; 4] = match p {
        Presented::On(g) => [
            Some(Some(rate(g.real_fps))),
            Some(g.generated_fps.map(rate)),
            Some(g.shown_fps.map(rate)),
            Some(g.multiplier.map(|m| format!("\u{00D7}{m:.1}"))),
        ],
        Presented::Off | Presented::Waiting => Default::default(),
    };
    std::array::from_fn(|i| match values[i].clone() {
        Some(Some(v)) => (labels[i], v, colours[i]),
        Some(None) => (labels[i], "\u{2014}".to_owned(), theme::DIM),
        None => (labels[i], "-".to_owned(), theme::DIM),
    })
}

fn full(p: &mut Pen, r: &Readout) {
    let (w, right, inner) = (p.width(), p.right(), p.inner());
    // The brand.
    p.s.rect(area(0.0, 0.0, w, 38.0), 0.0, theme::EDGE);
    p.s.logo(area(PAD - 4.0, 5.0, 28.0, 28.0));
    p.s.flow(PAD + 31.0, 19.0, Align::Left, 0.0, vec![number(PRODUCT_NAME.into(), 15.0, theme::WHITE)]);
    p.s.text(right, 19.0, LABEL, SMALL, Weight::Semibold, theme::GREEN, Align::Right);
    p.y = 38.0;
    p.rule();
    // The rate, large, with the time of a frame.
    match r.rate {
        Some((fps, ms)) => {
            p.s.flow(PAD, p.y + 34.0, Align::Left, 8.0, vec![number(format!("{fps:.0}"), 50.0, theme::WHITE), unit("FPS", BODY, theme::TEXT)]);
            p.at_right(34.0, format!("{ms:.1} ms"), 20.0, Weight::Semibold, theme::WHITE);
        }
        None => p.left(34.0, no_data(), 24.0, Weight::Semibold, theme::DIM),
    }
    p.y += 64.0;
    if r.presented != Presented::Off {
        cells(p, generation(r.presented));
    }
    if let Some([rw, rh, ow, oh]) = r.sizes {
        p.row(tr("perf.render", "Render"), format!("{rw}x{rh}  \u{2192}  {ow}x{oh}"), theme::WHITE);
    }
    p.y += 4.0;
    if r.show & SHOW_GRAPH != 0 {
        graph(p, &r.graph);
    }
    // The last minute.
    p.rule();
    let stats = r.stats.as_ref();
    let rate = |v: Option<f64>| v.map_or_else(|| "-".to_owned(), |v| format!("{v:.0}"));
    cells(p, [
        (tr("perf.average", "Average"), rate(stats.map(|s| s.avg_fps)), theme::WHITE),
        (tr("perf.low1", "1% low"), rate(stats.and_then(|s| s.low1_fps)), theme::WHITE),
        (tr("perf.low01", "0.1% low"), rate(stats.and_then(|s| s.low01_fps)), theme::WHITE),
        (
            tr("perf.stutters", "Stutters"),
            stats.map_or_else(|| "-".to_owned(), |s| s.stutters.to_string()),
            if stats.is_some_and(|s| s.stutters > 0) { theme::AMBER } else { theme::WHITE },
        ),
    ]);
    // The P99 under the average, the hitches a minute under the lows, each
    // given a cell and a half so that their labels are whole at any scale.
    let [(h50, c50), (h100, c100)] = hitches(r);
    let per = |text: String| if text == "-" { text } else { format!("{text}/min") };
    let (p99, p99_colour) = p99(r);
    let quarter = inner / 4.0;
    let row = [
        (0.0, quarter, "P99", p99, p99_colour),
        (quarter, quarter * 1.5, tr("perf.hitches_50", "Hitches \u{2265}50 ms"), per(h50), c50),
        (quarter * 2.5, quarter * 1.5, tr("perf.hitches_100", "Hitches \u{2265}100 ms"), per(h100), c100),
    ];
    p.y -= 6.0;
    for (x, width, label, value, colour) in row {
        p.s.text_max(PAD + x, p.y + 15.0, label, SMALL, Weight::Regular, theme::DIM, width - 6.0);
        p.s.text(PAD + x, p.y + 32.0, value, 15.0, Weight::Semibold, colour, Align::Left);
    }
    p.y += 41.0;
    let window = match stats {
        Some(s) => {
            let counted = match r.minute_s < 55.0 {
                true => said("perf.window_short", &[&format_args!("{:.0}", r.minute_s), &s.frames]),
                false => said("perf.window", &[&s.frames]),
            };
            let left_out = said("perf.left_out_s", &[&format_args!("{:.0}", r.left_out_s)]);
            format!("{counted}  \u{00B7}  {left_out}")
        }
        None if r.minute_s > 0.0 => tr("perf.window_no_play", "Nothing counted yet: loading or in a menu.").to_owned(),
        None => tr("perf.window_none", "Waiting for the game's first frames.").to_owned(),
    };
    p.left(6.0, &window, 12.0, Weight::Regular, theme::DIM);
    p.y += 16.0;
    // The freezes in play: counted in every figure above, and said apart.
    let (frozen, frozen_colour) = freezes(r);
    let label = Part::Text {
        text: tr("perf.freezes", "Freezes \u{2265}500 ms").to_owned(),
        size: 12.0,
        weight: Weight::Regular,
        colour: theme::DIM,
        spacing: 0.0,
    };
    p.s.flow(PAD, p.y + 6.0, Align::Left, 6.0, vec![label, unit(frozen, 12.0, frozen_colour)]);
    p.y += 18.0;
    // What the figures leave out, always said: they are of play alone. Two
    // lines where one might not hold at a small scale.
    let rule = tr("perf.play_rule", "Not counted: menus (<20 draws), their 500 ms+ loads, 2 s after.");
    let lines = if rule.chars().count() as f32 * 6.2 > inner { 2 } else { 1 };
    p.s.paragraph(PAD, p.y + 4.0, inner, 14.0, lines, rule, 11.0, theme::DIM);
    p.y += 14.0 * lines as f32 + 4.0;
    load(p, r);
    if r.show & SHOW_MEMORY != 0 {
        memory(p, r);
    }
    if r.show & SHOW_SENSORS != 0 {
        sensors(p, r);
    }
    if r.show & SHOW_MODES != 0 && !r.techs.is_empty() {
        techs(p, &r.techs);
    }
    if r.show & SHOW_MODES != 0 && !r.modes.is_empty() {
        p.rule();
        let text = r.modes.join("  \u{00B7}  ");
        let lines = if text.chars().count() as f32 * 7.2 > inner { 2 } else { 1 };
        p.s.paragraph(PAD, p.y + 16.0, inner, 18.0, lines, text, SMALL, theme::TEXT);
        p.y += 14.0 + 18.0 * lines as f32;
    }
    if let Some(inside) = &r.inside {
        developer(p, r, inside);
    }
}

/// What runs: a line for each technology that runs (green) or was asked for
/// and does not (amber, with why under it); those nobody asked for in one
/// line.
fn techs(p: &mut Pen, techs: &[(crate::running::Which, crate::running::State)]) {
    use crate::running::State;
    p.rule();
    p.y += 5.0;
    let inner = p.inner();
    let mut off = Vec::new();
    for (which, state) in techs {
        let name = which.name();
        let (value, colour) = match state {
            State::On(words) => (words.as_str(), theme::GREEN),
            State::Held(_) => (tr("perf.not_running", "Not running"), theme::AMBER),
            State::Off => {
                off.push(name);
                continue;
            }
        };
        p.s.text_max(PAD, p.y + 11.0, name, BODY, Weight::Regular, theme::TEXT, inner * 0.6);
        // The value has the room the name leaves (about: the drawing cuts what is longer).
        let room = inner - name.chars().count() as f32 * 7.6 - 16.0;
        let (x, y) = (p.right(), p.y + 11.0);
        let text = value.to_owned();
        p.s.items.push(Item::Text { x, y, text, size: BODY, weight: Weight::Semibold, colour, align: Align::Right, max: room });
        p.y += 22.0;
        if let State::Held(why) = state {
            let lines = if why.chars().count() as f32 * 6.6 > inner { 2 } else { 1 };
            p.s.paragraph(PAD, p.y + 7.0, inner, 16.0, lines, why.as_str(), SMALL, theme::AMBER);
            p.y += 16.0 * lines as f32 + 2.0;
        }
    }
    if !off.is_empty() {
        let text = said("running.off", &[&off.join(", ")]);
        let lines = if text.chars().count() as f32 * 6.6 > inner { 2 } else { 1 };
        p.s.paragraph(PAD, p.y + 10.0, inner, 16.0, lines, text, SMALL, theme::DIM);
        p.y += 16.0 * lines as f32 + 4.0;
    }
    p.y += 4.0;
}

/// Four figures side by side, each under its label.
fn cells(p: &mut Pen, cells: [Cell; 4]) {
    let cell = p.inner() / 4.0;
    for (i, (label, value, colour)) in cells.into_iter().enumerate() {
        let x = PAD + cell * i as f32;
        p.s.text_max(x, p.y + 15.0, label, SMALL, Weight::Regular, theme::DIM, cell - 6.0);
        p.s.text(x, p.y + 35.0, value, 18.0, Weight::Semibold, colour, Align::Left);
    }
    p.y += 50.0;
}

/// The tops the graph goes by, in milliseconds: a few fixed ones, so that it
/// does not breathe with every frame.
const TOPS: [f32; 5] = [40.0, 66.7, 100.0, 200.0, 400.0];

/// The last frames' times as a thin line, with the times of 60 and 30 FPS; a
/// stutter has its point, the longest its figure.
fn graph(p: &mut Pen, times: &[f32]) {
    const HIGH: f32 = 74.0;
    let (inner, right) = (p.inner(), p.right());
    let longest = times.iter().copied().fold(0.0f32, f32::max);
    let top = TOPS.into_iter().find(|&t| longest <= t).unwrap_or(longest);
    let base = p.y + 8.0 + HIGH;
    let height = |ms: f32| base - (ms / top).min(1.0) * HIGH;
    // The figures of the two lines in a margin of their own, off the curve.
    let plot = inner - 34.0;
    for (ms, label) in [(BUDGET_60_MS, "16.7"), (1000.0 / 30.0, "33.3")] {
        let y = height(ms);
        p.s.rect(area(right - plot, y, plot, 1.0), 0.0, theme::LINE);
        p.s.text(PAD, y, label, 11.0, Weight::Regular, theme::DIM, Align::Left);
    }
    let step = plot / (GRAPH - 1) as f32;
    let x = |i: usize| right - step * (times.len() - 1 - i) as f32;
    if times.len() > 1 {
        p.s.line(times.iter().enumerate().map(|(i, &ms)| [x(i), height(ms)]).collect(), 1.5, theme::GREEN);
    }
    let mut sorted = times.to_vec();
    sorted.sort_unstable_by(f32::total_cmp);
    let usual = sorted.get(sorted.len() / 2).copied().unwrap_or(0.0);
    for (i, &ms) in times.iter().enumerate().filter(|&(_, &ms)| is_stutter(ms, usual)) {
        p.s.rect(area(x(i) - 2.5, height(ms) - 2.5, 5.0, 5.0), 2.5, theme::AMBER);
    }
    if longest > 0.0 {
        let text = format!("{} {longest:.1} ms", tr("perf.longest", "Longest"));
        p.s.text(right, p.y + 6.0, text, 12.0, Weight::Semibold, theme::TEXT, Align::Right);
    }
    p.y = base + 9.0;
}

fn load(p: &mut Pen, r: &Readout) {
    if r.show & (SHOW_GPU | SHOW_CPU) == 0 {
        return;
    }
    p.rule();
    p.y += 6.0;
    if r.show & SHOW_GPU != 0 {
        gpu(p, r);
    }
    if r.show & SHOW_CPU != 0 {
        match r.cpu {
            Some((own, pc, busiest)) => {
                p.meter("CPU", said("perf.cpu_detail", &[&format_args!("{own:.0}"), &format_args!("{pc:.0}")]), pc / 100.0, warn_from(pc, 90.0));
                match busiest {
                    Some(b) => p.meter(tr("perf.busiest", "Busiest thread"), format!("{b:.0} %"), b / 100.0, warn_from(b, 90.0)),
                    None => p.row(tr("perf.busiest", "Busiest thread"), no_data(), theme::DIM),
                }
            }
            None => p.row("CPU", no_data(), theme::DIM),
        }
    }
    if let Some((limit, sure)) = r.limit {
        let what = match limit {
            Limit::Card => tr("perf.limit.card", "the graphics card"),
            Limit::Thread => tr("perf.limit.thread", "one processor thread"),
            Limit::Capped => tr("perf.limit.capped", "the frame rate limit"),
            Limit::Unclear => tr("perf.limit.unclear", "not clear"),
        };
        let text = match (limit, sure) {
            (Limit::Unclear, _) => what.to_owned(),
            (_, true) => said("perf.limit.probably", &[&what]),
            (_, false) => said("perf.limit.maybe", &[&what]),
        };
        p.row(tr("perf.limit", "Held back by (estimate)"), text, theme::TEXT);
    }
    p.y += 4.0;
}

/// The card. With the driver's own times of the last second's frames
/// (Reflex's reports): how much of the time it was really rendering, a
/// frame's render time (middle and 95th percentile), and under them the
/// title's simulation, the submission and the present where the reports have
/// them. Without: the share of the second it had work of ours queued (by the
/// fences, an estimate), and a dash with why there are no driver times.
fn gpu(p: &mut Pen, r: &Readout) {
    let ms = |v: f64| format!("{v:.1} ms");
    let why = match r.driver {
        Driver::Times(t) => {
            let load = t.card_load as f32;
            let value = format!("{:.0} %    {}   p95 {:.1}", load * 100.0, ms(t.card.p50_ms()), t.card.p95_ms());
            p.meter(tr("perf.gpu_driver", "GPU (driver)"), value, load, theme::GREEN);
            // One flow, so that the stages never run into one another at a
            // small scale.
            let stages = [
                (tr("perf.simulation", "Simulation"), t.simulation),
                (tr("perf.submit", "Submit"), t.submit),
                (tr("perf.present", "Present"), t.present),
            ];
            let mut parts = Vec::new();
            for (i, (name, spread)) in stages.into_iter().enumerate() {
                let (value, colour) = spread.map_or_else(|| ("\u{2014}".to_owned(), theme::DIM), |s| (ms(s.p50_ms()), theme::TEXT));
                if i > 0 {
                    parts.push(Part::Gap(8.0));
                }
                // The names in the regular weight: the line holds at 720p.
                let name = Part::Text { text: name.to_owned(), size: SMALL, weight: Weight::Regular, colour: theme::DIM, spacing: 0.0 };
                parts.extend([name, unit(value, SMALL, colour)]);
            }
            p.s.flow(PAD, p.y + 1.0, Align::Left, 4.0, parts);
            p.y += 19.0;
            return;
        }
        Driver::Missing(key) => Some(bogdy_core::i18n::lookup(key).unwrap_or(key)),
        // Not read (the compact view, a test) or gone stale between the two
        // reads: nothing to say this once.
        Driver::Unasked => None,
    };
    match r.second {
        Some(s) => p.meter("GPU", format!("{:.0} %    {}", s.busy_pct, ms(s.card_ms())), s.busy_pct as f32 / 100.0, theme::GREEN),
        None => p.row("GPU", no_data(), theme::DIM),
    }
    let Some(why) = why else { return };
    let text = format!("{} \u{2014}  {why}", tr("perf.driver_times", "Driver times:"));
    let inner = p.inner();
    let lines = if text.chars().count() as f32 * 6.4 > inner { 2 } else { 1 };
    p.s.paragraph(PAD, p.y + 1.0, inner, 16.0, lines, text, SMALL, theme::DIM);
    p.y += 16.0 * lines as f32 + 3.0;
}

fn memory(p: &mut Pen, r: &Readout) {
    p.rule();
    p.y += 6.0;
    let inner = p.inner();
    match r.vram {
        Some((used, budget)) => {
            let share = used as f32 / budget.max(1) as f32;
            p.left(10.0, "VRAM", BODY, Weight::Semibold, theme::WHITE);
            let text = said("perf.vram_detail", &[&format_args!("{:.1}", gb(used)), &format_args!("{:.1}", gb(budget)), &format_args!("{:.0}", share * 100.0)]);
            let colour = if share >= 0.85 { budget_colour(share) } else { theme::WHITE };
            p.at_right(10.0, text, BODY, Weight::Semibold, colour);
            p.y += 22.0;
            let bar = area(PAD, p.y, inner, 10.0);
            p.s.rect(bar, 0.0, theme::TRACK);
            match r.inside.as_ref().filter(|i| !i.pools.is_empty()) {
                Some(inside) => pools_bar(p, inside, used, budget),
                None => p.s.rect(area(PAD, p.y, inner * share.min(1.0), 10.0), 0.0, budget_colour(share)),
            }
            p.y += 18.0;
            history(p, &r.history);
        }
        None => p.row("VRAM", no_data(), theme::DIM),
    }
    if let Some(inside) = &r.inside {
        legend(p, inside);
    }
    match r.ram {
        0 => p.row("RAM", no_data(), theme::DIM),
        ram => p.row("RAM", format!("{:.1} GB", gb(ram)), theme::WHITE),
    }
    p.y += 4.0;
}

/// The bar by pools: a pixel apart, so that neighbours never run together.
fn pools_bar(p: &mut Pen, inside: &Inside, used: u64, budget: u64) {
    let inner = p.inner();
    let scale = budget.max(used).max(1) as f32;
    let mut x = PAD;
    for &(_, bytes, c) in &inside.pools {
        let w = (bytes as f32 / scale * inner).min(PAD + inner - x);
        if w >= 2.0 {
            p.s.rect(area(x, p.y, w - 1.0, 10.0), 0.0, c);
            x += w;
        }
    }
    let mark = PAD + (budget as f32 / scale).min(1.0) * inner - 2.0;
    p.s.rect(area(mark, p.y - 2.0, 2.0, 14.0), 0.0, theme::WHITE);
}

fn legend(p: &mut Pen, inside: &Inside) {
    let half = p.inner() / 2.0;
    for (i, &(name, bytes, c)) in inside.pools.iter().enumerate() {
        let x = PAD + (i % 2) as f32 * (half + 6.0);
        let row = p.y + 10.0 + 20.0 * (i / 2) as f32;
        p.s.rect(area(x, row - 3.0, 8.0, 8.0), 0.0, c);
        p.s.text_max(x + 14.0, row, name, SMALL, Weight::Regular, theme::TEXT, half - 86.0);
        p.s.text(x + half - 6.0, row, size(bytes), SMALL, Weight::Semibold, theme::TEXT, Align::Right);
    }
    p.y += 20.0 * inside.pools.len().div_ceil(2) as f32 + 4.0;
}

/// The memory of the last two minutes, 50 to 100% of the budget; a second
/// with no figure is a gap.
fn history(p: &mut Pen, shares: &[Option<f32>]) {
    const HIGH: f32 = 26.0;
    let (inner, right) = (p.inner(), p.right());
    let base = p.y + HIGH;
    let height = |share: f32| base - ((share - 0.5) / 0.5).clamp(0.0, 1.0) * HIGH;
    p.s.rect(area(PAD, height(0.9), inner, 1.0), 0.0, theme::LINE);
    p.s.text(PAD, base + 9.0, tr("perf.history", "2 min, line at 90%"), 11.0, Weight::Regular, theme::DIM, Align::Left);
    let step = inner / (HISTORY - 1) as f32;
    let mut piece: Vec<[f32; 2]> = Vec::new();
    for (i, share) in shares.iter().enumerate() {
        match share {
            Some(v) => piece.push([right - step * (shares.len() - 1 - i) as f32, height(*v)]),
            None => {
                if piece.len() > 1 {
                    p.s.line(std::mem::take(&mut piece), 1.5, theme::BRIGHT);
                }
                piece.clear();
            }
        }
    }
    if piece.len() > 1 {
        p.s.line(piece, 1.5, theme::BRIGHT);
    }
    p.y = base + 20.0;
}

/// The card's own sensors: only what its driver gives.
fn sensors(p: &mut Pen, r: &Readout) {
    p.rule();
    p.y += 5.0;
    let label = tr("perf.sensors", "Card");
    let Some(s) = r.sensors else {
        p.row(label, no_data(), theme::DIM);
        p.y += 4.0;
        return;
    };
    let mut said_of = Vec::new();
    if let Some(c) = s.temperature_c {
        said_of.push(format!("{c} \u{00B0}C"));
    }
    match (s.power_w, s.power_limit_w) {
        (Some(w), Some(most)) => said_of.push(format!("{w:.0} / {most:.0} W")),
        (Some(w), None) => said_of.push(format!("{w:.0} W")),
        _ => {}
    }
    if let Some(mhz) = s.core_mhz {
        said_of.push(format!("{mhz} MHz"));
    }
    if said_of.is_empty() {
        p.row(label, no_data(), theme::DIM);
    } else {
        p.row(label, said_of.join("   "), if s.held.heat { theme::AMBER } else { theme::WHITE });
    }
    if s.held.heat || s.held.power {
        let why = if s.held.heat { tr("perf.held.heat", "its temperature") } else { tr("perf.held.power", "its power limit") };
        p.row(tr("perf.held", "Clocks held back by"), why, if s.held.heat { theme::AMBER } else { theme::TEXT });
    }
    p.y += 4.0;
}

/// What the layer does inside.
fn developer(p: &mut Pen, r: &Readout, i: &Inside) {
    p.rule();
    p.y += 5.0;
    if let Some(s) = r.second {
        p.row(tr("perf.prepare", "Preparing a frame, waiting for the card"), format!("{:.1} / {:.1} ms", s.prepare_ms, s.wait_ms), theme::WHITE);
        p.row(tr("perf.copied", "Copied, draws a frame"), format!("{:.1} MB / {:.0}", s.copied_mb, s.draws), theme::WHITE);
    }
    if let Some(target) = i.target {
        p.row(tr("perf.target", "The layer's VRAM target"), size(target), theme::WHITE);
    }
    let zone = if i.zone.1 { i.zone.0.to_owned() } else { said("perf.zone_told", &[&i.zone.0]) };
    p.row(tr("perf.zone", "Memory zone"), zone, theme::WHITE);
    if let Some((used, budget)) = i.streaming {
        p.row(tr("perf.streaming", "Texture streaming"), format!("{} / {}", size(used), size(budget)), theme::WHITE);
    }
    p.row(
        tr("perf.thinned", "Far textures thinned"),
        if i.thinned == 0 { tr("perf.thinned_no", "no").to_owned() } else { said("perf.thinned_level", &[&i.thinned]) },
        if i.thinned == 0 { theme::WHITE } else { theme::AMBER },
    );
    if let Some((used, budget)) = r.shared {
        let colour = if used > budget { theme::RED } else { theme::WHITE };
        p.row(tr("perf.shared", "PC memory lent to the card"), format!("{} / {}", size(used), size(budget)), colour);
    }
    let [ready, making, queued] = i.pipelines;
    p.row(tr("perf.pipelines", "Pipelines ready"), ready.to_string(), theme::WHITE);
    p.row(
        tr("perf.compiling", "Compiling now, queued"),
        format!("{making} / {queued}"),
        if making + queued > 0 { theme::AMBER } else { theme::WHITE },
    );
    if let Some((all, waited)) = i.in_play {
        p.row(tr("perf.in_play", "Made in play, waited for"), format!("{all} / {waited}"), if waited > 0 { theme::AMBER } else { theme::WHITE });
    }
    for (label, value, colour) in &i.warp {
        p.row(label, value.as_str(), *colour);
    }
    p.y += 4.0;
}

#[cfg(test)]
mod tests {
    use super::super::super::scene::Area;
    use super::super::SHOW_ALL;
    use super::super::readout::tests::simulated;
    use super::*;

    const MODES: [Mode; 3] = [Mode::Compact, Mode::Advanced, Mode::Developer];

    fn written(name: &str, scene: &Scene, scale: f32) {
        if let Ok(dir) = std::env::var("SUSPECT_UI_SNAPSHOT") {
            let path = std::path::Path::new(&dir).join(format!("f9-{name}-{}.png", bogdy_core::i18n::language()));
            std::fs::write(path, super::super::super::scene::snapshot(scene, scale)).unwrap();
        }
    }

    /// `item` moved `dx`, `dy` logical units.
    fn moved(item: &Item, dx: f32, dy: f32) -> Item {
        let shift = |a: Area| area(a.x + dx, a.y + dy, a.w, a.h);
        let mut item = item.clone();
        match &mut item {
            Item::Rect { area, .. } | Item::Border { area, .. } | Item::Logo { area } => *area = shift(*area),
            Item::Text { x, y, .. } | Item::Paragraph { x, y, .. } | Item::Flow { x, y, .. } => (*x, *y) = (*x + dx, *y + dy),
            Item::Line { points, .. } => points.iter_mut().for_each(|p| (p[0], p[1]) = (p[0] + dx, p[1] + dy)),
        }
        item
    }

    /// The whole output of `width` x `height` pixels with `panel` in its
    /// corner, at the scale the engine draws it at there (96 DPI, F9 at
    /// 100 %, shrunk where it would not fit), over a plain ground for the
    /// game; `None` where it fits at no scale.
    fn on_screen(panel: &Scene, width: u32, height: u32) -> Option<(Scene, f32)> {
        let (s, inset) = crate::overlay::copy::corner_scale_at(panel, width, height, 100)?;
        let mut out = Scene::new(width as f32 / s, height as f32 / s);
        out.rect(area(0.0, 0.0, out.width, out.height), 0.0, [58, 66, 74]);
        out.items.extend(panel.items.iter().map(|item| moved(item, inset, inset)));
        Some((out, s))
    }

    /// The panels with made-up figures; with `SUSPECT_UI_SNAPSHOT` (a folder)
    /// also written there, alone and on a whole 720p and 1080p output. They
    /// fit a 1080p screen at the usual size.
    #[test]
    fn snapshots_of_the_monitor_fit_the_screen() {
        // The language is the whole process's: only for a run of this test alone.
        if let Ok(language) = std::env::var("SUSPECT_UI_SNAPSHOT_LANGUAGE") {
            bogdy_core::i18n::set_language(Some(&language));
        }
        let outputs = |name: &str, scene: &Scene| {
            written(name, scene, 1.0);
            for (width, height, label) in [(1280, 720, "720p"), (1920, 1080, "1080p")] {
                let (whole, s) = on_screen(scene, width, height).unwrap_or_else(|| panic!("{name}: no room at {label}"));
                written(&format!("{name}-{label}"), &whole, s);
            }
        };
        for mode in MODES {
            let scene = draw(&simulated(mode));
            assert!(scene.height * 0.75 + 24.0 <= 1080.0, "{mode:?}: {}", scene.height);
            outputs(&format!("{mode:?}").to_lowercase(), &scene);
        }
        let mut plain = simulated(Mode::Compact);
        (plain.presented, plain.generator, plain.alerts) = (Presented::Off, None, Vec::new());
        outputs("compact-no-generation", &draw(&plain));
        // The widest the first two lines get: every frame a hitch of 50 ms
        // (1200 a minute) with freezes among them; every frame of 100 ms or
        // more with more freezes; every frame a freeze, and the slowest P99.
        let mut slow = plain.clone();
        let stats_of = |parts: &[(f32, usize)]| {
            let times: Vec<f32> = parts.iter().flat_map(|&(ms, n)| std::iter::repeat_n(ms, n)).collect();
            crate::metrics::Stats::of(&times)
        };
        for (name, parts) in [
            ("compact-hitches-widest", &[(50.0, 1100), (600.0, 9)][..]),
            ("compact-hitches-all-100", &[(100.0, 560), (600.0, 10)][..]),
            ("compact-freezes-widest", &[(510.0, 118), (499.9, 2)][..]),
        ] {
            slow.stats = stats_of(parts);
            outputs(name, &draw(&slow));
        }
        let empty = Readout { mode: Mode::Advanced, show: SHOW_ALL, ..Readout::default() };
        written("no-data", &draw(&empty), 1.0);
        let mut no_times = simulated(Mode::Advanced);
        no_times.driver = Driver::Missing("monitor.driver_times_need_reflex");
        outputs("advanced-no-driver-times", &draw(&no_times));
        // The player chose DLSS and its files are not there.
        let mut missing = simulated(Mode::Advanced);
        missing.sizes = None;
        let words = |key| bogdy_core::i18n::text(key).replace("{0}", "DLSS");
        missing.techs[0].1 = crate::running::State::Held(words("perf.mode_missing"));
        missing.alerts = vec![Kind::NoUpscaler("DLSS")];
        written("no-upscaler", &draw(&missing), 1.0);
    }

    #[test]
    fn compact_is_three_lines_and_four_with_generated_frames() {
        let mut r = simulated(Mode::Compact);
        r.alerts.clear();
        let four = draw(&r).height;
        r.presented = Presented::Off;
        let three = draw(&r).height;
        assert!(three < 104.0 && four > three && four < 128.0, "{three} {four}");
    }

    /// The compact view says how smooth the minute of play was, and names
    /// the generator beside the title's frames and those on the screen.
    #[test]
    fn compact_names_the_generator_and_gives_p99_and_hitches() {
        let r = simulated(Mode::Compact);
        let stats = r.stats.clone().unwrap();
        let text = draw(&r).texts();
        let p99 = format!("{:.1} ms", stats.p99_ms);
        let h50 = per_minute(stats.per_minute(stats.hitches_50).unwrap());
        let words = ["DLSS-G 2x", "Real", "41", "On screen", "81", "\u{00D7}2.0", "P99", p99.as_str(), "Hitches/min", "\u{2265}50", h50.as_str()];
        for w in words {
            assert!(text.contains(w), "{w}: {text}");
        }
        // The freeze of the simulated minute, in amber.
        assert_eq!(stats.freezes, 1);
        assert!(text.contains("Freezes \u{2265}500 ms\n1"), "{text}");
        assert_eq!(freezes(&r), ("1".to_owned(), theme::AMBER));
        // With too few seconds to say, a dash: never a guess. A count of
        // freezes needs no minute: none is none.
        let mut short = simulated(Mode::Compact);
        short.stats = crate::metrics::Stats::of(&[16.0; 300]);
        let text = draw(&short).texts();
        assert!(text.contains("\u{2265}50\n-\n\u{2265}100\n-") && text.contains("P99"), "{text}");
        assert_eq!(freezes(&short), ("0".to_owned(), theme::WHITE));
        short.stats = None;
        assert_eq!(freezes(&short), ("-".to_owned(), theme::DIM));
    }

    /// A catalog's text, read from its file (the process's language is one
    /// for every test).
    fn catalog_text(language: &str, key: &str) -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../locales/{language}.json"));
        let all = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let start = format!("\n    \"{key}\": \"");
        let from = all.find(&start).unwrap_or_else(|| panic!("{key} is not in {language}.json"));
        let rest = &all[from + start.len()..];
        rest[..rest.find('"').unwrap()].to_owned()
    }

    /// The freezes and the hitches are said in both languages.
    #[test]
    fn freezes_and_hitches_have_their_words_in_english_and_spanish() {
        let cases = [
            ("perf.freezes", "Freezes \u{2265}500 ms", "Congelones \u{2265}500 ms"),
            ("perf.hitches_per_minute", "Hitches/min", "Parones/min"),
            ("perf.hitches_50", "Hitches \u{2265}50 ms", "Parones \u{2265}50 ms"),
            ("perf.hitches_100", "Hitches \u{2265}100 ms", "Parones \u{2265}100 ms"),
        ];
        for (key, english, spanish) in cases {
            assert_eq!((catalog_text("en", key), catalog_text("es", key)), (english.to_owned(), spanish.to_owned()), "{key}");
        }
        for language in ["en", "es"] {
            let rule = catalog_text(language, "perf.play_rule");
            assert!(rule.contains("500 ms") && rule.contains("20 draws") && rule.contains("2 s"), "{language}: {rule}");
        }
    }

    #[test]
    fn should_count_a_minute_shortly() {
        assert_eq!([0.0, 0.4, 1.33, 9.96, 12.4, 999.4, 1200.0].map(per_minute), ["0", "0.4", "1.3", "10", "12", "999", "999+"]);
    }

    /// The driver's times where there are, and a dash with why where not
    /// (with the fences' estimate of the card's load in their place).
    #[test]
    fn should_give_the_drivers_times_or_say_why_not() {
        let text = draw(&simulated(Mode::Advanced)).texts();
        for w in ["GPU (driver)", "93 %    21.8 ms   p95 24.9", "Simulation", "6.2 ms", "Submit", "9.4 ms", "Present", "0.4 ms"] {
            assert!(text.contains(w), "{w}: {text}");
        }
        assert!(!draw(&simulated(Mode::Compact)).texts().contains("driver"), "not in the compact view");
        for key in ["monitor.driver_times_off", "monitor.driver_times_refused", "monitor.driver_times_need_reflex", "monitor.driver_times_waiting"] {
            let mut r = simulated(Mode::Advanced);
            r.driver = Driver::Missing(key);
            let text = draw(&r).texts();
            let why = bogdy_core::i18n::lookup(key).unwrap_or_else(|| panic!("{key} is not in the catalog"));
            assert!(text.contains(&format!("Driver times: \u{2014}  {why}")), "{key}: {text}");
            assert!(text.contains("93 %    22.5 ms") && !text.contains("Simulation"), "the estimate stands in: {text}");
        }
        let mut r = simulated(Mode::Advanced);
        r.driver = Driver::Times(crate::drivertimes::DriverTimes { simulation: None, ..Default::default() });
        let text = draw(&r).texts();
        assert!(text.contains("Simulation\n\u{2014}"), "a stage the reports lack is a dash: {text}");
    }

    /// The statistics say they are of play, and what they leave out.
    #[test]
    fn should_say_what_the_statistics_leave_out() {
        let text = draw(&simulated(Mode::Advanced)).texts();
        let words = ["P99", "Hitches \u{2265}50 ms", "Hitches \u{2265}100 ms", "/min", "frames  \u{00B7}  6 s left out", "Freezes \u{2265}500 ms\n1"];
        for w in words.into_iter().chain(["500 ms", "20 draws", "2 s after"]) {
            assert!(text.contains(w), "{w}: {text}");
        }
        let mut r = simulated(Mode::Advanced);
        (r.stats, r.left_out_s) = (None, r.minute_s);
        assert!(draw(&r).texts().contains("loading or in a menu"));
    }

    /// A figure's length moves nothing: every text but the changed ones stays.
    #[test]
    fn should_not_move_as_the_figures_change() {
        use super::super::super::scene::Item;
        let places = |r: &Readout| -> Vec<(i32, i32)> {
            let mut all: Vec<_> = draw(r)
                .items
                .iter()
                .filter_map(|i| match i {
                    Item::Text { x, y, .. } | Item::Flow { x, y, .. } => Some((x.round() as i32, y.round() as i32)),
                    _ => None,
                })
                .collect();
            all.sort_unstable();
            all
        };
        for mode in MODES {
            let a = simulated(mode);
            let mut b = a.clone();
            b.rate = Some((240.0, 4.2));
            b.cpu = Some((100.0, 100.0, Some(100.0)));
            b.vram = Some((1 << 30, 12 << 30));
            assert_eq!(places(&a), places(&b), "{mode:?}");
        }
    }

    #[test]
    fn should_say_no_data_and_never_zero() {
        for mode in MODES {
            let text = draw(&Readout { mode, show: SHOW_ALL, ..Readout::default() }).texts();
            assert!(text.contains("no data"), "{text}");
            assert!(!text.contains("0 FPS") && !text.contains("0 \u{00B0}C") && !text.contains("0 %"), "{text}");
        }
    }

    /// The title's frames and the generated ones apart, with what they make
    /// together, counted over one second; a dash, never a guess, where the
    /// generator does not say how many it shows.
    #[test]
    fn should_part_the_real_frames_from_the_generated() {
        for mode in [Mode::Advanced, Mode::Developer] {
            let text = draw(&simulated(mode)).texts();
            assert!(["Real", "41", "Generated", "40", "On screen", "81", "\u{00D7}2.0"].iter().all(|w| text.contains(w)), "{mode:?}: {text}");
        }
        // The compact view: the title's and those on the screen (the generated
        // are the difference).
        let text = draw(&simulated(Mode::Compact)).texts();
        assert!(["Real", "41", "On screen", "81", "\u{00D7}2.0"].iter().all(|w| text.contains(w)), "{text}");
        let mut r = simulated(Mode::Advanced);
        r.presented = Presented::On(crate::metrics::Generation {
            seconds: 1.0,
            real_fps: 60.0,
            shown_fps: None,
            generated_fps: None,
            multiplier: None,
        });
        let text = draw(&r).texts();
        assert!(text.contains("60") && text.matches('\u{2014}').count() == 3 && !text.contains('\u{00D7}'), "{text}");
        assert!(generation(Presented::Waiting).iter().all(|cell| cell.1 == "-"), "nothing counted yet is no zero");
    }

    /// What runs is said apart from what was asked for and does not run (with
    /// why), and what nobody asked for goes in one line.
    #[test]
    fn should_say_what_runs_and_why_the_rest_does_not() {
        let text = draw(&simulated(Mode::Advanced)).texts();
        for w in ["DLSS Balanced  \u{00B7}  preset K", "Not running", "Waiting for the scene", "Off: Reflex 2 Frame Warp, Neural Rendering (DLSS 5), HDR10"] {
            assert!(text.contains(w), "{w}: {text}");
        }
        let text = draw(&simulated(Mode::Compact)).texts();
        assert!(!text.contains("preset K"), "the compact view has no room for them");
    }

    #[test]
    fn should_leave_out_the_groups_the_player_turned_off() {
        let mut r = simulated(Mode::Advanced);
        assert!(["GPU", "CPU", "VRAM", "Card", "DLSS Balanced", "16.7"].iter().all(|w| draw(&r).texts().contains(w)));
        r.show = 0;
        r.alerts.clear();
        let text = draw(&r).texts();
        assert!(["GPU", "CPU", "VRAM", "Card", "DLSS Balanced", "16.7"].iter().all(|w| !text.contains(w)), "{text}");
        assert!(text.contains("FPS"), "the rate always stays");
    }
}
