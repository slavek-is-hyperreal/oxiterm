#![allow(clippy::pedantic, clippy::nursery)]
//! BAD ACTOR, stage 8.N slice 1 (`import ... from "rust:<crate>"`): `docs/stages/8.N/bad-actor-slice1.md`.
//!
//! `probe_bridge_*` = an attack that held (passes). `r_bridge_*` = a finding (fails until fixed).
//! Heavy: run with `--release`.
mod common;
use common::{compile, compile_with_mode, Prog};
use oxiscript_abi::trap::TrapKind;
use oxiscript_runtime::{Error, Limits, Value};

fn lim() -> Limits {
    Limits { fuel_per_call: 4_000_000_000, ..Default::default() }
}

fn load(src: &str) -> Prog {
    Prog::from_wasm_limits(compile(src), lim())
}

fn load_lim(src: &str, l: Limits) -> Prog {
    Prog::from_wasm_limits(compile(src), l)
}

fn i(v: i32) -> Value {
    Value::I32(v)
}

fn as_i32(v: &[Value]) -> i32 {
    match v.first() {
        Some(Value::I32(n)) => *n,
        other => panic!("expected i32, got {other:?}"),
    }
}

const HDR: &str = "import { Log } from \"host:log\";\nexport function main(log: Log): void {}\n";

fn src(imports: &str, body: &str) -> String {
    format!("{HDR}{imports}\n{body}")
}

// ---------------------------------------------------------------- 1. memory, allocator, protocol

/// Every result shape of the protocol (bytes, scalar, NONE, error text) many times over:
/// the heap must stop growing and nothing may stay live at the end.
const CHURN: &str = r#"
import { find, replaceAll, isMatch } from "rust:regex";
import { zlibCompress, zlibDecompress, inflate } from "rust:miniz";
import { pretty, get, validate } from "rust:json";
import { repeat } from "std/string";

@host export function churn(n: i32): i32 {
  let ok: i32 = 0;
  const hay = repeat("ab", 2000) + "xyz";
  const data: u8[] = [];
  for (const k of range(0, 5000)) {
    data.push((k % 13) as u8);
  }
  for (const k of range(0, n)) {
    const f = find("(?-u)x[a-z]z", hay);
    switch (f.kind) {
      case "ok":
        if ((f.value ?? "") === "xyz") { ok = ok + 1; }
      case "err":
        ok = ok - 1000;
    }
    const none = find("(?-u)q", hay);
    switch (none.kind) {
      case "ok":
        if ((none.value ?? "none") === "none") { ok = ok + 1; }
      case "err":
        ok = ok - 1000;
    }
    const bad = isMatch("(", "x");
    switch (bad.kind) {
      case "ok":
        ok = ok - 1000;
      case "err":
        ok = ok + 1;
    }
    const r = replaceAll("(?-u)b", hay, "BB");
    switch (r.kind) {
      case "ok":
        if (r.value.byteLength === 6003) { ok = ok + 1; }
      case "err":
        ok = ok - 1000;
    }
    const z = zlibCompress(data, 6);
    const back = zlibDecompress(z, 100000);
    switch (back.kind) {
      case "ok":
        if (back.value.length === 5000) { ok = ok + 1; }
      case "err":
        ok = ok - 1000;
    }
    const garbage = inflate(data, 100000);
    switch (garbage.kind) {
      case "ok":
        ok = ok - 1000;
      case "err":
        ok = ok + 1;
    }
    const p = pretty("{\"b\":[1,2,{\"c\":null}],\"a\":\"x\"}");
    switch (p.kind) {
      case "ok":
        ok = ok + 1;
      case "err":
        ok = ok - 1000;
    }
    const g = get("{\"a\":1}", "/zz");
    switch (g.kind) {
      case "ok":
        if (g.value === null) { ok = ok + 1; }
      case "err":
        ok = ok - 1000;
    }
    if (validate("{") !== null) { ok = ok + 1; }
  }
  return ok;
}
"#;

#[test]
fn probe_bridge_no_heap_growth_over_many_calls() {
    let mut p = load(&src("", CHURN));
    // warm-up as large as one measured round, so the debug runtime's free quarantine is full before the
    // baseline (R2 note: 20 calls left it filling, 19 -> 21 pages under OXI_RUNTIME=linked-debug, not a leak)
    assert_eq!(as_i32(&p.call("churn", &[i(200)])), 200 * 9);
    let pages0 = p.rt.memory_pages();
    for _ in 0..5 {
        assert_eq!(as_i32(&p.call("churn", &[i(200)])), 200 * 9);
    }
    let pages1 = p.rt.memory_pages();
    assert_eq!(pages0, pages1, "heap grew over 1000 bridge round trips: {pages0} -> {pages1} pages");
    assert_eq!(p.rt.live_objects().unwrap(), 0, "live objects between calls");
    p.finish();
}

/// `oxb_*` and the shim internals must not be exports of the final module; the module must
/// import nothing outside `host:`.
#[test]
fn probe_bridge_oxb_exports_absent_from_final_module() {
    let p = load(&src("", CHURN));
    for name in [
        "oxb_take",
        "oxb_regex_is_match",
        "oxb_regex_find",
        "oxb_regex_replace_all",
        "oxb_miniz_deflate",
        "oxb_miniz_zlib_compress",
        "oxb_miniz_inflate",
        "oxb_miniz_zlib_decompress",
        "oxb_json_validate",
        "oxb_json_pretty",
        "oxb_json_get",
        "oxb_selftest_panic",
        "oxb_selftest_alloc",
        "__oxi_set_trap",
    ] {
        assert!(p.rt.export_type(name).is_none(), "`{name}` is exported by the final module");
    }
    assert!(p.rt.user_exports().iter().all(|e| !e.starts_with("oxb_")), "{:?}", p.rt.user_exports());
    // imports: walk the import section by hand (no wasmparser dev-dependency here)
    for m in wasm_import_modules(&p.wasm) {
        assert!(m.starts_with("host:"), "final module imports `{m}`");
    }
}

/// Minimal reader of the import section: the module names of all imports.
fn wasm_import_modules(w: &[u8]) -> Vec<String> {
    fn leb(w: &[u8], pos: &mut usize) -> u32 {
        let (mut r, mut s) = (0u32, 0);
        loop {
            let b = w[*pos];
            *pos += 1;
            r |= u32::from(b & 0x7f) << s;
            if b & 0x80 == 0 {
                return r;
            }
            s += 7;
        }
    }
    fn name(w: &[u8], pos: &mut usize) -> String {
        let n = leb(w, pos) as usize;
        let s = String::from_utf8_lossy(&w[*pos..*pos + n]).into_owned();
        *pos += n;
        s
    }
    let mut pos = 8;
    let mut out = Vec::new();
    while pos < w.len() {
        let id = w[pos];
        pos += 1;
        let size = leb(w, &mut pos) as usize;
        let end = pos + size;
        if id == 2 {
            let mut q = pos;
            let n = leb(w, &mut q);
            for _ in 0..n {
                let m = name(w, &mut q);
                let _f = name(w, &mut q);
                match w[q] {
                    0x00 => {
                        q += 1;
                        leb(w, &mut q);
                    }
                    k => panic!("unexpected import kind {k:#x}"),
                }
                out.push(m);
            }
        }
        pos = end;
    }
    out
}

/// A program without a `rust:` call links the plain runtime (an unused `rust:` import too).
#[test]
fn probe_bridge_unused_rust_import_stays_on_plain_runtime() {
    let w = compile(&src("import { isMatch } from \"rust:regex\";", "@host export function f(n: i32): i32 { return n; }"));
    // Size is only a coarse guard (the exact check is the `oxb_` scan below): the smallest bridge blob
    // (BridgeCore) is about 1 MB, the plain runtime about 200 KB since the async scheduler (8.4 A1).
    assert!(w.len() < 500_000, "unused rust: import pulled the bridge blob: {} bytes", w.len());
    assert!(!w.windows(4).any(|x| x == b"oxb_"), "plain module mentions oxb_");
}

/// The builder's paths must not end up in every compiled program (panic locations of the
/// crates). `oxiscript-wasm/build.rs` remaps `$HOME`, `$CARGO_HOME` and the registry.
#[test]
fn probe_bridge_blob_carries_no_builder_paths() {
    let w = compile(&src("", CHURN));
    let home = std::env::var("HOME").unwrap_or_else(|_| "/home/".into());
    for needle in [home.as_bytes(), b".cargo/registry", b"/home/", b"/Users/"] {
        assert!(
            !w.windows(needle.len()).any(|x| x == needle),
            "compiled program contains `{}`",
            String::from_utf8_lossy(needle)
        );
    }
}

// ---------------------------------------------------------------- 2. hostile data

const MINIZ: &str = r#"
import { zlibCompress, zlibDecompress, inflate, deflate } from "rust:miniz";

function zeros(n: i32): u8[] {
  const a: u8[] = [];
  for (const k of range(0, n)) {
    a.push(0);
  }
  return a;
}

// length of the result, -1 for an Err
@host export function bomb(n: i32, maxOut: i32): i32 {
  const z = zlibCompress(zeros(n), 9);
  const r = zlibDecompress(z, maxOut);
  switch (r.kind) {
    case "ok":
      return r.value.length;
    case "err":
      return -1;
  }
}

@host export function rawBomb(n: i32, maxOut: i32): i32 {
  const r = inflate(deflate(zeros(n), 9), maxOut);
  switch (r.kind) {
    case "ok":
      return r.value.length;
    case "err":
      return -1;
  }
}

@host export function empty(maxOut: i32): i32 {
  const e: u8[] = [];
  const a = inflate(e, maxOut);
  const b = zlibDecompress(e, maxOut);
  let r: i32 = 0;
  switch (a.kind) {
    case "ok":
      r = r + 10 + a.value.length;
    case "err":
      r = r + 1;
  }
  switch (b.kind) {
    case "ok":
      r = r + 100 + b.value.length;
    case "err":
      r = r + 2;
  }
  return r;
}

@host export function level(l: i32): i32 {
  const z = zlibCompress(zeros(1000), l);
  const r = zlibDecompress(z, 1000000);
  switch (r.kind) {
    case "ok":
      return r.value.length;
    case "err":
      return -1;
  }
}
"#;

#[test]
fn probe_bridge_decompression_bomb_is_bounded_by_max_out() {
    let mut p = load(&src("", MINIZ));
    // 1 MB of zeros compress to about 1 KB; maxOut decides
    assert_eq!(as_i32(&p.call("bomb", &[i(1_000_000), i(1000)])), -1);
    assert_eq!(as_i32(&p.call("bomb", &[i(1_000_000), i(-5)])), -1, "negative maxOut must be a 0 limit");
    assert_eq!(as_i32(&p.call("bomb", &[i(1_000_000), i(i32::MIN)])), -1);
    assert_eq!(as_i32(&p.call("bomb", &[i(1_000_000), i(2_000_000)])), 1_000_000);
    assert_eq!(as_i32(&p.call("rawBomb", &[i(1_000_000), i(500_000)])), -1);
    // levels outside 0..10 are clamped, never a panic
    for l in [-1_000_000, -1, 0, 10, 11, i32::MAX, i32::MIN] {
        assert_eq!(as_i32(&p.call("level", &[i(l)])), 1000, "level {l}");
    }
    p.finish();
}

/// Empty input: must be a quick `Err` (or `Ok([])`), never a loop until the fuel runs out
/// (miniz grows its output buffer from `2 * input.len()`).
#[test]
fn probe_bridge_inflate_empty_input_terminates() {
    let mut p = load(&src("", MINIZ));
    for m in [0, 1, 100, i32::MAX] {
        let r = p.rt.call_export("empty", &[i(m)]);
        let v = r.unwrap_or_else(|e| panic!("empty({m}) trapped: {e}"));
        assert_eq!(as_i32(&v), 3, "empty input must be an Err on both paths (maxOut {m})");
        assert!(p.rt.last_fuel_used() < 5_000_000, "empty({m}) used {} fuel", p.rt.last_fuel_used());
    }
    p.finish();
}

/// The documented contract is "output larger than `maxOut` bytes is an `Err`": an output of
/// exactly `maxOut` bytes is not larger and must decode.
#[test]
fn probe_bridge_inflate_output_of_exactly_max_out_decodes() {
    let mut p = load(&src("", MINIZ));
    let mut bad = Vec::new();
    for n in [1, 100, 1000, 4096, 65_536, 100_000] {
        let a = as_i32(&p.call("bomb", &[i(n), i(n)]));
        let b = as_i32(&p.call("rawBomb", &[i(n), i(n)]));
        if a != n || b != n {
            bad.push((n, a, b));
        }
    }
    assert!(bad.is_empty(), "(size, zlib result, raw result) with maxOut == size: {bad:?}");
}

/// A bomb with a `maxOut` above what the heap can hold: a deterministic out-of-memory trap
/// (never UB), the instance is poisoned, and a fresh instance is unaffected.
#[test]
fn probe_bridge_bomb_over_memory_traps_deterministically() {
    let l = Limits { max_memory_pages: 64, ..lim() }; // 4 MiB
    let s = src("", MINIZ);
    let mut kinds = Vec::new();
    for _ in 0..2 {
        let mut p = load_lim(&s, l.clone());
        let e = p.call_err("bomb", &[i(1_500_000), i(i32::MAX)]);
        let (k, fuel) = match &e {
            Error::Trap(t) => (t.guest_kind, t.fuel_used),
            other => panic!("expected a trap, got {other}"),
        };
        assert!(matches!(k, Some(TrapKind::OutOfMemory) | Some(TrapKind::Panic)), "{e}");
        assert!(p.rt.is_poisoned());
        assert!(matches!(p.rt.call_export("level", &[i(1)]), Err(Error::Poisoned)));
        kinds.push((k, fuel));
    }
    assert_eq!(kinds[0], kinds[1], "trap kind and fuel must be deterministic");
}

const RX: &str = r#"
import { isMatch, find, replaceAll } from "rust:regex";
import { repeat } from "std/string";

// 1 match, 0 no match, -1 Err
@host export function m(p: string): i32 {
  const r = isMatch(p, "abc");
  switch (r.kind) {
    case "ok":
      return r.value ? 1 : 0;
    case "err":
      return -1;
  }
}

@host export function errLen(p: string): i32 {
  const r = isMatch(p, "abc");
  switch (r.kind) {
    case "ok":
      return -2;
    case "err":
      return r.error.startsWith("invalid regex") ? r.error.byteLength : -3;
  }
}

@host export function evil(n: i32): i32 {
  const hay = repeat("a", n);
  let hits: i32 = 0;
  for (const p of ["(a*)*b", "(a|aa)*c", "(?:a+)+$x", "^(a|a?)+$y", "(.*a){12}z"]) {
    const r = find(p, hay);
    switch (r.kind) {
      case "ok":
        if (r.value !== null) { hits = hits + 1; }
      case "err":
        hits = hits + 100;
    }
  }
  return hits;
}

@host export function nested(d: i32): i32 {
  const p = repeat("(", d) + "a" + repeat(")", d);
  return m(p);
}

@host export function nestedNc(d: i32): i32 {
  const p = repeat("(?:", d) + "a" + repeat(")", d);
  return m(p);
}

@host export function bigOut(n: i32): i32 {
  const r = replaceAll(".", repeat("a", n), "xxxxxxxx");
  switch (r.kind) {
    case "ok":
      return r.value.byteLength;
    case "err":
      return -1;
  }
}
"#;

/// Catastrophic-backtracking shapes stay linear: 10x the haystack costs about 10x the fuel.
#[test]
fn probe_bridge_regex_redos_is_linear() {
    let mut p = load(&src("", RX));
    assert_eq!(as_i32(&p.call("evil", &[i(1000)])), 0);
    let f1 = p.rt.last_fuel_used();
    assert_eq!(as_i32(&p.call("evil", &[i(10_000)])), 0);
    let f10 = p.rt.last_fuel_used();
    assert_eq!(as_i32(&p.call("evil", &[i(100_000)])), 0);
    let f100 = p.rt.last_fuel_used();
    eprintln!("evil fuel: 1k={f1} 10k={f10} 100k={f100}");
    assert!(f100 < f10 * 15, "superlinear: 10k={f10} 100k={f100}");
    p.finish();
}

/// Size and repetition bombs that regex-syntax rejects before compiling are an `Err`.
#[test]
fn probe_bridge_regex_parse_time_bombs_are_errors() {
    for pat in [
        "a{4294967295}",
        "a{99999999999999}",
        "(?:a{1000}){1000}x{1000}{1000}",
    ] {
        let mut p = load(&src("", RX));
        let v = p.rt.call_export("m", &[Value::Str(pat.to_string())]).unwrap_or_else(|e| panic!("pattern `{pat}` trapped: {e}"));
        assert_eq!(as_i32(&v), -1, "pattern `{pat}`");
    }
}

/// F1 (high): a pattern whose compiled program exceeds the size limit (1 MiB) must be an `Err`
/// ("Compiled regex exceeds size limit"), as it is natively. On the bridge it traps: the regex
/// builder's memory is freed in an order that breaks the runtime's `SmallPool`/dlmalloc heap
/// (`dl_free` of an emptied slab panics in dlmalloc's `validate_size`; a debug build reads
/// freed-memory poison `0xdddddde9` as a free-list link). Plain `\w{100}` is enough.
/// One fresh instance per pattern.
#[test]
fn r_bridge_regex_size_limit_corrupts_the_runtime_heap() {
    let mut bad = Vec::new();
    for pat in [
        "\\w{100}",
        "\\w{1000}",
        "[\\p{L}\\p{N}]{200}",
        "\\pL{300}",
        "a{1000}{1000}",
        "(?:a{1000}){1000}",
        "(?:(?:(?:a{100}){100}){100}){100}",
    ] {
        let mut p = load(&src("", RX));
        match p.rt.call_export("m", &[Value::Str(pat.to_string())]) {
            Ok(v) if as_i32(&v) == -1 => {}
            Ok(v) => bad.push(format!("`{pat}`: {}", as_i32(&v))),
            Err(e) => bad.push(format!("`{pat}`: {e}")),
        }
    }
    assert!(bad.is_empty(), "size-limit patterns that did not give an Err:\n{}", bad.join("\n"));
}

/// Nesting must compile up to the limit (64) and be an `Err` beyond it. From about 700 nested
/// groups the call traps with an engine `MemoryOutOfBounds` instead (no guest trap kind). Not the
/// shadow stack: the same blob with every Rust block padded by 4 bytes (which keeps them out of
/// `SmallPool` class 8) returns the `Err` at 1000 and 2000. It is F1: a corrupted dlmalloc header
/// becomes a wild pointer.
#[test]
fn r_bridge_regex_deep_nesting_traps_out_of_bounds() {
    let mut p = load(&src("", RX));
    let mut trapped = Vec::new();
    for d in [8, 16, 32, 48, 63, 64, 65, 200, 1000, 2000] {
        for f in ["nested", "nestedNc"] {
            match p.rt.call_export(f, &[i(d)]) {
                Ok(v) => {
                    let r = as_i32(&v);
                    if d <= 63 {
                        assert_eq!(r, 1, "{f}({d}) should match");
                    } else if d > 64 {
                        assert_eq!(r, -1, "{f}({d}) should hit the nest limit");
                    }
                }
                Err(e) => {
                    trapped.push(format!("{f}({d}): {e}"));
                    p = load(&src("", RX));
                }
            }
        }
    }
    assert!(trapped.is_empty(), "traps instead of a result:\n{}", trapped.join("\n"));
}

/// Error messages are cut at 1024 bytes on a char boundary: the shim never sees invalid
/// UTF-8 (it would replace the message by "invalid UTF-8 from a linked crate").
#[test]
fn probe_bridge_long_error_message_is_cut_on_a_char_boundary() {
    let mut p = load(&src("", RX));
    for k in 0..4 {
        let pat = format!("{}{}(", "x".repeat(k), "é".repeat(700));
        let n = as_i32(&p.call("errLen", &[Value::Str(pat)]));
        assert!(n > 0 && n <= 1024, "message length {n}");
    }
    p.finish();
}

/// A result bigger than the heap is an out-of-memory trap (kind 7 or a panic, kind 10),
/// deterministic, and the instance is poisoned (no later call sees half-built state).
#[test]
fn probe_bridge_huge_regex_output_traps_and_poisons() {
    let mut p = load_lim(&src("", RX), Limits { max_memory_pages: 96, ..lim() }); // 6 MiB
    assert_eq!(as_i32(&p.call("bigOut", &[i(1000)])), 8000);
    let e = p.call_err("bigOut", &[i(700_000)]);
    match &e {
        Error::Trap(t) => assert!(
            matches!(t.guest_kind, Some(TrapKind::OutOfMemory) | Some(TrapKind::Panic)),
            "unexpected trap {e}"
        ),
        other => panic!("expected a trap, got {other}"),
    }
    assert!(matches!(p.rt.call_export("bigOut", &[i(10)]), Err(Error::Poisoned)));
}

const JSON: &str = r#"
import { pretty, get, validate } from "rust:json";
import { repeat } from "std/string";

// bit 0: validate ok, bit 1: pretty ok, bit 2: get("") ok
@host export function deep(d: i32): i32 {
  const t = repeat("[", d) + repeat("]", d);
  let r: i32 = 0;
  if (validate(t) === null) { r = r + 1; }
  const p = pretty(t);
  switch (p.kind) {
    case "ok":
      r = r + 2;
    case "err":
      r = r + 0;
  }
  const g = get(t, "");
  switch (g.kind) {
    case "ok":
      r = r + 4;
    case "err":
      r = r + 0;
  }
  return r;
}

@host export function deepObj(d: i32): i32 {
  const t = repeat("{\"a\":", d) + "1" + repeat("}", d);
  let r: i32 = 0;
  if (validate(t) === null) { r = r + 1; }
  const p = pretty(t);
  switch (p.kind) {
    case "ok":
      r = r + 2;
    case "err":
      r = r + 0;
  }
  return r;
}

"#;

/// serde_json's recursion limit is 128: anything deeper is an `Err`, never a trap.
#[test]
fn probe_bridge_json_hostile_depth_is_an_err() {
    let mut p = load(&src("", JSON));
    for d in [129, 200, 1000, 100_000] {
        let v = p.rt.call_export("deep", &[i(d)]).unwrap_or_else(|e| panic!("deep({d}) trapped: {e}"));
        assert_eq!(as_i32(&v), 0, "depth {d}");
        let v = p.rt.call_export("deepObj", &[i(d)]).unwrap_or_else(|e| panic!("deepObj({d}) trapped: {e}"));
        assert_eq!(as_i32(&v), 0, "object depth {d}");
    }
    p.finish();
}

/// Valid JSON up to serde_json's own limit (127 levels; 128 is "recursion limit exceeded") works
/// on the default engine limits (512 Wasm frames, 64 KiB shadow stack).
#[test]
fn probe_bridge_json_valid_nesting_up_to_the_limit() {
    let mut p = load(&src("", JSON));
    let mut bad = Vec::new();
    for d in [16, 32, 64, 100, 127] {
        for f in ["deep", "deepObj"] {
            match p.rt.call_export(f, &[i(d)]) {
                Ok(v) => {
                    let want = if f == "deep" { 7 } else { 3 };
                    if as_i32(&v) != want {
                        bad.push(format!("{f}({d}) = {} (want {want})", as_i32(&v)));
                    }
                }
                Err(e) => {
                    bad.push(format!("{f}({d}) trapped: {e}"));
                    p = load(&src("", JSON));
                }
            }
        }
    }
    assert!(bad.is_empty(), "valid nested JSON rejected:\n{}", bad.join("\n"));
}

/// Runs `body` as the body of `main(log)` with `rust:json` imported and returns the log.
fn json_log(body: &str) -> Vec<String> {
    let s = format!(
        "import {{ Log }} from \"host:log\";\nimport {{ pretty, get }} from \"rust:json\";\n\
         function ptr(log: Log, doc: string, p: string): void {{\n  const g = get(doc, p);\n  switch (g.kind) {{\n    case \"ok\":\n      log.write(2, g.value ?? \"<none>\");\n    case \"err\":\n      log.write(2, \"<err>\");\n  }}\n}}\n\
         function pp(log: Log, t: string): void {{\n  const p = pretty(t);\n  switch (p.kind) {{\n    case \"ok\":\n      log.write(2, p.value);\n    case \"err\":\n      log.write(2, p.error.startsWith(\"invalid JSON\") ? \"<err>\" : \"<other>\");\n  }}\n}}\n\
         export function main(log: Log): void {{\n{body}\n}}\n"
    );
    let mut p = load(&s);
    let l = p.log();
    p.finish();
    l
}

/// RFC 6901 edge cases.
#[test]
fn probe_bridge_json_pointer_edge_cases() {
    let doc = r#"{\"a/b\":1,\"m~n\":2,\"\":3,\"arr\":[10,20],\"u\":{\"\u{17c}\":4},\"n\":-0.0,\"big\":1e308}"#;
    let cases: &[(&str, &str)] = &[
        ("/a~1b", "1"),
        ("/m~0n", "2"),
        ("/", "3"),
        ("/arr/1", "20"),
        ("/arr/01", "<none>"),
        ("/arr/-", "<none>"),
        ("/arr/2", "<none>"),
        ("/arr/18446744073709551616", "<none>"),
        ("/arr/-1", "<none>"),
        ("arr", "<none>"),
        ("/u/\u{17c}", "4"),
        ("/n", "-0.0"),
        ("/big", "1e+308"),
        ("/a~2b", "<none>"),
        ("/a/b", "<none>"),
        ("", "{\"\":3,\"a/b\":1,\"arr\":[10,20],\"big\":1e+308,\"m~n\":2,\"n\":-0.0,\"u\":{\"\u{17c}\":4}}"),
    ];
    let body: String = cases.iter().map(|(q, _)| format!("  ptr(log, \"{doc}\", \"{q}\");\n")).collect();
    let got = json_log(&body);
    let want: Vec<String> = cases.iter().map(|(_, w)| w.replace("\\u{17c}", "\u{17c}")).collect();
    assert_eq!(got, want);
}

#[test]
fn probe_bridge_json_hostile_values() {
    let cases: &[(&str, &str)] = &[
        ("1e999", "<err>"),
        ("NaN", "<err>"),
        ("\\\"\\\\ud800\\\"", "<err>"),
        ("{\\\"a\\\":1,\\\"a\\\":2}", "{\\x0a  \"a\": 2\\x0a}"),
        ("123456789012345678901234567890", "1.2345678901234568e+29"),
        ("[1] x", "<err>"),
        ("", "<err>"),
    ];
    let body: String = cases.iter().map(|(t, _)| format!("  pp(log, \"{t}\");\n")).collect();
    let got = json_log(&body);
    let want: Vec<String> = cases.iter().map(|(_, w)| (*w).to_string()).collect();
    assert_eq!(got, want);
}

// ---------------------------------------------------------------- 5. determinism

#[test]
fn probe_bridge_same_inputs_same_outputs_and_fuel_across_instances() {
    let body = r#"
import { replaceAll } from "rust:regex";
import { zlibCompress } from "rust:miniz";
import { pretty } from "rust:json";

@host export function run(n: i32): i32 {
  let h: i32 = 0;
  const r = replaceAll("(\\w+)@(\\w+)", "a@b c@d \u{17c}@\u{144}", "$2:$1");
  switch (r.kind) {
    case "ok":
      h = h + r.value.byteLength;
    case "err":
      h = h - 1;
  }
  const data: u8[] = [];
  for (const k of range(0, n)) {
    data.push(((k * 7) % 251) as u8);
  }
  const z = zlibCompress(data, 6);
  for (const b of z) {
    h = (h *% 31) +% (b as i32);
  }
  const p = pretty("{\"z\":1,\"a\":[1.5,2e10,-0.0]}");
  switch (p.kind) {
    case "ok":
      h = h + p.value.byteLength;
    case "err":
      h = h - 1;
  }
  return h;
}
"#;
    let wasm = compile(&src("", body));
    assert_eq!(wasm, compile(&src("", body)), "compile is not deterministic");
    let mut seen = Vec::new();
    for _ in 0..3 {
        let mut p = Prog::from_wasm_limits(wasm.clone(), lim());
        let mut row = Vec::new();
        for n in [10, 1000, 10] {
            let v = as_i32(&p.call("run", &[i(n)]));
            row.push((v, p.rt.last_fuel_used()));
        }
        // the same call later in the same instance: same result (fuel may differ: it follows the heap's history)
        assert_eq!(row[0].0, row[2].0, "same instance, same call, different result: {row:?}");
        seen.push(row);
        p.finish();
    }
    assert!(seen.windows(2).all(|w| w[0] == w[1]), "instances differ: {seen:?}");
}

// ---------------------------------------------------------------- 4. sandbox / runtime selection

/// The linked-debug runtime (stale-object trap 65, freed-memory poisoning) is how the other
/// suites catch use-after-free between the program and the runtime. A `rust:` program cannot
/// be built with it at all, so the allocator mixing of slice 1 has no debug-runtime coverage.
#[test]
fn r_bridge_rust_programs_cannot_run_on_the_debug_runtime() {
    let s = src("", CHURN);
    let r = oxiscript_lower::compile_source(
        &s,
        &common::interfaces(),
        &oxiscript_lower::Options {
            target: common::test_target(),
            runtime: oxiscript_wasm::RuntimeMode::Linked,
            debug_runtime: true,
            rust: oxiscript_check::RustPolicy::allow(["regex", "miniz", "json"]),
            ..oxiscript_lower::Options::default()
        },
    );
    let w = r.unwrap_or_else(|e| panic!("a rust: program does not compile with the debug runtime:\n{e}"));
    let mut p = Prog::from_wasm_limits(w, lim());
    assert_eq!(as_i32(&p.call("churn", &[i(3)])), 27);
    p.finish();
}

/// `OXI_RUNTIME=stub` is a documented override of the lower suites; `rust:` programs need the
/// linked runtime and must say so with the config code, not panic in the compiler.
#[test]
fn probe_bridge_stub_runtime_gives_a_config_error() {
    let s = src("", CHURN);
    let r = oxiscript_lower::compile_source(
        &s,
        &common::interfaces(),
        &oxiscript_lower::Options {
            target: common::test_target(),
            runtime: oxiscript_wasm::RuntimeMode::Stub,
            rust: oxiscript_check::RustPolicy::allow(["regex", "miniz", "json"]),
            ..oxiscript_lower::Options::default()
        },
    );
    let e = r.expect_err("stub runtime cannot link rust:");
    assert!(e.to_string().contains("OXS-E0604"), "{e}");
    let _ = compile_with_mode; // keep the helper import used in every cfg
}

/// The IR verifier is the gate between lowering and codegen. Slice 1 lets *any* `oxi:rt`
/// import through (any runtime export: `oxi_free_bytes`, `oxi_release`, ...), not only the
/// `oxb_*` bridge exports it needs. Defence in depth: only `oxb_*` should pass.
#[test]
fn r_bridge_ir_verifier_accepts_any_oxi_rt_import() {
    let text = "oxiir 1\nmodule \"x\"\nimport @f = \"oxi:rt\" \"oxi_free_bytes\" (i32, i32) -> void\n";
    let m = oxiscript_ir::parse_module(text).expect("parse");
    let errs = oxiscript_ir::verify(&m);
    assert!(!errs.is_empty(), "an `oxi:rt` import of `oxi_free_bytes` passes the IR verifier");
}




/// F1 without any `rust:` import: the plain linked runtime. Small arrays (an 8-byte data block
/// each, `SmallPool` class 8) next to growing larger arrays: the slab's last class-8 block
/// overlaps the dlmalloc header of the next chunk (`oxiscript-rc/tests/bad_actor_8n.rs` has the
/// three-call reduction), so a later free panics inside dlmalloc (trap kind 10).
#[test]
fn r_bridge_plain_runtime_small_arrays_corrupt_the_heap() {
    let body = r#"
@host export function stress(n: i32, every: i32, bigLen: i32): i32 {
  const keep: u8[][] = [];
  let total: i32 = 0;
  for (const k of range(0, n)) {
    const small: u8[] = [];
    small.push((k % 200) as u8);
    keep.push(small);
    if (k % every === 0) {
      const big: u8[] = [];
      for (const j of range(0, bigLen)) {
        big.push((j % 200) as u8);
      }
      total = total + big.length;
    }
  }
  return total + keep.length;
}
"#;
    let w = compile(&src("", body));
    assert!(!w.windows(4).any(|x| x == b"oxb_"), "must be the plain runtime");
    let mut bad = Vec::new();
    for (n, every, big) in [(3000, 1, 40), (5000, 37, 300), (20000, 509, 600)] {
        let mut p = Prog::from_wasm_limits(w.clone(), lim());
        match p.rt.call_export("stress", &[i(n), i(every), i(big)]) {
            Ok(v) if as_i32(&v) == n + (n + every - 1) / every * big => {}
            other => bad.push(format!("stress({n}, {every}, {big}) = {other:?}")),
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
