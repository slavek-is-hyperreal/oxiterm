//! Stage U.Table: `<table>` lowering, column widths, styling, scrolling body, limits, in
//! whole-cell (TUI) and fractional (GUI) mode. Golden cell snapshots live in `tests/golden_table/`.
//!
//! ```text
//! OXI_BLESS=1 cargo test -p oxiterm-renderer --test table
//! git diff oxiterm-renderer/tests/golden_table/
//! ```
#![allow(clippy::pedantic)]

use std::path::Path;

#[allow(clippy::field_reassign_with_default)]
#[path = "support/dl_dump.rs"]
mod dl_dump;

use oxiterm_proto::dom::{NodeId, TableRole};
use oxiterm_proto::style::{AnsiColor, RenderMode, TerminalProfile};
use oxiterm_renderer::layout::engine::LayoutEngine;
use oxiterm_renderer::parser::THTMLParser;
use oxiterm_renderer::render::display_list::DisplayItem;
use oxiterm_renderer::render::renderer::Renderer;
use oxiterm_renderer::{CellBuffer, LayoutResult, THTMLDocument};

struct R {
    doc: THTMLDocument,
    engine: LayoutEngine,
    layout: LayoutResult,
    buf: CellBuffer,
    w: u16,
    h: u16,
    mode: RenderMode,
}

fn render_mode(src: &str, w: u16, h: u16, mode: RenderMode) -> R {
    let mut doc = THTMLParser::parse_with_mode(src, mode).unwrap();
    let mut engine = LayoutEngine::with_mode(mode);
    engine.set_viewport_rows(h);
    let layout = engine.compute(&mut doc, w, 0, None).unwrap();
    let mut buf = CellBuffer::new(w, h);
    let profile = TerminalProfile { is_web: true, ..Default::default() };
    Renderer::render_frame_mode(&doc, &layout, &mut buf, &profile, None, None, 0, mode);
    R { doc, engine, layout, buf, w, h, mode }
}

fn render(src: &str, w: u16, h: u16) -> R {
    render_mode(src, w, h, RenderMode::Tui)
}

impl R {
    fn rerender(&mut self) {
        self.layout = self.engine.compute(&mut self.doc, self.w, 0, None).unwrap();
        self.buf = CellBuffer::new(self.w, self.h);
        let profile = TerminalProfile { is_web: true, ..Default::default() };
        Renderer::render_frame_mode(&self.doc, &self.layout, &mut self.buf, &profile, None, None, 0, self.mode);
    }
    fn rows(&self) -> Vec<String> {
        (0..self.buf.height as usize)
            .map(|y| {
                self.buf.cells[y * self.buf.width as usize..(y + 1) * self.buf.width as usize]
                    .iter()
                    .filter(|c| !c.skip)
                    .map(|c| c.ch)
                    .collect::<String>()
                    .trim_end()
                    .to_string()
            })
            .collect()
    }
    fn snapshot(&self) -> String {
        self.rows().iter().map(|r| format!("|{r}|\n")).collect()
    }
    /// Column (in chars) where `needle` starts on row `y`.
    fn col_of(&self, y: usize, needle: &str) -> Option<usize> {
        let r = self.rows();
        r[y].find(needle).map(|b| r[y][..b].chars().count())
    }
    fn nodes(&self, role: TableRole) -> Vec<NodeId> {
        let mut v: Vec<NodeId> = self.doc.arena.iter().filter(|(_, n)| n.attrs.table_role == Some(role)).map(|(i, _)| i).collect();
        v.sort();
        v
    }
    fn bg_at(&self, x: usize, y: usize) -> AnsiColor {
        self.buf.cells[y * self.buf.width as usize + x].bg
    }
    fn fg_at(&self, x: usize, y: usize) -> AnsiColor {
        self.buf.cells[y * self.buf.width as usize + x].fg
    }
}

fn check_golden(name: &str, actual: &str) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden_table");
    let path = dir.join(name);
    if std::env::var_os("OXI_BLESS").is_some() {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&path, actual).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(&path).unwrap_or_else(|_| panic!("missing golden {name}; run with OXI_BLESS=1"));
    assert_eq!(expected, actual, "golden {name} differs");
}

const BENCH: &str = r#"<screen>
<style>
table { width: 40; }
th { color: #94a3b8; }
.better { color: #4ade80; }
.worse { color: #f87171; }
</style>
<table>
  <tr><th>Benchmark</th><th align="right">A (ms)</th><th align="right">B (ms)</th><th align="right">Ratio</th></tr>
  <tr><td>sort</td><td align="right">12.4</td><td align="right">10.1</td><td class="better" align="right">0.81</td></tr>
  <tr><td>json_tokenize</td><td align="right">104.25</td><td align="right">98.0</td><td class="better" align="right">0.94</td></tr>
  <tr><td>matmul</td><td align="right">7.0</td><td align="right">9.9</td><td class="worse" align="right">1.41</td></tr>
</table>
</screen>"#;


fn rect(r: &R, id: NodeId) -> oxiterm_renderer::Rect {
    r.layout.nodes[&id]
}

/// Cell boxes of row `row` (0 = first row in document order), in column order.
fn cells_of_row(r: &R, row: usize) -> Vec<NodeId> {
    let mut rows: Vec<NodeId> = r.nodes(TableRole::Row).into_iter().filter(|id| r.layout.nodes.contains_key(id)).collect();
    rows.sort_by(|a, b| {
        let (ra, rb) = (rect(r, *a), rect(r, *b));
        ra.y.partial_cmp(&rb.y).unwrap().then(a.cmp(b))
    });
    r.doc.arena.get(rows[row]).unwrap().children.clone()
}

#[test]
fn static_table_golden_and_alignment() {
    let r = render(BENCH, 40, 8);
    check_golden("bench@40x8.txt", &r.snapshot());
    // Columns line up: the left edge of every cell of a column is the same on every row; the
    // numeric columns are right aligned, so the text of a row ends where the header ends.
    for c in 0..4 {
        let xs: Vec<f32> = (0..4).map(|row| rect(&r, cells_of_row(&r, row)[c]).x).collect();
        assert!(xs.windows(2).all(|w| w[0] == w[1]), "column {c} has one left edge: {xs:?}");
        let ws: Vec<f32> = (0..4).map(|row| rect(&r, cells_of_row(&r, row)[c]).width).collect();
        assert!(ws.windows(2).all(|w| w[0] == w[1]), "column {c} has one width: {ws:?}");
    }
    let rows = r.rows();
    let end = |y: usize, needle: &str| r.col_of(y, needle).unwrap() + needle.chars().count();
    assert_eq!(end(0, "A (ms)"), end(1, "12.4"));
    assert_eq!(end(1, "12.4"), end(2, "104.25"));
    assert_eq!(end(2, "104.25"), end(3, "7.0"));
    assert_eq!(end(0, "Ratio"), end(3, "1.41"));
    assert!(rows[1].starts_with("sort"), "left aligned name: {:?}", rows[1]);
}

#[test]
fn cell_class_colours_and_header_style() {
    let r = render(BENCH, 40, 8);
    let x = r.col_of(1, "0.81").unwrap();
    assert_eq!(r.fg_at(x, 1), AnsiColor::TrueColor(0x4a, 0xde, 0x80), ".better colours the ratio");
    let x = r.col_of(3, "1.41").unwrap();
    assert_eq!(r.fg_at(x, 3), AnsiColor::TrueColor(0xf8, 0x71, 0x71), ".worse colours the ratio");
    let x = r.col_of(0, "Benchmark").unwrap();
    assert_eq!(r.fg_at(x, 0), AnsiColor::TrueColor(0x94, 0xa3, 0xb8), "th rule applies");
    assert!(r.buf.cells[x].bold, "a header cell is bold by default");
    let x = r.col_of(1, "sort").unwrap();
    assert!(!r.buf.cells[40 + x].bold);
}

#[test]
fn cell_background_class_paints_the_whole_cell() {
    let src = r#"<screen><style>.fail { color: #ffffff; background-color: #c0392b; } .pass { background-color: #1e8449; }</style>
<table><tr><th>op</th><th>avx2</th></tr><tr><td>add</td><td class="pass">PASS</td></tr><tr><td>mul</td><td class="fail">FAIL</td></tr></table></screen>"#;
    let r = render(src, 30, 5);
    let (x, y) = (r.col_of(2, "FAIL").unwrap(), 2);
    for dx in 0..4 {
        assert_eq!(r.bg_at(x + dx, y), AnsiColor::TrueColor(0xc0, 0x39, 0x2b));
    }
    assert_eq!(r.fg_at(x, y), AnsiColor::TrueColor(255, 255, 255), "the cell colour reaches the glyphs");
    assert_eq!(r.bg_at(x, y - 1), AnsiColor::TrueColor(0x1e, 0x84, 0x49));
    assert_ne!(r.bg_at(x, y), r.bg_at(0, y), "a neighbour cell is not painted");
}

#[test]
fn box_rules_do_not_style_table_nodes() {
    let src = r#"<screen><style>box { border-style: single; bg: #123456; }</style><table><tr><td>a</td><td>b</td></tr></table></screen>"#;
    let r = render(src, 20, 4);
    let g = r.snapshot();
    assert!(!g.contains('┌') && !g.contains('─'), "lowered nodes are matched as table/tr/td, not as box:\n{g}");
    assert_eq!(r.rows()[0].trim(), "a b");
}

#[test]
fn td_and_tr_selectors_and_hover_style() {
    let src = r#"<screen><style>td { color: #112233; padding-right: 2; } tr:hover { background-color: #445566; }</style><table><tr><td>ab</td><td>cd</td></tr></table></screen>"#;
    let r = render(src, 20, 3);
    let x = r.col_of(0, "ab").unwrap();
    assert_eq!(r.fg_at(x, 0), AnsiColor::TrueColor(0x11, 0x22, 0x33));
    assert_eq!(r.col_of(0, "cd").unwrap() - x, 4, "padding-right 2 from the td rule is the column gap");
    let row = r.nodes(TableRole::Row)[0];
    assert!(r.doc.arena.get(row).unwrap().hover_style.is_some(), "tr:hover resolves for a row");
}

#[test]
fn long_cell_is_cut_at_max_col_and_keeps_its_full_text() {
    let long = "a-very-long-build-target-name-that-keeps-going-and-going";
    let src = format!(r#"<screen><table max-col="10"><tr><th>name</th></tr><tr><td>{long}</td></tr></table></screen>"#);
    let r = render(&src, 40, 4);
    assert_eq!(r.rows()[1].trim(), "a-very-lo~");
    let cell = r.nodes(TableRole::Cell)[0];
    assert_eq!(r.doc.arena.get(cell).unwrap().attrs.alt.as_deref(), Some(long), "the full text stays for the accessibility tree");
}

#[test]
fn wide_table_is_narrowed_to_the_viewport() {
    let src = r#"<screen><table><tr><th>id</th><th>project</th><th>target</th></tr>
<tr><td>1</td><td>aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa</td><td>bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb</td></tr></table></screen>"#;
    let r = render(src, 30, 4);
    for row in r.rows() {
        assert!(row.chars().count() <= 30, "no glyph past the viewport: {row:?}");
    }
    let cells = cells_of_row(&r, 1);
    let total: f32 = cells.iter().map(|c| rect(&r, *c).width).sum();
    assert!(total <= 30.0, "columns fit: {total}");
    assert!(rect(&r, cells[1]).width >= 4.0 && rect(&r, cells[2]).width >= 4.0, "never below the floor");
    // The two long columns were narrowed to a common level, the short one keeps its width.
    assert_eq!(rect(&r, cells[0]).width, 3.0);
    // The text is clipped to its cell: the two long columns do not run into each other.
    let row = &r.rows()[1];
    assert!(row.contains("aaaa") && row.contains("bbbb"));
    let x_b = r.col_of(1, "bbbb").unwrap() as f32;
    assert_eq!(x_b, rect(&r, cells[2]).x, "the third column starts at its own cell");
    check_golden("narrow@30x4.txt", &r.snapshot());
}

#[test]
fn fixed_width_header_cell_fixes_the_column() {
    let src = r#"<screen><table><tr><th width="12">id</th><th>x</th></tr><tr><td>1</td><td>y</td></tr></table></screen>"#;
    let r = render(src, 30, 3);
    assert_eq!(r.col_of(0, "x").unwrap() - r.col_of(0, "id").unwrap(), 12);
}

#[test]
fn wide_unicode_aligns_by_display_width() {
    let src = "<screen><table><tr><th>名前</th><th align=\"right\">n</th></tr><tr><td>日本語</td><td align=\"right\">1</td></tr><tr><td>ab</td><td align=\"right\">22</td></tr></table></screen>";
    let r = render(src, 30, 4);
    let cells: Vec<f32> = (0..3).map(|row| rect(&r, cells_of_row(&r, row)[1]).x).collect();
    assert!(cells.windows(2).all(|w| w[0] == w[1]), "the second column starts at one x: {cells:?}");
    assert_eq!(rect(&r, cells_of_row(&r, 0)[0]).width, 7.0, "3 wide chars = 6 cells + the gap");
    check_golden("unicode@30x4.txt", &r.snapshot());
}

#[test]
fn control_and_bidi_characters_in_cells_are_neutralised() {
    let src = "<screen><table><tr><td>a\u{1b}[31mb\u{202e}c</td></tr></table></screen>";
    let r = render(src, 30, 2);
    assert_eq!(r.rows()[0].trim(), "a [31mbc");
}

#[test]
fn body_scrolls_under_a_fixed_head() {
    let mut body = String::new();
    for i in 1..=12 {
        body.push_str(&format!("<tr><td>t{i:02}</td><td>ok</td></tr>"));
    }
    let src = format!(r#"<screen><style>table {{ height: 6; overflow-y: scroll; }}</style><table><tr><th>target</th><th>st</th></tr>{body}</table></screen>"#);
    let mut r = render(&src, 20, 8);
    let words = |r: &R, y: usize| r.rows()[y].split_whitespace().collect::<Vec<_>>().join(" ");
    assert_eq!(words(&r, 0), "target st");
    assert_eq!(words(&r, 1), "t01 ok");
    check_golden("scroll_top@20x8.txt", &r.snapshot());
    let b = r.nodes(TableRole::Body)[0];
    assert!(r.doc.arena.get(b).unwrap().style.overflow_y.scrolls(), "the scroll style moved to the body");
    let t = r.nodes(TableRole::Table)[0];
    assert!(!r.doc.arena.get(t).unwrap().style.overflow_y.clips(), "the table itself does not clip (the head stays)");
    assert!(r.engine.scroll_box_by(b, 4));
    r.rerender();
    assert_eq!(words(&r, 0), "target st", "the head stays in place");
    assert_eq!(words(&r, 1), "t05 ok", "the body moved by 4 rows");
    check_golden("scroll_mid@20x8.txt", &r.snapshot());
    // The header and body columns line up (the scrollbar column is outside both).
    let head = cells_of_row(&r, 0);
    let first = cells_of_row(&r, 1);
    assert_eq!(rect(&r, head[1]).x, rect(&r, first[1]).x);
}

#[test]
fn clickable_row_is_hit_through_any_cell() {
    let src = r#"<screen><table><tr event-htmx="open_build:b1"><td>b1</td><td>ok</td></tr></table></screen>"#;
    let r = render(src, 20, 3);
    let row = r.nodes(TableRole::Row)[0];
    assert_eq!(r.doc.arena.get(row).unwrap().attrs.event_htmx.as_deref(), Some("open_build:b1"));
    let hit = r.engine.hit_test(1, 0).unwrap();
    let mut cur = hit;
    let mut found = false;
    for _ in 0..4 {
        if cur == row {
            found = true;
        }
        let n = r.doc.arena.iter().find(|(_, n)| n.children.contains(&cur)).map(|(i, _)| i);
        match n {
            Some(p) => cur = p,
            None => break,
        }
    }
    assert!(found, "a click on a cell reaches the row's action by walking up");
}

#[test]
fn archaic_levels_keep_the_columns() {
    use oxiterm_proto::style::ArchaicLevel;
    use oxiterm_renderer::render::archaic::downgrade_buffer;
    let r = render(BENCH, 40, 8);
    let plain = r.rows();
    for level in [ArchaicLevel::A1, ArchaicLevel::A2, ArchaicLevel::A3, ArchaicLevel::A4] {
        let b = downgrade_buffer(&r.buf, level);
        let rows: Vec<String> = (0..b.height as usize)
            .map(|y| b.cells[y * b.width as usize..(y + 1) * b.width as usize].iter().filter(|c| !c.skip).map(|c| c.ch).collect::<String>().trim_end().to_string())
            .collect();
        for y in 0..4 {
            assert_eq!(rows[y], plain[y], "{level:?}: an ASCII table is the same text row {y}");
        }
    }
}

// ---- GUI mode ---------------------------------------------------------------------------------

#[test]
fn gui_mode_has_the_same_columns_and_a_display_list() {
    let tui = render(BENCH, 40, 8);
    let gui = render_mode(BENCH, 40, 8, RenderMode::Gui);
    for row in 0..4 {
        let (a, b) = (cells_of_row(&tui, row), cells_of_row(&gui, row));
        for c in 0..4 {
            let (ra, rb) = (rect(&tui, a[c]), rect(&gui, b[c]));
            assert_eq!((ra.x, ra.width), (rb.x, rb.width), "row {row} col {c}: mono GUI = TUI geometry");
        }
    }
    let profile = TerminalProfile { is_web: true, ..Default::default() };
    let mut buf = CellBuffer::new(40, 8);
    let dl = Renderer::render_frame_mode(&gui.doc, &gui.layout, &mut buf, &profile, None, None, 0, RenderMode::Gui);
    let texts: Vec<&DisplayItem> = dl.items.iter().filter(|i| matches!(i, DisplayItem::Text { .. })).collect();
    assert!(texts.len() >= 16, "every cell paints its text: {}", texts.len());
}

#[cfg(feature = "text-shaping")]
#[test]
fn gui_proportional_font_columns_still_line_up() {
    let src = BENCH.replace("table { width: 40; }", "table { width: 40; font-family: sans-serif; }");
    let gui = render_mode(&src, 40, 8, RenderMode::Gui);
    for c in 0..4 {
        let xs: Vec<f32> = (0..4).map(|row| rect(&gui, cells_of_row(&gui, row)[c]).x).collect();
        assert!(xs.windows(2).all(|w| (w[0] - w[1]).abs() < 1e-4), "column {c}: {xs:?}");
    }
}

// ---- parse errors and limits ------------------------------------------------------------------

fn parse_err(src: &str) -> String {
    THTMLParser::parse(src).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("expected an error for {src}"))
}

#[test]
fn malformed_tables_are_refused_with_a_message() {
    assert!(parse_err("<screen><table><thead><tr><th>a</th></tr></thead></table></screen>").contains("<thead> is not supported"));
    assert!(parse_err("<screen><thead><tr><th>a</th></tr></thead></screen>").contains("<thead> is not supported"));
    assert!(parse_err("<screen><table><caption>x</caption></table></screen>").contains("<caption> is not supported"));
    assert!(parse_err("<screen><tr><td>a</td></tr></screen>").contains("must be inside <table>"));
    assert!(parse_err("<screen><td>a</td></screen>").contains("must be inside <table>"));
    assert!(parse_err("<screen><table><td>a</td></table></screen>").contains("may only contain <tr>"));
    assert!(parse_err("<screen><table><tr><box>a</box></tr></table></screen>").contains("may only contain <th> and <td>"));
    assert!(parse_err("<screen><table><tr><td><table><tr><td>a</td></tr></table></td></tr></table></screen>").contains("cannot be nested"));
    assert!(parse_err(r#"<screen><table row-action="set:{id}=1"><tr><td>a</td></tr></table></screen>"#).contains("{id} may only follow"));
    assert!(parse_err(r#"<screen><table row-action="page-{id}.thtml"><tr><td>a</td></tr></table></screen>"#).contains("{id} may only follow"));
    assert!(parse_err(r#"<screen><table row-action=""><tr><td>a</td></tr></table></screen>"#).contains("must not be empty"));
    let wide = format!("<screen><table><tr>{}</tr></table></screen>", "<td>x</td>".repeat(65));
    assert!(parse_err(&wide).contains("limit is 64"));
    let huge = format!("<screen><table>{}</table></screen>", format!("<tr>{}</tr>", "<td>x</td>".repeat(64)).repeat(320));
    assert!(parse_err(&huge).contains("more than 20000 cells"));
}

#[test]
fn row_action_templates() {
    use oxiterm_renderer::table::{row_action_for, valid_id, validate_row_action};
    assert!(validate_row_action("open_build").is_ok());
    assert!(validate_row_action("set:selected={id}").is_ok());
    assert!(validate_row_action("set:{id}").is_err());
    assert!(validate_row_action("a={id};b={id}").is_err());
    // BA-UT-05: without `{id}` the id lands after the last sub-action's `:`; for a built-in verb that is a state key.
    for bad in ["inc", "dec", "toggle", "set", "append", "clear", "open", "inc:count", "set:sel", "open_build;toggle", "x,clear", " inc "] {
        assert!(validate_row_action(bad).is_err(), "{bad:?} lets data choose a key");
    }
    for ok in ["open_build", "inc_build", "app:toggle", "toggle:x;open_build", "inc:count={id}"] {
        assert!(validate_row_action(ok).is_ok(), "{ok:?}");
    }
    assert_eq!(row_action_for("open_build", "b-12").as_deref(), Some("open_build:b-12"));
    assert_eq!(row_action_for("set:selected={id}", "b-12").as_deref(), Some("set:selected=b-12"));
    for bad in ["", "a;b", "a,b", "a:b", "a=b", "x.thtml", "open:x", "a b", "../x", &"a".repeat(65), "é"] {
        assert!(!valid_id(bad), "{bad:?}");
        assert_eq!(row_action_for("go", bad), None);
    }
}

#[test]
fn near_miss_tag_names_are_not_table_tags() {
    // `<tdx>`, `<trx>`, `<th2>` and `<textarea>` are not table tags and never become a cell.
    for src in ["<screen><tdx>a</tdx></screen>", "<screen><trx>a</trx></screen>", "<screen><th2>a</th2></screen>", "<screen><textarea>a</textarea></screen>", "<screen><tablet>a</tablet></screen>"] {
        let doc = THTMLParser::parse(src).unwrap();
        assert!(doc.arena.iter().all(|(_, n)| n.attrs.table_role.is_none()), "{src}");
    }
    // Tag names are case-insensitive like the rest of the markup parser accepts them.
    let doc = THTMLParser::parse("<screen><table><tr><td>a</td></tr></table></screen>").unwrap();
    assert_eq!(doc.arena.iter().filter(|(_, n)| n.attrs.table_role == Some(TableRole::Cell)).count(), 1);
}

#[test]
fn a_large_table_lays_out_within_budget() {
    // 64 columns x 300 rows = 19,200 cells: the most a table may have.
    let row = format!("<tr>{}</tr>", (0..64).map(|c| format!("<td>c{c}</td>")).collect::<String>());
    let src = format!("<screen><table>{}</table></screen>", row.repeat(300));
    let t = std::time::Instant::now();
    let mut doc = THTMLParser::parse(&src).unwrap();
    let parsed = t.elapsed();
    let mut engine = LayoutEngine::new();
    engine.set_cross_check(false);
    let t = std::time::Instant::now();
    engine.compute(&mut doc, 80, 0, None).unwrap();
    let first = t.elapsed();
    let t = std::time::Instant::now();
    engine.compute(&mut doc, 80, 0, None).unwrap();
    let second = t.elapsed();
    eprintln!("U.Table large: parse {parsed:?}, layout {first:?}, relayout {second:?}");
    assert!(first.as_secs() < 60 && second.as_secs() < 60);
}

#[test]
fn empty_and_ragged_tables_do_not_panic() {
    for src in [
        "<screen><table></table></screen>",
        "<screen><table><tr></tr></table></screen>",
        "<screen><table><tr><td></td><td></td></tr><tr><td>a</td></tr></table></screen>",
        "<screen><table><tr><th>h</th></tr></table></screen>",
        "<screen><table><tr><td><text>x</text><button>y</button></td></tr></table></screen>",
    ] {
        let r = render(src, 20, 4);
        let _ = r.snapshot();
    }
}


// ---- incremental layout ---------------------------------------------------------------------

/// The engine's cross-check (`set_cross_check(true)`) lays the document out from scratch after
/// every compute and panics unless the kept tree gives bit-identical rectangles. Random edits to
/// cell text, cell classes' widths, rows and the viewport must never make the column plan and
/// the kept Taffy tree disagree.
#[test]
fn incremental_layout_with_tables_equals_a_rebuild_under_random_edits() {
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn below(&mut self, n: u64) -> u64 {
            self.next() % n.max(1)
        }
    }
    let demo = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/demos/table.thtml")).unwrap();
    for mode in [RenderMode::Tui, RenderMode::Gui] {
        for seed in [1u64, 12, 777] {
            let mut doc = THTMLParser::parse_with_mode(&demo, mode).unwrap();
            let mut engine = LayoutEngine::with_mode(mode);
            engine.set_cross_check(true);
            let mut rng = Rng(0x9E37_79B9_7F4A_7C15 ^ seed.wrapping_mul(0xD6E8_FEB8_6659_FD93));
            let (mut cols, rows) = (80u16, 24u16);
            for step in 0..60 {
                for _ in 0..rng.below(4) {
                    let ids: Vec<NodeId> = doc.arena.iter().map(|(i, _)| i).collect();
                    let id = ids[rng.below(ids.len() as u64) as usize];
                    match rng.below(6) {
                        0 => {
                            // text of a leaf (cells: any width from 0 to 60 cells)
                            let w = rng.below(60) as usize;
                            let n = doc.arena.get_mut(id).unwrap();
                            if n.text.is_some() {
                                n.text = Some("x".repeat(w));
                            }
                        }
                        1 => {
                            let w = 1 + rng.below(30);
                            let n = doc.arena.get_mut(id).unwrap();
                            if n.attrs.table_role.is_some_and(|r| r.is_cell()) {
                                n.style.width = Some(w as f32);
                            }
                        }
                        2 => {
                            // drop a row from its body
                            let n = doc.arena.get(id).unwrap();
                            if n.attrs.table_role == Some(TableRole::Body) && !n.children.is_empty() {
                                let k = rng.below(n.children.len() as u64) as usize;
                                doc.arena.get_mut(id).unwrap().children.remove(k);
                            }
                        }
                        3 => {
                            // duplicate a row (a fresh subtree) into its body
                            let n = doc.arena.get(id).unwrap();
                            if n.attrs.table_role == Some(TableRole::Body) && !n.children.is_empty() {
                                let src = n.children[rng.below(n.children.len() as u64) as usize];
                                let sub = doc.clone_subtree(src).unwrap();
                                // re-allocate the cloned subtree into this arena
                                fn graft(doc: &mut THTMLDocument, from: &THTMLDocument, id: NodeId) -> NodeId {
                                    let mut node = from.arena.get(id).unwrap().clone();
                                    let kids: Vec<NodeId> = node.children.clone();
                                    node.children.clear();
                                    let new = doc.arena.alloc(node);
                                    for k in kids {
                                        let c = graft(doc, from, k);
                                        doc.arena.get_mut(new).unwrap().children.push(c);
                                    }
                                    new
                                }
                                let copy = graft(&mut doc, &sub, sub.root);
                                doc.arena.get_mut(id).unwrap().children.push(copy);
                            }
                        }
                        4 => cols = 20 + rng.below(100) as u16,
                        _ => {
                            let n = doc.arena.get_mut(id).unwrap();
                            if n.attrs.table_role == Some(TableRole::Table) {
                                n.attrs.max_col = Some(4 + rng.below(40) as u16);
                            }
                        }
                    }
                }
                engine.set_viewport_rows(rows);
                engine.compute(&mut doc, cols, 0, None).unwrap_or_else(|e| panic!("{mode:?} seed {seed} step {step}: {e}"));
            }
            let s = engine.stats();
            assert!(s.cross_checked >= 60 && s.incremental > 0, "{s:?}: the incremental path was really taken");
        }
    }
}


// ---- display-list goldens (GUI) --------------------------------------------------------------

#[test]
fn gui_display_list_goldens() {
    let (list, _, _) = dl_dump::render(BENCH, RenderMode::Gui, 40, 8);
    let dump = dl_dump::dump(&list);
    assert!(dump.contains("Benchmark") || dump.lines().count() > 10, "a table paints text items");
    check_golden("dl-bench-gui@40x8.txt", &dump);
    #[cfg(feature = "text-shaping")]
    {
        let sans = BENCH.replace("table { width: 40; }", "table { width: 40; font-family: sans-serif; }");
        let (list, _, _) = dl_dump::render(&sans, RenderMode::Gui, 40, 8);
        let dump = dl_dump::dump(&list);
        assert!(list.items.iter().any(|i| matches!(i, DisplayItem::Text { shaped: Some(_), .. })), "proportional cells are shaped runs");
        check_golden("dl-bench-sans-gui@40x8.txt", &dump);
    }
}

// ---- hostile numbers ---------------------------------------------------------------------------

#[test]
fn hostile_widths_and_paddings_stay_cheap() {
    use oxiterm_renderer::table::fit_columns;
    let t = std::time::Instant::now();
    // The plan itself, with the numbers a page can reach.
    for fixed in [4.0e9f32, 1.0e9, f32::MAX, f32::INFINITY, f32::NAN] {
        let w = fit_columns(&[10.0, 12.0, 8.0], &[Some(fixed), None, None], 30.0);
        assert!(w.iter().all(|x| x.is_finite() && *x >= 0.0 && *x <= 1000.0), "{fixed}: {w:?}");
        let w = fit_columns(&[f32::INFINITY, f32::NAN, 1.0e12], &[None, None, None], f32::NAN);
        assert!(w.iter().all(|x| x.is_finite()), "{w:?}");
    }
    assert_eq!(fit_columns(&[10.0, 10.0], &[None, None], 100.0), vec![10.0, 10.0]);
    assert_eq!(fit_columns(&[30.0, 30.0], &[None, None], 40.0), vec![20.0, 20.0]);
    assert_eq!(fit_columns(&[30.0, 6.0], &[None, None], 20.0), vec![14.0, 6.0]);
    assert_eq!(fit_columns(&[30.0, 30.0], &[Some(50.0), None], 20.0), vec![50.0, 4.0], "over budget: the floor");
    // And through the whole pipeline: markup, cascade, plan, Taffy, paint.
    for src in [
        r#"<screen><table><tr><th width="4000000000">a</th><th>b</th></tr><tr><td>1</td><td>2</td></tr></table></screen>"#,
        r#"<screen><style>th { width: 1000000000; } td { padding-right: 1000000000; padding-left: 1000000000; }</style><table><tr><th>a</th><th>b</th></tr><tr><td>1</td><td>2</td></tr></table></screen>"#,
        r#"<screen><table style="width: 1000000000;"><tr><td>1</td><td>2</td></tr></table></screen>"#,
        r#"<screen><table style="padding: 100000;"><tr><td>1</td><td>2</td></tr></table></screen>"#,
    ] {
        for mode in [RenderMode::Tui, RenderMode::Gui] {
            let _ = render_mode(src, 40, 6, mode);
        }
    }
    assert!(t.elapsed().as_secs() < 30, "bounded work: {:?}", t.elapsed());
}

#[test]
fn table_tags_match_exactly_like_every_other_tag() {
    // A case-insensitive open with a literal close tag swallowed the rest of the page without a message.
    for src in [
        "<screen><table><TR><td>a</td></TR></table><text>after</text></screen>",
        "<screen><TABLE><tr><td>a</td></tr></TABLE><text>after</text></screen>",
        "<screen><table><tr><TD>a</TD></tr></table><text>after</text></screen>",
    ] {
        let r = THTMLParser::parse(src);
        assert!(r.is_err(), "an upper-case table tag is an unknown tag, not a silently dropped row: {src}");
    }
}

#[test]
fn a_cell_holds_text_or_text_and_button_only() {
    for bad in ["<input bind-value=\"k\"/>", "<box style=\"width: 30;\">x</box>", "<img src=\"a.png\" width=\"4\" height=\"2\"/>", "<diagram src=\"a.mmd\" alt=\"d\" width=\"4\" height=\"2\"/>", "<for each=\"k\"><text>{item}</text></for>"] {
        let src = format!("<screen><table><tr><td>{bad}</td></tr></table></screen>");
        assert!(parse_err(&src).contains("a table cell may only hold"), "{bad}");
    }
    let ok = render("<screen><table><tr><td><text>a</text><button>b</button></td></tr></table></screen>", 20, 2);
    assert!(ok.rows()[0].contains('a'));
}

// ---- fuzz-ish: random fragments, random cuts ------------------------------------------------

#[test]
fn random_table_markup_never_panics() {
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
    }
    const FRAGS: &[&str] = &[
        "<table>", "</table>", "<tr>", "</tr>", "<th>", "</th>", "<td>", "</td>", "<TR>", "</TD>", "<thead>", "</thead>", "<caption>",
        "<table rows=\"k\" row-action=\"go\">", "<table rows=\"k\" row-action=\"set:{id}=1\">", "<table max-col=\"4\">", "<table max-col=\"x\">", "<td align=\"right\">", "<td align=\"bogus\">",
        "<th width=\"9\">", "<th width=\"99999999999\">", "<td class=\"a b\">", "<tr event-htmx=\"x\">", "<td event-htmx=\"y\">", "<text>", "</text>", "<button>", "</button>", "<box>", "</box>", "<for each=\"k\">", "</for>",
        "<td/>", "<tr/>", "<table/>", "<", ">", "</", "/>", "=\"", "\"", "&lt;", "&amp;",
        "abc", " ", "\n", "\t", "\u{1b}[31m", "\u{0}", "名前", "e\u{301}\u{301}", "\u{200d}", "\u{202e}", "😀", "a-very-long-cell-text-that-needs-cutting-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    ];
    let mut rng = Rng(0xA076_1D64_78BD_642F);
    let (mut ok, mut err) = (0, 0);
    for _ in 0..1500 {
        let mut src = String::from("<screen>");
        for _ in 0..(1 + rng.next() % 40) {
            src.push_str(FRAGS[(rng.next() % FRAGS.len() as u64) as usize]);
        }
        if rng.next().is_multiple_of(3) {
            let mut cut = (rng.next() % (src.len() as u64 + 1)) as usize;
            while !src.is_char_boundary(cut) {
                cut -= 1;
            }
            src.truncate(cut);
        }
        match std::panic::catch_unwind(|| THTMLParser::parse(&src)) {
            Err(_) => panic!("parser panicked on {src:?}"),
            Ok(Err(_)) => err += 1,
            Ok(Ok(mut doc)) => {
                ok += 1;
                for mode in [RenderMode::Tui, RenderMode::Gui] {
                    let mut d = THTMLParser::parse_with_mode(&src, mode).unwrap_or_else(|_| doc.clone());
                    let mut engine = LayoutEngine::with_mode(mode);
                    let layout = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| engine.compute(&mut d, 30, 0, None))).unwrap_or_else(|_| panic!("layout panicked on {src:?}"));
                    if let Ok(layout) = layout {
                        let mut buf = CellBuffer::new(30, 8);
                        let profile = TerminalProfile { is_web: true, ..Default::default() };
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| Renderer::render_frame_mode(&d, &layout, &mut buf, &profile, None, None, 0, mode))).unwrap_or_else(|_| panic!("render panicked on {src:?}"));
                    }
                }
                let _ = &mut doc;
            }
        }
    }
    assert!(ok > 100 && err > 100, "both outcomes are exercised: ok {ok}, err {err}");
}

#[test]
fn row_action_and_rows_go_through_the_event_htmx_sanitiser() {
    let doc = THTMLParser::parse(r#"<screen><table rows="k`x" row-action="go(1)\&lt;"><tr><td>a</td></tr></table></screen>"#).unwrap();
    let t = doc.arena.iter().find(|(_, n)| n.attrs.table_role == Some(TableRole::Table)).map(|(_, n)| n).unwrap();
    assert_eq!(t.attrs.rows.as_deref(), Some("kx"));
    assert!(t.attrs.row_action.as_deref().unwrap().chars().all(|c| !"()<>\\`'\"".contains(c)), "{:?}", t.attrs.row_action);
}
