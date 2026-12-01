//! BAD ACTOR, stage 8.N slice 1 (`docs/stages/8.N/bad-actor-slice1.md`) and slice 2 (the conscious opt-in): a
//! `rust:` import in the browser playground. The playground never links Rust crates unless its *operator*
//! config allows it (`configure_rust`, a Rust call the page cannot make); the refusal is `OXS-E0412` at the
//! check stage whichever way the binary was built (slice 1 gave `OXS-E0604` or a working program depending on
//! Cargo feature unification, R2-02).

use oxiscript_playground::run::{compile, run_json};

const SRC: &str = r#"import { Log } from "host:log";
import { isMatch } from "rust:regex";

export function main(log: Log): void {
  const r = isMatch("^a+$", "aaa");
  switch (r.kind) {
    case "ok":
      log.write(2, `${r.value}`);
    case "err":
      log.write(2, r.error);
  }
}
"#;

#[test]
fn probe_bridge_playground_rust_import_is_refused_with_the_opt_in_code() {
    let e = compile(SRC).expect_err("the playground must not link a Rust crate by default");
    assert!(e.contains("OXS-E0412"), "{e}");
    assert!(e.contains("not link Rust crates") || e.contains("opt-in"), "{e}");
    let r = run_json(SRC, 4_000_000_000);
    assert!(r.contains("OXS-E0412"), "{r}");
    assert!(!r.contains("OXS-E0604"), "the answer must not depend on the build's features: {r}");
}

/// The attribute of the source is not an opt-in in the playground (a page would grant itself).
#[test]
fn probe_bridge_playground_main_attribute_does_not_opt_in() {
    let src = SRC.replace("export function main", "@rust(\"regex\") export function main");
    let e = compile(&src).expect_err("@rust must not count in the playground");
    assert!(e.contains("OXS-E0412"), "{e}");
}
