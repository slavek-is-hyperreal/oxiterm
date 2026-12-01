#![allow(clippy::doc_markdown)]
//! BAD ACTOR, stage 8.Lim (D-44): the run configuration shared by the playground and `oxi run`.
//!
//! Convention: `bad_actor_8lim_*` FAILS today (a finding). Report: `docs/stages/8.Lim/bad-actor-2026-12-01.md`.
use oxiscript_playground::run::{compile, run_wasm_cfg, RunConfig, DEFAULT_FUEL, PLAYGROUND_TARGET};

fn prog(attr: &str, body: &str) -> String {
    format!("import {{ Log }} from \"host:log\";\n\n{attr}\nexport function main(log: Log): void {{\n{body}\n}}\n")
}
const HELLO: &str = "  log.write(2, \"hello\");";

/// L-03: `max_memory_mib` (`oxi run --max-memory MIB`, help: "Most memory (MiB) a program may ask
/// for") can only RAISE the policy maximum (`policy.max_memory_pages.max(m * 16)`), never lower it:
/// with `--max-memory 1` a program that asks for 8 MiB (or 16 MiB) is still granted. The operator's
/// stated maximum is not the maximum.
#[test]
fn bad_actor_8lim_max_memory_cannot_lower_the_maximum() {
    let wasm = compile(&prog("@limits(memory: 8)", HELLO)).expect("compiles");
    let mut cfg = RunConfig::new(DEFAULT_FUEL, PLAYGROUND_TARGET);
    cfg.max_memory_mib = Some(1);
    let r = run_wasm_cfg(&wasm, &cfg);
    let got = r.stop.as_ref().map(|s| s.reason);
    assert_eq!(got, Some("limits_refused"), "a request for 8 MiB under a 1 MiB maximum was granted (lines: {:?})", r.lines.iter().map(|l| &l.msg).collect::<Vec<_>>());
}

/// L-04: a finite `fuel` at or above the largest request (2^50, "far beyond any run") is accepted
/// as the budget AND the maximum without a clock and without a notice: effectively unlimited fuel
/// without the wall clock D-44 requires for it (`oxi run --fuel 18446744073709551615`; a program's
/// own `@limits(fuel: 1125899906842624)` is then granted untimed too). The run must either refuse
/// such a budget, or treat it like `unlimited` (clock + wall cap + start-up notice); the handling
/// belongs in `run_wasm_cfg` (shared by `oxi run` and embedders), not only in the CLI flag parser.
#[test]
fn bad_actor_8lim_huge_finite_fuel_is_unlimited_without_a_clock() {
    let mut bad = Vec::new();
    for (fuel, attr) in [(u64::MAX, ""), (1u64 << 50, "@limits(fuel: 1125899906842624)"), (1u64 << 60, "@limits(fuel: 1125899906842624)")] {
        let wasm = compile(&prog(attr, HELLO)).expect("compiles");
        let cfg = RunConfig::new(fuel, PLAYGROUND_TARGET);
        let r = run_wasm_cfg(&wasm, &cfg);
        let refused = r.stop.as_ref().is_some_and(|s| s.reason == "limits_refused");
        let noticed = !r.notices.is_empty();
        if !refused && !noticed {
            bad.push(format!("fuel {fuel} {attr:?}: ran with no clock, no wall cap, no notice"));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
