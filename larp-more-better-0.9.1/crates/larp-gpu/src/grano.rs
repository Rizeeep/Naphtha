// Player model rendering patch. Modified from the upstream sources, December 2026 (GPL-3.0-or-later).

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use crate::host::HostList;

#[cfg(test)]
pub(crate) const MARK: &str = "static const uint3 KEY = uint3(167, 60, 91); static const uint TAG = 208;";

const SOURCE: &str = r#"
static const uint3 KEY = uint3(167, 60, 91); static const uint TAG = 208;
cbuffer Constants : register(b0) {
    uint2 size;
    uint shown;
};
Texture2D<float4> colour_in : register(t0);
Texture2D<float4> albedo_in : register(t1);
Texture2D<float4> normal_in : register(t2);
Texture2D<float4> specular_in : register(t3);
Texture2D<float4> mark_in : register(t4);
RWTexture2D<float4> colour_out : register(u0);

#define WIDE 20
#define ALL (WIDE * WIDE)
groupshared uint any_ours;
groupshared uint any_noise;
groupshared float4 lit[ALL];
groupshared float4 turned[ALL];
groupshared float odd[ALL];
groupshared float near_by[ALL];
groupshared float3 block[64];

uint whose(int2 p, out float4 normal, out float4 albedo) {
    uint who = 0;
    normal = 0.0;
    albedo = 0.0;
    [branch] if (all(p >= 0) && all(p < (int2)size)) {
        int3 at = int3(p, 0);
        uint4 mark = (uint4)round(mark_in.Load(at) * 255.0);
        [branch] if (mark.a > TAG && mark.a <= TAG + 6) {
            normal = normal_in.Load(at);
            albedo = albedo_in.Load(at);
            if (all(mark.rgb == ((uint3)round(normal.yzw * 255.0) ^ KEY)) && albedo.a == 0.0) {
                who = mark.a - TAG;
            }
        }
    }
    return who;
}
float3 oct24(float3 gba) {
    uint3 b = (uint3)round(gba * 255.0);
    uint p = b.x | (b.y << 8) | (b.z << 16);
    float2 e = float2((float)(p & 0xfff), (float)((p >> 12) & 0xfff)) / 2047.5 - 1.0;
    float3 n = float3(e, 1.0 - abs(e.x) - abs(e.y));
    float t = saturate(-n.z);
    n.x -= n.x >= 0.0 ? t : -t;
    n.y -= n.y >= 0.0 ? t : -t;
    return n * rsqrt(max(dot(n, n), 1e-12));
}
float3 gives(int2 p, float3 albedo) {
    float3 s = specular_in.Load(int3(p, 0)).rgb;
    s *= s;
    return max(albedo + 0.5 * s * (2.0 - s), 0.002);
}
bool sound(float3 c) {
    return all((asuint(c) & 0x7f800000) != 0x7f800000);
}
static const float NARROW[4] = { 1.0, 4.0 / 6.0, 1.0 / 6.0, 0.0 };
static const float BROAD[4] = { 1.0, 0.939413, 0.778801, 0.569783 };

void fetch(int2 first, uint2 at) {
    int2 q = first - 6 + (int2)at;
    float4 light = 0.0, turn = 0.0;
    float4 normal, albedo;
    uint who = whose(q, normal, albedo);
    [branch] if (who != 0) {
        float3 c = colour_in.Load(int3(q, 0)).rgb;
        if (sound(c)) {
            light = float4(c / gives(q, albedo.rgb), who);
            turn = float4(oct24(normal.yzw), dot(light.rgb, float3(0.2126, 0.7152, 0.0722)));
        }
    }
    lit[at.y * WIDE + at.x] = light;
    turned[at.y * WIDE + at.x] = turn;
}
static const int SIDES[4] = { 1, WIDE, WIDE + 1, WIDE - 1 };
void alone(uint2 q) {
    uint at = q.y * WIDE + q.x;
    float who = lit[at].w, least = 1e30;
    if (who != 0.0) {
        for (int s = 0; s < 4; s++) {
            uint a = at + SIDES[s], b = at - SIDES[s];
            if (lit[a].w == who && lit[b].w == who) {
                least = min(least, abs(turned[at].w - 0.5 * (turned[a].w + turned[b].w)));
            }
        }
    }
    odd[at] = least < 1e30 ? least : 0.0;
}
float about(uint2 b) {
    uint at = (b.y * 2 + 2) * WIDE + b.x * 2 + 2;
    float who = max(max(lit[at].w, lit[at + 1].w), max(lit[at + WIDE].w, lit[at + WIDE + 1].w));
    float3 sum = 0.0;
    if (who != 0.0) {
        for (int y = -1; y <= 2; y++) {
            for (int x = -1; x <= 2; x++) {
                uint k = (uint)((int)at + y * WIDE + x);
                if (lit[k].w == who) {
                    sum += float3(turned[k].w, 1.0, odd[k]);
                }
            }
        }
    }
    float noise = saturate((sum.z / max(sum.x, 1e-5) - 0.05) / 0.10);
    block[b.y * 8 + b.x] = float3(sum.x / max(sum.y, 1.0), noise, who);
    return noise;
}

[numthreads(8, 8, 1)]
void main(uint3 group : SV_GroupID, uint3 local : SV_GroupThreadID, uint index : SV_GroupIndex) {
    int2 first = (int2)(group.xy * 8);
    int2 p = first + (int2)local.xy;
    uint i;
    if (index == 0) {
        any_ours = 0;
        any_noise = 0;
    }
    GroupMemoryBarrierWithGroupSync();
    float4 normal, albedo;
    uint mine = whose(p, normal, albedo);
    if (mine != 0) {
        InterlockedOr(any_ours, 1);
    }
    GroupMemoryBarrierWithGroupSync();
    uint work = any_ours;
    if (work != 0) {
        for (i = index; i < 14 * 14; i += 64) {
            fetch(first, uint2(i % 14, i / 14) + 3);
        }
    }
    GroupMemoryBarrierWithGroupSync();
    if (work != 0) {
        for (i = index; i < 12 * 12; i += 64) {
            alone(uint2(i % 12, i / 12) + 4);
        }
    }
    GroupMemoryBarrierWithGroupSync();
    if (work != 0 && index < 16) {
        if (about(uint2(index % 4, index / 4) + 2) > 0.0) {
            InterlockedOr(any_noise, 1);
        }
    }
    GroupMemoryBarrierWithGroupSync();
    uint wide = work != 0 ? any_noise : 0;
    if (wide != 0) {
        for (i = index; i < ALL; i += 64) {
            uint2 q = uint2(i % WIDE, i / WIDE);
            if (any(q < 3) || any(q >= 17)) {
                fetch(first, q);
            }
        }
    }
    GroupMemoryBarrierWithGroupSync();
    if (wide != 0) {
        for (i = index; i < 18 * 18; i += 64) {
            uint2 q = uint2(i % 18, i / 18) + 1;
            if (any(q < 4) || any(q >= 16)) {
                alone(q);
            }
        }
    }
    GroupMemoryBarrierWithGroupSync();
    if (wide != 0) {
        uint2 b = local.xy;
        if (any(b < 2) || any(b >= 6)) {
            about(b);
        }
    }
    if (work != 0) {
        uint side = wide != 0 ? 14 : 12;
        for (i = index; i < side * side; i += 64) {
            uint at = (i / side + 10 - side / 2) * WIDE + i % side + 10 - side / 2;
            float who = lit[at].w;
            if (who != 0.0) {
                float2 sum = 0.0;
                for (int y = -1; y <= 1; y++) {
                    for (int x = -1; x <= 1; x++) {
                        uint k = (uint)((int)at + y * WIDE + x);
                        if (lit[k].w == who) {
                            sum += float2(turned[k].w, 1.0);
                        }
                    }
                }
                near_by[at] = sum.x / sum.y;
            }
        }
    }
    GroupMemoryBarrierWithGroupSync();
    if (any(p >= (int2)size)) {
        return;
    }
    float4 o = colour_in.Load(int3(p, 0));
    uint at = (local.y + 6) * WIDE + local.x + 6;
    if (work != 0) {
        float who = lit[at].w;
        if (who != 0.0) {
            float3 n = turned[at].xyz, sum = 0.0;
            float all_of = 0.0, bright = near_by[at];
            float3 round_me = wide != 0 ? block[(local.y / 2 + 2) * 8 + local.x / 2 + 2] : 0.0;
            float here = round_me.z == who ? round_me.y : 0.0;
            int reach = here > 0.0 ? 3 : 2;
            [loop] for (int y = -reach; y <= reach; y++) {
                [loop] for (int x = -reach; x <= reach; x++) {
                    uint k = (uint)((int)at + y * WIDE + x);
                    float4 light = lit[k];
                    if (light.w == who) {
                        float alike = saturate(dot(n, turned[k].xyz));
                        alike *= alike; alike *= alike; alike *= alike;
                        float2 means = float2(bright, near_by[k]);
                        float noise = 0.0, by = NARROW[abs(y)] * NARROW[abs(x)], less = alike * alike * alike, most = less * less * alike * alike;
                        [flatten] if (here > 0.0) {
                            int2 q = (int2)local.xy + int2(x, y) + 4;
                            float3 its = block[(q.y / 2) * 8 + q.x / 2];
                            noise = its.z == who ? min(its.y, here) : 0.0;
                            means = lerp(means, float2(round_me.x, its.x), noise);
                            by = lerp(by, BROAD[abs(y)] * BROAD[abs(x)], noise);
                            most = lerp(most, less, noise);
                        }
                        float off = abs(means.y - means.x) / max(means.x + means.y, 1e-5);
                        float much = by * most * exp2(-max(off - 0.08 - 0.45 * noise, 0.0) * (1.442695 / (0.04 + 0.10 * noise)));
                        sum += much * light.rgb;
                        all_of += much;
                    }
                }
            }
            o.rgb = sum / all_of * gives(p, albedo.rgb);
            if (shown != 0) {
                o.rgb *= float3(0.4, 1.6, 0.4);
            }
        }
    }
    colour_out[p] = o;
}
"#;

const CONSTANTS: u32 = 3;
const TARGETS: [usize; 4] = [0, 1, 2, 5];
const SRVS: u32 = 1 + TARGETS.len() as u32;
const VIEWS: u32 = SRVS + 1;
const SLOTS: usize = 16;

fn asked() -> u32 {
    static ASKED: OnceLock<u32> = OnceLock::new();
    *ASKED.get_or_init(|| match crate::propio::setting("GRANO").unwrap_or_default().trim() {
        v if v == "0" || v.eq_ignore_ascii_case("off") => 0,
        v if v.eq_ignore_ascii_case("ver") => 2,
        v if v.eq_ignore_ascii_case("marca") => 3,
        _ => 1,
    })
}

pub(crate) fn wanted() -> bool {
    asked() != 0
}

struct Made {
    root: ID3D12RootSignature,
    pipeline: ID3D12PipelineState,
}
// SAFETY: D3D12 root signatures and pipelines are free-threaded.
unsafe impl Send for Made {}
unsafe impl Sync for Made {}

fn ranges() -> [D3D12_DESCRIPTOR_RANGE; 2] {
    let range = |kind, count, at| D3D12_DESCRIPTOR_RANGE {
        RangeType: kind,
        NumDescriptors: count,
        BaseShaderRegister: 0,
        RegisterSpace: 0,
        OffsetInDescriptorsFromTableStart: at,
    };
    [range(D3D12_DESCRIPTOR_RANGE_TYPE_SRV, SRVS, 0), range(D3D12_DESCRIPTOR_RANGE_TYPE_UAV, 1, SRVS)]
}

fn make(device: &ID3D12Device) -> Result<Made, String> {
    let code = crate::host::compile(SOURCE, windows::core::s!("main"), windows::core::s!("cs_5_1")).map_err(|e| format!("its shader: {e}"))?;
    let ranges = ranges();
    let root = crate::host::root_signature_from_params(
        device,
        &[
            crate::host::root_param_constants(0, CONSTANTS),
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE { NumDescriptorRanges: ranges.len() as u32, pDescriptorRanges: ranges.as_ptr() },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
        ],
    )
    .map_err(|e| format!("its root signature: {e}"))?;
    let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
        // SAFETY: a borrowed pointer to a live root signature; the
        // description does not release it.
        pRootSignature: unsafe { std::mem::transmute_copy(&root) },
        CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
        ..Default::default()
    };
    // SAFETY: the description points at data live through the call.
    let pipeline = unsafe { device.CreateComputePipelineState(&desc) }.map_err(|e| format!("its pipeline: {e}"))?;
    Ok(Made { root, pipeline })
}

fn made(device: &ID3D12Device) -> Result<&'static Made, String> {
    static MADE: OnceLock<Result<Made, String>> = OnceLock::new();
    MADE.get_or_init(|| make(device)).as_ref().map_err(Clone::clone)
}

pub(crate) fn prepare() {
    if wanted()
        && let Some(host) = crate::host::host()
        && let Err(why) = made(&host.device)
    {
        left(&why);
    }
}

fn formats(colour: DXGI_FORMAT) -> Option<[DXGI_FORMAT; 2]> {
    match colour {
        DXGI_FORMAT_R11G11B10_FLOAT => Some([colour, DXGI_FORMAT_R16G16B16A16_FLOAT]),
        DXGI_FORMAT_R16G16B16A16_FLOAT | DXGI_FORMAT_R16G16B16A16_TYPELESS => Some([DXGI_FORMAT_R16G16B16A16_FLOAT; 2]),
        DXGI_FORMAT_R32G32B32A32_FLOAT | DXGI_FORMAT_R32G32B32A32_TYPELESS => Some([DXGI_FORMAT_R32G32B32A32_FLOAT; 2]),
        _ => None,
    }
}

fn target_view(which: usize, own: DXGI_FORMAT) -> DXGI_FORMAT {
    if typeless(own.0 as u32) { DXGI_FORMAT(crate::propio::FORMATS[which]) } else { own }
}

struct Ring {
    heap: ID3D12DescriptorHeap,
    tokens: Vec<Arc<()>>,
    next: usize,
}

fn free_slot(tokens: &[Arc<()>], next: usize) -> Option<usize> {
    let slot = (0..tokens.len()).map(|i| (next + i) % tokens.len()).find(|&s| Arc::strong_count(&tokens[s]) == 1)?;
    std::sync::atomic::fence(std::sync::atomic::Ordering::Acquire);
    Some(slot)
}

struct Kept {
    ring: Option<Ring>,
    given: Option<(ID3D12Resource, [u32; 2], DXGI_FORMAT)>,
}
// SAFETY: a D3D12 heap and resource are free-threaded; reached under the lock.
unsafe impl Send for Kept {}
static KEPT: Mutex<Kept> = Mutex::new(Kept { ring: None, given: None });

fn view_heap(device: &ID3D12Device, slots: usize) -> windows::core::Result<ID3D12DescriptorHeap> {
    let desc = D3D12_DESCRIPTOR_HEAP_DESC {
        Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
        NumDescriptors: VIEWS * slots as u32,
        Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
        ..Default::default()
    };
    // SAFETY: plain creation.
    unsafe { device.CreateDescriptorHeap(&desc) }
}

impl Kept {
    fn room(&mut self, device: &ID3D12Device, list: &HostList) -> windows::core::Result<(ID3D12DescriptorHeap, usize)> {
        let ring = match &mut self.ring {
            Some(ring) => ring,
            none => none.insert(Ring { heap: view_heap(device, SLOTS)?, tokens: (0..SLOTS).map(|_| Arc::new(())).collect(), next: 0 }),
        };
        let Some(slot) = free_slot(&ring.tokens, ring.next) else {
            return Ok((view_heap(device, 1)?, 0));
        };
        ring.next = (slot + 1) % SLOTS;
        list.hold(Box::new(ring.tokens[slot].clone()));
        Ok((ring.heap.clone(), slot))
    }

    fn given(&mut self, device: &ID3D12Device, size: [u32; 2], format: DXGI_FORMAT) -> windows::core::Result<(ID3D12Resource, bool)> {
        if let Some((texture, ..)) = self.given.as_ref().filter(|g| (g.1, g.2) == (size, format)) {
            return Ok((texture.clone(), false));
        }
        self.given = None;
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
        let desc = given_desc(size, format);
        let mut texture: Option<ID3D12Resource> = None;
        // SAFETY: a plain texture; `texture` receives it.
        unsafe {
            device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_ALL_SHADER_RESOURCE, None, &mut texture)?;
        }
        let texture = texture.ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_FAIL))?;
        crate::hostmem::committed(crate::hostmem::Pool::Sharpen, &heap, &texture);
        self.given = Some((texture.clone(), size, format));
        Ok((texture, true))
    }
}

fn given_desc(size: [u32; 2], format: DXGI_FORMAT) -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: size[0].into(),
        Height: size[1],
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        ..Default::default()
    }
}

unsafe fn views(
    device: &ID3D12Device,
    heap: &ID3D12DescriptorHeap,
    slot: usize,
    read: [(&ID3D12Resource, DXGI_FORMAT); SRVS as usize],
    write: (&ID3D12Resource, DXGI_FORMAT),
) -> D3D12_GPU_DESCRIPTOR_HANDLE {
    // SAFETY: views of live textures into the caller's slot.
    unsafe {
        let step = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize;
        let offset = slot * VIEWS as usize * step;
        let at = |i: usize| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: heap.GetCPUDescriptorHandleForHeapStart().ptr + offset + i * step };
        for (i, (texture, format)) in read.into_iter().enumerate() {
            let desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
                Format: format,
                ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
                Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 { Texture2D: D3D12_TEX2D_SRV { MipLevels: 1, ..Default::default() } },
            };
            device.CreateShaderResourceView(texture, Some(&desc), at(i));
        }
        let desc = D3D12_UNORDERED_ACCESS_VIEW_DESC {
            Format: write.1,
            ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
            Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 { Texture2D: D3D12_TEX2D_UAV::default() },
        };
        device.CreateUnorderedAccessView(write.0, None, Some(&desc), at(SRVS as usize));
        D3D12_GPU_DESCRIPTOR_HANDLE { ptr: heap.GetGPUDescriptorHandleForHeapStart().ptr + offset as u64 }
    }
}

unsafe fn dispatch(l: &ID3D12GraphicsCommandList, made: &Made, heap: &ID3D12DescriptorHeap, table: D3D12_GPU_DESCRIPTOR_HANDLE, size: [u32; 2], shown: bool) {
    let constants: [u32; CONSTANTS as usize] = [size[0], size[1], shown.into()];
    // SAFETY: the caller's.
    unsafe {
        l.SetDescriptorHeaps(&[Some(heap.clone())]);
        l.SetComputeRootSignature(&made.root);
        l.SetPipelineState(&made.pipeline);
        l.SetComputeRoot32BitConstants(0, CONSTANTS, constants.as_ptr().cast(), 0);
        l.SetComputeRootDescriptorTable(1, table);
        l.Dispatch(size[0].div_ceil(8), size[1].div_ceil(8), 1);
    }
}

pub(crate) fn clean(list: &HostList, render: [u32; 2], colour: Option<&ID3D12Resource>) -> Option<ID3D12Resource> {
    if asked() == 3 {
        return None;
    }
    let into = crate::propio::drawn_into(render)?;
    match record(list, render, colour?, &into) {
        Ok(cleaned) => Some(cleaned),
        Err(why) => {
            left(&why);
            None
        }
    }
}

fn typeless(format: u32) -> bool {
    matches!(format, 1 | 5 | 9 | 15 | 19 | 23 | 27 | 33 | 39 | 48 | 53 | 60 | 70 | 73 | 76 | 79 | 82 | 83 | 90 | 92 | 94 | 97)
}

fn left(why: &str) {
    static LAST: Mutex<String> = Mutex::new(String::new());
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if *last != why {
        tracing::warn!("dibujo propio: grain not cleaned: {why}");
        why.clone_into(&mut last);
    }
}

fn large(texture: &ID3D12Resource, least: [u32; 2], name: &str) -> Result<DXGI_FORMAT, String> {
    // SAFETY: a live texture.
    let desc = unsafe { texture.GetDesc() };
    if desc.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D || desc.DepthOrArraySize != 1 || desc.Width < least[0].into() || desc.Height < least[1] || desc.SampleDesc.Count != 1 {
        return Err(format!("{name} is {}x{}, the picture {}x{}", desc.Width, desc.Height, least[0], least[1]));
    }
    Ok(desc.Format)
}

fn record(list: &HostList, render: [u32; 2], colour: &ID3D12Resource, into: &crate::propio::DrawnInto) -> Result<ID3D12Resource, String> {
    let device = &crate::host::host().ok_or("no host device")?.device;
    let made = made(device)?;
    let own = large(colour, render, "the colour")?;
    let [colour_view, format] = formats(own).ok_or_else(|| format!("the colour's format is {}", own.0))?;
    let mut pins = Vec::new();
    let mut planes: Vec<(ID3D12Resource, DXGI_FORMAT)> = Vec::new();
    for which in TARGETS {
        let name = format!("target {which}");
        let pin = crate::resource::held_texture(into.targets[which]).ok_or_else(|| format!("{name} is gone"))?;
        let plane = crate::dlss::input_resource(list, pin.get()).ok_or_else(|| format!("{name} has no host copy"))?;
        let own = large(plane, render, &name)?;
        if !matches!(own.0, 27..=29) {
            return Err(format!("{name} is of format {}", own.0));
        }
        list.keep(plane);
        planes.push((plane.clone(), target_view(which, own)));
        pins.push(pin);
    }
    let (given, heap, slot) = {
        let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
        let (given, new) = kept.given(device, render, format).map_err(|e| format!("its texture: {e}"))?;
        if new {
            tracing::info!(?render, colour = own.0, given = format.0, "dibujo propio: grain on our models is cleaned before DLSS");
        }
        let (heap, slot) = kept.room(device, list).map_err(|e| format!("its views: {e}"))?;
        (given, heap, slot)
    };
    late(into.frame);
    let read = std::array::from_fn(|i| if i == 0 { (colour, colour_view) } else { (&planes[i - 1].0, planes[i - 1].1) });
    // SAFETY: a slot no list on the card names ([`Kept::room`]).
    let table = unsafe { views(device, &heap, slot, read, (&given, format)) };
    list.keep(colour);
    list.keep(&given);
    list.keep(&heap);
    let [to_write, to_read] = crate::barriers::srv_to_uav_around(&given);
    crate::cardzones::own(list, "layer: grain of our models");
    crate::barriers::flush(list);
    list.mark_work();
    crate::barriers::record_textures(list.list(), &[to_write]);
    // SAFETY: an open list; what is named is kept by it.
    unsafe { dispatch(list.list(), made, &heap, table, render, asked() == 2) };
    crate::barriers::record_textures(list.list(), &[to_read]);
    drop(pins);
    Ok(given)
}

fn late(frame: u64) {
    static MOST: AtomicU64 = AtomicU64::new(0);
    let by = (crate::queue::presented() + 1).saturating_sub(frame);
    if by > MOST.fetch_max(by, Relaxed) {
        tracing::info!(frames = by, "dibujo propio: grain cleaned by targets known from so many frames before");
    }
}

#[cfg(test)]
#[path = "grano_pruebas.rs"]
mod tests;
