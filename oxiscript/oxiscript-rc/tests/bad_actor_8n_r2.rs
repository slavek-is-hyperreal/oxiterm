//! BAD ACTOR round 2, stage 8.N slice 1 (`docs/stages/8.N/bad-actor-slice1-r2.md`): F1 completeness.
//! The F1 regression tests cover the 8-byte class only. This fills a fresh slab of **every**
//! `SmallPool` class (8..=256) right below a live dlmalloc chunk, writes every byte of every block,
//! and checks that the neighbour's `head` word is untouched and that freeing it works.
//! `probe_*` = held. A FAILING test is a finding.
#![allow(clippy::all, clippy::pedantic, dead_code)]

mod common;

use common::{build_wasm, wasm_available, WasmGuest};
use oxiscript_rc::testkit::Guest;
use std::sync::OnceLock;

fn wasm(profile: &'static str) -> std::path::PathBuf {
    static R: OnceLock<std::path::PathBuf> = OnceLock::new();
    static D: OnceLock<std::path::PathBuf> = OnceLock::new();
    if profile == "release" {
        R.get_or_init(|| build_wasm("release")).clone()
    } else {
        D.get_or_init(|| build_wasm("debug")).clone()
    }
}

/// Returns `None` when the layout assumption (big block right after the slab) does not hold.
fn check_class(g: &mut WasmGuest, sz: u32) -> Result<Option<u32>, String> {
    let mut hi = 0;
    let mut guard = 0;
    let (s, first) = loop {
        let p = g.alloc_bytes(sz);
        if p & 4095 == 24 && p > hi {
            break (p & !4095, p);
        }
        hi = hi.max(p);
        guard += 1;
        if guard > 100_000 {
            return Err(format!("class {sz}: never saw a fresh slab"));
        }
    };
    let mut big = g.alloc_bytes(1000);
    for _ in 0..64 {
        if big > s {
            break;
        }
        big = g.alloc_bytes(1000);
    }
    if big != s + 4096 {
        return Ok(None);
    }
    let head0 = u32::from_le_bytes(g.rd_bytes(big - 4, 4).try_into().unwrap());
    let mut blocks = vec![first];
    for _ in 0..1000 {
        let p = g.alloc_bytes(sz);
        if p < s || p >= s + 4096 {
            break;
        }
        blocks.push(p);
    }
    let mut n = 0;
    for &b in &blocks {
        if b + sz > s + 4092 {
            return Err(format!("class {sz}: block {:#x}+{sz} reaches past the chunk end {:#x}", b - s, 4092));
        }
        g.wr_bytes(b, &vec![0xAB; sz as usize]);
        n += 1;
    }
    let head1 = u32::from_le_bytes(g.rd_bytes(big - 4, 4).try_into().unwrap());
    if head0 != head1 {
        return Err(format!("class {sz}: neighbour head {head0:#x} -> {head1:#x}"));
    }
    g.try_call("oxi_free_bytes", &[big, 1000]).map_err(|e| format!("class {sz}: free of the neighbour trapped (kind {}): {e}", g.trap_kind()))?;
    for &b in &blocks {
        g.try_call("oxi_free_bytes", &[b, sz]).map_err(|e| format!("class {sz}: free of a slab block trapped (kind {}): {e}", g.trap_kind()))?;
    }
    // reuse after the slab emptied
    for _ in 0..2 * n {
        let p = g.alloc_bytes(sz);
        g.wr_bytes(p, &vec![0xCD; sz as usize]);
    }
    let _ = g.alloc_bytes(5000);
    Ok(Some(n))
}

fn run(profile: &'static str) {
    if !wasm_available() {
        return;
    }
    let mut bad = Vec::new();
    let mut checked = 0;
    for sz in (8..=256).step_by(8) {
        let mut g = WasmGuest::standard(&wasm(profile));
        match check_class(&mut g, sz) {
            Ok(Some(_)) => checked += 1,
            Ok(None) => {}
            Err(e) => bad.push(e),
        }
    }
    assert!(bad.is_empty(), "{profile}:\n{}", bad.join("\n"));
    assert!(checked >= 24, "{profile}: layout held for only {checked} of 32 classes");
}

#[test]
fn probe_bridge2_every_small_class_stays_inside_its_slab_release() {
    run("release");
}

#[test]
fn probe_bridge2_every_small_class_stays_inside_its_slab_debug() {
    run("debug");
}
