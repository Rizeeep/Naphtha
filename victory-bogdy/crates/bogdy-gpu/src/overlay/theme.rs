//! VIctory Bogdy's overlay theme (3.1.1 Deluxe, the palette of the design
//! branch): every colour and every metric the overlay's panels are drawn
//! with, in one place. Near-black ground, brushed metal, one red. The dark
//! red (`neon::ACCENT`) fills plates and bars and is never text; the lit red
//! (`neon::PINK`) is for thin lines and hitches; small red words take
//! `neon::LINK`. Gold is the focus and what is being chosen.
//!
//! Token names are historical (kept so no drawing code changes): `SUNSET` is
//! the red of small words, `neon::PINK` the lit red, `neon::CYAN` metal,
//! `neon::VIOLET` steel.
//!
//! Colours are display (sRGB) values; metrics are pixels before scaling.

/// An sRGB colour.
pub type Rgb = [u8; 3];

// --- Ground -----------------------------------------------------------------

/// The panel's ground, a vertical gradient top to bottom.
pub const GROUND_TOP: Rgb = [18, 16, 20];
pub const GROUND_BOTTOM: Rgb = [7, 6, 8];
/// The F10 menu's header band and its sidebar.
pub const HEADER: Rgb = [18, 16, 20];
pub const SIDEBAR: Rgb = [11, 10, 13];
/// The footer band (key hints).
pub const FOOTER: Rgb = [11, 10, 13];
/// A selected row / active page, lifted with a warm tint.
pub const LIFT: Rgb = [42, 12, 19];
/// The 1px line just inside the top border, a soft bevel.
pub const BEVEL: Rgb = [48, 43, 51];

// --- Lines ------------------------------------------------------------------

/// The border around a panel and the sidebar's edge.
pub const HAIRLINE: Rgb = [82, 40, 50];
/// A rule between sections (faded to the ground at its ends).
pub const RULE: Rgb = [59, 34, 41];
/// A meter's empty track.
pub const TRACK: Rgb = [28, 24, 30];

// --- Accent -----------------------------------------------------------------

/// The accent of plates and bars, the brand's dark red. Never text.
pub const ACCENT: Rgb = [0xC4, 0x0D, 0x1D];
/// Champagne gold.
pub const GOLD: Rgb = [0xD4, 0xAF, 0x37];
/// The accent lit: values, the active page's name.
pub const GOLD_LIGHT: Rgb = [0xF5, 0xD2, 0x7A];
/// The accent in shadow: the start of a gold bar's gradient, the monogram's box.
pub const GOLD_DEEP: Rgb = [0x8A, 0x6A, 0x18];
/// The brand's red as small words (`BY BOGDY`): light enough to read.
pub const SUNSET: Rgb = [0xFF, 0x7A, 0x86];

// --- Text -------------------------------------------------------------------

pub const IVORY: Rgb = [246, 242, 244];
pub const TEXT: Rgb = [213, 216, 222];
pub const DIM: Rgb = [176, 167, 178];

// --- Status -----------------------------------------------------------------

/// Takes effect at once.
pub const SAGE: Rgb = [95, 240, 176];
/// Takes effect at the next start.
pub const AMBER: Rgb = [245, 176, 76];
/// Fixed by the environment; a hitch in the frame graph.
pub const ROSE: Rgb = [255, 122, 134];
/// The frame-time graph's ordinary bars.
pub const GRAPH: Rgb = [176, 178, 186];
/// Frame generation's presented rate.
pub const GENERATED: Rgb = [95, 240, 176];

// --- Metrics (before scaling) -----------------------------------------------

/// A cell of the grid: the smoothed glyph (10 x 18) and a pixel of space on
/// either side.
pub const CELL_W: u32 = 12;
pub const GLYPH_W: u32 = 10;
pub const GLYPH_H: u32 = 18;
/// Where a glyph's baseline is, rows from its top.
pub const BASELINE: u32 = 14;

/// The F10 menu.
pub const MENU_MARGIN: u32 = 20;
pub const MENU_ROW: u32 = 26;
pub const MENU_RADIUS: u32 = 10;
/// The header band (brand) and the footer band (hints).
pub const TITLE_H: u32 = 52;
pub const FOOTER_H: u32 = 32;
pub const RULE_H: u32 = 12;
/// The sidebar's navigation rows, and the space above the first.
pub const NAV_ROW: u32 = 34;
pub const NAV_TOP: u32 = 14;

/// The F9 HUD and the compact pipelines card.
pub const HUD_MARGIN: u32 = 14;
pub const HUD_ROW: u32 = 22;
pub const HUD_RADIUS: u32 = 8;

/// The centred loading card.
pub const CARD_MARGIN: u32 = 28;
pub const CARD_ROW: u32 = 28;
pub const CARD_RADIUS: u32 = 12;

/// A selected row's gold bar, and its inset from the row's top and bottom.
pub const ACCENT_BAR: u32 = 2;
pub const ACCENT_INSET: u32 = 4;

/// Type sizes, times the font's: the brand, section capitals (drawn smaller
/// but advancing a whole cell, so tracked out), the sidebar's pages.
pub const BRAND_SIZE: f32 = 1.5;
pub const CAPS_SIZE: f32 = 0.75;
pub const NAV_SIZE: f32 = 0.875;

/// The relative luminance of `c` (WCAG 2.x).
pub fn luminance(c: Rgb) -> f32 {
    let lin = |v: u8| {
        let c = f32::from(v) / 255.0;
        if c <= 0.040_45 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2])
}

/// The WCAG contrast ratio of `a` on `b`.
pub fn contrast(a: Rgb, b: Rgb) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every text colour stays readable (WCAG 2.2 AA, 4.5:1) on every ground
    /// it is drawn on, including the selected row's lift.
    #[test]
    fn should_keep_aa_contrast_when_text_sits_on_any_ground() {
        for ground in [GROUND_TOP, GROUND_BOTTOM, HEADER, SIDEBAR, FOOTER, LIFT] {
            for (name, text) in [
                ("ivory", IVORY),
                ("text", TEXT),
                ("dim", DIM),
                ("gold", GOLD),
                ("gold light", GOLD_LIGHT),
                ("sunset", SUNSET),
                ("sage", SAGE),
                ("amber", AMBER),
                ("rose", ROSE),
            ] {
                let ratio = contrast(text, ground);
                assert!(ratio >= 4.5, "{name} on {ground:?}: {ratio:.2}");
            }
        }
    }

    #[test]
    fn should_keep_hairlines_quiet_but_visible_when_on_the_ground() {
        let ratio = contrast(HAIRLINE, GROUND_BOTTOM);
        assert!((1.4..3.0).contains(&ratio), "{ratio:.2}");
    }
}

/// V2.3 "dark luxury neon", V3.1 Deluxe's colours: the F10 menu's and the F9 panel's own tokens
/// (the grid panels keep the colours above).
pub mod neon {
    use super::Rgb;

    pub const GROUND: Rgb = [7, 6, 8];
    pub const GROUND_TOP: Rgb = [18, 16, 20];
    pub const SIDE: Rgb = [11, 10, 13];
    pub const CARD: Rgb = [20, 17, 22];
    pub const CARD_LIFT: Rgb = [42, 12, 19];
    pub const LINE: Rgb = [59, 34, 41];
    /// The light edge on top of a plate.
    pub const EDGE: Rgb = [48, 43, 51];
    pub const IVORY: Rgb = [246, 242, 244];
    pub const TEXT: Rgb = [213, 216, 222];
    pub const DIM: Rgb = [176, 167, 178];
    pub const GOLD: Rgb = [245, 210, 122];
    /// The brand's dark red: plates, bars and marks, never text.
    pub const ACCENT: Rgb = [196, 13, 29];
    /// The dark red in shadow, where a plate's or a bar's gradient starts.
    pub const ACCENT_DEEP: Rgb = [110, 20, 32];
    /// The lit red: thin lines and the graph's hitches.
    pub const PINK: Rgb = [255, 30, 50];
    /// The red of words.
    pub const LINK: Rgb = [255, 122, 134];
    pub const CYAN: Rgb = [213, 216, 222];
    pub const VIOLET: Rgb = [150, 155, 165];
    pub const MINT: Rgb = [95, 240, 176];
    pub const AMBER: Rgb = [245, 176, 76];
    pub const RED: Rgb = [255, 122, 134];

    // The F9 panel stays for hours in one corner, so what never changes on
    // it is dimmer than the figures that do (OLED screens): its labels, its
    // notes, the values that stand still, and a full meter.
    pub const HUD_LABEL: Rgb = [146, 139, 149];
    pub const HUD_NOTE: Rgb = [131, 125, 134];
    pub const HUD_STILL: Rgb = [186, 182, 188];
    pub const HUD_STEEL: Rgb = [84, 86, 94];
    pub const HUD_METAL: Rgb = [139, 144, 154];
    pub const HUD_FULL: Rgb = [185, 132, 54];

    // Pool colours of the F9 memory bar (moved here from perf.rs so every
    // colour lives in this module).
    pub const POOL_BIND: Rgb = [45, 212, 191];
    pub const POOL_FRAME_GEN: Rgb = [176, 124, 222];
    pub const POOL_SHARPEN: Rgb = [134, 239, 172];
    pub const POOL_RAY_RECONSTRUCTION: Rgb = [129, 140, 248];
    pub const POOL_UPLOAD: Rgb = [163, 230, 53];
    pub const POOL_READ_BACK: Rgb = [214, 178, 138];
    pub const POOL_DIAGNOSTICS: Rgb = [168, 159, 150];
    pub const POOL_ALIAS: Rgb = [245, 210, 122];
    pub const POOL_FREE: Rgb = [70, 40, 46];
    /// What no pool names: apart from the bar's empty track.
    pub const POOL_OTHER: Rgb = [84, 110, 144];
}

#[cfg(test)]
#[test]
fn neon_text_keeps_aa_contrast_on_its_grounds() {
    use neon::*;
    for ground in [GROUND, GROUND_TOP, SIDE, CARD, CARD_LIFT] {
        for (name, text) in [("ivory", IVORY), ("text", TEXT), ("dim", DIM), ("gold", GOLD), ("pink", PINK), ("cyan", CYAN), ("violet", VIOLET), ("mint", MINT), ("amber", AMBER), ("red", RED), ("link", LINK), ("hud label", HUD_LABEL), ("hud note", HUD_NOTE), ("hud still", HUD_STILL)] {
            let ratio = contrast(text, ground);
            assert!(ratio >= 4.5, "{name} on {ground:?}: {ratio:.2}");
        }
    }
}

#[cfg(test)]
#[test]
fn what_stands_still_on_the_f9_panel_is_dimmer_than_its_figures() {
    use neon::*;
    for ground in [GROUND, CARD] {
        for still in [HUD_LABEL, HUD_NOTE, HUD_STILL, HUD_FULL, HUD_METAL] {
            assert!(contrast(still, ground) < 0.65 * contrast(IVORY, ground), "{still:?}");
        }
    }
    assert!(contrast(POOL_OTHER, LINE) > 2.0, "the bar's parts stand out from its empty track");
    // Hierarchy: a value over its label over a note.
    assert!(luminance(HUD_STILL) > luminance(HUD_LABEL) && luminance(HUD_LABEL) > luminance(HUD_NOTE));
}
