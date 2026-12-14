//! The v0 workload set and the checksum rule (a mismatch between languages fails the run).

use std::path::PathBuf;

/// Which track a workload belongs to (methodology R01-R03).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Track {
    /// Identical algorithm in every language, no library shortcuts.
    Base,
    /// Each language's standard-library data structure (tagged `stdlib`).
    Stdlib,
}

impl Track {
    pub fn as_str(self) -> &'static str {
        match self {
            Track::Base => "base",
            Track::Stdlib => "stdlib",
        }
    }
}

/// Who chose the workload and where the non-OxiScript code comes from (verification A2/A3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// Are We Fast Yet: the JavaScript twin is the UPSTREAM file, vendored verbatim and pinned.
    /// The Rust, C and `OxiScript` twins are our ports (no upstream exists). Headline group.
    Awfy,
    /// Our own workload, all twins written here. Reported separately, never a headline.
    Own,
    /// A std-preview port against its ORIGINAL JavaScript library (8.S5): the `OxiScript` twin is the port as it ships in
    /// `std-preview/<name>/`, the `js-node` twin runs the original library vendored in `std-preview/<name>/upstream/`.
    /// Reported separately (port vs original, ratio to `js-node`), never a headline.
    Lib,
    /// The async group (stage 8.Bench, 2026-12-13): own workloads whose `OxiScript` twin uses `async`; a group of its own so
    /// that the geometric mean of the `own` group keeps meaning what it meant in the earlier runs. Never a headline.
    Async,
}

impl Origin {
    pub fn as_str(self) -> &'static str {
        match self {
            Origin::Awfy => "awfy",
            Origin::Own => "own",
            Origin::Lib => "lib",
            Origin::Async => "async",
        }
    }
}

pub struct Workload {
    pub id: &'static str,
    pub origin: Origin,
    pub title: &'static str,
    pub track: Track,
    /// Problem size of the `server` profile (tuned so one wasmi iteration is roughly 50-200 ms).
    pub n: i32,
    /// Problem size used by the smoke tests and `--quick`.
    pub n_quick: i32,
    /// There is a C twin (the stdlib-track map has none: C has no standard hash map).
    pub has_c: bool,
    /// There is a Rust twin `main.rs` (our port; the AWFY macro benchmarks have none).
    pub has_rust: bool,
    /// What `n` means.
    pub n_meaning: &'static str,
}

impl Workload {
    /// An async workload (`async_*`, `Origin::Async`): the `OxiScript` twin starts a root task (`@host export async function run(n): void`)
    /// and publishes the checksum through `export function result(): u32`; the wasmi executors drive the scheduler
    /// between the two. The unmetered native executables (`oxiscript-w2c2`, `-unchecked`) do the same in `oxinative bench`
    /// (the native scheduler pump). `oxiscript-w2c2-fuel` (the pump does not accumulate fuel across turns) and Wasmtime
    /// (no pump in the harness) do not run these (no numbers are faked: the driver records a `skip` row).
    pub fn asynch(&self) -> bool {
        self.origin == Origin::Async
    }

    /// Why an engine does not run this workload, `None` when it does.
    pub fn skip_reason(&self, engine_id: &str) -> Option<&'static str> {
        if self.asynch() && (engine_id == "oxiscript-w2c2-fuel" || engine_id.contains("wasmtime")) {
            Some("async workload: this engine is not measured on async workloads (the fuel build does not total fuel across scheduler turns; Wasmtime has no pump in the harness)")
        } else {
            None
        }
    }
}

pub const WORKLOADS: &[Workload] = &[
    Workload { id: "awfy_mandelbrot", origin: Origin::Awfy, title: "AWFY Mandelbrot", track: Track::Base, n: 500, n_quick: 50, has_c: true, has_rust: true, n_meaning: "image size (upstream verifies 500 -> 191)" },
    Workload { id: "awfy_sieve", origin: Origin::Awfy, title: "AWFY Sieve", track: Track::Base, n: 500, n_quick: 10, has_c: true, has_rust: true, n_meaning: "sieves of 5000 (669 primes each)" },
    Workload { id: "awfy_bounce", origin: Origin::Awfy, title: "AWFY Bounce", track: Track::Base, n: 150, n_quick: 3, has_c: false, has_rust: false, n_meaning: "benchmark() runs (100 balls, 50 steps; upstream verifies 1331 bounces each)" },
    Workload { id: "awfy_list", origin: Origin::Awfy, title: "AWFY List", track: Track::Base, n: 15, n_quick: 3, has_c: false, has_rust: false, n_meaning: "benchmark() runs (upstream verifies a list of length 10)" },
    Workload { id: "awfy_nbody", origin: Origin::Awfy, title: "AWFY NBody", track: Track::Base, n: 250_000, n_quick: 1, has_c: false, has_rust: false, n_meaning: "advance steps (upstream verifies the energy for 1 and 250000 only; checksum 1 = verified)" },
    Workload { id: "awfy_permute", origin: Origin::Awfy, title: "AWFY Permute", track: Track::Base, n: 150, n_quick: 3, has_c: false, has_rust: false, n_meaning: "benchmark() runs (upstream verifies 8660 calls each)" },
    Workload { id: "awfy_queens", origin: Origin::Awfy, title: "AWFY Queens", track: Track::Base, n: 150, n_quick: 3, has_c: false, has_rust: false, n_meaning: "benchmark() runs (ten 8-queens solves each, verified true)" },
    Workload { id: "awfy_storage", origin: Origin::Awfy, title: "AWFY Storage", track: Track::Base, n: 13, n_quick: 3, has_c: false, has_rust: false, n_meaning: "benchmark() runs (tree of 5461 arrays; upstream verifies the count)" },
    Workload { id: "awfy_towers", origin: Origin::Awfy, title: "AWFY Towers", track: Track::Base, n: 20, n_quick: 3, has_c: false, has_rust: false, n_meaning: "benchmark() runs (13 disks, upstream verifies 8191 moves)" },
    Workload { id: "awfy_richards", origin: Origin::Awfy, title: "AWFY Richards", track: Track::Base, n: 1, n_quick: 1, has_c: false, has_rust: false, n_meaning: "benchmark() runs (OS scheduler simulation, verified upstream-side)" },
    Workload { id: "awfy_deltablue", origin: Origin::Awfy, title: "AWFY DeltaBlue", track: Track::Base, n: 2000, n_quick: 5, has_c: false, has_rust: false, n_meaning: "chain/projection test size (upstream innerBenchmarkLoop)" },
    Workload { id: "awfy_havlak", origin: Origin::Awfy, title: "AWFY Havlak", track: Track::Base, n: 1, n_quick: 1, has_c: false, has_rust: false, n_meaning: "inner iterations (loop recognition)" },
    Workload { id: "awfy_json", origin: Origin::Awfy, title: "AWFY Json", track: Track::Base, n: 10, n_quick: 1, has_c: false, has_rust: false, n_meaning: "benchmark() runs (parse a fixed document, verified)" },
    Workload { id: "awfy_cd", origin: Origin::Awfy, title: "AWFY CD", track: Track::Base, n: 10, n_quick: 2, has_c: false, has_rust: false, n_meaning: "aircraft (collision detection frames)" },
    Workload { id: "sort", origin: Origin::Own, title: "merge sort", track: Track::Base, n: 60_000, n_quick: 500, has_c: true, has_rust: true, n_meaning: "i32 keys" },
    Workload { id: "map_set", origin: Origin::Own, title: "Map/Set churn", track: Track::Stdlib, n: 20_000, n_quick: 200, has_c: false, has_rust: true, n_meaning: "inserts, lookups, removals each" },
    Workload { id: "string_template", origin: Origin::Own, title: "string template", track: Track::Base, n: 12_000, n_quick: 100, has_c: true, has_rust: true, n_meaning: "rows" },
    Workload { id: "json_tokenize", origin: Origin::Own, title: "JSON tokenizer", track: Track::Base, n: 6_000, n_quick: 50, has_c: true, has_rust: true, n_meaning: "records (about 80 bytes each)" },
    Workload { id: "tree", origin: Origin::Own, title: "tree alloc/walk", track: Track::Base, n: 13, n_quick: 6, has_c: true, has_rust: true, n_meaning: "tree depth (8 trees)" },
    Workload { id: "matmul", origin: Origin::Own, title: "matmul f64", track: Track::Base, n: 100, n_quick: 12, has_c: true, has_rust: true, n_meaning: "matrix dimension" },
    Workload { id: "async_chain", origin: Origin::Async, title: "async chain (suspend + resume)", track: Track::Base, n: 10_000, n_quick: 100, has_c: false, has_rust: true, n_meaning: "spawn + await round trips of one child task at a time" },
    Workload { id: "async_nest", origin: Origin::Async, title: "async nested await chain", track: Track::Base, n: 20, n_quick: 2, has_c: false, has_rust: true, n_meaning: "chains of 1000 nested awaited calls (trampoline past 64 levels)" },
    Workload { id: "async_spawn", origin: Origin::Async, title: "async spawn + join (task tree)", track: Track::Base, n: 12, n_quick: 2, has_c: false, has_rust: true, n_meaning: "rounds of a 511-task binary tree, all tasks alive at once" },
    Workload { id: "async_pingpong", origin: Origin::Async, title: "async ping-pong (mailbox)", track: Track::Base, n: 3_000, n_quick: 50, has_c: false, has_rust: true, n_meaning: "round trips between two tasks through a one-slot mailbox" },
    Workload { id: "async_cancel", origin: Origin::Async, title: "async cancel + defer cleanup", track: Track::Base, n: 20, n_quick: 2, has_c: false, has_rust: true, n_meaning: "rounds: a 255-task tree is cancelled, every defer runs" },
    Workload { id: "lib_levenshtein", origin: Origin::Lib, title: "levenshtein port vs fastest-levenshtein", track: Track::Base, n: 100, n_quick: 4, has_c: false, has_rust: false, n_meaning: "string pairs (100 to 999 bytes each) for distance(), one closest() per 8 pairs" },
    Workload { id: "lib_base64", origin: Origin::Lib, title: "base64 port vs base64-js", track: Track::Base, n: 20, n_quick: 2, has_c: false, has_rust: false, n_meaning: "12 KiB chunks, each encoded and decoded" },
    Workload { id: "lib_hex", origin: Origin::Lib, title: "hex port vs hex-lite", track: Track::Base, n: 15, n_quick: 2, has_c: false, has_rust: false, n_meaning: "8 KiB chunks, each encoded and decoded" },
    Workload { id: "lib_color", origin: Origin::Lib, title: "color port vs color-convert", track: Track::Base, n: 3000, n_quick: 40, has_c: false, has_rust: false, n_meaning: "colours (10 conversions each)" },
    Workload { id: "lib_semver", origin: Origin::Lib, title: "semver port vs semver", track: Track::Base, n: 400, n_quick: 20, has_c: false, has_rust: false, n_meaning: "version strings (parse, compare, diff, inc, then sort)" },
    Workload { id: "lib_duration", origin: Origin::Lib, title: "duration port vs iso8601-duration", track: Track::Base, n: 2000, n_quick: 30, has_c: false, has_rust: false, n_meaning: "ISO 8601 duration strings (parse, end, toSeconds)" },
    Workload { id: "lib_stackblur", origin: Origin::Lib, title: "stackblur port vs stackblur-canvas", track: Track::Base, n: 1, n_quick: 1, has_c: false, has_rust: false, n_meaning: "blur passes of radius 12 over a 512x384 RGBA image" },
];

/// The std-preview port a `lib_*` workload is the `OxiScript` twin of (`lib_base64` -> `base64`).
pub fn lib_port(id: &str) -> Option<&str> {
    find(id).filter(|w| w.origin == Origin::Lib).and_then(|w| w.id.strip_prefix("lib_"))
}

/// `std-preview` of the repository this crate was built from.
pub fn std_preview_root() -> PathBuf {
    repo_root().join("std-preview")
}

pub fn find(id: &str) -> Option<&'static Workload> {
    WORKLOADS.iter().find(|w| w.id == id)
}

/// `bench/oxiperf` of the repository this crate was built from.
pub fn bench_root() -> PathBuf {
    repo_root().join("bench/oxiperf")
}

/// The repository root: `OXI_PERF_REPO` when set (a bundle copied to a remote test machine, built elsewhere), else the
/// checkout this crate was built from.
fn repo_root() -> PathBuf {
    std::env::var_os("OXI_PERF_REPO").map_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../.."), PathBuf::from)
}

pub fn suite_file(id: &str, name: &str) -> PathBuf {
    bench_root().join("suites").join(id).join(name)
}

pub fn oxs_source(id: &str) -> String {
    let p = suite_file(id, "main.oxs");
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

pub fn port_source(port: &str) -> String {
    let p = std_preview_root().join(port).join(format!("{port}.oxs"));
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

/// A checksum disagreement between two executors of the same workload.
#[derive(Debug, PartialEq, Eq)]
pub struct Mismatch {
    pub expected: u32,
    pub expected_from: String,
    pub got: u32,
    pub got_from: String,
}

impl std::fmt::Display for Mismatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "checksum mismatch: {} gave {} but {} gave {}", self.expected_from, self.expected, self.got_from, self.got)
    }
}

/// Parse and validate a child record's `checksum` field as an exact non-negative `u32` integer.
/// Returns `None` for missing, null, negative, fractional, string, boolean, or out-of-range values.
pub fn parse_u32_checksum(v: &serde_json::Value) -> Option<u32> {
    v.get("checksum")
        .and_then(serde_json::Value::as_u64)
        .and_then(|c| u32::try_from(c).ok())
}

/// All executors must agree. Returns the common checksum or the first disagreement.
pub fn verify_checksums(results: &[(String, u32)]) -> Result<u32, Mismatch> {
    let (first_from, first) = results.first().expect("at least one result").clone();
    for (from, c) in &results[1..] {
        if *c != first {
            return Err(Mismatch { expected: first, expected_from: first_from, got: *c, got_from: from.clone() });
        }
    }
    Ok(first)
}

/// One run's checksum outcome: either a validated `u32` or the reason the run/checksum was invalid.
pub type ChecksumEntry = (String, Result<u32, String>);

/// Verify that every run for a workload produced a valid `u32` checksum and that all agree.
pub fn verify_run_checksums(results: &[ChecksumEntry]) -> Result<u32, String> {
    if results.is_empty() {
        return Err("no checksums recorded".into());
    }
    let mut valid = Vec::with_capacity(results.len());
    for (from, r) in results {
        match r {
            Ok(c) => valid.push((from.clone(), *c)),
            Err(reason) => return Err(format!("{from}: {reason}")),
        }
    }
    verify_checksums(&valid).map_err(|m| m.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matching_checksums_pass() {
        let r = vec![("a".to_string(), 7), ("b".to_string(), 7), ("c".to_string(), 7)];
        assert_eq!(verify_checksums(&r), Ok(7));
    }

    #[test]
    fn mismatch_is_detected_and_named() {
        let r = vec![("rust".to_string(), 7), ("node".to_string(), 7), ("oxs".to_string(), 8)];
        let e = verify_checksums(&r).unwrap_err();
        assert_eq!(e.got_from, "oxs");
        assert_eq!(e.expected_from, "rust");
        assert!(e.to_string().contains("oxs gave 8"));
    }

    #[test]
    fn every_workload_has_all_sources() {
        for w in WORKLOADS {
            for f in ["main.oxs", "main.js"] {
                assert!(suite_file(w.id, f).exists(), "{} {}", w.id, f);
            }
            assert_eq!(suite_file(w.id, "main.rs").exists(), w.has_rust, "{}", w.id);
            assert_eq!(suite_file(w.id, "main.c").exists(), w.has_c, "{}", w.id);
            if w.origin == Origin::Lib {
                let port = lib_port(w.id).expect("lib port");
                let dir = std_preview_root().join(port);
                assert!(dir.join(format!("{port}.oxs")).exists(), "{}: port source", w.id);
                let lic = std::fs::read_dir(dir.join("upstream")).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with("LICENSE"));
                assert!(lic, "{}: the vendored original must carry its licence", w.id);
                let oxs = oxs_source(w.id);
                assert!(oxs.contains(&format!("from \"./{port}\"")), "{}: main.oxs must import the port as shipped", w.id);
                let js = std::fs::read_to_string(suite_file(w.id, "main.js")).unwrap();
                assert!(js.contains(&format!("std-preview/{port}/upstream/")), "{}: main.js must run the vendored original", w.id);
            }
            if w.origin == Origin::Awfy {
                assert!(suite_file(w.id, "upstream/PIN").exists(), "{}: vendored upstream JS must carry its PIN file", w.id);
            }
        }
    }

    #[test]
    fn parse_u32_checksum_accepts_only_u32_integers() {
        assert_eq!(parse_u32_checksum(&serde_json::json!({"checksum": 0})), Some(0));
        assert_eq!(parse_u32_checksum(&serde_json::json!({"checksum": 42})), Some(42));
        assert_eq!(parse_u32_checksum(&serde_json::json!({"checksum": u32::MAX})), Some(u32::MAX));
        for bad in [
            serde_json::json!({}),
            serde_json::json!({"checksum": null}),
            serde_json::json!({"checksum": -7}),
            serde_json::json!({"checksum": 1.5}),
            serde_json::json!({"checksum": 1.0}),
            serde_json::json!({"checksum": "42"}),
            serde_json::json!({"checksum": true}),
            serde_json::json!({"checksum": u64::from(u32::MAX) + 1}),
        ] {
            assert_eq!(parse_u32_checksum(&bad), None, "must reject {bad}");
        }
    }

    #[test]
    fn verify_run_checksums_rejects_empty_and_invalid_entries() {
        assert!(verify_run_checksums(&[]).is_err());
        let bad = vec![("rust".to_string(), Ok(7)), ("node".to_string(), Err("missing checksum".into()))];
        let err = verify_run_checksums(&bad).unwrap_err();
        assert!(err.contains("node") && err.contains("missing checksum"));
        let ok = vec![("rust".to_string(), Ok(7)), ("node".to_string(), Ok(7))];
        assert_eq!(verify_run_checksums(&ok), Ok(7));
    }
}
