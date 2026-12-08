//! OxiIR reference-count optimiser (stage 8.Perf, slice 1) and the static
//! reference-count model it relies on.
//!
//! # The model
//!
//! `docs/oxiscript/ir.md` section 4 gives every SSA value of managed type a *static owned
//! count*. [`check_func`] computes it by a forward dataflow over the CFG (entry state of
//! a block = exit state of a predecessor, all predecessors must agree) and reports every
//! place where the program does not follow the contract: a `release` or a consuming use
//! at count 0, a join with disagreeing counts, a `ret` that leaves a count behind. The
//! optimiser only touches a function whose model is consistent; an inconsistent function
//! is left exactly as the lowering made it (and counted in [`OptStats::funcs_skipped`]).
//!
//! `opt`/`unopt` results are aliases of their operand: the lowering retains the one and
//! releases the other, so the model counts per *root* (the value at the end of the alias
//! chain). `null` and `str.const` roots are immortal (no count).
//!
//! # The transformation: balanced pair elision
//!
//! `retain x ... release x` in one block is deleted when the retained reference is
//! provably not needed in between (rules R1-R4 in `docs/stages/8.Perf/implementation.md`):
//!
//! * R1 consumption: a consuming use of `x` in the window must leave the count at least
//!   what the consumption needs *without* the retain (this is the "last-use move":
//!   `retain x; setfield o.f = x; release x` becomes `setfield o.f = x`).
//! * R2 protection: a borrowing use needs either an owned count of at least one without
//!   the retain, or `x` is a borrowed parameter, or no operation that can drop a
//!   reference (calls, stores of managed values, releases of non-leaf values, `clone`)
//!   lies between the retain and that use (the use itself included).
//! * R3 copy-on-write: no `is_unique` in the window (the retain may be the only thing
//!   that makes a struct look shared).
//! * R4 no other `retain` of the same root inside the window (inner pairs go first).
//!
//! Removing a balanced pair does not change the exit state of the block, so the entry
//! states computed once stay valid.
//!
//! Also removed: `retain`/`release` of an immortal root (`null`, `str.const`).

#![allow(clippy::needless_range_loop, clippy::collapsible_if, clippy::unused_self, clippy::too_many_arguments, clippy::type_complexity)]

use crate::type_graph::{strip_opt, NodeId, TypeGraph};
use crate::types::*;
use std::collections::{BTreeMap, HashMap};

/// Static numbers of one optimisation run (all static: instructions in the IR, not executed ones).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OptStats {
    pub funcs: usize,
    /// Functions the model could not explain; they are left untouched.
    pub funcs_skipped: usize,
    pub retains_before: usize,
    pub releases_before: usize,
    pub retains_after: usize,
    pub releases_after: usize,
    /// Parameters declared `own` (all others are borrowed).
    pub own_params: usize,
    pub params: usize,
    /// Array literals rewritten to one exact-size allocation.
    pub array_literals: usize,
}

impl OptStats {
    pub fn add(&mut self, o: &OptStats) {
        self.funcs += o.funcs;
        self.funcs_skipped += o.funcs_skipped;
        self.retains_before += o.retains_before;
        self.releases_before += o.releases_before;
        self.retains_after += o.retains_after;
        self.releases_after += o.releases_after;
        self.own_params += o.own_params;
        self.params += o.params;
        self.array_literals += o.array_literals;
    }
    /// Percentage of retain+release instructions removed.
    pub fn removed_percent(&self) -> f64 {
        let b = self.retains_before + self.releases_before;
        let a = self.retains_after + self.releases_after;
        if b == 0 {
            0.0
        } else {
            100.0 * (b - a) as f64 / b as f64
        }
    }
}

/// Blocks longer than this are not searched for pairs (keeps the pass linear-ish).
const MAX_BLOCK: usize = 4000;
/// A pair whose window is longer than this is not considered.
const MAX_WINDOW: usize = 400;

type State = BTreeMap<u32, i32>;

struct DropInfo<'a> {
    tg: &'a TypeGraph,
    func_ix: &'a BTreeMap<String, usize>,
    drops: &'a [Vec<u64>],
}

struct Model<'a> {
    m: &'a Module,
    f: &'a Func,
    funcs: HashMap<&'a str, &'a Func>,
    /// alias root of every value
    root: Vec<u32>,
    immortal: Vec<bool>,
    is_param_borrowed: Vec<bool>,
    drop_info: Option<DropInfo<'a>>,
}

fn managed(f: &Func, v: ValueId) -> bool {
    f.ty(v).is_managed()
}

fn has_bit(bits: &[u64], idx: usize) -> bool {
    (bits[idx / 64] >> (idx % 64)) & 1 != 0
}

fn or_bits(dst: &mut [u64], src: &[u64]) {
    for (d, s) in dst.iter_mut().zip(src.iter()) {
        *d |= *s;
    }
}

struct CallGraphDrops<'a> {
    tg: &'a TypeGraph,
    func_ix: BTreeMap<String, usize>,
    edges: Vec<Vec<usize>>,
    direct: Vec<Vec<u64>>,
    drops: Vec<Vec<u64>>,
    order: Vec<usize>,
    /// Strongly connected component of every function, and the members of every component
    /// (ascending function index).
    scc: Vec<usize>,
    scc_members: Vec<Vec<usize>>,
    /// Component summaries already refreshed against the final summaries of their callees.
    scc_fresh: Vec<bool>,
}

/// Recursive components larger than this keep the conservative summary of the unoptimised module
/// (still a superset of what they can drop): bounds the summary maintenance per optimised function
/// (BA-P2c-01, previously a whole-module fixpoint after every changed function).
const SCC_REFRESH_MAX: usize = 64;

impl<'a> CallGraphDrops<'a> {
    fn build(m: &Module, tg: &'a TypeGraph) -> CallGraphDrops<'a> {
        let nf = m.funcs.len();
        let words = tg.words();
        let mut func_ix = BTreeMap::new();
        for (i, f) in m.funcs.iter().enumerate() {
            func_ix.insert(f.name.clone(), i);
        }
        let mut edges = vec![Vec::new(); nf];
        let mut direct = vec![vec![0u64; words]; nf];
        for (i, f) in m.funcs.iter().enumerate() {
            Self::scan_func(m, f, tg, &func_ix, &mut direct[i], &mut edges[i]);
        }
        let drops = vec![vec![0u64; words]; nf];
        let order = Self::compute_post_order(&edges);
        let (scc, scc_members) = Self::compute_sccs(&edges);
        let scc_fresh = vec![false; scc_members.len()];
        let mut cg = CallGraphDrops {
            tg,
            func_ix,
            edges,
            direct,
            drops,
            order,
            scc,
            scc_members,
            scc_fresh,
        };
        cg.recompute_closure();
        cg
    }

    fn scan_func(
        m: &Module,
        f: &Func,
        tg: &TypeGraph,
        func_ix: &BTreeMap<String, usize>,
        bits: &mut [u64],
        edges: &mut Vec<usize>,
    ) {
        for b in &f.blocks {
            for inst in &b.insts {
                match &inst.op {
                    Op::Release { val }
                    | Op::SetField { val, init: false, .. }
                    | Op::ArraySet { val, .. } => {
                        if let Some(node) = tg.node_of_ty(f.ty(*val)) {
                            or_bits(bits, tg.reach_set(node));
                        }
                    }
                    Op::GlobalSet { name, val } => {
                        let gty = m.global(name).map_or_else(|| f.ty(*val), |g| &g.ty);
                        if let Some(node) = tg.node_of_ty(gty) {
                            or_bits(bits, tg.reach_set(node));
                        }
                    }
                    Op::ArrayPop { arr } => {
                        if let Ty::Array(e) = strip_opt(f.ty(*arr)) {
                            if let Some(node) = tg.node_of_ty(e) {
                                or_bits(bits, tg.reach_set(node));
                            }
                        }
                    }
                    Op::Call { callee, .. } => {
                        if let Some(&ci) = func_ix.get(callee.as_str()) {
                            edges.push(ci);
                        } else {
                            or_bits(bits, tg.reach_set(NodeId::TOP));
                        }
                    }
                    Op::CallClosure { .. }
                    | Op::Intrinsic { .. }
                    | Op::Load { .. }
                    | Op::Store { .. } => {
                        or_bits(bits, tg.reach_set(NodeId::TOP));
                    }
                    _ => {}
                }
            }
        }
        edges.sort_unstable();
        edges.dedup();
    }

    fn compute_post_order(edges: &[Vec<usize>]) -> Vec<usize> {
        let n = edges.len();
        let mut state = vec![0u8; n];
        let mut order = Vec::with_capacity(n);
        let mut stack: Vec<(usize, usize)> = Vec::new();
        for start in 0..n {
            if state[start] != 0 {
                continue;
            }
            state[start] = 1;
            stack.push((start, 0));
            while let Some((u, ei)) = stack.last_mut() {
                let u = *u;
                if *ei < edges[u].len() {
                    let v = edges[u][*ei];
                    *ei += 1;
                    if state[v] == 0 {
                        state[v] = 1;
                        stack.push((v, 0));
                    }
                } else {
                    stack.pop();
                    state[u] = 2;
                    order.push(u);
                }
            }
        }
        order
    }

    fn recompute_closure(&mut self) {
        for (d, s) in self.drops.iter_mut().zip(self.direct.iter()) {
            d.copy_from_slice(s);
        }
        let words = self.tg.words();
        let mut changed = true;
        while changed {
            changed = false;
            for &u in &self.order {
                for &v in &self.edges[u] {
                    if u == v {
                        continue;
                    }
                    for w in 0..words {
                        let old = self.drops[u][w];
                        let new = old | self.drops[v][w];
                        if new != old {
                            self.drops[u][w] = new;
                            changed = true;
                        }
                    }
                }
            }
        }
    }

    /// Strongly connected components (iterative Tarjan, deterministic: roots and edges in index
    /// order). Returns the component of every node and the sorted members of every component.
    fn compute_sccs(edges: &[Vec<usize>]) -> (Vec<usize>, Vec<Vec<usize>>) {
        const UNSEEN: usize = usize::MAX;
        let n = edges.len();
        let mut index = vec![UNSEEN; n];
        let mut low = vec![0usize; n];
        let mut on_stack = vec![false; n];
        let mut comp = vec![UNSEEN; n];
        let mut members: Vec<Vec<usize>> = Vec::new();
        let mut stack: Vec<usize> = Vec::new();
        let mut call: Vec<(usize, usize)> = Vec::new();
        let mut next = 0usize;
        for start in 0..n {
            if index[start] != UNSEEN {
                continue;
            }
            index[start] = next;
            low[start] = next;
            next += 1;
            stack.push(start);
            on_stack[start] = true;
            call.push((start, 0));
            while let Some(&mut (u, ref mut ei)) = call.last_mut() {
                if *ei < edges[u].len() {
                    let v = edges[u][*ei];
                    *ei += 1;
                    if index[v] == UNSEEN {
                        index[v] = next;
                        low[v] = next;
                        next += 1;
                        stack.push(v);
                        on_stack[v] = true;
                        call.push((v, 0));
                    } else if on_stack[v] {
                        low[u] = low[u].min(index[v]);
                    }
                } else {
                    call.pop();
                    if let Some(&(p, _)) = call.last() {
                        low[p] = low[p].min(low[u]);
                    }
                    if low[u] == index[u] {
                        let id = members.len();
                        let mut ms = Vec::new();
                        while let Some(w) = stack.pop() {
                            on_stack[w] = false;
                            comp[w] = id;
                            ms.push(w);
                            if w == u {
                                break;
                            }
                        }
                        ms.sort_unstable();
                        members.push(ms);
                    }
                }
            }
        }
        (comp, members)
    }

    /// Least fixpoint of the summaries of one component, given the current summaries of its
    /// callees outside it (all final: callees are optimised first). Large components are left
    /// at their conservative initial summary.
    fn refresh_scc(&mut self, s: usize) {
        let members = &self.scc_members[s];
        if members.len() > SCC_REFRESH_MAX {
            return;
        }
        for &u in members {
            let mut bits = self.direct[u].clone();
            for &v in &self.edges[u] {
                if self.scc[v] != s {
                    or_bits(&mut bits, &self.drops[v]);
                }
            }
            self.drops[u] = bits;
        }
        let mut changed = members.len() > 1;
        while changed {
            changed = false;
            for &u in members {
                for &v in &self.edges[u] {
                    if v == u || self.scc[v] != s {
                        continue;
                    }
                    for w in 0..self.drops[u].len() {
                        let new = self.drops[u][w] | self.drops[v][w];
                        if new != self.drops[u][w] {
                            self.drops[u][w] = new;
                            changed = true;
                        }
                    }
                }
            }
        }
    }

    /// Before optimising `fi`: the first member of a component refreshes the component's
    /// summaries against its (already optimised) callees.
    fn before_func(&mut self, fi: usize) {
        let s = self.scc[fi];
        if !self.scc_fresh[s] {
            self.scc_fresh[s] = true;
            self.refresh_scc(s);
        }
    }

    /// After `fi` changed: rescan it and refresh its component.
    fn update_func(&mut self, m: &Module, fi: usize) {
        let words = self.tg.words();
        let mut new_bits = vec![0u64; words];
        let mut new_edges = Vec::new();
        Self::scan_func(
            m,
            &m.funcs[fi],
            self.tg,
            &self.func_ix,
            &mut new_bits,
            &mut new_edges,
        );
        if new_bits != self.direct[fi] {
            self.direct[fi] = new_bits;
            // Pair elision never adds or removes calls; keep the edges (and components) of the
            // initial scan, a superset if it ever did.
            debug_assert_eq!(new_edges, self.edges[fi]);
            self.refresh_scc(self.scc[fi]);
        }
    }
}

impl<'a> Model<'a> {
    fn new(m: &'a Module, f: &'a Func) -> Model<'a> {
        Self::with_funcs(m, f, m.funcs.iter().map(|g| (g.name.as_str(), g)).collect())
    }

    /// `funcs` maps callee names for the count model; empty when `drop_info` provides the index
    /// (building the map per function made optimisation quadratic in the number of functions).
    fn with_funcs(m: &'a Module, f: &'a Func, funcs: HashMap<&'a str, &'a Func>) -> Model<'a> {
        let n = f.values.len();
        let mut parent: Vec<u32> = (0..n as u32).collect();
        let mut immortal = vec![false; n];
        for b in &f.blocks {
            for i in &b.insts {
                match &i.op {
                    Op::Opt { val } | Op::Unopt { val } => {
                        if let Some(r) = i.results.first() {
                            parent[r.0 as usize] = val.0;
                        }
                    }
                    Op::Null | Op::Uninit | Op::StrConst { .. } => {
                        for r in &i.results {
                            immortal[r.0 as usize] = true;
                        }
                    }
                    _ => {}
                }
            }
        }
        // resolve chains (bounded: a chain cannot be longer than the number of values)
        let mut root = vec![0u32; n];
        for v in 0..n {
            let mut c = v as u32;
            let mut steps = 0;
            while parent[c as usize] != c && steps <= n {
                c = parent[c as usize];
                steps += 1;
            }
            root[v] = c;
        }
        let mut is_param_borrowed = vec![false; n];
        for p in &f.params {
            if !p.own {
                is_param_borrowed[p.value.0 as usize] = true;
            }
        }
        Model {
            m,
            f,
            funcs,
            root,
            immortal,
            is_param_borrowed,
            drop_info: None,
        }
    }

    fn with_drops(
        m: &'a Module,
        f: &'a Func,
        tg: &'a TypeGraph,
        func_ix: &'a BTreeMap<String, usize>,
        drops: &'a [Vec<u64>],
    ) -> Model<'a> {
        let mut model = Self::with_funcs(m, f, HashMap::new());
        model.drop_info = Some(DropInfo { tg, func_ix, drops });
        model
    }

    fn r(&self, v: ValueId) -> u32 {
        self.root[v.0 as usize]
    }

    /// The internal function called `name`, if any.
    fn callee(&self, name: &str) -> Option<&'a Func> {
        match &self.drop_info {
            Some(info) => info.func_ix.get(name).map(|&i| &self.m.funcs[i]),
            None => self.funcs.get(name).copied(),
        }
    }

    /// Tracked (managed, not immortal) root of an operand.
    fn tracked(&self, v: ValueId) -> Option<u32> {
        if !managed(self.f, v) {
            return None;
        }
        let r = self.r(v);
        if self.immortal[r as usize] {
            None
        } else {
            Some(r)
        }
    }

    /// Operand occurrences consumed by `op` (managed ones only). `None` = unknown callee.
    fn consumed(&self, op: &Op) -> Option<Vec<ValueId>> {
        let mut v = Vec::new();
        match op {
            Op::SetField { val, .. } | Op::ArraySet { val, .. } | Op::ArrayPush { val, .. } | Op::GlobalSet { val, .. } => {
                if managed(self.f, *val) {
                    v.push(*val);
                }
            }
            Op::ClosureNew { captures, .. } => {
                for c in captures {
                    if managed(self.f, *c) {
                        v.push(*c);
                    }
                }
            }
            Op::Call { callee, args } => {
                if let Some(g) = self.callee(callee) {
                    if g.params.len() != args.len() {
                        return None;
                    }
                    for (a, p) in args.iter().zip(&g.params) {
                        if p.own && managed(self.f, *a) {
                            v.push(*a);
                        }
                    }
                } else if self.m.import(callee).is_some() {
                    for a in args {
                        if matches!(self.f.ty(*a), Ty::Fn(_)) {
                            v.push(*a);
                        }
                    }
                } else {
                    return None;
                }
            }
            Op::Intrinsic { .. } | Op::Load { .. } | Op::Store { .. } => return None,
            _ => {}
        }
        Some(v)
    }

    /// Initial count of each managed result of `op`.
    fn result_count(&self, op: &Op) -> i32 {
        match op {
            Op::Alloc(_)
            | Op::Clone { .. }
            | Op::ArrayNew { .. }
            | Op::ArrayEmpty
            | Op::ArrayConst { .. }
            | Op::ArrayPop { .. }
            | Op::StrFromUtf8 { .. }
            | Op::StrConcat { .. }
            | Op::StrSlice { .. }
            | Op::StrFromF64 { .. }
            | Op::StrFromF32 { .. }
            | Op::ClosureNew { .. }
            | Op::Call { .. }
            | Op::CallClosure { .. } => 1,
            _ => 0,
        }
    }

    /// Can `op` drop a reference that protects a value of type `xty`? Uses
    /// type-graph reachability and transitive call-graph drop sets: a store,
    /// release, `array.pop`, or call that cannot reach `xty` cannot drop it.
    fn dangerous(&self, op: &Op, xty: &Ty) -> bool {
        let Some(info) = &self.drop_info else {
            return true;
        };
        let Some(xnode) = info.tg.node_of_ty(xty) else {
            return false;
        };
        match op {
            Op::Call { callee, .. } => {
                if let Some(&ci) = info.func_ix.get(callee.as_str()) {
                    has_bit(&info.drops[ci], xnode.0)
                } else {
                    true
                }
            }
            Op::CallClosure { .. }
            | Op::Intrinsic { .. }
            | Op::Clone { .. }
            | Op::Load { .. }
            | Op::Store { .. } => true,
            Op::SetField {
                val, init: false, ..
            }
            | Op::ArraySet { val, .. }
            // `array.push` never drops an old element, but if `val` can reach
            // `xty` it can close a reference cycle; eliding a borrow pair on the
            // receiver when `val` was moved would leave zero `release` calls on
            // the cycle and prevent Bacon-Rajan from buffering any candidate.
            | Op::ArrayPush { val, .. } => {
                managed(self.f, *val) && info.tg.can_reach_ty(self.f.ty(*val), xty)
            }
            Op::GlobalSet { name, val } => {
                let gty = self.m.global(name).map_or_else(|| self.f.ty(*val), |g| &g.ty);
                gty.is_managed() && info.tg.can_reach_ty(gty, xty)
            }
            Op::ArrayPop { arr } => {
                if let Ty::Array(e) = strip_opt(self.f.ty(*arr)) {
                    e.is_managed() && info.tg.can_reach_ty(e, xty)
                } else {
                    false
                }
            }
            Op::Release { val } => {
                managed(self.f, *val) && info.tg.can_reach_ty(self.f.ty(*val), xty)
            }
            _ => false,
        }
    }

    fn apply_consume(&self, st: &mut State, v: ValueId, errs: &mut Vec<String>, what: &str) {
        if let Some(r) = self.tracked(v) {
            let e = st.entry(r).or_insert(0);
            if *e < 1 {
                errs.push(format!("{what}: %{} consumed at count {}", self.f.value(v).name, *e));
            }
            *e -= 1;
            if *e == 0 {
                st.remove(&r);
            }
        }
    }

    /// Simulate one instruction on `st`; push model violations to `errs`.
    fn step(&self, st: &mut State, inst: &Inst, errs: &mut Vec<String>) -> bool {
        let Some(cons) = self.consumed(&inst.op) else {
            errs.push("unsupported op or callee for the count model".to_string());
            return false;
        };
        match &inst.op {
            Op::Retain { val } => {
                if let Some(r) = self.tracked(*val) {
                    *st.entry(r).or_insert(0) += 1;
                }
            }
            Op::Release { val } => {
                if let Some(r) = self.tracked(*val) {
                    let e = st.entry(r).or_insert(0);
                    if *e < 1 {
                        errs.push(format!("release of %{} at count {}", self.f.value(*val).name, *e));
                    }
                    *e -= 1;
                    if *e == 0 {
                        st.remove(&r);
                    }
                }
            }
            _ => {
                for c in cons {
                    self.apply_consume(st, c, errs, "consume");
                }
                let n = self.result_count(&inst.op);
                if n > 0 {
                    for r in &inst.results {
                        if managed(self.f, *r) && !self.immortal[self.r(*r) as usize] && self.r(*r) == r.0 {
                            st.insert(r.0, n);
                        }
                    }
                }
            }
        }
        true
    }

    /// Entry states of all reachable blocks, or the violations found.
    fn entry_states(&self) -> Result<Vec<Option<State>>, Vec<String>> {
        let f = self.f;
        let nb = f.blocks.len();
        let mut entry: Vec<Option<State>> = vec![None; nb];
        let mut st0 = State::new();
        for p in &f.params {
            if p.own {
                if let Some(r) = self.tracked(p.value) {
                    st0.insert(r, 1);
                }
            }
        }
        entry[0] = Some(st0);
        let mut work = vec![0usize];
        let mut errs = Vec::new();
        while let Some(bi) = work.pop() {
            let b = &f.blocks[bi];
            let mut st = entry[bi].clone().unwrap_or_default();
            for inst in &b.insts {
                if !self.step(&mut st, inst, &mut errs) {
                    return Err(errs);
                }
            }
            let edge = |t: &Target, st: &State, errs: &mut Vec<String>, work: &mut Vec<usize>, entry: &mut Vec<Option<State>>| {
                let mut s = st.clone();
                for a in &t.args {
                    self.apply_consume(&mut s, *a, errs, "branch argument");
                }
                let tb = &f.blocks[t.block.0 as usize];
                for p in &tb.params {
                    if let Some(r) = self.tracked(*p) {
                        s.insert(r, 1);
                    }
                }
                let ti = t.block.0 as usize;
                match &entry[ti] {
                    None => {
                        entry[ti] = Some(s);
                        work.push(ti);
                    }
                    Some(old) => {
                        if *old != s {
                            errs.push(format!("join {} reached with different counts", tb.label));
                        }
                    }
                }
            };
            match &b.term {
                Terminator::Br(t) => edge(t, &st, &mut errs, &mut work, &mut entry),
                Terminator::BrIf { then, els, .. } => {
                    edge(then, &st, &mut errs, &mut work, &mut entry);
                    edge(els, &st, &mut errs, &mut work, &mut entry);
                }
                Terminator::Switch { cases, default, .. } => {
                    for (_, t) in cases {
                        edge(t, &st, &mut errs, &mut work, &mut entry);
                    }
                    edge(default, &st, &mut errs, &mut work, &mut entry);
                }
                Terminator::Ret(vs) => {
                    for v in vs {
                        self.apply_consume(&mut st, *v, &mut errs, "return");
                    }
                    if !st.is_empty() {
                        errs.push(format!("leak at ret in {}: {} reference(s) left", b.label, st.values().sum::<i32>()));
                    }
                }
                Terminator::Trap(_) => {}
            }
            if !errs.is_empty() {
                return Err(errs);
            }
        }
        Ok(entry)
    }
}

/// Check the reference-count model of one function (empty = consistent).
pub fn check_func(m: &Module, f: &Func) -> Vec<String> {
    match Model::new(m, f).entry_states() {
        Ok(_) => Vec::new(),
        Err(e) => e.into_iter().map(|s| format!("{}: {s}", f.name)).collect(),
    }
}

/// Check every function of a module (the RC-balance check of the optimiser's tests).
pub fn check_module(m: &Module) -> Vec<String> {
    m.funcs.iter().flat_map(|f| check_func(m, f)).collect()
}

/// Static retain/release counts of a module.
pub fn count_rc(m: &Module) -> (usize, usize) {
    let (mut a, mut b) = (0, 0);
    for f in &m.funcs {
        for bl in &f.blocks {
            for i in &bl.insts {
                match i.op {
                    Op::Retain { .. } => a += 1,
                    Op::Release { .. } => b += 1,
                    _ => {}
                }
            }
        }
    }
    (a, b)
}

/// Optimise a module in place. `level` 0 does nothing.
pub fn optimize(m: &mut Module, level: u8) -> OptStats {
    let mut stats = OptStats::default();
    let (r0, l0) = count_rc(m);
    stats.retains_before = r0;
    stats.releases_before = l0;
    for f in &m.funcs {
        stats.params += f.params.len();
        stats.own_params += f.params.iter().filter(|p| p.own).count();
    }
    if level == 0 {
        stats.retains_after = r0;
        stats.releases_after = l0;
        stats.funcs = m.funcs.len();
        return stats;
    }
    let tg = TypeGraph::build(m);
    let mut cg = CallGraphDrops::build(m, &tg);
    let order = cg.order.clone();
    for fi in order {
        stats.funcs += 1;
        cg.before_func(fi);
        let opt_g = {
            let mref: &Module = m;
            let f = &mref.funcs[fi];
            let model = Model::with_drops(mref, f, &tg, &cg.func_ix, &cg.drops);
            match model.entry_states() {
                Err(_) => {
                    stats.funcs_skipped += 1;
                    None
                }
                Ok(entry) => {
                    let mut g = f.clone();
                    if opt_func(&model, &entry, &mut g) {
                        Some(g)
                    } else {
                        None
                    }
                }
            }
        };
        if let Some(g) = opt_g {
            m.funcs[fi] = g;
            cg.update_func(m, fi);
        }
    }
    for (i, t) in m.types.iter_mut().enumerate() {
        let has_hint = t
            .attrs
            .iter()
            .any(|a| a.name == "acyclic" || a.name == "cyclic");
        if !has_hint && tg.is_acyclic_decl(i) {
            t.attrs.push(Attr {
                name: "acyclic".to_string(),
                args: Vec::new(),
            });
        }
    }
    for f in &mut m.funcs {
        stats.array_literals += array_literals(f);
    }
    let (r1, l1) = count_rc(m);
    stats.retains_after = r1;
    stats.releases_after = l1;
    stats
}

fn opt_func(model: &Model<'_>, entry: &[Option<State>], g: &mut Func) -> bool {
    let mut any_removed = false;
    for bi in 0..g.blocks.len() {
        let Some(st0) = entry[bi].as_ref() else { continue };
        let insts = &g.blocks[bi].insts;
        let n = insts.len();
        let mut removed = vec![false; n];
        // immortal roots
        for (k, i) in insts.iter().enumerate() {
            if let Op::Retain { val } | Op::Release { val } = &i.op {
                if managed(model.f, *val) && model.immortal[model.r(*val) as usize] {
                    removed[k] = true;
                }
            }
        }
        if n <= MAX_BLOCK {
            let mut changed = true;
            let mut rounds = 0;
            while changed && rounds < 4 {
                changed = false;
                rounds += 1;
                for i in 0..n {
                    if removed[i] {
                        continue;
                    }
                    let Op::Retain { val } = &insts[i].op else { continue };
                    let Some(x) = model.tracked(*val) else { continue };
                    if let Some(j) = try_pair(model, st0, insts, &removed, i, x) {
                        removed[i] = true;
                        removed[j] = true;
                        changed = true;
                    }
                }
            }
        }
        if removed.iter().any(|r| *r) {
            any_removed = true;
            let old = std::mem::take(&mut g.blocks[bi].insts);
            g.blocks[bi].insts = old.into_iter().zip(removed).filter(|(_, r)| !*r).map(|(i, _)| i).collect();
        }
    }
    any_removed
}

/// Count of root `x` before instruction `upto` (exclusive), from the block entry state.
fn count_before(model: &Model<'_>, st0: &State, insts: &[Inst], removed: &[bool], upto: usize, x: u32) -> i32 {
    let mut a = st0.get(&x).copied().unwrap_or(0);
    for (k, i) in insts.iter().enumerate().take(upto) {
        if removed[k] {
            continue;
        }
        a += delta(model, i, x);
    }
    a
}

/// Change of the count of root `x` caused by `inst`.
fn delta(model: &Model<'_>, inst: &Inst, x: u32) -> i32 {
    let mut d = 0;
    match &inst.op {
        Op::Retain { val } if model.tracked(*val) == Some(x) => d += 1,
        Op::Release { val } if model.tracked(*val) == Some(x) => d -= 1,
        Op::Retain { .. } | Op::Release { .. } => {}
        op => {
            if let Some(c) = model.consumed(op) {
                for v in c {
                    if model.tracked(v) == Some(x) {
                        d -= 1;
                    }
                }
            }
            if model.result_count(op) > 0 {
                for r in &inst.results {
                    if r.0 == x && model.r(*r) == x {
                        d += model.result_count(op);
                    }
                }
            }
        }
    }
    d
}

/// Find the release that pairs with the retain at `i` and check rules R1-R4.
fn try_pair(model: &Model<'_>, st0: &State, insts: &[Inst], removed: &[bool], i: usize, x: u32) -> Option<usize> {
    // the nearest later release of x; another retain of x first means "not now" (R4)
    let mut j = None;
    for (k, ins) in insts.iter().enumerate().skip(i + 1) {
        if removed[k] {
            continue;
        }
        if k - i > MAX_WINDOW {
            return None;
        }
        match &ins.op {
            Op::Retain { val } if model.tracked(*val) == Some(x) => return None,
            Op::Release { val } if model.tracked(*val) == Some(x) => {
                j = Some(k);
                break;
            }
            _ => {}
        }
    }
    let j = j?;
    // count including the retain
    let mut a = count_before(model, st0, insts, removed, i + 1, x);
    let mut consumed_any = false;
    let mut danger_since = false;
    let param_borrowed = model.is_param_borrowed[x as usize];
    for (k, ins) in insts.iter().enumerate().take(j).skip(i + 1) {
        if removed[k] {
            continue;
        }
        let op = &ins.op;
        if matches!(op, Op::IsUnique { .. }) {
            return None;
        }
        let cons = model.consumed(op)?;
        let n_cons = cons.iter().filter(|v| model.tracked(**v) == Some(x)).count() as i32;
        let b = a - 1;
        // occurrences of x among the operands that are not consumed
        let n_ops = op.operands().iter().filter(|v| model.tracked(**v) == Some(x)).count() as i32;
        let n_borrow = n_ops - n_cons;
        let dang = model.dangerous(op, model.f.ty(ValueId(x)));
        if n_cons > 0 {
            if n_borrow > 0 || b < n_cons {
                return None;
            }
        }
        if n_borrow > 0 && b < 1 && !param_borrowed {
            // a borrow without an owned count of its own: only safe while nothing can drop it
            if consumed_any || danger_since || dang {
                return None;
            }
        }
        if n_cons > 0 {
            consumed_any = true;
        }
        if dang {
            danger_since = true;
        }
        a += delta(model, ins, x);
    }
    Some(j)
}

/// `array.empty` followed by `k` pushes of scalars with nothing but constants in between (an array
/// literal of constants or of existing values) becomes `array.new k` and `k` bounds-checked
/// `array.set`s: the data block is allocated once with the exact size instead of by the growth
/// path of the first push. Same final contents; only the capacity differs (it is exactly `k`).
/// Returns the number of literals rewritten.
fn array_literals(f: &mut Func) -> usize {
    let mut rewritten = 0;
    for bi in 0..f.blocks.len() {
        let insts = std::mem::take(&mut f.blocks[bi].insts);
        let mut out: Vec<Inst> = Vec::with_capacity(insts.len());
        let mut i = 0;
        while i < insts.len() {
            let inst = &insts[i];
            let mut done = false;
            if let (Op::ArrayEmpty, [a]) = (&inst.op, inst.results.as_slice()) {
                let a = *a;
                if let Ty::Array(e) = f.ty(a) {
                    if e.is_scalar() {
                        // scan: only constants and pushes onto `a`
                        let mut j = i + 1;
                        let mut pushes = 0usize;
                        while j < insts.len() {
                            match &insts[j].op {
                                Op::Const(_) => {}
                                Op::ArrayPush { arr, .. } if *arr == a => pushes += 1,
                                _ => break,
                            }
                            j += 1;
                        }
                        if pushes >= 1 && literal_block_is_growth_class(e, pushes) {
                            let loc = inst.loc;
                            let mk = |f: &mut Func| -> ValueId {
                                let id = ValueId(f.values.len() as u32);
                                f.values.push(ValueInfo { name: format!("lit{}", id.0), ty: Ty::I32 });
                                id
                            };
                            let len = mk(f);
                            out.push(Inst { results: vec![len], op: Op::Const(Const::Int(pushes as i128)), loc });
                            out.push(Inst { results: vec![a], op: Op::ArrayNew { len }, loc });
                            let mut k = 0i128;
                            for ins in &insts[i + 1..j] {
                                if let Op::ArrayPush { arr, val } = &ins.op {
                                    let idx = mk(f);
                                    out.push(Inst { results: vec![idx], op: Op::Const(Const::Int(k)), loc: ins.loc });
                                    out.push(Inst { results: vec![], op: Op::ArraySet { arr: *arr, idx, val: *val }, loc: ins.loc });
                                    k += 1;
                                } else {
                                    out.push(ins.clone());
                                }
                            }
                            i = j;
                            rewritten += 1;
                            done = true;
                        }
                    }
                }
            }
            if !done {
                out.push(insts[i].clone());
                i += 1;
            }
        }
        f.blocks[bi].insts = out;
    }
    if rewritten > 0 {
        crate::build::renumber(f);
    }
    rewritten
}

fn elem_bytes(t: &Ty) -> Option<u64> {
    Some(match t {
        Ty::Bool | Ty::I8 | Ty::U8 => 1,
        Ty::I16 | Ty::U16 => 2,
        Ty::I32 | Ty::U32 | Ty::F32 | Ty::Ptr => 4,
        Ty::I64 | Ty::U64 | Ty::F64 => 8,
        _ => return None,
    })
}

/// P-01: the exact-size block of `k` elements must be a block size the growth path allocates for
/// `k` pushes onto an empty array (capacities 4, 8, 16, ... up to the first one >= k, each rounded
/// up to 8 bytes by the runtime), so opt 1 never needs a size class opt 0 does not and its first
/// call costs no more fuel.
fn literal_block_is_growth_class(e: &Ty, k: usize) -> bool {
    let Some(esz) = elem_bytes(e) else { return false };
    let a8 = |b: u64| (b + 7) & !7;
    let want = a8(k as u64 * esz);
    let mut cap = 4u64;
    loop {
        if a8(cap * esz) == want {
            return true;
        }
        if cap >= k as u64 {
            return false;
        }
        cap *= 2;
    }
}
