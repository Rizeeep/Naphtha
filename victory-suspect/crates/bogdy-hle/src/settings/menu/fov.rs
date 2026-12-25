//! The Picture page's first-person slider. Preview changes through the
//! camera's live value, saving only on confirmation or mouse release.

use super::{BACK, CONFIRM, DOWN, LEFT, RIGHT, State, UP, change, pick};
use crate::settings::ours;

pub(super) struct Slider {
    pub(super) row: usize,
    /// Which of the shown rows it is.
    pub(super) slot: usize,
    option: usize,
    dragging: bool,
}

impl Slider {
    pub(super) fn new(row: usize, option: usize) -> Self {
        Self {
            row,
            slot: 0,
            option,
            dragging: false,
        }
    }
}

fn preview(s: &mut State, o: usize, index: usize) {
    let def = s.opts[o].def;
    s.menu.edit = Some(index);
    ours(def, pick(index).map(|i| def.choices[i].value));
}

pub(super) fn cancel(s: &mut State) {
    if let Some(slider) = &mut s.menu.slider
        && s.menu.edit.take().is_some()
    {
        slider.dragging = false;
        let opt = &s.opts[slider.option];
        ours(opt.def, opt.written());
    }
}

pub(super) fn adjust(s: &mut State, o: usize, index: usize, act: u32) {
    if act & BACK != 0 {
        cancel(s);
    } else if act & CONFIRM != 0 {
        s.menu.edit = None;
        if let Some(slider) = &mut s.menu.slider {
            slider.dragging = false;
        }
        change(s, o, pick(index));
    } else if act & DOWN != 0 {
        preview(s, o, 0);
    } else if act & LEFT != 0 {
        preview(s, o, index.saturating_sub(1));
    } else if act & (RIGHT | UP) != 0 {
        preview(s, o, (index + 1).min(s.opts[o].def.choices.len()));
    }
}

/// The mouse on the slider: `Some` (whether to draw again) while it has
/// the button, from a press on the track or its reset to the release.
pub(super) fn mouse(s: &mut State, [x, y]: [f32; 2], down: bool, held: bool) -> Option<bool> {
    let slider = s.menu.slider.as_ref()?;
    if !slider.dragging {
        let l = s.menu.layout();
        let on_row = (y - l.row_middle(slider.slot)).abs() <= 20.0;
        let target = (l.track[0] - 8.0..=l.track[1] + 8.0).contains(&x) || (l.reset[0]..l.reset[1]).contains(&x);
        // A press that predates the menu cannot start a drag.
        if !(down && !held && on_row && target) {
            return None;
        }
    }
    Some(drag(s, x, down))
}

fn drag(s: &mut State, x: f32, down: bool) -> bool {
    let l = s.menu.layout();
    let Some(slider) = &mut s.menu.slider else {
        return false;
    };
    let o = slider.option;
    let [start, end] = l.track;
    let reset = (l.reset[0]..l.reset[1]).contains(&x);
    if !slider.dragging && !reset && !(start - 8.0..=end + 8.0).contains(&x) {
        return false;
    }
    s.menu.cursor[s.menu.page] = slider.row;
    s.menu.bar = None;
    s.menu.note = None;
    if !slider.dragging && reset {
        preview(s, o, 0);
        adjust(s, o, 0, CONFIRM);
        return true;
    }
    let last = s.opts[o].def.choices.len();
    let fraction = ((x - start) / (end - start)).clamp(0.0, 1.0);
    let index = (fraction * last as f32).round() as usize;
    let changed = s.menu.edit != Some(index) || !slider.dragging;
    slider.dragging = down;
    if changed {
        preview(s, o, index);
    }
    if !down {
        adjust(s, o, index, CONFIRM);
    }
    changed || !down
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::menu::view::WIDE;
    use crate::settings::menu::{Menu, act_on, close, show};
    use crate::settings::{Opt, file, first_person_fov, parse};
    use bogdy_game::settings::{SETTINGS, Target};

    const TRACK_START: f32 = WIDE.track[0];
    const TRACK_END: f32 = WIDE.track[1];
    const RESET_START: f32 = WIDE.reset[0];

    #[test]
    fn fov_previews_cancel_save_and_reset_without_changing_camera_mode() {
        let def = SETTINGS
            .iter()
            .find(|d| d.target == Target::FirstPersonFov)
            .unwrap();
        let path = std::env::temp_dir().join(format!("bogdy-fov-menu-{}.ini", std::process::id()));
        let text = "[picture]\nfirst_person = off\n; preserve this\nfirst_person_fov = 91\n";
        let saved = parse(def, "91").unwrap();
        let mut s = State {
            path: path.clone(),
            file: file::File::parse(text),
            opts: vec![Opt {
                def,
                wanted: saved,
                running: saved,
                queued: None,
                title: None,
                env: None,
                suggested: None,
            }],
            menu: Menu {
                open: true,
                page: 6,
                ..Menu::default()
            },
            manager: None,
            live: false,
            applied: false,
        };
        ours(def, s.opts[0].written());
        assert_eq!(first_person_fov(), Some(91.0));
        show(&mut s);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            std::fs::write(&path, text).unwrap();
            let lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
            act_on(&mut s, CONFIRM);
            act_on(&mut s, RIGHT);
            assert_eq!(first_person_fov(), Some(92.0));
            act_on(&mut s, CONFIRM);
            assert!(s.menu.note.as_deref().unwrap().contains("Could not save"));
            assert_eq!(s.opts[0].wanted, saved);
            assert_eq!(s.opts[0].running, saved);
            assert_eq!(first_person_fov(), Some(91.0));
            assert_eq!(s.file.text(), text);
            drop(lock);
            assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
            act_on(&mut s, CONFIRM);
            act_on(&mut s, RIGHT);
            act_on(&mut s, CONFIRM);
            assert_eq!(first_person_fov(), Some(92.0));
            assert_eq!(std::fs::read_to_string(&path).unwrap(), text.replace("91", "92"));
            act_on(&mut s, CONFIRM);
            act_on(&mut s, LEFT);
            act_on(&mut s, CONFIRM);
            assert_eq!(first_person_fov(), Some(91.0));
        }
        act_on(&mut s, CONFIRM);
        act_on(&mut s, RIGHT);
        assert_eq!(first_person_fov(), Some(92.0));
        assert_eq!(s.file.text(), text);
        act_on(&mut s, BACK);
        assert_eq!(first_person_fov(), Some(91.0));
        act_on(&mut s, CONFIRM);
        act_on(&mut s, DOWN);
        assert_eq!(first_person_fov(), None);
        close(&mut s);
        assert_eq!(first_person_fov(), Some(91.0));
        assert!(mouse(&mut s, [TRACK_START, WIDE.row_middle(0)], true, false).is_none());
        assert!(!drag(&mut s, TRACK_START, true));
        assert_eq!(s.file.text(), text);

        s.menu.open = true;
        show(&mut s);
        assert!(!drag(&mut s, 300.0, true));
        assert!(drag(&mut s, TRACK_START, true));
        assert_eq!(first_person_fov(), None);
        for (i, choice) in def.choices.iter().enumerate() {
            let fraction = (i + 1) as f32 / def.choices.len() as f32;
            let column = TRACK_START + (TRACK_END - TRACK_START) * fraction;
            assert!(drag(&mut s, column, true));
            assert_eq!(first_person_fov(), Some(choice.value as f32));
        }
        assert_eq!(s.file.text(), text);
        assert!(drag(&mut s, TRACK_END + 100.0, false));
        assert_eq!(first_person_fov(), Some(120.0));
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            text.replace("91", "120")
        );

        act_on(&mut s, CONFIRM);
        act_on(&mut s, RIGHT);
        assert_eq!(first_person_fov(), Some(120.0));
        act_on(&mut s, DOWN);
        act_on(&mut s, CONFIRM);
        assert_eq!(first_person_fov(), None);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            text.replace("91", "default")
        );
        act_on(&mut s, CONFIRM);
        act_on(&mut s, RIGHT);
        act_on(&mut s, CONFIRM);
        assert_eq!(first_person_fov(), Some(70.0));
        assert!(drag(&mut s, RESET_START + 1.0, true));
        assert_eq!(first_person_fov(), None);
        assert_eq!(s.opts[0].running, None);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            text.replace("91", "default")
        );
        close(&mut s);
        std::fs::remove_file(path).unwrap();
    }
}
