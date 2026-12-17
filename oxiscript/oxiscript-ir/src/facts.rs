//! Fact producers (stage 8.IR2, slice S5; spec 6).
//!
//! The producers are untrusted: they decide where a `refine` goes, the verifier decides whether each fact is
//! justified (`verify.rs`: F-1, F-2, V-TYPE-3). They run after the reference-count optimiser, so no function the
//! model could explain before is changed by them, on the split form (the lowering splits `async` before `opt`).
//!
//! * **J1, `NonNull`.** A block with exactly one predecessor edge that is the `els` edge of a `br_if` on `is_null x`
//!   gets `%r = refine %x {nonnull}`; the uses of `x` in the blocks that block dominates which want the fact
//!   (`unopt`, whose null test is then omitted by the backend, and branch arguments, which feed J1b) use `%r`.
//!   The refine is created only when such a use exists.
//! * **J1, integers.** On the edge of a `br_if` on an integer `cmp`, `refine` of each non-constant operand with the
//!   fact the edge gives. Nothing consumes them before slice S7 (`InBounds`, F-9); they exist for `#check_facts`
//!   builds, where every refine is followed by an `assert.fact`, and are off in production.
//! * **J1b.** A block parameter whose incoming arguments all carry a fact (or are constants that satisfy it) gets the
//!   fact in its type.
//!
//! Every producer keeps to the verifier's rules, never to what an analysis believes. `lib.rs` of the lowering driver
//! calls [`produce`] once per module after `opt::optimize`.

use crate::build::renumber;
use crate::layout::{self, Cfg};
use crate::types::*;
use crate::verify::const_satisfies;
use std::collections::{HashMap, HashSet};

/// What to produce.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)]
pub struct FactOptions {
    /// `NonNull` facts on the non-null edge of a null test (J1) and refined block parameters of nullable values.
    pub nonnull: bool,
    /// Integer comparison facts (J1) and refined integer block parameters (J1b).
    pub integers: bool,
    /// Bounds facts (slice S7): `inbounds` on the index of a loop over an array or string, the loop counter's `ge(0)`
    /// and the overflow-free increment (J3 b, d; F-9). Each change is verified before it is kept.
    pub bounds: bool,
    /// `#check_facts`: every refine is followed by an `assert.fact`, and the module gets the attribute.
    pub check: bool,
}

impl FactOptions {
    /// What the compiler does by default at opt 1: the facts a backend uses.
    pub const PRODUCTION: FactOptions = FactOptions { nonnull: true, integers: false, bounds: true, check: false };
    /// The facts of slice S5 only (`OXI_FACTS=nonnull`), to measure what S7 adds.
    pub const NONNULL_ONLY: FactOptions = FactOptions { nonnull: true, integers: false, bounds: false, check: false };
    /// `#check_facts` builds: every fact kind, with the run-time check.
    pub const CHECK: FactOptions = FactOptions { nonnull: true, integers: true, bounds: true, check: true };
}

/// Static numbers of one run (instructions in the IR, not executed ones).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FactStats {
    /// Functions a refine or a refined parameter was added to.
    pub funcs_changed: usize,
    /// `refine ... {nonnull}` instructions created.
    pub nonnull_refines: usize,
    /// Integer refines created.
    pub int_refines: usize,
    /// Block parameters that got facts (J1b).
    pub params_refined: usize,
    /// `assert.fact` instructions created (`#check_facts`).
    pub asserts: usize,
    /// `unopt` instructions in the module.
    pub unopt_total: usize,
    /// `unopt` whose operand carries `NonNull`: the backend omits their null test.
    pub unopt_nonnull: usize,
    /// Always 0 since slice S7 (F-2 accepts `not(is_null x)`, so `x !== null` guards are produced like the others).
    pub unopt_via_not: usize,
    /// Slice S7: loops given bounds facts (candidates found, kept, and refused by the verifier and rolled back).
    pub bounds_candidates: usize,
    pub bounds_kept: usize,
    pub bounds_rolled_back: usize,
    /// `refine ... {inbounds(..)}` and `refine ... {ge(0)}` (after an increment) created and kept.
    pub inbounds_refines: usize,
    pub incr_refines: usize,
}

impl FactStats {
    pub fn add(&mut self, o: &FactStats) {
        self.funcs_changed += o.funcs_changed;
        self.nonnull_refines += o.nonnull_refines;
        self.int_refines += o.int_refines;
        self.params_refined += o.params_refined;
        self.asserts += o.asserts;
        self.unopt_total += o.unopt_total;
        self.unopt_nonnull += o.unopt_nonnull;
        self.unopt_via_not += o.unopt_via_not;
        self.bounds_candidates += o.bounds_candidates;
        self.bounds_kept += o.bounds_kept;
        self.bounds_rolled_back += o.bounds_rolled_back;
        self.inbounds_refines += o.inbounds_refines;
        self.incr_refines += o.incr_refines;
    }
}

/// Produce facts in every function of `m`. The module must verify (the caller verifies after).
pub fn produce(m: &mut Module, o: FactOptions) -> FactStats {
    let mut st = FactStats::default();
    if o.nonnull || o.integers || o.bounds {
        // SG-3: a function the ownership model explained before is explained after (debug builds, the test harnesses
        // and `OXI_OWNERSHIP=1`; a `refine` aliases its operand, O-6)
        let check = crate::opt::ownership_checks_enabled();
        let tg = std::cell::OnceCell::new();
        let cg = std::cell::OnceCell::new();
        let mut calls: Option<std::rc::Rc<std::collections::HashMap<String, crate::bounds::Resz>>> = None;
        // check mode: the candidates are verified one by one, and `assert.fact` needs the attribute while they are
        let had_attr = m.has_attr("check_facts");
        if o.check && o.bounds && !had_attr {
            m.attrs.push(Attr { name: "check_facts".to_string(), args: Vec::new() });
        }
        for fi in 0..m.funcs.len() {
            let mut before: Option<Func> = None;
            let n0 = st.funcs_changed;
            produce_func(&mut m.funcs[fi], o, &mut st, check.then_some(&mut before));
            if o.bounds {
                let mut g = m.funcs[fi].clone();
                if bounds_func(m, &mut g, o, &mut st, &mut calls) {
                    if before.is_none() && check {
                        before = Some(m.funcs[fi].clone());
                    }
                    m.funcs[fi] = g;
                    st.funcs_changed += 1;
                }
            }
            if let (Some(before), true) = (before, st.funcs_changed > n0) {
                let tg = tg.get_or_init(|| crate::type_graph::TypeGraph::build(m));
                let cg = cg.get_or_init(|| crate::effects::CallSummaries::build(m, tg));
                let model = |f: &Func| crate::ownership::Model::with_drops(m, f, tg, &cg.func_ix, &cg.drops).entry_states().err();
                if model(&before).is_none() {
                    let e = model(&m.funcs[fi]);
                    assert!(e.is_none(), "SG-3: facts broke the ownership model of @{}: {:?}", m.funcs[fi].name, e);
                }
            }
        }
        if o.check && st.funcs_changed > 0 && !m.has_attr("check_facts") {
            m.attrs.push(Attr { name: "check_facts".to_string(), args: Vec::new() });
        }
        if o.check && o.bounds && !had_attr && st.funcs_changed == 0 {
            m.attrs.retain(|a| a.name != "check_facts");
        }
    }
    st
}

/// Does the type carry `NonNull`?
pub fn has_nonnull(t: &Ty) -> bool {
    matches!(t, Ty::Refined(_, fs) if fs.0.contains(&Fact::NonNull))
}

enum Site {
    /// The operand of the `unopt` at `insts[idx]`.
    Unopt(usize, usize),
    /// Argument `arg` of target `target` of the terminator.
    Arg(usize, usize, usize),
}

/// The blocks with exactly one predecessor edge, with that predecessor.
fn single_edges(f: &Func) -> Vec<Option<usize>> {
    let n = f.blocks.len();
    let mut cnt = vec![0u32; n];
    let mut pred = vec![usize::MAX; n];
    for (p, b) in f.blocks.iter().enumerate() {
        for t in b.term.targets() {
            let s = t.block.0 as usize;
            if s < n {
                cnt[s] += 1;
                pred[s] = p;
            }
        }
    }
    (0..n).map(|b| (b != 0 && cnt[b] == 1).then(|| pred[b])).collect()
}

fn negate(op: CmpOp) -> CmpOp {
    match op {
        CmpOp::Eq => CmpOp::Ne,
        CmpOp::Ne => CmpOp::Eq,
        CmpOp::Lt => CmpOp::Ge,
        CmpOp::Le => CmpOp::Gt,
        CmpOp::Gt => CmpOp::Le,
        CmpOp::Ge => CmpOp::Lt,
    }
}

fn mirror(op: CmpOp) -> CmpOp {
    match op {
        CmpOp::Lt => CmpOp::Gt,
        CmpOp::Le => CmpOp::Ge,
        CmpOp::Gt => CmpOp::Lt,
        CmpOp::Ge => CmpOp::Le,
        o => o,
    }
}

/// The facts `x rel other` gives about `x`.
fn facts_of(rel: CmpOp, other: ValueId) -> Vec<Fact> {
    let o = FactOperand::Val(other);
    match rel {
        CmpOp::Lt => vec![Fact::Lt(o)],
        CmpOp::Le => vec![Fact::Le(o)],
        CmpOp::Gt => vec![Fact::Gt(o)],
        CmpOp::Ge => vec![Fact::Ge(o)],
        CmpOp::Ne => vec![Fact::Ne(o)],
        CmpOp::Eq => vec![Fact::Le(o.clone()), Fact::Ge(o)],
    }
}

/// A walk of the dominator tree: for every block the nullable values known non-null there, and the sites that
/// can use the refined value.
fn scan(f: &Func, cfg: &Cfg, guards: &HashMap<usize, Vec<ValueId>>) -> (Vec<(usize, ValueId)>, Vec<Vec<Site>>) {
    // candidates: (block of the guard, value); sites per candidate
    let mut cands: Vec<(usize, ValueId)> = Vec::new();
    let mut sites: Vec<Vec<Site>> = Vec::new();
    let mut active: HashMap<ValueId, usize> = HashMap::new();
    // (block, next child, values entered here)
    let mut stack: Vec<(usize, usize, Vec<ValueId>)> = Vec::new();
    let enter = |b: usize, cands: &mut Vec<(usize, ValueId)>, sites: &mut Vec<Vec<Site>>, active: &mut HashMap<ValueId, usize>| -> Vec<ValueId> {
        let mut entered = Vec::new();
        if let Some(xs) = guards.get(&b) {
            for x in xs {
                if let std::collections::hash_map::Entry::Vacant(e) = active.entry(*x) {
                    e.insert(cands.len());
                    cands.push((b, *x));
                    sites.push(Vec::new());
                    entered.push(*x);
                }
            }
        }
        let blk = &f.blocks[b];
        if !active.is_empty() {
            for (ii, i) in blk.insts.iter().enumerate() {
                if let Op::Unopt { val } = &i.op {
                    if let Some(&c) = active.get(val) {
                        sites[c].push(Site::Unopt(b, ii));
                    }
                }
            }
            for (ti, t) in blk.term.targets().into_iter().enumerate() {
                for (ai, a) in t.args.iter().enumerate() {
                    if let Some(&c) = active.get(a) {
                        sites[c].push(Site::Arg(b, ti, ai));
                    }
                }
            }
        }
        entered
    };
    let e0 = enter(0, &mut cands, &mut sites, &mut active);
    stack.push((0, 0, e0));
    while let Some(top) = stack.last_mut() {
        let (b, ci) = (top.0, top.1);
        if ci < cfg.children[b].len() {
            top.1 += 1;
            let c = cfg.children[b][ci];
            let e = enter(c, &mut cands, &mut sites, &mut active);
            stack.push((c, 0, e));
        } else {
            let (_, _, entered) = stack.pop().expect("non-empty");
            for x in entered {
                active.remove(&x);
            }
        }
    }
    (cands, sites)
}

fn fresh_name(used: &mut HashSet<String>, base: &str) -> String {
    let mut n = format!("{base}.nn");
    let mut k = 0u32;
    while used.contains(&n) {
        k += 1;
        n = format!("{base}.nn{k}");
    }
    used.insert(n.clone());
    n
}

fn produce_func(f: &mut Func, o: FactOptions, st: &mut FactStats, before: Option<&mut Option<Func>>) {
    let n = f.blocks.len();
    // the definitions the guards look at
    let mut isnull: HashMap<ValueId, ValueId> = HashMap::new();
    let mut cmps: HashMap<ValueId, (CmpOp, ValueId, ValueId)> = HashMap::new();
    let mut consts: HashMap<ValueId, i128> = HashMap::new();
    let mut has_unopt = false;
    for b in &f.blocks {
        for i in &b.insts {
            let Some(r) = i.results.first() else { continue };
            match &i.op {
                Op::IsNull { val } => {
                    isnull.insert(*r, *val);
                }
                Op::Cmp { op, a, b } if o.integers && f.ty(*a).base().is_int() => {
                    cmps.insert(*r, (*op, *a, *b));
                }
                Op::Const(Const::Int(c)) if o.integers => {
                    consts.insert(*r, *c);
                }
                Op::Unopt { .. } => {
                    has_unopt = true;
                    st.unopt_total += 1;
                }
                _ => {}
            }
        }
    }
    let mut notnull: HashMap<ValueId, ValueId> = HashMap::new();
    if has_unopt {
        for b in &f.blocks {
            for i in &b.insts {
                if let (Op::Un { op: UnOp::Not, a, .. }, Some(r)) = (&i.op, i.results.first()) {
                    if let Some(x) = isnull.get(a) {
                        notnull.insert(*r, *x);
                    }
                }
            }
        }
    }
    // facts that exist already (a module that went through the producer once) can still reach block parameters
    let pre_refined = f.values.iter().any(|v| matches!(v.ty, Ty::Refined(..)));
    if n < 2 || (isnull.is_empty() && cmps.is_empty() && !pre_refined) {
        return;
    }
    let single = single_edges(f);
    // guards: block -> nullable values known non-null in it; and the integer refines of the block
    let mut nn: HashMap<usize, Vec<ValueId>> = HashMap::new();
    let mut ints: Vec<(usize, ValueId, Vec<Fact>)> = Vec::new();
    for (bi, p) in single.iter().enumerate() {
        let Some(p) = *p else { continue };
        let Terminator::BrIf { cond, then, .. } = &f.blocks[p].term else { continue };
        let taken = then.block.0 as usize == bi;
        if let Some(x) = isnull.get(cond) {
            if o.nonnull && !taken && matches!(f.ty(*x), Ty::Opt(_)) {
                nn.entry(bi).or_default().push(*x);
            }
        } else if let Some(x) = notnull.get(cond) {
            // `x !== null` is `not(is_null x)`: the non-null edge is the `then` edge (F-2 accepts one `not`)
            if o.nonnull && taken && matches!(f.ty(*x), Ty::Opt(_)) {
                nn.entry(bi).or_default().push(*x);
            }
        } else if let Some((op, a, b)) = cmps.get(cond) {
            let r = if taken { *op } else { negate(*op) };
            if !consts.contains_key(a) {
                ints.push((bi, *a, facts_of(r, *b)));
            }
            if !consts.contains_key(b) && a != b {
                ints.push((bi, *b, facts_of(mirror(r), *a)));
            }
        }
    }
    if nn.is_empty() && ints.is_empty() && !pre_refined {
        return;
    }
    let Ok(cfg) = layout::analyze(f) else { return };
    if let Some(b) = before {
        *b = Some(f.clone());
    }
    let mut changed = false;
    let mut used_names: HashSet<String> = f.values.iter().map(|v| v.name.clone()).collect();
    // new instructions per block, inserted at its start after the rewriting
    let mut starts: HashMap<usize, Vec<Inst>> = HashMap::new();
    let add = |f: &mut Func, b: usize, x: ValueId, facts: Vec<Fact>, st: &mut FactStats, starts: &mut HashMap<usize, Vec<Inst>>, names: &mut HashSet<String>| -> ValueId {
        let base = f.ty(x).base().clone();
        let id = ValueId(f.values.len() as u32);
        let name = fresh_name(names, &f.value(x).name);
        let fs = FactSet(facts);
        f.values.push(ValueInfo { name, ty: Ty::Refined(Box::new(base), fs.clone()) });
        let v = starts.entry(b).or_default();
        v.push(Inst { results: vec![id], op: Op::Refine { val: x, facts: fs.clone() }, loc: None });
        if o.check {
            v.push(Inst { results: vec![], op: Op::AssertFact { val: id, facts: fs }, loc: None });
            st.asserts += 1;
        }
        id
    };
    if !nn.is_empty() {
        let (cands, sites) = scan(f, &cfg, &nn);
        for (ci, (b, x)) in cands.iter().enumerate() {
            if sites[ci].is_empty() {
                continue;
            }
            let r = add(f, *b, *x, vec![Fact::NonNull], st, &mut starts, &mut used_names);
            st.nonnull_refines += 1;
            changed = true;
            for s in &sites[ci] {
                match s {
                    Site::Unopt(sb, ii) => {
                        if let Op::Unopt { val } = &mut f.blocks[*sb].insts[*ii].op {
                            *val = r;
                        }
                    }
                    Site::Arg(sb, ti, ai) => {
                        if let Some(t) = f.blocks[*sb].term.targets_mut().into_iter().nth(*ti) {
                            t.args[*ai] = r;
                        }
                    }
                }
            }
        }
    }
    for (b, x, facts) in ints {
        add(f, b, x, facts, st, &mut starts, &mut used_names);
        st.int_refines += 1;
        changed = true;
    }
    for (b, new) in starts {
        f.blocks[b].insts.splice(0..0, new);
    }
    // block parameters can only get a fact an argument carries: this needs a refined value (just made, or already there)
    if changed || pre_refined {
        changed |= refine_params(f, &cfg, o, st);
    }
    if changed {
        st.funcs_changed += 1;
        renumber(f);
    }
    if changed || pre_refined {
        st.unopt_nonnull += f.blocks.iter().flat_map(|b| &b.insts).filter(|i| matches!(&i.op, Op::Unopt { val } if has_nonnull(f.ty(*val)))).count();
    }
}

/// J1b: a block parameter gets the facts every incoming argument carries (a constant counts when it satisfies the
/// fact). Blocks are visited in reverse postorder, so an argument that is itself a refined parameter of an earlier
/// block counts; a back edge from a block not yet visited carries nothing, so loop-carried parameters stay plain
/// (no fixpoint: the verifier checks every edge, so a missed fact is never unsound).
fn refine_params(f: &mut Func, cfg: &Cfg, o: FactOptions, st: &mut FactStats) -> bool {
    let n = f.blocks.len();
    let mut incoming: Vec<Vec<Vec<ValueId>>> = vec![Vec::new(); n];
    for b in &f.blocks {
        for t in b.term.targets() {
            let s = t.block.0 as usize;
            if s < n && !f.blocks[s].params.is_empty() {
                incoming[s].push(t.args.clone());
            }
        }
    }
    let mut consts: HashMap<ValueId, i128> = HashMap::new();
    let mut def_block: Vec<usize> = Vec::new();
    let mut changed = false;
    for &b in &cfg.rpo {
        if b == 0 || f.blocks[b].params.is_empty() || incoming[b].is_empty() {
            continue;
        }
        if def_block.is_empty() {
            def_block = vec![0; f.values.len()];
            for (bi, blk) in f.blocks.iter().enumerate() {
                for p in &blk.params {
                    def_block[p.0 as usize] = bi;
                }
                for i in &blk.insts {
                    for r in &i.results {
                        def_block[r.0 as usize] = bi;
                    }
                    if let (Op::Const(Const::Int(c)), Some(r)) = (&i.op, i.results.first()) {
                        consts.insert(*r, *c);
                    }
                }
            }
        }
        for pi in 0..f.blocks[b].params.len() {
            let p = f.blocks[b].params[pi];
            let base = match f.ty(p) {
                t @ Ty::Opt(_) if o.nonnull => t.clone(),
                t if o.integers && t.is_int() => t.clone(),
                _ => continue,
            };
            let args: Vec<ValueId> = incoming[b].iter().filter_map(|a| a.get(pi).copied()).collect();
            if args.len() != incoming[b].len() {
                continue;
            }
            let cand: Vec<Fact> = args
                .iter()
                .find_map(|a| match f.ty(*a) {
                    Ty::Refined(bt, fs) if **bt == base => Some(fs.0.clone()),
                    _ => None,
                })
                .unwrap_or_default();
            let mut keep: Vec<Fact> = Vec::new();
            for fact in cand {
                let kind_ok = match &fact {
                    Fact::NonNull => o.nonnull,
                    Fact::InBounds(_) => false,
                    _ => o.integers,
                };
                if !kind_ok {
                    continue;
                }
                let on_every_edge = args.iter().all(|a| match f.ty(*a) {
                    Ty::Refined(bt, fs) => **bt == base && fs.0.contains(&fact),
                    t => *t == base && consts.get(a).is_some_and(|c| const_satisfies(*c, &fact)),
                });
                let operand_ok = fact.value_operand().is_none_or(|v| {
                    let db = def_block[v.0 as usize];
                    // defined strictly before the block: a strict dominator
                    let mut c = b;
                    let mut ok = false;
                    while c != 0 {
                        c = cfg.idom[c];
                        if c == db {
                            ok = true;
                            break;
                        }
                    }
                    ok
                });
                if on_every_edge && operand_ok && !keep.contains(&fact) {
                    keep.push(fact);
                }
            }
            if !keep.is_empty() {
                f.values[p.0 as usize].ty = Ty::Refined(Box::new(base), FactSet(keep));
                st.params_refined += 1;
                changed = true;
            }
        }
    }
    changed
}

// ---- slice S7: bounds facts ----------------------------------------------------------------------------------------

/// A guarded index: block `blk` is entered only through the true edge of `br_if (lt idx n)`, `idx` is a block parameter
/// (a loop counter) and `n` the length of the array or string `a`; some access in the blocks `blk` dominates uses `idx`
/// on the same `a`.
struct BoundsCand {
    blk: usize,
    idx: ValueId,
    n: ValueId,
    a: ValueId,
}

/// The constant of every `const` instruction.
fn int_consts(f: &Func) -> HashMap<ValueId, i128> {
    let mut m = HashMap::new();
    for b in &f.blocks {
        for i in &b.insts {
            if let (Op::Const(Const::Int(c)), Some(r)) = (&i.op, i.results.first()) {
                m.insert(*r, *c);
            }
        }
    }
    m
}

/// A cheap pre-test of the producer (the verifier decides): every value that reaches the counter's block parameter is a
/// constant >= 0, the counter itself, a trap-mode `x + 0|1` or a value that already carries `ge(0)` (or is unsigned).
/// A loop that starts at a parameter or steps by an unknown amount is not worth a candidate (it would be rolled back).
fn counter_starts_nonneg(f: &Func, idx: ValueId, consts: &HashMap<ValueId, i128>, def: &HashMap<ValueId, &Op>) -> bool {
    let Some(h) = (1..f.blocks.len()).find(|&b| f.blocks[b].params.contains(&idx)) else { return false };
    let k = f.blocks[h].params.iter().position(|p| *p == idx).unwrap_or(0);
    let mut any = false;
    for b in &f.blocks {
        for t in b.term.targets() {
            if t.block.0 as usize != h {
                continue;
            }
            let Some(&a) = t.args.get(k) else { return false };
            any = true;
            let ok = match consts.get(&a) {
                Some(c) => *c >= 0,
                None => {
                    a == idx
                        || matches!(def.get(&a), Some(Op::Bin { op: BinOp::Add, ovf: Ovf::Trap, b, .. }) if matches!(consts.get(b), Some(0 | 1)))
                        || crate::bounds::carries_nonneg(f.ty(a))
                }
            };
            if !ok {
                return false;
            }
        }
    }
    any
}

fn find_bounds_cand(f: &Func, cfg: &Cfg, single: &[Option<usize>], tried: &HashSet<(String, String)>) -> Option<BoundsCand> {
    let roots = crate::bounds::refine_map(f);
    let mut def: HashMap<ValueId, &Op> = HashMap::new();
    let mut is_param: HashSet<ValueId> = HashSet::new();
    for (bi, b) in f.blocks.iter().enumerate() {
        if bi != 0 {
            is_param.extend(b.params.iter().copied());
        }
        for i in &b.insts {
            if let Some(r) = i.results.first() {
                def.insert(*r, &i.op);
            }
        }
    }
    let consts = int_consts(f);
    for &b in &cfg.rpo {
        let Some(p) = single[b] else { continue };
        let Terminator::BrIf { cond, then, .. } = &f.blocks[p].term else { continue };
        if then.block.0 as usize != b {
            continue;
        }
        let Some(Op::Cmp { op: CmpOp::Lt, a: idx, b: n }) = def.get(cond).copied() else { continue };
        if f.ty(*idx).base() != &Ty::I32 || !is_param.contains(idx) {
            continue;
        }
        let a = match def.get(n).copied() {
            Some(Op::ArrayLen { arr }) => *arr,
            Some(Op::StrLen { s }) => *s,
            _ => continue,
        };
        if tried.contains(&(f.blocks[b].label.clone(), f.value(*idx).name.clone())) {
            continue;
        }
        if !counter_starts_nonneg(f, *idx, &consts, &def) {
            continue;
        }
        let ra = crate::bounds::root(&roots, a);
        // some access with this index to the same array in the blocks `b` dominates
        let mut stack = vec![b];
        while let Some(x) = stack.pop() {
            for i in &f.blocks[x].insts {
                let hit = match &i.op {
                    Op::ArrayGet { arr, idx: j } | Op::ArraySet { arr, idx: j, .. } => j == idx && crate::bounds::root(&roots, *arr) == ra,
                    Op::StrByte { s, idx: j } => j == idx && crate::bounds::root(&roots, *s) == ra,
                    _ => false,
                };
                if hit {
                    return Some(BoundsCand { blk: b, idx: *idx, n: *n, a });
                }
            }
            stack.extend(cfg.children[x].iter().copied());
        }
    }
    None
}

/// Apply one candidate to `f`: `refine idx {lt(n), ge(0), inbounds(a)}` at the head of the guarded block, the accesses and
/// branch arguments it dominates use the refined value, the increments that feed the counter's block parameter are
/// refined `ge(0)` (J3 d), and the block parameters take the facts every incoming value carries (J1b, with the
/// counter's `ge(0)` assumed by the producer and checked by the verifier).
fn apply_bounds_cand(f: &mut Func, cfg: &Cfg, c: &BoundsCand, o: FactOptions, st: &mut FactStats) {
    let roots = crate::bounds::refine_map(f);
    let ra = crate::bounds::root(&roots, c.a);
    let consts = int_consts(f);
    let mut used: HashSet<String> = f.values.iter().map(|v| v.name.clone()).collect();
    let mut ins: HashMap<usize, Vec<(usize, usize, Inst)>> = HashMap::new(); // block -> (position, order, inst)
    let mut order = 0usize;
    let mut push = |ins: &mut HashMap<usize, Vec<(usize, usize, Inst)>>, b: usize, pos: usize, i: Inst| {
        order += 1;
        ins.entry(b).or_default().push((pos, order, i));
    };
    let newval = |f: &mut Func, base: &str, ty: Ty, used: &mut HashSet<String>| -> ValueId {
        let id = ValueId(f.values.len() as u32);
        let name = fresh_name(used, base);
        f.values.push(ValueInfo { name, ty });
        id
    };
    // the refine of the counter
    let facts = FactSet(vec![Fact::Lt(FactOperand::Val(c.n)), Fact::Ge(FactOperand::Int(0)), Fact::InBounds(c.a)]);
    let r = newval(f, &f.value(c.idx).name.clone(), Ty::Refined(Box::new(Ty::I32), facts.clone()), &mut used);
    push(&mut ins, c.blk, 0, Inst { results: vec![r], op: Op::Refine { val: c.idx, facts: facts.clone() }, loc: None });
    if o.check {
        push(&mut ins, c.blk, 0, Inst { results: vec![], op: Op::AssertFact { val: r, facts: facts.clone() }, loc: None });
        st.asserts += 1;
    }
    st.inbounds_refines += 1;
    // the blocks the guarded block dominates
    let mut dom = vec![c.blk];
    let mut k = 0;
    while k < dom.len() {
        let x = dom[k];
        k += 1;
        dom.extend(cfg.children[x].iter().copied());
    }
    for &x in &dom {
        for ii in 0..f.blocks[x].insts.len() {
            let same = |arr: &ValueId| crate::bounds::root(&roots, *arr) == ra;
            let hit = match &mut f.blocks[x].insts[ii].op {
                Op::ArrayGet { arr, idx } | Op::ArraySet { arr, idx, .. } if *idx == c.idx && same(arr) => {
                    *idx = r;
                    Some(*arr)
                }
                Op::StrByte { s, idx } if *idx == c.idx && same(s) => {
                    *idx = r;
                    Some(*s)
                }
                // an increment written in the body itself (no separate continue block): it reads the refined counter
                Op::Bin { op: BinOp::Add, ovf: Ovf::Trap, a, b } if *a == c.idx && matches!(consts.get(b), Some(0 | 1)) => {
                    *a = r;
                    None
                }
                _ => None,
            };
            if let (Some(a), true) = (hit, o.check) {
                let fs = FactSet(vec![Fact::InBounds(a)]);
                push(&mut ins, x, ii, Inst { results: vec![], op: Op::AssertFact { val: r, facts: fs }, loc: None });
                st.asserts += 1;
            }
        }
        for t in f.blocks[x].term.targets_mut() {
            for a in &mut t.args {
                if *a == c.idx {
                    *a = r;
                }
            }
        }
    }
    // the increments that feed the counter's own block parameter (a trap-mode `add x, 0|1`): refined `ge(0)` (J3 d)
    let Some(h) = (0..f.blocks.len()).find(|&b| f.blocks[b].params.contains(&c.idx)) else { return };
    let k = f.blocks[h].params.iter().position(|p| *p == c.idx).unwrap_or(0);
    let mut adds: HashMap<ValueId, (usize, usize)> = HashMap::new();
    for (bi, b) in f.blocks.iter().enumerate() {
        for (ii, i) in b.insts.iter().enumerate() {
            if let (Op::Bin { op: BinOp::Add, ovf: Ovf::Trap, a, b: bb }, Some(res)) = (&i.op, i.results.first()) {
                if f.ty(*a).base() == &Ty::I32 && matches!(consts.get(bb), Some(0 | 1)) {
                    adds.insert(*res, (bi, ii));
                }
            }
        }
    }
    let mut done: HashMap<ValueId, ValueId> = HashMap::new();
    for bi in 0..f.blocks.len() {
        let nt = f.blocks[bi].term.targets().len();
        for ti in 0..nt {
            let (tb, arg) = {
                let t = &f.blocks[bi].term.targets()[ti];
                (t.block.0 as usize, t.args.get(k).copied())
            };
            let (true, Some(arg)) = (tb == h, arg) else { continue };
            let Some(&(ab, ai)) = adds.get(&arg) else { continue };
            let fs = FactSet(vec![Fact::Ge(FactOperand::Int(0))]);
            #[allow(clippy::single_match_else)]
            let nv = match done.get(&arg) {
                Some(v) => *v,
                None => {
                    let nv = newval(f, &f.value(arg).name.clone(), Ty::Refined(Box::new(Ty::I32), fs.clone()), &mut used);
                    push(&mut ins, ab, ai + 1, Inst { results: vec![nv], op: Op::Refine { val: arg, facts: fs.clone() }, loc: None });
                    if o.check {
                        push(&mut ins, ab, ai + 1, Inst { results: vec![], op: Op::AssertFact { val: nv, facts: fs }, loc: None });
                        st.asserts += 1;
                    }
                    st.incr_refines += 1;
                    done.insert(arg, nv);
                    nv
                }
            };
            if let Some(t) = f.blocks[bi].term.targets_mut().into_iter().nth(ti) {
                t.args[k] = nv;
            }
        }
    }
    for (b, mut list) in ins {
        list.sort_by_key(|(pos, ord, _)| (*pos, *ord));
        let old = std::mem::take(&mut f.blocks[b].insts);
        let mut out = Vec::with_capacity(old.len() + list.len());
        let mut it = list.into_iter().peekable();
        for (ii, inst) in old.into_iter().enumerate() {
            while it.peek().is_some_and(|(pos, _, _)| *pos <= ii) {
                out.push(it.next().unwrap_or_else(|| unreachable!()).2);
            }
            out.push(inst);
        }
        out.extend(it.map(|x| x.2));
        f.blocks[b].insts = out;
    }
    // J1b: the join blocks take the facts every incoming value carries (the verifier checks every edge)
    let popts = FactOptions { nonnull: false, integers: true, bounds: true, check: o.check };
    refine_params(f, cfg, popts, st);
    renumber(f);
}

/// Candidates times instructions (blocks counted as one each) that [`bounds_func`] may spend on one function: 64
/// candidates in a function of up to 4096, fewer in a larger one, at least one (BA-IR2-03).
pub const BOUNDS_WORK_BUDGET: usize = 64 * 4096;

/// Slice S7: give the loops of `f` bounds facts, one loop at a time, each change verified before it is kept (a change the
/// verifier refuses is rolled back and counted: a producer bug shows as a number, never as a broken build). Returns
/// whether `f` changed.
fn bounds_func(m: &Module, f: &mut Func, o: FactOptions, st: &mut FactStats, calls: &mut Option<std::rc::Rc<HashMap<String, crate::bounds::Resz>>>) -> bool {
    let (mut access, mut len) = (false, false);
    for i in f.blocks.iter().flat_map(|b| &b.insts) {
        match i.op {
            Op::ArrayGet { .. } | Op::ArraySet { .. } | Op::StrByte { .. } => access = true,
            Op::ArrayLen { .. } | Op::StrLen { .. } => len = true,
            _ => {}
        }
    }
    if !(access && len) || f.blocks.len() < 3 || f.has_attr("async_poll") {
        return false;
    }
    // BA-IR2-03: every candidate costs work linear in the whole function (finding it, applying it, verifying it), up
    // to 64 times, which made a large function with many loops 14x slower to compile. Two bounds: the number of
    // candidates is limited so that candidates x instructions stays within `BOUNDS_WORK_BUDGET` (functions of up to
    // 4096 instructions keep all 64; a larger one gets fewer, at least one), and every candidate the loop below would
    // try is first applied and verified once together: when that verifies, the loop would have kept every candidate
    // and reached the same function. Only when it does not, the candidates are verified one by one.
    let size = f.blocks.iter().map(|b| b.insts.len() + 1).sum::<usize>().max(1);
    let max_c = (BOUNDS_WORK_BUDGET / size).clamp(1, 64);
    {
        let mut g = f.clone();
        let mut gs = FactStats::default();
        let mut tried: HashSet<(String, String)> = HashSet::new();
        let mut n = 0usize;
        for _ in 0..max_c {
            let single = single_edges(&g);
            let Ok(cfg) = layout::analyze(&g) else { break };
            let Some(c) = find_bounds_cand(&g, &cfg, &single, &tried) else { break };
            tried.insert((g.blocks[c.blk].label.clone(), g.value(c.idx).name.clone()));
            apply_bounds_cand(&mut g, &cfg, &c, o, &mut gs);
            n += 1;
        }
        if n == 0 {
            return false;
        }
        if crate::verify::verify_func(m, &g, calls).is_empty() {
            *f = g;
            st.add(&gs);
            st.bounds_candidates += n;
            st.bounds_kept += n;
            return true;
        }
    }
    let mut tried: HashSet<(String, String)> = HashSet::new();
    let mut changed = false;
    for _ in 0..max_c {
        let single = single_edges(f);
        let Ok(cfg) = layout::analyze(f) else { return changed };
        let Some(c) = find_bounds_cand(f, &cfg, &single, &tried) else { break };
        tried.insert((f.blocks[c.blk].label.clone(), f.value(c.idx).name.clone()));
        st.bounds_candidates += 1;
        let mut g = f.clone();
        let mut gs = FactStats::default();
        apply_bounds_cand(&mut g, &cfg, &c, o, &mut gs);
        let errs = crate::verify::verify_func(m, &g, calls);
        if errs.is_empty() {
            *f = g;
            st.add(&gs);
            st.bounds_kept += 1;
            changed = true;
        } else {
            st.bounds_rolled_back += 1;
        }
    }
    changed
}
