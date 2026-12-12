#![allow(clippy::pedantic)]
//! 8.4 A3: every async construct the A2 front end accepts now compiles (this file was `async_a2_refusal.rs`,
//! which asserted the `OXS-E0700` refusal of step A2; the programs are the same, the expectation is reversed).
//! What the lowering still refuses is named in `refused_forms_say_why`.
mod common;
use common::*;
use oxiscript_lower::{compile_program, compile_source, Options};

fn opts() -> Options {
    Options { target: test_target(), ..Options::default() }
}

const ASYNC_PROGRAMS: &[(&str, &str)] = &[
    (
        "async function",
        "async function work(): i32 {\n  return 1;\n}\n@host\nexport function f(): i32 {\n  return 1;\n}\n",
    ),
    (
        "await",
        "async function work(): i32 {\n  return 1;\n}\n@host\nexport async function f(): void {\n  const x = await work();\n}\n",
    ),
    (
        "async main",
        "import { Log } from \"host:log\";\nexport async function main(log: Log): void {\n  log.write(2, \"x\");\n}\n",
    ),
    (
        "defer",
        "function g(): void {}\n@host\nexport function f(): i32 {\n  defer {\n    g();\n  }\n  return 1;\n}\n",
    ),
    (
        "select",
        "async function w(): i32 {\n  return 1;\n}\n@host\nexport async function f(): void {\n  select {\n    case _ = await w():\n      g();\n  }\n}\nfunction g(): void {}\n",
    ),
    (
        "async arrow",
        "@host\nexport function f(): i32 {\n  const a = async (n: i32): i32 => n;\n  const b = a;\n  return 1;\n}\n",
    ),
    (
        "scope",
        "@host\nexport async function f(): void {\n  await scope(async (s: Scope): void => {});\n}\n",
    ),
    (
        "async interface member",
        "interface Source {\n  async next(): i32;\n}\n@host\nexport function f(): i32 {\n  return 1;\n}\n",
    ),
];

#[test]
fn async_programs_compile() {
    for (what, src) in ASYNC_PROGRAMS {
        if *what == "defer" {
            continue; // a `defer` in a function that is not `async`: see `refused_forms_say_why`
        }
        compile_source(src, &interfaces(), &opts()).unwrap_or_else(|e| panic!("{what}: {e}"));
        compile_program("", src, &mut oxiscript_check::NoLoader, &interfaces(), &opts()).unwrap_or_else(|e| panic!("{what}: {e}"));
    }
}

#[test]
fn refused_forms_say_why() {
    // the checker accepts `defer` in a sync function; there is no task to run it at cancellation, so lowering refuses
    let (what, src) = ASYNC_PROGRAMS[3];
    let e = compile_source(src, &interfaces(), &opts()).expect_err(what).to_string();
    assert!(e.contains("OXS-E0700") && e.contains("`defer`"), "{e}");
    // `scope` is only lowered as `await scope(async (s: Scope): R => { ... })`
    let src = "import { Log } from \"host:log\";\nexport async function main(log: Log): void {\n  const body = async (s: Scope): void => {};\n  await scope(body);\n  log.write(2, \"x\");\n}\n";
    let e = compile_source(src, &interfaces(), &opts()).expect_err("scope with a variable body").to_string();
    assert!(e.contains("OXS-E0700"), "{e}");
}

#[test]
fn lowering_a_checked_async_program_directly_works() {
    let (what, src) = ASYNC_PROGRAMS[1];
    let mut ck = oxiscript_check::check_source(src, &oxiscript_check::CheckOptions { hosts: interfaces(), ..Default::default() });
    assert!(ck.ok(), "{what}: {:?}", ck.diagnostics);
    let m = oxiscript_lower::lower(&mut ck, &interfaces()).unwrap_or_else(|e| panic!("{e}"));
    assert!(m.funcs.iter().any(|f| f.has_attr("async_poll")));
}

#[test]
fn programs_without_async_still_compile() {
    let src = "function g(n: i32): i32 {\n  return n + 1;\n}\n@host\nexport function f(): i32 {\n  const select = 1;\n  const scope = g(select);\n  return scope;\n}\n";
    compile_source(src, &interfaces(), &opts()).expect("no async");
}
