//! OxiIR verifier (stage 8.IR2 S1, SG-2). Never panics on any module the parser accepts, with the untrusted
//! options and with the trusted raw-memory options, and printing a rejected module does not panic either.
#![no_main]
use libfuzzer_sys::fuzz_target;
use oxiscript_ir::{parse_module, print_module, verify_with, VerifyOptions};

fuzz_target!(|data: &[u8]| {
    let Ok(src) = std::str::from_utf8(data) else { return };
    let Ok(m) = parse_module(src) else { return };
    let _ = verify_with(&m, VerifyOptions::default());
    let _ = verify_with(&m, VerifyOptions { allow_raw_memory: true, allow_user_bridge: true });
    let _ = print_module(&m);
});
