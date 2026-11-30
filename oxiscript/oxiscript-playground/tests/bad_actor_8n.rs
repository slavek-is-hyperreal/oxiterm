//! BAD ACTOR, stage 8.N slice 1 (`docs/stages/8.N/bad-actor-slice1.md`): a `rust:` import in the
//! browser playground. The website bundle is built without the `rust-bridge` feature of
//! `oxiscript-wasm`, so this must be a clear `OXS-E0604`, never a crash. Run it alone
//! (`cargo test -p oxiscript-playground --test bad_actor_8n`): in a workspace-wide build Cargo
//! unifies features and `oxiscript-cli` turns `rust-bridge` on, so the program compiles and runs.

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
fn probe_bridge_playground_rust_import_is_e0604() {
    match compile(SRC) {
        Err(j) => {
            assert!(j.contains("OXS-E0604"), "{j}");
            assert!(j.contains("cannot link Rust crates"), "{j}");
            let r = run_json(SRC, 4_000_000_000);
            assert!(r.contains("OXS-E0604"), "{r}");
        }
        Ok(w) => {
            // built together with `oxiscript-cli` (feature unification): the bridge is linked
            assert!(w.len() > 200_000, "{} bytes", w.len());
            let r = run_json(SRC, 4_000_000_000);
            assert!(r.contains("\"true\""), "{r}");
        }
    }
}
