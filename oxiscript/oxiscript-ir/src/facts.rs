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
pub struct FactOptions {
    /// `NonNull` facts on the non-null edge of a null test (J1) and refined block parameters of nullable values.
    pub nonnull: bool,
    /// Integer comparison facts (J1) and refined integer block parameters (J1b).
    pub integers: bool,
    /// `#check_facts`: every refine is followed by an `assert.fact`, and the module gets the attribute.
    pub check: bool,
}

impl FactOptions {
    /// What the compiler does by default at opt 1: the facts a backend uses.
    pub const PRODUCTION: FactOptions = FactOptions { nonnull: true, integers: false, check: false };
    /// `#check_facts` builds: every fact kind, with the run-time check.
    pub const CHECK: FactOptions = FactOptions { nonnull: true, integers: true, check: true };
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
    /// `unopt` sites that a `not(is_null x)` guard (`x !== null`) would have covered, which F-2 does not accept
    /// (spec 6.2 names `is_null` and `cmp` only): reported for the lead, nothing is done with them.
    pub unopt_via_not: usize,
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
    }
}

/// Produce facts in every function of `m`. The module must verify (the caller verifies after).
pub fn produce(m: &mut Module, o: FactOptions) -> FactStats {
    let mut st = FactStats::default();
    if o.nonnull || o.integers {
        // SG-3: a function the ownership model explained before is explained after (debug builds, the test harnesses
        // and `OXI_OWNERSHIP=1`; a `refine` aliases its operand, O-6)
        let check = crate::opt::ownership_checks_enabled();
        let tg = std::cell::OnceCell::new();
        let cg = std::cell::OnceCell::new();
        for fi in 0..m.funcs.len() {
            let mut before: Option<Func> = None;
            let n0 = st.funcs_changed;
            produce_func(&mut m.funcs[fi], o, &mut st, check.then_some(&mut before));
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
    let mut via_not: HashMap<usize, Vec<ValueId>> = HashMap::new();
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
            if taken && matches!(f.ty(*x), Ty::Opt(_)) {
                via_not.entry(bi).or_default().push(*x);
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
    if nn.is_empty() && via_not.is_empty() && ints.is_empty() && !pre_refined {
        return;
    }
    let Ok(cfg) = layout::analyze(f) else { return };
    if let Some(b) = before {
        *b = Some(f.clone());
    }
    // sites that a `not(is_null x)` guard would have covered: counted, not used
    if !via_not.is_empty() {
        let (_, sites) = scan(f, &cfg, &via_not);
        st.unopt_via_not += sites.iter().flatten().filter(|s| matches!(s, Site::Unopt(..))).count();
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
