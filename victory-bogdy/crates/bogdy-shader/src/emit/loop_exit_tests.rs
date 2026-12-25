// Synthetic wave32 programs exercise both a single latch and nested watchdogs.
use super::{lower, validator};
use crate::native::{ComputeIo, HwStage, NativeProgram, ResourceType, RootParam, RootType, StageIo, UsedResource};
use crate::{io, ir, resource, structure};

const THREADS: u32 = 64;
const EXEC_LO: u32 = 126;
const VCC_LO: u32 = 106;

const fn s_mov_b32(sdst: u32, src0: u32) -> u32 {
    0xBE80_0300 | sdst << 16 | src0
}
const fn s_and_b32(sdst: u32, src0: u32, src1: u32) -> u32 {
    0x8000_0000 | 0x0E << 23 | sdst << 16 | src1 << 8 | src0
}
/// SOPP with a branch offset in dwords from the next instruction.
const fn sopp(op: u32, offset: i16) -> u32 {
    0xBF80_0000 | op << 16 | offset as u16 as u32
}
const fn vop1_mov(vdst: u32, src0: u32) -> u32 {
    0x7E00_0200 | vdst << 17 | src0
}
const fn vop2(op: u32, vdst: u32, src0: u32, vsrc1: u32) -> u32 {
    op << 25 | vdst << 17 | (vsrc1 & 0xFF) << 9 | src0
}
const fn vopc(op: u32, src0: u32, vsrc1: u32) -> u32 {
    0x7C00_0000 | op << 17 | (vsrc1 & 0xFF) << 9 | src0
}
const V: u32 = 256;
const fn inline(n: u32) -> u32 {
    128 + n
}
const V_LSHLREV_B32: u32 = 0x1A;
const V_AND_B32: u32 = 0x1B;
const V_OR_B32: u32 = 0x1C;
const V_ADD_NC_U32: u32 = 0x25;
const V_CMP_EQ_U32: u32 = 0xC2;
const V_CMP_GT_U32: u32 = 0xC4;
const S_BRANCH: u32 = 0x02;
const S_CBRANCH_EXECZ: u32 = 0x08;

/// The console program (see the module notes). User SGPRs: s0..s3 root constants, s4 the
/// table of the output buffer; s5 the group id.
fn program() -> Vec<u32> {
    program_with(&[
        // A: header
        vop2(V_ADD_NC_U32, 1, inline(1), V + 1),
        vopc(V_CMP_EQ_U32, inline(0), V + 2),       // stay while v2 == 0
        s_and_b32(EXEC_LO, EXEC_LO, VCC_LO),
        sopp(S_CBRANCH_EXECZ, 1),                   // -> A exit
        sopp(S_BRANCH, -5),                         // A latch -> A header
        // A exit
        s_mov_b32(EXEC_LO, 20),
        // B: header
        vop2(V_ADD_NC_U32, 3, inline(1), V + 3),
        vopc(V_CMP_GT_U32, inline(8), V + 3),       // stay while 8 > v3
        s_and_b32(EXEC_LO, EXEC_LO, VCC_LO),
        sopp(S_CBRANCH_EXECZ, 1),                   // -> B exit
        sopp(S_BRANCH, -5),                         // B latch -> B header
        // B exit
        s_mov_b32(EXEC_LO, 20),
    ])
}

/// Loops nested: an outer loop of 4 passes (count in v1) around an inner loop (count of all
/// its iterations in v3) that the lanes with `(tid & 3) | group == 0` never leave by their own
/// test, and every other lane leaves after one iteration. Each lane stores `outer << 16 |
/// inner`. A lane cut by the inner loop's limit must leave the outer loop at its next latch
/// (outer 1, inner 4,096); were the inner loop entered again on each outer pass with a fresh
/// count, it would run to the limit four times (outer 4, inner 16,384).
fn nested_program() -> Vec<u32> {
    program_with(&[
        // outer: header
        vop2(V_ADD_NC_U32, 1, inline(1), V + 1),
        s_mov_b32(22, EXEC_LO),                     // s22 = exec at the outer pass
        // inner: header
        vop2(V_ADD_NC_U32, 3, inline(1), V + 3),
        vopc(V_CMP_EQ_U32, inline(0), V + 2),       // stay while v2 == 0
        s_and_b32(EXEC_LO, EXEC_LO, VCC_LO),
        sopp(S_CBRANCH_EXECZ, 1),                   // -> inner exit
        sopp(S_BRANCH, -5),                         // inner latch -> inner header
        // inner exit
        s_mov_b32(EXEC_LO, 22),
        vopc(V_CMP_GT_U32, inline(4), V + 1),       // stay while 4 > v1
        s_and_b32(EXEC_LO, EXEC_LO, VCC_LO),
        sopp(S_CBRANCH_EXECZ, 1),                   // -> outer exit
        sopp(S_BRANCH, -12),                        // outer latch -> outer header
        // outer exit
        s_mov_b32(EXEC_LO, 20),
    ])
}

/// The program around `loops`: counts in v1 and v3 start at 0, v2 = `(tid & 3) | group`,
/// s20 = exec; after them each lane stores `v1 << 16 | v3` at its index.
fn program_with(loops: &[u32]) -> Vec<u32> {
    let mut w = vec![
        s_mov_b32(21, 5), // s21 = group id
        s_mov_b32(5, inline(0)),
    ];
    // s_load_dwordx4 s[8:11], s[4:5], 0
    w.extend([0x3D << 26 | 0x02 << 18 | 8 << 6 | 4 >> 1, 125 << 25]);
    w.extend([
        vop1_mov(1, inline(0)),                     // v1 = loop A count
        vop1_mov(3, inline(0)),                     // v3 = loop B count
        vop2(V_AND_B32, 2, inline(3), V),           // v2 = tid & 3
        vop2(V_OR_B32, 2, 21, V + 2),               // v2 |= group
        s_mov_b32(20, EXEC_LO),                     // s20 = exec
    ]);
    w.extend_from_slice(loops);
    w.extend([
        vop2(V_LSHLREV_B32, 4, inline(16), V + 1), // v4 = A << 16
        vop2(V_OR_B32, 4, V + 4, V + 3),           // v4 |= B
        vop1_mov(5, 21),                           // v5 = group
        vop2(V_LSHLREV_B32, 5, inline(6), V + 5),  // v5 = group * 64
        vop2(V_ADD_NC_U32, 5, V + 5, V),           // v5 += tid
        vop2(V_LSHLREV_B32, 5, inline(2), V + 5),  // v5 *= 4
    ]);
    // buffer_store_dword v4, v5, s[8:11], 0 offen
    w.extend([0xE000_0000 | 0x1C << 18 | 1 << 12, 0x80 << 24 | (8 >> 2) << 16 | 4 << 8 | 5]);
    w.push(sopp(0x01, 0)); // s_endpgm
    w
}

fn translate_words(words: &[u32]) -> Vec<u8> {
    let native = NativeProgram {
        stage: HwStage::Cs,
        wave64: false,
        vgprs: 8,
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
            rsrc2: 5 << 1 | 1 << 7, // 5 user SGPRs (s0..s4), the group id in s5
            threads: [THREADS, 1, 1],
        }),
        code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
    };
    let p = ir::build(&native.code, native.wave64, native.vgprs).expect("ir::build");
    let st = structure::structure(&p).expect("structure");
    let res = resource::track(&p, &native.layout, native.stage, Some(&st)).expect("resource::track");
    let io = io::raise(&p, &native).expect("io::raise");
    let l = lower::lower(&lower::Parts {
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
    .expect("lower");
    l.dxil
}

#[test]
#[ignore = "requires dxil.dll and an isolated process for the translator options"]
fn amd_loop_exit_dxil_validates() {
    let mut v = validator::Validator::load(validator::Validator::default_path().as_deref()).expect("dxil.dll");
    for program in [program(), nested_program()] {
        super::set_amd_loops(false, false);
        let original = translate_words(&program);
        super::set_amd_loops(true, false);
        assert!(super::loop_exit() && super::join_edges());
        let mut dxil = translate_words(&program);
        assert_ne!(original, dxil, "fixture did not exercise AMD loop lowering");
        v.validate(&mut dxil).expect("DXIL validation failed");
    }
}
