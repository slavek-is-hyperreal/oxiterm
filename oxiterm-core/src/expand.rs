use std::collections::HashMap;
use oxiterm_proto::dom::{Node, NodeId, NodeTag};
use oxiterm_renderer::document::THTMLDocument;
use anyhow::{bail, Result};

pub fn expand_for_node(
    doc: &mut THTMLDocument,
    for_node_id: NodeId,
    list: &[String],
    cache: &mut HashMap<NodeId, Vec<NodeId>>,
) -> Result<()> {
    {
        let node = doc.arena.get(for_node_id)
            .ok_or_else(|| anyhow::anyhow!("For node not found"))?;
        if node.tag != NodeTag::For {
            bail!("Node is not a For node");
        }
    }

    let template_ids: Vec<NodeId> = cache
        .entry(for_node_id)
        .or_insert_with(|| {
            doc.arena.get(for_node_id)
                .map(|n| n.children.clone())
                .unwrap_or_default()
        })
        .clone();

    for &tmpl_id in &template_ids {
        validate_template_node(doc, tmpl_id)?;
    }

    // The template lives only in `cache` (detached from the tree): left among the children it
    // would be laid out and drawn as a literal `{item}` before the first generated item.
    doc.arena.get_mut(for_node_id).unwrap().children.clear();

    for item in list {
        for &tmpl_id in &template_ids {
            let new_id = clone_node_replacing_item(doc, tmpl_id, item)?;
            let node = doc.arena.get_mut(for_node_id).unwrap();
            node.children.push(new_id);
        }
    }

    Ok(())
}

fn validate_template_node(doc: &THTMLDocument, node_id: NodeId) -> Result<()> {
    let node = doc.arena.get(node_id).ok_or_else(|| anyhow::anyhow!("Node not found"))?;
    if node.attrs.bind_state.is_some() || node.attrs.bind_value.is_some() || node.attrs.event_htmx.is_some() {
        bail!("Bindings in template are not supported in v1");
    }
    // One `<canvas>` per page: a template would clone it per item (BAD ACTOR 8.Draw D-03).
    // A data-bound table keeps generated rows and a cache keyed by its node id; a template clone per item would leak both.
    if node.attrs.rows.is_some() {
        bail!("a <table rows> cannot be repeated by a <for> template");
    }
    if node.attrs.chart.as_ref().is_some_and(|c| c.series_key.is_some() || c.label_key.is_some()) {
        bail!("a <chart series> cannot be repeated by a <for> template");
    }
    if node.attrs.src.as_deref() == Some(oxiterm_proto::dom::CANVAS_SRC) {
        bail!("a <canvas> cannot be repeated by a <for> template (one canvas per page)");
    }
    let children = node.children.clone();
    for cid in children {
        validate_template_node(doc, cid)?;
    }
    Ok(())
}

fn clone_node_replacing_item(
    doc: &mut THTMLDocument,
    src_id: NodeId,
    item_val: &str,
) -> Result<NodeId> {
    let (tag, attrs, text, child_ids, style, hover_style) = {
        let src = doc.arena.get(src_id).unwrap();
        (src.tag, src.attrs.clone(), src.text.clone(), src.children.clone(), src.style.clone(), src.hover_style.clone())
    };

    let new_text = text.map(|t| t.replace("{item}", item_val));
    let mut cloned = Node::new(tag);
    cloned.attrs = attrs;
    cloned.text = new_text;
    // The template was styled by the page cascade when it was parsed; a clone without its style
    // lost every class/tag rule and the default box of a `<chart>` (BA-UC-05).
    cloned.style = style;
    cloned.hover_style = hover_style;

    let new_id = doc.arena.alloc(cloned);
    let mut new_children = Vec::with_capacity(child_ids.len());
    for cid in child_ids {
        let new_child = clone_node_replacing_item(doc, cid, item_val)?;
        new_children.push(new_child);
    }
    doc.arena.get_mut(new_id).unwrap().children = new_children;
    Ok(new_id)
}

// ---------------------------------------------------------------------------------------------
// U.Table: data-bound table rows (docs/stages/U.Table/spec.md, sections 3.2, 5, 6, 8)
// ---------------------------------------------------------------------------------------------

use oxiterm_proto::dom::{CellAlign, TableRole};
use oxiterm_renderer::table::{self, CellSpec, RowSpec};

/// One generated row kept between expansions.
#[derive(Debug, Clone)]
struct GenRow {
    /// The list item the row was built from.
    key: String,
    /// How many identical items came before it (identical items are separate rows).
    occurrence: u32,
    id: NodeId,
    /// The row id of the item (for moving focus to the rebuilt row of the same record).
    rid: Option<String>,
}

/// What the expansion remembers of one `<table rows="...">` between patches.
#[derive(Debug, Default)]
pub struct TableCache {
    /// The static rows of the body were captured (once, at the first expansion: later the body
    /// also holds generated rows and the notice, which must never be taken for static rows).
    initialized: bool,
    /// The static rows of the body (the template), in order.
    static_body: Vec<NodeId>,
    rows: Vec<GenRow>,
    /// The "(+N rows not shown)" row, if shown: (N, node). Kept apart from `rows` so no item can collide with it.
    notice: Option<(usize, NodeId)>,
}

/// What one table expansion did, for the event loop (focus, hover, parent map).
#[derive(Debug, Default)]
pub struct TableOutcome {
    /// The row list or any row changed.
    pub changed: bool,
    /// Rows that were freed, with their row ids.
    pub removed: Vec<(NodeId, Option<String>)>,
    /// Rows that were built, with their row ids.
    pub added: Vec<(NodeId, Option<String>)>,
    /// Every node id that was freed (rows, cells, text).
    pub freed: Vec<NodeId>,
}

fn cell_text(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// A number of a JSON value: a number, or a string that holds one; anything else is "missing".
fn json_num(v: &serde_json::Value) -> f64 {
    match v {
        serde_json::Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        serde_json::Value::String(s) => s.trim().parse().unwrap_or(f64::NAN),
        _ => f64::NAN,
    }
}

/// The text of a cell object: `"t"`, or a sparkline (`"spark": [numbers]`, `"w"` columns, default 20, 4..=40).
fn cell_object_text(o: &serde_json::Map<String, serde_json::Value>) -> String {
    if let Some(a) = o.get("spark").and_then(|s| s.as_array()) {
        let w = o.get("w").and_then(|w| w.as_u64()).unwrap_or(20).clamp(4, 40) as usize;
        let vals: Vec<oxiterm_proto::dom::ChartNum> = a.iter().take(oxiterm_renderer::chart::MAX_POINTS).map(|v| oxiterm_proto::dom::ChartNum::new(json_num(v))).collect();
        return oxiterm_renderer::chart::spark_text(&vals, w);
    }
    o.get("t").map(cell_text).unwrap_or_default()
}

fn cell_from_json(v: &serde_json::Value) -> CellSpec {
    match v {
        serde_json::Value::Object(o) => CellSpec {
            text: cell_object_text(o),
            class: o.get("c").and_then(|c| c.as_str()).unwrap_or("").to_string(),
            align: o.get("a").and_then(|a| a.as_str()).and_then(CellAlign::parse),
        },
        other => CellSpec { text: cell_text(other), ..Default::default() },
    }
}

/// Reads one list item as a row (spec section 3.2). Anything that is not one of the three formats
/// becomes a one-cell row with the item text, so a bad item is visible.
pub fn parse_row_item(item: &str) -> RowSpec {
    let t = item.trim_start();
    if t.starts_with('{') || t.starts_with('[') {
        match serde_json::from_str::<serde_json::Value>(t) {
            Ok(serde_json::Value::Object(o)) => {
                return RowSpec {
                    id: o.get("id").map(cell_text).filter(|s| !s.is_empty()),
                    class: o.get("class").and_then(|c| c.as_str()).unwrap_or("").to_string(),
                    cells: o.get("cells").and_then(|c| c.as_array()).map(|a| a.iter().take(table::MAX_COLS).map(cell_from_json).collect()).unwrap_or_default(),
                };
            }
            Ok(serde_json::Value::Array(a)) => {
                return RowSpec { id: None, class: String::new(), cells: a.iter().take(table::MAX_COLS).map(cell_from_json).collect() };
            }
            _ => {}
        }
        return RowSpec { cells: vec![CellSpec { text: item.to_string(), ..Default::default() }], ..Default::default() };
    }
    RowSpec { cells: item.split('\t').take(table::MAX_COLS).map(|c| CellSpec { text: c.to_string(), ..Default::default() }).collect(), ..Default::default() }
}

// ---------------------------------------------------------------------------------------------
// U.Chart: data-bound charts (docs/stages/U.Chart/spec.md, section 4)
// ---------------------------------------------------------------------------------------------

/// Whether a list item is one point of a series (a bare number or a gap).
fn is_point_item(item: &str) -> bool {
    let t = item.trim();
    t.parse::<f64>().is_ok() || matches!(t.to_ascii_lowercase().as_str(), "-" | "n/a" | "null")
}

fn raw_series_from_item(item: &str) -> oxiterm_renderer::chart::RawSeries {
    use oxiterm_renderer::chart::{parse_number_list, RawSeries};
    let t = item.trim_start();
    if t.starts_with('{') || t.starts_with('[') {
        return match serde_json::from_str::<serde_json::Value>(t) {
            Ok(serde_json::Value::Array(a)) => RawSeries { values: a.iter().take(oxiterm_renderer::chart::MAX_POINTS * 4).map(json_num).collect(), ..Default::default() },
            Ok(serde_json::Value::Object(o)) => RawSeries {
                name: o.get("name").and_then(|n| n.as_str()).unwrap_or("").to_string(),
                values: o.get("values").and_then(|v| v.as_array()).map(|a| a.iter().take(oxiterm_renderer::chart::MAX_POINTS * 4).map(json_num).collect()).unwrap_or_default(),
                labels: o.get("labels").and_then(|v| v.as_array()).map(|a| a.iter().take(oxiterm_renderer::chart::MAX_POINTS).map(cell_text).collect()).unwrap_or_default(),
            },
            // bad JSON: an empty series that says so (shown, never silently dropped)
            _ => RawSeries { name: "(bad item)".into(), ..Default::default() },
        };
    }
    RawSeries { values: parse_number_list(item), ..Default::default() }
}

/// The data of a bound chart from its list items (spec section 4): either every item is one point of
/// a single series, or every item is a series (a JSON array of numbers, `{"name","values","labels"}`,
/// or numbers separated by commas, semicolons or spaces). `label_items` come from `label-key`.
pub fn chart_data_from_items(spec: &oxiterm_proto::dom::ChartSpec, items: &[String], label_items: &[String]) -> oxiterm_proto::dom::ChartData {
    use oxiterm_renderer::chart::{assemble, RawSeries, MAX_SERIES};
    let mut omitted = 0usize;
    let raw: Vec<RawSeries> = if !items.is_empty() && items.iter().all(|i| is_point_item(i)) {
        vec![RawSeries { values: items.iter().map(|i| i.trim().parse::<f64>().unwrap_or(f64::NAN)).collect(), ..Default::default() }]
    } else {
        omitted = items.len().saturating_sub(MAX_SERIES);
        items.iter().take(MAX_SERIES).map(|i| raw_series_from_item(i)).collect()
    };
    let labels: Vec<String> = if !label_items.is_empty() { label_items.to_vec() } else { spec.labels.clone() };
    let mut data = assemble(spec.kind, &spec.names, raw, labels);
    data.omitted_series += omitted as u32;
    data
}

/// Replaces the data of the bound chart `id` from its list items; returns whether anything changed.
/// A chart owns no child nodes, so nothing is allocated or freed (spec section 4.4).
pub fn expand_chart(doc: &mut THTMLDocument, id: NodeId, items: &[String], label_items: &[String]) -> bool {
    let Some(spec) = doc.arena.get(id).and_then(|n| n.attrs.chart.as_deref()) else { return false };
    let data = chart_data_from_items(spec, items, label_items);
    if data == spec.data {
        return false;
    }
    if let Some(spec) = doc.arena.get_mut(id).and_then(|n| n.attrs.chart.as_deref_mut()) {
        spec.data = data;
    }
    doc.mark_dirty(id);
    true
}

/// Cells of the rows among `rows` (ids that are not rows count 0).
fn count_row_cells(doc: &THTMLDocument, rows: &[NodeId]) -> usize {
    rows.iter().filter_map(|r| doc.arena.get(*r)).filter(|k| k.attrs.table_role == Some(TableRole::Row)).map(|k| k.children.len()).sum()
}

/// Expands the generated rows of the table `table_id` from `items` (spec section 6): rows whose
/// item is unchanged keep their nodes, the others are built (and styled from the page stylesheet),
/// and rows that are gone are freed.
///
/// # Errors
///
/// When `table_id` is not a lowered `<table>`.
pub fn expand_table_rows(doc: &mut THTMLDocument, table_id: NodeId, items: &[String], cache: &mut HashMap<NodeId, TableCache>) -> Result<TableOutcome> {
    let (action, max_col, body_id, col_aligns, static_cells) = {
        let t = doc.arena.get(table_id).ok_or_else(|| anyhow::anyhow!("Table node not found"))?;
        if t.attrs.table_role != Some(TableRole::Table) {
            bail!("Node is not a table");
        }
        let body = t
            .children
            .iter()
            .copied()
            .find(|c| doc.arena.get(*c).is_some_and(|n| n.attrs.table_role == Some(TableRole::Body)))
            .ok_or_else(|| anyhow::anyhow!("table has no body"))?;
        // The head row that gives the column alignment: the first row of only header cells.
        let aligns: Vec<Option<CellAlign>> = t
            .children
            .iter()
            .filter_map(|c| doc.arena.get(*c))
            .find(|r| r.attrs.table_role == Some(TableRole::Row))
            .map(|r| r.children.iter().filter_map(|c| doc.arena.get(*c)).map(|c| c.attrs.align).collect())
            .unwrap_or_default();
        (t.attrs.row_action.clone(), t.attrs.max_col.unwrap_or(table::DEFAULT_MAX_COL), body, aligns, count_row_cells(doc, &t.children))
    };
    let entry = cache.entry(table_id).or_default();
    if !entry.initialized {
        entry.static_body = doc.arena.get(body_id).map(|b| b.children.clone()).unwrap_or_default();
        entry.initialized = true;
    }
    // The budget is the cell cap minus the static cells only (head rows and static body rows): the
    // rows generated last time are about to be reused or freed, they must not count twice (BA-UT-01).
    let static_cells = static_cells + count_row_cells(doc, &entry.static_body);
    // Old generated rows by (item, occurrence).
    let mut old: HashMap<(String, u32), GenRow> = entry.rows.drain(..).map(|r| ((r.key.clone(), r.occurrence), r)).collect();
    let old_notice = entry.notice.take();
    let mut notice: Option<(usize, NodeId)> = None;
    let static_len = entry.static_body.len();
    let old_order: Vec<NodeId> = doc.arena.get(body_id).map(|b| b.children.iter().skip(static_len).copied().collect()).unwrap_or_default();
    let mut budget = table::MAX_CELLS.saturating_sub(static_cells);
    let mut seen: HashMap<&str, u32> = HashMap::new();
    let mut new_rows: Vec<GenRow> = Vec::with_capacity(items.len().min(table::MAX_GENERATED_ROWS));
    let mut out = TableOutcome::default();
    let mut built_roots = Vec::new();
    let mut shown = 0usize;
    for item in items.iter().take(table::MAX_GENERATED_ROWS) {
        if budget == 0 {
            break;
        }
        let occ = seen.entry(item.as_str()).or_insert(0);
        let occurrence = *occ;
        *occ += 1;
        if let Some(r) = old.remove(&(item.clone(), occurrence)) {
            budget = budget.saturating_sub(doc.arena.get(r.id).map_or(0, |n| n.children.len()));
            new_rows.push(r);
            shown += 1;
            continue;
        }
        let spec = parse_row_item(item);
        if spec.cells.len() > budget {
            break;
        }
        budget -= spec.cells.len();
        let rid = spec.id.clone().filter(|i| table::valid_id(i));
        let id = table::build_row(doc, &spec, &col_aligns, max_col, action.as_deref());
        built_roots.push(id);
        out.added.push((id, rid.clone()));
        new_rows.push(GenRow { key: item.clone(), occurrence, id, rid });
        shown += 1;
    }
    if shown < items.len() {
        let more = items.len() - shown;
        match old_notice {
            Some((n, id)) if n == more => notice = Some((more, id)),
            _ => {
                let spec = RowSpec { cells: vec![CellSpec { text: format!("(+{more} rows not shown)"), class: "table-more".into(), ..Default::default() }], ..Default::default() };
                let id = table::build_row(doc, &spec, &col_aligns, 40, None);
                built_roots.push(id);
                out.added.push((id, None));
                notice = Some((more, id));
            }
        }
    }
    if let Some((_, id)) = old_notice {
        if notice.map(|n| n.1) != Some(id) {
            out.removed.push((id, None));
            out.freed.extend(table::free_subtree(doc, id));
        }
    }
    for (_, r) in old {
        out.removed.push((r.id, r.rid.clone()));
        out.freed.extend(table::free_subtree(doc, r.id));
    }
    table::restyle_nodes(doc, &built_roots);
    let new_order: Vec<NodeId> = new_rows.iter().map(|r| r.id).chain(notice.map(|n| n.1)).collect();
    out.changed = new_order != old_order || !out.removed.is_empty() || !out.added.is_empty();
    if out.changed {
        let entry = cache.get_mut(&table_id).expect("entry exists");
        let mut children = entry.static_body.clone();
        children.extend(new_order);
        if let Some(b) = doc.arena.get_mut(body_id) {
            b.children = children;
        }
        doc.mark_dirty(body_id);
    }
    let e = cache.get_mut(&table_id).expect("entry exists");
    e.rows = new_rows;
    e.notice = notice;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_24_expand_basic() {
        let mut doc = THTMLDocument::new();
        let mut for_node = Node::new(NodeTag::For);
        for_node.attrs.each = Some("items".to_string());
        
        let mut tmpl_node = Node::new(NodeTag::Text);
        tmpl_node.text = Some("Value: {item}".to_string());
        
        let tmpl_id = doc.arena.alloc(tmpl_node);
        for_node.children.push(tmpl_id);
        
        let for_id = doc.arena.alloc(for_node);
        doc.root = for_id;
        
        let mut cache = HashMap::new();
        let list = vec!["A".to_string(), "B".to_string()];
        
        expand_for_node(&mut doc, for_id, &list, &mut cache).unwrap();
        
        let node = doc.arena.get(for_id).unwrap();
        assert_eq!(node.children.len(), 2, "the template is not a child any more");
        assert!(!node.children.contains(&tmpl_id));
        
        let val_a = doc.arena.get(node.children[0]).unwrap();
        assert_eq!(val_a.text.as_deref(), Some("Value: A"));
        
        let val_b = doc.arena.get(node.children[1]).unwrap();
        assert_eq!(val_b.text.as_deref(), Some("Value: B"));
    }

    #[test]
    fn test_25_expand_twice_shrinks() {
        let mut doc = THTMLDocument::new();
        let mut for_node = Node::new(NodeTag::For);
        for_node.attrs.each = Some("items".to_string());
        
        let mut tmpl_node = Node::new(NodeTag::Text);
        tmpl_node.text = Some("Value: {item}".to_string());
        
        let tmpl_id = doc.arena.alloc(tmpl_node);
        for_node.children.push(tmpl_id);
        
        let for_id = doc.arena.alloc(for_node);
        doc.root = for_id;
        
        let mut cache = HashMap::new();
        
        let list1 = vec!["A".to_string(), "B".to_string(), "C".to_string()];
        expand_for_node(&mut doc, for_id, &list1, &mut cache).unwrap();
        {
            let node = doc.arena.get(for_id).unwrap();
            assert_eq!(node.children.len(), 3);
        }
        
        let list2 = vec!["D".to_string()];
        expand_for_node(&mut doc, for_id, &list2, &mut cache).unwrap();
        {
            let node = doc.arena.get(for_id).unwrap();
            assert_eq!(node.children.len(), 1);
            let val_d = doc.arena.get(node.children[0]).unwrap();
            assert_eq!(val_d.text.as_deref(), Some("Value: D"));
        }
    }

    #[test]
    #[test]
    fn expand_with_empty_list_leaves_no_children() {
        let mut doc = THTMLDocument::new();
        let mut for_node = Node::new(NodeTag::For);
        for_node.attrs.each = Some("items".to_string());
        let mut tmpl_node = Node::new(NodeTag::Text);
        tmpl_node.text = Some("{item}".to_string());
        let tmpl_id = doc.arena.alloc(tmpl_node);
        for_node.children.push(tmpl_id);
        let for_id = doc.arena.alloc(for_node);
        doc.root = for_id;
        let mut cache = HashMap::new();
        expand_for_node(&mut doc, for_id, &[], &mut cache).unwrap();
        assert!(doc.arena.get(for_id).unwrap().children.is_empty());
        // the template is still known: a later fill works
        expand_for_node(&mut doc, for_id, &["A".to_string()], &mut cache).unwrap();
        assert_eq!(doc.arena.get(for_id).unwrap().children.len(), 1);
    }

    #[test]
    fn test_36_restricted_template_returns_err() {
        let mut doc = THTMLDocument::new();
        let mut for_node = Node::new(NodeTag::For);
        for_node.attrs.each = Some("items".to_string());
        
        let mut tmpl_node = Node::new(NodeTag::Input);
        tmpl_node.attrs.bind_value = Some("some_key".to_string());
        
        let tmpl_id = doc.arena.alloc(tmpl_node);
        for_node.children.push(tmpl_id);
        
        let for_id = doc.arena.alloc(for_node);
        doc.root = for_id;
        
        let mut cache = HashMap::new();
        let list = vec!["A".to_string()];
        
        let res = expand_for_node(&mut doc, for_id, &list, &mut cache);
        assert!(res.is_err());
    }
}
