#![allow(clippy::doc_markdown, clippy::too_many_lines, clippy::needless_raw_string_hashes)]
//! BAD ACTOR 8.Perf.2d (round 1): negative and positive IR-level tests for the cursor rules of
//! the static RC/borrow model (`opt::check_func`) and for cursor inference (`opt::optimize`).
//! Finding ids refer to `docs/stages/8.Perf/bad-actor-perf2d.md`.

use oxiscript_ir::{opt, parse_module, print_module, verify_ok, Module};

const TYPES: &str = r#"oxiir 1
module "ba2d"

type N = struct { v: i32, next: ref N? }
type Holder = struct { head: ref N? }
type Other = struct { s: str }

func @clear(%h: ref Holder, %n: ref N) -> i32 {
entry:
  %z: ref N? = null
  setfield Holder.head %h, %z
  %v: i32 = getfield N.v %n
  ret %v
}

func @read(%n: ref N) -> i32 {
entry:
  %v: i32 = getfield N.v %n
  ret %v
}

func @drop_other(%o: own ref Other) -> void {
entry:
  release %o
  ret
}
"#;

fn ir(body: &str) -> Module {
    let src = format!("{TYPES}\n{body}");
    let m = parse_module(&src).unwrap_or_else(|e| panic!("parse failed: {e}\n{src}"));
    verify_ok(&m).unwrap_or_else(|e| panic!("verify failed: {e}\n{src}"));
    m
}

/// BA-P2d-01: a cursor passed as a borrowed argument to a call that can drop its referent.
#[test]
fn ba_p2d_01_checker_rejects_cursor_passed_to_dropping_call() {
    let m = ir(r#"
func @bad(%h: ref Holder) -> i32 {
entry:
  %hd: ref N? = getfield Holder.head %h
  br lp(%hd)
lp(%p: borrow ref N?):
  %dn: bool = is_null %p
  br_if %dn, done(), body()
body:
  %u: ref N = unopt %p
  %r: i32 = call @clear(%h, %u)
  ret %r
done:
  %z: i32 = const 0
  ret %z
}
"#);
    let errs = opt::check_module(&m);
    assert!(
        errs.iter().any(|e| e.contains("passed to a call that can drop it")),
        "{errs:?}"
    );

    // the same cursor passed to a call that cannot drop an `N` is fine
    let ok = ir(r#"
func @good(%h: ref Holder) -> i32 {
entry:
  %hd: ref N? = getfield Holder.head %h
  br lp(%hd)
lp(%p: borrow ref N?):
  %dn: bool = is_null %p
  br_if %dn, done(), body()
body:
  %u: ref N = unopt %p
  %r: i32 = call @read(%u)
  %nx: ref N? = getfield N.next %u
  br lp(%nx)
done:
  %z: i32 = const 0
  ret %z
}
"#);
    assert_eq!(opt::check_module(&ok), [] as [String; 0]);

    // and a cursor with a count of its own (retained around the call) is fine too
    let retained = ir(r#"
func @good2(%h: ref Holder) -> i32 {
entry:
  %hd: ref N? = getfield Holder.head %h
  br lp(%hd)
lp(%p: borrow ref N?):
  %dn: bool = is_null %p
  br_if %dn, done(), body()
body:
  %u: ref N = unopt %p
  retain %u
  %r: i32 = call @clear(%h, %u)
  release %u
  ret %r
done:
  %z: i32 = const 0
  ret %z
}
"#);
    assert_eq!(opt::check_module(&retained), [] as [String; 0]);
}

/// BA-P2d-02: a field loaded from a cursor (`%nx = getfield N.next %u`) passed uncounted to a
/// dropping call, then `ret` (no back edge re-checks it): the model accepted it.
#[test]
fn ba_p2d_02_checker_rejects_field_of_cursor_passed_to_dropping_call() {
    let m = ir(r#"
func @bad(%h: ref Holder) -> i32 {
entry:
  %hd: ref N? = getfield Holder.head %h
  br lp(%hd)
lp(%p: borrow ref N?):
  %dn: bool = is_null %p
  br_if %dn, done(), body()
body:
  %u: ref N = unopt %p
  %nx: ref N? = getfield N.next %u
  %nn: bool = is_null %nx
  br_if %nn, done(), hit()
hit:
  %w: ref N = unopt %nx
  %r: i32 = call @clear(%h, %w)
  ret %r
done:
  %z: i32 = const 0
  ret %z
}
"#);
    let errs = opt::check_module(&m);
    assert!(
        errs.iter().any(|e| e.contains("%nx passed to a call that can drop it")),
        "{errs:?}"
    );
}

/// BA-P2d-01: a cursor passed to a closure call (which can run anything).
#[test]
fn ba_p2d_01_checker_rejects_cursor_passed_to_closure_call() {
    let m = ir(r#"
func @bad(%h: ref Holder, %k: fn(ref N) -> i32) -> i32 {
entry:
  %hd: ref N? = getfield Holder.head %h
  br lp(%hd)
lp(%p: borrow ref N?):
  %dn: bool = is_null %p
  br_if %dn, done(), body()
body:
  %u: ref N = unopt %p
  %r: i32 = call_closure %k(%u)
  ret %r
done:
  %z: i32 = const 0
  ret %z
}
"#);
    let errs = opt::check_module(&m);
    assert!(
        errs.iter().any(|e| e.contains("passed to a call that can drop it")),
        "{errs:?}"
    );
}

/// BA-P2d-01: inference must leave the loop owned when the walked cursor reaches a dropping call
/// (the lowering's shape: owned loop parameter, `retain` on every edge, `release` per step).
#[test]
fn ba_p2d_01_inference_keeps_owned_cursor_passed_to_dropping_call() {
    let mut m = ir(r#"
func @walk(%h: ref Holder, %stop: i32) -> i32 {
entry:
  %hd: ref N? = getfield Holder.head %h
  retain %hd
  br lp(%hd)
lp(%cur: ref N?):
  %dn: bool = is_null %cur
  br_if %dn, done(%cur), body()
body:
  %u: ref N = unopt %cur
  %v: i32 = getfield N.v %u
  %hit: bool = eq %v, %stop
  br_if %hit, found(), step()
found:
  %r: i32 = call @clear(%h, %u)
  release %u
  ret %r
step:
  %nx: ref N? = getfield N.next %u
  retain %nx
  release %u
  br lp(%nx)
done(%e: ref N?):
  release %e
  %z: i32 = const 0
  ret %z
}
"#);
    assert_eq!(opt::check_module(&m), [] as [String; 0]);
    let st = opt::optimize(&mut m, 1);
    assert_eq!(opt::check_module(&m), [] as [String; 0], "{}", print_module(&m));
    assert_eq!(st.borrowed_block_params, 0, "{}", print_module(&m));
}
