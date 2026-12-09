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
