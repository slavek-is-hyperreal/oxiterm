//! 8.N slice 1: bundled `rust:<crate>` shims resolve like `std/*`, with their own gating.

use oxiscript_check::{check_program, check_source, CheckOptions, MapLoader};

fn opts() -> CheckOptions {
    CheckOptions {
        rust: oxiscript_check::RustPolicy::allow([
            "miniz",
            "miniz_oxide",
            "regex",
            "json",
            "serde_json",
            "jiff",
            "image",
            "glam",
            "unicode_segmentation",
            "semver",
            "base64",
            "hex",
            "sha2",
            "crc32fast",
            "url",
            "oxi_algo",
        ]),
        ..CheckOptions::default()
    }
}

#[test]
fn rust_modules_resolve_and_check_cleanly() {
    for (spec, _) in oxiscript_check::std_lib::RUST_MODULES {
        let ck = check_source(
            &format!("import * as m from \"{spec}\";\nexport function f(): i32 {{ return 1; }}\n"),
            &opts(),
        );
        assert!(ck.ok(), "{spec}: {:?}", ck.diagnostics);
    }
    let ck = check_source(
        "import { isMatch } from \"rust:regex\";\nexport function f(): Result<bool, string> { return isMatch(\"a\", \"b\"); }\n",
        &opts(),
    );
    assert!(ck.ok(), "{:?}", ck.diagnostics);
}

#[test]
fn unknown_rust_crate_lists_the_available_crates() {
    let ck = check_source("import { x } from \"rust:nope\";\n", &opts());
    let d = ck.errors().next().expect("expected error");
    assert_eq!(d.code, "OXS-E0302");
    assert!(d.message.contains("rust:regex") && !d.message.contains("std/math"), "{}", d.message);
}

#[test]
fn rust_intrinsic_is_rejected_in_user_code() {
    let src = "@intrinsic(\"rust:oxb_regex_is_match\")\nexport function raw(a: string, b: string): i32 { return 0; }\n";
    let ck = check_source(src, &opts());
    assert!(ck.errors().any(|d| d.code == "OXS-E0123"), "{:?}", ck.diagnostics);
}

#[test]
fn user_cannot_shadow_a_rust_module_via_loader() {
    let mut loader = MapLoader::default();
    loader.0.insert(
        "rust:regex".to_string(),
        "export function isMatch(a: string, b: string): bool { return true; }\n".to_string(),
    );
    let src = "import { isMatch } from \"rust:regex\";\nexport function f(): Result<bool, string> { return isMatch(\"a\", \"b\"); }\n";
    let ck = check_program("main", src, &mut loader, &opts());
    assert!(ck.ok(), "the bundled shim wins: {:?}", ck.diagnostics);
}
