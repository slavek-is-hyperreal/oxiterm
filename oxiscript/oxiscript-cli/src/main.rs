//! `oxi`: the OxiScript command-line tool (slice 8.D, DevKit v0).
//!
//! Exit codes (all commands): `0` success, `1` findings (errors reported,
//! `fmt --check` would change a file), `2` usage / I/O / configuration error,
//! `3` reserved (it used to mean "not merged yet"; never reused), `4` the program
//! ran and stopped on a trap (`run`: overflow, bounds, out of fuel, ...).
#![forbid(unsafe_code)]
#![allow(
    clippy::too_many_lines,
    clippy::needless_pass_by_value,
    clippy::many_single_char_names,
    clippy::format_push_string,
    clippy::doc_markdown,
    clippy::match_same_arms,
    clippy::single_match_else
)]

mod capsulecmd;
mod check;
mod examples;
mod explain;
mod fmtcmd;
mod hints;
mod isorun;
#[cfg(test)]
mod isorun_tests;
mod limits;
mod manifest;
mod needs;
mod newcmd;
mod project;
mod report;
mod runcmd;
mod rust_audit;
mod rust_bridge;
mod rust_bridge_tpl;
mod rustnotice;
mod testcmd;

use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "oxi", version, long_version = concat!(env!("CARGO_PKG_VERSION"), "\nOxiScript 0.0.x: nothing is guaranteed before 1.0.0 (docs/oxiscript/VERSIONING.md)"), about = "The OxiScript toolchain: check, fmt, explain, new, run, build, test")]
struct Cli {
    /// Operator choice: let the local Rust crate SPEC (`./crates/x`) link into the module although it contains `unsafe`
    /// (it would run in a capsule by default, 8.Capsule). Repeatable; a project's `oxi.toml` can name it in `[rust] allow_unsafe_link`.
    /// The environment variable `OXI_ALLOW_UNSAFE_LINK` (comma-separated) is the same operator choice, with the same `OXS-W0433` warning.
    #[arg(long = "allow-unsafe-link", value_name = "SPEC", global = true, env = "OXI_ALLOW_UNSAFE_LINK", value_delimiter = ',')]
    allow_unsafe_link: Vec<String>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
#[allow(clippy::large_enum_variant)]
enum Cmd {
    /// Type-check files or directories (default: the current directory).
    Check {
        paths: Vec<PathBuf>,
        /// Machine-readable output (schema in SCHEMA.md).
        #[arg(long)]
        json: bool,
        /// Read one source from stdin (name it with --stdin-path).
        #[arg(long)]
        stdin: bool,
        /// Path used for stdin input (project lookup, messages).
        #[arg(long, value_name = "PATH")]
        stdin_path: Option<PathBuf>,
        /// Apply machine-applicable fixes to the files, then check again (not with --stdin).
        #[arg(long, conflicts_with = "stdin")]
        fix: bool,
        /// Apply only one kind of fix: `semicolons` inserts the missing `;` and nothing else. With
        /// --stdin the fixed source is written to stdout.
        #[arg(long, value_name = "KIND", value_parser = ["semicolons"], conflicts_with_all = ["fix", "json"])]
        fix_only: Option<String>,
        /// Compilation target: device (default), web or server. A build setting, not a language construct; `oxi.toml` `[package] target` sets the default.
        #[arg(long, value_name = "TARGET", value_parser = ["device", "web", "server"])]
        target: Option<String>,
        /// Skip the code-generation checks (the frame cap `OXS-E0434`): by default check also compiles a program the front end accepts, so that it agrees with `oxi build`.
        #[arg(long)]
        no_codegen_checks: bool,
    },
    /// Format files in the canonical style (no options).
    Fmt {
        paths: Vec<PathBuf>,
        /// Report files that would change; change nothing.
        #[arg(long)]
        check: bool,
        /// Format stdin to stdout.
        #[arg(long)]
        stdin: bool,
    },
    /// Explain a reason code, for example `OXS-E0102`.
    Explain { code: String },
    /// Create a project.
    New {
        name: String,
        /// blink | touch-button | sensor-dashboard | oxiui-page | rust-crate | server
        #[arg(long, default_value = "blink")]
        template: String,
    },
    /// Compile and run a program (default entry: main.oxs). `host:log` prints to stdout (warn and error to stderr).
    Run {
        file: Option<PathBuf>,
        /// Instruction budget per call (default 10000000; 0 means the default, as in the browser); running out ends the program with exit 4. A budget of 2^50 (1125899906842624) or more is treated like `unlimited` (clock, wall cap, notice). It is also the most a program may ask for with `@limits` / `[limits]`. `unlimited` switches the budget off for this run (never the default): the wall-clock limit (`--time-limit`) and the memory limit stay, and a notice is printed.
        #[arg(long, value_name = "N|unlimited")]
        fuel: Option<String>,
        /// Let a program that asks for `fuel: "unlimited"` have it (refused without this flag).
        #[arg(long)]
        allow_unlimited: bool,
        /// What to do with a request above the maxima: `refuse` (default, exit 2, OXS-E0432), `grant-less` (run with the maximum and warn, OXS-W0430) or `grant` (run with the maximum silently). Never more than the maximum.
        #[arg(long, value_name = "MODE", value_parser = ["refuse", "grant-less", "grant"], default_value = "refuse")]
        limits_mode: String,
        /// The memory maximum in MiB (default 16): the most a program may ask for with `@limits` / `[limits]` AND the memory every program gets, so it also lowers the limit of a program that asks for nothing. 0 is refused.
        #[arg(long, value_name = "MIB")]
        max_memory: Option<u32>,
        /// Optional compiled `.wasm` module size cap in MiB (off by default for `oxi run`; pass N > 0 to enforce a host limit). 0 is refused.
        #[arg(long, value_name = "MIB")]
        max_module_mib: Option<u32>,
        /// Run-time limit in seconds (default 60): the time the program RUNS (one call with unlimited fuel, and all its turns together while it waits for timers and operations). Time spent waiting for an external operation (accept, recv, sleep, proc run) is not counted, so a server parked in an accept is not stopped by it; see `--wall-limit`.
        #[arg(long, value_name = "SECONDS")]
        time_limit: Option<u64>,
        /// Total wall-clock limit in seconds, waiting included (off by default): ends a program that waits for ever. 0 is refused.
        #[arg(long, value_name = "SECONDS")]
        wall_limit: Option<u64>,
        /// Compilation target: device (default), web or server. A build setting, not a language construct; `oxi.toml` `[package] target` sets the default.
        #[arg(long, value_name = "TARGET", value_parser = ["device", "web", "server"])]
        target: Option<String>,
        /// After `main`, deliver this many frame callbacks (`host:canvas@1` `on_frame`), at most 100000.
        #[arg(long, value_name = "N", default_value_t = 0)]
        frames: u32,
        /// Write the canvas (`host:canvas@1`, 320 x 200) as a PNG after the run; prints its size and pixel hash on stderr.
        #[arg(long, value_name = "FILE")]
        canvas_out: Option<PathBuf>,
        /// Print run statistics (such as fuel used) on stderr.
        #[arg(short, long)]
        verbose: bool,
        /// Grant a directory to the program's `host:fs@1` (repeatable, at most 16): `DIR`, `DIR:ro` (read-only) or `NAME=DIR[:ro]`. The program sees only relative paths below it (never `..`, absolute paths or symlinks that lead out). Without this flag a program that imports `host:fs` is not run.
        #[arg(long = "allow-fs", value_name = "DIR[:ro]")]
        allow_fs: Vec<String>,
        /// Largest file `host:fs@1` reads or grows a file to, in MiB (default 64, at most 4096).
        #[arg(long, value_name = "MIB", default_value_t = 64)]
        fs_max_file_mib: u64,
        /// Allow the program's `host:proc@1` to run these programs (`PROGRAM[,PROGRAM]`, repeatable, at most 16). Each is an ABSOLUTE path to an executable file (never looked up in PATH); the program picks one by index and gives arguments as a list (no shell). The child gets an empty environment, no inherited descriptors and its own process group. Without this flag a program that imports `host:proc` is not run.
        #[arg(long = "allow-proc", value_name = "PROGRAM", value_delimiter = ',')]
        allow_proc: Vec<String>,
        /// Time limit of one child process in seconds (default 10, at most 600).
        #[arg(long, value_name = "SECONDS", default_value_t = 10)]
        proc_timeout: u64,
        /// Captured standard output and standard error of a child, each, in KiB (default 1024); more is dropped.
        #[arg(long, value_name = "KIB", default_value_t = 1024)]
        proc_max_output_kib: usize,
        /// Copy these variables from the operator's environment into every child (`NAME[,NAME]`); nothing else is passed on.
        #[arg(long = "proc-env", value_name = "NAME", value_delimiter = ',')]
        proc_env: Vec<String>,
        /// Allow the program's `host:net@1` to connect to exactly these `HOST:PORT` (repeatable). A name is resolved ONCE at start and only those addresses are used; the program picks a grant by index and never names a host.
        #[arg(long = "allow-net", value_name = "HOST:PORT", value_delimiter = ',')]
        allow_net: Vec<String>,
        /// Allow the program's `host:net@1` to listen on exactly these `IP:PORT` (repeatable; an IP literal, `[::1]:8080` for IPv6). A non-loopback address gets a warning.
        #[arg(long = "allow-listen", value_name = "IP:PORT", value_delimiter = ',')]
        allow_listen: Vec<String>,
        /// Isolates (a program that imports `host:iso`): the scheduler. `det` (default) runs the isolates one after the other in a fixed order on this thread; `par` / `par:N` runs them on N threads (default: the cores, at most 8). For a program that makes no timing-dependent choice (no `try_send`, no `select`) and in which no isolate stops by itself, both give the same results.
        #[arg(long, value_name = "det|par[:N]")]
        sched: Option<String>,
        /// Isolates: replay the explicit choices (`try_send` outcomes) recorded in this file by an earlier `--choice-log`. A choice that cannot be honoured is a note, not a trap.
        #[arg(long, value_name = "LOG")]
        replay: Option<PathBuf>,
        /// Isolates: write the choice log of this run to FILE (recording is on by default; `[runtime] choice_log = false` in `oxi.toml` turns it off).
        #[arg(long, value_name = "FILE")]
        choice_log: Option<PathBuf>,
    },
    /// Compile a program to a Wasm module (default entry: main.oxs; default output: <name>.wasm).
    Build {
        file: Option<PathBuf>,
        /// Output file.
        #[arg(short, long, value_name = "FILE")]
        output: Option<PathBuf>,
        /// Compilation target: device (default), web or server. A build setting, not a language construct; `oxi.toml` `[package] target` sets the default.
        #[arg(long, value_name = "TARGET", value_parser = ["device", "web", "server"])]
        target: Option<String>,
    },
    /// Sealed Wasm capsules (stage 8.Capsule): code compiled from C, C++, Rust, Zig or TinyGo, called from OxiScript.
    Capsule {
        #[command(subcommand)]
        cmd: CapsuleCmd,
    },
    /// Run `law` declarations as property tests (default: the current directory).
    Test {
        paths: Vec<PathBuf>,
        /// Deterministic PRNG seed (default: 20261204).
        #[arg(long, value_name = "N")]
        seed: Option<u64>,
        /// Number of passing cases per law (default: 100).
        #[arg(long, value_name = "N")]
        cases: Option<u32>,
        /// Instruction fuel limit per test case (default: 10000000).
        #[arg(long, value_name = "N")]
        fuel: Option<u64>,
        /// Optional compiled `.wasm` module size cap in MiB (off by default for `oxi test`; pass N > 0 to enforce a host limit). 0 is refused.
        #[arg(long, value_name = "MIB")]
        max_module_mib: Option<u32>,
        /// Machine-readable output (schema in SCHEMA.md).
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum CapsuleCmd {
    /// Generate the OxiScript binding and the host interface of every capsule declared in `oxi.toml` (`[capsules]`) from its WIT file.
    Bindgen {
        /// The project directory (default: the current directory).
        dir: Option<PathBuf>,
        /// Write nothing; exit 1 when a generated file is missing or out of date.
        #[arg(long)]
        check: bool,
    },
}

fn main() {
    let cli = Cli::parse();
    let _ = rust_bridge::OPERATOR_ALLOW_UNSAFE.set(cli.allow_unsafe_link.iter().map(|s| s.strip_prefix("rust:").unwrap_or(s).to_string()).collect());
    let code = match cli.cmd {
        Cmd::Check { paths, json, stdin, stdin_path, fix, fix_only, target, no_codegen_checks } => check::run(&check::Args { paths, json, stdin, stdin_path, fix, fix_only, target, no_codegen_checks }),
        Cmd::Fmt { paths, check, stdin } => fmtcmd::run(&fmtcmd::Args { paths, check, stdin }),
        Cmd::Explain { code } => explain::run(&code),
        Cmd::New { name, template } => newcmd::run(&name, &template),
        Cmd::Run { file, fuel, allow_unlimited, limits_mode, max_memory, max_module_mib, time_limit, wall_limit, target, frames, canvas_out, verbose, allow_fs, fs_max_file_mib, allow_proc, proc_timeout, proc_max_output_kib, proc_env, allow_net, allow_listen, sched, replay, choice_log } => runcmd::run(&runcmd::Args { file, fuel, output: None, build: false, target, allow_unlimited, limits_mode, max_memory, max_module_mib, time_limit, wall_limit, frames, canvas_out, verbose, allow_fs, fs_max_file_mib, io: runcmd::IoGrants { allow_proc, proc_timeout, proc_max_output_kib, proc_env, allow_net, allow_listen }, iso: runcmd::IsoFlags { sched, replay, choice_log } }),
        Cmd::Build { file, output, target } => runcmd::run(&runcmd::Args { file, fuel: None, output, build: true, target, allow_unlimited: false, limits_mode: "refuse".into(), max_memory: None, max_module_mib: None, time_limit: None, wall_limit: None, frames: 0, canvas_out: None, verbose: false, allow_fs: Vec::new(), fs_max_file_mib: 64, io: runcmd::IoGrants::default(), iso: runcmd::IsoFlags::default() }),
        Cmd::Capsule { cmd: CapsuleCmd::Bindgen { dir, check } } => capsulecmd::bindgen(dir.as_deref(), check),
        Cmd::Test { paths, seed, cases, fuel, max_module_mib, json } => testcmd::run(&testcmd::Args { paths, seed, cases, fuel, max_module_mib, json }),
    };
    std::process::exit(code);
}
