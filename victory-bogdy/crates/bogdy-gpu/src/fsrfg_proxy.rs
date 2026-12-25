//! AMD's frame generation swap chain for FSR frame generation
//! (`BOGDY_FSR_FG_PROXY`, AMD path only): see [`crate::fsrfg`]'s module
//! comment. Approach adapted from GPL-3.0 projects credited in NOTICE.md.

use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;
use windows::Win32::Graphics::Dxgi::{IDXGISwapChain3, IDXGISwapChain4};
use windows::core::Interface;

use crate::ffx::{self, Header, OK, Resource};

/// `ffxCreateContextDescFrameGenerationSwapChainWrapDX12`.
#[repr(C)]
struct WrapDx12 {
    header: Header,
    swap_chain: *mut *mut c_void,
    queue: *mut c_void,
}

/// `ffxCreateContextDescFrameGenerationSwapChainVersionDX12`.
#[repr(C)]
struct SwapChainVersion {
    header: Header,
    version: u32,
}

/// `ffxDispatchDescFrameGenerationSwapChainWaitForPresentsDX12`.
#[repr(C)]
struct WaitForPresents {
    header: Header,
}

/// `ffxConfigureDescFrameGenerationSwapChainKeyValueDX12`.
#[repr(C)]
struct SwapChainKeyValue {
    header: Header,
    key: u64,
    u64: u64,
    ptr: *mut c_void,
}

/// `FfxApiSwapchainFramePacingTuning`.
#[repr(C)]
struct PacingTuning {
    safety_margin_ms: f32,
    variance_factor: f32,
    allow_hybrid_spin: bool,
    hybrid_spin_time: u32,
    allow_wait_for_single_object_on_fence: bool,
}

/// `ffxCallbackDescFrameGenerationPresent`.
#[repr(C)]
pub(crate) struct PresentParams {
    header: Header,
    device: *mut c_void,
    command_list: *mut c_void,
    current: Resource,
    current_ui: Resource,
    output: Resource,
    generated: bool,
    frame: u64,
}

const _: () = {
    assert!(std::mem::size_of::<PacingTuning>() == 20);
    assert!(std::mem::offset_of!(PacingTuning, hybrid_spin_time) == 12);
    assert!(std::mem::size_of::<SwapChainKeyValue>() == 40);
    assert!(std::mem::size_of::<PresentParams>() == 192);
};

/// `FFX_API_CONFIGURE_FG_SWAPCHAIN_KEY_FRAMEPACINGTUNING`.
const KEY_FRAME_PACING_TUNING: u64 = 2;

/// `FFX_FRAMEGENERATION_SWAPCHAIN_DX12_VERSION` (4.0.0).
const SWAP_CHAIN_VERSION: u32 = 4 << 22;

/// What `BOGDY_FSR_FG_PROXY` says: `1` on, `0` off, else (unset) the default.
fn proxy_switch(value: Option<&str>) -> Option<bool> {
    match value.map(str::trim) {
        Some("1" | "on") => Some(true),
        Some("0" | "off") => Some(false),
        _ => None,
    }
}

/// Whether the runtime offers FSR 4's frame generation (4.x): RX 9000.
pub(crate) fn fg4_offered() -> bool {
    static FOUR: OnceLock<bool> = OnceLock::new();
    *FOUR.get_or_init(|| ffx::versions(ffx::CREATE_FRAMEGENERATION).iter().any(|(_, name)| name.starts_with('4')))
}

/// Whether AMD's swap chain is wanted: `BOGDY_FSR_FG_PROXY=1`, or by default
/// on the cards with FSR 4's frame generation (RX 9000). `0`: the layer's own
/// pacer. Not decided before the host device is made.
pub(crate) fn proxy_asked() -> bool {
    static ASKED: OnceLock<bool> = OnceLock::new();
    if let Some(asked) = ASKED.get() {
        return *asked;
    }
    let switch = proxy_switch(bogdy_core::switches::var("BOGDY_FSR_FG_PROXY").as_deref());
    // V2.8: by default not when the environment fixes frame generation off for the whole run
    // (`BOGDY_FRAME_GENERATION=off`, a safe start or the player's): AMD's swap chain would only
    // stand between the layer and the window. Idea of a GPL-3.0 fork credited in NOTICE.md
    // (vodka-rdna 001fa6e); `BOGDY_FSR_FG_PROXY=1` still makes it.
    // The row this start forces (`VICTORY_FORCE_FRAME_GENERATION=off`, a launcher's safe start)
    // counts first, and over `BOGDY_FSR_FG_PROXY=1` too. The file's own off never does: it can be
    // turned on in play. The variable is no more than a suggestion where the file asks for frames.
    let forced = crate::dlss::forced_row("frame_generation");
    let forced_off = generation_fixed_off(forced.as_deref());
    let fixed_off = fixed_off(
        forced.as_deref(),
        std::env::var("BOGDY_FRAME_GENERATION").ok().as_deref(),
        crate::dlss::single_source() && crate::dlssfg::generation_pending(),
    );
    let asked = match switch {
        _ if forced_off => false,
        Some(asked) => asked,
        None if fixed_off => false,
        // V3.1 C: the "Bogdy" generator (experimental) runs its 3x/4x on the
        // layer's own pacer; AMD's swap chain would skip it.
        None if bogdy_core::fgmulti::bogdy_chosen() => {
            tracing::info!("FSR frame generation: Bogdy generator chosen, AMD's swap chain not made (the layer's own pacer)");
            false
        }
        None if crate::host::host().is_none() => return false,
        None => crate::vendor::is_amd() && ffx::prepare().is_ok() && fg4_offered(),
    };
    tracing::info!(
        on = asked,
        by_default = switch.is_none(),
        frame_generation_fixed_off = fixed_off,
        forced_off,
        "FSR frame generation: AMD's swap chain (default on with FSR 4's frame generation, RX 9000; BOGDY_FSR_FG_PROXY=0/1 decides)"
    );
    *ASKED.get_or_init(|| asked)
}

/// Whether `BOGDY_FRAME_GENERATION` (the environment's value, which fixes the settings row
/// for the run) is off: `off` or `0`.
fn generation_fixed_off(value: Option<&str>) -> bool {
    value.map(str::trim).is_some_and(|v| v == "0" || v.eq_ignore_ascii_case("off"))
}

/// Whether frame generation is off for the whole run: by this start's `forced` row; else by the
/// `variable`, unless the settings ask for generated frames (`asked_by_settings`), which win over it.
fn fixed_off(forced: Option<&str>, variable: Option<&str>, asked_by_settings: bool) -> bool {
    match forced {
        Some(text) => generation_fixed_off(Some(text)),
        None => generation_fixed_off(variable) && !asked_by_settings,
    }
}

/// What `BOGDY_FSR_FG_PROXY_HUDLESS` says: off unless `1`/`on` (unset = as V2.6).
fn hudless_switch(value: Option<&str>) -> bool {
    matches!(value.map(str::trim), Some("1" | "on" | "true" | "yes"))
}

/// V2.7, AMD (`BOGDY_FSR_FG_PROXY_HUDLESS=1`, opt-in; unset = as V2.6): under AMD's swap
/// chain (`BOGDY_FSR_FG_PROXY=1`), with the colour without the interface
/// (`BOGDY_FSR_HUDLESS`), a copy of it is handed to the generation, as with the
/// layer's own pacer. Without it AMD's generation interpolated the back buffer
/// with the interface the title composes into its picture: HUD and text showed
/// doubled, the reason the package keeps this swap chain off.
pub(crate) fn hudless_wanted() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| hudless_switch(bogdy_core::switches::var("BOGDY_FSR_FG_PROXY_HUDLESS").as_deref()))
}

/// The context of AMD's swap chain once [`wrap`] made it (0: none); kept for the run.
static SWAP_CONTEXT: AtomicUsize = AtomicUsize::new(0);

/// Whether the layer's swap chain is AMD's.
pub(crate) fn proxy() -> bool {
    SWAP_CONTEXT.load(Relaxed) != 0
}

/// Hands `swap_chain` (presenting on `queue`) to AMD's frame generation swap
/// chain when asked for. AMD's runtime releases the swap chain it is given
/// and makes a new one for the same window, so the layer keeps no reference:
/// `Ok` is AMD's; `Err(Some(_))` the layer's back untouched; `Err(None)` the
/// runtime took it and failed, and the caller makes its own again.
pub(crate) fn wrap(swap_chain: IDXGISwapChain3, queue: &ID3D12CommandQueue) -> Result<IDXGISwapChain3, Option<IDXGISwapChain3>> {
    if !proxy_asked() || proxy() {
        return Err(Some(swap_chain));
    }
    let Some(api) = ffx::api() else {
        tracing::warn!("FSR frame generation: AMD's swap chain was asked for, but there is no FidelityFX runtime");
        return Err(Some(swap_chain));
    };
    let Ok(four) = swap_chain.cast::<IDXGISwapChain4>() else { return Err(Some(swap_chain)) };
    drop(swap_chain);
    let offered = ffx::versions(ffx::CREATE_FGSWAPCHAIN_WRAP_DX12);
    let pick = if fg4_offered() {
        offered.iter().find(|(_, name)| name.starts_with('4'))
    } else {
        offered.iter().find(|(_, name)| name.starts_with('3'))
    };
    tracing::info!(
        offered = ?offered.iter().map(|(_, name)| name.as_str()).collect::<Vec<_>>(),
        picked = pick.map_or("the runtime's", |(_, name)| name.as_str()),
        "FSR frame generation: AMD's swap chain versions"
    );
    let mut raw = four.into_raw();
    let mut version = SwapChainVersion { header: Header::new(ffx::CREATE_FGSWAPCHAIN_VERSION_DX12), version: SWAP_CHAIN_VERSION };
    let mut over = ffx::OverrideVersion {
        header: Header { kind: ffx::OVERRIDE_VERSION, next: &mut version.header },
        version_id: pick.map_or(0, |(id, _)| *id),
    };
    let chained: *mut Header = if pick.is_some() { &mut over.header } else { &mut version.header };
    let mut desc = WrapDx12 {
        header: Header { kind: ffx::CREATE_FGSWAPCHAIN_WRAP_DX12, next: chained },
        swap_chain: &mut raw,
        queue: queue.as_raw(),
    };
    let mut handle: ffx::Context = std::ptr::null_mut();
    // SAFETY: descriptions that live until the call returns; a live swap chain and queue.
    let result = unsafe { (api.create)(&mut handle, &mut desc.header, std::ptr::null()) };
    if result != OK || handle.is_null() || raw.is_null() {
        tracing::warn!(result, "FSR frame generation: AMD's swap chain could not be made; the layer makes its own again");
        return Err(None);
    }
    // SAFETY: the one reference of ours, to the swap chain the call left there.
    let back = unsafe { IDXGISwapChain4::from_raw(raw) };
    SWAP_CONTEXT.store(handle as usize, Relaxed);
    take_waitable(&back);
    tune_pacing(api, &mut handle);
    let provider = ffx::provider(&mut handle).unwrap_or_else(|| "?".to_owned());
    tracing::info!(provider, "FSR frame generation: AMD's swap chain presents and paces the frames");
    back.cast::<IDXGISwapChain3>().map_err(|_| None)
}

/// V3.0 (T2): AMD's swap chain's frame latency waitable object (`HANDLE` as
/// an integer; 0 none), ours to close ([`take_waitable`]).
static WAITABLE: HandleSlot = HandleSlot::new();

/// Audit A (minor): a handle one thread may replace and close while another
/// uses it (the drain runs after every present, the take where AMD's swap
/// chain is made, not always the same thread). A use holds the slot's read
/// side; a replacement swaps and closes the old handle under the write side,
/// so it never closes one in use. A use where there is none takes no lock.
struct HandleSlot {
    handle: AtomicUsize,
    using: std::sync::RwLock<()>,
}

impl HandleSlot {
    const fn new() -> Self {
        Self { handle: AtomicUsize::new(0), using: std::sync::RwLock::new(()) }
    }

    /// The handle in the slot, 0 none (for a look only, not to use).
    fn get(&self) -> usize {
        self.handle.load(Relaxed)
    }

    /// `f` given the handle while it cannot be closed; `None` where there is none.
    fn with<R>(&self, f: impl FnOnce(usize) -> R) -> Option<R> {
        if self.get() == 0 {
            return None;
        }
        let _using = self.using.read().unwrap_or_else(std::sync::PoisonError::into_inner);
        match self.get() {
            0 => None,
            h => Some(f(h)),
        }
    }

    /// `new` in the slot; the old handle (not 0) given to `close` once no use holds it.
    fn replace(&self, new: usize, close: impl FnOnce(usize)) {
        let _alone = self.using.write().unwrap_or_else(std::sync::PoisonError::into_inner);
        let old = self.handle.swap(new, Relaxed);
        if old != 0 {
            close(old);
        }
    }
}
/// Signals of [`WAITABLE`] taken since the last frame line ([`waitable_line`]).
static DRAINED: AtomicUsize = AtomicUsize::new(0);
/// The most signals one drain takes: a few frames' worth, never a loop.
const DRAIN_MOST: u32 = 8;

/// V3.0 (T2, FidelityFX-SDK issue #206; `BOGDY_FG_WAITABLE_DRAIN`, safe level,
/// on unless `0`): AMD's swap chain hands the application a frame latency
/// waitable object (a semaphore its `waitableSignalThread` releases once a
/// present is done). An application that never takes it lets the semaphore
/// fill; from then on the thread's `SignalObjectAndWait` fails at once and it
/// spins one core at 100 % (on the user's six cores, a core the title needed).
/// The layer takes the handle once here (AMD's call makes a new handle on
/// every call) and, after every present on that swap chain, takes what is
/// signalled without waiting ([`drain_waitable`]): nothing waits longer, the
/// pacing is AMD's as before, and the semaphore never fills.
fn take_waitable(swap: &IDXGISwapChain4) {
    if !crate::cpuprofile::safe_switch("BOGDY_FG_WAITABLE_DRAIN") {
        tracing::info!("FSR frame generation: AMD's swap chain's waitable object is not taken (BOGDY_FG_WAITABLE_DRAIN=0)");
        return;
    }
    // SAFETY: a plain call on the live swap chain AMD's runtime just made.
    let handle = unsafe { swap.GetFrameLatencyWaitableObject() };
    if handle.is_invalid() || handle.0.is_null() {
        tracing::info!("FSR frame generation: AMD's swap chain has no waitable object to take (BOGDY_FG_WAITABLE_DRAIN)");
        return;
    }
    WAITABLE.replace(handle.0 as usize, |old| {
        // SAFETY: the handle taken from the swap chain before, ours to close; no drain holds it.
        let _ = unsafe { windows::Win32::Foundation::CloseHandle(windows::Win32::Foundation::HANDLE(old as *mut c_void)) };
    });
    tracing::info!(
        "FSR frame generation: AMD's swap chain's waitable object is taken after every present without waiting \
         (FidelityFX-SDK #206: its signal thread no longer spins a core; BOGDY_FG_WAITABLE_DRAIN=0 turns it off)"
    );
}

/// Takes, without waiting, up to `most` signals of the waitable `handle`; how many.
fn drain_handle(handle: usize, most: u32) -> u32 {
    use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::WaitForSingleObject;
    let mut taken = 0;
    // SAFETY: a waitable handle of ours, open for the run; a zero timeout never blocks.
    while taken < most && unsafe { WaitForSingleObject(HANDLE(handle as *mut c_void), 0) } == WAIT_OBJECT_0 {
        taken += 1;
    }
    taken
}

/// After a present on the layer's swap chain: under AMD's, its waitable object's
/// signals are taken ([`take_waitable`]). Nothing where none was taken.
pub(crate) fn drain_waitable() {
    let Some(taken) = WAITABLE.with(|handle| drain_handle(handle, DRAIN_MOST)) else { return };
    if taken != 0 {
        DRAINED.fetch_add(taken as usize, Relaxed);
        static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if !SAID.swap(true, Relaxed) {
            tracing::info!(taken, "FSR frame generation: AMD's swap chain's waitable object signalled; taken (said once)");
        }
    }
}

/// On the 5 s frame line, under AMD's swap chain with its waitable object taken.
pub(crate) fn waitable_line(frames: f64) {
    if WAITABLE.get() == 0 || frames <= 0.0 {
        return;
    }
    let taken = DRAINED.swap(0, Relaxed);
    tracing::info!(
        "FSR frame generation: {:.2} signals a frame of AMD's swap chain's waitable object taken (BOGDY_FG_WAITABLE_DRAIN)",
        taken as f64 / frames
    );
}

/// What `BOGDY_FG_HYBRID_SPIN` (V2.8) or its older name
/// `BOGDY_FSR_FG_PACING_TUNING` says: on only with `1`/`on`. A set new name
/// wins (`0` turns it off even with the old name on, which the AMD package
/// sets on every start); the old name counts only with the new one unset.
pub(crate) fn hybrid_spin_switch(new: Option<&str>, old: Option<&str>) -> bool {
    let on = |v: Option<&str>| matches!(v.map(str::trim), Some("1" | "on" | "true" | "yes"));
    match new.map(str::trim) {
        Some(v) if !v.is_empty() => on(Some(v)),
        _ => on(old),
    }
}

/// Whether AMD's pacing thread sleeps part of its wait (read once).
pub(crate) fn hybrid_spin() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        hybrid_spin_switch(
            bogdy_core::switches::var("BOGDY_FG_HYBRID_SPIN").as_deref(),
            bogdy_core::switches::var("BOGDY_FSR_FG_PACING_TUNING").as_deref(),
        )
    })
}

/// `BOGDY_FG_HYBRID_SPIN=1` (V2.8 name; `BOGDY_FSR_FG_PACING_TUNING=1` as
/// before; off by default): hybrid spin and a fence wait in AMD's pacing
/// thread instead of a busy spin. FidelityFX-SDK issue #206: the DX12 frame
/// generation wait thread spins one core at 100 %; on a six-core processor
/// that core is the title's. Only the CPU pacing uses it: under the driver's
/// pacing (`crate::fgpacing`) it changes nothing.
fn tune_pacing(api: &ffx::Api, swap: &mut ffx::Context) {
    if !hybrid_spin() {
        tracing::info!("FSR frame generation: AMD's swap chain pacing thread busy-waits (BOGDY_FG_HYBRID_SPIN=1 sleeps part of it)");
        return;
    }
    let mut tuning = PacingTuning {
        safety_margin_ms: 0.1,
        variance_factor: 0.1,
        allow_hybrid_spin: true,
        hybrid_spin_time: 2,
        allow_wait_for_single_object_on_fence: true,
    };
    let desc = SwapChainKeyValue {
        header: Header::new(ffx::CONFIGURE_FGSWAPCHAIN_KEYVALUE_DX12),
        key: KEY_FRAME_PACING_TUNING,
        u64: 0,
        ptr: (&raw mut tuning).cast(),
    };
    // SAFETY: the swap chain's context; the description lives through the call.
    let result = unsafe { (api.configure)(swap, &desc.header) };
    tracing::info!(result, "FSR frame generation: AMD's swap chain pacing thread uses hybrid spin (BOGDY_FG_HYBRID_SPIN=1)");
}

/// Waits until AMD's swap chain has presented everything it was given.
pub(crate) fn wait_for_presents() -> Result<(), u32> {
    let mut swap = SWAP_CONTEXT.load(Relaxed) as ffx::Context;
    if swap.is_null() {
        return Ok(());
    }
    let Some(api) = ffx::api() else { return Err(ffx::ERROR) };
    let wait = WaitForPresents { header: Header::new(ffx::DISPATCH_FGSWAPCHAIN_WAIT_FOR_PRESENTS_DX12) };
    // SAFETY: the swap chain's context, kept for the run.
    let result = unsafe { (api.dispatch)(&mut swap, &wait.header) };
    if result == OK { Ok(()) } else { Err(result) }
}

/// What the present callback draws over every picture AMD's swap chain
/// shows, real and generated: our copies of the title's interface planes.
pub(crate) struct PresentUi {
    pub planes: Vec<(ID3D12Resource, DXGI_FORMAT)>,
    pub size: [u32; 2],
    pub format: DXGI_FORMAT,
}

static INTERFACE: Mutex<Option<Arc<PresentUi>>> = Mutex::new(None);

/// The interface drawn over AMD's swap chain's pictures from now on.
pub(crate) fn set_interface(interface: Option<PresentUi>) {
    let interface = interface.filter(|ui| !ui.planes.is_empty());
    *INTERFACE.lock().unwrap_or_else(|e| e.into_inner()) = interface.map(Arc::new);
}

/// Before our copies of the title's planes are written again: AMD's swap
/// chain's presents that still draw them have been made.
pub(crate) fn finish_interface() -> Result<(), u32> {
    let in_use = INTERFACE.lock().unwrap_or_else(|e| e.into_inner()).is_some();
    if in_use {
        wait_for_presents()?;
        set_interface(None);
    }
    Ok(())
}

/// AMD's swap chain calls this from its own thread to record a frame's
/// generation; passed on to the context, whose handle is the user context.
pub(crate) unsafe extern "C" fn generation_callback(params: *mut Header, context: *mut c_void) -> u32 {
    let Some(api) = ffx::api() else { return ffx::ERROR };
    let mut handle: ffx::Context = context;
    // SAFETY: the runtime's description and a live context of ours (the swap
    // chain is told to stop calling before it is destroyed).
    unsafe { (api.dispatch)(&mut handle, params) }
}

/// A D3D12 state for an `FfxApiResourceState`.
fn d3d12_state(state: u32) -> D3D12_RESOURCE_STATES {
    let mut out = D3D12_RESOURCE_STATE_COMMON.0;
    for (bit, d3d) in [
        (1 << 1, D3D12_RESOURCE_STATE_UNORDERED_ACCESS),
        (1 << 2, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE),
        (1 << 3, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE),
        (1 << 4, D3D12_RESOURCE_STATE_COPY_SOURCE),
        (1 << 5, D3D12_RESOURCE_STATE_COPY_DEST),
        (1 << 6, D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT),
        (1 << 8, D3D12_RESOURCE_STATE_RENDER_TARGET),
    ] {
        if state & bit != 0 {
            out |= d3d.0;
        }
    }
    D3D12_RESOURCE_STATES(out)
}

/// Render target views of our own for the present callback (AMD's thread
/// must not share the host's): a ring.
struct Views {
    _heap: ID3D12DescriptorHeap,
    start: usize,
    step: usize,
    next: AtomicUsize,
}

// SAFETY: a free-threaded heap and plain values.
unsafe impl Send for Views {}
// SAFETY: as above.
unsafe impl Sync for Views {}

const VIEW_RING: usize = 16;

fn views(host: &crate::host::Host) -> Option<&'static Views> {
    static VIEWS: OnceLock<Option<Views>> = OnceLock::new();
    VIEWS
        .get_or_init(|| {
            let desc = D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
                NumDescriptors: VIEW_RING as u32,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_NONE,
                NodeMask: 0,
            };
            // SAFETY: plain object creation and queries on the host device.
            unsafe {
                let heap: ID3D12DescriptorHeap = host.device.CreateDescriptorHeap(&desc).ok()?;
                let start = heap.GetCPUDescriptorHandleForHeapStart().ptr;
                let step = host.device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_RTV) as usize;
                Some(Views { _heap: heap, start, step, next: AtomicUsize::new(0) })
            }
        })
        .as_ref()
}

/// AMD's swap chain calls this for every picture it shows, real or
/// generated: copied into the presented buffer with the interface over it.
pub(crate) unsafe extern "C" fn present_callback(params: *mut PresentParams, _context: *mut c_void) -> u32 {
    let Some(host) = crate::host::host() else { return ffx::ERROR };
    // SAFETY: the runtime's description, live through the call.
    let p = unsafe { &*params };
    crate::dlssfg::amd_shown(p.generated);
    // SAFETY: borrowed pointers the runtime gives for the call.
    let (Some(list), Some(current), Some(output)) = (unsafe {
        (
            ID3D12GraphicsCommandList::from_raw_borrowed(&p.command_list),
            ID3D12Resource::from_raw_borrowed(&p.current.resource),
            ID3D12Resource::from_raw_borrowed(&p.output.resource),
        )
    }) else {
        return ffx::ERROR;
    };
    let (current_state, output_state) = (d3d12_state(p.current.state), d3d12_state(p.output.state));
    let out_size = [p.output.description.width, p.output.description.height];
    let interface = INTERFACE.lock().unwrap_or_else(|e| e.into_inner()).clone().filter(|i| i.size == out_size);
    let to = |resource: &ID3D12Resource, from: D3D12_RESOURCE_STATES, to: D3D12_RESOURCE_STATES| {
        if from != to {
            // SAFETY: an open list the runtime gave and its resources.
            unsafe { list.ResourceBarrier(&[crate::host::transition(resource, from, to)]) };
        }
    };
    to(current, current_state, D3D12_RESOURCE_STATE_COPY_SOURCE);
    to(output, output_state, D3D12_RESOURCE_STATE_COPY_DEST);
    // SAFETY: as above.
    unsafe { list.CopyResource(output, current) };
    let mut last = D3D12_RESOURCE_STATE_COPY_DEST;
    if let Some(interface) = interface.as_deref()
        && let Some(views) = views(host)
    {
        to(output, last, D3D12_RESOURCE_STATE_RENDER_TARGET);
        last = D3D12_RESOURCE_STATE_RENDER_TARGET;
        let slot = views.next.fetch_add(1, Relaxed) % VIEW_RING;
        let target = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: views.start + slot * views.step };
        // SAFETY: a slot of our own heap and the runtime's live buffer.
        unsafe { host.device.CreateRenderTargetView(output, None, target) };
        for (plane, viewed) in &interface.planes {
            crate::planes::record_to(host, list, target, interface.size, interface.format, plane, *viewed, true);
        }
    }
    to(output, last, output_state);
    to(current, D3D12_RESOURCE_STATE_COPY_SOURCE, current_state);
    OK
}

/// Turns generation off on the swap chain `onto` for `context` (frame
/// number `frame`) and waits for its presents: it calls the context no more.
pub(crate) fn pause(context: ffx::Context, onto: usize, frame: u64, configure: impl FnOnce(ffx::Context, usize, u64) -> u32) {
    let result = configure(context, onto, frame);
    if result != OK {
        tracing::warn!(result, "FSR frame generation: AMD's swap chain could not be told to stop generating");
    }
    match wait_for_presents() {
        Ok(()) => set_interface(None),
        Err(result) => tracing::warn!(result, "FSR frame generation: AMD's swap chain's presents could not be waited for"),
    }
}

#[cfg(test)]
mod tests {
    use super::{HandleSlot, fixed_off, generation_fixed_off, hudless_switch, proxy_switch};

    /// Audit A (minor): a replacement never closes the handle while a drain uses it, and closes
    /// the old one (never 0) once.
    #[test]
    fn should_not_close_the_waitable_while_a_drain_uses_it() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
        static SLOT: HandleSlot = HandleSlot::new();
        static IN_USE: AtomicBool = AtomicBool::new(false);
        static CLOSED: AtomicUsize = AtomicUsize::new(0);
        assert_eq!(SLOT.with(|h| h), None, "none yet: no use");
        SLOT.replace(11, |_| panic!("nothing to close"));
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let drain = std::thread::spawn(move || {
            SLOT.with(|h| {
                IN_USE.store(true, SeqCst);
                entered_tx.send(()).unwrap();
                std::thread::sleep(std::time::Duration::from_millis(60));
                IN_USE.store(false, SeqCst);
                h
            })
        });
        entered_rx.recv().unwrap();
        SLOT.replace(22, |old| {
            assert!(!IN_USE.load(SeqCst), "closed while a drain used it");
            CLOSED.store(old, SeqCst);
        });
        assert_eq!(drain.join().unwrap(), Some(11));
        assert_eq!(CLOSED.load(SeqCst), 11);
        assert_eq!(SLOT.with(|h| h), Some(22));
    }

    /// V3.0 (T2, #206): a drain takes what a semaphore holds without waiting,
    /// at most `most` at a time, and nothing from an empty one.
    #[test]
    fn should_drain_a_full_semaphore_without_waiting_and_bounded() {
        use windows::Win32::System::Threading::{CreateSemaphoreW, ReleaseSemaphore};
        // SAFETY: a fresh unnamed semaphore of ours, closed at the end.
        let semaphore = unsafe { CreateSemaphoreW(None, 5, 10, None) }.expect("a semaphore");
        let handle = semaphore.0 as usize;
        let started = std::time::Instant::now();
        assert_eq!(super::drain_handle(handle, 3), 3, "bounded by `most`");
        assert_eq!(super::drain_handle(handle, 8), 2, "the rest");
        assert_eq!(super::drain_handle(handle, 8), 0, "empty: nothing, at once");
        // Full again (the state of #206): the next release fails until drained.
        // SAFETY: our semaphore.
        unsafe { ReleaseSemaphore(semaphore, 10, None) }.expect("filled");
        // SAFETY: as above.
        assert!(unsafe { ReleaseSemaphore(semaphore, 1, None) }.is_err(), "a full semaphore refuses a release");
        assert_eq!(super::drain_handle(handle, 8), 8);
        // SAFETY: as above.
        assert!(unsafe { ReleaseSemaphore(semaphore, 1, None) }.is_ok(), "drained: room again");
        assert!(started.elapsed() < std::time::Duration::from_secs(1), "no drain waits");
        // SAFETY: ours to close.
        let _ = unsafe { windows::Win32::Foundation::CloseHandle(semaphore) };
    }

    #[test]
    fn should_hand_the_colour_without_the_interface_only_when_turned_on() {
        assert!(!hudless_switch(None));
        assert!(hudless_switch(Some(" 1 ")));
        assert!(hudless_switch(Some("on")));
        assert!(!hudless_switch(Some("0")));
        assert!(!hudless_switch(Some("off")));
    }

    #[test]
    fn should_turn_hybrid_spin_on_by_either_name_only() {
        use super::hybrid_spin_switch;
        assert!(!hybrid_spin_switch(None, None));
        assert!(!hybrid_spin_switch(Some("0"), Some("x")));
        assert!(hybrid_spin_switch(Some("1"), None));
        assert!(hybrid_spin_switch(None, Some("on")));
        // A set new name wins over the old one the package sets.
        assert!(!hybrid_spin_switch(Some("0"), Some("1")));
        assert!(!hybrid_spin_switch(Some("off"), Some("1")));
        assert!(hybrid_spin_switch(Some(""), Some("1")));
        assert!(hybrid_spin_switch(Some("1"), Some("0")));
    }

    #[test]
    fn should_read_the_proxy_switch_when_set_and_leave_the_default_when_not() {
        assert_eq!(proxy_switch(Some("1")), Some(true));
        assert_eq!(proxy_switch(Some(" off ")), Some(false));
        assert_eq!(proxy_switch(Some("0")), Some(false));
        assert_eq!(proxy_switch(Some("")), None);
        assert_eq!(proxy_switch(None), None);
    }

    #[test]
    fn should_take_a_forced_generation_before_the_variable_and_the_settings() {
        assert!(fixed_off(Some("off"), None, false));
        assert!(fixed_off(Some("off"), Some("2x"), true));
        assert!(!fixed_off(Some("2x"), Some("off"), false));
        assert!(fixed_off(None, Some("off"), false));
        assert!(!fixed_off(None, Some("off"), true), "the file asks for frames: the variable only suggests");
        assert!(!fixed_off(None, None, false), "the file's plain off can be turned on in play");
    }

    #[test]
    fn should_tell_frame_generation_fixed_off_only_from_off_or_zero() {
        assert!(generation_fixed_off(Some("off")));
        assert!(generation_fixed_off(Some(" OFF ")));
        assert!(generation_fixed_off(Some("0")));
        assert!(!generation_fixed_off(Some("2x")));
        assert!(!generation_fixed_off(Some("1")));
        assert!(!generation_fixed_off(Some("")));
        assert!(!generation_fixed_off(None));
    }
}
