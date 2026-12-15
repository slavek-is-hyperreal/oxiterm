//! Toolchain discovery and the build pipeline: wasm -> (validate, inspect) -> w2c2 -> C -> cc -> exe.

use crate::{glue, inspect};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

const HOST_C: &str = include_str!("../host/oxihost.c");
const HOST_H: &str = include_str!("../host/oxihost.h");

/// Where the external pieces live. Nothing is hard-coded: see `scripts/w2c2/fetch.sh`.
#[derive(Clone, Debug)]
pub struct Toolchain {
    /// The `w2c2` translator binary (`OXI_W2C2`, else `$OXI_W2C2_SRC/w2c2/w2c2`).
    pub w2c2: PathBuf,
    /// Directory with `w2c2_base.h` (`OXI_W2C2_SRC/w2c2`).
    pub include: PathBuf,
    /// `liboxiscript_native_host.a` (`OXI_NATIVE_HOST_LIB`, else next to the running executable).
    pub host_lib: PathBuf,
    /// The C compiler (`OXI_CC`, `CC`, else `cc`).
    pub cc: String,
    /// Identity of the w2c2 source (`git rev-parse HEAD` of the checkout), part of the cache key.
    pub w2c2_commit: String,
}

fn find_host_lib() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("OXI_NATIVE_HOST_LIB") {
        return Some(PathBuf::from(p));
    }
    let exe = std::env::current_exe().ok()?;
    let mut dir = exe.parent()?.to_path_buf();
    for _ in 0..3 {
        let cand = dir.join("liboxiscript_native_host.a");
        if cand.is_file() {
            return Some(cand);
        }
        dir = dir.parent()?.to_path_buf();
    }
    None
}

impl Toolchain {
    /// Discover only the `w2c2` translator and its headers (without requiring the PC Rust host staticlib).
    pub fn discover_translator() -> Result<(PathBuf, PathBuf, String), String> {
        let src = std::env::var("OXI_W2C2_SRC").map(PathBuf::from).map_err(|_| "OXI_W2C2_SRC is not set (run scripts/w2c2/fetch.sh)".to_string())?;
        let include = src.join("w2c2");
        let w2c2 = std::env::var("OXI_W2C2").map(PathBuf::from).unwrap_or_else(|_| include.join("w2c2"));
        if !w2c2.is_file() {
            return Err(format!("{} not found (run scripts/w2c2/fetch.sh)", w2c2.display()));
        }
        if !include.join("w2c2_base.h").is_file() {
            return Err(format!("{}/w2c2_base.h not found", include.display()));
        }
        let w2c2_commit = Command::new("git")
            .arg("-C")
            .arg(&src)
            .args(["rev-parse", "HEAD"])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map_or_else(|| "unknown".into(), |o| String::from_utf8_lossy(&o.stdout).trim().to_string());
        Ok((w2c2, include, w2c2_commit))
    }

    /// `Err` carries the reason (used for the "unavailable" notes of OxiPerf).
    pub fn discover() -> Result<Toolchain, String> {
        let (w2c2, include, w2c2_commit) = Self::discover_translator()?;
        let host_lib = find_host_lib().ok_or("liboxiscript_native_host.a not found (cargo build -p oxiscript-native-host, or set OXI_NATIVE_HOST_LIB)")?;
        if !host_lib.is_file() {
            return Err(format!("{} not found", host_lib.display()));
        }
        let cc = std::env::var("OXI_CC").or_else(|_| std::env::var("CC")).unwrap_or_else(|_| "cc".into());
        Ok(Toolchain { w2c2, include, host_lib, cc, w2c2_commit })
    }
}

/// Default C optimization level for release native builds (`-O3`).
pub const DEFAULT_CC_OPT: &str = "3";
/// Default LTO setting (`-flto` in compile and link) so split-file runtime fast paths inline.
pub const DEFAULT_LTO: bool = true;
/// Default functions per generated C file (`w2c2 -f`; `0` emits a single C file).
pub const DEFAULT_SPLIT: usize = 150;

fn parse_cc_opt(v: &str) -> Option<String> {
    match v.trim() {
        "0" | "1" | "2" | "3" | "s" | "z" => Some(v.trim().to_string()),
        _ => None,
    }
}

fn parse_lto(v: &str) -> Option<bool> {
    match v.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "on" => Some(true),
        "0" | "false" | "off" => Some(false),
        _ => None,
    }
}

fn parse_split(v: &str) -> Option<usize> {
    v.trim().parse::<usize>().ok()
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)]
pub struct BuildOptions {
    /// `-O` level of the C compiler for the generated code and the driver (`"3"`, `"2"`, `"1"`, `"0"`, `"s"`, `"z"`).
    /// `BuildOptions::default()` reads `OXI_NATIVE_CC_OPT` when set (default `"3"`).
    pub opt: String,
    /// Enable link-time optimization (`-flto` at compile and link time) so runtime fast paths
    /// (`oxi_retain`, `oxi_release`, allocator) across split translation units inline into user code.
    /// `BuildOptions::default()` reads `OXI_NATIVE_LTO` (`0`/`1`, `false`/`true`, `off`/`on`) when set (default `true`).
    pub lto: bool,
    /// `W2C2_RUNTIME_CHECKS=1`: memory, table and indirect-call checks trap instead of being UB.
    /// Needed for trap parity with wasmi; `false` is the unchecked speed variant (reported separately).
    pub checks: bool,
    /// Enable D-48 in-module fuel and 512-frame call-depth metering (`true` = `on`, `false` = `off`).
    /// Default `false` (`off`, owner decision D-50): builds without fuel instrumentation for full
    /// native speed, keeping wall-clock, memory, and C-stack limits. Untrusted code (hosting,
    /// shared servers) MUST set `fuel: true` (`BuildOptions::hosting()`).
    pub fuel: bool,
    /// Explicit opt-in required to combine `fuel: true` (the hosting / untrusted-code mode) with
    /// `checks: false` (`W2C2_RUNTIME_CHECKS` off, which makes out-of-bounds memory and table
    /// accesses undefined behaviour in C). Default `false`: `build_exe` and `emit_c` refuse
    /// `fuel && !checks` unless this field is `true` (BA-2b2r2-11).
    pub allow_unchecked_untrusted: bool,
    /// Functions per generated C file (`w2c2 -f`; `0` = single C file), compiled in parallel.
    /// `BuildOptions::default()` reads `OXI_NATIVE_SPLIT` when set (default `150`).
    pub split: usize,
    /// Parallel `cc` processes.
    pub jobs: usize,
    /// Cache root (default: `$TMPDIR/oxi-native-cache`, else `$XDG_CACHE_HOME`/`~/.cache` + `oxiscript/native`; never `/tmp`).
    /// Must be a real directory owned by this user; a world-writable one is refused, a group-writable one is set to 0700.
    pub cache_dir: Option<PathBuf>,
    /// Optional host ceiling for input `.wasm` module size in bytes (`None` = disabled for local builds).
    pub max_module_bytes: Option<usize>,
}

impl BuildOptions {
    /// Release native build options (`-O3`, LTO enabled, split `150`, `fuel: false`), independent of environment overrides.
    #[must_use]
    pub fn release() -> Self {
        BuildOptions {
            opt: DEFAULT_CC_OPT.into(),
            lto: DEFAULT_LTO,
            checks: true,
            fuel: false,
            allow_unchecked_untrusted: false,
            split: DEFAULT_SPLIT,
            jobs: 3,
            cache_dir: None,
            max_module_bytes: None,
        }
    }

    /// Hosting / untrusted-code native build options (`fuel: true`, `checks: true`, `-O3`, LTO enabled).
    /// Any server or hosting path executing untrusted native modules MUST use `fuel: true` (D-50).
    #[must_use]
    pub fn hosting() -> Self {
        BuildOptions {
            fuel: true,
            ..Self::release()
        }
    }

    /// Pre-8.Perf.2a baseline build options (`-O2`, LTO disabled, split `150`, `fuel: false`) for before/after comparison.
    #[must_use]
    pub fn legacy_o2() -> Self {
        BuildOptions {
            opt: "2".into(),
            lto: false,
            checks: true,
            fuel: false,
            allow_unchecked_untrusted: false,
            split: DEFAULT_SPLIT,
            jobs: 3,
            cache_dir: None,
            max_module_bytes: None,
        }
    }
}

impl Default for BuildOptions {
    fn default() -> Self {
        let opt = std::env::var("OXI_NATIVE_CC_OPT").ok().and_then(|v| parse_cc_opt(&v)).unwrap_or_else(|| DEFAULT_CC_OPT.into());
        let lto = std::env::var("OXI_NATIVE_LTO").ok().and_then(|v| parse_lto(&v)).unwrap_or(DEFAULT_LTO);
        let split = std::env::var("OXI_NATIVE_SPLIT").ok().and_then(|v| parse_split(&v)).unwrap_or(DEFAULT_SPLIT);
        BuildOptions { opt, lto, checks: true, fuel: false, allow_unchecked_untrusted: false, split, jobs: 3, cache_dir: None, max_module_bytes: None }
    }
}

#[derive(Clone, Debug)]
pub struct NativeExe {
    pub path: PathBuf,
    pub bytes: u64,
    /// Wall time of w2c2 + cc + link (the recorded time of the original build when cached).
    pub build_ms: f64,
    pub cached: bool,
    /// Built with `W2C2_RUNTIME_CHECKS=1` (required for untrusted/hosting code and differential parity).
    pub checked: bool,
    /// Built with D-48 fuel and depth metering enabled (`true` = `on`, `false` = `off`).
    pub fuel: bool,
}

impl NativeExe {
    /// Whether the executable was built with `W2C2_RUNTIME_CHECKS=1` (`self.checked`).
    #[must_use]
    pub fn is_checked(&self) -> bool {
        self.checked
    }
}

pub(crate) fn run(cmd: &mut Command, what: &str) -> Result<(), String> {
    let out = cmd.stdin(Stdio::null()).output().map_err(|e| format!("{what}: {e}"))?;
    if !out.status.success() {
        return Err(format!("{what} failed ({}):\n{}", out.status, String::from_utf8_lossy(&out.stderr).lines().take(40).collect::<Vec<_>>().join("\n")));
    }
    Ok(())
}

// ---------------------------------------------------------------- the loader's verdict (BAD ACTOR N1, N3, N9)

/// Run the real loader of `oxiscript-runtime` (the code path behind `Host::instantiate`: size, target policy,
/// start section, export table, ABI version, scratch region, reserved names, duplicate imports, limits) on the
/// module before any C is written, so the native path can never be laxer than wasmi. `oxi_init` runs under a
/// fuel of 1 and stops at once: only a *rejection* counts. The memory ceiling is the module's own initial size
/// (capped), so nothing big is allocated here.
pub(crate) fn loader_preflight(wasm: &[u8], info: &inspect::ModuleInfo, max_module_bytes: Option<usize>) -> Result<(), String> {
    use oxiscript_runtime::{Error, Grants, Host, HostOptions, Limits};
    if info.initial_pages > 8192 {
        return Err("OXS-E0409: initial memory above 8192 pages (512 MiB)".into());
    }
    let limits = Limits { fuel_per_call: 1, max_memory_pages: info.initial_pages.max(1), max_module_bytes, ..Limits::default() };
    let host = Host::with_options(
        limits,
        HostOptions {
            max_target: oxiscript_abi::target::Target::Server,
            ignore_limit_requests: true,
            module_limit_hint: Some("host: oxiscript-native loader preflight (set BuildOptions::max_module_bytes to raise or None to disable)".into()),
            ..HostOptions::default()
        },
    );
    let caps = oxiscript_native_host::Caps::new();
    host.register(caps.log.clone())?;
    host.register(caps.state.clone())?;
    host.register(caps.timer.clone())?;
    match host.instantiate(wasm, Grants::all()) {
        Err(Error::Rejected(r)) => Err(format!("{}: refused by the runtime's loader: {}", r.code, r.message)),
        _ => Ok(()),
    }
}

// ---------------------------------------------------------------- the cache (BAD ACTOR N2, N6, N7)

extern "C" {
    fn geteuid() -> u32;
}

fn euid() -> u32 {
    // SAFETY: geteuid has no preconditions.
    unsafe { geteuid() }
}

/// Default root: `$TMPDIR/oxi-native-cache` when TMPDIR is set (the harness convention), else
/// `$XDG_CACHE_HOME` or `~/.cache` + `oxiscript/native`. Never `/tmp`.
fn default_root() -> Result<PathBuf, String> {
    if let Some(t) = std::env::var_os("TMPDIR").filter(|t| !t.is_empty()) {
        return Ok(PathBuf::from(t).join("oxi-native-cache"));
    }
    if let Some(x) = std::env::var_os("XDG_CACHE_HOME").filter(|t| !t.is_empty()) {
        return Ok(PathBuf::from(x).join("oxiscript/native"));
    }
    let home = std::env::var_os("HOME").filter(|t| !t.is_empty()).ok_or("no cache directory: set TMPDIR, XDG_CACHE_HOME or HOME (the cache is never put in /tmp)")?;
    Ok(PathBuf::from(home).join(".cache/oxiscript/native"))
}

fn mkdir_private(p: &Path) -> Result<(), String> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(p).map_err(|e| format!("{}: {e}", p.display()))
}

/// The root must be a real directory owned by us and not writable by others. A root that only the group
/// can write is tightened to 0700 (it is ours); a world-writable one is refused.
fn check_root(root: &Path) -> Result<(), String> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    mkdir_private(root)?;
    let m = std::fs::symlink_metadata(root).map_err(|e| format!("{}: {e}", root.display()))?;
    if !m.file_type().is_dir() {
        return Err(format!("cache root {} is not a directory (or is a symlink)", root.display()));
    }
    if m.uid() != euid() {
        return Err(format!("cache root {} is owned by uid {}, not by this user", root.display(), m.uid()));
    }
    let mode = m.permissions().mode() & 0o777;
    if mode & 0o002 != 0 {
        return Err(format!("cache root {} is world-writable (mode {mode:o}); refusing to use it", root.display()));
    }
    if mode & 0o077 != 0 {
        std::fs::set_permissions(root, std::fs::Permissions::from_mode(0o700)).map_err(|e| format!("{}: {e}", root.display()))?;
    }
    Ok(())
}

fn sha_file(p: &Path) -> std::io::Result<String> {
    use std::io::Read;
    let mut f = std::fs::File::open(p)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex(&h.finalize()))
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// `sha_file` of a big file that does not change (the host library), once per process and (length, mtime).
fn sha_file_memo(p: &Path) -> Result<String, String> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    type Key = (PathBuf, u64, Option<std::time::SystemTime>);
    static MEMO: OnceLock<Mutex<HashMap<Key, String>>> = OnceLock::new();
    let m = std::fs::metadata(p).map_err(|e| format!("{}: {e}", p.display()))?;
    let k = (p.to_path_buf(), m.len(), m.modified().ok());
    let memo = MEMO.get_or_init(Mutex::default);
    if let Some(h) = memo.lock().unwrap().get(&k) {
        return Ok(h.clone());
    }
    let h = sha_file(p).map_err(|e| format!("{}: {e}", p.display()))?;
    memo.lock().unwrap().insert(k, h.clone());
    Ok(h)
}

/// C flags that make `double` and `float` arithmetic IEEE-754 at every step, as WebAssembly requires (D-48).
///
/// 32-bit x86 `gcc` computes on the x87 FPU by default: intermediates have 80 bits (a 15-bit exponent and a 64-bit mantissa),
/// so results differ from wasmi (and from Rust, which uses SSE2) in overflow, underflow and double rounding; AWFY Mandelbrot
/// gave 255 where 191 is right (found on the Eee PC, 2026-12-05). With SSE2 (every x86 CPU since the Pentium 4 and Pentium M
/// Dothan) `-msse2 -mfpmath=sse` is exact and as fast as before. Without SSE2 `-ffloat-store -fexcess-precision=standard`
/// only rounds the mantissa to the declared type at stores, several times slower, and still keeps the x87 exponent range in
/// registers (checked on the Eee: `1e308 * 10 / 10` stays 1e308, IEEE says infinity), so the result is NOT fully
/// IEEE-conformant: an x86 CPU without SSE2 cannot run the native path with full determinism. 64-bit targets need nothing (SSE is the ABI).
#[must_use]
pub fn float_flags() -> Vec<String> {
    #[cfg(target_arch = "x86")]
    {
        let sse2 = std::fs::read_to_string("/proc/cpuinfo").map(|s| s.lines().any(|l| l.starts_with("flags") && l.split_whitespace().any(|f| f == "sse2"))).unwrap_or(false);
        if sse2 {
            return vec!["-msse2".into(), "-mfpmath=sse".into()];
        }
        return vec!["-ffloat-store".into(), "-fexcess-precision=standard".into()];
    }
    #[cfg(not(target_arch = "x86"))]
    Vec::new()
}

/// Everything that decides what `cc` is asked to do, in one place: the key and the build use the same list.
#[must_use]
pub fn cc_flags(tc: &Toolchain, o: &BuildOptions) -> Vec<String> {
    let mut f: Vec<String> = vec![format!("-O{}", o.opt), "-ffp-contract=off".into(), "-fno-strict-aliasing".into(), "-w".into(), "-I".into(), tc.include.display().to_string(), "-I.".into()];
    if o.lto {
        f.push("-flto".into());
    }
    f.extend(float_flags());
    if o.checks {
        f.push("-DW2C2_RUNTIME_CHECKS=1".into());
    }
    f
}

/// Linker flags for `cc` when linking object files with `host_lib`.
///
/// With `o.lto`, `-flto`, `-O<opt>`, `-ffp-contract=off`, `-fno-strict-aliasing` and [`float_flags`]
/// are repeated at link time so LTO code generation preserves optimization level and IEEE-754 float semantics.
#[must_use]
pub fn link_flags(o: &BuildOptions) -> Vec<String> {
    let mut f = Vec::new();
    if o.lto {
        f.push("-flto".into());
        f.push(format!("-O{}", o.opt));
        f.push("-ffp-contract=off".into());
        f.push("-fno-strict-aliasing".into());
        f.extend(float_flags());
    }
    f.extend(["-lpthread", "-ldl", "-lm", "-Wl,--gc-sections", "-o"].into_iter().map(str::to_string));
    f
}

/// The version of the generator: the sources that decide the shape of the C and of the checks.
const GENERATOR_SOURCES: [&str; 3] = [include_str!("glue.rs"), include_str!("inspect.rs"), include_str!("tool.rs")];

fn resolve_cc(cc: &str) -> PathBuf {
    if cc.contains('/') {
        return PathBuf::from(cc);
    }
    std::env::var_os("PATH")
        .and_then(|p| std::env::split_paths(&p).map(|d| d.join(cc)).find(|c| c.is_file()))
        .unwrap_or_else(|| PathBuf::from(cc))
}

fn cache_key(tc: &Toolchain, wasm: &[u8], o: &BuildOptions) -> Result<String, String> {
    let mut h = Sha256::new();
    let mut part = |name: &str, bytes: &[u8]| {
        h.update(name.as_bytes());
        h.update((bytes.len() as u64).to_le_bytes());
        h.update(bytes);
    };
    part("wasm", wasm);
    part("fuel", if o.fuel { b"on" } else { b"off" });
    part("flags", cc_flags(tc, o).join("\u{1}").as_bytes());
    part("link", link_flags(o).join("\u{1}").as_bytes());
    part("split", o.split.to_string().as_bytes());
    part("w2c2-commit", tc.w2c2_commit.as_bytes());
    part("w2c2-binary", &std::fs::read(&tc.w2c2).map_err(|e| format!("{}: {e}", tc.w2c2.display()))?);
    // every header of the include directory (w2c2_base.h and what it includes), by name and content
    let mut headers: Vec<PathBuf> = std::fs::read_dir(&tc.include).map_err(|e| format!("{}: {e}", tc.include.display()))?.filter_map(Result::ok).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "h")).collect();
    headers.sort();
    for p in &headers {
        part(&p.file_name().unwrap_or_default().to_string_lossy(), &std::fs::read(p).map_err(|e| e.to_string())?);
    }
    part("include-dir", tc.include.display().to_string().as_bytes());
    part("driver-c", HOST_C.as_bytes());
    part("driver-h", HOST_H.as_bytes());
    // the guest thread's stack (BA-2b2r2-08) follows constants of the ABI crate, which no source text above contains
    part("guest-stack", crate::glue::guest_stack_bytes().to_string().as_bytes());
    for (k, src) in GENERATOR_SOURCES.iter().enumerate() {
        part(&format!("generator-{k}"), src.as_bytes());
    }
    part("host-lib", sha_file_memo(&tc.host_lib)?.as_bytes());
    let cc_path = resolve_cc(&tc.cc);
    part("cc-path", cc_path.display().to_string().as_bytes());
    let cc_v = Command::new(&tc.cc).arg("--version").output().map(|o| o.stdout).unwrap_or_default();
    part("cc-version", &cc_v);
    part("cc-binary", sha_file_memo(&cc_path).unwrap_or_default().as_bytes());
    Ok(hex(&h.finalize()[..16]))
}

/// A cache entry is trusted only if it is ours, closed to others, matches the requested fuel mode,
/// and the executable still has the hash recorded when it was built.
fn entry_ok(dir: &Path, expected_fuel: bool) -> bool {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let exe = dir.join("oxi-native-exe");
    let fuel_file = dir.join("fuel_mode");
    let ours = |p: &Path| std::fs::symlink_metadata(p).is_ok_and(|m| m.uid() == euid() && m.permissions().mode() & 0o022 == 0 && !m.file_type().is_symlink());
    if !ours(dir) || !ours(&exe) || !ours(&fuel_file) || !std::fs::symlink_metadata(&exe).is_ok_and(|m| m.is_file()) {
        return false;
    }
    let expected_mode = if expected_fuel { "on" } else { "off" };
    if std::fs::read_to_string(&fuel_file).map_or(true, |s| s.trim() != expected_mode) {
        return false;
    }
    let recorded = std::fs::read_to_string(dir.join("exe.sha256")).unwrap_or_default();
    sha_file(&exe).is_ok_and(|h| h == recorded.trim())
}

fn nonce() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
    format!("{}-{:?}-{}-{t}", std::process::id(), std::thread::current().id(), N.fetch_add(1, Ordering::Relaxed)).replace(['(', ')', ' '], "")
}

fn cached(dir: &Path, checked: bool, fuel: bool) -> Result<NativeExe, String> {
    let exe = dir.join("oxi-native-exe");
    let bytes = std::fs::metadata(&exe).map_err(|e| e.to_string())?.len();
    let build_ms = std::fs::read_to_string(dir.join("build_ms")).ok().and_then(|t| t.trim().parse().ok()).unwrap_or(0.0);
    Ok(NativeExe { path: exe, bytes, build_ms, cached: true, checked, fuel })
}

/// Vet `wasm` and bring it into the shape of the requested fuel mode (shared by `build_exe` and `emit_c`): `fuel: on` accepts
/// only genuine meter output (`meter::verify`), `fuel: off` verifies and strips instrumented input and refuses forged or partial
/// counters.
fn prepare<'a>(wasm: &'a [u8], o: &BuildOptions) -> Result<(std::borrow::Cow<'a, [u8]>, inspect::ModuleInfo), String> {
    if o.fuel && !o.checks && !o.allow_unchecked_untrusted {
        return Err("refusing fuel=on with checks=false (disabling W2C2_RUNTIME_CHECKS makes out-of-bounds memory/table accesses undefined behaviour in C; set allow_unchecked_untrusted: true to override)".into());
    }
    let raw_info = inspect::inspect(wasm)?;
    inspect::check_supported(&raw_info, &oxiscript_native_host::provided_interfaces())?;
    loader_preflight(wasm, &raw_info, o.max_module_bytes)?;
    Ok(if o.fuel {
        // BA-2b2-01/02: in fuel=on mode, refuse modules without genuine meter counters before the
        // cache is consulted so a cached executable cannot skip verification.
        oxiscript_wasm::meter::verify(wasm)
            .map_err(|e| format!("refused for a native build with fuel=on (D-48 fuel counters): {e}"))?;
        (std::borrow::Cow::Borrowed(wasm), raw_info)
    } else if raw_info.exports_budget || raw_info.exports_depth || raw_info.exports_unlimited {
        // D-50 fuel=off mode: strip genuine compiler meter instrumentation so the native binary
        // executes uninstrumented at full speed; forged/partial counters are still refused.
        oxiscript_wasm::meter::verify(wasm)
            .map_err(|e| format!("refused for stripping in fuel=off build (forged or partial counters): {e}"))?;
        let stripped = oxiscript_wasm::meter::strip(wasm)
            .map_err(|e| format!("failed to strip fuel instrumentation for fuel=off build: {e}"))?;
        let stripped_info = inspect::inspect(&stripped)?;
        inspect::check_supported(&stripped_info, &oxiscript_native_host::provided_interfaces())?;
        (std::borrow::Cow::Owned(stripped), stripped_info)
    } else {
        (std::borrow::Cow::Borrowed(wasm), raw_info)
    })
}

/// Build `wasm` into a native executable (cached by content).
pub fn build_exe(tc: &Toolchain, wasm: &[u8], o: &BuildOptions) -> Result<NativeExe, String> {
    use std::os::unix::fs::PermissionsExt;
    let (effective_wasm, info) = prepare(wasm, o)?;
    let root = match &o.cache_dir {
        Some(r) => r.clone(),
        None => default_root()?,
    };
    check_root(&root)?;
    let key = cache_key(tc, &effective_wasm, o)?;
    let dir = root.join(&key);
    if dir.exists() {
        if entry_ok(&dir, o.fuel) {
            return cached(&dir, o.checks, o.fuel);
        }
        // broken or tampered entry: move it aside and rebuild
        let aside = root.join(format!("{key}.bad.{}", nonce()));
        if std::fs::rename(&dir, &aside).is_ok() {
            let _ = std::fs::remove_dir_all(&aside);
        }
    }
    // a private work directory per build (threads of one process and several processes never share one)
    let work = root.join(format!("{key}.tmp.{}", nonce()));
    mkdir_private(&work)?;
    let t0 = Instant::now();
    let r = build_in(tc, &effective_wasm, &info, o, &work);
    if let Err(e) = r {
        let _ = std::fs::remove_dir_all(&work);
        return Err(e);
    }
    let build_ms = t0.elapsed().as_secs_f64() * 1e3;
    let exe_in_work = work.join("oxi-native-exe");
    std::fs::set_permissions(&exe_in_work, std::fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
    let sha = sha_file(&exe_in_work).map_err(|e| e.to_string())?;
    std::fs::write(work.join("exe.sha256"), format!("{sha}\n")).map_err(|e| e.to_string())?;
    let fuel_path = work.join("fuel_mode");
    std::fs::write(&fuel_path, if o.fuel { "on\n" } else { "off\n" }).map_err(|e| e.to_string())?;
    std::fs::set_permissions(&fuel_path, std::fs::Permissions::from_mode(0o600)).map_err(|e| e.to_string())?;
    let _ = std::fs::write(work.join("build_ms"), format!("{build_ms:.1}\n"));
    if std::fs::rename(&work, &dir).is_err() {
        // someone else installed an entry first: use it only if it verifies
        let _ = std::fs::remove_dir_all(&work);
        if entry_ok(&dir, o.fuel) {
            return cached(&dir, o.checks, o.fuel);
        }
        return Err(format!("cache entry {} exists but does not verify", dir.display()));
    }
    let bytes = std::fs::metadata(dir.join("oxi-native-exe")).map_err(|e| e.to_string())?.len();
    Ok(NativeExe { path: dir.join("oxi-native-exe"), bytes, build_ms, cached: false, checked: o.checks, fuel: o.fuel })
}

/// Write the C sources of a module into `dir` (which must exist) and stop there: `oxi.wasm`, w2c2's output (`oxi.h`, `oxi.c` or
/// `oxi_*.c` per `o.split`), the per-module glue `oxi_glue.c` and the fixed driver `oxihost.c`/`oxihost.h`. This is the front half
/// of `build_exe` for a target that has its own C compiler and runtime (a microcontroller firmware: scripts/boards/esp32s3); the
/// back half (compile, link with the host library) is the caller's. The module is vetted exactly like `build_exe` does.
///
/// The fuel mode is `o.fuel`, exactly as for `build_exe` (BA-2b2r2-01): `off` strips verified instrumentation, `on` keeps it and
/// emits `oxi_fuel_enabled = 1`. Files a previous run left in `dir` under the generated names are removed first (BA-2b2r2-02), so
/// a build that globs `*.c` never picks up a stale `oxi_N.c` of another `--split`; a symlink under one of those names is refused.
pub fn emit_c(tc: &Toolchain, wasm: &[u8], o: &BuildOptions, dir: &Path) -> Result<(), String> {
    let (effective_wasm, info) = prepare(wasm, o)?;
    check_out_dir(dir)?;
    clear_generated(dir)?;
    emit_in(tc, &effective_wasm, &info, o, dir)
}

/// Whether `name` is one of the files `emit_in` (and w2c2 under it) writes.
pub(crate) fn is_generated_name(name: &str) -> bool {
    let stem = glue::STEM;
    // w2c2's split files are `<prefix>.s<10 digits>.c`
    let split_part = name.strip_suffix(".c").and_then(|n| n.rsplit_once(".s")).is_some_and(|(p, d)| !p.is_empty() && d.len() == 10 && d.bytes().all(|b| b.is_ascii_digit()));
    split_part || name == format!("{stem}.wasm") || name == format!("{stem}.c") || name == format!("{stem}.h") || name == format!("{stem}_glue.c") || name == "oxihost.c" || name == "oxihost.h"
}

/// The output directory of `emit_c` must be ours and not world-writable (BA-2b2r2-02): otherwise another user
/// could swap a generated file for a symlink between the clean-up and the writes. A symlink to a directory is fine.
pub(crate) fn check_out_dir(dir: &Path) -> Result<(), String> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let m = std::fs::metadata(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    if !m.is_dir() {
        return Err(format!("{} is not a directory", dir.display()));
    }
    if m.uid() != euid() {
        return Err(format!("{} is owned by uid {}, not by this user", dir.display(), m.uid()));
    }
    let mode = m.permissions().mode() & 0o777;
    if mode & 0o002 != 0 {
        return Err(format!("{} is world-writable (mode {mode:o}); refusing to write C sources there", dir.display()));
    }
    Ok(())
}

fn clear_generated(dir: &Path) -> Result<(), String> {
    for e in std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let e = e.map_err(|e| e.to_string())?;
        let name = e.file_name().to_string_lossy().to_string();
        if !is_generated_name(&name) {
            continue;
        }
        let ft = e.file_type().map_err(|e| e.to_string())?;
        if !ft.is_file() {
            return Err(format!("{}: refusing to overwrite a non-regular file (symlink or directory)", e.path().display()));
        }
        std::fs::remove_file(e.path()).map_err(|er| format!("{}: {er}", e.path().display()))?;
    }
    Ok(())
}

fn build_in(tc: &Toolchain, wasm: &[u8], info: &inspect::ModuleInfo, o: &BuildOptions, work: &Path) -> Result<(), String> {
    emit_in(tc, wasm, info, o, work)?;
    compile_in(tc, o, work)
}

fn emit_in(tc: &Toolchain, wasm: &[u8], info: &inspect::ModuleInfo, o: &BuildOptions, work: &Path) -> Result<(), String> {
    let wasm_path = work.join(format!("{}.wasm", glue::STEM));
    std::fs::write(&wasm_path, wasm).map_err(|e| e.to_string())?;
    std::fs::write(work.join("oxihost.c"), HOST_C).map_err(|e| e.to_string())?;
    std::fs::write(work.join("oxihost.h"), HOST_H).map_err(|e| e.to_string())?;
    std::fs::write(work.join("oxi_glue.c"), glue::generate(info, o.fuel)).map_err(|e| e.to_string())?;
    run(Command::new(&tc.w2c2).args(["-f", &o.split.to_string(), "-t", "1"]).arg(format!("{}.wasm", glue::STEM)).arg(format!("{}.c", glue::STEM)).current_dir(work), "w2c2")?;
    Ok(())
}

fn compile_in(tc: &Toolchain, o: &BuildOptions, work: &Path) -> Result<(), String> {
    let mut sources: Vec<String> = std::fs::read_dir(work)
        .map_err(|e| e.to_string())?
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| std::path::Path::new(n).extension().is_some_and(|x| x == "c"))
        .collect();
    sources.sort();
    let flags = cc_flags(tc, o);
    // compile in parallel (at most `jobs` at a time)
    let mut running: Vec<(String, std::process::Child)> = Vec::new();
    let mut objs = Vec::new();
    let wait_one = |running: &mut Vec<(String, std::process::Child)>| -> Result<(), String> {
        let (name, mut ch) = running.remove(0);
        let out = ch.wait_with_output_compat()?;
        if !out.0 {
            return Err(format!("cc failed on {name}:\n{}", out.1));
        }
        Ok(())
    };
    for s in &sources {
        let obj = s.replace(".c", ".o");
        objs.push(obj.clone());
        let ch = Command::new(&tc.cc).args(&flags).args(["-c", s, "-o", &obj]).current_dir(work).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().map_err(|e| format!("cc: {e}"))?;
        running.push((s.clone(), ch));
        if running.len() >= o.jobs.max(1) {
            wait_one(&mut running)?;
        }
    }
    while !running.is_empty() {
        wait_one(&mut running)?;
    }
    let lflags = link_flags(o);
    run(Command::new(&tc.cc).args(&objs).arg(&tc.host_lib).args(&lflags).arg("oxi-native-exe").current_dir(work), "link")?;
    Ok(())
}

trait ChildExt {
    fn wait_with_output_compat(&mut self) -> Result<(bool, String), String>;
}

impl ChildExt for std::process::Child {
    fn wait_with_output_compat(&mut self) -> Result<(bool, String), String> {
        use std::io::Read;
        let mut err = String::new();
        if let Some(mut e) = self.stderr.take() {
            let mut buf = Vec::new();
            let _ = e.read_to_end(&mut buf);
            err = String::from_utf8_lossy(&buf).lines().take(40).collect::<Vec<_>>().join("\n");
        }
        let st = self.wait().map_err(|e| e.to_string())?;
        Ok((st.success(), err))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    fn dummy_toolchain(dir: &Path) -> Toolchain {
        let include = dir.join("include");
        std::fs::create_dir_all(&include).unwrap();
        std::fs::write(include.join("w2c2_base.h"), b"/* test */\n").unwrap();
        let w2c2 = dir.join("w2c2");
        std::fs::write(&w2c2, b"fake-w2c2").unwrap();
        let host_lib = dir.join("liboxiscript_native_host.a");
        std::fs::write(&host_lib, b"fake-host-lib").unwrap();
        Toolchain { w2c2, include, host_lib, cc: "cc".into(), w2c2_commit: "deadbeef".into() }
    }

    struct EnvGuard(&'static str, Option<std::ffi::OsString>);
    impl EnvGuard {
        fn set(key: &'static str, val: Option<&str>) -> Self {
            let prev = std::env::var_os(key);
            match val {
                Some(v) => std::env::set_var(key, v),
                None => std::env::remove_var(key),
            }
            Self(key, prev)
        }
    }
    impl Drop for EnvGuard {
        fn drop(&mut self) {
            match &self.1 {
                Some(v) => std::env::set_var(self.0, v),
                None => std::env::remove_var(self.0),
            }
        }
    }

    #[test]
    fn release_and_legacy_options_match_expected_defaults() {
        let rel = BuildOptions::release();
        assert_eq!(rel.opt, "3");
        assert!(rel.lto);
        assert!(rel.checks);
        assert!(!rel.fuel);
        assert!(!rel.allow_unchecked_untrusted);
        assert_eq!(rel.split, 150);

        let host = BuildOptions::hosting();
        assert!(host.fuel);
        assert!(host.checks);
        assert!(!host.allow_unchecked_untrusted);

        let leg = BuildOptions::legacy_o2();
        assert!(!leg.allow_unchecked_untrusted);
        assert_eq!(leg.opt, "2");
        assert!(!leg.lto);
        assert!(leg.checks);
        assert!(!leg.fuel);
        assert_eq!(leg.split, 150);
    }

    #[test]
    fn cc_flags_and_link_flags_carry_o3_lto_and_preserve_fp_safety() {
        let dir = std::env::temp_dir().join(format!("oxiscript-native-flags-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let tc = dummy_toolchain(&dir);

        let rel = BuildOptions::release();
        let cc_rel = cc_flags(&tc, &rel);
        assert!(cc_rel.contains(&"-O3".to_string()), "{cc_rel:?}");
        assert!(cc_rel.contains(&"-flto".to_string()), "{cc_rel:?}");
        assert!(cc_rel.contains(&"-ffp-contract=off".to_string()), "{cc_rel:?}");
        assert!(cc_rel.contains(&"-fno-strict-aliasing".to_string()), "{cc_rel:?}");
        assert!(cc_rel.contains(&"-DW2C2_RUNTIME_CHECKS=1".to_string()), "{cc_rel:?}");
        for ff in float_flags() {
            assert!(cc_rel.contains(&ff), "missing float flag {ff} in {cc_rel:?}");
        }

        let ln_rel = link_flags(&rel);
        assert!(ln_rel.contains(&"-flto".to_string()), "{ln_rel:?}");
        assert!(ln_rel.contains(&"-O3".to_string()), "{ln_rel:?}");
        assert!(ln_rel.contains(&"-ffp-contract=off".to_string()), "{ln_rel:?}");
        assert!(ln_rel.contains(&"-fno-strict-aliasing".to_string()), "{ln_rel:?}");
        for ff in float_flags() {
            assert!(ln_rel.contains(&ff), "missing float flag {ff} in {ln_rel:?}");
        }

        let leg = BuildOptions::legacy_o2();
        let cc_leg = cc_flags(&tc, &leg);
        assert!(cc_leg.contains(&"-O2".to_string()), "{cc_leg:?}");
        assert!(!cc_leg.contains(&"-flto".to_string()), "{cc_leg:?}");
        assert!(cc_leg.contains(&"-ffp-contract=off".to_string()), "{cc_leg:?}");
        assert!(cc_leg.contains(&"-fno-strict-aliasing".to_string()), "{cc_leg:?}");
        let ln_leg = link_flags(&leg);
        assert!(!ln_leg.contains(&"-flto".to_string()), "{ln_leg:?}");

        let unchk = BuildOptions { checks: false, ..BuildOptions::release() };
        assert!(!cc_flags(&tc, &unchk).contains(&"-DW2C2_RUNTIME_CHECKS=1".to_string()));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn env_overrides_allow_comparing_old_and_new_flags() {
        let _g = ENV_LOCK.lock().unwrap();
        let _e1 = EnvGuard::set("OXI_NATIVE_CC_OPT", Some("2"));
        let _e2 = EnvGuard::set("OXI_NATIVE_LTO", Some("0"));
        let _e3 = EnvGuard::set("OXI_NATIVE_SPLIT", Some("0"));
        let opts = BuildOptions::default();
        assert_eq!(opts.opt, "2");
        assert!(!opts.lto);
        assert_eq!(opts.split, 0);

        // unsafe fast-math levels and garbage are ignored
        assert_eq!(parse_cc_opt("fast"), None);
        assert_eq!(parse_cc_opt("3"), Some("3".into()));
        assert_eq!(parse_lto("off"), Some(false));
        assert_eq!(parse_lto("true"), Some(true));
        assert_eq!(parse_lto("maybe"), None);
    }

    #[test]
    fn cache_key_separates_opt_lto_split_and_checks() {
        let dir = std::env::temp_dir().join(format!("oxiscript-native-cachekey-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let tc = dummy_toolchain(&dir);
        let wasm = b"\0asm\x01\0\0\0";

        let k_rel = cache_key(&tc, wasm, &BuildOptions::release()).unwrap();
        let k_leg = cache_key(&tc, wasm, &BuildOptions::legacy_o2()).unwrap();
        let k_single = cache_key(&tc, wasm, &BuildOptions { lto: false, split: 0, ..BuildOptions::release() }).unwrap();
        let k_unchk = cache_key(&tc, wasm, &BuildOptions { checks: false, ..BuildOptions::release() }).unwrap();
        let k_fuel = cache_key(&tc, wasm, &BuildOptions { fuel: true, ..BuildOptions::release() }).unwrap();

        assert_ne!(k_rel, k_leg);
        assert_ne!(k_rel, k_single);
        assert_ne!(k_rel, k_unchk);
        assert_ne!(k_rel, k_fuel);
        assert_ne!(k_fuel, k_unchk);
        assert_ne!(k_leg, k_single);

        // `entry_ok` verifies the recorded `fuel_mode` file so a cached fuel-off artifact
        // cannot be served as a fuel-on artifact (and vice versa).
        let entry_dir = dir.join("entry");
        mkdir_private(&entry_dir).unwrap();
        let exe = entry_dir.join("oxi-native-exe");
        std::fs::write(&exe, b"exe").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let sha = sha_file(&exe).unwrap();
        std::fs::write(entry_dir.join("exe.sha256"), format!("{sha}\n")).unwrap();
        assert!(!entry_ok(&entry_dir, false), "missing fuel_mode must be rejected");
        let fuel_file = entry_dir.join("fuel_mode");
        std::fs::write(&fuel_file, "off\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&fuel_file, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        assert!(entry_ok(&entry_dir, false));
        assert!(!entry_ok(&entry_dir, true), "fuel=off entry must not satisfy fuel=on");
        std::fs::write(&fuel_file, "on\n").unwrap();
        assert!(entry_ok(&entry_dir, true));
        assert!(!entry_ok(&entry_dir, false), "fuel=on entry must not satisfy fuel=off");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn fuel_on_with_checks_false_requires_allow_unchecked_untrusted() {
        let dir = std::env::temp_dir().join(format!("oxiscript-native-ba11-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let tc = dummy_toolchain(&dir);
        let wasm = b"\0asm\x01\0\0\0";

        let refused = BuildOptions { fuel: true, checks: false, ..BuildOptions::release() };
        let err_build = build_exe(&tc, wasm, &refused).unwrap_err();
        assert!(err_build.contains("allow_unchecked_untrusted"), "{err_build}");
        let err_emit = emit_c(&tc, wasm, &refused, &dir).unwrap_err();
        assert!(err_emit.contains("allow_unchecked_untrusted"), "{err_emit}");

        let allowed = BuildOptions { allow_unchecked_untrusted: true, ..refused };
        // Gets past the checks=false gate (fails later on minimal dummy wasm inspection).
        let err_past = build_exe(&tc, wasm, &allowed).unwrap_err();
        assert!(!err_past.contains("allow_unchecked_untrusted"), "{err_past}");

        let exe_checked = NativeExe { path: dir.join("a"), bytes: 0, build_ms: 0.0, cached: false, checked: true, fuel: true };
        let exe_unchecked = NativeExe { path: dir.join("b"), bytes: 0, build_ms: 0.0, cached: false, checked: false, fuel: true };
        assert!(exe_checked.checked && exe_checked.is_checked());
        assert!(!exe_unchecked.checked && !exe_unchecked.is_checked());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn loader_preflight_accepts_host_timer_and_callbacks() {
        let dir = std::env::temp_dir().join(format!("oxiscript-native-preflight-timer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let tc = dummy_toolchain(&dir);
        let src = r#"
import { Log } from "host:log";
import { Timer } from "host:timer";
export async function main(log: Log, timer: Timer): void {
  const _ = await timer.sleep_async(5u32);
  log.write(2, "ok");
}
"#;
        let wasm = oxiscript_lower::compile_source(
            src,
            &oxiscript_native_host::provided_interfaces(),
            &oxiscript_lower::Options::default(),
        )
        .expect("compile timer module");
        let err = build_exe(&tc, &wasm, &BuildOptions { cache_dir: Some(dir.clone()), ..BuildOptions::release() }).unwrap_err();
        assert!(
            !err.contains("OXS-E0400") && !err.contains("refused by the runtime's loader"),
            "loader_preflight must accept host:timer@1 and cb: exports, got: {err}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
