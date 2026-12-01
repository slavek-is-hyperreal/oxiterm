//! BAD ACTOR round 2, stage 8.N slice 1 (`docs/stages/8.N/bad-actor-slice1-r2.md`), finding R2-01.
//! A FAILING test is a finding.
//!
//! `build.rs` passes `--offline` to the nested bridge build unconditionally (feature list non-empty)
//! and a second time when `CARGO_NET_OFFLINE` is set. Cargo rejects the repeated flag, so every
//! `rust-bridge` build under `CARGO_NET_OFFLINE=true` (CI, Nix, distro and container builds) fails,
//! even with every locked crate in the cargo home, and the panic message blames missing crates.
//!
//! The test runs a real nested `cargo build` of this package in a private target directory
//! (`$CARGO_TARGET_TMPDIR/ba-8n-r2-offline`, under `target/`); it needs no network (everything is already in the cargo home
//! after the outer build) and takes about a minute.
#![allow(clippy::all, clippy::pedantic)]

use std::path::PathBuf;
use std::process::Command;

#[test]
fn r_bridge2_cargo_net_offline_build_passes_offline_twice() {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let target = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("ba-8n-r2-offline");
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    // The outer build does not necessarily fetch the wasm32 crates of the bridge (fresh CI runners:
    // nightly run 46575871613). Fetch them first, with the network, exactly as the F5 message tells
    // users to; the build under test is then really offline.
    let fetch = Command::new(&cargo)
        .args(["fetch", "--locked", "--target", "wasm32-unknown-unknown", "--manifest-path"])
        .arg(&manifest)
        .output()
        .expect("run cargo fetch");
    if !fetch.status.success() {
        eprintln!("SKIP: cargo fetch failed (no network?): {}", String::from_utf8_lossy(&fetch.stderr));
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
    let out = cmd.output().expect("run cargo");
    let err = String::from_utf8_lossy(&out.stderr);
    let twice = err.contains("'--offline' cannot be used multiple times");
    assert!(
        out.status.success() && !twice,
        "`CARGO_NET_OFFLINE=true cargo build --features rust-bridge` failed (offline passed twice: {twice}):\n{}",
        err.lines().filter(|l| !l.contains("warning: oxiscript-wasm@")).rev().take(15).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n")
    );
}
