//! `host:fs@1`: the capability around the [`Root`] sandbox: directory handles, budgets, fuel.

use crate::sandbox::{FsErr, Root, MAX_CHUNK, MAX_DIR_ENTRIES};
use oxiscript_abi::idl::{self, IdlFn, Interface};
use oxiscript_runtime::capability::{Capability, CapabilityProvider, HostError, InstanceCtx, Value};
use oxiscript_runtime::HandleTable;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

/// Default size limit of a file, MiB (`--fs-max-file-mib`).
pub const DEFAULT_MAX_FILE_MIB: u64 = 64;
/// Most path calls one guest entry (turn) may make.
pub const MAX_OPS_PER_TURN: u32 = 8192;
/// Most bytes one guest entry may read and write together.
pub const MAX_BYTES_PER_TURN: u64 = 64 * 1024 * 1024;
/// Most bytes written in one provider's lifetime (one `oxi run`).
pub const MAX_WRITE_TOTAL: u64 = 256 * 1024 * 1024;
/// What creating a directory entry (`mkdir`, a `write_file` or `append` that creates the file)
/// counts against the run's write quota besides its bytes (replacing or growing a file does not), so empty files and directories cannot
/// fill a file system's inodes: at most 65536 of them per run.
pub const CREATE_COST: u64 = 4096;
/// Most grants (directory handles) per run.
pub const MAX_GRANTS: usize = 16;
/// Extra fuel charged per path operation (a few system calls) and per directory entry scanned.
const OP_FUEL: u64 = 400;
const ENTRY_FUEL: u64 = 4;

/// One `--allow-fs` grant, parsed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grant {
    pub name: Option<String>,
    pub dir: String,
    pub read_only: bool,
}

/// Parses `[NAME=]DIR[:ro|:rw]`. `NAME` is 1 to 64 characters of `A-Z a-z 0-9 _ . -` and does not
/// contain a path separator (it is a label for the program, never a path).
pub fn parse_grant(spec: &str) -> Result<Grant, String> {
    let (rest, read_only) = if let Some(r) = spec.strip_suffix(":ro") {
        (r, true)
    } else if let Some(r) = spec.strip_suffix(":rw") {
        (r, false)
    } else {
        (spec, false)
    };
    let (name, dir) = match rest.split_once('=') {
        Some((n, d)) if !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-')) && n.len() <= 64 => (Some(n.to_string()), d),
        // a `=` that is not a valid NAME is part of the directory name
        _ => (None, rest),
    };
    if dir.is_empty() {
        return Err(format!("--allow-fs={spec}: the directory is empty"));
    }
    Ok(Grant { name, dir: dir.to_string(), read_only })
}

pub struct FsProvider {
    itf: Interface,
    roots: Vec<Arc<Root>>,
    written: Arc<AtomicU64>,
    warnings: Vec<String>,
}

impl FsProvider {
    /// Opens every grant. A name defaults to the last component of the directory as the operator
    /// wrote it (not of the directory a symlink leads to: the program never learns more of the
    /// host's paths than the operator typed); names must be unique.
    pub fn new(grants: &[Grant], max_file_mib: u64) -> Result<FsProvider, String> {
        if grants.is_empty() || grants.len() > MAX_GRANTS {
            return Err(format!("host:fs needs between 1 and {MAX_GRANTS} grants, not {}", grants.len()));
        }
        let max_file = max_file_mib.clamp(1, 4096) * 1024 * 1024;
        let mut roots: Vec<Arc<Root>> = Vec::new();
        for g in grants {
            let path = Path::new(&g.dir);
            let name = match &g.name {
                Some(n) => n.clone(),
                None => match path.components().next_back() {
                    Some(std::path::Component::Normal(s)) => s.to_string_lossy().into_owned(),
                    _ => "root".to_string(),
                },
            };
            if roots.iter().any(|r| r.name == name) {
                return Err(format!("--allow-fs: two grants are named `{name}`; give one a NAME (--allow-fs=NAME=DIR)"));
            }
            roots.push(Root::open(path, &name, g.read_only, max_file)?);
        }
        let warnings = overlaps(grants, &roots);
        let itf = idl::parse(idl::FS_IDL).expect("bundled fs.idl parses").remove(0);
        Ok(FsProvider { itf, roots, written: Arc::new(AtomicU64::new(0)), warnings })
    }

    /// Start-up warnings for the operator: a read-only grant that lies inside (or is) a read-write
    /// grant is writable through the read-write one.
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    /// The granted names and modes, for the start-up notice.
    pub fn describe(&self) -> Vec<String> {
        self.roots.iter().map(|r| format!("{} ({})", r.name, if r.read_only { "read-only" } else { "read-write" })).collect()
    }
}

/// A read-only grant at or below a read-write grant (compared as canonical paths; a bind mount of
/// the same directory elsewhere is not seen).
fn overlaps(grants: &[Grant], roots: &[Arc<Root>]) -> Vec<String> {
    let canon: Vec<Option<std::path::PathBuf>> = grants.iter().map(|g| Path::new(&g.dir).canonicalize().ok()).collect();
    let mut out = Vec::new();
    for (i, ro) in roots.iter().enumerate().filter(|(_, r)| r.read_only) {
        for (j, rw) in roots.iter().enumerate().filter(|(_, r)| !r.read_only) {
            if let (Some(a), Some(b)) = (&canon[i], &canon[j]) {
                if a.starts_with(b) {
                    out.push(format!("--allow-fs: the read-only grant `{}` lies inside the read-write grant `{}`: the program can write it through `{}`", ro.name, rw.name, rw.name));
                }
            }
        }
    }
    out
}

impl CapabilityProvider for FsProvider {
    fn interface(&self) -> &Interface {
        &self.itf
    }

    fn instantiate(&self, ctx: &InstanceCtx) -> Box<dyn Capability> {
        let mut handles = HandleTable::new(MAX_GRANTS, ctx.seed);
        let ids: Vec<u32> = (0..self.roots.len()).map(|i| handles.insert(i).expect("room for every grant")).collect();
        Box::new(FsCap { roots: self.roots.clone(), handles, ids, written: Arc::clone(&self.written), ops: 0, bytes: 0, fuel: 0 })
    }
}

struct FsCap {
    roots: Vec<Arc<Root>>,
    handles: HandleTable<usize>,
    ids: Vec<u32>,
    written: Arc<AtomicU64>,
    ops: u32,
    bytes: u64,
    fuel: u64,
}

fn st(e: FsErr) -> HostError {
    HostError::Status(e.status())
}

fn arg_i32(args: &[Value], i: usize) -> Result<i32, HostError> {
    match args.get(i) {
        Some(Value::I32(v)) => Ok(*v),
        _ => Err(HostError::Trap("fs: expected i32 argument".to_string())),
    }
}

fn arg_i64(args: &[Value], i: usize) -> Result<i64, HostError> {
    match args.get(i) {
        Some(Value::I64(v)) => Ok(*v),
        _ => Err(HostError::Trap("fs: expected i64 argument".to_string())),
    }
}

fn arg_str(args: &[Value], i: usize) -> Result<&str, HostError> {
    match args.get(i) {
        Some(Value::Str(s)) => Ok(s),
        _ => Err(HostError::Trap("fs: expected str argument".to_string())),
    }
}

fn arg_bytes(args: &[Value], i: usize) -> Result<&[u8], HostError> {
    match args.get(i) {
        Some(Value::Bytes(b)) => Ok(b),
        _ => Err(HostError::Trap("fs: expected bytes argument".to_string())),
    }
}

impl FsCap {
    fn root_of(&self, args: &[Value]) -> Result<Arc<Root>, HostError> {
        let h = arg_i32(args, 0)? as u32;
        match self.handles.get(h) {
            Some(&i) => Ok(Arc::clone(&self.roots[i])),
            None => Err(HostError::Denied),
        }
    }

    /// One path operation: the per-turn call budget and the flat fuel.
    fn op(&mut self) -> Result<(), HostError> {
        self.ops += 1;
        if self.ops > MAX_OPS_PER_TURN {
            return Err(st(FsErr::Limit));
        }
        self.fuel = self.fuel.saturating_add(OP_FUEL);
        Ok(())
    }

    /// Bytes moved: the per-turn data budget.
    fn moved(&mut self, n: usize) -> Result<(), HostError> {
        self.bytes = self.bytes.saturating_add(n as u64);
        if self.bytes > MAX_BYTES_PER_TURN {
            return Err(st(FsErr::Limit));
        }
        Ok(())
    }

    /// The run-wide write quota, reserved before the write (a failed write still counts).
    fn quota(&mut self, n: u64) -> Result<(), HostError> {
        let before = self.written.fetch_add(n, Ordering::Relaxed);
        if before.saturating_add(n) > MAX_WRITE_TOTAL {
            self.written.fetch_sub(n, Ordering::Relaxed);
            return Err(st(FsErr::Limit));
        }
        Ok(())
    }
}

impl Capability for FsCap {
    fn begin_turn(&mut self) {
        self.ops = 0;
        self.bytes = 0;
    }

    fn take_fuel_cost(&mut self) -> u64 {
        std::mem::take(&mut self.fuel)
    }

    fn call(&mut self, func: &IdlFn, args: &[Value]) -> Result<Option<Value>, HostError> {
        match func.name.as_str() {
            "root_count" => Ok(Some(Value::I32(self.roots.len() as i32))),
            "root_name" => {
                let i = arg_i32(args, 0)?;
                let r = usize::try_from(i).ok().and_then(|i| self.roots.get(i)).ok_or_else(|| st(FsErr::BadArg))?;
                Ok(Some(Value::Str(r.name.clone())))
            }
            "root" => {
                let i = arg_i32(args, 0)?;
                let id = usize::try_from(i).ok().and_then(|i| self.ids.get(i)).ok_or_else(|| st(FsErr::BadArg))?;
                Ok(Some(Value::I32(*id as i32)))
            }
            "is_read_only" => {
                let r = self.root_of(args)?;
                Ok(Some(Value::I32(i32::from(r.read_only))))
            }
            name => {
                let root = self.root_of(args)?;
                self.op()?;
                let path = arg_str(args, 1)?;
                match name {
                    "read" | "read_str" => {
                        let (off, len) = (arg_i64(args, 2)?, arg_i32(args, 3)?);
                        let (Ok(off), Ok(len)) = (u64::try_from(off), usize::try_from(len)) else { return Err(st(FsErr::BadArg)) };
                        if len > MAX_CHUNK {
                            return Err(st(FsErr::BadArg));
                        }
                        self.moved(len.min(MAX_CHUNK))?;
                        if name == "read" {
                            Ok(Some(Value::Bytes(root.read(path, off, len).map_err(st)?)))
                        } else {
                            Ok(Some(Value::Str(root.read_str(path, off, len).map_err(st)?)))
                        }
                    }
                    "write_file" | "append" => {
                        let data = arg_bytes(args, 2)?;
                        // read-only is answered before anything is reserved or touched
                        if root.read_only {
                            return Err(st(FsErr::Denied));
                        }
                        self.moved(data.len())?;
                        // reserve the cost of a new entry too; a call that made no new entry gets it back
                        self.quota(data.len() as u64 + CREATE_COST)?;
                        let created = if name == "write_file" { root.write_file(path, data) } else { root.append(path, data) }.map_err(st)?;
                        if !created {
                            self.written.fetch_sub(CREATE_COST, Ordering::Relaxed);
                        }
                        Ok(None)
                    }
                    "kind" => Ok(Some(Value::I32(root.kind(path).map_err(st)?.number()))),
                    "size" => Ok(Some(Value::I64(i64::try_from(root.size(path).map_err(st)?).unwrap_or(i64::MAX)))),
                    "exists" => Ok(Some(Value::I32(i32::from(root.exists(path).map_err(st)?)))),
                    "list" => {
                        let off = usize::try_from(arg_i32(args, 2)?).map_err(|_| st(FsErr::BadArg))?;
                        let (page, scanned) = match root.list(path, off) {
                            Ok(v) => v,
                            Err(e) => {
                                // a directory over the entry limit was scanned to the limit first
                                if e == FsErr::Limit {
                                    self.fuel = self.fuel.saturating_add(ENTRY_FUEL * MAX_DIR_ENTRIES as u64);
                                }
                                return Err(st(e));
                            }
                        };
                        self.fuel = self.fuel.saturating_add(ENTRY_FUEL * scanned as u64);
                        self.moved(page.len())?;
                        Ok(Some(Value::Str(page)))
                    }
                    "mkdir" => {
                        if root.read_only {
                            return Err(st(FsErr::Denied));
                        }
                        self.quota(CREATE_COST)?;
                        let r = root.mkdir(path);
                        // "make sure the directory exists" every turn costs nothing
                        if r == Err(FsErr::Exists) {
                            self.written.fetch_sub(CREATE_COST, Ordering::Relaxed);
                        }
                        r.map(|()| None).map_err(st)
                    }
                    "remove" => root.remove(path).map(|()| None).map_err(st),
                    other => Err(HostError::Trap(format!("fs: unexpected call `{other}`"))),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grant_specs_parse() {
        assert_eq!(parse_grant("/tmp/x").unwrap(), Grant { name: None, dir: "/tmp/x".into(), read_only: false });
        assert_eq!(parse_grant("data=/srv/d:ro").unwrap(), Grant { name: Some("data".into()), dir: "/srv/d".into(), read_only: true });
        assert!(!parse_grant("/a/b:rw").unwrap().read_only);
        // a `=` that does not make a valid name belongs to the directory
        assert_eq!(parse_grant("/we=ird").unwrap(), Grant { name: None, dir: "/we=ird".into(), read_only: false });
        assert!(parse_grant("").is_err());
        assert!(parse_grant("name=").is_err());
        assert!(parse_grant(":ro").is_err());
    }
}
