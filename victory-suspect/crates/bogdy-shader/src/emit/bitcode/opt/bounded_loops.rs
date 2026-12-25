//! The iteration guard of a loop proved to end before it (`SUSPECT_BOUNDED_LOOPS`, off by default:
//! [`crate::emit::passes101::bounded_loops`]). Ported code: see NOTICE.md.
//!
//! The lowering counts the iterations of every loop whose end it cannot see (`lower.rs`
//! `count_iteration`): the back edge is taken only while the count, 0 on entry and one more on
//! each back edge, is below the stage's limit, so a loop that never meets its exit cannot hang
//! the GPU. When the loop's own exits allow at most `n` back edges per entry and `n` is below the
//! limit the guard compares with, the guard never fails where the loop would go on: its test is
//! left out of the latch's branch, and the count, the test and the block a lane stopped by it
//! leaves through are then dead.
//!
//! Only a loop of one latch in a reducible graph, whose guard is the lowering's (marked by
//! [`Module::mark_loop_limit_guard`], the count verified in the module itself), and only bounds
//! read from its exits that dominate the latch (a guard never proves a guard needless). The
//! bounds, each exact for every value the program can give:
//!
//! - an `i32` count from constants by a constant step against a constant: every value simulated
//!   in 32-bit wrapping arithmetic until the exit;
//! - the same against a bound loop-invariant whose range is known (`umin`, `and`, `lshr`, a
//!   select, a zero extension): no wrap before the count passes the range's end;
//! - a count down from loop-invariant values of known range to zero;
//! - a mask that loses a bit each iteration (`m & (m - 1)`, `m & ~(1 << firstbitlow(m))`, a
//!   constant shift) until it is zero: at most 32;
//! - `n - (n >> 1)` while `n > 1`: at most 32;
//! - a first-lane waterfall (`waveReadLaneFirst(x) != x`, `x` the same each iteration) outside
//!   pixel programs: each iteration the first lane of those that run the test reads its own
//!   value and leaves, so a lane goes round at most once per lane below it whatever the host's
//!   lanes do together (127 of a wave of 128);
//! - an `f32` count from constants by a constant step against a constant, every value simulated,
//!   none a NaN, an infinity or a denormal (a host that flushes denormals sees the same values),
//!   every sum exact, and all of them multiples of one power of two no finer than the least
//!   normal float within 2^22 of it, so a driver that reorders or contracts the sums under fast
//!   math still gets every value exactly.
//!
//! Left out: a bound through `waveAnyTrue` (it would hold only while the lanes that test it
//! together are at the same iteration; the lowering never puts one in a guarded latch), and a
//! count to a value only known nonzero by a dominating branch with 8-bit range (no equivalent of
//! the exact mesh count plan that bound relies on).

use super::*;

/// A natural loop: its header, the blocks with a back edge to it, and its blocks.
struct BoundedLoop {
    header: usize,
    latches: Vec<usize>,
    in_loop: Vec<bool>,
}

/// The guard of a latch, as the lowering makes it.
#[derive(Clone, Copy)]
enum VerifiedLatchGuard {
    /// `br (real & ok), header, exit` (`stay_true`) or `br (real | stop), exit, header`.
    Masked {
        latch: usize,
        real_cond: V,
        stay_true: bool,
        exit: usize,
        limit: u32,
    },
    /// `br ok, header, abort`: the loop's own exits are above the latch.
    Direct { latch: usize, abort: usize, limit: u32 },
}

impl VerifiedLatchGuard {
    fn limit(self) -> u32 {
        match self {
            Self::Masked { limit, .. } | Self::Direct { limit, .. } => limit,
        }
    }
}

/// What [`Module::prove_single_latch_bound`] reads of the latch's own branch.
#[derive(Clone, Copy)]
enum LatchCond {
    /// The loop's own condition without the guard, and whether it holds to go on.
    Override(V, bool),
    /// Nothing: the branch is the guard itself.
    Skip,
}

fn invert_int_pred(p: u8) -> Option<u8> {
    Some(match p {
        pred::EQ => pred::NE,
        pred::NE => pred::EQ,
        pred::IULT => pred::IUGE,
        pred::IUGE => pred::IULT,
        pred::IULE => pred::IUGT,
        pred::IUGT => pred::IULE,
        pred::SLT => pred::SGE,
        pred::SGE => pred::SLT,
        pred::SLE => pred::SGT,
        pred::SGT => pred::SLE,
        _ => return None,
    })
}

fn swap_int_pred(p: u8) -> Option<u8> {
    Some(match p {
        pred::EQ => pred::EQ,
        pred::NE => pred::NE,
        pred::IULT => pred::IUGT,
        pred::IUGT => pred::IULT,
        pred::IULE => pred::IUGE,
        pred::IUGE => pred::IULE,
        pred::SLT => pred::SGT,
        pred::SGT => pred::SLT,
        pred::SLE => pred::SGE,
        pred::SGE => pred::SLE,
        _ => return None,
    })
}

fn eval_i32_cmp(p: u8, lhs: u32, rhs: u32) -> bool {
    match p {
        pred::EQ => lhs == rhs,
        pred::NE => lhs != rhs,
        pred::IULT => lhs < rhs,
        pred::IULE => lhs <= rhs,
        pred::IUGT => lhs > rhs,
        pred::IUGE => lhs >= rhs,
        pred::SLT => (lhs as i32) < (rhs as i32),
        pred::SLE => (lhs as i32) <= (rhs as i32),
        pred::SGT => (lhs as i32) > (rhs as i32),
        pred::SGE => (lhs as i32) >= (rhs as i32),
        // (never asked: the callers only pass the predicates above)
        _ => true,
    }
}

fn invert_float_pred(p: u8) -> Option<u8> {
    Some(match p {
        pred::FALSE => pred::TRUE,
        pred::TRUE => pred::FALSE,
        pred::OEQ => pred::UNE,
        pred::UNE => pred::OEQ,
        pred::OGT => pred::ULE,
        pred::ULE => pred::OGT,
        pred::OGE => pred::ULT,
        pred::ULT => pred::OGE,
        pred::OLT => pred::UGE,
        pred::UGE => pred::OLT,
        pred::OLE => pred::UGT,
        pred::UGT => pred::OLE,
        pred::ONE => pred::UEQ,
        pred::UEQ => pred::ONE,
        pred::ORD => pred::UNO,
        pred::UNO => pred::ORD,
        _ => return None,
    })
}

fn swap_float_pred(p: u8) -> Option<u8> {
    Some(match p {
        pred::FALSE => pred::FALSE,
        pred::TRUE => pred::TRUE,
        pred::OEQ => pred::OEQ,
        pred::ONE => pred::ONE,
        pred::ORD => pred::ORD,
        pred::UNO => pred::UNO,
        pred::UEQ => pred::UEQ,
        pred::UNE => pred::UNE,
        pred::OGT => pred::OLT,
        pred::OLT => pred::OGT,
        pred::OGE => pred::OLE,
        pred::OLE => pred::OGE,
        pred::UGT => pred::ULT,
        pred::ULT => pred::UGT,
        pred::UGE => pred::ULE,
        pred::ULE => pred::UGE,
        _ => return None,
    })
}

/// A number, not an infinity, and not a denormal (zero is fine).
fn is_normal_or_zero_f32(x: f32) -> bool {
    x.is_finite() && (x == 0.0 || x.abs() >= f32::MIN_POSITIVE)
}

/// A float compare of two numbers (ordered and unordered alike: neither is a NaN).
fn eval_f32_cmp_finite(p: u8, lhs: f32, rhs: f32) -> bool {
    match p {
        pred::FALSE | pred::UNO => false,
        pred::TRUE | pred::ORD => true,
        pred::OEQ | pred::UEQ => lhs == rhs,
        pred::ONE | pred::UNE => lhs != rhs,
        pred::OGT | pred::UGT => lhs > rhs,
        pred::OGE | pred::UGE => lhs >= rhs,
        pred::OLT | pred::ULT => lhs < rhs,
        pred::OLE | pred::ULE => lhs <= rhs,
        _ => true,
    }
}

/// The exponent of a finite float's lowest set bit (`None` for zero).
fn low_bit_exp(x: f32) -> Option<i32> {
    let bits = x.to_bits() & 0x7FFF_FFFF;
    if bits == 0 {
        return None;
    }
    let field = (bits >> 23) as i32;
    let mant = bits & 0x7F_FFFF;
    Some(if field == 0 {
        -149 + mant.trailing_zeros() as i32
    } else {
        field - 150 + (mant | 0x80_0000).trailing_zeros() as i32
    })
}

/// Whether finite `values` are all integer multiples of one power of two `g` no smaller than the
/// least normal float, each at most `2^22 g` in magnitude: sums and differences of a few of them
/// (and the count times the step, the difference of two of them) then stay multiples of `g`
/// below `2^24 g`, exact in `f32` in any order and under contraction, and none is a denormal.
fn on_one_grid(values: &[f32]) -> bool {
    let Some(e) = values.iter().filter_map(|&x| low_bit_exp(x)).min() else {
        return true;
    };
    e >= -126 && values.iter().all(|&x| f64::from(x.abs()) <= 2f64.powi(22 + e))
}

impl Module {
    /// Whether removing the back edges (to a block that dominates the branch) leaves no cycle.
    fn is_reducible_cfg(&self, tree: &Tree) -> bool {
        let n = self.blocks.len();
        // 0: not seen, 1: on the stack, 2: done
        let mut color = vec![0u8; n];
        let mut stack: Vec<(usize, usize)> = Vec::new();
        for &start in &tree.order {
            if color[start] != 0 {
                continue;
            }
            color[start] = 1;
            stack.push((start, 0));
            while let Some((b, idx)) = stack.last_mut() {
                let u = *b;
                let succs = successors(self.blocks[u].term);
                if *idx < succs.len() {
                    let v = succs[*idx];
                    *idx += 1;
                    if Self::dominates(&tree.idom, v, u) {
                        continue;
                    }
                    match color[v] {
                        0 => {
                            color[v] = 1;
                            stack.push((v, 0));
                        }
                        1 => return false,
                        _ => {}
                    }
                } else {
                    color[u] = 2;
                    stack.pop();
                }
            }
        }
        true
    }

    /// Per instruction: the block it is in (`usize::MAX`: none).
    fn build_def_block(&self) -> Vec<usize> {
        let mut def_block = vec![usize::MAX; self.insts.len()];
        for (b, blk) in self.blocks.iter().enumerate() {
            for &id in blk.phis.iter().chain(&blk.body) {
                def_block[id as usize] = b;
            }
        }
        def_block
    }

    /// The natural loops, by header.
    fn collect_natural_loops(&self, tree: &Tree) -> Vec<BoundedLoop> {
        let mut latches_by_header: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for &b in &tree.order {
            for &s in successors(self.blocks[b].term).iter() {
                if Self::dominates(&tree.idom, s, b) {
                    let v = latches_by_header.entry(s).or_default();
                    if !v.contains(&b) {
                        v.push(b);
                    }
                }
            }
        }
        let n_blocks = self.blocks.len();
        let mut loops = Vec::with_capacity(latches_by_header.len());
        for (header, latches) in latches_by_header {
            let mut in_loop = vec![false; n_blocks];
            in_loop[header] = true;
            let mut work = Vec::new();
            for &latch in &latches {
                if !in_loop[latch] {
                    in_loop[latch] = true;
                    work.push(latch);
                }
            }
            while let Some(b) = work.pop() {
                for &p in &tree.preds[b] {
                    if !in_loop[p] {
                        in_loop[p] = true;
                        work.push(p);
                    }
                }
            }
            loops.push(BoundedLoop {
                header,
                latches,
                in_loop,
            });
        }
        loops
    }

    /// Whether `lp` holds the lowering's guard, checked in the module: an `i32` phi in the header
    /// that is 0 on every entry edge and one more on every back edge, compared with a constant
    /// limit by a marked compare that decides every back edge. Its largest limit, the guard of
    /// each latch, and the instructions of the count and its tests.
    fn verify_counter_guard(
        &self,
        lp: &BoundedLoop,
        reached: &[bool],
        tree: &Tree,
        def_block: &[usize],
    ) -> Option<(u32, Vec<VerifiedLatchGuard>, Vec<u32>)> {
        let header = lp.header;
        for &phi_id in &self.blocks[header].phis {
            if self.int_bits(self.insts[phi_id as usize].ty) != Some(32) {
                continue;
            }
            let Op::Phi(incoming) = &self.insts[phi_id as usize].op else {
                continue;
            };
            let mut latch_next: HashMap<usize, u32> = HashMap::default();
            let mut ok_phi = true;
            for &(val, pred) in incoming {
                if !reached[pred] {
                    continue;
                }
                if lp.in_loop[pred] {
                    if !lp.latches.contains(&pred) {
                        ok_phi = false;
                        break;
                    }
                    let V::Inst(next_id) = val else {
                        ok_phi = false;
                        break;
                    };
                    let nb = def_block[next_id as usize];
                    if nb == usize::MAX || !lp.in_loop[nb] || !Self::dominates(&tree.idom, nb, pred) {
                        ok_phi = false;
                        break;
                    }
                    let is_inc = match self.insts[next_id as usize].op {
                        Op::Bin(Bin::Add, a, b) => {
                            (a == V::Inst(phi_id) && self.int_k(b) == Some((32, 1)))
                                || (b == V::Inst(phi_id) && self.int_k(a) == Some((32, 1)))
                        }
                        _ => false,
                    };
                    if !is_inc || latch_next.insert(pred, next_id).is_some() {
                        ok_phi = false;
                        break;
                    }
                } else if self.int_k(val) != Some((32, 0)) {
                    ok_phi = false;
                    break;
                }
            }
            if !ok_phi || latch_next.len() != lp.latches.len() {
                continue;
            }
            let mut guards = Vec::with_capacity(lp.latches.len());
            let mut tag_ids = vec![phi_id];
            let mut max_limit = 0u32;
            let mut all_guarded = true;
            for &latch in &lp.latches {
                let next_id = latch_next[&latch];
                tag_ids.push(next_id);
                let Some(Term::CondBr(br_cond, t, f)) = self.blocks[latch].term else {
                    all_guarded = false;
                    break;
                };
                if t == f || (t == header) == (f == header) {
                    all_guarded = false;
                    break;
                }
                let stay_true = t == header;
                let other_succ = if stay_true { f } else { t };
                if lp.in_loop[other_succ] {
                    all_guarded = false;
                    break;
                }
                // `next <u limit` holds to go on, `next >=u limit` to stop.
                let match_cmp = |v: V| -> Option<(u32, u32)> {
                    let V::Inst(cid) = v else { return None };
                    if !self.loop_limit_guards.contains(&cid) {
                        return None;
                    }
                    let Op::Cmp(p, a, b) = self.insts[cid as usize].op else {
                        return None;
                    };
                    let k32 = |v: V| self.int_k(v).and_then(|(bits, k)| (bits == 32).then_some(k as u32));
                    let lim = if stay_true {
                        if p == pred::IULT && a == V::Inst(next_id) {
                            k32(b)
                        } else if p == pred::IUGT && b == V::Inst(next_id) {
                            k32(a)
                        } else {
                            None
                        }
                    } else if p == pred::IUGE && a == V::Inst(next_id) {
                        k32(b)
                    } else if p == pred::IULE && b == V::Inst(next_id) {
                        k32(a)
                    } else {
                        None
                    };
                    lim.filter(|&k| k > 0).map(|k| (k, cid))
                };
                let parsed = if let Some((lim, cid)) = match_cmp(br_cond) {
                    tag_ids.push(cid);
                    Some(VerifiedLatchGuard::Direct {
                        latch,
                        abort: other_succ,
                        limit: lim,
                    })
                } else if let V::Inst(comb_id) = br_cond {
                    let masked = |a: V, b: V| {
                        match_cmp(b)
                            .map(|(lim, cid)| (a, lim, cid))
                            .or_else(|| match_cmp(a).map(|(lim, cid)| (b, lim, cid)))
                    };
                    let found = match self.insts[comb_id as usize].op {
                        Op::Bin(Bin::And, a, b) if stay_true => masked(a, b),
                        Op::Bin(Bin::Or, a, b) if !stay_true => masked(a, b),
                        _ => None,
                    };
                    found.map(|(real_cond, lim, cid)| {
                        tag_ids.push(cid);
                        VerifiedLatchGuard::Masked {
                            latch,
                            real_cond,
                            stay_true,
                            exit: other_succ,
                            limit: lim,
                        }
                    })
                } else {
                    None
                };
                let Some(g) = parsed else {
                    all_guarded = false;
                    break;
                };
                max_limit = max_limit.max(g.limit());
                guards.push(g);
            }
            if all_guarded && max_limit > 0 {
                return Some((max_limit, guards, tag_ids));
            }
        }
        None
    }

    /// Whether `v` is the same on every iteration of `lp`: a constant, or made outside the loop
    /// in a block that dominates its header.
    fn is_loop_invariant(&self, v: V, lp: &BoundedLoop, tree: &Tree, def_block: &[usize]) -> bool {
        match v {
            V::Const(_) | V::Global(_) | V::Func(_) => true,
            V::Inst(id) => {
                let db = def_block[id as usize];
                db != usize::MAX && !lp.in_loop[db] && Self::dominates(&tree.idom, db, lp.header)
            }
        }
    }

    /// Whether `v_next`, the next value of the `i32` mask `phi`, keeps 0 at 0 and loses at least
    /// one set bit otherwise: the most iterations before the mask is 0 (at most 32).
    fn bitmask_drain_max_iters(&self, v_next: V, phi: V) -> Option<u32> {
        let V::Inst(nid) = v_next else { return None };
        match self.insts[nid as usize].op {
            Op::Bin(Bin::And, a, b) => {
                let check_pair = |x: V, y: V| -> Option<u32> {
                    if x != phi {
                        return None;
                    }
                    let V::Inst(yid) = y else { return None };
                    match self.insts[yid as usize].op {
                        // m & (m - 1), m & (m + -1): the lowest set bit cleared.
                        Op::Bin(Bin::Sub, p, one) if p == phi && self.int_k(one) == Some((32, 1)) => {
                            Some(32)
                        }
                        Op::Bin(Bin::Add, p, neg1)
                            if (p == phi && self.int_k(neg1) == Some((32, 0xFFFF_FFFF)))
                                || (neg1 == phi && self.int_k(p) == Some((32, 0xFFFF_FFFF))) =>
                        {
                            Some(32)
                        }
                        // m & ~(1 << firstbitlow(m)): the lowest set bit cleared; a mask of 0
                        // gives 0 whatever the shift by firstbitlow(0) gives.
                        Op::Bin(Bin::Xor, p, all1) => {
                            let bit = if self.int_k(all1) == Some((32, 0xFFFF_FFFF)) {
                                p
                            } else if self.int_k(p) == Some((32, 0xFFFF_FFFF)) {
                                all1
                            } else {
                                return None;
                            };
                            let V::Inst(sh_id) = bit else { return None };
                            let Op::Bin(Bin::Shl, one, idx) = self.insts[sh_id as usize].op else {
                                return None;
                            };
                            if self.int_k(one) != Some((32, 1)) {
                                return None;
                            }
                            let V::Inst(fb_id) = idx else { return None };
                            let Op::Call(f, ref args) = self.insts[fb_id as usize].op else {
                                return None;
                            };
                            (self.funcs[f as usize].name == "dx.op.unaryBits.i32"
                                && args.len() == 2
                                && self.int_k(args[0]) == Some((32, 32))
                                && args[1] == phi)
                                .then_some(32)
                        }
                        _ => None,
                    }
                };
                check_pair(a, b).or_else(|| check_pair(b, a))
            }
            // A shift by a constant 1..=31 fills with zeros: 0 in at most ceil(32 / s).
            Op::Bin(Bin::LShr | Bin::Shl, x, sh) if x == phi => {
                let (32, s) = self.int_k(sh)? else { return None };
                let s = s as u32;
                (1..=31).contains(&s).then(|| 32u32.div_ceil(s))
            }
            _ => None,
        }
    }

    /// Whether `v` is an `i32` phi of the header whose only value from the loop comes from
    /// `latch`, or that value: the phi, that value, and whether `v` is that value (the count
    /// after its step).
    fn match_header_phi_i32(
        &self,
        v: V,
        lp: &BoundedLoop,
        latch: usize,
        reached: &[bool],
    ) -> Option<(u32, V, bool)> {
        let V::Inst(vid) = v else { return None };
        if self.int_bits(self.insts[vid as usize].ty) != Some(32) {
            return None;
        }
        for &pid in &self.blocks[lp.header].phis {
            let Op::Phi(incoming) = &self.insts[pid as usize].op else {
                continue;
            };
            if self.int_bits(self.insts[pid as usize].ty) != Some(32) {
                continue;
            }
            let mut back_val = None;
            let mut bad = false;
            for &(iv, pred) in incoming {
                if !reached[pred] {
                    continue;
                }
                if lp.in_loop[pred] && (pred != latch || back_val.replace(iv).is_some()) {
                    bad = true;
                    break;
                }
            }
            if bad {
                continue;
            }
            let Some(bv) = back_val else { continue };
            if vid == pid {
                return Some((pid, bv, false));
            }
            if bv == v {
                return Some((pid, bv, true));
            }
        }
        None
    }

    fn is_undef_val(&self, v: V) -> bool {
        matches!(v, V::Const(i) if matches!(self.consts[i as usize].1, Const::Undef))
    }

    /// An inclusive unsigned range of the `i32` value `v` (sound, and coarse).
    fn loop_bound_range_u(&self, v: V, depth: u32) -> (u32, u32) {
        if let Some((32, k)) = self.int_k(v) {
            let k = k as u32;
            return (k, k);
        }
        let V::Inst(id) = v else {
            return (0, u32::MAX);
        };
        let Some(next) = depth.checked_sub(1) else {
            return (0, u32::MAX);
        };
        match &self.insts[id as usize].op {
            Op::Cast(Cast::ZExt, src) => match self.int_bits(self.type_of(*src)) {
                Some(sb) if sb < 32 => (0, mask(sb) as u32),
                _ => (0, u32::MAX),
            },
            // (no more than either operand)
            Op::Bin(Bin::And, x, y) => {
                let (_, hx) = self.loop_bound_range_u(*x, next);
                let (_, hy) = self.loop_bound_range_u(*y, next);
                (0, hx.min(hy))
            }
            Op::Bin(Bin::LShr, x, sh) => match self.int_k(*sh) {
                Some((_, s)) if s < 32 => {
                    let (lx, hx) = self.loop_bound_range_u(*x, next);
                    (lx >> s, hx >> s)
                }
                _ => (0, u32::MAX),
            },
            Op::Select(_, t, f) => {
                let (lt, ht) = self.loop_bound_range_u(*t, next);
                let (lf, hf) = self.loop_bound_range_u(*f, next);
                (lt.min(lf), ht.max(hf))
            }
            Op::Call(f, args)
                if self.funcs[*f as usize].name == "dx.op.binary.i32" && args.len() == 3 =>
            {
                let (la, ha) = self.loop_bound_range_u(args[1], next);
                let (lb, hb) = self.loop_bound_range_u(args[2], next);
                match self.int_k(args[0]).map(|k| k.1) {
                    // UMin, UMax
                    Some(40) => (la.min(lb), ha.min(hb)),
                    Some(39) => (la.max(lb), ha.max(hb)),
                    _ => (0, u32::MAX),
                }
            }
            _ => (0, u32::MAX),
        }
    }

    /// An inclusive signed range of the `i32` value `v` (sound, and coarse).
    fn loop_bound_range_s(&self, v: V, depth: u32) -> (i32, i32) {
        if let Some((32, k)) = self.int_k(v) {
            let k = k as u32 as i32;
            return (k, k);
        }
        let V::Inst(id) = v else {
            return (i32::MIN, i32::MAX);
        };
        let Some(next) = depth.checked_sub(1) else {
            return (i32::MIN, i32::MAX);
        };
        match &self.insts[id as usize].op {
            Op::Cast(Cast::ZExt, src) => match self.int_bits(self.type_of(*src)) {
                Some(sb) if sb < 31 => (0, mask(sb) as i32),
                _ => (i32::MIN, i32::MAX),
            },
            Op::Cast(Cast::SExt, src) => match self.int_bits(self.type_of(*src)) {
                Some(sb) if sb > 0 && sb < 32 => {
                    let hi = ((1i64 << (sb - 1)) - 1) as i32;
                    let lo = -(1i64 << (sb - 1)) as i32;
                    (lo, hi)
                }
                _ => (i32::MIN, i32::MAX),
            },
            Op::Bin(Bin::And | Bin::LShr, _, _) => {
                let (lo, hi) = self.loop_bound_range_u(v, next);
                if hi <= i32::MAX as u32 {
                    (lo as i32, hi as i32)
                } else {
                    (i32::MIN, i32::MAX)
                }
            }
            Op::Select(_, t, f) => {
                let (lt, ht) = self.loop_bound_range_s(*t, next);
                let (lf, hf) = self.loop_bound_range_s(*f, next);
                (lt.min(lf), ht.max(hf))
            }
            Op::Call(f, args)
                if self.funcs[*f as usize].name == "dx.op.binary.i32" && args.len() == 3 =>
            {
                let (la, ha) = self.loop_bound_range_s(args[1], next);
                let (lb, hb) = self.loop_bound_range_s(args[2], next);
                match self.int_k(args[0]).map(|k| k.1) {
                    // IMin, IMax
                    Some(38) => (la.min(lb), ha.min(hb)),
                    Some(37) => (la.max(lb), ha.max(hb)),
                    _ => (i32::MIN, i32::MAX),
                }
            }
            _ => (i32::MIN, i32::MAX),
        }
    }

    /// A bound below `limit_cap` on the back edges `latch` takes while `lhs <raw_pred> rhs`
    /// (an `i32` compare) is what keeps the loop going (`stay_on_true`: holds; else fails).
    #[allow(clippy::too_many_arguments)]
    fn prove_cmp_bound(
        &self,
        lp: &BoundedLoop,
        latch: usize,
        reached: &[bool],
        tree: &Tree,
        def_block: &[usize],
        raw_pred: u8,
        raw_lhs: V,
        raw_rhs: V,
        stay_on_true: bool,
        limit_cap: u32,
    ) -> Option<u32> {
        let p = if stay_on_true {
            raw_pred
        } else {
            invert_int_pred(raw_pred)?
        };
        let p_swapped = swap_int_pred(p)?;
        for (pred_cur, lhs, rhs) in [(p, raw_lhs, raw_rhs), (p_swapped, raw_rhs, raw_lhs)] {
            // A first-lane waterfall, `waveReadLaneFirst(x) != x` to go on, outside pixel
            // programs (a helper lane may never be the first one).
            if !self.pixel_guards
                && pred_cur == pred::NE
                && !self.is_undef_val(rhs)
                && self.is_loop_invariant(rhs, lp, tree, def_block)
                && let V::Inst(wid) = lhs
                && def_block[wid as usize] == lp.header
                && let Op::Call(f, ref args) = self.insts[wid as usize].op
                && self.funcs[f as usize].name == "dx.op.waveReadLaneFirst.i32"
                && args.len() == 2
                && self.int_k(args[0]) == Some((32, 118))
                && args[1] == rhs
                && 127 < limit_cap
            {
                return Some(127);
            }

            // `n - (n >> 1)` while `(n >> 1) != 0`, `n >u 1` or `n >=u 2`: from any `n`,
            // `u32::MAX -> 2^31 -> ... -> 1` in 32 steps; 0 and 1 stay.
            let halving_candidate = if self.int_k(rhs) == Some((32, 0))
                && matches!(pred_cur, pred::NE | pred::IUGT)
                && let V::Inst(lid) = lhs
                && let Op::Bin(Bin::LShr, inner, sh) = self.insts[lid as usize].op
                && self.int_k(sh) == Some((32, 1))
            {
                Some((inner, Some(lhs)))
            } else if (pred_cur == pred::IUGT && self.int_k(rhs) == Some((32, 1)))
                || (pred_cur == pred::IUGE && self.int_k(rhs) == Some((32, 2)))
            {
                Some((lhs, None))
            } else {
                None
            };
            if let Some((cand_v, half_opt)) = halving_candidate
                && let Some((phi_id, back_val, is_post_step)) =
                    self.match_header_phi_i32(cand_v, lp, latch, reached)
                && let V::Inst(bid) = back_val
                && let Op::Bin(Bin::Sub, a, b) = self.insts[bid as usize].op
                && a == V::Inst(phi_id)
                && (half_opt == Some(b)
                    || matches!(
                        b,
                        V::Inst(sid)
                            if matches!(
                                self.insts[sid as usize].op,
                                Op::Bin(Bin::LShr, x, sh)
                                    if x == V::Inst(phi_id) && self.int_k(sh) == Some((32, 1))
                            )
                    ))
            {
                let max_be = if is_post_step { 31u32 } else { 32u32 };
                if max_be < limit_cap {
                    return Some(max_be);
                }
            }

            let Some((phi_id, back_val, is_post_step)) =
                self.match_header_phi_i32(lhs, lp, latch, reached)
            else {
                continue;
            };
            let phi_v = V::Inst(phi_id);

            // A mask that drains to 0 (`m != 0` or `m >u 0` to go on).
            if self.int_k(rhs) == Some((32, 0))
                && matches!(pred_cur, pred::NE | pred::IUGT)
                && let Some(max_iters) = self.bitmask_drain_max_iters(back_val, phi_v)
            {
                let max_be = if is_post_step {
                    max_iters.saturating_sub(1)
                } else {
                    max_iters
                };
                if max_be < limit_cap {
                    return Some(max_be);
                }
            }

            // A count by a constant step (`phi + step` or `phi - step`).
            let step: i32 = match back_val {
                V::Inst(bid) => match self.insts[bid as usize].op {
                    Op::Bin(Bin::Add, a, b) => {
                        let k = if a == phi_v {
                            self.int_k(b)
                        } else if b == phi_v {
                            self.int_k(a)
                        } else {
                            None
                        };
                        match k {
                            Some((32, k)) => k as u32 as i32,
                            _ => continue,
                        }
                    }
                    Op::Bin(Bin::Sub, a, b) if a == phi_v => match self.int_k(b) {
                        Some((32, k)) => (0u32.wrapping_sub(k as u32)) as i32,
                        _ => continue,
                    },
                    _ => continue,
                },
                _ => continue,
            };
            if step == 0 || !self.is_loop_invariant(rhs, lp, tree, def_block) {
                continue;
            }
            let Op::Phi(incoming) = &self.insts[phi_id as usize].op else {
                continue;
            };
            let init_vals: Vec<V> = incoming
                .iter()
                .filter(|&&(_, pred)| reached[pred] && !lp.in_loop[pred])
                .map(|&(iv, _)| iv)
                .collect();
            if init_vals.is_empty() {
                continue;
            }
            let const_inits: Option<Vec<u32>> = init_vals
                .iter()
                .map(|&iv| self.int_k(iv).and_then(|(bits, k)| (bits == 32).then_some(k as u32)))
                .collect();

            // Constant starts against a constant: every value simulated (wrapping).
            if let (Some(inits), Some((32, rhs_k))) = (&const_inits, self.int_k(rhs)) {
                let bound = rhs_k as u32;
                let cap = limit_cap.min(4096);
                let step_u = step as u32;
                let mut max_be = 0u32;
                let mut all_ok = true;
                for &init in inits {
                    let first_out = (1..=cap).find(|&k| {
                        let steps = if is_post_step { k } else { k - 1 };
                        !eval_i32_cmp(pred_cur, init.wrapping_add(step_u.wrapping_mul(steps)), bound)
                    });
                    match first_out {
                        Some(k) => max_be = max_be.max(k - 1),
                        None => {
                            all_ok = false;
                            break;
                        }
                    }
                }
                if all_ok && max_be < limit_cap {
                    return Some(max_be);
                }
            }

            // Constant starts counting up against a loop-invariant bound of known range: no wrap
            // before the count passes the range's end.
            if let Some(inits) = &const_inits {
                if step > 0 && matches!(pred_cur, pred::IULT | pred::IULE) {
                    let (_, u_hi) = self.loop_bound_range_u(rhs, 6);
                    if u_hi < u32::MAX {
                        let su = step as u32;
                        let mut max_be = 0u32;
                        let mut all_ok = true;
                        for &init in inits {
                            let Some(v1) = (if is_post_step { init.checked_add(su) } else { Some(init) })
                            else {
                                all_ok = false;
                                break;
                            };
                            let be = if (pred_cur == pred::IULT && v1 >= u_hi)
                                || (pred_cur == pred::IULE && v1 > u_hi)
                            {
                                0
                            } else {
                                let span = if pred_cur == pred::IULT {
                                    u64::from(u_hi - v1)
                                } else {
                                    u64::from(u_hi - v1) + 1
                                };
                                let needed = span.div_ceil(u64::from(su));
                                if u64::from(v1).saturating_add(needed.saturating_mul(u64::from(su)))
                                    > u64::from(u32::MAX)
                                {
                                    all_ok = false;
                                    break;
                                }
                                let Ok(b) = u32::try_from(needed) else {
                                    all_ok = false;
                                    break;
                                };
                                b
                            };
                            max_be = max_be.max(be);
                        }
                        if all_ok && max_be < limit_cap {
                            return Some(max_be);
                        }
                    }
                } else if step > 0 && matches!(pred_cur, pred::SLT | pred::SLE) {
                    let (_, s_hi) = self.loop_bound_range_s(rhs, 6);
                    if s_hi < i32::MAX {
                        let mut max_be = 0u32;
                        let mut all_ok = true;
                        for &init in inits {
                            let v1 = i64::from(init as i32) + if is_post_step { i64::from(step) } else { 0 };
                            if v1 > i64::from(i32::MAX) {
                                all_ok = false;
                                break;
                            }
                            let hi64 = i64::from(s_hi);
                            let be = if (pred_cur == pred::SLT && v1 >= hi64)
                                || (pred_cur == pred::SLE && v1 > hi64)
                            {
                                0
                            } else {
                                let span = (hi64 - v1) as u64 + u64::from(pred_cur == pred::SLE);
                                let needed = span.div_ceil(step as u64);
                                if v1.saturating_add((needed as i64).saturating_mul(i64::from(step)))
                                    > i64::from(i32::MAX)
                                {
                                    all_ok = false;
                                    break;
                                }
                                let Ok(b) = u32::try_from(needed) else {
                                    all_ok = false;
                                    break;
                                };
                                b
                            };
                            max_be = max_be.max(be);
                        }
                        if all_ok && max_be < limit_cap {
                            return Some(max_be);
                        }
                    }
                }
            }

            // A count down to 0 from loop-invariant starts of known range.
            if step < 0
                && self.int_k(rhs) == Some((32, 0))
                && init_vals
                    .iter()
                    .all(|&iv| self.is_loop_invariant(iv, lp, tree, def_block))
            {
                let sd = step.unsigned_abs();
                let mut u_lo = u32::MAX;
                let mut u_hi = 0u32;
                for &iv in &init_vals {
                    let (lo, hi) = self.loop_bound_range_u(iv, 6);
                    u_lo = u_lo.min(lo);
                    u_hi = u_hi.max(hi);
                }
                let half_i32 = (i32::MAX as u32) / 2;
                let proven = if pred_cur == pred::SGT && u_hi <= half_i32 && sd <= half_i32 {
                    Some(if is_post_step {
                        if u_hi == 0 { 0 } else { (u_hi - 1) / sd }
                    } else {
                        u_hi.div_ceil(sd)
                    })
                } else if pred_cur == pred::SGE && u_hi <= half_i32 && sd <= half_i32 {
                    Some(if is_post_step {
                        u_hi / sd
                    } else {
                        (u_hi / sd).saturating_add(1)
                    })
                } else if pred_cur == pred::NE && sd == 1 && u_lo >= 1 && u_hi < u32::MAX {
                    // (a start of at least 1 cannot wrap past 0)
                    Some(if is_post_step { u_hi - 1 } else { u_hi })
                } else {
                    None
                };
                if let Some(be) = proven
                    && be < limit_cap
                {
                    return Some(be);
                }
            }
        }
        None
    }

    /// A bound below `limit_cap` on the back edges `latch` takes while `cond` is what keeps the
    /// loop going (`stay_on_true`: holds; else fails), through `and`, `or` and `not`.
    #[allow(clippy::too_many_arguments)]
    fn prove_cond_bound(
        &self,
        lp: &BoundedLoop,
        latch: usize,
        reached: &[bool],
        tree: &Tree,
        def_block: &[usize],
        cond: V,
        stay_on_true: bool,
        limit_cap: u32,
        depth: u32,
    ) -> Option<u32> {
        let depth = depth.checked_sub(1)?;
        if let Some((1, k)) = self.int_k(cond) {
            return ((k != 0) != stay_on_true).then_some(0);
        }
        let V::Inst(cid) = cond else { return None };
        // A guard never proves a guard needless (its own or another loop's).
        if self.loop_limit_guards.contains(&cid) {
            return None;
        }
        let sub = |c: V, stay: bool| {
            self.prove_cond_bound(lp, latch, reached, tree, def_block, c, stay, limit_cap, depth)
        };
        // Either one ending the loop ends it.
        let either = |a: Option<u32>, b: Option<u32>| match (a, b) {
            (Some(x), Some(y)) => Some(x.min(y)),
            (x, y) => x.or(y),
        };
        match self.insts[cid as usize].op {
            Op::Bin(Bin::And, a, b) if stay_on_true => either(sub(a, true), sub(b, true)),
            Op::Bin(Bin::Or, a, b) if !stay_on_true => either(sub(a, false), sub(b, false)),
            Op::Bin(Bin::Xor, a, b) if self.int_k(b) == Some((1, 1)) => sub(a, !stay_on_true),
            Op::Bin(Bin::Xor, a, b) if self.int_k(a) == Some((1, 1)) => sub(b, !stay_on_true),
            Op::Cmp(p, lhs, rhs) if self.int_bits(self.type_of(lhs)) == Some(32) => self
                .prove_cmp_bound(
                    lp,
                    latch,
                    reached,
                    tree,
                    def_block,
                    p,
                    lhs,
                    rhs,
                    stay_on_true,
                    limit_cap,
                ),
            Op::Cmp(p, lhs, rhs) if self.types[self.type_of(lhs).0 as usize] == TypeDef::Float => {
                self.prove_fcmp_bound(lp, latch, reached, p, lhs, rhs, stay_on_true, limit_cap)
            }
            _ => None,
        }
    }

    /// A bound below `limit_cap` for an `f32` count (a float phi, or an `i32` phi of its bits)
    /// from constants by a constant `fadd`/`fsub`, tested by `fcmp` against a constant: every
    /// value simulated, none a NaN, an infinity or a denormal, every step exact, and all on one
    /// grid ([`on_one_grid`]), so no host's rounding, flushing or reordering changes a value.
    #[allow(clippy::too_many_arguments)]
    fn prove_fcmp_bound(
        &self,
        lp: &BoundedLoop,
        latch: usize,
        reached: &[bool],
        raw_pred: u8,
        raw_lhs: V,
        raw_rhs: V,
        stay_on_true: bool,
        limit_cap: u32,
    ) -> Option<u32> {
        let p = if stay_on_true {
            raw_pred
        } else {
            invert_float_pred(raw_pred)?
        };
        let p_swapped = swap_float_pred(p)?;
        for (pred_cur, lhs, rhs) in [(p, raw_lhs, raw_rhs), (p_swapped, raw_rhs, raw_lhs)] {
            let Some(bound) = self.float_k(rhs) else {
                continue;
            };
            if !is_normal_or_zero_f32(bound) {
                continue;
            }
            let V::Inst(lhs_id) = lhs else {
                continue;
            };
            for &pid in &self.blocks[lp.header].phis {
                let phi_ty = &self.types[self.insts[pid as usize].ty.0 as usize];
                let phi_is_i32 = *phi_ty == TypeDef::Int(32);
                let phi_is_f32 = *phi_ty == TypeDef::Float;
                if !phi_is_i32 && !phi_is_f32 {
                    continue;
                }
                let Op::Phi(incoming) = &self.insts[pid as usize].op else {
                    continue;
                };
                let mut back_val = None;
                let mut init_f32s = Vec::new();
                let mut ok = true;
                for &(iv, pred) in incoming {
                    if !reached[pred] {
                        continue;
                    }
                    if lp.in_loop[pred] {
                        if pred != latch || back_val.replace(iv).is_some() {
                            ok = false;
                            break;
                        }
                    } else {
                        let init_f = if phi_is_f32 {
                            self.float_k(iv)
                        } else {
                            self.int_k(iv)
                                .and_then(|(bits, k)| (bits == 32).then_some(f32::from_bits(k as u32)))
                        };
                        match init_f {
                            Some(f) if is_normal_or_zero_f32(f) => init_f32s.push(f),
                            _ => {
                                ok = false;
                                break;
                            }
                        }
                    }
                }
                if !ok || init_f32s.is_empty() {
                    continue;
                }
                let Some(bv) = back_val else { continue };
                // An `i32` phi takes the bits of the float sum.
                let step_v = if phi_is_i32 {
                    let V::Inst(bid) = bv else { continue };
                    let Op::Cast(Cast::Bitcast, inner) = self.insts[bid as usize].op else {
                        continue;
                    };
                    if self.types[self.type_of(inner).0 as usize] != TypeDef::Float {
                        continue;
                    }
                    inner
                } else {
                    bv
                };
                let is_phi_as_f32 = |v: V| -> bool {
                    if phi_is_f32 {
                        v == V::Inst(pid)
                    } else {
                        matches!(
                            v,
                            V::Inst(cid) if matches!(
                                self.insts[cid as usize].op,
                                Op::Cast(Cast::Bitcast, V::Inst(p0)) if p0 == pid
                            )
                        )
                    }
                };
                let is_post_step = if V::Inst(lhs_id) == step_v {
                    true
                } else if is_phi_as_f32(V::Inst(lhs_id)) {
                    false
                } else {
                    continue;
                };
                let V::Inst(sid) = step_v else { continue };
                let (step, is_sub) = match self.insts[sid as usize].op {
                    Op::Bin(Bin::Add, a, b) => {
                        let k = if is_phi_as_f32(a) {
                            self.float_k(b)
                        } else if is_phi_as_f32(b) {
                            self.float_k(a)
                        } else {
                            None
                        };
                        match k {
                            Some(k) => (k, false),
                            None => continue,
                        }
                    }
                    Op::Bin(Bin::Sub, a, b) if is_phi_as_f32(a) => match self.float_k(b) {
                        Some(k) => (k, true),
                        None => continue,
                    },
                    _ => continue,
                };
                if !is_normal_or_zero_f32(step) || step == 0.0 {
                    continue;
                }
                let cap = limit_cap.min(4096);
                let mut grid = vec![bound, step];
                grid.extend_from_slice(&init_f32s);
                let mut max_be = 0u32;
                let mut all_ok = true;
                for &init in &init_f32s {
                    let mut cur = init;
                    let mut found = None;
                    for k in 1..=cap {
                        let next = if is_sub { cur - step } else { cur + step };
                        let exact64 = if is_sub {
                            f64::from(cur) - f64::from(step)
                        } else {
                            f64::from(cur) + f64::from(step)
                        };
                        if !is_normal_or_zero_f32(next)
                            || f64::from(next) != exact64
                            || next.to_bits() == cur.to_bits()
                        {
                            break;
                        }
                        grid.push(next);
                        let v_k = if is_post_step { next } else { cur };
                        if !eval_f32_cmp_finite(pred_cur, v_k, bound) {
                            found = Some(k - 1);
                            break;
                        }
                        cur = next;
                    }
                    match found {
                        Some(be) => max_be = max_be.max(be),
                        None => {
                            all_ok = false;
                            break;
                        }
                    }
                }
                if all_ok && max_be < limit_cap && on_one_grid(&grid) {
                    return Some(max_be);
                }
            }
        }
        None
    }

    /// A bound below `limit_cap` on the back edges of `lp` (one latch), from every branch out of
    /// the loop on the way from the header to the latch (each dominates the latch: a lane that
    /// goes round passed each one the way that stays).
    fn prove_single_latch_bound(
        &self,
        lp: &BoundedLoop,
        reached: &[bool],
        tree: &Tree,
        def_block: &[usize],
        latch_cond: LatchCond,
        limit_cap: u32,
    ) -> Option<u32> {
        if lp.latches.len() != 1 {
            return None;
        }
        let latch = lp.latches[0];
        let mut best: Option<u32> = None;
        let mut cur = latch;
        loop {
            let cond_stay = if cur == latch {
                match latch_cond {
                    LatchCond::Override(c, stay) => Some((c, stay)),
                    LatchCond::Skip => None,
                }
            } else if let Some(Term::CondBr(c, t, f)) = self.blocks[cur].term {
                if lp.in_loop[t] && !lp.in_loop[f] {
                    Some((c, true))
                } else if lp.in_loop[f] && !lp.in_loop[t] {
                    Some((c, false))
                } else {
                    None
                }
            } else {
                None
            };
            if let Some((cond, stay_true)) = cond_stay
                && let Some(bound) = self.prove_cond_bound(
                    lp, latch, reached, tree, def_block, cond, stay_true, limit_cap, 4,
                )
            {
                best = Some(best.map_or(bound, |b| b.min(bound)));
            }
            if cur == lp.header {
                break;
            }
            let p = tree.idom[cur];
            if p == cur || p == usize::MAX || !lp.in_loop[p] {
                break;
            }
            cur = p;
        }
        best
    }

    /// Leaves out the lowering's guard of every loop of one latch whose own exits take it out
    /// in fewer back edges than the guard's limit. Whether any was.
    pub(super) fn strip_bounded_loop_guards(&mut self) -> bool {
        if self.blocks.is_empty() || self.loop_limit_guards.is_empty() {
            return false;
        }
        let reached = self.reached();
        let tree = self.dominator_tree();
        if !self.is_reducible_cfg(&tree) {
            return false;
        }
        let loops = self.collect_natural_loops(&tree);
        if loops.is_empty() {
            return false;
        }
        let def_block = self.build_def_block();
        let mut rewrites: Vec<(usize, Term, Option<usize>, Vec<u32>)> = Vec::new();
        for lp in &loops {
            if lp.latches.len() != 1 {
                continue;
            }
            let Some((limit, guards, tag_ids)) =
                self.verify_counter_guard(lp, &reached, &tree, &def_block)
            else {
                continue;
            };
            let guard = guards[0];
            let latch_cond = match guard {
                VerifiedLatchGuard::Masked { real_cond, stay_true, .. } => {
                    LatchCond::Override(real_cond, stay_true)
                }
                // (the latch's branch is the guard: only the exits above it count)
                VerifiedLatchGuard::Direct { .. } => LatchCond::Skip,
            };
            if let Some(max_be) =
                self.prove_single_latch_bound(lp, &reached, &tree, &def_block, latch_cond, limit)
                && max_be < limit
            {
                match guard {
                    VerifiedLatchGuard::Masked {
                        latch,
                        real_cond,
                        stay_true,
                        exit,
                        ..
                    } => {
                        let term = if stay_true {
                            Term::CondBr(real_cond, lp.header, exit)
                        } else {
                            Term::CondBr(real_cond, exit, lp.header)
                        };
                        rewrites.push((latch, term, None, tag_ids));
                    }
                    VerifiedLatchGuard::Direct { latch, abort, .. } => {
                        rewrites.push((latch, Term::Br(lp.header), Some(abort), tag_ids));
                    }
                }
            }
        }
        if rewrites.is_empty() {
            return false;
        }
        for (latch, new_term, removed_succ, tag_ids) in rewrites {
            self.blocks[latch].term = Some(new_term);
            if let Some(dead_succ) = removed_succ {
                for &pid in &self.blocks[dead_succ].phis {
                    if let Op::Phi(incoming) = &mut self.insts[pid as usize].op {
                        incoming.retain(|&(_, from)| from != latch);
                    }
                }
            }
            self.loop_limit_guards.retain(|g| !tag_ids.contains(g));
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The lowering's guard on the back edge from `latch` to `head`: a count, 0 on the entry
    /// edge from `pre`, one more on the back edge, below `limit` to go on.
    fn guard(m: &mut Module, pre: usize, head: usize, latch: usize, limit: u32, pixel: bool) -> V {
        let i32t = m.int(32);
        let count = m.phi(head, i32t);
        let (z, one, cap) = (m.i32(0), m.i32(1), m.i32(limit));
        let next = m.bin(latch, Bin::Add, count, one);
        let ok = m.cmp(latch, pred::IULT, next, cap);
        m.set_phi(count, vec![(z, pre), (next, latch)]);
        m.mark_loop_limit_guard(ok, pixel);
        ok
    }

    /// How the guard of [`counted`] sits: on the header's own branch, or alone on a latch below
    /// a header that holds the loop's test.
    #[derive(Clone, Copy, PartialEq)]
    enum Shape {
        Masked,
        Direct,
    }

    /// The parts of a test loop.
    struct Made {
        m: Module,
        entry: usize,
        head: usize,
        latch: usize,
        exit: usize,
    }

    /// A loop over `i` (from `init`, `i = i +/- step`, a phi of `ty` updated by `update`) that
    /// goes on while `test(i or the updated i)` holds, guarded at `limit` in `shape`.
    #[allow(clippy::too_many_arguments)]
    fn made(
        shape: Shape,
        limit: u32,
        pixel: bool,
        ty: impl FnOnce(&mut Module) -> Ty,
        init: impl FnOnce(&mut Module, usize) -> V,
        update: impl FnOnce(&mut Module, usize, V) -> V,
        test: impl FnOnce(&mut Module, usize, V, V) -> V,
    ) -> Made {
        let mut m = Module::default();
        let [entry, head, latch, exit, abort] = std::array::from_fn(|_| m.new_block());
        let t = ty(&mut m);
        let start = init(&mut m, entry);
        m.terminate(entry, Term::Br(head));
        let i = m.phi(head, t);
        let next = update(&mut m, head, i);
        let more = test(&mut m, head, i, next);
        let back = if shape == Shape::Direct { latch } else { head };
        let ok = guard(&mut m, entry, head, back, limit, pixel);
        match shape {
            Shape::Direct => {
                m.terminate(head, Term::CondBr(more, latch, exit));
                m.terminate(latch, Term::CondBr(ok, head, abort));
            }
            Shape::Masked => {
                let both = m.bin(head, Bin::And, more, ok);
                m.terminate(head, Term::CondBr(both, head, exit));
                m.terminate(latch, Term::Ret);
            }
        }
        m.set_phi(i, vec![(start, entry), (next, back)]);
        m.terminate(exit, Term::Ret);
        m.terminate(abort, Term::Ret);
        Made {
            m,
            entry,
            head,
            latch: back,
            exit,
        }
    }

    /// An `i32` loop from a constant by a constant against `bound` (made in the entry block).
    #[allow(clippy::too_many_arguments)]
    fn int_loop(
        shape: Shape,
        limit: u32,
        init: u32,
        step: u32,
        p: u8,
        post: bool,
        bound: impl FnOnce(&mut Module, usize) -> V,
    ) -> Made {
        let n = std::cell::Cell::new(None);
        made(
            shape,
            limit,
            false,
            |m| m.int(32),
            |m, entry| {
                n.set(Some(bound(m, entry)));
                m.i32(init)
            },
            |m, head, i| {
                let k = m.i32(step);
                m.bin(head, Bin::Add, i, k)
            },
            |m, head, i, next| m.cmp(head, p, if post { next } else { i }, n.get().expect("bound")),
        )
    }

    fn konst(k: u32) -> impl FnOnce(&mut Module, usize) -> V {
        move |m, _| m.i32(k)
    }

    /// A value the program reads (anything at all).
    fn input(m: &mut Module, entry: usize) -> V {
        let i32t = m.int(32);
        let fty = m.func_ty(i32t, vec![i32t, i32t]);
        let f = m.function("dx.op.loadInput.i32", fty, Some(Attr::ReadNone), false);
        let z = m.i32(0);
        m.call(entry, f, vec![z, z])
    }

    /// The back edges the loop of [`int_loop`] takes without its guard (`None`: past 5,000).
    fn trips(init: u32, step: u32, p: u8, post: bool, bound: u32) -> Option<u32> {
        (1..=5000u32)
            .find(|&k| {
                let steps = if post { k } else { k - 1 };
                !eval_i32_cmp(p, init.wrapping_add(step.wrapping_mul(steps)), bound)
            })
            .map(|k| k - 1)
    }

    #[test]
    fn a_guard_is_left_out_only_where_the_count_never_reaches_it() {
        let preds = [
            pred::EQ,
            pred::NE,
            pred::IUGT,
            pred::IUGE,
            pred::IULT,
            pred::IULE,
            pred::SGT,
            pred::SGE,
            pred::SLT,
            pred::SLE,
        ];
        let (mut left_out, mut kept) = (0, 0);
        for shape in [Shape::Masked, Shape::Direct] {
            for init in [0u32, 1, 5, 120, 0xFFFF_FFF0, 0x7FFF_FFF0] {
                for step in [1u32, 2, 3, u32::MAX, 0xFFFF_FFFE] {
                    for p in preds {
                        for post in [false, true] {
                            for bound in [0u32, 1, 10, 127, 128, 129, 0x8000_0000] {
                                for limit in [1u32, 2, 128, 256] {
                                    let mut l = int_loop(shape, limit, init, step, p, post, konst(bound));
                                    let stripped = l.m.strip_bounded_loop_guards();
                                    let t = trips(init, step, p, post, bound);
                                    if stripped {
                                        assert!(
                                            t.is_some_and(|t| t < limit),
                                            "{init} {step} {p} {post} {bound} {limit}: {t:?}"
                                        );
                                        left_out += 1;
                                    } else {
                                        kept += 1;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        assert!(left_out > 1000 && kept > 1000, "{left_out} left out, {kept} kept");
    }

    #[test]
    fn the_latch_branches_on_the_loop_alone_once_its_guard_is_out() {
        let mut l = int_loop(Shape::Masked, 128, 0, 1, pred::IULT, true, konst(10));
        assert!(l.m.strip_bounded_loop_guards());
        let Some(Term::CondBr(c, t, f)) = l.m.blocks[l.latch].term else { panic!() };
        assert_eq!((t, f), (l.head, l.exit));
        assert!(matches!(c, V::Inst(i) if matches!(l.m.insts[i as usize].op, Op::Cmp(pred::IULT, ..))));
        assert!(l.m.loop_limit_guards.is_empty());
        assert!(!l.m.strip_bounded_loop_guards());

        let mut l = int_loop(Shape::Direct, 128, 0, 1, pred::IULT, true, konst(10));
        assert!(l.m.strip_bounded_loop_guards());
        assert!(matches!(l.m.blocks[l.latch].term, Some(Term::Br(h)) if h == l.head));
        let _ = l.entry;
    }

    #[test]
    fn a_loop_up_to_the_limit_or_past_it_keeps_its_guard() {
        // 127 back edges below a limit of 128: the count is 127 at most
        let mut l = int_loop(Shape::Masked, 128, 0, 1, pred::IULT, true, konst(128));
        assert!(l.m.strip_bounded_loop_guards());
        // 128: the guard stops the 128th
        let mut l = int_loop(Shape::Masked, 128, 0, 1, pred::IULT, true, konst(129));
        assert!(!l.m.strip_bounded_loop_guards());
        let mut l = int_loop(Shape::Direct, 128, 0, 1, pred::IULT, false, konst(200));
        assert!(!l.m.strip_bounded_loop_guards());
        // a bound the program reads
        let mut l = int_loop(Shape::Masked, 4096, 0, 1, pred::IULT, true, input);
        assert!(!l.m.strip_bounded_loop_guards());
    }

    #[test]
    fn only_a_marked_guard_counts_and_a_guard_proves_nothing() {
        let mut l = int_loop(Shape::Masked, 128, 0, 1, pred::IULT, true, konst(10));
        l.m.loop_limit_guards.clear();
        assert!(!l.m.strip_bounded_loop_guards());
        // The latch's guard alone, no exit above it.
        let mut m = Module::default();
        let [entry, head, abort] = std::array::from_fn(|_| m.new_block());
        m.terminate(entry, Term::Br(head));
        let ok = guard(&mut m, entry, head, head, 128, false);
        m.terminate(head, Term::CondBr(ok, head, abort));
        m.terminate(abort, Term::Ret);
        assert!(!m.strip_bounded_loop_guards());
        // The guard's own test as the loop's test too.
        let mut m = Module::default();
        let [entry, head, exit] = std::array::from_fn(|_| m.new_block());
        m.terminate(entry, Term::Br(head));
        let ok = guard(&mut m, entry, head, head, 128, false);
        let both = m.bin(head, Bin::And, ok, ok);
        m.terminate(head, Term::CondBr(both, head, exit));
        m.terminate(exit, Term::Ret);
        assert!(!m.strip_bounded_loop_guards());
    }

    #[test]
    fn a_loop_of_two_latches_keeps_its_guard() {
        let mut m = Module::default();
        let [entry, head, side, exit, abort] = std::array::from_fn(|_| m.new_block());
        let i32t = m.int(32);
        m.terminate(entry, Term::Br(head));
        let count = m.phi(head, i32t);
        let (z, one, two, cap) = (m.i32(0), m.i32(1), m.i32(2), m.i32(128));
        let next = m.bin(head, Bin::Add, count, one);
        let ok = m.cmp(head, pred::IULT, next, cap);
        m.mark_loop_limit_guard(ok, false);
        let few = m.cmp(head, pred::IULT, next, two);
        let both = m.bin(head, Bin::And, few, ok);
        m.terminate(head, Term::CondBr(both, head, side));
        let next2 = m.bin(side, Bin::Add, count, one);
        let ok2 = m.cmp(side, pred::IULT, next2, cap);
        m.mark_loop_limit_guard(ok2, false);
        let few2 = m.cmp(side, pred::IULT, next2, two);
        let both2 = m.bin(side, Bin::And, few2, ok2);
        m.terminate(side, Term::CondBr(both2, head, exit));
        m.set_phi(count, vec![(z, entry), (next, head), (next2, side)]);
        m.terminate(exit, Term::Ret);
        m.terminate(abort, Term::Ret);
        assert!(!m.strip_bounded_loop_guards());
    }

    /// An `f32` loop from `init` by `step` (`fadd`) while `fcmp p, i or i', bound`.
    fn float_loop(
        limit: u32,
        init: impl FnOnce(&mut Module, usize) -> V,
        step: f32,
        p: u8,
        post: bool,
        bound: f32,
    ) -> bool {
        let mut l = made(
            Shape::Masked,
            limit,
            false,
            |m| m.float(),
            init,
            |m, head, i| {
                let k = m.f32(step.to_bits());
                m.bin(head, Bin::Add, i, k)
            },
            |m, head, i, next| {
                let b = m.f32(bound.to_bits());
                m.cmp(head, p, if post { next } else { i }, b)
            },
        );
        l.m.strip_bounded_loop_guards()
    }

    fn fk(x: f32) -> impl FnOnce(&mut Module, usize) -> V {
        move |m, _| m.f32(x.to_bits())
    }

    /// The back edges of [`float_loop`] without its guard, in IEEE arithmetic.
    fn float_trips(init: f32, step: f32, p: u8, post: bool, bound: f32) -> Option<u32> {
        let mut cur = init;
        for k in 1..=5000u32 {
            let next = cur + step;
            let v = if post { next } else { cur };
            let holds = if v.is_nan() || bound.is_nan() {
                matches!(p, pred::UNO | pred::UEQ | pred::UGT | pred::UGE | pred::ULT | pred::ULE | pred::UNE | pred::TRUE)
            } else {
                eval_f32_cmp_finite(p, v, bound)
            };
            if !holds {
                return Some(k - 1);
            }
            cur = next;
        }
        None
    }

    #[test]
    fn a_float_count_loses_its_guard_only_where_every_value_is_exact() {
        let cases = [0.0f32, 1.0, -1.0, 0.25, 0.1, 100.0, 1e-40, 3e38, f32::INFINITY, f32::NAN];
        let (mut left_out, mut kept) = (0, 0);
        for p in [pred::OLT, pred::OLE, pred::OGT, pred::ULT, pred::UNE, pred::OEQ, pred::ONE, pred::ORD] {
            for &init in &cases {
                for &step in &cases {
                    for &bound in &cases {
                        for post in [false, true] {
                            let stripped = float_loop(128, fk(init), step, p, post, bound);
                            if stripped {
                                let t = float_trips(init, step, p, post, bound);
                                assert!(t.is_some_and(|t| t < 128), "{init} {step} {p} {post} {bound}: {t:?}");
                                left_out += 1;
                            } else {
                                kept += 1;
                            }
                        }
                    }
                }
            }
        }
        assert!(left_out > 50 && kept > 1000, "{left_out} left out, {kept} kept");
        // 0, 0.25, ... while below 4: 15 back edges.
        assert!(float_loop(128, fk(0.0), 0.25, pred::OLT, true, 4.0));
        // A start the program reads may be a NaN or an infinity.
        let read = |m: &mut Module, entry: usize| {
            let x = input(m, entry);
            let f32t = m.float();
            m.cast(entry, Cast::Bitcast, x, f32t)
        };
        assert!(!float_loop(128, read, 0.25, pred::OLT, true, 4.0));
        assert!(!float_loop(128, fk(f32::NAN), 0.25, pred::ULT, true, 4.0));
        assert!(!float_loop(128, fk(0.0), 0.25, pred::OLT, true, f32::INFINITY));
        // A denormal step, or values a host that flushes denormals sees as 0.
        assert!(!float_loop(128, fk(0.0), 1e-40, pred::OLT, true, 1e-38));
        let tiny = f32::MIN_POSITIVE;
        assert!(float_loop(128, fk(-2.0 * tiny), tiny, pred::OLT, true, 2.0 * tiny));
        assert!(!float_loop(128, fk(-1.5 * tiny), tiny, pred::OLT, true, 2.0 * tiny));
        // A step that rounds.
        assert!(!float_loop(128, fk(0.0), 0.1, pred::OLT, true, 1.0));
        // Exact steps too fine for the span of the values (1 by its last bit): kept, a driver
        // may sum them in another order under fast math.
        assert!(!float_loop(128, fk(1.0), f32::EPSILON, pred::OLT, true, 1.0 + 8.0 * f32::EPSILON));
        // Past the limit.
        assert!(!float_loop(128, fk(0.0), 1.0, pred::OLT, true, 200.0));
    }

    #[test]
    fn a_float_count_in_an_integer_register_counts_too() {
        let mut l = made(
            Shape::Masked,
            128,
            false,
            |m| m.int(32),
            |m, _| m.i32(0.0f32.to_bits()),
            |m, head, i| {
                let f32t = m.float();
                let i32t = m.int(32);
                let f = m.cast(head, Cast::Bitcast, i, f32t);
                let k = m.f32(0.5f32.to_bits());
                let s = m.bin(head, Bin::Add, f, k);
                m.cast(head, Cast::Bitcast, s, i32t)
            },
            |m, head, _, next| {
                // (the float sum, post-step)
                let V::Inst(n) = next else { panic!() };
                let Op::Cast(Cast::Bitcast, s) = m.insts[n as usize].op else { panic!() };
                let b = m.f32(8.0f32.to_bits());
                m.cmp(head, pred::OLT, s, b)
            },
        );
        assert!(l.m.strip_bounded_loop_guards());
    }

    #[test]
    fn a_waterfall_loses_its_guard_outside_pixel_programs() {
        let waterfall = |limit: u32, pixel: bool, shape: Shape| {
            let x = std::cell::Cell::new(None);
            let mut l = made(
                shape,
                limit,
                pixel,
                |m| m.int(32),
                |m, entry| {
                    x.set(Some(input(m, entry)));
                    m.i32(0)
                },
                |m, head, i| {
                    let one = m.i32(1);
                    m.bin(head, Bin::Add, i, one)
                },
                |m, head, _, _| {
                    let i32t = m.int(32);
                    let fty = m.func_ty(i32t, vec![i32t, i32t]);
                    let f = m.function("dx.op.waveReadLaneFirst.i32", fty, Some(Attr::NoUnwind), false);
                    let op = m.i32(118);
                    let x = x.get().expect("x");
                    let first = m.call(head, f, vec![op, x]);
                    m.cmp(head, pred::NE, first, x)
                },
            );
            l.m.strip_bounded_loop_guards()
        };
        assert!(waterfall(256, false, Shape::Masked));
        assert!(waterfall(4096, false, Shape::Direct));
        assert!(waterfall(128, false, Shape::Masked));
        assert!(!waterfall(127, false, Shape::Masked));
        assert!(!waterfall(256, true, Shape::Masked));
    }

    #[test]
    fn a_bound_through_wave_any_keeps_its_guard() {
        let mut l = made(
            Shape::Masked,
            128,
            false,
            |m| m.int(32),
            |m, _| m.i32(0),
            |m, head, i| {
                let one = m.i32(1);
                m.bin(head, Bin::Add, i, one)
            },
            |m, head, _, next| {
                let ten = m.i32(10);
                let c = m.cmp(head, pred::IULT, next, ten);
                let (i1, i32t) = (m.int(1), m.int(32));
                let fty = m.func_ty(i1, vec![i32t, i1]);
                let f = m.function("dx.op.waveAnyTrue", fty, Some(Attr::NoUnwind), false);
                let op = m.i32(113);
                m.call(head, f, vec![op, c])
            },
        );
        assert!(!l.m.strip_bounded_loop_guards());
    }

    #[test]
    fn bounds_of_known_range_count() {
        let umin = |k: u32| {
            move |m: &mut Module, entry: usize| {
                let x = input(m, entry);
                let i32t = m.int(32);
                let fty = m.func_ty(i32t, vec![i32t, i32t, i32t]);
                let f = m.function("dx.op.binary.i32", fty, Some(Attr::ReadNone), false);
                let (op, k) = (m.i32(40), m.i32(k));
                m.call(entry, f, vec![op, x, k])
            }
        };
        let mut l = int_loop(Shape::Masked, 128, 0, 1, pred::IULT, true, umin(16));
        assert!(l.m.strip_bounded_loop_guards());
        let mut l = int_loop(Shape::Direct, 128, 0, 1, pred::IULE, false, umin(126));
        assert!(l.m.strip_bounded_loop_guards());
        let mut l = int_loop(Shape::Masked, 128, 0, 1, pred::IULE, false, umin(127));
        assert!(!l.m.strip_bounded_loop_guards());
        let mut l = int_loop(Shape::Masked, 128, 0, 1, pred::IULT, true, umin(200));
        assert!(!l.m.strip_bounded_loop_guards());
        let masked = |k: u32| {
            move |m: &mut Module, entry: usize| {
                let x = input(m, entry);
                let k = m.i32(k);
                m.bin(entry, Bin::And, x, k)
            }
        };
        let mut l = int_loop(Shape::Masked, 128, 0, 1, pred::SLT, true, masked(63));
        assert!(l.m.strip_bounded_loop_guards());
        let mut l = int_loop(Shape::Masked, 128, 0, 1, pred::SLT, true, masked(0x8000_00FF));
        assert!(!l.m.strip_bounded_loop_guards());
    }

    /// A count down from `start` (made in the entry block) by `step` while `p` against 0.
    fn countdown(limit: u32, step: u32, p: u8, post: bool, start: impl FnOnce(&mut Module, usize) -> V) -> bool {
        let mut l = made(
            Shape::Masked,
            limit,
            false,
            |m| m.int(32),
            start,
            |m, head, i| {
                let k = m.i32(step);
                m.bin(head, Bin::Sub, i, k)
            },
            |m, head, i, next| {
                let z = m.i32(0);
                m.cmp(head, p, if post { next } else { i }, z)
            },
        );
        l.m.strip_bounded_loop_guards()
    }

    #[test]
    fn a_count_down_from_a_value_of_known_range_counts() {
        let masked = |k: u32| {
            move |m: &mut Module, entry: usize| {
                let x = input(m, entry);
                let k = m.i32(k);
                m.bin(entry, Bin::And, x, k)
            }
        };
        assert!(countdown(128, 1, pred::SGT, false, masked(15)));
        assert!(countdown(128, 1, pred::SGE, true, masked(127)));
        assert!(!countdown(128, 1, pred::SGE, false, masked(127)));
        assert!(countdown(128, 2, pred::SGT, true, masked(255)));
        assert!(!countdown(128, 1, pred::SGT, false, input));
        // != 0 needs a start of at least 1 (0 - 1 wraps)
        assert!(!countdown(128, 1, pred::NE, false, masked(15)));
    }

    /// A loop over a mask `m` (from what the program reads) while `m != 0`.
    fn drain(limit: u32, post: bool, update: impl FnOnce(&mut Module, usize, V) -> V) -> bool {
        let mut l = made(
            Shape::Masked,
            limit,
            false,
            |m| m.int(32),
            input,
            update,
            |m, head, i, next| {
                let z = m.i32(0);
                m.cmp(head, pred::NE, if post { next } else { i }, z)
            },
        );
        l.m.strip_bounded_loop_guards()
    }

    #[test]
    fn a_mask_that_drains_or_a_halving_count_ends_within_32() {
        let clear_lowest = |m: &mut Module, head: usize, i: V| {
            let one = m.i32(1);
            let less = m.bin(head, Bin::Sub, i, one);
            m.bin(head, Bin::And, i, less)
        };
        assert!(drain(128, false, clear_lowest));
        assert!(!drain(32, false, clear_lowest));
        assert!(drain(32, true, clear_lowest));
        let shift = |m: &mut Module, head: usize, i: V| {
            let four = m.i32(4);
            m.bin(head, Bin::LShr, i, four)
        };
        assert!(drain(9, false, shift));
        assert!(!drain(8, false, shift));
        let first_bit = |m: &mut Module, head: usize, i: V| {
            let i32t = m.int(32);
            let fty = m.func_ty(i32t, vec![i32t, i32t]);
            let f = m.function("dx.op.unaryBits.i32", fty, Some(Attr::ReadNone), false);
            let op = m.i32(32);
            let low = m.call(head, f, vec![op, i]);
            let one = m.i32(1);
            let bit = m.bin(head, Bin::Shl, one, low);
            let all = m.i32(u32::MAX);
            let keep = m.bin(head, Bin::Xor, bit, all);
            m.bin(head, Bin::And, i, keep)
        };
        assert!(drain(33, false, first_bit));
        // n - (n >> 1) while n >u 1
        let halving = |limit: u32, post: bool| {
            let mut l = made(
                Shape::Masked,
                limit,
                false,
                |m| m.int(32),
                input,
                |m, head, i| {
                    let one = m.i32(1);
                    let half = m.bin(head, Bin::LShr, i, one);
                    m.bin(head, Bin::Sub, i, half)
                },
                |m, head, i, next| {
                    let one = m.i32(1);
                    m.cmp(head, pred::IUGT, if post { next } else { i }, one)
                },
            );
            l.m.strip_bounded_loop_guards()
        };
        assert!(halving(33, false));
        assert!(!halving(32, false));
        assert!(halving(32, true));
        // a drain the loop does not test
        let mut l = made(
            Shape::Masked,
            128,
            false,
            |m| m.int(32),
            input,
            clear_lowest,
            |m, head, i, _| {
                let z = m.i32(0);
                m.cmp(head, pred::EQ, i, z)
            },
        );
        assert!(!l.m.strip_bounded_loop_guards());
    }

    #[test]
    fn the_grid_of_float_values_is_checked() {
        assert!(on_one_grid(&[0.0, 0.25, 4.0, 3.75]));
        assert!(on_one_grid(&[]));
        assert!(!on_one_grid(&[1.0, f32::EPSILON]));
        assert!(on_one_grid(&[f32::MIN_POSITIVE, f32::MIN_POSITIVE * 4.0]));
        assert!(!on_one_grid(&[1e-40]));
        assert_eq!(low_bit_exp(1.0), Some(0));
        assert_eq!(low_bit_exp(0.75), Some(-2));
        assert_eq!(low_bit_exp(-6.0), Some(1));
        assert_eq!(low_bit_exp(0.0), None);
    }
}
