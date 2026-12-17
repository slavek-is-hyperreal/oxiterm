//! OxiIR verifier (stage 8.IR2 S1, SG-2). Never panics on any module the parser accepts, with the untrusted
//! options and with the trusted raw-memory options, at every level (Core, Ownership, OwnershipStrict: BA-IR2-05, the
//! target no longer compiled after S4 added the level and never reached the ownership model), and printing a
//! rejected module does not panic either.
#![no_main]
use libfuzzer_sys::fuzz_target;
use oxiscript_ir::{parse_module, print_module, verify_with, VerifyLevel, VerifyOptions};

fuzz_target!(|data: &[u8]| {
    let Ok(src) = std::str::from_utf8(data) else { return };
    let Ok(m) = parse_module(src) else { return };
    for level in [VerifyLevel::Core, VerifyLevel::Ownership, VerifyLevel::OwnershipStrict] {
        let _ = verify_with(&m, VerifyOptions { level, ..VerifyOptions::default() });
        let _ = verify_with(&m, VerifyOptions { allow_raw_memory: true, allow_user_bridge: true, level });
    }
    let _ = print_module(&m);
});
