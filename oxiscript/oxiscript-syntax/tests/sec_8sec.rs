//! Stage 8.Sec regression tests for `oxiscript-syntax` (`[R3-201]`).

use oxiscript_syntax::{lex, parse_module, FileId};

const BIDI_CHARS: &[(char, &str)] = &[
    ('\u{061c}', "ALM"),
    ('\u{200e}', "LRM"),
    ('\u{200f}', "RLM"),
    ('\u{202a}', "LRE"),
    ('\u{202b}', "RLE"),
    ('\u{202c}', "PDF"),
    ('\u{202d}', "LRO"),
    ('\u{202e}', "RLO"),
    ('\u{2066}', "LRI"),
    ('\u{2067}', "RLI"),
    ('\u{2068}', "FSI"),
    ('\u{2069}', "PDI"),
    ('\u{200b}', "ZWSP"),
];

#[test]
fn bidi_and_invisible_rejected_in_line_doc_and_block_comments() {
    for &(ch, name) in BIDI_CHARS {
        let cases = [
            ("line", format!("// before{ch}after\nexport function f(): i32 {{ return 1; }}\n")),
            ("doc", format!("/// doc{ch}comment\nexport function f(): i32 {{ return 1; }}\n")),
            ("block", format!("/* block{ch}comment */\nexport function f(): i32 {{ return 1; }}\n")),
            ("string", format!("export function f(): string {{ return \"hi{ch}there\"; }}\n")),
            ("template", format!("export function f(): string {{ return `hi{ch}there`; }}\n")),
        ];
        for (where_kind, src) in cases {
            let (_m, diags) = parse_module(&src);
            assert!(
                diags.iter().any(|d| d.code == "OXS-E0018"),
                "expected OXS-E0018 for {name} (U+{:04X}) in {where_kind} comment/literal, got {diags:?}",
                ch as u32,
            );
        }
    }
}

#[test]
fn escaped_bidi_in_string_is_allowed_and_normal_comment_whitespace_is_clean() {
    let src = "/* multi\n\tline\r\ncomment */\n/// doc\tcomment\n// normal line\nexport function f(): string {\n  return \"\\u{202e}\\u{2066}ok\\u{2069}\";\n}\n";
    let lx = lex(src, FileId(0));
    assert!(lx.diags.is_empty(), "unexpected diagnostics: {:?}", lx.diags);
}

fn codes(src: &str) -> Vec<&'static str> {
    let (_m, diags) = parse_module(src);
    diags.iter().map(|d| d.code).collect()
}

#[test]
fn invisible_classes_are_errors_in_every_position() {
    // bidi override, isolate, zero-width, word joiner, BOM in the middle
    for ch in ['\u{202e}', '\u{2066}', '\u{200b}', '\u{2060}', '\u{feff}'] {
        let u = ch as u32;
        let cases = [
            ("string", format!("export function f(): string {{ return \"a{ch}b\"; }}\n")),
            ("template", format!("export function f(): string {{ return `a{ch}b`; }}\n")),
            ("template expr", format!("export function f(n: i32): string {{ return `a${{n{ch}}}`; }}\n")),
            ("comment", format!("// a{ch}b\nexport function f(): i32 {{ return 1; }}\n")),
            ("identifier", format!("export function f{ch}g(): i32 {{ return 1; }}\n")),
            ("between tokens", format!("export function f(): i32 {{ return{ch} 1; }}\n")),
        ];
        for (kind, src) in cases {
            let c = codes(&src);
            assert!(c.contains(&"OXS-E0018"), "U+{u:04X} in {kind}: {c:?}");
            assert!(!c.contains(&"OXS-W0003"), "W0003 must not be emitted: {c:?}");
        }
    }
}

#[test]
fn invisible_error_names_the_code_point_and_position() {
    let src = format!("export function f(): string {{\n  return \"a{}b\";\n}}\n", '\u{202e}');
    let (_m, diags) = parse_module(&src);
    let d = diags.iter().find(|d| d.code == "OXS-E0018").expect("E0018");
    assert!(d.message.contains("U+202E"), "{}", d.message);
    assert_eq!(d.span.lo as usize, src.find('\u{202e}').unwrap());
}

#[test]
fn leading_bom_is_still_accepted() {
    let src = format!("{}export function f(): i32 {{ return 1; }}\n", '\u{feff}');
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn ordinary_non_ascii_text_is_fine() {
    let src = "// zażółć gęślą jaźń \u{1f600}\nexport function f(): string { return \"Zażółć gęślą jaźń \u{1f600}\"; }\nexport function g(): string { return `Łódź \u{1f680}`; }\n";
    assert_eq!(codes(src), Vec::<&str>::new());
}

#[test]
fn zwj_emoji_sequence_needs_an_escape() {
    // U+200D is an invisible joiner like any other: an emoji sequence is written with an escape.
    let raw = format!("export function f(): string {{ return \"\u{1f469}{}\u{1f4bb}\"; }}\n", '\u{200d}');
    assert!(codes(&raw).contains(&"OXS-E0018"));
    let esc = "export function f(): string { return \"\u{1f469}\\u{200d}\u{1f4bb}\"; }\n";
    assert_eq!(codes(esc), Vec::<&str>::new());
}

#[test]
fn literal_fix_writes_an_escape_and_comment_fix_deletes() {
    let (_m, d1) = parse_module(&format!("export function f(): string {{ return \"a{}\"; }}\n", '\u{202e}'));
    let f = d1.iter().find(|d| d.code == "OXS-E0018").unwrap();
    assert_eq!(f.fixes[0].edits[0].replacement, "\\u{202e}");
    let (_m, d2) = parse_module(&format!("// a{}\nexport function f(): i32 {{ return 1; }}\n", '\u{202e}'));
    let f = d2.iter().find(|d| d.code == "OXS-E0018").unwrap();
    assert_eq!(f.fixes[0].edits[0].replacement, "");
}

#[test]
fn defer_is_reserved_everywhere_a_name_can_appear() {
    let cases = [
        "const defer: i32 = 1;\n",
        "function defer(): void {}\n",
        "struct S { defer: i32; }\n",
        "function f(defer: i32): i32 { return defer; }\n",
        "function f(): void { defer: for (;;) { break defer; } }\n",
        "function f(s: S): i32 { return s.defer; }\n",
        "function g(): void {}\nfunction f(): void { defer g(); }\n",
    ];
    for src in cases {
        let c = codes(src);
        assert!(c.contains(&"OXS-E0900"), "expected E0900 for {src:?}: {c:?}");
    }
    let (_m, d) = parse_module("function g(): void {}\nfunction f(): void { defer g(); }\n");
    let e = d.iter().find(|x| x.code == "OXS-E0900").unwrap();
    assert!(e.message.contains("cleanup"), "{}", e.message);
    assert_eq!(d.len(), 1, "statement form must not cascade: {d:?}");
}

#[test]
fn defer_lookalikes_stay_valid() {
    let src = "function deferred(): i32 { return 1; }\nfunction f(): i32 { const defer_x: i32 = deferred(); return defer_x; }\n";
    assert_eq!(codes(src), Vec::<&str>::new());
}
