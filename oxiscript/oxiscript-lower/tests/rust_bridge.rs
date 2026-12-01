#![allow(clippy::pedantic, clippy::nursery)]
//! 8.N slice 1: `import ... from "rust:<crate>"` end to end (check, lower, link with the bridge blob, run on wasmi).
mod common;
use common::{compile, Prog};

const HDR: &str = "import { Log } from \"host:log\";\n";

/// Like `run_log` without the Stub parity run: the bridge needs the linked runtime.
fn run_log(src: &str, want: &[&str]) {
    // a regex compile is tens of millions of guest instructions: more fuel than the default per call
    let limits = oxiscript_runtime::Limits { fuel_per_call: 4_000_000_000, ..Default::default() };
    let mut p = Prog::from_wasm_limits(compile(src), limits);
    let want_vec: Vec<String> = want.iter().map(|s| (*s).to_string()).collect();
    assert_eq!(p.log(), want_vec, "log of:\n{src}");
    p.finish();
}

fn prog(imports: &str, body: &str) -> String {
    format!("{HDR}{imports}\n{body}")
}

#[test]
fn regex_is_match_find_replace() {
    run_log(
        &prog(
            "import { isMatch, find, replaceAll } from \"rust:regex\";",
            r#"
export function main(log: Log): void {
  const a = isMatch("^[0-9]+$", "12345");
  switch (a.kind) {
    case "ok": log.write(2, `${a.value}`);
    case "err": log.write(2, a.error);
  }
  const b = find("[a-z]+", "12 abc 34");
  switch (b.kind) {
    case "ok": log.write(2, b.value ?? "none");
    case "err": log.write(2, b.error);
  }
  const c = find("x", "abc");
  switch (c.kind) {
    case "ok": log.write(2, c.value ?? "none");
    case "err": log.write(2, c.error);
  }
  const d = replaceAll("(\\w+)@(\\w+)", "a@b c@d", "$2:$1");
  switch (d.kind) {
    case "ok": log.write(2, d.value);
    case "err": log.write(2, d.error);
  }
}
"#,
        ),
        &["true", "abc", "none", "b:a d:c"],
    );
}

#[test]
fn regex_error_is_an_err_not_a_trap() {
    run_log(
        &prog(
            "import { isMatch } from \"rust:regex\";",
            r#"
export function main(log: Log): void {
  const a = isMatch("(", "x");
  switch (a.kind) {
    case "ok": log.write(2, "ok");
    case "err": log.write(2, a.error.startsWith("invalid regex") ? "err" : a.error);
  }
}
"#,
        ),
        &["err"],
    );
}

#[test]
fn miniz_round_trip_and_limit() {
    run_log(
        &prog(
            "import { zlibCompress, zlibDecompress, deflate, inflate } from \"rust:miniz\";",
            r#"
export function main(log: Log): void {
  const data: u8[] = [];
  let i: i32 = 0;
  while (i < 3000) {
    data.push((i % 7) as u8);
    i++;
  }
  const z = zlibCompress(data, 6);
  log.write(2, `${z.length < data.length}`);
  const back = zlibDecompress(z, 100000);
  switch (back.kind) {
    case "ok": log.write(2, `${back.value.length} ${back.value[2999]}`);
    case "err": log.write(2, back.error);
  }
  const small = zlibDecompress(z, 10);
  switch (small.kind) {
    case "ok": log.write(2, "unexpected");
    case "err": log.write(2, "limit");
  }
  const raw = inflate(deflate(data, 1), 100000);
  switch (raw.kind) {
    case "ok": log.write(2, `${raw.value.length}`);
    case "err": log.write(2, raw.error);
  }
}
"#,
        ),
        &["true", "3000 3", "limit", "3000"],
    );
}

#[test]
fn json_pretty_get_validate() {
    run_log(
        &prog(
            "import { pretty, get, validate } from \"rust:json\";",
            r#"
export function main(log: Log): void {
  const p = pretty("{\"b\":1,\"a\":[]}");
  switch (p.kind) {
    case "ok": log.write(2, p.value);
    case "err": log.write(2, p.error);
  }
  const g = get("{\"a\":[10,{\"k\":\"v\"}]}", "/a/1/k");
  switch (g.kind) {
    case "ok": log.write(2, g.value ?? "none");
    case "err": log.write(2, g.error);
  }
  const h = get("{}", "/zz");
  switch (h.kind) {
    case "ok": log.write(2, h.value ?? "none");
    case "err": log.write(2, h.error);
  }
  log.write(2, validate("[1,2]") ?? "valid");
  log.write(2, (validate("{") ?? "valid") === "valid" ? "bad" : "invalid");
}
"#,
        ),
        &["{\\x0a  \"a\": [],\\x0a  \"b\": 1\\x0a}", "\"v\"", "none", "valid", "invalid"],
    );
}

#[test]
fn programs_without_rust_imports_do_not_link_the_bridge() {
    // same module as before: no `oxb_` import, so the plain runtime is used (size well under the ~1 MB blob)
    let w = compile(&prog("", "export function main(log: Log): void { log.write(2, \"hi\"); }"));
    assert!(w.len() < 200_000, "plain runtime expected, got {} bytes", w.len());
}
