//! G3 (stage 8.4, D-64 servers): naming an isolate entry from OxiScript (`@isolate_entry`, `oxi.toml` `[isolates]`,
//! `iso.entry(name)`), the child initialiser that does not run `main` again, and what follows (a connection moved into
//! a child, `[limits.connection]`, `serve`, `oxi new --template server`).
#![allow(clippy::pedantic)]
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU32, Ordering};

fn tmp(tag: &str) -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let d = std::env::temp_dir().join(format!("oxi-g3-{}-{}-{tag}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn oxi(args: &[&str], dir: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_oxi")).args(args).current_dir(dir).env("NO_COLOR", "1").output().unwrap()
}

fn out(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn err(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

fn all(o: &Output) -> String {
    format!("{}{}", out(o), err(o))
}

const START_BY_NAME: &str = r#"import { Log } from "host:log";
import { Iso } from "host:iso";

@isolate_entry
export function worker(log: Log, arg: i32): i32 {
  log.write(2, `worker got ${arg}`);
  return arg + 1;
}

async function go(log: Log, iso: Iso): Result<i32, i32> {
  const e = iso.entry("worker")?;
  const ch = iso.channel(2)?;
  const v = await iso.start_async(e, ch, 0, 5)?;
  log.write(2, `child result ${v}`);
  return Ok(v);
}

export async function main(log: Log, iso: Iso): void {
  log.write(2, "main runs once");
  const r = await go(log, iso);
  switch (r.kind) {
    case "ok":
      log.write(2, "done");
    case "err":
      log.write(2, `start refused: ${r.error}`);
  }
}
"#;

#[test]
fn an_isolate_entry_is_started_by_name_and_main_does_not_run_in_the_child() {
    let d = tmp("byname");
    std::fs::write(d.join("main.oxs"), START_BY_NAME).unwrap();
    let c = oxi(&["check", "main.oxs"], &d);
    assert_eq!(c.status.code(), Some(0), "{}", all(&c));
    for sched in ["det", "par", "par:4"] {
        let o = oxi(&["run", "main.oxs", "--sched", sched], &d);
        assert_eq!(o.status.code(), Some(0), "{sched}: {}", all(&o));
        let t = out(&o);
        // main ran exactly once: the child ran its entry, not the program again
        assert_eq!(t.matches("main runs once").count(), 1, "{sched}: {t}");
        assert!(t.contains("worker got 5"), "{sched}: {t}");
        assert!(t.contains("child result 6"), "{sched}: {t}");
        assert!(t.contains("done"), "{sched}: {t}");
    }
}

#[test]
fn an_unknown_entry_name_is_bad_entry_at_run_time_and_a_manifest_name_works_like_the_attribute() {
    let d = tmp("manifest");
    let src = START_BY_NAME.replace("@isolate_entry\n", "").replace("\"worker\"", "\"wrkr\"");
    std::fs::write(d.join("main.oxs"), &src).unwrap();
    std::fs::write(d.join("oxi.toml"), "[package]\nname = \"p\"\nversion = \"0.1.0\"\nneeds = [\"host:log@1\", \"host:iso@1\"]\n\n[isolates]\nentries = [\"worker\"]\n").unwrap();
    let o = oxi(&["run", "main.oxs"], &d);
    assert_eq!(o.status.code(), Some(0), "{}", all(&o));
    // `wrkr` is not an entry: the lookup answers 22 (BadEntry)
    assert!(out(&o).contains("start refused: 22"), "{}", all(&o));
    // with the right name the manifest alone makes `worker` an entry
    std::fs::write(d.join("main.oxs"), START_BY_NAME.replace("@isolate_entry\n", "")).unwrap();
    let o = oxi(&["run", "main.oxs"], &d);
    assert_eq!(o.status.code(), Some(0), "{}", all(&o));
    assert!(out(&o).contains("child result 6"), "{}", all(&o));
}

#[test]
fn entry_declarations_are_checked() {
    let d = tmp("bad");
    let cases: &[(&str, &str)] = &[
        // a capability a child cannot receive
        ("import { Fs } from \"host:fs\";\n@isolate_entry\nexport function w(fs: Fs): void {\n}\nexport function main(): void {\n}\n", "cannot receive"),
        // not exported
        ("@isolate_entry\nfunction w(): void {\n}\nexport function main(): void {\n}\n", "must be exported"),
        // the wrong result type
        ("@isolate_entry\nexport function w(): string {\n  return \"x\";\n}\nexport function main(): void {\n}\n", "returns"),
        // an argument that is not the last `i32`
        ("@isolate_entry\nexport function w(a: i64): void {\n}\nexport function main(): void {\n}\n", "not a capability"),
        // `@host` as well
        ("@isolate_entry\n@host\nexport function w(): void {\n}\nexport function main(): void {\n}\n", "cannot also be `@host`"),
        // generic
        ("@isolate_entry\nexport function w<T>(a: T): void {\n}\nexport function main(): void {\n}\n", "generic"),
    ];
    for (i, (src, want)) in cases.iter().enumerate() {
        let f = format!("c{i}.oxs");
        std::fs::write(d.join(&f), src).unwrap();
        let o = oxi(&["check", &f, "--json"], &d);
        let t = all(&o);
        assert_eq!(o.status.code(), Some(1), "case {i}: {t}");
        assert!(t.contains("OXS-E0450"), "case {i}: {t}");
        assert!(t.contains(want), "case {i} wants `{want}`: {t}");
    }
    // a manifest name that is no exported function
    std::fs::write(d.join("oxi.toml"), "[package]\nname = \"p\"\nversion = \"0.1.0\"\nneeds = []\n\n[isolates]\nentries = [\"ghost\"]\n").unwrap();
    std::fs::write(d.join("main.oxs"), "export function main(): void {\n}\n").unwrap();
    let o = oxi(&["check", "main.oxs"], &d);
    assert_eq!(o.status.code(), Some(1), "{}", all(&o));
    assert!(all(&o).contains("OXS-E0451") && all(&o).contains("ghost"), "{}", all(&o));
    // `oxi explain` knows both codes
    for c in ["OXS-E0450", "OXS-E0451"] {
        let o = oxi(&["explain", c], &d);
        assert_eq!(o.status.code(), Some(0), "{c}");
    }
}
