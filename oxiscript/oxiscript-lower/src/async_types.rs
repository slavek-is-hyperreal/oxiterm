//! Types and runtime-support functions of the async lowering (stage 8.4, step A3;
//! `docs/stages/8.4a/async-spec.md` sections 7 and 13).
//!
//! Representation of the opaque async classes of the checker's prelude:
//!
//! * `Pending<R>` (the result of calling an `async` function) is `ref OxPend_R`: three closures over the callee's
//!   frame (`poll`, `cancel`, `take`). The caller never sees the frame type, so a `Pending` can be stored in a local,
//!   passed to `s.spawn` and awaited uniformly (spec AS-7).
//! * `Task<R>` is `ref OxTask_R`, the result cell of one spawned child (section 13.2 `TCell`).
//! * `Scope` is `ref OxScope`, `TryScope<E>` is `ref OxTryScope_E`: the packed ids of the children (cancelled in
//!   reverse spawn order when the scope exits, AS-28, AS-52) and, for the fail-fast scope, the first failure.

use crate::ctx::Lw;
use crate::fb::{tgt, Fb};
use crate::types::mangle;
use oxiscript_check::Ty;
use oxiscript_ir::{self as ir, BinOp, CmpOp, Const, Field, FieldRef, Op, Ovf, Terminator, Ty as It, TypeDecl, TypeKind, TypeRef, ValueId};

/// Type of a frame or cell field that holds a value of IR type `t`: managed references are nullable there
/// (a zeroed object holds null, and a field is cleared by writing null).
pub(crate) fn field_ty(t: &It) -> It {
    if t.is_managed() && !matches!(t, It::Opt(_)) {
        It::Opt(Box::new(t.clone()))
    } else {
        t.clone()
    }
}

pub(crate) fn getf(fb: &mut Fb, ty: &str, field: &str, obj: ValueId, fty: It) -> ValueId {
    fb.emit1(Op::GetField { field: FieldRef { ty: ty.into(), variant: None, field: field.into() }, obj }, fty)
}

pub(crate) fn setf(fb: &mut Fb, ty: &str, field: &str, obj: ValueId, val: ValueId, init: bool) {
    fb.emit0(Op::SetField { field: FieldRef { ty: ty.into(), variant: None, field: field.into() }, obj, val, init });
}

pub(crate) fn kint(fb: &mut Fb, t: It, n: i128) -> ValueId {
    fb.emit1(Op::Const(Const::Int(n)), t)
}

pub(crate) fn kbool(fb: &mut Fb, b: bool) -> ValueId {
    fb.emit1(Op::Const(Const::Bool(b)), It::Bool)
}

pub(crate) fn alloc_obj(fb: &mut Fb, ty: &str) -> ValueId {
    fb.emit1(Op::Alloc(TypeRef { ty: ty.into(), variant: None }), It::Ref(ty.into()))
}

/// Read a field that holds a value of type `vty` (borrowed from `obj`): `unopt` after the load when the
/// field is the nullable form of a managed type.
pub(crate) fn load_field(fb: &mut Fb, ty: &str, field: &str, obj: ValueId, vty: &It) -> ValueId {
    let fty = field_ty(vty);
    let g = getf(fb, ty, field, obj, fty.clone());
    if fty != *vty {
        fb.emit1(Op::Unopt { val: g }, vty.clone())
    } else {
        g
    }
}

/// Store an owned value of type `vty` (consumed) into a field.
pub(crate) fn store_field(fb: &mut Fb, ty: &str, field: &str, obj: ValueId, v: ValueId, vty: &It, init: bool) {
    let fty = field_ty(vty);
    let w = if fty != *vty { fb.emit1(Op::Opt { val: v }, fty) } else { v };
    setf(fb, ty, field, obj, w, init);
}

pub(crate) fn fn_ty(params: Vec<It>, rets: Vec<It>) -> It {
    It::Fn(Box::new(ir::Sig { params, rets }))
}

impl<'c, 'a> Lw<'c, 'a> {
    /// A cached generated type: `build` declares it the first time.
    fn async_type(&mut self, key: String, build: impl FnOnce(&mut Self, String) -> TypeDecl) -> String {
        if let Some(n) = self.async_names.get(&key) {
            return n.clone();
        }
        let id = self.next_id();
        let name = format!("{}_{id}", key.split(':').next().unwrap_or("OxA"));
        let decl = build(self, name.clone());
        self.push_type(decl);
        self.async_names.insert(key, name.clone());
        name
    }

    pub(crate) fn r_key(&mut self, r: Ty) -> (Option<It>, String) {
        let rr = self.repr(r);
        let k = rr.as_ref().map_or("void".to_string(), mangle);
        (rr, k)
    }

    /// `Pending<R>`: `struct { poll: fn() -> i32, cancel: fn() -> void, take: fn() -> R }`.
    pub(crate) fn pend_type(&mut self, r: Ty) -> String {
        let (rr, k) = self.r_key(r);
        self.async_type(format!("OxPend:{k}"), |_, name| TypeDecl {
            name,
            attrs: Vec::new(),
            kind: TypeKind::Struct {
                fields: vec![
                    Field { name: "poll".into(), ty: fn_ty(vec![], vec![It::I32]) },
                    Field { name: "cancel".into(), ty: fn_ty(vec![], vec![]) },
                    Field { name: "take".into(), ty: fn_ty(vec![], rr.iter().cloned().collect()) },
                ],
            },
        })
    }

    /// `Task<R>`: `struct { done, val: R, tid, tgen, wid, wgen }`; `wid`/`wgen` name the task parked on it.
    pub(crate) fn task_type(&mut self, r: Ty) -> String {
        let (rr, k) = self.r_key(r);
        self.async_type(format!("OxTask:{k}"), |_, name| {
            let mut fields = vec![Field { name: "done".into(), ty: It::Bool }];
            if let Some(t) = &rr {
                fields.push(Field { name: "val".into(), ty: field_ty(t) });
            }
            for f in ["tid", "tgen", "wid", "wgen"] {
                fields.push(Field { name: f.into(), ty: It::U32 });
            }
            TypeDecl { name, attrs: Vec::new(), kind: TypeKind::Struct { fields } }
        })
    }

    /// `Scope` (`err == None`) or `TryScope<E>`: the children and, for the fail-fast scope, the first failure.
    pub(crate) fn scope_type(&mut self, err: Option<Ty>) -> String {
        let (er, k) = match err {
            Some(e) => {
                let (er, k) = self.r_key(e);
                (er, format!("try_{k}"))
            }
            None => (None, "plain".to_string()),
        };
        let is_try = err.is_some();
        self.async_type(format!("OxScope:{k}"), |_, name| {
            let mut fields = vec![
                Field { name: "children".into(), ty: It::Array(Box::new(It::U64)) },
                Field { name: "wid".into(), ty: It::U32 },
                Field { name: "wgen".into(), ty: It::U32 },
            ];
            if is_try {
                fields.push(Field { name: "failed".into(), ty: It::Bool });
                if let Some(t) = &er {
                    fields.push(Field { name: "err".into(), ty: field_ty(t) });
                }
            }
            TypeDecl { name, attrs: Vec::new(), kind: TypeKind::Struct { fields } }
        })
    }

    /// The IR type of a variant field of a union type, if it exists.
    pub(crate) fn variant_field_ir(&self, un: &str, variant: &str, field: &str) -> Option<It> {
        match &self.type_decl(un)?.kind {
            TypeKind::Union { variants } => variants.iter().find(|v| v.name == variant)?.fields.iter().find(|f| f.name == field).map(|f| f.ty.clone()),
            _ => None,
        }
    }

    /// An `oxi:rt` scheduler import (`oxi_sched_*`), by its allow-listed name.
    pub(crate) fn sched(&mut self, name: &str) -> String {
        let sig = ir::rt::sched_import_sig(name).expect("scheduler import");
        self.rt_import(name, sig.params, sig.rets)
    }

    /// The completion cell of an awaitable host operation and the closure that fills it (A1 contract, AS-44).
    /// Returns the name of the completion function.
    pub(crate) fn ensure_op_cell(&mut self) -> String {
        if self.helper_done.insert("async.op_cell".into()) {
            self.push_type(ir::async_rt::op_cell_decl());
            self.push_type(ir::async_rt::done_env_decl());
            let wake = self.sched("oxi_sched_wake");
            self.out.funcs.push(ir::async_rt::op_done_func(&wake));
        }
        ir::async_rt::OP_DONE_FUNC.to_string()
    }

    /// The marker the lowering puts at every suspension point; `async_split` removes all of them.
    pub(crate) fn park_marker(&mut self) -> String {
        if !self.async_park_import {
            self.async_park_import = true;
            self.out.imports.push(ir::Import {
                name: crate::async_split::PARK.into(),
                module: "oxi:rt".into(),
                field: "oxi_park_marker".into(),
                sig: ir::Sig { params: vec![], rets: vec![] },
            });
        }
        crate::async_split::PARK.to_string()
    }

    /// `func @async.cancel_children(%a: [u64])`: cancel every packed task id of `a`, last spawned first.
    pub(crate) fn cancel_children_fn(&mut self) -> String {
        let name = "async.cancel_children".to_string();
        if !self.helper_done.insert(name.clone()) {
            return name;
        }
        let cancel = self.sched("oxi_sched_cancel");
        let arr = It::Array(Box::new(It::U64));
        let mut fb = Fb::new(&name);
        let a = fb.param("a", arr, false);
        let head = fb.new_block("head");
        let body = fb.new_block("body");
        let out = fb.new_block("out");
        fb.term(oxiscript_ir::Terminator::Br(tgt(head, &[])));
        fb.cur = head;
        let n = fb.emit1(Op::ArrayLen { arr: a }, It::I32);
        let z = kint(&mut fb, It::I32, 0);
        let empty = fb.emit1(Op::Cmp { op: CmpOp::Eq, a: n, b: z }, It::Bool);
        fb.term(Terminator::BrIf { cond: empty, then: tgt(out, &[]), els: tgt(body, &[]) });
        fb.cur = body;
        let v = fb.emit1(Op::ArrayPop { arr: a }, It::U64);
        let id = fb.emit1(Op::Conv { ovf: Ovf::Wrap, a: v }, It::U32);
        let sh = kint(&mut fb, It::U64, 32);
        let hi = fb.emit1(Op::Bin { op: BinOp::Shr, ovf: Ovf::Trap, a: v, b: sh }, It::U64);
        let gen = fb.emit1(Op::Conv { ovf: Ovf::Wrap, a: hi }, It::U32);
        fb.emit0(Op::Call { callee: cancel, args: vec![id, gen] });
        fb.term(Terminator::Br(tgt(head, &[])));
        fb.cur = out;
        fb.term(Terminator::Ret(vec![]));
        self.out.funcs.push(fb.finish());
        name
    }

    /// The module global `@async.depth`: how many awaited async callees are being polled inside one another right
    /// now (the `poll` closure of a `Pending` hands the callee to a task of its own at `AWAIT_INLINE_LIMIT`).
    pub(crate) fn depth_global(&mut self) -> String {
        let name = "async.depth".to_string();
        if self.helper_done.insert(name.clone()) {
            self.out.globals.push(ir::Global { name: name.clone(), ty: It::I32, init: None });
        }
        name
    }

    /// `func @async.cancel_task(%id: u32, %gen: u32)`: cancel the driver task of a frame that was handed over.
    /// The cancel of a chain of awaits nests one cancel closure per level; to keep the stack bounded the nested
    /// calls (made while another `async.cancel_task` is running) are queued and run by the outermost call after it
    /// has finished its own cancel, so the segments of a very deep chain are cancelled one after the other (a
    /// segment is `AWAIT_INLINE_LIMIT` awaits) instead of one inside the other.
    pub(crate) fn cancel_task_fn(&mut self) -> String {
        let name = "async.cancel_task".to_string();
        if !self.helper_done.insert(name.clone()) {
            return name;
        }
        let cdepth = "async.cdepth".to_string();
        let pend = "async.pcancel".to_string();
        let arr_ty = It::Array(Box::new(It::U64));
        self.out.globals.push(ir::Global { name: cdepth.clone(), ty: It::I32, init: None });
        self.out.globals.push(ir::Global { name: pend.clone(), ty: It::Opt(Box::new(arr_ty.clone())), init: None });
        let cancel = self.sched("oxi_sched_cancel");
        let mut fb = Fb::new(&name);
        let id = fb.param("id", It::U32, false);
        let gen = fb.param("gen", It::U32, false);
        let defer = fb.new_block("defer");
        let mk = fb.new_block("mk");
        let run = fb.new_block("run");
        let head = fb.new_block("head");
        let body = fb.new_block("body");
        let fin = fb.new_block("fin");
        let cd = fb.emit1(Op::GlobalGet { name: cdepth.clone() }, It::I32);
        let z = kint(&mut fb, It::I32, 0);
        let nested = fb.emit1(Op::Cmp { op: CmpOp::Ne, a: cd, b: z }, It::Bool);
        fb.term(Terminator::BrIf { cond: nested, then: tgt(defer, &[]), els: tgt(run, &[]) });
        // nested: queue (gen << 32 | id)
        fb.cur = defer;
        let wide_id = fb.emit1(Op::Conv { ovf: Ovf::Trap, a: id }, It::U64);
        let wide_gen = fb.emit1(Op::Conv { ovf: Ovf::Trap, a: gen }, It::U64);
        let sh = kint(&mut fb, It::U64, 32);
        let hi = fb.emit1(Op::Bin { op: BinOp::Shl, ovf: Ovf::Trap, a: wide_gen, b: sh }, It::U64);
        let packed = fb.emit1(Op::Bin { op: BinOp::Or, ovf: Ovf::Trap, a: hi, b: wide_id }, It::U64);
        let o = fb.emit1(Op::GlobalGet { name: pend.clone() }, It::Opt(Box::new(arr_ty.clone())));
        let isn = fb.emit1(Op::IsNull { val: o }, It::Bool);
        let have = fb.new_block("have");
        fb.term(Terminator::BrIf { cond: isn, then: tgt(mk, &[]), els: tgt(have, &[]) });
        fb.cur = mk;
        let a = fb.emit1(Op::ArrayEmpty, arr_ty.clone());
        fb.emit0(Op::Retain { val: a });
        let ow = fb.emit1(Op::Opt { val: a }, It::Opt(Box::new(arr_ty.clone())));
        fb.emit0(Op::GlobalSet { name: pend.clone(), val: ow });
        fb.emit0(Op::ArrayPush { arr: a, val: packed });
        fb.emit0(Op::Release { val: a });
        fb.term(Terminator::Ret(vec![]));
        fb.cur = have;
        let arr = fb.emit1(Op::Unopt { val: o }, arr_ty.clone());
        fb.emit0(Op::ArrayPush { arr, val: packed });
        fb.term(Terminator::Ret(vec![]));
        // outermost: cancel, then drain what the nested calls queued
        fb.cur = run;
        let one = kint(&mut fb, It::I32, 1);
        fb.emit0(Op::GlobalSet { name: cdepth.clone(), val: one });
        fb.emit0(Op::Call { callee: cancel.clone(), args: vec![id, gen] });
        fb.term(Terminator::Br(tgt(head, &[])));
        fb.cur = head;
        let o2 = fb.emit1(Op::GlobalGet { name: pend }, It::Opt(Box::new(arr_ty.clone())));
        let isn2 = fb.emit1(Op::IsNull { val: o2 }, It::Bool);
        let chk = fb.new_block("chk");
        fb.term(Terminator::BrIf { cond: isn2, then: tgt(fin, &[]), els: tgt(chk, &[]) });
        fb.cur = chk;
        let arr2 = fb.emit1(Op::Unopt { val: o2 }, arr_ty);
        let n = fb.emit1(Op::ArrayLen { arr: arr2 }, It::I32);
        let z2 = kint(&mut fb, It::I32, 0);
        let empty = fb.emit1(Op::Cmp { op: CmpOp::Eq, a: n, b: z2 }, It::Bool);
        fb.term(Terminator::BrIf { cond: empty, then: tgt(fin, &[]), els: tgt(body, &[]) });
        fb.cur = body;
        let v = fb.emit1(Op::ArrayPop { arr: arr2 }, It::U64);
        let id2 = fb.emit1(Op::Conv { ovf: Ovf::Wrap, a: v }, It::U32);
        let sh2 = kint(&mut fb, It::U64, 32);
        let hi2 = fb.emit1(Op::Bin { op: BinOp::Shr, ovf: Ovf::Trap, a: v, b: sh2 }, It::U64);
        let gen2 = fb.emit1(Op::Conv { ovf: Ovf::Wrap, a: hi2 }, It::U32);
        fb.emit0(Op::Call { callee: cancel, args: vec![id2, gen2] });
        fb.term(Terminator::Br(tgt(head, &[])));
        fb.cur = fin;
        let zero = kint(&mut fb, It::I32, 0);
        fb.emit0(Op::GlobalSet { name: cdepth, val: zero });
        fb.term(Terminator::Ret(vec![]));
        self.out.funcs.push(fb.finish());
        name
    }

    /// `func @async.run_defers(%a: [fn() -> void])`: run and drop every registered `defer` closure, last first.
    pub(crate) fn run_defers_fn(&mut self) -> String {
        let name = "async.run_defers".to_string();
        if !self.helper_done.insert(name.clone()) {
            return name;
        }
        let cl = fn_ty(vec![], vec![]);
        let mut fb = Fb::new(&name);
        let a = fb.param("a", It::Array(Box::new(cl.clone())), false);
        let head = fb.new_block("head");
        let body = fb.new_block("body");
        let out = fb.new_block("out");
        fb.term(Terminator::Br(tgt(head, &[])));
        fb.cur = head;
        let n = fb.emit1(Op::ArrayLen { arr: a }, It::I32);
        let z = kint(&mut fb, It::I32, 0);
        let empty = fb.emit1(Op::Cmp { op: CmpOp::Eq, a: n, b: z }, It::Bool);
        fb.term(Terminator::BrIf { cond: empty, then: tgt(out, &[]), els: tgt(body, &[]) });
        fb.cur = body;
        let c = fb.emit1(Op::ArrayPop { arr: a }, cl);
        fb.emit0(Op::CallClosure { callee: c, args: vec![] });
        fb.emit0(Op::Release { val: c });
        fb.term(Terminator::Br(tgt(head, &[])));
        fb.cur = out;
        fb.term(Terminator::Ret(vec![]));
        self.out.funcs.push(fb.finish());
        name
    }

    /// Start `pend` as a root task (scheduler task of the instance's root scope): the poll closure polls the
    /// `Pending`, the cancel closure cancels it. Consumes `pend` (one owned reference).
    pub(crate) fn spawn_root(&mut self, fb: &mut Fb, pend: ValueId, pend_ty: &str) {
        let (poll_f, cancel_f, env) = self.root_thunks(pend_ty);
        fb.emit0(Op::Retain { val: pend });
        let pc = fb.emit1(Op::ClosureNew { env: env.clone(), func: poll_f, captures: vec![pend] }, fn_ty(vec![], vec![It::I32]));
        let cc = fb.emit1(Op::ClosureNew { env, func: cancel_f, captures: vec![pend] }, fn_ty(vec![], vec![]));
        let spawn = self.sched("oxi_sched_spawn");
        fb.emit1(Op::Call { callee: spawn, args: vec![pc, cc] }, It::U64);
    }

    fn root_thunks(&mut self, pend_ty: &str) -> (String, String, String) {
        let key = format!("root:{pend_ty}");
        if let (Some(a), Some(b), Some(c)) = (self.thunks.get(&format!("{key}:poll")), self.thunks.get(&format!("{key}:cancel")), self.thunks.get(&format!("{key}:env"))) {
            return (a.clone(), b.clone(), c.clone());
        }
        let env = self.closure_env_type(vec![Field { name: "p".into(), ty: It::Ref(pend_ty.into()) }]);
        let id = self.next_id();
        let (pf, cf) = (format!("async.root_poll.{id}"), format!("async.root_cancel.{id}"));
        let mut fb = Fb::new(&pf);
        let e = fb.param("env", It::Ref(env.clone()), false);
        fb.f.rets = vec![It::I32];
        let p = getf(&mut fb, &env, "p", e, It::Ref(pend_ty.into()));
        let pc = getf(&mut fb, pend_ty, "poll", p, fn_ty(vec![], vec![It::I32]));
        let d = fb.emit1(Op::CallClosure { callee: pc, args: vec![] }, It::I32);
        fb.term(Terminator::Ret(vec![d]));
        self.out.funcs.push(fb.finish());
        let mut fb = Fb::new(&cf);
        let e = fb.param("env", It::Ref(env.clone()), false);
        let p = getf(&mut fb, &env, "p", e, It::Ref(pend_ty.into()));
        let cc = getf(&mut fb, pend_ty, "cancel", p, fn_ty(vec![], vec![]));
        fb.emit0(Op::CallClosure { callee: cc, args: vec![] });
        fb.term(Terminator::Ret(vec![]));
        self.out.funcs.push(fb.finish());
        self.thunks.insert(format!("{key}:poll"), pf.clone());
        self.thunks.insert(format!("{key}:cancel"), cf.clone());
        self.thunks.insert(format!("{key}:env"), env.clone());
        (pf, cf, env)
    }

    /// The thunks that run one spawned child (`s.spawn(p)`): poll it, publish its result into the task cell and
    /// wake the task parked on the cell; a fail-fast scope also records the first `Err` and wakes its waiter.
    /// Returns `(poll function, cancel function, poll env type, cancel env type)`.
    pub(crate) fn spawn_thunks(&mut self, r: Ty, scope_err: Option<Ty>) -> (String, String, String, String) {
        let pend_ty = self.pend_type(r);
        let task_ty = self.task_type(r);
        let scope_ty = self.scope_type(scope_err);
        let key = format!("spawn:{pend_ty}:{scope_ty}");
        if let (Some(a), Some(b), Some(c), Some(d)) = (
            self.thunks.get(&format!("{key}:poll")),
            self.thunks.get(&format!("{key}:cancel")),
            self.thunks.get(&format!("{key}:env")),
            self.thunks.get(&format!("{key}:cenv")),
        ) {
            return (a.clone(), b.clone(), c.clone(), d.clone());
        }
        let rr = self.repr(r);
        let env = self.closure_env_type(vec![
            Field { name: "p".into(), ty: It::Ref(pend_ty.clone()) },
            Field { name: "tc".into(), ty: It::Ref(task_ty.clone()) },
            Field { name: "sc".into(), ty: It::Ref(scope_ty.clone()) },
        ]);
        let cenv = self.closure_env_type(vec![Field { name: "p".into(), ty: It::Ref(pend_ty.clone()) }]);
        let wake = self.sched("oxi_sched_wake");
        let id = self.next_id();
        let (pf, cf) = (format!("async.spawn_poll.{id}"), format!("async.spawn_cancel.{id}"));
        // poll thunk
        let mut fb = Fb::new(&pf);
        let e = fb.param("env", It::Ref(env.clone()), false);
        fb.f.rets = vec![It::I32];
        let pending = fb.new_block("pending");
        let done = fb.new_block("done");
        let p = getf(&mut fb, &env, "p", e, It::Ref(pend_ty.clone()));
        let pc = getf(&mut fb, &pend_ty, "poll", p, fn_ty(vec![], vec![It::I32]));
        let d = fb.emit1(Op::CallClosure { callee: pc, args: vec![] }, It::I32);
        let z = kint(&mut fb, It::I32, 0);
        let isp = fb.emit1(Op::Cmp { op: CmpOp::Eq, a: d, b: z }, It::Bool);
        fb.term(Terminator::BrIf { cond: isp, then: tgt(pending, &[]), els: tgt(done, &[]) });
        fb.cur = pending;
        let zero = kint(&mut fb, It::I32, 0);
        fb.term(Terminator::Ret(vec![zero]));
        fb.cur = done;
        let tk = getf(&mut fb, &pend_ty, "take", p, fn_ty(vec![], rr.iter().cloned().collect()));
        let rv: Option<ValueId> = match &rr {
            Some(t) => Some(fb.emit1(Op::CallClosure { callee: tk, args: vec![] }, t.clone())),
            None => {
                fb.emit0(Op::CallClosure { callee: tk, args: vec![] });
                None
            }
        };
        let tc = getf(&mut fb, &env, "tc", e, It::Ref(task_ty.clone()));
        let sc = getf(&mut fb, &env, "sc", e, It::Ref(scope_ty.clone()));
        if let (Some(err_ty), Some(rv)) = (scope_err, rv) {
            // fail-fast: the first `Err` is recorded in the scope (read before `rv` moves into the cell)
            let (u, ua) = match self.ck.tys.kind(err_ty_result(self, r, err_ty)).clone() {
                oxiscript_check::TyKind::Adt(d, a) => (d, a.to_vec()),
                oxiscript_check::TyKind::Variants(d, a, _) => (d, a.to_vec()),
                _ => (oxiscript_check::DefId(0), Vec::new()),
            };
            let un = self.union_name(u, &ua);
            let err_name = self.variant_name(&un, 1);
            let tg = fb.emit1(Op::Tag { obj: rv }, It::U32);
            let one = kint(&mut fb, It::U32, 1);
            let is_err = fb.emit1(Op::Cmp { op: CmpOp::Eq, a: tg, b: one }, It::Bool);
            let rec = fb.new_block("rec");
            let first = fb.new_block("first");
            let pub_ = fb.new_block("publish");
            fb.term(Terminator::BrIf { cond: is_err, then: tgt(rec, &[]), els: tgt(pub_, &[]) });
            fb.cur = rec;
            let already = getf(&mut fb, &scope_ty, "failed", sc, It::Bool);
            fb.term(Terminator::BrIf { cond: already, then: tgt(pub_, &[]), els: tgt(first, &[]) });
            fb.cur = first;
            let ety = self.variant_field_ir(&un, &err_name, "error").unwrap_or(It::I32);
            let ev = fb.emit1(Op::GetField { field: FieldRef { ty: un.clone(), variant: Some(err_name), field: "error".into() }, obj: rv }, ety.clone());
            if ety.is_managed() {
                fb.emit0(Op::Retain { val: ev });
            }
            store_field(&mut fb, &scope_ty, "err", sc, ev, &ety, false);
            let t = kbool(&mut fb, true);
            setf(&mut fb, &scope_ty, "failed", sc, t, false);
            fb.term(Terminator::Br(tgt(pub_, &[])));
            fb.cur = pub_;
        }
        if let (Some(t), Some(rv)) = (&rr, rv) {
            store_field(&mut fb, &task_ty, "val", tc, rv, t, false);
        }
        let t = kbool(&mut fb, true);
        setf(&mut fb, &task_ty, "done", tc, t, false);
        let wid = getf(&mut fb, &task_ty, "wid", tc, It::U32);
        let wgen = getf(&mut fb, &task_ty, "wgen", tc, It::U32);
        fb.emit0(Op::Call { callee: wake.clone(), args: vec![wid, wgen] });
        if scope_err.is_some() {
            let sid = getf(&mut fb, &scope_ty, "wid", sc, It::U32);
            let sgen = getf(&mut fb, &scope_ty, "wgen", sc, It::U32);
            fb.emit0(Op::Call { callee: wake, args: vec![sid, sgen] });
        }
        let one = kint(&mut fb, It::I32, 1);
        fb.term(Terminator::Ret(vec![one]));
        self.out.funcs.push(fb.finish());
        // cancel thunk
        let mut fb = Fb::new(&cf);
        let e = fb.param("env", It::Ref(cenv.clone()), false);
        let p = getf(&mut fb, &cenv, "p", e, It::Ref(pend_ty.clone()));
        let cc = getf(&mut fb, &pend_ty, "cancel", p, fn_ty(vec![], vec![]));
        fb.emit0(Op::CallClosure { callee: cc, args: vec![] });
        fb.term(Terminator::Ret(vec![]));
        self.out.funcs.push(fb.finish());
        for (k, v) in [("poll", &pf), ("cancel", &cf), ("env", &env), ("cenv", &cenv)] {
            self.thunks.insert(format!("{key}:{k}"), v.clone());
        }
        (pf, cf, env, cenv)
    }
}

/// The language type `Result<..>` of a spawned child of a fail-fast scope is the child's `R` itself.
fn err_ty_result(_lw: &Lw<'_, '_>, r: Ty, _e: Ty) -> Ty {
    r
}
