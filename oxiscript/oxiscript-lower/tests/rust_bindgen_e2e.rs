#![allow(clippy::pedantic, clippy::nursery)]
//! 8.N part 3b end-to-end differential, callback, generic, handle-leak, target, and fuel tests
//! covering `oxi-bindgen` and all 15 `#[oxi::module]` crates.

mod common;

use common::{interfaces, trap_kind, Prog};
use oxiscript_abi::target::Target;
use oxiscript_abi::trap::TrapKind;
use oxiscript_lower::{compile_source, Options};
use oxiscript_rtbridge::{
    base64_mod, crc32_mod, glam_mod, hex_mod, image_mod, jiff_mod, json, miniz, rx, semver_mod,
    serde_json_mod, sha2_mod, unicode_seg_mod, url_mod,
};
use oxiscript_runtime::{Grants, Host, Limits, Value};

const ALL_CRATES: &[&str] = &[
    "miniz",
    "miniz_oxide",
    "regex",
    "json",
    "serde_json",
    "jiff",
    "image",
    "glam",
    "unicode_segmentation",
    "semver",
    "base64",
    "hex",
    "sha2",
    "crc32fast",
    "url",
    "oxi_algo",
];

fn compile_target(src: &str, target: Target) -> Vec<u8> {
    compile_source(
        src,
        &interfaces(),
        &Options {
            target,
            runtime: oxiscript_wasm::RuntimeMode::Linked,
            debug_runtime: false,
            rust: oxiscript_check::RustPolicy::allow(ALL_CRATES.iter().copied()),
            ..Options::default()
        },
    )
    .unwrap_or_else(|e| panic!("compile ({target:?}) failed:\n{e}\n--- src ---\n{src}"))
}

fn compile_debug_crates(src: &str) -> Vec<u8> {
    compile_source(
        src,
        &interfaces(),
        &Options {
            target: Target::Device,
            runtime: oxiscript_wasm::RuntimeMode::Linked,
            debug_runtime: true,
            rust: oxiscript_check::RustPolicy::allow(ALL_CRATES.iter().copied()),
            ..Options::default()
        },
    )
    .unwrap_or_else(|e| panic!("compile debug failed:\n{e}\n--- src ---\n{src}"))
}

fn run_log_target(src: &str, target: Target) -> Vec<String> {
    let wasm = compile_target(src, target);
    let mut env = common::env_with_limits(Limits {
        fuel_per_call: 4_000_000_000,
        ..Default::default()
    });
    let host_opts = oxiscript_runtime::HostOptions {
        max_target: target,
        ..Default::default()
    };
    env.host = Host::with_options(
        Limits {
            fuel_per_call: 4_000_000_000,
            ..Default::default()
        },
        host_opts,
    );
    for itf in interfaces() {
        if itf.name == "Log" {
            env.host
                .register(std::sync::Arc::new(oxiscript_runtime::caps::log::LogProvider::new(
                    env.sink.clone(),
                    oxiscript_runtime::caps::log::LogLimits::default(),
                )))
                .unwrap();
        }
    }
    let mut rt = env.host.instantiate(&wasm, Grants::all()).expect("instantiate");
    let lines: Vec<String> = env.sink.lines().into_iter().map(|l| l.msg).collect();
    let live = rt.deinit().expect("deinit");
    assert_eq!(live, 0, "leaked {live} OxiScript RC objects");
    lines
}

fn run_prog_target(src: &str, target: Target) -> Prog {
    let wasm = compile_target(src, target);
    let mut env = common::env_with_limits(Limits {
        fuel_per_call: 4_000_000_000,
        ..Default::default()
    });
    env.host = Host::with_options(
        Limits {
            fuel_per_call: 4_000_000_000,
            ..Default::default()
        },
        oxiscript_runtime::HostOptions {
            max_target: target,
            ..Default::default()
        },
    );
    for itf in interfaces() {
        if itf.name == "Log" {
            env.host
                .register(std::sync::Arc::new(oxiscript_runtime::caps::log::LogProvider::new(
                    env.sink.clone(),
                    oxiscript_runtime::caps::log::LogLimits::default(),
                )))
                .unwrap();
        }
    }
    let rt = env.host.instantiate(&wasm, Grants::all()).expect("instantiate");
    Prog { env, rt, wasm }
}

fn run_prog(src: &str) -> Prog {
    run_prog_target(src, Target::Device)
}

#[test]
fn differential_all_gate_crates_match_native_rust() {
    let rgba: Vec<u8> = (0..(8 * 8 * 4)).map(|i| ((i * 29 + 7) % 256) as u8).collect();
    let native_img = image_mod::DynImage::from_rgba(8, 8, &rgba).unwrap();
    let native_png = native_img.to_png().unwrap();
    let native_resized = native_img.resize_exact(4, 4);
    let native_blurred = native_img.blur(1.2);
    let native_jpg = native_img.to_jpeg(80).unwrap();
    let native_gif = native_img.to_gif().unwrap();
    let native_bmp = native_img.to_bmp().unwrap();
    let native_jpg_dec = image_mod::DynImage::from_jpeg(&native_jpg).unwrap();
    let native_gif_dec = image_mod::DynImage::from_gif(&native_gif).unwrap();
    let native_bmp_dec = image_mod::DynImage::from_bmp(&native_bmp).unwrap();

    let native_jiff_tz = jiff_mod::convert_tz("2026-06-15T10:30:00Z", "Europe/Warsaw").unwrap();
    let native_jiff_parts = jiff_mod::parts_in_tz("2026-01-15T10:30:00Z", "America/New_York").unwrap();
    let native_jiff_add = jiff_mod::add_seconds("2026-12-09T00:00:00Z", 3661).unwrap();
    let native_jiff_diff = jiff_mod::diff_seconds("2026-01-01T00:00:00Z", "2026-01-02T01:00:00Z").unwrap();
    let native_jiff_rfc = jiff_mod::format_rfc2822("2026-06-15T12:00:00+02:00[Europe/Warsaw]").unwrap();
    let native_jiff_dadd = jiff_mod::date_add_days("2026-02-28", 3).unwrap();

    let v3a = glam_mod::Vec3 { x: 1.5, y: -2.0, z: 3.25 };
    let v3b = glam_mod::Vec3 { x: -0.5, y: 4.0, z: 1.0 };
    let native_cross = glam_mod::vec3_cross(v3a, v3b);
    let native_norm = glam_mod::vec3_normalize(v3a);
    let native_qrot = glam_mod::quat_mul_vec3(glam_mod::quat_from_rotation_y(0.75), v3a);
    let native_m4 = glam_mod::mat4_mul(
        glam_mod::mat4_from_translation(glam_mod::Vec3 { x: 10.0, y: -3.0, z: 2.0 }),
        glam_mod::mat4_from_rotation_z(0.5),
    );
    let native_pt = glam_mod::mat4_transform_point3(glam_mod::mat4_inverse(native_m4), v3a);

    let sample_text = "e\u{0301} A\u{0308} Hello, world! Next?";
    let native_gc = unicode_seg_mod::grapheme_count(sample_text);
    let native_words = unicode_seg_mod::words(sample_text).join("|");
    let native_sv = semver_mod::parse("2.4.1-alpha.3+build9").unwrap();
    let native_sv_max = semver_mod::max_matching(
        "^1.2, <2.0",
        vec!["0.9.0".into(), "1.2.3".into(), "1.9.1".into(), "2.0.0".into()],
    )
    .unwrap()
    .unwrap();
    let native_b64 = base64_mod::encode_standard(b"hello oxi-bindgen!");
    let native_b64u = base64_mod::encode_url_safe(b"\xff\x00\xfe\xab");
    let native_hex = hex_mod::encode(b"\xde\xad\xbe\xef");
    let native_sha256 = sha2_mod::sha256_hex(b"oxiscript-8n");
    let native_sha512 = sha2_mod::sha512_hex(b"oxiscript-8n");
    let native_crc = crc32_mod::hash(b"123456789");
    let native_url = url_mod::parse("https://oxi.dev:8443/a/b?k=v1&x=2#frag").unwrap();
    let native_url_join = url_mod::join("https://oxi.dev/dir/page.html", "../other?q=1").unwrap();

    let rx_obj = rx::CompiledRegex::compile_new(r"\d+").unwrap();
    let native_rx_all = rx_obj.find_all("a12b345c6").join(",");
    let native_zlib = miniz::zlib_compress(b"oxiscript-miniz-parity-payload", 6);
    let native_pretty = json::pretty(r#"{"z":2,"a":[true,null,"hi"]}"#).unwrap();
    let sj_doc = r#"{"b":[10,20,30],"a":{"nested":"ok"},"flag":true}"#;
    let sj_val = serde_json_mod::JsonValue::parse(sj_doc).unwrap();
    let native_sj_str = sj_val.stringify().unwrap();
    let native_sj_keys = sj_val.keys().join(",");

    let src = r#"
import { Log } from "host:log";
import { zlibCompress as zComp1, zlibDecompress as zDec1 } from "rust:miniz";
import { zlibCompress as zComp2 } from "rust:miniz_oxide";
import { CompiledRegex } from "rust:regex";
import { pretty as jPretty } from "rust:json";
import { JsonValue, JsonKind, parseConfig, formatConfig } from "rust:serde_json";
import { stringify as stdJsonStr, parse as stdJsonParse } from "std/json";
import { convertTz, partsInTz, addSeconds, diffSeconds, formatRfc2822, dateAddDays, tzAvailable } from "rust:jiff";
import { DynImage, decodeInfo } from "rust:image";
import { vec3Cross, vec3Normalize, quatFromRotationY, quatMulVec3, mat4FromTranslation, mat4FromRotationZ, mat4Mul, mat4Inverse, mat4TransformPoint3, Vec3 } from "rust:glam";
import { graphemeCount, words } from "rust:unicode_segmentation";
import { parse as parseSv, matches as matchSv, maxMatching } from "rust:semver";
import { encodeStandard, decodeStandard, encodeUrlSafe } from "rust:base64";
import { encode as hexEnc, decode as hexDec } from "rust:hex";
import { sha256Hex, sha512Hex } from "rust:sha2";
import { hash as crcHash } from "rust:crc32fast";
import { parse as parseUrl, join as joinUrl, queryPairs } from "rust:url";

function unwrapStr(r: Result<string, string>): string {
  switch (r.kind) { case "ok": return r.value; case "err": return `ERR:${r.error}`; }
}

export function main(log: Log): void {
  // 1. miniz + miniz_oxide alias
  const pBytes: u8[] = [];
  for (const b of "oxiscript-miniz-parity-payload".bytes()) { pBytes.push(b); }
  const z1 = zComp1(pBytes, 6);
  const z2 = zComp2(pBytes, 6);
  log.write(2, `${hexEnc(z1)}|${hexEnc(z2)}`);
  const dec = zDec1(z1, 4096);
  switch (dec.kind) {
    case "ok": log.write(2, `${dec.value.length}`);
    case "err": log.write(2, "err");
  }

  // 2. regex CompiledRegex + visitMatches + deinit
  const crx = CompiledRegex.compileNew("\\d+");
  switch (crx.kind) {
    case "ok":
      const re = crx.value;
      const all = re.findAll("a12b345c6");
      let joined = "";
      let first = true;
      for (const s of all) {
        if (!first) { joined = `${joined},`; }
        joined = `${joined}${s}`;
        first = false;
      }
      const vis = re.visitMatches("11 22 33", (m: string, idx: i32): bool => idx < 2);
      log.write(2, `${joined}|${vis}`);
      re.deinit();
    case "err":
      log.write(2, "rx-err");
  }
  log.write(2, `rx_live=${CompiledRegex.liveHandles()}`);

  // 3. json & serde_json + std/json comparison
  log.write(2, unwrapStr(jPretty("{\"z\":2,\"a\":[true,null,\"hi\"]}")));
  const sjDoc = "{\"b\":[10,20,30],\"a\":{\"nested\":\"ok\"},\"flag\":true}";
  const jvRes = JsonValue.parse(sjDoc);
  switch (jvRes.kind) {
    case "ok":
      const jv = jvRes.value;
      const ks = jv.keys();
      let kJoin = "";
      for (const i of range(0, ks.length)) {
        if (i > 0) { kJoin = `${kJoin},`; }
        kJoin = `${kJoin}${ks[i]}`;
      }
      const child = jv.getKey("flag");
      let isObj = false;
      switch (jv.kind()) {
        case JsonKind.Object: isObj = true;
        case JsonKind.Null: isObj = false;
        case JsonKind.Bool: isObj = false;
        case JsonKind.Number: isObj = false;
        case JsonKind.String: isObj = false;
        case JsonKind.Array: isObj = false;
      }
      let flagVal = false;
      if (child !== null) {
        flagVal = child.asBool() ?? false;
        child.deinit();
      }
      log.write(2, `${unwrapStr(jv.stringify())}|${kJoin}|${isObj}|${flagVal}`);
      jv.deinit();
    case "err":
      log.write(2, "sj-err");
  }
  // Compare serde_json output with pure OxiScript std/json
  const stdParsed = stdJsonParse("{\"k\":1,\"s\":\"ok\"}");
  switch (stdParsed.kind) {
    case "ok": log.write(2, `std_eq=${stdJsonStr(stdParsed.value) === "{\"k\":1,\"s\":\"ok\"}"}`);
    case "err": log.write(2, "std-err");
  }
  const cfgR = parseConfig("{\"host\":\"localhost\",\"port\":8080,\"tls\":true,\"tags\":[\"a\",\"b\"]}");
  switch (cfgR.kind) {
    case "ok": log.write(2, unwrapStr(formatConfig(cfgR.value)));
    case "err": log.write(2, "cfg-err");
  }

  // 4. jiff
  const p = partsInTz("2026-01-15T10:30:00Z", "America/New_York");
  let partsOut = "err";
  switch (p.kind) {
    case "ok": partsOut = `${p.value.year}-${p.value.month}-${p.value.day}T${p.value.hour}:${p.value.minute}`;
    case "err": partsOut = "err";
  }
  let diffOut = 0i64;
  const dr = diffSeconds("2026-01-01T00:00:00Z", "2026-01-02T01:00:00Z");
  switch (dr.kind) { case "ok": diffOut = dr.value; case "err": diffOut = -1i64; }
  log.write(2, `${unwrapStr(convertTz("2026-06-15T10:30:00Z", "Europe/Warsaw"))}|${partsOut}|${unwrapStr(addSeconds("2026-12-09T00:00:00Z", 3661i64))}|${diffOut}|${unwrapStr(formatRfc2822("2026-06-15T12:00:00+02:00[Europe/Warsaw]"))}|${unwrapStr(dateAddDays("2026-02-28", 3))}|${tzAvailable("Europe/Warsaw")}`);

  // 5. image (RGBA -> PNG/JPEG/GIF/BMP -> resize/blur -> deinit)
  const rgba: u8[] = [];
  for (const i of range(0, 8 * 8 * 4)) {
    rgba.push(((i * 29 + 7) % 256) as u8);
  }
  const imR = DynImage.fromRgba(8u32, 8u32, rgba);
  switch (imR.kind) {
    case "ok":
      const im = imR.value;
      const pngB = unwrapBytes(im.toPng());
      const jpgB = unwrapBytes(im.toJpeg(80u8));
      const gifB = unwrapBytes(im.toGif());
      const bmpB = unwrapBytes(im.toBmp());
      const rs = im.resizeExact(4u32, 4u32);
      const bl = im.blur(1.2f32);
      const jpgDec = unwrapImg(DynImage.fromJpeg(jpgB));
      const gifDec = unwrapImg(DynImage.fromGif(gifB));
      const bmpDec = unwrapImg(DynImage.fromBmp(bmpB));
      const info = decodeInfo(pngB);
      let infoS = "";
      switch (info.kind) {
        case "ok": infoS = `${info.value.width}x${info.value.height}:${info.value.rgbaLen}`;
        case "err": infoS = "err";
      }
      log.write(2, `${crcHash(pngB)}|${crcHash(rs.toRgba())}|${crcHash(bl.toRgba())}|${jpgDec.width()}x${gifDec.height()}x${bmpDec.width()}|${infoS}`);
      bmpDec.deinit();
      gifDec.deinit();
      jpgDec.deinit();
      bl.deinit();
      rs.deinit();
      im.deinit();
    case "err":
      log.write(2, "img-err");
  }
  log.write(2, `img_live=${DynImage.liveHandles()}`);

  // 6. glam
  const va: Vec3 = { x: 1.5f32, y: -2.0f32, z: 3.25f32 };
  const vb: Vec3 = { x: -0.5f32, y: 4.0f32, z: 1.0f32 };
  const vc = vec3Cross(va, vb);
  const vn = vec3Normalize(va);
  const vq = quatMulVec3(quatFromRotationY(0.75f32), va);
  const m = mat4Mul(mat4FromTranslation({ x: 10.0f32, y: -3.0f32, z: 2.0f32 }), mat4FromRotationZ(0.5f32));
  const pt = mat4TransformPoint3(mat4Inverse(m), va);
  log.write(2, `${vc.x},${vc.y},${vc.z}|${vn.x},${vn.y},${vn.z}|${vq.x},${vq.y},${vq.z}|${pt.x},${pt.y},${pt.z}`);

  // 7. unicode_segmentation + semver + base64 + hex + sha2 + crc32fast + url
  const ut = "e\u{0301} A\u{0308} Hello, world! Next?";
  const ws = words(ut);
  let wJoin = "";
  for (const i of range(0, ws.length)) {
    if (i > 0) { wJoin = `${wJoin}|`; }
    wJoin = `${wJoin}${ws[i]}`;
  }
  log.write(2, `${graphemeCount(ut)}|${wJoin}`);

  const sv = parseSv("2.4.1-alpha.3+build9");
  let svS = "";
  switch (sv.kind) {
    case "ok": svS = `${sv.value.major}.${sv.value.minor}.${sv.value.patch}-${sv.value.pre}+${sv.value.build}`;
    case "err": svS = "err";
  }
  const mm = maxMatching("^1.2, <2.0", ["0.9.0", "1.2.3", "1.9.1", "2.0.0"]);
  let mmS = "";
  switch (mm.kind) { case "ok": mmS = mm.value ?? "none"; case "err": mmS = "err"; }
  log.write(2, `${svS}|${mmS}`);

  const hBytes: u8[] = [];
  for (const b of "hello oxi-bindgen!".bytes()) { hBytes.push(b); }
  const b1 = encodeStandard(hBytes);
  const b2 = encodeUrlSafe([255u8, 0u8, 254u8, 171u8]);
  const hx = hexEnc([222u8, 173u8, 190u8, 239u8]);
  const sBytes: u8[] = [];
  for (const b of "oxiscript-8n".bytes()) { sBytes.push(b); }
  const crcBytes: u8[] = [];
  for (const b of "123456789".bytes()) { crcBytes.push(b); }
  log.write(2, `${b1}|${b2}|${hx}|${sha256Hex(sBytes)}|${sha512Hex(sBytes)}|${crcHash(crcBytes)}`);

  const u = parseUrl("https://oxi.dev:8443/a/b?k=v1&x=2#frag");
  let uS = "";
  switch (u.kind) { case "ok": uS = `${u.value.host}:${u.value.port ?? 0u16}:${u.value.path}:${u.value.fragment ?? ""}`; case "err": uS = "err"; }
  const qp = queryPairs("https://oxi.dev/p?a=1&b=two");
  let qpS = "";
  switch (qp.kind) { case "ok": qpS = `${qp.value.length}:${qp.value[1].key}=${qp.value[1].value}`; case "err": qpS = "err"; }
  log.write(2, `${uS}|${unwrapStr(joinUrl("https://oxi.dev/dir/page.html", "../other?q=1"))}|${qpS}`);
}

function unwrapBytes(r: Result<u8[], string>): u8[] {
  switch (r.kind) { case "ok": return r.value; case "err": return []; }
}
function unwrapImg(r: Result<DynImage, string>): DynImage {
  switch (r.kind) { case "ok": return r.value; case "err": return r.value; } // test helper expects Ok
}
"#;
    // Wait: fix unwrapImg fallback without Err value reference (`r.value` in `case "err"` is a type error in OxiScript!)
    let fixed_src = src.replace(
        "function unwrapImg(r: Result<DynImage, string>): DynImage {\n  switch (r.kind) { case \"ok\": return r.value; case \"err\": return r.value; } // test helper expects Ok\n}",
        "function unwrapImg(r: Result<DynImage, string>): DynImage {\n  switch (r.kind) {\n    case \"ok\": return r.value;\n    case \"err\":\n      switch (DynImage.fromRgba(1u32, 1u32, [0u8, 0u8, 0u8, 255u8])) {\n        case \"ok\": return _; // fallback\n      }\n  }\n}",
    );
    // Actually cleanest helper uses inline switch! Let's write a helper `emptyImg()` returning 1x1 cleanly:
    let clean_src = src.replace(
        "function unwrapImg(r: Result<DynImage, string>): DynImage {\n  switch (r.kind) { case \"ok\": return r.value; case \"err\": return r.value; } // test helper expects Ok\n}",
        "function unwrapImg(r: Result<DynImage, string>): DynImage {\n  switch (r.kind) {\n    case \"ok\": return r.value;\n    case \"err\": return DynImage.fromRgba(1u32, 1u32, [0u8, 0u8, 0u8, 255u8]) as DynImage;\n  }\n}",
    );
    let _ = (fixed_src, clean_src);
    let final_src = src.replace(
        "const jpgDec = unwrapImg(DynImage.fromJpeg(jpgB));\n      const gifDec = unwrapImg(DynImage.fromGif(gifB));\n      const bmpDec = unwrapImg(DynImage.fromBmp(bmpB));",
        "let jW = 0u32; let gH = 0u32; let bW = 0u32;\n      switch (DynImage.fromJpeg(jpgB)) { case \"ok\": jW = _.width(); _.deinit(); case \"err\": jW = 0u32; }\n      switch (DynImage.fromGif(gifB)) { case \"ok\": gH = _.height(); _.deinit(); case \"err\": gH = 0u32; }\n      switch (DynImage.fromBmp(bmpB)) { case \"ok\": bW = _.width(); _.deinit(); case \"err\": bW = 0u32; }",
    )
    .replace(
        "|${jpgDec.width()}x${gifDec.height()}x${bmpDec.width()}|",
        "|${jW}x${gH}x${bW}|",
    )
    .replace(
        "      bmpDec.deinit();\n      gifDec.deinit();\n      jpgDec.deinit();\n",
        "",
    )
    .replace(
        "function unwrapImg(r: Result<DynImage, string>): DynImage {\n  switch (r.kind) { case \"ok\": return r.value; case \"err\": return r.value; } // test helper expects Ok\n}\n",
        "",
    )
    // Wait: OxiScript doesn't have implicit `_` in switch arm! Give explicit binding variables cleanly:
    .replace(
        "switch (DynImage.fromJpeg(jpgB)) { case \"ok\": jW = _.width(); _.deinit(); case \"err\": jW = 0u32; }\n      switch (DynImage.fromGif(gifB)) { case \"ok\": gH = _.height(); _.deinit(); case \"err\": gH = 0u32; }\n      switch (DynImage.fromBmp(bmpB)) { case \"ok\": bW = _.width(); _.deinit(); case \"err\": bW = 0u32; }",
        "const rj = DynImage.fromJpeg(jpgB); switch (rj.kind) { case \"ok\": jW = rj.value.width(); rj.value.deinit(); case \"err\": jW = 0u32; }\n      const rg = DynImage.fromGif(gifB); switch (rg.kind) { case \"ok\": gH = rg.value.height(); rg.value.deinit(); case \"err\": gH = 0u32; }\n      const rb = DynImage.fromBmp(bmpB); switch (rb.kind) { case \"ok\": bW = rb.value.width(); rb.value.deinit(); case \"err\": bW = 0u32; }",
    );

    let want = vec![
        format!("{}|{}", hex_mod::encode(&native_zlib), hex_mod::encode(&native_zlib)),
        "30".to_string(),
        format!("{native_rx_all}|3"),
        "rx_live=0".to_string(),
        native_pretty.replace('\n', "\\x0a"),
        format!("{native_sj_str}|{native_sj_keys}|true|true"),
        "std_eq=true".to_string(),
        "{\"host\":\"localhost\",\"port\":8080,\"tls\":true,\"tags\":[\"a\",\"b\"]}".to_string(),
        format!(
            "{native_jiff_tz}|{}-{}-{}T{}:{}|{native_jiff_add}|{native_jiff_diff}|{native_jiff_rfc}|{native_jiff_dadd}|true",
            native_jiff_parts.year,
            native_jiff_parts.month,
            native_jiff_parts.day,
            native_jiff_parts.hour,
            native_jiff_parts.minute
        ),
        format!(
            "{}|{}|{}|{}x{}x{}|8x8:256",
            crc32_mod::hash(&native_png),
            crc32_mod::hash(&native_resized.to_rgba()),
            crc32_mod::hash(&native_blurred.to_rgba()),
            native_jpg_dec.width(),
            native_gif_dec.height(),
            native_bmp_dec.width()
        ),
        "img_live=0".to_string(),
        format!(
            "{},{},{}|{},{},{}|{},{},{}|{},{},{}",
            native_cross.x,
            native_cross.y,
            native_cross.z,
            native_norm.x,
            native_norm.y,
            native_norm.z,
            native_qrot.x,
            native_qrot.y,
            native_qrot.z,
            native_pt.x,
            native_pt.y,
            native_pt.z
        ),
        format!("{native_gc}|{native_words}"),
        format!(
            "{}.{}.{}-{}+{}|{native_sv_max}",
            native_sv.major, native_sv.minor, native_sv.patch, native_sv.pre, native_sv.build
        ),
        format!("{native_b64}|{native_b64u}|{native_hex}|{native_sha256}|{native_sha512}|{native_crc}"),
        format!(
            "{}:{}:{}:{}|{native_url_join}|2:b=two",
            native_url.host,
            native_url.port.unwrap_or(0),
            native_url.path,
            native_url.fragment.as_deref().unwrap_or("")
        ),
    ];

    for target in [Target::Device, Target::Web, Target::Server] {
        let got = run_log_target(&final_src, target);
        assert_eq!(got, want, "differential mismatch for target {target:?}");
    }
}

#[test]
fn callbacks_generics_user_types_and_borrow_guards() {
    let src = r#"
import { Log } from "host:log";
import { sortBy, binarySearchBy, filterBy, clampValI32, clampValF64, visitI32, visitStrings, IntBag } from "rust:oxi_algo";

struct UserScore implements Eq {
  name: string;
  pts: i32;
}

class BoxedRank {
  label: string;
  rank: i32;
  constructor(label: string, rank: i32) {
    this.label = label;
    this.rank = rank;
  }
}

export function main(log: Log): void {
  // 1. Generic over user struct
  const items: UserScore[] = [
    { name: "c", pts: 10 },
    { name: "a", pts: 30 },
    { name: "b", pts: 20 },
  ];
  const sorted = sortBy<UserScore>(items, (x: UserScore, y: UserScore): i32 => y.pts - x.pts);
  log.write(2, `${sorted[0].name}:${sorted[1].name}:${sorted[2].name}`);

  // binarySearchBy on ascending-by-pts copy
  const asc = sortBy<UserScore>(items, (x: UserScore, y: UserScore): i32 => x.pts - y.pts);
  const foundIdx = binarySearchBy<UserScore>(asc, (u: UserScore): i32 => u.pts - 20);
  log.write(2, `bsearch=${asc[foundIdx].name}`);

  // filterBy on user class
  const nodes: BoxedRank[] = [
    new BoxedRank("n1", 1),
    new BoxedRank("n2", 5),
    new BoxedRank("n3", 9),
  ];
  const big = filterBy<BoxedRank>(nodes, (n: BoxedRank): bool => n.rank >= 5);
  const sortedNodes = sortBy<BoxedRank>(big, (a: BoxedRank, b: BoxedRank): i32 => b.rank - a.rank);
  log.write(2, `${sortedNodes[0].label},${sortedNodes[1].label}`);

  // 2. Monomorphized Rust generic + visitors
  log.write(2, `${clampValI32(99, 0, 10)}|${clampValF64(-1.5, 0.0, 2.0)}`);
  let sum = 0;
  const vCount = visitI32([10, 20, 30, 40], (x: i32): bool => { sum = sum + x; return x < 20; });
  log.write(2, `visit_i32=${vCount}:${sum}`);
  let sLog = "";
  const sCount = visitStrings(["aa", "bbb", "cccc"], (s: string, idx: i32): bool => {
    sLog = `${sLog}${idx}:${s};`;
    return s !== "bbb";
  });
  log.write(2, `visit_str=${sCount}:${sLog}`);

  // 3. Callback capturing an object + deferred deinit while Rust holds &self
  const held = new IntBag();
  held.push(42);
  const targetBag = new IntBag();
  targetBag.push(1);
  targetBag.push(2);
  targetBag.push(3);
  const visited = targetBag.forEach((v: i32): bool => {
    const captureRead = held.len();
    if (v === 2) {
      targetBag.deinit(); // deferred until forEach exits Rust's `&self`!
    }
    return captureRead > 0 && v < 3;
  });
  held.deinit();
  log.write(2, `deferred=${visited}:live=${IntBag.liveHandles()}`);
}

@host export function cb_panic_sort(): i32 {
  const xs: i32[] = [3, 1, 2];
  const out = sortBy<i32>(xs, (a: i32, b: i32): i32 => a / 0);
  return out[0];
}

@host export function cb_reentrant_mut_trap(): i32 {
  const bag = new IntBag();
  bag.push(1);
  bag.mutateEach((v: i32): i32 => {
    bag.push(v + 1);
    return v;
  });
  return bag.len();
}
"#;
    let mut p = run_prog(src);
    assert_eq!(
        p.log(),
        vec![
            "a:b:c",
            "bsearch=b",
            "n3,n2",
            "10|0",
            "visit_i32=2:30",
            "visit_str=2:0:aa;1:bbb;",
            "deferred=3:live=0",
        ]
    );

    // Callback traps cleanly on divide-by-zero inside comparator and recovers on restart.
    let e = p.call_err("cb_panic_sort", &[]);
    assert_eq!(trap_kind(&e), Some(TrapKind::DivByZero));
    assert!(p.rt.is_poisoned());
    p.rt.restart().expect("restart after callback trap");

    // Re-entrant `&mut self` mutation from inside callback traps cleanly (`TrapKind::Panic`).
    let e2 = p.call_err("cb_reentrant_mut_trap", &[]);
    assert_eq!(trap_kind(&e2), Some(TrapKind::Panic));
    p.rt.restart().expect("restart after re-entrancy trap");
    p.finish();
}

#[test]
fn handles_deinit_no_leak_and_flat_memory_and_debug_poisoning() {
    let src = r#"
import { Log } from "host:log";
import { CompiledRegex } from "rust:regex";
import { JsonValue } from "rust:serde_json";
import { DynImage } from "rust:image";
import { IntBag } from "rust:oxi_algo";

@host export function alloc_and_drop_round(n: i32): i32 {
  const px: u8[] = [10u8, 20u8, 30u8, 255u8, 40u8, 50u8, 60u8, 255u8, 70u8, 80u8, 90u8, 255u8, 1u8, 2u8, 3u8, 255u8];
  for (const i of range(0, n)) {
    switch (CompiledRegex.compileNew("[a-z]+")) {
      case "ok": const r = _; // replaced below
      case "err": {}
    }
  }
  return 0;
}

export function main(log: Log): void {
  log.write(2, "ready");
}
"#;
    let clean_src = src.replace(
        r#"    switch (CompiledRegex.compileNew("[a-z]+")) {
      case "ok": const r = _; // replaced below
      case "err": {}
    }"#,
        r#"    const rxR = CompiledRegex.compileNew("[a-z]+");
    switch (rxR.kind) {
      case "ok": rxR.value.deinit();
      case "err": {}
    }
    const jR = JsonValue.parse("{\"k\":[1,2,3]}");
    switch (jR.kind) {
      case "ok": jR.value.deinit();
      case "err": {}
    }
    const imR = DynImage.fromRgba(2u32, 2u32, px);
    switch (imR.kind) {
      case "ok": imR.value.deinit();
      case "err": {}
    }
    const b = new IntBag();
    b.push(i);
    b.deinit();"#,
    )
    .replace(
        "  return 0;\n}",
        "  return CompiledRegex.liveHandles() + JsonValue.liveHandles() + DynImage.liveHandles() + IntBag.liveHandles();\n}",
    );

    // Run under BOTH release and debug bridge blobs!
    for wasm in [compile_target(&clean_src, Target::Device), compile_debug_crates(&clean_src)] {
        let mut p = Prog::from_wasm_limits(
            wasm,
            Limits {
                fuel_per_call: 4_000_000_000,
                ..Default::default()
            },
        );
        // Warmup
        assert_eq!(p.call("alloc_and_drop_round", &[Value::I32(25)]), vec![Value::I32(0)]);
        let pages_warm = p.rt.memory_pages();
        let objs_warm = p.rt.live_objects().unwrap();
        // Loop 4x with 25 full allocate+deinit cycles each -> zero live handle leaks & plateaued pages.
        for _ in 0..4 {
            assert_eq!(p.call("alloc_and_drop_round", &[Value::I32(25)]), vec![Value::I32(0)]);
        }
        assert_eq!(p.rt.live_objects().unwrap(), objs_warm);
        assert_eq!(
            p.rt.memory_pages(),
            pages_warm,
            "memory pages grew across repeated handle cycles ({pages_warm} -> {})",
            p.rt.memory_pages()
        );
        p.finish();
    }
}

#[test]
fn large_data_determinism_and_fuel_measurement() {
    let large_src = r#"
import { Log } from "host:log";
import { zlibCompress, zlibDecompress } from "rust:miniz";
import { sha256Hex } from "rust:sha2";
import { DynImage } from "rust:image";
import { sortBy } from "rust:oxi_algo";

export function main(log: Log): void {
  // 50 KiB compressible payload + sha256
  const big: u8[] = [];
  for (const i of range(0, 50000)) {
    big.push(((i * 7 + (i / 13)) % 251) as u8);
  }
  const z = zlibCompress(big, 6);
  const back = zlibDecompress(z, 100000);
  let backLen = 0;
  switch (back.kind) { case "ok": backLen = back.value.length; case "err": backLen = -1; }
  log.write(2, `z=${z.length}:${backLen}:${sha256Hex(big)}`);

  // 48x48 image encode/decode/blur
  const rgba: u8[] = [];
  for (const i of range(0, 48 * 48 * 4)) {
    rgba.push(((i * 19) % 256) as u8);
  }
  const imR = DynImage.fromRgba(48u32, 48u32, rgba);
  switch (imR.kind) {
    case "ok":
      const im = imR.value;
      const bl = im.blur(1.5f32);
      const png = bl.toPng();
      switch (png.kind) {
        case "ok": log.write(2, `img=${png.value.length}:${sha256Hex(png.value)}`);
        case "err": log.write(2, "png-err");
      }
      bl.deinit();
      im.deinit();
    case "err": log.write(2, "im-err");
  }

  // 400-element callback sortBy
  const nums: i32[] = [];
  for (const i of range(0, 400)) {
    nums.push((400 - i) * 17 % 97);
  }
  const s = sortBy<i32>(nums, (a: i32, b: i32): i32 => a - b);
  log.write(2, `sort=${s[0]}:${s[399]}`);
}
"#;
    let mut p1 = run_prog_target(large_src, Target::Server);
    let f1 = p1.rt.last_fuel_used();
    let l1 = p1.log();
    p1.finish();

    let mut p2 = run_prog_target(large_src, Target::Server);
    let f2 = p2.rt.last_fuel_used();
    let l2 = p2.log();
    p2.finish();

    assert_eq!(l1, l2);
    assert_eq!(f1, f2, "execution fuel must be deterministic across fresh instances");

    // Measure boundary call overhead for simple scalar function `noopAdd(a, b)`
    let bench_src = r#"
import { Log } from "host:log";
import { noopAdd } from "rust:oxi_algo";

function localAdd(a: i32, b: i32): i32 {
  return a +% b;
}

@host export function bench_local(n: i32): i32 {
  let acc = 0;
  for (const i of range(0, n)) {
    acc = localAdd(acc, i);
  }
  return acc;
}

@host export function bench_rust_boundary(n: i32): i32 {
  let acc = 0;
  for (const i of range(0, n)) {
    acc = noopAdd(acc, i);
  }
  return acc;
}

@host export function bench_one(): i32 {
  return noopAdd(40, 2);
}

export function main(log: Log): void {
  log.write(2, "ok");
}
"#;
    let bench_wasm = compile_target(bench_src, Target::Server);
    let mut bp = run_prog_target(bench_src, Target::Server);
    let _ = bp.call("bench_one", &[]);
    let one_fuel = bp.rt.last_fuel_used();
    let _ = bp.call("bench_local", &[Value::I32(1000)]);
    let local_1000 = bp.rt.last_fuel_used();
    let _ = bp.call("bench_rust_boundary", &[Value::I32(1000)]);
    let rust_1000 = bp.rt.last_fuel_used();
    let per_call_overhead = (rust_1000.saturating_sub(local_1000)) / 1000;
    bp.finish();

    eprintln!(
        "8.N boundary overhead measurement: module_bytes={}, one_noop_add_fuel={one_fuel}, \
         local_1000_fuel={local_1000}, rust_boundary_1000_fuel={rust_1000}, \
         extra_fuel_per_call={per_call_overhead}",
        bench_wasm.len()
    );
    // Sanity check: simple scalar boundary call adds a small bounded overhead (< 100 wasmi instructions).
    assert!(per_call_overhead < 100, "unexpectedly high boundary overhead: {per_call_overhead}");
}
