#![allow(clippy::pedantic, dead_code)]

mod common;

use common::*;
use oxiscript_check::{check_source, CheckOptions};
use oxiscript_ir as ir;
use oxiscript_lower::{compile_program, lower_with_budget, Options, MAX_INSTANCES};
use std::time::{Duration, Instant};

fn fn_alias_chain(n: usize, mode: &str) -> String {
    let mut s = String::from("type T0 = (a: i32, b: i32) => i32;\n");
    for i in 1..=n {
        s.push_str(&format!("type T{i} = (a: T{}, b: T{}) => T{};\n", i - 1, i - 1, i - 1));
    }
    match mode {
        "only_aliases" => {}
        "use_fn" => {
            s.push_str(&format!(
                "function id(x: T{n}): T{n} {{ return x; }}\nexport function main(): void {{ const _ = id; }}\n"
            ));
        }
        "err" => {
            s.push_str(&format!("export function f(x: T{n}): i32 {{ return x; }}\n"));
        }
        "generic_call" => {
            s.push_str(&format!(
                "function id<T>(x: T): T {{ return x; }}\nexport function f(x: T{n}): T{n} {{ return id(x); }}\n"
            ));
        }
        _ => {}
    }
    s
}

fn generic_alias_doubling(n: usize) -> String {
    let mut s = String::from("type G0<X> = (a: X, b: X) => X;\n");
    for i in 1..=n {
        s.push_str(&format!("type G{i}<X> = G{}<G{}<X>>;\n", i - 1, i - 1));
    }
    s.push_str(&format!("export function f(x: G{n}<i32>): void {{}}\n"));
    s
}

fn generic_fn_alias_dag(n: usize) -> String {
    let mut s = String::from("type G0<X> = (a: X, b: X) => X;\n");
    for i in 1..=n {
        s.push_str(&format!("type G{i}<X> = (a: G{}<X>, b: G{}<X>) => G{}<X>;\n", i - 1, i - 1, i - 1));
    }
    s.push_str(&format!(
        "function id<T>(x: G{n}<T>): G{n}<T> {{ return x; }}\nexport function f(x: G{n}<i32>): G{n}<i32> {{ return id(x); }}\nexport function main(): void {{}}\n"
    ));
    s
}

fn box_chain(n: usize) -> String {
    let mut s = String::from("struct Box<T> { v: T; }\ntype B0 = Box<i32>;\n");
    for i in 1..=n {
        s.push_str(&format!("type B{i} = Box<B{}>;\n", i - 1));
    }
    s.push_str(&format!(
        "export function f(x: B{n}): B{n} {{ return x; }}\nexport function main(): void {{}}\n"
    ));
    s
}

fn struct_dag(n: usize) -> String {
    let mut s = String::from("struct Pair<A, B> { a: A; b: B; }\ntype S0 = Pair<i32, i32>;\n");
    for i in 1..=n {
        s.push_str(&format!("type S{i} = Pair<S{}, S{}>;\n", i - 1, i - 1));
    }
    s.push_str(&format!(
        "export function f(x: S{n}): S{n} {{ return x; }}\nexport function main(): void {{}}\n"
    ));
    s
}

fn union_dag(n: usize) -> String {
    let mut s = String::from("type U0 = { kind: \"a\"; v: i32 } | { kind: \"b\" };\n");
    for i in 1..=n {
        s.push_str(&format!(
            "type U{i} = {{ kind: \"a\"; l: U{}; r: U{} }} | {{ kind: \"b\" }};\n",
            i - 1,
            i - 1
        ));
    }
    s.push_str(&format!(
        "export function f(x: U{n}): U{n} {{ return x; }}\nexport function main(): void {{}}\n"
    ));
    s
}

#[test]
fn fn_alias_chains_n24_and_n64_stay_fast_across_all_stages() {
    let ifaces = interfaces();
    let opts = CheckOptions {
        hosts: ifaces.clone(),
        ..CheckOptions::default()
    };
    let cap = Duration::from_secs(1);

    for &n in &[8usize, 10, 12, 24, 64] {
        for mode in ["only_aliases", "use_fn", "err", "generic_call"] {
            let src = fn_alias_chain(n, mode);
            let t0 = Instant::now();
            let mut ck = check_source(&src, &opts);
            let t_check = t0.elapsed();
            assert!(t_check < cap, "check fn_alias_chain({mode}) n={n} took {t_check:?}");
            if n <= 24 && mode != "err" {
                assert!(ck.ok(), "unexpected check failure for n={n} ({mode}): {:?}", ck.errors().collect::<Vec<_>>());
            } else if n == 64 {
                assert!(
                    ck.errors().any(|d| d.code == "OXS-E0113"),
                    "expected OXS-E0113 for n=64 ({mode}), got {:?}",
                    ck.errors().collect::<Vec<_>>()
                );
            }

            let t1 = Instant::now();
            let lowered = lower_with_budget(&mut ck, &ifaces, true, MAX_INSTANCES);
            let t_lower = t1.elapsed();
            assert!(t_lower < cap, "lower fn_alias_chain({mode}) n={n} took {t_lower:?}");
            if n >= 8 && mode == "use_fn" {
                let err = lowered.as_ref().err().expect("expected lowering budget error");
                let want = if n == 64 { "OXS-E0113" } else { "OXS-E0705" };
                assert!(err.0.iter().any(|d| d.code == want), "expected {want}, got {err:?}");
            }

            let t2 = Instant::now();
            let compiled = compile_program(
                "main",
                &src,
                &mut oxiscript_check::NoLoader,
                &ifaces,
                &Options { lower_all: true, ..Options::default() },
            );
            let t_wasm = t2.elapsed();
            assert!(t_wasm < cap, "compile fn_alias_chain({mode}) n={n} took {t_wasm:?}");
            if n == 24 && mode == "use_fn" {
                let err = compiled.err().expect("expected limit error for n=24");
                assert!(err.0.iter().any(|d| d.code == "OXS-E0705"), "expected OXS-E0705, got {err:?}");
            } else if n == 64 {
                let err = compiled.err().expect("expected limit error for n=64");
                assert!(err.0.iter().any(|d| d.code == "OXS-E0113"), "expected OXS-E0113, got {err:?}");
            }
            eprintln!("fn_alias({mode}) n={n}: check={t_check:?}, lower={t_lower:?}, compile={t_wasm:?}");
        }
    }
}

#[test]
fn generic_struct_and_union_chains_n24_and_n64_stay_fast() {
    let ifaces = interfaces();
    let opts = CheckOptions {
        hosts: ifaces.clone(),
        ..CheckOptions::default()
    };
    let cap = Duration::from_secs(1);

    for &n in &[10usize, 24, 64] {
        // 1. Generic doubling G_i<X> = G_{i-1}<G_{i-1}<X>>
        let src = generic_alias_doubling(n);
        let t0 = Instant::now();
        let ck = check_source(&src, &opts);
        let t_check = t0.elapsed();
        assert!(t_check < cap, "generic_alias_doubling n={n} took {t_check:?}");
        assert!(ck.errors().any(|d| d.code == "OXS-E0113"), "expected OXS-E0113 for generic_alias_doubling n={n}");
        let t1 = Instant::now();
        let res = compile_program("main", &src, &mut oxiscript_check::NoLoader, &ifaces, &Options { lower_all: true, ..Options::default() });
        assert!(t1.elapsed() < cap);
        assert!(res.is_err());

        // 2. Generic fn alias DAG G_i<X> = (a: G_{i-1}<X>, b: G_{i-1}<X>) => G_{i-1}<X>
        let src = generic_fn_alias_dag(n);
        let t0 = Instant::now();
        let ck = check_source(&src, &opts);
        let t_check = t0.elapsed();
        assert!(t_check < cap, "generic_fn_alias_dag n={n} took {t_check:?}");
        if n <= 24 {
            assert!(ck.ok(), "generic_fn_alias_dag n={n} failed: {:?}", ck.errors().collect::<Vec<_>>());
        } else {
            assert!(ck.errors().any(|d| d.code == "OXS-E0113"));
        }
        let t1 = Instant::now();
        let res = compile_program("main", &src, &mut oxiscript_check::NoLoader, &ifaces, &Options { lower_all: true, ..Options::default() });
        let t_comp = t1.elapsed();
        assert!(t_comp < cap, "compile generic_fn_alias_dag n={n} took {t_comp:?}");
        assert!(res.is_err());

        // 3. Box<Box<...>> chain (depth n): n=24 succeeds end-to-end to wasm, n=64 hits OXS-E0113
        let src = box_chain(n);
        let t0 = Instant::now();
        let ck = check_source(&src, &opts);
        let t_check = t0.elapsed();
        assert!(t_check < cap, "box_chain n={n} took {t_check:?}");
        let t1 = Instant::now();
        let res = compile_program("main", &src, &mut oxiscript_check::NoLoader, &ifaces, &Options { lower_all: true, ..Options::default() });
        let t_comp = t1.elapsed();
        assert!(t_comp < cap, "compile box_chain n={n} took {t_comp:?}");
        if n <= 24 {
            assert!(ck.ok(), "box_chain n={n} check failed");
            assert!(res.is_ok(), "box_chain n={n} compile failed: {:?}", res.err());
        } else {
            assert!(ck.errors().any(|d| d.code == "OXS-E0113"));
            assert!(res.is_err());
        }

        // 4. Struct DAG Pair<S_{i-1}, S_{i-1}>: n=24 compiles end-to-end to wasm, n=64 hits OXS-E0113
        let src = struct_dag(n);
        let t0 = Instant::now();
        let ck = check_source(&src, &opts);
        let t_check = t0.elapsed();
        assert!(t_check < cap, "struct_dag n={n} took {t_check:?}");
        let t1 = Instant::now();
        let res = compile_program("main", &src, &mut oxiscript_check::NoLoader, &ifaces, &Options { lower_all: true, ..Options::default() });
        let t_comp = t1.elapsed();
        assert!(t_comp < cap, "compile struct_dag n={n} took {t_comp:?}");
        if n <= 24 {
            assert!(ck.ok(), "struct_dag n={n} check failed");
            assert!(res.is_ok(), "struct_dag n={n} compile failed: {:?}", res.err());
        } else {
            assert!(ck.errors().any(|d| d.code == "OXS-E0113"));
            assert!(res.is_err());
        }

        // 5. Union DAG: both n=24 and n=64 compile end-to-end to wasm in < 1s
        let src = union_dag(n);
        let t0 = Instant::now();
        let ck = check_source(&src, &opts);
        let t_check = t0.elapsed();
        assert!(t_check < cap, "union_dag n={n} took {t_check:?}");
        let t1 = Instant::now();
        let res = compile_program("main", &src, &mut oxiscript_check::NoLoader, &ifaces, &Options { lower_all: true, ..Options::default() });
        let t_comp = t1.elapsed();
        assert!(t_comp < cap, "compile union_dag n={n} took {t_comp:?}");
        assert!(ck.ok(), "union_dag n={n} check failed");
        assert!(res.is_ok(), "union_dag n={n} compile failed: {:?}", res.err());

        eprintln!("all chains n={n} passed (< 1s each)");
    }
}

#[test]
fn ir_verifier_rejects_oversized_fn_tree_quickly() {
    let mut ty = ir::Ty::I32;
    for _ in 0..10 {
        ty = ir::Ty::Fn(Box::new(ir::Sig {
            params: vec![ty.clone(), ty.clone()],
            rets: vec![ty],
        }));
    }
    let m = ir::Module {
        name: "huge".into(),
        funcs: vec![ir::Func {
            name: "f".into(),
            export: false,
            attrs: vec![],
            params: vec![ir::Param {
                value: ir::ValueId(0),
                own: false,
            }],
            rets: vec![],
            values: vec![ir::ValueInfo {
                name: "x".into(),
                ty,
            }],
            blocks: vec![ir::Block {
                label: "entry".into(),
                params: vec![],
                borrowed: vec![],
                insts: vec![],
                term: ir::Terminator::Ret(vec![]),
                term_loc: None,
            }],
        }],
        ..ir::Module::default()
    };
    let t0 = Instant::now();
    let errs = ir::verify(&m);
    let took = t0.elapsed();
    assert!(took < Duration::from_secs(1), "ir::verify took {took:?}");
    assert!(!errs.is_empty(), "expected ir::verify to reject oversized fn type");
}
