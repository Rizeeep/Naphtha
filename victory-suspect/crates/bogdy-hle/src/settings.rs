//! The layer's settings for the title (`bogdy_game::settings`): the
//! settings file beside the saves, the values it gives put into the
//! title's settings blocks at the title's own points, and the menu over
//! the game that changes them (F10, [`input`]).
//!
//! How a value reaches the title: at the entry of every
//! `frame_settings_mgr_apply` ([`applying`]), the block the title is about
//! to make current gets every value of ours, so the boot apply has them
//! before anything reads them. What this run puts in is fixed at the start
//! for an option that takes effect at the next start. An option that takes
//! effect while the title runs is changed the way the title's menu pages
//! change a setting: at the entry of the condition of the settings
//! manager's update ([`asking`]), which the title asks every frame, a copy
//! of the current block with the new value goes to the manager's set. The set keeps it as
//! pending, which the update then commits through the apply, or, for a
//! field of the title's restart list, as restart-pending with a frame
//! reset asked for, which the render thread commits at its next frame
//! boundary before it makes the renderer's resources again
//! (`bogdy_game::settings::When::Reset`).
//!
//! The output size the title takes only at its start: the row is saved to
//! the file, and the start script hands it on in `SUSPECT_RESOLUTION`.
//!
//! The same way, once the world draws, the HDR black level is given one
//! step off for a frame and then back, so the title's HDR picture takes its
//! HDR settings at a start where it would not (`hdr_step`).

mod file;
mod menu;
mod profiles;

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};

use bogdy_game::hooks::SettingsManager;
use bogdy_game::settings::{BLOCK_SIZE, Kind, SETTINGS, ScreenEffect, Setting, Switch, Target, When, size, size_of};

pub(crate) use menu::{APPLY, DISCARD, BACK_PADS, BackPads, PAD_BACK, SCRIPT_BACK, input_with_pad_ids};
pub use menu::{
    BACK, CONFIRM, DOWN, FIRST_PERSON, LEFT, NEXT_PAGE, PREV_PAGE, RIGHT, TOGGLE, UP, input,
    input_with_keys,
};

/// An option's value: one of its choices, or `None`, the title's own (the
/// layer's, for one of the layer's options).
type Pick = Option<usize>;

struct Opt {
    def: &'static Setting,
    /// The file's value.
    wanted: Pick,
    /// What this run puts into the title: the file's value at the start for
    /// an option that takes effect at the next start, the last one given to
    /// the title for one that takes effect at once.
    running: Pick,
    /// A change of an option that takes effect at once, waiting for the
    /// manager's next update.
    queued: Option<Pick>,
    /// The title's own value as its blocks carry it where ours is not in
    /// them (read at its first apply for every option).
    title: Option<f64>,
    /// The environment's value, when a variable fixes the option: its text
    /// and the number.
    env: Option<(String, f64)>,
    /// The launcher's suggestion ([`suggested`]): used while the file says
    /// default, never fixing the row.
    suggested: Option<(String, f64)>,
}

fn definitions() -> impl Iterator<Item = &'static Setting> {
    SETTINGS.iter()
}

fn layer_default(def: &Setting) -> Option<&'static str> {
    match def.key {
        "panel_position" => Some("top-left"),
        "overlay_opacity" => Some("80%"),
        _ => def.target.layer_default(),
    }
}

impl Opt {
    /// The number this run writes, if any.
    fn written(&self) -> Option<f64> {
        self.env
            .as_ref()
            .map(|e| e.1)
            .or_else(|| self.running.map(|i| self.def.choices[i].value))
            .or_else(|| self.suggested.as_ref().map(|e| e.1))
    }

    /// When a change takes effect in this run. One of the layer's own
    /// options does not go through the title's settings manager.
    fn when(&self, live: bool) -> When {
        match self.def.when {
            When::Now | When::Reset if !live && self.def.target.in_block() => {
                When::Start("no hook of the condition of the settings manager's update")
            }
            When::Reset if matches!(self.def.target, Target::Upscaler | Target::UpscalerScale) && !bogdy_gpu::dlss::live() => {
                When::Start("none of DLSS, FSR and XeSS is there, or no hook of the title's frame reset")
            }
            When::Now if self.waits_for_xess() => When::Start("XeSS frame generation is chosen at startup"),
            w => w,
        }
    }

    /// Intel's swap chain generates, so XeSS comes and goes with a start.
    fn waits_for_xess(&self) -> bool {
        use bogdy_gpu::dlssfg::{xess_asked, xess_presents};
        match self.def.target {
            Target::FrameGeneration => xess_presents() || xess_asked(),
            Target::FrameGenerator => {
                xess_presents() || self.wanted.is_some_and(|i| self.def.choices[i].text == "xess")
            }
            _ => false,
        }
    }

    fn text(&self, pick: Pick) -> String {
        match pick {
            None if self.def.target == Target::FirstPersonFov => "Game default".to_owned(),
            Some(i) if self.def.target == Target::FirstPersonFov => format!("{} deg", self.def.choices[i].text),
            Some(i) if matches!(self.def.target, Target::Upscaler) && self.def.choices[i].text == "off" => {
                "Game Default (TAAU)".to_owned()
            }
            Some(i) if self.def.target == Target::PictureMode => {
                let text = self.def.choices[i].text;
                bogdy_core::i18n::lookup(&format!("menu.choice.picture_mode.{}", text.replace('-', "_")))
                    .map_or_else(|| text.to_owned(), str::to_owned)
            }
            Some(i) => self.def.choices[i].text.to_owned(),
            None if let Some((text, _)) = &self.suggested => format!("launcher ({text})"),
            None if let Some(ours) = layer_default(self.def) => format!("default ({ours})"),
            None => match self.title {
                Some(v) => format!("title ({})", self.number(v)),
                None => "title".to_owned(),
            },
        }
    }

    /// A number as its choice's text if one has it.
    fn number(&self, v: f64) -> String {
        if let Some(c) = self.def.choices.iter().find(|c| (c.value - v).abs() < 1e-4) {
            return c.text.to_owned();
        }
        if let Target::OutputSize { .. } = self.def.target {
            let (w, h) = size_of(v);
            return format!("{w}x{h}");
        }
        let t = format!("{v:.3}");
        t.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

struct State {
    path: PathBuf,
    file: file::File,
    opts: Vec<Opt>,
    menu: menu::Menu,
    /// The title's settings manager as the hooks found it, and whether its
    /// update is hooked (changes at once).
    manager: Option<&'static SettingsManager>,
    live: bool,
    /// The title's first apply was seen.
    applied: bool,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
/// A change waits for the manager's update: the one thing the update's
/// hook reads while none does.
static QUEUED: AtomicBool = AtomicBool::new(false);

// Whole degrees, with zero reserved for the game's own camera. The camera
// reads this on its hot path, including during an uncommitted F10 preview.
static FIRST_PERSON_FOV: AtomicU8 = AtomicU8::new(0);

/// Horizontal first-person FOV at 16:9, or None to leave the game in control.
pub fn first_person_fov() -> Option<f32> {
    let degrees = FIRST_PERSON_FOV.load(Ordering::Relaxed);
    (degrees != 0).then_some(f32::from(degrees))
}

/// The virtual keys of the menu and the monitor ([`set_keys`]).
static MENU_VK: AtomicU8 = AtomicU8::new(0x79);
static MONITOR_VK: AtomicU8 = AtomicU8::new(0x78);

/// The key that opens and closes the menu (F10 unless the player chose another).
pub(crate) fn menu_key() -> u8 {
    MENU_VK.load(Ordering::Relaxed)
}

/// The menu key's name, as its row has it.
pub(crate) fn menu_key_name() -> &'static str {
    bogdy_game::settings::MENU_KEYS.iter().find(|k| k.1 == menu_key()).map_or("F10", |k| k.0)
}

/// The menu is over the game now.
pub(crate) fn menu_open() -> bool {
    state().as_ref().is_some_and(|s| s.menu.is_open())
}

/// The key that changes the monitor's size (F9 unless the player chose another).
pub(crate) fn monitor_key() -> u8 {
    MONITOR_VK.load(Ordering::Relaxed)
}

/// The two keys by what the file or the environment says. The menu's wins: with both on one
/// key the monitor gets its usual one back, or F10 where the menu has that.
fn two_keys(menu: Option<u8>, monitor: Option<u8>) -> (u8, u8) {
    let menu = menu.unwrap_or(0x79);
    let monitor = monitor.unwrap_or(0x78);
    if monitor != menu {
        (menu, monitor)
    } else if menu != 0x78 {
        (menu, 0x78)
    } else {
        (menu, 0x79)
    }
}

fn set_keys() {
    let key = |switch: Switch| bogdy_core::switches::var(switch.var()).and_then(|t| bogdy_game::settings::menu_key(&t));
    let (menu, monitor) = two_keys(key(Switch::MenuKey), key(Switch::MonitorKey));
    MENU_VK.store(menu, Ordering::Relaxed);
    MONITOR_VK.store(monitor, Ordering::Relaxed);
}

/// F9 changed the monitor's size: kept in the file as its row, a moment later and by a thread
/// of its own (several presses are one write), unless a variable fixes it.
pub(crate) fn note_monitor(mode: bogdy_gpu::overlay::perf::Mode) {
    static PRESS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let press = PRESS.fetch_add(1, Ordering::AcqRel) + 1;
    let (path, def) = {
        let mut guard = state();
        let Some(s) = guard.as_mut() else { return };
        let Some(o) = s.opts.iter_mut().find(|o| o.def.target == Target::Switch(Switch::Monitor)) else { return };
        if o.env.is_some() {
            return;
        }
        o.wanted = o.def.choices.iter().position(|c| c.text == mode.word());
        o.running = o.wanted;
        (s.path.clone(), o.def)
    };
    let written = std::thread::Builder::new().name("suspect-settings".into()).spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(1500));
        if PRESS.load(Ordering::Acquire) != press {
            return;
        }
        let mut file = file::File::parse("");
        // Once more if the menu wrote the file meanwhile.
        let saved = save_choice(&path, &mut file, def, mode.word()).or_else(|_| save_choice(&path, &mut file, def, mode.word()));
        match saved {
            Ok(()) => {
                if let Some(s) = state().as_mut() {
                    s.file = file;
                }
            }
            Err(e) => tracing::warn!(%e, "settings: the monitor's size is not kept"),
        }
    });
    if let Err(e) = written {
        tracing::warn!(%e, "settings: the monitor's size is not kept");
    }
}

/// The options in force that say most about a run, each as its key and its value's own word
/// (never translated): what the benchmark and the reports write. The upscaler is the one that
/// runs, which is not the chosen one where that one's files are missing.
fn in_force(s: &State) -> Vec<(&'static str, String)> {
    let upscaler = bogdy_gpu::dlss::in_use();
    s.opts
        .iter()
        .filter(|o| o.def.in_menu() && !o.def.read_only())
        .filter(|o| !matches!(o.def.page, bogdy_game::settings::Page::Monitor | bogdy_game::settings::Page::Controller))
        .filter(|o| upscaler != "off" || o.def.target != Target::UpscalerScale)
        .filter_map(|o| {
            let value = match (&o.env, o.running) {
                _ if o.def.target == Target::Upscaler => upscaler.to_owned(),
                (Some((text, _)), _) => text.clone(),
                (None, Some(i)) => o.def.choices[i].text.to_owned(),
                (None, None) => o.suggested.as_ref().map(|s| s.0.clone()).or_else(|| o.def.target.layer_default().map(str::to_owned))?,
            };
            Some((o.def.key, value))
        })
        .collect()
}

/// The title's own options in force in the player's words, for the monitor:
/// what the title was given, which only it can say it runs. The layer's
/// technologies (upscaler, frame generation, Reflex and the rest) are said
/// from what runs (`bogdy_gpu::running`), not from these.
fn modes_in_words() -> Vec<String> {
    let all = state().as_ref().map(in_force).unwrap_or_default();
    let of = |key: &str| all.iter().find(|o| o.0 == key).map(|o| menu::words(&o.1));
    let mut out = Vec::new();
    for (key, name, en) in [("ray_tracing", "perf.mode_rt", "Ray tracing"), ("texture_detail", "perf.mode_textures", "Textures")] {
        if let Some(value) = of(key) {
            out.push(format!("{}: {value}", bogdy_core::i18n::lookup(name).unwrap_or(en)));
        }
    }
    out
}

// The menu writes only the choice. The weather thread owns all game memory changes.
static RAIN_FIX: AtomicU8 = AtomicU8::new(0);
static RAIN_HOOK: AtomicBool = AtomicBool::new(false);

/// None follows the launcher, so its environment value never locks F10.
pub fn rain_fix() -> Option<bool> {
    match RAIN_FIX.load(Ordering::Relaxed) {
        1 => Some(false),
        2 => Some(true),
        _ => None,
    }
}

/// Called once during startup, after the weather update hook is ready.
pub fn set_rain_hook_available() {
    RAIN_HOOK.store(true, Ordering::Relaxed);
}

fn state() -> std::sync::MutexGuard<'static, Option<State>> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// The choice of `s` whose text is `value` (any case) or whose number it
/// is; `Some(None)` for `default`, `None` if it is neither.
fn parse(s: &Setting, value: &str) -> Option<Pick> {
    if s.is_default_value(value) {
        return Some(None);
    }
    let value = carried_over(s.key, value);
    if let Some(i) = s
        .choices
        .iter()
        .position(|c| c.text.eq_ignore_ascii_case(value))
    {
        return Some(Some(i));
    }
    let n = value.parse::<f64>().ok()?;
    s.choices
        .iter()
        .position(|c| (c.value - n).abs() < 1e-4)
        .map(Some)
}

/// A value under the name it has now: V2.1's own frame generator is gone
/// (FSR's runs on every card), and the display mode takes the words the
/// environment variable takes (`fullscreen` is borderless: the layer's swap
/// chain never takes the screen exclusively). Two picture modes were named for FSR. The
/// monitor's top centre answers to its American spelling too.
fn carried_over<'a>(key: &str, value: &'a str) -> &'a str {
    let is = |names: &[&str]| names.iter().any(|n| value.eq_ignore_ascii_case(n));
    match key {
        "monitor_corner" if is(&["top center"]) => "top centre",
        "frame_generator" if is(&["mvfg"]) => "fsr",
        "display_mode" if is(&["fullscreen", "exclusive", "borderless-fullscreen", "borderless_fullscreen"]) => "borderless",
        "display_mode" if is(&["window"]) => "windowed",
        "picture_mode" => bogdy_game::settings::picture_mode_key(value),
        _ => value,
    }
}

/// V2.1 keys that changed nothing there either (no reader of them was found).
const RETIRED: [&str; 4] = ["desired_fps", "texture_quality", "graphics_quality_preset", "sharpen_intensity"];

/// V2.1's mouse rows, moved into `bindings.ini`: `(key, value)` of the lines
/// that still say something.
fn old_mouse_choices(file: &file::File) -> Vec<(&'static str, String)> {
    ["mouse_sensitivity", "mouse_invert_y"]
        .into_iter()
        .filter_map(|key| {
            let value = file.entries().filter(|e| e.key == key).last()?.value.to_owned();
            (!value.eq_ignore_ascii_case("default")).then_some((key, value))
        })
        .collect()
}

/// Puts an old mouse choice into `bindings.ini`, unless that already says
/// something else than its default. `true`: done with the old line.
fn carry_mouse(key: &str, value: &str) -> bool {
    use crate::modules::gameinput::mnk;
    if !mnk::enabled() {
        return false;
    }
    let saved = match key {
        "mouse_sensitivity" => match value.parse::<f32>() {
            // V2.1's was a multiplier of its default.
            Ok(times) if times.is_finite() && times > 0.0 => {
                let default = mnk::DEFAULT_AIM_SENSITIVITY;
                if (mnk::aim_sensitivity() - default).abs() > 1e-6 {
                    return true;
                }
                mnk::set_aim_sensitivity(default * times).map(drop)
            }
            _ => return true,
        },
        _ => {
            if mnk::invert_y() || !matches!(value.to_ascii_lowercase().as_str(), "on" | "1" | "true") {
                return true;
            }
            mnk::set_invert_y(true).map(drop)
        }
    };
    match saved {
        Ok(()) => println!("settings       {key} = {value} moved to bindings.ini"),
        Err(ref e) => tracing::warn!("settings: {key} not moved to bindings.ini ({e})"),
    }
    saved.is_ok()
}

/// Overlay percentages accept 85, 85% and the equivalent factor 0.85.
fn parse_panel_scale_env(text: &str, min: u32, max: u32) -> Option<f64> {
    let text = text.trim();
    if let Ok(percent) = text.parse::<f64>()
        && (f64::from(min)..=f64::from(max)).contains(&percent)
    {
        return Some(percent / 100.0);
    }
    parse_scale_env(text, f64::from(min) / 100.0, f64::from(max) / 100.0)
}

fn parse_scale_env(text: &str, min: f64, max: f64) -> Option<f64> {
    let t = text.trim();
    let v = if let Some(pct) = t.strip_suffix('%') {
        pct.trim().parse::<f64>().ok()? / 100.0
    } else {
        t.parse::<f64>().ok()?
    };
    (v.is_finite() && (min..=max).contains(&v)).then_some(v)
}

fn parse_frame_rate_env(text: &str) -> Option<f64> {
    text.trim()
        .parse::<u32>()
        .ok()
        .filter(|r| (1..=1000).contains(r))
        .map(f64::from)
}

/// The environment's value for `s`, if a variable fixes it.
fn env(s: &Setting) -> Option<(String, f64)> {
    env_named(s, s.env?)
}

/// The launcher's suggestions (`SUSPECT_<X>_DEFAULT`): the value while the file
/// leaves the option at default, without fixing the row (F10 can change it).
const LAUNCHER_DEFAULTS: [(&str, &str); 2] = [
    ("SUSPECT_UPSCALER_SCALE", "SUSPECT_UPSCALER_SCALE_DEFAULT"),
    ("SUSPECT_FRAME_GENERATION", "SUSPECT_FRAME_GENERATION_DEFAULT"),
];

/// The launcher's suggestion for `s` ([`LAUNCHER_DEFAULTS`]).
fn suggested(s: &Setting) -> Option<(String, f64)> {
    let var = s.env?;
    let (_, default) = LAUNCHER_DEFAULTS.iter().find(|(v, _)| *v == var)?;
    env_named(s, default)
}

/// The value variable `var` gives for `s`.
fn env_named(s: &Setting, var: &str) -> Option<(String, f64)> {
    let text = std::env::var(var).ok()?;
    let value = match s.target {
        Target::UpscalerScale => text
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|v| (0.33..=1.0).contains(v)),
        Target::Field { .. } => parse_frame_rate_env(&text),
        // One of the option's own values, by its text, or its number; off
        // also leaves the title's upscaler unhooked
        // (`bogdy_gpu::dlss::wanted`).
        Target::Upscaler | Target::FrameGenerator => match text.trim() {
            "0" if s.target == Target::Upscaler => Some(0.0),
            "1" => Some(1.0),
            "2" => Some(2.0),
            "3" if s.target == Target::Upscaler => Some(3.0),
            t => s.choices.iter().find(|c| c.text.eq_ignore_ascii_case(t)).map(|c| c.value),
        },
        // A strength from 0 to 1, or off.
        Target::Sharpening => match text.trim() {
            t if t.eq_ignore_ascii_case("off") => Some(0.0),
            t => t.parse::<f64>().ok().filter(|v| (0.0..=1.0).contains(v)),
        },
        // Upscaler sharpening filter: rcas (0), cas (1) or nis (2).
        Target::Sharpener => match text.trim().to_ascii_lowercase().as_str() {
            "0" | "rcas" => Some(0.0),
            "1" | "cas" => Some(1.0),
            "2" | "nis" => Some(2.0),
            _ => None,
        },
        // One of the option's own values, by its text.
        Target::Reflex => s.choices.iter().find(|c| c.text.eq_ignore_ascii_case(text.trim())).map(|c| c.value),
        // `frame_warp` is intentionally settings-only (`env: None`).
        Target::FrameWarp => None,
        // Degrees, using the exact same parse + clamp policy as `bogdy_gpu::framewarp`.
        Target::FrameWarpReach => bogdy_gpu::framewarp::parse_reach_env(&text).map(f64::from),
        // The same, or the variable's numbers: 0 none, 1 or 2 one picture
        // to each frame, 3 two, 4 three.
        Target::FrameGeneration => match text.trim() {
            "0" => Some(0.0),
            "1" | "2" => Some(1.0),
            "3" => Some(2.0),
            "4" => Some(3.0),
            "5" | "6" => Some(5.0),
            t => s.choices.iter().find(|c| c.text.eq_ignore_ascii_case(t)).map(|c| c.value),
        },
        // One of the title's sizes, by its text (`2560x1440`).
        Target::OutputSize { .. } => s.choices.iter().find(|c| c.text.eq_ignore_ascii_case(text.trim())).map(|c| c.value),
        // The levels down, 0 to 2 (0 or 1 for a switch), or one of the
        // option's own values.
        Target::TextureDetail | Target::FirstPerson => match text.trim() {
            "0" => Some(0.0),
            "1" => Some(1.0),
            "2" if s.target == Target::TextureDetail => Some(2.0),
            t => s.choices.iter().find(|c| c.text.eq_ignore_ascii_case(t)).map(|c| c.value),
        },
        Target::Hdr if matches!(text.trim().to_ascii_lowercase().as_str(), "2" | "auto" | "automatic") => Some(2.0),
        Target::RayReconstruction | Target::ScreenEffect(_) | Target::Hdr => {
            match text.trim().to_ascii_lowercase().as_str() {
                "0" | "off" | "false" | "no" => Some(0.0),
                "1" | "on" | "true" | "yes" => Some(1.0),
                _ => None,
            }
        }
        Target::DisplayMode => match text.trim().to_ascii_lowercase().as_str() {
            "windowed" | "window" | "0" => Some(0.0),
            "borderless" | "borderless-fullscreen" | "borderless_fullscreen" | "fullscreen" | "exclusive" | "1" => {
                Some(1.0)
            }
            _ => None,
        },
        Target::FirstPersonFov
        | Target::NeuralRendering
        | Target::NeuralRenderingScale
        | Target::RainFix
        | Target::StickSensitivity(_)
        | Target::StickCurve(_) => None,
        Target::DrawScale => parse_scale_env(&text, 0.20, 1.50),
        Target::CrowdDensity | Target::TrafficDensity => parse_scale_env(&text, 0.0, 1.50),
        Target::PanelScale => parse_panel_scale_env(&text, 75, 200),
        // The switch's own reader takes the text; a choice's number where
        // the text is one, else none of them (-1).
        Target::Switch(_) => Some(
            s.choices
                .iter()
                .find(|c| c.text.eq_ignore_ascii_case(carried_over(s.key, text.trim())))
                .map_or(-1.0, |c| c.value),
        ),
        Target::RtPreset | Target::PictureMode => s.choices.iter().find(|c| c.text.eq_ignore_ascii_case(text.trim())).map(|c| c.value),
        Target::Readout => Some(0.0),
        Target::HdrPaperWhite => bogdy_gpu::hdr::parse_paper_white(&text).map(f64::from),
    };
    match value {
        Some(v) => Some((text.trim().to_owned(), v)),
        None if var == "SUSPECT_FRAME_RATE" => {
            tracing::warn!(
                "settings: ignoring {var}={text}. Use an integer from 1 to 1000 FPS. \
                 Zero does not remove the cap. To raise it above 60 FPS, set SUSPECT_FRAME_RATE=120."
            );
            None
        }
        None => {
            tracing::warn!("settings: {var}={text} is not a value this option takes, not used");
            None
        }
    }
}

/// Gives the layer the value of one of its own options that takes effect
/// while the title runs (`None`: its default); nothing for the others.
fn ours(def: &Setting, value: Option<f64>) {
    use crate::modules::gameinput::sticks;
    use bogdy_gpu::reflex::{self, Mode};
    match def.target {
        Target::Reflex => reflex::set(match value {
            Some(0.0) => Mode::Off,
            Some(2.0) => Mode::Boost,
            _ => Mode::On,
        }),
        Target::FrameWarp => bogdy_gpu::framewarp::set_mode(bogdy_gpu::framewarp::Mode::from_u8(
            value.unwrap_or(0.0) as u8,
        )),
        Target::FrameWarpReach => bogdy_gpu::framewarp::set_reach(value.map(|v| v as f32)),
        Target::FrameGeneration => {
            bogdy_gpu::dlssfg::ask(value.unwrap_or(0.0) as u32);
        }
        Target::Upscaler => bogdy_gpu::dlss::ask_upscaler(value.map(|v| v as u32)),
        Target::UpscalerScale => bogdy_gpu::dlss::ask_scale(value),
        Target::Sharpening => bogdy_gpu::sharpen::ask(value.unwrap_or(0.2)),
        Target::Sharpener => bogdy_gpu::sharpen::ask_mode(value.unwrap_or(0.0) as u32),
        Target::RayReconstruction => bogdy_gpu::rr::ask(value.map(|v| v != 0.0)),
        Target::NeuralRendering => bogdy_gpu::dlss::nr::ask(value.map(|v| v != 0.0)),
        Target::NeuralRenderingScale => bogdy_gpu::dlss::nr::ask_scale(value),
        Target::FrameGenerator => bogdy_gpu::dlssfg::ask_generator(value.map(|v| v as u32)),
        Target::TextureDetail => bogdy_gpu::cardmem::ask_texture_drop(value.unwrap_or(0.0) as u32),
        Target::FirstPerson => crate::firstperson::set(value == Some(1.0)),
        Target::FirstPersonFov => FIRST_PERSON_FOV.store(value.unwrap_or(0.0) as u8, Ordering::Relaxed),
        // Read once, at the first translation; the aim vignette by `apps/bogdy` through
        // [`screen_effect_kept`].
        Target::ScreenEffect(effect) => {
            let kept = value.is_none_or(|v| v >= 0.5);
            match effect {
                ScreenEffect::DepthOfField => bogdy_gpu::shader_cache::ask_depth_of_field(kept),
                ScreenEffect::Vignette => bogdy_gpu::shader_cache::ask_vignette(kept),
                ScreenEffect::DarkEdges => bogdy_gpu::shader_cache::ask_dark_edges(kept),
                ScreenEffect::HeatHaze => bogdy_gpu::shader_cache::ask_heat_haze(kept),
                ScreenEffect::AimVignette => {}
            }
        }
        // Borderless fullscreen by default unless windowed is chosen.
        Target::DisplayMode => bogdy_gpu::ask_display_mode(value.is_none_or(|v| v >= 0.5)),
        Target::Hdr => bogdy_gpu::hdr::ask_hdr(match value {
            Some(v) if v < 0.5 => Some(false),
            Some(v) if v < 1.5 => Some(true),
            _ => None,
        }),
        Target::HdrPaperWhite => bogdy_gpu::hdr::ask_paper_white(value.map(|v| v as f32)),
        Target::CrowdDensity => crate::population::set_crowd(value.map(|v| v as f32)),
        Target::TrafficDensity => crate::population::set_traffic(value.map(|v| v as f32)),
        Target::RainFix => RAIN_FIX.store(value.map_or(0, |v| if v == 0.0 { 1 } else { 2 }), Ordering::Relaxed),
        Target::PanelScale => bogdy_gpu::overlay::ask_panel_scale((value.unwrap_or(1.0) * 100.0).round() as u32),
        Target::StickSensitivity(stick) => sticks::set_sensitivity(stick, value.unwrap_or(1.0)),
        Target::StickCurve(stick) => sticks::set_quadratic(stick, value == Some(1.0)),
        // The switch's value for its reader (an environment variable still
        // wins there, `bogdy_core::switches::var`).
        Target::Switch(switch) => {
            let text = value.and_then(|v| choice_text(def.target, v)).or(switch.default_value());
            bogdy_core::switches::set(switch.var(), text);
            match switch {
                // (Tests keep the English texts they compare with.)
                Switch::Language if !cfg!(test) => {
                    let env = std::env::var(switch.var()).ok();
                    bogdy_core::i18n::set_language(env.as_deref().or(text));
                }
                Switch::PadButton(_) => crate::modules::gameinput::padmap::reload(),
                // On unless turned off (the environment's value wins).
                Switch::DiscordPresence => {
                    crate::discord::set(crate::discord::enabled(bogdy_core::switches::var(switch.var()).as_deref()));
                }
                Switch::FpsMode => {
                    let mode = bogdy_core::switches::var(switch.var());
                    let preset = bogdy_game::settings::fps_preset(mode.as_deref());
                    crate::population::set_fps_mode(preset.map(|p| (p.people, p.cars)));
                }
                Switch::MenuKey | Switch::MonitorKey => set_keys(),
                Switch::Monitor
                | Switch::MonitorCorner
                | Switch::MonitorOpacity
                | Switch::MonitorShow(_)
                | Switch::VramZones
                | Switch::TextureThinning => monitor_switch(switch, &bogdy_core::switches::var(switch.var()).unwrap_or_default()),
                _ => {}
            }
        }
        // The title's fields go into the block at each apply ([`applying`]).
        // The host only notes off and lite: V2.1 also refitted moving bottom
        // levels every other frame for them, which made characters flicker.
        Target::RtPreset => bogdy_gpu::rt_set_lite(value.is_some_and(|v| v < 1.5)),
        Target::Readout => {}
        // What the launch script starts the next run as, and what the status says.
        Target::PictureMode => bogdy_core::switches::set(
            "VICTORY_PICTURE_MODE",
            value.and_then(|v| bogdy_game::settings::PICTURE_MODES.get(v as usize)).map(|m| m.key),
        ),
        Target::Field { .. } | Target::OutputSize { .. } | Target::DrawScale => {}
    }
}

/// Gives the monitor and the memory manager one of their rows' `text` (the environment's, the
/// file's or the default).
fn monitor_switch(switch: Switch, text: &str) {
    use bogdy_gpu::overlay::perf;
    let text = text.trim().to_ascii_lowercase();
    let on = !matches!(text.as_str(), "0" | "off" | "false" | "no");
    match switch {
        Switch::Monitor => {
            let mode = perf::Mode::parse(&text);
            if perf::mode() != mode || mode != perf::Mode::Hidden {
                perf::ask(mode);
            }
        }
        Switch::MonitorCorner => perf::ask_corner(monitor_place(&text)),
        Switch::MonitorOpacity => {
            perf::ask_opacity(text.trim_end_matches('%').trim().parse().unwrap_or(perf::DEFAULT_OPACITY));
        }
        Switch::MonitorShow(group) => perf::ask_show(1 << group, on),
        Switch::VramZones => bogdy_gpu::vramzones::ask(&text),
        Switch::TextureThinning => bogdy_gpu::cardmem::ask_thinning(on),
        _ => {}
    }
}

/// The monitor's place (`perf::ask_corner`'s number) by its row's text, which an environment
/// variable may give as well: the corners 0 to 3, the top centre 4 (also "top center"); anything
/// else is the top left.
fn monitor_place(text: &str) -> u32 {
    match text.trim().to_ascii_lowercase().as_str() {
        "top right" => 1,
        "bottom left" => 2,
        "bottom right" => 3,
        "top centre" | "top center" => 4,
        _ => 0,
    }
}

/// The text of the choice of `target`'s option whose number is `v`.
fn choice_text(target: Target, v: f64) -> Option<&'static str> {
    SETTINGS
        .iter()
        .find(|s| s.target == target)?
        .choices
        .iter()
        .find(|c| (c.value - v).abs() < 1e-4)
        .map(|c| c.text)
}

/// The options picture mode `mode` (an index of
/// [`bogdy_game::settings::PICTURE_MODES`]) sets, as (index into `opts`,
/// pick); those a variable fixes are left out (the variable wins).
fn picture_mode_picks(opts: &[Opt], mode: usize) -> Vec<(usize, Pick)> {
    let Some(m) = bogdy_game::settings::PICTURE_MODES.get(mode) else {
        return Vec::new();
    };
    m.sets
        .iter()
        .filter_map(|(key, value)| {
            let o = opts.iter().position(|o| o.def.key == *key)?;
            if opts[o].env.is_some() {
                return None;
            }
            Some((o, parse(opts[o].def, value)?))
        })
        .collect()
}

/// Set by the start scripts when `SUSPECT_RESOLUTION` is their own choice (`picked`: the
/// player's in the menu; `default`: the template's or the picture mode's size).
const RESOLUTION_SOURCE: &str = "VICTORY_RESOLUTION_SOURCE";

/// The output size's variable as this run's start value rather than a fixed one: where the
/// start script chose it (`scripted`), or where it only hands the file's own back.
fn unfix_start_size(o: &mut Opt, scripted: bool) {
    let Some((_, given)) = o.env else { return };
    if scripted {
        o.wanted = o.def.choices.iter().position(|c| (c.value - given).abs() < 0.5).or(o.wanted);
    }
    if o.wanted.is_some_and(|i| (o.def.choices[i].value - given).abs() < 0.5) {
        o.env = None;
    }
}

/// The launcher's "game menu options": `key=value;...` of the settings file's own keys and
/// values, taken for this run's start over the file's (and the picture mode's).
const START_CHOICES: &str = "VICTORY_F10_START";

/// Takes [`START_CHOICES`]: each pair is this run's start value of its row. The row stays the
/// player's to change in the menu and the file is left as it is. Left out: a key or value the
/// table does not have, one a variable fixes, and a row the menu does not offer. A key written `!key` (the launcher's safe start after a crash) is taken over a
/// fixing variable too; the variable itself stays, so what was prepared with it still counts.
fn apply_start_choices(opts: &mut [Opt], text: &str) {
    let mut taken = Vec::new();
    for pair in text.split(';').filter(|p| !p.trim().is_empty()) {
        let force = pair.trim_start().starts_with('!');
        let found = pair.trim_start().trim_start_matches('!').split_once('=').and_then(|(key, value)| {
            let o = opts.iter().position(|o| o.def.key == key.trim())?;
            let pick = parse(opts[o].def, value.trim())??;
            Some((o, pick))
        });
        let Some((o, pick)) = found else {
            tracing::warn!("settings: {START_CHOICES}: `{pair}` is not an option and value of this engine, ignored");
            continue;
        };
        let def = opts[o].def;
        if (opts[o].env.is_some() && !force) || def.read_only() || !def.in_menu() {
            tracing::info!(key = def.key, "settings: {START_CHOICES}: not for this run (a variable fixes it, or the menu does not offer it)");
            continue;
        }
        opts[o].wanted = Some(pick);
        opts[o].env = None;
        opts[o].suggested = None;
        taken.push(format!("{}={}", def.key, def.choices[pick].text));
    }
    if !taken.is_empty() {
        println!("settings       the launcher's options for this start ({START_CHOICES}): {}", taken.join(", "));
    }
}

/// The launcher's choices for a start: the rows of [`START_CHOICES`] (not a `!key`, which is for
/// one start alone) and the output size, when the player picked it there.
fn launcher_asks(start: Option<&str>, size: Option<&str>) -> Vec<(String, String)> {
    let rows = start.unwrap_or_default().split(';').filter(|p| !p.trim_start().starts_with('!'));
    let pairs = rows.filter_map(|p| p.split_once('='));
    pairs.chain(size.map(|s| ("resolution", s))).map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned())).collect()
}

fn launcher_asked() -> Vec<(String, String)> {
    let var = |name: &str| std::env::var(name).ok();
    let size = var("SUSPECT_RESOLUTION").filter(|_| var(RESOLUTION_SOURCE).is_some_and(|v| v == "picked"));
    launcher_asks(var(START_CHOICES).as_deref(), size.as_deref())
}

/// The pairs of the file's [`LAUNCHER_PASSED_KEY`](bogdy_game::settings::LAUNCHER_PASSED_KEY).
fn passed(file: &file::File) -> Vec<(String, String)> {
    let note = file.entries().filter(|e| e.key == bogdy_game::settings::LAUNCHER_PASSED_KEY).last();
    note.into_iter()
        .flat_map(|e| e.value.split(','))
        .filter_map(|p| p.split_once('='))
        .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
        .collect()
}

/// The note after the menu writes `lines`, when it changes: a row the launcher asked for and the
/// player changed goes in with the launcher's value; one back at that value goes out.
fn passed_note(file: &file::File, asked: &[(String, String)], lines: &[(&str, &str, bogdy_game::settings::Page)]) -> Option<String> {
    let before = passed(file);
    let mut now = before.clone();
    for &(key, value, _) in lines {
        let Some((_, theirs)) = asked.iter().rfind(|a| a.0 == key) else { continue };
        now.retain(|p| p.0 != key);
        if !theirs.eq_ignore_ascii_case(value) {
            now.push((key.to_owned(), theirs.clone()));
        }
    }
    if now == before {
        return None;
    }
    let pairs: Vec<String> = now.iter().map(|(k, v)| format!("{k}={v}")).collect();
    Some(if pairs.is_empty() { "none".to_owned() } else { pairs.join(", ") })
}

/// `start` without the rows the player changed in the menu after the launcher's same choice.
fn without_passed(start: &str, file: &file::File) -> String {
    let passed = passed(file);
    let later = |p: &str| {
        p.split_once('=').is_some_and(|(k, v)| passed.iter().any(|(key, value)| key == k.trim() && value.eq_ignore_ascii_case(v.trim())))
    };
    let (gone, kept): (Vec<&str>, Vec<&str>) = start.split(';').partition(|p| later(p));
    if !gone.is_empty() {
        println!("settings       the menu's later choice stays over the launcher's: {}", gone.join(", "));
    }
    kept.join(";")
}

/// The launcher's picture mode (`VICTORY_PICTURE_MODE`, `env`) when the file has not seen it
/// yet: its options are then put over the file's once (and kept in the file, [`load`]). When the
/// file's own `picture_mode` is already this mode, the options in the file are the player's (a
/// menu change of one of them, or the mode's own at its first start) and stay in force.
fn launcher_mode_to_apply(env: Option<&str>, file: Option<&str>) -> Option<usize> {
    let def = SETTINGS.iter().find(|s| s.target == Target::PictureMode)?;
    let mode = parse(def, env?.trim()).flatten()?;
    let seen = file.and_then(|f| parse(def, f.trim())).flatten() == Some(mode);
    (!seen).then_some(mode)
}

/// The picture mode the launcher gives that the file has not seen yet, for this file.
fn fresh_launcher_mode(file: &file::File) -> Option<usize> {
    let env = std::env::var("VICTORY_PICTURE_MODE").ok();
    let saved = file.entries().filter(|e| e.key == "picture_mode").last().map(|e| e.value);
    launcher_mode_to_apply(env.as_deref(), saved)
}

/// A picture mode the environment fixes (`VICTORY_PICTURE_MODE`, the
/// launcher's choice) sets its options over the file's, as a variable wins
/// over the file. One the file gives set them when it was picked in the menu,
/// which wrote them.
fn apply_env_picture_mode(opts: &mut [Opt]) {
    let Some((text, mode)) = opts.iter().find(|o| o.def.target == Target::PictureMode).and_then(|o| o.env.clone())
    else {
        return;
    };
    let picks = picture_mode_picks(opts, mode as usize);
    for &(o, pick) in &picks {
        opts[o].wanted = pick;
    }
    println!(
        "settings       picture mode {text} (VICTORY_PICTURE_MODE): {}",
        picks.iter().map(|&(o, pick)| format!("{}={}", opts[o].def.key, opts[o].text(pick))).collect::<Vec<_>>().join(", ")
    );
}

/// The console of this run, and the one the picture mode asks the launch
/// script for, when that is the other one.
fn picture_status() -> String {
    use bogdy_gpu::console::{Console, current};
    let now = current();
    let asked = bogdy_core::switches::var("VICTORY_PICTURE_MODE")
        .and_then(|k| bogdy_game::settings::picture_mode(&k))
        .map(|m| if m.console == "series-s" { Console::SeriesS } else { Console::SeriesX });
    match asked {
        Some(next) if next != now => bogdy_core::i18n::format("status.picture_mode_next", &[&now.name(), &next.name()]),
        _ => bogdy_core::i18n::format("status.picture_mode_running", &[&now.name()]),
    }
}

/// The title's ray-tracing fields a preset below full sets where they are
/// at default: the key, the value for off, the value for lite.
const RT_PRESET_FIELDS: [(&str, f64, f64); 5] = [
    ("rt_directional_shadows", 0.0, 1.0),
    ("rt_local_shadows", 0.0, 0.0),
    ("rt_lod_light_shadows", 0.0, 0.0),
    ("rt_dynamic_shadows", 0.0, 1.0),
    ("bvh_quality", 0.0, 1.0),
];

/// The ray-tracing preset's values into `block` (off or lite; nothing at full).
///
/// # Safety
/// `block` must be a writable settings block of [`BLOCK_SIZE`] bytes.
unsafe fn apply_rt_preset(block: *mut u8, opts: &[Opt]) -> Option<f64> {
    let preset = opts.iter().find(|o| o.def.target == Target::RtPreset).and_then(Opt::written)?;
    if preset >= 1.5 {
        return None;
    }
    for (key, off, lite) in RT_PRESET_FIELDS {
        if let Some(o) = opts.iter().find(|o| o.def.key == key && o.written().is_none()) {
            // SAFETY: a field of the table, within the caller's block.
            unsafe { put(block, o.def.target, if preset < 0.5 { off } else { lite }) };
        }
    }
    Some(preset)
}

/// FPS mode's options (`bogdy_game::settings::FPS_MODES`) into `block`,
/// each where the file leaves it at default; the strength, if one is on.
///
/// # Safety
/// `block` must be a writable settings block of [`BLOCK_SIZE`] bytes.
unsafe fn apply_fps_mode(block: *mut u8, opts: &[Opt]) -> Option<&'static bogdy_game::settings::FpsPreset> {
    let mode = bogdy_core::switches::var("SUSPECT_FPS_MODE");
    let preset = bogdy_game::settings::fps_preset(mode.as_deref())?;
    for &(key, value) in preset.sets {
        if let Some(o) = opts.iter().find(|o| o.def.key == key && o.written().is_none()) {
            // SAFETY: a field of the table, within the caller's block.
            unsafe { put(block, o.def.target, value) };
        }
    }
    Some(preset)
}

/// How one of the layer's own options stands, where it can say: a line
/// for the menu, empty with nothing to say.
fn ours_status(def: &Setting) -> String {
    if matches!(def.key, "hdr_peak_brightness" | "hdr_black_level" | "hdr_brightness" | "hdr_paper_white") {
        if !bogdy_gpu::hdr::hdr_active() {
            return bogdy_core::i18n::text("status.hdr_inactive").to_owned();
        }
        if def.key == "hdr_peak_brightness"
            && let Some([_, peak, _]) = bogdy_gpu::hdr::display_info()
        {
            return bogdy_core::i18n::format("status.hdr_peak", &[&format_args!("{peak:.0}")]);
        }
    }
    match def.target {
        Target::RainFix if !RAIN_HOOK.load(Ordering::Relaxed) => {
            "Rain Fix unavailable. Requires the weather hook for build 1.0.2.1.".into()
        }
        Target::RainFix => String::new(),
        Target::Reflex => bogdy_gpu::reflex::status(),
        Target::FrameWarp | Target::FrameWarpReach => bogdy_gpu::framewarp::status(),
        Target::FrameGeneration => bogdy_gpu::dlssfg::status(),
        Target::Upscaler | Target::UpscalerScale => bogdy_gpu::dlss::status(),
        Target::Sharpening | Target::Sharpener => bogdy_gpu::sharpen::status(),
        Target::RayReconstruction => bogdy_gpu::rr::status(),
        Target::NeuralRendering | Target::NeuralRenderingScale => bogdy_gpu::dlss::nr::status(),
        Target::FrameGenerator => bogdy_gpu::dlssfg::status(),
        Target::TextureDetail => bogdy_gpu::cardmem::texture_drop_status(),
        Target::DisplayMode => bogdy_gpu::display_mode_status(),
        Target::Hdr | Target::HdrPaperWhite => bogdy_gpu::hdr::status(),
        Target::CrowdDensity => crate::population::crowd_status(),
        Target::TrafficDensity => crate::population::traffic_status(),
        Target::Switch(Switch::Exposure) => bogdy_gpu::exposure_status(),
        Target::Switch(Switch::NvapiCvv) => bogdy_gpu::nvapi::status(),
        Target::Switch(Switch::DiscordPresence) => crate::discord::status(),
        Target::Switch(Switch::PadButton(n)) => {
            use crate::modules::gameinput::padmap::{self, Origin};
            let (to, origin) = padmap::now(usize::from(n));
            let button = |i: usize| bogdy_core::i18n::known("menu.choice", bogdy_game::settings::PAD_BUTTON_NAMES[i]);
            match origin {
                Origin::Off => bogdy_core::i18n::text("status.pad_off").to_owned(),
                Origin::Environment => bogdy_core::i18n::format("status.pad_env", &[&button(to)]),
                _ if to != usize::from(n) => bogdy_core::i18n::format("status.pad_gives", &[&button(to)]),
                _ => String::new(),
            }
        }
        Target::RtPreset => match bogdy_gpu::rt_refit_every() {
            0 | 1 => bogdy_core::i18n::text("status.rt_refit").to_owned(),
            n => bogdy_core::i18n::format("status.rt_refit_every", &[&n]),
        },
        Target::Switch(_) | Target::Readout => String::new(),
        Target::PictureMode => picture_status(),
        Target::StickSensitivity(_) | Target::StickCurve(_) => {
            if crate::mouselook::pad_screens_supported() {
                String::new()
            } else {
                bogdy_core::i18n::text("status.stick_inactive").to_owned()
            }
        }
        Target::FirstPerson
        | Target::FirstPersonFov
        | Target::ScreenEffect(_)
        | Target::DrawScale
        | Target::PanelScale
        | Target::Field { .. }
        | Target::OutputSize { .. } => String::new(),
    }
}

fn read_settings(path: &Path) -> std::io::Result<Option<String>> {
    match std::fs::read_to_string(path) {
        Ok(text) if text.contains('\0') => Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "settings.ini contains NUL bytes (expected UTF-8)",
        )),
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Flush a private sibling file, then check that the source has not changed
/// while writing. Never truncate a different writer's pending .ini.new file.
fn save(path: &Path, previous: Option<&str>, text: &str) -> std::io::Result<()> {
    use std::io::Write as _;
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let new = path.with_extension(format!("ini.{}.{id}.new", std::process::id()));
    let mut file = std::fs::File::create_new(&new)?;
    let result = (|| {
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        if read_settings(path)?.as_deref() != previous {
            return Err(std::io::Error::other("settings.ini changed while saving"));
        }
        std::fs::rename(&new, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(new);
    }
    result
}

/// A launcher edit or a temporary sharing violation at startup can make the
/// in-memory file stale. Apply only the F10 choice to the latest readable text.
fn save_choice(
    path: &Path,
    file: &mut file::File,
    def: &Setting,
    value: &str,
) -> std::io::Result<()> {
    save_line(path, file, def.key, value, def.page)
}

/// `key = value` saved over the file as it is on disk now.
fn save_line(
    path: &Path,
    file: &mut file::File,
    key: &str,
    value: &str,
    page: bogdy_game::settings::Page,
) -> std::io::Result<()> {
    save_lines(path, file, &[(key, value, page)])
}

/// Several lines at once: all of them are in the file after it, or none.
fn save_lines(
    path: &Path,
    file: &mut file::File,
    lines: &[(&str, &str, bogdy_game::settings::Page)],
) -> std::io::Result<()> {
    let previous = read_settings(path)?;
    let mut pending = match &previous {
        Some(text) => file::File::parse(text),
        None => file::File::parse(&file.text()),
    };
    for &(key, value, page) in lines {
        pending.set(key, value, page);
    }
    save(path, previous.as_deref(), &pending.text())?;
    *file = pending;
    Ok(())
}

/// Offline translation needs the same screen effects as gameplay before
/// the first cache lookup. Do not create settings, initialize the F10 menu,
/// or apply unrelated options when preparing shaders.
pub fn prepare_screen_effects(path: &Path) {
    let text = read_settings(path).unwrap_or_else(|e| {
        tracing::warn!(error = ?e.kind(), "settings: could not read the screen effects for shader preparation, using defaults");
        None
    });
    let file = file::File::parse(text.as_deref().unwrap_or_default());
    for o in options(path, &file) {
        if matches!(o.def.target, Target::ScreenEffect(_)) {
            ours(o.def, o.written());
        }
    }
}

/// Reads the settings file at `path`, writing it with its defaults first
/// if there is none, and says in the log what it changes. Call before the
/// title runs.
pub fn load(path: PathBuf) {
    profiles::start_from(&path);
    let text = match read_settings(&path) {
        Ok(Some(text)) => text,
        Ok(None) => {
            let text = file::default_text();
            match save(&path, None, &text) {
                Ok(()) => println!(
                    "settings       {} written with its defaults",
                    path.display()
                ),
                Err(e) => tracing::warn!(
                    "settings: {} not written ({e}), the defaults are used",
                    path.display()
                ),
            }
            text
        }
        Err(e) => {
            tracing::warn!(
                "settings: {} not read ({e}), the defaults are used",
                path.display()
            );
            String::new()
        }
    };
    let mut file = file::File::parse(&text);
    for (key, value) in old_mouse_choices(&file) {
        if carry_mouse(key, &value) {
            let before = file.text();
            file.set(key, "default", bogdy_game::settings::Page::Picture);
            if let Err(e) = save(&path, Some(&before), &file.text()) {
                tracing::warn!("settings: {} not written ({e})", path.display());
            }
        }
    }
    let fresh_mode = fresh_launcher_mode(&file);
    let opts = options(&path, &file);
    if let Some(mode) = fresh_mode {
        keep_launcher_mode(&path, &mut file, &opts, mode);
    }
    for o in &opts {
        ours(o.def, o.written());
        if o.def.key == "frame_rate" {
            bogdy_gpu::frame::configure_fps(o.written().map(|v| v.round() as u32));
        }
    }
    bogdy_gpu::cardmem::observe_settings(&path, vram_choices);
    install(path, file, opts);
}

/// The launcher's picture mode `mode`, new to the file, goes into the file with the options it
/// set (as the menu writes a pick of a mode), so a later start finds the player's own values
/// there and a change made in the menu stays in force after a restart.
fn keep_launcher_mode(path: &Path, file: &mut file::File, opts: &[Opt], mode: usize) {
    let Some(m) = bogdy_game::settings::PICTURE_MODES.get(mode) else { return };
    let page = bogdy_game::settings::Page::Picture;
    // The mode's own values, not this run's start values: a `!key=value` of the launcher's safe start
    // (or any VICTORY_F10_START) that touched a row the mode sets is for this start only.
    let mut lines: Vec<(&str, &str)> = Vec::new();
    for (o, pick) in picture_mode_picks(opts, mode) {
        lines.push((opts[o].def.key, pick.map_or("default", |i| opts[o].def.choices[i].text)));
    }
    lines.push((bogdy_game::settings::RESOLUTION_PICKED_KEY, "none"));
    lines.push(("picture_mode", m.key));
    for (key, value) in lines {
        if let Err(e) = save_line(path, file, key, value, page) {
            tracing::warn!("settings: picture mode {} not kept in {} ({e})", m.key, path.display());
            return;
        }
    }
    println!("settings       picture mode {} (launcher) kept in the file: the menu's changes stay after a restart", m.key);
}

// Read the running choices, including environment pins and live F10 changes.
// A saved restart-only choice must not relabel an earlier observation.
fn vram_choices() -> Option<std::collections::BTreeMap<&'static str, String>> {
    let lock = STATE.try_lock().ok()?;
    let state = lock.as_ref()?;
    Some(state.opts.iter().filter_map(|o| {
        let value = o.written()?;
        Some((o.def.key, o.number(value)))
    }).collect())
}

/// The last valid file choice wins, with environment overrides taking
/// precedence through `Opt::written` on both startup paths.
fn options(path: &Path, file: &file::File) -> Vec<Opt> {
    let mut opts: Vec<Opt> = definitions()
        .map(|def| Opt {
            def,
            wanted: None,
            running: None,
            queued: None,
            title: None,
            env: env(def),
            suggested: suggested(def),
        })
        .collect();
    for line in file.strays() {
        tracing::warn!(
            "settings: {} line {line}: not a `key = value` line, ignored",
            path.display()
        );
    }
    for e in file.entries() {
        let Some(o) = opts.iter_mut().find(|o| o.def.key == e.key) else {
            if RETIRED.contains(&e.key)
                || e.key.starts_with("mouse_")
                || matches!(e.key, bogdy_game::settings::RESOLUTION_PICKED_KEY | bogdy_game::settings::LAUNCHER_PASSED_KEY)
            {
                continue;
            }
            tracing::warn!(
                "settings: {} line {}: unknown key `{}`, ignored",
                path.display(),
                e.line,
                e.key
            );
            continue;
        };
        if o.def.read_only() {
            continue;
        }
        match parse(o.def, e.value) {
            Some(pick) => o.wanted = pick,
            None => tracing::warn!(
                "settings: {} line {}: `{}` is not a value of {} ({}), ignored",
                path.display(),
                e.line,
                e.value,
                e.key,
                file::values(o.def)
            ),
        }
    }
    if fresh_launcher_mode(file).is_some() {
        apply_env_picture_mode(&mut opts);
    }
    // (Tests give their own text to `apply_start_choices`.)
    if let Some(text) = std::env::var(START_CHOICES).ok().filter(|t| !t.trim().is_empty()) {
        apply_start_choices(&mut opts, &without_passed(&text, file));
    }
    for o in &mut opts {
        // A size the start script chose (the file's, or the picture mode's) is this run's start
        // value, not a fixed one: the row shows it and stays the player's to change.
        if matches!(o.def.target, Target::OutputSize { .. }) {
            unfix_start_size(o, std::env::var_os(RESOLUTION_SOURCE).is_some());
        }
        o.running = o.wanted;
    }
    opts
}

fn install(path: PathBuf, file: file::File, opts: Vec<Opt>) {
    let set: Vec<String> = opts
        .iter()
        .filter(|o| o.wanted.is_some())
        .map(|o| format!("{}={}", o.def.key, o.text(o.wanted)))
        .collect();
    let fixed: Vec<String> = opts
        .iter()
        .filter_map(|o| {
            o.env
                .as_ref()
                .map(|(t, _)| format!("{}={t} ({})", o.def.key, o.def.env.unwrap_or_default()))
        })
        .collect();
    println!(
        "settings       {}: {}{}",
        path.display(),
        if set.is_empty() {
            "every option at default (the title's own values)".to_owned()
        } else {
            format!(
                "{} of {} options set: {}",
                set.len(),
                opts.len(),
                set.join(", ")
            )
        },
        if fixed.is_empty() {
            String::new()
        } else {
            format!("; fixed by the environment: {}", fixed.join(", "))
        }
    );
    for o in opts.iter().filter(|o| matches!(o.def.target, Target::OutputSize { .. })) {
        let given = match (&o.env, o.wanted) {
            (Some((_, v)), _) => format!("{} from {}", o.number(*v), o.def.env.unwrap_or_default()),
            (None, Some(i)) => format!("{} from this file", o.def.choices[i].text),
            (None, None) => "the title's own, its saved setting".to_owned(),
        };
        println!("resolution     the title's output size this run: {given}");
    }
    bogdy_gpu::overlay::perf::on_modes(modes_in_words);
    *state() = Some(State {
        path,
        file,
        opts,
        menu: menu::Menu::of_start(launcher_asked()),
        manager: None,
        live: false,
        applied: false,
    });
}

/// The output size this run asks for (the environment's, else the file's at
/// the start); `None` where the title keeps its own saved one.
pub fn output_size() -> Option<(u32, u32)> {
    let guard = state();
    let s = guard.as_ref()?;
    let o = s.opts.iter().find(|o| matches!(o.def.target, Target::OutputSize { .. }))?;
    let running = o.env.as_ref().map(|(_, v)| *v).or_else(|| o.running.map(|i| o.def.choices[i].value));
    running.map(size_of)
}

/// Whether this run keeps one of the title's screen effects (the variable's value, else the
/// file's at the start; kept at default and before the settings are loaded): for
/// `apps/bogdy`'s patch before the title runs.
pub fn screen_effect_kept(effect: ScreenEffect) -> bool {
    let guard = state();
    let Some(s) = guard.as_ref() else { return true };
    s.opts
        .iter()
        .find(|o| o.def.target == Target::ScreenEffect(effect))
        .and_then(Opt::written)
        .is_none_or(|v| v >= 0.5)
}

/// The title's settings manager is hooked: its apply always, its update's
/// condition if `live` (else every change waits for the next start).
pub fn hooked(manager: &'static SettingsManager, live: bool) {
    if let Some(s) = state().as_mut() {
        s.manager = Some(manager);
        s.live = live;
    }
    #[cfg(feature = "diagnostics")]
    if live {
        let _ = count::TABLE.set(manager);
        bogdy_gpu::on_report(count::report);
    }
}

/// Diagnostics: what the hooks of the manager's update and of its condition
/// saw since the last report, so a run's log says whether a change made in
/// the menu was given, held by a flag of the manager ([`asking`] gives
/// nothing while either is set), and committed by an update.
#[cfg(feature = "diagnostics")]
mod count {
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

    use bogdy_game::hooks::SettingsManager;

    /// The manager's offsets, read at every entry without the state's lock.
    pub(super) static TABLE: OnceLock<&'static SettingsManager> = OnceLock::new();
    /// Updates entered, and times the update's condition was asked.
    static CALLS: AtomicU64 = AtomicU64::new(0);
    static ASKED: AtomicU64 = AtomicU64::new(0);
    /// Of them, with the pending flag set and with the restart flag set at
    /// entry, whether or not a change of ours waited.
    static PENDING: AtomicU64 = AtomicU64::new(0);
    static RESTART: AtomicU64 = AtomicU64::new(0);
    /// Of them, with a change of ours waiting, and of those held by a flag.
    static WAITING: AtomicU64 = AtomicU64::new(0);
    static HELD: AtomicU64 = AtomicU64::new(0);
    /// Sets of ours given, and of those the title took as no change.
    static GIVEN: AtomicU64 = AtomicU64::new(0);
    static UNCHANGED: AtomicU64 = AtomicU64::new(0);

    /// At the update's entry.
    ///
    /// # Safety
    /// As [`super::updating`].
    pub(super) unsafe fn entered(manager: usize) {
        CALLS.fetch_add(1, Relaxed);
        let Some(m) = TABLE.get() else { return };
        // SAFETY: the manager's flag bytes (the caller; offsets of the table).
        let (pending, restart) = unsafe {
            (
                ((manager + m.pending_flag_at) as *const u8).read() != 0,
                ((manager + m.restart_flag_at) as *const u8).read() != 0,
            )
        };
        PENDING.fetch_add(u64::from(pending), Relaxed);
        RESTART.fetch_add(u64::from(restart), Relaxed);
    }

    pub(super) fn asked() {
        ASKED.fetch_add(1, Relaxed);
    }

    pub(super) fn waiting() {
        WAITING.fetch_add(1, Relaxed);
    }

    pub(super) fn held() {
        HELD.fetch_add(1, Relaxed);
    }

    pub(super) fn given(changed: bool) {
        GIVEN.fetch_add(1, Relaxed);
        UNCHANGED.fetch_add(u64::from(!changed), Relaxed);
    }

    /// The report's line: when the update ran or a change of ours waits.
    pub(super) fn report() {
        let take = |c: &AtomicU64| c.swap(0, Relaxed);
        let (calls, asked) = (take(&CALLS), take(&ASKED));
        let (pending, restart) = (take(&PENDING), take(&RESTART));
        let (waiting, held) = (take(&WAITING), take(&HELD));
        let (given, unchanged) = (take(&GIVEN), take(&UNCHANGED));
        let queued = super::QUEUED.load(Relaxed);
        if calls == 0 && given == 0 && !queued {
            return;
        }
        tracing::debug!(
            "settings manager's update since the last report: {calls} calls, at entry the pending flag set in \
             {pending} and the restart flag in {restart}; its condition asked {asked} times, {waiting} with a \
             change of ours waiting, {held} of them held by a flag; {given} sets given ({unchanged} taken as no \
             change); a change of ours waiting now: {}",
            if queued { "yes" } else { "no" }
        );
    }
}

/// Reads a field of a settings block.
///
/// # Safety
/// `block` must be a settings block of [`BLOCK_SIZE`] bytes.
unsafe fn read(block: *const u8, at: usize, kind: Kind) -> f64 {
    // SAFETY: inside the block, by the caller and the table.
    unsafe {
        let p = block.add(at);
        match kind {
            Kind::Bool => f64::from(p.read()),
            Kind::U32 => f64::from(p.cast::<u32>().read_unaligned()),
            Kind::I32 => f64::from(p.cast::<i32>().read_unaligned()),
            Kind::F32 => f64::from(p.cast::<f32>().read_unaligned()),
        }
    }
}

/// Writes a field of a settings block.
///
/// # Safety
/// As [`read`], and the block writable.
unsafe fn write(block: *mut u8, at: usize, kind: Kind, v: f64) {
    // SAFETY: inside the block, by the caller and the table.
    unsafe {
        let p = block.add(at);
        match kind {
            Kind::Bool => p.write(u8::from(v != 0.0)),
            Kind::U32 => p.cast::<u32>().write_unaligned(v as u32),
            Kind::I32 => p.cast::<i32>().write_unaligned(v as i32),
            Kind::F32 => p.cast::<f32>().write_unaligned(v as f32),
        }
    }
}

/// The value an option has in a settings block; `None` for one of the
/// layer's own options.
///
/// # Safety
/// As [`read`].
unsafe fn get(block: *const u8, target: Target) -> Option<f64> {
    // SAFETY: the caller's block; the offsets lie inside it (the table).
    unsafe {
        match target {
            Target::Field { at, kind } => Some(read(block, at, kind)),
            Target::OutputSize { width_at, height_at } => Some(size(
                read(block, width_at, Kind::U32) as u32,
                read(block, height_at, Kind::U32) as u32,
            )),
            Target::UpscalerScale
            | Target::Reflex
            | Target::FrameWarp
            | Target::FrameWarpReach
            | Target::Upscaler
            | Target::Sharpening
            | Target::Sharpener
            | Target::RayReconstruction
            | Target::NeuralRendering
            | Target::NeuralRenderingScale
            | Target::FrameGeneration
            | Target::FrameGenerator
            | Target::TextureDetail
            | Target::FirstPerson
            | Target::FirstPersonFov
            | Target::ScreenEffect(_)
            | Target::DisplayMode
            | Target::Hdr
            | Target::HdrPaperWhite
            | Target::DrawScale
            | Target::CrowdDensity
            | Target::TrafficDensity
            | Target::PanelScale
            | Target::Switch(_)
            | Target::RtPreset
            | Target::PictureMode
            | Target::Readout
            | Target::StickSensitivity(_)
            | Target::StickCurve(_)
            | Target::RainFix => None,
        }
    }
}

/// Puts an option's value into a settings block; nothing for one of the
/// layer's own options.
///
/// # Safety
/// As [`write`].
unsafe fn put(block: *mut u8, target: Target, v: f64) {
    // SAFETY: the caller's block; the offsets lie inside it (the table).
    unsafe {
        match target {
            Target::Field { at, kind } => write(block, at, kind, v),
            Target::OutputSize { width_at, height_at } => {
                let (w, h) = size_of(v);
                write(block, width_at, Kind::U32, f64::from(w));
                write(block, height_at, Kind::U32, f64::from(h));
            }
            Target::UpscalerScale
            | Target::Reflex
            | Target::FrameWarp
            | Target::FrameWarpReach
            | Target::Upscaler
            | Target::Sharpening
            | Target::Sharpener
            | Target::RayReconstruction
            | Target::NeuralRendering
            | Target::NeuralRenderingScale
            | Target::FrameGeneration
            | Target::FrameGenerator
            | Target::TextureDetail
            | Target::FirstPerson
            | Target::FirstPersonFov
            | Target::ScreenEffect(_)
            | Target::DisplayMode
            | Target::Hdr
            | Target::HdrPaperWhite
            | Target::DrawScale
            | Target::CrowdDensity
            | Target::TrafficDensity
            | Target::PanelScale
            | Target::Switch(_)
            | Target::RtPreset
            | Target::PictureMode
            | Target::Readout
            | Target::StickSensitivity(_)
            | Target::StickCurve(_)
            | Target::RainFix => {}
        }
    }
}

fn is_draw_scale_controlled(key: &str) -> bool {
    matches!(key, "lod_scale" | "grass_lod" | "small_cull_threshold")
}

fn draw_scale_value(opts: &[Opt]) -> Option<f64> {
    opts.iter()
        .find(|o| o.def.target == Target::DrawScale)
        .and_then(Opt::written)
}

/// The title's `base` for `key` with the draw distance `scale` in it:
/// `lod_scale`, `grass_lod` and, inversely and below 1.0, `small_cull_threshold`.
fn scaled_default(key: &str, base: f64, scale: Option<f64>) -> f64 {
    let Some(s) = scale else { return base };
    match key {
        "lod_scale" if base > 0.0 => (base * s).clamp(base.min(0.5), 4.0),
        "grass_lod" if base > 0.0 => (base * s).clamp(0.10, 4.0),
        "small_cull_threshold" if s < 1.0 && base > 0.0 => (base / s).min(4.0),
        "small_cull_threshold" if s < 1.0 => ((1.0 - s) * 2.5).clamp(0.0, 4.0),
        _ => base,
    }
}

/// Puts [`scaled_default`] into the draw-distance fields without a choice of
/// their own, or their captured base `o.title` when `scale` is `None`.
///
/// # Safety
/// `block` must be a writable settings block of [`BLOCK_SIZE`] bytes.
unsafe fn apply_draw_scale(block: *mut u8, opts: &[Opt], scale: Option<f64>) {
    for o in opts {
        if !is_draw_scale_controlled(o.def.key) || o.written().is_some() {
            continue;
        }
        let Some(base) = o.title else {
            continue;
        };
        let val = scaled_default(o.def.key, base, scale);
        // SAFETY: `o.def.target` is a valid `Target::Field` within `BLOCK_SIZE` bytes of `block`.
        unsafe { put(block, o.def.target, val) };
    }
}

/// At the entry of `frame_settings_mgr_apply(manager, block, flag)`: our
/// values into `block`, which the title is about to make current; the
/// title's own values read from it first where ours are not in it.
///
/// # Safety
/// `block` must be the title's settings block, [`BLOCK_SIZE`] bytes,
/// writable, and not read by another thread meanwhile.
pub unsafe fn applying(block: *mut u8) {
    // Vibration & Haptics Strength, confirmed at all 11 positions in
    // 1.0.2.1. The title copies this u32 at +0x1d708fe. Observe it even
    // when no launcher settings override is active.
    // SAFETY: block is BLOCK_SIZE bytes and contains this field at +0x230.
    let strength = unsafe { block.add(0x230).cast::<u32>().read_unaligned() };
    crate::modules::gameinput::set_feedback_strength(strength);
    let mut guard = state();
    let Some(s) = guard.as_mut() else { return };
    let first = !s.applied;
    s.applied = true;
    let draw_scale = draw_scale_value(&s.opts);
    let mut ours = Vec::new();
    for o in &mut s.opts {
        // SAFETY: the caller's block.
        let Some(was) = (unsafe { get(block, o.def.target) }) else {
            continue;
        };
        // Never remember the one-frame refresh as the title's default.
        // A genuine change by the title still wins, including during the step.
        let was = if o.def.key == "hdr_black_level" {
            let step = HDR_STEP.load(Ordering::Acquire);
            hdr_title_level(was, step, STEP_FROM.load(Ordering::Relaxed))
        } else {
            was
        };
        match o.written() {
            None => {
                if first
                    || o.title.is_none()
                    || !(draw_scale.is_some() && is_draw_scale_controlled(o.def.key))
                {
                    o.title = Some(was);
                }
            }
            Some(v) => {
                if first {
                    o.title = Some(was);
                }
                // SAFETY: as above, and writable (the caller).
                unsafe { put(block, o.def.target, v) };
                if first {
                    ours.push(format!(
                        "{} {} (the title's {})",
                        o.def.key,
                        o.number(v),
                        o.number(was)
                    ));
                }
                if o.def.env == Some("SUSPECT_FRAME_RATE") && o.env.is_some() && was != v {
                    println!(
                        "frame rate     the title's settings held a cap of {was} frames a second: made {v} (SUSPECT_FRAME_RATE)"
                    );
                }
            }
        }
    }
    if let Some(scale) = draw_scale {
        // SAFETY: `block` is writable (`BLOCK_SIZE` bytes) per caller contract.
        unsafe { apply_draw_scale(block, &s.opts, Some(scale)) };
        if first {
            ours.push(format!("draw_scale {}%", (scale * 100.0).round() as u32));
        }
    }
    // SAFETY: as above.
    if let Some(preset) = unsafe { apply_rt_preset(block, &s.opts) }
        && first
    {
        ours.push(format!("ray_tracing {}", if preset < 0.5 { "off" } else { "lite" }));
    }
    // SAFETY: as above.
    if let Some(p) = unsafe { apply_fps_mode(block, &s.opts) }
        && first
    {
        ours.push(format!("fps_mode people {}% cars {}%", (p.people * 100.0).round(), (p.cars * 100.0).round()));
    }
    // SAFETY: the caller's block, writable.
    unsafe { ui_layout(block, first) };
    if HDR_STEP.load(Ordering::Acquire) == STEP_GIVEN {
        if let Some(at) = black_level_at() {
            // SAFETY: the caller's block, writable; a field of the table.
            let level = unsafe { read(block, at, Kind::U32) as u32 };
            let from = STEP_FROM.load(Ordering::Relaxed);
            if let Some(to) = keep_hdr_step(level, from) {
                // The apply of our step: our own black level, if set, would undo it.
                // SAFETY: the caller's block, writable; a field of the table.
                unsafe { write(block, at, Kind::U32, f64::from(to)) };
                HDR_STEP.store(STEP_BACK, Ordering::Release);
            } else {
                HDR_STEP.store(STEP_DONE, Ordering::Release);
                println!(
                    "settings       HDR refresh left the title's changed black level ({level}) alone"
                );
            }
        } else {
            HDR_STEP.store(STEP_DONE, Ordering::Release);
        }
    }
    if first {
        println!(
            "settings       the title's first settings apply: {}",
            if ours.is_empty() {
                "nothing of ours in it".to_owned()
            } else {
                format!("ours put in: {}", ours.join(", "))
            }
        );
    }
}

/// The output this run's first settings apply made current.
struct RunOutput {
    /// The size the title makes its targets at, once (`(0, 0)` before it).
    size: (u32, u32),
    /// Whether that is the listed size put in place of one the title does
    /// not list ([`settle_output`]): kept so at every apply.
    fell_back: bool,
}

static RUN_OUTPUT: std::sync::Mutex<RunOutput> = std::sync::Mutex::new(RunOutput {
    size: (0, 0),
    fell_back: false,
});

/// The run's output size in `block` (its width and height at `at`): read at
/// the first apply into `run`. A size the title does not list (16:10: asked
/// for, or saved from a run that had `bogdy-ultrawide`'s any-resolution
/// patches) without such patches in (`patched`, asked then: none asked
/// for, or they declined) would leave the title on one of its own modes
/// while the budget was sized for this one, so the listed size inside it
/// takes its place; the budget follows (`ON_OUTPUT`). That stays so at every
/// later apply, which would otherwise put the environment's size back
/// (`applying`) for the next frame reset to build its targets at.
///
/// # Safety
/// `block` must be a writable settings block of [`BLOCK_SIZE`] bytes.
unsafe fn settle_output(
    block: *mut u8,
    (width_at, height_at): (usize, usize),
    first: bool,
    run: &mut RunOutput,
    patched: impl FnOnce() -> bool,
) {
    // SAFETY: inside the block (the table), by the caller.
    unsafe {
        if first {
            run.size = (
                read(block, width_at, Kind::U32) as u32,
                read(block, height_at, Kind::U32) as u32,
            );
            let (w, h) = run.size;
            if w != 0 && h != 0 && !bogdy_game::settings::title_lists(w, h) && !patched() {
                let (lw, lh) = listed_within(w, h);
                println!(
                    "ui layout      output {w}x{h} is not one of the title's sizes and no any-resolution patches are in (see the uw: lines): {lw}x{lh}"
                );
                run.size = (lw, lh);
                run.fell_back = true;
            }
        }
        if run.fell_back {
            write(block, width_at, Kind::U32, f64::from(run.size.0));
            write(block, height_at, Kind::U32, f64::from(run.size.1));
        }
    }
}

/// Called once with the run's output size at the first settings apply,
/// before the title makes its back buffers ([`on_output`]).
static ON_OUTPUT: std::sync::OnceLock<Box<dyn Fn(u32, u32) + Send + Sync>> = std::sync::OnceLock::new();

/// `f` is called once with the run's output size, at the title's first
/// settings apply: the size whichever way it was chosen (the environment,
/// or the title's own saved one), for what must be sized from it
/// before the title makes its back buffers (`apps/bogdy` hooks'
/// `backbuffer_budget`).
pub fn on_output(f: impl Fn(u32, u32) + Send + Sync + 'static) {
    let _ = ON_OUTPUT.set(Box::new(f));
}

/// Whether `bogdy-ultrawide`'s any-resolution patches are in the title this
/// run (`apps/bogdy` mods, before the title starts, give the question;
/// [`ui_layout`] asks it once, at the first settings apply): only then does
/// the title take an output size it does not list.
static ANY_SIZE: std::sync::OnceLock<Box<dyn Fn() -> bool + Send + Sync>> =
    std::sync::OnceLock::new();

/// The any-resolution patches ask for a picture that is not 16:9 ([`wide_output`]).
static WIDE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The patches [`any_size_patches`] asks about make a picture wider or taller than 16:9: with
/// them in, a run whose own size is 4K still needs the title's UI plane ([`ui_layout`]).
pub fn wide_output() {
    WIDE.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// Gives [`ANY_SIZE`]'s question: `patched` answers whether the
/// any-resolution patches are in, and from then on that they stay as they
/// are (`bogdy_ultrawide::settle`).
pub fn any_size_patches(patched: impl Fn() -> bool + Send + Sync + 'static) {
    let _ = ANY_SIZE.set(Box::new(patched));
}

fn any_size() -> bool {
    ANY_SIZE.get().is_some_and(|patched| patched())
}

/// The largest of the title's own sizes inside `w` x `h` (the smallest of
/// them when none fits).
fn listed_within(w: u32, h: u32) -> (u32, u32) {
    bogdy_game::settings::TITLE_SIZES
        .iter()
        .copied()
        .filter(|&(lw, lh)| lw <= w && lh <= h)
        .max_by_key(|&(lw, lh)| u64::from(lw) * u64::from(lh))
        .unwrap_or((1280, 720))
}

/// Retail b99f876b: the UI plane (the video settings' `uiOverlay` +0x638 and
/// `uiResolution` +0x63C, +0x640). With it on, the title makes a second set
/// of back buffers at that size, draws its interface into it and hands both
/// planes over (`bogdy_gpu` planes stretches each over the window). With an
/// output other than 4K it is on at 4K, as the back-buffer budget sized for
/// that output expects (`apps/bogdy` hooks' `backbuffer_budget`), also for a
/// size the title does not list (16:10): `bogdy-ultrawide` reads this layer's
/// detour of the settings apply as a fork that forces 3840x2160 here, and
/// maps its UI from that size; at 4K it is
/// off, as the stock budget expects (a flag the title saved from a run at
/// another size would otherwise stay on). The size is the run's, from its
/// first apply: the title makes its back buffers once.
///
/// # Safety
/// `block` must be the title's settings block, writable.
unsafe fn ui_layout(block: *mut u8, first: bool) {
    let Some((width_at, height_at)) = SETTINGS.iter().find_map(|d| match d.target {
        Target::OutputSize { width_at, height_at } => Some((width_at, height_at)),
        _ => None,
    }) else {
        return;
    };
    let mut guard = RUN_OUTPUT.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: inside the block (the table), by the caller.
    unsafe {
        settle_output(block, (width_at, height_at), first, &mut guard, any_size);
        let run = &guard.size;
        if first {
            println!(
                "ui layout      output {}x{}; the title's UI plane as it came: on {}, {}x{}",
                run.0,
                run.1,
                read(block, 0x638, Kind::Bool),
                read(block, 0x63C, Kind::U32),
                read(block, 0x640, Kind::U32)
            );
            if let Some(f) = ON_OUTPUT.get() {
                f(run.0, run.1);
            }
        }
        match *run {
            (0, _) | (_, 0) => {}
            (3840, 2160) if !(WIDE.load(std::sync::atomic::Ordering::Relaxed) && any_size()) => {
                write(block, 0x638, Kind::Bool, 0.0);
            }
            _ => {
                write(block, 0x638, Kind::Bool, 1.0);
                write(block, 0x63C, Kind::U32, 3840.0);
                write(block, 0x640, Kind::U32, 2160.0);
            }
        }
    }
}

/// At the entry of `frame_settings_mgr_update(manager)`, in a diagnostics
/// build: counted.
///
/// # Safety
/// `manager` must be the title's settings manager.
#[cfg(feature = "diagnostics")]
pub unsafe fn updating(manager: usize) {
    // SAFETY: the caller's.
    unsafe { count::entered(manager) };
}

/// At the entry of `frame_settings_mgr_needs_update(manager)`: a change
/// waiting to take effect in this run goes to the manager's set in a copy
/// of its current block, unless the manager holds a pending or a
/// restart-pending block of its own (then at a later frame).
///
/// The place is the title's: the manager's update is a node of a job
/// graph the title begins every frame, and this function is the node's
/// condition. With the settings file idle and nothing pending it answers
/// no and the update is not entered, which is every frame of the world;
/// the update itself is no place to hand a change over. The condition is
/// asked every frame, after the frame before's run of the graph was waited
/// for and before this one's update can be queued, so the set races with
/// no update, and its answer then has the pending flag the set raised:
/// the update commits the change in the same frame. A change of the
/// restart list needs no update (`bogdy_game::settings::When::Reset`).
///
/// # Safety
/// `manager` must be the title's settings manager, at the entry of its
/// update's condition.
pub unsafe fn asking(manager: usize) {
    #[cfg(feature = "diagnostics")]
    count::asked();
    if HDR_STEP.load(Ordering::Acquire) != STEP_DONE {
        // SAFETY: the caller's.
        unsafe { hdr_step(manager) };
    }
    if !QUEUED.load(Ordering::Acquire) {
        return;
    }
    #[cfg(feature = "diagnostics")]
    count::waiting();
    let mut guard = state();
    let Some(s) = guard.as_mut() else { return };
    let Some(m) = s.manager else { return };
    // SAFETY: the manager's flag bytes (the caller; offsets of the table).
    let busy = unsafe {
        ((manager + m.pending_flag_at) as *const u8).read() != 0
            || ((manager + m.restart_flag_at) as *const u8).read() != 0
    };
    if busy {
        #[cfg(feature = "diagnostics")]
        count::held();
        return;
    }
    // Aligned as the title's own blocks; a copy the title only reads.
    let mut copy = vec![0u128; BLOCK_SIZE.div_ceil(16)];
    let block = copy.as_mut_ptr().cast::<u8>();
    // SAFETY: the manager's current block, BLOCK_SIZE bytes; written only
    // on this thread (by the apply).
    unsafe {
        std::ptr::copy_nonoverlapping((manager + m.current_at) as *const u8, block, BLOCK_SIZE)
    };
    let mut given = Vec::new();
    let mut live_frame_rate = None;
    let mut recalc_draw_scale = false;
    for o in &mut s.opts {
        let Some(pick) = o.queued.take() else {
            continue;
        };
        o.running = pick;
        if o.def.key == "frame_rate" {
            live_frame_rate = Some((o.written(), o.title));
        }
        if o.def.target == Target::DrawScale {
            recalc_draw_scale = true;
            given.push(format!(
                "draw_scale={}",
                pick.map_or("default", |i| o.def.choices[i].text)
            ));
        } else if o.def.target.in_block()
            && let Some(v) = pick.map(|i| o.def.choices[i].value).or(o.title)
        {
            // SAFETY: our copy, BLOCK_SIZE bytes.
            unsafe { put(block, o.def.target, v) };
            given.push(format!("{}={}", o.def.key, o.number(v)));
            if is_draw_scale_controlled(o.def.key) && pick.is_none() {
                recalc_draw_scale = true;
            }
        }
    }
    if recalc_draw_scale {
        let scale = draw_scale_value(&s.opts);
        // SAFETY: our copy, BLOCK_SIZE bytes.
        unsafe { apply_draw_scale(block, &s.opts, scale) };
    }
    QUEUED.store(false, Ordering::Release);
    drop(guard);
    // Clearing the cap also clears the clock override when the title has
    // supplied no value to write back to its settings block.
    if let Some((configured, title)) = live_frame_rate {
        if let Some(fps) = configured {
            bogdy_gpu::frame::apply_live_fps(Some(fps.round() as u32));
        } else {
            bogdy_gpu::frame::restore_title_fps(title.map(|v| v.round() as u32));
        }
    }
    if given.is_empty() {
        return;
    }
    // SAFETY: the caller's manager and our aligned copy of its block.
    let changed = unsafe { give(manager, m, block) };
    #[cfg(feature = "diagnostics")]
    count::given(changed);
    println!(
        "settings       given at once to the title's settings manager ({}): {}{}",
        thread(),
        given.join(", "),
        if changed { "" } else { " (no change)" }
    );
    drop(copy);
}

/// Give the manager a settings block. Its set method copies the block
/// into pending storage and returns the change bit.
///
/// # Safety
/// As [`asking`]. `m` must describe this manager and `block` must point to
/// an aligned, readable copy of its current settings with our changes.
unsafe fn give(manager: usize, m: &SettingsManager, block: *const u8) -> bool {
    // SAFETY: the manager and vtable slot match the caller's build.
    unsafe {
        let vtable = *(manager as *const usize);
        let set: extern "system" fn(usize, usize) -> u8 =
            std::mem::transmute(*((vtable + m.set_slot) as *const usize));
        set(manager, block as usize) & 1 != 0
    }
}

/// Where the one-frame step of the title's HDR black level stands
/// ([`hdr_step`]).
static HDR_STEP: AtomicU8 = AtomicU8::new(STEP_WAITING);
/// For the world to draw.
const STEP_WAITING: u8 = 0;
/// Given with the level one step off; [`applying`] keeps the step.
const STEP_GIVEN: u8 = 1;
/// Applied; the level goes back at the next frame.
const STEP_BACK: u8 = 2;
const STEP_DONE: u8 = 3;
/// The black level the step went from.
static STEP_FROM: AtomicU32 = AtomicU32::new(0);

#[derive(Debug, PartialEq, Eq)]
enum PendingHdrStep {
    Applied,
    Restore(u32),
    Changed(u32),
    NotApplied(u32),
}

fn pending_hdr_step(step: u8, level: u32, from: u32) -> PendingHdrStep {
    let to = stepped(from);
    match (step, level) {
        (STEP_GIVEN, level) if level == to => PendingHdrStep::Applied,
        (STEP_GIVEN, level) if level == from => PendingHdrStep::NotApplied(level),
        (STEP_GIVEN, level) => PendingHdrStep::Changed(level),
        (STEP_BACK, level) if level == to => PendingHdrStep::Restore(from),
        (STEP_BACK, level) => PendingHdrStep::Changed(level),
        _ => PendingHdrStep::NotApplied(level),
    }
}

fn keep_hdr_step(level: u32, from: u32) -> Option<u32> {
    let to = stepped(from);
    (level == from || level == to).then_some(to)
}

fn hdr_title_level(was: f64, step: u8, from: u32) -> f64 {
    if matches!(step, STEP_GIVEN | STEP_BACK) && was == f64::from(stepped(from)) {
        f64::from(from)
    } else {
        was
    }
}

fn parse_hdr_refresh(value: &str) -> bool {
    !matches!(value.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no")
}

fn hdr_refresh_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| {
        let enabled = std::env::var("SUSPECT_HDR_REFRESH").map_or(true, |v| parse_hdr_refresh(&v));
        if !enabled {
            println!("settings       startup HDR refresh disabled by SUSPECT_HDR_REFRESH");
        }
        enabled
    })
}

#[derive(Debug, PartialEq, Eq)]
enum HdrStartup {
    Unavailable,
    Wait,
    Ready,
}

fn hdr_startup(available: bool, active: bool) -> HdrStartup {
    if !available {
        HdrStartup::Unavailable
    } else if !active {
        HdrStartup::Wait
    } else {
        HdrStartup::Ready
    }
}

/// Startup workaround for intermittent dim HDR. The display query is cached,
/// but the title sometimes misses its first HDR settings apply. Replace this
/// step once the renderer's initialization or listener ordering is understood.
/// Setting unchanged values has no effect. After two seconds of world draws,
/// change black level for one frame, then restore it even if HDR goes inactive.
/// `SUSPECT_HDR_REFRESH=0` disables the workaround for diagnosis.
///
/// # Safety
/// As [`asking`].
unsafe fn hdr_step(manager: usize) {
    let step = HDR_STEP.load(Ordering::Acquire);
    if step == STEP_DONE {
        return;
    }
    if step == STEP_WAITING {
        // display_info is cached for the run and includes the HDR opt-in.
        // Swap-chain activity can change on resize or Alt+Enter.
        let available = hdr_refresh_enabled() && bogdy_gpu::hdr::display_info().is_some();
        match hdr_startup(available, bogdy_gpu::hdr::hdr_active()) {
            HdrStartup::Unavailable => {
                HDR_STEP.store(STEP_DONE, Ordering::Release);
                return;
            }
            HdrStartup::Wait => return,
            HdrStartup::Ready if !world_drawn() => return,
            HdrStartup::Ready => {}
        }
    }
    let Some(at) = black_level_at() else {
        HDR_STEP.store(STEP_DONE, Ordering::Release);
        return;
    };
    let Some(m) = state().as_ref().and_then(|s| s.manager) else {
        return;
    };
    // SAFETY: the manager's flag bytes (the caller; offsets of the table).
    let busy = unsafe {
        ((manager + m.pending_flag_at) as *const u8).read() != 0
            || ((manager + m.restart_flag_at) as *const u8).read() != 0
    };
    if busy {
        return;
    }
    let mut copy = vec![0u128; BLOCK_SIZE.div_ceil(16)];
    let block = copy.as_mut_ptr().cast::<u8>();
    // SAFETY: the manager's current block, BLOCK_SIZE bytes, as in `asking`.
    unsafe {
        std::ptr::copy_nonoverlapping((manager + m.current_at) as *const u8, block, BLOCK_SIZE)
    };
    // SAFETY: our copy.
    let level = unsafe { read(block, at, Kind::U32) } as u32;
    let from = STEP_FROM.load(Ordering::Relaxed);
    let to = if step == STEP_WAITING {
        STEP_FROM.store(level, Ordering::Relaxed);
        HDR_STEP.store(STEP_GIVEN, Ordering::Release);
        stepped(level)
    } else {
        match pending_hdr_step(step, level, from) {
            PendingHdrStep::Applied => {
                // The apply hook did not run, but the title now holds our
                // temporary value. Restore it on the next settings pass.
                HDR_STEP.store(STEP_BACK, Ordering::Release);
                println!(
                    "settings       HDR refresh apply was observed; restoring on the next pass"
                );
                return;
            }
            PendingHdrStep::Restore(value) => {
                HDR_STEP.store(STEP_DONE, Ordering::Release);
                value
            }
            PendingHdrStep::Changed(value) => {
                HDR_STEP.store(STEP_DONE, Ordering::Release);
                println!(
                    "settings       HDR refresh kept the title's changed black level ({value})"
                );
                return;
            }
            PendingHdrStep::NotApplied(value) => {
                HDR_STEP.store(STEP_DONE, Ordering::Release);
                println!("settings       HDR refresh was not applied; keeping black level {value}");
                return;
            }
        }
    };
    // SAFETY: our copy.
    unsafe { write(block, at, Kind::U32, f64::from(to)) };
    // SAFETY: the caller's manager and our aligned copy of its block.
    let changed = unsafe { give(manager, m, block) };
    if !changed {
        // Nothing pending, so no apply comes.
        HDR_STEP.store(STEP_DONE, Ordering::Release);
    }
    println!(
        "settings       the title's HDR picture: black level {level} -> {to} {}{}",
        if step == STEP_WAITING {
            "for a frame, so the picture takes its HDR settings"
        } else {
            "(back)"
        },
        if changed { "" } else { " (no change)" }
    );
    drop(copy);
}

/// The black level one step off, within 0 to 100.
fn stepped(level: u32) -> u32 {
    if level < 100 { level + 1 } else { level - 1 }
}

/// Where the title's settings block holds its HDR black level.
fn black_level_at() -> Option<usize> {
    SETTINGS.iter().find(|s| s.key == "hdr_black_level").and_then(|s| match s.target {
        Target::Field { at, .. } => Some(at),
        _ => None,
    })
}

/// Whether the title has drawn its world for two seconds without a break.
fn world_drawn() -> bool {
    bogdy_gpu::world_drawn_for().is_some_and(|t| t >= std::time::Duration::from_secs(2))
}

/// The calling thread, for the log.
fn thread() -> String {
    // SAFETY: a plain query.
    let id = unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() };
    format!("thread {id}")
}
#[cfg(test)]
mod start_size_tests {
    use super::{Opt, SETTINGS, unfix_start_size};

    fn row(wanted: Option<&str>, env: Option<&str>) -> Opt {
        let def = SETTINGS.iter().find(|s| s.key == "resolution").unwrap();
        let at = |text: &str| def.choices.iter().position(|c| c.text == text).unwrap();
        Opt {
            def,
            wanted: wanted.map(at),
            running: None,
            queued: None,
            title: None,
            env: env.map(|t| (t.to_owned(), def.choices[at(t)].value)),
            suggested: None,
        }
    }

    #[test]
    fn a_size_the_start_script_chose_does_not_fix_the_row() {
        for c in SETTINGS.iter().find(|s| s.key == "resolution").unwrap().choices {
            // A picture mode left another size (or none) as wanted.
            for wanted in [None, Some("2560x1440")] {
                let mut o = row(wanted, Some(c.text));
                unfix_start_size(&mut o, true);
                assert!(o.env.is_none(), "{}", c.text);
                assert_eq!(o.wanted.map(|i| o.def.choices[i].text), Some(c.text));
            }
        }
    }

    #[test]
    fn a_callers_variable_still_fixes_it() {
        let mut o = row(Some("2560x1440"), Some("3440x1440"));
        unfix_start_size(&mut o, false);
        assert!(o.env.is_some());
        let mut o = row(Some("3440x1440"), Some("3440x1440"));
        unfix_start_size(&mut o, false);
        assert!(o.env.is_none(), "the file's own, handed back");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every option and value launcher 1.7 offers (its `F10_OPTIONS`), with `resolution`,
    /// `hdr` and the ray-tracing preset it also sends: a renamed row or value fails here.
    const LAUNCHER_OFFERS: &[(&str, &str)] = &[
        ("resolution", "1280x720 1920x1080 1920x1200 2560x1080 2560x1440 2560x1600 3440x1440 3840x1600 3840x2160 3840x2400 5120x1440"),
        ("language", "en es"),
        ("display_mode", "borderless windowed"),
        ("hdr", "on off"),
        ("frame_rate", "20 30 40 60 120 unlimited"),
        ("vsync", "off on"),
        ("upscaler", "off fsr xess dlss"),
        ("upscaler_mode", "native"),
        ("upscaler_mode", "ultra quality"),
        ("upscaler_mode", "quality"),
        ("upscaler_mode", "balanced"),
        ("upscaler_mode", "performance"),
        ("upscaler_mode", "ultra performance"),
        ("upscaler_sharpening", "off 0.2 0.4 0.6 0.8 1"),
        ("reflex", "off on boost"),
        ("dlss_preset", "J K L M"),
        ("upscaler_sharpener", "rcas cas"),
        ("ray_reconstruction", "off on"),
        ("fps_mode", "off on max"),
        ("crowd_density", "25% 50% 75% 100% 125% 150%"),
        ("traffic_density", "25% 50% 75% 100% 125% 150%"),
        ("draw_scale", "40% 60% 80% 100% 125% 150%"),
        ("texture_detail", "full"),
        ("texture_detail", "1 level down"),
        ("texture_detail", "2 levels down"),
        ("anisotropy", "2x 4x 8x 16x"),
        ("lod_scale", "0.5 0.75 1 1.5 2 4"),
        ("tex_lod_scale_global", "0.5 0.75 1 1.5 2 4"),
        ("ray_tracing", "off lite full"),
        ("rt_directional_shadows", "low medium high ultra"),
        ("rt_local_shadows", "low medium high ultra"),
        ("motion_blur", "off on"),
        ("depth_of_field", "off on"),
        ("vignette", "off on"),
        ("aim_vignette", "off on"),
        ("dark_edges", "off on"),
        ("heat_haze", "off on"),
        ("exposure", "-1.0 -0.5 -0.25 0.0 +0.25 +0.5 +1.0"),
        ("gamma", "9 11 13 15 17 19 21"),
        ("first_person", "off on"),
        ("first_person_fov", "80 90 100 110 120"),
        ("weather_fix", "off on"),
        ("discord_presence", "off on"),
        ("panel_scale", "75% 100% 125% 150% 200%"),
        ("monitor_corner", "top left"),
        ("monitor_corner", "top centre"),
        ("monitor_corner", "top right"),
        ("monitor_corner", "bottom left"),
        ("monitor_corner", "bottom right"),
        ("ds_triggers", "on off auto"),
        ("ds_haptics", "auto on off"),
        ("ds_lightbar", "blue red amber magenta white off"),
        ("ds_strength_left", "strong medium weak off"),
        ("ds_strength_right", "strong medium weak off"),
    ];

    /// The values with a space are one value; the others are a list.
    fn offered_values(values: &str) -> Vec<&str> {
        let one = values.ends_with(" down") || ["ultra ", "top ", "bottom "].iter().any(|p| values.starts_with(p));
        if one { vec![values] } else { values.split(' ').collect() }
    }

    #[test]
    fn should_know_every_option_and_value_the_launcher_offers() {
        for (key, values) in LAUNCHER_OFFERS {
            let def = SETTINGS.iter().find(|s| s.key == *key).unwrap_or_else(|| panic!("no row {key}"));
            for value in offered_values(values) {
                assert!(matches!(parse(def, value), Some(Some(_))), "{key}={value}");
            }
        }
    }

    #[test]
    fn should_take_the_launchers_options_for_the_start_without_fixing_the_rows() {
        let file = file::File::parse("[picture]\nupscaler = fsr\nmotion_blur = on\nray_tracing = off\n");
        let mut opts = options(Path::new("settings.ini"), &file);
        for o in &mut opts {
            o.env = None;
        }
        let pick = |opts: &[Opt], key: &str| {
            let o = opts.iter().find(|o| o.def.key == key).unwrap();
            o.wanted.map(|i| o.def.choices[i].text)
        };
        apply_start_choices(&mut opts, "upscaler=xess;motion_blur=off;gamma=17;nothing=1;vsync=maybe;;broken");
        assert_eq!(pick(&opts, "upscaler"), Some("xess"));
        assert_eq!(pick(&opts, "motion_blur"), Some("off"));
        assert_eq!(pick(&opts, "gamma"), Some("17"));
        assert_eq!(pick(&opts, "vsync"), None, "not a value");
        assert_eq!(pick(&opts, "ray_tracing"), Some("off"), "not named: the file's");
        assert!(opts.iter().all(|o| o.env.is_none()), "no row is fixed");
    }

    /// Launcher, engine, F10, restart: the menu's later choice stays while the launcher asks for
    /// the same as before, a new choice of the launcher's wins again, and the rest of the file is
    /// not touched. The launcher's half is `agree.rs`'s test, on the same line of the file.
    #[test]
    fn should_keep_the_menus_later_choice_over_the_launchers_earlier_one() {
        let path = std::env::temp_dir().join(format!("suspect-round-trip-{}.ini", std::process::id()));
        std::fs::write(&path, "; mine\n[picture]\nupscaler_mode = quality\nfuture_key = 7\n").unwrap();
        let asks = "upscaler_mode=balanced;motion_blur=off";
        let start = |asks: &str| {
            let file = file::File::parse(&std::fs::read_to_string(&path).unwrap());
            let mut opts = options(&path, &file);
            for o in &mut opts {
                o.env = None;
            }
            apply_start_choices(&mut opts, &without_passed(asks, &file));
            for o in &mut opts {
                o.running = o.wanted;
            }
            let menu = menu::Menu::of_start(launcher_asks(Some(asks), None));
            State { path: path.clone(), file, opts, menu, manager: None, live: false, applied: false }
        };
        let value = |s: &State, key: &str| {
            let o = s.opts.iter().find(|o| o.def.key == key).unwrap();
            o.wanted.map(|i| o.def.choices[i].text)
        };
        let pick = |s: &mut State, key: &str, to: &str| {
            let (def, i) = bogdy_game::settings::choice(key, to).unwrap();
            let o = s.opts.iter().position(|o| o.def.key == def.key).unwrap();
            assert!(menu::commit(s, &[(o, Some(i))]));
        };
        let mut s = start(asks);
        assert_eq!((value(&s, "upscaler_mode"), value(&s, "motion_blur")), (Some("balanced"), Some("off")), "the launcher's");
        pick(&mut s, "upscaler_mode", "performance");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("\nlauncher_passed = upscaler_mode=balanced\n"), "{text}");
        assert!(text.contains("\nupscaler_mode = performance\n") && text.starts_with("; mine\n") && text.contains("future_key = 7"), "{text}");
        // The same start again: F10's. The launcher's other choice is still its own.
        let s = start(asks);
        assert_eq!((value(&s, "upscaler_mode"), value(&s, "motion_blur")), (Some("performance"), Some("off")));
        // Another choice in the launcher: the later one.
        assert_eq!(value(&start("upscaler_mode=quality"), "upscaler_mode"), Some("quality"));
        // Back at the launcher's value in the menu: nothing to note.
        let mut s = start(asks);
        pick(&mut s, "upscaler_mode", "balanced");
        assert!(std::fs::read_to_string(&path).unwrap().contains("\nlauncher_passed = none\n"));
        // One start's own value is not a choice to note.
        assert_eq!(launcher_asks(Some("a=1;!b=2"), Some("1920x1080")), [("a".to_owned(), "1".to_owned()), ("resolution".to_owned(), "1920x1080".to_owned())]);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn should_leave_a_fixed_row_alone_unless_the_safe_start_names_it() {
        let mut opts = options(Path::new("settings.ini"), &file::File::parse(""));
        for o in &mut opts {
            o.env = None;
        }
        let at = |opts: &[Opt], key: &str| opts.iter().position(|o| o.def.key == key).unwrap();
        let fixed = at(&opts, "upscaler");
        opts[fixed].env = Some(("fsr".to_owned(), 2.0));
        apply_start_choices(&mut opts, "upscaler=xess;reflex=boost;antilag2=on");
        assert!(opts[fixed].wanted.is_none(), "a variable wins");
        assert!(opts[at(&opts, "reflex")].wanted.is_some());
        apply_start_choices(&mut opts, "!upscaler=dlss;!dlss_preset=M");
        assert!(opts[fixed].env.is_none() && opts[fixed].wanted.is_some(), "the safe start wins over a variable");
        assert!(opts[at(&opts, "dlss_preset")].wanted.is_some());
    }

    #[test]
    fn low_draw_scale_floors_objects_but_keeps_scaling_grass_and_culling() {
        let mut opts = options(Path::new("settings.ini"), &file::File::parse(""));
        opts.retain(|o| is_draw_scale_controlled(o.def.key));
        assert_eq!(opts.len(), 3);
        for o in &mut opts {
            o.env = None;
            o.title = Some(if o.def.key == "small_cull_threshold" { 0.5 } else { 1.0 });
        }
        let mut block = vec![0u8; BLOCK_SIZE];
        for scale in [0.2, 0.3, 0.4, 0.5, 0.7] {
            // SAFETY: all three fields belong to this full-sized settings block.
            unsafe { apply_draw_scale(block.as_mut_ptr(), &opts, Some(scale)) };
            for o in &opts {
                let expected = match o.def.key {
                    "lod_scale" => scale.max(0.5),
                    "grass_lod" => scale,
                    "small_cull_threshold" => 0.5 / scale,
                    _ => unreachable!(),
                };
                // SAFETY: read the same initialized fields.
                let actual = unsafe { get(block.as_ptr(), o.def.target) }.unwrap();
                assert!((actual - expected).abs() < 1e-6, "{} at {scale}", o.def.key);
            }
        }
    }

    #[test]
    fn upscaler_mode_keeps_auto_distinct_from_every_explicit_choice() {
        let read = |text: &str| {
            let mut opts = options(Path::new("settings.ini"), &file::File::parse(text));
            let opt = opts.iter_mut().find(|o| o.def.target == Target::UpscalerScale).unwrap();
            opt.env = None;
            opt.written()
        };
        assert_eq!(read(""), None);
        assert_eq!(read(&file::default_text()), None);
        for reset in ["default", "Auto"] {
            assert_eq!(read(&format!("upscaler_mode = performance\nupscaler_mode = {reset}\n")), None);
        }
        let def = SETTINGS.iter().find(|d| d.target == Target::UpscalerScale).unwrap();
        for choice in def.choices {
            for value in [choice.text.to_string(), choice.value.to_string()] {
                assert_eq!(read(&format!("upscaler_mode = {value}\n")), Some(choice.value));
            }
        }
        let mut opts = options(Path::new("settings.ini"), &file::File::parse("upscaler = off\nupscaler_mode = quality"));
        let up = opts.iter_mut().find(|o| o.def.target == Target::Upscaler).unwrap();
        up.env = None;
        assert_eq!(up.written(), Some(f64::from(bogdy_gpu::dlss::OWN)));
        let mode = opts.iter_mut().find(|o| o.def.target == Target::UpscalerScale).unwrap();
        mode.env = Some(("0.5".into(), 0.5));
        assert_eq!(mode.written(), Some(0.5));
    }

    #[test]
    fn hdr_refresh_waits_for_transient_hdr_off() {
        assert_eq!(hdr_startup(false, false), HdrStartup::Unavailable);
        assert_eq!(hdr_startup(true, false), HdrStartup::Wait);
        assert_eq!(hdr_startup(true, true), HdrStartup::Ready);
    }

    #[test]
    fn hdr_refresh_is_enabled_unless_explicitly_disabled() {
        for value in ["0", " off ", "FaLsE", "NO"] {
            assert!(!parse_hdr_refresh(value), "{value:?}");
        }
        for value in ["", "1", "on", "true", "yes", "invalid"] {
            assert!(parse_hdr_refresh(value), "{value:?}");
        }
    }

    #[test]
    fn hdr_refresh_does_not_replace_the_title_default() {
        for step in [STEP_GIVEN, STEP_BACK] {
            assert_eq!(hdr_title_level(51.0, step, 50), 50.0);
            assert_eq!(hdr_title_level(99.0, step, 100), 100.0);
            assert_eq!(hdr_title_level(55.0, step, 50), 55.0);
        }
        assert_eq!(hdr_title_level(51.0, STEP_DONE, 50), 51.0);
    }

    #[test]
    fn hdr_refresh_preserves_changes_and_recovers_when_apply_is_missing() {
        assert_eq!(keep_hdr_step(50, 50), Some(51));
        assert_eq!(keep_hdr_step(51, 50), Some(51));
        assert_eq!(keep_hdr_step(55, 50), None);
        assert_eq!(keep_hdr_step(100, 100), Some(99));

        assert_eq!(
            pending_hdr_step(STEP_GIVEN, 50, 50),
            PendingHdrStep::NotApplied(50)
        );
        assert_eq!(
            pending_hdr_step(STEP_GIVEN, 51, 50),
            PendingHdrStep::Applied
        );
        assert_eq!(
            pending_hdr_step(STEP_GIVEN, 55, 50),
            PendingHdrStep::Changed(55)
        );
        assert_eq!(
            pending_hdr_step(STEP_BACK, 51, 50),
            PendingHdrStep::Restore(50)
        );
        assert_eq!(
            pending_hdr_step(STEP_BACK, 55, 50),
            PendingHdrStep::Changed(55)
        );
        assert_eq!(
            pending_hdr_step(STEP_BACK, 99, 100),
            PendingHdrStep::Restore(100)
        );
    }

    #[test]
    fn frame_rate_override_requires_an_integer_from_1_to_1000() {
        for text in ["0", "1001", "-1", "60.5", "invalid"] {
            assert_eq!(parse_frame_rate_env(text), None, "{text}");
        }
        assert_eq!(parse_frame_rate_env("1"), Some(1.0));
        assert_eq!(parse_frame_rate_env(" 120 "), Some(120.0));
        assert_eq!(parse_frame_rate_env("1000"), Some(1000.0));
    }

    #[test]
    fn frame_rate_uses_the_effective_setting_and_keeps_the_title_default_separate() {
        let file = file::File::parse("[picture]\nframe_rate = 30\nframe_rate = 40\nframe_rate = 45\n");
        let mut opts = options(Path::new("settings.ini"), &file);
        let rate = opts.iter_mut().find(|o| o.def.key == "frame_rate").unwrap();
        rate.env = None;
        assert_eq!(rate.written(), Some(40.0));
        rate.env = Some(("60".to_owned(), 60.0));
        assert_eq!(rate.written(), Some(60.0));
        rate.env = Some(("40".to_owned(), 40.0));
        rate.running = parse(rate.def, "30").unwrap();
        assert_eq!(rate.written(), Some(40.0));
        rate.env = None;
        rate.title = Some(40.0);
        rate.running = parse(rate.def, "default").unwrap();
        assert_eq!(rate.written(), None);
        assert_eq!(rate.title, Some(40.0));
    }

    #[test]
    fn offline_screen_effects_use_the_runtime_file_and_override_precedence() {
        let file = file::File::parse(
            "[picture]\nvignette = on\nvignette = OFF\nvignette = typo\nheat_haze = off\nheat_haze = default\n",
        );
        let mut opts = options(Path::new("settings.ini"), &file);
        let vignette = opts.iter_mut().find(|o| o.def.key == "vignette").unwrap();
        vignette.env = None;
        assert_eq!(vignette.written(), Some(0.0));
        vignette.env = Some(("on".to_owned(), 1.0));
        assert_eq!(vignette.written(), Some(1.0));
        let haze = opts.iter_mut().find(|o| o.def.key == "heat_haze").unwrap();
        haze.env = None;
        assert_eq!(haze.written(), None);
    }

    #[test]
    fn sharpener_accepts_nis_and_keeps_rcas_default() {
        let def = SETTINGS.iter().find(|d| d.target == Target::Sharpener).unwrap();
        assert_eq!(parse(def, "default"), Some(None));
        assert_eq!(def.target.layer_default(), Some("rcas"));
        assert_eq!(parse(def, "rcas"), Some(Some(0)));
        assert_eq!(parse(def, "cas"), Some(Some(1)));
        assert_eq!(parse(def, "NIS"), Some(Some(2)));
        assert_eq!(parse(def, "2"), Some(Some(2)));
        assert_eq!(parse(def, "3"), None);
    }

    #[test]
    fn frame_warp_and_its_reach_are_live_picture_options() {
        let picture: Vec<_> = SETTINGS
            .iter()
            .filter(|s| s.page == bogdy_game::settings::Page::Picture && s.when == When::Now && !s.ini_only())
            .map(|s| s.key)
            .collect();
        assert!(picture.contains(&"frame_warp") && picture.contains(&"frame_warp_reach"));
        let text = file::default_text();
        assert!(text.contains("frame_warp = default\n") && text.contains("frame_warp_reach = default\n"));
        let warp = SETTINGS.iter().find(|d| d.target == Target::FrameWarp).unwrap();
        assert_eq!(warp.when, When::Now);
        assert_eq!(parse(warp, "on"), Some(Some(1)));
        let reach = SETTINGS.iter().find(|d| d.target == Target::FrameWarpReach).unwrap();
        assert_eq!(reach.when, When::Now);
        assert_eq!(parse(reach, "default"), Some(None));
        assert_eq!(parse(reach, "1.9"), Some(Some(2)));
        assert_eq!(parse(reach, "2.50"), Some(Some(3)));
        assert_eq!(parse(reach, "2.2"), None);
        let file = file::File::parse("[picture]\nframe_warp_reach = 3.0\n");
        let mut opts = options(Path::new("settings.ini"), &file);
        let opt = opts.iter_mut().find(|o| o.def.target == Target::FrameWarpReach).unwrap();
        opt.env = None;
        assert_eq!(opt.written(), Some(3.0));
    }

    #[test]
    fn panel_scale_env_takes_a_percent_or_a_factor_within_bounds() {
        let def = SETTINGS.iter().find(|d| d.target == Target::PanelScale).unwrap();
        assert_eq!(parse(def, "50%"), None);
        assert_eq!(parse(def, "default"), Some(None));
        assert!(file::default_text().contains("panel_scale = default\n"));
        for (text, factor) in [
            ("120", 1.2), ("120%", 1.2), ("1.2", 1.2), (" 75 % ", 0.75),
            ("0.75", 0.75), ("200", 2.0), ("2", 2.0), ("200%", 2.0),
        ] {
            assert_eq!(parse_panel_scale_env(text, 75, 200), Some(factor), "{text}");
        }
        for text in ["50", "74.99%", "200.01", "0.5", "3", "1.2%", "big", "", "NaN", "inf"] {
            assert_eq!(parse_panel_scale_env(text, 75, 200), None, "{text}");
        }
    }

    /// Both on one key: the menu's wins and the monitor is never left without one.
    #[test]
    fn should_never_give_one_key_to_the_menu_and_the_monitor() {
        for (said, got) in [
            ((None, None), (0x79, 0x78)),
            ((Some(0x78), None), (0x78, 0x79)),
            ((Some(0x7A), Some(0x7A)), (0x7A, 0x78)),
            ((Some(0x78), Some(0x78)), (0x78, 0x79)),
            ((None, Some(0x79)), (0x79, 0x78)),
            ((Some(0x70), Some(0x24)), (0x70, 0x24)),
        ] {
            assert_eq!(two_keys(said.0, said.1), got, "{said:?}");
        }
    }

    #[test]
    fn panel_scale_menu_saves_resets_and_respects_the_environment() {
        use bogdy_gpu::overlay::panel_scale;
        use std::fs;

        // Isolate the menu state and environment from concurrent settings tests.
        const CHILD: &str = "SUSPECT_TEST_PANEL_SCALE";
        let Ok(case) = std::env::var(CHILD) else {
            for value in ["50", "1.236"] {
                let output = std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", std::thread::current().name().unwrap(), "--nocapture"])
                    .env(CHILD, value)
                    .env("SUSPECT_PANEL_SCALE", value)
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

        let path = std::env::temp_dir().join(format!("bogdy-panel-{}.ini", std::process::id()));
        let text = "[picture]\nfirst_person_fov = 91\npanel_scale = 75%\n";
        fs::write(&path, text).unwrap();
        load(path.clone());
        let press = |action| {
            assert!(input(action, true));
            input(0, false);
        };
        press(TOGGLE);
        menu::go_to(state().as_mut().unwrap(), "panel_scale");
        if case == "50" {
            // An invalid override leaves the saved choice editable.
            assert_eq!(panel_scale(), 75);
            for (label, percent) in [
                ("100%", 100), ("125%", 125), ("150%", 150), ("200%", 200), ("default", 100), ("75%", 75),
            ] {
                press(RIGHT);
                press(menu::APPLY);
                assert_eq!(panel_scale(), percent);
                assert_eq!(fs::read_to_string(&path).unwrap(), text.replace("75%", label));
                assert!(!QUEUED.load(Ordering::Acquire));
            }
        } else {
            assert_eq!(panel_scale(), 124);
            press(CONFIRM);
            press(RIGHT);
            press(menu::APPLY);
            assert_eq!(panel_scale(), 124);
            assert_eq!(fs::read_to_string(&path).unwrap(), text);
        }
        press(TOGGLE);
        assert_eq!(first_person_fov(), Some(91.0));
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn hdr_paper_white_setting_reaches_the_hud_at_once() {
        let def = SETTINGS.iter().find(|d| d.target == Target::HdrPaperWhite).unwrap();
        assert!(file::default_text().contains("hdr_paper_white = default\n"));
        assert_eq!(parse(def, "190"), None);
        if std::env::var_os("SUSPECT_HDR_PAPER_WHITE").is_some() {
            return;
        }
        for (text, nits) in [("203", 203.0), ("80", 80.0), ("default", 150.0)] {
            let pick = parse(def, text).unwrap();
            ours(def, pick.map(|i| def.choices[i].value));
            assert_eq!(bogdy_gpu::hdr::paper_white(), nits, "{text}");
        }
    }

    #[test]
    fn first_person_fov_has_a_native_default_and_whole_degree_choices() {
        let def = SETTINGS.iter().find(|s| s.key == "first_person_fov").unwrap();
        assert_eq!(def.target, Target::FirstPersonFov);
        assert!(!def.target.in_block());
        assert_eq!(def.when, When::Now);
        assert_eq!(parse(def, "default"), Some(None));
        assert!(file::default_text().contains("first_person_fov = default\n"));
        assert_eq!(file::values(def), "default, 70 to 120");
        for (i, value) in (70..=120).enumerate() {
            assert_eq!(parse(def, &value.to_string()), Some(Some(i)));
            assert_eq!(def.choices[i].value, f64::from(value));
        }
        assert_eq!(parse(def, "90.0"), parse(def, "90"));
        for invalid in ["", "0", "69", "121", "90.5", "NaN", "inf"] {
            assert_eq!(parse(def, invalid), None);
        }
    }

    #[test]
    fn v21_values_carry_over() {
        let of = |key: &str| bogdy_game::settings::SETTINGS.iter().find(|s| s.key == key).unwrap();
        for (key, old, new) in [
            ("frame_generator", "mvfg", "fsr"),
            ("picture_mode", "series-s-fsr", "series-s-upscaled"),
            ("picture_mode", "1080p-fsr", "1080p-upscaled"),
            ("display_mode", "fullscreen", "borderless"),
            ("display_mode", "window", "windowed"),
        ] {
            assert_eq!(parse(of(key), old), parse(of(key), new), "{key} = {old}");
            assert!(matches!(parse(of(key), old), Some(Some(_))));
        }
        let file = file::File::parse("mouse_sensitivity = 1.5\nmouse_invert_y = default\n");
        assert_eq!(old_mouse_choices(&file), [("mouse_sensitivity", "1.5".to_owned())]);
    }

    /// Each of the monitor's places reaches the monitor as its own number, whichever way it is
    /// written (the file, the launcher's start, the variable), and the corners keep theirs.
    #[test]
    fn the_monitor_goes_to_the_place_its_row_names() {
        let def = SETTINGS.iter().find(|s| s.key == "monitor_corner").unwrap();
        for (text, place) in [("top left", 0), ("top right", 1), ("bottom left", 2), ("bottom right", 3), ("top centre", 4)] {
            assert_eq!(monitor_place(text), place, "{text}");
            let pick = parse(def, text).unwrap().unwrap();
            assert_eq!(def.choices[pick].value, f64::from(place), "{text}");
            // What the row hands the monitor (`apply`) is the choice's text again.
            assert_eq!(choice_text(def.target, def.choices[pick].value), Some(text));
            assert_eq!(parse(def, &place.to_string()), Some(Some(pick)), "a number names its place too");
        }
        for text in ["top center", " Top Center ", "TOP CENTRE"] {
            assert_eq!(monitor_place(text), 4, "{text}");
            assert_eq!(parse(def, text.trim()), parse(def, "top centre"), "{text}");
        }
        for text in ["", "centre", "middle", "5", "top"] {
            assert_eq!(monitor_place(text), 0, "{text}: the top left");
        }
    }

    /// What the menu saves is what the file gives back: every choice of every row, written as
    /// the menu writes it, reads as that same choice (a reload that changed a pick was bug #1).
    #[test]
    fn every_choice_of_every_row_reloads_as_itself() {
        for s in SETTINGS.iter().filter(|s| !s.read_only()) {
            for (i, c) in s.choices.iter().enumerate() {
                let file = file::File::parse(&format!("[picture]\n{} = {}\n", s.key, c.text));
                let e = file.entries().next().unwrap_or_else(|| panic!("{} = {}: not a line", s.key, c.text));
                assert_eq!(parse(s, e.value), Some(Some(i)), "{} = {}", s.key, c.text);
            }
            assert_eq!(parse(s, "default"), Some(None), "{}", s.key);
        }
    }

    /// What the file that ships sets apart from [`file::default_text`].
    const SHIPPED: [(&str, &str); 9] = [
        ("resolution", "1920x1080"),
        ("display_mode", "fullscreen"),
        ("frame_rate", "unlimited"),
        ("upscaler_mode", "quality"),
        ("exposure", "0.0"),
        ("frame_generation", "off"),
        ("anisotropy", "16x"),
        ("motion_blur", "off"),
        ("fps_mode", "off"),
    ];

    /// The text of the file that ships is the engine's own with [`SHIPPED`] in it (`SUSPECT_WRITE_DEFAULT_SETTINGS=1`
    /// writes it again), and every value in it is one the rows take.
    #[test]
    fn the_shipped_settings_file_is_the_engines_own() {
        let mut text = file::default_text();
        for (key, value) in SHIPPED {
            let line = format!("\n{key} = default\n");
            assert_eq!(text.matches(&line).count(), 1, "{key}");
            text = text.replace(&line, &format!("\n{key} = {value}\n"));
        }
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/default-settings.ini");
        if std::env::var_os("SUSPECT_WRITE_DEFAULT_SETTINGS").is_some() {
            std::fs::write(&path, &text).unwrap();
        }
        let shipped = std::fs::read_to_string(&path).unwrap().replace("\r\n", "\n");
        assert!(shipped == text, "scripts/default-settings.ini is stale: run this test with SUSPECT_WRITE_DEFAULT_SETTINGS=1");
        let text = text.as_str();
        let file = file::File::parse(text);
        for e in file.entries() {
            let s = definitions().find(|s| s.key == e.key).unwrap_or_else(|| panic!("default-settings.ini line {}: no row `{}`", e.line, e.key));
            assert!(parse(s, e.value).is_some(), "default-settings.ini line {}: {} = {}", e.line, e.key, e.value);
        }
    }

    /// The start script hands the file's resolution back in the environment:
    /// that does not fix the row; another size does.
    #[test]
    fn the_files_own_resolution_stays_editable() {
        const CHILD: &str = "SUSPECT_TEST_RESOLUTION_ROW";
        let Some(given) = std::env::var_os(CHILD) else {
            for given in ["2560x1440", "1920x1080"] {
                let output = std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", std::thread::current().name().unwrap(), "--nocapture"])
                    .env(CHILD, given)
                    .env("SUSPECT_RESOLUTION", given)
                    .output()
                    .unwrap();
                let stdout = String::from_utf8_lossy(&output.stdout);
                assert!(output.status.success() && stdout.contains("1 passed;"), "{stdout}");
            }
            return;
        };
        let path = std::env::temp_dir().join(format!("bogdy-resolution-{}.ini", std::process::id()));
        std::fs::write(&path, "[picture]\nresolution = 2560x1440\n").unwrap();
        load(path.clone());
        let fixed = state().as_ref().unwrap().opts.iter().find(|o| o.def.key == "resolution").unwrap().env.is_some();
        assert_eq!(fixed, given != "2560x1440");
        let size = if fixed { (1920, 1080) } else { (2560, 1440) };
        assert_eq!(output_size(), Some(size));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn game_default_is_a_display_label_only_for_the_upscaler() {
        for (key, expected) in [("upscaler", "Game Default (TAAU)"), ("reflex", "off")] {
            let def = SETTINGS.iter().find(|d| d.key == key).unwrap();
            let i = def.choices.iter().position(|choice| choice.text == "off").unwrap();
            let opt = Opt { def, wanted: Some(i), running: Some(i), queued: None, title: None, env: None, suggested: None };
            assert_eq!(opt.text(Some(i)), expected);
            assert_eq!(opt.def.choices[i].text, "off");
        }
    }

    #[test]
    fn the_output_settles_once_and_a_fallback_holds_at_later_applies() {
        let (width_at, height_at) = SETTINGS
            .iter()
            .find_map(|d| match d.target {
                Target::OutputSize {
                    width_at,
                    height_at,
                } => Some((width_at, height_at)),
                _ => None,
            })
            .unwrap();
        let mut block = vec![0u8; BLOCK_SIZE];
        let b = block.as_mut_ptr();
        let size = |b: *mut u8| unsafe {
            (
                read(b, width_at, Kind::U32) as u32,
                read(b, height_at, Kind::U32) as u32,
            )
        };
        let put = |b: *mut u8, (w, h): (u32, u32)| unsafe {
            write(b, width_at, Kind::U32, f64::from(w));
            write(b, height_at, Kind::U32, f64::from(h));
        };

        // 16:10 asked for, the patches declined: 2560x1440, and still at a
        // later apply that puts the environment's 2560x1600 back.
        let mut run = RunOutput {
            size: (0, 0),
            fell_back: false,
        };
        put(b, (2560, 1600));
        unsafe { settle_output(b, (width_at, height_at), true, &mut run, || false) };
        assert_eq!(
            (run.size, run.fell_back, size(b)),
            ((2560, 1440), true, (2560, 1440))
        );
        put(b, (2560, 1600));
        unsafe {
            settle_output(b, (width_at, height_at), false, &mut run, || {
                panic!("asked once")
            })
        };
        assert_eq!((run.size, size(b)), ((2560, 1440), (2560, 1440)));

        // The patches in: 16:10 stays.
        let mut run = RunOutput {
            size: (0, 0),
            fell_back: false,
        };
        put(b, (2560, 1600));
        unsafe { settle_output(b, (width_at, height_at), true, &mut run, || true) };
        assert_eq!(
            (run.size, run.fell_back, size(b)),
            ((2560, 1600), false, (2560, 1600))
        );

        // A listed size: the patches are not asked about.
        let mut run = RunOutput {
            size: (0, 0),
            fell_back: false,
        };
        put(b, (1920, 1080));
        unsafe {
            settle_output(b, (width_at, height_at), true, &mut run, || {
                panic!("not asked")
            })
        };
        assert_eq!(
            (run.size, run.fell_back, size(b)),
            ((1920, 1080), false, (1920, 1080))
        );
    }

    #[test]
    fn an_unlisted_size_without_the_patches_falls_back_to_the_listed_one_inside() {
        assert_eq!(listed_within(2560, 1600), (2560, 1440));
        assert_eq!(listed_within(3840, 2400), (3840, 2160));
        assert_eq!(listed_within(1920, 1200), (1920, 1080));
        assert_eq!(listed_within(1680, 1050), (1664, 936));
        assert_eq!(listed_within(1280, 800), (1280, 720));
        assert_eq!(listed_within(800, 600), (1280, 720));
    }

    #[test]
    fn bom_is_not_part_of_a_section_or_the_first_key() {
        use bogdy_game::settings::Page;
        let mut file = file::File::parse("\u{feff}hdr = on\n[picture]\nb = 1\n");
        let first = file.entries().next().unwrap();
        assert_eq!((first.line, first.key, first.value), (1, "hdr", "on"));
        file.set("hdr", "off", Page::Picture);
        assert_eq!(file.text(), "\u{feff}hdr = off\n[picture]\nb = 1\n");
        let mut file = file::File::parse("\u{feff}[picture]\r\na = 1\r\n");
        file.set("b", "2", Page::Picture);
        assert_eq!(file.text(), "\u{feff}[picture]\r\na = 1\r\nb = 2\r\n");
        assert_eq!(file::File::parse("\u{feff}; comment\n").strays().count(), 0);
        assert_eq!(file::File::parse("plain = text\n").text(), "plain = text\n");
    }

    #[test]
    fn texture_distance_and_motion_blur_write_independent_fields() {
        let mut block = [0u8; BLOCK_SIZE];
        let before = block;
        for (key, text, expected) in [
            ("tex_lod_scale_global", "1.5", 1.5),
            ("motion_blur", "off", 0.0),
        ] {
            let def = SETTINGS.iter().find(|s| s.key == key).unwrap();
            let index = parse(def, text).unwrap().unwrap();
            assert_eq!(parse(def, "default"), Some(None));
            // SAFETY: the test block covers the entire settings table.
            unsafe {
                put(block.as_mut_ptr(), def.target, 1.0);
                put(block.as_mut_ptr(), def.target, def.choices[index].value);
                assert_eq!(get(block.as_ptr(), def.target), Some(expected));
            }
        }
        let mut expected = before;
        expected[0x528..0x52c].copy_from_slice(&1.5_f32.to_le_bytes());
        assert_eq!(block, expected);
    }

    #[test]
    fn menu_preserves_unreadable_settings_and_merges_after_recovery() {
        use std::fs;
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("bogdy-ini-{}-{unique}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let path = root.join("settings.ini");
        let def = SETTINGS.iter().find(|s| s.target == Target::FirstPersonFov).unwrap();
        let mut parsed = file::File::parse("");
        for bytes in [b"\xff\xfeh\0d\0r\0".as_slice(), b"h\0d\0r\0", b"; \xe9"] {
            fs::write(&path, bytes).unwrap();
            assert!(save_choice(&path, &mut parsed, def, "85").is_err());
            assert_eq!(fs::read(&path).unwrap(), bytes);
        }

        let actual = "\u{feff}[picture]\r\n; keep this\r\nhdr = on\r\nfirst_person_fov = 80\r\n";
        fs::write(&path, actual).unwrap();
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let lock = fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
            assert!(save_choice(&path, &mut parsed, def, "85").is_err());
            drop(lock);
            assert_eq!(fs::read_to_string(&path).unwrap(), actual);
        }
        save_choice(&path, &mut parsed, def, "85").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), actual.replace("80", "85"));
        assert!(save(&path, Some(actual), "stale").is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), actual.replace("80", "85"));
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        fs::remove_file(&path).unwrap();
        save(&path, None, actual).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), actual);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn ray_reconstruction_changes_live_and_saves_from_picture_menu() {
        let def = SETTINGS.iter().find(|setting| setting.target == Target::RayReconstruction).unwrap();
        let path = std::env::temp_dir().join(format!("bogdy-rr-menu-{}.ini", std::process::id()));
        let contents = "[picture]\nray_reconstruction = off\n";
        let off = parse(def, "off").unwrap();
        let on = parse(def, "on").unwrap();
        *state() = Some(State {
            path: path.clone(),
            file: file::File::parse(contents),
            opts: vec![Opt { def, wanted: off, running: off, queued: None, title: None, env: None, suggested: None }],
            menu: menu::Menu::default(),
            manager: None,
            live: false,
            applied: false,
        });
        ours(def, Some(0.0));

        let press = |action| {
            assert!(input(action, true));
            input(0, false);
        };
        press(TOGGLE);
        // Found and staged; in force once applied.
        menu::go_to(state().as_mut().unwrap(), def.key);
        press(CONFIRM);
        assert!(!bogdy_gpu::rr::asked());
        press(menu::APPLY);
        assert!(bogdy_gpu::rr::asked());
        assert_eq!(state().as_ref().unwrap().opts[0].running, on);
        assert!(std::fs::read_to_string(&path).unwrap().contains("ray_reconstruction = on"));

        press(CONFIRM);
        press(menu::APPLY);
        assert!(!bogdy_gpu::rr::asked());
        assert_eq!(state().as_ref().unwrap().opts[0].running, off);
        assert!(std::fs::read_to_string(&path).unwrap().contains("ray_reconstruction = off"));

        press(TOGGLE);
        *state() = None;
        bogdy_gpu::rr::ask(None);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn neural_rendering_is_off_by_default() {
        let def = SETTINGS.iter().find(|setting| setting.target == Target::NeuralRendering).unwrap();
        assert_eq!(def.key, "neural_rendering");
        assert_eq!(def.target.layer_default(), Some("off"));
        assert_eq!(def.choices[0].text, "off");
        assert_eq!(parse(def, "default"), Some(None));
        assert_eq!(parse(def, "off"), Some(Some(0)));
        assert_eq!(parse(def, "on"), Some(Some(1)));
        assert_eq!(parse(def, "unknown"), None);
    }

    #[test]
    fn neural_rendering_resolution_defaults_to_full() {
        let def = SETTINGS.iter().find(|setting| setting.target == Target::NeuralRenderingScale).unwrap();
        assert_eq!(def.key, "neural_rendering_scale");
        assert_eq!(def.target.layer_default(), Some("100%"));
        assert_eq!(def.choices[0].text, "100%", "left at default, the model works at full size");
        for (text, scale) in [("100%", 1.0), ("75%", 0.75), ("50%", 0.5), ("25%", 0.25)] {
            let pick = parse(def, text).unwrap().expect("one of the choices");
            assert_eq!(def.choices[pick].value, scale);
        }
        assert_eq!(parse(def, "0.75").unwrap(), Some(1), "a number names its choice too");
        assert_eq!(parse(def, "0.25"), Some(Some(3)));
    }
}

#[cfg(test)]
mod picture_mode_tests {
    use bogdy_game::settings::{PICTURE_MODES, SETTINGS, Target};

    use super::{Opt, apply_env_picture_mode, launcher_mode_to_apply, parse, picture_mode_picks};

    fn opts() -> Vec<Opt> {
        SETTINGS
            .iter()
            .map(|def| Opt { def, wanted: None, running: None, queued: None, title: None, env: None, suggested: None })
            .collect()
    }

    fn picked(opts: &[Opt], key: &str) -> Option<&'static str> {
        let o = opts.iter().find(|o| o.def.key == key).expect(key);
        o.wanted.map(|i| o.def.choices[i].text)
    }

    #[test]
    fn should_set_every_option_of_each_mode_and_offer_each_mode_as_a_choice() {
        let def = SETTINGS.iter().find(|s| s.target == Target::PictureMode).expect("picture_mode");
        assert_eq!(def.choices.len(), PICTURE_MODES.len());
        for (i, m) in PICTURE_MODES.iter().enumerate() {
            assert_eq!(def.choices[i].text, m.key);
            assert_eq!(picture_mode_picks(&opts(), i).len(), m.sets.len(), "{}", m.key);
            assert!(matches!(m.console, "series-s" | "series-x"));
        }
    }

    #[test]
    fn should_apply_the_launchers_series_s_mode_over_the_file() {
        let mut opts = opts();
        let res = opts.iter().position(|o| o.def.key == "resolution").unwrap();
        opts[res].wanted = parse(opts[res].def, "2560x1440").unwrap();
        let pm = opts.iter().position(|o| o.def.target == Target::PictureMode).unwrap();
        opts[pm].env = Some(("series-s".to_owned(), 1.0));
        apply_env_picture_mode(&mut opts);
        assert_eq!(picked(&opts, "resolution"), None, "the title's own");
        assert_eq!(picked(&opts, "upscaler"), Some("off"));
        assert_eq!(picked(&opts, "frame_generation"), Some("off"));
    }

    #[test]
    fn should_apply_the_launchers_mode_once_and_leave_the_players_changes_after_it() {
        let series_s = PICTURE_MODES.iter().position(|m| m.key == "series-s").unwrap();
        let native = PICTURE_MODES.iter().position(|m| m.key == "native-1440p").unwrap();
        // New to the file: applied.
        assert_eq!(launcher_mode_to_apply(Some("series-s"), None), Some(series_s));
        assert_eq!(launcher_mode_to_apply(Some("series-s"), Some("default")), Some(series_s));
        assert_eq!(launcher_mode_to_apply(Some("series-s"), Some("series-x")), Some(series_s));
        // Every mode keeps its own name in the file: native-1440p is not series-x.
        assert_eq!(launcher_mode_to_apply(Some("native-1440p"), Some("series-x")), Some(native));
        // The file already has it: the player's rows stay.
        for m in PICTURE_MODES {
            assert_eq!(launcher_mode_to_apply(Some(m.key), Some(m.key)), None, "{}", m.key);
        }
        // No mode from the launcher, or one that is none of ours.
        assert_eq!(launcher_mode_to_apply(None, Some("series-s")), None);
        assert_eq!(launcher_mode_to_apply(Some("nothing"), None), None);
    }

    #[test]
    fn should_leave_an_option_a_variable_fixes() {
        let mut opts = opts();
        let res = opts.iter().position(|o| o.def.key == "resolution").unwrap();
        opts[res].env = Some(("1920x1080".to_owned(), 0.0));
        let mode = PICTURE_MODES.iter().position(|m| m.key == "native-1440p").unwrap();
        assert!(picture_mode_picks(&opts, mode).iter().all(|&(o, _)| o != res));
    }

    #[test]
    fn should_not_default_to_a_render_below_720_lines_at_1080p() {
        let def = SETTINGS.iter().find(|s| s.target == Target::UpscalerScale).expect("upscaler_mode");
        let layer = def.target.layer_default().expect("a layer default");
        let scale = def.choices.iter().find(|c| c.text == layer).expect("a choice").value;
        assert!(1080.0 * scale >= 719.0, "{layer}");
    }
}
