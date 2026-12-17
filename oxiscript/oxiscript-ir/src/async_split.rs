#![allow(clippy::pedantic, clippy::nursery, clippy::needless_range_loop)] // a port of the lowering's async_split.rs, kept line for line
//! `split_async`: the state-machine transform of an `async` function as an IR-to-IR pass (stage 8.IR2 slice S6,
//! spec 5.2 and 5.3), a port of the lowering's `async_split.rs` with **identical output**.
//!
//! The input is the lowering's pre-split form: the body of `@f__poll(%f0: ref AF_f)` is lowered as if `await` did not
//! suspend, and every suspension point ends its `park` block in an [`Terminator::Await`] (today's `@__park` marker);
//! the per-body data of the lowering (`AsyncBody`) is the attribute `#async_body(f__cancel, AF_f, defers, p0, ...)` on
//! the poll function. The pass
//!
//! * adds a **dispatch block** `switch state` in front (state 0 = start, state k = resume at site k, a trapping
//!   default; the done state is -1, the cancelled state -2);
//! * adds a **resume block** `resume_k` that branches to the re-check block of site k, and turns every `await` into
//!   "store `state = k`, return 0";
//! * **homes** every value live into a re-check block: a frame field `h_<value>` written right after the definition
//!   and read at every use, holding a reference of its own (the references of the unsplit program are surrendered at
//!   the park and re-acquired at the resume);
//! * enters loops that contain a suspension point through a block of their own (`hpre`/`edge`), so a resume keeps
//!   the CFG reducible;
//! * generates `@f__cancel` from the sites, and the helpers `@async.cancel_children` and `@async.run_defers` on demand.
//!
//! The normative behaviour is this code (spec 5.3), tested against the in-lowering split at the same commit.
//! Rules A-1..A-4 (spec 8.5) are checked first, by [`check_presplit`]; a violation is an internal compiler error
//! (`OXS-E0700` in the lowering), never a panic.

use crate::build::{field_ty, fn_ty, getf, kint, load_field, renumber, setf, tgt, Fb};
use crate::types::*;
use crate::types::Ty as It;
use std::collections::{BTreeSet, HashMap};

/// The attribute that carries the lowering's `AsyncBody` on a poll function of the pre-split form.
pub const ASYNC_BODY_ATTR: &str = "async_body";
/// The module attribute of a module that stops before the split (spec 5.3).
pub const PRESPLIT_FORM_ATTR: &str = "form";

/// State of the lowering that the split reads and updates: the names of its interned strings. The empty string is the
/// placeholder of a `str` loop parameter on a resume edge.
#[derive(Clone, Debug, Default)]
pub struct SplitEnv {
    /// The number of strings the lowering interned (the next data name is `s<interned>`).
    pub interned: usize,
    /// The data name of the empty string, if the lowering interned it already (or the split did).
    pub empty_str: Option<String>,
}

impl SplitEnv {
    /// The environment of a module that was not produced by the lowering (tests, tools): the strings are the module's own
    /// non-raw data entries.
    pub fn of_module(m: &Module) -> SplitEnv {
        let strs = m.data.iter().filter(|d| !d.raw);
        SplitEnv { interned: strs.clone().count(), empty_str: strs.clone().find(|d| d.text.is_empty()).map(|d| d.name.clone()) }
    }
}

/// An internal error of the split's input check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SplitError {
    /// The rule (`A-1`..`A-4`) or `"split"`.
    pub rule: &'static str,
    /// The poll function.
    pub func: String,
    pub msg: String,
}

impl std::fmt::Display for SplitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "internal: {} in `{}`: {}", self.rule, self.func, self.msg)
    }
}

/// What a suspension point waits on (the `cancel` function cancels it).
#[derive(Clone, Debug)]
enum Awaited {
    /// A `Pending` of the given `OxPend` type: cancel its closure.
    Pend(String),
    /// A `Task` cell: its scope cancels the child.
    Task,
    /// A host operation (operands: the capability handle and the operation id): the interface's `op_cancel` import.
    HostOp(String),
}

impl Awaited {
    /// How many operands this awaited thing takes.
    fn arity(&self) -> usize {
        match self {
            Awaited::HostOp(_) => 2,
            _ => 1,
        }
    }
}

/// One suspension point, read off an `await` terminator.
#[derive(Clone, Debug)]
struct Site {
    k: i32,
    awaited: Vec<Awaited>,
    scope_tys: Vec<String>,
}

/// An async function body waiting for the transform: the `#async_body` attribute and the sites of the function.
struct Body {
    poll: String,
    cancel: String,
    frame: String,
    sites: Vec<Site>,
    /// Frame fields holding the owned parameters (their values are already homed there).
    param_fields: Vec<String>,
    has_defers: bool,
}

/// The operands of an `await` in the order of today's marker: `[awaited operands..., open scopes...]`.
fn await_args(awaited: &[AwaitedOp], scopes: &[(String, ValueId)]) -> Vec<ValueId> {
    let mut v = Vec::new();
    for a in awaited {
        match a {
            AwaitedOp::Pend { pending, .. } => v.push(*pending),
            AwaitedOp::Task { cell } => v.push(*cell),
            AwaitedOp::HostOp { cap, op, .. } => v.extend([*cap, *op]),
        }
    }
    v.extend(scopes.iter().map(|(_, s)| *s));
    v
}

fn sanitize(s: &str) -> String {
    let mut o: String = s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' }).collect();
    if o.is_empty() {
        o.push('x');
    }
    o
}

/// The name of the module's import of the `oxi:rt` scheduler function `field`; declared when absent (as the lowering's
/// `rt_import` does).
fn sched_import(m: &mut Module, field: &str) -> String {
    if let Some(i) = m.imports.iter().find(|i| i.module == "oxi:rt" && i.field == field) {
        return i.name.clone();
    }
    let name = format!("rt.{}", sanitize(field));
    let sig = crate::rt::sched_import_sig(field).expect("scheduler import");
    m.imports.push(Import { name: name.clone(), module: "oxi:rt".to_string(), field: field.to_string(), sig });
    name
}

fn ensure_cancel_children(m: &mut Module) -> String {
    let name = crate::async_rt::CANCEL_CHILDREN_FUNC.to_string();
    if m.func(&name).is_none() {
        let cancel = sched_import(m, "oxi_sched_cancel");
        m.funcs.push(crate::async_rt::cancel_children_func(&cancel));
    }
    name
}

fn ensure_run_defers(m: &mut Module) -> String {
    let name = crate::async_rt::RUN_DEFERS_FUNC.to_string();
    if m.func(&name).is_none() {
        m.funcs.push(crate::async_rt::run_defers_func());
    }
    name
}

/// Run the split over every async body of the module (spec 5.3): the input check (A-1..A-4) first, then the
/// transform of each poll function in module order, which is the order the lowering registered them in. Nothing is
/// changed when the check fails.
pub fn split_async(m: &mut Module, env: &mut SplitEnv) -> Result<(), SplitError> {
    let bodies = read_bodies(m)?;
    for b in &bodies {
        split_one(m, env, b)?;
    }
    m.attrs.retain(|a| !(a.name == PRESPLIT_FORM_ATTR && a.args.first().is_some_and(|x| x == "presplit")));
    Ok(())
}

/// The input check of `split_async` (rules A-1..A-4 of spec 8.5), without changing the module.
pub fn check_presplit(m: &Module) -> Result<(), SplitError> {
    read_bodies(m).map(|_| ())
}

fn bad(rule: &'static str, f: &Func, msg: impl Into<String>) -> SplitError {
    SplitError { rule, func: f.name.clone(), msg: msg.into() }
}

/// Every id the check indexes with is in range (a malformed module is an error, not a panic).
fn ids_in_range(f: &Func) -> Result<(), SplitError> {
    let (nv, nb) = (f.values.len(), f.blocks.len());
    let vok = |v: &ValueId| (v.0 as usize) < nv;
    let tok = |t: &Target| (t.block.0 as usize) < nb && t.args.iter().all(vok);
    if nb == 0 || !f.params.iter().all(|p| vok(&p.value)) {
        return Err(bad("split", f, "a function without blocks, or a parameter without a value"));
    }
    for b in &f.blocks {
        let ok = b.params.iter().all(vok)
            && b.insts.iter().all(|i| i.results.iter().all(vok) && i.op.operands().iter().all(vok))
            && b.term.operands().iter().all(vok)
            && b.term.targets().iter().all(|t| tok(t));
        if !ok {
            return Err(bad("split", f, format!("block `{}` names a value or a block that does not exist", b.label)));
        }
    }
    Ok(())
}

/// A-1..A-4 for every function of the module, and the bodies in module order.
fn read_bodies(m: &Module) -> Result<Vec<Body>, SplitError> {
    let mut bodies = Vec::new();
    let mut cancels: BTreeSet<&str> = BTreeSet::new();
    for f in &m.funcs {
        let has_await = f.blocks.iter().any(|b| matches!(b.term, Terminator::Await { .. }));
        let Some(attr) = f.attrs.iter().find(|a| a.name == ASYNC_BODY_ATTR) else {
            if has_await {
                return Err(bad("A-1", f, "`await` in a function without `#async_body`"));
            }
            continue;
        };
        ids_in_range(f)?;
        // ---- A-1: the attribute
        if attr.args.len() < 3 || !matches!(attr.args[2].as_str(), "0" | "1") {
            return Err(bad("A-1", f, "`#async_body` is `(cancel, frame, defers, parameter fields...)` with `defers` 0 or 1"));
        }
        let (cancel, frame, has_defers) = (attr.args[0].clone(), attr.args[1].clone(), attr.args[2] == "1");
        let Some(TypeKind::Struct { fields }) = m.type_decl(&frame).map(|t| &t.kind) else {
            return Err(bad("A-1", f, format!("the frame `{frame}` is not a struct type of the module")));
        };
        if f.params.len() != 1 || f.ty(f.params[0].value) != &Ty::Ref(frame.clone()) {
            return Err(bad("A-1", f, format!("the poll function's only parameter must be a `ref {frame}`")));
        }
        let param_fields: Vec<String> = attr.args[3..].to_vec();
        if let Some(p) = param_fields.iter().find(|p| !fields.iter().any(|fl| &fl.name == *p)) {
            return Err(bad("A-1", f, format!("`{p}` is not a field of the frame `{frame}`")));
        }
        if m.func(&cancel).is_some() || m.import(&cancel).is_some() || !cancels.insert(&attr.args[0]) {
            return Err(bad("A-1", f, format!("the cancel function `{cancel}` exists already (the split creates it)")));
        }
        // ---- A-2: the site constants
        let mut consts: HashMap<ValueId, i128> = HashMap::new();
        for b in &f.blocks {
            for i in &b.insts {
                if let (Op::Const(Const::Int(n)), Some(r)) = (&i.op, i.results.first()) {
                    if f.ty(*r) == &Ty::I32 {
                        consts.insert(*r, *n);
                    }
                }
            }
        }
        let nb = f.blocks.len();
        let succs: Vec<Vec<usize>> = f.blocks.iter().map(|b| b.term.targets().iter().map(|t| t.block.0 as usize).collect()).collect();
        let dom = doms(&succs, nb);
        // where every value is defined: (block, instruction index; -1 for parameters)
        let mut def: Vec<Option<(usize, i64)>> = vec![None; f.values.len()];
        for p in &f.params {
            def[p.value.0 as usize] = Some((0, -1));
        }
        for (bi, b) in f.blocks.iter().enumerate() {
            for p in &b.params {
                def[p.0 as usize] = Some((bi, -1));
            }
            for (ii, i) in b.insts.iter().enumerate() {
                for r in &i.results {
                    def[r.0 as usize] = Some((bi, ii as i64));
                }
            }
        }
        let dominating = |v: ValueId, bi: usize| def[v.0 as usize].is_some_and(|(db, _)| dom.reach(bi) && dom.reach(db) && dom.dominates(db, bi));
        let mut sites: Vec<Site> = Vec::new();
        for (bi, b) in f.blocks.iter().enumerate() {
            let Terminator::Await { site, awaited, scopes, resume } = &b.term else { continue };
            let Some(&k) = consts.get(site) else {
                return Err(bad("A-2", f, format!("block `{}`: the site of an `await` is not an `i32` constant", b.label)));
            };
            if !(1..=i128::from(i32::MAX)).contains(&k) {
                return Err(bad("A-2", f, format!("block `{}`: the site number {k} is not positive", b.label)));
            }
            // ---- A-3: operands well typed and dominating
            let mut awd: Vec<Awaited> = Vec::new();
            let mut ops: Vec<ValueId> = Vec::new();
            for a in awaited {
                match a {
                    AwaitedOp::Pend { ty, pending } => {
                        if m.type_decl(ty).is_none() || f.ty(*pending) != &Ty::Ref(ty.clone()) {
                            return Err(bad("A-3", f, format!("block `{}`: a `Pending` operand must be a `ref {ty}`", b.label)));
                        }
                        awd.push(Awaited::Pend(ty.clone()));
                        ops.push(*pending);
                    }
                    AwaitedOp::Task { cell } => {
                        if !matches!(f.ty(*cell), Ty::Ref(t) if m.type_decl(t).is_some()) {
                            return Err(bad("A-3", f, format!("block `{}`: a `Task` operand must be a reference to a cell type", b.label)));
                        }
                        awd.push(Awaited::Task);
                        ops.push(*cell);
                    }
                    AwaitedOp::HostOp { cancel, cap, op } => {
                        let Some(imp) = m.import(cancel) else {
                            return Err(bad("A-3", f, format!("block `{}`: `{cancel}` is not an import", b.label)));
                        };
                        let want: Vec<&Ty> = imp.sig.params.iter().collect();
                        if want.len() != 2 || f.ty(*cap) != want[0] || f.ty(*op) != want[1] || f.ty(*op) != &Ty::I32 {
                            return Err(bad("A-3", f, format!("block `{}`: a host operation is a capability and an `i32` operation id, the parameters of `{cancel}`", b.label)));
                        }
                        awd.push(Awaited::HostOp(cancel.clone()));
                        ops.extend([*cap, *op]);
                    }
                }
            }
            for (sty, sv) in scopes {
                if m.type_decl(sty).is_none() || f.ty(*sv) != &Ty::Ref(sty.clone()) {
                    return Err(bad("A-3", f, format!("block `{}`: an open scope must be a `ref {sty}`", b.label)));
                }
                ops.push(*sv);
            }
            ops.push(*site);
            if let Some(v) = ops.iter().find(|v| !dominating(**v, bi)) {
                return Err(bad("A-3", f, format!("block `{}`: the operand %{} of an `await` does not dominate it", b.label, f.value(*v).name)));
            }
            // ---- A-4: the resume target carries no block arguments
            if !resume.args.is_empty() {
                return Err(bad("A-4", f, format!("block `{}`: the resume target of an `await` carries block arguments", b.label)));
            }
            sites.push(Site { k: k as i32, awaited: awd, scope_tys: scopes.iter().map(|(t, _)| t.clone()).collect() });
        }
        // ---- A-2: numbered 1..n without gaps or duplicates
        sites.sort_by_key(|s| s.k);
        if sites.iter().enumerate().any(|(i, s)| s.k != i as i32 + 1) {
            return Err(bad("A-2", f, "the sites of a function are numbered 1..n without gaps or duplicates"));
        }
        bodies.push(Body { poll: f.name.clone(), cancel, frame, sites, param_fields, has_defers });
    }
    Ok(bodies)
}

/// A sparse set of value numbers (a dense bit matrix of blocks x values is quadratic for a big function).
struct Bits {
    s: BTreeSet<u32>,
}

impl Bits {
    fn new(_n: usize) -> Bits {
        Bits { s: BTreeSet::new() }
    }
    fn set(&mut self, i: usize) {
        self.s.insert(i as u32);
    }
    fn get(&self, i: usize) -> bool {
        self.s.contains(&(i as u32))
    }
    fn or_with(&mut self, o: &Bits) -> bool {
        let before = self.s.len();
        self.s.extend(o.s.iter().copied());
        self.s.len() != before
    }
    fn minus(&mut self, o: &Bits) {
        self.s.retain(|x| !o.s.contains(x));
    }
    fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        self.s.iter().map(|&x| x as usize)
    }
}

struct Home {
    field: String,
    /// The type of the value (the field holds `field_ty` of it).
    ty: It,
    /// Whether the definition already is the field (a parameter): nothing to store.
    prehomed: bool,
}

fn split_one(m: &mut Module, env: &mut SplitEnv, body: &Body) -> Result<(), SplitError> {
    let Some(fi) = m.funcs.iter().position(|f| f.name == body.poll) else { return Ok(()) };
    let mut f = m.funcs[fi].clone();
    let frame_v = f.params[0].value;
    let nv = f.values.len();
    let nb = f.blocks.len();
    // ---- the park points
    struct Park {
        block: usize,
        k: i32,
        check: BlockId,
        args: Vec<ValueId>,
    }
    let mut consts: HashMap<ValueId, i128> = HashMap::new();
    for b in &f.blocks {
        for i in &b.insts {
            if let (Op::Const(Const::Int(n)), Some(r)) = (&i.op, i.results.first()) {
                consts.insert(*r, *n);
            }
        }
    }
    let mut parks: Vec<Park> = Vec::new();
    for (bi, b) in f.blocks.iter().enumerate() {
        if let Terminator::Await { site, awaited, scopes, resume } = &b.term {
            let k = consts.get(site).copied().unwrap_or(0) as i32;
            parks.push(Park { block: bi, k, check: resume.block, args: await_args(awaited, scopes) });
        }
    }
    // ---- liveness (backward dataflow over the naive CFG; the operands of an `await` are not uses)
    let mut use_: Vec<Bits> = (0..nb).map(|_| Bits::new(nv)).collect();
    let mut def: Vec<Bits> = (0..nb).map(|_| Bits::new(nv)).collect();
    for (bi, b) in f.blocks.iter().enumerate() {
        for p in &b.params {
            def[bi].set(p.0 as usize);
        }
        for i in &b.insts {
            for o in i.op.operands() {
                if !def[bi].get(o.0 as usize) {
                    use_[bi].set(o.0 as usize);
                }
            }
            for r in &i.results {
                def[bi].set(r.0 as usize);
            }
        }
        if !matches!(b.term, Terminator::Await { .. }) {
            for o in b.term.operands() {
                if !def[bi].get(o.0 as usize) {
                    use_[bi].set(o.0 as usize);
                }
            }
        }
    }
    let succs: Vec<Vec<usize>> = f.blocks.iter().map(|b| b.term.targets().iter().map(|t| t.block.0 as usize).collect()).collect();
    let mut live_in: Vec<Bits> = (0..nb).map(|_| Bits::new(nv)).collect();
    let mut changed = true;
    while changed {
        changed = false;
        for bi in (0..nb).rev() {
            let mut out = Bits::new(nv);
            for &s in &succs[bi] {
                out.or_with(&live_in[s]);
            }
            out.minus(&def[bi]);
            out.or_with(&use_[bi]);
            if live_in[bi].or_with(&out) {
                changed = true;
            }
        }
    }
    // ---- the homed set
    let mut seeds = BTreeSet::new();
    for p in &parks {
        for v in live_in[p.check.0 as usize].iter() {
            seeds.insert(v);
        }
        for a in &p.args {
            seeds.insert(a.0 as usize);
        }
    }
    seeds.remove(&(frame_v.0 as usize));
    // alias classes of `opt` / `unopt` are homed as a unit
    let mut parent: Vec<usize> = (0..nv).collect();
    fn find(p: &mut [usize], mut x: usize) -> usize {
        while p[x] != x {
            p[x] = p[p[x]];
            x = p[x];
        }
        x
    }
    let mut def_op: HashMap<usize, (usize, usize)> = HashMap::new();
    let mut param_block: HashMap<usize, usize> = HashMap::new();
    for (bi, b) in f.blocks.iter().enumerate() {
        for p in &b.params {
            param_block.insert(p.0 as usize, bi);
        }
        for (ii, i) in b.insts.iter().enumerate() {
            for r in &i.results {
                def_op.insert(r.0 as usize, (bi, ii));
            }
            if let (Op::Opt { val } | Op::Unopt { val }, Some(r)) = (&i.op, i.results.first()) {
                let (a, c) = (find(&mut parent, r.0 as usize), find(&mut parent, val.0 as usize));
                parent[a] = c;
            }
        }
    }
    let mut class_has: BTreeSet<usize> = BTreeSet::new();
    for &s in &seeds {
        class_has.insert(find(&mut parent, s));
    }
    let remat = |v: usize, f: &Func| -> bool {
        matches!(def_op.get(&v).map(|&(b, i)| &f.blocks[b].insts[i].op), Some(Op::Const(_) | Op::Uninit))
    };
    let mut homed = vec![false; nv];
    for v in 0..nv {
        if v == frame_v.0 as usize {
            continue;
        }
        if class_has.contains(&find(&mut parent, v)) && !remat(v, &f) {
            homed[v] = true;
        }
    }
    // parameters of the function: values loaded from a parameter field in the entry block
    let mut prehome: HashMap<usize, String> = HashMap::new();
    for i in &f.blocks[0].insts {
        match &i.op {
            Op::GetField { field, obj } if *obj == frame_v && field.ty == body.frame && body.param_fields.contains(&field.field) => {
                prehome.insert(i.results[0].0 as usize, field.field.clone());
            }
            Op::Unopt { val } => {
                if let Some(fl) = prehome.get(&(val.0 as usize)).cloned() {
                    prehome.insert(i.results[0].0 as usize, fl);
                }
            }
            _ => {}
        }
    }
    // ---- the frame fields of the homed values
    let mut homes: HashMap<usize, Home> = HashMap::new();
    let mut new_fields: Vec<Field> = Vec::new();
    for v in 0..nv {
        if !homed[v] {
            continue;
        }
        let ty = f.values[v].ty.clone();
        if let Some(fl) = prehome.get(&v) {
            homes.insert(v, Home { field: fl.clone(), ty, prehomed: true });
            continue;
        }
        let field = format!("h_{}", f.values[v].name);
        new_fields.push(Field { name: field.clone(), ty: field_ty(&ty) });
        homes.insert(v, Home { field, ty, prehomed: false });
    }
    // ---- owned or borrowed definition of every homed value
    let owned_def_fn = |v: usize, f: &Func| -> bool {
        if let Some(&(bi, ii)) = def_op.get(&v) {
            matches!(
                f.blocks[bi].insts[ii].op,
                Op::Alloc(_) | Op::Clone { .. } | Op::ArrayNew { .. } | Op::ArrayEmpty | Op::ArrayConst { .. } | Op::ArrayPop { .. } | Op::StrFromUtf8 { .. } | Op::StrConcat { .. } | Op::StrSlice { .. } | Op::StrFromF64 { .. } | Op::StrFromF32 { .. } | Op::ClosureNew { .. } | Op::Call { .. } | Op::CallClosure { .. }
            )
        } else if let Some(&bi) = param_block.get(&v) {
            let b = &f.blocks[bi];
            b.params.iter().position(|p| p.0 as usize == v).is_some_and(|ix| !b.is_param_borrowed(ix))
        } else {
            false
        }
    };
    let owned: Vec<bool> = (0..nv).map(|v| homes.contains_key(&v) && owned_def_fn(v, &f)).collect();
    // the owned reference counts of the source program at every suspension point: the program's references are
    // surrendered at the park (the frame fields keep the objects alive) and re-acquired at the resume, so a
    // cancelled task leaks nothing and copy-on-write sees the counts of the unsplit program
    let roots_of: Vec<usize> = (0..nv).map(|v| find(&mut parent, v)).collect();
    let park_counts: HashMap<i32, Vec<(usize, i32)>> = {
        let pb: Vec<(usize, i32)> = parks.iter().map(|p| (p.block, p.k)).collect();
        owned_counts_at_parks(m, &f, &roots_of, &pb)
            .into_iter()
            .map(|(k, m)| (k, m.into_iter().filter(|(r, n)| *n > 0 && homes.contains_key(r)).collect()))
            .collect()
    };
    // constants that are used after a resume are re-created at the use
    let mut remat_consts: HashMap<usize, (It, Op)> = HashMap::new();
    for v in 0..nv {
        if v != frame_v.0 as usize && class_has.contains(&find(&mut parent, v)) && remat(v, &f) {
            if let Some(&(bi, ii)) = def_op.get(&v) {
                // a constant, or the `uninit` placeholder of `let x: T;` (never read, only released or overwritten:
                // the zero reference is re-created at each use instead of being stored in a non-null field)
                if let op @ (Op::Const(_) | Op::Uninit) = &f.blocks[bi].insts[ii].op {
                    remat_consts.insert(v, (f.values[v].ty.clone(), op.clone()));
                }
            }
        }
    }
    // ---- rewrite
    let frame_ty = body.frame.clone();
    let mut cx = Rw { f: &mut f, frame_ty: frame_ty.clone(), frame_v, homes: &homes, remat: &remat_consts };
    let mut new_blocks: Vec<Block> = Vec::new();
    let park_blocks: HashMap<usize, i32> = parks.iter().map(|p| (p.block, p.k)).collect();
    let old_blocks = std::mem::take(&mut cx.f.blocks);
    for (bi, ob) in old_blocks.iter().enumerate() {
        let mut insts: Vec<Inst> = Vec::new();
        // homed block parameters are stored first
        for (pi, p) in ob.params.iter().enumerate() {
            let _ = pi;
            if homes.contains_key(&(p.0 as usize)) {
                cx.store_home(&mut insts, *p, owned[p.0 as usize]);
            }
        }
        // homes of fresh objects are stored once their `setfield.init` run is over
        let mut pending: Vec<ValueId> = Vec::new();
        for i in &ob.insts {
            let keeps_init = matches!(&i.op, Op::SetField { obj, init: true, .. } if pending.contains(obj));
            if !keeps_init {
                for r in std::mem::take(&mut pending) {
                    cx.store_home(&mut insts, r, owned[r.0 as usize]);
                }
            }
            let mut inst = i.clone();
            let ops_old = inst.op.operands();
            let mut repl: Vec<ValueId> = Vec::with_capacity(ops_old.len());
            for (ix, o) in ops_old.iter().enumerate() {
                if keeps_init && ix == 0 {
                    repl.push(*o);
                    continue;
                }
                if let Some(x) = cx.load_use(&mut insts, *o) {
                    repl.push(x);
                } else {
                    repl.push(*o);
                }
            }
            for (slot, v) in inst.op.operands_mut().into_iter().zip(repl) {
                *slot = v;
            }
            let results = inst.results.clone();
            insts.push(inst);
            for r in results {
                if homes.contains_key(&(r.0 as usize)) {
                    if matches!(i.op, Op::Alloc(_)) {
                        pending.push(r);
                    } else {
                        cx.store_home(&mut insts, r, owned[r.0 as usize]);
                    }
                }
            }
        }
        for r in std::mem::take(&mut pending) {
            cx.store_home(&mut insts, r, owned[r.0 as usize]);
        }
        // terminator
        let mut term = ob.term.clone();
        if let Some(&k) = park_blocks.get(&bi) {
            for &(r, n) in park_counts.get(&k).map_or(&[][..], |v| &v[..]) {
                if let Some(x) = cx.load_use(&mut insts, ValueId(r as u32)) {
                    for _ in 0..n {
                        cx.push(&mut insts, Op::Release { val: x }, &[]);
                    }
                }
            }
            let kv = cx.new_const(&mut insts, It::I32, i128::from(k));
            cx.push(&mut insts, Op::SetField { field: crate::FieldRef { ty: frame_ty.clone(), variant: None, field: "state".into() }, obj: frame_v, val: kv, init: false }, &[]);
            let z = cx.new_const(&mut insts, It::I32, 0);
            term = Terminator::Ret(vec![z]);
        } else {
            let ops_old = term.operands();
            let mut repl = Vec::new();
            for o in &ops_old {
                repl.push(cx.load_use(&mut insts, *o).unwrap_or(*o));
            }
            for (slot, v) in term.operands_mut().into_iter().zip(repl) {
                *slot = v;
            }
            shift_targets(&mut term, 1);
        }
        new_blocks.push(Block { label: ob.label.clone(), params: ob.params.clone(), borrowed: ob.borrowed.clone(), insts, term, term_loc: ob.term_loc });
    }
    // ---- loops that contain a suspension point: the resume must enter them through their header
    // (the CFG has to stay reducible, so a resume may not jump into the middle of a loop)
    // the `check -> park -> check` loop of an await needs no entry block: a resume enters its header directly
    let check_blocks: BTreeSet<usize> = parks.iter().map(|p| p.check.0 as usize).collect();
    let loops: Vec<(usize, BTreeSet<usize>)> = natural_loops(&succs, nb).into_iter().filter(|(h, _)| !check_blocks.contains(h)).collect();
    let chain_of = |c: usize| -> Vec<usize> {
        let mut v: Vec<usize> = (0..loops.len()).filter(|&i| loops[i].1.contains(&c)).collect();
        v.sort_by_key(|&i| std::cmp::Reverse(loops[i].1.len()));
        v
    };
    let used_loops: Vec<usize> = {
        let mut u: BTreeSet<usize> = BTreeSet::new();
        for p in &parks {
            u.extend(chain_of(p.check.0 as usize));
        }
        u.into_iter().collect()
    };
    // ---- dispatch, resume blocks
    let nold = new_blocks.len();
    let mut tail: Vec<Block> = Vec::new();
    let bad_ix = (1 + nold + parks.len()) as u32;
    let hbase = bad_ix + 1;
    let hpre_ix: HashMap<usize, u32> = used_loops.iter().enumerate().map(|(i, &l)| (l, hbase + i as u32)).collect();
    let hpre_of_header: HashMap<usize, u32> = used_loops.iter().map(|&l| (loops[l].0, hpre_ix[&l])).collect();
    // every edge into a header of such a loop goes through its entry block (with the resume key 0)
    for (bi, b) in new_blocks.iter_mut().enumerate() {
        let _ = bi;
        let mut zero: Option<ValueId> = None;
        let mut fix = |t: &mut crate::Target, b_insts: &mut Vec<Inst>, cx: &mut Rw<'_>| {
            if let Some(&hp) = hpre_of_header.get(&((t.block.0 - 1) as usize)) {
                let z = *zero.get_or_insert_with(|| cx.new_const(b_insts, It::I32, 0));
                t.block = BlockId(hp);
                t.args.insert(0, z);
            }
        };
        let mut term = b.term.clone();
        match &mut term {
            Terminator::Br(t) => fix(t, &mut b.insts, &mut cx),
            Terminator::BrIf { then, els, .. } => {
                fix(then, &mut b.insts, &mut cx);
                fix(els, &mut b.insts, &mut cx);
            }
            Terminator::Switch { cases, default, .. } => {
                for (_, t) in cases.iter_mut() {
                    fix(t, &mut b.insts, &mut cx);
                }
                fix(default, &mut b.insts, &mut cx);
            }
            _ => {}
        }
        b.term = term;
    }
    let mut cases: Vec<(i64, crate::Target)> = vec![(0, tgt(BlockId(1), &[]))];
    let mut insts: Vec<Inst> = Vec::new();
    let st = cx.new_value("st", It::I32);
    insts.push(Inst { results: vec![st], op: Op::GetField { field: crate::FieldRef { ty: frame_ty.clone(), variant: None, field: "state".into() }, obj: frame_v }, loc: None });
    // placeholders for the parameters of a loop entry block on the resume edge
    let hparams: HashMap<usize, Vec<It>> = used_loops.iter().map(|&l| (l, new_blocks_param_tys(&old_blocks, loops[l].0, cx.f))).collect();
    let mut extra: Vec<Block> = Vec::new();
    for &l in &used_loops {
        let mut params = Vec::new();
        let rk = cx.new_value("rk", It::I32);
        params.push(rk);
        let qs: Vec<ValueId> = hparams[&l].iter().map(|t| cx.new_value("q", t.clone())).collect();
        params.extend(qs.iter().copied());
        let borrowed = vec![false; params.len()];
        extra.push(Block { label: format!("hpre{}", loops[l].0), params, borrowed, insts: vec![], term: Terminator::Trap(crate::TrapKind::Unreachable), term_loc: None });
    }
    let mut edges: Vec<Block> = Vec::new();
    let edge_base = hbase + used_loops.len() as u32;
    for (li, &l) in used_loops.iter().enumerate() {
        let (h, body) = (&loops[l].0, &loops[l].1);
        let qs: Vec<ValueId> = extra[li].params[1..].to_vec();
        let rk = extra[li].params[0];
        let mut ecases: Vec<(i64, crate::Target)> = Vec::new();
        let mut seen: BTreeSet<i32> = BTreeSet::new();
        for p in &parks {
            if !body.contains(&(p.check.0 as usize)) || !seen.insert(p.k) {
                continue;
            }
            let chain = chain_of(p.check.0 as usize);
            let next = chain.iter().position(|&x| x == l).and_then(|i| chain.get(i + 1)).copied();
            let mut ei: Vec<Inst> = Vec::new();
            for (q, t) in qs.iter().zip(&hparams[&l]) {
                if t.is_managed() {
                    cx.push(&mut ei, Op::Release { val: *q }, &[]);
                }
            }
            let target = match next {
                Some(nl) => {
                    let k = cx.new_const(&mut ei, It::I32, i128::from(p.k));
                    let mut args = vec![k];
                    for t in &hparams[&nl] {
                        args.push(cx.placeholder(&mut ei, t, empty_str(env, m)));
                    }
                    tgt(BlockId(hpre_ix[&nl]), &args)
                }
                None => tgt(BlockId(p.check.0 + 1), &[]),
            };
            let eb = edge_base + edges.len() as u32;
            edges.push(Block { label: format!("edge{}_{}", h, p.k), params: vec![], borrowed: vec![], insts: ei, term: Terminator::Br(target), term_loc: None });
            ecases.push((i64::from(p.k), tgt(BlockId(eb), &[])));
        }
        let hargs: Vec<ValueId> = qs.clone();
        extra[li].term = Terminator::Switch { value: rk, cases: ecases, default: tgt(BlockId((*h + 1) as u32), &hargs) };
    }
    for (n, p) in parks.iter().enumerate() {
        let rb = (1 + nold + n) as u32;
        cases.push((i64::from(p.k), tgt(BlockId(rb), &[])));
        let chain = chain_of(p.check.0 as usize);
        let mut ri: Vec<Inst> = Vec::new();
        for &(r, n) in park_counts.get(&p.k).map_or(&[][..], |v| &v[..]) {
            if let Some(x) = cx.load_use(&mut ri, ValueId(r as u32)) {
                for _ in 0..n {
                    cx.push(&mut ri, Op::Retain { val: x }, &[]);
                }
            }
        }
        let term = match chain.first() {
            Some(&l0) => {
                let k = cx.new_const(&mut ri, It::I32, i128::from(p.k));
                let mut args = vec![k];
                for t in &hparams[&l0] {
                    args.push(cx.placeholder(&mut ri, t, empty_str(env, m)));
                }
                Terminator::Br(tgt(BlockId(hpre_ix[&l0]), &args))
            }
            None => Terminator::Br(tgt(BlockId(p.check.0 + 1), &[])),
        };
        tail.push(Block { label: format!("resume{}", p.k), params: vec![], borrowed: vec![], insts: ri, term, term_loc: None });
    }
    tail.push(Block { label: "bad".into(), params: vec![], borrowed: vec![], insts: vec![], term: Terminator::Trap(crate::TrapKind::Unreachable), term_loc: None });
    tail.extend(extra);
    tail.extend(edges);
    let dispatch = Block { label: "dispatch".into(), params: vec![], borrowed: vec![], insts, term: Terminator::Switch { value: st, cases, default: tgt(BlockId(bad_ix), &[]) }, term_loc: None };
    let mut blocks = vec![dispatch];
    blocks.extend(new_blocks);
    blocks.extend(tail);
    let mut unch: Vec<String> = vec!["dispatch".into(), "bad".into()];
    for b in &blocks {
        if b.label.starts_with("hpre") || b.label.starts_with("edge") {
            unch.push(b.label.clone());
        }
    }
    for p in &parks {
        unch.push(format!("resume{}", p.k));
        unch.push(blocks[1 + p.block].label.clone());
        unch.push(blocks[1 + p.check.0 as usize].label.clone());
    }
    unch.sort();
    unch.dedup();
    f.blocks = blocks;
    f.attrs.retain(|a| a.name != "uncharged" && a.name != ASYNC_BODY_ATTR);
    f.attrs.push(Attr { name: "uncharged".into(), args: unch });
    renumber(&mut f);
    m.funcs[fi] = f;
    // ---- the frame type gets the homes
    if let Some(t) = m.types.iter_mut().find(|t| t.name == frame_ty) {
        if let TypeKind::Struct { fields } = &mut t.kind {
            fields.extend(new_fields);
        }
    }
    build_cancel(m, body, &homes_by_value(&homes, &parks.iter().flat_map(|p| p.args.clone()).collect::<Vec<_>>()), &parks.iter().map(|p| (p.k, p.args.clone())).collect::<Vec<_>>());
    Ok(())
}


/// `func @f__cancel(%f: ref F) -> void` (AS-41, AS-52).
fn build_cancel(m: &mut Module, body: &Body, homes: &HashMap<ValueId, (String, It)>, park_args: &[(i32, Vec<ValueId>)]) {
    let frame = body.frame.clone();
    let mut fb = Fb::new(&body.cancel);
    let f = fb.param("f", It::Ref(frame.clone()), false);
    let out = fb.new_block("out");
    let st = getf(&mut fb, &frame, "state", f, It::I32);
    let mut cases: Vec<(i64, crate::Target)> = Vec::new();
    let fin = fb.new_block("fin");
    cases.push((-1, tgt(fin, &[])));
    // cancelled already (a frame handed to a driver task is cancelled once from the awaiting frame, once by the driver)
    cases.push((-2, tgt(fin, &[])));
    let mut site_blocks = Vec::new();
    for s in &body.sites {
        let b = fb.new_block("site");
        cases.push((i64::from(s.k), tgt(b, &[])));
        site_blocks.push(b);
    }
    fb.term(Terminator::Switch { value: st, cases, default: tgt(out, &[]) });
    let cancel_children = ensure_cancel_children(m);
    for (s, b) in body.sites.iter().zip(site_blocks) {
        fb.cur = b;
        let args: Vec<ValueId> = park_args.iter().find(|(k, _)| *k == s.k).map(|(_, a)| a.clone()).unwrap_or_default();
        let mut at = 0usize;
        for aw in &s.awaited {
            match aw {
                Awaited::Pend(pty) => {
                    if let Some((field, ty)) = args.get(at).and_then(|a| homes.get(a)) {
                        let p = load_field(&mut fb, &frame, field, f, ty);
                        let cc = getf(&mut fb, pty, "cancel", p, fn_ty(vec![], vec![]));
                        fb.emit0(Op::CallClosure { callee: cc, args: vec![] });
                    }
                }
                Awaited::HostOp(sym) => {
                    if let (Some((fc, tc)), Some((fo, to))) = (args.get(at).and_then(|a| homes.get(a)), args.get(at + 1).and_then(|a| homes.get(a))) {
                        let cap = load_field(&mut fb, &frame, fc, f, tc);
                        let op = load_field(&mut fb, &frame, fo, f, to);
                        fb.emit1(Op::Call { callee: sym.clone(), args: vec![cap, op] }, It::I32);
                    }
                }
                Awaited::Task => {}
            }
            at += aw.arity();
        }
        for (j, sty) in s.scope_tys.iter().enumerate() {
            if let Some(a) = args.get(at + j) {
                if let Some((field, ty)) = homes.get(a) {
                    let o = load_field(&mut fb, &frame, field, f, ty);
                    let ch = getf(&mut fb, sty, "children", o, It::Array(Box::new(It::U64)));
                    fb.emit0(Op::Call { callee: cancel_children.clone(), args: vec![ch] });
                }
            }
        }
        fb.term(Terminator::Br(tgt(out, &[])));
    }
    fb.cur = out;
    if body.has_defers {
        let arr_ty = It::Array(Box::new(fn_ty(vec![], vec![])));
        let arr = load_field(&mut fb, &frame, "defers", f, &arr_ty);
        let rd = ensure_run_defers(m);
        fb.emit0(Op::Call { callee: rd, args: vec![arr] });
    }
    let c = kint(&mut fb, It::I32, -2);
    setf(&mut fb, &frame, "state", f, c, false);
    fb.term(Terminator::Br(tgt(fin, &[])));
    fb.cur = fin;
    fb.term(Terminator::Ret(vec![]));
    m.funcs.push(fb.finish());
}


fn homes_by_value(homes: &HashMap<usize, Home>, wanted: &[ValueId]) -> HashMap<ValueId, (String, It)> {
    wanted.iter().filter_map(|v| homes.get(&(v.0 as usize)).map(|h| (*v, (h.field.clone(), h.ty.clone())))).collect()
}

fn shift_targets(t: &mut Terminator, by: u32) {
    match t {
        Terminator::Br(x) => x.block.0 += by,
        Terminator::BrIf { then, els, .. } => {
            then.block.0 += by;
            els.block.0 += by;
        }
        Terminator::Switch { cases, default, .. } => {
            for (_, c) in cases {
                c.block.0 += by;
            }
            default.block.0 += by;
        }
        _ => {}
    }
}

/// The rewrite state of one function.
struct Rw<'h> {
    f: &'h mut Func,
    frame_ty: String,
    frame_v: ValueId,
    homes: &'h HashMap<usize, Home>,
    remat: &'h HashMap<usize, (It, Op)>,
}

impl Rw<'_> {
    fn new_value(&mut self, hint: &str, ty: It) -> ValueId {
        let id = ValueId(self.f.values.len() as u32);
        self.f.values.push(ValueInfo { name: format!("{hint}{}", id.0), ty });
        id
    }

    fn push(&mut self, insts: &mut Vec<Inst>, op: Op, results: &[ValueId]) {
        insts.push(Inst { results: results.to_vec(), op, loc: None });
    }

    fn new_const(&mut self, insts: &mut Vec<Inst>, ty: It, n: i128) -> ValueId {
        let v = self.new_value("k", ty);
        self.push(insts, Op::Const(Const::Int(n)), &[v]);
        v
    }

    /// Store the (just defined) homed value `v` into its field. An owned definition moves its reference into the
    /// field; a borrowed one is retained first.
    fn store_home(&mut self, insts: &mut Vec<Inst>, v: ValueId, owned: bool) {
        let h = &self.homes[&(v.0 as usize)];
        if h.prehomed {
            return;
        }
        let (field, ty) = (h.field.clone(), h.ty.clone());
        let managed = ty.is_managed();
        // the field always holds a reference of its own: the source program's retains and releases of `v` are kept
        // (applied to the loaded value), so reference counts, and with them copy-on-write, are those of the
        // unsplit program plus one
        let _ = owned;
        if managed {
            self.push(insts, Op::Retain { val: v }, &[]);
        }
        let fty = field_ty(&ty);
        let w = if fty != ty {
            let w = self.new_value("o", fty);
            self.push(insts, Op::Opt { val: v }, &[w]);
            w
        } else {
            v
        };
        let op = Op::SetField { field: crate::FieldRef { ty: self.frame_ty.clone(), variant: None, field }, obj: self.frame_v, val: w, init: false };
        self.push(insts, op, &[]);
    }

    /// A value of type `t` that is never observed (the parameters of a loop entry on a resume edge).
    fn placeholder(&mut self, insts: &mut Vec<Inst>, t: &It, empty_str: String) -> ValueId {
        let v = self.new_value("ph", t.clone());
        let op = match t {
            It::Bool => Op::Const(Const::Bool(false)),
            It::F32 => Op::Const(Const::F32(0)),
            It::F64 => Op::Const(Const::F64(0)),
            It::Opt(_) => Op::Null,
            It::Str => Op::StrConst { data: empty_str },
            It::Array(_) => Op::ArrayEmpty,
            It::Ref(_) | It::Fn(_) => Op::Uninit,
            It::Cap(_) => Op::CapNone,
            _ => Op::Const(Const::Int(0)),
        };
        self.push(insts, op, &[v]);
        v
    }

    /// The value to use in place of `o`: a fresh load from the home (or a re-created constant); `None` if `o` is
    /// not homed. A consuming use retains the loaded reference; a borrowed use as a call argument is retained for the
    /// duration of the call.
    fn load_use(&mut self, insts: &mut Vec<Inst>, o: ValueId) -> Option<ValueId> {
        if let Some((ty, op)) = self.remat.get(&(o.0 as usize)) {
            let v = self.new_value("kr", ty.clone());
            self.push(insts, op.clone(), &[v]);
            return Some(v);
        }
        let h = self.homes.get(&(o.0 as usize))?;
        let (field, ty) = (h.field.clone(), h.ty.clone());
        let fty = field_ty(&ty);
        let g = self.new_value("ld", fty.clone());
        self.push(insts, Op::GetField { field: crate::FieldRef { ty: self.frame_ty.clone(), variant: None, field }, obj: self.frame_v }, &[g]);
        let x = if fty != ty {
            let x = self.new_value("ul", ty.clone());
            self.push(insts, Op::Unopt { val: g }, &[x]);
            x
        } else {
            g
        };
        Some(x)
    }
}

/// The IR types of the parameters of block `h` (old numbering).
fn new_blocks_param_tys(old: &[Block], h: usize, f: &Func) -> Vec<It> {
    old[h].params.iter().map(|p| f.values[p.0 as usize].ty.clone()).collect()
}

/// Dominators of a CFG by Cooper-Harvey-Kennedy over a reverse postorder, queried through dominator-tree intervals.
struct Doms {
    preds: Vec<Vec<usize>>,
    reached: Vec<bool>,
    tin: Vec<usize>,
    tout: Vec<usize>,
}

impl Doms {
    fn reach(&self, b: usize) -> bool {
        self.reached[b]
    }
    fn dominates(&self, a: usize, b: usize) -> bool {
        self.tin[a] <= self.tin[b] && self.tout[b] <= self.tout[a]
    }
}

fn doms(succs: &[Vec<usize>], nb: usize) -> Doms {
    let mut preds: Vec<Vec<usize>> = vec![Vec::new(); nb];
    for (b, ss) in succs.iter().enumerate() {
        for &t in ss {
            preds[t].push(b);
        }
    }
    // postorder (iterative DFS from the entry)
    let mut order: Vec<usize> = Vec::new();
    let mut state = vec![0u8; nb];
    let mut stack: Vec<(usize, usize)> = vec![(0, 0)];
    state[0] = 1;
    while let Some(&mut (u, ref mut ei)) = stack.last_mut() {
        if *ei < succs[u].len() {
            let v = succs[u][*ei];
            *ei += 1;
            if state[v] == 0 {
                state[v] = 1;
                stack.push((v, 0));
            }
        } else {
            stack.pop();
            order.push(u);
        }
    }
    let reached: Vec<bool> = state.iter().map(|&s| s != 0).collect();
    let reach = |b: usize| reached[b];
    let mut po = vec![usize::MAX; nb];
    for (i, &b) in order.iter().enumerate() {
        po[b] = i;
    }
    let mut idom = vec![usize::MAX; nb];
    idom[0] = 0;
    let mut changed = true;
    while changed {
        changed = false;
        for &b in order.iter().rev() {
            if b == 0 {
                continue;
            }
            let mut new = usize::MAX;
            for &p in &preds[b] {
                if !reach(p) || idom[p] == usize::MAX {
                    continue;
                }
                new = if new == usize::MAX {
                    p
                } else {
                    let (mut x, mut y) = (p, new);
                    while x != y {
                        while po[x] < po[y] {
                            x = idom[x];
                        }
                        while po[y] < po[x] {
                            y = idom[y];
                        }
                    }
                    x
                };
            }
            if new != idom[b] {
                idom[b] = new;
                changed = true;
            }
        }
    }
    // dominator tree intervals
    let mut kids: Vec<Vec<usize>> = vec![Vec::new(); nb];
    for b in 1..nb {
        if reach(b) && idom[b] != usize::MAX {
            kids[idom[b]].push(b);
        }
    }
    let (mut tin, mut tout) = (vec![0usize; nb], vec![0usize; nb]);
    let mut clock = 0usize;
    let mut st: Vec<(usize, usize)> = vec![(0, 0)];
    tin[0] = 0;
    while let Some(&mut (u, ref mut ci)) = st.last_mut() {
        if *ci == 0 {
            tin[u] = clock;
            clock += 1;
        }
        if *ci < kids[u].len() {
            let v = kids[u][*ci];
            *ci += 1;
            st.push((v, 0));
        } else {
            tout[u] = clock;
            st.pop();
        }
    }
    Doms { preds, reached, tin, tout }
}

/// Natural loops of the CFG (`succs`): `(header, body)`, one per header (back edges to one header are merged).
fn natural_loops(succs: &[Vec<usize>], nb: usize) -> Vec<(usize, BTreeSet<usize>)> {
    let d = doms(succs, nb);
    let (preds, reach) = (&d.preds, |b: usize| d.reach(b));
    let dominates = |a: usize, b: usize| d.dominates(a, b);
    let mut out: Vec<(usize, BTreeSet<usize>)> = Vec::new();
    for s in 0..nb {
        if !reach(s) {
            continue;
        }
        for &t in &succs[s] {
            if dominates(t, s) {
                // back edge s -> t: the body is every block that reaches s without passing through t
                let mut body: BTreeSet<usize> = BTreeSet::from([t]);
                let mut stack = vec![s];
                while let Some(x) = stack.pop() {
                    if body.insert(x) {
                        stack.extend(preds[x].iter().copied().filter(|&p| reach(p)));
                    }
                }
                if let Some(e) = out.iter_mut().find(|(h, _)| *h == t) {
                    e.1.extend(body);
                } else {
                    out.push((t, body));
                }
            }
        }
    }
    out
}

/// Data name of the empty string (placeholder of a `str` loop parameter on a resume edge).
fn empty_str(env: &mut SplitEnv, m: &mut Module) -> String {
    if let Some(n) = &env.empty_str {
        return n.clone();
    }
    let name = format!("s{}", env.interned);
    m.data.push(DataDecl { name: name.clone(), text: String::new(), raw: false });
    env.interned += 1;
    env.empty_str = Some(name.clone());
    name
}

/// The owned reference count of every alias root at the end of each park block (spec `ir.md` section 4 model, the
/// same counting `crate::opt` does): `park blocks (block, site) -> site -> [(root, count)]`.
fn owned_counts_at_parks(m: &crate::Module, f: &Func, root: &[usize], parks: &[(usize, i32)]) -> HashMap<i32, Vec<(usize, i32)>> {
    type St = std::collections::BTreeMap<usize, i32>;
    let managed = |v: ValueId| f.ty(v).is_managed();
    let r = |v: ValueId| root[v.0 as usize];
    let nb = f.blocks.len();
    let mut entry: Vec<Option<St>> = vec![None; nb];
    let mut st0 = St::new();
    for p in &f.params {
        if p.own && managed(p.value) {
            st0.insert(r(p.value), 1);
        }
    }
    entry[0] = Some(st0);
    let mut out: HashMap<i32, Vec<(usize, i32)>> = HashMap::new();
    let park_of: HashMap<usize, i32> = parks.iter().copied().collect();
    let mut work = vec![0usize];
    let mut visited = vec![false; nb];
    while let Some(bi) = work.pop() {
        if visited[bi] {
            continue;
        }
        visited[bi] = true;
        let b = &f.blocks[bi];
        let mut st = entry[bi].clone().unwrap_or_default();
        let consume = |st: &mut St, v: ValueId| {
            if managed(v) {
                *st.entry(r(v)).or_insert(0) -= 1;
            }
        };
        for i in &b.insts {
            match &i.op {
                Op::Retain { val } => {
                    if managed(*val) {
                        *st.entry(r(*val)).or_insert(0) += 1;
                    }
                }
                Op::Release { val } => consume(&mut st, *val),
                op => {
                    match op {
                        Op::SetField { val, .. } | Op::ArraySet { val, .. } | Op::ArrayPush { val, .. } | Op::GlobalSet { val, .. } => consume(&mut st, *val),
                        Op::ClosureNew { captures, .. } => {
                            for c in captures {
                                consume(&mut st, *c);
                            }
                        }
                        Op::Call { callee, args } => {
                            if let Some(g) = m.func(callee) {
                                for (a, p) in args.iter().zip(&g.params) {
                                    if p.own {
                                        consume(&mut st, *a);
                                    }
                                }
                            } else if m.import(callee).is_some() {
                                for a in args {
                                    if matches!(f.ty(*a), It::Fn(_)) {
                                        consume(&mut st, *a);
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                    let fresh = matches!(op, Op::Alloc(_) | Op::Clone { .. } | Op::ArrayNew { .. } | Op::ArrayEmpty | Op::ArrayConst { .. } | Op::ArrayPop { .. } | Op::StrFromUtf8 { .. } | Op::StrConcat { .. } | Op::StrSlice { .. } | Op::StrFromF64 { .. } | Op::StrFromF32 { .. } | Op::ClosureNew { .. } | Op::Call { .. } | Op::CallClosure { .. });
                    if fresh {
                        for res in &i.results {
                            if managed(*res) {
                                st.insert(r(*res), 1);
                            }
                        }
                    }
                }
            }
        }
        if let Some(&k) = park_of.get(&bi) {
            out.insert(k, st.iter().map(|(a, b)| (*a, *b)).collect());
        }
        let mut edge = |t: &crate::Target, st: &St, work: &mut Vec<usize>| {
            let tb = &f.blocks[t.block.0 as usize];
            let mut s = st.clone();
            for (a, (p, bor)) in t.args.iter().zip(tb.params.iter().zip(&tb.borrowed)) {
                let _ = p;
                if !*bor && managed(*a) {
                    *s.entry(r(*a)).or_insert(0) -= 1;
                }
            }
            for (p, bor) in tb.params.iter().zip(&tb.borrowed) {
                if !*bor && managed(*p) {
                    s.insert(r(*p), 1);
                }
            }
            s.retain(|_, n| *n != 0);
            let ti = t.block.0 as usize;
            if entry[ti].is_none() {
                entry[ti] = Some(s);
            }
            work.push(ti);
        };
        match &b.term {
            Terminator::Br(t) => edge(t, &st, &mut work),
            Terminator::BrIf { then, els, .. } => {
                edge(then, &st, &mut work);
                edge(els, &st, &mut work);
            }
            Terminator::Switch { cases, default, .. } => {
                for (_, t) in cases {
                    edge(t, &st, &mut work);
                }
                edge(default, &st, &mut work);
            }
            _ => {}
        }
    }
    out
}
