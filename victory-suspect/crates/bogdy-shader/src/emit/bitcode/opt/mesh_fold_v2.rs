//! `SUSPECT_MESH_FOLD`, second part: after [`Module::fold_mesh_wave32`], the reads every round of
//! the loop makes at an address the same in every lane and made before the loop go to the
//! loop's preheader, made once instead of once a round. Ported code: see NOTICE.md.
//!
//! A read moves only from a block every round runs (one that every path from the loop's header
//! to its latch takes, outside any inner loop): it ran in each round, so the program made it
//! anyway (a heap handle made outside a guard cannot name a slot the program never named), and
//! the preheader runs only when a round does. Its operands are values made before the loop that
//! do not depend on the lane, or operations without an effect on such values in those blocks
//! (moved with it): no store stands anywhere in a folded program, so the read gives what it
//! gave in every round, and `waveReadLaneFirst` of such a value gives that value. At most 24
//! dwords move, so that the values kept across the loop stay few.

use std::collections::{HashMap, HashSet};

use super::super::{Module, Op, Term, TypeDef, V, for_each_operand, successors};
use super::{Effect, Tree};

/// The reads that can move: buffer and constant reads, handles, the first lane's value.
const STEADY_READS: [&str; 7] = [
    "rawBufferLoad",
    "bufferLoad",
    "cbufferLoadLegacy",
    "createHandleFromHeap",
    "createHandleFromBinding",
    "annotateHandle",
    "waveReadLaneFirst",
];

/// At most this many dwords of moved values are kept across the loop.
const MAX_UNIFORM_SCALARS: usize = 24;

/// One move: the operations a read needs (in program order) and the read, each with its block.
type Hoist = Vec<(usize, u32)>;

impl Module {
    /// Moves into `preheader` each read that every round of the folded loop (`header` to
    /// `latch`) makes at an address made before the loop and the same in every lane (module
    /// doc). Returns how many reads moved.
    pub(crate) fn hoist_folded_mesh_reads(
        &mut self,
        preheader: usize,
        header: usize,
        latch: usize,
    ) -> usize {
        if latch >= self.blocks.len() || latch == preheader {
            return 0;
        }
        let Some(chain) = self.always_run_blocks(header, Some(latch)) else {
            return 0;
        };
        let scalar_width = |m: &Self, id: u32| -> usize {
            match m.types.get(m.insts[id as usize].ty.0 as usize) {
                Some(TypeDef::Struct(_, fields)) => fields.len().clamp(1, 4),
                Some(TypeDef::Int(64)) | Some(TypeDef::Double) => 2,
                _ => 1,
            }
        };
        let tree = self.dominator_tree();
        let dominates = |a: usize, b: usize| Module::dominates(&tree.idom, a, b);
        // Uses of each value in the blocks the preheader does not dominate (the loop and after).
        let mut loop_uses = vec![0u32; self.insts.len()];
        for (bb, blk) in self.blocks.iter().enumerate() {
            if dominates(bb, preheader) {
                continue;
            }
            for &id in blk.phis.iter().chain(&blk.body) {
                for_each_operand(&self.insts[id as usize].op, |v| {
                    if let V::Inst(u) = v {
                        loop_uses[u as usize] = loop_uses[u as usize].saturating_add(1);
                    }
                });
            }
            if let Some(Term::CondBr(V::Inst(u), _, _)) = blk.term {
                loop_uses[u as usize] = loop_uses[u as usize].saturating_add(1);
            }
        }
        // Values made before the loop that do not depend on the lane: everything of the
        // blocks that dominate the preheader (the prologue, whose joins are of branches the
        // same in every lane) but the lane and what is made of it.
        let mut steady = HashSet::new();
        for &b in &tree.order {
            if !dominates(b, preheader) {
                continue;
            }
            for &p in &self.blocks[b].phis {
                steady.insert(p);
            }
            for &i in &self.blocks[b].body {
                if !self.lane_dependent_call(i) && self.operands_within(i, &steady) {
                    steady.insert(i);
                }
            }
        }
        let effects = self.effects();
        let mut arithmetic: HashMap<u32, (usize, usize)> = HashMap::new();
        let mut hoists: Vec<(Hoist, usize)> = Vec::new();
        let mut rank = 0usize;
        for &b in &chain {
            for &i in &self.blocks[b].body {
                rank += 1;
                let mut invariant = true;
                for_each_operand(&self.insts[i as usize].op, |v| {
                    if let V::Inst(d) = v
                        && !steady.contains(&d)
                        && !arithmetic.contains_key(&d)
                    {
                        invariant = false;
                    }
                });
                if !invariant {
                    continue;
                }
                if self.call_named(i, &STEADY_READS) {
                    let mut needed = Vec::new();
                    self.gather_arithmetic(i, &arithmetic, &mut needed);
                    needed.sort_unstable();
                    let mut hoist: Hoist = needed.into_iter().map(|(_, bb, d)| (bb, d)).collect();
                    hoist.push((b, i));
                    // The read's dwords, and those of each moved operation still read in the
                    // loop by more than this move.
                    let mut internal_uses: HashMap<u32, u32> = HashMap::new();
                    for &(_, d) in &hoist {
                        for_each_operand(&self.insts[d as usize].op, |v| {
                            if let V::Inst(u) = v {
                                *internal_uses.entry(u).or_insert(0) += 1;
                            }
                        });
                    }
                    let mut scalar_cost = 0usize;
                    for &(_, d) in &hoist {
                        let iu = internal_uses.get(&d).copied().unwrap_or(0);
                        if d == i || loop_uses[d as usize] > iu {
                            scalar_cost += scalar_width(self, d);
                        }
                        arithmetic.remove(&d);
                        steady.insert(d);
                    }
                    hoists.push((hoist, scalar_cost));
                } else if self.class(&effects, i) == Effect::Pure && !self.lane_dependent_call(i) {
                    arithmetic.insert(i, (rank, b));
                }
            }
        }
        let mut budget_used = 0usize;
        let mut moved = 0usize;
        for (hoist, cost) in hoists {
            if budget_used + cost > MAX_UNIFORM_SCALARS {
                break;
            }
            for (b, i) in hoist {
                self.blocks[b].body.retain(|&x| x != i);
                self.blocks[preheader].body.push(i);
            }
            budget_used += cost;
            moved += 1;
        }
        moved
    }

    /// The blocks every path from `from` to `until` (or to the end) takes, in order, but those
    /// inside a cycle that avoids `until`. `None` when the post-dominators do not lead there.
    fn always_run_blocks(&self, from: usize, until: Option<usize>) -> Option<Vec<usize>> {
        let tree = self.dominator_tree();
        let pd = post_dominators(self, &tree);
        let mut blocks = Vec::new();
        let mut b = from;
        loop {
            b = *pd.get(b)?;
            if Some(b) == until || b == self.blocks.len() {
                return Some(blocks);
            }
            if b > self.blocks.len() || blocks.len() >= self.blocks.len() {
                return None;
            }
            if !self.cycles_back(b, until) {
                blocks.push(b);
            }
        }
    }

    /// Whether a path from `from` comes back to it without passing `avoid`.
    fn cycles_back(&self, from: usize, avoid: Option<usize>) -> bool {
        let mut seen = vec![false; self.blocks.len()];
        let mut work: Vec<usize> = successors(self.blocks[from].term).to_vec();
        while let Some(b) = work.pop() {
            if b == from {
                return true;
            }
            if Some(b) == avoid || std::mem::replace(&mut seen[b], true) {
                continue;
            }
            work.extend(successors(self.blocks[b].term).iter().copied());
        }
        false
    }

    /// The operations of `arithmetic` that `i` reads, directly or through others of them.
    fn gather_arithmetic(
        &self,
        i: u32,
        arithmetic: &HashMap<u32, (usize, usize)>,
        into: &mut Vec<(usize, usize, u32)>,
    ) {
        let mut needed = Vec::new();
        for_each_operand(&self.insts[i as usize].op, |v| {
            if let V::Inst(d) = v
                && let Some(&(rank, b)) = arithmetic.get(&d)
            {
                needed.push((rank, b, d));
            }
        });
        for (rank, b, d) in needed {
            if into.iter().any(|&(_, _, x)| x == d) {
                continue;
            }
            into.push((rank, b, d));
            self.gather_arithmetic(d, arithmetic, into);
        }
    }

    fn operands_within(&self, i: u32, defined: &HashSet<u32>) -> bool {
        let mut within = true;
        for_each_operand(&self.insts[i as usize].op, |v| {
            if let V::Inst(d) = v
                && !defined.contains(&d)
            {
                within = false;
            }
        });
        within
    }

    fn call_named(&self, i: u32, prefixes: &[&str]) -> bool {
        let Op::Call(f, _) = &self.insts[i as usize].op else {
            return false;
        };
        let name = self.funcs[*f as usize].name.as_str();
        let short = name.strip_prefix("dx.op.").unwrap_or(name);
        prefixes.iter().any(|p| short.starts_with(p))
    }

    /// A join, or a call whose result may differ between lanes (the lane's index, a wave or
    /// quad operation other than the first lane's value).
    fn lane_dependent_call(&self, i: u32) -> bool {
        matches!(self.insts[i as usize].op, Op::Phi(_))
            || self.call_named(i, &["wave", "quad", "threadId", "flattenedThreadId"])
                && !self.call_named(i, &["waveReadLaneFirst"])
    }
}

/// Per block, its immediate post-dominator; `blocks.len()` stands for the end (after every
/// return), `usize::MAX` for a block no path from the entry reaches.
fn post_dominators(m: &Module, tree: &Tree) -> Vec<usize> {
    let exit = m.blocks.len();
    let mut reverse = tree.preds.clone();
    reverse.push(Vec::new());
    for &b in &tree.order {
        if successors(m.blocks[b].term).is_empty() {
            reverse[exit].push(b);
        }
    }
    let mut seen = vec![false; exit + 1];
    let mut order = reverse_postorder(&reverse, exit, &mut seen);
    // Blocks that reach no return (an endless loop) hang off the end too.
    reverse[exit].extend(tree.order.iter().copied().filter(|&b| !seen[b]));
    if order.len() <= tree.order.len() {
        seen.fill(false);
        order = reverse_postorder(&reverse, exit, &mut seen);
    }
    let mut preds: Vec<Vec<_>> = m
        .blocks
        .iter()
        .map(|b| successors(b.term).iter().copied().collect())
        .collect();
    preds.push(Vec::new());
    for &b in &reverse[exit] {
        preds[b].push(exit);
    }
    immediate_dominators(&order, &preds)
}

fn reverse_postorder(succ: &[Vec<usize>], root: usize, seen: &mut [bool]) -> Vec<usize> {
    let mut stack = vec![(root, 0)];
    let mut order = Vec::new();
    seen[root] = true;
    while let Some((b, next)) = stack.last_mut() {
        if let Some(&s) = succ[*b].get(*next) {
            *next += 1;
            if !std::mem::replace(&mut seen[s], true) {
                stack.push((s, 0));
            }
        } else {
            order.push(*b);
            stack.pop();
        }
    }
    order.reverse();
    order
}

fn immediate_dominators(order: &[usize], preds: &[Vec<usize>]) -> Vec<usize> {
    let mut number = vec![usize::MAX; preds.len()];
    for (rank, &b) in order.iter().enumerate() {
        number[b] = rank;
    }
    let mut idom = vec![usize::MAX; preds.len()];
    idom[order[0]] = order[0];
    loop {
        let mut changed = false;
        for &b in &order[1..] {
            let mut predecessors = preds[b].iter().copied().filter(|&p| idom[p] != usize::MAX);
            let Some(mut common) = predecessors.next() else {
                continue;
            };
            for mut other in predecessors {
                while common != other {
                    if number[common] > number[other] {
                        common = idom[common];
                    } else {
                        other = idom[other];
                    }
                }
            }
            changed |= std::mem::replace(&mut idom[b], common) != common;
        }
        if !changed {
            return idom;
        }
    }
}
