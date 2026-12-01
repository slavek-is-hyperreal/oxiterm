//! Native tests of the pure functions (the same ones the Wasm exports wrap).
#![cfg(all(feature = "miniz", feature = "regex", feature = "json"))]

use oxiscript_rtbridge::{json, miniz, rx};

#[test]
fn miniz_roundtrip_and_determinism() {
    let data: Vec<u8> = (0..20000u32).map(|i| (i % 251) as u8).collect();
    for lvl in [0, 1, 6, 10, 99, -3] {
        let z = miniz::zlib_compress(&data, lvl);
        assert_eq!(z, miniz::zlib_compress(&data, lvl));
        assert_eq!(miniz::zlib_decompress(&z, 1 << 20).unwrap(), data);
        let d = miniz::deflate(&data, lvl);
        assert_eq!(miniz::inflate(&d, 1 << 20).unwrap(), data);
    }
}

#[test]
fn miniz_limit_and_garbage() {
    let z = miniz::zlib_compress(&vec![0u8; 100_000], 6);
    assert!(miniz::zlib_decompress(&z, 1000).is_err());
    assert!(miniz::zlib_decompress(&z, -1).is_err());
    assert!(miniz::inflate(&[0xff, 0xff, 0xff], 100).is_err());
    assert!(miniz::zlib_decompress(b"nope", 100).is_err());
}

#[test]
fn regex_basics_and_limits() {
    assert!(rx::is_match(r"^\d+$", "12345").unwrap());
    assert!(!rx::is_match(r"^\d+$", "12a").unwrap());
    assert_eq!(
        rx::find(r"[a-z]+", "12 abc 34").unwrap().as_deref(),
        Some("abc")
    );
    assert_eq!(rx::find(r"x", "abc").unwrap(), None);
    assert_eq!(
        rx::replace_all(r"(\w+)@(\w+)", "a@b c@d", "$2:$1").unwrap(),
        "b:a d:c"
    );
    assert!(rx::is_match("(", "x").is_err());
    let hay = "a".repeat(5000) + "!";
    assert!(!rx::is_match(r"^(a+)+$", &hay).unwrap());
    assert!(rx::compile(r"((\w{100}){100}){100}").is_err());
}

#[test]
fn json_validate_pretty_get() {
    assert!(json::validate(r#"{"a":[1,2,{"b":null}]}"#).is_ok());
    assert!(json::validate("{").is_err());
    assert_eq!(
        json::pretty(r#"{"b":1,"a":[]}"#).unwrap(),
        "{\n  \"a\": [],\n  \"b\": 1\n}"
    );
    let doc = r#"{"a":[10,{"k":"v"}],"x/y":1}"#;
    assert_eq!(json::get(doc, "/a/1/k").unwrap().as_deref(), Some("\"v\""));
    assert_eq!(json::get(doc, "/x~1y").unwrap().as_deref(), Some("1"));
    assert_eq!(json::get(doc, "/zz").unwrap(), None);
    assert!(json::get("[", "").is_err());
    let deep = "[".repeat(1000) + &"]".repeat(1000);
    assert!(json::validate(&deep).is_err());
}
