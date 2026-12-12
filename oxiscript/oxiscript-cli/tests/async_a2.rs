//! 8.4 A2 end to end: `oxi check` accepts the async syntax, `oxi check --fix` applies the `E0800` / `W0800`
//! fixes, `oxi fmt` formats it, and `oxi build` / `oxi run` refuse it until step A3.

use serde_json::Value;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

fn tmp(tag: &str) -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let d = std::env::temp_dir().join(format!("oxi-a2-{}-{}-{tag}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn oxi(args: &[&str], dir: &std::path::Path, stdin: &str) -> Output {
    let mut c = Command::new(env!("CARGO_BIN_EXE_oxi"))
        .args(args)
        .current_dir(dir)
        .env("NO_COLOR", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    c.stdin.take().unwrap().write_all(stdin.as_bytes()).unwrap();
    c.wait_with_output().unwrap()
}

fn codes(o: &Output) -> Vec<String> {
    let v: Value = serde_json::from_slice(&o.stdout).unwrap_or_else(|e| panic!("not JSON ({e}): {}", String::from_utf8_lossy(&o.stdout)));
    v["diagnostics"].as_array().unwrap().iter().map(|d| d["code"].as_str().unwrap().to_string()).collect()
}

const WORK: &str = "async function work(): i32 {\n  return 1;\n}\n";

#[test]
fn check_fix_inserts_the_missing_async() {
    let d = tmp("fix");
    let src = format!("{WORK}export function g(): i32 {{\n  return await work();\n}}\n");
    std::fs::write(d.join("a.oxs"), &src).unwrap();
    let o = oxi(&["check", "--json", "a.oxs"], &d, "");
    assert!(codes(&o).contains(&"OXS-E0800".to_string()), "{:?}", codes(&o));
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    let dg = v["diagnostics"].as_array().unwrap().iter().find(|x| x["code"] == "OXS-E0800").unwrap();
    assert_eq!(dg["fixes"][0]["applicability"], "machine-applicable");
    let o = oxi(&["check", "--fix", "a.oxs"], &d, "");
    let fixed = std::fs::read_to_string(d.join("a.oxs")).unwrap();
    assert_eq!(fixed, format!("{WORK}export async function g(): i32 {{\n  return await work();\n}}\n"), "{}", String::from_utf8_lossy(&o.stderr));
}

#[test]
fn the_w0800_fix_is_offered_but_never_applied_automatically() {
    let d = tmp("fixw");
    // `work` never awaits, but its caller awaits it: removing `async` would break the caller
    let src = format!("{WORK}export async function g(): i32 {{\n  return await work();\n}}\n");
    std::fs::write(d.join("a.oxs"), &src).unwrap();
    let o = oxi(&["check", "--json", "a.oxs"], &d, "");
    assert_eq!(codes(&o), vec!["OXS-W0800"]);
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["diagnostics"][0]["fixes"][0]["applicability"], "maybe-incorrect", "{v}");
    oxi(&["check", "--fix", "a.oxs"], &d, "");
    assert_eq!(std::fs::read_to_string(d.join("a.oxs")).unwrap(), src, "--fix must leave it alone");
    // applying the edit by hand shows why
    std::fs::write(d.join("b.oxs"), src.replacen("async function work", "function work", 1)).unwrap();
    assert!(codes(&oxi(&["check", "--json", "b.oxs"], &d, "")).contains(&"OXS-E0100".to_string()));
}

#[test]
fn fmt_formats_async_syntax() {
    let d = tmp("fmt");
    let src = "async function f(p:Pending<i32>):Result<i32,i32>{const a=await p?;const b=await (p?);\ndefer{cleanup();}\nselect{case v=await q():log(v);case _=await r():log(0);}\nreturn Ok(a);}\n";
    let o = oxi(&["fmt", "--stdin"], &d, src);
    assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stderr));
    let out = String::from_utf8(o.stdout).unwrap();
    assert!(out.contains("const a = await p?;") && out.contains("const b = await (p?);"), "{out}");
    assert!(out.contains("defer {\n    cleanup();\n  }") && out.contains("select {\n    case v = await q():\n      log(v);"), "{out}");
    let again = oxi(&["fmt", "--stdin"], &d, &out);
    assert_eq!(String::from_utf8(again.stdout).unwrap(), out);
}

#[test]
fn an_async_program_checks_builds_and_runs() {
    // stage 8.4 step A3: the A2 version of this test asserted the `OXS-E0700` refusal of `build` and `run`
    let d = tmp("build");
    let src = "import { Log } from \"host:log\";\nasync function w(): i32 {\n  return 1;\n}\nexport async function main(log: Log): void {\n  const n = await w();\n  log.write(2, `n = ${n}`);\n}\n";
    std::fs::write(d.join("main.oxs"), src).unwrap();
    let o = oxi(&["check", "--json", "main.oxs"], &d, "");
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["ok"], true, "{v}");
    let o = oxi(&["build", "main.oxs", "-o", "out.wasm"], &d, "");
    assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(d.join("out.wasm").exists());
    let o = oxi(&["run", "main.oxs"], &d, "");
    let all = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    assert_eq!(o.status.code(), Some(0), "{all}");
    assert!(all.contains("n = 1"), "{all}");
}

#[test]
fn oxi_run_drives_a_program_that_needs_many_scheduler_turns() {
    // 200 children that each park once: more than the 64 polls of one scheduler turn, so `oxi run` has to keep
    // ticking until the run queue is empty
    let d = tmp("many");
    let src = "import { Log } from \"host:log\";\nasync function nop(): void {\n}\nasync function pause(): void {\n  await scope(async (s: Scope): void => {\n    const t = s.spawn(nop());\n    await t;\n  });\n}\nasync function one(n: i32): i32 {\n  await pause();\n  return n;\n}\nexport async function main(log: Log): void {\n  const total = await scope(async (s: Scope): i32 => {\n    let total = 0;\n    for (const i of range(0, 200)) {\n      const t = s.spawn(one(i));\n      total = total + (await t);\n    }\n    return total;\n  });\n  log.write(2, `total ${total}`);\n}\n";
    std::fs::write(d.join("main.oxs"), src).unwrap();
    let o = oxi(&["run", "main.oxs"], &d, "");
    let all = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    assert_eq!(o.status.code(), Some(0), "{all}");
    assert!(all.contains("total 19900"), "{all}");
}

#[test]
fn explain_knows_the_new_codes() {
    let d = tmp("explain");
    for c in ["OXS-E0800", "OXS-E0801", "OXS-E0802", "OXS-E0803", "OXS-E0804", "OXS-E0805", "OXS-E0808", "OXS-W0800"] {
        let o = oxi(&["explain", c], &d, "");
        assert_eq!(o.status.code(), Some(0), "{c}");
        assert!(String::from_utf8_lossy(&o.stdout).contains(c), "{c}");
    }
}
