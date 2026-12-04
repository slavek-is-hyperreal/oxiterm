//! End-to-end tests, boundary checks, differential oracle tests (against an independent Rust DFA
//! reference and `std-preview/csv`), hostile inputs, and linear-fuel verification for `std/csv`.
#![allow(clippy::all, clippy::pedantic)]

mod common;
#[path = "../../../testsupport/fuzz_seed.rs"]
mod fuzz_seed;

use common::{interfaces, run_log, test_runtime, test_target, Prog};
use oxiscript_check::MapLoader;
use oxiscript_lower::{compile_program, Options};
use oxiscript_runtime::{Limits, Value};
use std::collections::BTreeMap;

// -----------------------------------------------------------------------------
// Independent Rust reference implementation: explicit byte-level finite-state
// machine (DFA), deliberately distinct from `std/csv`'s slice/cursor scanner.
// -----------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum RefSkip {
    None,
    Simple,
    Greedy,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum RefNewline {
    Auto,
    CrLf,
    Lf,
    Cr,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum RefErrCode {
    InvalidOptions,
    InvalidUtf8,
    UnterminatedQuote,
    UnexpectedQuote,
    UnexpectedCharAfterQuote,
    DuplicateHeader,
    FieldCountMismatch,
}

impl RefErrCode {
    fn as_tag(self) -> &'static str {
        match self {
            RefErrCode::InvalidOptions => "InvalidOptions",
            RefErrCode::InvalidUtf8 => "InvalidUtf8",
            RefErrCode::UnterminatedQuote => "UnterminatedQuote",
            RefErrCode::UnexpectedQuote => "UnexpectedQuote",
            RefErrCode::UnexpectedCharAfterQuote => "UnexpectedCharAfterQuote",
            RefErrCode::DuplicateHeader => "DuplicateHeader",
            RefErrCode::FieldCountMismatch => "FieldCountMismatch",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RefError {
    code: RefErrCode,
    line: usize,
    column: usize,
    offset: usize,
}

#[derive(Clone)]
struct RefParseOpts {
    delimiter: String,
    quote_char: String,
    skip_empty: RefSkip,
    newline: RefNewline,
    trim_fields: bool,
    strict_columns: bool,
    strip_bom: bool,
    comment: String,
}

impl Default for RefParseOpts {
    fn default() -> Self {
        Self {
            delimiter: ",".to_string(),
            quote_char: "\"".to_string(),
            skip_empty: RefSkip::None,
            newline: RefNewline::Auto,
            trim_fields: false,
            strict_columns: false,
            strip_bom: true,
            comment: String::new(),
        }
    }
}

#[derive(Clone)]
struct RefFormatOpts {
    delimiter: String,
    quote_char: String,
    newline: RefNewline,
    quote_all: bool,
    skip_empty: RefSkip,
    comment: String,
}

impl Default for RefFormatOpts {
    fn default() -> Self {
        Self {
            delimiter: ",".to_string(),
            quote_char: "\"".to_string(),
            newline: RefNewline::CrLf,
            quote_all: false,
            skip_empty: RefSkip::None,
            comment: String::new(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DfaState {
    RecordStart,
    FieldStart,
    InUnquoted,
    InQuoted {
        open_line: usize,
        open_col: usize,
        open_offset: usize,
    },
    AfterClosingQuote,
    InComment,
}

fn ref_overlap(a: &str, b: &str) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

/// Delimiter/quote conflict (BA 8.Std2 wave 1, CSV-2): containment, or a suffix of
/// one equal to a prefix of the other.
fn ref_conflict(a: &str, b: &str) -> bool {
    let (x, y) = (a.as_bytes(), b.as_bytes());
    let sp = |p: &[u8], q: &[u8]| (1..=p.len().min(q.len())).any(|k| p[p.len() - k..] == q[..k]);
    a.contains(b) || b.contains(a) || sp(x, y) || sp(y, x)
}

/// A quote that begins with its own suffix cannot be escaped by doubling (CSV-2).
fn ref_has_border(q: &str) -> bool {
    let b = q.as_bytes();
    (1..b.len()).any(|k| b[..k] == b[b.len() - k..])
}

/// In `Lf` mode the LF of a CR LF ends the record (CSV-1): a data CR consumes one byte.
fn ref_data_cr_step(bytes: &[u8], i: usize, mode: RefNewline) -> (usize, bool) {
    let crlf = i + 1 < bytes.len() && bytes[i + 1] == b'\n';
    if crlf && mode == RefNewline::Lf {
        (1, false)
    } else {
        (if crlf { 2 } else { 1 }, true)
    }
}

fn ref_validate_parse(opts: &RefParseOpts) -> Result<(), RefError> {
    if opts.delimiter.is_empty() || opts.delimiter.contains(['\r', '\n']) {
        return Err(RefError {
            code: RefErrCode::InvalidOptions,
            line: 0,
            column: 0,
            offset: 0,
        });
    }
    if !opts.quote_char.is_empty()
        && (opts.quote_char.contains(['\r', '\n'])
            || ref_conflict(&opts.delimiter, &opts.quote_char)
            || ref_has_border(&opts.quote_char))
    {
        return Err(RefError {
            code: RefErrCode::InvalidOptions,
            line: 0,
            column: 0,
            offset: 0,
        });
    }
    if !opts.comment.is_empty()
        && (opts.comment.contains(['\r', '\n'])
            || ref_overlap(&opts.delimiter, &opts.comment)
            || (!opts.quote_char.is_empty() && ref_overlap(&opts.quote_char, &opts.comment)))
    {
        return Err(RefError {
            code: RefErrCode::InvalidOptions,
            line: 0,
            column: 0,
            offset: 0,
        });
    }
    Ok(())
}

fn ref_match_nl(bytes: &[u8], i: usize, mode: RefNewline) -> usize {
    match mode {
        RefNewline::Auto => {
            if bytes[i] == b'\r' {
                if i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                    2
                } else {
                    1
                }
            } else if bytes[i] == b'\n' {
                1
            } else {
                0
            }
        }
        RefNewline::CrLf => {
            if i + 1 < bytes.len() && bytes[i] == b'\r' && bytes[i + 1] == b'\n' {
                2
            } else {
                0
            }
        }
        RefNewline::Lf => usize::from(bytes[i] == b'\n'),
        RefNewline::Cr => usize::from(bytes[i] == b'\r'),
    }
}

fn ref_trim_ascii_field(s: String) -> String {
    s.trim_matches(|c| c == ' ' || c == '\t').to_string()
}

fn ref_should_skip(row: &[String], mode: RefSkip) -> bool {
    match mode {
        RefSkip::None => false,
        RefSkip::Simple => row.is_empty() || (row.len() == 1 && row[0].is_empty()),
        RefSkip::Greedy => row
            .iter()
            .all(|c| c.bytes().all(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n' | 0x0b | 0x0c))),
    }
}

#[derive(Clone, Debug)]
struct RefParsedMeta {
    rows: Vec<Vec<String>>,
    row_starts: Vec<(usize, usize, usize)>,
    header_cell_starts: Vec<(usize, usize, usize)>,
}

fn ref_parse_dfa(input: &str, opts: &RefParseOpts) -> Result<RefParsedMeta, RefError> {
    ref_validate_parse(opts)?;
    let bytes = input.as_bytes();
    let delim = opts.delimiter.as_bytes();
    let quote = opts.quote_char.as_bytes();
    let comment = opts.comment.as_bytes();

    let mut i = 0usize;
    let mut line = 1usize;
    let mut line_start = 0usize;
    if opts.strip_bom && bytes.starts_with(&[0xef, 0xbb, 0xbf]) {
        i = 3;
        line_start = 3;
    }

    let mut state = DfaState::RecordStart;
    let mut field_buf: Vec<u8> = Vec::new();
    let mut cur_row: Vec<String> = Vec::new();
    let mut cur_row_pos = (line, 1usize, i);
    let mut cur_cells_pos: Vec<(usize, usize, usize)> = Vec::new();
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row_starts: Vec<(usize, usize, usize)> = Vec::new();
    let mut header_cell_starts: Vec<(usize, usize, usize)> = Vec::new();
    let mut expected_cols: Option<usize> = None;

    let finalize_field = |buf: &mut Vec<u8>, trim: bool| -> String {
        let s = String::from_utf8(std::mem::take(buf)).expect("valid utf-8 slice");
        if trim {
            ref_trim_ascii_field(s)
        } else {
            s
        }
    };

    let push_row = |row: Vec<String>,
                    rpos: (usize, usize, usize),
                    cpos: Vec<(usize, usize, usize)>,
                    rows: &mut Vec<Vec<String>>,
                    row_starts: &mut Vec<(usize, usize, usize)>,
                    header_cell_starts: &mut Vec<(usize, usize, usize)>,
                    expected_cols: &mut Option<usize>|
     -> Result<(), RefError> {
        if !ref_should_skip(&row, opts.skip_empty) {
            if let Some(exp) = *expected_cols {
                if row.len() != exp {
                    return Err(RefError {
                        code: RefErrCode::FieldCountMismatch,
                        line: rpos.0,
                        column: rpos.1,
                        offset: rpos.2,
                    });
                }
            } else if opts.strict_columns {
                *expected_cols = Some(row.len());
            }
            if rows.is_empty() {
                *header_cell_starts = cpos;
            }
            rows.push(row);
            row_starts.push(rpos);
        }
        Ok(())
    };

    while i < bytes.len() {
        let col = i - line_start + 1;
        match state {
            DfaState::RecordStart => {
                if !comment.is_empty() && bytes[i..].starts_with(comment) {
                    i += comment.len();
                    state = DfaState::InComment;
                    continue;
                }
                cur_row_pos = (line, col, i);
                cur_cells_pos.clear();
                state = DfaState::FieldStart;
            }
            DfaState::InComment => {
                let nl = ref_match_nl(bytes, i, opts.newline);
                if nl > 0 {
                    i += nl;
                    line += 1;
                    line_start = i;
                    state = DfaState::RecordStart;
                } else if bytes[i] == b'\r' {
                    let (step, counts) = ref_data_cr_step(bytes, i, opts.newline);
                    i += step;
                    if counts {
                        line += 1;
                        line_start = i;
                    }
                } else if bytes[i] == b'\n' {
                    i += 1;
                    line += 1;
                    line_start = i;
                } else {
                    i += 1;
                }
            }
            DfaState::FieldStart => {
                cur_cells_pos.push((line, col, i));
                if !quote.is_empty() && bytes[i..].starts_with(quote) {
                    state = DfaState::InQuoted {
                        open_line: line,
                        open_col: col,
                        open_offset: i,
                    };
                    i += quote.len();
                } else {
                    state = DfaState::InUnquoted;
                }
            }
            DfaState::InUnquoted => {
                if bytes[i..].starts_with(delim) {
                    cur_row.push(finalize_field(&mut field_buf, opts.trim_fields));
                    i += delim.len();
                    state = DfaState::FieldStart;
                } else {
                    let nl = ref_match_nl(bytes, i, opts.newline);
                    if nl > 0 {
                        cur_row.push(finalize_field(&mut field_buf, opts.trim_fields));
                        i += nl;
                        line += 1;
                        line_start = i;
                        push_row(
                            std::mem::take(&mut cur_row),
                            cur_row_pos,
                            std::mem::take(&mut cur_cells_pos),
                            &mut rows,
                            &mut row_starts,
                            &mut header_cell_starts,
                            &mut expected_cols,
                        )?;
                        state = DfaState::RecordStart;
                    } else if !quote.is_empty() && bytes[i..].starts_with(quote) {
                        return Err(RefError {
                            code: RefErrCode::UnexpectedQuote,
                            line,
                            column: col,
                            offset: i,
                        });
                    } else if bytes[i] == b'\r' {
                        let (step, counts) = ref_data_cr_step(bytes, i, opts.newline);
                        field_buf.extend_from_slice(&bytes[i..i + step]);
                        i += step;
                        if counts {
                            line += 1;
                            line_start = i;
                        }
                    } else if bytes[i] == b'\n' {
                        field_buf.push(b'\n');
                        i += 1;
                        line += 1;
                        line_start = i;
                    } else {
                        field_buf.push(bytes[i]);
                        i += 1;
                    }
                }
            }
            DfaState::InQuoted {
                open_line,
                open_col,
                open_offset,
            } => {
                if bytes[i..].starts_with(quote) {
                    if bytes[i + quote.len()..].starts_with(quote) {
                        field_buf.extend_from_slice(quote);
                        i += quote.len() * 2;
                    } else {
                        i += quote.len();
                        state = DfaState::AfterClosingQuote;
                    }
                } else if bytes[i] == b'\r' {
                    let step = if i + 1 < bytes.len() && bytes[i + 1] == b'\n' { 2 } else { 1 };
                    field_buf.extend_from_slice(&bytes[i..i + step]);
                    i += step;
                    line += 1;
                    line_start = i;
                } else if bytes[i] == b'\n' {
                    field_buf.push(b'\n');
                    i += 1;
                    line += 1;
                    line_start = i;
                } else {
                    field_buf.push(bytes[i]);
                    i += 1;
                }
                let _ = (open_line, open_col, open_offset);
            }
            DfaState::AfterClosingQuote => {
                if bytes[i..].starts_with(delim) {
                    cur_row.push(finalize_field(&mut field_buf, opts.trim_fields));
                    i += delim.len();
                    state = DfaState::FieldStart;
                } else {
                    let nl = ref_match_nl(bytes, i, opts.newline);
                    if nl > 0 {
                        cur_row.push(finalize_field(&mut field_buf, opts.trim_fields));
                        i += nl;
                        line += 1;
                        line_start = i;
                        push_row(
                            std::mem::take(&mut cur_row),
                            cur_row_pos,
                            std::mem::take(&mut cur_cells_pos),
                            &mut rows,
                            &mut row_starts,
                            &mut header_cell_starts,
                            &mut expected_cols,
                        )?;
                        state = DfaState::RecordStart;
                    } else {
                        return Err(RefError {
                            code: RefErrCode::UnexpectedCharAfterQuote,
                            line,
                            column: col,
                            offset: i,
                        });
                    }
                }
            }
        }
    }

    match state {
        DfaState::RecordStart | DfaState::InComment => {}
        DfaState::FieldStart => {
            cur_cells_pos.push((line, i - line_start + 1, i));
            cur_row.push(finalize_field(&mut field_buf, opts.trim_fields));
            push_row(
                cur_row,
                cur_row_pos,
                cur_cells_pos,
                &mut rows,
                &mut row_starts,
                &mut header_cell_starts,
                &mut expected_cols,
            )?;
        }
        DfaState::InUnquoted | DfaState::AfterClosingQuote => {
            cur_row.push(finalize_field(&mut field_buf, opts.trim_fields));
            push_row(
                cur_row,
                cur_row_pos,
                cur_cells_pos,
                &mut rows,
                &mut row_starts,
                &mut header_cell_starts,
                &mut expected_cols,
            )?;
        }
        DfaState::InQuoted {
            open_line,
            open_col,
            open_offset,
        } => {
            return Err(RefError {
                code: RefErrCode::UnterminatedQuote,
                line: open_line,
                column: open_col,
                offset: open_offset,
            });
        }
    }

    Ok(RefParsedMeta {
        rows,
        row_starts,
        header_cell_starts,
    })
}

fn ref_parse_table(
    input: &str,
    opts: &RefParseOpts,
) -> Result<(Vec<String>, Vec<BTreeMap<String, String>>), RefError> {
    let meta = ref_parse_dfa(input, opts)?;
    if meta.rows.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    let headers = meta.rows[0].clone();
    let mut seen = std::collections::HashSet::new();
    for (idx, h) in headers.iter().enumerate() {
        if !seen.insert(h.clone()) {
            let p = meta.header_cell_starts[idx];
            return Err(RefError {
                code: RefErrCode::DuplicateHeader,
                line: p.0,
                column: p.1,
                offset: p.2,
            });
        }
    }
    let mut out = Vec::new();
    for (r_idx, row) in meta.rows.iter().enumerate().skip(1) {
        if row.len() != headers.len() {
            let p = meta.row_starts[r_idx];
            return Err(RefError {
                code: RefErrCode::FieldCountMismatch,
                line: p.0,
                column: p.1,
                offset: p.2,
            });
        }
        let mut map = BTreeMap::new();
        for (c_idx, h) in headers.iter().enumerate() {
            map.insert(h.clone(), row[c_idx].clone());
        }
        out.push(map);
    }
    Ok((headers, out))
}

fn ref_unparse(rows: &[Vec<String>], opts: &RefFormatOpts) -> Result<String, RefError> {
    if opts.delimiter.is_empty() || opts.delimiter.contains(['\r', '\n']) {
        return Err(RefError {
            code: RefErrCode::InvalidOptions,
            line: 0,
            column: 0,
            offset: 0,
        });
    }
    if !opts.quote_char.is_empty() {
        if opts.quote_char.contains(['\r', '\n'])
            || ref_conflict(&opts.delimiter, &opts.quote_char)
            || ref_has_border(&opts.quote_char)
        {
            return Err(RefError {
                code: RefErrCode::InvalidOptions,
                line: 0,
                column: 0,
                offset: 0,
            });
        }
    } else if opts.quote_all {
        return Err(RefError {
            code: RefErrCode::InvalidOptions,
            line: 0,
            column: 0,
            offset: 0,
        });
    }

    let kept: Vec<&Vec<String>> = rows
        .iter()
        .filter(|r| !ref_should_skip(r, opts.skip_empty))
        .collect();
    if kept.is_empty() {
        return Ok(String::new());
    }
    let nl = match opts.newline {
        RefNewline::Auto | RefNewline::CrLf => "\r\n",
        RefNewline::Lf => "\n",
        RefNewline::Cr => "\r",
    };

    let mut out = String::new();
    for (r_idx, row) in kept.iter().enumerate() {
        if r_idx > 0 {
            out.push_str(nl);
        }
        let force_empty_last = r_idx + 1 == kept.len() && row.len() == 1 && row[0].is_empty();
        // CSV-3: quote the first cell when the record text would start with the
        // comment prefix (decided on the unquoted text).
        let unquoted_text = row.join(&opts.delimiter);
        let comment_guard = !opts.comment.is_empty() && unquoted_text.starts_with(&opts.comment);
        for (c_idx, cell) in row.iter().enumerate() {
            if c_idx > 0 {
                out.push_str(&opts.delimiter);
            }
            let bordered = opts.delimiter.len() > 1
                && c_idx + 1 < row.len()
                && !cell.is_empty()
                && format!("{cell}{}", opts.delimiter).find(&opts.delimiter).unwrap() < cell.len();
            let forced = force_empty_last
                || (c_idx == 0 && (comment_guard || (r_idx == 0 && cell.starts_with('\u{feff}'))))
                || bordered;
            let has_special = cell.contains(['\r', '\n'])
                || cell.contains(&opts.delimiter)
                || (!opts.quote_char.is_empty() && cell.contains(&opts.quote_char));
            if opts.quote_char.is_empty() {
                if has_special || forced {
                    return Err(RefError {
                        code: RefErrCode::InvalidOptions,
                        line: 0,
                        column: 0,
                        offset: 0,
                    });
                }
                out.push_str(cell);
            } else if opts.quote_all || forced || has_special {
                out.push_str(&opts.quote_char);
                let doubled = format!("{}{}", opts.quote_char, opts.quote_char);
                out.push_str(&cell.replace(&opts.quote_char, &doubled));
                out.push_str(&opts.quote_char);
            } else {
                out.push_str(cell);
            }
        }
    }
    Ok(out)
}

// -----------------------------------------------------------------------------
// Unit & integration tests (Linked + Stub parity via `run_log`)
// -----------------------------------------------------------------------------

#[test]
fn rfc4180_parsing_and_dialect_options() {
    let src = r##"
import { Log } from "host:log";
import { join } from "std/array";
import {
  parse,
  parseOptions,
  detectDelimiter,
  CsvNewline,
  SkipEmptyLines,
} from "std/csv";

function fmtRows(rows: string[][]): string {
  const out: string[] = [];
  for (const r of rows) {
    out.push("[" + join(r, "|") + "]");
  }
  return join(out, ";");
}

function showParse(input: string, delim: string = ",", quote: string = "\"", skip: SkipEmptyLines = SkipEmptyLines.None, nl: CsvNewline = CsvNewline.Auto, trimF: bool = false, strict: bool = false, bom: bool = true, comment: string = ""): string {
  const r = parse(input, parseOptions(delim, quote, skip, nl, trimF, strict, bom, comment));
  switch (r.kind) {
    case "ok":
      return `OK:${fmtRows(r.value)}`;
    case "err":
      return `ERR:${r.error.line}:${r.error.column}:${r.error.offset}`;
  }
}

export function main(log: Log): void {
  // Empty, BOM, trailing newline, trailing delimiter
  log.write(2, showParse(""));
  log.write(2, showParse("\u{feff}"));
  log.write(2, showParse("\u{feff}a,b\n1,2\n"));
  log.write(2, showParse("\u{feff}a,b", ",", "\"", SkipEmptyLines.None, CsvNewline.Auto, false, false, false));
  log.write(2, showParse("a,b\r\n1,2\r\n"));
  log.write(2, showParse("a,b\n\n"));
  log.write(2, showParse("\n"));
  log.write(2, showParse("a,b,"));

  // Delimiters: comma, tab, semicolon, pipe, multi-byte UTF-8
  log.write(2, showParse("a\tb\tc\n1\t2\t3", "\t"));
  log.write(2, showParse("a;b;c\r1;2;3", ";"));
  log.write(2, showParse("a·b\n1·2", "·"));

  // Quotes, doubled quotes, embedded newlines, custom quote char, disabled quotes
  log.write(2, showParse("\"a,b\",\"c\"\"d\",\"e\r\nf\"\r\n\"\",\"\"\"\""));
  log.write(2, showParse("'a;b';'c''d'", ";", "'"));
  log.write(2, showParse("a\"b,c", ",", ""));

  // Mixed newlines in Auto vs explicit CrLf/Lf/Cr
  log.write(2, showParse("a,b\r\nc,d\ne,f\rg,h"));
  log.write(2, showParse("a,b\rc,d\ne,f", ",", "\"", SkipEmptyLines.None, CsvNewline.Lf));

  // SkipEmptyLines: None, Simple, Greedy
  log.write(2, showParse("a,b\n\n  \t \nc,d\n", ",", "\"", SkipEmptyLines.Simple));
  log.write(2, showParse("a,b\n\n  \t \n , \nc,d\n", ",", "\"", SkipEmptyLines.Greedy));

  // trimFields & comments
  log.write(2, showParse(" a , b \n# skip me\nc,d\n# tail", ",", "\"", SkipEmptyLines.None, CsvNewline.Auto, true, false, true, "#"));
  log.write(2, showParse("\" b \",\" c \"", ",", "\"", SkipEmptyLines.None, CsvNewline.Auto, true));

  // detectDelimiter (ignoring quoted delimiters, fallback to comma)
  log.write(2, `${detectDelimiter("a;b;c\n\"1,2,3\";4;5")}|${detectDelimiter("a\tb\n1\t2")}|${detectDelimiter("single\ncol")}`);
}
"##;
    run_log(
        src,
        &[
            "OK:",
            "OK:",
            "OK:[a|b];[1|2]",
            "OK:[\\u{feff}a|b]",
            "OK:[a|b];[1|2]",
            "OK:[a|b];[]",
            "OK:[]",
            "OK:[a|b|]",
            "OK:[a|b|c];[1|2|3]",
            "OK:[a|b|c];[1|2|3]",
            "OK:[a|b];[1|2]",
            "OK:[a,b|c\"d|e\\x0d\\x0af];[|\"]",
            "OK:[a;b|c'd]",
            "OK:[a\"b|c]",
            "OK:[a|b];[c|d];[e|f];[g|h]",
            "OK:[a|b\\x0dc|d];[e|f]",
            "OK:[a|b];[  \\x09 ];[c|d]",
            "OK:[a|b];[c|d]",
            "OK:[a|b];[c|d]",
            "OK:[b|c]",
            ";|\\x09|,",
        ],
    );
}

#[test]
fn table_headers_and_unparse_roundtrip() {
    let src = r#"
import { Log } from "host:log";
import {
  parse,
  parseTable,
  unparse,
  unparseTable,
  parseOptions,
  formatOptions,
  CsvNewline,
  SkipEmptyLines,
  CsvTable,
} from "std/csv";

export function main(log: Log): void {
  // Empty and header-only tables
  const tEmpty = parseTable("");
  const tHeadOnly = parseTable("col1,col2\n");
  switch (tEmpty.kind) {
    case "ok":
      log.write(2, `empty=${tEmpty.value.headers.length},${tEmpty.value.rows.length}`);
    case "err":
      log.write(2, "err");
  }
  switch (tHeadOnly.kind) {
    case "ok":
      log.write(2, `head=${tHeadOnly.value.headers.length}:${tHeadOnly.value.rows.length}`);
    case "err":
      log.write(2, "err");
  }

  // Leading blank line skipped before header + UTF-8 keys/values
  const tRes = parseTable(
    "\n\nimię;opis\nAla;\"kot;pies\"\nJan;\"\"\"hej\"\"\"\n",
    parseOptions(";", "\"", SkipEmptyLines.Simple),
  );
  switch (tRes.kind) {
    case "err":
      log.write(2, "err");
    case "ok": {
      const t = tRes.value;
      log.write(2, `rows=${t.rows.length}|0=${t.rows[0].get("imię") ?? ""}:${t.rows[0].get("opis") ?? ""}|1=${t.rows[1].get("opis") ?? ""}`);
      const ser = unparseTable(t, formatOptions(";", "\"", CsvNewline.Lf));
      switch (ser.kind) {
        case "err":
          log.write(2, "ser_err");
        case "ok":
          log.write(2, `ser=${ser.value}`);
      }
      const noHdr = unparseTable(t, formatOptions(",", "\"", CsvNewline.Lf), false);
      switch (noHdr.kind) {
        case "err":
          log.write(2, "err");
        case "ok":
          log.write(2, `nohdr=${noHdr.value}`);
      }
    }
  }

  // Single-empty-field round-trip and quoteAll
  for (const label of ["single_empty", "trailing_empty", "quote_all"]) {
    const rows = label === "single_empty" ? [[""]] : (label === "trailing_empty" ? [["a"], [""]] : [["a", "b"], ["1", "2"]]);
    const opts = label === "quote_all" ? formatOptions(",", "\"", CsvNewline.Lf, true) : formatOptions(",", "\"", CsvNewline.Lf);
    const u = unparse(rows, opts);
    switch (u.kind) {
      case "err":
        log.write(2, "u_err");
      case "ok": {
        const back = parse(u.value);
        switch (back.kind) {
          case "err":
            log.write(2, "p_err");
          case "ok":
            log.write(2, `${label}=${u.value}=>${back.value.length}:${back.value[0].length}`);
        }
      }
    }
  }

  // toFormatOptions round-trip
  const po = parseOptions("\t", "'", SkipEmptyLines.None, CsvNewline.Lf);
  const fo = po.toFormatOptions();
  const r2 = unparse([["a\tb", "c'd"]], fo);
  switch (r2.kind) {
    case "ok":
      log.write(2, `tofmt=${r2.value}`);
    case "err":
      log.write(2, "err");
  }
}
"#;
    run_log(
        src,
        &[
            "empty=0,0",
            "head=2:0",
            "rows=2|0=Ala:kot;pies|1=\"hej\"",
            "ser=imię;opis\\x0aAla;\"kot;pies\"\\x0aJan;\"\"\"hej\"\"\"",
            "nohdr=Ala,kot;pies\\x0aJan,\"\"\"hej\"\"\"",
            "single_empty=\"\"=>1:1",
            "trailing_empty=a\\x0a\"\"=>2:1",
            "quote_all=\"a\",\"b\"\\x0a\"1\",\"2\"=>2:2",
            "tofmt='a\\x09b'\\x09'c''d'",
        ],
    );
}

#[test]
fn error_positions_byte_columns_utf8_and_invalid_options() {
    let src = r#"
import { Log } from "host:log";
import {
  parse,
  parseBytes,
  parseTable,
  parseTableBytes,
  unparse,
  unparseTable,
  parseOptions,
  formatOptions,
  CsvError,
  CsvErrorCode,
  CsvNewline,
  SkipEmptyLines,
} from "std/csv";

function errTag(c: CsvErrorCode): string {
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

function fmtErr(e: CsvError): string {
  return `${errTag(e.code)}@${e.line}:${e.column}:${e.offset}`;
}

export function main(log: Log): void {
  // 1. Unterminated quote with multi-byte UTF-8 before it on line 2
  const r1 = parse("a,b\ną,\"unclosed\nline3");
  switch (r1.kind) {
    case "ok": log.write(2, "unexpected_ok");
    case "err": log.write(2, fmtErr(r1.error));
  }

  // 2. Unexpected quote in unquoted field (ą is 2 bytes, b is 1 byte -> col 4, offset 3)
  const r2 = parse("ąb\"c,d");
  switch (r2.kind) {
    case "ok": log.write(2, "unexpected_ok");
    case "err": log.write(2, fmtErr(r2.error));
  }

  // 3. Trailing char after closing quote
  const r3 = parse("\"ok\",x\n\"bad\"y,z");
  switch (r3.kind) {
    case "ok": log.write(2, "unexpected_ok");
    case "err": log.write(2, fmtErr(r3.error));
  }

  // 4. Duplicate header position
  const r4 = parseTable("id,name,id\n1,a,2");
  switch (r4.kind) {
    case "ok": log.write(2, "unexpected_ok");
    case "err": log.write(2, fmtErr(r4.error));
  }

  // 5. FieldCountMismatch in parseTable and strict parse
  const r5 = parseTable("a,b\n1");
  switch (r5.kind) {
    case "ok": log.write(2, "unexpected_ok");
    case "err": log.write(2, fmtErr(r5.error));
  }
  const r6 = parse("a,b\n1,2,3", parseOptions(",", "\"", SkipEmptyLines.None, CsvNewline.Auto, false, true));
  switch (r6.kind) {
    case "ok": log.write(2, "unexpected_ok");
    case "err": log.write(2, fmtErr(r6.error));
  }

  // 6. Invalid options
  const bad1 = parse("a", parseOptions(""));
  const bad2 = parse("a", parseOptions("\n"));
  const bad3 = parse("a", parseOptions(",", ","));
  const bad4 = unparse([["a,b"]], formatOptions(",", ""));
  const bad5 = unparse([["a"]], formatOptions(",", "", CsvNewline.Lf, true));
  const bad6 = unparseTable({ headers: [], rows: [] }); // valid empty
  for (const r of [bad1, bad2, bad3]) {
    switch (r.kind) {
      case "ok": log.write(2, "bad_ok");
      case "err": log.write(2, fmtErr(r.error));
    }
  }
  for (const r of [bad4, bad5]) {
    switch (r.kind) {
      case "ok": log.write(2, "bad_ok");
      case "err": log.write(2, fmtErr(r.error));
    }
  }
  switch (bad6.kind) {
    case "ok": log.write(2, `empty_tbl='${bad6.value}'`);
    case "err": log.write(2, "bad_err");
  }

  // 7. Invalid UTF-8 bytes in parseBytes / parseTableBytes (line 2 after 2-byte 'ą' + ',')
  const badBytes: u8[] = [97u8, 44u8, 98u8, 10u8, 0xc4u8, 0x85u8, 44u8, 0xffu8];
  const rb1 = parseBytes(badBytes);
  const rb2 = parseTableBytes([0xedu8, 0xa0u8, 0x80u8]);
  switch (rb1.kind) {
    case "ok": log.write(2, "bad_ok");
    case "err": log.write(2, fmtErr(rb1.error));
  }
  switch (rb2.kind) {
    case "ok": log.write(2, "bad_ok");
    case "err": log.write(2, fmtErr(rb2.error));
  }
}
"#;
    run_log(
        src,
        &[
            "UnterminatedQuote@2:4:7",
            "UnexpectedQuote@1:4:3",
            "UnexpectedCharAfterQuote@2:6:12",
            "DuplicateHeader@1:9:8",
            "FieldCountMismatch@2:1:4",
            "FieldCountMismatch@2:1:4",
            "InvalidOptions@0:0:0",
            "InvalidOptions@0:0:0",
            "InvalidOptions@0:0:0",
            "InvalidOptions@0:0:0",
            "InvalidOptions@0:0:0",
            "empty_tbl=''",
            "InvalidUtf8@2:4:7",
            "InvalidUtf8@1:1:0",
        ],
    );
}

// -----------------------------------------------------------------------------
// Differential fuzzing against the independent Rust DFA reference
// -----------------------------------------------------------------------------

const HARNESS_OXS: &str = r#"
import { Log } from "host:log";
import {
  parse,
  parseBytes,
  parseTable,
  parseTableBytes,
  unparse,
  unparseTable,
  parseOptions,
  formatOptions,
  CsvErrorCode,
  CsvNewline,
  SkipEmptyLines,
  CsvTable,
} from "std/csv";
import { Map } from "std/collections";
import { byteAt, repeat } from "std/string";

let gDelim: string = ",";
let gQuote: string = "\"";
let gComment: string = "";
let gLastOut: string = "";

@host export function set_delim(s: string): void { gDelim = s; }
@host export function set_quote(s: string): void { gQuote = s; }
@host export function set_comment(s: string): void { gComment = s; }
@host export function eq_last(want: string): bool { return gLastOut === want; }
@host export function log_last(logIdx: i32): void {
  // No-op marker; length returned by run_* helps debug mismatches.
  const _x = logIdx;
}

function errCodeName(c: CsvErrorCode): string {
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

function skipMode(k: i32): SkipEmptyLines {
  switch (k) {
    case 1: return SkipEmptyLines.Simple;
    case 2: return SkipEmptyLines.Greedy;
    default: return SkipEmptyLines.None;
  }
}

function nlMode(k: i32): CsvNewline {
  switch (k) {
    case 1: return CsvNewline.CrLf;
    case 2: return CsvNewline.Lf;
    case 3: return CsvNewline.Cr;
    default: return CsvNewline.Auto;
  }
}

function encodeRows(rows: string[][]): string {
  let out = `OK:${rows.length}:`;
  for (const r of rows) {
    out = out + `${r.length}:`;
    for (const c of r) {
      out = out + `${c.byteLength}:` + c;
    }
  }
  return out;
}

@host export function run_parse(
  input: string,
  skipK: i32,
  nlK: i32,
  trimF: bool,
  strict: bool,
  bom: bool,
): i32 {
  const opts = parseOptions(gDelim, gQuote, skipMode(skipK), nlMode(nlK), trimF, strict, bom, gComment);
  const res = parse(input, opts);
  switch (res.kind) {
    case "ok":
      gLastOut = encodeRows(res.value);
    case "err": {
      const e = res.error;
      gLastOut = `ERR:${errCodeName(e.code)}:${e.line}:${e.column}:${e.offset}`;
    }
  }
  return gLastOut.byteLength;
}

@host export function run_parse_bytes(bytes: u8[]): i32 {
  const res = parseBytes(bytes);
  switch (res.kind) {
    case "ok":
      gLastOut = encodeRows(res.value);
    case "err": {
      const e = res.error;
      gLastOut = `ERR:${errCodeName(e.code)}:${e.line}:${e.column}:${e.offset}`;
    }
  }
  return gLastOut.byteLength;
}

@host export function run_parse_table(
  input: string,
  skipK: i32,
  nlK: i32,
): i32 {
  const opts = parseOptions(gDelim, gQuote, skipMode(skipK), nlMode(nlK));
  const res = parseTable(input, opts);
  switch (res.kind) {
    case "err": {
      const e = res.error;
      gLastOut = `ERR:${errCodeName(e.code)}:${e.line}:${e.column}:${e.offset}`;
    }
    case "ok": {
      const t = res.value;
      let out = `OK:${t.headers.length}:`;
      for (const h of t.headers) {
        out = out + `${h.byteLength}:` + h;
      }
      out = out + `${t.rows.length}:`;
      for (const m of t.rows) {
        for (const h of t.headers) {
          const v = m.getOr(h, "");
          out = out + `${v.byteLength}:` + v;
        }
      }
      gLastOut = out;
    }
  }
  return gLastOut.byteLength;
}

@host export function run_roundtrip_grid(
  seed: i32,
  nlK: i32,
  quoteAll: bool,
  skipK: i32,
): i32 {
  const pool = ["plain", "123", "", " ", " a ", "a,b", "a;b", "a\tb", "a\"b", "a'b", "x\ny", "x\r\ny", "x\ry", "zażółć", "🚀", "日本語"];
  const nrows = 1 + (seed % 7);
  const ncols = 1 + ((seed / 7) % 5);
  const rows: string[][] = [];
  let s = (seed *% 1103515245) +% 12345;
  for (let r = 0; r < nrows; r++) {
    const row: string[] = [];
    for (let c = 0; c < ncols; c++) {
      s = (s *% 1103515245) +% 12345;
      const idx = (s < 0 ? -s : s) % pool.length;
      row.push(pool[idx]);
    }
    rows.push(row);
  }
  const fOpts = formatOptions(gDelim, gQuote, nlMode(nlK), quoteAll, skipMode(skipK));
  const uRes = unparse(rows, fOpts);
  switch (uRes.kind) {
    case "err":
      gLastOut = `UERR:${errCodeName(uRes.error.code)}`;
    case "ok": {
      const pOpts = parseOptions(gDelim, gQuote, SkipEmptyLines.None, nlMode(nlK), false, false, false, "");
      const pRes = parse(uRes.value, pOpts);
      switch (pRes.kind) {
        case "err":
          gLastOut = `PERR:${errCodeName(pRes.error.code)}:${pRes.error.line}:${pRes.error.column}`;
        case "ok":
          gLastOut = encodeRows(pRes.value);
      }
    }
  }
  return gLastOut.byteLength;
}

@host export function bench_parse_rows(nRows: i32): i32 {
  const s = repeat("alpha,beta,\"gamma,delta\",\"quo\"\"ted\",12345\r\n", nRows);
  const res = parse(s);
  switch (res.kind) {
    case "ok": return res.value.length;
    case "err": return -1;
  }
}

@host export function bench_parse_escaped_quotes(nQuotes: i32): i32 {
  const s = "\"" + repeat("a\"\"", nQuotes) + "\"";
  const res = parse(s);
  switch (res.kind) {
    case "ok": return res.value[0][0].byteLength;
    case "err": return -1;
  }
}

@host export function bench_parse_many_cols(nCols: i32): i32 {
  const s = nCols <= 0 ? "" : "x" + repeat(",x", nCols - 1);
  const res = parse(s);
  switch (res.kind) {
    case "ok": return res.value[0].length;
    case "err": return -1;
  }
}

@host export function bench_parse_adversarial_delim(nBytes: i32): i32 {
  const s = repeat("a", nBytes);
  const opts = parseOptions("aaaaaaaaaaaaaaaaaaaab");
  const res = parse(s, opts);
  switch (res.kind) {
    case "ok": return res.value[0][0].byteLength;
    case "err": return -1;
  }
}

@host export function bench_parse_table(nRows: i32): i32 {
  const s = "id,name,city\n" + repeat("42,\"Alice, M.\",Warszawa\n", nRows);
  const res = parseTable(s);
  switch (res.kind) {
    case "ok": return res.value.rows.length;
    case "err": return -1;
  }
}

@host export function bench_unparse(nRows: i32): i32 {
  const rows: string[][] = [];
  for (let r = 0; r < nRows; r++) {
    rows.push(["alpha", "beta,gamma", "say \"hi\"", "line1\nline2", "123"]);
  }
  const res = unparse(rows);
  switch (res.kind) {
    case "ok": return res.value.byteLength;
    case "err": return -1;
  }
}

export function main(log: Log): void {
  log.write(2, "ready");
}
"#;

fn encode_ref_rows(res: Result<RefParsedMeta, RefError>) -> String {
    match res {
        Ok(meta) => {
            let mut out = format!("OK:{}:", meta.rows.len());
            for r in &meta.rows {
                out.push_str(&format!("{}:", r.len()));
                for c in r {
                    out.push_str(&format!("{}:{}", c.len(), c));
                }
            }
            out
        }
        Err(e) => format!(
            "ERR:{}:{}:{}:{}",
            e.code.as_tag(),
            e.line,
            e.column,
            e.offset
        ),
    }
}

fn encode_ref_table(res: Result<(Vec<String>, Vec<BTreeMap<String, String>>), RefError>) -> String {
    match res {
        Ok((headers, rows)) => {
            let mut out = format!("OK:{}:", headers.len());
            for h in &headers {
                out.push_str(&format!("{}:{}", h.len(), h));
            }
            out.push_str(&format!("{}:", rows.len()));
            for m in &rows {
                for h in &headers {
                    let v = m.get(h).map(String::as_str).unwrap_or("");
                    out.push_str(&format!("{}:{}", v.len(), v));
                }
            }
            out
        }
        Err(e) => format!(
            "ERR:{}:{}:{}:{}",
            e.code.as_tag(),
            e.line,
            e.column,
            e.offset
        ),
    }
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

#[test]
fn differential_fuzz_against_independent_rust_state_machine() {
    let wasm = common::compile(HARNESS_OXS);
    let limits = Limits {
        fuel_per_call: 50_000_000,
        ..Limits::default()
    };
    let mut p = Prog::from_wasm_limits(wasm, limits);
    let mut rng = Rng(fuzz_seed::seed("std_csv_diff_fuzz", 0xc5b1_dfa0_0000_0001) | 1);

    let cells = [
        "", "a", "abc", " ", " a ", "a,b", "a;b", "a\tb", "a|b", "a::b", "a·b", "a\"b", "a'b",
        "x\ny", "x\r\ny", "x\ry", "zażółć", "🌍", "日本語", "#c", "//c",
    ];
    let delims = [",", ";", "\t", "|", "::", "·"];
    let quotes = ["\"", "'", "«", ""];
    let nls = ["\r\n", "\n", "\r"];

    for case_idx in 0..500 {
        let delim = delims[rng.below(delims.len())];
        let quote = quotes[rng.below(quotes.len())];
        let skip_k = (rng.below(3)) as i32;
        let nl_k = (rng.below(4)) as i32;
        let trim_f = rng.below(4) == 0;
        let strict = rng.below(5) == 0;
        let bom = rng.below(3) == 0;
        let comment = if rng.below(5) == 0 { "#" } else { "" };

        let n_rows = rng.below(7);
        let mut raw = if bom && rng.below(2) == 0 {
            "\u{feff}".to_string()
        } else {
            String::new()
        };
        let mut prev_had_nl = false;
        for r in 0..n_rows {
            if r > 0 {
                let nl = match nl_k {
                    1 => "\r\n",
                    2 => "\n",
                    3 => "\r",
                    _ => nls[rng.below(nls.len())],
                };
                raw.push_str(nl);
                prev_had_nl = true;
            }
            if !comment.is_empty() && rng.below(4) == 0 {
                raw.push_str("# comment line ąę");
                continue;
            }
            if rng.below(6) == 0 {
                // empty / whitespace line
                if rng.below(2) == 0 {
                    raw.push_str("  \t ");
                }
                continue;
            }
            let n_cols = 1 + rng.below(5);
            for c in 0..n_cols {
                if c > 0 {
                    raw.push_str(delim);
                }
                let val = cells[rng.below(cells.len())];
                if quote.is_empty() {
                    // strip characters that cannot be represented unquoted
                    raw.push_str(
                        &val.replace(delim, "X")
                            .replace('\r', "R")
                            .replace('\n', "N"),
                    );
                } else {
                    let must_quote = val.contains(delim)
                        || val.contains(quote)
                        || val.contains(['\r', '\n'])
                        || (!comment.is_empty() && c == 0 && val.starts_with(comment))
                        || rng.below(3) == 0;
                    if must_quote {
                        raw.push_str(quote);
                        raw.push_str(&val.replace(quote, &format!("{quote}{quote}")));
                        raw.push_str(quote);
                    } else {
                        raw.push_str(val);
                    }
                }
            }
            prev_had_nl = false;
        }
        if !raw.is_empty() && !prev_had_nl && rng.below(2) == 0 {
            raw.push_str(match nl_k {
                1 => "\r\n",
                2 => "\n",
                3 => "\r",
                _ => nls[rng.below(nls.len())],
            });
        }

        // Inject hostile quote/syntax mutations on 20% of cases
        if rng.below(5) == 0 && !quote.is_empty() && raw.len() < 3000 {
            match rng.below(3) {
                0 => raw.push_str(&format!("{quote}unclosed")),
                1 => raw.push_str(&format!("{quote}bad{quote}tail")),
                _ => raw.push_str(&format!("mid{quote}quote")),
            }
        }
        // Keep well below 4096-byte host payload cap
        if raw.len() > 3500 {
            continue;
        }

        let skip = match skip_k {
            1 => RefSkip::Simple,
            2 => RefSkip::Greedy,
            _ => RefSkip::None,
        };
        let nl = match nl_k {
            1 => RefNewline::CrLf,
            2 => RefNewline::Lf,
            3 => RefNewline::Cr,
            _ => RefNewline::Auto,
        };
        let ref_opts = RefParseOpts {
            delimiter: delim.to_string(),
            quote_char: quote.to_string(),
            skip_empty: skip,
            newline: nl,
            trim_fields: trim_f,
            strict_columns: strict,
            strip_bom: bom,
            comment: comment.to_string(),
        };

        let want = encode_ref_rows(ref_parse_dfa(&raw, &ref_opts));
        p.call("set_delim", &[Value::Str(delim.to_string())]);
        p.call("set_quote", &[Value::Str(quote.to_string())]);
        p.call("set_comment", &[Value::Str(comment.to_string())]);
        let got_len = p.call(
            "run_parse",
            &[
                Value::Str(raw.clone()),
                Value::I32(skip_k),
                Value::I32(nl_k),
                Value::I32(i32::from(trim_f)),
                Value::I32(i32::from(strict)),
                Value::I32(i32::from(bom)),
            ],
        );
        let eq = p.call("eq_last", &[Value::Str(want.clone())]);
        assert_eq!(
            eq,
            vec![Value::I32(1)],
            "case {case_idx} parse mismatch (got_len={got_len:?} want_len={}) on raw={raw:?} delim={delim:?} quote={quote:?} skip={skip_k} nl={nl_k} trim={trim_f} strict={strict} bom={bom} comment={comment:?}, want={want:?}",
            want.len()
        );

        // Also test parseTable on every 2nd case
        if case_idx % 2 == 0 {
            let tbl_opts = RefParseOpts {
                delimiter: delim.to_string(),
                quote_char: quote.to_string(),
                skip_empty: skip,
                newline: nl,
                ..RefParseOpts::default()
            };
            let want_tbl = encode_ref_table(ref_parse_table(&raw, &tbl_opts));
            let tbl_len = p.call(
                "run_parse_table",
                &[
                    Value::Str(raw.clone()),
                    Value::I32(skip_k),
                    Value::I32(nl_k),
                ],
            );
            let eq_tbl = p.call("eq_last", &[Value::Str(want_tbl.clone())]);
            assert_eq!(
                eq_tbl,
                vec![Value::I32(1)],
                "case {case_idx} parseTable mismatch (got_len={tbl_len:?} want_len={}) on raw={raw:?}, want={want_tbl:?}",
                want_tbl.len()
            );
        }
    }

    // Also test parseBytes with invalid UTF-8 bytes
    for bad_seq in [
        vec![0xffu8],
        vec![b'a', b',', 0xc3u8],
        vec![b'a', b'\n', b'b', b',', 0xedu8, 0xa0u8, 0x80u8],
        vec![0xf0u8, 0x80u8, 0x80u8, 0x80u8],
    ] {
        let len = p.call("run_parse_bytes", &[Value::Bytes(bad_seq.clone())]);
        assert!(matches!(len[0], Value::I32(n) if n > 0));
        let prefix = match std::str::from_utf8(&bad_seq) {
            Ok(_) => unreachable!(),
            Err(e) => {
                let valid = &bad_seq[..e.valid_up_to()];
                let mut line = 1usize;
                let mut ls = 0usize;
                let mut k = 0usize;
                while k < valid.len() {
                    if valid[k] == b'\r' {
                        k += if k + 1 < valid.len() && valid[k + 1] == b'\n' { 2 } else { 1 };
                        line += 1;
                        ls = k;
                    } else if valid[k] == b'\n' {
                        k += 1;
                        line += 1;
                        ls = k;
                    } else {
                        k += 1;
                    }
                }
                let col = e.valid_up_to() - ls + 1;
                format!("ERR:{}:{line}:{col}:{}", RefErrCode::InvalidUtf8.as_tag(), e.valid_up_to())
            }
        };
        assert_eq!(p.call("eq_last", &[Value::Str(prefix.clone())]), vec![Value::I32(1)], "bad_seq={bad_seq:?} want={prefix}");
    }

    // Also test unparse + parse roundtrip parity across dialects
    for seed in 0..80i32 {
        let delim = delims[seed as usize % delims.len()];
        let quote = quotes[seed as usize % quotes.len()];
        let nl_k = seed % 4;
        let quote_all = seed % 3 == 0;
        let skip_k = seed % 3;

        p.call("set_delim", &[Value::Str(delim.to_string())]);
        p.call("set_quote", &[Value::Str(quote.to_string())]);
        let rt_len = p.call(
            "run_roundtrip_grid",
            &[
                Value::I32(seed),
                Value::I32(nl_k),
                Value::I32(i32::from(quote_all)),
                Value::I32(skip_k),
            ],
        );

        // Reconstruct same deterministic matrix in Rust and verify against ref_unparse + ref_parse_dfa
        let pool = [
            "plain", "123", "", " ", " a ", "a,b", "a;b", "a\tb", "a\"b", "a'b", "x\ny", "x\r\ny",
            "x\ry", "zażółć", "🚀", "日本語",
        ];
        let nrows = 1 + (seed % 7) as usize;
        let ncols = 1 + ((seed / 7) % 5) as usize;
        let mut rows = Vec::new();
        let mut s = seed.wrapping_mul(1103515245).wrapping_add(12345);
        for _ in 0..nrows {
            let mut row = Vec::new();
            for _ in 0..ncols {
                s = s.wrapping_mul(1103515245).wrapping_add(12345);
                let idx = s.unsigned_abs() as usize % pool.len();
                row.push(pool[idx].to_string());
            }
            rows.push(row);
        }
        let nl = match nl_k {
            1 => RefNewline::CrLf,
            2 => RefNewline::Lf,
            3 => RefNewline::Cr,
            _ => RefNewline::Auto,
        };
        let skip = match skip_k {
            1 => RefSkip::Simple,
            2 => RefSkip::Greedy,
            _ => RefSkip::None,
        };
        let f_opts = RefFormatOpts {
            delimiter: delim.to_string(),
            quote_char: quote.to_string(),
            newline: nl,
            quote_all,
            skip_empty: skip,
            comment: String::new(),
        };
        let want = match ref_unparse(&rows, &f_opts) {
            Err(e) => format!("UERR:{}", e.code.as_tag()),
            Ok(csv) => {
                let p_opts = RefParseOpts {
                    delimiter: delim.to_string(),
                    quote_char: quote.to_string(),
                    skip_empty: RefSkip::None,
                    newline: nl,
                    strip_bom: false,
                    ..RefParseOpts::default()
                };
                encode_ref_rows(ref_parse_dfa(&csv, &p_opts))
            }
        };
        assert_eq!(
            p.call("eq_last", &[Value::Str(want.clone())]),
            vec![Value::I32(1)],
            "roundtrip grid mismatch at seed={seed} (got_len={rt_len:?} want_len={}) want={want:?}",
            want.len()
        );
    }

    p.finish();
}

// -----------------------------------------------------------------------------
// Differential test against `std-preview/csv` (PapaParse port) oracle
// -----------------------------------------------------------------------------

#[test]
fn differential_against_std_preview_papaparse_oracle() {
    let preview_src = include_str!("../../../std-preview/csv/csv.oxs");
    let driver = r#"
import { Log } from "host:log";
import {
  parse as stdParse,
  parseTable as stdParseTable,
  unparse as stdUnparse,
  parseOptions,
  formatOptions,
  CsvNewline,
  SkipEmptyLines as StdSkip,
} from "std/csv";
import {
  parse as papaParse,
  unparse as papaUnparse,
  defaultParseConfig,
  defaultUnparseConfig,
  ParseConfig,
  UnparseConfig,
  SkipEmptyLines as PapaSkip,
} from "./preview_csv";

let gDelim: string = ",";
let gNlStr: string = "";
let gQuote: string = "\"";
let gComment: string = "";

@host export function set_delim(s: string): void { gDelim = s; }
@host export function set_nl(s: string): void { gNlStr = s; }
@host export function set_quote(s: string): void { gQuote = s; }
@host export function set_comment(s: string): void { gComment = s; }

function sameMatrix(a: string[][], b: string[][]): bool {
  if (a.length !== b.length) { return false; }
  for (let i = 0; i < a.length; i++) {
    if (a[i].length !== b[i].length) { return false; }
    for (let j = 0; j < a[i].length; j++) {
      if (a[i][j] !== b[i][j]) { return false; }
    }
  }
  return true;
}

@host export function check_overlap_parse(input: string, skipMode: i32): i32 {
  const sSkip = skipMode === 1 ? StdSkip.Simple : (skipMode === 2 ? StdSkip.Greedy : StdSkip.None);
  const pSkip = skipMode === 1 ? PapaSkip.Simple : (skipMode === 2 ? PapaSkip.Greedy : PapaSkip.None);
  const sNl = gNlStr === "\r\n" ? CsvNewline.CrLf : (gNlStr === "\n" ? CsvNewline.Lf : (gNlStr === "\r" ? CsvNewline.Cr : CsvNewline.Auto));

  const sRes = stdParse(input, parseOptions(gDelim, gQuote, sSkip, sNl, false, false, true, gComment));
  const pCfg: ParseConfig = {
    delimiter: gDelim,
    newline: gNlStr,
    quoteChar: gQuote,
    escapeChar: null,
    header: false,
    comments: gComment,
    skipEmptyLines: pSkip,
    preview: 0,
    fastMode: null,
  };
  const pRes = papaParse(input, pCfg);
  switch (sRes.kind) {
    case "err": return 10;
    case "ok":
      switch (pRes.kind) {
        case "err": return 20;
        case "ok": {
          if (pRes.value.errors.length > 0) { return 30; }
          return sameMatrix(sRes.value, pRes.value.data) ? 0 : 40;
        }
      }
  }
}

@host export function check_overlap_header(input: string): i32 {
  const sRes = stdParseTable(input, parseOptions(gDelim));
  const pCfg: ParseConfig = {
    delimiter: gDelim,
    newline: "",
    quoteChar: "\"",
    escapeChar: null,
    header: true,
    comments: "",
    skipEmptyLines: PapaSkip.None,
    preview: 0,
    fastMode: null,
  };
  const pRes = papaParse(input, pCfg);
  switch (sRes.kind) {
    case "err": return 10;
    case "ok":
      switch (pRes.kind) {
        case "err": return 20;
        case "ok": {
          const t = sRes.value;
          const p = pRes.value;
          if (t.headers.length !== p.meta.fields.length) { return 30; }
          for (let i = 0; i < t.headers.length; i++) {
            if (t.headers[i] !== p.meta.fields[i]) { return 31; }
          }
          if (t.rows.length !== p.rows.length) { return 32; }
          for (let r = 0; r < t.rows.length; r++) {
            for (const h of t.headers) {
              if ((t.rows[r].get(h) ?? "<none>") !== (p.rows[r].values.get(h) ?? "<none2>")) {
                return 33;
              }
            }
          }
          return 0;
        }
      }
  }
}

@host export function check_overlap_unparse(quoteAll: bool): i32 {
  const rows = [
    ["name", "note", "count"],
    ["Alice", "hello, world", "1"],
    ["Bob", "say \"hi\"\nok", "2"],
  ];
  const sNl = gNlStr === "\n" ? CsvNewline.Lf : (gNlStr === "\r" ? CsvNewline.Cr : CsvNewline.CrLf);
  const sRes = stdUnparse(rows, formatOptions(gDelim, "\"", sNl, quoteAll));
  const uCfg: UnparseConfig = {
    quotes: quoteAll,
    quoteCols: [],
    header: true,
    delimiter: gDelim,
    newline: gNlStr,
    quoteChar: "\"",
    escapeChar: null,
    skipEmptyLines: PapaSkip.None,
    escapeFormulae: false,
  };
  const pOut = papaUnparse(rows, uCfg);
  switch (sRes.kind) {
    case "err": return 10;
    case "ok": return sRes.value === pOut ? 0 : 20;
  }
}

// Documented differences pinned explicitly:
@host export function check_documented_differences(): i32 {
  // 1. Trailing newline: std/csv does NOT emit a trailing [""] row; PapaParse does when skipEmptyLines=None.
  const t1 = stdParse("a,b\n");
  const p1 = papaParse("a,b\n", defaultParseConfig());
  let ok1 = false;
  switch (t1.kind) {
    case "ok":
      switch (p1.kind) {
        case "ok":
          ok1 = t1.value.length === 1 && p1.value.data.length === 2;
        case "err": {}
      }
    case "err": {}
  }

  // 2. Unquoted mid-field quote: std/csv rejects (UnexpectedQuote); PapaParse accepts.
  const t2 = stdParse("a\"b,c");
  const p2 = papaParse("a\"b,c", defaultParseConfig());
  let ok2 = false;
  switch (t2.kind) {
    case "err":
      switch (p2.kind) {
        case "ok":
          ok2 = p2.value.data[0][0] === "a\"b";
        case "err": {}
      }
    case "ok": {}
  }

  // 3. Duplicate headers: std/csv rejects (DuplicateHeader); PapaParse renames to a_1.
  const t3 = stdParseTable("a,a\n1,2");
  let ok3 = false;
  switch (t3.kind) {
    case "err": ok3 = true;
    case "ok": {}
  }

  // 4. Single empty row roundtrip in unparse: std/csv quotes [""] -> "\"\"", PapaParse emits "".
  const u4 = stdUnparse([[""]]);
  const pu4 = papaUnparse([[""]], defaultUnparseConfig());
  let ok4 = false;
  switch (u4.kind) {
    case "ok": ok4 = u4.value === "\"\"" && pu4 === "";
    case "err": {}
  }

  return (ok1 ? 1 : 0) + (ok2 ? 2 : 0) + (ok3 ? 4 : 0) + (ok4 ? 8 : 0);
}

export function main(log: Log): void {
  log.write(2, "ready");
}
"#;

    let mut loader = MapLoader::default();
    loader
        .0
        .insert("preview_csv".to_string(), preview_src.to_string());
    let (runtime, debug_runtime) = test_runtime();
    let wasm = compile_program(
        "",
        driver,
        &mut loader,
        &interfaces(),
        &Options {
            target: test_target(),
            runtime,
            debug_runtime,
            ..Options::default()
        },
    )
    .expect("compile oracle harness")
    .wasm;
    let mut p = Prog::from_wasm(wasm);

    let overlap_parse_cases = [
        ("", ",", "", "\"", 0, ""),
        ("a,b,c", ",", "", "\"", 0, ""),
        ("a,b,c\n1,2,3", ",", "\n", "\"", 0, ""),
        ("a,b,c\r\n1,2,3\r\n4,5,6", ",", "\r\n", "\"", 0, ""),
        ("a,b,c\r1,2,3\r4,5,6", ",", "\r", "\"", 0, ""),
        ("\u{feff}a,b,c\n1,2,3", ",", "\n", "\"", 0, ""),
        ("a;b;c\n1;2;3\n4;5;6", ";", "\n", "\"", 0, ""),
        ("a\tb\tc\n1\t2\t3", "\t", "\n", "\"", 0, ""),
        ("a|b|c\n1|2|3", "|", "\n", "\"", 0, ""),
        ("\"hello, world\",b,\"c\"\"d\"\n1,\"line1\nline2\",3", ",", "\n", "\"", 0, ""),
        ("\"a\r\nb\",\"c\"\"d\",e\r\n\"f\",\"g\",\"h\"", ",", "\r\n", "\"", 0, ""),
        ("\"a\",b", ",", "\n", "", 0, ""),
        ("# comment\na,b\n# another\n1,2\n\n3,4\n   \n", ",", "\n", "\"", 1, "#"),
        ("// c1\na,b\n\n   \n1,2\n  \t \n3,4", ",", "\n", "\"", 2, "//"),
        ("col1;col2\n\"ąę\";\"źż\ncd\"", ";", "\n", "\"", 0, ""),
    ];
    for (i, &(inp, d, nl, q, sk, cm)) in overlap_parse_cases.iter().enumerate() {
        p.call("set_delim", &[Value::Str(d.to_string())]);
        p.call("set_nl", &[Value::Str(nl.to_string())]);
        p.call("set_quote", &[Value::Str(q.to_string())]);
        p.call("set_comment", &[Value::Str(cm.to_string())]);
        let rc = p.call(
            "check_overlap_parse",
            &[Value::Str(inp.to_string()), Value::I32(sk)],
        );
        assert_eq!(rc, vec![Value::I32(0)], "overlap parse case {i}: {inp:?}");
    }

    for (inp, d) in [
        ("name,age,city\nAlice,30,NY\nBob,25,LA", ","),
        ("imię,opis\n\"Zażółć, gęślą\",\"🚀 \"\"ok\"\"\"\nJan,test", ","),
        ("k1;k2\nv1;v2", ";"),
    ] {
        p.call("set_delim", &[Value::Str(d.to_string())]);
        let rc = p.call("check_overlap_header", &[Value::Str(inp.to_string())]);
        assert_eq!(rc, vec![Value::I32(0)], "overlap header: {inp:?}");
    }

    for (d, nl, qa) in [
        (",", "\r\n", false),
        (";", "\n", false),
        ("\t", "\r", false),
        (",", "\r\n", true),
    ] {
        p.call("set_delim", &[Value::Str(d.to_string())]);
        p.call("set_nl", &[Value::Str(nl.to_string())]);
        let rc = p.call("check_overlap_unparse", &[Value::I32(i32::from(qa))]);
        assert_eq!(rc, vec![Value::I32(0)], "overlap unparse d={d:?}");
    }

    assert_eq!(p.call("check_documented_differences", &[]), vec![Value::I32(15)]);
    p.finish();
}

// -----------------------------------------------------------------------------
// Hostile / huge inputs & non-quadratic fuel verification
// -----------------------------------------------------------------------------

#[test]
fn single_call_fuel_is_linear_on_huge_and_adversarial_inputs() {
    let wasm = common::compile(HARNESS_OXS);
    let limits = Limits {
        fuel_per_call: 50_000_000,
        ..Limits::default()
    };
    let mut p = Prog::from_wasm_limits(wasm, limits);

    let mut measure = |name: &str, n: i32, want: i32| -> u64 {
        let got = p.call(name, &[Value::I32(n)]);
        assert_eq!(got, vec![Value::I32(want)], "{name}({n}) unexpected result");
        p.rt.last_fuel_used()
    };

    // 20x scaling factor: quadratic would be ~400x; linear must be well below 35x.
    let f_rows_small = measure("bench_parse_rows", 100, 100);
    let f_rows_big = measure("bench_parse_rows", 2000, 2000);
    assert!(
        f_rows_big < f_rows_small * 35,
        "parse rows is non-linear: 100={f_rows_small}, 2000={f_rows_big}"
    );

    let f_esc_small = measure("bench_parse_escaped_quotes", 200, 400);
    let f_esc_big = measure("bench_parse_escaped_quotes", 4000, 8000);
    assert!(
        f_esc_big < f_esc_small * 35,
        "parse escaped quotes is non-linear: 200={f_esc_small}, 4000={f_esc_big}"
    );

    let f_cols_small = measure("bench_parse_many_cols", 200, 200);
    let f_cols_big = measure("bench_parse_many_cols", 4000, 4000);
    assert!(
        f_cols_big < f_cols_small * 35,
        "parse many cols is non-linear: 200={f_cols_small}, 4000={f_cols_big}"
    );

    let f_adv_small = measure("bench_parse_adversarial_delim", 500, 500);
    let f_adv_big = measure("bench_parse_adversarial_delim", 10000, 10000);
    assert!(
        f_adv_big < f_adv_small * 35,
        "adversarial delimiter scan is non-linear: 500={f_adv_small}, 10000={f_adv_big}"
    );

    let f_tbl_small = measure("bench_parse_table", 100, 100);
    let f_tbl_big = measure("bench_parse_table", 2000, 2000);
    assert!(
        f_tbl_big < f_tbl_small * 35,
        "parseTable is non-linear: 100={f_tbl_small}, 2000={f_tbl_big}"
    );

    let f_unp_small = measure("bench_unparse", 100, 5098);
    let f_unp_big = measure("bench_unparse", 2000, 101998);
    assert!(
        f_unp_big < f_unp_small * 35,
        "unparse is non-linear: 100={f_unp_small}, 2000={f_unp_big}"
    );

    eprintln!(
        "[std_csv fuel] rows: {f_rows_small} -> {f_rows_big}; esc: {f_esc_small} -> {f_esc_big}; \
         cols: {f_cols_small} -> {f_cols_big}; adv: {f_adv_small} -> {f_adv_big}; \
         table: {f_tbl_small} -> {f_tbl_big}; unparse: {f_unp_small} -> {f_unp_big}"
    );

    p.finish();
}
