//! The trust-model notice for linked Rust crates (8.N, `docs/oxiscript/grammar.md` 2.7), printed by `oxi check`,
//! `run` and `build` whenever a program links a `rust:` crate, and the `rust` object of the JSON report.

use std::collections::BTreeSet;

/// The sentence every notice starts with: what a linked crate keeps and what the building machine risks.
pub const TRUST_MODEL: &str = "linked Rust crates run inside the Wasm sandbox (no syscalls, only the host: capabilities main was given, \
unsafe code can corrupt only this module's memory, fuel meters CPU), but a crate's build script and proc-macros run natively \
with full access to the building machine, and analyses of effects, laws and determinism do not cover the crate";

/// Per bundled crate or inline block: what is linked and what runs at build time.
fn bundled(krate: &str) -> Option<&'static str> {
    Some(match krate {
        "miniz" | "miniz_oxide" => "rust:miniz = miniz_oxide, adler2, simd-adler32 (no build script, no proc-macro; unsafe only in simd-adler32 if enabled)",
        "regex" => "rust:regex = regex, regex-automata, regex-syntax, aho-corasick, memchr (no build script, no proc-macro; unsafe in regex, regex-automata, aho-corasick, memchr)",
        "json" => "rust:json = serde_json, serde_core, itoa, zmij, memchr (BUILD SCRIPTS in serde_json, serde_core, zmij, run natively; no proc-macro; unsafe in all of them)",
        "inline" => "rust:inline = generated inline rust crate (#![forbid(unsafe_code)], no build script, no proc-macro, std/opted-in crates only)",
        "serde_json" => "rust:serde_json = serde_json, serde, serde_derive, itoa, zmij, memchr (BUILD SCRIPTS in serde_json/serde_core/zmij, proc-macro serde_derive; unsafe in deps)",
        "jiff" => "rust:jiff = jiff, jiff-core, jiff-tzdb (no build script, no proc-macro; statically bundled tzdb, zero OS calls)",
        "image" => "rust:image = image, png, zune-jpeg, gif, fdeflate, flate2, moxcms, bytemuck, color_quant, weezl (std IO over memory cursors, no threads; build script in crc32fast/libc)",
        "glam" => "rust:glam = glam, libm (BUILD SCRIPT in libm, runs natively; no proc-macro; deterministic nostd-libm math)",
        "unicode_segmentation" => "rust:unicode_segmentation = unicode-segmentation (no build script, no proc-macro, no unsafe)",
        "semver" => "rust:semver = semver (no build script, no proc-macro)",
        "base64" => "rust:base64 = base64 (no build script, no proc-macro, no unsafe)",
        "hex" => "rust:hex = hex (no build script, no proc-macro)",
        "sha2" => "rust:sha2 = sha2, digest, crypto-common, generic-array, block-buffer, typenum, cpufeatures (build scripts in generic-array/typenum)",
        "crc32fast" => "rust:crc32fast = crc32fast, cfg-if (BUILD SCRIPT in crc32fast)",
        "url" => "rust:url = url, idna, idna_adapter, icu_normalizer, icu_properties and their icu4x helpers, percent-encoding, form_urlencoded (BUILD SCRIPTS in icu_normalizer_data, icu_properties_data, proc-macro2, quote; PROC-MACROS displaydoc, yoke-derive, zerofrom-derive, zerovec-derive run natively)",
        "oxi_algo" => "rust:oxi_algo = bundled OxiScript helper routines (no external crate deps)",
        _ => return None,
    })
}

/// The notice lines for `linked` (crate names without `rust:`), first the trust model, then one line per crate.
pub fn lines(linked: &BTreeSet<String>) -> Vec<String> {
    lines_with_locals(linked, &[])
}

/// Like [`lines`], also including measured per-crate audit lines for local crates (`./crates/<name>`).
pub fn lines_with_locals(
    linked: &BTreeSet<String>,
    locals: &[crate::rust_bridge::LocalCrateSpec],
) -> Vec<String> {
    if linked.is_empty() && locals.is_empty() {
        return Vec::new();
    }
    let mut v = vec![format!("rust: {TRUST_MODEL} (grammar.md 2.7)")];
    let mut seen = BTreeSet::new();
    for c in linked {
        if let Some(t) = bundled(c) {
            v.push(format!("rust: {t}"));
        } else if let Some(lc) = locals.iter().find(|l| l.spec == *c) {
            seen.insert(lc.spec.as_str());
            v.push(format!("rust: {}", crate::rust_bridge::notice_line_for_local_crate(lc)));
        }
    }
    for lc in locals {
        if seen.insert(lc.spec.as_str()) {
            v.push(format!("rust: {}", crate::rust_bridge::notice_line_for_local_crate(lc)));
        }
    }
    v
}

/// The `rust` object of the JSON report (additive, schema stays 1): the opt-in, what is linked.
pub fn json(opt_in: &BTreeSet<String>, linked: &BTreeSet<String>) -> serde_json::Value {
    serde_json::json!({
        "opt_in": opt_in,
        "linked": linked,
    })
}
