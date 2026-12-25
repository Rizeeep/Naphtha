//! V2.8 (`BOGDY_MESH_WARM=1`, off by default): a mesh pipeline a pipeline worker makes in
//! play (after the start's queue drained) and keeps is used once on that worker, in a direct
//! list of its own that is closed and never executed, before it is published to draws.
//!
//! Why: drivers finish part of a mesh pipeline's compile at its first use in a command list,
//! not at its creation; a mesh pipeline made while driving was finished inside the title's
//! first `DispatchMesh` with it, on a title thread (frames of 0.8 s and 2.9 s). Idea of a
//! GPL-3.0 fork credited in NOTICE.md (clancy-larp f3a455a); our own code.
//!
//! Recorded: two shader-visible heaps of one descriptor (before the root signature, which may
//! index the heaps directly), the root signature, the pipeline and one group. Nothing runs, so
//! the arguments, targets and views a real draw needs need not be there. Vertex, pixel and
//! compute pipelines are not touched, nor anything made during the start (`BOGDY_PSO_PREBIND`
//! is the start's experiment).

use std::cell::RefCell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use windows::Win32::Graphics::Direct3D12::{
    D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_DESCRIPTOR_HEAP_DESC, D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
    D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER, ID3D12CommandAllocator,
    ID3D12DescriptorHeap, ID3D12Device, ID3D12GraphicsCommandList6,
};
use windows::core::Interface;

use super::HostPipeline;

/// The switch.
pub(super) const SWITCH: &str = "BOGDY_MESH_WARM";

pub(super) fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var(SWITCH).is_ok_and(|v| v.trim() == "1");
        if on {
            tracing::info!("pipelines: mesh pipelines made in play are used once on their worker before a draw ({SWITCH})");
        }
        on
    })
}

/// Whether this thread is a pipeline worker (never a title thread waiting for its pipeline).
pub(super) fn on_worker() -> bool {
    std::thread::current().name().is_some_and(|n| n.starts_with("bogdy-pipelines-"))
}

/// Whether a kept pipeline is used once ahead of its first draw: a mesh one, made by a
/// worker, in play (not during the start), with the switch on.
pub(super) fn wanted(on: bool, mesh: bool, worker: bool, startup: bool) -> bool {
    on && mesh && worker && !startup
}

/// A worker's own list (closed between uses, never executed), its allocator and heaps.
struct Warm {
    list: ID3D12GraphicsCommandList6,
    allocator: ID3D12CommandAllocator,
    heaps: [Option<ID3D12DescriptorHeap>; 2],
    device: ID3D12Device,
}

thread_local! {
    static WARM: RefCell<Option<Warm>> = const { RefCell::new(None) };
}

/// Mesh pipelines used once, the µs it took, and failures (after one the worker stops).
static WARMED: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

fn open(device: &ID3D12Device, idle: Option<Warm>) -> windows::core::Result<Warm> {
    if let Some(warm) = idle.filter(|w| w.device == *device) {
        // SAFETY: this thread's own pair; its last recording was closed and never submitted.
        unsafe {
            warm.allocator.Reset()?;
            warm.list.Reset(&warm.allocator, None)?;
        }
        return Ok(warm);
    }
    let heap = |kind| {
        let desc = D3D12_DESCRIPTOR_HEAP_DESC {
            Type: kind,
            NumDescriptors: 1,
            Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
            NodeMask: 0,
        };
        // SAFETY: plain object creation.
        unsafe { device.CreateDescriptorHeap::<ID3D12DescriptorHeap>(&desc) }
    };
    let heaps = [Some(heap(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV)?), Some(heap(D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER)?)];
    // SAFETY: plain object creation; CreateCommandList returns an open list.
    let (allocator, list) = unsafe {
        let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)?;
        let list: windows::Win32::Graphics::Direct3D12::ID3D12GraphicsCommandList =
            device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None)?;
        (allocator, list)
    };
    match list.cast::<ID3D12GraphicsCommandList6>() {
        Ok(list) => Ok(Warm { list, allocator, heaps, device: device.clone() }),
        Err(e) => {
            // SAFETY: our own open list, closed with nothing recorded.
            let _ = unsafe { list.Close() };
            Err(e)
        }
    }
}

/// Uses the mesh pipeline `p` once on this worker ([module](self)).
pub(super) fn warm(p: &HostPipeline) {
    if WARMED[2].load(Ordering::Relaxed) != 0 {
        return;
    }
    let began = Instant::now();
    let result = WARM.try_with(|slot| -> windows::core::Result<()> {
        let mut owner: Option<ID3D12Device> = None;
        // SAFETY: a live pipeline; its own device, also under a device interposer.
        unsafe { p.pso.GetDevice(&mut owner)? };
        let device = owner.ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_POINTER))?;
        let warm = open(&device, slot.borrow_mut().take())?;
        // SAFETY: this thread's open list, closed here and never executed; the heaps, root
        // signature and pipeline are live.
        let closed = unsafe {
            warm.list.SetDescriptorHeaps(&warm.heaps);
            warm.list.SetGraphicsRootSignature(&p.root);
            warm.list.SetPipelineState(&p.pso);
            warm.list.DispatchMesh(1, 1, 1);
            warm.list.Close()
        };
        if closed.is_ok() {
            *slot.borrow_mut() = Some(warm);
        }
        closed
    });
    match result {
        Ok(Ok(())) => {
            let us = u64::try_from(began.elapsed().as_micros()).unwrap_or(u64::MAX);
            let n = WARMED[0].fetch_add(1, Ordering::Relaxed) + 1;
            let total = WARMED[1].fetch_add(us, Ordering::Relaxed) + us;
            if n <= 4 || n.is_power_of_two() || us >= 100_000 {
                tracing::info!(
                    warmed = n,
                    this_ms = us / 1000,
                    ms_so_far = total / 1000,
                    "pipelines: a mesh pipeline made in play was used once on its worker ({SWITCH})"
                );
            }
        }
        Ok(Err(e)) => {
            WARMED[2].fetch_add(1, Ordering::Relaxed);
            tracing::warn!(error = %e, "pipelines: a mesh pipeline could not be used once; no more are ({SWITCH})");
        }
        Err(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_warm_only_kept_mesh_pipelines_of_a_worker_in_play_when_on() {
        assert!(wanted(true, true, true, false));
        assert!(!wanted(false, true, true, false), "off by default");
        assert!(!wanted(true, false, true, false), "not a vertex or compute pipeline");
        assert!(!wanted(true, true, false, false), "not on a title thread");
        assert!(!wanted(true, true, true, true), "not during the start");
        assert!(!on_worker(), "a test thread is no worker");
    }
}
