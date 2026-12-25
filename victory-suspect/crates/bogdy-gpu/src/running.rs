//! What really runs this moment, as against what was chosen: for the monitor
//! (F9) and the settings menu (F10). Each technology says how it stands from
//! its own state (its `standing()`, beside the state it reads); the work that
//! leaves no state of its own is stamped where it is done ([`saw`]: one atomic
//! store, on the thread that records it). The words are made on the threads
//! that show them.
//!
//! "On" is said only of what ran in the last [`RECENT`] of the title's frames,
//! or of what holds a state that says it runs: a choice alone is never enough.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// How a technology stands now.
#[derive(Clone, Debug, PartialEq)]
pub enum State {
    /// It runs, as these words say ("DLSS Quality  ·  preset K").
    On(String),
    /// It was asked for and does not run: why, in the player's words.
    Held(String),
    /// Nobody asked for it.
    Off,
}

/// The technologies, in the order they are shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    Upscaler,
    RayReconstruction,
    FrameGeneration,
    Reflex,
    FrameWarp,
    NeuralRendering,
    Sharpening,
    Hdr,
    HostRayTracing,
}

impl Which {
    pub const ALL: [Which; 9] = [
        Which::Upscaler,
        Which::RayReconstruction,
        Which::FrameGeneration,
        Which::Reflex,
        Which::FrameWarp,
        Which::NeuralRendering,
        Which::Sharpening,
        Which::Hdr,
        Which::HostRayTracing,
    ];

    /// Its name in the player's language: the menu's row of it.
    pub fn name(self) -> &'static str {
        let (key, en) = match self {
            Which::Upscaler => ("setting.upscaler.label", "Upscaler"),
            Which::RayReconstruction => ("setting.ray_reconstruction.label", "Ray Reconstruction"),
            Which::FrameGeneration => ("setting.frame_generation.label", "Frame generation"),
            Which::Reflex => ("setting.reflex.label", "NVIDIA Reflex"),
            Which::FrameWarp => ("perf.frame_warp", "Reflex 2 Frame Warp"),
            Which::NeuralRendering => ("setting.neural_rendering.label", "Neural Rendering (DLSS 5)"),
            Which::Sharpening => ("setting.upscaler_sharpening.label", "Upscaler sharpening"),
            Which::Hdr => ("setting.hdr.label", "HDR10"),
            Which::HostRayTracing => ("setting.host_ray_tracing.label", "Ray tracing (host)"),
        };
        bogdy_core::i18n::lookup(key).unwrap_or(en)
    }
}

/// How `which` stands now.
pub fn standing(which: Which) -> State {
    match which {
        Which::Upscaler => crate::dlss::standing(),
        Which::RayReconstruction => crate::rr::standing(),
        Which::FrameGeneration => crate::dlssfg::standing(),
        Which::Reflex => crate::reflex::standing(),
        Which::FrameWarp => crate::framewarp::standing(),
        Which::NeuralRendering => crate::dlss::nr::standing(),
        Which::Sharpening => crate::sharpen::standing(),
        Which::Hdr => crate::hdr::standing(),
        Which::HostRayTracing => crate::rt::standing(),
    }
}

/// Every technology and how it stands now.
pub fn list() -> Vec<(Which, State)> {
    Which::ALL.into_iter().map(|w| (w, standing(w))).collect()
}

/// A [`State::Held`]'s `why` passes by itself: the technology starts, or
/// waits for the frames it works on; nothing stands in its way.
pub fn passing(why: &str) -> bool {
    ["running.why.starting", "running.why.no_frames", "running.why.rr_waiting", "running.why.nr_waiting"]
        .iter()
        .any(|key| bogdy_core::i18n::text(key) == why)
}

/// Work stamped where it is done.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Work {
    /// The layer's upscaler (DLSS, FSR or XeSS) answered a dispatch.
    Upscaled,
    /// DLSS Ray Reconstruction evaluated a frame.
    Reconstructed,
    /// The layer's sharpening ran on DLSS's picture.
    Sharpened,
}

static SEEN: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// The title's frames after which work not done again is no longer "on":
/// half a second at 60 frames a second, longer than a hitch.
const RECENT: u64 = 30;

/// `work` was done for the title's frame being made (0 is never: the count
/// is the frames presented before, plus one).
pub(crate) fn saw(work: Work) {
    SEEN[work as usize].store(crate::metrics::frames() + 1, Relaxed);
}

/// `work` was done in the last [`RECENT`] of the title's frames.
pub(crate) fn recent(work: Work) -> bool {
    within(SEEN[work as usize].load(Relaxed), crate::metrics::frames() + 1)
}

fn within(seen: u64, now: u64) -> bool {
    seen != 0 && now.saturating_sub(seen) <= RECENT
}

/// A text of the catalogs, with its first letter a capital: the monitor's
/// developer lines say "ready", a value at the right says "Ready".
pub(crate) fn capital(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
}

/// The upscaler's mode for `scale` (the render size as a part of the output
/// size), as the menu names it; a percentage for a scale of no mode.
pub(crate) fn mode_name(scale: f32) -> String {
    const MODES: [(f32, &str); 6] = [
        (1.0, "native"),
        (0.77, "ultra quality"),
        (2.0 / 3.0, "quality"),
        (0.58, "balanced"),
        (0.5, "performance"),
        (1.0 / 3.0, "ultra performance"),
    ];
    match MODES.iter().find(|(s, _)| (s - scale).abs() < 0.015) {
        Some((_, name)) => bogdy_core::i18n::known("menu.choice", name).to_owned(),
        None => format!("{:.0}%", scale * 100.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_call_on_only_what_ran_lately() {
        assert!(!within(0, 1), "never done");
        assert!(within(10, 10) && within(10, 10 + RECENT));
        assert!(!within(10, 11 + RECENT), "done, and not again for half a second");
        assert!(within(12, 10), "done for a frame not presented yet");
    }

    #[test]
    fn should_name_the_modes_as_the_menu_does() {
        assert_eq!(mode_name(0.58), "Balanced");
        assert_eq!(mode_name(2.0 / 3.0), "Quality");
        assert_eq!(mode_name(1.0), "Native");
        assert_eq!(mode_name(0.45), "45%");
        assert_eq!(capital("ready"), "Ready");
        assert_eq!(capital(""), "");
    }

    #[test]
    fn should_tell_a_wait_from_a_stop() {
        let text = |key| bogdy_core::i18n::text(key);
        assert!(passing(text("running.why.starting")) && passing(text("running.why.rr_waiting")));
        assert!(!passing(text("running.why.rr_missing")) && !passing(text("running.why.reflex_refused")));
    }

    #[test]
    fn every_technology_has_a_name() {
        for w in Which::ALL {
            assert!(!w.name().is_empty() && !w.name().contains('.'), "{w:?}: {}", w.name());
        }
    }
}
