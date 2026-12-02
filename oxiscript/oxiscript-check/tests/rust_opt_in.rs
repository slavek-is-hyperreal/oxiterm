//! 8.N slice 2, item 1: the conscious opt-in for `rust:` imports (owner 2026-12-01, BAD ACTOR R2-02).
//! Every `rust:` import is refused with `OXS-E0412` unless the caller named the crate (or, for `oxi` on a single
//! file, `main` carries `@rust("crate")`). The answer is a property of the options, not of how the binary was built.

use oxiscript_check::{check_program, check_source, rust_crates_allowed, CheckOptions, MapLoader, RustPolicy};
use std::collections::HashMap;

const USE: &str = "import { isMatch } from \"rust:regex\";\nexport function f(): Result<bool, string> { return isMatch(\"a\", \"b\"); }\n";

fn codes(src: &str, rust: RustPolicy) -> Vec<String> {
    check_source(src, &CheckOptions { rust, ..CheckOptions::default() }).errors().map(|d| d.code.to_string()).collect()
}

#[test]
fn default_policy_refuses_every_rust_import() {
    for spec in ["rust:regex", "rust:miniz", "rust:json", "rust:./crates/x"] {
        let src = format!("import * as m from \"{spec}\";\nexport function f(): i32 {{ return 1; }}\n");
        assert_eq!(codes(&src, RustPolicy::default()), vec!["OXS-E0412"], "{spec}");
    }
}

#[test]
fn refusal_names_the_crate_and_the_trust_model() {
    let ck = check_source(USE, &CheckOptions::default());
    let d = ck.errors().next().expect("a refusal");
    assert_eq!(d.code, "OXS-E0412");
    for want in ["rust:regex", "opt-in", "build.rs", "proc-macros", "oxi.toml", "@rust(\"regex\")", "<script lang=\"oxs\">"] {
        assert!(d.message.contains(want), "missing {want:?} in: {}", d.message);
    }
}

#[test]
fn naming_the_crate_allows_exactly_that_crate() {
    assert_eq!(codes(USE, RustPolicy::allow(["regex"])).len(), 0);
    assert!(codes(USE, RustPolicy::allow(["rust:regex"])).is_empty(), "prefix accepted");
    assert_eq!(codes(USE, RustPolicy::allow(["json"])), vec!["OXS-E0412"], "another crate is not an opt-in");
    assert_eq!(codes(USE, RustPolicy::allow(["regex2", "re"])), vec!["OXS-E0412"], "no prefix matching");
    assert_eq!(codes(USE, RustPolicy::allow(["*"])), vec!["OXS-E0412"], "no wildcard");
}

#[test]
fn main_attribute_counts_only_when_honoured() {
    let with_attr = format!("{USE}@rust(\"regex\")\nexport function main(): void {{ }}\n");
    // not honoured (page script, playground): refused although the source names the crate
    assert_eq!(codes(&with_attr, RustPolicy::default()), vec!["OXS-E0412"]);
    // honoured (`oxi` on a single file)
    let honour = RustPolicy { honour_main_attribute: true, ..RustPolicy::default() };
    assert_eq!(codes(&with_attr, honour.clone()).len(), 0);
    // the attribute names one crate: another import is still refused
    let other = with_attr.replace("\"regex\")\nexport", "\"json\")\nexport");
    assert_eq!(codes(&other, honour.clone()), vec!["OXS-E0412"]);
    // the attribute only counts on `main`
    let on_other = with_attr.replace("export function main", "export function other");
    assert_eq!(codes(&on_other, honour), vec!["OXS-E0412"]);
}

#[test]
fn deny_reason_wins_over_everything() {
    let with_attr = format!("{USE}@rust(\"regex\")\nexport function main(): void {{ }}\n");
    let p = RustPolicy {
        crates: vec!["regex".into()],
        honour_main_attribute: true,
        deny_reason: Some("the operator forbids linked crates".to_string()),
    };
    let ck = check_source(&with_attr, &CheckOptions { rust: p.clone(), ..CheckOptions::default() });
    let d = ck.errors().next().expect("refused");
    assert_eq!(d.code, "OXS-E0412");
    assert!(d.message.contains("the operator forbids linked crates"), "{}", d.message);
    assert_eq!(rust_crates_allowed(&with_attr, &p).len(), 0);
}

#[test]
fn imports_of_every_module_are_gated_not_only_the_entry() {
    let mut m = HashMap::new();
    m.insert("main".to_string(), "import { g } from \"./lib\";\nexport function f(): i32 { return g(); }\n".to_string());
    m.insert("lib".to_string(), "import { isMatch } from \"rust:regex\";\nexport function g(): i32 { return 1; }\n".to_string());
    let run = |rust: RustPolicy| {
        let mut l = MapLoader(m.clone());
        let src = m["main"].clone();
        check_program("main", &src, &mut l, &CheckOptions { rust, ..CheckOptions::default() }).errors().map(|d| d.code.to_string()).collect::<Vec<_>>()
    };
    assert_eq!(run(RustPolicy::default()), vec!["OXS-E0412"]);
    // the attribute is read on the entry module only: a `@rust` in a library module is no opt-in
    assert_eq!(run(RustPolicy::allow(["regex"])).len(), 0);
    let mut m2 = m.clone();
    m2.insert("lib".to_string(), format!("@rust(\"regex\")\nexport function main(): void {{ }}\n{}", m["lib"]));
    let mut l = MapLoader(m2.clone());
    let honour = RustPolicy { honour_main_attribute: true, ..RustPolicy::default() };
    let e: Vec<String> = check_program("main", &m2["main"], &mut l, &CheckOptions { rust: honour, ..CheckOptions::default() }).errors().map(|d| d.code.to_string()).collect();
    assert_eq!(e, vec!["OXS-E0412"], "{e:?}");
}

#[test]
fn rust_attribute_shape_is_validated() {
    let honour = RustPolicy { honour_main_attribute: true, ..RustPolicy::default() };
    for bad in ["@rust\nexport function main(): void { }\n", "@rust(1)\nexport function main(): void { }\n", "@rust(a: \"x\")\nexport function main(): void { }\n"] {
        assert_eq!(codes(bad, honour.clone()), vec!["OXS-E0123"], "{bad}");
    }
    assert_eq!(codes("@rust(\"regex\", \"json\")\nexport function main(): void { }\n", honour).len(), 0);
}

#[test]
fn a_program_without_rust_imports_is_unchanged() {
    let src = "import { sqrt } from \"std/math\";\nexport function f(x: f64): f64 { return sqrt(x); }\n";
    assert_eq!(codes(src, RustPolicy::default()).len(), 0);
}

#[test]
fn local_crate_without_a_loader_is_refused_even_when_opted_in() {
    let src = "import { f } from \"rust:./crates/geom\";\nexport function g(): i32 { return 1; }\n";
    assert_eq!(codes(src, RustPolicy::allow(["./crates/geom"])), vec!["OXS-E0413"]);
}
