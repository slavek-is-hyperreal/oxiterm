//! `oxi run` / `oxi build`: type-check the entry exactly like `oxi check`, lower it to Wasm and
//! either write the module (`build`) or run it (`run`) in `oxiscript-runtime` with the same
//! capabilities and limits as the browser playground (`oxiscript_playground::run`).
//!
//! Exit codes: 0 ok, 1 the program has errors, 2 usage / I/O / configuration (including a program that
//! needs a host interface this tool does not provide), 4 the program trapped (see SCHEMA.md).

use crate::check::{project_for, HostCache, EXIT_FATAL, EXIT_FINDINGS};
use crate::needs;
use crate::project::{self, Entry};
use crate::report;
use oxiscript_abi::sanitize::{sanitize_log, sanitize_terminal};
use oxiscript_abi::target::Target;
use oxiscript_playground::run::{run_wasm_cfg_canvas, RunConfig, DEFAULT_CANVAS, DEFAULT_FUEL};
use oxiscript_runtime::PolicyMode;
use std::collections::HashMap;
use std::path::PathBuf;

/// The program ran and stopped on a trap (overflow, bounds, out of fuel, ...).
pub const EXIT_TRAP: i32 = 4;

pub struct Args {
    pub file: Option<PathBuf>,
    /// `--fuel`: a number, or `unlimited`.
    pub fuel: Option<String>,
    pub allow_unlimited: bool,
    pub limits_mode: String,
    pub max_memory: Option<u32>,
    pub max_module_mib: Option<u32>,
    pub time_limit: Option<u64>,
    pub wall_limit: Option<u64>,
    pub output: Option<PathBuf>,
    pub build: bool,
    pub target: Option<String>,
    /// `run`: frame callbacks (`host:canvas@1`) to deliver after `main`.
    pub frames: u32,
    /// `run`: write the canvas here as a PNG.
    pub canvas_out: Option<PathBuf>,
    /// `run`: print run statistics (fuel used) on stderr.
    pub verbose: bool,
    /// `run`: `--allow-fs` grants for `host:fs@1` (stage 8.IO).
    pub allow_fs: Vec<String>,
    pub fs_max_file_mib: u64,
    /// `run`: the process and network grants (stage 8.IO slice 2).
    pub io: IoGrants,
    /// `run`: the isolate layer (stage 8.4).
    pub iso: IsoFlags,
}

/// The flags that only matter for a program that uses isolates (`host:iso`).
#[derive(Default)]
pub struct IsoFlags {
    /// `--sched det|par|par:N`.
    pub sched: Option<String>,
    /// `--replay LOG`.
    pub replay: Option<PathBuf>,
    /// `--choice-log FILE`.
    pub choice_log: Option<PathBuf>,
}

/// The operator's `--allow-proc`, `--allow-net` and `--allow-listen` grants and their knobs.
pub struct IoGrants {
    pub allow_proc: Vec<String>,
    pub proc_timeout: u64,
    pub proc_max_output_kib: usize,
    pub proc_env: Vec<String>,
    pub allow_net: Vec<String>,
    pub allow_listen: Vec<String>,
}

impl Default for IoGrants {
    fn default() -> Self {
        IoGrants { allow_proc: Vec::new(), proc_timeout: 10, proc_max_output_kib: 1024, proc_env: Vec::new(), allow_net: Vec::new(), allow_listen: Vec::new() }
    }
}

/// Plain-English reason for a stop id from the runtime.
pub(crate) fn explain(reason: &str) -> &'static str {
    match reason {
        "overflow" => "an integer operation overflowed (use `+%` to wrap or `+|` to saturate)",
        "div_by_zero" => "division by zero",
        "bounds" => "an array or string index was out of bounds, or shift amount out of range",
        "bad_cast" => "a checked downcast failed",
        "null_deref" => "a null value was used",
        "out_of_memory" => "the program ran out of memory",
        "assert" => "an assertion failed",
        "bad_utf8" => "invalid UTF-8 text",
        "panic" => "the program called panic",
        "host_denied" => "the program used a capability it was not given",
        "host_bad_argument" => "a host function rejected an argument (for example a log message or state key over 64 KiB)",
        "unreachable" => "the program reached unreachable code",
        "limits_refused" => "the program asks for more resources than this run allows (see the message above)",
        "out_of_fuel" => "the program used up its instruction budget (an endless loop? raise it with --fuel)",
        "stack_overflow" => "the call stack is too deep (endless recursion?)",
        "time_limit" => "the program hit a time limit (the line above names which one)",
        "memory_bounds" => "a memory access was out of range",
        _ => "the runtime stopped the program",
    }
}

/// `eprintln!` that never panics: a closed or full stderr is ignored (the exit code still says what happened).
macro_rules! errln {
    ($($a:tt)*) => {{
        use std::io::Write;
        let _ = writeln!(std::io::stderr().lock(), $($a)*);
    }};
}

/// A package name that is safe to use as the default output file name.
fn valid_package_name(n: &str) -> bool {
    (1..=64).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Output sink for `run`: a closed pipe ends quietly (exit 0, like `cat | head`), any other write error is exit 2.
pub(crate) enum Sink {
    Ok,
    Closed,
    Failed(String),
}

pub(crate) fn emit(to_err: bool, line: &str) -> Sink {
    use std::io::Write;
    let r = if to_err { writeln!(std::io::stderr().lock(), "{line}") } else { writeln!(std::io::stdout().lock(), "{line}") };
    match r {
        Ok(()) => Sink::Ok,
        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => Sink::Closed,
        Err(e) => Sink::Failed(e.to_string()),
    }
}

/// The `host:fs` provider, a one-line description of the grants and the warnings about them.
type FsGrant = (std::sync::Arc<dyn oxiscript_runtime::CapabilityProvider>, String, Vec<String>, std::sync::Arc<oxiscript_runtime::caps::asyncop::OpGauge>);

/// The `host:fs` provider for the operator's `--allow-fs` grants, a one-line description of them
/// and the warnings about them (a read-only grant inside a read-write one).
#[cfg(unix)]
fn fs_provider(specs: &[String], max_file_mib: u64) -> Result<FsGrant, String> {
    if !(1..=4096).contains(&max_file_mib) {
        return Err("--fs-max-file-mib must be between 1 and 4096".to_string());
    }
    let grants: Result<Vec<_>, String> = specs.iter().map(|s| oxiscript_hostio::parse_grant(s)).collect();
    let p = oxiscript_hostio::FsProvider::new(&grants?, max_file_mib)?;
    let what = p.describe().join(", ");
    let warnings = p.warnings().to_vec();
    let gauge = p.gauge();
    Ok((std::sync::Arc::new(p), what, warnings, gauge))
}

#[cfg(not(unix))]
fn fs_provider(_specs: &[String], _max_file_mib: u64) -> Result<FsGrant, String> {
    Err("--allow-fs is not supported on this platform".to_string())
}

/// A provider for one granted capability, the one-line description of it for the start notice, and
/// its warnings.
type Granted = (std::sync::Arc<dyn oxiscript_runtime::CapabilityProvider>, String, Vec<String>, std::sync::Arc<oxiscript_runtime::caps::asyncop::OpGauge>);

/// `host:proc` for the operator's `--allow-proc` programs. A program inside a read-write
/// `--allow-fs` grant could be rewritten by the program that is allowed to run it: that is warned.
#[cfg(unix)]
fn proc_provider(io: &IoGrants, fs_specs: &[String]) -> Result<Granted, String> {
    let programs = oxiscript_hostio::parse_programs(&io.allow_proc)?;
    let cfg = oxiscript_hostio::ProcConfig::new(io.proc_timeout, io.proc_max_output_kib, io.proc_env.clone())?;
    let p = oxiscript_hostio::ProcProvider::new(&programs, cfg)?;
    let mut warnings = p.warnings().to_vec();
    for spec in fs_specs {
        if let Ok(g) = oxiscript_hostio::parse_grant(spec) {
            if g.read_only {
                continue;
            }
            if let Ok(dir) = std::fs::canonicalize(&g.dir) {
                for exe in p.paths() {
                    if exe.starts_with(&dir) {
                        warnings.push(format!("--allow-proc: `{}` lies inside the read-write file grant `{}`: the program can replace or change it", exe.display(), g.dir));
                    }
                }
            }
        }
    }
    let what = p.describe().join(", ");
    let gauge = p.gauge();
    Ok((std::sync::Arc::new(p), what, warnings, gauge))
}

#[cfg(not(unix))]
fn proc_provider(_io: &IoGrants, _fs_specs: &[String]) -> Result<Granted, String> {
    Err("--allow-proc is not supported on this platform".to_string())
}

/// `host:net` for the operator's `--allow-net` and `--allow-listen` grants.
#[cfg(unix)]
fn net_provider(io: &IoGrants) -> Result<Granted, String> {
    let p = oxiscript_hostio::NetProvider::new(&io.allow_net, &io.allow_listen)?;
    let what = p.describe().join(", ");
    let warnings = p.warnings().to_vec();
    let gauge = p.gauge();
    Ok((std::sync::Arc::new(p), what, warnings, gauge))
}

#[cfg(not(unix))]
fn net_provider(_io: &IoGrants) -> Result<Granted, String> {
    Err("--allow-net and --allow-listen are not supported on this platform".to_string())
}

pub fn run(a: &Args) -> i32 {
    let cmd = if a.build { "build" } else { "run" };
    let entry = a.file.clone().unwrap_or_else(|| PathBuf::from("main.oxs"));
    let src = match project::read_regular(&entry, project::MAX_SOURCE_BYTES) {
        Ok(s) => s,
        Err(project::ReadError::Skipped(e) | project::ReadError::Failed(e) | project::ReadError::TooLarge(e) | project::ReadError::NotUtf8(e)) => {
            errln!("error: {}: {}", sanitize_terminal(&entry.display().to_string()), sanitize_terminal(&e));
            return EXIT_FATAL;
        }
    };
    let mut cache: HostCache = HashMap::new();
    let prj = match project_for(&mut cache, &entry) {
        Ok(h) => h,
        Err(e) => {
            errln!("error: {}", sanitize_terminal(&e));
            return EXIT_FATAL;
        }
    };
    let target = a.target.as_deref().and_then(Target::parse).or_else(|| prj.manifest.as_ref().and_then(|m| m.target)).unwrap_or_default();
    let ent = Entry { path: &entry, src };
    let checked = project::check_entry(&ent, &prj.opts);
    let mut diags = report::collect(&checked);
    if let Some(m) = &prj.manifest {
        diags.extend(needs::check(&checked, m, &prj.opts.hosts));
    }
    let mut sources: HashMap<String, String> = checked.files.iter().map(|f| (f.display.clone(), f.src.clone())).collect();
    if !diags.is_empty() {
        for d in &diags {
            errln!("{}", report::render_human(d, &|f| sources.get(f).cloned(), false));
        }
    }
    let unsafe_allow = crate::rust_bridge::effective_unsafe_allow(&prj.manifest.as_ref().map_or_default(|m| m.allow_unsafe_link.clone()));
    let mut linked: std::collections::BTreeSet<String> = checked.files.iter().filter_map(|f| f.display.strip_prefix("rust:").map(str::to_string)).collect();
    if checked.checked.has_inline_rust() {
        linked.insert("inline".to_string());
    }
    for l in crate::rustnotice::lines_with_locals(&linked, &checked.local_crates, &unsafe_allow) {
        project::note(l);
    }
    if diags.iter().any(|d| d.severity == "error" || d.severity == "internal") {
        errln!("oxi {cmd}: not {}: the program has errors", if a.build { "built" } else { "run" });
        return EXIT_FINDINGS;
    }
    let custom_runtime = match project::build_custom_runtime_for_run(&checked, &prj.opts, true, &unsafe_allow) {
        Ok((cr, _)) => cr,
        Err((r_diags, rs_sources)) => {
            for (k, v) in rs_sources {
                sources.entry(k).or_insert(v);
            }
            for d in &r_diags {
                errln!("{}", report::render_human(d, &|f| sources.get(f).cloned(), false));
            }
            errln!("oxi {cmd}: Rust crate compilation failed");
            return EXIT_FINDINGS;
        }
    };
    let (wasm, notes) = match project::compile_entry_with_runtime_diagnostics(&ent, &prj.opts, target, prj.manifest.as_ref().and_then(|m| m.limits), custom_runtime) {
        Ok(res) => res,
        Err(ds) => {
            for d in &ds.0 {
                errln!("error[{}]: {}", d.code, sanitize_terminal(&d.message));
            }
            errln!("oxi {cmd}: the program could not be compiled");
            return EXIT_FINDINGS;
        }
    };
    for d in &notes {
        if let Some(diag) = d.span.and_then(|sp| report::diag_at(&checked.files, sp, &d.code, d.message.clone(), Vec::new())) {
            errln!("{}", report::render_human(&diag, &|f| sources.get(f).cloned(), false));
        } else {
            errln!("warning[{}]: {}", d.code, sanitize_terminal(&d.message));
        }
    }
    if a.build {
        let out = if let Some(o) = a.output.clone() {
            o
        } else {
            let name = prj.manifest.as_ref().map_or_else(|| entry.file_stem().map_or_else(|| "out".to_string(), |s| s.to_string_lossy().into_owned()), |m| m.name.clone());
            if !valid_package_name(&name) {
                errln!("error: [package] name {} is not usable as a file name (allowed: A-Z a-z 0-9 _ -, 1 to 64 characters); fix oxi.toml or pass -o FILE", sanitize_terminal(&format!("{name:?}")));
                return EXIT_FATAL;
            }
            PathBuf::from(format!("{name}.wasm"))
        };
        if let Err(e) = project::write_atomic_bytes(&out, &wasm, true) {
            errln!("error: {}: {}", sanitize_terminal(&out.display().to_string()), sanitize_terminal(&e));
            return EXIT_FATAL;
        }
        errln!("oxi build: wrote {} ({} bytes, target {target})", sanitize_terminal(&out.display().to_string()), wasm.len());
        return 0;
    }
    let (fuel, unlimited) = match a.fuel.as_deref().map(str::trim) {
        None => (DEFAULT_FUEL, false),
        Some("unlimited") => (DEFAULT_FUEL, true),
        Some(s) => match s.parse::<u64>() {
            Ok(0) => (DEFAULT_FUEL, false),
            Ok(n) => (n, false),
            Err(_) => {
                errln!("error: --fuel takes a whole number or `unlimited`, not {}", sanitize_terminal(&format!("{s:?}")));
                return EXIT_FATAL;
            }
        },
    };
    let mut cfg = RunConfig::new(fuel, target);
    cfg.unlimited_fuel = unlimited;
    cfg.allow_unlimited = a.allow_unlimited;
    cfg.mode = match a.limits_mode.as_str() {
        "grant" => PolicyMode::Grant,
        "grant-less" => PolicyMode::GrantLess,
        _ => PolicyMode::Refuse,
    };
    if a.max_memory == Some(0) {
        errln!("error: --max-memory must be at least 1 MiB");
        return EXIT_FATAL;
    }
    cfg.max_memory_mib = a.max_memory;
    if a.max_module_mib == Some(0) {
        errln!("error: --max-module-mib must be at least 1 MiB");
        return EXIT_FATAL;
    }
    cfg.max_module_bytes = a.max_module_mib.map(|m| (m as usize).saturating_mul(1024 * 1024));
    cfg.module_limit_hint = Some("host: oxi run (raise `--max-module-mib N` or omit it to disable)".into());
    if a.time_limit == Some(0) {
        errln!("error: --time-limit must be at least 1 second");
        return EXIT_FATAL;
    }
    if a.wall_limit == Some(0) {
        errln!("error: --wall-limit must be at least 1 second");
        return EXIT_FATAL;
    }
    cfg.wall_total_micros = a.wall_limit.map(|s| s.min(31_536_000).saturating_mul(1_000_000));
    cfg.wall_micros = a.time_limit.map(|s| s.min(86_400).saturating_mul(1_000_000));
    // The wall clock is needed whenever unlimited fuel could be granted (the timer is what stops a
    // runaway loop); plain `oxi run` runs without the runtime's timer, so fuel alone decides where a
    // program stops. (The program-visible `host:clock@1` below is separate: a program that reads
    // it is not reproducible.)
    cfg.use_clock = unlimited || a.allow_unlimited;
    // the loader's own notices (partial grant, unlimited fuel) are printed as they happen, before the program starts
    // Native-only capabilities (stage 8.IO). The clock is always there (a program that reads it is not
    // reproducible: documented); the file system only for directories the operator names.
    cfg.extra_providers.push(std::sync::Arc::new(oxiscript_hostio::ClockProvider::new()));
    let timer_provider = std::sync::Arc::new(oxiscript_runtime::caps::timer::TimerProvider::real_clock());
    cfg.timer_control = Some(timer_provider.control());
    cfg.extra_providers.push(timer_provider);
    if !a.allow_fs.is_empty() {
        match fs_provider(&a.allow_fs, a.fs_max_file_mib) {
            Ok((p, what, warnings, gauge)) => {
                project::note(format!("host:fs granted: {}", sanitize_terminal(&what)));
                for w in &warnings {
                    errln!("warning: {}", sanitize_terminal(w));
                }
                if let Some(ctrl) = &cfg.timer_control {
                    ctrl.watch(gauge);
                }
                cfg.extra_providers.push(p);
            }
            Err(e) => {
                errln!("error: {}", sanitize_terminal(&e));
                return EXIT_FATAL;
            }
        }
    }
    if !a.io.allow_proc.is_empty() || !a.io.proc_env.is_empty() {
        match proc_provider(&a.io, &a.allow_fs) {
            Ok((p, what, warnings, gauge)) => {
                project::note(format!("host:proc granted: {}", sanitize_terminal(&what)));
                for w in &warnings {
                    errln!("warning: {}", sanitize_terminal(w));
                }
                if let Some(ctrl) = &cfg.timer_control {
                    ctrl.watch(gauge);
                }
                cfg.extra_providers.push(p);
            }
            Err(e) => {
                errln!("error: {}", sanitize_terminal(&e));
                return EXIT_FATAL;
            }
        }
    }
    if !a.io.allow_net.is_empty() || !a.io.allow_listen.is_empty() {
        match net_provider(&a.io) {
            Ok((p, what, warnings, gauge)) => {
                project::note(format!("host:net granted: {}", sanitize_terminal(&what)));
                for w in &warnings {
                    errln!("warning: {}", sanitize_terminal(w));
                }
                if let Some(ctrl) = &cfg.timer_control {
                    ctrl.watch(gauge);
                }
                cfg.extra_providers.push(p);
            }
            Err(e) => {
                errln!("error: {}", sanitize_terminal(&e));
                return EXIT_FATAL;
            }
        }
    }
    // Capsules (stage 8.Capsule): only those `oxi.toml` declares; each is its own sandbox with its own limits.
    if let Some(m) = &prj.manifest {
        if let Some(bad) = crate::capsulecmd::undeclared(m).into_iter().next() {
            errln!("error[{}]: {}", &bad[..9], sanitize_terminal(&bad[11..]));
            return EXIT_FATAL;
        }
        if !m.capsules.is_empty() {
            let Some(root) = project::find_root(&entry) else {
                errln!("error: capsules need a project directory with oxi.toml");
                return EXIT_FATAL;
            };
            match crate::capsulecmd::providers(&root, m) {
                Ok(ps) => {
                    for (p, d) in ps.into_iter().zip(&m.capsules) {
                        project::note(format!("capsule `{}` loaded (fuel {}, memory {} MiB)", d.name, d.fuel.map_or_else(|| "default".to_string(), |f| f.to_string()), d.memory_mib.map_or_else(|| "default".to_string(), |f| f.to_string())));
                        cfg.extra_providers.push(p);
                    }
                }
                Err(e) => {
                    errln!("error[{}]: {}", &e[..9], sanitize_terminal(&e[11..]));
                    return EXIT_FATAL;
                }
            }
        }
    }
    cfg.on_notice = Some(std::sync::Arc::new(|line: &str| errln!("{}", sanitize_terminal(line))));
    // A program that uses isolates runs as a network (stage 8.4); `host:iso` is granted here and only here.
    let needs = oxiscript_runtime::iso::manifest_needs(&wasm);
    if crate::isorun::uses_isolates(&needs) {
        let sched = match a.iso.sched.as_deref().map_or(Ok(crate::isorun::Sched::Det), crate::isorun::parse_sched) {
            Ok(s) => s,
            Err(e) => {
                errln!("error: {e}");
                return EXIT_FATAL;
            }
        };
        let na = crate::isorun::NetArgs {
            sched,
            replay: a.iso.replay.clone(),
            choice_log_out: a.iso.choice_log.clone(),
            save_on_failure: Some(PathBuf::from("oxi-choice.log")),
            choice_log: prj.manifest.as_ref().and_then(|m| m.choice_log),
            time_limit_secs: a.time_limit.unwrap_or(60),
            wall_limit_secs: a.wall_limit,
            verbose: a.verbose,
            needs,
            connection: prj.manifest.as_ref().and_then(|m| m.connection),
        };
        return crate::isorun::run(&wasm, &cfg, &na);
    }
    if a.iso.sched.is_some() || a.iso.replay.is_some() || a.iso.choice_log.is_some() {
        errln!("error: --sched, --replay and --choice-log are for programs that use isolates (`host:iso`); this program does not import it");
        return EXIT_FATAL;
    }
    let (report, canvas) = run_wasm_cfg_canvas(&wasm, &cfg, a.frames, DEFAULT_CANVAS);

    if let Some(out) = &a.canvas_out {
        let snap = canvas.snapshot();
        if let Err(e) = project::write_atomic_bytes(out, &snap.to_png(), true) {
            errln!("error: {}: {}", sanitize_terminal(&out.display().to_string()), sanitize_terminal(&e));
            return EXIT_FATAL;
        }
        errln!("oxi run: wrote {} ({}x{}, pixel hash {:016x})", sanitize_terminal(&out.display().to_string()), snap.width(), snap.height(), snap.hash());
    }
    let mut pipe_closed = false;
    for l in &report.lines {
        let clean = sanitize_log(&l.msg);
        let r = if l.level >= 3 { emit(true, &format!("{}: {clean}", if l.level == 3 { "warn" } else { "error" })) } else { emit(false, &clean) };
        match r {
            Sink::Ok => {}
            Sink::Closed => {
                pipe_closed = true;
                break;
            }
            Sink::Failed(e) => {
                let _ = emit(true, &format!("oxi run: cannot write output: {}", sanitize_terminal(&e)));
                return EXIT_FATAL;
            }
        }
    }
    if pipe_closed {
        return 0;
    }
    if report.dropped > 0 {
        let _ = emit(true, &format!("oxi run: {} log line(s) dropped (output cap)", report.dropped));
    }
    match report.stop {
        None => {
            if a.verbose {
                let _ = emit(true, &format!("oxi run: fuel used: {}", report.fuel_used));
            }
            0
        }
        Some(s) if s.reason == "rejected" && s.code == "OXS-E0409" => {
            let _ = emit(true, &format!("error[{}]: {}", s.code, sanitize_terminal(&s.detail)));
            EXIT_FATAL
        }
        Some(s) if s.reason == "rejected" && s.code == "OXS-E0434" => {
            let _ = emit(true, &format!("error[{}]: {} (split the function: a function's frame is every local it declares plus its deepest operand stack)", s.code, sanitize_terminal(&s.detail)));
            EXIT_FATAL
        }
        Some(s) if s.reason == "rejected" => {
            let _ = emit(true, &format!("error: {} (`oxi run` provides host:log@1, host:state@1, host:canvas@1, host:clock@1 and host:timer@1, and host:fs@1, host:proc@1 and host:net@1 only with `--allow-fs=DIR`, `--allow-proc=PROGRAM` and `--allow-net=HOST:PORT` / `--allow-listen=IP:PORT`; use `oxi build` for other interfaces)", sanitize_terminal(&s.detail)));
            EXIT_FATAL
        }
        Some(s) if s.reason == "limits_refused" => {
            let _ = emit(true, &format!("error[{}]: {}", s.code, sanitize_terminal(&s.detail)));
            let _ = emit(true, "oxi run: not run: raise the maximum (`--fuel N`, `--max-memory MIB`, `--allow-unlimited`), ask for less in `@limits` / `[limits]`, or use `--limits-mode grant-less`");
            EXIT_FATAL
        }
        Some(s) => {
            if a.verbose {
                let _ = emit(true, &format!("oxi run: fuel used: {}", report.fuel_used));
            }
            if s.reason == "host_error" || s.reason == "limit" || s.reason == "time_limit" {
                let _ = emit(true, &format!("oxi run: {}", sanitize_terminal(&s.detail)));
            }
            let _ = emit(true, &format!("oxi run: stopped: {} [{}]", explain(s.reason), s.code));
            EXIT_TRAP
        }
    }
}
