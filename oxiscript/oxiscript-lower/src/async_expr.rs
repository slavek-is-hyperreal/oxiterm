//! The async constructs inside a function body (stage 8.4, step A3): `await`, `scope` / `tryScope`, `s.spawn`,
//! `t.cancel()`, `defer` and `select`.
//!
//! Every suspension point is first lowered as if it did not suspend:
//!
//! ```text
//!   br check
//! check:  <fail-fast check>; d = poll the awaited thing; br_if d, ready, park
//! park:   <register the waker>; call @__park(site, awaited, scopes...); br check
//! ready:  take the result
//! ```
//!
//! `async_split` later turns every `@__park` into a real suspension (spec AS-42: every resume re-checks its
//! condition, so a spurious wake is harmless).

use crate::async_split::{Awaited, Site};
use crate::async_types::{alloc_obj, fn_ty, getf, kbool, kint, load_field, setf, store_field};
use crate::async_fn::{block_has_defer, Bind, Body, PField};
use crate::fb::{tgt, Fb};
use crate::fx::{strip, Fx, Join, Key, Opnd, Slot};
use oxiscript_check::{Builtin, DefKind, LocalId, Res, Ty, TyKind};
use oxiscript_ir::{self as ir, BinOp as IrBin, CmpOp, Field, FieldRef, Op, Ovf, Terminator, Ty as It, TypeRef, ValueId};
use oxiscript_syntax::visit::{walk_expr, Visitor};
use oxiscript_syntax::{ArrowBody, ArrowFn, Block, Expr, ExprKind, SelectStmt};

/// A started awaitable host operation.
struct HostOp {
    cell: ValueId,
    hv: ValueId,
    op: ValueId,
    cancel_sym: String,
    take_sym: Option<String>,
    rty: Ty,
    #[allow(dead_code)]
    iface: usize,
    /// The IDL record of a typed error (G2): the `Err` is built from it, not from the bare status.
    err_rec: Option<(oxiscript_abi::idl::IdlRecord, Ty)>,
}

/// What a failed fail-fast check cancels before it leaves the scope body.
enum FailCancel {
    /// Release these awaited references (a task cell, the arms of a `select`).
    Release(Vec<ValueId>),
    Pend(ValueId, String),
    Many(Vec<FailCancel>),
    HostOp { cap: ValueId, op: ValueId, sym: String, cell: ValueId },
}

/// An open `scope(...)` / `tryScope(...)` body.
pub(crate) struct ScopeCx {
    pub obj: ValueId,
    pub ty: String,
    pub is_try: bool,
}

/// The inlined body of a scope literal: `return` leaves the body, not the function.
pub(crate) struct ArrowRet {
    pub join: Join,
    /// First lowering scope (index into `Fx::scopes`) the body owns; released on every way out.
    pub depth: usize,
    pub saved_ret: Ty,
}

/// Per-function state of the async lowering.
pub(crate) struct AsyncCx {
    pub frame: ValueId,
    pub frame_ty: String,
    pub sites: Vec<Site>,
    pub scopes: Vec<ScopeCx>,
    pub rets: Vec<ArrowRet>,
}

impl AsyncCx {
    pub fn new(frame: ValueId, frame_ty: String) -> AsyncCx {
        AsyncCx { frame, frame_ty, sites: Vec::new(), scopes: Vec::new(), rets: Vec::new() }
    }
}

/// Locals read or written by an AST fragment.
struct LocalRefs<'m> {
    mi: &'m oxiscript_check::ModuleInfo,
    out: Vec<LocalId>,
}

impl<'a, 'm> Visitor<'a> for LocalRefs<'m> {
    fn visit_expr(&mut self, e: &'a Expr) {
        if let ExprKind::Ident(_) | ExprKind::This = &e.kind {
            if let Some(Res::Local(l) | Res::This(l)) = self.mi.res.get(&e.id) {
                if !self.out.contains(l) {
                    self.out.push(*l);
                }
            }
        }
        walk_expr(self, e);
    }
}

impl<'l, 'c, 'a> Fx<'l, 'c, 'a> {
    pub fn collect_defer_cells(&mut self, body: &Block) {
        struct Finder<'m> {
            mi: &'m oxiscript_check::ModuleInfo,
            keys: Vec<Key>,
        }
        impl<'a, 'm> Visitor<'a> for Finder<'m> {
            fn visit_stmt(&mut self, s: &'a oxiscript_syntax::Stmt) {
                if let oxiscript_syntax::StmtKind::Defer(b) = &s.kind {
                    let mut r = LocalRefs { mi: self.mi, out: Vec::new() };
                    r.visit_block(b);
                    self.keys.extend(r.out.iter().map(|l| l.0));
                }
                oxiscript_syntax::visit::walk_stmt(self, s);
            }
        }
        let mut f = Finder { mi: &self.lw.ck.modules[self.m], keys: Vec::new() };
        f.visit_block(body);
        let keys = f.keys;
        self.defer_cells.extend(keys);
    }

    fn asy(&mut self) -> &mut AsyncCx {
        self.asy.as_mut().expect("async context")
    }

    // ------------------------------------------------------------------ returns

    /// `return` in an async body: the result goes into the frame and the poll reports "done"; inside the inlined
    /// body of a scope literal it leaves the body.
    pub fn async_return(&mut self, v: Option<ValueId>) {
        self.release_held();
        if self.asy().rets.last().is_some() {
            let depth = self.asy().rets.last().map_or(0, |r| r.depth);
            self.release_scopes_from(depth);
            let mut ar = self.asy().rets.pop().expect("scope return");
            self.jump_join(&mut ar.join, v);
            self.asy().rets.push(ar);
            return;
        }
        let (frame, frame_ty) = {
            let a = self.asy();
            (a.frame, a.frame_ty.clone())
        };
        if let Some(v) = v {
            let rty = self.ret_ty;
            if let Some(t) = self.repr(rty) {
                store_field(&mut self.fb, &frame_ty, "res", frame, v, &t, false);
            }
        }
        self.release_scopes_from(0);
        let done = kint(&mut self.fb, It::I32, -1);
        setf(&mut self.fb, &frame_ty, "state", frame, done, false);
        let one = kint(&mut self.fb, It::I32, 1);
        self.terminate(Terminator::Ret(vec![one]));
    }

    // ------------------------------------------------------------------ suspension points

    /// End the current block in a suspension point (the `park` block, which resumes at the re-check block `check`). In
    /// the reference arm of the S6 port differential this is today's marker `call @__park(site, awaited..., scopes...)`
    /// followed by `br check`; otherwise it is the `await` terminator carrying the same operands (spec 5.2).
    fn park_marker(&mut self, awaited: Vec<Awaited>, ops: Vec<ValueId>, check: ir::BlockId) {
        let (k, scope_objs, scope_tys): (i32, Vec<ValueId>, Vec<String>) = {
            let a = self.asy();
            (a.sites.len() as i32 + 1, a.scopes.iter().rev().map(|s| s.obj).collect(), a.scopes.iter().rev().map(|s| s.ty.clone()).collect())
        };
        let kv = kint(&mut self.fb, It::I32, i128::from(k));
        if self.lw.flags.async_split == crate::AsyncSplit::Lowering {
            let marker = self.lw.park_marker();
            let mut args = vec![kv];
            args.extend(ops);
            args.extend(scope_objs);
            self.fb.emit0(Op::Call { callee: marker, args });
            self.fb.term(Terminator::Br(tgt(check, &[])));
        } else {
            let mut next = ops.into_iter();
            let mut take = || next.next().expect("an operand for every awaited thing");
            let aw: Vec<ir::AwaitedOp> = awaited
                .iter()
                .map(|a| match a {
                    Awaited::Pend(ty) => ir::AwaitedOp::Pend { ty: ty.clone(), pending: take() },
                    Awaited::Task => ir::AwaitedOp::Task { cell: take() },
                    Awaited::HostOp(sym) => {
                        let cap = take();
                        ir::AwaitedOp::HostOp { cancel: sym.clone(), cap, op: take() }
                    }
                })
                .collect();
            self.fb.term(Terminator::Await { site: kv, awaited: aw, scopes: scope_tys.iter().cloned().zip(scope_objs).collect(), resume: tgt(check, &[]) });
        }
        self.asy().sites.push(Site { k, awaited, scope_tys });
    }

    /// Write the current task into `(wid, wgen)` of `obj` (type `ty`), and into the enclosing fail-fast scope.
    fn register_waker(&mut self, obj: Option<(ValueId, &str)>) {
        let cur_id = self.lw.sched("oxi_sched_cur_id");
        let cur_gen = self.lw.sched("oxi_sched_cur_gen");
        let id = self.fb.emit1(Op::Call { callee: cur_id, args: vec![] }, It::U32);
        let gen = self.fb.emit1(Op::Call { callee: cur_gen, args: vec![] }, It::U32);
        if let Some((o, ty)) = obj {
            setf(&mut self.fb, ty, "wid", o, id, false);
            setf(&mut self.fb, ty, "wgen", o, gen, false);
        }
        let try_sc = self.asy().scopes.iter().rev().find(|s| s.is_try).map(|s| (s.obj, s.ty.clone()));
        if let Some((so, sty)) = try_sc {
            setf(&mut self.fb, &sty, "wid", so, id, false);
            setf(&mut self.fb, &sty, "wgen", so, gen, false);
        }
    }

    /// At the top of every re-check inside a `tryScope` body: if a child failed, leave the body with
    /// `Err(first failure)` (the scope exit cancels the other children, AS-30). `cancel` is the awaited thing to
    /// cancel first (a child frame of this task).
    fn fail_fast_check(&mut self, cancel: FailCancel) {
        let (idx, nscopes) = {
            let a = self.asy();
            (a.scopes.iter().rposition(|s| s.is_try), a.scopes.len())
        };
        let Some(idx) = idx else { return };
        if idx + 1 != nscopes {
            self.lw.unsupported("an `await` in a scope nested inside the body of a `tryScope`", None);
            return;
        }
        let (obj, sty) = {
            let s = &self.asy().scopes[idx];
            (s.obj, s.ty.clone())
        };
        let failed = getf(&mut self.fb, &sty, "failed", obj, It::Bool);
        let fail = self.new_block("failfast");
        let cont = self.new_block("cont");
        self.fb.term(Terminator::BrIf { cond: failed, then: tgt(fail, &[]), els: tgt(cont, &[]) });
        self.start_block(fail);
        self.apply_fail_cancel(cancel);
        let rty = self.ret_ty;
        let (ru, rargs) = match self.kind(rty) {
            TyKind::Adt(d, a) if self.def_kind(d) == DefKind::Union => (d, a.to_vec()),
            TyKind::Variants(d, a, _) => (d, a.to_vec()),
            _ => {
                self.lw.unsupported("a `tryScope` body that does not return a `Result`", None);
                return;
            }
        };
        let run = self.lw.union_name(ru, &rargs);
        let rerr = self.lw.variant_name(&run, 1);
        let ety = self.lw.variant_field_ir(&run, &rerr, "error").unwrap_or(It::I32);
        let ev = load_field(&mut self.fb, &sty, "err", obj, &ety);
        if ety.is_managed() {
            self.retain(ev);
        }
        let out = self.fb.emit1(Op::Alloc(TypeRef { ty: run.clone(), variant: Some(rerr.clone()) }), It::Ref(run.clone()));
        self.fb.emit0(Op::SetField { field: FieldRef { ty: run, variant: Some(rerr), field: "error".into() }, obj: out, val: ev, init: true });
        self.emit_return(Some(out));
        self.start_block(cont);
    }

    fn apply_fail_cancel(&mut self, cancel: FailCancel) {
        match cancel {
            FailCancel::Many(v) => {
                for c in v {
                    self.apply_fail_cancel(c);
                }
            }
            FailCancel::Release(vs) => {
                for v in vs {
                    self.release(v);
                }
            }
            FailCancel::Pend(p, pty) => {
                let cc = getf(&mut self.fb, &pty, "cancel", p, fn_ty(vec![], vec![]));
                self.fb.emit0(Op::CallClosure { callee: cc, args: vec![] });
                self.release(p);
            }
            FailCancel::HostOp { cap, op, sym, cell } => {
                self.fb.emit1(Op::Call { callee: sym, args: vec![cap, op] }, It::I32);
                self.release(cell);
            }
        }
    }

    pub fn await_expr(&mut self, e: &Expr, inner: &Expr) -> Opnd {
        if self.asy.is_none() {
            self.unsupported("`await` outside an async function", e.span);
            return Opnd::void();
        }
        let inner = strip(inner);
        if let ExprKind::Call { args, .. } = &inner.kind {
            if let Some(b @ (Builtin::Scope | Builtin::TryScope)) = self.builtin_of(inner.id) {
                return self.scope_await(e, b, args);
            }
        }
        if let ExprKind::Call { callee, args, .. } = &inner.kind {
            if let Some(Res::HostFn { host, index }) = self.res_of(strip(callee).id) {
                let ity = self.ty_of(inner.id);
                if self.lw.ck.async_result(ity).is_some() {
                    return self.host_await(e, inner, host, index, args);
                }
            }
        }
        let ity = self.ty_of(inner.id);
        let TyKind::Adt(d, targs) = self.kind(ity) else {
            self.unsupported("`await` of this value", e.span);
            return Opnd::void();
        };
        let Some(r) = targs.first().copied() else {
            self.unsupported("`await` of this value", e.span);
            return Opnd::void();
        };
        let lang = self.lw.ck.async_lang;
        let o = self.expr(inner);
        let Some(v) = self.own_of(o) else { return Opnd::void() };
        if Some(d) == lang.pending {
            let pty = self.lw.pend_type(r);
            self.await_pend(v, &pty, r)
        } else if Some(d) == lang.task {
            let tty = self.lw.task_type(r);
            self.await_task(v, &tty, r)
        } else {
            self.unsupported("`await` of this value", e.span);
            Opnd::void()
        }
    }

    /// `await p` for a `Pending` (an owned reference `pend`): poll it in this poll (AS-43: it may finish without
    /// suspending), park while it is not done. The `poll` closure of a `Pending` bounds the stack of a long chain of
    /// awaits itself (see `async_wrappers`): it may hand the callee to a scheduler task and report "not done".
    fn await_pend(&mut self, pend: ValueId, pty: &str, r: Ty) -> Opnd {
        let rr = self.repr(r);
        let check = self.new_block("check");
        let poll = self.new_block("poll");
        let park = self.new_block("park");
        let ready = self.new_block("ready");
        self.fb.term(Terminator::Br(tgt(check, &[])));
        self.start_block(check);
        self.fail_fast_check(FailCancel::Pend(pend, pty.to_string()));
        self.fb.term(Terminator::Br(tgt(poll, &[])));
        self.start_block(poll);
        let pc = getf(&mut self.fb, pty, "poll", pend, fn_ty(vec![], vec![It::I32]));
        let d = self.fb.emit1(Op::CallClosure { callee: pc, args: vec![] }, It::I32);
        let z = kint(&mut self.fb, It::I32, 0);
        let done = self.fb.emit1(Op::Cmp { op: CmpOp::Ne, a: d, b: z }, It::Bool);
        self.fb.term(Terminator::BrIf { cond: done, then: tgt(ready, &[]), els: tgt(park, &[]) });
        self.start_block(park);
        self.register_waker(None);
        self.park_marker(vec![Awaited::Pend(pty.to_string())], vec![pend], check);
        self.start_block(ready);
        let tk = getf(&mut self.fb, pty, "take", pend, fn_ty(vec![], rr.iter().cloned().collect()));
        let res = match &rr {
            Some(t) => Opnd::owned(self.fb.emit1(Op::CallClosure { callee: tk, args: vec![] }, t.clone())),
            None => {
                self.fb.emit0(Op::CallClosure { callee: tk, args: vec![] });
                Opnd::void()
            }
        };
        self.release(pend);
        res
    }

    /// `await t` for a `Task` (an owned reference to its result cell).
    fn await_task(&mut self, tc: ValueId, tty: &str, r: Ty) -> Opnd {
        let rr = self.repr(r);
        let check = self.new_block("check");
        let park = self.new_block("park");
        let ready = self.new_block("ready");
        self.fb.term(Terminator::Br(tgt(check, &[])));
        self.start_block(check);
        self.fail_fast_check(FailCancel::Release(vec![tc]));
        let d = getf(&mut self.fb, tty, "done", tc, It::Bool);
        self.fb.term(Terminator::BrIf { cond: d, then: tgt(ready, &[]), els: tgt(park, &[]) });
        self.start_block(park);
        self.register_waker(Some((tc, tty)));
        self.park_marker(vec![Awaited::Task], vec![tc], check);
        self.start_block(ready);
        let res = match &rr {
            Some(t) => {
                let v = load_field(&mut self.fb, tty, "val", tc, t);
                if t.is_managed() {
                    self.retain(v);
                }
                Opnd::owned(v)
            }
            None => Opnd::void(),
        };
        self.release(tc);
        res
    }

    // ------------------------------------------------------------------ scopes

    /// `await scope(async (s: Scope): R => { ... })` and `await tryScope(...)`: the body is inlined (A-12).
    fn scope_await(&mut self, e: &Expr, b: Builtin, args: &[Expr]) -> Opnd {
        let Some(arg) = args.first() else { return Opnd::void() };
        let ExprKind::Arrow(a) = &strip(arg).kind else {
            self.unsupported("`scope` / `tryScope` with a body that is not an `async` arrow literal", e.span);
            return Opnd::void();
        };
        let rty = self.ty_of(e.id);
        let rr = self.repr(rty);
        let Some(p0) = a.params.first() else { return Opnd::void() };
        let Some(&l) = self.mi().binding_local.get(&p0.name.id) else {
            self.unsupported("this scope parameter", e.span);
            return Opnd::void();
        };
        let lty = self.cty(self.local_info(l).ty);
        let is_try = b == Builtin::TryScope;
        let err = match (is_try, self.kind(lty)) {
            (true, TyKind::Adt(_, targs)) => targs.first().copied(),
            _ => None,
        };
        let sty = self.lw.scope_type(err);
        let arr = self.fb.emit1(Op::ArrayEmpty, It::Array(Box::new(It::U64)));
        let obj = alloc_obj(&mut self.fb, &sty);
        setf(&mut self.fb, &sty, "children", obj, arr, true);
        // one reference for the parameter `s`, one for the scope exit
        self.retain(obj);
        let depth = self.scopes.len();
        self.push_scope();
        self.declare_local(l, Some(obj));
        let join = self.new_join(rr.clone(), Vec::new());
        let saved_ret = std::mem::replace(&mut self.ret_ty, rty);
        {
            let asy = self.asy();
            asy.scopes.push(ScopeCx { obj, ty: sty.clone(), is_try });
            asy.rets.push(ArrowRet { join, depth, saved_ret });
        }
        match &a.body {
            ArrowBody::Block(blk) => self.block_stmts(blk),
            ArrowBody::Expr(x) => {
                let o = self.expr(x);
                if rr.is_some() {
                    let v = self.own_of(o);
                    self.emit_return(v);
                } else {
                    self.drop_o(o);
                }
            }
        }
        if !self.dead {
            self.emit_return(None);
        }
        let ar = {
            let asy = self.asy();
            asy.scopes.pop();
            asy.rets.pop().expect("scope return")
        };
        self.ret_ty = ar.saved_ret;
        // every path already released the body's scopes: pop the lowering scope without a second release
        self.dead = true;
        self.pop_scope();
        let join = ar.join;
        let res = self.enter_join(&join);
        // scope exit: cancel the children that are not finished, last spawned first (AS-28, AS-52)
        let children = getf(&mut self.fb, &sty, "children", obj, It::Array(Box::new(It::U64)));
        let f = self.lw.cancel_children_fn();
        self.fb.emit0(Op::Call { callee: f, args: vec![children] });
        self.release(obj);
        match res {
            Some(v) => Opnd::owned(v),
            None => Opnd::void(),
        }
    }

    /// `s.spawn(p)`, `t.cancel()`.
    pub fn async_member_call(&mut self, e: &Expr, b: Builtin, c: &Expr, args: &[Expr]) -> Opnd {
        if self.asy.is_none() {
            self.unsupported("`spawn` / `cancel` outside an async function", e.span);
            return Opnd::void();
        }
        let ExprKind::Member { obj, .. } = &strip(c).kind else { return Opnd::void() };
        let lang = self.lw.ck.async_lang;
        match b {
            Builtin::TaskCancel => {
                let oty = self.ty_of(strip(obj).id);
                let r = match self.kind(oty) {
                    TyKind::Adt(d, a) if Some(d) == lang.task => a.first().copied(),
                    _ => None,
                };
                let Some(r) = r else { return Opnd::void() };
                let tty = self.lw.task_type(r);
                let t = self.expr(obj);
                let Some(tv) = t.v else { return Opnd::void() };
                let id = getf(&mut self.fb, &tty, "tid", tv, It::U32);
                let gen = getf(&mut self.fb, &tty, "tgen", tv, It::U32);
                let cancel = self.lw.sched("oxi_sched_cancel");
                self.fb.emit0(Op::Call { callee: cancel, args: vec![id, gen] });
                self.drop_o(t);
                Opnd::void()
            }
            Builtin::ScopeSpawn | Builtin::TryScopeSpawn => {
                let Some(arg) = args.first() else { return Opnd::void() };
                let aty = self.ty_of(arg.id);
                let r = match self.kind(aty) {
                    TyKind::Adt(d, a) if Some(d) == lang.pending => a.first().copied(),
                    _ => None,
                };
                let Some(r) = r else { return Opnd::void() };
                let sty = self.ty_of(strip(obj).id);
                let err = match (b, self.kind(sty)) {
                    (Builtin::TryScopeSpawn, TyKind::Adt(_, targs)) => targs.first().copied(),
                    _ => None,
                };
                let (pf, cf, env, cenv) = self.lw.spawn_thunks(r, err);
                let task_ty = self.lw.task_type(r);
                let scope_ty = self.lw.scope_type(err);
                let sc = self.expr(obj);
                self.hold(sc);
                let Some(scv) = sc.v else { return Opnd::void() };
                let p = self.expr(arg);
                let Some(pend) = self.own_of(p) else { return Opnd::void() };
                let tc = alloc_obj(&mut self.fb, &task_ty);
                self.retain(pend);
                self.retain(tc);
                self.retain(scv);
                let pollc = self.fb.emit1(Op::ClosureNew { env, func: pf, captures: vec![pend, tc, scv] }, fn_ty(vec![], vec![It::I32]));
                let cancelc = self.fb.emit1(Op::ClosureNew { env: cenv, func: cf, captures: vec![pend] }, fn_ty(vec![], vec![]));
                let spawn = self.lw.sched("oxi_sched_spawn");
                let packed = self.fb.emit1(Op::Call { callee: spawn, args: vec![pollc, cancelc] }, It::U64);
                let id = self.fb.emit1(Op::Conv { ovf: Ovf::Wrap, a: packed }, It::U32);
                let sh = kint(&mut self.fb, It::U64, 32);
                let hi = self.fb.emit1(Op::Bin { op: IrBin::Shr, ovf: Ovf::Trap, a: packed, b: sh }, It::U64);
                let gen = self.fb.emit1(Op::Conv { ovf: Ovf::Wrap, a: hi }, It::U32);
                setf(&mut self.fb, &task_ty, "tid", tc, id, false);
                setf(&mut self.fb, &task_ty, "tgen", tc, gen, false);
                let children = getf(&mut self.fb, &scope_ty, "children", scv, It::Array(Box::new(It::U64)));
                self.fb.emit0(Op::ArrayPush { arr: children, val: packed });
                self.unhold(sc);
                self.drop_o(sc);
                Opnd::owned(tc)
            }
            _ => Opnd::void(),
        }
    }

    // ------------------------------------------------------------------ defer

    /// `defer { ... }`: the body runs when the enclosing block is left, on every way out of it (fall through,
    /// `return`, `?`, `break`, `continue`), last registered first (interleaved with the release of the block's
    /// locals, in reverse declaration order). In an async function the closure is also put on the frame's
    /// `defers` stack, which is what the cancel function runs when the task is cancelled while parked; leaving the
    /// block pops it again (the closure on top is always the one of the innermost open `defer`).
    pub fn defer_stmt(&mut self, body: &Block) {
        if self.dead {
            return;
        }
        let closure = self.defer_closure(body);
        let key = self.tmp_key();
        if let Some(a) = self.asy.as_ref() {
            let (frame, frame_ty) = (a.frame, a.frame_ty.clone());
            let cl = fn_ty(vec![], vec![]);
            let arr = load_field(&mut self.fb, &frame_ty, "defers", frame, &It::Array(Box::new(cl)));
            self.fb.emit0(Op::ArrayPush { arr, val: closure });
            if let Some(s) = self.scopes.last_mut() {
                s.push(key);
            }
        } else {
            self.declare(key, Slot::Ssa { v: closure, owned: true });
        }
        self.defer_keys.insert(key);
    }

    /// Run the `defer` registered under `key` (the scope that owns it is being left).
    pub fn run_defer(&mut self, key: Key) {
        let cl = if let Some(a) = self.asy.as_ref() {
            let (frame, frame_ty) = (a.frame, a.frame_ty.clone());
            let cty = fn_ty(vec![], vec![]);
            let arr = load_field(&mut self.fb, &frame_ty, "defers", frame, &It::Array(Box::new(cty.clone())));
            self.fb.emit1(Op::ArrayPop { arr }, cty)
        } else {
            match self.env.get(&key) {
                Some(Slot::Ssa { v, .. }) => *v,
                _ => return,
            }
        };
        self.fb.emit0(Op::CallClosure { callee: cl, args: vec![] });
        if self.asy.is_some() {
            self.fb.emit0(Op::Release { val: cl });
        } else {
            self.release(cl);
        }
    }

    fn defer_closure(&mut self, body: &Block) -> ValueId {
        let mut refs = LocalRefs { mi: &self.lw.ck.modules[self.m], out: Vec::new() };
        refs.visit_block(body);
        let caps: Vec<LocalId> = refs.out.into_iter().filter(|l| self.env.contains_key(&l.0)).collect();
        let mut fields: Vec<Field> = Vec::new();
        let mut vals: Vec<ValueId> = Vec::new();
        let mut cap_slots: Vec<(Key, Option<String>)> = Vec::new();
        for l in &caps {
            let key = l.0;
            let name = format!("c{}", fields.len());
            match self.env.get(&key).cloned() {
                Some(Slot::Cell { cell, ty, .. }) => {
                    self.retain(cell);
                    fields.push(Field { name, ty: It::Ref(ty.clone()) });
                    vals.push(cell);
                    cap_slots.push((key, Some(ty)));
                }
                Some(Slot::Cap { env, env_ty, field, cell: Some(cty) }) => {
                    let fty0 = self.env_field_ty(&env_ty, &field);
                    let cv = self.fb.emit1(Op::GetField { field: FieldRef { ty: env_ty, variant: None, field }, obj: env }, fty0);
                    self.retain(cv);
                    fields.push(Field { name, ty: It::Ref(cty.clone()) });
                    vals.push(cv);
                    cap_slots.push((key, Some(cty)));
                }
                Some(_) => {
                    let o = self.read_key(key, true);
                    let Some(v) = o.v else { continue };
                    fields.push(Field { name, ty: self.fb.ty(v).clone() });
                    vals.push(v);
                    cap_slots.push((key, None));
                }
                None => {}
            }
        }
        let env_ty = self.lw.closure_env_type(fields);
        let id = self.lw.next_id();
        let sym = format!("defer.{id}");
        self.lw.sym_origin.insert(sym.clone(), (self.fb.f.name.clone(), "a deferred block"));
        let (m, subst) = (self.m, self.subst.clone());
        let func = {
            let lw: &mut crate::ctx::Lw = &mut *self.lw;
            let mut cx = Fx::new(lw, &sym, m, subst);
            cx.kind = crate::fx::FnKind::Closure;
            cx.ret_ty = oxiscript_check::ty::VOID;
            let envp = cx.fb.param("env", It::Ref(env_ty.clone()), false);
            for (i, (key, cty)) in cap_slots.iter().enumerate() {
                cx.env.insert(*key, Slot::Cap { env: envp, env_ty: env_ty.clone(), field: format!("c{i}"), cell: cty.clone() });
            }
            cx.scan_assigned_body(|sc| sc.visit_block(body));
            cx.block_stmts(body);
            if !cx.dead {
                cx.emit_return(None);
            }
            cx.finish()
        };
        self.lw.out.funcs.push(func);
        self.fb.emit1(Op::ClosureNew { env: env_ty, func: sym, captures: vals }, fn_ty(vec![], vec![]))
    }

    // ------------------------------------------------------------------ select

    /// `select { case v = await e: ...; }`: start every awaitable, run the arm of the first one that is done.
    pub fn select_stmt(&mut self, sel: &SelectStmt) {
        if self.asy.is_none() {
            self.unsupported("`select` outside an async function", sel.arms.first().map_or(oxiscript_syntax::Span::DUMMY, |a| a.span));
            return;
        }
        struct Arm {
            v: ValueId,
            pty: String,
            is_task: bool,
            tty: String,
            r: Ty,
            host: Option<HostOp>,
        }
        let lang = self.lw.ck.async_lang;
        let mut arms: Vec<Arm> = Vec::new();
        for a in &sel.arms {
            // an awaitable host operation: `case v = await timer.sleep_async(20):`
            if let ExprKind::Call { callee, args, .. } = &strip(&a.awaited).kind {
                if let Some(Res::HostFn { host, index }) = self.res_of(strip(callee).id) {
                    let Some(h) = self.host_begin(&a.awaited, &a.awaited, host, index, args) else { return };
                    let at = self.ty_of(a.awaited.id);
                    let r = self.lw.ck.async_result(at).unwrap_or(oxiscript_check::ty::VOID);
                    arms.push(Arm { v: h.cell, pty: String::new(), is_task: false, tty: String::new(), r, host: Some(h) });
                    continue;
                }
            }
            let aty = self.ty_of(a.awaited.id);
            let TyKind::Adt(d, targs) = self.kind(aty) else {
                self.unsupported("`select` of this value", a.span);
                return;
            };
            let Some(r) = targs.first().copied() else { return };
            let is_task = Some(d) == lang.task;
            let o = self.expr(&a.awaited);
            let Some(v) = self.own_of(o) else { return };
            let (pty, tty) = (self.lw.pend_type(r), self.lw.task_type(r));
            arms.push(Arm { v, pty, is_task, tty, r, host: None });
        }
        let n = arms.len();
        let check = self.new_block("check");
        let park = self.new_block("park");
        let wins: Vec<_> = (0..n).map(|_| self.new_block("win")).collect();
        self.fb.term(Terminator::Br(tgt(check, &[])));
        self.start_block(check);
        let fc: Vec<FailCancel> = arms
            .iter()
            .map(|a| match &a.host {
                Some(h) => FailCancel::HostOp { cap: h.hv, op: h.op, sym: h.cancel_sym.clone(), cell: h.cell },
                None => FailCancel::Release(vec![a.v]),
            })
            .collect();
        self.fail_fast_check(FailCancel::Many(fc));
        for (i, arm) in arms.iter().enumerate() {
            let done = if arm.host.is_some() {
                getf(&mut self.fb, "OpCell", "done", arm.v, It::Bool)
            } else if arm.is_task {
                getf(&mut self.fb, &arm.tty, "done", arm.v, It::Bool)
            } else {
                let pc = getf(&mut self.fb, &arm.pty, "poll", arm.v, fn_ty(vec![], vec![It::I32]));
                let d = self.fb.emit1(Op::CallClosure { callee: pc, args: vec![] }, It::I32);
                let z = kint(&mut self.fb, It::I32, 0);
                self.fb.emit1(Op::Cmp { op: CmpOp::Ne, a: d, b: z }, It::Bool)
            };
            let next = if i + 1 == n { park } else { self.new_block("next") };
            self.fb.term(Terminator::BrIf { cond: done, then: tgt(wins[i], &[]), els: tgt(next, &[]) });
            if i + 1 < n {
                self.start_block(next);
            }
        }
        self.start_block(park);
        self.register_waker(None);
        // every task arm parks on its own cell
        let cur_id = self.lw.sched("oxi_sched_cur_id");
        let cur_gen = self.lw.sched("oxi_sched_cur_gen");
        let id = self.fb.emit1(Op::Call { callee: cur_id, args: vec![] }, It::U32);
        let gen = self.fb.emit1(Op::Call { callee: cur_gen, args: vec![] }, It::U32);
        for arm in arms.iter().filter(|a| a.is_task || a.host.is_some()) {
            let ty = if arm.host.is_some() { "OpCell" } else { arm.tty.as_str() };
            setf(&mut self.fb, ty, "wid", arm.v, id, false);
            setf(&mut self.fb, ty, "wgen", arm.v, gen, false);
        }
        let awaited: Vec<Awaited> = arms
            .iter()
            .map(|a| match &a.host {
                Some(h) => Awaited::HostOp(h.cancel_sym.clone()),
                None if a.is_task => Awaited::Task,
                None => Awaited::Pend(a.pty.clone()),
            })
            .collect();
        let mut marker_ops: Vec<ValueId> = Vec::new();
        for a in &arms {
            match &a.host {
                Some(h) => marker_ops.extend([h.hv, h.op]),
                None => marker_ops.push(a.v),
            }
        }
        self.park_marker(awaited, marker_ops, check);
        // the arms
        let assigned: Vec<Key> = {
            let arms_ast = &sel.arms;
            self.assigned_in(|sc| {
                for a in arms_ast {
                    for s in &a.body {
                        sc.visit_stmt(s);
                    }
                }
            })
        };
        let mut join = self.new_join(None, assigned);
        for (i, a) in sel.arms.iter().enumerate() {
            self.start_block(wins[i]);
            let arm = &arms[i];
            // take the winner's result
            let rr = self.repr(arm.r);
            let val: Option<ValueId> = if let Some(h) = &arm.host {
                self.host_finish(h)
            } else if arm.is_task {
                rr.as_ref().map(|t| {
                    let v = load_field(&mut self.fb, &arm.tty, "val", arm.v, t);
                    if t.is_managed() {
                        self.fb.emit0(Op::Retain { val: v });
                    }
                    v
                })
            } else {
                let tk = getf(&mut self.fb, &arm.pty, "take", arm.v, fn_ty(vec![], rr.iter().cloned().collect()));
                match &rr {
                    Some(t) => Some(self.fb.emit1(Op::CallClosure { callee: tk, args: vec![] }, t.clone())),
                    None => {
                        self.fb.emit0(Op::CallClosure { callee: tk, args: vec![] });
                        None
                    }
                }
            };
            // the losers are cancelled (AS-32), every awaitable is released
            for (j, other) in arms.iter().enumerate() {
                if j == i {
                    continue;
                }
                if let Some(h) = &other.host {
                    self.fb.emit1(Op::Call { callee: h.cancel_sym.clone(), args: vec![h.hv, h.op] }, It::I32);
                } else if !other.is_task {
                    let cc = getf(&mut self.fb, &other.pty, "cancel", other.v, fn_ty(vec![], vec![]));
                    self.fb.emit0(Op::CallClosure { callee: cc, args: vec![] });
                } else {
                    let tid = getf(&mut self.fb, &other.tty, "tid", other.v, It::U32);
                    let tgen = getf(&mut self.fb, &other.tty, "tgen", other.v, It::U32);
                    let cancel = self.lw.sched("oxi_sched_cancel");
                    self.fb.emit0(Op::Call { callee: cancel, args: vec![tid, tgen] });
                }
            }
            for other in &arms {
                self.release(other.v);
            }
            self.push_scope();
            if let (oxiscript_syntax::PatternKind::Ident(id), Some(v)) = (&a.binding.kind, val) {
                if let Some(&l) = self.mi().binding_local.get(&id.id) {
                    self.declare_local(l, Some(v));
                } else if self.is_mg(v) {
                    self.release(v);
                }
            } else if let Some(v) = val {
                if self.is_mg(v) {
                    self.release(v);
                }
            }
            for s in &a.body {
                self.stmt(s);
            }
            self.pop_scope();
            self.jump_join(&mut join, None);
        }
        self.enter_join(&join);
    }


    // ------------------------------------------------------------------ awaitable host operations

    /// Start the awaitable host operation `cap.name_async(args)` (spec AS-21..AS-23, AS-44): allocate the `OpCell`,
    /// pass a closure over it as the completion callback to `name_begin`. A begin that fails completes the cell
    /// at once with its status (the `Err` is then produced like any other completion).
    fn host_begin(&mut self, e: &Expr, call: &Expr, host: oxiscript_check::DefId, index: u32, args: &[Expr]) -> Option<HostOp> {
        let ExprKind::Call { callee, .. } = &call.kind else { return None };
        let ExprKind::Member { obj, .. } = &strip(callee).kind else { return None };
        let hs = self.lw.ck.hosts[&host].clone();
        let (_, fty) = hs.fns[index as usize].clone();
        // The checker records every `async fn` member of the IDL with its ABI start / pull functions.
        let Some(ha) = hs.asyncs.iter().find(|a| a.index == index).cloned() else {
            self.unsupported("an awaitable host member without an `async fn` entry in its interface", e.span);
            return None;
        };
        let Some(iface) = self.lw.find_interface(&hs.module, hs.version) else {
            self.lw.err("OXS-E0400", format!("host interface `{}` @{} is not granted", hs.module, hs.version), Some(e.span));
            return None;
        };
        let (begin, cancel, take) = {
            let itf = &self.lw.interfaces[iface];
            (itf.find_fn(&ha.begin).cloned(), itf.find_fn("op_cancel").cloned(), ha.take.as_deref().and_then(|t| itf.find_fn(t)).cloned())
        };
        let (Some(begin), Some(cancel)) = (begin, cancel) else {
            self.unsupported("a host interface without the start function / `op_cancel` of this awaitable member", e.span);
            return None;
        };
        let TyKind::Fn(ptys, _) = self.kind(fty) else { return None };
        let ptys: Vec<Ty> = ptys.to_vec();
        let rty = self.ty_of(call.id);
        let rty = self.lw.ck.async_result(rty).unwrap_or(rty);
        let handle = self.expr(obj);
        let hv = handle.v?;
        let ops = self.eval_args(call, None, args, &ptys, &[]);
        let od = self.lw.ensure_op_cell();
        let cell = alloc_obj(&mut self.fb, "OpCell");
        self.retain(cell);
        let cb = self.fb.emit1(Op::ClosureNew { env: "DoneEnv".into(), func: od, captures: vec![cell] }, fn_ty(vec![It::I32, It::I32, It::I32], vec![]));
        let mut argv = vec![hv];
        argv.extend(ops.iter().filter_map(|o| o.v));
        argv.push(cb);
        let bsym = self.lw.host_import(iface, &begin);
        let vs = self.fb.emit(Op::Call { callee: bsym, args: argv }, &[It::I32, It::I32]);
        let (bs, op0) = (vs[0], vs[1]);
        self.finish_args(&ops);
        let cancel_sym = self.lw.host_import(iface, &cancel);
        let take_sym = take.map(|t| self.lw.host_import(iface, &t));
        let armed = self.new_block("armed");
        let opv = self.fb.block_param(armed, "op", It::I32);
        let begerr = self.new_block("begerr");
        let okb = self.new_block("begok");
        let zero = kint(&mut self.fb, It::I32, 0);
        let ok = self.fb.emit1(Op::Cmp { op: CmpOp::Eq, a: bs, b: zero }, It::Bool);
        self.fb.term(Terminator::BrIf { cond: ok, then: tgt(okb, &[]), els: tgt(begerr, &[]) });
        self.start_block(okb);
        self.fb.term(Terminator::Br(tgt(armed, &[op0])));
        self.start_block(begerr);
        // the host consumed the closure anyway (it releases it at its next quiescent point); the cell is completed here
        setf(&mut self.fb, "OpCell", "status", cell, bs, false);
        let t = kbool(&mut self.fb, true);
        setf(&mut self.fb, "OpCell", "done", cell, t, false);
        let none = kint(&mut self.fb, It::I32, -1);
        self.fb.term(Terminator::Br(tgt(armed, &[none])));
        self.start_block(armed);
        let err_rec = match &ha.error {
            Some(rn) => {
                let rec = self.lw.interfaces[iface].records.iter().find(|r| r.name == *rn).cloned();
                let ety = match self.kind(rty) {
                    TyKind::Adt(_, a) => a.get(1).copied(),
                    _ => None,
                };
                rec.zip(ety)
            }
            None => None,
        };
        Some(HostOp { cell, hv, op: opv, cancel_sym, take_sym, rty, iface, err_rec })
    }

    /// The `Result<T, i32>` of a completed host operation (owned). `T` arrives in `value`; a `str` / `bytes` result is
    /// pulled with `name_take` (out-buffer protocol).
    fn host_finish(&mut self, h: &HostOp) -> Option<ValueId> {
        let r = self.host_finish_inner(h);
        // a completed operation is released exactly once, after its result was read: the host keeps a finished
        // result (and the table slot) until `op_cancel`, so without this a table of `MAX_ASYNC_OPS` entries fills up.
        // A begin that failed has no operation (`op == -1`).
        let none = kint(&mut self.fb, It::I32, -1);
        let live = self.fb.emit1(Op::Cmp { op: CmpOp::Ne, a: h.op, b: none }, It::Bool);
        let rel = self.new_block("oprel");
        let after = self.new_block("opdone");
        self.fb.term(Terminator::BrIf { cond: live, then: tgt(rel, &[]), els: tgt(after, &[]) });
        self.start_block(rel);
        self.fb.emit1(Op::Call { callee: h.cancel_sym.clone(), args: vec![h.hv, h.op] }, It::I32);
        self.fb.term(Terminator::Br(tgt(after, &[])));
        self.start_block(after);
        r
    }

    fn host_finish_inner(&mut self, h: &HostOp) -> Option<ValueId> {
        let rty = h.rty;
        let st = getf(&mut self.fb, "OpCell", "status", h.cell, It::I32);
        let val = getf(&mut self.fb, "OpCell", "value", h.cell, It::I32);
        let uargs = match self.kind(rty) {
            TyKind::Adt(_, a) => a.to_vec(),
            _ => {
                self.unsupported("an awaitable host member whose result is not a `Result`", oxiscript_syntax::Span::DUMMY);
                return None;
            }
        };
        let tty = uargs.first().copied().unwrap_or(oxiscript_check::ty::VOID);
        let tir = self.repr(tty);
        let errc = h.err_rec.as_ref().map(|(rec, ty)| crate::errrec::ErrCtx { rec: rec.clone(), ty: *ty, iface: h.iface, hv: h.hv, val });
        Some(match (&tir, &h.take_sym) {
            (None, _) => self.build_result_with(rty, st, None, errc.as_ref()),
            (Some(It::Str | It::Array(_)), Some(tsym)) => {
                let is_str = matches!(tir, Some(It::Str));
                let zero = kint(&mut self.fb, It::I32, 0);
                let isok = self.fb.emit1(Op::Cmp { op: CmpOp::Eq, a: st, b: zero }, It::Bool);
                let tb = self.new_block("take");
                let eb = self.new_block("terr");
                let tres = self.repr(rty).unwrap_or(It::I32);
                let mut tj = self.new_join(Some(tres), Vec::new());
                self.fb.term(Terminator::BrIf { cond: isok, then: tgt(tb, &[]), els: tgt(eb, &[]) });
                self.start_block(tb);
                let o = self.out_buffer_call(tsym.clone(), vec![h.hv, h.op], rty, is_str);
                let ov = self.own_of(o);
                self.jump_join(&mut tj, ov);
                self.start_block(eb);
                let er = self.build_err_with(rty, st, errc.as_ref());
                self.jump_join(&mut tj, Some(er));
                self.enter_join(&tj).expect("take result")
            }
            (Some(t), _) => {
                let v = match t {
                    It::Bool => {
                        let z = kint(&mut self.fb, It::I32, 0);
                        self.fb.emit1(Op::Cmp { op: CmpOp::Ne, a: val, b: z }, It::Bool)
                    }
                    It::I32 => val,
                    other => self.fb.emit1(Op::Conv { ovf: Ovf::Wrap, a: val }, other.clone()),
                };
                self.build_result_with(rty, st, Some(v), errc.as_ref())
            }
        })
    }

    /// `await cap.name_async(args)`.
    fn host_await(&mut self, e: &Expr, call: &Expr, host: oxiscript_check::DefId, index: u32, args: &[Expr]) -> Opnd {
        let Some(h) = self.host_begin(e, call, host, index, args) else { return Opnd::void() };
        let check = self.new_block("check");
        let park = self.new_block("park");
        let ready = self.new_block("ready");
        self.fb.term(Terminator::Br(tgt(check, &[])));
        self.start_block(check);
        self.fail_fast_check(FailCancel::HostOp { cap: h.hv, op: h.op, sym: h.cancel_sym.clone(), cell: h.cell });
        let d = getf(&mut self.fb, "OpCell", "done", h.cell, It::Bool);
        self.fb.term(Terminator::BrIf { cond: d, then: tgt(ready, &[]), els: tgt(park, &[]) });
        self.start_block(park);
        self.register_waker(Some((h.cell, "OpCell")));
        self.park_marker(vec![Awaited::HostOp(h.cancel_sym.clone())], vec![h.hv, h.op], check);
        self.start_block(ready);
        let r = self.host_finish(&h);
        self.release(h.cell);
        match r {
            Some(v) => Opnd::owned(v),
            None => Opnd::void(),
        }
    }

    /// `Err(status)` of a `Result<_, i32>`, or `Err(record)` when `errc` is given (G2).
    fn build_err_with(&mut self, rty: Ty, status: ValueId, errc: Option<&crate::errrec::ErrCtx>) -> ValueId {
        let (u, uargs) = match self.kind(rty) {
            TyKind::Adt(d, a) => (d, a.to_vec()),
            _ => return status,
        };
        let un = self.lw.union_name(u, &uargs);
        let er_n = self.lw.variant_name(&un, 1);
        let ev = match errc {
            Some(c) => self.error_record(c, status),
            None => status,
        };
        let er = self.fb.emit1(Op::Alloc(TypeRef { ty: un.clone(), variant: Some(er_n.clone()) }), It::Ref(un.clone()));
        self.fb.emit0(Op::SetField { field: FieldRef { ty: un, variant: Some(er_n), field: "error".into() }, obj: er, val: ev, init: true });
        er
    }

    // ------------------------------------------------------------------ async arrows

    /// `async (p: P): R => ...` as a value: a closure that, when called, makes a `Pending<R>` whose frame holds the
    /// captured variables and the arguments.
    pub fn async_arrow(&mut self, e: &Expr, a: &ArrowFn) -> Opnd {
        let fty = self.ty_of(e.id);
        let (TyKind::Fn(ptys, prty), Some(irfn)) = (self.kind(fty), self.lw.repr(fty)) else {
            self.unsupported("this closure type", e.span);
            return Opnd::void();
        };
        let Some(r_lang) = self.lw.ck.async_result(prty) else {
            self.unsupported("an async arrow whose result is not a `Pending`", e.span);
            return Opnd::void();
        };
        let ptys: Vec<Ty> = ptys.to_vec();
        let (fields, vals, cap_slots) = self.arrow_captures(e);
        let id = self.lw.next_id();
        let sym = format!("lam.{id}");
        let new_sym = format!("lam.{id}.new");
        let mut pfields: Vec<PField> = Vec::new();
        for (i, (key, cty)) in cap_slots.iter().enumerate() {
            let bind = match cty {
                Some(c) => Bind::CapCell(*key, c.clone()),
                None => Bind::CapValue(*key),
            };
            pfields.push(PField { field: format!("c{i}"), ty: fields[i].ty.clone(), bind });
        }
        let mut wparams: Vec<It> = Vec::new();
        for (pi, p) in a.params.iter().enumerate() {
            let Some(&l) = self.mi().binding_local.get(&p.name.id) else { continue };
            let Some(it) = self.repr(ptys[pi]) else { continue };
            wparams.push(it.clone());
            pfields.push(PField { field: format!("p{pi}"), ty: it, bind: Bind::Param(l) });
        }
        let (has_defers, body) = match &a.body {
            ArrowBody::Block(b) => (block_has_defer(b), Body::Block(b)),
            ArrowBody::Expr(x) => (false, Body::Expr(x)),
        };
        let (m, subst) = (self.m, self.subst.clone());
        let (newf, pend_ty) = self.lw.async_common(&new_sym, m, &subst, None, r_lang, &pfields, Some(body), has_defers, Some(e.span));
        self.lw.out.funcs.push(newf);
        let env_ty = self.lw.closure_env_type(fields.clone());
        let mut fb = Fb::new(&sym);
        let envp = fb.param("env", It::Ref(env_ty.clone()), false);
        let mut args: Vec<ValueId> = Vec::new();
        for (i, f) in fields.iter().enumerate() {
            args.push(getf(&mut fb, &env_ty, &format!("c{i}"), envp, f.ty.clone()));
        }
        for t in &wparams {
            args.push(fb.param("p", t.clone(), false));
        }
        fb.f.rets = vec![It::Ref(pend_ty.clone())];
        let pend = fb.emit1(Op::Call { callee: new_sym, args }, It::Ref(pend_ty));
        fb.term(Terminator::Ret(vec![pend]));
        self.lw.out.funcs.push(fb.finish());
        let r = self.fb.emit1(Op::ClosureNew { env: env_ty, func: sym, captures: vals }, irfn);
        Opnd::owned(r)
    }
}
