//! BAD ACTOR round for the OxiScript 0.0.75 release (docs/stages/release-0.0.75/bad-actor-release.md).
//!
//! Cross-feature checks the stage rounds could not make, because the parts were merged separately:
//! linked Rust crates (8.N slice 3) with callbacks into OxiScript that build class graphs with
//! cycles, at `opt 0` and `opt 1` (the RC optimiser) and on wasmi and native `fuel: on` (8.2b part 2)
//! with equal fuel units; the same with `host:fs` handles (wasmi only: native has no `host:fs`); and
//! the D-61 module size budget (a warning at build, never in the manifest, never a refusal) against
//! the optional host ceiling (`--max-module-mib`).
//!
//! The native part needs the w2c2 toolchain (`OXI_W2C2_SRC`, `OXI_NATIVE_HOST_LIB`) and the
//! `oxi-native` binary (`OXI_NATIVE_BIN`, or next to `oxi` in the same target directory); without
//! them it SKIPS loudly (not gate evidence). `OXI_REQUIRE_W2C2=1` turns a missing toolchain into a
//! failure. A native build of a module that links the Rust bridge takes minutes (C of ~2.4 MB Wasm).
#![cfg(unix)]
#![allow(clippy::doc_markdown, clippy::needless_raw_string_hashes)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

fn tmp(tag: &str) -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let d = std::env::temp_dir().join(format!("oxi-rel075-{}-{}-{tag}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn oxi_at(opt: u8, dir: &Path, args: &[&str]) -> Output {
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

fn text(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

/// What the program printed (stdout), without the run statistics.
fn out_lines(o: &Output) -> Vec<String> {
    String::from_utf8_lossy(&o.stdout).lines().map(str::to_string).collect()
}

/// `oxi run -v` prints `oxi run: fuel used: N` on stderr.
fn fuel_used(o: &Output) -> u64 {
    let e = String::from_utf8_lossy(&o.stderr);
    let l = e.lines().find_map(|l| l.strip_prefix("oxi run: fuel used: ")).unwrap_or_else(|| panic!("no fuel line:\n{}", text(o)));
    l.trim().parse().unwrap()
}

fn project(tag: &str, crates: &str, needs: &str, extra_toml: &str, src: &str) -> PathBuf {
    let d = tmp(tag);
    std::fs::write(
        d.join("oxi.toml"),
        format!("[package]\nname = \"{tag}\"\nversion = \"0.1.0\"\nedition = \"2026\"\nneeds = [{needs}]\n\n[rust]\ncrates = [{crates}]\n{extra_toml}"),
    )
    .unwrap();
    std::fs::write(d.join("main.oxs"), src).unwrap();
    d
}

fn files(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut v: Vec<(String, Vec<u8>)> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap()).map(|e| (e.file_name().to_string_lossy().into_owned(), std::fs::read(e.path()).unwrap())).collect();
    v.sort();
    v
}

/// Linked `rust:regex` calls back into OxiScript (`visitMatches`), and the callback builds a doubly
/// linked class graph that is also held by a `Map` (cycles); `rust:json` on a string with an escape;
/// `rust:image` blur and grayscale with every handle released (`live 0`).
const GRAPH_PROGRAM: &str = r##"import { Log } from "host:log";
import { Map } from "std/collections";
import { CompiledRegex } from "rust:regex";
import { pretty, get } from "rust:json";
import { DynImage } from "rust:image";

class Node {
  name: string;
  next: Node | null;
  back: Node | null;
  constructor(name: string) {
    this.name = name;
    this.next = null;
    this.back = null;
  }
}

class Graph {
  nodes: Map<string, Node>;
  head: Node | null;
  count: i32;
  constructor() {
    this.nodes = new Map<string, Node>();
    this.head = null;
    this.count = 0;
  }
  add(name: string): void {
    const n = new Node(name);
    const h = this.head;
    if (h !== null) {
      n.next = h;
      h.back = n;
    }
    this.head = n;
    this.nodes.set(name, n);
    this.count = this.count + 1;
  }
}

function rs(r: Result<string | null, string>): string {
  switch (r.kind) {
    case "ok":
      return r.value ?? "null";
    case "err":
      return `E:${r.error}`;
  }
}

function walk(rounds: i32): string {
  const g = new Graph();
  const re = CompiledRegex.compileNew("[a-z]+[0-9]");
  switch (re.kind) {
    case "err":
      return `rx E:${re.error}`;
    case "ok":
      let text = "";
      for (const i of range(0, rounds)) {
        text = `${text} w${i % 7}x${i}`;
      }
      const seen = re.value.visitMatches(text, (m: string, idx: i32): bool => {
        g.add(`${m}/${idx}`);
        return idx < rounds - 2;
      });
      re.value.deinit();
      let total = 0;
      let cur = g.head;
      while (cur !== null) {
        total = total + cur.name.byteLength;
        cur = cur.next;
      }
      return `seen ${seen} nodes ${g.count} bytes ${total}`;
  }
}

function img(w: u32, h: u32): string {
  const px: u8[] = [];
  for (const i of range(0, (w * h * 4u32) as i32)) {
    px.push(((i * 31 + 7) % 251) as u8);
  }
  const r = DynImage.fromRgba(w, h, px);
  switch (r.kind) {
    case "err":
      return `img E:${r.error}`;
    case "ok":
      const b = r.value.blur(1.5f32);
      const g = b.grayscale();
      const out = g.toRgba();
      let s: u32 = 0;
      for (const v of out) {
        s = s +% (v as u32);
      }
      g.deinit();
      b.deinit();
      r.value.deinit();
      return `img ${out.length} ${s} live ${DynImage.liveHandles()}`;
  }
}

@host export function step(n: i32): i32 {
  const s = walk(n);
  return s.byteLength;
}

export function main(log: Log): void {
  log.write(2, walk(40));
  const doc = `{"a":[1,2,{"b":"x\\u00e9"}],"n":-0.5e3}`;
  log.write(2, rs(get(doc, "/a/2/b")));
  const pr = pretty(doc);
  switch (pr.kind) {
    case "ok":
      log.write(2, `pretty ok`);
    case "err":
      log.write(2, `pretty E`);
  }
  log.write(2, img(9u32, 7u32));
}
"##;

/// `host:fs` handles kept in a class next to a `Map` of entries that point at each other and own
/// `rust:serde_json` handles created inside a `rust:regex` callback over the bytes the host returned.
const FS_PROGRAM: &str = r##"import { Log } from "host:log";
import { Fs, Dir } from "host:fs";
import { Map } from "std/collections";
import { fromUtf8 } from "std/string";
import { CompiledRegex } from "rust:regex";
import { JsonValue } from "rust:serde_json";
import { sha256Hex } from "rust:sha2";

class Entry {
  name: string;
  peer: Entry | null;
  doc: JsonValue | null;
  constructor(name: string) {
    this.name = name;
    this.peer = null;
    this.doc = null;
  }
}

class Book {
  fs: Fs;
  dir: Dir;
  byName: Map<string, Entry>;
  hits: i32 = 0;
  constructor(fs: Fs, dir: Dir) {
    this.fs = fs;
    this.dir = dir;
    this.byName = new Map<string, Entry>();
  }
}

function bytesOf(s: string): u8[] {
  const out: u8[] = [];
  for (const b of s.bytes()) {
    out.push(b);
  }
  return out;
}

function textOf(b: u8[]): string {
  const r = fromUtf8(b);
  switch (r.kind) {
    case "ok":
      return r.value;
    case "err":
      return "";
  }
}

function round(bk: Book, re: CompiledRegex, r: i32): Result<string, i32> {
  let body = "";
  for (const i of range(0, 12)) {
    body = `${body}{"id":"k${r}x${i}","v":${i * r}}\n`;
  }
  bk.fs.write_file(bk.dir, `r${r}.jsonl`, bytesOf(body))?;
  const back = bk.fs.read(bk.dir, `r${r}.jsonl`, 0, 65536)?;
  let prev: Entry | null = null;
  const n = re.visitMatches(textOf(back), (m: string, idx: i32): bool => {
    const e = new Entry(m);
    const p = JsonValue.parse(m);
    switch (p.kind) {
      case "ok":
        e.doc = p.value;
      case "err":
        bk.hits = bk.hits - 1000;
    }
    const pv = prev;
    e.peer = pv;
    if (pv !== null) {
      pv.peer = e;
    }
    prev = e;
    bk.byName.set(`${r}/${idx}`, e);
    bk.hits = bk.hits + 1;
    return true;
  });
  let sum: i64 = 0;
  for (const k of bk.byName.keys()) {
    const e = bk.byName.get(k);
    if (e !== null) {
      const d = e.doc;
      if (d !== null) {
        const v = d.getKey("v");
        if (v !== null) {
          sum = sum + (v.asI64() ?? 0i64);
          v.deinit();
        }
      }
    }
  }
  for (const k of bk.byName.keys()) {
    const e = bk.byName.get(k);
    if (e !== null) {
      const d = e.doc;
      if (d !== null) {
        d.deinit();
      }
      e.doc = null;
    }
  }
  bk.byName.clear();
  bk.fs.append(bk.dir, "digest.txt", bytesOf(`${r} ${n} ${sum}\n`))?;
  return Ok(`round ${r}: ${n} sum ${sum} hits ${bk.hits} live ${JsonValue.liveHandles()}`);
}

export function main(log: Log, fs: Fs): void {
  const root = fs.root(0);
  switch (root.kind) {
    case "err":
      log.write(4, `root ${root.error}`);
    case "ok":
      const bk = new Book(fs, root.value);
      const re = CompiledRegex.compileNew("\\{[^}]*\\}");
      switch (re.kind) {
        case "err":
          log.write(4, `rx ${re.error}`);
        case "ok":
          for (const r of range(0, 5)) {
            const res = round(bk, re.value, r);
            switch (res.kind) {
              case "ok":
                log.write(2, res.value);
              case "err":
                log.write(4, `status ${res.error}`);
            }
          }
          re.value.deinit();
          const dg = fs.read(root.value, "digest.txt", 0, 4096);
          switch (dg.kind) {
            case "ok":
              log.write(2, `digest ${sha256Hex(dg.value)}`);
            case "err":
              log.write(4, `digest status ${dg.error}`);
          }
      }
  }
}
"##;

/// The graph program without `rust:image`: it links only the smaller `BridgeCore` blob (regex, json),
/// which keeps the native builds of the differential below to a couple of minutes.
fn core_program() -> String {
    let start = GRAPH_PROGRAM.find("function img(").unwrap();
    let end = GRAPH_PROGRAM.find("@host export").unwrap();
    let mut s = format!("{}{}", &GRAPH_PROGRAM[..start], &GRAPH_PROGRAM[end..]);
    s = s.replace("import { DynImage } from \"rust:image\";\n", "").replace("  log.write(2, img(9u32, 7u32));\n", "");
    assert!(!s.contains("image") && !s.contains("img("), "{s}");
    s
}

const GRAPH_LINES: [&str; 4] = ["seen 39 nodes 39 bytes 185", "\"x\u{e9}\"", "pretty ok", "img 252 31587 live 0"];

#[test]
fn rel75_01_rust_callbacks_building_cycles_agree_at_opt0_and_opt1() {
    let d = project("graph", "\"regex\", \"json\", \"image\"", "\"host:log@1\"", "", GRAPH_PROGRAM);
    let mut seen = Vec::new();
    for opt in [0u8, 1] {
        let o = oxi_at(opt, &d, &["run", "-v"]);
        assert!(o.status.success(), "opt {opt}: {}", text(&o));
        seen.push((out_lines(&o), fuel_used(&o)));
    }
    assert_eq!(seen[0].0, seen[1].0, "opt 0 and opt 1 print different lines");
    assert_eq!(seen[1].0, GRAPH_LINES, "pinned output");
    assert!(seen[0].1 > 0 && seen[1].1 > 0);
}

#[test]
fn rel75_01_host_fs_handles_and_rust_handles_agree_at_opt0_and_opt1() {
    let d = project("fs", "\"regex\", \"serde_json\", \"sha2\"", "\"host:log@1\", \"host:fs@1\"", "", FS_PROGRAM);
    let mut seen = Vec::new();
    for opt in [0u8, 1] {
        let g = d.join(format!("grant{opt}"));
        std::fs::create_dir_all(&g).unwrap();
        let grant = format!("--allow-fs={}", g.display());
        let o = oxi_at(opt, &d, &["run", &grant]);
        assert!(o.status.success(), "opt {opt}: {}", text(&o));
        seen.push((out_lines(&o), files(&g)));
    }
    assert_eq!(seen[0], seen[1], "opt 0 and opt 1 differ (output or files)");
    let out = &seen[1].0;
    assert_eq!(out.len(), 6, "{out:?}");
    assert_eq!(out[4], "round 4: 12 sum 264 hits 60 live 0");
    assert_eq!(out[5], "digest 581519a1c0b529c2b2aa48531aa2ad1368d18a2d3baade485c27e518344ba089");
    assert_eq!(seen[1].1.len(), 6, "five jsonl files and the digest");
}

/// D-61: the programmer's budget (`[limits] module_mib`) warns at `oxi build` and `oxi run` with the
/// exact size, is never written to the manifest and never refuses; the host ceiling is off for
/// `oxi run` unless the operator passes `--max-module-mib`, and then it is `OXS-E0409` naming the switch.
#[test]
fn rel75_03_module_budget_warns_and_the_host_ceiling_is_opt_in() {
    // Full Bridge (`image` + `regex` + `json`) exceeds 2 MiB uninstrumented while staying under 8 MiB.
    let d = project("budget", "\"regex\", \"json\", \"image\"", "\"host:log@1\"", "\n[limits]\nmodule_mib = 1\n", GRAPH_PROGRAM);
    let b = oxi_at(1, &d, &["build", "-o", "m.wasm"]);
    assert!(b.status.success(), "{}", text(&b));
    let bt = text(&b);
    assert!(bt.contains("warning[OXS-W0432]") && bt.contains("exceeding the 1 MiB budget"), "{bt}");
    let wasm = std::fs::read(d.join("m.wasm")).unwrap();
    let size = wasm.len();
    assert!(size > 2 << 20 && size < 8 << 20, "Bridge module size {size}");
    assert!(bt.contains(&format!("module size is {size} bytes")), "{bt}");
    // the budget never reaches the manifest (it is the author's note, not a request to the host)
    let hay = String::from_utf8_lossy(&wasm);
    assert!(!hay.contains("module_mib") && !hay.contains("module="), "budget leaked into the module");

    let r = oxi_at(1, &d, &["run"]);
    assert!(r.status.success(), "{}", text(&r));
    assert!(text(&r).contains("warning[OXS-W0432]"), "{}", text(&r));
    assert_eq!(out_lines(&r), GRAPH_LINES);

    let low = oxi_at(1, &d, &["run", "--max-module-mib", "2"]);
    assert!(!low.status.success(), "{}", text(&low));
    let lt = text(&low);
    assert!(lt.contains("OXS-E0409") && lt.contains("host: oxi run") && lt.contains("--max-module-mib"), "{lt}");
    assert!(out_lines(&low).is_empty(), "nothing ran: {lt}");

    let high = oxi_at(1, &d, &["run", "--max-module-mib", "8"]);
    assert!(high.status.success(), "{}", text(&high));
    assert_eq!(out_lines(&high), GRAPH_LINES);
}

fn native_tools() -> Option<PathBuf> {
    let required = std::env::var("OXI_REQUIRE_W2C2").is_ok();
    let skip = |why: String| -> Option<PathBuf> {
        assert!(!required, "OXI_REQUIRE_W2C2 is set but {why}");
        eprintln!("SKIPPED (not gate evidence): {why}");
        None
    };
    if std::env::var("OXI_W2C2_SRC").is_err() {
        return skip("OXI_W2C2_SRC is not set (w2c2 toolchain)".into());
    }
    if std::env::var("OXI_NATIVE_HOST_LIB").is_err() {
        return skip("OXI_NATIVE_HOST_LIB is not set (cargo build --release -p oxiscript-native-host)".into());
    }
    let bin = std::env::var("OXI_NATIVE_BIN").map_or_else(|_| Path::new(env!("CARGO_BIN_EXE_oxi")).with_file_name("oxi-native"), PathBuf::from);
    if !bin.is_file() && std::env::var("OXI_NATIVE_BIN").is_err() {
        // same profile as `oxi` (its directory is target/<profile>), like the native tests build the host library
        let release = bin.parent().and_then(Path::file_name).is_some_and(|d| d == "release");
        let mut c = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
        c.args(["build", "-p", "oxiscript-native", "--bin", "oxi-native"]);
        if release {
            c.arg("--release");
        }
        let _ = c.status();
    }
    if !bin.is_file() {
        return skip(format!("no oxi-native binary at {} (cargo build -p oxiscript-native --bin oxi-native, same profile, or set OXI_NATIVE_BIN)", bin.display()));
    }
    Some(bin)
}

fn native(bin: &Path, dir: &Path, args: &[&str]) -> Output {
    Command::new(bin).args(args).current_dir(dir).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).output().unwrap()
}

/// 8.N x 8.2b: `oxi build` produces an uninstrumented `.wasm` by default (for `wasmi` and native
/// `fuel: off`); when explicitly instrumented with `oxiscript_wasm::meter::instrument` (the
/// `instrument_fuel: true` pass), a module linking the Rust bridge charges the same fuel units on
/// `wasmi` and as a native `fuel: on` executable at both optimisation levels, for `main` and for
/// later host calls (the callback re-enters OxiScript from Rust). `oxi run -v` and `fuel: off`
/// print the same lines.
#[test]
fn rel75_02_native_fuel_on_charges_the_same_units_as_wasmi_with_linked_rust() {
    let Some(bin) = native_tools() else { return };
    let d = project("native", "\"regex\", \"json\"", "\"host:log@1\"", "", &core_program());
    let mut logs = Vec::new();
    for opt in [0u8, 1] {
        let wasm = format!("m{opt}.wasm");
        let metered_wasm = format!("m{opt}.metered.wasm");
        let b = oxi_at(opt, &d, &["build", "-o", &wasm]);
        assert!(b.status.success(), "{}", text(&b));
        let raw = std::fs::read(d.join(&wasm)).unwrap();
        assert!(oxiscript_wasm::meter::verify(&raw).is_err(), "opt {opt}: default `oxi build` must be uninstrumented");
        let metered = oxiscript_wasm::meter::instrument(&raw).unwrap();
        std::fs::write(d.join(&metered_wasm), &metered).unwrap();

        let r = oxi_at(opt, &d, &["run", "-v"]);
        assert!(r.status.success(), "{}", text(&r));
        assert!(fuel_used(&r) > 0);
        assert_eq!(out_lines(&r), GRAPH_LINES[..3], "opt {opt}: oxi run");

        let n = native(&bin, &d, &["run", &metered_wasm, "--fuel-mode", "on", "--report-fuel", "--diff", "--call", "step", "i32:30", "--call", "step", "i32:5"]);
        let nt = text(&n);
        assert_eq!(n.status.code(), Some(0), "opt {opt}: {nt}");
        assert!(nt.contains("wasmi and native transcripts are identical"), "opt {opt}: {nt}");
        let lines = out_lines(&n);
        assert!(lines.iter().any(|l| l.starts_with("fuel init ")), "opt {opt}: missing fuel init:\n{nt}");
        assert!(lines.iter().filter(|l| l.starts_with("fuel step ")).count() == 2, "{nt}");
        let log: Vec<String> = lines.iter().filter(|l| l.starts_with("log ")).cloned().collect();
        assert_eq!(log, GRAPH_LINES[..3].iter().map(|l| format!("log 2 {l}")).collect::<Vec<_>>(), "opt {opt}");
        logs.push(log);
    }
    let off = native(&bin, &d, &["run", "m1.wasm", "--fuel-mode", "off", "--call", "step", "i32:30", "--call", "step", "i32:5"]);
    assert_eq!(off.status.code(), Some(0), "{}", text(&off));
    let off_log: Vec<String> = out_lines(&off).into_iter().filter(|l| l.starts_with("log ")).collect();
    assert_eq!(off_log, logs[1], "fuel: off prints other lines than fuel: on");
    let off_ret: Vec<String> = out_lines(&off).into_iter().filter(|l| l.starts_with("ret ")).collect();
    assert_eq!(off_ret, ["ret step i32:26", "ret step i32:23"]);
}
