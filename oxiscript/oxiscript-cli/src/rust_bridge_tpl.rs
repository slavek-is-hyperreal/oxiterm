//! Shared workspace-materialization templates for the 8.N user Rust bridge.
//! Used by both `rust_bridge.rs` (inside `oxi`) and `examples/sync_rust_bridge_lock.rs`
//! (so the offline lockfile generator uses the exact same Cargo manifests).

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

pub const RC_CARGO_TOML: &str = include_str!("../../oxiscript-rc/Cargo.toml");
pub const RC_BUILD_RS: &str = include_str!("../../oxiscript-rc/build.rs");
pub const RC_LIB_RS: &str = include_str!("../../oxiscript-rc/src/lib.rs");
pub const RC_HEAP_RS: &str = include_str!("../../oxiscript-rc/src/heap.rs");
pub const RC_RT_RS: &str = include_str!("../../oxiscript-rc/src/rt.rs");
pub const RC_SCHED_RS: &str = include_str!("../../oxiscript-rc/src/sched.rs");
pub const RC_SIM_RS: &str = include_str!("../../oxiscript-rc/src/sim.rs");
pub const RC_TESTKIT_RS: &str = include_str!("../../oxiscript-rc/src/testkit.rs");
pub const RC_WASM_RS: &str = include_str!("../../oxiscript-rc/src/wasm.rs");

pub const RTB_CARGO_TOML: &str = include_str!("../../oxiscript-rtbridge/Cargo.toml");
pub const RTB_BUILD_RS: &str = include_str!("../../oxiscript-rtbridge/build.rs");
pub const RTB_LIB_RS: &str = include_str!("../../oxiscript-rtbridge/src/lib.rs");
pub const RTB_GLUE_RS: &str = include_str!("../../oxiscript-rtbridge/src/glue.rs");
pub const RTB_JSON_RS: &str = include_str!("../../oxiscript-rtbridge/src/json.rs");
pub const RTB_MINIZ_RS: &str = include_str!("../../oxiscript-rtbridge/src/miniz.rs");
pub const RTB_RX_RS: &str = include_str!("../../oxiscript-rtbridge/src/rx.rs");
pub const RTB_SELFTEST_RS: &str = include_str!("../../oxiscript-rtbridge/src/selftest.rs");
pub const RTB_SERDE_JSON_RS: &str = include_str!("../../oxiscript-rtbridge/src/serde_json_mod.rs");
pub const RTB_JIFF_RS: &str = include_str!("../../oxiscript-rtbridge/src/jiff_mod.rs");
pub const RTB_IMAGE_RS: &str = include_str!("../../oxiscript-rtbridge/src/image_mod.rs");
pub const RTB_GLAM_RS: &str = include_str!("../../oxiscript-rtbridge/src/glam_mod.rs");
pub const RTB_UNICODE_SEG_RS: &str = include_str!("../../oxiscript-rtbridge/src/unicode_seg_mod.rs");
pub const RTB_SEMVER_RS: &str = include_str!("../../oxiscript-rtbridge/src/semver_mod.rs");
pub const RTB_BASE64_RS: &str = include_str!("../../oxiscript-rtbridge/src/base64_mod.rs");
pub const RTB_HEX_RS: &str = include_str!("../../oxiscript-rtbridge/src/hex_mod.rs");
pub const RTB_SHA2_RS: &str = include_str!("../../oxiscript-rtbridge/src/sha2_mod.rs");
pub const RTB_CRC32_RS: &str = include_str!("../../oxiscript-rtbridge/src/crc32_mod.rs");
pub const RTB_URL_RS: &str = include_str!("../../oxiscript-rtbridge/src/url_mod.rs");
pub const RTB_OXI_ALGO_RS: &str = include_str!("../../oxiscript-rtbridge/src/oxi_algo_mod.rs");

pub const BG_CARGO_TOML: &str = include_str!("../../oxi-bindgen/Cargo.toml");
pub const BG_LIB_RS: &str = include_str!("../../oxi-bindgen/src/lib.rs");
pub const BG_ALLOC_GLUE_RS: &str = include_str!("../../oxi-bindgen/src/alloc_glue.rs");
pub const BG_CALLBACK_RS: &str = include_str!("../../oxi-bindgen/src/callback.rs");
pub const BG_CAP_RS: &str = include_str!("../../oxi-bindgen/src/cap.rs");
pub const BG_HANDLE_RS: &str = include_str!("../../oxi-bindgen/src/handle.rs");
pub const BG_META_RS: &str = include_str!("../../oxi-bindgen/src/meta.rs");
pub const BG_RT_RS: &str = include_str!("../../oxi-bindgen/src/rt.rs");
pub const BG_WIRE_RS: &str = include_str!("../../oxi-bindgen/src/wire.rs");

pub const BGM_CARGO_TOML: &str = include_str!("../../oxi-bindgen-macros/Cargo.toml");
pub const BGM_LIB_RS: &str = include_str!("../../oxi-bindgen-macros/src/lib.rs");
pub const BGM_GEN_RS: &str = include_str!("../../oxi-bindgen-macros/src/gen.rs");

pub const BGS_CARGO_TOML: &str = include_str!("../../oxi-bindgen-schema/Cargo.toml");
pub const BGS_LIB_RS: &str = include_str!("../../oxi-bindgen-schema/src/lib.rs");

/// Metadata for one bundled `rust:<spec>` entry supported by the 8.N bridge.
pub struct BundledCrateDef {
    pub opt_in_name: &'static str,
    pub rtbridge_feature: &'static str,
    pub inline_toml_deps: &'static [&'static str],
    #[allow(dead_code)]
    pub lock_pkg_names: &'static [&'static str],
}

pub const BUNDLED_CRATES: &[BundledCrateDef] = &[
    BundledCrateDef {
        opt_in_name: "miniz",
        rtbridge_feature: "miniz",
        inline_toml_deps: &[
            "miniz_oxide = { version = \"0.8\", default-features = false, features = [\"with-alloc\"] }",
        ],
        lock_pkg_names: &["miniz_oxide"],
    },
    BundledCrateDef {
        opt_in_name: "miniz_oxide",
        rtbridge_feature: "miniz",
        inline_toml_deps: &[
            "miniz_oxide = { version = \"0.8\", default-features = false, features = [\"with-alloc\"] }",
        ],
        lock_pkg_names: &["miniz_oxide"],
    },
    BundledCrateDef {
        opt_in_name: "regex",
        rtbridge_feature: "regex",
        inline_toml_deps: &[
            "regex = { version = \"1.13\", default-features = false, features = [\"unicode\", \"perf\"] }",
        ],
        lock_pkg_names: &["regex"],
    },
    BundledCrateDef {
        opt_in_name: "json",
        rtbridge_feature: "json",
        inline_toml_deps: &[
            "serde_json = { version = \"1\", default-features = false, features = [\"alloc\"] }",
        ],
        lock_pkg_names: &["serde_json"],
    },
    BundledCrateDef {
        opt_in_name: "serde_json",
        rtbridge_feature: "serde_json_ext",
        inline_toml_deps: &[
            "serde_json = { version = \"1\", default-features = false, features = [\"alloc\"] }",
            "serde = { version = \"1\", default-features = false, features = [\"derive\", \"alloc\"] }",
        ],
        lock_pkg_names: &["serde_json", "serde"],
    },
    BundledCrateDef {
        opt_in_name: "jiff",
        rtbridge_feature: "jiff",
        inline_toml_deps: &[
            "jiff = { version = \"0.2\", default-features = false, features = [\"alloc\", \"tzdb-bundle-always\"] }",
        ],
        lock_pkg_names: &["jiff"],
    },
    BundledCrateDef {
        opt_in_name: "image",
        rtbridge_feature: "image",
        inline_toml_deps: &[
            "image = { version = \"0.25\", default-features = false, features = [\"png\", \"jpeg\", \"gif\", \"bmp\"] }",
        ],
        lock_pkg_names: &["image"],
    },
    BundledCrateDef {
        opt_in_name: "glam",
        rtbridge_feature: "glam",
        inline_toml_deps: &[
            "glam = { version = \"0.29\", default-features = false, features = [\"nostd-libm\"] }",
        ],
        lock_pkg_names: &["glam"],
    },
    BundledCrateDef {
        opt_in_name: "unicode_segmentation",
        rtbridge_feature: "unicode_segmentation",
        inline_toml_deps: &["unicode-segmentation = \"1.13\""],
        lock_pkg_names: &["unicode-segmentation"],
    },
    BundledCrateDef {
        opt_in_name: "semver",
        rtbridge_feature: "semver",
        inline_toml_deps: &["semver = { version = \"1.0\", default-features = false }"],
        lock_pkg_names: &["semver"],
    },
    BundledCrateDef {
        opt_in_name: "base64",
        rtbridge_feature: "base64",
        inline_toml_deps: &[
            "base64 = { version = \"0.22\", default-features = false, features = [\"alloc\"] }",
        ],
        lock_pkg_names: &["base64"],
    },
    BundledCrateDef {
        opt_in_name: "hex",
        rtbridge_feature: "hex",
        inline_toml_deps: &[
            "hex = { version = \"0.4\", default-features = false, features = [\"alloc\"] }",
        ],
        lock_pkg_names: &["hex"],
    },
    BundledCrateDef {
        opt_in_name: "sha2",
        rtbridge_feature: "sha2",
        inline_toml_deps: &["sha2 = { version = \"0.10\", default-features = false }"],
        lock_pkg_names: &["sha2"],
    },
    BundledCrateDef {
        opt_in_name: "crc32fast",
        rtbridge_feature: "crc32fast",
        inline_toml_deps: &["crc32fast = { version = \"1.5\", default-features = false }"],
        lock_pkg_names: &["crc32fast"],
    },
    BundledCrateDef {
        opt_in_name: "url",
        rtbridge_feature: "url",
        inline_toml_deps: &["url = { version = \"2.5\", default-features = false }"],
        lock_pkg_names: &["url"],
    },
    BundledCrateDef {
        opt_in_name: "oxi_algo",
        rtbridge_feature: "oxi_algo",
        inline_toml_deps: &[],
        lock_pkg_names: &[],
    },
];

pub fn find_bundled(opt_in_name: &str) -> Option<&'static BundledCrateDef> {
    BUNDLED_CRATES.iter().find(|b| b.opt_in_name == opt_in_name)
}

/// Remove `[dev-dependencies]` and `[[example]]` sections from an embedded `Cargo.toml`
/// so the generated bridge workspace does not pull dev-only crates such as `wasmi`.
pub fn strip_non_lib_sections(toml_src: &str) -> String {
    let mut out = String::with_capacity(toml_src.len());
    let mut skip = false;
    for line in toml_src.split_inclusive('\n') {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            skip = trimmed == "[dev-dependencies]"
                || trimmed.starts_with("[dev-dependencies.")
                || trimmed == "[[example]]";
        }
        if !skip {
            out.push_str(line);
        }
    }
    out
}

pub fn write_if_changed(path: &Path, content: &str) -> Result<(), String> {
    if let Ok(existing) = fs::read_to_string(path) {
        if existing == content {
            return Ok(());
        }
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    fs::write(path, content).map_err(|e| format!("{}: {e}", path.display()))
}

/// The working directory of every `cargo` the toolchain starts (BA-8N3-04).
pub fn cargo_cwd() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|h| h.is_absolute() && h.is_dir())
        .unwrap_or_else(|| PathBuf::from("/"))
}

pub fn materialize_vendor(vendor_dir: &Path) -> Result<(), String> {
    let rc_dir = vendor_dir.join("oxiscript-rc");
    write_if_changed(&rc_dir.join("Cargo.toml"), &strip_non_lib_sections(RC_CARGO_TOML))?;
    write_if_changed(&rc_dir.join("build.rs"), RC_BUILD_RS)?;
    write_if_changed(&rc_dir.join("src/lib.rs"), RC_LIB_RS)?;
    write_if_changed(&rc_dir.join("src/heap.rs"), RC_HEAP_RS)?;
    write_if_changed(&rc_dir.join("src/rt.rs"), RC_RT_RS)?;
    write_if_changed(&rc_dir.join("src/sched.rs"), RC_SCHED_RS)?;
    write_if_changed(&rc_dir.join("src/sim.rs"), RC_SIM_RS)?;
    write_if_changed(&rc_dir.join("src/testkit.rs"), RC_TESTKIT_RS)?;
    write_if_changed(&rc_dir.join("src/wasm.rs"), RC_WASM_RS)?;

    let rtb_dir = vendor_dir.join("oxiscript-rtbridge");
    write_if_changed(&rtb_dir.join("Cargo.toml"), &strip_non_lib_sections(RTB_CARGO_TOML))?;
    write_if_changed(&rtb_dir.join("build.rs"), RTB_BUILD_RS)?;
    write_if_changed(&rtb_dir.join("src/lib.rs"), RTB_LIB_RS)?;
    write_if_changed(&rtb_dir.join("src/glue.rs"), RTB_GLUE_RS)?;
    write_if_changed(&rtb_dir.join("src/json.rs"), RTB_JSON_RS)?;
    write_if_changed(&rtb_dir.join("src/miniz.rs"), RTB_MINIZ_RS)?;
    write_if_changed(&rtb_dir.join("src/rx.rs"), RTB_RX_RS)?;
    write_if_changed(&rtb_dir.join("src/selftest.rs"), RTB_SELFTEST_RS)?;
    write_if_changed(&rtb_dir.join("src/serde_json_mod.rs"), RTB_SERDE_JSON_RS)?;
    write_if_changed(&rtb_dir.join("src/jiff_mod.rs"), RTB_JIFF_RS)?;
    write_if_changed(&rtb_dir.join("src/image_mod.rs"), RTB_IMAGE_RS)?;
    write_if_changed(&rtb_dir.join("src/glam_mod.rs"), RTB_GLAM_RS)?;
    write_if_changed(&rtb_dir.join("src/unicode_seg_mod.rs"), RTB_UNICODE_SEG_RS)?;
    write_if_changed(&rtb_dir.join("src/semver_mod.rs"), RTB_SEMVER_RS)?;
    write_if_changed(&rtb_dir.join("src/base64_mod.rs"), RTB_BASE64_RS)?;
    write_if_changed(&rtb_dir.join("src/hex_mod.rs"), RTB_HEX_RS)?;
    write_if_changed(&rtb_dir.join("src/sha2_mod.rs"), RTB_SHA2_RS)?;
    write_if_changed(&rtb_dir.join("src/crc32_mod.rs"), RTB_CRC32_RS)?;
    write_if_changed(&rtb_dir.join("src/url_mod.rs"), RTB_URL_RS)?;
    write_if_changed(&rtb_dir.join("src/oxi_algo_mod.rs"), RTB_OXI_ALGO_RS)?;

    let bindgen_dir = vendor_dir.join("oxi-bindgen");
    write_if_changed(&bindgen_dir.join("Cargo.toml"), BG_CARGO_TOML)?;
    write_if_changed(&bindgen_dir.join("src/lib.rs"), BG_LIB_RS)?;
    write_if_changed(&bindgen_dir.join("src/alloc_glue.rs"), BG_ALLOC_GLUE_RS)?;
    write_if_changed(&bindgen_dir.join("src/callback.rs"), BG_CALLBACK_RS)?;
    write_if_changed(&bindgen_dir.join("src/cap.rs"), BG_CAP_RS)?;
    write_if_changed(&bindgen_dir.join("src/handle.rs"), BG_HANDLE_RS)?;
    write_if_changed(&bindgen_dir.join("src/meta.rs"), BG_META_RS)?;
    write_if_changed(&bindgen_dir.join("src/rt.rs"), BG_RT_RS)?;
    write_if_changed(&bindgen_dir.join("src/wire.rs"), BG_WIRE_RS)?;

    let macros_dir = vendor_dir.join("oxi-bindgen-macros");
    write_if_changed(&macros_dir.join("Cargo.toml"), BGM_CARGO_TOML)?;
    write_if_changed(&macros_dir.join("src/lib.rs"), BGM_LIB_RS)?;
    write_if_changed(&macros_dir.join("src/gen.rs"), BGM_GEN_RS)?;

    let schema_dir = vendor_dir.join("oxi-bindgen-schema");
    write_if_changed(&schema_dir.join("Cargo.toml"), BGS_CARGO_TOML)?;
    write_if_changed(&schema_dir.join("src/lib.rs"), BGS_LIB_RS)?;
    Ok(())
}

pub fn inline_cargo_toml(bundled_features: &[String], local_deps: &[(&str, &str)]) -> String {
    let mut s = String::from(
        "[package]\nname = \"oxiscript-inline-rust\"\nversion = \"0.0.1\"\nedition = \"2021\"\npublish = false\n\n[dependencies]\n",
    );
    // BA-8N3-12: `json` + `serde_json` (or `miniz` + `miniz_oxide`) share dependencies; emit once.
    let mut lines: Vec<&'static str> = Vec::new();
    for b in bundled_features {
        if let Some(def) = find_bundled(b) {
            lines.extend_from_slice(def.inline_toml_deps);
        }
    }
    lines.sort_unstable();
    lines.dedup();
    for line in lines {
        s.push_str(line);
        s.push('\n');
    }
    for (pkg_name, slash_path) in local_deps {
        let _ = writeln!(s, "{pkg_name} = {{ path = {slash_path:?} }}");
    }
    s
}

pub fn bridge_cargo_toml(
    bundled_features: &[String],
    has_inline: bool,
    local_deps: &[(&str, &str)],
) -> String {
    let mut rtb_feats: Vec<String> = vec!["\"std-bridge\"".to_string()];
    let mut seen_feats: Vec<&'static str> = Vec::new();
    for b in bundled_features {
        if let Some(def) = find_bundled(b) {
            if !seen_feats.contains(&def.rtbridge_feature) {
                seen_feats.push(def.rtbridge_feature);
            }
        }
    }
    seen_feats.sort_unstable();
    for f in seen_feats {
        rtb_feats.push(format!("\"{f}\""));
    }
    let mut s = format!(
        "[package]\nname = \"oxiscript-user-bridge\"\nversion = \"0.0.1\"\nedition = \"2021\"\npublish = false\n\n[lib]\ncrate-type = [\"cdylib\"]\n\n[dependencies]\noxiscript-rc = {{ path = \"../vendor/oxiscript-rc\", features = [\"no-default-stack\", \"no-panic-handler\"] }}\noxiscript-rtbridge = {{ path = \"../vendor/oxiscript-rtbridge\", features = [{}] }}\n",
        rtb_feats.join(", ")
    );
    if has_inline {
        s.push_str("oxiscript-inline-rust = { path = \"../inline\" }\n");
    }
    for (pkg_name, slash_path) in local_deps {
        let _ = writeln!(s, "{pkg_name} = {{ path = {slash_path:?} }}");
    }
    s
}

pub fn workspace_cargo_toml(has_inline: bool) -> String {
    let mut members = vec![
        "\"bridge\"",
        "\"vendor/oxiscript-rc\"",
        "\"vendor/oxiscript-rtbridge\"",
        "\"vendor/oxi-bindgen\"",
        "\"vendor/oxi-bindgen-macros\"",
        "\"vendor/oxi-bindgen-schema\"",
    ];
    if has_inline {
        members.push("\"inline\"");
    }
    format!(
        "[workspace]\nresolver = \"2\"\nmembers = [{}]\n\n[profile.release]\nopt-level = \"s\"\nlto = false\n",
        members.join(", ")
    )
}
