//! The Ownership level of the verifier (stage 8.IR2 slice S4, spec 3.7, 8.1 V-ATTR-3 and 8.4).
//!
//! Two layers, kept apart on purpose (spec 11, S4: "the new checks report, they do not decide"):
//!
//! * **The v1 model** ([`crate::ownership::Model`], today's `opt::check_func`): owned counts, joins, leaks at
//!   `ret`, cursor rules. Its violations are `errors`; the optimiser's skip decision is still this predicate.
//! * **The extended checks** (`extended`): aliveness of *every* use of a managed value (O-1), borrows from loads
//!   protected until an operation that can free their type or write their source (O-2), call operands that the
//!   call can clobber (O-4) with the `#final` chain exception (O-4b), and V-ATTR-3 (`#final` recomputed, one
//!   `setfield.init` per field and object, all of them before any other use). They are reported, never enforced,
//!   before S6, because the lowering still has shapes they reject (spec 11: L-1 and two pre-existing patterns).
//!
//! Split-generated `#async_poll` and `__cancel` bodies are exempt (spec SG-3, 5.3: their counts rest on the homing
//! invariant, which the O-rules do not express; checking them is the deferred async follow-up, 5.6). A function that
//! carries `await` is not exempt any more: the pre-split form never reaches the Ownership level (the Core verifier
//! rejects it, V-ASYNC-1) and `Model` still refuses it, so a pre-split module fails loudly here (facts are modelled
//! since S5, O-6).

use crate::effects::{op_effects, CallSummaries};
use crate::ownership::{Model, State};
use crate::type_graph::TypeGraph;
use crate::types::*;
use crate::verify::VerifyError;
use std::collections::{BTreeMap, BTreeSet};

/// The result of the Ownership level on a module.
#[derive(Clone, Debug, Default)]
pub struct OwnershipReport {
    /// Violations of the v1 model in functions that are not exempt.
    pub errors: Vec<VerifyError>,
    /// Violations of the extended checks (O-1 on every use, O-2, O-4, O-4b, V-ATTR-3): report only in S4.
    pub extended: Vec<VerifyError>,
    /// Functions checked, and functions exempt.
    pub checked: usize,
    pub exempt: usize,
}

/// Split-generated poll and cancel bodies (their counts follow the homing invariant, spec 5.3). Nothing else is exempt:
/// not the runtime thunks (`async.*_poll.N`, `__pollc`, `__drvpoll`, ... pass through O-4b), not a function with `await`.
pub fn is_exempt(f: &Func) -> bool {
    f.has_attr(crate::async_rt::ASYNC_POLL_ATTR) || f.name.ends_with("__cancel")
}

fn field_key(r: &FieldRef) -> String {
    format!("{}.{}.{}", r.ty, r.variant.as_deref().unwrap_or(""), r.field)
}

/// The `#final` fields of a module, recomputed (V-ATTR-3): every declared field that no non-init `setfield`
/// writes anywhere in the module. Keys are `Type.Variant.field` (`Variant` empty for structs and closure envs).
pub fn final_fields(m: &Module) -> BTreeSet<String> {
    let mut all = BTreeSet::new();
    for t in &m.types {
        match &t.kind {
            TypeKind::Struct { fields } => {
                for f in fields {
                    all.insert(format!("{}..{}", t.name, f.name));
                }
            }
            TypeKind::Closure { captures } => {
                for f in captures {
                    all.insert(format!("{}..{}", t.name, f.name));
                }
            }
            TypeKind::Union { variants } => {
                for v in variants {
                    for f in &v.fields {
                        all.insert(format!("{}.{}.{}", t.name, v.name, f.name));
                    }
                }
            }
        }
    }
    for f in &m.funcs {
        for b in &f.blocks {
            for i in &b.insts {
                if let Op::SetField { field, init: false, .. } = &i.op {
                    all.remove(&field_key(field));
                }
            }
        }
    }
    all
}

/// Run the Ownership level over a module (callers have already verified it at Core level).
pub fn ownership_report(m: &Module) -> OwnershipReport {
    ownership_report_with(m, true)
}

/// [`ownership_report`] with the choice of keeping the exemptions (`exempt`) or checking the split-generated poll and
/// cancel bodies too: only for measuring what the deferred async follow-up (spec 5.6) would have to repair.
pub fn ownership_report_with(m: &Module, exempt: bool) -> OwnershipReport {
    let tg = TypeGraph::build(m);
    let cs = CallSummaries::build(m, &tg);
    let finals = final_fields(m);
    let mut rep = OwnershipReport::default();
    for f in &m.funcs {
        if exempt && is_exempt(f) {
            rep.exempt += 1;
            continue;
        }
        rep.checked += 1;
        let model = Model::with_drops(m, f, &tg, &cs.func_ix, &cs.drops).with_finals(&finals).with_bridge_borrows();
        match model.entry_states() {
            Err(es) => {
                for e in es {
                    // the model's messages by rule: BA-P2d-01 is O-4, the cursor rules are O-3, the counts O-1
                    let rule = if e.contains("passed to a call that can drop it") {
                        "O-4"
                    } else if e.contains("cursor") || e.contains("borrowed block parameter") {
                        "O-3"
                    } else {
                        "O-1"
                    };
                    rep.errors.push(VerifyError { func: Some(f.name.clone()), rule, msg: e });
                }
            }
            Ok(entry) => extended(&model, &entry, &mut rep.extended),
        }
    }
    attr_final(m, &finals, &mut rep.extended);
    rep
}

/// V-ATTR-3 on type attributes: a type that carries `#final(field, Variant.field, ...)` must name exactly its
/// recomputed `#final` fields.
fn attr_final(m: &Module, finals: &BTreeSet<String>, out: &mut Vec<VerifyError>) {
    for t in &m.types {
        let Some(a) = t.attrs.iter().find(|a| a.name == "final") else { continue };
        let prefix = format!("{}.", t.name);
        let want: BTreeSet<String> = finals
            .iter()
            .filter_map(|k| k.strip_prefix(&prefix))
            .map(|r| r.strip_prefix('.').unwrap_or(r).to_string())
            .collect();
        let got: BTreeSet<String> = a.args.iter().cloned().collect();
        if want != got {
            out.push(VerifyError {
                func: None,
                rule: "V-ATTR-3",
                msg: format!("type {}: #final lists {got:?} but the module's recomputed final fields are {want:?}", t.name),
            });
        }
    }
}

/// Where a protected (borrowed) value came from, for rule O-2's "writes the field it was read from".
#[derive(Clone, Debug, PartialEq, Eq)]
enum Src {
    Field(String),
    Elem(Ty),
    Global(String),
    /// a `borrow` block parameter
    Cursor,
}

type Prot = BTreeMap<u32, Src>;

struct Ext<'a, 'b> {
    model: &'b Model<'a>,
    /// value defined by a load (`getfield`, `array.get`, `global.get`)
    is_load: Vec<bool>,
}

impl<'a> Ext<'a, '_> {
    fn tg(&self) -> &'a TypeGraph {
        self.model.ctx.tg
    }

    /// Is the root `r` alive at this point? `cons` = positions in which the current instruction consumes each root.
    fn alive(&self, st: &State, prot: &Prot, r: u32, cons: &BTreeMap<u32, usize>) -> bool {
        if st.get(&r).copied().unwrap_or(0) >= 1 || self.model.is_param_borrowed[r as usize] || prot.contains_key(&r) {
            return true;
        }
        self.model.covered(st, r, cons)
    }
}

fn extended(model: &Model<'_>, entry: &[Option<State>], out: &mut Vec<VerifyError>) {
    let f = model.f;
    let n = f.values.len();
    let mut is_load = vec![false; n];
    for b in &f.blocks {
        for i in &b.insts {
            match &i.op {
                Op::GetField { .. } => {
                    for r in &i.results {
                        is_load[r.0 as usize] = true;
                    }
                }
                Op::ArrayGet { .. } | Op::GlobalGet { .. } => {
                    for r in &i.results {
                        is_load[r.0 as usize] = true;
                    }
                }
                _ => {}
            }
        }
    }
    let ext = Ext { model, is_load };
    let nb = f.blocks.len();
    // protected-borrow sets at block entry: forward, intersection at joins
    let mut pe: Vec<Option<Prot>> = vec![None; nb];
    pe[0] = Some(Prot::new());
    let mut work = vec![0usize];
    let mut iters = 0usize;
    while let Some(bi) = work.pop() {
        iters += 1;
        if iters > 64 * nb + 64 {
            break; // the sets only shrink; this is a guard, not a limit that is expected to bind
        }
        let Some(st0) = entry[bi].as_ref() else { continue };
        let mut st = st0.clone();
        let mut prot = pe[bi].clone().unwrap_or_default();
        for inst in &f.blocks[bi].insts {
            ext.step(&mut st, &mut prot, inst, None);
        }
        for t in f.blocks[bi].term.targets() {
            let tb = &f.blocks[t.block.0 as usize];
            let mut next = prot.clone();
            for (i, p) in tb.params.iter().enumerate() {
                if tb.is_param_borrowed(i) {
                    if let Some(r) = model.tracked(*p) {
                        next.insert(r, Src::Cursor);
                    }
                }
            }
            let ti = t.block.0 as usize;
            match &mut pe[ti] {
                None => {
                    pe[ti] = Some(next);
                    work.push(ti);
                }
                Some(old) => {
                    let before = old.len();
                    old.retain(|k, v| next.get(k) == Some(v));
                    if old.len() != before {
                        work.push(ti);
                    }
                }
            }
        }
    }
    // report pass
    let mut errs: Vec<VerifyError> = Vec::new();
    for (bi, b) in f.blocks.iter().enumerate() {
        let (Some(st0), Some(p0)) = (entry[bi].as_ref(), pe[bi].as_ref()) else { continue };
        let mut st = st0.clone();
        let mut prot = p0.clone();
        for inst in &b.insts {
            ext.step(&mut st, &mut prot, inst, Some(&mut errs));
        }
    }
    init_rules(f, &mut errs);
    for mut e in errs {
        e.func = Some(f.name.clone());
        out.push(e);
    }
}

impl Ext<'_, '_> {
    /// Check the uses of `inst` (when `errs` is given), then apply its effect to `st` and `prot`.
    fn step(&self, st: &mut State, prot: &mut Prot, inst: &Inst, errs: Option<&mut Vec<VerifyError>>) {
        let model = self.model;
        let f = model.f;
        let info = op_effects(&model.ctx, f, &inst.op);
        if let Some(errs) = errs {
            let cons = model.consumed(&inst.op).unwrap_or_default();
            let mut cons_n: BTreeMap<u32, usize> = BTreeMap::new();
            for c in &cons {
                if let Some(r) = model.tracked(*c) {
                    *cons_n.entry(r).or_insert(0) += 1;
                }
            }
            let mut ops_n: BTreeMap<u32, i32> = BTreeMap::new();
            for o in inst.op.operands() {
                if let Some(r) = model.tracked(o) {
                    *ops_n.entry(r).or_insert(0) += 1;
                }
            }
            let is_call = matches!(inst.op, Op::Call { .. } | Op::CallClosure { .. });
            for (r, total) in ops_n {
                let k = cons_n.get(&r).copied().unwrap_or(0) as i32;
                if total <= k || matches!(inst.op, Op::Release { .. }) {
                    continue; // consuming uses are the count model's (`c >= 1`)
                }
                let rty = f.ty(ValueId(r));
                let name = &f.value(ValueId(r)).name;
                // a protected borrow does not survive the call that can free it (O-4); everything else is O-1/O-2
                let call_frees = is_call && info.frees_ty(self.tg(), rty);
                let ok = if call_frees {
                    st.get(&r).copied().unwrap_or(0) > k
                        || model.is_param_borrowed[r as usize]
                        || self.model.covered(st, r, &cons_n)
                } else {
                    self.alive(st, prot, r, &cons_n)
                };
                if !ok {
                    let rule = if call_frees {
                        "O-4"
                    } else if self.is_load[r as usize] {
                        "O-2"
                    } else {
                        "O-1"
                    };
                    let what = if call_frees {
                        "passed to a call that can free it without a count of its own"
                    } else {
                        "used while neither counted, protected nor `#final`-covered"
                    };
                    errs.push(VerifyError { func: None, rule, msg: format!("%{name} {what}") });
                }
            }
        }
        // protection ends at an operation that can free the type or writes the source (O-2)
        if !prot.is_empty() {
            let tg = self.tg();
            // O-2 amendment (BA-IR2-06): a `release` of a root this function holds at least two counts of, before the
            // release, frees nothing (the object keeps a count; see the spec, 8.4 O-2). `st` is still the state before
            // this instruction. Cursors (O-3), O-4 and the optimiser's predicates are not affected.
            let frees_nothing = match &inst.op {
                Op::Release { val } => model.tracked(*val).is_some_and(|r| st.get(&r).copied().unwrap_or(0) >= 2),
                _ => false,
            };
            prot.retain(|&r, src| {
                if matches!(src, Src::Cursor) {
                    // cursors are the v1 rule O-3 (invalidates_borrow)
                    return !info.invalidates_borrow(tg, f.ty(ValueId(r)));
                }
                if !frees_nothing && info.frees_ty(tg, f.ty(ValueId(r))) {
                    return false;
                }
                match (&inst.op, &*src) {
                    (Op::SetField { field, init: false, .. }, Src::Field(k)) => field_key(field) != *k,
                    (Op::ArraySet { arr, .. } | Op::ArrayPush { arr, .. } | Op::ArrayPop { arr }, Src::Elem(t)) => {
                        crate::type_graph::strip_opt(f.ty(*arr)).erased() != t.erased()
                    }
                    (Op::GlobalSet { name, .. }, Src::Global(g)) => name != g,
                    _ => true,
                }
            });
        }
        // a load of a protected container is itself protected (until the same ends)
        let alive_obj = |o: ValueId| model.tracked(o).is_none_or(|r| self.alive(st, prot, r, &BTreeMap::new()));
        let new_prot: Vec<(u32, Src)> = match &inst.op {
            Op::GetField { field, obj } if alive_obj(*obj) => inst
                .results
                .iter()
                .filter_map(|r| model.tracked(*r).filter(|&t| t == r.0).map(|t| (t, Src::Field(field_key(field)))))
                .collect(),
            Op::ArrayGet { arr, .. } if alive_obj(*arr) => inst
                .results
                .iter()
                .filter_map(|r| {
                    model.tracked(*r).filter(|&t| t == r.0).map(|t| {
                        (t, Src::Elem(crate::type_graph::strip_opt(f.ty(*arr)).clone()))
                    })
                })
                .collect(),
            Op::GlobalGet { name } => inst
                .results
                .iter()
                .filter_map(|r| model.tracked(*r).filter(|&t| t == r.0).map(|t| (t, Src::Global(name.clone()))))
                .collect(),
            _ => Vec::new(),
        };
        // evolve the counts like the model does (its error list is not wanted here)
        let mut scratch = BTreeSet::new();
        let (mut e1, mut b1) = (Vec::new(), BTreeSet::new());
        model.step(st, &mut scratch, inst, &mut e1, &mut b1);
        for (r, s) in new_prot {
            prot.insert(r, s);
        }
    }
}

/// V-ATTR-3, the init part: one `setfield.init` per (object, field), all before any other use of the object
/// (checked per block, on the values the lowering allocates).
fn init_rules(f: &Func, errs: &mut Vec<VerifyError>) {
    for b in &f.blocks {
        let mut inits: BTreeSet<(u32, String)> = BTreeSet::new();
        let mut used: BTreeSet<u32> = BTreeSet::new();
        for i in &b.insts {
            if let Op::SetField { field, obj, init: true, val } = &i.op {
                if !inits.insert((obj.0, field_key(field))) {
                    errs.push(VerifyError {
                        func: None,
                        rule: "V-ATTR-3",
                        msg: format!("second setfield.init of {} on %{}", field_key(field), f.value(*obj).name),
                    });
                }
                if used.contains(&obj.0) {
                    errs.push(VerifyError {
                        func: None,
                        rule: "V-ATTR-3",
                        msg: format!("setfield.init of {} on %{} after another use of the object", field_key(field), f.value(*obj).name),
                    });
                }
                used.insert(val.0);
            } else {
                for o in i.op.operands() {
                    used.insert(o.0);
                }
            }
        }
    }
}
