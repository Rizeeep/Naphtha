//! The title's graphics settings the layer offers the player (the
//! settings file and the menu over the game, `bogdy_hle::settings`):
//! where each lies in the title's settings block, its type, the values
//! offered, and when a change reaches the picture.
//!
//! The block (0x6F8 bytes) is the one `frame_settings_mgr_apply` takes
//! and makes current: a profile part at +0x10 and the system part at
//! +0x450, whose graphics part is at +0x460, its advanced graphics part
//! at +0x4E0 and its video part at +0x628. Offsets here are of the
//! block, as read in the title's code.

/// The size of a settings block.
pub const BLOCK_SIZE: usize = 0x6F8;

/// How a field is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// One byte, 0 or 1.
    Bool,
    U32,
    I32,
    F32,
}

/// What an option sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// A field of the title's settings block, at this offset.
    Field { at: usize, kind: Kind },
    /// The render size while an upscaler of ours answers the title's, as
    /// a part of the output size (`apps/bogdy` `fsr_render_size`).
    UpscalerScale,
    /// What answers the title's upscaler (`bogdy_gpu::dlss`): 0 the
    /// title's own, 1 DLSS, 2 FSR.
    Upscaler,
    /// The upscaled picture's sharpening (`bogdy_gpu::sharpen`): 0 off
    /// to 1.
    Sharpening,
    /// The pictures frame generation makes to each of the title's frames
    /// (`bogdy_gpu::dlssfg`): 0 none, 1 to 3.
    FrameGeneration,
    /// What generates them (`bogdy_gpu::dlssfg`): 1 DLSS, 2 FSR.
    FrameGenerator,
    /// The levels below the title's choice every streamed texture is asked
    /// for (`bogdy_gpu::cardmem` `ask_texture_drop`): 0 to 2.
    TextureDetail,
    /// The title's first-person camera: 0 off, 1 on.
    FirstPerson,
    /// Horizontal field of view in whole degrees at 16:9. Default leaves the camera alone.
    FirstPersonFov,
    /// One of the title's screen effects ([`ScreenEffect`]): 0 left out, 1 kept (the
    /// title's own look).
    ScreenEffect(ScreenEffect),
    /// A size, two u32 fields of the title's settings block: the width at
    /// `width_at`, the height at `height_at`. Its choices' values are
    /// [`size`]'s.
    OutputSize { width_at: usize, height_at: usize },
    /// How the presentation window is shown (`bogdy_gpu::ask_display_mode`):
    /// 0 windowed, 1 borderless fullscreen (default; Alt+Enter toggles).
    DisplayMode,
    /// HDR10 output (`bogdy_gpu::hdr::ask_hdr`): 0 off (SDR), 1 on (HDR10),
    /// 2 auto (default: on only where Windows reports HDR on the output).
    Hdr,
    /// Composite draw distance scale (`lod_scale`, `grass_lod`, and inverse
    /// `small_cull_threshold` for `< 100%`) applied dynamically to un-overridden fields.
    DrawScale,
    /// Live ambient & scenario pedestrian crowd density multiplier (`bogdy_hle::population`).
    CrowdDensity,
    /// Live road & parked vehicle traffic density multiplier (`bogdy_hle::population`).
    TrafficDensity,
    /// F9 performance overlay size relative to the monitor's text scale.
    PanelScale,
    /// One of the layer's switches the settings file can also give
    /// (`bogdy_core::switches`): the choice's text is the switch's value,
    /// read by the part of the layer it changes ([`Switch`]).
    Switch(Switch),
    /// VIctory Bogdy's ray-tracing preset: 0 off, 1 lite, 2 full (the
    /// title's own). Off and lite put low values into the title's `rt_*`
    /// fields and `bvh_quality` left at default, at each apply.
    RtPreset,
    /// VIctory Bogdy's picture mode (`VICTORY_PICTURE_MODE`, [`PICTURE_MODES`]):
    /// the index of a mode, which sets the console the launcher starts the
    /// title as and the picture options of [`PictureMode::sets`] together.
    PictureMode,
    /// A value the launcher gives through its variable, shown read-only
    /// (it is part of the pipeline cache's identity: PLAY and PREPARE must
    /// see the same).
    Readout,
    /// V3.0: the share of the card's memory budget the layer aims to stay
    /// under (`bogdy_gpu::cardmem::ask_vram_target`), in percent; live.
    VramTarget,
    /// V3.0: the texture quality preset ([`TEXTURE_PRESETS`]): the index of a
    /// preset, whose pick sets texture detail and the card memory target
    /// together, as a picture mode sets its options.
    TexturePreset,
}

/// The switches the menu can give ([`Target::Switch`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Switch {
    /// The overlay's language (`bogdy_core::i18n`): auto (the system's), en, es.
    Language,
    /// Ultrawide: auto, on, off (`apps/bogdy` mods, read before the title starts;
    /// the start scripts hand the file's value on in `VICTORY_ULTRAWIDE`).
    Ultrawide,
    /// AMD Anti-Lag 2 (`bogdy_gpu::antilag`).
    AntiLag2,
    /// AMD Anti-Lag 2's own frame limit (`bogdy_gpu::antilag`, 0 none).
    AntiLag2MaxFps,
    /// Present at the display's refresh (`bogdy_gpu::host`, `BOGDY_VSYNC`).
    Vsync,
    /// Host ray tracing on the hardware or off (`bogdy_gpu::rt`, `BOGDY_RT`).
    HostRt,
    /// The FSR upscaler version the runtime makes (`bogdy_gpu::fsr`).
    FsrVersion,
    /// FSR frame generation without the HUD in its input (`bogdy_gpu::hudless`).
    FsrHudless,
    /// The least anisotropy of anisotropic samplers (`bogdy_gpu::sampler`).
    Anisotropy,
    /// DualSense adaptive triggers, haptics and lightbar (`bogdy_hle` gameinput).
    DsTriggers,
    DsHaptics,
    DsLightbar,
    /// Each DualSense trigger's effect strength (issue #182).
    DsStrengthLeft,
    DsStrengthRight,
    /// The dynamic weather fixes (`apps/bogdy` `weather`).
    WeatherFix,
    /// The finished picture's exposure offset in EV (`bogdy_gpu::planes`).
    Exposure,
    /// VIctory Bogdy's Discord Rich Presence (`bogdy_hle::discord`), on by default.
    DiscordPresence,
    /// The intro videos skipped (`bogdy_hle::modules::bink`), read when each video opens.
    SkipIntro,
    /// V2.8, AMD only: the PS5 preset (quality), `crate::preset_ps5`. A hidden
    /// row of the file (`bogdy_preset = ps5`); the variable is read apart.
    PresetPs5,
    /// FPS mode (`bogdy_hle` settings and `population`): off, on, max.
    FpsMode,
    /// V3.0: the texture LOD bias with an upscaler (`bogdy_gpu::mip_bias`):
    /// off, auto-soft (default), auto.
    MipBias,
    /// V3.0: the static samplers' fixed LOD bias (`bogdy_gpu::mip_bias`),
    /// part of the pipeline cache's identity.
    MipBiasStatic,
    /// V3.0: an image preset ([`IMAGE_PRESETS`]): off, clarity, clarity-trees, highest.
    ImagePreset,
    /// V3.0: HDR10 calibration (`bogdy_gpu::hdr`): the SDR paper white and
    /// the peak brightness in nits.
    HdrPaperWhite,
    HdrPeak,
    /// What gamepad button [`PAD_BUTTON_NAMES`]`[n]` gives the title
    /// (`bogdy_hle::modules::gameinput::padmap`).
    PadButton(u8),
    /// V3.0 (T2): the level of the CPU work changes, `BOGDY_CPU_PROFILE`
    /// (`bogdy_gpu::cpuprofile`): aggressive (default) or safe.
    CpuProfile,
    /// V3.0 (T7): the frames FSR generates itself per real one (1 to 3),
    /// `BOGDY_FSR_FG_GENERATED` (`bogdy_core::fgmulti`).
    FsrFgGenerated,
    /// V3.0 (T7): the engine's own 3x/4x over FSR's 2x, `BOGDY_FG_OWN_MULTI`.
    FgOwnMulti,
    /// V3.0 (T7): the base frame rate under which the own 3x/4x goes back
    /// to 2x, `BOGDY_FG_OWN_MULTI_MIN_FPS` (default 30).
    FgOwnMultiMinFps,
    /// V3.0 (T8): the new memory core, `BOGDY_CORE_V3`, experimental (off by
    /// default: V2.8's core, the one measured best in play; on: the V3 core).
    CoreV3,
    /// V3.0 (T8): the core's pipelines made ahead, `BOGDY_CORE_V3_PIPELINES`.
    CoreV3Pipelines,
    /// V3.0 (T1): the list fence's early path level, `BOGDY_LIST_FENCE_EARLY` (0 off).
    ListFenceEarly,
    /// V3.0 (T1): the list fence's bytes alarm in MB, `BOGDY_LIST_FENCE_ALARM_MB`.
    ListFenceAlarmMb,
    /// V3.0 (T1): card memory kept back for frame generation, MB, `BOGDY_FG_VRAM_RESERVE_MB` (0 off).
    FgVramReserveMb,
    /// V3.1 Deluxe: the F9 panel moves a few pixels every three minutes
    /// (`bogdy_gpu::overlay`), `BOGDY_PANEL_SHIFT`, off by default.
    PanelShift,
    /// V3.1 Deluxe: the start picture (`bogdy_gpu::overlay::splash`),
    /// `BOGDY_SPLASH`, on by default.
    StartPicture,
}

/// The gamepad buttons a [`Switch::PadButton`] remaps, by index (Xbox
/// layout): the file's and the menu's names.
pub const PAD_BUTTON_NAMES: [&str; 14] =
    ["A", "B", "X", "Y", "LB", "RB", "LS", "RS", "View", "Menu", "Up", "Down", "Left", "Right"];

/// Each [`Switch::PadButton`]'s variable.
pub const PAD_SWITCHES: [&str; 14] = [
    "VICTORY_PAD_A",
    "VICTORY_PAD_B",
    "VICTORY_PAD_X",
    "VICTORY_PAD_Y",
    "VICTORY_PAD_LB",
    "VICTORY_PAD_RB",
    "VICTORY_PAD_LS",
    "VICTORY_PAD_RS",
    "VICTORY_PAD_VIEW",
    "VICTORY_PAD_MENU",
    "VICTORY_PAD_UP",
    "VICTORY_PAD_DOWN",
    "VICTORY_PAD_LEFT",
    "VICTORY_PAD_RIGHT",
];

/// One strength of [`Switch::FpsMode`]: the part of the people and of the
/// cars kept, and the title's options (key, value) put in while the file
/// leaves them at default.
pub struct FpsPreset {
    pub people: f32,
    pub cars: f32,
    pub sets: &'static [(&'static str, f64)],
}

/// `fps_mode` on, then max (V2.1's).
pub const FPS_MODES: &[FpsPreset] = &[
    FpsPreset {
        people: 0.6,
        cars: 0.6,
        sets: &[("local_shadow_quality", 0.0), ("reflection_quality", 0.0), ("mirror_quality", 0.0), ("small_cull_threshold", 1.0)],
    },
    FpsPreset {
        people: 0.35,
        cars: 0.4,
        sets: &[("local_shadow_quality", 0.0), ("reflection_quality", 0.0), ("mirror_quality", 0.0), ("small_cull_threshold", 1.0)],
    },
];

/// The strength a `BOGDY_FPS_MODE` text names (`on`/`1`, `max`/`2`); none for off.
pub fn fps_preset(text: Option<&str>) -> Option<&'static FpsPreset> {
    match text?.trim().to_ascii_lowercase().as_str() {
        "1" | "on" => FPS_MODES.first(),
        "2" | "max" => FPS_MODES.get(1),
        _ => None,
    }
}

/// V2.6, AMD cards only: the night switch. `floor` keeps the shadows of
/// street lamps and headlights at their lowest level instead of off when
/// FPS mode or the lite ray-tracing preset would put them at 0; `on`
/// (`1`, `night`, `noche`) also raises the night's shadow, soft-shadow and
/// volumetric fields ([`AMD_NIGHT_SETS`]). Off unless set.
pub const AMD_NIGHT_VAR: &str = "BOGDY_AMD_NIGHT";

/// V2.6, AMD cards only: `1` puts the night's shadow and volumetric rows
/// ([`AMD_SHADOW_ROWS`]) on the menu's ray-tracing page (they are on the
/// advanced page otherwise).
pub const AMD_SHADOW_ROWS_VAR: &str = "BOGDY_AMD_F10_SHADOWS";

/// What [`AMD_NIGHT_VAR`] asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AmdNight {
    /// Local-light shadows never below their lowest level.
    Floor,
    /// The floor and the night preset.
    Preset,
}

/// The night switch's strength from its text; none for off.
pub fn amd_night(text: Option<&str>) -> Option<AmdNight> {
    match text?.trim().to_ascii_lowercase().as_str() {
        "floor" | "suelo" => Some(AmdNight::Floor),
        "1" | "on" | "night" | "noche" => Some(AmdNight::Preset),
        _ => None,
    }
}

/// An opt-in switch's text asks for it: only `1`, `on`, `true` or `yes`
/// (trimmed, any case), as the engine's other opt-in switches.
pub fn opt_in(text: Option<&str>) -> bool {
    text.map(str::trim).is_some_and(|v| {
        v == "1" || v.eq_ignore_ascii_case("on") || v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("yes")
    })
}

/// What the night preset does to one field.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum NightSet {
    /// Raised to at least this level, never lowered.
    AtLeast(f64),
    /// Lowered to at most this value (a finer resolution shift), never raised.
    AtMost(f64),
}

/// The night preset's fields. No reflections (a crash was reported),
/// nothing of trees or grass.
pub const AMD_NIGHT_SETS: &[(&str, NightSet)] = &[
    ("local_shadow_quality", NightSet::AtLeast(3.0)),
    ("shadow_soft_shadows", NightSet::AtLeast(2.0)),
    ("volumetrics_quality", NightSet::AtLeast(2.0)),
    ("volumetrics_lighting_quality", NightSet::AtLeast(2.0)),
    ("rt_local_shadows", NightSet::AtLeast(2.0)),
    ("rt_lod_light_shadows", NightSet::AtLeast(1.0)),
    ("lens_flares_screen_res_div_exponent", NightSet::AtMost(0.0)),
];

/// The lowest level of the local-light shadows under the floor.
pub const NIGHT_LIGHT_FLOOR: &[(&str, f64)] = &[("local_shadow_quality", 1.0), ("rt_local_shadows", 1.0)];

/// The rows [`AMD_SHADOW_ROWS_VAR`] puts on the ray-tracing page.
pub const AMD_SHADOW_ROWS: &[&str] = &[
    "local_shadow_quality",
    "directional_shadow_quality",
    "shadow_soft_shadows",
    "volumetrics_quality",
    "volumetrics_lighting_quality",
    "lens_flares_screen_res_div_exponent",
];

/// The value the night switch writes into field `key` standing at
/// `current`, if it changes it. `rt_preset` is the ray-tracing preset in
/// force (below 0.5: off, and the ray-traced fields are left alone).
pub fn amd_night_value(mode: AmdNight, key: &str, current: f64, rt_preset: Option<f64>) -> Option<f64> {
    if key.starts_with("rt_") && rt_preset.is_some_and(|p| p < 0.5) {
        return None;
    }
    let mut new = current;
    if let Some(&(_, floor)) = NIGHT_LIGHT_FLOOR.iter().find(|(k, _)| *k == key) {
        new = new.max(floor);
    }
    if mode == AmdNight::Preset
        && let Some(&(_, set)) = AMD_NIGHT_SETS.iter().find(|(k, _)| *k == key)
    {
        new = match set {
            NightSet::AtLeast(v) => new.max(v),
            NightSet::AtMost(v) => new.min(v),
        };
    }
    ((new - current).abs() > 1e-6).then_some(new)
}

impl Switch {
    /// The switch's variable.
    pub const fn var(self) -> &'static str {
        match self {
            Switch::Language => "BOGDY_LANGUAGE",
            Switch::AntiLag2 => "VICTORY_ANTILAG2",
            Switch::AntiLag2MaxFps => "VICTORY_ANTILAG2_MAX_FPS",
            Switch::Vsync => "BOGDY_VSYNC",
            Switch::PanelShift => "BOGDY_PANEL_SHIFT",
            Switch::StartPicture => "BOGDY_SPLASH",
            Switch::HostRt => "BOGDY_RT",
            Switch::FsrVersion => "BOGDY_FSR_VERSION",
            Switch::FsrHudless => "BOGDY_FSR_HUDLESS",
            Switch::Anisotropy => "BOGDY_ANISOTROPY",
            Switch::DsTriggers => "BOGDY_DS_TRIGGERS",
            Switch::DsHaptics => "BOGDY_DS_HAPTICS",
            Switch::DsLightbar => "BOGDY_DS_LIGHTBAR",
            Switch::DsStrengthLeft => "BOGDY_DS_TRIGGER_STRENGTH_L",
            Switch::DsStrengthRight => "BOGDY_DS_TRIGGER_STRENGTH_R",
            Switch::WeatherFix => "BOGDY_WEATHER_FIX",
            Switch::Exposure => "BOGDY_EXPOSURE",
            Switch::DiscordPresence => "VICTORY_DISCORD_PRESENCE",
            Switch::SkipIntro => "VICTORY_SKIP_INTRO",
            Switch::Ultrawide => "BOGDY_ULTRAWIDE",
            Switch::PresetPs5 => crate::preset_ps5::PRESET_PS5_VAR,
            Switch::FpsMode => "BOGDY_FPS_MODE",
            Switch::MipBias => "BOGDY_MIP_BIAS",
            Switch::MipBiasStatic => "BOGDY_MIP_BIAS_STATIC",
            Switch::ImagePreset => IMAGE_PRESET_VAR,
            Switch::HdrPaperWhite => "BOGDY_HDR_PAPER_WHITE",
            Switch::HdrPeak => "BOGDY_HDR_MAX_NITS",
            Switch::PadButton(n) => PAD_SWITCHES[n as usize],
            Switch::CpuProfile => "BOGDY_CPU_PROFILE",
            Switch::FsrFgGenerated => "BOGDY_FSR_FG_GENERATED",
            Switch::FgOwnMulti => "BOGDY_FG_OWN_MULTI",
            Switch::FgOwnMultiMinFps => "BOGDY_FG_OWN_MULTI_MIN_FPS",
            Switch::CoreV3 => "BOGDY_CORE_V3",
            Switch::CoreV3Pipelines => "BOGDY_CORE_V3_PIPELINES",
            Switch::ListFenceEarly => "BOGDY_LIST_FENCE_EARLY",
            Switch::ListFenceAlarmMb => "BOGDY_LIST_FENCE_ALARM_MB",
            Switch::FgVramReserveMb => "BOGDY_FG_VRAM_RESERVE_MB",
        }
    }

    /// The value given while the option is at default (`None`: none, the
    /// reader's own default).
    pub const fn default_value(self) -> Option<&'static str> {
        match self {
            // Adaptive triggers on, as the launch scripts gave before.
            Switch::DsTriggers => Some("1"),
            _ => None,
        }
    }
}

/// The card's maker, for the rows and choices the menu offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Vendor {
    /// Every card (or a card whose maker the menu does not sort by).
    Any,
    Amd,
}

/// The settings file's note of a resolution picked by hand in the menu: the picture mode the
/// launcher had then (`f10` without one), `none` after a picture mode pick. The start scripts
/// use a hand-picked size over the picture mode's while the launcher's mode is still that one.
pub const RESOLUTION_PICKED_KEY: &str = "resolution_picked";

/// Rows kept in the file but not offered by the menu: the title's own
/// anti-aliasing, which the upscaler overrides, and its sync interval, which
/// the layer's swap chain decides. (V3.0: the PS5 preset is a row of every
/// view now, launcher, F10 and Bogdy Menu alike.)
const MENU_HIDDEN: [&str; 2] = ["taa", "sync_interval"];

/// V3.0: the image preset's variable ([`Switch::ImagePreset`]).
pub const IMAGE_PRESET_VAR: &str = "BOGDY_IMAGE_PRESET";

/// One of V3.0's image presets: the file's rows (key, value text) it puts in
/// where the file, the launcher and the environment leave the row at default
/// (`bogdy_hle::settings`, at the start). A row the player sets wins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImagePreset {
    /// The `image_preset` choice's text.
    pub key: &'static str,
    pub sets: &'static [(&'static str, &'static str)],
}

/// "Claridad": the title's blur and lens effects off and a little more of the
/// upscaler's RCAS sharpening. Each effect off saves GPU time; nothing here
/// costs the CPU. Screen effects are translated into the shaders at start,
/// so PREPARE must see the same choice (it reads the file).
const CLARITY: &[(&str, &str)] = &[
    ("motion_blur", "off"),
    ("depth_of_field", "off"),
    ("vignette", "off"),
    ("heat_haze", "off"),
    ("upscaler_sharpening", "0.3"),
];

/// The presets, in the order of the `image_preset` choices after `off`.
pub const IMAGE_PRESETS: &[ImagePreset] = &[
    ImagePreset { key: "clarity", sets: CLARITY },
    // Clarity, plus 16x anisotropy and the trees' and imposters' detail at
    // ultra (card work). Grass distance and small-object culling stay the
    // title's: they add draw calls, and the 6-core CPU is the limit.
    ImagePreset {
        key: "clarity-trees",
        sets: &[
            ("motion_blur", "off"),
            ("depth_of_field", "off"),
            ("vignette", "off"),
            ("heat_haze", "off"),
            ("upscaler_sharpening", "0.3"),
            ("anisotropy", "16x"),
            ("tree_quality", "ultra"),
            ("imposter_quality", "ultra"),
        ],
    },
    // 3.1.1: the rows below as far as the card goes (`crate::highest::step_of`), and the title's fields
    // at each settings apply (`crate::highest::highest_value`).
    ImagePreset { key: crate::highest::HIGHEST, sets: &[("upscaler_mode", "ultra quality"), ("tex_lod_scale_global", "1.5")] },
];

/// The preset an `image_preset` value names (1 the first of [`IMAGE_PRESETS`];
/// 0, none or another number: none).
pub fn image_preset(value: Option<f64>) -> Option<&'static ImagePreset> {
    let v = value?;
    if v.is_nan() || v < 1.0 {
        return None;
    }
    IMAGE_PRESETS.get(v.round() as usize - 1)
}

/// V3.0: the trees', grass and culling rows of the title, shown by F10 on
/// its Textures page (they stay in the file's untested section, and at the
/// title's own value by default: more distance or detail costs draw calls).
pub const FOLIAGE_ROWS: &[&str] =
    &["tree_quality", "tree_tessellation_enabled", "imposter_quality", "grass_lod", "small_cull_threshold"];

/// V3.0: one of VIctory Bogdy's texture quality presets ([`Target::TexturePreset`]):
/// the file's value, and the options a pick of it sets (the file's keys and values).
/// None lowers texture detail but the one named for 8 GB cards.
pub struct TexturePreset {
    pub key: &'static str,
    pub sets: &'static [(&'static str, &'static str)],
}

/// The presets, in the order of the `texture_preset` choices.
pub const TEXTURE_PRESETS: &[TexturePreset] = &[
    TexturePreset { key: "max", sets: &[("texture_detail", "full"), ("vram_target", "88%")] },
    TexturePreset { key: "balanced", sets: &[("texture_detail", "full"), ("vram_target", "80%")] },
    TexturePreset { key: "8gb", sets: &[("texture_detail", "1 level down"), ("vram_target", "75%")] },
];

/// V3.0: what picking `value` of preset row `key` (the picture mode or the
/// texture preset) writes besides it, as the file's keys and values; empty
/// for any other row. The menu, the launcher and Bogdy Menu write the same.
pub fn preset_sets(key: &str, value: &str) -> &'static [(&'static str, &'static str)] {
    match key {
        "picture_mode" => picture_mode(value).map_or(&[], |m| m.sets),
        "texture_preset" => TEXTURE_PRESETS.iter().find(|p| p.key.eq_ignore_ascii_case(value.trim())).map_or(&[], |p| p.sets),
        _ => &[],
    }
}

/// V3.0: how prominent a row is in the views (`docs/settings-v3.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    /// Shown at once.
    Basic,
    /// Behind each view's "advanced" switch.
    Advanced,
    /// The untested fields: behind it too (F10: `BOGDY_MENU_EXPERT=1`).
    Expert,
    /// Kept in the file only ([`MENU_HIDDEN`]).
    Hidden,
}

impl Level {
    pub const fn name(self) -> &'static str {
        match self {
            Level::Basic => "basic",
            Level::Advanced => "advanced",
            Level::Expert => "expert",
            Level::Hidden => "hidden",
        }
    }
}

/// V3.0: rows whose change needs a new PREPARE ([`Setting::needs_prepare`]).
/// `mip_bias_static` is T3's row (feat/v30-t3-img).
const PREPARE_KEYS: [&str; 1] = ["mip_bias_static"];

/// The rows that each view puts behind its advanced switch (T3's fixed
/// sharpness and HDR calibration rows among them).
const ADVANCED: [&str; 21] = [
    "mip_bias_static",
    "hdr_paper_white",
    "hdr_peak_nits",
    "list_fence_early",
    "list_fence_alarm_mb",
    "fg_vram_reserve_mb",
    "fsr_fg_generated",
    "fg_own_multi",
    "fg_own_multi_min_fps",
    "cpu_profile",
    "core_v3",
    "core_v3_pipelines",
    "fsr_hudless",
    "fsr_version",
    "scaling_mode",
    "motion_blur_limit",
    "motion_blur_scale",
    "gamma",
    "panel_scale",
    "host_ray_tracing",
    "manual_mip_bias",
];

impl Target {
    /// The text of what the layer does with one of its own options left
    /// at default; `None` for a field of the title's, whose default is the
    /// title's value.
    pub const fn layer_default(self) -> Option<&'static str> {
        match self {
            Target::Field { .. } | Target::OutputSize { .. } => None,
            Target::Upscaler => Some("DLSS where the card has it, else FSR"),
            Target::UpscalerScale => Some("quality"),
            Target::Sharpening => Some("0.2"),
            Target::FrameGeneration => Some("off"),
            Target::FrameGenerator => Some("DLSS where the card has it, else FSR"),
            Target::TextureDetail => Some("full"),
            Target::FirstPerson => Some("off"),
            Target::FirstPersonFov => Some("game"),
            Target::ScreenEffect(_) => Some("on"),
            Target::DisplayMode => Some("borderless"),
            Target::Hdr => Some("auto"),
            Target::DrawScale | Target::CrowdDensity | Target::TrafficDensity | Target::PanelScale => Some("100%"),
            Target::Switch(Switch::Language) => Some("system"),
            Target::Switch(Switch::Ultrawide) => Some("auto"),
            Target::Switch(Switch::AntiLag2 | Switch::FsrHudless | Switch::AntiLag2MaxFps | Switch::Vsync | Switch::PanelShift) => Some("off"),
            Target::Switch(Switch::HostRt) => Some("hardware"),
            Target::Switch(Switch::FsrVersion) => Some("newest"),
            Target::Switch(Switch::Anisotropy) => Some("game"),
            Target::Switch(Switch::DsTriggers) => Some("on"),
            Target::Switch(Switch::DsHaptics) => Some("auto"),
            Target::Switch(Switch::DsLightbar) => Some("game"),
            Target::Switch(Switch::DsStrengthLeft) => Some("strong"),
            Target::Switch(Switch::DsStrengthRight) => Some("medium"),
            Target::Switch(Switch::WeatherFix | Switch::SkipIntro) => Some("off"),
            Target::Switch(Switch::PresetPs5) => Some("off"),
            Target::Switch(Switch::DiscordPresence | Switch::StartPicture) => Some("on"),
            Target::Switch(Switch::Exposure) => Some("0.0"),
            Target::Switch(Switch::FpsMode) => Some("off"),
            Target::Switch(Switch::MipBias) => Some("auto-soft"),
            Target::Switch(Switch::MipBiasStatic) => Some("-0.5"),
            Target::Switch(Switch::ImagePreset) => Some("off"),
            Target::Switch(Switch::HdrPaperWhite) => Some("150"),
            Target::Switch(Switch::HdrPeak) => Some("display"),
            Target::Switch(Switch::PadButton(n)) => Some(PAD_BUTTON_NAMES[n as usize]),
            Target::Switch(Switch::CpuProfile) => Some("aggressive"),
            Target::Switch(Switch::FsrFgGenerated) => Some("1"),
            Target::Switch(Switch::FgOwnMulti | Switch::CoreV3Pipelines) => Some("off"),
            Target::Switch(Switch::FgOwnMultiMinFps) => Some("30"),
            Target::Switch(Switch::CoreV3) => Some("off"),
            Target::Switch(Switch::ListFenceEarly) => Some("512"),
            // Unset, the list fence has no alarm in MB (`listfence::EARLY_ALARM_BYTES`).
            Target::Switch(Switch::ListFenceAlarmMb) => Some("off"),
            Target::Switch(Switch::FgVramReserveMb) => Some("256"),
            Target::RtPreset => Some("full"),
            Target::PictureMode => Some("custom"),
            Target::Readout => Some("launcher"),
            Target::VramTarget => Some("auto"),
            Target::TexturePreset => Some("custom"),
        }
    }

    /// Whether it sets fields of the title's settings block (else it is one
    /// of the layer's own options).
    pub const fn in_block(self) -> bool {
        match self {
            Target::Field { .. } | Target::OutputSize { .. } | Target::DrawScale => true,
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
            | Target::CrowdDensity
            | Target::TrafficDensity
            | Target::PanelScale
            | Target::Switch(_)
            | Target::RtPreset
            | Target::PictureMode
            | Target::Readout
            | Target::VramTarget
            | Target::TexturePreset => false,
        }
    }
}

/// One of the title's screen effects the layer can leave out ([`Target::ScreenEffect`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScreenEffect {
    /// Depth of field: the circle of confusion made 0 (`bogdy_gpu::shader_cache`).
    DepthOfField,
    /// The vignette of the final composite (`bogdy_gpu::shader_cache`).
    Vignette,
    /// The darker vignette when aiming or moving fast (`apps/bogdy` `hooks::aim_vignette`).
    AimVignette,
    /// The screen gradient behind the dark screen edges, in the composite and the
    /// local-exposure grid (`bogdy_gpu::shader_cache`).
    DarkEdges,
    /// Heat-haze shimmer distortion in `PS_EarlyComposite_HeatHaze_*` and
    /// `CS_*ApplyDiffusionInScattering_HeatHaze` (`bogdy_gpu::shader_cache`).
    HeatHaze,
}

/// One of VIctory Bogdy's picture modes (V2.1's): the console the launcher
/// starts the title as (`scripts/PLAY_AMD.ps1`), and the options a pick of it
/// sets, as the file's key and value. Frame generation is its own option; a
/// mode without a PC upscaler turns it off, since it needs one. The resolution
/// of each mode is also in `scripts/ENV_AMD.ps1` (`Get-BogdyPictureMode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PictureMode {
    /// The file's value, and the `picture_mode` choice's text.
    pub key: &'static str,
    /// `series-s` or `series-x`: the launcher's `--console`.
    pub console: &'static str,
    pub sets: &'static [(&'static str, &'static str)],
}

/// The modes, in the order of the `picture_mode` choices. None renders below
/// 720 lines on a 1080p or larger output.
pub const PICTURE_MODES: &[PictureMode] = &[
    PictureMode {
        key: "series-s-fsr",
        console: "series-s",
        sets: &[("resolution", "default"), ("upscaler", "fsr"), ("upscaler_mode", "quality"), ("scaling_mode", "default")],
    },
    PictureMode {
        key: "series-s",
        console: "series-s",
        sets: &[("resolution", "default"), ("upscaler", "off"), ("scaling_mode", "default"), ("frame_generation", "off")],
    },
    // Series X, 2560x1440 output, the scene at 1920x1080 (3/4) by the title's own upscaler.
    PictureMode {
        key: "1080p-to-1440p",
        console: "series-x",
        sets: &[("resolution", "2560x1440"), ("upscaler", "off"), ("scaling_mode", "3/4"), ("frame_generation", "off")],
    },
    // Series X, AMD FSR at its ultra quality ratio (0.77) into 2560x1440.
    PictureMode {
        key: "1080p-fsr",
        console: "series-x",
        sets: &[("resolution", "2560x1440"), ("upscaler", "fsr"), ("upscaler_mode", "ultra quality"), ("scaling_mode", "default")],
    },
    PictureMode {
        key: "native-1440p",
        console: "series-x",
        sets: &[("resolution", "2560x1440"), ("upscaler", "off"), ("scaling_mode", "1/1"), ("frame_generation", "off")],
    },
    PictureMode {
        key: "series-x",
        console: "series-x",
        sets: &[("resolution", "default"), ("upscaler", "off"), ("scaling_mode", "default"), ("frame_generation", "off")],
    },
];

/// The mode whose key is `key` (any case).
pub fn picture_mode(key: &str) -> Option<&'static PictureMode> {
    PICTURE_MODES.iter().find(|m| m.key.eq_ignore_ascii_case(key.trim()))
}

/// A size as one number, a [`Choice`]'s value for [`Target::OutputSize`]:
/// width x 65536 + height. Both sides are below 65536, so the number is
/// below 2^32 and an f64 holds it exactly; [`size_of`] gives the two back.
pub const fn size(width: u32, height: u32) -> f64 {
    (width as u64 * 65536 + height as u64) as f64
}

/// The width and the height of a number made by [`size`].
pub fn size_of(v: f64) -> (u32, u32) {
    let n = v as u64;
    ((n >> 16) as u32, (n & 0xFFFF) as u32)
}

/// The output sizes in the title's own fixed mode list (all 16:9). Any
/// other size of the Resolution option needs `bogdy-ultrawide`'s
/// any-resolution patches to be shown at that size.
pub const TITLE_SIZES: [(u32, u32); 5] = [
    (3840, 2160),
    (2560, 1440),
    (1920, 1080),
    (1664, 936),
    (1280, 720),
];

/// Whether the title lists `(width, height)` itself ([`TITLE_SIZES`]).
pub fn title_lists(width: u32, height: u32) -> bool {
    TITLE_SIZES.contains(&(width, height))
}

/// The largest the title's UI plane (its second set of back buffers) gets
/// for a `width` x `height` output, for the back-buffer budget: 3840x2160
/// for the sizes it lists; for any other, the size `bogdy-ultrawide` lays
/// the UI out at with default HUD scale, including the pause map adjustment
/// at native scale. On Series S the patches set the plane's target to this
/// size while `bogdy_hle` keeps `uiResolution` at 3840x2160.
pub fn ui_plane(width: u32, height: u32) -> (u32, u32) {
    if width == 0 || height == 0 || title_lists(width, height) {
        return (3840, 2160);
    }
    let (w, h) = (f64::from(width), f64::from(height));
    let mut k = (2160.0 / h)
        .max(3840.0 / w)
        .max(1.0)
        .min(16384.0 / w.max(h));
    if (k - 1.0).abs() <= 1e-3 {
        if u64::from(width) * 9 == u64::from(height) * 16 {
            return (width, height);
        }
        k = 1.01;
    }
    ((w * k).round() as u32, (h * k).round() as u32)
}

/// The size a `BOGDY_RESOLUTION`-style text names, if it is one of the
/// Resolution option's choices (case ignored, e.g. `2560x1600`).
pub fn output_choice(text: &str) -> Option<(u32, u32)> {
    let def = SETTINGS
        .iter()
        .find(|s| matches!(s.target, Target::OutputSize { .. }))?;
    def.choices
        .iter()
        .find(|c| c.text.eq_ignore_ascii_case(text.trim()))
        .map(|c| size_of(c.value))
}

/// When a changed value reaches the game.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    /// While it runs: the title does not list the field among those
    /// whose change needs a restart (`frame_settings_needs_restart_cmp`),
    /// and the change goes the way the title's own changes go (its
    /// settings manager's set, then its commit at the manager's update).
    Now,
    /// While it runs, by the title's frame reset: the title lists the
    /// field among those whose change it keeps apart
    /// (`frame_settings_needs_restart_cmp`). Its settings manager's set
    /// puts such a change into its restart-pending block and asks for a
    /// frame reset; at the next frame boundary the render thread commits
    /// the block, gives the alias pool back, runs the 48 callbacks that
    /// make the targets, pools and passes again from the current
    /// settings, and builds the pool anew (the frame reset).
    /// The change goes to the same set as one that takes
    /// effect at once.
    Reset,
    /// At the next start, for the reason given.
    Start(&'static str),
}

/// The page of the menu and the section of the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    /// Fields whose effect was read in the title's code, and the layer's
    /// own option.
    Picture,
    /// Fields the title reads whose effect on this host is not known.
    /// Offered by the menu only with `BOGDY_MENU_EXPERT=1`.
    Untested,
    /// Texture detail and filtering, and the launcher's texture room.
    Textures,
    /// The ray-tracing preset and the title's ray-tracing options.
    RayTracing,
    /// The DualSense's triggers, haptics and lightbar.
    Controller,
}

/// One value offered: its text in the file and the menu, and the number
/// stored (as the field's kind; for one of the layer's own options, as its
/// [`Target`] says).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Choice {
    pub text: &'static str,
    pub value: f64,
}

/// One option of the file and the menu.
#[derive(Debug, Clone, Copy)]
pub struct Setting {
    /// The file's key (ours, not the title's); the option's name in the log.
    pub key: &'static str,
    pub page: Page,
    pub label: &'static str,
    /// What it does, in one line.
    pub about: &'static str,
    pub target: Target,
    pub choices: &'static [Choice],
    pub when: When,
    /// An environment variable that sets the same thing and wins over
    /// the file.
    pub env: Option<&'static str>,
}

impl Setting {
    /// Parsed and preserved in settings.ini, never listed by either settings UI.
    /// V2.8 (AMD only): none since Frame Warp went; kept for the file and menu
    /// filters that ask.
    pub const fn ini_only(&self) -> bool {
        false
    }


    /// Shown read-only: never written to the file ([`Target::Readout`]).
    pub const fn read_only(&self) -> bool {
        matches!(self.target, Target::Readout)
    }

    /// The card maker the row is for ([`Vendor::Any`]: every card).
    pub const fn vendor(&self) -> Vendor {
        match self.target {
            Target::Switch(
                Switch::AntiLag2 | Switch::AntiLag2MaxFps | Switch::FsrVersion | Switch::FsrHudless | Switch::PresetPs5,
            ) => Vendor::Amd,
            _ => Vendor::Any,
        }
    }

    /// V3.0: how prominent the row is in the launcher, F10 and Bogdy Menu.
    pub fn level(&self) -> Level {
        if MENU_HIDDEN.contains(&self.key) || self.ini_only() {
            Level::Hidden
        } else if self.page == Page::Untested && !FOLIAGE_ROWS.contains(&self.key) {
            Level::Expert
        } else if ADVANCED.contains(&self.key)
            || self.key.starts_with("pad_")
            || self.key.starts_with("tex_lod_scale_")
            || (self.page == Page::RayTracing && self.key != "ray_tracing")
            // V3.0 (T3): the trees', grass and culling rows F10 shows on its Textures page.
            || FOLIAGE_ROWS.contains(&self.key)
        {
            Level::Advanced
        } else {
            Level::Basic
        }
    }

    /// V3.0: the views that show the row (`docs/settings-v3.md`): every one
    /// for a row of the menu, none for one kept in the file alone.
    pub fn views(&self) -> &'static [&'static str] {
        if self.level() == Level::Hidden { &[] } else { &["launcher", "f10", "bm"] }
    }

    /// V3.0: whether a change of the row needs a new PREPARE besides a restart
    /// (it is part of the warm pipeline cache's identity). The schema says
    /// `"prepare": true`; the launcher prepares again before the next start.
    pub fn needs_prepare(&self) -> bool {
        PREPARE_KEYS.contains(&self.key)
    }

    /// V3.0: whether the row needs hardware ray tracing (RDNA 2 on).
    pub fn needs_rt(&self) -> bool {
        self.page == Page::RayTracing || self.key == "ray_tracing" || self.key.starts_with("rt_")
    }

    /// Whether the menu offers this row on a `gpu` card: not one kept for
    /// the file alone, not one of
    /// [`MENU_HIDDEN`], and for every card or for this card's maker (an
    /// unknown maker is offered every row, as before).
    pub fn in_menu(&self, gpu: Vendor) -> bool {
        !self.ini_only()
            && !MENU_HIDDEN.contains(&self.key)
            && (gpu == Vendor::Any || self.vendor() == Vendor::Any || self.vendor() == gpu)
    }

    /// Whether the menu offers choice `i` on a `gpu` card: on AMD no DLSS
    /// upscaler or generator, and frame generation at 2x at most (FSR's);
    /// V3.0 C: 3x/4x too while `BOGDY_FSR_FG_GENERATED` or `BOGDY_FG_OWN_MULTI`
    /// allows them (experimental, off by default; [`frame_generation_warning`]).
    /// Every choice elsewhere. The file keeps any value.
    pub fn offers(&self, i: usize, gpu: Vendor) -> bool {
        self.offers_with(i, gpu, bogdy_core::fgmulti::most_generated_now())
    }

    /// [`Setting::offers`] with at most `most_generated` frames generated per
    /// frame of the title on an AMD card (1: 2x, as before).
    pub fn offers_with(&self, i: usize, gpu: Vendor, most_generated: u32) -> bool {
        if gpu != Vendor::Amd {
            return true;
        }
        let text = self.choices[i].text;
        match self.target {
            Target::Upscaler | Target::FrameGenerator => text != "dlss",
            Target::FrameGeneration => bogdy_core::fgmulti::offers_multiplier(text, most_generated),
            _ => true,
        }
    }
}

/// V3.0 C: the warning the menus show with frame generation past 2x (`es`:
/// Spanish, else English): latency, artifacts and the base rate it needs.
pub fn frame_generation_warning(es: bool) -> &'static str {
    bogdy_core::fgmulti::warning(es)
}

/// The rows the menu offers on a `gpu` card, in the table's order.
pub fn offered(gpu: Vendor) -> Vec<&'static Setting> {
    SETTINGS.iter().filter(|s| s.in_menu(gpu)).collect()
}

const fn c(text: &'static str, value: f64) -> Choice {
    Choice { text, value }
}

// Keep the INI text and the slider's numeric steps identical.
macro_rules! degrees {
    ($($angle:literal),+ $(,)?) => {
        &[$(c(stringify!($angle), $angle as f64)),+]
    };
}

const SWITCH: &[Choice] = &[c("off", 0.0), c("on", 1.0)];
/// The title's quality levels (its enum table 0x146D70D18 also has
/// Custom 4 and Special 5, which are not offered).
const QUALITY: &[Choice] = &[c("low", 0.0), c("medium", 1.0), c("high", 2.0), c("ultra", 3.0)];
const DRAW_SCALE: &[Choice] = &[
    c("20%", 0.20),
    c("30%", 0.30),
    c("40%", 0.40),
    c("50%", 0.50),
    c("60%", 0.60),
    c("70%", 0.70),
    c("80%", 0.80),
    c("90%", 0.90),
    c("100%", 1.0),
    c("125%", 1.25),
    c("150%", 1.50),
];
const PANEL_SCALES: &[Choice] = &[
    c("75%", 0.75),
    c("100%", 1.0),
    c("125%", 1.25),
    c("150%", 1.50),
    c("200%", 2.0),
];

const DENSITY_SCALE: &[Choice] = &[
    c("0%", 0.0),
    c("10%", 0.10),
    c("25%", 0.25),
    c("40%", 0.40),
    c("50%", 0.50),
    c("65%", 0.65),
    c("75%", 0.75),
    c("85%", 0.85),
    c("100%", 1.0),
    c("125%", 1.25),
    c("150%", 1.50),
];

const fn field(at: usize, kind: Kind) -> Target {
    Target::Field { at, kind }
}

const fn untested(
    key: &'static str,
    label: &'static str,
    about: &'static str,
    at: usize,
    kind: Kind,
    choices: &'static [Choice],
    when: When,
) -> Setting {
    Setting { key, page: Page::Untested, label, about, target: field(at, kind), choices, when, env: None }
}

/// A field of the title's on a page of its own (texture and ray-tracing
/// options moved out of the untested page).
const fn on_page(
    page: Page,
    key: &'static str,
    label: &'static str,
    about: &'static str,
    at: usize,
    kind: Kind,
    choices: &'static [Choice],
    when: When,
) -> Setting {
    Setting { key, page, label, about, target: field(at, kind), choices, when, env: None }
}

/// The choices of a [`Switch::PadButton`] row: every button's name.
const PAD_CHOICES: &[Choice] = &[
    c("A", 0.0),
    c("B", 1.0),
    c("X", 2.0),
    c("Y", 3.0),
    c("LB", 4.0),
    c("RB", 5.0),
    c("LS", 6.0),
    c("RS", 7.0),
    c("View", 8.0),
    c("Menu", 9.0),
    c("Up", 10.0),
    c("Down", 11.0),
    c("Left", 12.0),
    c("Right", 13.0),
];

/// A gamepad remap row (Controller page) for button `n`.
const fn pad(key: &'static str, label: &'static str, n: u8) -> Setting {
    Setting {
        key,
        page: Page::Controller,
        label,
        about: "What this gamepad button gives the game. Default: itself. Live.",
        target: Target::Switch(Switch::PadButton(n)),
        choices: PAD_CHOICES,
        when: When::Now,
        env: Some(PAD_SWITCHES[n as usize]),
    }
}

/// A read-only row of the launcher's value of `env`.
const fn readout(key: &'static str, label: &'static str, about: &'static str, env: &'static str) -> Setting {
    Setting {
        key,
        page: Page::Textures,
        label,
        about,
        target: Target::Readout,
        choices: &[],
        when: When::Start("the launcher gives it at the launch, PLAY and PREPARE alike"),
        env: Some(env),
    }
}

/// Every option: those of the file and the menu in their order there, and
/// the one given at the launch alone. Left out of the
/// title's graphics, advanced graphics and video parts: what the layer's
/// presentation decides on this host (adapter and output, the other
/// resolutions, refresh rate, the window, triple buffering) and the HDR
/// fields (the layer's swap chain is not an HDR one).
pub const SETTINGS: &[Setting] = &[
    Setting {
        key: "language",
        page: Page::Picture,
        label: "Language",
        about: "Language of these menus and the overlay (F9, loading card): auto follows Windows; English, Spanish or French.",
        target: Target::Switch(Switch::Language),
        choices: &[c("en", 0.0), c("es", 1.0), c("fr", 2.0)],
        when: When::Now,
        env: Some("BOGDY_LANGUAGE"),
    },
    Setting {
        key: "picture_mode",
        page: Page::Picture,
        label: "Picture mode",
        about: "Xbox Series S or Series X with its picture: sets console, resolution, upscaler and render size together. Series S + FSR is fastest; 1440p native is sharpest. Custom: each option as set.",
        target: Target::PictureMode,
        choices: &[
            c("series-s-fsr", 0.0),
            c("series-s", 1.0),
            c("1080p-to-1440p", 2.0),
            c("1080p-fsr", 3.0),
            c("native-1440p", 4.0),
            c("series-x", 5.0),
        ],
        when: When::Start("the console model is chosen when the game starts"),
        env: Some("VICTORY_PICTURE_MODE"),
    },
    Setting {
        key: "resolution",
        page: Page::Picture,
        label: "Resolution",
        about: "Output size: the window and everything sized from it. A size you pick here is used exactly; change the launcher's picture afterwards and its size applies again. Left alone, ultrawide takes the screen's width. The first start after a change prepares pipelines again.",
        // video.resolutionFullscreen: frame_settings_fill_device_cfg copies
        // it into the device config and takes the mode of that size from
        // the title's own fixed list ([`TITLE_SIZES`]; one not in it
        // becomes a listed one there, while the frame resets take the
        // setting as it is). rdev_init makes the window and the back
        // buffers at the config's size, once; nothing makes the back
        // buffers again for a changed size. For unlisted sizes (16:10
        // and 3440x1440), `apps/bogdy` starts `bogdy-ultrawide`'s any-resolution
        // patches for them, which put the size in the list and give the
        // camera, the UI and the render pools its aspect.
        target: Target::OutputSize { width_at: 0x654, height_at: 0x658 },
        choices: &[
            c("5120x1440", size(5120, 1440)),
            c("3840x2400", size(3840, 2400)),
            c("3840x2160", size(3840, 2160)),
            c("3840x1600", size(3840, 1600)),
            c("3440x1440", size(3440, 1440)),
            c("2560x1600", size(2560, 1600)),
            c("2560x1440", size(2560, 1440)),
            c("2560x1080", size(2560, 1080)),
            c("1920x1200", size(1920, 1200)),
            c("1920x1080", size(1920, 1080)),
            c("1680x1050", size(1680, 1050)),
            c("1664x936", size(1664, 936)),
            c("1280x800", size(1280, 800)),
            c("1280x720", size(1280, 720)),
        ],
        when: When::Start("the title makes its window and back buffers at this size once, at start"),
        env: Some("BOGDY_RESOLUTION"),
    },
    Setting {
        key: "ultrawide",
        page: Page::Picture,
        label: "Ultrawide",
        about: "Picture, HUD and menus in the screen's shape. Auto: only on screens wider than 16:9. A resolution you pick yourself is used as it is. The launcher's On or Off wins over this.",
        // apps/bogdy mods: patched into the title before it starts.
        target: Target::Switch(Switch::Ultrawide),
        choices: &[c("auto", 2.0), c("on", 1.0), c("off", 0.0)],
        when: When::Start("the title is patched for its picture shape before it starts"),
        env: Some("BOGDY_ULTRAWIDE"),
    },
    Setting {
        key: "display_mode",
        page: Page::Picture,
        label: "Window mode",
        about: "Borderless: fills the whole monitor with Direct Flip and instant Alt+Tab (default). Windowed: standard movable window with a frame. Alt+Enter toggles while playing.",
        target: Target::DisplayMode,
        choices: &[c("borderless", 1.0), c("windowed", 0.0)],
        when: When::Now,
        env: Some("BOGDY_DISPLAY_MODE"),
    },
    Setting {
        key: "hdr",
        page: Page::Picture,
        label: "HDR10",
        about: "HDR10 output (BT.2020 PQ). Auto (default): on only when Windows HDR is on for your display; SDR otherwise.",
        target: Target::Hdr,
        choices: &[c("auto", 2.0), c("off", 0.0), c("on", 1.0)],
        when: When::Start("the title queries HDR capability once at startup"),
        env: Some("BOGDY_HDR"),
    },
    // V3.0: HDR10 calibration, read once at the start.
    Setting {
        key: "hdr_paper_white",
        page: Page::Picture,
        label: "HDR paper white",
        about: "HDR10 only: brightness in nits of the menus, HUD and other white text. 150 by default; 203 is the HDR reference.",
        target: Target::Switch(Switch::HdrPaperWhite),
        choices: &[
            c("80", 80.0),
            c("100", 100.0),
            c("150", 150.0),
            c("203", 203.0),
            c("250", 250.0),
            c("300", 300.0),
            c("400", 400.0),
            c("500", 500.0),
        ],
        when: When::Start("the swap chain's HDR is set up once"),
        env: Some("BOGDY_HDR_PAPER_WHITE"),
    },
    Setting {
        key: "hdr_peak_nits",
        page: Page::Picture,
        label: "HDR peak brightness",
        about: "HDR10 only: the brightest the game aims for, in nits. Default: what Windows reports for your display. Lower it if highlights clip.",
        target: Target::Switch(Switch::HdrPeak),
        choices: &[
            c("400", 400.0),
            c("600", 600.0),
            c("800", 800.0),
            c("1000", 1000.0),
            c("1500", 1500.0),
            c("2000", 2000.0),
            c("4000", 4000.0),
        ],
        when: When::Start("the title queries the display's HDR once at startup"),
        env: Some("BOGDY_HDR_MAX_NITS"),
    },
    Setting {
        key: "frame_rate",
        page: Page::Picture,
        label: "Frame-rate cap",
        about: "Frames a second the title aims for: the frame interval it asks for and the least step of its game clock. Unlimited asks for 240 (above 60).",
        // video.frameRateLimit: frame_settings_apply_display_q makes the
        // target interval and the game timer's least step from it at
        // every apply. A true zero is not passed on: the title divides by
        // it, so unlimited is 240 (V2.1's).
        target: field(0x660, Kind::U32),
        choices: &[c("20", 20.0), c("30", 30.0), c("40", 40.0), c("60", 60.0), c("120", 120.0), c("unlimited", 240.0)],
        when: When::Now,
        env: Some("BOGDY_FRAME_RATE"),
    },
    Setting {
        key: "vsync",
        page: Page::Picture,
        label: "V-Sync",
        about: "Presents at the display's refresh (no tearing, caps at the refresh rate). Off (default): presents at once, tearing allowed where the display can.",
        target: Target::Switch(Switch::Vsync),
        choices: &[c("off", 0.0), c("on", 1.0)],
        when: When::Start("the swap chain's present interval is read once"),
        env: Some("BOGDY_VSYNC"),
    },
    Setting {
        key: "antilag2_max_fps",
        page: Page::Picture,
        label: "Anti-Lag 2 frame limit",
        about: "AMD driver frame limit while Anti-Lag 2 is on (off: none). Has no effect with Anti-Lag 2 off.",
        target: Target::Switch(Switch::AntiLag2MaxFps),
        choices: &[c("off", 0.0), c("30", 30.0), c("40", 40.0), c("60", 60.0), c("90", 90.0), c("120", 120.0), c("144", 144.0)],
        when: When::Now,
        env: Some("VICTORY_ANTILAG2_MAX_FPS"),
    },
    Setting {
        key: "upscaler",
        page: Page::Picture,
        label: "Upscaler",
        about: "Game Default (TAAU) uses the game's upscaler. At 1920x1080 it renders at 1280x720. Select DLSS, FSR or XeSS to change the render scale.",
        target: Target::Upscaler,
        choices: &[c("off", 0.0), c("dlss", 1.0), c("fsr", 2.0), c("xess", 3.0)],
        when: When::Reset,
        env: Some("BOGDY_UPSCALER"),
    },
    Setting {
        key: "upscaler_mode",
        page: Page::Picture,
        label: "Upscaler mode",
        about: "Native uses DLAA with DLSS. Series S supports up to 2560x1440 (experimental). At 1920x1080, Quality renders at 1280x720.",
        target: Target::UpscalerScale,
        choices: &[
            c("native", 1.0),
            c("ultra quality", 0.77),
            // V3.0, never the default: 12.6% fewer pixels than 0.77 (AUDIT-GPU-FSR-RT-SHADERS #3).
            c("high quality", 0.72),
            c("quality", 2.0 / 3.0),
            c("balanced", 0.58),
            c("performance", 0.5),
            c("ultra performance", 1.0 / 3.0),
        ],
        when: When::Reset,
        env: Some("BOGDY_UPSCALER_SCALE"),
    },
    Setting {
        key: "upscaler_sharpening",
        page: Page::Picture,
        label: "Upscaler sharpening",
        about: "Sharpening strength for the upscaled picture (off to 1.0): runs AMD RCAS or CAS under DLSS, FSR's own RCAS under FSR, none with the title's own upscaler.",
        target: Target::Sharpening,
        choices: &[
            c("off", 0.0),
            c("0.1", 0.1),
            c("0.2", 0.2),
            c("0.3", 0.3),
            c("0.4", 0.4),
            c("0.5", 0.5),
            c("0.6", 0.6),
            c("0.7", 0.7),
            c("0.8", 0.8),
            c("0.9", 0.9),
            c("1", 1.0),
        ],
        when: When::Now,
        env: Some("BOGDY_SHARPENING"),
    },
    Setting {
        key: "frame_generation",
        page: Page::Picture,
        label: "Frame generation",
        about: "Pictures generated between the title's frames: on a Radeon one to each (2x), by AMD FSR or Intel XeSS. Needs FSR or XeSS upscaling. 3x/4x only with the Bogdy generator (experimental) or the experimental V3.0 C switches (BOGDY_FG_OWN_MULTI, BOGDY_FSR_FG_GENERATED): more artifacts, no lower latency, needs a 30 fps base or more (under 30 it goes to 2x by itself).",
        target: Target::FrameGeneration,
        choices: &[c("off", 0.0), c("2x", 1.0), c("3x", 2.0), c("4x", 3.0), c("6x", 5.0)],
        when: When::Now,
        env: Some("BOGDY_FRAME_GENERATION"),
    },
    Setting {
        key: "frame_generator",
        page: Page::Picture,
        label: "Frame generator",
        about: "What generates the pictures between the title's frames: AMD FSR (2x on any Radeon), Intel XeSS (2x; libxess_fg.dll + libxell.dll in xess\\ beside bogdy.exe; takes effect on restart) or Bogdy (experimental: the engine's own 3x/4x over FSR, from a 30 fps base; under 30 it goes to 2x by itself; takes effect on restart).",
        target: Target::FrameGenerator,
        choices: &[c("dlss", 1.0), c("fsr", 2.0), c("xess", 3.0), c("bogdy", 4.0)],
        when: When::Now,
        env: Some("BOGDY_FRAME_GENERATOR"),
    },
    Setting {
        key: "antilag2",
        page: Page::Picture,
        label: "AMD Anti-Lag 2",
        about: "The driver starts each frame's game tick as late as the card can take it, so input shows sooner. AMD cards. V1.4 measured a frame-rate cost.",
        target: Target::Switch(Switch::AntiLag2),
        choices: SWITCH,
        when: When::Now,
        env: Some("VICTORY_ANTILAG2"),
    },
    Setting {
        key: "fsr_version",
        page: Page::Picture,
        label: "FSR version",
        about: "The FSR upscaler the runtime makes: the newest it offers (default), 4 (upscaling on RX 6000 and newer; FSR 4 frame generation is RX 9000 only) or 3.1 (any card).",
        target: Target::Switch(Switch::FsrVersion),
        choices: &[c("4", 4.0), c("3.1", 3.1)],
        when: When::Start("FSR reads it when it makes its context"),
        env: Some("BOGDY_FSR_VERSION"),
    },
    Setting {
        key: "fsr_hudless",
        page: Page::Picture,
        label: "FSR FG without HUD",
        about: "FSR frame generation is given the picture before the HUD, so the HUD does not ghost. AMD cards, test option.",
        target: Target::Switch(Switch::FsrHudless),
        choices: SWITCH,
        when: When::Start("the frame generator is set up with it once"),
        env: Some("BOGDY_FSR_HUDLESS"),
    },
    // V3.0: the switches of T2 (CPU), T7 (frame generation) and T8 (memory
    // core), rows of every view (advanced). Their readers take the text
    // through `bogdy_core::switches::var`, so the rows bind once those
    // branches are in.
    Setting {
        key: "fsr_fg_generated",
        page: Page::Picture,
        label: "FSR frames per real one",
        about: "Experimental: frames AMD FSR generates itself between two real ones (1 = 2x, 2 = 3x, 3 = 4x). More than 1 lets frame generation offer 3x/4x: more artifacts, no lower latency, needs a 30 fps base or more (under 30 it goes to 2x by itself).",
        target: Target::Switch(Switch::FsrFgGenerated),
        choices: &[c("1", 1.0), c("2", 2.0), c("3", 3.0)],
        when: When::Start("the frame generator is set up with it once"),
        env: Some("BOGDY_FSR_FG_GENERATED"),
    },
    Setting {
        key: "fg_own_multi",
        page: Page::Picture,
        label: "Bogdy 3x/4x frame generation (engine)",
        about: "Experimental, Bogdy generator: the engine adds its own frames over FSR's 2x to give 3x/4x. Lets frame generation offer 3x/4x: more artifacts, no lower latency, needs a 30 fps base or more (under 30 it goes to 2x by itself).",
        target: Target::Switch(Switch::FgOwnMulti),
        choices: SWITCH,
        when: When::Start("the frame generator is set up with it once"),
        env: Some("BOGDY_FG_OWN_MULTI"),
    },
    Setting {
        key: "fg_own_multi_min_fps",
        page: Page::Picture,
        label: "3x/4x least base FPS",
        about: "Below this base frame rate the engine's own 3x/4x goes back to 2x (back on 10% above it).",
        target: Target::Switch(Switch::FgOwnMultiMinFps),
        choices: &[c("30", 30.0), c("40", 40.0), c("50", 50.0), c("60", 60.0), c("70", 70.0)],
        when: When::Start("the frame generator is set up with it once"),
        env: Some("BOGDY_FG_OWN_MULTI_MIN_FPS"),
    },
    Setting {
        key: "cpu_profile",
        page: Page::Picture,
        label: "CPU profile",
        about: "Aggressive (default): all of V3.0's CPU changes, including the stronger ones (more worker threads, work submitted ahead); measured best in play. Safe: only the changes that do the same work in less time.",
        target: Target::Switch(Switch::CpuProfile),
        choices: &[c("safe", 0.0), c("aggressive", 1.0)],
        when: When::Start("the CPU changes are set up once, at start"),
        env: Some("BOGDY_CPU_PROFILE"),
    },
    Setting {
        key: "core_v3",
        page: Page::Picture,
        label: "Memory core V3 (experimental)",
        about: "Experimental. Off (default): the proven memory core, measured best in play. On: V3.0's new core, one budget for the card (it used more card memory in tests).",
        target: Target::Switch(Switch::CoreV3),
        choices: SWITCH,
        when: When::Start("the memory core is made once, at start"),
        env: Some("BOGDY_CORE_V3"),
    },
    Setting {
        key: "core_v3_pipelines",
        page: Page::Picture,
        label: "Core V3: pipelines ahead",
        about: "Experimental, with the V3 core on: makes the pipelines ahead of time; the rest are made when first drawn (check trees and explosions).",
        target: Target::Switch(Switch::CoreV3Pipelines),
        choices: SWITCH,
        when: When::Start("the memory core is made once, at start"),
        env: Some("BOGDY_CORE_V3_PIPELINES"),
    },
    Setting {
        key: "list_fence_early",
        page: Page::Textures,
        label: "Early list release",
        about: "How many command lists may wait before the engine gives finished ones back early (0 = off, only the last resort). Default 512.",
        target: Target::Switch(Switch::ListFenceEarly),
        choices: &[c("0", 0.0), c("256", 256.0), c("512", 512.0), c("1024", 1024.0)],
        when: When::Start("the list fence is set up once, at start"),
        env: Some("BOGDY_LIST_FENCE_EARLY"),
    },
    Setting {
        key: "list_fence_alarm_mb",
        page: Page::Textures,
        label: "Early list release (MB)",
        about: "MB waiting on command lists from which the early release no longer needs the card's memory to be short. Off by default: no limit in MB.",
        target: Target::Switch(Switch::ListFenceAlarmMb),
        choices: &[c("256", 256.0), c("512", 512.0), c("1024", 1024.0)],
        when: When::Start("the list fence is set up once, at start"),
        env: Some("BOGDY_LIST_FENCE_ALARM_MB"),
    },
    Setting {
        key: "fg_vram_reserve_mb",
        page: Page::Textures,
        label: "Frame generation memory reserve",
        about: "MB of card memory kept back from the textures for frame generation (0 = off). Default 256.",
        target: Target::Switch(Switch::FgVramReserveMb),
        choices: &[c("0", 0.0), c("128", 128.0), c("256", 256.0), c("384", 384.0), c("512", 512.0)],
        when: When::Start("the card memory target is worked out once, at start"),
        env: Some("BOGDY_FG_VRAM_RESERVE_MB"),
    },
    Setting {
        key: "exposure",
        page: Page::Picture,
        label: "Exposure (EV)",
        about: "Brightness offset of the finished picture, -2.0 to +2.0 EV. Live. 0.0 (default) leaves the picture as the game makes it.",
        target: Target::Switch(Switch::Exposure),
        choices: &[
            c("-2.0", -2.0),
            c("-1.5", -1.5),
            c("-1.0", -1.0),
            c("-0.75", -0.75),
            c("-0.5", -0.5),
            c("-0.25", -0.25),
            c("0.0", 0.0),
            c("+0.25", 0.25),
            c("+0.5", 0.5),
            c("+0.75", 0.75),
            c("+1.0", 1.0),
            c("+1.5", 1.5),
            c("+2.0", 2.0),
        ],
        when: When::Now,
        env: Some("BOGDY_EXPOSURE"),
    },
    // V3.0: an image preset over the rows the player leaves at default.
    Setting {
        key: "image_preset",
        page: Page::Picture,
        label: "Image preset",
        about: "Highest: best picture known to work on Radeon, as far as its memory allows; costs FPS. Clarity: no motion blur, depth of field, vignette or haze, sharpening 0.3. Clarity-trees: also 16x and ultra trees.",
        target: Target::Switch(Switch::ImagePreset),
        choices: &[c("off", 0.0), c("clarity", 1.0), c("clarity-trees", 2.0), c("highest", 3.0)],
        when: When::Start("its options and screen effects go in once, at start"),
        env: Some(IMAGE_PRESET_VAR),
    },
    // V2.8, AMD only: the PS5 preset (quality). V3.0: a row of every view
    // (launcher, F10, Bogdy Menu); off is written as off. BOGDY_PRESET_PS5 is
    // an old launcher's suggestion; VICTORY_FORCE_<KEY> forces it.
    // (With BOGDY_SETTINGS_SINGLE_SOURCE=0, V2.8's rule plus T3's: the
    // variable fixes the row both ways and the launcher's silence is off.)
    Setting {
        key: crate::preset_ps5::PRESET_KEY,
        page: Page::Picture,
        label: "PS5 preset (quality)",
        about: "AMD only: raises shadows, lighting, water, GI and ray-tracing structure to a PS5 Pro-like quality level, never lowering anything. Costs FPS and card memory. Off by default.",
        target: Target::Switch(Switch::PresetPs5),
        choices: &[c("off", 0.0), c("ps5", 1.0)],
        when: When::Start("its fields go in once, when the title first applies its settings"),
        env: Some(crate::preset_ps5::PRESET_PS5_VAR),
    },
    Setting {
        key: "fps_mode",
        page: Page::Picture,
        label: "FPS mode",
        about: "On: 60% of people and cars, cheaper local shadows, reflections, mirrors, tiny objects culled. Max: about 40%. Off (default): the game as set.",
        target: Target::Switch(Switch::FpsMode),
        choices: &[c("off", 0.0), c("on", 1.0), c("max", 2.0)],
        when: When::Start("FPS mode's options go in at the title's first apply"),
        env: Some("BOGDY_FPS_MODE"),
    },
    Setting {
        key: "texture_detail",
        page: Page::Picture,
        label: "Texture detail",
        about: "Streamed textures one or two levels coarser than the title asks for, at every distance: each level down takes about three quarters off the nearest textures' memory on the card. For a card whose memory fills (the VRAM row of the panel, F9).",
        target: Target::TextureDetail,
        choices: &[c("full", 0.0), c("1 level down", 1.0), c("2 levels down", 2.0)],
        when: When::Now,
        env: Some("BOGDY_TEXTURE_DETAIL"),
    },
    Setting {
        key: "depth_of_field",
        page: Page::Picture,
        label: "Depth of field",
        about: "Experimental. Off: no depth-of-field blur, everything stays in focus.",
        target: Target::ScreenEffect(ScreenEffect::DepthOfField),
        choices: SWITCH,
        when: When::Start("the title's shaders are translated with it once, at start"),
        env: Some("BOGDY_DEPTH_OF_FIELD"),
    },
    Setting {
        key: "first_person",
        page: Page::Picture,
        label: "First-person view",
        about: "Switches to the character's view on foot and while driving. F7 also toggles it. Game build 1.0.2.1 only.",
        target: Target::FirstPerson,
        choices: SWITCH,
        when: When::Now,
        env: Some("BOGDY_FIRST_PERSON"),
    },
    Setting {
        key: "first_person_fov",
        page: Page::Picture,
        label: "First-person FOV",
        about: "Base horizontal field of view at 16:9. Zoom still works.",
        target: Target::FirstPersonFov,
        choices: degrees![
            70, 71, 72, 73, 74, 75, 76, 77, 78, 79,
            80, 81, 82, 83, 84, 85, 86, 87, 88, 89,
            90, 91, 92, 93, 94, 95, 96, 97, 98, 99,
            100, 101, 102, 103, 104, 105, 106, 107, 108, 109,
            110, 111, 112, 113, 114, 115, 116, 117, 118, 119, 120,
        ],
        when: When::Now,
        env: None,
    },
    Setting {
        key: "vignette",
        page: Page::Picture,
        label: "Vignette",
        about: "Experimental. Off: the corners of the picture are not darkened (the final pass runs a little slower).",
        target: Target::ScreenEffect(ScreenEffect::Vignette),
        choices: SWITCH,
        when: When::Start("the title's shaders are translated with it once, at start"),
        env: Some("BOGDY_VIGNETTE"),
    },
    Setting {
        key: "aim_vignette",
        page: Page::Picture,
        label: "Aim and speed vignette",
        about: "Experimental, game build 1.0.2.1 only. Off: no dark vignette when aiming or moving fast; the exposure then stays as it is too.",
        target: Target::ScreenEffect(ScreenEffect::AimVignette),
        choices: SWITCH,
        when: When::Start("the title's code is patched for it once, before it runs"),
        env: Some("BOGDY_AIM_VIGNETTE"),
    },
    Setting {
        key: "weather_fix",
        page: Page::Picture,
        label: "Dynamic weather fix",
        about: "Experimental. On: the weather changes over time and with the seasons again instead of staying stuck. Off (default): the game as it is.",
        target: Target::Switch(Switch::WeatherFix),
        choices: &[c("off", 0.0), c("on", 1.0)],
        when: When::Start("the title's code is patched for it once, before it runs"),
        env: Some("BOGDY_WEATHER_FIX"),
    },
    Setting {
        key: "discord_presence",
        page: Page::Picture,
        label: "Discord Rich Presence",
        about: "Shows on your Discord profile that you play BY BOGDY 6 PC EDITION. Local only: it speaks to the Discord app on this PC through its pipe (needs PowerShell 7), no other network.",
        // bogdy_hle::discord: the engine owns the presence while the title
        // runs (the launcher sets none); VICTORY_DISCORD_PRESENCE=0 wins.
        target: Target::Switch(Switch::DiscordPresence),
        choices: SWITCH,
        when: When::Now,
        env: Some("VICTORY_DISCORD_PRESENCE"),
    },
    Setting {
        key: "skip_intro",
        page: Page::Picture,
        label: "Skip intro videos",
        about: "The opening videos at start end at once and the game goes straight on: the boot video, or the videos named in VICTORY_SKIP_INTRO_LIST. Videos in the game (TV, phone, cutscenes) always play.",
        // bogdy_hle::modules::bink: read when each video opens, and the
        // intro plays before the menu can open.
        target: Target::Switch(Switch::SkipIntro),
        choices: SWITCH,
        when: When::Start("the intro videos play at start, before the menu can open"),
        env: Some("VICTORY_SKIP_INTRO"),
    },
    Setting {
        key: "dark_edges",
        page: Page::Picture,
        label: "Dark screen edges",
        about: "Experimental, partial: if square blocks show, turn it back on. Off: the top, bottom and sides are not darkened.",
        target: Target::ScreenEffect(ScreenEffect::DarkEdges),
        choices: SWITCH,
        when: When::Start("the title's shaders are translated with it once, at start"),
        env: Some("BOGDY_DARK_EDGES"),
    },
    Setting {
        key: "heat_haze",
        page: Page::Picture,
        label: "Heat haze",
        about: "Experimental. Off: skips heat shimmer distortion while keeping sky and atmosphere intact.",
        target: Target::ScreenEffect(ScreenEffect::HeatHaze),
        choices: SWITCH,
        when: When::Start("the title's shaders are translated with it once, at start"),
        env: Some("BOGDY_HEAT_HAZE"),
    },
    Setting {
        key: "draw_scale",
        page: Page::Picture,
        label: "Draw distance scale",
        about: "Scales object and grass detail distances and raises small-object culling below 100% to cut CPU draw calls live.",
        target: Target::DrawScale,
        choices: DRAW_SCALE,
        when: When::Now,
        env: Some("BOGDY_DRAW_SCALE"),
    },
    Setting {
        key: "crowd_density",
        page: Page::Picture,
        label: "Crowd density",
        about: "Scales ambient pedestrian and scenario spawn density live (0% to 150%) to cut CPU AI and draw load (1.0.2.1).",
        target: Target::CrowdDensity,
        choices: DENSITY_SCALE,
        when: When::Now,
        env: Some("BOGDY_CROWD_DENSITY"),
    },
    Setting {
        key: "traffic_density",
        page: Page::Picture,
        label: "Traffic density",
        about: "Scales road and parked vehicle spawn density live (0% to 150%) to cut CPU simulation and draw load (1.0.2.1).",
        target: Target::TrafficDensity,
        choices: DENSITY_SCALE,
        when: When::Now,
        env: Some("BOGDY_TRAFFIC_DENSITY"),
    },
    Setting {
        key: "scaling_mode",
        page: Page::Picture,
        label: "Native render scale",
        about: "The title's own render size as a part of the output size; while DLSS or FSR upscales its size is used instead.",
        // advancedGraphics.scalingMode: frame_render_ratio_by_mode_q.
        target: field(0x594, Kind::I32),
        choices: &[
            c("1/1", 0.0),
            c("1/2", 1.0),
            c("2/3", 2.0),
            c("3/4", 3.0),
            c("4/5", 4.0),
            c("5/6", 5.0),
            c("7/8", 6.0),
            c("9/10", 7.0),
            c("11/12", 8.0),
            c("14/15", 9.0),
            c("29/30", 10.0),
        ],
        when: When::Reset,
        env: None,
    },
    Setting {
        key: "taa",
        page: Page::Picture,
        label: "Temporal anti-aliasing",
        about: "The title's temporal anti-aliasing: 0 turns it off, above 0 on (1 is the title's default).",
        // graphics.taa: frame_settings_apply_sharpen_taa_fsr (> 0, == 1).
        target: field(0x4CC, Kind::I32),
        choices: &[c("0", 0.0), c("1", 1.0), c("2", 2.0)],
        when: When::Reset,
        env: None,
    },
    Setting {
        key: "motion_blur",
        page: Page::Picture,
        label: "Motion blur",
        about: "The title's motion blur.",
        // advancedGraphics.motionBlur: frame_settings_apply_motion_blur.
        target: field(0x56C, Kind::Bool),
        choices: SWITCH,
        when: When::Reset,
        env: None,
    },
    Setting {
        key: "motion_blur_limit",
        page: Page::Picture,
        label: "Motion blur limit",
        about: "Longest blur, the limit of the motion blur's length (the title's default is 16).",
        // advancedGraphics.motionBlurLimit: read every frame by
        // frame_settings_apply_motion_blur.
        target: field(0x570, Kind::F32),
        choices: &[c("4", 4.0), c("8", 8.0), c("12", 12.0), c("16", 16.0), c("24", 24.0), c("32", 32.0)],
        when: When::Now,
        env: None,
    },
    Setting {
        key: "motion_blur_scale",
        page: Page::Picture,
        label: "Motion blur scale",
        about: "Strength of the motion blur, a factor on its length (the title's default is 1).",
        target: field(0x574, Kind::F32),
        choices: &[c("0.25", 0.25), c("0.5", 0.5), c("0.75", 0.75), c("1", 1.0), c("1.5", 1.5), c("2", 2.0)],
        when: When::Now,
        env: None,
    },
    Setting {
        key: "gamma",
        page: Page::Picture,
        label: "Gamma",
        about: "The picture's gamma, 2.4 at the title's default of 15 (gamma x 0.0533 + 1.6).",
        // graphics.gamma: frame_render_settings_init_q at the renderer's
        // start, and frame_settings_listener_gamma_q, a listener of the
        // settings manager's, at every apply that changes it.
        target: field(0x490, Kind::U32),
        choices: &[
            c("0", 0.0), c("1", 1.0), c("2", 2.0), c("3", 3.0), c("4", 4.0), c("5", 5.0), c("6", 6.0), c("7", 7.0),
            c("8", 8.0), c("9", 9.0), c("10", 10.0), c("11", 11.0), c("12", 12.0), c("13", 13.0), c("14", 14.0),
            c("15", 15.0), c("16", 16.0), c("17", 17.0), c("18", 18.0), c("19", 19.0), c("20", 20.0), c("21", 21.0),
            c("22", 22.0), c("23", 23.0), c("24", 24.0), c("25", 25.0), c("26", 26.0), c("27", 27.0), c("28", 28.0),
            c("29", 29.0), c("30", 30.0),
        ],
        when: When::Now,
        env: None,
    },
    Setting {
        key: "sync_interval",
        page: Page::Picture,
        label: "Sync interval",
        about: "Display refreshes a frame; it sets the frame rate only while the frame-rate cap is 0.",
        // video.vSync: frame_settings_target_fps.
        target: field(0x664, Kind::U32),
        choices: &[c("1", 1.0), c("2", 2.0), c("3", 3.0), c("4", 4.0)],
        when: When::Reset,
        env: None,
    },
    Setting {
        key: "panel_scale",
        page: Page::Picture,
        label: "Performance overlay size",
        about: "Resize the F9 performance overlay and its text. Large sizes shrink to fit the screen.",
        target: Target::PanelScale,
        choices: PANEL_SCALES,
        when: When::Now,
        env: Some("BOGDY_PANEL_SCALE"),
    },
    Setting {
        key: "panel_shift",
        page: Page::Picture,
        label: "F9 panel shift (OLED)",
        about: "Moves the F9 panel a few pixels every 3 minutes so an OLED screen keeps no mark of it. Off by default.",
        target: Target::Switch(Switch::PanelShift),
        choices: SWITCH,
        when: When::Now,
        env: Some("BOGDY_PANEL_SHIFT"),
    },
    Setting {
        key: "start_picture",
        page: Page::Picture,
        label: "Start picture",
        about: "The BOGDY VI picture with its loading bar while the game starts, until its first screen is there. It makes the start no longer. On by default.",
        target: Target::Switch(Switch::StartPicture),
        choices: SWITCH,
        when: When::Start("it shows once, at start"),
        env: Some("BOGDY_SPLASH"),
    },
    Setting {
        key: "anisotropy",
        page: Page::Textures,
        label: "Anisotropic filtering",
        about: "Least anisotropy of the title's anisotropic samplers: sharper ground and roads at an angle. Default: the title's own.",
        target: Target::Switch(Switch::Anisotropy),
        choices: &[c("2x", 2.0), c("4x", 4.0), c("8x", 8.0), c("16x", 16.0)],
        when: When::Start("samplers are made with it once"),
        env: Some("BOGDY_ANISOTROPY"),
    },
    // V3.0: the texture LOD bias with an upscaler (`bogdy_gpu::mip_bias`).
    Setting {
        key: "mip_bias",
        page: Page::Textures,
        label: "Texture sharpness (upscaler)",
        about: "Sharper textures with FSR/XeSS: auto-soft (default) adds log2(render/output), never past FSR's own advice; auto goes to it. No upscaler: nothing.",
        target: Target::Switch(Switch::MipBias),
        choices: &[c("off", 0.0), c("auto-soft", 1.0), c("auto", 2.0)],
        when: When::Start("samplers are made with it"),
        env: Some("BOGDY_MIP_BIAS"),
    },
    Setting {
        key: "mip_bias_static",
        page: Page::Textures,
        label: "Texture sharpness (fixed)",
        about: "A fixed sharper level for the shaders' built-in samplers (-0.5 by default; off: the game's). A change prepares pipelines again (PREPARE).",
        target: Target::Switch(Switch::MipBiasStatic),
        choices: &[c("off", 0.0), c("-0.25", -0.25), c("-0.5", -0.5), c("-0.75", -0.75), c("-1", -1.0)],
        when: When::Start("pipelines are built with it; it is part of the pipeline cache"),
        env: Some("BOGDY_MIP_BIAS_STATIC"),
    },
    // V3.0: one texture quality control (a preset) and an editable memory
    // target, the same row in the launcher, F10 and Bogdy Menu.
    Setting {
        key: "texture_preset",
        page: Page::Textures,
        label: "Texture quality",
        about: "Sets texture detail and the card memory target together. Max: full textures, 88% target. Balanced: full textures, 80%. 8 GB: one level coarser, 75%, for 8 GB cards. Custom (default): each row as set.",
        target: Target::TexturePreset,
        choices: &[c("max", 0.0), c("balanced", 1.0), c("8gb", 2.0)],
        when: When::Now,
        env: None,
    },
    Setting {
        key: "vram_target",
        page: Page::Textures,
        label: "Card memory target",
        about: "Share of the card's memory budget the layer aims to stay under: lower keeps more room free and drops cached fine texture levels sooner. Live. Default: the engine's (88% on Radeon).",
        target: Target::VramTarget,
        choices: &[
            c("60%", 60.0),
            c("70%", 70.0),
            c("75%", 75.0),
            c("80%", 80.0),
            c("85%", 85.0),
            c("88%", 88.0),
            c("90%", 90.0),
            c("95%", 95.0),
        ],
        when: When::Now,
        env: Some("BOGDY_VRAM_TARGET_PCT"),
    },
    readout("kept_mips", "Kept texture levels", "MB of fine texture levels kept on the card (launcher's VRAM saving).", "BOGDY_KEPT_MIPS_MB"),
    readout("inflate_cache", "Inflate cache", "MB of decompressed data kept in RAM (launcher).", "BOGDY_INFLATE_CACHE_MB"),
    Setting {
        key: "ray_tracing",
        // On the first page, as in V2.1's engine menu (F10 now): the player sees it without
        // tabbing over (test3: "no ray tracing in F10"). The detail rows
        // stay on the ray-tracing page.
        page: Page::Picture,
        label: "Ray tracing preset",
        about: "Off: the title's ray-traced shadows at their lowest. Lite: sun shadows medium, the rest low. Both refit moving objects every other frame. Full: the title's own (default).",
        target: Target::RtPreset,
        choices: &[c("off", 0.0), c("lite", 1.0), c("full", 2.0)],
        when: When::Start("the title reads its ray-tracing options at its first apply"),
        env: Some("BOGDY_RT_PRESET"),
    },
    Setting {
        key: "host_ray_tracing",
        page: Page::RayTracing,
        label: "Ray tracing (host)",
        about: "Hardware (default): the host traces the rays. Off: lowest ray-tracing preset on Radeon RDNA 2 and later; elsewhere, no ray-traced shadows.",
        target: Target::Switch(Switch::HostRt),
        choices: &[c("hardware", 1.0), c("off", 0.0)],
        when: When::Start("the host decides once, when ray tracing is first made"),
        env: Some("BOGDY_RT"),
    },
    Setting {
        key: "ds_triggers",
        page: Page::Controller,
        label: "DualSense triggers",
        about: "Adaptive trigger effects on a DualSense: on (default), off, or auto (the title's).",
        target: Target::Switch(Switch::DsTriggers),
        choices: &[c("on", 1.0), c("off", 0.0), c("auto", 2.0)],
        when: When::Start("the pad reads it when it starts"),
        env: Some("BOGDY_DS_TRIGGERS"),
    },
    Setting {
        key: "ds_haptics",
        page: Page::Controller,
        label: "DualSense haptics",
        about: "Haptic feedback from the game's rumble on a DualSense: auto (default), on or off.",
        target: Target::Switch(Switch::DsHaptics),
        choices: &[c("auto", 2.0), c("on", 1.0), c("off", 0.0)],
        when: When::Start("the pad reads it when it starts"),
        env: Some("BOGDY_DS_HAPTICS"),
    },
    Setting {
        key: "ds_lightbar",
        page: Page::Controller,
        label: "DualSense lightbar",
        about: "Lightbar colour of a DualSense. Default: the game's own.",
        target: Target::Switch(Switch::DsLightbar),
        choices: &[c("blue", 0.0), c("red", 1.0), c("amber", 2.0), c("magenta", 3.0), c("white", 4.0), c("off", 5.0)],
        when: When::Start("the pad reads it when it starts"),
        env: Some("BOGDY_DS_LIGHTBAR"),
    },
    Setting {
        key: "ds_strength_left",
        page: Page::Controller,
        label: "Left trigger strength",
        about: "Strength of the left trigger's effects on a DualSense: strong (default), medium, weak or off.",
        target: Target::Switch(Switch::DsStrengthLeft),
        choices: &[c("strong", 0.0), c("medium", 1.0), c("weak", 2.0), c("off", 3.0)],
        when: When::Now,
        env: Some("BOGDY_DS_TRIGGER_STRENGTH_L"),
    },
    Setting {
        key: "ds_strength_right",
        page: Page::Controller,
        label: "Right trigger strength",
        about: "Strength of the right trigger's effects on a DualSense: medium (default), strong, weak or off.",
        target: Target::Switch(Switch::DsStrengthRight),
        choices: &[c("medium", 1.0), c("strong", 0.0), c("weak", 2.0), c("off", 3.0)],
        when: When::Now,
        env: Some("BOGDY_DS_TRIGGER_STRENGTH_R"),
    },
    // Gamepad remaps (V2.1's VICTORY_PAD_*): the reader reloads at every change.
    pad("pad_a", "Gamepad A", 0),
    pad("pad_b", "Gamepad B", 1),
    pad("pad_x", "Gamepad X", 2),
    pad("pad_y", "Gamepad Y", 3),
    pad("pad_lb", "Gamepad LB", 4),
    pad("pad_rb", "Gamepad RB", 5),
    pad("pad_ls", "Gamepad left stick click", 6),
    pad("pad_rs", "Gamepad right stick click", 7),
    pad("pad_view", "Gamepad View", 8),
    pad("pad_menu", "Gamepad Menu", 9),
    pad("pad_up", "Gamepad d-pad up", 10),
    pad("pad_down", "Gamepad d-pad down", 11),
    pad("pad_left", "Gamepad d-pad left", 12),
    pad("pad_right", "Gamepad d-pad right", 13),
    untested("directional_shadow_quality", "Sun shadow quality", "Quality of the sun's shadows.", 0x4a0, Kind::I32, QUALITY, When::Reset),
    untested("global_illumination_quality", "Global illumination quality", "Quality of the global illumination.", 0x4a8, Kind::I32, QUALITY, When::Reset),
    untested("lighting_quality", "Lighting quality", "Quality of the lighting.", 0x4b4, Kind::I32, QUALITY, When::Now),
    untested("local_shadow_quality", "Local shadow quality", "Quality of the shadows of local lights.", 0x4b8, Kind::I32, QUALITY, When::Reset),
    untested("mirror_quality", "Mirror quality", "Quality of mirror reflections.", 0x4bc, Kind::I32, QUALITY, When::Reset),
    untested("particle_quality", "Particle quality", "Quality of particles.", 0x4c0, Kind::I32, QUALITY, When::Now),
    untested("reflection_quality", "Reflection quality", "Quality of reflections.", 0x4c4, Kind::I32, QUALITY, When::Start("a crash was reported after changing reflections during play")),
    untested("subsurface_scatter_quality", "Subsurface scattering", "Quality of subsurface scattering (skin and the like).", 0x4c8, Kind::I32, QUALITY, When::Reset),
    untested("tessellation", "Tessellation", "Tessellation level.", 0x4d0, Kind::I32, QUALITY, When::Now),
    untested("volumetrics_quality", "Volumetrics quality", "Quality of volumetric effects (fog, light shafts).", 0x4d8, Kind::I32, QUALITY, When::Now),
    untested("water_quality", "Water quality", "Quality of water.", 0x4dc, Kind::I32, QUALITY, When::Now),
    untested("async_compute_enabled", "Asynchronous compute", "Lets the title run work on its asynchronous compute queue.", 0x4f0, Kind::Bool, SWITCH, When::Now),
    untested("alpha_transmission", "Light through thin surfaces", "Quality of light through thin surfaces (leaves, cloth).", 0x4f4, Kind::I32, QUALITY, When::Now),
    on_page(Page::RayTracing, "bvh_quality", "Ray-tracing structure quality", "Quality of the ray-tracing structures.", 0x4f8, Kind::I32, QUALITY, When::Now),
    untested("damage_models_enabled", "Damage models", "Damage models of vehicles and objects.", 0x4fc, Kind::Bool, SWITCH, When::Now),
    untested("decal_quality", "Decal quality", "Quality of decals.", 0x500, Kind::I32, QUALITY, When::Now),
    untested("decoration_resolution_shift", "Decoration texture shift", "Resolution of decoration textures, as a power-of-two shift down.", 0x504, Kind::I32, &[c("0", 0.0), c("1", 1.0), c("2", 2.0), c("3", 3.0)], When::Reset),
    untested("deepsurface_quality", "Deep surface quality", "Quality of deep surfaces (snow, mud, sand that deforms).", 0x508, Kind::I32, QUALITY, When::Reset),
    untested("directional_screen_space_shadow_quality", "Sun screen-space shadows", "Quality of the sun's screen-space shadows.", 0x50c, Kind::F32, &[c("0", 0.0), c("1", 1.0), c("2", 2.0), c("3", 3.0)], When::Now),
    untested("fur_display_quality", "Fur display quality", "Quality of fur.", 0x514, Kind::I32, QUALITY, When::Now),
    untested("grass_lod", "Grass detail distance", "Distance scale of grass detail.", 0x518, Kind::F32, &[c("0.25", 0.25), c("0.5", 0.5), c("0.75", 0.75), c("1", 1.0), c("1.5", 1.5), c("2", 2.0), c("4", 4.0)], When::Now),
    untested("hair_gpu_memory_budget", "Hair memory budget", "Memory budget of hair on the card.", 0x51c, Kind::I32, QUALITY, When::Now),
    untested("hair_simulation_quality", "Hair simulation quality", "Quality of the hair simulation.", 0x520, Kind::I32, QUALITY, When::Now),
    on_page(Page::Textures, "lod_scale", "Object detail distance", "Distance scale of object detail.", 0x524, Kind::F32, &[c("0.25", 0.25), c("0.5", 0.5), c("0.75", 0.75), c("1", 1.0), c("1.5", 1.5), c("2", 2.0), c("4", 4.0)], When::Now),
    untested("tex_lod_scale_global", "Texture distance, all", "Texture detail distance scale, all textures.", 0x528, Kind::F32, &[c("0.25", 0.25), c("0.5", 0.5), c("0.75", 0.75), c("1", 1.0), c("1.5", 1.5), c("2", 2.0), c("4", 4.0)], When::Now),
    untested("tex_lod_scale_mat_high", "Texture distance, high mat.", "Texture detail distance scale, high-detail materials.", 0x52c, Kind::F32, &[c("0.0625", 0.0625), c("0.125", 0.125), c("0.1875", 0.1875), c("0.25", 0.25), c("0.375", 0.375), c("0.5", 0.5), c("1", 1.0)], When::Now),
    untested("tex_lod_scale_mat_med", "Texture distance, medium mat.", "Texture detail distance scale, medium-detail materials.", 0x530, Kind::F32, &[c("0.125", 0.125), c("0.25", 0.25), c("0.375", 0.375), c("0.5", 0.5), c("0.75", 0.75), c("1", 1.0), c("2", 2.0)], When::Now),
    untested("tex_lod_scale_mat_low", "Texture distance, low mat.", "Texture detail distance scale, low-detail materials.", 0x534, Kind::F32, &[c("0.25", 0.25), c("0.5", 0.5), c("0.75", 0.75), c("1", 1.0), c("1.5", 1.5), c("2", 2.0), c("4", 4.0)], When::Now),
    untested("tex_lod_scale_buildings", "Texture distance, buildings", "Texture detail distance scale, buildings.", 0x538, Kind::F32, &[c("0.25", 0.25), c("0.5", 0.5), c("0.75", 0.75), c("1", 1.0), c("1.5", 1.5), c("2", 2.0), c("4", 4.0)], When::Now),
    untested("tex_lod_scale_objects", "Texture distance, objects", "Texture detail distance scale, objects.", 0x53c, Kind::F32, &[c("0.25", 0.25), c("0.5", 0.5), c("0.75", 0.75), c("1", 1.0), c("1.5", 1.5), c("2", 2.0), c("4", 4.0)], When::Now),
    untested("tex_lod_scale_hd", "Texture distance, HD models", "Texture detail distance scale, high-detail models.", 0x540, Kind::F32, &[c("0.25", 0.25), c("0.5", 0.5), c("0.75", 0.75), c("1", 1.0), c("1.5", 1.5), c("2", 2.0), c("4", 4.0)], When::Now),
    untested("tex_lod_scale_orphan_hd", "Texture distance, lone HD", "Texture detail distance scale, high-detail models without a parent.", 0x544, Kind::F32, &[c("0.25", 0.25), c("0.5", 0.5), c("0.75", 0.75), c("1", 1.0), c("1.5", 1.5), c("2", 2.0), c("4", 4.0)], When::Now),
    on_page(Page::Textures, "tex_lod_scale_lod", "Texture distance, distant", "Texture detail distance scale, distant models.", 0x548, Kind::F32, &[c("0.5", 0.5), c("1", 1.0), c("1.5", 1.5), c("2", 2.0), c("3", 3.0), c("4", 4.0), c("8", 8.0)], When::Now),
    untested("tex_lod_scale_slod1", "Texture distance, far 1", "Texture detail distance scale, far models, level 1.", 0x54c, Kind::F32, &[c("1", 1.0), c("2", 2.0), c("3", 3.0), c("4", 4.0), c("6", 6.0), c("8", 8.0), c("16", 16.0)], When::Now),
    untested("tex_lod_scale_slod2", "Texture distance, far 2", "Texture detail distance scale, far models, level 2.", 0x550, Kind::F32, &[c("2", 2.0), c("4", 4.0), c("6", 6.0), c("8", 8.0), c("12", 12.0), c("16", 16.0), c("32", 32.0)], When::Now),
    untested("tex_lod_scale_slod3", "Texture distance, far 3", "Texture detail distance scale, far models, level 3.", 0x554, Kind::F32, &[c("4", 4.0), c("8", 8.0), c("12", 12.0), c("16", 16.0), c("24", 24.0), c("32", 32.0), c("64", 64.0)], When::Now),
    untested("tex_lod_scale_slod4", "Texture distance, far 4", "Texture detail distance scale, far models, level 4.", 0x558, Kind::F32, &[c("8", 8.0), c("16", 16.0), c("24", 24.0), c("32", 32.0), c("48", 48.0), c("64", 64.0), c("128", 128.0)], When::Now),
    untested("small_cull_threshold", "Small object cull size", "Size under which small objects are not drawn.", 0x55c, Kind::F32, &[c("0", 0.0), c("0.5", 0.5), c("1", 1.0), c("2", 2.0), c("4", 4.0)], When::Now),
    untested("max_tex_upgrades_per_frame", "Texture upgrades a frame", "Texture detail upgrades the streamer makes a frame at most.", 0x560, Kind::I32, &[c("1", 1.0), c("2", 2.0), c("5", 5.0), c("10", 10.0), c("20", 20.0), c("40", 40.0)], When::Now),
    untested("texture_streaming_quality", "Texture streaming quality", "Quality of texture streaming.", 0x564, Kind::I32, QUALITY, When::Now),
    untested("lens_flares_screen_res_div_exponent", "Lens flare resolution shift", "Resolution of lens flares, as a power-of-two division of the screen.", 0x568, Kind::I32, &[c("0", 0.0), c("1", 1.0), c("2", 2.0), c("3", 3.0), c("4", 4.0)], When::Now),
    untested("ped_max_texture_quality", "People texture limit", "Highest texture quality of people.", 0x57c, Kind::I32, QUALITY, When::Now),
    untested("ped_prop_max_texture_quality", "People props texture limit", "Highest texture quality of people's props.", 0x580, Kind::I32, QUALITY, When::Now),
    untested("pom_quality", "Parallax occlusion quality", "Quality of parallax occlusion mapping.", 0x584, Kind::I32, QUALITY, When::Now),
    on_page(Page::RayTracing, "rt_directional_shadows", "Ray-traced sun shadows", "Ray-traced shadows of the sun.", 0x588, Kind::I32, QUALITY, When::Now),
    on_page(Page::RayTracing, "rt_local_shadows", "Ray-traced local shadows", "Ray-traced shadows of local lights.", 0x58c, Kind::I32, QUALITY, When::Now),
    on_page(Page::RayTracing, "rt_lod_light_shadows", "Ray-traced distant lights", "Ray-traced shadows of distant lights.", 0x590, Kind::Bool, SWITCH, When::Now),
    on_page(Page::RayTracing, "rt_dynamic_shadows", "Ray-traced moving shadows", "Ray-traced shadows of moving objects.", 0x591, Kind::Bool, SWITCH, When::Now),
    untested("shadow_alpha_shadow_quality", "See-through shadow quality", "Quality of shadows of see-through surfaces.", 0x59c, Kind::I32, QUALITY, When::Now),
    untested("shadow_alpha_tinted_shadows", "Tinted see-through shadows", "Tinted shadows of see-through surfaces.", 0x5a0, Kind::Bool, SWITCH, When::Now),
    untested("shadow_grass_shadows", "Grass shadows", "Quality of grass shadows.", 0x5a4, Kind::I32, QUALITY, When::Now),
    untested("shadow_long_shadows", "Long shadows", "Long shadows.", 0x5a8, Kind::Bool, SWITCH, When::Now),
    untested("shadow_particle_shadows", "Particle shadows", "Shadows of particles.", 0x5a9, Kind::Bool, SWITCH, When::Now),
    untested("shadow_soft_shadows", "Soft shadows", "Soft shadows.", 0x5ac, Kind::I32, QUALITY, When::Reset),
    untested("ssro_sample_count", "Screen-space samples", "Samples of the screen-space reflection and occlusion.", 0x5b8, Kind::I32, &[c("1", 1.0), c("2", 2.0), c("4", 4.0), c("8", 8.0)], When::Now),
    untested("transfer_queues_enabled", "Transfer queues", "Lets the title use its transfer queues.", 0x5c4, Kind::Bool, SWITCH, When::Now),
    untested("tree_quality", "Tree quality", "Quality of trees.", 0x5c8, Kind::I32, QUALITY, When::Now),
    untested("tree_tessellation_enabled", "Tree tessellation", "Tessellation of trees.", 0x5cc, Kind::Bool, SWITCH, When::Now),
    untested("imposter_quality", "Imposter quality", "Quality of imposters (flat stand-ins for distant objects).", 0x5d0, Kind::I32, QUALITY, When::Now),
    untested("vehicle_lod_bias", "Vehicle detail bias", "Detail bias of vehicles.", 0x5d4, Kind::F32, &[c("-1", -1.0), c("-0.5", -0.5), c("0", 0.0), c("0.5", 0.5), c("1", 1.0)], When::Now),
    untested("vehicle_max_texture_quality", "Vehicle texture limit", "Highest texture quality of vehicles.", 0x5d8, Kind::I32, QUALITY, When::Now),
    untested("vehicle_hd_count", "High-detail vehicles", "Vehicles in high detail at once.", 0x5dc, Kind::I32, &[c("0", 0.0), c("1", 1.0), c("2", 2.0), c("3", 3.0), c("4", 4.0), c("6", 6.0), c("8", 8.0)], When::Now),
    untested("volumetrics_lighting_quality", "Volumetric lighting quality", "Quality of the lighting of volumetric effects.", 0x5e0, Kind::I32, QUALITY, When::Reset),
    untested("volumetrics_raymarch_resolution_unclamped", "Volumetric full resolution", "Ray marching of volumetric effects at an unclamped resolution.", 0x5e8, Kind::Bool, SWITCH, When::Reset),
    untested("water_lighting_quality", "Water lighting quality", "Quality of the lighting of water.", 0x5ec, Kind::I32, QUALITY, When::Reset),
    untested("water_reflection_res_x", "Water reflection width", "Width of the water reflection.", 0x5f0, Kind::I32, &[c("256", 256.0), c("512", 512.0), c("1024", 1024.0), c("2048", 2048.0)], When::Now),
    untested("water_reflection_res_y", "Water reflection height", "Height of the water reflection.", 0x5f4, Kind::I32, &[c("128", 128.0), c("256", 256.0), c("512", 512.0), c("1024", 1024.0)], When::Now),
    untested("water_reflection_ssr", "Water screen-space reflection", "Screen-space reflections on water.", 0x5f8, Kind::Bool, SWITCH, When::Now),
    untested("water_simulation_quality", "Water simulation quality", "Quality of the water simulation.", 0x604, Kind::I32, QUALITY, When::Reset),
    untested("water_surface_wave_sim_quality", "Water wave simulation", "Quality of the water surface wave simulation.", 0x608, Kind::I32, QUALITY, When::Now),
    untested("water_tessellation_quality", "Water tessellation", "Tessellation of water.", 0x60c, Kind::I32, QUALITY, When::Now),
    untested("weapon_max_texture_quality", "Weapon texture limit", "Highest texture quality of weapons.", 0x610, Kind::I32, QUALITY, When::Now),
    untested("world_height_shadow_quality", "Height-map shadow quality", "Quality of the world height-map shadows.", 0x614, Kind::F32, &[c("0", 0.0), c("1", 1.0), c("2", 2.0), c("3", 3.0)], When::Now),
    untested("map_msaa", "Map multisampling", "Multisampling of the map.", 0x618, Kind::Bool, SWITCH, When::Now),
    untested("vrs_enabled", "Variable-rate shading", "Variable-rate shading.", 0x619, Kind::Bool, SWITCH, When::Now),
    untested("timecycle_quality", "Time-of-day quality", "Quality of the time-of-day effects.", 0x61c, Kind::I32, QUALITY, When::Now),
    on_page(Page::Textures, "manual_mip_bias", "Texture level bias", "Texture level bias added by hand (below 0 sharper, above 0 blurrier).", 0x620, Kind::F32, &[c("-2", -2.0), c("-1", -1.0), c("-0.5", -0.5), c("0", 0.0), c("0.5", 0.5), c("1", 1.0)], When::Now),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str, width: usize) -> usize {
        let mut lines = 1;
        let mut col = 0;
        for word in text.split_whitespace() {
            let w = word.chars().count();
            if col > 0 && col + 1 + w <= width {
                col += 1 + w;
            } else {
                if col > 0 {
                    lines += 1;
                }
                col = w;
            }
        }
        lines
    }

    #[test]
    fn amd_night_is_off_unless_named() {
        assert_eq!(amd_night(None), None);
        assert_eq!(amd_night(Some("0")), None);
        assert_eq!(amd_night(Some(" Floor ")), Some(AmdNight::Floor));
        assert_eq!(amd_night(Some("noche")), Some(AmdNight::Preset));
        assert_eq!(amd_night(Some("1")), Some(AmdNight::Preset));
    }

    #[test]
    fn amd_night_floor_lifts_fps_mode_zero_to_one_and_never_lowers() {
        // FPS mode wrote 0: the floor makes it 1.
        assert_eq!(amd_night_value(AmdNight::Floor, "local_shadow_quality", 0.0, None), Some(1.0));
        assert_eq!(amd_night_value(AmdNight::Floor, "rt_local_shadows", 0.0, Some(1.0)), Some(1.0));
        // High stays high; fields outside the floor stay.
        assert_eq!(amd_night_value(AmdNight::Floor, "local_shadow_quality", 2.0, None), None);
        assert_eq!(amd_night_value(AmdNight::Floor, "volumetrics_quality", 0.0, None), None);
        // Ray tracing off: the ray-traced fields are not touched.
        assert_eq!(amd_night_value(AmdNight::Floor, "rt_local_shadows", 0.0, Some(0.0)), None);
    }

    #[test]
    fn amd_night_preset_raises_only_and_keeps_away_from_trees_and_reflections() {
        assert_eq!(amd_night_value(AmdNight::Preset, "local_shadow_quality", 0.0, None), Some(3.0));
        assert_eq!(amd_night_value(AmdNight::Preset, "volumetrics_quality", 3.0, None), None);
        assert_eq!(amd_night_value(AmdNight::Preset, "lens_flares_screen_res_div_exponent", 1.0, None), Some(0.0));
        assert_eq!(amd_night_value(AmdNight::Preset, "lens_flares_screen_res_div_exponent", 0.0, None), None);
        for (key, _) in AMD_NIGHT_SETS {
            assert!(SETTINGS.iter().any(|s| s.key == *key), "{key} is a field of the table");
            assert!(!key.contains("tree") && !key.contains("grass") && !key.contains("reflection"), "{key}");
        }
        for key in AMD_SHADOW_ROWS {
            assert!(SETTINGS.iter().any(|s| s.key == *key), "{key} is a field of the table");
        }
    }

    #[test]
    fn resolution_offers_listed_and_patched_sizes_in_descending_order() {
        let def = SETTINGS.iter().find(|s| s.key == "resolution").unwrap();
        let sizes: Vec<(u32, u32)> = def.choices.iter().map(|c| size_of(c.value)).collect();
        assert!(sizes.windows(2).all(|pair| pair[0] > pair[1]));
        for (w, h) in TITLE_SIZES {
            assert!(sizes.contains(&(w, h)), "{w}x{h}");
            assert!(title_lists(w, h));
        }
        for c in def.choices {
            let (w, h) = size_of(c.value);
            assert_eq!(c.text, format!("{w}x{h}"));
            assert_eq!(output_choice(&c.text.to_uppercase()), Some((w, h)));
            // Only offer unlisted sizes covered by the hosted patches.
            if !title_lists(w, h) {
                let wide = [(5120, 1440), (3840, 1600), (3440, 1440), (2560, 1080)];
                assert!(w * 10 == h * 16 || wide.contains(&(w, h)), "{w}x{h}");
                assert!((640..=7680).contains(&w) && (360..=4320).contains(&h));
            }
        }
        assert_eq!(ui_plane(2560, 1600), (3840, 2400));
        assert_eq!(ui_plane(1920, 1200), (3840, 2400));
        assert_eq!(ui_plane(3840, 2400), (3878, 2424));
        assert_eq!(ui_plane(5120, 2160), (5171, 2182));
        assert_eq!(ui_plane(1920, 1080), (3840, 2160));
        assert_eq!(output_choice(" 2560x1600 "), Some((2560, 1600)));
        assert!(!title_lists(2560, 1600));
        assert_eq!(output_choice("3441x1440"), None);
    }

    #[test]
    fn ultrawide_preset_requests_the_any_resolution_patches() {
        let def = SETTINGS.iter().find(|s| s.key == "resolution").unwrap();
        assert_eq!(def.env, Some("BOGDY_RESOLUTION"));
        let (w, h) = output_choice(" 3440X1440 ").unwrap();
        assert_eq!((w, h), (3440, 1440));
        assert!(!title_lists(w, h));
        assert_eq!(ui_plane(w, h), (5160, 2160));
    }

    #[test]
    fn native_mode_and_series_s_help_fit_the_menu() {
        let mode = SETTINGS.iter().find(|s| s.key == "upscaler_mode").unwrap();
        assert!(lines(mode.about, 74) <= 2);
        for size in ["1920x1080", "2560x1440"] {
            assert!(mode.about.contains(size));
            assert!(output_choice(size).is_some());
        }
        assert!(mode.choices.iter().any(|c| c.text == "native" && c.value == 1.0));
        assert!(mode.choices.iter().any(|c| c.text == "quality" && c.value == 2.0 / 3.0));
    }

    #[test]
    fn panel_scale_is_a_live_picture_setting() {
        let def = SETTINGS.iter().find(|s| s.key == "panel_scale").unwrap();
        assert_eq!(def.page, Page::Picture);
        assert_eq!(def.target, Target::PanelScale);
        assert_eq!(def.target.layer_default(), Some("100%"));
        assert!(!def.target.in_block() && !def.ini_only());
        assert_eq!(def.when, When::Now);
        assert_eq!(def.env, Some("BOGDY_PANEL_SCALE"));
        assert!(def.label.len() < 32 && lines(def.about, 74) <= 2);
        assert_eq!(def.choices.len(), 5);
        for (choice, percent) in def.choices.iter().zip([75, 100, 125, 150, 200]) {
            assert_eq!(choice.text, format!("{percent}%"));
            assert_eq!(choice.value, f64::from(percent) / 100.0);
        }
    }

    #[test]
    fn amd_keeps_every_row_and_the_nvidia_rows_are_gone() {
        let keys = |gpu| offered(gpu).into_iter().map(|s| s.key).collect::<Vec<_>>();
        let (amd, any) = (keys(Vendor::Amd), keys(Vendor::Any));
        // V2.8, AMD only: no row is for another maker, so AMD is offered
        // every row an unknown card is.
        assert_eq!(amd, any);
        for k in ["dlss_preset", "upscaler_sharpener"] {
            assert!(!SETTINGS.iter().any(|s| s.key == k), "{k} is retired");
        }
        // Ray tracing and the frame-rate rows on every card (test3: AMD saw no RT).
        for k in ["ray_tracing", "host_ray_tracing", "rt_directional_shadows", "frame_rate", "vsync"] {
            assert!(amd.contains(&k), "{k}");
        }
        for k in ["antilag2", "antilag2_max_fps", "fsr_version", "fsr_hudless"] {
            assert!(amd.contains(&k), "{k}");
        }
        for k in MENU_HIDDEN {
            assert!(!any.contains(&k), "{k}");
            assert!(SETTINGS.iter().any(|s| s.key == k), "{k} stays in the file");
        }
        // Choices: DLSS and 3x/4x hidden on AMD; the file keeps them.
        let up = SETTINGS.iter().find(|s| s.key == "upscaler").unwrap();
        let dlss = up.choices.iter().position(|c| c.text == "dlss").unwrap();
        assert!(!up.offers(dlss, Vendor::Amd) && up.offers(dlss, Vendor::Any));
        let fg = SETTINGS.iter().find(|s| s.key == "frame_generation").unwrap();
        let offered_amd: Vec<_> = (0..fg.choices.len()).filter(|&i| fg.offers(i, Vendor::Amd)).map(|i| fg.choices[i].text).collect();
        assert_eq!(offered_amd, ["off", "2x"]);
        // V3.0 C: 3x/4x only while a switch allows them; never 6x on AMD.
        let with = |most| (0..fg.choices.len()).filter(|&i| fg.offers_with(i, Vendor::Amd, most)).map(|i| fg.choices[i].text).collect::<Vec<_>>();
        assert_eq!(with(1), ["off", "2x"]);
        assert_eq!(with(3), ["off", "2x", "3x", "4x"]);
        assert!(fg.offers_with(4, Vendor::Any, 1));
        assert!(frame_generation_warning(true).contains("30 fps") && frame_generation_warning(false).contains("30 fps"));
    }

    /// V3.0: every image preset names real rows and their values; clarity
    /// touches nothing that costs CPU time, textures or the render size.
    #[test]
    fn should_set_real_rows_with_each_image_preset_and_keep_clarity_free() {
        let row = SETTINGS.iter().find(|s| s.key == "image_preset").expect("image_preset");
        assert_eq!(row.choices.len(), IMAGE_PRESETS.len() + 1);
        assert_eq!(row.target.layer_default(), Some("off"));
        assert!(row.in_menu(Vendor::Amd) && matches!(row.when, When::Start(_)));
        for (i, p) in IMAGE_PRESETS.iter().enumerate() {
            assert_eq!(row.choices[i + 1].text, p.key);
            assert_eq!(image_preset(Some(row.choices[i + 1].value)).map(|m| m.key), Some(p.key));
            for (key, value) in p.sets {
                let s = SETTINGS.iter().find(|s| s.key == *key).unwrap_or_else(|| panic!("{}: no row {key}", p.key));
                assert!(s.choices.iter().any(|c| c.text == *value), "{}: {key} = {value}", p.key);
                assert!(s.key != "image_preset" && !s.read_only(), "{key}");
            }
        }
        assert_eq!(image_preset(Some(0.0)), None);
        assert_eq!(image_preset(None), None);
        assert_eq!(image_preset(Some(f64::NAN)), None);
        assert_eq!(image_preset(Some(9.0)), None);
        // What a 6-core CPU pays for (draw calls, people, cars) and the picture's size stay out.
        let cpu = ["grass_lod", "small_cull_threshold", "lod_scale", "draw_scale", "crowd_density", "traffic_density"];
        let size = ["resolution", "upscaler", "upscaler_mode", "texture_detail", "frame_generation", "picture_mode"];
        for p in IMAGE_PRESETS.iter().filter(|p| p.key != crate::highest::HIGHEST) {
            for (key, _) in p.sets {
                assert!(!cpu.contains(key) && !size.contains(key), "{}: {key}", p.key);
            }
        }
        // Clarity-trees is clarity and more.
        let (clarity, trees) = (IMAGE_PRESETS[0], IMAGE_PRESETS[1]);
        assert!(clarity.sets.iter().all(|s| trees.sets.contains(s)));
        assert!(trees.sets.contains(&("anisotropy", "16x")));
        for key in ["motion_blur", "depth_of_field", "vignette", "heat_haze", "upscaler_sharpening"] {
            assert!(clarity.sets.iter().any(|(k, _)| *k == key), "{key}");
        }
    }

    #[test]
    fn should_show_the_foliage_rows_and_keep_them_at_the_titles_value() {
        for key in FOLIAGE_ROWS {
            let s = SETTINGS.iter().find(|s| s.key == *key).unwrap_or_else(|| panic!("{key}"));
            assert!(s.target.in_block() && s.target.layer_default().is_none(), "{key}: the title's own by default");
        }
    }

    /// V3.0: 0.72 is offered and never the default.
    #[test]
    fn should_offer_the_high_quality_scale_off_by_default() {
        let mode = SETTINGS.iter().find(|s| s.key == "upscaler_mode").unwrap();
        let at = mode.choices.iter().position(|c| c.text == "high quality").expect("0.72");
        assert_eq!(mode.choices[at].value, 0.72);
        assert_eq!(mode.choices[at - 1].text, "ultra quality");
        assert_eq!(mode.target.layer_default(), Some("quality"));
        for m in PICTURE_MODES {
            assert!(!m.sets.contains(&("upscaler_mode", "high quality")), "{}", m.key);
        }
    }

    /// V3.0: the PS5 preset is a row of F10, fixed by its variable, at the next start.
    #[test]
    fn should_offer_the_ps5_preset_in_the_menu_fixed_by_its_variable() {
        let ps5 = SETTINGS.iter().find(|s| s.key == crate::preset_ps5::PRESET_KEY).unwrap();
        for gpu in [Vendor::Amd, Vendor::Any] {
            assert!(ps5.in_menu(gpu), "{gpu:?}");
        }
        assert_eq!(ps5.env, Some(crate::preset_ps5::PRESET_PS5_VAR));
        assert!(matches!(ps5.when, When::Start(_)));
        assert_eq!(ps5.target.layer_default(), Some("off"));
    }

    #[test]
    fn should_give_the_new_image_switches_their_variables_and_defaults() {
        for (key, var, default) in [
            ("mip_bias", "BOGDY_MIP_BIAS", "auto-soft"),
            ("mip_bias_static", "BOGDY_MIP_BIAS_STATIC", "-0.5"),
            ("hdr_paper_white", "BOGDY_HDR_PAPER_WHITE", "150"),
            ("hdr_peak_nits", "BOGDY_HDR_MAX_NITS", "display"),
            ("image_preset", IMAGE_PRESET_VAR, "off"),
        ] {
            let s = SETTINGS.iter().find(|s| s.key == key).unwrap_or_else(|| panic!("{key}"));
            assert_eq!(s.env, Some(var), "{key}");
            let Target::Switch(sw) = s.target else { panic!("{key} is a switch") };
            assert_eq!(sw.var(), var, "{key}");
            assert_eq!(s.target.layer_default(), Some(default), "{key}");
            assert!(s.in_menu(Vendor::Amd) && lines(s.about, 74) <= 3, "{key}: {}", s.about);
        }
        // The paper white's default is one of its choices; the static bias's too.
        let pw = SETTINGS.iter().find(|s| s.key == "hdr_paper_white").unwrap();
        assert!(pw.choices.iter().any(|c| c.text == "150"));
        let st = SETTINGS.iter().find(|s| s.key == "mip_bias_static").unwrap();
        assert!(st.choices.iter().any(|c| c.text == "-0.5"));
    }

    #[test]
    fn hdr_defaults_to_auto() {
        let hdr = SETTINGS.iter().find(|s| s.key == "hdr").unwrap();
        assert_eq!(hdr.target.layer_default(), Some("auto"));
        assert!(hdr.choices.iter().any(|c| c.text == "auto"));
    }

    #[test]
    fn every_key_is_in_the_table_once() {
        for (n, s) in SETTINGS.iter().enumerate() {
            assert!(SETTINGS[n + 1..].iter().all(|o| o.key != s.key), "{}", s.key);
            if let Some(env) = s.env {
                assert!(SETTINGS[n + 1..].iter().all(|o| o.env != Some(env)), "{env}");
            }
        }
    }

    /// A dead or a duplicate value: two choices of one row with the same text or the same number
    /// would be one value in the file and the menu.
    #[test]
    fn no_row_offers_the_same_value_twice() {
        for s in SETTINGS {
            if s.read_only() {
                assert!(s.choices.is_empty(), "{}", s.key);
                continue;
            }
            assert!(s.choices.len() >= 2, "{} has no choice to make", s.key);
            for (i, a) in s.choices.iter().enumerate() {
                for b in &s.choices[i + 1..] {
                    assert!(!a.text.eq_ignore_ascii_case(b.text), "{}: `{}` twice", s.key, a.text);
                    assert!((a.value - b.value).abs() > 1e-4, "{}: `{}` and `{}` are one value", s.key, a.text, b.text);
                }
                assert!(!a.text.eq_ignore_ascii_case("default"), "{}: `default` is the file's own word", s.key);
            }
        }
    }

    /// Two rows writing one field of the title's block would overwrite each other.
    #[test]
    fn no_two_rows_write_the_same_field() {
        let mut spans: Vec<(usize, usize, &str)> = Vec::new();
        for s in SETTINGS {
            match s.target {
                Target::Field { at, kind } => {
                    let len = if matches!(kind, Kind::Bool) { 1 } else { 4 };
                    spans.push((at, at + len, s.key));
                }
                Target::OutputSize { width_at, height_at } => {
                    spans.push((width_at, width_at + 4, s.key));
                    spans.push((height_at, height_at + 4, s.key));
                }
                _ => {}
            }
        }
        for (i, a) in spans.iter().enumerate() {
            assert!(a.1 <= BLOCK_SIZE, "{} lies outside the block", a.2);
            for b in &spans[i + 1..] {
                assert!(a.1 <= b.0 || b.1 <= a.0, "{} and {} overlap", a.2, b.2);
            }
        }
    }

    /// Every option of every picture mode names a row and one of its values.
    #[test]
    fn each_picture_mode_sets_real_rows_to_real_values() {
        for m in PICTURE_MODES {
            for (key, value) in m.sets {
                let s = SETTINGS.iter().find(|s| s.key == *key).unwrap_or_else(|| panic!("{}: no row {key}", m.key));
                assert!(
                    *value == "default" || s.choices.iter().any(|c| c.text.eq_ignore_ascii_case(value)),
                    "{}: {key} = {value}",
                    m.key
                );
            }
        }
        // Two modes with one console and one set of rows would be one value twice.
        for (i, a) in PICTURE_MODES.iter().enumerate() {
            for b in &PICTURE_MODES[i + 1..] {
                assert!(a.console != b.console || a.sets != b.sets, "{} and {} are the same mode", a.key, b.key);
            }
        }
    }

    #[test]
    fn the_screen_effects_keep_the_titles_look_unless_asked() {
        let keys = ["depth_of_field", "vignette", "aim_vignette", "dark_edges", "heat_haze"];
        for key in keys {
            let s = SETTINGS.iter().find(|s| s.key == key).expect(key);
            assert!(matches!(s.target, Target::ScreenEffect(_)), "{key}");
            assert_eq!(s.page, Page::Picture, "{key}");
            assert_eq!(s.choices, SWITCH, "{key}");
            assert_eq!(s.target.layer_default(), Some("on"), "{key}");
            assert!(!s.target.in_block(), "{key}");
            assert!(matches!(s.when, When::Start(_)), "{key}");
            assert_eq!(s.env, Some(format!("BOGDY_{}", key.to_ascii_uppercase()).as_str()), "{key}");
            assert!(s.about.starts_with("Experimental"), "{key}");
            assert!(lines(s.about, 74) <= 2, "{key}: {}", s.about);
        }
    }
}
