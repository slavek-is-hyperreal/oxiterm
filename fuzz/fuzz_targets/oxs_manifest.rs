//! `oxi.toml` parsing (`oxiscript-cli/src/manifest.rs`, included by path: the CLI is a bin-only crate).
//! Any text yields `Ok` or `Err`, never a panic.
#![no_main]
#![allow(dead_code)]
use libfuzzer_sys::fuzz_target;

#[path = "../../oxiscript/oxiscript-cli/src/manifest.rs"]
mod manifest;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else { return };
    let _ = manifest::parse_manifest(text);
    // notes are process-global and unbounded: drop them or a long run slows down and leaks
    manifest::clear_notes();
});
