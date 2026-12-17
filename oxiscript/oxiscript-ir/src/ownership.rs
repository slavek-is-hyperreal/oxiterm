//! The static reference-count model (`docs/oxiscript/ir.md` section 4) and the checks of the Ownership level of
//! the verifier (stage 8.IR2 slice S4, spec 3.7 and 8.4).
//!
//! [`Model`] was `opt::Model` until S4: a forward dataflow over the CFG that gives every managed value an owned
//! count and reports every place where the program leaves the contract. The optimiser still uses it (as its
//! precondition and as the final word on its own output) and the verifier runs it at [`crate::verify::VerifyLevel::Ownership`].
//! Its questions about what an operation may drop go to the effect table ([`crate::effects`]).

#![allow(clippy::needless_range_loop, clippy::collapsible_if, clippy::unused_self, clippy::too_many_arguments, clippy::type_complexity)]

use crate::effects::{op_effects, EffectCtx};
use crate::type_graph::TypeGraph;
use crate::types::*;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) type State = BTreeMap<u32, i32>;

pub(crate) struct Model<'a> {
    pub(crate) m: &'a Module,
    pub(crate) f: &'a Func,
    /// alias root of every value
    pub(crate) root: Vec<u32>,
    pub(crate) immortal: Vec<bool>,
    pub(crate) is_uninit: Vec<bool>,
    pub(crate) is_param_borrowed: Vec<bool>,
    pub(crate) is_block_param_borrowed: Vec<bool>,
    /// Any borrowed block parameter: without one the protected-borrow set is never consulted
    /// and is not tracked (it costs a set copy per edge).
    pub(crate) has_cursors: bool,
    /// The effect table's view of the module (type graph, call index, call summaries).
    pub(crate) ctx: EffectCtx<'a>,
    /// Only for the verifier (never the optimiser, whose decisions stay v1's): value -> object it was loaded from, for
    /// `getfield` of a `#final` field (rule O-4b). Empty = rule not applied.
    pub(crate) final_load: Vec<Option<ValueId>>,
    bridge_borrows: bool,
}

pub(crate) fn managed(f: &Func, v: ValueId) -> bool {
    f.ty(v).is_managed()
}

impl<'a> Model<'a> {
    pub(crate) fn with_drops(
        m: &'a Module,
        f: &'a Func,
        tg: &'a TypeGraph,
        func_ix: &'a BTreeMap<String, usize>,
        drops: &'a [Vec<u64>],
    ) -> Model<'a> {
        let n = f.values.len();
        let mut parent: Vec<u32> = (0..n as u32).collect();
        let mut immortal = vec![false; n];
        let mut is_uninit = vec![false; n];
        for b in &f.blocks {
            for i in &b.insts {
                match &i.op {
                    // O-6: a `refine` is an alias of its operand, like `opt` and `unopt` (it has no run-time effect)
                    Op::Opt { val } | Op::Unopt { val } | Op::Refine { val, .. } => {
                        if let Some(r) = i.results.first() {
                            parent[r.0 as usize] = val.0;
                        }
                    }
                    Op::Null | Op::StrConst { .. } => {
                        for r in &i.results {
                            immortal[r.0 as usize] = true;
                        }
                    }
                    Op::Uninit => {
                        for r in &i.results {
                            immortal[r.0 as usize] = true;
                            is_uninit[r.0 as usize] = true;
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
        let mut is_block_param_borrowed = vec![false; n];
        for b in &f.blocks {
            for (i, p) in b.params.iter().enumerate() {
                if b.is_param_borrowed(i) {
                    is_block_param_borrowed[p.0 as usize] = true;
                }
            }
        }
        Model {
            m,
            f,
            root,
            immortal,
            is_uninit,
            is_param_borrowed,
            has_cursors: is_block_param_borrowed.contains(&true),
            is_block_param_borrowed,
            ctx: EffectCtx { m, tg, func_ix, drops: Some(drops) },
            final_load: Vec::new(),
            bridge_borrows: false,
        }
    }

    /// Verifier only (stage 8.IR2 S6): a `fn` argument of a linked-bridge import (`oxi:rt` `oxb_*`) is **borrowed** for the
    /// call. The bridge's `OxiFn<'a>` never releases the closure (`oxi-bindgen` `callback.rs`: "alive for `'a`, guaranteed
    /// by `eval_args`/`hold`"), unlike a host import, which keeps the closure (`ir.md` 4, `abi.md` 5.4). The optimiser's
    /// model keeps v1's answer (every import consumes), so no optimisation decision changes.
    pub(crate) fn with_bridge_borrows(mut self) -> Model<'a> {
        self.bridge_borrows = true;
        self
    }

    /// Apply rule O-4b of the verifier (`#final` chains are alive while their root is) to this model.
    pub(crate) fn with_finals(mut self, finals: &std::collections::BTreeSet<String>) -> Model<'a> {
        let mut fl = vec![None; self.f.values.len()];
        for b in &self.f.blocks {
            for i in &b.insts {
                if let Op::GetField { field, obj } = &i.op {
                    let key = format!("{}.{}.{}", field.ty, field.variant.as_deref().unwrap_or(""), field.field);
                    if finals.contains(&key) {
                        for r in &i.results {
                            fl[r.0 as usize] = Some(*obj);
                        }
                    }
                }
            }
        }
        self.final_load = fl;
        self
    }

    /// O-4b: a value loaded from a `#final` field of a root this function holds (or of a covered value) is alive as
    /// long as the root is; a root with count `c` needs `c >= k + 1` where `k` consumptions of it happen at the use.
    pub(crate) fn covered(&self, st: &State, r: u32, cons: &BTreeMap<u32, usize>) -> bool {
        let mut x = r;
        for _ in 0..self.final_load.len() {
            let Some(Some(obj)) = self.final_load.get(x as usize) else { return false };
            let ro = self.r(*obj);
            if self.immortal[ro as usize] {
                return true;
            }
            // O-4b: `c >= k + 1` for the `k` positions in which this instruction consumes the *root* of the hop
            let k = cons.get(&ro).copied().unwrap_or(0) as i32;
            if self.is_param_borrowed[ro as usize] || st.get(&ro).copied().unwrap_or(0) > k {
                return true;
            }
            x = ro;
        }
        false
    }

    pub(crate) fn r(&self, v: ValueId) -> u32 {
        self.root[v.0 as usize]
    }

    /// The internal function called `name`, if any.
    pub(crate) fn callee(&self, name: &str) -> Option<&'a Func> {
        self.ctx.func_ix.get(name).map(|&i| &self.m.funcs[i])
    }

    /// Tracked (managed, not immortal) root of an operand.
    pub(crate) fn tracked(&self, v: ValueId) -> Option<u32> {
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
    pub(crate) fn consumed(&self, op: &Op) -> Option<Vec<ValueId>> {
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
                } else if let Some(imp) = self.m.import(callee) {
                    if !(self.bridge_borrows && imp.module == "oxi:rt" && imp.field.starts_with("oxb_")) {
                        for a in args {
                            if matches!(self.f.ty(*a).base(), Ty::Fn(_)) {
                                v.push(*a);
                            }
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
    pub(crate) fn result_count(&self, op: &Op) -> i32 {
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

    /// Can `op` drop a reference that protects a value of type `xty`? The optimiser's barrier 1 of the effect
    /// table ([`op_effects`]): type-graph reachability and transitive call-graph drop sets.
    pub(crate) fn dangerous(&self, op: &Op, xty: &Ty) -> bool {
        op_effects(&self.ctx, self.f, op).dangerous_for(self.ctx.tg, xty)
    }

    /// Can `op` invalidate an active borrow of type `xty` (via a possible drop or an `is_unique` check that
    /// observes the borrowed reference's count)? Barrier 2 of the effect table.
    pub(crate) fn invalidates_borrow(&self, op: &Op, xty: &Ty) -> bool {
        op_effects(&self.ctx, self.f, op).invalidates_borrow(self.ctx.tg, xty)
    }

    fn invalidate_borrows(&self, borrows: &mut BTreeSet<u32>, op: &Op) {
        borrows.retain(|&r| !self.invalidates_borrow(op, self.f.ty(ValueId(r))));
    }

    pub(crate) fn is_alive(&self, st: &State, borrows: &BTreeSet<u32>, r: u32) -> bool {
        st.get(&r).copied().unwrap_or(0) >= 1
            || self.is_param_borrowed[r as usize]
            || borrows.contains(&r)
    }

    pub(crate) fn apply_consume(
        &self,
        st: &mut State,
        v: ValueId,
        errs: &mut Vec<String>,
        blame: &mut BTreeSet<u32>,
        what: &str,
    ) {
        if let Some(r) = self.tracked(v) {
            let e = st.entry(r).or_insert(0);
            if *e < 1 {
                errs.push(format!("{what}: %{} consumed at count {}", self.f.value(v).name, *e));
                blame.insert(r);
            }
            *e -= 1;
            if *e == 0 {
                st.remove(&r);
            }
        }
    }

    /// Simulate one instruction on `(st, borrows)`; push model violations to `errs`.
    pub(crate) fn step(
        &self,
        st: &mut State,
        borrows: &mut BTreeSet<u32>,
        inst: &Inst,
        errs: &mut Vec<String>,
        blame: &mut BTreeSet<u32>,
    ) -> bool {
        let Some(cons) = self.consumed(&inst.op) else {
            errs.push("unsupported op or callee for the count model".to_string());
            return false;
        };
        match &inst.op {
            Op::Retain { val } => {
                if let Some(r) = self.tracked(*val) {
                    if self.is_block_param_borrowed[r as usize] && !self.is_alive(st, borrows, r)
                    {
                        errs.push(format!(
                            "retain of unprotected cursor %{}",
                            self.f.value(*val).name
                        ));
                        blame.insert(r);
                    }
                    *st.entry(r).or_insert(0) += 1;
                }
            }
            Op::Release { val } => {
                if let Some(r) = self.tracked(*val) {
                    let e = st.entry(r).or_insert(0);
                    if *e < 1 {
                        errs.push(format!("release of %{} at count {}", self.f.value(*val).name, *e));
                        blame.insert(r);
                    }
                    *e -= 1;
                    if *e == 0 {
                        st.remove(&r);
                    }
                }
                self.invalidate_borrows(borrows, &inst.op);
            }
            _ => {
                for c in &cons {
                    if let Some(r) = self.tracked(*c) {
                        if self.is_block_param_borrowed[r as usize] {
                            errs.push(format!(
                                "cursor escape: borrowed block parameter %{} cannot be consumed",
                                self.f.value(ValueId(r)).name
                            ));
                            blame.insert(r);
                        }
                    }
                }
                let all_ops = inst.op.operands();
                let mut cons_counts: BTreeMap<u32, usize> = BTreeMap::new();
                for c in &cons {
                    if let Some(r) = self.tracked(*c) {
                        *cons_counts.entry(r).or_insert(0) += 1;
                    }
                }
                let mut op_counts: BTreeMap<u32, usize> = BTreeMap::new();
                for o in &all_ops {
                    if let Some(r) = self.tracked(*o) {
                        *op_counts.entry(r).or_insert(0) += 1;
                    }
                }
                for (r, total) in op_counts {
                    let consumed = cons_counts.get(&r).copied().unwrap_or(0);
                    if total > consumed
                        && self.is_block_param_borrowed[r as usize]
                        && !self.is_alive(st, borrows, r)
                    {
                        errs.push(format!(
                            "use of unprotected cursor %{}",
                            self.f.value(ValueId(r)).name
                        ));
                        blame.insert(r);
                    } else if total > consumed
                        && !self.is_param_borrowed[r as usize]
                        && st.get(&r).copied().unwrap_or(0) < 1
                        && matches!(inst.op, Op::Call { .. } | Op::CallClosure { .. })
                        && self.invalidates_borrow(&inst.op, self.f.ty(ValueId(r)))
                        && !self.covered(st, r, &cons_counts)
                    {
                        // BA-P2d-01: a callee relies on its borrowed arguments staying alive for
                        // the whole call, but a cursor (or a field loaded from one, or any other
                        // load of mutable state) holds no count of its own: a call that can drop
                        // its referent must not receive it uncounted (ir.md "Unprotected borrows").
                        errs.push(format!(
                            "borrowed %{} passed to a call that can drop it",
                            self.f.value(ValueId(r)).name
                        ));
                        blame.insert(r);
                    }
                }
                let container_alive = match &inst.op {
                    Op::GetField { obj, .. } => self
                        .tracked(*obj)
                        .is_none_or(|r| self.is_alive(st, borrows, r)),
                    Op::ArrayGet { arr, .. } => self
                        .tracked(*arr)
                        .is_none_or(|r| self.is_alive(st, borrows, r)),
                    Op::GlobalGet { .. } => true,
                    _ => false,
                };
                for c in cons {
                    self.apply_consume(st, c, errs, blame, "consume");
                }
                self.invalidate_borrows(borrows, &inst.op);
                let n = self.result_count(&inst.op);
                if n > 0 {
                    for r in &inst.results {
                        if managed(self.f, *r)
                            && !self.immortal[self.r(*r) as usize]
                            && self.r(*r) == r.0
                        {
                            st.insert(r.0, n);
                        }
                    }
                } else if self.has_cursors
                    && container_alive
                    && matches!(
                        inst.op,
                        Op::GetField { .. } | Op::ArrayGet { .. } | Op::GlobalGet { .. }
                    )
                {
                    for r in &inst.results {
                        if let Some(rt) = self.tracked(*r) {
                            if rt == r.0 {
                                borrows.insert(rt);
                            }
                        }
                    }
                }
            }
        }
        true
    }

    /// Entry states of all reachable blocks, or the violations found.
    pub(crate) fn entry_states(&self) -> Result<Vec<Option<State>>, Vec<String>> {
        self.entry_states_with_blame(false)
            .map_err(|(errs, _)| errs)
    }

    /// `collect_all`: keep going after a block with violations, so the blame covers every
    /// block (cursor inference then drops every blamed web in one round instead of one per
    /// round, which made it cubic in the number of loops: BA-P2d-03).
    pub(crate) fn entry_states_with_blame(
        &self,
        collect_all: bool,
    ) -> Result<Vec<Option<State>>, (Vec<String>, BTreeSet<u32>)> {
        let f = self.f;
        // suspension points are not RC-modelled (spec 5.3, slice S6): such a function is left as the producer wrote it.
        // Facts are: a `refine` aliases its operand's count (O-6, slice S5) and `assert.fact` borrows its operand
        if f.blocks.iter().any(|b| matches!(b.term, Terminator::Await { .. })) {
            return Err((vec![format!("{}: suspension points are not RC-modelled", f.name)], BTreeSet::new()));
        }
        let nb = f.blocks.len();
        let mut entry: Vec<Option<State>> = vec![None; nb];
        let mut entry_borrows: Vec<Option<BTreeSet<u32>>> = vec![None; nb];
        let mut st0 = State::new();
        for p in &f.params {
            if p.own {
                if let Some(r) = self.tracked(p.value) {
                    st0.insert(r, 1);
                }
            }
        }
        entry[0] = Some(st0);
        entry_borrows[0] = Some(BTreeSet::new());
        let mut work = vec![0usize];
        let mut errs = Vec::new();
        let mut blame = BTreeSet::new();
        while let Some(bi) = work.pop() {
            let b = &f.blocks[bi];
            let mut st = entry[bi].clone().unwrap_or_default();
            let mut borrows = entry_borrows[bi].clone().unwrap_or_default();
            for inst in &b.insts {
                if !self.step(&mut st, &mut borrows, inst, &mut errs, &mut blame) {
                    return Err((errs, blame));
                }
            }
            let edge = |t: &Target,
                        st: &State,
                        borrows: &BTreeSet<u32>,
                        errs: &mut Vec<String>,
                        blame: &mut BTreeSet<u32>,
                        work: &mut Vec<usize>,
                        entry: &mut Vec<Option<State>>,
                        entry_borrows: &mut Vec<Option<BTreeSet<u32>>>| {
                let mut s = st.clone();
                let tb = &f.blocks[t.block.0 as usize];
                for (a, (p, &is_bor)) in t
                    .args
                    .iter()
                    .zip(tb.params.iter().zip(&tb.borrowed))
                {
                    if !is_bor {
                        if let Some(r) = self.tracked(*a) {
                            if self.is_block_param_borrowed[r as usize] {
                                errs.push(format!(
                                    "cursor escape: borrowed block parameter %{} cannot flow into owned block parameter %{}",
                                    self.f.value(ValueId(r)).name,
                                    self.f.value(*p).name
                                ));
                                blame.insert(r);
                            }
                        }
                        self.apply_consume(&mut s, *a, errs, blame, "branch argument");
                    }
                }
                for (a, (p, &is_bor)) in t
                    .args
                    .iter()
                    .zip(tb.params.iter().zip(&tb.borrowed))
                {
                    if is_bor {
                        if self.is_uninit[self.r(*a) as usize] {
                            errs.push(format!(
                                "uninitialised value %{} passed to borrowed block parameter %{}",
                                self.f.value(*a).name,
                                self.f.value(*p).name
                            ));
                            blame.insert(p.0);
                        } else if let Some(r) = self.tracked(*a) {
                            if !self.is_alive(&s, borrows, r) {
                                errs.push(format!(
                                    "unprotected or dead value %{} passed to borrowed block parameter %{}",
                                    self.f.value(*a).name,
                                    self.f.value(*p).name
                                ));
                                blame.insert(p.0);
                                blame.insert(r);
                            }
                        }
                    }
                }
                let mut next_borrows = borrows.clone();
                for (i, p) in tb.params.iter().enumerate() {
                    if tb.is_param_borrowed(i) {
                        if let Some(r) = self.tracked(*p) {
                            next_borrows.insert(r);
                        }
                    } else if let Some(r) = self.tracked(*p) {
                        s.insert(r, 1);
                    }
                }
                let ti = t.block.0 as usize;
                match (&entry[ti], &mut entry_borrows[ti]) {
                    (None, _) => {
                        entry[ti] = Some(s);
                        entry_borrows[ti] = Some(next_borrows);
                        work.push(ti);
                    }
                    (Some(old), Some(old_borrows)) => {
                        if *old == s {
                            let narrowed: BTreeSet<u32> =
                                old_borrows.intersection(&next_borrows).copied().collect();
                            if narrowed != *old_borrows {
                                *old_borrows = narrowed;
                                work.push(ti);
                            }
                        } else {
                            for (k, v) in old {
                                if s.get(k) != Some(v) {
                                    blame.insert(*k);
                                }
                            }
                            for k in s.keys() {
                                if !old.contains_key(k) {
                                    blame.insert(*k);
                                }
                            }
                            errs.push(format!("join {} reached with different counts", tb.label));
                        }
                    }
                    _ => {}
                }
            };
            match &b.term {
                Terminator::Br(t) => edge(
                    t,
                    &st,
                    &borrows,
                    &mut errs,
                    &mut blame,
                    &mut work,
                    &mut entry,
                    &mut entry_borrows,
                ),
                Terminator::BrIf { then, els, .. } => {
                    edge(
                        then,
                        &st,
                        &borrows,
                        &mut errs,
                        &mut blame,
                        &mut work,
                        &mut entry,
                        &mut entry_borrows,
                    );
                    edge(
                        els,
                        &st,
                        &borrows,
                        &mut errs,
                        &mut blame,
                        &mut work,
                        &mut entry,
                        &mut entry_borrows,
                    );
                }
                Terminator::Switch { cases, default, .. } => {
                    for (_, t) in cases {
                        edge(
                            t,
                            &st,
                            &borrows,
                            &mut errs,
                            &mut blame,
                            &mut work,
                            &mut entry,
                            &mut entry_borrows,
                        );
                    }
                    edge(
                        default,
                        &st,
                        &borrows,
                        &mut errs,
                        &mut blame,
                        &mut work,
                        &mut entry,
                        &mut entry_borrows,
                    );
                }
                Terminator::Ret(vs) => {
                    for v in vs {
                        if let Some(r) = self.tracked(*v) {
                            if self.is_block_param_borrowed[r as usize] {
                                errs.push(format!(
                                    "cursor escape: borrowed block parameter %{} cannot be returned",
                                    self.f.value(ValueId(r)).name
                                ));
                                blame.insert(r);
                            }
                        }
                        self.apply_consume(&mut st, *v, &mut errs, &mut blame, "return");
                    }
                    if !st.is_empty() {
                        for k in st.keys() {
                            blame.insert(*k);
                        }
                        errs.push(format!(
                            "leak at ret in {}: {} reference(s) left",
                            b.label,
                            st.values().sum::<i32>()
                        ));
                    }
                }
                Terminator::Trap(_) => {}
                Terminator::Await { .. } => {
                    // the pre-split form is not RC-modelled (spec 8.IR2 5.3): the function stays as it is
                    errs.push(format!("await in {}: the pre-split form is not optimised", b.label));
                }
            }
            if !errs.is_empty() && !collect_all {
                return Err((errs, blame));
            }
        }
        if !errs.is_empty() {
            return Err((errs, blame));
        }
        Ok(entry)
    }
}


/// The predicates of v1 (`opt::Model::dangerous`, `invalidates_borrow` and `CallGraphDrops::scan_func`), kept as a
/// test-only oracle of the effect table (S4 gate, spec 11: "the table must reproduce today's answers"): the
/// differential tests compare them with the table for every operation and every managed type of a function.
#[doc(hidden)]
pub mod v1_oracle {
    use super::*;
    use crate::effects::{or_bits, CallSummaries};
    use crate::type_graph::{strip_opt, NodeId};

    fn has_bit(bits: &[u64], idx: usize) -> bool {
        (bits[idx / 64] >> (idx % 64)) & 1 != 0
    }

    fn dangerous(m: &Module, f: &Func, tg: &TypeGraph, cs: &CallSummaries<'_>, op: &Op, xty: &Ty) -> bool {
        let Some(xnode) = tg.node_of_ty(xty) else {
            return false;
        };
        match op {
            Op::Call { callee, .. } => {
                if let Some(&ci) = cs.func_ix.get(callee.as_str()) {
                    has_bit(&cs.drops[ci], xnode.0)
                } else {
                    true
                }
            }
            Op::CallClosure { .. } | Op::Intrinsic { .. } | Op::Clone { .. } | Op::Load { .. } | Op::Store { .. } => true,
            Op::SetField { val, init: false, .. } | Op::ArraySet { val, .. } | Op::ArrayPush { val, .. } => {
                managed(f, *val) && tg.can_reach_ty(f.ty(*val), xty)
            }
            Op::GlobalSet { name, val } => {
                let gty = m.global(name).map_or_else(|| f.ty(*val), |g| &g.ty);
                gty.is_managed() && tg.can_reach_ty(gty, xty)
            }
            Op::ArrayPop { arr } => {
                if let Ty::Array(e) = strip_opt(f.ty(*arr)) {
                    e.is_managed() && tg.can_reach_ty(e, xty)
                } else {
                    false
                }
            }
            Op::Release { val } => managed(f, *val) && tg.can_reach_ty(f.ty(*val), xty),
            _ => false,
        }
    }

    fn invalidates(m: &Module, f: &Func, tg: &TypeGraph, cs: &CallSummaries<'_>, op: &Op, xty: &Ty) -> bool {
        if dangerous(m, f, tg, cs, op, xty) {
            return true;
        }
        if let Op::IsUnique { obj } = op {
            let ot = strip_opt(f.ty(*obj));
            let xt = strip_opt(xty);
            if ot == xt || matches!(xt, Ty::Fn(_)) {
                return true;
            }
        }
        false
    }

    /// v1's direct `drops` bits of one function (the old `scan_func`).
    fn scan(m: &Module, f: &Func, tg: &TypeGraph, cs: &CallSummaries<'_>, bits: &mut [u64]) {
        for b in &f.blocks {
            for inst in &b.insts {
                match &inst.op {
                    Op::Release { val } | Op::SetField { val, init: false, .. } | Op::ArraySet { val, .. } => {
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
                        if !cs.func_ix.contains_key(callee.as_str()) {
                            or_bits(bits, tg.reach_set(NodeId::TOP));
                        }
                    }
                    Op::CallClosure { .. } | Op::Intrinsic { .. } | Op::Load { .. } | Op::Store { .. } => {
                        or_bits(bits, tg.reach_set(NodeId::TOP));
                    }
                    _ => {}
                }
            }
        }
    }

    /// Compare the table with v1's predicates on one module: for every function, every operation and every distinct
    /// managed type of that function, the three barrier answers; and every function's direct summary bits.
    /// Returns `(answers compared, mismatches described)`.
    pub fn compare(m: &Module) -> (u64, Vec<String>) {
        let tg = TypeGraph::build(m);
        let cs = CallSummaries::build(m, &tg);
        let mut n = 0u64;
        let mut bad = Vec::new();
        for (fi, f) in m.funcs.iter().enumerate() {
            let mut tys: Vec<&Ty> = Vec::new();
            for v in &f.values {
                if v.ty.is_managed() && !tys.contains(&&v.ty) {
                    tys.push(&v.ty);
                }
            }
            // an unmanaged type must answer false everywhere
            let scalar = Ty::I32;
            tys.push(&scalar);
            let model = Model::with_drops(m, f, &tg, &cs.func_ix, &cs.drops);
            for b in &f.blocks {
                for inst in &b.insts {
                    for xty in &tys {
                        let old = dangerous(m, f, &tg, &cs, &inst.op, xty);
                        let new = model.dangerous(&inst.op, xty);
                        let old2 = invalidates(m, f, &tg, &cs, &inst.op, xty);
                        let new2 = model.invalidates_borrow(&inst.op, xty);
                        n += 2;
                        if old != new || old2 != new2 {
                            bad.push(format!("@{}: {:?} on {:?}: dangerous {old}/{new}, invalidates {old2}/{new2}", f.name, inst.op, xty));
                        }
                    }
                }
            }
            let mut bits = vec![0u64; tg.words()];
            scan(m, f, &tg, &cs, &mut bits);
            n += 1;
            // the table's `frees` of the same function, without callee summaries
            let mut new_bits = vec![0u64; tg.words()];
            let mut edges = Vec::new();
            CallSummaries::scan_func(m, f, &tg, &cs.func_ix, &mut new_bits, &mut edges);
            if bits != new_bits || new_bits != cs.direct[fi] {
                bad.push(format!("@{}: direct summary differs", f.name));
            }
        }
        (n, bad)
    }
}
