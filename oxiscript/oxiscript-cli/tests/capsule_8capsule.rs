//! Stage 8.Capsule, slice 1: the end-to-end example (a C module compiled to wasm32), the conscious opt-in
//! rule, the manifest checks and `oxi capsule bindgen`.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU32, Ordering};

fn example() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/capsule-c")
}

fn oxi(args: &[&str], dir: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_oxi")).args(args).current_dir(dir).env("NO_COLOR", "1").output().unwrap()
}

fn text(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

/// A copy of the example in a fresh directory, so a test can change it.
fn copy_example(tag: &str) -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let d = std::env::temp_dir().join(format!("oxi-capsule-{}-{}-{tag}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    std::fs::create_dir_all(d.join("capsules")).unwrap();
    std::fs::create_dir_all(d.join("idl")).unwrap();
    let src = example();
    for f in ["oxi.toml", "main.oxs", "capsules/calc.wasm", "capsules/calc.wit", "capsules/calc.oxs", "idl/capsule_calc.idl"] {
        std::fs::copy(src.join(f), d.join(f)).unwrap();
    }
    d
}

#[test]
fn the_c_capsule_is_called_crashes_and_the_program_survives() {
    let o = oxi(&["run", "main.oxs"], &example());
    let t = text(&o);
    assert_eq!(o.status.code(), Some(0), "{t}");
    let out = String::from_utf8_lossy(&o.stdout);
    for line in [
        "add = 42",
        "Hello, OxiScript!",
        "checksum = 1456420779",
        "capsule running: false",
        "capsule restarted",
        "counter after restart = 1",
        "the program is still running",
    ] {
        assert!(out.lines().any(|l| l == line), "missing `{line}` in:\n{out}\n{t}");
    }
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("warn: capsule failed (trap:"), "{err}");
    assert!(err.contains("warn: refused: not running"), "{err}");
    assert!(err.contains("warn: capsule failed (out of fuel:"), "{err}");
}

#[test]
fn generated_files_are_current() {
    let o = oxi(&["capsule", "bindgen", "--check"], &example());
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
}

#[test]
fn bindgen_regenerates_and_refuses_a_bad_wit_file() {
    let d = copy_example("gen");
    std::fs::remove_file(d.join("capsules/calc.oxs")).unwrap();
    assert_eq!(oxi(&["capsule", "bindgen", "--check"], &d).status.code(), Some(1));
    let o = oxi(&["capsule", "bindgen"], &d);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    assert_eq!(std::fs::read_to_string(d.join("capsules/calc.oxs")).unwrap(), std::fs::read_to_string(example().join("capsules/calc.oxs")).unwrap());
    std::fs::write(d.join("capsules/calc.wit"), "interface calc { f: func(c: char); }").unwrap();
    let o = oxi(&["capsule", "bindgen"], &d);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    assert!(text(&o).contains("char"), "{}", text(&o));
}

#[test]
fn a_capsule_must_be_declared_e0440() {
    let d = copy_example("undeclared");
    let toml = std::fs::read_to_string(d.join("oxi.toml")).unwrap();
    let cut = toml.split("[capsules]").next().unwrap();
    std::fs::write(d.join("oxi.toml"), cut).unwrap();
    let o = oxi(&["run", "main.oxs"], &d);
    assert_ne!(o.status.code(), Some(0), "{}", text(&o));
    assert!(text(&o).contains("OXS-E0440") && text(&o).contains("conscious opt-in"), "{}", text(&o));
    let o = oxi(&["check", "main.oxs"], &d);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    assert!(text(&o).contains("OXS-E0440"), "{}", text(&o));
}

#[test]
fn a_bad_capsules_table_is_e0441() {
    for (entry, needle) in [
        ("calc = { wasm = \"../outside.wasm\", wit = \"./capsules/calc.wit\" }", "relative path"),
        ("calc = { wasm = \"/etc/passwd\", wit = \"./capsules/calc.wit\" }", "relative path"),
        ("calc = { wasm = \"./capsules/calc.wasm\" }", "needs `wit`"),
        ("calc = { wasm = \"./capsules/calc.wasm\", wit = \"./capsules/calc.wit\", fuel = 5 }", "unknown key"),
        ("calc = { wasm = \"./capsules/calc.wasm\", wit = \"./capsules/calc.wit\", limits = { fuel = 0 } }", "positive"),
        ("calc = { wasm = \"./capsules/calc.wasm\", wit = \"./capsules/calc.wit\", needs = [\"fs\"] }", "not available"),
        ("Calc = { wasm = \"./capsules/calc.wasm\", wit = \"./capsules/calc.wit\" }", "lower-case"),
    ] {
        let d = copy_example("bad");
        let toml = std::fs::read_to_string(d.join("oxi.toml")).unwrap();
        let head = toml.split("[capsules]").next().unwrap();
        std::fs::write(d.join("oxi.toml"), format!("{head}[capsules]\n{entry}\n")).unwrap();
        let o = oxi(&["run", "main.oxs"], &d);
        assert_eq!(o.status.code(), Some(2), "{entry}: {}", text(&o));
        assert!(text(&o).contains("OXS-E0441") && text(&o).contains(needle), "{entry}: {}", text(&o));
    }
}

#[test]
fn a_module_that_is_not_a_capsule_is_e0442_and_a_symlink_out_is_refused() {
    let d = copy_example("badwasm");
    std::fs::write(d.join("capsules/calc.wasm"), b"\0asm\x01\0\0\0garbage").unwrap();
    let o = oxi(&["run", "main.oxs"], &d);
    assert_eq!(o.status.code(), Some(2), "{}", text(&o));
    assert!(text(&o).contains("OXS-E0442"), "{}", text(&o));
    #[cfg(unix)]
    {
        let d = copy_example("link");
        std::fs::remove_file(d.join("capsules/calc.wasm")).unwrap();
        std::os::unix::fs::symlink(example().join("capsules/calc.wasm"), d.join("capsules/calc.wasm")).unwrap();
        let o = oxi(&["run", "main.oxs"], &d);
        assert_eq!(o.status.code(), Some(2), "{}", text(&o));
        assert!(text(&o).contains("outside the project"), "{}", text(&o));
    }
}

#[test]
fn the_new_codes_are_explained() {
    for c in ["OXS-E0440", "OXS-E0441", "OXS-E0442"] {
        let o = oxi(&["explain", c], &example());
        assert_eq!(o.status.code(), Some(0));
        assert!(text(&o).contains(c));
    }
}

#[test]
fn a_capsule_with_default_limits_can_exhaust_its_fuel_without_taking_the_program_down() {
    // No `limits`: the capsule's default fuel equals the program's default budget, so charging it to the program would end the program.
    let d = copy_example("defaults");
    let toml = std::fs::read_to_string(d.join("oxi.toml")).unwrap();
    let head = toml.split("[capsules]").next().unwrap();
    std::fs::write(d.join("oxi.toml"), format!("{head}[capsules]\ncalc = {{ wasm = \"./capsules/calc.wasm\", wit = \"./capsules/calc.wit\" }}\n")).unwrap();
    let o = oxi(&["run", "main.oxs"], &d);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    assert!(String::from_utf8_lossy(&o.stdout).lines().any(|l| l == "the program is still running"), "{}", text(&o));
    assert!(text(&o).contains("out of fuel: used all 10000000 units"), "{}", text(&o));
}
