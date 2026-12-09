#![allow(clippy::pedantic)]
//! BAD ACTOR round 2, stage 8.2b part 2: `meter::strip` and `meter::verify` of the `fuel: on|off` scheme (D-50), without
//! the w2c2 toolchain. Report: `docs/stages/8.2b/bad-actor-slice2-r2.md`.
//!
//! `fuel: off` native builds strip a compiled (instrumented) module; `fuel: on` builds accept only modules that are
//! exactly the meter's output. Strip must remove exactly what the meter added (not more, not less), and a module that
//! touches the counters itself must never verify.

mod common;

use common::*;
use oxiscript_ir::parse_module;
use oxiscript_wasm::{compile, CompileOptions, RuntimeMode};

/// Loops, a call in a loop (cached depth), recursion, a call outside loops, division (a trap path).
const PROGRAM: &str = r#"oxiir 1
module "r2"
func @leaf(%a: i32) -> i32 {
e:
  %one: i32 = const 1
  %r: i32 = add %a, %one
  ret %r
}
export func @rec(%n: i32) -> i32 {
e:
  %z: i32 = const 0
  %done: bool = le %n, %z
  br_if %done, out(%z), more()
more():
  %one: i32 = const 1
  %m: i32 = sub %n, %one
  %r: i32 = call @rec(%m)
  %s: i32 = call @leaf(%r)
  ret %s
out(%v: i32):
  ret %v
}
export func @work(%n: i32) -> i32 {
e:
  %z: i32 = const 0
  %one: i32 = const 1
  br l(%z, %z)
l(%i: i32, %acc: i32):
  %done: bool = ge %i, %n
  br_if %done, exit(%acc), body(%i, %acc)
body(%i2: i32, %acc2: i32):
  %x: i32 = call @leaf(%i2)
  %acc3: i32 = add %acc2, %x
  %i3: i32 = add %i2, %one
  br l(%i3, %acc3)
exit(%out: i32):
  %q: i32 = div %out, %n
  ret %q
}
"#;

fn variants() -> Vec<(String, CompileOptions)> {
    let mut v = Vec::new();
    for opt in [0u8, 1] {
        for rt in [RuntimeMode::Stub, RuntimeMode::Linked] {
            v.push((format!("opt {opt}, {rt:?}"), CompileOptions { opt, runtime: rt, ..opts() }));
        }
    }
    v
}

/// Strip removes exactly what the meter added: the stripped compiled module is byte-identical to the same program
/// compiled without instrumentation (user code, compiler helpers and the linked `oxiscript-rc` alike), at opt 0 and 1.
#[test]
fn probe_strip_restores_the_uninstrumented_module_exactly() {
    let ir = parse_module(PROGRAM).unwrap();
    for (what, o) in variants() {
        let metered = compile(&ir, &CompileOptions { instrument_fuel: true, ..o.clone() }).unwrap_or_else(|e| panic!("{what}: {e}"));
        let plain = compile(&ir, &CompileOptions { instrument_fuel: false, ..o }).unwrap_or_else(|e| panic!("{what}: {e}"));
        oxiscript_wasm::meter::verify(&metered).unwrap_or_else(|e| panic!("{what}: genuine output refused: {e}"));
        let stripped = oxiscript_wasm::meter::strip(&metered).unwrap_or_else(|e| panic!("{what}: strip: {e}"));
        assert!(stripped == plain, "{what}: strip(instrumented) differs from the uninstrumented build ({} vs {} bytes)", stripped.len(), plain.len());
        // and stripping is not a way to launder: the stripped module is no longer meter output
        assert!(oxiscript_wasm::meter::verify(&stripped).is_err(), "{what}: a stripped module verified as metered");
    }
}

/// Index of the global exported as `name`.
fn exported_global(wasm: &[u8], name: &str) -> u32 {
    for p in wasmparser::Parser::new(0).parse_all(wasm) {
        if let wasmparser::Payload::ExportSection(r) = p.unwrap() {
            for e in r {
                let e = e.unwrap();
                if e.name == name && e.kind == wasmparser::ExternalKind::Global {
                    return e.index;
                }
            }
        }
    }
    panic!("no global export {name}");
}

/// A module that writes (or reads) a counter itself is never meter output: user code that resets `oxi_budget`, lowers
/// `oxi_depth` or switches `oxi_unlimited` on must be refused by `verify` (and so by a `fuel: on` build and by the strip
/// of a `fuel: off` build). The edit is made in the text form of genuine output, at the start of an exported function.
#[test]
fn probe_verify_refuses_user_code_that_touches_the_counters() {
    let ir = parse_module(PROGRAM).unwrap();
    let metered = compile(&ir, &CompileOptions { instrument_fuel: true, opt: 1, ..opts() }).unwrap();
    let text = wasmprinter::print_bytes(&metered).unwrap();
    let budget = exported_global(&metered, oxiscript_abi::exports::BUDGET);
    let depth = exported_global(&metered, oxiscript_abi::exports::DEPTH);
    let unlimited = exported_global(&metered, oxiscript_abi::exports::UNLIMITED);
    let injections = [
        ("reset budget", format!("i64.const 4611686018427387903 global.set {budget}")),
        ("lower depth", format!("i32.const 0 global.set {depth}")),
        ("unlimited on", format!("i32.const 1 global.set {unlimited}")),
        ("read budget", format!("global.get {budget} drop")),
    ];
    // the body of `work`: after its `(func (;N;) (type ...) (param i32) (result i32)` header and the locals line
    let anchor = text.find("(export \"work\" (func ").expect("work export");
    let idx: usize = text[anchor..].split("(func ").nth(1).unwrap().split(')').next().unwrap().trim().parse().unwrap();
    let header = format!("(func (;{idx};)");
    let start = text.find(&header).unwrap_or_else(|| panic!("no {header} in the module text"));
    let body_start = start + text[start..].find('\n').unwrap() + 1;
    let after_locals = body_start + if text[body_start..].trim_start().starts_with("(local") { text[body_start..].find('\n').unwrap() + 1 } else { 0 };
    for (what, code) in injections {
        let mut t = text.clone();
        t.insert_str(after_locals, &format!("    {code}\n"));
        let forged = wat::parse_str(&t).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert!(oxiscript_wasm::meter::verify(&forged).is_err(), "{what}: user code touching the counters verified as genuine meter output");
        assert!(oxiscript_wasm::meter::strip(&forged).is_err() || oxiscript_wasm::meter::verify(&forged).is_err(), "{what}");
    }
}

fn wat_abi_module(user: &str) -> Vec<u8> {
    use oxiscript_abi::exports::{ExportKind, EXPORTS};
    let manifest = format!(
        "oxi-manifest 1\\0aabi {}.{}\\0aedition 2026\\0aprofile default\\0a",
        oxiscript_abi::layout::ABI_VERSION >> 16,
        oxiscript_abi::layout::ABI_VERSION & 0xFFFF
    );
    let mut m = String::from("(module\n");
    m.push_str(&format!("  (@custom \"oxi.manifest\" \"{manifest}\")\n"));
    m.push_str(user);
    m.push('\n');
    for spec in EXPORTS {
        match spec.kind {
            ExportKind::Memory => {
                m.push_str("  (memory (export \"memory\") 1)\n");
            }
            ExportKind::Global | ExportKind::MutGlobal => {
                let v = match spec.name {
                    oxiscript_abi::exports::ABI_VERSION => oxiscript_abi::layout::ABI_VERSION,
                    oxiscript_abi::exports::SCRATCH_PTR => 1024,
                    oxiscript_abi::exports::SCRATCH_CAP => 4096,
                    _ => 0,
                };
                let ty = if spec.kind == ExportKind::MutGlobal { "(mut i32)" } else { "i32" };
                m.push_str(&format!("  (global (export \"{}\") {ty} (i32.const {v}))\n", spec.name));
            }
            ExportKind::Func => {
                let p: String = spec.params.iter().map(|t| format!(" {t:?}").to_ascii_lowercase()).collect();
                let r: String = spec.results.iter().map(|t| format!(" {t:?}").to_ascii_lowercase()).collect();
                let ps = if p.is_empty() { String::new() } else { format!(" (param{p})") };
                let rs = if r.is_empty() { String::new() } else { format!(" (result{r})") };
                let body: String = spec.results.iter().map(|t| format!(" ({}.const 0)", format!("{t:?}").to_ascii_lowercase())).collect();
                m.push_str(&format!("  (func (export \"{}\"){ps}{rs} {body})\n", spec.name));
            }
        }
    }
    m.push(')');
    wat::parse_str(&m).unwrap_or_else(|e| panic!("wat: {e}\n{m}"))
}

/// BA-2b2r2-10 (P2): the call-site guard combines `(depth >= 511) | (b < 0)`, so loop-free
/// recursive descent cannot keep descending up to 511 frames after `b` goes negative.
/// Measures entered frames via memory[0] in `wasmi` directly (plus `unlimited_fuel` refill and
/// `call_indirect` strip/verify parity).
#[test]
fn r_loop_free_descent_overrun_is_bounded_to_one_segment() {
    use oxiscript_runtime::{Error, Host, Limits, TrapCause, Value};

    let work80 = "(local.set 0 (i32.add (local.get 0) (i32.const 1)))\n".repeat(80);
    let work80_l1 = "(local.set 1 (i32.add (local.get 1) (i32.const 1)))\n".repeat(80);
    // 1. Direct call recursion (cached depth, single call inside `if`, 80 ops/frame) + indirect call.
    let user = format!(
        "(type $sig (func (param i32) (result i32)))
         (table 1 funcref)
         (elem (i32.const 0) $ind)
         (func $rec (export \"rec\") (param i32) (result i32)
           (i32.store (i32.const 0) (i32.add (i32.load (i32.const 0)) (i32.const 1)))
           {work80}
           (if (i32.lt_u (local.get 0) (i32.const 500000))
             (then (drop (call $rec (local.get 0)))))
           (local.get 0))
         (func $ind (export \"ind\") (type $sig)
           (i32.store (i32.const 0) (i32.add (i32.load (i32.const 0)) (i32.const 1)))
           {work80}
           (if (i32.lt_u (local.get 0) (i32.const 500000))
             (then (drop (call_indirect (type $sig) (local.get 0) (i32.const 0)))))
           (local.get 0))
         (func $fin (export \"fin\") (param i32) (result i32)
           (local i32)
           {work80_l1}
           (if (result i32) (i32.gt_s (local.get 0) (i32.const 0))
             (then (i32.add (call $fin (i32.sub (local.get 0) (i32.const 1))) (i32.const 1)))
             (else (i32.const 0))))"
    );
    let plain = wat_abi_module(&user);
    let wasm = oxiscript_wasm::meter::instrument(&plain).unwrap();
    oxiscript_wasm::meter::verify(&wasm).unwrap();
    assert_eq!(oxiscript_wasm::meter::strip(&wasm).unwrap(), plain);

    let run_wasmi_counted = |module_bytes: &[u8], export: &str, budget: i64| -> (u32, u64, i64) {
        let mut cfg = wasmi::Config::default();
        cfg.consume_fuel(true);
        let engine = wasmi::Engine::new(&cfg);
        let module = wasmi::Module::new(&engine, module_bytes).unwrap();
        let mut store = wasmi::Store::new(&engine, ());
        store.set_fuel(1_000_000).unwrap();
        let linker = wasmi::Linker::new(&engine);
        let inst = linker.instantiate_and_start(&mut store, &module).unwrap();
        let oxi_budget = inst.get_global(&store, oxiscript_abi::exports::BUDGET).unwrap();
        oxi_budget.set(&mut store, wasmi::Val::I64(budget)).unwrap();
        let f = inst.get_typed_func::<i32, i32>(&store, export).unwrap();
        let err = f.call(&mut store, 0).unwrap_err();
        assert!(matches!(err.as_trap_code(), Some(wasmi::TrapCode::UnreachableCodeReached)), "unexpected err: {err:?}");
        let mem = inst.get_memory(&store, "memory").unwrap();
        let mut buf = [0u8; 4];
        mem.read(&store, 0, &mut buf).unwrap();
        let frames = u32::from_le_bytes(buf);
        let wasmi_used = 1_000_000 - store.get_fuel().unwrap();
        let remaining_budget = oxi_budget.get(&store).i64().unwrap();
        (frames, wasmi_used, remaining_budget)
    };

    for export in ["rec", "ind"] {
        let (frames, wasmi_used, remaining) = run_wasmi_counted(&wasm, export, 1000);
        assert_eq!(remaining, -1, "{export}: oxi_budget must be set to -1 on trap");
        assert!(frames <= 4, "{export}: overran past call-site guard: entered {frames} frames (was 511 before fix)");
        assert!(wasmi_used < 10_000, "{export}: wasmi executed {wasmi_used} instructions before trap");
    }

    // 2. Large single segment (just under 32_768) with budget = 1 traps at the very first call site (1 frame, not 511).
    let work_seg = "(local.set 0 (i32.add (local.get 0) (i32.const 1)))\n".repeat(7_500);
    let big_user = format!(
        "(func $rec (export \"rec\") (param i32) (result i32)
           (i32.store (i32.const 0) (i32.add (i32.load (i32.const 0)) (i32.const 1)))
           {work_seg}
           (if (i32.lt_u (local.get 0) (i32.const 500000))
             (then (drop (call $rec (local.get 0)))))
           (local.get 0))"
    );
    let big_wasm = oxiscript_wasm::meter::instrument(&wat_abi_module(&big_user)).unwrap();
    let (frames, _, remaining) = run_wasmi_counted(&big_wasm, "rec", 1);
    assert_eq!(remaining, -1);
    assert_eq!(frames, 1, "budget=1 must stop at frame 0's call site (bounded to 1 segment, got {frames} frames)");

    // 3. Unlimited mode: when `b < 0` at a call site with `depth < 511`, the cold path must refill
    //    `b` via `emit_check` and NOT trap `OXS-E0421 stack_overflow`.
    let h_fin = Host::with_options(Limits { fuel_per_call: 500_000, ..Limits::default() }, test_host_options());
    let mut rt_fin = instantiate(&h_fin, &wasm);
    assert_eq!(rt_fin.call_export("fin", &[Value::I32(50)]).unwrap(), vec![Value::I32(50)]);
    let fin_used = rt_fin.last_fuel_used();
    assert!(fin_used > 10_000, "expected > 10k units, got {fin_used}");

    let h_unl = Host::with_options(
        Limits { fuel_per_call: 500, unlimited_fuel: true, unlimited_wall_micros: 5_000_000, ..Limits::default() },
        oxiscript_runtime::HostOptions { clock: Some(std::sync::Arc::new(|| 1000)), ..test_host_options() },
    );
    let mut rt_unl = instantiate(&h_unl, &wasm);
    assert_eq!(rt_unl.call_export("fin", &[Value::I32(50)]).unwrap(), vec![Value::I32(50)]);
    assert_eq!(rt_unl.last_fuel_used(), fin_used);

    // 4. Depth >= 511 still traps OXS-E0421 stack_overflow even in unlimited mode.
    let mut rt_so = instantiate(&h_unl, &wasm);
    match rt_so.call_export("fin", &[Value::I32(512)]).unwrap_err() {
        Error::Trap(t) => assert_eq!(t.cause, TrapCause::StackOverflow),
        other => panic!("expected StackOverflow, got {other:?}"),
    }
}
