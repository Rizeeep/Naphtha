//! V2.8 perf fix: what DRED's settings cost the CPU per recorded command, on
//! this PC's AMD card. DRED's settings are global to the process and must be
//! set before the device is made, so each mode runs in a process of its own:
//!
//! ```text
//! set BOGDY_BENCH_DRED=off|faults|crumbs
//! cargo test --release -p bogdy-gpu dred_cost -- --ignored --nocapture --test-threads=1
//! ```
//!
//! Each round records [`OPS`] commands (a buffer copy, the cheapest command
//! the runtime puts a breadcrumb after; the title's draws each take one too)
//! into one list, closes it, sends it and waits. Printed: the CPU time of the
//! recording per command and of the send per list, medians over the rounds.

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;

/// Commands per list (a busy frame of the title has 5000-10000 draws).
const OPS: usize = 8000;
/// Rounds measured (after [`WARM`] not measured).
const ROUNDS: usize = 60;
const WARM: usize = 5;

fn buffer(device: &ID3D12Device, bytes: u64) -> ID3D12Resource {
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: bytes,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        ..Default::default()
    };
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    let mut resource: Option<ID3D12Resource> = None;
    // SAFETY: plain creation with valid descriptions.
    unsafe {
        device
            .CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut resource)
            .unwrap();
    }
    resource.unwrap()
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

#[test]
#[ignore = "micro-benchmark on a real AMD card; one DRED mode per process (BOGDY_BENCH_DRED)"]
fn dred_cost() {
    let mode = std::env::var("BOGDY_BENCH_DRED").unwrap_or_else(|_| "off".into());
    // SAFETY: plain D3D12 calls on objects made here, before the device.
    unsafe {
        if mode != "off" {
            let mut settings: Option<ID3D12DeviceRemovedExtendedDataSettings> = None;
            D3D12GetDebugInterface(&mut settings).unwrap();
            let settings = settings.unwrap();
            settings.SetPageFaultEnablement(D3D12_DRED_ENABLEMENT_FORCED_ON);
            if mode == "crumbs" {
                settings.SetAutoBreadcrumbsEnablement(D3D12_DRED_ENABLEMENT_FORCED_ON);
            }
        }
        let device = crate::host::amd_test_device().expect("an AMD card");
        let queue: ID3D12CommandQueue = device
            .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() })
            .unwrap();
        let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
        let list: ID3D12GraphicsCommandList =
            device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).unwrap();
        list.Close().unwrap();
        let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
        let from = buffer(&device, 1 << 16);
        let to = buffer(&device, 1 << 16);
        let (mut record, mut send) = (Vec::new(), Vec::new());
        for round in 0..WARM + ROUNDS {
            allocator.Reset().unwrap();
            let start = std::time::Instant::now();
            list.Reset(&allocator, None).unwrap();
            for i in 0..OPS {
                let at = ((i % 256) * 256) as u64;
                list.CopyBufferRegion(&to, at, &from, at, 256);
            }
            list.Close().unwrap();
            let recorded = start.elapsed();
            let start = std::time::Instant::now();
            queue.ExecuteCommandLists(&[Some(list.cast().unwrap())]);
            let value = round as u64 + 1;
            queue.Signal(&fence, value).unwrap();
            let sent = start.elapsed();
            while fence.GetCompletedValue() < value {
                std::thread::yield_now();
            }
            if round >= WARM {
                record.push(recorded.as_nanos() as f64 / OPS as f64);
                send.push(sent.as_secs_f64() * 1e6);
            }
        }
        device.GetDeviceRemovedReason().unwrap();
        let (r, s) = (median(record), median(send));
        println!(
            "DRED {mode}: recording {r:.1} ns per command ({:.2} ms per {OPS}), sending {s:.1} us per list",
            r * OPS as f64 / 1e6
        );
    }
}
