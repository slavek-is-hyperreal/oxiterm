//! Stage 8.2b, task T7: forged-meter refusal for the new call-site shapes (`CallClass::Leaf` / `Free`),
//! and an exactness check of `strip` on modules with a start function and element expressions.
//!
//! Method: print an instrumented module as text, edit the text, re-assemble, and require `verify` to refuse
//! it. Every forgery below is something a hostile `.wasm` could carry; `verify` accepts only byte-identical
//! meter output, so each must be `Err`.
#![allow(clippy::pedantic)]

use oxiscript_wasm::meter::{call_classes, instrument, strip, verify, CallClass};

/// `f` (0): branch-free leaf, `h` (1): leaf with a branch, `n` (2): calls `f`, `g` (3): calls all three.
fn base(extra_exports: &str, extra: &str, f_body: &str, h_body: &str) -> String {
    format!(
        r#"(module
  (global $g (mut i32) (i32.const 0))
  (func $f (param i32) (result i32) {f_body})
  (func $h (param i32) (result i32) {h_body})
  (func $n (param i32) (result i32) local.get 0 call $f)
  (func $g (export "g") (param i32) (result i32) local.get 0 call $f call $h call $n)
  {extra_exports}
  {extra}
)"#
    )
}

const F_PLAIN: &str = "local.get 0 i32.const 1 i32.add";
const H_PLAIN: &str = "local.get 0 if (result i32) i32.const 1 else i32.const 2 end";

fn wasm(src: &str) -> Vec<u8> {
    wat::parse_str(src).unwrap_or_else(|e| panic!("wat: {e}\n{src}"))
}

fn text(bytes: &[u8]) -> String {
    wasmprinter::print_bytes(bytes).expect("print")
}

/// `(start, end)` line ranges of the `(func ...)` items of printed text.
fn func_blocks(t: &str) -> Vec<(usize, usize)> {
    let lines: Vec<&str> = t.lines().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if lines[i].starts_with("  (func ") {
            let mut depth = 0i32;
            let mut j = i;
            loop {
                depth += lines[j].matches('(').count() as i32 - lines[j].matches(')').count() as i32;
                if depth <= 0 {
                    break;
                }
                j += 1;
            }
            out.push((i, j));
            i = j;
        }
        i += 1;
    }
    out
}

/// `dst` with its `k`-th function replaced by the `j`-th function of `src`.
fn swap(dst: &str, k: usize, src: &str, j: usize) -> Vec<u8> {
    let (db, sb) = (func_blocks(dst), func_blocks(src));
    let dl: Vec<&str> = dst.lines().collect();
    let sl: Vec<&str> = src.lines().collect();
    let mut out: Vec<&str> = dl[..db[k].0].to_vec();
    out.extend_from_slice(&sl[sb[j].0..=sb[j].1]);
    out.extend_from_slice(&dl[db[k].1 + 1..]);
    wat::parse_str(out.join("\n")).expect("re-assemble")
}

fn classes(plain: &[u8]) -> Vec<CallClass> {
    call_classes(plain).unwrap().1
}

#[test]
fn classes_are_what_the_tests_assume() {
    let c = classes(&wasm(&base("", "", F_PLAIN, H_PLAIN)));
    assert!(matches!(c[0], CallClass::Free(_)), "{c:?}");
    assert_eq!(c[1], CallClass::Leaf);
    assert_eq!(c[2], CallClass::Normal);
    assert_eq!(c[3], CallClass::Normal);
    // C = ops (local.get, i32.const, i32.add = 3) + 0 locals
    assert_eq!(c[0], CallClass::Free(3));
}

#[test]
fn genuine_output_verifies_and_strips_exactly() {
    let plain = wasm(&base("", "", F_PLAIN, H_PLAIN));
    let m = instrument(&plain).unwrap();
    verify(&m).unwrap();
    assert!(strip(&m).unwrap() == plain);
    // the text round trip the forgeries below rely on is itself faithful
    verify(&wasm(&text(&m))).expect("text round trip of genuine output");
}

/// Charging one unit too little (or too many) for a free leaf, or anywhere else, is refused: every
/// `i64.const` of every instrumented body is bumped by one in both directions.
#[test]
fn a_changed_charge_is_refused_everywhere() {
    let m = instrument(&wasm(&base("", "", F_PLAIN, H_PLAIN))).unwrap();
    let t = text(&m);
    let mut n = 0;
    for (k, line) in t.lines().enumerate() {
        let tr = line.trim();
        let Some(v) = tr.strip_prefix("i64.const ") else { continue };
        if !line.starts_with("    ") {
            continue; // not inside a function (global initialisers are printed on one line)
        }
        let Ok(v) = v.parse::<i64>() else { continue };
        for d in [-1i64, 1] {
            let mut lines: Vec<String> = t.lines().map(str::to_string).collect();
            lines[k] = line.replace(&format!("i64.const {v}"), &format!("i64.const {}", v.wrapping_add(d)));
            let forged = wasm(&lines.join("\n"));
            assert!(verify(&forged).is_err(), "line {k} `{tr}` {d:+} was accepted");
            n += 1;
        }
    }
    assert!(n >= 8, "only {n} charges found");
}

#[test]
fn a_non_leaf_body_left_uninstrumented_is_refused() {
    let plain_t = text(&wasm(&base("", "", F_PLAIN, H_PLAIN)));
    let m_t = text(&instrument(&wasm(&base("", "", F_PLAIN, H_PLAIN))).unwrap());
    for k in [1, 2, 3] {
        let forged = swap(&m_t, k, &plain_t, k);
        assert!(verify(&forged).is_err(), "function {k} left plain was accepted");
    }
    // swapping the free leaf for its plain self changes nothing: still genuine
    verify(&swap(&m_t, 0, &plain_t, 0)).expect("a free leaf is its plain self");
}

#[test]
fn a_leaf_form_call_site_for_a_non_leaf_callee_is_refused() {
    // In `h_calls` the callee `h` makes a call: `g` must meter that call in the full form.
    let genuine = text(&instrument(&wasm(&base("", "", F_PLAIN, H_PLAIN))).unwrap());
    let h_calls = base("", "", F_PLAIN, "local.get 0 call $n");
    let m3 = text(&instrument(&wasm(&h_calls)).unwrap());
    verify(&wasm(&m3)).unwrap();
    let forged = swap(&m3, 3, &genuine, 3);
    assert!(verify(&forged).is_err(), "Leaf-form call to a non-leaf accepted");
}

#[test]
fn an_entry_point_emitted_as_free_is_refused() {
    let variants = [
        ("export", r#"(export "f" (func $f))"#, ""),
        ("table", "", "(table 1 funcref) (elem (i32.const 0) $f)"),
        ("ref.func", "", "(elem declare func $f) (func $r (result funcref) ref.func $f)"),
    ];
    let free_g = text(&instrument(&wasm(&base("", "", F_PLAIN, H_PLAIN))).unwrap());
    for (what, exp, extra) in variants {
        let src = base(exp, extra, F_PLAIN, H_PLAIN);
        let plain = wasm(&src);
        assert_eq!(classes(&plain)[0], CallClass::Leaf, "{what}: an entry point is never free");
        let m = text(&instrument(&plain).unwrap());
        verify(&wasm(&m)).unwrap();
        // the caller charges f's cost inline and calls it bare ...
        assert!(verify(&swap(&m, 3, &free_g, 3)).is_err(), "{what}: free-form caller accepted");
        // ... and the body itself is left plain
        assert!(verify(&swap(&m, 0, &text(&plain), 0)).is_err(), "{what}: plain entry point accepted");
    }
}

#[test]
fn a_free_leaf_that_grows_a_global_set_or_a_loop_is_refused() {
    let genuine = text(&instrument(&wasm(&base("", "", F_PLAIN, H_PLAIN))).unwrap());
    for (what, body) in [
        ("global.set", "local.get 0 global.set $g local.get 0"),
        ("loop", "(loop $l (br_if $l (i32.const 0))) local.get 0"),
        ("branch", "local.get 0 if (result i32) i32.const 1 else i32.const 2 end"),
    ] {
        let evil = text(&wasm(&base("", "", body, H_PLAIN)));
        let forged = swap(&genuine, 0, &evil, 0);
        assert!(verify(&forged).is_err(), "{what}: accepted as a free leaf");
    }
}

/// `strip` of a module with a start function and element segments with expressions gives the input back.
#[test]
fn strip_is_exact_with_start_and_element_expressions() {
    let src = r#"(module
  (table 4 funcref)
  (elem (i32.const 0) funcref (item (ref.func $a)) (item (ref.null func)))
  (elem declare func $b)
  (func $a (param i32) (result i32) local.get 0)
  (func $b (result i32) i32.const 7)
  (func $s call $b drop)
  (func $c (export "c") (param i32) (result i32) local.get 0 call $a call $b i32.add)
  (start $s)
)"#;
    let plain = wasm(src);
    let c = classes(&plain);
    assert_eq!(c[0], CallClass::Leaf, "in an element segment: {c:?}");
    assert_eq!(c[1], CallClass::Leaf, "ref.func in a declarative element segment: {c:?}");
    assert_eq!(c[2], CallClass::Normal, "start function calls: {c:?}");
    let m = instrument(&plain).unwrap();
    verify(&m).unwrap();
    let back = strip(&m).unwrap();
    assert!(back == plain, "strip did not return the input byte for byte");
}

// ---- documented behaviour change of `CallClass::Free` -------------------------------------------------
//
// A free leaf is charged in the caller's segment, before it runs, and the caller does not sync its cached
// budget into `oxi_budget` before a bare call. So (1) a trap inside the leaf leaves `oxi_budget` at the
// caller's last synced value (the leaf's cost and the caller's segment since that sync are not subtracted),
// and (2) a caller that cannot afford the leaf runs out of fuel before the leaf's first store.

const LEAF_SRC: &str = r#"(module
  (memory (export "memory") 1)
  (func $f (param i32) (result i32) i32.const 0 i32.const 7 i32.store i32.const 100 local.get 0 i32.div_s)
  (func $c (export "c") (param i32) (result i32) local.get 0 i32.const 1 i32.add call $f))"#;

struct Run {
    trap: Option<wasmi::TrapCode>,
    budget: i64,
    mem0: u32,
}

fn run_c(wasm: &[u8], budget: i64, arg: i32) -> Run {
    let mut cfg = wasmi::Config::default();
    cfg.consume_fuel(true);
    let engine = wasmi::Engine::new(&cfg);
    let module = wasmi::Module::new(&engine, wasm).unwrap();
    let mut store = wasmi::Store::new(&engine, ());
    store.set_fuel(1_000_000).unwrap();
    let inst = wasmi::Linker::new(&engine).instantiate_and_start(&mut store, &module).unwrap();
    let b = inst.get_global(&store, oxiscript_abi::exports::BUDGET).unwrap();
    b.set(&mut store, wasmi::Val::I64(budget)).unwrap();
    let r = inst.get_typed_func::<i32, i32>(&store, "c").unwrap().call(&mut store, arg);
    let mut buf = [0u8; 4];
    inst.get_memory(&store, "memory").unwrap().read(&store, 0, &mut buf).unwrap();
    Run { trap: r.err().and_then(|e| e.as_trap_code()), budget: b.get(&store).i64().unwrap(), mem0: u32::from_le_bytes(buf) }
}

#[test]
fn a_trap_inside_a_free_leaf_reports_the_callers_last_synced_budget() {
    let plain = wasm(LEAF_SRC);
    let c = classes(&plain);
    assert!(matches!(c[0], CallClass::Free(_)), "{c:?}");
    let m = instrument(&plain).unwrap();
    verify(&m).unwrap();
    // c(-1): the leaf divides 100 by 0 (arg 0 after +1) and traps after its store.
    let r = run_c(&m, 1000, -1);
    assert_eq!(r.trap, Some(wasmi::TrapCode::IntegerDivisionByZero));
    assert_eq!(r.budget, 1000, "nothing subtracted: the caller never synced before the bare call");
    assert_eq!(r.mem0, 7, "the leaf did run up to the trap");
    // out-of-bounds load in a leaf: same rule
    let oob = wasm(r#"(module (memory (export "memory") 1)
      (func $f (param i32) (result i32) local.get 0 i32.const 65536 i32.add i32.load)
      (func $c (export "c") (param i32) (result i32) local.get 0 call $f))"#);
    assert!(matches!(classes(&oob)[0], CallClass::Free(_)));
    let r = run_c(&instrument(&oob).unwrap(), 1000, 0);
    assert_eq!(r.trap, Some(wasmi::TrapCode::MemoryOutOfBounds));
    assert_eq!(r.budget, 1000);
}

#[test]
fn a_free_leaf_runs_out_of_fuel_before_its_stores() {
    let m = instrument(&wasm(LEAF_SRC)).unwrap();
    // Affordable: the leaf runs, stores, then divides (arg 5 -> 6, no trap).
    let ok = run_c(&m, 1000, 5);
    assert_eq!(ok.trap, None);
    assert_eq!(ok.mem0, 7);
    assert!(ok.budget < 1000 && ok.budget > 0, "{}", ok.budget);
    // Not affordable: the caller's segment includes the leaf's cost, so the guard fires before the call.
    let r = run_c(&m, 3, 5);
    assert_eq!(r.trap, Some(wasmi::TrapCode::UnreachableCodeReached));
    assert_eq!(r.mem0, 0, "the leaf's store never happened");
    assert_eq!(r.budget, -1);
}
