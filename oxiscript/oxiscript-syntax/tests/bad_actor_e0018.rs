#![allow(clippy::cast_possible_truncation, clippy::needless_pass_by_value)]
//! BAD ACTOR round on OXS-E0018 (invisible and direction-changing characters) and the
//! reserved word `defer` (OXS-E0900), before the 0.0.5 tag. Findings E18-xx are listed in
//! `docs/stages/8.Sec/bad-actor-e0018.md`.
#[path = "../../../testsupport/fuzz_seed.rs"]
mod fuzz_seed;

use oxiscript_syntax::lexer::{is_invisible, Tk};
use oxiscript_syntax::{apply_edits, format, lex, parse_module, CommentKind, FileId, TextEdit};

fn codes(src: &str) -> Vec<&'static str> {
    let (_m, diags) = parse_module(src);
    diags.iter().map(|d| d.code).collect()
}

/// Apply every machine fix of every E0018 diagnostic at once (what one `oxi check --fix` round does
/// when the edits do not overlap).
fn apply_e0018_fixes(src: &str) -> String {
    let lx = lex(src, FileId(0));
    let edits: Vec<TextEdit> = lx
        .diags
        .iter()
        .filter(|d| d.code == "OXS-E0018")
        .filter_map(|d| d.fixes.first())
        .flat_map(|f| f.edits.iter().cloned())
        .collect();
    apply_edits(src, &edits).expect("E0018 fix edits must not overlap")
}

fn token_kinds(src: &str) -> Vec<Tk> {
    lex(src, FileId(0)).tokens.iter().map(|t| t.kind).collect()
}

fn comment_kinds(src: &str) -> Vec<CommentKind> {
    lex(src, FileId(0)).comments.iter().map(|c| c.kind).collect()
}

fn lits(src: &str) -> Vec<String> {
    lex(src, FileId(0)).lits.iter().map(|l| format!("{l:?}")).collect()
}

const ZW: char = '\u{200b}';

// ---- E18-01: the comment fix must never change the token structure ----------------------------

#[test]
fn e18_01_comment_fix_does_not_close_a_block_comment() {
    // `*<ZW>/` renders as `*/`, but it is not one: the comment really runs to the second `*/`.
    // Deleting the character would turn the hidden `return 2;` into code.
    for zws in [1, 2, 3] {
        let z: String = std::iter::repeat_n(ZW, zws).collect();
        let src = format!("export function f(): i32 {{\n  /* safe *{z}/ return 2; /* */\n  return 1;\n}}\n");
        assert!(codes(&src).contains(&"OXS-E0018"));
        let fixed = apply_e0018_fixes(&src);
        assert_eq!(token_kinds(&fixed), token_kinds(&src), "token stream changed: {fixed:?}");
        assert_eq!(comment_kinds(&fixed), comment_kinds(&src), "comments changed: {fixed:?}");
        assert_eq!(codes(&fixed), Vec::<&str>::new(), "{fixed:?}");
    }
}

#[test]
fn e18_01_comment_fix_does_not_change_the_comment_kind() {
    for src in [
        format!("//{ZW}/ plain\nexport function f(): i32 {{ return 1; }}\n"),
        format!("///{ZW}/ doc\nexport function f(): i32 {{ return 1; }}\n"),
        format!("/*{ZW}* block */\nexport function f(): i32 {{ return 1; }}\n"),
        format!("/* a /{ZW}/ b */\nexport function f(): i32 {{ return 1; }}\n"),
    ] {
        let fixed = apply_e0018_fixes(&src);
        assert_eq!(comment_kinds(&fixed), comment_kinds(&src), "{src:?} -> {fixed:?}");
        assert_eq!(token_kinds(&fixed), token_kinds(&src), "{src:?} -> {fixed:?}");
        assert_eq!(codes(&fixed), Vec::<&str>::new(), "{fixed:?}");
    }
}

#[test]
fn e18_01_comment_fix_still_deletes_in_plain_text() {
    let src = format!("// a{ZW}b\nexport function f(): i32 {{ return 1; }}\n");
    assert_eq!(apply_e0018_fixes(&src), "// ab\nexport function f(): i32 { return 1; }\n");
}

#[test]
fn held_no_fix_between_tokens() {
    // deleting would fuse `a` and `b`, or `/` and `/`
    for src in [
        format!("export function f(a: i32, b: i32): i32 {{ return a{ZW}+b; }}\n"),
        format!("export function f(ab: i32): i32 {{ return a{ZW}b; }}\n"),
        format!("export function f(): i32 {{ return 4 /{ZW}/ 2; }}\n"),
    ] {
        let lx = lex(&src, FileId(0));
        let d: Vec<_> = lx.diags.iter().filter(|d| d.code == "OXS-E0018").collect();
        assert_ne!(d.len(), 0, "{src:?}");
        assert!(d.iter().all(|d| d.fixes.is_empty()), "{d:?}");
    }
}

// ---- E18-02: characters the list missed (Default_Ignorable_Code_Point, Unicode 15) -----------

/// `Default_Ignorable_Code_Point` (DerivedCoreProperties.txt, Unicode 15.0).
const DEFAULT_IGNORABLE: &[(u32, u32)] = &[
    (0xad, 0xad),
    (0x34f, 0x34f),
    (0x61c, 0x61c),
    (0x115f, 0x1160),
    (0x17b4, 0x17b5),
    (0x180b, 0x180f),
    (0x200b, 0x200f),
    (0x202a, 0x202e),
    (0x2060, 0x206f),
    (0x3164, 0x3164),
    (0xfe00, 0xfe0f),
    (0xfeff, 0xfeff),
    (0xffa0, 0xffa0),
    (0xfff0, 0xfff8),
    (0x1bca0, 0x1bca3),
    (0x1d173, 0x1d17a),
    (0xe0000, 0xe0fff),
];

fn is_vs(c: char) -> bool {
    matches!(c, '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}')
}

#[test]
fn e18_02_every_default_ignorable_is_flagged_after_ascii() {
    // after an ASCII letter: an ordinary invisible character, or a variation selector that
    // decorates nothing visible (`admin` + VS renders as `admin`)
    for &(lo, hi) in DEFAULT_IGNORABLE {
        for u in lo..=hi {
            let Some(ch) = char::from_u32(u) else { continue };
            if !is_vs(ch) {
                assert!(is_invisible(ch), "U+{u:04X} is Default_Ignorable but not in is_invisible");
            }
            for src in [
                format!("export function f(): string {{ return \"a{ch}b\"; }}\n"),
                format!("export function f(): string {{ return `a{ch}b`; }}\n"),
                format!("// a{ch}b\nexport function f(): i32 {{ return 1; }}\n"),
            ] {
                let is_vs_after_letter = is_vs(ch);
                let c = codes(&src);
                if is_vs_after_letter {
                    continue; // see the variation-selector tests below
                }
                assert!(c.contains(&"OXS-E0018"), "U+{u:04X}: {c:?}");
            }
        }
    }
}

#[test]
fn e18_02_known_attack_characters() {
    // Hangul fillers (the "invisible identifier" trick), combining grapheme joiner, Khmer
    // invisible vowels, Mongolian free variation selectors, shorthand format controls,
    // musical format controls, unassigned tag block
    for ch in [
        '\u{3164}', '\u{115f}', '\u{1160}', '\u{ffa0}', '\u{34f}', '\u{17b4}', '\u{17b5}', '\u{180b}',
        '\u{180f}', '\u{1bca0}', '\u{1d173}', '\u{e0080}', '\u{2065}',
    ] {
        let src = format!("export function f(): string {{ return \"a{ch}b\"; }}\n");
        assert!(codes(&src).contains(&"OXS-E0018"), "U+{:04X}", ch as u32);
    }
}

// ---- E18-02: variation selectors only directly after a visible character ---------------------

#[test]
fn e18_02_single_variation_selector_after_a_visible_character_is_fine() {
    for s in [
        "\u{2764}\u{fe0f}",          // red heart
        "\u{26a0}\u{fe0f} uwaga",    // warning sign
        "1\u{fe0f}\u{20e3}",         // keycap 1
        "\u{845b}\u{e0100}",         // Japanese ideographic variation sequence
        "\u{1f44b}\u{1f3fd}",        // skin tone modifier (visible, not a selector)
        "za\u{17c}\u{f3}\u{142}\u{107}", // Polish letters
    ] {
        for src in [
            format!("export function f(): string {{ return \"{s}\"; }}\n"),
            format!("export function f(): string {{ return `{s}`; }}\n"),
            format!("// {s}\nexport function f(): i32 {{ return 1; }}\n"),
        ] {
            assert_eq!(codes(&src), Vec::<&str>::new(), "{src:?}");
        }
    }
}

#[test]
fn e18_02_variation_selector_runs_are_rejected() {
    // emoji smuggling: data hidden in a run of variation selectors after one emoji
    let run: String = (0..16).map(|k| char::from_u32(0xe0100 + k).unwrap()).collect();
    let run2: String = (0..16).map(|k| char::from_u32(0xfe00 + k).unwrap()).collect();
    for s in [
        format!("\u{1f600}{run}"),
        format!("\u{1f600}{run2}"),
        "\u{2764}\u{fe0f}\u{fe0f}".to_string(),
        "\u{fe0f}".to_string(),   // nothing to decorate
        " \u{fe0f}".to_string(),  // a space is not a visible base
        format!("a{ZW}\u{fe0f}"), // after an invisible character
    ] {
        for src in [
            format!("export function f(): string {{ return \"{s}\"; }}\n"),
            format!("export function f(): string {{ return `{s}`; }}\n"),
            format!("// {s}\nexport function f(): i32 {{ return 1; }}\n"),
        ] {
            assert!(codes(&src).contains(&"OXS-E0018"), "{src:?}");
            let fixed = apply_e0018_fixes(&src);
            assert_eq!(codes(&fixed), Vec::<&str>::new(), "{src:?} -> {fixed:?}");
        }
    }
    // right after an escape the selector has no raw base: conservative, it must be escaped too
    let src = "export function f(): string { return \"\\u{1f600}\u{fe0f}\"; }\n";
    assert!(codes(src).contains(&"OXS-E0018"));
    let src = "export function f(): string { return \"\\u{1f600}\\u{fe0f}\"; }\n";
    assert_eq!(codes(src), Vec::<&str>::new());
    // between tokens a selector is invisible too
    let src = "export function f(): i32 { return\u{fe0f} 1; }\n";
    assert!(codes(src).contains(&"OXS-E0018"));
}

#[test]
fn e18_02_formatter_never_writes_a_bare_selector() {
    // the formatter re-emits cooked strings: an escaped selector stays escaped when it has no
    // raw visible base in front of it, otherwise the formatted file would not check
    for lit in [
        "\"\\u{fe0f}\\u{fe0f}\"",
        "\"\\u{1f600}\\u{fe0f}\"",
        "\"\\u{200b}\\u{fe0f}\"",
        "\"\u{2764}\\u{fe0f}\\u{fe0f}\"",
        "`\\u{fe0f}${1}\\u{fe0f}`",
        "\"\u{2764}\u{fe0f}\"",
    ] {
        let src = format!("export function f(): string {{ return {lit}; }}\n");
        assert_eq!(codes(&src), Vec::<&str>::new(), "{src:?}");
        let out = format(&src).expect("formats");
        assert_eq!(codes(&out), Vec::<&str>::new(), "{src:?} -> {out:?}");
        assert_eq!(lits(&out), lits(&src), "{src:?} -> {out:?}");
    }
}

// ---- E18-03 / E18-04: runs of invisible characters -------------------------------------------

#[test]
fn e18_03_a_run_is_one_diagnostic_with_one_fix() {
    let z: String = std::iter::repeat_n(ZW, 500).collect();
    for src in [
        format!("export function f(): string {{ return \"{z}\"; }}\n"),
        format!("// {z}\nexport function f(): i32 {{ return 1; }}\n"),
        format!("export function f(): i32 {{ return{z} 1; }}\n"),
    ] {
        let lx = lex(&src, FileId(0));
        let d: Vec<_> = lx.diags.iter().filter(|d| d.code == "OXS-E0018").collect();
        assert_eq!(d.len(), 1, "{:?}", lx.diags.iter().map(|d| d.code).collect::<Vec<_>>());
        assert!(d[0].message.contains("U+200B"), "{}", d[0].message);
        assert_eq!(d[0].span.hi - d[0].span.lo, 1500);
    }
    let src = format!("export function f(): string {{ return \"{z}\"; }}\n");
    let fixed = apply_e0018_fixes(&src);
    assert_eq!(codes(&fixed), Vec::<&str>::new());
    assert_eq!(lits(&fixed), lits(&src));
}

#[test]
fn e18_03_huge_invisible_input_stays_fast() {
    let z: String = std::iter::repeat_n("a\u{200b}", 300_000).collect();
    let src = format!("export function f(): string {{ return `{z}`; }}\n// {z}\n");
    let t = std::time::Instant::now();
    let lx = lex(&src, FileId(0));
    assert!(lx.diags.iter().any(|d| d.code == "OXS-E0017"));
    // generous bound for a debug build on a loaded CI runner; before the fix every character
    // past the cap still built a formatted diagnostic
    assert!(t.elapsed() < std::time::Duration::from_secs(5), "{:?}", t.elapsed());
}

// ---- E18-05: `defer { ... }` (the Swift form) -------------------------------------------------
// 8.4 A2: the block form is now the language's `defer` statement; every other use of the word stays reserved.

#[test]
fn e18_05_defer_block_is_a_statement_other_forms_report_once() {
    let ok = "function g(): void {}\nexport function f(): void { defer { g(); } }\n";
    assert_eq!(codes(ok), Vec::<&str>::new());
    let bare = "function g(): void {}\nexport function f(): void { defer g(); }\n";
    assert_eq!(codes(bare), vec!["OXS-E0900"]);
}

#[test]
fn held_defer_is_reserved_like_await_in_every_name_position() {
    for w in ["defer", "await"] {
        for src in [
            format!("struct S {{ x: i32; }}\nexport function f(o: S): i32 {{ return o.{w}; }}\n"),
            format!("struct S {{ x: i32; }}\nexport function f(): S {{ return {{ {w}: 1 }}; }}\n"),
            format!("enum E {{ {w}, b }}\n"),
            format!("import {{ {w} }} from \"./x\";\n"),
            format!("import {{ x as {w} }} from \"./x\";\n"),
            format!("class C {{ {w}(): void {{}} }}\n"),
            format!("interface I {{ {w}(): void; }}\n"),
            format!("function f<{w}>(x: i32): i32 {{ return x; }}\n"),
        ] {
            assert!(codes(&src).contains(&"OXS-E0900"), "{src:?}: {:?}", codes(&src));
        }
    }
    // a string that happens to say defer is fine (a union tag, a message)
    let src = "type U = { kind: \"defer\"; x: i32 } | { kind: \"b\" };\n";
    assert_eq!(codes(src), Vec::<&str>::new());
}

// ---- probes that held -------------------------------------------------------------------------

#[test]
fn held_positions_and_boundaries() {
    let rlo = '\u{202e}';
    for src in [
        format!("export function f(): string {{ return \"ab{rlo}\n"), // unterminated string
        format!("export function f(): string {{ return `ab{rlo}"),     // unterminated template
        format!("/* ab{rlo}"),                                         // unterminated comment
        format!("export function f(): i32 {{ return 1; }}\n{rlo}"),     // end of file
        format!("// a{rlo}\r\nexport function f(): i32 {{ return 1; }}\r\n"),
        format!("export function f(): string {{ return `a\r\n{rlo}b`; }}\r\n"),
        format!("export function f(): string {{ return `a${{`b{rlo}c`}}d`; }}\n"),
        format!("export function f(x: i32): string {{ return `a${{x{rlo}}}d`; }}\n"),
        "// x\n\u{feff}export function f(): i32 { return 1; }\n".to_string(), // BOM after a comment
        "\u{feff}\u{feff}export function f(): i32 { return 1; }\n".to_string(),
        "#!/usr/bin/env oxi\n\u{feff}export function f(): i32 { return 1; }\n".to_string(),
        "// note\u{2028}return 0;\nexport function f(): i32 { return 1; }\n".to_string(),
        "// note\u{85}x\nexport function f(): i32 { return 1; }\n".to_string(),
    ] {
        let lx = lex(&src, FileId(0));
        assert!(lx.diags.iter().any(|d| d.code == "OXS-E0018"), "{src:?}");
        for d in &lx.diags {
            assert!(src.is_char_boundary(d.span.lo as usize) && src.is_char_boundary(d.span.hi as usize));
        }
    }
    assert_eq!(codes("\u{feff}"), Vec::<&str>::new());
}

#[test]
fn held_literal_fix_keeps_the_meaning_next_to_escapes_and_dollar() {
    for lit in [
        format!("`$${ZW}{{1}}`"),         // `$` + ZW + `{`: still text, not an interpolation
        format!("\"\\\\{ZW}\""),          // escaped backslash then ZW
        format!("`a${{1}}{ZW}${{2}}`"),   // between interpolations
        "\"\u{1f469}\u{200d}\u{1f4bb}\"".to_string(), // ZWJ sequence (stays an error, owner D-51)
    ] {
        let src = format!("export function f(): string {{ return {lit}; }}\n");
        assert!(codes(&src).contains(&"OXS-E0018"), "{src:?}");
        let fixed = apply_e0018_fixes(&src);
        assert_eq!(codes(&fixed), Vec::<&str>::new(), "{fixed:?}");
        assert_eq!(lits(&fixed), lits(&src), "{src:?} -> {fixed:?}");
        assert_eq!(token_kinds(&fixed), token_kinds(&src));
    }
    // an invisible character right after a backslash is an unknown escape (E0013), shown escaped
    let src = format!("export function f(): string {{ return \"\\{ZW}\"; }}\n");
    let (_m, d) = parse_module(&src);
    assert!(d.iter().any(|d| d.code == "OXS-E0013" && d.message.contains("u{200b}")), "{d:?}");
}

// ---- property: inserting invisible characters into literals and comments, then applying the
// fixes, gives back the same token stream, the same comments and the same cooked literals -------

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

fn corpus() -> Vec<String> {
    let d = format!("{}/tests/corpus/valid", env!("CARGO_MANIFEST_DIR"));
    let mut v: Vec<_> = std::fs::read_dir(d)
        .unwrap()
        .filter_map(|e| {
            let p = e.unwrap().path();
            (p.extension().is_some_and(|x| x == "oxs")).then(|| std::fs::read_to_string(&p).unwrap())
        })
        .collect();
    v.sort();
    v
}

#[test]
fn property_fix_preserves_tokens_comments_and_literals() {
    let mut r = Rng(fuzz_seed::seed("bad_actor_e0018_fix_property", 0x5EED_E018_0000_0001));
    let pool = [
        '\u{200b}', '\u{200d}', '\u{202e}', '\u{2066}', '\u{2028}', '\u{feff}', '\u{3164}', '\u{e0041}',
        '\u{fe0f}', '\u{e0100}', '\u{ad}', '\u{0}', '\u{7f}', '\u{85}', '\u{34f}',
    ];
    let files: Vec<String> = corpus().into_iter().filter(|s| codes(s).is_empty()).collect();
    assert_ne!(files.len(), 0, "no clean corpus file");
    let rounds = 400;
    let mut tried = 0;
    for _ in 0..rounds * 10 {
        if tried >= rounds {
            break;
        }
        let src = &files[r.below(files.len())];
        let lx = lex(src, FileId(0));
        // insertion sites: inside string / whole-template bodies and comment bodies
        let mut sites: Vec<(usize, usize)> = Vec::new();
        for t in &lx.tokens {
            if matches!(t.kind, Tk::Str | Tk::TemplateFull) && t.hi > t.lo + 1 {
                sites.push((t.lo as usize + 1, t.hi as usize - 1));
            }
        }
        for c in &lx.comments {
            let (lo, hi) = (c.lo as usize + 2, c.hi as usize);
            let hi = if c.kind == CommentKind::Block { hi - 2 } else { hi };
            if hi >= lo {
                sites.push((lo, hi));
            }
        }
        if sites.is_empty() {
            continue;
        }
        let (lo, hi) = sites[r.below(sites.len())];
        let mut at = lo + r.below(hi - lo + 1);
        while !src.is_char_boundary(at) {
            at -= 1;
        }
        if src.as_bytes()[at.saturating_sub(10)..at].contains(&b'\\') {
            continue; // inside or right after an escape (E0013, not this property)
        }
        let n = 1 + r.below(3);
        let ins: String = (0..n).map(|_| pool[r.below(pool.len())]).collect();
        let bad = format!("{}{ins}{}", &src[..at], &src[at..]);
        let fixed = apply_e0018_fixes(&bad);
        tried += 1;
        let ctx = format!("insert {ins:?} at {at}");
        assert_eq!(codes(&fixed), Vec::<&str>::new(), "{ctx}: {fixed:?}");
        assert_eq!(token_kinds(&fixed), token_kinds(&bad), "{ctx}");
        assert_eq!(comment_kinds(&fixed), comment_kinds(&bad), "{ctx}");
        assert_eq!(lits(&fixed), lits(&bad), "{ctx}");
        let out = format(&fixed).expect("formats");
        assert_eq!(codes(&out), Vec::<&str>::new(), "{ctx}: formatter output");
    }
    assert_eq!(tried, rounds, "too few insertion sites");
}
