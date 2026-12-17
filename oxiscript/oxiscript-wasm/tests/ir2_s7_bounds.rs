#![allow(clippy::pedantic, clippy::nursery)]
//! Stage 8.IR2 slice S7: what the Wasm backend does with bounds facts and the overflow fact (spec 6.2 J3, F-9). The
//! same module with and without its facts gives the same result or the same trap at the same call, never costs more
//! fuel, and compiles to fewer checks (`erasure_counts`).
mod common;
use common::*;
use oxiscript_ir::parse_module;
use oxiscript_runtime::Value;
use oxiscript_wasm::erase::erasure_counts;

const HDR: &str = "oxiir 2\nmodule \"t\"\n";

fn module(body: &str) -> oxiscript_ir::Module {
    let m = parse_module(&format!("{HDR}{body}")).unwrap_or_else(|e| panic!("{e}\n{body}"));
    assert_eq!(oxiscript_ir::verify(&m), vec![], "{body}");
    m
}

/// The module without its facts: refined types and `refine` lines removed, their results renamed to the operand.
fn plain(body: &str) -> String {
    let mut out = Vec::new();
    for l in body.lines() {
        if l.contains(" = refine ") {
            continue;
        }
        let mut l = l.to_string();
        while let Some(a) = l.find("!{") {
            let Some(b) = l[a..].find('}') else { break };
            l.replace_range(a..a + b + 1, "");
        }
        out.push(l.replace("%jn", "%j").replace("%j2n", "%j2").replace("%dn", "%d").replace("%j4n", "%j4").replace("%v12n", "%v12"));
    }
    out.join("\n")
}

fn run(m: &oxiscript_ir::Module, arg: i32) -> (Result<String, String>, u64) {
    let h = host();
    let mut rt = instantiate(&h, &build(m));
    let r = rt.call_export("f", &[Value::I32(arg)]).map(|v| format!("{v:?}")).map_err(|e| format!("{e:?}"));
    // the trap record carries the fuel used so far, which is lower with the facts: compare the trap itself
    let r = r.map_err(|e| e.split(", fuel_used").next().unwrap_or_default().to_string());
    (r, rt.last_fuel_used())
}

/// A counting loop of width `$t` up to its maximum `$max` (the counter stays below the bound, so `j + 1` cannot
/// overflow): the overflow test of the increment is dropped, the result and the fuel are those of the plain loop.
fn counting(t: &str, max: &str) -> String {
    format!(
        "export func @f(%k: i32) -> i32 {{
entry0:
  %m: {t} = const {max}
  %z: {t} = const 0
  %acc: i32 = const 0
  br head(%z, %acc)
head(%j: {t}!{{ge(0)}}, %a: i32):
  %c: bool = lt %j, %m
  br_if %c, body(), out(%a)
out(%r: i32):
  ret %r
body:
  %jn: {t}!{{lt(%m), ge(0)}} = refine %j {{lt(%m), ge(0)}}
  %one: {t} = const 1
  %j2: {t} = add %jn, %one
  %j2n: {t}!{{ge(0)}} = refine %j2 {{ge(0)}}
  %two: i32 = const 2
  %a2: i32 = add %a, %two
  br head(%j2n, %a2)
}}
"
    )
}

#[test]
fn the_increment_of_a_bounded_counter_loses_its_overflow_test_at_every_width() {
    for (t, max) in [("i8", "127"), ("u8", "255"), ("i16", "32767"), ("u16", "65535"), ("i32", "2000"), ("u32", "2000"), ("i64", "2000"), ("u64", "2000")] {
        let src = counting(t, max);
        let (with, without) = (module(&src), module(&plain(&src)));
        let (cw, cwo) = (erasure_counts(&with), erasure_counts(&without));
        assert!(cw.adds_unchecked > cwo.adds_unchecked, "{t}: {cw:?} against {cwo:?}");
        let (a, b) = (run(&with, 0), run(&without, 0));
        assert_eq!(a.0, b.0, "{t}");
        assert!(a.1 <= b.1, "{t}: fuel {} with the fact, {} without", a.1, b.1);
        assert!(a.1 < b.1, "{t}: the removed test should save fuel on {} iterations", max);
    }
}

/// `j <= max` gives no `lt` fact: the increment keeps its test and traps at the same call with and without the other
/// loop's facts (an `i8` counter reaching 127 + 1).
#[test]
fn an_unbounded_increment_keeps_its_trap() {
    let src = "export func @f(%k: i32) -> i32 {
entry0:
  %m: i8 = const 127
  %z: i8 = const 0
  br head(%z)
head(%j: i8):
  %c: bool = le %j, %m
  br_if %c, body(), out()
out():
  %r: i32 = const 1
  ret %r
body:
  %one: i8 = const 1
  %j2: i8 = add %j, %one
  br head(%j2)
}
";
    let m = module(src);
    assert_eq!(erasure_counts(&m).adds_unchecked, 0);
    let (r, _) = run(&m, 0);
    assert!(r.is_err(), "an i8 counter running to 128 traps: {r:?}");
}

const ADD_INTO: &str = "func @addInto(%p0: [i32], %p1: [i32]) -> void {
entry0:
  %v2: i32 = const 0
  %v3: i32 = array.len %p0
  br join1(%v2)
join1(%j4: i32!{ge(0)}):
  %v7: bool = lt %j4, %v3
  br_if %v7, body5(), join2()
join2():
  ret
join3(%j6: i32!{lt(%v3), ge(0)}):
  %v11: i32 = const 1
  %v12: i32 = add %j6, %v11
  %v12n: i32!{ge(0)} = refine %v12 {ge(0)}
  br join1(%v12n)
body5:
  %j4n: i32!{lt(%v3), ge(0), inbounds(%p0)} = refine %j4 {lt(%v3), ge(0), inbounds(%p0)}
  %v8: i32 = array.get %p0, %j4n
  %v9: i32 = array.get %p1, %j4
  %v10: i32 = add %v8, %v9
  array.set %p0, %j4n, %v10
  br join3(%j4n)
}
export func @f(%k: i32) -> i32 {
entry0:
  %four: i32 = const 4
  %d: [i32] = array.new %four
  %s: [i32] = array.new %k
  call @addInto(%d, %s)
  release %d
  release %s
  %r: i32 = const 7
  ret %r
}
";

/// `dst` is 4 long; `src` has `k` elements. The access of `dst` is unchecked, the access of `src` keeps its check and
/// traps when `src` is shorter (same trap, same call, with and without the facts).
#[test]
fn the_other_array_keeps_its_check_and_traps_the_same() {
    let with = module(ADD_INTO);
    let without = module(&plain(ADD_INTO));
    let c = erasure_counts(&with);
    assert_eq!((c.gets_unchecked, c.sets_unchecked, c.gets, c.sets), (1, 1, 2, 1), "{c:?}");
    for k in [0, 1, 3, 4, 5, 9] {
        let (a, b) = (run(&with, k), run(&without, k));
        assert_eq!(a.0, b.0, "k = {k}");
        assert!(a.1 <= b.1, "k = {k}: fuel {} with the facts, {} without", a.1, b.1);
        assert_eq!(a.0.is_err(), k < 4, "k = {k}: {:?}", a.0);
    }
}

/// F-9 mutation: `x < k` with `k` above the largest value of the type says nothing about `x`, so `x + 1` keeps its test
/// (an `i8` 127 carrying `lt(1000)` still overflows); with `k` inside the range the test goes.
#[test]
fn a_bound_above_the_type_maximum_does_not_remove_the_overflow_test() {
    let src = |k: &str| {
        format!(
            "export func @f(%k: i32) -> i32 {{
entry0:
  %x: i8 = const 127
  %r: i8!{{lt({k})}} = refine %x {{lt({k})}}
  %one: i8 = const 1
  %y: i8 = add %r, %one
  %z: i32 = const 0
  ret %z
}}
"
        )
    };
    let too_big = parse_module(&format!("{HDR}{}", src("1000"))).unwrap_or_else(|e| panic!("{e}"));
    if oxiscript_ir::verify(&too_big).is_empty() {
        assert_eq!(erasure_counts(&too_big).adds_unchecked, 0);
        assert!(run(&too_big, 0).0.is_err(), "127 + 1 overflows an i8");
    }
    // 100 is not a fact of the constant 127: the verifier refuses it, so there is no module to compile
    assert!(!oxiscript_ir::verify(&parse_module(&format!("{HDR}{}", src("100"))).unwrap()).is_empty());
}

/// F-9 across widths: `lt(%n)` with `%n` an `i32` on an `i8` operand. Either the verifier refuses the fact (V-TYPE) or
/// the overflow test stays; it must never be dropped for the `i8` `127 + 1`.
#[test]
fn a_bound_of_a_wider_type_does_not_remove_the_overflow_test() {
    let src = "export func @f(%k: i32) -> i32 {
entry0:
  %x: i8 = const 127
  %n: i32 = const 1000
  %r: i8!{lt(%n)} = refine %x {lt(%n)}
  %one: i8 = const 1
  %y: i8 = add %r, %one
  %z: i32 = const 0
  ret %z
}
";
    let m = parse_module(&format!("{HDR}{src}")).unwrap_or_else(|e| panic!("{e}"));
    if oxiscript_ir::verify(&m).is_empty() {
        assert_eq!(erasure_counts(&m).adds_unchecked, 0);
        assert!(run(&m, 0).0.is_err(), "127 + 1 overflows an i8");
    }
}
