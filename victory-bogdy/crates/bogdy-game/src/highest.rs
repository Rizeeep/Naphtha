//! 3.1.1 Deluxe, AMD cards: `image_preset = highest`, "Highest quality": the
//! highest picture settings known to work, as far as the card's own memory
//! and its family take them. A first install on a card of more than 6.5 GiB
//! starts with it (`scripts/default-settings.ini`, `Get-BogdyFirstInstallPlan`);
//! a file that is there gets it only when the player picks it, and picking
//! another value brings back what the file says, which it never changes.
//!
//! It raises, never lowers: the fields of [`PS5_SETS`], the reflections to the
//! medium of V3.1.0's first install, the render size to ultra quality and the
//! texture distance to 1.5. Known to work: a player's log has all of it but the
//! two shadow rows at high in force for 13 minutes (RX 7900 XT, V3.0); the
//! project's RX 9060 XT 16 GB runs those two always and had indirect light at
//! high with the structure at ultra in two rounds of 150 s (V3.1), and the
//! rest only in one short session. Left out, with the reason:
//! - global illumination at ultra: blue stripes on metal (RX 7800 XT report);
//! - reflections and mirrors at high: a crash was reported;
//! - sun shadows at ultra: up to 256 MB more, never tried here;
//! - ray-traced sun and local shadows above the title's low: leafless,
//!   angular tree shadows and blocks on people (RX 9000 reports);
//! - `map_msaa`: card memory that keeps growing (report);
//! - `lod_scale`, `grass_lod`, the crowds: draw calls, on a processor that is
//!   full already.

use crate::preset_ps5::{PS5_SETS, ps5_value};
use crate::settings::FpsPreset;

/// The `image_preset` choice's text.
pub const HIGHEST: &str = "highest";

/// The comment only 3.1.1's template has. In a file without it the rows of
/// [`V310_WROTE`] at that value are what the first install wrote, not a pick.
pub const FIRST_FILE_MARK: &str = "; Tested settings of 3.1.1 Deluxe.";

/// The rows V2.2 to V3.1.0's first install wrote below the highest set.
pub const V310_WROTE: &[(&str, &str)] =
    &[("upscaler_mode", "quality"), ("directional_shadow_quality", "medium"), ("local_shadow_quality", "medium")];

/// Medium is what every first install since V2.2 runs; the title's own is low.
pub const REFLECTIONS: (&str, f64) = ("reflection_quality", 1.0);

/// Texture limits and buffers of the title: left alone where memory is short.
const MEMORY_ROWS: &[&str] = &[
    "hair_gpu_memory_budget",
    "vehicle_max_texture_quality",
    "ped_max_texture_quality",
    "ped_prop_max_texture_quality",
    "vehicle_hd_count",
];

/// The ray-tracing structure at ultra and the distant lights' shadows.
const RAY_ROWS: &[&str] = &["bvh_quality", "rt_lod_light_shadows"];

const GIB: u64 = 1024 * 1024 * 1024;
const HALF: u64 = GIB / 2;

/// How far a card goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step {
    pub name: &'static str,
    /// Shadows, light, particles, hair and water at high, reflections medium.
    pub picture: bool,
    /// Rendered at ultra quality.
    pub upscaler: bool,
    /// [`MEMORY_ROWS`] and the texture distance.
    pub memory: bool,
    /// [`RAY_ROWS`].
    pub rays: bool,
    /// Played on such a card by this project.
    pub played: bool,
}

const fn step(name: &'static str, level: u8) -> Step {
    Step { name, picture: level >= 1, upscaler: level >= 2, memory: level >= 3, rays: level >= 4, played: false }
}

/// The generation of a Radeon by its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Family {
    /// Before RDNA 2.
    Older,
    /// A processor's own graphics.
    Integrated,
    Rdna2,
    Rdna3,
    Rdna4,
    Unknown,
}

fn family(name: &str) -> Family {
    let upper = name.to_ascii_uppercase().replace("(TM)", " ");
    let words: Vec<&str> = upper.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let digits = |w: &str| w.bytes().take_while(u8::is_ascii_digit).count();
    let mut own = false;
    for (i, w) in words.iter().enumerate() {
        // "RX 7800 XT", "RX7800", "PRO W7900", "PRO R9700".
        let model = match *w {
            "RX" => words.get(i + 1).copied().unwrap_or(""),
            _ => w.strip_prefix("RX").or_else(|| (i > 0 && words[i - 1] == "PRO").then(|| w.trim_start_matches(['W', 'R']))).unwrap_or(""),
        };
        match (digits(model), model.as_bytes().first()) {
            (4, Some(b'9')) => return Family::Rdna4,
            (4, Some(b'7')) => return Family::Rdna3,
            (4, Some(b'6')) => return Family::Rdna2,
            (3 | 4, Some(b'4' | b'5')) => return Family::Older,
            _ => {}
        }
        own |= matches!(*w, "RX" | "PRO" | "VII");
    }
    let mobile = |w: &&str| (3..=4).contains(&digits(w)) && w.len() == digits(w) + 1 && w.ends_with(['M', 'S']);
    if words.iter().any(|w| matches!(*w, "VEGA" | "VII" | "R7" | "R9" | "HD")) {
        return Family::Older;
    }
    if !own && (words.iter().any(|w| *w == "GRAPHICS") || words.iter().any(|w| mobile(w))) {
        return Family::Integrated;
    }
    Family::Unknown
}

/// The step of the card `name` with `memory` bytes of its own (0: unknown).
/// The limits are those of the first install's tiers (`ENV_AMD.ps1`).
///
/// Measured on an RX 9060 XT (2026-12-23): downtown the engine and the driver
/// cannot do without 7.7 GB (4.1 + 3.6) at 2560x1440 and ultra quality;
/// indirect light at high, the ray-tracing structure at ultra and see-through
/// shadows at high together took 57 to 72 MB more.
pub fn step_of(name: &str, memory: u64) -> Step {
    let family = family(name);
    // No Radeon older than RDNA 2 and no processor's graphics was played.
    if memory == 0 || matches!(family, Family::Older | Family::Integrated) {
        return step("as V3.1.0", 0);
    }
    // Under 3.5 GiB it is what a BIOS sets aside, or a card with no room.
    if memory <= 6 * GIB + HALF {
        return step("6 GB or less, as V3.1.0", 0);
    }
    if memory <= 8 * GIB + HALF {
        // A third more pixels take memory the textures need more.
        return step("8 GB", 1);
    }
    if memory < 11 * GIB {
        return step("10 GB", 2);
    }
    if memory < 15 * GIB {
        return step("12 GB", 3);
    }
    match family {
        Family::Rdna3 | Family::Rdna4 => {
            Step { played: family == Family::Rdna4, ..step("16 GB or more", 4) }
        }
        // The first ray-tracing units: the title's own structure.
        _ => step("16 GB or more, RDNA 2", 3),
    }
}

/// The value the preset writes into field `key` standing at `current`, if it
/// raises it. `rt_preset` as in [`ps5_value`]: what a ray-tracing preset below
/// full sets stays its own. With FPS mode on (`fps`) it raises nothing: the
/// player asks for frames, and each apply starts from the title's own values.
pub fn highest_value(step: &Step, key: &str, current: f64, rt_preset: Option<f64>, fps: Option<&FpsPreset>) -> Option<f64> {
    if fps.is_some() || !step.picture || (!step.memory && MEMORY_ROWS.contains(&key)) || (!step.rays && RAY_ROWS.contains(&key)) {
        return None;
    }
    if key == REFLECTIONS.0 {
        return (current < REFLECTIONS.1).then_some(REFLECTIONS.1);
    }
    ps5_value(key, current, rt_preset, None)
}

/// Every field the preset may raise.
pub fn fields() -> impl Iterator<Item = &'static str> {
    PS5_SETS.iter().map(|(k, _)| *k).chain([REFLECTIONS.0])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{FPS_MODES, SETTINGS};

    const MIB: u64 = 1024 * 1024;

    #[test]
    fn should_step_by_memory_and_family() {
        for (name, mib, want, played) in [
            ("AMD Radeon RX 9060 XT", 16304, 4, true),
            ("AMD Radeon RX 7900 XTX", 24560, 4, false),
            ("AMD Radeon PRO W7900", 49136, 4, false),
            ("AMD Radeon RX 6800 XT", 16368, 3, false),
            ("AMD Radeon RX 7700 XT", 12272, 3, false),
            ("AMD Radeon RX 6700", 10224, 2, false),
            ("AMD Radeon RX 9060 XT", 8176, 1, false),
            ("AMD Radeon RX 7600", 8176, 1, false),
            ("AMD Radeon RX 6600M", 6128, 0, false),
            ("AMD Radeon RX 6500 XT", 4080, 0, false),
            ("AMD Radeon VII", 16368, 0, false),
            ("AMD Radeon RX 5700 XT", 8176, 0, false),
            ("Radeon (TM) RX 480 Graphics", 8192, 0, false),
            ("Radeon RX Vega", 8176, 0, false),
            ("AMD Radeon(TM) 8060S Graphics", 16384, 0, false),
            ("AMD Radeon 780M", 8192, 0, false),
            ("AMD Radeon(TM) Graphics", 16384, 0, false),
            ("AMD Radeon RX 9070 XT", 0, 0, false),
        ] {
            let s = step_of(name, mib * MIB);
            let level = u8::from(s.picture) + u8::from(s.upscaler) + u8::from(s.memory) + u8::from(s.rays);
            assert_eq!((level, s.played), (want, played), "{name} {mib}: {s:?}");
        }
    }

    #[test]
    fn should_only_raise_known_fields_and_never_past_what_is_known_to_work() {
        let all = step_of("AMD Radeon RX 9060 XT", 16 * GIB);
        for key in fields() {
            assert!(SETTINGS.iter().any(|s| s.key == key && s.target.in_block()), "{key}");
            for current in [0.0, 1.0, 2.0, 3.0, 4.0] {
                if let Some(v) = highest_value(&all, key, current, None, None) {
                    assert!(if key == "vrs_enabled" { v < current } else { v > current }, "{key}: {current} -> {v}");
                }
            }
        }
        assert_eq!(highest_value(&all, "global_illumination_quality", 1.0, None, None), Some(2.0), "ultra is left out");
        assert_eq!(highest_value(&all, "reflection_quality", 0.0, None, None), Some(1.0), "high is left out");
        assert_eq!(highest_value(&all, "reflection_quality", 2.0, None, None), None);
        for key in ["mirror_quality", "map_msaa", "rt_local_shadows", "rt_directional_shadows", "lod_scale", "grass_lod"] {
            assert!(fields().all(|k| k != key), "{key}");
        }
    }

    #[test]
    fn should_leave_out_what_a_smaller_card_has_no_room_for() {
        let twelve = step_of("AMD Radeon RX 7700 XT", 12 * GIB);
        assert_eq!(highest_value(&twelve, "bvh_quality", 2.0, None, None), None);
        assert_eq!(highest_value(&twelve, "ped_max_texture_quality", 1.0, None, None), Some(2.0));
        let eight = step_of("AMD Radeon RX 7600", 8 * GIB);
        assert_eq!(highest_value(&eight, "ped_max_texture_quality", 1.0, None, None), None);
        assert_eq!(highest_value(&eight, "directional_shadow_quality", 1.0, None, None), Some(2.0));
        let none = step_of("AMD Radeon RX 6600M", 6 * GIB);
        assert!(fields().all(|k| highest_value(&none, k, 0.0, None, None).is_none()));
    }

    #[test]
    fn should_leave_a_lighter_ray_tracing_its_fields_and_raise_nothing_in_fps_mode() {
        let all = step_of("AMD Radeon RX 9060 XT", 16 * GIB);
        assert_eq!(highest_value(&all, "bvh_quality", 1.0, Some(1.0), None), None);
        for key in fields() {
            for fps in FPS_MODES {
                assert_eq!(highest_value(&all, key, 0.0, None, Some(fps)), None, "{key}");
            }
        }
        assert!(fields().any(|key| highest_value(&all, key, 0.0, None, None).is_some()));
    }
}
