//! The start picture: the BOGDY VI emblem, a red bar and one line saying what
//! is happening, over the whole output, from the first picture the title
//! presents until its own first screen is there.
//!
//! The title presents an empty picture (one flat colour) for its first ten
//! seconds or so. What it presents is looked at before the start picture is
//! laid over it ([`copy`]'s probe): the first time it holds anything at all,
//! a prompt, a question, a video, the start picture is over for the rest of
//! the run ([`end`]) and its memory is let go. It takes no input, waits for
//! nothing and holds nothing up: it is drawn by a thread of its own, a
//! present copies what is ready. Whatever fails in it ends it.
//!
//! `BOGDY_SPLASH=0` (`start_picture = off`) leaves it out. Composition and
//! timing after PengVIn's splash (see NOTICE.md).

mod art;
mod copy;

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Mutex, MutexGuard};

use super::card::{Low, VERSION, low_line};
use super::scene::{self, Align, Paint, Part, Scene, Weight, area};
use super::{Picture, neon};

pub(super) use copy::record;

/// The switch, on unless turned off.
pub const SWITCH: &str = "BOGDY_SPLASH";

const GONE: u8 = 0;
const UP: u8 = 1;
/// One way only after [`arm`]. Without it (tools, tests) there is none.
static STATE: AtomicU8 = AtomicU8::new(GONE);

/// What the start is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    /// Nothing to count.
    Loading,
    /// Shaders are prepared: how many of how many, once that is known.
    Shaders { count: Option<(u64, u64)>, low: Option<(Low, usize)> },
}

static STAGE: Mutex<Stage> = Mutex::new(Stage::Loading);

fn stage() -> MutexGuard<'static, Stage> {
    STAGE.lock().unwrap_or_else(|e| e.into_inner())
}

fn turned_off(value: Option<&str>) -> bool {
    value.map(str::trim).is_some_and(|v| ["0", "off", "false", "no"].iter().any(|off| v.eq_ignore_ascii_case(off)))
}

/// The title is about to run: the start picture shows from its first present
/// on, unless it is turned off. After the settings file is read.
pub fn arm() {
    if turned_off(bogdy_core::switches::var(SWITCH).as_deref()) {
        tracing::info!("start picture: off (BOGDY_SPLASH / start_picture)");
        return;
    }
    STATE.store(UP, Ordering::Release);
}

/// Whether the start picture is still to be shown.
#[inline]
pub(crate) fn up() -> bool {
    STATE.load(Ordering::Acquire) == UP
}

/// The start picture is over, for good.
pub fn end(why: &str) {
    if STATE.swap(GONE, Ordering::AcqRel) == UP {
        let shown = copy::release();
        tracing::info!(why, pictures = shown, "start picture: over, its memory is let go");
    }
}

/// How the start's pipelines stand (`crate::pipeline`, four times a second):
/// `made` with `waiting` left, `listing` while they are still being listed.
pub(crate) fn pipelines(made: u64, waiting: u64, listing: bool, low: Option<(Low, usize)>) {
    if up() {
        let mut stage = stage();
        *stage = stage_of(*stage, made, waiting, listing, low);
    }
}

/// With every shader made the title is still loading, so that is what the
/// picture says until it goes: never that all is ready, never a full bar
/// that is taken back. A count begins with [`SHOWN_FROM`] waiting and is
/// kept to its end: the few made late are no reason to change the picture.
///
/// [`SHOWN_FROM`]: crate::pipeline::SHOWN_FROM
fn stage_of(last: Stage, made: u64, waiting: u64, listing: bool, low: Option<(Low, usize)>) -> Stage {
    let counting = matches!(last, Stage::Shaders { count: Some(_), .. });
    if listing {
        // The total grows by thousands meanwhile: no figure yet.
        Stage::Shaders { count: None, low }
    } else if waiting >= crate::pipeline::SHOWN_FROM || (counting && waiting > 0) {
        Stage::Shaders { count: Some((made, made + waiting)), low }
    } else {
        Stage::Loading
    }
}

/// The filled part of the bar, from and to, in fractions of it: the true
/// share where there is one, else a quarter that goes back and forth.
fn bar_part(stage: Stage, seconds: f32) -> (f32, f32) {
    match stage {
        Stage::Shaders { count: Some((made, of)), .. } => (0.0, (made as f64 / of.max(1) as f64).min(1.0) as f32),
        Stage::Loading | Stage::Shaders { count: None, .. } => {
            const PART: f32 = 0.25;
            const ROUND_S: f32 = 3.6;
            let from = (0.5 - 0.5 * (seconds / ROUND_S * std::f32::consts::TAU).cos()) * (1.0 - PART);
            (from, from + PART)
        }
    }
}

/// The line under the bar, and the one below it (little memory left).
fn lines(stage: Stage) -> (String, Option<String>) {
    let tr = bogdy_core::i18n::text;
    match stage {
        Stage::Loading => (tr("splash.loading").to_owned(), None),
        Stage::Shaders { count, low } => {
            let mut line = tr("splash.shaders").to_owned();
            if let Some((made, of)) = count {
                // Rounded down: 100% is every one.
                let percent = made * 100 / of.max(1);
                let grouped = crate::pipeline::grouped;
                line = format!("{line}  ·  {}", bogdy_core::i18n::format("splash.count", &[&grouped(made), &grouped(of), &percent]));
            }
            (line, low.map(low_line))
        }
    }
}

/// A rectangle of the output, in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Spot {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

/// Where everything stands on one output. PengVIn's layout: the art 803 of
/// 1080 rows tall and 74 below the top, the bar on its last rows and half as
/// wide, the version halfway between the bar and the bottom.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Layout {
    /// The art's top left corner and its height with the name's part.
    art: (f32, f32, f32),
    bar: Spot,
    /// The status lines' own picture, under the bar.
    line: Spot,
    /// The middle of the version's line.
    version: f32,
    /// Pixels to one of a 1080-row screen.
    scale: f32,
}

/// The art's canvas (emblem, name and the space for the bar), in its pixels.
const ART: (f32, f32) = (1914.0, 1606.0);

fn layout(width: u32, height: u32) -> Layout {
    let (w, h) = (width.max(1) as f32, height.max(1) as f32);
    let tall = (803.0 / 1080.0 * h).min(0.86 * w * ART.1 / ART.0);
    let scale = tall / 803.0;
    let wide = tall * ART.0 / ART.1;
    let top = (h - tall) * (74.0 / 277.0);
    let bar_y = top + tall - 9.0 * scale;
    let bar_h = (6.5 * scale).round().max(2.0);
    let bar_w = (wide * 0.5).round();
    // Never past the output, however narrow.
    let line_w = (1100.0 * scale).min(w).round();
    let line_y = (bar_y + 14.0 * scale).round();
    let spot = |x: f32, y: f32, w: f32, h: f32| Spot { x: x.round() as u32, y: y.round() as u32, w: w.max(1.0) as u32, h: h.max(1.0) as u32 };
    Layout {
        art: ((w - wide) / 2.0, top, tall),
        bar: spot((w - bar_w) / 2.0, bar_y - bar_h / 2.0, bar_w, bar_h),
        line: spot((w - line_w) / 2.0, line_y, line_w, (62.0 * scale).round()),
        version: if w >= h { (bar_y + h) / 2.0 + 14.0 * scale } else { 0.955 * h },
        scale,
    }
}

/// Everything but the bar and the status lines, the size of the output.
fn base(width: u32, height: u32) -> Option<Picture> {
    let at = layout(width, height);
    let s = at.scale;
    let middle = width as f32 / 2.0;
    let art = |row: f32| at.art.1 + at.art.2 * row / ART.1;
    let mut scene = Scene::new(width as f32, height as f32);
    // The red line under the name, where PengVIn's picture has it.
    let rule = (at.art.2 * ART.0 / ART.1 * 0.223, (3.0 * s).round().max(1.0));
    scene.rect(area(middle - rule.0 / 2.0, art(1330.0).round(), rule.0, rule.1), 0.0, Paint::Solid(neon::ACCENT));
    let spaced = |text: &str, size: f32, colour, spacing: f32| Part::Text {
        text: text.to_owned(),
        size: size * s,
        weight: Weight::Semibold,
        colour,
        spacing: spacing * s,
    };
    // Letter spacing follows the last letter too: half of it back.
    scene.flow(middle + 2.0 * s, art(1368.0), Align::Center, 0.0, vec![spaced(bogdy_core::i18n::text("splash.by"), 19.0, neon::TEXT, 4.0)]);
    scene.flow(middle + 2.5 * s, at.version, Align::Center, 0.0, vec![spaced(VERSION, 25.0, neon::DIM, 5.0)]);
    let mut picture = scene::raster(&scene, 1.0);
    let wide = at.art.2 * ART.0 / ART.1;
    let name_h = 62.0 * s;
    let emblem = art::emblem()?;
    let name = art::wordmark()?;
    let (ew, eh) = (emblem.width as f32, emblem.height as f32);
    let name_w = name_h * name.width as f32 / name.height as f32;
    emblem.lay(&mut picture, at.art.0, at.art.1, wide, wide * eh / ew);
    name.lay(&mut picture, middle - name_w / 2.0, art(1254.0) - name_h / 2.0, name_w, name_h);
    Some(picture)
}

/// The bar's two pictures, one above the other: empty, and full.
fn bar(at: &Layout) -> Picture {
    let Spot { w, h, .. } = at.bar;
    let mut pixels = vec![[46, 42, 47]; (w * h) as usize];
    pixels.resize(2 * (w * h) as usize, neon::ACCENT);
    Picture { width: w, height: 2 * h, pixels }
}

/// The status lines on the picture's ground.
fn line(at: &Layout, (first, second): &(String, Option<String>)) -> Picture {
    let s = at.scale;
    let (w, h) = (at.line.w as f32, at.line.h as f32);
    let mut scene = Scene::new(w, h);
    let mut put = |y: f32, text: &str, size: f32, colour| {
        // A line wider than its place gets smaller, never cut.
        let fits = (0..12)
            .map(|step| size * s * (1.0 - 0.05 * step as f32))
            .find(|&size| scene::width_of(text, size, Weight::Semibold, 0.0, 1.0) <= w)
            .unwrap_or(size * s * 0.45);
        scene.text(w / 2.0, y * s, text, fits, Weight::Semibold, colour, Align::Center);
    };
    put(17.0, first, 19.0, neon::TEXT);
    if let Some(second) = second {
        put(45.0, second, 15.0, neon::AMBER);
    }
    scene::raster(&scene, 1.0)
}

#[cfg(test)]
mod tests;
