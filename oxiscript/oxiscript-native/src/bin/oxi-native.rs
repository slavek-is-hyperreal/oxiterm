#![allow(clippy::doc_markdown, clippy::case_sensitive_file_extension_comparisons)]
//! `oxi-native`: build and run OxiScript modules through w2c2.
//!
//! ```text
//! oxi-native build  FILE.(oxs|wasm) [--target native|micro] [-o OUT] [--fuel-mode on|off] [--opt 0|1|2|3|s|z] [--lto|--no-lto] [--split N] [--unchecked] [--timeout-ms N] [--max-pages N]
//! oxi-native run    FILE.(oxs|wasm) [--fuel-mode on|off] [--opt 0|1|2|3|s|z] [--lto|--no-lto] [--split N] [--unchecked] [--timeout-ms N] [--call NAME [i32:N ...]]... [--no-deinit] [--max-pages N] [--diff]
//! oxi-native emit-c FILE.(oxs|wasm) -o DIR [--fuel-mode on|off] [--split N]
//! ```
//! `build --target micro -o DIR` emits a complete ESP-IDF application directory (`CMakeLists.txt`,
//! `sdkconfig.defaults` for ESP32-S3 + octal PSRAM, `main/main.c`, `main/oxih_micro.c`, `w2c2` C).
//! `emit-c` writes the C sources (w2c2 output, glue, driver) and stops: for a target with its own C compiler.
//! It honours `--fuel-mode` like `build`: `off` (default) emits uninstrumented C (an instrumented `.wasm` is verified and
//! stripped first) with `oxi_fuel_enabled = 0`; `on` instruments a `.wasm` that carries no counters (since 0.0.76 `oxi build`
//! emits none), verifies the meter's counters and emits metered C with
//! `oxi_fuel_enabled = 1`, and the embedding firmware must then set the budget through `oxi_glue_budget_ptr` before each call
//! (the budget starts at 0, so a firmware that never sets it traps `out_of_fuel` at once: fail-closed). Before writing, the
//! files a previous `emit-c` left in DIR (`oxi.wasm`, `oxi.h`, `oxi.c`, `oxi_glue.c`, w2c2's `*.sNNNNNNNNNN.c`, `oxihost.*`) are removed, so a changed `--split` never
//! leaves stale sources for a build that globs `*.c`; a symlink among them is refused.
//! `run --diff` runs the module on wasmi too and exits 1 when the transcripts differ.

use oxiscript_native::{build_exe, build_micro, compare, micro_provided_interfaces, run_native, run_reference, Arg, BuildOptions, Call, MicroOptions, Script, Toolchain};
use std::path::PathBuf;

fn load(path: &str, instrument_fuel: bool) -> Result<Vec<u8>, String> {
    if path.ends_with(".oxs") {
        let src = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
        let ifaces = oxiscript_native_host::provided_interfaces();
        oxiscript_lower::compile_source(
            &src,
            &ifaces,
            &oxiscript_lower::Options {
                instrument_fuel,
                ..oxiscript_lower::Options::default()
            },
        )
        .map_err(|e| format!("{path}: compile failed:\n{e}"))
    } else {
        let wasm = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
        if instrument_fuel {
            // REL76-02: since 0.0.76 `oxi build` emits no meter, so a `.wasm` without any of the three
            // counters is instrumented here for `--fuel-mode on` (the meter holds for any valid module);
            // a module with partial or forged counters is left as it is and refused by `meter::verify`.
            let info = oxiscript_native::inspect::inspect(&wasm).map_err(|e| format!("{path}: {e}"))?;
            if !(info.exports_budget || info.exports_depth || info.exports_unlimited) {
                return oxiscript_wasm::meter::instrument(&wasm).map_err(|e| format!("{path}: fuel instrumentation failed: {e}"));
            }
        }
        Ok(wasm)
    }
}

fn fuel_arg(v: Option<&String>) -> Option<u64> {
    v.and_then(|v| v.parse::<u64>().ok()).filter(|n| (1..=i64::MAX as u64).contains(n))
}

fn parse_fuel_mode(v: &str) -> Result<bool, String> {
    match v {
        "on" => Ok(true),
        "off" => Ok(false),
        _ => Err(format!("--fuel-mode needs `on` or `off`, got `{v}`")),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BuildTarget {
    Native,
    Micro,
}

fn parse_target(v: &str) -> Result<BuildTarget, String> {
    match v {
        "native" => Ok(BuildTarget::Native),
        "micro" => Ok(BuildTarget::Micro),
        _ => Err(format!("--target needs `native` or `micro`, got `{v}`")),
    }
}

struct ParsedArgs {
    cmd: String,
    file: String,
    target: BuildTarget,
    opts: BuildOptions,
    opt_explicit: Option<String>,
    micro_timeout_ms: Option<u64>,
    script: Script,
    out: Option<String>,
    diff: bool,
}

fn parse_call(args: &[String], i: &mut usize) -> Result<Call, String> {
    *i += 1;
    let name = args.get(*i).cloned().ok_or("--call needs a name")?;
    let mut a = Vec::new();
    while *i + 1 < args.len() && !args[*i + 1].starts_with("--") && args[*i + 1] != "-o" {
        *i += 1;
        a.push(Arg::parse(&args[*i])?);
    }
    Ok(Call { name, args: a })
}

fn parse_script_opt(args: &[String], i: &mut usize, script: &mut Script, micro_timeout_ms: &mut Option<u64>) -> Result<bool, String> {
    match args[*i].as_str() {
        "--timeout-ms" => {
            *i += 1;
            let ms: u64 = args.get(*i).and_then(|v| v.parse().ok()).filter(|n| *n <= 2_000_000_000).ok_or("--timeout-ms needs 0..=2000000000")?;
            script.timeout_ms = ms;
            *micro_timeout_ms = Some(ms);
        }
        "--no-deinit" => script.deinit = false,
        "--report-fuel" => script.report_fuel = true,
        "--allow-unlimited" => script.allow_unlimited = true,
        "--unlimited-fuel" => script.unlimited_fuel = true,
        "--ignore-limits" => script.honour_limits = false,
        // BA-2b2-07: the same range as the C driver (1..=i64::MAX), checked before anything is built
        "--fuel" => {
            *i += 1;
            script.fuel = Some(fuel_arg(args.get(*i)).ok_or("--fuel needs a positive number up to 9223372036854775807")?);
        }
        "--max-fuel" => {
            *i += 1;
            script.max_fuel = Some(fuel_arg(args.get(*i)).ok_or("--max-fuel needs a positive number up to 9223372036854775807")?);
        }
        "--max-pages" => {
            *i += 1;
            script.max_pages = args.get(*i).and_then(|v| v.parse().ok()).ok_or("--max-pages needs a number")?;
        }
        "--max-module-mib" => {
            *i += 1;
            let mib: usize = args.get(*i).and_then(|v| v.parse().ok()).ok_or("--max-module-mib needs a positive integer")?;
            if mib == 0 {
                return Err("--max-module-mib must be > 0".into());
            }
            script.max_module_bytes = Some(mib.saturating_mul(1024 * 1024));
        }
        "--call" => script.calls.push(parse_call(args, i)?),
        _ => return Ok(false),
    }
    Ok(true)
}

fn parse_args(args: &[String]) -> Result<ParsedArgs, String> {
    let cmd = args.first().map(String::as_str).ok_or("usage: oxi-native build|run|emit-c FILE ...")?.to_string();
    let file = args.get(1).ok_or("missing FILE")?.clone();
    let mut target = BuildTarget::Native;
    let mut opts = BuildOptions::default();
    let mut opt_explicit = None;
    let mut fuel_mode_set = false;
    let mut micro_timeout_ms = None;
    let mut script = Script::default();
    let (mut out, mut diff) = (None, false);
    let mut i = 2;
    while i < args.len() {
        if let Some(val) = args[i].strip_prefix("--fuel-mode=") {
            opts.fuel = parse_fuel_mode(val)?;
            fuel_mode_set = true;
            i += 1;
            continue;
        }
        if let Some(val) = args[i].strip_prefix("--target=") {
            target = parse_target(val)?;
            i += 1;
            continue;
        }
        if parse_script_opt(args, &mut i, &mut script, &mut micro_timeout_ms)? {
            i += 1;
            continue;
        }
        match args[i].as_str() {
            "-o" => {
                i += 1;
                out = args.get(i).cloned();
            }
            "--target" => {
                i += 1;
                target = parse_target(args.get(i).ok_or("--target needs `native` or `micro`")?)?;
            }
            "--fuel-mode" => {
                i += 1;
                opts.fuel = parse_fuel_mode(args.get(i).ok_or("--fuel-mode needs `on` or `off`")?)?;
                fuel_mode_set = true;
            }
            "--opt" => {
                i += 1;
                let v = args.get(i).cloned().ok_or("--opt needs a value")?;
                opts.opt.clone_from(&v);
                opt_explicit = Some(v);
            }
            "--lto" => opts.lto = true,
            "--no-lto" => opts.lto = false,
            "--split" => {
                i += 1;
                opts.split = args.get(i).and_then(|v| v.parse().ok()).ok_or("--split needs a number")?;
            }
            "--unchecked" => opts.checks = false,
            "--virtual-clock" => script.virtual_clock = true,
            "--max-pump-turns" => {
                i += 1;
                let turns = args
                    .get(i)
                    .and_then(|v| v.parse::<usize>().ok())
                    .filter(|&n| i32::try_from(n).is_ok())
                    .ok_or("--max-pump-turns needs an integer 0..=2147483647")?;
                script.max_pump_turns = Some(turns);
            }
            "--diff" => diff = true,
            other => return Err(format!("unknown option `{other}`")),
        }
        i += 1;
    }
    if target == BuildTarget::Micro {
        if cmd != "build" {
            return Err("`--target micro` is supported only with `build`".into());
        }
        if fuel_mode_set && opts.fuel {
            return Err("`--target micro` builds without fuel (D-28); omit `--fuel-mode on`".into());
        }
    }
    if cmd == "run" && !opts.fuel && (script.fuel.is_some() || script.max_fuel.is_some() || script.report_fuel) {
        return Err("--fuel, --max-fuel and --report-fuel require `--fuel-mode on`".into());
    }
    if cmd == "run" {
        script.fuel_mode = Some(opts.fuel);
        // the command line opts in to the board simulators' OXI_NATIVE_RUNNER / OXI_NATIVE_TIMEOUT_SCALE (BA-2b2r2-05)
        script = script.with_board_env()?;
    }
    Ok(ParsedArgs { cmd, file, target, opts, opt_explicit, micro_timeout_ms, script, out, diff })
}

fn real_main() -> Result<i32, String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let ParsedArgs { cmd, file, target, opts, opt_explicit, micro_timeout_ms, script, out, diff } = parse_args(&args)?;
    if cmd == "build" && target == BuildTarget::Micro {
        let dir = PathBuf::from(out.ok_or("build --target micro needs -o DIR")?);
        let wasm = if file.ends_with(".oxs") {
            let src = std::fs::read_to_string(&file).map_err(|e| format!("{file}: {e}"))?;
            oxiscript_lower::compile_source(&src, &micro_provided_interfaces(), &oxiscript_lower::Options::default())
                .map_err(|e| format!("{file}: compile failed:\n{e}"))?
        } else {
            std::fs::read(&file).map_err(|e| format!("{file}: {e}"))?
        };
        let (w2c2, include, _commit) = Toolchain::discover_translator()?;
        let def = MicroOptions::default();
        let micro_opts = MicroOptions {
            opt: opt_explicit.unwrap_or(def.opt),
            checks: opts.checks,
            split: opts.split,
            timeout_ms: micro_timeout_ms.unwrap_or(def.timeout_ms),
            max_pages: script.max_pages,
            mem_internal: def.mem_internal,
            max_module_bytes: script.max_module_bytes,
        };
        let app = build_micro(&w2c2, &include, &wasm, &micro_opts, &dir)?;
        eprintln!("oxi-native: {} (target=micro, wasm={} bytes, initial_pages={})", dir.display(), app.wasm_bytes, app.initial_pages);
        println!("{}", dir.display());
        return Ok(0);
    }
    let wasm = load(&file, opts.fuel)?;
    let tc = Toolchain::discover()?;
    if cmd == "emit-c" {
        let dir = PathBuf::from(out.ok_or("emit-c needs -o DIR")?);
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        oxiscript_native::tool::emit_c(&tc, &wasm, &opts, &dir)?;
        println!("{}", dir.display());
        return Ok(0);
    }
    let exe = build_exe(&tc, &wasm, &opts)?;
    eprintln!("oxi-native: {} ({} bytes, fuel={}, {}{})", exe.path.display(), exe.bytes, if exe.fuel { "on" } else { "off" }, if exe.cached { "cached" } else { "built" }, if exe.cached { String::new() } else { format!(" in {:.1} s", exe.build_ms / 1e3) });
    match cmd.as_str() {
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
            // forwarding only while the child runs: a Ctrl-C during the build or the wasmi reference run keeps its default
            install_forwarding(on_signal as extern "C" fn(i32) as usize);
            let n = run_native(&exe.path, &script);
            install_forwarding(SIG_DFL);
            let n = n?;
            for l in &n.lines {
                println!("{l}");
            }
            if !n.stderr.is_empty() {
                eprint!("{}", n.stderr);
            }
            let got = GOT.load(std::sync::atomic::Ordering::SeqCst);
            if got > 0 {
                // the child was asked to stop: no reference run, report like a shell
                return Ok(n.shell_status().unwrap_or(128 + got));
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
            Ok(n.shell_status().unwrap_or(1))
        }
        other => Err(format!("unknown command `{other}`")),
    }
}

extern "C" {
    fn signal(sig: i32, handler: usize) -> usize;
}

const SIG_DFL: usize = 0;

extern "C" fn on_signal(sig: i32) {
    oxiscript_native::forward_signal(sig);
    GOT.store(sig, std::sync::atomic::Ordering::SeqCst);
}

/// The signal this process received while the child ran (0 = none).
static GOT: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

/// The child runs in its own process group (BA-2b2r2-06), so Ctrl-C and `kill` reach only this process: pass SIGINT and
/// SIGTERM on to the child's group, and report how it ended as usual (its transcript, `128 + signal`).
fn install_forwarding(handler: usize) {
    // SAFETY: `signal` with SIG_DFL or a handler that only stores atomics.
    unsafe {
        signal(2, handler);
        signal(15, handler);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuel_mode_defaults_off_and_accepts_on_off() {
        let p = parse_args(&["build".into(), "a.oxs".into()]).unwrap();
        assert!(!p.opts.fuel);

        let p_on = parse_args(&["run".into(), "a.oxs".into(), "--fuel-mode".into(), "on".into(), "--fuel".into(), "5000".into()]).unwrap();
        assert!(p_on.opts.fuel);
        assert_eq!(p_on.script.fuel_mode, Some(true));
        assert_eq!(p_on.script.fuel, Some(5000));

        let p_eq = parse_args(&["build".into(), "a.oxs".into(), "--fuel-mode=on".into()]).unwrap();
        assert!(p_eq.opts.fuel);

        let p_off = parse_args(&["run".into(), "a.oxs".into(), "--fuel-mode".into(), "off".into()]).unwrap();
        assert!(!p_off.opts.fuel);
        assert_eq!(p_off.script.fuel_mode, Some(false));

        assert!(parse_args(&["build".into(), "a.oxs".into(), "--fuel-mode".into(), "yes".into()]).is_err());
        assert!(parse_args(&["run".into(), "a.oxs".into(), "--fuel".into(), "5000".into()]).is_err());
        assert!(parse_args(&["run".into(), "a.oxs".into(), "--report-fuel".into()]).is_err());
        // BA-NP-07: `--max-pump-turns` range matches oxihost.c (0..=2147483647).
        assert_eq!(
            parse_args(&["run".into(), "a.oxs".into(), "--max-pump-turns".into(), "0".into()])
                .unwrap()
                .script
                .max_pump_turns,
            Some(0)
        );
        assert_eq!(
            parse_args(&["run".into(), "a.oxs".into(), "--max-pump-turns".into(), "2147483647".into()])
                .unwrap()
                .script
                .max_pump_turns,
            Some(2_147_483_647)
        );
        assert!(parse_args(&["run".into(), "a.oxs".into(), "--max-pump-turns".into(), "2147483648".into()]).is_err());

        let m = parse_args(&["build".into(), "a.oxs".into(), "--target".into(), "micro".into(), "-o".into(), "out".into(), "--timeout-ms".into(), "500".into()]).unwrap();
        assert_eq!(m.target, BuildTarget::Micro);
        assert_eq!(m.out.as_deref(), Some("out"));
        assert_eq!(m.micro_timeout_ms, Some(500));
        assert!(parse_args(&["run".into(), "a.oxs".into(), "--target".into(), "micro".into()]).is_err());
        assert!(parse_args(&["build".into(), "a.oxs".into(), "--target".into(), "micro".into(), "--fuel-mode".into(), "on".into()]).is_err());
    }
}
