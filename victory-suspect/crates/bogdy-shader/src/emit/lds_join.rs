//! `SUSPECT_LDS_JOIN` (off by default, [`super::lds_join`]): the two host waves that run one
//! console wave meet less often around its group memory (LDS). Ported code: see NOTICE.md.
//!
//! [`super::lds_left_out`] leaves out a meeting before a read where no write lies since the
//! halves last met. With the switch on, [`lds_left_joined`] also leaves out:
//!
//! - the meeting before a write of a constant fill ([`lds_fill`]: every byte of every dword it
//!   stores is one same constant, 0 or -1 for instance) where only writes of that same fill, and
//!   no read, lie since the last meeting kept: in whatever order the halves make them, every
//!   byte they touch ends as that constant;
//! - the meeting before an access at constant addresses ([`lds_footprint`]) that touches no
//!   dword another access since the last meeting kept writes, nor, for a write, reads
//!   ([`merged`]).
//!
//! A meeting stays wherever that cannot be proved: an address that is not a constant every
//! lane holds, a dword both may touch, an atomic, an access with no meeting of its own (a
//! region's, which keeps the meetings around it), and every program whose ways the analysis
//! cannot follow (an indirect jump, an access inside a whole-wave section, a load into LDS):
//! that program keeps the plain result. Every meeting left out, the plain rule's too, is checked
//! again over every way through the program before it is taken (`merged`'s `valid`), and a
//! program whose plain result does not pass that check keeps the plain result.
//!
//! Changed from where it comes from: only behind the switch (the plain rule is untouched); the
//! fill rule is checked again after the second rule (a write of another value whose meeting
//! that rule left out could otherwise share a stretch with a fill at an unknown address); the
//! dwords of an access not aligned to its size are all counted; the moves of a constant must be
//! plain (no clamp, output modifier or operand select); and the programs above keep the plain
//! result.

use std::collections::{HashMap, HashSet};

use crate::gfx10::{Fields, Operand, Valu};
use crate::ir::{EXEC, Inst, Program, Reg, Value};
use crate::structure::{LaneExit, Structured};

use super::{LdsLeft, LdsUse, Meetings, lds_left_out, lds_use};

/// [`super::lds_left_out`] with the meetings of the module notes left out too; the plain result
/// where they cannot be proved for the whole program.
pub(super) fn lds_left_joined(
    p: &Program,
    st: &Structured,
    all: &[bool],
    meet: Option<&[Meetings]>,
    limit: u32,
) -> LdsLeft {
    let inside = inside_sections(p);
    if !followed(p, st, all, &inside) || limit == 0 {
        return lds_left_out(p, st, all, meet);
    }
    let made: HashMap<Value, &Inst> = p
        .blocks
        .iter()
        .flat_map(|blk| {
            blk.insts
                .iter()
                .flat_map(|i| i.writes.iter().map(move |w| (w.1, i)))
        })
        .collect();
    let plain = walk(p, st, all, meet, &inside, &made);
    merged(p, st, all, meet, limit, &inside, &made, plain)
        .unwrap_or_else(|| lds_left_out(p, st, all, meet))
}

/// Per IR block: the instructions of a whole-wave section past its first, which `Lower::inst`
/// does not lower (no meeting is made for them).
fn inside_sections(p: &Program) -> Vec<HashSet<usize>> {
    (0..p.blocks.len())
        .map(|b| {
            super::super::wave::sections(p, b)
                .iter()
                .flat_map(|(&start, sec)| start + 1..sec.end)
                .collect()
        })
        .collect()
}

/// Whether the analysis follows every way through `p`: one exit and one entry in `all` per
/// block, no indirect jump, every edge to a block of the program, and every LDS access a DS
/// instruction that `Lower::inst` lowers (none inside a whole-wave section, no load into LDS).
fn followed(p: &Program, st: &Structured, all: &[bool], inside: &[HashSet<usize>]) -> bool {
    let n = p.blocks.len();
    if st.exits.len() != n || all.len() != n || inside.len() != n {
        return false;
    }
    let edges = (0..n).all(|b| match st.exits[b] {
        LaneExit::Jump(t) => t < n,
        LaneExit::Branch {
            taken, not_taken, ..
        } => taken < n && not_taken < n,
        LaneExit::End => true,
        LaneExit::Indirect => false,
    });
    edges
        && p.blocks.iter().enumerate().all(|(b, blk)| {
            blk.insts
                .iter()
                .enumerate()
                .all(|(i, inst)| match lds_use(inst) {
                    LdsUse::Read | LdsUse::Write => {
                        matches!(inst.fields, Fields::Ds { .. }) && !inside[b].contains(&i)
                    }
                    LdsUse::Barrier | LdsUse::None => true,
                })
        })
}

fn successors(st: &Structured, b: usize) -> Vec<usize> {
    match st.exits[b] {
        LaneExit::Jump(t) => vec![t],
        LaneExit::Branch {
            taken, not_taken, ..
        } => vec![taken, not_taken],
        LaneExit::End | LaneExit::Indirect => Vec::new(),
    }
}

/// What may lie between the halves since the last meeting kept ([`walk`]).
#[derive(Clone, Copy, PartialEq, Default)]
struct LdsSince {
    written: Written,
    read: bool,
}

impl LdsSince {
    fn join(self, o: Self) -> Self {
        LdsSince {
            written: self.written.join(o.written),
            read: self.read || o.read,
        }
    }
}

/// The writes among them.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
enum Written {
    #[default]
    None,
    /// Only writes of this constant fill ([`lds_fill`]).
    Fill(u32),
    Any,
}

impl Written {
    fn join(self, o: Self) -> Self {
        match (self, o) {
            (Written::None, w) | (w, Written::None) => w,
            (Written::Fill(a), Written::Fill(b)) if a == b => Written::Fill(a),
            _ => Written::Any,
        }
    }

    /// With one more write, of the fill `fill` (`None`: not a fill).
    fn and_write(self, fill: Option<u32>) -> Self {
        self.join(fill.map_or(Written::Any, Written::Fill))
    }

    /// Whether a write of the fill `fill` may join these without a meeting.
    fn takes(self, fill: u32) -> bool {
        matches!(self, Written::None) || self == Written::Fill(fill)
    }
}

/// The first result: the plain rule of [`super::lds_left_out`], and the meeting before a write
/// of a constant fill where only writes of the same fill and no read lie since the last one
/// kept. `own`: the blocks whose accesses each get their meeting (with `meet` `None`, every
/// block). The program's `s_barrier` that `Lower::inst` lowers in a block every lane runs counts
/// as a meeting kept.
fn walk(
    p: &Program,
    st: &Structured,
    all: &[bool],
    meet: Option<&[Meetings]>,
    inside: &[HashSet<usize>],
    made: &HashMap<Value, &Inst>,
) -> LdsLeft {
    let n = p.blocks.len();
    let none = Meetings::default();
    let meet_at = |b: usize| meet.map_or(none, |m| m.get(b).copied().unwrap_or(none));
    let own = |b: usize| meet.is_none() || all[b];
    let kept = LdsSince::default();
    // Through block `b` entered with `s`: the state at its exit; with `left`, the meetings left
    // out on the way are noted.
    let walk_block = |b: usize, mut s: LdsSince, mut left: Option<&mut LdsLeft>| -> LdsSince {
        let m = meet_at(b);
        if m.start {
            if s.written == Written::None {
                if let Some(l) = left.as_deref_mut() {
                    l.start[b] = true;
                }
            } else {
                s = kept;
            }
        }
        for (i, inst) in p.blocks[b].insts.iter().enumerate() {
            // (every access is lowered here: `followed`)
            let reads_too = !inst.name().starts_with("ds_write");
            match lds_use(inst) {
                LdsUse::Write if own(b) => {
                    let fill = lds_fill(inst, made);
                    if fill.is_some_and(|c| s.written.takes(c)) && !s.read {
                        if let Some(l) = left.as_deref_mut() {
                            l.writes.insert((b, i));
                        }
                    } else {
                        s = kept;
                    }
                    s.written = s.written.and_write(fill);
                    s.read |= reads_too;
                }
                LdsUse::Write => {
                    s.written = Written::Any;
                    s.read |= reads_too;
                }
                LdsUse::Read if own(b) => {
                    if s.written == Written::None {
                        if let Some(l) = left.as_deref_mut() {
                            l.reads.insert((b, i));
                        }
                    }
                    s = LdsSince {
                        written: Written::None,
                        read: true,
                    };
                }
                LdsUse::Read => s.read = true,
                LdsUse::Barrier if all[b] && !inside[b].contains(&i) => s = kept,
                _ => {}
            }
        }
        if m.exit {
            if s.written == Written::None && !m.exit_writes {
                if let Some(l) = left.as_deref_mut() {
                    l.exit[b] = true;
                }
            } else {
                s = kept;
            }
        }
        s
    };
    // to the fixpoint: a block's entry joins the exits of the blocks before it
    let mut s_in = vec![kept; n];
    loop {
        let mut changed = false;
        for b in 0..n {
            let out = walk_block(b, s_in[b], None);
            for t in successors(st, b) {
                let j = s_in[t].join(out);
                if j != s_in[t] {
                    s_in[t] = j;
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    let mut left = LdsLeft {
        reads: HashSet::new(),
        writes: HashSet::new(),
        start: vec![false; n],
        exit: vec![false; n],
    };
    for b in 0..n {
        walk_block(b, s_in[b], Some(&mut left));
    }
    left
}

/// The constant every byte an LDS write stores is, where its data is one 32-bit constant of four
/// equal bytes (0, -1, 0x01010101, ...) in every lane it writes from.
fn lds_fill(inst: &Inst, made: &HashMap<Value, &Inst>) -> Option<u32> {
    let name = inst.name();
    let rest = name.strip_prefix("ds_write")?;
    let Fields::Ds {
        data, gds: false, ..
    } = &inst.fields
    else {
        return None;
    };
    if !(rest.starts_with('2') || matches!(rest, "_b32" | "_b64" | "_b96" | "_b128")) {
        return None;
    }
    let dwords: u8 = match name.rsplit('_').next() {
        Some("b64") => 2,
        Some("b96") => 3,
        Some("b128") => 4,
        _ => 1,
    };
    let exec = (Some(inst.read(Reg::S(EXEC))?), inst.read(Reg::S(EXEC + 1)));
    let mut fill = None;
    for op in data {
        let Operand::Vector { reg, .. } = *op else {
            return None;
        };
        for r in 0..dwords {
            let v = inst.read(Reg::V(reg.checked_add(r)?))?;
            let c = vector_constant(v, exec, made, 4)?;
            if c != (c & 0xFF).wrapping_mul(0x0101_0101) || fill.is_some_and(|f| f != c) {
                return None;
            }
            fill = Some(c);
        }
    }
    fill
}

/// A `v_mov_b32` that moves its source as it is.
fn plain_move(x: &Valu) -> bool {
    x.sdwa.is_none()
        && x.dpp.is_none()
        && x.neg == 0
        && x.abs == 0
        && !x.clamp
        && x.omod == 0
        && x.opsel == 0
}

/// The constant a `v_mov_b32` gives `v` in every lane of `exec`.
fn vector_constant(
    v: Value,
    exec: (Option<Value>, Option<Value>),
    made: &HashMap<Value, &Inst>,
    depth: u8,
) -> Option<u32> {
    let mov = made.get(&v)?;
    let Fields::Valu(x) = &mov.fields else {
        return None;
    };
    if mov.name() != "v_mov_b32" || !plain_move(x) {
        return None;
    }
    let k = match *x.src.first()? {
        Operand::Const(c @ 128..=208) => crate::resource::inline(c)?,
        Operand::Literal(n) => n,
        Operand::Scalar { code, dwords: 1 } => scalar_constant(mov.read(Reg::S(code))?, made)?,
        _ => return None,
    };
    if (mov.read(Reg::S(EXEC)), mov.read(Reg::S(EXEC + 1))) == exec {
        return Some(k);
    }
    // under another EXEC: the lanes it leaves keep the register's old value
    let Some(Operand::Vector { reg, .. }) = x.dst else {
        return None;
    };
    let old = mov.read(Reg::V(reg))?;
    (depth > 0 && vector_constant(old, exec, made, depth - 1) == Some(k)).then_some(k)
}

/// The constant an `s_mov_b32` or `s_movk_i32` gives `v`.
fn scalar_constant(v: Value, made: &HashMap<Value, &Inst>) -> Option<u32> {
    let mov = made.get(&v)?;
    let Fields::Sop { src, imm, .. } = &mov.fields else {
        return None;
    };
    match (mov.name(), src.as_slice(), imm) {
        ("s_mov_b32", [Operand::Const(c @ 128..=208)], _) => crate::resource::inline(*c),
        ("s_mov_b32", [Operand::Literal(n)], _) => Some(*n),
        ("s_movk_i32", [], Some(k)) => Some(*k as i16 as i32 as u32),
        _ => None,
    }
}

/// Constant LDS byte address of VGPR `v` at `(b, i)`, if defined by a plain `v_mov_b32` of a
/// constant (not inside a whole-wave section) either unguarded in a block every lane runs, or
/// earlier in the same block under the same guard.
fn lds_constant(
    p: &Program,
    st: &Structured,
    all: &[bool],
    defs: &HashMap<Value, (usize, usize)>,
    inside: &[HashSet<usize>],
    v: Value,
    at: (usize, usize),
) -> Option<u32> {
    let &(db, di) = defs.get(&v)?;
    let d = p.blocks.get(db)?.insts.get(di)?;
    let Fields::Valu(x) = &d.fields else {
        return None;
    };
    if d.name() != "v_mov_b32" || !plain_move(x) || inside.get(db).is_none_or(|s| s.contains(&di)) {
        return None;
    }
    let k = match *x.src.first()? {
        Operand::Const(c) => crate::resource::inline(c)?,
        Operand::Literal(n) => n,
        _ => return None,
    };
    let guard = |(b, i): (usize, usize)| st.guards.get(b).and_then(|g| g.get(i)).copied();
    let there = guard((db, di))?;
    let unguarded = there.is_none() && all.get(db).copied().unwrap_or(false);
    let same = db == at.0 && di < at.1 && Some(there) == guard(at);
    (unguarded || same).then_some(k)
}

/// The dwords of LDS an access touches, as intervals; `None`: not known.
type Footprint = Option<Vec<(u32, u32)>>;

/// The LDS dword intervals touched by a plain DS read or write `inst` at `at`, each of them
/// whole (an access not aligned to its size counts every dword its bytes reach); `None` for any
/// address that is not a constant, for one past the program's `limit` dwords, and for atomics,
/// exchanges and every other access.
#[allow(clippy::too_many_arguments)]
fn lds_footprint(
    p: &Program,
    st: &Structured,
    all: &[bool],
    defs: &HashMap<Value, (usize, usize)>,
    inside: &[HashSet<usize>],
    inst: &Inst,
    at: (usize, usize),
    limit: u32,
) -> Footprint {
    let Fields::Ds {
        addr: Some(Operand::Vector { reg, .. }),
        offset0,
        offset1,
        gds: false,
        ..
    } = &inst.fields
    else {
        return None;
    };
    let name = inst.name();
    let base = name.trim_end_matches("_hi").trim_end_matches("_d16");
    // bytes of the bytes and halves
    let sub: Option<u64> = match base {
        "ds_read_u8" | "ds_read_i8" | "ds_write_b8" => Some(1),
        "ds_read_u16" | "ds_read_i16" | "ds_write_b16" => Some(2),
        _ => None,
    };
    let whole = matches!(
        name,
        "ds_write_b32"
            | "ds_write_b64"
            | "ds_write_b96"
            | "ds_write_b128"
            | "ds_read_b32"
            | "ds_read_b64"
            | "ds_read_b96"
            | "ds_read_b128"
    );
    let two = matches!(
        name,
        "ds_write2_b32"
            | "ds_write2_b64"
            | "ds_write2st64_b32"
            | "ds_write2st64_b64"
            | "ds_read2_b32"
            | "ds_read2_b64"
            | "ds_read2st64_b32"
            | "ds_read2st64_b64"
    );
    if sub.is_none() && !whole && !two {
        return None;
    }
    let v = inst.read(Reg::V(*reg))?;
    let k = u64::from(lds_constant(p, st, all, defs, inside, v, at)?);
    let w: u64 = match name.rsplit('_').next() {
        Some("b64") => 2,
        Some("b96") => 3,
        Some("b128") => 4,
        _ => 1,
    };
    let (o0, o1) = (u64::from(*offset0), u64::from(*offset1));
    // (byte offset, bytes) of each element
    let elements: Vec<(u64, u64)> = if two {
        let scale = 4 * w * if name.contains("st64") { 64 } else { 1 };
        vec![(o0 * scale, 4 * w), (o1 * scale, 4 * w)]
    } else {
        vec![(o0 | o1 << 8, sub.unwrap_or(4 * w))]
    };
    elements
        .into_iter()
        .map(|(o, bytes)| {
            let start = k + o;
            let (lo, hi) = (start / 4, (start + bytes).div_ceil(4));
            (hi <= u64::from(limit)).then_some((lo as u32, hi as u32))
        })
        .collect()
}

/// The dwords read and written since the last meeting kept ([`merged`]).
#[derive(Clone, PartialEq)]
struct Touched {
    read: Vec<u64>,
    written: Vec<u64>,
    any_read: bool,
    any_write: bool,
    /// The writes, as fills ([`lds_fill`]).
    fills: Written,
}

impl Touched {
    fn new(words: usize) -> Self {
        Touched {
            read: vec![0; words],
            written: vec![0; words],
            any_read: false,
            any_write: false,
            fills: Written::None,
        }
    }

    fn clear(&mut self) {
        self.read.iter_mut().for_each(|w| *w = 0);
        self.written.iter_mut().for_each(|w| *w = 0);
        self.any_read = false;
        self.any_write = false;
        self.fills = Written::None;
    }

    fn writes(&self) -> bool {
        self.any_write || self.written.iter().any(|&w| w != 0)
    }

    fn reads(&self) -> bool {
        self.any_read || self.read.iter().any(|&w| w != 0)
    }

    fn hits(set: &[u64], fp: &[(u32, u32)]) -> bool {
        fp.iter()
            .any(|&(lo, hi)| (lo..hi).any(|d| set[d as usize / 64] >> (d % 64) & 1 != 0))
    }

    /// Whether an access (`write` or a read) of footprint `fp` may touch a dword another access
    /// here writes, or, for a write, reads.
    fn clashes(&self, write: bool, fp: &Footprint) -> bool {
        match fp {
            None if write => self.writes() || self.reads(),
            None => self.writes(),
            Some(fp) => {
                self.any_write
                    || Self::hits(&self.written, fp)
                    || write && (self.any_read || Self::hits(&self.read, fp))
            }
        }
    }

    fn add(&mut self, write: bool, fp: &Footprint, fill: Option<u32>) {
        if write {
            self.fills = self.fills.and_write(fill);
        }
        match fp {
            None if write => self.any_write = true,
            None => self.any_read = true,
            Some(fp) => {
                let set = if write {
                    &mut self.written
                } else {
                    &mut self.read
                };
                for &(lo, hi) in fp {
                    for d in lo..hi {
                        set[d as usize / 64] |= 1 << (d % 64);
                    }
                }
            }
        }
    }

    fn join(&mut self, o: &Touched) -> bool {
        let before = self.clone();
        self.read.iter_mut().zip(&o.read).for_each(|(a, b)| *a |= b);
        self.written
            .iter_mut()
            .zip(&o.written)
            .for_each(|(a, b)| *a |= b);
        self.any_read |= o.any_read;
        self.any_write |= o.any_write;
        self.fills = self.fills.join(o.fills);
        *self != before
    }
}

/// The second rule: starting from `plain` ([`walk`]), the meeting before an access at constant
/// addresses is left out where its footprint clashes with no access since the last meeting
/// kept. Each meeting left out, `plain`'s first, is checked over every way through the program
/// (`valid`); `None` if `plain` does not pass it.
#[allow(clippy::too_many_arguments)]
fn merged(
    p: &Program,
    st: &Structured,
    all: &[bool],
    meet: Option<&[Meetings]>,
    limit: u32,
    inside: &[HashSet<usize>],
    made: &HashMap<Value, &Inst>,
    plain: LdsLeft,
) -> Option<LdsLeft> {
    let n = p.blocks.len();
    let none = Meetings::default();
    let meet_at = |b: usize| meet.map_or(none, |m| m.get(b).copied().unwrap_or(none));
    let own = |b: usize| meet.is_none() || all[b];
    let mut defs: HashMap<Value, (usize, usize)> = HashMap::new();
    for (b, block) in p.blocks.iter().enumerate() {
        for (i, inst) in block.insts.iter().enumerate() {
            defs.extend(
                inst.writes
                    .iter()
                    .filter(|w| matches!(w.0, Reg::V(_)))
                    .map(|w| (w.1, (b, i))),
            );
        }
    }
    enum Step {
        /// `meeting`: the access gets its own unless left out; `fill`: the constant fill it
        /// writes, for one that gets its own.
        Access {
            i: usize,
            write: bool,
            fp: Footprint,
            meeting: bool,
            fill: Option<u32>,
        },
        /// The program's own `s_barrier` in a block every lane runs: a meeting kept.
        Barrier,
    }
    let steps: Vec<Vec<Step>> = (0..n)
        .map(|b| {
            let mut out = Vec::new();
            for (i, inst) in p.blocks[b].insts.iter().enumerate() {
                // (every access is lowered here: `followed`)
                let write = match lds_use(inst) {
                    LdsUse::Write => true,
                    LdsUse::Read => false,
                    LdsUse::Barrier if all[b] && !inside[b].contains(&i) => {
                        out.push(Step::Barrier);
                        continue;
                    }
                    _ => continue,
                };
                let meeting = own(b);
                out.push(Step::Access {
                    i,
                    write,
                    fp: lds_footprint(p, st, all, &defs, inside, inst, (b, i), limit),
                    meeting,
                    fill: if write && meeting {
                        lds_fill(inst, made)
                    } else {
                        None
                    },
                });
            }
            out
        })
        .collect();
    let words = (limit as usize).div_ceil(64);
    let valid = |left: &LdsLeft| -> bool {
        let mut t_in = vec![Touched::new(words); n];
        loop {
            let mut changed = false;
            for b in 0..n {
                let mut t = t_in[b].clone();
                let m = meet_at(b);
                if m.start {
                    if left.start[b] {
                        if t.writes() {
                            return false;
                        }
                    } else {
                        t.clear();
                    }
                }
                for step in &steps[b] {
                    match step {
                        Step::Barrier => t.clear(),
                        Step::Access {
                            i,
                            write,
                            fp,
                            meeting,
                            fill,
                        } => {
                            let skipped = *meeting
                                && (left.reads.contains(&(b, *i))
                                    || left.writes.contains(&(b, *i)));
                            if skipped {
                                // apart from all since the last meeting kept, or a fill joining
                                // only writes of the same fill
                                let apart = !t.clashes(*write, fp);
                                let fills =
                                    *write && fill.is_some_and(|c| !t.reads() && t.fills.takes(c));
                                if !(apart || fills) {
                                    return false;
                                }
                            } else if *meeting {
                                t.clear();
                            }
                            t.add(*write, fp, *fill);
                        }
                    }
                }
                if m.exit {
                    if left.exit[b] {
                        if t.writes() || m.exit_writes {
                            return false;
                        }
                    } else {
                        t.clear();
                    }
                }
                for next in successors(st, b) {
                    if t_in[next].join(&t) {
                        changed = true;
                    }
                }
            }
            if !changed {
                return true;
            }
        }
    };
    if !valid(&plain) {
        return None;
    }
    let candidates: Vec<(usize, usize, bool)> = (0..n)
        .flat_map(|b| {
            steps[b].iter().filter_map(move |step| match step {
                Step::Access {
                    i,
                    write,
                    fp: Some(_),
                    meeting: true,
                    ..
                } => Some((b, *i, *write)),
                _ => None,
            })
        })
        .filter(|&(b, i, _)| !plain.reads.contains(&(b, i)) && !plain.writes.contains(&(b, i)))
        .collect();
    let mut left = plain;
    for (b, i, write) in candidates {
        let set = if write {
            &mut left.writes
        } else {
            &mut left.reads
        };
        set.insert((b, i));
        if !valid(&left) {
            let set = if write {
                &mut left.writes
            } else {
                &mut left.reads
            };
            set.remove(&(b, i));
        }
    }
    Some(left)
}
