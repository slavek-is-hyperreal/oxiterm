//! Generates `oxiscript/rustlib/*.oxs` and `oxiscript/oxiscript-ir/src/rt_bridge_gen.rs`
//! directly from `#[oxi_bindgen::module]` `OXS_SHIM` and `OXS_EXPORTS` metadata.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::PathBuf;

use oxi_bindgen::meta::{ExportMeta, MetaTy};

struct ModEntry {
    file_name: &'static str,
    krates: &'static [&'static str],
    shim: &'static str,
    exports: &'static [ExportMeta],
}

fn fmt_meta_ty(ty: &MetaTy, out: &mut String) {
    match ty {
        MetaTy::Void => out.push_str("RtTy::Void"),
        MetaTy::Bool => out.push_str("RtTy::Bool"),
        MetaTy::I8 => out.push_str("RtTy::I8"),
        MetaTy::U8 => out.push_str("RtTy::U8"),
        MetaTy::I16 => out.push_str("RtTy::I16"),
        MetaTy::U16 => out.push_str("RtTy::U16"),
        MetaTy::I32 => out.push_str("RtTy::I32"),
        MetaTy::U32 => out.push_str("RtTy::U32"),
        MetaTy::I64 => out.push_str("RtTy::I64"),
        MetaTy::U64 => out.push_str("RtTy::U64"),
        MetaTy::F32 => out.push_str("RtTy::F32"),
        MetaTy::F64 => out.push_str("RtTy::F64"),
        MetaTy::Str => out.push_str("RtTy::Str"),
        MetaTy::Bytes => out.push_str("RtTy::Bytes"),
        MetaTy::Array(inner) => {
            out.push_str("RtTy::Array(&");
            fmt_meta_ty(inner, out);
            out.push(')');
        }
        MetaTy::Fn(ps, rs) => {
            out.push_str("RtTy::Fn(&[");
            for (i, p) in ps.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                fmt_meta_ty(p, out);
            }
            out.push_str("], &[");
            for (i, r) in rs.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                fmt_meta_ty(r, out);
            }
            out.push_str("])");
        }
    }
}

const MODULES: &[ModEntry] = &[
    ModEntry {
        file_name: "miniz",
        krates: &["miniz", "miniz_oxide"],
        shim: oxiscript_rtbridge::miniz::OXS_SHIM,
        exports: oxiscript_rtbridge::miniz::OXS_EXPORTS,
    },
    ModEntry {
        file_name: "regex",
        krates: &["regex"],
        shim: oxiscript_rtbridge::rx::OXS_SHIM,
        exports: oxiscript_rtbridge::rx::OXS_EXPORTS,
    },
    ModEntry {
        file_name: "json",
        krates: &["json"],
        shim: oxiscript_rtbridge::json::OXS_SHIM,
        exports: oxiscript_rtbridge::json::OXS_EXPORTS,
    },
    ModEntry {
        file_name: "serde_json",
        krates: &["serde_json"],
        shim: oxiscript_rtbridge::serde_json_mod::OXS_SHIM,
        exports: oxiscript_rtbridge::serde_json_mod::OXS_EXPORTS,
    },
    ModEntry {
        file_name: "jiff",
        krates: &["jiff"],
        shim: oxiscript_rtbridge::jiff_mod::OXS_SHIM,
        exports: oxiscript_rtbridge::jiff_mod::OXS_EXPORTS,
    },
    ModEntry {
        file_name: "image",
        krates: &["image"],
        shim: oxiscript_rtbridge::image_mod::OXS_SHIM,
        exports: oxiscript_rtbridge::image_mod::OXS_EXPORTS,
    },
    ModEntry {
        file_name: "glam",
        krates: &["glam"],
        shim: oxiscript_rtbridge::glam_mod::OXS_SHIM,
        exports: oxiscript_rtbridge::glam_mod::OXS_EXPORTS,
    },
    ModEntry {
        file_name: "unicode_segmentation",
        krates: &["unicode_segmentation"],
        shim: oxiscript_rtbridge::unicode_seg_mod::OXS_SHIM,
        exports: oxiscript_rtbridge::unicode_seg_mod::OXS_EXPORTS,
    },
    ModEntry {
        file_name: "semver",
        krates: &["semver"],
        shim: oxiscript_rtbridge::semver_mod::OXS_SHIM,
        exports: oxiscript_rtbridge::semver_mod::OXS_EXPORTS,
    },
    ModEntry {
        file_name: "base64",
        krates: &["base64"],
        shim: oxiscript_rtbridge::base64_mod::OXS_SHIM,
        exports: oxiscript_rtbridge::base64_mod::OXS_EXPORTS,
    },
    ModEntry {
        file_name: "hex",
        krates: &["hex"],
        shim: oxiscript_rtbridge::hex_mod::OXS_SHIM,
        exports: oxiscript_rtbridge::hex_mod::OXS_EXPORTS,
    },
    ModEntry {
        file_name: "sha2",
        krates: &["sha2"],
        shim: oxiscript_rtbridge::sha2_mod::OXS_SHIM,
        exports: oxiscript_rtbridge::sha2_mod::OXS_EXPORTS,
    },
    ModEntry {
        file_name: "crc32fast",
        krates: &["crc32fast"],
        shim: oxiscript_rtbridge::crc32_mod::OXS_SHIM,
        exports: oxiscript_rtbridge::crc32_mod::OXS_EXPORTS,
    },
    ModEntry {
        file_name: "url",
        krates: &["url"],
        shim: oxiscript_rtbridge::url_mod::OXS_SHIM,
        exports: oxiscript_rtbridge::url_mod::OXS_EXPORTS,
    },
    ModEntry {
        file_name: "oxi_algo",
        krates: &["oxi_algo"],
        shim: oxiscript_rtbridge::oxi_algo_mod::OXS_SHIM,
        exports: oxiscript_rtbridge::oxi_algo_mod::OXS_EXPORTS,
    },
];

fn main() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let oxiscript_dir = manifest_dir.parent().expect("oxiscript dir");
    let rustlib_dir = oxiscript_dir.join("rustlib");
    let rt_gen_path = oxiscript_dir.join("oxiscript-ir/src/rt_bridge_gen.rs");

    let mut seen: BTreeMap<&str, (&[&str], &ExportMeta)> = BTreeMap::new();
    for m in MODULES {
        let p = rustlib_dir.join(format!("{}.oxs", m.file_name));
        std::fs::write(&p, m.shim).expect("write shim");
        for alias in m.krates {
            if *alias != m.file_name {
                let ap = rustlib_dir.join(format!("{alias}.oxs"));
                std::fs::write(&ap, m.shim).expect("write alias shim");
            }
        }
        for e in m.exports {
            assert!(
                !seen.contains_key(e.field),
                "duplicate bridge export `{}`",
                e.field
            );
            seen.insert(e.field, (m.krates, e));
        }
    }

    let mut ir = String::from(
        "// @generated by `cargo run -p oxiscript-rtbridge --example sync_shims --features full` — do not edit by hand.\n\n\
         pub type BridgeRow = (&'static str, &'static [&'static str], &'static [RtTy], RtTy);\n\n\
         pub const BRIDGE_IMPORTS: &[BridgeRow] = &[\n    \
             (\"oxb_take\", &[], &[RtTy::Bytes], RtTy::I32),\n",
    );
    for (field, (krates, e)) in &seen {
        let ks: Vec<String> = krates.iter().map(|k| format!("{k:?}")).collect();
        let _ = write!(ir, "    ({field:?}, &[{}], &[", ks.join(", "));
        for (i, p) in e.params.iter().enumerate() {
            if i > 0 {
                ir.push_str(", ");
            }
            fmt_meta_ty(p, &mut ir);
        }
        ir.push_str("], ");
        fmt_meta_ty(&e.ret, &mut ir);
        ir.push_str("),\n");
    }
    ir.push_str("];\n");
    std::fs::write(&rt_gen_path, ir).expect("write rt_bridge_gen.rs");
    println!(
        "Generated {} shims and {} bridge exports in {}",
        MODULES.len() + 1,
        seen.len() + 1,
        rt_gen_path.display()
    );
}
