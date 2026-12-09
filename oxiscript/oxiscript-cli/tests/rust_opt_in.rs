//! 8.N slice 2: the conscious opt-in on every `oxi` path (check, run, build), the notice, and the adversarial
//! shapes of the opt-in surface (`oxi.toml` `[rust]`, `@rust` on `main`).

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU32, Ordering};

fn tmp(tag: &str) -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let d = std::env::temp_dir().join(format!("oxi-rust-optin-{}-{}-{tag}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn oxi(args: &[&str], dir: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_oxi")).args(args).current_dir(dir).env("NO_COLOR", "1").output().unwrap()
}

fn text(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

const BODY: &str = "import { Log } from \"host:log\";\nimport { isMatch } from \"rust:regex\";\n";
const MAIN: &str = "export function main(log: Log): void {\n  const r = isMatch(\"^a+$\", \"aaa\");\n  switch (r.kind) {\n    case \"ok\":\n      log.write(2, `${r.value}`);\n    case \"err\":\n      log.write(2, r.error);\n  }\n}\n";

fn single(dir: &Path, attr: &str) -> PathBuf {
    let p = dir.join("prog.oxs");
    std::fs::write(&p, format!("{BODY}{attr}{MAIN}")).unwrap();
    p
}

fn project(dir: &Path, rust_table: &str, main_attr: &str) {
    std::fs::write(dir.join("oxi.toml"), format!("[package]\nname = \"demo\"\nversion = \"0.1.0\"\nneeds = [\"host:log@1\"]\n{rust_table}")).unwrap();
    std::fs::write(dir.join("main.oxs"), format!("{BODY}{main_attr}{MAIN}")).unwrap();
}

fn codes(o: &Output) -> Vec<String> {
    let v: Value = serde_json::from_slice(&o.stdout).unwrap_or_else(|e| panic!("not JSON ({e}): {}", text(o)));
    v["diagnostics"].as_array().unwrap().iter().map(|d| d["code"].as_str().unwrap().to_string()).collect()
}

#[test]
fn single_file_without_opt_in_is_refused_on_check_run_and_build() {
    let d = tmp("none");
    let p = single(&d, "");
    let o = oxi(&["check", p.to_str().unwrap(), "--json"], &d);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    assert_eq!(codes(&o), vec!["OXS-E0412"]);
    for cmd in ["run", "build"] {
        let o = oxi(&[cmd, p.to_str().unwrap()], &d);
        assert_eq!(o.status.code(), Some(1), "{cmd}: {}", text(&o));
        assert!(text(&o).contains("OXS-E0412") && text(&o).contains("opt-in"), "{cmd}: {}", text(&o));
    }
    assert!(!d.join("prog.wasm").exists());
}

#[test]
fn main_attribute_opts_in_a_single_file_and_the_report_lists_it() {
    let d = tmp("attr");
    let p = single(&d, "@rust(\"regex\")\n");
    let o = oxi(&["check", p.to_str().unwrap(), "--json"], &d);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["rust"]["opt_in"], serde_json::json!(["regex"]));
    assert_eq!(v["rust"]["linked"], serde_json::json!(["regex"]));
    assert!(v["notes"].to_string().contains("build script"), "trust-model notice missing: {}", v["notes"]);
    let o = oxi(&["run", p.to_str().unwrap(), "--fuel", "4000000000"], &d);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    assert!(String::from_utf8_lossy(&o.stdout).contains("true"), "{}", text(&o));
    assert!(text(&o).contains("build script"), "notice on run: {}", text(&o));
    let o = oxi(&["build", p.to_str().unwrap()], &d);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
}

#[test]
fn manifest_table_opts_in_a_project() {
    let d = tmp("toml");
    project(&d, "[rust]\ncrates = [\"regex\"]\n", "");
    let o = oxi(&["check", "--json"], &d);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["rust"]["opt_in"], serde_json::json!(["regex"]));
    // `rust:` prefix in the list is accepted
    project(&d, "[rust]\ncrates = [\"rust:regex\"]\n", "");
    assert_eq!(oxi(&["check", "--json"], &d).status.code(), Some(0));
}

/// In a project the attribute is not an opt-in: `oxi check .` treats every file as an entry, so a library
/// file with its own `main` must not opt itself in. Only `[rust] crates` counts.
#[test]
fn main_attribute_is_ignored_in_a_project() {
    let d = tmp("projattr");
    project(&d, "", "@rust(\"regex\")\n");
    let o = oxi(&["check", "--json"], &d);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    assert_eq!(codes(&o), vec!["OXS-E0412"]);
    // a library file with a `main` and the attribute, next to an opted-out main
    let d = tmp("projlib");
    project(&d, "", "");
    std::fs::write(d.join("main.oxs"), "import { Log } from \"host:log\";\nexport function main(log: Log): void { log.write(2, \"x\"); }\n").unwrap();
    std::fs::write(d.join("lib.oxs"), format!("{BODY}@rust(\"regex\")\n{MAIN}")).unwrap();
    let o = oxi(&["check", "--json"], &d);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    assert!(codes(&o).contains(&"OXS-E0412".to_string()), "{}", text(&o));
}

#[test]
fn manifest_names_are_exact_and_validated() {
    // another crate, wrong case, wildcard: all refused
    for list in ["\"json\"", "\"Regex\"", "\"REGEX\"", "\"re*\""] {
        let d = tmp("exact");
        project(&d, &format!("[rust]\ncrates = [{list}]\n"), "");
        let o = oxi(&["check", "--json"], &d);
        let expect = if list == "\"re*\"" { Some(2) } else { Some(1) };
        assert_eq!(o.status.code(), expect, "{list}: {}", text(&o));
    }
    // a malformed table is a configuration error, not an opt-in
    let d = tmp("bad");
    project(&d, "[rust]\ncrates = \"regex\"\n", "");
    assert_eq!(oxi(&["check"], &d).status.code(), Some(2));
}

#[test]
fn programs_without_rust_have_no_rust_field_and_no_notice() {
    let d = tmp("plain");
    let p = d.join("p.oxs");
    std::fs::write(&p, "import { Log } from \"host:log\";\nexport function main(log: Log): void { log.write(2, \"hi\"); }\n").unwrap();
    let o = oxi(&["check", p.to_str().unwrap(), "--json"], &d);
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert!(v.get("rust").is_none(), "{v}");
    assert!(!text(&o).contains("build script"));
}

#[test]
fn slice3_bindgen_doc_oxs_blocks_check() {
    let md_path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/stages/8.N/implementation-slice3-bindgen.md");
    let md = std::fs::read_to_string(&md_path).expect("read slice3-bindgen doc");
    let mut lines = md.lines().enumerate();
    let mut checked = 0usize;
    while let Some((ln, line)) = lines.next() {
        let Some(info) = line.trim_start().strip_prefix("```") else {
            continue;
        };
        if info.trim() != "oxs" {
            for (_, inner_line) in lines.by_ref() {
                if inner_line.trim_start().starts_with("```") {
                    break;
                }
            }
            continue;
        }
        let mut body = String::new();
        for (_, inner_line) in lines.by_ref() {
            if inner_line.trim_start().starts_with("```") {
                break;
            }
            body.push_str(inner_line);
            body.push('\n');
        }
        let dir = tmp("doc_s3");
        let path = dir.join("snippet.oxs");
        std::fs::write(&path, &body).unwrap();
        let out = oxi(&["check", path.to_str().unwrap(), "--json"], &dir);
        let parsed: Value =
            serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("not json: {e}"));
        assert_eq!(parsed["ok"], true, "line {} failed oxi check:\n{parsed}\n{body}", ln + 1);
        checked += 1;
    }
    assert!(checked >= 1);
}
