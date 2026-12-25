//! The loading card: what the player sees while the start prepares the
//! shaders, and the same count as a thin line once the game runs. A
//! [`Scene`], drawn anew only when the count changes. `pipeline::make` shows
//! it (`overlay::show_scene_at_top`); its count is already grouped there.

use super::neon;
use super::scene::{Align, Paint, Scene, Weight, area};

/// The release as the overlay writes it beside the wordmark.
pub const VERSION: &str = "3.1.1 DELUXE";

/// The least memory that made the start use fewer threads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Low {
    /// What Windows can still promise (`commit`).
    Commit,
    Ram,
}

/// What the card says.
#[derive(Debug, Clone, Copy)]
pub struct Progress<'a> {
    pub made: u64,
    pub of: u64,
    /// `made / of` as it is shown.
    pub count: &'a str,
    /// The start holds the player until it is done.
    pub hold: bool,
    /// Memory is short: which, and how many threads work at most.
    pub low: Option<(Low, usize)>,
}

fn tr(key: &str, en: &'static str) -> &'static str {
    bogdy_core::i18n::lookup(key).unwrap_or(en)
}

pub(super) fn low_line((which, threads): (Low, usize)) -> String {
    let what = match which {
        Low::Commit => tr("card.low_commit", "Little Windows memory left"),
        Low::Ram => tr("card.low_ram", "Little RAM left"),
    };
    if threads == 1 {
        format!("{what}: {}", tr("card.one_thread", "one thread at work"))
    } else {
        format!("{what}: {}", bogdy_core::i18n::format("card.threads", &[&threads]))
    }
}

/// A bar `share` full.
fn bar(s: &mut Scene, x: f32, y: f32, w: f32, h: f32, share: f32) {
    s.rect(area(x, y, w, h), h / 2.0, Paint::Solid(neon::LINE));
    let full = w * share.clamp(0.0, 1.0);
    if full >= h {
        s.rect(area(x, y, full, h), h / 2.0, Paint::Horizontal(neon::ACCENT_DEEP, neon::ACCENT));
    }
}

/// The ground, its frame, a light edge above and the red line below.
fn plate(width: f32, height: f32) -> Scene {
    let mut s = Scene::new(width, height);
    let all = area(0.0, 0.0, width, height);
    s.rect(all, 0.0, Paint::Vertical(neon::GROUND_TOP, neon::GROUND));
    s.border(all, 0.0, neon::LINE, 1.0);
    s.rect(area(1.0, 1.0, width - 2.0, 1.0), 0.0, Paint::Solid(neon::EDGE));
    s.rect(area(0.0, height - 2.0, width / 2.0, 2.0), 0.0, Paint::Horizontal(neon::GROUND, neon::ACCENT));
    s.rect(area(width / 2.0, height - 2.0, width / 2.0, 2.0), 0.0, Paint::Horizontal(neon::ACCENT, neon::GROUND));
    s
}

/// The card of `p`.
pub fn loading(p: Progress) -> Scene {
    let share = if p.of == 0 { 1.0 } else { (p.made as f64 / p.of as f64) as f32 };
    if !p.hold {
        let mut s = plate(560.0, if p.low.is_some() { 78.0 } else { 54.0 });
        s.text(18.0, 20.0, tr("card.compiling", "Compiling pipelines"), 17.0, Weight::Semibold, neon::TEXT, Align::Left);
        s.text(542.0, 20.0, p.count, 17.0, Weight::Semibold, neon::GOLD, Align::Right);
        bar(&mut s, 18.0, 37.0, 524.0, 5.0, share);
        if let Some(low) = p.low {
            s.text(18.0, 58.0, low_line(low), 14.0, Weight::Regular, neon::AMBER, Align::Left);
        }
        return s;
    }
    let mut s = plate(720.0, if p.low.is_some() { 262.0 } else { 232.0 });
    s.logo(area(26.0, 20.0, 84.0, 84.0));
    s.wordmark(130.0, 52.0, 34.0);
    s.text(131.0, 86.0, VERSION, 13.0, Weight::Semibold, neon::DIM, Align::Left);
    let (left, right) = (30.0, 690.0);
    s.text(left, 136.0, tr("card.preparing", "Preparing shaders..."), 20.0, Weight::Semibold, neon::IVORY, Align::Left);
    // Rounded down: 100% is every one.
    let percent = if p.of == 0 { 100 } else { p.made * 100 / p.of };
    s.text(right, 136.0, format!("{percent}%"), 24.0, Weight::Bold, neon::GOLD, Align::Right);
    bar(&mut s, left, 158.0, right - left, 8.0, share);
    s.text(left, 196.0, tr("card.hold", "The game starts once every one is ready."), 15.0, Weight::Regular, neon::DIM, Align::Left);
    s.text(right, 196.0, p.count, 15.0, Weight::Semibold, neon::TEXT, Align::Right);
    if let Some(low) = p.low {
        s.text(left, 226.0, low_line(low), 15.0, Weight::Regular, neon::AMBER, Align::Left);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(made: u64, hold: bool, low: Option<(Low, usize)>) -> Scene {
        loading(Progress { made, of: 48_210, count: "31.480 / 48.210", hold, low })
    }

    #[test]
    fn the_card_says_the_share_and_the_count() {
        let texts = at(48_209, true, None).texts();
        assert!(texts.contains("BOGDY VI") && texts.contains("3.1.1 DELUXE") && texts.contains("31.480 / 48.210"), "{texts}");
        assert!(texts.contains("99%") && !texts.contains("100%"), "not full until every one is made: {texts}");
        assert!(at(48_210, true, None).texts().contains("100%"));
        let none = loading(Progress { made: 0, of: 0, count: "0 / 0", hold: true, low: None });
        assert!(none.texts().contains("100%"));
    }

    #[test]
    fn short_memory_adds_its_line_to_either_card() {
        assert!(at(5, true, Some((Low::Ram, 1))).texts().ends_with("Little RAM left: one thread at work"));
        assert!(at(5, false, Some((Low::Commit, 3))).texts().ends_with("Little Windows memory left: up to 3 threads at work"));
    }

    /// The cards at three outputs, written to `BOGDY_UI_SNAPSHOT` in the
    /// language of `BOGDY_LANGUAGE`.
    #[test]
    fn snapshot_of_the_loading_card() {
        let Ok(dir) = std::env::var("BOGDY_UI_SNAPSHOT") else { return };
        bogdy_core::i18n::initialize(None);
        let language = bogdy_core::i18n::language();
        for (width, height) in [(1920, 1080), (2560, 1440), (3840, 2160)] {
            for (name, scene) in [
                ("carga", at(31_480, true, None)),
                ("carga-poca-ram", at(31_480, true, Some((Low::Ram, 2)))),
                ("carga-linea", at(31_480, false, None)),
            ] {
                let s = super::super::scene::middle_scale(&scene, width, height);
                let file = std::path::Path::new(&dir).join(format!("{name}-{language}-{height}p.png"));
                std::fs::write(file, super::super::scene::snapshot(&scene, s)).unwrap();
            }
        }
    }
}
