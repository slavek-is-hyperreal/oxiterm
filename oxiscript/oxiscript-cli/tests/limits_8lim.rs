#![allow(clippy::doc_markdown)]
//! Stage 8.Lim (D-44): resource requests in `oxi check` / `oxi run` / `oxi build`, plus the
//! adversarial cases (attribute vs manifest, malformed and oversized values, unicode, smuggling).
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("oxi-lim-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}
fn oxi(dir: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_oxi"));
    c.current_dir(dir);
    c
}
fn text(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}
fn code(o: &Output) -> i32 {
    o.status.code().unwrap_or(-1)
}
fn prog(attr: &str, body: &str) -> String {
    format!("import {{ Log }} from \"host:log\";\n\n{attr}\nexport function main(log: Log): void {{\n{body}\n}}\n")
}
const HELLO: &str = "  log.write(2, \"hello\");";
const SPIN: &str = "  let i: i64 = 0;\n  while (true) {\n    i = i +% 1;\n  }";
fn project(tag: &str, manifest_extra: &str, main: &str) -> PathBuf {
    let d = tmp(tag);
    std::fs::write(d.join("main.oxs"), main).unwrap();
    std::fs::write(d.join("oxi.toml"), format!("[package]\nname = \"p\"\nversion = \"0.1.0\"\nneeds = [\"host:log@1\"]\n{manifest_extra}")).unwrap();
    d
}
fn single(tag: &str, main: &str) -> PathBuf {
    let d = tmp(tag);
    std::fs::write(d.join("main.oxs"), main).unwrap();
    d
}

// ---- check: validation and the JSON report ------------------------------------------------

#[test]
fn check_reports_the_request_next_to_needs() {
    let d = single("rep", &prog("@limits(fuel: 50000000, memory: 64)", HELLO));
    let o = oxi(&d).args(["check", "--json", "main.oxs"]).output().unwrap();
    assert_eq!(code(&o), 0, "{}", text(&o));
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["limits"]["main.oxs"]["fuel"], 50_000_000);
    assert_eq!(v["limits"]["main.oxs"]["memory"], 64);
    assert_eq!(v["limits"]["main.oxs"]["source"], "attribute");
    let d = single("rep2", &prog("@limits(fuel: \"unlimited\")", HELLO));
    let v: serde_json::Value = serde_json::from_slice(&oxi(&d).args(["check", "--json", "main.oxs"]).output().unwrap().stdout).unwrap();
    assert_eq!(v["limits"]["main.oxs"]["fuel"], "unlimited");
    // from the manifest
    let d = project("rep3", "\n[limits]\nfuel = 2000000\npump_fuel = 3000000\n", &prog("", HELLO));
    let v: serde_json::Value = serde_json::from_slice(&oxi(&d).args(["check", "--json", "main.oxs"]).output().unwrap().stdout).unwrap();
    assert_eq!(v["limits"]["main.oxs"]["fuel"], 2_000_000);
    assert_eq!(v["limits"]["main.oxs"]["pump_fuel"], 3_000_000);
    assert_eq!(v["limits"]["main.oxs"]["source"], "oxi.toml");
    // no request: no field at all
    let d = single("rep4", &prog("", HELLO));
    let v: serde_json::Value = serde_json::from_slice(&oxi(&d).args(["check", "--json", "main.oxs"]).output().unwrap().stdout).unwrap();
    assert!(v.get("limits").is_none());
}

#[test]
fn check_human_output_mentions_the_request() {
    let d = single("human", &prog("@limits(fuel: 7)", HELLO));
    let o = oxi(&d).args(["check", "main.oxs"]).output().unwrap();
    assert_eq!(code(&o), 0);
    assert!(text(&o).contains("requests resources") && text(&o).contains("fuel 7"), "{}", text(&o));
}

#[test]
fn malformed_attribute_values_are_e0430_with_exit_1() {
    for attr in [
        "@limits(fuel: 0)",
        "@limits(fuel: 1125899906842625)",
        "@limits(fuel: 340282366920938463463374607431768211455)",
        "@limits(memory: 99999)",
        "@limits(memory: \"64\")",
        "@limits(fuel: \"unlimited\\u{202e}\")",
        "@limits(fuel: \"\u{ff55}nlimited\")",
        "@limits(fuel: \"UNLIMITED\")",
        "@limits(fuel: \"unlimited \")",
        "@limits(fuel: \"\")",
        "@limits(fuel: 5, memory: 2, memory: 3)",
        "@limits(time: 5)",
        "@limits(fuel: \"unlimited\", pump_fuel: 1)",
    ] {
        let d = single("bad", &prog(attr, HELLO));
        let o = oxi(&d).args(["check", "--json", "main.oxs"]).output().unwrap();
        assert_eq!(code(&o), 1, "{attr}: {}", text(&o));
        assert!(text(&o).contains("OXS-E0430"), "{attr}: {}", text(&o));
        let r = oxi(&d).args(["run", "main.oxs"]).output().unwrap();
        assert_eq!(code(&r), 1, "{attr}: run must not start: {}", text(&r));
    }
}

#[test]
fn negative_and_float_attribute_values_are_syntax_errors() {
    for attr in ["@limits(fuel: -1)", "@limits(fuel: 1.5)", "@limits(fuel: 1e9)"] {
        let d = single("neg", &prog(attr, HELLO));
        let o = oxi(&d).args(["check", "main.oxs"]).output().unwrap();
        assert_eq!(code(&o), 1, "{attr}: {}", text(&o));
    }
}

#[test]
fn attribute_and_manifest_together_are_e0431_everywhere() {
    let d = project("conf", "\n[limits]\nfuel = 2000000\n", &prog("@limits(fuel: 1000)", HELLO));
    let o = oxi(&d).args(["check", "--json", "main.oxs"]).output().unwrap();
    assert_eq!(code(&o), 1);
    assert!(text(&o).contains("OXS-E0431"), "{}", text(&o));
    // even when they are identical: one place per program
    let d = project("conf2", "\n[limits]\nfuel = 1000\n", &prog("@limits(fuel: 1000)", HELLO));
    assert_eq!(code(&oxi(&d).args(["check", "main.oxs"]).output().unwrap()), 1);
    assert_eq!(code(&oxi(&d).args(["run", "main.oxs"]).output().unwrap()), 1);
    assert_eq!(code(&oxi(&d).args(["build", "main.oxs"]).output().unwrap()), 1);
    assert!(!d.join("p.wasm").exists());
}

#[test]
fn bad_manifest_limits_are_a_fatal_configuration_error() {
    for extra in [
        "\n[limits]\nfuel = 0\n",
        "\n[limits]\nfuel = -5\n",
        "\n[limits]\nfuel = 9223372036854775807\n",
        "\n[limits]\nfuel = 1.5\n",
        "\n[limits]\nfuel = true\n",
        "\n[limits]\nfuel = [1]\n",
        "\n[limits]\nfuel = \"Unlimited\"\n",
        "\n[limits]\nmemory = \"unlimited\"\n",
        "\n[limits]\nmemory = 4096\n",
        "\n[limits]\npump_fuel = \"unlimited\"\n",
        "\n[limits]\nfuel = \"unlimited\"\npump_fuel = 5\n",
        "\n[limits]\nFuel = 5\n",
        "\n[limits]\nwall = 5\n",
        "\n[limits.nested]\nfuel = 5\n",
    ] {
        let d = project("badtoml", extra, &prog("", HELLO));
        for cmd in ["check", "run", "build"] {
            let o = oxi(&d).args([cmd, "main.oxs"]).output().unwrap();
            assert_eq!(code(&o), 2, "{cmd} {extra:?}: {}", text(&o));
            assert!(text(&o).contains("OXS-E0430"), "{cmd} {extra:?}: {}", text(&o));
        }
    }
    // `limits = 5` (not a table)
    let d = tmp("notable");
    std::fs::write(d.join("main.oxs"), prog("", HELLO)).unwrap();
    std::fs::write(d.join("oxi.toml"), "limits = 5\n[package]\nname = \"p\"\nversion = \"0.1.0\"\nneeds = [\"host:log@1\"]\n").unwrap();
    let o = oxi(&d).args(["check", "main.oxs"]).output().unwrap();
    assert_eq!(code(&o), 2, "{}", text(&o));
}

#[test]
fn a_wrong_case_limits_table_is_reported_not_silently_honoured() {
    let d = project("case", "\n[Limits]\nfuel = 5\n", &prog("", HELLO));
    let o = oxi(&d).args(["check", "--json", "main.oxs"]).output().unwrap();
    assert_eq!(code(&o), 0);
    assert!(text(&o).contains("unknown table `[Limits]`"), "{}", text(&o));
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert!(v.get("limits").is_none(), "an unknown table must not become a request");
}

// ---- smuggling ----------------------------------------------------------------------------

#[test]
fn a_request_cannot_come_from_an_imported_module_or_another_function() {
    let d = tmp("smuggle");
    std::fs::write(d.join("util.oxs"), "@limits(fuel: \"unlimited\")\nexport function main(): void {}\n").unwrap();
    std::fs::write(d.join("main.oxs"), "import { main as m } from \"./util\";\nimport { Log } from \"host:log\";\nexport function main(log: Log): void { m(); log.write(2, \"x\"); }\n").unwrap();
    let o = oxi(&d).args(["check", "--json", "main.oxs"]).output().unwrap();
    assert_eq!(code(&o), 1, "{}", text(&o));
    assert!(text(&o).contains("OXS-E0430") && text(&o).contains("util.oxs"), "{}", text(&o));
    // another function in the entry module
    let d = single("smuggle2", &format!("import {{ Log }} from \"host:log\";\n@limits(fuel: \"unlimited\")\nexport function helper(): void {{}}\nexport function main(log: Log): void {{\n{HELLO}\n}}\n"));
    let o = oxi(&d).args(["check", "main.oxs"]).output().unwrap();
    assert_eq!(code(&o), 1, "{}", text(&o));
    // a file that is not `main.oxs` but a library next to a project that has a request: no inheritance
    let d = project("smuggle3", "\n[limits]\nfuel = 100\n", &prog("", HELLO));
    std::fs::write(d.join("other.oxs"), prog("", "  log.write(2, \"o\");")).unwrap();
    let o = oxi(&d).args(["check", "--json", "other.oxs"]).output().unwrap();
    assert_eq!(code(&o), 0, "{}", text(&o));
}

#[test]
fn a_string_that_looks_like_an_attribute_is_not_a_request() {
    let d = single("strlit", &prog("", "  log.write(2, \"@limits(fuel: 99999999999)\");"));
    let o = oxi(&d).args(["check", "--json", "main.oxs"]).output().unwrap();
    assert_eq!(code(&o), 0);
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert!(v.get("limits").is_none());
    let o = oxi(&d).args(["run", "main.oxs"]).output().unwrap();
    assert_eq!(code(&o), 0, "{}", text(&o));
}

// ---- build: the request reaches the manifest ----------------------------------------------

#[test]
fn build_writes_the_request_into_the_manifest_and_nothing_without_one() {
    let d = single("build", &prog("@limits(fuel: 7000000, pump_fuel: 9000000, memory: 4)", HELLO));
    assert_eq!(code(&oxi(&d).args(["build", "main.oxs", "-o", "a.wasm"]).output().unwrap()), 0);
    let w = std::fs::read(d.join("a.wasm")).unwrap();
    assert!(w.windows(48).any(|x| x == b"limits fuel=7000000 pump_fuel=9000000 memory=4\n".as_slice() || x.starts_with(b"limits fuel=7000000 pump_fuel=9000000 memory=4")), "no limits line");
    let d = single("build2", &prog("", HELLO));
    assert_eq!(code(&oxi(&d).args(["build", "main.oxs", "-o", "a.wasm"]).output().unwrap()), 0);
    let w = std::fs::read(d.join("a.wasm")).unwrap();
    assert!(!w.windows(7).any(|x| x == b"limits "), "a program without a request must not carry a limits line");
    // from the manifest
    let d = project("build3", "\n[limits]\nfuel = 3000000\n", &prog("", HELLO));
    assert_eq!(code(&oxi(&d).args(["build", "-o", "b.wasm"]).output().unwrap()), 0);
    let w = std::fs::read(d.join("b.wasm")).unwrap();
    assert!(w.windows(18).any(|x| x == b"limits fuel=300000".as_slice()), "manifest request missing");
}

// ---- run: host policy ----------------------------------------------------------------------

#[test]
fn run_without_a_request_is_unchanged_and_fuel_is_never_unlimited_by_default() {
    let d = single("plain", &prog("", HELLO));
    let o = oxi(&d).args(["run", "main.oxs"]).output().unwrap();
    assert_eq!(code(&o), 0);
    assert_eq!(String::from_utf8_lossy(&o.stdout), "hello\n");
    assert_eq!(String::from_utf8_lossy(&o.stderr), "", "no notice, no warning");
    // a runaway loop stops on fuel (exit 4), quickly
    let d = single("plain2", &prog("", SPIN));
    let t = Instant::now();
    let o = oxi(&d).args(["run", "main.oxs"]).output().unwrap();
    assert_eq!(code(&o), 4, "{}", text(&o));
    assert!(text(&o).contains("OXS-E0420") || text(&o).contains("instruction budget"), "{}", text(&o));
    assert!(t.elapsed() < Duration::from_secs(30));
}

#[test]
fn run_refuses_an_unlimited_request_by_default() {
    let d = single("unl", &prog("@limits(fuel: \"unlimited\")", SPIN));
    let t = Instant::now();
    let o = oxi(&d).args(["run", "main.oxs"]).output().unwrap();
    assert_eq!(code(&o), 2, "{}", text(&o));
    assert!(text(&o).contains("OXS-E0432") && text(&o).contains("unlimited"), "{}", text(&o));
    assert!(t.elapsed() < Duration::from_secs(20), "the program must not have run");
    assert!(!text(&o).contains("hello"));
}

#[test]
fn run_refuses_a_request_above_the_maximum_naming_both_values() {
    let d = single("big", &prog("@limits(fuel: 99999999)", HELLO));
    let o = oxi(&d).args(["run", "main.oxs"]).output().unwrap();
    assert_eq!(code(&o), 2, "{}", text(&o));
    assert!(text(&o).contains("fuel 99999999") && text(&o).contains("at most 10000000"), "{}", text(&o));
    assert!(!text(&o).contains("hello"));
    // raising the maximum with --fuel grants it
    let o = oxi(&d).args(["run", "main.oxs", "--fuel", "100000000"]).output().unwrap();
    assert_eq!(code(&o), 0, "{}", text(&o));
    assert_eq!(String::from_utf8_lossy(&o.stdout), "hello\n");
    // memory above the default maximum, raised with --max-memory
    let d = single("bigmem", &prog("@limits(memory: 64)", HELLO));
    assert_eq!(code(&oxi(&d).args(["run", "main.oxs"]).output().unwrap()), 2);
    assert_eq!(code(&oxi(&d).args(["run", "main.oxs", "--max-memory", "64"]).output().unwrap()), 0);
    // a request below the maximum is granted without noise
    let d = single("small", &prog("@limits(fuel: 5000, memory: 1)", HELLO));
    let o = oxi(&d).args(["run", "main.oxs"]).output().unwrap();
    assert_eq!(code(&o), 0, "{}", text(&o));
    assert_eq!(String::from_utf8_lossy(&o.stderr), "");
}

#[test]
fn run_policy_modes() {
    let d = single("modes", &prog("@limits(fuel: 99999999)", HELLO));
    // refuse (default and explicit)
    assert_eq!(code(&oxi(&d).args(["run", "main.oxs", "--limits-mode", "refuse"]).output().unwrap()), 2);
    // grant-less: runs with the maximum and warns with the code
    let o = oxi(&d).args(["run", "main.oxs", "--limits-mode", "grant-less"]).output().unwrap();
    assert_eq!(code(&o), 0, "{}", text(&o));
    assert!(String::from_utf8_lossy(&o.stderr).contains("OXS-W0430"), "{}", text(&o));
    assert!(String::from_utf8_lossy(&o.stderr).contains("99999999"));
    // grant: runs with the maximum, no warning
    let o = oxi(&d).args(["run", "main.oxs", "--limits-mode", "grant"]).output().unwrap();
    assert_eq!(code(&o), 0, "{}", text(&o));
    assert_eq!(String::from_utf8_lossy(&o.stderr), "");
    // the clamped grant is still the maximum: a runaway request in grant mode stops on fuel
    let d = single("modes2", &prog("@limits(fuel: 99999999999)", SPIN));
    let t = Instant::now();
    let o = oxi(&d).args(["run", "main.oxs", "--limits-mode", "grant"]).output().unwrap();
    assert_eq!(code(&o), 4, "{}", text(&o));
    assert!(t.elapsed() < Duration::from_secs(30));
    // unknown mode
    assert_eq!(code(&oxi(&d).args(["run", "main.oxs", "--limits-mode", "yolo"]).output().unwrap()), 2);
}

#[test]
fn unlimited_needs_the_flag_and_the_timer_still_stops_a_runaway() {
    let d = single("allow", &prog("@limits(fuel: \"unlimited\")", &format!("  log.write(2, \"go\");\n{SPIN}")));
    let t = Instant::now();
    let o = oxi(&d).args(["run", "main.oxs", "--allow-unlimited", "--time-limit", "1"]).output().unwrap();
    let el = t.elapsed();
    assert_eq!(code(&o), 4, "{}", text(&o));
    let all = text(&o);
    assert!(all.contains("UNLIMITED"), "start-up notice missing: {all}");
    assert!(all.contains("wall-clock limit exceeded"), "{all}");
    assert!(el >= Duration::from_millis(900) && el < Duration::from_secs(20), "{el:?}");
    assert!(String::from_utf8_lossy(&o.stdout).contains("go"), "log lines before the stop are printed");
}

#[test]
fn fuel_unlimited_flag_switches_it_off_with_a_notice_and_keeps_the_timer() {
    let d = single("flag", &prog("", SPIN));
    let t = Instant::now();
    let o = oxi(&d).args(["run", "main.oxs", "--fuel", "unlimited", "--time-limit", "1"]).output().unwrap();
    assert_eq!(code(&o), 4, "{}", text(&o));
    assert!(text(&o).contains("UNLIMITED") && text(&o).contains("wall-clock"), "{}", text(&o));
    assert!(t.elapsed() < Duration::from_secs(20));
    // a finite program that needs more than the default budget completes
    let body = "  let i: i64 = 0;\n  while (i < 300000) {\n    i = i + 1;\n  }\n  log.write(2, \"done\");";
    let d = single("flag2", &prog("", body));
    assert_eq!(code(&oxi(&d).args(["run", "main.oxs", "--fuel", "100000"]).output().unwrap()), 4, "needs more than 100k instructions");
    let o = oxi(&d).args(["run", "main.oxs", "--fuel", "unlimited"]).output().unwrap();
    assert_eq!(code(&o), 0, "{}", text(&o));
    assert_eq!(String::from_utf8_lossy(&o.stdout), "done\n");
}

#[test]
fn allow_unlimited_alone_changes_nothing_for_a_program_without_a_request() {
    let d = single("allow2", &prog("", SPIN));
    let o = oxi(&d).args(["run", "main.oxs", "--allow-unlimited"]).output().unwrap();
    assert_eq!(code(&o), 4, "{}", text(&o));
    assert!(!text(&o).contains("UNLIMITED"), "{}", text(&o));
    assert!(text(&o).contains("OXS-E0420") || text(&o).contains("instruction budget"));
}

#[test]
fn malformed_fuel_flags_are_usage_errors() {
    let d = single("flags", &prog("", HELLO));
    for v in ["abc", "1.5", "unlimit", "Unlimited", "-1", "99999999999999999999999", ""] {
        let o = oxi(&d).args(["run", "main.oxs", "--fuel", v]).output().unwrap();
        assert_eq!(code(&o), 2, "--fuel {v:?}: {}", text(&o));
    }
}

#[test]
fn manifest_request_is_enforced_by_run() {
    let d = project("mrun", "\n[limits]\nfuel = 99999999\n", &prog("", HELLO));
    let o = oxi(&d).args(["run", "main.oxs"]).output().unwrap();
    assert_eq!(code(&o), 2, "{}", text(&o));
    assert!(text(&o).contains("OXS-E0432"));
    let o = oxi(&d).args(["run", "main.oxs", "--fuel", "99999999"]).output().unwrap();
    assert_eq!(code(&o), 0, "{}", text(&o));
    let d = project("mrun2", "\n[limits]\nfuel = \"unlimited\"\n", &prog("", HELLO));
    assert_eq!(code(&oxi(&d).args(["run", "main.oxs"]).output().unwrap()), 2);
    assert_eq!(code(&oxi(&d).args(["run", "main.oxs", "--allow-unlimited"]).output().unwrap()), 0);
}

#[test]
fn explain_knows_the_new_codes() {
    let d = tmp("explain");
    for c in ["OXS-E0430", "OXS-E0431", "OXS-E0432", "OXS-W0430", "OXS-W0431"] {
        let o = oxi(&d).args(["explain", c]).output().unwrap();
        assert_eq!(code(&o), 0, "{c}");
        assert!(text(&o).contains(c) && text(&o).contains("How to fix"), "{}", text(&o));
    }
}


#[test]
fn max_memory_is_the_operator_maximum_in_both_directions() {
    let d = single("maxmem", &prog("@limits(memory: 8)", HELLO));
    assert_eq!(code(&oxi(&d).args(["run", "main.oxs"]).output().unwrap()), 0, "8 MiB is under the default 16");
    let o = oxi(&d).args(["run", "main.oxs", "--max-memory", "1"]).output().unwrap();
    assert_eq!(code(&o), 2, "{}", text(&o));
    assert!(text(&o).contains("OXS-E0432") && text(&o).contains("at most 1 MiB"), "{}", text(&o));
    let o = oxi(&d).args(["run", "main.oxs", "--max-memory", "0"]).output().unwrap();
    assert_eq!(code(&o), 2, "{}", text(&o));
}

#[test]
fn strict_decimal_attribute_values() {
    for v in ["0x10", "0b101", "1_000", "050"] {
        let d = single("dec", &prog(&format!("@limits(fuel: {v})"), HELLO));
        let o = oxi(&d).args(["check", "main.oxs"]).output().unwrap();
        assert_eq!(code(&o), 1, "{v}: {}", text(&o));
        assert!(text(&o).contains("OXS-E0430") && text(&o).contains("decimal"), "{v}: {}", text(&o));
    }
}

#[test]
fn a_huge_finite_fuel_is_treated_as_unlimited_with_a_notice_and_the_timer() {
    let d = single("huge", &prog("", SPIN));
    let t = Instant::now();
    let o = oxi(&d).args(["run", "main.oxs", "--fuel", "18446744073709551615", "--time-limit", "1"]).output().unwrap();
    assert_eq!(code(&o), 4, "{}", text(&o));
    assert!(text(&o).contains("UNLIMITED") && text(&o).contains("wall-clock limit exceeded"), "{}", text(&o));
    assert!(t.elapsed() < Duration::from_secs(20));
}

// ---- D-61: optional host module size limit & programmer module_mib budget ----

#[test]
fn module_budget_validation_and_json_report() {
    // @limits(module: N) and [limits] module_mib = N appear in `check --json` as `module_mib`.
    let d = single("modrep1", &prog("@limits(module: 2)", HELLO));
    let o = oxi(&d).args(["check", "--json", "main.oxs"]).output().unwrap();
    assert_eq!(code(&o), 0, "{}", text(&o));
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["limits"]["main.oxs"]["module_mib"], 2);

    let d = project("modrep2", "\n[limits]\nmodule_mib = 3\n", &prog("", HELLO));
    let o = oxi(&d).args(["check", "--json", "main.oxs"]).output().unwrap();
    assert_eq!(code(&o), 0, "{}", text(&o));
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["limits"]["main.oxs"]["module_mib"], 3);

    // Malformed attribute values -> OXS-E0430, exit 1.
    for attr in [
        "@limits(module: 0)",
        "@limits(module: 4096)",
        "@limits(module: \"1\")",
        "@limits(module: 1, module: 2)",
        "@limits(module_mib: 1)",
    ] {
        let d = single("modbad", &prog(attr, HELLO));
        let o = oxi(&d).args(["check", "main.oxs"]).output().unwrap();
        assert_eq!(code(&o), 1, "{attr}: {}", text(&o));
        assert!(text(&o).contains("OXS-E0430"), "{attr}: {}", text(&o));
    }

    // Malformed manifest values -> OXS-E0430, exit 2.
    for extra in [
        "\n[limits]\nmodule_mib = 0\n",
        "\n[limits]\nmodule_mib = 4096\n",
        "\n[limits]\nmodule_mib = \"1\"\n",
        "\n[limits]\nmodule = 1\n",
    ] {
        let d = project("modbadtoml", extra, &prog("", HELLO));
        let o = oxi(&d).args(["check", "main.oxs"]).output().unwrap();
        assert_eq!(code(&o), 2, "{extra:?}: {}", text(&o));
        assert!(text(&o).contains("OXS-E0430"), "{extra:?}: {}", text(&o));
    }

    // Attribute and manifest together -> OXS-E0431, exit 1.
    let d = project("modboth", "\n[limits]\nmodule_mib = 2\n", &prog("@limits(module: 2)", HELLO));
    let o = oxi(&d).args(["check", "main.oxs"]).output().unwrap();
    assert_eq!(code(&o), 1, "{}", text(&o));
    assert!(text(&o).contains("OXS-E0431"), "{}", text(&o));
}

#[test]
fn build_warns_with_w0432_when_module_budget_exceeded_without_blocking() {
    let big = "a".repeat(1_200_000);
    let body = format!("  const s: string = \"{big}\";\n  log.write(2, s.byteLength.toString());");

    // Over 1 MiB budget via @limits(module: 1): `oxi build` warns OXS-W0432 and still succeeds (exit 0).
    let d = single("w0432attr", &prog("@limits(module: 1)", &body));
    let o = oxi(&d).args(["build", "main.oxs"]).output().unwrap();
    assert_eq!(code(&o), 0, "{}", text(&o));
    let t = text(&o);
    assert!(t.contains("OXS-W0432") && t.contains("bytes") && t.contains("MiB") && t.contains("exceeding the 1 MiB budget"), "{t}");
    assert!(d.join("main.wasm").exists());

    // Over 1 MiB budget via oxi.toml [limits] module_mib = 1: `oxi build` warns OXS-W0432 and writes p.wasm.
    let d2 = project("w0432toml", "\n[limits]\nmodule_mib = 1\n", &prog("", &body));
    let o2 = oxi(&d2).args(["build", "main.oxs"]).output().unwrap();
    assert_eq!(code(&o2), 0, "{}", text(&o2));
    assert!(text(&o2).contains("OXS-W0432"), "{}", text(&o2));
    assert!(d2.join("p.wasm").exists());

    // Under budget (module_mib = 4): no OXS-W0432 warning.
    let d3 = project("w0432ok", "\n[limits]\nmodule_mib = 4\n", &prog("", &body));
    let o3 = oxi(&d3).args(["build", "main.oxs"]).output().unwrap();
    assert_eq!(code(&o3), 0, "{}", text(&o3));
    assert!(!text(&o3).contains("OXS-W0432"), "{}", text(&o3));

    // `explain OXS-W0432` succeeds.
    let e = oxi(&d).args(["explain", "OXS-W0432"]).output().unwrap();
    assert_eq!(code(&e), 0, "{}", text(&e));
    assert!(text(&e).contains("OXS-W0432") && text(&e).contains("How to fix"), "{}", text(&e));
}

#[test]
fn oxi_run_accepts_over_8mib_module_by_default_and_enforces_max_module_mib_flag() {
    let d = tmp("run8mib");
    let chunk1 = "x".repeat(4_500_000);
    let chunk2 = "y".repeat(4_500_000);
    std::fs::write(d.join("m1.oxs"), format!("export function a(): string {{ return \"{chunk1}\"; }}\n")).unwrap();
    std::fs::write(d.join("m2.oxs"), format!("export function b(): string {{ return \"{chunk2}\"; }}\n")).unwrap();
    std::fs::write(
        d.join("main.oxs"),
        "import { Log } from \"host:log\";\nimport { a } from \"./m1\";\nimport { b } from \"./m2\";\nexport function main(log: Log): void {\n  log.write(2, `${a().byteLength + b().byteLength}`);\n}\n",
    )
    .unwrap();

    // Build first to verify the compiled module is strictly > 8 MiB.
    let b = oxi(&d).args(["build", "main.oxs", "-o", "big.wasm"]).output().unwrap();
    assert_eq!(code(&b), 0, "{}", text(&b));
    let bytes = std::fs::metadata(d.join("big.wasm")).unwrap().len();
    assert!(bytes > 8 * 1024 * 1024, "expected > 8 MiB module, got {bytes} bytes");

    // Default `oxi run`: no ceiling, succeeds and runs the > 8 MiB module.
    let r = oxi(&d).args(["run", "main.oxs"]).output().unwrap();
    assert_eq!(code(&r), 0, "{}", text(&r));
    assert!(text(&r).contains("9000000"), "{}", text(&r));

    // Opt-in `--max-module-mib 8`: rejects with OXS-E0409 naming `oxi run` and `--max-module-mib`.
    let r_cap = oxi(&d).args(["run", "main.oxs", "--max-module-mib", "8"]).output().unwrap();
    assert_eq!(code(&r_cap), 2, "{}", text(&r_cap));
    let rt = text(&r_cap);
    assert!(rt.contains("OXS-E0409") && rt.contains("oxi run") && rt.contains("--max-module-mib"), "{rt}");

    // `--max-module-mib 0` is a usage error (exit 2).
    let r_zero = oxi(&d).args(["run", "main.oxs", "--max-module-mib", "0"]).output().unwrap();
    assert_eq!(code(&r_zero), 2, "{}", text(&r_zero));
}
