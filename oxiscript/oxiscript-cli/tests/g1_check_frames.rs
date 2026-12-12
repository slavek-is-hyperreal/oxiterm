//! G1: `oxi check` reports the frame cap (`OXS-E0434`) like `oxi build`: same code, same function, the span of its declaration;
//! a program with front-end errors is not compiled; `--no-codegen-checks` turns it off.
#![allow(clippy::pedantic, dead_code)]

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

fn tmp(tag: &str) -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let d = std::env::temp_dir().join(format!("oxi-g1-{}-{}-{tag}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}
fn oxi(args: &[&str], dir: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_oxi")).args(args).current_dir(dir).env("NO_COLOR", "1").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).output().unwrap()
}
fn text(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

/// `n` values defined first, all read afterwards: `n` values live at once.
fn wide(n: usize) -> String {
    let mut s = String::from("import { Log } from \"host:log\";\n\nfunction crowded(n: i32): i32 {\n");
    for i in 0..n {
        let _ = writeln!(s, "  const v{i}: i32 = n +% {i};");
    }
    s.push_str("  let t: i32 = 0;\n");
    for i in 0..n {
        let _ = writeln!(s, "  t = t +% v{i};");
    }
    s.push_str("  return t;\n}\n\nexport function main(log: Log): void {\n  log.write(2, `${crowded(1)}`);\n}\n");
    s
}

/// A long function whose values die at once: 6000 statements.
fn long(n: usize) -> String {
    let mut s = String::from("import { Log } from \"host:log\";\n\nfunction chain(n: i32): i32 {\n  let t: i32 = n;\n");
    for i in 0..n {
        let _ = writeln!(s, "  t = t +% ((n +% {i}) *% 3);");
    }
    s.push_str("  return t;\n}\n\nexport function main(log: Log): void {\n  log.write(2, `${chain(1)}`);\n}\n");
    s
}

fn check_json(w: &Path, extra: &[&str]) -> (Option<i32>, serde_json::Value, String) {
    let mut args = vec!["check", "main.oxs", "--json"];
    args.extend_from_slice(extra);
    let o = oxi(&args, w);
    let v = serde_json::from_slice(&o.stdout).unwrap_or(serde_json::Value::Null);
    (o.status.code(), v, text(&o))
}

fn codes(v: &serde_json::Value) -> Vec<String> {
    v["files"][0]["diagnostics"].as_array().or_else(|| v["diagnostics"].as_array()).map_or_else(Vec::new, |a| a.iter().map(|d| d["code"].as_str().unwrap_or("").to_string()).collect())
}

fn diags(v: &serde_json::Value) -> Vec<serde_json::Value> {
    v["files"][0]["diagnostics"].as_array().or_else(|| v["diagnostics"].as_array()).cloned().unwrap_or_default()
}

#[test]
fn check_reports_the_frame_cap_with_the_span_of_the_function() {
    let w = tmp("wide");
    std::fs::write(w.join("main.oxs"), wide(2500)).unwrap();
    let (code, v, t) = check_json(&w, &[]);
    assert_eq!(code, Some(1), "{t}");
    let d: Vec<_> = diags(&v).into_iter().filter(|d| d["code"] == "OXS-E0434").collect();
    assert_eq!(d.len(), 1, "{t}");
    let msg = d[0]["message"].as_str().unwrap();
    assert!(msg.contains("`crowded`") && msg.contains("Split"), "{msg}");
    // `function crowded` is on line 3 of the sample (1-based)
    assert_eq!(d[0]["range"]["start"]["line"], 3, "{t}");
    // the human output carries it too
    let o = oxi(&["check", "main.oxs"], &w);
    assert!(text(&o).contains("OXS-E0434") && text(&o).contains("main.oxs:3"), "{}", text(&o));
}

#[test]
fn check_and_build_agree() {
    for (tag, src, refused) in [("agree-wide", wide(2500), true), ("agree-long", long(6000), false), ("agree-small", wide(100), false)] {
        let w = tmp(tag);
        std::fs::write(w.join("main.oxs"), src).unwrap();
        let (code, v, t) = check_json(&w, &[]);
        let b = oxi(&["build", "main.oxs", "-o", "x.wasm"], &w);
        assert_eq!(codes(&v).contains(&"OXS-E0434".to_string()), refused, "{tag}: check: {t}");
        assert_eq!(text(&b).contains("OXS-E0434"), refused, "{tag}: build: {}", text(&b));
        assert_eq!(code == Some(0), b.status.code() == Some(0), "{tag}: exit codes");
    }
}

#[test]
fn a_program_with_front_end_errors_is_not_compiled() {
    let w = tmp("broken");
    // the too-big function plus one type error elsewhere: only the front-end error is reported
    let src = format!("{}\nexport function bad(a: i32, b: i32): bool {{\n  return a == b;\n}}\n", wide(2500));
    std::fs::write(w.join("main.oxs"), src).unwrap();
    let (code, v, t) = check_json(&w, &[]);
    assert_eq!(code, Some(1), "{t}");
    let c = codes(&v);
    assert!(c.contains(&"OXS-E0005".to_string()), "{t}");
    assert!(!c.contains(&"OXS-E0434".to_string()), "codegen must not run on broken code: {t}");
}

#[test]
fn no_codegen_checks_turns_it_off() {
    let w = tmp("optout");
    std::fs::write(w.join("main.oxs"), wide(2500)).unwrap();
    let (code, v, t) = check_json(&w, &["--no-codegen-checks"]);
    assert_eq!(code, Some(0), "{t}");
    assert!(codes(&v).is_empty(), "{t}");
}

#[test]
fn a_host_function_without_main_is_checked_like_build() {
    let w = tmp("hostonly");
    let src = wide(2500).replace("export function main(log: Log): void {\n  log.write(2, `${crowded(1)}`);\n}\n", "@host export function step(n: i32): i32 {\n  return crowded(n);\n}\n");
    std::fs::write(w.join("main.oxs"), src).unwrap();
    let (code, v, t) = check_json(&w, &[]);
    let b = oxi(&["build", "main.oxs", "-o", "x.wasm"], &w);
    assert!(codes(&v).contains(&"OXS-E0434".to_string()), "{t}");
    assert_eq!(code, Some(1));
    assert!(text(&b).contains("OXS-E0434"), "{}", text(&b));
}

#[test]
fn a_library_module_without_main_is_not_compiled_by_check() {
    let w = tmp("lib");
    // no `main`, no `@host` export: nothing to build, so nothing for the frame check to refuse
    let src = wide(2500).replace("export function main(log: Log): void {\n  log.write(2, `${crowded(1)}`);\n}\n", "export function lib(): i32 {\n  return crowded(1);\n}\n");
    std::fs::write(w.join("main.oxs"), src).unwrap();
    let (code, _v, t) = check_json(&w, &[]);
    assert_eq!(code, Some(0), "{t}");
    // build has no root to lower either: the two agree
    let b = oxi(&["build", "main.oxs", "-o", "x.wasm"], &w);
    assert!(!text(&b).contains("OXS-E0434"), "{}", text(&b));
}

#[test]
fn a_closure_that_is_too_big_points_at_the_function_it_is_in() {
    let w = tmp("closure");
    let mut s = String::from("import { Log } from \"host:log\";\n\nfunction host(n: i32): i32 {\n  const f = (k: i32): i32 => {\n");
    for i in 0..2500 {
        let _ = writeln!(s, "    const v{i}: i32 = k +% {i};");
    }
    s.push_str("    let t: i32 = 0;\n");
    for i in 0..2500 {
        let _ = writeln!(s, "    t = t +% v{i};");
    }
    s.push_str("    return t;\n  };\n  return f(n);\n}\n\nexport function main(log: Log): void {\n  log.write(2, `${host(1)}`);\n}\n");
    std::fs::write(w.join("main.oxs"), s).unwrap();
    let (_code, v, t) = check_json(&w, &[]);
    let d: Vec<_> = diags(&v).into_iter().filter(|d| d["code"] == "OXS-E0434").collect();
    assert_eq!(d.len(), 1, "{t}");
    let msg = d[0]["message"].as_str().unwrap();
    assert!(msg.starts_with("a closure in `host` needs a frame of"), "{msg}");
    assert!(!msg.contains("this is a closure"), "{msg}");
    assert_eq!(d[0]["range"]["start"]["line"], 3, "{t}");
    let b = oxi(&["build", "main.oxs", "-o", "x.wasm"], &w);
    assert!(text(&b).contains("OXS-E0434") && text(&b).contains("a closure"), "{}", text(&b));
}
