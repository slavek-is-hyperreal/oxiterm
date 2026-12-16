#![allow(
    clippy::doc_markdown,
    clippy::too_many_lines,
    clippy::needless_raw_string_hashes,
    clippy::many_single_char_names
)]
//! Stage 8.Perf.2d: unit tests for borrowed block parameters (cursors)
//! in the IR text form, structural verifier, static RC/borrow model, and
//! cursor inference pass (`opt::optimize`).

use oxiscript_ir::build::{target, FuncBuilder};
use oxiscript_ir::{
    opt, parse_module, print_module, verify, verify_ok, Module, Op, Terminator, Ty,
};

fn ir(src: &str) -> Module {
    let m = parse_module(src).unwrap_or_else(|e| panic!("parse failed: {e}\n{src}"));
    verify_ok(&m).unwrap_or_else(|e| panic!("verify failed: {e}\n{src}"));
    m
}

// ------------------------------------------------------------------ 1. Parse / print / structural verify

#[test]
fn borrowed_block_param_round_trips_and_matches_builder() {
    let src = r#"oxiir 1
module "cursor_rt"

type Node = struct { val: i32, next: ref Node? }

func @walk(%x: ref Node?) -> i32 {
entry:
  %z: i32 = const 0
  br loop(%x, %z)
loop(%cur: borrow ref Node?, %acc: i32):
  %done: bool = is_null %cur
  br_if %done, exit(%acc), body()
body:
  %u: ref Node = unopt %cur
  %v: i32 = getfield Node.val %u
  %acc2: i32 = add %acc, %v
  %nx: ref Node? = getfield Node.next %u
  br loop(%nx, %acc2)
exit(%res: i32):
  ret %res
}
"#;
    let m = ir(src);
    assert_eq!(print_module(&m), src.replacen("oxiir 1", "oxiir 2", 1));
    assert_eq!(parse_module(&print_module(&m)).unwrap(), m);
    assert_eq!(opt::check_module(&m), [] as [String; 0]);

    // Builder parity
    let mut b = FuncBuilder::new("walk").rets(vec![Ty::I32]);
    let x = b.param("x", Ty::Opt(Box::new(Ty::Ref("Node".into()))), false);
    let entry = b.block("entry");
    let z = b.inst1(entry, Op::Const(oxiscript_ir::Const::Int(0)), "z", Ty::I32);
    let lp = b.block("loop");
    let cur = b.block_param_borrowed(lp, "cur", Ty::Opt(Box::new(Ty::Ref("Node".into()))));
    let acc = b.block_param(lp, "acc", Ty::I32);
    b.terminate(entry, Terminator::Br(target(lp, &[x, z])));
    let done = b.inst1(lp, Op::IsNull { val: cur }, "done", Ty::Bool);
    let body = b.block("body");
    let exit = b.block("exit");
    b.terminate(
        lp,
        Terminator::BrIf {
            cond: done,
            then: target(exit, &[acc]),
            els: target(body, &[]),
        },
    );
    let u = b.inst1(body, Op::Unopt { val: cur }, "u", Ty::Ref("Node".into()));
    let v = b.inst1(
        body,
        Op::GetField {
            field: oxiscript_ir::FieldRef {
                ty: "Node".into(),
                variant: None,
                field: "val".into(),
            },
            obj: u,
        },
        "v",
        Ty::I32,
    );
    let acc2 = b.inst1(
        body,
        Op::Bin {
            op: oxiscript_ir::BinOp::Add,
            ovf: oxiscript_ir::Ovf::Trap,
            a: acc,
            b: v,
        },
        "acc2",
        Ty::I32,
    );
    let nx = b.inst1(
        body,
        Op::GetField {
            field: oxiscript_ir::FieldRef {
                ty: "Node".into(),
                variant: None,
                field: "next".into(),
            },
            obj: u,
        },
        "nx",
        Ty::Opt(Box::new(Ty::Ref("Node".into()))),
    );
    b.terminate(body, Terminator::Br(target(lp, &[nx, acc2])));
    let res = b.block_param(exit, "res", Ty::I32);
    b.terminate(exit, Terminator::Ret(vec![res]));
    let built = Module {
        name: "cursor_rt".into(),
        types: m.types.clone(),
        funcs: vec![b.finish()],
        ..Module::default()
    };
    assert_eq!(verify(&built), []);
    assert_eq!(built, m);
}

#[test]
fn verifier_rejects_borrow_on_scalar_or_mismatched_flags() {
    let m = parse_module(
        r#"oxiir 1
module "bad_scalar"
func @f() -> void {
entry:
  %z: i32 = const 0
  br next(%z)
next(%i: borrow i32):
  ret
}
"#,
    )
    .unwrap();
    let errs = verify(&m);
    assert!(
        errs.iter().any(|e| e.msg.contains("managed")),
        "expected managed-only error, got {errs:?}"
    );

    let mut m2 = parse_module(
        r#"oxiir 1
module "bad_len"
type N = struct { v: i32 }
func @f(%x: ref N) -> void {
entry:
  br next(%x)
next(%p: borrow ref N):
  ret
}
"#,
    )
    .unwrap();
    m2.funcs[0].blocks[1].borrowed.clear();
    let errs2 = verify(&m2);
    assert!(
        errs2.iter().any(|e| e.msg.contains("borrowed")),
        "expected mismatched flags error, got {errs2:?}"
    );
}

// ------------------------------------------------------------------ 2. Static RC/borrow verifier negatives

#[test]
fn rc_verifier_rejects_every_cursor_escape() {
    let cases = [
        (
            "setfield_unretained",
            r#"
func @bad(%x: ref N, %b: ref Box) -> void {
entry:
  br lp(%x)
lp(%p: borrow ref N):
  setfield Box.n %b, %p
  ret
}
"#,
        ),
        (
            "setfield_retained",
            r#"
func @bad(%x: ref N, %b: ref Box) -> void {
entry:
  br lp(%x)
lp(%p: borrow ref N):
  retain %p
  setfield Box.n %b, %p
  ret
}
"#,
        ),
        (
            "array_set_retained",
            r#"
func @bad(%x: ref N, %a: [ref N]) -> void {
entry:
  br lp(%x)
lp(%p: borrow ref N):
  %i: i32 = const 0
  retain %p
  array.set %a, %i, %p
  ret
}
"#,
        ),
        (
            "array_push_retained",
            r#"
func @bad(%x: ref N, %a: [ref N]) -> void {
entry:
  br lp(%x)
lp(%p: borrow ref N):
  retain %p
  array.push %a, %p
  ret
}
"#,
        ),
        (
            "closure_capture_retained",
            r#"
func @bad(%x: ref N) -> fn() -> i32 {
entry:
  br lp(%x)
lp(%p: borrow ref N):
  retain %p
  %f: fn() -> i32 = closure.new Env @cb(%p)
  ret %f
}
"#,
        ),
        (
            "global_set_retained",
            r#"
func @bad(%x: ref N) -> void {
entry:
  br lp(%x)
lp(%p: borrow ref N):
  retain %p
  %o: ref N? = opt %p
  global.set @g, %o
  ret
}
"#,
        ),
        (
            "ret_unretained",
            r#"
func @bad(%x: ref N) -> ref N {
entry:
  br lp(%x)
lp(%p: borrow ref N):
  ret %p
}
"#,
        ),
        (
            "ret_retained",
            r#"
func @bad(%x: ref N) -> ref N {
entry:
  br lp(%x)
lp(%p: borrow ref N):
  retain %p
  ret %p
}
"#,
        ),
        (
            "call_own_retained",
            r#"
func @bad(%x: ref N) -> void {
entry:
  br lp(%x)
lp(%p: borrow ref N):
  retain %p
  call @take(%p)
  ret
}
"#,
        ),
        (
            "launder_into_owned_block_param",
            r#"
func @bad(%x: ref N) -> ref N {
entry:
  br lp(%x)
lp(%p: borrow ref N):
  retain %p
  br owned_exit(%p)
owned_exit(%q: ref N):
  ret %q
}
"#,
        ),
    ];

    for (name, body) in cases {
        let src = format!(
            r#"oxiir 1
module "esc_{name}"
type N = struct {{ v: i32 }}
type Box = struct {{ n: ref N }}
type Env = closure {{ n: ref N }}
global @g: ref N?
func @cb(%e: ref Env) -> i32 {{
entry:
  %n: ref N = getfield Env.n %e
  %v: i32 = getfield N.v %n
  ret %v
}}
func @take(%n: own ref N) -> void {{
entry:
  release %n
  ret
}}
{body}
"#
        );
        let m = ir(&src);
        let errs = opt::check_module(&m);
        assert!(
            !errs.is_empty(),
            "case `{name}`: expected RC/borrow verifier to reject cursor escape"
        );
    }
}

#[test]
fn rc_verifier_rejects_unprotected_cursor_on_incoming_edge_or_in_loop() {
    let cases = [
        (
            "unprotected_on_one_edge_after_release_owner",
            r#"
func @bad(%a: ref N, %b: own ref N, %c: bool) -> i32 {
entry:
  br_if %c, left(), right()
left:
  br join(%a)
right:
  %nx: ref N? = getfield N.next %b
  %u: ref N = unopt %nx
  release %b
  br join(%u)
join(%p: borrow ref N):
  %v: i32 = getfield N.v %p
  ret %v
}
"#,
        ),
        (
            "unprotected_on_one_edge_after_setfield",
            r#"
func @bad(%a: ref N, %other: own ref N?, %c: bool) -> i32 {
entry:
  br_if %c, left(), right()
left:
  br join(%a)
right:
  %nx: ref N? = getfield N.next %a
  %u: ref N = unopt %nx
  setfield N.next %a, %other
  br join(%u)
join(%p: borrow ref N):
  %v: i32 = getfield N.v %p
  ret %v
}
"#,
        ),
        (
            "dead_owned_local_on_entry",
            r#"
func @bad() -> i32 {
entry:
  %a: ref N = alloc N
  release %a
  br join(%a)
join(%p: borrow ref N):
  %v: i32 = getfield N.v %p
  ret %v
}
"#,
        ),
        (
            "uninit_passed_to_borrowed_param",
            r#"
func @bad() -> i32 {
entry:
  %a: ref N = uninit
  br join(%a)
join(%p: borrow ref N):
  %v: i32 = getfield N.v %p
  ret %v
}
"#,
        ),
        (
            "dropped_inside_loop_before_backedge",
            r#"
func @bad(%x: ref N?, %other: own ref N?) -> i32 {
entry:
  br lp(%x)
lp(%p: borrow ref N?):
  %dn: bool = is_null %p
  br_if %dn, done(), body()
body:
  %u: ref N = unopt %p
  %nx: ref N? = getfield N.next %u
  setfield N.next %u, %other
  br lp(%nx)
done:
  ret 0
}
"#,
        ),
        (
            "dropping_call_inside_loop_before_use",
            r#"
func @drop_n(%n: own ref N) -> void {
entry:
  release %n
  ret
}
func @bad(%x: ref N?, %victim: own ref N) -> i32 {
entry:
  br lp(%x)
lp(%p: borrow ref N?):
  call @drop_n(%victim)
  %dn: bool = is_null %p
  ret 0
}
"#,
        ),
        (
            "owner_released_inside_loop_before_backedge",
            r#"
func @bad(%c: bool) -> i32 {
entry:
  %x: ref N = alloc N
  %nl: ref N? = null
  setfield.init N.next %x, %nl
  br lp(%x)
lp(%p: borrow ref N):
  %v: i32 = getfield N.v %p
  release %x
  br_if %c, lp(%p), exit()
exit:
  ret %v
}
"#,
        ),
        (
            "is_unique_on_cursor_type_inside_loop",
            r#"
func @bad(%x: ref N) -> bool {
entry:
  br lp(%x)
lp(%p: borrow ref N):
  %u: bool = is_unique %p
  br_if %u, lp(%p), exit()
exit:
  ret %u
}
"#,
        ),
    ];

    for (name, body) in cases {
        let fixed_body = body.replace("ret 0", "%z: i32 = const 0\n  ret %z");
        let src = format!(
            r#"oxiir 1
module "unprot_{name}"
type N = struct {{ v: i32, next: ref N? }}
{fixed_body}
"#
        );
        let m = ir(&src);
        let errs = opt::check_module(&m);
        assert!(
            !errs.is_empty(),
            "case `{name}`: expected RC/borrow verifier to reject unprotected cursor"
        );
    }
}

// ------------------------------------------------------------------ 3. Optimizer positive & negative tests

#[test]
fn opt_infers_cursor_for_list_walk_and_disjoint_calls() {
    let mut m = ir(r#"oxiir 1
module "pos_cursor"

type Node = struct { v: i32, next: ref Node? }
type Other = struct { s: str }

func @read_val(%n: ref Node) -> i32 {
entry:
  %v: i32 = getfield Node.val %n
  ret %v
}

func @drop_other(%o: own ref Other) -> void {
entry:
  release %o
  ret
}

func @sum_list(%head: ref Node?, %o: own ref Other) -> i32 {
entry:
  retain %head
  %z: i32 = const 0
  br lp(%head, %z)
lp(%cur: ref Node?, %acc: i32):
  %dn: bool = is_null %cur
  br_if %dn, exit(%cur, %acc), body()
body:
  %u: ref Node = unopt %cur
  %v: i32 = getfield Node.v %u
  %acc2: i32 = add %acc, %v
  %nx: ref Node? = getfield Node.next %u
  retain %nx
  release %cur
  br lp(%nx, %acc2)
exit(%ecur: ref Node?, %res: i32):
  release %ecur
  call @drop_other(%o)
  ret %res
}
"#
    .replace("Node.val", "Node.v")
    .as_str());

    let st = opt::optimize(&mut m, 1);
    assert_eq!(st.funcs_skipped, 0);
    assert!(st.borrowed_block_params >= 2, "expected cursors inferred: {st:?}");
    assert_eq!(opt::check_module(&m), [] as [String; 0]);
    assert_eq!(verify_ok(&m), Ok(()));
    assert_eq!(opt::count_rc(&m), (0, 1), "{}", print_module(&m)); // only `release %o` in @drop_other remains!
}

#[test]
fn opt_keeps_owned_when_loop_mutates_or_drops_or_escapes() {
    let cases = [
        (
            "mutates_next_in_loop",
            r#"
func @f(%head: ref Node?, %other: ref Node?) -> i32 {
entry:
  retain %head
  br lp(%head)
lp(%cur: ref Node?):
  %dn: bool = is_null %cur
  br_if %dn, exit(%cur), body()
body:
  %u: ref Node = unopt %cur
  %nx: ref Node? = getfield Node.next %u
  retain %nx
  retain %other
  setfield Node.next %u, %other
  release %cur
  br lp(%nx)
exit(%ecur: ref Node?):
  release %ecur
  %z: i32 = const 0
  ret %z
}
"#,
        ),
        (
            "calls_dropper_in_loop",
            r#"
func @drop_n(%n: own ref Node) -> void {
entry:
  release %n
  ret
}
func @f(%head: ref Node?) -> i32 {
entry:
  retain %head
  br lp(%head)
lp(%cur: ref Node?):
  %dn: bool = is_null %cur
  br_if %dn, exit(%cur), body()
body:
  %tmp: ref Node = alloc Node
  %nl: ref Node? = null
  setfield.init Node.next %tmp, %nl
  call @drop_n(%tmp)
  %u: ref Node = unopt %cur
  %nx: ref Node? = getfield Node.next %u
  retain %nx
  release %cur
  br lp(%nx)
exit(%ecur: ref Node?):
  release %ecur
  %z: i32 = const 0
  ret %z
}
"#,
        ),
        (
            "escapes_into_array",
            r#"
func @f(%head: ref Node?, %arr: [ref Node?]) -> i32 {
entry:
  retain %head
  br lp(%head)
lp(%cur: ref Node?):
  %dn: bool = is_null %cur
  br_if %dn, exit(%cur), body()
body:
  retain %cur
  array.push %arr, %cur
  %u: ref Node = unopt %cur
  %nx: ref Node? = getfield Node.next %u
  retain %nx
  release %cur
  br lp(%nx)
exit(%ecur: ref Node?):
  release %ecur
  %z: i32 = const 0
  ret %z
}
"#,
        ),
        (
            "returned_from_func",
            r#"
func @f(%head: ref Node?) -> ref Node? {
entry:
  retain %head
  br lp(%head)
lp(%cur: ref Node?):
  %dn: bool = is_null %cur
  br_if %dn, exit(%cur), body()
body:
  %u: ref Node = unopt %cur
  %v: i32 = getfield Node.v %u
  %z: i32 = const 0
  %hit: bool = eq %v, %z
  br_if %hit, ret_cur(), step()
ret_cur:
  ret %cur
step:
  %nx: ref Node? = getfield Node.next %u
  retain %nx
  release %cur
  br lp(%nx)
exit(%ecur: ref Node?):
  ret %ecur
}
"#,
        ),
        (
            "owned_list_without_outer_owner",
            r#"
func @f() -> i32 {
entry:
  %head: ref Node = alloc Node
  %nl: ref Node? = null
  setfield.init Node.next %head, %nl
  %ho: ref Node? = opt %head
  br lp(%ho)
lp(%cur: ref Node?):
  %dn: bool = is_null %cur
  br_if %dn, exit(%cur), body()
body:
  %u: ref Node = unopt %cur
  %nx: ref Node? = getfield Node.next %u
  retain %nx
  release %cur
  br lp(%nx)
exit(%ecur: ref Node?):
  release %ecur
  %z: i32 = const 0
  ret %z
}
"#,
        ),
    ];

    for (name, body) in cases {
        let src = format!(
            r#"oxiir 1
module "neg_{name}"
type Node = struct {{ v: i32, next: ref Node? }}
{body}
"#
        );
        let mut m = ir(&src);
        let st = opt::optimize(&mut m, 1);
        assert_eq!(st.funcs_skipped, 0, "{name}: {st:?}");
        assert_eq!(
            st.borrowed_block_params, 0,
            "{name}: must NOT infer cursor:\n{}",
            print_module(&m)
        );
        assert_eq!(opt::check_module(&m), [] as [String; 0], "{name}");
    }
}
