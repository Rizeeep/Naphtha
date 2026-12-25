//! VIctory Bogdy V2.7: what the host card can do, said once at the start, and
//! what a card that cannot run the layer lacks, said in plain words.
//!
//! Log and messages only: nothing here changes what the layer does on any
//! card. Every answer below is a `CheckFeatureSupport` (or DXGI) query that
//! reads; the layer's own checks and paths stay where they are
//! (`crate::host` `checked_device`, `crate::rt`, `crate::sparse`,
//! `crate::pipeline::host`).
//!
//! - [`report_at_start`]: a table of the capabilities the layer needs or uses,
//!   the gap between the card and the fixed table the title is told
//!   ([`super::OPTIONS`]), and one `notice:` line for each feature whose lack
//!   the layer works around without a word on screen (mesh shaders, ray
//!   tracing tier 1.1, tiled resources).
//! - [`mesh_pipeline_refused`] / [`session_end_notice`]: one notice at the
//!   first pipeline refused for want of mesh shaders, and their number when
//!   the run ends, instead of a line per pipeline.
//! - [`explain_device_failure`]: when no host device can be made, every
//!   hardware card is asked again what it lacks, for a message that names it
//!   and an exit code the start scripts tell apart ([`EXIT_CARD_LACKS_FEATURE`],
//!   [`EXIT_D3D12_FILES`], [`EXIT_NO_HARDWARE_CARD`]).

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, Once};

use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::core::Interface;

/// Exit code: the graphics card lacks something the layer requires (feature
/// level 12_0, Shader Model 6.6, enhanced barriers, `ID3D12Device10`,
/// `ID3D12GraphicsCommandList7`).
pub const EXIT_CARD_LACKS_FEATURE: i32 = 20;
/// Exit code: the Direct3D 12 files beside the program (`D3D12\D3D12Core.dll`,
/// the Agility SDK) are missing or do not match (0x887E0003).
pub const EXIT_D3D12_FILES: i32 = 21;
/// Exit code: no hardware graphics card can make a Direct3D 12 device (none
/// listed but the software renderer, or no driver).
pub const EXIT_NO_HARDWARE_CARD: i32 = 22;
/// Exit code (V2.7, AMD): the swap chain could not take the window's new size
/// or format (`ResizeBuffers` failed `BOGDY_SWAPCHAIN_RETRY_MAX` times in a row,
/// for 10 s or more); the run ends instead of showing a frozen picture. 23 is
/// `apps/bogdy`'s unknown build; 30 and 31 belong to the start scripts.
pub const EXIT_SWAPCHAIN_STUCK: i32 = 24;
/// Exit code (V2.8): the PC has no AMD graphics card; VIctory Bogdy is AMD
/// only (`crate::vendor::AMD_ONLY_TEXT`).
pub const EXIT_NOT_AMD: i32 = 25;

/// `DXGI_ERROR_UNSUPPORTED`, what `D3D12CreateDevice` returns below the asked level.
const UNSUPPORTED: u32 = 0x887A_0004;
/// `D3D12_ERROR_INVALID_REDIST`: the Agility SDK configuration is invalid.
const INVALID_REDIST: u32 = 0x887E_0003;

const MB: u64 = 1 << 20;

/// What the card answered; `None` where the query failed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Caps {
    pub name: String,
    pub vendor: u32,
    pub device: u32,
    /// The user-mode driver's version (`CheckInterfaceSupport(IDXGIDevice)`).
    pub driver: Option<u64>,
    /// `D3D_FEATURE_LEVEL` (0xc200 is 12_2).
    pub feature_level: Option<i32>,
    /// `D3D_SHADER_MODEL` (0x66 is 6.6).
    pub shader_model: Option<i32>,
    pub enhanced_barriers: Option<bool>,
    pub relaxed_format_casting: Option<bool>,
    pub device10: Option<bool>,
    /// `D3D12_MESH_SHADER_TIER` (0 none, 10 tier 1).
    pub mesh_tier: Option<i32>,
    /// `D3D12_SAMPLER_FEEDBACK_TIER` (0 none, 90, 100).
    pub sampler_feedback_tier: Option<i32>,
    /// `D3D12_RAYTRACING_TIER` (0 none, 10, 11).
    pub raytracing_tier: Option<i32>,
    pub vrs_tier: Option<i32>,
    pub tiled_tier: Option<i32>,
    pub binding_tier: Option<i32>,
    pub heap_tier: Option<i32>,
    pub conservative_tier: Option<i32>,
    pub rovs: Option<bool>,
    pub wave_lanes: Option<(u32, u32)>,
    pub gpu_upload_heaps: Option<bool>,
    pub uma: Option<bool>,
    pub cache_coherent_uma: Option<bool>,
    /// The adapter's own memory and system memory, bytes (`DXGI_ADAPTER_DESC1`).
    pub dedicated: u64,
    pub dedicated_system: u64,
    pub shared_system: u64,
    /// The budgets the system gives the process: card memory and shared memory.
    pub budget_local: Option<u64>,
    pub budget_shared: Option<u64>,
}

fn level_text(level: i32) -> String {
    format!("{}_{}", (level >> 12) & 0xF, (level >> 8) & 0xF)
}

fn model_text(model: i32) -> String {
    format!("{}.{}", (model >> 4) & 0xF, model & 0xF)
}

/// A tier written as D3D12 names it (tiers of 10 and 11 are 1.0 and 1.1).
fn tenths_text(tier: i32) -> String {
    if tier == 0 {
        "none".to_owned()
    } else {
        format!("{}.{}", tier / 10, tier % 10)
    }
}

/// The mesh shader tier (10 is tier 1).
fn mesh_text(tier: i32) -> String {
    if tier == 0 {
        "none".to_owned()
    } else {
        (tier / 10).to_string()
    }
}

/// The sampler feedback tier (90 is 0.9, 100 is 1.0).
fn feedback_text(tier: i32) -> String {
    if tier == 0 {
        "none".to_owned()
    } else {
        format!("{}.{}", tier / 100, tier % 100 / 10)
    }
}

fn tier_text(tier: i32) -> String {
    if tier == 0 {
        "none".to_owned()
    } else {
        tier.to_string()
    }
}

fn yes(b: bool) -> &'static str {
    if b { "yes" } else { "no" }
}

fn or_unknown<T>(value: Option<T>, text: impl FnOnce(T) -> String) -> String {
    value.map_or_else(|| "unknown".to_owned(), text)
}

fn driver_text(v: u64) -> String {
    format!(
        "{}.{}.{}.{}",
        v >> 48,
        (v >> 32) & 0xFFFF,
        (v >> 16) & 0xFFFF,
        v & 0xFFFF
    )
}

/// How a row stands against what the layer does with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stand {
    /// Required and there.
    Ok,
    /// Required and missing (no host device: never seen in a running game).
    Missing,
    /// Used where there; without it the layer takes another path or leaves
    /// something out.
    Optional(bool),
    /// Only said.
    Info,
}

impl Stand {
    fn text(self) -> &'static str {
        match self {
            Stand::Ok => "ok",
            Stand::Missing => "MISSING",
            Stand::Optional(true) => "used",
            Stand::Optional(false) => "LACKING",
            Stand::Info => "-",
        }
    }
}

fn required(there: Option<bool>) -> Stand {
    if there == Some(true) {
        Stand::Ok
    } else {
        Stand::Missing
    }
}

fn optional(there: Option<bool>) -> Stand {
    Stand::Optional(there == Some(true))
}

/// The capability table's lines, each led by `host capabilities:`.
pub fn table_lines(c: &Caps) -> Vec<String> {
    let rows: Vec<(&str, String, Stand, &str)> = vec![
        (
            "feature level (max)",
            or_unknown(c.feature_level, level_text),
            required(c.feature_level.map(|l| l >= D3D_FEATURE_LEVEL_12_0.0)),
            "12_0 required; the title is told 12_2",
        ),
        (
            "shader model (max)",
            or_unknown(c.shader_model, model_text),
            required(c.shader_model.map(|m| m >= D3D_SHADER_MODEL_6_6.0)),
            "6.6 required",
        ),
        (
            "enhanced barriers",
            or_unknown(c.enhanced_barriers, |b| yes(b).to_owned()),
            required(c.enhanced_barriers),
            "required",
        ),
        (
            "ID3D12Device10",
            or_unknown(c.device10, |b| yes(b).to_owned()),
            required(c.device10),
            "required",
        ),
        (
            "mesh shader tier",
            or_unknown(c.mesh_tier, mesh_text),
            optional(c.mesh_tier.map(|t| t != 0)),
            "without: pipelines with mesh shaders are refused (geometry missing)",
        ),
        (
            "ray tracing tier",
            or_unknown(c.raytracing_tier, tenths_text),
            optional(c.raytracing_tier.map(|t| t >= D3D12_RAYTRACING_TIER_1_1.0)),
            "1.1 for host ray tracing; below: off",
        ),
        (
            "variable rate shading tier",
            or_unknown(c.vrs_tier, tier_text),
            Stand::Info,
            "not used by the layer",
        ),
        (
            "sampler feedback tier",
            or_unknown(c.sampler_feedback_tier, feedback_text),
            Stand::Info,
            "not used by the layer",
        ),
        (
            "tiled resources tier",
            or_unknown(c.tiled_tier, tier_text),
            optional(c.tiled_tier.map(|t| t >= D3D12_TILED_RESOURCES_TIER_2.0)),
            "1: ray tracing buffers reserved, 2: geometry too; below: whole buffers",
        ),
        (
            "resource binding tier",
            or_unknown(c.binding_tier, tier_text),
            Stand::Info,
            "the title is told 3",
        ),
        (
            "resource heap tier",
            or_unknown(c.heap_tier, tier_text),
            optional(c.heap_tier.map(|t| t >= D3D12_RESOURCE_HEAP_TIER_2.0)),
            "2: one heap for the alias pool",
        ),
        (
            "conservative raster tier",
            or_unknown(c.conservative_tier, tier_text),
            Stand::Info,
            "the title is told 3",
        ),
        (
            "rasterizer-ordered views",
            or_unknown(c.rovs, |b| yes(b).to_owned()),
            Stand::Info,
            "the title is told yes",
        ),
        (
            "wave lanes",
            or_unknown(c.wave_lanes, |(lo, hi)| format!("{lo}-{hi}")),
            Stand::Info,
            "widest 32: 64-lane compute runs as two halves of 32",
        ),
        (
            "relaxed format casting",
            or_unknown(c.relaxed_format_casting, |b| yes(b).to_owned()),
            optional(c.relaxed_format_casting),
            "without: a path without casts",
        ),
        (
            "GPU upload heaps",
            or_unknown(c.gpu_upload_heaps, |b| yes(b).to_owned()),
            optional(c.gpu_upload_heaps),
            "without: classic uploads",
        ),
        (
            "UMA / cache-coherent UMA",
            format!(
                "{} / {}",
                or_unknown(c.uma, |b| yes(b).to_owned()),
                or_unknown(c.cache_coherent_uma, |b| yes(b).to_owned())
            ),
            Stand::Info,
            "the title is told yes / yes; UMA only steers the card pick",
        ),
        (
            "memory: own / system / shared",
            format!(
                "{} / {} / {} MB",
                c.dedicated / MB,
                c.dedicated_system / MB,
                c.shared_system / MB
            ),
            Stand::Info,
            "DXGI_ADAPTER_DESC1",
        ),
        (
            "budget: card / shared",
            format!(
                "{} / {} MB",
                or_unknown(c.budget_local, |b| (b / MB).to_string()),
                or_unknown(c.budget_shared, |b| (b / MB).to_string())
            ),
            Stand::Info,
            "what the system gives this process now",
        ),
    ];
    let mut lines = vec![format!(
        "host capabilities: card {} (vendor {:#06x} device {:#06x}), driver {}; asked once at the start, \
         log only",
        c.name,
        c.vendor,
        c.device,
        or_unknown(c.driver, driver_text)
    )];
    lines.extend(rows.into_iter().map(|(what, value, stand, about)| {
        format!(
            "host capabilities:   {what:<30} {value:<16} {:<8} {about}",
            stand.text()
        )
    }));
    lines
}

/// Where the card reports less than the fixed table the title is told
/// ([`super::OPTIONS`], [`super::HIGHEST_FEATURE_LEVEL`]); `None` where it
/// reports as much (unknown answers are not counted).
pub fn title_table_gap(c: &Caps) -> Option<String> {
    let told = |at: usize| super::OPTIONS[at] as i32;
    let mut less = Vec::new();
    let mut below = |name: &str, have: Option<i32>, told: i32, text: fn(i32) -> String| {
        if let Some(have) = have.filter(|&h| h < told) {
            less.push(format!("{name} {} < {}", text(have), text(told)));
        }
    };
    below(
        "feature level",
        c.feature_level,
        super::HIGHEST_FEATURE_LEVEL as i32,
        level_text,
    );
    below("tiled resources tier", c.tiled_tier, told(3), tier_text);
    below("resource binding tier", c.binding_tier, told(4), tier_text);
    below(
        "conservative raster tier",
        c.conservative_tier,
        told(8),
        tier_text,
    );
    below("resource heap tier", c.heap_tier, told(15), tier_text);
    if c.rovs == Some(false) && told(7) != 0 {
        less.push("rasterizer-ordered views no < yes".to_owned());
    }
    (!less.is_empty()).then(|| {
        format!(
            "host capabilities: the title is told a fixed console table; this card reports less for: {}. \
             The title may choose paths the card lacks: pipelines the card refuses are logged as \
             'host pipeline: none for this pipeline'",
            less.join(", ")
        )
    })
}

/// The notice for mesh shaders at the start: `mesh` is the layer's own
/// answer (`crate::host::mesh_shader_support`), which decides whether
/// pipelines with a mesh shader are made.
fn mesh_notice(mesh: Option<bool>, tier: Option<i32>) -> Option<String> {
    match mesh {
        Some(true) => None,
        Some(false) => Some(format!(
            "notice: this graphics card has no mesh shaders (D3D12 mesh shader tier: {}, or no shader model \
             6.6). The game starts, but what it draws with mesh shaders will be missing. The full picture \
             needs a DirectX 12 Ultimate card (for AMD: Radeon RX 6000 series or newer).",
            or_unknown(tier, mesh_text)
        )),
        None => Some(
            "notice: this graphics card did not answer whether it has mesh shaders (the query failed), so \
             the layer treats them as missing: what the game draws with mesh shaders will be missing."
                .to_owned(),
        ),
    }
}

/// The start's `notice:` lines: each degradation the layer makes without a
/// word on screen, from the card's answers (`mesh` as [`mesh_notice`]).
pub fn notices(c: &Caps, mesh: Option<bool>) -> Vec<String> {
    let mut out: Vec<String> = mesh_notice(mesh, c.mesh_tier).into_iter().collect();
    // `crate::rt` `make_ready`: a failed query counts as tier 0.
    let rt = c.raytracing_tier.unwrap_or(0);
    if rt < D3D12_RAYTRACING_TIER_1_1.0 {
        out.push(format!(
            "notice: this graphics card has no ray tracing tier 1.1 (it reports {}): host ray tracing stays \
             off whatever the settings say, and the game's ray-traced effects are not drawn.",
            c.raytracing_tier.map_or_else(|| "nothing: the query failed".to_owned(), tenths_text)
        ));
    }
    // `crate::sparse`: tier 1 for ray tracing's buffers, tier 2 for streamed
    // geometry; a failed query counts as tier 0.
    let tiled = c.tiled_tier.unwrap_or(0);
    if tiled < D3D12_TILED_RESOURCES_TIER_2.0 {
        let what = if tiled < D3D12_TILED_RESOURCES_TIER_1.0 {
            "the buffers of streamed geometry and ray tracing's structure memory are"
        } else {
            "the buffers of streamed geometry are"
        };
        out.push(format!(
            "notice: this graphics card has tiled resources tier {} (2 is used): {what} made whole, which \
             takes more card memory.",
            or_unknown(c.tiled_tier, tier_text)
        ));
    }
    out
}

/// Asks the host device and its adapter. Plain reads.
pub(crate) fn query(device: &ID3D12Device) -> Caps {
    let mut c = Caps::default();
    // SAFETY: each query writes the structure of the size it is given; the
    // adapter calls fill plain structures.
    unsafe {
        let luid = device.GetAdapterLuid();
        let adapter = CreateDXGIFactory2::<IDXGIFactory4>(DXGI_CREATE_FACTORY_FLAGS(0))
            .and_then(|factory| factory.EnumAdapterByLuid::<IDXGIAdapter3>(luid))
            .ok();
        if let Some(adapter) = &adapter {
            if let Ok(desc) = adapter.GetDesc1() {
                c.name = crate::adapter::name_of(&desc);
                c.vendor = desc.VendorId;
                c.device = desc.DeviceId;
                c.dedicated = desc.DedicatedVideoMemory as u64;
                c.dedicated_system = desc.DedicatedSystemMemory as u64;
                c.shared_system = desc.SharedSystemMemory as u64;
            }
            c.driver = adapter
                .CheckInterfaceSupport(&IDXGIDevice::IID)
                .ok()
                .map(|v| v as u64);
            let mut local = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
            if adapter
                .QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut local)
                .is_ok()
            {
                c.budget_local = Some(local.Budget);
            }
            let mut shared = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
            if adapter
                .QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL, &mut shared)
                .is_ok()
            {
                c.budget_shared = Some(shared.Budget);
            }
        }
    }
    features(device, &mut c);
    c.device10 = Some(device.cast::<ID3D12Device10>().is_ok());
    c
}

/// One `CheckFeatureSupport` into `data`; whether it answered.
///
/// # Safety
/// `T` is the structure `feature` writes.
unsafe fn ask<T>(device: &ID3D12Device, feature: D3D12_FEATURE, data: &mut T) -> bool {
    // SAFETY: the caller pairs `feature` with its structure, of this size.
    unsafe { device.CheckFeatureSupport(feature, (data as *mut T).cast(), size_of::<T>() as u32) }
        .is_ok()
}

/// The highest shader model the device answers to, asking from the newest
/// this build knows down (the runtime refuses one it does not know).
fn highest_shader_model(device: &ID3D12Device) -> Option<i32> {
    (D3D_SHADER_MODEL_6_0.0..=D3D_SHADER_MODEL_6_9.0)
        .rev()
        .find_map(|asked| {
            let mut sm = D3D12_FEATURE_DATA_SHADER_MODEL {
                HighestShaderModel: D3D_SHADER_MODEL(asked),
            };
            // SAFETY: the shader model query's structure.
            unsafe { ask(device, D3D12_FEATURE_SHADER_MODEL, &mut sm) }
                .then_some(sm.HighestShaderModel.0)
        })
}

fn highest_feature_level(device: &ID3D12Device) -> Option<i32> {
    let asked = [
        D3D_FEATURE_LEVEL_12_2,
        D3D_FEATURE_LEVEL_12_1,
        D3D_FEATURE_LEVEL_12_0,
        D3D_FEATURE_LEVEL_11_1,
        D3D_FEATURE_LEVEL_11_0,
    ];
    let mut levels = D3D12_FEATURE_DATA_FEATURE_LEVELS {
        NumFeatureLevels: asked.len() as u32,
        pFeatureLevelsRequested: asked.as_ptr(),
        MaxSupportedFeatureLevel: D3D_FEATURE_LEVEL(0),
    };
    // SAFETY: the feature levels query's structure, its list alive for the call.
    unsafe { ask(device, D3D12_FEATURE_FEATURE_LEVELS, &mut levels) }
        .then_some(levels.MaxSupportedFeatureLevel.0)
}

fn features(device: &ID3D12Device, c: &mut Caps) {
    c.feature_level = highest_feature_level(device);
    c.shader_model = highest_shader_model(device);
    // SAFETY: each query with its own structure.
    unsafe {
        let mut o = D3D12_FEATURE_DATA_D3D12_OPTIONS::default();
        if ask(device, D3D12_FEATURE_D3D12_OPTIONS, &mut o) {
            c.tiled_tier = Some(o.TiledResourcesTier.0);
            c.binding_tier = Some(o.ResourceBindingTier.0);
            c.heap_tier = Some(o.ResourceHeapTier.0);
            c.conservative_tier = Some(o.ConservativeRasterizationTier.0);
            c.rovs = Some(o.ROVsSupported.as_bool());
        }
        let mut o1 = D3D12_FEATURE_DATA_D3D12_OPTIONS1::default();
        if ask(device, D3D12_FEATURE_D3D12_OPTIONS1, &mut o1) {
            c.wave_lanes = Some((o1.WaveLaneCountMin, o1.WaveLaneCountMax));
        }
        let mut o5 = D3D12_FEATURE_DATA_D3D12_OPTIONS5::default();
        if ask(device, D3D12_FEATURE_D3D12_OPTIONS5, &mut o5) {
            c.raytracing_tier = Some(o5.RaytracingTier.0);
        }
        let mut o6 = D3D12_FEATURE_DATA_D3D12_OPTIONS6::default();
        if ask(device, D3D12_FEATURE_D3D12_OPTIONS6, &mut o6) {
            c.vrs_tier = Some(o6.VariableShadingRateTier.0);
        }
        let mut o7 = D3D12_FEATURE_DATA_D3D12_OPTIONS7::default();
        if ask(device, D3D12_FEATURE_D3D12_OPTIONS7, &mut o7) {
            c.mesh_tier = Some(o7.MeshShaderTier.0);
            c.sampler_feedback_tier = Some(o7.SamplerFeedbackTier.0);
        }
        let mut o12 = D3D12_FEATURE_DATA_D3D12_OPTIONS12::default();
        if ask(device, D3D12_FEATURE_D3D12_OPTIONS12, &mut o12) {
            c.enhanced_barriers = Some(o12.EnhancedBarriersSupported.as_bool());
            c.relaxed_format_casting = Some(o12.RelaxedFormatCastingSupported.as_bool());
        }
        let mut o16 = D3D12_FEATURE_DATA_D3D12_OPTIONS16::default();
        if ask(device, D3D12_FEATURE_D3D12_OPTIONS16, &mut o16) {
            c.gpu_upload_heaps = Some(o16.GPUUploadHeapSupported.as_bool());
        }
        let mut arch = D3D12_FEATURE_DATA_ARCHITECTURE1::default();
        if ask(device, D3D12_FEATURE_ARCHITECTURE1, &mut arch) {
            c.uma = Some(arch.UMA.as_bool());
            c.cache_coherent_uma = Some(arch.CacheCoherentUMA.as_bool());
        }
    }
}

/// The capability table, the gap to the title's table and the notices, once,
/// for the gameplay device. Call after the device is made
/// (`crate::require_gameplay_device`); without one it says nothing.
pub fn report_at_start() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let Some(host) = crate::host::host() else {
            return;
        };
        let caps = query(&host.device);
        for line in table_lines(&caps) {
            tracing::info!("{line}");
        }
        if let Some(gap) = title_table_gap(&caps) {
            tracing::warn!("{gap}");
        }
        let mesh = crate::host::mesh_shader_support(&host.device);
        if mesh != Some(true) {
            NO_MESH_AT_START.store(true, Ordering::Relaxed);
        }
        for notice in notices(&caps, mesh) {
            tracing::warn!("{notice}");
        }
    });
}

/// The start said mesh shaders are missing.
static NO_MESH_AT_START: AtomicBool = AtomicBool::new(false);

/// The distinct pipelines refused for want of mesh shaders (hashes of their
/// shader lists).
static MESH_REFUSED: Mutex<Option<HashSet<u64>>> = Mutex::new(None);

/// A pipeline with a mesh shader is refused: the card has no mesh shaders
/// (`crate::pipeline::host`). `key` names the pipeline (asked only here, on a
/// card without mesh shaders). The first one is said once, as a notice.
pub(crate) fn mesh_pipeline_refused(key: impl FnOnce() -> String) {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    key().hash(&mut hasher);
    let mut refused = MESH_REFUSED.lock().unwrap_or_else(|e| e.into_inner());
    let set = refused.get_or_insert_with(HashSet::new);
    let first = set.is_empty();
    set.insert(hasher.finish());
    drop(refused);
    if first {
        tracing::warn!(
            "{}",
            first_refusal_text(NO_MESH_AT_START.load(Ordering::Relaxed))
        );
    }
}

fn first_refusal_text(said_at_start: bool) -> String {
    format!(
        "notice: a pipeline with a mesh shader was refused: this graphics card has no mesh shaders{}, so \
         what it draws is missing. Said once; the number of such pipelines is given when the run ends.",
        if said_at_start {
            " (see the notice at the start)"
        } else {
            ""
        }
    )
}

/// The pipelines refused for want of mesh shaders so far.
pub fn mesh_pipelines_refused() -> usize {
    MESH_REFUSED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .map_or(0, HashSet::len)
}

fn session_end_text(refused: usize) -> Option<String> {
    (refused > 0).then(|| {
        format!(
            "notice: {refused} pipeline{} with mesh shaders {} refused this run (this graphics card has no \
             mesh shaders): what {} was missing.",
            if refused == 1 { "" } else { "s" },
            if refused == 1 { "was" } else { "were" },
            if refused == 1 { "it draws" } else { "they draw" },
        )
    })
}

/// The end of a run: the number of pipelines refused for want of mesh
/// shaders, once (nothing when none was).
pub fn session_end_notice() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        if let Some(text) = session_end_text(mesh_pipelines_refused()) {
            tracing::warn!("{text}");
        }
    });
}

/// What one requirement of the layer lacks on a card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lack {
    /// Below feature level 12_0; its highest when it said.
    FeatureLevel(Option<i32>),
    /// Below Shader Model 6.6; its highest when it said.
    ShaderModel(Option<i32>),
    EnhancedBarriers,
    Device10,
    CommandList7,
}

impl Lack {
    fn text(&self) -> String {
        match self {
            Lack::FeatureLevel(Some(have)) => {
                format!(
                    "Direct3D 12 feature level 12_0 (it has {})",
                    level_text(*have)
                )
            }
            Lack::FeatureLevel(None) => "Direct3D 12 feature level 12_0".to_owned(),
            Lack::ShaderModel(Some(have)) => {
                format!("Shader Model 6.6 (it has {})", model_text(*have))
            }
            Lack::ShaderModel(None) => "Shader Model 6.6 (its driver does not say)".to_owned(),
            Lack::EnhancedBarriers => "Direct3D 12 enhanced barriers".to_owned(),
            Lack::Device10 => {
                "the ID3D12Device10 interface (a newer Direct3D 12 runtime or driver)".to_owned()
            }
            Lack::CommandList7 => {
                "the ID3D12GraphicsCommandList7 interface (a newer Direct3D 12 runtime or driver)"
                    .to_owned()
            }
        }
    }
}

/// A hardware card asked again after the host device could not be made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Probed {
    pub name: String,
    /// `Err(HRESULT)`: no Direct3D 12 device at all (asked at 11_0); else what
    /// it lacks of the layer's requirements (empty: it has them all).
    pub answer: Result<Vec<Lack>, u32>,
}

/// A failure the scripts can name: a message and its exit code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Explained {
    pub code: i32,
    pub message: String,
}

/// Whether `text` is one of the host device's start failures
/// (`crate::host` `DeviceFailure::startup_message`).
pub fn is_device_startup_message(text: &str) -> bool {
    [
        "BOGDY could not initialize Direct3D 12",
        "BOGDY requires Direct3D 12 enhanced barriers",
        "The D3D12 SDK version configuration of the host exe is invalid",
        crate::vendor::AMD_ONLY_TEXT,
        crate::vendor::AMD_NO_DRIVER_TEXT,
    ]
    .iter()
    .any(|start| text.starts_with(start))
}

const CARD_NEEDS: &str = "VIctory Bogdy needs a Direct3D 12 card with feature level 12_0, Shader Model 6.6 \
     and enhanced barriers (a DirectX 12 Ultimate card; for AMD: Radeon RX 6000 series or newer)";

fn d3d12_files_text(original: &str) -> Explained {
    Explained {
        code: EXIT_D3D12_FILES,
        message: format!(
            "the Direct3D 12 files beside victory-amd.exe (the D3D12 folder, D3D12Core.dll) are missing or \
             not the ones this version needs: extract the whole ZIP again, with its folders, or let the start \
             script download them. ({original})"
        ),
    }
}

/// The message for `cards` (every hardware card, asked again) after the host
/// device failed with `original`; `None` when they do not explain it (a card
/// has everything: the failure was something else, and the original message
/// stays as it is).
pub fn explain(original: &str, cards: &[Probed]) -> Option<Explained> {
    if original.contains("0x887E0003") || cards.iter().any(|c| c.answer == Err(INVALID_REDIST)) {
        return Some(d3d12_files_text(original));
    }
    if cards.is_empty() {
        return Some(Explained {
            code: EXIT_NO_HARDWARE_CARD,
            message: format!(
                "no graphics card with Direct3D 12 hardware support was found (only Windows' software \
                 renderer, or none): install the driver of your graphics card from its maker, then start \
                 again. ({original})"
            ),
        });
    }
    if cards
        .iter()
        .any(|c| c.answer.as_ref().is_ok_and(Vec::is_empty))
    {
        return None;
    }
    let lacking: Vec<String> = cards
        .iter()
        .filter_map(|c| match &c.answer {
            Ok(lacks) => Some(format!(
                "{} lacks {}",
                c.name,
                lacks.iter().map(Lack::text).collect::<Vec<_>>().join(", ")
            )),
            Err(_) => None,
        })
        .collect();
    let no_device: Vec<String> = cards
        .iter()
        .filter_map(|c| match c.answer {
            Err(code) if code == UNSUPPORTED => Some(format!("{} has no Direct3D 12", c.name)),
            Err(code) => Some(format!(
                "{} made no Direct3D 12 device ({code:#010X})",
                c.name
            )),
            Ok(_) => None,
        })
        .collect();
    if lacking.is_empty() {
        // No card made even a feature level 11_0 device: a missing or broken driver, or a
        // card from before Direct3D 12.
        return Some(Explained {
            code: EXIT_NO_HARDWARE_CARD,
            message: format!(
                "no graphics card of this PC could make a Direct3D 12 device ({}): install the newest \
                 driver of your graphics card from its maker; if it stays so, the card is too old. {CARD_NEEDS}. \
                 ({original})",
                no_device.join("; ")
            ),
        });
    }
    let all: Vec<String> = lacking.into_iter().chain(no_device).collect();
    Some(Explained {
        code: EXIT_CARD_LACKS_FEATURE,
        message: format!(
            "this graphics card cannot run the game: {}. {CARD_NEEDS}. Install the newest driver of your \
             graphics card; if this stays, the card is not supported. ({original})",
            all.join("; ")
        ),
    })
}

/// Every AMD hardware card (V2.8), asked again what it lacks of the layer's
/// requirements (the checks of `crate::host` `checked_device`, without its
/// vendor set-up). Only after the host device could not be made.
pub fn probe_cards() -> Vec<Probed> {
    // SAFETY: plain factory and adapter queries; each device is dropped here.
    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut index = 0;
        while let Ok(adapter) = factory.EnumAdapters1(index) {
            index += 1;
            let Ok(desc) = adapter.GetDesc1() else {
                continue;
            };
            // As `crate::host` `hardware_adapter`: no software renderer, and
            // never WARP even when unflagged.
            // V2.8: nor a software renderer DXGI does not flag (Mesa's under Proton).
            let name = crate::adapter::name_of(&desc);
            if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0
                || (desc.VendorId, desc.DeviceId) == (0x1414, 0x8c)
                || crate::vendor::software_card(desc.VendorId, &name)
            {
                continue;
            }
            // V2.8: AMD cards only, as the device was only tried on them: a
            // hybrid PC's GeForce or Intel card that has everything must not
            // hide why its AMD card failed (exit 20 or 22, not the raw text).
            if !crate::vendor::allowed(crate::vendor::of_desc(&desc)) {
                continue;
            }
            out.push(Probed {
                name,
                answer: probe(&adapter),
            });
        }
        out
    }
}

fn probe(adapter: &IDXGIAdapter1) -> Result<Vec<Lack>, u32> {
    let mut device: Option<ID3D12Device> = None;
    // SAFETY: the adapter is live; the device is ours to drop.
    unsafe { D3D12CreateDevice(adapter, D3D_FEATURE_LEVEL_11_0, &mut device) }
        .map_err(|e| e.code().0 as u32)?;
    let device = device.ok_or(UNSUPPORTED)?;
    let mut lacks = Vec::new();
    let level = highest_feature_level(&device);
    if level.is_none_or(|l| l < D3D_FEATURE_LEVEL_12_0.0) {
        lacks.push(Lack::FeatureLevel(level));
    }
    let model = highest_shader_model(&device);
    if model.is_none_or(|m| m < D3D_SHADER_MODEL_6_6.0) {
        lacks.push(Lack::ShaderModel(model));
    }
    let mut o12 = D3D12_FEATURE_DATA_D3D12_OPTIONS12::default();
    // SAFETY: the options 12 query's structure.
    if !unsafe { ask(&device, D3D12_FEATURE_D3D12_OPTIONS12, &mut o12) }
        || !o12.EnhancedBarriersSupported.as_bool()
    {
        lacks.push(Lack::EnhancedBarriers);
    }
    if device.cast::<ID3D12Device10>().is_err() {
        lacks.push(Lack::Device10);
    }
    // SAFETY: a closed direct list made on this device and dropped here.
    let list7 = device.cast::<ID3D12Device4>().ok().and_then(|d4| unsafe {
        d4.CreateCommandList1::<ID3D12GraphicsCommandList>(
            0,
            D3D12_COMMAND_LIST_TYPE_DIRECT,
            D3D12_COMMAND_LIST_FLAG_NONE,
        )
        .ok()
    });
    if list7.is_none_or(|list| list.cast::<ID3D12GraphicsCommandList7>().is_err()) {
        lacks.push(Lack::CommandList7);
    }
    Ok(lacks)
}

/// After the host device failed with `original` (one of
/// [`is_device_startup_message`]'s): what each hardware card lacks, as a
/// message with an exit code; `None` where the cards do not explain it.
pub fn explain_device_failure(original: &str) -> Option<Explained> {
    if original.starts_with(crate::vendor::AMD_ONLY_TEXT) {
        return Some(Explained { code: EXIT_NOT_AMD, message: original.to_owned() });
    }
    // V2.8: an AMD card Windows has without a working driver: install it (22).
    if original.starts_with(crate::vendor::AMD_NO_DRIVER_TEXT) {
        return Some(Explained { code: EXIT_NO_HARDWARE_CARD, message: original.to_owned() });
    }
    if original.contains("0x887E0003") {
        return Some(d3d12_files_text(original));
    }
    let cards = probe_cards();
    for card in &cards {
        tracing::info!(name = %card.name, answer = ?card.answer, "host device: the card asked again after the device failed");
    }
    explain(original, &cards)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_name_the_amd_only_refusal_with_its_own_exit_code() {
        let text = crate::vendor::AMD_ONLY_TEXT;
        assert!(is_device_startup_message(text));
        let explained = explain_device_failure(text).unwrap();
        assert_eq!(explained.code, EXIT_NOT_AMD);
        assert_eq!(explained.message, text);
    }

    fn rdna4() -> Caps {
        Caps {
            name: "AMD Radeon RX 9060 XT".to_owned(),
            vendor: 0x1002,
            device: 0x7590,
            driver: Some((32 << 48) | (21045 << 16) | 1),
            feature_level: Some(D3D_FEATURE_LEVEL_12_2.0),
            shader_model: Some(D3D_SHADER_MODEL_6_8.0),
            enhanced_barriers: Some(true),
            relaxed_format_casting: Some(true),
            device10: Some(true),
            mesh_tier: Some(D3D12_MESH_SHADER_TIER_1.0),
            sampler_feedback_tier: Some(D3D12_SAMPLER_FEEDBACK_TIER_1_0.0),
            raytracing_tier: Some(D3D12_RAYTRACING_TIER_1_1.0),
            vrs_tier: Some(2),
            tiled_tier: Some(4),
            binding_tier: Some(3),
            heap_tier: Some(2),
            conservative_tier: Some(3),
            rovs: Some(true),
            wave_lanes: Some((32, 64)),
            gpu_upload_heaps: Some(true),
            uma: Some(false),
            cache_coherent_uma: Some(false),
            dedicated: 16304 * MB,
            dedicated_system: 0,
            shared_system: 16 * 1024 * MB,
            budget_local: Some(15000 * MB),
            budget_shared: Some(8000 * MB),
        }
    }

    /// A card of the RX 5000 kind: 12_1, no mesh shaders, no ray tracing.
    fn rdna1() -> Caps {
        Caps {
            name: "AMD Radeon RX 5700 XT".to_owned(),
            device: 0x731f,
            feature_level: Some(D3D_FEATURE_LEVEL_12_1.0),
            mesh_tier: Some(0),
            sampler_feedback_tier: Some(0),
            raytracing_tier: Some(0),
            vrs_tier: Some(0),
            tiled_tier: Some(3),
            ..rdna4()
        }
    }

    #[test]
    fn should_format_one_line_per_capability_after_the_card() {
        let lines = table_lines(&rdna4());
        assert_eq!(lines.len(), 20, "{lines:#?}");
        assert!(
            lines.iter().all(|l| l.starts_with("host capabilities:")),
            "{lines:#?}"
        );
        assert_eq!(
            lines[0],
            "host capabilities: card AMD Radeon RX 9060 XT (vendor 0x1002 device 0x7590), driver 32.0.21045.1; \
             asked once at the start, log only"
        );
        let row = |what: &str| lines.iter().find(|l| l.contains(what)).unwrap().clone();
        assert!(
            row("feature level (max)").contains("12_2"),
            "{}",
            row("feature level")
        );
        assert!(
            row("shader model (max)").contains(" 6.8 "),
            "{}",
            row("shader model")
        );
        assert!(
            row("mesh shader tier").contains(" 1 "),
            "{}",
            row("mesh shader")
        );
        assert!(
            row("ray tracing tier").contains(" 1.1 "),
            "{}",
            row("ray tracing")
        );
        assert!(
            row("sampler feedback tier").contains(" 1.0 "),
            "{}",
            row("sampler feedback")
        );
        assert!(row("budget: card / shared").contains("15000 / 8000 MB"));
        assert!(row("memory: own / system / shared").contains("16304 / 0 / 16384 MB"));
        assert!(
            lines
                .iter()
                .all(|l| !l.contains("MISSING") && !l.contains("LACKING")),
            "{lines:#?}"
        );
    }

    #[test]
    fn should_mark_lacking_and_unknown_answers() {
        let mut caps = rdna1();
        caps.enhanced_barriers = None;
        let lines = table_lines(&caps);
        let row = |what: &str| lines.iter().find(|l| l.contains(what)).unwrap().clone();
        assert!(
            row("mesh shader tier").contains("none") && row("mesh shader tier").contains("LACKING")
        );
        assert!(row("ray tracing tier").contains("LACKING"));
        assert!(
            row("enhanced barriers").contains("unknown")
                && row("enhanced barriers").contains("MISSING")
        );
        assert!(
            row("tiled resources tier").contains(" used "),
            "{}",
            row("tiled")
        );
        assert!(row("variable rate shading tier").contains("none"));
    }

    #[test]
    fn should_name_only_where_the_card_reports_less_than_the_title_is_told() {
        assert_eq!(title_table_gap(&rdna4()), None);
        let gap = title_table_gap(&Caps {
            rovs: Some(false),
            conservative_tier: Some(1),
            ..rdna1()
        })
        .unwrap();
        assert!(gap.contains("feature level 12_1 < 12_2"), "{gap}");
        assert!(gap.contains("conservative raster tier 1 < 3"), "{gap}");
        assert!(gap.contains("rasterizer-ordered views no < yes"), "{gap}");
        assert!(!gap.contains("tiled"), "{gap}");
        // Unknown answers are not a gap.
        assert_eq!(
            title_table_gap(&Caps {
                feature_level: None,
                ..rdna4()
            }),
            None
        );
    }

    #[test]
    fn should_give_no_notice_on_a_card_with_everything() {
        assert!(notices(&rdna4(), Some(true)).is_empty());
    }

    #[test]
    fn should_give_one_notice_per_degradation() {
        let n = notices(&rdna1(), Some(false));
        assert_eq!(n.len(), 2, "{n:#?}");
        assert!(n.iter().all(|l| l.starts_with("notice: ")));
        assert_eq!(
            n[0],
            "notice: this graphics card has no mesh shaders (D3D12 mesh shader tier: none, or no shader model \
             6.6). The game starts, but what it draws with mesh shaders will be missing. The full picture \
             needs a DirectX 12 Ultimate card (for AMD: Radeon RX 6000 series or newer)."
        );
        assert_eq!(
            n[1],
            "notice: this graphics card has no ray tracing tier 1.1 (it reports none): host ray tracing stays \
             off whatever the settings say, and the game's ray-traced effects are not drawn."
        );
        let older = notices(
            &Caps {
                tiled_tier: Some(1),
                raytracing_tier: Some(10),
                ..rdna1()
            },
            None,
        );
        assert_eq!(older.len(), 3, "{older:#?}");
        assert!(older[0].contains("did not answer whether it has mesh shaders"));
        assert!(older[1].contains("(it reports 1.0)"));
        assert_eq!(
            older[2],
            "notice: this graphics card has tiled resources tier 1 (2 is used): the buffers of streamed \
             geometry are made whole, which takes more card memory."
        );
        let none = notices(
            &Caps {
                tiled_tier: None,
                raytracing_tier: None,
                ..rdna4()
            },
            Some(true),
        );
        assert!(
            none[0].contains("(it reports nothing: the query failed)"),
            "{none:#?}"
        );
        assert!(none[1].contains(
            "tier unknown (2 is used): the buffers of streamed geometry and ray tracing's"
        ));
    }

    #[test]
    fn should_count_refused_pipelines_in_one_line() {
        assert_eq!(session_end_text(0), None);
        assert_eq!(
            session_end_text(1).unwrap(),
            "notice: 1 pipeline with mesh shaders was refused this run (this graphics card has no mesh \
             shaders): what it draws was missing."
        );
        assert!(
            session_end_text(57)
                .unwrap()
                .starts_with("notice: 57 pipelines with mesh shaders were refused")
        );
        assert!(first_refusal_text(true).contains("(see the notice at the start)"));
        assert!(!first_refusal_text(false).contains("see the notice"));
    }

    #[test]
    fn should_count_each_pipeline_once() {
        let before = mesh_pipelines_refused();
        mesh_pipeline_refused(|| "caps test pipeline A".to_owned());
        mesh_pipeline_refused(|| "caps test pipeline A".to_owned());
        mesh_pipeline_refused(|| "caps test pipeline B".to_owned());
        assert_eq!(mesh_pipelines_refused(), before + 2);
    }

    #[test]
    fn should_recognise_the_host_devices_start_messages() {
        assert!(is_device_startup_message(
            "BOGDY could not initialize Direct3D 12 (0x887A0004)."
        ));
        assert!(is_device_startup_message(
            "BOGDY requires Direct3D 12 enhanced barriers (0x887A0004)."
        ));
        assert!(is_device_startup_message(
            "The D3D12 SDK version configuration of the host exe is invalid. (0x887E0003)"
        ));
        assert!(!is_device_startup_message(
            "no table of the pieces' functions for this build"
        ));
    }

    const ORIGINAL: &str = "BOGDY could not initialize Direct3D 12 (0x887A0004).";

    fn card(name: &str, answer: Result<Vec<Lack>, u32>) -> Probed {
        Probed {
            name: name.to_owned(),
            answer,
        }
    }

    #[test]
    fn should_name_what_each_card_lacks() {
        let polaris = card(
            "Radeon RX 580 Series",
            Ok(vec![
                Lack::ShaderModel(Some(D3D_SHADER_MODEL_6_5.0)),
                Lack::EnhancedBarriers,
            ]),
        );
        let e = explain(ORIGINAL, &[polaris]).unwrap();
        assert_eq!(e.code, EXIT_CARD_LACKS_FEATURE);
        assert_eq!(
            e.message,
            "this graphics card cannot run the game: Radeon RX 580 Series lacks Shader Model 6.6 (it has 6.5), \
             Direct3D 12 enhanced barriers. VIctory Bogdy needs a Direct3D 12 card with feature level 12_0, \
             Shader Model 6.6 and enhanced barriers (a DirectX 12 Ultimate card; for AMD: Radeon RX 6000 \
             series or newer). Install the newest driver of your graphics card; if this stays, the card is \
             not supported. (BOGDY could not initialize Direct3D 12 (0x887A0004).)"
        );
        let vega = card(
            "AMD Radeon(TM) Vega 8 Graphics",
            Ok(vec![Lack::FeatureLevel(Some(0xb100))]),
        );
        let e = explain(ORIGINAL, &[vega, card("Old", Err(UNSUPPORTED))]).unwrap();
        assert!(e.message.contains("Vega 8 Graphics lacks Direct3D 12 feature level 12_0 (it has 11_1); Old has no Direct3D 12"), "{}", e.message);
    }

    #[test]
    fn should_leave_the_message_when_a_card_has_everything() {
        let ok = card("AMD Radeon RX 6600", Ok(Vec::new()));
        let old = card("Radeon RX 580", Ok(vec![Lack::EnhancedBarriers]));
        assert_eq!(explain(ORIGINAL, &[old, ok]), None);
    }

    #[test]
    fn should_tell_missing_files_and_missing_cards_apart() {
        let sdk = "The D3D12 SDK version configuration of the host exe is invalid. (0x887E0003)";
        assert_eq!(explain(sdk, &[]).unwrap().code, EXIT_D3D12_FILES);
        assert_eq!(
            explain(ORIGINAL, &[card("Any", Err(INVALID_REDIST))])
                .unwrap()
                .code,
            EXIT_D3D12_FILES
        );
        let none = explain(ORIGINAL, &[]).unwrap();
        assert_eq!(none.code, EXIT_NO_HARDWARE_CARD);
        assert!(
            none.message
                .starts_with("no graphics card with Direct3D 12 hardware support was found")
        );
        let broken = explain(ORIGINAL, &[card("Radeon HD 7850", Err(0x8000_4005))]).unwrap();
        assert_eq!(broken.code, EXIT_NO_HARDWARE_CARD);
        assert!(
            broken
                .message
                .contains("Radeon HD 7850 made no Direct3D 12 device (0x80004005)"),
            "{}",
            broken.message
        );
    }

    /// This machine's card, asked for real: the table has its shape, and the
    /// probe agrees with the layer (a card that runs the game explains
    /// nothing). `cargo test -p bogdy-gpu caps -- --nocapture` prints both.
    #[test]
    fn should_read_this_machines_card() {
        let cards = probe_cards();
        println!("probe: {cards:#?}");
        // SAFETY: plain factory and adapter queries.
        let device = unsafe {
            CreateDXGIFactory1::<IDXGIFactory1>().ok().and_then(|f| {
                (0..).map_while(|i| f.EnumAdapters1(i).ok()).find_map(|a| {
                    let desc = a.GetDesc1().ok()?;
                    if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                        return None;
                    }
                    let mut device: Option<ID3D12Device> = None;
                    D3D12CreateDevice(&a, D3D_FEATURE_LEVEL_11_0, &mut device).ok()?;
                    device
                })
            })
        };
        let Some(device) = device else {
            println!("no hardware card: nothing to read");
            return;
        };
        let caps = query(&device);
        for line in table_lines(&caps) {
            println!("{line}");
        }
        println!("gap: {:?}", title_table_gap(&caps));
        let mesh = crate::host::mesh_shader_support(&device);
        for notice in notices(&caps, mesh) {
            println!("{notice}");
        }
        assert!(
            caps.feature_level.is_some() && caps.shader_model.is_some(),
            "{caps:#?}"
        );
        assert!(!caps.name.is_empty());
        if cards
            .iter()
            .any(|c| c.answer.as_ref().is_ok_and(Vec::is_empty))
        {
            assert_eq!(explain(ORIGINAL, &cards), None);
        }
    }
}
