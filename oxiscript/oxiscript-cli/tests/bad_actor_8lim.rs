#![allow(clippy::doc_markdown)]
//! BAD ACTOR, stage 8.Lim (D-44): `oxi run` flags.
//!
//! Convention: `bad_actor_8lim_*` FAILS today (a finding). Report: `docs/stages/8.Lim/bad-actor-2026-12-01.md`.
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("oxi-ba8lim-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}
fn oxi(dir: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_oxi"));
    c.current_dir(dir);
    c
}
fn text(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}
fn prog(attr: &str, body: &str) -> String {
    format!("import {{ Log }} from \"host:log\";\n\n{attr}\nexport function main(log: Log): void {{\n{body}\n}}\n")
}
const HELLO: &str = "  log.write(2, \"hello\");";

/// L-04 at the CLI: `--fuel 18446744073709551615` (or any budget >= 2^50, the largest a program may
/// request) is a finite number to `oxi run`, so it runs with no clock, no `--time-limit`, and no
/// start-up notice, although it is unlimited in every practical sense; and it raises the policy
/// maximum, so a program's `@limits(fuel: 1125899906842624)` is granted untimed. Expected: refused as
/// a usage error, or handled like `--fuel unlimited` (notice + wall clock). A trivial program is
/// used, so the test never spins.
#[test]
fn bad_actor_8lim_cli_huge_fuel_runs_untimed_without_a_notice() {
    let mut bad = Vec::new();
    for (fuel, attr) in [("18446744073709551615", ""), ("1125899906842624", "@limits(fuel: 1125899906842624)")] {
        let d = tmp("hugefuel");
        std::fs::write(d.join("main.oxs"), prog(attr, HELLO)).unwrap();
        let o = oxi(&d).args(["run", "main.oxs", "--fuel", fuel]).output().unwrap();
        let all = text(&o);
        let usage_error = o.status.code() == Some(2);
        if !usage_error && !all.contains("notice:") {
            bad.push(format!("--fuel {fuel} {attr:?}: exit {:?}, output {all:?}", o.status.code()));
        }
        let _ = std::fs::remove_dir_all(&d);
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
