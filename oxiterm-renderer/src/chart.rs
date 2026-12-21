//! `<chart>` support (stage U.Chart): the limits, the model builders, the text form, the plan
//! (where everything goes, in whole cells) and the two painters (cell grid and display list).
//!
//! A chart is one `Box` node with a [`ChartSpec`] in its attributes (no node per bar or point, so a
//! live update never allocates or frees nodes). The size of the box comes from TCSS, never from the
//! data, so a patch changes only what is painted. See `docs/stages/U.Chart/spec.md`.

use crate::render::buffer::{Cell, CellBuffer};
use crate::render::display_list::{DisplayItem, Glyph, Modifiers, PathCmd, PointF, RectF};
use crate::render::unicode::UnicodeWidthCache;
use oxiterm_proto::dom::{
    ChartData, ChartKind, ChartLegend, ChartNum, ChartOrient, ChartSeries, ChartSpec, NodeId,
};
use oxiterm_proto::style::{AnsiColor, ArchaicLevel};

/// Most series of one chart (more are dropped and counted).
pub const MAX_SERIES: usize = 8;
/// Most points of one series (bars: the first ones are kept, lines and sparklines: the last ones).
pub const MAX_POINTS: usize = 2000;
/// Longest category label, in cells.
pub const MAX_LABEL: u16 = 40;
/// Longest series name, in cells.
pub const MAX_NAME: u16 = 24;
/// Longest `unit`, in cells.
pub const MAX_UNIT: u16 = 8;
/// Widest plan: a box wider than this is painted in its first `MAX_PLAN_COLS` columns.
pub const MAX_PLAN_COLS: u16 = 512;
/// Tallest plan.
pub const MAX_PLAN_ROWS: u16 = 256;
/// Rows of a bar or line chart without a TCSS `height`.
pub const DEFAULT_ROWS: f32 = 12.0;
/// Columns of a sparkline without a TCSS `width` (and without static values).
pub const DEFAULT_SPARK_COLS: f32 = 20.0;
/// Widest sparkline text, in characters.
pub const MAX_SPARK_COLS: usize = 200;
/// Longest text form (accessibility label), in characters.
pub const MAX_SUMMARY_CHARS: usize = 4000;
/// Smallest area a bar or line chart is drawn in; smaller boxes show a one-line notice.
const MIN_COLS: u16 = 12;
const MIN_ROWS: u16 = 4;

const PALETTE: [AnsiColor; MAX_SERIES] = [
    AnsiColor::TrueColor(76, 154, 255),
    AnsiColor::TrueColor(255, 140, 66),
    AnsiColor::TrueColor(80, 200, 120),
    AnsiColor::TrueColor(200, 100, 220),
    AnsiColor::TrueColor(240, 200, 60),
    AnsiColor::TrueColor(90, 200, 210),
    AnsiColor::TrueColor(230, 90, 100),
    AnsiColor::TrueColor(160, 160, 160),
];
/// Colour of the reference line.
const REF_COLOR: AnsiColor = AnsiColor::TrueColor(235, 90, 90);

/// Colour of series `i`: the author's `colors` first, then the built-in palette.
pub fn series_color(spec: &ChartSpec, i: usize) -> AnsiColor {
    spec.colors.get(i).copied().unwrap_or(PALETTE[i % MAX_SERIES])
}

// ---------------------------------------------------------------------------------------------
// Building the model
// ---------------------------------------------------------------------------------------------

/// Text of a label or name for a chart: control characters become a space, bidi controls are
/// dropped, every character takes exactly one cell (a wide character becomes `?`, a zero-width one
/// is dropped), at most `max` cells (cut with `~`).
pub fn clean_text(s: &str, max: u16) -> String {
    let (t, _) = crate::table::sanitize_cell(s, max);
    let w = UnicodeWidthCache::get();
    t.chars()
        .filter_map(|c| match w.width(c) {
            0 => None,
            1 => Some(c),
            _ => Some('?'),
        })
        .collect()
}

/// A token of a number list: a number, or "missing" for `-`, `n/a`, `nan`, an empty token and
/// anything that is not a number.
fn parse_token(t: &str) -> f64 {
    t.trim().parse::<f64>().unwrap_or(f64::NAN)
}

/// Numbers separated by comma, semicolon or whitespace (a decimal point only). Tokens that are
/// not numbers are "missing" (NaN). At most `MAX_POINTS * 4` tokens are read, so a huge item stays cheap.
pub fn parse_number_list(s: &str) -> Vec<f64> {
    s.split(|c: char| c == ',' || c == ';' || c.is_whitespace()).filter(|t| !t.is_empty()).take(MAX_POINTS * 4).map(parse_token).collect()
}

/// A series before the limits are applied.
#[derive(Debug, Clone, Default)]
pub struct RawSeries {
    /// Name from the item (empty: use `names` of the markup).
    pub name: String,
    /// Values; NaN for a missing one.
    pub values: Vec<f64>,
    /// Labels the item brought (the first item that has labels wins).
    pub labels: Vec<String>,
}

/// Applies the limits and the sanitising to raw series and labels (spec section 5). `names` are the
/// names from the markup.
pub fn assemble(kind: ChartKind, names: &[String], raw: Vec<RawSeries>, labels: Vec<String>) -> ChartData {
    let omitted_series = raw.len().saturating_sub(MAX_SERIES) as u32;
    let mut omitted_points = 0usize;
    let mut cut_head = 0usize;
    let mut item_labels: Vec<String> = Vec::new();
    let mut series = Vec::new();
    for (i, r) in raw.into_iter().take(MAX_SERIES).enumerate() {
        let cut = r.values.len().saturating_sub(MAX_POINTS);
        omitted_points = omitted_points.max(cut);
        // A time series keeps its newest points, categories keep the first ones.
        let (skip, take) = if kind == ChartKind::Bar { (0, MAX_POINTS) } else { (cut, MAX_POINTS) };
        cut_head = cut_head.max(skip);
        let values = r.values.iter().skip(skip).take(take).map(|v| ChartNum::new(*v)).collect();
        if item_labels.is_empty() && !r.labels.is_empty() {
            item_labels = r.labels;
        }
        let name = if r.name.is_empty() { names.get(i).cloned().unwrap_or_default() } else { clean_text(&r.name, MAX_NAME) };
        series.push(ChartSeries { name, values });
    }
    let labels = if labels.is_empty() { item_labels } else { labels };
    let longest = series.iter().map(|s| s.values.len()).max().unwrap_or(0);
    let labels: Vec<String> = labels.iter().skip(if kind == ChartKind::Bar { 0 } else { cut_head }).take(longest).map(|l| clean_text(l, MAX_LABEL)).collect();
    ChartData { series, labels, omitted_series, omitted_points: omitted_points as u32 }
}

fn bad(attr: &str, why: &str) -> String {
    format!("<chart> attribute `{attr}`: {why}")
}

fn parse_number_attr(attr: &str, v: &str) -> Result<ChartNum, String> {
    let f: f64 = v.trim().parse().map_err(|_| bad(attr, &format!("`{v}` is not a number")))?;
    match ChartNum::new(f).get() {
        Some(_) => Ok(ChartNum::new(f)),
        None => Err(bad(attr, &format!("`{v}` is out of range (finite, at most 1e15 in magnitude)"))),
    }
}

fn parse_color_attr(v: &str) -> Result<AnsiColor, String> {
    let c = crate::parser::tcss::parse_color_strict(v.trim()).ok_or_else(|| bad("colors", &format!("`{v}` is not a colour (#rrggbb, a name or 0..255)")))?;
    Ok(c)
}

/// Builds the model from the attributes of `<chart>` (spec section 3). `attrs` are the raw
/// `(name, value)` pairs. Errors are page errors with a message for the author.
pub fn spec_from_attrs(attrs: &[(String, String)], kind: Option<&str>) -> Result<ChartSpec, String> {
    let get = |k: &str| attrs.iter().rev().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
    let kind = match kind.map(str::trim).unwrap_or("bar") {
        "bar" => ChartKind::Bar,
        "line" => ChartKind::Line,
        "spark" => ChartKind::Spark,
        other => return Err(bad("type", &format!("`{other}` is not bar, line or spark"))),
    };
    let orient = match get("orient").map(str::trim) {
        None | Some("v" | "vertical") => ChartOrient::Vertical,
        Some("h" | "horizontal") => ChartOrient::Horizontal,
        Some(o) => return Err(bad("orient", &format!("`{o}` is not v or h"))),
    };
    let legend = match get("legend").map(str::trim) {
        None | Some("auto") => ChartLegend::Auto,
        Some("on" | "true") => ChartLegend::On,
        Some("off" | "false") => ChartLegend::Off,
        Some(o) => return Err(bad("legend", &format!("`{o}` is not auto, on or off"))),
    };
    let series_key = get("series").map(|k| crate::parser::thtml::sanitize_htmx_value(k).trim().to_string()).filter(|k| !k.is_empty());
    let label_key = get("label-key").map(|k| crate::parser::thtml::sanitize_htmx_value(k).trim().to_string()).filter(|k| !k.is_empty());
    if series_key.is_some() && get("values").is_some() {
        return Err(bad("series", "cannot be combined with `values` (static data or a state key, not both)"));
    }
    if label_key.is_some() && series_key.is_none() {
        return Err(bad("label-key", "needs `series` (a chart with static `values` takes `labels`)"));
    }
    let names: Vec<String> = get("names").map(|n| n.split(',').take(MAX_SERIES).map(|s| clean_text(s.trim(), MAX_NAME)).collect()).unwrap_or_default();
    let mut colors = Vec::new();
    if let Some(c) = get("colors") {
        for part in c.split(',').take(MAX_SERIES) {
            colors.push(parse_color_attr(part)?);
        }
    }
    let reference = get("ref").map(|v| parse_number_attr("ref", v)).transpose()?;
    let min = get("min").map(|v| parse_number_attr("min", v)).transpose()?;
    let max = get("max").map(|v| parse_number_attr("max", v)).transpose()?;
    if let (Some(a), Some(b)) = (min.and_then(ChartNum::get), max.and_then(ChartNum::get)) {
        if a >= b {
            return Err(bad("min", "must be below `max`"));
        }
    }
    let labels: Vec<String> = get("labels").map(|l| l.split(',').take(MAX_POINTS).map(|s| clean_text(s.trim(), MAX_LABEL)).collect()).unwrap_or_default();
    let mut data = ChartData::default();
    if let Some(v) = get("values") {
        let mut raw = Vec::new();
        for part in v.split(';').take(MAX_SERIES * 2) {
            let mut vals = Vec::new();
            for tok in part.split(|c: char| c == ',' || c.is_whitespace()).filter(|t| !t.is_empty()).take(MAX_POINTS * 4) {
                let f = match tok.parse::<f64>() {
                    Ok(f) => f,
                    Err(_) if matches!(tok.to_ascii_lowercase().as_str(), "-" | "n/a" | "nan" | "null") => f64::NAN,
                    Err(_) => return Err(bad("values", &format!("`{tok}` is not a number (use `-` for a gap)"))),
                };
                vals.push(f);
            }
            raw.push(RawSeries { values: vals, ..Default::default() });
        }
        data = assemble(kind, &names, raw, labels.clone());
    } else if !labels.is_empty() && series_key.is_none() {
        return Err(bad("labels", "needs `values` or `series`"));
    }
    Ok(ChartSpec {
        kind,
        orient,
        series_key,
        label_key,
        names,
        colors,
        reference,
        ref_label: get("ref-label").map(|s| clean_text(s, MAX_NAME)).unwrap_or_default(),
        min,
        max,
        unit: get("unit").map(|s| clean_text(s, MAX_UNIT)).unwrap_or_default(),
        legend,
        labels,
        data,
    })
}

/// Default box of a chart without TCSS size: `(width, height)` in cells, `None` = as the layout gives.
pub fn default_size(spec: &ChartSpec) -> (Option<f32>, f32) {
    match spec.kind {
        ChartKind::Spark => {
            let n = spec.data.series.first().map_or(0, |s| s.values.len());
            (Some(if n > 0 { n.min(MAX_SPARK_COLS) as f32 } else { DEFAULT_SPARK_COLS }), 1.0)
        }
        _ => (None, DEFAULT_ROWS),
    }
}

// ---------------------------------------------------------------------------------------------
// Numbers and the text form
// ---------------------------------------------------------------------------------------------

/// A number for an axis or the text form: at most four significant digits, no trailing zeros,
/// scientific notation beyond a million or below a thousandth.
pub fn fmt_num(v: f64) -> String {
    if !v.is_finite() {
        return "n/a".into();
    }
    let a = v.abs();
    if a != 0.0 && !(0.001..1.0e6).contains(&a) {
        return format!("{v:.1e}");
    }
    let dec = if a >= 100.0 || a == 0.0 { 0 } else if a >= 10.0 { 1 } else if a >= 1.0 { 2 } else { 3 };
    let s = format!("{v:.dec$}");
    if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s }
}

fn with_unit(spec: &ChartSpec, v: f64) -> String {
    format!("{}{}", fmt_num(v), spec.unit)
}

fn value_text(spec: &ChartSpec, v: ChartNum) -> String {
    v.get().map_or_else(|| "n/a".to_string(), |x| with_unit(spec, x))
}

fn series_name(spec: &ChartSpec, i: usize) -> String {
    let n = &spec.data.series[i].name;
    if n.is_empty() { format!("series {}", i + 1) } else { n.clone() }
}

fn valid(s: &ChartSeries) -> impl Iterator<Item = f64> + '_ {
    s.values.iter().filter_map(|v| v.get())
}

/// "name: N points, min a, max b, last c" for series `j`.
fn series_stat(spec: &ChartSpec, j: usize) -> String {
    let d = &spec.data;
    let s = &d.series[j];
    let (mut lo, mut hi, mut cnt) = (f64::INFINITY, f64::NEG_INFINITY, 0usize);
    for v in valid(s) {
        lo = lo.min(v);
        hi = hi.max(v);
        cnt += 1;
    }
    let last = s.values.last().map_or_else(|| "n/a".to_string(), |v| value_text(spec, *v));
    let name = if d.series.len() == 1 && s.name.is_empty() { String::new() } else { format!("{}: ", series_name(spec, j)) };
    if cnt == 0 {
        format!("{name}{} points, no numbers", s.values.len())
    } else {
        format!("{name}{} points, min {}, max {}, last {last}", s.values.len(), with_unit(spec, lo), with_unit(spec, hi))
    }
}

/// The plain-text form of a chart: the numbers (accessibility label, archaic levels). `title` is the
/// accessible name (`alt`). Lines are not cut here.
pub fn text_lines(spec: &ChartSpec, title: Option<&str>) -> Vec<String> {
    text_lines_upto(spec, title, usize::MAX)
}

/// [`text_lines`], but the category lines stop once the text holds more than `budget` characters
/// (counting a line break per line): [`text_summary`] cuts there anyway, and it runs for every
/// chart on every ARIA key build (BA-UC-04: 8 series x 2000 categories took milliseconds).
fn text_lines_upto(spec: &ChartSpec, title: Option<&str>, budget: usize) -> Vec<String> {
    let mut out = Vec::new();
    let d = &spec.data;
    if let Some(t) = title.map(str::trim).filter(|t| !t.is_empty()) {
        out.push(clean_text(t, 120));
    }
    let kind = match spec.kind {
        ChartKind::Bar => "bar",
        ChartKind::Line => "line",
        ChartKind::Spark => "sparkline",
    };
    if d.series.iter().all(|s| s.values.is_empty()) {
        out.push(format!("{kind} chart: no data"));
        return out;
    }
    let mut notes = Vec::new();
    if d.omitted_series > 0 {
        notes.push(format!("{} series not shown", d.omitted_series));
    }
    if d.omitted_points > 0 {
        notes.push(format!("{} points not shown", d.omitted_points));
    }
    let tail = if notes.is_empty() { String::new() } else { format!(" ({})", notes.join(", ")) };
    match spec.kind {
        ChartKind::Bar => {
            let n = d.series.iter().map(|s| s.values.len()).max().unwrap_or(0);
            out.push(format!("bar chart, {} series, {n} categories{tail}", d.series.len()));
            let mut used: usize = out.iter().map(|l| l.chars().count() + 1).sum();
            for i in 0..n {
                if used > budget {
                    break;
                }
                let label = d.labels.get(i).cloned().unwrap_or_else(|| format!("{}", i + 1));
                let vals: Vec<String> = d
                    .series
                    .iter()
                    .enumerate()
                    .map(|(j, s)| {
                        let v = s.values.get(i).map_or_else(|| "n/a".to_string(), |v| value_text(spec, *v));
                        if d.series.len() == 1 { v } else { format!("{}={v}", series_name(spec, j)) }
                    })
                    .collect();
                let line = format!("{label}: {}", vals.join(", "));
                used += line.chars().count() + 1;
                out.push(line);
            }
        }
        ChartKind::Line | ChartKind::Spark => {
            out.push(format!("{kind} chart, {} series{tail}", d.series.len()));
            for j in 0..d.series.len() {
                out.push(series_stat(spec, j));
            }
            if let Some(s) = d.series.first() {
                let from = s.values.len().saturating_sub(10);
                let vals: Vec<String> = s.values[from..].iter().map(|v| value_text(spec, *v)).collect();
                if !vals.is_empty() {
                    out.push(format!("last {}: {}", vals.len(), vals.join(" ")));
                }
            }
        }
    }
    if let Some(r) = spec.reference.and_then(ChartNum::get) {
        let l = if spec.ref_label.is_empty() { "reference".to_string() } else { spec.ref_label.clone() };
        out.push(format!("{l} line at {}", with_unit(spec, r)));
    }
    out
}

/// [`text_lines`] joined with line breaks, capped at [`MAX_SUMMARY_CHARS`] (the accessibility label).
pub fn text_summary(spec: &ChartSpec, title: Option<&str>) -> String {
    let mut s = text_lines_upto(spec, title, MAX_SUMMARY_CHARS).join("\n");
    if s.chars().count() > MAX_SUMMARY_CHARS {
        s = s.chars().take(MAX_SUMMARY_CHARS - 1).collect();
        s.push('~');
    }
    s
}

/// One row of block characters for the last `width` points (spec section 4.3): eight levels between
/// the smallest and largest valid value, `·` for a missing point, a flat series is drawn half-high.
pub fn spark_text(values: &[ChartNum], width: usize) -> String {
    let width = width.min(MAX_SPARK_COLS);
    let from = values.len().saturating_sub(width);
    let vals = &values[from..];
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for v in vals.iter().filter_map(|v| v.get()) {
        lo = lo.min(v);
        hi = hi.max(v);
    }
    const LEVELS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    vals.iter()
        .map(|v| match v.get() {
            None => '·',
            Some(_) if hi <= lo => LEVELS[3],
            Some(x) => LEVELS[(((x - lo) / (hi - lo)) * 7.0).round().clamp(0.0, 7.0) as usize],
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// The plan
// ---------------------------------------------------------------------------------------------

/// Role of a text of the plan (its colour).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// Axis frame and tick labels, category labels: the text colour.
    Text,
    /// A legend swatch of series `i`.
    Swatch(u8),
    /// The reference line key in the legend.
    RefKey,
}

/// A run of one-cell characters at a cell of the chart area.
#[derive(Debug, Clone, PartialEq)]
pub struct PText {
    /// Column in the chart area.
    pub x: u16,
    /// Row in the chart area.
    pub y: u16,
    /// The text, one cell per character.
    pub text: String,
    /// What it is.
    pub role: Role,
}

/// A bar, in cells of the chart area (the fraction is the value).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PBar {
    /// Left edge.
    pub x0: f32,
    /// Top edge.
    pub y0: f32,
    /// Right edge.
    pub x1: f32,
    /// Bottom edge.
    pub y1: f32,
    /// Series index (colour).
    pub series: u8,
    /// Grows to the right (otherwise up).
    pub horizontal: bool,
    /// Compact pairs (two series in one row): 1 = the upper half of the row, 2 = the lower half, 0 = the whole row.
    pub half: u8,
}

/// A polyline of one series, `(x, y)` in `0..=1` of the plot (`y = 1` is the top), broken at gaps.
#[derive(Debug, Clone, PartialEq)]
pub struct PLine {
    /// Series index (colour).
    pub series: u8,
    /// Runs of consecutive points.
    pub segments: Vec<Vec<(f32, f32)>>,
}

/// Where everything of a chart goes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Plan {
    /// Columns and rows used.
    pub cols: u16,
    /// Rows used.
    pub rows: u16,
    /// The plot rectangle `(x, y, w, h)`; `w`/`h` are 0 when nothing is drawn.
    pub plot: (u16, u16, u16, u16),
    /// Labels, ticks, axis frame, legend.
    pub texts: Vec<PText>,
    /// Bars.
    pub bars: Vec<PBar>,
    /// Lines.
    pub lines: Vec<PLine>,
    /// Reference line: `(horizontal, position in cells from the plot's top or left edge)`.
    pub reference: Option<(bool, f32)>,
    /// A one-line message instead of a chart ("no data", "too small").
    pub message: Option<String>,
}

fn range_of(spec: &ChartSpec) -> Option<(f64, f64)> {
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for s in &spec.data.series {
        for v in valid(s) {
            lo = lo.min(v);
            hi = hi.max(v);
        }
    }
    if let Some(r) = spec.reference.and_then(ChartNum::get) {
        lo = lo.min(r);
        hi = hi.max(r);
    }
    if lo > hi {
        return None;
    }
    if spec.kind == ChartKind::Bar {
        // bars grow from zero; a negative value is a bar of length zero (the text form has the number)
        lo = 0.0;
        if hi <= 0.0 {
            hi = 1.0;
        }
    }
    let (fixed_lo, fixed_hi) = (spec.min.and_then(ChartNum::get), spec.max.and_then(ChartNum::get));
    if let Some(m) = fixed_lo {
        lo = m;
    }
    if let Some(m) = fixed_hi {
        hi = m;
    }
    if hi <= lo {
        // A flat range, or one fixed bound beyond all the data (`min` above it, `max` below it):
        // widen it away from the fixed bound, never past it, so the scale cannot turn over
        // (BA-UC-01: a value below `min` was drawn as a full bar).
        let d = (lo.abs().max(hi.abs()) * 0.05).max(0.5);
        match (fixed_lo, fixed_hi) {
            (Some(_), None) => hi = lo + 2.0 * d,
            (None, Some(_)) => lo = hi - 2.0 * d,
            _ => {
                let mid = (lo + hi) / 2.0;
                lo = mid - d;
                hi = mid + d;
            }
        }
    }
    Some((lo, hi))
}

fn put(p: &mut Plan, x: i32, y: i32, text: String, role: Role) {
    if x < 0 || y < 0 || x >= i32::from(p.cols) || y >= i32::from(p.rows) || text.is_empty() {
        return;
    }
    let room = (i32::from(p.cols) - x) as usize;
    let text: String = text.chars().take(room).collect();
    p.texts.push(PText { x: x as u16, y: y as u16, text, role });
}

/// Cuts `s` to `w` cells, the last one `~` when something was cut.
fn fit(s: &str, w: usize) -> String {
    let n = s.chars().count();
    if n <= w {
        s.to_string()
    } else if w <= 1 {
        s.chars().take(w).collect()
    } else {
        let mut t: String = s.chars().take(w - 1).collect();
        t.push('~');
        t
    }
}

fn legend_shown(spec: &ChartSpec) -> bool {
    match spec.legend {
        ChartLegend::On => true,
        ChartLegend::Off => false,
        ChartLegend::Auto => spec.data.series.len() >= 2,
    }
}

/// The legend row (row 0): a swatch and a name per series, then the reference key.
fn legend_row(spec: &ChartSpec, p: &mut Plan, gutter: usize) {
    let mut x = gutter as i32;
    let cols = i32::from(p.cols);
    if legend_shown(spec) {
        for i in 0..spec.data.series.len() {
            let name = series_name(spec, i);
            let need = 2 + name.chars().count() as i32 + 2;
            if x + need > cols {
                break;
            }
            put(p, x, 0, "■".into(), Role::Swatch(i as u8));
            put(p, x + 2, 0, name.clone(), Role::Text);
            x += need;
        }
    }
    if let Some(r) = spec.reference.and_then(ChartNum::get) {
        let l = if spec.ref_label.is_empty() { with_unit(spec, r) } else { format!("{} {}", spec.ref_label, with_unit(spec, r)) };
        if x + 2 + l.chars().count() as i32 <= cols {
            put(p, x, 0, "┈".into(), Role::RefKey);
            put(p, x + 2, 0, l, Role::Text);
        }
    }
}

fn wants_legend_row(spec: &ChartSpec) -> bool {
    legend_shown(spec) || spec.reference.and_then(ChartNum::get).is_some()
}

/// Axis frame and the two (or three) value tick labels of a vertical value axis.
fn value_axis_v(spec: &ChartSpec, p: &mut Plan, lo: f64, hi: f64, gutter: usize, top: usize, plot_h: usize) {
    let axis_x = gutter as i32 - 1;
    for r in 0..plot_h {
        put(p, axis_x, (top + r) as i32, "│".into(), Role::Text);
    }
    let tick = |p: &mut Plan, v: f64, row: usize| {
        let t = with_unit(spec, v);
        let t = fit(&t, gutter.saturating_sub(1));
        put(p, axis_x - t.chars().count() as i32, (top + row) as i32, t, Role::Text);
    };
    tick(p, hi, 0);
    if plot_h >= 7 {
        tick(p, (lo + hi) / 2.0, plot_h / 2);
    }
    tick(p, lo, plot_h - 1);
}

fn gutter_for(spec: &ChartSpec, lo: f64, hi: f64, cols: u16) -> usize {
    let w = [hi, lo, (lo + hi) / 2.0].iter().map(|v| with_unit(spec, *v).chars().count()).max().unwrap_or(1);
    (w.min(10) + 1).min(usize::from(cols) / 3)
}

fn bar_len(v: ChartNum, lo: f64, hi: f64) -> Option<f64> {
    let x = v.get()?;
    Some(((x - lo) / (hi - lo)).clamp(0.0, 1.0))
}

/// Builds the plan of a bar or line chart for an area of `cols` x `rows` cells.
pub fn plan(spec: &ChartSpec, cols: u16, rows: u16) -> Plan {
    let cols = cols.min(MAX_PLAN_COLS);
    let rows = rows.min(MAX_PLAN_ROWS);
    let mut p = Plan { cols, rows, ..Default::default() };
    if cols < MIN_COLS || rows < MIN_ROWS {
        p.message = Some("chart too small".into());
        return p;
    }
    let Some((lo, hi)) = range_of(spec) else {
        let names: Vec<&str> = spec.data.series.iter().map(|s| s.name.as_str()).filter(|n| !n.is_empty()).collect();
        p.message = Some(if names.is_empty() { "no data".to_string() } else { format!("no data: {}", names.join(", ")) });
        return p;
    };
    match (spec.kind, spec.orient) {
        (ChartKind::Bar, ChartOrient::Horizontal) => plan_bar_h(spec, &mut p, lo, hi),
        (ChartKind::Bar, ChartOrient::Vertical) => plan_bar_v(spec, &mut p, lo, hi),
        _ => plan_line(spec, &mut p, lo, hi),
    }
    p
}

fn plan_bar_v(spec: &ChartSpec, p: &mut Plan, lo: f64, hi: f64) {
    let d = &spec.data;
    let (cols, rows) = (usize::from(p.cols), usize::from(p.rows));
    let top = usize::from(wants_legend_row(spec));
    let gutter = gutter_for(spec, lo, hi, p.cols);
    let has_labels = !d.labels.is_empty();
    let bottom = if has_labels { 2 } else { 1 };
    if rows < top + bottom + 2 || cols < gutter + 2 {
        p.message = Some("chart too small".into());
        return;
    }
    let (plot_x, plot_y, plot_w, plot_h) = (gutter, top, cols - gutter, rows - top - bottom);
    p.plot = (plot_x as u16, plot_y as u16, plot_w as u16, plot_h as u16);
    legend_row(spec, p, gutter);
    value_axis_v(spec, p, lo, hi, gutter, top, plot_h);
    put(p, gutter as i32 - 1, (plot_y + plot_h) as i32, "└".into(), Role::Text);
    put(p, gutter as i32, (plot_y + plot_h) as i32, "─".repeat(plot_w), Role::Text);
    let n = d.series.iter().map(|s| s.values.len()).max().unwrap_or(0);
    let s = d.series.len().max(1);
    let gap = usize::from(plot_w >= n * s + n.saturating_sub(1));
    let cap = if gap == 1 { n } else { (plot_w / s).max(1) };
    let shown = n.min(cap);
    let bw = ((plot_w - gap * shown.saturating_sub(1)) / (shown.max(1) * s)).clamp(1, 6);
    let group_w = s * bw;
    let base = (plot_y + plot_h) as f32;
    for g in 0..shown {
        let gx = plot_x + g * (group_w + gap);
        for (j, ser) in d.series.iter().enumerate() {
            let Some(len) = ser.values.get(g).and_then(|v| bar_len(*v, lo, hi)) else { continue };
            if gx + (j + 1) * bw > plot_x + plot_w {
                // more series than columns: the bars that do not fit are not drawn (BA-UC-02)
                continue;
            }
            let x0 = (gx + j * bw) as f32;
            p.bars.push(PBar { x0, x1: x0 + bw as f32, y0: base - (len * plot_h as f64) as f32, y1: base, series: j as u8, horizontal: false, half: 0 });
        }
        if has_labels {
            if let Some(l) = d.labels.get(g) {
                let slot = group_w + gap;
                if slot >= 3 {
                    put(p, gx as i32, (plot_y + plot_h + 1) as i32, fit(l, slot - gap.max(1)), Role::Text);
                }
            }
        }
    }
    if n > shown {
        let t = format!("+{} more", n - shown);
        put(p, (cols - t.chars().count().min(cols)) as i32, (plot_y + plot_h) as i32, t, Role::Text);
    }
    if let Some(r) = spec.reference.and_then(ChartNum::get) {
        if (lo..=hi).contains(&r) {
            p.reference = Some((true, ((hi - r) / (hi - lo) * plot_h as f64) as f32));
        }
    }
}

fn plan_bar_h(spec: &ChartSpec, p: &mut Plan, lo: f64, hi: f64) {
    let d = &spec.data;
    let (cols, rows) = (usize::from(p.cols), usize::from(p.rows));
    let top = usize::from(wants_legend_row(spec));
    let label_w = d.labels.iter().map(|l| l.chars().count()).max().unwrap_or(0).min(24).min(cols / 3);
    let gutter = label_w + 1;
    if rows < top + 4 || cols < gutter + 4 {
        p.message = Some("chart too small".into());
        return;
    }
    let (plot_x, plot_y, plot_w, plot_h) = (gutter, top, cols - gutter, rows - top - 2);
    p.plot = (plot_x as u16, plot_y as u16, plot_w as u16, plot_h as u16);
    legend_row(spec, p, gutter);
    for r in 0..plot_h {
        put(p, gutter as i32 - 1, (plot_y + r) as i32, "│".into(), Role::Text);
    }
    put(p, gutter as i32 - 1, (plot_y + plot_h) as i32, "└".into(), Role::Text);
    put(p, gutter as i32, (plot_y + plot_h) as i32, "─".repeat(plot_w), Role::Text);
    let (a, b) = (with_unit(spec, lo), with_unit(spec, hi));
    put(p, gutter as i32, (plot_y + plot_h + 1) as i32, fit(&a, plot_w / 2), Role::Text);
    let b = fit(&b, plot_w / 2);
    put(p, (cols - b.chars().count()) as i32, (plot_y + plot_h + 1) as i32, b, Role::Text);
    let n = d.series.iter().map(|s| s.values.len()).max().unwrap_or(0);
    let s = d.series.len().max(1);
    let gap = usize::from(s >= 2 && plot_h >= n * s + n.saturating_sub(1));
    // Two series that do not fit one row each share a row (upper and lower half block): 30 benchmarks of
    // two engines take 30 rows.
    let compact = s == 2 && gap == 0 && plot_h < n * s;
    let per = if compact { 1 } else { s };
    let cap = if gap == 1 { n } else { (plot_h / per).max(1) };
    let shown = n.min(cap);
    for g in 0..shown {
        let gy = plot_y + g * (per + gap);
        if let Some(l) = d.labels.get(g) {
            put(p, 0, gy as i32, fit(l, label_w), Role::Text);
        }
        for (j, ser) in d.series.iter().enumerate() {
            let Some(len) = ser.values.get(g).and_then(|v| bar_len(*v, lo, hi)) else { continue };
            let row = if compact { gy } else { gy + j };
            if row >= plot_y + plot_h {
                // more series than rows: the bars that do not fit are not drawn (BA-UC-02)
                continue;
            }
            let y0 = row as f32;
            p.bars.push(PBar { x0: plot_x as f32, x1: plot_x as f32 + (len * plot_w as f64) as f32, y0, y1: y0 + 1.0, series: j as u8, horizontal: true, half: if compact { 1 + j as u8 } else { 0 } });
        }
    }
    if n > shown {
        let t = format!("+{} more", n - shown);
        put(p, (cols - t.chars().count().min(cols)) as i32, (plot_y + plot_h) as i32, t, Role::Text);
    }
    if let Some(r) = spec.reference.and_then(ChartNum::get) {
        if (lo..=hi).contains(&r) {
            p.reference = Some((false, ((r - lo) / (hi - lo) * plot_w as f64) as f32));
        }
    }
}

fn plan_line(spec: &ChartSpec, p: &mut Plan, lo: f64, hi: f64) {
    let d = &spec.data;
    let (cols, rows) = (usize::from(p.cols), usize::from(p.rows));
    let top = usize::from(wants_legend_row(spec));
    let gutter = gutter_for(spec, lo, hi, p.cols);
    let n = d.series.iter().map(|s| s.values.len()).max().unwrap_or(0);
    let has_labels = !d.labels.is_empty();
    let bottom = if has_labels { 2 } else { 1 };
    if rows < top + bottom + 2 || cols < gutter + 2 {
        p.message = Some("chart too small".into());
        return;
    }
    let (plot_x, plot_y, plot_w, plot_h) = (gutter, top, cols - gutter, rows - top - bottom);
    p.plot = (plot_x as u16, plot_y as u16, plot_w as u16, plot_h as u16);
    legend_row(spec, p, gutter);
    value_axis_v(spec, p, lo, hi, gutter, top, plot_h);
    put(p, gutter as i32 - 1, (plot_y + plot_h) as i32, "└".into(), Role::Text);
    put(p, gutter as i32, (plot_y + plot_h) as i32, "─".repeat(plot_w), Role::Text);
    if has_labels {
        let half = plot_w / 2;
        if let Some(first) = d.labels.first() {
            put(p, gutter as i32, (plot_y + plot_h + 1) as i32, fit(first, half), Role::Text);
        }
        if n > 1 {
            if let Some(last) = d.labels.get(n - 1) {
                let t = fit(last, half);
                put(p, (cols - t.chars().count()) as i32, (plot_y + plot_h + 1) as i32, t, Role::Text);
            }
        }
    }
    let buckets = (plot_w * 2).max(2);
    for (j, ser) in d.series.iter().enumerate() {
        p.lines.push(PLine { series: j as u8, segments: line_segments(&ser.values, lo, hi, buckets, n) });
    }
    if let Some(r) = spec.reference.and_then(ChartNum::get) {
        if (lo..=hi).contains(&r) {
            p.reference = Some((true, ((hi - r) / (hi - lo) * plot_h as f64) as f32));
        }
    }
}

/// Runs of valid points of one series as `(x, y)` in `0..=1`; a run longer than `buckets` points is
/// reduced to the smallest and largest value of each bucket (a spike survives).
fn line_segments(values: &[ChartNum], lo: f64, hi: f64, buckets: usize, n: usize) -> Vec<Vec<(f32, f32)>> {
    let xs = |i: usize| if n <= 1 { 0.5 } else { i as f32 / (n - 1) as f32 };
    let ys = |v: f64| (((v - lo) / (hi - lo)).clamp(0.0, 1.0)) as f32;
    let mut segs: Vec<Vec<(f32, f32)>> = Vec::new();
    let mut run: Vec<(usize, f64)> = Vec::new();
    let flush = |run: &mut Vec<(usize, f64)>, segs: &mut Vec<Vec<(f32, f32)>>| {
        if run.is_empty() {
            return;
        }
        let mut seg = Vec::new();
        if run.len() <= buckets {
            seg.extend(run.iter().map(|(i, v)| (xs(*i), ys(*v))));
        } else {
            let per = run.len().div_ceil(buckets);
            for chunk in run.chunks(per) {
                let (mut mn, mut mx) = (chunk[0], chunk[0]);
                for &(i, v) in chunk {
                    if v < mn.1 {
                        mn = (i, v);
                    }
                    if v > mx.1 {
                        mx = (i, v);
                    }
                }
                let (a, b) = if mn.0 <= mx.0 { (mn, mx) } else { (mx, mn) };
                seg.push((xs(a.0), ys(a.1)));
                if a != b {
                    seg.push((xs(b.0), ys(b.1)));
                }
            }
        }
        segs.push(seg);
        run.clear();
    };
    for (i, v) in values.iter().enumerate() {
        match v.get() {
            Some(x) => run.push((i, x)),
            None => flush(&mut run, &mut segs),
        }
    }
    flush(&mut run, &mut segs);
    segs
}

// ---------------------------------------------------------------------------------------------
// Cell painter (cell mode, SSH, local mode, archaic levels)
// ---------------------------------------------------------------------------------------------

const EIGHTHS_UP: [char; 7] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇'];
const EIGHTHS_LEFT: [char; 7] = ['▏', '▎', '▍', '▌', '▋', '▊', '▉'];

fn put_cell(buf: &mut CellBuffer, x: i32, y: i32, ch: char, fg: Option<AnsiColor>) {
    if x < 0 || y < 0 || x >= i32::from(buf.width) || y >= i32::from(buf.height) {
        return;
    }
    let idx = y as usize * buf.width as usize + x as usize;
    let mut c: Cell = buf.cells[idx];
    c.ch = ch;
    c.skip = false;
    if let Some(f) = fg {
        c.fg = f;
    }
    buf.cells[idx] = c;
}

/// Eighths of a cell covered by `cov` (0..=1), at least one when anything is covered.
fn eighths(cov: f32) -> u8 {
    if cov <= 0.0 {
        0
    } else {
        ((cov * 8.0).round() as u8).clamp(1, 8)
    }
}

fn braille_bit(cx: u8, cy: u8) -> u8 {
    match (cx, cy) {
        (0, 0) => 0x01,
        (0, 1) => 0x02,
        (0, 2) => 0x04,
        (1, 0) => 0x08,
        (1, 1) => 0x10,
        (1, 2) => 0x20,
        (0, 3) => 0x40,
        _ => 0x80,
    }
}

/// Paints a chart into `buf` with its area's top-left cell at `(ox, oy)` and size `w` x `h` cells,
/// for the archaic level `level` (spec section 6). Keeps the background of every cell it touches.
#[allow(clippy::too_many_arguments)]
pub fn paint_cells(spec: &ChartSpec, title: Option<&str>, ox: i32, oy: i32, w: u16, h: u16, buf: &mut CellBuffer, level: ArchaicLevel) {
    if w == 0 || h == 0 {
        return;
    }
    let text_form = match spec.kind {
        ChartKind::Spark => level >= ArchaicLevel::A3,
        ChartKind::Line => level >= ArchaicLevel::A2,
        ChartKind::Bar => level >= ArchaicLevel::A3,
    };
    if text_form {
        let mut lines = if spec.kind == ChartKind::Spark && !spec.data.series.is_empty() { vec![series_stat(spec, 0)] } else { text_lines(spec, title) };
        let max = usize::from(h);
        let more = lines.len().saturating_sub(max);
        lines.truncate(max);
        if more > 0 && max > 0 {
            lines[max - 1] = format!("(+{} more lines)", more + 1);
        }
        for (r, l) in lines.iter().enumerate() {
            let t = fit(&clean_text(l, MAX_PLAN_COLS.min(w)), usize::from(w));
            for (i, ch) in t.chars().enumerate() {
                put_cell(buf, ox + i as i32, oy + r as i32, ch, None);
            }
        }
        return;
    }
    if spec.kind == ChartKind::Spark {
        let s = spec.data.series.first().map(|s| spark_text(&s.values, usize::from(w))).unwrap_or_default();
        for (i, ch) in s.chars().enumerate() {
            put_cell(buf, ox + i as i32, oy, ch, Some(series_color(spec, 0)));
        }
        return;
    }
    let p = plan(spec, w, h);
    if let Some(m) = &p.message {
        for (i, ch) in fit(m, usize::from(w)).chars().enumerate() {
            put_cell(buf, ox + i as i32, oy, ch, None);
        }
        return;
    }
    for t in &p.texts {
        for (i, ch) in t.text.chars().enumerate() {
            let fg = match t.role {
                Role::Text => None,
                Role::Swatch(s) => Some(series_color(spec, usize::from(s))),
                Role::RefKey => Some(REF_COLOR),
            };
            put_cell(buf, ox + i32::from(t.x) + i as i32, oy + i32::from(t.y), ch, fg);
        }
    }
    let (px, py, pw, ph) = p.plot;
    // The reference line first (bars and lines overwrite it where they are).
    let braille = spec.kind == ChartKind::Line;
    if let (Some((horizontal, pos)), false) = (p.reference, braille) {
        if horizontal {
            let row = i32::from(py) + (pos.floor() as i32).clamp(0, i32::from(ph) - 1);
            for c in 0..i32::from(pw) {
                put_cell(buf, ox + i32::from(px) + c, oy + row, '┈', Some(REF_COLOR));
            }
        } else {
            let col = i32::from(px) + (pos.floor() as i32).clamp(0, i32::from(pw) - 1);
            for r in 0..i32::from(ph) {
                put_cell(buf, ox + col, oy + i32::from(py) + r, '┆', Some(REF_COLOR));
            }
        }
    }
    paint_compact_pairs(spec, &p, ox, oy, buf);
    for b in p.bars.iter().filter(|b| b.half == 0) {
        let col = series_color(spec, usize::from(b.series));
        if b.horizontal {
            for r in b.y0 as i32..b.y1.ceil() as i32 {
                for c in b.x0 as i32..b.x1.ceil() as i32 {
                    let cov = (b.x1.min(c as f32 + 1.0) - c as f32).clamp(0.0, 1.0);
                    let e = eighths(cov);
                    let ch = match e {
                        0 => continue,
                        8 => '█',
                        n => EIGHTHS_LEFT[usize::from(n) - 1],
                    };
                    put_cell(buf, ox + c, oy + r, ch, Some(col));
                }
            }
        } else {
            for c in b.x0 as i32..b.x1.ceil() as i32 {
                for r in b.y0.floor() as i32..b.y1 as i32 {
                    let cov = ((r as f32 + 1.0) - b.y0.max(r as f32)).clamp(0.0, 1.0);
                    let e = eighths(cov);
                    let ch = match e {
                        0 => continue,
                        8 => '█',
                        n => EIGHTHS_UP[usize::from(n) - 1],
                    };
                    put_cell(buf, ox + c, oy + r, ch, Some(col));
                }
            }
        }
    }
    if braille && pw > 0 && ph > 0 {
        paint_braille(spec, &p, ox, oy, buf);
    }
}

/// Bars drawn as pairs (two series in one row): the upper half is series 0, the lower half series 1;
/// a cell takes `▀`/`▄`/`█`-like halves with the two series colours as foreground and background.
fn paint_compact_pairs(spec: &ChartSpec, p: &Plan, ox: i32, oy: i32, buf: &mut CellBuffer) {
    let mut rows: std::collections::BTreeMap<i32, [Option<f32>; 2]> = std::collections::BTreeMap::new();
    for b in p.bars.iter().filter(|b| b.half != 0) {
        rows.entry(b.y0 as i32).or_default()[usize::from(b.half - 1)] = Some(b.x1 - b.x0);
    }
    let plot_x = i32::from(p.plot.0);
    let (c0, c1) = (series_color(spec, 0), series_color(spec, 1));
    for (y, [a, b]) in rows {
        let (la, lb) = (a.map_or(0, |v| v.round() as i32), b.map_or(0, |v| v.round() as i32));
        for c in 0..la.max(lb) {
            let (ina, inb) = (c < la, c < lb);
            if oy + y < 0 || ox + plot_x + c < 0 || oy + y >= i32::from(buf.height) || ox + plot_x + c >= i32::from(buf.width) {
                continue;
            }
            // only after the bounds check: a chart scrolled above the screen has a negative origin (BA-UC-03)
            let idx = (oy + y) as usize * buf.width as usize + (ox + plot_x + c) as usize;
            let cell = &mut buf.cells[idx];
            cell.skip = false;
            match (ina, inb) {
                (true, true) => {
                    cell.ch = '▀';
                    cell.fg = c0;
                    cell.bg = c1;
                }
                (true, false) => {
                    cell.ch = '▀';
                    cell.fg = c0;
                }
                _ => {
                    cell.ch = '▄';
                    cell.fg = c1;
                }
            }
        }
    }
}

/// Lines (and the reference line) as braille dots: 2 x 4 dots per cell.
fn paint_braille(spec: &ChartSpec, p: &Plan, ox: i32, oy: i32, buf: &mut CellBuffer) {
    let (px, py, pw, ph) = p.plot;
    let (dw, dh) = (usize::from(pw) * 2, usize::from(ph) * 4);
    let mut mask = vec![0u8; usize::from(pw) * usize::from(ph)];
    let mut colour: Vec<Option<AnsiColor>> = vec![None; mask.len()];
    let dot = |x: i32, y: i32, c: AnsiColor, mask: &mut Vec<u8>, colour: &mut Vec<Option<AnsiColor>>| {
        if x < 0 || y < 0 || x >= dw as i32 || y >= dh as i32 {
            return;
        }
        let (cx, cy) = (x as usize / 2, y as usize / 4);
        let i = cy * usize::from(pw) + cx;
        mask[i] |= braille_bit((x % 2) as u8, (y % 4) as u8);
        colour[i] = Some(c);
    };
    if let Some((_, pos)) = p.reference {
        let y = ((pos * 4.0) as i32).clamp(0, dh as i32 - 1);
        for x in (0..dw as i32).step_by(2) {
            dot(x, y, REF_COLOR, &mut mask, &mut colour);
        }
    }
    for line in &p.lines {
        let c = series_color(spec, usize::from(line.series));
        for seg in &line.segments {
            let pts: Vec<(i32, i32)> = seg.iter().map(|(x, y)| ((x * (dw as f32 - 1.0)).round() as i32, ((1.0 - y) * (dh as f32 - 1.0)).round() as i32)).collect();
            if pts.len() == 1 {
                dot(pts[0].0, pts[0].1, c, &mut mask, &mut colour);
            }
            for pair in pts.windows(2) {
                let ((mut x0, mut y0), (x1, y1)) = (pair[0], pair[1]);
                let (dx, dy) = ((x1 - x0).abs(), -(y1 - y0).abs());
                let (sx, sy) = (if x0 < x1 { 1 } else { -1 }, if y0 < y1 { 1 } else { -1 });
                let mut err = dx + dy;
                loop {
                    dot(x0, y0, c, &mut mask, &mut colour);
                    if x0 == x1 && y0 == y1 {
                        break;
                    }
                    let e2 = 2 * err;
                    if e2 >= dy {
                        err += dy;
                        x0 += sx;
                    }
                    if e2 <= dx {
                        err += dx;
                        y0 += sy;
                    }
                }
            }
        }
    }
    for cy in 0..usize::from(ph) {
        for cx in 0..usize::from(pw) {
            let m = mask[cy * usize::from(pw) + cx];
            if m != 0 {
                let ch = char::from_u32(0x2800 + u32::from(m)).unwrap_or(' ');
                put_cell(buf, ox + i32::from(px) + cx as i32, oy + i32::from(py) + cy as i32, ch, colour[cy * usize::from(pw) + cx]);
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Display-list painter (GUI mode)
// ---------------------------------------------------------------------------------------------

fn text_item(node: NodeId, x: f32, y: f32, text: &str, fg: AnsiColor, bg: AnsiColor) -> DisplayItem {
    let glyphs: Vec<Glyph> = text.chars().enumerate().map(|(i, ch)| Glyph { x: i as f32, y: 0.0, ch, advance: 1.0 }).collect();
    let w = glyphs.len() as f32;
    DisplayItem::Text {
        node,
        origin: PointF { x, y },
        clip: RectF::new(x, y, w, 1.0),
        glyphs,
        fg,
        bg,
        mods: Modifiers::default(),
        shaped: None,
    }
}

/// The display-list items of a chart in GUI mode: bars as `Fill` rectangles, lines as `Path`
/// strokes, texts as cell-wise `Text` runs. `(x, y, w, h)` is the content box (cells, possibly
/// fractional); the plan uses its whole cells. `fg`/`bg` are the resolved colours of the node.
#[allow(clippy::too_many_arguments)]
pub fn gui_items(spec: &ChartSpec, node: NodeId, x: f32, y: f32, w: f32, h: f32, fg: AnsiColor, bg: AnsiColor) -> Vec<DisplayItem> {
    let cols = w.floor().clamp(0.0, f32::from(MAX_PLAN_COLS)) as u16;
    let rows = h.floor().clamp(0.0, f32::from(MAX_PLAN_ROWS)) as u16;
    let mut out = Vec::new();
    if cols == 0 || rows == 0 {
        return out;
    }
    if spec.kind == ChartKind::Spark {
        let s = spec.data.series.first().map(|s| spark_text(&s.values, usize::from(cols))).unwrap_or_default();
        out.push(text_item(node, x, y, &s, series_color(spec, 0), bg));
        return out;
    }
    let p = plan(spec, cols, rows);
    if let Some(m) = &p.message {
        out.push(text_item(node, x, y, &fit(m, usize::from(cols)), fg, bg));
        return out;
    }
    for t in &p.texts {
        let c = match t.role {
            Role::Text => fg,
            Role::Swatch(s) => series_color(spec, usize::from(s)),
            Role::RefKey => REF_COLOR,
        };
        out.push(text_item(node, x + f32::from(t.x), y + f32::from(t.y), &t.text, c, bg));
    }
    for b in &p.bars {
        let c = series_color(spec, usize::from(b.series));
        let (bw, bh) = (b.x1 - b.x0, b.y1 - b.y0);
        if bw <= 0.0 || bh <= 0.0 {
            continue;
        }
        // a small gap between neighbours: the bar is slightly narrower than its slot
        let inset = if b.horizontal { 0.0 } else { 0.1 };
        let rect = if b.half != 0 { RectF::new(x + b.x0, y + b.y0 + if b.half == 2 { 0.5 } else { 0.0 }, bw, bh / 2.0) } else if b.horizontal { RectF::new(x + b.x0, y + b.y0 + 0.1, bw, bh - 0.2) } else { RectF::new(x + b.x0 + inset, y + b.y0, bw - 2.0 * inset, bh) };
        out.push(DisplayItem::Fill { node, rect, radius: 0.0, fg: c, bg: c });
    }
    let (px, py, pw, ph) = p.plot;
    let (pxf, pyf, pwf, phf) = (x + f32::from(px), y + f32::from(py), f32::from(pw), f32::from(ph));
    for line in &p.lines {
        let c = series_color(spec, usize::from(line.series));
        let mut cmds = Vec::new();
        for seg in &line.segments {
            for (i, (sx, sy)) in seg.iter().enumerate() {
                let pt = PointF { x: pxf + sx * pwf, y: pyf + (1.0 - sy) * phf };
                cmds.push(if i == 0 { PathCmd::MoveTo(pt) } else { PathCmd::LineTo(pt) });
            }
            if seg.len() == 1 {
                // a lone point (between gaps): a dot
                // towards the inside, so a point on the right edge stays in the box (BA-UC-02)
                let dx = if seg[0].0 > 0.5 { -0.05 } else { 0.05 };
                let pt = PointF { x: pxf + seg[0].0 * pwf + dx, y: pyf + (1.0 - seg[0].1) * phf };
                cmds.push(PathCmd::LineTo(pt));
            }
        }
        if !cmds.is_empty() {
            out.push(DisplayItem::Path { node, cmds, fill: None, stroke: Some((c, 0.25)) });
        }
    }
    if let Some((horizontal, pos)) = p.reference {
        let mut cmds = Vec::new();
        let len = if horizontal { pwf } else { phf };
        let mut d = 0.0f32;
        while d < len && cmds.len() < 1024 {
            let e = (d + 0.5).min(len);
            let (a, b) = if horizontal {
                (PointF { x: pxf + d, y: pyf + pos }, PointF { x: pxf + e, y: pyf + pos })
            } else {
                (PointF { x: pxf + pos, y: pyf + d }, PointF { x: pxf + pos, y: pyf + e })
            };
            cmds.push(PathCmd::MoveTo(a));
            cmds.push(PathCmd::LineTo(b));
            d += 1.0;
        }
        out.push(DisplayItem::Path { node, cmds, fill: None, stroke: Some((REF_COLOR, 0.12)) });
    }
    out
}
