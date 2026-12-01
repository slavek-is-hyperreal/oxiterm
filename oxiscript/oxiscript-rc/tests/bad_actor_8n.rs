//! BAD ACTOR, stage 8.N slice 1 (`docs/stages/8.N/bad-actor-slice1.md`), finding F1, reduced to
//! the runtime alone: the real wasm32 runtime under wasmi, plain `oxi_alloc_bytes` /
//! `oxi_free_bytes`, no Rust bridge. A FAILING test is a finding.
//!
//! A class-8 slab of `SmallPool` holds `(4096 - 24) / 8 = 509` blocks; the last one is
//! `[slab + 4088, slab + 4096)`. The slab is a dlmalloc chunk of exactly 4096 bytes starting
//! at `slab - 8`, so its usable bytes end at `slab + 4092`: the upper half of the last block
//! is the `head` word of the next dlmalloc chunk. Handing that block out (it is zero-filled)
//! or writing to it rewrites the neighbour's size field. 8 divides 4072, so class 8 is the only
//! class whose last block reaches that far.
#![allow(clippy::all, clippy::pedantic, dead_code)]

mod common;

use common::{build_wasm, wasm_available, WasmGuest};
use oxiscript_rc::testkit::Guest;
use std::sync::OnceLock;

fn release_wasm() -> &'static std::path::PathBuf {
    static P: OnceLock<std::path::PathBuf> = OnceLock::new();
    P.get_or_init(|| build_wasm("release"))
}

/// Opens a fresh class-8 slab `S` at the top of the heap, puts a 1000-byte block `B` right
/// after it (dlmalloc chunk at `S + 4088`, so `B`'s `head` word is `S + 4092`), then allocates
/// 8-byte blocks until the slab is full (a block lands outside `S`). Returns `(S, B, last)` with
/// `last` the highest block handed out inside `S` (`S + 4088` today; any correct slab ends at
/// or below `S + 4084`).
fn fill_slab_before_big(g: &mut WasmGuest) -> (u32, u32, u32) {
    let mut hi = 0;
    let (s, first) = loop {
        let p = g.alloc_bytes(8);
        if p & 4095 == 24 && p > hi {
            break (p & !4095, p);
        }
        hi = hi.max(p);
    };
    // earlier free space lower in the heap takes the first 1000-byte requests; keep them live
    let mut big = g.alloc_bytes(1000);
    for _ in 0..64 {
        if big > s {
            break;
        }
        big = g.alloc_bytes(1000);
    }
    assert_eq!(big, s + 4096, "layout assumption: the big block follows the slab");
    let mut last = first;
    for _ in 0..600 {
        let p = g.alloc_bytes(8);
        if p < s || p >= s + 4096 {
            break;
        }
        last = last.max(p);
    }
    (s, big, last)
}

/// Every call is legal: freeing the live 1000-byte block must not trap. It does (dlmalloc's
/// `validate_size` sees a zeroed size: the zero-fill of the slab's last block cleared it).
#[test]
fn r_bridge_class8_slab_tail_overwrites_next_chunk_header() {
    if !wasm_available() {
        return;
    }
    let mut g = WasmGuest::standard(release_wasm());
    let (_s, big, _last) = fill_slab_before_big(&mut g);
    let head = u32::from_le_bytes(g.rd_bytes(big - 4, 4).try_into().unwrap());
    let r = g.try_call("oxi_free_bytes", &[big, 1000]);
    assert!(r.is_ok(), "freeing a live 1000-byte block trapped (kind {}, its dlmalloc head word is now {head:#x}): {r:?}", g.trap_kind());
}

/// The same overlap from the data side: the 8 bytes of a block returned by `oxi_alloc_bytes(8)`
/// must not include another chunk's metadata.
#[test]
fn r_bridge_class8_slab_tail_write_changes_neighbour_metadata() {
    if !wasm_available() {
        return;
    }
    let mut g = WasmGuest::standard(release_wasm());
    let (_s, big, last) = fill_slab_before_big(&mut g);
    g.wr_bytes(last, &[0xAB; 8]);
    let head = u32::from_le_bytes(g.rd_bytes(big - 4, 4).try_into().unwrap());
    assert!(last + 8 <= big - 4, "block {last:#x}+8 covers the head word of the chunk of {big:#x} (now {head:#x})");
}
