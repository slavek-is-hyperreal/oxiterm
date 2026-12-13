//! BAD ACTOR round over the async/isolates wave (stage 8.4 + 8.2b follow-ups), `oxi run` findings.
//! See `docs/stages/8.4/bad-actor-wave.md`.
#![allow(clippy::pedantic)]
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU32, Ordering};

fn tmp(tag: &str) -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let d = std::env::temp_dir().join(format!("oxi-baw-{}-{}-{tag}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn oxi(args: &[&str], dir: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_oxi")).args(args).current_dir(dir).env("NO_COLOR", "1").output().unwrap()
}

fn all(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

/// Many short turns (each under the 100 000-fuel "only looked at its queue" threshold: five immediate
/// timer completions, then a 1 ms sleep) that keep the isolate busy most of the time: before BA-W-04 none
/// of their running time was counted, so `--time-limit` never fired and only `--wall-limit` stopped the
/// program. Now short turns above a tenth of the wall time count as running.
const SPIN: &str = r#"import { Log } from "host:log";
IMPORT_ISO
import { Timer } from "host:timer";

export async function main(log: Log, CAPS t: Timer): void {
  let acc: i32 = 0;
  for (const k of range(0, 2000000000)) {
    for (const i of range(0, 5)) {
      const z = await t.sleep_async(0);
      acc = acc +% i;
    }
    const r = await t.sleep_async(1);
    switch (r.kind) {
      case "ok":
        acc = acc +% k;
      case "err":
        log.write(2, "err");
    }
  }
  log.write(2, `${acc}`);
}
"#;

fn spin_case(tag: &str, with_iso: bool) {
    let d = tmp(tag);
    let (imp, caps, needs) = if with_iso {
        ("import { Iso } from \"host:iso\";", "iso: Iso,", "\"host:log@1\", \"host:iso@1\", \"host:timer@1\"")
    } else {
        ("", "", "\"host:log@1\", \"host:timer@1\"")
    };
    std::fs::write(d.join("main.oxs"), SPIN.replace("IMPORT_ISO", imp).replace("CAPS", caps)).unwrap();
    std::fs::write(d.join("oxi.toml"), format!("[package]\nname = \"p\"\nversion = \"0.1.0\"\nneeds = [{needs}]\n")).unwrap();
    let o = oxi(&["run", "main.oxs", "--time-limit", "1", "--wall-limit", "60"], &d);
    let t = all(&o);
    assert!(t.contains("run-time limit 1 s (--time-limit) reached"), "{tag}: {t}");
    assert!(!t.contains("wall limit 60 s"), "{tag}: {t}");
}

#[test]
fn ba_w04_short_turns_add_up_to_the_run_time_limit_in_a_network() {
    spin_case("net", true);
}

#[test]
fn ba_w04_short_turns_add_up_to_the_run_time_limit_in_a_single_run() {
    spin_case("single", false);
}
