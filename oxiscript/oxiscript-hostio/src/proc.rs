//! `host:proc@1`: run programs the operator allowed (stage 8.IO, slice 2).
//!
//! What makes this safe to hand to a program:
//! * the program picks an executable by INDEX from the operator's list and never supplies a path;
//! * every entry is an absolute path resolved once at start (symlinks followed, the canonical file
//!   remembered with its device and inode) and compared again at every launch, so a file replaced
//!   after start is refused (status 19);
//! * there is no shell: the arguments are a list built one `arg` call at a time;
//! * the environment is empty except for the variables the operator listed;
//! * standard input is only what the program wrote; output is captured under a size cap;
//! * the child has its own process group, which is killed on timeout and after exit.

use oxiscript_abi::idl::{self, IdlFn, Interface};
use oxiscript_runtime::capability::{Capability, CapabilityProvider, HostError, InstanceCtx, Value};
use oxiscript_runtime::HandleTable;
use std::io::{Read, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const MAX_PROGRAMS: usize = 16;
pub const MAX_ARGS: usize = 256;
pub const MAX_ARG_BYTES: usize = 4096;
pub const MAX_ARGV_TOTAL: usize = 128 * 1024;
pub const MAX_STDIN: usize = 1024 * 1024;
pub const MAX_LIVE: usize = 8;
pub const MAX_RUNS_PER_TURN: u32 = 8;
pub const MAX_RUNS_PER_RUN: u32 = 256;
pub const MAX_OPS_PER_TURN: u32 = 4096;
pub const MAX_CHUNK: usize = 65536;
pub const DEFAULT_TIMEOUT_SECS: u64 = 10;
pub const MAX_TIMEOUT_SECS: u64 = 600;
pub const DEFAULT_MAX_OUTPUT_KIB: usize = 1024;
/// Fuel for one call, and for starting a child (a fork, an exec and a wait).
const OP_FUEL: u64 = 200;
const RUN_FUEL: u64 = 100_000;
/// How long to wait for the pipes to reach end of file after the child (and its group) is gone.
const DRAIN_GRACE: Duration = Duration::from_millis(500);

/// Operator settings for the whole provider.
#[derive(Clone, Debug)]
pub struct ProcConfig {
    pub timeout: Duration,
    pub max_output: usize,
    /// Names of variables copied from the operator's environment into every child.
    pub env: Vec<String>,
}

impl ProcConfig {
    pub fn new(timeout_secs: u64, max_output_kib: usize, env: Vec<String>) -> Result<ProcConfig, String> {
        if !(1..=MAX_TIMEOUT_SECS).contains(&timeout_secs) {
            return Err(format!("--proc-timeout must be between 1 and {MAX_TIMEOUT_SECS} seconds"));
        }
        if !(1..=65536).contains(&max_output_kib) {
            return Err("--proc-max-output-kib must be between 1 and 65536".to_string());
        }
        for n in &env {
            let ok = !n.is_empty() && n.len() <= 128 && !n.starts_with(|c: char| c.is_ascii_digit()) && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            if !ok {
                return Err(format!("--proc-env: `{n}` is not a variable name"));
            }
        }
        Ok(ProcConfig { timeout: Duration::from_secs(timeout_secs), max_output: max_output_kib * 1024, env })
    }
}

impl Default for ProcConfig {
    fn default() -> Self {
        ProcConfig { timeout: Duration::from_secs(DEFAULT_TIMEOUT_SECS), max_output: DEFAULT_MAX_OUTPUT_KIB * 1024, env: Vec::new() }
    }
}

/// Splits the values of one or more `--allow-proc` flags (each `PROGRAM[,PROGRAM]`).
pub fn parse_programs(specs: &[String]) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for s in specs {
        for p in s.split(',') {
            if p.is_empty() {
                return Err(format!("--allow-proc={s}: an empty program name"));
            }
            out.push(p.to_string());
        }
    }
    Ok(out)
}

struct Granted {
    /// As the operator typed it: the only name the program ever sees.
    name: String,
    /// The canonical file (symlinks resolved at start).
    path: PathBuf,
    dev: u64,
    ino: u64,
}

pub struct ProcProvider {
    itf: Interface,
    programs: Arc<Vec<Granted>>,
    cfg: ProcConfig,
    /// The values of the granted variables, read from the operator's environment at start.
    env: Arc<Vec<(String, std::ffi::OsString)>>,
    runs: Arc<AtomicU32>,
    warnings: Vec<String>,
}

const META_EXECUTORS: &[&str] = &[
    "sh", "bash", "dash", "zsh", "ksh", "fish", "csh", "tcsh", "env", "xargs", "find", "ssh", "sudo", "doas", "su", "nice", "nohup", "timeout", "busybox", "lua", "php", "awk", "gawk", "make", "git", "tar", "vim", "vi", "less", "man", "gdb", "strace", "script", "watch", "docker", "podman", "systemd-run", "nsenter", "chroot", "unshare", "setsid", "flock", "stdbuf", "ionice", "taskset", "deno", "bun",
];

fn is_meta_executor(file: &str) -> bool {
    META_EXECUTORS.contains(&file) || ["python", "pypy", "ruby", "node", "perl"].iter().any(|p| file.starts_with(p))
}

impl ProcProvider {
    /// Resolves every program once. Each must be an ABSOLUTE path to an executable regular file
    /// (after following symlinks): a bare name is never looked up in `PATH`.
    pub fn new(programs: &[String], cfg: ProcConfig) -> Result<ProcProvider, String> {
        if programs.is_empty() || programs.len() > MAX_PROGRAMS {
            return Err(format!("host:proc needs between 1 and {MAX_PROGRAMS} programs, not {}", programs.len()));
        }
        let mut granted: Vec<Granted> = Vec::new();
        let mut warnings = Vec::new();
        for p in programs {
            if !p.starts_with('/') {
                return Err(format!("--allow-proc={p}: give an absolute path (a bare name is never looked up in PATH)"));
            }
            if p.contains('\0') || p.len() > 4096 {
                return Err("--allow-proc: a bad program path (NUL or too long)".to_string());
            }
            let path = std::fs::canonicalize(p).map_err(|e| format!("--allow-proc={p}: {}", io_text(&e)))?;
            let md = std::fs::metadata(&path).map_err(|e| format!("--allow-proc={p}: {}", io_text(&e)))?;
            if !md.is_file() {
                return Err(format!("--allow-proc={p}: not a regular file"));
            }
            if md.permissions().mode() & 0o111 == 0 {
                return Err(format!("--allow-proc={p}: not executable"));
            }
            if granted.iter().any(|g| g.dev == md.dev() && g.ino == md.ino()) {
                return Err(format!("--allow-proc={p}: the same file is granted twice"));
            }
            for f in [path.file_name(), std::path::Path::new(p).file_name()].into_iter().flatten() {
                if is_meta_executor(&f.to_string_lossy()) {
                    warnings.push(format!("--allow-proc: `{p}` runs whatever program or script it is told to (a shell, interpreter or launcher): the program can run anything the operator can"));
                    break;
                }
            }
            granted.push(Granted { name: p.clone(), path, dev: md.dev(), ino: md.ino() });
        }
        let mut env = Vec::new();
        for n in &cfg.env {
            if n.starts_with("LD_") || n.starts_with("DYLD_") {
                warnings.push(format!("--proc-env={n}: this variable changes how programs are loaded"));
            }
            if let Some(v) = std::env::var_os(n) {
                env.push((n.clone(), v));
            }
        }
        let itf = idl::parse(idl::PROC_IDL).expect("bundled proc.idl parses").remove(0);
        Ok(ProcProvider { itf, programs: Arc::new(granted), cfg, env: Arc::new(env), runs: Arc::new(AtomicU32::new(0)), warnings })
    }

    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    /// `name -> canonical path`, for the operator's start-up notice.
    pub fn describe(&self) -> Vec<String> {
        self.programs.iter().map(|g| if g.path.to_string_lossy() == g.name { g.name.clone() } else { format!("{} -> {}", g.name, g.path.display()) }).collect()
    }

    /// The canonical paths of the programs (for the overlap warning against file grants).
    pub fn paths(&self) -> Vec<PathBuf> {
        self.programs.iter().map(|g| g.path.clone()).collect()
    }
}

fn io_text(e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::NotFound => "no such file".to_string(),
        std::io::ErrorKind::PermissionDenied => "permission denied".to_string(),
        _ => e.to_string(),
    }
}

impl CapabilityProvider for ProcProvider {
    fn interface(&self) -> &Interface {
        &self.itf
    }

    fn instantiate(&self, ctx: &InstanceCtx) -> Box<dyn Capability> {
        Box::new(ProcCap {
            programs: Arc::clone(&self.programs),
            cfg: self.cfg.clone(),
            env: Arc::clone(&self.env),
            runs_total: Arc::clone(&self.runs),
            cmds: HandleTable::new(MAX_LIVE, ctx.seed ^ 0x636d_6400),
            done: HandleTable::new(MAX_LIVE, ctx.seed ^ 0x7275_6e00),
            ops: 0,
            turn_runs: 0,
            fuel: 0,
        })
    }
}

struct Cmd {
    prog: usize,
    args: Vec<String>,
    arg_bytes: usize,
    stdin: Vec<u8>,
}

struct Done {
    code: i32,
    outcome: i32,
    truncated: i32,
    out: Vec<u8>,
    err: Vec<u8>,
}

struct ProcCap {
    programs: Arc<Vec<Granted>>,
    cfg: ProcConfig,
    env: Arc<Vec<(String, std::ffi::OsString)>>,
    runs_total: Arc<AtomicU32>,
    cmds: HandleTable<Cmd>,
    done: HandleTable<Done>,
    ops: u32,
    turn_runs: u32,
    fuel: u64,
}

const BAD_ARG: i32 = 16;
const LIMIT: i32 = 17;
const CANNOT_START: i32 = 18;
const CHANGED: i32 = 19;

fn st(n: i32) -> HostError {
    HostError::Status(n)
}

fn arg_i32(args: &[Value], i: usize) -> Result<i32, HostError> {
    match args.get(i) {
        Some(Value::I32(v)) => Ok(*v),
        _ => Err(HostError::Trap("proc: expected i32 argument".to_string())),
    }
}

fn arg_str(args: &[Value], i: usize) -> Result<&str, HostError> {
    match args.get(i) {
        Some(Value::Str(s)) => Ok(s),
        _ => Err(HostError::Trap("proc: expected str argument".to_string())),
    }
}

fn arg_bytes(args: &[Value], i: usize) -> Result<&[u8], HostError> {
    match args.get(i) {
        Some(Value::Bytes(b)) => Ok(b),
        _ => Err(HostError::Trap("proc: expected bytes argument".to_string())),
    }
}

/// Captured bytes of one stream: kept up to the cap, the rest dropped.
#[derive(Default)]
struct Sink {
    data: Vec<u8>,
    truncated: bool,
    eof: bool,
}

fn lock(s: &Mutex<Sink>) -> std::sync::MutexGuard<'_, Sink> {
    s.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn drain(mut r: impl Read + Send + 'static, cap: usize) -> Arc<Mutex<Sink>> {
    let sink = Arc::new(Mutex::new(Sink::default()));
    let s2 = Arc::clone(&sink);
    std::thread::spawn(move || {
        let mut buf = [0u8; 8192];
        loop {
            match r.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let mut s = lock(&s2);
                    let take = cap.saturating_sub(s.data.len()).min(n);
                    s.data.extend_from_slice(&buf[..take]);
                    if take < n {
                        s.truncated = true;
                    }
                }
            }
        }
        lock(&s2).eof = true;
    });
    sink
}

fn kill_group(pid: u32) {
    if let Some(p) = i32::try_from(pid).ok().and_then(rustix::process::Pid::from_raw) {
        let _ = rustix::process::kill_process_group(p, rustix::process::Signal::KILL);
    }
}

impl ProcCap {
    fn op(&mut self) -> Result<(), HostError> {
        self.ops += 1;
        self.fuel = self.fuel.saturating_add(OP_FUEL);
        if self.ops > MAX_OPS_PER_TURN {
            return Err(st(LIMIT));
        }
        Ok(())
    }

    fn run_cmd(&self, cmd: Cmd, timeout_ms: i32) -> Result<Done, HostError> {
        let g = &self.programs[cmd.prog];
        // The file must still be the one granted at start.
        match std::fs::metadata(&g.path) {
            Ok(m) if m.is_file() && m.dev() == g.dev && m.ino() == g.ino && m.permissions().mode() & 0o111 != 0 => {}
            _ => return Err(st(CHANGED)),
        }
        let limit = self.cfg.timeout;
        let timeout = if timeout_ms == 0 { limit } else { Duration::from_millis(u64::try_from(timeout_ms).unwrap_or(0)).min(limit) };
        let mut c = Command::new(&g.path);
        c.arg0(&g.name).args(&cmd.args).env_clear();
        c.stdin(if cmd.stdin.is_empty() { Stdio::null() } else { Stdio::piped() }).stdout(Stdio::piped()).stderr(Stdio::piped()).process_group(0);
        for (k, v) in self.env.iter() {
            c.env(k, v);
        }
        let mut child = c.spawn().map_err(|_| st(CANNOT_START))?;
        let pid = child.id();
        if let Some(mut sin) = child.stdin.take() {
            let data = cmd.stdin;
            // its own thread: a child that never reads must not block us (it is killed at the deadline)
            std::thread::spawn(move || {
                let _ = sin.write_all(&data);
            });
        }
        let cap = self.cfg.max_output;
        let out = drain(child.stdout.take().expect("piped"), cap);
        let err = drain(child.stderr.take().expect("piped"), cap);
        let deadline = Instant::now() + timeout;
        let mut nap = Duration::from_micros(200);
        let (code, outcome) = loop {
            match child.try_wait() {
                Ok(Some(s)) => break (s.code().unwrap_or(-1), i32::from(s.code().is_none() && s.signal().is_some())),
                Ok(None) => {
                    if Instant::now() >= deadline {
                        // kill the group BEFORE reaping: the pid cannot be reused while it is a zombie
                        kill_group(pid);
                        let _ = child.kill();
                        let _ = child.wait();
                        break (-1, 2);
                    }
                    std::thread::sleep(nap);
                    nap = (nap * 2).min(Duration::from_millis(10));
                }
                Err(_) => {
                    kill_group(pid);
                    let _ = child.wait();
                    break (-1, 1);
                }
            }
        };
        // anything the child left running in its group goes too, so the pipes close
        kill_group(pid);
        let grace = Instant::now() + DRAIN_GRACE;
        while Instant::now() < grace && !(lock(&out).eof && lock(&err).eof) {
            std::thread::sleep(Duration::from_millis(1));
        }
        let take = |s: &Arc<Mutex<Sink>>| {
            let mut g = lock(s);
            (std::mem::take(&mut g.data), g.truncated)
        };
        let (o, ot) = take(&out);
        let (e, et) = take(&err);
        Ok(Done { code, outcome, truncated: i32::from(ot) | (i32::from(et) << 1), out: o, err: e })
    }
}

impl Capability for ProcCap {
    fn begin_turn(&mut self) {
        self.ops = 0;
        self.turn_runs = 0;
    }

    fn take_fuel_cost(&mut self) -> u64 {
        std::mem::take(&mut self.fuel)
    }

    fn call(&mut self, func: &IdlFn, args: &[Value]) -> Result<Option<Value>, HostError> {
        let name = func.name.as_str();
        match name {
            "program_count" => return Ok(Some(Value::I32(self.programs.len() as i32))),
            "program_name" => {
                let i = arg_i32(args, 0)?;
                let g = usize::try_from(i).ok().and_then(|i| self.programs.get(i)).ok_or_else(|| st(BAD_ARG))?;
                return Ok(Some(Value::Str(g.name.clone())));
            }
            _ => {}
        }
        self.op()?;
        let h = arg_i32(args, 0)?;
        match name {
            "command" => {
                let prog = usize::try_from(h).ok().filter(|i| *i < self.programs.len()).ok_or_else(|| st(BAD_ARG))?;
                let id = self.cmds.insert(Cmd { prog, args: Vec::new(), arg_bytes: 0, stdin: Vec::new() }).ok_or_else(|| st(LIMIT))?;
                Ok(Some(Value::I32(id as i32)))
            }
            "arg" => {
                let v = arg_str(args, 1)?;
                let cmd = self.cmds.get_mut(h as u32).ok_or(HostError::Denied)?;
                if v.contains('\0') || v.len() > MAX_ARG_BYTES || cmd.args.len() >= MAX_ARGS || cmd.arg_bytes + v.len() + 1 > MAX_ARGV_TOTAL {
                    return Err(st(BAD_ARG));
                }
                cmd.arg_bytes += v.len() + 1;
                cmd.args.push(v.to_string());
                Ok(None)
            }
            "stdin" => {
                let d = arg_bytes(args, 1)?;
                let cmd = self.cmds.get_mut(h as u32).ok_or(HostError::Denied)?;
                if cmd.stdin.len() + d.len() > MAX_STDIN {
                    return Err(st(LIMIT));
                }
                cmd.stdin.extend_from_slice(d);
                Ok(None)
            }
            "run" => {
                let t = arg_i32(args, 1)?;
                // the Cmd is consumed whatever happens next
                let cmd = self.cmds.remove(h as u32).ok_or(HostError::Denied)?;
                if t < 0 {
                    return Err(st(BAD_ARG));
                }
                self.turn_runs += 1;
                if self.turn_runs > MAX_RUNS_PER_TURN || self.done.len() >= MAX_LIVE || self.runs_total.fetch_add(1, Ordering::Relaxed) >= MAX_RUNS_PER_RUN {
                    return Err(st(LIMIT));
                }
                self.fuel = self.fuel.saturating_add(RUN_FUEL + cmd.arg_bytes as u64 + cmd.stdin.len() as u64);
                let d = self.run_cmd(cmd, t)?;
                self.fuel = self.fuel.saturating_add((d.out.len() + d.err.len()) as u64);
                let id = self.done.insert(d).ok_or_else(|| st(LIMIT))?;
                Ok(Some(Value::I32(id as i32)))
            }
            "discard" => {
                self.cmds.remove(h as u32).ok_or(HostError::Denied)?;
                Ok(None)
            }
            "release" => {
                self.done.remove(h as u32).ok_or(HostError::Denied)?;
                Ok(None)
            }
            _ => {
                let d = self.done.get(h as u32).ok_or(HostError::Denied)?;
                match name {
                    "exit_code" => Ok(Some(Value::I32(d.code))),
                    "outcome" => Ok(Some(Value::I32(d.outcome))),
                    "truncated" => Ok(Some(Value::I32(d.truncated))),
                    "stdout_size" => Ok(Some(Value::I32(d.out.len() as i32))),
                    "stderr_size" => Ok(Some(Value::I32(d.err.len() as i32))),
                    "stdout" | "stderr" => {
                        let (off, len) = (arg_i32(args, 1)?, arg_i32(args, 2)?);
                        let (Ok(off), Ok(len)) = (usize::try_from(off), usize::try_from(len)) else { return Err(st(BAD_ARG)) };
                        if len > MAX_CHUNK {
                            return Err(st(BAD_ARG));
                        }
                        let buf = if name == "stdout" { &d.out } else { &d.err };
                        let start = off.min(buf.len());
                        let end = start.saturating_add(len).min(buf.len());
                        Ok(Some(Value::Bytes(buf[start..end].to_vec())))
                    }
                    other => Err(HostError::Trap(format!("proc: unexpected call `{other}`"))),
                }
            }
        }
    }
}
