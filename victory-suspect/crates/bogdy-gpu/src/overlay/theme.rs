//! VIctory Suspect's look: every colour the engine's own panels are drawn
//! with, in one place. Black and dark grey grounds, white and grey text, the
//! two greens of the brand for what is chosen and what is live, amber for
//! what waits, red only for what is wrong.
//!
//! Colours are display (sRGB) values.

/// An sRGB colour.
pub type Rgb = [u8; 3];

// --- Grounds ----------------------------------------------------------------

/// A panel's ground.
pub const GROUND: Rgb = [0x0D, 0x0E, 0x0D];
/// The header, the side bar and the footer: darker than the ground.
pub const EDGE: Rgb = [0x07, 0x08, 0x07];
/// What is selected, and the strip that describes it.
pub const LIFT: Rgb = [0x1B, 0x1E, 0x1A];
/// Hairlines between rows and sections.
pub const LINE: Rgb = [0x2E, 0x32, 0x2D];
/// The empty part of a bar, and a keycap's ground.
pub const TRACK: Rgb = [0x26, 0x29, 0x25];

/// A question over a panel: as dark as the ground, and opaque.
pub const SOLID: Rgb = [0x12, 0x14, 0x12];
/// Text on the brand's green.
pub const INK: Rgb = [0x0A, 0x10, 0x04];

/// Whether `c` is a ground: what a translucent panel lets the game through.
/// Text, marks and figures stay opaque over it.
pub fn is_ground(c: Rgb) -> bool {
    [GROUND, EDGE, LIFT, TRACK].contains(&c)
}

// --- The brand --------------------------------------------------------------

/// The main green (#76B900): bars, marks, the active item.
pub const GREEN: Rgb = [0x76, 0xB9, 0x00];
/// The bright green (#AEF532): the value being changed, the edition's name.
pub const BRIGHT: Rgb = [0xAE, 0xF5, 0x32];

// --- Text -------------------------------------------------------------------

pub const WHITE: Rgb = [0xF6, 0xF8, 0xF5];
pub const TEXT: Rgb = [0xCD, 0xD2, 0xCB];
pub const DIM: Rgb = [0x93, 0x9A, 0x91];

// --- Status -----------------------------------------------------------------

/// Waits for a restart, or is near its limit.
pub const AMBER: Rgb = [0xF0, 0xB2, 0x4B];
/// Wrong, or over its limit.
pub const RED: Rgb = [0xFF, 0x6F, 0x66];

// --- The memory bar's pools (F9) --------------------------------------------

pub const POOL_STREAMED: Rgb = BRIGHT;
pub const POOL_TEXTURES: Rgb = GREEN;
pub const POOL_COPIES: Rgb = [0x3F, 0x7D, 0x2A];
pub const POOL_FED_HEAP: Rgb = [0xC7, 0xCD, 0xC5];
pub const POOL_GEOMETRY: Rgb = [0x83, 0x8B, 0x81];
pub const POOL_RAY_TRACING: Rgb = AMBER;
pub const POOL_BIND: Rgb = [0x2F, 0x9E, 0x73];
pub const POOL_FRAME_GEN: Rgb = [0x66, 0xD3, 0xB0];
pub const POOL_SHARPEN: Rgb = [0xDD, 0xF7, 0xAE];
pub const POOL_RAY_RECONSTRUCTION: Rgb = [0xF6, 0xDB, 0x8F];
pub const POOL_UPLOAD: Rgb = [0x5F, 0x8F, 0x8A];
pub const POOL_READ_BACK: Rgb = [0xB0, 0x85, 0x4C];
pub const POOL_DIAGNOSTICS: Rgb = [0x9C, 0x97, 0x8D];
pub const POOL_ALIAS: Rgb = [0x9B, 0xC4, 0x8A];
pub const POOL_FREE: Rgb = [0x45, 0x4B, 0x43];
pub const POOL_OTHER: Rgb = [0x5C, 0x63, 0x5A];
pub const POOL_SMALLER: Rgb = DIM;

#[cfg(test)]
mod tests {
    use super::*;

    /// The relative luminance of `c` (WCAG 2.x).
    fn luminance(c: Rgb) -> f32 {
        let lin = |v: u8| {
            let c = f32::from(v) / 255.0;
            if c <= 0.040_45 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2])
    }

    /// The WCAG contrast ratio of `a` on `b`.
    fn contrast(a: Rgb, b: Rgb) -> f32 {
        let (la, lb) = (luminance(a), luminance(b));
        let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
        (hi + 0.05) / (lo + 0.05)
    }

    #[test]
    fn the_greens_are_the_brands() {
        assert_eq!(GREEN, [0x76, 0xB9, 0x00]);
        assert_eq!(BRIGHT, [0xAE, 0xF5, 0x32]);
    }

    /// Every text colour stays readable (WCAG 2.2 AA, 4.5:1) on every ground
    /// it is drawn on.
    #[test]
    fn should_keep_aa_contrast_when_text_sits_on_any_ground() {
        for ground in [GROUND, EDGE, LIFT, TRACK] {
            for (name, text) in [
                ("white", WHITE),
                ("text", TEXT),
                ("dim", DIM),
                ("green", GREEN),
                ("bright", BRIGHT),
                ("amber", AMBER),
                ("red", RED),
            ] {
                let ratio = contrast(text, ground);
                assert!(ratio >= 4.5, "{name} on {ground:?}: {ratio:.2}");
            }
        }
    }

    #[test]
    fn should_keep_hairlines_quiet_but_visible_when_on_the_ground() {
        let ratio = contrast(LINE, GROUND);
        assert!((1.4..3.0).contains(&ratio), "{ratio:.2}");
    }
}
