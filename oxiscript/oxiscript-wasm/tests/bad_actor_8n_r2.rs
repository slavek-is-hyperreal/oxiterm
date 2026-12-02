//! BAD ACTOR round 2, stage 8.N slice 1 (`docs/stages/8.N/bad-actor-slice1-r2.md`), finding R2-01.
//! A FAILING test is a finding.
//!
//! `build.rs` passes `--offline` to the nested bridge build unconditionally (feature list non-empty)
//! and a second time when `CARGO_NET_OFFLINE` is set. Cargo rejects the repeated flag, so every
//! `rust-bridge` build under `CARGO_NET_OFFLINE=true` (CI, Nix, distro and container builds) fails,
//! even with every locked crate in the cargo home, and the panic message blames missing crates.
//!
//! The test runs a real nested `cargo fetch` and `cargo build` of this package in a private target directory
//! (`$CARGO_TARGET_TMPDIR/ba-8n-r2-offline`, under `target/`); it needs no network (everything is already in the
//! cargo home after the outer build) and takes about half a minute on an idle machine.
//!
//! BAD ACTOR 8.N slice 2 (N2-05): on a loaded machine this test once ran for 1 h 40 min at about 100 % CPU in a
//! debug step. Not reproduced (cold, debug: 25 s); nothing in the test or in `build.rs` loops, and the nested work is
//! the same in a debug and a release run (this invocation builds the wasm blobs in release, no `debug-runtime`).
//! Cause unknown. Two changes: every nested cargo runs in its own process group under a watchdog (the whole group is
//! killed, and the test fails with the stderr tail, after `WATCHDOG`), and the test runs only in release steps. The work does not depend on the outer profile, so the three
//! debug gate parts that ran it cold (test-oxiscript-wasm, targets-web, unified) added nothing but time;
//! `release-full-fuzz` keeps it covered.
#![allow(clippy::all, clippy::pedantic)]

use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

/// Upper bound for one nested cargo run (cold, two jobs, loaded machine).
const WATCHDOG: Duration = Duration::from_secs(30 * 60);

/// Run `cmd` with stdout and stderr in files under `dir` (no pipe can fill up and stall the child), kill it after
/// `WATCHDOG`. Returns the status (`None` on timeout) and the captured stderr.
fn run_watched(mut cmd: Command, dir: &Path, tag: &str) -> (Option<ExitStatus>, String) {
    std::fs::create_dir_all(dir).expect("log dir");
    let out = dir.join(format!("{tag}.stdout"));
    let err = dir.join(format!("{tag}.stderr"));
    cmd.stdin(Stdio::null())
        .stdout(std::fs::File::create(&out).expect("stdout file"))
        .stderr(std::fs::File::create(&err).expect("stderr file"));
    // own process group, so the watchdog also stops rustc and build-script grandchildren
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    let mut child = cmd.spawn().expect("spawn cargo");
    let t0 = Instant::now();
    let status = loop {
        if let Some(s) = child.try_wait().expect("wait for cargo") {
            break Some(s);
        }
        if t0.elapsed() > WATCHDOG {
            #[cfg(unix)]
            let _ = Command::new("kill").args(["-KILL", &format!("-{}", child.id())]).status();
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(500));
    };
    (status, std::fs::read_to_string(&err).unwrap_or_default())
}

fn tail(err: &str) -> String {
    err.lines().filter(|l| !l.contains("warning: oxiscript-wasm@")).rev().take(15).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n")
}

#[test]
#[cfg_attr(debug_assertions, ignore = "nested cargo build, independent of the outer profile: runs in the release gate step (release-full-fuzz), N2-05")]
fn r_bridge2_cargo_net_offline_build_passes_offline_twice() {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let target = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("ba-8n-r2-offline");
    let logs = target.join("logs");
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    // The outer build does not necessarily fetch the wasm32 crates of the bridge (fresh CI runners:
    // nightly run 46575871613). Fetch them first, with the network, exactly as the F5 message tells
    // users to; the build under test is then really offline.
    let mut fetch = Command::new(&cargo);
    fetch.args(["fetch", "--locked", "--target", "wasm32-unknown-unknown", "--manifest-path"]).arg(&manifest);
    let (status, err) = run_watched(fetch, &logs, "fetch");
    let Some(status) = status else {
        panic!("`cargo fetch` still running after {WATCHDOG:?} (killed):\n{}", tail(&err));
    };
    if !status.success() {
        eprintln!("SKIP: cargo fetch failed (no network?): {err}");
        return;
    }
    let mut cmd = Command::new(cargo);
    cmd.args(["build", "--offline", "--features", "rust-bridge", "--manifest-path"])
        .arg(&manifest)
        .arg("--target-dir")
        .arg(&target)
        .env("CARGO_NET_OFFLINE", "true")
        .env("CARGO_BUILD_JOBS", std::env::var("CARGO_BUILD_JOBS").unwrap_or_else(|_| "2".into()));
    for v in ["CARGO_TARGET_DIR", "RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER"] {
        cmd.env_remove(v);
    }
    let (status, err) = run_watched(cmd, &logs, "build");
    let Some(status) = status else {
        panic!("nested `cargo build --features rust-bridge` still running after {WATCHDOG:?} (killed):\n{}", tail(&err));
    };
    let twice = err.contains("'--offline' cannot be used multiple times");
    assert!(
        status.success() && !twice,
        "`CARGO_NET_OFFLINE=true cargo build --features rust-bridge` failed (offline passed twice: {twice}):\n{}",
        tail(&err)
    );
}
