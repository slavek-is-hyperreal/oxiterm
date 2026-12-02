//! BAD ACTOR input, 8.N slice 2 (opt-in surface): odd import specs and policy entries. `probe_*` = an attack that
//! must hold: nothing links, nothing panics, the answer is a diagnostic.

use oxiscript_check::{check_source, rust_crates_allowed, CheckOptions, RustPolicy};

fn codes(spec: &str, rust: RustPolicy) -> Vec<String> {
    let src = format!("import * as m from \"{spec}\";\nexport function f(): i32 {{ return 1; }}\n");
    check_source(&src, &CheckOptions { rust, ..CheckOptions::default() }).errors().map(|d| d.code.to_string()).collect()
}

#[test]
fn probe_odd_rust_specs_never_link_and_never_panic() {
    let all = RustPolicy { crates: vec!["regex".into(), "json".into(), "miniz".into(), "./crates/x".into()], honour_main_attribute: true, deny_reason: None };
    for spec in ["rust:Regex", "rust:REGEX", "rust:regex ", "rust: regex", "rust:regex/../json", "rust:regex\\u{0}", "rust:rеgex", "rust:", "rust:/etc/passwd", "rust:../x", "rust:.//crates/x", "rust:./../x"] {
        let c = codes(spec, all.clone());
        assert!(!c.is_empty(), "{spec:?} must not resolve: {c:?}");
        assert!(c.iter().all(|x| x == "OXS-E0302" || x == "OXS-E0412" || x == "OXS-E0413"), "{spec:?}: {c:?}");
    }
}

#[test]
fn probe_policy_entries_are_compared_exactly() {
    for entry in ["regex ", " regex", "REGEX", "reg", "regex2", "*", "", "rust:", "rust:rust:regex"] {
        let c = codes("rust:regex", RustPolicy::allow([entry]));
        assert_eq!(c, vec!["OXS-E0412"], "entry {entry:?}");
    }
}

#[test]
fn probe_allowed_set_is_what_the_codegen_gets() {
    let src = "@rust(\"regex\", \"rust:json\")\nexport function main(): void { }\n";
    let honour = RustPolicy { honour_main_attribute: true, ..RustPolicy::allow(["miniz"]) };
    assert_eq!(rust_crates_allowed(src, &honour), vec!["json", "miniz", "regex"]);
    assert_eq!(rust_crates_allowed(src, &RustPolicy::allow(["miniz"])), vec!["miniz"], "attribute not honoured");
    let deny = RustPolicy { deny_reason: Some("no".into()), ..honour };
    assert_eq!(rust_crates_allowed(src, &deny).len(), 0);
}

#[test]
fn probe_attribute_in_unparseable_or_odd_places() {
    let honour = RustPolicy { honour_main_attribute: true, ..RustPolicy::default() };
    // inside a string / comment: no attribute at all
    let src = "import * as m from \"rust:regex\";\n// @rust(\"regex\")\nconst s: string = \"@rust(\\\"regex\\\")\";\nexport function main(): void { }\n";
    let c: Vec<String> = check_source(src, &CheckOptions { rust: honour.clone(), ..CheckOptions::default() }).errors().map(|d| d.code.to_string()).collect();
    assert_eq!(c, vec!["OXS-E0412"]);
    // a non-main function carrying it
    let src = "import * as m from \"rust:regex\";\n@rust(\"regex\")\nexport function helper(): void { }\nexport function main(): void { }\n";
    let c: Vec<String> = check_source(src, &CheckOptions { rust: honour, ..CheckOptions::default() }).errors().map(|d| d.code.to_string()).collect();
    assert!(c.contains(&"OXS-E0412".to_string()), "{c:?}");
}
