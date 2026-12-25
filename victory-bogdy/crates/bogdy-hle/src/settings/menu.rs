//! The settings menu over the game: toggled with F10, driven by a pad's
//! d-pad or left stick, A and B and the shoulders, or by the keyboard's
//! arrows, Enter, Escape, Tab and the page keys (`crate::modules::gameinput`
//! gives the buttons held at each of its polls). The menu takes the input
//! while open and through release of the closing press. Other held inputs
//! can delay handoff only briefly. Drawn by `bogdy_gpu::overlay`.

mod fov;
mod mouse;
mod view;

use std::time::{Duration, Instant};

use bogdy_game::settings::{Page, Setting, Target, Vendor, When};
use bogdy_gpu::overlay::{self, Scene, neon, scene::Rgb};

use crate::modules::gameinput::mnk;
use crate::vehicle::AutoCenterMode;

use self::view::{Badge, RowView, VISIBLE, View};
use super::{Pick, QUEUED, RUN_OUTPUT, State, save_choice, state};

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

/// The categories of the menu's side bar: the name's locale key and English,
/// and the same for the line beside the title.
pub(super) const CATEGORIES: [(&str, &str, &str, &str); PAGE_COUNT] = [
    ("menu.cat.display", "Display", "menu.about.display", "Resolution, console profile and what the screen gets."),
    ("menu.cat.upscaling", "Upscaling & FG", "menu.about.upscaling", "The upscaler, its render size and frame generation."),
    ("menu.cat.performance", "Performance", "menu.about.performance", "Frame rate, traffic, crowds and latency."),
    ("menu.cat.image", "Image", "menu.about.image", "The finished picture and its effects."),
    ("menu.page.ray_tracing", "Ray tracing", "menu.page_about.ray_tracing", "The preset and the title's ray-tracing options."),
    ("menu.page.textures", "Textures", "menu.page_about.textures", "Texture detail and filtering; the launcher's texture room."),
    ("menu.cat.game", "Game", "menu.about.game", "Camera, start-up and other play options."),
    ("menu.page.controller", "DualSense", "menu.page_about.controller", "DualSense: triggers, haptics and lightbar."),
    ("menu.page.controls", "Mouse & Keyboard", "menu.page_about.mnk", "Live Mouse & Keyboard (set in-game Controls preset to Classic)."),
    ("menu.page.untested", "Advanced", "menu.page_about.untested", "Read by the title; their effect on this host is not known."),
];
const CONTROLS_PAGE: usize = 8;
pub(super) const PAGE_COUNT: usize = 10;
/// The untested options' category ([`CATEGORIES`]).
const UNTESTED_PAGE: usize = 9;

/// The rows of the first categories, in the menu's order; the other rows go
/// by their page of the file.
const ORDERED: [&[&str]; 4] = [
    &[
        "resolution", "picture_mode", "display_mode", "hdr", "hdr_paper_white", "hdr_peak_nits", "frame_rate", "vsync",
        "panel_scale", "panel_shift", "language",
    ],
    &[
        "upscaler", "upscaler_mode", "scaling_mode", "upscaler_sharpening", "fsr_version",
        "frame_generation", "frame_generator", "fsr_hudless",
    ],
    &["fps_mode", "draw_scale", "crowd_density", "traffic_density", "antilag2", "antilag2_max_fps", "texture_detail"],
    &[
        "image_preset", "bogdy_preset", "exposure", "gamma", "motion_blur", "motion_blur_limit", "motion_blur_scale",
        "depth_of_field", "vignette", "aim_vignette", "dark_edges", "heat_haze",
    ],
];
/// The Textures category ([`CATEGORIES`]): V3.0 also shows the title's trees,
/// grass and culling rows there (`bogdy_game::settings::FOLIAGE_ROWS`).
const TEXTURES_PAGE: usize = 5;

/// How many rows are above `key`'s when the menu opens on the first
/// category (tests walk down to it).
#[cfg(test)]
pub(super) fn row_of(key: &str) -> usize {
    let offered = |k: &&&str| bogdy_game::settings::SETTINGS.iter().any(|s| s.key == **k && s.in_menu(Vendor::Any));
    ORDERED[0].iter().filter(offered).position(|&k| k == key).expect("in the first category")
}

/// The category `def`'s row is in.
pub(super) fn category(def: &Setting) -> usize {
    if let Some(i) = ORDERED.iter().position(|keys| keys.contains(&def.key)) {
        return i;
    }
    if gpu() == Vendor::Amd && amd_shadow_rows(true, amd_shadow_rows_switch(), def.key) {
        return 4;
    }
    if bogdy_game::settings::FOLIAGE_ROWS.contains(&def.key) {
        return TEXTURES_PAGE;
    }
    match def.page {
        Page::RayTracing => 4,
        Page::Textures => TEXTURES_PAGE,
        Page::Controller => 7,
        Page::Untested => UNTESTED_PAGE,
        Page::Picture if def.key.contains("ray_tracing") => 4,
        Page::Picture => 6,
    }
}

/// V2.6: whether `key`'s row moves from the advanced page to the ray-tracing
/// page: an AMD card, `BOGDY_AMD_F10_SHADOWS=1`, and one of the night's
/// shadow and volumetric rows.
fn amd_shadow_rows(amd: bool, switch: Option<&str>, key: &str) -> bool {
    amd && bogdy_game::settings::opt_in(switch) && bogdy_game::settings::AMD_SHADOW_ROWS.contains(&key)
}

/// `BOGDY_AMD_F10_SHADOWS` as read once (the menu asks for it for every row
/// at every frame it is open; the value does not change while the game runs).
fn amd_shadow_rows_switch() -> Option<&'static str> {
    static SWITCH: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    SWITCH.get_or_init(|| bogdy_core::switches::var(bogdy_game::settings::AMD_SHADOW_ROWS_VAR)).as_deref()
}

/// A text in the overlay's language (`locales/`), English without one.
fn tr(key: &str, en: &'static str) -> &'static str {
    bogdy_core::i18n::lookup(key).unwrap_or(en)
}

/// The catalog's text of `key` with its places filled.
fn say(key: &str, args: &[&dyn std::fmt::Display]) -> String {
    bogdy_core::i18n::format(key, args)
}

/// A key binding's name and what it does, in the menu's language.
fn control_label(m: &mnk::ControlMeta) -> &'static str {
    bogdy_core::i18n::lookup(&format!("control.{}.label", m.key.to_ascii_lowercase())).unwrap_or(m.label)
}

fn control_about(m: &mnk::ControlMeta) -> &'static str {
    bogdy_core::i18n::lookup(&format!("control.{}.about", m.key.to_ascii_lowercase())).unwrap_or(m.about)
}

/// The name of the file saved, for a note.
fn file_label(path: &std::path::Path) -> &str {
    path.file_name().and_then(|n| n.to_str()).unwrap_or("bindings.ini")
}

/// An option's label and description in the overlay's language.
/// (English: the table's own text; the catalog's English is a copy of it.)
pub(super) fn label(def: &Setting) -> &'static str {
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

/// The card's maker the menu sorts rows by: AMD rows on AMD, every row on
/// another or unknown card (V2.8 has no NVIDIA rows). Asked when the menu opens
/// (the device is made by then).
fn gpu() -> Vendor {
    // (Tests see every row, whatever card runs them.)
    if cfg!(test) {
        return Vendor::Any;
    }
    // Kept once the card is known (asked for every row at every frame the
    // menu is open); asked again while it is not.
    static KNOWN: std::sync::OnceLock<Vendor> = std::sync::OnceLock::new();
    if let Some(&v) = KNOWN.get() {
        return v;
    }
    let v = if bogdy_gpu::vendor::is_amd() {
        Vendor::Amd
    } else {
        Vendor::Any
    };
    if bogdy_gpu::vendor::card_vendor().is_some() {
        let _ = KNOWN.set(v);
    }
    v
}

/// `BOGDY_MENU_EXPERT=1`: the untested page is offered too.
fn expert() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("BOGDY_MENU_EXPERT").is_ok_and(|v| v.trim() == "1"))
}

/// The categories offered: not an empty one, and the untested only with
/// `BOGDY_MENU_EXPERT=1`.
fn shown_pages(s: &State) -> Vec<usize> {
    (0..PAGE_COUNT)
        .filter(|&page| page != UNTESTED_PAGE || expert())
        .filter(|&page| page == CONTROLS_PAGE || !on_page(s, page).is_empty())
        .collect()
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
    /// A line for the next panel (status / feedback note).
    note: Option<String>,
    mouse: mouse::Mouse,
    /// How many categories and rows the panel shows (the mouse's targets).
    shown: (usize, usize),
}

/// The options of category `page`, by index into the state's, in the menu's
/// order.
fn on_page(s: &State, page: usize) -> Vec<usize> {
    let gpu = gpu();
    let mut list: Vec<usize> = (0..s.opts.len())
        .filter(|&i| category(s.opts[i].def) == page && s.opts[i].def.in_menu(gpu))
        .collect();
    if let Some(keys) = ORDERED.get(page) {
        list.sort_by_key(|&i| keys.iter().position(|&k| k == s.opts[i].def.key));
    }
    list
}

fn index(pick: Pick) -> usize {
    pick.map_or(0, |i| i + 1)
}

fn pick(index: usize) -> Pick {
    index.checked_sub(1)
}

/// Hide Native when the active profile, output or backend cannot use it.
/// Recheck on confirmation too, in case the backend changed while editing.
fn hidden(def: &bogdy_game::settings::Setting, index: usize) -> bool {
    (matches!(def.target, Target::UpscalerScale)
        && pick(index).is_some_and(|i| def.choices[i].value == 1.0)
        && !bogdy_gpu::dlss::native_available())
        // The other maker's choices (DLSS on AMD, FG above 2x on AMD).
        || pick(index).is_some_and(|i| !def.offers(i, gpu()))
}

/// The next choice from `from` by `step` (1 or `n - 1`) of `n`, past those
/// the menu leaves out.
fn step_choice(def: &bogdy_game::settings::Setting, from: usize, step: usize, n: usize) -> usize {
    let mut at = from;
    for _ in 0..n {
        at = (at + step) % n;
        if !hidden(def, at) {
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

    // F10 is reserved even while waiting for Enter/A to go up or capturing
    // a new binding. Neither a stuck key nor a simultaneous click can trap it.
    if pressed & TOGGLE != 0 {
        if s.menu.open {
            close_with(s, TOGGLE);
        } else {
            s.menu.open = true;
            s.menu.swallow = None;
            s.menu.mouse = mouse::Mouse::default();
            let _ = mnk::take_menu_wheel();
            let shown = shown_pages(s);
            if !shown.contains(&s.menu.page) {
                s.menu.page = shown[0];
            }
            show(s);
        }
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
            if vk == 0x1B /* Esc */ {
                s.menu.note = Some(say("menu.note.rebind_cancelled", &[]));
            } else if vk == 0x2E /* Delete */ {
                let name = control_label(&meta);
                s.menu.note = Some(match mnk::set_binding(meta.key, None) {
                    Ok(path) => say("menu.note.cleared", &[&name, &file_label(&path)]),
                    Err(e) => say("menu.note.cleared_not_saved", &[&name, &e]),
                });
            } else {
                let (name, key) = (control_label(&meta), mnk::vk_name(vk));
                let conflicts = mnk::binding_conflicts(meta.key, vk);
                s.menu.note = Some(match mnk::set_binding(meta.key, Some(vk)) {
                    Ok(path) if conflicts.is_empty() => say("menu.note.bound", &[&name, &key, &file_label(&path)]),
                    // Saved anyway (several stock actions share keys by
                    // design); the player decides whether to move the other.
                    Ok(_) => {
                        let others: Vec<&str> = conflicts
                            .iter()
                            .map(|&other| mnk::CONTROLS.iter().find(|m| m.label == other).map_or(other, control_label))
                            .collect();
                        say("menu.note.bound_shared", &[&name, &key, &others.join(", ")])
                    }
                    Err(e) => say("menu.note.not_bound", &[&name, &key, &e]),
                });
            }
            show(s);
        }
        return true;
    }

    if pressed & FIRST_PERSON != 0
        && let Some(o) = s.opts.iter().position(|o| o.def.target == Target::FirstPerson)
    {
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
    } else if mouse::poll(s) && s.menu.open {
        show(s);
    }
    true
}

fn close(s: &mut State) {
    close_with(s, BACK_SOURCES);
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
            let key = if matches!(row, ControlRow::PromptStyle) { "menu.note.control_saved_start" } else { "menu.note.control_saved" };
            say(key, &[&control_row_view(row).0, &words(&control_choice_text(row, idx)), &file_label(&path)])
        }
        Err(e) => say("menu.note.bindings_not_saved", &[&e]),
    });
}

fn act_on_controls(s: &mut State, act: u32) {
    let list = control_rows();
    let at = s.menu.cursor[CONTROLS_PAGE].min(list.len().saturating_sub(1));
    let Some(&row) = list.get(at) else { return };
    s.menu.note = None;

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

    if act & UP != 0 {
        s.menu.cursor[CONTROLS_PAGE] = (at + list.len() - 1) % list.len();
    } else if act & DOWN != 0 {
        s.menu.cursor[CONTROLS_PAGE] = (at + 1) % list.len();
    } else if act & (LEFT | PREV_PAGE) != 0 {
        s.menu.page = step_page(s, false);
    } else if act & (RIGHT | NEXT_PAGE) != 0 {
        s.menu.page = step_page(s, true);
    } else if act & CONFIRM != 0 {
        if !mnk::enabled() {
            s.menu.note = Some(say("menu.note.controls_inactive", &[]));
            return;
        }
        match row {
            ControlRow::Bind(i) => {
                s.menu.rebind = Some(Rebind { control_idx: i, wait_release: true, ignored: Vec::new() });
                return;
            }
            ControlRow::ResetDefaults => {
                s.menu.note = Some(match mnk::reset_defaults() {
                    Ok(path) => say("menu.note.controls_reset", &[&file_label(&path)]),
                    Err(e) => say("menu.note.controls_not_reset", &[&e]),
                });
            }
            _ => s.menu.edit = Some(control_current_idx(row)),
        }
    } else if act & BACK != 0 {
        close(s);
        return;
    }

}

fn act_on(s: &mut State, act: u32) {
    let page = s.menu.page;
    if page == CONTROLS_PAGE {
        act_on_controls(s, act);
        return;
    }
    let list = on_page(s, page);
    let at = s.menu.cursor[page].min(list.len().saturating_sub(1));
    let Some(&o) = list.get(at) else { return };
    s.menu.note = None;
    if let Some(e) = s.menu.edit {
        let def = s.opts[o].def;
        if def.target == Target::FirstPersonFov {
            fov::adjust(s, o, e, act);
            return;
        }
        let n = def.choices.len() + 1;
        if act & (UP | LEFT) != 0 {
            s.menu.edit = Some(step_choice(def, e, n - 1, n));
        } else if act & (DOWN | RIGHT) != 0 {
            s.menu.edit = Some(step_choice(def, e, 1, n));
        } else if act & CONFIRM != 0 {
            s.menu.edit = None;
            if !hidden(def, e) {
                change(s, o, pick(e));
            }
        } else if act & BACK != 0 {
            s.menu.edit = None;
        }
        return;
    }
    if act & UP != 0 {
        s.menu.cursor[page] = (at + list.len() - 1) % list.len();
    } else if act & DOWN != 0 {
        s.menu.cursor[page] = (at + 1) % list.len();
    } else if act & (LEFT | PREV_PAGE) != 0 {
        s.menu.page = step_page(s, false);
    } else if act & (RIGHT | NEXT_PAGE) != 0 {
        s.menu.page = step_page(s, true);
    } else if act & CONFIRM != 0 {
        match lock_var(&s.opts[o]) {
            Some(var) => s.menu.note = Some(bogdy_core::i18n::format("menu.note.fixed_by_launcher", &[&var])),
            None => {
                let opt = &s.opts[o];
                let current = index(opt.wanted);
                // A saved Native may have come from a different profile.
                // Open on the effective choice without overwriting the file.
                s.menu.edit = Some(if hidden(opt.def, current) {
                    index(opt.def.choices.iter().position(|c| c.text == "quality"))
                } else {
                    current
                });
            }
        }
    } else if act & BACK != 0 {
        close(s);
        return;
    }
}

/// The variable that fixes option `opt`'s row, for the menu's note: V3.0 its`r
/// `VICTORY_FORCE_<KEY>` (this session), else its own; a read-only row's own.
fn lock_var(opt: &super::Opt) -> Option<String> {
    if opt.env.is_some() && super::single_source() {
        return Some(super::force_var(opt.def.key));
    }
    opt.def.env.filter(|_| opt.env.is_some() || opt.def.read_only()).map(str::to_owned)
}

/// Intel's swap chain is made once, at the start.
const XESS_WHY: &str = "Intel XeSS's swap chain is made once, at start";
/// V3.1 C: the swap chain Bogdy (experimental) presents through is chosen once, at start.
const WHY_AT_START_FOR_BOGDY: &str = "the swap chain Bogdy presents through is chosen once, at start";

/// What XeSS frame generation makes of a frame-generation row: with Intel's
/// swap chain presenting, neither the generator nor the multiplier changes
/// before a restart; nor is XeSS taken up without one.
fn xess_rule(target: Target, chosen: &str, presents: bool) -> Option<When> {
    let start = match target {
        // V3.1 C: Bogdy (experimental) runs without AMD's swap chain, which is made at the start.
        Target::FrameGenerator => presents || chosen == "xess" || chosen == "bogdy",
        Target::FrameGeneration => presents,
        _ => false,
    };
    start.then_some(When::Start(if chosen == "bogdy" && !presents { WHY_AT_START_FOR_BOGDY } else { XESS_WHY }))
}

/// Why a live upscaler change was held for the next start (V3.0, vodka #3340).
const UPSCALER_VRAM_WHY: &str = "the card's memory is near its target (BOGDY_UPSCALER_VRAM_REFUSE)";

/// An upscaler change was held for the next start this run: its row keeps the
/// pending badge while the saved choice is not the running one.
static UPSCALER_HELD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether a change of `target` taking effect `when` is one the VRAM check may
/// hold: a real change of the upscaler or its scale that would apply in this run.
fn refusable_upscaler_change(target: Target, when: &When, changes: bool) -> bool {
    changes && matches!(target, Target::Upscaler | Target::UpscalerScale) && matches!(when, When::Now | When::Reset)
}

/// When a change of option `o` to `to` really takes effect.
pub(super) fn effective(s: &State, o: usize, to: Pick) -> When {
    let opt = &s.opts[o];
    let chosen = to.map_or("default", |i| opt.def.choices[i].text);
    xess_rule(opt.def.target, chosen, bogdy_gpu::dlssfg::xess_presents()).unwrap_or_else(|| opt.when(s.live))
}

/// Writes [`bogdy_game::settings::RESOLUTION_PICKED_KEY`]: the launcher's picture mode (`f10`
/// without one) for a size picked by hand, else `none`.
fn note_picked_size(s: &mut State, by_hand: bool) {
    let mode = std::env::var("VICTORY_PICTURE_MODE").ok().filter(|m| !m.trim().is_empty());
    let value = if by_hand { mode.as_deref().map_or("f10", str::trim) } else { "none" };
    if let Err(e) = super::save_line(&s.path, &mut s.file, bogdy_game::settings::RESOLUTION_PICKED_KEY, value, Page::Picture) {
        tracing::warn!(path = %s.path.display(), %e, "settings: the picked resolution is not noted");
    }
}

/// The file's value of option `o` becomes `to`: written to the file at
/// once, and given to the title at once or at the next start.
pub(super) fn change(s: &mut State, o: usize, to: Pick) {
    let mut effective = effective(s, o, to);
    // V3.0: a live upscaler change with the card's memory near its target waits for
    // the next start (`bogdy_gpu::cardmem::refuse_live_upscaler_change`, vodka #3340).
    if refusable_upscaler_change(s.opts[o].def.target, &effective, s.opts[o].wanted != to)
        && bogdy_gpu::cardmem::refuse_live_upscaler_change()
    {
        effective = When::Start(UPSCALER_VRAM_WHY);
        UPSCALER_HELD.store(true, std::sync::atomic::Ordering::Relaxed);
        s.menu.note = Some(tr("menu.note.upscaler_vram", "VRAM is nearly full: the upscaler change applies at the next start.").to_owned());
    }
    let opt = &mut s.opts[o];
    if opt.wanted == to {
        return;
    }
    let (was, def) = (opt.text(opt.wanted), opt.def);
    let text = to.map_or("default", |i| def.choices[i].text);
    if let Err(e) = save_choice(&s.path, &mut s.file, def, text) {
        // The FOV slider previews before confirmation. All other choices
        // remain unapplied until the save succeeds, so retry stays possible.
        if def.target == Target::FirstPersonFov {
            super::ours(def.target, opt.written());
        }
        s.menu.note = Some(say("menu.note.not_saved", &[]));
        tracing::warn!(path = %s.path.display(), %e, "settings: menu choice not saved");
        return;
    }
    opt.wanted = to;
    if matches!(def.target, Target::OutputSize { .. }) {
        note_picked_size(s, to.is_some());
    }
    let saved = format!("written to {}", s.path.display());
    let opt = &mut s.opts[o];
    let when = match effective {
        w @ (When::Now | When::Reset) if !def.target.in_block() => {
            opt.running = to;
            super::ours(def.target, opt.written());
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
    println!(
        "settings       menu: {} {} -> {}, {when}; {saved}",
        def.key,
        was,
        opt.text(to)
    );
    // A picture mode picked sets its options (each as its own change); its
    // console is the launch script's, at the next start. Custom changes
    // nothing. The switch follows the pick at once: the status reads it.
    if def.target == Target::PictureMode {
        super::ours(def.target, to.map(|i| def.choices[i].value));
        if let Some(mode) = to {
            for (o, pick) in super::picture_mode_picks(&s.opts, mode) {
                change(s, o, pick);
            }
            // Its size is the mode's, not one picked by hand.
            note_picked_size(s, false);
        }
    }
    // V3.0: the texture preset sets texture detail and the memory target.
    if def.target == Target::TexturePreset {
        for (o, pick) in super::preset_picks(&s.opts, def, to) {
            change(s, o, pick);
        }
    }
    super::source::effective_changed();
}

/// One step of the selected row's value, committed at once (the mouse's
/// arrows); while a value is being chosen it only moves the choice.
fn step_row(s: &mut State, forward: bool) {
    let page = s.menu.page;
    if s.menu.edit.is_some() {
        act_on(s, if forward { RIGHT } else { LEFT });
        return;
    }
    if page == CONTROLS_PAGE {
        let list = control_rows();
        let Some(&row) = list.get(s.menu.cursor[page]) else { return };
        let n = control_choice_count(row);
        if n == 0 || !mnk::enabled() {
            act_on(s, CONFIRM);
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
    if opt.env.is_some() || def.read_only() {
        act_on(s, CONFIRM);
        return;
    }
    let n = def.choices.len() + 1;
    let current = index(opt.wanted);
    let to = if def.target == Target::FirstPersonFov {
        if forward { (current + 1).min(n - 1) } else { current.saturating_sub(1) }
    } else {
        step_choice(def, current, if forward { 1 } else { n - 1 }, n)
    };
    change(s, o, pick(to));
}

fn chosen_text(s: &State, key: &str) -> Option<&'static str> {
    let opt = s.opts.iter().find(|o| o.def.key == key)?;
    let value = opt.written()?;
    opt.def.choices.iter().find(|c| (c.value - value).abs() < 1e-6).map(|c| c.text)
}

/// The output size the menu's render sizes are for: the chosen resolution,
/// else this run's.
fn output_for(s: &State) -> (u32, u32) {
    let run = RUN_OUTPUT.lock().unwrap_or_else(|e| e.into_inner()).size;
    let chosen = s.opts.iter().find(|o| matches!(o.def.target, Target::OutputSize { .. })).and_then(|o| {
        let value = o.env.as_ref().map(|(_, v)| *v).or_else(|| o.wanted.map(|i| o.def.choices[i].value));
        value.map(super::size_of)
    });
    chosen.unwrap_or(run)
}

/// The upscaler chosen: its name, `None` for the title's own.
fn upscaler_chosen(s: &State) -> Option<&'static str> {
    match chosen_text(s, "upscaler") {
        Some("off") => None,
        Some(name) => Some(name),
        None => Some("fsr"),
    }
}

/// A file value as the panel writes it.
fn words(text: &str) -> String {
    match text {
        "fsr" => "AMD FSR".to_owned(),
        "xess" => "Intel XeSS".to_owned(),
        "bogdy" => tr("menu.value.bogdy", "Bogdy (experimental)").to_owned(),
        "dlss" => "NVIDIA DLSS".to_owned(),
        "series-s" => "Xbox Series S".to_owned(),
        "series-x" => "Xbox Series X".to_owned(),
        "on" => tr("menu.value.on", "on").to_owned(),
        "off" => tr("menu.value.off", "off").to_owned(),
        "native" => tr("menu.value.native_mode", "Native").to_owned(),
        "ultra quality" => tr("menu.value.ultra_quality", "Ultra Quality").to_owned(),
        "high quality" => tr("menu.value.high_quality", "High Quality").to_owned(),
        "quality" => tr("menu.value.quality", "Quality").to_owned(),
        "balanced" => tr("menu.value.balanced", "Balanced").to_owned(),
        "performance" => tr("menu.value.performance", "Performance").to_owned(),
        "ultra performance" => tr("menu.value.ultra_performance", "Ultra Performance").to_owned(),
        "default" => tr("menu.value.default", "default").to_owned(),
        "Game default" => tr("menu.value.game_default", "Game default").to_owned(),
        "Game Default (TAAU)" => tr("menu.value.game_taau", "Game Default (TAAU)").to_owned(),
        "auto (1.5s)" => tr("menu.value.auto_seconds", "auto (1.5s)").to_owned(),
        "press Enter" => tr("menu.value.press_enter", "press Enter").to_owned(),
        "(off)" => format!("({})", tr("menu.value.off", "off")),
        "(unbound)" => tr("menu.value.unbound", "(unbound)").to_owned(),
        "(unknown)" => tr("menu.value.unknown", "(unknown)").to_owned(),
        "DLSS where the card has it, else FSR" => {
            tr("menu.default.dlss_or_fsr", "DLSS if the card has it, else FSR").to_owned()
        }
        "custom" => tr("menu.default.picture_custom", "custom").to_owned(),
        _ => {
            if let Some(degrees) = text.strip_suffix(" deg") {
                return say("menu.value.degrees", &[&degrees]);
            }
            // Who gave a value left at default, and the value: `title (high)`.
            if let Some((by, value)) = text.strip_suffix(')').and_then(|t| t.split_once(" (")) {
                return format!("{} ({})", given_by(by), words(value));
            }
            if text == "title" {
                return given_by(text).to_owned();
            }
            bogdy_core::i18n::lookup(&format!("menu.choice.{}", catalog_id(text))).unwrap_or(text).to_owned()
        }
    }
}

/// `text` as the last part of a catalog key.
fn catalog_id(text: &str) -> String {
    text.to_ascii_lowercase().replace([' ', '-'], "_")
}

/// Who gave a value ([`super::Opt::text`]): the title, the launcher, a preset.
fn given_by(by: &str) -> &str {
    match by {
        "default" => tr("menu.value.default", "default"),
        _ => {
            let id = catalog_id(by);
            bogdy_core::i18n::lookup(&format!("menu.by.{id}"))
                .or_else(|| bogdy_core::i18n::lookup(&format!("menu.choice.{id}")))
                .unwrap_or(by)
        }
    }
}

/// A value's words on the panel, and whether it is not used now.
fn shown_value(s: &State, o: usize, pick_shown: Pick) -> (String, bool) {
    let opt = &s.opts[o];
    let text = opt.text(pick_shown);
    let value = pick_shown.map(|i| opt.def.choices[i].value);
    let out = output_for(s);
    match opt.def.target {
        Target::OutputSize { .. } if pick_shown.is_none() && out.0 > 0 => {
            (format!("{}  \u{00B7}  {}x{}", tr("menu.value.game_size", "game's own"), out.0, out.1), false)
        }
        Target::UpscalerScale => {
            let Some(upscaler) = upscaler_chosen(s) else {
                return (tr("menu.value.upscaler_off", "not used (upscaler off)").to_owned(), true);
            };
            // Unchosen, the layer renders at performance.
            let by_preset = opt.preset.filter(|_| pick_shown == opt.over).map(|p| p.1);
            let scale = by_preset.or(value).or_else(|| opt.suggested.as_ref().map(|s| s.1)).unwrap_or(0.5);
            let code = match upscaler {
                "dlss" => bogdy_gpu::dlss::DLSS,
                "xess" => bogdy_gpu::dlss::XESS,
                _ => bogdy_gpu::dlss::FSR,
            };
            let (w, h) = bogdy_gpu::dlss::render_preview(out, scale as f32, code);
            let name = if (w, h) == out && out.0 > 0 { tr("menu.value.native", "native, no upscale").to_owned() } else { words(&text) };
            if out.0 == 0 {
                return (name, false);
            }
            (format!("{name}  \u{00B7}  {w}x{h}"), false)
        }
        _ if opt.def.key == "scaling_mode" => {
            if upscaler_chosen(s).is_some() {
                return (tr("menu.value.upscaler_on", "not used (upscaler on)").to_owned(), true);
            }
            let size = text.split_once('/').and_then(|(a, b)| {
                let (a, b) = (a.parse::<u32>().ok()?, b.parse::<u32>().ok()?);
                (b > 0 && out.0 > 0).then(|| (out.0 * a / b, out.1 * a / b))
            });
            (size.map_or_else(|| words(&text), |(w, h)| format!("{text}  \u{00B7}  {w}x{h}")), false)
        }
        Target::Upscaler if text == "off" => (tr("menu.value.taau", "off (game's TAAU)").to_owned(), false),
        // Neither XeSS nor the game's TAAU is sharpened: the row's value is
        // kept for DLSS and FSR, not applied now.
        Target::Sharpening if matches!(upscaler_chosen(s), None | Some("xess")) => {
            let why = match upscaler_chosen(s) {
                Some(_) => tr("menu.value.sharpen_xess", "not applied with XeSS"),
                None => tr("menu.value.sharpen_taau", "not applied with the game's TAAU"),
            };
            (format!("{}  \u{00B7}  {why}", words(&text)), true)
        }
        _ => (words(&text), false),
    }
}

/// Whether option `o`'s saved choice waits for a restart.
pub(super) fn pending(s: &State, o: usize) -> bool {
    let opt = &s.opts[o];
    if opt.env.is_none()
        && UPSCALER_HELD.load(std::sync::atomic::Ordering::Relaxed)
        && matches!(opt.def.target, Target::Upscaler | Target::UpscalerScale)
        && opt.queued.is_none()
        && opt.wanted != opt.running
    {
        return true;
    }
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

fn badge(s: &State, o: usize) -> Badge {
    let opt = &s.opts[o];
    if opt.def.read_only() {
        return (tr("menu.badge.info", "INFO"), neon::DIM);
    }
    if opt.env.is_some() {
        return (tr("menu.badge.locked", "LOCKED"), neon::VIOLET);
    }
    if pending(s, o) {
        return (tr("menu.badge.pending", "NEXT START"), neon::AMBER);
    }
    match effective(s, o, opt.wanted) {
        When::Now => (tr("menu.badge.instant", "INSTANT"), neon::MINT),
        When::Reset => (tr("menu.badge.reload", "RELOADS"), neon::CYAN),
        When::Start(_) => (tr("menu.badge.restart", "RESTART"), neon::GOLD),
    }
}

fn effect_line(when: When) -> (String, Rgb) {
    match when {
        When::Now => (tr("menu.effect.now", "Applies at once.").to_owned(), neon::MINT),
        When::Reset => (
            tr("menu.effect.reset", "Applies at once; the renderer makes its resources again.").to_owned(),
            neon::CYAN,
        ),
        When::Start(why) => {
            let line = tr("menu.effect.start", "Saved now; applies the next time the game starts.");
            // The reasons are written in English.
            let line = if bogdy_core::i18n::language() == "en" { format!("{line} ({why})") } else { line.to_owned() };
            (line, neon::AMBER)
        }
    }
}

fn control_row_view(r: ControlRow) -> (&'static str, String, &'static str, &'static str) {
    match r {
        ControlRow::AimSensitivity => (
            tr("menu.control.aim", "Aim sensitivity"),
            format!("{:.4}", mnk::aim_sensitivity()),
            "now",
            tr("menu.control.aim.about", "1:1 native mouse sensitivity (rad/count). Hotkeys: [ / ] adjust live."),
        ),
        ControlRow::StickSensitivity => (
            tr("menu.control.stick", "Stick sensitivity"),
            format!("{:.3}", mnk::stick_sensitivity()),
            "now",
            tr("menu.control.stick.about", "Mouse-to-right-stick speed (used on weapon wheel and Alt RightStickMouse)."),
        ),
        ControlRow::InvertY => (
            tr("menu.control.invert_y", "Invert Y"),
            if mnk::invert_y() { "on" } else { "off" }.to_owned(),
            "now",
            tr("menu.control.invert_y.about", "Invert vertical 1:1 mouse aiming."),
        ),
        ControlRow::SprintMode => (
            tr("menu.control.sprint", "Sprint mode"),
            mnk::sprint_mode().as_str().to_owned(),
            "now",
            tr("menu.control.sprint.about", "Optional Auto-Sprint mode: tap (auto-tap A), holda (hold A), click/hold (LS for Standard FPS)."),
        ),
        ControlRow::KeyboardDriving => (
            tr("menu.control.driving", "Keyboard driving"),
            if mnk::keyboard_driving_setting() { "on" } else { "off" }.to_owned(),
            "now",
            tr("menu.control.driving.about", "W/S gas/brake or throttle, Shift/Ctrl lean or pitch, Space handbrake/boat jump, Q/E yaw, G gear. F5 toggles."),
        ),
        ControlRow::VehicleAutoCenter => (
            tr("menu.control.auto_center", "Vehicle auto-center"),
            match mnk::vehicle_auto_center_mode() {
                AutoCenterMode::Off => "off",
                AutoCenterMode::Auto => "auto (1.5s)",
                AutoCenterMode::On => "on",
            }
            .to_owned(),
            if crate::vehicle::auto_center_hook_active() { "now" } else { "next start" },
            tr("menu.control.auto_center.about", "Vehicle follow camera: auto (1.5s mouse hold), off (never), or on (stock). F8 cycles live."),
        ),
        ControlRow::NativeActions => (
            tr("menu.control.native", "Native PC actions"),
            if mnk::native_actions_enabled() { "on" } else { "off" }.to_owned(),
            "now",
            tr("menu.control.native.about", "Direct PC native controls: wheel weapon switch, H headlights, G quick-throw, X shoulder, Ctrl dive, RMB car aim."),
        ),
        ControlRow::WheelWeaponSwitch => (
            tr("menu.control.wheel", "Wheel weapon switch"),
            if mnk::wheel_weapon_switch_enabled() { "on" } else { "off" }.to_owned(),
            "now",
            tr("menu.control.wheel.about", "Scroll wheel cycles weapons on foot and items inside Weapon Wheel (Map zoom and Menus unaffected)."),
        ),
        ControlRow::AutoPadLayout => (
            tr("menu.control.auto_pad", "Automatic controller layout"),
            if mnk::auto_pad_layout_enabled() { "on" } else { "off" }.to_owned(),
            "now",
            tr("menu.control.auto_pad.about", "Adapt on-foot keys to the controller layout. Turn off to send the buttons you mapped."),
        ),
        ControlRow::PromptStyle => (
            tr("menu.control.prompts", "Button prompts"),
            mnk::prompt_mode().as_str().to_owned(),
            "next start",
            tr("menu.control.prompts.about", "On-screen icon style: auto (PC key caps with bindings.ini), keys, xbox, or playstation."),
        ),
        ControlRow::Bind(i) => {
            let m = mnk::CONTROLS[i];
            (control_label(&m), mnk::format_binding(m.key), "rebind", control_about(&m))
        }
        ControlRow::ResetDefaults => (
            tr("menu.control.reset", "Reset controls to defaults"),
            "press Enter".to_owned(),
            "now",
            tr("menu.control.reset.about", "Restore all default Mouse & Keyboard settings and bindings in bindings.ini."),
        ),
    }
}

/// The side bar, header and hints: what every category shows.
fn frame(s: &State, page: usize, total: usize) -> View {
    let (name_key, name, about_key, about_text) = CATEGORIES[page];
    let console = if bogdy_gpu::console::current() == bogdy_gpu::console::Console::SeriesS { "S" } else { "X" };
    let run = RUN_OUTPUT.lock().unwrap_or_else(|e| e.into_inner()).size;
    let mut chain = Vec::new();
    if let Some([w, h, out_w, out_h]) = bogdy_gpu::dlss::dispatch_sizes() {
        chain.push((format!("{w}x{h}"), neon::TEXT));
        if let Some(upscaler) = upscaler_chosen(s) {
            chain.push((words(upscaler), neon::CYAN));
        }
        chain.push((format!("{out_w}x{out_h}"), neon::GOLD));
    } else if run.0 > 0 {
        chain.push((format!("{}x{}", run.0, run.1), neon::GOLD));
    }
    let waiting = (0..s.opts.len()).filter(|&o| s.opts[o].def.in_menu(gpu()) && pending(s, o)).count();
    let total_rows = total;
    View {
        subtitle: format!("{}  \u{00B7}  Xbox Series {console}", tr("menu.brand.settings", "Engine settings")),
        chain,
        pending: (waiting > 0).then(|| format!("{}: {waiting}", tr("menu.restart_needed", "Restart to apply"))),
        categories: shown_pages(s)
            .into_iter()
            .map(|p| (tr(CATEGORIES[p].0, CATEGORIES[p].1), p == page))
            .collect(),
        title: tr(name_key, name),
        about_title: tr(about_key, about_text),
        total: total_rows,
        selected: s.menu.cursor[page].min(total.saturating_sub(1)),
        first: s.menu.top[page],
        hints: hints(s),
        ..View::default()
    }
}

fn hints(s: &State) -> Vec<(&'static str, &'static str)> {
    if s.menu.rebind.is_some() {
        return vec![
            (tr("menu.key.any", "Key / Mouse 1-5"), tr("menu.hint.bind", "bind")),
            ("Esc", tr("menu.hint.cancel", "cancel")),
            (tr("menu.key.delete", "Delete"), tr("menu.hint.clear", "clear")),
        ];
    }
    if s.menu.edit.is_some() {
        return vec![
            ("\u{2190} \u{2192}", tr("menu.hint.choose", "choose")),
            ("A / Enter", tr("menu.hint.set", "set")),
            ("B / Esc", tr("menu.hint.cancel", "cancel")),
        ];
    }
    vec![
        ("\u{2191} \u{2193}", tr("menu.hint.move", "move")),
        ("\u{2190} \u{2192} / LB RB", tr("menu.hint.tab", "category")),
        ("A / Enter", tr("menu.hint.change", "change")),
        ("B / Esc / F10", tr("menu.hint.close", "close")),
        (tr("menu.key.mouse", "Mouse"), tr("menu.hint.mouse", "click, wheel, right button back")),
    ]
}

fn controls_view(s: &State) -> View {
    let list = control_rows();
    let mut view = frame(s, CONTROLS_PAGE, list.len());
    let at = view.selected;
    for slot in 0..VISIBLE {
        let Some(&item) = list.get(view.first + slot) else { break };
        let selected = view.first + slot == at;
        let (label, value, when, _) = control_row_view(item);
        let editing = s.menu.edit.filter(|_| selected);
        let listening = selected && s.menu.rebind.is_some();
        let value = match editing {
            Some(e) => words(&control_choice_text(item, e)),
            None if listening => tr("menu.value.press_key", "press a key...").to_owned(),
            None => words(&value),
        };
        let badge = match when {
            "next start" => (tr("menu.badge.restart", "RESTART"), neon::GOLD),
            "rebind" => (tr("menu.badge.rebind", "REBIND"), neon::DIM),
            _ => (tr("menu.badge.instant", "INSTANT"), neon::MINT),
        };
        view.rows.push(RowView {
            label: label.to_owned(),
            value,
            badge: Some(badge),
            arrows: control_choice_count(item) > 0,
            editing: editing.is_some() || listening,
            ..RowView::default()
        });
    }
    if let Some(&item) = list.get(at) {
        let (label, _, _, about) = control_row_view(item);
        view.name = label.to_owned();
        view.about = about.to_owned();
    }
    view.effect = if s.menu.rebind.is_some() {
        (tr("menu.effect.listening", "Press any keyboard key or Mouse1..Mouse5 to bind. Esc cancels; Delete clears.").to_owned(), neon::AMBER)
    } else if let Some(ControlRow::Bind(i)) = list.get(at).copied() {
        (say("menu.effect.control_default", &[&mnk::default_shown(&mnk::CONTROLS[i])]), neon::MINT)
    } else {
        (say("menu.effect.controls", &[]), neon::MINT)
    };
    let status = s.menu.note.clone().unwrap_or_else(|| match mnk::bindings_path() {
        Some(p) => say("menu.status.file", &[&p.display()]),
        None => say("menu.status.controls_inactive", &[]),
    });
    view.status = (status, neon::DIM);
    view
}

fn settings_view(s: &State) -> View {
    let page = s.menu.page;
    let list = on_page(s, page);
    let mut view = frame(s, page, list.len());
    let at = view.selected;
    for slot in 0..VISIBLE {
        let Some(&o) = list.get(view.first + slot) else { break };
        let opt = &s.opts[o];
        let edit = s.menu.edit.filter(|_| view.first + slot == at);
        let shown = edit.map_or(opt.wanted, pick);
        let locked = opt.env.is_some() || opt.def.read_only();
        let (value, quiet) = match &opt.env {
            Some((text, _)) => (words(text), true),
            None => shown_value(s, o, shown),
        };
        let slider = (opt.def.target == Target::FirstPersonFov)
            // Like the launcher, the leftmost stop restores the game's own FOV.
            .then(|| index(shown) as f32 / opt.def.choices.len() as f32);
        view.rows.push(RowView {
            label: label(opt.def).to_owned(),
            value,
            badge: Some(badge(s, o)),
            arrows: !locked && slider.is_none(),
            editing: edit.is_some(),
            slider,
            quiet,
        });
    }
    let Some(&o) = list.get(at) else { return view };
    let opt = &s.opts[o];
    view.name = label(opt.def).to_owned();
    view.about = about(opt.def).to_owned();
    let to = s.menu.edit.map_or(opt.wanted, pick);
    view.effect = match (&opt.env, lock_var(opt)) {
        (Some((text, _)), Some(var)) => (bogdy_core::i18n::format("menu.fixed_by_launcher", &[&var, text]), neon::VIOLET),
        _ => effect_line(effective(s, o, to)),
    };
    let status = if let Some(note) = &s.menu.note {
        (note.clone(), neon::AMBER)
    } else if s.manager.is_none() && opt.def.target.in_block() {
        (say("menu.status.no_hooks", &[]), neon::RED)
    } else if opt.env.is_none() && pending(s, o) && opt.def.key != "picture_mode" {
        (format!("{} {}", tr("menu.this_run", "This run:"), shown_value(s, o, opt.running).0), neon::DIM)
    } else {
        (super::ours_status(opt.def.target), neon::DIM)
    };
    view.status = status;
    view
}

/// The panel for the menu as it stands, shown from the next present.
fn show(s: &mut State) {
    overlay::show_scene(panel(s));
}

/// The menu as it stands, drawn.
fn panel(s: &mut State) -> Scene {
    let page = s.menu.page;
    // The list scrolls to the cursor, however it moved.
    let at = s.menu.cursor[page];
    let top = &mut s.menu.top[page];
    *top = (*top).clamp((at + 1).saturating_sub(VISIBLE), at);
    let previous = s.menu.slider.take();
    let view = if page == CONTROLS_PAGE {
        controls_view(s)
    } else {
        let list = on_page(s, page);
        // The slider takes the mouse while its row is shown and no other
        // value is being chosen.
        let found = (view::VISIBLE.min(list.len()) > 0)
            .then(|| {
                (s.menu.top[page]..list.len().min(s.menu.top[page] + VISIBLE))
                    .find(|&row| s.opts[list[row]].def.target == Target::FirstPersonFov)
            })
            .flatten()
            .filter(|&row| row == s.menu.cursor[page] || s.menu.edit.is_none());
        if let Some(row) = found {
            s.menu.slider = Some(previous.unwrap_or_else(|| fov::Slider::new(row, list[row])));
        }
        if let Some(slider) = &mut s.menu.slider {
            slider.slot = slider.row - s.menu.top[page];
        }
        settings_view(s)
    };
    s.menu.shown = (view.categories.len(), view.rows.len());
    view::draw(&view)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_let_the_vram_check_hold_only_live_upscaler_changes() {
        assert!(refusable_upscaler_change(Target::Upscaler, &When::Reset, true));
        assert!(refusable_upscaler_change(Target::UpscalerScale, &When::Now, true));
        assert!(!refusable_upscaler_change(Target::Upscaler, &When::Reset, false), "no change");
        assert!(!refusable_upscaler_change(Target::Upscaler, &When::Start("x"), true), "already at the next start");
        assert!(!refusable_upscaler_change(Target::FirstPersonFov, &When::Now, true), "another option");
    }

    #[test]
    fn amd_shadow_rows_move_only_on_amd_with_the_switch() {
        assert!(amd_shadow_rows(true, Some("1"), "local_shadow_quality"));
        assert!(!amd_shadow_rows(false, Some("1"), "local_shadow_quality"));
        assert!(!amd_shadow_rows(true, None, "local_shadow_quality"));
        assert!(amd_shadow_rows(true, Some(" on "), "local_shadow_quality"));
        assert!(!amd_shadow_rows(true, Some("0"), "local_shadow_quality"));
        assert!(!amd_shadow_rows(true, Some("1"), "tree_quality"));
        assert!(!amd_shadow_rows(true, Some("1"), "reflection_quality"));
    }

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
        const CHILD: &str = "BOGDY_TEST_REBIND_ESCAPE";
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
                .env("BOGDY_MNK", "1")
                .env("BOGDY_MNK_BINDINGS", &path)
                .env("BOGDY_DATA_DIR", &path)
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
        assert_eq!(std::env::var_os("BOGDY_MNK_BINDINGS").as_deref(), Some(path.as_os_str()));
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
        const CHILD: &str = "BOGDY_TEST_REFLECTION_RESTART";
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
                let opt = &s.opts[rows[row]];
                assert_eq!(badge(s, rows[row]).0, "NEXT START");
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
        for keys in ORDERED {
            for &key in keys {
                assert!(SETTINGS.iter().any(|s| s.key == key), "no row {key}");
            }
        }
        for def in SETTINGS.iter().filter(|s| s.in_menu(Vendor::Any)) {
            assert!(category(def) < PAGE_COUNT && category(def) != CONTROLS_PAGE, "{}", def.key);
        }
        let display = SETTINGS.iter().find(|s| s.key == "resolution").unwrap();
        assert_eq!(category(display), 0);
    }

    /// This file without its tests: the code the menu writes with.
    fn menu_source() -> &'static str {
        let all = include_str!("menu.rs");
        &all[..all.find("\nmod tests {").expect("the tests module")]
    }

    #[test]
    fn every_text_the_menu_asks_for_is_in_the_catalog_and_none_is_written_past_it() {
        let source = menu_source();
        let mut asked = 0;
        for call in ["tr(\"", "say(\""] {
            for (at, _) in source.match_indices(call) {
                let (key, rest) = source[at + call.len()..].split_once('"').unwrap();
                asked += 1;
                let english = bogdy_core::i18n::lookup_exact("en", key).unwrap_or_else(|| panic!("{key}: not in the catalog"));
                assert!(bogdy_core::i18n::lookup_exact("es", key).is_some(), "{key}: no Spanish");
                if let Some((written, _)) = rest.strip_prefix(", \"").and_then(|r| r.split_once('"')) {
                    assert_eq!(english, written.replace("\\u{00B7}", "\u{00B7}"), "{key}");
                }
            }
        }
        assert!(asked >= 80, "{asked}");
        // A note, status or effect never starts from a literal.
        for literal in ["note = Some(\"", "note = Some(format!", "=> format!(\"File", "(\"Applies", "(\"No hooks"] {
            assert!(!source.contains(literal), "{literal} is written past the catalog");
        }
    }

    #[test]
    fn every_word_a_row_can_show_has_its_spanish() {
        use bogdy_game::settings::SETTINGS;
        let es = |key: &str| bogdy_core::i18n::lookup_exact("es", key);
        for m in mnk::CONTROLS {
            for (what, english) in [("label", m.label), ("about", m.about)] {
                let key = format!("control.{}.{what}", m.key.to_ascii_lowercase());
                assert_eq!(bogdy_core::i18n::lookup_exact("en", &key), Some(english), "{key}");
                assert!(es(&key).is_some_and(|t| t != english), "{key}: no Spanish");
            }
        }
        // Names that are the same in every language.
        const NAMES: [&str; 10] = ["launcher", "dlss", "fsr", "xess", "bogdy", "ps5", "en", "es", "fr", "hardware"];
        for def in SETTINGS.iter().filter(|d| d.in_menu(Vendor::Any) && d.target != Target::PictureMode) {
            for text in def.choices.iter().map(|c| c.text).chain(def.target.layer_default()) {
                let word = text.len() > 4 && text.chars().all(|c| c.is_ascii_alphabetic() || " -,".contains(c));
                if !word || NAMES.contains(&text) {
                    continue;
                }
                let id = catalog_id(text);
                let known = ["menu.value", "menu.choice"].iter().any(|at| es(&format!("{at}.{id}")).is_some())
                    || words(text) != text
                    || bogdy_core::i18n::lookup("menu.default.dlss_or_fsr") == Some(text)
                    || bogdy_core::i18n::lookup("menu.default.picture_custom") == Some(text);
                assert!(known, "{}: {text:?} has no Spanish", def.key);
            }
        }
    }

    #[test]
    fn words_keep_the_english_and_take_who_gave_a_value_apart() {
        assert_eq!(words("default (off)"), "default (off)");
        assert_eq!(words("title (high)"), "title (high)");
        assert_eq!(words("title"), "title");
        assert_eq!(words("PS5 preset (ultra)"), "PS5 preset (ultra)");
        assert_eq!(words("90 deg"), "90 deg");
        assert_eq!(words("150%"), "150%");
        assert_eq!(words("W, Mouse5"), "W, Mouse5");
    }

    /// The menu in each language, written to `BOGDY_UI_SNAPSHOT`.
    #[test]
    fn snapshot_of_the_menu() {
        use crate::settings::load;
        const CHILD: &str = "BOGDY_TEST_MENU_SNAPSHOT";
        let Some(language) = std::env::var_os(CHILD) else {
            for language in ["en", "es", "fr"] {
                let output = std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", std::thread::current().name().unwrap(), "--nocapture"])
                    .env(CHILD, language)
                    .env("BOGDY_LANGUAGE", language)
                    .env("BOGDY_MNK_BINDINGS", std::env::temp_dir().join(format!("bogdy-snapshot-bindings-{}.ini", std::process::id())))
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
        std::fs::write(&path, "[picture]\nresolution = 2560x1440\nupscaler = fsr\nupscaler_mode = quality\nframe_generation = 2x\n").unwrap();
        load(path);
        bogdy_core::i18n::set_language(Some(&language));
        let mut guard = state();
        let s = guard.as_mut().unwrap();
        s.live = true;
        s.menu.open = true;
        for (name, page, row, editing) in [
            ("display", 0, 0, false),
            ("upscaling", 1, 8, true),
            ("performance", 2, 0, false),
            ("image", 3, 0, false),
            ("ray-tracing", 4, 0, false),
            ("textures", TEXTURES_PAGE, 0, false),
            ("game", 6, 0, false),
            ("controller", 7, 0, false),
            ("advanced", UNTESTED_PAGE, 0, false),
            ("controls", CONTROLS_PAGE, 12, false),
        ] {
            s.menu.page = page;
            s.menu.cursor[page] = row;
            s.menu.edit = None;
            if editing {
                act_on(s, CONFIRM);
                act_on(s, RIGHT);
            }
            let scene = panel(s);
            assert_eq!(s.menu.shown.1, VISIBLE.min(if page == CONTROLS_PAGE { control_rows().len() } else { on_page(s, page).len() }));
            assert!(scene.texts().contains("BOGDY VI"), "{}", scene.texts());
            if let Ok(dir) = std::env::var("BOGDY_UI_SNAPSHOT") {
                // The menu's scale at each output: 1 at 1080 rows.
                for (rows, scale) in [(1080, 1.0), (1440, 4.0 / 3.0), (2160, 2.0)] {
                    let file = std::path::Path::new(&dir).join(format!("f10-{name}-{language}-{rows}p.png"));
                    std::fs::write(file, overlay::scene::snapshot(&scene, scale)).unwrap();
                }
            }
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_mouse_clicks_on_release_and_arrows_commit() {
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
                layer: None, preset: None, over: None,
            }],
            menu: Menu { open: true, ..Menu::default() },
            manager: None,
            live: false,
            applied: false,
        };
        panel(&mut s);
        // The first row's "next" arrow.
        let next = [1060.0, view::row_middle(0)];
        // A button already down when the menu opened clicks nothing.
        mouse::step(&mut s, next, [true, false], 0);
        mouse::step(&mut s, next, [false, false], 0);
        assert_eq!(s.opts[0].wanted, None);
        mouse::step(&mut s, next, [true, false], 0);
        assert_eq!(s.opts[0].wanted, None);
        assert!(mouse::step(&mut s, next, [false, false], 0));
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
        assert!(start(Target::FrameGenerator, "bogdy", false));
        assert!(!start(Target::FrameGenerator, "dlss", false));
        assert!(!start(Target::FrameGeneration, "4x", false));
        assert!(start(Target::FrameGenerator, "fsr", true));
        assert!(!start(Target::FrameGenerator, "fsr", false));
        assert!(start(Target::FrameGeneration, "off", true));
        assert!(!start(Target::FrameGeneration, "2x", false));
    }
}
