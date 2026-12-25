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
//! the file, and the start script hands it on in `BOGDY_RESOLUTION`.

mod file;
mod menu;
mod source;

pub use source::{SetOutcome, get as setting_get, list_json as settings_list_json, schema_json as settings_schema_json, set as setting_set};

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use bogdy_game::hooks::SettingsManager;
use bogdy_game::settings::{BLOCK_SIZE, Kind, SETTINGS, ScreenEffect, Setting, Switch, Target, Vendor, When, size, size_of};

pub(crate) use menu::{BACK_PADS, BackPads, PAD_BACK, SCRIPT_BACK, input_with_pad_ids};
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
    /// V2.6: what one of the layer's presets (ray-tracing preset, FPS mode,
    /// the night switches) put in at the last apply where the row is at
    /// default: who and the number. Only for the row's text: the row shows
    /// the value that runs, not the title's from before the preset.
    layer: Option<(&'static str, f64)>,
    /// V3.0: what the image preset ([`apply_image_preset`]) puts in while the
    /// row is at default and nothing else fixes it: the preset and the number.
    preset: Option<(&'static str, f64)>,
    /// 3.1.1: the file's value a first install before it wrote, which "Highest
    /// quality" ([`bogdy_game::highest`]) raises for this run while the row stays there.
    over: Pick,
}

impl Opt {
    /// Whether the row stands at the first install's value the preset raises.
    fn over_now(&self) -> bool {
        self.over.is_some() && self.running == self.over && self.env.is_none()
    }

    /// The number the preset runs instead of the file's value, if it does.
    fn raised(&self) -> Option<f64> {
        self.preset.or(self.layer).filter(|_| self.over_now()).map(|p| p.1)
    }

    /// The number this run writes, if any.
    fn written(&self) -> Option<f64> {
        self.env
            .as_ref()
            .map(|e| e.1)
            .or_else(|| self.preset.filter(|_| self.over_now()).map(|p| p.1))
            .or_else(|| self.running.map(|i| self.def.choices[i].value))
            .or_else(|| self.suggested.as_ref().map(|e| e.1))
            .or_else(|| self.preset.map(|p| p.1))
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
            When::Reset if matches!(self.def.target, Target::Upscaler | Target::UpscalerScale) && defer_upscaler_reset() => {
                When::Start(DEFER_UPSCALER_WHY)
            }
            w => w,
        }
    }

    fn text(&self, pick: Pick) -> String {
        match pick {
            None if self.def.target == Target::FirstPersonFov => "Game default".to_owned(),
            Some(_) if pick == self.over && self.raised().is_some() => {
                let (by, v) = self.preset.or(self.layer).expect("raised");
                format!("{by} ({})", self.number(v))
            }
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
            None if let Some((by, v)) = self.preset => format!("{by} ({})", self.number(v)),
            None if let Some((by, v)) = self.layer => format!("{by} ({})", self.number(v)),
            None if let Some(ours) = self.def.target.layer_default() => format!("default ({ours})"),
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

/// Why an upscaler change waits for the next start with [`defer_upscaler_reset`].
const DEFER_UPSCALER_WHY: &str = "upscaler changes deferred by BOGDY_DEFER_UPSCALER_RESET";

/// V3.0 (`BOGDY_DEFER_UPSCALER_RESET`; V3.1: on by default, `0` turns it off): F10 changes of the upscaler
/// and its scale are saved and take effect at the next start instead of at the
/// title's frame reset. A live change of the upscaler could drop a run to ~6 fps
/// until a restart and grew the alias pool from 1.4 to 3.6 GB (vodka-rdna #101/#107;
/// V3.1 T3 turns it on for the VRAM peak; idea and switch from vodka-rdna by
/// lalatarkas, credited in NOTICE.md). Read once.
fn defer_upscaler_reset() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = defer_upscaler_reset_from(std::env::var("BOGDY_DEFER_UPSCALER_RESET").ok().as_deref());
        tracing::info!(on, "settings: BOGDY_DEFER_UPSCALER_RESET (on: upscaler changes in F10 apply at the next start)");
        on
    })
}

fn defer_upscaler_reset_from(value: Option<&str>) -> bool {
    value.is_none_or(|v| !matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"))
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

fn state() -> std::sync::MutexGuard<'static, Option<State>> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// The choice of `s` whose text is `value` (any case) or whose number it
/// is; `Some(None)` for `default`, `None` if it is neither.
fn parse(s: &Setting, value: &str) -> Option<Pick> {
    if value.eq_ignore_ascii_case("default") {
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
/// chain never takes the screen exclusively). The picture modes keep their
/// own names: every one of them is a choice of the row.
fn carried_over<'a>(key: &str, value: &'a str) -> &'a str {
    let is = |names: &[&str]| names.iter().any(|n| value.eq_ignore_ascii_case(n));
    match key {
        "frame_generator" if is(&["mvfg"]) => "fsr",
        "display_mode" if is(&["fullscreen", "exclusive", "borderless-fullscreen", "borderless_fullscreen"]) => "borderless",
        "display_mode" if is(&["window"]) => "windowed",
        _ => value,
    }
}

/// V2.1 keys that changed nothing there either (no reader of them was found).
const RETIRED: [&str; 4] = ["desired_fps", "texture_quality", "graphics_quality_preset", "sharpen_intensity"];

/// V2.8 (AMD only): rows of NVIDIA-only features the engine no longer has.
/// An older file (the launcher's default one wrote `reflex = off`) still
/// loads: these lines are skipped without a warning.
const RETIRED_NVIDIA: [&str; 7] = [
    "reflex",
    "frame_warp",
    "ray_reconstruction",
    "neural_rendering",
    "neural_rendering_scale",
    "dlss_preset",
    "upscaler_sharpener",
];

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

/// BOGDY_PANEL_SCALE accepts either a percentage (120 or 120%) or the
/// equivalent factor (1.2). A bare percentage is unique to this setting.
fn parse_panel_scale_env(text: &str) -> Option<f64> {
    let text = text.trim();
    if let Ok(percent) = text.parse::<f64>()
        && (75.0..=200.0).contains(&percent)
    {
        return Some(percent / 100.0);
    }
    parse_scale_env(text, 0.75, 2.0)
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

/// V3.0 switch (`docs/settings-v3.md`): `BOGDY_SETTINGS_SINGLE_SOURCE`, on
/// unless `0`. On: settings.ini decides every row; only `VICTORY_FORCE_<KEY>`
/// fixes one (this session), and an option's old variable is a suggestion
/// used while the file says default. `0`: V2.8's rule, a row's variable fixes
/// it, for a comparison run.
pub fn single_source() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| single_source_from(std::env::var("BOGDY_SETTINGS_SINGLE_SOURCE").ok().as_deref()))
}

fn single_source_from(value: Option<&str>) -> bool {
    !matches!(value.map(str::trim), Some("0" | "off" | "false" | "no"))
}

/// V3.0: the variable that forces row `key` for one session (`VICTORY_FORCE_HDR`).
pub(crate) fn force_var(key: &str) -> String {
    format!("VICTORY_FORCE_{}", key.to_ascii_uppercase())
}

/// The value forcing text `text` gives for `s` (a choice's text or number);
/// `None` for `default` or a value the row does not take.
fn forced_value(s: &Setting, text: &str) -> Option<(String, f64)> {
    match parse(s, text.trim()) {
        Some(Some(i)) => Some((s.choices[i].text.to_owned(), s.choices[i].value)),
        Some(None) => None,
        // A value between the choices, read as the row's old variable reads it (`120%`, `1.2`).
        None => {
            let var = force_var(s.key);
            if std::env::var(&var).ok().as_deref().map(str::trim) == Some(text.trim()) {
                env_named(s, &var).filter(|(_, v)| *v >= 0.0)
            } else {
                tracing::warn!("settings: {var}={text} is not a value of {}, not forced", s.key);
                None
            }
        }
    }
}

/// The environment's value for `s`, if a variable fixes it: V3.0, only its
/// `VICTORY_FORCE_<KEY>`; with `BOGDY_SETTINGS_SINGLE_SOURCE=0`, its own variable.
fn env(s: &Setting) -> Option<(String, f64)> {
    if single_source() {
        let text = std::env::var(force_var(s.key)).ok().filter(|t| !t.trim().is_empty())?;
        return forced_value(s, &text);
    }
    env_named(s, s.env?)
}

/// V3.0: the row's old variable (an old launcher's or start script's value),
/// used while the file leaves the option at default, never fixing the row.
fn suggested(s: &Setting) -> Option<(String, f64)> {
    if !single_source() {
        return None;
    }
    let var = s.env?;
    std::env::var_os(var)?;
    env_named(s, var)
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
        Target::Field { .. } => text
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|r| (1..=1000).contains(r))
            .map(f64::from),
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
        Target::ScreenEffect(_) | Target::Hdr => {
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
        Target::FirstPersonFov => None,
        Target::DrawScale => parse_scale_env(&text, 0.20, 1.50),
        Target::CrowdDensity | Target::TrafficDensity => parse_scale_env(&text, 0.0, 1.50),
        Target::PanelScale => parse_panel_scale_env(&text),
        // V3.0: the PS5 preset's variable as its reader takes it (1/on/ps5, 0/off;
        // any other text leaves the row to the file, as V2.8's reader did).
        Target::Switch(Switch::PresetPs5) => ps5_env_value(&text),
        // The switch's own reader takes the text; a choice's number where
        // the text is one, else none of them (-1).
        Target::Switch(_) => Some(
            s.choices
                .iter()
                .find(|c| c.text.eq_ignore_ascii_case(text.trim()))
                .map_or(-1.0, |c| c.value),
        ),
        Target::RtPreset | Target::PictureMode | Target::TexturePreset => {
            s.choices.iter().find(|c| c.text.eq_ignore_ascii_case(text.trim())).map(|c| c.value)
        }
        Target::Readout => Some(0.0),
        // A share of the budget, 50 to 95 (`80` or `80%`).
        Target::VramTarget => text.trim().trim_end_matches('%').trim().parse::<f64>().ok().filter(|v| (50.0..=95.0).contains(v)),
    };
    match value {
        Some(v) => Some((text.trim().to_owned(), v)),
        None => {
            tracing::warn!("settings: {var}={text} is not a value this option takes, not used");
            None
        }
    }
}

/// The PS5 row's number for a `BOGDY_PRESET_PS5` text: 1 for `1`/`on`/`ps5`,
/// 0 for `0`/`off`, none for anything else.
fn ps5_env_value(text: &str) -> Option<f64> {
    match text.trim().to_ascii_lowercase().as_str() {
        "1" | "on" | "ps5" => Some(1.0),
        "0" | "off" => Some(0.0),
        _ => None,
    }
}

/// Gives the layer the value of one of its own options that takes effect
/// while the title runs (`None`: its default); nothing for the others.
fn ours(target: Target, value: Option<f64>) {
    match target {
        Target::FrameGeneration => {
            bogdy_gpu::dlssfg::ask(value.unwrap_or(0.0) as u32);
        }
        Target::Upscaler => bogdy_gpu::dlss::ask_upscaler(value.map(|v| v as u32)),
        Target::UpscalerScale => bogdy_gpu::dlss::ask_scale(value),
        Target::Sharpening => bogdy_gpu::sharpen::ask(value.unwrap_or(0.2)),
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
        Target::CrowdDensity => crate::population::set_crowd(value.map(|v| v as f32)),
        Target::TrafficDensity => crate::population::set_traffic(value.map(|v| v as f32)),
        Target::PanelScale => bogdy_gpu::overlay::ask_panel_scale((value.unwrap_or(1.0) * 100.0).round() as u32),
        // The switch's value for its reader (an environment variable still
        // wins there, `bogdy_core::switches::var`).
        Target::Switch(switch) => {
            let text = value.and_then(|v| choice_text(target, v)).or(switch.default_value());
            bogdy_core::switches::set(switch.var(), text);
            match switch {
                // (Tests keep the English texts they compare with.)
                Switch::Language if !cfg!(test) => {
                    // V3.0: the file's language over the variable's (a suggestion).
                    let env = std::env::var(switch.var()).ok();
                    let tag = if single_source() { text.or(env.as_deref()) } else { env.as_deref().or(text) };
                    bogdy_core::i18n::set_language(tag);
                }
                Switch::AntiLag2 | Switch::AntiLag2MaxFps => bogdy_gpu::antilag::changed(),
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
                _ => {}
            }
        }
        // The title's fields go into the block at each apply ([`applying`]);
        // off and lite also refit moving bottom levels every other frame on
        // the host (V2.1's lite; `BOGDY_RT_REFIT_EVERY` wins).
        Target::RtPreset => bogdy_gpu::rt_set_lite(value.is_some_and(|v| v < 1.5)),
        Target::Readout => {}
        // V3.0: live, the card memory target the trims aim at.
        Target::VramTarget => bogdy_gpu::cardmem::ask_vram_target(value.map(|v| v.round() as u64)),
        // A pick sets its rows, each as its own change (`menu::change`).
        Target::TexturePreset => {}
        // What the launch script starts the next run as, and what the status says.
        Target::PictureMode => bogdy_core::switches::set(
            "VICTORY_PICTURE_MODE",
            value.and_then(|v| bogdy_game::settings::PICTURE_MODES.get(v as usize)).map(|m| m.key),
        ),
        Target::Field { .. } | Target::OutputSize { .. } | Target::DrawScale => {}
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
    sets_picks(opts, m.sets)
}

/// V3.0: the options a pick of preset row `def` (the picture mode or the texture
/// preset, [`bogdy_game::settings::preset_sets`]) sets, as [`picture_mode_picks`].
fn preset_picks(opts: &[Opt], def: &Setting, pick: Pick) -> Vec<(usize, Pick)> {
    let Some(i) = pick else { return Vec::new() };
    sets_picks(opts, bogdy_game::settings::preset_sets(def.key, def.choices[i].text))
}

fn sets_picks(opts: &[Opt], sets: &[(&str, &str)]) -> Vec<(usize, Pick)> {
    sets.iter()
        .filter_map(|(key, value)| {
            let o = opts.iter().position(|o| o.def.key == *key)?;
            if opts[o].env.is_some() {
                return None;
            }
            Some((o, parse(opts[o].def, value)?))
        })
        .collect()
}

/// The card's maker the rows are offered for, as the menu sorts its rows.
fn start_gpu() -> Vendor {
    if bogdy_gpu::vendor::is_amd() {
        Vendor::Amd
    } else {
        Vendor::Any
    }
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

/// The ray-tracing preset's values into `block` (off or lite; nothing at full). `host_off`: host ray
/// tracing was asked off on a card whose full off hangs (`bogdy_gpu::rt_off_overruled`), so the
/// preset is off whatever its row says.
///
/// # Safety
/// `block` must be a writable settings block of [`BLOCK_SIZE`] bytes.
unsafe fn apply_rt_preset(block: *mut u8, opts: &mut [Opt], host_off: bool) -> Option<f64> {
    let preset = opts.iter().find(|o| o.def.target == Target::RtPreset).and_then(Opt::written);
    let preset = if host_off {
        // Its host half too (as `ours` sets for the row): whatever the row says.
        bogdy_gpu::rt_set_lite(true);
        0.0
    } else {
        preset?
    };
    if preset >= 1.5 {
        return None;
    }
    for (key, off, lite) in RT_PRESET_FIELDS {
        if let Some(o) = opts.iter_mut().find(|o| o.def.key == key && o.written().is_none()) {
            let v = if preset < 0.5 { off } else { lite };
            // SAFETY: a field of the table, within the caller's block.
            unsafe { put(block, o.def.target, v) };
            o.layer = Some(("ray-tracing preset", v));
        }
    }
    Some(preset)
}

/// FPS mode's options (`bogdy_game::settings::FPS_MODES`) into `block`,
/// each where the file leaves it at default; the strength, if one is on.
///
/// # Safety
/// `block` must be a writable settings block of [`BLOCK_SIZE`] bytes.
unsafe fn apply_fps_mode(block: *mut u8, opts: &mut [Opt]) -> Option<&'static bogdy_game::settings::FpsPreset> {
    let mode = bogdy_core::switches::var("BOGDY_FPS_MODE");
    let preset = bogdy_game::settings::fps_preset(mode.as_deref())?;
    for &(key, value) in preset.sets {
        if let Some(o) = opts.iter_mut().find(|o| o.def.key == key && o.written().is_none()) {
            // SAFETY: a field of the table, within the caller's block.
            unsafe { put(block, o.def.target, value) };
            o.layer = Some(("FPS mode", value));
        }
    }
    Some(preset)
}

/// V2.8, AMD only, opt-in: the PS5 preset (quality), [`bogdy_game::preset_ps5`].
/// Whether it is asked for: `BOGDY_PRESET_PS5` (the process environment) over
/// the file's hidden `bogdy_preset` row (handed over by [`ours`]).
fn preset_ps5_asked() -> bool {
    use bogdy_game::preset_ps5::{PRESET_PS5_VAR, preset_ps5_asked};
    let ini = bogdy_core::switches::from_settings(PRESET_PS5_VAR);
    if single_source() {
        // V3.0: the row's value as the settings hand it over (forced, the file's,
        // or the old variable's while the file says default), the variable only
        // where the settings gave nothing yet.
        return match ini {
            Some(value) => preset_ps5_asked(None, Some(&value)),
            None => preset_ps5_asked(std::env::var(PRESET_PS5_VAR).ok().as_deref(), None),
        };
    }
    // V2.8's rule, with T3's addition: the launcher's silence is its off ([`ps5_launcher_says_off`]).
    let env = if ps5_launcher_says_off() { Some("0".to_owned()) } else { std::env::var(PRESET_PS5_VAR).ok() };
    preset_ps5_asked(env.as_deref(), ini.as_deref())
}

/// Whether the PS5 preset is asked for (the variable over the file's row), or
/// "Highest quality", which raises the same fields: for what is sized at start
/// from it (`apps/bogdy` hooks' render pool floor).
pub fn preset_ps5_wanted() -> bool {
    preset_ps5_asked() || state().as_ref().and_then(|s| highest_step(&s.opts)).is_some_and(|s| s.picture)
}

/// Said once, at the first apply, when the PS5 preset is asked for: not this
/// card's (left alone), or the card memory guard (below about 12 GB the
/// preset still applies, since it was asked for, with a warning).
fn preset_ps5_said(amd: bool) {
    use bogdy_game::preset_ps5::{PRESET_PS5_MIN_VRAM, vram_enough};
    if !amd {
        tracing::info!("preset_ps5: pedido pero la tarjeta no es AMD; no se aplica (solo AMD)");
        return;
    }
    let dedicated = bogdy_gpu::vendor::device_vram();
    if !vram_enough(dedicated) {
        tracing::warn!(
            "preset_ps5: la tarjeta tiene {} de VRAM dedicada (recomendado {} MiB o mas); se aplica igual porque se pidio, puede faltar memoria y bajar FPS",
            dedicated.map_or_else(|| "una cantidad desconocida".to_owned(), |b| format!("{} MiB", b >> 20)),
            PRESET_PS5_MIN_VRAM >> 20
        );
    }
}

/// The PS5 preset's fields into `block`, last, over the ray-tracing preset,
/// FPS mode and the night switch: raise-only, each where the file leaves the
/// field at default; FPS mode's fields while it is on and the ray-traced
/// fields below the full ray-tracing preset are left alone. The fields
/// raised, for the log. Nothing unless `on` (AMD and asked for) or with 3.1.1's
/// "Highest quality" (`highest`: this card's step, [`bogdy_game::highest`]).
///
/// # Safety
/// `block` must be a writable settings block of [`BLOCK_SIZE`] bytes.
unsafe fn apply_preset_ps5(
    block: *mut u8,
    opts: &mut [Opt],
    on: bool,
    highest: Option<&bogdy_game::highest::Step>,
    rt_preset: Option<f64>,
    fps: Option<&bogdy_game::settings::FpsPreset>,
) -> Vec<String> {
    use bogdy_game::highest::{HIGHEST, fields, highest_value};
    use bogdy_game::preset_ps5::ps5_value;
    let mut raised = Vec::new();
    if !on && highest.is_none() {
        return raised;
    }
    for key in fields() {
        // The file, the launcher or the player's F10 pick decides a written row; not what an
        // older first install wrote, for "Highest quality" (`Opt::over`).
        let Some(o) = opts.iter_mut().find(|o| o.def.key == key) else { continue };
        let first_install = highest.is_some() && o.over_now();
        if o.written().is_some() && !first_install {
            continue;
        }
        // SAFETY: a field of the table, within the caller's block.
        let Some(current) = (unsafe { get(block, o.def.target) }) else { continue };
        let ps5 = if on && !first_install { ps5_value(key, current, rt_preset, fps) } else { None };
        let new = ps5.map(|v| ("PS5 preset", v)).or_else(|| highest_value(highest?, key, current, rt_preset, fps).map(|v| (HIGHEST, v)));
        if let Some((by, v)) = new {
            // SAFETY: as above.
            unsafe { put(block, o.def.target, v) };
            o.layer = Some((by, v));
            raised.push(format!("{key}={}->{}", o.number(current), o.number(v)));
        }
    }
    raised
}

/// V2.6, AMD only: the night switch ([`bogdy_game::settings::AMD_NIGHT_VAR`])
/// over what the ray-tracing preset and FPS mode wrote, each field where the
/// file leaves it at default. The fields raised, for the log.
///
/// # Safety
/// `block` must be a writable settings block of [`BLOCK_SIZE`] bytes.
unsafe fn apply_amd_night(block: *mut u8, opts: &mut [Opt], amd: bool, rt_preset: Option<f64>, first: bool) -> Vec<String> {
    use bogdy_game::settings::{AMD_NIGHT_SETS, AMD_NIGHT_VAR, NIGHT_LIGHT_FLOOR, amd_night, amd_night_value};
    let mut raised = Vec::new();
    if !amd {
        return raised;
    }
    let Some(mode) = amd_night(bogdy_core::switches::var(AMD_NIGHT_VAR).as_deref()) else {
        return raised;
    };
    let mut told: Vec<&str> = Vec::new();
    for key in NIGHT_LIGHT_FLOOR.iter().map(|&(k, _)| k).chain(AMD_NIGHT_SETS.iter().map(|&(k, _)| k)) {
        let Some(o) = opts.iter_mut().find(|o| o.def.key == key) else { continue };
        if let Some(kept) = o.written() {
            // The file or the launcher (for example the RX 9000 shadow
            // switch of the launcher 2.0.0) decides this row: left alone,
            // and said once where the night would have changed it.
            if first && !told.contains(&key) && amd_night_value(mode, key, kept, rt_preset).is_some() {
                told.push(key);
                tracing::info!("amd_night: {key} se queda en {} (fichero o launcher)", o.number(kept));
            }
            continue;
        }
        // SAFETY: a field of the table, within the caller's block.
        let Some(current) = (unsafe { get(block, o.def.target) }) else { continue };
        if let Some(v) = amd_night_value(mode, key, current, rt_preset) {
            // SAFETY: as above.
            unsafe { put(block, o.def.target, v) };
            o.layer = Some(("AMD night", v));
            raised.push(format!("{key}={v}"));
        }
    }
    raised
}

/// The title's field at `at` that the log line of [`values_in_force`] names
/// `rq` (its key is one of the names the V2.6 contract keeps out of code
/// lines; only read here, never written).
const RQ_FIELD_AT: usize = 0x4c4;

/// V2.6, AMD only, for the log at the first apply: the shadow rows, the
/// ray-tracing fields, and the `rq`, `gi` and `bvh` qualities, each as the
/// title had it and as it is now in `block` (after the presets).
///
/// # Safety
/// `block` must be a readable settings block of [`BLOCK_SIZE`] bytes.
unsafe fn values_in_force(block: *mut u8, opts: &[Opt]) -> String {
    let mut rows: Vec<(&str, &Opt)> = Vec::new();
    let by_key = |key: &str| opts.iter().find(|o| o.def.key == key);
    for &key in bogdy_game::settings::AMD_SHADOW_ROWS {
        rows.extend(by_key(key).map(|o| (key, o)));
    }
    for (key, _, _) in RT_PRESET_FIELDS {
        rows.extend(by_key(key).map(|o| (if key == "bvh_quality" { "bvh" } else { key }, o)));
    }
    rows.extend(by_key("directional_screen_space_shadow_quality").map(|o| ("directional_screen_space_shadow_quality", o)));
    rows.extend(by_key("global_illumination_quality").map(|o| ("gi", o)));
    rows.extend(opts.iter().find(|o| matches!(o.def.target, Target::Field { at, .. } if at == RQ_FIELD_AT)).map(|o| ("rq", o)));
    rows.iter()
        .map(|&(name, o)| {
            let was = o.title.map_or_else(|| "?".to_owned(), |v| o.number(v));
            // SAFETY: a field of the table, within the caller's block.
            let now = unsafe { get(block, o.def.target) }.map_or_else(|| "?".to_owned(), |v| o.number(v));
            format!("{name}={was}->{now}")
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A whole line the layer says in English, in the menus' language.
fn in_language(said: String) -> String {
    ["status.display_borderless", "status.display_windowed", "status.texture_drop_inactive"]
        .into_iter()
        .find(|key| bogdy_core::i18n::lookup_exact("en", key) == Some(said.as_str()))
        .map_or(said, |key| bogdy_core::i18n::text(key).to_owned())
}

/// How one of the layer's own options stands, where it can say: a line
/// for the menu, empty with nothing to say.
fn ours_status(target: Target) -> String {
    match target {
        Target::FrameGeneration => bogdy_gpu::dlssfg::status(),
        Target::Upscaler | Target::UpscalerScale => bogdy_gpu::dlss::status(),
        Target::Sharpening => bogdy_gpu::sharpen::status(),
        Target::FrameGenerator => bogdy_gpu::dlssfg::status(),
        Target::TextureDetail => in_language(bogdy_gpu::cardmem::texture_drop_status()),
        Target::DisplayMode => in_language(bogdy_gpu::display_mode_status()),
        Target::Hdr => bogdy_gpu::hdr::status(),
        Target::CrowdDensity => crate::population::crowd_status(),
        Target::TrafficDensity => crate::population::traffic_status(),
        Target::Switch(Switch::AntiLag2) => bogdy_gpu::antilag::status(),
        Target::Switch(Switch::FsrVersion) => {
            bogdy_gpu::fsr::version().map_or_else(String::new, |v| bogdy_core::i18n::format("status.fsr_running", &[&v]))
        }
        Target::Switch(Switch::Exposure) => bogdy_gpu::exposure_status(),
        Target::Switch(Switch::DiscordPresence) => crate::discord::status(),
        Target::Switch(Switch::PadButton(n)) => {
            use crate::modules::gameinput::padmap::{self, Origin};
            let (to, origin) = padmap::now(usize::from(n));
            match origin {
                Origin::Off => bogdy_core::i18n::text("status.pad_remap_off").to_owned(),
                Origin::Environment => bogdy_core::i18n::format("status.pad_gives_env", &[&bogdy_game::settings::PAD_BUTTON_NAMES[to]]),
                _ if to != usize::from(n) => bogdy_core::i18n::format("status.pad_gives", &[&bogdy_game::settings::PAD_BUTTON_NAMES[to]]),
                _ => String::new(),
            }
        }
        Target::RtPreset => bogdy_core::i18n::format("status.rt_refit", &[&bogdy_gpu::rt_refit_every()]),
        // V2.6 (#87): the row's description is V2.5.0's (kept by the contract's golden table); what is new is said here.
        Target::Switch(Switch::SkipIntro) => bogdy_core::i18n::text("status.skip_intro_off_keeps_intro").to_owned(),
        Target::Switch(_) | Target::Readout | Target::TexturePreset => String::new(),
        Target::VramTarget => bogdy_gpu::cardmem::vram_target_status(),
        Target::PictureMode => picture_status(),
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

/// `key = value` saved over the file as it is on disk now. V3.0 (audit A,
/// minor): tried [`SAVE_TRIES`] times, each over the file as read again, a
/// short wait between ([`SAVE_WAIT_MS`]): an antivirus scan, an editor or
/// the launcher holding the file a moment, or a write in between, cost a
/// retry and not the player's choice.
fn save_line(
    path: &Path,
    file: &mut file::File,
    key: &str,
    value: &str,
    page: bogdy_game::settings::Page,
) -> std::io::Result<()> {
    let pending = with_retries(SAVE_TRIES, |wait| std::thread::sleep(std::time::Duration::from_millis(wait)), || {
        let previous = read_settings(path)?;
        let mut pending = match &previous {
            Some(text) => file::File::parse(text),
            None => file::File::parse(&file.text()),
        };
        pending.set(key, value, page);
        save(path, previous.as_deref(), &pending.text())?;
        Ok(pending)
    })?;
    *file = pending;
    Ok(())
}

/// How many times [`save_line`] tries.
const SAVE_TRIES: u32 = 3;
/// [`save_line`]'s waits: this, then twice this.
const SAVE_WAIT_MS: u64 = 40;

/// `attempt` up to `tries` times until it succeeds, `wait` given the pause
/// before each retry (in ms, growing); the last error if none did. A retry
/// is said in the log.
fn with_retries<T>(tries: u32, mut wait: impl FnMut(u64), mut attempt: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    let mut n = 1;
    loop {
        match attempt() {
            Ok(v) => return Ok(v),
            Err(e) if n < tries => {
                let ms = SAVE_WAIT_MS * u64::from(n);
                tracing::warn!(error = %e, try_ = n, "settings: settings.ini not saved, trying again in {ms} ms");
                wait(ms);
                n += 1;
            }
            Err(e) => return Err(e),
        }
    }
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
    // Audit A: as PLAY (`load`), so a switch row (the static samplers' bias)
    // resolves the same in both and the cache's identity matches.
    claim_switches();
    for o in options(path, &file) {
        // V3.0: the image preset's screen effects come in through `written`, and the
        // static samplers' fixed bias is in every root signature PREPARE builds.
        if matches!(o.def.target, Target::ScreenEffect(_) | Target::Switch(Switch::MipBiasStatic)) {
            ours(o.def.target, o.written());
        }
    }
}

/// Reads the settings file at `path`, writing it with its defaults first
/// if there is none, and says in the log what it changes. Call before the
/// title runs.
pub fn load(path: PathBuf) {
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
    claim_switches();
    let opts = options(&path, &file);
    say_priority(&opts);
    for o in &opts {
        ours(o.def.target, o.written());
        if o.def.key == "frame_rate" {
            bogdy_gpu::frame::configure_fps(o.written().map(|v| v.round() as u32));
        }
    }
    install(path.clone(), file, opts);
    // V3.0: the schema and the values in force beside the file, and its watcher.
    if !cfg!(test) {
        source::start(&path);
    }
}

/// [`own_switches`] under the one-source rule: PLAY (`load`) and PREPARE
/// (`prepare_screen_effects`) both, so a switch resolves the same in each.
fn claim_switches() {
    if single_source() {
        own_switches();
    }
}

/// V3.0: the switches of the table, and the picture mode's, are the file's to
/// decide (`bogdy_core::switches::own`): their variables become suggestions.
fn own_switches() {
    for s in SETTINGS {
        if let Target::Switch(switch) = s.target {
            bogdy_core::switches::own(switch.var());
        }
    }
    bogdy_core::switches::own("VICTORY_PICTURE_MODE");
}

/// One line for the log: the rule in force, and the variables it saw.
fn say_priority(opts: &[Opt]) {
    if !single_source() {
        println!("settings       V2.8 rule (BOGDY_SETTINGS_SINGLE_SOURCE=0): an option's variable fixes its row");
        return;
    }
    let forced: Vec<String> = opts.iter().filter_map(|o| o.env.as_ref().map(|(t, _)| format!("{}={t}", force_var(o.def.key)))).collect();
    let suggested: Vec<String> = opts
        .iter()
        .filter(|o| o.wanted.is_none() && !o.def.read_only())
        .filter_map(|o| o.suggested.as_ref().map(|(t, _)| format!("{}={t}", o.def.env.unwrap_or_default())))
        .collect();
    println!(
        "settings       one source (settings.ini decides; BOGDY_SETTINGS_SINGLE_SOURCE=1): forced this session: {}; old variables used as defaults: {}",
        if forced.is_empty() { "none".to_owned() } else { forced.join(", ") },
        if suggested.is_empty() { "none".to_owned() } else { suggested.join(", ") },
    );
}

/// The last valid file choice wins, with environment overrides taking
/// precedence through `Opt::written` on both startup paths.
fn options(path: &Path, file: &file::File) -> Vec<Opt> {
    let mut opts: Vec<Opt> = SETTINGS
        .iter()
        .map(|def| Opt {
            def,
            wanted: None,
            running: None,
            queued: None,
            title: None,
            env: env(def),
            suggested: suggested(def),
            layer: None,
            preset: None,
            over: None,
        })
        .collect();
    // V3.0 (T3): the launcher's PS5 switch off (it sends nothing) is off over the file.
    // Only under V2.8's rule (BOGDY_SETTINGS_SINGLE_SOURCE=0): with one source
    // (T5) launcher 2.2 writes the row into settings.ini and sends no
    // BOGDY_PRESET_PS5, so its silence is not an off there.
    if let Some(o) = opts.iter_mut().find(|o| o.def.target == Target::Switch(Switch::PresetPs5)) {
        unfix_launcher_ps5(o, !single_source() && ps5_launcher_says_off());
    }
    for line in file.strays() {
        tracing::warn!(
            "settings: {} line {line}: not a `key = value` line, ignored",
            path.display()
        );
    }
    for e in file.entries() {
        let Some(o) = opts.iter_mut().find(|o| o.def.key == e.key) else {
            if RETIRED.contains(&e.key)
                || RETIRED_NVIDIA.contains(&e.key)
                || e.key.starts_with("mouse_")
                || e.key == bogdy_game::settings::RESOLUTION_PICKED_KEY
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
    // V3.0: no launcher start values (VICTORY_F10_START, BOGDY_FRAME_GENERATOR_START,
    // BOGDY_*_DEFAULT) and no picture-mode or ray-tracing locks: the file decides.
    for o in &mut opts {
        o.running = o.wanted;
    }
    let step = highest_step(&opts);
    let said = apply_image_preset(&mut opts, step.as_ref(), file.has_comment(bogdy_game::highest::FIRST_FILE_MARK));
    if !said.is_empty() {
        println!("settings       {said}");
    }
    opts
}

/// The image preset this run has.
fn asked_image_preset(opts: &[Opt]) -> Option<&'static bogdy_game::settings::ImagePreset> {
    bogdy_game::settings::image_preset(opts.iter().find(|o| o.def.target == Target::Switch(Switch::ImagePreset)).and_then(Opt::written))
}

/// 3.1.1: how far this card goes with "Highest quality"; `None` when it is not
/// asked for or the card is not AMD's.
fn highest_step(opts: &[Opt]) -> Option<bogdy_game::highest::Step> {
    asked_image_preset(opts).filter(|p| p.key == bogdy_game::highest::HIGHEST)?;
    let card = bogdy_gpu::vendor::card().filter(|c| c.vendor == bogdy_gpu::vendor::AMD)?;
    Some(bogdy_game::highest::step_of(&card.name, card.memory))
}

/// V3.0: the image preset's rows (`bogdy_game::settings::IMAGE_PRESETS`) as
/// this run's values where the row is at default and nothing fixes it (the
/// environment, the launcher's suggestion, the player's pick). The log line,
/// empty without a preset.
///
/// `step`: how far the card goes with "Highest quality" (`None`: not asked for,
/// or not an AMD card). `ours_first`: the file is 3.1.1's own first one, where a
/// row below the preset is the player's pick; in an older file the rows V3.1.0's
/// first install wrote are raised ([`bogdy_game::highest::V310_WROTE`]).
fn apply_image_preset(opts: &mut [Opt], step: Option<&bogdy_game::highest::Step>, ours_first: bool) -> String {
    use bogdy_game::highest::{HIGHEST, V310_WROTE};
    let Some(preset) = asked_image_preset(opts) else { return String::new() };
    if preset.key == HIGHEST {
        let Some(step) = step else { return format!("image preset {HIGHEST}: not an AMD card, nothing raised") };
        if step.picture && !ours_first {
            for &(key, text) in V310_WROTE.iter().filter(|(key, _)| *key != "upscaler_mode" || step.upscaler) {
                let Some(o) = opts.iter_mut().find(|o| o.def.key == key) else { continue };
                o.over = o.running.filter(|&i| o.def.choices[i].text == text);
            }
        }
    }
    let (mut put, mut kept) = (Vec::new(), Vec::new());
    for &(key, text) in preset.sets {
        let Some(o) = opts.iter_mut().find(|o| o.def.key == key) else { continue };
        let Some(c) = o.def.choices.iter().find(|c| c.text == text) else { continue };
        if step.is_some_and(|s| match key {
            "upscaler_mode" => !s.upscaler,
            _ => !s.memory,
        }) {
            continue;
        }
        if o.env.is_some() || (o.running.is_some() && !o.over_now()) || o.suggested.is_some() {
            kept.push(key);
            continue;
        }
        o.preset = Some((preset.key, c.value));
        put.push(format!("{key}={text}"));
    }
    let of_card = step.map_or_else(String::new, |s| {
        format!(
            "; card step '{}'{}{}",
            s.name,
            if s.picture { ", the title's own fields at its first settings apply" } else { ": nothing more than V3.1.0" },
            if s.played { "" } else { " (an estimate: not tried on such a card)" }
        )
    });
    format!(
        "image preset {} (image_preset / {}): {}{}{of_card}",
        preset.key,
        bogdy_game::settings::IMAGE_PRESET_VAR,
        if put.is_empty() { "nothing (every row is set)".to_owned() } else { put.join(", ") },
        if kept.is_empty() { String::new() } else { format!("; yours kept: {}", kept.join(", ")) }
    )
}

/// V3.0 ([`bogdy_game::preset_ps5::launcher_says_off`]): this start's
/// launcher said off by sending nothing.
fn ps5_launcher_says_off() -> bool {
    use bogdy_game::preset_ps5::{LAUNCHER_SWITCHES_VAR, PRESET_PS5_STRICT_VAR, PRESET_PS5_VAR, launcher_says_off};
    launcher_says_off(
        std::env::var(PRESET_PS5_VAR).ok().as_deref(),
        std::env::var(LAUNCHER_SWITCHES_VAR).ok().as_deref(),
        std::env::var(PRESET_PS5_STRICT_VAR).ok().as_deref(),
    )
}

/// The PS5 row fixed at off for this run when the launcher said off by its
/// silence (`off`): F10 shows it locked, as for a variable.
fn unfix_launcher_ps5(o: &mut Opt, off: bool) {
    if !off || o.env.is_some() {
        return;
    }
    let file = o.wanted.map(|i| o.def.choices[i].text);
    o.env = Some(("off (launcher)".to_owned(), 0.0));
    tracing::info!(
        "preset_ps5: el launcher lo tiene apagado (no manda BOGDY_PRESET_PS5): apagado en esta partida{}",
        if file == Some(bogdy_game::preset_ps5::PRESET_PS5_VALUE) { "; se ignora bogdy_preset = ps5 del settings.ini" } else { "" }
    );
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
            o.env.as_ref().map(|(t, _)| {
                let var = if single_source() { force_var(o.def.key) } else { o.def.env.unwrap_or_default().to_owned() };
                format!("{}={t} ({var})", o.def.key)
            })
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
        let given = match (&o.env, o.wanted, &o.suggested) {
            (Some((_, v)), _, _) => format!("{} forced ({})", o.number(*v), if single_source() { force_var(o.def.key) } else { o.def.env.unwrap_or_default().to_owned() }),
            (None, Some(i), _) => format!("{} from this file", o.def.choices[i].text),
            (None, None, Some((_, v))) => format!("{} from {} (the file says default)", o.number(*v), o.def.env.unwrap_or_default()),
            (None, None, None) => "the title's own, its saved setting".to_owned(),
        };
        println!("resolution     the title's output size this run: {given}");
    }
    *state() = Some(State {
        path,
        file,
        opts,
        menu: menu::Menu::default(),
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
    // Forced, else the file's at the start, else (V3.0) the start script's while the file says default.
    o.written().map(size_of)
}

/// The rows that matter in the report of a lost card, as this run has them:
/// `upscaler=fsr frame_generation=2x ...`. `None` if another thread holds the
/// settings: a report waits for no lock.
pub(crate) fn in_force() -> Option<String> {
    const ROWS: [&str; 9] = [
        "resolution",
        "upscaler",
        "upscaler_mode",
        "frame_generation",
        "frame_generator",
        "fsr_hudless",
        "host_ray_tracing",
        "texture_detail",
        "picture_mode",
    ];
    let guard = match STATE.try_lock() {
        Ok(guard) => guard,
        Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => return None,
    };
    let s = guard.as_ref()?;
    let rows = ROWS.iter().filter_map(|key| s.opts.iter().find(|o| o.def.key == *key));
    Some(rows.map(|o| format!("{}={}", o.def.key, o.written().map_or_else(|| "default".to_owned(), |v| o.number(v)))).collect::<Vec<_>>().join(" "))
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
            | Target::Upscaler
            | Target::Sharpening
            | Target::FrameGeneration
            | Target::FrameGenerator
            | Target::TextureDetail
            | Target::FirstPerson
            | Target::FirstPersonFov
            | Target::ScreenEffect(_)
            | Target::DisplayMode
            | Target::Hdr
            | Target::DrawScale
            | Target::CrowdDensity
            | Target::TrafficDensity
            | Target::PanelScale
            | Target::Switch(_)
            | Target::RtPreset
            | Target::PictureMode
            | Target::Readout
            | Target::VramTarget
            | Target::TexturePreset => None,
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
            | Target::Upscaler
            | Target::Sharpening
            | Target::FrameGeneration
            | Target::FrameGenerator
            | Target::TextureDetail
            | Target::FirstPerson
            | Target::FirstPersonFov
            | Target::ScreenEffect(_)
            | Target::DisplayMode
            | Target::Hdr
            | Target::DrawScale
            | Target::CrowdDensity
            | Target::TrafficDensity
            | Target::PanelScale
            | Target::Switch(_)
            | Target::RtPreset
            | Target::PictureMode
            | Target::Readout
            | Target::VramTarget
            | Target::TexturePreset => {}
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

/// Scales un-overridden draw-distance fields (`lod_scale`, `grass_lod`,
/// and inverse `small_cull_threshold` for `< 1.0`) from their captured base `o.title`,
/// or restores `o.title` when `scale` is `None`.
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
        let val = match scale {
            None => base,
            Some(s) => match o.def.key {
                "lod_scale" => {
                    if base > 0.0 {
                        (base * s).clamp(0.15, 4.0)
                    } else {
                        base
                    }
                }
                "grass_lod" => {
                    if base > 0.0 {
                        (base * s).clamp(0.10, 4.0)
                    } else {
                        base
                    }
                }
                "small_cull_threshold" => {
                    if s < 1.0 {
                        if base > 0.0 {
                            (base / s).min(4.0)
                        } else {
                            ((1.0 - s) * 2.5).clamp(0.0, 4.0)
                        }
                    } else {
                        base
                    }
                }
                _ => base,
            },
        };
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
                if o.def.env == Some("BOGDY_FRAME_RATE") && o.env.is_some() && was != v {
                    println!(
                        "frame rate     the title's settings held a cap of {was} frames a second: made {v} (BOGDY_FRAME_RATE)"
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
    // What the presets below put in is found again at every apply.
    for o in &mut s.opts {
        o.layer = None;
    }
    // SAFETY: as above.
    let rt_preset = unsafe { apply_rt_preset(block, &mut s.opts, bogdy_gpu::rt_off_overruled()) };
    if let Some(preset) = rt_preset
        && first
    {
        ours.push(format!("ray_tracing {}", if preset < 0.5 { "off" } else { "lite" }));
    }
    // SAFETY: as above.
    let fps = unsafe { apply_fps_mode(block, &mut s.opts) };
    if let Some(p) = fps
        && first
    {
        ours.push(format!("fps_mode people {}% cars {}%", (p.people * 100.0).round(), (p.cars * 100.0).round()));
    }
    let amd = start_gpu() == Vendor::Amd;
    // SAFETY: as above. After the two presets, which it lifts (AMD only).
    let night = unsafe { apply_amd_night(block, &mut s.opts, amd, rt_preset, first) };
    if first && !night.is_empty() {
        ours.push(format!("amd_night {}", night.join(" ")));
    }
    // V2.8: the PS5 preset, last (AMD only, raise-only; bogdy_game::preset_ps5 has the order).
    let ps5_asked = preset_ps5_asked();
    if first && ps5_asked {
        preset_ps5_said(amd);
    }
    let highest = highest_step(&s.opts);
    // SAFETY: as above. After the presets and the night switch, which it lifts.
    let ps5 = unsafe { apply_preset_ps5(block, &mut s.opts, amd && ps5_asked, highest.as_ref(), rt_preset, fps) };
    if first && let Some(step) = &highest {
        let line = match ps5.is_empty() {
            false => ps5.join(" "),
            true if fps.is_some() => "nothing while FPS mode is on".to_owned(),
            true => "nothing (every field is there already)".to_owned(),
        };
        tracing::info!(step = step.name, played = step.played, "image preset highest: fields raised: {line}");
        if !(amd && ps5_asked) && !ps5.is_empty() {
            ours.push(format!("highest {}", ps5.join(" ")));
        }
    }
    if first && amd && ps5_asked {
        tracing::info!(
            "preset_ps5: ACTIVO (calidad, solo sube); campos subidos: {}",
            if ps5.is_empty() { "ninguno (ya estaban igual o por encima)".to_owned() } else { ps5.join(" ") }
        );
        if !ps5.is_empty() {
            ours.push(format!("preset_ps5 {}", ps5.join(" ")));
        }
    }
    if first && amd {
        // SAFETY: the caller's block, after every preset.
        let line = unsafe { values_in_force(block, &s.opts) };
        tracing::info!("settings in force at the first apply (title->now): {line}");
    }
    // SAFETY: the caller's block, writable.
    unsafe { ui_layout(block, first) };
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
    // SAFETY: the manager's vtable and its set slot (the table); the set
    // reads the copy (frame_settings_copy into its pending block) and does
    // not keep it.
    let changed = unsafe {
        let vtable = *(manager as *const usize);
        let set: extern "system" fn(usize, usize) -> u8 =
            std::mem::transmute(*((vtable + m.set_slot) as *const usize));
        set(manager, block as usize)
    };
    #[cfg(feature = "diagnostics")]
    count::given(changed & 1 != 0);
    println!(
        "settings       given at once to the title's settings manager ({}): {}{}",
        thread(),
        given.join(", "),
        if changed & 1 != 0 {
            ""
        } else {
            "; it took no change"
        }
    );
    drop(copy);
}

/// The calling thread, for the log.
fn thread() -> String {
    // SAFETY: a plain query.
    let id = unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() };
    format!("thread {id}")
}
#[cfg(test)]
mod tests {
    #[test]
    fn should_defer_upscaler_changes_unless_the_switch_is_off() {
        assert!(super::defer_upscaler_reset_from(None), "on by default (V3.1 T3)");
        assert!(!super::defer_upscaler_reset_from(Some("0")));
        assert!(!super::defer_upscaler_reset_from(Some(" OFF ")));
        assert!(super::defer_upscaler_reset_from(Some("")));
        assert!(super::defer_upscaler_reset_from(Some(" 1 ")));
        assert!(super::defer_upscaler_reset_from(Some("ON")));
    }

    use super::*;

    /// Audit A: PREPARE and PLAY claim the switch rows alike, or a variable wins in one and the
    /// file in the other (`BOGDY_MIP_BIAS_STATIC`) and the whole pipeline cache is lost.
    #[test]
    fn should_claim_the_switch_rows_in_prepare_as_in_play() {
        let src = include_str!("settings.rs");
        let body = |name: &str| {
            let at = src.find(&format!("fn {name}(")).unwrap();
            &src[at..at + src[at..].find("\n}").unwrap()]
        };
        assert!(body("prepare_screen_effects").contains("claim_switches();"));
        assert!(body("load").contains("claim_switches();"));
        assert!(body("claim_switches").contains("own_switches();"));
    }

    #[test]
    fn should_retry_a_failed_save_three_times_with_growing_waits() {
        let busy = || std::io::Error::other("sharing violation");
        let mut waits = Vec::new();
        let mut calls = 0;
        let r = with_retries(SAVE_TRIES, |ms| waits.push(ms), || {
            calls += 1;
            if calls < 3 { Err(busy()) } else { Ok(calls) }
        });
        assert_eq!(r.unwrap(), 3, "the third try saves");
        assert_eq!(waits, [SAVE_WAIT_MS, 2 * SAVE_WAIT_MS]);
        let mut calls = 0;
        let r: std::io::Result<()> = with_retries(SAVE_TRIES, |_| {}, || {
            calls += 1;
            Err(busy())
        });
        assert!(r.is_err());
        assert_eq!(calls, 3, "never more than three");
        let mut calls = 0;
        with_retries(SAVE_TRIES, |_| panic!("no wait"), || {
            calls += 1;
            Ok(())
        })
        .unwrap();
        assert_eq!(calls, 1);
    }

    #[test]
    fn should_read_the_single_source_switch() {
        assert!(single_source_from(None));
        assert!(single_source_from(Some("1")));
        assert!(!single_source_from(Some("0")));
        assert!(!single_source_from(Some(" off ")));
        assert_eq!(force_var("hdr"), "VICTORY_FORCE_HDR");
        assert_eq!(force_var("bogdy_preset"), concat!("VICTORY_FORCE_", "BOGDY", "_PRESET"), "(split: not a switch name for CHECK_SWITCHES)");
    }

    #[test]
    fn should_force_only_a_value_of_the_row() {
        let row = |key: &str| SETTINGS.iter().find(|s| s.key == key).unwrap();
        assert_eq!(forced_value(row("hdr"), "on"), Some(("on".to_owned(), 1.0)));
        assert_eq!(forced_value(row("upscaler"), " fsr "), Some(("fsr".to_owned(), 2.0)));
        assert_eq!(forced_value(row("hdr"), "default"), None, "default forces nothing");
        assert_eq!(forced_value(row("vsync"), "maybe"), None);
    }

    /// V3.0: no launcher start values, no picture-mode or ray-tracing locks: what
    /// the file says is what runs, and a row is fixed by nothing but a force.
    #[test]
    fn should_run_what_the_file_says() {
        let file = file::File::parse("[picture]\nupscaler = fsr\nmotion_blur = on\nray_tracing = off\npicture_mode = series-s\nbogdy_preset = off\n");
        let opts = options(Path::new("settings.ini"), &file);
        let pick = |key: &str| {
            let o = opts.iter().find(|o| o.def.key == key).unwrap();
            o.running.map(|i| o.def.choices[i].text)
        };
        assert_eq!(pick("upscaler"), Some("fsr"));
        assert_eq!(pick("ray_tracing"), Some("off"));
        assert_eq!(pick("picture_mode"), Some("series-s"));
        assert_eq!(pick("bogdy_preset"), Some("off"), "the PS5 preset's off is a value of the file");
        for o in &opts {
            assert!(o.env.is_none() || std::env::var_os(force_var(o.def.key)).is_some(), "{} fixed without a force", o.def.key);
        }
    }

    #[test]
    fn should_leave_a_retired_key_alone() {
        let opts = options(Path::new("settings.ini"), &file::File::parse("[picture]\nreflex = boost\ndlss_preset = M\nantilag2 = on\n"));
        // `reflex`, `dlss_preset` and `upscaler_sharpener` are retired V2.8
        // keys: no row takes them, and the rows after them still load.
        for key in ["reflex", "dlss_preset", "upscaler_sharpener"] {
            assert!(!opts.iter().any(|o| o.def.key == key), "{key}");
        }
        assert!(opts.iter().find(|o| o.def.key == "antilag2").unwrap().wanted.is_some());
    }

    #[test]
    fn should_load_an_old_file_that_still_has_the_retired_nvidia_keys() {
        let mut text = String::from("[picture]\n");
        for key in RETIRED_NVIDIA {
            text.push_str(&format!("{key} = on\n"));
        }
        // The values the V2.7 launcher and menu wrote for the rows retired
        // with DLSS (its preset and our sharpening filter on its output).
        text.push_str("dlss_preset = K\nupscaler_sharpener = rcas\n");
        for key in ["dlss_preset", "upscaler_sharpener"] {
            assert!(RETIRED_NVIDIA.contains(&key), "{key}");
        }
        text.push_str("antilag2 = on\n");
        let opts = options(Path::new("settings.ini"), &file::File::parse(&text));
        for key in RETIRED_NVIDIA {
            assert!(!opts.iter().any(|o| o.def.key == key), "{key} has no row");
        }
        let antilag = opts.iter().find(|o| o.def.key == "antilag2").unwrap();
        assert!(antilag.wanted.is_some(), "the rows after them still load");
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
    fn panel_scale_env_takes_a_percent_or_a_factor_within_bounds() {
        let def = SETTINGS.iter().find(|d| d.target == Target::PanelScale).unwrap();
        assert_eq!(parse(def, "50%"), None);
        assert_eq!(parse(def, "default"), Some(None));
        assert!(file::default_text().contains("panel_scale = default\n"));
        for (text, factor) in [
            ("120", 1.2), ("120%", 1.2), ("1.2", 1.2), (" 75 % ", 0.75),
            ("0.75", 0.75), ("200", 2.0), ("2", 2.0), ("200%", 2.0),
        ] {
            assert_eq!(parse_panel_scale_env(text), Some(factor), "{text}");
        }
        for text in ["50", "74.99%", "200.01", "0.5", "3", "1.2%", "big", "", "NaN", "inf"] {
            assert_eq!(parse_panel_scale_env(text), None, "{text}");
        }
    }

    #[test]
    fn panel_scale_menu_saves_resets_and_respects_the_environment() {
        use bogdy_gpu::overlay::panel_scale;
        use std::fs;

        // Isolate the menu state and environment from concurrent settings tests.
        const CHILD: &str = "BOGDY_TEST_PANEL_SCALE";
        let Ok(case) = std::env::var(CHILD) else {
            for value in ["50", "1.236"] {
                let output = std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", std::thread::current().name().unwrap(), "--nocapture"])
                    .env(CHILD, value)
                    .env("VICTORY_FORCE_PANEL_SCALE", value)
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
        let row = menu::row_of("panel_scale");
        press(TOGGLE);
        for _ in 0..row {
            press(DOWN);
        }
        if case == "50" {
            // An invalid override leaves the saved choice editable.
            assert_eq!(panel_scale(), 75);
            for (label, percent) in [
                ("100%", 100), ("125%", 125), ("150%", 150), ("200%", 200), ("default", 100), ("75%", 75),
            ] {
                press(CONFIRM);
                press(RIGHT);
                press(CONFIRM);
                assert_eq!(panel_scale(), percent);
                assert_eq!(fs::read_to_string(&path).unwrap(), text.replace("75%", label));
                assert!(!QUEUED.load(Ordering::Acquire));
            }
        } else {
            assert_eq!(panel_scale(), 124);
            press(CONFIRM);
            press(RIGHT);
            press(CONFIRM);
            assert_eq!(panel_scale(), 124);
            assert_eq!(fs::read_to_string(&path).unwrap(), text);
        }
        press(TOGGLE);
        assert_eq!(first_person_fov(), Some(91.0));
        fs::remove_file(path).unwrap();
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
            ("display_mode", "fullscreen", "borderless"),
            ("display_mode", "window", "windowed"),
        ] {
            assert_eq!(parse(of(key), old), parse(of(key), new), "{key} = {old}");
            assert!(matches!(parse(of(key), old), Some(Some(_))));
        }
        let file = file::File::parse("mouse_sensitivity = 1.5\nmouse_invert_y = default\n");
        assert_eq!(old_mouse_choices(&file), [("mouse_sensitivity", "1.5".to_owned())]);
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

    /// The text of the file that ships: every value in it is one the rows take.
    #[test]
    fn the_shipped_settings_file_has_no_value_the_rows_refuse() {
        let text = include_str!("../../../scripts/default-settings.ini");
        let file = file::File::parse(text);
        for e in file.entries() {
            let s = SETTINGS.iter().find(|s| s.key == e.key).unwrap_or_else(|| panic!("default-settings.ini line {}: no row `{}`", e.line, e.key));
            assert!(parse(s, e.value).is_some(), "default-settings.ini line {}: {} = {}", e.line, e.key, e.value);
        }
    }

    /// The start scripts keep the HUD out of FSR's generated pictures on an RX 9000
    /// (`BOGDY_FSR_HUDLESS=1`, V2.7 run M). The file wins over the variable since V3.0, so the
    /// shipped one must leave the row at `default`; a player's own `off` still wins.
    #[test]
    fn the_shipped_settings_file_leaves_the_hudless_colour_to_the_start_script() {
        const CHILD: &str = "BOGDY_TEST_SHIPPED_HUDLESS";
        let shipped = include_str!("../../../scripts/default-settings.ini");
        let Some(case) = std::env::var_os(CHILD) else {
            for case in ["script", "no-script", "player-off"] {
                let mut run = std::process::Command::new(std::env::current_exe().unwrap());
                run.args(["--exact", std::thread::current().name().unwrap(), "--nocapture"])
                    .env(CHILD, case)
                    .env_remove("BOGDY_FSR_HUDLESS")
                    .env_remove("BOGDY_SETTINGS_SINGLE_SOURCE")
                    .env_remove("VICTORY_FORCE_FSR_HUDLESS");
                if case != "no-script" {
                    run.env("BOGDY_FSR_HUDLESS", "1");
                }
                let output = run.output().unwrap();
                let stdout = String::from_utf8_lossy(&output.stdout);
                assert!(output.status.success() && stdout.contains("1 passed;"), "{case}: {stdout}{}", String::from_utf8_lossy(&output.stderr));
            }
            return;
        };
        let case = case.to_string_lossy().into_owned();
        let text = if case == "player-off" { shipped.replace("fsr_hudless = default", "fsr_hudless = off") } else { shipped.to_owned() };
        let path = std::env::temp_dir().join(format!("bogdy-hudless-{case}-{}.ini", std::process::id()));
        std::fs::write(&path, text).unwrap();
        load(path.clone());
        let on = bogdy_core::switches::var("BOGDY_FSR_HUDLESS").is_some_and(|v| matches!(v.trim(), "1" | "on"));
        let _ = std::fs::remove_file(path);
        assert_eq!(on, case == "script", "{case}");
    }

    /// The start script hands the file's resolution back in the environment:
    /// that does not fix the row; another size does.
    #[test]
    fn the_files_own_resolution_stays_editable() {
        const CHILD: &str = "BOGDY_TEST_RESOLUTION_ROW";
        let Some(given) = std::env::var_os(CHILD) else {
            // V3.0: the old variable is a suggestion the file's own value wins over;
            // only VICTORY_FORCE_RESOLUTION fixes the row.
            for (given, var) in [("2560x1440", "BOGDY_RESOLUTION"), ("1920x1080", "BOGDY_RESOLUTION"), ("1920x1080", "VICTORY_FORCE_RESOLUTION")] {
                let output = std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", std::thread::current().name().unwrap(), "--nocapture"])
                    .env(CHILD, format!("{given} {var}"))
                    .env(var, given)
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
        assert_eq!(fixed, given.to_string_lossy().ends_with("VICTORY_FORCE_RESOLUTION"));
        let size = if fixed { (1920, 1080) } else { (2560, 1440) };
        assert_eq!(output_size(), Some(size));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn game_default_is_a_display_label_only_for_the_upscaler() {
        for (key, expected) in [("upscaler", "Game Default (TAAU)"), ("antilag2", "off")] {
            let def = SETTINGS.iter().find(|d| d.key == key).unwrap();
            let i = def.choices.iter().position(|choice| choice.text == "off").unwrap();
            let opt = Opt { def, wanted: Some(i), running: Some(i), queued: None, title: None, env: None, suggested: None, layer: None, preset: None, over: None };
            assert_eq!(opt.text(Some(i)), expected);
            assert_eq!(opt.def.choices[i].text, "off");
        }
    }

    #[test]
    fn a_row_at_default_shows_what_a_preset_put_in_not_the_title_value() {
        let def = SETTINGS.iter().find(|d| d.key == "local_shadow_quality").unwrap();
        let mut opt = Opt { def, wanted: None, running: None, queued: None, title: Some(0.0), env: None, suggested: None, layer: None, preset: None, over: None };
        let title = opt.text(None);
        assert!(title.starts_with("title ("), "{title}");
        opt.layer = Some(("AMD night", 3.0));
        assert_eq!(opt.text(None), format!("AMD night ({})", opt.number(3.0)));
        // A choice of the player's is shown as it is, whatever a preset did.
        assert_eq!(opt.text(Some(0)), def.choices[0].text);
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

}

#[cfg(test)]
mod picture_mode_tests {
    use bogdy_game::settings::{PICTURE_MODES, SETTINGS, Target};

    use super::{Opt, picture_mode_picks, preset_picks};

    fn opts() -> Vec<Opt> {
        SETTINGS
            .iter()
            .map(|def| Opt { def, wanted: None, running: None, queued: None, title: None, env: None, suggested: None, layer: None, preset: None, over: None })
            .collect()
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

    /// V3.0: the texture preset sets its rows as a picture mode sets its own.
    #[test]
    fn should_set_every_row_of_each_texture_preset() {
        let def = SETTINGS.iter().find(|s| s.target == Target::TexturePreset).expect("texture_preset");
        for (i, p) in bogdy_game::settings::TEXTURE_PRESETS.iter().enumerate() {
            assert_eq!(def.choices[i].text, p.key);
            assert_eq!(preset_picks(&opts(), def, Some(i)).len(), p.sets.len(), "{}", p.key);
        }
        assert!(preset_picks(&opts(), def, None).is_empty(), "custom sets nothing");
        // None but the 8 GB preset lowers texture detail.
        for p in bogdy_game::settings::TEXTURE_PRESETS.iter().filter(|p| p.key != "8gb") {
            assert!(p.sets.contains(&("texture_detail", "full")), "{}", p.key);
        }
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

/// V2.8: the PS5 preset in the settings apply (`bogdy_game::preset_ps5`).
#[cfg(test)]
mod preset_ps5_tests {
    use super::*;

    /// V2.8 PS5 preset: options with no variable fixing a row, a block at the
    /// Series X values of the V2.6/V2.7 logs for a few fields.
    fn ps5_setup() -> (Vec<Opt>, Vec<u8>) {
        let mut opts = options(Path::new("settings.ini"), &file::File::parse(""));
        for o in &mut opts {
            o.env = None;
            o.suggested = None;
        }
        let mut block = vec![0u8; BLOCK_SIZE];
        for (key, v) in [
            ("global_illumination_quality", 1.0),
            ("local_shadow_quality", 2.0),
            ("bvh_quality", 2.0),
            ("vehicle_max_texture_quality", 3.0),
            ("vrs_enabled", 1.0),
            ("reflection_quality", 1.0),
            ("texture_streaming_quality", 1.0),
        ] {
            let o = opts.iter().find(|o| o.def.key == key).unwrap();
            // SAFETY: a field of the table, within the test's block.
            unsafe { put(block.as_mut_ptr(), o.def.target, v) };
        }
        (opts, block)
    }

    fn field(opts: &[Opt], block: &mut [u8], key: &str) -> f64 {
        let o = opts.iter().find(|o| o.def.key == key).unwrap();
        // SAFETY: as above.
        unsafe { get(block.as_mut_ptr(), o.def.target) }.unwrap()
    }

    #[test]
    fn should_apply_the_ps5_preset_raise_only_and_leave_the_rest() {
        let (mut opts, mut block) = ps5_setup();
        let before = block.clone();
        // SAFETY: the test's block.
        let raised = unsafe { apply_preset_ps5(block.as_mut_ptr(), &mut opts, false, None, None, None) };
        assert!(raised.is_empty() && block == before, "off: nothing changes");
        // SAFETY: as above.
        let raised = unsafe { apply_preset_ps5(block.as_mut_ptr(), &mut opts, true, None, None, None) };
        assert_eq!(field(&opts, &mut block, "global_illumination_quality"), 2.0);
        assert_eq!(field(&opts, &mut block, "bvh_quality"), 3.0);
        assert_eq!(field(&opts, &mut block, "vrs_enabled"), 0.0);
        assert_eq!(field(&opts, &mut block, "local_shadow_quality"), 2.0, "already high");
        assert_eq!(field(&opts, &mut block, "vehicle_max_texture_quality"), 3.0, "already ultra");
        assert_eq!(field(&opts, &mut block, "reflection_quality"), 1.0, "excluded");
        assert_eq!(field(&opts, &mut block, "texture_streaming_quality"), 1.0, "excluded");
        assert!(raised.contains(&"global_illumination_quality=medium->high".to_owned()), "{raised:?}");
        assert!(!raised.iter().any(|r| r.starts_with("local_shadow_quality")), "{raised:?}");
        // Every byte outside the preset's fields is as it was.
        let mut expected = before.clone();
        for &(key, _) in bogdy_game::preset_ps5::PS5_SETS {
            let o = opts.iter().find(|o| o.def.key == key).unwrap();
            let now = field(&opts, &mut block, key);
            // SAFETY: as above.
            unsafe { put(expected.as_mut_ptr(), o.def.target, now) };
        }
        assert!(block == expected, "only the preset's fields change");
    }

    #[test]
    fn should_leave_a_row_the_file_decides_to_the_file() {
        let (mut opts, mut block) = ps5_setup();
        let gi = opts.iter().position(|o| o.def.key == "global_illumination_quality").unwrap();
        opts[gi].running = opts[gi].def.choices.iter().position(|c| c.text == "medium");
        // SAFETY: the test's block.
        unsafe { apply_preset_ps5(block.as_mut_ptr(), &mut opts, true, None, None, None) };
        assert_eq!(field(&opts, &mut block, "global_illumination_quality"), 1.0);
    }

    // settings.ini with host_ray_tracing = off on a card whose full off hangs (#342, #452).
    #[test]
    fn should_run_an_overruled_host_off_as_the_lowest_preset_whatever_the_row_says() {
        for row in [None, Some("lite"), Some("full")] {
            let (mut opts, mut block) = ps5_setup();
            let rt = opts.iter().position(|o| o.def.target == Target::RtPreset).unwrap();
            opts[rt].running = row.and_then(|t| opts[rt].def.choices.iter().position(|c| c.text == t));
            for (key, _, _) in RT_PRESET_FIELDS {
                let o = opts.iter().find(|o| o.def.key == key).unwrap();
                // SAFETY: the test's block.
                unsafe { put(block.as_mut_ptr(), o.def.target, 1.0) };
            }
            // SAFETY: as above.
            assert_eq!(unsafe { apply_rt_preset(block.as_mut_ptr(), &mut opts, true) }, Some(0.0));
            for (key, off, _) in RT_PRESET_FIELDS {
                assert_eq!(field(&opts, &mut block, key), off, "{key} with the row at {row:?}");
            }
        }
    }

    #[test]
    fn should_compose_the_ps5_preset_after_the_ray_tracing_preset_and_fps_mode() {
        let (mut opts, mut block) = ps5_setup();
        let rt = opts.iter().position(|o| o.def.target == Target::RtPreset).unwrap();
        opts[rt].running = opts[rt].def.choices.iter().position(|c| c.text == "lite");
        // SAFETY: the test's block.
        let rt_preset = unsafe { apply_rt_preset(block.as_mut_ptr(), &mut opts, false) };
        assert_eq!(rt_preset, Some(1.0));
        let fps = bogdy_game::settings::FPS_MODES.first();
        for &(key, value) in fps.unwrap().sets {
            let o = opts.iter().find(|o| o.def.key == key).unwrap();
            // SAFETY: as above (what apply_fps_mode writes).
            unsafe { put(block.as_mut_ptr(), o.def.target, value) };
        }
        // SAFETY: as above.
        unsafe { apply_preset_ps5(block.as_mut_ptr(), &mut opts, true, None, rt_preset, fps) };
        assert_eq!(field(&opts, &mut block, "bvh_quality"), 1.0, "lite's");
        assert_eq!(field(&opts, &mut block, "rt_dynamic_shadows"), 1.0, "lite's");
        assert_eq!(field(&opts, &mut block, "local_shadow_quality"), 0.0, "FPS mode's");
        assert_eq!(field(&opts, &mut block, "global_illumination_quality"), 2.0, "raised");
    }

    /// V3.0: the row is in F10 and in the file; the launcher's off (by its
    /// silence) fixes it at off over the file's `ps5`.
    #[test]
    fn should_keep_the_ps5_row_in_the_menu_and_let_the_launchers_off_win() {
        let mut opts = options(Path::new("settings.ini"), &file::File::parse("[picture]\nbogdy_preset = ps5\n"));
        let o = opts.iter_mut().find(|o| o.def.key == "bogdy_preset").unwrap();
        assert_eq!(o.wanted.map(|i| o.def.choices[i].text), Some("ps5"));
        // V3.0: a row of every view (launcher, F10, Bogdy Menu).
        for gpu in [Vendor::Amd, Vendor::Any] {
            assert!(o.def.in_menu(gpu), "offered by F10");
        }
        assert_eq!(o.def.target, Target::Switch(Switch::PresetPs5));
        assert_eq!(Switch::PresetPs5.var(), "BOGDY_PRESET_PS5");
        // (The test process has no launcher.) Off by the launcher's silence:
        o.env = None;
        unfix_launcher_ps5(o, true);
        assert_eq!(o.written(), Some(0.0), "off wins over the file's ps5");
        // A start without the launcher keeps the file's.
        o.env = None;
        unfix_launcher_ps5(o, false);
        assert_eq!(o.written(), Some(1.0));
        // The variable's own value is never replaced.
        o.env = Some(("1".to_owned(), 1.0));
        unfix_launcher_ps5(o, true);
        assert_eq!(o.written(), Some(1.0));
    }

    #[test]
    fn should_read_the_ps5_variable_both_ways() {
        for t in ["1", "on", " ON ", "ps5"] {
            assert_eq!(ps5_env_value(t), Some(1.0), "{t}");
        }
        for t in ["0", "off", "OFF "] {
            assert_eq!(ps5_env_value(t), Some(0.0), "{t}");
        }
        for t in ["", "maybe", "2"] {
            assert_eq!(ps5_env_value(t), None, "{t}");
        }
    }
}

/// V3.0: the image preset at the start (`bogdy_game::settings::IMAGE_PRESETS`).
#[cfg(test)]
mod image_preset_tests {
    use super::*;

    fn opts_with(text: &str) -> Vec<Opt> {
        let mut opts = options(Path::new("settings.ini"), &file::File::parse(text));
        for o in &mut opts {
            o.env = None;
            o.suggested = None;
            o.preset = None;
            o.over = None;
        }
        opts
    }

    fn written(opts: &[Opt], key: &str) -> Option<f64> {
        opts.iter().find(|o| o.def.key == key).and_then(Opt::written)
    }

    #[test]
    fn should_put_clarity_in_where_the_player_left_the_rows_at_default() {
        let mut opts = opts_with("[picture]\nimage_preset = clarity\nvignette = on\n");
        let said = apply_image_preset(&mut opts, None, false);
        assert_eq!(written(&opts, "motion_blur"), Some(0.0));
        assert_eq!(written(&opts, "depth_of_field"), Some(0.0));
        assert_eq!(written(&opts, "heat_haze"), Some(0.0));
        assert_eq!(written(&opts, "upscaler_sharpening"), Some(0.3));
        assert_eq!(written(&opts, "vignette"), Some(1.0), "the player's own stays");
        assert_eq!(written(&opts, "anisotropy"), None, "clarity-trees only");
        assert_eq!(written(&opts, "tree_quality"), None);
        assert!(said.contains("image preset clarity") && said.contains("yours kept: vignette"), "{said}");
        // The row's text names the preset.
        let mb = opts.iter().find(|o| o.def.key == "motion_blur").unwrap();
        assert_eq!(mb.text(None), "clarity (off)");
    }

    #[test]
    fn should_add_16x_and_trees_with_clarity_trees_and_nothing_when_off() {
        let mut opts = opts_with("[picture]\nimage_preset = clarity-trees\n");
        apply_image_preset(&mut opts, None, false);
        assert_eq!(written(&opts, "anisotropy"), Some(16.0));
        assert_eq!(written(&opts, "tree_quality"), Some(3.0));
        assert_eq!(written(&opts, "imposter_quality"), Some(3.0));
        assert_eq!(written(&opts, "grass_lod"), None, "the CPU's: the title's own");
        assert_eq!(written(&opts, "small_cull_threshold"), None);
        let mut off = opts_with("[picture]\nimage_preset = off\n");
        assert!(apply_image_preset(&mut off, None, false).is_empty());
        assert!(off.iter().all(|o| o.preset.is_none()));
        let mut unset = opts_with("");
        assert!(apply_image_preset(&mut unset, None, false).is_empty());
    }

    fn step(name: &str, gib: u64) -> bogdy_game::highest::Step {
        bogdy_game::highest::step_of(name, gib << 30)
    }

    /// The first apply of a file on `step`'s card, the title's block at the Series X
    /// values of the 3.1 logs; `value(key)` after it.
    fn first_apply(text: &str, step: &bogdy_game::highest::Step, ours_first: bool) -> (Vec<Opt>, impl Fn(&[Opt], &str) -> f64 + use<>) {
        let mut opts = opts_with(text);
        apply_image_preset(&mut opts, Some(step), ours_first);
        let mut block = vec![0u8; BLOCK_SIZE];
        for (key, v) in [
            ("directional_shadow_quality", 2.0),
            ("local_shadow_quality", 2.0),
            ("global_illumination_quality", 1.0),
            ("bvh_quality", 2.0),
            ("reflection_quality", 0.0),
        ] {
            let o = opts.iter().find(|o| o.def.key == key).unwrap();
            // SAFETY: a field of the table, within the test's block.
            unsafe { put(block.as_mut_ptr(), o.def.target, v) };
        }
        for o in opts.iter().filter(|o| o.def.target.in_block()) {
            if let Some(v) = o.written() {
                // SAFETY: as above.
                unsafe { put(block.as_mut_ptr(), o.def.target, v) };
            }
        }
        // SAFETY: as above.
        unsafe {
            let rt = apply_rt_preset(block.as_mut_ptr(), &mut opts, false);
            super::apply_preset_ps5(block.as_mut_ptr(), &mut opts, false, Some(step), rt, None);
        }
        (opts, move |opts: &[Opt], key: &str| {
            let o = opts.iter().find(|o| o.def.key == key).unwrap();
            // SAFETY: as above.
            unsafe { get(block.as_ptr(), o.def.target) }.unwrap()
        })
    }

    const V310_FILE: &str = "[picture]\nimage_preset = highest\nupscaler_mode = quality\n[untested]\ndirectional_shadow_quality = medium\nlocal_shadow_quality = medium\nreflection_quality = medium\n";

    #[test]
    fn should_raise_what_the_first_install_of_v310_wrote_with_highest() {
        let card = step("AMD Radeon RX 9060 XT", 16);
        let (opts, value) = first_apply(V310_FILE, &card, false);
        assert_eq!(written(&opts, "upscaler_mode"), Some(0.77));
        assert_eq!(written(&opts, "tex_lod_scale_global"), Some(1.5));
        for (key, v) in [
            ("directional_shadow_quality", 2.0),
            ("local_shadow_quality", 2.0),
            ("global_illumination_quality", 2.0),
            ("bvh_quality", 3.0),
            ("reflection_quality", 1.0),
        ] {
            assert_eq!(value(&opts, key), v, "{key}");
        }
        // The file keeps its values, and the row says what runs.
        let mode = opts.iter().find(|o| o.def.key == "upscaler_mode").unwrap();
        assert_eq!(mode.wanted.map(|i| mode.def.choices[i].text), Some("quality"));
        assert_eq!(mode.text(mode.wanted), "highest (ultra quality)");
        let sun = opts.iter().find(|o| o.def.key == "directional_shadow_quality").unwrap();
        assert_eq!((sun.text(sun.wanted), sun.raised()), ("highest (high)".to_owned(), Some(2.0)));
        // Off again: V3.1.0's values.
        let mut off = opts_with(&V310_FILE.replace("= highest", "= off"));
        assert!(apply_image_preset(&mut off, None, false).is_empty());
        assert_eq!(written(&off, "upscaler_mode"), Some(2.0 / 3.0));
        assert_eq!(written(&off, "directional_shadow_quality"), Some(1.0));
    }

    #[test]
    fn should_keep_the_players_picks_under_highest() {
        let card = step("AMD Radeon RX 9060 XT", 16);
        // Not what the first install wrote.
        let text = "[picture]\nimage_preset = highest\nupscaler_mode = balanced\n[untested]\nlocal_shadow_quality = low\nglobal_illumination_quality = low\n";
        let (opts, value) = first_apply(text, &card, false);
        assert_eq!(written(&opts, "upscaler_mode"), Some(0.58));
        assert_eq!((value(&opts, "local_shadow_quality"), value(&opts, "global_illumination_quality")), (0.0, 0.0));
        // In 3.1.1's own first file a medium is a pick too.
        let (opts, value) = first_apply(V310_FILE, &card, true);
        assert_eq!(written(&opts, "upscaler_mode"), Some(2.0 / 3.0));
        assert_eq!(value(&opts, "directional_shadow_quality"), 1.0);
        // A change in F10 while it runs wins too.
        let (mut opts, _) = first_apply(V310_FILE, &card, false);
        let mode = opts.iter_mut().find(|o| o.def.key == "upscaler_mode").unwrap();
        mode.running = mode.def.choices.iter().position(|c| c.text == "performance");
        assert_eq!(mode.written(), Some(0.5));
        // Ray tracing at lite keeps the structure light.
        let (opts, value) = first_apply("[picture]\nimage_preset = highest\n[ray_tracing]\nray_tracing = lite\n", &card, true);
        assert_eq!(value(&opts, "bvh_quality"), 1.0);
    }

    #[test]
    fn should_raise_with_highest_only_as_far_as_the_card_goes() {
        let eight = step("AMD Radeon RX 7600", 8);
        let (opts, value) = first_apply(V310_FILE, &eight, false);
        assert_eq!(written(&opts, "upscaler_mode"), Some(2.0 / 3.0), "the textures need that memory");
        assert_eq!(written(&opts, "tex_lod_scale_global"), None);
        assert_eq!((value(&opts, "directional_shadow_quality"), value(&opts, "bvh_quality")), (2.0, 2.0));
        let six = step("AMD Radeon RX 6600M", 6);
        let (opts, value) = first_apply(V310_FILE, &six, false);
        assert_eq!((value(&opts, "directional_shadow_quality"), value(&opts, "global_illumination_quality")), (1.0, 1.0), "as V3.1.0");
        assert_eq!(written(&opts, "upscaler_mode"), Some(2.0 / 3.0));
        let mut opts = opts_with(V310_FILE);
        assert!(apply_image_preset(&mut opts, None, false).contains("not an AMD card"));
        assert!(opts.iter().all(|o| o.preset.is_none() && o.over.is_none()));
    }

    /// The first file: the preset, no row that would keep it from raising, and the
    /// comment that tells it from an older one.
    #[test]
    fn should_ship_a_first_file_that_runs_the_highest_set() {
        let text = include_str!("../../../scripts/default-settings.ini");
        assert!(file::File::parse(text).has_comment(bogdy_game::highest::FIRST_FILE_MARK));
        let (opts, value) = first_apply(text, &step("AMD Radeon RX 9060 XT", 16), true);
        assert_eq!(written(&opts, "upscaler_mode"), Some(0.77));
        assert_eq!(written(&opts, "tex_lod_scale_global"), Some(1.5));
        assert_eq!(written(&opts, "reflection_quality"), Some(1.0));
        for (key, v) in [("directional_shadow_quality", 2.0), ("local_shadow_quality", 2.0), ("global_illumination_quality", 2.0), ("bvh_quality", 3.0)] {
            assert_eq!(value(&opts, key), v, "{key}");
        }
    }
}
