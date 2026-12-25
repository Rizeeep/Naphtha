//! Free-positioned panels in proportional system type: the F10 settings menu,
//! the F9 performance panel and the shaders' progress. A [`Scene`] is laid out
//! in logical units (pixels at 1080p / 100%) and rasterized on the processor
//! at the scale the output asks for; the result is copied over the frame.

use super::{Picture, font};
use std::sync::OnceLock;

pub use super::theme::Rgb;

/// A rectangle in logical units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

pub const fn area(x: f32, y: f32, w: f32, h: f32) -> Area {
    Area { x, y, w, h }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Weight {
    Regular,
    Semibold,
    Bold,
    /// Display type (the wordmark, the frame rate).
    Display,
    /// A glyph of Windows' own icon font.
    Icon,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

/// One piece of a [`Item::Flow`], laid left to right by its measured width.
#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    Text { text: String, size: f32, weight: Weight, colour: Rgb, spacing: f32 },
    /// A key or button as a keycap.
    Key { text: String, size: f32 },
    /// A small square of a colour, ahead of the words it marks.
    Mark(Rgb),
    Gap(f32),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Rect { area: Area, radius: f32, colour: Rgb },
    Border { area: Area, radius: f32, width: f32, colour: Rgb },
    /// A line of text whose anchor is `(x, y)`: `y` is the line's middle and
    /// `x` its start, middle or end by `align`. Cut with "..." past `max`
    /// (0: never).
    Text { x: f32, y: f32, text: String, size: f32, weight: Weight, colour: Rgb, align: Align, max: f32 },
    /// Text wrapped to `width`, at most `lines` lines, `pitch` apart; `y` is
    /// the first line's middle.
    Paragraph { x: f32, y: f32, width: f32, pitch: f32, lines: usize, text: String, size: f32, colour: Rgb },
    /// Parts in a row, centred on `y`; `align` says what `x` is.
    Flow { x: f32, y: f32, align: Align, gap: f32, parts: Vec<Part> },
    /// A line through `points`, `width` units wide (the monitor's graphs).
    Line { points: Vec<[f32; 2]>, width: f32, colour: Rgb },
    /// The VIctory Suspect logo, scaled into `area` (a small embedded sprite; nothing
    /// is drawn if it cannot be loaded).
    Logo { area: Area },
}

/// A panel of items, `width` x `height` logical units, opaque.
#[derive(Debug, Clone, PartialEq)]
pub struct Scene {
    pub width: f32,
    pub height: f32,
    pub items: Vec<Item>,
}

impl Scene {
    pub fn new(width: f32, height: f32) -> Scene {
        Scene { width, height, items: Vec::new() }
    }

    pub fn rect(&mut self, area: Area, radius: f32, colour: Rgb) {
        self.items.push(Item::Rect { area, radius, colour });
    }

    pub fn border(&mut self, area: Area, radius: f32, width: f32, colour: Rgb) {
        self.items.push(Item::Border { area, radius, width, colour });
    }

    #[allow(clippy::too_many_arguments)]
    pub fn text(&mut self, x: f32, y: f32, text: impl Into<String>, size: f32, weight: Weight, colour: Rgb, align: Align) {
        self.items.push(Item::Text { x, y, text: text.into(), size, weight, colour, align, max: 0.0 });
    }

    #[allow(clippy::too_many_arguments)]
    pub fn text_max(&mut self, x: f32, y: f32, text: impl Into<String>, size: f32, weight: Weight, colour: Rgb, max: f32) {
        self.items.push(Item::Text { x, y, text: text.into(), size, weight, colour, align: Align::Left, max });
    }

    /// `text` in the regular weight, wrapped ([`Item::Paragraph`]).
    #[allow(clippy::too_many_arguments)]
    pub fn paragraph(&mut self, x: f32, y: f32, width: f32, pitch: f32, lines: usize, text: impl Into<String>, size: f32, colour: Rgb) {
        self.items.push(Item::Paragraph { x, y, width, pitch, lines, text: text.into(), size, colour });
    }

    pub fn flow(&mut self, x: f32, y: f32, align: Align, gap: f32, parts: Vec<Part>) {
        self.items.push(Item::Flow { x, y, align, gap, parts });
    }

    pub fn line(&mut self, points: Vec<[f32; 2]>, width: f32, colour: Rgb) {
        self.items.push(Item::Line { points, width, colour });
    }

    /// The VIctory Suspect logo in `area`.
    pub fn logo(&mut self, area: Area) {
        self.items.push(Item::Logo { area });
    }

    /// Every text the scene shows, joined by newlines (tests read it).
    pub fn texts(&self) -> String {
        let mut out = Vec::new();
        for item in &self.items {
            match item {
                Item::Text { text, .. } | Item::Paragraph { text, .. } => out.push(text.clone()),
                Item::Flow { parts, .. } => out.extend(parts.iter().filter_map(|p| match p {
                    Part::Text { text, .. } | Part::Key { text, .. } => Some(text.clone()),
                    Part::Mark(_) | Part::Gap(_) => None,
                })),
                Item::Rect { .. } | Item::Border { .. } | Item::Line { .. } | Item::Logo { .. } => {}
            }
        }
        out.join("\n")
    }
}

/// Side of a [`Part::Mark`], logical units.
const MARK: f32 = 7.0;

/// Side of the embedded logo sprite, in pixels.
const LOGO_SIDE: usize = 128;
/// The logo as straight RGBA, `LOGO_SIDE` squared (the official artwork's black
/// ground turned into alpha by luminance).
static LOGO_RGBA: &[u8] = include_bytes!("../../assets/victory-suspect-logo-128.rgba");

/// The logo's pixels, or `None` (logged once) if the embedded data is not the
/// size it should be: the menus then simply show no logo.
fn logo_pixels() -> Option<&'static [u8]> {
    static OK: OnceLock<bool> = OnceLock::new();
    let ok = *OK.get_or_init(|| {
        let ok = LOGO_RGBA.len() == LOGO_SIDE * LOGO_SIDE * 4;
        if !ok {
            tracing::warn!(len = LOGO_RGBA.len(), "overlay logo sprite has an unexpected size; menus drawn without it");
        }
        ok
    });
    ok.then_some(LOGO_RGBA)
}

/// The colour and coverage (0 to 1) of pixel `(dx, dy)` of a `dw` x `dh` logo:
/// the average of the source pixels it covers, weighted by their alpha.
fn sample_logo(rgba: &[u8], dw: u32, dh: u32, dx: u32, dy: u32) -> (Rgb, f32) {
    let span = |d: u32, n: u32| {
        let lo = ((d as usize * LOGO_SIDE) / n.max(1) as usize).min(LOGO_SIDE - 1);
        let hi = (((d as usize + 1) * LOGO_SIDE) / n.max(1) as usize).clamp(lo + 1, LOGO_SIDE);
        lo..hi
    };
    let (mut sum, mut weight, mut count) = ([0.0f32; 3], 0.0f32, 0.0f32);
    for sy in span(dy, dh) {
        for sx in span(dx, dw) {
            let at = (sy * LOGO_SIDE + sx) * 4;
            let a = f32::from(rgba[at + 3]) / 255.0;
            for (c, s) in sum.iter_mut().enumerate() {
                *s += f32::from(rgba[at + c]) * a;
            }
            weight += a;
            count += 1.0;
        }
    }
    if weight <= 0.0 || count <= 0.0 {
        return ([0; 3], 0.0);
    }
    (std::array::from_fn(|c| (sum[c] / weight).round().clamp(0.0, 255.0) as u8), (weight / count).clamp(0.0, 1.0))
}

/// The scale a scene in the middle of a `width` x `height` output is drawn
/// at: 1 at 1080p, 2 at 4K, never under 0.72 unless it would not fit.
pub fn middle_scale(scene: &Scene, width: u32, height: u32) -> f32 {
    let (w, h) = (width as f32, height as f32);
    let fit = (w * 0.98 / scene.width).min(h * 0.96 / scene.height);
    fit.min((h / 1080.0).max(0.9))
}

struct Canvas {
    width: u32,
    height: u32,
    pixels: Vec<Rgb>,
    /// How opaque each pixel is; `None`: all are.
    alpha: Option<Vec<u8>>,
}

/// The signed distance of `(px, py)` from a rounded rectangle (negative inside).
fn distance(px: f32, py: f32, (x0, y0, x1, y1): (f32, f32, f32, f32), radius: f32) -> f32 {
    let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    let (hx, hy) = ((x1 - x0) / 2.0, (y1 - y0) / 2.0);
    let r = radius.min(hx).min(hy);
    let (qx, qy) = ((px - cx).abs() - (hx - r), (py - cy).abs() - (hy - r));
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    outside + qx.max(qy).min(0.0) - r
}

fn lerp(a: Rgb, b: Rgb, t: f32) -> Rgb {
    std::array::from_fn(|i| (f32::from(a[i]) + (f32::from(b[i]) - f32::from(a[i])) * t).round().clamp(0.0, 255.0) as u8)
}

impl Canvas {
    fn blend(&mut self, x: u32, y: u32, colour: Rgb, cover: f32) {
        if cover <= 0.001 {
            return;
        }
        let at = (y * self.width + x) as usize;
        self.pixels[at] = if cover >= 0.999 { colour } else { lerp(self.pixels[at], colour, cover) };
        if let Some(alpha) = &mut self.alpha
            && !super::theme::is_ground(colour)
        {
            let was = f32::from(alpha[at]);
            alpha[at] = (was + (255.0 - was) * cover).round() as u8;
        }
    }

    /// A line of `w` pixels through `points` (pixels): each pixel covered
    /// once, by the nearest stretch, so that the joints are not brighter.
    fn polyline(&mut self, points: &[[f32; 2]], w: f32, colour: Rgb) {
        let half = w / 2.0;
        let bound = |i: usize, f: fn(f32, f32) -> f32, from: f32| points.iter().map(|p| p[i]).fold(from, f);
        let cols = self.span(bound(0, f32::min, f32::MAX) - half - 1.0, bound(0, f32::max, 0.0) + half + 1.0, self.width);
        let rows = self.span(bound(1, f32::min, f32::MAX) - half - 1.0, bound(1, f32::max, 0.0) + half + 1.0, self.height);
        if cols.is_empty() || rows.is_empty() {
            return;
        }
        let wide = cols.len();
        let mut cover = vec![0.0f32; wide * rows.len()];
        for pair in points.windows(2) {
            let ([x0, y0], [x1, y1]) = (pair[0], pair[1]);
            let (dx, dy) = (x1 - x0, y1 - y0);
            let len = (dx * dx + dy * dy).max(1e-6);
            let near = |a: f32, b: f32, r: &std::ops::Range<u32>| {
                let lo = (a.min(b) - half - 1.0).floor().max(r.start as f32) as u32;
                let hi = ((a.max(b) + half + 1.0).ceil().max(0.0) as u32).min(r.end);
                lo..hi
            };
            for y in near(y0, y1, &rows) {
                for x in near(x0, x1, &cols) {
                    let (px, py) = (x as f32 + 0.5 - x0, y as f32 + 0.5 - y0);
                    let t = ((px * dx + py * dy) / len).clamp(0.0, 1.0);
                    let away = ((px - t * dx).powi(2) + (py - t * dy).powi(2)).sqrt();
                    let at = (y - rows.start) as usize * wide + (x - cols.start) as usize;
                    cover[at] = cover[at].max((half + 0.5 - away).clamp(0.0, 1.0));
                }
            }
        }
        for (i, c) in cover.into_iter().enumerate() {
            self.blend(cols.start + (i % wide) as u32, rows.start + (i / wide) as u32, colour, c);
        }
    }

    fn span(&self, lo: f32, hi: f32, extent: u32) -> std::ops::Range<u32> {
        (lo.floor().max(0.0) as u32)..(hi.ceil().max(0.0) as u32).min(extent)
    }

    /// Fills the rounded rectangle `b` with `cover(distance)` of `colour`.
    fn shade(&mut self, b: (f32, f32, f32, f32), radius: f32, colour: Rgb, cover: impl Fn(f32) -> f32) {
        let rows = self.span(b.1 - 1.0, b.3 + 1.0, self.height);
        let cols = self.span(b.0 - 1.0, b.2 + 1.0, self.width);
        for y in rows {
            for x in cols.clone() {
                self.blend(x, y, colour, cover(distance(x as f32 + 0.5, y as f32 + 0.5, b, radius)));
            }
        }
    }

    fn fill(&mut self, b: (f32, f32, f32, f32), radius: f32, colour: Rgb) {
        self.shade(b, radius, colour, |d| (0.5 - d).clamp(0.0, 1.0));
    }

    /// A line `w` pixels wide just inside the rounded rectangle `b`.
    fn outline(&mut self, b: (f32, f32, f32, f32), radius: f32, w: f32, colour: Rgb) {
        self.shade(b, radius, colour, |d| (0.5 - d).clamp(0.0, 1.0) * (d + w + 0.5).clamp(0.0, 1.0));
    }

    /// Draws the logo over the pixel rectangle `b` (nothing under 4 pixels).
    fn logo(&mut self, b: (f32, f32, f32, f32)) {
        let Some(rgba) = logo_pixels() else { return };
        let (left, top) = (b.0.round() as i32, b.1.round() as i32);
        let dw = ((b.2 - b.0).round() as i32).max(0) as u32;
        let dh = ((b.3 - b.1).round() as i32).max(0) as u32;
        if dw < 4 || dh < 4 {
            return;
        }
        for dy in 0..dh {
            let y = top + dy as i32;
            if y < 0 || y >= self.height as i32 {
                continue;
            }
            for dx in 0..dw {
                let x = left + dx as i32;
                if x >= 0 && x < self.width as i32 {
                    let (colour, cover) = sample_logo(rgba, dw, dh, dx, dy);
                    self.blend(x as u32, y as u32, colour, cover);
                }
            }
        }
    }

    fn mask(&mut self, left: i32, top: i32, mask: &font::Mask, colour: Rgb) {
        for my in 0..mask.height {
            let y = top + my as i32;
            if y < 0 || y >= self.height as i32 {
                continue;
            }
            for mx in 0..mask.width {
                let x = left + mx as i32;
                if x >= 0 && x < self.width as i32 {
                    let cover = f32::from(mask.alpha[(my * mask.width + mx) as usize]) / 255.0;
                    self.blend(x as u32, y as u32, colour, cover);
                }
            }
        }
    }
}

/// A line's mask at `size` logical units times `s`.
fn line(text: &str, size: f32, weight: Weight, spacing: f32, s: f32) -> Option<font::Mask> {
    if text.is_empty() {
        return None;
    }
    let px = (size * s).round().max(8.0) as u32;
    font::rasterize_line(text, px, weight, (spacing * s).round() as i32)
}

fn width_of(text: &str, size: f32, weight: Weight, spacing: f32, s: f32) -> f32 {
    line(text, size, weight, spacing, s).map_or_else(
        // Without a system font nothing is drawn; keep the layout sane.
        || text.chars().count() as f32 * size * s * 0.52,
        |m| m.width as f32,
    )
}

/// `text` cut to `max` pixels, with "..." where cut.
fn cut(text: &str, size: f32, weight: Weight, max: f32, s: f32) -> String {
    if max <= 0.0 || width_of(text, size, weight, 0.0, s) <= max {
        return text.to_owned();
    }
    let mut out: String = text.to_owned();
    while out.pop().is_some() {
        let candidate = format!("{}...", out.trim_end());
        if width_of(&candidate, size, weight, 0.0, s) <= max {
            return candidate;
        }
    }
    String::new()
}

/// `text` wrapped to `max` pixels, at most `lines` lines (the last cut).
fn wrap(text: &str, size: f32, max: f32, lines: usize, s: f32) -> Vec<String> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let mut out: Vec<String> = Vec::new();
    let mut current = String::new();
    for (i, word) in words.iter().enumerate() {
        let candidate = if current.is_empty() { (*word).to_owned() } else { format!("{current} {word}") };
        if current.is_empty() || width_of(&candidate, size, Weight::Regular, 0.0, s) <= max {
            current = candidate;
            continue;
        }
        if out.len() + 1 == lines {
            current = cut(&format!("{current} {}", words[i..].join(" ")), size, Weight::Regular, max, s);
            break;
        }
        out.push(std::mem::replace(&mut current, (*word).to_owned()));
    }
    if !current.is_empty() && out.len() < lines {
        out.push(current);
    }
    out
}

fn anchor(x: f32, width: f32, align: Align) -> f32 {
    match align {
        Align::Left => x,
        Align::Center => x - width / 2.0,
        Align::Right => x - width,
    }
}

/// Draws `scene` at `s` pixels to a unit; with `opacity` (percent) its
/// grounds let that much less than all of the game through.
pub(super) fn raster(scene: &Scene, s: f32, opacity: Option<u32>) -> Picture {
    let width = ((scene.width * s).round() as u32).max(1);
    let height = ((scene.height * s).round() as u32).max(1);
    let all = (width * height) as usize;
    let alpha = opacity.map(|pct| vec![(pct.min(100) * 255 / 100) as u8; all]);
    let mut canvas = Canvas { width, height, pixels: vec![super::theme::GROUND; all], alpha };
    // Edges on whole pixels, so hairlines and bars stay sharp at any scale.
    let bounds = |a: Area| {
        let (x, y) = ((a.x * s).round(), (a.y * s).round());
        (x, y, ((a.x + a.w) * s).round().max(x + 1.0), ((a.y + a.h) * s).round().max(y + 1.0))
    };
    let mark = |size: f32| (size * s).round().max(3.0);
    for item in &scene.items {
        match item {
            Item::Rect { area, radius, colour } => canvas.fill(bounds(*area), radius * s, *colour),
            Item::Border { area, radius, width, colour } => canvas.outline(bounds(*area), radius * s, (width * s).round().max(1.0), *colour),
            Item::Line { points, width, colour } => {
                let points: Vec<[f32; 2]> = points.iter().map(|p| [p[0] * s, p[1] * s]).collect();
                canvas.polyline(&points, (width * s).max(1.0), *colour);
            }
            Item::Logo { area } => canvas.logo(bounds(*area)),
            Item::Text { x, y, text, size, weight, colour, align, max } => {
                let text = cut(text, *size, *weight, max * s, s);
                if let Some(m) = line(&text, *size, *weight, 0.0, s) {
                    let left = anchor(x * s, m.width as f32, *align);
                    canvas.mask(left.round() as i32, (y * s - m.height as f32 / 2.0).round() as i32, &m, *colour);
                }
            }
            Item::Paragraph { x, y, width, pitch, lines, text, size, colour } => {
                for (i, l) in wrap(text, *size, width * s, *lines, s).iter().enumerate() {
                    if let Some(m) = line(l, *size, Weight::Regular, 0.0, s) {
                        let middle = (y + pitch * i as f32) * s;
                        canvas.mask((x * s).round() as i32, (middle - m.height as f32 / 2.0).round() as i32, &m, *colour);
                    }
                }
            }
            Item::Flow { x, y, align, gap, parts } => {
                let pad = |size: f32| (size * 0.55 * s).round();
                let widths: Vec<f32> = parts
                    .iter()
                    .map(|p| match p {
                        Part::Text { text, size, weight, spacing, .. } => width_of(text, *size, *weight, *spacing, s),
                        Part::Key { text, size } => width_of(text, *size, Weight::Semibold, 0.0, s) + 2.0 * pad(*size),
                        Part::Mark(_) => mark(MARK),
                        Part::Gap(g) => g * s,
                    })
                    .collect();
                let total: f32 = widths.iter().sum::<f32>() + gap * s * parts.len().saturating_sub(1) as f32;
                let mut at = anchor(x * s, total, *align);
                for (part, w) in parts.iter().zip(&widths) {
                    match part {
                        Part::Text { text, size, weight, colour, spacing } => {
                            if let Some(m) = line(text, *size, *weight, *spacing, s) {
                                canvas.mask(at.round() as i32, (y * s - m.height as f32 / 2.0).round() as i32, &m, *colour);
                            }
                        }
                        Part::Key { text, size } => {
                            let half = (size * 0.85 * s).round();
                            let b = (at.round(), (y * s - half).round(), (at + w).round(), (y * s + half).round());
                            canvas.fill(b, 3.0 * s, super::theme::TRACK);
                            if let Some(m) = line(text, *size, Weight::Semibold, 0.0, s) {
                                canvas.mask((at + pad(*size)).round() as i32, (y * s - m.height as f32 / 2.0).round() as i32, &m, super::theme::TEXT);
                            }
                        }
                        Part::Mark(colour) => {
                            let (x, top) = (at.round(), (y * s - w / 2.0).round() + 1.0);
                            canvas.fill((x, top, x + w, top + w), 0.0, *colour);
                        }
                        Part::Gap(_) => {}
                    }
                    at += w + gap * s;
                }
            }
        }
    }
    Picture { width, height, pixels: canvas.pixels, alpha: canvas.alpha }
}

/// `scene` drawn at `s` pixels to a unit, as a PNG: the tests' snapshots.
pub fn snapshot(scene: &Scene, s: f32) -> Vec<u8> {
    png(&raster(scene, s, None))
}

/// A PNG of `picture` (stored, not compressed).
fn png(picture: &Picture) -> Vec<u8> {
    fn crc(bytes: &[u8]) -> u32 {
        let mut c = 0xFFFF_FFFFu32;
        for &b in bytes {
            c ^= u32::from(b);
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            }
        }
        !c
    }
    let chunk = |out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]| {
        out.extend((data.len() as u32).to_be_bytes());
        let mut body = kind.to_vec();
        body.extend(data);
        out.extend(&body);
        out.extend(crc(&body).to_be_bytes());
    };
    let mut raw = Vec::new();
    for row in picture.pixels.chunks(picture.width as usize) {
        raw.push(0);
        raw.extend(row.iter().flatten());
    }
    let mut z = vec![0x78, 0x01];
    let blocks = raw.chunks(65535).count();
    for (i, block) in raw.chunks(65535).enumerate() {
        z.push(u8::from(i + 1 == blocks));
        z.extend((block.len() as u16).to_le_bytes());
        z.extend((!(block.len() as u16)).to_le_bytes());
        z.extend(block);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in &raw {
        a = (a + u32::from(byte)) % 65521;
        b = (b + a) % 65521;
    }
    z.extend(((b << 16) | a).to_be_bytes());
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut header = picture.width.to_be_bytes().to_vec();
    header.extend(picture.height.to_be_bytes());
    header.extend([8, 2, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &header);
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scenes_scale_with_the_output_and_always_fit() {
        let scene = Scene::new(1240.0, 800.0);
        assert_eq!(middle_scale(&scene, 1920, 1080), 1.0);
        assert_eq!(middle_scale(&scene, 3840, 2160), 2.0);
        for (w, h) in [(1280, 720), (1280, 800), (640, 360), (3440, 1440)] {
            let s = middle_scale(&scene, w, h);
            assert!(scene.width * s <= w as f32 && scene.height * s <= h as f32, "{w}x{h}: {s}");
        }
    }

    #[test]
    fn the_logo_sprite_is_the_size_it_says_and_has_a_shape() {
        assert_eq!(LOGO_RGBA.len(), LOGO_SIDE * LOGO_SIDE * 4);
        assert!(logo_pixels().is_some());
        // The corners (outside the diamond) are clear; a good part of the
        // sprite is visible.
        let (_, corner) = sample_logo(LOGO_RGBA, 64, 64, 0, 0);
        assert!(corner < 0.05, "{corner}");
        let visible = LOGO_RGBA.chunks_exact(4).filter(|p| p[3] > 128).count();
        assert!(visible > LOGO_SIDE * LOGO_SIDE / 10, "{visible}");
    }

    #[test]
    fn sampling_never_reads_outside_the_sprite() {
        for (dw, dh) in [(4u32, 4u32), (56, 56), (127, 129), (128, 128), (300, 300)] {
            for (dx, dy) in [(0, 0), (dw - 1, dh - 1), (dw / 2, dh / 2)] {
                let (_, cover) = sample_logo(LOGO_RGBA, dw, dh, dx, dy);
                assert!((0.0..=1.0).contains(&cover));
            }
        }
        // A fully clear sprite covers nothing.
        let clear = vec![0u8; LOGO_SIDE * LOGO_SIDE * 4];
        assert_eq!(sample_logo(&clear, 32, 32, 5, 5).1, 0.0);
    }

    #[test]
    fn a_logo_changes_only_its_own_area() {
        let blank = raster(&Scene::new(100.0, 100.0), 1.0, None);
        let mut scene = Scene::new(100.0, 100.0);
        scene.logo(area(20.0, 20.0, 40.0, 40.0));
        let drawn = raster(&scene, 1.0, None);
        let mut changed = 0;
        for y in 0..100u32 {
            for x in 0..100u32 {
                let at = (y * 100 + x) as usize;
                if drawn.pixels[at] != blank.pixels[at] {
                    changed += 1;
                    assert!((20..60).contains(&x) && (20..60).contains(&y), "{x},{y}");
                }
            }
        }
        assert!(changed > 100, "{changed}");
        // Too small to read, or partly off the scene: no panic.
        let mut scene = Scene::new(100.0, 100.0);
        scene.logo(area(10.0, 10.0, 2.0, 2.0));
        scene.logo(area(90.0, 90.0, 40.0, 40.0));
        scene.logo(area(-30.0, -30.0, 40.0, 40.0));
        let _ = raster(&scene, 1.0, None);
    }

    #[test]
    fn rounded_rects_cut_their_corners_and_borders_stay_hollow() {
        let mut scene = Scene::new(40.0, 40.0);
        scene.rect(area(10.0, 10.0, 20.0, 20.0), 8.0, [255, 0, 0]);
        let p = raster(&scene, 1.0, None);
        let at = |p: &Picture, x: u32, y: u32| p.pixels[(y * p.width + x) as usize];
        assert_eq!(at(&p, 20, 20), [255, 0, 0]);
        assert_eq!(at(&p, 10, 10), super::super::theme::GROUND);
        let mut scene = Scene::new(40.0, 40.0);
        scene.border(area(10.0, 10.0, 20.0, 20.0), 0.0, 1.0, [255, 0, 0]);
        let p = raster(&scene, 1.0, None);
        assert_eq!(at(&p, 20, 10), [255, 0, 0]);
        assert_eq!(at(&p, 20, 20), super::super::theme::GROUND);
    }

    /// A hairline covers whole pixels at every scale: never a blurred one.
    #[test]
    fn hairlines_stay_sharp_at_any_scale() {
        for s in [0.5, 0.5625, 0.72, 0.75, 0.9375, 1.0, 1.333, 2.0] {
            let mut scene = Scene::new(40.0, 40.0);
            scene.rect(area(0.0, 13.0, 40.0, 1.0), 0.0, [255, 0, 0]);
            let p = raster(&scene, s, None);
            let reds: Vec<u8> = (0..p.height).map(|y| p.pixels[(y * p.width + 5) as usize][0]).filter(|&r| r > 20).collect();
            assert!(!reds.is_empty() && reds.iter().all(|&r| r == 255), "{s}: {reds:?}");
        }
    }

    /// The figures of every weight have one width, so a changing number does
    /// not push what is beside it.
    #[test]
    #[cfg(windows)]
    fn digits_have_one_width() {
        for weight in [Weight::Regular, Weight::Semibold, Weight::Bold, Weight::Display] {
            for px in [11.0, 14.0, 20.0, 50.0] {
                let widths: Vec<f32> = ('0'..='9').map(|d| width_of(&d.to_string().repeat(8), px, weight, 0.0, 1.0)).collect();
                assert!(widths.iter().all(|w| *w == widths[0]), "{weight:?} {px}: {widths:?}");
            }
        }
    }

    #[test]
    fn a_translucent_panel_keeps_its_text_opaque() {
        let mut scene = Scene::new(40.0, 40.0);
        scene.rect(area(0.0, 0.0, 40.0, 40.0), 0.0, super::super::theme::GROUND);
        scene.rect(area(10.0, 10.0, 10.0, 10.0), 0.0, super::super::theme::GREEN);
        let alpha = raster(&scene, 1.0, Some(80)).alpha.unwrap();
        assert_eq!((alpha[0], alpha[15 * 40 + 15]), (204, 255));
        assert!(raster(&scene, 1.0, None).alpha.is_none());
    }

    #[test]
    fn a_line_goes_through_its_points_and_nowhere_else() {
        let mut scene = Scene::new(40.0, 40.0);
        scene.line(vec![[5.0, 20.5], [20.0, 20.5], [35.0, 20.5]], 1.0, [255, 0, 0]);
        scene.line(vec![[-50.0, 5.0], [90.0, 5.0]], 1.0, [0, 255, 0]);
        scene.line(Vec::new(), 1.0, [0, 0, 255]);
        let p = raster(&scene, 1.0, None);
        let at = |x: u32, y: u32| p.pixels[(y * p.width + x) as usize];
        assert_eq!((at(20, 20), at(10, 20)), ([255, 0, 0], [255, 0, 0]), "a joint is as bright as the rest");
        assert_eq!(at(20, 24), super::super::theme::GROUND);
        assert_eq!(at(2, 20), super::super::theme::GROUND);
    }
}
