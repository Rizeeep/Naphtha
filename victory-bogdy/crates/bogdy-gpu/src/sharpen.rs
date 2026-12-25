//! Sharpening of the upscaled picture, one strength for whichever upscaler
//! answers the title's (the layer's settings, [`ask`]): FSR sharpens with
//! its own RCAS, given the strength in its dispatch (`crate::fsr`); XeSS is
//! handed none; with the title's own upscaler nothing is sharpened.
//!
//! VIctory Bogdy is AMD only (V2.8): the compute pass of ours that ran on
//! DLSS's output (RCAS or CAS, its filter row and its replay tool) is gone
//! with DLSS.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};

/// The strength asked for, 0 (off) to 1, as an `f32`'s bits.
static ASKED: AtomicU32 = AtomicU32::new(0);


/// Asks for a strength, 0 (off) to 1; taken at the next dispatch.
pub fn ask(strength: f64) {
    let s = if strength.is_finite() { strength.clamp(0.0, 1.0) as f32 } else { 0.0 };
    ASKED.store(s.to_bits(), Relaxed);
}

/// The strength asked for, 0 (off) to 1.
pub fn strength() -> f32 {
    f32::from_bits(ASKED.load(Relaxed))
}

/// What an upscaler's record for [`say_handed`] starts as: no line said yet
/// (no pair of strengths has these bits: both halves are a NaN's).
pub(crate) const NOT_SAID: u64 = u64::MAX;

/// Says (INFO) the sharpening `upscaler` is handed, `handed` (0 to 1; 1 is
/// RCAS at its maximum), beside the strength asked for ([`strength`]: the
/// settings' `upscaler_sharpening`, the F10 row, or `BOGDY_SHARPENING`), at
/// its first dispatch and again whenever either changes (the row is live).
/// `said`: the upscaler's own record, starting as [`NOT_SAID`]. One atomic
/// swap a dispatch when nothing changes.
pub(crate) fn say_handed(said: &AtomicU64, upscaler: &'static str, handed: f32) {
    let asked = strength();
    let now = (u64::from(handed.to_bits()) << 32) | u64::from(asked.to_bits());
    if said.swap(now, Relaxed) != now {
        tracing::info!(
            upscaler,
            handed = format_args!("{handed:.2}"),
            asked = format_args!("{asked:.2}"),
            "upscaler sharpening: the strength the upscaler is handed (0 = none, 1 = RCAS at its maximum; asked = \
             upscaler_sharpening / F10 / BOGDY_SHARPENING)"
        );
    }
}

/// For the settings menu: which sharpener runs, or why none.
pub fn status() -> String {
    if strength() <= 0.0 {
        return bogdy_core::i18n::text("status.sharpen_off").to_owned();
    }
    match crate::dlss::upscaler() {
        crate::dlss::FSR => bogdy_core::i18n::text("status.sharpen_fsr").to_owned(),
        // XeSS is handed no strength and no pass runs after it.
        crate::dlss::XESS => bogdy_core::i18n::lookup("status.sharpen_xess")
            .unwrap_or("XeSS runs: nothing is sharpened (this row changes nothing with XeSS).")
            .to_owned(),
        _ => bogdy_core::i18n::lookup("status.sharpen_title_unsupported")
            .unwrap_or("The title's own upscaler is not sharpened.")
            .to_owned(),
    }
}
