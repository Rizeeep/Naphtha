//! V3.0 (candidate C, "a tope"): frame generation past 2x, experimental and
//! off by default. Shared by the engine (`bogdy-gpu`'s `fgmulti`, which does
//! it) and the settings table (`bogdy-game`, which offers 3x/4x in the menu
//! only while one of these switches is on), so both read the same switches
//! the same way.
//!
//! - [`FSR_GENERATED_VAR`] (`BOGDY_FSR_FG_GENERATED`, 1 to 3, default 1): how
//!   many frames AMD's FSR frame generation is asked for per frame of the
//!   title (`numGeneratedFrames`). AMD documents one; the engine checks at
//!   run time whether its runtime honours more and falls back to one if not.
//! - [`OWN_MULTI_VAR`] (`BOGDY_FG_OWN_MULTI`, off by default): FSR's frame in
//!   the middle plus extra frames warped by the engine from the title's motion
//!   vectors (3x and 4x), only while the base rate is at least
//!   [`OWN_MIN_FPS_VAR`] (`BOGDY_FG_OWN_MULTI_MIN_FPS`, default 30; V3.1 T6
//!   lowered it from 50 to 40, V3.1 C to 30).
//!   Shown to the player as the "Bogdy" generator (experimental): choosing
//!   `frame_generator = bogdy` turns this path on without the switch
//!   ([`set_bogdy_chosen`]).

/// How many frames FSR is asked for per frame of the title (1 to 3).
pub const FSR_GENERATED_VAR: &str = "BOGDY_FSR_FG_GENERATED";
/// The engine's own 3x/4x (FSR in the middle plus warped frames).
pub const OWN_MULTI_VAR: &str = "BOGDY_FG_OWN_MULTI";
/// The base frame rate the own 3x/4x needs.
pub const OWN_MIN_FPS_VAR: &str = "BOGDY_FG_OWN_MULTI_MIN_FPS";
/// The default of [`OWN_MIN_FPS_VAR`].
pub const DEFAULT_OWN_MIN_FPS: f32 = 30.0;
/// The lowest [`OWN_MIN_FPS_VAR`] accepted.
pub const LEAST_OWN_MIN_FPS: f32 = 30.0;
/// The most frames generated per frame of the title (4x).
pub const MOST_GENERATED: u32 = 3;

/// `BOGDY_FSR_FG_GENERATED`'s text: 1 to 3; unset, unreadable or out of range: 1.
pub fn parse_fsr_generated(text: Option<&str>) -> u32 {
    match text.map(str::trim).and_then(|t| t.parse::<u32>().ok()) {
        Some(n @ 1..=MOST_GENERATED) => n,
        _ => 1,
    }
}

/// `BOGDY_FG_OWN_MULTI`'s text: on only with `1`/`on`/`true`/`yes`.
pub fn parse_own_multi(text: Option<&str>) -> bool {
    matches!(text.map(str::trim), Some("1" | "on" | "true" | "yes"))
}

/// `BOGDY_FG_OWN_MULTI_MIN_FPS`'s text: a number of frames a second, kept
/// within 30 to 240; anything else the default (30).
pub fn parse_min_fps(text: Option<&str>) -> f32 {
    match text.map(str::trim).and_then(|t| t.parse::<f32>().ok()) {
        Some(v) if v.is_finite() => v.clamp(LEAST_OWN_MIN_FPS, 240.0),
        _ => DEFAULT_OWN_MIN_FPS,
    }
}

/// The most frames generated per frame of the title these switches allow:
/// 3 (4x) with the own path, else what FSR is asked for (1 by default: 2x).
pub fn most_generated(fsr_generated: u32, own: bool) -> u32 {
    if own {
        MOST_GENERATED
    } else {
        fsr_generated.clamp(1, MOST_GENERATED)
    }
}

/// [`most_generated`] from the switches as they are now (environment first,
/// then the settings file, `crate::switches`).
pub fn most_generated_now() -> u32 {
    most_generated(
        parse_fsr_generated(crate::switches::var(FSR_GENERATED_VAR).as_deref()),
        parse_own_multi(crate::switches::var(OWN_MULTI_VAR).as_deref()) || bogdy_chosen(),
    )
}

/// V3.1 C: the player chose the "Bogdy" generator (`frame_generator = bogdy`).
static CHOSEN_IS_BOGDY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Notes whether the "Bogdy" generator is the one chosen (the settings, at
/// start and when the row changes).
pub fn set_bogdy_chosen(on: bool) {
    CHOSEN_IS_BOGDY.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Whether the "Bogdy" generator is the one chosen.
pub fn bogdy_chosen() -> bool {
    CHOSEN_IS_BOGDY.load(std::sync::atomic::Ordering::Relaxed)
}

/// The Bogdy generator's gate on the base rate, with a band so it does not
/// flicker: under `min_fps` it goes to 2x (one generated); back to the asked
/// 3x/4x only at 10 % above `min_fps`. `was_full`: 3x/4x on the last frame.
pub fn bogdy_full(was_full: bool, base_fps: f64, min_fps: f32) -> bool {
    let min = f64::from(min_fps);
    if was_full { base_fps >= min } else { base_fps >= min * 1.1 }
}

/// Whether a menu value of frame generation (`off`, `2x`, `3x`, ...) may be
/// offered on an AMD card when at most `most` frames are generated per frame
/// of the title.
pub fn offers_multiplier(text: &str, most: u32) -> bool {
    match text {
        "off" => true,
        _ => text
            .strip_suffix('x')
            .and_then(|n| n.parse::<u32>().ok())
            .is_some_and(|x| x >= 2 && x - 1 <= most.clamp(1, MOST_GENERATED)),
    }
}

/// The warning shown with 3x/4x (`es`: Spanish, else English).
pub fn warning(es: bool) -> &'static str {
    if es {
        "Experimental (V3.0 C): 3x/4x añade artefactos (bordes, HUD, objetos rápidos) y no baja la latencia: \
         el juego responde a su fps base, no a los fps mostrados. Generador Bogdy (experimental): pide 30 fps de base o más; \
         cuanto más baja la base, más artefactos; por debajo de 30 pasa solo a 2x y vuelve a 3x/4x al subir. Apagado por defecto."
    } else {
        "Experimental (V3.0 C): 3x/4x adds artifacts (edges, HUD, fast objects) and does not lower latency: \
         the game responds at its base frame rate, not the shown one. Bogdy generator (experimental): needs a 30 fps base or more; \
         the lower the base, the more artifacts; under 30 it goes to 2x by itself and back to 3x/4x when it rises. Off by default."
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_ask_fsr_for_one_frame_when_the_switch_is_unset_or_wrong() {
        assert_eq!(parse_fsr_generated(None), 1);
        assert_eq!(parse_fsr_generated(Some("")), 1);
        assert_eq!(parse_fsr_generated(Some("0")), 1);
        assert_eq!(parse_fsr_generated(Some("4")), 1);
        assert_eq!(parse_fsr_generated(Some("x")), 1);
        assert_eq!(parse_fsr_generated(Some(" 2 ")), 2);
        assert_eq!(parse_fsr_generated(Some("3")), 3);
    }

    #[test]
    fn should_keep_the_own_path_off_unless_asked_and_the_minimum_in_range() {
        assert!(!parse_own_multi(None));
        assert!(!parse_own_multi(Some("0")));
        assert!(!parse_own_multi(Some("2")));
        assert!(parse_own_multi(Some("on")));
        assert_eq!(parse_min_fps(None), 30.0);
        assert_eq!(parse_min_fps(Some("45")), 45.0);
        assert_eq!(parse_min_fps(Some("60")), 60.0);
        assert_eq!(parse_min_fps(Some("5")), 30.0);
        assert_eq!(parse_min_fps(Some("1000")), 240.0);
        assert_eq!(parse_min_fps(Some("NaN")), 30.0);
    }

    #[test]
    fn should_offer_past_2x_only_when_a_switch_allows_it() {
        assert_eq!(most_generated(1, false), 1);
        assert_eq!(most_generated(3, false), 3);
        assert_eq!(most_generated(1, true), 3);
        let offered = |most| {
            ["off", "2x", "3x", "4x", "6x"]
                .into_iter()
                .filter(|t| offers_multiplier(t, most))
                .collect::<Vec<_>>()
        };
        assert_eq!(offered(1), ["off", "2x"]);
        assert_eq!(offered(2), ["off", "2x", "3x"]);
        assert_eq!(offered(3), ["off", "2x", "3x", "4x"]);
        assert!(warning(true).contains("latencia") && warning(false).contains("latency"));
        assert!(warning(true).contains("30 fps") && !warning(false).contains("40 fps"));
    }

    #[test]
    fn should_drop_bogdy_to_2x_under_30_and_come_back_above_the_band() {
        assert!(bogdy_full(true, 30.0, 30.0));
        assert!(!bogdy_full(true, 29.9, 30.0));
        assert!(!bogdy_full(false, 31.0, 30.0));
        assert!(bogdy_full(false, 33.0, 30.0));
    }

    #[test]
    fn should_offer_4x_while_bogdy_is_chosen() {
        set_bogdy_chosen(true);
        assert!(bogdy_chosen() && most_generated_now() == MOST_GENERATED);
        set_bogdy_chosen(false);
        assert!(!bogdy_chosen());
    }
}
