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

use crate::type_graph::{strip_opt, TypeGraph};
use crate::types::*;
use std::collections::{BTreeMap, BTreeSet};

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
    /// Block parameters marked `borrow` (cursors) by cursor inference.
    pub borrowed_block_params: usize,
    /// Fact producers (stage 8.IR2 S5), filled by the driver after `optimize` ([`crate::facts::produce`]).
    pub facts: crate::facts::FactStats,
    /// The small-function inliner (stage 8.Perf.2e), run first.
    pub inline: crate::inline::InlineStats,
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
        self.borrowed_block_params += o.borrowed_block_params;
        self.facts.add(&o.facts);
        self.inline.add(&o.inline);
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

use crate::effects::CallSummaries;
use crate::ownership::{managed, Model, State};


/// Check the reference-count model of one function (empty = consistent).
pub fn check_func(m: &Module, f: &Func) -> Vec<String> {
    let tg = TypeGraph::build(m);
    let cg = CallSummaries::build(m, &tg);
    match Model::with_drops(m, f, &tg, &cg.func_ix, &cg.drops).entry_states() {
        Ok(_) => Vec::new(),
        Err(e) => e.into_iter().map(|s| format!("{}: {s}", f.name)).collect(),
    }
}

/// Check every function of a module (the RC-balance check of the optimiser's tests).
pub fn check_module(m: &Module) -> Vec<String> {
    let tg = TypeGraph::build(m);
    let cg = CallSummaries::build(m, &tg);
    m.funcs
        .iter()
        .flat_map(|f| {
            match Model::with_drops(m, f, &tg, &cg.func_ix, &cg.drops).entry_states() {
                Ok(_) => Vec::new(),
                Err(e) => e
                    .into_iter()
                    .map(|s| format!("{}: {s}", f.name))
                    .collect(),
            }
        })
        .collect()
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

/// Debug builds, the test harnesses and `OXI_OWNERSHIP=1` re-check every function an optimiser pass changed
/// (SG-3); release builds do not, as with `slotcheck`.
pub(crate) fn ownership_checks_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| cfg!(debug_assertions) || std::env::var_os("OXI_OWNERSHIP").is_some_and(|v| v != "0"))
}

/// Optimise a module in place. `level` 0 does nothing.
pub fn optimize(m: &mut Module, level: u8) -> OptStats {
    optimize_with_cursors(m, level, level >= 1)
}

/// Optimise a module in place, optionally toggling 8.Perf.2d cursor inference.
pub fn optimize_with_cursors(m: &mut Module, level: u8, cursors: bool) -> OptStats {
    optimize_full(m, level, cursors, &crate::inline::InlineOptions::OFF)
}

/// Optimise a module in place with the small-function inliner (stage 8.Perf.2e) in front of the reference-count passes.
pub fn optimize_with(m: &mut Module, level: u8, inl: &crate::inline::InlineOptions) -> OptStats {
    optimize_full(m, level, level >= 1, inl)
}

fn optimize_full(m: &mut Module, level: u8, cursors: bool, inl: &crate::inline::InlineOptions) -> OptStats {
    let mut stats = OptStats::default();
    if level >= 1 {
        stats.inline = crate::inline::run(m, inl);
    }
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
    let mut cg = CallSummaries::build(m, &tg);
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
                    let mut changed = opt_func(&model, &entry, &mut g);
                    let before_cursors = g.clone();
                    if cursors
                        && infer_cursors(mref, &tg, &cg.func_ix, &cg.drops, &mut g)
                    {
                        changed = true;
                        let model2 = Model::with_drops(mref, &g, &tg, &cg.func_ix, &cg.drops);
                        if let Ok(entry2) = model2.entry_states() {
                            let mut g2 = g.clone();
                            if opt_func(&model2, &entry2, &mut g2) {
                                g = g2;
                            }
                        }
                        // The cleanup pass after cursor promotion is pair elision with the cursor
                        // rules of `try_pair`; keep the model as the final word on the result
                        // (BAD ACTOR 8.Perf.2d hardening): anything it cannot explain falls back
                        // to the form before cursor inference.
                        if Model::with_drops(mref, &g, &tg, &cg.func_ix, &cg.drops)
                            .entry_states()
                            .is_err()
                        {
                            g = before_cursors;
                        }
                    }
                    if changed {
                        Some(g)
                    } else {
                        None
                    }
                }
            }
        };
        if let Some(g) = opt_g {
            if ownership_checks_enabled() {
                // SG-3: a function a pass changed passes the ownership model again (the optimiser's own
                // precondition; the extended checks are reported by `ownership_ext`, not enforced before S6)
                let errs = Model::with_drops(m, &g, &tg, &cg.func_ix, &cg.drops).entry_states().err();
                assert!(errs.is_none(), "SG-3: optimised function @{} violates the ownership model: {:?}", g.name, errs);
            }
            m.funcs[fi] = g;
            cg.update_func(m, fi);
        }
    }
    for f in &m.funcs {
        for b in &f.blocks {
            stats.borrowed_block_params += b.borrowed.iter().filter(|&&x| x).count();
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
    let check = ownership_checks_enabled();
    for fi in 0..m.funcs.len() {
        // SG-3 for this pass too: a function the model explained before must be explained after
        let has_lit = m.funcs[fi].blocks.iter().any(|b| b.insts.iter().any(|i| matches!(i.op, Op::ArrayEmpty)));
        let before_ok = check && has_lit && Model::with_drops(m, &m.funcs[fi], &tg, &cg.func_ix, &cg.drops).entry_states().is_ok();
        let n = array_literals(&mut m.funcs[fi]);
        stats.array_literals += n;
        if before_ok && n > 0 {
            let errs = Model::with_drops(m, &m.funcs[fi], &tg, &cg.func_ix, &cg.drops).entry_states().err();
            assert!(errs.is_none(), "SG-3: array literals broke the ownership model of @{}: {:?}", m.funcs[fi].name, errs);
        }
    }
    let (r1, l1) = count_rc(m);
    stats.retains_after = r1;
    stats.releases_after = l1;
    stats
}

struct WebPlan {
    /// Block parameter positions `(block_idx, param_idx)` and their `ValueId.0` roots.
    params: Vec<(usize, usize, u32)>,
    roots: BTreeSet<u32>,
    /// `(block_idx, inst_idx)` of `Retain` instructions on external incoming edges.
    retains: Vec<(usize, usize)>,
    /// External value roots whose `Retain` was claimed by this web.
    retained_roots: BTreeSet<u32>,
    /// `(block_idx, inst_idx)` of `Release` instructions for parameters in this web.
    releases: Vec<(usize, usize)>,
}

fn uf_find(uf: &mut [usize], mut x: usize) -> usize {
    while uf[x] != x {
        uf[x] = uf[uf[x]];
        x = uf[x];
    }
    x
}

/// Conservative cursor inference (8.Perf.2d): converts connected webs of owned
/// managed block parameters into `borrow` block parameters (cursors) when no value
/// in the web escapes, every external incoming edge carries an independently live
/// value (immortal or retained specifically for the edge), and the static RC +
/// borrow model accepts the resulting function.
fn infer_cursors(
    m: &Module,
    tg: &TypeGraph,
    func_ix: &BTreeMap<String, usize>,
    drops: &[Vec<u64>],
    g: &mut Func,
) -> bool {
    let model = Model::with_drops(m, g, tg, func_ix, drops);
    let Ok(entry) = model.entry_states() else {
        return false;
    };

    // 1. Collect all managed, currently-owned block parameters in reachable blocks.
    let mut param_list: Vec<(usize, usize, u32)> = Vec::new();
    let mut param_ix: BTreeMap<u32, usize> = BTreeMap::new();
    for (bi, b) in g.blocks.iter().enumerate() {
        if entry[bi].is_none() {
            continue;
        }
        for (pi, p) in b.params.iter().enumerate() {
            if managed(g, *p) && !b.is_param_borrowed(pi) {
                let idx = param_list.len();
                param_list.push((bi, pi, p.0));
                param_ix.insert(p.0, idx);
            }
        }
    }
    if param_list.is_empty() {
        return false;
    }

    // 2. Union-Find over direct value-flow edges between owned block parameters.
    let np = param_list.len();
    let mut uf: Vec<usize> = (0..np).collect();
    for (bi, b) in g.blocks.iter().enumerate() {
        if entry[bi].is_none() {
            continue;
        }
        for t in b.term.targets() {
            let tb = &g.blocks[t.block.0 as usize];
            for (arg, param) in t.args.iter().zip(&tb.params) {
                let r = model.r(*arg);
                if let (Some(&ia), Some(&ip)) = (param_ix.get(&r), param_ix.get(&param.0)) {
                    let ra = uf_find(&mut uf, ia);
                    let rp = uf_find(&mut uf, ip);
                    if ra != rp {
                        uf[rp] = ra;
                    }
                }
            }
        }
    }
    let mut groups: BTreeMap<usize, Vec<(usize, usize, u32)>> = BTreeMap::new();
    for (idx, item) in param_list.iter().enumerate() {
        let root = uf_find(&mut uf, idx);
        groups.entry(root).or_default().push(*item);
    }

    // 3. Build a deletion plan for each eligible web.
    let mut plans: Vec<WebPlan> = Vec::new();
    for members in groups.into_values() {
        if let Some(plan) = build_web_plan(g, &model, &entry, members) {
            plans.push(plan);
        }
    }
    if plans.is_empty() {
        return false;
    }

    // 4. Optimistic greatest-fixed-point validation against the static RC + borrow model.
    loop {
        if plans.is_empty() {
            return false;
        }
        // Resolve any overlapping Retain claims deterministically before building `g_try`.
        let mut used_retains: BTreeSet<(usize, usize)> = BTreeSet::new();
        let mut conflict_idx: Option<usize> = None;
        for (pi, plan) in plans.iter().enumerate() {
            if plan.retains.iter().any(|pos| used_retains.contains(pos)) {
                conflict_idx = Some(pi);
                break;
            }
            for &pos in &plan.retains {
                used_retains.insert(pos);
            }
        }
        if let Some(ci) = conflict_idx {
            plans.remove(ci);
            continue;
        }

        let mut g_try = g.clone();
        let mut removed: Vec<Vec<bool>> = g_try
            .blocks
            .iter()
            .map(|b| vec![false; b.insts.len()])
            .collect();
        for plan in &plans {
            for &(bi, pi, _) in &plan.params {
                if bi < g_try.blocks.len() && pi < g_try.blocks[bi].borrowed.len() {
                    g_try.blocks[bi].borrowed[pi] = true;
                }
            }
            for &(bi, ii) in &plan.retains {
                removed[bi][ii] = true;
            }
            for &(bi, ii) in &plan.releases {
                removed[bi][ii] = true;
            }
        }
        for (bi, b) in g_try.blocks.iter_mut().enumerate() {
            if removed[bi].iter().any(|&r| r) {
                let old = std::mem::take(&mut b.insts);
                b.insts = old
                    .into_iter()
                    .zip(removed[bi].iter().copied())
                    .filter(|(_, r)| !r)
                    .map(|(inst, _)| inst)
                    .collect();
            }
        }

        let try_model = Model::with_drops(m, &g_try, tg, func_ix, drops);
        match try_model.entry_states_with_blame(true) {
            Ok(_) => {
                *g = g_try;
                return true;
            }
            Err((_, blamed)) => {
                let mut drop_mask = vec![false; plans.len()];
                let mut any_blamed = false;
                for (idx, plan) in plans.iter().enumerate() {
                    if blamed.iter().any(|r| {
                        plan.roots.contains(r) || plan.retained_roots.contains(r)
                    }) {
                        drop_mask[idx] = true;
                        any_blamed = true;
                    }
                }
                if !any_blamed {
                    // Fallback: drop any plan whose type matches a blamed root, or the last plan.
                    for (idx, plan) in plans.iter().enumerate() {
                        if blamed.iter().any(|&br| {
                            let bty = strip_opt(g.ty(ValueId(br)));
                            plan.roots
                                .iter()
                                .any(|&pr| strip_opt(g.ty(ValueId(pr))).erased() == bty.erased())
                        }) {
                            drop_mask[idx] = true;
                            any_blamed = true;
                        }
                    }
                }
                if any_blamed {
                    let mut next = Vec::with_capacity(plans.len());
                    for (idx, p) in plans.into_iter().enumerate() {
                        if !drop_mask[idx] {
                            next.push(p);
                        }
                    }
                    plans = next;
                } else {
                    plans.pop();
                }
            }
        }
    }
}

fn build_web_plan(
    f: &Func,
    model: &Model<'_>,
    entry: &[Option<State>],
    params: Vec<(usize, usize, u32)>,
) -> Option<WebPlan> {
    let roots: BTreeSet<u32> = params.iter().map(|&(_, _, r)| r).collect();
    let mut retains = Vec::new();
    let mut retained_roots = BTreeSet::new();
    let mut releases = Vec::new();

    for (bi, b) in f.blocks.iter().enumerate() {
        if entry[bi].is_none() {
            continue;
        }
        for (ii, inst) in b.insts.iter().enumerate() {
            let cons = model.consumed(&inst.op)?;
            for c in cons {
                if let Some(r) = model.tracked(c) {
                    if roots.contains(&r) {
                        return None;
                    }
                }
            }
            match &inst.op {
                Op::Retain { val } => {
                    if let Some(r) = model.tracked(*val) {
                        if roots.contains(&r) {
                            return None;
                        }
                    }
                }
                Op::Release { val } => {
                    if let Some(r) = model.tracked(*val) {
                        if roots.contains(&r) {
                            releases.push((bi, ii));
                        }
                    }
                }
                _ => {}
            }
        }
        if let Terminator::Ret(vs) = &b.term {
            for v in vs {
                if let Some(r) = model.tracked(*v) {
                    if roots.contains(&r) {
                        return None;
                    }
                }
            }
        } else {
            let targets = b.term.targets();
            let mut expected_need: Option<BTreeMap<u32, usize>> = None;
            for t in &targets {
                let tb = &f.blocks[t.block.0 as usize];
                let mut need: BTreeMap<u32, usize> = BTreeMap::new();
                for (arg, (param, &bor)) in
                    t.args.iter().zip(tb.params.iter().zip(&tb.borrowed))
                {
                    if roots.contains(&param.0) {
                        if model.is_uninit[model.r(*arg) as usize] {
                            return None;
                        }
                        if let Some(r) = model.tracked(*arg) {
                            if !roots.contains(&r) {
                                *need.entry(r).or_insert(0) += 1;
                            }
                        }
                    } else if !bor {
                        if let Some(r) = model.tracked(*arg) {
                            if roots.contains(&r) {
                                return None;
                            }
                        }
                    }
                }
                match &expected_need {
                    None => expected_need = Some(need),
                    Some(prev) if *prev != need => return None,
                    Some(_) => {}
                }
            }
            if let Some(need) = expected_need {
                for (r, count) in need {
                    let mut matched = 0usize;
                    for (ii, inst) in b.insts.iter().enumerate().rev() {
                        match &inst.op {
                            Op::Retain { val } if model.tracked(*val) == Some(r) => {
                                retains.push((bi, ii));
                                retained_roots.insert(r);
                                matched += 1;
                                if matched == count {
                                    break;
                                }
                            }
                            Op::Release { val } if model.tracked(*val) == Some(r) => {
                                return None;
                            }
                            Op::IsUnique { obj }
                                if strip_opt(f.ty(*obj)).erased() == strip_opt(f.ty(ValueId(r))).erased() =>
                            {
                                return None;
                            }
                            op => {
                                let cons = model.consumed(op)?;
                                if cons.iter().any(|v| model.tracked(*v) == Some(r)) {
                                    return None;
                                }
                            }
                        }
                    }
                    if matched < count {
                        return None;
                    }
                }
            }
        }
    }

    Some(WebPlan {
        params,
        roots,
        retains,
        retained_roots,
        releases,
    })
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
    let block_param_borrowed = model.is_block_param_borrowed[x as usize];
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
        if block_param_borrowed && b < 1 && (consumed_any || danger_since || dang) {
            return None;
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
                    if e.is_flat() {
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
        Ty::I32 | Ty::U32 | Ty::F32 | Ty::Ptr | Ty::Cap(_) => 4,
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
