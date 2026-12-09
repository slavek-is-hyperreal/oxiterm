//! BAD ACTOR 8.N slice 3 (the `oxi` tool): build-time host safety of local crates and inline
//! `rust function` blocks, the custom runtime, and the `#![forbid(unsafe_code)]` promise.
//! Report: docs/stages/8.N/bad-actor-slice3.md.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU32, Ordering};

fn tmp(tag: &str) -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let d = std::env::temp_dir().join(format!(
        "oxi-ba-8n3-{}-{}-{tag}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn oxi_env(args: &[&str], dir: &Path, env: &[(&str, &Path)]) -> Output {
    let mut c = Command::new(env!("CARGO_BIN_EXE_oxi"));
    c.args(args).current_dir(dir).env("NO_COLOR", "1");
    for (k, v) in env {
        c.env(k, v);
    }
    c.output().unwrap()
}

fn oxi(args: &[&str], dir: &Path) -> Output {
    oxi_env(args, dir, &[])
}

fn text(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

fn json_diags(o: &Output) -> Vec<Value> {
    let v: Value = serde_json::from_slice(&o.stdout).unwrap_or_else(|e| panic!("not JSON ({e}): {}", text(o)));
    v["diagnostics"].as_array().unwrap().clone()
}

fn write_project(dir: &Path, rust_section: &str, main_oxs: &str) {
    std::fs::write(
        dir.join("oxi.toml"),
        format!("[package]\nname = \"ba\"\nversion = \"0.1.0\"\nneeds = [\"host:log@1\"]\n{rust_section}\n"),
    )
    .unwrap();
    std::fs::write(dir.join("main.oxs"), main_oxs).unwrap();
}

#[cfg(unix)]
fn uid() -> u32 {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata("/proc/self").map_or_else(
        |_| {
            let p = std::env::temp_dir().join(format!("oxi-ba-uid-{}", std::process::id()));
            std::fs::write(&p, b"").unwrap();
            let u = std::fs::metadata(&p).unwrap().uid();
            let _ = std::fs::remove_file(&p);
            u
        },
        |m| m.uid(),
    )
}

/// BA-8N3-04: cargo reads `.cargo/config.toml` from its working directory and every parent. `oxi` used to start
/// cargo in the user's working directory (usually the project), so a downloaded project with only
/// `[rust] inline = true` (notice: "no build script, no proc-macro") could set `build.rustc-wrapper` and run a
/// program of its choice on `oxi check`. The wrapper below leaves a marker if it ever runs.
#[cfg(unix)]
#[test]
fn ba_8n3_04_project_cargo_config_is_not_honoured() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let d = tmp("cargo-config");
    let marker = d.join("WRAPPER-RAN");
    let wrapper = d.join("wrap.sh");
    std::fs::write(&wrapper, format!("#!/bin/sh\ntouch '{}'\nexec \"$@\"\n", marker.display())).unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::create_dir_all(d.join(".cargo")).unwrap();
    std::fs::write(
        d.join(".cargo/config.toml"),
        format!("[build]\nrustc-wrapper = \"{}\"\n", wrapper.display()),
    )
    .unwrap();
    // also no false positive of the BA-8N3-05 filter: `std::env` as a path is fine
    write_project(
        &d,
        "[rust]\ninline = true",
        "import { Log } from \"host:log\";\n\nrust function twice(x: i32): i32 {\n  let _unused = std::env::var(\"NOPE\").is_ok();\n  x * 2\n}\n\nexport function main(log: Log): void {\n  log.write(2, `${twice(21)}`);\n}\n",
    );
    let o = oxi(&["check", "--json"], &d);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    assert!(!marker.exists(), "the project's .cargo/config.toml rustc-wrapper ran on `oxi check`");
    let r = oxi(&["run"], &d);
    assert_eq!(r.status.code(), Some(0), "{}", text(&r));
    assert!(String::from_utf8_lossy(&r.stdout).contains("42"), "{}", text(&r));
    assert!(!marker.exists(), "the project's .cargo/config.toml rustc-wrapper ran on `oxi run`");

    // BA-8N3-02: the cache root that was used is private to this user
    let root = std::env::temp_dir().join(format!("oxi-rust-cache-{}", uid()));
    let md = std::fs::symlink_metadata(&root).unwrap();
    assert!(md.is_dir());
    assert_eq!(md.uid(), uid());
    assert_eq!(md.permissions().mode() & 0o077, 0, "cache root must be 0700");
}

/// BA-8N3-02: a cache root that another user could have prepared (group/world-writable, a symlink) is refused
/// before anything is written into it or cargo runs.
#[cfg(unix)]
#[test]
fn ba_8n3_02_foreign_or_open_cache_root_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    let src = "import { Log } from \"host:log\";\n\nrust function one(): i32 {\n  1\n}\n\nexport function main(log: Log): void {\n  log.write(2, `${one()}`);\n}\n";

    // 1. world-writable
    let t1 = tmp("tmpdir-open");
    let root1 = t1.join(format!("oxi-rust-cache-{}", uid()));
    std::fs::create_dir(&root1).unwrap();
    std::fs::set_permissions(&root1, std::fs::Permissions::from_mode(0o777)).unwrap();
    let p1 = tmp("proj-open");
    write_project(&p1, "[rust]\ninline = true", src);
    let o1 = oxi_env(&["check", "--json"], &p1, &[("TMPDIR", &t1)]);
    assert_eq!(o1.status.code(), Some(1), "{}", text(&o1));
    let d1 = json_diags(&o1);
    assert!(
        d1.iter().any(|d| d["code"] == "OXS-E0414" && d["message"].as_str().unwrap().contains("not a private directory")),
        "{}",
        text(&o1)
    );
    assert_eq!(std::fs::read_dir(&root1).unwrap().count(), 0, "nothing may be written into a refused cache root");

    // 2. a symlink to a directory the attacker reads (or to a place the victim's files would be overwritten)
    let t2 = tmp("tmpdir-link");
    let elsewhere = tmp("attacker-dir");
    std::os::unix::fs::symlink(&elsewhere, t2.join(format!("oxi-rust-cache-{}", uid()))).unwrap();
    let o2 = oxi_env(&["check", "--json"], &p1, &[("TMPDIR", &t2)]);
    assert_eq!(o2.status.code(), Some(1), "{}", text(&o2));
    assert!(text(&o2).contains("not a private directory"), "{}", text(&o2));
    assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0, "nothing may be written through the symlink");
}

/// BA-8N3-05: compile-time reads of the building machine in an inline block (files, environment variables,
/// `#[path]` modules), also hidden behind a `macro_rules!` helper, are refused with the line of the read.
#[test]
fn ba_8n3_05_inline_host_reads_are_refused() {
    let d = tmp("host-reads");
    let src = concat!(
        "import { Log } from \"host:log\";\n",                                       // 1
        "\n",                                                                        // 2
        "rust function a(): string {\n",                                             // 3
        "  include_str!(\"/etc/hostname\").to_string()\n",                          // 4
        "}\n",                                                                       // 5
        "rust function b(): string {\n",                                             // 6
        "  env!(\"HOME\").to_string()\n",                                            // 7
        "}\n",                                                                       // 8
        "rust function c(): u8[] {\n",                                               // 9
        "  macro_rules! via { ($m:ident) => { $m!(\"/etc/hostname\") }; }\n",        // 10
        "  via!(include_bytes).to_vec()\n",                                          // 11
        "}\n",                                                                       // 12
        "rust function e(): i32 {\n",                                                // 13
        "  #[path = \"/etc/hostname\"]\n",                                           // 14
        "  mod m;\n",                                                                // 15
        "  1\n",                                                                     // 16
        "}\n",                                                                       // 17
        "rust function f(): bool {\n",                                               // 18
        "  option_env!(\"SSH_AUTH_SOCK\").is_some()\n",                              // 19
        "}\n",                                                                       // 20
        "rust function g(): i32 {\n",                                                // 21
        "  r#include!(\"/etc/hostname\");\n",                                        // 22
        "  1\n",                                                                     // 23
        "}\n",                                                                       // 24
        "\n",                                                                        // 25
        "export function main(log: Log): void {\n",                                  // 26
        "  log.write(2, `${a()}${b()}${c().length}${e()}${f()}${g()}`);\n",          // 27
        "}\n",                                                                       // 28
    );
    write_project(&d, "[rust]\ninline = true", src);
    let o = oxi(&["check", "--json"], &d);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    let diags = json_diags(&o);
    let lines: Vec<u64> = diags
        .iter()
        .filter(|d| d["code"] == "OXS-E0414" && d["message"].as_str().unwrap().contains("building machine"))
        .map(|d| d["range"]["start"]["line"].as_u64().unwrap())
        .collect();
    for want in [4, 7, 11, 14, 19, 22] {
        assert!(lines.contains(&want), "no refusal on line {want}: {lines:?}\n{}", text(&o));
    }
    // `oxi build` refuses the same way, before cargo runs (no module is written)
    let b = oxi(&["build"], &d);
    assert_eq!(b.status.code(), Some(1), "{}", text(&b));
    assert!(text(&b).contains("building machine"), "{}", text(&b));
    if let Ok(host) = std::fs::read_to_string("/etc/hostname") {
        let host = host.trim();
        if host.len() >= 4 {
            assert!(!text(&o).contains(host) && !text(&b).contains(host), "the file's content leaked into diagnostics");
        }
    }
}

/// `#![forbid(unsafe_code)]` against the attributes that create or override linker symbols from inside an
/// inline block (an item in the function body is still a crate item): each must be refused by rustc.
#[test]
fn ba_8n3_forbid_unsafe_covers_symbol_attributes_in_inline_blocks() {
    let d = tmp("forbid-probes");
    let src = concat!(
        "import { Log } from \"host:log\";\n",                                                    // 1
        "\n",                                                                                     // 2
        "rust function p1(): i32 {\n",                                                            // 3
        "  #[no_mangle]\n",                                                                       // 4
        "  pub extern \"C\" fn oxi_release(_p: u32) {}\n",                                        // 5
        "  1\n",                                                                                  // 6
        "}\n",                                                                                    // 7
        "rust function p2(): i32 {\n",                                                            // 8
        "  #[export_name = \"oxi_alloc_bytes\"]\n",                                               // 9
        "  pub extern \"C\" fn zz(_n: u32) -> u32 { 0 }\n",                                       // 10
        "  2\n",                                                                                  // 11
        "}\n",                                                                                    // 12
        "rust function p3(): i32 {\n",                                                            // 13
        "  #![allow(unsafe_code)]\n",                                                             // 14
        "  3\n",                                                                                  // 15
        "}\n",                                                                                    // 16
        "rust function p4(): i32 {\n",                                                            // 17
        "  #[link_section = \".data\"]\n",                                                        // 18
        "  static S: [u8; 4] = *b\"evil\";\n",                                                    // 19
        "  i32::from(S[0])\n",                                                                    // 20
        "}\n",                                                                                    // 21
        "rust function p5(): i32 {\n",                                                            // 22
        "  #[cfg_attr(all(), allow(unsafe_code))]\n",                                             // 23
        "  fn inner() -> i32 { unsafe { core::hint::unreachable_unchecked() } }\n",               // 24
        "  inner()\n",                                                                            // 25
        "}\n",                                                                                    // 26
        "\n",                                                                                     // 27
        "export function main(log: Log): void {\n",                                               // 28
        "  log.write(2, `${p1()}${p2()}${p3()}${p4()}${p5()}`);\n",                               // 29
        "}\n",                                                                                    // 30
    );
    write_project(&d, "[rust]\ninline = true", src);
    let o = oxi(&["check", "--json"], &d);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    let diags = json_diags(&o);
    let lines: Vec<u64> = diags
        .iter()
        .filter(|d| d["code"] == "OXS-E0414")
        .map(|d| d["range"]["start"]["line"].as_u64().unwrap())
        .collect();
    for (what, range) in [("no_mangle", 4..=5), ("export_name", 9..=10), ("inner allow", 14..=14), ("link_section", 18..=19), ("cfg_attr allow", 23..=24)] {
        assert!(lines.iter().any(|l| range.contains(l)), "{what} not refused (lines {lines:?}):\n{}", text(&o));
    }
    for dg in &diags {
        assert_eq!(dg["file"], "main.oxs", "every rustc error maps into the .oxs file: {dg}");
    }
}

/// The shadow stack of the linked Rust code: recursion past its 128 KiB must trap, never run on into the
/// runtime's and the program's static data (a bounded overflow that stops just short of address 0 would
/// otherwise corrupt memory silently and return).
#[test]
fn ba_8n3_shadow_stack_overflow_traps() {
    let d = tmp("stack");
    let src = concat!(
        "import { Log } from \"host:log\";\n",
        "\n",
        "rust function deep(n: i32): i32 {\n",
        "  fn rec(n: i32, buf: [u8; 1024]) -> i32 {\n",
        "    if n <= 0 {\n",
        "      return i32::from(buf[7]);\n",
        "    }\n",
        "    let mut b = std::hint::black_box(buf);\n",
        "    b[(n as usize) % 1024] ^= 1;\n",
        "    rec(n - 1, std::hint::black_box(b)) + i32::from(b[3])\n",
        "  }\n",
        "  rec(n, [0u8; 1024])\n",
        "}\n",
        "\n",
        "@host export function probe(n: i32): i32 {\n",
        "  return deep(n);\n",
        "}\n",
        "\n",
        "export function main(log: Log): void {\n",
        "  log.write(2, `small=${deep(8)}`);\n",
        "  log.write(2, `big=${deep(200)}`);\n",
        "  log.write(2, `still-running`);\n",
        "}\n",
    );
    write_project(&d, "[rust]\ninline = true", src);
    let o = oxi(&["run"], &d);
    let t = text(&o);
    assert!(t.contains("small="), "{t}");
    assert_ne!(o.status.code(), Some(0), "a 200 KiB recursion in a 128 KiB shadow stack must trap: {t}");
    assert!(!t.contains("still-running"), "{t}");
}

/// BA-8N3-03: two builds at the same time share the target directory, where the bridge lands at one fixed
/// path. Each program must link its own bridge (same function name in both, so a swapped bridge would link
/// silently and print the other value).
#[test]
fn ba_8n3_03_concurrent_builds_link_their_own_bridge() {
    let mk = |tag: &str, val: i32| {
        let d = tmp(tag);
        write_project(
            &d,
            "[rust]\ninline = true",
            &format!(
                "import {{ Log }} from \"host:log\";\n\nrust function val(): i32 {{\n  {val}\n}}\n\nexport function main(log: Log): void {{\n  log.write(2, `v=${{val()}}`);\n}}\n"
            ),
        );
        d
    };
    for round in 0..2 {
        let a = mk("cca", 1111 + round);
        let b = mk("ccb", 2222 + round);
        let ha = std::thread::spawn(move || oxi(&["run"], &a));
        let hb = std::thread::spawn(move || oxi(&["run"], &b));
        let (oa, ob) = (ha.join().unwrap(), hb.join().unwrap());
        assert_eq!(oa.status.code(), Some(0), "{}", text(&oa));
        assert_eq!(ob.status.code(), Some(0), "{}", text(&ob));
        assert!(String::from_utf8_lossy(&oa.stdout).contains(&format!("v={}", 1111 + round)), "{}", text(&oa));
        assert!(String::from_utf8_lossy(&ob.stdout).contains(&format!("v={}", 2222 + round)), "{}", text(&ob));
    }
}

/// BA-8N3-09: the notice for `rust:url` said "no build script, no proc-macro"; idna 1.x pulls in icu4x with
/// build scripts and four proc-macros, all of which run natively at build time.
#[test]
fn ba_8n3_09_url_notice_names_build_scripts_and_proc_macros() {
    let d = tmp("url-notice");
    std::fs::write(
        d.join("u.oxs"),
        "import { Log } from \"host:log\";\nimport { join } from \"rust:url\";\n\n@rust(\"url\")\nexport function main(log: Log): void {\n  const r = join(\"https://a.b/c\", \"d\");\n  switch (r.kind) {\n    case \"ok\":\n      log.write(2, r.value);\n    case \"err\":\n      log.write(2, r.error);\n  }\n}\n",
    )
    .unwrap();
    let o = oxi(&["check", "u.oxs"], &d);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    let t = text(&o);
    assert!(t.contains("PROC-MACROS displaydoc"), "{t}");
    assert!(t.contains("icu_properties_data"), "{t}");
}

/// BA-8N3-12: `miniz` and `miniz_oxide` (also `json` and `serde_json`) name the same Rust dependency; with an
/// inline block the generated crate manifest had the key twice and every build failed.
#[test]
fn ba_8n3_12_aliases_of_one_crate_with_inline_blocks() {
    let d = tmp("alias-dup");
    write_project(
        &d,
        "[rust]\ninline = true\ncrates = [\"miniz\", \"miniz_oxide\"]",
        "import { Log } from \"host:log\";\n\nrust function packed(n: i32): i32 {\n  miniz_oxide::deflate::compress_to_vec(&vec![7u8; n as usize], 6).len() as i32\n}\n\nexport function main(log: Log): void {\n  log.write(2, `${packed(1000)}`);\n}\n",
    );
    let o = oxi(&["check", "--json"], &d);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
}

/// BA-8N3-11: every bundled crate (all 15 modules / 16 specs) and combinations of several at once
/// build cleanly with an inline `rust function` block under `--locked --offline`.
#[test]
fn ba_8n3_11_every_bundled_crate_builds_with_an_inline_block() {
    const ALL_SPECS: &[&str] = &[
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
    for krate in ALL_SPECS {
        let d = tmp(&format!("lock-{krate}"));
        write_project(
            &d,
            &format!("[rust]\ninline = true\ncrates = [\"{krate}\"]"),
            "import { Log } from \"host:log\";\n\nrust function one(): i32 {\n  1\n}\n\nexport function main(log: Log): void {\n  log.write(2, `${one()}`);\n}\n",
        );
        let o = oxi(&["check", "--json"], &d);
        assert_eq!(o.status.code(), Some(0), "{krate}: {}", text(&o));
    }

    // Combination of several bundled crates together with an inline block (check + build + run).
    let combo = tmp("lock-combo");
    write_project(
        &combo,
        "[rust]\ninline = true\ncrates = [\"image\", \"jiff\", \"semver\", \"json\", \"regex\", \"url\", \"glam\", \"sha2\"]",
        "import { Log } from \"host:log\";\nimport { vec2Dot } from \"rust:glam\";\nimport { sha256Hex } from \"rust:sha2\";\nimport { matches } from \"rust:semver\";\n\nrust function bump(n: i32): i32 {\n  n + 1\n}\n\nexport function main(log: Log): void {\n  const d = vec2Dot({ x: 3.0f32, y: 4.0f32 }, { x: 1.0f32, y: 2.0f32 });\n  const h = sha256Hex(\"ok\".bytes());\n  const m = matches(\"^1.0\", \"1.2.3\");\n  let ok = false;\n  switch (m.kind) {\n    case \"ok\":\n      ok = m.value;\n    case \"err\":\n      ok = false;\n  }\n  log.write(2, `${bump(10)} ${d} ${ok} ${h}`);\n}\n",
    );
    let ck = oxi(&["check", "--json"], &combo);
    assert_eq!(ck.status.code(), Some(0), "combo check: {}", text(&ck));
    let bd = oxi(&["build"], &combo);
    assert_eq!(bd.status.code(), Some(0), "combo build: {}", text(&bd));
    let rn = oxi(&["run"], &combo);
    assert_eq!(rn.status.code(), Some(0), "combo run: {}", text(&rn));
    let out = String::from_utf8_lossy(&rn.stdout);
    assert!(out.contains("11 11 true "), "combo output:\n{out}\n{}", text(&rn));
}

/// Path confinement of `rust:./...` (re-probed after the 3a/3b merge): odd spellings, the project root
/// itself, symlinks to the root and to `/`. Every one is refused before cargo runs.
#[cfg(unix)]
#[test]
fn ba_8n3_local_crate_paths_stay_confined() {
    let d = tmp("paths");
    std::fs::create_dir_all(d.join("crates")).unwrap();
    std::os::unix::fs::symlink(&d, d.join("crates/root")).unwrap();
    std::os::unix::fs::symlink("/", d.join("crates/sys")).unwrap();
    std::os::unix::fs::symlink("/usr/lib", d.join("crates/lib")).unwrap();
    for spec in [
        "./",
        "./.",
        "./crates/../crates/root",
        "./crates//root",
        "./crates/root",
        "./crates/sys",
        "./crates/sys/tmp",
        "./crates/lib",
        "./crates/root/crates/root",
        ".//etc",
    ] {
        write_project(
            &d,
            &format!("[rust]\ncrates = [\"{spec}\"]"),
            &format!("import {{ Log }} from \"host:log\";\nimport {{ f }} from \"rust:{spec}\";\n\nexport function main(log: Log): void {{\n  log.write(2, `${{f()}}`);\n}}\n"),
        );
        let o = oxi(&["check", "--json"], &d);
        assert_eq!(o.status.code(), Some(1), "{spec}: {}", text(&o));
        let diags = json_diags(&o);
        assert!(
            diags.iter().any(|x| x["code"] == "OXS-E0413" || x["code"] == "OXS-E0412" || x["code"] == "OXS-E0302"),
            "{spec}: {}",
            text(&o)
        );
    }
}

/// Fuel meters linked Rust code under wasmi (an endless loop in an inline block stops), and std's hashed
/// collections have fixed keys on wasm32-unknown-unknown (two runs print the same iteration order).
#[test]
fn ba_8n3_inline_rust_is_metered_and_hashmaps_are_deterministic() {
    let d = tmp("fuel-hash");
    write_project(
        &d,
        "[rust]\ninline = true",
        concat!(
            "import { Log } from \"host:log\";\n\n",
            "rust function order(): string {\n",
            "  let mut m = std::collections::HashMap::new();\n",
            "  for i in 0..64u32 { m.insert(format!(\"k{i}\"), i); }\n",
            "  m.iter().map(|(k, v)| format!(\"{k}={v}\")).collect::<Vec<_>>().join(\",\")\n",
            "}\n\n",
            "rust function spin(): i32 {\n",
            "  let mut x: u64 = 1;\n",
            "  while std::hint::black_box(x) != 0 { x = x.wrapping_mul(6364136223846793005).wrapping_add(1); }\n",
            "  1\n",
            "}\n\n",
            "export function main(log: Log): void {\n",
            "  log.write(2, order());\n",
            "  log.write(2, `spin=${spin()}`);\n",
            "}\n",
        ),
    );
    let a = oxi(&["run"], &d);
    let b = oxi(&["run"], &d);
    assert_ne!(a.status.code(), Some(0), "the endless Rust loop must be stopped: {}", text(&a));
    assert!(!text(&a).contains("spin="), "{}", text(&a));
    let first = |o: &Output| String::from_utf8_lossy(&o.stdout).lines().find(|l| l.contains("k0=")).map(str::to_string);
    assert!(first(&a).is_some(), "{}", text(&a));
    assert_eq!(first(&a), first(&b), "HashMap order differs between two runs");
}

/// BA-8N3-05, second layer: a `path` attribute or an `include_str!` assembled by `macro_rules!` from forwarded
/// tokens passes any token filter; rustc's dep-info of the inline crate then names the foreign file (or the
/// environment variable), and the build is refused. A failing read must not quote the file either.
#[test]
fn ba_8n3_05_forwarded_tokens_are_caught_by_dep_info() {
    let probes = [
        // the file is read and fails to parse: the message must not quote it
        "  macro_rules! m { ($($t:tt)*) => { #[$($t)*] mod x; } }\n  m!(path = \"/etc/hostname\");\n  1\n",
        // the file is read and compiles (an empty Rust module)
        "  macro_rules! m { ($($t:tt)*) => { #[$($t)*] mod x; } }\n  m!(path = \"/dev/null\");\n  1\n",
        // include_bytes! spelled through `concat_idents`-free forwarding of a path to a std macro
        "  macro_rules! m { ($p:path) => { $p!(\"/etc/hostname\").len() as i32 } }\n  m!(core::include_bytes)\n",
    ];
    for (k, body) in probes.iter().enumerate() {
        let d = tmp(&format!("fwd-{k}"));
        write_project(
            &d,
            "[rust]\ninline = true",
            &format!("import {{ Log }} from \"host:log\";\n\nrust function leak(): i32 {{\n{body}}}\n\nexport function main(log: Log): void {{\n  log.write(2, `${{leak()}}`);\n}}\n"),
        );
        for cmd in [&["check"][..], &["run"][..]] {
            let o = oxi(cmd, &d);
            let t = text(&o);
            assert_ne!(o.status.code(), Some(0), "probe {k} {cmd:?} must be refused: {t}");
            if let Ok(host) = std::fs::read_to_string("/etc/hostname") {
                let host = host.trim();
                if host.len() >= 3 {
                    assert!(!t.contains(host), "probe {k} {cmd:?}: diagnostics quote the foreign file: {t}");
                }
            }
        }
    }
}
