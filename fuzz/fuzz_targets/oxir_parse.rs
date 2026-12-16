//! OxiIR text parser (stage 8.IR2 S1, SG-8). Never panics, and a module it accepts survives the text form:
//! `parse(print(m)) == m`, and printing is a fixed point (`print(parse(print(m))) == print(m)`).
#![no_main]
use libfuzzer_sys::fuzz_target;
use oxiscript_ir::{parse_module, print_module};

fuzz_target!(|data: &[u8]| {
    let Ok(src) = std::str::from_utf8(data) else { return };
    let Ok(m) = parse_module(src) else { return };
    let text = print_module(&m);
    let again = parse_module(&text).expect("printed text must parse");
    assert_eq!(m, again, "parse(print(m)) != m");
    assert_eq!(print_module(&again), text, "printing is not a fixed point");
});
