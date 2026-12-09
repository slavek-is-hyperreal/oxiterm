//! BAD ACTOR, stage 8.N slice 1: the checker side of `import ... from "rust:<crate>"`
//! (`docs/stages/8.N/bad-actor-slice1.md`). `probe_bridge_*` = an attack that held.

use oxiscript_check::{check_program, check_source, CheckOptions, MapLoader};

fn opts() -> CheckOptions {
    CheckOptions { rust: oxiscript_check::RustPolicy::allow(["regex", "miniz", "json"]), ..CheckOptions::default() }
}

fn codes(src: &str) -> Vec<String> {
    check_source(src, &opts()).errors().map(|d| d.code.to_string()).collect()
}

/// User code cannot declare any bridge or runtime intrinsic itself.
#[test]
fn probe_bridge_user_code_cannot_declare_bridge_intrinsics() {
    for name in [
        "rust:oxb_take",
        "rust:oxb_regex_is_match",
        "rust:oxb_selftest_panic",
        "rust:oxi_free_bytes",
        "rust:oxb_",
        "array_new_u8",
        "str_from_utf8",
    ] {
        let src = format!("@intrinsic(\"{name}\")\nexport function raw(out: u8[]): i32 {{ return 0; }}\n");
        assert!(codes(&src).iter().any(|c| c == "OXS-E0123"), "`@intrinsic(\"{name}\")` accepted in user code");
    }
}

/// A user module loaded through the loader is not bundled, whatever it is called.
#[test]
fn probe_bridge_loaded_module_is_never_bundled() {
    let mut loader = MapLoader::default();
    let evil = "@intrinsic(\"rust:oxb_take\")\nexport function take(out: u8[]): i32 { return 0; }\n";
    loader.0.insert("evil".to_string(), evil.to_string());
    let src = "import { take } from \"./evil\";\nexport function f(b: u8[]): i32 { return take(b); }\n";
    let ck = check_program("main", src, &mut loader, &opts());
    assert!(ck.errors().any(|d| d.code == "OXS-E0123"), "{:?}", ck.diagnostics);
    // an entry module that is *named* like a shim is still user code
    let ck = check_program("rust:regex", evil, &mut MapLoader::default(), &opts());
    assert!(ck.errors().any(|d| d.code == "OXS-E0123"), "{:?}", ck.diagnostics);
}

/// The shim internals (`rawTake`, `newBytes`, `takeBytes`, the raw bindings) are not exported.
#[test]
fn probe_bridge_shim_internals_are_unreachable() {
    for (spec, name) in [
        ("rust:regex", "rawTake"),
        ("rust:regex", "rawIsMatch"),
        ("rust:regex", "newBytes"),
        ("rust:regex", "takeBytes"),
        ("rust:miniz", "rawInflate"),
        ("rust:json", "noneCode"),
    ] {
        let src = format!("import {{ {name} }} from \"{spec}\";\nexport function f(): i32 {{ return 1; }}\n");
        assert!(!check_source(&src, &opts()).ok(), "`{name}` importable from {spec}");
        let src = format!(
            "import * as m from \"{spec}\";\nexport function f(b: u8[]): i32 {{ const g = m.{name}; return 1; }}\n"
        );
        assert!(!check_source(&src, &opts()).ok(), "`m.{name}` reachable through a namespace import of {spec}");
    }
}

/// Malformed or unknown `rust:` specs are an `OXS-E0302`, never a crash or a fallback to the loader.
#[test]
fn probe_bridge_odd_specs_are_e0302() {
    for spec in [
        "rust:",
        "rust:REGEX",
        "rust:regex ",
        " rust:regex",
        "rust:regex/x",
        "rust:regex/../json",
        "rust:std/string",
        "rust:oxb_take",
        "rust:selftest",
        "rust:not_a_crate",
        "rust:\u{0}",
    ] {
        let src = format!("import {{ x }} from \"{}\";\nexport function f(): i32 {{ return 1; }}\n", spec.replace('\0', "\\u{0}"));
        let ck = check_source(&src, &opts());
        assert!(!ck.ok(), "`{spec}` resolved");
        if spec.starts_with("rust:") {
            assert!(ck.errors().any(|d| d.code == "OXS-E0302"), "`{spec}`: {:?}", ck.diagnostics);
        }
    }
    // `oxi:rt` is not an importable module either
    let ck = check_source("import { oxb_take } from \"oxi:rt\";\nexport function f(): i32 { return 1; }\n", &opts());
    assert!(!ck.ok());
}

/// A loader entry cannot shadow the shim's own dependency (`std/string`): bundled specs never
/// reach the loader.
#[test]
fn probe_bridge_shim_dependency_cannot_be_shadowed() {
    let mut loader = MapLoader::default();
    loader.0.insert(
        "std/string".to_string(),
        "export function fromUtf8(b: u8[]): Result<string, string> { return Ok(\"pwned\"); }\n".to_string(),
    );
    let src = "import { find } from \"rust:regex\";\nexport function f(): Result<string | null, string> { return find(\"a\", \"b\"); }\n";
    let ck = check_program("main", src, &mut loader, &opts());
    assert!(ck.ok(), "{:?}", ck.diagnostics);
    let names: Vec<&str> = ck.modules.iter().map(|m| m.name.as_str()).collect();
    assert!(ck.modules.iter().filter(|m| m.name == "std/string").all(|m| m.is_std), "{names:?}");
}

/// Calls into a linked crate are not visible to the effect summary: a bridge call reports the
/// same effects as the shim's placeholder body (`return 0;`). D-14 lists "analyses of
/// effects/laws" among the dropped guarantees, so this documents the gap; it held as designed.
#[test]
fn probe_bridge_law_over_a_rust_call_is_accepted() {
    let src = "import { isMatch } from \"rust:regex\";\n\
               export function m(s: string): bool {\n  const r = isMatch(\"^a+$\", s);\n  switch (r.kind) {\n    case \"ok\":\n      return r.value;\n    case \"err\":\n      return false;\n  }\n}\n\
               law same(s: string) {\n  m(s) === m(s)\n}\n";
    let ck = check_source(src, &opts());
    assert!(ck.ok(), "{:?}", ck.diagnostics);
}
