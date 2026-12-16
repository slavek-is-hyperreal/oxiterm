//! 8.S5 round R2, S5-R1-06: `blob` declarations and `array.const`.
use oxiscript_ir::*;

fn msgs(src: &str) -> Vec<String> {
    let m = parse_module(src).unwrap_or_else(|e| panic!("{e}"));
    verify(&m).into_iter().map(|e| e.to_string()).collect()
}

fn module(blob: &str, ty: &str) -> String {
    format!("oxiir 1\nmodule \"x\"\n\nblob @b0 = \"{blob}\"\n\nfunc @f() -> [{ty}] {{\nentry:\n  %a: [{ty}] = array.const @b0\n  ret %a\n}}\n")
}

#[test]
fn well_formed_blobs_verify_and_round_trip() {
    for (blob, ty) in [("01020304", "u8"), ("0100ff7f", "i16"), ("0100000002000000", "i32"), ("0000000000000080", "f64"), ("0001", "bool"), ("", "u8")] {
        let src = module(blob, ty);
        assert_eq!(msgs(&src), Vec::<String>::new(), "{ty}");
        let m = parse_module(&src).expect("parse");
        assert_eq!(print_module(&m), src.replacen("oxiir 1", "oxiir 2", 1), "{ty}");
    }
}

#[test]
fn malformed_blobs_are_rejected() {
    // not hex
    assert!(parse_module(&module("zz", "u8")).is_err());
    assert!(parse_module(&module("abc", "u8")).is_err());
    // not a whole number of elements
    assert!(msgs(&module("010203", "i16")).iter().any(|m| m.contains("whole number")));
    assert!(msgs(&module("0102030405060708090a", "i64")).iter().any(|m| m.contains("whole number")));
    // a bool byte other than 0 or 1
    assert!(msgs(&module("0102", "bool")).iter().any(|m| m.contains("bool byte")));
    // an element type that is not a scalar
    let src = "oxiir 1\nmodule \"x\"\n\nblob @b0 = \"00\"\n\nfunc @f() -> [str] {\nentry:\n  %a: [str] = array.const @b0\n  ret %a\n}\n";
    assert!(msgs(src).iter().any(|m| m.contains("scalar element type")));
    // a string is not a blob and a blob is not a string
    let src = "oxiir 1\nmodule \"x\"\n\ndata @s = \"ab\"\n\nfunc @f() -> [u8] {\nentry:\n  %a: [u8] = array.const @s\n  ret %a\n}\n";
    assert!(msgs(src).iter().any(|m| m.contains("not a blob")));
    let src = "oxiir 1\nmodule \"x\"\n\nblob @b0 = \"6162\"\n\nfunc @f() -> str {\nentry:\n  %a: str = str.const @b0\n  ret %a\n}\n";
    assert!(msgs(src).iter().any(|m| m.contains("is a blob")));
    // unknown name
    let src = "oxiir 1\nmodule \"x\"\n\nfunc @f() -> [u8] {\nentry:\n  %a: [u8] = array.const @nope\n  ret %a\n}\n";
    assert!(msgs(src).iter().any(|m| m.contains("unknown blob")));
}
