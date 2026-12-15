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
    let src = START_BY_NAME.replace("@isolate_entry\n", "").replace("\"worker\"", "\"wr\" + \"kr\"");
    std::fs::write(d.join("main.oxs"), &src).unwrap();
    std::fs::write(d.join("oxi.toml"), "[package]\nname = \"p\"\nversion = \"0.1.0\"\nneeds = [\"host:log@1\", \"host:iso@1\"]\n\n[isolates]\nentries = [\"worker\"]\n").unwrap();
    let o = oxi(&["run", "main.oxs"], &d);
    assert_eq!(o.status.code(), Some(0), "{}", all(&o));
    // `wrkr` (computed, so not a check error) is not an entry: the lookup answers 22 (BadEntry)
    assert!(out(&o).contains("start refused: 22"), "{}", all(&o));
    // with the right name the manifest alone makes `worker` an entry
    std::fs::write(d.join("main.oxs"), START_BY_NAME.replace("@isolate_entry\n", "")).unwrap();
    let o = oxi(&["run", "main.oxs"], &d);
    assert_eq!(o.status.code(), Some(0), "{}", all(&o));
    assert!(out(&o).contains("child result 6"), "{}", all(&o));
}

#[test]
fn a_literal_entry_name_that_is_no_entry_is_a_check_error() {
    let d = tmp("entrylit");
    // the typo is a literal: refused by `oxi check` (OXS-E0452), with the name in the message
    let typo = START_BY_NAME.replace("\"worker\"", "\"wrkr\"");
    std::fs::write(d.join("main.oxs"), &typo).unwrap();
    let o = oxi(&["check", "main.oxs", "--json"], &d);
    assert_eq!(o.status.code(), Some(1), "{}", all(&o));
    assert!(all(&o).contains("OXS-E0452") && all(&o).contains("wrkr"), "{}", all(&o));
    // the right name and an entry listed in the manifest are accepted
    std::fs::write(d.join("main.oxs"), START_BY_NAME).unwrap();
    assert_eq!(oxi(&["check", "main.oxs"], &d).status.code(), Some(0));
    std::fs::write(d.join("main.oxs"), START_BY_NAME.replace("@isolate_entry\n", "")).unwrap();
    std::fs::write(d.join("oxi.toml"), "[package]\nname = \"p\"\nversion = \"0.1.0\"\nneeds = [\"host:log@1\", \"host:iso@1\"]\n\n[isolates]\nentries = [\"worker\"]\n").unwrap();
    assert_eq!(oxi(&["check", "main.oxs"], &d).status.code(), Some(0));
    let e = oxi(&["explain", "OXS-E0452"], &d);
    assert!(out(&e).contains("isolate entry"), "{}", all(&e));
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
        // an async entry returns void
        ("@isolate_entry\nexport async function w(): i32 {\n  return 1;\n}\nexport function main(): void {\n}\n", "async isolate entry"),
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
  const started = await iso.start_conn_supervised_async(e, t);
  switch (started.kind) {
    case "ok":
      log.write(2, "child done");
    case "err":
      log.write(4, `child failed ${started.error.reason as i32}`);
  }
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

/// Tickets: a made-up ticket fails the start (24 Refused, the child never ran; BA-W-03, was 16), `discard` closes the connection (the client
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
      log.write(2, `made-up ticket: ${bad.error.reason as i32}`);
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
      log.write(2, `discarded ticket: ${used.error.reason as i32}`);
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
    for want in ["made-up ticket: 24", "second detach: 2", "second discard: 2", "discarded ticket: 24", "tickets done"] {
        assert!(out(&o).contains(want), "missing `{want}`: {t}");
    }
    assert!(!out(&o).contains("must not run"), "{t}");
}

// ------------------------------------------------------------------------------------ [limits.connection]

const WORK: &str = r#"import { Log } from "host:log";
import { Iso } from "host:iso";
import { IsolateFailed, FailureReason } from "host:iso";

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

function reasonName(reason: FailureReason): string {
  switch (reason) {
    case FailureReason.Trapped:
      return "trapped";
    case FailureReason.OutOfFuel:
      return "out of fuel";
    case FailureReason.OutOfMemory:
      return "out of memory";
    case FailureReason.TimeLimit:
      return "time limit";
    case FailureReason.Cancelled:
      return "cancelled";
    case FailureReason.Panic:
      return "panic";
    case FailureReason.Refused:
      return "refused";
  }
}

async function start(iso: Iso, e: i32): Result<i32, IsolateFailed> {
  const ch = iso.channel(1);
  switch (ch.kind) {
    case "err":
      return Err({ id: -1, path: "", name: "", reason: FailureReason.Refused, message: "no channel", report: null });
    case "ok":
      return await iso.start_supervised_async(e, ch.value, 0, COUNT);
  }
}

async function go(iso: Iso): Result<i32, IsolateFailed> {
  const e = iso.entry("work");
  switch (e.kind) {
    case "err":
      return Err({ id: -1, path: "", name: "", reason: FailureReason.Refused, message: "no entry", report: null });
    case "ok":
      return await start(iso, e.value);
  }
}

export async function main(log: Log, iso: Iso): void {
  const r = await go(iso);
  switch (r.kind) {
    case "ok":
      log.write(2, `child result ${r.value}`);
    case "err":
      log.write(2, `child stopped: ${reasonName(r.error.reason)}`);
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

// ------------------------------------------------------------------------------------------------- std/serve

const SERVER: &str = r#"import { Log } from "host:log";
import { Iso } from "host:iso";
import { Net } from "host:net";
import { Timer } from "host:timer";
import { Clock } from "host:clock";
import { restart, ignore, escalate } from "std/supervise";
import { serve, Server, ServeEnv, defaultOptions } from "std/serve";

// "X..." makes the handler trap, "S..." makes it wait for a second request that never comes, anything else is echoed
async function session(net: Net): Result<i32, i32> {
  const conn = net.adopted()?;
  const n = await net.recv_async(conn, 4096, 20000)?;
  const data = net.chunk(conn)?;
  if (data[0] === 88) {
    const zero: i32 = (n as i32) - (n as i32);
    log_trap(100 / zero);
  }
  if (data[0] === 83) {
    await net.recv_async(conn, 4096, 20000)?;
  }
  await net.write_async(conn, data, 5000)?;
  net.close(conn)?;
  return Ok(n);
}

function log_trap(v: i32): void {
}

@isolate_entry
export async function echo(log: Log, net: Net): void {
  const r = await session(net);
  switch (r.kind) {
    case "ok":
      log.write(2, `echoed ${r.value} bytes`);
    case "err":
      log.write(4, `echo failed ${r.error}`);
  }
}

export async function main(log: Log, iso: Iso, net: Net, timer: Timer, clock: Clock): void {
  const l = net.listen(0);
  switch (l.kind) {
    case "err":
      log.write(4, `cannot listen: ${l.error}`);
    case "ok": {
      let opts = defaultOptions();
      opts.stopAfter = STOP;
      opts.drainMs = DRAIN;
      opts.maxConnections = MAXC;
      const server = new Server();
      const env: ServeEnv = { net: net, iso: iso, timer: timer, clock: clock };
      const r = await serve(env, l.value, "echo", POLICY, opts, server);
      log.write(2, `accepted ${server.accepted} finished ${server.finished} failed ${server.failed} rejected ${server.rejected}`);
      switch (r.kind) {
        case "ok":
          log.write(2, `served ${r.value}`);
        case "err":
          log.write(2, `serve stopped: ${r.error & 255}`);
      }
    }
  }
}
"#;

fn server_src(policy: &str, stop: u32, drain: u32, maxc: u32) -> String {
    SERVER.replace("POLICY", policy).replace("STOP", &stop.to_string()).replace("DRAIN", &drain.to_string()).replace("MAXC", &maxc.to_string())
}

/// Sends `msg`, answers what the server sends back until it closes (empty when the server closed without answering).
fn talk_wait(port: u16, msg: &[u8]) -> Vec<u8> {
    talk(port, msg)
}

fn run_server(tag: &str, src: &str, sched: &str, clients: impl FnOnce(u16) + Send + 'static) -> Output {
    let d = tmp(tag);
    std::fs::write(d.join("main.oxs"), src).unwrap();
    let c = oxi(&["check", "main.oxs"], &d);
    assert_eq!(c.status.code(), Some(0), "{}", all(&c));
    let port = free_port();
    let run = spawn_run(&d, "main.oxs", &[format!("--allow-listen=127.0.0.1:{port}"), "--sched".into(), sched.into(), "--time-limit".into(), "120".into(), "-v".into()]);
    let h = std::thread::spawn(move || clients(port));
    let o = finish(run);
    h.join().unwrap();
    o
}

#[test]
fn serve_runs_one_isolate_per_connection_and_a_bad_client_stops_only_its_own() {
    for sched in ["det", "par:3"] {
        let src = server_src("ignore()", 6, 3000, 16);
        let o = run_server("serve-ignore", &src, sched, |port| {
            // six clients at once: three good, three that make their handler trap
            let hs: Vec<_> = (0..6)
                .map(|i| {
                    std::thread::spawn(move || {
                        if i % 2 == 0 {
                            let msg = format!("good {i}");
                            assert_eq!(talk_wait(port, msg.as_bytes()), msg.as_bytes());
                        } else {
                            // the handler traps: the connection is closed with no answer
                            assert!(talk_wait(port, b"X trap me").is_empty());
                        }
                    })
                })
                .collect();
            for h in hs {
                h.join().unwrap();
            }
        });
        let t = all(&o);
        assert_eq!(o.status.code(), Some(0), "{sched}: {t}");
        assert!(out(&o).contains("accepted 6 finished 3 failed 3 rejected 0"), "{sched}: {t}");
        assert!(out(&o).contains("served 6"), "{sched}: {t}");
        // the failures are visible in the counters, per isolate, and the server itself did not stop
        assert_eq!(err(&o).matches("echo supervised: trapped").count(), 3, "{sched}: {t}");
    }
}

#[test]
fn serve_escalate_stops_at_the_first_failure_and_restart_has_a_budget() {
    // escalate: the first trapping client ends the server with the failure's status (16)
    let src = server_src("escalate()", 0, 500, 4);
    let o = run_server("serve-escalate", &src, "det", |port| {
        assert!(talk_wait(port, b"X").is_empty());
    });
    assert_eq!(o.status.code(), Some(0), "{}", all(&o));
    assert!(out(&o).contains("serve stopped: 16"), "{}", all(&o));
    // restart(2, window): two failures are tolerated, the third escalates
    let src = server_src("restart(2, 60000)", 0, 500, 4);
    let o = run_server("serve-restart", &src, "det", |port| {
        for _ in 0..3 {
            assert!(talk_wait(port, b"X").is_empty());
        }
    });
    assert!(out(&o).contains("failed 3") && out(&o).contains("serve stopped: 16"), "{}", all(&o));
}

#[test]
fn drain_stops_accepting_and_cancels_what_outlives_the_deadline() {
    let src = server_src("ignore()", 2, 300, 4);
    let t0 = Instant::now();
    let o = run_server("serve-drain", &src, "det", |port| {
        // the first client is quick, the second one sends "S" and then nothing: its handler waits for more
        let a = std::thread::spawn(move || assert_eq!(talk_wait(port, b"quick"), b"quick"));
        let b = std::thread::spawn(move || {
            let got = talk_wait(port, b"S slow");
            // cancelled at the drain deadline: closed without an answer
            assert!(got.is_empty(), "{got:?}");
        });
        a.join().unwrap();
        b.join().unwrap();
    });
    let t = all(&o);
    assert_eq!(o.status.code(), Some(0), "{t}");
    assert!(out(&o).contains("served 2"), "{t}");
    assert!(out(&o).contains("finished 1"), "{t}");
    // not the 20 s of the child's own receive timeout
    assert!(t0.elapsed() < Duration::from_secs(15), "drain did not cancel the slow connection");
    assert!(err(&o).contains("echo supervised: cancelled"), "{t}");
}

#[test]
fn a_port_the_operator_did_not_grant_and_bad_entry_names_are_plain_errors() {
    // an entry name that is not an isolate entry: serve returns 22 at once
    let src = server_src("ignore()", 1, 100, 2).replace("\"echo\", ", "\"nothing\", ");
    let d = tmp("serve-bad");
    std::fs::write(d.join("main.oxs"), &src).unwrap();
    let port = free_port();
    let o = oxi(&["run", "main.oxs", &format!("--allow-listen=127.0.0.1:{port}")], &d);
    assert_eq!(o.status.code(), Some(0), "{}", all(&o));
    assert!(out(&o).contains("serve stopped: 22"), "{}", all(&o));
}

// ---------------------------------------------------------------------------------------- the `server` template

#[test]
fn the_server_template_checks_formats_and_answers_http_requests_on_localhost() {
    let work = tmp("template");
    let o = oxi(&["new", "demo-server", "--template", "server"], &work);
    assert_eq!(o.status.code(), Some(0), "{}", all(&o));
    let proj = work.join("demo-server");
    let o = oxi(&["check"], &proj);
    assert_eq!(o.status.code(), Some(0), "{}", all(&o));
    let o = oxi(&["fmt", "--check"], &proj);
    assert_eq!(o.status.code(), Some(0), "the template is not canonically formatted: {}", all(&o));
    // `needs` is the interfaces of `main`'s parameters, in order
    let toml = std::fs::read_to_string(proj.join("oxi.toml")).unwrap();
    assert!(toml.contains("needs = [\"host:log@1\", \"host:iso@1\", \"host:net@1\", \"host:timer@1\", \"host:clock@1\"]"), "{toml}");
    let port = free_port();
    let mut run = spawn_run(&proj, "main.oxs", &[format!("--allow-listen=127.0.0.1:{port}")]);
    // plain requests: answered with the path, one isolate per connection
    let a = String::from_utf8(talk(port, b"GET /hello HTTP/1.1\r\nHost: x\r\n\r\n")).unwrap();
    assert!(a.starts_with("HTTP/1.0 200 OK\r\n"), "{a}");
    assert!(a.ends_with("hello from demo-server: you asked for /hello\n"), "{a}");
    // the declared length is the body's
    let len: usize = a.split("Content-Length: ").nth(1).unwrap().split("\r\n").next().unwrap().parse().unwrap();
    assert_eq!(len, a.split("\r\n\r\n").nth(1).unwrap().len(), "{a}");
    let b = String::from_utf8(talk(port, b"nonsense")).unwrap();
    assert!(b.starts_with("HTTP/1.0 400 Bad Request"), "{b}");
    // a bug in one connection (the isolate traps) does not stop the server: no answer for it, the next one works
    assert!(talk(port, b"GET /crash HTTP/1.1\r\n\r\n").is_empty());
    let c = String::from_utf8(talk(port, b"GET /still-up HTTP/1.1\r\n\r\n")).unwrap();
    assert!(c.ends_with("you asked for /still-up\n"), "{c}");
    // several at once
    let hs: Vec<_> = (0..8)
        .map(|i| std::thread::spawn(move || String::from_utf8(talk(port, format!("GET /n{i} HTTP/1.1\r\n\r\n").as_bytes())).unwrap()))
        .collect();
    for (i, h) in hs.into_iter().enumerate() {
        assert!(h.join().unwrap().ends_with(&format!("you asked for /n{i}\n")));
    }
    run.kill().unwrap();
    let o = finish(run);
    let log = String::from_utf8_lossy(&o.stderr);
    assert!(!log.contains("panicked"), "{log}");
}

#[test]
fn a_server_outlives_the_isolate_limit_because_only_live_isolates_count() {
    // 80 connections one after another: more than the 64 isolates a network may have alive at once
    let src = server_src("ignore()", 80, 3000, 4);
    let o = run_server("serve-many", &src, "det", |port| {
        for i in 0..80 {
            let msg = format!("m{i}");
            assert_eq!(talk_wait(port, msg.as_bytes()), msg.as_bytes());
        }
    });
    let t = all(&o);
    assert_eq!(o.status.code(), Some(0), "{t}");
    assert!(out(&o).contains("accepted 80 finished 80 failed 0 rejected 0"), "{t}");
}

#[test]
fn an_idle_server_does_not_use_up_the_run_time_limit() {
    // D-63: waiting is not running. The handler pool wakes up now and then; those turns are not "running".
    let d = tmp("serve-idle");
    std::fs::write(d.join("main.oxs"), server_src("ignore()", 1, 500, 16)).unwrap();
    let port = free_port();
    let run = spawn_run(&d, "main.oxs", &[format!("--allow-listen=127.0.0.1:{port}"), "--time-limit".into(), "1".into()]);
    std::thread::sleep(Duration::from_secs(25));
    assert_eq!(talk_wait(port, b"after a long idle"), b"after a long idle");
    let o = finish(run);
    let t = all(&o);
    assert_eq!(o.status.code(), Some(0), "{t}");
    assert!(!t.contains("OXS-E0443"), "{t}");
    assert!(out(&o).contains("served 1"), "{t}");
}

/// `spawnSupervised(net, iso, "entry", conn)` of std/serve: the ticket never reaches the program.
#[test]
fn spawn_supervised_moves_a_connection_by_entry_name() {
    let src = r#"import { Log } from "host:log";
import { Iso } from "host:iso";
import { Net } from "host:net";
import { spawnSupervised } from "std/serve";

@isolate_entry
export async function echo(log: Log, net: Net): void {
  const conn = net.adopted();
  switch (conn.kind) {
    case "err":
      log.write(4, "no connection");
    case "ok": {
      const n = await net.recv_async(conn.value, 4096, 5000);
      switch (n.kind) {
        case "ok": {
          const data = net.chunk(conn.value);
          switch (data.kind) {
            case "ok":
              await net.write_async(conn.value, data.value, 5000);
            case "err":
              log.write(4, "chunk failed");
          }
        }
        case "err":
          log.write(4, "recv failed");
      }
      net.close(conn.value);
    }
  }
}

export async function main(log: Log, iso: Iso, net: Net): void {
  const l = net.listen(0);
  switch (l.kind) {
    case "err":
      log.write(4, "no listener");
    case "ok": {
      const c = await net.accept_async(l.value, 20000);
      switch (c.kind) {
        case "err":
          log.write(4, "no client");
        case "ok": {
          const r = await spawnSupervised(net, iso, "echo", c.value);
          switch (r.kind) {
            case "ok":
              log.write(2, "child done");
            case "err":
              log.write(4, `child failed ${r.error.message}`);
          }
          const bad = await spawnSupervised(net, iso, "nothing", c.value);
          switch (bad.kind) {
            case "ok":
              log.write(4, "started a missing entry");
            case "err":
              log.write(2, `missing entry: ${bad.error.message}`);
          }
        }
      }
      net.close_listener(l.value);
    }
  }
}
"#;
    let d = tmp("spawnsup");
    std::fs::write(d.join("main.oxs"), src).unwrap();
    let c = oxi(&["check", "main.oxs"], &d);
    assert_eq!(c.status.code(), Some(0), "{}", all(&c));
    let port = free_port();
    let run = spawn_run(&d, "main.oxs", &[format!("--allow-listen=127.0.0.1:{port}")]);
    assert_eq!(talk(port, b"via spawnSupervised"), b"via spawnSupervised");
    let o = finish(run);
    assert_eq!(o.status.code(), Some(0), "{}", all(&o));
    assert!(out(&o).contains("child done") && out(&o).contains("missing entry: no such isolate entry (status 22)"), "{}", all(&o));
}
