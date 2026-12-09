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

#[cfg(feature = "full")]
#[test]
fn all_generated_rustlib_shims_and_export_tables_are_in_sync() {
    let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let oxiscript_dir = manifest_dir.parent().unwrap();
    let rustlib = oxiscript_dir.join("rustlib");
    let cases: &[(&str, &str)] = &[
        ("miniz.oxs", oxiscript_rtbridge::miniz::OXS_SHIM),
        ("miniz_oxide.oxs", oxiscript_rtbridge::miniz::OXS_SHIM),
        ("regex.oxs", oxiscript_rtbridge::rx::OXS_SHIM),
        ("json.oxs", oxiscript_rtbridge::json::OXS_SHIM),
        ("serde_json.oxs", oxiscript_rtbridge::serde_json_mod::OXS_SHIM),
        ("jiff.oxs", oxiscript_rtbridge::jiff_mod::OXS_SHIM),
        ("image.oxs", oxiscript_rtbridge::image_mod::OXS_SHIM),
        ("glam.oxs", oxiscript_rtbridge::glam_mod::OXS_SHIM),
        ("unicode_segmentation.oxs", oxiscript_rtbridge::unicode_seg_mod::OXS_SHIM),
        ("semver.oxs", oxiscript_rtbridge::semver_mod::OXS_SHIM),
        ("base64.oxs", oxiscript_rtbridge::base64_mod::OXS_SHIM),
        ("hex.oxs", oxiscript_rtbridge::hex_mod::OXS_SHIM),
        ("sha2.oxs", oxiscript_rtbridge::sha2_mod::OXS_SHIM),
        ("crc32fast.oxs", oxiscript_rtbridge::crc32_mod::OXS_SHIM),
        ("url.oxs", oxiscript_rtbridge::url_mod::OXS_SHIM),
        ("oxi_algo.oxs", oxiscript_rtbridge::oxi_algo_mod::OXS_SHIM),
    ];
    for (file, want) in cases {
        let on_disk = std::fs::read_to_string(rustlib.join(file)).unwrap();
        assert_eq!(on_disk, *want, "rustlib/{file} is out of sync with #[oxi::module]; run sync_shims");
    }
}

#[cfg(feature = "full")]
#[test]
fn extended_gate_crates_native_smoke() {
    use oxiscript_rtbridge::{
        base64_mod, crc32_mod, glam_mod, hex_mod, image_mod, jiff_mod, semver_mod,
        serde_json_mod, sha2_mod, unicode_seg_mod, url_mod,
    };

    assert_eq!(jiff_mod::civil_date(2026, 12, 9).unwrap(), "2026-12-09");
    assert_eq!(jiff_mod::weekday_iso("2026-12-09").unwrap(), 3);
    assert!(jiff_mod::tz_available("Europe/Warsaw"));
    assert_eq!(
        jiff_mod::convert_tz("2026-06-15T10:00:00Z", "Europe/Warsaw").unwrap(),
        "2026-06-15T12:00:00+02:00[Europe/Warsaw]"
    );

    let cfg = serde_json_mod::parse_config(r#"{"host":"localhost","port":8080,"tls":true,"tags":["a","b"]}"#).unwrap();
    assert_eq!(cfg.port, 8080);

    let rgba: Vec<u8> = (0..(4 * 4 * 4)).map(|i| (i * 13) as u8).collect();
    let img = image_mod::DynImage::from_rgba(4, 4, &rgba).unwrap();
    let png = img.to_png().unwrap();
    let decoded = image_mod::DynImage::from_png(&png).unwrap();
    assert_eq!(decoded.width(), 4);
    assert_eq!(decoded.to_rgba(), rgba);

    let v = glam_mod::vec3_cross(
        glam_mod::Vec3 { x: 1.0, y: 0.0, z: 0.0 },
        glam_mod::Vec3 { x: 0.0, y: 1.0, z: 0.0 },
    );
    assert_eq!(v, glam_mod::Vec3 { x: 0.0, y: 0.0, z: 1.0 });

    assert_eq!(unicode_seg_mod::grapheme_count("a\u{0301}b"), 2);
    assert!(semver_mod::matches("^1.2, <2.0", "1.5.0").unwrap());
    assert_eq!(base64_mod::decode_standard(&base64_mod::encode_standard(b"oxiscript")).unwrap(), b"oxiscript");
    assert_eq!(hex_mod::encode(b"\xde\xad\xbe\xef"), "deadbeef");
    assert_eq!(
        sha2_mod::sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(crc32_mod::hash(b"123456789"), 0xcbf4_3926);
    assert_eq!(url_mod::parse("https://example.org:8443/a/b?k=1#f").unwrap().host, "example.org");
}
