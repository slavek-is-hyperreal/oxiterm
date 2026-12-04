#![allow(clippy::pedantic, clippy::nursery, dead_code)]
//! 8.S5 round R2, BA-5: an exhaustive `switch` over `enum | null` / `bool | null` without `default` lowers and runs.
mod common;
use common::*;

#[test]
fn exhaustive_nullable_enum_and_bool_switch_runs() {
    let src = r#"
import { Log } from "host:log";
enum Color { Red, Green, Blue }
function name(c: Color | null): string {
  switch (c) {
    case Color.Red: return "red";
    case Color.Green: return "green";
    case Color.Blue: return "blue";
    case null: return "none";
  }
}
function flag(b: bool | null): i32 {
  switch (b) {
    case true: return 1;
    case false: return 2;
    case null: return 3;
  }
}
function grouped(c: Color | null): string {
  let r = "";
  switch (c) {
    case null:
    case Color.Red:
      r = "a";
    case Color.Green:
    case Color.Blue:
      r = "b";
  }
  return r;
}
export function main(log: Log): void {
  log.write(2, `${name(Color.Red)} ${name(Color.Green)} ${name(Color.Blue)} ${name(null)}`);
  log.write(2, `${flag(true)} ${flag(false)} ${flag(null)}`);
  log.write(2, `${grouped(null)} ${grouped(Color.Red)} ${grouped(Color.Green)} ${grouped(Color.Blue)}`);
}
"#;
    run_log(src, &["red green blue none", "1 2 3", "a a b b"]);
}
