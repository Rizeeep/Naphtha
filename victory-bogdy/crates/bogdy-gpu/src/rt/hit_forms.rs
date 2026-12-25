//! The forms of the AMD ray programs against real structures on WARP (every Windows has it; no card
//! is opened): what 3592426e3e9142d8 takes from its first query, by its own text in both forms, and
//! the candidate stop. Needs dxc (`DXC`), so not run by default.

use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter, IDXGIFactory4};
use windows::Win32::System::Threading::{CreateEventW, INFINITE, WaitForSingleObject};
use windows::core::Interface;

struct Warp {
    device: ID3D12Device5,
    queue: ID3D12CommandQueue,
}

impl Warp {
    fn new() -> Warp {
        // SAFETY: plain creation calls into locals.
        unsafe {
            let factory = CreateDXGIFactory1::<IDXGIFactory4>().unwrap();
            let adapter = factory.EnumWarpAdapter::<IDXGIAdapter>().unwrap();
            let mut device: Option<ID3D12Device5> = None;
            D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_11_0, &mut device).unwrap();
            let device = device.unwrap();
            let tier = super::device_tier(&device.cast().unwrap());
            assert!(tier >= D3D12_RAYTRACING_TIER_1_1.0, "this WARP has no inline ray queries (tier {tier})");
            let queue = device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() })
                .unwrap();
            Warp { device, queue }
        }
    }

    fn buffer(&self, size: u64, heap: D3D12_HEAP_TYPE, state: D3D12_RESOURCE_STATES) -> ID3D12Resource {
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: size.max(256),
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            Flags: if heap == D3D12_HEAP_TYPE_DEFAULT { D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS } else { D3D12_RESOURCE_FLAG_NONE },
            ..Default::default()
        };
        let props = D3D12_HEAP_PROPERTIES { Type: heap, ..Default::default() };
        let mut made: Option<ID3D12Resource> = None;
        // SAFETY: plain creation of a buffer on a live device.
        unsafe { self.device.CreateCommittedResource(&props, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut made) }.unwrap();
        made.unwrap()
    }

    fn upload<T: Copy>(&self, data: &[T]) -> ID3D12Resource {
        let b = self.buffer(size_of_val(data) as u64, D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ);
        let mut at = std::ptr::null_mut();
        // SAFETY: the mapping of a buffer of at least that many bytes.
        unsafe {
            b.Map(0, None, Some(&mut at)).unwrap();
            std::ptr::copy_nonoverlapping(data.as_ptr().cast::<u8>(), at.cast(), size_of_val(data));
            b.Unmap(0, None);
        }
        b
    }

    /// Records with `f` and waits for the card.
    fn run(&self, f: impl FnOnce(&ID3D12GraphicsCommandList4)) {
        // SAFETY: a list, an allocator and a fence of the test's own, all alive until the wait ends.
        unsafe {
            let allocator: ID3D12CommandAllocator = self.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
            let list: ID3D12GraphicsCommandList4 =
                self.device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).unwrap();
            f(&list);
            list.Close().unwrap();
            self.queue.ExecuteCommandLists(&[Some(list.cast().unwrap())]);
            let fence: ID3D12Fence = self.device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
            let event = CreateEventW(None, false, false, None).unwrap();
            fence.SetEventOnCompletion(1, event).unwrap();
            self.queue.Signal(&fence, 1).unwrap();
            WaitForSingleObject(event, INFINITE);
            self.device.GetDeviceRemovedReason().unwrap();
        }
    }

    fn build(&self, inputs: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS) -> ID3D12Resource {
        let mut info = D3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO::default();
        // SAFETY: inputs that live through the calls.
        unsafe { self.device.GetRaytracingAccelerationStructurePrebuildInfo(&inputs, &mut info) };
        let state = D3D12_RESOURCE_STATE_RAYTRACING_ACCELERATION_STRUCTURE;
        let made = self.buffer(info.ResultDataMaxSizeInBytes, D3D12_HEAP_TYPE_DEFAULT, state);
        let scratch =
            self.buffer(info.ScratchDataSizeInBytes, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_STATE_COMMON);
        // SAFETY: live buffers of the sizes asked for.
        self.run(|l| unsafe {
            l.BuildRaytracingAccelerationStructure(
                &D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC {
                    DestAccelerationStructureData: made.GetGPUVirtualAddress(),
                    Inputs: inputs,
                    SourceAccelerationStructureData: 0,
                    ScratchAccelerationStructureData: scratch.GetGPUVirtualAddress(),
                },
                None,
            );
        });
        made
    }

    /// A bottom level of the geometries (three float3 a triangle).
    fn bottom(&self, geometries: &[Vec<[f32; 3]>]) -> ID3D12Resource {
        let held: Vec<_> = geometries.iter().map(|g| self.upload(g)).collect();
        let descs: Vec<_> = held
            .iter()
            .zip(geometries)
            .map(|(b, g)| D3D12_RAYTRACING_GEOMETRY_DESC {
                Type: D3D12_RAYTRACING_GEOMETRY_TYPE_TRIANGLES,
                Flags: D3D12_RAYTRACING_GEOMETRY_FLAG_NONE,
                Anonymous: D3D12_RAYTRACING_GEOMETRY_DESC_0 {
                    Triangles: D3D12_RAYTRACING_GEOMETRY_TRIANGLES_DESC {
                        VertexFormat: DXGI_FORMAT_R32G32B32_FLOAT,
                        VertexCount: g.len() as u32,
                        VertexBuffer: D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE {
                            // SAFETY: a live buffer.
                            StartAddress: unsafe { b.GetGPUVirtualAddress() },
                            StrideInBytes: 12,
                        },
                        ..Default::default()
                    },
                },
            })
            .collect();
        self.build(D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS {
            Type: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL,
            NumDescs: descs.len() as u32,
            DescsLayout: D3D12_ELEMENTS_LAYOUT_ARRAY,
            Anonymous: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 { pGeometryDescs: descs.as_ptr() },
            ..Default::default()
        })
    }

    /// A top level of `bottom` at each `(x, contribution)`, mask 0xFF.
    fn top(&self, bottom: &ID3D12Resource, at: &[(f32, u32)]) -> ID3D12Resource {
        let descs: Vec<_> = at
            .iter()
            .map(|&(x, contribution)| D3D12_RAYTRACING_INSTANCE_DESC {
                Transform: [1.0, 0.0, 0.0, x, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0],
                _bitfield1: 0xFF << 24 | contribution,
                _bitfield2: contribution,
                // SAFETY: a live buffer.
                AccelerationStructure: unsafe { bottom.GetGPUVirtualAddress() },
            })
            .collect();
        let held = self.upload(&descs);
        self.build(D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS {
            Type: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_TOP_LEVEL,
            NumDescs: descs.len() as u32,
            DescsLayout: D3D12_ELEMENTS_LAYOUT_ARRAY,
            Anonymous: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 {
                // SAFETY: a live buffer.
                InstanceDescs: unsafe { held.GetGPUVirtualAddress() },
            },
            ..Default::default()
        })
    }

    /// `dwords` dwords as `source`, compiled with `defines`, writes them in one dispatch of `x` groups.
    fn trace(&self, scene: &ID3D12Resource, source: &str, defines: &[&str], x: u32, dwords: usize) -> Vec<u32> {
        let code = dxil(source, defines);
        let bytes = dwords as u64 * 4;
        let made = self.buffer(bytes, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_STATE_COMMON);
        let back = self.buffer(bytes, D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_STATE_COPY_DEST);
        // SAFETY: the shader carries its root signature; every object lives until the wait ends.
        unsafe {
            let root: ID3D12RootSignature = self.device.CreateRootSignature(0, &code).unwrap();
            let pipeline: ID3D12PipelineState = self
                .device
                .CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                    pRootSignature: std::mem::transmute_copy(&root),
                    CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                    ..Default::default()
                })
                .unwrap();
            self.run(|l| {
                l.SetPipelineState(&pipeline);
                l.SetComputeRootSignature(&root);
                l.SetComputeRootShaderResourceView(0, scene.GetGPUVirtualAddress());
                l.SetComputeRootUnorderedAccessView(1, made.GetGPUVirtualAddress());
                l.Dispatch(x, 1, 1);
                let to_copy = D3D12_RESOURCE_BARRIER {
                    Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
                    Anonymous: D3D12_RESOURCE_BARRIER_0 {
                        Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                            pResource: std::mem::transmute_copy(&made),
                            Subresource: 0,
                            StateBefore: D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                            StateAfter: D3D12_RESOURCE_STATE_COPY_SOURCE,
                        }),
                    },
                    ..Default::default()
                };
                l.ResourceBarrier(&[to_copy]);
                l.CopyBufferRegion(&back, 0, &made, 0, bytes);
            });
            let mut at = std::ptr::null_mut();
            back.Map(0, None, Some(&mut at)).unwrap();
            std::slice::from_raw_parts(at.cast::<u32>(), dwords).to_vec()
        }
    }
}

fn dxil(source: &str, defines: &[&str]) -> Vec<u8> {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let from = std::env::temp_dir().join(format!("bogdy-hit-forms-{}-{id}.hlsl", std::process::id()));
    let to = from.with_extension("dxil");
    std::fs::write(&from, source).unwrap();
    let mut run = std::process::Command::new(std::env::var("DXC").expect("DXC names dxc.exe"));
    run.args(["-nologo", "-T", "cs_6_5", "-E", "main", "-HV", "2021", "-O3"]);
    for d in defines {
        run.args(["-D", &format!("{d}=1")]);
    }
    let run = run.arg(&from).arg("-Fo").arg(&to).output().expect("dxc starts");
    assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
    let code = std::fs::read(&to).unwrap();
    let _ = (std::fs::remove_file(from), std::fs::remove_file(to));
    code
}

const HEAD: &str = r#"
#define ROOT "SRV(t0), UAV(u0)"
RaytracingAccelerationStructure scene : register(t0);
RWByteAddressBuffer result : register(u0);
"#;

/// A triangle of 1 m around (x, 0, z), facing up or down.
fn triangle(x: f32, y: f32, z: f32, up: bool) -> [[f32; 3]; 3] {
    let (a, b, c) = ([x - 0.5, y, z - 0.5], [x + 0.5, y, z - 0.5], [x, y, z + 0.5]);
    if up { [a, b, c] } else { [a, c, b] }
}

/// The probes' program reads its first query's result by its own text, unguarded and guarded, over
/// rays that hit and rays that miss: the same values where a ray hits, and on a miss.
#[test]
#[ignore = "needs dxc (DXC names it) and a WARP with inline ray queries"]
fn the_probes_result_is_the_same_with_and_without_the_hit_guard() {
    let program = include_str!("../../../../shaders/replace-amd/3592426e3e9142d8.compute.hlsl");
    let from = program.find("uint _2409 = _2350.CommittedStatus();").unwrap();
    let from = program[..from].rfind("bool _2422;").unwrap();
    let to = from + program[from..].find("uint _2443 = ").unwrap();
    let to = to + program[to..].find('\n').unwrap();
    let source = format!(
        r#"{HEAD}
static RayQuery<RAY_FLAG_FORCE_NON_OPAQUE | RAY_FLAG_SKIP_PROCEDURAL_PRIMITIVES> _2350;
[RootSignature(ROOT)] [numthreads(64, 1, 1)]
void main(uint id : SV_DispatchThreadID)
{{
    uint _1003 = 1176256512u;
    bool _2381 = id % 17u != 5u;
    if (_2381)
    {{
        RayDesc ray = {{ float3(0.1f * float(id % 128u) - 1.0f, 5.0f, 0.1f * float(id / 128u) - 1.0f), 0.0f, float3(0.0f, -1.0f, 0.0f), asfloat(_1003) }};
        _2350.TraceRayInline(scene, 2u, 88u, ray);
        while (_2350.Proceed()) {{ _2350.CommitNonOpaqueTriangleHit(); }}
    }}
    {text}
    result.Store4(id * 32u, uint4(_2434, _2436, _2439, _2440));
    result.Store4(id * 32u + 16u, uint4(_2441, _2442, _2443, _2422 ? _2428 + (_2430 << 8u) : 0u));
}}
"#,
        text = &program[from..to]
    );
    let warp = Warp::new();
    let row = |z: f32, up: bool| (0..6).flat_map(|i| triangle(1.5 * i as f32, 0.1 * i as f32, z, up)).collect::<Vec<_>>();
    let bottom = warp.bottom(&[row(0.0, true), row(1.5, false)]);
    let scene = warp.top(&bottom, &[(0.0, 7), (0.7, 1234)]);
    let rays = 128 * 32;
    let trace = |defines: &[&str]| warp.trace(&scene, &source, defines, rays / 64, rays as usize * 8);
    let (plain, guarded) = (trace(&[]), trace(&["AMD_VARIANT_HIT_GUARD"]));
    assert_eq!(plain, guarded);
    let hits = guarded.chunks(8).filter(|r| r[2] == 1).count();
    println!("{hits} hits of {rays} rays");
    assert!(hits > 200 && hits < rays as usize - 200, "{hits}");
    // Both instances, both geometries, several triangles and both faces were among them.
    let seen = |k: usize| guarded.chunks(8).filter(|r| r[2] == 1).map(|r| r[k]).collect::<std::collections::BTreeSet<_>>();
    assert_eq!(seen(0), [7, 1234].into());
    assert_eq!(seen(1), [0, 1 << 8].into());
    assert_eq!(seen(4), [254, 255].into());
    assert!(seen(7).len() >= 10);
    for r in guarded.chunks(8).filter(|r| r[2] != 1) {
        assert_eq!(r, [0, 0, 0, 1176256512, 0, 0, 0, 0]);
    }
}

/// The candidate stop ends a ray through more surfaces than it allows, with what the ray has, and
/// changes nothing for one through fewer.
#[test]
#[ignore = "needs dxc (DXC names it) and a WARP with inline ray queries"]
fn the_candidate_stop_only_ends_a_ray_past_its_4095th_candidate() {
    let source = format!(
        r#"{HEAD}
[RootSignature(ROOT)] [numthreads(1, 1, 1)]
void main(uint id : SV_DispatchThreadID)
{{
    RayQuery<RAY_FLAG_FORCE_NON_OPAQUE | RAY_FLAG_SKIP_PROCEDURAL_PRIMITIVES> q;
    RayDesc ray = {{ float3(0.0f, 100.0f, 0.0f), 0.0f, float3(0.0f, -1.0f, 0.0f), 10000.0f }};
    q.TraceRayInline(scene, RAY_FLAG_FORCE_NON_OPAQUE, 0xFF, ray);
    uint count = 0u;
    while (q.Proceed())
    {{
        count = count + 1u;
#ifndef AMD_VARIANT_NO_CAND_CAP
        if (count >= 4095u)
        {{
            q.Abort();
            break;
        }}
#endif
        // Transparent but the last one.
        if (q.CandidatePrimitiveIndex() == LAST) {{ q.CommitNonOpaqueTriangleHit(); }}
    }}
    uint hit = q.CommittedStatus();
    uint primitive = 0u;
    [branch] if (hit == 1u) {{ primitive = q.CommittedPrimitiveIndex(); }}
    result.Store3(0, uint3(hit, primitive, count));
}}
"#
    );
    let warp = Warp::new();
    let trace = |surfaces: u32, defines: &[&str]| {
        let stack: Vec<_> = (0..surfaces).flat_map(|i| triangle(0.0, 0.01 * i as f32, 0.0, i % 2 == 0)).collect();
        // (held through the trace: a top level does not keep the bottom levels it names)
        let bottom = warp.bottom(&[stack]);
        let scene = warp.top(&bottom, &[(0.0, 0)]);
        // (the lowest is the farthest: every other one is a candidate of the ray)
        warp.trace(&scene, &source.replace("LAST", "0u"), defines, 1, 3)
    };
    for surfaces in [1, 100, 4000] {
        let capped = trace(surfaces, &[]);
        assert_eq!(capped[..2], [1, 0], "{surfaces}");
        assert_eq!(capped[..2], trace(surfaces, &["AMD_VARIANT_NO_CAND_CAP"])[..2], "{surfaces}");
    }
    let (capped, free) = (trace(6000, &[]), trace(6000, &["AMD_VARIANT_NO_CAND_CAP"]));
    println!("6000 surfaces: with the stop {capped:?}, without {free:?} (hit, primitive, candidates)");
    assert_eq!(capped[2], 4095, "ended at the stop");
    assert_eq!(free[..2], [1, 0]);
}
