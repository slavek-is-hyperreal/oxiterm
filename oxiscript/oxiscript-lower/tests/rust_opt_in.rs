#![allow(clippy::pedantic, clippy::nursery)]
//! 8.N slice 2, item 1: the conscious opt-in end to end, below the checker too. The negative twins of
//! `rust_bridge.rs`: the same programs without the opt-in are refused with `OXS-E0412`, whatever the Cargo
//! features of this build (R2-02), and the code generator re-checks the opt-in on the IR.
mod common;
use oxiscript_check::RustPolicy;
use oxiscript_lower::{compile_source, Options};

const REGEX: &str = "import { Log } from \"host:log\";\nimport { isMatch } from \"rust:regex\";\nexport function main(log: Log): void {\n  const r = isMatch(\"^a+$\", \"aaa\");\n  switch (r.kind) {\n    case \"ok\":\n      log.write(2, `${r.value}`);\n    case \"err\":\n      log.write(2, r.error);\n  }\n}\n";

fn build(src: &str, rust: RustPolicy) -> Result<Vec<u8>, String> {
    compile_source(src, &common::interfaces(), &Options { target: common::test_target(), rust, ..Options::default() }).map_err(|e| e.to_string())
}

#[test]
fn default_options_refuse_a_rust_import_with_the_opt_in_code() {
    let e = build(REGEX, RustPolicy::default()).expect_err("no opt-in");
    assert!(e.contains("OXS-E0412"), "{e}");
    assert!(!e.contains("OXS-E0604"), "the refusal must not depend on the features of this build: {e}");
}

#[test]
fn naming_the_crate_links_it_and_a_program_without_rust_is_unchanged() {
    let w = build(REGEX, RustPolicy::allow(["regex"])).expect("opted in");
    assert!(w.len() > 200_000, "the bridge blob is linked: {} bytes", w.len());
    let plain = "import { Log } from \"host:log\";\nexport function main(log: Log): void { log.write(2, \"hi\"); }\n";
    let a = build(plain, RustPolicy::default()).unwrap();
    let b = build(plain, RustPolicy::allow(["regex", "json", "miniz"])).unwrap();
    assert_eq!(a, b, "an opt-in nobody uses changes nothing");
    assert!(a.len() < 200_000);
}

#[test]
fn opting_in_to_one_crate_does_not_open_the_others() {
    let e = build(REGEX, RustPolicy::allow(["json", "miniz"])).expect_err("regex not named");
    assert!(e.contains("OXS-E0412"), "{e}");
}

#[test]
fn the_main_attribute_is_an_opt_in_only_when_honoured() {
    let src = REGEX.replace("export function main", "@rust(\"regex\")\nexport function main");
    assert!(build(&src, RustPolicy::default()).unwrap_err().contains("OXS-E0412"));
    assert!(build(&src, RustPolicy { honour_main_attribute: true, ..Default::default() }).is_ok());
}

fn rt_ir(field: &str, params: &str, args: &str, call_args: &str) -> String {
    format!("oxiir 1\nmodule \"x\"\nimport @f = \"oxi:rt\" \"{field}\" ({params}) -> i32\nexport func @g({args}) -> i32 {{\ne:\n  %r: i32 = call @f({call_args})\n  ret %r\n}}\n")
}

/// The IR text path has no checker: the code generator refuses a bridge import of a crate that is not allowed.
#[test]
fn the_code_generator_refuses_bridge_imports_without_the_opt_in() {
    let m = oxiscript_ir::parse_module(&rt_ir("oxb_json_validate", "str", "%s: str", "%s")).unwrap();
    assert!(oxiscript_ir::verify(&m).is_empty());
    let with = |crates: &[&str]| oxiscript_wasm::CompileOptions {
        runtime: oxiscript_wasm::RuntimeMode::Linked,
        rust_crates: crates.iter().map(|s| (*s).to_string()).collect(),
        ..Default::default()
    };
    let e = oxiscript_wasm::compile(&m, &with(&[])).expect_err("nothing allowed");
    assert!(e.to_string().contains("OXS-E0412"), "{e}");
    // opted into regex, imports a json export
    let e = oxiscript_wasm::compile(&m, &with(&["regex"])).expect_err("wrong crate");
    assert!(e.to_string().contains("OXS-E0412"), "{e}");
    oxiscript_wasm::compile(&m, &with(&["json"])).expect("the named crate links");
    // `oxb_take` is shared, but still needs some crate
    let t = oxiscript_ir::parse_module(&rt_ir("oxb_take", "[u8]", "%b: [u8]", "%b")).unwrap();
    assert!(oxiscript_wasm::compile(&t, &with(&[])).unwrap_err().to_string().contains("OXS-E0412"));
    oxiscript_wasm::compile(&t, &with(&["miniz"])).expect("take with any crate");
}
