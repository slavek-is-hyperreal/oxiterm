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
    /// Cache directory (default: `$TMPDIR/oxi-native-cache`).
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
}

fn run(cmd: &mut Command, what: &str) -> Result<(), String> {
    let out = cmd.stdin(Stdio::null()).output().map_err(|e| format!("{what}: {e}"))?;
    if !out.status.success() {
        return Err(format!("{what} failed ({}):\n{}", out.status, String::from_utf8_lossy(&out.stderr).lines().take(40).collect::<Vec<_>>().join("\n")));
    }
    Ok(())
}

fn cache_key(tc: &Toolchain, wasm: &[u8], o: &BuildOptions) -> Result<String, String> {
    let mut h = Sha256::new();
    h.update(wasm);
    h.update(format!("|opt={}|checks={}|split={}|w2c2={}|", o.opt, o.checks, o.split, tc.w2c2_commit));
    h.update(HOST_C);
    h.update(HOST_H);
    h.update(glue::mangle("fixed"));
    let lib = std::fs::metadata(&tc.host_lib).map_err(|e| e.to_string())?;
    h.update(format!("|lib={}|{:?}|", lib.len(), lib.modified().ok()));
    let cc_v = Command::new(&tc.cc).arg("--version").output().ok().map(|o| String::from_utf8_lossy(&o.stdout).lines().next().unwrap_or("").to_string()).unwrap_or_default();
    h.update(cc_v);
    Ok(h.finalize().iter().take(16).map(|b| format!("{b:02x}")).collect())
}

/// Build `wasm` into a native executable (cached by content).
pub fn build_exe(tc: &Toolchain, wasm: &[u8], o: &BuildOptions) -> Result<NativeExe, String> {
    let info = inspect::inspect(wasm)?;
    inspect::check_supported(&info, &oxiscript_native_host::provided_interfaces())?;
    let root = o.cache_dir.clone().unwrap_or_else(|| std::env::temp_dir().join("oxi-native-cache"));
    let key = cache_key(tc, wasm, o)?;
    let dir = root.join(&key);
    let exe = dir.join("oxi-native-exe");
    if exe.is_file() {
        let bytes = std::fs::metadata(&exe).map_err(|e| e.to_string())?.len();
        let build_ms = std::fs::read_to_string(dir.join("build_ms")).ok().and_then(|t| t.trim().parse().ok()).unwrap_or(0.0);
        return Ok(NativeExe { path: exe, bytes, build_ms, cached: true });
    }
    // build in a private directory, then rename into place (a concurrent build of the same module wins or loses cleanly)
    let work = root.join(format!("{key}.tmp{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).map_err(|e| format!("{}: {e}", work.display()))?;
    let t0 = Instant::now();
    let r = build_in(tc, wasm, &info, o, &work);
    if let Err(e) = r {
        let _ = std::fs::remove_dir_all(&work);
        return Err(e);
    }
    let build_ms = t0.elapsed().as_secs_f64() * 1e3;
    let _ = std::fs::write(work.join("build_ms"), format!("{build_ms:.1}\n"));
    if std::fs::rename(&work, &dir).is_err() {
        // someone else finished first: use theirs
        let _ = std::fs::remove_dir_all(&work);
    }
    let bytes = std::fs::metadata(&exe).map_err(|e| e.to_string())?.len();
    Ok(NativeExe { path: exe, bytes, build_ms, cached: false })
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
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n.ends_with(".c"))
        .collect();
    sources.sort();
    let mut flags: Vec<String> = vec![format!("-O{}", o.opt), "-ffp-contract=off".into(), "-fno-strict-aliasing".into(), "-w".into(), "-I".into(), tc.include.display().to_string(), "-I.".into()];
    if o.checks {
        flags.push("-DW2C2_RUNTIME_CHECKS=1".into());
    }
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
    run(Command::new(&tc.cc).args(&objs).arg(&tc.host_lib).args(["-o", "oxi-native-exe", "-lpthread", "-ldl", "-lm", "-Wl,--gc-sections"]).current_dir(work), "link")?;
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
