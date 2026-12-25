//! What the menu's choices become: staged first, then applied together in one
//! write of the file, discarded or undone; and the questions asked on the way
//! (a restart, leaving with changes, keeping a change of the screen).

use std::time::{Duration, Instant};

use bogdy_game::settings::{Page, Switch, Target, When};

use super::view::{Action, DialogView};
use super::{BACK, CONFIRM, DOWN, LEFT, NEXT_PAGE, PREV_PAGE, QUEUED, RIGHT, State, TOGGLE, UP};
use super::{category, close_with, effective, label, locked, mnk, on_page, row_count, say, step_page, tr, words};
use crate::settings::{self, Pick, profiles, save_lines};

/// How long a change of the screen waits for the player to keep it.
pub(super) const KEEP_WITHIN: Duration = Duration::from_secs(15);

/// The rows that can leave the player without a picture.
fn of_the_screen(key: &str) -> bool {
    matches!(key, "display_mode" | "hdr" | "vsync" | "resolution" | "ultrawide")
}

// ---- Staging -------------------------------------------------------------------

/// The value option `o` shows: the staged one, else the file's.
pub(super) fn chosen(s: &State, o: usize) -> Pick {
    s.menu.draft.iter().find(|d| d.0 == o).map_or(s.opts[o].wanted, |d| d.1)
}

pub(super) fn staged(s: &State, o: usize) -> bool {
    s.menu.draft.iter().any(|d| d.0 == o)
}

fn put(list: &mut Vec<(usize, Pick)>, o: usize, to: Pick) {
    match list.iter_mut().find(|d| d.0 == o) {
        Some(d) => d.1 = to,
        None => list.push((o, to)),
    }
}

/// Stages `to` for option `o`; the value the file has already: nothing is
/// staged for it. A picture mode brings the options it sets.
pub(super) fn stage(s: &mut State, o: usize, to: Pick) {
    if locked(&s.opts[o]) {
        return;
    }
    if let Some(used_by) = key_taken(s, o, to) {
        s.menu.note = Some(say("menu.note.key_taken", &[&used_by]));
        return;
    }
    put(&mut s.menu.draft, o, to);
    if s.opts[o].def.target == Target::PictureMode
        && s.opts[o].wanted != to
        && let Some(mode) = to
    {
        for (o, pick) in settings::picture_mode_picks(&s.opts, mode) {
            put(&mut s.menu.draft, o, pick);
        }
    }
    let opts = &s.opts;
    s.menu.draft.retain(|&(o, to)| opts[o].wanted != to);
}

/// Who has the key `to` gives the menu or the monitor already; `None` for
/// any other option and for a free key.
fn key_taken(s: &State, o: usize, to: Pick) -> Option<String> {
    let key = |o: usize, pick: Pick| {
        let def = s.opts[o].def;
        pick.map(|i| def.choices[i].text).or(def.target.layer_default()).unwrap_or_default()
    };
    let other = match s.opts[o].def.target {
        Target::Switch(Switch::MenuKey) => Switch::MonitorKey,
        Target::Switch(Switch::MonitorKey) => Switch::MenuKey,
        _ => return None,
    };
    let wished = key(o, to);
    if let Some(i) = s.opts.iter().position(|x| x.def.target == Target::Switch(other))
        && key(i, chosen(s, i)).eq_ignore_ascii_case(wished)
    {
        return Some(label(s.opts[i].def).to_owned());
    }
    let same = |text: &str| text.split([',', '/']).any(|k| k.trim().eq_ignore_ascii_case(wished));
    mnk::CONTROLS.iter().find(|c| same(&mnk::format_binding(c.key))).map(|c| super::control_text(c).0.to_owned())
}

/// Stages every pick of `picks` that differs; how many are staged then.
pub(super) fn stage_all(s: &mut State, picks: &[(usize, Pick)]) -> usize {
    for &(o, to) in picks {
        stage(s, o, to);
    }
    s.menu.draft.len()
}

// ---- Applying -------------------------------------------------------------------

/// The option's value becomes `to` at once: the keys that work while playing,
/// the field of view's slider.
pub(super) fn change(s: &mut State, o: usize, to: Pick) {
    commit(s, &[(o, to)]);
}

/// Writes `changes` to the file, all of them or none, and gives each to the
/// title or the layer at once or at the next start. `false`: not saved, and
/// nothing is in force of them.
pub(super) fn commit(s: &mut State, changes: &[(usize, Pick)]) -> bool {
    // A picture mode sets its options; one chosen by hand with it wins.
    let mode = changes.iter().find(|&&(o, to)| s.opts[o].def.target == Target::PictureMode && s.opts[o].wanted != to);
    let of_mode = mode.and_then(|m| m.1).map(|m| settings::picture_mode_picks(&s.opts, m)).unwrap_or_default();
    let mut all: Vec<(usize, Pick)> = Vec::new();
    for &(o, to) in changes.iter().chain(&of_mode) {
        if !all.iter().any(|a| a.0 == o) {
            all.push((o, to));
        }
    }
    all.retain(|&(o, to)| s.opts[o].wanted != to);
    if all.is_empty() {
        return true;
    }

    let size = |list: &[(usize, Pick)]| list.iter().find(|c| matches!(s.opts[c.0].def.target, Target::OutputSize { .. })).copied();
    // A size is the player's own unless the mode brought it.
    let by_hand = match size(changes) {
        Some((o, to)) => Some(to.is_some() && size(&of_mode) != Some((o, to))),
        None => (!of_mode.is_empty()).then_some(false),
    };
    let launcher_mode = std::env::var("VICTORY_PICTURE_MODE").ok().filter(|m| !m.trim().is_empty());
    let mut lines: Vec<(&str, &str, Page)> = all
        .iter()
        .map(|&(o, to)| {
            let def = s.opts[o].def;
            (def.key, to.map_or("default", |i| def.choices[i].text), def.page)
        })
        .collect();
    if let Some(by_hand) = by_hand {
        let mode = if by_hand { launcher_mode.as_deref().map_or("f10", str::trim) } else { "none" };
        lines.push((bogdy_game::settings::RESOLUTION_PICKED_KEY, mode, Page::Picture));
    }
    let passed = settings::passed_note(&s.file, &s.menu.asked, &lines);
    if let Some(note) = &passed {
        lines.push((bogdy_game::settings::LAUNCHER_PASSED_KEY, note, Page::Picture));
    }
    if let Err(e) = save_lines(&s.path, &mut s.file, &lines) {
        // The field of view was shown before it was confirmed. Nothing else
        // is in force until the file has it, so it can be tried again.
        for &(o, _) in &all {
            if s.opts[o].def.target == Target::FirstPersonFov {
                settings::ours(s.opts[o].def, s.opts[o].written());
            }
        }
        s.menu.note = Some(say("menu.note.not_saved", &[]));
        tracing::warn!(path = %s.path.display(), %e, "settings: menu choice not saved");
        return false;
    }
    s.menu.stable.restart();

    for (o, to) in all {
        let effective = effective(s, o, to);
        let opt = &mut s.opts[o];
        let (was, def) = (opt.text(opt.wanted), opt.def);
        opt.wanted = to;
        let when = match effective {
            w @ (When::Now | When::Reset) if !def.target.in_block() => {
                opt.running = to;
                settings::ours(def, opt.written());
                if w == When::Now { "at once, by the layer" } else { "at the title's frame reset, which the layer asks for" }
                    .to_owned()
            }
            w @ (When::Now | When::Reset) => {
                opt.queued = Some(to);
                QUEUED.store(true, std::sync::atomic::Ordering::Release);
                if w == When::Now { "at once" } else { "at once, by the title's frame reset" }.to_owned()
            }
            When::Start(why) => format!("at the next start ({why})"),
        };
        println!("settings       menu: {} {was} -> {}, {when}; written to {}", def.key, opt.text(to), s.path.display());
        // Its console is the launch script's, at the next start; the status
        // reads the switch at once.
        if def.target == Target::PictureMode {
            settings::ours(def, to.map(|i| def.choices[i].value));
        }
    }
    true
}

/// The staged rows that wait for the next start.
fn for_the_next_start(s: &State) -> Vec<usize> {
    s.menu.draft.iter().filter(|&&(o, to)| matches!(effective(s, o, to), When::Start(_))).map(|d| d.0).collect()
}

/// "Apply": asks first where something waits for the next start.
pub(super) fn request_apply(s: &mut State) {
    if s.menu.draft.is_empty() {
        s.menu.note = Some(say("menu.note.nothing_staged", &[]));
    } else if for_the_next_start(s).is_empty() {
        apply_now(s);
    } else {
        s.menu.dialog = Some(Dialog { ask: Ask::Restart, at: 0 });
    }
}

/// Applies what is staged; a live change of the screen is then to be kept
/// within [`KEEP_WITHIN`].
fn apply_now(s: &mut State) {
    let draft = std::mem::take(&mut s.menu.draft);
    let before: Vec<(usize, Pick)> = draft.iter().map(|&(o, _)| (o, s.opts[o].wanted)).collect();
    let live_screen: Vec<(usize, Pick)> = draft
        .iter()
        .filter(|&&(o, to)| of_the_screen(s.opts[o].def.key) && !matches!(effective(s, o, to), When::Start(_)))
        .map(|&(o, _)| (o, s.opts[o].wanted))
        .collect();
    if !commit(s, &draft) {
        s.menu.draft = draft;
        return;
    }
    s.menu.note = Some(say("menu.note.applied", &[&before.len()]));
    s.menu.undo = before;
    if !live_screen.is_empty() {
        s.menu.dialog = Some(Dialog { ask: Ask::Keep { until: Instant::now() + KEEP_WITHIN, back: live_screen }, at: 0 });
    }
}

// ---- The actions under the rows -----------------------------------------------

const ACTIONS: usize = 4;

pub(super) fn actions(s: &State) -> Vec<Action> {
    let draft = !s.menu.draft.is_empty();
    let undo = !draft && !s.menu.undo.is_empty();
    let action = |text, usable, main| Action { text, usable, main };
    vec![
        action(tr("menu.action.apply", "Apply"), draft, true),
        if undo {
            action(tr("menu.action.undo", "Undo last"), true, false)
        } else {
            action(tr("menu.action.discard", "Discard"), draft, false)
        },
        action(tr("menu.action.reset", "Reset"), true, false),
        action(tr("menu.action.stable", "Last stable"), s.menu.has_stable, false),
    ]
}

pub(super) fn act(s: &mut State, i: usize) {
    s.menu.note = None;
    match i {
        0 => request_apply(s),
        1 if !s.menu.draft.is_empty() => {
            s.menu.draft.clear();
            s.menu.note = Some(say("menu.note.discarded", &[]));
        }
        1 if !s.menu.undo.is_empty() => {
            let undo = std::mem::take(&mut s.menu.undo);
            if commit(s, &undo) {
                s.menu.note = Some(say("menu.note.undone", &[&undo.len()]));
            } else {
                s.menu.undo = undo;
            }
        }
        1 => s.menu.note = Some(say("menu.note.nothing_staged", &[])),
        2 => s.menu.dialog = Some(Dialog { ask: Ask::Reset, at: 0 }),
        _ => match profiles::picks(&s.opts, &profiles::stable_path(&s.path)) {
            Some(picks) => {
                s.menu.draft.clear();
                let n = stage_all(s, &picks);
                s.menu.note = Some(if n == 0 { say("menu.note.stable_same", &[]) } else { say("menu.note.staged", &[&n]) });
            }
            None => s.menu.note = Some(say("menu.note.no_stable", &[])),
        },
    }
}

/// Action `bar` has the focus.
pub(super) fn act_on_bar(s: &mut State, bar: usize, held: u32) {
    if held & LEFT != 0 {
        s.menu.bar = Some((bar + ACTIONS - 1) % ACTIONS);
    } else if held & RIGHT != 0 {
        s.menu.bar = Some((bar + 1) % ACTIONS);
    } else if held & (UP | DOWN) != 0 {
        s.menu.bar = None;
        let page = s.menu.page;
        s.menu.cursor[page] = if held & UP != 0 { row_count(s, page).saturating_sub(1) } else { 0 };
    } else if held & (PREV_PAGE | NEXT_PAGE) != 0 {
        s.menu.bar = None;
        s.menu.page = step_page(s, held & NEXT_PAGE != 0);
    } else if held & CONFIRM != 0 {
        act(s, bar);
    } else if held & BACK != 0 {
        s.menu.bar = None;
    }
}

// ---- The questions ---------------------------------------------------------------

#[derive(Debug)]
pub(super) enum Ask {
    /// Some staged changes wait for the next start.
    Restart,
    /// The menu is being closed with staged changes.
    Leave,
    /// A change of the screen is in force; it goes back at `until`.
    Keep { until: Instant, back: Vec<(usize, Pick)> },
    Reset,
}

#[derive(Debug)]
pub(super) struct Dialog {
    pub(super) ask: Ask,
    /// The button with the focus.
    pub(super) at: usize,
}

impl Ask {
    fn buttons(&self) -> Vec<&'static str> {
        match self {
            Ask::Restart => vec![tr("menu.ask.save", "Save for the next start"), tr("menu.ask.back", "Go back")],
            Ask::Leave => vec![
                tr("menu.ask.apply_close", "Apply and close"),
                tr("menu.ask.discard_close", "Discard and close"),
                tr("menu.ask.go_on", "Keep editing"),
            ],
            Ask::Keep { .. } => vec![tr("menu.ask.keep", "Keep it"), tr("menu.ask.revert", "Put it back")],
            Ask::Reset => vec![
                tr("menu.ask.reset_page", "This category"),
                tr("menu.ask.reset_all", "Everything"),
                tr("menu.ask.back", "Go back"),
            ],
        }
    }

    /// The button that Escape and B press.
    fn way_out(&self) -> usize {
        match self {
            Ask::Restart | Ask::Keep { .. } => 1,
            Ask::Leave | Ask::Reset => 2,
        }
    }
}

/// How many buttons the question has, 0 without one.
pub(super) fn buttons(s: &State) -> usize {
    s.menu.dialog.as_ref().map_or(0, |d| d.ask.buttons().len())
}

pub(super) fn dialog_view(s: &State) -> Option<DialogView> {
    let d = s.menu.dialog.as_ref()?;
    let (title, about) = match &d.ask {
        Ask::Restart => {
            let rows = for_the_next_start(s);
            let names: Vec<&str> = rows.iter().take(5).map(|&o| label(s.opts[o].def)).collect();
            let more = if rows.len() > names.len() { "..." } else { "" };
            (say("menu.ask.restart", &[&rows.len()]), say("menu.ask.restart.about", &[&format!("{}{more}", names.join(", "))]))
        }
        Ask::Leave => (say("menu.ask.leave", &[&s.menu.draft.len()]), say("menu.ask.leave.about", &[])),
        Ask::Keep { until, .. } => {
            let left = until.saturating_duration_since(Instant::now()).as_secs_f32().ceil() as u32;
            (say("menu.ask.keep_title", &[]), say("menu.ask.keep.about", &[&left]))
        }
        Ask::Reset => (say("menu.ask.reset", &[]), say("menu.ask.reset.about", &[])),
    };
    Some(DialogView { title, about, buttons: d.ask.buttons(), at: d.at })
}

pub(super) fn act_on_dialog(s: &mut State, held: u32) {
    let Some(d) = &mut s.menu.dialog else { return };
    let n = d.ask.buttons().len();
    if held & (LEFT | UP) != 0 {
        d.at = (d.at + n - 1) % n;
    } else if held & (RIGHT | DOWN) != 0 {
        d.at = (d.at + 1) % n;
    } else if held & CONFIRM != 0 {
        let at = d.at;
        press(s, at);
    } else if held & BACK != 0 {
        let out = d.ask.way_out();
        press(s, out);
    }
}

/// Button `i` of the question.
pub(super) fn press(s: &mut State, i: usize) {
    let Some(d) = s.menu.dialog.take() else { return };
    match (d.ask, i) {
        (Ask::Restart, 0) => apply_now(s),
        (Ask::Leave, 0) => {
            apply_now(s);
            // Not saved, or a change of the screen to keep: the menu stays.
            if s.menu.draft.is_empty() && s.menu.dialog.is_none() {
                close_with(s, CONFIRM);
            }
        }
        (Ask::Leave, 1) => close_with(s, CONFIRM),
        (Ask::Keep { .. }, 0) => s.menu.note = Some(say("menu.note.kept", &[])),
        (Ask::Keep { back, .. }, _) => put_back(s, &back),
        (Ask::Reset, 0) if s.menu.page == super::CONTROLS_PAGE => super::reset_controls(s),
        (Ask::Reset, 0 | 1) => {
            let rows: Vec<(usize, Pick)> = if i == 0 {
                on_page(s, s.menu.page).into_iter().map(|o| (o, None)).collect()
            } else {
                (0..s.opts.len())
                    .filter(|&o| s.opts[o].def.in_menu() && on_page(s, category(s.opts[o].def)).contains(&o))
                    .map(|o| (o, None))
                    .collect()
            };
            let n = stage_all(s, &rows);
            s.menu.note = Some(if n == 0 { say("menu.note.already_default", &[]) } else { say("menu.note.staged", &[&n]) });
        }
        _ => {}
    }
}

fn put_back(s: &mut State, back: &[(usize, Pick)]) {
    if commit(s, back) {
        s.menu.undo.retain(|u| !back.iter().any(|b| b.0 == u.0));
        s.menu.note = Some(say("menu.note.reverted", &[]));
    }
}

/// At each poll: a change of the screen nobody kept goes back. `true` if it did.
pub(super) fn tick(s: &mut State, now: Instant) -> bool {
    let over = matches!(&s.menu.dialog, Some(Dialog { ask: Ask::Keep { until, .. }, .. }) if now >= *until);
    if over {
        press(s, 1);
    }
    over
}

/// The menu's key, or Escape with nothing else to leave: closes, unless
/// something staged would be lost unsaid. The key again at that question
/// closes without it.
pub(super) fn leave(s: &mut State, sources: u32) {
    match s.menu.dialog.take().map(|d| d.ask) {
        Some(Ask::Leave) if sources == TOGGLE => return close_with(s, sources),
        Some(Ask::Keep { back, .. }) => put_back(s, &back),
        _ => {}
    }
    if s.menu.draft.is_empty() {
        close_with(s, sources);
    } else {
        super::fov::cancel(s);
        s.menu.edit = None;
        s.menu.rebind = None;
        mnk::set_capturing_rebind(false);
        s.menu.dialog = Some(Dialog { ask: Ask::Leave, at: 0 });
    }
}

// ---- What the file's value is --------------------------------------------------

/// Who chose the value in force after the next start.
pub(super) fn chosen_by(s: &State, o: usize) -> &'static str {
    let opt = &s.opts[o];
    match opt.wanted {
        _ if opt.env.is_some() => tr("menu.by.launcher", "the launcher"),
        Some(_) => {
            let said = s.file.entries().filter(|e| e.key == opt.def.key).last().and_then(|e| settings::parse(opt.def, e.value)).flatten();
            if said == opt.wanted { tr("menu.by.you", "you") } else { tr("menu.by.launcher_start", "the launcher, this start") }
        }
        None if opt.suggested.is_some() => tr("menu.by.launcher", "the launcher"),
        None => tr("menu.by.auto", "automatic"),
    }
}

/// `text` as a row shows it: the value alone, without who gave it.
pub(super) fn bare(text: &str) -> String {
    let value = match text.strip_suffix(')').and_then(|t| t.split_once(" (")) {
        Some(("default" | "title" | "launcher", value)) => words(value),
        _ => words(text),
    };
    let mut rest = value.chars();
    rest.next().map(|first| first.to_uppercase().chain(rest).collect()).unwrap_or_default()
}
