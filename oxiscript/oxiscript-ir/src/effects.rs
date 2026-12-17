//! The effect table (stage 8.IR2 slice S4, spec 3.6): one answer, from one `match`, to "what may this
//! operation do?" for the verifier, the reference-count optimiser, cursor inference and the call summaries.
//!
//! * [`Effects`]: what executing one operation may do, as bits. A bit means "may"; a set bit that is not
//!   needed only costs an optimisation, a missing bit would be unsound.
//! * [`EffectInfo`]: the bits plus the type sets that qualify them. The sets are *descriptors* ([`TypeSet`]):
//!   they borrow the type graph's reachability rows or a callee summary, nothing is allocated per query, and
//!   they are evaluated lazily against the type a pass asks about.
//! * [`op_effects`]: the table. It has no wildcard arm, so a new `Op` variant does not compile until it has an
//!   entry (SG-4); the test `every_op_variant_has_an_entry` builds one instance of every variant.
//! * [`CallSummaries`]: the transitive `frees` summary of every function (the former `CallGraphDrops` of the
//!   optimiser, same algorithm and same incremental protocol: callees are optimised first and their summaries
//!   narrow as they change). Summaries propagate `frees` only, exactly as v1 did.
//!
//! The three optimiser predicates of v1 are kept apart (spec 3.6, R7-03): [`EffectInfo::dangerous`] (RC-pair
//! elision, `try_pair`, together with every `is_unique`), [`EffectInfo::invalidates_borrow`] (`dangerous` plus the
//! `is_unique` rule, cursors) and [`EffectInfo::frees`] (what can actually free an object; verifier aliveness
//! rules and the summaries). `frees` is a subset of `dangerous`.

use crate::type_graph::{strip_opt, NodeId, TypeGraph};
use crate::types::*;
use std::collections::{BTreeMap, BTreeSet};

/// What executing one operation may do (spec 3.6). Conservative: a set bit means "may".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Effects(pub u32);

impl Effects {
    pub const NONE: Effects = Effects(0);
    /// May stop the instance (any trap kind).
    pub const TRAP: Effects = Effects(1 << 0);
    /// May allocate.
    pub const ALLOC: Effects = Effects(1 << 1);
    /// Reads a field, element or string byte of a managed object.
    pub const READ_HEAP: Effects = Effects(1 << 2);
    /// Writes a field or element.
    pub const WRITE_HEAP: Effects = Effects(1 << 3);
    /// May release a reference that is not provably a leaf.
    pub const DROP: Effects = Effects(1 << 4);
    /// May change an array's length or reallocate its data.
    pub const RESIZE: Effects = Effects(1 << 5);
    pub const READ_GLOBAL: Effects = Effects(1 << 6);
    pub const WRITE_GLOBAL: Effects = Effects(1 << 7);
    /// Runs other code (the callee's summary applies).
    pub const CALL: Effects = Effects(1 << 8);
    /// Calls the host (an import).
    pub const HOST: Effects = Effects(1 << 9);
    /// `await` (pre-split form only).
    pub const SUSPEND: Effects = Effects(1 << 10);
    /// Changes a reference count.
    pub const RC: Effects = Effects(1 << 11);
    /// `is_unique`: observes reference counts.
    pub const UNIQUE_TEST: Effects = Effects(1 << 12);
    const ALL_BITS: u32 = (1 << 13) - 1;

    pub fn all() -> Effects {
        Effects(Self::ALL_BITS)
    }
    pub fn contains(self, o: Effects) -> bool {
        self.0 & o.0 == o.0
    }
    pub fn intersects(self, o: Effects) -> bool {
        self.0 & o.0 != 0
    }
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }
}

impl std::ops::BitOr for Effects {
    type Output = Effects;
    fn bitor(self, o: Effects) -> Effects {
        Effects(self.0 | o.0)
    }
}

impl std::ops::BitOrAssign for Effects {
    fn bitor_assign(&mut self, o: Effects) {
        self.0 |= o.0;
    }
}

/// A set of type-graph nodes, as a descriptor (no allocation).
#[derive(Clone, Copy, Debug, Default)]
pub enum TypeSet<'a> {
    #[default]
    None,
    /// Every node (the caller still asks about a *managed* type: an unmanaged type is in no set).
    All,
    /// Exactly this node.
    Node(NodeId),
    /// A reachability row or a callee summary of the type graph.
    Bits(&'a [u64]),
}

impl TypeSet<'_> {
    pub fn contains(&self, n: NodeId) -> bool {
        match self {
            TypeSet::None => false,
            TypeSet::All => true,
            TypeSet::Node(m) => *m == n,
            TypeSet::Bits(b) => has_bit(b, n.0),
        }
    }
    /// `dst |= self` (`All` is not expressible here; callers use rows).
    pub fn or_into(&self, dst: &mut [u64]) {
        match self {
            TypeSet::None | TypeSet::All => {}
            TypeSet::Node(m) => dst[m.0 / 64] |= 1 << (m.0 % 64),
            TypeSet::Bits(b) => or_bits(dst, b),
        }
    }
    pub fn is_none(&self) -> bool {
        matches!(self, TypeSet::None)
    }
}

pub(crate) fn has_bit(bits: &[u64], idx: usize) -> bool {
    (bits[idx / 64] >> (idx % 64)) & 1 != 0
}

pub(crate) fn or_bits(dst: &mut [u64], src: &[u64]) {
    for (d, s) in dst.iter_mut().zip(src.iter()) {
        *d |= *s;
    }
}

/// What the table needs to know about the module around an operation.
#[derive(Clone, Copy)]
pub struct EffectCtx<'a> {
    pub m: &'a Module,
    pub tg: &'a TypeGraph,
    /// Defined functions by name (index into `m.funcs`).
    pub func_ix: &'a BTreeMap<String, usize>,
    /// Transitive `frees` summaries per function; `None` while the summaries themselves are being built.
    pub drops: Option<&'a [Vec<u64>]>,
}

/// The table's answer for one operation.
#[derive(Clone, Copy, Debug, Default)]
pub struct EffectInfo<'a> {
    pub effects: Effects,
    /// Types whose objects this op reads / writes / resizes (the op's own object type, not transitive).
    pub reads: TypeSet<'a>,
    pub writes: TypeSet<'a>,
    pub resizes: TypeSet<'a>,
    /// Types whose objects this op may actually free (verifier aliveness rules, call summaries).
    pub frees: TypeSet<'a>,
    /// Optimiser barrier 1 (`Model::dangerous` of v1): a superset of `frees`. Evaluate with
    /// [`EffectInfo::dangerous_for`], which asks about a type.
    pub dangerous: TypeSet<'a>,
    /// For `is_unique`: the operand type, for the two `is_unique` rules.
    pub unique_test_type: Option<&'a Ty>,
    /// A call of a function defined in the module (call-graph edge).
    pub callee: Option<usize>,
    /// The host interface (`host:log@1`) a call of an import uses.
    pub host: Option<&'a str>,
}

impl EffectInfo<'_> {
    /// Barrier 1: can this op invalidate a borrow / protection of an object of type `xty` by dropping a
    /// reference? A type outside the graph (an unmanaged scalar) is never dropped.
    pub fn dangerous_for(&self, tg: &TypeGraph, xty: &Ty) -> bool {
        let Some(xnode) = tg.node_of_ty(xty) else {
            return false;
        };
        self.dangerous.contains(xnode)
    }

    /// Barrier 2 (cursors, O-3): `dangerous` plus `is_unique` on a value of the same type or of any `fn`.
    pub fn invalidates_borrow(&self, tg: &TypeGraph, xty: &Ty) -> bool {
        if self.dangerous_for(tg, xty) {
            return true;
        }
        if let Some(ot) = self.unique_test_type {
            let ot = strip_opt(ot);
            let xt = strip_opt(xty);
            if ot == xt || matches!(xt, Ty::Fn(_)) {
                return true;
            }
        }
        false
    }

    /// Verifier rule O-2: can this op free an object of type `xty`?
    pub fn frees_ty(&self, tg: &TypeGraph, xty: &Ty) -> bool {
        tg.node_of_ty(xty).is_some_and(|n| self.frees.contains(n))
    }
}

fn managed(f: &Func, v: ValueId) -> bool {
    f.ty(v).is_managed()
}

/// The reach row of a value's type, when it has a node.
fn reach_of<'a>(tg: &'a TypeGraph, ty: &Ty) -> TypeSet<'a> {
    tg.node_of_ty(ty).map_or(TypeSet::None, |n| TypeSet::Bits(tg.reach_set(n)))
}

fn node_of<'a>(tg: &TypeGraph, ty: &Ty) -> TypeSet<'a> {
    tg.node_of_ty(ty).map_or(TypeSet::None, TypeSet::Node)
}

/// A dense index of every `Op` variant (exhaustive match: a new variant does not compile here), used by the
/// test that every variant has an effect-table entry.
pub fn op_variant_index(op: &Op) -> usize {
    match op {
        Op::Const(_) => 0,
        Op::Null => 1,
        Op::Uninit => 2,
        Op::Bin { .. } => 3,
        Op::Un { .. } => 4,
        Op::Cmp { .. } => 5,
        Op::Conv { .. } => 6,
        Op::Bitcast { .. } => 7,
        Op::Select { .. } => 8,
        Op::Alloc(_) => 9,
        Op::GetField { .. } => 10,
        Op::SetField { .. } => 11,
        Op::Tag { .. } => 12,
        Op::IsUnique { .. } => 13,
        Op::Clone { .. } => 14,
        Op::ArrayNew { .. } => 15,
        Op::ArrayLen { .. } => 16,
        Op::ArrayGet { .. } => 17,
        Op::ArraySet { .. } => 18,
        Op::ArrayPush { .. } => 19,
        Op::StrConst { .. } => 20,
        Op::StrLen { .. } => 21,
        Op::StrFromUtf8 { .. } => 22,
        Op::StrConcat { .. } => 23,
        Op::StrEq { .. } => 24,
        Op::StrCmp { .. } => 25,
        Op::StrSlice { .. } => 26,
        Op::StrByte { .. } => 27,
        Op::StrFromF64 { .. } => 28,
        Op::StrFromF32 { .. } => 29,
        Op::ArrayEmpty => 30,
        Op::ArrayConst { .. } => 31,
        Op::ArrayPop { .. } => 32,
        Op::IsNull { .. } => 33,
        Op::Opt { .. } => 34,
        Op::Unopt { .. } => 35,
        Op::ClosureNew { .. } => 36,
        Op::Call { .. } => 37,
        Op::CallClosure { .. } => 38,
        Op::Intrinsic { .. } => 39,
        Op::Retain { .. } => 40,
        Op::Release { .. } => 41,
        Op::GlobalGet { .. } => 42,
        Op::GlobalSet { .. } => 43,
        Op::Load { .. } => 44,
        Op::Store { .. } => 45,
        Op::Refine { .. } => 46,
        Op::AssertFact { .. } => 47,
        Op::CapNone => 48,
        Op::ArrayGetNb { .. } => 49,
        Op::ArraySetNb { .. } => 50,
        Op::StrByteNb { .. } => 51,
    }
}

/// Number of `Op` variants (`op_variant_index` is dense over `0..OP_VARIANTS`).
pub const OP_VARIANTS: usize = 52;

/// The effect table: what `op` (an instruction of `f`) may do. Every variant has an arm; there is no wildcard.
pub fn op_effects<'a>(ctx: &EffectCtx<'a>, f: &'a Func, op: &'a Op) -> EffectInfo<'a> {
    let tg = ctx.tg;
    let trap = if op.may_trap() { Effects::TRAP } else { Effects::NONE };
    let mut e = EffectInfo { effects: trap, ..EffectInfo::default() };
    match op {
        Op::Const(_)
        | Op::Null
        | Op::Uninit
        | Op::Bin { .. }
        | Op::Un { .. }
        | Op::Cmp { .. }
        | Op::Conv { .. }
        | Op::Bitcast { .. }
        | Op::Select { .. }
        | Op::Tag { .. }
        | Op::IsNull { .. }
        | Op::Opt { .. }
        | Op::Unopt { .. }
        | Op::ArrayLen { .. }
        | Op::StrConst { .. }
        | Op::StrLen { .. }
        | Op::StrEq { .. }
        | Op::StrCmp { .. }
        | Op::CapNone
        | Op::Refine { .. }
        | Op::AssertFact { .. } => {}
        Op::Alloc(_)
        | Op::ArrayNew { .. }
        | Op::ArrayEmpty
        | Op::ArrayConst { .. }
        | Op::StrFromUtf8 { .. }
        | Op::StrConcat { .. }
        | Op::StrSlice { .. }
        | Op::StrFromF64 { .. }
        | Op::StrFromF32 { .. } => e.effects |= Effects::ALLOC,
        Op::ClosureNew { .. } => e.effects |= Effects::ALLOC | Effects::RC,
        Op::GetField { obj, .. } => {
            e.effects |= Effects::READ_HEAP;
            e.reads = node_of(tg, f.ty(*obj));
        }
        Op::SetField { obj, val, init, .. } => {
            e.effects |= Effects::WRITE_HEAP;
            e.writes = node_of(tg, f.ty(*obj));
            if managed(f, *val) {
                e.effects |= Effects::RC;
            }
            if !*init {
                if managed(f, *val) {
                    e.effects |= Effects::DROP;
                }
                e.frees = reach_of(tg, f.ty(*val));
                if managed(f, *val) {
                    e.dangerous = reach_of(tg, f.ty(*val));
                }
            }
        }
        Op::IsUnique { obj } => {
            e.effects |= Effects::READ_HEAP | Effects::UNIQUE_TEST;
            e.reads = node_of(tg, f.ty(*obj));
            e.unique_test_type = Some(f.ty(*obj));
        }
        Op::Clone { obj } => {
            e.effects |= Effects::ALLOC | Effects::READ_HEAP | Effects::RC;
            e.reads = node_of(tg, f.ty(*obj));
            e.dangerous = TypeSet::All;
        }
        Op::ArrayGet { arr, .. } | Op::ArrayGetNb { arr, .. } => {
            e.effects |= Effects::READ_HEAP;
            e.reads = node_of(tg, f.ty(*arr));
        }
        Op::ArraySet { arr, val, .. } | Op::ArraySetNb { arr, val, .. } => {
            e.effects |= Effects::WRITE_HEAP;
            e.writes = node_of(tg, f.ty(*arr));
            if managed(f, *val) {
                e.effects |= Effects::RC | Effects::DROP;
                e.dangerous = reach_of(tg, f.ty(*val));
            }
            e.frees = reach_of(tg, f.ty(*val));
        }
        Op::ArrayPush { arr, val } => {
            // releases nothing, but can close a reference cycle (BA-P2c): a barrier, not a `frees`
            e.effects |= Effects::WRITE_HEAP | Effects::RESIZE | Effects::ALLOC;
            e.writes = node_of(tg, f.ty(*arr));
            e.resizes = node_of(tg, f.ty(*arr));
            if managed(f, *val) {
                e.effects |= Effects::RC;
                e.dangerous = reach_of(tg, f.ty(*val));
            }
        }
        Op::ArrayPop { arr } => {
            e.effects |= Effects::WRITE_HEAP | Effects::RESIZE;
            e.writes = node_of(tg, f.ty(*arr));
            e.resizes = node_of(tg, f.ty(*arr));
            if let Ty::Array(el) = strip_opt(f.ty(*arr)) {
                e.frees = reach_of(tg, el);
                if el.is_managed() {
                    e.effects |= Effects::RC | Effects::DROP;
                    e.dangerous = reach_of(tg, el);
                }
            }
        }
        Op::StrByte { s, .. } | Op::StrByteNb { s, .. } => {
            e.effects |= Effects::READ_HEAP;
            e.reads = node_of(tg, f.ty(*s));
        }
        Op::Call { callee, .. } => {
            e.effects |= Effects::CALL;
            if let Some(&ci) = ctx.func_ix.get(callee.as_str()) {
                e.callee = Some(ci);
                if let Some(d) = ctx.drops {
                    e.frees = TypeSet::Bits(&d[ci]);
                    e.dangerous = TypeSet::Bits(&d[ci]);
                }
            } else {
                // not a function of the module (an import): the host may call back into the guest
                e.effects |= Effects::HOST | Effects::DROP | Effects::RC | Effects::WRITE_HEAP | Effects::RESIZE | Effects::WRITE_GLOBAL;
                e.frees = TypeSet::Bits(tg.reach_set(NodeId::TOP));
                e.dangerous = TypeSet::All;
                e.host = ctx.m.import(callee).map(|i| i.module.as_str());
            }
        }
        Op::CallClosure { .. } | Op::Intrinsic { .. } | Op::Load { .. } | Op::Store { .. } => {
            e.effects |= Effects::all();
            e.effects = Effects(e.effects.0 & !(Effects::SUSPEND.0 | Effects::UNIQUE_TEST.0));
            e.frees = TypeSet::Bits(tg.reach_set(NodeId::TOP));
            e.dangerous = TypeSet::All;
        }
        Op::Retain { .. } => e.effects |= Effects::RC,
        Op::Release { val } => {
            e.effects |= Effects::RC;
            if managed(f, *val) {
                e.effects |= Effects::DROP;
                e.dangerous = reach_of(tg, f.ty(*val));
            }
            e.frees = reach_of(tg, f.ty(*val));
        }
        Op::GlobalGet { .. } => e.effects |= Effects::READ_GLOBAL,
        Op::GlobalSet { name, val } => {
            e.effects |= Effects::WRITE_GLOBAL;
            let gty = ctx.m.global(name).map_or_else(|| f.ty(*val), |g| &g.ty);
            if gty.is_managed() {
                e.effects |= Effects::RC | Effects::DROP;
                e.dangerous = reach_of(tg, gty);
            }
            e.frees = reach_of(tg, gty);
        }
    }
    e
}

/// The effects of a terminator: `await` may do anything and frees everything (R3-05).
pub fn terminator_effects(t: &Terminator) -> EffectInfo<'static> {
    match t {
        Terminator::Await { .. } => EffectInfo {
            effects: Effects::all(),
            reads: TypeSet::All,
            writes: TypeSet::All,
            resizes: TypeSet::All,
            frees: TypeSet::All,
            dangerous: TypeSet::All,
            ..EffectInfo::default()
        },
        Terminator::Trap(_) => EffectInfo { effects: Effects::TRAP, ..EffectInfo::default() },
        _ => EffectInfo::default(),
    }
}


/// The computed effects of one function, closed over its calls (V-ATTR-2).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FuncEffects {
    pub effects: Effects,
    /// Host interfaces used (`host:log@1`), also through callees.
    pub hosts: BTreeSet<String>,
    /// The function contains a loop (a retreating edge).
    pub loops: bool,
    /// The function takes part in a call cycle (or calls itself).
    pub recursion: bool,
}

/// True if the reachable CFG of `f` has a retreating edge (a loop).
fn has_loop(f: &Func) -> bool {
    let n = f.blocks.len();
    // iterative DFS: 0 = unseen, 1 = on the stack, 2 = done
    let mut state = vec![0u8; n];
    let mut stack: Vec<(usize, usize)> = vec![(0, 0)];
    state[0] = 1;
    while let Some(&mut (b, ref mut i)) = stack.last_mut() {
        let ts = f.blocks[b].term.targets();
        if *i < ts.len() {
            let t = ts[*i].block.0 as usize;
            *i += 1;
            match state[t] {
                0 => {
                    state[t] = 1;
                    stack.push((t, 0));
                }
                1 => return true,
                _ => {}
            }
        } else {
            state[b] = 2;
            stack.pop();
        }
    }
    false
}

/// Effects of every function of `m`, with callee effects folded in (a naive fixpoint over the call graph; only
/// used when a function carries an `#effects` attribute, so it is not on the compile path).
pub fn summarize_funcs(m: &Module, tg: &TypeGraph) -> Vec<FuncEffects> {
    let mut func_ix = BTreeMap::new();
    for (i, f) in m.funcs.iter().enumerate() {
        func_ix.insert(f.name.clone(), i);
    }
    let ctx = EffectCtx { m, tg, func_ix: &func_ix, drops: None };
    let n = m.funcs.len();
    let mut out: Vec<FuncEffects> = vec![FuncEffects::default(); n];
    let mut edges: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (i, f) in m.funcs.iter().enumerate() {
        out[i].loops = has_loop(f);
        for b in &f.blocks {
            for inst in &b.insts {
                let info = op_effects(&ctx, f, &inst.op);
                out[i].effects |= info.effects;
                if let Some(h) = info.host {
                    out[i].hosts.insert(h.to_string());
                }
                if let Some(c) = info.callee {
                    edges[i].push(c);
                }
            }
            out[i].effects |= terminator_effects(&b.term).effects;
        }
    }
    let mut changed = true;
    while changed {
        changed = false;
        for i in 0..n {
            for &c in &edges[i] {
                if c == i {
                    continue;
                }
                let (e, h) = (out[c].effects, out[c].hosts.clone());
                let o = &mut out[i];
                if o.effects | e != o.effects {
                    o.effects |= e;
                    changed = true;
                }
                for x in h {
                    if o.hosts.insert(x) {
                        changed = true;
                    }
                }
            }
        }
    }
    // recursion: a function reaches itself
    for i in 0..n {
        let mut seen = vec![false; n];
        let mut work: Vec<usize> = edges[i].clone();
        while let Some(c) = work.pop() {
            if c == i {
                out[i].recursion = true;
                break;
            }
            if !seen[c] {
                seen[c] = true;
                work.extend(edges[c].iter().copied());
            }
        }
    }
    out
}

/// The attribute names V-ATTR-2 requires for `fe`: `alloc` (ALLOC), `panic` (TRAP), `host:<name>` for every host
/// interface used (HOST), `loops` (a retreating edge) and `recursion` (a call cycle; there is no bit for either).
pub fn required_effect_names(fe: &FuncEffects) -> Vec<String> {
    let mut v = Vec::new();
    if fe.effects.contains(Effects::ALLOC) {
        v.push("alloc".to_string());
    }
    if fe.effects.contains(Effects::TRAP) {
        v.push("panic".to_string());
    }
    for h in &fe.hosts {
        // `host:log@1` -> `host:log`
        let base = h.rsplit_once('@').map_or(h.as_str(), |(a, _)| a);
        v.push(base.to_string());
    }
    if fe.loops {
        v.push("loops".to_string());
    }
    if fe.recursion {
        v.push("recursion".to_string());
    }
    v
}

// ---- call summaries -------------------------------------------------------

/// Transitive `frees` summaries of every function (stage 8.Perf.2c `CallGraphDrops`, moved here in S4).
pub struct CallSummaries<'a> {
    pub(crate) tg: &'a TypeGraph,
    pub func_ix: BTreeMap<String, usize>,
    pub(crate) edges: Vec<Vec<usize>>,
    pub(crate) direct: Vec<Vec<u64>>,
    pub drops: Vec<Vec<u64>>,
    pub(crate) order: Vec<usize>,
    /// Strongly connected component of every function, and the members of every component
    /// (ascending function index).
    pub(crate) scc: Vec<usize>,
    pub(crate) scc_members: Vec<Vec<usize>>,
    /// Component summaries already refreshed against the final summaries of their callees.
    pub(crate) scc_fresh: Vec<bool>,
}

/// Recursive components larger than this keep the conservative summary of the unoptimised module
/// (still a superset of what they can drop): bounds the summary maintenance per optimised function
/// (BA-P2c-01, previously a whole-module fixpoint after every changed function).
pub const SCC_REFRESH_MAX: usize = 64;

impl<'a> CallSummaries<'a> {
    pub fn build(m: &Module, tg: &'a TypeGraph) -> CallSummaries<'a> {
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
        let mut cg = CallSummaries {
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

    /// The direct `frees` bits and call edges of one function, read off the effect table
    /// ([`op_effects`]) so that the summaries and every pass query the same entries (SG-4).
    pub(crate) fn scan_func(
        m: &Module,
        f: &Func,
        tg: &TypeGraph,
        func_ix: &BTreeMap<String, usize>,
        bits: &mut [u64],
        edges: &mut Vec<usize>,
    ) {
        let ctx = EffectCtx { m, tg, func_ix, drops: None };
        for b in &f.blocks {
            for inst in &b.insts {
                let info = op_effects(&ctx, f, &inst.op);
                info.frees.or_into(bits);
                if let Some(ci) = info.callee {
                    edges.push(ci);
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
    pub(crate) fn compute_sccs(edges: &[Vec<usize>]) -> (Vec<usize>, Vec<Vec<usize>>) {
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
    pub(crate) fn before_func(&mut self, fi: usize) {
        let s = self.scc[fi];
        if !self.scc_fresh[s] {
            self.scc_fresh[s] = true;
            self.refresh_scc(s);
        }
    }

    /// After `fi` changed: rescan it and refresh its component.
    pub(crate) fn update_func(&mut self, m: &Module, fi: usize) {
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
