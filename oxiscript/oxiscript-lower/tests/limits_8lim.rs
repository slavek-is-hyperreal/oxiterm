#![allow(clippy::doc_markdown)]
//! Stage 8.Lim: the lowering writes a program's resource request (the `@limits` attribute of the
//! entry module's `main`, or `Options::limits` from `oxi.toml`) into the manifest, and nothing else
//! can: a program without a request has the manifest it always had.
mod common;

use common::{compile, interfaces};
use oxiscript_abi::limits::{FuelRequest, LimitsRequest};
use oxiscript_abi::manifest::Manifest;
use oxiscript_lower::{compile_source, Options};

fn manifest_of(wasm: &[u8]) -> Manifest {
    // the manifest is the printable-ASCII run that starts at its magic line
    let at = wasm.windows(15).position(|w| w == b"oxi-manifest 1\n").expect("no manifest");
    let end = wasm[at..].iter().position(|b| !(*b == b'\n' || (0x20..0x7f).contains(b))).map_or(wasm.len(), |n| at + n);
    Manifest::parse(std::str::from_utf8(&wasm[at..end]).unwrap()).unwrap()
}

const MAIN: &str = "export function main(): void {}\n";

#[test]
fn no_request_no_line() {
    let w = compile(MAIN);
    assert_eq!(manifest_of(&w).limits, None);
    assert!(!w.windows(7).any(|x| x == b"limits "));
}

#[test]
fn the_attribute_reaches_the_manifest() {
    let w = compile("@limits(fuel: 123456, pump_fuel: 654321, memory: 3)\nexport function main(): void {}\n");
    assert_eq!(
        manifest_of(&w).limits,
        Some(LimitsRequest { fuel: Some(FuelRequest::Finite(123_456)), pump_fuel: Some(654_321), memory_mib: Some(3), module_mib: None })
    );
    let w = compile("@limits(fuel: \"unlimited\")\nexport function main(): void {}\n");
    assert_eq!(manifest_of(&w).limits, Some(LimitsRequest { fuel: Some(FuelRequest::Unlimited), ..Default::default() }));
}

#[test]
fn the_project_request_reaches_the_manifest() {
    let r = LimitsRequest { fuel: Some(FuelRequest::Finite(9)), ..Default::default() };
    let w = compile_source(MAIN, &interfaces(), &Options { limits: Some(r), ..Options::default() }).unwrap();
    assert_eq!(manifest_of(&w).limits, Some(r));
    // an empty request is no request
    let w = compile_source(MAIN, &interfaces(), &Options { limits: Some(LimitsRequest::default()), ..Options::default() }).unwrap();
    assert_eq!(manifest_of(&w).limits, None);
}

#[test]
fn both_places_is_e0431_never_a_silent_winner() {
    let r = LimitsRequest { fuel: Some(FuelRequest::Finite(9)), ..Default::default() };
    let e = compile_source("@limits(fuel: 1)\nexport function main(): void {}\n", &interfaces(), &Options { limits: Some(r), ..Options::default() }).unwrap_err();
    assert!(e.to_string().contains("OXS-E0431"), "{e}");
}

#[test]
fn a_malformed_request_does_not_compile() {
    for bad in ["@limits(fuel: 0)", "@limits(fuel: \"unlimited\", pump_fuel: 5)", "@limits(zzz: 1)", "@limits()"] {
        let e = compile_source(&format!("{bad}\nexport function main(): void {{}}\n"), &interfaces(), &Options::default()).unwrap_err();
        assert!(e.to_string().contains("OXS-E0430"), "{bad}: {e}");
    }
}

#[test]
fn a_linked_rust_crate_cannot_add_a_request() {
    // the bridge blob links foreign code into the module; its manifest is still the one the lowering
    // writes, so a program importing `rust:` crates has no request unless it declared one
    let w = compile("import { isMatch } from \"rust:regex\";\nexport function main(): void { const b = isMatch(\"a\", \"a\"); }\n");
    assert_eq!(manifest_of(&w).limits, None);
    let w = compile("import { isMatch } from \"rust:regex\";\n@limits(fuel: 5)\nexport function main(): void { const b = isMatch(\"a\", \"a\"); }\n");
    assert_eq!(manifest_of(&w).limits.and_then(|l| l.fuel), Some(FuelRequest::Finite(5)));
}

#[test]
fn module_budget_warns_in_notes_without_blocking_and_is_not_in_manifest() {
    use oxiscript_lower::compile_source_with_notes;
    // Linked rust:regex + runtime exceeds 1 MiB, stays well under 8 MiB.
    let src_over = "import { isMatch } from \"rust:regex\";\n@limits(module: 1)\nexport function main(): void { const b = isMatch(\"a\", \"a\"); }\n";
    let (wasm, notes) = compile_source_with_notes(
        src_over,
        &interfaces(),
        &Options {
            rust: oxiscript_check::RustPolicy::allow(["regex"]),
            ..Options::default()
        },
    )
    .expect("budget warning never blocks compilation");
    assert!(wasm.len() > (1 << 20), "expected > 1 MiB, got {}", wasm.len());
    assert_eq!(manifest_of(&wasm).limits, None, "module budget must not enter oxi.manifest");
    assert!(notes.iter().any(|n| n.code == "OXS-W0432"), "{notes:?}");

    let src_under = "import { isMatch } from \"rust:regex\";\n@limits(module: 8)\nexport function main(): void { const b = isMatch(\"a\", \"a\"); }\n";
    let (_, notes_ok) = compile_source_with_notes(
        src_under,
        &interfaces(),
        &Options {
            rust: oxiscript_check::RustPolicy::allow(["regex"]),
            ..Options::default()
        },
    )
    .expect("compiles");
    assert!(!notes_ok.iter().any(|n| n.code == "OXS-W0432"), "{notes_ok:?}");
}
