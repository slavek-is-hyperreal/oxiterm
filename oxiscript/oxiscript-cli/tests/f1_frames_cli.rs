//! F1: `oxi build` refuses a function whose frame is above the host limit (`OXS-E0434`, naming the function) and
//! builds a long function whose values are short-lived; `oxi explain OXS-E0443` exists for the time-limit stop.
#![allow(clippy::pedantic, dead_code)]

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

fn tmp(tag: &str) -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let d = std::env::temp_dir().join(format!("oxi-f1-{}-{}-{tag}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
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

#[test]
fn a_function_with_thousands_of_live_values_is_refused_by_build_naming_it() {
    let w = tmp("wide");
    std::fs::write(w.join("main.oxs"), wide(2500)).unwrap();
    let o = oxi(&["build", "main.oxs", "-o", "x.wasm"], &w);
    assert_ne!(o.status.code(), Some(0), "{}", text(&o));
    let t = text(&o);
    assert!(t.contains("OXS-E0434"), "{t}");
    assert!(t.contains("crowded"), "names the function: {t}");
    assert!(t.contains("Split"), "{t}");
    assert!(!w.join("x.wasm").exists(), "no module is written");
}

#[test]
fn a_long_function_of_short_lived_values_builds_and_runs() {
    let w = tmp("long");
    std::fs::write(w.join("main.oxs"), long(6000)).unwrap();
    let o = oxi(&["build", "main.oxs", "-o", "x.wasm"], &w);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    let o = oxi(&["run", "main.oxs"], &w);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    let want = (0..6000i32).fold(1i32, |t, i| t.wrapping_add((1 + i).wrapping_mul(3)));
    assert!(text(&o).contains(&want.to_string()), "{}", text(&o));
}

#[test]
fn the_time_limit_code_is_registered_and_explained() {
    let w = tmp("explain");
    let o = oxi(&["explain", "OXS-E0443"], &w);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    let t = text(&o);
    assert!(t.contains("Time limit reached"), "{t}");
    assert!(t.contains("--wall-limit") && t.contains("--time-limit"), "{t}");
    let o = oxi(&["explain", "OXS-E0424"], &w);
    assert!(text(&o).contains("Capability denied"), "{}", text(&o));
}
