//! BAD ACTOR round for stage 8.Std2 wave 1 (`std/csv`, `std/encoding`, `std/random`).
//!
//! The expectations here do not come from the in-tree references of the wave (they
//! follow the OxiScript code step by step): they come from the RFCs, from published
//! test vectors, from Rust's own `str`/`String::from_utf16*`/`u128`, and from
//! straight ports of the reference C code. Findings and fixes are listed in
//! `docs/stages/8.Std2/bad-actor-wave1.md`.
#![allow(clippy::pedantic)]

mod common;
#[path = "../../../testsupport/fuzz_seed.rs"]
mod fuzz_seed;

use common::{interfaces, test_runtime, test_target, Prog};
use oxiscript_check::MapLoader;
use oxiscript_lower::{compile_program, Options};
use oxiscript_runtime::{Limits, Value};

// -----------------------------------------------------------------------------
// Small helpers
// -----------------------------------------------------------------------------

struct TRng(u64);

impl TRng {
    fn next(&mut self) -> u64 {
        // SplitMix64 as a test-input generator only.
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

fn int(v: &[Value]) -> i64 {
    match v {
        [Value::I32(x)] => i64::from(*x),
        [Value::I64(x)] => *x,
        other => panic!("expected one integer, got {other:?}"),
    }
}

fn big_limits() -> Limits {
    Limits { fuel_per_call: 2_000_000_000, ..Limits::default() }
}

fn prog_big(src: &str) -> Prog {
    Prog::from_wasm_limits(common::compile(src), big_limits())
}

/// Reads the harness global `gOut` byte by byte (`out_len` / `out_byte`).
fn out_bytes(p: &mut Prog) -> Vec<u8> {
    let n = int(&p.call("out_len", &[]));
    (0..n).map(|i| int(&p.call("out_byte", &[Value::I32(i as i32)])) as u8).collect()
}

fn out_str(p: &mut Prog) -> String {
    String::from_utf8(out_bytes(p)).expect("gOut is UTF-8")
}

// =============================================================================
// std/csv
// =============================================================================

const CSV_HARNESS: &str = r#"
import { Log } from "host:log";
import {
  parse,
  parseBytes,
  parseTable,
  unparse,
  parseOptions,
  formatOptions,
  CsvError,
  CsvErrorCode,
  CsvNewline,
  SkipEmptyLines,
  ParseOptions,
} from "std/csv";
import { byteAt, split, repeat } from "std/string";
import { join } from "std/array";

let gOut: string = "";
let gDelim: string = ",";
let gQuote: string = "\"";
let gComment: string = "";

@host export function set_delim(s: string): void { gDelim = s; }
@host export function set_quote(s: string): void { gQuote = s; }
@host export function set_comment(s: string): void { gComment = s; }
@host export function out_len(): i32 { return gOut.byteLength; }
@host export function out_byte(i: i32): u8 { return byteAt(gOut, i); }

function codeName(c: CsvErrorCode): string {
  switch (c) {
    case CsvErrorCode.InvalidOptions: return "InvalidOptions";
    case CsvErrorCode.InvalidUtf8: return "InvalidUtf8";
    case CsvErrorCode.UnterminatedQuote: return "UnterminatedQuote";
    case CsvErrorCode.UnexpectedQuote: return "UnexpectedQuote";
    case CsvErrorCode.UnexpectedCharAfterQuote: return "UnexpectedCharAfterQuote";
    case CsvErrorCode.DuplicateHeader: return "DuplicateHeader";
    case CsvErrorCode.FieldCountMismatch: return "FieldCountMismatch";
  }
}

function errStr(e: CsvError): string {
  return `ERR:${codeName(e.code)}:${e.line}:${e.column}:${e.offset}`;
}

function nlMode(k: i32): CsvNewline {
  if (k === 1) { return CsvNewline.CrLf; }
  if (k === 2) { return CsvNewline.Lf; }
  if (k === 3) { return CsvNewline.Cr; }
  return CsvNewline.Auto;
}

function enc(rows: string[][]): string {
  let out = "";
  for (const r of rows) {
    out = out + "[";
    let first = true;
    for (const c of r) {
      if (!first) { out = out + "|"; }
      out = out + c;
      first = false;
    }
    out = out + "]";
  }
  return out;
}

function opts(nlK: i32): ParseOptions {
  return parseOptions(gDelim, gQuote, SkipEmptyLines.None, nlMode(nlK), false, false, true, gComment);
}

@host export function p(input: string, nlK: i32): i32 {
  const r = parse(input, opts(nlK));
  switch (r.kind) {
    case "ok": gOut = enc(r.value);
    case "err": gOut = errStr(r.error);
  }
  return gOut.byteLength;
}

@host export function pb(bytes: u8[]): i32 {
  const r = parseBytes(bytes, opts(0));
  switch (r.kind) {
    case "ok": gOut = enc(r.value);
    case "err": gOut = errStr(r.error);
  }
  return gOut.byteLength;
}

@host export function pt(input: string): i32 {
  const r = parseTable(input, opts(0));
  switch (r.kind) {
    case "ok": gOut = `OK:${r.value.headers.length}:${r.value.rows.length}`;
    case "err": gOut = errStr(r.error);
  }
  return gOut.byteLength;
}

// Rows are packed as cells separated by `^` and rows separated by `~`.
function unpack(packed: string): string[][] {
  const rows: string[][] = [];
  if (packed.byteLength === 0) {
    return rows;
  }
  for (const r of split(packed, "~")) {
    rows.push(split(r, "^"));
  }
  return rows;
}

function sameRows(a: string[][], b: string[][]): bool {
  if (a.length !== b.length) { return false; }
  for (let i = 0; i < a.length; i++) {
    if (a[i].length !== b[i].length) { return false; }
    for (let j = 0; j < a[i].length; j++) {
      if (a[i][j] !== b[i][j]) { return false; }
    }
  }
  return true;
}

@host export function u(packed: string, nlK: i32): i32 {
  const r = unparse(unpack(packed), formatOptions(gDelim, gQuote, nlMode(nlK), false, SkipEmptyLines.None, gComment));
  switch (r.kind) {
    case "ok": gOut = r.value;
    case "err": gOut = errStr(r.error);
  }
  return gOut.byteLength;
}

// 0 = round trip exact, 1 = unparse refused, 2 = re-parse failed, 3 = rows differ.
@host export function rt(packed: string, nlK: i32): i32 {
  const rows = unpack(packed);
  const po = opts(nlK);
  const uRes = unparse(rows, po.toFormatOptions());
  switch (uRes.kind) {
    case "err": {
      gOut = errStr(uRes.error);
      return 1;
    }
    case "ok": {
      gOut = uRes.value;
      const back = parse(uRes.value, po);
      switch (back.kind) {
        case "err": {
          gOut = uRes.value + " => " + errStr(back.error);
          return 2;
        }
        case "ok": {
          if (sameRows(rows, back.value)) {
            return 0;
          }
          gOut = uRes.value + " => " + enc(back.value);
          return 3;
        }
      }
    }
  }
}

@host export function many_cols(n: i32): i32 {
  const hs: string[] = [];
  const vs: string[] = [];
  for (let i = 0; i < n; i++) {
    hs.push(`h${i}`);
    vs.push(`${i}`);
  }
  const line = join(hs, ",");
  const body = join(vs, ",");
  const r = parseTable(line + "\n" + body + "\n" + body, opts(0));
  switch (r.kind) {
    case "ok": return r.value.headers.length;
    case "err": return -1;
  }
}

// Large inputs are built inside the program (host payloads are capped).
@host export function big(kind: i32, n: i32): i32 {
  let s = "";
  if (kind === 0) {
    s = "\"" + repeat("x\"\"", n) + "\"";
  } else if (kind === 1) {
    s = repeat(",", n);
  } else {
    s = "\"" + repeat("a", n);
  }
  const r = parse(s, opts(0));
  switch (r.kind) {
    case "ok": return r.value.length;
    case "err": return -1;
  }
}

export function main(log: Log): void {
  log.write(2, "ready");
}
"#;

fn csv_parse(p: &mut Prog, input: &str, nl: i32) -> String {
    p.call("p", &[Value::Str(input.to_string()), Value::I32(nl)]);
    out_str(p)
}

fn set_dialect(p: &mut Prog, delim: &str, quote: &str, comment: &str) {
    p.call("set_delim", &[Value::Str(delim.to_string())]);
    p.call("set_quote", &[Value::Str(quote.to_string())]);
    p.call("set_comment", &[Value::Str(comment.to_string())]);
}

/// CSV-1: in `CsvNewline.Lf` mode a CR before the LF is field data and the LF
/// still ends the record. All three scanning loops used to swallow the LF with the
/// CR (`a\r\nb` became one field; a comment line ending in CRLF ate the next record).
#[test]
fn csv1_lf_mode_keeps_crlf_lf_as_record_end() {
    let mut p = Prog::new(CSV_HARNESS);
    // Single-byte fast path.
    assert_eq!(csv_parse(&mut p, "a\r\nb", 2), "[a\r][b]");
    assert_eq!(csv_parse(&mut p, "a,x\r\nb,y\r\n", 2), "[a|x\r][b|y\r]");
    // Bare CR stays data, the next LF ends the record.
    assert_eq!(csv_parse(&mut p, "a\rb\nc", 2), "[a\rb][c]");
    // Slow path (multi-byte delimiter).
    set_dialect(&mut p, "::", "\"", "");
    assert_eq!(csv_parse(&mut p, "a::b\r\nc::d", 2), "[a|b\r][c|d]");
    // Comment loop.
    set_dialect(&mut p, ",", "\"", "#");
    assert_eq!(csv_parse(&mut p, "#x\r\nb,c", 2), "[b|c]");
    assert_eq!(csv_parse(&mut p, "#x\r\nb,c\n#y\r\nd,e", 2), "[b|c][d|e]");
    // Error line numbers: CR LF is one physical line break in Lf mode too.
    set_dialect(&mut p, ",", "\"", "");
    assert_eq!(csv_parse(&mut p, "a\r\nb\"c", 2), "ERR:UnexpectedQuote:2:2:4");
    // The other modes are unchanged.
    assert_eq!(csv_parse(&mut p, "a\r\nb", 0), "[a][b]");
    assert_eq!(csv_parse(&mut p, "a\r\nb", 1), "[a][b]");
    assert_eq!(csv_parse(&mut p, "a\nb\r\nc", 1), "[a\nb][c]");
    assert_eq!(csv_parse(&mut p, "a\r\nb", 3), "[a][\nb]");
    p.finish();
}

/// CSV-2: delimiter/quote pairs where a suffix of one is a prefix of the other were
/// accepted, so `unparse` wrote text its own `parse` rejects. Quotes that begin with
/// their own suffix cannot be escaped by doubling. Both are now `InvalidOptions`.
#[test]
fn csv2_overlapping_delimiter_and_quote_are_rejected() {
    let mut p = Prog::new(CSV_HARNESS);
    for (d, q) in [(",", "x,"), (",x", "x"), ("ab", "ba"), ("ab", "b"), (":", "a:b"), ("|", "''|"), (";", "\"\"")] {
        set_dialect(&mut p, d, q, "");
        let got = csv_parse(&mut p, "a", 0);
        assert!(got.starts_with("ERR:InvalidOptions"), "parse d={d:?} q={q:?}: {got}");
        p.call("u", &[Value::Str("a".into()), Value::I32(0)]);
        let got = out_str(&mut p);
        assert!(got.starts_with("ERR:InvalidOptions"), "unparse d={d:?} q={q:?}: {got}");
    }
    // Self-overlapping quote: `aa` (`aaaaa` would be both `a` and an error).
    set_dialect(&mut p, ",", "aa", "");
    assert!(csv_parse(&mut p, "x", 0).starts_with("ERR:InvalidOptions"));
    // Still accepted: unrelated multi-byte patterns.
    for (d, q) in [("::", "\""), ("·", "«"), ("\t", "'"), (",", "")] {
        set_dialect(&mut p, d, q, "");
        assert_eq!(csv_parse(&mut p, "a", 0), "[a]", "d={d:?} q={q:?}");
    }
    p.finish();
}

/// CSV-3: `unparse(rows, parseOptions(...).toFormatOptions())` then `parse` lost data:
/// a first record starting with the comment prefix was dropped, a first cell starting
/// with U+FEFF lost it to BOM stripping, and with a multi-byte delimiter that has a
/// border (`::`) a cell ending in `:` moved its colon to the next cell.
#[test]
fn csv3_unparse_guards_comment_bom_and_bordered_delimiter() {
    let mut p = Prog::new(CSV_HARNESS);
    set_dialect(&mut p, ",", "\"", "#");
    for packed in ["#a^b", "x~#a", "#", "\u{feff}a^b", "\u{feff}#x"] {
        let rc = int(&p.call("rt", &[Value::Str(packed.into()), Value::I32(0)]));
        assert_eq!(rc, 0, "{packed:?}: {}", out_str(&mut p));
    }
    // Row text that starts with the comment prefix only after the first cell: `""` must be quoted.
    set_dialect(&mut p, ";", "\"", "#");
    let rc = int(&p.call("rt", &[Value::Str("#^".into()), Value::I32(0)]));
    assert_eq!(rc, 0, "{}", out_str(&mut p));
    set_dialect(&mut p, "::", "\"", "");
    for packed in ["a:^b", "a:^:b^c:", "::^:", ":^:^:"] {
        let rc = int(&p.call("rt", &[Value::Str(packed.into()), Value::I32(0)]));
        assert_eq!(rc, 0, "{packed:?}: {}", out_str(&mut p));
    }
    set_dialect(&mut p, "aba", "\"", "");
    let rc = int(&p.call("rt", &[Value::Str("ab^x".into()), Value::I32(0)]));
    assert_eq!(rc, 0, "{}", out_str(&mut p));
    // Without a quote character these records cannot be written: Err, never silent loss.
    set_dialect(&mut p, ",", "", "#");
    assert_eq!(int(&p.call("rt", &[Value::Str("#a".into()), Value::I32(0)])), 1);
    set_dialect(&mut p, ",", "", "");
    assert_eq!(int(&p.call("rt", &[Value::Str("\u{feff}a".into()), Value::I32(0)])), 1);
    // CSV-8: a trailing `[""]` record without a quote character was silently dropped.
    assert_eq!(int(&p.call("rt", &[Value::Str("#a~".into()), Value::I32(1)])), 1);
    assert_eq!(int(&p.call("rt", &[Value::Str("~".into()), Value::I32(0)])), 1);
    // A BOM-led cell after the first record needs no quotes.
    p.call("u", &[Value::Str("a~\u{feff}b".into()), Value::I32(2)]);
    assert_eq!(out_str(&mut p), "a\n\u{feff}b");
    p.finish();
}

/// CSV-4: a stripped BOM is not part of line 1's columns in parse errors; the
/// `InvalidUtf8` position of `parseBytes` used to count it.
#[test]
fn csv4_invalid_utf8_column_matches_parser_after_bom() {
    let mut p = Prog::new(CSV_HARNESS);
    p.call("pb", &[Value::Bytes(b"\xef\xbb\xbfab\xff".to_vec())]);
    assert_eq!(out_str(&mut p), "ERR:InvalidUtf8:1:3:5");
    p.call("p", &[Value::Str("\u{feff}ab\"".into()), Value::I32(0)]);
    assert_eq!(out_str(&mut p), "ERR:UnexpectedQuote:1:3:5");
    p.finish();
}

/// Invalid UTF-8 positions against Rust's own validator on random byte strings.
#[test]
fn csv_parse_bytes_error_offset_matches_rust_valid_up_to() {
    let mut p = Prog::new(CSV_HARNESS);
    let mut rng = TRng(fuzz_seed::seed("ba_std2_csv_utf8", 0x5eed_c5f0_0000_0001));
    let atoms: [&[u8]; 14] = [
        b"a", b",", b"\n", b"\r\n", b"\r", "ż".as_bytes(), "🌍".as_bytes(), "日".as_bytes(),
        b"\xff", b"\xc0\x80", b"\xed\xa0\x80", b"\xf4\x90\x80\x80", b"\xe2\x82", b"\x80",
    ];
    for _ in 0..300 {
        let mut v = Vec::new();
        for _ in 0..rng.below(12) {
            v.extend_from_slice(atoms[rng.below(atoms.len())]);
        }
        p.call("pb", &[Value::Bytes(v.clone())]);
        let got = out_str(&mut p);
        match std::str::from_utf8(&v) {
            Ok(_) => assert!(!got.starts_with("ERR:InvalidUtf8"), "{v:?}: {got}"),
            Err(e) => {
                let off = e.valid_up_to();
                let head = &v[..off];
                let mut line = 1;
                let mut line_start = 0;
                let mut i = 0;
                while i < head.len() {
                    if head[i] == b'\r' {
                        i += if i + 1 < head.len() && head[i + 1] == b'\n' { 2 } else { 1 };
                        // A CR at the very end of the valid prefix followed by LF in the
                        // invalid part cannot happen: LF is valid.
                        line += 1;
                        line_start = i;
                    } else if head[i] == b'\n' {
                        i += 1;
                        line += 1;
                        line_start = i;
                    } else {
                        i += 1;
                    }
                }
                let want = format!("ERR:InvalidUtf8:{line}:{}:{off}", off - line_start + 1);
                assert_eq!(got, want, "{v:?}");
            }
        }
    }
    p.finish();
}

/// Random tables through `unparse` + `parse` with every dialect option that
/// `toFormatOptions` carries. Zero-cell rows are left out: `[]` and `[""]` are the
/// same CSV text (documented).
#[test]
fn csv_random_round_trip_all_dialects() {
    let mut p = prog_big(CSV_HARNESS);
    let mut rng = TRng(fuzz_seed::seed("ba_std2_csv_rt", 0x5eed_c5f0_0000_0002));
    let cells = [
        "", "a", "b c", " a ", ",", ";", ":", "a:", ":a", "::", "\"", "x\"y", "\"\"", "'", "''", "\n", "\r",
        "\r\n", "a\rb", "#", "#a", "\u{feff}", "\u{feff}a", "ż", "🌍", "·", "«", "x«y", "\t", "|",
    ];
    let dialects = [
        (",", "\"", ""),
        (",", "\"", "#"),
        (";", "'", "#"),
        ("\t", "\"", "//"),
        ("::", "\"", ""),
        ("::", "'", "#"),
        ("·", "«", ""),
        ("|", "\"", "#"),
        (",", "", ""),
    ];
    let mut refused = 0;
    for case in 0..600 {
        let (d, q, c) = dialects[rng.below(dialects.len())];
        set_dialect(&mut p, d, q, c);
        let nl = rng.below(4) as i32;
        let n_rows = rng.below(5);
        let mut rows = Vec::new();
        for _ in 0..n_rows {
            let n_cells = 1 + rng.below(4);
            let row: Vec<&str> = (0..n_cells).map(|_| cells[rng.below(cells.len())]).collect();
            rows.push(row.join("^"));
        }
        let packed = rows.join("~");
        let rc = int(&p.call("rt", &[Value::Str(packed.clone()), Value::I32(nl)]));
        if rc == 1 && q.is_empty() {
            refused += 1;
            continue;
        }
        assert_eq!(rc, 0, "case {case} d={d:?} q={q:?} c={c:?} nl={nl} rows={packed:?}: {}", out_str(&mut p));
    }
    assert!(refused < 600);
    p.finish();
}

/// Hostile shapes: unterminated quotes at EOF report the opening position; a
/// huge field and many columns stay linear in fuel.
#[test]
fn csv_hostile_shapes_and_fuel() {
    let mut p = prog_big(CSV_HARNESS);
    assert_eq!(csv_parse(&mut p, "a,\"bc", 0), "ERR:UnterminatedQuote:1:3:2");
    assert_eq!(csv_parse(&mut p, "a\n\"\"\"", 0), "ERR:UnterminatedQuote:2:1:2");
    assert_eq!(csv_parse(&mut p, "\"", 0), "ERR:UnterminatedQuote:1:1:0");
    assert_eq!(csv_parse(&mut p, "\"a\"\"", 0), "ERR:UnterminatedQuote:1:1:0");
    assert_eq!(csv_parse(&mut p, "\"a\" ", 0), "ERR:UnexpectedCharAfterQuote:1:4:3");
    assert_eq!(csv_parse(&mut p, "\"a\nb\"x", 0), "ERR:UnexpectedCharAfterQuote:2:3:5");
    // RFC 4180 basics, written out from the RFC.
    assert_eq!(csv_parse(&mut p, "aaa,bbb,ccc\r\nzzz,yyy,xxx\r\n", 0), "[aaa|bbb|ccc][zzz|yyy|xxx]");
    assert_eq!(csv_parse(&mut p, "\"aaa\",\"b\r\nbb\",\"ccc\"", 0), "[aaa|b\r\nbb|ccc]");
    assert_eq!(csv_parse(&mut p, "\"aaa\",\"b\"\"bb\",\"ccc\"", 0), "[aaa|b\"bb|ccc]");
    assert_eq!(csv_parse(&mut p, ",,\n,", 0), "[||][|]");
    assert_eq!(csv_parse(&mut p, "a,b\n\n", 0), "[a|b][]");
    assert_eq!(csv_parse(&mut p, "\u{feff}\u{feff}a", 0), "[\u{feff}a]");
    // Ragged rows are fine in `parse`, rejected in `parseTable` at the row start.
    assert_eq!(csv_parse(&mut p, "a,b\nc\nd,e,f", 0), "[a|b][c][d|e|f]");
    p.call("pt", &[Value::Str("a,b\nc,d\ne".into())]);
    assert_eq!(out_str(&mut p), "ERR:FieldCountMismatch:3:1:8");
    p.call("pt", &[Value::Str("x,y,x\n1,2,3".into())]);
    assert_eq!(out_str(&mut p), "ERR:DuplicateHeader:1:5:4");
    p.call("pt", &[Value::Str("\u{feff}x,\"x\"".into())]);
    assert_eq!(out_str(&mut p), "ERR:DuplicateHeader:1:3:5");

    let measure = |p: &mut Prog, kind: i32, n: i32| -> u64 {
        p.call("big", &[Value::I32(kind), Value::I32(n)]);
        p.rt.last_fuel_used()
    };
    for (kind, n, what) in [(0, 50_000, "escaped quotes"), (1, 100_000, "empty columns"), (2, 200_000, "unterminated")] {
        let f1 = measure(&mut p, kind, n);
        let f2 = measure(&mut p, kind, 2 * n);
        eprintln!("[ba std2 csv] {what}: {n}={f1} {}={f2}", 2 * n);
        assert!(f2 < f1 * 5 / 2, "{what}: {f1} -> {f2}");
    }
    p.call("many_cols", &[Value::I32(1000)]);
    let f1 = p.rt.last_fuel_used();
    assert_eq!(int(&p.call("many_cols", &[Value::I32(2000)])), 2000);
    let f2 = p.rt.last_fuel_used();
    eprintln!("[ba std2 csv] parseTable columns 1000={f1} 2000={f2}");
    assert!(f2 < f1 * 5 / 2, "parseTable columns: {f1} -> {f2}");
    p.finish();
}

/// Behaviour that should agree with the PapaParse port (`std-preview/csv`): random
/// RFC-clean tables written by `std/csv` and read by both parsers.
#[test]
fn csv_agrees_with_papaparse_port_on_rfc_tables() {
    let preview_src = include_str!("../../../std-preview/csv/csv.oxs");
    let driver = r#"
import { Log } from "host:log";
import { parse as stdParse, unparse as stdUnparse, parseOptions, formatOptions } from "std/csv";
import { parse as papaParse, ParseConfig, SkipEmptyLines as PapaSkip } from "./preview_csv";
import { split } from "std/string";

@host export function agree(packed: string, dk: i32): i32 {
  const delims: string[] = [",", ";", "\t", "|"];
  const delim = delims[dk];
  const rows: string[][] = [];
  for (const r of split(packed, "~")) {
    rows.push(split(r, "^"));
  }
  const text = stdUnparse(rows, formatOptions(delim));
  switch (text.kind) {
    case "err": return 1;
    case "ok": {
      const a = stdParse(text.value, parseOptions(delim));
      const cfg: ParseConfig = {
        delimiter: delim,
        newline: "",
        quoteChar: "\"",
        escapeChar: null,
        header: false,
        comments: "",
        skipEmptyLines: PapaSkip.None,
        preview: 0,
        fastMode: null,
      };
      const b = papaParse(text.value, cfg);
      switch (a.kind) {
        case "err": return 2;
        case "ok":
          switch (b.kind) {
            case "err": return 3;
            case "ok": {
              if (b.value.errors.length > 0) { return 4; }
              const x = a.value;
              const y = b.value.data;
              if (x.length !== y.length) { return 5; }
              for (let i = 0; i < x.length; i++) {
                if (x[i].length !== y[i].length) { return 6; }
                for (let j = 0; j < x[i].length; j++) {
                  if (x[i][j] !== y[i][j]) { return 7; }
                }
              }
              return 0;
            }
          }
      }
    }
  }
}

export function main(log: Log): void {
  log.write(2, "ready");
}
"#;
    let mut loader = MapLoader::default();
    loader.0.insert("preview_csv".to_string(), preview_src.to_string());
    let (runtime, debug_runtime) = test_runtime();
    let wasm = compile_program(
        "",
        driver,
        &mut loader,
        &interfaces(),
        &Options { target: test_target(), runtime, debug_runtime, ..Options::default() },
    )
    .expect("compile papaparse agreement harness")
    .wasm;
    let mut p = Prog::from_wasm_limits(wasm, big_limits());
    let mut rng = TRng(fuzz_seed::seed("ba_std2_csv_papa", 0x5eed_c5f0_0000_0003));
    // Cells without a leading/trailing space and not a lone empty last row: both
    // parsers must read the same table.
    let cells = ["a", "b c", ",", ";", "x\"y", "\"", "line\nbreak", "cr\r\nlf", "ż", "🌍", "", "\t"];
    for case in 0..200 {
        let dk = rng.below(4);
        let delim = [",", ";", "\t", "|"][dk];
        let n_rows = 1 + rng.below(5);
        let n_cols = 2 + rng.below(3);
        let rows: Vec<String> = (0..n_rows)
            .map(|_| (0..n_cols).map(|_| cells[rng.below(cells.len())]).collect::<Vec<_>>().join("^"))
            .collect();
        let packed = rows.join("~");
        let rc = int(&p.call("agree", &[Value::Str(packed.clone()), Value::I32(dk as i32)]));
        assert_eq!(rc, 0, "case {case} delim={delim:?} rows={packed:?}");
    }
    p.finish();
}

// =============================================================================
// std/encoding
// =============================================================================

const ENC_HARNESS: &str = r#"
import { Log } from "host:log";
import {
  base64Encode,
  base64Decode,
  base64UrlEncode,
  base64UrlDecode,
  hexEncode,
  hexDecode,
  utf16Length,
  utf16Units,
  fromUtf16,
  fromUtf16Lossy,
  utf8ToUtf16Offset,
  utf16ToUtf8Offset,
} from "std/encoding";
import { byteAt, fromUtf8 } from "std/string";
import { fromByteArray, toByteArray } from "./preview_b64";
import { fromUint8Array, toUint8Array } from "./preview_hex";

let gOut: string = "";
let gBytes: u8[] = [];
let gUnits: u16[] = [];

@host export function out_len(): i32 { return gOut.byteLength; }
@host export function out_byte(i: i32): u8 { return byteAt(gOut, i); }
@host export function bytes_at(i: i32): u8 { return gBytes[i]; }
@host export function unit_at(i: i32): u16 { return gUnits[i]; }

function sameBytes(a: u8[], b: u8[]): bool {
  if (a.length !== b.length) { return false; }
  for (let i = 0; i < a.length; i++) {
    if (a[i] !== b[i]) { return false; }
  }
  return true;
}

function encodeMode(bytes: u8[], mode: i32): string {
  if (mode === 0) { return base64Encode(bytes); }
  if (mode === 1) { return base64Encode(bytes, false); }
  if (mode === 2) { return base64UrlEncode(bytes); }
  if (mode === 3) { return base64UrlEncode(bytes, false); }
  if (mode === 4) { return hexEncode(bytes); }
  return hexEncode(bytes, true);
}

function decodeMode(s: string, mode: i32): Result<u8[], string> {
  if (mode === 0) { return base64Decode(s); }
  if (mode === 1) { return base64Decode(s, false); }
  if (mode === 2) { return base64UrlDecode(s); }
  if (mode === 3) { return base64UrlDecode(s, false); }
  return hexDecode(s);
}

@host export function enc(bytes: u8[], mode: i32): i32 {
  gOut = encodeMode(bytes, mode);
  return gOut.byteLength;
}

@host export function dec(s: string, mode: i32): i32 {
  const r = decodeMode(s, mode);
  switch (r.kind) {
    case "ok": {
      gBytes = r.value;
      return r.value.length;
    }
    case "err": return -1;
  }
}

function rtFailures(xs: u8[]): i32 {
  let bad = 0;
  for (let mode = 0; mode < 6; mode++) {
    const r = decodeMode(encodeMode(xs, mode), mode);
    switch (r.kind) {
      case "ok": if (!sameBytes(r.value, xs)) { bad++; }
      case "err": bad++;
    }
  }
  return bad;
}

// Every byte string of length 0, 1 and 2 through all six codecs.
@host export function short_round_trip(): i32 {
  let bad = rtFailures([]);
  for (let a = 0; a < 256; a++) {
    bad += rtFailures([a as u8]);
    for (let b = 0; b < 256; b++) {
      bad += rtFailures([a as u8, b as u8]);
    }
  }
  return bad;
}

function str(bytes: u8[]): string {
  const r = fromUtf8(bytes);
  switch (r.kind) {
    case "ok": return r.value;
    case "err": return "";
  }
}

// Counts accepted final quanta of 2 (`three` false) or 3 symbols over every ASCII
// byte in the last position; a canonical one must also re-encode to itself.
@host export function tail_sweep(url: bool, padded: bool, three: bool): i32 {
  const alpha = url
    ? "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_"
    : "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
  const firsts: i32[] = [0, 25, 62, 63];
  let ok = 0;
  for (const f of firsts) {
    for (let m = 0; m < (three ? 64 : 1); m++) {
      for (let last = 0; last < 128; last++) {
        if (three && padded && last === 61) {
          // `XY==` is a valid 2-symbol quantum, swept by the other mode.
          continue;
        }
        const bs: u8[] = [byteAt(alpha, f)];
        if (three) {
          bs.push(byteAt(alpha, m));
        }
        bs.push(last as u8);
        if (padded) {
          bs.push(61u8);
          if (!three) {
            bs.push(61u8);
          }
        }
        const s = str(bs);
        const r = url ? base64UrlDecode(s, padded) : base64Decode(s, padded);
        switch (r.kind) {
          case "ok": {
            ok++;
            const back = url ? base64UrlEncode(r.value, padded) : base64Encode(r.value, padded);
            if (back !== s) {
              return -1000000;
            }
          }
          case "err": {}
        }
      }
    }
  }
  return ok;
}

// Every single UTF-16 code unit, and 4096 surrogate pairs.
@host export function utf16_sweep(): i32 {
  let bad = 0;
  for (let u = 0; u < 65536; u++) {
    const units: u16[] = [u as u16];
    const isSur = u >= 0xd800 && u <= 0xdfff;
    const lossy = fromUtf16Lossy(units);
    const r = fromUtf16(units);
    switch (r.kind) {
      case "ok": {
        if (isSur) { bad++; }
        let n = 0;
        let cp: u32 = 0u32;
        for (const c of r.value.chars()) {
          cp = c;
          n++;
        }
        if (n !== 1 || cp !== (u as u32)) { bad++; }
        const back = utf16Units(r.value);
        if (back.length !== 1 || back[0] !== (u as u16)) { bad++; }
        if (lossy !== r.value || utf16Length(r.value) !== 1) { bad++; }
      }
      case "err": {
        if (!isSur) { bad++; }
        if (lossy.byteLength !== 3 || byteAt(lossy, 0) !== 0xefu8 || byteAt(lossy, 1) !== 0xbfu8 || byteAt(lossy, 2) !== 0xbdu8) {
          bad++;
        }
      }
    }
  }
  const lows: u16[] = [0xdc00u16, 0xdc01u16, 0xde00u16, 0xdfffu16];
  for (let hi = 0xd800; hi < 0xdc00; hi++) {
    for (const lo of lows) {
      const units: u16[] = [hi as u16, lo];
      const r = fromUtf16(units);
      switch (r.kind) {
        case "ok": {
          const want = 0x10000u32 + (((hi - 0xd800) as u32) << 10u32) + ((lo as u32) - 0xdc00u32);
          let n = 0;
          let cp: u32 = 0u32;
          for (const c of r.value.chars()) {
            cp = c;
            n++;
          }
          if (n !== 1 || cp !== want || r.value.byteLength !== 4) { bad++; }
          const back = utf16Units(r.value);
          if (back.length !== 2 || back[0] !== (hi as u16) || back[1] !== lo) { bad++; }
          if (utf16Length(r.value) !== 2) { bad++; }
        }
        case "err": bad++;
      }
    }
  }
  return bad;
}

// Code units arrive little-endian in a byte array.
@host export function from_u16_le(bytes: u8[], lossy: bool): i32 {
  const units: u16[] = [];
  let i = 0;
  while (i + 1 < bytes.length) {
    units.push((bytes[i] as u16) | ((bytes[i + 1] as u16) << 8u16));
    i += 2;
  }
  if (lossy) {
    gOut = fromUtf16Lossy(units);
    return gOut.byteLength;
  }
  const r = fromUtf16(units);
  switch (r.kind) {
    case "ok": {
      gOut = r.value;
      return r.value.byteLength;
    }
    case "err": return -1;
  }
}

@host export function units_of(s: string): i32 {
  gUnits = utf16Units(s);
  if (utf16Length(s) !== gUnits.length) {
    return -1;
  }
  return gUnits.length;
}

@host export function off8(s: string, b: i32): i32 {
  const r = utf8ToUtf16Offset(s, b);
  switch (r.kind) {
    case "ok": return r.value;
    case "err": return -1;
  }
}

@host export function off16(s: string, u: i32): i32 {
  const r = utf16ToUtf8Offset(s, u);
  switch (r.kind) {
    case "ok": return r.value;
    case "err": return -1;
  }
}

// 0 when std/encoding agrees with the std-preview ports (base64-js, hex).
@host export function agree_preview(bytes: u8[]): i32 {
  const a = base64Encode(bytes);
  if (fromByteArray(bytes) !== a) { return 1; }
  const back = toByteArray(a);
  switch (back.kind) {
    case "ok": if (!sameBytes(back.value, bytes)) { return 2; }
    case "err": return 3;
  }
  const h = hexEncode(bytes);
  if (fromUint8Array(bytes) !== h) { return 4; }
  const hb = toUint8Array(h);
  switch (hb.kind) {
    case "ok": if (!sameBytes(hb.value, bytes)) { return 5; }
    case "err": return 6;
  }
  return 0;
}

export function main(log: Log): void {
  log.write(2, "ready");
}
"#;

fn enc_prog() -> Prog {
    let mut loader = MapLoader::default();
    loader.0.insert("preview_b64".to_string(), include_str!("../../../std-preview/base64/base64.oxs").to_string());
    loader.0.insert("preview_hex".to_string(), include_str!("../../../std-preview/hex/hex.oxs").to_string());
    let (runtime, debug_runtime) = test_runtime();
    let wasm = compile_program(
        "",
        ENC_HARNESS,
        &mut loader,
        &interfaces(),
        &Options { target: test_target(), runtime, debug_runtime, ..Options::default() },
    )
    .expect("compile encoding harness")
    .wasm;
    Prog::from_wasm_limits(wasm, big_limits())
}

/// RFC 4648 section 4/5 encoder, written from the RFC tables.
fn rfc_b64(bytes: &[u8], url: bool, pad: bool) -> String {
    let alpha: &[u8] = if url {
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_"
    } else {
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
    };
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let mut buf = [0u8; 3];
        buf[..chunk.len()].copy_from_slice(chunk);
        let v = (u32::from(buf[0]) << 16) | (u32::from(buf[1]) << 8) | u32::from(buf[2]);
        let syms = chunk.len() + 1;
        for k in 0..4 {
            if k < syms {
                out.push(alpha[((v >> (18 - 6 * k)) & 63) as usize] as char);
            } else if pad {
                out.push('=');
            }
        }
    }
    out
}

fn enc_out(p: &mut Prog, bytes: &[u8], mode: i32) -> String {
    p.call("enc", &[Value::Bytes(bytes.to_vec()), Value::I32(mode)]);
    out_str(p)
}

fn dec_bytes(p: &mut Prog, s: &str, mode: i32) -> Option<Vec<u8>> {
    let n = int(&p.call("dec", &[Value::Str(s.to_string()), Value::I32(mode)]));
    if n < 0 {
        return None;
    }
    Some((0..n).map(|i| int(&p.call("bytes_at", &[Value::I32(i as i32)])) as u8).collect())
}

#[test]
fn encoding_exhaustive_short_inputs_and_canonical_tails() {
    let mut p = enc_prog();
    assert_eq!(int(&p.call("short_round_trip", &[])), 0);
    // 2 symbols = 12 bits = 8 data bits + 4 zero bits: 4 of the 64 symbols may end it.
    // 3 symbols = 18 bits = 16 data bits + 2 zero bits: 16 of the 64 symbols.
    for url in [false, true] {
        for padded in [false, true] {
            let two = int(&p.call("tail_sweep", &[Value::I32(i32::from(url)), Value::I32(i32::from(padded)), Value::I32(0)]));
            assert_eq!(two, 4 * 4, "2-symbol tail url={url} padded={padded}");
            let three = int(&p.call("tail_sweep", &[Value::I32(i32::from(url)), Value::I32(i32::from(padded)), Value::I32(1)]));
            assert_eq!(three, 4 * 64 * 16, "3-symbol tail url={url} padded={padded}");
        }
    }
    p.finish();
}

#[test]
fn encoding_hostile_strings_and_rfc_vectors() {
    let mut p = enc_prog();
    // RFC 4648 section 10 test vectors.
    for (plain, b64, b16) in [
        ("", "", ""),
        ("f", "Zg==", "66"),
        ("fo", "Zm8=", "666F"),
        ("foo", "Zm9v", "666F6F"),
        ("foob", "Zm9vYg==", "666F6F62"),
        ("fooba", "Zm9vYmE=", "666F6F6261"),
        ("foobar", "Zm9vYmFy", "666F6F626172"),
    ] {
        assert_eq!(enc_out(&mut p, plain.as_bytes(), 0), b64);
        assert_eq!(enc_out(&mut p, plain.as_bytes(), 5), b16);
        assert_eq!(enc_out(&mut p, plain.as_bytes(), 4), b16.to_lowercase());
        assert_eq!(dec_bytes(&mut p, b64, 0).as_deref(), Some(plain.as_bytes()));
        assert_eq!(dec_bytes(&mut p, b64.trim_end_matches('='), 1).as_deref(), Some(plain.as_bytes()));
        assert_eq!(dec_bytes(&mut p, b16, 4).as_deref(), Some(plain.as_bytes()));
    }
    let bad_padded = [
        "=", "==", "===", "====", "A", "A=", "A==", "A===", "AA", "AA=", "AAA", "AA=A", "A=AA", "=AAA",
        "AAA==", "AA==AA==", "Zg==Zg==", "Zh==", "Zm9=", " Zm9v", "Zm9v ", "Zm9v\n", "Zm 9v", "Zm9v\r\n",
        "Zg=\u{0}", "Zm9\u{0}", "Zm-v", "Zm_v", "Zm9vé", "Zm8==", "Zm8=Zm8=",
    ];
    for s in bad_padded {
        assert_eq!(dec_bytes(&mut p, s, 0), None, "std padded {s:?}");
    }
    for s in ["Zg==", "Zm8=", "A", "AAAAA", "Zh", "Zm9", "Zm+v", "Zm/v", "Zm9v=", " Zg", "Zg\t"] {
        assert_eq!(dec_bytes(&mut p, s, 3), None, "url unpadded {s:?}");
    }
    for s in ["Zm+v", "Zm/v", "Zm9v===="] {
        assert_eq!(dec_bytes(&mut p, s, 2), None, "url padded {s:?}");
    }
    assert_eq!(dec_bytes(&mut p, "_-8=", 2), Some(vec![0xff, 0xef]));
    assert_eq!(dec_bytes(&mut p, "/+8=", 0), Some(vec![0xff, 0xef]));
    for s in ["0", "abc", "0x00", "+1", "-1", "gg", "0g", " 00", "00 ", "\u{e9}0", "١٢"] {
        assert_eq!(dec_bytes(&mut p, s, 4), None, "hex {s:?}");
    }
    assert_eq!(dec_bytes(&mut p, "aBcDeF09", 4), Some(vec![0xab, 0xcd, 0xef, 0x09]));
    p.finish();
}

#[test]
fn encoding_random_bytes_against_rfc_encoder_and_preview_ports() {
    let mut p = enc_prog();
    let mut rng = TRng(fuzz_seed::seed("ba_std2_enc_rand", 0x5eed_e1c0_0000_0001));
    for case in 0..300 {
        let len = if case < 40 { case } else { rng.below(200) };
        let bytes: Vec<u8> = (0..len).map(|_| rng.next() as u8).collect();
        for (mode, url, pad) in [(0, false, true), (1, false, false), (2, true, true), (3, true, false)] {
            let want = rfc_b64(&bytes, url, pad);
            assert_eq!(enc_out(&mut p, &bytes, mode), want, "mode {mode} bytes {bytes:?}");
            assert_eq!(dec_bytes(&mut p, &want, mode).as_deref(), Some(&bytes[..]), "mode {mode}");
        }
        let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(enc_out(&mut p, &bytes, 4), hex);
        assert_eq!(enc_out(&mut p, &bytes, 5), hex.to_uppercase());
        assert_eq!(int(&p.call("agree_preview", &[Value::Bytes(bytes.clone())])), 0, "preview {bytes:?}");
    }
    p.finish();
}

#[test]
fn encoding_utf16_against_rust() {
    let mut p = enc_prog();
    assert_eq!(int(&p.call("utf16_sweep", &[])), 0);
    let mut rng = TRng(fuzz_seed::seed("ba_std2_enc_u16", 0x5eed_e1c0_0000_0002));
    // Random unit sequences, biased towards surrogates.
    for _ in 0..400 {
        let n = rng.below(8);
        let units: Vec<u16> = (0..n)
            .map(|_| match rng.below(6) {
                0 => 0xd800 + rng.below(0x400) as u16,
                1 => 0xdc00 + rng.below(0x400) as u16,
                2 => [0xd800, 0xdbff, 0xdc00, 0xdfff, 0xfffd, 0xffff][rng.below(6)],
                3 => rng.below(0x80) as u16,
                _ => rng.next() as u16,
            })
            .collect();
        let le: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
        let strict = int(&p.call("from_u16_le", &[Value::Bytes(le.clone()), Value::I32(0)]));
        match String::from_utf16(&units) {
            Ok(s) => {
                assert_eq!(strict, s.len() as i64, "{units:04x?}");
                assert_eq!(out_str(&mut p), s);
            }
            Err(_) => assert_eq!(strict, -1, "{units:04x?} must be Err"),
        }
        p.call("from_u16_le", &[Value::Bytes(le), Value::I32(1)]);
        assert_eq!(out_str(&mut p), String::from_utf16_lossy(&units), "lossy {units:04x?}");
    }
    // Offsets at every index, inside code points included.
    let pieces = ["a", "ż", "€", "🌍", "\u{10ffff}", "\u{80}", "\u{7ff}", "\u{800}", "\u{ffff}", "\u{10000}"];
    for case in 0..60 {
        let s: String = (0..rng.below(7) + (case % 2)).map(|_| pieces[rng.below(pieces.len())]).collect();
        let units: Vec<u16> = s.encode_utf16().collect();
        assert_eq!(int(&p.call("units_of", &[Value::Str(s.clone())])), units.len() as i64);
        for (i, u) in units.iter().enumerate() {
            assert_eq!(int(&p.call("unit_at", &[Value::I32(i as i32)])), i64::from(*u));
        }
        for b in -1..=(s.len() as i32 + 1) {
            let want = if b >= 0 && (b as usize) <= s.len() && s.is_char_boundary(b as usize) {
                s[..b as usize].encode_utf16().count() as i64
            } else {
                -1
            };
            assert_eq!(int(&p.call("off8", &[Value::Str(s.clone()), Value::I32(b)])), want, "off8 {s:?} {b}");
        }
        for u in -1..=(units.len() as i32 + 1) {
            let mut want = -1i64;
            if u >= 0 {
                let mut acc = 0usize;
                for (bi, ch) in s.char_indices() {
                    if acc == u as usize {
                        want = bi as i64;
                        break;
                    }
                    acc += ch.len_utf16();
                }
                if want < 0 && acc == u as usize {
                    want = s.len() as i64;
                }
            }
            assert_eq!(int(&p.call("off16", &[Value::Str(s.clone()), Value::I32(u)])), want, "off16 {s:?} {u}");
        }
    }
    p.finish();
}

// =============================================================================
// std/random
// =============================================================================

/// xoshiro256** 1.0, a line-by-line port of the authors' `xoshiro256starstar.c`.
fn xoshiro_next(s: &mut [u64; 4]) -> u64 {
    let result = s[1].wrapping_mul(5).rotate_left(7).wrapping_mul(9);
    let t = s[1] << 17;
    s[2] ^= s[0];
    s[3] ^= s[1];
    s[1] ^= s[2];
    s[0] ^= s[3];
    s[2] ^= t;
    s[3] = s[3].rotate_left(45);
    result
}

/// SplitMix64, a port of the authors' `splitmix64.c`.
fn splitmix_next(x: &mut u64) -> u64 {
    *x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *x;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// Lemire 2019, "Fast Random Integer Generation in an Interval", with a native
/// `u128` product.
fn lemire64(s: &mut [u64; 4], bound: u64) -> u64 {
    let mut m = u128::from(xoshiro_next(s)) * u128::from(bound);
    if (m as u64) < bound {
        let t = bound.wrapping_neg() % bound;
        while (m as u64) < t {
            m = u128::from(xoshiro_next(s)) * u128::from(bound);
        }
    }
    (m >> 64) as u64
}

fn lemire32(s: &mut [u64; 4], bound: u32) -> u32 {
    let mut m = u64::from((xoshiro_next(s) >> 32) as u32) * u64::from(bound);
    if (m as u32) < bound {
        let t = bound.wrapping_neg() % bound;
        while (m as u32) < t {
            m = u64::from((xoshiro_next(s) >> 32) as u32) * u64::from(bound);
        }
    }
    (m >> 32) as u32
}

fn seeded(seed: u64) -> [u64; 4] {
    let mut x = seed;
    [splitmix_next(&mut x), splitmix_next(&mut x), splitmix_next(&mut x), splitmix_next(&mut x)]
}

fn inv_odd(a: u64) -> u64 {
    let mut x = a;
    for _ in 0..6 {
        x = x.wrapping_mul(2u64.wrapping_sub(a.wrapping_mul(x)));
    }
    assert_eq!(a.wrapping_mul(x), 1);
    x
}

/// A state whose first `nextU64` is `want` (solves `rotl(s1 * 5, 7) * 9 = want`).
fn state_for_first(want: u64) -> [u64; 4] {
    let s1 = want.wrapping_mul(inv_odd(9)).rotate_right(7).wrapping_mul(inv_odd(5));
    let st = [1, s1, 2, 3];
    let mut c = st;
    assert_eq!(xoshiro_next(&mut c), want);
    st
}

const RAND_HARNESS: &str = r#"
import { Log } from "host:log";
import { Rng, seedRng, fromState } from "std/random";
import { bitsOf, bitsOfF32, U64_MAX } from "std/math";

let gSeq: u64[] = [];
let gI64: i64[] = [];
let gCounts: i32[] = [];

@host export function seq_at(i: i32): u64 { return gSeq[i]; }
@host export function i64_at(i: i32): i64 { return gI64[i]; }
@host export function count_at(i: i32): i32 { return gCounts[i]; }

function st(s0: u64, s1: u64, s2: u64, s3: u64): Rng {
  const r = fromState(s0, s1, s2, s3);
  switch (r.kind) {
    case "ok": return r.value;
    case "err": return seedRng(0u64);
  }
}

@host export function seq_state(s0: u64, s1: u64, s2: u64, s3: u64, n: i32): i32 {
  const r = st(s0, s1, s2, s3);
  gSeq = [];
  for (let i = 0; i < n; i++) { gSeq.push(r.nextU64()); }
  return n;
}

@host export function seq_seed(seed: u64, n: i32): i32 {
  const r = seedRng(seed);
  gSeq = [];
  for (let i = 0; i < n; i++) { gSeq.push(r.nextU64()); }
  return n;
}

@host export function first_f64_bits(s0: u64, s1: u64, s2: u64, s3: u64): u64 {
  return bitsOf(st(s0, s1, s2, s3).nextF64());
}

@host export function first_f32_bits(s0: u64, s1: u64, s2: u64, s3: u64): u32 {
  return bitsOfF32(st(s0, s1, s2, s3).nextF32());
}

@host export function first_range_f64_bits(s0: u64, s1: u64, s2: u64, s3: u64, lo: f64, hi: f64): u64 {
  const r = st(s0, s1, s2, s3).rangeF64(lo, hi);
  switch (r.kind) {
    case "ok": return bitsOf(r.value);
    case "err": return U64_MAX;
  }
}

@host export function first_below_u64(s0: u64, s1: u64, s2: u64, s3: u64, bound: u64): u64 {
  const r = st(s0, s1, s2, s3).belowU64(bound);
  switch (r.kind) {
    case "ok": return r.value;
    case "err": return 0u64;
  }
}

function push32(v: Result<u32, string>): bool {
  switch (v.kind) {
    case "ok": {
      gSeq.push(v.value);
      return true;
    }
    case "err": return false;
  }
}

function push64(v: Result<u64, string>): bool {
  switch (v.kind) {
    case "ok": {
      gSeq.push(v.value);
      return true;
    }
    case "err": return false;
  }
}

// kind: 0 belowU64(a), 1 rangeU64(a, b), 2 belowU32(a), 3 rangeU32(a, b)
@host export function seq_bounded(seed: u64, kind: i32, a: u64, b: u64, n: i32): i32 {
  const r = seedRng(seed);
  gSeq = [];
  for (let i = 0; i < n; i++) {
    let ok = false;
    if (kind === 0) {
      ok = push64(r.belowU64(a));
    } else if (kind === 1) {
      ok = push64(r.rangeU64(a, b));
    } else if (kind === 2) {
      ok = push32(r.belowU32(a as u32));
    } else {
      ok = push32(r.rangeU32(a as u32, b as u32));
    }
    if (!ok) {
      return -1;
    }
  }
  return n;
}

// wide: rangeI64 when true, rangeI32 (narrowed arguments) when false
@host export function seq_signed(seed: u64, wide: bool, lo: i64, hi: i64, n: i32): i32 {
  const r = seedRng(seed);
  gI64 = [];
  for (let i = 0; i < n; i++) {
    if (wide) {
      const v = r.rangeI64(lo, hi);
      switch (v.kind) {
        case "ok": gI64.push(v.value);
        case "err": return -1;
      }
    } else {
      const v = r.rangeI32(lo as i32, hi as i32);
      switch (v.kind) {
        case "ok": gI64.push(v.value);
        case "err": return -1;
      }
    }
  }
  return n;
}

@host export function count_range(seed: u64, lo: i32, hi: i32, draws: i32): i32 {
  const r = seedRng(seed);
  gCounts = [];
  for (let i = lo; i < hi; i++) { gCounts.push(0); }
  for (let i = 0; i < draws; i++) {
    const v = r.rangeI32(lo, hi);
    switch (v.kind) {
      case "ok": gCounts[v.value - lo] += 1;
      case "err": return -1;
    }
  }
  return gCounts.length;
}

// Counts the 24 orders of [0, 1, 2, 3] (index = Lehmer code).
@host export function shuffle_counts(seed: u64, draws: i32, copy: bool): i32 {
  const r = seedRng(seed);
  gCounts = [];
  for (let i = 0; i < 24; i++) { gCounts.push(0); }
  for (let d = 0; d < draws; d++) {
    let xs: i32[] = [0, 1, 2, 3];
    if (copy) {
      xs = r.shuffled(xs);
    } else {
      r.shuffle(xs);
    }
    let code = 0;
    const fact: i32[] = [6, 2, 1, 1];
    for (let i = 0; i < 4; i++) {
      let smaller = 0;
      for (let j = i + 1; j < 4; j++) {
        if (xs[j] < xs[i]) { smaller++; }
      }
      code += smaller * fact[i];
    }
    gCounts[code] += 1;
  }
  return 24;
}

function isErrI32(r: Result<i32, string>): i32 {
  switch (r.kind) { case "err": return 1; case "ok": return 0; }
}
function isErrI64(r: Result<i64, string>): i32 {
  switch (r.kind) { case "err": return 1; case "ok": return 0; }
}
function isErrU32(r: Result<u32, string>): i32 {
  switch (r.kind) { case "err": return 1; case "ok": return 0; }
}
function isErrU64(r: Result<u64, string>): i32 {
  switch (r.kind) { case "err": return 1; case "ok": return 0; }
}
function isErrF64(r: Result<f64, string>): i32 {
  switch (r.kind) { case "err": return 1; case "ok": return 0; }
}
function isErrBool(r: Result<bool, string>): i32 {
  switch (r.kind) { case "err": return 1; case "ok": return 0; }
}
function isErrBytes(r: Result<u8[], string>): i32 {
  switch (r.kind) { case "err": return 1; case "ok": return 0; }
}
function isErrRng(r: Result<Rng, string>): i32 {
  switch (r.kind) { case "err": return 1; case "ok": return 0; }
}

// Every invalid argument must be an Err. Returns the number of Err results (17).
@host export function all_errors(): i32 {
  const r = seedRng(7u64);
  const zero = 0.0;
  let n = 0;
  n += isErrI32(r.rangeI32(5, 5));
  n += isErrI32(r.rangeI32(6, 5));
  n += isErrI64(r.rangeI64(0i64, 0i64));
  n += isErrI64(r.rangeI64(1i64, -1i64));
  n += isErrU32(r.rangeU32(3u32, 3u32));
  n += isErrU64(r.rangeU64(9u64, 1u64));
  n += isErrF64(r.rangeF64(1.0, 1.0));
  n += isErrF64(r.rangeF64(0.0, 1.0 / zero));
  n += isErrF64(r.rangeF64(zero / zero, 1.0));
  n += isErrU32(r.belowU32(0u32));
  n += isErrU64(r.belowU64(0u64));
  n += isErrI32(r.belowI32(-1));
  n += isErrI64(r.belowI64(0i64));
  n += isErrBool(r.chance(-0.0001));
  n += isErrBool(r.chance(zero / zero));
  n += isErrBytes(r.nextBytes(-1));
  n += isErrRng(fromState(0u64, 0u64, 0u64, 0u64));
  return n;
}

// Fork / split / clone properties. Returns 0 when all hold.
@host export function fork_props(seed: u64): i32 {
  const parent = seedRng(seed);
  const twin = seedRng(seed);
  const child = parent.fork();
  for (let i = 0; i < 4; i++) { twin.nextU64(); }
  if (!parent.state().equals(twin.state())) { return 1; }
  const child2 = parent.split();
  if (child.state().equals(child2.state())) { return 2; }
  const seen: u64[] = [];
  for (let i = 0; i < 200; i++) { seen.push(parent.nextU64()); }
  for (let i = 0; i < 200; i++) {
    const c = child.nextU64();
    for (const s of seen) {
      if (s === c) { return 3; }
    }
  }
  const a = seedRng(seed);
  const b = a.clone();
  b.nextU64();
  if (a.state().equals(b.state())) { return 4; }
  const c2 = seedRng(seed);
  if (!a.state().equals(c2.state())) { return 5; }
  return 0;
}

export function main(log: Log): void {
  log.write(2, "ready");
}
"#;

fn u64v(v: u64) -> Value {
    Value::I64(v as i64)
}

fn seq(p: &mut Prog, n: usize) -> Vec<u64> {
    (0..n).map(|i| int(&p.call("seq_at", &[Value::I32(i as i32)])) as u64).collect()
}

#[test]
fn random_published_vectors_and_reference_ports() {
    let mut p = prog_big(RAND_HARNESS);
    // Published xoshiro256** vector from state (1, 2, 3, 4) (the rand_xoshiro crate's
    // test, generated with the reference C). The line-by-line port must give it too.
    let published: [u64; 10] = [
        11520,
        0,
        1509978240,
        1215971899390074240,
        1216172134540287360,
        607988272756665600,
        16172922978634559625,
        8476171486693032832,
        10595114339597558777,
        2904607092377533576,
    ];
    let mut s = [1u64, 2, 3, 4];
    let port: Vec<u64> = (0..10).map(|_| xoshiro_next(&mut s)).collect();
    assert_eq!(port, published, "reference port");
    p.call("seq_state", &[u64v(1), u64v(2), u64v(3), u64v(4), Value::I32(10)]);
    assert_eq!(seq(&mut p, 10), published, "std/random fromState(1, 2, 3, 4)");

    // Published SplitMix64 vector, seed 1234567 (splitmix64.c).
    let sm_published: [u64; 5] = [
        6457827717110365317,
        3203168211198807973,
        9817491932198370423,
        4593380528125082431,
        16408922859458223821,
    ];
    let mut x = 1234567u64;
    let sm: Vec<u64> = (0..5).map(|_| splitmix_next(&mut x)).collect();
    assert_eq!(sm, sm_published, "splitmix port");
    // seedRng(seed) is xoshiro256** over the first four SplitMix64 outputs.
    let mut st = [sm[0], sm[1], sm[2], sm[3]];
    let want: Vec<u64> = (0..64).map(|_| xoshiro_next(&mut st)).collect();
    p.call("seq_seed", &[u64v(1234567), Value::I32(64)]);
    assert_eq!(seq(&mut p, 64), want, "seedRng(1234567)");

    let mut rng = TRng(fuzz_seed::seed("ba_std2_rand_vec", 0x5eed_7a4d_0000_0001));
    for _ in 0..20 {
        let seed = rng.next();
        let mut st = seeded(seed);
        let want: Vec<u64> = (0..50).map(|_| xoshiro_next(&mut st)).collect();
        p.call("seq_seed", &[u64v(seed), Value::I32(50)]);
        assert_eq!(seq(&mut p, 50), want, "seed {seed:#x}");
    }
    p.finish();
}

#[test]
fn random_engineered_extremes_floats_and_mul128() {
    let mut p = prog_big(RAND_HARNESS);
    let max = state_for_first(u64::MAX);
    let zero = state_for_first(0);
    let args = |s: [u64; 4]| -> Vec<Value> { s.iter().map(|v| u64v(*v)).collect() };
    // nextF64: largest value is 1 - 2^-53, smallest 0.
    let f = int(&p.call("first_f64_bits", &args(max))) as u64;
    assert_eq!(f64::from_bits(f), 1.0 - f64::EPSILON / 2.0);
    assert_eq!(int(&p.call("first_f64_bits", &args(zero))), 0);
    // nextF32: largest value is 1 - 2^-24.
    let f = int(&p.call("first_f32_bits", &args(max))) as u32;
    assert_eq!(f32::from_bits(f), 1.0 - f32::EPSILON / 2.0);
    // rangeF64 never returns hi, also when lo + u * (hi - lo) rounds up to hi.
    let range = |p: &mut Prog, s: [u64; 4], lo: f64, hi: f64| -> f64 {
        let mut a = args(s);
        a.push(Value::F64(lo));
        a.push(Value::F64(hi));
        f64::from_bits(int(&p.call("first_range_f64_bits", &a)) as u64)
    };
    let one_up = f64::from_bits(1.0f64.to_bits() + 1);
    assert_eq!(range(&mut p, max, 1.0, one_up), 1.0);
    let r = range(&mut p, max, -f64::MAX, f64::MAX);
    assert!(r < f64::MAX && r.is_finite(), "{r}");
    assert_eq!(range(&mut p, zero, -f64::MAX, f64::MAX), -f64::MAX);
    let r = range(&mut p, max, -1.0, 0.0);
    assert!(r < 0.0, "{r}");
    let r = range(&mut p, max, 0.1, 0.3);
    assert!((0.1..0.3).contains(&r), "{r}");
    // 128-bit product edges: x = 2^64 - 1 with bound 2^64 - 1 has high word 2^64 - 2.
    for bound in [u64::MAX, u64::MAX - 1, 1u64 << 63, (1u64 << 63) + 1, 3, 1, 0xffff_ffff, 0x1_0000_0001] {
        let mut a = args(max);
        a.push(u64v(bound));
        let got = int(&p.call("first_below_u64", &a)) as u64;
        let mut s = max;
        assert_eq!(got, lemire64(&mut s, bound), "bound {bound:#x}");
    }
    p.finish();
}

#[test]
fn random_bounded_methods_against_u128_lemire() {
    let mut p = prog_big(RAND_HARNESS);
    let mut rng = TRng(fuzz_seed::seed("ba_std2_rand_bounds", 0x5eed_7a4d_0000_0002));
    let n = 40;
    let mut bounds64: Vec<u64> = vec![1, 2, 3, u64::MAX, u64::MAX - 1, 1 << 63, (1 << 63) + 1, (1 << 32) + 1];
    for _ in 0..30 {
        bounds64.push(rng.next() >> rng.below(64));
    }
    for bound in bounds64.into_iter().filter(|b| *b > 0) {
        let seed = rng.next();
        assert_eq!(int(&p.call("seq_bounded", &[u64v(seed), Value::I32(0), u64v(bound), u64v(0), Value::I32(n)])), i64::from(n));
        let mut s = seeded(seed);
        let want: Vec<u64> = (0..n).map(|_| lemire64(&mut s, bound)).collect();
        assert_eq!(seq(&mut p, n as usize), want, "belowU64({bound:#x})");
    }
    for _ in 0..30 {
        let (mut lo, mut hi) = (rng.next() >> rng.below(64), rng.next() >> rng.below(64));
        if lo == hi {
            continue;
        }
        if lo > hi {
            std::mem::swap(&mut lo, &mut hi);
        }
        let seed = rng.next();
        assert_eq!(int(&p.call("seq_bounded", &[u64v(seed), Value::I32(1), u64v(lo), u64v(hi), Value::I32(n)])), i64::from(n));
        let mut s = seeded(seed);
        let want: Vec<u64> = (0..n).map(|_| lo + lemire64(&mut s, hi - lo)).collect();
        assert_eq!(seq(&mut p, n as usize), want, "rangeU64({lo}, {hi})");
    }
    let mut bounds32: Vec<u32> = vec![1, 2, 3, 7, u32::MAX, u32::MAX - 1, (1 << 31) + 1, 1 << 31];
    for _ in 0..20 {
        bounds32.push((rng.next() as u32) >> rng.below(32));
    }
    for bound in bounds32.into_iter().filter(|b| *b > 0) {
        let seed = rng.next();
        assert_eq!(int(&p.call("seq_bounded", &[u64v(seed), Value::I32(2), u64v(u64::from(bound)), u64v(0), Value::I32(n)])), i64::from(n));
        let mut s = seeded(seed);
        let want: Vec<u64> = (0..n).map(|_| u64::from(lemire32(&mut s, bound))).collect();
        assert_eq!(seq(&mut p, n as usize), want, "belowU32({bound})");
    }
    // rangeI64 / rangeI32 against lo + below(hi - lo) in two's complement.
    let mut pairs: Vec<(i64, i64)> = vec![
        (i64::MIN, i64::MAX),
        (i64::MIN, 0),
        (i64::MIN, i64::MIN + 1),
        (-1, 0),
        (-3, 2),
        (i64::MAX - 1, i64::MAX),
        (-5, -2),
        (i64::MIN, -1),
        (-1, i64::MAX),
        (0, 1),
    ];
    for _ in 0..30 {
        let (mut a, mut b) = (rng.next() as i64 >> rng.below(64), rng.next() as i64 >> rng.below(64));
        if a == b {
            continue;
        }
        if a > b {
            std::mem::swap(&mut a, &mut b);
        }
        pairs.push((a, b));
    }
    for (lo, hi) in pairs {
        let seed = rng.next();
        assert_eq!(int(&p.call("seq_signed", &[u64v(seed), Value::I32(1), Value::I64(lo), Value::I64(hi), Value::I32(n)])), i64::from(n));
        let mut s = seeded(seed);
        let span = hi.wrapping_sub(lo) as u64;
        for i in 0..n {
            let want = lo.wrapping_add(lemire64(&mut s, span) as i64);
            let got = int(&p.call("i64_at", &[Value::I32(i)]));
            assert_eq!(got, want, "rangeI64({lo}, {hi}) draw {i}");
            assert!(got >= lo && got < hi);
        }
        let lo32 = lo.clamp(i64::from(i32::MIN), i64::from(i32::MAX));
        let hi32 = hi.clamp(i64::from(i32::MIN), i64::from(i32::MAX));
        if lo32 < hi32 {
            assert_eq!(int(&p.call("seq_signed", &[u64v(seed), Value::I32(0), Value::I64(lo32), Value::I64(hi32), Value::I32(n)])), i64::from(n));
            let mut s = seeded(seed);
            let span = (hi32 - lo32) as u32;
            for i in 0..n {
                let want = lo32 + i64::from(lemire32(&mut s, span));
                assert_eq!(int(&p.call("i64_at", &[Value::I32(i)])), want, "rangeI32({lo32}, {hi32}) draw {i}");
            }
        }
    }
    assert_eq!(int(&p.call("all_errors", &[])), 17);
    p.finish();
}

/// The threshold `t = (2^w - bound) mod bound` and the rejection loop, at 8-bit width
/// and exhaustively over every input: each output value gets exactly the same number
/// of accepted inputs. (Proves the algorithm shape the 32/64-bit code uses.)
#[test]
fn random_lemire_shape_is_exactly_uniform_at_8_bits() {
    for bound in 1u16..=255 {
        let t = (256 - bound) % bound;
        let mut counts = vec![0u32; bound as usize];
        for x in 0u16..256 {
            let m = x * bound;
            if (m & 0xff) < t {
                continue;
            }
            counts[(m >> 8) as usize] += 1;
        }
        let c0 = counts[0];
        assert!(counts.iter().all(|c| *c == c0), "bound {bound}: {counts:?}");
        assert_eq!(c0 * u32::from(bound), 256 - u32::from(t));
    }
}

fn chi2(counts: &[i64], expected: f64) -> f64 {
    counts.iter().map(|c| (*c as f64 - expected).powi(2) / expected).sum()
}

#[test]
fn random_counting_small_ranges_and_shuffle_uniformity() {
    let mut p = prog_big(RAND_HARNESS);
    // Chi-squared limits at p ~ 1e-4 for k - 1 degrees of freedom.
    for (lo, hi, draws, limit) in [(-3, 2, 50_000, 23.5), (0, 3, 30_000, 18.5), (-7, 0, 70_000, 27.9), (i32::MAX - 6, i32::MAX, 60_000, 25.8)] {
        let k = int(&p.call("count_range", &[u64v(0x1234_5678u64.wrapping_add(lo as u64)), Value::I32(lo), Value::I32(hi), Value::I32(draws)]));
        assert_eq!(k, i64::from(hi - lo));
        let counts: Vec<i64> = (0..k).map(|i| int(&p.call("count_at", &[Value::I32(i as i32)]))).collect();
        assert_eq!(counts.iter().sum::<i64>(), i64::from(draws));
        let x = chi2(&counts, f64::from(draws) / k as f64);
        assert!(x < limit, "range [{lo}, {hi}) chi2 {x}: {counts:?}");
    }
    for copy in [false, true] {
        let draws = 48_000;
        p.call("shuffle_counts", &[u64v(0xabc + u64::from(copy)), Value::I32(draws), Value::I32(i32::from(copy))]);
        let counts: Vec<i64> = (0..24).map(|i| int(&p.call("count_at", &[Value::I32(i)]))).collect();
        assert!(counts.iter().all(|c| *c > 0), "{counts:?}");
        let x = chi2(&counts, f64::from(draws) / 24.0);
        // 23 degrees of freedom, p ~ 1e-4: 52.6.
        assert!(x < 52.6, "shuffle copy={copy} chi2 {x}: {counts:?}");
    }
    for seed in [0u64, 1, 42, u64::MAX] {
        assert_eq!(int(&p.call("fork_props", &[u64v(seed)])), 0, "seed {seed}");
    }
    p.finish();
}
