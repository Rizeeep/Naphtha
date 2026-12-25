//! `SUSPECT_MESH_FOLD` (`emit::passes101::mesh_fold`): on a host of 32-lane waves, a mesh program
//! of `32 * passes` threads (64, 96 or 128) whose lanes never meet runs as one wave of 32 that
//! loops: round `k` runs thread `lane + 32 * k` of the group, as host wave `k` ran it. Ported
//! code: see NOTICE.md.
//!
//! [`Module::fold_mesh_wave32`] checks everything before it changes anything, and leaves the
//! program as it was when one check fails:
//!
//! - no group memory nor any global without a value (no `lds`, no external variable);
//! - no store, atomic, barrier or discard, no buffer or texture store, and no other call with an
//!   effect than the mesh outputs (`setMeshOutputCounts`, `emitIndices`, `storeVertexOutput`,
//!   `storePrimitiveOutput`);
//! - no quad operation and no wave operation but `waveReadLaneFirst`, and that one only of a
//!   value the same in every lane (see `varying` below): its result is then that value, in
//!   whatever lanes run it;
//! - no `threadId` (it depends on the group's size) and only the x of `threadIdInGroup`;
//! - one `setMeshOutputCounts`, whose counts depend on no thread, made on every path from the
//!   point where the lanes part (the prologue's end, below) and before any output;
//! - a return reached, and the thread's index read.
//!
//! The prologue: the blocks from the entry up to the first one that branches on a value made of
//! the thread's index, writes an output, makes the count call or returns (that block, the cut,
//! one block, which every path takes). It runs once, before the loop, for the whole wave: every
//! value in it is the same in every thread of the group (made of constants, the group's id,
//! reads at such addresses and joins of branches on such values), so the one run gives each
//! lane what its own run gave. The values of the cut made of the thread's index go into the
//! loop. The counts' values made after the cut are moved to the cut: each is an operation
//! without an effect or a join (not a read), on every path from the cut, so it runs once
//! with the same operands as in each thread. The call then comes once, in the cut, before every
//! output: DXIL's one call, dominating every write.
//!
//! The rest is each thread's own code, as it was, inside the loop: the thread's index is
//! `lane + 32 * round`, a return goes to the round's end, and the loop runs `passes` rounds.
//! When every output a thread writes is at its own index (`flat`, as the lowering makes them),
//! the loop runs only the rounds that hold a thread below the larger count,
//! `(min(max(v, p), 32 * passes) + 31) / 32`: a thread at or past both counts writes only
//! outside them, and writes past the counts are undefined on the host and drawn by none; with
//! counts of 0 (a culled meshlet) the loop does not run. Two threads that write the same slot
//! race in the program; the rounds give the outcome of one order of the waves, which the
//! program allows.

use std::collections::{HashMap, HashSet, VecDeque};

use super::super::{
    Attr, Bin, Module, Op, Term, Ty, V, for_each_operand, map_operands, pred, successors,
};
use super::Effect;

impl Module {
    /// Folds a `32 * passes`-thread mesh program (`passes` in `2..=4`) into one 32-lane wave
    /// that loops (module doc). `Some((preheader, header, latch))` of the loop when the module
    /// was changed; `None` leaves it untouched.
    pub(crate) fn fold_mesh_wave32(
        &mut self,
        passes: u32,
        i32t: Ty,
    ) -> Option<(usize, usize, usize)> {
        if !(2..=4).contains(&passes) || self.blocks.is_empty() {
            return None;
        }
        if self.globals.iter().any(|g| g.init.is_none()) {
            return None;
        }
        if !self.blocks[0].phis.is_empty() {
            return None;
        }
        let old_n = self.blocks.len();
        let reached = self.reached();
        for b in (0..old_n).filter(|&b| reached[b]) {
            if successors(self.blocks[b].term).contains(&0) {
                return None;
            }
        }

        let effects = self.effects();
        let mut counts_info: Option<(usize, u32, V, V)> = None;
        let mut tid_insts: HashSet<u32> = HashSet::new();
        let mut mesh_write_insts: HashSet<u32> = HashSet::new();
        let mut mesh_write_indices: Vec<V> = Vec::new();
        let mut wave_insts: HashSet<u32> = HashSet::new();
        let mut owner = vec![usize::MAX; self.insts.len()];
        let mut ret_count = 0usize;

        for b in (0..old_n).filter(|&b| reached[b]) {
            if matches!(self.blocks[b].term, Some(Term::Ret)) {
                ret_count += 1;
            }
            for &i in self.blocks[b].phis.iter().chain(&self.blocks[b].body) {
                owner[i as usize] = b;
                match &self.insts[i as usize].op {
                    Op::Store(..) | Op::AtomicRmw(..) | Op::CmpXchg(..) => return None,
                    Op::Call(f, args) => {
                        let name = self.funcs[*f as usize].name.as_str();
                        let short = name.strip_prefix("dx.op.").unwrap_or(name);
                        let code = args.first().and_then(|&a| self.int_value(a));
                        if code == Some(80)
                            || short == "barrier"
                            || short == "discard"
                            || short.starts_with("bufferStore")
                            || short.starts_with("rawBufferStore")
                            || short.starts_with("textureStore")
                            || short.starts_with("atomic")
                        {
                            return None;
                        }
                        if short.starts_with("quad")
                            || (short.starts_with("wave") && code != Some(118))
                        {
                            return None;
                        }
                        if code == Some(118) {
                            wave_insts.insert(i);
                        }
                        if self.class(&effects, i) == Effect::Writes {
                            let allowed_mesh_write = code == Some(168)
                                || code == Some(169)
                                || short.starts_with("storeVertexOutput")
                                || short.starts_with("storePrimitiveOutput");
                            if !allowed_mesh_write {
                                return None;
                            }
                            if code != Some(168) {
                                mesh_write_insts.insert(i);
                                // emitIndices(169, primitive, ...); store*Output(op, id, row,
                                // col, value, index)
                                let at = if code == Some(169) { 1 } else { 5 };
                                mesh_write_indices.push(*args.get(at)?);
                            }
                        }
                        if code == Some(93) {
                            return None;
                        }
                        if code == Some(95) {
                            let comp = args.get(1).and_then(|&a| self.int_value(a));
                            if comp != Some(0) {
                                return None;
                            }
                            tid_insts.insert(i);
                        } else if code == Some(96) {
                            tid_insts.insert(i);
                        } else if code == Some(168) {
                            if counts_info.is_some() || args.len() != 3 {
                                return None;
                            }
                            counts_info = Some((b, i, args[1], args[2]));
                        }
                    }
                    _ => {}
                }
            }
        }

        let (counts_blk, counts_inst, v_arg, p_arg) = counts_info?;
        if ret_count == 0 || tid_insts.is_empty() {
            return None;
        }
        // Counts of 0 known here: the loop would never run; nothing to gain.
        let (v_k, p_k) = (self.int_value(v_arg), self.int_value(p_arg));
        if v_k == Some(0) && p_k == Some(0) {
            return None;
        }

        // 1. The values made of the thread's index (through their operands).
        let mut tid_tainted = vec![false; self.insts.len()];
        for &t in &tid_insts {
            tid_tainted[t as usize] = true;
        }
        self.spread(&reached, &mut tid_tainted);

        // 2. The prologue: from the entry, single entry, acyclic, up to one cut block.
        let mut u_interior: HashSet<usize> = HashSet::new();
        let mut cut_candidates: HashSet<usize> = HashSet::new();
        let mut visited: HashSet<usize> = HashSet::new();
        let mut bfs: VecDeque<usize> = VecDeque::new();
        bfs.push_back(0);
        while let Some(b) = bfs.pop_front() {
            if !visited.insert(b) {
                continue;
            }
            let has_mesh_write = self.blocks[b]
                .body
                .iter()
                .any(|id| mesh_write_insts.contains(id));
            if b == counts_blk || has_mesh_write {
                cut_candidates.insert(b);
                continue;
            }
            match self.blocks[b].term {
                Some(Term::Br(dst)) => {
                    u_interior.insert(b);
                    bfs.push_back(dst);
                }
                Some(Term::CondBr(cond, t, f)) => {
                    let cond_tainted = matches!(cond, V::Inst(ci) if tid_tainted[ci as usize]);
                    if cond_tainted {
                        cut_candidates.insert(b);
                    } else {
                        u_interior.insert(b);
                        bfs.push_back(t);
                        bfs.push_back(f);
                    }
                }
                _ => {
                    cut_candidates.insert(b);
                }
            }
        }
        if cut_candidates.len() != 1 {
            return None;
        }
        let cut_blk = *cut_candidates.iter().next().unwrap();
        let mut u_all: HashSet<usize> = u_interior.clone();
        u_all.insert(cut_blk);

        // No edge from the cut back into the prologue (itself included).
        for &s in successors(self.blocks[cut_blk].term).iter() {
            if u_all.contains(&s) {
                return None;
            }
        }

        // The prologue is acyclic (edges of its interior; the cut's edges leave it).
        {
            let mut indeg: HashMap<usize, usize> = u_all.iter().map(|&b| (b, 0)).collect();
            for &b in &u_interior {
                for &s in successors(self.blocks[b].term).iter() {
                    if let Some(d) = indeg.get_mut(&s) {
                        *d += 1;
                    } else {
                        return None;
                    }
                }
            }
            let mut q: VecDeque<usize> = indeg
                .iter()
                .filter_map(|(&b, &d)| (d == 0).then_some(b))
                .collect();
            let mut seen_topo = 0usize;
            while let Some(b) = q.pop_front() {
                seen_topo += 1;
                if u_interior.contains(&b) {
                    for &s in successors(self.blocks[b].term).iter() {
                        if let Some(d) = indeg.get_mut(&s) {
                            *d -= 1;
                            if *d == 0 {
                                q.push_back(s);
                            }
                        }
                    }
                }
            }
            if seen_topo != u_all.len() {
                return None;
            }
        }

        // No edge from outside the prologue into it (one entry, at 0), and no block of it but
        // the entry and the cut defines or reads a value made of the thread's index or writes
        // an output.
        for b in (0..old_n).filter(|&b| reached[b]) {
            if !u_all.contains(&b) {
                for &s in successors(self.blocks[b].term).iter() {
                    if u_all.contains(&s) {
                        return None;
                    }
                }
            } else if b != 0 && b != cut_blk {
                for &i in self.blocks[b].phis.iter().chain(&self.blocks[b].body) {
                    if tid_tainted[i as usize] || mesh_write_insts.contains(&i) {
                        return None;
                    }
                    let mut uses_tid = false;
                    for_each_operand(&self.insts[i as usize].op, |v| {
                        if let V::Inst(d) = v
                            && tid_tainted[d as usize]
                        {
                            uses_tid = true;
                        }
                    });
                    if uses_tid {
                        return None;
                    }
                }
            }
        }

        // The count call is in the cut or after the prologue; the cut's joins do not depend on
        // the thread.
        if counts_blk != cut_blk && u_all.contains(&counts_blk) {
            return None;
        }
        for &p in &self.blocks[cut_blk].phis {
            if tid_tainted[p as usize] {
                return None;
            }
        }

        // `waveReadLaneFirst` only of a value the same in every lane: besides the values made
        // of the thread's index, a join after the prologue may differ between lanes (the
        // branches before it can part them), and so may what is made of it.
        {
            let mut varying = tid_tainted.clone();
            for b in (0..old_n).filter(|&b| reached[b] && !u_all.contains(&b)) {
                for &p in &self.blocks[b].phis {
                    varying[p as usize] = true;
                }
            }
            self.spread(&reached, &mut varying);
            for &w in &wave_insts {
                let Op::Call(_, args) = &self.insts[w as usize].op else {
                    return None;
                };
                if args[1..]
                    .iter()
                    .any(|&a| matches!(a, V::Inst(d) if varying[d as usize]))
                {
                    return None;
                }
            }
        }

        // 3. The counts' values: none made of the thread's index, and each one after the
        //    prologue without an effect, not a join, not a wave operation, so it can run in
        //    the cut.
        let tree = self.dominator_tree();
        let dominates = |a: usize, b: usize| Module::dominates(&tree.idom, a, b);
        if !dominates(cut_blk, counts_blk) {
            return None;
        }
        // Dominance does not make the call certain (a return before it): every path from the
        // cut must make it.
        if counts_blk != cut_blk {
            let mut visited = vec![false; old_n];
            let mut work = VecDeque::from([cut_blk]);
            visited[cut_blk] = true;
            while let Some(cur) = work.pop_front() {
                if cur == counts_blk {
                    continue;
                }
                let succs = successors(self.blocks[cur].term);
                if succs.is_empty() {
                    return None;
                }
                for &s in succs.iter() {
                    if s < old_n && !visited[s] {
                        visited[s] = true;
                        work.push_back(s);
                    }
                }
            }
        }
        let mut slice_set: HashSet<u32> = HashSet::new();
        let mut work: Vec<V> = vec![v_arg, p_arg];
        while let Some(v) = work.pop() {
            let V::Inst(i) = v else { continue };
            if !slice_set.insert(i) {
                continue;
            }
            if tid_tainted[i as usize] || mesh_write_insts.contains(&i) {
                return None;
            }
            let ob = owner[i as usize];
            if ob == usize::MAX || !reached[ob] {
                return None;
            }
            if !u_all.contains(&ob)
                && (matches!(self.insts[i as usize].op, Op::Phi(_))
                    || wave_insts.contains(&i)
                    || self.class(&effects, i) != Effect::Pure)
            {
                return None;
            }
            for_each_operand(&self.insts[i as usize].op, |op_v| work.push(op_v));
        }

        // Those after the prologue, in an order that puts each after its operands.
        let hoist_outside: HashSet<u32> = slice_set
            .iter()
            .copied()
            .filter(|&i| !u_all.contains(&owner[i as usize]))
            .collect();
        let mut hoist_order: Vec<u32> = Vec::with_capacity(hoist_outside.len());
        {
            let mut visited_h: HashSet<u32> = HashSet::new();
            let mut stack: Vec<(u32, bool)> = hoist_outside.iter().map(|&i| (i, false)).collect();
            stack.sort_unstable();
            while let Some((i, post)) = stack.pop() {
                if post {
                    hoist_order.push(i);
                    continue;
                }
                if !visited_h.insert(i) {
                    continue;
                }
                stack.push((i, true));
                let mut deps = Vec::new();
                for_each_operand(&self.insts[i as usize].op, |v| {
                    if let V::Inst(d) = v
                        && hoist_outside.contains(&d)
                    {
                        deps.push(d);
                    }
                });
                deps.sort_unstable();
                for d in deps {
                    if !visited_h.contains(&d) {
                        stack.push((d, false));
                    }
                }
            }
        }
        // Their other operands are made above the cut.
        for &i in &hoist_order {
            let mut dom_ok = true;
            for_each_operand(&self.insts[i as usize].op, |v| {
                if let V::Inst(d) = v
                    && !hoist_outside.contains(&d)
                {
                    let ob = owner[d as usize];
                    if ob == usize::MAX || !dominates(ob, cut_blk) {
                        dom_ok = false;
                    }
                }
            });
            if !dom_ok {
                return None;
            }
        }

        // 4. Rounds by the counts: only when every output is at the thread's own index.
        let dynamic_trips = !mesh_write_indices.is_empty()
            && mesh_write_indices
                .iter()
                .all(|v| matches!(v, V::Inst(id) if tid_insts.contains(id)));

        // Nothing has changed so far; from here the fold cannot fail.

        // 5. The entry and the cut: what stays in the prologue and what goes into the loop.
        //    With the cut at the entry, a `waveReadLaneFirst` the counts do not need goes into
        //    the loop too.
        let mut move_to_body: Vec<u32> = Vec::new();
        let mut is_moved = vec![false; self.insts.len()];
        let depends_on_moved = |m: &Self, id: u32, is_moved: &[bool]| {
            let mut dep = false;
            for_each_operand(&m.insts[id as usize].op, |v| {
                if let V::Inst(d) = v
                    && is_moved[d as usize]
                {
                    dep = true;
                }
            });
            dep
        };

        if cut_blk != 0 {
            let b0 = std::mem::take(&mut self.blocks[0].body);
            let mut keep_0 = Vec::with_capacity(b0.len());
            for id in b0 {
                if id == counts_inst || tid_insts.contains(&id) {
                    continue;
                }
                if tid_tainted[id as usize]
                    || mesh_write_insts.contains(&id)
                    || depends_on_moved(self, id, &is_moved)
                {
                    move_to_body.push(id);
                    is_moved[id as usize] = true;
                } else {
                    keep_0.push(id);
                }
            }
            self.blocks[0].body = keep_0;
        }

        let cut_old_body = std::mem::take(&mut self.blocks[cut_blk].body);
        let cut_old_term = self.blocks[cut_blk].term.take();
        let mut keep_cut = Vec::with_capacity(cut_old_body.len() + hoist_order.len() + 8);
        for id in cut_old_body {
            if id == counts_inst || tid_insts.contains(&id) {
                continue;
            }
            let force_body = tid_tainted[id as usize]
                || mesh_write_insts.contains(&id)
                || depends_on_moved(self, id, &is_moved)
                || (cut_blk == 0 && wave_insts.contains(&id) && !slice_set.contains(&id));
            if force_body {
                move_to_body.push(id);
                is_moved[id as usize] = true;
            } else {
                keep_cut.push(id);
            }
        }
        // The counts' values made after the prologue, and the call, leave their blocks.
        if !hoist_outside.is_empty() || counts_blk != cut_blk {
            for b in (0..old_n).filter(|&b| reached[b] && !u_all.contains(&b)) {
                self.blocks[b]
                    .body
                    .retain(|id| *id != counts_inst && !hoist_outside.contains(id));
            }
        }
        keep_cut.extend(hoist_order);
        keep_cut.push(counts_inst);
        self.blocks[cut_blk].body = keep_cut;

        // 6. The loop's blocks. When the rounds come from counts known only at run time, the
        //    way into the loop has its own block (the preheader), which a culled meshlet skips.
        let body_entry = self.new_block();
        let loop_header = self.new_block();
        let loop_latch = self.new_block();
        let exit_block = self.new_block();

        // Joins after the prologue that came from the cut now come from the body's entry.
        for b in (0..old_n).filter(|&b| reached[b] && !u_all.contains(&b)) {
            for &pid in &self.blocks[b].phis {
                if let Op::Phi(inc) = &mut self.insts[pid as usize].op {
                    for (_, from) in inc.iter_mut() {
                        if *from == cut_blk {
                            *from = body_entry;
                        }
                    }
                }
            }
        }
        self.blocks[body_entry].body = move_to_body;
        self.blocks[body_entry].term = cut_old_term;

        // 7. The lane and the rounds, in the cut.
        let fty = self.func_ty(i32t, vec![i32t]);
        self.ptr(fty);
        let flat_fn = self.function(
            "dx.op.flattenedThreadIdInGroup.i32",
            fty,
            Some(Attr::ReadNone),
            false,
        );
        let op96 = self.i32(96);
        let lane = self.call(cut_blk, flat_fn, vec![op96]);

        let (trips, preheader) = if dynamic_trips {
            let max_lanes = passes * 32;
            if let (Some(vc), Some(pc)) = (v_k, p_k) {
                // (unsigned, as the call reads them)
                let m = (vc as u32).max(pc as u32).min(max_lanes);
                self.terminate(cut_blk, Term::Br(loop_header));
                (self.i32(m.div_ceil(32)), cut_blk)
            } else {
                let taken_preheader = self.new_block();
                self.terminate(taken_preheader, Term::Br(loop_header));
                let v_gt_p = self.cmp(cut_blk, pred::IUGT, v_arg, p_arg);
                let max_vp = self.select(cut_blk, v_gt_p, v_arg, p_arg);
                let max_l = self.i32(max_lanes);
                let in_cap = self.cmp(cut_blk, pred::IULT, max_vp, max_l);
                let clamped = self.select(cut_blk, in_cap, max_vp, max_l);
                let k31 = self.i32(31);
                let plus31 = self.bin(cut_blk, Bin::Add, clamped, k31);
                let k5 = self.i32(5);
                let t = self.bin(cut_blk, Bin::LShr, plus31, k5);
                let zero = self.i32(0);
                let has_work = self.cmp(cut_blk, pred::NE, t, zero);
                self.terminate(cut_blk, Term::CondBr(has_work, taken_preheader, exit_block));
                (t, taken_preheader)
            }
        } else {
            self.terminate(cut_blk, Term::Br(loop_header));
            (self.i32(passes), cut_blk)
        };

        // 8. Header (the round's thread index), latch, exit.
        let iter = self.phi(loop_header, i32t);
        let five = self.i32(5);
        let base = self.bin(loop_header, Bin::Shl, iter, five);
        let flat = self.bin(loop_header, Bin::Add, lane, base);
        self.terminate(loop_header, Term::Br(body_entry));

        let one = self.i32(1);
        let next_iter = self.bin(loop_latch, Bin::Add, iter, one);
        let cont = self.cmp(loop_latch, pred::IULT, next_iter, trips);
        self.terminate(loop_latch, Term::CondBr(cont, loop_header, exit_block));
        self.terminate(exit_block, Term::Ret);

        let zero = self.i32(0);
        self.set_phi(iter, vec![(zero, preheader), (next_iter, loop_latch)]);

        // 9. Blocks no path reached are emptied; in the loop, the thread's index is the
        //    round's and a return ends the round.
        for b in 0..old_n {
            if !reached[b] {
                self.blocks[b].phis.clear();
                self.blocks[b].body.clear();
                self.blocks[b].term = Some(Term::Ret);
                continue;
            }
            if !u_all.contains(&b) {
                self.blocks[b].body.retain(|id| !tid_insts.contains(id));
            }
        }
        for b in (0..old_n)
            .filter(|&b| reached[b] && !u_all.contains(&b))
            .chain(std::iter::once(body_entry))
        {
            if matches!(self.blocks[b].term, Some(Term::Ret)) {
                self.blocks[b].term = Some(Term::Br(loop_latch));
            }
            if let Some(Term::CondBr(ref mut c, _, _)) = self.blocks[b].term
                && let V::Inst(id) = *c
                && tid_insts.contains(&id)
            {
                *c = flat;
            }
            let ids: Vec<u32> = self.blocks[b]
                .phis
                .iter()
                .chain(&self.blocks[b].body)
                .copied()
                .collect();
            for id in ids {
                map_operands(&mut self.insts[id as usize].op, |v| {
                    if let V::Inst(orig) = *v
                        && tid_insts.contains(&orig)
                    {
                        *v = flat;
                    }
                });
            }
        }
        Some((preheader, loop_header, loop_latch))
    }

    /// Marks in `marks` every instruction of a reached block that reads a marked one, until
    /// nothing changes.
    fn spread(&self, reached: &[bool], marks: &mut [bool]) {
        loop {
            let mut changed = false;
            for b in (0..self.blocks.len()).filter(|&b| reached[b]) {
                for &i in self.blocks[b].phis.iter().chain(&self.blocks[b].body) {
                    if marks[i as usize] {
                        continue;
                    }
                    let mut dep = false;
                    for_each_operand(&self.insts[i as usize].op, |v| {
                        if let V::Inst(d) = v
                            && marks[d as usize]
                        {
                            dep = true;
                        }
                    });
                    if dep {
                        marks[i as usize] = true;
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }
    }

    /// After the fold: the merges and pruning of [`super::FOLD`] and [`super::LOADS`] in `passes`,
    /// then [`super::DEAD`]'s removal, as the clean-up ran them.
    pub(crate) fn mesh_fold_cleanup(&mut self, passes: u32) {
        use super::{DEAD, FOLD, LOADS};
        let cleanup = passes & (DEAD | FOLD | LOADS);
        let merge_mask = cleanup & (FOLD | LOADS);
        if merge_mask != 0 {
            // VODKA 0.7.2 (60e4ffd): `merge` takes the program's optimization settings.
            let cfg = self.opt_config_for(passes, crate::emit::by_hash::current_opt_profile());
            for _ in 0..4 {
                let mut changed = self.merge(merge_mask, cfg);
                if cleanup & FOLD != 0 {
                    changed |= self.prune();
                }
                if !changed {
                    break;
                }
            }
        }
        if cleanup & DEAD != 0 {
            self.drop_dead();
        }
    }
}

#[cfg(test)]
mod tests;
