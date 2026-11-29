//! Phone fix 3: a `*_mobile.thtml` page must fit the narrowest phone grid. A 360 CSS px phone at
//! device pixel ratio 2 has 37 columns (cell = round(9.6 * dpr) device px); a fixed `width` above
//! the budget (page root 48, panels 44, ...) overflows the grid and the right edge is cut off,
//! because boxes with a fixed width are never clamped to the viewport.

use std::path::{Path, PathBuf};

/// Widest fixed width allowed in a mobile page: 37 columns minus one for rounding.
const MOBILE_MAX_FIXED_WIDTH: u32 = 36;

fn mobile_pages(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            mobile_pages(&p, out);
        } else if p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.ends_with("_mobile.thtml")) {
            out.push(p);
        }
    }
}

/// Every `width: N` (not `min-width`/`max-width`/`border-width`) in `src`.
fn fixed_widths(src: &str) -> Vec<u32> {
    let mut out = Vec::new();
    let b = src.as_bytes();
    let mut i = 0;
    while let Some(off) = src[i..].find("width:") {
        let at = i + off;
        let prev = if at == 0 { b' ' } else { b[at - 1] };
        let digits: String = src[at + 6..].trim_start().chars().take_while(char::is_ascii_digit).collect();
        if !(prev == b'-' || prev.is_ascii_alphanumeric() || prev == b'_') {
            if let Ok(n) = digits.parse() {
                out.push(n);
            }
        }
        i = at + 6;
    }
    out
}

#[test]
fn fixed_widths_parser() {
    assert_eq!(fixed_widths("style=\"width: 48; max-width: 90; border-width: 2; height: 3;\" .a { width:20; }"), vec![48, 20]);
}

#[test]
fn mobile_pages_fit_the_narrowest_phone_grid() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples");
    let mut pages = Vec::new();
    mobile_pages(&root, &mut pages);
    assert!(pages.len() >= 10, "found only {} mobile pages", pages.len());
    let mut bad = Vec::new();
    for p in &pages {
        let src = std::fs::read_to_string(p).unwrap();
        for w in fixed_widths(&src) {
            if w > MOBILE_MAX_FIXED_WIDTH {
                bad.push(format!("{}: width: {w}", p.strip_prefix(&root).unwrap().display()));
            }
        }
    }
    assert!(bad.is_empty(), "fixed widths above {MOBILE_MAX_FIXED_WIDTH} columns overflow a 360 px phone: {bad:?}");
}
