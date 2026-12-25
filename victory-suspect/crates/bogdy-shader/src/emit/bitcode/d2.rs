//! The exact passes of `SUSPECT_SHADER_D2` ([`crate::emit::passes101`]), run once by
//! [`Module::optimise`] after its other passes when [`Shader::finish`] set an [`OptContext`]:
//!
//! - wave split: wave operations of values every lane of the wave holds alike give the value;
//!   the cross-half exchange of a console wave run as two host waves of a value the whole
//!   group holds alike gives the value with no group memory and no barriers.
//! - ranges: unsigned comparisons and `UMin`/`UMax` whose answer the ranges of their operands
//!   (thread and lane numbers, constants, arithmetic that cannot wrap, the branches that lead
//!   to a block) settle give it (bounds tests and clamps of group memory indices, mostly).
//! - loop hoisting: handles, size queries and constant buffer reads of a loop with operands
//!   made before it, and the address arithmetic of values the wave holds alike, move to the
//!   block before the loop when every way out of the loop runs them.
//! - barriers: the fences of a barrier for memory no thread can have written before it go,
//!   the wait of a program that writes nothing, barriers next to each other become one, and
//!   a barrier whose wait and fences the barriers before it already gave on every way, with
//!   no access of their memory since, goes.
//! - memory fences (fences without a wait, in any program): those for memory the program
//!   never writes or touches go, and in a block, neighbours join and a fence the one before
//!   it already gave goes.
//!
//! Each keeps the values and the effects of the program for every input. Ported code: see
//! NOTICE.md.
//!
//! [`Shader::finish`]: crate::emit::shader::Shader::finish

use std::collections::{BTreeMap, HashMap, HashSet};

use super::opt::{Effect, Tree, map_operands, mask, resolve};
use super::{Bin, Cast, Const, Module, Op, Term, V, for_each_operand, pred, successors};
use crate::emit::shader::{ROOT_CBV_SPACE, SLOT_SHIFTS, SLOT_STRIDES, SLOT_TABLES};

// DXIL barrier mode bits (`dx.op.barrier`, opcode 80).
const BARRIER_SYNC: u32 = 1;
const BARRIER_UAV_GLOBAL: u32 = 2;
const BARRIER_UAV_GROUP: u32 = 4;
const BARRIER_TGSM: u32 = 8;

// DXIL opcodes matched together with the function's name.
const DXOP_COUNTBITS: u64 = 31;
const DXOP_UMAX: u64 = 39;
const DXOP_UMIN: u64 = 40;
const DXOP_CBUFFER_LOAD_LEGACY: u64 = 59;
const DXOP_GET_DIMENSIONS: u64 = 72;
const DXOP_GROUP_ID: u64 = 94;
const DXOP_THREAD_ID_IN_GROUP: u64 = 95;
const DXOP_FLATTENED_TID: u64 = 96;
const DXOP_WAVE_LANE_INDEX: u64 = 111;
const DXOP_WAVE_ANY_TRUE: u64 = 113;
const DXOP_WAVE_ACTIVE_BALLOT: u64 = 116;
const DXOP_WAVE_READ_LANE_AT: u64 = 117;
const DXOP_WAVE_READ_LANE_FIRST: u64 = 118;
const DXOP_WAVE_ACTIVE_OP: u64 = 119;
const DXOP_WAVE_ACTIVE_BIT: u64 = 120;
const DXOP_RAW_BUFFER_LOAD: u64 = 139;
const DXOP_ANNOTATE_HANDLE: u64 = 216;
const DXOP_CREATE_HANDLE_BINDING: u64 = 217;
const DXOP_CREATE_HANDLE_HEAP: u64 = 218;

// Loop hoisting: a loop that reads more values made before it than this keeps its code
// (registers), at most this many moved per loop, and loops of at least this many
// instructions choose what they move first.
const MAX_LOOP_LIVE_IN: usize = 48;
const MAX_HOIST_PER_LOOP: usize = 16;
const MEGA_LOOP_INSTS: usize = 1500;

/// What the passes know of the program besides its code (made by `Shader::finish`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct OptContext {
    /// A compute program (not a mesh or geometry one).
    pub is_compute: bool,
    #[allow(dead_code)]
    pub is_mesh: bool,
    /// The thread group the DXIL declares (`Shader::host_threads`).
    pub threads: Option<[u32; 3]>,
    /// The wave size the DXIL requires (`WaveSize`), if any.
    pub wave_size: Option<u32>,
    /// The host's widest wave: 32 where the lowering takes host waves of 32, else 64.
    pub host_wave: u32,
    /// The group memory dwords below the exchange dwords of a console wave run as two host
    /// waves (all of them when there are none).
    pub title_lds_dwords: u32,
    /// The end of the exchange dwords (`title_lds_dwords` when there are none).
    pub total_lds_dwords: u32,
}

impl OptContext {
    fn threads_total(&self) -> u32 {
        self.threads.map_or(0, |t| t[0].saturating_mul(t[1]).saturating_mul(t[2]))
    }

    /// The lanes every host wave of the program has: the wave size it requires (a host may
    /// run waves of as few as 4 lanes when the program requires none), 0 without one.
    fn guaranteed_wave(&self) -> u32 {
        self.wave_size.map_or(0, |w| w.min(self.host_wave.max(32)))
    }

    /// The ballot of a condition every lane holds in a block every lane of a full wave runs,
    /// as its two low dwords: only for a compute program that requires its wave size, whose
    /// declared group width is a multiple of it, so that the host fills every wave.
    fn full_wave_dwords(&self) -> Option<(u32, u32)> {
        let [width, ..] = self.threads?;
        if !self.is_compute || width == 0 {
            return None;
        }
        match self.wave_size {
            Some(32) if width.is_multiple_of(32) => Some((u32::MAX, 0)),
            Some(64) if self.host_wave >= 64 && width.is_multiple_of(64) => Some((u32::MAX, u32::MAX)),
            _ => None,
        }
    }
}

/// Reverse-postorder numbers of the reached blocks (`usize::MAX` for the others).
fn rpo_of(tree: &Tree, n: usize) -> Vec<usize> {
    let mut rpo = vec![usize::MAX; n];
    for (k, &b) in tree.order.iter().enumerate() {
        rpo[b] = k;
    }
    rpo
}

/// Whether block `a` dominates block `b`, both reached.
fn dominates(tree: &Tree, rpo: &[usize], a: usize, mut b: usize) -> bool {
    if rpo[a] == usize::MAX || rpo[b] == usize::MAX {
        return false;
    }
    loop {
        if b == a {
            return true;
        }
        if b == 0 {
            return false;
        }
        b = tree.idom[b];
    }
}

// ---- Structural classification helpers ----

impl Module {
    /// Sets the context for the passes the next [`Module::optimise`] runs once (none: off).
    pub(crate) fn set_d2(&mut self, ctx: Option<OptContext>) {
        self.d2 = ctx;
    }

    /// Runs the passes once; whether one changed the program.
    pub(super) fn run_d2(&mut self, ctx: &OptContext) -> bool {
        let mut changed = self.pass_wavesplit(ctx);
        changed |= self.pass_ldsrange(ctx);
        changed |= self.pass_deschoist(ctx);
        changed |= self.pass_barrier(ctx);
        changed |= self.pass_memfence(ctx);
        changed
    }

    /// A function's name without `dx.op.` (empty for a function no longer there: a call the
    /// dead code pass dropped may name one by an old number).
    fn dx_name(&self, f: u32) -> &str {
        let name = self.funcs.get(f as usize).map_or("", |func| func.name.as_str());
        name.strip_prefix("dx.op.").unwrap_or(name)
    }

    fn call_opcode(&self, args: &[V]) -> Option<u64> {
        self.int_k(*args.first()?).map(|(_, k)| k)
    }

    /// `(kind, components)` of `dx.op.annotateHandle`, if `h` is one.
    fn handle_annotation(&self, h: V) -> Option<(i64, i64)> {
        let V::Inst(a) = h else { return None };
        let Op::Call(f, args) = &self.insts[a as usize].op else {
            return None;
        };
        if self.funcs.get(*f as usize).is_none_or(|func| func.name != "dx.op.annotateHandle") {
            return None;
        }
        let V::Const(props) = *args.get(2)? else {
            return None;
        };
        let Const::Aggregate(fields) = &self.consts[props as usize].1 else {
            return None;
        };
        match (&self.consts[*fields.first()? as usize].1, &self.consts[*fields.get(1)? as usize].1) {
            (Const::Int(kind), Const::Int(components)) => Some((*kind, *components)),
            _ => None,
        }
    }

    /// Whether `h` may be a UAV: annotated as one, or not annotated.
    fn is_uav_handle(&self, h: V) -> bool {
        self.handle_annotation(h).is_none_or(|(kind, _)| kind & 0x1000 != 0)
    }

    fn base_global(&self, mut ptr: V) -> Option<u32> {
        for _ in 0..8 {
            match ptr {
                V::Global(g) => return Some(g),
                V::Inst(i) => match &self.insts[i as usize].op {
                    Op::Gep(_, base, _) => ptr = *base,
                    _ => return None,
                },
                _ => return None,
            }
        }
        None
    }

    /// A pointer into group memory.
    fn is_lds_ptr(&self, ptr: V) -> bool {
        self.base_global(ptr).is_some_and(|g| {
            let gl = &self.globals[g as usize];
            gl.space == 3 && gl.init.is_none()
        })
    }

    /// A pointer into a constant the module holds.
    fn is_const_global_ptr(&self, ptr: V) -> bool {
        self.base_global(ptr).is_some_and(|g| self.globals[g as usize].init.is_some())
    }

    /// A rasterizer-ordered view.
    fn is_rov_handle(&self, h: V) -> bool {
        self.handle_annotation(h).is_some_and(|(kind, _)| kind & 0x2000 != 0)
    }

    fn set_barrier_mode(&mut self, i: u32, new_mode: u32) {
        let k = self.i32(new_mode);
        if let Op::Call(_, args) = &mut self.insts[i as usize].op
            && args.len() == 2
        {
            args[1] = k;
        }
    }

    /// What memory the reached code accesses.
    fn mem_summary(&self, reached: &[bool], effects: &[Effect]) -> MemSummary {
        let mut s = MemSummary::default();
        for (b, blk) in self.blocks.iter().enumerate() {
            if !reached[b] {
                continue;
            }
            for &i in &blk.body {
                let eff = self.inst_mem_effect(i, effects);
                s.has_lds_read |= eff.lds_read;
                s.has_lds_write |= eff.lds_write;
                s.has_uav_read |= eff.uav_read;
                s.has_uav_write |= eff.uav_write;
                s.has_rovs |= eff.rov;
                s.has_atomics |= eff.atomic;
                s.has_other_writes |= eff.other_write;
            }
        }
        s
    }

    /// What memory instruction `i` accesses (a call of unknown kind that writes: anything).
    fn inst_mem_effect(&self, i: u32, effects: &[Effect]) -> InstMemEffect {
        let mut e = InstMemEffect::default();
        match &self.insts[i as usize].op {
            Op::Load(p) => {
                if self.is_lds_ptr(*p) {
                    e.lds_read = true;
                } else if !self.is_const_global_ptr(*p) {
                    e.uav_read = true;
                }
            }
            Op::Store(p, _) => {
                if self.is_lds_ptr(*p) {
                    e.lds_write = true;
                } else {
                    e.uav_write = true;
                }
            }
            Op::AtomicRmw(_, p, _) | Op::CmpXchg(p, _, _) => {
                e.atomic = true;
                if self.is_lds_ptr(*p) {
                    e.lds_read = true;
                    e.lds_write = true;
                } else {
                    e.uav_read = true;
                    e.uav_write = true;
                }
            }
            Op::Call(f, args) => {
                let name = self.dx_name(*f);
                if name == "barrier" {
                    return e;
                }
                if name.starts_with("atomic") {
                    e.atomic = true;
                    e.uav_read = true;
                    e.uav_write = true;
                    if args.get(1).is_some_and(|&h| self.is_rov_handle(h)) {
                        e.rov = true;
                    }
                    return e;
                }
                if name.starts_with("rawBufferStore") || name.starts_with("bufferStore") || name.starts_with("textureStore") {
                    e.uav_write = true;
                    if args.get(1).is_some_and(|&h| self.is_rov_handle(h)) {
                        e.rov = true;
                    }
                    return e;
                }
                if name.starts_with("rawBufferLoad")
                    || name.starts_with("bufferLoad")
                    || name.starts_with("textureLoad")
                    || name.starts_with("sample")
                    || name.starts_with("textureGather")
                {
                    if let Some(&h) = args.get(1) {
                        if self.is_rov_handle(h) {
                            e.rov = true;
                            e.uav_read = true;
                        } else if self.is_uav_handle(h) {
                            e.uav_read = true;
                        }
                    } else {
                        e.uav_read = true;
                    }
                    return e;
                }
                if name.starts_with("storeOutput")
                    || name.starts_with("emit")
                    || name.starts_with("cut")
                    || name == "discard"
                    || name == "setMeshOutputCounts"
                {
                    e.other_write = true;
                    return e;
                }
                match effects.get(*f as usize) {
                    Some(Effect::Pure | Effect::Lanes) => {}
                    // (a read of a kind not named above: of a view that may be a UAV)
                    Some(Effect::Reads) => e.uav_read = true,
                    Some(Effect::Writes) | None => {
                        e.uav_write = true;
                        e.other_write = true;
                    }
                }
            }
            _ => {}
        }
        e
    }

    /// Immediate post-dominators of the reached blocks, with a virtual exit at
    /// `n = self.blocks.len()`; a block that reaches no `Ret` gets `n`.
    fn post_dominators(&self, reached: &[bool]) -> Vec<usize> {
        let n = self.blocks.len();
        let vexit = n;
        let mut rsuccs: Vec<Vec<usize>> = vec![Vec::new(); n + 1];
        let mut rpreds: Vec<Vec<usize>> = vec![Vec::new(); n + 1];
        for (b, blk) in self.blocks.iter().enumerate() {
            if !reached[b] {
                continue;
            }
            match blk.term {
                Some(Term::Ret) | None => {
                    rsuccs[vexit].push(b);
                    rpreds[b].push(vexit);
                }
                Some(Term::Br(t)) => {
                    rsuccs[t].push(b);
                    rpreds[b].push(t);
                }
                Some(Term::CondBr(_, t, f)) => {
                    rsuccs[t].push(b);
                    rpreds[b].push(t);
                    if f != t {
                        rsuccs[f].push(b);
                        rpreds[b].push(f);
                    }
                }
            }
        }
        let mut seen = vec![false; n + 1];
        let mut post = Vec::new();
        let mut stack = vec![(vexit, 0usize)];
        seen[vexit] = true;
        while let Some(top) = stack.last_mut() {
            let (u, k) = *top;
            top.1 += 1;
            match rsuccs[u].get(k) {
                Some(&v) if !seen[v] => {
                    seen[v] = true;
                    stack.push((v, 0));
                }
                Some(_) => {}
                None => {
                    post.push(u);
                    stack.pop();
                }
            }
        }
        post.reverse();
        let mut rpo = vec![usize::MAX; n + 1];
        for (i, &u) in post.iter().enumerate() {
            rpo[u] = i;
        }
        let mut ipdom = vec![usize::MAX; n + 1];
        ipdom[vexit] = vexit;
        let mut changed = true;
        while changed {
            changed = false;
            for &u in &post[1..] {
                let mut new = usize::MAX;
                for &p in &rpreds[u] {
                    if ipdom[p] == usize::MAX {
                        continue;
                    }
                    if new == usize::MAX {
                        new = p;
                        continue;
                    }
                    let (mut x, mut y) = (p, new);
                    while x != y {
                        while rpo[x] > rpo[y] {
                            x = ipdom[x];
                        }
                        while rpo[y] > rpo[x] {
                            y = ipdom[y];
                        }
                    }
                    new = x;
                }
                if ipdom[u] != new {
                    ipdom[u] = new;
                    changed = true;
                }
            }
        }
        for d in ipdom.iter_mut().take(n) {
            if *d == usize::MAX {
                *d = vexit;
            }
        }
        ipdom
    }

    /// The natural loops: back edges `latch -> header` where `header` dominates `latch`,
    /// outer loops first.
    fn d2_natural_loops(&self, tree: &Tree, rpo: &[usize]) -> Vec<NaturalLoop> {
        let n = self.blocks.len();
        let mut by_header: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for &b in &tree.order {
            for &s in successors(self.blocks[b].term).iter() {
                if dominates(tree, rpo, s, b) {
                    by_header.entry(rpo[s]).or_default().push(b);
                }
            }
        }
        let mut loops = Vec::with_capacity(by_header.len());
        for (number, latches) in by_header {
            let header = tree.order[number];
            let mut inside = vec![false; n];
            inside[header] = true;
            let mut work = Vec::new();
            for &latch in &latches {
                if !inside[latch] {
                    inside[latch] = true;
                    work.push(latch);
                }
            }
            while let Some(u) = work.pop() {
                for &p in &tree.preds[u] {
                    if !inside[p] {
                        inside[p] = true;
                        work.push(p);
                    }
                }
            }
            let members: Vec<usize> = tree.order.iter().copied().filter(|&b| inside[b]).collect();
            let outside_preds: Vec<usize> =
                tree.preds[header].iter().copied().filter(|&p| !inside[p]).collect();
            let preheader = match outside_preds.as_slice() {
                [pre]
                    if dominates(tree, rpo, *pre, header)
                        && matches!(self.blocks[*pre].term, Some(Term::Br(h)) if h == header) =>
                {
                    Some(*pre)
                }
                _ => None,
            };
            loops.push(NaturalLoop { header, latches, members, inside, preheader });
        }
        loops
    }

    /// Whether `i` (a placed instruction) reads the other lanes of its wave: its value can
    /// differ between two runs of it with the same operands.
    fn reads_lanes(&self, i: u32) -> bool {
        match &self.insts[i as usize].op {
            Op::Call(f, _) => {
                let name = self.dx_name(*f);
                name.starts_with("wave") || name.starts_with("quad")
            }
            _ => false,
        }
    }

    /// Which values every lane of the wave (of the group) holds alike wherever they are
    /// read, and which blocks not every lane that reached the branch before them runs.
    ///
    /// A value counts as alike in a wave (a group) where every lane of it that runs the
    /// read holds the same, so a read of a value made inside a loop whose lanes leave at
    /// different turns sees the value of different turns: a value made in such a loop
    /// from an operation on the other lanes is alike nowhere if it is read outside the
    /// loop. Every other value made in a loop with alike operands is the same at every
    /// turn (its other inputs do not change while the program runs). A program with an
    /// irreducible cycle gets nothing alike.
    fn uniformity(&self, tree: &Tree, ctx: &OptContext) -> Uniformity {
        let n_blocks = self.blocks.len();
        let n_insts = self.insts.len();
        let rpo = rpo_of(tree, n_blocks);
        for &b in &tree.order {
            for &s in successors(self.blocks[b].term).iter() {
                if rpo[s] <= rpo[b] && !dominates(tree, &rpo, s, b) {
                    return Uniformity::none(n_blocks, n_insts);
                }
            }
        }
        let reached = self.reached();
        let ipdom = self.post_dominators(&reached);
        let loops = self.d2_natural_loops(tree, &rpo);

        // A group of one wave holds alike what its wave holds alike.
        let threads_total = ctx.threads_total();
        let single_wave_group =
            ctx.is_compute && threads_total > 0 && threads_total <= ctx.guaranteed_wave();

        // Per loop: the values made inside it from an operation on the other lanes (or a
        // join), read outside it.
        let mut def_block = vec![usize::MAX; n_insts];
        for &b in &tree.order {
            for &i in self.blocks[b].phis.iter().chain(&self.blocks[b].body) {
                def_block[i as usize] = b;
            }
        }
        let escaping: Vec<Vec<u32>> = loops
            .iter()
            .map(|lp| {
                let in_loop = |v: V| match v {
                    V::Inst(k) => def_block[k as usize] != usize::MAX && lp.inside[def_block[k as usize]],
                    _ => false,
                };
                let mut varies: HashSet<u32> = HashSet::new();
                for &b in &lp.members {
                    varies.extend(self.blocks[b].phis.iter().copied());
                    for &i in &self.blocks[b].body {
                        let mut from_varying = false;
                        for_each_operand(&self.insts[i as usize].op, |v| {
                            from_varying |= matches!(v, V::Inst(k) if in_loop(v) && varies.contains(&k));
                        });
                        if from_varying || self.reads_lanes(i) {
                            varies.insert(i);
                        }
                    }
                }
                let mut out: Vec<u32> = Vec::new();
                let mut read = |v: V| {
                    if let V::Inst(k) = v
                        && in_loop(v)
                        && varies.contains(&k)
                    {
                        out.push(k);
                    }
                };
                for &b in &tree.order {
                    if lp.inside[b] {
                        continue;
                    }
                    for &i in self.blocks[b].phis.iter().chain(&self.blocks[b].body) {
                        for_each_operand(&self.insts[i as usize].op, &mut read);
                    }
                    if let Some(Term::CondBr(c, ..)) = self.blocks[b].term {
                        read(c);
                    }
                }
                out.sort_unstable();
                out.dedup();
                out
            })
            .collect();
        let mut pinned_g = vec![false; n_insts];
        let mut pinned_w = vec![false; n_insts];

        let mut val_group = vec![false; n_insts];
        let mut val_wave = vec![false; n_insts];
        let mut block_div_group = vec![false; n_blocks];
        let mut block_div_wave = vec![false; n_blocks];
        let mut block_ever_div_group = vec![false; n_blocks];
        let mut block_ever_div_wave = vec![false; n_blocks];

        let is_g = |val_group: &[bool], v: V| match v {
            V::Const(_) | V::Global(_) | V::Func(_) => true,
            V::Inst(i) => val_group[i as usize],
        };
        let is_w = |val_wave: &[bool], v: V| match v {
            V::Const(_) | V::Global(_) | V::Func(_) => true,
            V::Inst(i) => val_wave[i as usize],
        };

        // Rounds: the blocks start with no branch apart, the values are worked out from
        // nothing for the blocks of the round, then the blocks behind branches on values
        // not alike; until neither changes.
        let mut settled = false;
        for _ in 0..8 {
            let mut next_g = vec![false; n_insts];
            let mut next_w = vec![false; n_insts];

            for _ in 0..4 {
                let mut val_changed = false;
                for &b in &tree.order {
                    for &p in &self.blocks[b].phis {
                        let Op::Phi(inc) = &self.insts[p as usize].op else {
                            continue;
                        };
                        let g = !inc.is_empty()
                            && !block_div_group[b]
                            && inc.iter().all(|&(v, from)| !block_div_group[from] && is_g(&next_g, v));
                        let w = g
                            || (!inc.is_empty()
                                && !block_div_wave[b]
                                && inc.iter().all(|&(v, from)| !block_div_wave[from] && is_w(&next_w, v)));
                        let g = (g || (single_wave_group && w)) && !pinned_g[p as usize];
                        let w = w && !pinned_w[p as usize];
                        if next_g[p as usize] != g {
                            next_g[p as usize] = g;
                            val_changed = true;
                        }
                        if next_w[p as usize] != w {
                            next_w[p as usize] = w;
                            val_changed = true;
                        }
                    }
                    for &i in &self.blocks[b].body {
                        let (g, w) = self.inst_uniformity(i, &next_g, &next_w, single_wave_group);
                        let (g, w) = (g && !pinned_g[i as usize], w && !pinned_w[i as usize]);
                        if next_g[i as usize] != g {
                            next_g[i as usize] = g;
                            val_changed = true;
                        }
                        if next_w[i as usize] != w {
                            next_w[i as usize] = w;
                            val_changed = true;
                        }
                    }
                }
                if !val_changed {
                    break;
                }
            }

            let mut next_div_g = vec![false; n_blocks];
            let mut next_div_w = vec![false; n_blocks];
            let mut next_ever_g = vec![false; n_blocks];
            let mut next_ever_w = vec![false; n_blocks];

            // From a branch on a value not alike: the blocks up to where its ways meet are
            // apart, and every block after it may have lanes missing.
            let mark_region = |div: &mut [bool], ever: &mut [bool], d: usize, stop: usize| {
                let mut stack: Vec<usize> = successors(self.blocks[d].term).to_vec();
                let mut seen_r = vec![false; n_blocks];
                while let Some(u) = stack.pop() {
                    if u == stop || seen_r[u] {
                        continue;
                    }
                    seen_r[u] = true;
                    div[u] = true;
                    for &s in successors(self.blocks[u].term).iter() {
                        if !seen_r[s] {
                            stack.push(s);
                        }
                    }
                }
                let mut stack_e: Vec<usize> = successors(self.blocks[d].term).to_vec();
                while let Some(u) = stack_e.pop() {
                    if ever[u] {
                        continue;
                    }
                    ever[u] = true;
                    for &s in successors(self.blocks[u].term).iter() {
                        if !ever[s] {
                            stack_e.push(s);
                        }
                    }
                }
            };

            for &d in &tree.order {
                let Some(Term::CondBr(c, t, f)) = self.blocks[d].term else {
                    continue;
                };
                if t == f {
                    continue;
                }
                let stop = ipdom[d];
                if !is_g(&next_g, c) {
                    mark_region(&mut next_div_g, &mut next_ever_g, d, stop);
                }
                if !is_w(&next_w, c) {
                    mark_region(&mut next_div_w, &mut next_ever_w, d, stop);
                }
            }

            // A loop whose lanes may leave at different turns: all of it apart.
            let mut pins_changed = false;
            for (lp, escaping) in loops.iter().zip(&escaping) {
                let mut loop_div_g = false;
                let mut loop_div_w = false;
                for &b in &lp.members {
                    let Some(Term::CondBr(c, t, f)) = self.blocks[b].term else {
                        continue;
                    };
                    let exits_or_latches = !lp.inside[t] || !lp.inside[f] || lp.latches.contains(&b);
                    if exits_or_latches {
                        if !is_g(&next_g, c) || next_div_g[b] {
                            loop_div_g = true;
                        }
                        if !is_w(&next_w, c) || next_div_w[b] {
                            loop_div_w = true;
                        }
                    }
                }
                if loop_div_g {
                    for &b in &lp.members {
                        next_div_g[b] = true;
                        next_ever_g[b] = true;
                    }
                }
                if loop_div_w {
                    for &b in &lp.members {
                        next_div_w[b] = true;
                        next_ever_w[b] = true;
                    }
                }
                for &k in escaping {
                    let k = k as usize;
                    if (loop_div_g || loop_div_w) && !pinned_g[k] {
                        pinned_g[k] = true;
                        pins_changed = true;
                    }
                    if loop_div_w && !pinned_w[k] {
                        pinned_w[k] = true;
                        pins_changed = true;
                    }
                }
            }

            let same = !pins_changed
                && next_div_g == block_div_group
                && next_div_w == block_div_wave
                && next_g == val_group
                && next_w == val_wave;
            val_group = next_g;
            val_wave = next_w;
            block_div_group = next_div_g;
            block_div_wave = next_div_w;
            block_ever_div_group = next_ever_g;
            block_ever_div_wave = next_ever_w;
            if same {
                settled = true;
                break;
            }
        }
        if !settled {
            return Uniformity::none(n_blocks, n_insts);
        }
        Uniformity {
            val_group,
            val_wave,
            block_div_group,
            block_div_wave,
            block_ever_div_group,
            block_ever_div_wave,
        }
    }

    /// A raw buffer of the host's tables (slots, shifts, strides): the same for the whole run.
    fn is_host_table_handle(&self, h: V) -> bool {
        let V::Inst(a) = h else { return false };
        let Op::Call(fa, a_args) = &self.insts[a as usize].op else {
            return false;
        };
        if self.funcs.get(*fa as usize).is_none_or(|func| func.name != "dx.op.annotateHandle") {
            return false;
        }
        let Some(&V::Inst(b)) = a_args.get(1) else {
            return false;
        };
        let Op::Call(fb, b_args) = &self.insts[b as usize].op else {
            return false;
        };
        if self.funcs.get(*fb as usize).is_none_or(|func| func.name != "dx.op.createHandleFromBinding") {
            return false;
        }
        let Some(&V::Const(bind)) = b_args.get(1) else {
            return false;
        };
        let Const::Aggregate(fields) = &self.consts[bind as usize].1 else {
            return false;
        };
        let field = |n: usize| match self.consts[*fields.get(n)? as usize].1 {
            Const::Int(x) => Some(x as u64 & 0xffff_ffff),
            _ => None,
        };
        let tables = [SLOT_TABLES, SLOT_SHIFTS, SLOT_STRIDES].map(u64::from);
        field(0).is_some_and(|s| tables.contains(&s))
            && field(2) == Some(u64::from(ROOT_CBV_SPACE))
            && field(3) == Some(0)
    }

    /// Whether instruction `i` is alike in the group and in the wave, given what is for its
    /// operands (`g`, `w`).
    fn inst_uniformity(&self, i: u32, g: &[bool], w: &[bool], single_wave_group: bool) -> (bool, bool) {
        let is_g = |v: V| match v {
            V::Const(_) | V::Global(_) | V::Func(_) => true,
            V::Inst(k) => g[k as usize],
        };
        let is_w = |v: V| match v {
            V::Const(_) | V::Global(_) | V::Func(_) => true,
            V::Inst(k) => w[k as usize],
        };
        let all_g = |op: &Op| {
            let mut ok = true;
            for_each_operand(op, |v| ok &= is_g(v));
            ok
        };
        let all_w = |op: &Op| {
            let mut ok = true;
            for_each_operand(op, |v| ok &= is_w(v));
            ok
        };
        let op = &self.insts[i as usize].op;
        let (ug, uw) = match op {
            Op::Bin(..) | Op::Cast(..) | Op::Cmp(..) | Op::Select(..) | Op::Extract(..) | Op::Gep(..) => {
                (all_g(op), all_w(op))
            }
            Op::Load(p) if self.is_const_global_ptr(*p) => (is_g(*p), is_w(*p)),
            Op::Call(f, args) => {
                let name = self.dx_name(*f);
                let opcode = self.call_opcode(args);
                if (name.starts_with("groupId") && opcode == Some(DXOP_GROUP_ID)) || name == "waveGetLaneCount" {
                    (true, true)
                } else if (name.starts_with("cbufferLoadLegacy")
                    && args.len() == 3
                    && opcode == Some(DXOP_CBUFFER_LOAD_LEGACY))
                    || (name == "getDimensions" && opcode == Some(DXOP_GET_DIMENSIONS))
                    || (name == "createHandleFromBinding" && opcode == Some(DXOP_CREATE_HANDLE_BINDING))
                    || (name == "createHandleFromHeap" && opcode == Some(DXOP_CREATE_HANDLE_HEAP))
                    || (name == "annotateHandle" && opcode == Some(DXOP_ANNOTATE_HANDLE))
                    || ((name.starts_with("unary")
                        || name.starts_with("binary")
                        || name.starts_with("tertiary")
                        || name.starts_with("quaternary")
                        || name.starts_with("legacyF")
                        || name.starts_with("dot")
                        || name == "makeDouble.f64"
                        || name == "splitDouble.f64"
                        || name.starts_with("isSpecialFloat"))
                        && self.funcs.get(*f as usize).is_some_and(|func| func.attr == Some(super::Attr::ReadNone)))
                {
                    (all_g(op), all_w(op))
                } else if name.starts_with("rawBufferLoad")
                    && args.len() >= 3
                    && opcode == Some(DXOP_RAW_BUFFER_LOAD)
                    && !self.is_uav_handle(args[1])
                {
                    // A read-only buffer at an address alike in the wave reads the same in
                    // its lanes; the host's tables are the same for the whole group.
                    let g_ok = self.is_host_table_handle(args[1]) && is_g(args[1]) && is_g(args[2]);
                    let w_ok = is_w(args[1]) && is_w(args[2]);
                    (g_ok, w_ok)
                } else if (name.starts_with("waveReadLaneFirst")
                    && args.len() == 2
                    && opcode == Some(DXOP_WAVE_READ_LANE_FIRST))
                    || (name == "waveActiveBallot" && opcode == Some(DXOP_WAVE_ACTIVE_BALLOT))
                    || (name == "waveAnyTrue" && opcode == Some(DXOP_WAVE_ANY_TRUE))
                    || (name.starts_with("waveActiveOp") && opcode == Some(DXOP_WAVE_ACTIVE_OP))
                    || (name.starts_with("waveActiveBit") && opcode == Some(DXOP_WAVE_ACTIVE_BIT))
                {
                    // The same in the lanes of the wave that run it (not in other waves).
                    (false, true)
                } else if name.starts_with("waveReadLaneAt") && args.len() == 3 && opcode == Some(DXOP_WAVE_READ_LANE_AT)
                {
                    (false, is_w(args[2]))
                } else {
                    (false, false)
                }
            }
            _ => (false, false),
        };
        (ug || (single_wave_group && uw), uw || ug)
    }

    /// Removes the instructions flagged in `removed` or replaced in `repl`, and rewrites the
    /// operands and branch conditions of the others.
    fn apply_rewrites(&mut self, repl: &[Option<V>], removed: &[bool]) {
        for blk in &mut self.blocks {
            blk.phis.retain(|&p| repl[p as usize].is_none() && !removed[p as usize]);
            blk.body.retain(|&i| repl[i as usize].is_none() && !removed[i as usize]);
            if let Some(Term::CondBr(c, t, f)) = blk.term {
                blk.term = Some(Term::CondBr(resolve(repl, c), t, f));
            }
        }
        let (blocks, insts) = (&self.blocks, &mut self.insts);
        for blk in blocks {
            for &i in blk.phis.iter().chain(&blk.body) {
                map_operands(&mut insts[i as usize].op, |v| resolve(repl, v));
            }
        }
    }

    /// A bound of the integer `v` taken as unsigned, where its form shows one.
    fn max_value(&self, v: V, depth: u32) -> Option<u64> {
        if let Some((_, k)) = self.int_k(v) {
            return Some(k);
        }
        let V::Inst(i) = v else { return None };
        let depth = depth.checked_sub(1)?;
        let bits = self.int_bits(self.insts[i as usize].ty)?;
        match self.insts[i as usize].op {
            Op::Bin(Bin::And, a, b) => match (self.max_value(a, depth), self.max_value(b, depth)) {
                (Some(x), Some(y)) => Some(x.min(y)),
                (Some(x), None) | (None, Some(x)) => Some(x),
                (None, None) => None,
            },
            Op::Bin(Bin::LShr, a, s) => {
                let (_, s) = self.int_k(s)?;
                (s < u64::from(bits)).then(|| self.max_value(a, depth).unwrap_or(mask(bits)) >> s)
            }
            Op::Cast(Cast::ZExt, a) => {
                self.max_value(a, depth).or_else(|| self.int_bits(self.type_of(a)).map(mask))
            }
            Op::Select(_, a, b) => Some(self.max_value(a, depth)?.max(self.max_value(b, depth)?)),
            _ => None,
        }
    }

    // =========================================================================
    // Wave split
    // =========================================================================

    /// Wave operations of values alike in the wave, and cross-half exchanges of values alike
    /// in the group.
    pub(super) fn pass_wavesplit(&mut self, ctx: &OptContext) -> bool {
        if self.blocks.is_empty() {
            return false;
        }
        let tree = self.dominator_tree();
        let unif = self.uniformity(&tree, ctx);
        let n_insts = self.insts.len();
        let mut repl: Vec<Option<V>> = vec![None; n_insts];
        let mut removed = vec![false; n_insts];
        let mut changed = false;
        let full_wave_dwords = ctx.full_wave_dwords();

        // (What is alike is known of the values as the program has them: a replaced
        // operand is checked as it was, and its replacement holds the same in each lane.)
        let is_wave_unif = |v: V| match v {
            V::Const(_) | V::Global(_) | V::Func(_) => true,
            V::Inst(k) => unif.val_wave[k as usize],
        };
        let is_group_unif = |v: V| match v {
            V::Const(_) | V::Global(_) | V::Func(_) => true,
            V::Inst(k) => unif.val_group[k as usize],
        };

        // Step 1: wave operations of values alike in the wave. A ballot's `Extract`s fold
        // with it (ballot -> (condition, dword 0, dword 1)).
        let mut ballot_zero: HashSet<u32> = HashSet::new();
        let mut ballot_full: BTreeMap<u32, (V, u32, u32)> = BTreeMap::new();
        let mut ballot_from_live: BTreeMap<u32, (V, V)> = BTreeMap::new();

        for &b in &tree.order {
            // The ballot of `true` earlier in the block: the lanes running it.
            let mut live_true_ballot: Option<V> = None;
            let body = self.blocks[b].body.clone();
            for i in body {
                let op = self.insts[i as usize].op.clone();
                match op {
                    Op::Call(f, args) => {
                        let name = self.dx_name(f);
                        let opcode = self.call_opcode(&args);
                        if (name.starts_with("waveReadLaneFirst")
                            && args.len() == 2
                            && opcode == Some(DXOP_WAVE_READ_LANE_FIRST))
                            || (name.starts_with("waveReadLaneAt")
                                && args.len() == 3
                                && opcode == Some(DXOP_WAVE_READ_LANE_AT))
                            || (name == "waveAnyTrue" && args.len() == 2 && opcode == Some(DXOP_WAVE_ANY_TRUE))
                            || (name.starts_with("waveActiveBit")
                                && args.len() == 3
                                && opcode == Some(DXOP_WAVE_ACTIVE_BIT)
                                && matches!(self.int_k(args[2]), Some((_, 0 | 1))))
                            || (name.starts_with("waveActiveOp")
                                && args.len() == 4
                                && opcode == Some(DXOP_WAVE_ACTIVE_OP)
                                && matches!(self.int_k(args[2]), Some((_, 2 | 3))))
                        {
                            // first lane, a lane, any, AND, OR, MIN, MAX of what every lane
                            // holds: what it holds
                            if is_wave_unif(args[1]) {
                                repl[i as usize] = Some(resolve(&repl, args[1]));
                                changed = true;
                            }
                        } else if name == "waveActiveBallot"
                            && args.len() == 2
                            && opcode == Some(DXOP_WAVE_ACTIVE_BALLOT)
                        {
                            let p = resolve(&repl, args[1]);
                            if self.int_k(p).is_some_and(|(_, k)| k == 0) {
                                ballot_zero.insert(i);
                            } else if is_wave_unif(args[1]) {
                                if !unif.block_ever_div_wave[b]
                                    && let Some((d0, d1)) = full_wave_dwords
                                {
                                    ballot_full.insert(i, (p, d0, d1));
                                } else if self.int_k(p).is_some_and(|(_, k)| k != 0) {
                                    live_true_ballot = Some(V::Inst(i));
                                } else if let Some(live_b) = live_true_ballot {
                                    ballot_from_live.insert(i, (p, live_b));
                                }
                            }
                        } else if self.funcs.get(f as usize).is_none_or(|func| {
                            super::opt::effect(func) == super::opt::Effect::Writes
                        }) {
                            // (a discard or demote changes the lanes that run)
                            live_true_ballot = None;
                        }
                    }
                    Op::Extract(agg, lane) => {
                        let agg = resolve(&repl, agg);
                        if let V::Inst(bi) = agg {
                            if ballot_zero.contains(&bi) {
                                let z = self.i32(0);
                                repl[i as usize] = Some(z);
                                changed = true;
                            } else if let Some(&(p, d0, d1)) = ballot_full.get(&bi) {
                                let mask_word = match lane {
                                    0 => d0,
                                    1 => d1,
                                    _ => 0,
                                };
                                if mask_word == 0 {
                                    let z = self.i32(0);
                                    repl[i as usize] = Some(z);
                                } else if self.int_k(p).is_some_and(|(_, k)| k != 0) {
                                    let k = self.i32(mask_word);
                                    repl[i as usize] = Some(k);
                                } else {
                                    let k = self.i32(mask_word);
                                    let z = self.i32(0);
                                    self.insts[i as usize].op = Op::Select(p, k, z);
                                }
                                changed = true;
                            }
                        }
                    }
                    _ => {}
                }
            }
        }

        // The `Extract`s of a ballot of a condition alike in the wave after a ballot of
        // `true` in the same block: `Select(condition, Extract(ballot of true), 0)`.
        if !ballot_from_live.is_empty() {
            for &b in &tree.order {
                let old_body = std::mem::take(&mut self.blocks[b].body);
                let mut new_body = Vec::with_capacity(old_body.len());
                for i in old_body {
                    if let Op::Extract(agg, lane) = self.insts[i as usize].op
                        && let V::Inst(bi) = resolve(&repl, agg)
                        && let Some(&(p, live_b)) = ballot_from_live.get(&bi)
                    {
                        let ty = self.insts[i as usize].ty;
                        let ext_id = self.insts.len() as u32;
                        self.insts.push(super::Inst { ty, op: Op::Extract(live_b, lane) });
                        repl.push(None);
                        removed.push(false);
                        let z = self.i32(0);
                        self.insts[i as usize].op = Op::Select(p, V::Inst(ext_id), z);
                        new_body.push(ext_id);
                        new_body.push(i);
                        changed = true;
                        continue;
                    }
                    new_body.push(i);
                }
                self.blocks[b].body = new_body;
            }
        }

        // Step 2: the exchange between the two host waves of a console wave
        // (`lower.rs` `exchange_halves`) of a value the whole group holds, in a block every
        // thread of the group runs:
        //   store(lds[pair + half], mine)   pair: the console wave's two exchange dwords
        //   barrier(SYNC | TGSM)
        //   lo = load(lds[pair]); hi = load(lds[pair + 1])
        //   barrier(SYNC | TGSM)
        // Each half stores `mine` to its dword, so both dwords hold it: `lo` and `hi` are
        // `mine`. Only for a group of whole console waves (each has both halves). The
        // barriers order the exchange dwords alone (the lowering keeps the program's own
        // group memory in order with barriers of its own, `lds_left_out`) and every thread
        // runs them, so every thread leaves them out. The store goes too where every read of
        // the exchange dwords is one of such an exchange (each writes both dwords before it
        // reads them, so a store left out is never read); elsewhere it stays, with the
        // barrier after it, and only the barrier before the reads goes.
        let (title, total) = (ctx.title_lds_dwords, ctx.total_lds_dwords);
        if ctx.is_compute && total > title && ctx.threads_total().is_multiple_of(64) && ctx.threads_total() > 0 {
            let mut found: Vec<Exchange> = Vec::new();
            let mut matched_loads: HashSet<u32> = HashSet::new();
            for &b in &tree.order {
                let body = &self.blocks[b].body;
                let mut pos = 0usize;
                while pos < body.len() {
                    match self.exchange_at(body, pos, title, total) {
                        Some((x, next)) => {
                            matched_loads.insert(x.lo);
                            matched_loads.insert(x.hi);
                            let mine = x.mine;
                            if !unif.block_div_group[b] && is_group_unif(mine) {
                                found.push(x);
                            }
                            pos = next;
                        }
                        None => pos += 1,
                    }
                }
            }
            if !found.is_empty() {
                // Every read of the exchange dwords is one of an exchange.
                let only_exchanges = tree.order.iter().all(|&b| {
                    self.blocks[b].body.iter().all(|&i| match self.insts[i as usize].op {
                        Op::Load(p) => {
                            matched_loads.contains(&i)
                                || !self.is_lds_ptr(p)
                                || self.lds_gep_index(p).is_some_and(|idx| !self.exchange_based(idx, title, total, 2))
                        }
                        Op::AtomicRmw(_, p, _) | Op::CmpXchg(p, _, _) => {
                            !self.is_lds_ptr(p)
                                || self.lds_gep_index(p).is_some_and(|idx| !self.exchange_based(idx, title, total, 2))
                        }
                        _ => true,
                    })
                });
                for x in found {
                    let mine = resolve(&repl, x.mine);
                    repl[x.lo as usize] = Some(mine);
                    repl[x.hi as usize] = Some(mine);
                    removed[x.bar1 as usize] = true;
                    if only_exchanges {
                        removed[x.store as usize] = true;
                        removed[x.bar2 as usize] = true;
                    }
                    changed = true;
                }
            }
        }

        if changed {
            self.apply_rewrites(&repl, &removed);
        }
        changed
    }

    /// The exchange (`exchange_halves`) whose store is `body[pos]`, and the position after it.
    fn exchange_at(&self, body: &[u32], pos: usize, title: u32, total: u32) -> Option<(Exchange, usize)> {
        let st_i = body[pos];
        let Op::Store(st_ptr, mine) = self.insts[st_i as usize].op else {
            return None;
        };
        if !self.is_lds_ptr(st_ptr) {
            return None;
        }
        let pair_val = self.exchange_store_pair(st_ptr, title, total)?;
        let mut k = pos + 1;
        let (mut bar1, mut lo, mut hi) = (None, None, None);
        while k < body.len() && k <= pos + 16 {
            let cur = body[k];
            if let Some(m) = self.barrier_mode(cur) {
                if m != (BARRIER_SYNC | BARRIER_TGSM) {
                    return None;
                }
                if bar1.is_none() {
                    bar1 = Some(cur);
                } else if let (Some(bar1), Some(lo), Some(hi)) = (bar1, lo, hi) {
                    let x = Exchange { store: st_i, mine, bar1, lo, hi, bar2: cur };
                    return Some((x, k + 1));
                } else {
                    return None;
                }
            } else if let Op::Load(lp) = self.insts[cur as usize].op {
                if bar1.is_none() || !self.is_lds_ptr(lp) {
                    return None;
                }
                if lo.is_none() && self.lds_gep_index(lp) == Some(pair_val) {
                    lo = Some(cur);
                } else if hi.is_none() && self.is_index_plus_one(self.lds_gep_index(lp), pair_val) {
                    hi = Some(cur);
                } else {
                    return None;
                }
            } else if !matches!(self.insts[cur as usize].op, Op::Gep(..) | Op::Bin(Bin::Add, ..)) {
                // (only the address arithmetic of the loads)
                return None;
            }
            k += 1;
        }
        None
    }

    fn lds_gep_index(&self, ptr: V) -> Option<V> {
        let V::Inst(i) = ptr else { return None };
        let Op::Gep(_, base, idx) = &self.insts[i as usize].op else {
            return None;
        };
        if !self.is_lds_ptr(*base) || idx.len() != 2 {
            return None;
        }
        Some(idx[1])
    }

    /// For a store to `lds[pair + half]`, with `pair` a constant exchange dword in
    /// `title..total` plus a value and `half` 0 or 1: `pair`.
    fn exchange_store_pair(&self, st_ptr: V, title: u32, total: u32) -> Option<V> {
        let idx = self.lds_gep_index(st_ptr)?;
        let V::Inst(add_i) = idx else { return None };
        let Op::Bin(Bin::Add, a, b) = self.insts[add_i as usize].op else {
            return None;
        };
        let in_area = |k: u64| (u64::from(title)..u64::from(total)).contains(&k);
        let is_pair = |p: V| -> bool {
            let V::Inst(pi) = p else { return false };
            match self.insts[pi as usize].op {
                Op::Bin(Bin::Add, x, y) => {
                    self.int_k(x).is_some_and(|(_, k)| in_area(k)) || self.int_k(y).is_some_and(|(_, k)| in_area(k))
                }
                _ => false,
            }
        };
        let half_ok = |h: V| self.max_value(h, 4).is_some_and(|m| m <= 1);
        if is_pair(a) && half_ok(b) {
            Some(a)
        } else if is_pair(b) && half_ok(a) {
            Some(b)
        } else {
            None
        }
    }

    /// Whether the group memory index `idx` may be one of the exchange dwords: a constant in
    /// `title..total` added to it (at most `depth` additions down).
    fn exchange_based(&self, idx: V, title: u32, total: u32, depth: u32) -> bool {
        if let Some((_, k)) = self.int_k(idx) {
            return (u64::from(title)..u64::from(total)).contains(&k);
        }
        let V::Inst(i) = idx else { return false };
        match self.insts[i as usize].op {
            Op::Bin(Bin::Add, a, b) => {
                [a, b].iter().any(|&x| self.int_k(x).is_some_and(|(_, k)| (u64::from(title)..u64::from(total)).contains(&k)))
                    || (depth > 0
                        && [a, b].iter().any(|&x| matches!(x, V::Inst(_)) && self.exchange_based(x, title, total, depth - 1)))
            }
            _ => false,
        }
    }

    fn is_index_plus_one(&self, idx: Option<V>, base: V) -> bool {
        let Some(V::Inst(i)) = idx else { return false };
        if let Op::Bin(Bin::Add, a, b) = self.insts[i as usize].op {
            if (a == base && self.int_k(b).is_some_and(|(_, k)| k == 1))
                || (b == base && self.int_k(a).is_some_and(|(_, k)| k == 1))
            {
                return true;
            }
            // (x + k) + 1 folded to x + (k + 1)
            let split_const = |x: V, y: V| -> Option<(V, u64)> {
                if let Some((_, k)) = self.int_k(y) {
                    Some((x, k))
                } else {
                    self.int_k(x).map(|(_, k)| (y, k))
                }
            };
            if let V::Inst(bi) = base
                && let Op::Bin(Bin::Add, ba, bb) = self.insts[bi as usize].op
                && let (Some((iv, ik)), Some((bv, bk))) = (split_const(a, b), split_const(ba, bb))
            {
                return iv == bv && ik == bk.wrapping_add(1);
            }
        }
        false
    }

    // =========================================================================
    // Ranges
    // =========================================================================

    /// Unsigned comparisons and `UMin`/`UMax` the ranges of their operands settle, over a
    /// walk of the dominator tree (a block entered from one branch knows its condition).
    pub(super) fn pass_ldsrange(&mut self, ctx: &OptContext) -> bool {
        if self.blocks.is_empty() {
            return false;
        }
        let tree = self.dominator_tree();
        let n_insts = self.insts.len();
        let mut repl: Vec<Option<V>> = vec![None; n_insts];
        let mut changed = false;

        let threads = ctx.threads;
        // (a wave has at most 128 lanes where the program requires no size)
        let max_wave = u64::from(ctx.wave_size.unwrap_or(128));

        // The ranges of the values of the blocks that dominate the one walked.
        let mut ranges: HashMap<V, URange> = HashMap::new();
        let yes = self.bool(true);
        let no = self.bool(false);

        enum Step {
            Enter(usize),
            Leave(Vec<(V, Option<URange>)>),
        }
        let mut steps = vec![Step::Enter(0)];

        while let Some(step) = steps.pop() {
            let b = match step {
                Step::Enter(b) => b,
                Step::Leave(undo) => {
                    for (v, old) in undo.into_iter().rev() {
                        match old {
                            Some(r) => {
                                ranges.insert(v, r);
                            }
                            None => {
                                ranges.remove(&v);
                            }
                        }
                    }
                    continue;
                }
            };

            let mut undo: Vec<(V, Option<URange>)> = Vec::new();

            // Entered from one branch alone: its condition holds here and below (not the
            // entry, which the program also enters from nowhere).
            if b != 0
                && let [p] = tree.preds[b][..]
                && let Some(Term::CondBr(c, t, f)) = self.blocks[p].term
                && t != f
            {
                self.refine_from_cond(c, b == t, &mut ranges, &mut undo, 4);
            }

            let mut set_range = |ranges: &mut HashMap<V, URange>, v: V, r: URange| {
                let prev = ranges.insert(v, r);
                undo.push((v, prev));
            };

            // Joins: the union of what comes in when all of it is known (values of the
            // blocks above); joins of a loop's back edge stay whole.
            let phis = self.blocks[b].phis.clone();
            for p in phis {
                let Some(bits) = self.int_bits(self.insts[p as usize].ty) else {
                    continue;
                };
                let Op::Phi(inc) = &self.insts[p as usize].op else {
                    continue;
                };
                let mut acc: Option<URange> = None;
                let mut all_known = !inc.is_empty();
                for &(v, _) in inc {
                    let v = resolve(&repl, v);
                    if let Some(r) = self.range_of(v, &ranges) {
                        acc = Some(match acc {
                            None => r,
                            Some(a) => a.union(r),
                        });
                    } else {
                        all_known = false;
                        break;
                    }
                }
                let r = if all_known { acc.unwrap_or_else(|| URange::full(bits)) } else { URange::full(bits) };
                set_range(&mut ranges, V::Inst(p), r);
            }

            let body = self.blocks[b].body.clone();
            for i in body {
                let inst_ty = self.insts[i as usize].ty;
                let op = self.insts[i as usize].op.clone();
                match op {
                    Op::Cmp(p, a, b_val) if (pred::EQ..=pred::IULE).contains(&p) => {
                        let (a, b_val) = (resolve(&repl, a), resolve(&repl, b_val));
                        if let (Some(ra), Some(rb)) = (self.range_of(a, &ranges), self.range_of(b_val, &ranges))
                            && let Some(holds) = eval_ucmp_range(p, ra, rb)
                        {
                            repl[i as usize] = Some(if holds { yes } else { no });
                            changed = true;
                            continue;
                        }
                    }
                    Op::Call(f, ref args) if self.dx_name(f) == "binary.i32" && args.len() == 3 => {
                        let opcode = self.call_opcode(args);
                        let a = resolve(&repl, args[1]);
                        let b_val = resolve(&repl, args[2]);
                        if let (Some(ra), Some(rb)) = (self.range_of(a, &ranges), self.range_of(b_val, &ranges)) {
                            let pick = match opcode {
                                Some(DXOP_UMIN) if ra.hi <= rb.lo => Some(a),
                                Some(DXOP_UMIN) if rb.hi <= ra.lo => Some(b_val),
                                Some(DXOP_UMAX) if ra.lo >= rb.hi => Some(a),
                                Some(DXOP_UMAX) if rb.lo >= ra.hi => Some(b_val),
                                _ => None,
                            };
                            if let Some(v) = pick {
                                repl[i as usize] = Some(v);
                                changed = true;
                                continue;
                            }
                        }
                    }
                    _ => {}
                }
                if let Some(bits) = self.int_bits(inst_ty) {
                    let r = self.compute_inst_range(i, bits, &repl, &ranges, threads, max_wave);
                    set_range(&mut ranges, V::Inst(i), r);
                }
            }

            steps.push(Step::Leave(undo));
            for &c in tree.children[b].iter().rev() {
                steps.push(Step::Enter(c));
            }
        }

        if changed {
            let removed = vec![false; n_insts];
            self.apply_rewrites(&repl, &removed);
        }
        changed
    }

    fn range_of(&self, v: V, ranges: &HashMap<V, URange>) -> Option<URange> {
        if let Some((bits, k)) = self.int_k(v) {
            return Some(URange::constant(bits, k));
        }
        ranges.get(&v).copied()
    }

    /// Narrows the ranges of what `cond` compares with a constant, where it is `holds`.
    fn refine_from_cond(
        &self,
        cond: V,
        holds: bool,
        ranges: &mut HashMap<V, URange>,
        undo: &mut Vec<(V, Option<URange>)>,
        depth: u32,
    ) {
        if depth == 0 {
            return;
        }
        let V::Inst(i) = cond else { return };
        match self.insts[i as usize].op {
            Op::Bin(Bin::And, a, b) if holds => {
                self.refine_from_cond(a, true, ranges, undo, depth - 1);
                self.refine_from_cond(b, true, ranges, undo, depth - 1);
            }
            Op::Bin(Bin::Or, a, b) if !holds => {
                self.refine_from_cond(a, false, ranges, undo, depth - 1);
                self.refine_from_cond(b, false, ranges, undo, depth - 1);
            }
            Op::Cmp(p, a, b) if (pred::EQ..=pred::IULE).contains(&p) => {
                let eff_p = if holds { p } else { invert_ucmp(p) };
                let (var, k_bits, k, pred_eff) = match (self.int_k(a), self.int_k(b)) {
                    (None, Some((bits, k))) => (a, bits, k, eff_p),
                    (Some((bits, k)), None) => (b, bits, k, swap_ucmp(eff_p)),
                    _ => return,
                };
                let cur = self.range_of(var, ranges).unwrap_or_else(|| URange::full(k_bits));
                let refined = match pred_eff {
                    pred::IULT if k > 0 => cur.intersect(URange::interval(k_bits, 0, k - 1)),
                    pred::IULE => cur.intersect(URange::interval(k_bits, 0, k)),
                    pred::IUGE => cur.intersect(URange::interval(k_bits, k, mask(k_bits))),
                    pred::IUGT if k < mask(k_bits) => cur.intersect(URange::interval(k_bits, k + 1, mask(k_bits))),
                    pred::EQ => cur.intersect(URange::constant(k_bits, k)),
                    _ => None,
                };
                if let Some(nr) = refined
                    && nr != cur
                {
                    let prev = ranges.insert(var, nr);
                    undo.push((var, prev));
                }
            }
            _ => {}
        }
    }

    /// The range of the integer instruction `i` of `bits` bits from its operands'.
    fn compute_inst_range(
        &self,
        i: u32,
        bits: u32,
        repl: &[Option<V>],
        ranges: &HashMap<V, URange>,
        threads: Option<[u32; 3]>,
        max_wave: u64,
    ) -> URange {
        let full = URange::full(bits);
        let get = |v: V| -> URange {
            let v = resolve(repl, v);
            self.range_of(v, ranges).unwrap_or_else(|| URange::full(self.int_bits(self.type_of(v)).unwrap_or(bits)))
        };
        let m = mask(bits);
        match &self.insts[i as usize].op {
            Op::Bin(op, a, b) => {
                let (ra, rb) = (get(*a), get(*b));
                match op {
                    Bin::Add => {
                        if u128::from(ra.hi) + u128::from(rb.hi) <= u128::from(m) {
                            URange::interval(bits, ra.lo + rb.lo, ra.hi + rb.hi)
                        } else {
                            full
                        }
                    }
                    Bin::Sub => {
                        if ra.lo >= rb.hi {
                            URange::interval(bits, ra.lo - rb.hi, ra.hi - rb.lo)
                        } else {
                            full
                        }
                    }
                    Bin::Mul => {
                        if u128::from(ra.hi) * u128::from(rb.hi) <= u128::from(m) {
                            URange::interval(bits, ra.lo * rb.lo, ra.hi * rb.hi)
                        } else {
                            full
                        }
                    }
                    Bin::And => {
                        let kz = (ra.known_zeros | rb.known_zeros) & m;
                        let ko = ra.known_ones & rb.known_ones & m;
                        let max_by_bits = m & !kz;
                        let hi = ra.hi.min(rb.hi).min(max_by_bits);
                        let lo = ko.min(hi);
                        URange { bits, lo, hi, known_zeros: kz | known_zeros_from_hi(bits, hi), known_ones: ko }
                    }
                    Bin::Or => {
                        let pos_a = m & !ra.known_zeros;
                        let pos_b = m & !rb.known_zeros;
                        if (pos_a & pos_b) == 0 {
                            // no bit in both: the sum
                            URange {
                                bits,
                                lo: ra.lo.saturating_add(rb.lo).min(m),
                                hi: ra.hi.saturating_add(rb.hi).min(m),
                                known_zeros: (ra.known_zeros & rb.known_zeros) & m,
                                known_ones: (ra.known_ones | rb.known_ones) & m,
                            }
                        } else {
                            let kz = (ra.known_zeros & rb.known_zeros) & m;
                            let ko = (ra.known_ones | rb.known_ones) & m;
                            let hi = m & !kz;
                            let lo = ra.lo.max(rb.lo).max(ko).min(hi);
                            URange { bits, lo, hi, known_zeros: kz, known_ones: ko }
                        }
                    }
                    Bin::Shl => {
                        if rb.lo == rb.hi && rb.lo < u64::from(bits) {
                            let s = rb.lo as u32;
                            let low_zeros = if s == 0 { 0 } else { (1u64 << s) - 1 };
                            if (u128::from(ra.hi) << s) <= u128::from(m) {
                                let lo = ra.lo << s;
                                let hi = ra.hi << s;
                                URange {
                                    bits,
                                    lo,
                                    hi,
                                    known_zeros: ((ra.known_zeros << s) | low_zeros | known_zeros_from_hi(bits, hi)) & m,
                                    known_ones: (ra.known_ones << s) & m,
                                }
                            } else {
                                URange {
                                    bits,
                                    lo: 0,
                                    hi: m & !low_zeros,
                                    known_zeros: ((ra.known_zeros << s) | low_zeros) & m,
                                    known_ones: (ra.known_ones << s) & m,
                                }
                            }
                        } else {
                            full
                        }
                    }
                    Bin::LShr => {
                        if rb.lo == rb.hi && rb.lo < u64::from(bits) {
                            let s = rb.lo as u32;
                            let lo = ra.lo >> s;
                            let hi = ra.hi >> s;
                            let high_zeros = m & !(m >> s);
                            URange {
                                bits,
                                lo,
                                hi,
                                known_zeros: ((ra.known_zeros >> s) | high_zeros | known_zeros_from_hi(bits, hi)) & m,
                                known_ones: (ra.known_ones >> s) & m,
                            }
                        } else {
                            URange::interval(bits, 0, ra.hi)
                        }
                    }
                    Bin::UDiv if rb.lo >= 1 => URange::interval(bits, ra.lo / rb.hi, ra.hi / rb.lo),
                    Bin::URem if rb.lo >= 1 => URange::interval(bits, 0, ra.hi.min(rb.hi.saturating_sub(1))),
                    _ => full,
                }
            }
            Op::Cast(Cast::ZExt, x) => {
                let rx = get(*x);
                URange::interval(bits, rx.lo, rx.hi)
            }
            Op::Cast(Cast::Trunc, x) => {
                let rx = get(*x);
                if rx.hi <= m { URange::interval(bits, rx.lo, rx.hi) } else { full }
            }
            Op::Select(c, t, f) => {
                let mut rt = get(*t);
                let mut rf = get(*f);
                // a clamp: `select (x < K), x, other` (and the like)
                let c = resolve(repl, *c);
                let (t_r, f_r) = (resolve(repl, *t), resolve(repl, *f));
                if let V::Inst(ci) = c
                    && let Op::Cmp(p, ca, cb) = self.insts[ci as usize].op
                    && (pred::IUGT..=pred::IULE).contains(&p)
                    && let Some((_, k)) = self.int_k(cb)
                {
                    let ca = resolve(repl, ca);
                    if ca == t_r {
                        if p == pred::IULT && k > 0 {
                            rt.hi = rt.hi.min(k - 1);
                            rt.lo = rt.lo.min(rt.hi);
                        } else if p == pred::IULE {
                            rt.hi = rt.hi.min(k);
                            rt.lo = rt.lo.min(rt.hi);
                        }
                    }
                    if ca == f_r {
                        if p == pred::IUGE && k > 0 {
                            rf.hi = rf.hi.min(k - 1);
                            rf.lo = rf.lo.min(rf.hi);
                        } else if p == pred::IUGT {
                            rf.hi = rf.hi.min(k);
                            rf.lo = rf.lo.min(rf.hi);
                        }
                    }
                }
                rt.union(rf)
            }
            Op::Call(f, args) => {
                let name = self.dx_name(*f);
                let opcode = self.call_opcode(args);
                if name == "flattenedThreadIdInGroup.i32" && opcode == Some(DXOP_FLATTENED_TID) {
                    if let Some(t) = threads {
                        let total = u64::from(t[0]) * u64::from(t[1]) * u64::from(t[2]);
                        if total >= 1 {
                            return URange::interval(bits, 0, (total - 1).min(m));
                        }
                    }
                } else if name == "threadIdInGroup.i32"
                    && opcode == Some(DXOP_THREAD_ID_IN_GROUP)
                    && let Some(t) = threads
                    && let Some((_, comp)) = args.get(1).and_then(|&v| self.int_k(v))
                    && (comp as usize) < 3
                {
                    let dim = u64::from(t[comp as usize]);
                    if dim >= 1 {
                        return URange::interval(bits, 0, (dim - 1).min(m));
                    }
                } else if name == "waveGetLaneIndex" && opcode == Some(DXOP_WAVE_LANE_INDEX) {
                    return URange::interval(bits, 0, max_wave.saturating_sub(1).min(m));
                } else if name == "binary.i32" && args.len() == 3 {
                    let ra = get(args[1]);
                    let rb = get(args[2]);
                    if opcode == Some(DXOP_UMIN) {
                        return URange::interval(bits, ra.lo.min(rb.lo), ra.hi.min(rb.hi));
                    }
                    if opcode == Some(DXOP_UMAX) {
                        return URange::interval(bits, ra.lo.max(rb.lo), ra.hi.max(rb.hi));
                    }
                } else if name == "unaryBits.i32" && args.len() == 2 && opcode == Some(DXOP_COUNTBITS) {
                    return URange::interval(bits, 0, 32);
                }
                full
            }
            _ => full,
        }
    }

    // =========================================================================
    // Loop hoisting of handles, constant reads and their addresses
    // =========================================================================

    /// Moves handles, size queries, constant buffer reads and the address arithmetic of
    /// values the wave holds alike out of loops, into the one block before the loop, where
    /// every lane that enters the loop runs them anyway with the same operands.
    pub(super) fn pass_deschoist(&mut self, ctx: &OptContext) -> bool {
        if self.blocks.is_empty() {
            return false;
        }
        let tree = self.dominator_tree();
        let rpo = rpo_of(&tree, self.blocks.len());
        let loops = self.d2_natural_loops(&tree, &rpo);
        if loops.is_empty() {
            return false;
        }
        let effects = self.effects();
        let unif = self.uniformity(&tree, ctx);

        let mut def_block = vec![usize::MAX; self.insts.len()];
        for &b in &tree.order {
            for &i in self.blocks[b].phis.iter().chain(&self.blocks[b].body) {
                def_block[i as usize] = b;
            }
        }

        let mut changed = false;
        for lp in &loops {
            let Some(pre) = lp.preheader else {
                continue;
            };
            // Registers: the values made before the loop and read in it.
            let mut live_in: HashSet<u32> = HashSet::new();
            let outside = |u: u32| def_block[u as usize] != usize::MAX && !lp.inside[def_block[u as usize]];
            for &b in &lp.members {
                for &i in self.blocks[b].phis.iter().chain(&self.blocks[b].body) {
                    for_each_operand(&self.insts[i as usize].op, |v| {
                        if let V::Inst(u) = v
                            && outside(u)
                        {
                            live_in.insert(u);
                        }
                    });
                }
                if let Some(Term::CondBr(V::Inst(u), ..)) = self.blocks[b].term
                    && outside(u)
                {
                    live_in.insert(u);
                }
            }
            if live_in.len() > MAX_LOOP_LIVE_IN {
                continue;
            }
            let loop_insts: usize = lp.members.iter().map(|&b| self.blocks[b].body.len()).sum();
            let short_of_mega = loop_insts < MEGA_LOOP_INSTS;
            if !short_of_mega && loop_insts >= 400 && live_in.len() >= 28 {
                continue;
            }

            // The ways out: blocks with a successor outside the loop (a block that ends the
            // program reaches no latch, so it is never one of the loop's).
            let exit_blocks: Vec<usize> = lp
                .members
                .iter()
                .copied()
                .filter(|&b| successors(self.blocks[b].term).iter().any(|&s| !lp.inside[s]))
                .collect();

            let mut hoisted_count = 0usize;
            let mut hoisted_set: HashSet<u32> = HashSet::new();
            let mut hoisted_order: Vec<u32> = Vec::new();
            // Loops of many instructions choose first, and keep the arithmetic that feeds
            // what they move.
            let simulate = !short_of_mega;
            let mut sim_def_block = if simulate { Some(def_block.clone()) } else { None };

            for _ in 0..4 {
                if hoisted_count >= MAX_HOIST_PER_LOOP {
                    break;
                }
                let mut round_hoisted = false;
                for &b in &lp.members {
                    if hoisted_count >= MAX_HOIST_PER_LOOP {
                        break;
                    }
                    let guaranteed_exec = b == lp.header
                        || (!exit_blocks.is_empty() && exit_blocks.iter().all(|&ex| dominates(&tree, &rpo, b, ex)));
                    if let Some(ref mut sim_def) = sim_def_block {
                        let body_snapshot = self.blocks[b].body.clone();
                        for i in body_snapshot {
                            if hoisted_set.contains(&i) || hoisted_order.len() >= 64 {
                                continue;
                            }
                            let is_anchor = matches!(&self.insts[i as usize].op, Op::Call(..) | Op::Extract(..));
                            if (!is_anchor || hoisted_count < MAX_HOIST_PER_LOOP)
                                && self.can_hoist_inst(i, guaranteed_exec, pre, &lp.inside, sim_def, &tree, &rpo, &effects, &unif)
                            {
                                sim_def[i as usize] = pre;
                                hoisted_set.insert(i);
                                hoisted_order.push(i);
                                if is_anchor {
                                    hoisted_count += 1;
                                }
                                round_hoisted = true;
                            }
                        }
                    } else {
                        let old_body = std::mem::take(&mut self.blocks[b].body);
                        let mut kept = Vec::with_capacity(old_body.len());
                        for i in old_body {
                            if hoisted_count < MAX_HOIST_PER_LOOP
                                && self.can_hoist_inst(i, guaranteed_exec, pre, &lp.inside, &def_block, &tree, &rpo, &effects, &unif)
                            {
                                self.blocks[pre].body.push(i);
                                def_block[i as usize] = pre;
                                hoisted_set.insert(i);
                                hoisted_count += 1;
                                round_hoisted = true;
                                changed = true;
                            } else {
                                kept.push(i);
                            }
                        }
                        self.blocks[b].body = kept;
                    }
                }
                if !round_hoisted {
                    break;
                }
            }
            if simulate && !hoisted_order.is_empty() {
                // Keep the arithmetic that feeds a moved call or extraction.
                let mut useful: HashSet<u32> = HashSet::new();
                let mut work: Vec<u32> = Vec::new();
                for &i in &hoisted_order {
                    let is_anchor = matches!(&self.insts[i as usize].op, Op::Call(..) | Op::Extract(..));
                    if is_anchor && useful.insert(i) {
                        work.push(i);
                    }
                }
                while let Some(u) = work.pop() {
                    for_each_operand(&self.insts[u as usize].op, |v| {
                        if let V::Inst(op_id) = v
                            && hoisted_set.contains(&op_id)
                            && useful.insert(op_id)
                        {
                            work.push(op_id);
                        }
                    });
                }
                if !useful.is_empty() {
                    for &b in &lp.members {
                        self.blocks[b].body.retain(|i| !useful.contains(i));
                    }
                    for i in hoisted_order {
                        if useful.contains(&i) {
                            self.blocks[pre].body.push(i);
                            def_block[i as usize] = pre;
                            changed = true;
                        }
                    }
                }
            }
        }
        changed
    }

    /// Whether `i` of a loop may run in the block `pre` before it: an operation of the
    /// kinds the pass moves whose operands are all made before the loop; calls only from a
    /// block every way out of the loop passes (`guaranteed_exec`), with the handles and
    /// heap indices they take alike in the wave.
    #[allow(clippy::too_many_arguments)]
    fn can_hoist_inst(
        &self,
        i: u32,
        guaranteed_exec: bool,
        pre: usize,
        inside: &[bool],
        def_block: &[usize],
        tree: &Tree,
        rpo: &[usize],
        effects: &[Effect],
        unif: &Uniformity,
    ) -> bool {
        let inst = &self.insts[i as usize];
        if self.is_void(inst.ty) {
            return false;
        }
        let alike = |v: V| match v {
            V::Const(_) | V::Global(_) | V::Func(_) => true,
            V::Inst(k) => unif.val_wave[k as usize],
        };
        let is_false = |v: Option<&V>| v.is_some_and(|&v| self.int_k(v) == Some((1, 0)));
        let eligible = match &inst.op {
            Op::Call(f, args) => {
                if effects[*f as usize] != Effect::Pure || !guaranteed_exec {
                    return false;
                }
                let name = self.dx_name(*f);
                match self.call_opcode(args) {
                    // (the index in the binding's range, not marked as differing per lane)
                    Some(DXOP_CREATE_HANDLE_BINDING) if name == "createHandleFromBinding" => {
                        is_false(args.get(3)) && args.get(2).is_some_and(|&v| alike(v))
                    }
                    Some(DXOP_CREATE_HANDLE_HEAP) if name == "createHandleFromHeap" => {
                        is_false(args.get(3)) && args.get(1).is_some_and(|&v| alike(v))
                    }
                    Some(DXOP_ANNOTATE_HANDLE) if name == "annotateHandle" => true,
                    Some(DXOP_GET_DIMENSIONS) if name == "getDimensions" => args.get(1).is_some_and(|&v| alike(v)),
                    Some(DXOP_CBUFFER_LOAD_LEGACY) if name.starts_with("cbufferLoadLegacy") && args.len() == 3 => {
                        alike(args[1])
                    }
                    _ => false,
                }
            }
            // (of a call made before the loop)
            Op::Extract(agg, _) => {
                matches!(*agg, V::Inst(a) if def_block[a as usize] != usize::MAX && !inside[def_block[a as usize]])
                    && unif.val_wave[i as usize]
            }
            Op::Bin(op, ..) => {
                let safe_op = matches!(
                    op,
                    Bin::Add | Bin::Sub | Bin::Mul | Bin::And | Bin::Or | Bin::Xor | Bin::Shl | Bin::LShr | Bin::AShr
                );
                safe_op && self.int_bits(inst.ty).is_some() && unif.val_wave[i as usize]
            }
            Op::Cast(Cast::Bitcast | Cast::ZExt | Cast::SExt | Cast::Trunc, _) => unif.val_wave[i as usize],
            Op::Gep(..) => unif.val_wave[i as usize],
            _ => false,
        };
        if !eligible {
            return false;
        }
        let mut all_inv = true;
        for_each_operand(&inst.op, |v| {
            if let V::Inst(u) = v {
                let db = def_block[u as usize];
                if db == usize::MAX || inside[db] || !dominates(tree, rpo, db, pre) {
                    all_inv = false;
                }
            }
        });
        all_inv
    }

    // =========================================================================
    // Barriers
    // =========================================================================

    /// Barriers of a compute or mesh program: fences for memory no thread can have written
    /// before them, the wait of a program that writes nothing, neighbours, and barriers the
    /// ones before them already gave.
    ///
    /// The source also turns the wait of a group of one wave into a fence alone: that is
    /// not done here. Without a wait the lanes of a wave are not promised to see each
    /// other's group memory writes (a host may run them apart, as independent thread
    /// scheduling does).
    pub(super) fn pass_barrier(&mut self, ctx: &OptContext) -> bool {
        if (!ctx.is_compute && !ctx.is_mesh) || self.blocks.is_empty() {
            return false;
        }
        let has_barrier = self.blocks.iter().any(|blk| blk.body.iter().any(|&i| self.barrier_mode(i).is_some()));
        if !has_barrier {
            return false;
        }
        let effects = self.effects();
        let tree = self.dominator_tree();
        let reached = self.reached();
        let summary = self.mem_summary(&reached, &effects);
        let unif = self.uniformity(&tree, ctx);

        let mut removed = vec![false; self.insts.len()];
        let mut changed = false;

        // Whether a UAV write (atomic, rasterizer-ordered access) or a group memory write
        // may have run on some way from the entry to each block (around loops too).
        let n_blocks = self.blocks.len();
        let mut uav_in = vec![false; n_blocks];
        let mut uav_out = vec![false; n_blocks];
        let mut lds_in = vec![false; n_blocks];
        let mut lds_out = vec![false; n_blocks];
        let mut settled = false;
        for _ in 0..32 {
            let mut df_changed = false;
            for &b in &tree.order {
                let new_uav_in = tree.preds[b].iter().any(|&p| uav_out[p]);
                let new_lds_in = tree.preds[b].iter().any(|&p| lds_out[p]);
                let mut cur_uav = new_uav_in;
                let mut cur_lds = new_lds_in;
                for &i in &self.blocks[b].body {
                    let eff = self.inst_mem_effect(i, &effects);
                    cur_uav |= eff.uav_write || eff.atomic || eff.rov;
                    cur_lds |= eff.lds_write;
                }
                if new_uav_in != uav_in[b] || cur_uav != uav_out[b] || new_lds_in != lds_in[b] || cur_lds != lds_out[b] {
                    uav_in[b] = new_uav_in;
                    uav_out[b] = cur_uav;
                    lds_in[b] = new_lds_in;
                    lds_out[b] = cur_lds;
                    df_changed = true;
                }
            }
            if !df_changed {
                settled = true;
                break;
            }
        }
        if !settled {
            uav_in.fill(true);
            lds_in.fill(true);
        }

        // Step 1: each barrier's fences and wait.
        for &b in &tree.order {
            let body = self.blocks[b].body.clone();
            let mut cur_uav = uav_in[b];
            let mut cur_lds = lds_in[b];
            for i in body {
                let Some(mut mode) = self.barrier_mode(i) else {
                    let eff = self.inst_mem_effect(i, &effects);
                    cur_uav |= eff.uav_write || eff.atomic || eff.rov;
                    cur_lds |= eff.lds_write;
                    continue;
                };
                let orig = mode;
                // No group memory written before: what is read before it is undefined
                // whatever the order.
                if !summary.has_lds_write || !cur_lds {
                    mode &= !BARRIER_TGSM;
                }
                // No UAV read anywhere and none written before: nothing to order.
                if (!summary.has_uav_write || !cur_uav) && !summary.has_uav_read && !summary.has_rovs {
                    mode &= !(BARRIER_UAV_GLOBAL | BARRIER_UAV_GROUP);
                }
                // A compute program that writes nothing: no thread sees another's work.
                // (A mesh program keeps its wait around `setMeshOutputCounts`.)
                if ctx.is_compute
                    && !summary.has_lds_write
                    && !summary.has_uav_write
                    && !summary.has_rovs
                    && !summary.has_other_writes
                    && !unif.block_div_group[b]
                {
                    mode &= !BARRIER_SYNC;
                }
                // DXIL has no wait without a fence: then the barrier stays as it was.
                if mode == BARRIER_SYNC {
                    mode = orig;
                }
                if mode == 0 {
                    removed[i as usize] = true;
                    changed = true;
                } else if mode != orig {
                    self.set_barrier_mode(i, mode);
                    changed = true;
                }
            }
        }

        // Step 2: barriers next to each other (nothing but arithmetic between) in a block
        // every thread runs become one with the fences of both.
        for &b in &tree.order {
            if unif.block_div_group[b] {
                continue;
            }
            let body = self.blocks[b].body.clone();
            let mut prev_bar: Option<(u32, u32)> = None;
            for i in body {
                if removed[i as usize] {
                    continue;
                }
                if let Some(mode) = self.barrier_mode(i) {
                    if let Some((prev_i, prev_mode)) = prev_bar {
                        let combined = prev_mode | mode;
                        if combined != prev_mode {
                            self.set_barrier_mode(prev_i, combined);
                        }
                        removed[i as usize] = true;
                        prev_bar = Some((prev_i, combined));
                        changed = true;
                    } else {
                        prev_bar = Some((i, mode));
                    }
                    continue;
                }
                let is_pure = match &self.insts[i as usize].op {
                    Op::Bin(..) | Op::Cast(..) | Op::Cmp(..) | Op::Select(..) | Op::Extract(..) | Op::Gep(..) => true,
                    Op::Load(p) => self.is_const_global_ptr(*p),
                    Op::Call(f, _) => effects.get(*f as usize) == Some(&Effect::Pure),
                    _ => false,
                };
                if !is_pure {
                    prev_bar = None;
                }
            }
        }

        // Step 3: the wait and fences already given on every way to a barrier, with no
        // access of their memory since (a back edge from a loop that accesses it takes
        // them away); a barrier that adds none, in a block every thread runs, goes.
        let all_bits = BARRIER_SYNC | BARRIER_UAV_GLOBAL | BARRIER_UAV_GROUP | BARRIER_TGSM;
        let mut avail_in = vec![0u32; n_blocks];
        let mut avail_out = vec![all_bits; n_blocks];
        avail_out[0] = 0;
        let step_inst = |avail: u32, i: u32, removed: &[bool]| -> u32 {
            if removed[i as usize] {
                return avail;
            }
            if let Some(mode) = self.barrier_mode(i) {
                return avail | mode;
            }
            let eff = self.inst_mem_effect(i, &effects);
            if eff.atomic || eff.rov || eff.other_write {
                return 0;
            }
            let mut next = avail;
            if eff.lds_read || eff.lds_write {
                next &= !(BARRIER_SYNC | BARRIER_TGSM);
            }
            if eff.uav_read || eff.uav_write {
                next &= !(BARRIER_SYNC | BARRIER_UAV_GLOBAL | BARRIER_UAV_GROUP);
            }
            next
        };
        let mut settled = false;
        for _ in 0..16 {
            let mut df_changed = false;
            for &b in &tree.order {
                let new_in = if b == 0 || tree.preds[b].is_empty() {
                    0
                } else {
                    tree.preds[b].iter().fold(all_bits, |acc, &p| acc & avail_out[p])
                };
                let mut cur = new_in;
                for &i in &self.blocks[b].body {
                    cur = step_inst(cur, i, &removed);
                }
                if new_in != avail_in[b] || cur != avail_out[b] {
                    avail_in[b] = new_in;
                    avail_out[b] = cur;
                    df_changed = true;
                }
            }
            if !df_changed {
                settled = true;
                break;
            }
        }
        if !settled {
            avail_in.fill(0);
        }
        let mut gone = Vec::new();
        for &b in &tree.order {
            if unif.block_div_group[b] {
                continue;
            }
            let mut cur = avail_in[b];
            for &i in &self.blocks[b].body {
                if removed[i as usize] {
                    continue;
                }
                if let Some(mode) = self.barrier_mode(i) {
                    if mode & !cur == 0 {
                        gone.push(i);
                        continue;
                    }
                    cur |= mode;
                } else {
                    cur = step_inst(cur, i, &removed);
                }
            }
        }
        for i in gone {
            removed[i as usize] = true;
            changed = true;
        }

        if changed {
            let repl = vec![None; self.insts.len()];
            self.apply_rewrites(&repl, &removed);
        }
        changed
    }

    // =========================================================================
    // Memory fences
    // =========================================================================

    /// Fences without a wait, in any program: those for memory the program never writes
    /// (group memory) or never touches (UAVs) go, and in a block, a fence the one before it
    /// already gave, or that can join it, with no access of their memory between (nor an
    /// atomic, a rasterizer-ordered access or another write), goes. Barriers with a wait
    /// are left to [`Module::pass_barrier`].
    pub(super) fn pass_memfence(&mut self, _ctx: &OptContext) -> bool {
        if self.blocks.is_empty() {
            return false;
        }
        let effects = self.effects();
        let tree = self.dominator_tree();
        let reached = self.reached();
        let summary = self.mem_summary(&reached, &effects);
        let mut removed = vec![false; self.insts.len()];
        let mut changed = false;

        // Step 1: the fences for memory the program never writes or touches.
        if !summary.has_rovs {
            for &b in &tree.order {
                let body = self.blocks[b].body.clone();
                for i in body {
                    let Some(mut mode) = self.barrier_mode(i) else {
                        continue;
                    };
                    if mode & BARRIER_SYNC != 0 {
                        continue;
                    }
                    let orig = mode;
                    if !summary.has_lds_write {
                        mode &= !BARRIER_TGSM;
                    }
                    if !summary.has_uav_write && !summary.has_uav_read {
                        mode &= !(BARRIER_UAV_GLOBAL | BARRIER_UAV_GROUP);
                    }
                    if mode == 0 {
                        removed[i as usize] = true;
                        changed = true;
                    } else if mode != orig {
                        self.set_barrier_mode(i, mode);
                        changed = true;
                    }
                }
            }
        }

        // Step 2: in a block, a fence next to the one before it (with no access of the
        // memory of either between) joins it; a fence whose memory the barrier or fence
        // before it already ordered, with no access of it since, goes.
        for &b in &tree.order {
            let body = self.blocks[b].body.clone();
            // `(inst, mode, without a wait)`
            let mut prev: Option<(u32, u32, bool)> = None;
            let mut dirty_mask: u32 = 0;
            for i in body {
                if removed[i as usize] {
                    continue;
                }
                if let Some(mode) = self.barrier_mode(i) {
                    if mode & BARRIER_SYNC == 0 {
                        if let Some((prev_i, prev_mode, prev_mem_only)) = prev {
                            let prev_fence = prev_mode & !BARRIER_SYNC;
                            if prev_mem_only && mode & dirty_mask == 0 && prev_fence & dirty_mask == 0 {
                                let combined = prev_fence | mode;
                                if combined != prev_fence {
                                    self.set_barrier_mode(prev_i, combined);
                                }
                                removed[i as usize] = true;
                                prev = Some((prev_i, combined, true));
                                changed = true;
                                continue;
                            }
                            if mode & !prev_fence == 0 && mode & dirty_mask == 0 {
                                removed[i as usize] = true;
                                changed = true;
                                continue;
                            }
                        }
                        prev = Some((i, mode, true));
                    } else {
                        // a barrier with a wait stays as it is; a fence after it may go
                        prev = Some((i, mode, false));
                    }
                    dirty_mask = 0;
                    continue;
                }
                let eff = self.inst_mem_effect(i, &effects);
                if eff.atomic || eff.rov || eff.other_write {
                    prev = None;
                    dirty_mask = 0;
                    continue;
                }
                if eff.lds_read || eff.lds_write {
                    dirty_mask |= BARRIER_TGSM;
                }
                if eff.uav_read || eff.uav_write {
                    dirty_mask |= BARRIER_UAV_GLOBAL | BARRIER_UAV_GROUP;
                }
            }
        }

        if changed {
            let repl = vec![None; self.insts.len()];
            self.apply_rewrites(&repl, &removed);
        }
        changed
    }
}

// ---- Data structures ----

#[derive(Default)]
struct MemSummary {
    #[allow(dead_code)]
    has_lds_read: bool,
    has_lds_write: bool,
    has_uav_read: bool,
    has_uav_write: bool,
    has_rovs: bool,
    #[allow(dead_code)]
    has_atomics: bool,
    has_other_writes: bool,
}

#[derive(Default)]
struct InstMemEffect {
    lds_read: bool,
    lds_write: bool,
    uav_read: bool,
    uav_write: bool,
    rov: bool,
    atomic: bool,
    other_write: bool,
}

struct NaturalLoop {
    header: usize,
    latches: Vec<usize>,
    /// The loop's blocks, in reverse postorder.
    members: Vec<usize>,
    /// Per block: in the loop.
    inside: Vec<bool>,
    /// The one block outside the loop that enters it, by a plain branch.
    preheader: Option<usize>,
}

struct Uniformity {
    val_group: Vec<bool>,
    val_wave: Vec<bool>,
    block_div_group: Vec<bool>,
    #[allow(dead_code)]
    block_div_wave: Vec<bool>,
    #[allow(dead_code)]
    block_ever_div_group: Vec<bool>,
    block_ever_div_wave: Vec<bool>,
}

impl Uniformity {
    /// Nothing alike, every block apart.
    fn none(n_blocks: usize, n_insts: usize) -> Self {
        Uniformity {
            val_group: vec![false; n_insts],
            val_wave: vec![false; n_insts],
            block_div_group: vec![true; n_blocks],
            block_div_wave: vec![true; n_blocks],
            block_ever_div_group: vec![true; n_blocks],
            block_ever_div_wave: vec![true; n_blocks],
        }
    }
}

/// An exchange between the two host waves of a console wave (`Module::exchange_at`).
struct Exchange {
    store: u32,
    mine: V,
    bar1: u32,
    lo: u32,
    hi: u32,
    bar2: u32,
}

/// What an unsigned integer of `bits` bits may be: `lo..=hi`, with the bits known to be 0
/// and known to be 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct URange {
    bits: u32,
    lo: u64,
    hi: u64,
    known_zeros: u64,
    known_ones: u64,
}

impl URange {
    fn full(bits: u32) -> Self {
        Self { bits, lo: 0, hi: mask(bits), known_zeros: 0, known_ones: 0 }
    }

    fn constant(bits: u32, k: u64) -> Self {
        let m = mask(bits);
        let k = k & m;
        Self { bits, lo: k, hi: k, known_zeros: m & !k, known_ones: k }
    }

    fn interval(bits: u32, lo: u64, hi: u64) -> Self {
        let m = mask(bits);
        let lo = lo.min(m);
        let hi = hi.min(m).max(lo);
        Self {
            bits,
            lo,
            hi,
            known_zeros: known_zeros_from_hi(bits, hi),
            known_ones: if lo == hi { lo } else { 0 },
        }
    }

    fn union(self, other: Self) -> Self {
        let lo = self.lo.min(other.lo);
        let hi = self.hi.max(other.hi);
        Self {
            bits: self.bits,
            lo,
            hi,
            known_zeros: (self.known_zeros & other.known_zeros) | known_zeros_from_hi(self.bits, hi),
            known_ones: self.known_ones & other.known_ones,
        }
    }

    fn intersect(self, other: Self) -> Option<Self> {
        let lo = self.lo.max(other.lo);
        let hi = self.hi.min(other.hi);
        if lo > hi {
            return None;
        }
        Some(Self {
            bits: self.bits,
            lo,
            hi,
            known_zeros: (self.known_zeros | other.known_zeros | known_zeros_from_hi(self.bits, hi)) & mask(self.bits),
            known_ones: (self.known_ones | other.known_ones) & mask(self.bits),
        })
    }
}

/// The bits above the highest bit of `hi`.
fn known_zeros_from_hi(bits: u32, hi: u64) -> u64 {
    let m = mask(bits);
    if hi == 0 {
        return m;
    }
    let lead = hi.leading_zeros();
    let keep = if lead == 0 { u64::MAX } else { u64::MAX >> lead };
    m & !keep
}

fn invert_ucmp(p: u8) -> u8 {
    match p {
        pred::EQ => pred::NE,
        pred::NE => pred::EQ,
        pred::IUGT => pred::IULE,
        pred::IULE => pred::IUGT,
        pred::IUGE => pred::IULT,
        pred::IULT => pred::IUGE,
        _ => p,
    }
}

fn swap_ucmp(p: u8) -> u8 {
    match p {
        pred::IUGT => pred::IULT,
        pred::IULT => pred::IUGT,
        pred::IUGE => pred::IULE,
        pred::IULE => pred::IUGE,
        _ => p,
    }
}

/// The answer of `a p b` for every value of the ranges, if they settle it.
fn eval_ucmp_range(p: u8, a: URange, b: URange) -> Option<bool> {
    match p {
        pred::IULT => {
            if a.hi < b.lo {
                Some(true)
            } else if a.lo >= b.hi {
                Some(false)
            } else {
                None
            }
        }
        pred::IULE => {
            if a.hi <= b.lo {
                Some(true)
            } else if a.lo > b.hi {
                Some(false)
            } else {
                None
            }
        }
        pred::IUGT => {
            if a.lo > b.hi {
                Some(true)
            } else if a.hi <= b.lo {
                Some(false)
            } else {
                None
            }
        }
        pred::IUGE => {
            if a.lo >= b.hi {
                Some(true)
            } else if a.hi < b.lo {
                Some(false)
            } else {
                None
            }
        }
        pred::EQ => {
            if a.hi < b.lo || b.hi < a.lo {
                Some(false)
            } else if a.lo == a.hi && b.lo == b.hi && a.lo == b.lo {
                Some(true)
            } else {
                None
            }
        }
        pred::NE => eval_ucmp_range(pred::EQ, a, b).map(|e| !e),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::emit::bitcode::opt::{DEAD, FACTS, FOLD, LOADS, REUSE};
    use crate::emit::bitcode::{Attr, Rmw};

    const BASE_OPTS: u32 = DEAD | FOLD | REUSE | FACTS | LOADS;

    fn compute_ctx(threads: [u32; 3], wave_size: Option<u32>, host_wave: u32) -> OptContext {
        OptContext {
            is_compute: true,
            is_mesh: false,
            threads: Some(threads),
            wave_size,
            host_wave,
            title_lds_dwords: 64,
            total_lds_dwords: 128,
        }
    }

    fn base_module() -> (Module, usize) {
        let mut m = Module::default();
        let void = m.void();
        let main_ty = m.func_ty(void, vec![]);
        m.ptr(main_ty);
        m.function("main", main_ty, None, true);
        let b = m.new_block();
        (m, b)
    }

    fn count_barriers(m: &Module) -> usize {
        m.blocks.iter().flat_map(|b| &b.body).filter(|&&i| m.barrier_mode(i).is_some()).count()
    }

    /// `optimise` with the passes on.
    fn optimise_with(m: &mut Module, passes: u32, ctx: &OptContext) {
        m.set_d2(Some(*ctx));
        m.optimise(passes);
    }

    #[test]
    fn the_passes_run_once_and_only_when_set() {
        let (mut m, b) = base_module();
        m.terminate(b, Term::Ret);
        m.optimise(DEAD);
        assert!(m.d2.is_none());
        optimise_with(&mut m, DEAD, &compute_ctx([64, 1, 1], Some(32), 32));
        assert!(m.d2.is_none(), "taken by the run");
    }

    #[test]
    fn wavesplit_matches_wave_any_by_name_and_opcode() {
        for (name, code, fold) in [
            ("dx.op.waveAnyTrue", 113, true),
            ("dx.op.waveAnyTrue", 114, false),
            ("dx.op.waveAllTrue", 114, false),
        ] {
            let (mut m, b) = base_module();
            let (i32t, i1t) = (m.int(32), m.int(1));
            let ty = m.func_ty(i1t, vec![i32t, i1t]);
            m.ptr(ty);
            let vote = m.function(name, ty, Some(Attr::NoUnwind), false);
            let (op, yes) = (m.i32(code), m.bool(true));
            let v = m.call(b, vote, vec![op, yes]);
            let (a, z) = (m.new_block(), m.new_block());
            m.terminate(b, Term::CondBr(v, a, z));
            m.terminate(a, Term::Ret);
            m.terminate(z, Term::Ret);
            let ctx = compute_ctx([64, 1, 1], Some(32), 32);
            m.pass_wavesplit(&ctx);
            let Some(Term::CondBr(result, ..)) = m.blocks[b].term else { unreachable!() };
            assert_eq!(result, if fold { yes } else { v }, "{name} {code}");
        }
    }

    #[test]
    fn d2_3_wavesplit_folds_uniform_readfirstlane_and_preserves_nonuniform() {
        let (mut m, b) = base_module();
        let i32t = m.int(32);
        let arr = m.array(64, i32t);
        let lds = m.global("lds", arr, 3);
        let gid_ty = m.func_ty(i32t, vec![i32t, i32t]);
        m.ptr(gid_ty);
        let gid_fn = m.function("dx.op.groupId.i32", gid_ty, Some(Attr::ReadNone), false);
        let rfl_fn = m.function("dx.op.waveReadLaneFirst.i32", gid_ty, Some(Attr::NoUnwind), false);
        let tid_ty = m.func_ty(i32t, vec![i32t]);
        m.ptr(tid_ty);
        let tid_fn = m.function("dx.op.flattenedThreadIdInGroup.i32", tid_ty, Some(Attr::ReadNone), false);

        let (op94, op96, op118, zero, one) = (m.i32(94), m.i32(96), m.i32(118), m.i32(0), m.i32(1));
        let gid = m.call(b, gid_fn, vec![op94, zero]);
        let uniform_expr = m.bin(b, Bin::Add, gid, one);
        let rfl_uniform = m.call(b, rfl_fn, vec![op118, uniform_expr]);
        let tid = m.call(b, tid_fn, vec![op96]);
        let rfl_nonuniform = m.call(b, rfl_fn, vec![op118, tid]);
        let p0 = m.element(b, lds, zero);
        let p1 = m.element(b, lds, one);
        m.store(b, p0, rfl_uniform);
        m.store(b, p1, rfl_nonuniform);
        m.terminate(b, Term::Ret);

        let ctx = compute_ctx([64, 1, 1], Some(32), 32);
        optimise_with(&mut m, BASE_OPTS, &ctx);
        let rfl_left = m.blocks[b]
            .body
            .iter()
            .filter(|&&i| matches!(m.insts[i as usize].op, Op::Call(f, _) if m.dx_name(f).starts_with("waveReadLaneFirst")))
            .count();
        assert_eq!(rfl_left, 1, "uniform readfirstlane folded; non-uniform kept");
        m.write();
    }

    /// A compute program that exchanges `mine` between the halves of its console waves the
    /// way `exchange_halves` does, in block `at` (`pair` and `half` from the flat thread
    /// index), and stores `lo + hi` to `lds[0]`; with a lane read of the exchange dwords
    /// after it when `lane_read`.
    fn exchange(m: &mut Module, at: usize, tid: V, mine: V, slot: u32, lane_read: bool) {
        let i32t = m.int(32);
        let void = m.void();
        let arr = m.array(128, i32t);
        let lds = m.global("lds", arr, 3);
        let bty = m.func_ty(void, vec![i32t, i32t]);
        m.ptr(bty);
        let bar = m.function("dx.op.barrier", bty, Some(Attr::NoDuplicate), false);
        let (op80, m9) = (m.i32(80), m.i32(9));
        let (zero, one, five, six, k63, slot) = (m.i32(0), m.i32(1), m.i32(5), m.i32(6), m.i32(63), m.i32(slot));
        let wave = m.bin(at, Bin::LShr, tid, six);
        let twice = m.bin(at, Bin::Shl, wave, one);
        let pair = m.bin(at, Bin::Add, slot, twice);
        let lane = m.bin(at, Bin::And, tid, k63);
        let half = m.bin(at, Bin::LShr, lane, five);
        let idx = m.bin(at, Bin::Add, pair, half);
        let p_st = m.element(at, lds, idx);
        m.store(at, p_st, mine);
        m.call(at, bar, vec![op80, m9]);
        let k1 = m.bin(at, Bin::Add, pair, one);
        let p0 = m.element(at, lds, pair);
        let p1 = m.element(at, lds, k1);
        let lo = m.load(at, p0);
        let hi = m.load(at, p1);
        m.call(at, bar, vec![op80, m9]);
        let sum = m.bin(at, Bin::Add, lo, hi);
        let out_p = m.element(at, lds, zero);
        m.store(at, out_p, sum);
        if lane_read {
            let p = m.element(at, lds, pair);
            let r = m.load(at, p);
            let out = m.element(at, lds, one);
            m.store(at, out, r);
        }
    }

    fn exchange_module(slot: u32, lane_read: bool, uniform: bool) -> Module {
        let (mut m, b) = base_module();
        let i32t = m.int(32);
        let fty = m.func_ty(i32t, vec![i32t, i32t]);
        m.ptr(fty);
        let gid_fn = m.function("dx.op.groupId.i32", fty, Some(Attr::ReadNone), false);
        let tid_ty = m.func_ty(i32t, vec![i32t]);
        m.ptr(tid_ty);
        let tid_fn = m.function("dx.op.flattenedThreadIdInGroup.i32", tid_ty, Some(Attr::ReadNone), false);
        let (op94, op96, zero) = (m.i32(94), m.i32(96), m.i32(0));
        let tid = m.call(b, tid_fn, vec![op96]);
        let mine = if uniform { m.call(b, gid_fn, vec![op94, zero]) } else { tid };
        exchange(&mut m, b, tid, mine, slot, lane_read);
        m.terminate(b, Term::Ret);
        m
    }

    #[test]
    fn d2_3_wavesplit_eliminates_uniform_split_exchange() {
        let mut m = exchange_module(64, false, true);
        optimise_with(&mut m, BASE_OPTS, &compute_ctx([64, 1, 1], Some(32), 32));
        assert_eq!(count_barriers(&m), 0, "uniform exchange barriers eliminated");
        let stores = m.blocks[0].body.iter().filter(|&&i| matches!(m.insts[i as usize].op, Op::Store(..))).count();
        assert_eq!(stores, 1, "the exchange store goes, the program's stays");
        m.write();
    }

    #[test]
    fn wavesplit_keeps_the_store_and_its_barrier_where_another_read_may_see_it() {
        let mut m = exchange_module(64, true, true);
        let ctx = compute_ctx([64, 1, 1], Some(32), 32);
        assert!(m.pass_wavesplit(&ctx));
        assert_eq!(count_barriers(&m), 1);
        let stores = m.blocks[0].body.iter().filter(|&&i| matches!(m.insts[i as usize].op, Op::Store(..))).count();
        assert_eq!(stores, 3);
        m.write();
    }

    #[test]
    fn wavesplit_keeps_exchanges_it_cannot_prove() {
        // not alike in the group
        let mut m = exchange_module(64, false, false);
        assert!(!m.pass_wavesplit(&compute_ctx([64, 1, 1], Some(32), 32)));
        assert_eq!(count_barriers(&m), 2);
        // the program's own group memory, not the exchange dwords
        let mut m = exchange_module(8, false, true);
        assert!(!m.pass_wavesplit(&compute_ctx([64, 1, 1], Some(32), 32)));
        // a console wave with no upper half
        let mut m = exchange_module(64, false, true);
        assert!(!m.pass_wavesplit(&compute_ctx([96, 1, 1], Some(32), 32)));
        // no exchange dwords
        let mut m = exchange_module(64, false, true);
        let mut ctx = compute_ctx([64, 1, 1], Some(32), 32);
        ctx.total_lds_dwords = 64;
        assert!(!m.pass_wavesplit(&ctx));
        // not compute
        let mut m = exchange_module(64, false, true);
        let mut ctx = compute_ctx([64, 1, 1], Some(32), 32);
        ctx.is_compute = false;
        assert!(!m.pass_wavesplit(&ctx));
    }

    /// A loop that each lane leaves when its turn passes its thread index (`divergent`) or
    /// after 4 turns, whose first lane read of a first lane read is exchanged after it; with
    /// a first lane read of the loop's value after the loop, stored to `lds[2]`.
    fn loop_exchange(divergent: bool) -> Module {
        let (mut m, entry) = base_module();
        let i32t = m.int(32);
        let rfl_ty = m.func_ty(i32t, vec![i32t, i32t]);
        m.ptr(rfl_ty);
        let rfl_fn = m.function("dx.op.waveReadLaneFirst.i32", rfl_ty, Some(Attr::NoUnwind), false);
        let tid_ty = m.func_ty(i32t, vec![i32t]);
        m.ptr(tid_ty);
        let tid_fn = m.function("dx.op.flattenedThreadIdInGroup.i32", tid_ty, Some(Attr::ReadNone), false);
        let (op96, op118, zero, one, two, four) = (m.i32(96), m.i32(118), m.i32(0), m.i32(1), m.i32(2), m.i32(4));
        let tid = m.call(entry, tid_fn, vec![op96]);
        let body = m.new_block();
        let exit = m.new_block();
        m.terminate(entry, Term::Br(body));
        let i = m.phi(body, i32t);
        let first = m.call(body, rfl_fn, vec![op118, tid]);
        let mine = m.call(body, rfl_fn, vec![op118, first]);
        let seen = m.call(body, rfl_fn, vec![op118, tid]);
        let next = m.bin(body, Bin::Add, i, one);
        // (a turn count is not known alike: the analysis takes joins of a loop as apart)
        let more = if divergent {
            m.cmp(body, super::super::pred::IULT, i, tid)
        } else {
            m.cmp(body, super::super::pred::IULT, first, four)
        };
        m.terminate(body, Term::CondBr(more, body, exit));
        m.set_phi(i, vec![(zero, entry), (next, body)]);
        exchange(&mut m, exit, tid, mine, 64, false);
        let again = m.call(exit, rfl_fn, vec![op118, seen]);
        let arr = m.array(4, i32t);
        let out = m.global("out", arr, 3);
        let p = m.element(exit, out, two);
        m.store(exit, p, again);
        m.terminate(exit, Term::Ret);
        m
    }

    fn first_lane_reads(m: &Module) -> usize {
        m.blocks
            .iter()
            .flat_map(|b| &b.body)
            .filter(|&&i| matches!(m.insts[i as usize].op, Op::Call(f, _) if m.dx_name(f).starts_with("waveReadLaneFirst")))
            .count()
    }

    #[test]
    fn d2_3_wavesplit_keeps_an_exchange_of_a_first_lane_read_that_left_a_divergent_loop() {
        // One wave of 64 (a group of one wave): the first lane read is alike in the group
        // inside the loop, and after it only where every lane leaves at the same turn.
        let ctx = compute_ctx([64, 1, 1], Some(64), 64);
        let mut m = loop_exchange(true);
        assert!(m.pass_wavesplit(&ctx), "the first lane read of a first lane read, in the loop");
        assert_eq!(count_barriers(&m), 2);
        // (first, seen, again: `again` reads values of different turns)
        assert_eq!(first_lane_reads(&m), 3);
        m.write();
        let mut m = loop_exchange(false);
        assert!(m.pass_wavesplit(&ctx));
        assert_eq!(count_barriers(&m), 0);
        assert_eq!(first_lane_reads(&m), 2);
        m.write();
    }

    #[test]
    fn d2_2_ldsrange_eliminates_proven_bounds_check_and_keeps_dynamic() {
        let (mut m, b) = base_module();
        let i32t = m.int(32);
        let arr = m.array(64, i32t);
        let lds = m.global("lds", arr, 3);
        let fty = m.func_ty(i32t, vec![i32t]);
        m.ptr(fty);
        let flat = m.function("dx.op.flattenedThreadIdInGroup.i32", fty, Some(Attr::ReadNone), false);
        let rty = m.func_ty(i32t, vec![i32t, i32t]);
        m.ptr(rty);
        let dyn_load = m.function("dx.op.bufferLoad.i32", rty, Some(Attr::ReadOnly), false);
        // in bounds: tid in 0..=63, so (tid << 2) >> 2 in 0..=63 < 64
        let op96 = m.i32(96);
        let tid = m.call(b, flat, vec![op96]);
        let two = m.i32(2);
        let byte_off = m.bin(b, Bin::Shl, tid, two);
        let idx = m.bin(b, Bin::LShr, byte_off, two);
        let limit = m.i32(64);
        let last = m.i32(63);
        let inside = m.cmp(b, pred::IULT, idx, limit);
        let clamped = m.select(b, inside, idx, last);
        let p = m.element(b, lds, clamped);
        let loaded = m.load(b, p);
        let zero = m.i32(0);
        let guarded_read = m.select(b, inside, loaded, zero);
        // an index read from a buffer: its clamp stays
        let dyn_idx = m.call(b, dyn_load, vec![zero, zero]);
        let dyn_in = m.cmp(b, pred::IULT, dyn_idx, limit);
        let dyn_clamped = m.select(b, dyn_in, dyn_idx, last);
        let p2 = m.element(b, lds, dyn_clamped);
        m.store(b, p2, guarded_read);
        m.terminate(b, Term::Ret);
        optimise_with(&mut m, BASE_OPTS, &compute_ctx([64, 1, 1], Some(32), 32));
        let count = |f: fn(&Op) -> bool| m.blocks[b].body.iter().filter(|&&i| f(&m.insts[i as usize].op)).count();
        assert_eq!(count(|op| matches!(op, Op::Cmp(..))), 1, "proven bounds check removed; dynamic check kept");
        assert_eq!(count(|op| matches!(op, Op::Select(..))), 1, "proven clamp and zero select removed; dynamic clamp kept");
        m.write();
    }

    /// `x` read from a buffer, `x < 10` branches to `inside` (which stores `x < 20`,
    /// `threadIdInGroup.y < 8` and `lane < 100` as words) or `outside` (`x < 20`).
    fn ranges_module() -> (Module, usize, usize) {
        let (mut m, entry) = base_module();
        let i32t = m.int(32);
        let rty = m.func_ty(i32t, vec![i32t, i32t]);
        m.ptr(rty);
        let dyn_load = m.function("dx.op.bufferLoad.i32", rty, Some(Attr::ReadOnly), false);
        let tig = m.function("dx.op.threadIdInGroup.i32", rty, Some(Attr::ReadNone), false);
        let lane_ty = m.func_ty(i32t, vec![i32t]);
        m.ptr(lane_ty);
        let lane_fn = m.function("dx.op.waveGetLaneIndex", lane_ty, Some(Attr::ReadOnly), false);
        let out_arr = m.array(8, i32t);
        let out = m.global("out", out_arr, 3);
        let (zero, one, k8, k10, k20) = (m.i32(0), m.i32(1), m.i32(8), m.i32(10), m.i32(20));
        let (k95, k100, k111) = (m.i32(95), m.i32(100), m.i32(111));
        let x = m.call(entry, dyn_load, vec![zero, zero]);
        let small = m.cmp(entry, pred::IULT, x, k10);
        let (inside, outside) = (m.new_block(), m.new_block());
        m.terminate(entry, Term::CondBr(small, inside, outside));
        let t1 = m.cmp(inside, pred::IULT, x, k20);
        let y = m.call(inside, tig, vec![k95, one]);
        let t2 = m.cmp(inside, pred::IULT, y, k8);
        let lane = m.call(inside, lane_fn, vec![k111]);
        let t3 = m.cmp(inside, pred::IULT, lane, k100);
        for (k, t) in [t1, t2, t3].into_iter().enumerate() {
            let w = m.cast(inside, Cast::ZExt, t, i32t);
            let at = m.i32(k as u32);
            let p = m.element(inside, out, at);
            m.store(inside, p, w);
        }
        m.terminate(inside, Term::Ret);
        let t4 = m.cmp(outside, pred::IULT, x, k20);
        let w = m.cast(outside, Cast::ZExt, t4, i32t);
        let p = m.element(outside, out, zero);
        m.store(outside, p, w);
        m.terminate(outside, Term::Ret);
        (m, inside, outside)
    }

    #[test]
    fn ranges_take_the_branch_into_a_block_and_the_declared_group() {
        // the words the stores of block `b` write, where they are constants
        let stored = |m: &Module, b: usize| -> Vec<Option<u64>> {
            m.blocks[b]
                .body
                .iter()
                .filter_map(|&i| match m.insts[i as usize].op {
                    Op::Store(_, V::Inst(z)) => match m.insts[z as usize].op {
                        Op::Cast(_, c) => Some(m.int_k(c).map(|k| k.1)),
                        _ => None,
                    },
                    _ => None,
                })
                .collect()
        };
        // inside: x < 10 so x < 20; y < 8 of [16, 8, 1]; a lane of a wave of 32 is below 100
        let mut ctx = compute_ctx([16, 8, 1], Some(32), 32);
        let (mut m, inside, outside) = ranges_module();
        assert!(m.pass_ldsrange(&ctx));
        assert_eq!(stored(&m, inside), [Some(1), Some(1), Some(1)]);
        // outside: x >= 10 says nothing of x < 20
        assert_eq!(stored(&m, outside), [None]);
        m.write();
        // with no wave size required, a lane may be up to 127
        ctx.wave_size = None;
        let (mut m, inside, _) = ranges_module();
        assert!(m.pass_ldsrange(&ctx));
        assert_eq!(stored(&m, inside), [Some(1), Some(1), None]);
        // with no group size known, y may be anything
        ctx.threads = None;
        let (mut m, inside, _) = ranges_module();
        assert!(m.pass_ldsrange(&ctx));
        assert_eq!(stored(&m, inside), [Some(1), None, None]);
    }

    /// A loop after a call that dead code elimination took out of its block (its function
    /// left the module, so the call keeps a number past the functions).
    fn module_with_a_call_dropped_by_dead_code_elimination() -> (crate::emit::shader::Shader, u32) {
        let mut s = crate::emit::shader::Shader::new(false);
        let entry = s.entry;
        let header = s.m.new_block();
        let exit = s.m.new_block();
        let (zero, one, end) = (s.m.i32(0), s.m.i32(1), s.m.i32(4));
        let i32t = s.t.i32;
        let V::Inst(dead) = s.op(entry, "unaryBits.i32", Attr::ReadNone, i32t, 31, &[one]) else { unreachable!() };
        s.m.terminate(entry, Term::Br(header));
        let iv = s.m.phi(header, i32t);
        let next = s.m.bin(header, Bin::Add, iv, one);
        s.m.set_phi(iv, vec![(zero, entry), (next, header)]);
        let more = s.m.cmp(header, pred::IULT, next, end);
        s.m.terminate(header, Term::CondBr(more, header, exit));
        s.m.terminate(exit, Term::Ret);
        s.m.optimise(DEAD);
        assert!(!s.m.blocks[entry].body.contains(&dead));
        assert!(matches!(s.m.insts[dead as usize].op, Op::Call(f, _) if f as usize >= s.m.funcs.len()));
        (s, dead)
    }

    #[test]
    fn the_passes_ignore_calls_removed_by_dead_code_elimination() {
        let (mut s, _) = module_with_a_call_dropped_by_dead_code_elimination();
        let ctx = compute_ctx([64, 1, 1], Some(32), 32);
        s.m.run_d2(&ctx);
        s.m.write();
    }

    #[test]
    fn handle_helpers_read_calls_dropped_by_dead_code_elimination_as_unknown() {
        let (s, dead) = module_with_a_call_dropped_by_dead_code_elimination();
        let Op::Call(f, _) = s.m.insts[dead as usize].op else { unreachable!() };
        assert_eq!(s.m.dx_name(f), "");
        assert_eq!(s.m.handle_annotation(V::Inst(dead)), None);
        assert!(!s.m.is_host_table_handle(V::Inst(dead)));
        let n = s.m.insts.len();
        assert_eq!(s.m.inst_uniformity(dead, &vec![true; n], &vec![true; n], false), (false, false));
    }

    /// Group memory written, fences for UAVs, group memory twice, an atomic, group memory;
    /// the program touches no UAV.
    fn fences_module() -> (Module, usize) {
        let (mut m, b) = base_module();
        let i32t = m.int(32);
        let arr = m.array(64, i32t);
        let lds = m.global("lds", arr, 3);
        let bar = barrier_fn(&mut m);
        let (op80, m_tgsm, m_uav, zero, one) = (m.i32(80), m.i32(8), m.i32(2), m.i32(0), m.i32(1));
        let p0 = m.element(b, lds, zero);
        m.store(b, p0, one);
        m.call(b, bar, vec![op80, m_uav]);
        m.call(b, bar, vec![op80, m_tgsm]);
        m.call(b, bar, vec![op80, m_tgsm]);
        let _ = m.atomic(b, Rmw::Add, p0, one);
        m.call(b, bar, vec![op80, m_tgsm]);
        m.terminate(b, Term::Ret);
        (m, b)
    }

    #[test]
    fn d2_5_memfence_coalesces_adjacent_and_never_crosses_atomics() {
        // the UAV fence goes, the two group memory fences become one, the one after the
        // atomic stays
        let (mut m, b) = fences_module();
        let mut ctx = compute_ctx([64, 1, 1], Some(32), 32);
        ctx.is_compute = false;
        assert!(m.pass_memfence(&ctx));
        assert_eq!(modes(&m, b), [BARRIER_TGSM, BARRIER_TGSM]);
        m.write();
        // the whole run of a compute program gives the same
        let (mut m, b) = fences_module();
        optimise_with(&mut m, BASE_OPTS, &compute_ctx([64, 1, 1], Some(32), 32));
        assert_eq!(modes(&m, b), [BARRIER_TGSM, BARRIER_TGSM]);
        m.write();
    }

    #[test]
    fn memfence_drops_a_fence_a_barrier_before_it_gave_and_keeps_one_after_an_access() {
        let (mut m, b) = base_module();
        let i32t = m.int(32);
        let arr = m.array(64, i32t);
        let lds = m.global("lds", arr, 3);
        let bar = barrier_fn(&mut m);
        let (op80, zero, one) = (m.i32(80), m.i32(0), m.i32(1));
        let (m_sync, m_tgsm) = (m.i32(BARRIER_SYNC | BARRIER_TGSM), m.i32(BARRIER_TGSM));
        let p0 = m.element(b, lds, zero);
        m.store(b, p0, one);
        m.call(b, bar, vec![op80, m_sync]);
        // already given by the barrier: goes
        m.call(b, bar, vec![op80, m_tgsm]);
        let v = m.load(b, p0);
        // after a group memory read: stays
        m.call(b, bar, vec![op80, m_tgsm]);
        m.store(b, p0, v);
        m.terminate(b, Term::Ret);
        let mut ctx = compute_ctx([64, 1, 1], Some(32), 32);
        ctx.is_compute = false;
        assert!(m.pass_memfence(&ctx));
        assert_eq!(modes(&m, b), [BARRIER_SYNC | BARRIER_TGSM, BARRIER_TGSM]);
        m.write();
    }

    /// A loop that reads `n_live` values made before it and runs `pad` more instructions:
    /// whether its handle of a constant index, of an alike computed index, of an index marked
    /// as differing per lane, and an orphan shift went to the block before it.
    fn deschoisted(pad: usize, n_live: u32) -> [bool; 4] {
        let (mut m, pre) = base_module();
        let i32t = m.int(32);
        let i1t = m.int(1);
        let fty = m.func_ty(i32t, vec![i32t, i32t]);
        m.ptr(fty);
        let pure = m.function("dx.op.pure.i32", fty, Some(Attr::ReadNone), false);
        let reads = m.function("dx.op.bufferLoad.i32", fty, Some(Attr::ReadOnly), false);
        let heap_ty = m.func_ty(i32t, vec![i32t, i32t, i1t, i1t]);
        m.ptr(heap_ty);
        let heap = m.function("dx.op.createHandleFromHeap", heap_ty, Some(Attr::ReadNone), false);
        let gid_fn = m.function("dx.op.groupId.i32", fty, Some(Attr::ReadNone), false);
        let (zero, one, three, limit, op218, no) = (m.i32(0), m.i32(1), m.i32(3), m.i32(4), m.i32(218), m.bool(false));
        let yes = m.bool(true);
        let op94 = m.i32(DXOP_GROUP_ID as u32);
        let gid = m.call(pre, gid_fn, vec![op94, zero]);
        let live: Vec<V> = (0..n_live)
            .map(|k| {
                let k = m.i32(k);
                m.call(pre, reads, vec![gid, k])
            })
            .collect();
        let head = m.new_block();
        let exit = m.new_block();
        m.terminate(pre, Term::Br(head));
        let iv = m.phi(head, i32t);
        let acc = m.phi(head, i32t);
        let constant = m.call(head, heap, vec![op218, zero, no, no]);
        let slot = m.bin(head, Bin::Add, gid, three);
        let computed = m.call(head, heap, vec![op218, slot, no, no]);
        let divergent = m.call(head, heap, vec![op218, live[0], no, yes]);
        let mut t = m.call(head, pure, vec![acc, constant]);
        for v in live.iter().copied().chain([computed, divergent]) {
            t = m.call(head, pure, vec![t, v]);
        }
        let orphan = m.bin(head, Bin::Shl, gid, one);
        t = m.bin(head, Bin::Xor, t, orphan);
        for _ in 0..pad {
            t = m.bin(head, Bin::Xor, t, iv);
        }
        let next = m.bin(head, Bin::Add, iv, one);
        m.set_phi(iv, vec![(zero, pre), (next, head)]);
        m.set_phi(acc, vec![(zero, pre), (t, head)]);
        let cont = m.cmp(head, pred::IULT, next, limit);
        m.terminate(head, Term::CondBr(cont, head, exit));
        m.terminate(exit, Term::Ret);
        m.pass_deschoist(&compute_ctx([64, 1, 1], Some(32), 32));
        m.write();
        [constant, computed, divergent, orphan].map(|v| matches!(v, V::Inst(u) if m.blocks[pre].body.contains(&u)))
    }

    #[test]
    fn deschoist_moves_the_handles_and_arithmetic_of_a_loop() {
        // (a heap index marked as differing per lane stays, as the plain hoist leaves it)
        assert_eq!(deschoisted(0, 30), [true, true, false, true]);
        assert_eq!(deschoisted(600, 30), [true, true, false, true]);
    }

    #[test]
    fn deschoist_leaves_a_crowded_loop_of_many_instructions() {
        assert_eq!(deschoisted(MEGA_LOOP_INSTS, 30), [false; 4]);
    }

    #[test]
    fn deschoist_moves_only_the_arithmetic_a_large_loop_moves_for_its_calls() {
        assert_eq!(deschoisted(MEGA_LOOP_INSTS, 10), [true, true, false, false]);
    }

    #[test]
    fn deschoist_moves_calls_only_from_where_every_way_out_passes_and_with_alike_indices() {
        let (mut m, pre) = base_module();
        let i32t = m.int(32);
        let i1t = m.int(1);
        let fty = m.func_ty(i32t, vec![i32t, i32t]);
        m.ptr(fty);
        let flat_ty = m.func_ty(i32t, vec![i32t]);
        m.ptr(flat_ty);
        let flat = m.function("dx.op.flattenedThreadIdInGroup.i32", flat_ty, Some(Attr::ReadNone), false);
        let gid_fn = m.function("dx.op.groupId.i32", fty, Some(Attr::ReadNone), false);
        let sink = m.function("dx.op.bufferStore.i32", fty, None, false);
        let heap_ty = m.func_ty(i32t, vec![i32t, i32t, i1t, i1t]);
        m.ptr(heap_ty);
        let heap = m.function("dx.op.createHandleFromHeap", heap_ty, Some(Attr::ReadNone), false);
        let (zero, one, limit, op218, no) = (m.i32(0), m.i32(1), m.i32(4), m.i32(218), m.bool(false));
        let (op94, op96) = (m.i32(94), m.i32(96));
        let gid = m.call(pre, gid_fn, vec![op94, zero]);
        let tid = m.call(pre, flat, vec![op96]);
        let (head, side, latch, exit) = (m.new_block(), m.new_block(), m.new_block(), m.new_block());
        m.terminate(pre, Term::Br(head));
        let iv = m.phi(head, i32t);
        let odd = m.bin(head, Bin::And, tid, one);
        let take = m.cmp(head, pred::NE, odd, zero);
        m.terminate(head, Term::CondBr(take, side, latch));
        // on one way only: stays
        let in_side = m.call(side, heap, vec![op218, gid, no, no]);
        m.call(side, sink, vec![in_side, iv]);
        m.terminate(side, Term::Br(latch));
        // on every way out: goes; the same with an index that differs per lane stays
        let in_latch = m.call(latch, heap, vec![op218, gid, no, no]);
        let per_lane = m.call(latch, heap, vec![op218, tid, no, no]);
        m.call(latch, sink, vec![in_latch, per_lane]);
        let next = m.bin(latch, Bin::Add, iv, one);
        m.set_phi(iv, vec![(zero, pre), (next, latch)]);
        let cont = m.cmp(latch, pred::IULT, next, limit);
        m.terminate(latch, Term::CondBr(cont, head, exit));
        m.terminate(exit, Term::Ret);
        assert!(m.pass_deschoist(&compute_ctx([64, 1, 1], Some(32), 32)));
        let moved = [in_side, in_latch, per_lane].map(|v| matches!(v, V::Inst(u) if m.blocks[pre].body.contains(&u)));
        assert_eq!(moved, [false, true, false]);
        m.write();
    }

    fn barrier_fn(m: &mut Module) -> V {
        let i32t = m.int(32);
        let void = m.void();
        let bty = m.func_ty(void, vec![i32t, i32t]);
        m.ptr(bty);
        m.function("dx.op.barrier", bty, Some(Attr::NoDuplicate), false)
    }

    fn modes(m: &Module, b: usize) -> Vec<u32> {
        m.blocks[b].body.iter().filter_map(|&i| m.barrier_mode(i)).collect()
    }

    #[test]
    fn d2_1_barrier_removes_redundant_and_preserves_lds_dataflow() {
        let (mut m, b) = base_module();
        let i32t = m.int(32);
        let arr = m.array(64, i32t);
        let lds = m.global("lds", arr, 3);
        let bar = barrier_fn(&mut m);
        let (op80, m_sync, zero, one) = (m.i32(80), m.i32(1 | 8), m.i32(0), m.i32(1));
        let p0 = m.element(b, lds, zero);
        m.store(b, p0, one);
        // two barriers with nothing between them: one
        m.call(b, bar, vec![op80, m_sync]);
        m.call(b, bar, vec![op80, m_sync]);
        let v = m.load(b, p0);
        // after a group memory read, before the next write: stays
        m.call(b, bar, vec![op80, m_sync]);
        m.store(b, p0, v);
        m.terminate(b, Term::Ret);
        optimise_with(&mut m, BASE_OPTS, &compute_ctx([64, 1, 1], Some(32), 32));
        assert_eq!(count_barriers(&m), 2, "redundant barrier gone; dataflow barriers kept");
        m.write();
    }

    #[test]
    fn a_group_of_one_wave_keeps_its_wait() {
        let (mut m, b) = base_module();
        let i32t = m.int(32);
        let arr = m.array(64, i32t);
        let lds = m.global("lds", arr, 3);
        let bar = barrier_fn(&mut m);
        let (op80, m_sync, zero, one) = (m.i32(80), m.i32(1 | 8), m.i32(0), m.i32(1));
        let p0 = m.element(b, lds, zero);
        m.store(b, p0, one);
        m.call(b, bar, vec![op80, m_sync]);
        let v = m.load(b, p0);
        m.store(b, p0, v);
        m.terminate(b, Term::Ret);
        // 32 threads in waves of 32, no branch: the source makes the wait a fence alone
        optimise_with(&mut m, BASE_OPTS, &compute_ctx([32, 1, 1], Some(32), 32));
        assert_eq!(modes(&m, b), [BARRIER_SYNC | BARRIER_TGSM]);
        m.write();
    }

    fn barrier_modes_before_uav_read(mode: u32) -> Vec<u32> {
        let (mut m, b) = base_module();
        let i32t = m.int(32);
        let arr = m.array(64, i32t);
        let lds = m.global("lds", arr, 3);
        let bar = barrier_fn(&mut m);
        let rty = m.func_ty(i32t, vec![i32t, i32t]);
        m.ptr(rty);
        let uav_load = m.function("dx.op.bufferLoad.i32", rty, Some(Attr::ReadOnly), false);
        let (op80, fence, zero, one) = (m.i32(80), m.i32(mode), m.i32(0), m.i32(1));
        let p0 = m.element(b, lds, zero);
        m.store(b, p0, one);
        m.call(b, bar, vec![op80, fence]);
        let seen = m.call(b, uav_load, vec![zero, zero]);
        let p1 = m.element(b, lds, one);
        m.store(b, p1, seen);
        m.terminate(b, Term::Ret);
        optimise_with(&mut m, BASE_OPTS, &compute_ctx([64, 1, 1], Some(32), 32));
        let modes = modes(&m, b);
        m.write();
        modes
    }

    /// VODKA 0.7.2's `narrow_barrier_modes` (60e4ffd) strips the UAV fence of a barrier that no
    /// UAV write or atomic can reach: with no UAV written in the program there is nothing to order.
    /// The wait and the group-memory fence stay.
    #[test]
    fn d2_1_barrier_drops_uav_fence_no_uav_write_reaches() {
        let mode = BARRIER_SYNC | BARRIER_TGSM | BARRIER_UAV_GLOBAL;
        assert_eq!(barrier_modes_before_uav_read(mode), [BARRIER_SYNC | BARRIER_TGSM]);
    }

    #[test]
    fn memory_only_uav_fence_before_uav_reads_survives_without_uav_writes() {
        assert_eq!(barrier_modes_before_uav_read(BARRIER_UAV_GLOBAL), [BARRIER_UAV_GLOBAL]);
    }

    /// Group memory written, a barrier of `mode`, read, then a UAV store at the end.
    fn barrier_before_exit_only_uav_store(mode: u32) -> (Module, u32) {
        let (mut m, entry) = base_module();
        let i32t = m.int(32);
        let i8t = m.int(8);
        let i8p = m.ptr(i8t);
        let voidt = m.void();
        let handle_ty = m.named_struct("dx.types.Handle", vec![i8p]);
        let props_ty = m.named_struct("dx.types.ResourceProperties", vec![i32t, i32t]);
        let bar_fn = barrier_fn(&mut m);
        let ann_ty = m.func_ty(handle_ty, vec![i32t, handle_ty, props_ty]);
        m.ptr(ann_ty);
        let ann_fn = m.function("dx.op.annotateHandle", ann_ty, Some(Attr::ReadNone), false);
        let st_ty = m.func_ty(voidt, vec![i32t, handle_ty, i32t, i32t, i32t, i32t, i32t, i32t, i8t, i32t]);
        m.ptr(st_ty);
        let st_fn = m.function("dx.op.rawBufferStore.i32", st_ty, None, false);
        let arr = m.array(4, i32t);
        let lds = m.global("lds", arr, 3);
        let (zero, four, kmode, k80, k140, k216) = (m.i32(0), m.i32(4), m.i32(mode), m.i32(80), m.i32(140), m.i32(216));
        let (k_uav_kind, mask1, undef_h, undef_i) = (m.i32(0x100b), m.i8(1), m.undef(handle_ty), m.undef(i32t));
        let p0 = m.element(entry, lds, zero);
        m.store(entry, p0, zero);
        let V::Inst(bar) = m.call(entry, bar_fn, vec![k80, kmode]) else { unreachable!() };
        let ld = m.load(entry, p0);
        let props = m.aggregate(props_ty, &[k_uav_kind, zero]);
        let h = m.call(entry, ann_fn, vec![k216, undef_h, props]);
        m.call(entry, st_fn, vec![k140, h, zero, undef_i, ld, undef_i, undef_i, undef_i, mask1, four]);
        m.terminate(entry, Term::Ret);
        (m, bar)
    }

    #[test]
    fn d2_1_strips_uav_fence_on_barrier_before_exit_only_uav_store() {
        let (mut m, bar) = barrier_before_exit_only_uav_store(11);
        assert!(m.pass_barrier(&compute_ctx([256, 1, 1], Some(32), 32)));
        assert_eq!(m.barrier_mode(bar), Some(BARRIER_SYNC | BARRIER_TGSM));
        m.write();
    }

    #[test]
    fn barriers_outside_compute_and_mesh_programs_are_left_alone() {
        let (mut m, bar) = barrier_before_exit_only_uav_store(11);
        let mut ctx = compute_ctx([256, 1, 1], Some(32), 32);
        ctx.is_compute = false;
        assert!(!m.pass_barrier(&ctx));
        assert_eq!(m.barrier_mode(bar), Some(11));
    }

    #[test]
    fn a_program_that_writes_nothing_needs_no_wait() {
        let (mut m, b) = base_module();
        let i32t = m.int(32);
        let bar = barrier_fn(&mut m);
        let rty = m.func_ty(i32t, vec![i32t, i32t]);
        m.ptr(rty);
        let uav_load = m.function("dx.op.bufferLoad.i32", rty, Some(Attr::ReadOnly), false);
        let (op80, zero) = (m.i32(80), m.i32(0));
        let (m9, m11) = (m.i32(9), m.i32(11));
        m.call(b, bar, vec![op80, m9]);
        m.call(b, uav_load, vec![zero, zero]);
        m.call(b, bar, vec![op80, m11]);
        m.terminate(b, Term::Ret);
        assert!(m.pass_barrier(&compute_ctx([64, 1, 1], Some(32), 32)));
        // the UAV fence stays (the program reads UAVs), the wait and the group memory
        // fence go
        assert_eq!(modes(&m, b), [BARRIER_UAV_GLOBAL]);
    }

    #[test]
    fn wavesplit_folds_the_ballot_of_a_condition_every_lane_of_a_full_wave_holds() {
        let ballot_words = |wave: Option<u32>, width: u32| {
            let (mut m, b) = base_module();
            let i32t = m.int(32);
            let i1t = m.int(1);
            let four = m.named_struct("dx.types.fouri32", vec![i32t; 4]);
            let fty = m.func_ty(four, vec![i32t, i1t]);
            m.ptr(fty);
            let ballot = m.function("dx.op.waveActiveBallot", fty, Some(Attr::NoUnwind), false);
            let gty = m.func_ty(i32t, vec![i32t, i32t]);
            m.ptr(gty);
            let gid_fn = m.function("dx.op.groupId.i32", gty, Some(Attr::ReadNone), false);
            let (op116, op94, zero, three) = (m.i32(116), m.i32(94), m.i32(0), m.i32(3));
            let gid = m.call(b, gid_fn, vec![op94, zero]);
            let c = m.cmp(b, super::super::pred::IULT, gid, three);
            let r = m.call(b, ballot, vec![op116, c]);
            let arr = m.array(8, i32t);
            let lds = m.global("lds", arr, 3);
            for k in 0..4 {
                let w = m.extract(b, r, k);
                let at = m.i32(k);
                let p = m.element(b, lds, at);
                m.store(b, p, w);
            }
            m.terminate(b, Term::Ret);
            let mut ctx = compute_ctx([width, 1, 1], wave, 32);
            ctx.title_lds_dwords = 8;
            ctx.total_lds_dwords = 8;
            m.pass_wavesplit(&ctx);
            let words: Vec<String> = m.blocks[b]
                .body
                .iter()
                .filter_map(|&i| match m.insts[i as usize].op {
                    Op::Store(_, v) => Some(match (v, m.int_k(v)) {
                        (_, Some((_, k))) => format!("{k:#x}"),
                        (V::Inst(j), None) => match m.insts[j as usize].op {
                            Op::Select(_, t, _) => format!("c?{:#x}", m.int_k(t).map_or(0, |x| x.1)),
                            Op::Extract(..) => "ballot".into(),
                            _ => "?".into(),
                        },
                        _ => "?".into(),
                    }),
                    _ => None,
                })
                .collect();
            m.write();
            words.join(" ")
        };
        assert_eq!(ballot_words(Some(32), 64), "c?0xffffffff 0x0 0x0 0x0");
        // no wave size required, or a width the waves do not fill
        assert_eq!(ballot_words(None, 64), "ballot ballot ballot ballot");
        assert_eq!(ballot_words(Some(32), 48), "ballot ballot ballot ballot");
    }
}
