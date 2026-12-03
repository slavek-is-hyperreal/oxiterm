#![allow(clippy::pedantic, clippy::nursery, dead_code)]
//! 8.S5 round R2, BA-4: `x === y` with `x` narrowed to `null` and `y` of a plain type is constant `false`
//! (`!==`: `true`); `y` is still evaluated exactly once, left to right.
mod common;
use common::*;

#[test]
fn ba4_null_narrowed_equals_plain() {
    let src = r#"
import { Log } from "host:log";
enum Color { Red, Green }
class Node { v: i32 = 0; }
struct S { f: string | null; }
function tag(log: Log, t: string, n: i32): i32 { log.write(2, t); return n; }
function mk(log: Log): Node { log.write(2, "mk"); return new Node(); }
function nums(log: Log, x: i32 | null): string {
  if (x === null) {
    return `${x === tag(log, "n", 3)} ${tag(log, "m", 4) !== x} ${x !== tag(log, "k", 0)}`;
  }
  return "nonnull";
}
function strs(x: string | null, y: string): string {
  if (x === null) {
    return `${x === y} ${y === x} ${x !== y}`;
  }
  return "nonnull";
}
function others(log: Log, c: Color | null, b: bool | null, n: Node | null, f: f64 | null): string {
  let r = "";
  if (c === null) { r += `${c === Color.Red} ${c !== Color.Green} `; }
  if (b === null) { r += `${b === true} ${b !== false} `; }
  if (n === null) { r += `${n === mk(log)} ${n !== mk(log)} `; }
  if (f === null) { r += `${f === 0.0} ${f !== 1.5}`; }
  return r;
}
function nested(x: i32 | null, y: i32 | null): string {
  if (x === null) {
    if (y !== null) {
      return `${x === y} ${y === x}`;
    }
    return `${x === y}`;
  }
  return "nonnull";
}
export function main(log: Log): void {
  log.write(2, nums(log, null));
  log.write(2, strs(null, "a"));
  log.write(2, others(log, null, null, null, null));
  log.write(2, nested(null, 5));
  log.write(2, nested(null, null));
}
"#;
    run_log(
        src,
        &[
            "n",
            "m",
            "k",
            "false true true",
            "false false true",
            "mk",
            "mk",
            "false true false true false true false true",
            "false false",
            "true",
        ],
    );
}
