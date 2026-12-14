#![allow(clippy::pedantic, clippy::needless_raw_string_hashes)]
//! Release BAD ACTOR round 0.0.8 (docs/stages/release-0.0.8/bad-actor-release.md): hostile `async`
//! programs on the playground engine (the site's playground and `oxi run` without timers). Every
//! one must end with a classified stop within the fuel budget and in bounded wall time.
use oxiscript_playground::run::run_json;
use serde_json::Value;
use std::time::{Duration, Instant};

const YIELD: &str = r#"
async function nop(): void {
}
async function pause(): void {
  await scope(async (s: Scope): void => {
    const t = s.spawn(nop());
    await t;
  });
}
"#;

fn run(body: &str, fuel: u64) -> (Value, Duration) {
    let src = format!("import {{ Log }} from \"host:log\";\n{YIELD}\n{body}");
    let t0 = Instant::now();
    let v: Value = serde_json::from_str(&run_json(&src, fuel)).unwrap();
    (v, t0.elapsed())
}

/// A `main` that yields forever: the scheduler drain must stop it with `OXS-E0420`, not spin.
#[test]
fn rel08_pg_endless_yield_loop_stops_with_out_of_fuel() {
    let (v, took) = run(
        r#"export async function main(log: Log): void {
  log.write(2, "start");
  let n: i64 = 0;
  while (true) {
    await pause();
    n = n + 1;
  }
}
"#,
        2_000_000,
    );
    assert!(v["stop"].is_object(), "{v}");
    assert_eq!(v["stop"]["code"], "OXS-E0420", "{v}");
    assert!(took < Duration::from_secs(20), "took {took:?}");
}

/// Tasks that spawn tasks without end (a fork bomb inside one scope): stopped by the task cap or by
/// fuel, classified, in bounded time.
#[test]
fn rel08_pg_spawn_bomb_is_stopped_and_classified() {
    let (v, took) = run(
        r#"async function bomb(n: i32): void {
  await scope(async (s: Scope): void => {
    const a = s.spawn(bomb(n + 1));
    const b = s.spawn(bomb(n + 1));
    await a;
    await b;
  });
}
export async function main(log: Log): void {
  await bomb(0);
}
"#,
        5_000_000,
    );
    assert!(v["stop"].is_object(), "the bomb must not finish normally: {v}");
    let code = v["stop"]["code"].as_str().unwrap_or("");
    assert!(code.starts_with("OXS-E"), "classified stop: {v}");
    assert!(took < Duration::from_secs(20), "took {took:?}");
}
