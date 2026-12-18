//! The small-function IR inliner (stage 8.Perf, slice 2e).
//!
//! Runs first in [`crate::opt::optimize_with`], on the module exactly as the lowering made it (every callee still
//! has its unoptimised `retain`/`release` and its borrowed-parameter protocol), so that retain/release elision,
//! cursors and the fact producers see across the former call boundary.
//!
//! # What is inlined
//!
//! A `call` of a function `g` that
//! * has a single reachable block that ends in `ret` (the lowering appends unreachable `dead` blocks to every function;
//!   they are ignored), so the splice does not split the caller's block: pair elision `try_pair` works inside one
//!   block, and a split would make the caller's `retain x; call; release x` pairs unremovable. Callees of several
//!   blocks are implemented too, but only behind [`InlineOptions::multi_block`] (off): see the fuel section;
//! * is small (at most [`InlineOptions::max_ops`] instructions, measured after `g` itself had its callees inlined),
//! * is not recursive (not in a call-graph cycle, not self-recursive),
//! * is not exported (nor `lw.itoa`, which the code generator replaces by a runtime call, nor an `async.*` thunk), carries
//!   no attribute (so no split-generated async body, no `uncharged` body, no isolate entry, nothing the host or the
//!   scheduler names), and contains no raw memory op, `refine` or refined type;
//! * does not test `is_unique` on a borrowed parameter (the protective `retain` below would change the answer).
//!
//! Nothing is ever deleted: the callee stays in the module (exports, `closure.new` targets, `#isolates` and the
//! host name functions by symbol). Callers that are split-generated async bodies, `uncharged` bodies or that contain
//! an `await` terminator are left alone, and a module in the pre-split form is not inlined at all.
//!
//! # Fuel (why the site policy exists)
//!
//! wasmi charges the whole static cost of a region (function body, `loop`, the then-part of an `if`, an `else`) when
//! it is entered, whether or not the rest of the region runs (`docs/stages/8.2b/fuel-calibration.md` 5a). Operators
//! that the code generator places after a conditional exit of their region are therefore paid for on the paths that
//! leave early. A call costs its operators only when it runs; the same operators spliced behind such an exit cost
//! on every path (awfy_queens: +93 % fuel when `setRowColumn` was inlined after the `if (!free) continue` guard).
//! [`crate::layout::fuel_positions`] replays the code generator's structure and the default [`SitePolicy::Head`]
//! inlines only calls that run whenever their region is entered. Splicing a callee of one block does not change the
//! caller's control-flow graph, so the answer computed before the splice holds after it; splicing several blocks
//! does (the dominator subtree sizes decide which arm of a `br_if` becomes the `if`), which is why that form is
//! experimental.
//!
//! # Ownership
//!
//! The call `rs = call g(a1, ..)` is replaced by `[retain a_i for every borrowed managed parameter] body
//! [release a_i]`, with the parameters of `g` renamed to the arguments and the results `rs` renamed to the operands
//! of `g`'s `ret` (a `ret` consumes its operands and a call result is owned, so the counts agree). The protective
//! pair stands in for the callee's assumption "a borrowed parameter is alive for the whole call"; the caller's
//! `retain`/`release` elision removes it when nothing between can drop the value (it is not added for a borrowed
//! parameter of the caller or an immortal value, which are alive anyway). An `own` parameter needs nothing: its
//! count moves with the value.
//!
//! The reference-count model ([`crate::ownership::Model`]) stays the final word: a caller whose inlined form the
//! model cannot explain is retried one site at a time, and a site that still fails is not inlined.
//!
//! # Call summaries and cycle closing (the 8.Perf.2c note)
//!
//! The summaries are built on the module before inlining and are not changed by it: the effects of the spliced
//! body are the effects the summary of `g` already had, and `array.push` / `setfield` of a value that reaches the
//! receiver are judged by `Model::dangerous` on the spliced ops themselves, as for code written inline.

use crate::effects::CallSummaries;
use crate::ownership::Model;
use crate::type_graph::TypeGraph;
use crate::types::*;
use std::collections::{BTreeMap, BTreeSet};

/// Size threshold of [`InlineOptions::DEFAULT`] (instructions of the callee), decided by the sweep in `docs/stages/8.Perf/perf2e.md`.
pub const DEFAULT_MAX_OPS: usize = 16;

/// Switches of the inliner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InlineOptions {
    /// Largest callee, in instructions; `0` switches the inliner off.
    pub max_ops: usize,
    /// Instructions one caller may gain in total (guards compile time and the frame ceiling of the host).
    pub max_growth: usize,
    /// A block that would exceed this many instructions is not grown (the RC elision has a window limit).
    pub max_block: usize,
    /// Where in the structure of the caller a call may be inlined (see [`SitePolicy`]).
    pub sites: SitePolicy,
    /// Also inline callees of several blocks (experimental, off by default: splitting the caller's block changes the
    /// dominator subtree sizes that decide which arm of a `br_if` becomes the `if`, so code that sat in its own wasmi
    /// region can move behind a guard in the function region and cost fuel; `docs/stages/8.Perf/perf2e.md`).
    pub multi_block: bool,
}

/// Which call sites may be inlined, by their place in the structure the code generator gives the caller
/// ([`crate::layout::fuel_positions`]): wasmi charges a region at its entry whether or not the rest of it runs,
/// so a body spliced behind an early exit costs fuel on the paths that leave early.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SitePolicy {
    /// Every call.
    Any,
    /// Calls that run whenever their region is entered, or whenever an iteration passes the loop test.
    LoopTest,
    /// Only calls that run whenever their region is entered.
    Head,
}

impl InlineOptions {
    pub const OFF: InlineOptions = InlineOptions { max_ops: 0, max_growth: 0, max_block: 0, sites: SitePolicy::Any, multi_block: false };
    pub const DEFAULT: InlineOptions = InlineOptions { max_ops: DEFAULT_MAX_OPS, max_growth: 400, max_block: 3000, sites: SitePolicy::Head, multi_block: false };

    pub fn enabled(&self) -> bool {
        self.max_ops > 0
    }

    /// What the compiler uses: **off** unless the environment variable `OXI_INLINE=N` asks for callees up to `N`
    /// instructions (`OXI_INLINE=16` is [`InlineOptions::DEFAULT`]). The tuned configuration stays out of the default
    /// because it did not pay off in wall time (`docs/stages/8.Perf/perf2e.md`, decision rule of D-67).
    pub fn from_env() -> InlineOptions {
        let mut o = match std::env::var("OXI_INLINE").ok().and_then(|v| v.parse::<usize>().ok()) {
            Some(n) if n > 0 => InlineOptions { max_ops: n, ..InlineOptions::DEFAULT },
            _ => return InlineOptions::OFF,
        };
        o.multi_block = std::env::var("OXI_INLINE_MULTI").is_ok_and(|v| v == "1");
        match std::env::var("OXI_INLINE_SITES").as_deref() {
            Ok("any") => o.sites = SitePolicy::Any,
            Ok("loop") => o.sites = SitePolicy::LoopTest,
            Ok("head") => o.sites = SitePolicy::Head,
            _ => {}
        }
        o
    }
}

impl Default for InlineOptions {
    fn default() -> Self {
        InlineOptions::OFF
    }
}

/// What one run did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InlineStats {
    /// Direct calls of module functions seen in callers that were considered.
    pub call_sites: usize,
    /// Calls of an eligible callee that the site policy refused.
    pub site_refused: usize,
    /// Calls replaced by the callee's body.
    pub inlined: usize,
    /// Instructions the callers gained (before elision).
    pub ops_added: usize,
    /// Callers where the all-at-once form was refused by the model and the sites were retried one by one.
    pub retried: usize,
    /// Sites refused by the model.
    pub refused: usize,
}

impl InlineStats {
    pub fn add(&mut self, o: &InlineStats) {
        self.call_sites += o.call_sites;
        self.site_refused += o.site_refused;
        self.inlined += o.inlined;
        self.ops_added += o.ops_added;
        self.retried += o.retried;
        self.refused += o.refused;
    }
}

/// One call site: block and instruction index in the function it is applied to.
#[derive(Clone, Copy, Debug)]
struct Site {
    block: usize,
    inst: usize,
    callee: usize,
}


/// Callee-first order of the strongly connected components (iterative Tarjan) and whether each function is in a cycle.
fn call_graph(m: &Module, func_ix: &BTreeMap<String, usize>) -> (Vec<usize>, Vec<bool>) {
    let n = m.funcs.len();
    let mut edges: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut cyclic = vec![false; n];
    for (i, f) in m.funcs.iter().enumerate() {
        let mut seen = BTreeSet::new();
        for b in &f.blocks {
            for inst in &b.insts {
                if let Op::Call { callee, .. } = &inst.op {
                    if let Some(&c) = func_ix.get(callee.as_str()) {
                        if c == i {
                            cyclic[i] = true;
                        }
                        if seen.insert(c) {
                            edges[i].push(c);
                        }
                    }
                }
            }
        }
        // `closure.new` makes `func` reachable only through an indirect call: not an edge, such a call is never inlined
    }
    let mut index = vec![usize::MAX; n];
    let mut low = vec![0usize; n];
    let mut on = vec![false; n];
    let mut stack: Vec<usize> = Vec::new();
    let mut order: Vec<usize> = Vec::with_capacity(n);
    let mut next = 0usize;
    for root in 0..n {
        if index[root] != usize::MAX {
            continue;
        }
        let mut work: Vec<(usize, usize)> = vec![(root, 0)];
        index[root] = next;
        low[root] = next;
        next += 1;
        stack.push(root);
        on[root] = true;
        while let Some(&mut (v, ref mut ei)) = work.last_mut() {
            if *ei < edges[v].len() {
                let w = edges[v][*ei];
                *ei += 1;
                if index[w] == usize::MAX {
                    index[w] = next;
                    low[w] = next;
                    next += 1;
                    stack.push(w);
                    on[w] = true;
                    work.push((w, 0));
                } else if on[w] {
                    low[v] = low[v].min(index[w]);
                }
            } else {
                work.pop();
                if let Some(&(p, _)) = work.last() {
                    low[p] = low[p].min(low[v]);
                }
                if low[v] == index[v] {
                    let mut comp = Vec::new();
                    loop {
                        let w = stack.pop().expect("tarjan stack");
                        on[w] = false;
                        comp.push(w);
                        if w == v {
                            break;
                        }
                    }
                    if comp.len() > 1 {
                        for &w in &comp {
                            cyclic[w] = true;
                        }
                    }
                    comp.sort_unstable();
                    order.extend(comp);
                }
            }
        }
    }
    (order, cyclic)
}

/// The part of a callee that is inlined: its reachable blocks (the lowering appends unreachable `dead` blocks to every
/// function) and its size.
#[derive(Clone)]
struct Shape {
    /// Reachable blocks, ascending; the entry block is first.
    blocks: Vec<usize>,
    /// Instructions plus one per extra block.
    size: usize,
    /// One reachable block that ends in `ret`: the body is spliced into the caller's block without splitting it.
    single: bool,
}

/// Does `g` qualify as a callee (everything but the size limit, which the caller loop checks)?
fn callee_shape(g: &Func) -> Option<Shape> {
    if g.export || !g.attrs.is_empty() || g.blocks.is_empty() || !g.blocks[0].params.is_empty() {
        return None;
    }
    // the code generator replaces a call of `lw.itoa` by the runtime's `oxi_str_from_i64` (8.Perf slice 1): the body
    // must stay behind that call, and the scheduler's thunks (`async.*`) are known to the backend by name
    if g.name == "lw.itoa" || g.name.starts_with("async.") {
        return None;
    }
    if g.values.iter().any(|v| ty_has_refined(&v.ty)) {
        return None;
    }
    // reachable blocks
    let mut seen = vec![false; g.blocks.len()];
    let mut work = vec![0usize];
    seen[0] = true;
    while let Some(bi) = work.pop() {
        for t in g.blocks[bi].term.targets() {
            let tb = t.block.0 as usize;
            if tb < seen.len() && !seen[tb] {
                seen[tb] = true;
                work.push(tb);
            }
        }
    }
    let blocks: Vec<usize> = (0..g.blocks.len()).filter(|&i| seen[i]).collect();
    let mut has_ret = false;
    let mut size = blocks.len() - 1;
    let mut borrowed_root: BTreeSet<u32> = g.params.iter().filter(|p| !p.own).map(|p| p.value.0).collect();
    for &bi in &blocks {
        let b = &g.blocks[bi];
        match &b.term {
            Terminator::Await { .. } => return None,
            Terminator::Ret(_) => has_ret = true,
            _ => {}
        }
        size += b.insts.len();
        for inst in &b.insts {
            match &inst.op {
                Op::Intrinsic { .. } | Op::Load { .. } | Op::Store { .. } | Op::Refine { .. } | Op::AssertFact { .. } => return None,
                // aliases keep the root
                Op::Opt { val } | Op::Unopt { val } => {
                    if borrowed_root.contains(&val.0) {
                        if let Some(r) = inst.results.first() {
                            borrowed_root.insert(r.0);
                        }
                    }
                }
                Op::IsUnique { obj } if borrowed_root.contains(&obj.0) => return None,
                _ => {}
            }
        }
    }
    if !has_ret {
        return None;
    }
    let single = blocks.len() == 1 && matches!(g.blocks[0].term, Terminator::Ret(_));
    Some(Shape { blocks, size, single })
}

fn ty_has_refined(t: &Ty) -> bool {
    match t {
        Ty::Refined(..) => true,
        Ty::Array(e) | Ty::Opt(e) => ty_has_refined(e),
        Ty::Fn(s) => s.params.iter().chain(s.rets.iter()).any(ty_has_refined),
        _ => false,
    }
}

/// A caller that must not be touched.
fn caller_excluded(f: &Func) -> bool {
    f.attrs.iter().any(|a| {
        a.name == crate::async_rt::ASYNC_POLL_ATTR
            || a.name == crate::async_rt::UNCHARGED_ATTR
            || a.name == crate::async_split::ASYNC_BODY_ATTR
    }) || f.blocks.iter().any(|b| matches!(b.term, Terminator::Await { .. }))
}

fn subst_terminator(t: &mut Terminator, f: &impl Fn(ValueId) -> ValueId) {
    let tgt = |t: &mut Target| t.args.iter_mut().for_each(|a| *a = f(*a));
    match t {
        Terminator::Br(x) => tgt(x),
        Terminator::BrIf { cond, then, els } => {
            *cond = f(*cond);
            tgt(then);
            tgt(els);
        }
        Terminator::Switch { value, cases, default } => {
            *value = f(*value);
            cases.iter_mut().for_each(|(_, x)| tgt(x));
            tgt(default);
        }
        Terminator::Ret(vs) => vs.iter_mut().for_each(|v| *v = f(*v)),
        Terminator::Trap(_) => {}
        // callers with an `await` are excluded
        Terminator::Await { .. } => {}
    }
}

fn unique_name(names: &mut BTreeSet<String>, base: String) -> String {
    let mut name = base;
    while !names.insert(name.clone()) {
        name.push('_');
    }
    name
}

/// Replace the call at each site by the body of its callee (sites in descending position order, so the positions of
/// the sites still to do stay valid; the results of single-block splices are renamed at the end). Returns the
/// instructions added.
fn apply_sites(f: &mut Func, callees: &[(&Func, &Shape)], sites: &[Site], needs: &[&[bool]], tag: &mut usize) -> usize {
    let mut names: BTreeSet<String> = f.values.iter().map(|v| v.name.clone()).collect();
    let mut labels: BTreeSet<String> = f.blocks.iter().map(|b| b.label.clone()).collect();
    let mut subst: BTreeMap<u32, ValueId> = BTreeMap::new();
    let mut added = 0usize;
    let mut order: Vec<usize> = (0..sites.len()).collect();
    order.sort_by(|&a, &b| (sites[b].block, sites[b].inst).cmp(&(sites[a].block, sites[a].inst)));
    for si in order {
        let s = sites[si];
        let (g, shape) = callees[si];
        let call = f.blocks[s.block].insts[s.inst].clone();
        let Op::Call { args, .. } = &call.op else { unreachable!("a site is a call") };
        *tag += 1;
        let t = *tag;
        let mut map: Vec<Option<ValueId>> = vec![None; g.values.len()];
        for (p, a) in g.params.iter().zip(args) {
            map[p.value.0 as usize] = Some(*a);
        }
        let new_id = |f: &mut Func, names: &mut BTreeSet<String>, info: &ValueInfo| -> ValueId {
            let id = ValueId(u32::try_from(f.values.len()).expect("value count"));
            f.values.push(ValueInfo { name: unique_name(names, format!("i{t}.{}", info.name)), ty: info.ty.clone() });
            id
        };
        if shape.single {
            // the protective pairs of the borrowed managed parameters
            let mut pairs: Vec<ValueId> = Vec::new();
            for ((p, a), need) in g.params.iter().zip(args).zip(needs[si]) {
                if !p.own && *need && g.ty(p.value).is_managed() && !pairs.contains(a) {
                    pairs.push(*a);
                }
            }
            let mut body: Vec<Inst> = Vec::with_capacity(g.blocks[0].insts.len() + 4);
            for a in &pairs {
                body.push(Inst { results: vec![], op: Op::Retain { val: *a }, loc: call.loc.clone() });
            }
            for inst in &g.blocks[0].insts {
                let mut op = inst.op.clone();
                for o in op.operands_mut() {
                    *o = map[o.0 as usize].expect("callee operand defined before use");
                }
                let mut results = Vec::with_capacity(inst.results.len());
                for r in &inst.results {
                    let id = new_id(f, &mut names, g.value(*r));
                    map[r.0 as usize] = Some(id);
                    results.push(id);
                }
                body.push(Inst { results, op, loc: inst.loc.clone() });
            }
            let Terminator::Ret(rets) = &g.blocks[0].term else { unreachable!("callee shape") };
            for (r, v) in call.results.iter().zip(rets) {
                subst.insert(r.0, map[v.0 as usize].expect("ret operand defined"));
            }
            for a in &pairs {
                body.push(Inst { results: vec![], op: Op::Release { val: *a }, loc: call.loc.clone() });
            }
            added += body.len().saturating_sub(1);
            f.blocks[s.block].insts.splice(s.inst..=s.inst, body);
            continue;
        }
        // several blocks: the caller's block is split at the call; the callee's blocks are appended, a `ret` becomes
        // a branch to the continuation, whose parameters are the call's results
        let base = f.blocks.len();
        let mut bmap: BTreeMap<usize, BlockId> = BTreeMap::new();
        for (k, &gb) in shape.blocks.iter().enumerate() {
            bmap.insert(gb, BlockId(u32::try_from(base + k).expect("block count")));
        }
        let cont = BlockId(u32::try_from(base + shape.blocks.len()).expect("block count"));
        // every value the callee defines gets its caller id first (a block may use a value defined in a later one)
        for &gb in &shape.blocks {
            let b = &g.blocks[gb];
            for p in &b.params {
                let id = new_id(f, &mut names, g.value(*p));
                map[p.0 as usize] = Some(id);
            }
            for inst in &b.insts {
                for r in &inst.results {
                    let id = new_id(f, &mut names, g.value(*r));
                    map[r.0 as usize] = Some(id);
                }
            }
        }
        let mv = |v: ValueId| map[v.0 as usize].expect("callee value defined");
        let mut new_blocks: Vec<Block> = Vec::with_capacity(shape.blocks.len() + 1);
        for &gb in &shape.blocks {
            let b = &g.blocks[gb];
            let insts: Vec<Inst> = b
                .insts
                .iter()
                .map(|inst| {
                    let mut op = inst.op.clone();
                    for o in op.operands_mut() {
                        *o = mv(*o);
                    }
                    Inst { results: inst.results.iter().map(|r| mv(*r)).collect(), op, loc: inst.loc.clone() }
                })
                .collect();
            let mut term = b.term.clone();
            let ret_loc = b.term_loc.clone();
            match &mut term {
                Terminator::Ret(vs) => {
                    let args: Vec<ValueId> = vs.iter().map(|v| mv(*v)).collect();
                    term = Terminator::Br(Target { block: cont, args });
                }
                other => {
                    subst_terminator(other, &mv);
                    for tg in other.targets_mut() {
                        tg.block = bmap[&(tg.block.0 as usize)];
                    }
                }
            }
            new_blocks.push(Block {
                label: unique_name(&mut labels, format!("i{t}.{}", b.label)),
                params: b.params.iter().map(|p| mv(*p)).collect(),
                borrowed: b.borrowed.clone(),
                insts,
                term,
                term_loc: ret_loc,
            });
        }
        let blk = &mut f.blocks[s.block];
        let post: Vec<Inst> = blk.insts.split_off(s.inst + 1);
        blk.insts.pop();
        let old_term = std::mem::replace(&mut blk.term, Terminator::Br(Target { block: bmap[&0], args: vec![] }));
        let old_term_loc = std::mem::replace(&mut blk.term_loc, call.loc.clone());
        new_blocks.push(Block {
            label: unique_name(&mut labels, format!("i{t}.cont")),
            params: call.results.clone(),
            borrowed: vec![false; call.results.len()],
            insts: post,
            term: old_term,
            term_loc: old_term_loc,
        });
        added += g.blocks.len().min(shape.size);
        f.blocks.extend(new_blocks);
    }
    if !subst.is_empty() {
        let resolve = |v: ValueId| -> ValueId {
            let mut c = v;
            let mut n = 0;
            while let Some(&x) = subst.get(&c.0) {
                c = x;
                n += 1;
                if n > subst.len() {
                    break;
                }
            }
            c
        };
        for b in &mut f.blocks {
            for i in &mut b.insts {
                for o in i.op.operands_mut() {
                    *o = resolve(*o);
                }
                for o in i.op.fact_operands_mut() {
                    *o = resolve(*o);
                }
            }
            subst_terminator(&mut b.term, &resolve);
        }
    }
    // the verifier requires ids in textual definition order
    crate::build::renumber(f);
    added
}

/// Inline the small callees of `m`. Returns what was done.
pub fn run(m: &mut Module, o: &InlineOptions) -> InlineStats {
    let mut stats = InlineStats::default();
    if !o.enabled() || m.has_attr("raw_memory") || m.attrs.iter().any(|a| a.name == crate::async_split::PRESPLIT_FORM_ATTR) {
        return stats;
    }
    let mut func_ix: BTreeMap<String, usize> = BTreeMap::new();
    for (i, f) in m.funcs.iter().enumerate() {
        func_ix.entry(f.name.clone()).or_insert(i);
    }
    let (order, cyclic) = call_graph(m, &func_ix);
    // callee candidates, decided lazily (a callee is final once its own callees were processed)
    let mut shapes: Vec<Option<Option<Shape>>> = vec![None; m.funcs.len()];
    let mut ctx: Option<(TypeGraph, Vec<Vec<u64>>)> = None;
    let mut tag = 0usize;
    for fi in order {
        if caller_excluded(&m.funcs[fi]) {
            continue;
        }
        // find the sites
        let mut sites: Vec<Site> = Vec::new();
        let mut budget = o.max_growth;
        let mut calls = 0usize;
        {
            let f = &m.funcs[fi];
            let mut positions: Option<Option<Vec<crate::layout::FuelPos>>> = None;
            for (bi, b) in f.blocks.iter().enumerate() {
                let mut block_len = b.insts.len();
                for (ii, inst) in b.insts.iter().enumerate() {
                    let Op::Call { callee, args } = &inst.op else { continue };
                    let Some(&ci) = func_ix.get(callee.as_str()) else { continue };
                    calls += 1;
                    if ci == fi || cyclic[ci] {
                        continue;
                    }
                    let g = &m.funcs[ci];
                    if g.params.len() != args.len() {
                        continue;
                    }
                    let Some(shape) = shapes[ci].get_or_insert_with(|| callee_shape(g)).as_ref() else { continue };
                    let size = shape.size;
                    if !shape.single && !o.multi_block {
                        continue;
                    }
                    if size > o.max_ops || size > budget || (shape.single && block_len + size > o.max_block) {
                        continue;
                    }
                    if o.sites != SitePolicy::Any {
                        let pos = positions.get_or_insert_with(|| crate::layout::layout(f).ok().map(|l| crate::layout::fuel_positions(f, &l)));
                        let p = pos.as_ref().map_or(crate::layout::FuelPos::Guarded, |v| v[bi]);
                        let ok = matches!(p, crate::layout::FuelPos::Head) || (o.sites == SitePolicy::LoopTest && p == crate::layout::FuelPos::AfterLoopTest);
                        if !ok {
                            stats.site_refused += 1;
                            continue;
                        }
                    }
                    budget -= size;
                    if shape.single {
                        block_len += size;
                    }
                    sites.push(Site { block: bi, inst: ii, callee: ci });
                }
            }
        }
        stats.call_sites += calls;
        if sites.is_empty() {
            continue;
        }
        let (tg, drops) = ctx.get_or_insert_with(|| {
            let tg = TypeGraph::build(m);
            let drops = CallSummaries::build(m, &tg).drops;
            (tg, drops)
        });
        let f0 = m.funcs[fi].clone();
        // the model state at every site decides which arguments are alive anyway
        let needs: Vec<Vec<bool>> = {
            let model = Model::with_drops(m, &f0, tg, &func_ix, drops);
            let Ok(entry) = model.entry_states() else { continue };
            let mut per_site: Vec<Vec<bool>> = vec![Vec::new(); sites.len()];
            let mut by_block: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
            for (si, s) in sites.iter().enumerate() {
                by_block.entry(s.block).or_default().push(si);
            }
            for (bi, sis) in by_block {
                let mut st = entry[bi].clone().unwrap_or_default();
                let mut borrows = BTreeSet::new();
                let mut errs = Vec::new();
                let mut blame = BTreeSet::new();
                let mut next = 0usize;
                for (ii, inst) in f0.blocks[bi].insts.iter().enumerate() {
                    if next < sis.len() && sites[sis[next]].inst == ii {
                        let Op::Call { args, .. } = &inst.op else { unreachable!("a site is a call") };
                        per_site[sis[next]] = args
                            .iter()
                            .map(|a| model.tracked(*a).is_some_and(|r| !model.is_alive(&st, &borrows, r)))
                            .collect();
                        next += 1;
                    }
                    model.step(&mut st, &mut borrows, inst, &mut errs, &mut blame);
                }
            }
            per_site
        };
        let consistent = |g: &Func| -> bool { Model::with_drops(m, g, tg, &func_ix, drops).entry_states().is_ok() };
        // a protective pair around a spliced body that is split over several blocks could never be removed again
        // (the elision works inside one block): such a site is left alone
        let keep: Vec<bool> = sites
            .iter()
            .zip(&needs)
            .map(|(s, n)| shapes[s.callee].as_ref().and_then(Option::as_ref).is_some_and(|sh| sh.single || !n.iter().any(|b| *b)))
            .collect();
        let sites: Vec<Site> = sites.into_iter().zip(&keep).filter(|(_, k)| **k).map(|(s, _)| s).collect();
        let needs: Vec<Vec<bool>> = needs.into_iter().zip(&keep).filter(|(_, k)| **k).map(|(n, _)| n).collect();
        if sites.is_empty() {
            continue;
        }
        let callees: Vec<(&Func, &Shape)> = sites
            .iter()
            .map(|s| (&m.funcs[s.callee], shapes[s.callee].as_ref().and_then(Option::as_ref).expect("shape")))
            .collect();
        let need_refs: Vec<&[bool]> = needs.iter().map(Vec::as_slice).collect();
        let mut all = f0.clone();
        let added = apply_sites(&mut all, &callees, &sites, &need_refs, &mut tag);
        let chosen: Option<(Func, usize, usize)> = if consistent(&all) {
            Some((all, sites.len(), added))
        } else {
            // one site at a time, last first (positions of the earlier sites stay valid)
            stats.retried += 1;
            let mut cur = f0;
            let mut n = 0usize;
            let mut add = 0usize;
            for (si, s) in sites.iter().enumerate().rev() {
                let mut cand = cur.clone();
                let a = apply_sites(&mut cand, &[callees[si]], &[*s], &[need_refs[si]], &mut tag);
                if consistent(&cand) {
                    cur = cand;
                    n += 1;
                    add += a;
                } else {
                    stats.refused += 1;
                }
            }
            if n > 0 {
                Some((cur, n, add))
            } else {
                None
            }
        };
        if let Some((g, n, add)) = chosen {
            stats.inlined += n;
            stats.ops_added += add;
            m.funcs[fi] = g;
            // the callee decisions of the callers are unaffected by this function growing, except its own shape
            shapes[fi] = None;
        }
    }
    stats
}
