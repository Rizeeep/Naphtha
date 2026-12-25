//! Samplers as the host describes them, from the console's sampler
//! description (`CreateSamplerX`), which names the hardware's sampler
//! fields. (Immediate samplers in shader code come decoded with the
//! translation.)

use windows::Win32::Graphics::Direct3D12::*;

/// The fields both forms share.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Fields {
    /// Point 0, bilinear 1, anisotropic point 2, anisotropic bilinear 3.
    mag: u32,
    min: u32,
    /// None 0, point 1, linear 2.
    mip: u32,
    /// Plain 0, minimum 1, maximum 2.
    mode: u32,
    /// Host address modes.
    address: [u32; 3],
    anisotropy: u32,
    /// Host comparison function.
    compare: u32,
    min_lod: f32,
    max_lod: f32,
    bias: f32,
    border: [f32; 4],
}

impl Fields {
    fn host(&self) -> D3D12_SAMPLER_DESC {
        let linear = |f: u32| u32::from(f == 1 || f == 3);
        let aniso = self.mag >= 2 || self.min >= 2;
        // The console compares when the instruction says so, with the
        // sampler's function; the host needs a comparison sampler for that.
        // A sampler given a real test (less ... greater-or-equal) is one;
        // never, always and none are plain samplers.
        const LESS: u32 = 2;
        const GREATER_EQUAL: u32 = 7;
        let compares = (LESS..=GREATER_EQUAL).contains(&self.compare);
        let reduction = match self.mode {
            1 => 2,
            2 => 3,
            _ => u32::from(compares),
        };
        let filter = if aniso {
            0x55
        } else {
            linear(self.min) << 4 | linear(self.mag) << 2 | u32::from(self.mip == 2)
        };
        D3D12_SAMPLER_DESC {
            Filter: D3D12_FILTER((reduction << 7 | filter) as i32),
            AddressU: D3D12_TEXTURE_ADDRESS_MODE(self.address[0] as i32),
            AddressV: D3D12_TEXTURE_ADDRESS_MODE(self.address[1] as i32),
            AddressW: D3D12_TEXTURE_ADDRESS_MODE(self.address[2] as i32),
            // upstream 94e3ef8: leave BOGDY_MIP_BIAS to the shared host policy.
            MipLODBias: self.bias,
            MaxAnisotropy: if aniso {
                raised_anisotropy(reduction << 7 | filter, self.anisotropy).clamp(1, 16)
            } else {
                1
            },
            ComparisonFunc: D3D12_COMPARISON_FUNC(self.compare.max(1) as i32),
            BorderColor: self.border,
            MinLOD: self.min_lod,
            // Without a mip filter the console samples mip 0 only.
            MaxLOD: if self.mip == 0 {
                self.min_lod
            } else {
                self.max_lod
            },
        }
    }
}

/// `BOGDY_ANISOTROPY` (or the settings file's `anisotropy`): a sampler
/// descriptor the title made anisotropic and plain (not comparison, minimum
/// or maximum) filters with at least N (2 to 16). Unset, `title`, `off`, `0`
/// or another value: the title's own. Read once, at the first sampler made.
pub(crate) fn raised_anisotropy(filter: u32, anisotropy: u32) -> u32 {
    raised(filter, anisotropy, anisotropy_at_least())
}

/// The least anisotropy `BOGDY_ANISOTROPY` (or the settings file's
/// `anisotropy`) asks for, 0 for the title's own. Read once.
pub(crate) fn anisotropy_at_least() -> u32 {
    static AT_LEAST: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *AT_LEAST.get_or_init(|| {
        let at_least = anisotropy_asked(bogdy_core::switches::var("BOGDY_ANISOTROPY").as_deref());
        tracing::info!(at_least, "samplers: anisotropic samplers filter with at least this (0: the title's own; BOGDY_ANISOTROPY)");
        at_least
    })
}

/// A sampler the title made in the host's layout (its own `CreateSampler`,
/// not the console's description), with [`raised_anisotropy`]'s rule: only
/// plain anisotropic filters (0x55, 0x54: no comparison, minimum or maximum)
/// get at least the anisotropy asked for; every other field is the title's.
/// The console's descriptions already go through the rule
/// ([`console`]). The caller limits it to AMD cards. A descriptor, not part
/// of any pipeline: nothing prepared changes.
pub(crate) fn raise_host(desc: D3D12_SAMPLER_DESC) -> D3D12_SAMPLER_DESC {
    sanitized(raise_host_with(desc, anisotropy_at_least()))
}

/// V2.8 `BOGDY_SAMPLER_SANITIZE` (on by default on an AMD card, `0` = V2.7;
/// the idea of larp #6531): a sampler field the driver is given out of its
/// range (a NaN level, a maximum level under the minimum, an address mode or
/// comparison function D3D12 does not have, a NaN border) is undefined
/// behaviour; each such field is put in range. Valid descriptions come out
/// bit for bit as they went in, so nothing a title meant changes. Read once.
fn sanitize_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let value = bogdy_core::switches::var("BOGDY_SAMPLER_SANITIZE");
        let off = value
            .as_deref()
            .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"));
        crate::vendor::is_amd() && !off
    })
}

/// Samplers whose description [`sanitized`] changed (said once, at the first).
static SANITIZED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// `desc` with [`sanitize_on`]'s rule applied where it is on.
fn sanitized(desc: D3D12_SAMPLER_DESC) -> D3D12_SAMPLER_DESC {
    if !sanitize_on() {
        return desc;
    }
    let (fixed, changed) = sanitize_fields(desc);
    if changed && SANITIZED.fetch_add(1, std::sync::atomic::Ordering::Relaxed) == 0 {
        tracing::info!(
            "samplers: a sampler description had a field out of its range (NaN level, maximum under minimum, unknown \
             address mode or comparison, NaN border), put in range (BOGDY_SAMPLER_SANITIZE; said once)"
        );
    }
    fixed
}

/// [`sanitized`]'s rule: the description in range, and whether any field changed.
fn sanitize_fields(mut desc: D3D12_SAMPLER_DESC) -> (D3D12_SAMPLER_DESC, bool) {
    let before = desc;
    if !desc.MinLOD.is_finite() {
        desc.MinLOD = if desc.MinLOD == f32::INFINITY { D3D12_FLOAT32_MAX } else { 0.0 };
    }
    if desc.MaxLOD.is_nan() {
        desc.MaxLOD = D3D12_FLOAT32_MAX;
    }
    if desc.MaxLOD < desc.MinLOD {
        desc.MaxLOD = desc.MinLOD;
    }
    if !desc.MipLODBias.is_finite() {
        desc.MipLODBias = 0.0;
    }
    desc.MipLODBias = desc.MipLODBias.clamp(D3D12_MIP_LOD_BIAS_MIN, D3D12_MIP_LOD_BIAS_MAX);
    for mode in [&mut desc.AddressU, &mut desc.AddressV, &mut desc.AddressW] {
        // WRAP 1 .. MIRROR_ONCE 5.
        if !(1..=5).contains(&mode.0) {
            *mode = D3D12_TEXTURE_ADDRESS_MODE_CLAMP;
        }
    }
    // NONE 0 (newer runtimes), NEVER 1 .. ALWAYS 8.
    if !(0..=8).contains(&desc.ComparisonFunc.0) {
        desc.ComparisonFunc = D3D12_COMPARISON_FUNC_NEVER;
    }
    for c in &mut desc.BorderColor {
        if c.is_nan() {
            *c = 0.0;
        }
    }
    if desc.MaxAnisotropy > 16 {
        desc.MaxAnisotropy = 16;
    }
    let changed = before.MinLOD.to_bits() != desc.MinLOD.to_bits()
        || before.MaxLOD.to_bits() != desc.MaxLOD.to_bits()
        || before.MipLODBias.to_bits() != desc.MipLODBias.to_bits()
        || before.AddressU != desc.AddressU
        || before.AddressV != desc.AddressV
        || before.AddressW != desc.AddressW
        || before.ComparisonFunc != desc.ComparisonFunc
        || before.MaxAnisotropy != desc.MaxAnisotropy
        || before.BorderColor.iter().zip(desc.BorderColor).any(|(a, b)| a.to_bits() != b.to_bits());
    (desc, changed)
}

fn raise_host_with(mut desc: D3D12_SAMPLER_DESC, at_least: u32) -> D3D12_SAMPLER_DESC {
    desc.MaxAnisotropy = raised(desc.Filter.0 as u32, desc.MaxAnisotropy, at_least);
    desc
}

/// `BOGDY_AMD_STATIC_ANISO` (opt-in, AMD only): what the pipelines' static
/// samplers get.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StaticAniso {
    /// Unset or another value: the title's static samplers as they are.
    Off,
    /// `1`/`on`/`true`/`yes`: plain anisotropic ones (0x55, 0x54) get at
    /// least the asked anisotropy.
    Anisotropic,
    /// `wrap`: also plain trilinear ones (0x15) wrapping in U and V become
    /// anisotropic with the asked anisotropy.
    Wrap,
    /// `wrap+clamp`: as `wrap`, also those clamping (or mixing wrap and
    /// clamp) in U and V.
    WrapClamp,
}

impl StaticAniso {
    fn name(self) -> &'static str {
        match self {
            StaticAniso::Off => "off",
            StaticAniso::Anisotropic => "anisotropic",
            StaticAniso::Wrap => "wrap",
            StaticAniso::WrapClamp => "wrap+clamp",
        }
    }
}

fn static_aniso_asked(text: Option<&str>) -> StaticAniso {
    let text = text.map(|t| t.trim().to_ascii_lowercase()).unwrap_or_default();
    match text.as_str() {
        "1" | "on" | "true" | "yes" => StaticAniso::Anisotropic,
        "wrap" => StaticAniso::Wrap,
        "wrap+clamp" | "wrap,clamp" | "wrapclamp" => StaticAniso::WrapClamp,
        _ => StaticAniso::Off,
    }
}

/// [`StaticAniso`] for this run: always `Off` on a card that is not AMD's,
/// whatever the variable says. Read once (the AMD check is not kept: the
/// card is known before the first pipeline).
pub(crate) fn static_aniso() -> StaticAniso {
    static ASKED: std::sync::OnceLock<StaticAniso> = std::sync::OnceLock::new();
    let asked = *ASKED.get_or_init(|| {
        let asked = static_aniso_asked(bogdy_core::switches::var("BOGDY_AMD_STATIC_ANISO").as_deref());
        if asked != StaticAniso::Off {
            tracing::info!(
                mode = asked.name(),
                at_least = anisotropy_at_least(),
                amd = bogdy_shader::emit::host_is_amd(),
                "samplers: static samplers of the pipelines raised (BOGDY_AMD_STATIC_ANISO; AMD only; 0 at_least: nothing changes)"
            );
        }
        asked
    });
    if bogdy_shader::emit::host_is_amd() { asked } else { StaticAniso::Off }
}

/// Whether the program `hash` keeps its static samplers as they are
/// (`BOGDY_AMD_STATIC_ANISO_SKIP`: hashes split by commas or spaces).
pub(crate) fn static_aniso_skipped(hash: &str) -> bool {
    static SKIP: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    let skip = SKIP.get_or_init(|| hashes_in(bogdy_core::switches::var("BOGDY_AMD_STATIC_ANISO_SKIP").as_deref()));
    !skip.is_empty() && skip.iter().any(|h| h.eq_ignore_ascii_case(hash.trim()))
}

fn hashes_in(text: Option<&str>) -> Vec<String> {
    text.unwrap_or("")
        .split([',', ' ', ';'])
        .map(|h| h.trim().trim_start_matches("0x").to_ascii_lowercase())
        .filter(|h| !h.is_empty())
        .collect()
}

/// What the pipelines' warm manifest takes from [`static_aniso`]: nothing
/// while it is off (the identity stays the one of every other run), else
/// the mode and the anisotropy given (which the settings file may set).
pub(crate) fn static_aniso_identity() -> Vec<u8> {
    let mode = static_aniso();
    if mode == StaticAniso::Off {
        return Vec::new();
    }
    let mut skip = hashes_in(bogdy_core::switches::var("BOGDY_AMD_STATIC_ANISO_SKIP").as_deref());
    skip.sort();
    format!("static aniso {} at least {} skip {}", mode.name(), anisotropy_at_least(), skip.join(",")).into_bytes()
}

/// A static sampler's filter and anisotropy under `mode` with `at_least`
/// asked (0: none, nothing changes). One with a bias of -1 or lower (the
/// title's sharpened one) and every comparison, minimum or maximum filter
/// stay as they are. `address` is U, V, W in D3D12 terms (1 wrap, 3 clamp).
pub(crate) fn static_raised(
    mode: StaticAniso,
    at_least: u32,
    filter: u32,
    address: [u32; 3],
    anisotropy: u32,
    bias: f32,
) -> (u32, u32) {
    const WRAP: u32 = 1;
    const CLAMP: u32 = 3;
    const TRILINEAR: u32 = 0x15;
    const ANISOTROPIC: u32 = 0x55;
    let unchanged = (filter, anisotropy);
    if mode == StaticAniso::Off || at_least == 0 || !bias.is_finite() || bias <= -1.0 {
        return unchanged;
    }
    if [0x55, 0x54].contains(&filter) {
        return (filter, raised(filter, anisotropy, at_least));
    }
    let uv = [address[0], address[1]];
    let takes = match mode {
        StaticAniso::Wrap => uv.iter().all(|&a| a == WRAP),
        StaticAniso::WrapClamp => uv.iter().all(|&a| a == WRAP || a == CLAMP),
        StaticAniso::Off | StaticAniso::Anisotropic => false,
    };
    if filter == TRILINEAR && takes {
        return (ANISOTROPIC, at_least.clamp(1, 16));
    }
    unchanged
}

/// The least anisotropy a switch's text asks for (0: the title's own).
fn anisotropy_asked(text: Option<&str>) -> u32 {
    text.map_or("", str::trim)
        .trim_end_matches(['x', 'X'])
        .parse::<u32>()
        .ok()
        .filter(|n| (2..=16).contains(n))
        .unwrap_or(0)
}

/// [`raised_anisotropy`] for a given `at_least` (0: off).
fn raised(filter: u32, anisotropy: u32, at_least: u32) -> u32 {
    /// D3D12_FILTER_ANISOTROPIC and D3D12_FILTER_MIN_MAG_ANISOTROPIC_MIP_POINT, plain reduction.
    const PLAIN_ANISOTROPIC: [u32; 2] = [0x55, 0x54];
    if at_least == 0 || !PLAIN_ANISOTROPIC.contains(&filter) {
        return anisotropy;
    }
    anisotropy.max(at_least).min(16)
}

/// LOD_BIAS_SEC is a signed 1.4 field. Decode it before the optional
/// host-wide adjustment in mip_bias. Preserve a lone primary bias bitwise.
fn level_bias(primary: f32, secondary: f32) -> f32 {
    let finite = |v: f32| if v.is_finite() { v } else { 0.0 };
    let primary = finite(primary);
    let secondary = finite(secondary).clamp(-2.0, 31.0 / 16.0);
    let sum = if secondary == 0.0 { primary } else { primary + secondary };
    sum.clamp(D3D12_MIP_LOD_BIAS_MIN, D3D12_MIP_LOD_BIAS_MAX)
}

/// The console's sampler description (27 words): flags, magnification,
/// minification, mip and depth filters, filter mode, three address modes,
/// minimum and maximum LOD, LOD bias, secondary bias, anisotropy, its bias
/// and threshold, comparison, border color, then tuning words.
pub(crate) fn console(words: &[u32; 27]) -> D3D12_SAMPLER_DESC {
    let f = |i: usize| f32::from_bits(words[i]);
    let desc = Fields {
        mag: words[1],
        min: words[2],
        mip: words[3],
        mode: words[5],
        address: [words[6], words[7], words[8]],
        min_lod: f(9),
        max_lod: f(10),
        bias: level_bias(f(11), f(12)),
        anisotropy: words[13],
        compare: words[16],
        border: [f(17), f(18), f(19), f(20)],
    }
    .host();
    sanitized(desc)
}

#[cfg(test)]
mod tests {
    use super::console;
    use super::{StaticAniso, hashes_in, raise_host_with, static_aniso_asked, static_raised};
    use windows::Win32::Graphics::Direct3D12::*;

    fn host_sampler(filter: i32, anisotropy: u32) -> D3D12_SAMPLER_DESC {
        D3D12_SAMPLER_DESC {
            Filter: D3D12_FILTER(filter),
            AddressU: D3D12_TEXTURE_ADDRESS_MODE_WRAP,
            AddressV: D3D12_TEXTURE_ADDRESS_MODE_WRAP,
            AddressW: D3D12_TEXTURE_ADDRESS_MODE_WRAP,
            MipLODBias: -0.5,
            MaxAnisotropy: anisotropy,
            ComparisonFunc: D3D12_COMPARISON_FUNC_LESS_EQUAL,
            BorderColor: [0.0; 4],
            MinLOD: 0.0,
            MaxLOD: 12.0,
        }
    }

    /// V2.8 perf fix, micro-benchmark (`cargo test --release -p bogdy-gpu
    /// sanitize_cost -- --ignored --nocapture`): the cost of the sampler
    /// check per description made (it runs where a sampler is written, not
    /// per draw).
    #[test]
    #[ignore = "micro-benchmark"]
    fn sanitize_cost() {
        let descs: Vec<_> = (0..1024u32).map(|i| host_sampler(0x55, i % 17)).collect();
        let rounds = 2_000;
        let start = std::time::Instant::now();
        let mut changed = 0usize;
        for _ in 0..rounds {
            for d in &descs {
                changed += usize::from(super::sanitize_fields(std::hint::black_box(*d)).1);
            }
        }
        let ns = start.elapsed().as_nanos() as f64 / (rounds * descs.len()) as f64;
        println!("sampler sanitize: {ns:.2} ns per description ({changed} changed)");
        assert!(ns < 1_000.0);
    }

    #[test]
    fn should_leave_a_valid_sampler_bit_for_bit_and_put_every_bad_field_in_range() {
        let good = host_sampler(0x55, 8);
        let (same, changed) = super::sanitize_fields(good);
        assert!(!changed);
        assert_eq!(same.MaxLOD.to_bits(), good.MaxLOD.to_bits());
        assert_eq!(same.MipLODBias.to_bits(), good.MipLODBias.to_bits());
        // A point sampler's anisotropy 0 and a negative minimum level are valid: kept.
        let mut point = host_sampler(0, 0);
        point.MinLOD = -1.0;
        assert!(!super::sanitize_fields(point).1);
        let mut bad = host_sampler(0x15, 4);
        bad.MinLOD = f32::NAN;
        bad.MaxLOD = f32::NAN;
        bad.MipLODBias = f32::INFINITY;
        bad.AddressV = D3D12_TEXTURE_ADDRESS_MODE(9);
        bad.ComparisonFunc = D3D12_COMPARISON_FUNC(12);
        bad.BorderColor = [f32::NAN, 1.0, 0.0, 1.0];
        bad.MaxAnisotropy = 64;
        let (fixed, changed) = super::sanitize_fields(bad);
        assert!(changed);
        assert_eq!(fixed.MinLOD, 0.0);
        assert_eq!(fixed.MaxLOD, D3D12_FLOAT32_MAX);
        assert_eq!(fixed.MipLODBias, 0.0);
        assert_eq!(fixed.AddressV, D3D12_TEXTURE_ADDRESS_MODE_CLAMP);
        assert_eq!(fixed.AddressU, D3D12_TEXTURE_ADDRESS_MODE_WRAP);
        assert_eq!(fixed.ComparisonFunc, D3D12_COMPARISON_FUNC_NEVER);
        assert_eq!(fixed.BorderColor, [0.0, 1.0, 0.0, 1.0]);
        assert_eq!(fixed.MaxAnisotropy, 16);
        let mut crossed = host_sampler(0x15, 1);
        crossed.MinLOD = 5.0;
        crossed.MaxLOD = 2.0;
        assert_eq!(super::sanitize_fields(crossed).0.MaxLOD, 5.0);
    }

    #[test]
    fn should_raise_only_plain_anisotropic_host_samplers_when_asked() {
        for (filter, from, at_least, want) in [
            (0x55, 4, 16, 16),
            (0x54, 2, 16, 16),
            (0x55, 8, 4, 8),
            (0x55, 4, 0, 4),
            // Comparison, minimum and maximum anisotropic filters stay.
            (0xd5, 4, 16, 4),
            (0x155, 4, 16, 4),
            (0x1d5, 4, 16, 4),
            // Not anisotropic: the anisotropy is not used and stays.
            (0x15, 1, 16, 1),
            (0x14, 1, 16, 1),
        ] {
            let before = host_sampler(filter, from);
            let after = raise_host_with(before, at_least);
            assert_eq!(after.MaxAnisotropy, want, "filter {filter:#x}");
            let mut same = after;
            same.MaxAnisotropy = before.MaxAnisotropy;
            assert_eq!(same, before, "only the anisotropy changes");
        }
    }

    #[test]
    fn should_read_the_static_aniso_modes_when_given() {
        for (text, want) in [
            (None, StaticAniso::Off),
            (Some(""), StaticAniso::Off),
            (Some("0"), StaticAniso::Off),
            (Some("off"), StaticAniso::Off),
            (Some("1"), StaticAniso::Anisotropic),
            (Some(" ON "), StaticAniso::Anisotropic),
            (Some("yes"), StaticAniso::Anisotropic),
            (Some("wrap"), StaticAniso::Wrap),
            (Some("WRAP+CLAMP"), StaticAniso::WrapClamp),
            (Some("everything"), StaticAniso::Off),
        ] {
            assert_eq!(static_aniso_asked(text), want, "{text:?}");
        }
        assert_eq!(hashes_in(Some("0xA1B2, c3d4 ;e5")), ["a1b2", "c3d4", "e5"]);
        assert!(hashes_in(None).is_empty());
    }

    #[test]
    fn should_keep_static_samplers_when_off_or_nothing_asked() {
        for mode in [StaticAniso::Off, StaticAniso::Anisotropic, StaticAniso::Wrap, StaticAniso::WrapClamp] {
            assert_eq!(static_raised(mode, 0, 0x55, [1; 3], 4, 0.0), (0x55, 4));
            assert_eq!(static_raised(mode, 0, 0x15, [1; 3], 1, 0.0), (0x15, 1));
        }
        assert_eq!(static_raised(StaticAniso::Off, 16, 0x55, [1; 3], 4, 0.0), (0x55, 4));
        assert_eq!(static_raised(StaticAniso::Off, 16, 0x15, [1; 3], 1, 0.0), (0x15, 1));
    }

    #[test]
    fn should_raise_static_anisotropic_samplers_except_the_sharpened_one() {
        let m = StaticAniso::Anisotropic;
        assert_eq!(static_raised(m, 16, 0x55, [1; 3], 4, 0.0), (0x55, 16));
        assert_eq!(static_raised(m, 16, 0x55, [3; 3], 8, 0.0), (0x55, 16));
        assert_eq!(static_raised(m, 16, 0x54, [1; 3], 2, -0.5), (0x54, 16));
        // The title's entry with a -1.5 bias stays as it is.
        assert_eq!(static_raised(m, 16, 0x55, [1; 3], 2, -1.5), (0x55, 2));
        assert_eq!(static_raised(m, 16, 0x55, [1; 3], 2, -1.0), (0x55, 2));
        // `1` leaves trilinear ones alone.
        assert_eq!(static_raised(m, 16, 0x15, [1; 3], 1, 0.0), (0x15, 1));
    }

    #[test]
    fn should_make_trilinear_static_samplers_anisotropic_only_for_the_asked_addresses() {
        let (wrap, both) = (StaticAniso::Wrap, StaticAniso::WrapClamp);
        assert_eq!(static_raised(wrap, 16, 0x15, [1, 1, 3], 1, 0.0), (0x55, 16));
        assert_eq!(static_raised(wrap, 16, 0x15, [1, 1, 1], 1, -0.5), (0x55, 16));
        assert_eq!(static_raised(wrap, 16, 0x15, [3, 1, 1], 1, 0.0), (0x15, 1));
        assert_eq!(static_raised(both, 8, 0x15, [3, 1, 1], 1, 0.0), (0x55, 8));
        assert_eq!(static_raised(both, 16, 0x15, [3, 3, 3], 1, 0.0), (0x55, 16));
        // Border and mirror, comparison, bilinear and point stay.
        assert_eq!(static_raised(both, 16, 0x15, [4, 4, 3], 1, 0.0), (0x15, 1));
        assert_eq!(static_raised(both, 16, 0x15, [2, 2, 2], 1, 0.0), (0x15, 1));
        assert_eq!(static_raised(both, 16, 0x95, [3, 3, 3], 1, 0.0), (0x95, 1));
        assert_eq!(static_raised(both, 16, 0x14, [1, 1, 1], 1, 0.0), (0x14, 1));
        assert_eq!(static_raised(both, 16, 0x00, [1, 1, 1], 1, 0.0), (0x00, 1));
        assert_eq!(static_raised(both, 16, 0x115, [1, 1, 1], 1, 0.0), (0x115, 1));
    }

    #[test]
    fn console_combines_the_two_bias_words_before_host_policy() {
        let mut words = [0; 27];
        for (primary, secondary, expected) in [
            (0.0f32, -1.5f32, -1.5),
            (-0.25, -2.0, -2.25),
            (1.0, 3.0, 2.9375),
            (f32::NAN, -4.0, -2.0),
            (0.5, f32::INFINITY, 0.5),
            (15.0, 1.0, super::D3D12_MIP_LOD_BIAS_MAX),
            (-15.0, -2.0, super::D3D12_MIP_LOD_BIAS_MIN),
        ] {
            words[11] = primary.to_bits();
            words[12] = secondary.to_bits();
            assert_eq!(console(&words).MipLODBias, expected);
        }
    }

    #[test]
    fn console_passes_title_bias_to_the_shared_policy_unchanged() {
        let mut words = [0; 27];
        words[10] = 8.0f32.to_bits();
        for filters in [[1, 1, 2], [3, 3, 2], [0, 0, 1], [1, 1, 0]] {
            words[1..=3].copy_from_slice(&filters);
            for bias in [-1.5f32, -0.0, 0.5] {
                words[11] = bias.to_bits();
                assert_eq!(console(&words).MipLODBias.to_bits(), words[11]);
            }
        }
    }
}
