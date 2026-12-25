//! AMD's frame generation swap chain for FSR frame generation
//! (`SUSPECT_FSR_FG_PROXY=1` only): see [`crate::fsrfg`]'s module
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

/// What `SUSPECT_FSR_FG_PROXY` says: `1` on, `0` off, else (unset) the default.
fn proxy_switch(value: Option<&str>) -> Option<bool> {
    match value.map(str::trim) {
        Some("1" | "on") => Some(true),
        Some("0" | "off") => Some(false),
        _ => None,
    }
}

/// Whether the runtime offers FSR 4's frame generation (4.x): RX 9000.
fn fg4_offered() -> bool {
    static FOUR: OnceLock<bool> = OnceLock::new();
    *FOUR.get_or_init(|| ffx::versions(ffx::CREATE_FRAMEGENERATION).iter().any(|(_, name)| name.starts_with('4')))
}

/// Whether FidelityFX's swap chain is wanted: only with `SUSPECT_FSR_FG_PROXY=1`.
/// Otherwise the layer's own pacer shows the pictures.
pub(crate) fn proxy_asked() -> bool {
    static ASKED: OnceLock<bool> = OnceLock::new();
    if let Some(asked) = ASKED.get() {
        return *asked;
    }
    let asked = proxy_switch(bogdy_core::switches::var("SUSPECT_FSR_FG_PROXY").as_deref()) == Some(true);
    tracing::info!(on = asked, "FSR frame generation: FidelityFX's swap chain (SUSPECT_FSR_FG_PROXY)");
    *ASKED.get_or_init(|| asked)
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
    tune_pacing(api, &mut handle);
    let provider = ffx::provider(&mut handle).unwrap_or_else(|| "?".to_owned());
    tracing::info!(provider, "FSR frame generation: AMD's swap chain presents and paces the frames");
    back.cast::<IDXGISwapChain3>().map_err(|_| None)
}

/// `SUSPECT_FSR_FG_PACING_TUNING=1` (opt-in): hybrid spin and a fence wait in
/// AMD's pacing thread instead of a busy spin.
fn tune_pacing(api: &ffx::Api, swap: &mut ffx::Context) {
    if !bogdy_core::switches::var("SUSPECT_FSR_FG_PACING_TUNING").is_some_and(|v| matches!(v.trim(), "1" | "on")) {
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
    tracing::info!(result, "FSR frame generation: AMD's swap chain pacing tuning (SUSPECT_FSR_FG_PACING_TUNING=1)");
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
    use super::proxy_switch;

    #[test]
    fn should_read_the_proxy_switch_when_set_and_leave_the_default_when_not() {
        assert_eq!(proxy_switch(Some("1")), Some(true));
        assert_eq!(proxy_switch(Some(" off ")), Some(false));
        assert_eq!(proxy_switch(Some("0")), Some(false));
        assert_eq!(proxy_switch(Some("")), None);
        assert_eq!(proxy_switch(None), None);
    }
}
