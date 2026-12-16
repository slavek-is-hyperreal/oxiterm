#![allow(clippy::pedantic)]
//! Stage 8.2b part 2 (D-48): compiler-owned cost table and in-Wasm basic-block fuel instrumentation.

mod common;

use common::*;
use oxiscript_ir::parse_module;
use oxiscript_runtime::{Error, Host, Limits, TrapCause, Value};
use oxiscript_wasm::cost::{block_cost, op_cost, COST_TABLE_VERSION};
use oxiscript_wasm::{compile, CompileOptions, RuntimeMode};
use wasmparser::{Operator, Parser, Payload};

#[test]
fn cost_table_has_version_and_deterministic_block_costs() {
    // v2 (BA-2b2-05): every executed instruction costs at least 1; bulk ops add a length part
    assert_eq!(COST_TABLE_VERSION, 2);
    for op in [
        Operator::Nop,
        Operator::Drop,
        Operator::LocalSet { local_index: 0 },
        Operator::LocalTee { local_index: 0 },
    ] {
        assert!(op_cost(&op) >= 1, "{op:?} must not be free");
    }
    assert_eq!(op_cost(&Operator::Block { blockty: wasmparser::BlockType::Empty }), 0);
    assert_eq!(op_cost(&Operator::Loop { blockty: wasmparser::BlockType::Empty }), 0);
    assert_eq!(op_cost(&Operator::Else), 0);
    assert_eq!(op_cost(&Operator::End), 0);
    assert!(op_cost(&Operator::Br { relative_depth: 0 }) >= 1);
    assert!(op_cost(&Operator::Call { function_index: 0 }) >= 2);
    assert!(op_cost(&Operator::MemoryGrow { mem: 0 }) >= 10);
    let ops = [
        Operator::LocalGet { local_index: 0 },
        Operator::I32Const { value: 1 },
        Operator::I32Add,
        Operator::Br { relative_depth: 0 },
    ];
    let c = block_cost(&ops);
    assert_eq!(c, ops.iter().map(op_cost).sum::<u64>());
    assert!(c >= 4);
}

fn build_metered(ir: &oxiscript_ir::Module) -> Vec<u8> {
    compile(
        ir,
        &CompileOptions {
            instrument_fuel: true,
            ..opts()
        },
    )
    .unwrap_or_else(|e| panic!("metered compile failed: {e}"))
}

#[test]
fn default_compile_options_omit_meter_exports_and_wasmi_stops_spin_e0420() {
    assert!(!CompileOptions::default().instrument_fuel);
    let ir = parse_module(
        r#"oxiir 1
module "spin_default"
export func @spin() -> void {
e:
  br l()
l:
  br l()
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
  %acc3: i32 = add %acc2, %i2
  %i3: i32 = add %i2, %one
  br l(%i3, %acc3)
exit(%out: i32):
  ret %out
}
"#,
    )
    .unwrap();
    let wasm = build(&ir);
    for p in Parser::new(0).parse_all(&wasm) {
        if let Payload::ExportSection(r) = p.unwrap() {
            for e in r {
                let name = e.unwrap().name;
                assert!(
                    name != oxiscript_abi::exports::BUDGET
                        && name != oxiscript_abi::exports::DEPTH
                        && name != oxiscript_abi::exports::UNLIMITED,
                    "default module must not export `{name}`"
                );
            }
        }
    }
    let h = Host::with_options(
        Limits {
            fuel_per_call: 500,
            ..Limits::default()
        },
        test_host_options(),
    );
    let mut rt = instantiate(&h, &wasm);
    assert_eq!(rt.call_export("work", &[Value::I32(5)]).unwrap(), vec![Value::I32(10)]);
    assert!(rt.last_fuel_used() > 0 && rt.last_fuel_used() <= 500);
    let err = rt.call_export("spin", &[]).unwrap_err();
    match err {
        Error::Trap(t) => {
            assert_eq!(t.cause, TrapCause::OutOfFuel);
            assert_eq!(t.code(), "OXS-E0420");
        }
        other => panic!("expected OXS-E0420 OutOfFuel trap, got {other:?}"),
    }
}

#[test]
fn compiled_module_exports_mutable_i64_oxi_budget_and_traps_e0420() {
    let ir = parse_module(
        r#"oxiir 1
module "spin"
export func @spin() -> void {
e:
  br l()
l:
  br l()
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
  %acc3: i32 = add %acc2, %i2
  %i3: i32 = add %i2, %one
  br l(%i3, %acc3)
exit(%out: i32):
  ret %out
}
"#,
    )
    .unwrap();
    let wasm = build_metered(&ir);

    // Check `oxi_budget` mutable i64 export exists in the binary.
    let mut saw_budget = false;
    for p in Parser::new(0).parse_all(&wasm) {
        if let Payload::ExportSection(r) = p.unwrap() {
            for e in r {
                if e.unwrap().name == oxiscript_abi::exports::BUDGET {
                    saw_budget = true;
                }
            }
        }
    }
    assert!(saw_budget, "instrumented module must export `oxi_budget`");

    let h = Host::with_options(
        Limits {
            fuel_per_call: 500,
            ..Limits::default()
        },
        test_host_options(),
    );
    let mut rt = instantiate(&h, &wasm);
    // Finite work fits inside 500 units.
    let r = rt.call_export("work", &[Value::I32(5)]).unwrap();
    assert_eq!(r, vec![Value::I32(10)]);
    let used = rt.last_fuel_used();
    assert!(used > 0 && used <= 500, "unexpected fuel_used={used}");

    // Infinite loop hits `oxi_budget` exhaustion -> TrapCause::OutOfFuel (OXS-E0420), guest_kind=None.
    let err = rt.call_export("spin", &[]).unwrap_err();
    match err {
        Error::Trap(t) => {
            assert_eq!(t.cause, TrapCause::OutOfFuel);
            assert_eq!(t.code(), "OXS-E0420");
            assert_eq!(t.guest_kind, None);
            assert_eq!(t.guest_kind_raw, 0);
            assert_eq!(t.fuel_used, 500);
        }
        other => panic!("expected OXS-E0420 OutOfFuel trap, got {other:?}"),
    }
}

#[test]
fn compiled_module_exports_oxi_depth_and_matches_wasmi_stack_overflow_boundary() {
    let ir = parse_module(
        r#"oxiir 1
module "depth"
export func @d(%n: i32) -> i32 {
e:
  %z: i32 = const 0
  %done: bool = eq %n, %z
  br_if %done, base(), step()
base():
  ret %z
step():
  %one: i32 = const 1
  %m: i32 = sub %n, %one
  %r: i32 = call @d(%m)
  %out: i32 = add %r, %one
  ret %out
}
"#,
    )
    .unwrap();
    let inst_wasm = compile(
        &ir,
        &CompileOptions {
            runtime: RuntimeMode::Stub,
            allow_raw_exports: true,
            instrument_fuel: true,
            ..opts()
        },
    )
    .unwrap();
    let uninst_wasm = compile(
        &ir,
        &CompileOptions {
            runtime: RuntimeMode::Stub,
            allow_raw_exports: true,
            instrument_fuel: false,
            ..opts()
        },
    )
    .unwrap();

    let mut saw_depth = false;
    for p in Parser::new(0).parse_all(&inst_wasm) {
        if let Payload::ExportSection(r) = p.unwrap() {
            for e in r {
                if e.unwrap().name == oxiscript_abi::exports::DEPTH {
                    saw_depth = true;
                }
            }
        }
    }
    assert!(saw_depth, "instrumented module must export `oxi_depth`");

    // Host-invoked `d` is frame 1; calling `d(511)` reaches frame 512 and returns 511.
    // Calling `d(512)` attempts frame 513 and traps OXS-E0421 StackOverflow identically on both.
    let h = host();
    for depth_ok in [0, 511] {
        let mut rt_i = instantiate(&h, &inst_wasm);
        let mut rt_u = instantiate(&h, &uninst_wasm);
        assert_eq!(rt_i.call_export("d", &[Value::I32(depth_ok)]).unwrap(), vec![Value::I32(depth_ok)]);
        assert_eq!(rt_u.call_export("d", &[Value::I32(depth_ok)]).unwrap(), vec![Value::I32(depth_ok)]);
    }

    let mut rt_i = instantiate(&h, &inst_wasm);
    let mut rt_u = instantiate(&h, &uninst_wasm);
    let ei = rt_i.call_export("d", &[Value::I32(512)]).unwrap_err();
    let eu = rt_u.call_export("d", &[Value::I32(512)]).unwrap_err();
    match (ei, eu) {
        (Error::Trap(ti), Error::Trap(tu)) => {
            assert_eq!(ti.cause, TrapCause::StackOverflow);
            assert_eq!(tu.cause, TrapCause::StackOverflow);
            assert_eq!(ti.code(), "OXS-E0421");
            assert_eq!(ti.guest_kind, None);
            assert_eq!(ti.guest_kind_raw, 0);
        }
        other => panic!("expected StackOverflow on both, got {other:?}"),
    }
}

#[test]
fn instrumentation_preserves_results_at_opt0_and_opt1() {
    let programs = [
        include_str!("../../oxiscript-ir/tests/programs/loop.oxir"),
        include_str!("../../oxiscript-ir/tests/programs/arith.oxir"),
        include_str!("../../oxiscript-ir/tests/programs/structs.oxir"),
        include_str!("../../oxiscript-ir/tests/programs/closure.oxir"),
    ];
    for (idx, src) in programs.iter().enumerate() {
        let m = parse_module(src).unwrap();
        for opt in [0u8, 1] {
            let uninst = compile(
                &m,
                &CompileOptions {
                    runtime: RuntimeMode::Stub,
                    allow_raw_exports: true,
                    opt,
                    instrument_fuel: false,
                    ..opts()
                },
            )
            .unwrap();
            let inst = compile(
                &m,
                &CompileOptions {
                    runtime: RuntimeMode::Stub,
                    allow_raw_exports: true,
                    opt,
                    instrument_fuel: true,
                    ..opts()
                },
            )
            .unwrap();

            let h = host();
            let mut rt_u = instantiate(&h, &uninst);
            let mut rt_i = instantiate(&h, &inst);
            let exports = rt_u.user_exports();
            for name in exports {
                let Some((ps, _)) = rt_u.export_type(&name) else {
                    continue;
                };
                for arg_i in [0i32, 1, 5, 10] {
                    let args: Vec<Value> = ps
                        .iter()
                        .map(|t| match format!("{t:?}").as_str() {
                            "I32" => Value::I32(arg_i),
                            "I64" => Value::I64(i64::from(arg_i)),
                            "F32" => Value::F32(arg_i as f32),
                            "F64" => Value::F64(f64::from(arg_i)),
                            _ => Value::I32(0),
                        })
                        .collect();
                    if rt_u.is_poisoned() {
                        rt_u = instantiate(&h, &uninst);
                    }
                    if rt_i.is_poisoned() {
                        rt_i = instantiate(&h, &inst);
                    }
                    let ru = rt_u.call_export(&name, &args).map_err(|e| e.code().to_string());
                    let ri = rt_i.call_export(&name, &args).map_err(|e| e.code().to_string());
                    assert_eq!(ru, ri, "prog {idx} opt={opt} {name}({arg_i})");
                }
            }
        }
    }
}

/// BA-2b2-02: `meter::verify` accepts exactly the meter's output and refuses an uninstrumented
/// module, a second instrumentation, and meter output with one block cost edited.
#[test]
fn verify_accepts_only_genuine_meter_output() {
    let ir = parse_module(
        r#"oxiir 1
module "v"
export func @work(%n: i32) -> i32 {
e:
  %z: i32 = const 0
  %one: i32 = const 1
  br l(%z, %z)
l(%i: i32, %acc: i32):
  %done: bool = ge %i, %n
  br_if %done, exit(%acc), body(%i, %acc)
body(%i2: i32, %acc2: i32):
  %acc3: i32 = add %acc2, %i2
  %i3: i32 = add %i2, %one
  br l(%i3, %acc3)
exit(%out: i32):
  ret %out
}
"#,
    )
    .unwrap();
    let wasm = build_metered(&ir);
    oxiscript_wasm::meter::verify(&wasm).expect("compiled module verifies");
    let raw = compile(&ir, &CompileOptions { instrument_fuel: false, ..opts() }).unwrap();
    assert!(oxiscript_wasm::meter::verify(&raw).is_err(), "uninstrumented module accepted");
    assert!(oxiscript_wasm::meter::instrument(&wasm).is_err(), "instrumenting twice must be refused");
    let mut tampered = wasm.clone();
    let sub = tampered
        .windows(3)
        .position(|w| w[0] == 0x42 && w[1] > 1 && w[1] < 0x40 && w[2] == 0x7d)
        .expect("a charge subtraction");
    tampered[sub + 1] -= 1;
    assert!(oxiscript_wasm::meter::verify(&tampered).is_err(), "edited block cost accepted");
}

#[test]
fn unlimited_fuel_mode_never_traps_out_of_fuel_and_reports_exact_units() {
    let ir = parse_module(
        r#"oxiir 1
module "u"
export func @work(%n: i32) -> i32 {
e:
  %z: i32 = const 0
  %one: i32 = const 1
  br l(%z, %z)
l(%i: i32, %acc: i32):
  %done: bool = ge %i, %n
  br_if %done, exit(%acc), body(%i, %acc)
body(%i2: i32, %acc2: i32):
  %acc3: i32 = add %acc2, %i2
  %i3: i32 = add %i2, %one
  br l(%i3, %acc3)
exit(%out: i32):
  ret %out
}
"#,
    )
    .unwrap();
    let wasm = build_metered(&ir);

    let mut saw_unlimited = false;
    for p in Parser::new(0).parse_all(&wasm) {
        if let Payload::ExportSection(r) = p.unwrap() {
            for e in r {
                if e.unwrap().name == oxiscript_abi::exports::UNLIMITED {
                    saw_unlimited = true;
                }
            }
        }
    }
    assert!(saw_unlimited, "instrumented module must export `oxi_unlimited`");

    let h_fin = Host::with_options(Limits { fuel_per_call: 500_000, ..Limits::default() }, test_host_options());
    let mut rt_fin = instantiate(&h_fin, &wasm);
    assert_eq!(rt_fin.call_export("work", &[Value::I32(100)]).unwrap(), vec![Value::I32(4950)]);
    let fin_used = rt_fin.last_fuel_used();

    let h_unl = Host::with_options(
        Limits { fuel_per_call: 10, unlimited_fuel: true, unlimited_wall_micros: 5_000_000, ..Limits::default() },
        oxiscript_runtime::HostOptions { clock: Some(std::sync::Arc::new(|| 1000)), ..test_host_options() },
    );
    let mut rt_unl = instantiate(&h_unl, &wasm);
    assert_eq!(rt_unl.call_export("work", &[Value::I32(100)]).unwrap(), vec![Value::I32(4950)]);
    assert_eq!(rt_unl.last_fuel_used(), fin_used, "unlimited mode must report identical fuel units");
}
