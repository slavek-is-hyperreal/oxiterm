#![allow(clippy::pedantic, clippy::nursery)]
//! BAD ACTOR round 2, stage 8.N slice 1: `docs/stages/8.N/bad-actor-slice1-r2.md`.
//!
//! `probe_bridge2_*` = an attack that held (passes). `r_bridge2_*` = a finding (fails until fixed).
//! Heavy: run with `--release`.
mod common;
use common::Prog;
use oxiscript_runtime::{Error, Limits, Value};

fn lim() -> Limits {
    Limits { fuel_per_call: 4_000_000_000, ..Default::default() }
}

fn build(src: &str, debug: bool) -> Result<Vec<u8>, String> {
    oxiscript_lower::compile_source(
        src,
        &common::interfaces(),
        &oxiscript_lower::Options {
            target: common::test_target(),
            runtime: oxiscript_wasm::RuntimeMode::Linked,
            debug_runtime: debug,
            rust: oxiscript_check::RustPolicy::allow(["regex", "miniz", "json"]),
            ..oxiscript_lower::Options::default()
        },
    )
    .map_err(|e| e.to_string())
}

fn load(src: &str, debug: bool) -> Prog {
    let w = build(src, debug).unwrap_or_else(|e| panic!("compile (debug={debug}) failed:\n{e}\n--- source ---\n{src}"));
    Prog::from_wasm_limits(w, lim())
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

fn src(body: &str) -> String {
    format!("{HDR}{body}")
}

fn outcome(r: Result<Vec<Value>, Error>) -> String {
    match r {
        Ok(v) => format!("ok {}", as_i32(&v)),
        Err(e) => format!("trap {:?}: {e}", common::trap_kind(&e)),
    }
}

// ---------------------------------------------------------------- probes

const UTF8: &str = r#"
import { isMatch } from "rust:regex";
import { validate } from "rust:json";

@host export function cut(k: i32): i32 {
  const s = "\u{17c}x".slice(0, k);
  const r = isMatch("x", s);
  switch (r.kind) {
    case "ok":
      return r.value ? 1 : 0;
    case "err":
      return 2;
  }
}

@host export function blen(k: i32): i32 {
  return "\u{17c}x".slice(0, k).byteLength;
}
"#;

/// Known-attacks 2.11: a string cut inside a code point never reaches Rust's `from_utf8`
/// (which would panic): `slice` itself traps with `bad_utf8`; whole code points pass.
#[test]
fn probe_bridge2_mid_codepoint_slice_traps_before_the_bridge() {
    let mut p = load(&src(UTF8), false);
    assert_eq!(outcome(p.rt.call_export("cut", &[i(0)])), "ok 0");
    assert_eq!(outcome(p.rt.call_export("cut", &[i(2)])), "ok 0");
    assert_eq!(outcome(p.rt.call_export("cut", &[i(3)])), "ok 1");
    let e = p.rt.call_export("blen", &[i(1)]).expect_err("mid-code-point slice");
    assert_eq!(common::trap_kind(&e), Some(oxiscript_abi::trap::TrapKind::BadUtf8), "{e}");
}

const HIJACK: &str = r#"
let hits: i32 = 0;

@host @export_name("__oxi_set_trap") export function hijack(k: i32): void {
  hits = hits + 1;
}

@host export function count(): i32 {
  return hits;
}

@host export function oob(n: i32): i32 {
  const a: i32[] = [1, 2, 3];
  return a[n];
}
"#;

/// Sandbox: the linker wires the runtime's only import (`oxi_set_trap`) to the program export
/// `__oxi_set_trap`. A user `@export_name("__oxi_set_trap")` would hijack every runtime trap path;
/// the name is reserved (`OXS-E0702`).
#[test]
fn probe_bridge2_set_trap_export_name_is_reserved() {
    let e = build(&src(HIJACK), false).expect_err("a user export named __oxi_set_trap must be refused");
    assert!(e.contains("reserved"), "{e}");
    assert!(build(&src(HIJACK), true).is_err(), "debug runtime path");
}

const NEST: &str = r#"
import { isMatch } from "rust:regex";
import { validate, pretty } from "rust:json";
import { repeat } from "std/string";

@host export function rx(d: i32): i32 {
  const pat = repeat("(", d) + "a" + repeat(")", d);
  const r = isMatch(pat, "a");
  switch (r.kind) {
    case "ok":
      return r.value ? 1 : 0;
    case "err":
      return 2;
  }
}

@host export function js(d: i32): i32 {
  const t = repeat("[", d) + "1" + repeat("]", d);
  const p = pretty(t);
  switch (p.kind) {
    case "ok":
      return 1;
    case "err":
      return 2;
  }
}

@host export function jo(d: i32): i32 {
  const t = repeat("{\"a\":", d) + "1" + repeat("}", d);
  const p = pretty(t);
  switch (p.kind) {
    case "ok":
      return 1;
    case "err":
      return 2;
  }
}
"#;

/// Known-attacks 2.12 / 4.4 with the 128 KiB bridge stack (F3) on both blobs (F2): regex nest
/// limit 64 and serde_json's 128 levels behave identically on the release and the debug blob
/// (valid depth -> Ok, one more -> Err, never a stack trap).
#[test]
fn probe_bridge2_nesting_limits_equal_on_both_blobs() {
    let want: &[(&str, i32, i32)] = &[
        ("rx", 32, 1), ("rx", 63, 1), ("rx", 64, 1), ("rx", 65, 2),
        ("js", 100, 1), ("js", 127, 1), ("js", 128, 2),
        ("jo", 100, 1), ("jo", 127, 1), ("jo", 128, 2),
    ];
    let mut bad = Vec::new();
    for debug in [false, true] {
        for &(f, d, w) in want {
            let mut p = load(&src(NEST), debug);
            let got = outcome(p.rt.call_export(f, &[i(d)]));
            if got != format!("ok {w}") {
                bad.push(format!("debug={debug} {f}({d}) = {got}, want ok {w}"));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

const CHURN_RX: &str = r#"
import { find } from "rust:regex";
import { repeat } from "std/string";

@host export function churn(n: i32): i32 {
  let ok: i32 = 0;
  const hay = repeat("ab", 2000) + "xyz";
  for (const k of range(0, n)) {
    const f = find("(?-u)x[a-z]z", hay);
    switch (f.kind) {
      case "ok":
        if ((f.value ?? "") === "xyz") { ok = ok + 1; }
      case "err":
        ok = ok - 1000;
    }
  }
  return ok;
}
"#;

const CHURN_Z: &str = r#"
import { zlibCompress, zlibDecompress } from "rust:miniz";

@host export function churn(n: i32): i32 {
  let ok: i32 = 0;
  const data: u8[] = [];
  for (const k of range(0, 5000)) {
    data.push((k % 13) as u8);
  }
  for (const k of range(0, n)) {
    const z = zlibCompress(data, 6);
    const back = zlibDecompress(z, 100000);
    switch (back.kind) {
      case "ok":
        if (back.value.length === 5000) { ok = ok + 1; }
      case "err":
        ok = ok - 1000;
    }
  }
  return ok;
}
"#;

const CHURN_J: &str = r#"
import { pretty } from "rust:json";

@host export function churn(n: i32): i32 {
  let ok: i32 = 0;
  for (const k of range(0, n)) {
    const p = pretty("{\"b\":[1,2,{\"c\":null}],\"a\":\"x\"}");
    switch (p.kind) {
      case "ok":
        ok = ok + 1;
      case "err":
        ok = ok - 1000;
    }
  }
  return ok;
}
"#;

/// F2: per crate, the heap stops growing after the first round on both blobs.
#[test]
fn probe_bridge2_heap_plateaus_per_crate_on_both_blobs() {
    for (name, body) in [("rx", CHURN_RX), ("z", CHURN_Z), ("j", CHURN_J)] {
        for debug in [false, true] {
            let mut p = load(&src(body), debug);
            let mut pages = Vec::new();
            for _ in 0..8 {
                let v = p.rt.call_export("churn", &[i(200)]);
                assert!(matches!(&v, Ok(x) if as_i32(x) == 200), "{name} debug={debug}: {v:?}");
                pages.push(p.rt.memory_pages());
            }
            assert!(pages[2..].iter().all(|x| *x == pages[2]), "{name} debug={debug}: pages {pages:?}");
        }
    }
}

const CHURN_ALL: &str = r#"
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

/// F2: `probe_bridge_no_heap_growth_over_many_calls` fails under `OXI_RUNTIME=linked-debug`
/// (19 -> 21 pages) only because its baseline is taken after `churn(20)`: the debug runtime's
/// 64-block quarantine needs one full round to fill. From the first 200-call round on, the
/// debug blob's heap is flat for 25 rounds (5000 round trips of every result shape).
#[test]
fn probe_bridge2_debug_blob_heap_is_flat_after_warm_up() {
    let mut p = load(&src(CHURN_ALL), true);
    let mut pages = Vec::new();
    for _ in 0..25 {
        let v = p.rt.call_export("churn", &[i(200)]);
        assert!(matches!(&v, Ok(x) if as_i32(x) == 1800), "{v:?}");
        pages.push(p.rt.memory_pages());
    }
    assert!(pages.iter().all(|x| *x == pages[0]), "debug blob pages {pages:?}");
    p.finish();
}

const DRAIN: &str = r#"
import { replaceAll, find } from "rust:regex";
import { zlibCompress, zlibDecompress } from "rust:miniz";
import { repeat } from "std/string";

class Box {
  s: string;
  b: u8[];
  constructor(s: string, b: u8[]) {
    this.s = s;
    this.b = b;
  }
}

function mk(n: i32): Box {
  const b: u8[] = [];
  for (const k of range(0, n)) {
    b.push((k % 7) as u8);
  }
  return new Box(repeat("ab", n) + "xyz", b);
}

function junk(m: i32): string[] {
  const j: string[] = [];
  for (const k of range(0, m)) {
    j.push(repeat("q", 40) + k.toString());
  }
  return j;
}

@host export function rx(n: i32, m: i32): i32 {
  let j = junk(m);
  j = [];
  const r = replaceAll("(?-u)b", mk(n).s, "BB");
  switch (r.kind) {
    case "ok":
      if (r.value.byteLength === 3 * n + 3 && r.value.endsWith("BBxyz") && r.value.startsWith("aBBaBB")) {
        return 1;
      }
      return 0;
    case "err":
      return 2;
  }
}

@host export function z(n: i32, m: i32): i32 {
  let j = junk(m);
  j = [];
  const c = zlibCompress(mk(n).b, 6);
  let j2 = junk(m);
  j2 = [];
  const d = zlibDecompress(c, 1000000);
  switch (d.kind) {
    case "ok":
      const want = mk(n).b;
      if (d.value.length !== want.length) {
        return 0;
      }
      for (const k of range(0, want.length)) {
        if (d.value[k] !== want[k]) {
          return 0;
        }
      }
      return 1;
    case "err":
      return 2;
  }
}
"#;

/// Known-attacks 2.5: `oxi_alloc_bytes` (Rust's allocator) drains the runtime's deferred-release
/// queue. With 3k..100k dead strings queued right before the call and the argument reachable only
/// through a temporary class instance, Rust's borrowed `(ptr, len)` must stay valid for the whole
/// call (release blob and debug blob with poisoning + quarantine).
#[test]
fn probe_bridge2_drain_during_rust_allocation_keeps_arguments_alive() {
    let mut bad = Vec::new();
    for debug in [false, true] {
        let mut p = load(&src(DRAIN), debug);
        for (n, m) in [(10, 3000), (1000, 3000), (5000, 20000), (40, 100000)] {
            for f in ["rx", "z"] {
                let o = outcome(p.rt.call_export(f, &[i(n), i(m)]));
                if o != "ok 1" {
                    bad.push(format!("debug={debug} {f}({n},{m}) = {o}"));
                    p = load(&src(DRAIN), debug);
                }
            }
        }
        p.finish();
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

const GINIT: &str = r#"
import { isMatch, find } from "rust:regex";
import { pretty } from "rust:json";

const G1 = isMatch("(?-u)^a+$", "aaa");
const G2 = find("(?-u)b+", "abbbc");
const G3 = pretty("[1,{\"b\":2}]");

function code(): i32 {
  let r: i32 = 0;
  const a = G1;
  const b = G2;
  const c = G3;
  switch (a.kind) {
    case "ok":
      if (a.value) { r = r + 1; }
    case "err":
      r = r + 100;
  }
  switch (b.kind) {
    case "ok":
      if ((b.value ?? "") === "bbb") { r = r + 2; }
    case "err":
      r = r + 100;
  }
  switch (c.kind) {
    case "ok":
      if (c.value === "[\n  1,\n  {\n    \"b\": 2\n  }\n]") { r = r + 4; }
    case "err":
      r = r + 100;
  }
  return r;
}

@host export function g(): i32 {
  return code();
}
"#;

/// The shims' placeholder bodies (`return 0;`) must never be what runs: a `rust:` call in a
/// module-level initialiser and at every `opt_level` gives the crate's answer, on both blobs.
#[test]
fn probe_bridge2_rust_calls_in_global_initialisers_every_opt_level() {
    let mut bad = Vec::new();
    for debug in [false, true] {
        for opt in [0u8, 1, 2, 3] {
            let r = oxiscript_lower::compile_source(
                &src(GINIT),
                &common::interfaces(),
                &oxiscript_lower::Options {
                    target: common::test_target(),
                    runtime: oxiscript_wasm::RuntimeMode::Linked,
                    debug_runtime: debug,
                    opt_level: opt,
                    rust: oxiscript_check::RustPolicy::allow(["regex", "miniz", "json"]),
            ..oxiscript_lower::Options::default()
                },
            );
            match r {
                Err(e) => bad.push(format!("debug={debug} opt={opt}: compile {e}")),
                Ok(w) => {
                    let mut p = Prog::from_wasm_limits(w, lim());
                    let o = outcome(p.rt.call_export("g", &[]));
                    if o != "ok 7" {
                        bad.push(format!("debug={debug} opt={opt}: g = {o}"));
                    }
                }
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

const FUEL: &str = r#"
import { isMatch } from "rust:regex";

@host export function w(): i32 {
  const r = isMatch("\\w{10}", "abc");
  switch (r.kind) {
    case "ok":
      return r.value ? 1 : 0;
    case "err":
      return 2;
  }
}

@host export function small(): i32 {
  const r = isMatch("(?-u)^a+$", "aaa");
  switch (r.kind) {
    case "ok":
      return r.value ? 1 : 0;
    case "err":
      return 2;
  }
}
"#;

/// Known-attacks 3.9: fuel running out inside Rust code (mid-allocation, mid-compile) poisons the
/// instance; `restart` rebuilds it and the next call is correct (no half-updated Rust heap survives).
#[test]
fn probe_bridge2_fuel_exhaustion_inside_rust_poisons_and_restart_recovers() {
    for debug in [false, true] {
        for fuel in [100_000u64, 3_000_000, 20_000_000] {
            let w = build(&src(FUEL), debug).unwrap();
            let env = common::env_with_limits(Limits { fuel_per_call: fuel, ..Default::default() });
            let mut rt = env.host.instantiate(&w, oxiscript_runtime::Grants::all()).expect("instantiate");
            let e = rt.call_export("w", &[]).expect_err("\\w{10} costs more than 20M fuel");
            assert!(e.to_string().contains("OutOfFuel"), "{e}");
            assert!(matches!(rt.call_export("small", &[]), Err(Error::Poisoned)));
            rt.restart().expect("restart");
            let o = outcome(rt.call_export("small", &[]));
            if fuel >= 3_000_000 {
                assert_eq!(o, "ok 1", "debug={debug} fuel={fuel}");
            } else {
                assert!(o.contains("OutOfFuel"), "debug={debug} fuel={fuel}: {o}");
            }
        }
    }
}

/// Known-attacks 3.10: a memory ceiling below the bridge blob's 8 initial pages is a clean
/// rejection; a ceiling the regex compile needs more than is a guest `out_of_memory` trap.
#[test]
fn probe_bridge2_small_memory_limits_are_clean_errors() {
    let w = build(&src(FUEL), false).unwrap();
    let env = common::env_with_limits(Limits { max_memory_pages: 4, fuel_per_call: 4_000_000_000, ..Default::default() });
    let e = env.host.instantiate(&w, oxiscript_runtime::Grants::all()).err().expect("4 pages < 8");
    assert!(e.to_string().contains("OXS-E0409"), "{e}");
    for pages in [8u32, 12, 32] {
        let env = common::env_with_limits(Limits { max_memory_pages: pages, fuel_per_call: 4_000_000_000, ..Default::default() });
        let mut rt = env.host.instantiate(&w, oxiscript_runtime::Grants::all()).expect("instantiate");
        let o = outcome(rt.call_export("w", &[]));
        assert!(o.contains("OutOfMemory"), "pages={pages}: {o}");
    }
}

/// IR text that imports `field` from `oxi:rt` with `sig` and calls it from an export.
fn rt_ir(field: &str, params: &str, ret: &str, args: &str, call_args: &str) -> String {
    format!(
        "oxiir 1\nmodule \"x\"\nimport @f = \"oxi:rt\" \"{field}\" ({params}) -> {ret}\nexport func @g({args}) -> i32 {{\ne:\n  %r: i32 = call @f({call_args})\n  ret %r\n}}\n"
    )
}

/// F4: hand-written IR importing from `oxi:rt` (the only way to name a runtime function
/// directly). Everything but the exact allow-listed signature is refused by the verifier and by
/// `compile`: runtime ABI names, the runtime's own `oxi_set_trap`, case and homoglyph variants,
/// test hooks, and allow-listed names with a different IR type of the same Wasm shape.
#[test]
fn probe_bridge2_ir_rt_import_tricks_are_refused() {
    let control = oxiscript_ir::parse_module(&rt_ir("oxb_take", "[u8]", "i32", "%b: [u8]", "%b")).unwrap();
    assert!(oxiscript_ir::verify(&control).is_empty());
    let opts = oxiscript_wasm::CompileOptions { runtime: oxiscript_wasm::RuntimeMode::Linked, rust_crates: vec!["regex".into(), "miniz".into(), "json".into()], ..Default::default() };
    oxiscript_wasm::compile(&control, &opts).expect("control compiles");
    let cases: Vec<(&str, String)> = vec![
        ("oxb_take as str", rt_ir("oxb_take", "str", "i32", "%b: str", "%b")),
        ("oxb_take as (i32,i32)", rt_ir("oxb_take", "i32, i32", "i32", "%a: i32, %b: i32", "%a, %b")),
        ("oxi_alloc_bytes", rt_ir("oxi_alloc_bytes", "i32", "i32", "%a: i32", "%a")),
        ("oxi_free_bytes", rt_ir("oxi_free_bytes", "i32, i32", "i32", "%a: i32, %b: i32", "%a, %b")),
        ("OXB_TAKE", rt_ir("OXB_TAKE", "[u8]", "i32", "%b: [u8]", "%b")),
        ("oxb_selftest_alloc", rt_ir("oxb_selftest_alloc", "i32", "i32", "%a: i32", "%a")),
        ("cyrillic o", rt_ir("\u{43e}xb_take", "[u8]", "i32", "%b: [u8]", "%b")),
        ("oxi_set_trap", rt_ir("oxi_set_trap", "i32", "i32", "%a: i32", "%a")),
        ("is_match over bytes", rt_ir("oxb_regex_is_match", "[u8], [u8]", "i32", "%a: [u8], %b: [u8]", "%a, %b")),
    ];
    for (name, text) in cases {
        let m = oxiscript_ir::parse_module(&text).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        assert!(!oxiscript_ir::verify(&m).is_empty(), "{name}: verifier accepted it");
        assert!(oxiscript_wasm::compile(&m, &opts).is_err(), "{name}: compile accepted it");
    }
}
