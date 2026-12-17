//! OxiIR async scheduler & completion-cell runtime declarations (stage 8.4a step A1).
//!
//! Defines the IR-level schema (`OpCell`, `DoneEnv`, `@op_done`) and `oxi:rt`
//! scheduler import declarations specified in `docs/stages/8.4a/async-spec.md`
//! sections 7 (AS-44) and 13 for use by hand-written A1 tests and step A3 lowering.

use crate::build::FuncBuilder;
use crate::rt::sched_import_sig;
use crate::types::{
    Attr, Const, Field, FieldRef, Func, Import, Module, Op, Terminator, Ty, TypeDecl, TypeKind,
};

pub const OP_CELL_TYPE: &str = "OpCell";
pub const DONE_ENV_TYPE: &str = "DoneEnv";
pub const OP_DONE_FUNC: &str = "op_done";

pub const ASYNC_POLL_ATTR: &str = "async_poll";
pub const UNCHARGED_ATTR: &str = "uncharged";

pub const SCHED_SPAWN: &str = "oxi_sched_spawn";
pub const SCHED_WAKE: &str = "oxi_sched_wake";
pub const SCHED_CANCEL: &str = "oxi_sched_cancel";
pub const SCHED_CUR_ID: &str = "oxi_sched_cur_id";
pub const SCHED_CUR_GEN: &str = "oxi_sched_cur_gen";
pub const SCHED_LIVE_TASKS: &str = "oxi_sched_live_tasks";
pub const SCHED_READY_COUNT: &str = "oxi_sched_ready_count";
pub const SCHED_DRAIN: &str = "oxi_sched_drain";

pub const SCHED_IMPORT_NAMES: &[&str] = &[
    SCHED_SPAWN,
    SCHED_WAKE,
    SCHED_CANCEL,
    SCHED_CUR_ID,
    SCHED_CUR_GEN,
    SCHED_LIVE_TASKS,
    SCHED_READY_COUNT,
    SCHED_DRAIN,
];

pub const CANCEL_CHILDREN_FUNC: &str = "async.cancel_children";
pub const RUN_DEFERS_FUNC: &str = "async.run_defers";

/// `func @async.cancel_children(%a: [u64])`: cancel every packed task id of `a`, last spawned first. `cancel` is the
/// name of the module's `oxi_sched_cancel` import.
pub fn cancel_children_func(cancel: &str) -> Func {
    use crate::build::{kint, tgt, Fb};
    use crate::types::{BinOp, CmpOp, Ovf};
    let arr = Ty::Array(Box::new(Ty::U64));
    let mut fb = Fb::new(CANCEL_CHILDREN_FUNC);
    let a = fb.param("a", arr, false);
    let head = fb.new_block("head");
    let body = fb.new_block("body");
    let out = fb.new_block("out");
    fb.term(Terminator::Br(tgt(head, &[])));
    fb.cur = head;
    let n = fb.emit1(Op::ArrayLen { arr: a }, Ty::I32);
    let z = kint(&mut fb, Ty::I32, 0);
    let empty = fb.emit1(Op::Cmp { op: CmpOp::Eq, a: n, b: z }, Ty::Bool);
    fb.term(Terminator::BrIf { cond: empty, then: tgt(out, &[]), els: tgt(body, &[]) });
    fb.cur = body;
    let v = fb.emit1(Op::ArrayPop { arr: a }, Ty::U64);
    let id = fb.emit1(Op::Conv { ovf: Ovf::Wrap, a: v }, Ty::U32);
    let sh = kint(&mut fb, Ty::U64, 32);
    let hi = fb.emit1(Op::Bin { op: BinOp::Shr, ovf: Ovf::Trap, a: v, b: sh }, Ty::U64);
    let gen = fb.emit1(Op::Conv { ovf: Ovf::Wrap, a: hi }, Ty::U32);
    fb.emit0(Op::Call { callee: cancel.to_string(), args: vec![id, gen] });
    fb.term(Terminator::Br(tgt(head, &[])));
    fb.cur = out;
    fb.term(Terminator::Ret(vec![]));
    fb.finish()
}

/// `func @async.run_defers(%a: [fn() -> void])`: run and drop every registered `defer` closure, last first.
pub fn run_defers_func() -> Func {
    use crate::build::{fn_ty, kint, tgt, Fb};
    use crate::types::CmpOp;
    let cl = fn_ty(vec![], vec![]);
    let mut fb = Fb::new(RUN_DEFERS_FUNC);
    let a = fb.param("a", Ty::Array(Box::new(cl.clone())), false);
    let head = fb.new_block("head");
    let body = fb.new_block("body");
    let out = fb.new_block("out");
    fb.term(Terminator::Br(tgt(head, &[])));
    fb.cur = head;
    let n = fb.emit1(Op::ArrayLen { arr: a }, Ty::I32);
    let z = kint(&mut fb, Ty::I32, 0);
    let empty = fb.emit1(Op::Cmp { op: CmpOp::Eq, a: n, b: z }, Ty::Bool);
    fb.term(Terminator::BrIf { cond: empty, then: tgt(out, &[]), els: tgt(body, &[]) });
    fb.cur = body;
    let c = fb.emit1(Op::ArrayPop { arr: a }, cl);
    fb.emit0(Op::CallClosure { callee: c, args: vec![] });
    fb.emit0(Op::Release { val: c });
    fb.term(Terminator::Br(tgt(head, &[])));
    fb.cur = out;
    fb.term(Terminator::Ret(vec![]));
    fb.finish()
}

/// `type OpCell #acyclic = struct { done: bool, status: i32, value: i32, wid: u32, wgen: u32 }`
pub fn op_cell_decl() -> TypeDecl {
    TypeDecl {
        name: OP_CELL_TYPE.into(),
        attrs: vec![Attr {
            name: "acyclic".into(),
            args: vec![],
        }],
        kind: TypeKind::Struct {
            fields: vec![
                Field {
                    name: "done".into(),
                    ty: Ty::Bool,
                },
                Field {
                    name: "status".into(),
                    ty: Ty::I32,
                },
                Field {
                    name: "value".into(),
                    ty: Ty::I32,
                },
                Field {
                    name: "wid".into(),
                    ty: Ty::U32,
                },
                Field {
                    name: "wgen".into(),
                    ty: Ty::U32,
                },
            ],
        },
    }
}

/// `type DoneEnv #acyclic = closure(cell: ref OpCell)`
pub fn done_env_decl() -> TypeDecl {
    TypeDecl {
        name: DONE_ENV_TYPE.into(),
        attrs: vec![Attr {
            name: "acyclic".into(),
            args: vec![],
        }],
        kind: TypeKind::Closure {
            captures: vec![Field {
                name: "cell".into(),
                ty: Ty::Ref(OP_CELL_TYPE.into()),
            }],
        },
    }
}

/// Standard `oxi:rt` imports for the guest async scheduler.
pub fn sched_imports() -> Vec<Import> {
    SCHED_IMPORT_NAMES
        .iter()
        .map(|&name| Import {
            name: name.into(),
            module: "oxi:rt".into(),
            field: name.into(),
            sig: sched_import_sig(name).expect("valid scheduler import"),
        })
        .collect()
}

/// Standard callback closure target used as `Done` handler:
/// writes `(status, value, done=true)` into `OpCell` and calls `oxi_sched_wake(wid, wgen)`.
pub fn op_done_func(wake_callee: &str) -> Func {
    let mut b = FuncBuilder::new(OP_DONE_FUNC);
    let env = b.param("env", Ty::Ref(DONE_ENV_TYPE.into()), false);
    let _op = b.param("op", Ty::I32, false);
    let status = b.param("status", Ty::I32, false);
    let value = b.param("value", Ty::I32, false);

    let entry = b.block("entry");
    let cell = b.inst1(
        entry,
        Op::GetField {
            field: FieldRef {
                ty: DONE_ENV_TYPE.into(),
                variant: None,
                field: "cell".into(),
            },
            obj: env,
        },
        "c",
        Ty::Ref(OP_CELL_TYPE.into()),
    );
    b.inst(
        entry,
        Op::SetField {
            field: FieldRef {
                ty: OP_CELL_TYPE.into(),
                variant: None,
                field: "status".into(),
            },
            obj: cell,
            val: status,
            init: false,
        },
        &[],
    );
    b.inst(
        entry,
        Op::SetField {
            field: FieldRef {
                ty: OP_CELL_TYPE.into(),
                variant: None,
                field: "value".into(),
            },
            obj: cell,
            val: value,
            init: false,
        },
        &[],
    );
    let done_true = b.inst1(entry, Op::Const(Const::Bool(true)), "t", Ty::Bool);
    b.inst(
        entry,
        Op::SetField {
            field: FieldRef {
                ty: OP_CELL_TYPE.into(),
                variant: None,
                field: "done".into(),
            },
            obj: cell,
            val: done_true,
            init: false,
        },
        &[],
    );
    let wid = b.inst1(
        entry,
        Op::GetField {
            field: FieldRef {
                ty: OP_CELL_TYPE.into(),
                variant: None,
                field: "wid".into(),
            },
            obj: cell,
        },
        "id",
        Ty::U32,
    );
    let wgen = b.inst1(
        entry,
        Op::GetField {
            field: FieldRef {
                ty: OP_CELL_TYPE.into(),
                variant: None,
                field: "wgen".into(),
            },
            obj: cell,
        },
        "gen",
        Ty::U32,
    );
    b.inst(
        entry,
        Op::Call {
            callee: wake_callee.into(),
            args: vec![wid, wgen],
        },
        &[],
    );
    b.terminate(entry, Terminator::Ret(vec![]));
    b.finish()
}

/// Add `OpCell`, `DoneEnv`, scheduler `oxi:rt` imports, and `@op_done` to `m` if not already present.
pub fn add_async_runtime_decls(m: &mut Module) {
    if m.type_decl(OP_CELL_TYPE).is_none() {
        m.types.push(op_cell_decl());
    }
    if m.type_decl(DONE_ENV_TYPE).is_none() {
        m.types.push(done_env_decl());
    }
    for imp in sched_imports() {
        if m.import(&imp.name).is_none() {
            m.imports.push(imp);
        }
    }
    if m.func(OP_DONE_FUNC).is_none() {
        m.funcs.push(op_done_func(SCHED_WAKE));
    }
}

/// True if `m` imports any `oxi:rt` scheduler primitive or marks any function `#async_poll`.
pub fn module_uses_sched(m: &Module) -> bool {
    m.imports
        .iter()
        .any(|i| i.module == "oxi:rt" && crate::rt::is_sched_import(&i.field))
        || m.funcs.iter().any(|f| f.has_attr(ASYNC_POLL_ATTR))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::verify::verify_ok;

    #[test]
    fn async_rt_decls_verify_and_roundtrip() {
        let mut m = Module {
            name: "async_rt_test".into(),
            ..Default::default()
        };
        add_async_runtime_decls(&mut m);
        let mut main_b = FuncBuilder::new("main").export();
        let entry = main_b.block("entry");
        main_b.terminate(entry, Terminator::Ret(vec![]));
        m.funcs.push(main_b.finish());

        // Also include an #async_poll #uncharged("entry", "park") stub function.
        m.types.push(TypeDecl {
            name: "AF_stub".into(),
            attrs: Vec::new(),
            kind: TypeKind::Struct { fields: vec![Field { name: "state".into(), ty: Ty::I32 }] },
        });
        let mut poll_b = FuncBuilder::new("stub__poll")
            .attr(ASYNC_POLL_ATTR, &[])
            .attr(UNCHARGED_ATTR, &["entry"])
            .rets(vec![Ty::I32]);
        poll_b.param("f", Ty::Ref("AF_stub".into()), false);
        let p_entry = poll_b.block("entry");
        let one = poll_b.inst1(p_entry, Op::Const(Const::Int(1)), "one", Ty::I32);
        poll_b.terminate(p_entry, Terminator::Ret(vec![one]));
        m.funcs.push(poll_b.finish());

        assert!(module_uses_sched(&m));
        verify_ok(&m).expect("async rt module should verify");

        let txt = crate::print::print_module(&m);
        let reparsed = crate::parse::parse_module(&txt).expect("round-trip parse");
        verify_ok(&reparsed).expect("reparsed module verifies");
        assert_eq!(reparsed, m);
    }

    #[test]
    fn bad_sched_import_signature_rejected() {
        let mut m = Module {
            name: "bad_sched".into(),
            ..Default::default()
        };
        m.imports.push(Import {
            name: SCHED_WAKE.into(),
            module: "oxi:rt".into(),
            field: SCHED_WAKE.into(),
            sig: crate::types::Sig {
                params: vec![Ty::I32], // wrong param types/count
                rets: vec![],
            },
        });
        let err = verify_ok(&m).unwrap_err();
        assert!(err.msg.contains("signature"), "unexpected verify error: {err:?}");
    }
}
