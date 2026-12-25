//! How the F10 menu looks: the layout (in the scene's logical units, the
//! one the mouse is tested against too) and its drawing.

use bogdy_gpu::overlay::scene::{Align, Area, Paint, Part, Rgb, Scene, Weight, area, wordmark_width};
use bogdy_gpu::overlay::neon;

pub(super) const WIDTH: f32 = 1240.0;
pub(super) const HEIGHT: f32 = 800.0;
/// Rows shown at once; the list scrolls past them.
pub(super) const VISIBLE: usize = 9;
const HEADER: f32 = 88.0;
const SIDE: f32 = 256.0;
const CATEGORY_AT: f32 = 106.0;
const CATEGORY_PITCH: f32 = 46.0;
const ROW_AT: f32 = 140.0;
const ROW_PITCH: f32 = 46.0;
const ROW_H: f32 = 42.0;
const ROW_X: f32 = 270.0;
const ROW_W: f32 = 946.0;
/// The value's control: the left arrow, the value's middle, the right arrow.
const ARROW_LEFT: f32 = 640.0;
const VALUE: f32 = 858.0;
const ARROW_RIGHT: f32 = 1040.0;
const ARROW_W: f32 = 40.0;
/// A slider's track and its reset button.
pub(super) const TRACK_START: f32 = 760.0;
pub(super) const TRACK_END: f32 = 990.0;
pub(super) const RESET_START: f32 = 1010.0;
pub(super) const RESET_END: f32 = 1076.0;
const CLOSE: Area = area(1190.0, 26.0, 34.0, 34.0);
/// Where the wordmark starts: right of the BOGDY VI logo in the header.
const WORDMARK_X: f32 = 92.0;

/// A badge's words and colour: how the row's change is applied.
pub(super) type Badge = (&'static str, Rgb);

#[derive(Default)]
pub(super) struct RowView {
    pub label: String,
    pub value: String,
    pub badge: Option<Badge>,
    /// The value can be stepped with the arrows.
    pub arrows: bool,
    /// The value is being chosen.
    pub editing: bool,
    /// A slider row: where its mark is, 0 to 1.
    pub slider: Option<f32>,
    /// The value is fixed, or not used now.
    pub quiet: bool,
}

/// A plate: its ground, a dark frame and a light edge on top.
fn plate(s: &mut Scene, a: Area, radius: f32, ground: Paint, line: Rgb) {
    s.rect(a, radius, ground);
    s.border(a, radius, line, 1.0);
    s.rect(area(a.x + radius, a.y, a.w - 2.0 * radius, 1.0), 0.0, Paint::Solid(neon::EDGE));
}

#[derive(Default)]
pub(super) struct View {
    /// What the header says under the wordmark.
    pub subtitle: String,
    /// The frame's way this run: render size, upscaler, output size.
    pub chain: Vec<(String, Rgb)>,
    /// "Restart needed", while a saved choice waits for one.
    pub pending: Option<String>,
    /// The categories: name and whether it is the shown one.
    pub categories: Vec<(&'static str, bool)>,
    pub title: &'static str,
    pub about_title: &'static str,
    pub rows: Vec<RowView>,
    /// The first row shown, the selected one and how many there are.
    pub first: usize,
    pub selected: usize,
    pub total: usize,
    /// The selected row's name, description, when it applies, and the
    /// status or note.
    pub name: String,
    pub about: String,
    pub effect: (String, Rgb),
    pub status: (String, Rgb),
    /// Key or button, and what it does.
    pub hints: Vec<(&'static str, &'static str)>,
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
}

fn inside(a: Area, [x, y]: [f32; 2]) -> bool {
    x >= a.x && x < a.x + a.w && y >= a.y && y < a.y + a.h
}

fn category_area(i: usize) -> Area {
    area(12.0, CATEGORY_AT + CATEGORY_PITCH * i as f32, SIDE - 24.0, 40.0)
}

fn row_area(slot: usize) -> Area {
    area(ROW_X, ROW_AT + ROW_PITCH * slot as f32, ROW_W, ROW_H)
}

/// The word on a slider's reset button.
fn reset_word() -> &'static str {
    bogdy_core::i18n::lookup("menu.value.reset").unwrap_or("Reset")
}

/// The vertical middle of row `slot`.
pub(super) fn row_middle(slot: usize) -> f32 {
    row_area(slot).y + ROW_H / 2.0
}

pub(super) fn hit(point: [f32; 2], categories: usize, rows: usize) -> Option<Hit> {
    if inside(CLOSE, point) {
        return Some(Hit::Close);
    }
    if let Some(i) = (0..categories).find(|&i| inside(category_area(i), point)) {
        return Some(Hit::Category(i));
    }
    let slot = (0..rows).find(|&i| inside(row_area(i), point))?;
    let x = point[0];
    let spot = if (ARROW_LEFT..ARROW_LEFT + ARROW_W).contains(&x) {
        Spot::Previous
    } else if (ARROW_RIGHT..ARROW_RIGHT + ARROW_W).contains(&x) {
        Spot::Next
    } else {
        Spot::Body
    };
    Some(Hit::Row(slot, spot))
}

fn wordmark(s: &mut Scene, subtitle: &str) {
    s.logo(area(14.0, 12.0, 64.0, 64.0));
    s.wordmark(WORDMARK_X, 33.0, 26.0);
    s.text(WORDMARK_X + wordmark_width(26.0) + 14.0, 35.0, bogdy_gpu::overlay::card::VERSION, 13.0, Weight::Semibold, neon::DIM, Align::Left);
    s.text(WORDMARK_X + 1.0, 64.0, subtitle, 14.0, Weight::Semibold, neon::DIM, Align::Left);
}

fn header(s: &mut Scene, v: &View) {
    s.rect(area(0.0, 0.0, WIDTH, HEADER), 0.0, Paint::Vertical(neon::CARD, neon::SIDE));
    s.rect(area(0.0, 0.0, WIDTH, 1.0), 0.0, Paint::Solid(neon::EDGE));
    // The red line under the header, lit in its middle.
    s.rect(area(0.0, HEADER - 2.0, WIDTH / 2.0, 2.0), 0.0, Paint::Horizontal(neon::LINE, neon::ACCENT));
    s.rect(area(WIDTH / 2.0, HEADER - 2.0, WIDTH / 2.0, 2.0), 0.0, Paint::Horizontal(neon::ACCENT, neon::LINE));
    wordmark(s, &v.subtitle);
    let mut parts = Vec::new();
    for (i, (text, colour)) in v.chain.iter().enumerate() {
        if i > 0 {
            parts.push(Part::Text { text: "\u{2192}".into(), size: 16.0, weight: Weight::Regular, colour: neon::DIM, spacing: 0.0 });
        }
        parts.push(Part::Chip { text: text.clone(), size: 14.0, colour: *colour });
    }
    s.flow(1172.0, 30.0, Align::Right, 8.0, parts);
    if let Some(pending) = &v.pending {
        s.flow(1172.0, 62.0, Align::Right, 0.0, vec![Part::Chip { text: pending.clone(), size: 13.0, colour: neon::AMBER }]);
    }
    plate(s, CLOSE, 8.0, Paint::Solid(neon::CARD), neon::LINE);
    s.text(CLOSE.x + CLOSE.w / 2.0, CLOSE.y + CLOSE.h / 2.0 - 2.0, "\u{00D7}", 24.0, Weight::Regular, neon::TEXT, Align::Center);
}

fn sidebar(s: &mut Scene, v: &View) {
    s.rect(area(0.0, HEADER, SIDE, HEIGHT - HEADER), 0.0, Paint::Solid(neon::SIDE));
    s.rect(area(SIDE, HEADER, 1.0, HEIGHT - HEADER), 0.0, Paint::Solid(neon::LINE));
    for (i, &(name, active)) in v.categories.iter().enumerate() {
        let a = category_area(i);
        if active {
            plate(s, a, 8.0, Paint::Horizontal(neon::CARD_LIFT, neon::SIDE), neon::LINE);
            s.rect(area(a.x, a.y + 8.0, 3.0, a.h - 16.0), 1.5, Paint::Solid(neon::PINK));
        }
        let (weight, colour) = if active { (Weight::Bold, neon::IVORY) } else { (Weight::Regular, neon::TEXT) };
        s.text_max(a.x + 18.0, a.y + a.h / 2.0, name, 17.0, weight, colour, a.w - 26.0);
    }
}

fn row(s: &mut Scene, slot: usize, r: &RowView, selected: bool) {
    let a = row_area(slot);
    let middle = a.y + a.h / 2.0;
    if selected {
        plate(s, a, 8.0, Paint::Horizontal(neon::CARD_LIFT, neon::CARD), if r.editing { neon::GOLD } else { neon::ACCENT });
        s.rect(area(a.x, a.y + 9.0, 3.0, a.h - 18.0), 1.5, Paint::Solid(neon::PINK));
    } else {
        s.rect(a, 8.0, Paint::Solid(neon::CARD));
    }
    let (weight, colour) = if selected { (Weight::Bold, neon::IVORY) } else { (Weight::Semibold, neon::TEXT) };
    s.text_max(a.x + 18.0, middle, r.label.as_str(), 17.0, weight, colour, ARROW_LEFT - a.x - 30.0);
    let value_colour = if r.editing {
        neon::GOLD
    } else if r.quiet {
        neon::DIM
    } else {
        neon::IVORY
    };
    if let Some(mark) = r.slider {
        s.text(TRACK_START - 20.0, middle, r.value.as_str(), 17.0, Weight::Bold, value_colour, Align::Right);
        let track = area(TRACK_START, middle - 3.0, TRACK_END - TRACK_START, 6.0);
        s.rect(track, 3.0, Paint::Solid(neon::LINE));
        let x = TRACK_START + (TRACK_END - TRACK_START) * mark.clamp(0.0, 1.0);
        s.rect(area(track.x, track.y, x - track.x, track.h), 3.0, Paint::Horizontal(neon::ACCENT_DEEP, neon::ACCENT));
        let knob = area(x - 8.0, middle - 8.0, 16.0, 16.0);
        s.rect(knob, 8.0, Paint::Solid(neon::IVORY));
        let reset = area(RESET_START, middle - 13.0, RESET_END - RESET_START, 26.0);
        s.border(reset, 13.0, neon::LINE, 1.0);
        s.text(reset.x + reset.w / 2.0, middle, reset_word(), 13.0, Weight::Semibold, neon::TEXT, Align::Center);
    } else {
        if r.arrows {
            let arrow = if selected { neon::LINK } else { neon::DIM };
            for (x, glyph) in [(ARROW_LEFT, "\u{2039}"), (ARROW_RIGHT, "\u{203A}")] {
                s.text(x + ARROW_W / 2.0, middle - 2.0, glyph, 26.0, Weight::Bold, arrow, Align::Center);
            }
        }
        s.items.push(bogdy_gpu::overlay::scene::Item::Text {
            x: VALUE,
            y: middle,
            text: r.value.clone(),
            size: 16.0,
            weight: Weight::Semibold,
            colour: value_colour,
            align: Align::Center,
            max: ARROW_RIGHT - ARROW_LEFT - ARROW_W - 8.0,
        });
    }
    if let Some((text, colour)) = r.badge {
        s.flow(a.x + a.w - 14.0, middle, Align::Right, 0.0, vec![Part::Chip { text: text.into(), size: 12.0, colour }]);
    }
}

fn detail(s: &mut Scene, v: &View) {
    let a = area(ROW_X, 566.0, ROW_W, 172.0);
    plate(s, a, 10.0, Paint::Vertical(neon::CARD, neon::SIDE), neon::LINE);
    s.rect(area(a.x + 18.0, a.y, 90.0, 2.0), 1.0, Paint::Horizontal(neon::ACCENT, neon::ACCENT_DEEP));
    s.text_max(a.x + 18.0, a.y + 22.0, v.name.as_str(), 17.0, Weight::Bold, neon::GOLD, a.w - 36.0);
    s.items.push(bogdy_gpu::overlay::scene::Item::Paragraph {
        x: a.x + 18.0,
        y: a.y + 49.0,
        width: a.w - 36.0,
        pitch: 22.0,
        lines: 3,
        text: v.about.clone(),
        size: 15.0,
        colour: neon::TEXT,
    });
    s.text_max(a.x + 18.0, a.y + 126.0, v.effect.0.as_str(), 14.0, Weight::Semibold, v.effect.1, a.w - 36.0);
    s.text_max(a.x + 18.0, a.y + 151.0, v.status.0.as_str(), 14.0, Weight::Regular, v.status.1, a.w - 36.0);
}

fn footer(s: &mut Scene, v: &View) {
    let mut parts = Vec::new();
    for &(key, what) in &v.hints {
        parts.push(Part::Chip { text: key.into(), size: 12.0, colour: neon::CYAN });
        parts.push(Part::Text { text: what.into(), size: 14.0, weight: Weight::Regular, colour: neon::DIM, spacing: 0.0 });
        parts.push(Part::Gap(10.0));
    }
    s.flow(ROW_X, 772.0, Align::Left, 8.0, parts);
}

pub(super) fn draw(v: &View) -> Scene {
    let mut s = Scene::new(WIDTH, HEIGHT);
    s.rect(area(0.0, 0.0, WIDTH, HEIGHT), 0.0, Paint::Vertical(neon::GROUND_TOP, neon::GROUND));
    header(&mut s, v);
    sidebar(&mut s, v);
    s.flow(ROW_X + 4.0, 114.0, Align::Left, 14.0, vec![
        Part::Text { text: v.title.to_uppercase(), size: 22.0, weight: Weight::Display, colour: neon::IVORY, spacing: 2.0 },
        Part::Text { text: v.about_title.into(), size: 14.0, weight: Weight::Regular, colour: neon::DIM, spacing: 0.0 },
    ]);
    if v.total > 0 {
        s.text(ROW_X + ROW_W - 4.0, 114.0, format!("{} / {}", v.selected + 1, v.total), 14.0, Weight::Semibold, neon::DIM, Align::Right);
    }
    for (slot, r) in v.rows.iter().enumerate() {
        row(&mut s, slot, r, v.first + slot == v.selected);
    }
    if v.total > VISIBLE {
        let track = area(1224.0, ROW_AT, 4.0, ROW_PITCH * VISIBLE as f32 - 4.0);
        s.rect(track, 2.0, Paint::Solid(neon::LINE));
        let part = VISIBLE as f32 / v.total as f32;
        let at = v.first as f32 / v.total as f32;
        s.rect(area(track.x, track.y + track.h * at, track.w, track.h * part), 2.0, Paint::Solid(neon::ACCENT));
    }
    detail(&mut s, v);
    footer(&mut s, v);
    s.border(area(0.0, 0.0, WIDTH, HEIGHT), 0.0, neon::LINE, 1.0);
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use bogdy_gpu::overlay::scene::Item;

    #[test]
    fn the_header_logo_sits_left_of_the_wordmark_and_inside_the_header() {
        let mut s = Scene::new(WIDTH, HEIGHT);
        wordmark(&mut s, "subtitle");
        let logo = s.items.iter().find_map(|i| match i {
            Item::Logo { area, .. } => Some(*area),
            _ => None,
        });
        let logo = logo.expect("the header draws the logo");
        assert!(logo.x >= 0.0 && logo.y >= 0.0 && logo.y + logo.h <= HEADER);
        assert!(logo.x + logo.w < WORDMARK_X, "the logo does not cover the wordmark");
        assert!(s.texts().contains("BOGDY VI") && s.texts().contains("3.1.1 DELUXE") && s.texts().contains("subtitle"));
    }
}
