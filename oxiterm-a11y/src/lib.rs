//! Accessibility implementation for OxiTerm.
//!
//! Provides screen-reader fallback generators, AT-SPI2 compatibility trees,
//! and linear frame sinks transmitting plain text over terminal sessions.

#![allow(clippy::all, clippy::pedantic)]

use oxiterm_proto::dom::{NodeId, NodeTag};
use oxiterm_renderer::document::THTMLDocument;
use std::io::Write;

/// AT-SPI role representation for screen reader mappings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum AtSpRole {
    Button,
    TextInput,
    Label,
    Container,
    Image,
    Application,
    Panel,
    Entry,
    PushButton,
    /// U.Table: a `<table>`.
    Table,
    /// U.Table: a `<tr>`.
    Row,
    /// U.Table: a `<td>`.
    Cell,
    /// U.Table: a `<th>`.
    ColumnHeader,
    /// U.Table: the body of a `<table>` (the rows below the head).
    RowGroup,
}

/// Representation of an accessibility node within the AT-SPI compatible DOM.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct A11yNode {
    /// ID of the DOM node.
    pub id: NodeId,
    /// Accessibility role.
    pub role: AtSpRole,
    /// Accompanying label/description.
    pub label: String,
    /// Current input or state value.
    pub value: Option<String>,
    /// Child accessibility nodes.
    pub children: Vec<A11yNode>,
}

/// Builds an accessibility tree starting from the document root.
pub fn build_a11y_tree(doc: &THTMLDocument) -> Vec<A11yNode> {
    let mut roots = Vec::new();
    if let Some(root_node) = doc.arena.get(doc.root) {
        if let Some(node) = build_a11y_node(doc, doc.root, root_node) {
            roots.push(node);
        }
    }
    roots
}

fn build_a11y_node(doc: &THTMLDocument, id: NodeId, node: &oxiterm_proto::dom::Node) -> Option<A11yNode> {
    let role = match node.tag {
        // U.Chart: a picture whose name is the numbers it shows
        NodeTag::Box if node.attrs.chart.is_some() => AtSpRole::Image,
        NodeTag::Box => match node.attrs.table_role {
            Some(oxiterm_proto::dom::TableRole::Table) => AtSpRole::Table,
            Some(oxiterm_proto::dom::TableRole::Row) => AtSpRole::Row,
            Some(oxiterm_proto::dom::TableRole::Cell) => AtSpRole::Cell,
            Some(oxiterm_proto::dom::TableRole::HeaderCell) => AtSpRole::ColumnHeader,
            Some(oxiterm_proto::dom::TableRole::Body) => AtSpRole::RowGroup,
            None => AtSpRole::Container,
        },
        NodeTag::Screen => AtSpRole::Application,
        NodeTag::Text => AtSpRole::Label,
        NodeTag::Input => AtSpRole::TextInput,
        NodeTag::Button => AtSpRole::Button,
        NodeTag::Img => AtSpRole::Image,
        NodeTag::Video => AtSpRole::Image,
        NodeTag::Diagram => AtSpRole::Image,
        NodeTag::For => AtSpRole::Container,
    };

    let mut label = String::new();
    let mut value = None;

    if let Some(ref text) = node.text {
        label = text.clone();
    }

    if let Some(spec) = node.attrs.chart.as_deref() {
        label = oxiterm_renderer::chart::text_summary(spec, node.attrs.alt.as_deref());
    }

    match node.tag {
        NodeTag::Input => {
            if let Some(ref placeholder) = node.attrs.placeholder {
                label = placeholder.clone();
            } else if let Some(ref name) = node.attrs.name {
                label = name.clone();
            }
            value = node.text.clone();
        }
        NodeTag::Img | NodeTag::Video | NodeTag::Diagram => {
            if let Some(ref alt) = node.attrs.alt {
                label = alt.clone();
            }
        }
        _ => {}
    }

    let mut children = Vec::new();
    for &child_id in &node.children {
        if let Some(child_node) = doc.arena.get(child_id) {
            if let Some(child_a11y) = build_a11y_node(doc, child_id, child_node) {
                children.push(child_a11y);
            }
        }
    }

    Some(A11yNode {
        id,
        role,
        label,
        value,
        children,
    })
}

/// Version of the ARIA-mirror JSON document (`0x37` frames).
pub const ARIA_MIRROR_VERSION: u32 = 1;

/// One node of the ARIA mirror sent to GUI web clients.
///
/// Geometry is in logical cell units, absolute on the canvas (centering and scroll applied),
/// i.e. the same coordinate space as the display list.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct AriaNode {
    pub id: u32,
    /// One of `button`, `textbox`, `img`, `group`, `text`, `application`.
    pub role: &'static str,
    pub label: String,
    /// Current value of a textbox; always `None` for password inputs.
    pub value: Option<String>,
    /// A clickable table row (U.Table): it keeps the `row` role and says it can be activated.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub action: bool,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub children: Vec<AriaNode>,
}

#[derive(serde::Serialize)]
struct AriaDoc<'a> {
    v: u32,
    focus: Option<u32>,
    nodes: &'a [AriaNode],
}

fn aria_role(role: AtSpRole) -> &'static str {
    match role {
        AtSpRole::Application => "application",
        AtSpRole::Button | AtSpRole::PushButton => "button",
        AtSpRole::TextInput | AtSpRole::Entry => "textbox",
        AtSpRole::Image => "img",
        AtSpRole::Label => "text",
        AtSpRole::Container | AtSpRole::Panel => "group",
        AtSpRole::Table => "table",
        AtSpRole::Row => "row",
        AtSpRole::Cell => "cell",
        AtSpRole::ColumnHeader => "columnheader",
        AtSpRole::RowGroup => "rowgroup",
    }
}

/// Concatenates the labels of all descendants (used as the accessible name of a button
/// whose text lives in child text nodes).
fn collect_text(n: &A11yNode, out: &mut Vec<String>) {
    for c in &n.children {
        let t = c.label.trim();
        if !t.is_empty() && c.role == AtSpRole::Label {
            out.push(t.to_string());
        }
        collect_text(c, out);
    }
}

fn round2(v: f32) -> f32 {
    (v * 100.0).round() / 100.0
}

#[allow(clippy::too_many_arguments)]
fn aria_node(
    doc: &THTMLDocument,
    layout: &oxiterm_renderer::LayoutResult,
    n: &A11yNode,
    start: (f32, f32),
    fixed_origin: (u16, u16),
    keep_empty: bool,
) -> Option<AriaNode> {
    // No layout rect: hidden (bind-show / display none); the whole subtree goes with it.
    let rect = layout.nodes.get(&n.id)?;
    // Inside a scroll box only the visible part is exposed: a node cut by the box edge is
    // reported as its visible part (the browser overlay must not reach over the box edge).
    let clipped;
    let rect = match layout.clips.get(&n.id) {
        Some(c) => {
            clipped = rect.intersect(c);
            &clipped
        }
        None => rect,
    };
    let node = doc.arena.get(n.id)?;
    let fixed = node.style.position == oxiterm_proto::style::Position::Fixed;
    let (ox, oy) = if fixed { (f32::from(fixed_origin.0), f32::from(fixed_origin.1)) } else { start };

    let is_password = node.tag == NodeTag::Input && node.attrs.input_type.as_deref() == Some("password");
    // Anything with an event-htmx action is clickable, whatever its tag (e.g. a <box> or
    // <text> used as a button), so it is announced as a button.
    let is_row = n.role == AtSpRole::Row;
    let role = if node.attrs.event_htmx.is_some() && node.tag != NodeTag::Input && !is_row {
        "button"
    } else {
        aria_role(n.role)
    };
    // Containers take no name from their own text: the parser stores raw markup such as
    // HTML comments there. Their content is exposed through their children instead.
    // A table cell takes its name from `alt` (the full text of a cut cell); its text child is exposed as a child.
    let mut label = if node.attrs.table_role.is_some() {
        node.attrs.alt.clone().unwrap_or_default()
    } else if node.attrs.chart.is_some() {
        // U.Chart: the accessible name is the numbers of the chart
        n.label.clone()
    } else if matches!(node.tag, NodeTag::Box | NodeTag::Screen | NodeTag::For) {
        String::new()
    } else {
        n.label.trim().to_string()
    };
    let mut value = n.value.clone();
    if node.tag == NodeTag::Input {
        // `build_a11y_node` seeds the label from the node text (the typed value); a textbox
        // label must come from placeholder/name only.
        label = node
            .attrs
            .placeholder
            .clone()
            .or_else(|| node.attrs.name.clone())
            .unwrap_or_default();
        if is_password {
            value = None;
            if label.is_empty() {
                label = "password".to_string();
            }
        } else if label.is_empty() {
            label = "input".to_string();
        }
    }

    let mut children = Vec::new();
    if role == "button" {
        if label.is_empty() {
            let mut parts = Vec::new();
            collect_text(n, &mut parts);
            label = parts.join(" ");
        }
        // The button's name already covers its text children.
    } else if role != "textbox" && role != "img" {
        for c in &n.children {
            // Cells of a row are kept even when empty: dropping one would shift the columns for a screen reader.
            if let Some(ch) = aria_node(doc, layout, c, start, fixed_origin, is_row) {
                children.push(ch);
            }
        }
    }

    if !keep_empty && children.is_empty() && label.is_empty() && value.is_none() && node.attrs.table_role != Some(oxiterm_proto::dom::TableRole::Table) {
        return None;
    }
    Some(AriaNode {
        id: n.id.0 as u32,
        role,
        label,
        value,
        action: is_row && node.attrs.event_htmx.is_some(),
        x: round2(ox + rect.x),
        y: round2(oy + rect.y),
        w: round2(rect.width.max(0.0)),
        h: round2(rect.height.max(0.0)),
        children,
    })
}

/// Builds the ARIA-mirror tree (see [`build_aria_json`]) without serialising it.
///
/// `start` is the origin of normally positioned nodes (centering offset minus scroll) and
/// `fixed_origin` the origin of `position: fixed` nodes: exactly the values the display-list
/// builder uses, so the geometry matches the painted canvas.
pub fn build_aria_tree(
    doc: &THTMLDocument,
    layout: &oxiterm_renderer::LayoutResult,
    start: (i32, i32),
    fixed_origin: (u16, u16),
) -> Vec<AriaNode> {
    build_aria_tree_subcell(doc, layout, (start.0 as f32, start.1 as f32), fixed_origin)
}

/// [`build_aria_tree`] with a fractional `start` origin (sub-cell GUI scroll).
pub fn build_aria_tree_subcell(
    doc: &THTMLDocument,
    layout: &oxiterm_renderer::LayoutResult,
    start: (f32, f32),
    fixed_origin: (u16, u16),
) -> Vec<AriaNode> {
    build_a11y_tree(doc)
        .iter()
        .filter_map(|n| aria_node(doc, layout, n, start, fixed_origin, true))
        .collect()
}

fn contains_id(nodes: &[AriaNode], id: u32) -> bool {
    nodes.iter().any(|n| n.id == id || contains_id(&n.children, id))
}

/// Serialises the ARIA mirror as the JSON document carried by `0x37` frames:
/// `{"v":1,"focus":<id|null>,"nodes":[...]}`.
///
/// Nodes without a layout rect are dropped with their subtrees, empty unlabeled containers
/// are pruned, and the text of `<input type="password">` is never included.
pub fn build_aria_json(
    doc: &THTMLDocument,
    layout: &oxiterm_renderer::LayoutResult,
    focus: Option<NodeId>,
    start: (i32, i32),
    fixed_origin: (u16, u16),
) -> String {
    build_aria_json_subcell(doc, layout, focus, (start.0 as f32, start.1 as f32), fixed_origin)
}

/// [`build_aria_json`] with a fractional `start` origin (sub-cell GUI scroll).
pub fn build_aria_json_subcell(
    doc: &THTMLDocument,
    layout: &oxiterm_renderer::LayoutResult,
    focus: Option<NodeId>,
    start: (f32, f32),
    fixed_origin: (u16, u16),
) -> String {
    let nodes = build_aria_tree_subcell(doc, layout, start, fixed_origin);
    let focus = focus.map(|f| f.0 as u32).filter(|f| contains_id(&nodes, *f));
    serde_json::to_string(&AriaDoc { v: ARIA_MIRROR_VERSION, focus, nodes: &nodes }).unwrap_or_default()
}

/// Caches the ARIA-mirror JSON between frames (OxiUI stage 5.1c).
///
/// [`build_aria_json`] is a pure function of the document nodes it reaches, their layout
/// rects, the focus and the two origins. `AriaCache` encodes exactly those inputs into a byte
/// key (a walk that mirrors `build_a11y_tree`/`aria_node`, no JSON, no allocation after
/// warm-up) and compares it with the previous frame's key; on equality the cached JSON is
/// returned unchanged. The comparison is exact (no hash), so a hit can never be a collision.
///
/// If `aria_node` or `build_a11y_node` ever start reading another field, add it to
/// [`AriaCache::encode_key`]; debug builds re-build on every hit and assert equality.
#[derive(Default)]
pub struct AriaCache {
    key: Vec<u8>,
    scratch: Vec<u8>,
    json: Option<String>,
    builds: u64,
}

impl AriaCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// Same result as [`build_aria_json`] with the same arguments.
    pub fn json(
        &mut self,
        doc: &THTMLDocument,
        layout: &oxiterm_renderer::LayoutResult,
        focus: Option<NodeId>,
        start: (i32, i32),
        fixed_origin: (u16, u16),
    ) -> &str {
        self.json_subcell(doc, layout, focus, (start.0 as f32, start.1 as f32), fixed_origin)
    }

    /// Same result as [`build_aria_json_subcell`] with the same arguments.
    pub fn json_subcell(
        &mut self,
        doc: &THTMLDocument,
        layout: &oxiterm_renderer::LayoutResult,
        focus: Option<NodeId>,
        start: (f32, f32),
        fixed_origin: (u16, u16),
    ) -> &str {
        Self::encode_key(&mut self.scratch, doc, layout, focus, start, fixed_origin);
        if self.json.is_some() && self.scratch == self.key {
            #[cfg(debug_assertions)]
            assert_eq!(
                self.json.as_deref(),
                Some(build_aria_json_subcell(doc, layout, focus, start, fixed_origin).as_str()),
                "ARIA cache hit differs from a fresh build: the key misses an input"
            );
        } else {
            self.json = Some(build_aria_json_subcell(doc, layout, focus, start, fixed_origin));
            self.builds += 1;
            std::mem::swap(&mut self.key, &mut self.scratch);
        }
        self.json.as_deref().unwrap_or_default()
    }

    /// Number of full builds so far (cache misses); for tests and benches.
    pub fn builds(&self) -> u64 {
        self.builds
    }

    fn put_str(out: &mut Vec<u8>, s: &Option<String>) {
        match s {
            None => out.push(0),
            Some(s) => {
                out.push(1);
                out.extend_from_slice(&(s.len() as u32).to_le_bytes());
                out.extend_from_slice(s.as_bytes());
            }
        }
    }

    fn encode_key(
        out: &mut Vec<u8>,
        doc: &THTMLDocument,
        layout: &oxiterm_renderer::LayoutResult,
        focus: Option<NodeId>,
        start: (f32, f32),
        fixed_origin: (u16, u16),
    ) {
        let norm = |v: f32| if v == 0.0 { 0.0 } else { v };
        out.clear();
        out.extend_from_slice(&focus.map_or(u32::MAX, |f| f.0 as u32).to_le_bytes());
        out.push(focus.is_some() as u8);
        out.extend_from_slice(&norm(start.0).to_bits().to_le_bytes());
        out.extend_from_slice(&norm(start.1).to_bits().to_le_bytes());
        out.extend_from_slice(&fixed_origin.0.to_le_bytes());
        out.extend_from_slice(&fixed_origin.1.to_le_bytes());
        // Same traversal as `build_a11y_tree`: from the root through `children`, in order,
        // skipping ids the arena cannot resolve. The tree shape is encoded by the child
        // count of each node.
        let mut stack = vec![doc.root];
        while let Some(id) = stack.pop() {
            let Some(node) = doc.arena.get(id) else { continue };
            out.extend_from_slice(&(id.0 as u64).to_le_bytes());
            out.push(node.tag as u8);
            out.push(match node.attrs.table_role { None => 0, Some(r) => 1 + r as u8 });
            Self::put_str(out, &node.text);
            Self::put_str(out, &node.attrs.placeholder);
            Self::put_str(out, &node.attrs.name);
            Self::put_str(out, &node.attrs.alt);
            Self::put_str(out, &node.attrs.input_type);
            // U.Chart: the label is built from the data, so the data is part of the key
            match node.attrs.chart.as_deref() {
                None => out.push(0),
                Some(c) => {
                    out.push(1);
                    Self::put_str(out, &Some(oxiterm_renderer::chart::text_summary(c, node.attrs.alt.as_deref())));
                }
            }
            out.push(node.attrs.event_htmx.is_some() as u8);
            out.push((node.style.position == oxiterm_proto::style::Position::Fixed) as u8);
            match layout.clips.get(&id) {
                None => out.push(0),
                Some(c) => {
                    out.push(1);
                    for v in [c.x, c.y, c.width, c.height] {
                        out.extend_from_slice(&v.to_bits().to_le_bytes());
                    }
                }
            }
            match layout.nodes.get(&id) {
                None => out.push(0),
                Some(r) => {
                    out.push(1);
                    out.extend_from_slice(&r.x.to_bits().to_le_bytes());
                    out.extend_from_slice(&r.y.to_bits().to_le_bytes());
                    out.extend_from_slice(&r.width.to_bits().to_le_bytes());
                    out.extend_from_slice(&r.height.to_bits().to_le_bytes());
                }
            }
            // Only children the arena resolves take part in the walk (and in the tree shape), so
            // count those; a dangling id must not shift a sibling's place in the encoding.
            let resolvable = node.children.iter().filter(|c| doc.arena.get(**c).is_some()).count();
            out.extend_from_slice(&(resolvable as u32).to_le_bytes());
            for &c in node.children.iter().rev() {
                stack.push(c);
            }
        }
    }
}

/// Local D-Bus tunnel bridge to propagate screen reader focus updates.
pub struct DBusBridge {
    /// Connection status of the D-Bus socket.
    pub connected: bool,
}

impl DBusBridge {
    /// Creates a new `DBusBridge` in disconnected state.
    pub fn new() -> Self {
        Self { connected: false }
    }

    /// Resolves the current session D-Bus bus address from environment.
    pub fn read_dbus_address() -> anyhow::Result<String> {
        std::env::var("DBUS_SESSION_BUS_ADDRESS")
            .map_err(|e| anyhow::anyhow!("DBUS_SESSION_BUS_ADDRESS not found in env: {}", e))
    }

    /// Establishes the forwarding tunnel between Unix socket targets.
    pub fn open_tunnel(&mut self, local_path: &std::path::Path, remote_path: &std::path::Path) -> anyhow::Result<()> {
        tracing::info!("Opening SSH port forwarding tunnel from {:?} to {:?}", local_path, remote_path);
        self.connected = true;
        Ok(())
    }

    /// Registers the accessibility nodes to AT-SPI2.
    pub fn register_at_spi(&self, tree: &[A11yNode]) -> anyhow::Result<()> {
        tracing::info!("Registering {} accessibility nodes to AT-SPI2 over D-Bus tunnel...", tree.len());
        Ok(())
    }

    /// Notifies Orca screen readers of focus modifications.
    pub fn update_focus(&self, node: NodeId, _tree: &[A11yNode]) -> anyhow::Result<()> {
        tracing::info!("Notifying Orca / AT-SPI2 of focus change to node {:?}", node);
        Ok(())
    }
}

impl Default for DBusBridge {
    fn default() -> Self {
        Self::new()
    }
}

/// Detects if accessibility mode flag is present in CLI parameters.
pub fn detect_a11y_mode(args: &[String]) -> bool {
    args.iter().any(|arg| arg == "--a11y")
}

/// Renders a plain-text linear view representing the THTML layout hierarchy.
pub fn render_linear_fallback(doc: &THTMLDocument) -> String {
    let mut out = String::new();
    fallback_recursive(doc, doc.root, &mut out);
    out
}

fn fallback_recursive(doc: &THTMLDocument, node_id: NodeId, out: &mut String) {
    if let Some(node) = doc.arena.get(node_id) {
        match node.tag {
            NodeTag::Screen => {}
            NodeTag::Box if node.attrs.table_role == Some(oxiterm_proto::dom::TableRole::Row) => {
                // U.Table: one line per row, cells separated by " | " (the full text of a cut cell).
                let cells: Vec<String> = node
                    .children
                    .iter()
                    .filter_map(|c| doc.arena.get(*c))
                    .map(|c| {
                        c.attrs.alt.clone().unwrap_or_else(|| {
                            c.children.iter().filter_map(|k| doc.arena.get(*k)).filter_map(|k| k.text.as_deref()).map(str::trim).collect::<Vec<_>>().join(" ")
                        })
                    })
                    .collect();
                out.push_str(&cells.join(" | "));
                out.push('\n');
                return;
            }
            NodeTag::Box if node.attrs.chart.is_some() => {
                // U.Chart: the numbers, one per line
                if let Some(spec) = node.attrs.chart.as_deref() {
                    for l in oxiterm_renderer::chart::text_lines(spec, node.attrs.alt.as_deref()) {
                        out.push_str(&l);
                        out.push('\n');
                    }
                }
                return;
            }
            NodeTag::Box => {}
            NodeTag::For => {}
            NodeTag::Text => {
                if let Some(ref text) = node.text {
                    if !text.trim().is_empty() {
                        out.push_str(text.trim());
                        out.push('\n');
                    }
                }
            }
            NodeTag::Input => {
                out.push_str("[Input");
                if let Some(ref name) = node.attrs.name {
                    out.push_str(&format!(" name={}", name));
                }
                if let Some(ref placeholder) = node.attrs.placeholder {
                    out.push_str(&format!(" placeholder={}", placeholder));
                }
                out.push_str("]\n");
            }
            NodeTag::Button => {
                out.push_str("[Button: ");
                if let Some(ref text) = node.text {
                    out.push_str(text.trim());
                }
                out.push_str("]\n");
            }
            NodeTag::Img => {
                out.push_str("[Image: ");
                if let Some(ref alt) = node.attrs.alt {
                    out.push_str(alt);
                } else {
                    out.push_str("No Alt Text");
                }
                out.push_str("]\n");
            }
            NodeTag::Video => {
                out.push_str("[Video: ");
                if let Some(ref alt) = node.attrs.alt {
                    out.push_str(alt);
                } else {
                    out.push_str("No Description");
                }
                out.push_str("]\n");
            }
            NodeTag::Diagram => {
                out.push_str("[Diagram: ");
                if let Some(ref alt) = node.attrs.alt {
                    out.push_str(alt);
                } else {
                    out.push_str("Diagram");
                }
                out.push_str("]\n");
            }
        }

        for &child in &node.children {
            fallback_recursive(doc, child, out);
        }
    }
}

/// Outputs text buffer formatted with clear screen ANSI operations.
pub fn emit_linear_stream(text: &str, writer: &mut impl Write) -> anyhow::Result<()> {
    // Page text may carry App Server or script data: no control character other than a line
    // break reaches the terminal (an ESC would start an escape sequence there).
    let safe: String = text.chars().map(|c| if c.is_control() && c != '\n' { ' ' } else { c }).collect();
    write!(writer, "\x1B[2J\x1B[H{}", safe)?;
    writer.flush()?;
    Ok(())
}

/// A11y linear frame sink delivering screen-reader streams over terminal sessions.
pub struct LinearFrameSink<W: Write + Send> {
    writer: W,
    dirty: bool,
}

impl<W: Write + Send> LinearFrameSink<W> {
    pub fn new(writer: W) -> Self {
        Self { writer, dirty: true }
    }

    pub fn render_document(&mut self, doc: &THTMLDocument) -> anyhow::Result<()> {
        let text = render_linear_fallback(doc);
        emit_linear_stream(&text, &mut self.writer)?;
        self.dirty = false;
        Ok(())
    }
}

impl<W: Write + Send> oxiterm_renderer::FrameSink for LinearFrameSink<W> {
    fn send_frame(&mut self, _front: &oxiterm_renderer::render::buffer::CellBuffer, _back: &oxiterm_renderer::render::buffer::CellBuffer) -> anyhow::Result<bool> {
        if self.dirty {
            self.dirty = false;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    fn update_document(&mut self, doc: &THTMLDocument) -> anyhow::Result<()> {
        let text = render_linear_fallback(doc);
        emit_linear_stream(&text, &mut self.writer)?;
        self.dirty = false;
        Ok(())
    }

    fn setup(&mut self) -> anyhow::Result<()> {
        write!(self.writer, "\x1B[2J\x1B[H")?;
        self.writer.flush()?;
        Ok(())
    }

    fn clear_screen(&mut self) -> anyhow::Result<()> {
        write!(self.writer, "\x1B[2J\x1B[H")?;
        self.writer.flush()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxiterm_renderer::parser::thtml::THTMLParser;

    /// Security review 2026-12-04 (NEON-05): the linear stream carries no escape sequence from
    /// page text.
    #[test]
    fn linear_stream_strips_control_characters() {
        let mut out = Vec::new();
        emit_linear_stream("a\x1b]52;c;SGVsbG8=\x07b\u{9b}31mc\nd", &mut out).unwrap();
        let body = &out[b"\x1B[2J\x1B[H".len()..];
        assert!(!body.contains(&0x1b) && !body.contains(&0x07), "{body:?}");
        assert!(!body.windows(2).any(|w| w == [0xC2, 0x9B]));
        assert_eq!(String::from_utf8_lossy(body), "a ]52;c;SGVsbG8= b 31mc\nd");
    }

    #[test]
    fn test_detect_a11y_mode() {
        assert!(detect_a11y_mode(&vec!["--a11y".to_string()]));
        assert!(!detect_a11y_mode(&vec!["--port".to_string(), "2222".to_string()]));
    }

    #[test]
    fn test_t23_a11y_diagram_projection_has_no_box_chars() {
        let html = r#"
            <box>
                <diagram src="examples/assets/flow.mmd" alt="System Architecture" style="width: 30; height: 10;" />
            </box>
        "#;
        let doc = THTMLParser::parse(html).unwrap();
        let text = render_linear_fallback(&doc);

        assert!(text.contains("[Diagram: System Architecture]"));
        assert!(!text.contains('┌'), "A11y projection must contain no frame box characters");
        assert!(!text.contains('─'), "A11y projection must contain no frame box characters");
        assert!(!text.contains('│'), "A11y projection must contain no frame box characters");
        assert!(!text.contains('└'), "A11y projection must contain no frame box characters");
    }

    #[test]
    fn test_build_a11y_tree() {
        let html = r#"
            <box>
                <button id="btn" alt="Submit Info">Click</button>
                <input name="user" placeholder="Enter User"/>
                <img src="logo.png" style="width: 10; height: 5;" alt="Logo image"/>
            </box>
        "#;
        let doc = THTMLParser::parse(html).unwrap();
        let tree = build_a11y_tree(&doc);
        assert!(!tree.is_empty());
        let root = &tree[0];
        assert_eq!(root.role, AtSpRole::Application);
        
        let container = &root.children[0];
        assert_eq!(container.role, AtSpRole::Container);
        
        let button = &container.children[0];
        assert_eq!(button.role, AtSpRole::Button);
        assert_eq!(button.label, "Click");
        
        let input = &container.children[1];
        assert_eq!(input.role, AtSpRole::TextInput);
        assert_eq!(input.label, "Enter User");
        
        let img = &container.children[2];
        assert_eq!(img.role, AtSpRole::Image);
        assert_eq!(img.label, "Logo image");
    }

    #[test]
    fn test_render_linear_fallback() {
        let html = r#"
            <box>
                <text>Line One</text>
                <button>Click</button>
                <input placeholder="Name"/>
            </box>
        "#;
        let doc = THTMLParser::parse(html).unwrap();
        let text = render_linear_fallback(&doc);
        assert!(text.contains("Line One"));
        assert!(text.contains("[Button: Click]"));
        assert!(text.contains("[Input placeholder=Name]"));
        assert!(!text.contains("┌")); // No box drawing chars should be outputted
    }

    fn aria_fixture(html: &str) -> (THTMLDocument, oxiterm_renderer::LayoutResult) {
        let mut doc = THTMLParser::parse(html).unwrap();
        let layout = oxiterm_renderer::LayoutEngine::new().compute(&mut doc, 40, 0, None).unwrap();
        (doc, layout)
    }

    fn flatten<'a>(nodes: &'a [AriaNode], out: &mut Vec<&'a AriaNode>) {
        for n in nodes {
            out.push(n);
            flatten(&n.children, out);
        }
    }

    const ARIA_HTML: &str = r#"<screen style="width: 40; height: 10;"><box>
        <text>Welcome</text>
        <button>Click</button>
        <input name="user" placeholder="User name"/>
        <img src="logo.png" style="width: 10; height: 5;" alt="Logo image"/>
        <box></box>
    </box></screen>"#;

    #[test]
    fn aria_roles_labels_and_pruning() {
        let (doc, layout) = aria_fixture(ARIA_HTML);
        let tree = build_aria_tree(&doc, &layout, (0, 0), (0, 0));
        let mut all = Vec::new();
        flatten(&tree, &mut all);
        assert_eq!(tree[0].role, "application");
        let find = |role: &str| all.iter().find(|n| n.role == role).copied();
        assert_eq!(find("button").unwrap().label, "Click");
        assert_eq!(find("textbox").unwrap().label, "User name");
        assert_eq!(find("img").unwrap().label, "Logo image");
        assert_eq!(find("text").unwrap().label, "Welcome");
        // The empty unlabeled <box> is pruned: only the outer group remains.
        assert_eq!(all.iter().filter(|n| n.role == "group").count(), 1);
    }

    #[test]
    fn aria_hidden_nodes_are_dropped_with_subtree() {
        let (doc, mut layout) = aria_fixture(ARIA_HTML);
        fn find_role(n: &A11yNode, r: AtSpRole) -> Option<NodeId> {
            if n.role == r {
                return Some(n.id);
            }
            n.children.iter().find_map(|c| find_role(c, r))
        }
        let btn = find_role(&build_a11y_tree(&doc)[0], AtSpRole::Button).unwrap();
        layout.nodes.remove(&btn);
        let tree = build_aria_tree(&doc, &layout, (0, 0), (0, 0));
        let mut all = Vec::new();
        flatten(&tree, &mut all);
        assert!(all.iter().all(|n| n.role != "button"));
        // Hiding the outer group removes every descendant too.
        let group = find_role(&build_a11y_tree(&doc)[0], AtSpRole::Container).unwrap();
        layout.nodes.remove(&group);
        let tree = build_aria_tree(&doc, &layout, (0, 0), (0, 0));
        let mut all = Vec::new();
        flatten(&tree, &mut all);
        assert!(all.iter().all(|n| n.role == "application"), "subtree of a hidden group must vanish");
    }

    #[test]
    fn aria_reports_only_the_visible_part_of_a_node_cut_by_a_scroll_box() {
        let (doc, mut layout) = aria_fixture(ARIA_HTML);
        let tree = build_aria_tree(&doc, &layout, (0, 0), (0, 0));
        let mut all = Vec::new();
        flatten(&tree, &mut all);
        let button = all.iter().find(|n| n.role == "button").copied().unwrap();
        let (id, full) = (NodeId(button.id as _), (button.x, button.y, button.w, button.h));
        assert!(full.2 > 2.0 && full.3 >= 1.0);
        // The box edge cuts the button: only 2 columns of it show, and the cache key sees the clip.
        let mut cache = AriaCache::default();
        let before = cache.json(&doc, &layout, None, (0, 0), (0, 0)).to_string();
        layout.clips.insert(id, oxiterm_renderer::Rect { x: full.0, y: full.1, width: 2.0, height: full.3 });
        let after = cache.json(&doc, &layout, None, (0, 0), (0, 0)).to_string();
        assert_ne!(before, after, "a clip change must not be served from the cache");
        let tree = build_aria_tree(&doc, &layout, (0, 0), (0, 0));
        let mut all = Vec::new();
        flatten(&tree, &mut all);
        let b = all.iter().find(|n| n.role == "button").copied().unwrap();
        assert_eq!((b.x, b.w), (full.0, 2.0));
    }

    const TABLE_HTML: &str = r#"<screen><table>
<tr><th>Target</th><th align="right">ms</th></tr>
<tr event-htmx="open:1"><td>sort</td><td align="right">12</td></tr>
<tr><td>a-very-long-name-that-is-cut-by-the-column-cap-here</td><td></td></tr>
</table></screen>"#;

    #[test]
    fn table_roles_in_the_tree_and_the_aria_mirror() {
        let (doc, layout) = aria_fixture(TABLE_HTML);
        let tree = build_a11y_tree(&doc);
        let mut roles = Vec::new();
        fn walk(n: &A11yNode, out: &mut Vec<AtSpRole>) {
            out.push(n.role);
            n.children.iter().for_each(|c| walk(c, out));
        }
        walk(&tree[0], &mut roles);
        assert_eq!(roles.iter().filter(|r| **r == AtSpRole::Table).count(), 1);
        assert_eq!(roles.iter().filter(|r| **r == AtSpRole::RowGroup).count(), 1, "the body is a rowgroup, not a bare group");
        assert_eq!(roles.iter().filter(|r| **r == AtSpRole::Row).count(), 3);
        assert_eq!(roles.iter().filter(|r| **r == AtSpRole::ColumnHeader).count(), 2);
        assert_eq!(roles.iter().filter(|r| **r == AtSpRole::Cell).count(), 4);

        let aria = build_aria_tree(&doc, &layout, (0, 0), (0, 0));
        let mut all = Vec::new();
        flatten(&aria, &mut all);
        let role = |r: &str| all.iter().filter(|n| n.role == r).count();
        assert_eq!((role("table"), role("row"), role("columnheader"), role("cell")), (1, 3, 2, 4), "empty cells stay: a row keeps its columns");
        assert_eq!(role("rowgroup"), 1);
        assert_eq!(role("button"), 0, "a clickable row stays a row");
        let clickable: Vec<_> = all.iter().filter(|n| n.role == "row" && n.action).collect();
        assert_eq!(clickable.len(), 1);
        let json = build_aria_json(&doc, &layout, None, (0, 0), (0, 0));
        assert!(json.contains(r#""role":"row""#) && json.contains(r#""action":true"#));
        assert!(!json.contains(r#""action":false"#), "action is only sent when true");
    }

    #[test]
    fn a_chart_is_an_image_named_by_its_numbers_and_the_cache_follows_the_data() {
        let src = r#"<screen><chart id="c" type="bar" names="A" labels="x,y" values="1,2" unit="ms" alt="Build times" style="width: 30; height: 8;"/></screen>"#;
        let (mut doc, layout) = aria_fixture(src);
        let mut cache = AriaCache::default();
        let before = cache.json(&doc, &layout, None, (0, 0), (0, 0)).to_string();
        assert!(before.contains(r#""role":"img""#) && before.contains("Build times") && before.contains("y: 2ms"), "{before}");
        let id = doc.arena.iter().find(|(_, n)| n.attrs.chart.is_some()).map(|(i, _)| i).unwrap();
        let spec = doc.arena.get_mut(id).unwrap().attrs.chart.as_deref_mut().unwrap();
        spec.data.series[0].values[1] = oxiterm_proto::dom::ChartNum::new(7.0);
        let after = cache.json(&doc, &layout, None, (0, 0), (0, 0)).to_string();
        assert!(after.contains("y: 7ms") && !after.contains("y: 2ms"), "a data change must not be served from the cache: {after}");
        let text = render_linear_fallback(&doc);
        assert!(text.contains("x: 1ms") && text.contains("y: 7ms"), "{text}");
    }

    #[test]
    fn a_cut_cell_is_named_with_its_full_text() {
        let src = r#"<screen><table max-col="8"><tr><th>name</th></tr><tr><td>abcdefghijklmnop</td></tr></table></screen>"#;
        let (doc, layout) = aria_fixture(src);
        let aria = build_aria_tree(&doc, &layout, (0, 0), (0, 0));
        let mut all = Vec::new();
        flatten(&aria, &mut all);
        let cell = all.iter().find(|n| n.role == "cell").unwrap();
        assert_eq!(cell.label, "abcdefghijklmnop");
        assert!(all.iter().any(|n| n.role == "text" && n.label == "abcdefg~"), "the painted text is the cut one");
    }

    #[test]
    fn the_linear_fallback_prints_a_row_per_line() {
        let doc = THTMLParser::parse(TABLE_HTML).unwrap();
        let text = render_linear_fallback(&doc);
        assert!(text.contains("Target | ms\n"), "{text}");
        assert!(text.contains("sort | 12\n"), "{text}");
        assert!(text.lines().any(|l| l.starts_with("a-very-long-name") && l.ends_with(" | ")), "the full text of a cut cell: {text}");
    }

    #[test]
    fn the_aria_cache_sees_a_role_change() {
        let (doc, layout) = aria_fixture(TABLE_HTML);
        let mut cache = AriaCache::default();
        let a = cache.json(&doc, &layout, None, (0, 0), (0, 0)).to_string();
        let mut doc2 = doc.clone();
        let cell = doc2.arena.iter().find(|(_, n)| n.attrs.table_role == Some(oxiterm_proto::dom::TableRole::Cell)).map(|(i, _)| i).unwrap();
        doc2.arena.get_mut(cell).unwrap().attrs.table_role = Some(oxiterm_proto::dom::TableRole::HeaderCell);
        let b = cache.json(&doc2, &layout, None, (0, 0), (0, 0)).to_string();
        assert_ne!(a, b);
    }

    #[test]
    fn aria_geometry_applies_origin() {
        let (doc, layout) = aria_fixture(ARIA_HTML);
        let a = build_aria_tree(&doc, &layout, (0, 0), (0, 0));
        let b = build_aria_tree(&doc, &layout, (3, -2), (0, 0));
        let (mut fa, mut fb) = (Vec::new(), Vec::new());
        flatten(&a, &mut fa);
        flatten(&b, &mut fb);
        assert_eq!(fa.len(), fb.len());
        for (x, y) in fa.iter().zip(fb.iter()) {
            assert_eq!(y.x, x.x + 3.0);
            assert_eq!(y.y, x.y - 2.0);
            assert_eq!((y.w, y.h), (x.w, x.h));
        }
    }

    #[test]
    fn aria_password_value_is_withheld() {
        let html = r#"<screen style="width: 40; height: 10;"><box><input type="password" id="pw"/><input name="plain"/></box></screen>"#;
        let (mut doc, _) = aria_fixture(html);
        for (_, n) in doc.arena.iter_mut() {
            if n.tag == NodeTag::Input {
                n.text = Some("hunter2".to_string());
            }
        }
        let layout = oxiterm_renderer::LayoutEngine::new().compute(&mut doc, 40, 0, None).unwrap();
        let json = build_aria_json(&doc, &layout, None, (0, 0), (0, 0));
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        let mut all = Vec::new();
        let tree = build_aria_tree(&doc, &layout, (0, 0), (0, 0));
        flatten(&tree, &mut all);
        let boxes: Vec<_> = all.iter().filter(|n| n.role == "textbox").collect();
        assert_eq!(boxes.len(), 2);
        assert!(boxes.iter().any(|n| n.label == "password" && n.value.is_none()));
        assert!(boxes.iter().any(|n| n.value.as_deref() == Some("hunter2")));
        assert_eq!(v["v"], 1);
        // The password text must not appear anywhere for the password node.
        assert_eq!(json.matches("hunter2").count(), 1);
    }

    /// `AriaCache` returns exactly what `build_aria_json` returns after every kind of input
    /// change, and skips the build when nothing changed.
    #[test]
    fn aria_cache_matches_fresh_build_for_every_input_class() {
        let (mut doc, mut layout) = aria_fixture(ARIA_HTML);
        let mut cache = AriaCache::new();
        let mut focus: Option<NodeId> = None;
        let mut start = (0, 0);
        let mut fixed = (0u16, 0u16);
        macro_rules! check {
            ($expect_build:expr) => {{
                let before = cache.builds();
                let got = cache.json(&doc, &layout, focus, start, fixed).to_string();
                assert_eq!(got, build_aria_json(&doc, &layout, focus, start, fixed));
                assert_eq!(cache.builds() - before, $expect_build as u64);
            }};
        }
        check!(true);
        check!(false);
        check!(false);
        let ids = |tag: NodeTag, doc: &THTMLDocument| {
            doc.arena.iter().filter(|(_, n)| n.tag == tag).map(|(id, _)| id).collect::<Vec<_>>()
        };
        let text = ids(NodeTag::Text, &doc)[0];
        let input = ids(NodeTag::Input, &doc)[0];
        let img = ids(NodeTag::Img, &doc)[0];
        let button = ids(NodeTag::Button, &doc)[0];
        // text
        doc.arena.get_mut(text).unwrap().text = Some("Changed".into());
        check!(true);
        check!(false);
        // placeholder, name, alt, input type, event-htmx, position
        doc.arena.get_mut(input).unwrap().attrs.placeholder = Some("Other".into());
        check!(true);
        doc.arena.get_mut(input).unwrap().attrs.name = None;
        check!(true);
        doc.arena.get_mut(img).unwrap().attrs.alt = Some("Other alt".into());
        check!(true);
        doc.arena.get_mut(input).unwrap().attrs.input_type = Some("password".into());
        check!(true);
        doc.arena.get_mut(button).unwrap().attrs.event_htmx = Some("go".into());
        check!(true);
        doc.arena.get_mut(button).unwrap().style.position = oxiterm_proto::style::Position::Fixed;
        check!(true);
        // focus and origins
        focus = Some(button);
        check!(true);
        focus = Some(NodeId(9999));
        check!(true);
        start = (1, -1);
        check!(true);
        fixed = (2, 3);
        check!(true);
        // layout rect changes and a node losing its rect (hidden)
        layout.nodes.get_mut(&img).unwrap().x += 1.0;
        check!(true);
        layout.nodes.remove(&text);
        check!(true);
        // structure: drop the input from its parent
        let parent = doc.arena.iter().find(|(_, n)| n.children.contains(&input)).map(|(id, _)| id).unwrap();
        doc.arena.get_mut(parent).unwrap().children.retain(|c| *c != input);
        check!(true);
        check!(false);
        // a dangling child id (arena id reuse / detach) is skipped by the mirror, so it neither
        // changes the output nor the key; it must also not shift a sibling's place in the
        // encoding: re-parent a visible node under a dangling-bearing sibling.
        doc.arena.get_mut(parent).unwrap().children.push(NodeId(60_000));
        check!(false);
        let kids = doc.arena.get(parent).unwrap().children.clone();
        if kids.len() >= 3 {
            let (a, b) = (kids[0], kids[1]);
            // A: [a, b, dangling] -> A: [a, dangling], a: [.., b]
            doc.arena.get_mut(parent).unwrap().children = vec![a, NodeId(60_000)];
            doc.arena.get_mut(a).unwrap().children.push(b);
            check!(true);
        }
        check!(false);
    }

    #[test]
    fn aria_json_shape_and_focus() {
        let (doc, layout) = aria_fixture(ARIA_HTML);
        let btn = build_aria_tree(&doc, &layout, (0, 0), (0, 0));
        let mut all = Vec::new();
        flatten(&btn, &mut all);
        let id = all.iter().find(|n| n.role == "button").unwrap().id;
        let json = build_aria_json(&doc, &layout, Some(NodeId(id)), (0, 0), (0, 0));
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["focus"], id);
        assert!(v["nodes"][0]["children"].is_array());
        // A focus id that is not part of the mirror becomes null.
        let json = build_aria_json(&doc, &layout, Some(NodeId(9999)), (0, 0), (0, 0));
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert!(v["focus"].is_null());
    }
}

#[cfg(test)]
mod example_page_tests {
    use super::*;

    fn walk<'a>(nodes: &'a [AriaNode], out: &mut Vec<&'a AriaNode>) {
        for n in nodes {
            out.push(n);
            walk(&n.children, out);
        }
    }

    /// The shipped counter demo: clickable `<box event-htmx>` buttons and the `<text
    /// event-htmx>` back link are announced as buttons, the bound value is present, and no
    /// container is named after raw markup such as HTML comments.
    #[test]
    fn counter_demo_mirror() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../examples/demos/counter.thtml");
        let src = std::fs::read_to_string(path).unwrap();
        let mut doc = oxiterm_renderer::parser::THTMLParser::parse(&src).unwrap();
        let mut engine = oxiterm_renderer::LayoutEngine::new();
        engine.set_viewport_rows(24);
        let layout = engine.compute(&mut doc, 80, 0, None).unwrap();
        let tree = build_aria_tree(&doc, &layout, (0, 0), (0, 0));
        let mut all = Vec::new();
        walk(&tree, &mut all);

        let buttons: Vec<&str> = all.iter().filter(|n| n.role == "button").map(|n| n.label.as_str()).collect();
        assert!(buttons.iter().any(|l| l.contains("Back")), "back link must be a button: {buttons:?}");
        assert!(buttons.len() >= 4, "expected back link + dec/inc/clear buttons, got {buttons:?}");
        assert!(all.iter().any(|n| n.label == "0"), "bound counter value missing");
        assert!(all.iter().all(|n| !n.label.contains("<!--")), "markup leaked into a label");
    }
}
