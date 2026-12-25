//! The settings menu over the game: toggled with F10, driven by a pad's
//! d-pad or left stick, A and B and the shoulders, or by the keyboard's
//! arrows, Enter, Escape, Tab and the page keys (`crate::modules::gameinput`
//! gives the buttons held at each of its polls). The menu takes the input
//! while open and through release of the closing press. Other held inputs
//! can delay handoff only briefly. Drawn by `bogdy_gpu::overlay`.
//!
//! What the player changes is staged and applied together ([`draft`]); the
//! controls' page and the field of view's slider apply at once, as one tries them.

mod bench;
mod draft;
mod fov;
mod mouse;
mod optimize;
mod view;

use std::time::{Duration, Instant};

use bogdy_game::settings::{Page, Setting, Target, When};
use bogdy_gpu::overlay::{self, Scene, scene::Rgb, theme};
use bogdy_gpu::{metrics, running, vramzones};

use crate::modules::gameinput::mnk;
use crate::vehicle::AutoCenterMode;

use self::draft::{change, chosen, stage, staged};
use self::view::{Control, Help, Layout, RowView, Shown, Tag, View};
use super::{Opt, Pick, QUEUED, RUN_OUTPUT, State, profiles, state};

/// The menu's actions, as bits of what is held.
pub const UP: u32 = 1;
pub const DOWN: u32 = 2;
pub const LEFT: u32 = 4;
pub const RIGHT: u32 = 8;
pub const CONFIRM: u32 = 0x10;
pub const BACK: u32 = 0x20;
pub const PREV_PAGE: u32 = 0x40;
pub const NEXT_PAGE: u32 = 0x80;
pub const TOGGLE: u32 = 0x100;
/// F7 switches the `first_person` option even when the menu is closed.
pub const FIRST_PERSON: u32 = 0x200;
/// Keep each host slot and the selected HID input distinct from Escape
/// until we compute navigation edges. Only the closing sources get a hold.
pub(crate) const PAD_BACK: u32 = 0x400;
pub(crate) const BACK_PADS: usize = 5;
pub(crate) const SCRIPT_BACK: u32 = PAD_BACK << BACK_PADS;
/// Apply what is staged, or discard it, from anywhere in the menu.
pub(crate) const APPLY: u32 = 0x1_0000;
pub(crate) const DISCARD: u32 = 0x2_0000;
const BACK_SOURCES: u32 = BACK | SCRIPT_BACK | (((1 << BACK_PADS) - 1) * PAD_BACK);

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct BackPads {
    pub held: u32,
    pub ids: [u64; BACK_PADS],
}

const DIRECTIONS: u32 = UP | DOWN | LEFT | RIGHT;
/// A direction held repeats after this, then this often.
const REPEAT_AFTER: Duration = Duration::from_millis(350);
const REPEAT_EVERY: Duration = Duration::from_millis(90);
/// Bound the wait for neutral input after closing (#1078, @oVolkra's #1118).
const SWALLOW_MAX: Duration = Duration::from_secs(2);

/// How often the menu is drawn again while it is open and untouched: its
/// header has the last second's figures.
const REFRESH: Duration = Duration::from_secs(1);

/// The categories of the menu's side bar: the name's locale key and English,
/// and the same for the line under the title.
const CATEGORIES: [(&str, &str, &str, &str); PAGE_COUNT] = [
    ("menu.cat.display", "Display", "menu.about.display", "Resolution, console profile and what the screen gets."),
    ("menu.cat.upscaling", "NVIDIA and upscaling", "menu.about.upscaling", "The upscaler, sharpening, frame generation and latency."),
    ("menu.cat.performance", "Performance", "menu.about.performance", "Frame rate, traffic, crowds and distances."),
    ("menu.cat.image", "Image", "menu.about.image", "The finished picture and its effects."),
    ("menu.page.ray_tracing", "Ray tracing", "menu.page_about.ray_tracing", "The preset and the game's ray-tracing options."),
    ("menu.page.textures", "Textures", "menu.page_about.textures", "Texture detail and filtering, and the launcher's texture room."),
    ("menu.cat.game", "Game", "menu.about.game", "Camera, start-up and other play options."),
    ("menu.page.controller", "Controller", "menu.page_about.controller", "DualSense effects, the sticks and what each gamepad button gives."),
    ("menu.page.controls", "Mouse and keyboard", "menu.page_about.mnk", "For these keys, set the game's own control preset to Classic."),
    ("menu.page.untested", "Advanced", "menu.page_about.untested", "Options the game reads; their effect on this PC is not known."),
    ("menu.page.monitor", "Monitoring", "menu.page_about.monitor", "What F9 shows and where, and the keys of F9 and F10."),
    ("menu.page.optimize", "Optimize for my PC", "menu.page_about.optimize", "Recommendations for this card and your own profiles. Nothing changes until you apply."),
    ("menu.page.bench", "Benchmark", "menu.page_about.bench", "One minute measured in the scene you choose, and the results side by side."),
];
/// Each category's glyph in Windows' icon font.
const ICONS: [char; PAGE_COUNT] = [
    '\u{E7F4}', '\u{E740}', '\u{EC4A}', '\u{E91B}', '\u{E706}', '\u{E81E}', '\u{E768}', '\u{E7FC}', '\u{E765}', '\u{E713}',
    '\u{E9D9}', '\u{E945}', '\u{E916}',
];
const TEXTURES_PAGE: usize = 5;
const CONTROLS_PAGE: usize = 8;
const PAGE_COUNT: usize = 13;
/// The untested options' category ([`CATEGORIES`]).
const UNTESTED_PAGE: usize = 9;
const MONITOR_PAGE: usize = 10;
const OPTIMIZE_PAGE: usize = 11;
const BENCH_PAGE: usize = 12;
/// The side bar's order.
const SIDE: [usize; PAGE_COUNT] = [OPTIMIZE_PAGE, 0, 1, 2, 3, 4, 5, 6, 7, CONTROLS_PAGE, MONITOR_PAGE, BENCH_PAGE, UNTESTED_PAGE];

/// The rows of the first categories, in the menu's order; the other rows go
/// by their page of the file.
const ORDERED: [&[&str]; 4] = [
    &[
        "resolution", "picture_mode", "display_mode", "hdr", "hdr_peak_brightness", "hdr_black_level", "hdr_brightness",
        "hdr_paper_white", "frame_rate", "vsync", "language",
    ],
    &[
        "upscaler", "upscaler_mode", "dlss_preset", "scaling_mode", "upscaler_sharpening", "upscaler_sharpener",
        "frame_generation", "frame_generator", "reflex", "frame_warp", "frame_warp_reach", "ray_reconstruction",
        "neural_rendering", "neural_rendering_scale",
    ],
    &["fps_mode", "draw_scale", "crowd_density", "traffic_density", "nvapi_cvv"],
    &["exposure", "gamma", "motion_blur", "motion_blur_limit", "motion_blur_scale", "depth_of_field", "vignette", "aim_vignette", "dark_edges", "heat_haze"],
];

/// The rows a group starts at within its category, with the group's name.
const GROUPS: [(&str, &str, &str); 8] = [
    ("upscaler", "menu.group.upscaler", "Image scaling"),
    ("upscaler_sharpening", "menu.group.sharpening", "Sharpening"),
    ("frame_generation", "menu.group.generation", "Generated frames"),
    ("reflex", "menu.group.latency", "Latency"),
    ("ray_reconstruction", "menu.group.neural", "Neural"),
    ("monitor", "menu.group.panel", "Panel"),
    ("monitor_gpu", "menu.group.shown", "What it shows"),
    ("monitor_key", "menu.group.keys", "Keys"),
];

/// The category `def`'s row is in.
pub(super) fn category(def: &Setting) -> usize {
    if let Some(i) = ORDERED.iter().position(|keys| keys.contains(&def.key)) {
        return i;
    }
    match def.key {
        "panel_scale" => return MONITOR_PAGE,
        "texture_detail" => return TEXTURES_PAGE,
        _ => {}
    }
    match def.page {
        Page::RayTracing => 4,
        Page::Textures => TEXTURES_PAGE,
        Page::Controller => 7,
        Page::Untested => UNTESTED_PAGE,
        // Beside the textures, which they are about.
        Page::Monitor if matches!(def.key, "vram_zones" | "texture_thinning") => TEXTURES_PAGE,
        Page::Monitor => MONITOR_PAGE,
        Page::Picture if def.key.contains("ray_tracing") => 4,
        Page::Picture => 6,
    }
}

/// A text in the overlay's language (`locales/`), English without one.
fn tr(key: &str, en: &'static str) -> &'static str {
    bogdy_core::i18n::lookup(key).unwrap_or(en)
}

/// An option's label and description in the overlay's language.
/// (English: the table's own text; the catalog's English is a copy of it.)
fn label(def: &Setting) -> &'static str {
    if bogdy_core::i18n::language() == "en" {
        return def.label;
    }
    bogdy_core::i18n::lookup(&format!("setting.{}.label", def.key)).unwrap_or(def.label)
}

fn about(def: &Setting) -> &'static str {
    if bogdy_core::i18n::language() == "en" {
        return def.about;
    }
    bogdy_core::i18n::lookup(&format!("setting.{}.about", def.key)).unwrap_or(def.about)
}

/// A text with figures or names in it, in the overlay's language.
fn say(key: &str, args: &[&dyn std::fmt::Display]) -> String {
    bogdy_core::i18n::format(key, args)
}

/// A key or mouse action's name and description in the overlay's language.
fn control_text(meta: &mnk::ControlMeta) -> (&'static str, &'static str) {
    let key = meta.key.to_ascii_lowercase();
    (tr(&format!("bind.{key}.label"), meta.label), tr(&format!("bind.{key}.about"), meta.about))
}

/// The name of the file the controls are kept in.
fn file_name(path: &std::path::Path) -> &str {
    path.file_name().and_then(|n| n.to_str()).unwrap_or("bindings.ini")
}

/// `SUSPECT_MENU_EXPERT=1`: the untested page is offered too.
fn expert() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("SUSPECT_MENU_EXPERT").is_ok_and(|v| v.trim() == "1"))
}

/// The categories offered: not an empty one, and the untested only with
/// `SUSPECT_MENU_EXPERT=1`.
fn shown_pages(s: &State) -> Vec<usize> {
    SIDE.into_iter()
        .filter(|&page| page != UNTESTED_PAGE || expert())
        .filter(|&page| matches!(page, CONTROLS_PAGE | OPTIMIZE_PAGE | BENCH_PAGE) || !on_page(s, page).is_empty())
        .collect()
}

/// How many rows category `page` has.
fn row_count(s: &State, page: usize) -> usize {
    match page {
        CONTROLS_PAGE => control_rows().len(),
        OPTIMIZE_PAGE => optimize::count(s),
        BENCH_PAGE => bench::count(s),
        _ => on_page(s, page).len(),
    }
}

/// The next offered category from the shown one, forwards or backwards.
fn step_page(s: &State, forward: bool) -> usize {
    let shown = shown_pages(s);
    let n = shown.len();
    let at = shown.iter().position(|&p| p == s.menu.page).unwrap_or(0);
    shown[if forward { (at + 1) % n } else { (at + n - 1) % n }]
}

const AIM_SENS_STEPS: &[f32] = &[
    0.0004, 0.0006, 0.0008, 0.0010, 0.0012, 0.0015, 0.0018, 0.0022, 0.0026, 0.0030, 0.0040, 0.0050,
    0.0060,
];

const STICK_SENS_STEPS: &[f32] = &[0.045, 0.075, 0.100, 0.135, 0.175, 0.220, 0.280, 0.350];

#[derive(Clone, Copy, Debug)]
enum ControlRow {
    AimSensitivity,
    StickSensitivity,
    InvertY,
    SprintMode,
    KeyboardDriving,
    VehicleAutoCenter,
    NativeActions,
    WheelWeaponSwitch,
    AutoPadLayout,
    PromptStyle,
    Bind(usize),
    ResetDefaults,
}

fn control_rows() -> Vec<ControlRow> {
    let mut rows = vec![
        ControlRow::AimSensitivity,
        ControlRow::StickSensitivity,
        ControlRow::InvertY,
        ControlRow::SprintMode,
        ControlRow::KeyboardDriving,
        ControlRow::VehicleAutoCenter,
        ControlRow::NativeActions,
        ControlRow::WheelWeaponSwitch,
        ControlRow::AutoPadLayout,
        ControlRow::PromptStyle,
    ];
    for i in 0..mnk::CONTROLS.len() {
        rows.push(ControlRow::Bind(i));
    }
    rows.push(ControlRow::ResetDefaults);
    rows
}

fn nearest_idx(steps: &[f32], cur: f32) -> usize {
    steps
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| (*a - cur).abs().total_cmp(&(*b - cur).abs()))
        .map_or(0, |(i, _)| i)
}

#[derive(Debug)]
struct Rebind {
    control_idx: usize,
    /// Wait for the Enter/A press that started rebinding to be released first.
    wait_release: bool,
    /// A key already down when capture starts is not the player's next press.
    ignored: Vec<u8>,
}

impl Rebind {
    fn next_key(&mut self, raw_vks: &[u8]) -> Option<u8> {
        self.ignored.retain(|key| raw_vks.contains(key));
        let mut fresh = raw_vks.iter().copied().filter(|vk| *vk != 0 && !self.ignored.contains(vk));
        fresh.clone().find(|&vk| !matches!(vk, 0x10..=0x12 | 0xA0..=0xA5)).or_else(|| fresh.next())
    }
}

struct CloseHold {
    /// Only closing buttons held continuously since close can outlast the deadline.
    sources: u32,
    deadline: Instant,
}

/// What the player last used: the keys named at the foot of the menu are its.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Device {
    #[default]
    Keyboard,
    Pad,
    Mouse,
}

#[derive(Default)]
pub(super) struct Menu {
    open: bool,
    page: usize,
    /// Per page: the option the cursor is on and the first one shown.
    cursor: [usize; PAGE_COUNT],
    top: [usize; PAGE_COUNT],
    /// While a value is being chosen: its index in the option's picks
    /// (0 the default on settings pages).
    edit: Option<usize>,
    /// Present only while the FOV row is visible in the Picture panel.
    slider: Option<fov::Slider>,
    /// While listening for a key or Mouse1..Mouse5 click to rebind.
    rebind: Option<Rebind>,
    /// What was held at the last poll.
    held: u32,
    back_ids: [u64; BACK_PADS],
    /// The direction repeating and when it repeats next.
    repeat: Option<(u32, Instant)>,
    swallow: Option<CloseHold>,
    /// What just happened, shown beside the actions.
    note: Option<String>,
    mouse: mouse::Mouse,
    shown: Shown,
    /// The choices made and not applied: an option and its value.
    draft: Vec<(usize, Pick)>,
    /// What the last choices applied took the place of.
    undo: Vec<(usize, Pick)>,
    /// The action with the focus, when the rows do not have it.
    bar: Option<usize>,
    dialog: Option<draft::Dialog>,
    device: Device,
    /// When the menu was last drawn.
    drawn: Option<Instant>,
    /// There are stable settings to go back to.
    has_stable: bool,
    pub(super) stable: profiles::Watch,
    /// What the launcher asked for this start, to note what is changed here after it.
    asked: Vec<(String, String)>,
    /// The profile looked at (`optimize`).
    profile: Option<usize>,
    bench: bench::Desk,
}

impl Menu {
    /// The menu of a start the launcher asked `asked` for.
    pub(super) fn of_start(asked: Vec<(String, String)>) -> Menu {
        Menu { asked, ..Menu::default() }
    }

    pub(super) fn is_open(&self) -> bool {
        self.open
    }

    /// The layout for this run's picture.
    fn layout(&self) -> &'static Layout {
        view::layout(RUN_OUTPUT.lock().unwrap_or_else(|e| e.into_inner()).size)
    }
}

/// [`draft::commit`], for the settings' own tests.
#[cfg(test)]
pub(super) fn commit(s: &mut State, changes: &[(usize, Pick)]) -> bool {
    draft::commit(s, changes)
}

/// Shows the row `key`, selected.
#[cfg(test)]
pub(super) fn go_to(s: &mut State, key: &str) {
    let o = s.opts.iter().position(|o| o.def.key == key).unwrap();
    s.menu.page = category(s.opts[o].def);
    s.menu.cursor[s.menu.page] = on_page(s, s.menu.page).iter().position(|&i| i == o).unwrap();
}

/// A value nothing here can change: a variable has it, or the row only informs.
fn locked(opt: &Opt) -> bool {
    opt.env.is_some() || opt.def.read_only()
}

/// The options of category `page`, by index into the state's, in the menu's
/// order.
fn on_page(s: &State, page: usize) -> Vec<usize> {
    let mut list: Vec<usize> = (0..s.opts.len())
        .filter(|&i| category(s.opts[i].def) == page && s.opts[i].def.in_menu())
        .collect();
    if let Some(keys) = ORDERED.get(page) {
        list.sort_by_key(|&i| keys.iter().position(|&k| k == s.opts[i].def.key));
    } else {
        // In the table's order but for these.
        list.sort_by_key(|&i| match s.opts[i].def.key {
            "monitor" | "texture_detail" => 0,
            "panel_scale" => 1,
            "vram_zones" | "texture_thinning" => 3,
            _ => 2,
        });
    }
    list
}

fn index(pick: Pick) -> usize {
    pick.map_or(0, |i| i + 1)
}

fn pick(index: usize) -> Pick {
    index.checked_sub(1)
}

/// Choice `index` (0 the default) of `def` is not offered here: why, if so.
/// What the card's generation cannot do is never offered (DLSS frame
/// generation before RTX 40, more than 2x before RTX 50, FSR's and XeSS's
/// more than 2x, each unless the MFG Unlocker opens it); Neural Rendering
/// is offered on every RTX card, the driver deciding; nor Native where the
/// profile, output or backend cannot use it. Rechecked on confirmation too,
/// in case the backend changed while editing.
fn left_out(s: &State, def: &bogdy_game::settings::Setting, index: usize) -> Option<String> {
    use bogdy_gpu::dlssfg;
    let choice = def.choices.get(pick(index)?)?;
    let arch = bogdy_gpu::vendor::nvidia_arch();
    match def.target {
        Target::UpscalerScale if choice.value == 1.0 && !bogdy_gpu::dlss::native_available() => Some(say("running.why.native", &[])),
        Target::FrameGeneration if choice.value > 0.0 => {
            let generator = generator_chosen(s);
            let most = dlssfg::card_most(generator).max(1);
            let dlss = generator.map_or_else(dlssfg::dlss_possible, |g| g == 1);
            (choice.value as u32 > most).then(|| match generator {
                _ if dlss && arch.is_some_and(|a| !a.multi_frame()) => say("running.why.mfg_needs_rtx50", &[]),
                Some(3) => say("running.why.fg_most", &[&"XeSS", &(most + 1)]),
                Some(1) => say("running.why.fg_most", &[&"DLSS", &(most + 1)]),
                _ => say("running.why.fg_most", &[&"FSR", &(most + 1)]),
            })
        }
        Target::FrameGenerator if choice.text == "dlss" && !dlssfg::dlss_possible() && arch.is_some_and(|a| a.pre_ada()) => {
            Some(say("running.why.fg_needs_rtx40", &[]))
        }
        _ => None,
    }
}

fn hidden(s: &State, def: &bogdy_game::settings::Setting, index: usize) -> bool {
    left_out(s, def, index).is_some()
}

/// Why the choice next to `from` by `step` was passed over, if it was: said
/// in the menu's note as the player steps past it.
fn skipped(s: &State, def: &bogdy_game::settings::Setting, from: usize, step: usize, n: usize) -> Option<String> {
    left_out(s, def, (from + step) % n)
}

/// The next choice from `from` by `step` (1 or `n - 1`) of `n`, past those
/// the menu leaves out.
fn step_choice(s: &State, def: &bogdy_game::settings::Setting, from: usize, step: usize, n: usize) -> usize {
    let mut at = from;
    for _ in 0..n {
        at = (at + step) % n;
        if !hidden(s, def, at) {
            break;
        }
    }
    at
}

/// The menu's share of a poll of the input (without raw keyboard keys).
pub fn input(held: u32, anything: bool) -> bool {
    input_with_keys(held, anything, &[])
}

/// The menu's share of a poll of the input: `held` actions, `anything` pressed,
/// and `raw_vks` (currently held keyboard virtual keys for live key rebinding).
/// Returns true if the title is to get no input from this poll.
pub fn input_with_keys(held: u32, anything: bool, raw_vks: &[u8]) -> bool {
    input_with_pad_ids(held, anything, raw_vks, [0; BACK_PADS]).0
}

/// Return full capture and the individual closing presses still hidden
/// from gameplay together, using the same poll and connection identities.
pub(crate) fn input_with_pad_ids(held: u32, anything: bool, raw_vks: &[u8], ids: [u64; BACK_PADS]) -> (bool, u32) {
    let mut guard = state();
    let Some(s) = guard.as_mut() else {
        return (false, 0);
    };
    let taken = poll_with_pad_ids(s, held, anything, raw_vks, ids);
    (taken, s.menu.swallow.as_ref().map_or(0, |hold| hold.sources))
}

fn poll_with_pad_ids(s: &mut State, held: u32, anything: bool, raw_vks: &[u8], ids: [u64; BACK_PADS]) -> bool {
    // Retire a replaced connection permanently, even if it returns during grace.
    // Leave the navigation mask alone so uninterrupted B is still one Back edge.
    if let Some(hold) = &mut s.menu.swallow {
        for (slot, (&old, &new)) in s.menu.back_ids.iter().zip(&ids).enumerate() {
            if old != new {
                hold.sources &= !(PAD_BACK << slot);
            }
        }
    }
    s.menu.back_ids = ids;
    poll(s, held, anything, raw_vks)
}

fn poll(s: &mut State, held: u32, anything: bool, raw_vks: &[u8]) -> bool {
    // Switching between Escape and B without releasing both is still one
    // Back action, but a different button must not prolong the closing press.
    let escape_pressed = held & BACK != 0 && s.menu.held & BACK == 0;
    let mut pressed = held & !s.menu.held & !BACK_SOURCES;
    if held & BACK_SOURCES != 0 && s.menu.held & BACK_SOURCES == 0 {
        pressed |= BACK;
    }
    s.menu.held = held;
    if !raw_vks.is_empty() {
        s.menu.device = Device::Keyboard;
    } else if held != 0 {
        s.menu.device = Device::Pad;
    }
    profiles::tick(s);

    // F10 is reserved even while waiting for Enter/A to go up or capturing
    // a new binding. Neither a stuck key nor a simultaneous click can trap it.
    if pressed & TOGGLE != 0 {
        if s.menu.open {
            draft::leave(s, TOGGLE);
            if s.menu.open {
                show(s);
            }
        } else if crate::benchmark::running() {
            // The same key stops a run; the menu opens with the next press.
            crate::benchmark::cancel();
            s.menu.swallow = Some(CloseHold { sources: TOGGLE, deadline: Instant::now() + SWALLOW_MAX });
        } else {
            open(s);
        }
        return true;
    }

    if s.menu.open && bench::is_typing(s) {
        if pressed & BACK != 0 {
            s.menu.bench.stop_typing();
        } else {
            bench::typing(s, raw_vks);
        }
        show(s);
        return true;
    }

    // While listening for a rebind, capture the next keyboard key or Mouse1..Mouse5 click.
    if s.menu.open
        && let Some(rb) = &mut s.menu.rebind
    {
        // A fresh Escape cancels even on the exact poll that releases
        // Enter/A. Otherwise it becomes an ignored key and a later click
        // or keystroke can silently save a binding.
        if rb.wait_release && !escape_pressed {
            mnk::set_capturing_rebind(false);
            let _ = mnk::take_rebind_mouse_vk();
            if held & CONFIRM == 0 {
                rb.wait_release = false;
                rb.ignored.extend_from_slice(raw_vks);
                mnk::set_capturing_rebind(true);
            }
            return true;
        }
        let mouse = mnk::take_rebind_mouse_vk();
        let key_vk = if escape_pressed { Some(0x1b) } else { mouse.or_else(|| rb.next_key(raw_vks)) };
        if let Some(vk) = key_vk {
            mnk::set_capturing_rebind(false);
            let meta = mnk::CONTROLS[rb.control_idx];
            // The next poll uses rising edges against this poll's held mask.
            // The captured key cannot navigate or repeat until pressed again.
            s.menu.rebind = None;
            s.menu.repeat = None;
            let label = control_text(&meta).0;
            // F5 to F8 and the menu's own two keys never reach the game.
            let reserved = matches!(vk, 0x74..=0x77) || [super::menu_key(), super::monitor_key()].contains(&vk);
            s.menu.note = Some(if vk == 0x1B /* Esc */ {
                say("menu.note.cancelled", &[])
            } else if reserved {
                say("menu.note.key_reserved", &[&mnk::vk_name(vk)])
            } else if vk == 0x2E /* Delete */ {
                match mnk::set_binding(meta.key, None) {
                    Ok(path) => say("menu.note.cleared", &[&label, &file_name(&path)]),
                    Err(e) => say("menu.note.clear_failed", &[&label, &e]),
                }
            } else {
                let name = mnk::vk_name(vk);
                match mnk::set_binding(meta.key, Some(vk)) {
                    Ok(path) => say("menu.note.bound", &[&label, &name, &file_name(&path)]),
                    Err(e) => say("menu.note.bind_failed", &[&label, &name, &e]),
                }
            });
            show(s);
        }
        return true;
    }

    if pressed & FIRST_PERSON != 0
        && let Some(o) = s.opts.iter().position(|o| o.def.target == Target::FirstPerson)
    {
        s.menu.draft.retain(|d| d.0 != o);
        change(s, o, Some(usize::from(!crate::firstperson::on())));
        if s.menu.open {
            show(s);
        }
    }

    if !s.menu.open {
        if let Some(hold) = &mut s.menu.swallow {
            hold.sources &= held;
            if anything && Instant::now() < hold.deadline {
                return true;
            }
            // The grace period is bounded even if Escape, F10 or a single
            // pad's B never comes up. GameInput filters just those sources.
            if hold.sources == 0 {
                s.menu.swallow = None;
            }
        }
        return false;
    }
    let now = Instant::now();
    let mut act = pressed;
    match s.menu.repeat {
        _ if pressed & DIRECTIONS != 0 => {
            let d = pressed & DIRECTIONS;
            s.menu.repeat = Some((d & d.wrapping_neg(), now + REPEAT_AFTER));
        }
        Some((d, _)) if held & d == 0 => s.menu.repeat = None,
        Some((d, at)) if now >= at => {
            act |= d;
            s.menu.repeat = Some((d, now + REPEAT_EVERY));
        }
        _ => {}
    }
    if act != 0 {
        act_on(s, act);
        if s.menu.open {
            show(s);
        }
    } else {
        let due = s.menu.drawn.is_some_and(|at| now.saturating_duration_since(at) >= REFRESH);
        if (mouse::poll(s) | draft::tick(s, now) | bench::arrived(s) | due) && s.menu.open {
            show(s);
        }
    }
    true
}

fn open(s: &mut State) {
    s.menu.open = true;
    s.menu.swallow = None;
    s.menu.mouse = mouse::Mouse::default();
    s.menu.bar = None;
    let _ = mnk::take_menu_wheel();
    let shown = shown_pages(s);
    if !shown.contains(&s.menu.page) {
        s.menu.page = shown[0];
    }
    s.menu.has_stable = profiles::stable_path(&s.path).is_file();
    optimize::look_at_the_pc();
    bench::look(s);
    show(s);
}

/// Back out of the rows: the menu closes, or asks about what is staged.
fn close(s: &mut State) {
    draft::leave(s, BACK_SOURCES);
}

fn close_with(s: &mut State, sources: u32) {
    fov::cancel(s);
    s.menu.slider = None;
    s.menu.mouse = mouse::Mouse::default();
    mnk::set_capturing_rebind(false);
    s.menu.open = false;
    s.menu.edit = None;
    s.menu.rebind = None;
    s.menu.repeat = None;
    s.menu.note = None;
    s.menu.draft.clear();
    s.menu.dialog = None;
    s.menu.drawn = None;
    s.menu.bench.stop_typing();
    s.menu.swallow = Some(CloseHold {
        sources: s.menu.held & sources,
        deadline: Instant::now() + SWALLOW_MAX,
    });
    overlay::hide();
}

fn control_choice_count(row: ControlRow) -> usize {
    match row {
        ControlRow::AimSensitivity => AIM_SENS_STEPS.len(),
        ControlRow::StickSensitivity => STICK_SENS_STEPS.len(),
        ControlRow::InvertY
        | ControlRow::KeyboardDriving
        | ControlRow::NativeActions
        | ControlRow::AutoPadLayout
        | ControlRow::WheelWeaponSwitch => 2,
        ControlRow::SprintMode => mnk::SprintMode::ALL.len(),
        ControlRow::VehicleAutoCenter => 3,
        ControlRow::PromptStyle => mnk::PromptMode::ALL.len(),
        ControlRow::Bind(_) | ControlRow::ResetDefaults => 0,
    }
}

fn control_current_idx(row: ControlRow) -> usize {
    match row {
        ControlRow::AimSensitivity => nearest_idx(AIM_SENS_STEPS, mnk::aim_sensitivity()),
        ControlRow::StickSensitivity => nearest_idx(STICK_SENS_STEPS, mnk::stick_sensitivity()),
        ControlRow::InvertY => usize::from(mnk::invert_y()),
        ControlRow::SprintMode => mnk::SprintMode::ALL
            .iter()
            .position(|&m| m == mnk::sprint_mode())
            .unwrap_or(0),
        ControlRow::KeyboardDriving => usize::from(mnk::keyboard_driving_setting()),
        ControlRow::VehicleAutoCenter => match mnk::vehicle_auto_center_mode() {
            AutoCenterMode::Off => 0,
            AutoCenterMode::Auto => 1,
            AutoCenterMode::On => 2,
        },
        ControlRow::NativeActions => usize::from(mnk::native_actions_enabled()),
        ControlRow::WheelWeaponSwitch => usize::from(mnk::wheel_weapon_switch_enabled()),
        ControlRow::AutoPadLayout => usize::from(mnk::auto_pad_layout_enabled()),
        ControlRow::PromptStyle => mnk::PromptMode::ALL
            .iter()
            .position(|&m| m == mnk::prompt_mode())
            .unwrap_or(0),
        ControlRow::Bind(_) | ControlRow::ResetDefaults => 0,
    }
}

fn control_choice_text(row: ControlRow, idx: usize) -> String {
    match row {
        ControlRow::AimSensitivity => {
            format!("{:.4}", AIM_SENS_STEPS[idx.min(AIM_SENS_STEPS.len() - 1)])
        }
        ControlRow::StickSensitivity => {
            format!("{:.3}", STICK_SENS_STEPS[idx.min(STICK_SENS_STEPS.len() - 1)])
        }
        ControlRow::InvertY
        | ControlRow::KeyboardDriving
        | ControlRow::NativeActions
        | ControlRow::AutoPadLayout
        | ControlRow::WheelWeaponSwitch => {
            if idx != 0 { "on" } else { "off" }.to_owned()
        }
        ControlRow::SprintMode => mnk::SprintMode::ALL
            .get(idx)
            .copied()
            .unwrap_or_default()
            .as_str()
            .to_owned(),
        ControlRow::VehicleAutoCenter => match idx {
            0 => "off",
            1 => "auto (1.5s)",
            _ => "on",
        }
        .to_owned(),
        ControlRow::PromptStyle => mnk::PromptMode::ALL
            .get(idx)
            .copied()
            .unwrap_or_default()
            .as_str()
            .to_owned(),
        ControlRow::Bind(_) | ControlRow::ResetDefaults => String::new(),
    }
}

fn apply_control_choice(s: &mut State, row: ControlRow, idx: usize) {
    let on = idx != 0;
    let saved = match row {
        ControlRow::AimSensitivity => mnk::set_aim_sensitivity(AIM_SENS_STEPS[idx.min(AIM_SENS_STEPS.len() - 1)]),
        ControlRow::StickSensitivity => mnk::set_stick_sensitivity(STICK_SENS_STEPS[idx.min(STICK_SENS_STEPS.len() - 1)]),
        ControlRow::InvertY => mnk::set_invert_y(on),
        ControlRow::SprintMode => mnk::set_sprint_mode(mnk::SprintMode::ALL.get(idx).copied().unwrap_or_default()),
        ControlRow::KeyboardDriving => mnk::set_keyboard_driving(on),
        ControlRow::VehicleAutoCenter => mnk::set_vehicle_auto_center_mode(match idx {
            0 => AutoCenterMode::Off,
            1 => AutoCenterMode::Auto,
            _ => AutoCenterMode::On,
        }),
        ControlRow::NativeActions => mnk::set_native_actions_enabled(on),
        ControlRow::WheelWeaponSwitch => mnk::set_wheel_weapon_switch_enabled(on),
        ControlRow::AutoPadLayout => mnk::set_auto_pad_layout(on),
        ControlRow::PromptStyle => mnk::set_prompt_mode(mnk::PromptMode::ALL.get(idx).copied().unwrap_or_default()),
        ControlRow::Bind(_) | ControlRow::ResetDefaults => return,
    };
    s.menu.note = Some(match saved {
        Ok(path) => {
            let (label, _, when, _) = control_row_view(row);
            let key = if when == Apply::Restart { "menu.note.control_next" } else { "menu.note.control_set" };
            say(key, &[&label, &words(&control_choice_text(row, idx)), &file_name(&path)])
        }
        Err(e) => say("menu.note.controls_failed", &[&e]),
    });
}

fn act_on_controls(s: &mut State, act: u32) {
    let list = control_rows();
    let at = s.menu.cursor[CONTROLS_PAGE].min(list.len().saturating_sub(1));
    let Some(&row) = list.get(at) else { return };

    if let Some(e) = s.menu.edit {
        let n = control_choice_count(row).max(1);
        if act & (UP | LEFT) != 0 {
            s.menu.edit = Some((e + n - 1) % n);
        } else if act & (DOWN | RIGHT) != 0 {
            s.menu.edit = Some((e + 1) % n);
        } else if act & CONFIRM != 0 {
            s.menu.edit = None;
            apply_control_choice(s, row, e);
        } else if act & BACK != 0 {
            s.menu.edit = None;
        }
        return;
    }

    if act & (LEFT | RIGHT) != 0 {
        step_row(s, act & RIGHT != 0);
    } else if act & CONFIRM != 0 {
        if !mnk::enabled() {
            s.menu.note = Some(say("menu.note.mnk_off", &[]));
            return;
        }
        match row {
            ControlRow::Bind(i) => {
                s.menu.rebind = Some(Rebind { control_idx: i, wait_release: true, ignored: Vec::new() });
            }
            ControlRow::ResetDefaults => reset_controls(s),
            _ if control_choice_count(row) == 2 => step_row(s, true),
            _ => s.menu.edit = Some(control_current_idx(row)),
        }
    }
}

fn reset_controls(s: &mut State) {
    s.menu.note = Some(match mnk::reset_defaults() {
        Ok(path) => say("menu.note.controls_reset", &[&file_name(&path)]),
        Err(e) => say("menu.note.controls_failed", &[&e]),
    });
}

/// Moves by `act` where no value is being chosen: between the rows, the
/// actions under them and the categories, or out. `true` if it was one of these.
fn navigate(s: &mut State, act: u32) -> bool {
    let page = s.menu.page;
    let last = row_count(s, page).saturating_sub(1);
    let at = s.menu.cursor[page].min(last);
    s.menu.cursor[page] = at;
    if act & UP != 0 {
        if at == 0 { s.menu.bar = Some(0) } else { s.menu.cursor[page] = at - 1 }
    } else if act & DOWN != 0 {
        if at == last { s.menu.bar = Some(0) } else { s.menu.cursor[page] = at + 1 }
    } else if act & (PREV_PAGE | NEXT_PAGE) != 0 {
        s.menu.page = step_page(s, act & NEXT_PAGE != 0);
    } else if act & BACK != 0 {
        close(s);
    } else {
        return false;
    }
    true
}

/// A switch: off and on are all it has.
fn is_switch(def: &Setting) -> bool {
    def.choices.len() == 2 && def.choices.iter().any(|c| c.text == "off") && def.choices.iter().any(|c| c.text == "on")
}

/// Whether switch `o` is on with `pick`, as far as it is known.
fn is_on(opt: &Opt, pick: Pick) -> bool {
    match pick {
        Some(i) => opt.def.choices[i].text == "on",
        None => opt.suggested.as_ref().map_or_else(
            || match opt.def.target.layer_default() {
                Some(text) => text == "on",
                None => opt.title.is_some_and(|v| v != 0.0),
            },
            |s| s.0 == "on",
        ),
    }
}

fn act_on(s: &mut State, act: u32) {
    if s.menu.dialog.is_some() {
        draft::act_on_dialog(s, act);
        return;
    }
    s.menu.note = None;
    if s.menu.edit.is_none() {
        if act & APPLY != 0 {
            draft::request_apply(s);
            return;
        }
        if act & DISCARD != 0 {
            draft::act(s, 1);
            return;
        }
        if let Some(bar) = s.menu.bar {
            draft::act_on_bar(s, bar, act);
            return;
        }
        if navigate(s, act) {
            return;
        }
    }
    let page = s.menu.page;
    match page {
        CONTROLS_PAGE => return act_on_controls(s, act),
        OPTIMIZE_PAGE => return optimize::act(s, act),
        BENCH_PAGE => return bench::act(s, act),
        _ => {}
    }
    let list = on_page(s, page);
    let at = s.menu.cursor[page].min(list.len().saturating_sub(1));
    let Some(&o) = list.get(at) else { return };
    if let Some(e) = s.menu.edit {
        let def = s.opts[o].def;
        if def.target == Target::FirstPersonFov {
            fov::adjust(s, o, e, act);
            return;
        }
        let n = def.choices.len() + 1;
        if act & (UP | LEFT | DOWN | RIGHT) != 0 {
            let step = if act & (UP | LEFT) != 0 { n - 1 } else { 1 };
            s.menu.edit = Some(step_choice(s, def, e, step, n));
            s.menu.note = skipped(s, def, e, step, n);
        } else if act & CONFIRM != 0 {
            s.menu.edit = None;
            match left_out(s, def, e) {
                Some(why) => s.menu.note = Some(why),
                None => stage(s, o, pick(e)),
            }
        } else if act & BACK != 0 {
            s.menu.edit = None;
        }
        return;
    }
    if act & (LEFT | RIGHT) != 0 {
        step_row(s, act & RIGHT != 0);
    } else if act & CONFIRM != 0 {
        match s.opts[o].def.env.filter(|_| locked(&s.opts[o])) {
            Some(var) => s.menu.note = Some(bogdy_core::i18n::format("menu.note.fixed_by_launcher", &[&var])),
            None if is_switch(s.opts[o].def) => {
                let opt = &s.opts[o];
                let wished = if is_on(opt, chosen(s, o)) { "off" } else { "on" };
                let to = opt.def.choices.iter().position(|c| c.text == wished);
                // What this card cannot do is said, not staged.
                match left_out(s, opt.def, index(to)) {
                    Some(why) => s.menu.note = Some(why),
                    None => stage(s, o, to),
                }
            }
            None => {
                let opt = &s.opts[o];
                let current = index(chosen(s, o));
                // A saved Native may have come from a different profile.
                // Open on the effective choice without overwriting the file.
                // (Another choice this card cannot take opens on itself, and
                // its row says why.)
                s.menu.edit = Some(if opt.def.target == Target::UpscalerScale && hidden(s, opt.def, current) {
                    index(opt.def.choices.iter().position(|c| c.text == "quality"))
                } else {
                    current
                });
            }
        }
    }
}

/// Intel's swap chain is made once, at the start.
const XESS_WHY: &str = "Intel XeSS's swap chain is made once, at start";

/// What XeSS frame generation makes of a frame-generation row: with Intel's
/// swap chain presenting, neither the generator nor the multiplier changes
/// before a restart; nor is XeSS taken up without one.
fn xess_rule(target: Target, chosen: &str, presents: bool) -> Option<When> {
    let start = match target {
        Target::FrameGenerator => presents || chosen == "xess",
        Target::FrameGeneration => presents,
        _ => false,
    };
    start.then_some(When::Start(XESS_WHY))
}

/// Streamline is loaded only at a start with frames generated
/// (`SUSPECT_STREAMLINE_LAZY`) and cannot be loaded later in the run.
const STREAMLINE_WHY: &str = "Streamline, which DLSS frame generation needs, loads only at a start with frame generation on";

/// What a run started without Streamline makes of a frame-generation row:
/// frames turned on (`value` above 0), or a generator picked while frames
/// are on, that DLSS would generate wait for a restart (`waits`: the layer's
/// answer for the row, [`bogdy_gpu::dlssfg::turning_on_waits_for_restart`]
/// and [`bogdy_gpu::dlssfg::generator_waits_for_restart`]). Turning frames
/// off, or FSR named and there, still applies at once.
fn streamline_rule(target: Target, value: Option<f64>, waits: impl FnOnce(Target, Option<f64>) -> bool) -> Option<When> {
    let asks = match target {
        Target::FrameGeneration => value.is_some_and(|v| v > 0.0),
        Target::FrameGenerator => true,
        _ => false,
    };
    (asks && waits(target, value)).then_some(When::Start(STREAMLINE_WHY))
}

/// The layer's answer for [`streamline_rule`].
fn waits_for_streamline(target: Target, value: Option<f64>) -> bool {
    match target {
        Target::FrameGeneration => bogdy_gpu::dlssfg::turning_on_waits_for_restart(),
        _ => bogdy_gpu::dlssfg::generator_waits_for_restart(value.map(|v| v as u32)),
    }
}

/// When a change of option `o` to `to` really takes effect.
fn effective(s: &State, o: usize, to: Pick) -> When {
    let opt = &s.opts[o];
    let chosen = to.map_or("default", |i| opt.def.choices[i].text);
    xess_rule(opt.def.target, chosen, bogdy_gpu::dlssfg::xess_presents())
        .or_else(|| streamline_rule(opt.def.target, to.map(|i| opt.def.choices[i].value), waits_for_streamline))
        .unwrap_or_else(|| opt.when(s.live))
}

/// One step of the selected row's value, staged (the controls' and the field
/// of view's: in force at once); while a value is being chosen it only moves
/// the choice.
fn step_row(s: &mut State, forward: bool) {
    let page = s.menu.page;
    if s.menu.edit.is_some() || matches!(page, OPTIMIZE_PAGE | BENCH_PAGE) {
        act_on(s, if forward { RIGHT } else { LEFT });
        return;
    }
    if page == CONTROLS_PAGE {
        let list = control_rows();
        let Some(&row) = list.get(s.menu.cursor[page]) else { return };
        let n = control_choice_count(row);
        if n == 0 {
            return;
        }
        if !mnk::enabled() {
            s.menu.note = Some(say("menu.note.mnk_off", &[]));
            return;
        }
        let step = if forward { 1 } else { n - 1 };
        apply_control_choice(s, row, (control_current_idx(row) + step) % n);
        return;
    }
    let list = on_page(s, page);
    let Some(&o) = list.get(s.menu.cursor[page]) else { return };
    let opt = &s.opts[o];
    let def = opt.def;
    s.menu.note = None;
    if locked(opt) {
        act_on(s, CONFIRM);
        return;
    }
    let n = def.choices.len() + 1;
    let current = index(chosen(s, o));
    if def.target == Target::FirstPersonFov {
        change(s, o, pick(if forward { (current + 1).min(n - 1) } else { current.saturating_sub(1) }));
    } else {
        let step = if forward { 1 } else { n - 1 };
        let next = step_choice(s, def, current, step, n);
        let passed = skipped(s, def, current, step, n);
        stage(s, o, pick(next));
        if passed.is_some() {
            s.menu.note = passed;
        }
    }
}

/// The text option `key` stands at: the staged one, else what this run has.
fn chosen_text(s: &State, key: &str) -> Option<&'static str> {
    let o = s.opts.iter().position(|o| o.def.key == key)?;
    let opt = &s.opts[o];
    if staged(s, o)
        && let Some(i) = chosen(s, o)
    {
        return Some(opt.def.choices[i].text);
    }
    let value = opt.written()?;
    opt.def.choices.iter().find(|c| (c.value - value).abs() < 1e-6).map(|c| c.text)
}

/// The output size the menu's render sizes are for: the chosen resolution,
/// else this run's.
fn output_for(s: &State) -> (u32, u32) {
    let run = RUN_OUTPUT.lock().unwrap_or_else(|e| e.into_inner()).size;
    let row = s.opts.iter().position(|o| matches!(o.def.target, Target::OutputSize { .. }));
    let size = row.and_then(|i| {
        let opt = &s.opts[i];
        let value = opt.env.as_ref().map(|(_, v)| *v).or_else(|| chosen(s, i).map(|c| opt.def.choices[c].value));
        value.map(super::size_of)
    });
    size.unwrap_or(run)
}

/// The upscaler chosen: its name, `None` for the title's own.
fn upscaler_chosen(s: &State) -> Option<&'static str> {
    match chosen_text(s, "upscaler") {
        Some("off") => None,
        Some(name) => Some(name),
        None => Some("dlss"),
    }
}

/// The frame generator chosen, as the layer counts them (1 DLSS, 2 FSR, 3
/// XeSS); `None` for the default (DLSS where the card has it, else FSR).
fn generator_chosen(s: &State) -> Option<u32> {
    match chosen_text(s, "frame_generator")? {
        "dlss" => Some(1),
        "fsr" => Some(2),
        "xess" => Some(3),
        _ => None,
    }
}

/// Row `o` asks for something as it stands: not off (an option without an
/// off, always).
fn asks(s: &State, o: usize) -> bool {
    let opt = &s.opts[o];
    match chosen_text(s, opt.def.key) {
        Some(text) => text != "off",
        None => opt.def.target.layer_default() != Some("off"),
    }
}

/// The technology a row's choice is seen at work in, on F9 and here.
fn runs_as(key: &str) -> Option<running::Which> {
    use running::Which;
    Some(match key {
        "upscaler" | "upscaler_mode" | "dlss_preset" => Which::Upscaler,
        "ray_reconstruction" => Which::RayReconstruction,
        "frame_generation" | "frame_generator" => Which::FrameGeneration,
        "reflex" => Which::Reflex,
        "frame_warp" => Which::FrameWarp,
        "neural_rendering" | "neural_rendering_scale" => Which::NeuralRendering,
        "upscaler_sharpening" | "upscaler_sharpener" => Which::Sharpening,
        "hdr" => Which::Hdr,
        "host_ray_tracing" => Which::HostRayTracing,
        _ => return None,
    })
}

/// Why a row does nothing as it stands, or cannot on this PC.
struct Reason {
    text: String,
    /// The card, its driver or the files stand in the way, not another option.
    cannot: bool,
    /// The row is marked for it ("Unavailable", "No effect"); otherwise it
    /// is only said in the row's help (an option left off that could not
    /// work anyway is not marked).
    marked: bool,
}

/// Why row `o` does nothing as it stands, or cannot on this PC: from the
/// options as they stand (prepared, else this run's), the card's generation
/// and what runs. `None` where it works, or nothing is known against it.
fn why_not(s: &State, o: usize) -> Option<Reason> {
    use bogdy_gpu::{dlssfg, running::State as Run};
    let opt = &s.opts[o];
    if opt.def.read_only() {
        return None;
    }
    let key = opt.def.key;
    let asked = asks(s, o);
    let cannot = |text: String| Some(Reason { text, cannot: true, marked: true });
    let unused = |text_key: &str| Some(Reason { text: say(text_key, &[]), cannot: false, marked: asked });
    let upscaler = upscaler_chosen(s);
    let arch = bogdy_gpu::vendor::nvidia_arch();
    let before_50 = arch.is_some_and(|a| !a.multi_frame());
    let host_rt_off = chosen_text(s, "host_ray_tracing") == Some("off");
    let generating = chosen_text(s, "frame_generation").is_some_and(|t| t != "off");
    let generator = generator_chosen(s);
    let dlss_fg_missing = !dlssfg::dlss_possible() && arch.is_some_and(|a| a.pre_ada());
    let found = match key {
        "upscaler" => upscaler.and_then(|name| {
            let missing = bogdy_gpu::dlss::asked_and_missing().filter(|m| m.eq_ignore_ascii_case(name))?;
            // What the upscaler's readying said: the loader or the library not found is a file missing.
            let why = bogdy_gpu::dlss::missing_reason().unwrap_or_default().to_ascii_lowercase();
            let files = ["no ngx core", "could not find", "not found", "loader", ".dll", "unset"].iter().any(|w| why.contains(w));
            cannot(say(if files { "running.why.upscaler_files" } else { "running.why.upscaler_missing" }, &[&missing]))
        }),
        "upscaler_mode" if upscaler.is_none() => unused("running.why.needs_upscaler"),
        "upscaler_sharpening" if upscaler.is_none() => unused("running.why.sharpen_own"),
        "upscaler_sharpening" if upscaler == Some("xess") => unused("running.why.sharpen_xess"),
        "upscaler_sharpener" | "dlss_preset" if upscaler != Some("dlss") => unused("running.why.only_dlss"),
        "upscaler_sharpener" if chosen_text(s, "upscaler_sharpening") == Some("off") => unused("running.why.sharpening_off"),
        "dlss_preset" if matches!(running::standing(running::Which::RayReconstruction), Run::On(_)) => unused("running.why.preset_rr"),
        "ray_reconstruction" => match upscaler {
            Some("fsr") => Some(Reason { text: say("running.why.rr_not_with", &[&"FSR"]), cannot: false, marked: asked }),
            Some("xess") => Some(Reason { text: say("running.why.rr_not_with", &[&"XeSS"]), cannot: false, marked: asked }),
            None => unused("running.why.rr_needs_dlss"),
            // DLSS runs (NGX is up) and says it has no Ray Reconstruction.
            Some(_) if bogdy_gpu::dlss::in_use() == "dlss" && !bogdy_gpu::dlss::rr_available() => cannot(say("running.why.rr_missing", &[])),
            Some(_) if host_rt_off => unused("running.why.needs_rt"),
            Some(_) => None,
        },
        "neural_rendering_scale" if chosen_text(s, "neural_rendering") != Some("on") => unused("running.why.nr_off"),
        "neural_rendering" if asked && bogdy_gpu::dlss::nr::given_up() => cannot(super::ours_status(opt.def)),
        "neural_rendering" if upscaler.is_none() => unused("running.why.needs_upscaler"),
        // Asked for on every RTX card; before RTX 50 it is an experiment the driver may refuse.
        "neural_rendering" if before_50 => Some(Reason { text: say("running.why.nr_experimental", &[]), cannot: false, marked: asked }),
        "frame_generation" if asked && upscaler.is_none() => unused("running.why.needs_upscaler"),
        "frame_generation" if asked => left_out(s, opt.def, index(chosen(s, o))).and_then(cannot),
        "frame_generator" if !generating => unused("running.why.fg_off"),
        "frame_generator" if generator == Some(1) && dlss_fg_missing => cannot(say("running.why.fg_needs_rtx40", &[])),
        "frame_generator" if generator == Some(1) && !dlssfg::dlss_possible() => cannot(super::ours_status(opt.def)),
        "frame_generator" if generator == Some(3) && dlssfg::xess_failed() => cannot(say("running.why.xefg_failed", &[])),
        "frame_warp" if bogdy_gpu::framewarp::latewarp_dll_path().is_none() => cannot(say("running.why.warp_missing", &[])),
        "frame_warp" if generating && (matches!(generator, Some(2 | 3)) || (generator.is_none() && !dlssfg::dlss_possible())) => {
            unused("running.why.warp_fg")
        }
        "reflex" if dlssfg::xess_presents() => Some(Reason { text: say("running.why.reflex_xess", &[]), cannot: false, marked: true }),
        // Off, and on all the same: the off does nothing while DLSS generates.
        "reflex" if !asked && dlssfg::running() == Some(dlssfg::Generator::Dlss) && dlssfg::generated_each() > 0 => {
            Some(Reason { text: say("running.why.reflex_forced", &[]), cannot: false, marked: true })
        }
        "ray_tracing" if host_rt_off => unused("running.why.needs_rt"),
        _ => None,
    };
    if found.is_some() {
        return found;
    }
    // What runs says why it does not, where the row was asked for as it runs.
    let which = runs_as(key).filter(|_| !matches!(key, "upscaler_mode" | "dlss_preset" | "neural_rendering_scale" | "upscaler_sharpener"))?;
    if staged(s, o) || !asked {
        return None;
    }
    match running::standing(which) {
        Run::Held(why) if !running::passing(&why) => {
            let cannot = why == say("running.why.rt_unsupported", &[]) || why == say("running.why.reflex_missing", &[]);
            // F9 sends the player here; here the status line says why.
            let why = if why == say("running.why.stopped", &[]) || why == say("running.why.fg_unavailable", &[]) {
                super::ours_status(opt.def)
            } else {
                why
            };
            Some(Reason { text: why, cannot, marked: true })
        }
        _ => None,
    }
}

/// How row `o`'s technology stands now, for its help: what runs, why it waits,
/// or off.
fn running_now(key: &str) -> Option<(String, Rgb)> {
    use bogdy_gpu::running::State as Run;
    Some(match running::standing(runs_as(key)?) {
        Run::On(words) => (words, theme::GREEN),
        Run::Held(why) if running::passing(&why) => (why, theme::AMBER),
        Run::Held(_) => (tr("perf.not_running", "Not running").to_owned(), theme::AMBER),
        Run::Off => (bogdy_core::i18n::known("menu.choice", "off").to_owned(), theme::DIM),
    })
}

/// A file value as the panel writes it.
pub(super) fn words(text: &str) -> String {
    use bogdy_core::i18n::known;
    // What a row stands at without a choice: "default (on)", "title (2)".
    if let Some((from, value)) = text.strip_suffix(')').and_then(|t| t.split_once(" ("))
        && matches!(from, "default" | "title" | "launcher")
    {
        return format!("{}  \u{00B7}  {}", known("menu.choice", from), words(value));
    }
    match text.strip_suffix(" deg") {
        Some(degrees) => format!("{degrees}\u{00B0}"),
        None => known("menu.choice", text).to_owned(),
    }
}

/// A value's words on the panel, and whether it is not used now. `alone`:
/// without saying that nobody chose it.
fn shown_value(s: &State, o: usize, pick_shown: Pick, alone: bool) -> (String, bool) {
    let opt = &s.opts[o];
    let words = |text: &str| if alone { draft::bare(text) } else { words(text) };
    let text = opt.text(pick_shown);
    let value = pick_shown.map(|i| opt.def.choices[i].value);
    let out = output_for(s);
    match opt.def.target {
        Target::OutputSize { .. } if pick_shown.is_none() && out.0 > 0 => {
            (format!("{}  \u{00B7}  {}x{}", tr("menu.value.game_size", "Game's own"), out.0, out.1), false)
        }
        Target::UpscalerScale => {
            let Some(upscaler) = upscaler_chosen(s) else {
                return (tr("menu.value.upscaler_off", "Not used (no upscaler)").to_owned(), true);
            };
            // Unchosen, the layer renders at performance.
            let scale = value.or_else(|| opt.suggested.as_ref().map(|s| s.1)).unwrap_or(0.5);
            let code = match upscaler {
                "dlss" => bogdy_gpu::dlss::DLSS,
                "xess" => bogdy_gpu::dlss::XESS,
                _ => bogdy_gpu::dlss::FSR,
            };
            let (w, h) = bogdy_gpu::dlss::render_preview(out, scale as f32, code);
            let name = if (w, h) == out && out.0 > 0 { tr("menu.value.native", "Native, no upscaling").to_owned() } else { words(&text) };
            if out.0 == 0 {
                return (name, false);
            }
            (format!("{name}  \u{00B7}  {w}x{h}"), false)
        }
        _ if opt.def.key == "scaling_mode" => {
            if upscaler_chosen(s).is_some() {
                return (tr("menu.value.upscaler_on", "Not used (upscaler on)").to_owned(), true);
            }
            let size = text.split_once('/').and_then(|(a, b)| {
                let (a, b) = (a.parse::<u32>().ok()?, b.parse::<u32>().ok()?);
                (b > 0 && out.0 > 0).then(|| (out.0 * a / b, out.1 * a / b))
            });
            (size.map_or_else(|| words(&text), |(w, h)| format!("{text}  \u{00B7}  {w}x{h}")), false)
        }
        _ => (words(&text), false),
    }
}

/// Whether option `o`'s saved choice waits for a restart.
fn pending(s: &State, o: usize) -> bool {
    let opt = &s.opts[o];
    if opt.env.is_some() || !matches!(effective(s, o, opt.wanted), When::Start(_)) {
        return false;
    }
    if opt.def.key == "picture_mode" {
        // The console running is known; the row saying nothing is not.
        return chosen_text(s, "picture_mode").is_some_and(|chosen| {
            chosen.ends_with('s') != (bogdy_gpu::console::current() == bogdy_gpu::console::Console::SeriesS)
        });
    }
    opt.wanted != opt.running
}

/// What stands out of row `o`: staged, waiting for a restart, or not to be changed here.
fn tag(s: &State, o: usize) -> Option<Tag> {
    let opt = &s.opts[o];
    if opt.def.read_only() {
        return Some((tr("menu.badge.info", "Info"), theme::DIM));
    }
    if opt.env.is_some() {
        return Some((tr("menu.badge.locked", "Locked"), theme::DIM));
    }
    if staged(s, o) {
        return Some(match effective(s, o, chosen(s, o)) {
            When::Start(_) => (tr("menu.badge.restart", "Restart"), theme::AMBER),
            _ => (tr("menu.tag.staged", "Prepared"), theme::BRIGHT),
        });
    }
    match why_not(s, o) {
        Some(Reason { cannot: true, .. }) => return Some((tr("menu.badge.unavailable", "Unavailable"), theme::AMBER)),
        Some(Reason { marked: true, .. }) => return Some((tr("menu.badge.no_effect", "No effect"), theme::DIM)),
        _ => {}
    }
    pending(s, o).then(|| (tr("menu.badge.pending", "Next start"), theme::AMBER))
}

fn effect_line(when: When) -> (String, Rgb) {
    match when {
        When::Now => (tr("menu.effect.now", "Applies at once.").to_owned(), theme::GREEN),
        When::Reset => (
            tr("menu.effect.reset", "Applies at once; the renderer makes its resources again.").to_owned(),
            theme::BRIGHT,
        ),
        When::Start(why) => {
            let line = tr("menu.effect.start", "Saved now; applies the next time the game starts.");
            (format!("{} ({}).", line.trim_end_matches('.'), bogdy_core::i18n::known("menu.reason", why)), theme::AMBER)
        }
    }
}

/// When a row of the controls page applies, or that it takes a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Apply {
    Now,
    Restart,
    Rebind,
}

/// A row of the controls page: its name, value, when it applies and what it does.
fn control_row_view(r: ControlRow) -> (&'static str, String, Apply, &'static str) {
    let key = match r {
        ControlRow::AimSensitivity => "aim",
        ControlRow::StickSensitivity => "stick",
        ControlRow::InvertY => "invert_y",
        ControlRow::SprintMode => "sprint",
        ControlRow::KeyboardDriving => "driving",
        ControlRow::VehicleAutoCenter => "auto_center",
        ControlRow::NativeActions => "native",
        ControlRow::WheelWeaponSwitch => "wheel",
        ControlRow::AutoPadLayout => "pad_layout",
        ControlRow::PromptStyle => "prompts",
        ControlRow::ResetDefaults => "reset",
        ControlRow::Bind(i) => {
            let meta = mnk::CONTROLS[i];
            let (label, about) = control_text(&meta);
            // "(unbound)" and "(off)" are words, the rest are key names.
            let keys = mnk::format_binding(meta.key);
            let keys = if keys.starts_with('(') { words(&keys) } else { keys };
            return (label, keys, Apply::Rebind, about);
        }
    };
    let value = match r {
        ControlRow::ResetDefaults => tr("menu.value.press_enter", "Press Enter").to_owned(),
        // The figures as they are in the file, not the nearest step.
        ControlRow::AimSensitivity => format!("{:.4}", mnk::aim_sensitivity()),
        ControlRow::StickSensitivity => format!("{:.3}", mnk::stick_sensitivity()),
        _ => words(&control_choice_text(r, control_current_idx(r))),
    };
    let when = match r {
        ControlRow::PromptStyle => Apply::Restart,
        ControlRow::VehicleAutoCenter if !crate::vehicle::auto_center_hook_active() => Apply::Restart,
        _ => Apply::Now,
    };
    (bogdy_core::i18n::lookup(&format!("menu.control.{key}")).unwrap_or(key), value, when, bogdy_core::i18n::lookup(&format!("menu.control.{key}.about")).unwrap_or(""))
}

/// The generated frames a second and the multiplier reached ("40  ×2.0"),
/// counted over the same second as the game's own; one figure, for the
/// header's room on a narrow screen. A dash where the generator does not
/// count what it presents (XeSS's), "-" before a second was counted.
fn generated_figure(g: Option<metrics::Generation>) -> (&'static str, String, Rgb) {
    let label = tr("perf.fg_generated", "Generated");
    match g.map(|g| (g.generated_fps, g.multiplier)) {
        Some((Some(fps), Some(m))) => (label, format!("{fps:.0}  \u{00D7}{m:.1}"), theme::GREEN),
        Some((Some(fps), None)) => (label, format!("{fps:.0}"), theme::GREEN),
        Some(_) => (label, "\u{2014}".to_owned(), theme::DIM),
        None => (label, "-".to_owned(), theme::DIM),
    }
}

/// The last second as it was measured, for the header.
fn live() -> Vec<(&'static str, String, Rgb)> {
    let none = || tr("perf.no_data", "no data").to_owned();
    let mut out = Vec::new();
    match metrics::last_second() {
        Some(second) => {
            out.push(("FPS", format!("{:.0}", second.fps), theme::WHITE));
            out.push(("ms", format!("{:.1}", second.ms), theme::WHITE));
        }
        None => out.push(("FPS", none(), theme::DIM)),
    }
    // With frames generated, the FPS above are the game's own.
    if bogdy_gpu::dlssfg::generating() {
        out.push(generated_figure(metrics::generation()));
    }
    let colour = match vramzones::now() {
        vramzones::Zone::Critical => theme::RED,
        vramzones::Zone::Recycle | vramzones::Zone::Reduce => theme::AMBER,
        _ => theme::WHITE,
    };
    let gb = |b: u64| b as f64 / f64::from(1 << 30);
    out.push(match metrics::vram() {
        Some((used, budget)) if budget > 0 => ("VRAM", format!("{:.1} / {:.1} GB", gb(used), gb(budget)), colour),
        Some((used, _)) => ("VRAM", format!("{:.1} GB", gb(used)), colour),
        None => ("VRAM", none(), theme::DIM),
    });
    out
}

/// The side bar, header, actions and hints: what every category shows.
fn frame(s: &State, page: usize, total: usize) -> View {
    let (name_key, name, about_key, about_text) = CATEGORIES[page];
    let run = RUN_OUTPUT.lock().unwrap_or_else(|e| e.into_inner()).size;
    let mut chain = Vec::new();
    if let Some([w, h, out_w, out_h]) = bogdy_gpu::dlss::dispatch_sizes() {
        chain.push((format!("{w}x{h}"), theme::TEXT));
        // Only an upscaler of ours tells its sizes: the one that runs, whatever was chosen.
        chain.push((words(bogdy_gpu::dlss::in_use()), theme::GREEN));
        chain.push((format!("{out_w}x{out_h}"), theme::WHITE));
    } else if run.0 > 0 {
        chain.push((format!("{}x{}", run.0, run.1), theme::WHITE));
    }
    let waiting = (0..s.opts.len()).filter(|&o| s.opts[o].def.in_menu() && pending(s, o)).count();
    View {
        live: live(),
        chain,
        pending: (waiting > 0).then(|| format!("{}: {waiting}", tr("menu.restart_needed", "Restart to apply"))),
        categories: shown_pages(s)
            .into_iter()
            .map(|p| (ICONS[p], tr(CATEGORIES[p].0, CATEGORIES[p].1), p == page))
            .collect(),
        title: tr(name_key, name),
        about_title: tr(about_key, about_text),
        total,
        selected: s.menu.bar.is_none().then(|| s.menu.cursor[page].min(total.saturating_sub(1))),
        first: s.menu.top[page],
        actions: draft::actions(s),
        action: s.menu.bar,
        note: s.menu.note.clone().or_else(|| {
            let n = s.menu.draft.len();
            (n > 0).then(|| say("menu.note.waiting", &[&n]))
        }),
        hints: hints(s),
        dialog: draft::dialog_view(s),
        ..View::default()
    }
}

/// The keys that work now, of the device the player last used.
fn hints(s: &State) -> Vec<(&'static str, &'static str)> {
    let pad = s.menu.device == Device::Pad;
    let by = |pad_key: &'static str, key: &'static str| if pad { pad_key } else { key };
    let confirm = by("A", "Enter");
    let back = by("B", "Esc");
    let arrows = "\u{2190} \u{2192}";
    if s.menu.rebind.is_some() {
        return vec![
            (tr("menu.key.any", "Key / Mouse 1-5"), tr("menu.hint.bind", "assign")),
            ("Esc", tr("menu.hint.cancel", "cancel")),
            (tr("menu.key.delete", "Delete"), tr("menu.hint.clear", "clear")),
        ];
    }
    if bench::is_typing(s) {
        return vec![
            ("A-Z  0-9", tr("menu.hint.type", "write the name")),
            ("Enter", tr("menu.hint.set", "set")),
            ("Esc", tr("menu.hint.cancel", "cancel")),
        ];
    }
    if s.menu.dialog.is_some() || s.menu.edit.is_some() {
        return vec![
            (arrows, tr("menu.hint.choose", "choose")),
            (confirm, tr("menu.hint.set", "set")),
            (back, tr("menu.hint.cancel", "cancel")),
        ];
    }
    if s.menu.device == Device::Mouse {
        return vec![
            (tr("menu.key.click", "Click"), tr("menu.hint.change", "change")),
            (tr("menu.key.wheel", "Wheel"), tr("menu.hint.move", "move")),
            (tr("menu.key.right_click", "Right button"), tr("menu.hint.back", "go back")),
            (super::menu_key_name(), tr("menu.hint.close", "close")),
        ];
    }
    vec![
        ("\u{2191} \u{2193}", tr("menu.hint.move", "move")),
        (arrows, tr("menu.hint.change", "change")),
        (by("LB RB", "Tab"), tr("menu.hint.tab", "category")),
        (confirm, tr("menu.hint.choose", "choose")),
        (by("X", tr("menu.key.space", "Space")), tr("menu.hint.apply", "apply")),
        (by("Y", tr("menu.key.backspace", "Backspace")), tr("menu.hint.discard", "discard")),
        (by("B", super::menu_key_name()), tr("menu.hint.close", "close")),
    ]
}

fn controls_view(s: &State) -> View {
    let list = control_rows();
    let mut view = frame(s, CONTROLS_PAGE, list.len());
    for slot in 0..s.menu.layout().visible {
        let Some(&item) = list.get(view.first + slot) else { break };
        let selected = view.selected == Some(view.first + slot);
        let (label, value, when, _) = control_row_view(item);
        let editing = s.menu.edit.filter(|_| selected);
        let listening = selected && s.menu.rebind.is_some();
        let value = match editing {
            Some(e) => words(&control_choice_text(item, e)),
            None if listening => tr("menu.value.press_key", "Press a key...").to_owned(),
            None => value,
        };
        view.rows.push(RowView {
            label: label.to_owned(),
            value,
            control: match item {
                ControlRow::ResetDefaults => Control::Button,
                _ if control_choice_count(item) == 2 => Control::Switch(control_current_idx(item) != 0),
                _ => Control::Words,
            },
            tag: (when == Apply::Restart && selected).then(|| (tr("menu.badge.restart", "Restart"), theme::AMBER)),
            arrows: control_choice_count(item) > 0,
            editing: editing.is_some() || listening,
            ..RowView::default()
        });
    }
    let Some(&item) = list.get(s.menu.cursor[CONTROLS_PAGE]) else { return view };
    let (label, _, _, about) = control_row_view(item);
    view.help.name = label.to_owned();
    view.help.about = about.to_owned();
    view.help.effect = Some(if s.menu.rebind.is_some() {
        (say("menu.effect.listening", &[]), theme::AMBER)
    } else if let ControlRow::Bind(i) = item {
        let usual = mnk::CONTROLS[i].default_text;
        let usual = if usual == "none" { words("unbound") } else { usual.to_owned() };
        (say("menu.effect.bind", &[&usual]), theme::GREEN)
    } else {
        (say("menu.effect.controls", &[]), theme::GREEN)
    });
    let status = match mnk::bindings_path() {
        Some(p) => say("menu.status.bindings_file", &[&file_name(&p)]),
        None => say("menu.status.mnk_off", &[]),
    };
    view.help.status = Some((status, theme::DIM));
    view
}

/// Where a percentage is among the row's choices, 0 to 1; `None` for other rows.
fn level(opt: &Opt, pick: Pick) -> Option<f32> {
    let percent = |text: &str| text.strip_suffix('%')?.parse::<f32>().ok();
    let all: Option<Vec<f32>> = opt.def.choices.iter().map(|c| percent(c.text)).collect();
    let (least, most) = all?.into_iter().fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(v), b.max(v)));
    let now = pick.map(|i| opt.def.choices[i].text).or(opt.def.target.layer_default()).and_then(percent)?;
    (most > least).then(|| (now - least) / (most - least))
}

fn settings_view(s: &State) -> View {
    let page = s.menu.page;
    let list = on_page(s, page);
    let mut view = frame(s, page, list.len());
    for slot in 0..s.menu.layout().visible {
        let Some(&o) = list.get(view.first + slot) else { break };
        let opt = &s.opts[o];
        let edit = s.menu.edit.filter(|_| view.selected == Some(view.first + slot));
        let shown = edit.map_or_else(|| chosen(s, o), pick);
        let (value, unused) = match &opt.env {
            Some((text, _)) => (words(text), true),
            // While choosing, the automatic one says what it is.
            None => shown_value(s, o, shown, edit.is_none()),
        };
        let control = if opt.def.target == Target::FirstPersonFov {
            // Like the launcher, the leftmost stop restores the game's own FOV.
            Control::Slider(index(shown) as f32 / opt.def.choices.len() as f32)
        } else if is_switch(opt.def) {
            let env = opt.env.as_ref().map(|e| e.1 != 0.0);
            Control::Switch(env.unwrap_or_else(|| is_on(opt, shown)))
        } else {
            level(opt, shown).map_or(Control::Words, Control::Level)
        };
        view.rows.push(RowView {
            label: label(opt.def).to_owned(),
            group: GROUPS.iter().find(|g| g.0 == opt.def.key).map(|g| tr(g.1, g.2)),
            value,
            tag: tag(s, o),
            arrows: !locked(opt) && !matches!(control, Control::Slider(_)),
            control,
            editing: edit.is_some(),
            staged: staged(s, o),
            quiet: unused || (shown.is_none() && !staged(s, o)) || why_not(s, o).is_some_and(|r| r.marked),
        });
    }
    if let Some(&o) = list.get(s.menu.cursor[page]) {
        view.help = option_help(s, o);
    }
    view
}

/// What option `o` does, where it stands and when a change applies.
fn option_help(s: &State, o: usize) -> Help {
    let opt = &s.opts[o];
    let mut facts = Vec::new();
    let mut fact = |key, en, value: String, colour| facts.push((tr(key, en).to_owned(), value, colour));
    let value = |pick| shown_value(s, o, pick, true).0;
    if let Some((text, _)) = &opt.env {
        fact("menu.fact.active", "In use", words(text), theme::WHITE);
    } else {
        if opt.def.key != "picture_mode" {
            fact("menu.fact.active", "In use", value(opt.running), theme::WHITE);
        }
        // What the runtime says, not the choice.
        if let Some((words, colour)) = running_now(opt.def.key) {
            fact("menu.fact.running", "Running now", words, colour);
        }
        if opt.wanted != opt.running {
            fact("menu.fact.saved", "Saved, after a restart", value(opt.wanted), theme::AMBER);
        }
    }
    if staged(s, o) {
        fact("menu.fact.staged", "Prepared, not applied", value(chosen(s, o)), theme::BRIGHT);
    }
    if let Some(advice) = optimize::advice_for(s, opt.def.key) {
        fact("menu.fact.advice", "Recommended (Balanced)", advice, theme::GREEN);
    }
    fact("menu.fact.by", "Chosen by", draft::chosen_by(s, o).to_owned(), theme::TEXT);
    if matches!(opt.def.key, "upscaler" | "dlss_preset" | "frame_generator" | "ray_reconstruction") {
        for (name, version) in bogdy_gpu::dlls::loaded() {
            facts.push((name.to_owned(), version, theme::TEXT));
        }
    }
    let to = s.menu.edit.map_or_else(|| chosen(s, o), pick);
    let effect = match (&opt.env, opt.def.env) {
        (Some((text, _)), Some(var)) => (bogdy_core::i18n::format("menu.fixed_by_launcher", &[&var, text]), theme::DIM),
        _ => effect_line(effective(s, o, to)),
    };
    let status = if s.manager.is_none() && opt.def.target.in_block() {
        (say("menu.status.no_hooks", &[]), theme::RED)
    } else {
        (super::ours_status(opt.def), theme::DIM)
    };
    let reason = match why_not(s, o) {
        Some(r) => Some((r.text, if r.cannot { theme::AMBER } else { theme::TEXT })),
        None if pending(s, o) && opt.env.is_none() => Some((say("running.why.restart", &[]), theme::AMBER)),
        None => None,
    };
    // A reason that is the status already is said once.
    let status = Some(status).filter(|st| reason.as_ref().is_none_or(|r| r.0 != st.0));
    Help { name: label(opt.def).to_owned(), about: about(opt.def).to_owned(), facts, effect: Some(effect), status, reason, ..Help::default() }
}

/// The panel for the menu as it stands, shown from the next present.
fn show(s: &mut State) {
    s.menu.drawn = Some(Instant::now());
    overlay::show_scene(panel(s));
}

/// The menu as it stands, drawn.
fn panel(s: &mut State) -> Scene {
    let page = s.menu.page;
    let layout = s.menu.layout();
    // The list scrolls to the cursor, however it moved; a list that became
    // shorter keeps it inside.
    let at = s.menu.cursor[page].min(row_count(s, page).saturating_sub(1));
    s.menu.cursor[page] = at;
    let top = &mut s.menu.top[page];
    *top = (*top).clamp((at + 1).saturating_sub(layout.visible), at);
    let previous = s.menu.slider.take();
    let view = match page {
        CONTROLS_PAGE => controls_view(s),
        OPTIMIZE_PAGE => optimize::view(s),
        BENCH_PAGE => bench::view(s),
        _ => {
            let list = on_page(s, page);
            // The slider takes the mouse while its row is shown and no other
            // value is being chosen.
            let found = (s.menu.top[page]..list.len().min(s.menu.top[page] + layout.visible))
                .find(|&row| s.opts[list[row]].def.target == Target::FirstPersonFov)
                .filter(|&row| row == at || s.menu.edit.is_none())
                .filter(|&row| !locked(&s.opts[list[row]]) && s.menu.dialog.is_none());
            if let Some(row) = found {
                s.menu.slider = Some(previous.unwrap_or_else(|| fov::Slider::new(row, list[row])));
            }
            if let Some(slider) = &mut s.menu.slider {
                slider.slot = slider.row - s.menu.top[page];
            }
            settings_view(s)
        }
    };
    s.menu.shown =
        Shown { categories: view.categories.len(), rows: view.rows.len(), actions: view.actions.len(), buttons: draft::buttons(s) };
    view::draw(layout, &view)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open_menu() -> State {
        State {
            path: Default::default(),
            file: crate::settings::file::File::parse(""),
            opts: Vec::new(),
            menu: Menu { open: true, ..Menu::default() },
            manager: None,
            live: false,
            applied: false,
        }
    }

    /// The English catalog is the tables' own text, and no row, reason,
    /// choice or control is without its text (the core's test holds the
    /// Spanish catalog to the English one).
    #[test]
    fn the_catalogs_have_every_text_of_the_menu() {
        use bogdy_core::i18n::{known, lookup, slug};
        for def in bogdy_game::settings::offered() {
            assert_eq!(lookup(&format!("setting.{}.label", def.key)), Some(def.label), "{}", def.key);
            assert_eq!(lookup(&format!("setting.{}.about", def.key)), Some(def.about), "{}", def.key);
            if let When::Start(why) = def.when {
                assert!(lookup(&format!("menu.reason.{}", slug(why))).is_some(), "{why}");
            }
            for text in def.choices.iter().map(|c| c.text).chain(def.target.layer_default()) {
                // Figures, sizes and the names of buttons and models stay.
                let name = text.len() <= 2 || text.trim_start_matches(['-', '+']).starts_with(|c: char| c.is_ascii_digit()) && !text.contains("level");
                let mode = format!("menu.choice.picture_mode.{}", text.replace('-', "_"));
                assert!(name || lookup(&mode).is_some() || lookup(&format!("menu.choice.{}", slug(text))).is_some(), "{}: {text}", def.key);
            }
        }
        for meta in mnk::CONTROLS {
            assert_eq!(control_text(meta), (meta.label, meta.about));
            let key = format!("bind.{}.about", meta.key.to_ascii_lowercase());
            assert_eq!(lookup(&key), Some(meta.about));
        }
        for row in control_rows() {
            let (label, _, _, about) = control_row_view(row);
            assert!(label.starts_with(char::is_uppercase) && !about.is_empty(), "{row:?}");
        }
        assert_ne!(known("menu.reason", XESS_WHY), "");
        assert!(lookup(&format!("menu.reason.{}", slug(STREAMLINE_WHY))).is_some(), "{STREAMLINE_WHY}");
        assert_eq!(words("default (DLSS where the card has it, else FSR)"), "Default  \u{00B7}  DLSS, else FSR");
        assert_eq!(words("90 deg"), "90\u{00B0}");
    }

    #[test]
    fn automatic_pad_layout_is_one_switch_outside_the_action_list() {
        let rows = control_rows();
        assert_eq!(rows.iter().filter(|r| matches!(r, ControlRow::AutoPadLayout)).count(), 1);
        assert_eq!(control_choice_count(ControlRow::AutoPadLayout), 2);
        assert_eq!(control_choice_text(ControlRow::AutoPadLayout, 0), "off");
        assert_eq!(control_choice_text(ControlRow::AutoPadLayout, 1), "on");
        assert!(!mnk::CONTROLS.iter().any(|m| m.key == "AutoPadLayout"));
    }

    #[test]
    fn close_returns_gameplay_at_the_deadline_and_tracks_only_the_original_press() {
        for (action, keys) in [(TOGGLE, &[0x79][..]), (BACK, &[0x1b][..]), (PAD_BACK, &[][..])] {
            let mut s = open_menu();
            // Controls accepts Back without a settings file or picture rows.
            s.menu.page = CONTROLS_PAGE;
            assert!(poll(&mut s, action, true, keys));
            assert!(!s.menu.open);
            assert!(poll(&mut s, action, true, keys));
            s.menu.swallow.as_mut().unwrap().deadline = Instant::now();
            let mut moving = keys.to_vec();
            moving.push(b'W');
            assert!(!poll(&mut s, action | UP, true, &moving));
            assert_eq!(s.menu.swallow.as_ref().unwrap().sources, action);
            assert!(!poll(&mut s, UP, true, b"W"));
            assert!(s.menu.swallow.is_none());
            assert!(!poll(&mut s, 0, false, &[]));
            assert!(!poll(&mut s, BACK, true, &[0x1b]));
        }
    }

    #[test]
    fn closing_back_follows_only_continuous_visible_connections() {
        use crate::modules::gameinput::back_sample;
        let sample = |reports: &[(u64, bool)]| back_sample(true, Some((1, true)), true, reports);
        let hid = sample(&[(8, true)]);
        let replaced = sample(&[(7, true), (8, false)]);
        let disconnected = sample(&[(7, true)]);
        let overlap = back_sample(false, Some((1, true)), false, &[(8, true)]);
        let host = back_sample(false, Some((1, true)), false, &[]);
        let script = back_sample(false, None, true, &[]);
        let script_on_idle_pad = back_sample(false, Some((1, false)), true, &[]);
        assert_eq!(script_on_idle_pad.held, SCRIPT_BACK);
        let both = back_sample(false, Some((1, true)), true, &[]);
        assert_eq!(hid.held, PAD_BACK << 4);
        assert_eq!(sample(&[(7, false), (8, true)]).held, 0);
        assert_eq!(both.held, PAD_BACK | SCRIPT_BACK);
        assert_eq!(overlap.held, PAD_BACK | (PAD_BACK << 4));
        let read = |s: &mut State, b: BackPads| poll_with_pad_ids(s, b.held, b.held != 0, &[], b.ids);
        for (first, next, last, taken) in [
            (hid, hid, hid, true),
            (hid, replaced, replaced, false),
            (hid, replaced, hid, false),
            (hid, disconnected, disconnected, false),
            (overlap, host, host, true),
            (overlap, hid, hid, true),
            (host, both, script, false),
            (script, both, host, false),
            (script_on_idle_pad, both, host, false),
            (both, script, script, true),
            (host, host, back_sample(false, Some((2, true)), false, &[]), false),
            (both, hid, hid, false),
        ] {
            let mut s = open_menu();
            s.menu.page = CONTROLS_PAGE;
            assert!(read(&mut s, first));
            assert!(!s.menu.open);
            s.menu.swallow.as_mut().unwrap().deadline = Instant::now() + Duration::from_secs(3600);
            assert!(read(&mut s, next));
            s.menu.swallow.as_mut().unwrap().deadline = Instant::now();
            assert!(!read(&mut s, last));
            assert_eq!(s.menu.swallow.is_some(), taken, "{first:?} -> {next:?} -> {last:?}");
        }
    }

    fn poll_back(s: &mut State, sources: u32) -> bool {
        let keys: &[u8] = if sources & BACK != 0 { &[0x1b] } else { &[] };
        poll(s, sources, sources != 0, keys)
    }

    #[test]
    fn back_handoff_without_a_neutral_poll_keeps_only_the_grace_period() {
        for (first, second) in [(BACK, PAD_BACK), (PAD_BACK, BACK), (PAD_BACK, PAD_BACK << 1)] {
            let mut s = open_menu();
            s.menu.page = CONTROLS_PAGE;
            assert!(poll_back(&mut s, first));
            assert!(!s.menu.open);
            assert!(poll_back(&mut s, second));
            s.menu.swallow.as_mut().unwrap().deadline = Instant::now();
            assert!(!poll_back(&mut s, second));
            assert!(s.menu.swallow.is_none());
        }
    }

    #[test]
    fn back_handoff_during_overlap_waits_only_for_continuous_closing_presses() {
        for (first, second) in [(BACK, PAD_BACK), (PAD_BACK, BACK), (PAD_BACK << 4, PAD_BACK << 1)] {
            let mut s = open_menu();
            s.menu.page = CONTROLS_PAGE;
            assert!(poll_back(&mut s, first));
            s.menu.swallow.as_mut().unwrap().deadline = Instant::now();
            assert!(!poll_back(&mut s, first | second));
            assert_eq!(s.menu.swallow.as_ref().unwrap().sources, first);
            assert!(!poll_back(&mut s, second));
            assert!(s.menu.swallow.is_none());

            // Both closed together. Once released, the first button cannot
            // take over again when the second is finally released.
            let mut s = open_menu();
            s.menu.page = CONTROLS_PAGE;
            assert!(poll_back(&mut s, first | second));
            s.menu.swallow.as_mut().unwrap().deadline = Instant::now();
            assert!(!poll_back(&mut s, second));
            assert!(!poll_back(&mut s, first | second));
            assert_eq!(s.menu.swallow.as_ref().unwrap().sources, second);
            assert!(!poll_back(&mut s, first));
            assert!(s.menu.swallow.is_none());
        }
    }

    #[test]
    fn back_handoff_does_not_turn_edit_cancel_into_a_second_navigation_press() {
        let mut s = open_menu();
        // Redraw an in-memory settings row without loading live bindings.
        s.opts = crate::settings::options(&s.path, &s.file);
        // (Page 1 is upscaling here; reflection quality is under Untested.)
        s.opts.retain(|o| o.def.key == "upscaler");
        s.menu.page = 1;
        s.menu.edit = Some(0);
        assert!(poll_back(&mut s, PAD_BACK));
        assert!(s.menu.open && s.menu.edit.is_none());
        let mut ids = [0; BACK_PADS];
        ids[0] = 7;
        assert!(poll_with_pad_ids(&mut s, PAD_BACK, true, &[], ids));
        assert!(s.menu.open);
        assert!(poll_back(&mut s, PAD_BACK | BACK));
        assert!(poll_back(&mut s, BACK));
        assert!(s.menu.open);
        assert!(poll_back(&mut s, 0));
        assert!(poll_back(&mut s, BACK));
        assert!(!s.menu.open);
    }

    #[test]
    fn a_neutral_poll_releases_immediately_but_drift_and_unrelated_holds_are_bounded() {
        let mut s = open_menu();
        assert!(poll(&mut s, TOGGLE, true, &[0x79]));
        assert!(!poll(&mut s, 0, false, &[]));
        assert!(!poll(&mut s, 0, true, b"W"));

        // A trigger or mild drift contributes only to "anything". Larger
        // left-stick drift also contributes a menu direction.
        for (held, keys) in [(0, &[][..]), (UP, &[][..]), (0, &b"W"[..]), (BACK, &[0x1b][..])] {
            let mut s = open_menu();
            assert!(poll(&mut s, TOGGLE | held, true, &[0x79]));
            assert!(poll(&mut s, held, true, keys));
            s.menu.swallow.as_mut().unwrap().deadline = Instant::now();
            assert!(!poll(&mut s, held, true, keys));
            assert!(s.menu.swallow.is_none());
            assert!(!poll(&mut s, held, true, keys));
        }
    }

    #[test]
    fn reopening_cancels_the_previous_hold_and_a_new_back_press_is_not_the_old_one() {
        let mut s = open_menu();
        assert!(poll(&mut s, TOGGLE, true, &[0x79]));
        assert!(poll(&mut s, 0, true, &[]));
        assert!(poll(&mut s, TOGGLE, true, &[0x79]));
        assert!(s.menu.open && s.menu.swallow.is_none());
        assert!(poll(&mut s, 0, false, &[]));
        s.menu.page = CONTROLS_PAGE;
        assert!(poll(&mut s, PAD_BACK, true, &[]));
        assert!(poll(&mut s, 0, true, &[]));
        s.menu.swallow.as_mut().unwrap().deadline = Instant::now();
        assert!(!poll(&mut s, PAD_BACK, true, &[]));
    }

    #[test]
    fn escape_cancels_even_when_confirm_releases_in_the_same_poll() {
        for confirm in [0, CONFIRM] {
            let mut s = open_menu();
            s.menu.rebind = Some(Rebind { control_idx: 0, wait_release: true, ignored: Vec::new() });
            assert!(poll(&mut s, CONFIRM, true, &[0x0d]));
            assert!(poll(&mut s, confirm | BACK, true, &[0x1b]));
            assert!(s.menu.open && s.menu.rebind.is_none());
            assert_eq!(s.menu.note.as_deref(), Some("Rebind cancelled."));
            assert!(poll(&mut s, BACK, true, &[0x1b, b'K']));
            assert!(s.menu.open && s.menu.rebind.is_none());
        }
    }

    #[test]
    fn escape_beats_a_fresh_key_and_click_on_release_or_during_rebind() {
        use windows_sys::Win32::UI::WindowsAndMessaging::WM_LBUTTONDOWN;

        // The bindings store and mouse queue are process-wide. An empty file
        // loads built-in defaults. Block the atomic writer even on regression.
        const CHILD: &str = "SUSPECT_TEST_REBIND_ESCAPE";
        let Some(root) = std::env::var_os(CHILD) else {
            let root = std::env::temp_dir().join(format!("bogdy-rebind-{}", std::process::id()));
            std::fs::create_dir(&root).unwrap();
            let path = root.join("bindings.ini");
            std::fs::File::create_new(&path).unwrap();
            let blocker = path.with_extension("ini.new");
            std::fs::create_dir(&blocker).unwrap();
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", std::thread::current().name().unwrap(), "--nocapture"])
                .env(CHILD, &root)
                .env("SUSPECT_MNK", "1")
                .env("SUSPECT_MNK_BINDINGS", &path)
                .env("SUSPECT_DATA_DIR", &path)
                .output();
            std::fs::remove_dir(blocker).unwrap();
            std::fs::remove_file(path).unwrap();
            std::fs::remove_dir(root).unwrap();
            let output = output.unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && stdout.contains("1 passed;"),
                "{stdout}{}",
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        };
        let root = std::path::PathBuf::from(root);
        let path = root.join("bindings.ini");
        assert_eq!(root.parent(), Some(std::env::temp_dir().as_path()));
        assert_eq!(std::env::var_os("SUSPECT_MNK_BINDINGS").as_deref(), Some(path.as_os_str()));
        assert!(path.is_file() && path.with_extension("ini.new").is_dir());
        assert_eq!(mnk::bindings_path(), Some(path));

        for (capturing, click) in [(false, false), (true, false), (true, true)] {
            let mut s = open_menu();
            s.menu.page = CONTROLS_PAGE;
            s.menu.cursor[CONTROLS_PAGE] = control_rows()
                .iter()
                .position(|r| matches!(r, ControlRow::Bind(0)))
                .unwrap();
            assert!(poll(&mut s, CONFIRM, true, &[0x0d, b'W']));
            assert!(s.menu.rebind.as_ref().unwrap().wait_release);
            if capturing {
                assert!(poll(&mut s, 0, true, b"W"));
                assert!(!s.menu.rebind.as_ref().unwrap().wait_release);
            }
            if click {
                assert_eq!(mnk::window_message(std::ptr::null_mut(), WM_LBUTTONDOWN, 0, 0), Some(0));
            }
            // K precedes Escape so ordinary first-key selection would try to save.
            assert!(poll(&mut s, BACK, true, &[b'W', b'K', 0x1b]));
            assert!(s.menu.open && s.menu.rebind.is_none());
            // A save attempt, including a failed one, reports a different note.
            assert_eq!(s.menu.note.as_deref(), Some("Rebind cancelled."));
            assert_eq!(mnk::take_rebind_mouse_vk(), None);
            assert!(poll(&mut s, BACK, true, &[b'W', b'K', 0x1b]));
            assert!(s.menu.open);

            // Start another edit without releasing W or K. Neither key nor
            // the cancelled click may complete it, even after both keys lift.
            assert!(poll(&mut s, CONFIRM, true, &[0x0d, b'W', b'K']));
            assert!(poll(&mut s, 0, true, b"WK"));
            assert!(poll(&mut s, 0, true, b"WK"));
            assert!(poll(&mut s, 0, false, &[]));
            let rb = s.menu.rebind.as_mut().unwrap();
            assert!(!rb.wait_release);
            assert_eq!(rb.next_key(b"K"), Some(b'K'));
            assert!(poll(&mut s, BACK, true, &[0x1b]));
            assert_eq!(s.menu.note.as_deref(), Some("Rebind cancelled."));
        }
    }

    #[test]
    fn rebind_ignores_preexisting_keys_and_f10_can_always_close() {
        let mut s = open_menu();
        s.menu.rebind = Some(Rebind { control_idx: 0, wait_release: true, ignored: Vec::new() });
        assert!(poll(&mut s, CONFIRM, true, &[0x0d, b'W']));
        assert!(poll(&mut s, 0, true, b"W"));
        let rb = s.menu.rebind.as_mut().unwrap();
        assert!(!rb.wait_release);
        assert_eq!(rb.next_key(b"W"), None);
        assert_eq!(rb.next_key(&[b'W', 0x10, b'K']), Some(b'K'));
        assert_eq!(rb.next_key(&[]), None);
        assert_eq!(rb.next_key(b"W"), Some(b'W'));
        // Escape cancels the rebind. A held Escape must not close the menu too.
        assert!(poll(&mut s, BACK, true, &[0x1b]));
        assert!(s.menu.open && s.menu.rebind.is_none());
        assert!(poll(&mut s, BACK, true, &[0x1b]));
        assert!(s.menu.open);
        assert!(poll(&mut s, BACK | TOGGLE, true, &[0x1b, 0x79]));
        assert!(!s.menu.open);
        for wait_release in [false, true] {
            let mut s = open_menu();
            s.menu.rebind = Some(Rebind { control_idx: 0, wait_release, ignored: Vec::new() });
            assert!(poll(&mut s, CONFIRM | TOGGLE, true, &[0x0d, 0x79]));
            assert!(!s.menu.open && s.menu.rebind.is_none());
            s.menu.swallow.as_mut().unwrap().deadline = Instant::now();
            assert!(!poll(&mut s, TOGGLE, true, &[0x79]));
            assert_eq!(s.menu.swallow.as_ref().unwrap().sources, TOGGLE);
            assert!(!poll(&mut s, CONFIRM, true, &[0x0d]));
        }
    }

    #[test]
    fn reflection_quality_waits_for_restart_in_both_directions() {
        use crate::settings::{BLOCK_SIZE, applying, load};
        use std::sync::atomic::Ordering;

        // load and applying touch process-wide settings shared with other tests.
        const CHILD: &str = "SUSPECT_TEST_REFLECTION_RESTART";
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", std::thread::current().name().unwrap(), "--nocapture"])
                .env(CHILD, "1")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && stdout.contains("1 passed;"),
                "{stdout}{}",
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }

        let root = std::env::temp_dir().join(format!("bogdy-reflections-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("settings.ini");
        std::fs::write(&path, "[untested]\nreflection_quality = default\n").unwrap();
        let apply = |title: i32| {
            let mut block = [0u8; BLOCK_SIZE];
            block[0x4c4..0x4c8].copy_from_slice(&title.to_le_bytes());
            // SAFETY: this test owns a complete, writable settings block.
            unsafe { applying(block.as_mut_ptr()) };
            i32::from_le_bytes(block[0x4c4..0x4c8].try_into().unwrap())
        };
        load(path.clone());
        assert_eq!(apply(0), 0);
        for (actions, saved, title, current, next) in [
            (&[LEFT][..], "ultra", 0, 0, 3),
            (&[RIGHT, RIGHT][..], "low", 1, 3, 0),
            (&[LEFT][..], "default", 1, 0, 1),
        ] {
            {
                let mut guard = state();
                let s = guard.as_mut().unwrap();
                s.live = true;
                s.menu.page = UNTESTED_PAGE;
                let rows = on_page(s, UNTESTED_PAGE);
                let row = rows.iter()
                    .position(|&i| s.opts[i].def.key == "reflection_quality")
                    .unwrap();
                s.menu.cursor[UNTESTED_PAGE] = row;
                act_on(s, CONFIRM);
                for &action in actions {
                    act_on(s, action);
                }
                act_on(s, CONFIRM);
                assert_eq!(tag(s, rows[row]).unwrap().0, "Restart", "staged only");
                act_on(s, APPLY);
                assert!(s.menu.dialog.is_some(), "a change for the next start asks first");
                act_on(s, CONFIRM);
                assert!(s.menu.dialog.is_none() && s.menu.draft.is_empty());
                let opt = &s.opts[rows[row]];
                assert_eq!(tag(s, rows[row]).unwrap().0, "Next start");
                assert_ne!(opt.wanted, opt.running);
                assert_eq!(opt.queued, None);
                assert!(!QUEUED.load(Ordering::Acquire));
            }
            assert_eq!(apply(title), current);
            assert_eq!(
                std::fs::read_to_string(&path).unwrap(),
                format!("[untested]\nreflection_quality = {saved}\n")
            );
            load(path.clone());
            assert_eq!(apply(1), next);
        }

        let mut guard = state();
        let s = guard.as_mut().unwrap();
        s.live = true;
        for (key, when) in [("mirror_quality", When::Reset), ("particle_quality", When::Now)] {
            let i = s.opts.iter().position(|o| o.def.key == key).unwrap();
            assert_eq!(s.opts[i].when(s.live), when);
            change(s, i, Some(1));
            assert_eq!(s.opts[i].queued, Some(Some(1)));
            assert!(QUEUED.swap(false, Ordering::AcqRel));
        }
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(root).unwrap();
    }

    #[test]
    fn rain_fix_changes_live_and_reset_restores_the_launcher_default() {
        let mut s = open_menu();
        s.path = std::env::temp_dir().join(format!("bogdy-rain-menu-{}.ini", std::process::id()));
        let contents = "[picture]\nrain_fix = default\n; keep\n";
        std::fs::write(&s.path, contents).unwrap();
        s.file = crate::settings::file::File::parse(contents);
        s.opts = crate::settings::options(&s.path, &s.file);
        let i = s.opts.iter().position(|o| o.def.target == Target::RainFix).unwrap();
        // The picture page here (VODKA has no ordered pages: its first is the picture one).
        assert!(on_page(&s, category(s.opts[i].def)).contains(&i));
        assert_eq!(s.opts[i].when(false), When::Now);
        assert_eq!(s.opts[i].written(), None);
        for (pick, expected) in [(Some(1), Some(true)), (Some(0), Some(false)), (None, None)] {
            change(&mut s, i, pick);
            assert_eq!(crate::settings::rain_fix(), expected);
            let saved = std::fs::read_to_string(&s.path).unwrap();
            assert!(saved.contains("; keep"));
            let reread = crate::settings::options(&s.path, &crate::settings::file::File::parse(&saved));
            assert_eq!(reread[i].running, pick);
        }
        std::fs::remove_file(s.path).unwrap();
    }

    #[test]
    fn neural_rendering_round_trips_launcher_and_f10_choices() {
        use crate::settings::options;
        use bogdy_gpu::dlss::nr;

        let mut s = open_menu();
        s.path = std::env::temp_dir().join(format!("bogdy-nr-menu-{}.ini", std::process::id()));
        let launcher = "[picture]\nneural_rendering = off\nneural_rendering_scale = 75%\n; keep\n";
        std::fs::write(&s.path, launcher).unwrap();
        s.file = crate::settings::file::File::parse(launcher);
        s.opts = options(&s.path, &s.file);
        let find = |target| s.opts.iter().position(|o| o.def.target == target).unwrap();
        let on = find(Target::NeuralRendering);
        let scale = find(Target::NeuralRenderingScale);
        for index in [on, scale] {
            let opt = &s.opts[index];
            assert!(on_page(&s, 1).contains(&index));
            assert!(opt.def.about.len() <= 200, "{}", opt.def.about);
            assert_eq!(opt.when(false), When::Now);
            crate::settings::ours(opt.def, opt.written());
        }
        assert!(!nr::asked());
        assert_eq!(nr::scale(), 0.75);
        change(&mut s, on, Some(1));
        change(&mut s, scale, Some(2));
        assert!(nr::asked());
        assert_eq!(nr::scale(), 0.5);
        assert!(nr::status().chars().count() <= 74);
        let saved = std::fs::read_to_string(&s.path).unwrap();
        assert!(saved.contains("; keep"));
        let reread = options(&s.path, &crate::settings::file::File::parse(&saved));
        assert_eq!(reread[on].written(), Some(1.0));
        assert_eq!(reread[scale].written(), Some(0.5));
        change(&mut s, on, None);
        change(&mut s, scale, None);
        assert!(!nr::asked());
        assert_eq!(nr::scale(), 1.0);
        std::fs::remove_file(s.path).unwrap();
    }

    /// The screen effects' help texts carry their warnings: each is short
    /// enough to be shown whole in the detail card's three lines.
    #[test]
    fn the_screen_effects_help_fits_the_panel() {
        for key in ["depth_of_field", "vignette", "aim_vignette", "dark_edges", "heat_haze"] {
            let def = bogdy_game::settings::SETTINGS.iter().find(|s| s.key == key).expect(key);
            assert!(def.about.len() <= 200, "{key}: {}", def.about);
            assert!(def.about.starts_with("Experimental"), "{key}");
        }
    }

    #[test]
    fn every_offered_row_is_in_one_category_and_the_ordered_keys_exist() {
        use bogdy_game::settings::SETTINGS;
        assert!((0..PAGE_COUNT).all(|p| SIDE.contains(&p)), "every category is in the side bar");
        for (key, ..) in GROUPS {
            assert!(SETTINGS.iter().any(|s| s.key == key), "no row {key}");
        }
        for keys in ORDERED {
            for &key in keys {
                assert!(SETTINGS.iter().any(|s| s.key == key), "no row {key}");
            }
        }
        for def in SETTINGS.iter().filter(|s| s.in_menu()) {
            let page = category(def);
            assert!(page < PAGE_COUNT && ![CONTROLS_PAGE, OPTIMIZE_PAGE, BENCH_PAGE].contains(&page), "{}", def.key);
        }
        let display = SETTINGS.iter().find(|s| s.key == "resolution").unwrap();
        assert_eq!(category(display), 0);
    }

    /// The menu in both languages, written to `SUSPECT_UI_SNAPSHOT`.
    #[test]
    fn snapshot_of_the_menu() {
        use crate::settings::load;
        const CHILD: &str = "SUSPECT_TEST_MENU_SNAPSHOT";
        let Some(language) = std::env::var_os(CHILD) else {
            for language in ["en", "es"] {
                let output = std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", std::thread::current().name().unwrap(), "--nocapture"])
                    .env(CHILD, language)
                    .env("SUSPECT_LANGUAGE", language)
                    .env("SUSPECT_MNK_BINDINGS", std::env::temp_dir().join(format!("bogdy-snapshot-bindings-{}.ini", std::process::id())))
                    .output()
                    .unwrap();
                let stdout = String::from_utf8_lossy(&output.stdout);
                assert!(
                    output.status.success() && stdout.contains("1 passed;"),
                    "{stdout}{}",
                    String::from_utf8_lossy(&output.stderr)
                );
            }
            return;
        };
        let language = language.to_string_lossy().into_owned();
        let root = std::env::temp_dir().join(format!("bogdy-snapshot-{}-{language}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("settings.ini");
        std::fs::write(&path, "[picture]\nresolution = 1920x1080\nupscaler = dlss\nupscaler_mode = balanced\nframe_generation = off\n[monitor]\nmonitor = compact\n").unwrap();
        load(path);
        bogdy_core::i18n::set_language(Some(&language));
        // An RTX 3070 as this edition's own PC reports it (simulated here).
        optimize::pretend(bogdy_gpu::hardware::Hardware {
            gpu: "NVIDIA GeForce RTX 3070".into(),
            nvidia: true,
            driver: Some("621.47".into()),
            vram: 8 << 30,
            budget: Some(7194 << 20),
            resizable_bar: Some(false),
            threads: 12,
            ..Default::default()
        });
        let mut guard = state();
        let s = guard.as_mut().unwrap();
        s.live = true;
        s.menu.open = true;
        s.menu.has_stable = true;
        let results: Vec<_> = [(24.0, "20261217-180102"), (20.0, "20261217-181404")]
            .into_iter()
            .map(|(ms, stem)| {
                let (mut b, _) = crate::benchmark::tests::simulated(ms, "Vice City");
                b.stem = stem.to_owned();
                b
            })
            .collect();
        type Case = (&'static str, usize, fn(&mut State));
        let cases: [Case; 10] = [
            ("display", 0, |_| {}),
            ("upscaling", 1, |s| {
                act_on(s, CONFIRM);
                act_on(s, RIGHT);
            }),
            // A row that does nothing as it stands, and says why.
            ("reason", 1, |s| {
                let list = on_page(s, 1);
                s.menu.cursor[1] = list.iter().position(|&o| s.opts[o].def.key == "neural_rendering_scale").unwrap_or(0);
            }),
            ("staged", 1, |s| {
                s.menu.cursor[1] = 1;
                act_on(s, LEFT);
                s.menu.device = Device::Pad;
            }),
            ("restart", 0, |s| {
                stage(s, 0, Some(0));
                let o = s.opts.iter().position(|o| o.def.key == "resolution").unwrap();
                stage(s, o, Some(1));
                draft::request_apply(s);
            }),
            ("controls", CONTROLS_PAGE, |s| s.menu.cursor[CONTROLS_PAGE] = 12),
            ("monitor", MONITOR_PAGE, |_| {}),
            ("optimize", OPTIMIZE_PAGE, |_| {}),
            ("textures", 5, |_| {}),
            ("bench", BENCH_PAGE, |s| s.menu.cursor[BENCH_PAGE] = 3),
        ];
        // 1080p, 1440p, ultrawide and a 4:3 screen.
        for (size, name) in [((1920, 1080), ""), ((2560, 1440), "-1440p"), ((3440, 1440), "-ultrawide"), ((1280, 960), "-narrow"), ((1280, 720), "-720p")] {
            RUN_OUTPUT.lock().unwrap().size = size;
            for (case, page, prepare) in cases {
                s.menu.page = page;
                (s.menu.draft, s.menu.dialog, s.menu.edit, s.menu.bar, s.menu.note) = (Vec::new(), None, None, None, None);
                s.menu.device = Device::Keyboard;
                s.menu.cursor = [0; PAGE_COUNT];
                bench::pretend(s, results.clone(), true);
                prepare(s);
                let scene = panel(s);
                assert_eq!(s.menu.shown.rows, s.menu.layout().visible.min(row_count(s, page)), "{case}");
                assert!(scene.texts().contains("SUSPECT"), "{}", scene.texts());
                if let Ok(dir) = std::env::var("SUSPECT_UI_SNAPSHOT") {
                    let file = std::path::Path::new(&dir).join(format!("f10-{case}{name}-{language}.png"));
                    let scale = overlay::scene::middle_scale(&scene, size.0, size.1);
                    std::fs::write(file, overlay::scene::snapshot(&scene, scale)).unwrap();
                }
            }
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A menu over a settings file of its own, with the rows `keys`.
    fn with_file(name: &str, text: &str, keys: &[&str]) -> State {
        let root = std::env::temp_dir().join(format!("suspect-menu-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let mut s = open_menu();
        s.path = root.join("settings.ini");
        std::fs::write(&s.path, text).unwrap();
        s.file = crate::settings::file::File::parse(text);
        s.opts = crate::settings::options(&s.path, &s.file);
        s.opts.retain(|o| keys.contains(&o.def.key));
        for o in &mut s.opts {
            o.running = o.wanted;
        }
        s
    }

    fn at(s: &State, key: &str) -> usize {
        s.opts.iter().position(|o| o.def.key == key).unwrap()
    }

    fn done(s: State) {
        std::fs::remove_dir_all(s.path.parent().unwrap()).unwrap();
    }

    /// The rows the reasons read.
    const UPSCALING: &[&str] = &[
        "upscaler",
        "upscaler_mode",
        "upscaler_sharpening",
        "upscaler_sharpener",
        "ray_reconstruction",
        "neural_rendering",
        "neural_rendering_scale",
        "frame_generation",
        "frame_generator",
        "host_ray_tracing",
    ];

    /// A row that does nothing as it stands says why, and is marked only
    /// where it asks for something.
    #[test]
    fn should_say_why_a_row_does_nothing() {
        let text = "[picture]\nupscaler = off\nupscaler_mode = balanced\nupscaler_sharpener = cas\nframe_generation = 2x\nray_reconstruction = off\n";
        let mut s = with_file("reasons", text, UPSCALING);
        let why = |s: &State, key| why_not(s, at(s, key));
        let said = |key| say(key, &[]);
        let mode = why(&s, "upscaler_mode").expect("no upscaler, no mode");
        assert!(mode.text == said("running.why.needs_upscaler") && mode.marked && !mode.cannot);
        assert_eq!(why(&s, "frame_generation").map(|r| r.text), Some(said("running.why.needs_upscaler")));
        assert_eq!(why(&s, "upscaler_sharpener").map(|r| r.text), Some(said("running.why.only_dlss")));
        // Left off: said in its help, not marked.
        let rr = why(&s, "ray_reconstruction").expect("Ray Reconstruction needs DLSS");
        assert!(rr.text == said("running.why.rr_needs_dlss") && !rr.marked);
        assert!(tag(&s, at(&s, "ray_reconstruction")).is_none());
        assert!(why(&s, "neural_rendering_scale").is_some(), "Neural Rendering is off, or the card has none");
        let upscaler = at(&s, "upscaler");
        let fsr = s.opts[upscaler].def.choices.iter().position(|c| c.text == "fsr");
        stage(&mut s, upscaler, fsr);
        let rr = at(&s, "ray_reconstruction");
        stage(&mut s, rr, Some(1));
        let rr = why(&s, "ray_reconstruction").unwrap();
        assert!(rr.text.contains("FSR") && rr.marked, "{}", rr.text);
        assert_eq!(why(&s, "upscaler_mode").map(|r| r.text), None, "FSR takes the mode");
        let help = option_help(&s, at(&s, "upscaler_sharpener"));
        assert_eq!(help.reason.map(|r| r.0), Some(said("running.why.only_dlss")));
        done(s);
    }

    /// FSR and XeSS generate one picture a frame: their 3x and over are not
    /// offered, and stepping past them says why.
    #[test]
    fn should_not_offer_what_the_generator_cannot_do() {
        let text = "[picture]\nupscaler = dlss\nframe_generator = fsr\nframe_generation = 2x\n";
        let mut s = with_file("generator", text, UPSCALING);
        let fg = at(&s, "frame_generation");
        let def = s.opts[fg].def;
        let n = def.choices.len() + 1;
        let index_of = |text| index(def.choices.iter().position(|c| c.text == text));
        assert!(!hidden(&s, def, index_of("2x")) && hidden(&s, def, index_of("3x")) && hidden(&s, def, index_of("6x")));
        let why = left_out(&s, def, index_of("4x")).unwrap();
        assert_eq!(why, say("running.why.fg_most", &[&"FSR", &2]));
        assert_eq!(step_choice(&s, def, index_of("2x"), 1, n), 0, "past 3x, 4x and 6x to the default");
        s.menu.cursor = [0; PAGE_COUNT];
        step_row_at(&mut s, fg, true);
        assert_eq!(s.menu.note.as_deref(), Some(why.as_str()));
        let generator = at(&s, "frame_generator");
        let xess = s.opts[generator].def.choices.iter().position(|c| c.text == "xess");
        stage(&mut s, generator, xess);
        assert_eq!(left_out(&s, def, index_of("3x")), Some(say("running.why.fg_most", &[&"XeSS", &2])));
        done(s);
    }

    /// The header says the generated frames and the multiplier reached, and
    /// has room for them beside the game's own on a narrow screen.
    #[test]
    fn the_header_has_room_for_the_generated_frames() {
        let counted = metrics::Generation {
            seconds: 1.0,
            real_fps: 41.0,
            shown_fps: Some(81.0),
            generated_fps: Some(40.0),
            multiplier: Some(81.0 / 41.0),
        };
        assert_eq!(generated_figure(Some(counted)).1, "40  \u{00D7}2.0");
        let uncounted = metrics::Generation { shown_fps: None, generated_fps: None, multiplier: None, ..counted };
        assert_eq!(generated_figure(Some(uncounted)).1, "\u{2014}", "never an estimate");
        assert_eq!(generated_figure(None).1, "-");
        let live = vec![
            ("FPS", "41".to_owned(), theme::WHITE),
            ("ms", "24.2".to_owned(), theme::WHITE),
            generated_figure(Some(counted)),
            ("VRAM", "6.6 / 7.1 GB".to_owned(), theme::WHITE),
        ];
        for (layout, name) in [(&view::WIDE, "wide"), (&view::NARROW, "narrow")] {
            let scene = view::draw(layout, &View { live: live.clone(), ..View::default() });
            assert!(scene.texts().contains("\u{00D7}2.0"), "{}", scene.texts());
            if let Ok(dir) = std::env::var("SUSPECT_UI_SNAPSHOT") {
                let file = std::path::Path::new(&dir).join(format!("f10-header-{name}.png"));
                std::fs::write(file, overlay::scene::snapshot(&scene, 1.0)).unwrap();
            }
        }
    }

    /// One step of row `o`, as the arrows give it.
    fn step_row_at(s: &mut State, o: usize, forward: bool) {
        let page = category(s.opts[o].def);
        s.menu.page = page;
        s.menu.cursor[page] = on_page(s, page).iter().position(|&r| r == o).unwrap();
        step_row(s, forward);
    }

    /// Nothing is written until it is applied; all of it is then, and one
    /// "undo" takes all of it back.
    #[test]
    fn should_apply_together_what_was_staged_and_undo_it_together() {
        let text = "[picture]\nfirst_person_fov = 80\n; mine\nfuture_option = 7\n[controller]\npad_a = default\n";
        let mut s = with_file("draft", text, &["texture_thinning", "monitor_corner", "first_person_fov"]);
        let (thin, corner) = (at(&s, "texture_thinning"), at(&s, "monitor_corner"));
        let place = |text: &str| s.opts[corner].def.choices.iter().position(|c| c.text == text);
        let (bottom_left, bottom_right) = (place("bottom left"), place("bottom right"));
        stage(&mut s, thin, Some(1));
        stage(&mut s, corner, bottom_left);
        assert_eq!(std::fs::read_to_string(&s.path).unwrap(), text);
        assert!(s.opts.iter().all(|o| o.wanted == o.running));
        // Staged back to what the file has: nothing is left of it.
        stage(&mut s, corner, None);
        assert_eq!(s.menu.draft, [(thin, Some(1))]);
        stage(&mut s, corner, bottom_right);
        act_on(&mut s, APPLY);
        assert!(s.menu.draft.is_empty() && s.menu.dialog.is_none());
        let saved = std::fs::read_to_string(&s.path).unwrap();
        assert!(saved.contains("texture_thinning = on") && saved.contains("monitor_corner = bottom right"), "{saved}");
        assert!(saved.contains("; mine") && saved.contains("future_option = 7"), "an unknown line is kept: {saved}");
        act_on(&mut s, DISCARD);
        let saved = std::fs::read_to_string(&s.path).unwrap();
        assert!(saved.contains("texture_thinning = default") && saved.contains("monitor_corner = default"), "{saved}");
        done(s);
    }

    #[test]
    fn should_ask_before_losing_what_is_staged_and_close_on_the_key_again() {
        let mut s = with_file("leave", "", &["texture_thinning"]);
        stage(&mut s, 0, Some(0));
        assert!(poll(&mut s, TOGGLE, true, &[0x79]));
        assert!(s.menu.open && s.menu.dialog.is_some());
        assert!(poll(&mut s, 0, false, &[]));
        // Escape keeps editing.
        assert!(poll(&mut s, BACK, true, &[0x1b]));
        assert!(s.menu.open && s.menu.dialog.is_none() && s.menu.draft.len() == 1);
        for _ in 0..2 {
            poll(&mut s, 0, false, &[]);
            poll(&mut s, TOGGLE, true, &[0x79]);
        }
        assert!(!s.menu.open);
        assert_eq!((s.opts[0].wanted, s.menu.draft.len()), (None, 0));
        assert_eq!(std::fs::read_to_string(&s.path).unwrap(), "");
        done(s);
    }

    /// A change of the screen goes back by itself when nobody answers.
    #[test]
    fn should_put_the_screen_back_unless_the_player_keeps_it() {
        let mut s = with_file("screen", "[picture]\ndisplay_mode = borderless\n", &["display_mode"]);
        let before = s.opts[0].wanted;
        assert!(before.is_some());
        s.live = true;
        let other = (0..s.opts[0].def.choices.len()).find(|&i| Some(i) != before);
        let apply = |s: &mut State| {
            stage(s, 0, other);
            act_on(s, APPLY);
            assert_eq!(s.opts[0].wanted, other);
            assert!(matches!(s.menu.dialog, Some(draft::Dialog { ask: draft::Ask::Keep { .. }, .. })));
        };
        apply(&mut s);
        assert!(!draft::tick(&mut s, Instant::now()));
        assert!(draft::tick(&mut s, Instant::now() + draft::KEEP_WITHIN));
        assert_eq!(s.opts[0].wanted, before);
        assert!(std::fs::read_to_string(&s.path).unwrap().contains("display_mode = borderless"));
        // Kept: it stays, also past the time.
        apply(&mut s);
        act_on(&mut s, CONFIRM);
        assert!(!draft::tick(&mut s, Instant::now() + draft::KEEP_WITHIN));
        assert_eq!(s.opts[0].wanted, other);
        // The menu's key in place of an answer puts it back too.
        stage(&mut s, 0, before);
        act_on(&mut s, APPLY);
        draft::leave(&mut s, TOGGLE);
        assert!(!s.menu.open);
        assert_eq!(s.opts[0].wanted, other);
        QUEUED.store(false, std::sync::atomic::Ordering::Release);
        done(s);
    }

    #[test]
    fn should_refuse_one_key_for_two_things() {
        let mut s = with_file("keys", "", &["menu_key", "monitor_key"]);
        let (menu, monitor) = (at(&s, "menu_key"), at(&s, "monitor_key"));
        let choice = |s: &State, text: &str| s.opts[0].def.choices.iter().position(|c| c.text == text);
        let f9 = choice(&s, "F9");
        stage(&mut s, menu, f9);
        assert!(s.menu.draft.is_empty() && s.menu.note.is_some());
        // Free once the monitor moves away.
        let f11 = choice(&s, "F11");
        stage(&mut s, monitor, f11);
        stage(&mut s, menu, f9);
        assert_eq!(s.menu.draft.len(), 2);
        done(s);
    }

    /// Down from the last row and up from the first reach the actions; the
    /// shoulders change the category; nothing is out of reach.
    #[test]
    fn should_reach_every_row_and_action_with_the_directions_alone() {
        let mut s = with_file("walk", "", &["monitor", "monitor_corner", "monitor_opacity"]);
        s.menu.page = MONITOR_PAGE;
        for row in 0..3 {
            assert_eq!((s.menu.cursor[MONITOR_PAGE], s.menu.bar), (row, None));
            act_on(&mut s, DOWN);
        }
        for action in 0..4 {
            assert_eq!(s.menu.bar, Some(action));
            act_on(&mut s, RIGHT);
        }
        assert_eq!(s.menu.bar, Some(0));
        act_on(&mut s, UP);
        assert_eq!((s.menu.cursor[MONITOR_PAGE], s.menu.bar), (2, None));
        act_on(&mut s, NEXT_PAGE);
        assert_eq!(s.menu.page, BENCH_PAGE);
        act_on(&mut s, PREV_PAGE);
        assert_eq!(s.menu.page, MONITOR_PAGE);
        done(s);
    }

    #[test]
    fn the_mouse_clicks_on_release_and_what_it_stages_is_applied() {
        use bogdy_game::settings::SETTINGS;
        let def = SETTINGS.iter().find(|d| d.key == "panel_scale").unwrap();
        let path = std::env::temp_dir().join(format!("bogdy-mouse-menu-{}.ini", std::process::id()));
        let mut s = State {
            path: path.clone(),
            file: crate::settings::file::File::parse(""),
            opts: vec![crate::settings::Opt {
                def,
                wanted: None,
                running: None,
                queued: None,
                title: None,
                env: None,
                suggested: None,
            }],
            menu: Menu { open: true, ..Menu::default() },
            manager: None,
            live: false,
            applied: false,
        };
        go_to(&mut s, "panel_scale");
        panel(&mut s);
        // The first row's "next" arrow.
        let next = s.menu.layout().next_arrow(0);
        // A button already down when the menu opened clicks nothing.
        mouse::step(&mut s, next, [true, false], 0);
        mouse::step(&mut s, next, [false, false], 0);
        assert_eq!(s.opts[0].wanted, None);
        mouse::step(&mut s, next, [true, false], 0);
        assert_eq!(chosen(&s, 0), None);
        assert!(mouse::step(&mut s, next, [false, false], 0));
        assert_eq!((chosen(&s, 0), s.opts[0].wanted), (Some(0), None), "staged, not in force");
        let apply = s.menu.layout().action_middle(0);
        mouse::step(&mut s, apply, [false, false], 0);
        assert_eq!(s.menu.bar, Some(0));
        mouse::step(&mut s, apply, [true, false], 0);
        mouse::step(&mut s, apply, [false, false], 0);
        assert_eq!(s.opts[0].wanted, Some(0));
        // The right button goes back: closes.
        mouse::step(&mut s, next, [false, true], 0);
        mouse::step(&mut s, next, [false, false], 0);
        assert!(!s.menu.open);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn xess_generation_waits_for_a_restart_both_ways() {
        let start = |t, chosen, presents| xess_rule(t, chosen, presents).is_some();
        assert!(start(Target::FrameGenerator, "xess", false));
        assert!(start(Target::FrameGenerator, "fsr", true));
        assert!(!start(Target::FrameGenerator, "fsr", false));
        assert!(start(Target::FrameGeneration, "off", true));
        assert!(!start(Target::FrameGeneration, "2x", false));
    }

    #[test]
    fn frames_turned_on_without_streamline_wait_for_a_restart_and_off_never_does() {
        let start = |t, value, waits: bool| streamline_rule(t, value, |_, _| waits);
        assert_eq!(start(Target::FrameGeneration, Some(1.0), true), Some(When::Start(STREAMLINE_WHY)));
        assert_eq!(start(Target::FrameGeneration, Some(5.0), true), Some(When::Start(STREAMLINE_WHY)));
        // Off, or the default (off), never waits; nor does anything the layer says is at once.
        assert_eq!(start(Target::FrameGeneration, Some(0.0), true), None);
        assert_eq!(start(Target::FrameGeneration, None, true), None);
        assert_eq!(start(Target::FrameGeneration, Some(1.0), false), None);
        // The generator: as the layer says (DLSS while frames are on).
        assert_eq!(start(Target::FrameGenerator, Some(1.0), true), Some(When::Start(STREAMLINE_WHY)));
        assert_eq!(start(Target::FrameGenerator, None, false), None);
        assert_eq!(start(Target::Reflex, Some(1.0), true), None);
        // The layer's own answer: Streamline is not left out in a test.
        assert!(!waits_for_streamline(Target::FrameGeneration, Some(1.0)));
        assert!(!waits_for_streamline(Target::FrameGenerator, None));
    }
}
