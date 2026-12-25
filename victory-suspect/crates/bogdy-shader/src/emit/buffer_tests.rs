//! Synthetic Wave64 compute programs adapted from upstream #6131. These exercise
//! translation on a simulated Wave32 host without dispatching a divergent shader.

use super::{HostShader, lane_pairs, lower, paired_or_refused, validator::Validator};
use crate::native::{
    ComputeIo, HwStage, NativeProgram, ResourceType, RootParam, RootType, StageIo, UsedResource,
};
use crate::{Container, ShaderError, io, ir, resource, structure, with_translation_setting};

const EMPTY: Container<'static> = Container {
    digest: [0; 16],
    version: (0, 0),
    size: 0,
    parts: Vec::new(),
    raw: &[],
};

/// One console wave. Load the output UAV from the table in s4, pass s0..s3
/// to the body in v1..v4, and store the result in v0 at byte zero.
fn compute(body: &[u32], lds_bytes: u32) -> NativeProgram {
    let mut words = vec![
        0xBE85_0380, // s_mov_b32 s5, 0
        0xF408_0202, // s_load_dwordx4 s[8:11], s[4:5], 0
        125 << 25,
    ];
    for i in 0..4 {
        words.push(0x7E00_0200 | (i + 1) << 17 | i); // v_mov_b32 v(i+1), s(i)
    }
    words.extend_from_slice(body);
    words.extend([
        0xE070_0000, // buffer_store_dword v0, off, s[8:11], 0
        0x8002_0000,
        0xBF81_0000, // s_endpgm
    ]);
    NativeProgram {
        stage: HwStage::Cs,
        wave64: true,
        vgprs: 16,
        layout: vec![
            RootParam {
                root: RootType::Constants,
                table_offset_dwords: 0,
                sgprs: 4,
                base_register: 0,
                user_data: 0,
                slot: 0,
            },
            RootParam {
                root: RootType::Table,
                table_offset_dwords: 0,
                sgprs: 1,
                base_register: 0,
                user_data: 4,
                slot: 1,
            },
        ],
        used: vec![UsedResource {
            kind: ResourceType::Uav,
            root: RootType::Table,
            table_offset_dwords: 0,
            lower_bound: 0,
            stride: 0,
            dwords: 4,
            user_data: 4,
            slot: 1,
        }],
        io: StageIo::Cs(ComputeIo {
            rsrc2: 5 << 1 | lds_bytes.div_ceil(512) << 15,
            threads: [64, 1, 1],
        }),
        code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
    }
}

fn validate(shader: &HostShader) {
    match Validator::load(Validator::default_path().as_deref()) {
        Ok(mut v) => v
            .validate(&mut shader.dxil.clone())
            .expect("DXIL validation"),
        Err(e) if std::env::var_os("SUSPECT_DXIL").is_some() => panic!("SUSPECT_DXIL: {e}"),
        Err(_) => {}
    }
}

fn paired(native: &NativeProgram, p: &ir::Program) -> HostShader {
    let (shader, wave) = lane_pairs(&EMPTY, native, p).expect("lane pairs");
    assert_eq!(wave, Some(32));
    assert_eq!(shader.lds_meetings, [0, 0]);
    shader
}

/// Check the hazard in the original lowering independently of the emitter's
/// choice. Only the loop cases should switch to the paired form.
fn check_selection(body: &[u32], lds_bytes: u32, loop_barrier: bool) -> HostShader {
    let native = compute(body, lds_bytes);
    let p = ir::build(&native.code, native.wave64, native.vgprs).expect("IR");
    let st = structure::structure(&p).expect("structure");
    let res = resource::track(&p, &native.layout, native.stage, Some(&st)).expect("resources");
    let io = io::raise(&p, &native).expect("IO");
    with_translation_setting(&lower::TEST_HOST_WAVE32, Some(true), || {
        let split = lower::lower(&lower::Parts {
            native: &native,
            p: &p,
            st: &st,
            io: &io,
            res: &res,
            inputs: Vec::new(),
            outputs: Vec::new(),
            prims: Vec::new(),
            mesh_stride: 0,
        })
        .expect("split lowering");
        assert_eq!(split.loop_barriers, loop_barrier);
        assert_eq!(split.wave_size, Some(32));
        if lds_bytes != 0 {
            assert!(split.lds_meetings[0] > 0, "{:?}", split.lds_meetings);
        }
        let emitted = super::emit(&EMPTY, &native, &p, &st, &io, &res).expect("emit");
        if loop_barrier {
            assert_ne!(emitted.dxil, split.dxil);
            assert_eq!(emitted, paired(&native, &p));
        } else {
            assert_eq!(emitted.dxil, split.dxil);
            assert_eq!(emitted.lds_meetings, split.lds_meetings);
        }
        validate(&emitted);
        emitted
    })
}

/// Save EXEC and jump past the head on the first iteration. On subsequent
/// iterations s[12:13] excludes lanes that have already left.
const HEAD: [u32; 4] = [
    0xBE8E_047E, // s_mov_b64 s[14:15], exec
    0xBE8C_047E, // s_mov_b64 s[12:13], exec
    0xBF82_0001, // s_branch past the head
    0x87FE_0C00, // s_and_b64 exec, s[0:1], s[12:13]
];

/// Slot ring in ae0deeafe219c15c. Each lane leaves when its read is
/// smaller than the value returned by its atomic add.
#[test]
fn group_memory_in_a_divergent_loop_takes_lane_pairs() {
    let mut body = vec![0x7E0A_0280]; // v_mov_b32 v5, 0
    body.extend(HEAD);
    body.extend([
        0xD8D8_0014,
        0x0600_0005, // ds_read_b32 v6, v5 offset:20
        0xD880_0040,
        0x0700_0005,                             // ds_add_rtn_u32 v7, v5, v0 offset:64
        0xBF8C_C07F,                             // s_waitcnt lgkmcnt(0)
        0x7C00_0000 | 0xC1 << 17 | 7 << 9 | 262, // v_cmp_lt_u32 vcc, v6, v7
        0xBE80_246A,                             // s_and_saveexec_b64 s[0:1], vcc
        0x8A8C_7E0C,                             // s_andn2_b64 s[12:13], s[12:13], exec
        0xBF85_FFF6,                             // s_cbranch_scc1 head
        0xBEFE_040E,                             // s_mov_b64 exec, s[14:15]
    ]);
    check_selection(&body, 68, true);
}

/// `s20 = s0 & 15; s21 = 0; do s21 += 1 while (s21 < s20); v0 = s21`: a loop whose end depends
/// on data, so the lowering guards it, and that ends within 14 back edges whatever `s0` is.
#[test]
fn a_count_below_a_masked_bound_loses_its_iteration_guard_with_bounded_loops() {
    let body = [
        0x8714_8F00, // s_and_b32 s20, s0, 15
        0xBE95_0380, // s_mov_b32 s21, 0
        0x8015_8115, // s_add_u32 s21, s21, 1
        0xBF0A_1415, // s_cmp_lt_u32 s21, s20
        0xBF85_FFFD, // s_cbranch_scc1 back to the add
        0x7E00_0215, // v_mov_b32 v0, s21
    ];
    let native = compute(&body, 0);
    let p = ir::build(&native.code, native.wave64, native.vgprs).expect("IR");
    let st = structure::structure(&p).expect("structure");
    let res = resource::track(&p, &native.layout, native.stage, Some(&st)).expect("resources");
    let io = io::raise(&p, &native).expect("IO");
    let emit = |on| {
        super::passes101::with_bounded_loops(on, || {
            super::emit(&EMPTY, &native, &p, &st, &io, &res).expect("emit")
        })
    };
    let (off, on) = (emit(false), emit(true));
    assert_ne!(off.dxil, on.dxil);
    assert!(on.dxil.len() < off.dxil.len(), "{} -> {}", off.dxil.len(), on.dxil.len());
    validate(&off);
    validate(&on);
}

const LANE_NUMBER: [u32; 4] = [
    0xD765_0005,
    126 | 128 << 9, // v_mbcnt_lo_u32_b32 v5, exec_lo, 0
    0xD766_0005,
    127 | 261 << 9, // v_mbcnt_hi_u32_b32 v5, exec_hi, v5
];

fn straight_line() -> Vec<u32> {
    let mut body = LANE_NUMBER.to_vec();
    body.extend([
        0x340C_0A82, // v_lshlrev_b32 v6, 2, v5
        0xD834_0000,
        0x0000_0506, // ds_write_b32 v6, v5
        0xD8D8_0000,
        0x0900_0006, // ds_read_b32 v9, v6
        0xBF8C_C07F, // s_waitcnt lgkmcnt(0)
    ]);
    body
}

#[test]
fn straight_line_group_memory_keeps_two_host_waves() {
    check_selection(&straight_line(), 256, false);
}

/// The lowest remaining lane leaves each round. The two halves run 32
/// and 64 rounds respectively. The optional barrier has its own block.
fn rank_loop(barrier: bool) -> Vec<u32> {
    let mut body = HEAD.to_vec();
    if barrier {
        body.extend([0xBF8A_0000, 0xBF82_0000]); // s_barrier, s_branch +0
    }
    body.extend([
        0xD765_0008,
        126 | 128 << 9, // v_mbcnt_lo_u32_b32 v8, exec_lo, 0
        0xD766_0008,
        127 | 264 << 9,                          // v_mbcnt_hi_u32_b32 v8, exec_hi, v8
        0x7C00_0000 | 0xC2 << 17 | 8 << 9 | 128, // v_cmp_eq_u32 vcc, 0, v8
        0xBE80_246A,                             // s_and_saveexec_b64 s[0:1], vcc
        0x8A8C_7E0C,                             // s_andn2_b64 s[12:13], s[12:13], exec
        if barrier { 0xBF85_FFF5 } else { 0xBF85_FFF7 }, // s_cbranch_scc1 head
        0xBEFE_040E,                             // s_mov_b64 exec, s[14:15]
    ]);
    body
}

#[test]
fn lane_count_in_a_divergent_loop_takes_lane_pairs() {
    check_selection(&rank_loop(false), 0, true);
}

#[test]
fn explicit_barrier_in_a_divergent_loop_takes_lane_pairs() {
    let native = compute(&rank_loop(true), 0);
    let p = ir::build(&native.code, native.wave64, native.vgprs).expect("IR");
    let st = structure::structure(&p).expect("structure");
    let barrier = p
        .blocks
        .iter()
        .position(|b| b.insts.iter().any(|i| i.name() == "s_barrier"))
        .expect("explicit barrier");
    assert!(!lower::own_loop_tests(&st).unwrap()[barrier]);
    assert!(lower::own_loop_blocks(&st).unwrap()[barrier]);

    // The EXEC join is in the barrier block. The first split lowering cannot
    // exchange that mask there. Exercise the emitter's retries, whose local
    // lane count still leaves the explicit barrier inside the loop.
    let res = resource::track(&p, &native.layout, native.stage, Some(&st)).expect("resources");
    let io = io::raise(&p, &native).expect("IO");
    with_translation_setting(&lower::TEST_HOST_WAVE32, Some(true), || {
        let emitted = super::emit(&EMPTY, &native, &p, &st, &io, &res).expect("emit");
        assert_eq!(emitted, paired(&native, &p));
        validate(&emitted);
    });
}

#[test]
fn refused_pairing_fails_on_wave32_but_preserves_the_wave64_retry() {
    // Supply distinguishable shaders to the selection policy. A real pairing
    // refusal need not depend on a particular unsupported instruction.
    let split = check_selection(&straight_line(), 256, false);
    let native = compute(&rank_loop(false), 0);
    let p = ir::build(&native.code, native.wave64, native.vgprs).expect("IR");
    let pairs = paired(&native, &p);
    let hash = 0x0123_4567_89ab_cdef;
    for host32 in [true, false] {
        let choose = |attempt| paired_or_refused(Ok(split.clone()), attempt, hash, host32);
        assert_eq!(choose(None), Ok(split.clone()));
        assert_eq!(
            choose(Some(Ok((pairs.clone(), Some(32))))),
            Ok(pairs.clone())
        );
        let refusal = |what| (Err(ShaderError::Unsupported { offset: 0, what }), what);
        for (attempted, reason) in [
            refusal("lane pairs: a write to memory other than the thread group's"),
            refusal("a per-lane descriptor written where some lanes may keep the old one"),
            (Ok((pairs.clone(), Some(64))), "64-lane waves"),
        ] {
            let result = choose(Some(attempted));
            if !host32 {
                assert_eq!(result, Ok(split.clone()));
                continue;
            }
            let Err(ShaderError::Unsupported { what, .. }) = result else {
                panic!("expected Wave32 refusal for {reason}");
            };
            for detail in ["0123456789abcdef", "loop", "32-lane", reason] {
                assert!(what.contains(detail), "{detail:?} missing from {what:?}");
            }
        }
    }
}

/// Both of the upstream readback programs must translate. The DXIL checks
/// here cover their masked LDS accesses, not device memory ordering.
#[test]
fn paired_masked_peer_exchanges_keep_group_memory() {
    for peer in [
        &[0x3A10_0AA0][..],          // n ^ 32, on the same host thread
        &[0x4A10_0A81, 0x3610_10BF], // (n + 1) & 63, on another thread
    ] {
        let mut body = LANE_NUMBER.to_vec();
        body.extend([
            0x340C_0A82, // v6 = n * 4
            0x4A0E_0B02, // v7 = n + v2
        ]);
        body.extend_from_slice(peer);
        body.extend([
            0x4A14_1102,                             // v10 = peer + v2
            0x3410_1082,                             // v8 = peer * 4
            0x7C00_0000 | 0xC1 << 17 | 1 << 9 | 261, // v_cmp_lt_u32 vcc, v5, v1
            0xBE8C_246A,                             // s_and_saveexec_b64 s[12:13], vcc
            0xD834_0000,
            0x0000_0706, // ds_write_b32 v6, v7
            0xD8D8_0000,
            0x0900_0008,                              // ds_read_b32 v9, v8
            0xBF8C_C07F,                              // s_waitcnt lgkmcnt(0)
            0xBEFE_040C,                              // s_mov_b64 exec, s[12:13]
            0x7C00_0000 | 0xC5 << 17 | 10 << 9 | 265, // v_cmp_ne_u32 vcc, v9, v10
            0xBE90_106A,                              // s_bcnt1_i32_b64 s16, vcc
            0x7E00_0210,                              // v_mov_b32 v0, s16
        ]);
        let native = compute(&body, 256);
        let p = ir::build(&native.code, native.wave64, native.vgprs).expect("IR");
        let shader = paired(&native, &p);
        let names = lower::int_image_load_tests::dxil_names(&shader.dxil);
        assert!(names.iter().any(|n| n == "lds"), "{names:?}");
        validate(&shader);
    }
}

/// Two returning LDS counter atomics in straight-line code (as in CS_Visibility,
/// 369cbe906ea72764, which assigns emitter sort-key prefixes and sorted-buffer base
/// offsets on separate LDS dwords). Two 32-lane host waves race independently at each
/// atomic and can interleave in different orders, so the single console wave must pair.
#[test]
fn multiple_returning_lds_counter_atomics_take_lane_pairs() {
    let body = [
        0x7E0A_0280, // v_mov_b32 v5, 0
        0x4A0C_0181, // v_add_nc_u32 v6, 1, v0
        0xD880_0008,
        0x0700_0005, // ds_add_rtn_u32 v7, v5, v0 offset:8
        0xD880_000C,
        0x0800_0605, // ds_add_rtn_u32 v8, v5, v6 offset:12
        0xBF8C_C07F, // s_waitcnt lgkmcnt(0)
        0x4A00_1107, // v_add_nc_u32 v0, v7, v8
    ];
    let native = compute(&body, 64);
    let p = ir::build(&native.code, native.wave64, native.vgprs).expect("IR");
    let st = structure::structure(&p).expect("structure");
    let res = resource::track(&p, &native.layout, native.stage, Some(&st)).expect("resources");
    let io = io::raise(&p, &native).expect("IO");
    with_translation_setting(&lower::TEST_HOST_WAVE32, Some(true), || {
        let split = lower::lower(&lower::Parts {
            native: &native,
            p: &p,
            st: &st,
            io: &io,
            res: &res,
            inputs: Vec::new(),
            outputs: Vec::new(),
            prims: Vec::new(),
            mesh_stride: 0,
        })
        .expect("split lowering");
        assert!(!split.loop_barriers);
        assert!(split.split_lds_atomics);
        assert!(split.lds_meetings[0] > 0, "{:?}", split.lds_meetings);
        let emitted = super::emit(&EMPTY, &native, &p, &st, &io, &res).expect("emit");
        assert_ne!(emitted.dxil, split.dxil);
        assert_eq!(emitted, paired(&native, &p));
        validate(&emitted);
    });
    with_translation_setting(&lower::TEST_HOST_WAVE32, Some(false), || {
        let wave64 = lower::lower(&lower::Parts {
            native: &native,
            p: &p,
            st: &st,
            io: &io,
            res: &res,
            inputs: Vec::new(),
            outputs: Vec::new(),
            prims: Vec::new(),
            mesh_stride: 0,
        })
        .expect("wave64 lowering");
        assert!(!wave64.split_lds_atomics);
        assert_eq!(wave64.wave_size, Some(64));
    });
}

/// Two console waves (a group of 128 threads) that share group memory: each thread writes its
/// own dword, the group meets, and each reads the dword of the thread 64 places on, in the
/// other wave; the number of the wave's lanes whose dword differs (`s_bcnt1` of VCC) is a
/// wave-wide value. With `SUSPECT_WHOLE_WAVES_101` the pairing takes it (each host wave one
/// console wave, counted with a group variable of its own), keeps its group memory and
/// validates; without the switch it refuses it. Ported code: see NOTICE.md.
#[test]
fn group_memory_of_two_console_waves_pairs_only_with_whole_waves() {
    let body = [
        0x340C_0082, // v_lshlrev_b32 v6, 2, v0
        0xD834_0000,
        0x0000_0006, // ds_write_b32 v6, v0
        0xBF8C_C07F, // s_waitcnt lgkmcnt(0)
        0xBF8A_0000, // s_barrier
        0x4A0E_00C0, // v_add_nc_u32 v7, 64, v0
        0x360E_0EFF,
        0x0000_007F, // v_and_b32 v7, 0x7f, v7
        0x340E_0E82, // v_lshlrev_b32 v7, 2, v7
        0xD8D8_0000,
        0x0800_0007,                             // ds_read_b32 v8, v7
        0xBF8C_C07F,                             // s_waitcnt lgkmcnt(0)
        0x7C00_0000 | 0xC5 << 17 | 264,          // v_cmp_ne_u32 vcc, v8, v0
        0xBE90_106A,                             // s_bcnt1_i32_b64 s16, vcc
        0x7E00_0210,                             // v_mov_b32 v0, s16
    ];
    let mut native = compute(&body, 512);
    let StageIo::Cs(cs) = &mut native.io else { unreachable!() };
    cs.threads = [128, 1, 1];
    let p = ir::build(&native.code, native.wave64, native.vgprs).expect("IR");
    let off = super::passes101::with_whole_waves(false, || lane_pairs(&EMPTY, &native, &p));
    assert!(
        matches!(&off, Err(ShaderError::Unsupported { what, .. }) if what.contains("group memory only in one wave")),
        "{off:?}"
    );
    let (shader, wave) =
        super::passes101::with_whole_waves(true, || lane_pairs(&EMPTY, &native, &p)).expect("lane pairs");
    assert_eq!(wave, Some(32));
    assert_eq!(shader.lds_meetings, [0, 0]);
    let names = lower::int_image_load_tests::dxil_names(&shader.dxil);
    assert!(names.iter().any(|n| n == "lds"), "{names:?}");
    assert!(names.iter().any(|n| n == "pairs"), "{names:?}");
    validate(&shader);
}

#[test]
fn single_returning_lds_counter_atomic_keeps_two_host_waves() {
    let body = [
        0x7E0A_0280, // v_mov_b32 v5, 0
        0xD880_0008,
        0x0700_0005, // ds_add_rtn_u32 v7, v5, v0 offset:8
        0xBF8C_C07F, // s_waitcnt lgkmcnt(0)
        0x7E00_0307, // v_mov_b32 v0, v7
    ];
    check_selection(&body, 64, false);
}

/// `compute` with a buffer view of its own in dwords 4 to 7 of the table in s4.
fn compute_with_view(body: &[u32]) -> NativeProgram {
    let mut native = compute(body, 0);
    native.used.push(UsedResource {
        kind: ResourceType::Srv,
        root: RootType::Table,
        table_offset_dwords: 4,
        lower_bound: 0,
        stride: 0,
        dwords: 4,
        user_data: 4,
        slot: 1,
    });
    native
}

/// `s_buffer_load_dword*` (opcode `op`, `dwords` of them) from the view of
/// [`compute_with_view`] at the offset in s0, the dwords xored into v0.
fn scalar_reads(op: u32, dwords: u32) -> Vec<u32> {
    let mut body = vec![
        0xF408_0402,
        125 << 25 | 16, // s_load_dwordx4 s[16:19], s[4:5], 16
        0xBF8C_C07F,    // s_waitcnt lgkmcnt(0)
        0xF400_0508 | op << 18,
        0,           // s_buffer_load_dword* s[20:...], s[16:19], s0
        0xBF8C_C07F, // s_waitcnt lgkmcnt(0)
        0x7E00_0214, // v_mov_b32 v0, s20
    ];
    for k in 1..dwords {
        body.push(0x3A00_0000 | (20 + k)); // v_xor_b32 v0, s(20 + k), v0
    }
    body
}

/// `SUSPECT_SMEM_VEC`: a scalar read of 2, 4, 8 or 16 dwords from a table's
/// buffer view makes one raw read per four dwords where it made one per
/// dword, and both forms validate. Which bytes each form reads:
/// [`smem_vec_reads_the_bytes_the_dwords_one_by_one_read`].
#[test]
fn scalar_reads_of_several_dwords_read_four_at_a_time_with_smem_vec() {
    for (op, dwords, view) in [(9u32, 2usize, true), (10, 4, true), (11, 8, true), (12, 16, true), (10, 4, false), (12, 16, false)] {
        // With the view's entry: the table's buffer view. Without: a view the program picks from
        // the heap (a buffer view or a constant buffer, told apart by the slot's stride).
        let body = scalar_reads(op, dwords as u32);
        let native = if view { compute_with_view(&body) } else { compute(&body, 0) };
        let p = ir::build(&native.code, native.wave64, native.vgprs).expect("IR");
        let st = structure::structure(&p).expect("structure");
        let res = resource::track(&p, &native.layout, native.stage, Some(&st)).expect("resources");
        let io = io::raise(&p, &native).expect("IO");
        let emit = |on| {
            super::passes101::with_smem_vec(on, || {
                let shader = super::emit(&EMPTY, &native, &p, &st, &io, &res).expect("emit");
                (shader, super::fixture_log::last().expect("counts"))
            })
        };
        let ((off, off_n), (on, on_n)) = (emit(false), emit(true));
        assert_ne!(off.dxil, on.dxil, "x{dwords}, view {view}");
        assert_eq!(
            off_n.raw_reads - on_n.raw_reads,
            dwords - dwords.div_ceil(4),
            "x{dwords}, view {view}: {off_n:?} -> {on_n:?}"
        );
        assert!(on_n.insts < off_n.insts, "x{dwords}, view {view}: {off_n:?} -> {on_n:?}");
        validate(&off);
        validate(&on);
    }
}

/// The bytes the reads of `SUSPECT_SMEM_VEC` give a dword are those the
/// dwords' own reads give, wherever that byte lies below 2^32 (D3D12 takes
/// each 32-bit component of a raw read on its own, at the read's offset plus
/// 4 per component). Through a view that begins `shift` bytes early, dword
/// `4c + j` is read one by one at `shifted(addr + 4(4c + j))`, and four at a
/// time as component `j` of the read at `shifted(addr + 16c)`; from a table's
/// constants at `at + ((addr + 4k) & !3)` against component `j` of the read
/// at `at + (addr & !3) + 16c`; from global memory at `off + 4k` against
/// `off + 16c`. The forms part only where the component's byte passes 2^32,
/// a read starting within 12 bytes below it: an offset the console's view
/// (at most 2^27 dwords) never holds.
#[test]
fn smem_vec_reads_the_bytes_the_dwords_one_by_one_read() {
    let shifted = |off: u32, shift: u32| off.max(off.wrapping_add(shift));
    let mut edges: Vec<u32> = Vec::new();
    for base in [0u32, 4, 0x7FFF_FFF0, 0x8000_0000, u32::MAX - 63] {
        edges.extend((0..64).map(|d| base.wrapping_add(d)));
    }
    let mut x = 0x2545_F491u32;
    for _ in 0..4096 {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        edges.push(x);
    }
    let (mut same, mut parted) = (0u64, 0u64);
    for &addr in &edges {
        for shift in [0u32, 4, 12, 256, 0x10_0000, 0x7FFF_FFFC] {
            for c in 0..4u32 {
                for j in 0..4u32 {
                    let k = 4 * c + j;
                    // A view that begins `shift` bytes early.
                    let one = shifted(addr.wrapping_add(4 * k), shift);
                    let start = shifted(addr.wrapping_add(16 * c), shift);
                    // A table's constants at byte `shift` of the heap view.
                    let one_c = shift.wrapping_add(addr.wrapping_add(4 * k) & !3);
                    let start_c = shift.wrapping_add(addr & !3).wrapping_add(16 * c);
                    // Global memory.
                    let one_g = addr.wrapping_add(4 * k);
                    let start_g = addr.wrapping_add(16 * c);
                    for (one, start) in [(one, start), (one_c, start_c), (one_g, start_g)] {
                        let byte = u64::from(start) + u64::from(4 * j);
                        if byte < 1 << 32 {
                            assert_eq!(u64::from(one), byte, "addr {addr:#x}, shift {shift:#x}, dword {k}");
                            same += 1;
                        } else {
                            assert!(start > u32::MAX - 12, "addr {addr:#x}, shift {shift:#x}, dword {k}");
                            parted += 1;
                        }
                    }
                }
            }
        }
    }
    assert!(same > 1_000_000 && parted > 0, "{same} same, {parted} parted");
}
/// `SUSPECT_SMEM_VEC`: `global_load_dwordx2/x3/x4` from a root buffer view reads its dwords
/// with one raw read in the lowering. At an offset fixed in the code the clean-up's joining of
/// neighbouring reads (`WIDE`) already makes one read of them, so both forms read as often;
/// both validate.
#[test]
fn global_reads_of_several_dwords_read_at_once_with_smem_vec() {
    for (op, dwords) in [(13u32, 2usize), (15, 3), (14, 4)] {
        let mut body = vec![
            0x7E10_0280, // v_mov_b32 v8, 0
            0xDC00_8010 | op << 18,
            0x0406_0008, // global_load_dword* v[4:...], v8, s[6:7] offset:16
            0xBF8C_3F70, // s_waitcnt vmcnt(0)
            0x7E00_0304, // v_mov_b32 v0, v4
        ];
        for k in 1..dwords as u32 {
            body.push(0x3A00_0104 + k); // v_xor_b32 v0, v(4 + k), v0
        }
        let mut native = compute(&body, 0);
        native.layout.push(RootParam {
            root: RootType::Descriptor,
            table_offset_dwords: 0,
            sgprs: 2,
            base_register: 0,
            user_data: 6,
            slot: 2,
        });
        native.used.push(UsedResource {
            kind: ResourceType::Srv,
            root: RootType::Descriptor,
            table_offset_dwords: 0,
            lower_bound: 0,
            stride: 0,
            dwords: 2,
            user_data: 6,
            slot: 2,
        });
        let p = ir::build(&native.code, native.wave64, native.vgprs).expect("IR");
        let st = structure::structure(&p).expect("structure");
        let res = resource::track(&p, &native.layout, native.stage, Some(&st)).expect("resources");
        let io = io::raise(&p, &native).expect("IO");
        let emit = |on| {
            super::passes101::with_smem_vec(on, || {
                let shader = super::emit(&EMPTY, &native, &p, &st, &io, &res).expect("emit");
                (shader, super::fixture_log::last().expect("counts"))
            })
        };
        let ((off, off_n), (on, on_n)) = (emit(false), emit(true));
        assert_ne!(off.dxil, on.dxil, "x{dwords}");
        assert_eq!(off_n.raw_reads, on_n.raw_reads, "x{dwords}: {off_n:?} -> {on_n:?}");
        assert!(on_n.insts <= off_n.insts, "x{dwords}: {off_n:?} -> {on_n:?}");
        validate(&off);
        validate(&on);
    }
}