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
];

/// Comma-separated list of available std modules for diagnostics.
pub const AVAILABLE_LIST: &str = "std/math, std/string, std/array, std/result, std/collections, std/date, std/csv, std/encoding, std/random, std/regex";

/// Bundled shims of linked Rust crates (8.N): `import ... from "rust:<crate>"`. Plain OxiScript
/// modules (like `std/*`) that wrap the `oxb_*` exports of the linked bridge blob.
pub const RUST_MODULES: &[(&str, &str)] = &[
    ("rust:miniz", include_str!("../../rustlib/miniz.oxs")),
    ("rust:regex", include_str!("../../rustlib/regex.oxs")),
    ("rust:json", include_str!("../../rustlib/json.oxs")),
];

/// Comma-separated list of available `rust:` crates for diagnostics.
pub const RUST_AVAILABLE_LIST: &str = "rust:miniz, rust:regex, rust:json";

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
