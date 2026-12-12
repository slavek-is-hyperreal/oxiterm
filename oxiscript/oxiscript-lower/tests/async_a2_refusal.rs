//! 8.4 A2: the async effect is checked but not lowered (A3 writes the transform). A program that uses
//! it is refused with `OXS-E0700` and a clear message; it is never miscompiled.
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
fn async_programs_are_refused_with_a_clear_message() {
    for (what, src) in ASYNC_PROGRAMS {
        let e = compile_source(src, &interfaces(), &opts()).expect_err(what);
        let t = e.to_string();
        assert!(t.contains("OXS-E0700"), "{what}: {t}");
        assert!(t.contains("async lowering is not implemented yet (8.4 A3)"), "{what}: {t}");
        let e2 = compile_program("", src, &mut oxiscript_check::NoLoader, &interfaces(), &opts()).err().expect(what);
        assert!(e2.to_string().contains("8.4 A3"), "{what}: {e2}");
    }
}

#[test]
fn lowering_a_checked_async_program_directly_is_refused_too() {
    let (what, src) = ASYNC_PROGRAMS[1];
    let mut ck = oxiscript_check::check_source(src, &oxiscript_check::CheckOptions { hosts: interfaces(), ..Default::default() });
    assert!(ck.ok(), "{what}: {:?}", ck.diagnostics);
    let e = oxiscript_lower::lower(&mut ck, &interfaces()).expect_err(what);
    assert!(e.to_string().contains("8.4 A3"), "{e}");
}

#[test]
fn programs_without_async_still_compile() {
    let src = "function g(n: i32): i32 {\n  return n + 1;\n}\n@host\nexport function f(): i32 {\n  const select = 1;\n  const scope = g(select);\n  return scope;\n}\n";
    compile_source(src, &interfaces(), &opts()).expect("no async");
}
