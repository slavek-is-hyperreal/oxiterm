#![allow(clippy::doc_markdown, clippy::case_sensitive_file_extension_comparisons)]
//! `oxi-native`: build and run OxiScript modules through w2c2.
//!
//! ```text
//! oxi-native build FILE.(oxs|wasm) [-o EXE] [--opt 0|1|2|3|s|z] [--lto|--no-lto] [--split N] [--unchecked]
//! oxi-native run   FILE.(oxs|wasm) [--opt 0|1|2|3|s|z] [--lto|--no-lto] [--split N] [--unchecked] [--call NAME [i32:N ...]]... [--no-deinit] [--max-pages N] [--diff]
//! ```
//! `run --diff` runs the module on wasmi too and exits 1 when the transcripts differ.

use oxiscript_native::{build_exe, compare, run_native, run_reference, Arg, BuildOptions, Call, Script, Toolchain};
use std::path::PathBuf;

fn load(path: &str) -> Result<Vec<u8>, String> {
    if path.ends_with(".oxs") {
        let src = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
        let ifaces = oxiscript_native_host::provided_interfaces();
        oxiscript_lower::compile_source(&src, &ifaces, &oxiscript_lower::Options::default()).map_err(|e| format!("{path}: compile failed:\n{e}"))
    } else {
        std::fs::read(path).map_err(|e| format!("{path}: {e}"))
    }
}

fn fuel_arg(v: Option<&String>) -> Option<u64> {
    v.and_then(|v| v.parse::<u64>().ok()).filter(|n| (1..=i64::MAX as u64).contains(n))
}

fn real_main() -> Result<i32, String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = args.first().map(String::as_str).ok_or("usage: oxi-native build|run FILE ...")?;
    let file = args.get(1).ok_or("missing FILE")?;
    let wasm = load(file)?;
    let tc = Toolchain::discover()?;
    let mut opts = BuildOptions::default();
    let mut script = Script::default();
    let (mut out, mut diff) = (None, false);
    let mut i = 2;
    while i < args.len() {
        match args[i].as_str() {
            "-o" => {
                i += 1;
                out = args.get(i).cloned();
            }
            "--opt" => {
                i += 1;
                opts.opt = args.get(i).cloned().ok_or("--opt needs a value")?;
            }
            "--lto" => opts.lto = true,
            "--no-lto" => opts.lto = false,
            "--split" => {
                i += 1;
                opts.split = args.get(i).and_then(|v| v.parse().ok()).ok_or("--split needs a number")?;
            }
            "--unchecked" => opts.checks = false,
            "--no-deinit" => script.deinit = false,
            "--diff" => diff = true,
            "--report-fuel" => script.report_fuel = true,
            "--allow-unlimited" => script.allow_unlimited = true,
            "--unlimited-fuel" => script.unlimited_fuel = true,
            "--ignore-limits" => script.honour_limits = false,
            // BA-2b2-07: the same range as the C driver (1..=i64::MAX), checked before anything is built
            "--fuel" => {
                i += 1;
                script.fuel = Some(fuel_arg(args.get(i)).ok_or("--fuel needs a positive number up to 9223372036854775807")?);
            }
            "--max-fuel" => {
                i += 1;
                script.max_fuel = Some(fuel_arg(args.get(i)).ok_or("--max-fuel needs a positive number up to 9223372036854775807")?);
            }
            "--max-pages" => {
                i += 1;
                script.max_pages = args.get(i).and_then(|v| v.parse().ok()).ok_or("--max-pages needs a number")?;
            }
            "--call" => {
                i += 1;
                let name = args.get(i).cloned().ok_or("--call needs a name")?;
                let mut a = Vec::new();
                while i + 1 < args.len() && !args[i + 1].starts_with("--") && args[i + 1] != "-o" {
                    i += 1;
                    a.push(Arg::parse(&args[i])?);
                }
                script.calls.push(Call { name, args: a });
            }
            other => return Err(format!("unknown option `{other}`")),
        }
        i += 1;
    }
    let exe = build_exe(&tc, &wasm, &opts)?;
    eprintln!("oxi-native: {} ({} bytes, {}{})", exe.path.display(), exe.bytes, if exe.cached { "cached" } else { "built" }, if exe.cached { String::new() } else { format!(" in {:.1} s", exe.build_ms / 1e3) });
    match cmd {
        "build" => {
            if let Some(o) = out {
                std::fs::copy(&exe.path, PathBuf::from(&o)).map_err(|e| format!("{o}: {e}"))?;
                println!("{o}");
            } else {
                println!("{}", exe.path.display());
            }
            Ok(0)
        }
        "run" => {
            let n = run_native(&exe.path, &script)?;
            for l in &n.lines {
                println!("{l}");
            }
            if !n.stderr.is_empty() {
                eprint!("{}", n.stderr);
            }
            if diff {
                let r = run_reference(&wasm, &script)?;
                return match compare(&r, &n.lines) {
                    Ok(()) => {
                        eprintln!("oxi-native: wasmi and native transcripts are identical ({} lines)", r.len());
                        Ok(0)
                    }
                    Err(e) => {
                        eprintln!("oxi-native: DIFFERENT: {e}");
                        Ok(1)
                    }
                };
            }
            Ok(n.exit_code.unwrap_or(1))
        }
        other => Err(format!("unknown command `{other}`")),
    }
}

fn main() {
    match real_main() {
        Ok(0) => {}
        Ok(c) => std::process::exit(c),
        Err(e) => {
            eprintln!("oxi-native: {e}");
            std::process::exit(2);
        }
    }
}
