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

mod check;
mod examples;
mod explain;
mod fmtcmd;
mod hints;
mod needs;
mod newcmd;
mod project;
mod report;
mod runcmd;

use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "oxi", version, long_version = concat!(env!("CARGO_PKG_VERSION"), "\nOxiScript 0.0.x: nothing is guaranteed before 1.0.0 (docs/oxiscript/VERSIONING.md)"), about = "The OxiScript toolchain: check, fmt, explain, new, run, build")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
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
        /// blink | touch-button | sensor-dashboard | oxiui-page
        #[arg(long, default_value = "blink")]
        template: String,
    },
    /// Compile and run a program (default entry: main.oxs). `host:log` prints to stdout (warn and error to stderr).
    Run {
        file: Option<PathBuf>,
        /// Instruction budget for the whole run (default 10000000; 0 means the default, as in the browser); running out ends the program with exit 4.
        #[arg(long, value_name = "N")]
        fuel: Option<u64>,
        /// Compilation target: device (default), web or server. A build setting, not a language construct; `oxi.toml` `[package] target` sets the default.
        #[arg(long, value_name = "TARGET", value_parser = ["device", "web", "server"])]
        target: Option<String>,
        /// After `main`, deliver this many frame callbacks (`host:canvas@1` `on_frame`), at most 100000.
        #[arg(long, value_name = "N", default_value_t = 0)]
        frames: u32,
        /// Write the canvas (`host:canvas@1`, 320 x 200) as a PNG after the run; prints its size and pixel hash on stderr.
        #[arg(long, value_name = "FILE")]
        canvas_out: Option<PathBuf>,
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
}

fn main() {
    let cli = Cli::parse();
    let code = match cli.cmd {
        Cmd::Check { paths, json, stdin, stdin_path, fix, fix_only, target } => check::run(&check::Args { paths, json, stdin, stdin_path, fix, fix_only, target }),
        Cmd::Fmt { paths, check, stdin } => fmtcmd::run(&fmtcmd::Args { paths, check, stdin }),
        Cmd::Explain { code } => explain::run(&code),
        Cmd::New { name, template } => newcmd::run(&name, &template),
        Cmd::Run { file, fuel, target, frames, canvas_out } => runcmd::run(&runcmd::Args { file, fuel, output: None, build: false, target, frames, canvas_out }),
        Cmd::Build { file, output, target } => runcmd::run(&runcmd::Args { file, fuel: None, output, build: true, target, frames: 0, canvas_out: None }),
    };
    std::process::exit(code);
}
