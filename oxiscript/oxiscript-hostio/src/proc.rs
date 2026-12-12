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
use oxiscript_runtime::capability::{CallbackEvent, Capability, CapabilityProvider, HostError, InstanceCtx, Value};
use oxiscript_runtime::caps::asyncop::{OpGauge, OpLimits, OpResult, Ops};
use oxiscript_runtime::HandleTable;
use std::io::{Read, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::os::fd::AsFd;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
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
    /// Size, modification and change times at start: a file changed IN PLACE (same inode, for
    /// example appended to through a read-write `--allow-fs` grant) is "changed" too (BA-IO2-06).
    size: u64,
    mtime: (i64, i64),
    ctime: (i64, i64),
}

impl Granted {
    fn same_file(&self, m: &std::fs::Metadata) -> bool {
        m.is_file() && m.dev() == self.dev && m.ino() == self.ino && m.size() == self.size && (m.mtime(), m.mtime_nsec()) == self.mtime && (m.ctime(), m.ctime_nsec()) == self.ctime && m.permissions().mode() & 0o111 != 0
    }
}

pub struct ProcProvider {
    itf: Interface,
    programs: Arc<Vec<Granted>>,
    cfg: ProcConfig,
    /// The values of the granted variables, read from the operator's environment at start.
    env: Arc<Vec<(String, std::ffi::OsString)>>,
    runs: Arc<AtomicU32>,
    warnings: Vec<String>,
    gauge: Arc<OpGauge>,
}

const META_EXECUTORS: &[&str] = &[
    "sh", "bash", "dash", "zsh", "ksh", "fish", "csh", "tcsh", "env", "xargs", "find", "ssh", "sudo", "doas", "su", "nice", "nohup", "timeout", "busybox", "lua", "php", "awk", "gawk", "mawk", "make", "git", "tar", "vim", "vi", "nvim", "emacs", "ed", "less", "more", "man", "gdb", "strace", "ltrace", "valgrind", "script", "watch", "docker", "podman", "systemd-run", "nsenter", "chroot", "unshare", "setsid", "flock", "stdbuf", "ionice", "taskset", "chrt", "prlimit", "deno", "bun", "sed", "tclsh", "wish", "expect", "julia", "java", "Rscript", "R", "sqlite3", "psql", "mysql", "rsync", "scp", "sftp", "pkexec", "runuser", "start-stop-daemon", "run-parts", "parallel", "screen", "tmux", "oxi", "coreutils",
];
/// Tools that open network connections of their own: they reach past `--allow-net`.
const NETWORK_TOOLS: &[&str] = &["curl", "wget", "nc", "ncat", "netcat", "socat", "telnet", "ftp", "openssl"];

fn is_meta_executor(file: &str) -> bool {
    // the dynamic loader runs any program it is given as its first argument
    META_EXECUTORS.contains(&file) || ["python", "pypy", "ruby", "node", "perl", "ld-linux", "ld.so", "ld-musl", "ld64.so"].iter().any(|p| file.starts_with(p))
}

impl ProcProvider {
    /// Resolves every program once. Each must be an ABSOLUTE path to an executable regular file
    /// (after following symlinks): a bare name is never looked up in `PATH`.
    pub fn new(programs: &[String], cfg: ProcConfig) -> Result<ProcProvider, String> {
        if programs.is_empty() || programs.len() > MAX_PROGRAMS {
            return Err(format!("host:proc needs between 1 and {MAX_PROGRAMS} programs, not {}", programs.len()));
        }
        if !crate::fdclean::can_list() {
            return Err("--allow-proc: this system lists the open descriptors of a process in neither /proc/self/fd nor /dev/fd, so a child could inherit descriptors of oxi; host:proc is not available here".to_string());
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
            let names: Vec<String> = [path.file_name(), std::path::Path::new(p).file_name()].into_iter().flatten().map(|f| f.to_string_lossy().into_owned()).collect();
            // `oxi` itself under any name: running it lets the program grant itself everything
            let is_self = std::env::current_exe().ok().and_then(|e| std::fs::metadata(e).ok()).is_some_and(|m| m.dev() == md.dev() && m.ino() == md.ino());
            if is_self || names.iter().any(|f| is_meta_executor(f)) {
                warnings.push(format!("--allow-proc: `{p}` runs whatever program or script it is told to (a shell, interpreter, loader or launcher): the program can run anything the operator can"));
            } else if names.iter().any(|f| NETWORK_TOOLS.contains(&f.as_str())) {
                warnings.push(format!("--allow-proc: `{p}` opens network connections of its own: the program can reach hosts that --allow-net does not grant"));
            }
            if md.permissions().mode() & 0o6000 != 0 {
                warnings.push(format!("--allow-proc: `{p}` is set-user-ID or set-group-ID: it runs with rights the operator may not have"));
            }
            granted.push(Granted { name: p.clone(), path, dev: md.dev(), ino: md.ino(), size: md.size(), mtime: (md.mtime(), md.mtime_nsec()), ctime: (md.ctime(), md.ctime_nsec()) });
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
        Ok(ProcProvider { itf, programs: Arc::new(granted), cfg, env: Arc::new(env), runs: Arc::new(AtomicU32::new(0)), warnings, gauge: Arc::new(OpGauge::default()) })
    }

    /// Awaitable runs in flight (`oxi run` hands it to `TimerControl::watch`).
    pub fn gauge(&self) -> Arc<OpGauge> {
        Arc::clone(&self.gauge)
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
        let mut aops = Ops::new(OpLimits { max_ops: MAX_LIVE, ..OpLimits::default() }, LIMIT, ctx.seed ^ 0x6f70_7200);
        aops.set_gauge(Arc::clone(&self.gauge));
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
            aops,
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
    /// The awaitable runs (`run_begin`).
    aops: Ops<RunOp>,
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
    /// The run is over and its output was taken: the reader stops and closes the pipe, so a
    /// descendant that escaped the process group gets EPIPE instead of a reader that keeps a full
    /// buffer and a thread alive forever (BA-IO2-05).
    abandoned: bool,
}

fn lock(s: &Mutex<Sink>) -> std::sync::MutexGuard<'_, Sink> {
    s.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A host thread; `None` when the system cannot create one (never a panic: BA-IO2-07).
fn spawn(f: impl FnOnce() + Send + 'static) -> Option<()> {
    std::thread::Builder::new().name("oxi-proc-io".into()).spawn(f).ok().map(drop)
}

/// How often a pipe thread looks up from a silent pipe to see whether the run is over.
const PIPE_POLL: rustix::event::Timespec = rustix::event::Timespec { tv_sec: 0, tv_nsec: 100_000_000 };

/// Waits until `fd` is ready for `flags` or `PIPE_POLL` passes. `false` on a timeout.
fn ready(fd: &impl AsFd, flags: rustix::event::PollFlags) -> bool {
    let mut fds = [rustix::event::PollFd::new(fd, flags)];
    !matches!(rustix::event::poll(&mut fds, Some(&PIPE_POLL)), Ok(0) | Err(rustix::io::Errno::INTR))
}

fn drain(mut r: impl Read + AsFd + Send + 'static, cap: usize) -> Option<Arc<Mutex<Sink>>> {
    let sink = Arc::new(Mutex::new(Sink::default()));
    let s2 = Arc::clone(&sink);
    spawn(move || {
        let mut buf = [0u8; 8192];
        loop {
            // a silent pipe held by an escaped descendant must not keep this thread forever
            if !ready(&r, rustix::event::PollFlags::IN) {
                if lock(&s2).abandoned {
                    break;
                }
                continue;
            }
            match r.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let mut s = lock(&s2);
                    if s.abandoned {
                        break;
                    }
                    let take = cap.saturating_sub(s.data.len()).min(n);
                    s.data.extend_from_slice(&buf[..take]);
                    if take < n {
                        s.truncated = true;
                    }
                }
            }
        }
        lock(&s2).eof = true;
    })?;
    Some(sink)
}

/// Whether the child has exited, WITHOUT reaping it: while it is an unreaped zombie its pid (and so
/// its process group id) cannot be given to another process, so a group kill can only hit the
/// child's own group (BA-IO2-04).
fn exited_unreaped(pid: u32) -> bool {
    use rustix::process::{waitid, WaitId, WaitIdOptions};
    let Some(p) = i32::try_from(pid).ok().and_then(rustix::process::Pid::from_raw) else { return false };
    matches!(waitid(WaitId::Pid(p), WaitIdOptions::EXITED | WaitIdOptions::NOWAIT | WaitIdOptions::NOHANG), Ok(Some(_)))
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

    /// The blocking `run`: start the child and wait for it.
    fn run_cmd(&self, cmd: Cmd, timeout_ms: i32) -> Result<Done, HostError> {
        Ok(self.launch(cmd, timeout_ms)?.wait(&AtomicBool::new(false)))
    }

    /// Checks the file again and starts the child (stdin, output readers, own process group): everything
    /// of a run that can fail with a status. What is left is waiting (`Launched::wait`).
    fn launch(&self, cmd: Cmd, timeout_ms: i32) -> Result<Launched, HostError> {
        let g = &self.programs[cmd.prog];
        // The file must still be the one granted at start, unchanged.
        match std::fs::metadata(&g.path) {
            Ok(m) if g.same_file(&m) => {}
            _ => return Err(st(CHANGED)),
        }
        // No descriptor oxi inherited may reach the child (BA-IO2-02). If this process cannot even
        // list its descriptors, it does not start a child that could inherit unknown ones.
        if !crate::fdclean::mark_inherited_cloexec() {
            return Err(st(CANNOT_START));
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
        let abort = |child: &mut std::process::Child| {
            kill_group(pid);
            let _ = child.kill();
            let _ = child.wait();
            st(CANNOT_START)
        };
        let finished = Arc::new(AtomicBool::new(false));
        if let Some(mut sin) = child.stdin.take() {
            let data = cmd.stdin;
            let fin = Arc::clone(&finished);
            // its own thread: a child that never reads must not block us (it is killed at the
            // deadline), and a descendant that escaped the group and holds the pipe without
            // reading must not keep this thread after the run (BA-IO2-05). After POLLOUT a pipe
            // takes at least PIPE_BUF (4096) bytes without blocking.
            let started = spawn(move || {
                let mut rest = &data[..];
                while !rest.is_empty() && !fin.load(Ordering::Relaxed) {
                    if !ready(&sin, rustix::event::PollFlags::OUT) {
                        continue;
                    }
                    match sin.write(&rest[..rest.len().min(4096)]) {
                        Ok(0) => break,
                        Ok(n) => rest = &rest[n..],
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                        Err(_) => break,
                    }
                }
            });
            if started.is_none() {
                return Err(abort(&mut child));
            }
        }
        let cap = self.cfg.max_output;
        let (Some(out), Some(err)) = (child.stdout.take().and_then(|o| drain(o, cap)), child.stderr.take().and_then(|e| drain(e, cap))) else {
            return Err(abort(&mut child));
        };
        let deadline = Instant::now() + timeout;
        Ok(Launched { child, pid, out, err, finished, deadline })
    }
}

/// A started child that has not been waited for.
struct Launched {
    child: std::process::Child,
    pid: u32,
    out: Arc<Mutex<Sink>>,
    err: Arc<Mutex<Sink>>,
    finished: Arc<AtomicBool>,
    deadline: Instant,
}

impl Launched {
    /// Waits until the child exits, the time limit passes or `abort` is set; the last two kill its
    /// process group (while the child is still unreaped: BA-IO2-04), the same kill. Always reaps.
    fn wait(self, abort: &AtomicBool) -> Done {
        let Launched { mut child, pid, out, err, finished, deadline } = self;
        let mut nap = Duration::from_micros(200);
        let (code, outcome) = loop {
            // The child is only reaped AFTER what is left of its group was killed, and the group is
            // only killed while the child is unreaped (running, or an exited zombie): an unreaped
            // child keeps its pid, so the group id cannot have been given to an unrelated process
            // (BA-IO2-04). Nothing in this loop reaps before `kill_group`.
            let exited = exited_unreaped(pid);
            if !exited && !abort.load(Ordering::Relaxed) && Instant::now() < deadline {
                std::thread::sleep(nap);
                nap = (nap * 2).min(Duration::from_millis(10));
                continue;
            }
            kill_group(pid);
            if exited {
                match child.wait() {
                    Ok(s) => break (s.code().unwrap_or(-1), i32::from(s.code().is_none() && s.signal().is_some())),
                    Err(_) => break (-1, 1),
                }
            }
            // the time limit: the group (the child included) was killed above
            let _ = child.kill();
            let _ = child.wait();
            break (-1, 2);
        };
        // (anything the child left running in its group was killed before the child was reaped; no
        // kill after reaping, when the group id may already belong to someone else: BA-IO2-04)
        let grace = Instant::now() + DRAIN_GRACE;
        while Instant::now() < grace && !abort.load(Ordering::Relaxed) && !(lock(&out).eof && lock(&err).eof) {
            std::thread::sleep(Duration::from_millis(1));
        }
        finished.store(true, Ordering::Relaxed);
        let take = |s: &Arc<Mutex<Sink>>| {
            let mut g = lock(s);
            g.abandoned = true;
            (std::mem::take(&mut g.data), g.truncated)
        };
        let (o, ot) = take(&out);
        let (e, et) = take(&err);
        Done { code, outcome, truncated: i32::from(ot) | (i32::from(et) << 1), out: o, err: e }
    }
}

/// An awaitable `run`: the waiting happens on a worker thread of its own (the child's process group
/// kill and reaping stay in `Launched::wait`, BA-IO2-04); the result is picked up by `poll_ops`.
struct RunOp {
    cell: Arc<Mutex<Option<Done>>>,
    /// Set to stop the run: the worker kills the child's process group, reaps it and drops the output.
    abort: Arc<AtomicBool>,
    /// The `Run` handle made when the run was collected (undone if the operation is cancelled).
    reserved: Option<u32>,
}

impl Drop for RunOp {
    fn drop(&mut self) {
        // a cancelled operation, or an instance that ends with a child running: stop it
        self.abort.store(true, Ordering::Relaxed);
    }
}

impl ProcCap {
    /// `run_begin(cmd, timeout_ms, cb)`: `run` without the wait. The `Cmd` is consumed whatever happens,
    /// and so is `cb` (released on every error).
    fn run_begin(&mut self, args: &[Value]) -> Result<Option<Value>, HostError> {
        let cb = u32::try_from(arg_i32(args, 2)?).unwrap_or(0);
        match self.start_run(args) {
            Ok(op) => {
                let h = self.aops.begin(cb, op)?;
                Ok(Some(Value::I32(h as i32)))
            }
            Err(e) => self.aops.refuse(cb, e),
        }
    }

    fn start_run(&mut self, args: &[Value]) -> Result<RunOp, HostError> {
        let (h, t) = (arg_i32(args, 0)?, arg_i32(args, 1)?);
        let cmd = self.cmds.remove(h as u32).ok_or(HostError::Denied)?;
        if t < 0 {
            return Err(st(BAD_ARG));
        }
        if !self.aops.has_room() {
            return Err(st(LIMIT));
        }
        let live = self.done.len() + self.aops.iter_meta().filter(|(_, m)| m.reserved.is_none()).count();
        self.turn_runs += 1;
        if self.turn_runs > MAX_RUNS_PER_TURN || live >= MAX_LIVE || self.runs_total.fetch_add(1, Ordering::Relaxed) >= MAX_RUNS_PER_RUN {
            return Err(st(LIMIT));
        }
        self.fuel = self.fuel.saturating_add(RUN_FUEL + cmd.arg_bytes as u64 + cmd.stdin.len() as u64);
        let launched = self.launch(cmd, t)?;
        let cell: Arc<Mutex<Option<Done>>> = Arc::new(Mutex::new(None));
        let abort = Arc::new(AtomicBool::new(false));
        let (c2, a2) = (Arc::clone(&cell), Arc::clone(&abort));
        // the waiter owns the child from here; if no thread can be made it is killed and reaped here
        let slot = Arc::new(Mutex::new(Some(launched)));
        let s2 = Arc::clone(&slot);
        let started = spawn(move || {
            let l = s2.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
            if let Some(l) = l {
                let d = l.wait(&a2);
                *c2.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(d);
            }
        });
        if started.is_none() {
            if let Some(l) = slot.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take() {
                l.wait(&AtomicBool::new(true));
            }
            return Err(st(CANNOT_START));
        }
        Ok(RunOp { cell, abort, reserved: None })
    }

    /// Collects the runs that ended: each becomes a `Run` handle (made here, so it exists only for an
    /// operation that was not cancelled; `op_cancel` takes it back until the event is delivered).
    fn poll_runs(&mut self) {
        for h in self.aops.running_handles() {
            let Some(d) = self.aops.meta(h).and_then(|m| m.cell.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take()) else { continue };
            self.fuel = self.fuel.saturating_add((d.out.len() + d.err.len()) as u64);
            match self.done.insert(d) {
                Some(id) => {
                    if let Some(m) = self.aops.meta_mut(h) {
                        m.reserved = Some(id);
                    }
                    self.aops.complete(h, OpResult::ok(id as i32));
                }
                None => {
                    self.aops.complete(h, OpResult::err(LIMIT));
                }
            }
        }
    }
}

impl Capability for ProcCap {
    fn has_external_pending(&self) -> bool {
        self.aops.undelivered()
    }

    fn begin_turn(&mut self) {
        self.ops = 0;
        self.turn_runs = 0;
    }

    fn take_fuel_cost(&mut self) -> u64 {
        std::mem::take(&mut self.fuel)
    }

    fn take_events(&mut self, max: usize) -> Vec<CallbackEvent> {
        self.poll_runs();
        self.aops.ready_events(max)
    }

    fn is_event_valid(&mut self, ev: &CallbackEvent) -> bool {
        self.aops.commit(ev)
    }

    fn take_releases(&mut self, max: usize) -> Vec<u32> {
        self.aops.take_releases(max)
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
            // freeing is never refused by the call budget (it is still charged)
            "release" | "discard" | "op_cancel" => self.fuel = self.fuel.saturating_add(OP_FUEL),
            _ => self.op()?,
        }
        let h = arg_i32(args, 0)?;
        match name {
            "run_begin" => self.run_begin(args),
            "op_cancel" => {
                if let Some(op) = self.aops.cancel(h as u32)? {
                    // (dropping `op` sets its abort flag: the worker kills the process group and reaps)
                    if let Some(id) = op.reserved {
                        self.done.remove(id);
                    }
                }
                Ok(None)
            }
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
