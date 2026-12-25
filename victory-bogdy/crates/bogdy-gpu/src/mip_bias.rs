//! `BOGDY_MIP_BIAS` (or `mip_bias` in settings.ini): a texture LOD bias added
//! to the samplers the title makes (`CreateSampler` and `CreateSamplerX`).
//!
//! - `auto-soft` (V3.0: the default, also unset or empty): `log2(render width /
//!   display width)` only while an upscaler (FSR/XeSS) is active, else nothing:
//!   -0.377 at FSR's 0.77, -0.585 at 2/3, -1.0 at 1/2. The softer bound both
//!   NVIDIA's DLSS guide and AMD's manual give for content that shimmers.
//! - `auto`: the formula of AMD's FSR 4.1.2 manual (`mipBias =
//!   log2(renderResolution / displayResolution) - 1.0`, the same as NVIDIA's
//!   DLSS Programming Guide 3.5): `log2(ratio) - 1` with an upscaler on, else
//!   nothing. At 720 to 1080, 1440, 2160: -1.585, -2.0, -2.585.
//! - `off`: the title's own bias, the descriptor untouched (the V2.8 default).
//! - a number (`-1.5`, `0.5`): that offset.
//!
//! The offset is added to the title's incoming `desc.MipLODBias` (so it stacks
//! on top of any in-game `manual_mip_bias` or title upscaler bias already
//! written into the descriptor) and the sum is clamped to the D3D12 range.
//! Kept as the title made them: comparison samplers, minimum and maximum
//! reduction samplers, samplers whose LOD range is flat (no mip filter, or
//! `min_lod >= max_lod`), and point samplers (point minification and
//! magnification, not anisotropic).
//!
//! Timing: `auto` and `auto-soft` read the active render/display ratio at the
//! moment `host::make` builds the sampler (`dlss::resetting` / `dlss::dispatch`
//! populate the ratio). V3.0: before the first upscaler reset the ratio the
//! settings ask for is used (`dlss::expected_ratio`), so the samplers made at
//! the start get the offset too. A sampler made before a later change of the
//! upscaler mode keeps its offset until the title makes it again.
//!
//! Static samplers of the root signatures (V3.0, `BOGDY_MIP_BIAS_STATIC`,
//! `mip_bias_static` in settings.ini, default -0.5): a FIXED offset, not the
//! upscaler's ratio, because the root signature is part of every cached
//! pipeline's name and PREPARE builds them offline, before any upscaler is
//! chosen; a ratio-dependent value would make PLAY miss every prepared
//! pipeline with a static sampler. The same kinds are kept, and so is a
//! static sampler the title already sharpened (bias -1 or lower). A non-zero
//! value is part of the warm manifest's identity ([`static_identity`]): a
//! change asks for a new PREPARE. `off` (or `0`) is V2.8 exactly.
//!
//! One INFO line logs the mode; once, after 30 s or 256 samplers, a second
//! logs the histogram of incoming title biases and changed/kept counts (the
//! static ones too), after which the enabled path is lock-free.
//!
//! `BOGDY_MIP_BIAS_SANITIZE` (V2.7, AMD cards, on unless `0`): whatever the
//! mode, a bias that is not a number or infinite becomes 0 and a finite one
//! out of D3D12's range is clamped to [-16, 15.99] before it reaches
//! `CreateSampler` or a root signature's static sampler. A finite bias in the
//! range is handed on bit for bit. `0`: the V2.6 behaviour (the title's value
//! as it came, NaN included, with the switch off or an offset of 0).

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;

/// The environment variable name.
pub(crate) const SWITCH: &str = "BOGDY_MIP_BIAS";

/// Samplers seen after which the summary is logged (or [`SUMMARY_AFTER`]).
const SUMMARY_SAMPLERS: u64 = 256;
const SUMMARY_AFTER: Duration = Duration::from_secs(30);
/// The most an offset can be (the D3D12 range's size).
const MAX_OFFSET: f32 = 16.0;

/// The scene's width over the display's width while DLSS/FSR is active, as f32
/// bits (`0`: upscaler off or unknown). Updated by `crate::dlss` via [`set_scale`].
static RENDER_RATIO: AtomicU32 = AtomicU32::new(0);
/// Set once the one-time histogram summary has been logged so steady-state
/// sampler creation never touches the stats mutex.
static SUMMARISED: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Mode {
    Off,
    Auto,
    AutoSoft,
    Offset(f32),
}

/// The mode a value names; anything unreadable is off.
pub(crate) fn parse(value: &str) -> Mode {
    let value = value.trim();
    if value.eq_ignore_ascii_case("off") {
        return Mode::Off;
    }
    if value.eq_ignore_ascii_case("auto") {
        return Mode::Auto;
    }
    if value.eq_ignore_ascii_case("auto-soft") {
        return Mode::AutoSoft;
    }
    match value.parse::<f32>() {
        Ok(v) if v.is_finite() => Mode::Offset(v.clamp(-MAX_OFFSET, MAX_OFFSET)),
        _ => Mode::Off,
    }
}

/// The revert switch of the bias clean-up (V2.7, AMD cards).
pub(crate) const SANITIZE_SWITCH: &str = "BOGDY_MIP_BIAS_SANITIZE";

/// Whether a value of `BOGDY_MIP_BIAS_SANITIZE` leaves the clean-up on: all
/// but `0` (unset included).
fn sanitize_asked(value: Option<&str>) -> bool {
    value.is_none_or(|v| v.trim() != "0")
}

/// Whether sampler biases are cleaned (non-finite to 0, finite to D3D12's
/// range): on AMD cards unless `BOGDY_MIP_BIAS_SANITIZE=0`. Other cards keep
/// the V2.6 behaviour.
pub(crate) fn sanitizing() -> bool {
    static ASKED: OnceLock<bool> = OnceLock::new();
    bogdy_shader::emit::host_is_amd()
        && *ASKED.get_or_init(|| sanitize_asked(std::env::var(SANITIZE_SWITCH).ok().as_deref()))
}

/// A bias D3D12 takes: NaN and infinities 0, a finite value out of the range
/// clamped to it, a finite value in the range bit for bit (`-0.0` included).
pub(crate) fn sanitize_bias(bias: f32) -> f32 {
    if !bias.is_finite() {
        0.0
    } else if bias < D3D12_MIP_LOD_BIAS_MIN {
        D3D12_MIP_LOD_BIAS_MIN
    } else if bias > D3D12_MIP_LOD_BIAS_MAX {
        D3D12_MIP_LOD_BIAS_MAX
    } else {
        bias
    }
}

/// A static sampler's bias as it goes in the root signature: cleaned when
/// [`sanitizing`], else as the shader gave it (V2.6). V3.0: the root
/// signatures take [`static_sampler_bias`], which starts from the same.
#[cfg(test)]
fn static_bias(bias: f32) -> f32 {
    if sanitizing() { sanitize_bias(bias) } else { bias }
}

/// The V3.0 static samplers' switch (`mip_bias_static` in settings.ini).
pub(crate) const STATIC_SWITCH: &str = "BOGDY_MIP_BIAS_STATIC";
/// The static samplers' offset while [`STATIC_SWITCH`] says nothing.
pub(crate) const STATIC_DEFAULT: f32 = -0.5;
/// The static offsets taken: from -2 (sharper) to 0 (V2.8).
const STATIC_RANGE: (f32, f32) = (-2.0, 0.0);
/// A static sampler whose own bias is this or lower is the title's sharpened
/// one and keeps it (as `crate::sampler::static_raised` does).
const STATIC_SHARPENED: f32 = -1.0;

/// The static offset a value of [`STATIC_SWITCH`] names: unset or empty the
/// default, `off` or `0` none, a number clamped to [`STATIC_RANGE`], anything
/// else the default (said by the caller).
pub(crate) fn static_offset_of(value: Option<&str>) -> f32 {
    let Some(value) = value.map(str::trim).filter(|v| !v.is_empty()) else {
        return STATIC_DEFAULT;
    };
    if value.eq_ignore_ascii_case("off") {
        return 0.0;
    }
    match value.parse::<f32>() {
        Ok(v) if v.is_finite() => v.clamp(STATIC_RANGE.0, STATIC_RANGE.1),
        _ => STATIC_DEFAULT,
    }
}

/// The static samplers' offset of this run, read once (before the first
/// pipeline: PLAY's settings and PREPARE's `prepare_screen_effects` give the
/// file's value first), and logged once.
pub(crate) fn static_offset() -> f32 {
    static OFFSET: OnceLock<f32> = OnceLock::new();
    *OFFSET.get_or_init(|| {
        let text = bogdy_core::switches::var(STATIC_SWITCH);
        let offset = static_offset_of(text.as_deref());
        tracing::info!(
            "{STATIC_SWITCH}: static samplers of the root signatures {} (asked {:?}; fixed, not the upscaler's ratio, \
             so PREPARE and PLAY agree; part of the pipeline cache's identity)",
            if offset == 0.0 { "keep the title's bias (off)".to_owned() } else { format!("get {offset:+.3}") },
            text.as_deref().unwrap_or("default")
        );
        offset
    })
}

/// What the warm manifest takes from the static offset: nothing while it is
/// off (the identity stays V2.8's), else the offset.
pub(crate) fn static_identity() -> Vec<u8> {
    static_identity_of(static_offset())
}

fn static_identity_of(offset: f32) -> Vec<u8> {
    if offset == 0.0 { Vec::new() } else { format!("static mip bias {offset:+.4}").into_bytes() }
}

/// Static samplers seen and of them changed (for the summary line).
static STATIC_SEEN: AtomicU64 = AtomicU64::new(0);
static STATIC_CHANGED: AtomicU64 = AtomicU64::new(0);

/// A static sampler's bias with `offset` (see the module notes), the bias
/// first cleaned when `sanitize`. `desc` is the static sampler as a sampler
/// description (its bias the shader's).
fn static_transform(desc: D3D12_SAMPLER_DESC, offset: f32, sanitize: bool) -> (f32, bool) {
    let base = if sanitize { sanitize_bias(desc.MipLODBias) } else { desc.MipLODBias };
    if offset == 0.0 || !base.is_finite() || base <= STATIC_SHARPENED {
        return (base, false);
    }
    let (out, verdict) = apply(D3D12_SAMPLER_DESC { MipLODBias: base, ..desc }, offset);
    (out.MipLODBias, verdict == Verdict::Changed)
}

/// A static sampler's bias as it goes in the root signature: cleaned when
/// [`sanitizing`] (as V2.7), plus this run's [`static_offset`] where the sampler takes one.
pub(crate) fn static_sampler_bias(
    filter: u32,
    address: [u32; 3],
    comparison: u32,
    min_lod: f32,
    max_lod: f32,
    bias: f32,
) -> f32 {
    let desc = D3D12_SAMPLER_DESC {
        Filter: D3D12_FILTER(filter as i32),
        AddressU: D3D12_TEXTURE_ADDRESS_MODE(address[0] as i32),
        AddressV: D3D12_TEXTURE_ADDRESS_MODE(address[1] as i32),
        AddressW: D3D12_TEXTURE_ADDRESS_MODE(address[2] as i32),
        MipLODBias: bias,
        MaxAnisotropy: 1,
        ComparisonFunc: D3D12_COMPARISON_FUNC(comparison as i32),
        BorderColor: [0.0; 4],
        MinLOD: min_lod,
        MaxLOD: max_lod,
    };
    let (out, changed) = static_transform(desc, static_offset(), sanitizing());
    STATIC_SEEN.fetch_add(1, Relaxed);
    STATIC_CHANGED.fetch_add(u64::from(changed), Relaxed);
    out
}

/// The mode a value of [`SWITCH`] names, V3.0: unset or empty is `auto-soft`.
pub(crate) fn mode_of(value: Option<&str>) -> Mode {
    match value.map(str::trim).filter(|v| !v.is_empty()) {
        None => Mode::AutoSoft,
        Some(v) => parse(v),
    }
}

/// The mode configured by `BOGDY_MIP_BIAS` (or the settings file) at startup.
fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| mode_of(bogdy_core::switches::var(SWITCH).as_deref()))
}

/// The render/display ratio the offset goes by now: the upscaler's live one,
/// else, before its first reset, the one the settings ask for.
fn ratio_now() -> Option<f32> {
    render_ratio().or_else(crate::dlss::expected_ratio)
}

/// Updates the render-to-display width ratio used by `BOGDY_MIP_BIAS=auto`
/// and `auto-soft`. Pass `Some(render_width / display_width)` while an
/// upscaler is active, or `None` when off.
pub(crate) fn set_scale(ratio: Option<f32>) {
    let bits = ratio.filter(|r| r.is_finite() && *r > 0.0).map_or(0, f32::to_bits);
    RENDER_RATIO.store(bits, Relaxed);
}

/// The scene's width over the display's while an upscaler is active (`None`:
/// off or not known yet). Also read by the bias measurement line
/// (`crate::texevents::bias_watch`).
pub(crate) fn render_ratio() -> Option<f32> {
    let bits = RENDER_RATIO.load(Relaxed);
    (bits != 0).then(|| f32::from_bits(bits))
}

fn describe(mode: Mode) -> String {
    match mode {
        Mode::Off => "off, the title's own bias".into(),
        Mode::Auto => "auto, up to FSR's log2(render/display) - 1 with upscaler on, else 0".into(),
        Mode::AutoSoft => {
            "auto-soft (default), log2(render/display) with upscaler on, never past FSR's log2(render/display) - 1, else 0"
                .into()
        }
        Mode::Offset(v) => format!("offset {v:+.3}"),
    }
}

/// The offset to add for `mode`, given the scene's width over the display's
/// (`None`: upscaler off). Always finite.
pub(crate) fn offset(mode: Mode, ratio: Option<f32>) -> f32 {
    let log = |ratio: Option<f32>| ratio.filter(|r| r.is_finite() && *r > 0.0).map(f32::log2);
    let v = match mode {
        Mode::Off => 0.0,
        Mode::Auto => log(ratio).map_or(0.0, |l| l - 1.0),
        Mode::AutoSoft => log(ratio).unwrap_or(0.0),
        Mode::Offset(v) => v,
    };
    if v.is_finite() {
        v.clamp(-MAX_OFFSET, MAX_OFFSET)
    } else {
        0.0
    }
}

/// What became of one sampler.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Changed,
    /// The offset was 0 or the sum clamped back to the same bias.
    Same,
    Comparison,
    Reduction,
    FlatLod,
    Point,
}

/// The bias FSR 4.1.2's manual asks for at a render/display ratio,
/// `log2(ratio) - 1` (`None`: no upscaler or an unusable ratio). V3.0: the
/// `auto` modes never push a sampler past it. Measured in the V2.8 test
/// (02-A.log): the title already gives its own material samplers -1.379 at
/// FSR's 0.769, which is this value, so they are left as they are.
fn fsr_target(ratio: Option<f32>) -> Option<f32> {
    ratio.filter(|r| r.is_finite() && *r > 0.0).map(|r| r.log2() - 1.0)
}

/// `desc` with `offset` added to its bias, or as it was when it is one of the
/// kinds kept.
fn apply(desc: D3D12_SAMPLER_DESC, offset: f32) -> (D3D12_SAMPLER_DESC, Verdict) {
    apply_with(desc, offset, None)
}

/// [`apply`], and with a `floor` the sum never goes below it: a bias already
/// at or below the floor is kept as it is.
fn apply_with(mut desc: D3D12_SAMPLER_DESC, offset: f32, floor: Option<f32>) -> (D3D12_SAMPLER_DESC, Verdict) {
    let filter = desc.Filter.0;
    let reduction = (filter >> 7) & 3;
    let verdict = if reduction == 1 || desc.ComparisonFunc != D3D12_COMPARISON_FUNC_NEVER {
        Verdict::Comparison
    } else if reduction != 0 {
        Verdict::Reduction
    } else if desc.MinLOD >= desc.MaxLOD {
        Verdict::FlatLod
    } else if filter & 0x40 == 0 && filter & 0x14 == 0 {
        Verdict::Point
    } else if offset == 0.0 {
        Verdict::Same
    } else {
        let bias = if desc.MipLODBias.is_nan() { 0.0 } else { desc.MipLODBias };
        let sum = match floor {
            Some(f) if bias <= f => bias,
            Some(f) => (bias + offset).max(f),
            None => bias + offset,
        };
        let new = sum.clamp(D3D12_MIP_LOD_BIAS_MIN, D3D12_MIP_LOD_BIAS_MAX);
        if new == desc.MipLODBias {
            Verdict::Same
        } else {
            desc.MipLODBias = new;
            Verdict::Changed
        }
    };
    (desc, verdict)
}

/// Bucket edges of the title's own biases (upper bounds, the last open).
const EDGES: [f32; 6] = [-1.0, -0.5, -0.01, 0.01, 0.5, 1.0];
const LABELS: [&str; 7] = ["<-1", "-1..-0.5", "-0.5..0", "0", "0..0.5", "0.5..1", ">1"];

#[derive(Default)]
struct Stats {
    first: Option<Instant>,
    announced: bool,
    summarised: bool,
    total: u64,
    buckets: [u64; 7],
    changed: u64,
    same: u64,
    kept: [u64; 4],
}

impl Stats {
    fn add(&mut self, own: f32, verdict: Verdict) {
        self.total += 1;
        let own = if own.is_nan() { 0.0 } else { own };
        self.buckets[EDGES.iter().position(|&e| own < e).unwrap_or(EDGES.len())] += 1;
        match verdict {
            Verdict::Changed => self.changed += 1,
            Verdict::Same => self.same += 1,
            Verdict::Comparison => self.kept[0] += 1,
            Verdict::Reduction => self.kept[1] += 1,
            Verdict::FlatLod => self.kept[2] += 1,
            Verdict::Point => self.kept[3] += 1,
        }
    }

    fn summary(&self) -> String {
        let hist = LABELS
            .iter()
            .zip(self.buckets)
            .map(|(l, n)| format!("{l}: {n}"))
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "BOGDY_MIP_BIAS: {} samplers; the title's own biases {hist}; changed {}, unchanged by the sum {}, kept: comparison {}, min/max {}, flat LOD range {}, point {}; static samplers so far {} ({} changed)",
            self.total,
            self.changed,
            self.same,
            self.kept[0],
            self.kept[1],
            self.kept[2],
            self.kept[3],
            STATIC_SEEN.load(Relaxed),
            STATIC_CHANGED.load(Relaxed)
        )
    }
}

fn stats() -> &'static Mutex<Stats> {
    static STATS: OnceLock<Mutex<Stats>> = OnceLock::new();
    STATS.get_or_init(Mutex::default)
}

/// What [`adjust`] makes of `desc` for a mode, a render/display ratio and the
/// clean-up, without counting: the description and, unless the mode is off,
/// the verdict. `sanitize` false is the V2.6 code exactly.
fn transform(
    mut desc: D3D12_SAMPLER_DESC,
    mode: Mode,
    ratio: Option<f32>,
    sanitize: bool,
) -> (D3D12_SAMPLER_DESC, Option<Verdict>) {
    if sanitize {
        desc.MipLODBias = sanitize_bias(desc.MipLODBias);
    }
    if mode == Mode::Off {
        return (desc, None);
    }
    let floor = match mode {
        Mode::Auto | Mode::AutoSoft => fsr_target(ratio),
        Mode::Off | Mode::Offset(_) => None,
    };
    let (out, verdict) = apply_with(desc, offset(mode, ratio), floor);
    (out, Some(verdict))
}

pub(crate) fn adjust_console(words: &[u32; 27]) -> D3D12_SAMPLER_DESC {
    adjust(crate::sampler::console(words))
}

/// The sampler the title made, with the switch's offset on its bias. Off (the
/// default): `desc` as it came (its bias cleaned when [`sanitizing`]).
pub(crate) fn adjust(desc: D3D12_SAMPLER_DESC) -> D3D12_SAMPLER_DESC {
    let mode = mode();
    let ratio = if mode == Mode::Off { None } else { ratio_now() };
    let (out, verdict) = transform(desc, mode, ratio, sanitizing());
    let Some(verdict) = verdict else {
        return out;
    };
    let own = desc.MipLODBias;
    if SUMMARISED.load(Relaxed) {
        return out;
    }
    let mut stats = stats().lock().unwrap_or_else(|e| e.into_inner());
    let first = *stats.first.get_or_insert_with(Instant::now);
    if !stats.announced {
        stats.announced = true;
        tracing::info!(
            "BOGDY_MIP_BIAS: {}; offset now {:+.3}, floor {} (render/display {})",
            describe(mode),
            offset(mode, ratio),
            fsr_target(ratio).filter(|_| matches!(mode, Mode::Auto | Mode::AutoSoft)).map_or("none".to_string(), |f| format!("{f:+.3}")),
            match (ratio, render_ratio()) {
                (None, _) => "n/a, upscaler off".to_string(),
                (Some(r), Some(_)) => format!("{r:.3}, the upscaler's"),
                (Some(r), None) => format!("{r:.3}, asked by the settings before the upscaler's first reset"),
            }
        );
    }
    stats.add(own, verdict);
    if !stats.summarised && (stats.total >= SUMMARY_SAMPLERS || first.elapsed() >= SUMMARY_AFTER) {
        stats.summarised = true;
        SUMMARISED.store(true, Relaxed);
        tracing::info!("{}", stats.summary());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn desc(words: impl FnOnce(&mut [u32; 27])) -> D3D12_SAMPLER_DESC {
        let mut w = [0u32; 27];
        w[1] = 1; // bilinear
        w[2] = 1;
        w[3] = 2; // linear mips
        w[10] = 1000.0f32.to_bits();
        words(&mut w);
        crate::sampler::console(&w)
    }

    #[test]
    fn the_switch_parses() {
        assert_eq!(parse(""), Mode::Off);
        assert_eq!(parse("nonsense"), Mode::Off);
        assert_eq!(parse("NaN"), Mode::Off);
        assert_eq!(parse("inf"), Mode::Off);
        assert_eq!(parse(" auto "), Mode::Auto);
        assert_eq!(parse("AUTO-SOFT"), Mode::AutoSoft);
        assert_eq!(parse("-1.5"), Mode::Offset(-1.5));
        assert_eq!(parse("0.5"), Mode::Offset(0.5));
        assert_eq!(parse("-99"), Mode::Offset(-MAX_OFFSET));
    }

    #[test]
    fn the_offsets_follow_the_guide() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-3;
        let r = |render: f32, display: f32| Some(render / display);
        assert!(close(offset(Mode::Auto, r(720.0, 1080.0)), -1.585));
        assert!(close(offset(Mode::Auto, r(720.0, 1440.0)), -2.0));
        assert!(close(offset(Mode::Auto, r(720.0, 2160.0)), -2.585));
        assert!(close(offset(Mode::AutoSoft, r(720.0, 1080.0)), -0.585));
        assert!(close(offset(Mode::AutoSoft, r(720.0, 1440.0)), -1.0));
        assert!(close(offset(Mode::AutoSoft, r(720.0, 2160.0)), -1.585));
        // Without upscaler, or an unusable ratio: nothing.
        for ratio in [None, Some(0.0), Some(-1.0), Some(f32::NAN), Some(f32::INFINITY)] {
            assert_eq!(offset(Mode::Auto, ratio), 0.0, "{ratio:?}");
            assert_eq!(offset(Mode::AutoSoft, ratio), 0.0, "{ratio:?}");
        }
        assert_eq!(offset(Mode::Offset(0.5), None), 0.5);
        assert_eq!(offset(Mode::Offset(f32::NAN), None), 0.0);
        assert_eq!(offset(Mode::Off, r(720.0, 1080.0)), 0.0);
    }

    #[test]
    fn the_offset_adds_to_the_titles_bias_and_clamps() {
        let own = desc(|w| w[11] = (-0.5f32).to_bits());
        let (d, v) = apply(own, -1.5);
        assert_eq!((d.MipLODBias, v), (-2.0, Verdict::Changed));
        // Everything else is as it was.
        let mut back = d;
        back.MipLODBias = own.MipLODBias;
        assert_eq!(format!("{back:?}"), format!("{own:?}"));
        let (d, _) = apply(own, -100.0);
        assert_eq!(d.MipLODBias, D3D12_MIP_LOD_BIAS_MIN);
        let (d, _) = apply(own, 100.0);
        assert_eq!(d.MipLODBias, D3D12_MIP_LOD_BIAS_MAX);
        let (d, v) = apply(own, 0.0);
        assert_eq!((d.MipLODBias, v), (-0.5, Verdict::Same));
        // A bias already at the end the offset pushes towards stays.
        let at_min = desc(|w| w[11] = (-16.0f32).to_bits());
        assert_eq!(apply(at_min, -1.0).1, Verdict::Same);
    }

    fn with_bias(bias: f32) -> D3D12_SAMPLER_DESC {
        // The host-layout path hands the title's description over as is (the
        // console path already cleans its bias), so the bias is set directly.
        let mut d = desc(|_| {});
        d.MipLODBias = bias;
        d
    }

    #[test]
    fn the_revert_switch_parses() {
        assert!(sanitize_asked(None));
        assert!(sanitize_asked(Some("")));
        assert!(sanitize_asked(Some("1")));
        assert!(sanitize_asked(Some("on")));
        assert!(!sanitize_asked(Some("0")));
        assert!(!sanitize_asked(Some(" 0 ")));
    }

    #[test]
    fn a_finite_bias_in_range_is_kept_bit_for_bit() {
        for bias in [0.0f32, -0.0, 0.75, -0.5, -1.585, 15.99, -16.0, f32::MIN_POSITIVE, -f32::MIN_POSITIVE, 1e-40] {
            assert_eq!(sanitize_bias(bias).to_bits(), bias.to_bits(), "{bias}");
            // The whole path, with the switch off and with an offset of 0.
            for mode in [Mode::Off, Mode::Offset(0.0)] {
                let (d, _) = transform(with_bias(bias), mode, None, true);
                assert_eq!(d.MipLODBias.to_bits(), bias.to_bits(), "{bias} {mode:?}");
                let (old, _) = transform(with_bias(bias), mode, None, false);
                assert_eq!(format!("{d:?}"), format!("{old:?}"), "{bias} {mode:?}");
            }
        }
        // Every value of a sweep of bit patterns in the range.
        let mut bits = 0x3f00_0000u32;
        for _ in 0..10_000 {
            bits = bits.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let v = f32::from_bits(bits);
            if v.is_finite() && (D3D12_MIP_LOD_BIAS_MIN..=D3D12_MIP_LOD_BIAS_MAX).contains(&v) {
                assert_eq!(sanitize_bias(v).to_bits(), bits);
            }
        }
    }

    /// A NaN or infinite bias never reaches `CreateSampler` with the clean-up
    /// on, not even with the switch off or an offset of 0 (D-1, D-4); finite
    /// values out of D3D12's range are clamped to it.
    #[test]
    fn a_non_finite_or_out_of_range_bias_is_cleaned() {
        for bad in [f32::NAN, -f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(sanitize_bias(bad).to_bits(), 0.0f32.to_bits(), "{bad}");
            for mode in [Mode::Off, Mode::Offset(0.0), Mode::Offset(-1.0), Mode::Offset(0.5)] {
                let (d, _) = transform(with_bias(bad), mode, None, true);
                assert!(d.MipLODBias.is_finite(), "{bad} {mode:?}: {}", d.MipLODBias);
            }
            // With an offset the clean value is the base: 0 + offset.
            assert_eq!(transform(with_bias(bad), Mode::Offset(-1.0), None, true).0.MipLODBias, -1.0);
        }
        assert_eq!(sanitize_bias(-32.0), D3D12_MIP_LOD_BIAS_MIN);
        assert_eq!(sanitize_bias(-16.5), D3D12_MIP_LOD_BIAS_MIN);
        assert_eq!(sanitize_bias(31.99), D3D12_MIP_LOD_BIAS_MAX);
        assert_eq!(sanitize_bias(16.0), D3D12_MIP_LOD_BIAS_MAX);
        assert_eq!(transform(with_bias(-20.0), Mode::Off, None, true).0.MipLODBias, D3D12_MIP_LOD_BIAS_MIN);
        // Everything but the bias is as it came.
        let (mut d, _) = transform(with_bias(f32::NAN), Mode::Off, None, true);
        d.MipLODBias = 0.25;
        assert_eq!(format!("{d:?}"), format!("{:?}", with_bias(0.25)));
    }

    /// `BOGDY_MIP_BIAS_SANITIZE=0` restores the V2.6 behaviour exactly.
    #[test]
    fn reverted_the_bias_goes_through_as_before() {
        let nan = with_bias(f32::NAN);
        let (d, v) = transform(nan, Mode::Off, None, false);
        assert_eq!((d.MipLODBias.to_bits(), v), (f32::NAN.to_bits(), None));
        let (d, v) = transform(nan, Mode::Offset(0.0), None, false);
        assert!(d.MipLODBias.is_nan());
        assert_eq!(v, Some(Verdict::Same));
        let (d, _) = transform(with_bias(-20.0), Mode::Off, None, false);
        assert_eq!(d.MipLODBias, -20.0);
        // The old offset path: NaN to 0 plus the offset, infinities clamped by the sum.
        assert_eq!(transform(nan, Mode::Offset(-1.0), None, false).0.MipLODBias, -1.0);
        assert_eq!(transform(with_bias(f32::INFINITY), Mode::Offset(-1.0), None, false).0.MipLODBias, D3D12_MIP_LOD_BIAS_MAX);
        // Static samplers: off the AMD path (as in tests) the bias is the shader's.
        if !bogdy_shader::emit::host_is_amd() {
            assert_eq!(static_bias(-20.0), -20.0);
            assert!(static_bias(f32::NAN).is_nan());
        }
    }

    #[test]
    fn secondary_bias_stacks_with_one_host_offset_and_survives_exclusions() {
        let sampler = |compare| desc(|w| {
            w[11] = (-0.25f32).to_bits();
            w[12] = (-1.5f32).to_bits();
            w[16] = compare;
        });
        for (mode, expected) in [(Mode::Off, -1.75), (Mode::Offset(0.5), -1.25), (Mode::Auto, -3.75)] {
            let extra = offset(mode, Some(0.5));
            assert_eq!(apply(sampler(1), extra).0.MipLODBias, expected);
            let (kept, why) = apply(sampler(4), extra);
            assert_eq!((kept.MipLODBias, why), (-1.75, Verdict::Comparison));
        }
    }

    #[test]
    fn the_kinds_kept_keep_the_titles_bias() {
        let bias = 0.25f32.to_bits();
        let kept = |d: D3D12_SAMPLER_DESC, why: Verdict| {
            let (out, v) = apply(d, -2.0);
            assert_eq!(v, why);
            assert_eq!(out.MipLODBias, 0.25);
        };
        kept(desc(|w| (w[11], w[16]) = (bias, 4)), Verdict::Comparison);
        kept(desc(|w| (w[11], w[5]) = (bias, 1)), Verdict::Reduction);
        kept(desc(|w| (w[11], w[5]) = (bias, 2)), Verdict::Reduction);
        kept(desc(|w| (w[11], w[3]) = (bias, 0)), Verdict::FlatLod);
        kept(desc(|w| (w[11], w[9], w[10]) = (bias, 3.0f32.to_bits(), 3.0f32.to_bits())), Verdict::FlatLod);
        kept(desc(|w| (w[11], w[1], w[2]) = (bias, 0, 0)), Verdict::Point);
        // Point magnification alone, or anisotropic, are biased.
        assert_eq!(apply(desc(|w| (w[11], w[1], w[2]) = (bias, 0, 1)), -2.0).1, Verdict::Changed);
        assert_eq!(apply(desc(|w| (w[11], w[1], w[2], w[13]) = (bias, 3, 3, 8)), -2.0).1, Verdict::Changed);
    }

    /// Off hands the description back as it came (the cleaned bias aside).
    #[test]
    fn off_leaves_the_descriptor_alone() {
        for d in [
            desc(|w| w[11] = (-0.75f32).to_bits()),
            desc(|w| w[16] = 4),
            desc(|w| w[3] = 0),
        ] {
            for ratio in [None, Some(0.77)] {
                let (out, verdict) = transform(d, Mode::Off, ratio, false);
                assert_eq!((format!("{out:?}"), verdict), (format!("{d:?}"), None));
            }
        }
    }

    /// V3.0: unset or empty is auto-soft; `off` turns it off.
    #[test]
    fn should_default_to_auto_soft_when_unset() {
        assert_eq!(mode_of(None), Mode::AutoSoft);
        assert_eq!(mode_of(Some("")), Mode::AutoSoft);
        assert_eq!(mode_of(Some("  ")), Mode::AutoSoft);
        assert_eq!(mode_of(Some("off")), Mode::Off);
        assert_eq!(mode_of(Some(" OFF ")), Mode::Off);
        assert_eq!(mode_of(Some("auto")), Mode::Auto);
        assert_eq!(mode_of(Some("-0.5")), Mode::Offset(-0.5));
        assert_eq!(mode_of(Some("nonsense")), Mode::Off);
    }

    /// V3.0: the auto modes never push a sampler past FSR's manual
    /// (log2(ratio) - 1); the title's own -1.379 at 0.769 (the V2.8 test's
    /// log) stays as it is; an unbiased material sampler gets the soft offset.
    #[test]
    fn should_never_push_past_the_fsr_manual_with_the_auto_modes() {
        let ratio = Some(1968.0 / 2560.0);
        let target = fsr_target(ratio).unwrap();
        assert!((target - -1.379).abs() < 1e-3, "{target}");
        let close = |a: f32, b: f32| (a - b).abs() < 1e-3;
        // The title's FSR-biased sampler: kept, in both auto modes.
        for mode in [Mode::AutoSoft, Mode::Auto] {
            let (d, v) = transform(with_bias(target), mode, ratio, true);
            assert_eq!((d.MipLODBias, v), (target, Some(Verdict::Same)), "{mode:?}");
            let (d, v) = transform(with_bias(-2.0), mode, ratio, true);
            assert_eq!((d.MipLODBias, v), (-2.0, Some(Verdict::Same)), "{mode:?}: sharper already");
        }
        // An unbiased one: auto-soft adds log2(ratio); auto goes to the manual's value.
        let (d, v) = transform(with_bias(0.0), Mode::AutoSoft, ratio, true);
        assert!(close(d.MipLODBias, -0.379) && v == Some(Verdict::Changed), "{}", d.MipLODBias);
        let (d, _) = transform(with_bias(0.0), Mode::Auto, ratio, true);
        assert!(close(d.MipLODBias, target), "{}", d.MipLODBias);
        // Partway: auto-soft stops at the floor.
        let (d, _) = transform(with_bias(-1.2), Mode::AutoSoft, ratio, true);
        assert!(close(d.MipLODBias, target), "{}", d.MipLODBias);
        // No upscaler: nothing in either auto mode.
        for mode in [Mode::AutoSoft, Mode::Auto] {
            let (d, v) = transform(with_bias(0.0), mode, None, true);
            assert_eq!((d.MipLODBias, v), (0.0, Some(Verdict::Same)));
        }
        // A number is added as it is (an expert's choice).
        assert_eq!(transform(with_bias(target), Mode::Offset(-0.5), ratio, true).0.MipLODBias, target - 0.5);
    }

    #[test]
    fn should_read_the_static_offset_with_a_fixed_default() {
        assert_eq!(static_offset_of(None), STATIC_DEFAULT);
        assert_eq!(static_offset_of(Some(" ")), STATIC_DEFAULT);
        assert_eq!(static_offset_of(Some("off")), 0.0);
        assert_eq!(static_offset_of(Some("0")), 0.0);
        assert_eq!(static_offset_of(Some("-0.25")), -0.25);
        assert_eq!(static_offset_of(Some("-9")), -2.0);
        assert_eq!(static_offset_of(Some("1")), 0.0, "never blurrier than the title");
        assert_eq!(static_offset_of(Some("NaN")), STATIC_DEFAULT);
        assert_eq!(static_offset_of(Some("garbage")), STATIC_DEFAULT);
        // Off leaves the manifest identity as V2.8's.
        assert!(static_identity_of(0.0).is_empty());
        assert_eq!(static_identity_of(-0.5), b"static mip bias -0.5000".to_vec());
        assert_ne!(static_identity_of(-0.5), static_identity_of(-0.25));
    }

    #[test]
    fn should_bias_only_the_static_samplers_that_take_one() {
        let s = |w: fn(&mut [u32; 27])| desc(w);
        // Trilinear wrap with bias 0: offset.
        assert_eq!(static_transform(s(|_| {}), -0.5, true), (-0.5, true));
        // Off: the bias as before, bit for bit.
        assert_eq!(static_transform(s(|_| {}), 0.0, true), (0.0, false));
        // The title's sharpened one, comparison, flat LOD and point stay.
        assert_eq!(static_transform(s(|w| w[11] = (-1.0f32).to_bits()), -0.5, true), (-1.0, false));
        assert_eq!(static_transform(s(|w| w[16] = 4), -0.5, true).1, false);
        assert_eq!(static_transform(s(|w| w[3] = 0), -0.5, true).1, false);
        assert_eq!(static_transform(s(|w| (w[1], w[2]) = (0, 0)), -0.5, true).1, false);
        // A NaN bias with the clean-up: 0 plus the offset; without it, left alone.
        let mut nan = s(|_| {});
        nan.MipLODBias = f32::NAN;
        assert_eq!(static_transform(nan, -0.5, true), (-0.5, true));
        assert!(static_transform(nan, -0.5, false).0.is_nan());
    }

    #[test]
    fn the_histogram_buckets_the_titles_biases() {
        let mut s = Stats::default();
        for (own, v) in [
            (-2.0, Verdict::Changed),
            (-1.0, Verdict::Changed),
            (0.0, Verdict::Same),
            (0.0, Verdict::Point),
            (0.4, Verdict::Comparison),
            (7.0, Verdict::Reduction),
            (f32::NAN, Verdict::FlatLod),
        ] {
            s.add(own, v);
        }
        assert_eq!(s.buckets, [1, 1, 0, 3, 1, 0, 1]);
        assert_eq!((s.total, s.changed, s.same, s.kept), (7, 2, 1, [1, 1, 1, 1]));
        assert!(s.summary().contains("7 samplers"));
    }

    #[test]
    fn set_scale_updates_and_clears_render_ratio() {
        set_scale(Some(0.6667));
        assert_eq!(render_ratio(), Some(0.6667));
        set_scale(Some(0.0));
        assert_eq!(render_ratio(), None);
        set_scale(Some(-0.5));
        assert_eq!(render_ratio(), None);
        set_scale(Some(f32::NAN));
        assert_eq!(render_ratio(), None);
        set_scale(Some(0.5));
        assert_eq!(render_ratio(), Some(0.5));
        set_scale(None);
        assert_eq!(render_ratio(), None);
    }
}
