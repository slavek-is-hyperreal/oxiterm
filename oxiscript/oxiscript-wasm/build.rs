use std::path::{Path, PathBuf};
use std::process::Command;

fn emit_rerun_dir(dir: &Path) {
    println!("cargo:rerun-if-changed={}", dir.display());
    if let Ok(entries) = std::fs::read_dir(dir) {
        let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
        paths.sort();
        for p in paths {
            if p.is_dir() {
                emit_rerun_dir(&p);
            } else {
                println!("cargo:rerun-if-changed={}", p.display());
            }
        }
    }
}

fn find_upward(start: &Path, filename: &str) -> Option<PathBuf> {
    let mut cur = Some(start);
    while let Some(d) = cur {
        let cand = d.join(filename);
        if cand.exists() {
            return Some(cand);
        }
        cur = d.parent();
    }
    None
}

fn rustc_info() -> (Option<String>, Option<String>) {
    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".to_string());
    let commit = Command::new(&rustc)
        .arg("-vV")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|s| {
            s.lines()
                .find_map(|l| l.strip_prefix("commit-hash: ").map(|h| h.trim().to_string()))
        });
    let sysroot = Command::new(&rustc)
        .args(["--print", "sysroot"])
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    (commit, sysroot)
}

fn encoded_rustflags(rc_dir: &Path, workspace_root: &Path) -> String {
    let mut flags: Vec<String> = vec![
        "-C".into(),
        "target-feature=-nontrapping-fptoint,-reference-types,-simd128,-tail-call,+bulk-memory,+sign-ext,+multivalue".into(),
        "-C".into(),
        "panic=abort".into(),
    ];

    // Remap all builder-specific paths (HOME, CARGO_HOME, registry, workspace/source dir,
    // rustc sysroot, and `/rustc/<commit-hash>`) so compiled `.wasm` artifacts are
    // reproducible and leak neither builder paths nor the rustc commit hash (BL04).
    // Note: rustc applies the LAST matching `--remap-path-prefix`, so list broad prefixes
    // first and more specific prefixes last.
    let mut add_remap = |from: &str, to: &str| {
        if !from.is_empty() {
            flags.push("--remap-path-prefix".into());
            flags.push(format!("{from}={to}"));
        }
    };

    let home = std::env::var("HOME")
        .ok()
        .or_else(|| std::env::var("USERPROFILE").ok());
    if let Some(ref h) = home {
        add_remap(h, "/h");
    }

    if let Ok(ch) = std::env::var("CARGO_HOME") {
        let ch_path = PathBuf::from(&ch);
        add_remap(&ch, "/c");
        add_remap(&ch_path.join("registry").join("src").to_string_lossy(), "/reg");
    } else if let Some(ref h) = home {
        let ch_path = PathBuf::from(h).join(".cargo");
        add_remap(&ch_path.to_string_lossy(), "/c");
        add_remap(&ch_path.join("registry").join("src").to_string_lossy(), "/reg");
    }

    add_remap(&workspace_root.to_string_lossy(), "/src");
    if let Ok(canon) = std::fs::canonicalize(workspace_root) {
        add_remap(&canon.to_string_lossy(), "/src");
    }

    add_remap(&rc_dir.to_string_lossy(), "/rc");
    if let Ok(canon) = std::fs::canonicalize(rc_dir) {
        add_remap(&canon.to_string_lossy(), "/rc");
    }

    let (commit, sysroot) = rustc_info();
    if let Some(sr) = sysroot {
        add_remap(&sr, "/rust");
    }
    if let Some(hash) = commit {
        add_remap(&format!("/rustc/{hash}"), "/rust");
    }

    flags.join("\x1f")
}

/// Scrub precompiled `libcore` `/rustc/<40-hex-hash>/` panic-location prefixes
/// (which `--remap-path-prefix` cannot reach in rustup's prebuilt `libcore.rlib`)
/// with a deterministic fixed-length replacement so no rustc commit hash or
/// `"rustc/"` path survives in `.wasm` artifacts. Because `oxiscript-rc`'s
/// `#[panic_handler]` ignores `PanicInfo`, these bytes are never read at runtime,
/// and keeping exact byte length preserves all Wasm section offsets and pointers.
fn scrub_precompiled_rustc_paths(wasm: &mut [u8]) {
    const PREFIX: &[u8] = b"/rustc/";
    const REPL: &[u8] = b"/rust/core/____________________________________/";
    assert_eq!(REPL.len(), PREFIX.len() + 40 + 1);
    let mut i = 0;
    while i + REPL.len() <= wasm.len() {
        if &wasm[i..i + PREFIX.len()] == PREFIX
            && wasm[i + PREFIX.len() + 40] == b'/'
            && wasm[i + PREFIX.len()..i + PREFIX.len() + 40]
                .iter()
                .all(u8::is_ascii_hexdigit)
        {
            wasm[i..i + REPL.len()].copy_from_slice(REPL);
            i += REPL.len();
        } else {
            i += 1;
        }
    }
}

fn build_rc(
    rc_dir: &Path,
    target_dir: &Path,
    out_dir: &Path,
    encoded_flags: &str,
    debug_profile: bool,
) {
    build_wasm_lib(
        rc_dir,
        "oxiscript_rc",
        "oxiscript_rc",
        &[],
        target_dir,
        out_dir,
        encoded_flags,
        debug_profile,
    );
}

/// Build one `wasm32-unknown-unknown` cdylib of the workspace (the runtime, or the 8.N bridge blob) and copy it
/// to `OUT_DIR` (`<dest_stem>.wasm`, `<dest_stem>_debug.wasm` for the debug profile).
#[allow(clippy::too_many_arguments)]
fn build_wasm_lib(
    rc_dir: &Path,
    lib: &str,
    dest_stem: &str,
    features: &[&str],
    target_dir: &Path,
    out_dir: &Path,
    encoded_flags: &str,
    debug_profile: bool,
) {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    let mut cmd = Command::new(cargo);
    cmd.args([
        "build",
        "--manifest-path",
        rc_dir.join("Cargo.toml").to_str().unwrap(),
        "--target",
        "wasm32-unknown-unknown",
        "--lib",
        "--locked",
        "--target-dir",
        target_dir.to_str().unwrap(),
    ]);
    if !features.is_empty() {
        // linked Rust crates (8.N): the committed lockfile decides the versions; `bridge_fetch` has fetched them
        // (never the network from inside this nested build)
        cmd.args(["--features", &features.join(","), "--offline"]);
    }
    if !debug_profile {
        cmd.arg("--release");
    }
    // R2-01: cargo rejects a repeated `--offline`; add it once, for the bridge build or when the outer build is offline.
    let net_offline = std::env::var("CARGO_NET_OFFLINE").is_ok_and(|v| !v.is_empty() && v != "false" && v != "0");
    if net_offline && features.is_empty() {
        cmd.arg("--offline");
    }
    // Avoid leaking outer clippy/target/workspace flags into the guest wasm32 build.
    for var in [
        "RUSTC_WRAPPER",
        "RUSTC_WORKSPACE_WRAPPER",
        "CLIPPY_ARGS",
        "RUSTFLAGS",
        "CARGO_ENCODED_RUSTFLAGS",
    ] {
        cmd.env_remove(var);
    }
    cmd.env("CARGO_ENCODED_RUSTFLAGS", encoded_flags);
    if debug_profile {
        // Keep `debug_assertions = true` (stale_object trap 65 + 0xDD poisoning)
        // while keeping the wasm compact and free of DWARF debug paths.
        cmd.env("CARGO_PROFILE_DEV_PANIC", "abort");
        cmd.env("CARGO_PROFILE_DEV_OPT_LEVEL", "1");
        cmd.env("CARGO_PROFILE_DEV_DEBUG_ASSERTIONS", "true");
        cmd.env("CARGO_PROFILE_DEV_DEBUG", "0");
        cmd.env("CARGO_PROFILE_DEV_STRIP", "symbols");
    } else {
        cmd.env("CARGO_PROFILE_RELEASE_PANIC", "abort");
        cmd.env("CARGO_PROFILE_RELEASE_OPT_LEVEL", "s");
        cmd.env("CARGO_PROFILE_RELEASE_LTO", "true");
        cmd.env("CARGO_PROFILE_RELEASE_CODEGEN_UNITS", "1");
        cmd.env("CARGO_PROFILE_RELEASE_STRIP", "symbols");
    }

    let mut status = cmd
        .status()
        .expect("failed to invoke cargo to build oxiscript-rc for wasm32-unknown-unknown");
    if !status.success() && !features.is_empty() {
        // F5: `--offline` needs the locked crates in the cargo home, and the outer cargo fetched only what the units
        // it builds need. Fetch the bridge's locked packages (checksums from Cargo.lock) once and retry.
        bridge_fetch(rc_dir);
        status = cmd.status().expect("failed to invoke cargo to build the bridge blob");
    }
    assert!(
        status.success(),
        "building {lib} for wasm32-unknown-unknown (debug={debug_profile}) failed (is the target installed? for the Rust bridge: are the locked crates fetched, `cargo fetch --locked --target wasm32-unknown-unknown`?)"
    );

    let subdir = if debug_profile { "debug" } else { "release" };
    let built = target_dir
        .join("wasm32-unknown-unknown")
        .join(subdir)
        .join(format!("{lib}.wasm"));
    let dest_name = if debug_profile {
        format!("{dest_stem}_debug.wasm")
    } else {
        format!("{dest_stem}.wasm")
    };
    let dest = out_dir.join(dest_name);
    let mut bytes = std::fs::read(&built).unwrap_or_else(|e| {
        panic!("failed to read {}: {e}", built.display())
    });
    scrub_precompiled_rustc_paths(&mut bytes);
    std::fs::write(&dest, &bytes).unwrap_or_else(|e| {
        panic!("failed to write {}: {e}", dest.display())
    });
}

/// Version of `name` in the committed `Cargo.lock`. When the lock has several versions (the workspace also uses
/// `miniz_oxide` 0.8 through `png`), the one `oxiscript-rtbridge` depends on wins.
fn locked_version(lock: &str, name: &str) -> String {
    let mut versions: Vec<String> = Vec::new();
    let mut lines = lock.lines();
    while let Some(l) = lines.next() {
        if l == format!("name = \"{name}\"") {
            if let Some(v) = lines.next().and_then(|v| v.strip_prefix("version = \"")) {
                versions.push(v.trim_end_matches('"').to_string());
            }
        }
    }
    if versions.len() > 1 {
        let mut in_bridge = false;
        for l in lock.lines() {
            if l == "name = \"oxiscript-rtbridge\"" {
                in_bridge = true;
            } else if in_bridge {
                if let Some(rest) = l.trim().strip_prefix(&format!("\"{name} ")) {
                    return rest.trim_end_matches([',', '"']).to_string();
                }
                if l.is_empty() {
                    in_bridge = false;
                }
            }
        }
    }
    versions.into_iter().next().unwrap_or_else(|| "(not in Cargo.lock)".to_string())
}

/// F5: the bridge build is `--locked --offline`, so the crates it needs must already be in the cargo home. If they
/// are not (a cold `CARGO_HOME`, a per-package build), fetch the bridge's packages (locked: the lockfile's versions
/// and checksums decide) and retry. Under `CARGO_NET_OFFLINE` nothing is fetched and the build error says what to run.
fn bridge_fetch(bridge_dir: &Path) {
    let offline = std::env::var("CARGO_NET_OFFLINE").is_ok_and(|v| !v.is_empty() && v != "false" && v != "0");
    if offline {
        // nothing may be downloaded: the failure that follows says what to do
        return;
    }
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    let status = Command::new(cargo)
        .args(["fetch", "--locked", "--target", "wasm32-unknown-unknown", "--manifest-path"])
        .arg(bridge_dir.join("Cargo.toml"))
        .status();
    match status {
        Ok(s) if s.success() => {}
        other => panic!(
            "rust-bridge: `cargo fetch --locked --target wasm32-unknown-unknown` for oxiscript-rtbridge failed ({other:?}). \
             The Rust crates behind `rust:` imports must be downloaded once (network, committed Cargo.lock); \
             run it by hand, or build without the `rust-bridge` feature."
        ),
    }
}

fn main() {
    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let rc_dir = manifest_dir.join("../oxiscript-rc");
    let workspace_root = find_upward(&manifest_dir, "Cargo.lock")
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| manifest_dir.clone());

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", rc_dir.join("Cargo.toml").display());
    println!("cargo:rerun-if-changed={}", rc_dir.join("build.rs").display());
    emit_rerun_dir(&rc_dir.join("src"));
    if let Some(lock) = find_upward(&manifest_dir, "Cargo.lock") {
        println!("cargo:rerun-if-changed={}", lock.display());
    }
    for tc in ["rust-toolchain.toml", "rust-toolchain"] {
        if let Some(p) = find_upward(&manifest_dir, tc) {
            println!("cargo:rerun-if-changed={}", p.display());
        }
    }
    for env_var in [
        "RUSTFLAGS",
        "CARGO_ENCODED_RUSTFLAGS",
        "CARGO_NET_OFFLINE",
        "CARGO_HOME",
    ] {
        println!("cargo:rerun-if-env-changed={env_var}");
    }

    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let target_dir = out_dir.join("rc-target");
    let encoded_flags = encoded_rustflags(&rc_dir, &workspace_root);

    build_rc(&rc_dir, &target_dir, &out_dir, &encoded_flags, false);
    if std::env::var_os("CARGO_FEATURE_DEBUG_RUNTIME").is_some() {
        build_rc(&rc_dir, &target_dir, &out_dir, &encoded_flags, true);
    }
    if std::env::var_os("CARGO_FEATURE_RUST_BRIDGE").is_some() {
        let bridge_dir = manifest_dir.join("../oxiscript-rtbridge");
        println!("cargo:rerun-if-changed={}", bridge_dir.join("Cargo.toml").display());
        println!("cargo:rerun-if-changed={}", bridge_dir.join("build.rs").display());
        emit_rerun_dir(&bridge_dir.join("src"));
        for bg in ["oxi-bindgen", "oxi-bindgen-macros", "oxi-bindgen-schema"] {
            let d = manifest_dir.join("..").join(bg);
            println!("cargo:rerun-if-changed={}", d.join("Cargo.toml").display());
            emit_rerun_dir(&d.join("src"));
        }
        // The build notice (docs/stages/8.N/implementation-slice1.md, "Trust model"): per linked crate, what runs where.
        // Versions come from the committed Cargo.lock, so the text names what is really linked (cargo replays the
        // warnings of a cached build script on every build of this package).
        let lock = find_upward(&manifest_dir, "Cargo.lock")
            .and_then(|p| std::fs::read_to_string(p).ok())
            .unwrap_or_default();
        let v = |name: &str| format!("{name} {}", locked_version(&lock, name));
        println!("cargo:warning=rust-bridge: linked Rust crates run inside the Wasm sandbox (no syscalls; only granted host: capabilities; unsafe can corrupt only this module's memory; fuel meters CPU)");
        println!("cargo:warning=rust-bridge: at BUILD time a crate's build script and proc-macros run natively with full access to this machine. Build scripts in the linked graph: {}, {}, {}, {}, {}, and oxiscript-rc (linker flags only); proc-macros: serde_derive, oxi-bindgen-macros", v("serde_json"), v("serde_core"), v("serde"), v("zmij"), v("crc32fast"));
        println!("cargo:warning=rust-bridge: rust:miniz/miniz_oxide = {}, {} (no unsafe outside the crates that forbid it)", v("miniz_oxide"), v("adler2"));
        println!("cargo:warning=rust-bridge: rust:regex = {}, {}, {}, {}, {} (unsafe in regex, regex-automata, aho-corasick, memchr; regex-syntax forbids it)", v("regex"), v("regex-automata"), v("regex-syntax"), v("aho-corasick"), v("memchr"));
        println!("cargo:warning=rust-bridge: rust:json/serde_json = {}, {}, {}, {}, {}, {} (serde_derive proc-macro)", v("serde_json"), v("serde"), v("serde_core"), v("itoa"), v("zmij"), v("memchr"));
        println!("cargo:warning=rust-bridge: extended 8.N crates = {}, {}, {}, {}, {}, {}, {}, {}, {}", v("jiff"), v("image"), v("glam"), v("unicode-segmentation"), v("semver"), v("base64"), v("hex"), v("sha2"), v("crc32fast"));
        println!("cargo:warning=rust-bridge: url crate = {}", v("url"));
        println!("cargo:warning=rust-bridge: every blob also links oxiscript-rc and {} (unsafe: they are the runtime and its allocator)", v("dlmalloc"));
        let flags = encoded_rustflags(&bridge_dir, &workspace_root);
        let mut profiles = vec![false];
        if std::env::var_os("CARGO_FEATURE_DEBUG_RUNTIME").is_some() {
            // F2 (BAD ACTOR 8.N): `rust:` programs must be testable with the debug runtime too
            profiles.push(true);
        }
        for debug in profiles {
            build_wasm_lib(
                &bridge_dir,
                "oxiscript_rtbridge",
                "oxiscript_rtbridge_core",
                &["miniz", "regex", "json"],
                &out_dir.join("bridge-core-target"),
                &out_dir,
                &flags,
                debug,
            );
            build_wasm_lib(
                &bridge_dir,
                "oxiscript_rtbridge",
                "oxiscript_rtbridge",
                &["full"],
                &out_dir.join("bridge-target"),
                &out_dir,
                &flags,
                debug,
            );
        }
    }
}
