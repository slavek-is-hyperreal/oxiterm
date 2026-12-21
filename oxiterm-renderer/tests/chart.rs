//! Stage U.Chart: `<chart>` markup, plan, cell painter (all archaic levels), display-list painter
//! (GUI), limits and hostile values. Golden snapshots live in `tests/golden_chart/`.
//!
//! ```text
//! OXI_BLESS=1 cargo test -p oxiterm-renderer --test chart
//! git diff oxiterm-renderer/tests/golden_chart/
//! ```
#![allow(clippy::pedantic)]

use std::path::Path;

#[allow(clippy::field_reassign_with_default)]
#[path = "support/dl_dump.rs"]
mod dl_dump;

use oxiterm_proto::dom::{ChartData, ChartKind, ChartNum, ChartSeries};
use oxiterm_proto::style::{AnsiColor, ArchaicLevel, RenderMode, TerminalProfile};
use oxiterm_renderer::chart::{self, RawSeries};
use oxiterm_renderer::layout::engine::LayoutEngine;
use oxiterm_renderer::parser::THTMLParser;
use oxiterm_renderer::render::display_list::DisplayItem;
use oxiterm_renderer::render::renderer::Renderer;
use oxiterm_renderer::CellBuffer;

struct R {
    buf: CellBuffer,
}

fn render_level(src: &str, w: u16, h: u16, level: ArchaicLevel) -> R {
    let mut doc = THTMLParser::parse(src).unwrap();
    let mut engine = LayoutEngine::with_mode(RenderMode::Tui);
    engine.set_viewport_rows(h);
    let layout = engine.compute(&mut doc, w, 0, None).unwrap();
    let mut buf = CellBuffer::new(w, h);
    let profile = TerminalProfile { is_web: true, archaic_level: level, ..Default::default() };
    Renderer::render_frame_mode(&doc, &layout, &mut buf, &profile, None, None, 0, RenderMode::Tui);
    R { buf }
}

fn render(src: &str, w: u16, h: u16) -> R {
    render_level(src, w, h, ArchaicLevel::A0)
}

impl R {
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
}

fn check_golden(name: &str, actual: &str) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden_chart");
    let path = dir.join(name);
    if std::env::var_os("OXI_BLESS").is_some() {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&path, actual).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(&path).unwrap_or_else(|_| panic!("missing golden {name}; run with OXI_BLESS=1"));
    assert_eq!(expected, actual, "golden {name} differs");
}

fn page(chart: &str) -> String {
    format!("<screen><style>chart {{ width: 40; }}</style>{chart}</screen>")
}

const BARS_V: &str = r#"<chart type="bar" names="A,B" labels="sort,json,matmul,fft" values="12,30,7,20;10,35,9.9,18" ref="25" ref-label="limit" unit="ms" style="height: 12;"/>"#;
const BARS_H: &str = r#"<chart type="bar" orient="h" names="A,B" labels="sort,json_tokenize,matmul" values="0.81,0.94,1.41;1,1,1" ref="1" style="height: 10;"/>"#;
const LINE: &str = r#"<chart type="line" names="build" labels="b1,b2,b3,b4,b5,b6,b7,b8" values="3,4,3.5,9,4,4.2,3.8,5" unit="s" style="height: 10;"/>"#;

// ---- markup ---------------------------------------------------------------------------------

#[test]
fn markup_errors_are_refused_with_a_message() {
    let cases = [
        (r#"<chart type="pie" values="1"/>"#, "type"),
        (r#"<chart values="1,x"/>"#, "not a number"),
        (r#"<chart values="1" series="k"/>"#, "series"),
        (r#"<chart orient="x" values="1"/>"#, "orient"),
        (r#"<chart legend="x" values="1"/>"#, "legend"),
        (r#"<chart values="1" colors="nope"/>"#, "colour"),
        (r#"<chart values="1" min="5" max="2"/>"#, "below"),
        (r#"<chart values="1" ref="abc"/>"#, "ref"),
        (r#"<chart values="1" ref="1e99"/>"#, "out of range"),
        (r#"<chart values="1">text</chart>"#, "no content"),
        (r#"<chart values="1"><text>x</text></chart>"#, "no content"),
        (r#"<chart label-key="k" values="1"/>"#, "label-key"),
        (r#"<chart labels="a"/>"#, "labels"),
        (r#"<table><tr><td><chart values="1"/></td></tr></table>"#, ""),
    ];
    for (src, needle) in cases {
        let err = THTMLParser::parse(&format!("<screen>{src}</screen>")).err().unwrap_or_else(|| panic!("{src} must be refused")).to_string();
        assert!(err.contains(needle), "{src}: {err}");
    }
}

#[test]
fn a_tag_that_only_starts_like_chart_is_not_a_chart() {
    let doc = THTMLParser::parse("<screen><box><text>x</text></box></screen>").unwrap();
    assert!(doc.arena.iter().all(|(_, n)| n.attrs.chart.is_none()));
    // `<chartx>` is not the chart element: it is read as text like any unknown tag
    let doc = THTMLParser::parse(r#"<screen><box><chartx values="1"></chartx></box></screen>"#).unwrap();
    assert!(doc.arena.iter().all(|(_, n)| n.attrs.chart.is_none()));
}

#[test]
fn default_sizes_and_the_tcss_selector() {
    let doc = THTMLParser::parse(r#"<screen><style>chart { color: #112233; }</style><chart values="1,2,3"/><chart type="spark" values="1,2,3,4,5"/></screen>"#).unwrap();
    let charts: Vec<_> = doc.arena.iter().filter(|(_, n)| n.attrs.chart.is_some()).map(|(_, n)| n).collect();
    assert_eq!(charts.len(), 2);
    assert!(charts.iter().all(|n| n.style.fg == AnsiColor::TrueColor(0x11, 0x22, 0x33)), "the `chart` tag selector applies");
    let bar = charts.iter().find(|n| n.attrs.chart.as_ref().unwrap().kind == ChartKind::Bar).unwrap();
    let spark = charts.iter().find(|n| n.attrs.chart.as_ref().unwrap().kind == ChartKind::Spark).unwrap();
    assert_eq!(bar.style.height, Some(chart::DEFAULT_ROWS));
    assert_eq!((spark.style.width, spark.style.height), (Some(5.0), Some(1.0)));
}

// ---- cell mode goldens ----------------------------------------------------------------------

#[test]
fn bars_vertical_golden() {
    let r = render(&page(BARS_V), 40, 12);
    check_golden("bars_v@40x12.txt", &r.snapshot());
    let rows = r.rows().join("\n");
    assert!(rows.contains("sort") && rows.contains("matmul"), "category labels");
    assert!(rows.contains("┈"), "the reference line shows where no bar covers it");
}

#[test]
fn bars_horizontal_golden() {
    let r = render(&page(BARS_H), 40, 10);
    check_golden("bars_h@40x10.txt", &r.snapshot());
    assert!(r.rows().join("\n").contains("json_tokenize"));
}

fn thirty_by_two() -> String {
    let a: Vec<String> = (0..30).map(|i| format!("{:.2}", 0.5 + f64::from((i * 7) % 11) / 8.0)).collect();
    let b: Vec<String> = (0..30).map(|i| format!("{:.2}", 0.5 + f64::from((i * 5 + 3) % 11) / 8.0)).collect();
    let l: Vec<String> = (0..30).map(|i| format!("bench_{i}")).collect();
    format!(r#"<chart type="bar" orient="h" names="engine A,engine B" labels="{}" values="{};{}" ref="1" ref-label="parity" style="height: 34;"/>"#, l.join(","), a.join(","), b.join(","))
}

#[test]
fn thirty_benchmarks_of_two_engines_fit_one_row_each() {
    let r = render(&page(&thirty_by_two()), 40, 34);
    check_golden("bars_30x2@40x34.txt", &r.snapshot());
    let rows = r.rows().join("\n");
    assert!(rows.contains("bench_0") && rows.contains("bench_29") && !rows.contains("more"), "{rows}");
    assert!(rows.contains('▀') || rows.contains('▄'));
    let (list, _, _) = dl_dump::render(&page(&thirty_by_two()), RenderMode::Gui, 40, 34);
    let fills = list.items.iter().filter(|i| matches!(i, DisplayItem::Fill { fg, bg, .. } if fg == bg && matches!(fg, AnsiColor::TrueColor(..)))).count();
    assert_eq!(fills, 60, "one rectangle per bar");
}

#[test]
fn line_golden_uses_braille() {
    let r = render(&page(LINE), 40, 10);
    check_golden("line@40x10.txt", &r.snapshot());
    let rows = r.rows().join("\n");
    assert!(rows.chars().any(|c| ('\u{2801}'..='\u{28ff}').contains(&c)), "braille dots");
    assert!(rows.contains("b1") && rows.contains("b8"), "first and last label");
}

#[test]
fn spark_is_one_row_of_blocks() {
    let r = render(&page(r#"<chart type="spark" values="1,3,2,8,5,5,9,1" style="width: 8;"/>"#), 8, 2);
    let rows = r.rows();
    assert_eq!(rows[0], "▁▃▂▇▅▅█▁", "{rows:?}");
    assert!(rows[1].is_empty());
    // fewer columns than points: the newest points
    let r = render(&page(r#"<chart type="spark" values="1,3,2,8,5,5,9,1" style="width: 4;"/>"#), 4, 2);
    assert_eq!(r.rows()[0], "▅▅█▁");
}

#[test]
fn series_colours_and_palette() {
    let r = render(&page(BARS_V), 40, 12);
    // two series, two default palette colours on the bars
    let used = |r: &R| -> std::collections::BTreeSet<String> { r.buf.cells.iter().filter(|c| c.ch == '█').map(|c| format!("{:?}", c.fg)).collect() };
    assert_eq!(used(&r).len(), 2, "{:?}", used(&r));
    assert!(used(&r).contains("TrueColor(76, 154, 255)") && used(&r).contains("TrueColor(255, 140, 66)"));
    let own = render(&page(&BARS_V.replace("names=", r##"colors="#ff0000,#00ff00" names="##)), 40, 12);
    assert!(used(&own).contains("TrueColor(255, 0, 0)") && used(&own).contains("TrueColor(0, 255, 0)"));
}

#[test]
fn empty_and_tiny_charts_say_so() {
    let r = render(&page(r#"<chart type="line" series="k" style="height: 8;"/>"#), 40, 8);
    assert!(r.rows()[0].starts_with("no data"), "{:?}", r.rows());
    let r = render(&page(r#"<chart values="1,2" style="width: 11; height: 3;"/>"#), 11, 4);
    assert!(r.rows()[0].starts_with("chart t"), "{:?}", r.rows());
}

#[test]
fn bars_that_do_not_fit_are_counted() {
    let vals: Vec<String> = (0..60).map(|i| format!("{}", i + 1)).collect();
    let src = format!(r#"<chart values="{}" style="height: 8;"/>"#, vals.join(","));
    let r = render(&page(&src), 40, 8);
    let rows = r.rows().join("\n");
    assert!(rows.contains("more"), "{rows}");
}

#[test]
fn a_chart_inside_a_scrolling_box_is_clipped_with_it() {
    let src = format!("<screen><style>chart {{ width: 30; height: 10; }} .s {{ height: 4; overflow-y: scroll; width: 34; }}</style><box class=\"s\">{BARS_V}</box></screen>");
    let r = render(&src, 40, 8);
    // nothing painted below the box (rows 4..)
    assert!(r.rows()[4..].iter().all(|l| l.is_empty()), "{:?}", r.rows());
}

// ---- archaic levels -------------------------------------------------------------------------

#[test]
fn archaic_levels_print_the_numbers() {
    let src = page(&BARS_V.replace("height: 12", "height: 16"));
    for level in [ArchaicLevel::A3, ArchaicLevel::A4, ArchaicLevel::A5] {
        let r = render_level(&src, 40, 16, level);
        let rows = r.rows().join("\n");
        assert!(rows.contains("sort: A=12ms, B=10ms"), "{level:?}: {rows}");
        assert!(rows.contains("reference") || rows.contains("limit"), "{level:?}: {rows}");
        assert!(!rows.contains('█') && !rows.chars().any(|c| ('\u{2800}'..='\u{28ff}').contains(&c)), "{level:?} draws no graphics");
    }
    let line = render_level(&page(LINE), 40, 10, ArchaicLevel::A4);
    let rows = line.rows().join("\n");
    assert!(rows.contains("8 points, min 3s, max 9s, last 5s"), "{rows}");
    // A2 draws bars (CP437 blocks) but text for lines (no braille)
    let a2 = render_level(&page(BARS_V), 40, 12, ArchaicLevel::A2).rows().join("\n");
    assert!(a2.contains('█') || a2.contains('▄'), "{a2}");
    let a2l = render_level(&page(LINE), 40, 10, ArchaicLevel::A2).rows().join("\n");
    assert!(a2l.contains("points, min"), "{a2l}");
    // A1 keeps the full drawing
    let a1 = render_level(&page(LINE), 40, 10, ArchaicLevel::A1).rows().join("\n");
    assert!(a1.chars().any(|c| ('\u{2801}'..='\u{28ff}').contains(&c)));
}

#[test]
fn a_short_box_cuts_the_text_form_and_says_how_much() {
    let src = page(&BARS_V.replace("height: 12", "height: 4"));
    let r = render_level(&src, 40, 4, ArchaicLevel::A5);
    let rows = r.rows();
    assert_eq!(rows.len(), 4);
    assert!(rows[3].starts_with("(+") && rows[3].contains("more lines"), "{rows:?}");
}

#[test]
fn spark_in_a_table_cell_is_text_that_degrades_to_ascii() {
    let spark = chart::spark_text(&[1.0, 5.0, 2.0, 9.0].map(ChartNum::new), 10);
    assert_eq!(spark, "▁▅▂█");
    // the block glyphs have fallbacks at A2..A5 (no `?`)
    for level in [ArchaicLevel::A2, ArchaicLevel::A3, ArchaicLevel::A4, ArchaicLevel::A5] {
        for ch in spark.chars().chain("▅▆▇".chars()) {
            let f = oxiterm_renderer::render::archaic::fallback_glyph_1col(ch, level);
            assert_ne!(f, '?', "{ch} at {level:?}");
        }
    }
}

// ---- display list (GUI) ---------------------------------------------------------------------

#[test]
fn gui_bars_are_fills_and_lines_are_paths() {
    let (list, _, _) = dl_dump::render(&page(BARS_V), RenderMode::Gui, 40, 12);
    let fills = list.items.iter().filter(|i| matches!(i, DisplayItem::Fill { fg, bg, .. } if fg == bg && matches!(fg, AnsiColor::TrueColor(..)))).count();
    assert_eq!(fills, 8, "one rectangle per bar (4 groups x 2 series)");
    assert!(list.items.iter().any(|i| matches!(i, DisplayItem::Path { stroke: Some(_), .. })), "the reference line is a path");
    check_golden("dl-bars-gui@40x12.txt", &dl_dump::dump(&list));
    let (list, _, _) = dl_dump::render(&page(LINE), RenderMode::Gui, 40, 10);
    let paths = list.items.iter().filter(|i| matches!(i, DisplayItem::Path { .. })).count();
    assert_eq!(paths, 1, "one path per series");
    let cmds = list.items.iter().find_map(|i| if let DisplayItem::Path { cmds, .. } = i { Some(cmds.len()) } else { None }).unwrap();
    assert_eq!(cmds, 8);
    check_golden("dl-line-gui@40x10.txt", &dl_dump::dump(&list));
}

#[test]
fn gui_and_cell_mode_show_the_same_texts() {
    let (list, _, _) = dl_dump::render(&page(BARS_H), RenderMode::Gui, 40, 10);
    let mut texts = String::new();
    for i in &list.items {
        if let DisplayItem::Text { glyphs, .. } = i {
            texts.extend(glyphs.iter().map(|g| g.ch));
            texts.push(' ');
        }
    }
    assert!(texts.contains("json_tokenize") && texts.contains("matmul"), "{texts}");
}

#[test]
fn a_long_series_is_reduced_to_two_points_per_column() {
    // 2000 points, a single spike: the spike survives the reduction
    let mut vals: Vec<String> = (0..2000).map(|i| format!("{}", 5 + (i % 3))).collect();
    vals[1234] = "100".into();
    let src = format!(r#"<chart type="line" values="{}" style="height: 10;"/>"#, vals.join(","));
    let (list, _, _) = dl_dump::render(&page(&src), RenderMode::Gui, 40, 10);
    let cmds = list.items.iter().find_map(|i| if let DisplayItem::Path { cmds, .. } = i { Some(cmds.len()) } else { None }).unwrap();
    assert!(cmds <= 2 * 2 * 40, "{cmds} path commands for a 40-column chart");
    // cell mode: the spike reaches the top row of the plot
    let r = render(&page(&src), 40, 10);
    let first_plot_row = r.rows()[0].clone();
    assert!(first_plot_row.chars().any(|c| ('\u{2801}'..='\u{28ff}').contains(&c)), "{:?}", r.rows());
}

// ---- limits and hostile values --------------------------------------------------------------

#[test]
fn limits_are_applied_and_counted() {
    let raw: Vec<RawSeries> = (0..12).map(|i| RawSeries { name: format!("s{i}"), values: (0..3000).map(f64::from).collect(), labels: vec![] }).collect();
    let d = chart::assemble(ChartKind::Line, &[], raw.clone(), vec![]);
    assert_eq!((d.series.len(), d.omitted_series, d.omitted_points), (8, 4, 1000));
    assert!(d.series.iter().all(|s| s.values.len() == chart::MAX_POINTS));
    // a time series keeps its newest points, categories keep the first
    assert_eq!(d.series[0].values[0].get(), Some(1000.0));
    let d = chart::assemble(ChartKind::Bar, &[], raw, vec![]);
    assert_eq!(d.series[0].values[0].get(), Some(0.0));
    let text = chart::text_lines(&oxiterm_proto::dom::ChartSpec { data: d, ..spec_of(ChartKind::Bar) }, None).join("\n");
    assert!(text.contains("4 series not shown") && text.contains("1000 points not shown"), "{text}");
}

fn spec_of(kind: ChartKind) -> oxiterm_proto::dom::ChartSpec {
    chart::spec_from_attrs(&[("values".to_string(), "1".to_string())], Some(match kind {
        ChartKind::Bar => "bar",
        ChartKind::Line => "line",
        ChartKind::Spark => "spark",
    }))
    .unwrap()
}

#[test]
fn nan_infinity_and_huge_values_are_gaps() {
    let hostile = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e300, -1e300, f64::MAX, f64::MIN, 1.0e15 + 1.0];
    for v in hostile {
        assert_eq!(ChartNum::new(v).get(), None, "{v}");
    }
    assert_eq!(ChartNum::new(1.0e15).get(), Some(1.0e15));
    assert_eq!(ChartNum::new(-0.0), ChartNum::new(0.0));
    // every kind, every orientation, with gaps and with a range that would overflow if it were not clamped
    for (ty, orient) in [("bar", "v"), ("bar", "h"), ("line", "v"), ("spark", "v")] {
        let src = page(&format!(r#"<chart type="{ty}" orient="{orient}" values="1,-,-5,1e15,-1e15,nan,2,3" ref="1e14" style="height: 10;"/>"#));
        let r = render(&src, 40, 10);
        assert!(!r.rows().iter().all(|l| l.is_empty()), "{ty}/{orient} paints something");
        let (list, _, _) = dl_dump::render(&src, RenderMode::Gui, 40, 10);
        for item in &list.items {
            match item {
                DisplayItem::Fill { rect, .. } => assert!(rect.x.is_finite() && rect.y.is_finite() && rect.w.is_finite() && rect.h.is_finite(), "{item:?}"),
                DisplayItem::Path { cmds, .. } => {
                    for c in cmds {
                        if let oxiterm_renderer::render::display_list::PathCmd::MoveTo(p) | oxiterm_renderer::render::display_list::PathCmd::LineTo(p) = c {
                            assert!(p.x.is_finite() && p.y.is_finite(), "{ty}: {c:?}");
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

#[test]
fn all_values_equal_and_all_missing() {
    for vals in ["5,5,5,5", "0,0,0", "-,-,-", "-3,-3"] {
        for ty in ["bar", "line", "spark"] {
            let src = page(&format!(r#"<chart type="{ty}" values="{vals}" style="height: 8;"/>"#));
            let r = render(&src, 40, 8);
            assert!(r.rows().iter().any(|l| !l.is_empty()), "{ty} {vals}");
            let (list, _, _) = dl_dump::render(&src, RenderMode::Gui, 40, 8);
            assert!(!list.items.is_empty());
        }
    }
}

#[test]
fn labels_cannot_inject_control_characters_or_widths() {
    let evil = "a\u{1b}[31mred\u{7}\u{202e}rtl\u{4e2d}\u{200b}z";
    let t = chart::clean_text(evil, 40);
    assert!(!t.chars().any(|c| c.is_control()), "{t:?}");
    assert!(!t.contains('\u{202e}') && !t.contains('\u{200b}'));
    assert!(t.contains('?'), "a wide character takes one cell as `?`: {t:?}");
    let long = chart::clean_text(&"x".repeat(500), 40);
    assert_eq!(long.chars().count(), 40);
    assert!(long.ends_with('~'));
    // through the page: the label cannot move the cursor or recolour the terminal
    let src = page(&format!(r#"<chart values="1,2" labels="{evil},ok" style="height: 8;"/>"#));
    let r = render(&src, 40, 8);
    assert!(r.buf.cells.iter().all(|c| !c.ch.is_control()));
}

#[test]
fn hostile_sizes_stay_cheap_and_never_panic() {
    let spec = oxiterm_proto::dom::ChartSpec {
        data: ChartData {
            series: (0..8).map(|j| ChartSeries { name: format!("s{j}"), values: (0..2000).map(|i| ChartNum::new(f64::from(i % 97) * f64::from(j + 1))).collect() }).collect(),
            labels: (0..2000).map(|i| format!("label {i}")).collect(),
            ..Default::default()
        },
        ..spec_of(ChartKind::Line)
    };
    let t = std::time::Instant::now();
    for (w, h) in [(0u16, 0u16), (1, 1), (11, 3), (12, 4), (80, 24), (512, 256), (600, 300), (u16::MAX, u16::MAX)] {
        for kind in [ChartKind::Bar, ChartKind::Line] {
            for orient in [oxiterm_proto::dom::ChartOrient::Vertical, oxiterm_proto::dom::ChartOrient::Horizontal] {
                let s = oxiterm_proto::dom::ChartSpec { kind, orient, ..spec.clone() };
                let p = chart::plan(&s, w, h);
                assert!(p.cols <= chart::MAX_PLAN_COLS && p.rows <= chart::MAX_PLAN_ROWS);
                let mut buf = CellBuffer::new(80.min(w.max(1)), 24.min(h.max(1)));
                chart::paint_cells(&s, None, -5, -3, w, h, &mut buf, ArchaicLevel::A0);
                let items = chart::gui_items(&s, oxiterm_proto::dom::NodeId(1), 0.0, 0.0, f32::from(w), f32::from(h), AnsiColor::Reset, AnsiColor::Reset);
                assert!(items.len() < 20_000, "{} items", items.len());
            }
        }
    }
    assert!(t.elapsed().as_secs() < 20, "{:?}", t.elapsed());
    // hostile TCSS sizes
    for style in ["width: 4000000000; height: 4000000000;", "width: -5; height: -5;", "width: 0; height: 0;"] {
        let src = format!(r#"<screen><chart values="1,2,3" style="{style}"/></screen>"#);
        let _ = render(&src, 40, 10);
        let _ = dl_dump::render(&src, RenderMode::Gui, 40, 10);
    }
}

#[test]
fn random_specs_never_panic() {
    // a small deterministic generator: random kinds, sizes, ranges, gaps
    let mut x: u64 = 0x2545_f491_4f6c_dd1d;
    let mut next = move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    for _ in 0..400 {
        let kind = [ChartKind::Bar, ChartKind::Line, ChartKind::Spark][(next() % 3) as usize];
        let mut s = spec_of(kind);
        s.orient = if next() % 2 == 0 { oxiterm_proto::dom::ChartOrient::Vertical } else { oxiterm_proto::dom::ChartOrient::Horizontal };
        let n = (next() % 70) as usize;
        let ns = 1 + (next() % 9) as usize;
        let pick = |r: u64| match r % 9 {
            0 => f64::NAN,
            1 => f64::INFINITY,
            2 => 1e300,
            3 => 0.0,
            4 => -7.5,
            _ => (r % 1000) as f64 / 7.0,
        };
        let raw: Vec<RawSeries> = (0..ns).map(|_| RawSeries { values: (0..n).map(|_| pick(next())).collect(), ..Default::default() }).collect();
        s.data = chart::assemble(kind, &[], raw, (0..n).map(|i| format!("l{i}")).collect());
        if next() % 3 == 0 {
            s.reference = Some(ChartNum::new(pick(next())));
        }
        if next() % 5 == 0 {
            s.min = Some(ChartNum::new(pick(next())));
            s.max = Some(ChartNum::new(pick(next())));
        }
        let (w, h) = ((next() % 100) as u16, (next() % 40) as u16);
        let mut buf = CellBuffer::new(100, 40);
        let level = [ArchaicLevel::A0, ArchaicLevel::A2, ArchaicLevel::A4][(next() % 3) as usize];
        chart::paint_cells(&s, Some("t"), 0, 0, w, h, &mut buf, level);
        let _ = chart::gui_items(&s, oxiterm_proto::dom::NodeId(1), 1.5, 2.5, f32::from(w), f32::from(h), AnsiColor::Reset, AnsiColor::Reset);
        let _ = chart::text_summary(&s, Some("t"));
    }
}

#[test]
fn text_summary_is_capped_and_complete_for_small_charts() {
    let s = {
        let mut s = spec_of(ChartKind::Bar);
        s.data = chart::assemble(ChartKind::Bar, &["A".into(), "B".into()], vec![RawSeries { values: vec![1.0, 2.5], ..Default::default() }, RawSeries { values: vec![3.0, f64::NAN], ..Default::default() }], vec!["x".into(), "y".into()]);
        s.unit = "ms".into();
        s
    };
    let t = chart::text_summary(&s, Some("Benchmarks"));
    assert_eq!(t, "Benchmarks\nbar chart, 2 series, 2 categories\nx: A=1ms, B=3ms\ny: A=2.5ms, B=n/a");
    let big = {
        let mut s = spec_of(ChartKind::Bar);
        s.data = chart::assemble(ChartKind::Bar, &[], vec![RawSeries { values: (0..2000).map(f64::from).collect(), ..Default::default() }], (0..2000).map(|i| format!("category number {i}")).collect());
        s
    };
    assert!(chart::text_summary(&big, None).chars().count() <= chart::MAX_SUMMARY_CHARS);
}

#[test]
fn number_formatting() {
    for (v, s) in [(0.0, "0"), (12.4, "12.4"), (1250.0, "1250"), (0.5, "0.5"), (3.2, "3.2"), (123456.0, "123456"), (1.5e6, "1.5e6"), (0.0004, "4.0e-4"), (-2.0, "-2"), (f64::NAN, "n/a")] {
        assert_eq!(chart::fmt_num(v), s, "{v}");
    }
}

#[test]
fn the_demo_page_renders_in_every_mode_and_level() {
    const DEMO: &str = include_str!("../../examples/demos/chart.thtml");
    let r = render(DEMO, 80, 120);
    let rows = r.rows().join("\n");
    assert!(rows.contains("bench_0") || rows.contains("sort"), "{rows}");
    assert!(rows.contains("▁") || rows.contains("▂") || rows.contains("█"), "the sparkline row");
    assert!(!rows.contains("more"), "no chart of the demo is cut:\n{rows}");
    for level in [ArchaicLevel::A2, ArchaicLevel::A3, ArchaicLevel::A5] {
        let r = render_level(DEMO, 80, 120, level);
        assert!(r.rows().join("\n").contains("sort"), "{level:?}");
    }
    let (list, _, _) = dl_dump::render(DEMO, RenderMode::Gui, 80, 120);
    assert!(list.items.iter().any(|i| matches!(i, DisplayItem::Fill { fg, bg, .. } if fg == bg && matches!(fg, AnsiColor::TrueColor(..)))));
}

/// Prints the cost of one cell-mode and one GUI frame (parse excluded) of the two worst-case charts of the
/// stage; run with `--release -- --nocapture` for the numbers in the spec. The assertion only guards a runaway.
#[test]
fn render_cost_of_300_points_and_30_by_2_bars() {
    let pts: Vec<String> = (0..300).map(|i| format!("{:.1}", 20.0 + f64::from(i % 17) * 1.5)).collect();
    let line = page(&format!(r#"<chart type="line" values="{}" style="height: 12; width: 76;"/>"#, pts.join(",")));
    let bars = page(&thirty_by_two());
    for (label, src, h) in [("300-point line", line, 14u16), ("30x2 bars", bars, 36u16)] {
        for mode in [RenderMode::Tui, RenderMode::Gui] {
            let mut doc = THTMLParser::parse_with_mode(&src, mode).unwrap();
            let mut engine = LayoutEngine::with_mode(mode);
            engine.set_viewport_rows(h);
            let layout = engine.compute(&mut doc, 80, 0, None).unwrap();
            let profile = TerminalProfile { is_web: true, ..Default::default() };
            let n = 200;
            let t = std::time::Instant::now();
            for _ in 0..n {
                let mut buf = CellBuffer::new(80, h);
                Renderer::render_frame_mode(&doc, &layout, &mut buf, &profile, None, None, 0, mode);
            }
            let per = t.elapsed() / n;
            eprintln!("U.Chart {label}, {mode:?}: {per:?} per frame (render only)");
            assert!(per.as_millis() < 100);
        }
    }
}
