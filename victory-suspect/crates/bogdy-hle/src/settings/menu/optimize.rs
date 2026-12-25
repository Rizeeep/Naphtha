//! VIctory Adaptive Graphics in the menu: the recommendations of
//! `bogdy_game::adaptive` for this PC, beside the player's own profiles. Every
//! row says what it is now and what it would be; choosing one only stages it,
//! and the player applies.

use std::sync::{Mutex, MutexGuard};

use bogdy_game::adaptive::{self, Machine, PREFERENCES, Plan, Tier};
use bogdy_gpu::hardware::Hardware;
use bogdy_gpu::overlay::theme;

use super::draft::{chosen, stage, stage_all, staged};
use super::view::{Control, Help, RowView, View};
use super::{CONFIRM, LEFT, OPTIMIZE_PAGE, RIGHT, State, about, frame, label, locked, output_for, say, shown_value, tr};
use crate::settings::{Opt, Pick, profiles};

/// Balanced, where the player has not looked at another.
const FIRST: usize = 2;

/// This PC, asked by a thread of its own (the first time loads the driver's
/// library); the output size is added when it is used.
static MACHINE: Mutex<Option<Hardware>> = Mutex::new(None);

fn machine() -> MutexGuard<'static, Option<Hardware>> {
    MACHINE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Asks the hardware again, as the menu opens (the budget and the battery change).
pub(super) fn look_at_the_pc() {
    if cfg!(test) {
        return;
    }
    let asked = std::thread::Builder::new().name("suspect-hardware".into()).spawn(|| {
        let now = bogdy_gpu::hardware::now();
        *machine() = Some(now);
    });
    if let Err(e) = asked {
        tracing::warn!(%e, "menu: the hardware is not asked");
    }
}

#[cfg(test)]
pub(super) fn pretend(pc: Hardware) {
    *machine() = Some(pc);
}

fn plan(s: &State, preference: usize) -> Option<Plan> {
    let (width, height) = output_for(s);
    let pc = {
        let guard = machine();
        let pc = guard.as_ref().filter(|pc| pc.nvidia)?;
        Machine {
            gpu: pc.gpu.clone(),
            nvidia: pc.nvidia,
            vram_mb: pc.vram >> 20,
            budget_mb: pc.budget.unwrap_or(0) >> 20,
            laptop: pc.laptop,
            on_battery: pc.on_battery,
            threads: pc.threads,
            width,
            height,
        }
    };
    Some(adaptive::plan(&pc, PREFERENCES[preference]))
}

/// One value a profile would give.
struct Item {
    o: usize,
    to: Pick,
    why: Option<adaptive::Why>,
}

/// The word an option stands at with `pick`: the choice's, else the
/// launcher's suggestion or the layer's own default.
fn word(opt: &Opt, pick: Pick) -> Option<&str> {
    pick.map(|i| opt.def.choices[i].text)
        .or_else(|| opt.suggested.as_ref().map(|s| s.0.as_str()))
        .or(opt.def.target.layer_default())
}

/// What `profile` would give; `None` without this PC's figures, or a profile
/// of the player's that is not saved yet.
fn items(s: &State, profile: usize) -> Option<Vec<Item>> {
    let free = |o: usize| !locked(&s.opts[o]) && s.opts[o].def.in_menu();
    if profile < PREFERENCES.len() {
        let item = |a: &adaptive::Advice| {
            let o = s.opts.iter().position(|o| o.def.key == a.key)?;
            let to = s.opts[o].def.choices.iter().position(|c| c.text == a.value)?;
            Some(Item { o, to: Some(to), why: Some(a.why) })
        };
        return Some(plan(s, profile)?.advice.iter().filter_map(item).filter(|i| free(i.o)).collect());
    }
    let picks = profiles::picks(&s.opts, &profiles::slot_path(&s.path, profile - PREFERENCES.len()))?;
    let differs = |o: usize, to: Pick| to != s.opts[o].wanted || staged(s, o);
    Some(
        picks
            .into_iter()
            .filter(|&(o, to)| profiles::in_profile(s.opts[o].def) && free(o) && differs(o, to))
            .map(|(o, to)| Item { o, to, why: None })
            .collect(),
    )
}

/// Whether option `o` with `now` already is what the item says.
fn same(s: &State, item: &Item, now: Pick) -> bool {
    let opt = &s.opts[item.o];
    now == item.to || (word(opt, now).is_some() && word(opt, now) == word(opt, item.to))
}

/// The computed profile the file's options make up, or "custom".
pub(super) fn current(s: &State) -> &'static str {
    let all_the_same = |p: usize| {
        items(s, p).is_some_and(|items| !items.is_empty() && items.iter().all(|i| same(s, i, s.opts[i.o].wanted)))
    };
    (0..PREFERENCES.len()).find(|&p| all_the_same(p)).map_or("custom", |p| PREFERENCES[p].key())
}

/// What Balanced recommends for option `key`, in words.
pub(super) fn advice_for(s: &State, key: &str) -> Option<String> {
    plan(s, FIRST)?.advice.iter().find(|a| a.key == key).map(|a| super::words(a.value))
}

fn profile_name(profile: usize) -> String {
    match PREFERENCES.get(profile) {
        Some(p) => bogdy_core::i18n::lookup(&format!("profile.{}", p.key())).unwrap_or(p.key()).to_owned(),
        None => say("profile.personal", &[&(profile - PREFERENCES.len() + 1)]),
    }
}

#[derive(Clone, Copy)]
enum Row {
    Profile,
    StageAll,
    Keep,
    Item(usize),
}

fn shown_profile(s: &State) -> usize {
    s.menu.profile.unwrap_or(FIRST)
}

fn rows(s: &State, items: &[Item]) -> Vec<Row> {
    let mut rows = vec![Row::Profile];
    if !items.is_empty() {
        rows.push(Row::StageAll);
    }
    if shown_profile(s) >= PREFERENCES.len() {
        rows.push(Row::Keep);
    }
    rows.extend((0..items.len()).map(Row::Item));
    rows
}

pub(super) fn count(s: &State) -> usize {
    rows(s, &items(s, shown_profile(s)).unwrap_or_default()).len()
}

/// The page's own answer to `held`: another profile, one value or all.
pub(super) fn act(s: &mut State, held: u32) {
    let profile = shown_profile(s);
    let items = items(s, profile).unwrap_or_default();
    let Some(&row) = rows(s, &items).get(s.menu.cursor[OPTIMIZE_PAGE]) else { return };
    let n = PREFERENCES.len() + profiles::SLOTS;
    match row {
        Row::Profile if held & LEFT != 0 => s.menu.profile = Some((profile + n - 1) % n),
        Row::Profile if held & (RIGHT | CONFIRM) != 0 => s.menu.profile = Some((profile + 1) % n),
        Row::StageAll if held & CONFIRM != 0 => {
            let picks: Vec<(usize, Pick)> = items.iter().filter(|i| !same(s, i, chosen(s, i.o))).map(|i| (i.o, i.to)).collect();
            let n = stage_all(s, &picks);
            s.menu.note = Some(if n == 0 { say("adapt.nothing", &[]) } else { say("menu.note.staged", &[&n]) });
        }
        Row::Keep if held & CONFIRM != 0 => {
            s.menu.note = Some(match profiles::keep_slot(s, profile - PREFERENCES.len()) {
                Ok(()) => say("adapt.kept", &[&profile_name(profile)]),
                Err(e) => {
                    tracing::warn!(%e, "settings: the profile is not kept");
                    say("menu.note.not_saved", &[])
                }
            });
        }
        // Each on its own: staged, or as it was.
        Row::Item(i) if held & (LEFT | RIGHT | CONFIRM) != 0 => {
            let Item { o, to, .. } = items[i];
            let to = if staged(s, o) { s.opts[o].wanted } else { to };
            stage(s, o, to);
        }
        _ => {}
    }
}

pub(super) fn view(s: &State) -> View {
    let profile = shown_profile(s);
    let found = items(s, profile);
    let known = found.is_some();
    let items = found.unwrap_or_default();
    let list = rows(s, &items);
    let mut view = frame(s, OPTIMIZE_PAGE, list.len());
    for slot in 0..s.menu.layout().visible {
        let Some(&r) = list.get(view.first + slot) else { break };
        view.rows.push(match r {
            Row::Profile => RowView {
                label: tr("adapt.profile", "Profile").to_owned(),
                value: profile_name(profile),
                arrows: true,
                ..RowView::default()
            },
            Row::StageAll => button(tr("adapt.stage_all", "Prepare every change"), tr("adapt.prepare", "Prepare")),
            Row::Keep => button(tr("adapt.keep", "Keep my settings here"), tr("adapt.save", "Save")),
            Row::Item(i) => item_row(s, &items[i], i == 0),
        });
    }
    view.help = match list.get(s.menu.cursor[OPTIMIZE_PAGE]) {
        Some(&Row::Item(i)) if s.menu.bar.is_none() => {
            let def = s.opts[items[i].o].def;
            Help {
                name: label(def).to_owned(),
                about: about(def).to_owned(),
                effect: items[i].why.map(|w| (say(w.key(), &[]), theme::GREEN)),
                ..Help::default()
            }
        }
        _ => help(s, profile, known),
    };
    view
}

fn button(label: &str, value: &str) -> RowView {
    RowView { label: label.to_owned(), value: value.to_owned(), control: Control::Button, ..RowView::default() }
}

fn item_row(s: &State, item: &Item, first: bool) -> RowView {
    let staged = staged(s, item.o);
    let same = !staged && same(s, item, chosen(s, item.o));
    let (now, next) = (value(s, item.o, s.opts[item.o].wanted), value(s, item.o, item.to));
    RowView {
        label: label(s.opts[item.o].def).to_owned(),
        group: first.then(|| tr("adapt.changes", "Now and recommended")),
        value: if same { next } else { format!("{now}  \u{2192}  {next}") },
        staged,
        quiet: same,
        tag: if staged {
            Some((tr("menu.tag.staged", "Prepared"), theme::BRIGHT))
        } else {
            (!same).then(|| (tr("adapt.differs", "Differs"), theme::AMBER))
        },
        ..RowView::default()
    }
}

/// An option's value alone, without the render size the upscaler's row adds.
fn value(s: &State, o: usize, pick: Pick) -> String {
    if s.opts[o].def.key == "upscaler_mode" {
        return word(&s.opts[o], pick).map_or_else(|| tr("menu.by.auto", "automatic").to_owned(), super::words);
    }
    shown_value(s, o, pick, true).0
}

/// This PC, as the recommendations see it.
fn help(s: &State, profile: usize, known: bool) -> Help {
    let mut h =
        Help { name: tr("adapt.title", "VIctory Adaptive Graphics").to_owned(), about: say("adapt.about", &[]), ..Help::default() };
    if profile >= PREFERENCES.len() {
        h.name = profile_name(profile);
        h.about = say(if known { "adapt.personal" } else { "adapt.personal_empty" }, &[]);
        return h;
    }
    let Some(pc) = machine().clone() else {
        h.status = Some((say("adapt.looking", &[]), theme::DIM));
        return h;
    };
    if !pc.nvidia {
        h.status = Some((say("adapt.not_nvidia", &[]), theme::AMBER));
        return h;
    }
    let gb = |b: u64| format!("{:.1} GB", b as f64 / f64::from(1 << 30));
    let none = || tr("perf.no_data", "no data").to_owned();
    let mut fact = |key: &'static str, en: &'static str, value: String| h.facts.push((tr(key, en).to_owned(), value, theme::TEXT));
    fact("adapt.gpu", "Graphics card", pc.gpu.trim_start_matches("NVIDIA GeForce ").to_owned());
    fact("adapt.vram", "Its memory", if pc.vram == 0 { none() } else { gb(pc.vram) });
    fact("adapt.budget", "Budget for the game", pc.budget.map_or_else(none, gb));
    let tier = Tier::effective(pc.vram >> 20, pc.budget.unwrap_or(0) >> 20);
    let (key, en) = tier.name();
    fact("adapt.tier", "Class", format!("{} ({} GB)", tr(key, en), tier.gigabytes()));
    let out = output_for(s);
    fact("adapt.output", "Output, as you chose", if out.0 == 0 { none() } else { format!("{}x{}", out.0, out.1) });
    fact("adapt.driver", "Driver", pc.driver.clone().unwrap_or_else(none));
    if let Some(on) = pc.resizable_bar {
        fact("adapt.bar", "Resizable BAR", super::words(if on { "on" } else { "off" }));
    }
    let now = current(s);
    let name = PREFERENCES.iter().position(|p| p.key() == now).map_or_else(|| tr("profile.custom", "Custom").to_owned(), profile_name);
    h.facts.push((tr("adapt.current", "Your settings are").to_owned(), name, theme::WHITE));
    h.effect = Some((say("adapt.estimate", &[]), theme::GREEN));
    let notes: Vec<String> = plan(s, profile).map(|p| p.notes.iter().map(|n| say(n.key(), &[])).collect()).unwrap_or_default();
    if !notes.is_empty() {
        h.status = Some((notes.join(" "), theme::AMBER));
    }
    h
}
