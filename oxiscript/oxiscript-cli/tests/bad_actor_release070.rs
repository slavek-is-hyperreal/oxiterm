//! BAD ACTOR round for the OxiScript 0.0.70 release (docs/stages/release-0.0.70/bad-actor-release.md).
//!
//! Cross-stage differential: the RC optimiser of 8.Perf.2b-2d (`OXI_OPT=1`, the default) against
//! the unoptimised lowering (`OXI_OPT=0`) on programs that use the 8.IO host capabilities from class
//! objects: handles (`Dir`, `Conn`, `Listener`, `Run`) and the capability values themselves kept in
//! class fields, reference cycles through `std/collections` `Map`, closures that capture the owner,
//! entries removed while a walk holds the node, `std/json` and `std/regex` on the bytes the host
//! returned. Both levels must print the same lines, leave the same files and end the same way;
//! the expected lines are pinned too, so a change that breaks both levels alike is also caught.
//! Loopback only, ephemeral ports.
#![cfg(unix)]
#![allow(clippy::doc_markdown, clippy::needless_raw_string_hashes)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

fn tmp(tag: &str) -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let d = std::env::temp_dir().join(format!("oxi-rel070-{}-{}-{tag}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn run_at(opt: u8, dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_oxi"))
        .args(args)
        .current_dir(dir)
        .env("NO_COLOR", "1")
        .env("OXI_OPT", opt.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .unwrap()
}

/// Program output without the lines that legitimately differ between runs (fuel, grant notes
/// naming a directory or port).
fn lines(o: &Output) -> Vec<String> {
    let all = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    all.lines().filter(|l| !l.contains("fuel used") && !l.starts_with("note: host:")).map(str::to_string).collect()
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

fn world(tag: &str, src: &str) -> PathBuf {
    let w = tmp(tag);
    std::fs::write(w.join("main.oxs"), src).unwrap();
    w
}

fn files(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut v: Vec<(String, Vec<u8>)> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap()).map(|e| (e.file_name().to_string_lossy().into_owned(), std::fs::read(e.path()).unwrap())).collect();
    v.sort();
    v
}

const FS_PROGRAM: &str = r##"import { Log } from "host:log";
import { Fs, Dir } from "host:fs";
import { Map } from "std/collections";
import { parse, stringify } from "std/json";
import { Regex } from "std/regex";
import { fromUtf8 } from "std/string";

class Node {
  name: string;
  dir: Dir;
  next: Node | null;
  back: Node | null;
  onVisit: (n: i32) => void;
  constructor(name: string, dir: Dir, onVisit: (n: i32) => void) {
    this.name = name;
    this.dir = dir;
    this.next = null;
    this.back = null;
    this.onVisit = onVisit;
  }
}

class Store {
  fs: Fs;
  dir: Dir;
  cache: Map<string, Node>;
  hits: i32 = 0;
  constructor(fs: Fs, dir: Dir) {
    this.fs = fs;
    this.dir = dir;
    this.cache = new Map<string, Node>();
  }
}

function bytesOf(s: string): u8[] {
  const out: u8[] = [];
  for (const b of s.bytes()) {
    out.push(b);
  }
  return out;
}

function build(st: Store, n: i32): Node | null {
  let head: Node | null = null;
  let prev: Node | null = null;
  for (const i of range(0, n)) {
    const nd = new Node(`f${i}.json`, st.dir, (k: i32) => {
      st.hits = st.hits + k;
    });
    nd.back = prev;
    if (prev !== null) {
      prev.next = nd;
    } else {
      head = nd;
    }
    st.cache.set(nd.name, nd);
    prev = nd;
  }
  return head;
}

function walk(st: Store, head: Node | null, re: Regex, log: Log, round: i32): Result<i32, i32> {
  let cur = head;
  let total: i32 = 0;
  while (cur !== null) {
    const body = `{"name":"${cur.name}","round":${round},"items":[1,2,{"x":"y${round}"}]}`;
    st.fs.write_file(cur.dir, cur.name, bytesOf(body))?;
    const back = st.fs.read(cur.dir, cur.name, 0, 4096)?;
    const s = fromUtf8(back);
    switch (s.kind) {
      case "ok":
        const v = parse(s.value);
        switch (v.kind) {
          case "ok":
            const again = stringify(v.value);
            if (re.isMatch(again)) {
              total = total + 1;
            }
            st.fs.append(cur.dir, "log.txt", bytesOf(`${again}\n`))?;
          case "err":
            log.write(4, "bad json");
        }
      case "err":
        log.write(4, "bad utf8");
    }
    cur.onVisit(1);
    if (total % 3 === 0) {
      st.cache.remove(cur.name);
    }
    cur = cur.next;
  }
  return Ok(total);
}

export function main(log: Log, fs: Fs): void {
  const r = fs.root(0);
  switch (r.kind) {
    case "ok":
      const st = new Store(fs, r.value);
      const re = Regex.compile("\"x\":\"y[0-9]+\"");
      switch (re.kind) {
        case "ok":
          for (const round of range(0, 6)) {
            const head = build(st, 40);
            const t = walk(st, head, re.value, log, round);
            switch (t.kind) {
              case "ok":
                log.write(2, `round ${round}: ${t.value} hits=${st.hits} cached=${st.cache.size()}`);
              case "err":
                log.write(4, `round ${round}: status ${t.error}`);
            }
            st.cache.clear();
          }
          const sz = fs.size(st.dir, "log.txt");
          switch (sz.kind) {
            case "ok":
              log.write(2, `log size ${sz.value}`);
            case "err":
              log.write(4, `size status ${sz.error}`);
          }
        case "err":
          log.write(4, "regex");
      }
    case "err":
      log.write(4, `root ${r.error}`);
  }
}
"##;

const NET_PROGRAM: &str = r##"import { Log } from "host:log";
import { Net, Conn, Listener } from "host:net";
import { Map } from "std/collections";
import { parse, stringify } from "std/json";
import { fromUtf8 } from "std/string";

class Link {
  id: i32;
  client: Conn;
  server: Conn;
  peer: Link | null = null;
  onData: (s: string) => void;
  constructor(id: i32, client: Conn, server: Conn, onData: (s: string) => void) {
    this.id = id;
    this.client = client;
    this.server = server;
    this.onData = onData;
  }
}

class Hub {
  net: Net;
  lst: Listener;
  links: Map<string, Link>;
  got: string[] = [];
  constructor(net: Net, lst: Listener) {
    this.net = net;
    this.lst = lst;
    this.links = new Map<string, Link>();
  }
}

function bytesOf(s: string): u8[] {
  const out: u8[] = [];
  for (const b of s.bytes()) {
    out.push(b);
  }
  return out;
}

function open(h: Hub, id: i32): Result<Link, i32> {
  const c = h.net.connect(0, 2000)?;
  const s = h.net.accept(h.lst, 2000)?;
  const l = new Link(id, c, s, (t: string) => {
    h.got.push(t);
  });
  return Ok(l);
}

function exchange(h: Hub, l: Link, round: i32): Result<i32, i32> {
  const msg = `{"id":${l.id},"round":${round},"tags":["a","b"]}`;
  h.net.write(l.client, bytesOf(msg), 2000)?;
  let buf: u8[] = [];
  while (buf.length < msg.byteLength) {
    const n = h.net.recv(l.server, 4096, 2000)?;
    if (n === 0) {
      return Err(-1);
    }
    const chunk = h.net.chunk(l.server)?;
    buf = buf.concat(chunk);
  }
  const s = fromUtf8(buf);
  switch (s.kind) {
    case "ok":
      const v = parse(s.value);
      switch (v.kind) {
        case "ok":
          l.onData(stringify(v.value));
        case "err":
          return Err(-2);
      }
    case "err":
      return Err(-3);
  }
  return Ok(buf.length);
}

function run(h: Hub, log: Log): Result<i32, i32> {
  let prev: Link | null = null;
  for (const i of range(0, 6)) {
    const l = open(h, i)?;
    l.peer = prev;
    if (prev !== null) {
      prev.peer = l;
    }
    h.links.set(`k${i}`, l);
    prev = l;
  }
  for (const round of range(0, 40)) {
    for (const e of h.links.entries()) {
      exchange(h, e.value, round)?;
      if ((e.value.id + round) % 4 === 0) {
        h.net.close(e.value.client)?;
        h.net.close(e.value.server)?;
        h.links.remove(e.key);
        const n = open(h, (e.value.id * 7 + round + 1) % 1000)?;
        h.links.set(e.key, n);
      }
    }
  }
  return Ok(h.got.length);
}

export function main(log: Log, net: Net): void {
  const lr = net.listen(0);
  switch (lr.kind) {
    case "ok":
      const h = new Hub(net, lr.value);
      const r = run(h, log);
      switch (r.kind) {
        case "ok":
          let all = "";
          for (const g of h.got) {
            all = all + g + "\n";
          }
          log.write(2, `got ${r.value} ${all.byteLength}`);
          log.write(2, all);
        case "err":
          log.write(4, `failed ${r.error}`);
      }
    case "err":
      log.write(4, `listen ${lr.error}`);
  }
}
"##;

const PROC_PROGRAM: &str = r##"import { Log } from "host:log";
import { Proc, Cmd, Run } from "host:proc";
import { Map } from "std/collections";
import { Regex } from "std/regex";
import { fromUtf8 } from "std/string";

class Job {
  name: string;
  run: Run;
  next: Job | null = null;
  done: (out: string) => void;
  constructor(name: string, run: Run, done: (out: string) => void) {
    this.name = name;
    this.run = run;
    this.done = done;
  }
}

class Runner {
  proc: Proc;
  jobs: Map<string, Job>;
  outs: string[] = [];
  constructor(proc: Proc) {
    this.proc = proc;
    this.jobs = new Map<string, Job>();
  }
}

function start(r: Runner, i: i32): Result<Job, i32> {
  const cmd = r.proc.command(0)?;
  r.proc.arg(cmd, `job-${i}`)?;
  r.proc.arg(cmd, `{"n":${i}}`)?;
  const run = r.proc.run(cmd, 5000)?;
  return Ok(new Job(`j${i}`, run, (o: string) => {
    r.outs.push(o);
  }));
}

function collect(r: Runner, j: Job, re: Regex): Result<i32, i32> {
  const n = r.proc.stdout_size(j.run)?;
  const b = r.proc.stdout(j.run, 0, n)?;
  const s = fromUtf8(b);
  switch (s.kind) {
    case "ok":
      j.done(re.replaceAll(s.value, "#"));
    case "err":
      return Err(-1);
  }
  r.proc.release(j.run)?;
  return Ok(n);
}

function go(r: Runner, re: Regex): Result<i32, i32> {
  let total: i32 = 0;
  for (const round of range(0, 1)) {
    let prev: Job | null = null;
    for (const i of range(0, 8)) {
      const j = start(r, round * 10 + i)?;
      j.next = prev;
      r.jobs.set(j.name, j);
      prev = j;
    }
    let cur = prev;
    while (cur !== null) {
      total = total + collect(r, cur, re)?;
      r.jobs.remove(cur.name);
      cur = cur.next;
    }
  }
  return Ok(total);
}

export function main(log: Log, proc: Proc): void {
  const re = Regex.compile("[0-9]+");
  switch (re.kind) {
    case "ok":
      const r = new Runner(proc);
      const t = go(r, re.value);
      switch (t.kind) {
        case "ok":
          log.write(2, `bytes ${t.value} outs ${r.outs.length} left ${r.jobs.size()}`);
          for (const o of r.outs) {
            log.write(2, o);
          }
        case "err":
          log.write(4, `failed ${t.error}`);
      }
    case "err":
      log.write(4, "regex");
  }
}
"##;

#[test]
fn rel70_01_rc_optimiser_and_host_fs_agree() {
    let w = world("fs", FS_PROGRAM);
    let mut seen = Vec::new();
    for opt in [0u8, 1] {
        let d = w.join(format!("grant{opt}"));
        std::fs::create_dir_all(&d).unwrap();
        let grant = format!("--allow-fs={}", d.display());
        let o = run_at(opt, &w, &["run", "main.oxs", "--fuel", "2000000000", &grant]);
        assert!(o.status.success(), "opt {opt}: {:?}", lines(&o));
        seen.push((lines(&o), files(&d)));
    }
    assert_eq!(seen[0], seen[1], "opt 0 and opt 1 differ");
    let out = &seen[1].0;
    assert!(out.iter().any(|l| l == "round 5: 40 hits=240 cached=27"), "{out:?}");
    assert!(out.iter().any(|l| l == "log size 13140"), "{out:?}");
    assert_eq!(seen[1].1.len(), 41, "40 json files and the log");
}

#[test]
fn rel70_01_rc_optimiser_and_host_net_agree() {
    let w = world("net", NET_PROGRAM);
    let mut seen = Vec::new();
    for opt in [0u8, 1] {
        let p = free_port();
        let listen = format!("--allow-listen=127.0.0.1:{p}");
        let connect = format!("--allow-net=127.0.0.1:{p}");
        let o = run_at(opt, &w, &["run", "main.oxs", "--fuel", "2000000000", &listen, &connect]);
        assert!(o.status.success(), "opt {opt}: {:?}", lines(&o));
        seen.push(lines(&o));
    }
    assert_eq!(seen[0], seen[1], "opt 0 and opt 1 differ");
    assert!(seen[1].iter().any(|l| l == "got 240 9206"), "{:?}", seen[1]);
}

#[test]
fn rel70_01_rc_optimiser_and_host_proc_agree() {
    // the same spelling as io_8io_slice2.rs (on the CI runner /bin/echo is the coreutils multi-call binary)
    let grant = "--allow-proc=/bin/echo";
    let w = world("proc", PROC_PROGRAM);
    let mut seen = Vec::new();
    for opt in [0u8, 1] {
        let o = run_at(opt, &w, &["run", "main.oxs", "--fuel", "2000000000", grant]);
        assert!(o.status.success(), "opt {opt}: {:?}", lines(&o));
        seen.push(lines(&o));
    }
    assert_eq!(seen[0], seen[1], "opt 0 and opt 1 differ");
    assert!(seen[1].iter().any(|l| l == "bytes 112 outs 8 left 0"), "{:?}", seen[1]);
}

const BLOCKING_SERVER: &str = r##"import { Log } from "host:log";
import { Net } from "host:net";

export function main(log: Log, net: Net): void {
  const lr = net.listen(0);
  switch (lr.kind) {
    case "ok":
      let n: i32 = 0;
      while (n < 1000) {
        const c = net.accept(lr.value, 3000);
        switch (c.kind) {
          case "ok":
            log.write(2, "accepted");
          case "err":
            n = n + 1;
        }
      }
    case "err":
      log.write(4, "listen");
  }
}
"##;

/// REL70-02 (documented residue, `abi.md` 5.10): with `--fuel unlimited` the wall-clock limit is
/// checked between instructions, so a blocked `accept` overruns `--time-limit` by at most its own
/// timeout (here 3 s, at most 30 s), and the loop still ends at the first check after it.
#[test]
fn rel70_02_wall_clock_limit_ends_a_blocked_server_loop_after_one_call() {
    let w = world("block", BLOCKING_SERVER);
    let listen = format!("--allow-listen=127.0.0.1:{}", free_port());
    let t0 = std::time::Instant::now();
    let o = run_at(1, &w, &["run", "main.oxs", "--fuel", "unlimited", "--time-limit", "1", &listen]);
    let took = t0.elapsed();
    let out = lines(&o).join("\n");
    assert!(out.contains("wall-clock limit"), "{out}");
    assert!(took >= std::time::Duration::from_secs(1), "{took:?}");
    assert!(took < std::time::Duration::from_secs(20), "the limit should end the loop after one blocked call: {took:?}");
}
