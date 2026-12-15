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

/// Two child isolates bounce one item over two channels: every turn is a few thousand fuel and nobody ever
/// waits, so the isolates are busy all the time in turns that each "only looked at the queue". This is the
/// machine-independent form of BA-W-04 (the share of short turns is close to 100 % on any hardware): before the
/// fix it ran until `--wall-limit`.
const PING_PONG: &str = r#"import { Log } from "host:log";
import { Iso, Chan } from "host:iso";
import { Tx } from "host:tx";
import { Rx } from "host:rx";

@isolate_entry
export async function ping(tx: Tx, rx: Rx, arg: i32): void {
  let n: i32 = 0;
  while (true) {
    const s = await tx.send_async([1]);
    if (s.kind === "err") {
      return;
    }
    const r = await rx.recv_async();
    if (r.kind === "err") {
      return;
    }
    n = n +% 1;
  }
}

@isolate_entry
export async function pong(tx: Tx, rx: Rx, arg: i32): void {
  let n: i32 = 0;
  while (true) {
    const r = await rx.recv_async();
    if (r.kind === "err") {
      return;
    }
    const s = await tx.send_async([2]);
    if (s.kind === "err") {
      return;
    }
    n = n +% 1;
  }
}

async function startPing(iso: Iso, p: i32, a: Chan, b: Chan): void {
  const v = await iso.start2_async(p, a, 0, b, 1, 0);
}

async function go(iso: Iso): Result<i32, i32> {
  const a = iso.channel(1)?;
  const b = iso.channel(1)?;
  const p = iso.entry("ping")?;
  const q = iso.entry("pong")?;
  await scope(async (s: Scope): void => {
    const t = s.spawn(startPing(iso, p, a, b));
    const v = await iso.start2_async(q, b, 0, a, 1, 0);
    await t;
  });
  return Ok(0);
}

export async function main(log: Log, iso: Iso): void {
  const r = await go(iso);
  switch (r.kind) {
    case "ok":
      log.write(2, `done ${r.value}`);
    case "err":
      log.write(2, `err ${r.error}`);
  }
}
"#;

#[test]
fn ba_w04_two_isolates_bouncing_an_item_hit_the_run_time_limit() {
    let d = tmp("pingpong");
    std::fs::write(d.join("main.oxs"), PING_PONG).unwrap();
    for sched in ["det", "par:2"] {
        let o = oxi(&["run", "main.oxs", "--sched", sched, "--time-limit", "1", "--wall-limit", "60"], &d);
        let t = all(&o);
        assert!(t.contains("run-time limit 1 s (--time-limit) reached"), "{sched}: {t}");
        assert!(!t.contains("wall limit 60 s"), "{sched}: {t}");
    }
}

