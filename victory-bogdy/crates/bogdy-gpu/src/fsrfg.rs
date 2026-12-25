//! AMD FSR frame generation: the second of [`crate::dlssfg`]'s two
//! generators, through AMD's runtime ([`crate::ffx`]), which runs the newest
//! version the card has (FSR 4's frame generation on the cards that have
//! it, else FSR 3.1's frame interpolation). It generates one frame to each
//! of the title's.
//!
//! It is driven by hand (`frame-interpolation-api.md`, "Dispatch frame
//! generation"): AMD's replacement swap chain is not made, since
//! [`crate::dlssfg`] shows and paces the pictures itself. The configuration
//! and the preparation name `FFX_FRAMEGENERATION_FLAG_NO_SWAPCHAIN_CONTEXT_NOTIFY`
//! (the generation has no flags), which keeps the
//! context off the swap chain, as AMD's sample does where it has no
//! replacement swap chain (`fsrapirendermodule.cpp`).
//!
//! A frame of the title's is given to it by three calls, in the order FSR 4
//! requires (`frame-interpolation-ml.md`, "Call order"), all recorded at the
//! title's present on [`crate::dlssfg`]'s list, on the graphics queue
//! (no asynchronous work): the configuration; the preparation, with the
//! frame's depth, motion vectors, jitter and camera, as the title gives
//! them to its own FidelityFX upscaler; and the generation, with the
//! title's picture in and the frame before it out. The three name one
//! frame number, one more than the last frame's: any other step, or a
//! reset, starts the generation anew.
//!
//! The context is not thread-safe (`frame-interpolation-api.md`, "Thread
//! safety"): it is made, used and destroyed under [`crate::dlssfg`]'s lock
//! of its presenting side.
//!
//! **AMD's swap chain** ([`proxy_asked`]: by default on the cards with FSR 4's
//! frame generation, RX 9000; `BOGDY_FSR_FG_PROXY=0/1` decides): the layer's
//! swap chain is replaced by AMD's frame generation swap chain ([`wrap`]) when
//! it is made. The context is then configured onto it, with a generation
//! callback and without `NO_SWAPCHAIN_CONTEXT_NOTIFY`; a frame is given by the
//! configuration and the preparation only, and the title's own picture is
//! presented at once: AMD's swap chain generates the frame before it and shows
//! both, paced by its own thread. The title's interface planes are drawn by
//! its present callback over every picture it shows ([`crate::fsrfg_proxy`]).

use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};

pub(crate) use crate::fsrfg_proxy::{PresentUi, finish_interface, proxy, set_interface, wrap};

use windows::Win32::Graphics::Direct3D12::{ID3D12GraphicsCommandList, ID3D12Resource};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_R10G10B10A2_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT,
};
use windows::core::Interface;

use crate::ffx::{self, Header, OK, Resource};

/// `FfxApiCreateContextFramegenerationFlags`.
const ASYNC_WORKLOAD: u32 = 1 << 0;
const MOTION_VECTORS_AT_OUTPUT: u32 = 1 << 1;
const MOTION_VECTORS_JITTERED: u32 = 1 << 2;
const DEPTH_INVERTED: u32 = 1 << 3;
const HIGH_DYNAMIC_RANGE: u32 = 1 << 5;

/// Every creation flag [`flags`] can set.
pub(crate) const KNOWN_FLAGS: u32 =
    ASYNC_WORKLOAD | MOTION_VECTORS_AT_OUTPUT | MOTION_VECTORS_JITTERED | DEPTH_INVERTED | HIGH_DYNAMIC_RANGE;

/// What `BOGDY_FSR_FG_ASYNC` says: on only with `1`/`on`.
fn async_switch(value: Option<&str>) -> bool {
    matches!(value.map(str::trim), Some("1" | "on" | "true" | "yes"))
}

/// V2.8 (`BOGDY_FSR_FG_ASYNC=1`, off by default): under AMD's swap chain
/// only, the context is made with `FFX_FRAMEGENERATION_ENABLE_ASYNC_WORKLOAD_SUPPORT`
/// and configured with `allowAsyncWorkloads`, so the swap chain may run the
/// generation on its asynchronous compute queue ("can be faster, depending on
/// hardware", AMD). The layer's own generation records the generation on its
/// own list and is not changed. Off by default: more queues in an engine with
/// open GPU hang reports.
pub(crate) fn async_workloads() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let asked = *ON.get_or_init(|| {
        let on = async_switch(bogdy_core::switches::var("BOGDY_FSR_FG_ASYNC").as_deref());
        if on {
            tracing::info!("FSR frame generation: asynchronous workloads allowed under AMD's swap chain (BOGDY_FSR_FG_ASYNC=1)");
        }
        on
    });
    asked && proxy()
}

/// `FFX_FRAMEGENERATION_FLAG_NO_SWAPCHAIN_CONTEXT_NOTIFY`.
const NO_SWAP_CHAIN: u32 = 1 << 3;

/// `FFX_FRAMEGENERATION_VERSION`: the headers these descriptions are from
/// (4.0.2).
const HEADERS_VERSION: u32 = (4 << 22) | 2;

/// `FfxApiBackbufferTransferFunction`.
const TRANSFER_SRGB: u32 = 0;
const TRANSFER_PQ: u32 = 1;
const TRANSFER_SCRGB: u32 = 2;

/// `ffxCreateContextDescFrameGeneration`.
#[repr(C)]
struct CreateDesc {
    header: Header,
    flags: u32,
    display: [u32; 2],
    max_render: [u32; 2],
    format: u32,
}

/// `ffxCreateContextDescFrameGenerationVersion`.
#[repr(C)]
struct CreateVersion {
    header: Header,
    version: u32,
}

/// `ffxConfigureDescFrameGeneration`.
#[repr(C)]
struct Configure {
    header: Header,
    swap_chain: *mut c_void,
    present_callback: *const c_void,
    present_callback_context: *mut c_void,
    generation_callback: *const c_void,
    generation_callback_context: *mut c_void,
    enabled: bool,
    allow_async: bool,
    hudless: Resource,
    flags: u32,
    only_generated: bool,
    rect: [i32; 4],
    frame: u64,
}

/// `ffxDispatchDescFrameGenerationPrepareV2`.
#[repr(C)]
struct Prepare {
    header: Header,
    frame: u64,
    flags: u32,
    list: *mut c_void,
    render: [u32; 2],
    jitter: [f32; 2],
    vectors_scale: [f32; 2],
    frame_ms: f32,
    reset: bool,
    near: f32,
    far: f32,
    fov: f32,
    meters: f32,
    depth: Resource,
    vectors: Resource,
    position: [f32; 3],
    up: [f32; 3],
    right: [f32; 3],
    forward: [f32; 3],
}

/// `ffxDispatchDescFrameGeneration`.
#[repr(C)]
struct Generate {
    header: Header,
    list: *mut c_void,
    picture: Resource,
    outputs: [Resource; 4],
    count: u32,
    reset: bool,
    transfer: u32,
    luminance: [f32; 2],
    rect: [i32; 4],
    frame: u64,
}

/// `FfxApiEffectMemoryUsage` and `ffxQueryDescFrameGenerationGetGPUMemoryUsage`.
#[repr(C)]
#[derive(Default)]
struct MemoryUsage {
    total: u64,
    aliasable: u64,
}

#[repr(C)]
struct MemoryQuery {
    header: Header,
    usage: *mut MemoryUsage,
}

// The headers' layouts on x64.
const _: () = {
    assert!(std::mem::size_of::<Resource>() == 48);
    assert!(std::mem::size_of::<CreateDesc>() == 40);
    assert!(std::mem::size_of::<Configure>() == 144);
    assert!(std::mem::size_of::<Prepare>() == 232);
    assert!(std::mem::size_of::<Generate>() == 312);
};

/// The context's creation flags for these inputs and pictures; a context
/// is made again when they change.
pub(crate) fn flags(depth_inverted: bool, vectors_jittered: bool, vectors_at_output: bool, picture: DXGI_FORMAT) -> u32 {
    let mut flags = 0;
    for (on, flag) in [
        (depth_inverted, DEPTH_INVERTED),
        (vectors_jittered, MOTION_VECTORS_JITTERED),
        (vectors_at_output, MOTION_VECTORS_AT_OUTPUT),
        (hdr(picture), HIGH_DYNAMIC_RANGE),
        (async_workloads(), ASYNC_WORKLOAD),
    ] {
        if on {
            flags |= flag;
        }
    }
    flags
}

/// The swap chain's colour space is left at DXGI's default, which for a
/// half-float picture is linear scRGB: the one picture format of ours that
/// is high dynamic range.
fn hdr(picture: DXGI_FORMAT) -> bool {
    picture == DXGI_FORMAT_R16G16B16A16_FLOAT
        || (picture == DXGI_FORMAT_R10G10B10A2_UNORM && crate::hdr::hdr_active())
}

fn transfer_and_luminance(picture: DXGI_FORMAT) -> (u32, [f32; 2]) {
    if picture == DXGI_FORMAT_R10G10B10A2_UNORM && crate::hdr::hdr_active() {
        (TRANSFER_PQ, [0.0, 10000.0])
    } else if picture == DXGI_FORMAT_R16G16B16A16_FLOAT {
        (TRANSFER_SCRGB, [0.0, 80.0])
    } else {
        (TRANSFER_SRGB, [0.0, 0.0])
    }
}

/// Why a context for pictures of `size` in the runtime's surface format
/// `format`, from inputs of `render` at most, is not asked of the runtime,
/// if it is not: a size of nothing, inputs larger than the pictures or a
/// format the runtime has no name for (0). What it would make of such a
/// description it does not always return as an error.
fn unfit_context(size: [u32; 2], render: [u32; 2], format: u32) -> Option<String> {
    let [w, h] = size;
    let [rw, rh] = render;
    if w == 0 || h == 0 || rw == 0 || rh == 0 {
        return Some(format!("a size of nothing (pictures {w}x{h}, inputs {rw}x{rh})"));
    }
    if rw > w || rh > h {
        return Some(format!("inputs of {rw}x{rh}, larger than the pictures of {w}x{h}"));
    }
    if format == 0 {
        return Some("a picture format the runtime has no name for".to_owned());
    }
    None
}

/// Why a frame is not given to a context made for pictures of `size` and
/// inputs of `max_render` at most, if it is not: its pictures and inputs
/// are not of the sizes the context was made for, or its depth or motion
/// vector texture is smaller than the part of it the frame uses (the
/// runtime would read outside it).
fn unfit_frame(
    size: [u32; 2],
    max_render: [u32; 2],
    frame: [u32; 2],
    render: [u32; 2],
    depth: [u32; 2],
    vectors: [u32; 2],
    picture: [u32; 2],
    output: [u32; 2],
) -> Option<String> {
    let fits = |inner: [u32; 2], outer: [u32; 2]| inner[0] <= outer[0] && inner[1] <= outer[1];
    let text = |s: [u32; 2]| format!("{}x{}", s[0], s[1]);
    if frame != size || picture != size || output != size {
        return Some(format!(
            "pictures of {} (ours {} and {}) given to a context made for {}",
            text(frame),
            text(picture),
            text(output),
            text(size)
        ));
    }
    if render[0] == 0 || render[1] == 0 || !fits(render, max_render) {
        return Some(format!("inputs of {} given to a context made for {} at most", text(render), text(max_render)));
    }
    if !fits(render, depth) || !fits(render, vectors) {
        return Some(format!(
            "inputs of {} in a depth texture of {} and a motion vector texture of {}",
            text(render),
            text(depth),
            text(vectors)
        ));
    }
    None
}

/// V3.0 C: how many of the extra outputs of sizes `extra` are given to a
/// context of pictures of `size`: the first ones of its size, three at most
/// (`outputs[4]`); none past one of another size.
fn more_outputs(extra: impl Iterator<Item = [u32; 2]>, size: [u32; 2]) -> usize {
    extra.take(3).take_while(|d| *d == size).count()
}

/// The generation's `outputs[4]`: `first`, then `more` (three at most).
fn output_list(first: &ID3D12Resource, more: &[ID3D12Resource]) -> [Resource; 4] {
    let mut outputs = [Resource::NONE; 4];
    outputs[0] = ffx::resource(first, ffx::STATE_UNORDERED_ACCESS);
    for (slot, texture) in outputs[1..].iter_mut().zip(more) {
        *slot = ffx::resource(texture, ffx::STATE_UNORDERED_ACCESS);
    }
    outputs
}

/// The width and height of a texture.
fn dims(texture: &ID3D12Resource) -> [u32; 2] {
    // SAFETY: a live resource.
    let desc = unsafe { texture.GetDesc() };
    [u32::try_from(desc.Width).unwrap_or(u32::MAX), desc.Height]
}

/// Why the colour without the interface, of `hudless`, is not given to a
/// context made for `size`; None: it can be.
fn unfit_hudless(size: [u32; 2], hudless: [u32; 2]) -> Option<String> {
    (hudless != size).then(|| {
        format!(
            "it is {}x{}, the window's pictures {}x{}",
            hudless[0], hudless[1], size[0], size[1]
        )
    })
}

/// Whether `hudless` has the size of the pictures the context generates,
/// `size`. Under AMD's swap chain those are the window's, and the title's
/// picture is stretched into them: with an output resolution other than the
/// window's (3840x2160 on a 2560x1440 monitor) the colour without the
/// interface is of another size than the back buffer it goes with. Such a run
/// lost the device (DXGI_ERROR_INVALID_CALL) at its first generated frame.
/// Without it the generation reads the back buffer alone, the interface in it.
pub(crate) fn hudless_fits(size: [u32; 2], hudless: &ID3D12Resource) -> bool {
    let Some(why) = unfit_hudless(size, dims(hudless)) else { return true };
    static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !SAID.swap(true, Relaxed) {
        tracing::warn!(
            "FSR frame generation: the colour without the interface is not handed over: {why}; the HUD is \
             generated with the picture (an output resolution of the window's size brings it back; said once)"
        );
    }
    false
}

/// A frame generation context of the runtime's.
pub(crate) struct Context {
    handle: ffx::Context,
    /// The pictures' size and the largest inputs it was made for.
    size: [u32; 2],
    max_render: [u32; 2],
    /// The number of the next frame given to it.
    next: AtomicU64,
    /// The version the runtime runs for it, as it names it.
    pub(crate) provider: String,
    /// The card memory it took, in bytes (0: not said).
    pub(crate) memory: u64,
    /// The swap chain it was configured onto under AMD's swap chain (0: none).
    configured_onto: AtomicUsize,
}

// SAFETY: the runtime's handle, used under [`crate::dlssfg`]'s lock.
unsafe impl Send for Context {}
// SAFETY: as above.
unsafe impl Sync for Context {}

impl Drop for Context {
    fn drop(&mut self) {
        // Under AMD's swap chain: generation off first, and its presents
        // waited for, so it calls this context no more.
        self.pause_proxy();
        set_interface(None);
        let Some(api) = ffx::api() else { return };
        // Every list of ours that named the context has run (as for NGX's
        // feature, `crate::dlssfg`). The SDK's shutdown configures the
        // context off first to flush its replacement swap chain's work,
        // which there is none of here.
        // SAFETY: a context the runtime made.
        let result = unsafe { (api.destroy)(&mut self.handle, std::ptr::null()) };
        if result != OK {
            tracing::warn!(result, "FSR frame generation: the context could not be destroyed");
        }
    }
}

/// What one generation is given.
pub(crate) struct Frame<'a> {
    /// The swap chain the pictures are shown on.
    pub swap_chain: *mut c_void,
    /// Our copies of the frame's depth and motion vectors, in the state of
    /// a shader's read outside the pixel stage.
    pub depth: &'a ID3D12Resource,
    pub vectors: &'a ID3D12Resource,
    /// The title's picture, in the same state; and the generated one's
    /// texture, in the state of unordered access. Each is left as it was.
    /// (Under AMD's swap chain no output: it has its own pictures.)
    pub picture: &'a ID3D12Resource,
    pub output: Option<&'a ID3D12Resource>,
    /// V3.0 C (`BOGDY_FSR_FG_GENERATED`, `crate::fgmulti`): more outputs, in
    /// the same state as `output`, for `numGeneratedFrames` past one (none by
    /// default; at most three).
    pub extra_outputs: &'a [ID3D12Resource],
    /// The size the context was made for (the window's under AMD's swap
    /// chain, which reads the back buffer) and the scene's rectangle in it.
    pub size: [u32; 2],
    pub rect: [i32; 4],
    pub format: DXGI_FORMAT,
    pub render: [u32; 2],
    /// As the title gives them to its upscaler: jitter in render pixels,
    /// the motion vectors' scale to pixels, the two plane distances in its
    /// order and the vertical field of view in radians.
    pub jitter: [f32; 2],
    pub vectors_scale: [f32; 2],
    pub planes: [f32; 2],
    pub fov: f32,
    pub frame_ms: f32,
    pub reset: bool,
    /// The camera in the world: its position and its unit axes.
    pub position: [f32; 3],
    pub up: [f32; 3],
    pub right: [f32; 3],
    pub forward: [f32; 3],
    /// The colour without the interface (`crate::hudless`, `BOGDY_FSR_HUDLESS`),
    /// in the state of a shader's read outside the pixel stage, read by the
    /// configuration; none: the input stays empty.
    pub hudless: Option<&'a ID3D12Resource>,
}

impl Context {
    /// A context for pictures of `size` and `format`, from inputs of
    /// `render` at most, with creation `flags` ([`flags`]).
    pub(crate) fn make(size: [u32; 2], format: DXGI_FORMAT, render: [u32; 2], flags: u32) -> Result<Context, String> {
        let api = ffx::api().ok_or("no FidelityFX runtime")?;
        if ffx::device_removed() {
            return Err("the host device is removed".to_owned());
        }
        if let Some(why) = unfit_context(size, render, ffx::surface_format(format)) {
            return Err(format!("the context is not asked for: {why}"));
        }
        let mut backend = ffx::backend().ok_or("no host device")?;
        let offered = ffx::versions(ffx::CREATE_FRAMEGENERATION);
        let mut handle: ffx::Context = std::ptr::null_mut();
        let mut result = ffx::ERROR;
        // FSR 3.1's where the runtime's pick is refused.
        for pick in ffx::attempts(&offered, None) {
            let mut over = ffx::OverrideVersion { header: Header::new(ffx::OVERRIDE_VERSION), version_id: pick.unwrap_or(0) };
            backend.header.next = if pick.is_some() { &mut over.header } else { std::ptr::null_mut() };
            let mut version = CreateVersion {
                header: Header { kind: ffx::CREATE_FRAMEGENERATION_VERSION, next: &mut backend.header },
                version: HEADERS_VERSION,
            };
            let mut desc = CreateDesc {
                header: Header { kind: ffx::CREATE_FRAMEGENERATION, next: &mut version.header },
                flags,
                display: size,
                max_render: render,
                format: ffx::surface_format(format),
            };
            handle = std::ptr::null_mut();
            // SAFETY: a chain of descriptions that live until the call returns;
            // no allocation callbacks.
            result = unsafe { (api.create)(&mut handle, &mut desc.header, std::ptr::null()) };
            if result == OK && !handle.is_null() {
                break;
            }
            tracing::warn!(result, version = ?pick, "FSR frame generation: the runtime refused this version");
        }
        if result != OK || handle.is_null() {
            return Err(format!("the context could not be made (FidelityFX {result})"));
        }
        let provider = ffx::provider(&mut handle).unwrap_or_else(|| "?".to_owned());
        let mut usage = MemoryUsage::default();
        let mut query = MemoryQuery { header: Header::new(ffx::QUERY_FRAMEGENERATION_GPU_MEMORY_USAGE), usage: &mut usage };
        // SAFETY: a context the runtime made; it writes the usage.
        let memory = if unsafe { (api.query)(&mut handle, &mut query.header) } == OK { usage.total } else { 0 };
        Ok(Context { handle, size, max_render: render, next: AtomicU64::new(0), provider, memory, configured_onto: AtomicUsize::new(0) })
    }

    /// Under AMD's swap chain: generation off and its presents waited for,
    /// so it calls this context no more (before a frame is presented without
    /// prepared inputs, another context goes onto the swap chain, its buffers
    /// are made again or this context goes). The next generation configures
    /// it on again, starting anew.
    pub(crate) fn pause_proxy(&self) {
        let onto = self.configured_onto.load(Relaxed);
        if onto == 0 {
            return;
        }
        let Some(api) = ffx::api() else { return };
        crate::fsrfg_proxy::pause(self.handle, onto, self.next.load(Relaxed), |handle, onto, frame| {
            let off = Configure {
                header: Header::new(ffx::CONFIGURE_FRAMEGENERATION),
                swap_chain: onto as *mut c_void,
                present_callback: std::ptr::null(),
                present_callback_context: std::ptr::null_mut(),
                generation_callback: std::ptr::null(),
                generation_callback_context: std::ptr::null_mut(),
                enabled: false,
                allow_async: false,
                hudless: Resource::NONE,
                flags: 0,
                only_generated: false,
                rect: [0; 4],
                frame,
            };
            let mut handle = handle;
            // SAFETY: a context the runtime made, under `crate::dlssfg`'s lock.
            unsafe { (api.configure)(&mut handle, &off.header) }
        });
        self.configured_onto.store(0, Relaxed);
    }

    /// Records the generation of the frame before `f`'s picture on `list`;
    /// Ok: the outputs asked of the runtime (1, or with `f.extra_outputs` and
    /// the runtime accepting them, more; 0 under AMD's swap chain, which
    /// generates itself); Err: the call that failed and its code.
    pub(crate) fn generate(&self, list: &ID3D12GraphicsCommandList, f: &Frame) -> Result<u32, String> {
        let api = ffx::api().ok_or("no FidelityFX runtime")?;
        if ffx::device_removed() {
            return Err("the host device is removed".to_owned());
        }
        // Under AMD's swap chain it reads the back buffer, of the context's
        // size; our picture is not its input.
        let onto = proxy();
        let (picture, output) = match (onto, f.output) {
            (true, _) => (self.size, self.size),
            (false, Some(output)) => (dims(f.picture), dims(output)),
            (false, None) => return Err("no output texture".to_owned()),
        };
        let unfit =
            unfit_frame(self.size, self.max_render, f.size, f.render, dims(f.depth), dims(f.vectors), picture, output);
        if let Some(why) = unfit {
            return Err(format!("the frame is not given to the context: {why}"));
        }
        let frame = self.next.fetch_add(1, Relaxed);
        let rect = f.rect;
        let mut handle = self.handle;
        // Under AMD's swap chain it generates and shows the frame itself: the
        // context goes onto it with the callbacks; only the configuration and
        // the preparation are ours.
        let own_flags = if onto { 0 } else { NO_SWAP_CHAIN };
        let configure = Configure {
            header: Header::new(ffx::CONFIGURE_FRAMEGENERATION),
            swap_chain: f.swap_chain,
            present_callback: if onto {
                crate::fsrfg_proxy::present_callback as *const c_void
            } else {
                std::ptr::null()
            },
            present_callback_context: std::ptr::null_mut(),
            generation_callback: if onto {
                crate::fsrfg_proxy::generation_callback as *const c_void
            } else {
                std::ptr::null()
            },
            generation_callback_context: if onto { self.handle } else { std::ptr::null_mut() },
            enabled: true,
            allow_async: onto && async_workloads(),
            // Under AMD's swap chain the input is the back buffer, not ours; the
            // colour without the interface only as our copy at rest
            // (V2.7, `BOGDY_FSR_FG_PROXY_HUDLESS`, `crate::dlssfg`).
            hudless: f
                .hudless
                .filter(|_| !onto || crate::fsrfg_proxy::hudless_wanted())
                .map_or(Resource::NONE, |t| ffx::resource(t, ffx::STATE_COMPUTE_READ)),
            flags: own_flags,
            only_generated: false,
            rect,
            frame,
        };
        if onto {
            self.configured_onto.store(f.swap_chain as usize, Relaxed);
        }
        // SAFETY: a context the runtime made and a description that lives
        // until the call returns.
        let result = unsafe { (api.configure)(&mut handle, &configure.header) };
        if result != OK {
            return Err(format!("configuring returned FidelityFX {result}"));
        }
        let prepare = Prepare {
            header: Header::new(ffx::DISPATCH_FRAMEGENERATION_PREPARE_V2),
            frame,
            flags: own_flags,
            list: list.as_raw(),
            render: f.render,
            jitter: f.jitter,
            vectors_scale: f.vectors_scale.map(|v| if v == 0.0 { 1.0 } else { v }),
            frame_ms: f.frame_ms,
            reset: f.reset,
            near: f.planes[0],
            far: f.planes[1],
            fov: f.fov,
            // As AMD's sample: the runtime's own unit.
            meters: 0.0,
            depth: ffx::resource(f.depth, ffx::STATE_COMPUTE_READ),
            vectors: ffx::resource(f.vectors, ffx::STATE_COMPUTE_READ),
            position: f.position,
            up: f.up,
            right: f.right,
            forward: f.forward,
        };
        // SAFETY: as above; an open list of ours and live textures.
        let result = unsafe { (api.dispatch)(&mut handle, &prepare.header) };
        if result != OK {
            return Err(format!("the preparation returned FidelityFX {result}"));
        }
        let Some(output) = f.output.filter(|_| !onto) else { return Ok(0) };
        // V3.0 C: more outputs only of the frame's size (else one, as always).
        let extra = more_outputs(f.extra_outputs.iter().map(dims), self.size);
        let outputs = output_list(output, &f.extra_outputs[..extra]);
        let (transfer, luminance) = transfer_and_luminance(f.format);
        let mut generate = Generate {
            header: Header::new(ffx::DISPATCH_FRAMEGENERATION),
            list: list.as_raw(),
            picture: ffx::resource(f.picture, ffx::STATE_COMPUTE_READ),
            outputs,
            count: 1 + extra as u32,
            reset: f.reset,
            transfer,
            luminance,
            rect,
            frame,
        };
        // SAFETY: as above.
        let mut result = unsafe { (api.dispatch)(&mut handle, &generate.header) };
        if generate.count > 1 {
            static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if !SAID.swap(true, Relaxed) {
                tracing::warn!(
                    count = generate.count,
                    result,
                    version = %self.provider,
                    "FSR frame generation: asked for more than one generated frame (V3.0 C, BOGDY_FSR_FG_GENERATED); the runtime's first answer"
                );
            }
            if result != OK {
                // Refused: the documented one, at once, for this frame and the run.
                crate::fgmulti::native_refused(&format!("FidelityFX {result}"));
                generate.count = 1;
                generate.outputs = output_list(output, &[]);
                // SAFETY: as above.
                result = unsafe { (api.dispatch)(&mut handle, &generate.header) };
            }
        }
        if result != OK {
            return Err(format!("the generation returned FidelityFX {result}"));
        }
        Ok(generate.count)
    }
}

#[cfg(test)]
mod tests {
    use super::{unfit_context, unfit_frame, unfit_hudless};

    #[test]
    fn the_colour_without_the_interface_is_given_only_at_the_contexts_size() {
        assert_eq!(unfit_hudless([2560, 1440], [2560, 1440]), None);
        // The run that lost the device: a 3840x2160 output on a 2560x1440 monitor.
        assert!(unfit_hudless([2560, 1440], [3840, 2160]).is_some());
        // A window larger than the output, and one side alone.
        assert!(unfit_hudless([3840, 2160], [2560, 1440]).is_some());
        assert!(unfit_hudless([2560, 1440], [2560, 1080]).is_some());
        assert!(unfit_hudless([2560, 1440], [3440, 1440]).is_some());
    }

    #[test]
    fn should_allow_async_workloads_only_when_asked_under_amds_swap_chain() {
        use super::{ASYNC_WORKLOAD, KNOWN_FLAGS, async_switch, async_workloads};
        assert!(!async_switch(None));
        assert!(!async_switch(Some("0")));
        assert!(async_switch(Some("1")));
        assert_ne!(KNOWN_FLAGS & ASYNC_WORKLOAD, 0);
        // No AMD swap chain in the test process: never, whatever the switch.
        assert!(!async_workloads());
    }

    #[test]
    fn should_give_extra_outputs_only_of_the_frames_size_and_three_at_most() {
        use super::more_outputs;
        let size = [2560, 1440];
        assert_eq!(more_outputs(std::iter::empty(), size), 0);
        assert_eq!(more_outputs([size, size].into_iter(), size), 2);
        assert_eq!(more_outputs([size; 5].into_iter(), size), 3);
        assert_eq!(more_outputs([[1280, 720], size].into_iter(), size), 0);
        assert_eq!(more_outputs([size, [1280, 720], size].into_iter(), size), 1);
    }

    #[test]
    fn a_context_is_asked_only_for_sizes_and_a_format_it_can_take() {
        // The run that crashed: 2560x1440 pictures (R8G8B8A8_UNORM, 10 to
        // the runtime) from FSR Quality's 1712x960.
        assert_eq!(unfit_context([2560, 1440], [1712, 960], 10), None);
        assert_eq!(unfit_context([2560, 1440], [2560, 1440], 10), None);
        assert!(unfit_context([0, 1440], [1712, 960], 10).is_some());
        assert!(unfit_context([2560, 1440], [1712, 0], 10).is_some());
        assert!(unfit_context([1712, 960], [2560, 1440], 10).is_some());
        assert!(unfit_context([2560, 1440], [1712, 960], 0).is_some());
    }

    #[test]
    fn a_frame_is_given_only_as_the_context_was_made() {
        let (size, render) = ([2560, 1440], [1712, 960]);
        // Inputs in textures of the render size or larger (the part the
        // frame uses at their top left), motion vectors at either size.
        assert_eq!(unfit_frame(size, render, size, render, render, render, size, size), None);
        assert_eq!(unfit_frame(size, render, size, render, size, size, size, size), None);
        assert_eq!(unfit_frame(size, render, size, [1280, 720], render, render, size, size), None);
        // Pictures of another size than the context's, or ours not of it.
        assert!(unfit_frame(size, render, [3840, 2160], render, render, render, size, size).is_some());
        assert!(unfit_frame(size, render, size, render, render, render, [3840, 2160], size).is_some());
        assert!(unfit_frame(size, render, size, render, render, render, size, render).is_some());
        // Inputs past the most the context was made for, or of nothing.
        assert!(unfit_frame(size, render, size, [1968, 1104], size, size, size, size).is_some());
        assert!(unfit_frame(size, render, size, [0, 960], render, render, size, size).is_some());
        // A depth or motion vector texture smaller than the part used.
        assert!(unfit_frame(size, render, size, render, [1280, 720], render, size, size).is_some());
        assert!(unfit_frame(size, render, size, render, render, [1712, 720], size, size).is_some());
    }
}
