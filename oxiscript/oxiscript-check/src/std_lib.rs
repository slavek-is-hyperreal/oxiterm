//! Bundled OxiScript standard library (`std/...`) sources, embedded at build time
//! so the CLI, tests, lowering, and wasm32 browser playground all resolve them
//! identically without touching the filesystem.

/// Known standard library modules: `(canonical_name, source)`.
pub const STD_MODULES: &[(&str, &str)] = &[
    ("std/math", include_str!("../../std/math.oxs")),
    ("std/string", include_str!("../../std/string.oxs")),
    ("std/array", include_str!("../../std/array.oxs")),
    ("std/result", include_str!("../../std/result.oxs")),
    ("std/collections", include_str!("../../std/collections.oxs")),
    ("std/date", include_str!("../../std/date.oxs")),
    ("std/csv", include_str!("../../std/csv.oxs")),
    ("std/encoding", include_str!("../../std/encoding.oxs")),
    ("std/random", include_str!("../../std/random.oxs")),
    ("std/regex", include_str!("../../std/regex.oxs")),
    ("std/js", include_str!("../../std/js.oxs")),
    ("std/json", include_str!("../../std/json.oxs")),
    ("std/supervise", include_str!("../../std/supervise.oxs")),
    ("std/serve", include_str!("../../std/serve.oxs")),
];

/// Comma-separated list of available std modules for diagnostics.
pub const AVAILABLE_LIST: &str = "std/math, std/string, std/array, std/result, std/collections, std/date, std/csv, std/encoding, std/random, std/regex, std/js, std/json, std/supervise, std/serve";

/// Bundled shims of linked Rust crates (8.N): `import ... from "rust:<crate>"`. Plain OxiScript
/// modules (like `std/*`) that wrap the `oxb_*` exports of the linked bridge blob.
pub const RUST_MODULES: &[(&str, &str)] = &[
    ("rust:miniz", include_str!("../../rustlib/miniz.oxs")),
    ("rust:miniz_oxide", include_str!("../../rustlib/miniz_oxide.oxs")),
    ("rust:regex", include_str!("../../rustlib/regex.oxs")),
    ("rust:json", include_str!("../../rustlib/json.oxs")),
    ("rust:serde_json", include_str!("../../rustlib/serde_json.oxs")),
    ("rust:jiff", include_str!("../../rustlib/jiff.oxs")),
    ("rust:image", include_str!("../../rustlib/image.oxs")),
    ("rust:glam", include_str!("../../rustlib/glam.oxs")),
    ("rust:unicode_segmentation", include_str!("../../rustlib/unicode_segmentation.oxs")),
    ("rust:semver", include_str!("../../rustlib/semver.oxs")),
    ("rust:base64", include_str!("../../rustlib/base64.oxs")),
    ("rust:hex", include_str!("../../rustlib/hex.oxs")),
    ("rust:sha2", include_str!("../../rustlib/sha2.oxs")),
    ("rust:crc32fast", include_str!("../../rustlib/crc32fast.oxs")),
    ("rust:url", include_str!("../../rustlib/url.oxs")),
    ("rust:oxi_algo", include_str!("../../rustlib/oxi_algo.oxs")),
];

/// Comma-separated list of available `rust:` crates for diagnostics.
pub const RUST_AVAILABLE_LIST: &str = "rust:miniz, rust:miniz_oxide, rust:regex, rust:json, rust:serde_json, rust:jiff, rust:image, rust:glam, rust:unicode_segmentation, rust:semver, rust:base64, rust:hex, rust:sha2, rust:crc32fast, rust:url, rust:oxi_algo";

/// Whether `spec` addresses a bundled module: the `std` namespace (`"std"` or `"std/..."`)
/// or a linked Rust crate (`"rust:..."`).
pub fn is_std_spec(spec: &str) -> bool {
    spec == "std" || spec.starts_with("std/") || spec.starts_with("rust:")
}

/// Look up the bundled source of a `std/...` or `rust:...` module.
pub fn source(spec: &str) -> Option<&'static str> {
    STD_MODULES
        .iter()
        .chain(RUST_MODULES)
        .find(|(name, _)| *name == spec)
        .map(|(_, src)| *src)
}

/// The list to show for an unknown bundled module `spec`.
pub fn available_for(spec: &str) -> &'static str {
    if spec.starts_with("rust:") {
        RUST_AVAILABLE_LIST
    } else {
        AVAILABLE_LIST
    }
}

/// Prefix of an `@intrinsic` that names an export of the linked bridge blob.
pub const RUST_INTRINSIC_PREFIX: &str = "rust:oxb_";

/// Known compiler intrinsic names allowed in `@intrinsic("...")` inside bundled std modules.
pub const KNOWN_INTRINSICS: &[&str] = &[
    "abs",
    "sqrt",
    "floor",
    "ceil",
    "trunc",
    "nearest",
    "min",
    "max",
    "clz",
    "ctz",
    "popcnt",
    "bitcast",
    "str_byte",
    "str_cmp",
    "str_from_utf8",
    "array_new_u8",
];

/// Whether `name` is a known compiler intrinsic.
pub fn is_known_intrinsic(name: &str) -> bool {
    KNOWN_INTRINSICS.contains(&name)
        || name
            .strip_prefix(RUST_INTRINSIC_PREFIX)
            .is_some_and(|r| !r.is_empty() && r.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'))
}

fn exported_fn_names(src: &'static str) -> impl Iterator<Item = &'static str> {
    src.lines().filter_map(|line| {
        let rest = line.trim_start().strip_prefix("export function ")?;
        let end = rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(rest.len());
        (end > 0).then_some(&rest[..end])
    })
}

fn std_exports(spec: &str) -> Option<&'static str> {
    STD_MODULES
        .iter()
        .find(|(name, _)| *name == spec)
        .map(|(_, src)| *src)
}

/// If a missing member `method` on a built-in receiver (`"array"`, `"string"`, or `"result"`)
/// exists as a free function in the matching `std/*` module, return an advice message with the import.
pub fn std_method_hint(receiver_kind: &str, method: &str) -> Option<String> {
    let spec = match receiver_kind {
        "array" => "std/array",
        "string" => "std/string",
        "result" => "std/result",
        _ => return None,
    };
    if receiver_kind == "array" && method == "sort" {
        return Some(
            "Use `sortI32`, `sortF64`, `sortString`, or `sortBy` from `std/array`: `import { sortBy } from \"std/array\";`"
                .to_string(),
        );
    }
    let src = std_exports(spec)?;
    if exported_fn_names(src).any(|n| n == method) {
        let recv = match receiver_kind {
            "array" => "xs",
            "string" => "s",
            "result" => "r",
            _ => "x",
        };
        return Some(format!(
            "`{method}` is a function in `{spec}`: `import {{ {method} }} from \"{spec}\";` and call `{method}({recv}, ...)`"
        ));
    }
    None
}

/// Bundled `std/*` modules that export a function named `name`.
pub fn std_modules_for_fn(name: &str) -> Vec<&'static str> {
    // Built once: every unknown name in a program asked this, and scanning the source of every std
    // module each time made a file with many unknown names slow to check (coverage fuzz timeout,
    // release 0.0.75 candidate).
    static INDEX: std::sync::OnceLock<std::collections::HashMap<&'static str, Vec<&'static str>>> =
        std::sync::OnceLock::new();
    let index = INDEX.get_or_init(|| {
        let mut m: std::collections::HashMap<&'static str, Vec<&'static str>> = std::collections::HashMap::new();
        for (spec, src) in STD_MODULES {
            for n in exported_fn_names(src) {
                let mods = m.entry(n).or_default();
                if !mods.contains(spec) {
                    mods.push(*spec);
                }
            }
        }
        m
    });
    index.get(name).cloned().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The cached index answers exactly what a scan of every std module's source answers.
    #[test]
    fn std_modules_for_fn_matches_a_full_scan() {
        let scan = |name: &str| -> Vec<&'static str> {
            STD_MODULES.iter().filter(|(_, src)| exported_fn_names(src).any(|n| n == name)).map(|(spec, _)| *spec).collect()
        };
        let mut names: Vec<&'static str> = STD_MODULES.iter().flat_map(|(_, src)| exported_fn_names(src)).collect();
        names.extend(["notAStdFunction", "", "i28"]);
        for n in names {
            assert_eq!(std_modules_for_fn(n), scan(n), "{n}");
        }
        assert!(std_modules_for_fn("sqrt").contains(&"std/math"));
    }
}
