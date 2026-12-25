//! A value made in the block that dominates all its uses, not above it (`SUSPECT_SHADER_SINK_LCA`,
//! off by default: [`crate::emit::passes101::sink_lca`]). Ported code: see NOTICE.md.
//!
//! The lowering makes a value where the console instruction was, often well above the branch
//! whose one side reads it, so every lane makes it and keeps it alive across the other side.
//! Here a pure value moves down the dominator tree to the deepest block that still dominates
//! every use (phi operands count as uses at the end of their predecessor, branch conditions at
//! the end of their block), never into a loop it was not already in.
//!
//! Exact: only operations without effects whose result depends on their operands alone move
//! (integer arithmetic but division, casts, compares, selects, integer min/max, bit counts,
//! float tests and unary maths but derivatives, constant buffer reads at a constant row); the
//! block it moves to is dominated by the one it leaves, so along every path its operands were
//! made before it and, as no path from the old block to the new one passes the old block again
//! or a loop header above it, they hold the same values there. Float arithmetic moves only with
//! one operand a constant (as the integer multiply), so the pass never makes two values live
//! where one was.

use super::*;

impl Module {
    /// Moves pure values down to the deepest block that dominates their uses; whether any moved.
    pub(super) fn sink_to_lca(&mut self) -> bool {
        if self.blocks.len() < 2 || self.insts.is_empty() {
            return false;
        }
        let tree = self.dominator_tree();
        if tree.order.len() < 2 {
            return false;
        }
        let n_blocks = self.blocks.len();
        // Per block, the headers of the natural loops it is in (sorted).
        let mut block_loops: Vec<Vec<usize>> = vec![Vec::new(); n_blocks];
        let mut stack = Vec::new();
        let mut visited = vec![false; n_blocks];
        for &b in &tree.order {
            for &s in successors(self.blocks[b].term).iter() {
                if !Self::dominates(&tree.idom, s, b) {
                    continue;
                }
                visited.fill(false);
                visited[s] = true;
                block_loops[s].push(s);
                if b != s {
                    visited[b] = true;
                    block_loops[b].push(s);
                    stack.push(b);
                    while let Some(cur) = stack.pop() {
                        for &p in &tree.preds[cur] {
                            if !visited[p] {
                                visited[p] = true;
                                block_loops[p].push(s);
                                stack.push(p);
                            }
                        }
                    }
                }
            }
        }
        for l in &mut block_loops {
            l.sort_unstable();
            l.dedup();
        }
        let moved = self.sink_to_lca_pass(&tree, &block_loops);
        if moved {
            // What moved may let what it read move after it.
            self.sink_to_lca_pass(&tree, &block_loops);
        }
        moved
    }

    fn sink_to_lca_pass(&mut self, tree: &Tree, block_loops: &[Vec<usize>]) -> bool {
        let reached = |b: usize| b == 0 || tree.idom[b] != usize::MAX;
        let n_insts = self.insts.len();
        let n_blocks = self.blocks.len();
        // Per value: (user, block of the use); a phi's or a branch's use has no user.
        let mut use_sites: Vec<Vec<(u32, usize)>> = vec![Vec::new(); n_insts];
        for &b in &tree.order {
            for &id in &self.blocks[b].phis {
                if let Op::Phi(ref inc) = self.insts[id as usize].op {
                    for &(v, pred_b) in inc {
                        if let V::Inst(op_id) = v
                            && (op_id as usize) < n_insts
                        {
                            use_sites[op_id as usize].push((u32::MAX, pred_b));
                        }
                    }
                }
            }
            for &id in &self.blocks[b].body {
                for_each_operand(&self.insts[id as usize].op, |v| {
                    if let V::Inst(op_id) = v
                        && (op_id as usize) < n_insts
                    {
                        use_sites[op_id as usize].push((id, b));
                    }
                });
            }
            if let Some(Term::CondBr(V::Inst(c_id), _, _)) = self.blocks[b].term
                && (c_id as usize) < n_insts
            {
                use_sites[c_id as usize].push((u32::MAX, b));
            }
        }

        let mut moved = vec![false; n_insts];
        let mut prepend: Vec<Vec<u32>> = vec![Vec::new(); n_blocks];
        let mut any_moved = false;
        // Users before what they read: blocks in reverse of the layout order (dominators come
        // first in it), each block's body from its end.
        for &b in tree.order.iter().rev() {
            for &id in self.blocks[b].body.iter().rev() {
                if !self.is_lca_sinkable_op(id) {
                    continue;
                }
                let sites = &use_sites[id as usize];
                let Some(&(_, first)) = sites.first() else { continue };
                if first >= n_blocks || !reached(first) {
                    continue;
                }
                let mut lca = first;
                let mut valid = true;
                for &(_, ub) in &sites[1..] {
                    if ub >= n_blocks || !reached(ub) {
                        valid = false;
                        break;
                    }
                    lca = tree.common(lca, ub);
                }
                if !valid || lca == b || !Self::dominates(&tree.idom, b, lca) {
                    continue;
                }
                // Never into a loop the value was not in.
                if !block_loops[lca].iter().all(|h| block_loops[b].binary_search(h).is_ok()) {
                    continue;
                }
                moved[id as usize] = true;
                prepend[lca].push(id);
                any_moved = true;
                // What it reads is now read in `lca`.
                for_each_operand(&self.insts[id as usize].op, |v| {
                    if let V::Inst(op_id) = v
                        && (op_id as usize) < n_insts
                    {
                        for (user, ub) in &mut use_sites[op_id as usize] {
                            if *user == id {
                                *ub = lca;
                            }
                        }
                    }
                });
            }
        }
        if !any_moved {
            return false;
        }
        for &b in &tree.order {
            if self.blocks[b].body.iter().any(|&id| moved[id as usize]) {
                self.blocks[b].body.retain(|&id| !moved[id as usize]);
            }
            if !prepend[b].is_empty() {
                // Pushed users first: what they read goes before them.
                prepend[b].reverse();
                let mut body = Vec::with_capacity(prepend[b].len() + self.blocks[b].body.len());
                body.extend_from_slice(&prepend[b]);
                body.extend_from_slice(&self.blocks[b].body);
                self.blocks[b].body = body;
            }
        }
        true
    }

    /// Whether `id` may move: no effect, a result that depends on its operands alone, and at
    /// most one instruction operand for float arithmetic and integer multiplies.
    fn is_lca_sinkable_op(&self, id: u32) -> bool {
        let inst = &self.insts[id as usize];
        if matches!(self.types[inst.ty.0 as usize], TypeDef::Void) {
            return false;
        }
        let inst_operand = |v: &V| matches!(v, V::Inst(_));
        let constant_row_cbuffer = |f: u32, args: &[V]| {
            self.funcs
                .get(f as usize)
                .is_some_and(|func| func.name.starts_with("dx.op.cbufferLoadLegacy."))
                && args.get(2).is_some_and(|&row| self.int_k(row).is_some())
        };
        match &inst.op {
            Op::Bin(
                Bin::Add | Bin::Sub | Bin::Shl | Bin::LShr | Bin::AShr | Bin::And | Bin::Or | Bin::Xor,
                a,
                b,
            ) => self.int_bits(inst.ty).is_some() || !inst_operand(a) || !inst_operand(b),
            Op::Bin(Bin::Mul, a, b) => !inst_operand(a) || !inst_operand(b),
            // A float division (an integer one may divide by zero).
            Op::Bin(Bin::SDiv, a, b) => {
                self.int_bits(inst.ty).is_none() && (!inst_operand(a) || !inst_operand(b))
            }
            Op::Bin(..) => false,
            Op::Cast(_, _) => true,
            Op::Cmp(_, a, b) => {
                self.int_bits(self.type_of(*a)).is_some() || !inst_operand(a) || !inst_operand(b)
            }
            Op::Select(_, t, f) => {
                self.int_bits(inst.ty).is_some() || (!inst_operand(t) && !inst_operand(f))
            }
            Op::Extract(V::Inst(sid), _) => matches!(
                self.insts.get(*sid as usize).map(|i| &i.op),
                Some(Op::Call(f, args)) if constant_row_cbuffer(*f, args)
            ),
            Op::Call(f, args) => {
                let name = self.funcs[*f as usize].name.as_str();
                let short = name.strip_prefix("dx.op.").unwrap_or(name);
                if matches!(
                    short,
                    "createHandle" | "createHandleFromBinding" | "createHandleFromHeap" | "annotateHandle"
                ) {
                    return false;
                }
                if short.starts_with("cbufferLoadLegacy.") {
                    return constant_row_cbuffer(*f, args);
                }
                if short == "binary.i32" {
                    // IMax, IMin, UMax, UMin.
                    return args.len() == 3
                        && self.int_k(args[0]).is_some_and(|(_, op)| matches!(op, 37..=40));
                }
                if short.starts_with("unaryBits.")
                    || short.starts_with("isSpecialFloat.")
                    || matches!(short, "legacyF16ToF32" | "legacyF32ToF16")
                {
                    return true;
                }
                if short.starts_with("unary.") {
                    // Not the quad derivatives (coarse and fine, x and y: 83 to 86).
                    return args.first().is_some_and(|&a| {
                        self.int_k(a).is_some_and(|(_, op)| !matches!(op, 83..=86))
                    });
                }
                false
            }
            _ => false,
        }
    }
}
