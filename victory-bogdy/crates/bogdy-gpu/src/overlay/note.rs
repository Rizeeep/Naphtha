//! A line of text below the top's middle for [`SHOWN_FOR`]: what a hot key
//! just changed (`bogdy_hle`'s F5, F7 and F8), so that a key pressed by
//! accident says so. It takes no input and nothing waits for it.

use std::sync::Mutex;
use std::time::Duration;

use super::{Band, Content, Panel, Place, Row, Span, Tone, put, take_away};

/// How long a note stays.
const SHOWN_FOR: Duration = Duration::from_millis(2500);

/// The note's number: only the newest one's timer hides it. Held while a
/// note is shown or taken away.
static NEWEST: Mutex<u64> = Mutex::new(0);

fn panel(text: &str) -> Panel {
    Panel {
        columns: text.chars().count().min(usize::from(u16::MAX)) as u16,
        rows: vec![Row { band: Band::Plain, spans: vec![Span { column: 0, text: text.to_owned(), tone: Tone::Text }] }],
    }
}

/// The first row of a note `tall` rows high on an output of `height`: under
/// the pipelines' line, clear of the subtitles and the map.
pub(super) fn row(height: u32, tall: u32) -> u32 {
    (height / 7).min(height.saturating_sub(tall))
}

/// Shows `text` from the next present on, in place of the note before it.
pub fn show(text: &str) {
    let mut newest = NEWEST.lock().unwrap_or_else(|e| e.into_inner());
    *newest += 1;
    let mine = *newest;
    put(Place::Note, Content::Grid(std::sync::Arc::new(panel(text))));
    let timer = std::thread::Builder::new().name("bogdy-note".into()).spawn(move || {
        std::thread::sleep(SHOWN_FOR);
        let newest = NEWEST.lock().unwrap_or_else(|e| e.into_inner());
        if *newest == mine {
            take_away(Place::Note);
        }
    });
    if timer.is_err() {
        // Nothing would take it away.
        take_away(Place::Note);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_is_as_wide_as_its_text_and_stays_on_the_output() {
        let p = panel("C\u{e1}mara: autom\u{e1}tica (F8)");
        assert_eq!((p.columns, p.rows.len()), (23, 1));
        assert_eq!(row(1080, 60), 154);
        assert_eq!(row(40, 38), 2);
    }

    #[test]
    fn only_the_newest_notes_timer_hides_it() {
        let shown = || super::super::SLOTS[Place::Note as usize].shown.load(std::sync::atomic::Ordering::Acquire);
        show("one");
        std::thread::sleep(SHOWN_FOR / 2);
        show("two");
        std::thread::sleep(SHOWN_FOR * 3 / 4);
        assert!(shown(), "the first note's timer hid the second");
        std::thread::sleep(SHOWN_FOR / 2);
        assert!(!shown());
    }
}
