//! The mesh fold (`SUSPECT_MESH_FOLD`): when it folds and when it refuses, the reads it moves,
//! an interpreter that runs a group's threads before and the folded wave's rounds after on
//! random programs, and the DXIL validator on folded containers. Ported tests: see NOTICE.md.

use std::collections::{BTreeMap, BTreeSet};

use crate::emit::bitcode::opt::{FOLD, MODULE};
use crate::emit::bitcode::{Attr, Bin, Cast, Const, Module, Op, Term, V, for_each_operand, pred};
use crate::emit::container::SigElement;
use crate::emit::lower::TEST_HOST_WAVE32;
use crate::emit::passes101::with_mesh_fold;
use crate::emit::shader::{Mesh, SLOT_SHIFTS, Shader};
use crate::emit::validator::Validator;

/// Runs `f` as on a host of 32-lane waves (`wave32`) and the switch at `on`.
fn host<R>(wave32: bool, on: bool, f: impl FnOnce() -> R) -> R {
    crate::with_translation_setting(&TEST_HOST_WAVE32, Some(wave32), || with_mesh_fold(on, f))
}

fn fold(s: &mut Shader) -> bool {
    host(true, true, || s.fold_mesh_wave32(FOLD))
}

/// Whether every value is read where it is defined (a dominating block, earlier in its own
/// block, or at the end of a phi's predecessor), every instruction stands once, and every
/// phi has a value for each predecessor.
fn ssa_ok(m: &Module) -> Result<(), String> {
    let tree = m.dominator_tree();
    let dom = |a: usize, b: usize| Module::dominates(&tree.idom, a, b);
    let mut place: Vec<Option<(usize, usize)>> = vec![None; m.insts.len()];
    for &b in &tree.order {
        for (k, &i) in m.blocks[b].phis.iter().chain(&m.blocks[b].body).enumerate() {
            if place[i as usize].replace((b, k)).is_some() {
                return Err(format!("instruction {i} stands twice"));
            }
        }
    }
    let at_end = |v: V, b: usize| match v {
        V::Inst(x) => place[x as usize].is_some_and(|(d, _)| dom(d, b)),
        _ => true,
    };
    for &b in &tree.order {
        let blk = &m.blocks[b];
        for (k, &i) in blk.phis.iter().chain(&blk.body).enumerate() {
            match &m.insts[i as usize].op {
                Op::Phi(inc) => {
                    if k >= blk.phis.len() {
                        return Err(format!("phi {i} in a body"));
                    }
                    for &p in &tree.preds[b] {
                        let Some(&(v, _)) = inc.iter().find(|x| x.1 == p) else {
                            return Err(format!("phi {i} of block {b} has no value from {p}"));
                        };
                        if !at_end(v, p) {
                            return Err(format!(
                                "phi {i} of block {b}: {v:?} not there at the end of {p}"
                            ));
                        }
                    }
                }
                op => {
                    let mut ok = true;
                    for_each_operand(op, |v| {
                        if let V::Inst(x) = v {
                            ok &= match place[x as usize] {
                                Some((d, at)) if d == b => at < k,
                                Some((d, _)) => dom(d, b),
                                None => false,
                            };
                        }
                    });
                    if !ok {
                        return Err(format!(
                            "instruction {i} of block {b} reads a value not defined above it"
                        ));
                    }
                }
            }
        }
        match blk.term {
            Some(Term::CondBr(c, ..)) if !at_end(c, b) => return Err(format!("branch of {b}")),
            None => return Err(format!("block {b} without an end")),
            _ => {}
        }
    }
    Ok(())
}

/// What a module looks like, to tell that a refusal changed nothing.
fn fingerprint(m: &Module) -> String {
    format!(
        "{:?}|{}|{}|{}",
        m.blocks,
        m.insts.len(),
        m.consts.len(),
        m.funcs.len()
    )
}

// ---- an interpreter of one thread (or one folded lane) of a mesh program ----

/// A mesh group's outputs: the counts, and each slot written below them.
#[derive(Debug, Default, PartialEq)]
struct Outputs {
    counts: (u64, u64),
    /// (output, row, column, vertex) -> bits.
    vertices: BTreeMap<(u64, u64, u64, u64), u64>,
    /// (output, row, column, primitive) -> bits.
    primitives: BTreeMap<(u64, u64, u64, u64), u64>,
    indices: BTreeMap<u64, [u64; 3]>,
}

#[derive(Default)]
struct Raw {
    counts: Vec<(u64, u64)>,
    vertices: BTreeMap<(u64, u64, u64, u64), u64>,
    primitives: BTreeMap<(u64, u64, u64, u64), u64>,
    indices: BTreeMap<u64, [u64; 3]>,
    /// Per `waveReadLaneFirst`, the values it read.
    firsts: BTreeMap<u32, BTreeSet<u64>>,
}

fn mask(bits: u32) -> u64 {
    if bits >= 64 {
        u64::MAX
    } else {
        (1 << bits) - 1
    }
}

fn signed(bits: u32, x: u64) -> i64 {
    if bits < 64 && x >> (bits - 1) & 1 != 0 {
        (x | !mask(bits)) as i64
    } else {
        x as i64
    }
}

/// Runs thread `tid` of group `gid` (waveReadLaneFirst gives its operand: the fold leaves only
/// those of values the same in every lane).
fn run_thread(m: &Module, tid: u32, gid: u32, memory: &[u32], out: &mut Raw) {
    let mut vals: Vec<Option<Vec<u64>>> = vec![None; m.insts.len()];
    let eval = |vals: &[Option<Vec<u64>>], v: V| -> Vec<u64> {
        match v {
            V::Inst(i) => vals[i as usize]
                .clone()
                .expect("a value defined before its use"),
            V::Const(c) => match (&m.consts[c as usize].1, m.int_bits(m.consts[c as usize].0)) {
                (Const::Int(x), Some(bits)) => vec![*x as u64 & mask(bits)],
                (Const::Float(bits), _) => vec![u64::from(*bits)],
                _ => vec![0],
            },
            _ => vec![0],
        }
    };
    let one = |vals: &[Option<Vec<u64>>], v: V| eval(vals, v)[0];
    let (mut b, mut from) = (0usize, usize::MAX);
    for _ in 0..100_000 {
        let blk = &m.blocks[b];
        let joined: Vec<(u32, Vec<u64>)> = blk
            .phis
            .iter()
            .map(|&p| {
                let Op::Phi(inc) = &m.insts[p as usize].op else {
                    panic!("a join")
                };
                let v = inc
                    .iter()
                    .find(|x| x.1 == from)
                    .expect("a value for the edge taken");
                (p, eval(&vals, v.0))
            })
            .collect();
        for (p, x) in joined {
            vals[p as usize] = Some(x);
        }
        for &i in &blk.body {
            let inst = &m.insts[i as usize];
            let bits = m.int_bits(inst.ty);
            let float = |x: u64| f32::from_bits(x as u32);
            let r: Vec<u64> = match &inst.op {
                Op::Bin(op, x, y) => {
                    let (x, y) = (one(&vals, *x), one(&vals, *y));
                    vec![match bits {
                        Some(bits) => {
                            let r = match op {
                                Bin::Add => x.wrapping_add(y),
                                Bin::Sub => x.wrapping_sub(y),
                                Bin::Mul => x.wrapping_mul(y),
                                Bin::And => x & y,
                                Bin::Or => x | y,
                                Bin::Xor => x ^ y,
                                Bin::Shl => x.checked_shl(y as u32).unwrap_or(0),
                                Bin::LShr => x.checked_shr(y as u32).unwrap_or(0),
                                Bin::AShr => (signed(bits, x) >> (y as u32).min(63)) as u64,
                                Bin::UDiv => x.checked_div(y).unwrap_or(0),
                                Bin::URem => x.checked_rem(y).unwrap_or(0),
                                _ => panic!("a division the programs do not make"),
                            };
                            r & mask(bits)
                        }
                        None => {
                            let (x, y) = (float(x), float(y));
                            let r = match op {
                                Bin::Add => x + y,
                                Bin::Sub => x - y,
                                _ => x * y,
                            };
                            u64::from(r.to_bits())
                        }
                    }]
                }
                Op::Cmp(p, x, y) => {
                    let wide = m.int_bits(m.type_of(*x));
                    let (x, y) = (one(&vals, *x), one(&vals, *y));
                    let holds = match wide {
                        Some(bits) => {
                            let (sx, sy) = (signed(bits, x), signed(bits, y));
                            match *p {
                                pred::EQ => x == y,
                                pred::NE => x != y,
                                pred::IUGT => x > y,
                                pred::IUGE => x >= y,
                                pred::IULT => x < y,
                                pred::IULE => x <= y,
                                pred::SGT => sx > sy,
                                pred::SGE => sx >= sy,
                                pred::SLT => sx < sy,
                                _ => sx <= sy,
                            }
                        }
                        None => {
                            let (x, y) = (float(x), float(y));
                            if x.is_nan() || y.is_nan() {
                                p & 8 != 0
                            } else {
                                (p & 1 != 0 && x == y)
                                    || (p & 2 != 0 && x > y)
                                    || (p & 4 != 0 && x < y)
                            }
                        }
                    };
                    vec![u64::from(holds)]
                }
                Op::Select(c, t, f) => {
                    if one(&vals, *c) != 0 {
                        eval(&vals, *t)
                    } else {
                        eval(&vals, *f)
                    }
                }
                Op::Cast(op, x) => {
                    let from_bits = m.int_bits(m.type_of(*x));
                    let x = one(&vals, *x);
                    vec![match (op, from_bits, bits) {
                        (Cast::Bitcast | Cast::ZExt, _, _) => x,
                        (Cast::SExt, Some(f), Some(t)) => signed(f, x) as u64 & mask(t),
                        (Cast::Trunc, _, Some(t)) => x & mask(t),
                        _ => panic!("a cast the programs do not make"),
                    }]
                }
                Op::Extract(agg, k) => vec![eval(&vals, *agg)[*k as usize]],
                Op::Call(f, args) => {
                    let a: Vec<u64> = args.iter().map(|&v| one(&vals, v)).collect();
                    let name = m.funcs[*f as usize].name.as_str();
                    let short = name.strip_prefix("dx.op.").unwrap_or(name);
                    let class = short.split('.').next().unwrap();
                    match class {
                        "flattenedThreadIdInGroup" => vec![u64::from(tid)],
                        "threadIdInGroup" => vec![if a[1] == 0 { u64::from(tid) } else { 0 }],
                        "groupId" => vec![if a[1] == 0 { u64::from(gid) } else { 0 }],
                        "setMeshOutputCounts" => {
                            out.counts.push((a[1], a[2]));
                            vec![0]
                        }
                        "emitIndices" => {
                            out.indices.insert(a[1], [a[2], a[3], a[4]]);
                            vec![0]
                        }
                        "storeVertexOutput" => {
                            out.vertices.insert((a[1], a[2], a[3], a[5]), a[4]);
                            vec![0]
                        }
                        "storePrimitiveOutput" => {
                            out.primitives.insert((a[1], a[2], a[3], a[5]), a[4]);
                            vec![0]
                        }
                        "rawBufferLoad" => {
                            let base = (a[2] / 4) as usize;
                            let w = |k: usize| u64::from(memory[(base + k) % memory.len()]);
                            vec![w(0), w(1), w(2), w(3), 0]
                        }
                        "createHandleFromBinding" | "createHandleFromHeap" | "annotateHandle" => {
                            vec![0]
                        }
                        "waveReadLaneFirst" => {
                            out.firsts.entry(i).or_default().insert(a[1]);
                            vec![a[1]]
                        }
                        "binary" => vec![match a[0] {
                            37 => (a[1] as u32 as i32).max(a[2] as u32 as i32) as u32 as u64,
                            38 => (a[1] as u32 as i32).min(a[2] as u32 as i32) as u32 as u64,
                            39 => a[1].max(a[2]),
                            40 => a[1].min(a[2]),
                            c => panic!("binary {c}"),
                        }],
                        "tertiary" => vec![match a[0] {
                            48 | 49 => a[1].wrapping_mul(a[2]).wrapping_add(a[3]) & mask(32),
                            51 | 52 => {
                                let (width, offset, val) =
                                    ((a[1] as u32) & 31, (a[2] as u32) & 31, a[3] as u32);
                                u64::from(if width == 0 {
                                    0
                                } else if width + offset < 32 {
                                    let shl = val << (32 - width - offset);
                                    if a[0] == 51 {
                                        ((shl as i32) >> (32 - width)) as u32
                                    } else {
                                        shl >> (32 - width)
                                    }
                                } else if a[0] == 51 {
                                    ((val as i32) >> offset) as u32
                                } else {
                                    val >> offset
                                })
                            }
                            c => panic!("tertiary {c}"),
                        }],
                        "quaternary" if a[0] == 53 => {
                            let (width, offset) = ((a[1] as u32) & 31, (a[2] as u32) & 31);
                            let bits = ((1u64 << width) - 1) << offset;
                            vec![((a[3] << offset) & bits | a[4] & !bits) & mask(32)]
                        }
                        _ => panic!("a call the interpreter does not know: {name}"),
                    }
                }
                _ => panic!("an instruction the programs do not make"),
            };
            vals[i as usize] = Some(r);
        }
        from = b;
        b = match blk.term.expect("a terminator") {
            Term::Ret => return,
            Term::Br(t) => t,
            Term::CondBr(c, t, f) => {
                if one(&vals, c) != 0 {
                    t
                } else {
                    f
                }
            }
        };
    }
    panic!("a thread that does not end");
}

/// Whether every `waveReadLaneFirst` read one value in all the threads of group `gid`.
fn firsts_alike(m: &Module, lanes: u32, gid: u32, memory: &[u32]) -> bool {
    let mut raw = Raw::default();
    for tid in 0..lanes {
        run_thread(m, tid, gid, memory, &mut raw);
    }
    raw.firsts.values().all(|v| v.len() == 1)
}

/// Runs every one of `lanes` threads of group `gid`: the counts all of them made (each one
/// call, the same counts) and the slots below them.
fn group(m: &Module, lanes: u32, gid: u32, memory: &[u32]) -> Outputs {
    let mut raw = Raw::default();
    for tid in 0..lanes {
        let before = raw.counts.len();
        run_thread(m, tid, gid, memory, &mut raw);
        assert_eq!(raw.counts.len(), before + 1, "thread {tid}: one count call");
    }
    let counts = raw.counts[0];
    assert!(
        raw.counts.iter().all(|&c| c == counts),
        "counts the same in every thread"
    );
    let (v, p) = counts;
    Outputs {
        counts,
        vertices: raw.vertices.into_iter().filter(|e| e.0.3 < v).collect(),
        primitives: raw.primitives.into_iter().filter(|e| e.0.3 < p).collect(),
        indices: raw.indices.into_iter().filter(|e| e.0 < p).collect(),
    }
}

// ---- programs ----

fn position(row: u32) -> SigElement {
    SigElement {
        name: if row == 0 {
            "SV_Position".into()
        } else {
            "TEXCOORD".into()
        },
        index: if row == 0 { 0 } else { row - 1 },
        kind: if row == 0 { 3 } else { 0 },
        comp: 9,
        interp: 0,
        row: Some(row),
        col: 0,
        cols: 4,
        usage: 0xF,
        half: false,
    }
}

fn mesh_shell(threads: u32, rows: u32) -> Shader {
    let mut s = Shader::new(false);
    s.threads = Some([threads, 1, 1]);
    s.mesh = Some(Mesh {
        max_vertices: threads,
        max_primitives: threads,
        topology: 2,
    });
    for row in 0..rows {
        s.outputs.push(position(row));
    }
    s
}

fn make_mesh(
    threads: u32,
    out_rows: u32,
    with_lds: bool,
    with_barrier: bool,
    with_quad: bool,
    with_uav_store: bool,
    dynamic_counts: bool,
) -> Shader {
    let mut s = mesh_shell(threads, out_rows);
    if with_lds {
        s.lds_dwords = 16;
        let _ = s.lds();
    }
    let b = s.entry;
    let void = s.t.void;
    let i32t = s.t.i32;
    let tid = s.op(
        b,
        "flattenedThreadIdInGroup.i32",
        Attr::ReadNone,
        i32t,
        96,
        &[],
    );
    let c_cnt = if dynamic_counts {
        tid
    } else {
        s.m.i32(threads)
    };
    s.op(
        b,
        "setMeshOutputCounts",
        Attr::NoUnwind,
        void,
        168,
        &[c_cnt, c_cnt],
    );
    if with_barrier {
        let m9 = s.m.i32(9);
        s.op(b, "barrier", Attr::NoDuplicate, void, 80, &[m9]);
    }
    if with_quad {
        let lane0 = s.m.i32(0);
        let _ = s.op(
            b,
            "quadReadLaneAt.i32",
            Attr::NoUnwind,
            i32t,
            122,
            &[tid, lane0],
        );
    }
    if with_uav_store {
        let uav = s.root_uav_handle(0);
        let zero = s.m.i32(0);
        let undef = s.m.undef(i32t);
        let mask = s.m.i8(1);
        let align = s.m.i32(4);
        s.op(
            b,
            "rawBufferStore.i32",
            Attr::NoUnwind,
            void,
            140,
            &[uav, zero, undef, tid, undef, undef, undef, mask, align],
        );
    }
    let z = s.m.i32(0);
    s.op(b, "emitIndices", Attr::NoUnwind, void, 169, &[tid, z, z, z]);
    s.m.terminate(b, Term::Ret);
    s
}

/// Counts in block 0 and anywhere, `flattenedThreadIdInGroup` calls, reached blocks, a wave
/// operation in block 0.
fn summary(m: &Module) -> (usize, usize, usize, usize, bool) {
    let reached = m.reached();
    let (mut counts_b0, mut counts_all, mut flat_calls, mut n_reached, mut wave_in_b0) =
        (0, 0, 0, 0, false);
    for (b, blk) in m.blocks.iter().enumerate() {
        if !reached[b] {
            continue;
        }
        n_reached += 1;
        for &i in &blk.body {
            if let Op::Call(f, args) = &m.insts[i as usize].op {
                let name = &m.funcs[*f as usize].name;
                let short = name.strip_prefix("dx.op.").unwrap_or(name);
                if b == 0 && short.starts_with("wave") {
                    wave_in_b0 = true;
                }
                match args.first().and_then(|&a| m.int_value(a)) {
                    Some(168) => {
                        counts_all += 1;
                        counts_b0 += usize::from(b == 0);
                    }
                    Some(96) => flat_calls += 1,
                    _ => {}
                }
            }
        }
    }
    (counts_b0, counts_all, flat_calls, n_reached, wave_in_b0)
}

fn validate(what: &str, container: &[u8]) {
    match Validator::load(Validator::default_path().as_deref()) {
        Ok(mut v) => v
            .validate(&mut container.to_vec())
            .unwrap_or_else(|e| panic!("DXIL validation, {what}: {e}")),
        Err(e) if std::env::var_os("SUSPECT_DXIL").is_some() => panic!("SUSPECT_DXIL: {e}"),
        Err(_) => {}
    }
}

fn memory(seed: u64) -> Vec<u32> {
    let mut x = seed | 1;
    (0..64)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 16) as u32 & 0x1FF
        })
        .collect()
}

// ---- when it folds ----

#[test]
fn mesh_fold_gating_conflicts_and_safety_preconditions() {
    // Off: untouched.
    let mut s_off = make_mesh(128, 1, false, false, false, false, false);
    assert!(!host(true, false, || s_off.fold_mesh_wave32(FOLD)));
    assert_eq!(s_off.threads, Some([128, 1, 1]));

    // No folding pass: untouched even when on.
    let mut s_opt0 = make_mesh(128, 1, false, false, false, false, false);
    assert!(!host(true, true, || s_opt0.fold_mesh_wave32(0)));
    assert_eq!(s_opt0.threads, Some([128, 1, 1]));

    // Waves of 64 on the host: untouched.
    let mut s_w64 = make_mesh(128, 1, false, false, false, false, false);
    assert!(!host(false, true, || s_w64.fold_mesh_wave32(FOLD)));
    assert_eq!(s_w64.threads, Some([128, 1, 1]));

    // 64, 96 and 128 threads fold to one wave of 32.
    for threads in [64, 96, 128] {
        let mut s = make_mesh(threads, 4, false, false, false, false, false);
        let before = group(&s.m, threads, 0, &[0; 4]);
        assert!(fold(&mut s), "threads={threads}");
        assert_eq!(s.threads, Some([32, 1, 1]));
        ssa_ok(&s.m).unwrap();
        let (cb0, call, flat, reached, wave_b0) = summary(&s.m);
        assert_eq!((cb0, call, flat, wave_b0), (1, 1, 1, false));
        assert!(reached >= 4);
        assert_eq!(group(&s.m, 32, 0, &[0; 4]), before);
        assert!(!s.finish().is_empty());
    }

    // waveReadLaneFirst of a constant is allowed (and, made in every round, made once
    // before the loop).
    let mut s_wrlf = make_mesh(128, 1, false, false, false, false, false);
    {
        let b = s_wrlf.entry;
        let i32t = s_wrlf.t.i32;
        let k = s_wrlf.m.i32(7);
        let _ = s_wrlf.op(b, "waveReadLaneFirst.i32", Attr::NoUnwind, i32t, 118, &[k]);
    }
    assert!(fold(&mut s_wrlf));
    ssa_ok(&s_wrlf.m).unwrap();
    assert!(
        summary(&s_wrlf.m).4,
        "the first lane's value of a constant moves before the loop"
    );

    // Unsafe programs never fold.
    let mut bad_rayquery = make_mesh(128, 1, false, false, false, false, false);
    {
        let b = bad_rayquery.entry;
        let i32t = bad_rayquery.t.i32;
        let zero = bad_rayquery.m.i32(0);
        let _ = bad_rayquery.op(b, "allocateRayQuery", Attr::NoUnwind, i32t, 178, &[zero]);
    }
    let mut bad_wave_sum = make_mesh(128, 1, false, false, false, false, false);
    {
        let b = bad_wave_sum.entry;
        let i32t = bad_wave_sum.t.i32;
        let zero = bad_wave_sum.m.i32(0);
        let _ = bad_wave_sum.op(
            b,
            "waveActiveOp.i32",
            Attr::NoUnwind,
            i32t,
            119,
            &[zero, zero, zero],
        );
    }
    // `SUSPECT_MESH_EXACT=report` and `verify` add the counts with atomics.
    let mut bad_atomic = make_mesh(128, 1, false, false, false, false, false);
    {
        let b = bad_atomic.entry;
        let i32t = bad_atomic.t.i32;
        let uav = bad_atomic.root_uav_handle(0);
        let (add, undef, one) = (
            bad_atomic.m.i32(0),
            bad_atomic.m.undef(i32t),
            bad_atomic.m.i32(1),
        );
        let args = [uav, add, add, undef, undef, one];
        let _ = bad_atomic.op(b, "atomicBinOp.i32", Attr::NoUnwind, i32t, 78, &args);
    }
    let mut bad_wave64 = make_mesh(128, 1, false, false, false, false, false);
    bad_wave64.wave_size = Some(64);
    let mut bad_threads = make_mesh(48, 1, false, false, false, false, false);
    bad_threads.threads = Some([48, 1, 1]);
    for (label, mut bad) in [
        ("lds", make_mesh(128, 1, true, false, false, false, false)),
        (
            "barrier",
            make_mesh(128, 1, false, true, false, false, false),
        ),
        ("quad", make_mesh(128, 1, false, false, true, false, false)),
        (
            "uav_store",
            make_mesh(128, 1, false, false, false, true, false),
        ),
        (
            "dynamic_counts",
            make_mesh(128, 1, false, false, false, false, true),
        ),
        ("allocateRayQuery", bad_rayquery),
        ("waveActiveOp", bad_wave_sum),
        ("report atomics", bad_atomic),
        ("wave_size_64", bad_wave64),
        ("48 threads", bad_threads),
    ] {
        let threads = bad.threads;
        let before = fingerprint(&bad.m);
        assert!(!fold(&mut bad), "{label} must never fold");
        assert_eq!(bad.threads, threads, "{label}");
        assert_eq!(
            fingerprint(&bad.m),
            before,
            "{label}: a refusal changes nothing"
        );
    }
}

/// The DYN case: a uniform diamond before the lanes part, counts made after a branch on the
/// thread's index (as `SUSPECT_MESH_EXACT=1` places them), rounds by the counts.
fn dynamic_counts_mesh(complete: bool) -> Shader {
    let mut s = mesh_shell(128, 1);
    let i32t = s.t.i32;
    let void = s.t.void;
    let b0 = s.entry;
    let tid = s.op(
        b0,
        "flattenedThreadIdInGroup.i32",
        Attr::ReadNone,
        i32t,
        96,
        &[],
    );
    let z = s.m.i32(0);
    let gid = s.op(b0, "groupId.i32", Attr::ReadNone, i32t, 94, &[z]);
    let u_cond = s.m.cmp(b0, pred::EQ, gid, z);
    let b1 = s.m.new_block();
    let b2 = s.m.new_block();
    let cut = s.m.new_block();
    let work = s.m.new_block();
    let counts_blk = s.m.new_block();
    s.m.terminate(b0, Term::CondBr(u_cond, b1, b2));
    let c32 = s.m.i32(32);
    let v1 = s.m.bin(b1, Bin::Add, gid, c32);
    s.m.terminate(b1, Term::Br(cut));
    let c64 = s.m.i32(64);
    let v2 = s.m.bin(b2, Bin::Add, gid, c64);
    s.m.terminate(b2, Term::Br(cut));
    let raw_v = s.m.phi(cut, i32t);
    s.m.set_phi(raw_v, vec![(v1, b1), (v2, b2)]);
    let in_v = s.m.cmp(cut, pred::IULT, tid, raw_v);
    s.m.terminate(cut, Term::CondBr(in_v, work, counts_blk));
    let c1 = s.m.i32(1);
    let t_x = s.m.bin(work, Bin::Add, tid, c1);
    s.m.terminate(work, Term::Br(counts_blk));
    let phi_w = s.m.phi(counts_blk, i32t);
    s.m.set_phi(phi_w, vec![(z, cut), (t_x, work)]);
    // The counts, clamped, in the block after the parting: operations on the prologue's join.
    let c128 = s.m.i32(128);
    let v_lt = s.m.cmp(counts_blk, pred::IULT, raw_v, c128);
    let v_clamped = s.m.select(counts_blk, v_lt, raw_v, c128);
    s.op(
        counts_blk,
        "setMeshOutputCounts",
        Attr::NoUnwind,
        void,
        168,
        &[v_clamped, v_clamped],
    );
    s.op(
        counts_blk,
        "emitIndices",
        Attr::NoUnwind,
        void,
        169,
        &[tid, phi_w, z, z],
    );
    if complete {
        let f32t = s.t.f32;
        let value = s.m.cast(counts_blk, Cast::Bitcast, phi_w, f32t);
        for col in 0..4u8 {
            let c = s.m.i8(col);
            s.op(
                counts_blk,
                "storeVertexOutput.f32",
                Attr::NoUnwind,
                void,
                171,
                &[z, z, c, value, tid],
            );
        }
    }
    s.m.terminate(counts_blk, Term::Ret);
    s
}

#[test]
fn mesh_fold_dyn_uniform_prologue_and_zero_cull() {
    let mut s = dynamic_counts_mesh(false);
    let before: Vec<Outputs> = [0, 1, 40, 70]
        .iter()
        .map(|&g| group(&s.m, 128, g, &[0; 4]))
        .collect();
    assert!(fold(&mut s));
    assert_eq!(s.threads, Some([32, 1, 1]));
    ssa_ok(&s.m).unwrap();
    let after: Vec<Outputs> = [0, 1, 40, 70]
        .iter()
        .map(|&g| group(&s.m, 32, g, &[0; 4]))
        .collect();
    assert_eq!(before, after);
    // The counts depend on the group: the rounds come from them, behind a test for none.
    assert!(
        s.m.blocks.iter().any(|b| {
            matches!(b.term, Some(Term::CondBr(..))) && b.body.iter().any(|&i| {
            matches!(&s.m.insts[i as usize].op, Op::Call(_, a) if m_int(&s.m, a[0]) == Some(168))
        })
        }),
        "the cut makes the counts and skips the loop when no round has a thread below them"
    );

    // Counts made of the thread's index never fold.
    let mut bad_tid = make_mesh(128, 1, false, false, false, false, true);
    assert!(!fold(&mut bad_tid));
    assert_eq!(bad_tid.threads, Some([128, 1, 1]));

    // A culled meshlet (counts read as 0): the folded wave runs no round and writes nothing.
    let mut culled = mesh_shell(64, 1);
    {
        let (i32t, void) = (culled.t.i32, culled.t.void);
        let e = culled.entry;
        let tid = culled.op(
            e,
            "flattenedThreadIdInGroup.i32",
            Attr::ReadNone,
            i32t,
            96,
            &[],
        );
        let at = culled.m.i32(8);
        let n = read(&mut culled, e, at);
        culled.op(e, "setMeshOutputCounts", Attr::NoUnwind, void, 168, &[n, n]);
        let z = culled.m.i32(0);
        culled.op(e, "emitIndices", Attr::NoUnwind, void, 169, &[tid, z, z, z]);
        culled.m.terminate(e, Term::Ret);
    }
    let mut mem = vec![0u32; 8];
    let before = group(&culled.m, 64, 0, &mem);
    mem[2] = 40;
    let before_40 = group(&culled.m, 64, 0, &mem);
    assert!(fold(&mut culled));
    ssa_ok(&culled.m).unwrap();
    assert_eq!(group(&culled.m, 32, 0, &mem), before_40);
    mem[2] = 0;
    assert_eq!(group(&culled.m, 32, 0, &mem), before);
    assert!(before.indices.is_empty());
}

fn m_int(m: &Module, v: V) -> Option<i64> {
    m.int_value(v)
}

/// A raw read of the host table at byte `at`, as an i32.
fn read(s: &mut Shader, b: usize, at: V) -> V {
    let r = row_read(s, b, at);
    let x = s.m.extract(b, r, 0);
    s.m.cast(b, Cast::Bitcast, x, s.t.i32)
}

fn row_read(s: &mut Shader, b: usize, at: V) -> V {
    let handle = s.root_srv_handle(SLOT_SHIFTS);
    let (none, mask, align) = (s.m.undef(s.t.i32), s.m.i8(1), s.m.i32(4));
    let ty = s.t.res_ret;
    s.op(
        b,
        "rawBufferLoad.f32",
        Attr::ReadOnly,
        ty,
        139,
        &[handle, at, none, mask, align],
    )
}

fn inst_of(v: V) -> u32 {
    match v {
        V::Inst(i) => i,
        _ => panic!("not an instruction"),
    }
}

fn in_entry(s: &Shader, i: u32) -> bool {
    s.m.blocks[0].body.contains(&i)
}

struct Folded {
    s: Shader,
    shared: u32,
    guarded: u32,
    per_lane: u32,
    lane_read: u32,
}

fn folded_mesh() -> Folded {
    let mut s = mesh_shell(128, 1);
    let b = s.entry;
    let (void, i32t) = (s.t.void, s.t.i32);
    let tid = s.op(
        b,
        "flattenedThreadIdInGroup.i32",
        Attr::ReadNone,
        i32t,
        96,
        &[],
    );
    let count = s.m.i32(128);
    s.op(
        b,
        "setMeshOutputCounts",
        Attr::NoUnwind,
        void,
        168,
        &[count, count],
    );
    let five = s.m.i32(5);
    let near = s.m.cmp(b, pred::IULT, tid, five);
    let side = s.m.new_block();
    let join = s.m.new_block();
    s.m.terminate(b, Term::CondBr(near, side, join));
    let at_side = s.m.i32(32);
    let guarded = row_read(&mut s, side, at_side);
    s.m.terminate(side, Term::Br(join));
    let sixteen = s.m.i32(16);
    let four = s.m.i32(4);
    let offset = s.m.bin(join, Bin::Shl, sixteen, four);
    let shared = row_read(&mut s, join, offset);
    let per_lane = row_read(&mut s, join, tid);
    let k = s.m.i32(7);
    let lane_read = s.op(
        join,
        "waveReadLaneFirst.i32",
        Attr::NoUnwind,
        i32t,
        118,
        &[k],
    );
    let z = s.m.i32(0);
    let x = s.m.extract(join, shared, 0);
    let y = s.m.extract(join, per_lane, 0);
    let _ = s.m.extract(side, guarded, 0);
    let _ = s.m.bin(join, Bin::Add, x, y);
    s.op(
        join,
        "emitIndices",
        Attr::NoUnwind,
        void,
        169,
        &[tid, z, z, z],
    );
    s.m.terminate(join, Term::Ret);
    Folded {
        s,
        shared: inst_of(shared),
        guarded: inst_of(guarded),
        per_lane: inst_of(per_lane),
        lane_read: inst_of(lane_read),
    }
}

#[test]
fn mesh_fold_v2_hoists_only_every_iteration_lane_free_reads() {
    let mut v2 = folded_mesh();
    let before = group(&v2.s.m, 128, 0, &memory(3));
    assert!(fold(&mut v2.s));
    assert_eq!(v2.s.threads, Some([32, 1, 1]));
    ssa_ok(&v2.s.m).unwrap();
    assert!(
        in_entry(&v2.s, v2.shared),
        "every-iteration constant-address read moves"
    );
    assert!(
        in_entry(&v2.s, v2.lane_read),
        "lane-free waveReadLaneFirst moves"
    );
    assert!(
        !in_entry(&v2.s, v2.guarded),
        "a read behind a lane guard stays"
    );
    assert!(!in_entry(&v2.s, v2.per_lane), "a per-lane read stays");
    assert_eq!(group(&v2.s.m, 32, 0, &memory(3)), before);
    assert!(!v2.s.finish().is_empty());
}

fn early_out_mesh() -> (Shader, u32) {
    let mut s = mesh_shell(128, 1);
    let b = s.entry;
    let (void, i32t) = (s.t.void, s.t.i32);
    let tid = s.op(
        b,
        "flattenedThreadIdInGroup.i32",
        Attr::ReadNone,
        i32t,
        96,
        &[],
    );
    let count = s.m.i32(128);
    s.op(
        b,
        "setMeshOutputCounts",
        Attr::NoUnwind,
        void,
        168,
        &[count, count],
    );
    let limit = s.m.i32(100);
    let inside = s.m.cmp(b, pred::IULT, tid, limit);
    let cont = s.m.new_block();
    let done = s.m.new_block();
    s.m.terminate(b, Term::CondBr(inside, cont, done));
    s.m.terminate(done, Term::Ret);
    let sixteen = s.m.i32(16);
    let four = s.m.i32(4);
    let offset = s.m.bin(cont, Bin::Shl, sixteen, four);
    let shared = row_read(&mut s, cont, offset);
    let _ = s.m.extract(cont, shared, 0);
    let z = s.m.i32(0);
    s.op(
        cont,
        "emitIndices",
        Attr::NoUnwind,
        void,
        169,
        &[tid, z, z, z],
    );
    s.m.terminate(cont, Term::Ret);
    (s, inst_of(shared))
}

#[test]
fn mesh_fold_v2_never_lifts_a_read_above_an_early_out() {
    let (mut s, shared) = early_out_mesh();
    let before = group(&s.m, 128, 0, &memory(5));
    assert!(fold(&mut s));
    ssa_ok(&s.m).unwrap();
    assert!(
        !in_entry(&s, shared),
        "a read below an early out stays inside the loop"
    );
    assert_eq!(group(&s.m, 32, 0, &memory(5)), before);
}

#[test]
fn mesh_fold_refuses_the_first_lane_value_of_a_value_lanes_differ_in() {
    // Of the thread's index.
    let mut s = make_mesh(128, 1, false, false, false, false, false);
    {
        let (e, i32t) = (s.entry, s.t.i32);
        let tid = s.op(
            e,
            "flattenedThreadIdInGroup.i32",
            Attr::ReadNone,
            i32t,
            96,
            &[],
        );
        let _ = s.op(
            e,
            "waveReadLaneFirst.i32",
            Attr::NoUnwind,
            i32t,
            118,
            &[tid],
        );
    }
    let before = fingerprint(&s.m);
    assert!(!fold(&mut s));
    assert_eq!(fingerprint(&s.m), before);

    // Of a join after a branch on it, whose values do not depend on the thread.
    let mut s = mesh_shell(64, 1);
    let (e, i32t, void) = (s.entry, s.t.i32, s.t.void);
    let tid = s.op(
        e,
        "flattenedThreadIdInGroup.i32",
        Attr::ReadNone,
        i32t,
        96,
        &[],
    );
    let n = s.m.i32(64);
    s.op(e, "setMeshOutputCounts", Attr::NoUnwind, void, 168, &[n, n]);
    let (yes, join) = (s.m.new_block(), s.m.new_block());
    let k = s.m.i32(3);
    let c = s.m.cmp(e, pred::IULT, tid, k);
    s.m.terminate(e, Term::CondBr(c, yes, join));
    s.m.terminate(yes, Term::Br(join));
    let x = s.m.phi(join, i32t);
    let (one, two) = (s.m.i32(1), s.m.i32(2));
    s.m.set_phi(x, vec![(one, yes), (two, e)]);
    let w = s.op(
        join,
        "waveReadLaneFirst.i32",
        Attr::NoUnwind,
        i32t,
        118,
        &[x],
    );
    s.op(
        join,
        "emitIndices",
        Attr::NoUnwind,
        void,
        169,
        &[tid, w, w, w],
    );
    s.m.terminate(join, Term::Ret);
    let before = fingerprint(&s.m);
    assert!(!fold(&mut s));
    assert_eq!(fingerprint(&s.m), before);
}

#[test]
fn mesh_fold_refuses_counts_an_early_return_can_skip() {
    let mut s = mesh_shell(64, 1);
    let (e, i32t, void) = (s.entry, s.t.i32, s.t.void);
    let tid = s.op(
        e,
        "flattenedThreadIdInGroup.i32",
        Attr::ReadNone,
        i32t,
        96,
        &[],
    );
    let (out, late) = (s.m.new_block(), s.m.new_block());
    let k = s.m.i32(40);
    let c = s.m.cmp(e, pred::IUGE, tid, k);
    s.m.terminate(e, Term::CondBr(c, out, late));
    s.m.terminate(out, Term::Ret);
    let (n, z) = (s.m.i32(64), s.m.i32(0));
    s.op(
        late,
        "setMeshOutputCounts",
        Attr::NoUnwind,
        void,
        168,
        &[n, n],
    );
    s.op(
        late,
        "emitIndices",
        Attr::NoUnwind,
        void,
        169,
        &[tid, z, z, z],
    );
    s.m.terminate(late, Term::Ret);
    let before = fingerprint(&s.m);
    assert!(!fold(&mut s));
    assert_eq!(s.threads, Some([64, 1, 1]));
    assert_eq!(fingerprint(&s.m), before);
}
// ---- random programs: every output kept ----

/// A random mesh program as the lowering makes them: a prologue of branches on values the
/// same in every lane, then branches on the thread's index, early outs, reads, the count call
/// early or late (constant or read), and outputs at the thread's index, some behind the
/// counts as `SUSPECT_MESH_EXACT=1` guards them.
struct Gen {
    s: Shader,
    rng: u64,
    cur: usize,
    tid: V,
    uni: Vec<V>,
    any: Vec<V>,
    threads: u32,
    counts: Option<(V, V)>,
}

impl Gen {
    fn next(&mut self) -> u32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng >> 32) as u32
    }
    fn below(&mut self, n: u32) -> u32 {
        self.next() % n
    }
    fn pick(&mut self, uniform: bool) -> V {
        let n = if uniform {
            self.uni.len()
        } else {
            self.any.len()
        } as u32;
        let k = self.below(n) as usize;
        if uniform { self.uni[k] } else { self.any[k] }
    }
    fn konst(&mut self) -> V {
        let k = self.below(200);
        self.s.m.i32(k)
    }
    fn arith(&mut self, b: usize, x: V, y: V) -> V {
        let op = match self.below(8) {
            0 => Bin::Add,
            1 => Bin::Sub,
            2 => Bin::Mul,
            3 => Bin::And,
            4 => Bin::Or,
            5 => Bin::Xor,
            k => {
                let seven = self.s.m.i32(7);
                let amount = self.s.m.bin(b, Bin::And, y, seven);
                let op = if k == 6 { Bin::Shl } else { Bin::LShr };
                return self.s.m.bin(b, op, x, amount);
            }
        };
        self.s.m.bin(b, op, x, y)
    }
    fn operand(&mut self, uniform: bool) -> V {
        if self.below(3) == 0 {
            self.konst()
        } else {
            self.pick(uniform)
        }
    }
    fn read_at(&mut self, b: usize, x: V) -> V {
        let k = self.s.m.i32(0xFC);
        let at = self.s.m.bin(b, Bin::And, x, k);
        read(&mut self.s, b, at)
    }
    fn place_counts(&mut self) {
        let b = self.cur;
        let (v, p) = if self.below(2) == 0 {
            let (v, p) = (self.below(self.threads + 1), self.below(self.threads + 1));
            (self.s.m.i32(v), self.s.m.i32(p))
        } else {
            let clamp = |g: &mut Self| {
                let raw = g.pick(true);
                let k = g.s.m.i32(0xFF);
                let raw = g.s.m.bin(b, Bin::And, raw, k);
                let max = g.s.m.i32(g.threads);
                let lt = g.s.m.cmp(b, pred::IULT, raw, max);
                g.s.m.select(b, lt, raw, max)
            };
            let v = clamp(self);
            let p = if self.below(2) == 0 { v } else { clamp(self) };
            (v, p)
        };
        let void = self.s.t.void;
        self.s
            .op(b, "setMeshOutputCounts", Attr::NoUnwind, void, 168, &[v, p]);
        self.counts = Some((v, p));
    }
    /// A diamond on `cond`; each side computes a value (and, with `write`, may write an
    /// output); the join's phi is returned.
    fn diamond(&mut self, cond: V, uniform: bool, write: bool) -> V {
        let (t, f, j) = (
            self.s.m.new_block(),
            self.s.m.new_block(),
            self.s.m.new_block(),
        );
        self.s.m.terminate(self.cur, Term::CondBr(cond, t, f));
        let side = |g: &mut Self, b: usize| {
            let (x, y) = (g.pick(uniform), g.operand(uniform));
            let mut r = g.arith(b, x, y);
            if g.below(3) == 0 {
                let r2 = g.read_at(b, r);
                r = g.arith(b, r, r2);
            }
            if write && g.below(2) == 0 {
                g.vertex_write(b, 1, r);
            }
            g.s.m.terminate(b, Term::Br(j));
            r
        };
        let xt = side(self, t);
        let xf = side(self, f);
        let i32t = self.s.t.i32;
        let phi = self.s.m.phi(j, i32t);
        self.s.m.set_phi(phi, vec![(xt, t), (xf, f)]);
        self.cur = j;
        phi
    }
    fn vertex_write(&mut self, b: usize, row: u32, x: V) {
        let (void, f32t) = (self.s.t.void, self.s.t.f32);
        let col = self.below(4) as u8;
        let value = self.s.m.cast(b, Cast::Bitcast, x, f32t);
        let (id, zero, col) = (self.s.m.i32(row), self.s.m.i32(0), self.s.m.i8(col));
        let tid = self.tid;
        self.s.op(
            b,
            "storeVertexOutput.f32",
            Attr::NoUnwind,
            void,
            171,
            &[id, zero, col, value, tid],
        );
    }
    /// `if (tid < limit) { f }` in a block of its own.
    fn guarded(&mut self, limit: V, f: impl FnOnce(&mut Self, usize)) {
        let (inside, next) = (self.s.m.new_block(), self.s.m.new_block());
        let c = self.s.m.cmp(self.cur, pred::IULT, self.tid, limit);
        self.s.m.terminate(self.cur, Term::CondBr(c, inside, next));
        f(self, inside);
        self.s.m.terminate(inside, Term::Br(next));
        self.cur = next;
    }

    /// The program, whether its count call comes after the lanes part, and whether its counts
    /// are read.
    fn program(seed: u64) -> (Shader, bool, bool) {
        let mut g = Gen {
            s: mesh_shell(64, 2),
            rng: seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1,
            cur: 0,
            tid: V::Const(0),
            uni: Vec::new(),
            any: Vec::new(),
            threads: 64,
            counts: None,
        };
        g.threads = [64, 96, 128][g.below(3) as usize];
        g.s = mesh_shell(g.threads, 2);
        g.cur = g.s.entry;
        let (e, i32t, void) = (g.s.entry, g.s.t.i32, g.s.t.void);
        g.tid = if g.below(4) == 0 {
            let z = g.s.m.i32(0);
            g.s.op(e, "threadIdInGroup.i32", Attr::ReadNone, i32t, 95, &[z])
        } else {
            g.s.op(
                e,
                "flattenedThreadIdInGroup.i32",
                Attr::ReadNone,
                i32t,
                96,
                &[],
            )
        };
        let z = g.s.m.i32(0);
        let gid = g.s.op(e, "groupId.i32", Attr::ReadNone, i32t, 94, &[z]);
        let k = g.konst();
        let u0 = g.read_at(e, k);
        g.uni = vec![gid, u0];
        g.any = vec![gid, u0, g.tid];
        // the prologue
        for _ in 0..g.below(3) {
            let (x, y) = (g.pick(true), g.operand(true));
            let p = [pred::EQ, pred::NE, pred::IULT, pred::IUGT][g.below(4) as usize];
            let cond = g.s.m.cmp(g.cur, p, x, y);
            let phi = g.diamond(cond, true, false);
            g.uni.push(phi);
            g.any.push(phi);
        }
        if g.below(3) == 0 {
            let x = g.pick(true);
            let w = g.s.op(
                g.cur,
                "waveReadLaneFirst.i32",
                Attr::NoUnwind,
                i32t,
                118,
                &[x],
            );
            g.uni.push(w);
            g.any.push(w);
        }
        let early = g.below(2) == 0;
        if early {
            g.place_counts();
        }
        // the lanes' own code
        for _ in 0..g.below(5) {
            match g.below(5) {
                0 | 1 => {
                    let tid = g.tid;
                    let y = g.operand(false);
                    let x = g.arith(g.cur, tid, y);
                    g.any.push(x);
                    let k = g.konst();
                    let cond = g.s.m.cmp(g.cur, pred::IULT, x, k);
                    let phi = g.diamond(cond, false, g.counts.is_some());
                    g.any.push(phi);
                }
                2 if g.counts.is_some() && g.below(3) == 0 => {
                    let lo = g.threads / 2 + g.below(g.threads / 2);
                    let lo = g.s.m.i32(lo);
                    let (out, cont) = (g.s.m.new_block(), g.s.m.new_block());
                    let c = g.s.m.cmp(g.cur, pred::IUGE, g.tid, lo);
                    g.s.m.terminate(g.cur, Term::CondBr(c, out, cont));
                    g.s.m.terminate(out, Term::Ret);
                    g.cur = cont;
                }
                3 => {
                    let k = g.konst();
                    let r = g.read_at(g.cur, k);
                    g.any.push(r);
                    if g.below(2) == 0 {
                        // of the read, or (refused unless it is alike in every lane) of any value
                        let x = if g.below(3) == 0 { g.pick(false) } else { r };
                        let w = g.s.op(
                            g.cur,
                            "waveReadLaneFirst.i32",
                            Attr::NoUnwind,
                            i32t,
                            118,
                            &[x],
                        );
                        g.any.push(w);
                    }
                }
                _ => {
                    let (x, y) = (g.pick(false), g.operand(false));
                    let r = g.arith(g.cur, x, y);
                    g.any.push(r);
                }
            }
        }
        if !early {
            g.place_counts();
        }
        let (v, p) = g.counts.unwrap();
        // the outputs, at the thread's index
        for _ in 0..1 + g.below(3) {
            let x = g.pick(false);
            if g.below(2) == 0 {
                g.guarded(v, |g, b| g.vertex_write(b, 0, x));
            } else {
                let b = g.cur;
                g.vertex_write(b, 0, x);
            }
        }
        let tid = g.tid;
        if g.below(2) == 0 {
            // the culls before the lane's own primitive
            g.guarded(p, |g, b| {
                g.s.op(b, "emitIndices", Attr::NoUnwind, void, 169, &[tid, z, z, z]);
            });
        }
        let corners: Vec<V> = (0..3)
            .map(|_| {
                let x = g.pick(false);
                let k = g.s.m.i32(0x3F);
                g.s.m.bin(g.cur, Bin::And, x, k)
            })
            .collect();
        let emit = |g: &mut Self, b: usize| {
            g.s.op(
                b,
                "emitIndices",
                Attr::NoUnwind,
                void,
                169,
                &[tid, corners[0], corners[1], corners[2]],
            );
        };
        if g.below(2) == 0 {
            g.guarded(p, emit);
        } else {
            let b = g.cur;
            emit(&mut g, b);
        }
        g.s.m.terminate(g.cur, Term::Ret);
        let read = !matches!(v, V::Const(_)) || !matches!(p, V::Const(_));
        (g.s, !early, read)
    }
}

#[test]
fn mesh_fold_keeps_every_output_of_random_programs() {
    let mut folded = 0;
    let mut with_rounds_by_counts = 0;
    let mut late_counts = 0;
    let seeds = 300u64;
    for seed in 0..seeds {
        let (mut s, late, read) = Gen::program(seed);
        let threads = s.threads.unwrap()[0];
        // Half of them as the clean-up leaves them, as `Shader::finish` folds them.
        if seed % 2 == 1 {
            s.m.optimise(MODULE);
        }
        ssa_ok(&s.m).unwrap_or_else(|e| panic!("seed {seed}: generated program: {e}"));
        let mems: Vec<Vec<u32>> = (0..3).map(|k| memory(seed * 7 + k)).collect();
        let before: Vec<Outputs> = mems
            .iter()
            .enumerate()
            .map(|(k, mem)| group(&s.m, threads, k as u32, mem))
            .collect();
        let alike = mems
            .iter()
            .enumerate()
            .all(|(k, mem)| firsts_alike(&s.m, threads, k as u32, mem));
        let print = fingerprint(&s.m);
        if !fold(&mut s) {
            assert_eq!(
                fingerprint(&s.m),
                print,
                "seed {seed}: a refusal changes nothing"
            );
            continue;
        }
        folded += 1;
        late_counts += usize::from(late && read);
        assert!(
            alike,
            "seed {seed}: folded with a first-lane read of values the lanes differ in"
        );
        assert_eq!(s.threads, Some([32, 1, 1]));
        ssa_ok(&s.m).unwrap_or_else(|e| panic!("seed {seed}: folded program: {e}"));
        // The latch tests the round against a count made at run time.
        if s.m.blocks.iter().enumerate().any(|(n, b)| match b.term {
            Some(Term::CondBr(V::Inst(c), h, _)) => {
                matches!(s.m.insts[c as usize].op, Op::Cmp(pred::IULT, _, V::Inst(_)))
                    && s.m.blocks[h].phis.iter().any(|&p| {
                        let Op::Phi(inc) = &s.m.insts[p as usize].op else {
                            return false;
                        };
                        inc.iter().any(|x| x.1 == n)
                    })
            }
            _ => false,
        }) {
            with_rounds_by_counts += 1;
        }
        for (k, mem) in mems.iter().enumerate() {
            assert_eq!(
                group(&s.m, 32, k as u32, mem),
                before[k],
                "seed {seed}, group {k}"
            );
        }
    }
    // The fold fires on a good share of them, rounds by counts and read counts made after
    // the parting included.
    eprintln!(
        "folded {folded} of {seeds}: rounds by counts {with_rounds_by_counts}, \
         read counts after the parting {late_counts}"
    );
    assert!(folded * 4 >= seeds as usize, "folded {folded} of {seeds}");
    assert!(with_rounds_by_counts > 0 && late_counts > 0);
}

// ---- the validator on folded containers ----

/// A program with every output written, counts constant or read, one read every round makes.
fn complete_mesh(threads: u32, read_counts: bool) -> Shader {
    let mut s = mesh_shell(threads, 2);
    let (e, i32t, void, f32t) = (s.entry, s.t.i32, s.t.void, s.t.f32);
    let tid = s.op(
        e,
        "flattenedThreadIdInGroup.i32",
        Attr::ReadNone,
        i32t,
        96,
        &[],
    );
    let n = if read_counts {
        let at = s.m.i32(0);
        let raw = read(&mut s, e, at);
        let max = s.m.i32(threads);
        let lt = s.m.cmp(e, pred::IULT, raw, max);
        s.m.select(e, lt, raw, max)
    } else {
        s.m.i32(threads)
    };
    s.op(e, "setMeshOutputCounts", Attr::NoUnwind, void, 168, &[n, n]);
    let (body, done) = (s.m.new_block(), s.m.new_block());
    let inside = s.m.cmp(e, pred::IULT, tid, n);
    s.m.terminate(e, Term::CondBr(inside, body, done));
    s.m.terminate(done, Term::Ret);
    let at = s.m.i32(16);
    let shared = read(&mut s, body, at);
    let x = s.m.bin(body, Bin::Add, shared, tid);
    for row in 0..2u32 {
        for col in 0..4u8 {
            let value = s.m.cast(body, Cast::Bitcast, x, f32t);
            let (id, zero, c) = (s.m.i32(row), s.m.i32(0), s.m.i8(col));
            s.op(
                body,
                "storeVertexOutput.f32",
                Attr::NoUnwind,
                void,
                171,
                &[id, zero, c, value, tid],
            );
        }
    }
    let k = s.m.i32(0x3F);
    let corner = s.m.bin(body, Bin::And, x, k);
    s.op(
        body,
        "emitIndices",
        Attr::NoUnwind,
        void,
        169,
        &[tid, corner, corner, corner],
    );
    s.m.terminate(body, Term::Ret);
    s
}

#[test]
fn folded_mesh_programs_pass_the_validator() {
    for threads in [64, 96, 128] {
        for read_counts in [false, true] {
            let plain = host(true, false, || complete_mesh(threads, read_counts).finish());
            let what = format!("{threads} threads, counts read: {read_counts}");
            validate(&format!("{what}, not folded"), &plain);
            let mut s = complete_mesh(threads, read_counts);
            assert!(fold(&mut s), "threads={threads} read_counts={read_counts}");
            assert_eq!(s.threads, Some([32, 1, 1]));
            ssa_ok(&s.m).unwrap();
            let folded = host(true, true, || s.finish());
            assert_ne!(folded, plain);
            validate(&format!("{what}, folded"), &folded);
            // `finish` folds by itself with the switch on (after the clean-up).
            let by_finish = host(true, true, || complete_mesh(threads, read_counts).finish());
            assert_ne!(by_finish, plain);
            validate(&format!("{what}, folded by finish"), &by_finish);
            validate(
                &format!("{what}, rounds by counts"),
                &dynamic_or_plain(threads),
            );
        }
    }
}

/// The DYN program, finished with the switch on.
fn dynamic_or_plain(threads: u32) -> Vec<u8> {
    let s = if threads == 128 {
        dynamic_counts_mesh(true)
    } else {
        complete_mesh(threads, true)
    };
    host(true, true, || s.finish())
}
