//! In-memory DOM tree representation for the THTML format.
//!
//! This module contains node tags, their structural attributes,
//! and unique node identifiers used during rendering and state updates.

use serde::{Deserialize, Serialize};
use crate::style::ComputedStyle;

/// DOM node types supported by OxiTerm.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NodeTag {
    /// The root container representing the entire terminal screen.
    Screen,
    /// A flexible layout container (equivalent to HTML `div`).
    Box,
    /// A node containing text only.
    Text,
    /// A text input field supporting keyboard text entry.
    Input,
    /// An interactive clickable button element.
    Button,
    /// A graphical element (raster image or Lottie/Rive animation).
    Img,
    /// A video element.
    Video,
    /// A loop element.
    For,
    /// A diagram element rendering Mermaid flowcharts.
    Diagram,
}

/// Attributes associated with a THTML node, mapping styling,
/// identification, and state machine bindings.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct NodeAttributes {
    /// The unique identifier of the element in the DOM tree.
    pub id: Option<String>,
    /// TCSS style classes assigned to the element.
    pub class: Vec<String>,
    /// Raw inline styles defined directly in the `style` attribute.
    pub style_raw: Option<String>,
    /// The source path for media assets (e.g. images, animations).
    pub src: Option<String>,
    /// The HTMX action name triggered by an element interaction.
    pub event_htmx: Option<String>,
    /// The state key in StateManager associated with the visibility of the element.
    pub bind_state: Option<String>,
    /// Alternative text description for graphical/media elements.
    pub alt: Option<String>,
    /// Helper placeholder text displayed inside an empty input field.
    pub placeholder: Option<String>,
    /// The name attribute associated with the input control (e.g. for form submissions).
    pub name: Option<String>,
    /// A logical condition controlling the node's visibility based on the state.
    pub bind_show: Option<String>,
    /// The state key in StateManager where the current typed value of this input is stored.
    pub bind_value: Option<String>,
    /// The key representing the list of items to iterate over in a For loop.
    pub each: Option<String>,
    /// The input type (e.g. "password", "text") for masking and input behavior.
    pub input_type: Option<String>,
    /// Preview mode for diagram element ("minimap", "fit", "crop").
    pub preview: Option<String>,
    /// Anchor node ID for diagram crop preview mode.
    pub preview_anchor: Option<String>,
    /// Whether this element can be dragged by mouse.
    pub draggable: Option<bool>,
    /// Whether this element acts as a drag handle for its draggable parent.
    pub drag_handle: Option<bool>,
    /// `drag-bounds`: `"none"` lets a dragged element leave its parent on the right/bottom;
    /// anything else (default) keeps it fully inside the parent on all four sides.
    pub drag_bounds: Option<String>,
    /// StateManager key to sync dragged X column coordinate.
    pub drag_state_x: Option<String>,
    /// StateManager key to sync dragged Y row coordinate.
    pub drag_state_y: Option<String>,
    /// Action triggered when dragging completes.
    pub event_drag_end: Option<String>,
    /// StateManager key to sync element width.
    pub bind_width: Option<String>,
    /// StateManager key to sync element height.
    pub bind_height: Option<String>,
    /// StateManager key to sync top offset.
    pub bind_top: Option<String>,
    /// StateManager key to sync left offset.
    pub bind_left: Option<String>,
    /// StateManager key to sync opacity.
    pub bind_opacity: Option<String>,
    /// StateManager key to sync z-index.
    pub bind_z_index: Option<String>,
    /// `<canvas width="..">`: the pixel width of the drawing surface (`host:canvas@1`). Not cells.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub px_width: Option<u32>,
    /// `<canvas height="..">`: the pixel height of the drawing surface.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub px_height: Option<u32>,
    /// `.riv` only: artboard to show (default: the file's default artboard).
    pub artboard: Option<String>,
    /// `.riv` only: state machine to run (default: the artboard's first animation).
    pub state_machine: Option<String>,
    /// `.riv` only: linear animation to loop when no state machine is named.
    pub animation: Option<String>,
    /// `.riv` only: how the artboard fits its box (`contain`, `cover`, `fill`, `fit-width`,
    /// `fit-height`, `none`, `scale-down`).
    pub fit: Option<String>,
    /// `.riv` only: state-machine inputs bound to page-state keys, `Input=key; Other=key2`.
    pub rive_inputs: Option<String>,
    /// U.Table: the role of a node the parser lowered from `<table>`, `<tr>`, `<th>` or `<td>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table_role: Option<TableRole>,
    /// U.Table: `align` of a `<th>`/`<td>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align: Option<CellAlign>,
    /// U.Table: `rows` of a `<table>`: the `List` state key whose items become body rows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<String>,
    /// U.Table: `row-action` of a `<table>`: the action of a generated row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub row_action: Option<String>,
    /// U.Table: `max-col` of a `<table>`: the widest a column may be, in cells.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_col: Option<u16>,
}

/// What a `Box` lowered from table markup is (U.Table). The nodes are ordinary boxes and text
/// for every renderer; the role drives the TCSS tag selector, the column-width pass, the data
/// expansion and the accessibility tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TableRole {
    /// `<table>`.
    Table,
    /// The implicit box that holds the body rows (and carries the scroll style of the table).
    Body,
    /// `<tr>`.
    Row,
    /// `<th>`.
    HeaderCell,
    /// `<td>`.
    Cell,
}

impl TableRole {
    /// The tag name a TCSS selector uses for this role (`body` has no tag of its own).
    pub fn tag_name(self) -> &'static str {
        match self {
            TableRole::Table => "table",
            TableRole::Body => "tbody",
            TableRole::Row => "tr",
            TableRole::HeaderCell => "th",
            TableRole::Cell => "td",
        }
    }

    /// Whether this role is a cell (`<th>` or `<td>`).
    pub fn is_cell(self) -> bool {
        matches!(self, TableRole::HeaderCell | TableRole::Cell)
    }
}

/// `align` of a table cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CellAlign {
    /// Content at the start (default).
    Left,
    /// Content at the end of the cell (numbers).
    Right,
    /// Content centred.
    Center,
}

impl CellAlign {
    /// Parses `left|right|center` (also `l|r|c`), case-insensitively.
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "left" | "l" => Some(Self::Left),
            "right" | "r" => Some(Self::Right),
            "center" | "c" => Some(Self::Center),
            _ => None,
        }
    }
}

/// The `src` of the `<img>` node a `<canvas>` element becomes: a scheme that is never a file.
pub const CANVAS_SRC: &str = "canvas:";

/// Pixel size of a `<canvas>`: the attributes (default 160 x 100), each side clamped to 1..=640 and
/// the area to 307200 by shrinking the height. Mirrors `oxiscript_canvas::clamp_size` (a core test
/// keeps the two equal).
pub fn canvas_px(w: Option<u32>, h: Option<u32>) -> (u32, u32) {
    let w = w.unwrap_or(160).clamp(1, 640);
    let mut h = h.unwrap_or(100).clamp(1, 640);
    if w * h > 307_200 {
        h = (307_200 / w).max(1);
    }
    (w, h)
}

/// A unique identifier for a node inside the document's arena.
///
/// Prevents reference cycles in the DOM graph by enabling a flat arena structure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct NodeId(pub u32);

/// A single node representing an element in the THTML document tree.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Node {
    /// The element type (tag) determining its rendering and behavior.
    pub tag: NodeTag,
    /// The collection of XML/THTML attributes passed to the node.
    pub attrs: NodeAttributes,
    /// The list of child nodes identified by their unique `NodeId`.
    pub children: Vec<NodeId>,
    /// Optional text content stored directly inside the node.
    pub text: Option<String>,
    /// Computed styling properties after resolving the TCSS cascade.
    pub style: ComputedStyle,
    /// Computed styling applied when this node (or a descendant) is hovered (`:hover`).
    /// `None` when no `:hover` rule matched this node.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hover_style: Option<Box<ComputedStyle>>,
}

impl Node {
    /// Creates a new node with the specified tag, default attributes, and empty style.
    pub fn new(tag: NodeTag) -> Self {
        Self {
            tag,
            attrs: NodeAttributes::default(),
            children: Vec::new(),
            text: None,
            style: ComputedStyle::default(),
            hover_style: None,
        }
    }
}

/// Interface for state managers handling evaluation of conditional visibility (bind-show).
pub trait StateEvaluator {
    /// Evaluates if the given logical condition is met based on the current session state.
    fn evaluate_bind_show(&self, condition: &str) -> bool;
}
