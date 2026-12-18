//! `<table>` support (stage U.Table): the limits, the lowered node shapes, the built-in styles,
//! the generated-row builder and the column-width plan.
//!
//! Table markup is lowered by the parser to ordinary boxes and text (see
//! `docs/stages/U.Table/spec.md`); this module owns everything that is about a table and not
//! about a box: what a row looks like, which text and classes are allowed, and how wide each
//! column is. The layout engine calls [`plan_tables`] on every compute.

use crate::document::THTMLDocument;
use crate::render::unicode::UnicodeWidthCache;
use oxiterm_proto::dom::{CellAlign, Node, NodeAttributes, NodeId, NodeTag, TableRole};
use oxiterm_proto::style::{ComputedStyle, FlexDirection, FontWeight, OverflowY, Rect, ScrollAnchor};
use std::collections::HashMap;

/// Most columns in one table.
pub const MAX_COLS: usize = 64;
/// Most generated (data-bound) rows; the list limit of a patch is the same.
pub const MAX_GENERATED_ROWS: usize = 1000;
/// Most cells in one table, static and generated together.
pub const MAX_CELLS: usize = 20_000;
/// Most characters of one cell before it is cut.
pub const MAX_CELL_CHARS: usize = 200;
/// Default and range of `max-col` (cells).
pub const DEFAULT_MAX_COL: u16 = 40;
/// Smallest `max-col`.
pub const MIN_MAX_COL: u16 = 4;
/// Largest `max-col`.
pub const MAX_MAX_COL: u16 = 200;
/// A column is never shrunk below this many cells to fit the table width.
pub const MIN_COL_WIDTH: f32 = 4.0;
/// A fixed column width or a cell's padding is clamped to this many cells (a hostile `width` or `padding` cannot make the plan huge).
pub const MAX_FIXED_WIDTH: f32 = 1000.0;
/// Most class names on one generated row or cell.
pub const MAX_CLASSES: usize = 3;
/// Longest class name from data.
pub const MAX_CLASS_LEN: usize = 32;
/// Longest row id from data.
pub const MAX_ID_LEN: usize = 64;
/// Longest `row-action`.
pub const MAX_ACTION_LEN: usize = 128;

/// The built-in style of a lowered node, below every TCSS rule. Rows and cells are flex rows,
/// the table and its body are columns, a header cell is bold, a cell has one column of right
/// padding (the gap between columns).
pub fn default_style(role: Option<TableRole>) -> ComputedStyle {
    let mut s = ComputedStyle::default();
    match role {
        None => {}
        Some(TableRole::Table | TableRole::Body) => s.flex_direction = FlexDirection::Column,
        Some(TableRole::Row) => s.flex_direction = FlexDirection::Row,
        Some(TableRole::Cell) => {
            s.flex_direction = FlexDirection::Row;
            s.padding = Rect { top: 0.0, right: 1.0, bottom: 0.0, left: 0.0 };
        }
        Some(TableRole::HeaderCell) => {
            s.flex_direction = FlexDirection::Row;
            s.padding = Rect { top: 0.0, right: 1.0, bottom: 0.0, left: 0.0 };
            s.font.weight = Some(FontWeight::Absolute(700));
        }
    }
    s
}

/// Plain text for a cell: control characters become a space, bidirectional controls and zero
/// width joiners that reorder text are dropped, at most [`MAX_CELL_CHARS`] characters are kept,
/// and the result is at most `max_col` display cells wide (cut with `~`). Returns the text and
/// whether it was cut.
pub fn sanitize_cell(s: &str, max_col: u16) -> (String, bool) {
    let w = UnicodeWidthCache::get();
    let max_col = usize::from(max_col.clamp(MIN_MAX_COL, MAX_MAX_COL));
    let mut out = String::new();
    let mut cells = 0usize;
    let mut chars = 0usize;
    let mut cut = false;
    for ch in s.chars() {
        let ch = match ch {
            '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200e}' | '\u{200f}' | '\u{061c}' => continue,
            c if c.is_control() => ' ',
            c => c,
        };
        let cw = usize::from(w.width(ch));
        if chars >= MAX_CELL_CHARS || cells + cw > max_col {
            cut = true;
            break;
        }
        out.push(ch);
        cells += cw;
        chars += 1;
    }
    if cut {
        // Make room for the `~`: drop trailing characters until one more cell fits.
        while cells + 1 > max_col {
            match out.pop() {
                Some(c) => cells -= usize::from(w.width(c)),
                None => break,
            }
        }
        out.push('~');
    }
    (out, cut)
}

/// A class name from data: 1..=32 of `[A-Za-z0-9_-]`.
pub fn valid_class(c: &str) -> bool {
    !c.is_empty() && c.len() <= MAX_CLASS_LEN && c.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// A row id from data: 1..=64 of `[A-Za-z0-9_-]`. Nothing that could end a `.thtml` target,
/// start `open:`, or split an action (`;`, `,`), `:` or `=`.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= MAX_ID_LEN && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Splits a whitespace-separated class string from data into at most [`MAX_CLASSES`] valid names.
pub fn parse_classes(s: &str) -> Vec<String> {
    s.split_whitespace().filter(|c| valid_class(c)).take(MAX_CLASSES).map(str::to_string).collect()
}

/// Checks a `row-action` template at parse time.
///
/// # Errors
///
/// A message when it is empty, longer than [`MAX_ACTION_LEN`], has control characters, or puts
/// `{id}` anywhere but right after an `=` (data would pick a key or a target otherwise).
pub fn validate_row_action(a: &str) -> Result<(), String> {
    if a.trim().is_empty() {
        return Err("row-action must not be empty".into());
    }
    if a.len() > MAX_ACTION_LEN || a.chars().any(char::is_control) {
        return Err("row-action is too long or has control characters".into());
    }
    let mut rest = a;
    let mut seen = 0;
    while let Some(p) = rest.find("{id}") {
        if !rest[..p].ends_with('=') {
            return Err("row-action: {id} may only follow an `=` (data must not choose a verb, key or page)".into());
        }
        seen += 1;
        rest = &rest[p + 4..];
    }
    if seen > 1 {
        return Err("row-action: {id} may appear once".into());
    }
    if seen == 0 {
        // Without `{id}` the id is appended as `:id` to the last sub-action. For a built-in verb that
        // part is a state key (`inc` + `:b-1` increments the key `b-1`) or an address (`open:`), so
        // data would choose it (BA-UT-05). Only an App Server or script verb may take a bare id.
        let last = a.rsplit([';', ',']).next().unwrap_or("").trim();
        let verb = last.split(':').next().unwrap_or("").trim();
        if LOCAL_VERBS.contains(&verb) {
            return Err(format!("row-action: `{verb}` is a built-in state verb; the row id would become its key. Write `{verb}:key={{id}}` or use an App Server action"));
        }
    }
    Ok(())
}

/// Verbs the core runs itself (`StateManager::apply_action`, `open:`): their argument is a state key
/// or an address, never something a data row may pick.
const LOCAL_VERBS: [&str; 7] = ["inc", "dec", "toggle", "set", "append", "clear", "open"];

/// The action of a generated row: the template with `{id}` replaced, or `template:id`.
/// `None` for an id that is not valid.
pub fn row_action_for(template: &str, id: &str) -> Option<String> {
    if !valid_id(id) {
        return None;
    }
    Some(if template.contains("{id}") { template.replacen("{id}", id, 1) } else { format!("{template}:{id}") })
}

/// One cell of a generated row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CellSpec {
    /// Cell text (sanitised again by the builder).
    pub text: String,
    /// Class string from data (validated by the builder).
    pub class: String,
    /// Alignment override.
    pub align: Option<CellAlign>,
}

/// One generated row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RowSpec {
    /// Row id for the action, if any (validated by the builder).
    pub id: Option<String>,
    /// Row class string from data.
    pub class: String,
    /// The cells.
    pub cells: Vec<CellSpec>,
}

/// Allocates the nodes of one generated row (a `Row` box of `Cell` boxes with a `Text` child
/// each) and returns the row id. Styles are not resolved here (see [`restyle_nodes`]).
pub fn build_row(doc: &mut THTMLDocument, spec: &RowSpec, col_aligns: &[Option<CellAlign>], max_col: u16, action_template: Option<&str>) -> NodeId {
    let mut row = Node::new(NodeTag::Box);
    row.attrs.table_role = Some(TableRole::Row);
    row.attrs.class = parse_classes(&spec.class);
    if let (Some(t), Some(id)) = (action_template, spec.id.as_deref()) {
        row.attrs.event_htmx = row_action_for(t, id);
    }
    let mut cells = Vec::with_capacity(spec.cells.len().min(MAX_COLS));
    for (i, c) in spec.cells.iter().take(MAX_COLS).enumerate() {
        let mut cell = Node::new(NodeTag::Box);
        cell.attrs.table_role = Some(TableRole::Cell);
        cell.attrs.class = parse_classes(&c.class);
        cell.attrs.align = c.align.or_else(|| col_aligns.get(i).copied().flatten());
        let (text, cut) = sanitize_cell(&c.text, max_col);
        if cut {
            cell.attrs.alt = Some(sanitize_cell(&c.text, MAX_MAX_COL).0);
        }
        let mut leaf = Node::new(NodeTag::Text);
        leaf.text = Some(text);
        let leaf_id = doc.arena.alloc(leaf);
        cell.children.push(leaf_id);
        cells.push(doc.arena.alloc(cell));
    }
    row.children = cells;
    doc.arena.alloc(row)
}

/// Frees `id` and everything below it. Returns the freed ids.
pub fn free_subtree(doc: &mut THTMLDocument, id: NodeId) -> Vec<NodeId> {
    let mut freed = Vec::new();
    let mut stack = vec![id];
    while let Some(n) = stack.pop() {
        if let Some(node) = doc.arena.get(n) {
            stack.extend(node.children.iter().copied());
            freed.push(n);
        }
        doc.arena.remove(n);
    }
    freed
}

/// Resolves the style of `ids` and everything below them from the stylesheet kept with the
/// document (defaults only when the document has none), then the cell colours.
pub fn restyle_nodes(doc: &mut THTMLDocument, ids: &[NodeId]) {
    let sheet = doc.arena.styles().cloned();
    let active: Vec<&(crate::parser::tcss::Selector, Vec<crate::parser::tcss::Declaration>)> = match &sheet {
        Some(s) => s.active_rules(),
        None => Vec::new(),
    };
    let mut stack: Vec<NodeId> = ids.to_vec();
    let mut all = Vec::new();
    while let Some(id) = stack.pop() {
        let Some(node) = doc.arena.get(id) else { continue };
        stack.extend(node.children.iter().copied());
        let (style, hover) = crate::parser::tcss::resolve_node_style(node, &active);
        all.push(id);
        if let Some(n) = doc.arena.get_mut(id) {
            n.style = style;
            n.hover_style = hover;
        }
    }
    for id in &all {
        copy_cell_colours(doc, *id);
        move_scroll_to_body(doc, *id);
    }
}

/// A cell box paints its background; its text child paints the glyphs, so the cell's colours are
/// copied to a text child that declares none of its own.
fn copy_cell_colours(doc: &mut THTMLDocument, id: NodeId) {
    let Some(cell) = doc.arena.get(id) else { return };
    if !cell.attrs.table_role.is_some_and(TableRole::is_cell) {
        return;
    }
    let (fg, bg, kids) = (cell.style.fg, cell.style.bg, cell.children.clone());
    for k in kids {
        if let Some(n) = doc.arena.get_mut(k) {
            if n.tag == NodeTag::Text {
                if n.style.fg == oxiterm_proto::style::AnsiColor::Reset {
                    n.style.fg = fg;
                }
                if n.style.bg == oxiterm_proto::style::AnsiColor::Reset {
                    n.style.bg = bg;
                }
            }
        }
    }
}

/// `overflow-y`, `scroll-anchor` (and `flex: 1` when the table has a height) of a table move to
/// its body box, so the head rows stay in place while the body scrolls.
fn move_scroll_to_body(doc: &mut THTMLDocument, id: NodeId) {
    let Some(t) = doc.arena.get(id) else { return };
    if t.attrs.table_role != Some(TableRole::Table) || t.style.overflow_y == OverflowY::Visible {
        return;
    }
    let (oy, anchor, has_h) = (t.style.overflow_y, t.style.scroll_anchor, t.style.height.is_some());
    let body = t.children.iter().copied().find(|c| doc.arena.get(*c).is_some_and(|n| n.attrs.table_role == Some(TableRole::Body)));
    if let Some(b) = body.and_then(|b| doc.arena.get_mut(b)) {
        b.style.overflow_y = oy;
        b.style.scroll_anchor = anchor;
        if has_h {
            b.style.flex = Some(1.0);
        }
        if let Some(t) = doc.arena.get_mut(id) {
            t.style.overflow_y = OverflowY::Visible;
            t.style.scroll_anchor = ScrollAnchor::default();
        }
    }
}

/// Second half of the cascade for the whole document: cell colours and the scroll move.
pub fn finish_table_styles(doc: &mut THTMLDocument) {
    let ids: Vec<NodeId> = doc.arena.iter().filter(|(_, n)| n.attrs.table_role.is_some()).map(|(i, _)| i).collect();
    for id in ids {
        copy_cell_colours(doc, id);
        move_scroll_to_body(doc, id);
    }
}

/// What the layout gives a cell.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CellPlan {
    /// Width of the cell box in cells.
    pub width: f32,
    /// Alignment of its content.
    pub align: Option<CellAlign>,
}

/// Column widths of every table of a document, as the layout engine applies them.
#[derive(Debug, Default, Clone)]
pub struct TablePlan {
    /// Cell box id to its width and alignment.
    pub cells: HashMap<NodeId, CellPlan>,
    /// Text or button child of a cell whose column was narrowed below its content: the width it
    /// is clipped to (its parent's inner width).
    pub leaves: HashMap<NodeId, f32>,
}

/// Natural width of the content of one cell, split in the parts the plan needs.
#[derive(Debug, Clone, Copy, Default)]
pub struct CellContent {
    /// Widest text child (cells).
    pub text: f32,
    /// Padding and border of the cell box (cells).
    pub overhead: f32,
}

fn collect_rows(doc: &THTMLDocument, id: NodeId, out: &mut Vec<NodeId>) {
    let Some(n) = doc.arena.get(id) else { return };
    for &c in &n.children {
        match doc.arena.get(c).and_then(|k| k.attrs.table_role) {
            Some(TableRole::Row) => out.push(c),
            Some(TableRole::Body) => collect_rows(doc, c, out),
            _ => {}
        }
    }
}

/// Plans the columns of every table in `doc`. `cols` is the viewport width; `measure` gives the
/// natural content of a cell box (the layout engine knows fonts and text metrics).
pub fn plan_tables(doc: &THTMLDocument, cols: u16, measure: &mut dyn FnMut(NodeId) -> CellContent) -> TablePlan {
    let mut plan = TablePlan::default();
    let tables: Vec<NodeId> = doc.arena.iter().filter(|(_, n)| n.attrs.table_role == Some(TableRole::Table)).map(|(i, _)| i).collect();
    for tid in tables {
        let Some(table) = doc.arena.get(tid) else { continue };
        let max_col = f32::from(table.attrs.max_col.unwrap_or(DEFAULT_MAX_COL).clamp(MIN_MAX_COL, MAX_MAX_COL));
        let mut rows = Vec::new();
        collect_rows(doc, tid, &mut rows);
        let mut ncols = 0usize;
        let mut cell_rows: Vec<Vec<NodeId>> = Vec::with_capacity(rows.len());
        for r in rows {
            let cells: Vec<NodeId> = doc
                .arena
                .get(r)
                .map(|n| n.children.iter().copied().filter(|c| doc.arena.get(*c).is_some_and(|k| k.attrs.table_role.is_some_and(TableRole::is_cell))).take(MAX_COLS).collect())
                .unwrap_or_default();
            ncols = ncols.max(cells.len());
            cell_rows.push(cells);
        }
        if ncols == 0 {
            continue;
        }
        let mut want = vec![0.0f32; ncols];
        let mut fixed: Vec<Option<f32>> = vec![None; ncols];
        let mut contents: Vec<Vec<CellContent>> = Vec::with_capacity(cell_rows.len());
        for cells in &cell_rows {
            let mut cc = Vec::with_capacity(cells.len());
            for (c, &cid) in cells.iter().enumerate() {
                let content = measure(cid);
                let node = doc.arena.get(cid);
                let natural = content.text.min(max_col) + content.overhead.clamp(0.0, MAX_FIXED_WIDTH);
                want[c] = want[c].max(natural);
                if fixed[c].is_none() {
                    fixed[c] = node.and_then(|n| n.style.width.or(n.attrs.px_width.map(|w| w as f32))).filter(|w| w.is_finite() && *w > 0.0).map(|w| w.min(MAX_FIXED_WIDTH));
                }
                cc.push(content);
            }
            contents.push(cc);
        }
        let widths = fit_columns(&want, &fixed, table_budget(doc, table, cols));
        for (cells, cc) in cell_rows.iter().zip(&contents) {
            for (c, &cid) in cells.iter().enumerate() {
                let width = widths[c];
                let node = doc.arena.get(cid);
                plan.cells.insert(cid, CellPlan { width, align: node.and_then(|n| n.attrs.align) });
                let content = cc[c];
                if content.text.min(MAX_FIXED_WIDTH) + content.overhead.clamp(0.0, MAX_FIXED_WIDTH) > width {
                    let inner = (width - content.overhead).max(1.0);
                    if let Some(n) = node {
                        for &k in &n.children {
                            plan.leaves.insert(k, inner);
                        }
                    }
                }
            }
        }
    }
    plan
}

/// The width the columns of `table` must fit into: its own TCSS `width` or the viewport, minus its
/// margin, padding and border, and one cell for the scrollbar of a scrolling body.
fn table_budget(doc: &THTMLDocument, table: &Node, cols: u16) -> f32 {
    let s = &table.style;
    let mut b = s.width.filter(|w| w.is_finite()).unwrap_or(f32::from(cols));
    b -= s.margin.left.max(0.0) + s.margin.right.max(0.0) + s.padding.left.max(0.0) + s.padding.right.max(0.0);
    if s.border.is_some() {
        b -= 2.0;
    }
    let scrolls = table.children.iter().any(|c| doc.arena.get(*c).is_some_and(|n| n.attrs.table_role == Some(TableRole::Body) && n.style.overflow_y.scrolls()));
    if scrolls {
        b -= 1.0;
    }
    b.max(0.0)
}

/// Column widths: `fixed` columns keep their width (clamped to [`MAX_FIXED_WIDTH`]), the others take
/// their natural width, reduced (widest first, to a common level, never below [`MIN_COL_WIDTH`]) until
/// the sum fits `budget`. Bounded work whatever the inputs: the level scan runs over the natural widths of
/// the non-fixed columns only, each at most `MAX_MAX_COL` plus a clamped padding, and a budget that the
/// fixed columns already exceed goes straight to the floor.
pub fn fit_columns(want: &[f32], fixed: &[Option<f32>], budget: f32) -> Vec<f32> {
    let clean = |v: f32| if v.is_finite() { v.clamp(0.0, MAX_FIXED_WIDTH) } else { 0.0 };
    let w: Vec<f32> = want.iter().zip(fixed).map(|(n, f)| clean(f.unwrap_or(*n))).collect();
    let budget = if budget.is_finite() { budget.max(0.0) } else { 0.0 };
    if w.iter().sum::<f32>() <= budget {
        return w;
    }
    let fixed_sum: f32 = fixed.iter().flatten().map(|f| clean(*f)).sum();
    let room = budget - fixed_sum;
    let free = || w.iter().zip(fixed).filter(|(_, f)| f.is_none()).map(|(x, _)| *x);
    let sum_at = |level: f32| -> f32 { free().map(|x| x.min(level)).sum() };
    let top = free().fold(MIN_COL_WIDTH, f32::max).ceil() as u32;
    let mut level = MIN_COL_WIDTH;
    if room > 0.0 {
        // Largest whole level whose sum fits (at most 2 * MAX_FIXED_WIDTH steps; binary search keeps it cheap anyway).
        let (mut lo, mut hi) = (MIN_COL_WIDTH as u32, top.max(MIN_COL_WIDTH as u32));
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            if sum_at(mid as f32) <= room {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        level = lo as f32;
    }
    w.iter().zip(fixed).map(|(x, f)| if f.is_some() { *x } else { x.min(level) }).collect()
}

/// Display width of a string in cells (saturating), the measure the plan uses in mono mode.
pub fn text_width(s: &str) -> f32 {
    f32::from(s.lines().map(|l| UnicodeWidthCache::get().str_width(l)).max().unwrap_or(0))
}

/// `attrs` for a lowered node of `role`.
pub fn role_attrs(role: TableRole) -> NodeAttributes {
    NodeAttributes { table_role: Some(role), ..Default::default() }
}
