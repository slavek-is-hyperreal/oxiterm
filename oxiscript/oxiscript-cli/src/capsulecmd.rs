//! `oxi capsule bindgen` and the loading of `[capsules]` for `oxi run` (stage 8.Capsule, slice 1).

use crate::project::{self, Manifest};
use oxiscript_abi::sanitize::sanitize_terminal;
use oxiscript_capsule::{CapsuleLimits, CapsuleProvider};
use oxiscript_runtime::CapabilityProvider;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Largest capsule module or WIT file the tools read.
const MAX_WASM_BYTES: u64 = 64 * 1024 * 1024;
const MAX_WIT_BYTES: u64 = 1024 * 1024;

/// Read a project file as bytes: a regular file whose real path stays inside the project root (a symlink
/// that leads out is refused), at most `cap` bytes.
fn read_inside(root: &Path, rel: &str, cap: u64) -> Result<Vec<u8>, String> {
    let root = std::fs::canonicalize(root).map_err(|e| format!("{}: {e}", root.display()))?;
    let path = std::fs::canonicalize(root.join(rel)).map_err(|e| format!("{rel}: {e}"))?;
    if !path.starts_with(&root) {
        return Err(format!("{rel}: resolves outside the project directory"));
    }
    let f = std::fs::File::open(&path).map_err(|e| format!("{rel}: {e}"))?;
    let md = f.metadata().map_err(|e| format!("{rel}: {e}"))?;
    if !md.is_file() {
        return Err(format!("{rel}: not a regular file"));
    }
    if md.len() > cap {
        return Err(format!("{rel}: {} bytes, larger than the {cap}-byte limit", md.len()));
    }
    let mut buf = Vec::new();
    f.take(cap + 1).read_to_end(&mut buf).map_err(|e| format!("{rel}: {e}"))?;
    if buf.len() as u64 > cap {
        return Err(format!("{rel}: larger than the {cap}-byte limit"));
    }
    Ok(buf)
}

fn read_wit(root: &Path, rel: &str) -> Result<String, String> {
    String::from_utf8(read_inside(root, rel, MAX_WIT_BYTES)?).map_err(|_| format!("{rel}: not valid UTF-8"))
}

fn limits_of(d: &project::CapsuleDecl) -> CapsuleLimits {
    let base = CapsuleLimits::default();
    CapsuleLimits { fuel: d.fuel.unwrap_or(base.fuel), memory_mib: d.memory_mib.unwrap_or(base.memory_mib), time_ms: d.time_ms.unwrap_or(base.time_ms), max_payload: d.payload.unwrap_or(base.max_payload) }
}

/// The providers of every capsule the manifest declares (`OXS-E0442` when one cannot be loaded).
pub fn providers(root: &Path, m: &Manifest) -> Result<Vec<Arc<dyn CapabilityProvider>>, String> {
    let mut out: Vec<Arc<dyn CapabilityProvider>> = Vec::new();
    for d in &m.capsules {
        let wasm = read_inside(root, &d.wasm, MAX_WASM_BYTES).map_err(|e| format!("OXS-E0442: capsule `{}`: {e}", d.name))?;
        let wit = read_wit(root, &d.wit).map_err(|e| format!("OXS-E0442: capsule `{}`: {e}", d.name))?;
        let p = CapsuleProvider::new(&d.name, wasm, wit, limits_of(d), d.needs.clone()).map_err(|e| format!("OXS-E0442: {e}"))?;
        out.push(Arc::new(p));
    }
    Ok(out)
}

/// `OXS-E0440`: the program takes a capsule capability that `[capsules]` does not declare.
pub fn undeclared(m: &Manifest) -> Vec<String> {
    m.needs
        .iter()
        .filter_map(|n| n.split_once('@').map_or(Some(n.as_str()), |(a, _)| Some(a)))
        .filter_map(|module| module.strip_prefix("host:capsule_"))
        .filter(|name| !m.capsules.iter().any(|c| c.name == *name))
        .map(|name| format!("OXS-E0440: the program needs `host:capsule_{name}` but `oxi.toml` declares no capsule `{name}` (add `[capsules] {name} = {{ wasm = \"...\", wit = \"...\" }}`: a capsule is a conscious opt-in)"))
        .collect()
}

pub fn bindgen(dir: Option<&Path>, check: bool) -> i32 {
    let dir = dir.map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    let mp = dir.join(project::MANIFEST);
    let text = match project::read_regular(&mp, project::MAX_MANIFEST_BYTES) {
        Ok(t) => t,
        Err(project::ReadError::Skipped(e) | project::ReadError::Failed(e) | project::ReadError::TooLarge(e) | project::ReadError::NotUtf8(e)) => {
            eprintln!("error: {}: {}", sanitize_terminal(&mp.display().to_string()), sanitize_terminal(&e));
            return 2;
        }
    };
    let m = match project::parse_manifest(&text) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("error: {}: {}", sanitize_terminal(&mp.display().to_string()), sanitize_terminal(&e));
            return 2;
        }
    };
    if m.capsules.is_empty() {
        eprintln!("error: {} declares no capsule (add a `[capsules]` table)", project::MANIFEST);
        return 2;
    }
    let mut stale = false;
    for d in &m.capsules {
        let wit = match read_wit(&dir, &d.wit) {
            Ok(w) => w,
            Err(e) => {
                eprintln!("error: capsule `{}`: {}", d.name, sanitize_terminal(&e));
                return 2;
            }
        };
        let g = match oxiscript_capsule::bindgen::files(&d.name, &wit) {
            Ok(g) => g,
            Err(e) => {
                eprintln!("error: capsule `{}`: {}: {}", d.name, d.wit, sanitize_terminal(&e));
                return 1;
            }
        };
        for (rel, body) in [(format!("capsules/{}.oxs", d.name), g.oxs), (format!("idl/capsule_{}.idl", d.name), g.idl)] {
            let path = dir.join(&rel);
            let current = std::fs::read_to_string(&path).ok();
            if current.as_deref() == Some(body.as_str()) {
                continue;
            }
            if check {
                eprintln!("{rel}: out of date (run `oxi capsule bindgen`)");
                stale = true;
                continue;
            }
            if let Some(parent) = path.parent() {
                if let Err(e) = std::fs::create_dir_all(parent) {
                    eprintln!("error: {rel}: {e}");
                    return 2;
                }
            }
            if let Err(e) = project::write_atomic_bytes(&path, body.as_bytes(), true) {
                eprintln!("error: {rel}: {}", sanitize_terminal(&e));
                return 2;
            }
            eprintln!("wrote {rel}");
        }
    }
    i32::from(stale)
}
