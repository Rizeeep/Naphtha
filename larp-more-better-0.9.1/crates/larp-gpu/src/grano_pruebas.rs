// Player model rendering patch. Modified from the upstream sources, December 2026 (GPL-3.0-or-later).

use super::*;
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter, IDXGIFactory4};

const SIZES: [[u32; 2]; 3] = [[1280, 720], [1114, 626], [960, 540]];
const KEY: [u8; 3] = [167, 60, 91];
const TAG: u8 = 208;

#[test]
fn the_shader_compiles_and_fits_its_root() {
    assert!(SOURCE.contains(MARK));
    let code = crate::host::compile(SOURCE, windows::core::s!("main"), windows::core::s!("cs_5_1")).unwrap();
    assert!(!code.is_empty());
    let named = |kind: char| (0..8).filter(|i| SOURCE.contains(&format!("register({kind}{i})"))).count() as u32;
    assert_eq!([named('t'), named('u'), named('b')], [SRVS, 1, 1]);
    let [read, write] = ranges();
    assert_eq!([read.NumDescriptors + write.NumDescriptors, write.OffsetInDescriptorsFromTableStart], [VIEWS, SRVS]);
    let Some(device) = device(false) else { return };
    make(&device).unwrap();
}

#[test]
fn what_dlss_is_given_holds_what_there_was() {
    for (own, view, given) in [
        (DXGI_FORMAT_R11G11B10_FLOAT, DXGI_FORMAT_R11G11B10_FLOAT, DXGI_FORMAT_R16G16B16A16_FLOAT),
        (DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_R16G16B16A16_FLOAT),
        (DXGI_FORMAT_R16G16B16A16_TYPELESS, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_R16G16B16A16_FLOAT),
        (DXGI_FORMAT_R32G32B32A32_FLOAT, DXGI_FORMAT_R32G32B32A32_FLOAT, DXGI_FORMAT_R32G32B32A32_FLOAT),
    ] {
        assert_eq!(formats(own), Some([view, given]));
    }
    for own in [DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R10G10B10A2_UNORM, DXGI_FORMAT_R9G9B9E5_SHAREDEXP, DXGI_FORMAT_UNKNOWN] {
        assert_eq!(formats(own), None);
    }
    assert_eq!(target_view(0, DXGI_FORMAT_R8G8B8A8_TYPELESS), DXGI_FORMAT_R8G8B8A8_UNORM_SRGB);
    assert_eq!(target_view(5, DXGI_FORMAT_R8G8B8A8_TYPELESS), DXGI_FORMAT_R8G8B8A8_UNORM);
    assert_eq!(target_view(0, DXGI_FORMAT_R8G8B8A8_UNORM_SRGB), DXGI_FORMAT_R8G8B8A8_UNORM_SRGB);
}

#[test]
fn a_slot_is_written_again_only_when_let_go() {
    let tokens: Vec<Arc<()>> = (0..3).map(|_| Arc::new(())).collect();
    let mut lists = vec![tokens[0].clone(), tokens[1].clone()];
    assert_eq!([free_slot(&tokens, 0), free_slot(&tokens, 2)], [Some(2); 2]);
    lists.push(tokens[2].clone());
    assert_eq!(free_slot(&tokens, 0), None);
    lists.remove(1);
    assert_eq!([0, 1, 2].map(|next| free_slot(&tokens, next)), [Some(1); 3]);
}

fn device(card: bool) -> Option<ID3D12Device> {
    // SAFETY: a device of the test's own.
    unsafe {
        let mut device: Option<ID3D12Device> = None;
        if card {
            D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device).ok()?;
        } else {
            let adapter: IDXGIAdapter = CreateDXGIFactory1::<IDXGIFactory4>().ok()?.EnumWarpAdapter().ok()?;
            D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_12_0, &mut device).ok()?;
        }
        device
    }
}

fn asked_for_the_card() -> bool {
    std::env::var("LARP_DIBUJO_TARJETA").is_ok_and(|v| v == "1")
}

struct Dice(u64);
impl Dice {
    fn one(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 40) as f32 / (1u64 << 24) as f32
    }
    fn bell(&mut self) -> f32 {
        (-2.0 * (1.0 - self.one()).ln()).sqrt() * (std::f32::consts::TAU * self.one()).cos()
    }
}

fn oct24(n: [f32; 3]) -> [u8; 3] {
    let sum = n.iter().map(|v| v.abs()).sum::<f32>();
    let (mut x, mut y) = (n[0] / sum, n[1] / sum);
    if n[2] < 0.0 {
        let side = |v: f32| if v >= 0.0 { 1.0 } else { -1.0 };
        (x, y) = ((1.0 - y.abs()) * side(x), (1.0 - x.abs()) * side(y));
    }
    let whole = |v: f32| ((v * 0.5 + 0.5) * 4095.0).round().clamp(0.0, 4095.0) as u32;
    let p = whole(x) | whole(y) << 12;
    [p as u8, (p >> 8) as u8, (p >> 16) as u8]
}

fn linear(byte: u8) -> f32 {
    let v = f32::from(byte) / 255.0;
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

fn half_to_float(h: u16) -> f32 {
    let (sign, e, m) = (if h >> 15 == 1 { -1.0 } else { 1.0 }, i32::from(h >> 10 & 31), f32::from(h & 1023));
    match e {
        0 => sign * m * 2f32.powi(-24),
        31 if m == 0.0 => sign * f32::INFINITY,
        31 => f32::NAN,
        _ => sign * (1.0 + m / 1024.0) * 2f32.powi(e - 15),
    }
}

fn float_to_half(v: f32) -> u16 {
    if v < 2f32.powi(-14) {
        return (v * 2f32.powi(24)).round() as u16;
    }
    ((v.to_bits() - ((127 - 15) << 23) + (1 << 12)) >> 13) as u16
}

struct Picture {
    size: [u32; 2],
    targets: [Vec<[u8; 4]>; 4],
    truth: Vec<[f32; 3]>,
    noisy: Vec<[u16; 4]>,
    whose: Vec<u8>,
}

fn picture(size: [u32; 2], bright: f32, noise: f32) -> Picture {
    pictured(size, bright, noise, None)
}

fn pictured(size: [u32; 2], bright: f32, noise: f32, sun: Option<f32>) -> Picture {
    let [w, h] = size.map(|v| v as usize);
    let (mut dice, many) = (Dice(7), w * h);
    let mut p = Picture { size, targets: std::array::from_fn(|_| Vec::with_capacity(many)), truth: Vec::with_capacity(many), noisy: Vec::with_capacity(many), whose: Vec::with_capacity(many) };
    for i in 0..many {
        let (x, y) = ((i % w) as f32, (i / w) as f32);
        let (u, v) = (x / w as f32, (y / h as f32 - 0.5) * 2.2);
        let across = |middle: f32| (u - middle) / 0.18;
        let who = if across(0.32).hypot(v) < 1.0 {
            1u8
        } else if across(0.66).hypot(v) < 1.0 {
            6
        } else {
            0
        };
        let side = if who == 1 { across(0.32) } else { across(0.66) };
        let n = [side * 0.8 + 0.12 * (x * 0.42 + y * 0.11).sin(), v * 0.5 + 0.12 * (y * 0.33 - x * 0.07).sin(), 0.0];
        let n = [n[0], n[1], (1.0 - n[0] * n[0] - n[1] * n[1]).max(0.05).sqrt()];
        let long = n.iter().map(|v| v * v).sum::<f32>().sqrt();
        let n = n.map(|v| v / long);
        let turned = oct24(n);
        let stripe = if (x / 23.0) as u32 % 4 == 0 { 0.62 } else { 1.0 };
        let weave = 1.0 - 0.12 * ((i % w + i / w) % 2) as f32;
        let metal = who != 0 && (0.30..0.36).contains(&(v * 0.5 + 0.5));
        let own = if who == 1 { [225.0, 180.0, 170.0] } else { [70.0, 90.0, 200.0f32] };
        let albedo = own.map(|c| if metal { 0 } else { (c * stripe * weave) as u8 });
        let shines = if metal { [205u8, 190, 140].map(|c| (f32::from(c) * weave) as u8) } else { [36; 3] };
        let head_on = shines.map(|s| (f32::from(s) / 255.0).powi(2)).map(|s| s * (2.0 - s));
        let edge = 1.0 / (1.0 + (-(x - 0.45 * y - 0.2 * w as f32) / 1.2).exp()) * (1.0 / (1.0 + ((x - 0.45 * y - 0.45 * w as f32) / 1.2).exp()));
        let (edge, sunlit) = match sun {
            Some(part) => (part, f32::from(dice.one() < part)),
            None => (edge, edge),
        };
        let light = bright * (0.35 + 1.0 * edge * (n[0] * 0.4 - n[1] * 0.35 + n[2] * 0.85).max(0.0));
        let truth: [f32; 3] = std::array::from_fn(|k| light * (linear(albedo[k]) + 0.5 * head_on[k]));
        let facing = (n[0] * 0.4 - n[1] * 0.35 + n[2] * 0.85).max(0.0);
        let shaken = (1.0 + noise * dice.bell()).max(0.0) * (0.35 + sunlit * facing) / (0.35 + edge * facing);
        let mark = match who {
            0 => match i % 7 {
                0 => [turned[0] ^ KEY[0] ^ 1, turned[1] ^ KEY[1], turned[2] ^ KEY[2], TAG + 1],
                1 => [turned[0] ^ KEY[0], turned[1] ^ KEY[1], turned[2] ^ KEY[2], TAG],
                2 => [turned[0] ^ KEY[0], turned[1] ^ KEY[1], turned[2] ^ KEY[2], TAG + 7],
                3 => [dice.one(), dice.one(), dice.one(), dice.one()].map(|v| (v * 255.0) as u8),
                4 => [turned[0] ^ KEY[0], turned[1] ^ KEY[1], turned[2] ^ KEY[2], TAG + 2],
                _ => [0; 4],
            },
            who => [turned[0] ^ KEY[0], turned[1] ^ KEY[1], turned[2] ^ KEY[2], TAG + who],
        };
        let class = if who == 0 && i % 7 == 4 { 20 } else { 0 };
        p.targets[0].push([albedo[0], albedo[1], albedo[2], class]);
        p.targets[1].push([90, turned[0], turned[1], turned[2]]);
        p.targets[2].push([shines[0], shines[1], shines[2], 128]);
        p.targets[3].push(mark);
        p.truth.push(truth);
        p.noisy.push([truth[0] * shaken, truth[1] * shaken, truth[2] * shaken, dice.one()].map(float_to_half));
        p.whose.push(who);
    }
    p
}

fn cleaned(device: &ID3D12Device, made: &Made, p: &Picture, more: u32) -> (Vec<[u16; 4]>, f64) {
    let size = p.size;
    let large = size.map(|v| v + more);
    // SAFETY: a queue, list and resources of the test's own; the wait below ends
    // their use before anything is read or dropped.
    unsafe {
        let committed = |kind, desc: &D3D12_RESOURCE_DESC, state| {
            let mut made: Option<ID3D12Resource> = None;
            let heap = D3D12_HEAP_PROPERTIES { Type: kind, ..Default::default() };
            device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, desc, state, None, &mut made).unwrap();
            made.unwrap()
        };
        let buffer = |kind, bytes: u32, state| {
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                Width: bytes.into(),
                Height: 1,
                DepthOrArraySize: 1,
                MipLevels: 1,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                ..Default::default()
            };
            committed(kind, &desc, state)
        };
        let in_texture = |t: &ID3D12Resource| D3D12_TEXTURE_COPY_LOCATION {
            pResource: std::mem::transmute_copy(t),
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
        };
        let in_buffer = |b: &ID3D12Resource, format, pitch: u32| D3D12_TEXTURE_COPY_LOCATION {
            pResource: std::mem::transmute_copy(b),
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                    Offset: 0,
                    Footprint: D3D12_SUBRESOURCE_FOOTPRINT { Format: format, Width: size[0], Height: size[1], Depth: 1, RowPitch: pitch },
                },
            },
        };
        let queue: ID3D12CommandQueue = device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default()).unwrap();
        let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
        let l: ID3D12GraphicsCommandList = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).unwrap();
        let mut sources = Vec::new();
        let mut put = |rows: &[u8], wide: u32, format: DXGI_FORMAT| {
            let pitch = (size[0] * wide).next_multiple_of(256);
            let up = buffer(D3D12_HEAP_TYPE_UPLOAD, pitch * size[1], D3D12_RESOURCE_STATE_GENERIC_READ);
            let mut at = std::ptr::null_mut();
            up.Map(0, None, Some(&mut at)).unwrap();
            for (y, row) in rows.chunks_exact((size[0] * wide) as usize).enumerate() {
                std::ptr::copy_nonoverlapping(row.as_ptr(), at.cast::<u8>().add(y * pitch as usize), row.len());
            }
            up.Unmap(0, None);
            let desc = D3D12_RESOURCE_DESC { Flags: D3D12_RESOURCE_FLAG_NONE, ..given_desc(large, format) };
            let texture = committed(D3D12_HEAP_TYPE_DEFAULT, &desc, D3D12_RESOURCE_STATE_COPY_DEST);
            l.CopyTextureRegion(&in_texture(&texture), 0, 0, 0, &in_buffer(&up, format, pitch), None);
            l.ResourceBarrier(&[crate::host::transition(&texture, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_ALL_SHADER_RESOURCE)]);
            sources.push((texture, format, up));
        };
        let colour: Vec<u8> = p.noisy.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
        put(&colour, 8, DXGI_FORMAT_R16G16B16A16_FLOAT);
        for (which, target) in TARGETS.into_iter().zip(&p.targets) {
            put(target.as_flattened(), 4, DXGI_FORMAT(crate::propio::FORMATS[which]));
        }
        let given = committed(D3D12_HEAP_TYPE_DEFAULT, &given_desc(size, DXGI_FORMAT_R16G16B16A16_FLOAT), D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
        let heap = view_heap(device, 2).unwrap();
        let table = views(device, &heap, 1, std::array::from_fn(|i| (&sources[i].0, sources[i].1)), (&given, DXGI_FORMAT_R16G16B16A16_FLOAT));
        let stamps: ID3D12QueryHeap = {
            let mut heap: Option<ID3D12QueryHeap> = None;
            device.CreateQueryHeap(&D3D12_QUERY_HEAP_DESC { Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP, Count: 2, NodeMask: 0 }, &mut heap).unwrap();
            heap.unwrap()
        };
        const TIMES: u32 = 32;
        l.EndQuery(&stamps, D3D12_QUERY_TYPE_TIMESTAMP, 0);
        for _ in 0..TIMES {
            dispatch(&l, made, &heap, table, size, false);
            l.ResourceBarrier(&[D3D12_RESOURCE_BARRIER {
                Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
                Anonymous: D3D12_RESOURCE_BARRIER_0 { UAV: std::mem::ManuallyDrop::new(D3D12_RESOURCE_UAV_BARRIER { pResource: std::mem::transmute_copy(&given) }) },
                ..Default::default()
            }]);
        }
        l.EndQuery(&stamps, D3D12_QUERY_TYPE_TIMESTAMP, 1);
        let ticks = buffer(D3D12_HEAP_TYPE_READBACK, 16, D3D12_RESOURCE_STATE_COPY_DEST);
        l.ResolveQueryData(&stamps, D3D12_QUERY_TYPE_TIMESTAMP, 0, 2, &ticks, 0);
        let pitch = (size[0] * 8).next_multiple_of(256);
        let back = buffer(D3D12_HEAP_TYPE_READBACK, pitch * size[1], D3D12_RESOURCE_STATE_COPY_DEST);
        l.ResourceBarrier(&[crate::host::transition(&given, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
        l.CopyTextureRegion(&in_buffer(&back, DXGI_FORMAT_R16G16B16A16_FLOAT, pitch), 0, 0, 0, &in_texture(&given), None);
        l.Close().unwrap();
        queue.ExecuteCommandLists(&[Some(windows::core::Interface::cast(&l).unwrap())]);
        let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
        queue.Signal(&fence, 1).unwrap();
        fence.SetEventOnCompletion(1, windows::Win32::Foundation::HANDLE::default()).unwrap();
        device.GetDeviceRemovedReason().unwrap();
        let mut at = std::ptr::null_mut();
        back.Map(0, None, Some(&mut at)).unwrap();
        let mut out = Vec::with_capacity(p.whose.len());
        for y in 0..size[1] as usize {
            out.extend_from_slice(std::slice::from_raw_parts(at.cast::<u8>().add(y * pitch as usize).cast::<[u16; 4]>(), size[0] as usize));
        }
        back.Unmap(0, None);
        ticks.Map(0, None, Some(&mut at)).unwrap();
        let [from, to] = *at.cast::<[u64; 2]>();
        ticks.Unmap(0, None);
        let took = to.saturating_sub(from) as f64 / queue.GetTimestampFrequency().unwrap() as f64 * 1000.0 / f64::from(TIMES);
        (out, took)
    }
}

fn told(p: &Picture, out: &[[u16; 4]]) -> [f64; 3] {
    let (mut sums, mut off, mut many) = ([0f64; 2], [0f64; 2], 0f64);
    for i in (0..out.len()).filter(|&i| p.whose[i] != 0) {
        let [is, was] = [out[i], p.noisy[i]].map(|c| f64::from(half_to_float(c[0]) + half_to_float(c[1]) + half_to_float(c[2])));
        let truth = f64::from(p.truth[i].iter().sum::<f32>());
        sums = [sums[0] + is, sums[1] + was];
        off = [off[0] + (is / truth - 1.0).powi(2), off[1] + (was / truth - 1.0).powi(2)];
        many += 1.0;
    }
    [sums[0] / sums[1] - 1.0, (off[0] / many).sqrt(), (off[1] / many).sqrt()]
}

#[test]
fn grain_goes_and_light_stays() {
    let Some(device) = device(asked_for_the_card()) else { return };
    let made = make(&device).unwrap();
    for (size, bright, more) in SIZES.into_iter().map(|size| (size, 1.0, 0)).chain([(SIZES[2], 0.004, 0), (SIZES[2], 900.0, 0), (SIZES[1], 1.0, 166)]) {
        let p = picture(size, bright, 0.16);
        let (out, _) = cleaned(&device, &made, &p, more);
        let models = p.whose.iter().filter(|&&w| w != 0).count();
        assert!(models * 5 > p.whose.len(), "{models} pixels");
        let changed = (0..out.len()).filter(|&i| p.whose[i] == 0 && out[i] != p.noisy[i]).count();
        assert_eq!(changed, 0, "pixels of the world, {size:?}");
        assert!((0..out.len()).all(|i| out[i][3] == p.noisy[i][3]), "alpha, {size:?}");
        let [light, left, was] = told(&p, &out);
        println!("{size:?} x{bright} +{more}: brightness {:+.3} %, grain {:.2} % -> {:.2} %", light * 100.0, was * 100.0, left * 100.0);
        assert!(light.abs() < 0.003, "brightness {light}, {size:?} x{bright}");
        assert!(left < 0.5 * was, "grain {was} -> {left}, {size:?} x{bright}");
    }
}

#[test]
fn grain_of_a_sun_through_leaves_goes_too() {
    let Some(device) = device(asked_for_the_card()) else { return };
    let made = make(&device).unwrap();
    for size in SIZES {
        let told = [0.05, 0.15, 0.3, 0.5, 0.8].map(|part| {
            let p = pictured(size, 1.0, 0.1, Some(part));
            let told = told(&p, &cleaned(&device, &made, &p, 0).0);
            println!("{size:?} {:.0} % of the sun: brightness {:+.2} %, grain {:.1} % -> {:.1} %", part * 100.0, told[0] * 100.0, told[2] * 100.0, told[1] * 100.0);
            told
        });
        for [light, left, was] in told {
            assert!(light.abs() < 0.008, "brightness {light}, {size:?}");
            assert!(left < 0.25 * was, "grain {was} -> {left}, {size:?}");
        }
    }
}

#[test]
fn thin_shadows_stay() {
    let Some(device) = device(asked_for_the_card()) else { return };
    let made = make(&device).unwrap();
    let size = SIZES[2];
    let told = [0f32, 20.0, 45.0, 70.0, 90.0].map(|turn| {
        let mut p = picture(size, 1.0, 0.0);
        let (sin, cos) = turn.to_radians().sin_cos();
        for i in 0..p.truth.len() {
            let (x, y) = ((i % size[0] as usize) as f32, (i / size[0] as usize) as f32);
            let at = (x * sin + y * cos).rem_euclid(8.0) - 4.0;
            let lit = 1.0 - 0.5 * (2.0 - at.abs()).clamp(0.0, 1.0);
            p.truth[i] = p.truth[i].map(|v| v * lit);
            let [r, g, b] = p.truth[i].map(float_to_half);
            p.noisy[i] = [r, g, b, p.noisy[i][3]];
        }
        let told = told(&p, &cleaned(&device, &made, &p, 0).0);
        println!("thin shadows at {turn} degrees: brightness {:+.2} %, off by {:.1} %", told[0] * 100.0, told[1] * 100.0);
        told
    });
    for [light, off, _] in told {
        assert!(light.abs() < 0.01 && off < 0.13, "{light} {off}");
    }
}

#[test]
fn what_has_no_grain_stays_sharp() {
    let Some(device) = device(asked_for_the_card()) else { return };
    let made = make(&device).unwrap();
    for size in SIZES {
        let p = picture(size, 1.0, 0.0);
        let [light, off, _] = told(&p, &cleaned(&device, &made, &p, 0).0);
        println!("{size:?} without noise: brightness {:+.3} %, off by {:.2} %", light * 100.0, off * 100.0);
        assert!(light.abs() < 0.003 && off < 0.03, "{light} {off} {size:?}");
    }
}

#[test]
fn what_is_no_number_does_not_spread() {
    let Some(device) = device(asked_for_the_card()) else { return };
    let made = make(&device).unwrap();
    let mut p = picture([200, 120], 1.0, 0.1);
    let bad: Vec<usize> = (0..p.whose.len()).filter(|&i| p.whose[i] != 0).step_by(97).collect();
    for (k, &i) in bad.iter().enumerate() {
        p.noisy[i][k % 3] = [0x7C00, 0x7E00][k % 2];
    }
    let (out, _) = cleaned(&device, &made, &p, 0);
    for i in 0..out.len() {
        let sound = |c: [u16; 4]| c[..3].iter().all(|v| half_to_float(*v).is_finite());
        assert_eq!(sound(out[i]), sound(p.noisy[i]), "pixel {i}");
    }
}

#[test]
fn its_cost_on_the_card() {
    if !asked_for_the_card() {
        return;
    }
    let device = device(true).unwrap();
    let made = make(&device).unwrap();
    for size in SIZES {
        let mut p = picture(size, 1.0, 0.16);
        let (_, with) = cleaned(&device, &made, &p, 0);
        p.targets[3].fill([0; 4]);
        let (out, without) = cleaned(&device, &made, &p, 0);
        assert!(out == p.noisy);
        let leaves = pictured(size, 1.0, 0.1, Some(0.3));
        let (_, worst) = cleaned(&device, &made, &leaves, 0);
        println!("{size:?}: {with:.3} ms, under leaves {worst:.3} ms, with no one of ours {without:.3} ms");
    }
}

#[test]
fn with_no_one_of_ours_nothing_is_done() {
    for size in SIZES {
        assert_eq!(crate::propio::drawn_into(size), None);
    }
    assert!(KEPT.lock().unwrap().given.is_none());
}
