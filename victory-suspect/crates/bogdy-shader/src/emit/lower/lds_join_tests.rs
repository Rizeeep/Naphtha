//! `SUSPECT_LDS_JOIN` ([`super::lds_join`]): the meetings of the two host waves of a split console
//! wave that it leaves out, those it keeps, and the plain translation with it off. Synthetic
//! compute programs of one console wave (64 x 1 x 1) on a host of 32-lane waves.

use super::{Lowered, Parts, TEST_HOST_WAVE32, TEST_LDS_JOIN, lds_join_asked, lower};
use crate::emit::validator::Validator;
use crate::native::{
    ComputeIo, HwStage, NativeProgram, ResourceType, RootParam, RootType, StageIo, UsedResource,
};
use crate::{io, ir, resource, structure, with_translation_setting};

/// One console wave with `lds_bytes` of LDS. Load the output UAV from the table in s4, pass
/// s0..s3 to the body in v1..v4 (v0: the thread's number), and store v0 at byte zero.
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

/// `body` lowered with the switch on (`join`) or off, on a host of 32-lane waves: a split program.
fn lowered(body: &[u32], join: Option<bool>) -> Lowered {
    let native = compute(body, 512);
    let p = ir::build(&native.code, native.wave64, native.vgprs).expect("IR");
    let st = structure::structure(&p).expect("structure");
    let res = resource::track(&p, &native.layout, native.stage, Some(&st)).expect("resources");
    let io = io::raise(&p, &native).expect("IO");
    with_translation_setting(&TEST_HOST_WAVE32, Some(true), || {
        with_translation_setting(&TEST_LDS_JOIN, join, || {
            let parts = Parts {
                native: &native,
                p: &p,
                st: &st,
                io: &io,
                res: &res,
                inputs: Vec::new(),
                outputs: Vec::new(),
                prims: Vec::new(),
                mesh_stride: 0,
            };
            let low = lower(&parts).expect("lowering");
            assert_eq!(
                low.wave_size,
                Some(32),
                "a console wave of 64 in two host waves"
            );
            low
        })
    })
}

/// The host's validator accepts `dxil` (where it is found: `SUSPECT_DXIL` or the Windows SDK).
fn validate(dxil: &[u8]) {
    match Validator::load(Validator::default_path().as_deref()) {
        Ok(mut v) => v.validate(&mut dxil.to_vec()).expect("DXIL validation"),
        Err(e) if std::env::var_os("SUSPECT_DXIL").is_some() => panic!("SUSPECT_DXIL: {e}"),
        Err(_) => {}
    }
}

/// The meetings made and left out with the switch on and off. Without a test's override the
/// translation is the one `SUSPECT_LDS_JOIN` asks for: with the switch not set, the one made off.
fn meetings(body: &[u32]) -> ([u32; 2], [u32; 2]) {
    let on = lowered(body, Some(true));
    let off = lowered(body, Some(false));
    let unset = lowered(body, None);
    let asked = if lds_join_asked(std::env::var("SUSPECT_LDS_JOIN").ok().as_deref()) {
        &on
    } else {
        &off
    };
    assert_eq!(asked.dxil, unset.dxil, "the switch is off unless asked");
    assert_eq!(asked.lds_meetings, unset.lds_meetings);
    validate(&on.dxil);
    validate(&off.dxil);
    assert_eq!(
        on.lds_meetings[0] + on.lds_meetings[1],
        off.lds_meetings[0] + off.lds_meetings[1]
    );
    if on.lds_meetings == off.lds_meetings {
        assert_eq!(on.dxil, off.dxil, "the same meetings, the same translation");
    } else {
        assert_ne!(on.dxil, off.dxil);
    }
    (on.lds_meetings, off.lds_meetings)
}

const fn v_mov(dst: u32, src: u32) -> u32 {
    0x7E00_0200 | dst << 17 | src
}
/// Operand codes: an inline integer 0..64, a VGPR, the literal that follows.
const fn int(n: u32) -> u32 {
    128 + n
}
const fn v(r: u32) -> u32 {
    256 + r
}
const LITERAL: u32 = 255;
/// A DS instruction: `op`, address VGPR, first data VGPR, destination VGPR, the two offsets.
const fn ds(op: u32, addr: u32, data0: u32, vdst: u32, off0: u32, off1: u32) -> [u32; 2] {
    [
        0xD800_0000 | op << 18 | off1 << 8 | off0,
        vdst << 24 | data0 << 8 | addr,
    ]
}
const WRITE_B32: u32 = 0x0D;
const WRITE_B64: u32 = 0x4D;
const READ_B32: u32 = 0x36;
const WAIT: u32 = 0xBF8C_C07F; // s_waitcnt lgkmcnt(0)
/// v5 = the thread's number * 4: an address every lane has its own of.
const OWN_ADDRESS: u32 = 0x340A_0082; // v_lshlrev_b32 v5, 2, v0

fn program(parts: &[&[u32]]) -> Vec<u32> {
    parts.concat()
}

#[test]
fn the_switch_reads_one_or_on() {
    for (value, on) in [
        (None, false),
        (Some(""), false),
        (Some("0"), false),
        (Some("off"), false),
        (Some("yes"), false),
        (Some("1"), true),
        (Some(" 1 "), true),
        (Some("on"), true),
        (Some("ON"), true),
    ] {
        assert_eq!(lds_join_asked(value), on, "{value:?}");
    }
}

/// Mandy's case: two writes at constant addresses one dword apart, then a read of a third dword.
/// No dword is touched by two of them: no meeting is needed, also not before the first access
/// (nothing lies before it since the start).
#[test]
fn constant_addresses_apart_leave_out_their_meetings() {
    let body = program(&[
        &[v_mov(1, int(0)), v_mov(2, v(0))],
        &ds(WRITE_B32, 1, 2, 0, 0, 0),
        &ds(WRITE_B32, 1, 2, 0, 4, 0),
        &ds(READ_B32, 1, 0, 0, 8, 0),
        &[WAIT],
    ]);
    let (on, off) = meetings(&body);
    assert_eq!(off, [3, 0]);
    assert_eq!(on, [0, 3]);
}

/// Writes of 0 at addresses each lane has its own of: in whatever order the halves make them,
/// every byte ends as 0. The read after them keeps its meeting.
#[test]
fn writes_of_one_constant_fill_leave_out_their_meetings() {
    let body = program(&[
        &[OWN_ADDRESS, v_mov(6, int(0))],
        &ds(WRITE_B32, 5, 6, 0, 0, 0),
        &ds(WRITE_B32, 5, 6, 0, 0, 1), // offset 256
        &ds(READ_B32, 5, 0, 0, 4, 0),
        &[WAIT],
    ]);
    let (on, off) = meetings(&body);
    assert_eq!(off, [3, 0]);
    assert_eq!(on, [1, 2]);
}

/// The same with a constant whose bytes differ (0x12345678): not a fill, and the addresses are
/// the lanes' own, so every meeting stays.
#[test]
fn a_constant_of_different_bytes_is_no_fill() {
    let body = program(&[
        &[OWN_ADDRESS, v_mov(6, LITERAL), 0x1234_5678],
        &ds(WRITE_B32, 5, 6, 0, 0, 0),
        &ds(WRITE_B32, 5, 6, 0, 0, 1),
        &ds(READ_B32, 5, 0, 0, 4, 0),
        &[WAIT],
    ]);
    let (on, off) = meetings(&body);
    assert_eq!(off, [3, 0]);
    assert_eq!(on, off);
}

/// A write at constant dword 0, a second write, then a read of dword 5 that neither constant
/// write touches. With the second write at constant dword 1 the read needs no meeting; at an
/// address each lane has its own of (not known), the read keeps it.
#[test]
fn an_unknown_address_keeps_the_meeting() {
    let at = |second: &[u32]| {
        program(&[
            &[OWN_ADDRESS, v_mov(1, int(0))],
            &ds(WRITE_B32, 1, 0, 0, 0, 0),
            second,
            &ds(READ_B32, 1, 0, 0, 20, 0),
            &[WAIT],
        ])
    };
    let (known, _) = meetings(&at(&ds(WRITE_B32, 1, 0, 0, 4, 0)));
    assert_eq!(known, [0, 3]);
    let (unknown, off) = meetings(&at(&ds(WRITE_B32, 5, 0, 0, 0, 0)));
    assert_eq!(off, [3, 0]);
    // the first write's needs none (nothing before it); the other two stay
    assert_eq!(unknown, [2, 1]);
}

/// Accesses that touch the same dword keep the meeting between them: a read of what was
/// written, a write over what was read or written, a 64-bit write and a read of its upper
/// dword, and a write not aligned to its size (bytes 2..6 reach dwords 0 and 1).
#[test]
fn overlapping_constant_addresses_keep_the_meeting() {
    let first = |access: &[u32], then: &[u32]| {
        program(&[
            &[v_mov(1, int(0)), v_mov(2, v(0)), v_mov(3, v(0))],
            access,
            then,
            &[WAIT],
        ])
    };
    for (what, body) in [
        (
            "read after write",
            first(&ds(WRITE_B32, 1, 2, 0, 0, 0), &ds(READ_B32, 1, 0, 0, 0, 0)),
        ),
        (
            "write after read",
            first(&ds(READ_B32, 1, 0, 0, 0, 0), &ds(WRITE_B32, 1, 2, 0, 0, 0)),
        ),
        (
            "write after write",
            first(&ds(WRITE_B32, 1, 2, 0, 0, 0), &ds(WRITE_B32, 1, 0, 0, 0, 0)),
        ),
        (
            "upper dword of a 64-bit write",
            first(&ds(WRITE_B64, 1, 2, 0, 0, 0), &ds(READ_B32, 1, 0, 0, 4, 0)),
        ),
        (
            "unaligned write",
            first(&ds(WRITE_B32, 1, 2, 0, 2, 0), &ds(READ_B32, 1, 0, 0, 4, 0)),
        ),
    ] {
        let (on, off) = meetings(&body);
        assert_eq!(
            off,
            if what == "write after read" {
                [1, 1]
            } else {
                [2, 0]
            },
            "{what}"
        );
        // the first access needs none (nothing before it), the second keeps its own
        assert_eq!(on, [1, 1], "{what}");
    }
    // the same pairs a dword apart need none
    let (apart, _) = meetings(&first(
        &ds(WRITE_B64, 1, 2, 0, 0, 0),
        &ds(READ_B32, 1, 0, 0, 8, 0),
    ));
    assert_eq!(apart, [0, 2]);
}

/// A read of dword 0 and a write of it in a loop the whole wave goes around four times: the
/// write needs the meeting after the read, and the read the one after the write of the round
/// before, which comes over the loop's back edge. Straight, without the loop, the read needs
/// none (nothing before it).
#[test]
fn a_write_over_the_back_edge_keeps_the_meeting() {
    let round: [&[u32]; 3] = [
        &ds(READ_B32, 1, 0, 6, 0, 0),
        &[WAIT],
        &ds(WRITE_B32, 1, 0, 0, 0, 0),
    ];
    let looped = program(&[
        &[0xBE8C_0384, v_mov(1, int(0))], // s_mov_b32 s12, 4
        &round.concat(),
        &[
            0x808C_810C, // s_sub_u32 s12, s12, 1
            0xBF07_800C, // s_cmp_lg_u32 s12, 0
            0xBF85_FFF8, // s_cbranch_scc1 (the read)
            v_mov(0, v(6)),
        ],
    ]);
    let straight = program(&[&[v_mov(1, int(0))], &round.concat(), &[v_mov(0, v(6))]]);
    let (on, off) = meetings(&looped);
    assert_eq!(off, [2, 0]);
    assert_eq!(on, [2, 0]);
    let (on, _) = meetings(&straight);
    assert_eq!(on, [1, 1]);
}

/// Writes on both ways of a branch the wave takes together, then a read of dword 1: kept where
/// one way writes dword 1, left out where neither does.
#[test]
fn a_write_on_one_way_of_a_branch_keeps_the_meeting() {
    let branch = |one_way: u32| {
        program(&[
            &[v_mov(1, int(0))],
            &ds(WRITE_B32, 1, 0, 0, 0, 0), // dword 0
            &[
                0xBF06_8000, // s_cmp_eq_u32 s0, 0
                0xBF85_0003, // s_cbranch_scc1 (the other way)
            ],
            &ds(WRITE_B32, 1, 0, 0, one_way, 0),
            &[0xBF82_0002],                // s_branch (the join)
            &ds(WRITE_B32, 1, 0, 0, 8, 0), // the other way: dword 2
            &ds(READ_B32, 1, 0, 0, 4, 0),  // the join: dword 1
            &[WAIT],
        ])
    };
    let (on, off) = meetings(&branch(4));
    assert_eq!(off, [4, 0]);
    assert_eq!(on, [1, 3]);
    let (on, _) = meetings(&branch(12));
    assert_eq!(on, [0, 4]);
}

/// An address set to a constant only under a lane mask (lanes 0..31) is not one every lane
/// holds after it: the read through it keeps its meeting. Set for every lane, it needs none.
#[test]
fn an_address_set_under_a_lane_mask_keeps_the_meeting() {
    let with = |guarded: bool| {
        let set: &[u32] = if guarded {
            &[
                0x7D88_00A0, // v_cmp_gt_u32 vcc, 32, v0
                0xBE8C_246A, // s_and_saveexec_b64 s[12:13], vcc
                v_mov(7, int(0)),
                0xBEFE_040C, // s_mov_b64 exec, s[12:13]
            ]
        } else {
            &[v_mov(7, int(0))]
        };
        program(&[
            &[v_mov(1, int(0))],
            &ds(WRITE_B32, 1, 0, 0, 0, 0),
            set,
            &ds(READ_B32, 7, 0, 0, 16, 0),
            &[WAIT],
        ])
    };
    let (on, off) = meetings(&with(true));
    assert_eq!(off, [2, 0]);
    // the write's needs none (nothing before it); the read's stays
    assert_eq!(on, [1, 1]);
    let (on, _) = meetings(&with(false));
    assert_eq!(on, [0, 2]);
}

/// A write of another value at constant dword 0, a write of 0 at constant dword 1, then writes
/// of 0 at the lanes' own addresses (lane 0's is dword 0). The second write may join the first
/// (dwords apart), and the fill the second (the same fill); not both, or the fill and the write
/// of another value at dword 0 would share a stretch, in no order the console has. The second
/// write keeps its meeting.
#[test]
fn a_fill_does_not_join_a_write_of_another_value() {
    let body = program(&[
        &[OWN_ADDRESS, v_mov(1, int(0)), v_mov(6, int(0))],
        &ds(WRITE_B32, 1, 0, 0, 0, 0), // dword 0: the thread's number
        &ds(WRITE_B32, 1, 6, 0, 4, 0), // dword 1: 0
        &ds(WRITE_B32, 5, 6, 0, 0, 0), // the lanes' own: 0
        &ds(READ_B32, 5, 0, 0, 0, 1),  // the lanes' own, 256 on
        &[WAIT],
    ]);
    let (on, off) = meetings(&body);
    assert_eq!(off, [4, 0]);
    // left out: the first write's (nothing before it) and the fill's; kept: the second write's
    // and the read's
    assert_eq!(on, [2, 2]);
}
