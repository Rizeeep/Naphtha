//! How the F10 menu looks: the layouts (in the scene's logical units, the
//! ones the mouse is tested against too) and their drawing. Three zones, the
//! categories, the rows and what the selected row does; on a narrow picture
//! the last goes under the rows.

use bogdy_gpu::branding::{EDITION, LABEL, PRODUCT_NAME};
use bogdy_gpu::overlay::scene::{Align, Area, Item, Part, Rgb, Scene, Weight, area};
use bogdy_gpu::overlay::theme;

/// Where everything is. The heights are the same in both.
pub(super) struct Layout {
    pub width: f32,
    /// Where the side bar ends.
    side: f32,
    /// The rows' text, control and tag.
    left: f32,
    arrow_left: f32,
    arrow_right: f32,
    tag: f32,
    /// Where the rows end.
    right: f32,
    /// Rows shown at once; the list scrolls past them.
    pub visible: usize,
    /// A slider's track and its reset button.
    pub track: [f32; 2],
    pub reset: [f32; 2],
    /// What the selected row does: beside the rows, or under them.
    help: Area,
    beside: bool,
}

pub(super) const WIDE: Layout = Layout {
    width: 1320.0,
    side: 226.0,
    left: 250.0,
    arrow_left: 490.0,
    arrow_right: 770.0,
    tag: 812.0,
    right: 916.0,
    visible: 12,
    track: [604.0, 724.0],
    reset: [738.0, 800.0],
    help: area(916.0, HEADER, 404.0, BAR - HEADER),
    beside: true,
};

pub(super) const NARROW: Layout = Layout {
    width: 980.0,
    side: 218.0,
    left: 238.0,
    arrow_left: 500.0,
    arrow_right: 800.0,
    tag: 850.0,
    right: 980.0,
    visible: 8,
    track: [620.0, 760.0],
    reset: [774.0, 836.0],
    help: area(219.0, 524.0, 761.0, BAR - 524.0),
    beside: false,
};

/// The layout for a picture of this size: the narrow one under 3:2.
pub(super) fn layout((width, height): (u32, u32)) -> &'static Layout {
    if width > 0 && width * 2 < height * 3 { &NARROW } else { &WIDE }
}

pub(super) const HEIGHT: f32 = 800.0;
const HEADER: f32 = 84.0;
const CATEGORY_AT: f32 = 94.0;
const CATEGORY_PITCH: f32 = 46.0;
const ROW_AT: f32 = 164.0;
const ROW_PITCH: f32 = 44.0;
const ARROW_W: f32 = 34.0;
/// The actions, and under them the keys.
const BAR: f32 = 696.0;
const FOOTER: f32 = 752.0;
/// Where the wordmark starts: right of the logo in the header.
const WORDMARK_X: f32 = 86.0;

/// A tag's words and its mark's colour: only for what stands out of the usual.
pub(super) type Tag = (&'static str, Rgb);

/// How a row's value is drawn beside its words.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(super) enum Control {
    #[default]
    Words,
    /// A switch.
    Switch(bool),
    /// Where the value is among its choices, 0 to 1 (a level under the words).
    Level(f32),
    /// The slider the mouse drags.
    Slider(f32),
    /// Something to press.
    Button,
}

#[derive(Default)]
pub(super) struct RowView {
    pub label: String,
    /// The group that starts at this row.
    pub group: Option<&'static str>,
    pub value: String,
    pub control: Control,
    pub tag: Option<Tag>,
    /// The value can be stepped with the arrows.
    pub arrows: bool,
    /// The value is being chosen.
    pub editing: bool,
    /// Chosen but not applied.
    pub staged: bool,
    /// The value is fixed, not used now, or nobody chose it.
    pub quiet: bool,
}

/// A line of the help's table: a name, its value and the value's colour.
pub(super) type Fact = (String, String, Rgb);

/// A line of a comparison: name, the two values, the change and its colour.
pub(super) type Pair = (String, String, String, String, Rgb);

/// What the right panel says of the selected row.
#[derive(Default)]
pub(super) struct Help {
    pub name: String,
    pub about: String,
    pub facts: Vec<Fact>,
    pub pairs: Vec<Pair>,
    /// When a change applies; what it needs or why it is fixed.
    pub effect: Option<(String, Rgb)>,
    pub status: Option<(String, Rgb)>,
    /// Why the row does nothing as it stands, or cannot on this PC.
    pub reason: Option<(String, Rgb)>,
}

pub(super) struct Action {
    pub text: &'static str,
    pub usable: bool,
    pub main: bool,
}

/// A question over the menu.
pub(super) struct DialogView {
    pub title: String,
    pub about: String,
    pub buttons: Vec<&'static str>,
    pub at: usize,
}

#[derive(Default)]
pub(super) struct View {
    /// The last second as measured: what it is, its value, its colour.
    pub live: Vec<(&'static str, String, Rgb)>,
    /// The frame's way this run: render size, upscaler, output size.
    pub chain: Vec<(String, Rgb)>,
    /// "Restart needed", while a saved choice waits for one.
    pub pending: Option<String>,
    /// The categories: glyph, name, and whether it is the shown one.
    pub categories: Vec<(char, &'static str, bool)>,
    pub title: &'static str,
    pub about_title: &'static str,
    pub rows: Vec<RowView>,
    /// The first row shown, the selected one (`None`: an action is) and how
    /// many there are.
    pub first: usize,
    pub selected: Option<usize>,
    pub total: usize,
    pub help: Help,
    pub actions: Vec<Action>,
    pub action: Option<usize>,
    /// What just happened, beside the actions.
    pub note: Option<String>,
    /// Key or button, and what it does.
    pub hints: Vec<(&'static str, &'static str)>,
    pub dialog: Option<DialogView>,
}

/// What of a row was clicked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Spot {
    Previous,
    Next,
    Body,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Hit {
    Close,
    /// The nth category shown.
    Category(usize),
    /// The nth row shown.
    Row(usize, Spot),
    /// The nth action under the rows.
    Action(usize),
    /// The nth button of the question.
    Button(usize),
}

/// How many of each the panel shows (the mouse's targets).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Shown {
    pub categories: usize,
    pub rows: usize,
    pub actions: usize,
    /// The question's buttons; with any, nothing else is there to click.
    pub buttons: usize,
}

fn inside(a: Area, [x, y]: [f32; 2]) -> bool {
    x >= a.x && x < a.x + a.w && y >= a.y && y < a.y + a.h
}

impl Layout {
    fn close(&self) -> Area {
        area(self.width - 54.0, 25.0, 34.0, 34.0)
    }

    fn category(&self, i: usize) -> Area {
        area(0.0, CATEGORY_AT + CATEGORY_PITCH * i as f32, self.side, CATEGORY_PITCH)
    }

    fn row(&self, slot: usize) -> Area {
        area(self.side + 1.0, ROW_AT + ROW_PITCH * slot as f32, self.right - self.side - 1.0, ROW_PITCH)
    }

    /// The middle of the value's control, across.
    fn value(&self) -> f32 {
        (self.arrow_left + self.arrow_right + ARROW_W) / 2.0
    }

    fn action(&self, i: usize) -> Area {
        const W: f32 = 150.0;
        area(self.side + 16.0 + (W + 8.0) * i as f32, BAR + 11.0, W, 34.0)
    }

    fn dialog(&self) -> Area {
        area((self.width - 660.0) / 2.0, 250.0, 660.0, 270.0)
    }

    fn button(&self, i: usize, of: usize) -> Area {
        let d = self.dialog();
        let w = (d.w - 48.0 - 10.0 * (of.max(1) - 1) as f32) / of.max(1) as f32;
        area(d.x + 24.0 + (w + 10.0) * i as f32, d.y + d.h - 62.0, w, 40.0)
    }

    /// The middle of row `slot`, down.
    pub(super) fn row_middle(&self, slot: usize) -> f32 {
        self.row(slot).y + ROW_PITCH / 2.0
    }

    /// A point on the "next" arrow of row `slot`.
    #[cfg(test)]
    pub(super) fn next_arrow(&self, slot: usize) -> [f32; 2] {
        [self.arrow_right + ARROW_W / 2.0, self.row_middle(slot)]
    }

    /// A point on action `i`.
    #[cfg(test)]
    pub(super) fn action_middle(&self, i: usize) -> [f32; 2] {
        let a = self.action(i);
        [a.x + a.w / 2.0, a.y + a.h / 2.0]
    }

    pub(super) fn hit(&self, point: [f32; 2], shown: Shown) -> Option<Hit> {
        if shown.buttons > 0 {
            return (0..shown.buttons).find(|&i| inside(self.button(i, shown.buttons), point)).map(Hit::Button);
        }
        if inside(self.close(), point) {
            return Some(Hit::Close);
        }
        if let Some(i) = (0..shown.categories).find(|&i| inside(self.category(i), point)) {
            return Some(Hit::Category(i));
        }
        if let Some(i) = (0..shown.actions).find(|&i| inside(self.action(i), point)) {
            return Some(Hit::Action(i));
        }
        let slot = (0..shown.rows).find(|&i| inside(self.row(i), point))?;
        let x = point[0];
        let on = |at: f32| (at..at + ARROW_W).contains(&x);
        let spot = if on(self.arrow_left) {
            Spot::Previous
        } else if on(self.arrow_right) {
            Spot::Next
        } else {
            Spot::Body
        };
        Some(Hit::Row(slot, spot))
    }
}

fn wordmark(s: &mut Scene) {
    s.logo(area(20.0, 16.0, 52.0, 52.0));
    s.flow(WORDMARK_X, 33.0, Align::Left, 0.0, vec![Part::Text {
        text: PRODUCT_NAME.into(),
        size: 25.0,
        weight: Weight::Display,
        colour: theme::WHITE,
        spacing: 1.0,
    }]);
    s.text(WORDMARK_X, 58.0, format!("{EDITION} {LABEL}"), 14.0, Weight::Semibold, theme::GREEN, Align::Left);
}

fn words(text: impl Into<String>, size: f32, weight: Weight, colour: Rgb) -> Part {
    Part::Text { text: text.into(), size, weight, colour, spacing: 0.0 }
}

fn header(s: &mut Scene, l: &Layout, v: &View) {
    s.rect(area(0.0, 0.0, l.width, HEADER), 0.0, theme::EDGE);
    s.rect(area(0.0, HEADER - 1.0, l.width, 1.0), 0.0, theme::LINE);
    wordmark(s);
    let close = l.close();
    let end = close.x - 24.0;
    // The last second as measured; under it how the picture is made, or what waits for a restart.
    let mut parts = Vec::new();
    for (i, (name, value, colour)) in v.live.iter().enumerate() {
        if i > 0 {
            parts.push(Part::Gap(12.0));
        }
        parts.push(words(*name, 13.0, Weight::Regular, theme::DIM));
        parts.push(words(value.as_str(), 18.0, Weight::Semibold, *colour));
    }
    s.flow(end, 33.0, Align::Right, 7.0, parts);
    match &v.pending {
        Some(pending) => s.flow(end, 58.0, Align::Right, 8.0, vec![
            Part::Mark(theme::AMBER),
            words(pending.as_str(), 14.0, Weight::Semibold, theme::AMBER),
        ]),
        None => {
            let mut parts = Vec::new();
            for (i, (text, colour)) in v.chain.iter().enumerate() {
                if i > 0 {
                    parts.push(words("\u{2192}", 14.0, Weight::Regular, theme::DIM));
                }
                parts.push(words(text.as_str(), 14.0, Weight::Semibold, *colour));
            }
            s.flow(end, 58.0, Align::Right, 9.0, parts);
        }
    }
    s.border(close, 3.0, 1.0, theme::LINE);
    s.text(close.x + close.w / 2.0, close.y + close.h / 2.0 - 2.0, "\u{00D7}", 24.0, Weight::Regular, theme::TEXT, Align::Center);
}

fn sidebar(s: &mut Scene, l: &Layout, v: &View) {
    s.rect(area(0.0, HEADER, l.side, FOOTER - HEADER), 0.0, theme::EDGE);
    s.rect(area(l.side, HEADER, 1.0, FOOTER - HEADER), 0.0, theme::LINE);
    for (i, &(glyph, name, active)) in v.categories.iter().enumerate() {
        let a = l.category(i);
        let (weight, colour) = if active { (Weight::Semibold, theme::WHITE) } else { (Weight::Regular, theme::TEXT) };
        if active {
            s.rect(a, 0.0, theme::LIFT);
            s.rect(area(0.0, a.y, 4.0, a.h), 0.0, theme::GREEN);
        }
        let middle = a.y + a.h / 2.0;
        s.text(32.0, middle, glyph.to_string(), 18.0, Weight::Icon, if active { theme::GREEN } else { theme::DIM }, Align::Center);
        s.text_max(54.0, middle, name, if l.beside { 16.0 } else { 15.0 }, weight, colour, a.w - 60.0);
    }
}

fn row(s: &mut Scene, l: &Layout, slot: usize, r: &RowView, selected: bool) {
    let a = l.row(slot);
    let middle = l.row_middle(slot);
    if selected {
        s.rect(a, 0.0, theme::LIFT);
        s.rect(area(a.x, a.y, 4.0, a.h), 0.0, theme::GREEN);
    } else {
        s.rect(area(l.left, a.y + a.h - 1.0, l.right - l.left - 12.0, 1.0), 0.0, theme::LINE);
    }
    let (weight, colour) = if selected { (Weight::Semibold, theme::WHITE) } else { (Weight::Regular, theme::TEXT) };
    let width = l.arrow_left - l.left - 6.0;
    match r.group {
        Some(group) => {
            s.text_max(l.left, a.y + 10.0, group, 11.0, Weight::Semibold, theme::GREEN, width);
            s.text_max(l.left, middle + 6.0, r.label.as_str(), 16.0, weight, colour, width);
        }
        None => s.text_max(l.left, middle, r.label.as_str(), 16.0, weight, colour, width),
    }
    let value_colour = if r.editing || r.staged {
        theme::BRIGHT
    } else if r.quiet {
        theme::DIM
    } else {
        theme::WHITE
    };
    let max = l.arrow_right - l.arrow_left - ARROW_W - 8.0;
    if let Control::Slider(mark) = r.control {
        s.text(l.track[0] - 14.0, middle, r.value.as_str(), 15.0, Weight::Semibold, value_colour, Align::Right);
        let full = l.track[1] - l.track[0];
        let done = full * mark.clamp(0.0, 1.0);
        s.rect(area(l.track[0], middle - 2.0, full, 4.0), 0.0, theme::TRACK);
        s.rect(area(l.track[0], middle - 2.0, done, 4.0), 0.0, theme::GREEN);
        let grip = if r.editing { theme::BRIGHT } else { theme::WHITE };
        s.rect(area(l.track[0] + done - 4.0, middle - 9.0, 8.0, 18.0), 2.0, grip);
        let reset = area(l.reset[0], middle - 13.0, l.reset[1] - l.reset[0], 26.0);
        s.border(reset, 3.0, 1.0, theme::LINE);
        s.text(reset.x + reset.w / 2.0, middle, super::tr("menu.value.reset", "Reset"), 12.0, Weight::Semibold, theme::TEXT, Align::Center);
        return;
    }
    let field = area(l.arrow_left, middle - 16.0, l.arrow_right + ARROW_W - l.arrow_left, 32.0);
    if r.editing {
        s.rect(field, 3.0, theme::GROUND);
        s.border(field, 3.0, 1.0, theme::GREEN);
    } else if r.control == Control::Button {
        s.border(field, 3.0, 1.0, if selected { theme::GREEN } else { theme::LINE });
    }
    // The arrows are where the cursor is; the mouse selects as it moves.
    if r.arrows && selected {
        for (x, glyph) in [(l.arrow_left, "\u{2039}"), (l.arrow_right, "\u{203A}")] {
            s.text(x + ARROW_W / 2.0, middle - 2.0, glyph, 26.0, Weight::Semibold, theme::GREEN, Align::Center);
        }
    }
    let mut value = |x: f32, y: f32, align: Align, max: f32| {
        s.items.push(Item::Text { x, y, text: r.value.clone(), size: 15.0, weight: Weight::Semibold, colour: value_colour, align, max });
    };
    match r.control {
        Control::Switch(on) => {
            let pill = area(l.value() - 42.0, middle - 9.0, 34.0, 18.0);
            value(pill.x + pill.w + 10.0, middle, Align::Left, l.arrow_right - pill.x - pill.w - 10.0);
            s.rect(pill, 9.0, if on { theme::GREEN } else { theme::TRACK });
            s.border(pill, 9.0, 1.0, if on { theme::GREEN } else { theme::DIM });
            s.rect(area(pill.x + if on { 19.0 } else { 3.0 }, pill.y + 3.0, 12.0, 12.0), 6.0, if on { theme::WHITE } else { theme::DIM });
        }
        Control::Level(part) => {
            value(l.value(), middle - 5.0, Align::Center, max);
            let track = area(l.value() - 60.0, middle + 11.0, 120.0, 3.0);
            s.rect(track, 0.0, theme::TRACK);
            s.rect(area(track.x, track.y, track.w * part.clamp(0.0, 1.0), track.h), 0.0, if r.quiet { theme::DIM } else { theme::GREEN });
        }
        _ => value(l.value(), middle, Align::Center, max),
    }
    if let Some((text, colour)) = r.tag {
        s.flow(l.tag, middle, Align::Left, 7.0, vec![Part::Mark(colour), words(text, 12.0, Weight::Regular, theme::TEXT)]);
    }
}

/// The text's lines in `width` at `size`, about (the drawing wraps by the
/// real widths; this only places what comes after).
fn lines(text: &str, width: f32, size: f32) -> usize {
    let per = (width / (size * 0.5)).max(1.0) as usize;
    let mut lines = 1;
    let mut at = 0;
    for word in text.split_whitespace() {
        let n = word.chars().count();
        if at > 0 && at + n + 1 > per {
            (lines, at) = (lines + 1, n);
        } else {
            at += n + usize::from(at > 0);
        }
    }
    lines
}

fn help(s: &mut Scene, l: &Layout, h: &Help) {
    let a = l.help;
    s.rect(a, 0.0, theme::EDGE);
    if l.beside {
        s.rect(area(a.x, a.y, 1.0, a.h), 0.0, theme::LINE);
    } else {
        s.rect(area(a.x, a.y, a.w, 1.0), 0.0, theme::LINE);
    }
    let (x, width) = (a.x + 20.0, a.w - 40.0);
    if !l.beside {
        // Under the rows: the words on the left, the facts on the right.
        let half = width * 0.58;
        s.text_max(x, a.y + 22.0, h.name.as_str(), 17.0, Weight::Semibold, theme::WHITE, half);
        s.paragraph(x, a.y + 46.0, half, 18.0, 4, h.about.as_str(), 13.0, theme::TEXT);
        if let Some((text, colour)) = &h.effect {
            s.flow(x, a.y + 124.0, Align::Left, 8.0, vec![Part::Mark(*colour)]);
            s.text_max(x + 16.0, a.y + 124.0, text.as_str(), 13.0, Weight::Semibold, theme::TEXT, width - 16.0);
        }
        // Why it does nothing says more than how it stands: in its place.
        match (&h.reason, &h.status) {
            (Some((text, colour)), _) => {
                s.flow(x, a.y + 148.0, Align::Left, 8.0, vec![Part::Mark(*colour)]);
                s.text_max(x + 16.0, a.y + 148.0, text.as_str(), 13.0, Weight::Semibold, *colour, width - 16.0);
            }
            (None, Some((text, colour))) => s.text_max(x, a.y + 148.0, text.as_str(), 13.0, Weight::Regular, *colour, width),
            (None, None) => {}
        }
        if h.pairs.is_empty() {
            facts(s, x + half + 24.0, a.y + 22.0, width - half - 24.0, &h.facts, 4);
        } else {
            // The figures in two columns.
            let column = (width - 30.0) / 2.0;
            for (i, p) in h.pairs.iter().skip(1).take(10).enumerate() {
                pair(s, x + (column + 30.0) * (i / 5) as f32, a.y + 42.0 + 16.0 * (i % 5) as f32, column, p);
            }
        }
        return;
    }
    s.text_max(x, a.y + 32.0, h.name.as_str(), 19.0, Weight::Semibold, theme::WHITE, width);
    let mut y = a.y + 62.0;
    if !h.about.is_empty() {
        let most = if h.pairs.is_empty() { 9 } else { 2 };
        s.paragraph(x, y, width, 21.0, most, h.about.as_str(), 14.5, theme::TEXT);
        y += 21.0 * lines(&h.about, width, 14.5).min(most) as f32 + 12.0;
    }
    if let Some((text, colour)) = &h.reason {
        let n = lines(text, width - 18.0, 13.5).min(2);
        s.flow(x, y, Align::Left, 0.0, vec![Part::Mark(*colour)]);
        s.paragraph(x + 18.0, y, width - 18.0, 19.0, 2, text.as_str(), 13.5, *colour);
        y += 19.0 * n as f32 + 14.0;
    }
    if !h.pairs.is_empty() {
        s.rect(area(x, y - 10.0, width, 1.0), 0.0, theme::LINE);
        for p in &h.pairs {
            pair(s, x, y + 4.0, width, p);
            y += 22.0;
        }
        y += 10.0;
    }
    y = facts(s, x, y, width, &h.facts, 14);
    if let Some((text, colour)) = &h.effect {
        let n = lines(text, width - 18.0, 13.5).min(3);
        s.flow(x, y + 6.0, Align::Left, 0.0, vec![Part::Mark(*colour)]);
        s.paragraph(x + 18.0, y + 6.0, width - 18.0, 19.0, 3, text.as_str(), 13.5, theme::TEXT);
        y += 19.0 * n as f32 + 14.0;
    }
    if let Some((text, colour)) = &h.status {
        let room = ((a.y + a.h - y - 6.0) / 19.0).max(0.0) as usize;
        s.paragraph(x, y + 6.0, width, 19.0, room.min(6), text.as_str(), 13.5, *colour);
    }
}

/// A line of a comparison.
fn pair(s: &mut Scene, x: f32, y: f32, width: f32, (name, first, second, change, colour): &Pair) {
    s.text_max(x, y, name.as_str(), 13.0, Weight::Regular, theme::DIM, width * 0.42);
    for (part, text, colour) in [(0.60, first, theme::TEXT), (0.79, second, theme::WHITE), (1.0, change, *colour)] {
        s.text(x + width * part, y, text.as_str(), 13.0, Weight::Semibold, colour, Align::Right);
    }
}

/// The table of names and values; where it ends.
fn facts(s: &mut Scene, x: f32, mut y: f32, width: f32, facts: &[Fact], most: usize) -> f32 {
    if facts.is_empty() {
        return y;
    }
    s.rect(area(x, y - 10.0, width, 1.0), 0.0, theme::LINE);
    for (name, value, colour) in facts.iter().take(most) {
        s.text_max(x, y + 4.0, name.as_str(), 13.0, Weight::Regular, theme::DIM, width * 0.52);
        s.items.push(Item::Text {
            x: x + width,
            y: y + 4.0,
            text: value.clone(),
            size: 13.0,
            weight: Weight::Semibold,
            colour: *colour,
            align: Align::Right,
            max: width * 0.46,
        });
        y += 23.0;
    }
    s.rect(area(x, y - 7.0, width, 1.0), 0.0, theme::LINE);
    y + 8.0
}

fn button(s: &mut Scene, a: Area, text: &str, focused: bool, usable: bool, main: bool) {
    if focused {
        s.rect(a, 3.0, theme::GREEN);
    } else if main && usable {
        s.border(a, 3.0, 1.5, theme::GREEN);
    } else {
        s.border(a, 3.0, 1.0, theme::LINE);
    }
    let colour = if focused {
        theme::INK
    } else if usable {
        theme::WHITE
    } else {
        theme::DIM
    };
    s.items.push(Item::Text {
        x: a.x + a.w / 2.0,
        y: a.y + a.h / 2.0,
        text: text.into(),
        size: 14.0,
        weight: Weight::Semibold,
        colour,
        align: Align::Center,
        max: a.w - 10.0,
    });
}

fn actions(s: &mut Scene, l: &Layout, v: &View) {
    s.rect(area(l.side + 1.0, BAR, l.width - l.side - 1.0, FOOTER - BAR), 0.0, theme::EDGE);
    s.rect(area(l.side + 1.0, BAR, l.width - l.side - 1.0, 1.0), 0.0, theme::LINE);
    for (i, action) in v.actions.iter().enumerate() {
        button(s, l.action(i), action.text, v.action == Some(i), action.usable, action.main);
    }
    if let Some(note) = &v.note {
        let x = l.action(v.actions.len()).x + 8.0;
        s.paragraph(x, BAR + 20.0, l.width - x - 16.0, 17.0, 2, note.as_str(), 13.0, theme::AMBER);
    }
}

fn footer(s: &mut Scene, l: &Layout, v: &View) {
    s.rect(area(0.0, FOOTER, l.width, HEIGHT - FOOTER), 0.0, theme::EDGE);
    s.rect(area(0.0, FOOTER, l.width, 1.0), 0.0, theme::LINE);
    let mut parts = Vec::new();
    for &(key, what) in &v.hints {
        parts.push(Part::Key { text: key.into(), size: 12.0 });
        parts.push(words(what, 13.0, Weight::Regular, theme::TEXT));
        parts.push(Part::Gap(8.0));
    }
    s.flow(20.0, (FOOTER + HEIGHT) / 2.0, Align::Left, 7.0, parts);
}

fn dialog(s: &mut Scene, l: &Layout, d: &DialogView) {
    let a = l.dialog();
    s.rect(a, 4.0, theme::SOLID);
    s.border(a, 4.0, 1.5, theme::GREEN);
    s.text_max(a.x + 24.0, a.y + 36.0, d.title.as_str(), 21.0, Weight::Semibold, theme::WHITE, a.w - 48.0);
    s.paragraph(a.x + 24.0, a.y + 74.0, a.w - 48.0, 22.0, 6, d.about.as_str(), 15.0, theme::TEXT);
    for (i, text) in d.buttons.iter().enumerate() {
        button(s, l.button(i, d.buttons.len()), text, d.at == i, true, false);
    }
}

pub(super) fn draw(l: &Layout, v: &View) -> Scene {
    let mut s = Scene::new(l.width, HEIGHT);
    s.rect(area(0.0, 0.0, l.width, HEIGHT), 0.0, theme::GROUND);
    header(&mut s, l, v);
    sidebar(&mut s, l, v);
    s.text(l.left, 113.0, v.title, 23.0, Weight::Display, theme::WHITE, Align::Left);
    s.text_max(l.left, 140.0, v.about_title, 13.0, Weight::Regular, theme::DIM, l.right - l.left - 16.0);
    if let Some(selected) = v.selected.filter(|_| v.total > 0) {
        s.text(l.right - 16.0, 113.0, format!("{} / {}", selected + 1, v.total), 13.0, Weight::Regular, theme::DIM, Align::Right);
    }
    for (slot, r) in v.rows.iter().enumerate() {
        row(&mut s, l, slot, r, v.selected == Some(v.first + slot));
    }
    if v.total > l.visible {
        let track = area(l.right - 5.0, ROW_AT, 3.0, ROW_PITCH * l.visible as f32);
        s.rect(track, 0.0, theme::TRACK);
        let part = l.visible as f32 / v.total as f32;
        let at = v.first as f32 / v.total as f32;
        s.rect(area(track.x, track.y + track.h * at, track.w, track.h * part), 0.0, theme::GREEN);
    }
    help(&mut s, l, &v.help);
    actions(&mut s, l, v);
    footer(&mut s, l, v);
    if let Some(d) = &v.dialog {
        dialog(&mut s, l, d);
    }
    s.border(area(0.0, 0.0, l.width, HEIGHT), 0.0, 1.0, theme::LINE);
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_header_logo_sits_left_of_the_wordmark_and_inside_the_header() {
        let mut s = Scene::new(WIDE.width, HEIGHT);
        wordmark(&mut s);
        let logo = s.items.iter().find_map(|i| match i {
            Item::Logo { area } => Some(*area),
            _ => None,
        });
        let logo = logo.expect("the header draws the logo");
        assert!(logo.x >= 0.0 && logo.y >= 0.0 && logo.y + logo.h <= HEADER);
        assert!(logo.x + logo.w < WORDMARK_X, "the logo does not cover the wordmark");
        assert_eq!(s.texts(), format!("VICTORY SUSPECT\nNVIDIA Edition {LABEL}"));
    }

    /// Nothing overlaps in either layout: the rows end over the actions (or
    /// the help under them), the categories over the keys.
    #[test]
    fn the_zones_do_not_overlap() {
        for l in [&WIDE, &NARROW] {
            let last = l.row(l.visible - 1);
            let floor = if l.beside { BAR } else { l.help.y };
            assert!(last.y + last.h <= floor);
            let category = l.category(crate::settings::menu::PAGE_COUNT - 1);
            assert!(category.y + category.h <= FOOTER, "{}", category.y + category.h);
            assert!(l.left < l.arrow_left && l.arrow_left < l.arrow_right && l.arrow_right + ARROW_W < l.tag && l.tag < l.right);
            assert!(l.arrow_left < l.track[0] && l.track[1] < l.reset[0] && l.reset[1] <= l.tag);
            let end = l.action(3);
            assert!(end.x + end.w < l.width, "{}", end.x + end.w);
            assert!(l.help.x + l.help.w <= l.width);
        }
    }

    #[test]
    fn should_take_the_narrow_layout_only_under_three_to_two() {
        for (size, wide) in [((1920, 1080), true), ((3440, 1440), true), ((1280, 800), true), ((1024, 768), false), ((1280, 1024), false), ((0, 0), true)] {
            assert_eq!(layout(size).beside, wide, "{size:?}");
        }
    }

    #[test]
    fn a_question_takes_every_click() {
        let shown = Shown { categories: 12, rows: 12, actions: 4, buttons: 2 };
        assert_eq!(WIDE.hit(WIDE.action_middle(0), shown), None);
        let b = WIDE.button(1, 2);
        assert_eq!(WIDE.hit([b.x + 5.0, b.y + 5.0], shown), Some(Hit::Button(1)));
        let shown = Shown { buttons: 0, ..shown };
        assert_eq!(WIDE.hit(WIDE.action_middle(2), shown), Some(Hit::Action(2)));
        assert_eq!(WIDE.hit(WIDE.next_arrow(3), shown), Some(Hit::Row(3, Spot::Next)));
    }
}
