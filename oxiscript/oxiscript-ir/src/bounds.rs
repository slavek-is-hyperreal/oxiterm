//! Support for bounds facts (stage 8.IR2, slice S7; spec 6.2 J3, 6.3 and F-9).
//!
//! Shared by the verifier (which decides whether a fact is justified and current) and the Wasm backend (which reads
//! the facts off operand types to omit a check): resize summaries (F-6), natural loops, the refine-root map and the
//! overflow predicate of F-9. Everything here is a pure function of the IR.

use crate::types::*;
use std::collections::{BTreeSet, HashMap};

/// What may change the length of an array: every array (`all`: a host call, a closure call, a raw load or store, an
/// await) or the arrays of the named types (`push`/`pop`, and through calls, what the callee may resize).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Resz {
    pub all: bool,
    pub tys: BTreeSet<String>,
}

impl Resz {
    pub fn hits(&self, key: &str) -> bool {
        self.all || self.tys.contains(key)
    }
    pub fn is_empty(&self) -> bool {
        !self.all && self.tys.is_empty()
    }
    fn union(&mut self, o: &Resz) -> bool {
        let mut ch = false;
        if o.all && !self.all {
            self.all = true;
            ch = true;
        }
        for t in &o.tys {
            ch |= self.tys.insert(t.clone());
        }
        ch
    }
}

/// The key of an array type (erased, optional stripped): arrays of different element types never alias.
pub fn array_key(t: &Ty) -> String {
    format!("{:?}", crate::type_graph::strip_opt(t).base().erased())
}

/// What `op` may resize, with `calls` giving the summary of a function of the module (an unknown callee, an import,
/// resizes everything).
#[allow(clippy::implicit_hasher)]
pub fn op_resz(f: &Func, op: &Op, calls: &HashMap<String, Resz>) -> Resz {
    match op {
        Op::ArrayPush { arr, .. } | Op::ArrayPop { arr } => Resz { all: false, tys: std::iter::once(array_key(f.ty(*arr))).collect() },
        Op::Call { callee, .. } => calls.get(callee).cloned().unwrap_or(Resz { all: true, tys: BTreeSet::new() }),
        Op::CallClosure { .. } | Op::Intrinsic { .. } | Op::Load { .. } | Op::Store { .. } => Resz { all: true, tys: BTreeSet::new() },
        _ => Resz::default(),
    }
}

/// The resize summary of every function (transitive over calls, a fixpoint bounded by the number of functions times
/// the array types they push to; only computed for modules that carry an `inbounds` fact).
pub fn module_resz(m: &Module) -> HashMap<String, Resz> {
    let ix: HashMap<&str, usize> = m.funcs.iter().enumerate().map(|(i, f)| (f.name.as_str(), i)).collect();
    let n = m.funcs.len();
    let mut sums = vec![Resz::default(); n];
    let mut edges: Vec<Vec<usize>> = vec![Vec::new(); n];
    let none = HashMap::new();
    for (i, f) in m.funcs.iter().enumerate() {
        for b in &f.blocks {
            for inst in &b.insts {
                match &inst.op {
                    Op::Call { callee, .. } => match ix.get(callee.as_str()) {
                        Some(&c) => edges[i].push(c),
                        None => sums[i].all = true,
                    },
                    op => {
                        let r = op_resz(f, op, &none);
                        sums[i].union(&r);
                    }
                }
            }
            if matches!(b.term, Terminator::Await { .. }) {
                sums[i].all = true;
            }
        }
        edges[i].sort_unstable();
        edges[i].dedup();
    }
    // what a function may resize is what it or any function it reaches resizes: one pass over the strongly connected
    // components, callees first (Tarjan emits them in that order), so the cost is linear in calls times array types
    // (a round-robin fixpoint was quadratic in the length of a call chain: BA-IR2-01)
    let (comp, members) = crate::effects::CallSummaries::compute_sccs(&edges);
    for ms in &members {
        let mut s = Resz::default();
        for &i in ms {
            s.union(&sums[i]);
            for &c in &edges[i] {
                if comp[c] != comp[i] {
                    s.union(&sums[c]);
                }
            }
        }
        for &i in ms {
            sums[i] = s.clone();
        }
    }
    m.funcs.iter().zip(sums).map(|(f, s)| (f.name.clone(), s)).collect()
}

/// The operand of every `refine` result.
pub fn refine_map(f: &Func) -> HashMap<ValueId, ValueId> {
    let mut m = HashMap::new();
    for b in &f.blocks {
        for i in &b.insts {
            if let (Op::Refine { val, .. }, Some(r)) = (&i.op, i.results.first()) {
                m.insert(*r, *val);
            }
        }
    }
    m
}

/// A value seen through its `refine`s (bounded: a refine result is defined after its operand).
#[allow(clippy::implicit_hasher)]
pub fn root(map: &HashMap<ValueId, ValueId>, mut v: ValueId) -> ValueId {
    for _ in 0..=map.len() {
        match map.get(&v) {
            Some(x) => v = *x,
            None => break,
        }
    }
    v
}

/// Natural loops of a reducible CFG: for every header the blocks of its loop (all back edges to it merged).
/// `dominates(a, b)`: block `a` dominates `b` (reachable blocks only).
pub fn natural_loops(succs: &[Vec<usize>], reach: &[bool], dominates: &dyn Fn(usize, usize) -> bool) -> Vec<Vec<bool>> {
    let n = succs.len();
    let mut preds: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (b, ss) in succs.iter().enumerate() {
        for &s in ss {
            preds[s].push(b);
        }
    }
    let mut by_header: HashMap<usize, Vec<bool>> = HashMap::new();
    for b in 0..n {
        if !reach[b] {
            continue;
        }
        for &h in &succs[b] {
            if !dominates(h, b) {
                continue;
            }
            let set = by_header.entry(h).or_insert_with(|| vec![false; n]);
            set[h] = true;
            let mut work = vec![b];
            while let Some(x) = work.pop() {
                if set[x] {
                    continue;
                }
                set[x] = true;
                for &p in &preds[x] {
                    if reach[p] {
                        work.push(p);
                    }
                }
            }
        }
    }
    let mut hs: Vec<usize> = by_header.keys().copied().collect();
    hs.sort_unstable();
    hs.into_iter().map(|h| by_header.remove(&h).unwrap_or_default()).collect()
}

/// F-9: a trap-mode `add a, b` cannot overflow when `b` is the constant 0 or 1 and `a` carries `lt(n)` (`a < n`, and `n`
/// is a value of the same type, or a constant not above the type's maximum, so `a + 1 <= MAX`). Read off the operand's type at the instruction (F-7).
pub fn no_overflow_add(f: &Func, a: ValueId, b: ValueId, konst: &dyn Fn(ValueId) -> Option<i128>) -> bool {
    no_overflow_add_ty(f.ty(a), b, konst)
}

/// [`no_overflow_add`] on the type of the left operand.
pub fn no_overflow_add_ty(ta: &Ty, b: ValueId, konst: &dyn Fn(ValueId) -> Option<i128>) -> bool {
    if !ta.base().is_int() || !matches!(konst(b), Some(0 | 1)) {
        return false;
    }
    let base = ta.base();
    let bits = base.bits().unwrap_or(0);
    // the largest value of the type: `x < k` with `k` above it says nothing about `x`
    let max: i128 = if base.is_signed_int() { (1i128 << (bits - 1)) - 1 } else { (1i128 << bits) - 1 };
    matches!(ta, Ty::Refined(_, fs) if fs.0.iter().any(|x| match x {
        Fact::Lt(FactOperand::Val(_)) => true,
        Fact::Lt(FactOperand::Int(k)) => *k <= max,
        _ => false,
    }))
}

/// Does the type carry a lower bound `>= 0`?
pub fn carries_nonneg(t: &Ty) -> bool {
    if t.base().is_int() && !t.base().is_signed_int() {
        return true;
    }
    matches!(t, Ty::Refined(_, fs) if fs.0.iter().any(|x| matches!(x, Fact::Ge(FactOperand::Int(k)) if *k >= 0) || matches!(x, Fact::Gt(FactOperand::Int(k)) if *k >= -1)))
}
