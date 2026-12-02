//! OxiScript type checker on whatever the parser accepts (and on what it rejects: the checker must
//! never panic on a tree with errors either). Built-in host interfaces, no linked Rust crates.
#![no_main]
use libfuzzer_sys::fuzz_target;
use oxiscript_abi::idl;
use oxiscript_check::{check_source, CheckOptions};
use std::sync::OnceLock;

fn opts() -> &'static CheckOptions {
    static OPTS: OnceLock<CheckOptions> = OnceLock::new();
    OPTS.get_or_init(|| {
        let mut hosts = Vec::new();
        for src in [idl::EXAMPLE_LOG_IDL, idl::EXAMPLE_STATE_IDL, idl::UI_IDL, idl::STORAGE_IDL, idl::HTTP_IDL] {
            hosts.extend(idl::parse(src).expect("built-in IDL is valid"));
        }
        CheckOptions { hosts, ..CheckOptions::default() }
    })
}

fuzz_target!(|data: &[u8]| {
    let Ok(src) = std::str::from_utf8(data) else { return };
    let _ = check_source(src, opts());
});
