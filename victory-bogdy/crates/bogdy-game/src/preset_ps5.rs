//! V2.8, AMD cards only, opt-in: the "PS5 preset (quality)".
//!
//! A quality preset translated to AMD from an external "PS5 Pro" preset
//! (GPL-3.0, credited in NOTICE.md; only its table of values is used, no code). It
//! raises, never lowers, fields of the title's settings block that already
//! exist; it never touches the upscaler, the resolution, frame generation,
//! textures below the player's choice, or any NVIDIA option.
//!
//! Left out on purpose (they would lower the picture or are known trouble):
//! `texture_streaming_quality` and `weapon_max_texture_quality` (medium in
//! the original), `volumetrics_quality`, `volumetrics_lighting_quality` and
//! `timecycle_quality` (medium), the upscaler's `quality` ratio, `map_msaa`
//! (card memory growth reported with the original preset), `async_compute_enabled` off,
//! `motion_blur`, `tree_tessellation_enabled` off, and reflections/mirrors
//! (a crash was reported when they change; phase 2 after a stability test).
//!
//! Turned on by `bogdy_preset = ps5` in settings.ini, a row of the launcher,
//! F10 and Bogdy Menu alike (V3.0). `BOGDY_PRESET_PS5=1|on` is an old
//! launcher's suggestion, used while the file leaves the row at default;
//! `VICTORY_FORCE_<KEY>` (key `bogdy_preset`) forces it for a test session. It takes effect
//! at the next start. (With `BOGDY_SETTINGS_SINGLE_SOURCE=0`, V2.8's rule: the
//! variable wins both ways, and a start by the launcher without the variable
//! is off too ([`launcher_says_off`], `BOGDY_PRESET_PS5_STRICT=0` reverts).)
//!
//! Order at each settings apply (`bogdy_hle::settings::applying`):
//! 1. the settings.ini values (never touched here);
//! 2. the ray-tracing preset (off/lite);
//! 3. FPS mode;
//! 4. the AMD night switch (raise-only);
//! 5. this preset (raise-only), last. It leaves alone every field FPS mode
//!    sets while FPS mode is on (the player asked for speed there), and the
//!    ray-traced fields and `bvh_quality` while the ray-tracing preset is
//!    off or lite (the player's ray-tracing choice wins).

use crate::settings::{FpsPreset, NightSet};

/// The switch's variable.
pub const PRESET_PS5_VAR: &str = "BOGDY_PRESET_PS5";

/// The settings file's hidden row and the value that turns the preset on.
pub const PRESET_KEY: &str = "bogdy_preset";
pub const PRESET_PS5_VALUE: &str = "ps5";

/// Below this much dedicated card memory the preset still applies when asked
/// for, with a warning (the original preset's own note: 12-16 GB+ cards). 11.5 GiB so a
/// 12 GB card, which reports a little under 12 GiB, is not warned.
pub const PRESET_PS5_MIN_VRAM: u64 = 11 * 1024 * 1024 * 1024 + 512 * 1024 * 1024;

/// The preset's fields: each raised to at least (or, for a switch whose 0
/// is the better picture, lowered to at most) this value. Numbers are the
/// table's (`QUALITY`: low 0, medium 1, high 2, ultra 3; switches 0/1).
pub const PS5_SETS: &[(&str, NightSet)] = &[
    // Shadows.
    ("directional_shadow_quality", NightSet::AtLeast(2.0)),
    ("local_shadow_quality", NightSet::AtLeast(2.0)),
    ("shadow_soft_shadows", NightSet::AtLeast(2.0)),
    ("shadow_alpha_shadow_quality", NightSet::AtLeast(2.0)),
    ("shadow_alpha_tinted_shadows", NightSet::AtLeast(1.0)),
    ("shadow_grass_shadows", NightSet::AtLeast(2.0)),
    ("shadow_long_shadows", NightSet::AtLeast(1.0)),
    ("shadow_particle_shadows", NightSet::AtLeast(1.0)),
    ("directional_screen_space_shadow_quality", NightSet::AtLeast(2.0)),
    // Lighting and effects.
    ("global_illumination_quality", NightSet::AtLeast(2.0)),
    ("lighting_quality", NightSet::AtLeast(2.0)),
    ("particle_quality", NightSet::AtLeast(2.0)),
    ("subsurface_scatter_quality", NightSet::AtLeast(2.0)),
    ("tessellation", NightSet::AtLeast(2.0)),
    ("decal_quality", NightSet::AtLeast(2.0)),
    ("deepsurface_quality", NightSet::AtLeast(2.0)),
    ("fur_display_quality", NightSet::AtLeast(2.0)),
    ("hair_gpu_memory_budget", NightSet::AtLeast(2.0)),
    ("hair_simulation_quality", NightSet::AtLeast(2.0)),
    ("pom_quality", NightSet::AtLeast(2.0)),
    ("volumetrics_raymarch_resolution_unclamped", NightSet::AtLeast(1.0)),
    // Water.
    ("water_quality", NightSet::AtLeast(2.0)),
    ("water_lighting_quality", NightSet::AtLeast(2.0)),
    ("water_simulation_quality", NightSet::AtLeast(2.0)),
    ("water_surface_wave_sim_quality", NightSet::AtLeast(2.0)),
    // Texture limits (raised only; never below the player's).
    ("vehicle_max_texture_quality", NightSet::AtLeast(3.0)),
    ("ped_max_texture_quality", NightSet::AtLeast(2.0)),
    ("ped_prop_max_texture_quality", NightSet::AtLeast(2.0)),
    ("vehicle_hd_count", NightSet::AtLeast(2.0)),
    // Ray tracing (only with the full ray-tracing preset).
    ("bvh_quality", NightSet::AtLeast(3.0)),
    ("rt_dynamic_shadows", NightSet::AtLeast(1.0)),
    ("rt_lod_light_shadows", NightSet::AtLeast(1.0)),
    // Full-rate shading (0 is the better picture).
    ("vrs_enabled", NightSet::AtMost(0.0)),
];

/// Fields the preset must never contain (they lower the picture or are
/// known trouble, see the module notes), for the tests and reviewers.
pub const PS5_EXCLUDED: &[&str] = &[
    "texture_streaming_quality",
    "weapon_max_texture_quality",
    "volumetrics_quality",
    "volumetrics_lighting_quality",
    "timecycle_quality",
    "map_msaa",
    "async_compute_enabled",
    "motion_blur",
    "tree_tessellation_enabled",
    "reflection_quality",
    "mirror_quality",
    "upscaler",
    "upscaler_mode",
    "resolution",
    "scaling_mode",
    "frame_generation",
    "frame_generator",
    "texture_detail",
    "manual_mip_bias",
];

/// A ray-traced field the ray-tracing preset decides below full.
pub fn is_rt_field(key: &str) -> bool {
    key.starts_with("rt_") || key == "bvh_quality"
}

/// Whether the preset is asked for: the variable's `1`/`on` (trimmed, any
/// case) turns it on, its `0`/`off` turns it off over the file; unset,
/// empty or any other text leaves it to the file's `bogdy_preset = ps5`.
pub fn preset_ps5_asked(env: Option<&str>, ini: Option<&str>) -> bool {
    match env.map(str::trim).filter(|v| !v.is_empty()) {
        Some(v) if v == "1" || v.eq_ignore_ascii_case("on") => return true,
        Some(v) if v == "0" || v.eq_ignore_ascii_case("off") => return false,
        _ => {}
    }
    ini.map(str::trim).is_some_and(|v| v.eq_ignore_ascii_case(PRESET_PS5_VALUE))
}

/// V3.0: `0` turns off what the launcher's silence means below.
pub const PRESET_PS5_STRICT_VAR: &str = "BOGDY_PRESET_PS5_STRICT";

/// The variable that says the launcher started this run (its Play page's
/// switches, sent on every start since launcher 1.8).
pub const LAUNCHER_SWITCHES_VAR: &str = "VICTORY_LAUNCHER_SWITCHES";

/// V3.0: whether the launcher said off by saying nothing. The launcher (2.x)
/// sends `BOGDY_PRESET_PS5=1` when its switch is on and nothing when it is
/// off, so an old `bogdy_preset = ps5` in the file turned the preset on
/// behind its back. Started by the launcher (`launcher` set, not empty), with
/// no `BOGDY_PRESET_PS5` and the strict switch not `0`: off. A launcher that
/// sends `BOGDY_PRESET_PS5=0|1` (the single settings source) is never second-
/// guessed; a start without the launcher keeps the file's row.
pub fn launcher_says_off(env: Option<&str>, launcher: Option<&str>, strict: Option<&str>) -> bool {
    let silent = env.is_none_or(|v| v.trim().is_empty());
    let by_launcher = launcher.is_some_and(|v| !v.trim().is_empty());
    let strict = strict.is_none_or(|v| v.trim() != "0");
    silent && by_launcher && strict
}

/// Whether the preset applies: an AMD card and asked for.
pub fn preset_ps5_on(amd: bool, env: Option<&str>, ini: Option<&str>) -> bool {
    amd && preset_ps5_asked(env, ini)
}

/// Whether the card's dedicated memory (`None`: unknown) is enough for the
/// preset without a warning.
pub fn vram_enough(dedicated: Option<u64>) -> bool {
    dedicated.is_some_and(|b| b >= PRESET_PS5_MIN_VRAM)
}

/// The value the preset writes into field `key` standing at `current`, if
/// it changes it. `rt_preset` is the ray-tracing preset in force (below
/// 1.5: off or lite, and the ray-traced fields are left alone; `None`:
/// full); `fps` is FPS mode's strength in force, whose fields are left
/// alone.
pub fn ps5_value(key: &str, current: f64, rt_preset: Option<f64>, fps: Option<&FpsPreset>) -> Option<f64> {
    if is_rt_field(key) && rt_preset.is_some_and(|p| p < 1.5) {
        return None;
    }
    if fps.is_some_and(|p| p.sets.iter().any(|(k, _)| *k == key)) {
        return None;
    }
    let &(_, set) = PS5_SETS.iter().find(|(k, _)| *k == key)?;
    let new = match set {
        NightSet::AtLeast(v) => current.max(v),
        NightSet::AtMost(v) => current.min(v),
    };
    ((new - current).abs() > 1e-6).then_some(new)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{AMD_NIGHT_SETS, AmdNight, FPS_MODES, SETTINGS, amd_night_value};

    #[test]
    fn should_be_off_by_default() {
        assert!(!preset_ps5_asked(None, None));
        assert!(!preset_ps5_asked(Some(""), None));
        assert!(!preset_ps5_asked(None, Some("off")));
        assert!(!preset_ps5_on(true, None, None));
    }

    #[test]
    fn should_parse_the_variable_and_the_file() {
        for v in ["1", "on", " ON ", "On"] {
            assert!(preset_ps5_asked(Some(v), None), "{v}");
        }
        for v in ["2", "yes", "true", "ps5", "maybe"] {
            assert!(!preset_ps5_asked(Some(v), None), "{v} alone does not turn it on");
        }
        assert!(preset_ps5_asked(None, Some("ps5")));
        assert!(preset_ps5_asked(None, Some(" PS5 ")));
        assert!(!preset_ps5_asked(None, Some("ps5-pro")));
        // The variable at 0/off wins over the file.
        assert!(!preset_ps5_asked(Some("0"), Some("ps5")));
        assert!(!preset_ps5_asked(Some("off"), Some("ps5")));
        // Any other text of the variable leaves it to the file.
        assert!(preset_ps5_asked(Some("maybe"), Some("ps5")));
        assert!(preset_ps5_asked(Some(""), Some("ps5")));
        assert!(preset_ps5_asked(Some("1"), Some("off")));
    }

    /// V3.0: launcher OFF (it sends nothing) is off, whatever the file says.
    #[test]
    fn should_take_the_launchers_silence_as_off() {
        let launcher = Some("HDR=0;RT=hardware");
        assert!(launcher_says_off(None, launcher, None));
        assert!(launcher_says_off(Some(" "), launcher, None));
        // The launcher's own value, either way, is never second-guessed.
        assert!(!launcher_says_off(Some("1"), launcher, None));
        assert!(!launcher_says_off(Some("0"), launcher, None));
        // Not the launcher's start: the file decides.
        assert!(!launcher_says_off(None, None, None));
        assert!(!launcher_says_off(None, Some(""), None));
        // The revert switch.
        assert!(!launcher_says_off(None, launcher, Some("0")));
        assert!(launcher_says_off(None, launcher, Some("1")));
        // Composed with the reader: off stays off over `bogdy_preset = ps5`.
        let env = launcher_says_off(None, launcher, None).then_some("0");
        assert!(!preset_ps5_asked(env, Some("ps5")));
    }

    #[test]
    fn should_leave_a_card_that_is_not_amd_untouched() {
        assert!(!preset_ps5_on(false, Some("1"), Some("ps5")));
        assert!(preset_ps5_on(true, Some("1"), None));
    }

    #[test]
    fn should_raise_only_and_never_lower() {
        assert_eq!(ps5_value("global_illumination_quality", 1.0, None, None), Some(2.0));
        assert_eq!(ps5_value("directional_screen_space_shadow_quality", 0.0, None, None), Some(2.0));
        assert_eq!(ps5_value("bvh_quality", 2.0, None, None), Some(3.0));
        assert_eq!(ps5_value("rt_lod_light_shadows", 0.0, Some(2.0), None), Some(1.0));
        assert_eq!(ps5_value("vrs_enabled", 1.0, None, None), Some(0.0));
        // Already at or above: unchanged.
        assert_eq!(ps5_value("global_illumination_quality", 3.0, None, None), None);
        assert_eq!(ps5_value("local_shadow_quality", 2.0, None, None), None);
        assert_eq!(ps5_value("vehicle_max_texture_quality", 3.0, None, None), None);
        assert_eq!(ps5_value("vrs_enabled", 0.0, None, None), None);
        for &(key, set) in PS5_SETS {
            for current in [0.0, 1.0, 2.0, 3.0, 4.0] {
                if let Some(v) = ps5_value(key, current, None, None) {
                    match set {
                        NightSet::AtLeast(_) => assert!(v > current, "{key}: {current} -> {v} lowers"),
                        NightSet::AtMost(_) => {
                            assert!(v < current && key == "vrs_enabled", "{key}: only VRS goes to 0 (full-rate shading)")
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn should_know_every_field_and_keep_the_excluded_ones_out() {
        for (key, _) in PS5_SETS {
            assert!(SETTINGS.iter().any(|s| s.key == *key), "{key} is a field of the table");
            assert!(SETTINGS.iter().find(|s| s.key == *key).unwrap().target.in_block(), "{key} is a title field");
        }
        for key in PS5_EXCLUDED {
            assert!(PS5_SETS.iter().all(|(k, _)| k != key), "{key} must stay out of the preset");
            for current in [0.0, 1.0, 2.0, 3.0] {
                assert_eq!(ps5_value(key, current, None, None), None, "{key} untouched");
            }
        }
        for (key, _) in PS5_SETS {
            assert!(!key.contains("reflection") && !key.contains("mirror") && !key.contains("tree"), "{key}");
            assert!(!key.contains("upscaler") && !key.contains("frame_gen") && !key.contains("dlss"), "{key}");
        }
        let mut keys: Vec<&str> = PS5_SETS.iter().map(|(k, _)| *k).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), PS5_SETS.len(), "no field twice");
    }

    #[test]
    fn should_leave_ray_tracing_to_its_preset_below_full() {
        for preset in [0.0, 1.0] {
            assert_eq!(ps5_value("bvh_quality", 0.0, Some(preset), None), None);
            assert_eq!(ps5_value("rt_dynamic_shadows", 0.0, Some(preset), None), None);
            assert_eq!(ps5_value("rt_lod_light_shadows", 0.0, Some(preset), None), None);
        }
        // Non ray-traced fields still go up with ray tracing off.
        assert_eq!(ps5_value("global_illumination_quality", 1.0, Some(0.0), None), Some(2.0));
    }

    #[test]
    fn should_leave_fps_mode_fields_to_fps_mode() {
        for fps in FPS_MODES {
            for &(key, value) in fps.sets {
                assert_eq!(ps5_value(key, value, None, Some(fps)), None, "{key} stays FPS mode's");
            }
            assert_eq!(ps5_value("global_illumination_quality", 1.0, None, Some(fps)), Some(2.0));
        }
        // Without FPS mode, local shadows go up as usual.
        assert_eq!(ps5_value("local_shadow_quality", 0.0, None, None), Some(2.0));
    }

    /// The order of `bogdy_hle::settings::applying` on one field: ray-tracing
    /// preset, FPS mode, AMD night, then this preset.
    fn chain(key: &str, title: f64, rt: Option<f64>, fps: Option<&FpsPreset>, night: Option<AmdNight>, ps5: bool) -> f64 {
        const RT_OFF_LITE: [(&str, f64, f64); 5] = [
            ("rt_directional_shadows", 0.0, 1.0),
            ("rt_local_shadows", 0.0, 0.0),
            ("rt_lod_light_shadows", 0.0, 0.0),
            ("rt_dynamic_shadows", 0.0, 1.0),
            ("bvh_quality", 0.0, 1.0),
        ];
        let mut v = title;
        if let Some(p) = rt.filter(|p| *p < 1.5)
            && let Some(&(_, off, lite)) = RT_OFF_LITE.iter().find(|(k, _, _)| *k == key)
        {
            v = if p < 0.5 { off } else { lite };
        }
        if let Some(&(_, x)) = fps.and_then(|f| f.sets.iter().find(|(k, _)| *k == key)) {
            v = x;
        }
        if let Some(mode) = night
            && let Some(x) = amd_night_value(mode, key, v, rt)
        {
            v = x;
        }
        if ps5 && let Some(x) = ps5_value(key, v, rt, fps) {
            v = x;
        }
        v
    }

    #[test]
    fn should_compose_with_night_fps_mode_and_ray_tracing_presets() {
        // Series X title values seen in the V2.6/V2.7 logs.
        let full = None;
        // Alone: raises GI and BVH, keeps high shadows.
        assert_eq!(chain("global_illumination_quality", 1.0, full, None, None, true), 2.0);
        assert_eq!(chain("bvh_quality", 2.0, full, None, None, true), 3.0);
        assert_eq!(chain("local_shadow_quality", 2.0, full, None, None, true), 2.0);
        // With the night preset: the higher of the two wins (night's 3).
        assert_eq!(chain("local_shadow_quality", 2.0, full, None, Some(AmdNight::Preset), true), 3.0);
        assert_eq!(chain("rt_lod_light_shadows", 0.0, full, None, Some(AmdNight::Preset), true), 1.0);
        // Night fields outside the preset stay night's.
        for &(key, _) in AMD_NIGHT_SETS {
            let without = chain(key, 1.0, full, None, Some(AmdNight::Preset), false);
            let with = chain(key, 1.0, full, None, Some(AmdNight::Preset), true);
            assert!(with >= without || key == "lens_flares_screen_res_div_exponent", "{key}: {without} -> {with}");
        }
        // With FPS mode: its fields stay its own; the night floor still lifts local shadows to 1.
        let fps = FPS_MODES.first();
        assert_eq!(chain("local_shadow_quality", 2.0, full, fps, None, true), 0.0);
        assert_eq!(chain("local_shadow_quality", 2.0, full, fps, Some(AmdNight::Floor), true), 1.0);
        assert_eq!(chain("reflection_quality", 2.0, full, fps, None, true), 0.0);
        assert_eq!(chain("global_illumination_quality", 1.0, full, fps, None, true), 2.0);
        // Ray tracing lite/off: the ray-traced fields stay the preset's.
        assert_eq!(chain("bvh_quality", 2.0, Some(1.0), None, None, true), 1.0);
        assert_eq!(chain("rt_dynamic_shadows", 1.0, Some(0.0), None, None, true), 0.0);
        assert_eq!(chain("global_illumination_quality", 1.0, Some(0.0), None, None, true), 2.0);
        // Off: nothing changes anywhere.
        for &(key, _) in PS5_SETS {
            assert_eq!(chain(key, 1.0, full, None, None, false), 1.0, "{key}");
        }
    }

    #[test]
    fn should_warn_below_twelve_gigabytes() {
        const GIB: u64 = 1024 * 1024 * 1024;
        assert!(!vram_enough(None));
        assert!(!vram_enough(Some(8 * GIB)));
        assert!(vram_enough(Some(12272 * 1024 * 1024)), "a 12 GB card");
        assert!(vram_enough(Some(16304 * 1024 * 1024)), "RX 9060 XT 16 GB");
    }
}
