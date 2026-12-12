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

// ------------------------------------------------------------------------------- a connection moved into a child

use std::io::{Read, Write};
use std::net::TcpStream;
use std::process::Stdio;
use std::time::{Duration, Instant};

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

/// Connects (retrying while the server starts), sends `msg`, reads the answer until the server closes.
fn talk(port: u16, msg: &[u8]) -> Vec<u8> {
    let t0 = Instant::now();
    let mut s = loop {
        match TcpStream::connect(("127.0.0.1", port)) {
            Ok(s) => break s,
            Err(e) => {
                assert!(t0.elapsed() < Duration::from_secs(30), "no server on {port}: {e}");
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    };
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    s.write_all(msg).unwrap();
    let mut got = Vec::new();
    let _ = s.read_to_end(&mut got);
    got
}

fn spawn_run(dir: &Path, file: &str, extra: &[String]) -> std::process::Child {
    Command::new(env!("CARGO_BIN_EXE_oxi"))
        .args(["run", file])
        .args(extra)
        .current_dir(dir)
        .env("NO_COLOR", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

fn finish(c: std::process::Child) -> Output {
    c.wait_with_output().unwrap()
}

/// Accepts one connection, parks it with `detach`, and starts a supervised isolate that echoes it.
const MOVE_ONE: &str = r#"import { Log } from "host:log";
import { Iso } from "host:iso";
import { Net } from "host:net";

async function echoOnce(log: Log, net: Net): Result<i32, i32> {
  const conn = net.adopted()?;
  log.write(2, `child grants: connect ${net.connect_count()} listen ${net.listen_count()}`);
  const n = await net.recv_async(conn, 4096, 5000)?;
  const data = net.chunk(conn)?;
  await net.write_async(conn, data, 5000)?;
  net.close(conn)?;
  return Ok(n);
}

@isolate_entry
export async function echo(log: Log, net: Net): void {
  const r = await echoOnce(log, net);
  switch (r.kind) {
    case "ok":
      log.write(2, `echoed ${r.value} bytes`);
    case "err":
      log.write(4, `echo failed ${r.error}`);
  }
}

async function accept(log: Log, iso: Iso, net: Net): Result<i32, i32> {
  const l = net.listen(0)?;
  log.write(2, "listening");
  const conn = await net.accept_async(l, 20000)?;
  const e = iso.entry("echo")?;
  const t = net.detach(conn)?;
  // the parent lost the connection: using the old handle is denied
  const again = net.write(conn, "x".bytes(), 100);
  switch (again.kind) {
    case "ok":
      log.write(4, "the parent still has the connection");
    case "err":
      log.write(2, `parent write after detach: ${again.error}`);
  }
  await iso.start_conn_supervised_async(e, t)?;
  net.close_listener(l)?;
  return Ok(0);
}

export async function main(log: Log, iso: Iso, net: Net): void {
  const r = await accept(log, iso, net);
  switch (r.kind) {
    case "ok":
      log.write(2, "server done");
    case "err":
      log.write(4, `server failed ${r.error}`);
  }
}
"#;

#[test]
fn a_connection_moves_into_a_supervised_child_that_echoes_it() {
    for sched in ["det", "par:2"] {
        let d = tmp("move");
        std::fs::write(d.join("main.oxs"), MOVE_ONE).unwrap();
        let c = oxi(&["check", "main.oxs"], &d);
        assert_eq!(c.status.code(), Some(0), "{}", all(&c));
        let port = free_port();
        let run = spawn_run(&d, "main.oxs", &[format!("--allow-listen=127.0.0.1:{port}"), "--sched".into(), sched.into(), "-v".into()]);
        let got = talk(port, b"hello child");
        assert_eq!(got, b"hello child", "{sched}");
        let o = finish(run);
        let t = all(&o);
        assert_eq!(o.status.code(), Some(0), "{sched}: {t}");
        assert!(out(&o).contains("child grants: connect 0 listen 0"), "{sched}: {t}");
        assert!(out(&o).contains("echoed 11 bytes"), "{sched}: {t}");
        assert!(out(&o).contains("server done"), "{sched}: {t}");
        // the parent's own handle is gone: Denied (2), not a write on someone else's socket
        assert!(out(&o).contains("parent write after detach: 2"), "{sched}: {t}");
        // the child is supervised and shows in the counters
        assert!(err(&o).contains("echo supervised: ok"), "{sched}: {t}");
    }
}

/// Tickets: a made-up ticket fails the start (16, the child never ran), `discard` closes the connection (the client
/// sees the end of the stream), a ticket is single-use, and a second `detach` of the same handle is denied.
const TICKETS: &str = r#"import { Log } from "host:log";
import { Iso } from "host:iso";
import { Net } from "host:net";

@isolate_entry
export function noop(log: Log): void {
  log.write(4, "the child must not run");
}

async function go(log: Log, iso: Iso, net: Net): Result<i32, i32> {
  const l = net.listen(0)?;
  log.write(2, "listening");
  const conn = await net.accept_async(l, 20000)?;
  const e = iso.entry("noop")?;
  // a ticket nobody parked
  const bad = await iso.start_conn_supervised_async(e, 123456);
  switch (bad.kind) {
    case "ok":
      log.write(4, "a made-up ticket started a child");
    case "err":
      log.write(2, `made-up ticket: ${bad.error & 255}`);
  }
  const t = net.detach(conn)?;
  const twice = net.detach(conn);
  switch (twice.kind) {
    case "ok":
      log.write(4, "detached twice");
    case "err":
      log.write(2, `second detach: ${twice.error}`);
  }
  net.discard(t)?;
  const again = net.discard(t);
  switch (again.kind) {
    case "ok":
      log.write(4, "discarded twice");
    case "err":
      log.write(2, `second discard: ${again.error}`);
  }
  const used = await iso.start_conn_supervised_async(e, t);
  switch (used.kind) {
    case "ok":
      log.write(4, "a discarded ticket started a child");
    case "err":
      log.write(2, `discarded ticket: ${used.error & 255}`);
  }
  net.close_listener(l)?;
  return Ok(0);
}

export async function main(log: Log, iso: Iso, net: Net): void {
  const r = await go(log, iso, net);
  switch (r.kind) {
    case "ok":
      log.write(2, "tickets done");
    case "err":
      log.write(4, `failed ${r.error}`);
  }
}
"#;

#[test]
fn tickets_are_single_use_unguessable_and_discard_closes_the_connection() {
    let d = tmp("tickets");
    std::fs::write(d.join("main.oxs"), TICKETS).unwrap();
    let port = free_port();
    let run = spawn_run(&d, "main.oxs", &[format!("--allow-listen=127.0.0.1:{port}")]);
    // the connection is discarded by the server: we read the end of the stream, nothing else
    let got = talk(port, b"x");
    assert!(got.is_empty(), "{got:?}");
    let o = finish(run);
    let t = all(&o);
    assert_eq!(o.status.code(), Some(0), "{t}");
    for want in ["made-up ticket: 16", "second detach: 2", "second discard: 2", "discarded ticket: 16", "tickets done"] {
        assert!(out(&o).contains(want), "missing `{want}`: {t}");
    }
    assert!(!out(&o).contains("must not run"), "{t}");
}

// ------------------------------------------------------------------------------------ [limits.connection]

const WORK: &str = r#"import { Log } from "host:log";
import { Iso } from "host:iso";
import { failureOf, reasonName } from "std/supervise";

@isolate_entry
export function work(log: Log, n: i32): i32 {
  let i: i32 = 0;
  let acc: i32 = 0;
  while (i < n) {
    acc = acc + 1;
    i = i + 1;
  }
  return acc;
}

async function go(log: Log, iso: Iso): Result<i32, i32> {
  const e = iso.entry("work")?;
  const ch = iso.channel(1)?;
  const v = await iso.start_supervised_async(e, ch, 0, COUNT)?;
  return Ok(v);
}

export async function main(log: Log, iso: Iso): void {
  const r = await go(log, iso);
  switch (r.kind) {
    case "ok":
      log.write(2, `child result ${r.value}`);
    case "err":
      // G2: IsolateFailed
      log.write(2, `child stopped: ${reasonName(failureOf(r.error).reason)}`);
  }
  log.write(2, "parent still runs");
}
"#;

fn manifest(extra: &str) -> String {
    format!("[package]\nname = \"p\"\nversion = \"0.1.0\"\nneeds = [\"host:log@1\", \"host:iso@1\"]\n{extra}")
}

#[test]
fn connection_limits_cap_a_child_and_the_parent_goes_on() {
    let d = tmp("connlim");
    std::fs::write(d.join("main.oxs"), WORK.replace("COUNT", "200000")).unwrap();
    std::fs::write(d.join("oxi.toml"), manifest("")).unwrap();
    // no `[limits.connection]`: the child runs as the root does and finishes
    let o = oxi(&["run", "main.oxs"], &d);
    assert_eq!(o.status.code(), Some(0), "{}", all(&o));
    assert!(out(&o).contains("child result 200000"), "{}", all(&o));
    // a small fuel per call: the child stops, the parent is told and goes on
    std::fs::write(d.join("oxi.toml"), manifest("\n[limits.connection]\nfuel = 100000\n")).unwrap();
    for sched in ["det", "par:2"] {
        let o = oxi(&["run", "main.oxs", "--sched", sched], &d);
        assert_eq!(o.status.code(), Some(0), "{sched}: {}", all(&o));
        assert!(out(&o).contains("child stopped: out of fuel"), "{sched}: {}", all(&o));
        assert!(out(&o).contains("parent still runs"), "{sched}: {}", all(&o));
    }
    // the operator can lower it, never raise it: `--fuel 50000` is the maximum, the manifest asks for more
    std::fs::write(d.join("oxi.toml"), manifest("\n[limits.connection]\nfuel = 100000000\n")).unwrap();
    let o = oxi(&["run", "main.oxs", "--fuel", "50000"], &d);
    assert!(out(&o).contains("child stopped: out of fuel"), "{}", all(&o));
}

#[test]
fn a_connection_time_limit_stops_a_child_that_computes_for_ever() {
    let d = tmp("conntime");
    std::fs::write(d.join("main.oxs"), WORK.replace("COUNT", "2000000000")).unwrap();
    std::fs::write(d.join("oxi.toml"), manifest("\n[limits.connection]\ntime_ms = 300\n")).unwrap();
    let t0 = Instant::now();
    let o = oxi(&["run", "main.oxs", "--fuel", "100000000000", "--time-limit", "30"], &d);
    assert_eq!(o.status.code(), Some(0), "{}", all(&o));
    assert!(out(&o).contains("child stopped: time limit"), "{}", all(&o));
    assert!(out(&o).contains("parent still runs"), "{}", all(&o));
    assert!(t0.elapsed() < Duration::from_secs(25), "the limit did not stop the child in time");
}

#[test]
fn connection_limits_are_validated() {
    let d = tmp("connbad");
    std::fs::write(d.join("main.oxs"), WORK.replace("COUNT", "1")).unwrap();
    for (extra, want) in [
        ("[limits.connection]\nfuel = \"unlimited\"\n", "cannot be \"unlimited\""),
        ("[limits.connection]\nspeed = 1\n", "unknown key `speed`"),
        ("[limits.connection]\ntime_ms = 0\n", "`time_ms` must be"),
        ("[limits.connection]\nmemory = 0\n", "memory"),
        ("[limits.connection]\nfuel = -5\n", "fuel"),
    ] {
        std::fs::write(d.join("oxi.toml"), manifest(&format!("\n{extra}"))).unwrap();
        let o = oxi(&["run", "main.oxs"], &d);
        assert_eq!(o.status.code(), Some(2), "{extra}: {}", all(&o));
        assert!(all(&o).contains("OXS-E0430") && all(&o).contains(want), "{extra}: {}", all(&o));
    }
}
