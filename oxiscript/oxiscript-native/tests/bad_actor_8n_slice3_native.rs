#![allow(clippy::needless_raw_string_hashes)]
//! BAD ACTOR 8.N slice 3, determinism of linked Rust code across executors: the same module with the
//! full bridge blob (and its `trunc_sat` polyfills) runs under wasmi and as a w2c2 native executable;
//! glam (f32 math incl. NaN and normalise of zero), jiff (bundled tzdb), sha2, crc32fast, url, image
//! (blur and resize: float kernels), semver, unicode-segmentation and regex must give identical
//! transcripts, traps included. Report: docs/stages/8.N/bad-actor-slice3.md.
//!
//! Needs the w2c2 toolchain (`OXI_W2C2_SRC`); without it the test SKIPS loudly (not gate evidence).
//! `OXI_REQUIRE_W2C2=1` turns a missing toolchain into a failure.

use oxiscript_native::{build_exe, compare, run_native, run_reference, Arg, BuildOptions, Call, Script, Toolchain};

fn toolchain() -> Option<Toolchain> {
    if std::env::var("OXI_NATIVE_HOST_LIB").is_err() {
        let _ = std::process::Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
            .args(["build", "-p", "oxiscript-native-host"])
            .status();
    }
    match Toolchain::discover() {
        Ok(t) => Some(t),
        Err(e) => {
            assert!(std::env::var("OXI_REQUIRE_W2C2").is_err(), "OXI_REQUIRE_W2C2 is set but the toolchain is missing: {e}");
            eprintln!("SKIPPED (not gate evidence): w2c2 toolchain unavailable: {e}");
            None
        }
    }
}

const CRATES: &[&str] = &["glam", "jiff", "sha2", "crc32fast", "url", "image", "semver", "unicode_segmentation", "regex"];

fn compile(src: &str) -> Vec<u8> {
    oxiscript_lower::compile_source(
        src,
        &oxiscript_native_host::provided_interfaces(),
        &oxiscript_lower::Options {
            runtime: oxiscript_wasm::RuntimeMode::Linked,
            rust: oxiscript_check::RustPolicy::allow(CRATES.iter().copied()),
            instrument_fuel: true,
            ..oxiscript_lower::Options::default()
        },
    )
    .unwrap_or_else(|e| panic!("compile failed: {e}"))
}

const SRC: &str = r#"
import { Log } from "host:log";
import { Vec3, vec3Cross, vec3Normalize, vec3Dot } from "rust:glam";
import { sha256Hex } from "rust:sha2";
import { hash } from "rust:crc32fast";
import { convertTz, addSeconds, weekdayIso } from "rust:jiff";
import { join } from "rust:url";
import { DynImage } from "rust:image";
import { compare } from "rust:semver";
import { graphemeCount } from "rust:unicode_segmentation";
import { CompiledRegex } from "rust:regex";

function rs(r: Result<string, string>): string {
  switch (r.kind) {
    case "ok":
      return r.value;
    case "err":
      return `E:${r.error}`;
  }
}

@host export function glamStep(x: f32, y: f32, z: f32): f32 {
  const a: Vec3 = { x: x, y: y, z: z };
  const b: Vec3 = { x: 0.3f32, y: -1.7f32, z: 2.9f32 };
  const c = vec3Normalize(vec3Cross(a, b));
  return vec3Dot(c, a) + c.x * 1000.0f32 + c.y * 10.0f32 + c.z;
}

@host export function imageSum(w: u32, h: u32, sigma: f32): u32 {
  const px: u8[] = [];
  for (const i of range(0, (w * h * 4u32) as i32)) {
    px.push(((i * 37 + 11) % 251) as u8);
  }
  const r = DynImage.fromRgba(w, h, px);
  switch (r.kind) {
    case "err":
      return 0u32;
    case "ok":
      const img = r.value;
      const bl = img.blur(sigma);
      const rz = bl.resizeExact(w + 3u32, h + 1u32);
      const out = rz.toRgba();
      const s = hash(out);
      rz.deinit();
      bl.deinit();
      img.deinit();
      return s;
  }
}

export function main(log: Log): void {
  log.write(2, `glam ${glamStep(1.0f32, 2.0f32, 3.0f32)}`);
  log.write(2, `sha ${sha256Hex([1u8, 2u8, 3u8, 250u8])}`);
  log.write(2, `tz ${rs(convertTz("2026-03-29T00:59:59Z", "Europe/Warsaw"))}`);
  log.write(2, `tz2 ${rs(convertTz("2026-10-25T00:30:00Z", "America/New_York"))}`);
  log.write(2, `add ${rs(addSeconds("2026-12-31T23:59:59Z", 86400i64 * 366i64))}`);
  const wd = weekdayIso("2026-12-09");
  switch (wd.kind) {
    case "ok":
      log.write(2, `wd ${wd.value}`);
    case "err":
      log.write(2, `wd E:${wd.error}`);
  }
  log.write(2, `url ${rs(join("https://ex.ample/a/b/c?q=1#f", "../%7Ex/./y?z=\u{e9}"))}`);
  const cmp = compare("1.2.3-alpha.10", "1.2.3-alpha.9");
  switch (cmp.kind) {
    case "ok":
      log.write(2, `semver ${cmp.value}`);
    case "err":
      log.write(2, `semver E:${cmp.error}`);
  }
  log.write(2, `graph ${graphemeCount("e\u{301}\u{1F468}\u{200d}\u{1F469}\u{200d}\u{1F467}x")}`);
  const re = CompiledRegex.compileNew("(\\w+)@(\\w+)\\.pl");
  switch (re.kind) {
    case "ok":
      log.write(2, `rx ${re.value.findAll("a@b.pl, x@yy.pl; zz@q.com").length}`);
      re.value.deinit();
    case "err":
      log.write(2, `rx E:${re.error}`);
  }
}
"#;

#[test]
fn ba_8n3_rust_crates_identical_under_wasmi_and_w2c2() {
    let Some(tc) = toolchain() else { return };
    let wasm = compile(SRC);
    // fuel: on, like wasmi (BA-2b2r2-14): with the default `fuel: off` a call that runs out of fuel on wasmi runs on natively
    let exe = build_exe(&tc, &wasm, &BuildOptions { fuel: true, ..BuildOptions::default() }).unwrap_or_else(|e| panic!("native build failed: {e}"));
    let nan = Arg::f32(f32::NAN);
    let calls: Vec<(&str, Vec<Arg>)> = vec![
        ("glamStep", vec![Arg::f32(1.0), Arg::f32(2.0), Arg::f32(3.0)]),
        ("glamStep", vec![Arg::f32(0.0), Arg::f32(0.0), Arg::f32(0.0)]),
        ("glamStep", vec![nan, Arg::f32(1.0), Arg::f32(-0.0)]),
        ("glamStep", vec![Arg::f32(1e30), Arg::f32(-1e-30), Arg::f32(3.5e-38)]),
        ("imageSum", vec![Arg::i32(7), Arg::i32(5), Arg::f32(1.3)]),
        ("imageSum", vec![Arg::i32(16), Arg::i32(9), Arg::f32(0.0)]),
        ("imageSum", vec![Arg::i32(3), Arg::i32(3), Arg::f32(f32::NAN)]),
    ];
    let script = Script {
        calls: calls.iter().map(|(n, a)| Call { name: (*n).to_string(), args: a.clone() }).collect(),
        ..Script::default()
    };
    let r = run_reference(&wasm, &script).unwrap_or_else(|e| panic!("reference: {e}"));
    let n = run_native(&exe.path, &script).unwrap_or_else(|e| panic!("native: {e}"));
    if let Err(e) = compare(&r, &n.lines) {
        panic!("wasmi and w2c2 differ: {e}\n--- wasmi ---\n{}\n--- native ---\n{}", r.join("\n"), n.lines.join("\n"));
    }
    assert!(r.iter().any(|l| l.contains("tz ")), "transcript has the log lines: {r:?}");
}
