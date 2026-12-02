//! BAD ACTOR round 1 on 8.N slice 2 (`docs/stages/8.N/bad-actor-slice2.md`). `n2_*` reproduce a finding (they
//! failed before its fix); `probe_*` are attacks that held.

use oxiscript_check::{check_program, check_source, rust_crates_allowed, CheckOptions, MapLoader, RustPolicy};
use std::collections::HashMap;

const IMPORT: &str = "import { isMatch } from \"rust:regex\";\n";

fn honour() -> RustPolicy {
    RustPolicy { honour_main_attribute: true, ..RustPolicy::default() }
}

fn errors(src: &str, rust: RustPolicy) -> Vec<(String, String)> {
    check_source(src, &CheckOptions { rust, ..CheckOptions::default() }).errors().map(|d| (d.code.to_string(), d.message.clone())).collect()
}

fn codes(src: &str, rust: RustPolicy) -> Vec<String> {
    errors(src, rust).into_iter().map(|(c, _)| c).collect()
}

/// N2-04: `@rust` anywhere but on `main` was accepted and silently ignored.
#[test]
fn n2_04_rust_attribute_off_main_is_an_error() {
    for src in [
        "@rust(\"regex\")\nexport function helper(): void { }\nexport function main(): void { }\n",
        "@rust(\"regex\")\nexport const k: i32 = 1;\nexport function main(): void { }\n",
        "@rust(\"regex\")\nstruct P {\n  x: i32;\n}\nexport function main(): void { }\n",
        "export function main(): void {\n  @rust(\"regex\")\n  function inner(): void { }\n  inner();\n}\n",
    ] {
        let c = codes(src, honour());
        assert!(c.contains(&"OXS-E0123".to_string()), "{src}: {c:?}");
    }
    // on main it is fine (no import: nothing to refuse)
    assert_eq!(codes("@rust(\"regex\")\nexport function main(): void { }\n", honour()), Vec::<String>::new());
}

/// N2-04: where the attribute is not honoured (a project, a page, the playground) the refusal must say so instead
/// of suggesting the very attribute the user already wrote.
#[test]
fn n2_04_ignored_attribute_is_explained_in_the_refusal() {
    let src = format!("{IMPORT}@rust(\"regex\")\nexport function main(): void {{ }}\n");
    let e = errors(&src, RustPolicy::default());
    assert_eq!(e.len(), 1, "{e:?}");
    assert_eq!(e[0].0, "OXS-E0412");
    assert!(e[0].1.contains("does not count here"), "{}", e[0].1);
    // without the attribute the text stays as it was
    let e = errors(&format!("{IMPORT}export function main(): void {{ }}\n"), RustPolicy::default());
    assert!(!e[0].1.contains("does not count here"), "{}", e[0].1);
}

#[test]
fn probe_rust_and_limits_on_main_in_both_orders() {
    for attrs in ["@rust(\"regex\")\n@limits(fuel: 50000000, memory: 64)\n", "@limits(fuel: 50000000, memory: 64)\n@rust(\"regex\")\n"] {
        let src = format!("{IMPORT}{attrs}export function main(): void {{ }}\n");
        assert_eq!(codes(&src, honour()), Vec::<String>::new(), "{attrs}");
        assert_eq!(rust_crates_allowed(&src, &honour()), vec!["regex"]);
        // not honoured: the import is refused, `@limits` is untouched
        assert_eq!(codes(&src, RustPolicy::default()), vec!["OXS-E0412"], "{attrs}");
    }
    // two `@rust` on main add up; `@limits` twice is still its own error
    let src = format!("{IMPORT}import {{ pretty }} from \"rust:json\";\n@rust(\"regex\")\n@rust(\"json\")\nexport function main(): void {{ }}\n");
    assert_eq!(codes(&src, honour()), Vec::<String>::new());
}

#[test]
fn probe_operator_deny_beats_attribute_and_list() {
    let src = format!("{IMPORT}@rust(\"regex\")\nexport function main(): void {{ }}\n");
    let deny = RustPolicy { crates: vec!["regex".into()], honour_main_attribute: true, deny_reason: Some("operator says no".into()) };
    let e = errors(&src, deny.clone());
    assert_eq!(e.len(), 1, "{e:?}");
    assert!(e[0].0 == "OXS-E0412" && e[0].1.contains("operator says no"), "{e:?}");
    assert_eq!(rust_crates_allowed(&src, &deny).len(), 0);
}

/// The same refused spec reached from two modules, and a library that imports a crate the entry did not name:
/// every occurrence is refused; nothing is cached across modules by `by_name`.
#[test]
fn probe_refusal_holds_for_every_importer() {
    let mut m: HashMap<String, String> = HashMap::new();
    m.insert("main".into(), format!("{IMPORT}import {{ g }} from \"./lib\";\n@rust(\"json\")\nexport function main(): void {{ g(); }}\n"));
    m.insert("lib".into(), format!("{IMPORT}export function g(): void {{ }}\n"));
    let mut l = MapLoader(m.clone());
    let c: Vec<String> = check_program("main", &m["main"], &mut l, &CheckOptions { rust: honour(), ..CheckOptions::default() }).errors().map(|d| d.code.to_string()).collect();
    assert_eq!(c, vec!["OXS-E0412", "OXS-E0412"], "{c:?}");
}
