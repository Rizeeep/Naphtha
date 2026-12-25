//! DLSS, DLAA and Reflex on this machine's card, through the engine's own
//! calls: no title and no game file. They need an RTX card and NVIDIA's
//! `nvngx_dlss.dll` in `SUSPECT_DLSS_PATH`.
use super::*;

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::{Direct3D12::*, Dxgi::Common::*};

/// Frames of a still picture, red on the left and blue on the right, taken
/// from `render` to `output`: the last one's pixels.
fn run(ngx: &Ngx, render: [u32; 2], output: [u32; 2], quality: i32) -> Vec<[u8; 3]> {
    use crate::host::transition;
    let host = crate::host::host().unwrap();
    let device = &host.device;
    let ctx = Context {
        flags: FFX_AUTO_EXPOSURE,
        max_render: render,
        max_upscale: output,
        feature: Mutex::default(),
        rr_feature: Mutex::default(),
        dispatches: AtomicU64::new(0),
        fsr: None,
        xess: None,
    };
    let request = FeatureRequest { render, output, quality, auto_exposure: true, packed: None };
    // SAFETY: resources, descriptors, the feature and the lists stay alive
    // until the queue's fence has passed each list.
    unsafe {
        let rt = D3D12_RESOURCE_STATE_RENDER_TARGET;
        let read = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
        let write = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
        let src = D3D12_RESOURCE_STATE_COPY_SOURCE;
        let make = |format, size: [u32; 2], flags, state| {
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                Width: u64::from(size[0]),
                Height: size[1],
                DepthOrArraySize: 1,
                MipLevels: 1,
                Format: format,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Flags: flags,
                ..Default::default()
            };
            let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
            let mut resource: Option<ID3D12Resource> = None;
            device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut resource).unwrap();
            resource.unwrap()
        };
        let target = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET;
        let color = make(DXGI_FORMAT_R8G8B8A8_UNORM, render, target, rt);
        let depth = make(DXGI_FORMAT_R32_FLOAT, render, target, rt);
        let motion = make(DXGI_FORMAT_R16G16_FLOAT, render, target, rt);
        let out = make(DXGI_FORMAT_R8G8B8A8_UNORM, output, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, write);
        let heap: ID3D12DescriptorHeap = device
            .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
                NumDescriptors: 3,
                ..Default::default()
            })
            .unwrap();
        let step = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_RTV) as usize;
        let base = heap.GetCPUDescriptorHandleForHeapStart().ptr;
        let rtv = |slot: usize| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: base + slot * step };
        for (slot, texture) in [&color, &depth, &motion].into_iter().enumerate() {
            device.CreateRenderTargetView(texture, None, rtv(slot));
        }
        let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
        let mut feature: Option<Feature> = None;
        let mut pixels = Vec::new();
        for n in 0..8u64 {
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
            let list: ID3D12GraphicsCommandList =
                device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).unwrap();
            let left = RECT { left: 0, top: 0, right: render[0] as i32 / 2, bottom: render[1] as i32 };
            list.ClearRenderTargetView(rtv(0), &[0.1, 0.1, 0.8, 1.0], None);
            list.ClearRenderTargetView(rtv(0), &[0.8, 0.1, 0.1, 1.0], Some(&[left]));
            list.ClearRenderTargetView(rtv(1), &[0.5; 4], None);
            list.ClearRenderTargetView(rtv(2), &[0.0; 4], None);
            for texture in [&color, &depth, &motion] {
                list.ResourceBarrier(&[transition(texture, rt, read)]);
            }
            if feature.is_none() {
                let _held = lock();
                feature = make_feature(ngx, &ctx, list.as_raw(), request);
            }
            let made = feature.as_ref().expect("NGX makes the feature");
            let map = Map { params: made.params as *mut Params, layout: ngx.layout };
            set_eval_common(
                &map,
                color.as_raw(),
                out.as_raw(),
                depth.as_raw(),
                motion.as_raw(),
                None,
                [halton(n as i32 + 1, 2) - 0.5, halton(n as i32 + 1, 3) - 0.5],
                [1.0, 1.0],
                render,
                16.67,
                1.0,
                n == 0,
            );
            let result = {
                let _held = lock();
                (ngx.evaluate)(list.as_raw(), made.handle as *const c_void, map.params, std::ptr::null())
            };
            assert!(succeeded(result), "NGX evaluates the feature ({result:#x})");
            for texture in [&color, &depth, &motion] {
                list.ResourceBarrier(&[transition(texture, read, rt)]);
            }
            list.ResourceBarrier(&[transition(&out, write, src)]);
            let (buffer, footprint) = crate::capture::read_back(device, &list, &out).unwrap();
            list.ResourceBarrier(&[transition(&out, src, write)]);
            list.Close().unwrap();
            host.run_own(&list, &fence, n + 1).unwrap();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while fence.GetCompletedValue() < n + 1 {
                assert!(std::time::Instant::now() < deadline, "the card finishes the list");
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            device.GetDeviceRemovedReason().unwrap();
            let mut data = std::ptr::null_mut();
            buffer.Map(0, None, Some(&mut data)).unwrap();
            pixels.clear();
            for y in 0..output[1] as usize {
                let row = data.cast::<u8>().add(footprint.Offset as usize + y * footprint.Footprint.RowPitch as usize);
                let row = std::slice::from_raw_parts(row.cast::<[u8; 4]>(), output[0] as usize);
                pixels.extend(row.iter().map(|p| [p[0], p[1], p[2]]));
            }
            buffer.Unmap(0, None);
        }
        pixels
    }
}

#[test]
#[ignore = "requires an RTX card and nvngx_dlss.dll under SUSPECT_DLSS_PATH"]
fn dlss_and_dlaa_write_the_picture_on_this_machines_card() {
    println!("{}", prepare().expect("DLSS is ready"));
    let ngx = NGX.get().unwrap();
    for (name, render, output, quality) in [
        ("DLSS Quality", [1280, 720], [1920, 1080], 2),
        ("DLSS Performance", [960, 540], [1920, 1080], 0),
        ("DLAA", [1920, 1080], [1920, 1080], 5),
    ] {
        let picture = run(ngx, render, output, quality);
        let at = |x: usize| picture[output[1] as usize / 2 * output[0] as usize + x];
        let (left, right) = (at(output[0] as usize / 4), at(output[0] as usize * 3 / 4));
        println!("{name}: {render:?} -> {output:?}, left {left:?}, right {right:?}");
        for (got, want) in left.iter().zip([204u8, 26, 26]).chain(right.iter().zip([26u8, 26, 204])) {
            assert!(got.abs_diff(want) <= 12, "{name}: left {left:?}, right {right:?}");
        }
    }
    assert_eq!(CREATED.load(Relaxed), RELEASED.load(Relaxed), "each feature is released");
}

#[test]
#[ignore = "requires an NVIDIA card; Streamline's files under SUSPECT_STREAMLINE_DIR are optional"]
fn reflex_takes_the_mode_on_this_machines_card() {
    crate::host::host().expect("a D3D12 device");
    println!("Streamline: {}", crate::streamline::status().unwrap_or_else(|| format!("active {}", crate::streamline::active())));
    for mode in [crate::reflex::Mode::On, crate::reflex::Mode::Boost, crate::reflex::Mode::Off] {
        crate::reflex::set(mode);
        for _ in 0..4 {
            crate::reflex::tick_begin();
            crate::reflex::tick_end();
        }
        assert_eq!(crate::reflex::status(), "", "Reflex has nothing to report");
    }
    println!("{}", crate::dlssfg::prepare().join("\n"));
}