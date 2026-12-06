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
    /// `Err` carries the reason (used for the "unavailable" notes of OxiPerf).
    pub fn discover() -> Result<Toolchain, String> {
        let src = std::env::var("OXI_W2C2_SRC").map(PathBuf::from).map_err(|_| "OXI_W2C2_SRC is not set (run scripts/w2c2/fetch.sh)".to_string())?;
        let include = src.join("w2c2");
        let w2c2 = std::env::var("OXI_W2C2").map(PathBuf::from).unwrap_or_else(|_| include.join("w2c2"));
        if !w2c2.is_file() {
            return Err(format!("{} not found (run scripts/w2c2/fetch.sh)", w2c2.display()));
        }
        if !include.join("w2c2_base.h").is_file() {
            return Err(format!("{}/w2c2_base.h not found", include.display()));
        }
        let host_lib = find_host_lib().ok_or("liboxiscript_native_host.a not found (cargo build -p oxiscript-native-host, or set OXI_NATIVE_HOST_LIB)")?;
        if !host_lib.is_file() {
            return Err(format!("{} not found", host_lib.display()));
        }
        let cc = std::env::var("OXI_CC").or_else(|_| std::env::var("CC")).unwrap_or_else(|_| "cc".into());
        let w2c2_commit = Command::new("git")
            .arg("-C")
            .arg(&src)
            .args(["rev-parse", "HEAD"])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map_or_else(|| "unknown".into(), |o| String::from_utf8_lossy(&o.stdout).trim().to_string());
        Ok(Toolchain { w2c2, include, host_lib, cc, w2c2_commit })
    }
}

#[derive(Clone, Debug)]
pub struct BuildOptions {
    /// `-O` level of the C compiler for the generated code and the driver (`"2"`, `"1"`, `"0"`).
    pub opt: String,
    /// `W2C2_RUNTIME_CHECKS=1`: memory, table and indirect-call checks trap instead of being UB.
    /// Needed for trap parity with wasmi; `false` is the unchecked speed variant (reported separately).
    pub checks: bool,
    /// Functions per generated C file (`w2c2 -f`), compiled in parallel.
    pub split: usize,
    /// Parallel `cc` processes.
    pub jobs: usize,
    /// Cache root (default: `$TMPDIR/oxi-native-cache`, else `$XDG_CACHE_HOME`/`~/.cache` + `oxiscript/native`; never `/tmp`).
    /// Must be a real directory owned by this user; a world-writable one is refused, a group-writable one is set to 0700.
    pub cache_dir: Option<PathBuf>,
}

impl Default for BuildOptions {
    fn default() -> Self {
        BuildOptions { opt: "2".into(), checks: true, split: 150, jobs: 3, cache_dir: None }
    }
}

#[derive(Clone, Debug)]
pub struct NativeExe {
    pub path: PathBuf,
    pub bytes: u64,
    /// Wall time of w2c2 + cc + link (the recorded time of the original build when cached).
    pub build_ms: f64,
    pub cached: bool,
    /// Built with `W2C2_RUNTIME_CHECKS=1` (the only kind a differential comparison may accept a stack-overflow divergence for).
    pub checked: bool,
}

fn run(cmd: &mut Command, what: &str) -> Result<(), String> {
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
fn loader_preflight(wasm: &[u8], info: &inspect::ModuleInfo) -> Result<(), String> {
    use oxiscript_runtime::{Error, Grants, Host, HostOptions, Limits};
    if info.initial_pages > 8192 {
        return Err("OXS-E0409: initial memory above 8192 pages (512 MiB)".into());
    }
    let limits = Limits { fuel_per_call: 1, max_memory_pages: info.initial_pages.max(1), max_module_bytes: 16 << 20, ..Limits::default() };
    let host = Host::with_options(limits, HostOptions { max_target: oxiscript_abi::target::Target::Server, ignore_limit_requests: true, ..HostOptions::default() });
    let caps = oxiscript_native_host::Caps::new();
    host.register(caps.log.clone())?;
    host.register(caps.state.clone())?;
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
fn cc_flags(tc: &Toolchain, o: &BuildOptions) -> Vec<String> {
    let mut f: Vec<String> = vec![format!("-O{}", o.opt), "-ffp-contract=off".into(), "-fno-strict-aliasing".into(), "-w".into(), "-I".into(), tc.include.display().to_string(), "-I.".into()];
    f.extend(float_flags());
    if o.checks {
        f.push("-DW2C2_RUNTIME_CHECKS=1".into());
    }
    f
}

const LINK_FLAGS: [&str; 5] = ["-lpthread", "-ldl", "-lm", "-Wl,--gc-sections", "-o"];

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
    part("flags", cc_flags(tc, o).join("\u{1}").as_bytes());
    part("link", LINK_FLAGS.join("\u{1}").as_bytes());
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

/// A cache entry is trusted only if it is ours, closed to others, and the executable still has the hash
/// recorded when it was built.
fn entry_ok(dir: &Path) -> bool {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let exe = dir.join("oxi-native-exe");
    let ours = |p: &Path| std::fs::symlink_metadata(p).is_ok_and(|m| m.uid() == euid() && m.permissions().mode() & 0o022 == 0 && !m.file_type().is_symlink());
    if !ours(dir) || !ours(&exe) || !std::fs::symlink_metadata(&exe).is_ok_and(|m| m.is_file()) {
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

fn cached(dir: &Path, checked: bool) -> Result<NativeExe, String> {
    let exe = dir.join("oxi-native-exe");
    let bytes = std::fs::metadata(&exe).map_err(|e| e.to_string())?.len();
    let build_ms = std::fs::read_to_string(dir.join("build_ms")).ok().and_then(|t| t.trim().parse().ok()).unwrap_or(0.0);
    Ok(NativeExe { path: exe, bytes, build_ms, cached: true, checked })
}

/// Build `wasm` into a native executable (cached by content).
pub fn build_exe(tc: &Toolchain, wasm: &[u8], o: &BuildOptions) -> Result<NativeExe, String> {
    use std::os::unix::fs::PermissionsExt;
    let info = inspect::inspect(wasm)?;
    inspect::check_supported(&info, &oxiscript_native_host::provided_interfaces())?;
    loader_preflight(wasm, &info)?;
    let root = match &o.cache_dir {
        Some(r) => r.clone(),
        None => default_root()?,
    };
    check_root(&root)?;
    let key = cache_key(tc, wasm, o)?;
    let dir = root.join(&key);
    if dir.exists() {
        if entry_ok(&dir) {
            return cached(&dir, o.checks);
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
    let r = build_in(tc, wasm, &info, o, &work);
    if let Err(e) = r {
        let _ = std::fs::remove_dir_all(&work);
        return Err(e);
    }
    let build_ms = t0.elapsed().as_secs_f64() * 1e3;
    let exe_in_work = work.join("oxi-native-exe");
    std::fs::set_permissions(&exe_in_work, std::fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
    let sha = sha_file(&exe_in_work).map_err(|e| e.to_string())?;
    std::fs::write(work.join("exe.sha256"), format!("{sha}\n")).map_err(|e| e.to_string())?;
    let _ = std::fs::write(work.join("build_ms"), format!("{build_ms:.1}\n"));
    if std::fs::rename(&work, &dir).is_err() {
        // someone else installed an entry first: use it only if it verifies
        let _ = std::fs::remove_dir_all(&work);
        if entry_ok(&dir) {
            return cached(&dir, o.checks);
        }
        return Err(format!("cache entry {} exists but does not verify", dir.display()));
    }
    let bytes = std::fs::metadata(dir.join("oxi-native-exe")).map_err(|e| e.to_string())?.len();
    Ok(NativeExe { path: dir.join("oxi-native-exe"), bytes, build_ms, cached: false, checked: o.checks })
}

fn build_in(tc: &Toolchain, wasm: &[u8], info: &inspect::ModuleInfo, o: &BuildOptions, work: &Path) -> Result<(), String> {
    let wasm_path = work.join(format!("{}.wasm", glue::STEM));
    std::fs::write(&wasm_path, wasm).map_err(|e| e.to_string())?;
    std::fs::write(work.join("oxihost.c"), HOST_C).map_err(|e| e.to_string())?;
    std::fs::write(work.join("oxihost.h"), HOST_H).map_err(|e| e.to_string())?;
    std::fs::write(work.join("oxi_glue.c"), glue::generate(info)).map_err(|e| e.to_string())?;
    run(Command::new(&tc.w2c2).args(["-f", &o.split.to_string(), "-t", "1"]).arg(format!("{}.wasm", glue::STEM)).arg(format!("{}.c", glue::STEM)).current_dir(work), "w2c2")?;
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
    run(Command::new(&tc.cc).args(&objs).arg(&tc.host_lib).args(LINK_FLAGS).arg("oxi-native-exe").current_dir(work), "link")?;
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
