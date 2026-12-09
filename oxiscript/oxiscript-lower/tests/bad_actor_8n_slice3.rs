#![allow(clippy::pedantic, clippy::nursery)]
//! BAD ACTOR 8.N slice 3 (oxi-bindgen through the linked bridge): what an OxiScript program can do to
//! Rust objects and borrowed arguments from inside a callback. Report: docs/stages/8.N/bad-actor-slice3.md.

mod common;

use common::{interfaces, trap_kind, Prog};
use oxiscript_abi::target::Target;
use oxiscript_lower::{compile_source, Options};
use oxiscript_runtime::{Limits, Value};

fn compile(src: &str, debug_runtime: bool) -> Vec<u8> {
    compile_source(
        src,
        &interfaces(),
        &Options {
            target: Target::Device,
            runtime: oxiscript_wasm::RuntimeMode::Linked,
            debug_runtime,
            rust: oxiscript_check::RustPolicy::allow(["regex", "oxi_algo"]),
            ..Options::default()
        },
    )
    .unwrap_or_else(|e| panic!("compile failed:\n{e}\n--- src ---\n{src}"))
}

fn prog(src: &str, debug_runtime: bool) -> Prog {
    Prog::from_wasm_limits(
        compile(src, debug_runtime),
        Limits {
            fuel_per_call: 2_000_000_000,
            ..Default::default()
        },
    )
}

/// BA-8N3-01: `IntBag.forEach` holds `&self` (a pointer into the handle table) while it calls back into
/// OxiScript; the callback constructs enough new `IntBag`s to make the table's slot vector reallocate.
/// Before the fix the Rust loop then read `self.items` from the freed old vector (in the debug runtime the
/// freed block is poisoned, so the visit count and the values were garbage or the call trapped).
const GROWTH_SRC: &str = r#"
import { Log } from "host:log";
import { IntBag } from "rust:oxi_algo";
import { CompiledRegex } from "rust:regex";

export function main(log: Log): void {
}

@host export function grow_during_for_each(): i32 {
  const bag = new IntBag();
  bag.push(11);
  bag.push(22);
  bag.push(33);
  const extra: IntBag[] = [];
  let sum = 0;
  const visited = bag.forEach((v: i32): bool => {
    sum = sum + v;
    if (v === 11) {
      // grow the table, then refill freed blocks of every size with other data
      for (const i of range(0, 300)) {
        const b = new IntBag();
        for (const k of range(0, (i % 40) + 1)) {
          b.push(1094795585);
        }
        extra.push(b);
      }
    }
    return true;
  });
  for (const b of extra) {
    b.deinit();
  }
  bag.deinit();
  return visited * 1000 + sum;
}

@host export function regex_table_growth_in_visit(): i32 {
  const rr = CompiledRegex.compileNew("a+b");
  switch (rr.kind) {
    case "err":
      return -1;
    case "ok":
      const re = rr.value;
      const others: CompiledRegex[] = [];
      const n = re.visitMatches("ab aab aaab aaaab aaaaab", (m: string, i: i32): bool => {
        if (i === 0) {
          // the table of CompiledRegex grows while `visitMatches` holds `&self` (its find iterator
          // keeps a reference to the regex in the slot); the new regexes reuse the freed blocks
          for (const k of range(0, 200)) {
            const o = CompiledRegex.compileNew(`x${k}[0-9]+y|z{2,5}`);
            switch (o.kind) {
              case "ok":
                others.push(o.value);
              case "err":
                return false;
            }
          }
        }
        return true;
      });
      for (const o of others) {
        o.deinit();
      }
      re.deinit();
      return n;
  }
}

@host export function grow_during_mutate_each(): i32 {
  const bag = new IntBag();
  bag.push(1);
  bag.push(2);
  const extra: IntBag[] = [];
  bag.mutateEach((v: i32): i32 => {
    for (const i of range(0, 300)) {
      const b = new IntBag();
      for (const k of range(0, (i % 40) + 1)) {
        b.push(1094795585);
      }
      extra.push(b);
    }
    return v * 10;
  });
  for (const b of extra) {
    b.deinit();
  }
  let sum = 0;
  bag.forEach((v: i32): bool => {
    sum = sum + v;
    return true;
  });
  bag.deinit();
  return sum;
}
"#;

#[test]
fn ba_8n3_01_handle_table_growth_inside_callback() {
    for debug in [false, true] {
        let mut p = prog(GROWTH_SRC, debug);
        let r = p.rt.call_export("grow_during_for_each", &[]);
        assert_eq!(
            r.as_deref().map_err(|e| format!("{e}")),
            Ok(&[Value::I32(3066)][..]),
            "debug={debug}: forEach must see 11, 22, 33 after the table grew"
        );
        let r3 = p.rt.call_export("regex_table_growth_in_visit", &[]);
        assert_eq!(
            r3.as_deref().map_err(|e| format!("{e}")),
            Ok(&[Value::I32(5)][..]),
            "debug={debug}: visitMatches must keep scanning with the regex it was called on"
        );
        let r2 = p.rt.call_export("grow_during_mutate_each", &[]);
        assert_eq!(
            r2.as_deref().map_err(|e| format!("{e}")),
            Ok(&[Value::I32(30)][..]),
            "debug={debug}: mutateEach must write through to the live object"
        );
        p.finish();
    }
}

/// A `&str` argument is a view of an OxiScript string that the Rust method keeps while it calls back.
/// The callback reassigns the only variable holding that string and allocates; the string must stay alive
/// until the Rust call returns (the caller's reference), or the regex would scan freed memory.
const STR_ACROSS_CALLBACK_SRC: &str = r#"
import { Log } from "host:log";
import { CompiledRegex } from "rust:regex";
import { repeat } from "std/string";

export function main(log: Log): void {
}

@host export function reassign_text_in_callback(): i32 {
  const rr = CompiledRegex.compileNew("ab");
  switch (rr.kind) {
    case "err":
      return -1;
    case "ok":
      const re = rr.value;
      let text = repeat("xxab", 64);
      let junk: string[] = [];
      const n = re.visitMatches(text, (m: string, i: i32): bool => {
        text = "";
        for (const k of range(0, 64)) {
          junk.push(repeat("zz", 32));
        }
        return m === "ab";
      });
      re.deinit();
      return n;
  }
}
"#;

#[test]
fn ba_8n3_str_argument_outlives_callback_reassignment() {
    for debug in [false, true] {
        let mut p = prog(STR_ACROSS_CALLBACK_SRC, debug);
        let r = p.rt.call_export("reassign_text_in_callback", &[]);
        match r {
            Ok(v) => assert_eq!(v, vec![Value::I32(64)], "debug={debug}: every match of the original text"),
            Err(e) => panic!("debug={debug}: trapped ({:?}): {e}", trap_kind(&e)),
        }
        p.finish();
    }
}
