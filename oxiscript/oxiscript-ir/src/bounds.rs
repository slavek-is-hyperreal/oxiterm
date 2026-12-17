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

/// The root of every `refine` result: the value it refines, seen through every `refine` in between (each chain
/// resolved once, so a lookup is constant work; BA-IR2-04: walking the chain at every use was quadratic in a long
/// chain with many uses). A malformed cyclic chain (only in IR the verifier rejects) stops after `len` steps.
pub fn refine_map(f: &Func) -> HashMap<ValueId, ValueId> {
    let mut raw = HashMap::new();
    for b in &f.blocks {
        for i in &b.insts {
            if let (Op::Refine { val, .. }, Some(r)) = (&i.op, i.results.first()) {
                raw.insert(*r, *val);
            }
        }
    }
    let mut res: HashMap<ValueId, ValueId> = HashMap::with_capacity(raw.len());
    let mut keys: Vec<ValueId> = raw.keys().copied().collect();
    keys.sort_unstable();
    let mut path: Vec<ValueId> = Vec::new();
    for start in keys {
        if res.contains_key(&start) {
            continue;
        }
        path.clear();
        let mut v = start;
        loop {
            if let Some(r) = res.get(&v) {
                v = *r;
                break;
            }
            match raw.get(&v) {
                Some(x) if path.len() <= raw.len() => {
                    path.push(v);
                    v = *x;
                }
                _ => break,
            }
        }
        for p in &path {
            res.insert(*p, v);
        }
    }
    res
}

/// A value seen through its `refine`s (one lookup in a map built by [`refine_map`]; bounded all the same).
#[allow(clippy::implicit_hasher)]
pub fn root(map: &HashMap<ValueId, ValueId>, mut v: ValueId) -> ValueId {
    for _ in 0..=map.len() {
        match map.get(&v) {
            Some(x) if *x != v => v = *x,
            _ => break,
        }
    }
    v
}

/// The loop-nesting forest of a reducible CFG: the natural loops (all back edges to one header merged), each block's
/// innermost loop, and each loop's parent. Loops are numbered inner first, so a parent has a larger number than its
/// children. Built in near-linear time (headers processed innermost first, finished inner loops collapsed with a
/// union-find), instead of a block set per loop (BA-IR2-04: `O(loops x blocks)` memory and time).
#[derive(Clone, Debug, Default)]
pub struct LoopForest {
    /// The innermost loop containing each block (`None`: in no loop, or unreachable).
    pub inner: Vec<Option<usize>>,
    pub parent: Vec<Option<usize>>,
    pub depth: Vec<usize>,
    pub header: Vec<usize>,
}

impl LoopForest {
    /// The innermost loop containing both loops (`None` = the whole function).
    pub fn common(&self, a: Option<usize>, b: Option<usize>) -> Option<usize> {
        let (mut a, mut b) = (a?, b?);
        while self.depth[a] > self.depth[b] {
            a = self.parent[a]?;
        }
        while self.depth[b] > self.depth[a] {
            b = self.parent[b]?;
        }
        while a != b {
            a = self.parent[a]?;
            b = self.parent[b]?;
        }
        Some(a)
    }
}

/// [`LoopForest`] of the reachable blocks. `dominates(a, b)`: block `a` dominates `b`; `dom_pre[b]`: the preorder
/// number of `b` in the dominator tree (a header that dominates another comes first).
pub fn loop_forest(succs: &[Vec<usize>], reach: &[bool], dominates: &dyn Fn(usize, usize) -> bool, dom_pre: &[usize]) -> LoopForest {
    let n = succs.len();
    let mut preds: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut latches: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (b, ss) in succs.iter().enumerate() {
        if !reach[b] {
            continue;
        }
        for &s in ss {
            if s < n {
                preds[s].push(b);
                if reach[s] && dominates(s, b) {
                    latches[s].push(b);
                }
            }
        }
    }
    let mut headers: Vec<usize> = (0..n).filter(|&h| !latches[h].is_empty()).collect();
    // innermost first: a dominated header comes later in the dominator-tree preorder
    headers.sort_unstable_by_key(|&h| std::cmp::Reverse(dom_pre.get(h).copied().unwrap_or(0)));
    let mut lf = LoopForest { inner: vec![None; n], ..LoopForest::default() };
    // union-find over loops: the outermost loop found so far that contains a loop
    let mut up: Vec<usize> = Vec::new();
    let find = |up: &mut Vec<usize>, mut l: usize| -> usize {
        let mut r = l;
        while up[r] != r {
            r = up[r];
        }
        while up[l] != r {
            let nx = up[l];
            up[l] = r;
            l = nx;
        }
        r
    };
    for h in headers {
        let id = lf.header.len();
        lf.header.push(h);
        lf.parent.push(None);
        lf.depth.push(0);
        up.push(id);
        if lf.inner[h].is_none() {
            lf.inner[h] = Some(id);
        }
        let mut work: Vec<usize> = latches[h].clone();
        while let Some(x) = work.pop() {
            if x == h {
                continue;
            }
            match lf.inner[x] {
                None => {
                    lf.inner[x] = Some(id);
                    work.extend(preds[x].iter().copied().filter(|&p| reach[p]));
                }
                Some(l) => {
                    let r = find(&mut up, l);
                    if r != id {
                        lf.parent[r] = Some(id);
                        up[r] = id;
                        let rh = lf.header[r];
                        work.extend(preds[rh].iter().copied().filter(|&p| reach[p]));
                    }
                }
            }
        }
    }
    for l in (0..lf.header.len()).rev() {
        lf.depth[l] = lf.parent[l].map_or(0, |p| lf.depth[p] + 1);
    }
    lf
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
