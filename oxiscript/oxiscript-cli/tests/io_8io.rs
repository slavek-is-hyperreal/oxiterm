//! Stage 8.IO slice 1: `host:clock@1` and `host:fs@1` through the real `oxi` binary.
//!
//! Directories are made under `TMPDIR`. The escape probes are OxiScript programs: the program asks
//! for the escape, the host answers with a status, and the files outside the grant are checked.
#![cfg(unix)]
#![allow(clippy::doc_markdown, clippy::too_many_lines, clippy::many_single_char_names, clippy::needless_pass_by_value)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

fn tmp(tag: &str) -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let d = std::env::temp_dir().join(format!("oxi-io-test-{}-{}-{tag}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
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

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

/// `w/grant` (empty), `w/outside/secret.txt`, and `w/main.oxs` = `src`.
fn world(tag: &str, src: &str) -> PathBuf {
    let w = tmp(tag);
    std::fs::create_dir_all(w.join("grant")).unwrap();
    std::fs::create_dir_all(w.join("outside")).unwrap();
    std::fs::write(w.join("outside/secret.txt"), "TOP SECRET").unwrap();
    std::fs::write(w.join("main.oxs"), src).unwrap();
    w
}

fn secret_intact(w: &Path) {
    assert_eq!(std::fs::read_to_string(w.join("outside/secret.txt")).unwrap(), "TOP SECRET");
    let names: Vec<_> = std::fs::read_dir(w.join("outside")).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(names.len(), 1, "something appeared outside the grant: {names:?}");
}

const ROUND_TRIP: &str = r#"import { Log } from "host:log";
import { Fs } from "host:fs";

function work(log: Log, fs: Fs): Result<i32, i32> {
  const dir = fs.root(0)?;
  fs.write_file(dir, "notes.txt", "zażółć".bytes())?;
  fs.append(dir, "notes.txt", " gęślą".bytes())?;
  log.write(2, `text: ${fs.read_str(dir, "notes.txt", 0, 100)?}`);
  log.write(2, `size: ${fs.size(dir, "notes.txt")?}`);
  fs.mkdir(dir, "sub")?;
  fs.write_file(dir, "sub/b.bin", [0u8, 255u8, 7u8])?;
  log.write(2, `bytes: ${(fs.read(dir, "sub/b.bin", 0, 10)?).length}`);
  log.write(2, `exists: ${fs.exists(dir, "sub/b.bin")?} ${fs.exists(dir, "sub/none")?}`);
  log.write(2, `kind: ${fs.kind(dir, "sub")?} ${fs.kind(dir, "notes.txt")?}`);
  const names = fs.list(dir, "", 0)?;
  log.write(2, `list bytes: ${names.byteLength}`);
  fs.remove(dir, "sub/b.bin")?;
  fs.remove(dir, "sub")?;
  return Ok(fs.root_count());
}

export function main(log: Log, fs: Fs): void {
  const r = work(log, fs);
  switch (r.kind) {
    case "ok":
      log.write(2, `done ${r.value}`);
    case "err":
      log.write(4, `failed ${r.error}`);
  }
}
"#;

#[test]
fn a_program_reads_and_writes_inside_its_grant() {
    let w = world("roundtrip", ROUND_TRIP);
    let o = oxi(&["run", "main.oxs", "--allow-fs=grant"], &w);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    assert_eq!(stdout(&o), "text: zażółć gęślą\nsize: 19\nbytes: 3\nexists: true false\nkind: 2 1\nlist bytes: 20\ndone 1\n", "{}", text(&o));
    assert!(text(&o).contains("host:fs granted: grant (read-write)"), "{}", text(&o));
    assert_eq!(std::fs::read_to_string(w.join("grant/notes.txt")).unwrap(), "zażółć gęślą");
    assert!(!w.join("grant/sub").exists());
    secret_intact(&w);
}

const ESCAPES: &str = r#"import { Log } from "host:log";
import { Fs, Dir } from "host:fs";
import { repeat } from "std/string";

function code(r: Result<u8[], i32>): i32 {
  switch (r.kind) {
    case "ok":
      return 0;
    case "err":
      return r.error;
  }
}

function codeV(r: Result<void, i32>): i32 {
  switch (r.kind) {
    case "ok":
      return 0;
    case "err":
      return r.error;
  }
}

function codeL(r: Result<string, i32>): i32 {
  switch (r.kind) {
    case "ok":
      return 0;
    case "err":
      return r.error;
  }
}

function probe(log: Log, fs: Fs, dir: Dir): void {
  log.write(2, `parent ${code(fs.read(dir, "../outside/secret.txt", 0, 100))}`);
  log.write(2, `absolute ${code(fs.read(dir, "/etc/passwd", 0, 100))}`);
  log.write(2, `dotdot-mid ${code(fs.read(dir, "a/../../outside/secret.txt", 0, 100))}`);
  log.write(2, `dir-link ${code(fs.read(dir, "dirlink/secret.txt", 0, 100))}`);
  log.write(2, `file-link ${code(fs.read(dir, "filelink", 0, 100))}`);
  log.write(2, `nul ${code(fs.read(dir, "a\0b", 0, 100))}`);
  log.write(2, `long ${code(fs.read(dir, repeat("x", 300), 0, 100))}`);
  log.write(2, `write-parent ${codeV(fs.write_file(dir, "../outside/new.txt", [1u8]))}`);
  log.write(2, `write-link ${codeV(fs.write_file(dir, "dirlink/new.txt", [1u8]))}`);
  log.write(2, `append-link ${codeV(fs.append(dir, "filelink", [1u8]))}`);
  log.write(2, `mkdir-link ${codeV(fs.mkdir(dir, "dirlink/sub"))}`);
  log.write(2, `list-link ${codeL(fs.list(dir, "dirlink", 0))}`);
  log.write(2, `remove-through-link ${codeV(fs.remove(dir, "dirlink/secret.txt"))}`);
}

export function main(log: Log, fs: Fs): void {
  const d = fs.root(0);
  switch (d.kind) {
    case "err":
      log.write(4, "no root");
    case "ok":
      probe(log, fs, d.value);
  }
}
"#;

#[test]
fn escape_attempts_are_refused_and_nothing_outside_changes() {
    let w = world("escapes", ESCAPES);
    std::os::unix::fs::symlink("../outside", w.join("grant/dirlink")).unwrap();
    std::os::unix::fs::symlink("../outside/secret.txt", w.join("grant/filelink")).unwrap();
    let o = oxi(&["run", "main.oxs", "--allow-fs=grant"], &w);
    let out = text(&o);
    assert_eq!(o.status.code(), Some(0), "{out}");
    let want = "parent 17\nabsolute 17\ndotdot-mid 17\ndir-link 19\nfile-link 19\nnul 17\nlong 17\nwrite-parent 17\nwrite-link 19\nappend-link 19\nmkdir-link 19\nlist-link 19\nremove-through-link 19\n";
    assert!(stdout(&o).starts_with(want), "{out}");
    secret_intact(&w);
}

#[test]
fn a_read_only_grant_refuses_every_change() {
    let src = r#"import { Log } from "host:log";
import { Fs } from "host:fs";

function work(log: Log, fs: Fs): Result<i32, i32> {
  const dir = fs.root(0)?;
  log.write(2, `ro ${fs.is_read_only(dir)}`);
  log.write(2, `read ${fs.read_str(dir, "keep.txt", 0, 100)?}`);
  const w = fs.write_file(dir, "keep.txt", "changed".bytes());
  switch (w.kind) {
    case "ok":
      log.write(4, "write succeeded");
    case "err":
      log.write(2, `write ${w.error}`);
  }
  const m = fs.mkdir(dir, "newdir");
  switch (m.kind) {
    case "ok":
      log.write(4, "mkdir succeeded");
    case "err":
      log.write(2, `mkdir ${m.error}`);
  }
  const r = fs.remove(dir, "keep.txt");
  switch (r.kind) {
    case "ok":
      log.write(4, "remove succeeded");
    case "err":
      log.write(2, `remove ${r.error}`);
  }
  return Ok(0);
}

export function main(log: Log, fs: Fs): void {
  const r = work(log, fs);
  switch (r.kind) {
    case "ok":
      log.write(2, "done");
    case "err":
      log.write(4, `failed ${r.error}`);
  }
}
"#;
    let w = world("readonly", src);
    std::fs::write(w.join("grant/keep.txt"), "keep").unwrap();
    let o = oxi(&["run", "main.oxs", "--allow-fs=data=grant:ro"], &w);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    assert_eq!(stdout(&o), "ro true\nread keep\nwrite 18\nmkdir 18\nremove 18\ndone\n", "{}", text(&o));
    assert!(text(&o).contains("data (read-only)"), "{}", text(&o));
    assert_eq!(std::fs::read_to_string(w.join("grant/keep.txt")).unwrap(), "keep");
    assert!(!w.join("grant/newdir").exists());
}

#[test]
fn without_a_grant_the_program_does_not_run() {
    let w = world("ungranted", ROUND_TRIP);
    let o = oxi(&["run", "main.oxs"], &w);
    assert_eq!(o.status.code(), Some(2), "{}", text(&o));
    let t = text(&o);
    assert!(t.contains("OXS-E0400") && t.contains("host:fs@1") && t.contains("--allow-fs"), "{t}");
    assert!(stdout(&o).is_empty(), "the program must not have run: {t}");
    // the program still compiles and builds: the grant is the operator's, at run time
    assert_eq!(oxi(&["build", "main.oxs"], &w).status.code(), Some(0));
    assert_eq!(oxi(&["check", "main.oxs"], &w).status.code(), Some(0));
    // bad grants are operator errors, exit 2, and the program does not start
    for bad in ["--allow-fs=/", "--allow-fs=missing_dir", "--allow-fs=", "--allow-fs=main.oxs", "--allow-fs=a=grant", "--fs-max-file-mib=0"] {
        let args: Vec<&str> = if bad == "--allow-fs=a=grant" { vec!["run", "main.oxs", bad, "--allow-fs=a=outside"] } else if bad == "--fs-max-file-mib=0" { vec!["run", "main.oxs", "--allow-fs=grant", bad] } else { vec!["run", "main.oxs", bad] };
        let o = oxi(&args, &w);
        assert_eq!(o.status.code(), Some(2), "{bad}: {}", text(&o));
        assert!(stdout(&o).is_empty(), "{bad}: {}", text(&o));
    }
}

#[test]
fn a_project_must_list_host_fs_in_needs() {
    let w = world("needs", ROUND_TRIP);
    std::fs::write(w.join("oxi.toml"), "[package]\nname = \"p\"\nversion = \"0.1.0\"\nedition = \"2026\"\nneeds = [\"host:log@1\"]\n").unwrap();
    let o = oxi(&["check", "--json"], &w);
    assert_ne!(o.status.code(), Some(0), "{}", text(&o));
    let t = text(&o);
    assert!(t.contains("OXS-E0400"), "the program imports host:fs but needs does not list it: {t}");
    let o = oxi(&["run", "--allow-fs=grant"], &w);
    assert_ne!(o.status.code(), Some(0), "even a grant does not replace `needs`: {}", text(&o));
    std::fs::write(w.join("oxi.toml"), "[package]\nname = \"p\"\nversion = \"0.1.0\"\nedition = \"2026\"\nneeds = [\"host:log@1\", \"host:fs@1\"]\n").unwrap();
    assert_eq!(oxi(&["check"], &w).status.code(), Some(0));
    let o = oxi(&["run", "--allow-fs=grant"], &w);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    // a manifest cannot grant a directory: there is no such key (unknown keys are ignored, with a note)
    std::fs::write(w.join("oxi.toml"), "[package]\nname = \"p\"\nversion = \"0.1.0\"\nedition = \"2026\"\nneeds = [\"host:log@1\", \"host:fs@1\"]\n[grants]\nfs = [\"outside\"]\n").unwrap();
    let o = oxi(&["run"], &w);
    assert_eq!(o.status.code(), Some(2), "{}", text(&o));
}

#[test]
fn the_clock_reads_time_and_the_stopwatch_never_goes_back() {
    let src = r#"import { Log } from "host:log";
import { Clock } from "host:clock";
import { fromEpochMs, formatDateTime } from "std/date";

export function main(log: Log, clock: Clock): void {
  let last: u64 = clock.monotonic();
  let backwards: i32 = 0;
  for (const i of range(0, 5000)) {
    const m = clock.monotonic();
    if (m < last) {
      backwards = backwards + 1;
    }
    last = m;
  }
  log.write(2, `backwards ${backwards}`);
  const ms = clock.now();
  log.write(2, `after 2024 ${ms > 1704067200000}`);
  log.write(2, `iso ${formatDateTime(fromEpochMs(ms)).startsWith("20")}`);
}
"#;
    let w = world("clock", src);
    let o = oxi(&["run", "main.oxs", "--fuel", "100000000"], &w);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    assert_eq!(stdout(&o), "backwards 0\nafter 2024 true\niso true\n", "{}", text(&o));
}

#[test]
fn the_per_turn_call_budget_stops_a_flood_with_a_status() {
    let src = r#"import { Log } from "host:log";
import { Fs } from "host:fs";

function flood(log: Log, fs: Fs): Result<i32, i32> {
  const dir = fs.root(0)?;
  let first: i32 = 0;
  for (const i of range(0, 9000)) {
    const r = fs.exists(dir, "nothing");
    switch (r.kind) {
      case "ok":
        first = first + 0;
      case "err":
        if (first === 0) {
          first = i + 1;
          log.write(2, `stopped at call ${i + 1} with ${r.error}`);
        }
    }
  }
  return Ok(first);
}

export function main(log: Log, fs: Fs): void {
  const r = flood(log, fs);
  switch (r.kind) {
    case "ok":
      log.write(2, "done");
    case "err":
      log.write(4, "failed");
  }
}
"#;
    let w = world("flood", src);
    let o = oxi(&["run", "main.oxs", "--allow-fs=grant", "--fuel", "100000000"], &w);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    assert!(stdout(&o).starts_with("stopped at call 8193 with 22\n"), "{}", text(&o));
}

#[test]
fn a_compiled_program_that_imports_the_fs_is_rejected_by_the_playground_runtime() {
    // The playground cannot compile it (see below), but a hand-delivered module must not get the
    // capability either: nothing registers a `host:fs@1` provider there.
    let w = world("pgrt", ROUND_TRIP);
    assert_eq!(oxi(&["build", "main.oxs", "-o", "m.wasm"], &w).status.code(), Some(0));
    let wasm = std::fs::read(w.join("m.wasm")).unwrap();
    let report = oxiscript_playground::run::run_wasm(&wasm, 1_000_000);
    let stop = report.stop.expect("must not run");
    assert_eq!(stop.reason, "rejected", "{stop:?}");
    assert_eq!(stop.code, "OXS-E0400");
    assert!(report.lines.is_empty(), "the program must not have run: {:?}", report.lines);
    assert!(!w.join("grant/notes.txt").exists());
}

#[test]
fn the_playground_does_not_compile_host_fs_or_host_clock() {
    for (name, src) in [
        ("fs", "import { Fs } from \"host:fs\";\nexport function main(f: Fs): void { }\n"),
        ("proc", "import { Proc } from \"host:proc\";\nexport function main(p: Proc): void { }\n"),
        ("net", "import { Net } from \"host:net\";\nexport function main(n: Net): void { }\n"),
        ("clock", "import { Clock } from \"host:clock\";\nimport { Log } from \"host:log\";\nexport function main(log: Log, c: Clock): void { log.write(2, `${c.now()}`); }\n"),
        ("timer", "import { Timer, Op } from \"host:timer\";\nimport { Log } from \"host:log\";\nexport function main(log: Log, t: Timer): void {\n  const _r = t.sleep_begin(10, (op: Op, st: i32, val: i32): void => { log.write(2, `done ${st}`); });\n}\n"),
    ] {
        let v: serde_json::Value = serde_json::from_str(&oxiscript_playground::run::run_json(src, 1_000_000)).unwrap();
        assert_eq!(v["ok"], false, "{name}: {v}");
        let first = v["diagnostics"][0]["code"].as_str().unwrap_or("");
        assert!(first.starts_with("OXS-E0"), "{name}: {v}");
    }
}

#[test]
fn host_timer_needs_and_oxi_run_and_playground_wasm_refusal() {
    let src = r#"import { Log } from "host:log";
import { Timer, Op } from "host:timer";

export function main(log: Log, timer: Timer): void {
  const r = timer.sleep_begin(10, (op: Op, status: i32, _val: i32): void => {
    log.write(2, `woken status=${status}`);
    const _c = timer.op_cancel(op);
  });
  switch (r.kind) {
    case "ok":
      log.write(2, "armed");
    case "err":
      log.write(4, `err=${r.error}`);
  }
}
"#;
    let w = world("timer-host", src);
    // Project manifest missing `host:timer@1` fails OXS-E0400.
    std::fs::write(
        w.join("oxi.toml"),
        "[package]\nname = \"p\"\nversion = \"0.1.0\"\nedition = \"2026\"\nneeds = [\"host:log@1\"]\n",
    )
    .unwrap();
    let bad = oxi(&["check", "main.oxs"], &w);
    assert_ne!(bad.status.code(), Some(0), "{}", text(&bad));
    assert!(text(&bad).contains("OXS-E0400"), "{}", text(&bad));

    // With matching `needs`, check + build + `oxi run` real-clock sleep work cleanly.
    std::fs::write(
        w.join("oxi.toml"),
        "[package]\nname = \"p\"\nversion = \"0.1.0\"\nedition = \"2026\"\nneeds = [\"host:log@1\", \"host:timer@1\"]\n",
    )
    .unwrap();
    let ok_chk = oxi(&["check", "main.oxs"], &w);
    assert_eq!(ok_chk.status.code(), Some(0), "{}", text(&ok_chk));

    let run = oxi(&["run", "main.oxs"], &w);
    assert_eq!(run.status.code(), Some(0), "{}", text(&run));
    assert_eq!(stdout(&run), "armed\nwoken status=0\n", "{}", text(&run));

    // Built module using `host:timer@1` is still rejected at load time by playground runtime.
    let built = oxi(&["build", "main.oxs", "-o", "timer.wasm"], &w);
    assert_eq!(built.status.code(), Some(0), "{}", text(&built));
    let wasm = std::fs::read(w.join("timer.wasm")).unwrap();
    let pg_report = oxiscript_playground::run::run_wasm(&wasm, 1_000_000);
    let stop = pg_report.stop.expect("playground must reject host:timer@1");
    assert_eq!(stop.code, "OXS-E0400", "{stop:?}");
    assert_eq!(pg_report.lines.len(), 0);

    let _ = std::fs::remove_dir_all(&w);
}

/// BAD ACTOR 8.IO slice 1 (BA-IO-01, BA-IO-06): procfs is never granted, and a read-only grant
/// inside a read-write grant is reported to the operator before the program starts.
#[test]
fn procfs_is_refused_and_overlapping_grants_are_reported() {
    let w = world("ba-grants", ROUND_TRIP);
    if Path::new("/proc/self").exists() {
        for spec in ["--allow-fs=/proc:ro", "--allow-fs=p=/proc/self:ro"] {
            let o = oxi(&["run", "main.oxs", spec], &w);
            assert_eq!(o.status.code(), Some(2), "{spec}: {}", text(&o));
            assert!(text(&o).contains("procfs"), "{spec}: {}", text(&o));
            assert!(stdout(&o).is_empty(), "{spec}: the program ran: {}", text(&o));
        }
    }
    std::fs::create_dir_all(w.join("grant/sub")).unwrap();
    let o = oxi(&["run", "main.oxs", "--allow-fs=all=grant", "--allow-fs=ro=grant/sub:ro"], &w);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    let t = String::from_utf8_lossy(&o.stderr).into_owned();
    assert!(t.contains("warning:") && t.contains("`ro`") && t.contains("`all`"), "{t}");
    let o = oxi(&["run", "main.oxs", "--allow-fs=grant"], &w);
    assert!(!String::from_utf8_lossy(&o.stderr).contains("warning:"), "{}", text(&o));
    secret_intact(&w);
    let _ = std::fs::remove_dir_all(&w);
}

/// D-63, "waiting is not running": `--time-limit` counts the time the program runs, not the time it
/// waits for a timer or an external operation; `--wall-limit` is the separate bound on total time.
#[test]
fn waiting_is_not_running_the_wall_limit_is_the_total_bound() {
    let src = r#"import { Log } from "host:log";
import { Timer, Op } from "host:timer";

export function main(log: Log, timer: Timer): void {
  const _r = timer.sleep_begin(2500, (op: Op, status: i32, _val: i32): void => {
    log.write(2, `woken status=${status}`);
    const _c = timer.op_cancel(op);
  });
}
"#;
    let w = world("timer-wall", src);
    // the run-time limit is 1 s, the wait 2.5 s: the program is not stopped
    let ok = oxi(&["run", "main.oxs", "--time-limit", "1"], &w);
    assert_eq!(ok.status.code(), Some(0), "{}", text(&ok));
    assert_eq!(stdout(&ok), "woken status=0\n", "{}", text(&ok));
    // the total wall limit stops it while it waits
    let cut = oxi(&["run", "main.oxs", "--wall-limit", "1"], &w);
    assert_ne!(cut.status.code(), Some(0), "{}", text(&cut));
    assert!(text(&cut).contains("OXS-E0443"), "{}", text(&cut));
    assert!(!text(&cut).contains("OXS-E0424"), "a time limit is not a denied capability: {}", text(&cut));
    assert!(text(&cut).contains("wall limit 1 s"), "names the limit that stopped the program: {}", text(&cut));
    assert!(!stdout(&cut).contains("woken"), "{}", text(&cut));
    let zero = oxi(&["run", "main.oxs", "--wall-limit", "0"], &w);
    assert_ne!(zero.status.code(), Some(0), "{}", text(&zero));
}

/// Step F2: a completed awaited host operation is released with `op_cancel` after its result was read. The host keeps
/// a finished result (and its slot of the 32-entry operation table) until then, so 100 sequential awaited reads only
/// succeed when the lowering releases every one of them.
#[test]
fn many_sequential_awaited_reads_release_their_operations() {
    let src = r#"import { Log } from "host:log";
import { Fs } from "host:fs";

async function work(log: Log, fs: Fs): Result<i32, i32> {
  const dir = fs.root(0)?;
  fs.write_file(dir, "n.txt", "hello".bytes())?;
  let total = 0;
  for (const i of range(0, 100)) {
    const s = await fs.read_str_async(dir, "n.txt", 0, 100)?;
    const b = await fs.read_async(dir, "n.txt", 0, 100)?;
    total = total + s.byteLength + b.length;
  }
  return Ok(total);
}

export async function main(log: Log, fs: Fs): void {
  const r = await work(log, fs);
  switch (r.kind) {
    case "ok":
      log.write(2, `total ${r.value}`);
    case "err":
      log.write(4, `failed ${r.error}`);
  }
}
"#;
    let w = world("many-reads", src);
    let o = oxi(&["run", "main.oxs", "--allow-fs=grant"], &w);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    assert_eq!(stdout(&o), "total 1000\n", "{}", text(&o));
}
